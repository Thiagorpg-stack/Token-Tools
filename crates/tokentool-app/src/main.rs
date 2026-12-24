mod batch_factory;
mod canvas;
mod manage_overlays;
mod pdf_viewer;
mod region_selector;
mod sidebar;
mod state;

use egui::{Key, Modifiers, RichText, ViewportCommand};
use std::io::Write;
use std::path::PathBuf;
use tokentool_assets::i18n::SUPPORTED_LOCALES;
use tokentool_core::{
    auto_corner_remove_bg, compose_foundry_dynamic_subject, compose_token_for_export_with_masks,
    load_overlay, run_batch_export, write_image_file_with_quality, write_rptok_file, ActiveLayer,
    AppPaths, BatchInputItem, BatchOutputTarget, LayerTransform, OutputImageFormat, PortraitMasks,
    TokenComposition, WindowGeometry, RPTOOLS_URL,
};
use walkdir::WalkDir;

use crate::manage_overlays::ManageOverlaysState;
use crate::pdf_viewer::PdfViewerAction;
use crate::state::TokenToolApp;

fn install_panic_log_hook(log_path: PathBuf) {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(parent) = log_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
        {
            let bt = std::backtrace::Backtrace::force_capture();
            let _ = writeln!(f, "\n=== PANIC ===\n{info}\nBacktrace:\n{bt}");
        }
        default_hook(info);
    }));
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let paths = AppPaths::discover(None);
    let _ = paths.ensure_dirs();
    let log_file = paths.logs_dir.join("tokentool-rs.log");
    install_panic_log_hook(log_file);

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    // Optional headless CLI subcommands:
    //   tokentool render --portrait <p> --overlay <o> --out <out> [--size 256] [--tint r,g,b,a] [--badge 1] [--auto-bg] [--foundry-ring]
    //   tokentool batch  --input <dir> --overlay <o> --out <dir|file.zip> [--size 256] [--format webp] [--tint r,g,b,a]
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("render") {
        return run_cli_render(&args[2..]);
    }
    if args.get(1).map(String::as_str) == Some("batch") {
        return run_cli_batch(&args[2..]);
    }

    let cfg = tokentool_core::load_config(&paths);
    let win = cfg.window_main;

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("TokenTool (Rust)")
            .with_inner_size([win.width.max(720.0), win.height.max(560.0)])
            .with_min_inner_size([680.0, 520.0]),
        ..Default::default()
    };

    eframe::run_native(
        "TokenTool",
        options,
        Box::new(|cc| Ok(Box::new(TokenToolApp::new(cc)))),
    )?;
    Ok(())
}

