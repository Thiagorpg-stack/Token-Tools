mod anim_ui;
mod batch_factory;
mod canvas;
mod frame_studio_ui;
mod manage_overlays;
mod pdf_viewer;
mod print_sheet_ui;
mod region_selector;
mod sidebar;
mod state;

use egui::{Key, Modifiers, RichText, ViewportCommand};
use std::io::Write;
use std::path::PathBuf;
use tokentool_assets::i18n::SUPPORTED_LOCALES;
use tokentool_core::{
    auto_corner_remove_bg, compose_foundry_dynamic_subject, compose_token_for_export_with_masks,
    compute_auto_popout_mask, load_overlay, render_animation_frames, run_batch_export,
    smart_ai_remove_bg, smart_auto_frame, write_animated_token_file,
    write_image_file_with_quality, write_rptok_file, ActiveLayer, AnimatedOutputFormat, AppPaths,
    BatchInputItem, BatchOutputTarget, LayerTransform, OutputImageFormat, PortraitMasks,
    SmartFrameFocus, TokenAnimationEffect, TokenAnimationSpec, TokenComposition, WindowGeometry,
    RPTOOLS_URL,
};
use tokentool_pdf::{export_printable_pdf, PaperSize, PrintLayoutMode, PrintSheetConfig, PrintSheetItem};
use walkdir::WalkDir;

