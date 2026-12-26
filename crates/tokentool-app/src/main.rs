#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod anim_ui;
mod batch_factory;
mod canvas;
mod export_hub;
mod frame_panel;
mod frame_studio_ui;
mod icons;
mod manage_overlays;
mod overlay_tree;
mod pdf_viewer;
mod platform_rt;
mod print_sheet_ui;
#[cfg(not(target_arch = "wasm32"))]
mod region_selector;
mod sidebar;
mod state;
mod texture_util;
mod theme;
mod widgets;

#[cfg(not(target_arch = "wasm32"))]
use egui::ViewportCommand;
use egui::{
    Align, Align2, Color32, FontId, Key, Layout, Modifiers, Pos2, Rect, RichText, Sense, Stroke,
    Vec2,
};
#[cfg(not(target_arch = "wasm32"))]
use std::io::Write;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
use tokentool_assets::i18n::SUPPORTED_LOCALES;
#[cfg(not(target_arch = "wasm32"))]
use tokentool_core::{
    auto_corner_remove_bg, compose_foundry_dynamic_subject, compose_token_for_export_with_masks,
    compute_auto_popout_mask, decode_animated_image_frames, load_overlay,
    overlays_from_animated_frames, read_file_bounded, render_animated_sources_with_progress,
    run_batch_export, slice_sprite_sheet, smart_ai_remove_bg, smart_auto_frame,
    write_animated_token_file_with_quality, write_image_file_with_quality, write_rptok_file,
    AppPaths, BatchInputItem, BatchOutputTarget, OutputImageFormat, PortraitMasks,
    TokenAnimationEffect, TokenAnimationPreset, TokenAnimationSpec, TokenComposition,
    TokenMotionEffect, TokenVfxEffect, MAX_ANIM_MEDIA_FILE_BYTES,
};
use tokentool_core::{
    ActiveLayer, AnimatedOutputFormat, LayerTransform, SmartFrameFocus, UiExperienceMode,
    WindowGeometry, RPTOOLS_URL,
};
#[cfg(not(target_arch = "wasm32"))]
use tokentool_pdf::{
    export_printable_pdf, PaperSize, PrintLayoutMode, PrintSheetConfig, PrintSheetItem,
};
#[cfg(not(target_arch = "wasm32"))]
use walkdir::WalkDir;

use crate::batch_factory::BatchFactoryAction;
use crate::frame_studio_ui::FrameStudioAction;
use crate::icons::AppIcon;
use crate::pdf_viewer::PdfViewerAction;
use crate::platform_rt::Instant;
use crate::state::{CanvasTool, FramesSubTab, MaskInputMode, TokenToolApp, WorkspaceMode};
use crate::widgets::SimpleNoticeAction;

#[cfg(not(target_arch = "wasm32"))]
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