impl eframe::App for TokenToolApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_async_events(ctx);
        self.poll_thumbnail_loader(ctx);
        self.ensure_layer_textures(ctx);
        self.recompute_preview_if_dirty(ctx);

        // Global keyboard shortcuts — extracted inside `input_mut` and dispatched OUTSIDE
        // so the egui Context write lock is never held while invoking app actions.
        enum ShortcutAction {
            OpenPdf,
            ManageOverlays,
            BatchFactory,
            SaveAs,
            CaptureScreen,
            Copy,
            Paste,
            Undo,
            Redo,
            LayerPortrait,
            LayerBackground,
        }
        let shortcut = if !ctx.wants_keyboard_input() {
            ctx.input_mut(|i| {
                if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
                    || i.consume_key(Modifiers::COMMAND, Key::Y)
                {
                    Some(ShortcutAction::Redo)
                } else if i.consume_key(Modifiers::COMMAND, Key::Z) {
                    Some(ShortcutAction::Undo)
                } else if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::B) {
                    Some(ShortcutAction::BatchFactory)
                } else if i.consume_key(Modifiers::COMMAND, Key::O) {
                    Some(ShortcutAction::OpenPdf)
                } else if i.consume_key(Modifiers::COMMAND, Key::M) {
                    Some(ShortcutAction::ManageOverlays)
                } else if i.consume_key(Modifiers::COMMAND, Key::S) {
                    Some(ShortcutAction::SaveAs)
                } else if i.consume_key(Modifiers::COMMAND, Key::R) {
                    Some(ShortcutAction::CaptureScreen)
                } else if i.consume_key(Modifiers::COMMAND, Key::C) {
                    Some(ShortcutAction::Copy)
                } else if i.consume_key(Modifiers::COMMAND, Key::V) {
                    Some(ShortcutAction::Paste)
                } else if i.consume_key(Modifiers::COMMAND, Key::P) {
                    Some(ShortcutAction::LayerPortrait)
                } else if i.consume_key(Modifiers::COMMAND, Key::B) {
                    Some(ShortcutAction::LayerBackground)
                } else {
                    None
                }
            })
        } else {
            None
        };
        if let Some(act) = shortcut {
            match act {
                ShortcutAction::OpenPdf => self.open_pdf_dialog_async(ctx),
                ShortcutAction::ManageOverlays => {
                    self.manage_overlays = Some(ManageOverlaysState::new(
                        self.paths.overlays_dir.clone(),
                        self.paths.thumbs_cache_dir.clone(),
                    ));
                }
                ShortcutAction::BatchFactory => self.open_batch_factory(),
                ShortcutAction::SaveAs => self.save_token_dialog(ctx),
                ShortcutAction::CaptureScreen => self.start_screen_capture_async(ctx),
                ShortcutAction::Copy => self.copy_token_to_clipboard(ctx),
                ShortcutAction::Paste => self.paste_from_clipboard(ctx),
                ShortcutAction::Undo => self.undo(ctx),
                ShortcutAction::Redo => self.redo(ctx),
                ShortcutAction::LayerPortrait => self.active_layer = ActiveLayer::Portrait,
                ShortcutAction::LayerBackground => self.active_layer = ActiveLayer::Background,
            }
        }

        // Top Menu Bar
        egui::TopBottomPanel::top("menu_bar").show(ctx, |ui| {
            egui::menu::bar(ui, |ui| {
                ui.menu_button(self.i18n.menu("menu.title.file"), |ui| {
                    if ui
                        .add_enabled(
                            !self.dialog_in_flight,
                            egui::Button::new(format!(
                                "{}  (Ctrl+O)",
                                self.i18n.menu("menu.title.file.open.pdf")
                            )),
                        )
                        .clicked()
                    {
                        ui.close_menu();
                        self.open_pdf_dialog_async(ctx);
                    }
                    if ui
                        .button(format!(
                            "{}  (Ctrl+M)",
                            self.i18n.menu("menu.title.file.manage.overlays")
                        ))
                        .clicked()
                    {
                        ui.close_menu();
                        self.manage_overlays = Some(ManageOverlaysState::new(
                            self.paths.overlays_dir.clone(),
                            self.paths.thumbs_cache_dir.clone(),
                        ));
                    }
                    if ui.button("Batch Token Factory...  (Ctrl+Shift+B)").clicked() {
                        ui.close_menu();
                        self.open_batch_factory();
                    }
                    ui.separator();
                    if ui
                        .add_enabled(
                            !self.dialog_in_flight,
                            egui::Button::new(format!(
                                "{}  (Ctrl+S)",
                                self.i18n.menu("menu.title.file.save.as")
                            )),
                        )
                        .clicked()
                    {
                        ui.close_menu();
                        self.save_token_dialog(ctx);
                    }
                    if ui
                        .add_enabled(
                            !self.dialog_in_flight,
                            egui::Button::new("Export Foundry Dynamic Ring..."),
                        )
                        .clicked()
                    {
                        ui.close_menu();
                        self.open_foundry_ring_save_async(ctx);
                    }
                    ui.separator();
                    if ui.button(self.i18n.menu("menu.title.file.exit")).clicked() {
                        ui.close_menu();
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                });

                ui.menu_button(self.i18n.menu("menu.title.edit"), |ui| {
                    if ui
                        .add_enabled(self.can_undo(), egui::Button::new("Undo  (Ctrl+Z)"))
                        .clicked()
                    {
                        ui.close_menu();
                        self.undo(ctx);
                    }
                    if ui
                        .add_enabled(self.can_redo(), egui::Button::new("Redo  (Ctrl+Y)"))
                        .clicked()
                    {
                        ui.close_menu();
                        self.redo(ctx);
                    }
                    ui.separator();
                    if ui
                        .add_enabled(
                            !self.capture_in_flight,
                            egui::Button::new(format!(
                                "{}  (Ctrl+R)",
                                self.i18n.menu("menu.title.edit.capture.screen")
                            )),
                        )
                        .clicked()
                    {
                        ui.close_menu();
                        self.start_screen_capture_async(ctx);
                    }
                    ui.separator();
                    if ui
                        .button(format!(
                            "{}  (Ctrl+C)",
                            self.i18n.menu("menu.title.edit.copy.image")
                        ))
                        .clicked()
                    {
                        ui.close_menu();
                        self.copy_token_to_clipboard(ctx);
                    }
                    if ui
                        .button(format!(
                            "{}  (Ctrl+V)",
                            self.i18n.menu("menu.title.edit.paste.image")
                        ))
                        .clicked()
                    {
                        ui.close_menu();
                        self.paste_from_clipboard(ctx);
                    }
                });

                ui.menu_button(self.i18n.menu("menu.title.help"), |ui| {
                    ui.menu_button("Language", |ui| {
                        for &(code, label) in SUPPORTED_LOCALES {
                            let selected = self.config.locale == code;
                            if ui.selectable_label(selected, label).clicked() {
                                ui.close_menu();
                                self.switch_locale_async(ctx, code);
                            }
                        }
                    });
                    if ui.button(self.i18n.menu("menu.title.help.reset")).clicked() {
                        ui.close_menu();
                        self.show_reset_confirm = true;
                    }
                    ui.separator();
                    if ui.button(self.i18n.menu("menu.title.help.about")).clicked() {
                        ui.close_menu();
                        self.show_credits = true;
                    }
                });

                // Subtle right-aligned status toast
                if let Some((ref msg, until)) = self.status_msg {
                    if std::time::Instant::now() < until {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(msg).small().color(egui::Color32::LIGHT_GREEN));
                        });
                    } else {
                        self.status_msg = None;
                    }
                }
            });
        });

        // Right Studio Sidebar
        egui::SidePanel::right("studio_sidebar")
            .default_width(255.0)
            .min_width(230.0)
            .max_width(350.0)
            .resizable(true)
            .show(ctx, |ui| {
                sidebar::draw_right_sidebar(self, ui);
            });

        // Left / Center Composite Token Canvas
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.inner_margin(4.0))
            .show(ctx, |ui| {
                canvas::draw_composite_canvas(self, ui);
            });

        // Single-context in-app windows: Manage Overlays, PDF Viewer, Batch Token Factory
        if let Some(mut mgr) = self.manage_overlays.take() {
            let closed = mgr.show(ctx, &self.overlay_thumbs);
            if closed {
                if mgr.modified {
                    self.refresh_overlay_tree(ctx);
                }
            } else {
                self.manage_overlays = Some(mgr);
            }
        }

        if let Some(mut pdf) = self.pdf_viewer.take() {
            let (closed, actions) = pdf.show(ctx);
            for act in actions {
                match act {
                    PdfViewerAction::SetPortrait(img, name) => {
                        self.active_layer = ActiveLayer::Portrait;
                        self.set_portrait(ctx, img, Some(&name));
                    }
                    PdfViewerAction::SetBackground(img) => {
                        self.active_layer = ActiveLayer::Background;
                        self.set_background(ctx, img);
                    }
                    PdfViewerAction::SendToBatch(items) => {
                        let fw = self.config.composition.overlay_width;
                        let fh = self.config.composition.overlay_height;
                        self.open_batch_factory();
                        if let Some(ref mut bf) = self.batch_factory {
                            bf.push_images(items, fw, fh);
                        }
                    }
                }
            }
            if closed {
                self.config.pdf.save_format = pdf.save_format;
                self.config.pdf.min_export_dimension = pdf.min_dimension;
                self.config.pdf.last_export_dir = pdf.last_export_dir;
            } else {
                self.pdf_viewer = Some(pdf);
            }
        }

        if let Some(mut bf) = self.batch_factory.take() {
            let closed = bf.show(
                ctx,
                &self.config.composition,
                self.current_overlay.as_ref(),
                self.background_image.as_ref(),
            );
            if !closed {
                self.batch_factory = Some(bf);
            }
        }

        // Modals: Credits & Reset Confirmation
        if self.show_credits {
            egui::Window::new(self.i18n.get("Credits.stage.title"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(RichText::new("Credits").strong().size(18.0));
                    ui.label("Trevor Croft - Original Design");
                    ui.label("Lee Foster aka JamzTheMan - JavaFX Design & Code");
                    ui.label("Rust Reconstruction - Native egui + Pure-Rust Core");
                    ui.add_space(6.0);
                    ui.label(RichText::new("Contributors").strong().size(18.0));
                    ui.label("Bill Hart aka Dorpond - QA & Overlay Art");
                    ui.label("Erin McClellan - Overlay Art");
                    ui.label("Adrian Walton - Overlay Art");
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(format!("Version {} (Rust)", env!("CARGO_PKG_VERSION")))
                            .strong(),
                    );
                    if ui.link("www.rptools.net").clicked() {
                        tokentool_platform::open_url(RPTOOLS_URL);
                    }
                    ui.add_space(6.0);
                    if ui.button("Close").clicked() {
                        self.show_credits = false;
                    }
                });
        }

        if self.show_reset_confirm {
            egui::Window::new("Reset Settings?")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(
                        "This will reset all saved UI settings back to default, are you sure?",
                    );
                    ui.horizontal(|ui| {
                        if ui.button("OK").clicked() {
                            self.reset_all_settings(ctx);
                            self.show_reset_confirm = false;
                        }
                        if ui.button("Cancel").clicked() {
                            self.show_reset_confirm = false;
                        }
                    });
                });
        }

        // Track window geometry for persistence
        if let Some(rect) = ctx.input(|i| i.viewport().outer_rect) {
            if rect.width() > 100.0 && rect.height() > 100.0 {
                self.config.window_main = WindowGeometry {
                    x: rect.min.x,
                    y: rect.min.y,
                    width: rect.width(),
                    height: rect.height(),
                };
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.persist_on_exit();
    }
}

