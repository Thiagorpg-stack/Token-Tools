use egui::{ColorImage, TextureHandle, TextureOptions};
use image::{GrayImage, RgbaImage};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use tokentool_assets::{
    default_demo_overlay, default_demo_portrait, discover_installed_jimage, I18n,
};
use tokentool_core::compositor::apply_portrait_effects;
use tokentool_core::naming::build_output_path;
use tokentool_core::{
    apply_erase_mask, apply_overlay_tint, auto_corner_remove_bg, compose_foundry_dynamic_subject,
    compose_portrait_with_background, compose_token_for_export_with_masks,
    compose_token_with_masks, compute_auto_popout_mask, detect_ai_bg_status,
    encode_image_bytes_with_quality, export_swarm_variants, is_supported_overlay_path, load_config,
    load_overlay, load_style_preset, save_config, save_style_preset, smart_ai_remove_bg,
    smart_auto_frame, write_image_file_with_quality, write_rptok_file, ActiveLayer,
    AiBgBackendStatus, AppConfig, AppPaths, LayerTransform, LoadedOverlay, OutputImageFormat,
    OverlayThumbCache, PortraitMasks, SmartFrameFocus, StylePreset, TokenComposition,
    WindowGeometry, DEFAULT_ONNX_MODEL_FILENAME, DEFAULT_ONNX_MODEL_URL,
};
use tokentool_platform::{CaptureRect, ClipboardPayload};
use walkdir::WalkDir;

use crate::anim_ui::AnimStudioState;
use crate::batch_factory::BatchFactoryState;
use crate::frame_studio_ui::FrameStudioState;
use crate::manage_overlays::ManageOverlaysState;
use crate::pdf_viewer::PdfViewerState;
use crate::print_sheet_ui::PrintSheetState;
use crate::region_selector::initial_capture_rect;

const MAX_UNDO_HISTORY: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccordionSection {
    Save,
    Background,
    Portrait,
    Overlay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasTool {
    Move,
    PopOutBrush,
    ClipBrush,
    PopOutLasso,
    MagicWand,
    EraserBrush,
    RestoreBrush,
}

impl CanvasTool {
    pub fn label(self) -> &'static str {
        match self {
            Self::Move => "Move",
            Self::PopOutBrush => "Pop-Out",
            Self::ClipBrush => "Clip",
            Self::PopOutLasso => "Lasso",
            Self::MagicWand => "Wand",
            Self::EraserBrush => "Erase",
            Self::RestoreBrush => "Restore",
        }
    }

    pub fn is_brush(self) -> bool {
        matches!(
            self,
            Self::PopOutBrush | Self::ClipBrush | Self::EraserBrush | Self::RestoreBrush
        )
    }
}

#[derive(Clone)]
pub struct UndoSnapshot {
    pub composition: TokenComposition,
    pub masks: PortraitMasks,
}

#[derive(Clone, Debug)]
pub struct OverlayDirNode {
    pub name: String,
    pub path: PathBuf,
    pub subdirs: Vec<OverlayDirNode>,
    pub files: Vec<PathBuf>,
}

pub struct ThumbLoadMsg {
    pub path: PathBuf,
    pub thumb: RgbaImage,
    pub loaded: usize,
    pub total: usize,
}

pub enum AsyncUiEvent {
    PickedOpenPdf(Option<PathBuf>),
    PickedSaveToken {
        path: Option<PathBuf>,
        suffix_snapshot: String,
    },
    PickedSaveFoundry(Option<PathBuf>),
    PickedSwarmDir(Option<PathBuf>),
    SwarmExportDone(Result<(usize, PathBuf), String>),
    PickedSavePreset(Option<PathBuf>),
    PickedLoadPreset(Option<PathBuf>),
    PickedPortraitImage(Option<PathBuf>),
    PickedBackgroundImage(Option<PathBuf>),
    ClipboardPasted(Result<ClipboardPayload, String>),
    ScreenCaptured(Result<Option<(RgbaImage, CaptureRect)>, String>),
    LocaleLoaded(String, I18n),
    AiBgRemoved {
        mask: GrayImage,
        backend: String,
    },
    AiModelDownloaded(Result<(u64, PathBuf), String>),
}

pub struct TokenToolApp {
    pub paths: AppPaths,
    pub config: AppConfig,
    pub i18n: I18n,
    pub active_layer: ActiveLayer,
    pub open_section: AccordionSection,

    // Interactive editing tools & masks
    pub active_tool: CanvasTool,
    pub brush_radius: f32,
    pub brush_hardness: f32,
    pub wand_tolerance: f32,
    pub wand_contiguous: bool,
    pub wand_feather: f32,
    pub lasso_points: Vec<(f32, f32)>,
    pub last_brush_pt: Option<(f32, f32)>,
    pub stroke_undo_pushed: bool,
    pub portrait_masks: PortraitMasks,

    // Undo / Redo stacks
    pub undo_stack: VecDeque<UndoSnapshot>,
    pub redo_stack: VecDeque<UndoSnapshot>,

    // Layer images & GPU textures
    pub portrait_image: Option<RgbaImage>,
    pub portrait_tex: Option<TextureHandle>,
    pub popout_tex: Option<TextureHandle>,
    pub portrait_display_dirty: bool,
    pub background_image: Option<RgbaImage>,
    pub background_tex: Option<TextureHandle>,
    pub current_overlay: Option<LoadedOverlay>,
    pub overlay_tex: Option<TextureHandle>,
    pub overlay_tint_dirty: bool,
    pub preview_image: Option<RgbaImage>,
    pub preview_tex: Option<TextureHandle>,
    pub preview_est_bytes: Option<usize>,
    pub preview_dirty: bool,
    pub last_canvas_size: (u32, u32),
    pub checker_tex: Option<TextureHandle>,

    // Sidebar UI helpers
    pub overlay_search: String,
    pub swarm_count: usize,
    pub swarm_use_letters: bool,
    pub swarm_cycle_tints: bool,
    pub preset_name_input: String,

    // Overlay tree & background thumbnail loader
    pub overlay_tree: OverlayDirNode,
    pub overlay_thumbs: HashMap<PathBuf, TextureHandle>,
    pub thumb_rx: Option<Receiver<ThumbLoadMsg>>,
    pub thumb_loaded: usize,
    pub thumb_total: usize,

    // Async dialog / screen capture / clipboard / i18n worker channel
    pub async_tx: Sender<AsyncUiEvent>,
    pub async_rx: Receiver<AsyncUiEvent>,
    pub dialog_in_flight: bool,
    pub capture_in_flight: bool,

    // Secondary in-app windows / modals
    pub manage_overlays: Option<ManageOverlaysState>,
    pub pdf_viewer: Option<PdfViewerState>,
    pub batch_factory: Option<BatchFactoryState>,
    pub frame_studio: Option<FrameStudioState>,
    pub print_sheet: Option<PrintSheetState>,
    pub anim_studio: Option<AnimStudioState>,
    pub show_credits: bool,
    pub show_reset_confirm: bool,

    // AI / Smart Cutout status & tuning
    pub ai_bg_sensitivity: f32,
    pub ai_bg_busy: bool,
    pub ai_backend_status: AiBgBackendStatus,

    // UI status message (uses std::time::Instant to avoid ever nesting egui Context locks)
    pub status_msg: Option<(String, std::time::Instant)>,
}