#[cfg(all(windows, not(debug_assertions)))]
fn attach_parent_console_for_cli() {
    const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
    extern "system" {
        fn AttachConsole(dw_process_id: u32) -> i32;
    }
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn print_cli_help() {
    println!(
        "TokenTool {} (Rust)\n\
         \n\
         Usage:\n\
           tokentool                                   Launch the native GUI studio\n\
           tokentool render  --portrait <p> --out <o>  Render a single token headlessly\n\
           tokentool batch   --input <dir> --out <o>   Batch-render tokens to folder or .zip\n\
           tokentool print   --input <p> --out <pdf>   Export 300 DPI printable token/standee PDF\n\
           tokentool animate --portrait <p> --out <o>  Export animated WebM/WebP/GIF/APNG token\n\
           tokentool thumb   --in <ov> --out <png>     Render an overlay thumbnail (.psd/.webp/etc.)\n\
           tokentool --version | --help                Show version or this help message\n\
         \n\
         Run `tokentool <subcommand> --help` for subcommand flags.",
        env!("CARGO_PKG_VERSION")
    );
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    tokentool_platform::harden_windows_dll_search();
    let args: Vec<String> = std::env::args().collect();
    let cli_cmd = args.get(1).map(String::as_str);
    let is_cli_invocation = matches!(
        cli_cmd,
        Some(
            "render"
                | "batch"
                | "print"
                | "animate"
                | "thumb"
                | "--help"
                | "-h"
                | "--version"
                | "-V"
        )
    ) || cli_cmd.map(|s| s.starts_with('-')).unwrap_or(false);
    if is_cli_invocation {
        #[cfg(all(windows, not(debug_assertions)))]
        attach_parent_console_for_cli();
    }

    match cli_cmd {
        Some("--help" | "-h") => {
            print_cli_help();
            return Ok(());
        }
        Some("--version" | "-V") => {
            println!("tokentool {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Some(flag) if flag.starts_with('-') => {
            return Err(format!("Unknown option: {flag} (run `tokentool --help` for usage)").into());
        }
        _ => {}
    }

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
    //   tokentool animate --portrait <p> --overlay <o> --effect spin|pulse|shimmer|float|hue [--frames 24] [--fps 16] [--size 256] [--format webm|webp|gif|apng] [--quality 82] --out <token.webm|token.webp|token.gif|token.png>
    match cli_cmd {
        Some("render") => return run_cli_render(&args[2..]),
        Some("batch") => return run_cli_batch(&args[2..]),
        Some("print") => return run_cli_print(&args[2..]),
        Some("animate") => return run_cli_animate(&args[2..]),
        Some("thumb") => return run_cli_thumb(&args[2..]),
        Some(unknown) => {
            eprintln!("Unknown command: '{unknown}' (run `tokentool --help` for usage)");
            std::process::exit(2);
        }
        None => {}
    }

    let cfg = tokentool_core::load_config(&paths);
    let win = cfg.window_main;

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("TokenTool")
        .with_icon(std::sync::Arc::new(crate::icons::brand_viewport_icon()))
        .with_inner_size([win.width.clamp(1040.0, 4096.0), win.height.clamp(660.0, 2160.0)])
        .with_min_inner_size([920.0, 600.0]);
    if win.x.is_finite() && win.y.is_finite() && win.x >= -100.0 && win.y >= -40.0 && win.x < 4000.0 && win.y < 2200.0 {
        viewport = viewport.with_position([win.x, win.y]);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "TokenTool",
        options,
        Box::new(|cc| Ok(Box::new(TokenToolApp::new(cc)))),
    )?;
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn main() {
    use wasm_bindgen::JsCast;

    console_error_panic_hook::set_once();
    tokentool_platform::install_web_paste_listener();

    wasm_bindgen_futures::spawn_local(async {
        let document = web_sys::window()
            .expect("no browser window")
            .document()
            .expect("no DOM document");
        let canvas = document
            .get_element_by_id("tokentool_canvas")
            .expect("missing #tokentool_canvas")
            .dyn_into::<web_sys::HtmlCanvasElement>()
            .expect("#tokentool_canvas is not a canvas");

        let start_result = eframe::WebRunner::new()
            .start(
                canvas,
                eframe::WebOptions::default(),
                Box::new(|cc| Ok(Box::new(TokenToolApp::new(cc)))),
            )
            .await;

        if let Some(loading) = document.get_element_by_id("loading_overlay") {
            match start_result {
                Ok(_) => {
                    loading.remove();
                }
                Err(e) => {
                    loading.set_text_content(None);
                    if let Ok(p) = document.create_element("p") {
                        let _ = p.set_attribute(
                            "style",
                            "color:#E05A5A;font-family:monospace;max-width:520px;text-align:center;padding:20px",
                        );
                        p.set_text_content(Some(&format!(
                            "Failed to start TokenTool WebGL2: {e:?}"
                        )));
                        let _ = loading.append_child(&p);
                    }
                }
            }
        }
    });
}

impl eframe::App for TokenToolApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_async_events(ctx);
        self.poll_thumbnail_loader(ctx);
        self.ensure_layer_textures(ctx);
        self.recompute_preview_if_dirty(ctx);
        #[cfg(target_arch = "wasm32")]
        {
            self.persist_web_config_if_dirty();
            if let Some(payload) = tokentool_platform::take_pending_web_paste() {
                match payload {
                    Ok(tokentool_platform::ClipboardPayload::Image(img)) => {
                        self.load_image_into_active_layer(ctx, img, None);
                    }
                    Ok(tokentool_platform::ClipboardPayload::ImageFromUrl {
                        image,
                        suggested_name,
                    }) => {
                        self.load_image_into_active_layer(ctx, image, Some(&suggested_name));
                    }
                    Ok(_) => {}
                    Err(e) => {
                        self.set_status(ctx, format!("Clipboard paste failed: {e}"));
                    }
                }
            }
        }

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
            ToggleExportHub,
            CaptureScreen,
            Copy,
            Paste,
            Undo,
            Redo,
            LayerPortrait,
            LayerBackground,
            ViewZoomIn,
            ViewZoomOut,
            ViewZoomAuto,
            ViewZoomOneToOne,
            CloseDrawer,
            SelectTool(CanvasTool),
            BrushSmaller,
            BrushLarger,
        }
        let modal_open = self.show_credits || self.show_reset_confirm || self.show_export_hub;
        let allow_tool_hotkeys = self.is_pro_tools_visible()
            && !modal_open
            && matches!(self.workspace, WorkspaceMode::Create | WorkspaceMode::CutoutFx);
        let any_modal_open = self.show_credits || self.show_reset_confirm || self.show_export_hub;

        let shortcut = if !ctx.wants_keyboard_input() {
            ctx.input_mut(|i| {
                if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
                    || i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::Z)
                    || i.consume_key(Modifiers::COMMAND, Key::Y)
                    || i.consume_key(Modifiers::CTRL, Key::Y)
                {
                    Some(ShortcutAction::Redo)
                } else if i.consume_key(Modifiers::COMMAND, Key::Z)
                    || i.consume_key(Modifiers::CTRL, Key::Z)
                {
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
                } else if i.consume_key(Modifiers::COMMAND, Key::E) {
                    Some(ShortcutAction::ToggleExportHub)
                } else if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::X)
                    || (!crate::platform_rt::is_web()
                        && i.consume_key(Modifiers::COMMAND, Key::R))
                {
                    Some(ShortcutAction::CaptureScreen)
                } else if i.consume_key(Modifiers::COMMAND, Key::C) {
                    Some(ShortcutAction::Copy)
                } else if i.consume_key(Modifiers::COMMAND, Key::V) {
                    Some(ShortcutAction::Paste)
                } else if i.consume_key(Modifiers::COMMAND, Key::P) {
                    Some(ShortcutAction::LayerPortrait)
                } else if i.consume_key(Modifiers::COMMAND, Key::B) {
                    Some(ShortcutAction::LayerBackground)
                } else if i.consume_key(Modifiers::COMMAND, Key::Plus)
                    || i.consume_key(Modifiers::COMMAND, Key::Equals)
                {
                    Some(ShortcutAction::ViewZoomIn)
                } else if i.consume_key(Modifiers::COMMAND, Key::Minus) {
                    Some(ShortcutAction::ViewZoomOut)
                } else if i.consume_key(Modifiers::COMMAND, Key::Num0) {
                    Some(ShortcutAction::ViewZoomAuto)
                } else if i.consume_key(Modifiers::COMMAND, Key::Num1) {
                    Some(ShortcutAction::ViewZoomOneToOne)
                } else if any_modal_open && i.consume_key(Modifiers::NONE, Key::Escape) {
                    Some(ShortcutAction::CloseDrawer)
                } else if allow_tool_hotkeys && i.consume_key(Modifiers::NONE, Key::Num1) {
                    Some(ShortcutAction::SelectTool(CanvasTool::Move))
                } else if allow_tool_hotkeys && i.consume_key(Modifiers::NONE, Key::Num2) {
                    Some(ShortcutAction::SelectTool(CanvasTool::PopOutBrush))
                } else if allow_tool_hotkeys && i.consume_key(Modifiers::NONE, Key::Num3) {
                    Some(ShortcutAction::SelectTool(CanvasTool::ClipBrush))
                } else if allow_tool_hotkeys && i.consume_key(Modifiers::NONE, Key::Num4) {
                    Some(ShortcutAction::SelectTool(CanvasTool::PopOutLasso))
                } else if allow_tool_hotkeys && i.consume_key(Modifiers::NONE, Key::Num5) {
                    Some(ShortcutAction::SelectTool(CanvasTool::MagicWand))
                } else if allow_tool_hotkeys && i.consume_key(Modifiers::NONE, Key::Num6) {
                    Some(ShortcutAction::SelectTool(CanvasTool::EraserBrush))
                } else if allow_tool_hotkeys && i.consume_key(Modifiers::NONE, Key::Num7) {
                    Some(ShortcutAction::SelectTool(CanvasTool::RestoreBrush))
                } else if allow_tool_hotkeys
                    && i.consume_key(Modifiers::NONE, Key::OpenBracket)
                {
                    Some(ShortcutAction::BrushSmaller)
                } else if allow_tool_hotkeys
                    && i.consume_key(Modifiers::NONE, Key::CloseBracket)
                {
                    Some(ShortcutAction::BrushLarger)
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
                ShortcutAction::ManageOverlays => self.open_manage_overlays(),
                ShortcutAction::BatchFactory => self.open_batch_factory(),
                ShortcutAction::FrameStudio => self.open_frame_studio(),
                ShortcutAction::PrintSheet => self.open_print_sheet(),
                ShortcutAction::AnimStudio => self.open_anim_studio(),
                ShortcutAction::SaveAs => self.save_token_dialog(ctx),
                ShortcutAction::ToggleExportHub => self.show_export_hub = !self.show_export_hub,
                ShortcutAction::CaptureScreen => self.start_screen_capture_async(ctx),
                ShortcutAction::Copy => self.copy_token_to_clipboard(ctx),
                ShortcutAction::Paste => self.paste_from_clipboard(ctx),
                ShortcutAction::Undo => self.undo(ctx),
                ShortcutAction::Redo => self.redo(ctx),
                ShortcutAction::LayerPortrait => self.active_layer = ActiveLayer::Portrait,
                ShortcutAction::LayerBackground => self.active_layer = ActiveLayer::Background,
                ShortcutAction::ViewZoomIn => self.step_view_zoom(1.25),
                ShortcutAction::ViewZoomOut => self.step_view_zoom(1.0 / 1.25),
                ShortcutAction::ViewZoomAuto => self.reset_view_auto(),
                ShortcutAction::ViewZoomOneToOne => self.reset_view_one_to_one(),
                ShortcutAction::CloseDrawer => {
                    if self.show_reset_confirm {
                        self.show_reset_confirm = false;
                    } else if self.show_credits {
                        self.show_credits = false;
                    } else {
                        self.show_export_hub = false;
                    }
                }
                ShortcutAction::SelectTool(tool) => {
                    if self.active_tool != tool {
                        self.lasso_points.clear();
                        self.wand_clip_polygon.clear();
                    }
                    self.active_tool = tool;
                }
                ShortcutAction::BrushSmaller => {
                    self.brush_radius = (self.brush_radius - 4.0).clamp(4.0, 140.0);
                    self.set_status(ctx, format!("Brush size: {:.0} px", self.brush_radius));
                }
                ShortcutAction::BrushLarger => {
                    self.brush_radius = (self.brush_radius + 4.0).clamp(4.0, 140.0);
                    self.set_status(ctx, format!("Brush size: {:.0} px", self.brush_radius));
                }
            }
        }

        // ROW 1: 30px Chrome Bar (Native Menus + Blender Workspace Tabs + Simple/Pro + Export)
        egui::TopBottomPanel::top("chrome_bar")
            .exact_height(30.0)
            .frame(
                egui::Frame::NONE
                    .fill(theme::BG_CHROME)
                    .inner_margin(egui::Margin::symmetric(8, 0)),
            )
            .show(ctx, |ui| {
                egui::menu::bar(ui, |ui| {
                    ui.set_min_height(30.0);
                    ui.spacing_mut().item_spacing.x = 4.0;

                    // Brand emblem button on far left of Chrome Bar (click opens About)
                    let (brand_rect, brand_resp) =
                        ui.allocate_exact_size(Vec2::new(22.0, 22.0), Sense::click());
                    if brand_resp.hovered() {
                        ui.painter().rect_filled(
                            brand_rect,
                            theme::RADIUS,
                            theme::BG_CONTROL_HOVER,
                        );
                    }
                    let brand_img = self.icons.brand_image(ctx, 18.0);
                    brand_img.paint_at(ui, Rect::from_center_size(brand_rect.center(), Vec2::splat(18.0)));
                    if brand_resp
                        .on_hover_text(format!("TokenTool v{}", env!("CARGO_PKG_VERSION")))
                        .clicked()
                    {
                        self.show_credits = true;
                    }
                    ui.add_space(2.0);

                    ui.menu_button(
                        RichText::new(self.i18n.menu("menu.title.file"))
                            .size(11.5)
                            .color(theme::TEXT),
                        |ui| {
                            if ui.button(self.i18n.t("New Token")).clicked() {
                                ui.close_menu();
                                self.new_token(ctx);
                            }
                            if ui
                                .add_enabled(
                                    !self.dialog_in_flight,
                                    egui::Button::new(self.i18n.t("Open Project (.ttproj)...")),
                                )
                                .clicked()
                            {
                                ui.close_menu();
                                self.open_project_dialog_async(ctx);
                            }
                            if ui
                                .add_enabled(
                                    !self.dialog_in_flight,
                                    egui::Button::new(self.i18n.t("Save Project (.ttproj)...")),
                                )
                                .clicked()
                            {
                                ui.close_menu();
                                self.save_project_dialog_async(ctx);
                            }
                            ui.separator();
                            if ui
                                .add_enabled(
                                    !self.dialog_in_flight,
                                    egui::Button::new(self.i18n.t("Open Portrait Image...")),
                                )
                                .clicked()
                            {
                                ui.close_menu();
                                self.open_portrait_dialog_async(ctx);
                            }
                            if ui
                                .add_enabled(
                                    !self.dialog_in_flight,
                                    egui::Button::new(self.i18n.t("Open Background Image...")),
                                )
                                .clicked()
                            {
                                ui.close_menu();
                                self.open_background_dialog_async(ctx);
                            }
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
                            ui.separator();
                            if ui
                                .button(format!(
                                    "{}  (Ctrl+M)",
                                    self.i18n.menu("menu.title.file.manage.overlays")
                                ))
                                .clicked()
                            {
                                ui.close_menu();
                                self.open_manage_overlays();
                            }
                            if ui
                                .button(self.i18n.t("Procedural Frame Studio  (Ctrl+Shift+F)"))
                                .clicked()
                            {
                                ui.close_menu();
                                self.open_frame_studio();
                            }
                            if ui
                                .button(self.i18n.t("Batch Token Factory  (Ctrl+Shift+B)"))
                                .clicked()
                            {
                                ui.close_menu();
                                self.open_batch_factory();
                            }
                            if ui
                                .button(self.i18n.t("Print Sheet & Standees  (Ctrl+Shift+P)"))
                                .clicked()
                            {
                                ui.close_menu();
                                self.open_print_sheet();
                            }
                            if ui
                                .button(self.i18n.t("Animated Token Studio  (Ctrl+Shift+A)"))
                                .clicked()
                            {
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
                            if ui.button(self.i18n.t("Export & VTT Hub...  (Ctrl+E)")).clicked() {
                                ui.close_menu();
                                self.show_export_hub = true;
                            }
                            if ui
                                .add_enabled(
                                    !self.dialog_in_flight,
                                    egui::Button::new(
                                        self.i18n.t("Export Foundry Dynamic Ring..."),
                                    ),
                                )
                                .clicked()
                            {
                                ui.close_menu();
                                self.open_foundry_ring_save_async(ctx);
                            }
                            #[cfg(not(target_arch = "wasm32"))]
                            {
                                ui.separator();
                                if ui.button(self.i18n.menu("menu.title.file.exit")).clicked() {
                                    ui.close_menu();
                                    ctx.send_viewport_cmd(ViewportCommand::Close);
                                }
                            }
                        },
                    );

                    ui.menu_button(
                        RichText::new(self.i18n.menu("menu.title.edit"))
                            .size(11.5)
                            .color(theme::TEXT),
                        |ui| {
                            if ui
                                .add_enabled(
                                    self.can_undo(),
                                    egui::Button::new(self.i18n.t("Undo  (Ctrl+Z)")),
                                )
                                .clicked()
                            {
                                ui.close_menu();
                                self.undo(ctx);
                            }
                            if ui
                                .add_enabled(
                                    self.can_redo(),
                                    egui::Button::new(self.i18n.t("Redo  (Ctrl+Y)")),
                                )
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
                                        "{}  ({})",
                                        self.i18n.menu("menu.title.edit.capture.screen"),
                                        if crate::platform_rt::is_web() {
                                            "Ctrl+Shift+X"
                                        } else {
                                            "Ctrl+R"
                                        }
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
                        },
                    );

                    ui.menu_button(
                        RichText::new(self.i18n.t("View")).size(11.5).color(theme::TEXT),
                        |ui| {
                            if ui.button(self.i18n.t("Zoom In Viewport (Ctrl++)")).clicked() {
                                self.step_view_zoom(1.25);
                                ui.close_menu();
                            }
                            if ui.button(self.i18n.t("Zoom Out Viewport (Ctrl+-)")).clicked() {
                                self.step_view_zoom(1.0 / 1.25);
                                ui.close_menu();
                            }
                            if ui
                                .button(self.i18n.t("Auto-fit frame comfortably to screen (Ctrl+0)"))
                                .clicked()
                            {
                                self.reset_view_auto();
                                ui.close_menu();
                            }
                            if ui
                                .button(self.i18n.t("Actual output pixels 100% (Ctrl+1)"))
                                .clicked()
                            {
                                self.reset_view_one_to_one();
                                ui.close_menu();
                            }
                            ui.separator();
                            ui.checkbox(
                                &mut self.config.show_rulers,
                                self.i18n.t("Show Canvas Rulers"),
                            );
                            ui.checkbox(
                                &mut self.config.show_map_preview,
                                self.i18n.t("Battle Map Scale Preview"),
                            );
                            ui.checkbox(
                                &mut self.config.show_simple_notice,
                                self.i18n.t("Show Simple Mode Notice Bar"),
                            );
                            ui.separator();
                            if ui.button(self.i18n.t("Switch to Simple Mode")).clicked() {
                                self.config.ui_mode = UiExperienceMode::Simple;
                                self.active_tool = CanvasTool::Move;
                                ui.close_menu();
                            }
                            if ui.button(self.i18n.t("Switch to Pro Mode")).clicked() {
                                self.config.ui_mode = UiExperienceMode::Pro;
                                ui.close_menu();
                            }
                        },
                    );

                    ui.menu_button(
                        RichText::new(self.i18n.menu("menu.title.help"))
                            .size(11.5)
                            .color(theme::TEXT),
                        |ui| {
                            let lang_label = self.i18n.t("Language").to_string();
                            ui.menu_button(lang_label, |ui| {
                                for &(code, label) in SUPPORTED_LOCALES {
                                    let selected = self.i18n.locale() == code;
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
                        },
                    );

                    widgets::toolbar_separator(ui);

                    // Blender-style top workspace tabs
                    let print_count = self.print_sheet_entry_count();
                    for &mode in WorkspaceMode::ALL {
                        let active = self.workspace == mode;
                        let font = FontId::proportional(11.5);
                        let label_owned = if mode == WorkspaceMode::Print && print_count > 0 {
                            format!("{} ({print_count})", self.i18n.t(mode.label()))
                        } else {
                            self.i18n.t(mode.label()).to_string()
                        };
                        let label = label_owned.as_str();
                        let galley = ui
                            .painter()
                            .layout_no_wrap(label.to_string(), font.clone(), theme::TEXT);
                        let (rect, resp) = ui.allocate_exact_size(
                            Vec2::new(galley.size().x + 18.0, 30.0),
                            Sense::click(),
                        );
                        let fill = if active {
                            theme::BG_TOOLBAR
                        } else if resp.hovered() {
                            Color32::from_rgb(0x16, 0x16, 0x16)
                        } else {
                            Color32::TRANSPARENT
                        };
                        ui.painter().rect_filled(rect, 0.0, fill);
                        if active {
                            ui.painter().rect_filled(
                                Rect::from_min_max(
                                    rect.left_top(),
                                    Pos2::new(rect.right(), rect.top() + 2.0),
                                ),
                                0.0,
                                theme::ACCENT,
                            );
                        }
                        let fg = if active {
                            theme::ICON_ACTIVE
                        } else if resp.hovered() {
                            theme::TEXT_STRONG
                        } else {
                            theme::TEXT_DIM
                        };
                        ui.painter()
                            .text(rect.center(), Align2::CENTER_CENTER, label, font, fg);
                        if resp.clicked() {
                            self.open_workspace(mode);
                        }
                    }

                    // Right cluster: Export... | Simple/Pro switch | transient status toast
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;

                        if widgets::icon_text_button(
                            ui,
                            &mut self.icons,
                            AppIcon::Save,
                            self.i18n.t("Export..."),
                            self.show_export_hub,
                            true,
                            true,
                        )
                        .on_hover_text(self.i18n.t("Open VTT Export Hub & Save Options (Ctrl+E)"))
                        .clicked()
                        {
                            self.show_export_hub = !self.show_export_hub;
                        }

                        // Simple | Pro segmented mode toggle
                        egui::Frame::NONE
                            .fill(theme::BG_INPUT)
                            .stroke(Stroke::new(1.0_f32, theme::DIVIDER))
                            .corner_radius(theme::RADIUS)
                            .inner_margin(egui::Margin::same(1))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 1.0;
                                    let is_pro = self.config.ui_mode == UiExperienceMode::Pro;
                                    if widgets::segmented_item(
                                        ui,
                                        self.i18n.t("Pro"),
                                        is_pro,
                                        36.0,
                                    )
                                    .on_hover_text(self.i18n.t(
                                        "Pro Mode: AI Cutout, 3D Pop-Out brushes, grading, badges & swarm",
                                    ))
                                    .clicked()
                                    {
                                        self.config.ui_mode = UiExperienceMode::Pro;
                                    }
                                    if widgets::segmented_item(
                                        ui,
                                        self.i18n.t("Simple"),
                                        !is_pro,
                                        54.0,
                                    )
                                    .on_hover_text(
                                        self.i18n.t("Simple Mode: Clean beginner workspace"),
                                    )
                                    .clicked()
                                    {
                                        self.config.ui_mode = UiExperienceMode::Simple;
                                        if self.workspace == WorkspaceMode::Create {
                                            self.active_tool = CanvasTool::Move;
                                        }
                                    }
                                });
                            });

                        if let Some((ref msg, until)) = self.status_msg {
                            if Instant::now() < until {
                                ui.label(
                                    RichText::new(msg)
                                        .size(10.5)
                                        .color(self.status_kind.color()),
                                );
                            } else {
                                self.status_msg = None;
                            }
                        }
                    });
                });
            });

        // ROW 2: 32px Context Bar (dynamic per active workspace)
        egui::TopBottomPanel::top("context_toolbar")
            .exact_height(32.0)
            .frame(
                egui::Frame::NONE
                    .fill(theme::BG_TOOLBAR)
                    .stroke(Stroke::new(1.0_f32, theme::DIVIDER))
                    .inner_margin(egui::Margin::symmetric(8, 3)),
            )
            .show(ctx, |ui| {
                draw_context_toolbar(self, ctx, ui);
            });

        // CONDITIONAL ROW 3: 25px Flush Simple Mode Notice Strip
        if self.workspace == WorkspaceMode::Create
            && self.config.ui_mode == UiExperienceMode::Simple
            && self.config.show_simple_notice
        {
            egui::TopBottomPanel::top("simple_mode_notice")
                .exact_height(25.0)
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| {
                    if let Some(act) =
                        widgets::simple_mode_notice_bar(ui, &mut self.icons, &self.i18n)
                    {
                        match act {
                            SimpleNoticeAction::SwitchToPro => {
                                self.config.ui_mode = UiExperienceMode::Pro;
                                let msg = self.i18n.t("Switched to Pro Mode").to_string();
                                self.set_status(ctx, msg);
                            }
                            SimpleNoticeAction::Dismiss => {
                                self.config.show_simple_notice = false;
                            }
                        }
                    }
                });
        }

        // MAIN WORKSPACE BODY (Zero overlapping floating studio windows!)
        match self.workspace {
            WorkspaceMode::Create => {
                egui::SidePanel::left("frame_library_panel")
                    .default_width(254.0)
                    .min_width(220.0)
                    .max_width(340.0)
                    .resizable(true)
                    .frame(
                        egui::Frame::NONE
                            .fill(theme::BG_PANEL)
                            .stroke(Stroke::new(1.0_f32, theme::DIVIDER)),
                    )
                    .show(ctx, |ui| {
                        frame_panel::draw_frame_library_panel(self, ui);
                    });

                egui::SidePanel::right("create_inspector_panel")
                    .default_width(298.0)
                    .min_width(268.0)
                    .max_width(370.0)
                    .resizable(true)
                    .frame(
                        egui::Frame::NONE
                            .fill(theme::BG_PANEL)
                            .stroke(Stroke::new(1.0_f32, theme::DIVIDER)),
                    )
                    .show(ctx, |ui| {
                        sidebar::draw_create_inspector(self, ui);
                    });

                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(theme::BG_VIEWPORT))
                    .show(ctx, |ui| {
                        canvas::draw_composite_canvas(self, ui);
                    });
            }
            WorkspaceMode::CutoutFx => {
                egui::SidePanel::right("cutout_fx_inspector")
                    .default_width(310.0)
                    .min_width(276.0)
                    .max_width(380.0)
                    .resizable(true)
                    .frame(
                        egui::Frame::NONE
                            .fill(theme::BG_PANEL)
                            .stroke(Stroke::new(1.0_f32, theme::DIVIDER)),
                    )
                    .show(ctx, |ui| {
                        sidebar::draw_cutout_fx_inspector(self, ui);
                    });

                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(theme::BG_VIEWPORT))
                    .show(ctx, |ui| {
                        canvas::draw_composite_canvas(self, ui);
                    });
            }
            WorkspaceMode::Frames => {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(theme::BG_VIEWPORT))
                    .show(ctx, |ui| match self.frames_subtab {
                        FramesSubTab::Browse => {
                            frame_panel::draw_full_frame_gallery(self, ui);
                        }
                        FramesSubTab::Studio => {
                            let chk = self.ensure_checker_texture(ctx);
                            let custom_dir = self.paths.custom_overlays_dir();
                            if let Some(mut fs) = self.frame_studio.take() {
                                let act = fs.show_embedded(
                                    ui,
                                    &mut self.icons,
                                    &self.i18n,
                                    &custom_dir,
                                    Some(&chk),
                                    &self.config.composition,
                                    self.portrait_image.as_ref(),
                                    self.background_image.as_ref(),
                                    Some(&self.portrait_masks),
                                );
                                self.frame_studio = Some(fs);
                                if let Some(act) = act {
                                    match act {
                                        FrameStudioAction::ApplyOverlay(ov) => {
                                            self.apply_procedural_overlay(ctx, ov, None, None);
                                        }
                                        FrameStudioAction::SavedOverlay {
                                            path,
                                            overlay,
                                            psd_bytes,
                                        } => {
                                            self.apply_procedural_overlay(
                                                ctx,
                                                overlay,
                                                Some(path),
                                                psd_bytes,
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        FramesSubTab::Manage => {
                            if let Some(mut mgr) = self.manage_overlays.take() {
                                let res = mgr.show_embedded(
                                    ui,
                                    &mut self.icons,
                                    &self.i18n,
                                    &self.overlay_thumbs,
                                    &self.overlay_tree,
                                    &self.in_memory_overlays,
                                );
                                let modified = mgr.modified;
                                mgr.modified = false;
                                self.manage_overlays = Some(mgr);
                                if !res.web_imported.is_empty() {
                                    self.push_undo_snapshot();
                                    let mut last_path = None;
                                    for (cat, name, ov) in res.web_imported {
                                        #[cfg(target_arch = "wasm32")]
                                        let ov_for_idb = ov.clone();
                                        let p = self.register_in_memory_overlay(ctx, &cat, &name, ov);
                                        #[cfg(target_arch = "wasm32")]
                                        self.persist_custom_overlay_web(&p, &name, &ov_for_idb);
                                        last_path = Some(p);
                                    }
                                    if let Some(p) = last_path {
                                        if let Some(loaded) = self.in_memory_overlays.get(&p).cloned()
                                        {
                                            self.config.composition.overlay_path = Some(p);
                                            self.current_overlay = Some(loaded);
                                            self.overlay_tint_dirty = true;
                                            self.preview_dirty = true;
                                        }
                                    }
                                }
                                #[cfg(target_arch = "wasm32")]
                                {
                                    if let Some(ref p) = res.web_fetch_preview {
                                        self.select_overlay_path(ctx, p);
                                    }
                                    if !res.web_deleted.is_empty() {
                                        self.remove_web_overlays(&res.web_deleted);
                                    }
                                    if res.web_restore_defaults {
                                        self.restore_web_default_overlays(ctx);
                                    }
                                }
                                if modified {
                                    self.refresh_overlay_tree(ctx);
                                }
                            }
                        }
                    });
            }
            WorkspaceMode::BatchPdf => {
                // Optional Left Collapsible PDF Rulebook Drawer
                if self.config.batch_pdf_drawer_open {
                    egui::SidePanel::left("pdf_extractor_drawer")
                        .default_width(296.0)
                        .min_width(250.0)
                        .max_width(420.0)
                        .resizable(true)
                        .frame(
                            egui::Frame::NONE
                                .fill(theme::BG_PANEL)
                                .stroke(Stroke::new(1.0_f32, theme::DIVIDER)),
                        )
                        .show(ctx, |ui| {
                            if let Some(mut pdf) = self.pdf_viewer.take() {
                                let actions = pdf.show_embedded(ui, &mut self.icons, &self.i18n);
                                self.config.pdf.save_format = pdf.save_format;
                                self.config.pdf.min_export_dimension = pdf.min_dimension;
                                self.config.pdf.last_export_dir = pdf.last_export_dir.clone();
                                self.pdf_viewer = Some(pdf);
                                for act in actions {
                                    match act {
                                        PdfViewerAction::SetPortrait(img, name) => {
                                            self.active_layer = ActiveLayer::Portrait;
                                            self.set_portrait(ctx, img, Some(&name));
                                            self.workspace = WorkspaceMode::Create;
                                        }
                                        PdfViewerAction::SetBackground(img) => {
                                            self.active_layer = ActiveLayer::Background;
                                            self.set_background(ctx, img);
                                            self.fit_active_layer(true);
                                            self.workspace = WorkspaceMode::Create;
                                        }
                                        PdfViewerAction::SendToBatch(items) => {
                                            let fw = self.config.composition.overlay_width;
                                            let fh = self.config.composition.overlay_height;
                                            if let Some(ref mut bf) = self.batch_factory {
                                                bf.push_images(items, fw, fh);
                                            }
                                        }
                                    }
                                }
                            } else {
                                draw_empty_pdf_drawer(self, ctx, ui);
                            }
                        });
                }

                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(theme::BG_VIEWPORT))
                    .show(ctx, |ui| {
                        if let Some(mut bf) = self.batch_factory.take() {
                            let actions = bf.show_embedded(
                                ui,
                                &mut self.icons,
                                &self.i18n,
                                &self.config.composition,
                                self.current_overlay.as_ref(),
                                self.background_image.as_ref(),
                                &self.config.style_presets,
                                self.config.save_options.jpg_matte_rgb,
                            );
                            self.batch_factory = Some(bf);
                            for act in actions {
                                match act {
                                    BatchFactoryAction::EditInCreate {
                                        id,
                                        name,
                                        portrait,
                                        transform,
                                        masks,
                                    } => {
                                        self.start_editing_batch_item(
                                            ctx, id, name, portrait, transform, masks,
                                        );
                                    }
                                    BatchFactoryAction::ApplyStylePreset(preset) => {
                                        self.apply_style_preset(ctx, &preset);
                                    }
                                    BatchFactoryAction::SetOverlayTint(rgba) => {
                                        self.push_undo_snapshot();
                                        self.config.composition.overlay_tint.tint_color = rgba;
                                        self.overlay_tint_dirty = true;
                                        self.preview_dirty = true;
                                    }
                                    BatchFactoryAction::SendToPrint(items) => {
                                        self.send_batch_to_print(ctx, items);
                                    }
                                    BatchFactoryAction::OpenPdfPath(path) => {
                                        self.open_pdf_file(ctx, &path);
                                    }
                                    BatchFactoryAction::OpenPdfBytes(name, bytes) => {
                                        self.open_pdf_bytes(ctx, &name, &bytes);
                                    }
                                }
                            }
                        }
                    });
            }
            WorkspaceMode::Print => {
                let mut add_current = false;
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(theme::BG_VIEWPORT))
                    .show(ctx, |ui| {
                        if let Some(mut ps) = self.print_sheet.take() {
                            let has_tok = self.portrait_image.is_some() || self.current_overlay.is_some();
                            add_current = ps.show_embedded(
                                ui,
                                &mut self.icons,
                                &self.i18n,
                                has_tok,
                            );
                            self.print_sheet = Some(ps);
                        }
                    });
                if add_current {
                    self.add_current_token_to_print_sheet(ctx);
                }
            }
            WorkspaceMode::Animate => {
                let chk = self.ensure_checker_texture(ctx);
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(theme::BG_VIEWPORT))
                    .show(ctx, |ui| {
                        if let Some(mut anim) = self.anim_studio.take() {
                            anim.show_embedded(
                                ui,
                                &mut self.icons,
                                &self.i18n,
                                &self.config.composition,
                                self.current_overlay.as_ref(),
                                self.background_image.as_ref(),
                                self.portrait_image.as_ref(),
                                Some(&self.portrait_masks),
                                &self.config.save_options.token_name,
                                Some(&chk),
                            );
                            self.anim_studio = Some(anim);
                        }
                    });
            }
        }

        // Slide-Over Export Hub Drawer overlaid cleanly on the right without crushing the canvas!
        if self.show_export_hub {
            let screen = ctx.screen_rect();
            let top_y = 64.0
                + if self.workspace == WorkspaceMode::Create
                    && self.config.ui_mode == UiExperienceMode::Simple
                    && self.config.show_simple_notice
                {
                    25.0
                } else {
                    0.0
                };
            let drawer_w = 356.0_f32.min((screen.width() - 24.0).max(260.0));
            let drawer_h = (screen.height() - top_y).max(200.0);
            let scrim_w = (screen.width() - drawer_w).max(0.0);

            // Clickable subtle scrim on the left side closes the drawer cleanly
            if scrim_w > 0.0 {
                egui::Area::new(egui::Id::new("export_hub_scrim"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(Pos2::new(screen.left(), top_y))
                    .show(ctx, |ui| {
                        let (scrim_rect, scrim_resp) =
                            ui.allocate_exact_size(Vec2::new(scrim_w, drawer_h), Sense::click());
                        ui.painter()
                            .rect_filled(scrim_rect, 0.0, Color32::from_black_alpha(90));
                        if scrim_resp.clicked() {
                            self.show_export_hub = false;
                        }
                    });
            }

            egui::Area::new(egui::Id::new("export_hub_overlay"))
                .order(egui::Order::Foreground)
                .fixed_pos(Pos2::new(screen.right() - drawer_w, top_y))
                .show(ctx, |ui| {
                    egui::Frame::NONE
                        .fill(theme::BG_PANEL)
                        .stroke(Stroke::new(1.0_f32, theme::STROKE))
                        .shadow(egui::Shadow {
                            offset: [-6, 0],
                            blur: 18,
                            spread: 0,
                            color: Color32::from_black_alpha(140),
                        })
                        .show(ui, |ui| {
                            ui.set_min_size(Vec2::new(drawer_w, drawer_h));
                            ui.set_max_size(Vec2::new(drawer_w, drawer_h));
                            export_hub::draw_export_hub(self, ctx, ui);
                        });
                });
        }

        // Modals: Credits & Reset Confirmation
        if self.show_credits {
            let i18n = self.i18n.clone();
            egui::Window::new(i18n.get("Credits.stage.title"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        let logo = self.icons.brand_image(ctx, 56.0);
                        ui.add(logo);
                        ui.add_space(8.0);
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new("TokenTool")
                                    .strong()
                                    .size(18.0)
                                    .color(theme::TEXT_STRONG),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "{} {} — {}",
                                    if i18n.is_pt_br() { "Versão" } else { "Version" },
                                    env!("CARGO_PKG_VERSION"),
                                    if crate::platform_rt::is_web() {
                                        "WebAssembly Edition"
                                    } else {
                                        "Desktop Rust Edition"
                                    }
                                ))
                                .size(11.5)
                                .color(theme::ACCENT_HOVER),
                            );
                            ui.label(
                                RichText::new(if i18n.is_pt_br() {
                                    "Estúdio VTT nativo + navegador (100% local)"
                                } else {
                                    "Fast native + browser VTT Token Studio (100% local)"
                                })
                                .size(11.0)
                                .color(theme::TEXT_DIM),
                            );
                        });
                    });
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(i18n.t("Credits"))
                            .strong()
                            .size(13.5)
                            .color(theme::TEXT_STRONG),
                    );
                    ui.label("Trevor Croft - Original Design");
                    ui.label("Lee Foster aka JamzTheMan - JavaFX Design & Code");
                    ui.label("TokenTool-RS Contributors - Rust Reconstruction & WebAssembly Studio");
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(i18n.t("Contributors"))
                            .strong()
                            .size(13.5)
                            .color(theme::TEXT_STRONG),
                    );
                    ui.label("Bill Hart aka Dorpond - QA & Overlay Art");
                    ui.label("Erin McClellan - Overlay Art");
                    ui.label("Adrian Walton - Overlay Art");
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "License: MIT · UI Icons: Adobe Spectrum Workflow Icons (Apache 2.0)",
                        )
                        .small()
                        .color(theme::TEXT_DIM),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.link("www.rptools.net").clicked() {
                            tokentool_platform::open_url(RPTOOLS_URL);
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::desktop_button(ui, i18n.t("Close"), false).clicked() {
                                self.show_credits = false;
                            }
                        });
                    });
                });
        }

        if self.show_reset_confirm {
            let i18n = self.i18n.clone();
            egui::Window::new(i18n.t("Reset Settings?"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(i18n.t(
                        "This will reset all saved UI settings back to default. Continue?",
                    ));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if widgets::primary_button(ui, i18n.t("Reset Defaults")).clicked() {
                            self.reset_all_settings(ctx);
                            self.show_reset_confirm = false;
                        }
                        if widgets::desktop_button(ui, i18n.t("Cancel"), false).clicked() {
                            self.show_reset_confirm = false;
                        }
                    });
                });
        }

        // Track window inner size + outer position for accurate persistence (prevents +16x39px growth!).
        let (inner_opt, outer_opt) = ctx.input(|i| (i.viewport().inner_rect, i.viewport().outer_rect));
        if let Some(inner) = inner_opt {
            if inner.width() > 100.0 && inner.height() > 100.0 {
                let pos = outer_opt.map(|r| r.min).unwrap_or(inner.min);
                self.config.window_main = WindowGeometry {
                    x: pos.x,
                    y: pos.y,
                    width: inner.width(),
                    height: inner.height(),
                };
            }
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        #[cfg(target_arch = "wasm32")]
        self.save_web_storage(storage);
        #[cfg(not(target_arch = "wasm32"))]
        let _ = storage;
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.persist_on_exit();
    }
}

