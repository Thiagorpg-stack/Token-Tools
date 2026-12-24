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
use tokentool_core::compositor::compose_token_for_export;
use tokentool_core::{
    load_overlay, write_image_file, write_rptok_file, ActiveLayer, AppPaths, OutputImageFormat,
    TokenComposition, WindowGeometry, RPTOOLS_URL,
};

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

    // Optional headless CLI subcommand:
    //   tokentool render --portrait <path> --overlay <path> --out <path> [--size 256] [--base] [--unclipped]
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("render") {
        return run_cli_render(&args[2..]);
    }

    let cfg = tokentool_core::load_config(&paths);
    let win = cfg.window_main;

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("TokenTool (Rust)")
            .with_inner_size([win.width.max(640.0), win.height.max(520.0)])
            .with_min_inner_size([640.0, 520.0]),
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

        // Global keyboard shortcuts (Ctrl/Cmd + O/M/S/R/C/V/P/B)
        // Extract shortcut inside `input_mut` and dispatch OUTSIDE so the egui Context
        // write lock is never held while invoking app actions.
        enum ShortcutAction {
            OpenPdf,
            ManageOverlays,
            SaveAs,
            CaptureScreen,
            Copy,
            Paste,
            LayerPortrait,
            LayerBackground,
        }
        let shortcut = if !ctx.wants_keyboard_input() {
            ctx.input_mut(|i| {
                if i.consume_key(Modifiers::COMMAND, Key::O) {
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
                ShortcutAction::SaveAs => self.save_token_dialog(ctx),
                ShortcutAction::CaptureScreen => self.start_screen_capture_async(ctx),
                ShortcutAction::Copy => self.copy_token_to_clipboard(ctx),
                ShortcutAction::Paste => self.paste_from_clipboard(ctx),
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
                    ui.separator();
                    if ui.button(self.i18n.menu("menu.title.file.exit")).clicked() {
                        ui.close_menu();
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                });

                ui.menu_button(self.i18n.menu("menu.title.edit"), |ui| {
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

        // Right Studio Sidebar (235px fixed-minimum width matching TokenTool.fxml)
        egui::SidePanel::right("studio_sidebar")
            .default_width(245.0)
            .min_width(225.0)
            .max_width(340.0)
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

        // Single-context in-app windows: Manage Overlays & PDF Viewer
        // (avoids eframe glow WGL multi-viewport freezes/crashes on Windows dual-GPU setups)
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

fn run_cli_render(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut portrait_path: Option<PathBuf> = None;
    let mut background_path: Option<PathBuf> = None;
    let mut overlay_path: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut comp = TokenComposition::default();
    comp.portrait_transform = tokentool_core::LayerTransform::default();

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

    let result = compose_token_for_export(
        &comp,
        overlay.as_ref(),
        background.as_ref(),
        portrait.as_ref(),
        (comp.overlay_width, comp.overlay_height),
    );
    let ext = out
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("webp");
    if ext.eq_ignore_ascii_case("rptok") {
        let stem = out.file_stem().and_then(|s| s.to_str()).unwrap_or("token");
        write_rptok_file(stem, &result, portrait.as_ref(), &out)?;
    } else {
        let fmt = OutputImageFormat::from_extension(ext).unwrap_or(OutputImageFormat::Webp);
        write_image_file(&result, fmt, &out)?;
    }
    println!(
        "Rendered {} ({}x{})",
        out.display(),
        result.width(),
        result.height()
    );
    Ok(())
}