impl TokenToolApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let jimage = discover_installed_jimage();
        if let Some(ref jimg) = jimage {
            if let Ok(Some(font_bytes)) =
                tokentool_assets::extract_jimage_entry(jimg, "net/rptools/tokentool/fonts/Horta.ttf")
            {
                let mut fonts = egui::FontDefinitions::default();
                fonts.font_data.insert(
                    "Horta".to_owned(),
                    Arc::new(egui::FontData::from_owned(font_bytes)),
                );
                fonts
                    .families
                    .insert(egui::FontFamily::Name("Horta".into()), vec!["Horta".to_owned()]);
                cc.egui_ctx.set_fonts(fonts);
            }
        }

        let initial_paths = AppPaths::discover(None);
        let config = load_config(&initial_paths);
        let paths = AppPaths::discover(config.custom_overlay_dir.as_deref());
        let _ = paths.ensure_dirs();

        let has_overlays = WalkDir::new(&paths.overlays_dir)
            .into_iter()
            .filter_map(Result::ok)
            .any(|e| e.path().is_file() && is_supported_overlay_path(e.path()));
        if !has_overlays {
            if let Ok(count) = tokentool_assets::restore_default_overlays(&paths.overlays_dir) {
                tracing::info!("Installed {count} default overlays from TokenTool JImage");
            }
        }

        let i18n = I18n::load_for_locale(&config.locale, jimage.as_deref());

        let portrait_image = if paths.last_portrait_path().is_file() {
            image::open(paths.last_portrait_path())
                .ok()
                .map(|i| i.to_rgba8())
                .or_else(|| Some(default_demo_portrait()))
        } else {
            Some(default_demo_portrait())
        };

        let background_image = if paths.last_background_path().is_file() {
            image::open(paths.last_background_path())
                .ok()
                .map(|i| i.to_rgba8())
        } else {
            None
        };

        let current_overlay = config
            .composition
            .overlay_path
            .as_deref()
            .filter(|p| p.is_file())
            .and_then(|p| load_overlay(p).ok())
            .or_else(|| Some(default_demo_overlay(&paths.overlays_dir)));

        let overlay_tree = scan_overlay_tree(&paths.overlays_dir);
        let ai_backend_status = detect_ai_bg_status(&paths.ai_models_dir());
        let (async_tx, async_rx) = mpsc::channel();

        let mut app = Self {
            paths,
            config,
            i18n,
            active_layer: ActiveLayer::Portrait,
            open_section: AccordionSection::Overlay,
            active_tool: CanvasTool::Move,
            brush_radius: 26.0,
            brush_hardness: 0.72,
            wand_tolerance: 18.0,
            wand_contiguous: true,
            wand_feather: 1.5,
            lasso_points: Vec::new(),
            last_brush_pt: None,
            stroke_undo_pushed: false,
            portrait_masks: PortraitMasks::default(),
            undo_stack: VecDeque::with_capacity(MAX_UNDO_HISTORY),
            redo_stack: VecDeque::with_capacity(MAX_UNDO_HISTORY),
            portrait_image,
            portrait_tex: None,
            popout_tex: None,
            portrait_display_dirty: true,
            background_image,
            background_tex: None,
            current_overlay,
            overlay_tex: None,
            overlay_tint_dirty: true,
            preview_image: None,
            preview_tex: None,
            preview_est_bytes: None,
            preview_dirty: true,
            last_canvas_size: (571, 769),
            checker_tex: None,
            overlay_search: String::new(),
            swarm_count: 4,
            swarm_use_letters: false,
            swarm_cycle_tints: false,
            preset_name_input: String::new(),
            overlay_tree,
            overlay_thumbs: HashMap::new(),
            thumb_rx: None,
            thumb_loaded: 0,
            thumb_total: 0,
            async_tx,
            async_rx,
            dialog_in_flight: false,
            capture_in_flight: false,
            manage_overlays: None,
            pdf_viewer: None,
            batch_factory: None,
            frame_studio: None,
            print_sheet: None,
            anim_studio: None,
            show_credits: false,
            show_reset_confirm: false,
            ai_bg_sensitivity: 0.50,
            ai_bg_busy: false,
            ai_backend_status,
            status_msg: None,
        };

        app.start_thumbnail_cache_loader(cc.egui_ctx.clone());
        app
    }

    pub fn set_status(&mut self, _ctx: &egui::Context, msg: impl Into<String>) {
        self.status_msg = Some((
            msg.into(),
            std::time::Instant::now() + std::time::Duration::from_secs(4),
        ));
    }

    pub fn push_undo_snapshot(&mut self) {
        let snap = UndoSnapshot {
            composition: self.config.composition.clone(),
            masks: self.portrait_masks.clone(),
        };
        if self.undo_stack.len() >= MAX_UNDO_HISTORY {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(snap);
        self.redo_stack.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo(&mut self, ctx: &egui::Context) {
        let Some(prev) = self.undo_stack.pop_back() else {
            return;
        };
        let cur = UndoSnapshot {
            composition: self.config.composition.clone(),
            masks: self.portrait_masks.clone(),
        };
        if self.redo_stack.len() >= MAX_UNDO_HISTORY {
            self.redo_stack.pop_front();
        }
        self.redo_stack.push_back(cur);
        self.apply_undo_snapshot(ctx, prev);
        self.set_status(ctx, "Undo");
    }

    pub fn redo(&mut self, ctx: &egui::Context) {
        let Some(next) = self.redo_stack.pop_back() else {
            return;
        };
        let cur = UndoSnapshot {
            composition: self.config.composition.clone(),
            masks: self.portrait_masks.clone(),
        };
        if self.undo_stack.len() >= MAX_UNDO_HISTORY {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(cur);
        self.apply_undo_snapshot(ctx, next);
        self.set_status(ctx, "Redo");
    }

    fn apply_undo_snapshot(&mut self, ctx: &egui::Context, snap: UndoSnapshot) {
        let overlay_changed = self.config.composition.overlay_path != snap.composition.overlay_path;
        self.config.composition = snap.composition;
        self.portrait_masks = snap.masks;
        if overlay_changed {
            if let Some(p) = self.config.composition.overlay_path.clone() {
                if p.is_file() {
                    if let Ok(loaded) = load_overlay(&p) {
                        self.current_overlay = Some(loaded);
                    }
                }
            }
        }
        self.overlay_tint_dirty = true;
        self.portrait_display_dirty = true;
        self.preview_dirty = true;
        ctx.request_repaint();
    }

    pub fn run_auto_corner_bg_remove(&mut self, ctx: &egui::Context) {
        if self.portrait_image.is_none() {
            self.set_status(ctx, "No portrait image loaded");
            return;
        }
        self.push_undo_snapshot();
        let mask = auto_corner_remove_bg(
            self.portrait_image.as_ref().unwrap(),
            self.wand_tolerance,
            self.wand_feather,
        );
        self.portrait_masks.erase_mask = Some(mask);
        self.portrait_display_dirty = true;
        self.preview_dirty = true;
        self.set_status(ctx, "Auto-removed portrait background (Ctrl+Z to undo)");
    }

    pub fn run_auto_popout(&mut self, ctx: &egui::Context) {
        if self.portrait_image.is_none() {
            self.set_status(ctx, "No portrait image loaded");
            return;
        }
        self.push_undo_snapshot();
        let (new_erase, pop) = compute_auto_popout_mask(
            self.portrait_image.as_ref().unwrap(),
            self.portrait_masks.erase_mask.as_ref(),
            &self.config.composition,
        );
        if let Some(em) = new_erase {
            self.portrait_masks.erase_mask = Some(em);
        }
        self.portrait_masks.popout_mask = Some(pop);
        self.portrait_display_dirty = true;
        self.preview_dirty = true;
        self.set_status(
            ctx,
            "Applied 3D Auto Pop-Out (refine with Pop-Out/Clip brush or Ctrl+Z to undo)",
        );
    }

    pub fn run_smart_ai_bg_remove(&mut self, ctx: &egui::Context) {
        if self.ai_bg_busy {
            return;
        }
        let Some(port) = self.portrait_image.clone() else {
            self.set_status(ctx, "No portrait image loaded");
            return;
        };
        self.ai_bg_busy = true;
        let ai_dir = self.paths.ai_models_dir();
        let sens = self.ai_bg_sensitivity;
        let tx = self.async_tx.clone();
        let ctx_c = ctx.clone();
        self.set_status(ctx, "Running Smart AI background cutout...");
        std::thread::spawn(move || {
            let (mask, backend) = smart_ai_remove_bg(&port, Some(&ai_dir), sens);
            let _ = tx.send(AsyncUiEvent::AiBgRemoved { mask, backend });
            ctx_c.request_repaint();
        });
    }

    pub fn download_u2netp_model_async(&mut self, ctx: &egui::Context) {
        if self.ai_bg_busy {
            return;
        }
        self.ai_bg_busy = true;
        let dest = self.paths.ai_models_dir().join(DEFAULT_ONNX_MODEL_FILENAME);
        let tx = self.async_tx.clone();
        let ctx_c = ctx.clone();
        self.set_status(ctx, "Downloading U2NetP ONNX model (~4.7 MB)...");
        std::thread::spawn(move || {
            let res = tokentool_platform::download_file_to(DEFAULT_ONNX_MODEL_URL, &dest)
                .map(|bytes| (bytes, dest));
            let _ = tx.send(AsyncUiEvent::AiModelDownloaded(res));
            ctx_c.request_repaint();
        });
    }

    pub fn run_smart_auto_frame(&mut self, ctx: &egui::Context, focus: SmartFrameFocus) {
        let Some(ref port) = self.portrait_image else {
            self.set_status(ctx, "No portrait image loaded");
            return;
        };
        let fw = self.config.composition.overlay_width.max(1);
        let fh = self.config.composition.overlay_height.max(1);
        let res = smart_auto_frame(port, self.portrait_masks.erase_mask.as_ref(), fw, fh, focus);
        self.push_undo_snapshot();
        self.active_layer = ActiveLayer::Portrait;
        self.config.composition.portrait_transform = res.transform;
        self.preview_dirty = true;
        self.set_status(ctx, "Smart-framed portrait head & shoulders (Ctrl+Z to undo)");
    }

    pub fn open_frame_studio(&mut self) {
        if self.frame_studio.is_none() {
            self.frame_studio = Some(FrameStudioState::new());
        }
    }

    pub fn open_print_sheet(&mut self) {
        if self.print_sheet.is_none() {
            let init_dir = self
                .config
                .last_save_file
                .as_deref()
                .and_then(|p| p.parent())
                .map(PathBuf::from);
            let mut ps = PrintSheetState::new(init_dir);
            let token_img = self.render_export_token();
            ps.add_token(self.config.save_options.token_name.clone(), token_img, 1);
            self.print_sheet = Some(ps);
        }
    }

    pub fn open_anim_studio(&mut self) {
        if self.anim_studio.is_none() {
            let init_dir = self
                .config
                .last_save_file
                .as_deref()
                .and_then(|p| p.parent())
                .map(PathBuf::from);
            self.anim_studio = Some(AnimStudioState::new(init_dir));
        }
    }

    pub fn apply_procedural_overlay(
        &mut self,
        ctx: &egui::Context,
        overlay: LoadedOverlay,
        saved_path: Option<PathBuf>,
    ) {
        self.push_undo_snapshot();
        self.current_overlay = Some(overlay);
        self.config.composition.overlay_path = saved_path.clone();
        self.overlay_tex = None;
        self.overlay_tint_dirty = true;
        self.preview_dirty = true;
        if let Some(p) = saved_path {
            self.refresh_overlay_tree(ctx);
            self.set_status(ctx, format!("Saved & applied overlay {}", p.display()));
        } else {
            self.set_status(ctx, "Applied procedural frame to canvas");
        }
    }

    pub fn fit_active_layer(&mut self, fill: bool) {
        let (fw, fh) = (
            self.config.composition.overlay_width,
            self.config.composition.overlay_height,
        );
        let dims = match self.active_layer {
            ActiveLayer::Portrait => self.portrait_image.as_ref().map(|i| i.dimensions()),
            ActiveLayer::Background => self.background_image.as_ref().map(|i| i.dimensions()),
        };
        if let Some((iw, ih)) = dims {
            self.push_undo_snapshot();
            *self.active_transform_mut() = LayerTransform::fit_to_frame(iw, ih, fw, fh, fill);
            self.preview_dirty = true;
        }
    }

    pub fn poll_async_events(&mut self, ctx: &egui::Context) {
        let mut events = Vec::new();
        while let Ok(ev) = self.async_rx.try_recv() {
            events.push(ev);
        }
        for ev in events {
            match ev {
                AsyncUiEvent::PickedOpenPdf(path_opt) => {
                    self.dialog_in_flight = false;
                    if let Some(p) = path_opt {
                        self.open_pdf_file(ctx, &p);
                    }
                }
                AsyncUiEvent::PickedSaveToken {
                    path,
                    suffix_snapshot,
                } => {
                    self.dialog_in_flight = false;
                    if let Some(chosen) = path {
                        self.finish_save_token(ctx, chosen, suffix_snapshot);
                    }
                }
                AsyncUiEvent::PickedSaveFoundry(path_opt) => {
                    self.dialog_in_flight = false;
                    if let Some(chosen) = path_opt {
                        self.finish_save_foundry_ring(ctx, chosen);
                    }
                }
                AsyncUiEvent::PickedSwarmDir(dir_opt) => {
                    if let Some(dir) = dir_opt {
                        self.start_swarm_export_worker(ctx, dir);
                    } else {
                        self.dialog_in_flight = false;
                    }
                }
                AsyncUiEvent::SwarmExportDone(res) => {
                    self.dialog_in_flight = false;
                    match res {
                        Ok((n, dir)) => {
                            self.set_status(ctx, format!("Exported {n} swarm tokens to {}", dir.display()));
                        }
                        Err(e) => {
                            self.set_status(ctx, format!("Swarm export failed: {e}"));
                        }
                    }
                }
                AsyncUiEvent::PickedSavePreset(path_opt) => {
                    self.dialog_in_flight = false;
                    if let Some(p) = path_opt {
                        let name = p
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("Custom Style")
                            .to_string();
                        let preset = StylePreset::from_current(
                            name,
                            &self.config.composition,
                            &self.config.save_options,
                        );
                        match save_style_preset(&p, &preset) {
                            Ok(()) => self.set_status(ctx, format!("Saved preset {}", p.display())),
                            Err(e) => self.set_status(ctx, format!("Preset save error: {e}")),
                        }
                    }
                }
                AsyncUiEvent::PickedLoadPreset(path_opt) => {
                    self.dialog_in_flight = false;
                    if let Some(p) = path_opt {
                        match load_style_preset(&p) {
                            Ok(preset) => {
                                self.apply_style_preset(ctx, &preset);
                            }
                            Err(e) => self.set_status(ctx, format!("Preset load error: {e}")),
                        }
                    }
                }
                AsyncUiEvent::PickedPortraitImage(path_opt) => {
                    self.dialog_in_flight = false;
                    if let Some(p) = path_opt {
                        if let Some(parent) = p.parent() {
                            self.config.last_portrait_dir = Some(parent.to_path_buf());
                        }
                        self.load_file_into_layer(ctx, &p, Some(ActiveLayer::Portrait));
                    }
                }
                AsyncUiEvent::PickedBackgroundImage(path_opt) => {
                    self.dialog_in_flight = false;
                    if let Some(p) = path_opt {
                        if let Some(parent) = p.parent() {
                            self.config.last_background_dir = Some(parent.to_path_buf());
                        }
                        self.load_file_into_layer(ctx, &p, Some(ActiveLayer::Background));
                    }
                }
                AsyncUiEvent::ClipboardPasted(res) => match res {
                    Ok(ClipboardPayload::Files(files)) => {
                        for f in files {
                            self.load_file_into_layer(ctx, &f, None);
                        }
                    }
                    Ok(ClipboardPayload::Image(img)) => {
                        self.load_image_into_active_layer(ctx, img, None);
                    }
                    Ok(ClipboardPayload::ImageFromUrl {
                        image,
                        suggested_name,
                    }) => {
                        self.load_image_into_active_layer(ctx, image, Some(&suggested_name));
                    }
                    Ok(ClipboardPayload::Empty) => {
                        self.set_status(ctx, "Clipboard has no image, file, or image URL");
                    }
                    Err(e) => {
                        self.set_status(ctx, format!("Paste failed: {e}"));
                    }
                },
                AsyncUiEvent::ScreenCaptured(res) => {
                    self.capture_in_flight = false;
                    match res {
                        Ok(Some((img, rect))) => {
                            self.config.window_region_selector = Some(WindowGeometry {
                                x: rect.x as f32,
                                y: rect.y as f32,
                                width: rect.width as f32,
                                height: rect.height as f32,
                            });
                            self.load_image_into_active_layer(ctx, img, None);
                            self.set_status(ctx, "Captured screen region");
                        }
                        Ok(None) => {
                            self.set_status(ctx, "Screen capture cancelled");
                        }
                        Err(e) => {
                            self.set_status(ctx, format!("Screen capture failed: {e}"));
                        }
                    }
                }
                AsyncUiEvent::LocaleLoaded(code, bundle) => {
                    self.config.locale = code;
                    self.i18n = bundle;
                    self.set_status(ctx, "Language updated");
                }
                AsyncUiEvent::AiBgRemoved { mask, backend } => {
                    self.ai_bg_busy = false;
                    self.push_undo_snapshot();
                    self.portrait_masks.erase_mask = Some(mask);
                    self.portrait_display_dirty = true;
                    self.preview_dirty = true;
                    self.set_status(
                        ctx,
                        format!("Smart BG removed via {backend} (Ctrl+Z to undo)"),
                    );
                }
                AsyncUiEvent::AiModelDownloaded(res) => {
                    self.ai_bg_busy = false;
                    self.ai_backend_status = detect_ai_bg_status(&self.paths.ai_models_dir());
                    match res {
                        Ok((bytes, path)) => {
                            let mb = bytes as f64 / (1024.0 * 1024.0);
                            self.set_status(
                                ctx,
                                format!("Downloaded AI model ({mb:.1} MB) -> {}", path.display()),
                            );
                        }
                        Err(e) => {
                            self.set_status(ctx, format!("AI model download failed: {e}"));
                        }
                    }
                }
            }
        }
    }

    pub fn apply_style_preset(&mut self, ctx: &egui::Context, preset: &StylePreset) {
        self.push_undo_snapshot();
        preset.apply_to(&mut self.config.composition, &mut self.config.save_options);
        if let Some(ref ov_path) = self.config.composition.overlay_path.clone() {
            if ov_path.is_file() {
                if let Ok(loaded) = load_overlay(ov_path) {
                    self.current_overlay = Some(loaded);
                }
            }
        }
        self.overlay_tint_dirty = true;
        self.portrait_display_dirty = true;
        self.preview_dirty = true;
        self.set_status(ctx, format!("Applied preset '{}'", preset.name));
    }

    pub fn open_batch_factory(&mut self) {
        if self.batch_factory.is_none() {
            let init_dir = self
                .config
                .last_save_file
                .as_deref()
                .and_then(|p| p.parent())
                .map(Path::to_path_buf);
            self.batch_factory = Some(BatchFactoryState::new(
                self.config.save_options.token_format,
                init_dir,
            ));
        }
    }

    pub fn open_pdf_dialog_async(&mut self, ctx: &egui::Context) {
        if self.dialog_in_flight {
            return;
        }
        self.dialog_in_flight = true;
        let init_dir = self.config.pdf.last_pdf_dir.clone();
        let tx = self.async_tx.clone();
        let ctx_c = ctx.clone();
        std::thread::spawn(move || {
            let picked = tokentool_platform::pick_open_pdf(init_dir.as_deref());
            let _ = tx.send(AsyncUiEvent::PickedOpenPdf(picked));
            ctx_c.request_repaint();
        });
    }

    pub fn open_portrait_dialog_async(&mut self, ctx: &egui::Context) {
        if self.dialog_in_flight {
            return;
        }
        self.dialog_in_flight = true;
        let init_dir = self.config.last_portrait_dir.clone();
        let tx = self.async_tx.clone();
        let ctx_c = ctx.clone();
        std::thread::spawn(move || {
            let picked =
                tokentool_platform::pick_open_image("Select Portrait Image", init_dir.as_deref());
            let _ = tx.send(AsyncUiEvent::PickedPortraitImage(picked));
            ctx_c.request_repaint();
        });
    }

    pub fn open_background_dialog_async(&mut self, ctx: &egui::Context) {
        if self.dialog_in_flight {
            return;
        }
        self.dialog_in_flight = true;
        let init_dir = self.config.last_background_dir.clone();
        let tx = self.async_tx.clone();
        let ctx_c = ctx.clone();
        std::thread::spawn(move || {
            let picked =
                tokentool_platform::pick_open_image("Select Background Image", init_dir.as_deref());
            let _ = tx.send(AsyncUiEvent::PickedBackgroundImage(picked));
            ctx_c.request_repaint();
        });
    }

    pub fn open_foundry_ring_save_async(&mut self, ctx: &egui::Context) {
        if self.dialog_in_flight {
            return;
        }
        if self.portrait_image.is_none() {
            self.set_status(ctx, "Load a portrait image first");
            return;
        }
        self.dialog_in_flight = true;
        let init_dir = self
            .config
            .last_save_file
            .as_deref()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf);
        let init_name = format!(
            "{}_foundry_ring.{}",
            self.config.save_options.token_name,
            self.config.save_options.token_format.extension()
        );
        let fmt = self.config.save_options.token_format;
        let tx = self.async_tx.clone();
        let ctx_c = ctx.clone();
        std::thread::spawn(move || {
            let picked =
                tokentool_platform::pick_save_token(init_dir.as_deref(), &init_name, fmt, false);
            let _ = tx.send(AsyncUiEvent::PickedSaveFoundry(picked));
            ctx_c.request_repaint();
        });
    }

    fn finish_save_foundry_ring(&mut self, ctx: &egui::Context, chosen: PathBuf) {
        let Some(ref port) = self.portrait_image else {
            return;
        };
        let target_sz = self
            .config
            .composition
            .overlay_width
            .max(self.config.composition.overlay_height)
            .max(256);
        let img = compose_foundry_dynamic_subject(
            &self.config.composition,
            port,
            Some(&self.portrait_masks),
            target_sz,
            0.80,
        );
        let ext = chosen.extension().and_then(|e| e.to_str()).unwrap_or("webp");
        let fmt = OutputImageFormat::from_extension(ext).unwrap_or(OutputImageFormat::Webp);
        match write_image_file_with_quality(&img, fmt, self.config.composition.export_quality, &chosen)
        {
            Ok(()) => {
                self.config.last_save_file = Some(chosen.clone());
                self.set_status(ctx, format!("Exported Foundry Dynamic Ring: {}", chosen.display()));
            }
            Err(e) => {
                self.set_status(ctx, format!("Foundry export error: {e}"));
            }
        }
    }

    pub fn open_swarm_export_async(&mut self, ctx: &egui::Context) {
        if self.dialog_in_flight {
            return;
        }
        self.dialog_in_flight = true;
        let init_dir = self
            .config
            .last_save_file
            .as_deref()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf);
        let tx = self.async_tx.clone();
        let ctx_c = ctx.clone();
        std::thread::spawn(move || {
            let dir = tokentool_platform::pick_export_folder(init_dir.as_deref());
            let _ = tx.send(AsyncUiEvent::PickedSwarmDir(dir));
            ctx_c.request_repaint();
        });
    }

    fn start_swarm_export_worker(&mut self, ctx: &egui::Context, out_dir: PathBuf) {
        let comp = self.config.composition.clone();
        let overlay = self.current_overlay.clone();
        let bg = self.background_image.clone();
        let port = self.portrait_image.clone();
        let masks = self.portrait_masks.clone();
        let canvas_sz = self.last_canvas_size;
        let base_name = self.config.save_options.token_name.clone();
        let fmt = self.config.save_options.token_format;
        let count = self.swarm_count;
        let use_letters = self.swarm_use_letters;
        let cycle_tints = self.swarm_cycle_tints;
        let tx = self.async_tx.clone();
        let ctx_c = ctx.clone();
        self.set_status(ctx, format!("Generating {count} swarm variants..."));

        std::thread::spawn(move || {
            let res = export_swarm_variants(
                &comp,
                overlay.as_ref(),
                bg.as_ref(),
                port.as_ref(),
                Some(&masks),
                canvas_sz,
                &out_dir,
                &base_name,
                fmt,
                count,
                use_letters,
                cycle_tints,
            )
            .map(|v| (v.len(), out_dir))
            .map_err(|e| e.to_string());
            let _ = tx.send(AsyncUiEvent::SwarmExportDone(res));
            ctx_c.request_repaint();
        });
    }

    pub fn open_save_preset_async(&mut self, ctx: &egui::Context) {
        if self.dialog_in_flight {
            return;
        }
        self.dialog_in_flight = true;
        let name = if self.preset_name_input.trim().is_empty() {
            "custom_style.ttstyle".to_string()
        } else {
            format!("{}.ttstyle", tokentool_core::clean_file_name(&self.preset_name_input))
        };
        let tx = self.async_tx.clone();
        let ctx_c = ctx.clone();
        std::thread::spawn(move || {
            let p = tokentool_platform::pick_save_style_preset(None, &name);
            let _ = tx.send(AsyncUiEvent::PickedSavePreset(p));
            ctx_c.request_repaint();
        });
    }

    pub fn open_load_preset_async(&mut self, ctx: &egui::Context) {
        if self.dialog_in_flight {
            return;
        }
        self.dialog_in_flight = true;
        let tx = self.async_tx.clone();
        let ctx_c = ctx.clone();
        std::thread::spawn(move || {
            let p = tokentool_platform::pick_open_style_preset(None);
            let _ = tx.send(AsyncUiEvent::PickedLoadPreset(p));
            ctx_c.request_repaint();
        });
    }

    pub fn start_screen_capture_async(&mut self, ctx: &egui::Context) {
        if self.capture_in_flight {
            return;
        }
        self.capture_in_flight = true;
        let initial = initial_capture_rect(self.config.window_region_selector);
        let tx = self.async_tx.clone();
        let ctx_c = ctx.clone();
        self.set_status(
            ctx,
            "Position green frame & press Enter or click Capture (Esc cancels)",
        );
        std::thread::spawn(move || {
            let res = tokentool_platform::open_native_region_selector(initial)
                .map_err(|e| e.to_string());
            let _ = tx.send(AsyncUiEvent::ScreenCaptured(res));
            ctx_c.request_repaint();
        });
    }

    pub fn switch_locale_async(&mut self, ctx: &egui::Context, code: &str) {
        let code_owned = code.to_string();
        let tx = self.async_tx.clone();
        let ctx_c = ctx.clone();
        std::thread::spawn(move || {
            let jimg = discover_installed_jimage();
            let bundle = I18n::load_for_locale(&code_owned, jimg.as_deref());
            let _ = tx.send(AsyncUiEvent::LocaleLoaded(code_owned, bundle));
            ctx_c.request_repaint();
        });
    }

    pub fn ensure_checker_texture(&mut self, ctx: &egui::Context) -> TextureHandle {
        if let Some(ref tex) = self.checker_tex {
            return tex.clone();
        }
        let sz = 20usize;
        let mut pixels = vec![egui::Color32::WHITE; sz * sz];
        for y in 0..sz {
            for x in 0..sz {
                let dark = ((x / 10) + (y / 10)) % 2 == 1;
                pixels[y * sz + x] = if dark {
                    egui::Color32::from_rgb(204, 204, 204)
                } else {
                    egui::Color32::from_rgb(245, 245, 245)
                };
            }
        }
        let img = ColorImage {
            size: [sz, sz],
            pixels,
        };
        let tex = ctx.load_texture(
            "checker_grid",
            img,
            TextureOptions {
                magnification: egui::TextureFilter::Nearest,
                minification: egui::TextureFilter::Nearest,
                wrap_mode: egui::TextureWrapMode::Repeat,
                mipmap_mode: None,
            },
        );
        self.checker_tex = Some(tex.clone());
        tex
    }

    pub fn start_thumbnail_cache_loader(&mut self, ctx: egui::Context) {
        let mut all_files = Vec::new();
        collect_tree_files(&self.overlay_tree, &mut all_files);
        for recent in &self.config.recent_overlays {
            if recent.is_file() && !all_files.contains(recent) {
                all_files.push(recent.clone());
            }
        }
        self.thumb_loaded = 0;
        self.thumb_total = all_files.len();
        let cache_dir = self.paths.thumbs_cache_dir.clone();
        let (tx, rx) = mpsc::channel();
        self.thumb_rx = Some(rx);

        std::thread::spawn(move || {
            let cache = OverlayThumbCache::new(cache_dir);
            let total = all_files.len();
            for (idx, path) in all_files.into_iter().enumerate() {
                if let Ok(thumb) = cache.get_or_generate(&path) {
                    if tx
                        .send(ThumbLoadMsg {
                            path,
                            thumb,
                            loaded: idx + 1,
                            total,
                        })
                        .is_err()
                    {
                        break;
                    }
                    if idx % 6 == 0 || idx + 1 == total {
                        ctx.request_repaint();
                    }
                }
            }
        });
    }

    pub fn poll_thumbnail_loader(&mut self, ctx: &egui::Context) {
        let mut finished = false;
        if let Some(ref rx) = self.thumb_rx {
            let mut processed = 0;
            while processed < 16 {
                match rx.try_recv() {
                    Ok(msg) => {
                        let tex = rgba_to_texture(
                            ctx,
                            &format!("ov_thumb_{}", msg.path.display()),
                            &msg.thumb,
                        );
                        self.overlay_thumbs.insert(msg.path, tex);
                        self.thumb_loaded = msg.loaded;
                        self.thumb_total = msg.total;
                        processed += 1;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        finished = true;
                        break;
                    }
                }
            }
        }
        if finished {
            self.thumb_rx = None;
        }
    }

    pub fn refresh_overlay_tree(&mut self, ctx: &egui::Context) {
        self.overlay_tree = scan_overlay_tree(&self.paths.overlays_dir);
        self.overlay_thumbs.clear();
        self.start_thumbnail_cache_loader(ctx.clone());
    }

    pub fn select_overlay_path(&mut self, ctx: &egui::Context, path: &Path) {
        match load_overlay(path) {
            Ok(loaded) => {
                self.push_undo_snapshot();
                self.config.composition.overlay_path = Some(path.to_path_buf());
                self.current_overlay = Some(loaded);
                self.overlay_tint_dirty = true;
                self.preview_dirty = true;
            }
            Err(e) => {
                tracing::error!("Failed to load overlay {:?}: {e}", path);
                self.set_status(ctx, format!("Failed to load overlay: {e}"));
            }
        }
    }

    pub fn set_portrait(
        &mut self,
        ctx: &egui::Context,
        img: RgbaImage,
        suggested_name: Option<&str>,
    ) {
        self.push_undo_snapshot();
        let (iw, ih) = img.dimensions();
        let (fw, fh) = (
            self.config.composition.overlay_width,
            self.config.composition.overlay_height,
        );
        self.portrait_image = Some(img);
        self.portrait_masks.clear_all();
        self.lasso_points.clear();
        self.config.composition.portrait_transform =
            LayerTransform::fit_to_frame(iw, ih, fw, fh, true);
        if let Some(name) = suggested_name {
            self.update_token_name_if_unnumbered(name);
        }
        self.portrait_display_dirty = true;
        self.preview_dirty = true;
        ctx.request_repaint();
    }

    pub fn set_background(&mut self, ctx: &egui::Context, img: RgbaImage) {
        self.push_undo_snapshot();
        self.background_tex = Some(rgba_to_texture(ctx, "active_background", &img));
        self.background_image = Some(img);
        self.config.composition.background_transform = LayerTransform::default();
        self.preview_dirty = true;
    }

    pub fn load_image_into_active_layer(
        &mut self,
        ctx: &egui::Context,
        img: RgbaImage,
        suggested_name: Option<&str>,
    ) {
        match self.active_layer {
            ActiveLayer::Portrait => self.set_portrait(ctx, img, suggested_name),
            ActiveLayer::Background => self.set_background(ctx, img),
        }
    }

    pub fn load_file_into_layer(
        &mut self,
        ctx: &egui::Context,
        path: &Path,
        target: Option<ActiveLayer>,
    ) {
        if path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("pdf"))
            .unwrap_or(false)
        {
            self.open_pdf_file(ctx, path);
            return;
        }
        let img = if path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("psd"))
            .unwrap_or(false)
        {
            load_overlay(path)
                .map(|o| o.overlay_rgba)
                .map_err(|e| e.to_string())
        } else {
            tokentool_core::open_rgba_image(path)
        };

        match img {
            Ok(rgba) => {
                let stem = path.file_stem().and_then(|s| s.to_str());
                let layer = target.unwrap_or(self.active_layer);
                self.active_layer = layer;
                self.load_image_into_active_layer(ctx, rgba, stem);
            }
            Err(e) => {
                tracing::error!("Could not load image {:?}: {e}", path);
                self.set_status(ctx, format!("Error loading image: {e}"));
            }
        }
    }

    pub fn open_pdf_file(&mut self, ctx: &egui::Context, path: &Path) {
        match PdfViewerState::open(
            path,
            self.config.pdf.save_format,
            self.config.pdf.min_export_dimension,
            self.config.pdf.last_export_dir.clone(),
        ) {
            Ok(viewer) => {
                if let Some(parent) = path.parent() {
                    self.config.pdf.last_pdf_dir = Some(parent.to_path_buf());
                }
                self.pdf_viewer = Some(viewer);
            }
            Err(e) => {
                tracing::error!("Error opening PDF {:?}: {e}", path);
                self.set_status(ctx, format!("Error opening PDF: {e}"));
            }
        }
    }

    pub fn update_token_name_if_unnumbered(&mut self, name: &str) {
        if !self.config.save_options.use_file_numbering {
            let cleaned = tokentool_core::clean_file_name(name);
            self.config.save_options.token_name = if cleaned.is_empty() {
                tokentool_core::DEFAULT_TOKEN_NAME.to_string()
            } else {
                cleaned
            };
        }
    }

    pub fn active_transform_mut(&mut self) -> &mut LayerTransform {
        match self.active_layer {
            ActiveLayer::Portrait => &mut self.config.composition.portrait_transform,
            ActiveLayer::Background => &mut self.config.composition.background_transform,
        }
    }

    pub fn ensure_layer_textures(&mut self, ctx: &egui::Context) {
        if self.portrait_display_dirty || self.portrait_tex.is_none() {
            self.portrait_display_dirty = false;
            if let Some(ref img) = self.portrait_image {
                let erased = if let Some(ref em) = self.portrait_masks.erase_mask {
                    apply_erase_mask(img, em, false)
                } else {
                    img.clone()
                };
                // Apply fast tone grading (skip heavy blur on live canvas quad if large; full preview shows blur)
                let mut canvas_fx = self.config.composition.portrait_effects;
                canvas_fx.blur_radius = 0.0;
                canvas_fx.glow_level = 0.0;
                let display = apply_portrait_effects(&erased, &canvas_fx);
                self.portrait_tex = Some(rgba_to_texture(ctx, "active_portrait", &display));

                if let Some(ref pop) = self.portrait_masks.popout_mask {
                    if self.portrait_masks.has_popout() && pop.dimensions() == display.dimensions() {
                        let (w, h) = display.dimensions();
                        let mut pop_img = RgbaImage::from_pixel(w, h, image::Rgba([0, 0, 0, 0]));
                        for y in 0..h {
                            for x in 0..w {
                                let m = pop.get_pixel(x, y)[0];
                                if m > 0 {
                                    let mut p = *display.get_pixel(x, y);
                                    if m < 255 {
                                        p[3] = ((p[3] as u32 * m as u32) / 255) as u8;
                                    }
                                    pop_img.put_pixel(x, y, p);
                                }
                            }
                        }
                        self.popout_tex = Some(rgba_to_texture(ctx, "active_popout", &pop_img));
                    } else {
                        self.popout_tex = None;
                    }
                } else {
                    self.popout_tex = None;
                }
            } else {
                self.portrait_tex = None;
                self.popout_tex = None;
            }
        }

        if self.background_tex.is_none() {
            if let Some(ref img) = self.background_image {
                self.background_tex = Some(rgba_to_texture(ctx, "active_background", img));
            }
        }

        if self.overlay_tint_dirty || self.overlay_tex.is_none() {
            self.overlay_tint_dirty = false;
            if let Some(ref ov) = self.current_overlay {
                let tinted = apply_overlay_tint(&ov.overlay_rgba, &self.config.composition.overlay_tint);
                self.overlay_tex = Some(rgba_to_texture(ctx, "active_overlay", &tinted));
            } else {
                self.overlay_tex = None;
            }
        }
    }

    /// Recomputes the 200x200 sidebar preview at capped preview resolution (<= 256px)
    /// so continuous drags & sliders stay 60 FPS even on 2048x2048 backgrounds.
    pub fn recompute_preview_if_dirty(&mut self, ctx: &egui::Context) {
        if !self.preview_dirty {
            return;
        }
        self.preview_dirty = false;

        let mut preview_comp = self.config.composition.clone();
        let max_side = preview_comp.overlay_width.max(preview_comp.overlay_height);
        let mut preview_canvas = self.last_canvas_size;
        if max_side > 256 {
            let scale = 256.0 / max_side as f64;
            preview_comp.overlay_width = ((preview_comp.overlay_width as f64) * scale)
                .round()
                .max(1.0) as u32;
            preview_comp.overlay_height = ((preview_comp.overlay_height as f64) * scale)
                .round()
                .max(1.0) as u32;
            preview_comp.portrait_transform.translate_x *= scale;
            preview_comp.portrait_transform.translate_y *= scale;
            preview_comp.portrait_transform.scale *= scale;
            preview_comp.background_transform.translate_x *= scale;
            preview_comp.background_transform.translate_y *= scale;
            preview_comp.background_transform.scale *= scale;
            preview_comp.portrait_effects.blur_radius *= scale as f32;
            preview_comp.overlay_tint.inner_shadow_blur *= scale as f32;
            preview_comp.portrait_effects.outer_shadow_blur *= scale as f32;
            preview_canvas = (
                ((preview_canvas.0 as f64) * scale).round().max(64.0) as u32,
                ((preview_canvas.1 as f64) * scale).round().max(64.0) as u32,
            );
        } else if !preview_comp.clip_portrait {
            let cmax = preview_canvas.0.max(preview_canvas.1);
            if cmax > 384 {
                let scale = 384.0 / cmax as f64;
                preview_comp.overlay_width = ((preview_comp.overlay_width as f64) * scale)
                    .round()
                    .max(1.0) as u32;
                preview_comp.overlay_height = ((preview_comp.overlay_height as f64) * scale)
                    .round()
                    .max(1.0) as u32;
                preview_comp.portrait_transform.translate_x *= scale;
                preview_comp.portrait_transform.translate_y *= scale;
                preview_comp.portrait_transform.scale *= scale;
                preview_comp.background_transform.translate_x *= scale;
                preview_comp.background_transform.translate_y *= scale;
                preview_comp.background_transform.scale *= scale;
                preview_canvas = (
                    ((preview_canvas.0 as f64) * scale).round().max(64.0) as u32,
                    ((preview_canvas.1 as f64) * scale).round().max(64.0) as u32,
                );
            }
        }

        let composed = compose_token_with_masks(
            &preview_comp,
            self.current_overlay.as_ref(),
            self.background_image.as_ref(),
            self.portrait_image.as_ref(),
            Some(&self.portrait_masks),
            preview_canvas,
        );
        // Fast approximate file size estimate at preview scale (extrapolated by pixel area ratio)
        let area_ratio = ((self.config.composition.overlay_width as f64
            * self.config.composition.overlay_height as f64)
            / (composed.width().max(1) as f64 * composed.height().max(1) as f64))
            .clamp(1.0, 25.0);
        self.preview_est_bytes = encode_image_bytes_with_quality(
            &composed,
            self.config.save_options.token_format,
            self.config.composition.export_quality,
        )
        .ok()
        .map(|b| ((b.len() as f64) * area_ratio.powf(0.85)).round() as usize);

        self.preview_tex = Some(rgba_to_texture(ctx, "token_preview", &composed));
        self.preview_image = Some(composed);
    }

    pub fn render_export_token(&self) -> RgbaImage {
        compose_token_for_export_with_masks(
            &self.config.composition,
            self.current_overlay.as_ref(),
            self.background_image.as_ref(),
            self.portrait_image.as_ref(),
            Some(&self.portrait_masks),
            self.last_canvas_size,
        )
    }

    pub fn render_export_portrait(&self) -> Option<RgbaImage> {
        let port = self.portrait_image.as_ref()?;
        let cleaned = if let Some(ref em) = self.portrait_masks.erase_mask {
            apply_erase_mask(port, em, true)
        } else {
            port.clone()
        };
        if self.config.save_options.use_background_on_drag
            && (self.config.composition.background_color[3] > 0 || self.background_image.is_some())
        {
            Some(compose_portrait_with_background(
                &cleaned,
                self.config.composition.background_color,
                self.background_image.as_ref(),
            ))
        } else {
            Some(cleaned)
        }
    }

    pub fn save_token_dialog(&mut self, ctx: &egui::Context) {
        if self.dialog_in_flight {
            return;
        }
        self.dialog_in_flight = true;

        let init_dir = self
            .config
            .last_save_file
            .as_deref()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf);
        let mut suffix_copy = self.config.save_options.file_name_suffix.clone();
        let suggested = build_output_path(
            Path::new(""),
            &self.config.save_options.token_name,
            self.config.save_options.token_format,
            self.config.save_options.use_file_numbering,
            &mut suffix_copy,
            false,
        );
        let init_name = if self.config.save_options.export_rptok {
            format!(
                "{}.rptok",
                suggested
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("token")
            )
        } else {
            suggested.to_string_lossy().into_owned()
        };
        let preferred_fmt = self.config.save_options.token_format;
        let tx = self.async_tx.clone();
        let ctx_c = ctx.clone();

        std::thread::spawn(move || {
            let chosen = tokentool_platform::pick_save_token(
                init_dir.as_deref(),
                &init_name,
                preferred_fmt,
                true,
            );
            let _ = tx.send(AsyncUiEvent::PickedSaveToken {
                path: chosen,
                suffix_snapshot: suffix_copy,
            });
            ctx_c.request_repaint();
        });
    }

    fn finish_save_token(&mut self, ctx: &egui::Context, chosen: PathBuf, suffix_copy: String) {
        let token_img = self.render_export_token();
        let ext = chosen
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        let res = if ext == "rptok" {
            let token_stem = chosen
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&self.config.save_options.token_name);
            let portrait = self.render_export_portrait();
            write_rptok_file(token_stem, &token_img, portrait.as_ref(), &chosen)
        } else {
            let fmt = OutputImageFormat::from_extension(&ext)
                .unwrap_or(self.config.save_options.token_format);
            self.config.save_options.token_format = fmt;
            write_image_file_with_quality(
                &token_img,
                fmt,
                self.config.composition.export_quality,
                &chosen,
            )
        };

        match res {
            Ok(()) => {
                if self.config.save_options.use_file_numbering {
                    self.config.save_options.file_name_suffix = suffix_copy;
                    let (_, next) = tokentool_core::format_numbered_stem(
                        &self.config.save_options.token_name,
                        &self.config.save_options.file_name_suffix,
                    );
                    self.config.save_options.file_name_suffix = next;
                } else if let Some(stem) = chosen.file_stem().and_then(|s| s.to_str()) {
                    self.update_token_name_if_unnumbered(stem);
                }
                self.config.last_save_file = Some(chosen.clone());
                if let Some(ov_path) = self.config.composition.overlay_path.clone() {
                    self.config.push_recent_overlay(ov_path);
                }
                self.set_status(ctx, format!("Saved {}", chosen.display()));
            }
            Err(e) => {
                tracing::error!("Failed saving token: {e}");
                self.set_status(ctx, format!("Save error: {e}"));
            }
        }
    }

    pub fn copy_token_to_clipboard(&mut self, ctx: &egui::Context) {
        let token_img = self.render_export_token();
        let tmp_path = build_output_path(
            &std::env::temp_dir(),
            &self.config.save_options.token_name,
            self.config.save_options.token_format,
            self.config.save_options.use_file_numbering,
            &mut self.config.save_options.file_name_suffix,
            true,
        );
        let written = write_image_file_with_quality(
            &token_img,
            self.config.save_options.token_format,
            self.config.composition.export_quality,
            &tmp_path,
        )
        .is_ok();
        match tokentool_platform::clipboard_copy_token(
            &token_img,
            written.then_some(tmp_path.as_path()),
        ) {
            Ok(()) => self.set_status(ctx, "Copied token image to clipboard"),
            Err(e) => self.set_status(ctx, format!("Copy failed: {e}")),
        }
    }

    pub fn paste_from_clipboard(&mut self, ctx: &egui::Context) {
        let tx = self.async_tx.clone();
        let ctx_c = ctx.clone();
        std::thread::spawn(move || {
            let res = tokentool_platform::clipboard_paste().map_err(|e| e.to_string());
            let _ = tx.send(AsyncUiEvent::ClipboardPasted(res));
            ctx_c.request_repaint();
        });
    }

    pub fn start_token_drag_out(&mut self, ctx: &egui::Context, secondary_drag: bool) {
        let token_img = self.render_export_token();
        let tmp_dir = std::env::temp_dir();
        let mut drag_files = Vec::new();

        if self.config.save_options.export_rptok {
            let mut tmp_suffix = self.config.save_options.file_name_suffix.clone();
            let base = build_output_path(
                &tmp_dir,
                &self.config.save_options.token_name,
                OutputImageFormat::Png,
                self.config.save_options.use_file_numbering,
                &mut tmp_suffix,
                true,
            );
            let rptok_path = base.with_extension("rptok");
            let portrait = self.render_export_portrait();
            if write_rptok_file(
                &self.config.save_options.token_name,
                &token_img,
                portrait.as_ref(),
                &rptok_path,
            )
            .is_ok()
            {
                drag_files.push(rptok_path);
                if self.config.save_options.use_file_numbering {
                    self.config.save_options.file_name_suffix = tmp_suffix;
                }
            }
        } else {
            let token_path = build_output_path(
                &tmp_dir,
                &self.config.save_options.token_name,
                self.config.save_options.token_format,
                self.config.save_options.use_file_numbering,
                &mut self.config.save_options.file_name_suffix,
                false,
            );
            if write_image_file_with_quality(
                &token_img,
                self.config.save_options.token_format,
                self.config.composition.export_quality,
                &token_path,
            )
            .is_ok()
            {
                drag_files.push(token_path);
            }

            let portrait_name = self.config.save_options.effective_portrait_name();
            let portrait_path = build_output_path(
                &tmp_dir,
                &portrait_name,
                self.config.save_options.portrait_format,
                self.config.save_options.use_file_numbering,
                &mut self.config.save_options.file_name_suffix,
                true,
            );
            if self.config.save_options.save_portrait_on_drag {
                if let Some(port_img) = self.render_export_portrait() {
                    let pfmt = if self.config.save_options.use_background_on_drag {
                        OutputImageFormat::Jpg
                    } else {
                        self.config.save_options.portrait_format
                    };
                    let ppath = portrait_path.with_extension(pfmt.extension());
                    if write_image_file_with_quality(
                        &port_img,
                        pfmt,
                        self.config.composition.export_quality,
                        &ppath,
                    )
                    .is_ok()
                    {
                        drag_files.push(ppath);
                    }
                }
            }
        }

        let drag_img = if secondary_drag {
            self.portrait_image.as_ref().unwrap_or(&token_img)
        } else {
            &token_img
        };

        match tokentool_platform::start_file_drag(&drag_files, Some(drag_img)) {
            Ok(true) => {
                if let Some(ov_path) = self.config.composition.overlay_path.clone() {
                    self.config.push_recent_overlay(ov_path);
                }
                self.set_status(ctx, "Token dragged out successfully");
            }
            Ok(false) => {}
            Err(e) => {
                self.set_status(ctx, format!("Drag-out unavailable: {e}"));
            }
        }
    }

    pub fn reset_all_settings(&mut self, ctx: &egui::Context) {
        self.push_undo_snapshot();
        self.config = AppConfig::default();
        self.portrait_image = Some(default_demo_portrait());
        self.portrait_masks.clear_all();
        self.lasso_points.clear();
        self.portrait_tex = None;
        self.popout_tex = None;
        self.portrait_display_dirty = true;
        self.background_image = None;
        self.background_tex = None;
        self.current_overlay = Some(default_demo_overlay(&self.paths.overlays_dir));
        self.overlay_tex = None;
        self.overlay_tint_dirty = true;
        self.active_layer = ActiveLayer::Portrait;
        self.active_tool = CanvasTool::Move;
        self.config.composition = TokenComposition::default();
        let _ = std::fs::remove_file(self.paths.last_portrait_path());
        let _ = std::fs::remove_file(self.paths.last_background_path());
        let _ = save_config(&self.paths, &self.config);
        self.preview_dirty = true;
        self.set_status(ctx, "All UI settings reset to defaults");
    }

    pub fn persist_on_exit(&mut self) {
        let _ = self.paths.ensure_dirs();
        if let Some(ref port) = self.portrait_image {
            let _ = port.save(self.paths.last_portrait_path());
        }
        if let Some(ref bg) = self.background_image {
            let _ = bg.save(self.paths.last_background_path());
        } else {
            let _ = std::fs::remove_file(self.paths.last_background_path());
        }
        if let Some(ref pdf) = self.pdf_viewer {
            self.config.pdf.save_format = pdf.save_format;
            self.config.pdf.min_export_dimension = pdf.min_dimension;
            self.config.pdf.last_export_dir = pdf.last_export_dir.clone();
        }
        let _ = save_config(&self.paths, &self.config);
    }
}

pub fn rgba_to_texture(ctx: &egui::Context, name: &str, img: &RgbaImage) -> TextureHandle {
    let (w, h) = img.dimensions();
    let color = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw());
    ctx.load_texture(name, color, TextureOptions::LINEAR)
}

pub fn scan_overlay_tree(root: &Path) -> OverlayDirNode {
    let name = root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("overlays")
        .to_string();
    let mut subdirs = Vec::new();
    let mut files = Vec::new();

    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.filter_map(Result::ok) {
            let p = entry.path();
            if p.is_dir() {
                subdirs.push(scan_overlay_tree(&p));
            } else if p.is_file() && is_supported_overlay_path(&p) {
                files.push(p);
            }
        }
    }
    subdirs.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));

    OverlayDirNode {
        name,
        path: root.to_path_buf(),
        subdirs,
        files,
    }
}

fn collect_tree_files(node: &OverlayDirNode, out: &mut Vec<PathBuf>) {
    for d in &node.subdirs {
        collect_tree_files(d, out);
    }
    out.extend(node.files.iter().cloned());
}