use crate::frame_studio_ui::FrameStudioAction;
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
    //   tokentool render  --portrait <p> --overlay <o> --out <out> [--size 256] [--tint r,g,b,a] [--badge 1] [--auto-bg] [--smart-bg] [--smart-frame] [--foundry-ring]
    //   tokentool batch   --input <dir> --overlay <o> --out <dir|file.zip> [--size 256] [--format webp] [--tint r,g,b,a] [--smart-frame]
    //   tokentool print   --input <file|dir> --out <sheet.pdf> [--mode tokens|standees] [--paper a4|letter] [--size-mm 25.4] [--copies 1] [--silhouette-back]
    //   tokentool animate --portrait <p> --overlay <o> --effect spin|pulse|shimmer|float|hue [--frames 24] [--fps 16] [--size 256] --out <token.webp|token.gif>
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("render") => return run_cli_render(&args[2..]),
        Some("batch") => return run_cli_batch(&args[2..]),
        Some("print") => return run_cli_print(&args[2..]),
        Some("animate") => return run_cli_animate(&args[2..]),
        _ => {}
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
            FrameStudio,
            PrintSheet,
            AnimStudio,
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
                } else if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::F) {
                    Some(ShortcutAction::FrameStudio)
                } else if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::P) {
                    Some(ShortcutAction::PrintSheet)
                } else if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::A) {
                    Some(ShortcutAction::AnimStudio)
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
                ShortcutAction::FrameStudio => self.open_frame_studio(),
                ShortcutAction::PrintSheet => self.open_print_sheet(),
                ShortcutAction::AnimStudio => self.open_anim_studio(),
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
                    if ui.button("Procedural Frame Studio...  (Ctrl+Shift+F)").clicked() {
                        ui.close_menu();
                        self.open_frame_studio();
                    }
                    if ui.button("Print Token Sheet / Standees...  (Ctrl+Shift+P)").clicked() {
                        ui.close_menu();
                        self.open_print_sheet();
                    }
                    if ui.button("Animated Token Studio...  (Ctrl+Shift+A)").clicked() {
                        ui.close_menu();
                        self.open_anim_studio();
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

        if let Some(mut fs) = self.frame_studio.take() {
            let chk = self.ensure_checker_texture(ctx);
            let custom_dir = self.paths.custom_overlays_dir();
            let act = fs.show(ctx, &custom_dir, Some(&chk));
            if let Some(act) = act {
                match act {
                    FrameStudioAction::ApplyOverlay(ov) => {
                        self.apply_procedural_overlay(ctx, ov, None);
                    }
                    FrameStudioAction::SavedOverlay { path, overlay } => {
                        self.apply_procedural_overlay(ctx, overlay, Some(path));
                    }
                }
            }
            if fs.open {
                self.frame_studio = Some(fs);
            }
        }

        if let Some(mut ps) = self.print_sheet.take() {
            let cur_img = self.preview_image.as_ref();
            let still_open = ps.show(ctx, &self.config.save_options.token_name, cur_img);
            if still_open {
                self.print_sheet = Some(ps);
            }
        }

        if let Some(mut anim) = self.anim_studio.take() {
            let chk = self.ensure_checker_texture(ctx);
            let still_open = anim.show(
                ctx,
                &self.config.composition,
                self.current_overlay.as_ref(),
                self.background_image.as_ref(),
                self.portrait_image.as_ref(),
                Some(&self.portrait_masks),
                &self.config.save_options.token_name,
                Some(&chk),
            );
            if still_open {
                self.anim_studio = Some(anim);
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
    let mut smart_bg = false;
    let mut smart_frame = false;
    let mut auto_popout = false;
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
            "--smart-bg" => smart_bg = true,
            "--smart-frame" => smart_frame = true,
            "--auto-popout" => auto_popout = true,
            "--foundry-ring" => foundry_ring = true,
            "--base" => comp.overlay_use_as_base = true,
            "--unclipped" => comp.clip_portrait = false,
            _ => {}
        }
        i += 1;
    }

    let out = out_path.ok_or("Missing required --out <file> argument")?;
    let portrait = match portrait_path {
        Some(p) => Some(tokentool_core::open_rgba_image(&p)?),
        None => None,
    };
    let background = match background_path {
        Some(p) => Some(tokentool_core::open_rgba_image(&p)?),
        None => None,
    };
    let overlay = match overlay_path {
        Some(p) => Some(load_overlay(&p)?),
        None => None,
    };

    let mut masks = PortraitMasks::default();
    if smart_bg {
        if let Some(ref p) = portrait {
            let ai_dir = AppPaths::discover(None).ai_models_dir();
            let (mask, backend) = smart_ai_remove_bg(p, Some(&ai_dir), 0.50);
            println!("Background removed via {backend}");
            masks.erase_mask = Some(mask);
        }
    } else if auto_bg {
        if let Some(ref p) = portrait {
            masks.erase_mask = Some(auto_corner_remove_bg(p, 18.0, 1.5));
        }
    }
    if smart_frame {
        if let Some(ref p) = portrait {
            let res = smart_auto_frame(
                p,
                masks.erase_mask.as_ref(),
                comp.overlay_width,
                comp.overlay_height,
                SmartFrameFocus::PortraitHead,
            );
            comp.portrait_transform = res.transform;
        }
    }
    if auto_popout {
        if let Some(ref p) = portrait {
            let (new_em, pop) = compute_auto_popout_mask(p, masks.erase_mask.as_ref(), &comp);
            if let Some(em) = new_em {
                masks.erase_mask = Some(em);
            }
            masks.popout_mask = Some(pop);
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
    let mut smart_frame = false;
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
            "--smart-frame" => smart_frame = true,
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
        if let Ok(rgba) = tokentool_core::open_rgba_image(p) {
            let tf = if smart_frame {
                smart_auto_frame(
                    &rgba,
                    None,
                    comp.overlay_width,
                    comp.overlay_height,
                    SmartFrameFocus::PortraitHead,
                )
                .transform
            } else {
                LayerTransform::fit_to_frame(
                    rgba.width(),
                    rgba.height(),
                    comp.overlay_width,
                    comp.overlay_height,
                    fill,
                )
            };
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

fn run_cli_print(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut input_path: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut copies: u32 = 1;
    let mut cfg = PrintSheetConfig::default();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--input" => {
                i += 1;
                input_path = args.get(i).map(PathBuf::from);
            }
            "--out" => {
                i += 1;
                out_path = args.get(i).map(PathBuf::from);
            }
            "--mode" => {
                i += 1;
                if let Some(m) = args.get(i) {
                    cfg.mode = if m.eq_ignore_ascii_case("standees") || m.eq_ignore_ascii_case("standee") {
                        PrintLayoutMode::PaperStandees
                    } else {
                        PrintLayoutMode::FlatTokens
                    };
                }
            }
            "--paper" => {
                i += 1;
                if let Some(p) = args.get(i) {
                    cfg.paper = if p.eq_ignore_ascii_case("letter") {
                        PaperSize::UsLetter
                    } else {
                        PaperSize::A4
                    };
                }
            }
            "--landscape" => cfg.landscape = true,
            "--size-mm" => {
                i += 1;
                if let Some(mm) = args.get(i).and_then(|s| s.parse::<f32>().ok()) {
                    cfg.default_size_mm = mm;
                }
            }
            "--copies" => {
                i += 1;
                if let Some(c) = args.get(i).and_then(|s| s.parse::<u32>().ok()) {
                    copies = c.max(1);
                }
            }
            "--silhouette-back" => cfg.silhouette_back = true,
            "--color-back" => cfg.silhouette_back = false,
            "--no-guides" => cfg.draw_cut_guides = false,
            _ => {}
        }
        i += 1;
    }

    let inp = input_path.ok_or("Missing required --input <file|dir> argument")?;
    let out = out_path.ok_or("Missing required --out <sheet.pdf> argument")?;

    let mut items = Vec::new();
    if inp.is_file() {
        let img = tokentool_core::open_rgba_image(&inp)?;
        let name = inp
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("token")
            .to_string();
        items.push(PrintSheetItem {
            name,
            image: img,
            copies,
            size_mm: None,
        });
    } else if inp.is_dir() {
        for entry in WalkDir::new(&inp).max_depth(3).into_iter().filter_map(Result::ok) {
            let p = entry.path();
            if p.is_file() {
                if let Ok(img) = tokentool_core::open_rgba_image(p) {
                    let name = p
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("token")
                        .to_string();
                    items.push(PrintSheetItem {
                        name,
                        image: img,
                        copies,
                        size_mm: None,
                    });
                }
            }
        }
    }

    let (pages, slots) = export_printable_pdf(&items, &cfg, &out)?;
    println!(
        "Exported printable PDF ({slots} item(s), {pages} page(s)) -> {}",
        out.display()
    );
    Ok(())
}

fn run_cli_animate(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut portrait_path: Option<PathBuf> = None;
    let mut overlay_path: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut comp = TokenComposition::default();
    let mut spec = TokenAnimationSpec::default();
    let mut smart_frame = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--portrait" => {
                i += 1;
                portrait_path = args.get(i).map(PathBuf::from);
            }
            "--overlay" => {
                i += 1;
                overlay_path = args.get(i).map(PathBuf::from);
            }
            "--out" => {
                i += 1;
                out_path = args.get(i).map(PathBuf::from);
            }
            "--effect" => {
                i += 1;
                if let Some(e) = args.get(i).and_then(|s| TokenAnimationEffect::from_cli_str(s)) {
                    spec.effect = e;
                }
            }
            "--frames" => {
                i += 1;
                if let Some(n) = args.get(i).and_then(|s| s.parse::<u32>().ok()) {
                    spec.frame_count = n.clamp(2, 120);
                }
            }
            "--fps" => {
                i += 1;
                if let Some(f) = args.get(i).and_then(|s| s.parse::<u32>().ok()) {
                    spec.fps = f.clamp(1, 60);
                }
            }
            "--size" => {
                i += 1;
                if let Some(s) = args.get(i).and_then(|s| s.parse::<u32>().ok()) {
                    comp.overlay_width = s;
                    comp.overlay_height = s;
                }
            }
            "--color" => {
                i += 1;
                if let Some(rgba) = args.get(i).and_then(|s| parse_rgba_csv(s)) {
                    spec.accent_color = rgba;
                }
            }
            "--smart-frame" => smart_frame = true,
            _ => {}
        }
        i += 1;
    }

    let out = out_path.ok_or("Missing required --out <file.webp|file.gif> argument")?;
    let portrait = match portrait_path {
        Some(p) => Some(tokentool_core::open_rgba_image(&p)?),
        None => None,
    };
    let overlay = match overlay_path {
        Some(p) => Some(load_overlay(&p)?),
        None => None,
    };

    if let Some(ref p) = portrait {
        comp.portrait_transform = if smart_frame {
            smart_auto_frame(
                p,
                None,
                comp.overlay_width,
                comp.overlay_height,
                SmartFrameFocus::PortraitHead,
            )
            .transform
        } else {
            LayerTransform::fit_to_frame(
                p.width(),
                p.height(),
                comp.overlay_width,
                comp.overlay_height,
                true,
            )
        };
    }

    let frames = render_animation_frames(&comp, overlay.as_ref(), None, portrait.as_ref(), None, &spec);
    let is_gif = out
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("gif"))
        .unwrap_or(false);
    let fmt = if is_gif {
        AnimatedOutputFormat::AnimatedGif
    } else {
        AnimatedOutputFormat::AnimatedWebp
    };
    write_animated_token_file(&frames, fmt, &out)?;
    println!(
        "Rendered {}-frame animated token -> {}",
        frames.len(),
        out.display()
    );
    Ok(())
}