fn draw_empty_pdf_drawer(app: &mut TokenToolApp, ctx: &egui::Context, ui: &mut egui::Ui) {
    let i18n = app.i18n.clone();
    widgets::panel_header(ui, i18n.t("PDF RULEBOOK EXTRACTOR"), |ui| {
        if widgets::icon_button(
            ui,
            &mut app.icons,
            AppIcon::Close,
            20.0,
            12.0,
            false,
            true,
            i18n.t("Collapse PDF drawer"),
        )
        .clicked()
        {
            app.config.batch_pdf_drawer_open = false;
        }
    });
    egui::Frame::NONE
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(40.0);
                let img = app.icons.image(ctx, AppIcon::Doc, 32.0, theme::TEXT_MUTED);
                ui.add(img);
                ui.add_space(10.0);
                ui.label(
                    RichText::new(i18n.t("No PDF Rulebook Open"))
                        .size(12.5)
                        .strong()
                        .color(theme::TEXT_STRONG),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(i18n.t(
                        "Open a bestiary, adventure, or character PDF to extract embedded artwork directly into the Batch queue.",
                    ))
                    .size(11.0)
                    .color(theme::TEXT_DIM),
                );
                ui.add_space(12.0);
                if widgets::icon_text_button(
                    ui,
                    &mut app.icons,
                    AppIcon::Open,
                    i18n.t("Open PDF File..."),
                    false,
                    true,
                    !app.dialog_in_flight,
                )
                .clicked()
                {
                    app.open_pdf_dialog_async(ctx);
                }
            });
        });
}