fn parse_rgba_csv(s: &str) -> Option<[u8; 4]> {
    let parts: Vec<u8> = s
        .split(',')
        .filter_map(|p| p.trim().parse::<u8>().ok())
        .collect();
    match parts.as_slice() {
        [r, g, b] => Some([*r, *g, *b, 180]),
        [r, g, b, a] => Some([*r, *g, *b, *a]),
        _ => None,
    }
}

fn run_cli_render(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut portrait_path: Option<PathBuf> = None;
    let mut background_path: Option<PathBuf> = None;
    let mut overlay_path: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut auto_bg = false;
    let mut foundry_ring = false;
    let mut comp = TokenComposition::default();
    comp.portrait_transform = LayerTransform::default();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--portrait" => {
                i += 1;
                portrait_path = args.get(i).map(PathBuf::from);
            }
            "--background" => {
                i += 1;
                background_path = args.get(i).map(PathBuf::from);
            }
            "--overlay" => {
                i += 1;
                overlay_path = args.get(i).map(PathBuf::from);
            }
            "--out" => {
                i += 1;
                out_path = args.get(i).map(PathBuf::from);
            }
            "--size" => {
                i += 1;
                if let Some(s) = args.get(i).and_then(|s| s.parse::<u32>().ok()) {
                    comp.overlay_width = s;
                    comp.overlay_height = s;
                }
            }
            "--scale" => {
                i += 1;
                if let Some(s) = args.get(i).and_then(|s| s.parse::<f64>().ok()) {
                    comp.portrait_transform.scale = s;
                }
            }
            "--tint" => {
                i += 1;
                if let Some(rgba) = args.get(i).and_then(|s| parse_rgba_csv(s)) {
                    comp.overlay_tint.tint_color = rgba;
                }
            }
            "--inner-shadow" => {
                i += 1;
                if let Some(op) = args.get(i).and_then(|s| s.parse::<f32>().ok()) {
                    comp.overlay_tint.inner_shadow_opacity = op.clamp(0.0, 1.0);
                }
            }
            "--badge" => {
                i += 1;
                if let Some(txt) = args.get(i) {
                    comp.badge.enabled = true;
                    comp.badge.text = txt.clone();
                }
            }
            "--grayscale" => comp.portrait_effects.grayscale = true,
            "--flip-x" => comp.portrait_transform.flip_x = true,
            "--auto-bg" => auto_bg = true,
            "--foundry-ring" => foundry_ring = true,
            "--base" => comp.overlay_use_as_base = true,
            "--unclipped" => comp.clip_portrait = false,
            _ => {}
        }
        i += 1;
    }

    let out = out_path.ok_or("Missing required --out <file> argument")?;
    let portrait = match portrait_path {
        Some(p) => Some(image::open(p)?.to_rgba8()),
        None => None,
    };
    let background = match background_path {
        Some(p) => Some(image::open(p)?.to_rgba8()),
        None => None,
    };
    let overlay = match overlay_path {
        Some(p) => Some(load_overlay(&p)?),
        None => None,
    };

    let mut masks = PortraitMasks::default();
    if auto_bg {
        if let Some(ref p) = portrait {
            masks.erase_mask = Some(auto_corner_remove_bg(p, 18.0, 1.5));
        }
    }

    let result = if foundry_ring {
        let port = portrait
            .as_ref()
            .ok_or("--foundry-ring requires --portrait <file>")?;
        compose_foundry_dynamic_subject(&comp, port, Some(&masks), comp.overlay_width, 0.80)
    } else {
        compose_token_for_export_with_masks(
            &comp,
            overlay.as_ref(),
            background.as_ref(),
            portrait.as_ref(),
            Some(&masks),
            (comp.overlay_width, comp.overlay_height),
        )
    };

    let ext = out.extension().and_then(|e| e.to_str()).unwrap_or("webp");
    if ext.eq_ignore_ascii_case("rptok") {
        let stem = out.file_stem().and_then(|s| s.to_str()).unwrap_or("token");
        write_rptok_file(stem, &result, portrait.as_ref(), &out)?;
    } else {
        let fmt = OutputImageFormat::from_extension(ext).unwrap_or(OutputImageFormat::Webp);
        write_image_file_with_quality(&result, fmt, comp.export_quality, &out)?;
    }
    println!(
        "Rendered {} ({}x{})",
        out.display(),
        result.width(),
        result.height()
    );
    Ok(())
}

fn run_cli_batch(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut input_dir: Option<PathBuf> = None;
    let mut overlay_path: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut format = OutputImageFormat::Webp;
    let mut fill = true;
    let mut comp = TokenComposition::default();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--input" => {
                i += 1;
                input_dir = args.get(i).map(PathBuf::from);
            }
            "--overlay" => {
                i += 1;
                overlay_path = args.get(i).map(PathBuf::from);
            }
            "--out" => {
                i += 1;
                out_path = args.get(i).map(PathBuf::from);
            }
            "--size" => {
                i += 1;
                if let Some(s) = args.get(i).and_then(|s| s.parse::<u32>().ok()) {
                    comp.overlay_width = s;
                    comp.overlay_height = s;
                }
            }
            "--format" => {
                i += 1;
                if let Some(f) = args.get(i).and_then(|s| OutputImageFormat::from_extension(s)) {
                    format = f;
                }
            }
            "--tint" => {
                i += 1;
                if let Some(rgba) = args.get(i).and_then(|s| parse_rgba_csv(s)) {
                    comp.overlay_tint.tint_color = rgba;
                }
            }
            "--fit" => fill = false,
            _ => {}
        }
        i += 1;
    }

    let in_dir = input_dir.ok_or("Missing required --input <dir> argument")?;
    let out = out_path.ok_or("Missing required --out <dir|file.zip> argument")?;
    let overlay = match overlay_path {
        Some(p) => Some(load_overlay(&p)?),
        None => None,
    };

    let mut items = Vec::new();
    for entry in WalkDir::new(&in_dir).max_depth(3).into_iter().filter_map(Result::ok) {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        if let Ok(img) = image::open(p) {
            let rgba = img.to_rgba8();
            let tf = LayerTransform::fit_to_frame(
                rgba.width(),
                rgba.height(),
                comp.overlay_width,
                comp.overlay_height,
                fill,
            );
            let name = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("token")
                .to_string();
            items.push(BatchInputItem {
                name,
                portrait: rgba,
                transform: tf,
            });
        }
    }

    let target = if out
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("zip"))
        .unwrap_or(false)
    {
        BatchOutputTarget::ZipArchive(out.clone())
    } else {
        BatchOutputTarget::Directory(out.clone())
    };

    let count = run_batch_export(&items, &comp, overlay.as_ref(), None, format, &target)?;
    println!("Batch exported {count} token(s) to {}", out.display());
    Ok(())
}