fn draw_context_toolbar(app: &mut TokenToolApp, ctx: &egui::Context, ui: &mut egui::Ui) {
    let i18n = app.i18n.clone();
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;

        match app.workspace {
            WorkspaceMode::Create | WorkspaceMode::CutoutFx => {
                // Input group: Open, Paste, Snip
                if widgets::icon_text_button(
                    ui,
                    &mut app.icons,
                    AppIcon::Open,
                    i18n.t("Open"),
                    false,
                    false,
                    !app.dialog_in_flight,
                )
                .on_hover_text(i18n.t("Load Portrait or Background image from disk"))
                .clicked()
                {
                    match app.active_layer {
                        ActiveLayer::Portrait => app.open_portrait_dialog_async(ctx),
                        ActiveLayer::Background => app.open_background_dialog_async(ctx),
                    }
                }
                if widgets::icon_text_button(
                    ui,
                    &mut app.icons,
                    AppIcon::Paste,
                    i18n.t("Paste"),
                    false,
                    false,
                    true,
                )
                .on_hover_text(i18n.t("Paste image or image URL from clipboard (Ctrl+V)"))
                .clicked()
                {
                    app.paste_from_clipboard(ctx);
                }
                if widgets::icon_text_button(
                    ui,
                    &mut app.icons,
                    AppIcon::Snip,
                    i18n.t("Snip"),
                    app.capture_in_flight,
                    false,
                    !app.capture_in_flight,
                )
                .on_hover_text(i18n.t(if crate::platform_rt::is_web() {
                    "Capture tab, window, or screen directly into canvas (Ctrl+Shift+X)"
                } else {
                    "Capture screen region directly into canvas (Ctrl+R)"
                }))
                .clicked()
                {
                    app.start_screen_capture_async(ctx);
                }

                widgets::toolbar_separator(ui);

                // Undo / Redo
                let can_undo = app.can_undo();
                let can_redo = app.can_redo();
                if widgets::icon_button(
                    ui,
                    &mut app.icons,
                    AppIcon::Undo,
                    24.0,
                    14.0,
                    false,
                    can_undo,
                    i18n.t("Undo (Ctrl+Z)"),
                )
                .clicked()
                {
                    app.undo(ctx);
                }
                if widgets::icon_button(
                    ui,
                    &mut app.icons,
                    AppIcon::Redo,
                    24.0,
                    14.0,
                    false,
                    can_redo,
                    i18n.t("Redo (Ctrl+Y)"),
                )
                .clicked()
                {
                    app.redo(ctx);
                }

                widgets::toolbar_separator(ui);

                // Active Layer selector
                egui::Frame::NONE
                    .fill(theme::BG_INPUT)
                    .stroke(Stroke::new(1.0_f32, theme::DIVIDER))
                    .corner_radius(theme::RADIUS)
                    .inner_margin(egui::Margin::same(1))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 1.0;
                            if widgets::segmented_item(
                                ui,
                                i18n.t("Portrait"),
                                app.active_layer == ActiveLayer::Portrait,
                                56.0,
                            )
                            .on_hover_text(i18n.t("Transform Portrait layer (Ctrl+P)"))
                            .clicked()
                            {
                                app.active_layer = ActiveLayer::Portrait;
                            }
                            if widgets::segmented_item(
                                ui,
                                i18n.t("Background"),
                                app.active_layer == ActiveLayer::Background,
                                68.0,
                            )
                            .on_hover_text(i18n.t("Transform Background layer (Ctrl+B)"))
                            .clicked()
                            {
                                app.active_layer = ActiveLayer::Background;
                            }
                        });
                    });

                widgets::toolbar_separator(ui);

                // Framing & Transform actions
                if widgets::icon_text_button(
                    ui,
                    &mut app.icons,
                    AppIcon::Head,
                    i18n.t("Auto Head"),
                    false,
                    false,
                    app.portrait_image.is_some(),
                )
                .on_hover_text(i18n.t("Smart-frame portrait head & shoulders inside the border"))
                .clicked()
                {
                    app.run_smart_auto_frame(ctx, SmartFrameFocus::PortraitHead);
                }
                if widgets::desktop_button(ui, i18n.t("Fill"), false)
                    .on_hover_text(i18n.t("Scale active layer to cover entire frame"))
                    .clicked()
                {
                    app.fit_active_layer(true);
                }
                if widgets::desktop_button(ui, i18n.t("Fit"), false)
                    .on_hover_text(i18n.t("Scale active layer to fit completely inside frame"))
                    .clicked()
                {
                    app.fit_active_layer(false);
                }

                widgets::toolbar_separator(ui);

                if widgets::icon_button(
                    ui,
                    &mut app.icons,
                    AppIcon::RotL,
                    24.0,
                    14.0,
                    false,
                    true,
                    i18n.t("Rotate -90°"),
                )
                .clicked()
                {
                    app.push_undo_snapshot();
                    app.active_transform_mut().rotate_step(-90.0);
                    app.preview_dirty = true;
                }
                if widgets::icon_button(
                    ui,
                    &mut app.icons,
                    AppIcon::RotR,
                    24.0,
                    14.0,
                    false,
                    true,
                    i18n.t("Rotate +90°"),
                )
                .clicked()
                {
                    app.push_undo_snapshot();
                    app.active_transform_mut().rotate_step(90.0);
                    app.preview_dirty = true;
                }
                if widgets::icon_button(
                    ui,
                    &mut app.icons,
                    AppIcon::FlipH,
                    24.0,
                    14.0,
                    false,
                    true,
                    i18n.t("Flip Horizontally"),
                )
                .clicked()
                {
                    app.push_undo_snapshot();
                    let tf = app.active_transform_mut();
                    tf.flip_x = !tf.flip_x;
                    app.preview_dirty = true;
                }
                if widgets::icon_button(
                    ui,
                    &mut app.icons,
                    AppIcon::FlipV,
                    24.0,
                    14.0,
                    false,
                    true,
                    i18n.t("Flip Vertically"),
                )
                .clicked()
                {
                    app.push_undo_snapshot();
                    let tf = app.active_transform_mut();
                    tf.flip_y = !tf.flip_y;
                    app.preview_dirty = true;
                }
                if widgets::icon_button(
                    ui,
                    &mut app.icons,
                    AppIcon::Refresh,
                    24.0,
                    14.0,
                    false,
                    true,
                    i18n.t("Reset active layer transform"),
                )
                .clicked()
                {
                    app.push_undo_snapshot();
                    *app.active_transform_mut() = LayerTransform::default();
                    app.preview_dirty = true;
                }

                // Inline tool options when a Brush / Wand / Lasso tool is active
                if app.is_pro_tools_visible() && app.active_tool != CanvasTool::Move {
                    widgets::toolbar_separator(ui);
                    if app.active_tool.is_brush() {
                        // Unified mode switch: Brush | Polygon Lasso | Freehand Lasso
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for &mode in MaskInputMode::ALL {
                            if widgets::desktop_button(
                                ui,
                                i18n.t(mode.label()),
                                app.mask_input_mode == mode,
                            )
                            .clicked()
                            {
                                if app.mask_input_mode != mode {
                                    app.lasso_points.clear();
                                }
                                app.mask_input_mode = mode;
                            }
                        }
                        ui.spacing_mut().item_spacing.x = 5.0;
                        widgets::toolbar_separator(ui);

                        if app.mask_input_mode == MaskInputMode::Brush {
                            ui.allocate_ui(Vec2::new(98.0, 22.0), |ui| {
                                widgets::scrub_bar_f32(
                                    ui,
                                    "tb_brush_rad",
                                    i18n.t("Size"),
                                    &mut app.brush_radius,
                                    4.0..=140.0,
                                    "px",
                                    0,
                                );
                            });
                            ui.allocate_ui(Vec2::new(96.0, 22.0), |ui| {
                                let mut pct = app.brush_hardness * 100.0;
                                if widgets::scrub_bar_f32(
                                    ui,
                                    "tb_brush_hard",
                                    i18n.t("Hard"),
                                    &mut pct,
                                    0.0..=100.0,
                                    "%",
                                    0,
                                ) {
                                    app.brush_hardness = (pct / 100.0).clamp(0.0, 1.0);
                                }
                            });
                            ui.spacing_mut().item_spacing.x = 2.0;
                            for &(shape, sym) in &[
                                (tokentool_core::BrushShape::Circle, "○"),
                                (tokentool_core::BrushShape::Square, "□"),
                                (tokentool_core::BrushShape::Diamond, "◇"),
                            ] {
                                if widgets::desktop_button(ui, sym, app.brush_shape == shape)
                                    .on_hover_text(i18n.t(shape.label()))
                                    .clicked()
                                {
                                    app.brush_shape = shape;
                                }
                            }
                            ui.spacing_mut().item_spacing.x = 5.0;
                        } else {
                            ui.allocate_ui(Vec2::new(104.0, 22.0), |ui| {
                                widgets::scrub_bar_f32(
                                    ui,
                                    "tb_lasso_feather",
                                    i18n.t("Feather"),
                                    &mut app.lasso_feather,
                                    0.0..=12.0,
                                    "px",
                                    1,
                                );
                            });
                            ui.label(
                                RichText::new(format!("{} pts", app.lasso_points.len()))
                                    .size(10.5)
                                    .color(theme::TEXT_DIM),
                            );
                            if !app.lasso_points.is_empty()
                                && widgets::desktop_button(ui, i18n.t("Clear Pts"), false).clicked()
                            {
                                app.lasso_points.clear();
                            }
                        }
                    } else if app.active_tool == CanvasTool::MagicWand {
                        ui.allocate_ui(Vec2::new(96.0, 22.0), |ui| {
                            widgets::scrub_bar_f32(
                                ui,
                                "tb_wand_tol",
                                i18n.t("Tol"),
                                &mut app.wand_tolerance,
                                2.0..=90.0,
                                "",
                                0,
                            );
                        });
                        ui.checkbox(&mut app.wand_contiguous, i18n.t("Contiguous"));
                        ui.checkbox(&mut app.wand_edge_aware, i18n.t("Edge-Aware"))
                            .on_hover_text(i18n.t(
                                "Stops flood-fill at strong character outlines to prevent leaks",
                            ));
                        if widgets::desktop_button(
                            ui,
                            i18n.t("Lasso Fence"),
                            app.wand_lasso_mode || !app.wand_clip_polygon.is_empty(),
                        )
                        .on_hover_text(i18n.t(
                            "Draw a polygon boundary so Magic Wand only affects pixels inside it",
                        ))
                        .clicked()
                        {
                            app.wand_lasso_mode = !app.wand_lasso_mode;
                            app.lasso_points.clear();
                            if !app.wand_lasso_mode {
                                app.wand_clip_polygon.clear();
                            }
                        }
                        if !app.wand_clip_polygon.is_empty()
                            && widgets::desktop_button(ui, i18n.t("Clear Fence"), false).clicked()
                        {
                            app.wand_clip_polygon.clear();
                        }
                    } else if app.active_tool == CanvasTool::PopOutLasso {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        if widgets::desktop_button(
                            ui,
                            i18n.t("Pop-Out (Front)"),
                            !app.popout_lasso_send_behind,
                        )
                        .clicked()
                        {
                            app.popout_lasso_send_behind = false;
                        }
                        if widgets::desktop_button(
                            ui,
                            i18n.t("Clip (Behind)"),
                            app.popout_lasso_send_behind,
                        )
                        .clicked()
                        {
                            app.popout_lasso_send_behind = true;
                        }
                        ui.spacing_mut().item_spacing.x = 5.0;
                        ui.allocate_ui(Vec2::new(100.0, 22.0), |ui| {
                            widgets::scrub_bar_f32(
                                ui,
                                "tb_plasso_feather",
                                i18n.t("Feather"),
                                &mut app.lasso_feather,
                                0.0..=12.0,
                                "px",
                                1,
                            );
                        });
                        ui.label(
                            RichText::new(format!(
                                "{}: {} pts",
                                if i18n.is_pt_br() { "Laço" } else { "Lasso" },
                                app.lasso_points.len()
                            ))
                            .size(10.5)
                            .color(theme::TEXT_DIM),
                        );
                        if !app.lasso_points.is_empty()
                            && widgets::desktop_button(ui, i18n.t("Clear Pts"), false).clicked()
                        {
                            app.lasso_points.clear();
                        }
                    }
                }

                // Right-aligned Compare toggle + optional Batch Edit return button
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let cmp_resp = widgets::icon_button(
                        ui,
                        &mut app.icons,
                        AppIcon::Eye,
                        24.0,
                        14.0,
                        app.compare_original,
                        app.portrait_image.is_some(),
                        i18n.t("Toggle Compare Original (unmasked portrait)"),
                    );
                    if cmp_resp.clicked() {
                        app.compare_original = !app.compare_original;
                    }

                    if app.editing_batch_id.is_some() {
                        if widgets::desktop_button(ui, i18n.t("Cancel"), false).clicked() {
                            app.editing_batch_id = None;
                            app.workspace = WorkspaceMode::BatchPdf;
                        }
                        if widgets::icon_text_button(
                            ui,
                            &mut app.icons,
                            AppIcon::Check,
                            i18n.t("Save Back to Batch"),
                            false,
                            true,
                            true,
                        )
                        .clicked()
                        {
                            app.commit_batch_edit_back(ctx);
                        }
                    }
                });
            }
            WorkspaceMode::Frames => {
                egui::Frame::NONE
                    .fill(theme::BG_INPUT)
                    .stroke(Stroke::new(1.0_f32, theme::DIVIDER))
                    .corner_radius(theme::RADIUS)
                    .inner_margin(egui::Margin::same(1))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 1.0;
                            for &sub in FramesSubTab::ALL {
                                if widgets::segmented_item(
                                    ui,
                                    i18n.t(sub.label()),
                                    app.frames_subtab == sub,
                                    112.0,
                                )
                                .clicked()
                                {
                                    app.frames_subtab = sub;
                                }
                            }
                        });
                    });

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::desktop_button(ui, i18n.t("Back to Create"), false).clicked() {
                        app.workspace = WorkspaceMode::Create;
                    }
                });
            }
            WorkspaceMode::BatchPdf => {
                if widgets::icon_text_button(
                    ui,
                    &mut app.icons,
                    AppIcon::Doc,
                    i18n.t("PDF Drawer"),
                    app.config.batch_pdf_drawer_open,
                    false,
                    true,
                )
                .on_hover_text(i18n.t("Toggle docked PDF Rulebook Extractor"))
                .clicked()
                {
                    app.config.batch_pdf_drawer_open = !app.config.batch_pdf_drawer_open;
                }
                if widgets::icon_text_button(
                    ui,
                    &mut app.icons,
                    AppIcon::Open,
                    i18n.t("Open PDF..."),
                    false,
                    false,
                    !app.dialog_in_flight,
                )
                .clicked()
                {
                    app.open_pdf_dialog_async(ctx);
                }

                widgets::toolbar_separator(ui);

                if let Some(ref mut bf) = app.batch_factory {
                    let count = bf.entry_count();
                    let busy = bf.is_busy();
                    if widgets::icon_text_button(
                        ui,
                        &mut app.icons,
                        AppIcon::Image,
                        i18n.t("Add Files..."),
                        false,
                        false,
                        !busy,
                    )
                    .clicked()
                    {
                        bf.pick_files_async(ctx);
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    if widgets::icon_text_button(
                        ui,
                        &mut app.icons,
                        AppIcon::FolderAdd,
                        i18n.t("Add Folder..."),
                        false,
                        false,
                        !busy,
                    )
                    .clicked()
                    {
                        bf.pick_folder_async(ctx);
                    }
                    if count > 0
                        && widgets::icon_text_button(
                            ui,
                            &mut app.icons,
                            AppIcon::Delete,
                            i18n.t("Clear"),
                            false,
                            false,
                            !busy,
                        )
                        .clicked()
                    {
                        bf.clear_entries();
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(if i18n.is_pt_br() {
                                format!("{count} token(s) na fila")
                            } else {
                                format!("{count} token(s) queued")
                            })
                            .size(11.0)
                            .monospace()
                            .color(theme::TEXT_DIM),
                        );
                    });
                }
            }
            WorkspaceMode::Print => {
                let has_tok = app.portrait_image.is_some() || app.current_overlay.is_some();
                let mut add_current = false;
                if let Some(ref mut ps) = app.print_sheet {
                    if widgets::icon_text_button(
                        ui,
                        &mut app.icons,
                        AppIcon::Add,
                        i18n.t("Add Current Token"),
                        false,
                        false,
                        has_tok && !ps.is_busy(),
                    )
                    .clicked()
                    {
                        add_current = true;
                    }
                    if widgets::icon_text_button(
                        ui,
                        &mut app.icons,
                        AppIcon::Open,
                        i18n.t("Add Images..."),
                        false,
                        false,
                        !ps.is_busy(),
                    )
                    .clicked()
                    {
                        ps.pick_files_async(ctx);
                    }
                    if ps.entry_count() > 0
                        && widgets::icon_text_button(
                            ui,
                            &mut app.icons,
                            AppIcon::Delete,
                            i18n.t("Clear"),
                            false,
                            false,
                            !ps.is_busy(),
                        )
                        .clicked()
                    {
                        ps.clear_entries();
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::icon_text_button(
                            ui,
                            &mut app.icons,
                            AppIcon::Print,
                            i18n.t("Export 300 DPI PDF..."),
                            false,
                            true,
                            ps.entry_count() > 0 && !ps.is_busy(),
                        )
                        .clicked()
                        {
                            ps.pick_save_pdf_async(ctx);
                        }
                    });
                }
                if add_current {
                    app.add_current_token_to_print_sheet(ctx);
                }
            }
            WorkspaceMode::Animate => {
                let stem = app.config.save_options.token_name.clone();
                if let Some(ref mut anim) = app.anim_studio {
                    let play_icon = if anim.playing {
                        AppIcon::Pause
                    } else {
                        AppIcon::Play
                    };
                    let play_label = if anim.playing {
                        i18n.t("Pause")
                    } else {
                        i18n.t("Play")
                    };
                    if widgets::icon_text_button(
                        ui,
                        &mut app.icons,
                        play_icon,
                        play_label,
                        anim.playing,
                        false,
                        true,
                    )
                    .clicked()
                    {
                        anim.playing = !anim.playing;
                    }
                    widgets::toolbar_separator(ui);
                    if widgets::icon_text_button(
                        ui,
                        &mut app.icons,
                        AppIcon::Film,
                        i18n.t("Load Animated..."),
                        false,
                        false,
                        !anim.is_busy(),
                    )
                    .clicked()
                    {
                        anim.pick_portrait_anim_async(ctx);
                    }
                    if widgets::icon_text_button(
                        ui,
                        &mut app.icons,
                        AppIcon::Layers,
                        i18n.t("Animated Frame..."),
                        false,
                        false,
                        !anim.is_busy(),
                    )
                    .clicked()
                    {
                        anim.pick_overlay_anim_async(ctx);
                    }
                    if anim.has_animated_media()
                        && widgets::desktop_button(ui, i18n.t("Clear Animated"), false).clicked()
                    {
                        anim.clear_all_animated_media();
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let cur_fmt = anim.output_format;
                        if widgets::icon_text_button(
                            ui,
                            &mut app.icons,
                            AppIcon::Save,
                            i18n.t(cur_fmt.export_button_label()),
                            false,
                            true,
                            !anim.is_busy(),
                        )
                        .on_hover_text(i18n.t(cur_fmt.vtt_hint()))
                        .clicked()
                        {
                            anim.pick_save_async(ctx, &stem, cur_fmt);
                        }
                        widgets::toolbar_separator(ui);
                        for &fmt in AnimatedOutputFormat::ALL.iter().rev() {
                            if widgets::desktop_button(
                                ui,
                                fmt.short_label(),
                                anim.output_format == fmt,
                            )
                            .on_hover_text(i18n.t(fmt.vtt_hint()))
                            .clicked()
                            {
                                anim.output_format = fmt;
                            }
                        }
                    });
                }
            }
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn parse_rgba_csv(s: &str) -> Option<[u8; 4]> {
    let raw: Vec<&str> = s.split(',').collect();
    if raw.len() != 3 && raw.len() != 4 {
        return None;
    }
    let parts: Option<Vec<u8>> = raw.into_iter().map(|p| p.trim().parse::<u8>().ok()).collect();
    match parts?.as_slice() {
        [r, g, b] => Some([*r, *g, *b, 180]),
        [r, g, b, a] => Some([*r, *g, *b, *a]),
        _ => None,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn next_cli_value<'a>(
    args: &'a [String],
    i: &mut usize,
    flag: &str,
) -> Result<&'a str, Box<dyn std::error::Error>> {
    *i += 1;
    args.get(*i)
        .map(String::as_str)
        .ok_or_else(|| format!("Missing value for {flag}").into())
}

#[cfg(not(target_arch = "wasm32"))]
fn parse_cli_size(val: &str, flag: &str) -> Result<u32, Box<dyn std::error::Error>> {
    let s: u32 = val
        .parse()
        .map_err(|_| format!("Invalid integer for {flag}: '{val}'"))?;
    if !(50..=4096).contains(&s) {
        return Err(format!("{flag} must be between 50 and 4096 (got {s})").into());
    }
    Ok(s)
}

#[cfg(not(target_arch = "wasm32"))]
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
    let mut comp = TokenComposition {
        portrait_transform: LayerTransform::default(),
        ..TokenComposition::default()
    };
    let mut explicit_scale: Option<f64> = None;
    let mut explicit_flip_x = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!(
                    "Usage: tokentool render --out <file> [options]\n\
                     \n\
                     Options:\n\
                       --portrait <file>      Portrait image file\n\
                       --background <file>    Background image file\n\
                       --overlay <file>       Overlay frame (.png/.psd/.webp)\n\
                       --out <file>           Output file (.webp/.png/.jpg/.rptok)\n\
                       --size <px>            Output width & height in px (50..=4096)\n\
                       --scale <f64>          Portrait scale factor (> 0.0)\n\
                       --tint <r,g,b[,a]>     Border tint color\n\
                       --inner-shadow <0..1>  Border inner shadow opacity\n\
                       --badge <text>         Enable corner badge with text\n\
                       --grayscale            Convert portrait to grayscale\n\
                       --flip-x               Flip portrait horizontally\n\
                       --auto-bg              Quick corner flood-fill background removal\n\
                       --smart-bg             AI/grabcut smart background removal\n\
                       --smart-frame          Auto-frame portrait head & shoulders\n\
                       --auto-popout          Generate 3D head pop-out over border\n\
                       --foundry-ring         Export Foundry v12+ Dynamic Ring subject\n\
                       --base                 Render overlay behind portrait\n\
                       --unclipped            Do not clip portrait to overlay mask"
                );
                return Ok(());
            }
            "--portrait" => {
                portrait_path = Some(PathBuf::from(next_cli_value(args, &mut i, "--portrait")?));
            }
            "--background" => {
                background_path = Some(PathBuf::from(next_cli_value(args, &mut i, "--background")?));
            }
            "--overlay" => {
                overlay_path = Some(PathBuf::from(next_cli_value(args, &mut i, "--overlay")?));
            }
            "--out" => {
                out_path = Some(PathBuf::from(next_cli_value(args, &mut i, "--out")?));
            }
            "--size" => {
                let s = parse_cli_size(next_cli_value(args, &mut i, "--size")?, "--size")?;
                comp.overlay_width = s;
                comp.overlay_height = s;
            }
            "--scale" => {
                let v = next_cli_value(args, &mut i, "--scale")?;
                let s: f64 = v
                    .parse()
                    .map_err(|_| format!("Invalid number for --scale: '{v}'"))?;
                if !s.is_finite() || s <= 0.0 || s > 100.0 {
                    return Err(format!("--scale must be finite and in (0, 100] (got {s})").into());
                }
                explicit_scale = Some(s);
                comp.portrait_transform.scale = s;
            }
            "--tint" => {
                let v = next_cli_value(args, &mut i, "--tint")?;
                comp.overlay_tint.tint_color = parse_rgba_csv(v)
                    .ok_or_else(|| format!("Invalid RGBA for --tint (expected r,g,b[,a]): '{v}'"))?;
            }
            "--inner-shadow" => {
                let v = next_cli_value(args, &mut i, "--inner-shadow")?;
                let op: f32 = v
                    .parse()
                    .map_err(|_| format!("Invalid number for --inner-shadow: '{v}'"))?;
                if !op.is_finite() || !(0.0..=1.0).contains(&op) {
                    return Err(format!("--inner-shadow must be in 0.0..=1.0 (got {op})").into());
                }
                comp.overlay_tint.inner_shadow_opacity = op;
            }
            "--badge" => {
                let txt = next_cli_value(args, &mut i, "--badge")?;
                comp.badge.enabled = true;
                comp.badge.text = txt.to_string();
            }
            "--grayscale" => comp.portrait_effects.grayscale = true,
            "--flip-x" => {
                explicit_flip_x = true;
                comp.portrait_transform.flip_x = true;
            }
            "--auto-bg" => auto_bg = true,
            "--smart-bg" => smart_bg = true,
            "--smart-frame" => smart_frame = true,
            "--auto-popout" => auto_popout = true,
            "--foundry-ring" => foundry_ring = true,
            "--base" => comp.overlay_use_as_base = true,
            "--unclipped" => comp.clip_portrait = false,
            other => {
                return Err(format!(
                    "Unknown argument for `render`: {other} (run `tokentool render --help`)"
                )
                .into());
            }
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
            if let Some(s) = explicit_scale {
                comp.portrait_transform.scale = s;
            }
            if explicit_flip_x {
                comp.portrait_transform.flip_x = true;
            }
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

    let unclipped_sz = if comp.clip_portrait {
        (comp.overlay_width, comp.overlay_height)
    } else {
        (
            comp.overlay_width.saturating_mul(2).min(4096),
            comp.overlay_height.saturating_mul(2).min(4096),
        )
    };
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
            unclipped_sz,
        )
    };

    let ext = out.extension().and_then(|e| e.to_str()).unwrap_or("");
    if ext.eq_ignore_ascii_case("rptok") {
        let stem = out.file_stem().and_then(|s| s.to_str()).unwrap_or("token");
        write_rptok_file(stem, &result, portrait.as_ref(), &out)?;
    } else {
        let fmt = OutputImageFormat::from_extension(ext).ok_or_else(|| {
            format!("Unsupported output extension '.{ext}' (expected png, webp, jpg, gif, tif, or rptok)")
        })?;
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

#[cfg(not(target_arch = "wasm32"))]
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
            "--help" | "-h" => {
                println!(
                    "Usage: tokentool batch --input <dir> --out <dir|file.zip> [options]\n\
                     \n\
                     Options:\n\
                       --input <dir>          Directory containing portrait images\n\
                       --overlay <file>       Overlay frame (.png/.psd/.webp)\n\
                       --out <dir|file.zip>   Output directory or .zip archive\n\
                       --size <px>            Output width & height in px (50..=4096)\n\
                       --format <fmt>         Output format: webp, png, jpg, gif, tif\n\
                       --tint <r,g,b[,a]>     Border tint color\n\
                       --fit                  Fit whole portrait instead of fill-crop\n\
                       --smart-frame          Auto-frame head & shoulders per portrait"
                );
                return Ok(());
            }
            "--input" => {
                input_dir = Some(PathBuf::from(next_cli_value(args, &mut i, "--input")?));
            }
            "--overlay" => {
                overlay_path = Some(PathBuf::from(next_cli_value(args, &mut i, "--overlay")?));
            }
            "--out" => {
                out_path = Some(PathBuf::from(next_cli_value(args, &mut i, "--out")?));
            }
            "--size" => {
                let s = parse_cli_size(next_cli_value(args, &mut i, "--size")?, "--size")?;
                comp.overlay_width = s;
                comp.overlay_height = s;
            }
            "--format" => {
                let v = next_cli_value(args, &mut i, "--format")?;
                format = OutputImageFormat::from_extension(v)
                    .ok_or_else(|| format!("Unsupported --format '{v}' (expected webp, png, jpg, gif, tif)"))?;
            }
            "--tint" => {
                let v = next_cli_value(args, &mut i, "--tint")?;
                comp.overlay_tint.tint_color = parse_rgba_csv(v)
                    .ok_or_else(|| format!("Invalid RGBA for --tint (expected r,g,b[,a]): '{v}'"))?;
            }
            "--fit" => fill = false,
            "--smart-frame" => smart_frame = true,
            other => {
                return Err(format!(
                    "Unknown argument for `batch`: {other} (run `tokentool batch --help`)"
                )
                .into());
            }
        }
        i += 1;
    }

    let in_dir = input_dir.ok_or("Missing required --input <dir> argument")?;
    if !in_dir.is_dir() {
        return Err(format!("--input directory does not exist: {}", in_dir.display()).into());
    }
    let out = out_path.ok_or("Missing required --out <dir|file.zip> argument")?;
    let overlay = match overlay_path {
        Some(p) => Some(load_overlay(&p)?),
        None => None,
    };

    let mut items = Vec::new();
    for entry in WalkDir::new(&in_dir).follow_links(false).max_depth(3).into_iter().filter_map(Result::ok) {
        if !entry.file_type().is_file() {
            continue;
        }
        let p = entry.path();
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
                masks: None,
            });
        }
    }

    if items.is_empty() {
        return Err(format!("No supported images found in {}", in_dir.display()).into());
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

#[cfg(not(target_arch = "wasm32"))]
fn run_cli_print(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut input_path: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut copies: u32 = 1;
    let mut cfg = PrintSheetConfig::default();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!(
                    "Usage: tokentool print --input <file|dir> --out <sheet.pdf> [options]\n\
                     \n\
                     Options:\n\
                       --input <file|dir>     Token image or directory of tokens\n\
                       --out <sheet.pdf>      Output 300 DPI printable PDF path\n\
                       --mode <mode>          tokens (default) | standees\n\
                       --paper <paper>        a4 (default) | a3 | letter\n\
                       --landscape            Use landscape paper orientation\n\
                       --size-mm <mm>         Physical token diameter/width in mm (10..=300)\n\
                       --copies <n>           Copies per token (1..=500)\n\
                       --silhouette-back      Dark silhouette back on paper standees\n\
                       --color-back           Full-color mirrored back on paper standees\n\
                       --no-guides            Omit cut/fold lines"
                );
                return Ok(());
            }
            "--input" => {
                input_path = Some(PathBuf::from(next_cli_value(args, &mut i, "--input")?));
            }
            "--out" => {
                out_path = Some(PathBuf::from(next_cli_value(args, &mut i, "--out")?));
            }
            "--mode" => {
                let m = next_cli_value(args, &mut i, "--mode")?;
                cfg.mode = if m.eq_ignore_ascii_case("standees") || m.eq_ignore_ascii_case("standee") {
                    PrintLayoutMode::PaperStandees
                } else if m.eq_ignore_ascii_case("tokens") || m.eq_ignore_ascii_case("token") {
                    PrintLayoutMode::FlatTokens
                } else {
                    return Err(format!("Invalid --mode '{m}' (expected tokens or standees)").into());
                };
            }
            "--paper" => {
                let p = next_cli_value(args, &mut i, "--paper")?;
                cfg.paper = if p.eq_ignore_ascii_case("letter") || p.eq_ignore_ascii_case("us-letter") {
                    PaperSize::UsLetter
                } else if p.eq_ignore_ascii_case("a3") {
                    PaperSize::A3
                } else if p.eq_ignore_ascii_case("a4") {
                    PaperSize::A4
                } else {
                    return Err(format!("Invalid --paper '{p}' (expected a4, a3, or letter)").into());
                };
            }
            "--landscape" => cfg.landscape = true,
            "--size-mm" => {
                let v = next_cli_value(args, &mut i, "--size-mm")?;
                let mm: f32 = v
                    .parse()
                    .map_err(|_| format!("Invalid number for --size-mm: '{v}'"))?;
                if !mm.is_finite() || !(10.0..=300.0).contains(&mm) {
                    return Err(format!("--size-mm must be in 10.0..=300.0 (got {mm})").into());
                }
                cfg.default_size_mm = mm;
            }
            "--copies" => {
                let v = next_cli_value(args, &mut i, "--copies")?;
                let c: u32 = v
                    .parse()
                    .map_err(|_| format!("Invalid integer for --copies: '{v}'"))?;
                if !(1..=500).contains(&c) {
                    return Err(format!("--copies must be in 1..=500 (got {c})").into());
                }
                copies = c;
            }
            "--silhouette-back" => cfg.silhouette_back = true,
            "--color-back" => cfg.silhouette_back = false,
            "--no-guides" => cfg.draw_cut_guides = false,
            other => {
                return Err(format!(
                    "Unknown argument for `print`: {other} (run `tokentool print --help`)"
                )
                .into());
            }
        }
        i += 1;
    }

    let inp = input_path.ok_or("Missing required --input <file|dir> argument")?;
    if !inp.exists() {
        return Err(format!("--input path does not exist: {}", inp.display()).into());
    }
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
        for entry in WalkDir::new(&inp).follow_links(false).max_depth(3).into_iter().filter_map(Result::ok) {
            if !entry.file_type().is_file() {
                continue;
            }
            let p = entry.path();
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

    if items.is_empty() {
        return Err(format!("No supported images found in {}", inp.display()).into());
    }

    let (pages, slots) = export_printable_pdf(&items, &cfg, &out)?;
    println!(
        "Exported printable PDF ({slots} item(s), {pages} page(s)) -> {}",
        out.display()
    );
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn run_cli_animate(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut portrait_path: Option<PathBuf> = None;
    let mut anim_portrait_path: Option<PathBuf> = None;
    let mut overlay_path: Option<PathBuf> = None;
    let mut anim_overlay_path: Option<PathBuf> = None;
    let mut sprite_sheet_path: Option<PathBuf> = None;
    let mut sprite_grid: Option<(u32, u32)> = None;
    let mut sprite_target_overlay = false;
    let mut out_path: Option<PathBuf> = None;
    let mut format_override: Option<AnimatedOutputFormat> = None;
    let mut quality: u8 = 82;
    let mut comp = TokenComposition::default();
    let mut spec = TokenAnimationSpec::default();
    let mut preset_opt: Option<TokenAnimationPreset> = None;
    let mut effect_opt: Option<TokenAnimationEffect> = None;
    let mut motion_opt: Option<TokenMotionEffect> = None;
    let mut vfx_opt: Option<TokenVfxEffect> = None;
    let mut color_opt: Option<[u8; 4]> = None;
    let mut frames_opt: Option<u32> = None;
    let mut smart_frame = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!(
                    "Usage: tokentool animate --out <token.webm|token.webp|token.gif|token.png> [options]\n\
                     \n\
                     Options:\n\
                       --portrait <file>            Static portrait image file\n\
                       --animated-portrait <file>   Animated portrait (GIF / WebP / APNG)\n\
                       --overlay <file>             Static overlay frame (.png/.psd/.webp)\n\
                       --animated-overlay <file>    Animated overlay frame (GIF / WebP / APNG)\n\
                       --sprite-sheet <file>        Sprite sheet image sliced via --sprite-grid\n\
                       --sprite-grid <CxR>          Grid dimensions for --sprite-sheet (e.g. 4x4)\n\
                       --sprite-target <t>          portrait | overlay (default portrait)\n\
                       --out <file>                 Output .webm, .webp, .gif, or .png (APNG) file\n\
                       --format <fmt>               webm | webp | gif | apng (auto-detected from --out)\n\
                       --quality <1..=100>          Compression quality for WebM/WebP (default 82)\n\
                       --preset <name>              blazing-boss | arcane-archmage | storm-caller |\n\
                                                    raging-barbarian | frost-lich | spectral-phantom |\n\
                                                    paladin-aura | cyberpunk-glitch\n\
                       --effect <name>              spin | pulse | shimmer | float | hue | breathing |\n\
                                                    rage | ghost | mirror | fire | embers | lightning |\n\
                                                    frost | runes | shockwave | glitch\n\
                       --motion <name>              none | spin | float | breathing | rage | ghost | mirror\n\
                       --vfx <name>                 none | pulse | shimmer | hue | fire | embers |\n\
                                                    lightning | frost | runes | shockwave | glitch\n\
                       --frames <n>                 Frame count (2..=120)\n\
                       --fps <n>                    Frames per second (1..=60)\n\
                       --intensity <0.1..2.0>       Effect intensity multiplier (default 1.0)\n\
                       --reverse                    Reverse spin/sweep/particle direction\n\
                       --size <px>                  Output width & height in px (50..=4096)\n\
                       --color <r,g,b[,a]>          Accent aura/elemental color\n\
                       --smart-frame                Auto-frame portrait head & shoulders"
                );
                return Ok(());
            }
            "--portrait" => {
                portrait_path = Some(PathBuf::from(next_cli_value(args, &mut i, "--portrait")?));
            }
            "--animated-portrait" => {
                anim_portrait_path = Some(PathBuf::from(next_cli_value(
                    args,
                    &mut i,
                    "--animated-portrait",
                )?));
            }
            "--overlay" => {
                overlay_path = Some(PathBuf::from(next_cli_value(args, &mut i, "--overlay")?));
            }
            "--animated-overlay" => {
                anim_overlay_path = Some(PathBuf::from(next_cli_value(
                    args,
                    &mut i,
                    "--animated-overlay",
                )?));
            }
            "--sprite-sheet" => {
                sprite_sheet_path = Some(PathBuf::from(next_cli_value(
                    args,
                    &mut i,
                    "--sprite-sheet",
                )?));
            }
            "--sprite-grid" => {
                let v = next_cli_value(args, &mut i, "--sprite-grid")?;
                let (c_s, r_s) = v
                    .split_once('x')
                    .or_else(|| v.split_once('X'))
                    .ok_or_else(|| format!("Invalid --sprite-grid '{v}' (expected CxR, e.g. 4x4)"))?;
                let cols: u32 = c_s
                    .parse()
                    .map_err(|_| format!("Invalid cols in --sprite-grid: '{v}'"))?;
                let rows: u32 = r_s
                    .parse()
                    .map_err(|_| format!("Invalid rows in --sprite-grid: '{v}'"))?;
                sprite_grid = Some((cols, rows));
            }
            "--sprite-target" => {
                let v = next_cli_value(args, &mut i, "--sprite-target")?;
                match v.to_ascii_lowercase().as_str() {
                    "portrait" => sprite_target_overlay = false,
                    "overlay" | "frame" | "border" => sprite_target_overlay = true,
                    _ => {
                        return Err(format!(
                            "Invalid --sprite-target '{v}' (expected portrait or overlay)"
                        )
                        .into())
                    }
                }
            }
            "--out" => {
                out_path = Some(PathBuf::from(next_cli_value(args, &mut i, "--out")?));
            }
            "--format" => {
                let v = next_cli_value(args, &mut i, "--format")?;
                format_override = Some(AnimatedOutputFormat::from_cli_str(v).ok_or_else(|| {
                    format!("Invalid --format '{v}' (expected webm, webp, gif, apng)")
                })?);
            }
            "--quality" => {
                let v = next_cli_value(args, &mut i, "--quality")?;
                let q: u8 = v
                    .parse()
                    .map_err(|_| format!("Invalid integer for --quality: '{v}'"))?;
                if !(1..=100).contains(&q) {
                    return Err(format!("--quality must be in 1..=100 (got {q})").into());
                }
                quality = q;
            }
            "--preset" => {
                let v = next_cli_value(args, &mut i, "--preset")?;
                let preset = TokenAnimationPreset::from_cli_str(v).ok_or_else(|| {
                    format!("Invalid --preset '{v}' (run `tokentool animate --help`)")
                })?;
                preset_opt = Some(preset);
            }
            "--effect" => {
                let v = next_cli_value(args, &mut i, "--effect")?;
                let eff = TokenAnimationEffect::from_cli_str(v).ok_or_else(|| {
                    format!("Invalid --effect '{v}' (run `tokentool animate --help`)")
                })?;
                effect_opt = Some(eff);
            }
            "--motion" => {
                let v = next_cli_value(args, &mut i, "--motion")?;
                let m = TokenMotionEffect::from_cli_str(v).ok_or_else(|| {
                    format!("Invalid --motion '{v}' (expected none, spin, float, breathing, rage, ghost, mirror)")
                })?;
                motion_opt = Some(m);
            }
            "--vfx" => {
                let v = next_cli_value(args, &mut i, "--vfx")?;
                let fx = TokenVfxEffect::from_cli_str(v).ok_or_else(|| {
                    format!("Invalid --vfx '{v}' (expected none, pulse, shimmer, hue, fire, embers, lightning, frost, runes, shockwave, glitch)")
                })?;
                vfx_opt = Some(fx);
            }
            "--intensity" => {
                let v = next_cli_value(args, &mut i, "--intensity")?;
                let val: f32 = v
                    .parse()
                    .map_err(|_| format!("Invalid float for --intensity: '{v}'"))?;
                if !(0.1..=2.0).contains(&val) {
                    return Err(format!("--intensity must be in 0.1..=2.0 (got {val})").into());
                }
                spec.intensity = val;
            }
            "--reverse" => spec.reverse = true,
            "--frames" => {
                let v = next_cli_value(args, &mut i, "--frames")?;
                let n: u32 = v
                    .parse()
                    .map_err(|_| format!("Invalid integer for --frames: '{v}'"))?;
                if !(2..=120).contains(&n) {
                    return Err(format!("--frames must be in 2..=120 (got {n})").into());
                }
                frames_opt = Some(n);
            }
            "--fps" => {
                let v = next_cli_value(args, &mut i, "--fps")?;
                let f: u32 = v
                    .parse()
                    .map_err(|_| format!("Invalid integer for --fps: '{v}'"))?;
                if !(1..=60).contains(&f) {
                    return Err(format!("--fps must be in 1..=60 (got {f})").into());
                }
                spec.fps = f;
            }
            "--size" => {
                let s = parse_cli_size(next_cli_value(args, &mut i, "--size")?, "--size")?;
                comp.overlay_width = s;
                comp.overlay_height = s;
            }
            "--color" => {
                let v = next_cli_value(args, &mut i, "--color")?;
                color_opt = Some(parse_rgba_csv(v)
                    .ok_or_else(|| format!("Invalid RGBA for --color (expected r,g,b[,a]): '{v}'"))?);
            }
            "--smart-frame" => smart_frame = true,
            other => {
                return Err(format!(
                    "Unknown argument for `animate`: {other} (run `tokentool animate --help`)"
                )
                .into());
            }
        }
        i += 1;
    }

    // Apply CLI procedural flags deterministically regardless of argument order.
    let has_explicit_procedural =
        preset_opt.is_some() || effect_opt.is_some() || motion_opt.is_some() || vfx_opt.is_some();
    if let Some(preset) = preset_opt {
        spec.apply_preset(preset);
    }
    if let Some(eff) = effect_opt {
        let (m, fx) = eff.to_layers();
        spec.set_layers(m, fx);
    }
    match (motion_opt, vfx_opt) {
        (Some(m), Some(fx)) => spec.set_layers(m, fx),
        (Some(m), None) => {
            if preset_opt.is_none() && effect_opt.is_none() {
                spec.set_layers(m, TokenVfxEffect::None);
            } else {
                spec.set_motion(m);
            }
        }
        (None, Some(fx)) => {
            if preset_opt.is_none() && effect_opt.is_none() {
                spec.set_layers(TokenMotionEffect::None, fx);
            } else {
                spec.set_vfx(fx);
            }
        }
        (None, None) => {}
    }
    if let Some(col) = color_opt {
        spec.accent_color = col;
    }
    if let Some(n) = frames_opt {
        spec.frame_count = n;
    }

    let out = out_path
        .ok_or("Missing required --out <file.webm|file.webp|file.gif|file.png> argument")?;
    let portrait = match portrait_path {
        Some(p) => Some(tokentool_core::open_rgba_image(&p)?),
        None => None,
    };
    let overlay = match overlay_path {
        Some(p) => Some(load_overlay(&p)?),
        None => None,
    };

    let mut anim_portraits = match anim_portrait_path {
        Some(ref p) => {
            let bytes = read_file_bounded(p, MAX_ANIM_MEDIA_FILE_BYTES)?;
            Some(decode_animated_image_frames(&bytes)?)
        }
        None => None,
    };
    let mut anim_overlays = match anim_overlay_path {
        Some(ref p) => {
            let bytes = read_file_bounded(p, MAX_ANIM_MEDIA_FILE_BYTES)?;
            let frames = decode_animated_image_frames(&bytes)?;
            let name = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("animated_overlay");
            Some(overlays_from_animated_frames(&frames, name))
        }
        None => None,
    };

    if let Some(ref sp) = sprite_sheet_path {
        let (cols, rows) =
            sprite_grid.ok_or("--sprite-sheet requires --sprite-grid <cols>x<rows>")?;
        let sheet_img = tokentool_core::open_rgba_image(sp)?;
        let frames = slice_sprite_sheet(&sheet_img, cols, rows, frames_opt, spec.fps)?;
        if sprite_target_overlay {
            let name = sp
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("sprite_overlay");
            anim_overlays = Some(overlays_from_animated_frames(&frames, name));
        } else {
            anim_portraits = Some(frames);
        }
    }

    if let Some(ref ap) = anim_portraits {
        if let Some((first, _)) = ap.first() {
            comp.portrait_transform = LayerTransform::fit_to_frame(
                first.width(),
                first.height(),
                comp.overlay_width,
                comp.overlay_height,
                true,
            );
        }
    } else if let Some(ref p) = portrait {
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

    let frames = render_animated_sources_with_progress(
        &comp,
        overlay.as_ref(),
        anim_overlays.as_deref(),
        None,
        portrait.as_ref(),
        anim_portraits.as_deref(),
        None,
        &spec,
        has_explicit_procedural,
        None,
        |_, _| {},
    )?;
    let fmt = format_override.unwrap_or_else(|| {
        out.extension()
            .and_then(|e| e.to_str())
            .and_then(AnimatedOutputFormat::from_extension)
            .unwrap_or(AnimatedOutputFormat::WebmVp8)
    });
    write_animated_token_file_with_quality(&frames, fmt, quality, &out)?;
    println!(
        "Rendered {}-frame {} animated token -> {}",
        frames.len(),
        fmt.short_label(),
        out.display()
    );
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn run_cli_thumb(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut in_path: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut max_dim: u32 = 100;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!(
                    "Usage: tokentool thumb --in <overlay> --out <thumb.png> [--size 100]\n\
                     \n\
                     Renders an aspect-preserving PNG thumbnail for any supported overlay (.psd, .webp, .png, etc.)."
                );
                return Ok(());
            }
            "--in" => {
                in_path = Some(PathBuf::from(next_cli_value(args, &mut i, "--in")?));
            }
            "--out" => {
                out_path = Some(PathBuf::from(next_cli_value(args, &mut i, "--out")?));
            }
            "--size" => {
                let v = next_cli_value(args, &mut i, "--size")?;
                let s: u32 = v
                    .parse()
                    .map_err(|_| format!("Invalid integer for --size: '{v}'"))?;
                if !(16..=1024).contains(&s) {
                    return Err(format!("--size for thumb must be in 16..=1024 (got {s})").into());
                }
                max_dim = s;
            }
            other => {
                return Err(format!(
                    "Unknown argument for `thumb`: {other} (run `tokentool thumb --help`)"
                )
                .into());
            }
        }
        i += 1;
    }

    let src = in_path.ok_or("Missing required --in <overlay> argument")?;
    let dst = out_path.ok_or("Missing required --out <thumb.png> argument")?;
    let ov = load_overlay(&src)?;
    let (w, h) = ov.overlay_rgba.dimensions();
    let scale = (max_dim as f64 / w.max(1) as f64)
        .min(max_dim as f64 / h.max(1) as f64)
        .min(1.0);
    let tw = ((w as f64 * scale).round() as u32).max(1);
    let th = ((h as f64 * scale).round() as u32).max(1);
    let thumb = image::imageops::resize(
        &ov.overlay_rgba,
        tw,
        th,
        image::imageops::FilterType::Lanczos3,
    );
    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    thumb.save(&dst)?;
    Ok(())
}
