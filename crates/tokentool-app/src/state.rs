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
#[cfg(not(target_arch = "wasm32"))]
use tokentool_core::{
    export_swarm_variants, is_supported_overlay_path, is_unsafe_unc_path, load_config,
    load_style_preset, read_project_file, save_config, save_style_preset,
    write_image_file_with_options, write_project_file, write_rptok_file, OverlayThumbCache,
    DEFAULT_ONNX_MODEL_FILENAME, DEFAULT_ONNX_MODEL_SHA256, DEFAULT_ONNX_MODEL_URL,
    MAX_ONNX_MODEL_BYTES, MAX_RMBG14_MODEL_BYTES, RMBG14_ONNX_MODEL_FILENAME,
    RMBG14_ONNX_MODEL_SHA256, RMBG14_ONNX_MODEL_URL,
};
#[cfg(target_arch = "wasm32")]
use tokentool_core::{
    config_from_toml_string, config_to_toml_string, decode_rgba_from_bytes, encode_project_bytes,
    encode_rptok_bytes, export_swarm_zip_bytes, load_overlay_from_bytes,
    postprocess_neural_mask_with_options, style_preset_from_toml_string,
    style_preset_to_toml_string,
};
use tokentool_core::{
    apply_erase_mask, apply_overlay_tint, auto_corner_remove_bg_ex,
    compose_foundry_dynamic_subject, compose_portrait_with_background,
    compose_token_for_export_with_masks, compose_token_with_masks,
    compute_auto_popout_mask_with_region, decode_project_bytes, detect_ai_bg_status,
    encode_image_bytes_with_options, load_overlay, refine_cutout_with_hints,
    register_badge_fallback_fonts, smart_ai_remove_bg_with_options, smart_auto_frame,
    ActiveLayer, AiBgBackendStatus, AppConfig, AppPaths, BrushShape, LayerTransform, LoadedOverlay,
    OutputImageFormat, PopOutRegion, PortraitMasks, ProjectManifest, SmartFrameFocus, StylePreset,
    TokenComposition, TokenProject, WindowGeometry,
};
use tokentool_platform::{CaptureRect, ClipboardPayload};
#[cfg(not(target_arch = "wasm32"))]
use walkdir::WalkDir;

use crate::anim_ui::AnimStudioState;
use crate::batch_factory::BatchFactoryState;
use crate::frame_studio_ui::FrameStudioState;
use crate::icons::{AppIcon, IconAtlas};
use crate::manage_overlays::ManageOverlaysState;
use crate::pdf_viewer::PdfViewerState;
use crate::platform_rt::{Duration, Instant};
use crate::print_sheet_ui::PrintSheetState;
#[cfg(not(target_arch = "wasm32"))]
use crate::region_selector::initial_capture_rect;
use crate::theme;
use tokentool_core::{MoodPreset, UiExperienceMode, VttExportPreset};

const MAX_UNDO_HISTORY: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceMode {
    Create,
    Frames,
    CutoutFx,
    BatchPdf,
    Print,
    Animate,
}

impl WorkspaceMode {
    pub const ALL: &'static [WorkspaceMode] = &[
        Self::Create,
        Self::Frames,
        Self::CutoutFx,
        Self::BatchPdf,
        Self::Print,
        Self::Animate,
    ];

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::Create => "Create",
            Self::Frames => "Frames",
            Self::CutoutFx => "Cutout & FX",
            Self::BatchPdf => "Batch & PDF",
            Self::Print => "Print Sheet",
            Self::Animate => "Animate",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FramesSubTab {
    Browse,
    Studio,
    Manage,
}

impl FramesSubTab {
    pub const ALL: &'static [FramesSubTab] = &[Self::Browse, Self::Studio, Self::Manage];

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::Browse => "Browse Library",
            Self::Studio => "Procedural Studio",
            Self::Manage => "Manage Folders",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaskInputMode {
    Brush,
    PolygonLasso,
    FreehandLasso,
}

impl MaskInputMode {
    pub const ALL: &'static [Self] = &[Self::Brush, Self::PolygonLasso, Self::FreehandLasso];

    pub fn label(self) -> &'static str {
        match self {
            Self::Brush => "Brush",
            Self::PolygonLasso => "Polygon",
            Self::FreehandLasso => "Freehand",
        }
    }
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
    pub const ALL: &'static [CanvasTool] = &[
        Self::Move,
        Self::PopOutBrush,
        Self::ClipBrush,
        Self::PopOutLasso,
        Self::MagicWand,
        Self::EraserBrush,
        Self::RestoreBrush,
    ];

    #[allow(dead_code)]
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

    pub fn icon(self) -> AppIcon {
        match self {
            Self::Move => AppIcon::Move,
            Self::PopOutBrush => AppIcon::PopOut,
            Self::ClipBrush => AppIcon::Clip,
            Self::PopOutLasso => AppIcon::Lasso,
            Self::MagicWand => AppIcon::Wand,
            Self::EraserBrush => AppIcon::Eraser,
            Self::RestoreBrush => AppIcon::Restore,
        }
    }

    pub fn tooltip(self) -> &'static str {
        match self {
            Self::Move => "Move / Transform (1) — Drag to pan, Scroll to zoom, Shift+Scroll to rotate",
            Self::PopOutBrush => "3D Pop-Out (2) — Bring portrait regions OVER the frame (Brush / Polygon / Freehand Lasso)",
            Self::ClipBrush => "Clip / Behind Frame (3) — Push regions back BEHIND the frame (Brush / Polygon / Freehand Lasso)",
            Self::PopOutLasso => "Pop-Out / Clip Lasso (4) — Trace polygon to bring IN FRONT or send BEHIND the frame",
            Self::MagicWand => "Magic Wand (5) — Edge-aware color cutout (Shift+Click restores; optional Lasso fence)",
            Self::EraserBrush => "Eraser (6) — Erase background pixels (Brush / Polygon / Freehand Lasso)",
            Self::RestoreBrush => "Restore (7) — Restore erased pixels (Brush / Polygon / Freehand Lasso)",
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
    pub erase_mask: Option<Arc<GrayImage>>,
    pub popout_mask: Option<Arc<GrayImage>>,
    pub portrait_image: Option<Arc<RgbaImage>>,
    pub background_image: Option<Arc<RgbaImage>>,
    pub unsaved_overlay: Option<Arc<LoadedOverlay>>,
    pub portrait_display_name: String,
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

#[allow(dead_code)]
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
    PickedSaveProject(Option<PathBuf>),
    PickedOpenProject(Option<PathBuf>),
    PickedPortraitImage(Option<PathBuf>),
    PickedBackgroundImage(Option<PathBuf>),
    ClipboardPasted(Result<ClipboardPayload, String>),
    ScreenCaptured(Result<Option<(RgbaImage, CaptureRect)>, String>),
    LocaleLoaded(String, I18n),
    AiStatusDetected(AiBgBackendStatus),
    AiBgRemoved {
        mask: GrayImage,
        backend: String,
        portrait_gen: u64,
    },
    AiModelDownloaded(Result<(u64, PathBuf), String>),
    PickedLocalOnnx(Option<PathBuf>),
    WebPickedLocalOnnx(Option<(String, Vec<u8>)>),
    WebAiModelCached(Option<String>),
    WebAiModelReady(Result<(String, usize), String>),
    // WebAssembly byte-based async events
    WebPickedPortrait(Option<(String, Vec<u8>)>),
    WebPickedBackground(Option<(String, Vec<u8>)>),
    WebPickedPdf(Option<(String, Vec<u8>)>),
    WebPickedPreset(Option<(String, Vec<u8>)>),
    WebPickedProject(Option<(String, Vec<u8>)>),
    WebClipboardCopied(Result<(), String>),
    WebFetchedManifest(String),
    WebFetchedThumb(PathBuf, Vec<u8>),
    WebFetchedOverlay {
        fetch_gen: u64,
        path: PathBuf,
        name: String,
        ext: String,
        bytes: Vec<u8>,
    },
    WebLoadedCustomOverlays(Vec<(String, String, Vec<u8>)>),
    WebLoadedAutosaveDraft(Vec<u8>),
    WebAutosaveError(String),
}

pub struct TokenToolApp {
    pub paths: AppPaths,
    pub config: AppConfig,
    pub i18n: I18n,
    pub active_layer: ActiveLayer,
    pub workspace: WorkspaceMode,
    pub frames_subtab: FramesSubTab,
    pub show_export_hub: bool,
    pub compare_original: bool,
    pub view_zoom: f32,
    pub view_zoom_auto: bool,
    pub view_pan: egui::Vec2,
    pub last_viewport_px: egui::Vec2,
    pub frame_category_filter: String,
    pub editing_batch_id: Option<u64>,
    pub portrait_display_name: String,
    pub portrait_gen: u64,
    pub background_gen: u64,
    pub icons: IconAtlas,

    // Interactive editing tools & masks
    pub active_tool: CanvasTool,
    pub brush_radius: f32,
    pub brush_hardness: f32,
    pub brush_shape: BrushShape,
    pub mask_input_mode: MaskInputMode,
    pub lasso_feather: f32,
    pub popout_lasso_send_behind: bool,
    pub wand_tolerance: f32,
    pub wand_contiguous: bool,
    pub wand_edge_aware: bool,
    pub wand_feather: f32,
    pub wand_lasso_mode: bool,
    pub wand_clip_polygon: Vec<(f32, f32)>,
    pub popout_region: PopOutRegion,
    pub lasso_points: Vec<(f32, f32)>,
    pub last_brush_pt: Option<(f32, f32)>,
    pub stroke_undo_pushed: bool,
    pub portrait_masks: PortraitMasks,

    // Undo / Redo stacks (Arc-shared portrait, background & mask planes keyed by generation counter!)
    pub undo_stack: VecDeque<UndoSnapshot>,
    pub redo_stack: VecDeque<UndoSnapshot>,
    portrait_undo_arc: Option<Arc<RgbaImage>>,
    portrait_undo_gen: u64,
    background_undo_arc: Option<Arc<RgbaImage>>,
    background_undo_gen: u64,
    erase_undo_arc: Option<Arc<GrayImage>>,
    erase_undo_gen: u64,
    popout_undo_arc: Option<Arc<GrayImage>>,
    popout_undo_gen: u64,
    erase_gen: u64,
    popout_gen: u64,
    overlay_undo_arc: Option<Arc<LoadedOverlay>>,
    overlay_undo_gen: u64,
    overlay_gen: u64,
    last_undo_coalesce: Option<(&'static str, Instant)>,
    pub active_vtt_preset: Option<VttExportPreset>,
    pub auto_download_vtt_preset: bool,

    // Layer images & GPU textures
    pub portrait_image: Option<RgbaImage>,
    pub portrait_tex: Option<TextureHandle>,
    pub raw_portrait_tex: Option<TextureHandle>,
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
    est_bytes_dirty: bool,
    est_bytes_due: Instant,
    pub last_canvas_size: (u32, u32),
    pub checker_tex: Option<TextureHandle>,

    // Sidebar UI helpers
    pub overlay_search: String,
    pub swarm_count: usize,
    pub swarm_use_letters: bool,
    pub swarm_cycle_tints: bool,
    pub preset_name_input: String,

    // Overlay tree & background thumbnail loader (plus in-memory/remote catalog for WebAssembly)
    pub overlay_tree: OverlayDirNode,
    pub overlay_tree_gen: u64,
    overlay_files_cache: Vec<PathBuf>,
    overlay_files_cache_gen: u64,
    pub overlay_thumbs: HashMap<PathBuf, TextureHandle>,
    pub in_memory_overlays: HashMap<PathBuf, LoadedOverlay>,
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub remote_overlay_urls: HashMap<PathBuf, (String, String)>,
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
    pub ai_clean_white_pockets: bool,
    pub ai_bg_busy: bool,
    pub ai_backend_status: AiBgBackendStatus,
    pub web_ai_model_name: Option<String>,

    // UI status message (cross-platform Instant)
    pub status_msg: Option<(String, Instant)>,
    pub status_kind: theme::StatusKind,

    // Web localStorage debounced persistence (fixes eframe 0.31.1 "onbeforeunload" loss within 30s)
    #[cfg(target_arch = "wasm32")]
    last_web_saved_toml: String,
    #[cfg(target_arch = "wasm32")]
    last_web_save_at: Instant,
    #[cfg(target_arch = "wasm32")]
    pending_web_overlay_path: Option<PathBuf>,
    #[cfg(target_arch = "wasm32")]
    last_autosave_hash: u64,
    #[cfg(target_arch = "wasm32")]
    last_autosave_at: Instant,
    #[cfg(target_arch = "wasm32")]
    user_modified_since_boot: bool,
    #[cfg(target_arch = "wasm32")]
    overlay_fetch_gen: u64,
    #[cfg(target_arch = "wasm32")]
    web_starter_indices: HashMap<PathBuf, usize>,
}

impl TokenToolApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply_tokentool_theme(&cc.egui_ctx);

        // Register egui's already-bundled TTFs as badge fallback fonts (0 KB WASM overhead;
        // enables crisp Unicode accents `Dragão` and symbols `★` on WebAssembly & Desktop!).
        {
            let defs = egui::FontDefinitions::default();
            let mut fallbacks: Vec<(Vec<u8>, bool)> = Vec::new();
            for key in ["Ubuntu-Light", "Hack", "emoji-icon-font", "NotoEmoji-Regular"] {
                if let Some(fd) = defs.font_data.get(key) {
                    fallbacks.push((fd.font.to_vec(), false));
                }
            }
            if !fallbacks.is_empty() {
                register_badge_fallback_fonts(fallbacks);
            }
        }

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

        #[cfg(not(target_arch = "wasm32"))]
        let config = {
            let initial_paths = AppPaths::discover(None);
            load_config(&initial_paths)
        };
        #[cfg(target_arch = "wasm32")]
        let config = web_sys::window()
            .and_then(|w| w.local_storage().ok().flatten())
            .and_then(|s| s.get_item("tokentool_config_toml").ok().flatten())
            .or_else(|| cc.storage.and_then(|s| s.get_string("tokentool_config_toml")))
            .map(|text| config_from_toml_string(&text))
            .unwrap_or_default();

        let paths = AppPaths::discover(config.custom_overlay_dir.as_deref());
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = paths.ensure_dirs();
            let has_overlays = WalkDir::new(&paths.overlays_dir)
                .follow_links(false)
                .max_depth(8)
                .into_iter()
                .filter_map(Result::ok)
                .any(|e| e.file_type().is_file() && is_supported_overlay_path(e.path()));
            if !has_overlays {
                if let Ok(count) = tokentool_assets::restore_default_overlays(&paths.overlays_dir) {
                    tracing::info!("Seeded {count} built-in starter & extra overlays into {:?}", paths.overlays_dir);
                }
            }
        }

        #[allow(unused_mut)]
        let mut config = config;
        #[cfg(not(target_arch = "wasm32"))]
        if config.composition.overlay_path.is_none() {
            let seeded_gold = paths.overlays_dir.join("Round").join("Gold_Bevel_Ring.psd");
            if seeded_gold.is_file() {
                config.composition.overlay_path = Some(seeded_gold);
            }
        }

        let i18n = I18n::load_for_locale(&config.locale, jimage.as_deref());

        #[cfg(not(target_arch = "wasm32"))]
        cleanup_stale_transfer_temp_files();

        #[cfg(not(target_arch = "wasm32"))]
        let (loaded_session_proj, portrait_image, background_image) = {
            let sess_path = paths.last_session_project_path();
            if sess_path.is_file() {
                if let Ok(proj) = read_project_file(&sess_path) {
                    let p = proj.portrait.clone();
                    let b = proj.background.clone();
                    (Some(proj), p, b)
                } else {
                    (None, None, None)
                }
            } else {
                let p = if paths.last_portrait_path().is_file() {
                    tokentool_core::open_rgba_image(&paths.last_portrait_path())
                        .ok()
                        .or_else(|| Some(default_demo_portrait()))
                } else {
                    Some(default_demo_portrait())
                };
                let b = if paths.last_background_path().is_file() {
                    tokentool_core::open_rgba_image(&paths.last_background_path()).ok()
                } else {
                    None
                };
                (None, p, b)
            }
        };
        #[cfg(target_arch = "wasm32")]
        let portrait_image = Some(default_demo_portrait());
        #[cfg(target_arch = "wasm32")]
        let background_image = None;

        #[cfg(not(target_arch = "wasm32"))]
        let current_overlay = config
            .composition
            .overlay_path
            .as_deref()
            .filter(|p| p.is_file())
            .and_then(|p| load_overlay(p).ok())
            .or_else(|| Some(default_demo_overlay(&paths.overlays_dir)));
        #[cfg(target_arch = "wasm32")]
        let current_overlay = Some(default_demo_overlay(&paths.overlays_dir));

        #[cfg(not(target_arch = "wasm32"))]
        let overlay_tree = scan_overlay_tree(&paths.overlays_dir);
        #[cfg(target_arch = "wasm32")]
        let overlay_tree = OverlayDirNode {
            name: "overlays".to_string(),
            path: PathBuf::from("overlays"),
            subdirs: Vec::new(),
            files: Vec::new(),
        };

        // Initialize AI status non-blockingly (avoid running Python synchronously during GUI boot! BUG-26)
        let ai_backend_status = AiBgBackendStatus {
            ai_dir: paths.ai_models_dir(),
            installed_model: None,
            onnx_runner_available: false,
        };
        let (async_tx, async_rx) = mpsc::channel();
        #[cfg(not(target_arch = "wasm32"))]
        {
            let ai_dir = paths.ai_models_dir();
            let tx_ai = async_tx.clone();
            let ctx_ai = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                let st = detect_ai_bg_status(&ai_dir);
                let _ = tx_ai.send(AsyncUiEvent::AiStatusDetected(st));
                ctx_ai.request_repaint();
            });
        }

        let portrait_display_name = config.save_options.token_name.clone();
        let mut app = Self {
            paths,
            config,
            i18n,
            active_layer: ActiveLayer::Portrait,
            workspace: WorkspaceMode::Create,
            frames_subtab: FramesSubTab::Studio,
            show_export_hub: false,
            compare_original: false,
            view_zoom: 1.0,
            view_zoom_auto: true,
            view_pan: egui::Vec2::ZERO,
            last_viewport_px: egui::Vec2::new(640.0, 640.0),
            frame_category_filter: String::new(),
            editing_batch_id: None,
            portrait_display_name,
            portrait_gen: 1,
            background_gen: 1,
            icons: IconAtlas::default(),
            active_tool: CanvasTool::Move,
            brush_radius: 26.0,
            brush_hardness: 0.72,
            brush_shape: BrushShape::Circle,
            mask_input_mode: MaskInputMode::Brush,
            lasso_feather: 1.5,
            popout_lasso_send_behind: false,
            wand_tolerance: 18.0,
            wand_contiguous: true,
            wand_edge_aware: true,
            wand_feather: 1.5,
            wand_lasso_mode: false,
            wand_clip_polygon: Vec::new(),
            popout_region: PopOutRegion::TopArch,
            lasso_points: Vec::new(),
            last_brush_pt: None,
            stroke_undo_pushed: false,
            portrait_masks: PortraitMasks::default(),
            undo_stack: VecDeque::with_capacity(MAX_UNDO_HISTORY),
            redo_stack: VecDeque::with_capacity(MAX_UNDO_HISTORY),
            portrait_undo_arc: None,
            portrait_undo_gen: 0,
            background_undo_arc: None,
            background_undo_gen: 0,
            erase_undo_arc: None,
            erase_undo_gen: 0,
            popout_undo_arc: None,
            popout_undo_gen: 0,
            erase_gen: 1,
            popout_gen: 1,
            overlay_undo_arc: None,
            overlay_undo_gen: 0,
            overlay_gen: 1,
            last_undo_coalesce: None,
            active_vtt_preset: None,
            auto_download_vtt_preset: false,
            portrait_image,
            portrait_tex: None,
            raw_portrait_tex: None,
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
            est_bytes_dirty: true,
            est_bytes_due: Instant::now(),
            last_canvas_size: (571, 769),
            checker_tex: None,
            overlay_search: String::new(),
            swarm_count: 4,
            swarm_use_letters: false,
            swarm_cycle_tints: false,
            preset_name_input: String::new(),
            overlay_tree,
            overlay_tree_gen: 1,
            overlay_files_cache: Vec::new(),
            overlay_files_cache_gen: 0,
            overlay_thumbs: HashMap::new(),
            in_memory_overlays: HashMap::new(),
            remote_overlay_urls: HashMap::new(),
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
            ai_clean_white_pockets: false,
            ai_bg_busy: false,
            ai_backend_status,
            web_ai_model_name: None,
            status_msg: None,
            status_kind: theme::StatusKind::Info,
            #[cfg(target_arch = "wasm32")]
            last_web_saved_toml: String::new(),
            #[cfg(target_arch = "wasm32")]
            last_web_save_at: Instant::now(),
            #[cfg(target_arch = "wasm32")]
            pending_web_overlay_path: None,
            #[cfg(target_arch = "wasm32")]
            last_autosave_hash: 0,
            #[cfg(target_arch = "wasm32")]
            last_autosave_at: Instant::now(),
            #[cfg(target_arch = "wasm32")]
            user_modified_since_boot: false,
            #[cfg(target_arch = "wasm32")]
            overlay_fetch_gen: 0,
            #[cfg(target_arch = "wasm32")]
            web_starter_indices: HashMap::new(),
        };

        #[cfg(not(target_arch = "wasm32"))]
        if let Some(proj) = loaded_session_proj {
            app.apply_loaded_project(&cc.egui_ctx, proj, false);
        }

        #[cfg(not(target_arch = "wasm32"))]
        app.start_thumbnail_cache_loader(cc.egui_ctx.clone());

        #[cfg(target_arch = "wasm32")]
        app.init_web_overlays(&cc.egui_ctx);

        app
    }

    pub fn overlay_exists(&self, path: &Path) -> bool {
        #[cfg(target_arch = "wasm32")]
        {
            self.in_memory_overlays.contains_key(path)
                || self.remote_overlay_urls.contains_key(path)
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            path.is_file() || self.in_memory_overlays.contains_key(path)
        }
    }

    pub fn register_in_memory_overlay(
        &mut self,
        ctx: &egui::Context,
        category: &str,
        display_name: &str,
        overlay: LoadedOverlay,
    ) -> PathBuf {
        let safe_name = tokentool_core::clean_file_name(display_name);
        let stem = if safe_name.is_empty() {
            "Custom_Frame".to_string()
        } else {
            safe_name
        };
        let mut vpath = PathBuf::from(category).join(format!("{stem}.psd"));
        let mut n = 2usize;
        while self.in_memory_overlays.contains_key(&vpath)
            || self.remote_overlay_urls.contains_key(&vpath)
        {
            vpath = PathBuf::from(category).join(format!("{stem}_{n}.psd"));
            n += 1;
        }
        let thumb_img = image::imageops::thumbnail(&overlay.overlay_rgba, 100, 100);
        let tex = rgba_to_texture(ctx, &format!("ov_mem_{}", vpath.display()), &thumb_img);
        self.overlay_thumbs.insert(vpath.clone(), tex);
        self.in_memory_overlays.insert(vpath.clone(), overlay);
        insert_path_into_tree(&mut self.overlay_tree, category, vpath.clone());
        self.overlay_tree_gen = self.overlay_tree_gen.wrapping_add(1);
        vpath
    }

    #[cfg(target_arch = "wasm32")]
    fn upgrade_web_starter_overlay_if_needed(&mut self, path: &Path) -> Option<LoadedOverlay> {
        if let Some(&idx) = self.web_starter_indices.get(path) {
            if let Some((_, _, hd_ov)) = tokentool_assets::web_starter_overlay_hd(idx, 512) {
                self.web_starter_indices.remove(path);
                self.in_memory_overlays
                    .insert(path.to_path_buf(), hd_ov.clone());
                return Some(hd_ov);
            }
        }
        None
    }

    #[cfg(target_arch = "wasm32")]
    pub fn init_web_overlays(&mut self, ctx: &egui::Context) {
        let mut first_path = None;
        for (idx, (cat, name, ov)) in tokentool_assets::web_starter_overlays().into_iter().enumerate() {
            let p = self.register_in_memory_overlay(ctx, &cat, &name, ov);
            self.web_starter_indices.insert(p.clone(), idx);
            if first_path.is_none() {
                first_path = Some(p);
            }
        }
        // Preserve previously persisted overlay selection across reloads (BUG-14);
        // if it points to a Custom IndexedDB frame, keep it in `pending_web_overlay_path`
        // until IndexedDB finishes loading.
        let saved_path = self.config.composition.overlay_path.clone();
        if let Some(ref sp) = saved_path {
            if !self.in_memory_overlays.contains_key(sp) {
                self.pending_web_overlay_path = Some(sp.clone());
            }
        }
        let chosen = saved_path
            .filter(|p| self.in_memory_overlays.contains_key(p))
            .or(first_path);
        if let Some(p) = chosen {
            let ov_opt = self
                .upgrade_web_starter_overlay_if_needed(&p)
                .or_else(|| self.in_memory_overlays.get(&p).cloned());
            if let Some(ov) = ov_opt {
                self.current_overlay = Some(ov);
                self.overlay_gen = self.overlay_gen.wrapping_add(1);
                self.config.composition.overlay_path = Some(p);
                self.overlay_tint_dirty = true;
                self.preview_dirty = true;
            }
        }
        // Restore user-imported custom frames + last auto-saved editing draft from browser IndexedDB
        let tx_idb = self.async_tx.clone();
        let ctx_idb = ctx.clone();
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(items) = tokentool_platform::idb_list_custom_overlays().await {
                if !items.is_empty() {
                    let _ = tx_idb.send(AsyncUiEvent::WebLoadedCustomOverlays(items));
                    ctx_idb.request_repaint();
                }
            }
            if let Ok(Some(draft)) = tokentool_platform::idb_load_autosave_draft().await {
                let _ = tx_idb.send(AsyncUiEvent::WebLoadedAutosaveDraft(draft));
                ctx_idb.request_repaint();
            }
            let cached_ai = tokentool_platform::web_ai_cached_model_name().await;
            let _ = tx_idb.send(AsyncUiEvent::WebAiModelCached(cached_ai));
            ctx_idb.request_repaint();
        });
        // Optional lazy fetch of hosted `overlays/manifest.toml` (generated via pack_web_overlays.ps1)
        let tx = self.async_tx.clone();
        let ctx_c = ctx.clone();
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(text) = tokentool_platform::fetch_text("overlays/manifest.toml").await {
                let _ = tx.send(AsyncUiEvent::WebFetchedManifest(text));
                ctx_c.request_repaint();
            }
        });
    }

    #[cfg(target_arch = "wasm32")]
    pub fn persist_custom_overlay_web_bytes(
        &self,
        vpath: &Path,
        display_name: &str,
        psd_bytes: Vec<u8>,
    ) {
        let key = vpath.to_string_lossy().replace('\\', "/");
        let name = display_name.to_string();
        let tx = self.async_tx.clone();
        wasm_bindgen_futures::spawn_local(async move {
            if let Err(e) =
                tokentool_platform::idb_put_custom_overlay(&key, &name, &psd_bytes).await
            {
                let _ = tx.send(AsyncUiEvent::WebAutosaveError(format!(
                    "Custom overlay save failed: {e}"
                )));
            }
        });
    }

    #[cfg(target_arch = "wasm32")]
    pub fn persist_custom_overlay_web(
        &self,
        vpath: &Path,
        display_name: &str,
        overlay: &LoadedOverlay,
    ) {
        let psd_bytes = tokentool_core::encode_tokentool_psd_bytes(overlay);
        self.persist_custom_overlay_web_bytes(vpath, display_name, psd_bytes);
    }

    #[cfg(target_arch = "wasm32")]
    pub fn restore_web_default_overlays(&mut self, ctx: &egui::Context) {
        if let Some(ls) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            let _ = ls.remove_item("tokentool_hidden_web_overlays");
        }
        for (idx, (cat, name, ov)) in tokentool_assets::web_starter_overlays().into_iter().enumerate() {
            let safe_name = tokentool_core::clean_file_name(&name);
            let stem = if safe_name.is_empty() {
                "Custom_Frame".to_string()
            } else {
                safe_name
            };
            let vpath = PathBuf::from(&cat).join(format!("{stem}.psd"));
            if !self.in_memory_overlays.contains_key(&vpath) {
                let thumb_img = image::imageops::thumbnail(&ov.overlay_rgba, 100, 100);
                let tex = rgba_to_texture(ctx, &format!("ov_mem_{}", vpath.display()), &thumb_img);
                self.overlay_thumbs.insert(vpath.clone(), tex);
                self.in_memory_overlays.insert(vpath.clone(), ov);
                self.web_starter_indices.insert(vpath.clone(), idx);
                insert_path_into_tree(&mut self.overlay_tree, &cat, vpath);
                self.overlay_tree_gen = self.overlay_tree_gen.wrapping_add(1);
            }
        }
        let tx = self.async_tx.clone();
        let ctx_c = ctx.clone();
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(text) = tokentool_platform::fetch_text("overlays/manifest.toml").await {
                let _ = tx.send(AsyncUiEvent::WebFetchedManifest(text));
                ctx_c.request_repaint();
            }
        });
    }

    #[cfg(target_arch = "wasm32")]
    pub fn remove_web_overlays(&mut self, paths: &[PathBuf]) {
        let mut hidden: std::collections::HashSet<String> = web_sys::window()
            .and_then(|w| w.local_storage().ok().flatten())
            .and_then(|ls| ls.get_item("tokentool_hidden_web_overlays").ok().flatten())
            .map(|s| s.lines().filter(|l| !l.is_empty()).map(str::to_string).collect())
            .unwrap_or_default();
        for p in paths {
            let is_remote = self.remote_overlay_urls.contains_key(p);
            self.in_memory_overlays.remove(p);
            self.remote_overlay_urls.remove(p);
            self.overlay_thumbs.remove(p);
            remove_path_from_tree(&mut self.overlay_tree, p);
            self.overlay_tree_gen = self.overlay_tree_gen.wrapping_add(1);
            let key = p.to_string_lossy().replace('\\', "/");
            if is_remote || !key.starts_with("Custom/") {
                hidden.insert(key.clone());
            }
            wasm_bindgen_futures::spawn_local(async move {
                let _ = tokentool_platform::idb_delete_custom_overlay(&key).await;
            });
        }
        prune_empty_dirs(&mut self.overlay_tree);
        if let Some(ls) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            let mut list: Vec<String> = hidden.into_iter().collect();
            list.sort();
            let _ = ls.set_item("tokentool_hidden_web_overlays", &list.join("\n"));
        }
        if let Some(ref cur) = self.config.composition.overlay_path {
            if !self.overlay_exists(cur) {
                if let Some((next_p, next_ov)) = self.in_memory_overlays.iter().next() {
                    self.config.composition.overlay_path = Some(next_p.clone());
                    self.current_overlay = Some(next_ov.clone());
                    self.overlay_tint_dirty = true;
                    self.preview_dirty = true;
                }
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn save_web_storage(&mut self, storage: &mut dyn eframe::Storage) {
        if let Ok(toml_str) = config_to_toml_string(&self.config) {
            storage.set_string("tokentool_config_toml", toml_str.clone());
            if let Some(ls) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
                let _ = ls.set_item("tokentool_config_toml", &toml_str);
            }
            self.last_web_saved_toml = toml_str;
            self.last_web_save_at = Instant::now();
        }
    }

    /// Debounced direct `localStorage` + IndexedDB draft persistence on WebAssembly so reloading
    /// within <30s never loses settings, active artwork, masks, or custom overlays.
    #[cfg(target_arch = "wasm32")]
    pub fn persist_web_config_if_dirty(&mut self) {
        if self.last_web_save_at.elapsed() >= Duration::from_millis(1200) {
            self.last_web_save_at = Instant::now();
            if let Ok(toml_str) = config_to_toml_string(&self.config) {
                if toml_str != self.last_web_saved_toml {
                    if let Some(ls) =
                        web_sys::window().and_then(|w| w.local_storage().ok().flatten())
                    {
                        let _ = ls.set_item("tokentool_config_toml", &toml_str);
                    }
                    self.last_web_saved_toml = toml_str;
                }
            }
        }
        // Auto-save active session draft (.ttproj) to IndexedDB every ~9s when modified
        if self.user_modified_since_boot
            && self.last_autosave_at.elapsed() >= Duration::from_secs(9)
        {
            self.last_autosave_at = Instant::now();
            let h = self.compute_autosave_hash();
            if h != self.last_autosave_hash {
                self.last_autosave_hash = h;
                if self.portrait_image.is_some() || self.background_image.is_some() {
                    let proj = self.build_token_project();
                    if let Ok(bytes) = encode_project_bytes(&proj) {
                        let tx_err = self.async_tx.clone();
                        wasm_bindgen_futures::spawn_local(async move {
                            if let Err(e) = tokentool_platform::idb_put_autosave_draft(&bytes).await {
                                let _ = tx_err.send(AsyncUiEvent::WebAutosaveError(e));
                            }
                        });
                    }
                }
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn compute_autosave_hash(&self) -> u64 {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let mut h = DefaultHasher::new();
        self.portrait_gen.hash(&mut h);
        self.portrait_display_name.hash(&mut h);
        self.config.save_options.token_name.hash(&mut h);
        if let Some(ref p) = self.portrait_image {
            (p.as_raw().as_ptr() as usize).hash(&mut h);
            p.dimensions().hash(&mut h);
        }
        if let Some(ref b) = self.background_image {
            (b.as_raw().as_ptr() as usize).hash(&mut h);
            b.dimensions().hash(&mut h);
        }
        if let Some(ref m) = self.portrait_masks.erase_mask {
            for &v in m.as_raw().iter().step_by(251) {
                v.hash(&mut h);
            }
        }
        if let Some(ref m) = self.portrait_masks.popout_mask {
            for &v in m.as_raw().iter().step_by(251) {
                v.hash(&mut h);
            }
        }
        if let Ok(s) = toml::to_string(&self.config.composition) {
            s.hash(&mut h);
        }
        h.finish()
    }

    pub fn compute_auto_view_zoom(&self, viewport: egui::Vec2) -> f32 {
        let fw = self.config.composition.overlay_width.max(32) as f32;
        let fh = self.config.composition.overlay_height.max(32) as f32;
        let target_w = (viewport.x * 0.56).max(160.0);
        let target_h = (viewport.y * 0.56).max(160.0);
        (target_w / fw).min(target_h / fh).clamp(0.25, 6.0)
    }

    pub fn effective_view_zoom(&self, viewport: egui::Vec2) -> f32 {
        if self.view_zoom_auto {
            self.compute_auto_view_zoom(viewport)
        } else {
            self.view_zoom.clamp(0.25, 8.0)
        }
    }

    pub fn set_manual_view_zoom(&mut self, zoom: f32) {
        self.view_zoom_auto = false;
        self.view_zoom = zoom.clamp(0.25, 8.0);
    }

    pub fn step_view_zoom(&mut self, factor: f32) {
        let cur = self.effective_view_zoom(self.last_viewport_px);
        self.set_manual_view_zoom(cur * factor);
    }

    pub fn reset_view_auto(&mut self) {
        self.view_zoom_auto = true;
        self.view_pan = egui::Vec2::ZERO;
    }

    pub fn reset_view_one_to_one(&mut self) {
        self.set_manual_view_zoom(1.0);
        self.view_pan = egui::Vec2::ZERO;
    }

    pub fn set_status(&mut self, _ctx: &egui::Context, msg: impl Into<String>) {
        let s = msg.into();
        let col = theme::status_color(&s);
        self.status_kind = if col == theme::STATUS_ERR {
            theme::StatusKind::Error
        } else if col == theme::STATUS_WARN {
            theme::StatusKind::Warning
        } else {
            theme::StatusKind::Success
        };
        self.status_msg = Some((s, Instant::now() + Duration::from_secs(4)));
    }

    pub fn set_status_kind(
        &mut self,
        _ctx: &egui::Context,
        kind: theme::StatusKind,
        msg: impl Into<String>,
    ) {
        self.status_kind = kind;
        self.status_msg = Some((msg.into(), Instant::now() + Duration::from_secs(4)));
    }

    pub fn cached_overlay_file_count(&mut self) -> usize {
        if self.overlay_files_cache_gen != self.overlay_tree_gen {
            self.overlay_files_cache = self.collect_all_overlay_files();
            self.overlay_files_cache_gen = self.overlay_tree_gen;
        }
        self.overlay_files_cache.len()
    }

    pub fn mark_erase_mask_dirty(&mut self) {
        self.erase_gen = self.erase_gen.wrapping_add(1);
    }

    pub fn mark_popout_mask_dirty(&mut self) {
        self.popout_gen = self.popout_gen.wrapping_add(1);
    }

    fn snapshot_current_portrait(&mut self) -> Option<Arc<RgbaImage>> {
        match self.portrait_image {
            None => {
                self.portrait_undo_arc = None;
                self.portrait_undo_gen = 0;
                None
            }
            Some(ref img) => {
                if self.portrait_undo_gen != self.portrait_gen || self.portrait_undo_arc.is_none() {
                    self.portrait_undo_arc = Some(Arc::new(img.clone()));
                    self.portrait_undo_gen = self.portrait_gen;
                }
                self.portrait_undo_arc.clone()
            }
        }
    }

    fn snapshot_current_background(&mut self) -> Option<Arc<RgbaImage>> {
        match self.background_image {
            None => {
                self.background_undo_arc = None;
                self.background_undo_gen = 0;
                None
            }
            Some(ref img) => {
                if self.background_undo_gen != self.background_gen
                    || self.background_undo_arc.is_none()
                {
                    self.background_undo_arc = Some(Arc::new(img.clone()));
                    self.background_undo_gen = self.background_gen;
                }
                self.background_undo_arc.clone()
            }
        }
    }

    fn snapshot_current_masks(&mut self) -> (Option<Arc<GrayImage>>, Option<Arc<GrayImage>>) {
        let erase = match self.portrait_masks.erase_mask {
            None => {
                self.erase_undo_arc = None;
                self.erase_undo_gen = 0;
                None
            }
            Some(ref m) => {
                if self.erase_undo_gen != self.erase_gen || self.erase_undo_arc.is_none() {
                    self.erase_undo_arc = Some(Arc::new(m.clone()));
                    self.erase_undo_gen = self.erase_gen;
                }
                self.erase_undo_arc.clone()
            }
        };
        let popout = match self.portrait_masks.popout_mask {
            None => {
                self.popout_undo_arc = None;
                self.popout_undo_gen = 0;
                None
            }
            Some(ref m) => {
                if self.popout_undo_gen != self.popout_gen || self.popout_undo_arc.is_none() {
                    self.popout_undo_arc = Some(Arc::new(m.clone()));
                    self.popout_undo_gen = self.popout_gen;
                }
                self.popout_undo_arc.clone()
            }
        };
        (erase, popout)
    }

    fn snapshot_current_unsaved_overlay(&mut self) -> Option<Arc<LoadedOverlay>> {
        if self.config.composition.overlay_path.is_some() {
            self.overlay_undo_arc = None;
            self.overlay_undo_gen = 0;
            return None;
        }
        match self.current_overlay {
            None => {
                self.overlay_undo_arc = None;
                self.overlay_undo_gen = 0;
                None
            }
            Some(ref ov) => {
                if self.overlay_undo_gen != self.overlay_gen || self.overlay_undo_arc.is_none() {
                    self.overlay_undo_arc = Some(Arc::new(ov.clone()));
                    self.overlay_undo_gen = self.overlay_gen;
                }
                self.overlay_undo_arc.clone()
            }
        }
    }

    fn trim_undo_budget(&mut self) {
        #[cfg(target_arch = "wasm32")]
        const MAX_UNDO_BYTES: usize = 64 * 1024 * 1024;
        #[cfg(not(target_arch = "wasm32"))]
        const MAX_UNDO_BYTES: usize = 256 * 1024 * 1024;

        let mut seen = std::collections::HashSet::<usize>::new();
        let mut total = 0usize;
        for snap in self.undo_stack.iter().rev() {
            if let Some(ref p) = snap.portrait_image {
                let ptr = Arc::as_ptr(p) as usize;
                if seen.insert(ptr) {
                    total = total.saturating_add(p.as_raw().len());
                }
            }
            if let Some(ref b) = snap.background_image {
                let ptr = Arc::as_ptr(b) as usize;
                if seen.insert(ptr) {
                    total = total.saturating_add(b.as_raw().len());
                }
            }
            if let Some(ref m) = snap.erase_mask {
                let ptr = Arc::as_ptr(m) as usize;
                if seen.insert(ptr) {
                    total = total.saturating_add(m.as_raw().len());
                }
            }
            if let Some(ref m) = snap.popout_mask {
                let ptr = Arc::as_ptr(m) as usize;
                if seen.insert(ptr) {
                    total = total.saturating_add(m.as_raw().len());
                }
            }
            if let Some(ref ov) = snap.unsaved_overlay {
                let ptr = Arc::as_ptr(ov) as usize;
                if seen.insert(ptr) {
                    total = total
                        .saturating_add(ov.overlay_rgba.as_raw().len())
                        .saturating_add(ov.mask_alpha.as_raw().len());
                }
            }
        }
        while total > MAX_UNDO_BYTES && self.undo_stack.len() > 2 {
            if let Some(dropped) = self.undo_stack.pop_front() {
                let bytes = dropped
                    .portrait_image
                    .as_ref()
                    .map(|p| p.as_raw().len())
                    .unwrap_or(0)
                    .saturating_add(
                        dropped
                            .background_image
                            .as_ref()
                            .map(|b| b.as_raw().len())
                            .unwrap_or(0),
                    );
                total = total.saturating_sub(bytes);
            } else {
                break;
            }
        }
    }

    pub fn push_undo_snapshot(&mut self) {
        #[cfg(target_arch = "wasm32")]
        {
            self.user_modified_since_boot = true;
        }
        self.last_undo_coalesce = None;
        let portrait_image = self.snapshot_current_portrait();
        let background_image = self.snapshot_current_background();
        let (erase_mask, popout_mask) = self.snapshot_current_masks();
        let unsaved_overlay = self.snapshot_current_unsaved_overlay();
        let snap = UndoSnapshot {
            composition: self.config.composition.clone(),
            erase_mask,
            popout_mask,
            portrait_image,
            background_image,
            unsaved_overlay,
            portrait_display_name: self.portrait_display_name.clone(),
        };
        if self.undo_stack.len() >= MAX_UNDO_HISTORY {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(snap);
        self.trim_undo_budget();
        self.redo_stack.clear();
    }

    /// Push an undo snapshot for continuous controls (sliders, scrubbers, scroll wheel, arrow nudges),
    /// coalescing rapid consecutive edits with the same `key` within 700ms into a single undo point.
    pub fn push_undo_coalesced(&mut self, key: &'static str) {
        let now = Instant::now();
        if let Some((prev_key, prev_time)) = self.last_undo_coalesce {
            if prev_key == key && now.duration_since(prev_time) < Duration::from_millis(700) {
                self.last_undo_coalesce = Some((key, now));
                return;
            }
        }
        self.push_undo_snapshot();
        self.last_undo_coalesce = Some((key, now));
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
        self.last_undo_coalesce = None;
        let portrait_image = self.snapshot_current_portrait();
        let background_image = self.snapshot_current_background();
        let (erase_mask, popout_mask) = self.snapshot_current_masks();
        let unsaved_overlay = self.snapshot_current_unsaved_overlay();
        let cur = UndoSnapshot {
            composition: self.config.composition.clone(),
            erase_mask,
            popout_mask,
            portrait_image,
            background_image,
            unsaved_overlay,
            portrait_display_name: self.portrait_display_name.clone(),
        };
        if self.redo_stack.len() >= MAX_UNDO_HISTORY {
            self.redo_stack.pop_front();
        }
        self.redo_stack.push_back(cur);
        self.apply_undo_snapshot(ctx, prev);
        let msg = self.i18n.t("Undo").to_string();
        self.set_status_kind(ctx, theme::StatusKind::Info, msg);
    }

    pub fn redo(&mut self, ctx: &egui::Context) {
        let Some(next) = self.redo_stack.pop_back() else {
            return;
        };
        self.last_undo_coalesce = None;
        let portrait_image = self.snapshot_current_portrait();
        let background_image = self.snapshot_current_background();
        let (erase_mask, popout_mask) = self.snapshot_current_masks();
        let unsaved_overlay = self.snapshot_current_unsaved_overlay();
        let cur = UndoSnapshot {
            composition: self.config.composition.clone(),
            erase_mask,
            popout_mask,
            portrait_image,
            background_image,
            unsaved_overlay,
            portrait_display_name: self.portrait_display_name.clone(),
        };
        if self.undo_stack.len() >= MAX_UNDO_HISTORY {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(cur);
        self.apply_undo_snapshot(ctx, next);
        let msg = self.i18n.t("Redo").to_string();
        self.set_status_kind(ctx, theme::StatusKind::Info, msg);
    }

    fn apply_undo_snapshot(&mut self, ctx: &egui::Context, snap: UndoSnapshot) {
        let overlay_changed = self.config.composition.overlay_path != snap.composition.overlay_path;
        self.config.composition = snap.composition;

        // Restore portrait atomically alongside its matching masks (eliminates BUG-01 panic!).
        let portrait_changed = match (&self.portrait_undo_arc, &snap.portrait_image) {
            (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
            (None, None) => self.portrait_image.is_some(),
            _ => true,
        };
        if portrait_changed {
            self.portrait_image = snap.portrait_image.as_ref().map(|arc| (**arc).clone());
            self.portrait_undo_arc = snap.portrait_image;
            self.portrait_gen = self.portrait_gen.wrapping_add(1);
            self.portrait_undo_gen = self.portrait_gen;
            self.wand_clip_polygon.clear();
            self.raw_portrait_tex = None;
        }
        let bg_changed = match (&self.background_undo_arc, &snap.background_image) {
            (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
            (None, None) => self.background_image.is_some(),
            _ => true,
        };
        if bg_changed {
            self.background_image = snap.background_image.as_ref().map(|arc| (**arc).clone());
            self.background_undo_arc = snap.background_image;
            self.background_gen = self.background_gen.wrapping_add(1);
            self.background_undo_gen = self.background_gen;
            self.background_tex = None;
        }
        self.portrait_display_name = snap.portrait_display_name;
        self.portrait_masks.erase_mask = snap.erase_mask.as_ref().map(|arc| (**arc).clone());
        self.portrait_masks.popout_mask = snap.popout_mask.as_ref().map(|arc| (**arc).clone());
        self.erase_undo_arc = snap.erase_mask;
        self.erase_gen = self.erase_gen.wrapping_add(1);
        self.erase_undo_gen = self.erase_gen;
        self.popout_undo_arc = snap.popout_mask;
        self.popout_gen = self.popout_gen.wrapping_add(1);
        self.popout_undo_gen = self.popout_gen;
        // Defense-in-depth: drop any mask whose dimensions do not match the restored portrait.
        if let Some(ref port) = self.portrait_image {
            let dims = port.dimensions();
            if self
                .portrait_masks
                .erase_mask
                .as_ref()
                .map(|m| m.dimensions() != dims)
                .unwrap_or(false)
            {
                self.portrait_masks.erase_mask = None;
            }
            if self
                .portrait_masks
                .popout_mask
                .as_ref()
                .map(|m| m.dimensions() != dims)
                .unwrap_or(false)
            {
                self.portrait_masks.popout_mask = None;
            }
        } else {
            self.portrait_masks.clear_all();
        }

        if let Some(unsaved) = snap.unsaved_overlay {
            self.current_overlay = Some((*unsaved).clone());
            self.overlay_undo_arc = Some(unsaved);
            self.overlay_gen = self.overlay_gen.wrapping_add(1);
            self.overlay_undo_gen = self.overlay_gen;
            self.overlay_tex = None;
        } else if overlay_changed {
            self.overlay_undo_arc = None;
            self.overlay_undo_gen = 0;
            if let Some(p) = self.config.composition.overlay_path.clone() {
                if let Some(loaded) = self.in_memory_overlays.get(&p).cloned() {
                    self.current_overlay = Some(loaded);
                    self.overlay_gen = self.overlay_gen.wrapping_add(1);
                    self.overlay_tex = None;
                } else {
                    #[cfg(not(target_arch = "wasm32"))]
                    if !is_unsafe_unc_path(&p) && p.is_file() {
                        if let Ok(loaded) = load_overlay(&p) {
                            self.current_overlay = Some(loaded);
                            self.overlay_gen = self.overlay_gen.wrapping_add(1);
                            self.overlay_tex = None;
                        }
                    }
                }
            }
        }
        self.overlay_tint_dirty = true;
        self.portrait_display_dirty = true;
        self.preview_dirty = true;
        ctx.request_repaint();
    }

    pub fn active_ai_backend_label(&self) -> String {
        #[cfg(target_arch = "wasm32")]
        {
            if let Some(ref name) = self.web_ai_model_name {
                return format!("Browser Neural ONNX ({name})");
            }
            self.ai_backend_status.active_backend_label()
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.ai_backend_status.active_backend_label()
        }
    }

    pub fn run_auto_corner_bg_remove(&mut self, ctx: &egui::Context) {
        if self.portrait_image.is_none() {
            self.set_status(ctx, "No portrait image loaded");
            return;
        }
        self.push_undo_snapshot();
        let mask = auto_corner_remove_bg_ex(
            self.portrait_image.as_ref().unwrap(),
            self.wand_tolerance,
            self.wand_feather,
            self.wand_edge_aware,
        );
        self.portrait_masks.erase_mask = Some(mask);
        self.mark_erase_mask_dirty();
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
        let (new_erase, pop) = compute_auto_popout_mask_with_region(
            self.portrait_image.as_ref().unwrap(),
            self.portrait_masks.erase_mask.as_ref(),
            &self.config.composition,
            self.popout_region,
        );
        if let Some(em) = new_erase {
            self.portrait_masks.erase_mask = Some(em);
            self.mark_erase_mask_dirty();
        }
        self.portrait_masks.popout_mask = Some(pop);
        self.mark_popout_mask_dirty();
        self.portrait_display_dirty = true;
        self.preview_dirty = true;
        self.set_status(
            ctx,
            format!(
                "Applied 3D Auto Pop-Out ({}) — refine with Pop-Out/Clip or Ctrl+Z",
                self.popout_region.label()
            ),
        );
    }

    pub fn run_refine_cutout(&mut self, ctx: &egui::Context) {
        let Some(ref port) = self.portrait_image else {
            self.set_status(ctx, "No portrait image loaded");
            return;
        };
        let Some(ref cur_erase) = self.portrait_masks.erase_mask else {
            self.set_status(ctx, "Paint Eraser/Restore hints or run Cutout first");
            return;
        };
        let refined = refine_cutout_with_hints(port, cur_erase, self.ai_bg_sensitivity);
        self.push_undo_snapshot();
        self.portrait_masks.erase_mask = Some(refined);
        self.mark_erase_mask_dirty();
        self.portrait_display_dirty = true;
        self.preview_dirty = true;
        self.set_status(ctx, "Refined cutout boundaries using your strokes (Ctrl+Z to undo)");
    }

    pub fn run_smart_ai_bg_remove(&mut self, ctx: &egui::Context) {
        if self.ai_bg_busy {
            return;
        }
        let Some(port) = self.portrait_image.clone() else {
            self.set_status(ctx, "No portrait image loaded");
            return;
        };
        let sens = self.ai_bg_sensitivity;
        let clean_white = self.ai_clean_white_pockets;
        #[cfg(target_arch = "wasm32")]
        {
            if self.web_ai_model_name.is_some() {
                self.ai_bg_busy = true;
                let portrait_gen = self.portrait_gen;
                let tx = self.async_tx.clone();
                let ctx_c = ctx.clone();
                self.set_status(ctx, "Running local browser Neural ONNX cutout...");
                wasm_bindgen_futures::spawn_local(async move {
                    let (mask, backend) = match tokentool_platform::web_ai_run_neural_cutout(&port).await {
                        Ok((fg_mask, model_name)) => (
                            postprocess_neural_mask_with_options(&port, &fg_mask, sens, clean_white),
                            format!("Browser Neural ONNX ({model_name})"),
                        ),
                        Err(e) => {
                            let (fallback, _) = smart_ai_remove_bg_with_options(&port, None, sens, clean_white);
                            (fallback, format!("Smart Cutout fallback ({e})"))
                        }
                    };
                    let _ = tx.send(AsyncUiEvent::AiBgRemoved {
                        mask,
                        backend,
                        portrait_gen,
                    });
                    ctx_c.request_repaint();
                });
            } else {
                let (mask, backend) = smart_ai_remove_bg_with_options(&port, None, sens, clean_white);
                self.push_undo_snapshot();
                self.portrait_masks.erase_mask = Some(mask);
                self.mark_erase_mask_dirty();
                self.portrait_display_dirty = true;
                self.preview_dirty = true;
                self.set_status(ctx, format!("Smart BG removed via {backend} (Ctrl+Z to undo)"));
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.ai_bg_busy = true;
            let ai_dir = self.paths.ai_models_dir();
            let portrait_gen = self.portrait_gen;
            let tx = self.async_tx.clone();
            let ctx_c = ctx.clone();
            self.set_status(ctx, "Running Smart AI background cutout...");
            std::thread::spawn(move || {
                let (mask, backend) = smart_ai_remove_bg_with_options(&port, Some(&ai_dir), sens, clean_white);
                let _ = tx.send(AsyncUiEvent::AiBgRemoved {
                    mask,
                    backend,
                    portrait_gen,
                });
                ctx_c.request_repaint();
            });
        }
    }

    pub fn download_neural_model_async(&mut self, ctx: &egui::Context, kind: &'static str) {
        if self.ai_bg_busy {
            return;
        }
        self.ai_bg_busy = true;
        let tx = self.async_tx.clone();
        let ctx_c = ctx.clone();
        let label = if kind == "rmbg14" {
            "RMBG-1.4 Studio AI (~44 MB)"
        } else {
            "U2NetP Fast AI (~4.7 MB)"
        };
        self.set_status(ctx, format!("Downloading {label}..."));
        #[cfg(target_arch = "wasm32")]
        {
            wasm_bindgen_futures::spawn_local(async move {
                let res = tokentool_platform::web_ai_download_model(kind).await;
                let _ = tx.send(AsyncUiEvent::WebAiModelReady(res));
                ctx_c.request_repaint();
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let ai_dir = self.paths.ai_models_dir();
            std::thread::spawn(move || {
                let (url, fname, max_b, sha) = if kind == "rmbg14" {
                    (
                        RMBG14_ONNX_MODEL_URL,
                        RMBG14_ONNX_MODEL_FILENAME,
                        MAX_RMBG14_MODEL_BYTES,
                        Some(RMBG14_ONNX_MODEL_SHA256),
                    )
                } else {
                    (
                        DEFAULT_ONNX_MODEL_URL,
                        DEFAULT_ONNX_MODEL_FILENAME,
                        MAX_ONNX_MODEL_BYTES,
                        Some(DEFAULT_ONNX_MODEL_SHA256),
                    )
                };
                let dest = ai_dir.join(fname);
                let res = tokentool_platform::download_file_to(url, &dest, max_b, sha)
                    .map(|bytes| (bytes, dest));
                let _ = tx.send(AsyncUiEvent::AiModelDownloaded(res));
                ctx_c.request_repaint();
            });
        }
    }

    pub fn load_local_onnx_model_async(&mut self, ctx: &egui::Context) {
        #[cfg(target_arch = "wasm32")]
        {
            let tx = self.async_tx.clone();
            let ctx_c = ctx.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let mut files = tokentool_platform::pick_open_files_bytes(
                    "Load Local ONNX AI Model",
                    "ONNX Model",
                    &["onnx"],
                    false,
                )
                .await;
                let _ = tx.send(AsyncUiEvent::WebPickedLocalOnnx(files.pop()));
                ctx_c.request_repaint();
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.dialog_in_flight {
                return;
            }
            self.dialog_in_flight = true;
            let tx = self.async_tx.clone();
            let dir = Some(self.paths.ai_models_dir());
            let ctx_c = ctx.clone();
            std::thread::spawn(move || {
                let p = tokentool_platform::pick_open_onnx(dir.as_deref());
                let _ = tx.send(AsyncUiEvent::PickedLocalOnnx(p));
                ctx_c.request_repaint();
            });
        }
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

    pub fn is_pro_tools_visible(&self) -> bool {
        self.config.ui_mode == UiExperienceMode::Pro || self.workspace == WorkspaceMode::CutoutFx
    }

    pub fn open_workspace(&mut self, mode: WorkspaceMode) {
        match mode {
            WorkspaceMode::Frames => {
                if self.frame_studio.is_none() {
                    self.frame_studio = Some(FrameStudioState::new());
                }
                if self.manage_overlays.is_none() {
                    self.manage_overlays = Some(ManageOverlaysState::new(
                        self.paths.overlays_dir.clone(),
                        self.paths.thumbs_cache_dir.clone(),
                    ));
                }
            }
            WorkspaceMode::BatchPdf => {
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
            WorkspaceMode::Print => {
                if self.print_sheet.is_none() {
                    let init_dir = self
                        .config
                        .last_save_file
                        .as_deref()
                        .and_then(|p| p.parent())
                        .map(PathBuf::from);
                    let mut ps = PrintSheetState::new(init_dir);
                    let token_img = self.render_export_token_min_size(1024);
                    ps.add_token(self.config.save_options.token_name.clone(), token_img, 1);
                    self.print_sheet = Some(ps);
                }
            }
            WorkspaceMode::Animate => {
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
            WorkspaceMode::Create | WorkspaceMode::CutoutFx => {}
        }
        self.workspace = mode;
    }

    pub fn open_manage_overlays(&mut self) {
        self.open_workspace(WorkspaceMode::Frames);
        self.frames_subtab = FramesSubTab::Manage;
    }

    pub fn open_frame_studio(&mut self) {
        self.open_workspace(WorkspaceMode::Frames);
        self.frames_subtab = FramesSubTab::Studio;
    }

    pub fn open_print_sheet(&mut self) {
        self.open_workspace(WorkspaceMode::Print);
    }

    pub fn open_anim_studio(&mut self) {
        self.open_workspace(WorkspaceMode::Animate);
    }

    pub fn apply_mood_preset(&mut self, ctx: &egui::Context, preset: MoodPreset) {
        self.push_undo_snapshot();
        preset.apply_to(
            &mut self.config.composition.portrait_effects,
            &mut self.config.composition.overlay_tint,
        );
        self.overlay_tint_dirty = true;
        self.portrait_display_dirty = true;
        self.preview_dirty = true;
        self.set_status(ctx, format!("Applied mood: {}", preset.label()));
    }

    pub fn apply_vtt_export_preset(&mut self, ctx: &egui::Context, preset: VttExportPreset) {
        self.push_undo_snapshot();
        preset.apply_to(
            &mut self.config.composition,
            &mut self.config.save_options,
            &mut self.config.grid_base_px,
        );
        self.active_vtt_preset = Some(preset);
        self.preview_dirty = true;
        let action_hint = if crate::platform_rt::is_web() {
            "click Download Token to export"
        } else {
            "click Save Token As... to export"
        };
        self.set_status(
            ctx,
            if preset == VttExportPreset::FoundryDynamicRing {
                format!("Applied {} preset ({})", preset.label(), preset.subtitle())
            } else {
                format!(
                    "Applied {} preset ({}) — {action_hint}",
                    preset.label(),
                    preset.subtitle()
                )
            },
        );
    }

    pub fn start_editing_batch_item(
        &mut self,
        ctx: &egui::Context,
        id: u64,
        name: String,
        portrait: RgbaImage,
        transform: LayerTransform,
        masks: PortraitMasks,
    ) {
        self.push_undo_snapshot();
        self.portrait_image = Some(portrait);
        self.portrait_gen = self.portrait_gen.wrapping_add(1);
        self.portrait_masks = masks;
        self.mark_erase_mask_dirty();
        self.mark_popout_mask_dirty();
        self.lasso_points.clear();
        self.wand_clip_polygon.clear();
        self.config.composition.portrait_transform = transform;
        self.portrait_display_name = name.clone();
        self.update_token_name_if_unnumbered(&name);
        self.raw_portrait_tex = None;
        self.portrait_display_dirty = true;
        self.preview_dirty = true;
        self.editing_batch_id = Some(id);
        self.workspace = WorkspaceMode::Create;
        self.set_status(ctx, format!("Editing batch item '{name}' — click Done to update batch"));
    }

    pub fn commit_batch_edit_back(&mut self, ctx: &egui::Context) {
        if let Some(id) = self.editing_batch_id.take() {
            let mut saved = false;
            if let Some(ref mut bf) = self.batch_factory {
                saved = bf.update_entry_by_id(
                    id,
                    self.config.composition.portrait_transform,
                    self.portrait_masks.clone(),
                );
            }
            self.workspace = WorkspaceMode::BatchPdf;
            if saved {
                self.set_status(ctx, "Updated batch item framing & masks");
            } else {
                self.set_status(ctx, "Batch item was removed before saving back");
            }
        }
    }

    pub fn send_batch_to_print(&mut self, ctx: &egui::Context, items: Vec<(String, RgbaImage)>) {
        let count = items.len();
        self.open_workspace(WorkspaceMode::Print);
        if let Some(ref mut ps) = self.print_sheet {
            for (name, img) in items {
                ps.add_token(name, img, 1);
            }
        }
        self.set_status(ctx, format!("Sent {count} token(s) to Print Sheet"));
    }

    pub fn collect_all_overlay_files(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        collect_tree_files(&self.overlay_tree, &mut out);
        out
    }

    pub fn new_token(&mut self, ctx: &egui::Context) {
        self.push_undo_snapshot();
        self.portrait_image = None;
        self.background_image = None;
        self.portrait_masks.clear_all();
        self.mark_erase_mask_dirty();
        self.mark_popout_mask_dirty();
        self.lasso_points.clear();
        self.wand_clip_polygon.clear();
        self.editing_batch_id = None;
        self.compare_original = false;
        self.portrait_gen = self.portrait_gen.wrapping_add(1);
        self.background_gen = self.background_gen.wrapping_add(1);
        self.config.composition.portrait_transform = LayerTransform::default();
        self.config.composition.background_transform = LayerTransform::default();
        self.config.composition.portrait_effects = Default::default();
        self.config.composition.clip_portrait = true;
        self.portrait_display_name = "Untitled".to_string();
        self.config.save_options.token_name = "Token".to_string();
        self.portrait_tex = None;
        self.raw_portrait_tex = None;
        self.popout_tex = None;
        self.background_tex = None;
        self.portrait_display_dirty = true;
        self.preview_dirty = true;
        self.active_layer = ActiveLayer::Portrait;
        self.workspace = WorkspaceMode::Create;
        #[cfg(target_arch = "wasm32")]
        {
            self.last_autosave_hash = 0;
            wasm_bindgen_futures::spawn_local(async move {
                let _ = tokentool_platform::idb_clear_autosave_draft().await;
            });
        }
        let msg = self.i18n.t("Started a new blank token").to_string();
        self.set_status(ctx, msg);
    }

    pub fn build_token_project(&self) -> TokenProject {
        TokenProject {
            manifest: ProjectManifest {
                version: 1,
                token_name: self.config.save_options.token_name.clone(),
                portrait_display_name: self.portrait_display_name.clone(),
                grid_base_px: self.config.grid_base_px,
                composition: self.config.composition.clone(),
                overlay_name: self.current_overlay.as_ref().map(|o| o.name.clone()),
            },
            portrait: self.portrait_image.clone(),
            background: self.background_image.clone(),
            overlay: self.current_overlay.clone(),
            masks: self.portrait_masks.clone(),
        }
    }

    pub fn apply_loaded_project(&mut self, ctx: &egui::Context, proj: TokenProject, push_undo: bool) {
        if push_undo {
            self.push_undo_snapshot();
        }
        self.config.composition = proj.manifest.composition;
        self.config.composition.sanitize();
        self.config.grid_base_px = proj.manifest.grid_base_px.clamp(32, 1024);
        if !proj.manifest.token_name.trim().is_empty() {
            self.config.save_options.token_name = proj.manifest.token_name;
        }
        if !proj.manifest.portrait_display_name.trim().is_empty() {
            self.portrait_display_name = proj.manifest.portrait_display_name;
        }
        // Sanitize overlay_path against UNC leaks or arbitrary paths outside overlays_dir.
        if let Some(ref p) = self.config.composition.overlay_path.clone() {
            if tokentool_core::is_unsafe_unc_path(p) {
                self.config.composition.overlay_path = None;
            } else {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let inside = std::fs::canonicalize(&self.paths.overlays_dir)
                        .ok()
                        .zip(std::fs::canonicalize(p).ok())
                        .map(|(root, target)| target.starts_with(&root))
                        .unwrap_or(false);
                    if !inside && !self.in_memory_overlays.contains_key(p) {
                        self.config.composition.overlay_path = None;
                    }
                }
            }
        }
        self.portrait_image = proj.portrait;
        self.background_image = proj.background;
        self.portrait_masks = proj.masks;
        if let Some(ref port) = self.portrait_image {
            let dims = port.dimensions();
            if self
                .portrait_masks
                .erase_mask
                .as_ref()
                .map(|m| m.dimensions() != dims)
                .unwrap_or(false)
            {
                self.portrait_masks.erase_mask = None;
            }
            if self
                .portrait_masks
                .popout_mask
                .as_ref()
                .map(|m| m.dimensions() != dims)
                .unwrap_or(false)
            {
                self.portrait_masks.popout_mask = None;
            }
        } else {
            self.portrait_masks.clear_all();
        }
        self.mark_erase_mask_dirty();
        self.mark_popout_mask_dirty();
        self.lasso_points.clear();
        self.wand_clip_polygon.clear();
        self.editing_batch_id = None;
        self.compare_original = false;
        if let Some(ov) = proj.overlay {
            if let Some(ref p) = self.config.composition.overlay_path {
                if !self.overlay_exists(p) {
                    let vp = self.register_in_memory_overlay(ctx, "Custom", &ov.name, ov.clone());
                    self.config.composition.overlay_path = Some(vp);
                }
            }
            self.current_overlay = Some(ov);
        }
        self.portrait_gen = self.portrait_gen.wrapping_add(1);
        self.background_gen = self.background_gen.wrapping_add(1);
        self.portrait_tex = None;
        self.raw_portrait_tex = None;
        self.popout_tex = None;
        self.background_tex = None;
        self.overlay_tex = None;
        self.overlay_tint_dirty = true;
        self.portrait_display_dirty = true;
        self.preview_dirty = true;
        ctx.request_repaint();
    }

    pub fn save_project_dialog_async(&mut self, ctx: &egui::Context) {
        let stem = tokentool_core::clean_file_name(&self.config.save_options.token_name);
        let default_name = if stem.is_empty() {
            "Token.ttproj".to_string()
        } else {
            format!("{stem}.ttproj")
        };
        #[cfg(target_arch = "wasm32")]
        {
            let proj = self.build_token_project();
            match encode_project_bytes(&proj) {
                Ok(bytes) => {
                    let kb = bytes.len() as f32 / 1024.0;
                    match tokentool_platform::download_bytes(
                        &default_name,
                        "application/octet-stream",
                        &bytes,
                    ) {
                        Ok(()) => self.set_status(
                            ctx,
                            format!("Downloaded project {default_name} ({kb:.0} KB)"),
                        ),
                        Err(e) => self.set_status(ctx, format!("Project download failed: {e}")),
                    }
                }
                Err(e) => self.set_status(ctx, format!("Project save failed: {e}")),
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.dialog_in_flight {
                return;
            }
            self.dialog_in_flight = true;
            let tx = self.async_tx.clone();
            let dir = self
                .config
                .last_save_file
                .as_deref()
                .and_then(|p| p.parent())
                .map(PathBuf::from);
            let ctx_c = ctx.clone();
            std::thread::spawn(move || {
                let p = tokentool_platform::pick_save_project(dir.as_deref(), &default_name);
                let _ = tx.send(AsyncUiEvent::PickedSaveProject(p));
                ctx_c.request_repaint();
            });
        }
    }

    pub fn open_project_dialog_async(&mut self, ctx: &egui::Context) {
        #[cfg(target_arch = "wasm32")]
        {
            let tx = self.async_tx.clone();
            let ctx_c = ctx.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let mut files = tokentool_platform::pick_open_files_bytes(
                    "Open TokenTool Project",
                    "TokenTool Project",
                    &["ttproj"],
                    false,
                )
                .await;
                let _ = tx.send(AsyncUiEvent::WebPickedProject(files.pop()));
                ctx_c.request_repaint();
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.dialog_in_flight {
                return;
            }
            self.dialog_in_flight = true;
            let tx = self.async_tx.clone();
            let dir = self
                .config
                .last_save_file
                .as_deref()
                .and_then(|p| p.parent())
                .map(PathBuf::from);
            let ctx_c = ctx.clone();
            std::thread::spawn(move || {
                let p = tokentool_platform::pick_open_project(dir.as_deref());
                let _ = tx.send(AsyncUiEvent::PickedOpenProject(p));
                ctx_c.request_repaint();
            });
        }
    }

    pub fn print_sheet_entry_count(&self) -> usize {
        self.print_sheet.as_ref().map(|p| p.entry_count()).unwrap_or(0)
    }

    pub fn ensure_print_sheet(&mut self) {
        if self.print_sheet.is_none() {
            let init_dir = self
                .config
                .last_save_file
                .as_deref()
                .and_then(|p| p.parent())
                .map(PathBuf::from);
            self.print_sheet = Some(PrintSheetState::new(init_dir));
        }
    }

    /// Render the active token at high print resolution (at least 1024px on the long edge)
    /// and append it to the Print Sheet queue so 1"–4" 300 DPI prints stay razor sharp.
    pub fn add_current_token_to_print_sheet(&mut self, ctx: &egui::Context) {
        let cur_name = self.config.save_options.token_name.clone();
        let hi_res = self.render_export_token_min_size(1024);
        self.ensure_print_sheet();
        if let Some(ref mut ps) = self.print_sheet {
            ps.add_token(cur_name.clone(), hi_res, 1);
        }
        let total = self.print_sheet_entry_count();
        self.set_status(
            ctx,
            format!("Added '{cur_name}' to Print Sheet (300 DPI • {total} item(s))"),
        );
    }

    pub fn swap_background_and_portrait(&mut self, ctx: &egui::Context) {
        if self.background_image.is_none() && self.portrait_image.is_none() {
            return;
        }
        let had_portrait = self.portrait_image.is_some();
        self.push_undo_snapshot();
        std::mem::swap(&mut self.portrait_image, &mut self.background_image);
        std::mem::swap(
            &mut self.config.composition.portrait_transform,
            &mut self.config.composition.background_transform,
        );
        self.portrait_masks.clear_all();
        self.mark_erase_mask_dirty();
        self.mark_popout_mask_dirty();
        self.lasso_points.clear();
        self.wand_clip_polygon.clear();
        self.portrait_gen = self.portrait_gen.wrapping_add(1);
        self.background_gen = self.background_gen.wrapping_add(1);
        self.portrait_tex = None;
        self.raw_portrait_tex = None;
        self.popout_tex = None;
        self.background_tex = None;
        self.portrait_display_dirty = true;
        self.preview_dirty = true;
        self.active_layer = if self.portrait_image.is_some() {
            ActiveLayer::Portrait
        } else {
            ActiveLayer::Background
        };
        let msg = if had_portrait {
            self.i18n.t("Swapped Background and Portrait layers").to_string()
        } else {
            self.i18n.t("Moved Background image to Portrait layer").to_string()
        };
        self.set_status(ctx, msg);
    }

    pub fn apply_procedural_overlay(
        &mut self,
        ctx: &egui::Context,
        overlay: LoadedOverlay,
        saved_path: Option<PathBuf>,
        psd_bytes: Option<Vec<u8>>,
    ) {
        self.push_undo_snapshot();
        #[cfg(target_arch = "wasm32")]
        let resolved_path = if saved_path.is_some() {
            let vp = self.register_in_memory_overlay(ctx, "Custom", &overlay.name, overlay.clone());
            if let Some(bytes) = psd_bytes {
                self.persist_custom_overlay_web_bytes(&vp, &overlay.name, bytes);
            } else {
                self.persist_custom_overlay_web(&vp, &overlay.name, &overlay);
            }
            Some(vp)
        } else {
            None
        };
        #[cfg(not(target_arch = "wasm32"))]
        let resolved_path = {
            let _ = psd_bytes;
            saved_path
        };

        self.current_overlay = Some(overlay);
        self.overlay_gen = self.overlay_gen.wrapping_add(1);
        self.config.composition.overlay_path = resolved_path.clone();
        self.overlay_tex = None;
        self.overlay_tint_dirty = true;
        self.preview_dirty = true;
        if let Some(p) = resolved_path {
            #[cfg(not(target_arch = "wasm32"))]
            {
                self.refresh_overlay_tree(ctx);
                if let Some(ref mut mgr) = self.manage_overlays {
                    mgr.reload_tree();
                }
            }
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
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(chosen) = path {
                        self.finish_save_token(ctx, chosen, suffix_snapshot);
                    }
                    #[cfg(target_arch = "wasm32")]
                    let _ = (path, suffix_snapshot);
                }
                AsyncUiEvent::PickedSaveFoundry(path_opt) => {
                    self.dialog_in_flight = false;
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(chosen) = path_opt {
                        self.finish_save_foundry_ring(ctx, chosen);
                    }
                    #[cfg(target_arch = "wasm32")]
                    let _ = path_opt;
                }
                AsyncUiEvent::PickedSwarmDir(dir_opt) => {
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(dir) = dir_opt {
                        self.start_swarm_export_worker(ctx, dir);
                    } else {
                        self.dialog_in_flight = false;
                    }
                    #[cfg(target_arch = "wasm32")]
                    {
                        let _ = dir_opt;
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
                    #[cfg(not(target_arch = "wasm32"))]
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
                    #[cfg(target_arch = "wasm32")]
                    let _ = path_opt;
                }
                AsyncUiEvent::PickedLoadPreset(path_opt) => {
                    self.dialog_in_flight = false;
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(p) = path_opt {
                        match load_style_preset(&p) {
                            Ok(preset) => {
                                self.apply_style_preset(ctx, &preset);
                            }
                            Err(e) => self.set_status(ctx, format!("Preset load error: {e}")),
                        }
                    }
                    #[cfg(target_arch = "wasm32")]
                    let _ = path_opt;
                }
                AsyncUiEvent::PickedSaveProject(path_opt) => {
                    self.dialog_in_flight = false;
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(p) = path_opt {
                        self.config.last_save_file = Some(p.clone());
                        let proj = self.build_token_project();
                        match write_project_file(&proj, &p) {
                            Ok(()) => {
                                self.set_status(ctx, format!("Saved project -> {}", p.display()));
                            }
                            Err(e) => {
                                self.set_status(ctx, format!("Project save failed: {e}"));
                            }
                        }
                    }
                    #[cfg(target_arch = "wasm32")]
                    let _ = path_opt;
                }
                AsyncUiEvent::PickedOpenProject(path_opt) => {
                    self.dialog_in_flight = false;
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(p) = path_opt {
                        self.config.last_save_file = Some(p.clone());
                        match read_project_file(&p) {
                            Ok(proj) => {
                                let label = p
                                    .file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("project.ttproj")
                                    .to_string();
                                self.apply_loaded_project(ctx, proj, true);
                                self.set_status(ctx, format!("Opened project '{label}'"));
                            }
                            Err(e) => {
                                self.set_status(ctx, format!("Failed opening project: {e}"));
                            }
                        }
                    }
                    #[cfg(target_arch = "wasm32")]
                    let _ = path_opt;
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
                    let msg = self.i18n.t("Language updated").to_string();
                    self.set_status(ctx, msg);
                }
                AsyncUiEvent::AiStatusDetected(status) => {
                    self.ai_backend_status = status;
                }
                AsyncUiEvent::AiBgRemoved {
                    mask,
                    backend,
                    portrait_gen,
                } => {
                    self.ai_bg_busy = false;
                    // Discard stale background cutout if user swapped portraits mid-job (BUG-26)!
                    let dims_ok = self
                        .portrait_image
                        .as_ref()
                        .map(|p| p.dimensions() == mask.dimensions())
                        .unwrap_or(false);
                    if portrait_gen != self.portrait_gen || !dims_ok {
                        continue;
                    }
                    self.push_undo_snapshot();
                    self.portrait_masks.erase_mask = Some(mask);
                    self.mark_erase_mask_dirty();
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
                AsyncUiEvent::PickedLocalOnnx(path_opt) => {
                    self.dialog_in_flight = false;
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(src) = path_opt {
                        let ai_dir = self.paths.ai_models_dir();
                        let _ = std::fs::create_dir_all(&ai_dir);
                        let fname = src
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("custom.onnx");
                        let dest = ai_dir.join(fname);
                        let copy_res = if std::fs::canonicalize(&src).ok()
                            == std::fs::canonicalize(&dest).ok()
                        {
                            Ok(0)
                        } else {
                            std::fs::copy(&src, &dest)
                        };
                        match copy_res {
                            Ok(_) => {
                                self.ai_backend_status = detect_ai_bg_status(&ai_dir);
                                self.set_status(ctx, format!("Installed local ONNX model '{fname}'"));
                            }
                            Err(e) => {
                                self.set_status(ctx, format!("Failed installing ONNX model: {e}"));
                            }
                        }
                    }
                    #[cfg(target_arch = "wasm32")]
                    let _ = path_opt;
                }
                AsyncUiEvent::WebPickedLocalOnnx(file_opt) => {
                    #[cfg(target_arch = "wasm32")]
                    if let Some((name, bytes)) = file_opt {
                        self.ai_bg_busy = true;
                        let size = bytes.len();
                        let tx = self.async_tx.clone();
                        let ctx_c = ctx.clone();
                        wasm_bindgen_futures::spawn_local(async move {
                            let res = tokentool_platform::web_ai_save_model_bytes(&name, &bytes)
                                .await
                                .map(|saved| (saved, size));
                            let _ = tx.send(AsyncUiEvent::WebAiModelReady(res));
                            ctx_c.request_repaint();
                        });
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    let _ = file_opt;
                }
                AsyncUiEvent::WebAiModelCached(name_opt) => {
                    self.web_ai_model_name = name_opt;
                }
                AsyncUiEvent::WebAiModelReady(res) => {
                    self.ai_bg_busy = false;
                    match res {
                        Ok((name, size)) => {
                            let mb = size as f64 / (1024.0 * 1024.0);
                            self.web_ai_model_name = Some(name.clone());
                            self.set_status(
                                ctx,
                                format!("Neural AI model '{name}' ({mb:.1} MB) ready in browser!"),
                            );
                        }
                        Err(e) => {
                            self.set_status(ctx, format!("Neural AI model error: {e}"));
                        }
                    }
                }
                AsyncUiEvent::WebPickedPortrait(file_opt) => {
                    self.dialog_in_flight = false;
                    #[cfg(target_arch = "wasm32")]
                    if let Some((name, bytes)) = file_opt {
                        self.load_bytes_into_layer(ctx, &name, &bytes, Some(ActiveLayer::Portrait));
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    let _ = file_opt;
                }
                AsyncUiEvent::WebPickedBackground(file_opt) => {
                    self.dialog_in_flight = false;
                    #[cfg(target_arch = "wasm32")]
                    if let Some((name, bytes)) = file_opt {
                        self.load_bytes_into_layer(
                            ctx,
                            &name,
                            &bytes,
                            Some(ActiveLayer::Background),
                        );
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    let _ = file_opt;
                }
                AsyncUiEvent::WebPickedPdf(file_opt) => {
                    self.dialog_in_flight = false;
                    if let Some((name, bytes)) = file_opt {
                        self.open_pdf_bytes(ctx, &name, &bytes);
                    }
                }
                AsyncUiEvent::WebPickedPreset(file_opt) => {
                    self.dialog_in_flight = false;
                    #[cfg(target_arch = "wasm32")]
                    if let Some((_name, bytes)) = file_opt {
                        let text = String::from_utf8_lossy(&bytes);
                        match style_preset_from_toml_string(&text) {
                            Ok(preset) => self.apply_style_preset(ctx, &preset),
                            Err(e) => self.set_status(ctx, format!("Preset load error: {e}")),
                        }
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    let _ = file_opt;
                }
                AsyncUiEvent::WebPickedProject(file_opt) => {
                    self.dialog_in_flight = false;
                    if let Some((name, bytes)) = file_opt {
                        match decode_project_bytes(&bytes) {
                            Ok(proj) => {
                                self.apply_loaded_project(ctx, proj, true);
                                self.set_status(ctx, format!("Opened project '{name}'"));
                            }
                            Err(e) => {
                                self.set_status(ctx, format!("Failed opening project: {e}"));
                            }
                        }
                    }
                }
                AsyncUiEvent::WebClipboardCopied(res) => match res {
                    Ok(()) => self.set_status(ctx, "Copied token image to clipboard"),
                    Err(e) => self.set_status(ctx, format!("Copy failed: {e}")),
                },
                AsyncUiEvent::WebFetchedManifest(text) => {
                    #[cfg(target_arch = "wasm32")]
                    self.ingest_web_overlay_manifest(ctx, &text);
                    #[cfg(not(target_arch = "wasm32"))]
                    let _ = text;
                }
                AsyncUiEvent::WebFetchedThumb(vpath, bytes) => {
                    #[cfg(target_arch = "wasm32")]
                    if let Ok(img) = decode_rgba_from_bytes(&bytes) {
                        let tex =
                            rgba_to_texture(ctx, &format!("ov_rthumb_{}", vpath.display()), &img);
                        self.overlay_thumbs.insert(vpath, tex);
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    let _ = (vpath, bytes);
                }
                AsyncUiEvent::WebFetchedOverlay {
                    fetch_gen,
                    path,
                    name,
                    ext,
                    bytes,
                } => {
                    #[cfg(target_arch = "wasm32")]
                    {
                        if fetch_gen != self.overlay_fetch_gen {
                            continue;
                        }
                        match load_overlay_from_bytes(&name, &ext, &bytes) {
                            Ok(loaded) => {
                                self.in_memory_overlays.insert(path.clone(), loaded.clone());
                                self.push_undo_snapshot();
                                self.config.composition.overlay_path = Some(path);
                                self.current_overlay = Some(loaded);
                                self.overlay_tint_dirty = true;
                                self.preview_dirty = true;
                            }
                            Err(e) => {
                                self.set_status(ctx, format!("Failed loading frame '{name}': {e}"));
                            }
                        }
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    let _ = (fetch_gen, path, name, ext, bytes);
                }
                AsyncUiEvent::WebLoadedCustomOverlays(items) => {
                    #[cfg(target_arch = "wasm32")]
                    {
                        let mut restored = 0usize;
                        let pending = self.pending_web_overlay_path.clone();
                        for (_key, name, bytes) in items {
                            if let Ok(ov) = load_overlay_from_bytes(&name, "psd", &bytes) {
                                let vpath = self.register_in_memory_overlay(ctx, "Custom", &name, ov.clone());
                                restored += 1;
                                if pending.as_ref() == Some(&vpath) {
                                    self.current_overlay = Some(ov);
                                    self.config.composition.overlay_path = Some(vpath);
                                    self.pending_web_overlay_path = None;
                                    self.overlay_tint_dirty = true;
                                    self.preview_dirty = true;
                                }
                            }
                        }
                        if restored > 0 {
                            self.set_status(
                                ctx,
                                format!("Restored {restored} saved custom frame(s)"),
                            );
                        }
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    let _ = items;
                }
                AsyncUiEvent::WebLoadedAutosaveDraft(bytes) => {
                    #[cfg(target_arch = "wasm32")]
                    if !self.user_modified_since_boot {
                        if let Ok(proj) = decode_project_bytes(&bytes) {
                            self.apply_loaded_project(ctx, proj, false);
                            self.last_autosave_hash = self.compute_autosave_hash();
                            self.set_status(ctx, "Restored previous browser session");
                        }
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    let _ = bytes;
                }
                AsyncUiEvent::WebAutosaveError(err) => {
                    self.set_status(ctx, format!("Session autosave failed (storage quota?): {err}"));
                }
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn ingest_web_overlay_manifest(&mut self, ctx: &egui::Context, text: &str) {
        let Ok(manifest) = toml::from_str::<crate::platform_rt::WebOverlayManifest>(text) else {
            return;
        };
        let hidden: std::collections::HashSet<String> = web_sys::window()
            .and_then(|w| w.local_storage().ok().flatten())
            .and_then(|ls| ls.get_item("tokentool_hidden_web_overlays").ok().flatten())
            .map(|s| s.lines().filter(|l| !l.is_empty()).map(str::to_string).collect())
            .unwrap_or_default();
        let mut to_fetch = Vec::new();
        for f in manifest.frames {
            let vpath = PathBuf::from(&f.category).join(format!("{}.{}", f.name, f.ext));
            let key = vpath.to_string_lossy().replace('\\', "/");
            if hidden.contains(&key)
                || self.in_memory_overlays.contains_key(&vpath)
                || self.remote_overlay_urls.contains_key(&vpath)
            {
                continue;
            }
            self.remote_overlay_urls
                .insert(vpath.clone(), (f.file_url, f.ext));
            insert_path_into_tree(&mut self.overlay_tree, &f.category, vpath.clone());
            self.overlay_tree_gen = self.overlay_tree_gen.wrapping_add(1);
            if !f.thumb_url.trim().is_empty() {
                to_fetch.push((vpath, f.thumb_url));
            }
        }
        // Fetch hosted thumbnails asynchronously in small sequential queue so browser stays snappy
        if !to_fetch.is_empty() {
            let tx = self.async_tx.clone();
            let ctx_c = ctx.clone();
            wasm_bindgen_futures::spawn_local(async move {
                for (idx, (vpath, url)) in to_fetch.into_iter().enumerate() {
                    if let Ok(bytes) = tokentool_platform::fetch_bytes(&url).await {
                        let _ = tx.send(AsyncUiEvent::WebFetchedThumb(vpath, bytes));
                        if idx % 4 == 0 {
                            ctx_c.request_repaint();
                        }
                    }
                }
                ctx_c.request_repaint();
            });
        }
    }

    pub fn apply_style_preset(&mut self, ctx: &egui::Context, preset: &StylePreset) {
        let mut clean_preset = preset.clone();
        clean_preset.sanitize();
        self.push_undo_snapshot();
        clean_preset.apply_to(&mut self.config.composition, &mut self.config.save_options);
        if let Some(ref ov_path) = self.config.composition.overlay_path.clone() {
            if let Some(ov) = self.in_memory_overlays.get(ov_path).cloned() {
                self.current_overlay = Some(ov);
            } else {
                #[cfg(target_arch = "wasm32")]
                if let Some((url, ext)) = self.remote_overlay_urls.get(ov_path).cloned() {
                    self.overlay_fetch_gen = self.overlay_fetch_gen.wrapping_add(1);
                    let fetch_gen = self.overlay_fetch_gen;
                    let vpath = ov_path.clone();
                    let name = ov_path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Overlay")
                        .to_string();
                    let tx = self.async_tx.clone();
                    let ctx_c = ctx.clone();
                    wasm_bindgen_futures::spawn_local(async move {
                        if let Ok(bytes) = tokentool_platform::fetch_bytes(&url).await {
                            let _ = tx.send(AsyncUiEvent::WebFetchedOverlay {
                                fetch_gen,
                                path: vpath,
                                name,
                                ext,
                                bytes,
                            });
                            ctx_c.request_repaint();
                        }
                    });
                }
                #[cfg(not(target_arch = "wasm32"))]
                {
                    // Block UNC/SMB leaks & arbitrary local path reads from untrusted .ttstyle files (HIGH-SEC-03).
                    let allowed_local = !is_unsafe_unc_path(ov_path)
                        && std::fs::canonicalize(&self.paths.overlays_dir)
                            .ok()
                            .zip(std::fs::canonicalize(ov_path).ok())
                            .map(|(root, target)| target.starts_with(&root))
                            .unwrap_or(false);
                    if allowed_local && ov_path.is_file() {
                        if let Ok(loaded) = load_overlay(ov_path) {
                            self.current_overlay = Some(loaded);
                        }
                    } else if is_unsafe_unc_path(ov_path) {
                        self.config.composition.overlay_path = None;
                    }
                }
            }
        }
        self.overlay_tint_dirty = true;
        self.portrait_display_dirty = true;
        self.preview_dirty = true;
        self.set_status(ctx, format!("Applied preset '{}'", clean_preset.name));
    }

    pub fn open_batch_factory(&mut self) {
        self.open_workspace(WorkspaceMode::BatchPdf);
    }

    pub fn open_pdf_dialog_async(&mut self, ctx: &egui::Context) {
        let tx = self.async_tx.clone();
        let ctx_c = ctx.clone();
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(async move {
            let mut files =
                tokentool_platform::pick_open_files_bytes("Open PDF Rulebook", "PDF", &["pdf"], false)
                    .await;
            let _ = tx.send(AsyncUiEvent::WebPickedPdf(files.pop()));
            ctx_c.request_repaint();
        });
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.dialog_in_flight {
                return;
            }
            self.dialog_in_flight = true;
            let init_dir = self.config.pdf.last_pdf_dir.clone();
            std::thread::spawn(move || {
                let picked = tokentool_platform::pick_open_pdf(init_dir.as_deref());
                let _ = tx.send(AsyncUiEvent::PickedOpenPdf(picked));
                ctx_c.request_repaint();
            });
        }
    }

    pub fn open_portrait_dialog_async(&mut self, ctx: &egui::Context) {
        let tx = self.async_tx.clone();
        let ctx_c = ctx.clone();
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(async move {
            let mut files = tokentool_platform::pick_open_files_bytes(
                "Select Portrait Image",
                "Images",
                &["png", "jpg", "jpeg", "jfif", "webp", "gif", "bmp", "tif", "tiff", "psd"],
                false,
            )
            .await;
            let _ = tx.send(AsyncUiEvent::WebPickedPortrait(files.pop()));
            ctx_c.request_repaint();
        });
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.dialog_in_flight {
                return;
            }
            self.dialog_in_flight = true;
            let init_dir = self.config.last_portrait_dir.clone();
            std::thread::spawn(move || {
                let picked =
                    tokentool_platform::pick_open_image("Select Portrait Image", init_dir.as_deref());
                let _ = tx.send(AsyncUiEvent::PickedPortraitImage(picked));
                ctx_c.request_repaint();
            });
        }
    }

    pub fn open_background_dialog_async(&mut self, ctx: &egui::Context) {
        let tx = self.async_tx.clone();
        let ctx_c = ctx.clone();
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(async move {
            let mut files = tokentool_platform::pick_open_files_bytes(
                "Select Background Image",
                "Images",
                &["png", "jpg", "jpeg", "jfif", "webp", "gif", "bmp", "tif", "tiff", "psd"],
                false,
            )
            .await;
            let _ = tx.send(AsyncUiEvent::WebPickedBackground(files.pop()));
            ctx_c.request_repaint();
        });
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.dialog_in_flight {
                return;
            }
            self.dialog_in_flight = true;
            let init_dir = self.config.last_background_dir.clone();
            std::thread::spawn(move || {
                let picked = tokentool_platform::pick_open_image(
                    "Select Background Image",
                    init_dir.as_deref(),
                );
                let _ = tx.send(AsyncUiEvent::PickedBackgroundImage(picked));
                ctx_c.request_repaint();
            });
        }
    }

    pub fn open_foundry_ring_save_async(&mut self, ctx: &egui::Context) {
        if self.dialog_in_flight {
            return;
        }
        if self.portrait_image.is_none() {
            self.set_status(ctx, "Load a portrait image first");
            return;
        }
        let mut fmt = self.config.save_options.token_format;
        if matches!(fmt, OutputImageFormat::Jpg) {
            fmt = OutputImageFormat::Png;
        }
        let safe_stem = tokentool_core::clean_file_name(&self.config.save_options.token_name);
        let stem = if safe_stem.is_empty() { "token" } else { &safe_stem };
        let init_name = format!("{stem}_foundry_ring.{}", fmt.extension());
        #[cfg(target_arch = "wasm32")]
        {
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
            match encode_image_bytes_with_options(
                &img,
                fmt,
                self.config.composition.export_quality,
                self.config.save_options.jpg_matte_rgb,
            ) {
                Ok(bytes) => {
                    let mime = crate::platform_rt::mime_for_image_format(fmt);
                    match tokentool_platform::download_bytes(&init_name, mime, &bytes) {
                        Ok(()) => {
                            self.set_status(ctx, format!("Downloaded {init_name}"));
                        }
                        Err(e) => self.set_status(ctx, format!("Download error: {e}")),
                    }
                }
                Err(e) => self.set_status(ctx, format!("Foundry encode error: {e}")),
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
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
                let picked = tokentool_platform::pick_save_token(
                    init_dir.as_deref(),
                    &init_name,
                    fmt,
                    false,
                );
                let _ = tx.send(AsyncUiEvent::PickedSaveFoundry(picked));
                ctx_c.request_repaint();
            });
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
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
        let ext = chosen.extension().and_then(|e| e.to_str()).unwrap_or("png");
        let fmt = OutputImageFormat::from_extension(ext).unwrap_or(OutputImageFormat::Png);
        let fmt = if matches!(fmt, OutputImageFormat::Jpg) {
            OutputImageFormat::Png
        } else {
            fmt
        };
        match write_image_file_with_options(
            &img,
            fmt,
            self.config.composition.export_quality,
            self.config.save_options.jpg_matte_rgb,
            &chosen,
        )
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
        #[cfg(target_arch = "wasm32")]
        {
            let clean_base = tokentool_core::clean_file_name(&self.config.save_options.token_name);
            let base = if clean_base.is_empty() {
                "token"
            } else {
                &clean_base
            };
            let res = export_swarm_zip_bytes(
                &self.config.composition,
                self.current_overlay.as_ref(),
                self.background_image.as_ref(),
                self.portrait_image.as_ref(),
                Some(&self.portrait_masks),
                self.unclipped_export_canvas_size(),
                base,
                self.config.save_options.token_format,
                self.swarm_count,
                self.swarm_use_letters,
                self.swarm_cycle_tints,
            );
            match res {
                Ok((n, bytes)) => {
                    let fname = format!("{base}_swarm_{n}.zip");
                    match tokentool_platform::download_bytes(&fname, "application/zip", &bytes) {
                        Ok(()) => self.set_status(ctx, format!("Downloaded {n} swarm tokens ({fname})")),
                        Err(e) => self.set_status(ctx, format!("Download error: {e}")),
                    }
                }
                Err(e) => self.set_status(ctx, format!("Swarm export failed: {e}")),
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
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
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn start_swarm_export_worker(&mut self, ctx: &egui::Context, out_dir: PathBuf) {
        let comp = self.config.composition.clone();
        let overlay = self.current_overlay.clone();
        let bg = self.background_image.clone();
        let port = self.portrait_image.clone();
        let masks = self.portrait_masks.clone();
        let canvas_sz = self.unclipped_export_canvas_size();
        let clean_base = tokentool_core::clean_file_name(&self.config.save_options.token_name);
        let base_name = if clean_base.is_empty() {
            "token".to_string()
        } else {
            clean_base
        };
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
        let stem = if self.preset_name_input.trim().is_empty() {
            "custom_style".to_string()
        } else {
            tokentool_core::clean_file_name(&self.preset_name_input)
        };
        let fname = format!("{stem}.ttstyle");
        #[cfg(target_arch = "wasm32")]
        {
            let preset = StylePreset::from_current(
                stem,
                &self.config.composition,
                &self.config.save_options,
            );
            match style_preset_to_toml_string(&preset) {
                Ok(text) => {
                    match tokentool_platform::download_bytes(
                        &fname,
                        "text/plain;charset=utf-8",
                        text.as_bytes(),
                    ) {
                        Ok(()) => self.set_status(ctx, format!("Downloaded {fname}")),
                        Err(e) => self.set_status(ctx, format!("Preset download error: {e}")),
                    }
                }
                Err(e) => self.set_status(ctx, format!("Preset encode error: {e}")),
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.dialog_in_flight = true;
            let tx = self.async_tx.clone();
            let ctx_c = ctx.clone();
            std::thread::spawn(move || {
                let p = tokentool_platform::pick_save_style_preset(None, &fname);
                let _ = tx.send(AsyncUiEvent::PickedSavePreset(p));
                ctx_c.request_repaint();
            });
        }
    }

    pub fn open_load_preset_async(&mut self, ctx: &egui::Context) {
        let tx = self.async_tx.clone();
        let ctx_c = ctx.clone();
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(async move {
            let mut files = tokentool_platform::pick_open_files_bytes(
                "Load Style Preset (.ttstyle)",
                "TokenTool Style",
                &["ttstyle", "toml"],
                false,
            )
            .await;
            let _ = tx.send(AsyncUiEvent::WebPickedPreset(files.pop()));
            ctx_c.request_repaint();
        });
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.dialog_in_flight {
                return;
            }
            self.dialog_in_flight = true;
            std::thread::spawn(move || {
                let p = tokentool_platform::pick_open_style_preset(None);
                let _ = tx.send(AsyncUiEvent::PickedLoadPreset(p));
                ctx_c.request_repaint();
            });
        }
    }

    pub fn start_screen_capture_async(&mut self, ctx: &egui::Context) {
        if self.capture_in_flight {
            return;
        }
        self.capture_in_flight = true;
        let tx = self.async_tx.clone();
        let ctx_c = ctx.clone();
        #[cfg(target_arch = "wasm32")]
        {
            self.set_status(ctx, "Choose a tab, window, or screen to capture...");
            wasm_bindgen_futures::spawn_local(async move {
                let res = tokentool_platform::capture_screen_web().await;
                let _ = tx.send(AsyncUiEvent::ScreenCaptured(res));
                ctx_c.request_repaint();
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let initial = initial_capture_rect(self.config.window_region_selector);
            let btn_label = self.i18n.t("Capture (Enter) | Esc").to_string();
            self.set_status(
                ctx,
                "Position green frame & press Enter or click Capture (Esc cancels)",
            );
            std::thread::spawn(move || {
                let res =
                    tokentool_platform::open_native_region_selector_localized(initial, &btn_label)
                        .map_err(|e| e.to_string());
                let _ = tx.send(AsyncUiEvent::ScreenCaptured(res));
                ctx_c.request_repaint();
            });
        }
    }

    pub fn switch_locale_async(&mut self, ctx: &egui::Context, code: &str) {
        let code_owned = code.to_string();
        #[cfg(target_arch = "wasm32")]
        {
            let bundle = I18n::load_for_locale(&code_owned, None);
            self.config.locale = code_owned;
            self.i18n = bundle;
            let msg = self.i18n.t("Language updated").to_string();
            self.set_status(ctx, msg);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let tx = self.async_tx.clone();
            let ctx_c = ctx.clone();
            std::thread::spawn(move || {
                let jimg = discover_installed_jimage();
                let bundle = I18n::load_for_locale(&code_owned, jimg.as_deref());
                let _ = tx.send(AsyncUiEvent::LocaleLoaded(code_owned, bundle));
                ctx_c.request_repaint();
            });
        }
    }

    pub fn ensure_checker_texture(&mut self, ctx: &egui::Context) -> TextureHandle {
        if let Some(ref tex) = self.checker_tex {
            return tex.clone();
        }
        let sz = 16usize;
        let dark_col = egui::Color32::from_rgba_unmultiplied(
            theme::CHECKER_DARK[0],
            theme::CHECKER_DARK[1],
            theme::CHECKER_DARK[2],
            theme::CHECKER_DARK[3],
        );
        let light_col = egui::Color32::from_rgba_unmultiplied(
            theme::CHECKER_LIGHT[0],
            theme::CHECKER_LIGHT[1],
            theme::CHECKER_LIGHT[2],
            theme::CHECKER_LIGHT[3],
        );
        let mut pixels = vec![dark_col; sz * sz];
        for y in 0..sz {
            for x in 0..sz {
                let is_dark = ((x / 8) + (y / 8)) % 2 == 1;
                pixels[y * sz + x] = if is_dark { dark_col } else { light_col };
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

    #[cfg(not(target_arch = "wasm32"))]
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
            let _ = cache.prune_orphans(30 * 24 * 3600);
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
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.overlay_tree = scan_overlay_tree(&self.paths.overlays_dir);
            self.overlay_tree_gen = self.overlay_tree_gen.wrapping_add(1);
            self.overlay_thumbs.clear();
            self.start_thumbnail_cache_loader(ctx.clone());
            // Clear dangling overlay reference if the active overlay file was deleted in Manage Folders
            if let Some(ref cur) = self.config.composition.overlay_path {
                if !cur.is_file() && !self.in_memory_overlays.contains_key(cur) {
                    self.config.composition.overlay_path = None;
                    self.current_overlay = Some(default_demo_overlay(&self.paths.overlays_dir));
                    self.overlay_tint_dirty = true;
                    self.preview_dirty = true;
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = ctx;
    }

    pub fn select_overlay_path(&mut self, ctx: &egui::Context, path: &Path) {
        #[cfg(target_arch = "wasm32")]
        let upgraded = self.upgrade_web_starter_overlay_if_needed(path);
        #[cfg(not(target_arch = "wasm32"))]
        let upgraded: Option<LoadedOverlay> = None;

        if let Some(loaded) = upgraded.or_else(|| self.in_memory_overlays.get(path).cloned()) {
            self.push_undo_snapshot();
            self.config.composition.overlay_path = Some(path.to_path_buf());
            self.current_overlay = Some(loaded);
            self.overlay_gen = self.overlay_gen.wrapping_add(1);
            self.overlay_tex = None;
            self.overlay_tint_dirty = true;
            self.preview_dirty = true;
            return;
        }
        #[cfg(target_arch = "wasm32")]
        if let Some((url, ext)) = self.remote_overlay_urls.get(path).cloned() {
            self.overlay_fetch_gen = self.overlay_fetch_gen.wrapping_add(1);
            let fetch_gen = self.overlay_fetch_gen;
            let vpath = path.to_path_buf();
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Overlay")
                .to_string();
            let tx = self.async_tx.clone();
            let ctx_c = ctx.clone();
            self.set_status(ctx, format!("Loading frame '{name}'..."));
            wasm_bindgen_futures::spawn_local(async move {
                if let Ok(bytes) = tokentool_platform::fetch_bytes(&url).await {
                    let _ = tx.send(AsyncUiEvent::WebFetchedOverlay {
                        fetch_gen,
                        path: vpath,
                        name,
                        ext,
                        bytes,
                    });
                    ctx_c.request_repaint();
                }
            });
            return;
        }
        match load_overlay(path) {
            Ok(loaded) => {
                self.push_undo_snapshot();
                self.config.composition.overlay_path = Some(path.to_path_buf());
                self.current_overlay = Some(loaded);
                self.overlay_gen = self.overlay_gen.wrapping_add(1);
                self.overlay_tex = None;
                self.overlay_tint_dirty = true;
                self.preview_dirty = true;
            }
            Err(e) => {
                tracing::error!("Failed to load overlay {:?}: {e}", path);
                self.set_status_kind(
                    ctx,
                    theme::StatusKind::Error,
                    format!("Failed to load overlay: {e}"),
                );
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
        self.portrait_gen = self.portrait_gen.wrapping_add(1);
        self.raw_portrait_tex = None;
        self.portrait_masks.clear_all();
        self.mark_erase_mask_dirty();
        self.mark_popout_mask_dirty();
        self.lasso_points.clear();
        self.wand_clip_polygon.clear();
        self.config.composition.portrait_transform =
            LayerTransform::fit_to_frame(iw, ih, fw, fh, true);
        if let Some(name) = suggested_name {
            self.portrait_display_name = name.to_string();
            self.update_token_name_if_unnumbered(name);
        } else {
            self.portrait_display_name = self.config.save_options.token_name.clone();
        }
        self.editing_batch_id = None;
        self.portrait_display_dirty = true;
        self.preview_dirty = true;
        ctx.request_repaint();
    }

    pub fn set_background(&mut self, ctx: &egui::Context, img: RgbaImage) {
        self.push_undo_snapshot();
        self.background_tex = Some(rgba_to_texture(ctx, "active_background", &img));
        self.background_image = Some(img);
        self.background_gen = self.background_gen.wrapping_add(1);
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

    pub fn load_bytes_into_layer(
        &mut self,
        ctx: &egui::Context,
        filename: &str,
        bytes: &[u8],
        target: Option<ActiveLayer>,
    ) {
        let lower = filename.to_ascii_lowercase();
        if lower.ends_with(".pdf") {
            self.open_pdf_bytes(ctx, filename, bytes);
            return;
        }
        let stem = Path::new(filename)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("image");
        let img = if lower.ends_with(".psd") {
            tokentool_core::load_overlay_from_bytes(stem, "psd", bytes)
                .map(|o| o.overlay_rgba)
                .map_err(|e| e.to_string())
        } else {
            tokentool_core::decode_rgba_from_bytes(bytes)
        };
        match img {
            Ok(rgba) => {
                let layer = target.unwrap_or(self.active_layer);
                self.active_layer = layer;
                self.load_image_into_active_layer(ctx, rgba, Some(stem));
            }
            Err(e) => {
                self.set_status(ctx, format!("Error loading '{filename}': {e}"));
            }
        }
    }

    pub fn open_pdf_bytes(&mut self, ctx: &egui::Context, filename: &str, bytes: &[u8]) {
        match PdfViewerState::open_bytes(
            filename,
            bytes,
            self.config.pdf.save_format,
            self.config.pdf.min_export_dimension,
            self.config.pdf.last_export_dir.clone(),
        ) {
            Ok(viewer) => {
                self.pdf_viewer = Some(viewer);
                self.config.batch_pdf_drawer_open = true;
                self.open_workspace(WorkspaceMode::BatchPdf);
                self.set_status(ctx, format!("Opened PDF '{filename}'"));
            }
            Err(e) => {
                self.set_status(ctx, format!("Error opening PDF: {e}"));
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
                self.config.batch_pdf_drawer_open = true;
                self.open_workspace(WorkspaceMode::BatchPdf);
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
        if self.raw_portrait_tex.is_none() {
            if let Some(ref img) = self.portrait_image {
                self.raw_portrait_tex = Some(rgba_to_texture(ctx, "active_portrait_raw", img));
            }
        }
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
    /// File-size byte estimation is debounced (~220ms) so WebP/PNG encoding never stalls drag frames!
    pub fn recompute_preview_if_dirty(&mut self, ctx: &egui::Context) {
        if self.preview_dirty {
            self.preview_dirty = false;

            let mut preview_comp = self.config.composition.clone();
            let max_side = preview_comp.overlay_width.max(preview_comp.overlay_height);
            let mut preview_canvas = self.unclipped_export_canvas_size();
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
            self.preview_tex = Some(rgba_to_texture(ctx, "token_preview", &composed));
            self.preview_image = Some(composed);
            self.est_bytes_dirty = true;
            self.est_bytes_due = Instant::now() + Duration::from_millis(220);
            ctx.request_repaint_after(Duration::from_millis(230));
        }

        if self.est_bytes_dirty && Instant::now() >= self.est_bytes_due {
            self.est_bytes_dirty = false;
            if let Some(ref composed) = self.preview_image {
                let area_ratio = ((self.config.composition.overlay_width as f64
                    * self.config.composition.overlay_height as f64)
                    / (composed.width().max(1) as f64 * composed.height().max(1) as f64))
                    .max(1.0);
                if self.config.save_options.export_rptok {
                    let png_len = encode_image_bytes_with_options(
                        composed,
                        OutputImageFormat::Png,
                        self.config.composition.export_quality,
                        self.config.save_options.jpg_matte_rgb,
                    )
                    .ok()
                    .map(|b| (b.len() as f64) * area_ratio.powf(0.85))
                    .unwrap_or(0.0);
                    let port_extra = self.portrait_image.as_ref().map(|p| {
                        (p.width() as f64 * p.height() as f64 * 0.45).min(6_000_000.0)
                    }).unwrap_or(0.0);
                    self.preview_est_bytes = Some((png_len + port_extra + 2048.0).round() as usize);
                } else {
                    self.preview_est_bytes = encode_image_bytes_with_options(
                        composed,
                        self.config.save_options.token_format,
                        self.config.composition.export_quality,
                        self.config.save_options.jpg_matte_rgb,
                    )
                    .ok()
                    .map(|b| ((b.len() as f64) * area_ratio.powf(0.85)).round() as usize);
                }
            }
        }
    }

    /// Stable zoom-independent canvas dimensions when exporting with `clip_portrait == false` (BUG-26).
    pub fn unclipped_export_canvas_size(&self) -> (u32, u32) {
        let ow = self.config.composition.overlay_width.max(64);
        let oh = self.config.composition.overlay_height.max(64);
        if self.config.composition.clip_portrait {
            (ow, oh)
        } else {
            ((ow * 2).min(4096), (oh * 2).min(4096))
        }
    }

    pub fn render_export_token(&self) -> RgbaImage {
        compose_token_for_export_with_masks(
            &self.config.composition,
            self.current_overlay.as_ref(),
            self.background_image.as_ref(),
            self.portrait_image.as_ref(),
            Some(&self.portrait_masks),
            self.unclipped_export_canvas_size(),
        )
    }

    /// Render the active token ensuring the overlay's long edge is at least `min_side` px
    /// (upscaling composition coordinates cleanly from the full-resolution source artwork for 300 DPI print).
    pub fn render_export_token_min_size(&self, min_side: u32) -> RgbaImage {
        let mut comp = self.config.composition.clone();
        let max_side = comp.overlay_width.max(comp.overlay_height).max(1);
        let scale = if max_side < min_side {
            (min_side as f64 / max_side as f64).min(6.0)
        } else {
            1.0
        };
        if scale > 1.001 {
            comp.overlay_width = ((comp.overlay_width as f64) * scale).round().min(2400.0) as u32;
            comp.overlay_height = ((comp.overlay_height as f64) * scale).round().min(2400.0) as u32;
            comp.portrait_transform.translate_x *= scale;
            comp.portrait_transform.translate_y *= scale;
            comp.portrait_transform.scale *= scale;
            comp.background_transform.translate_x *= scale;
            comp.background_transform.translate_y *= scale;
            comp.background_transform.scale *= scale;
            comp.portrait_effects.blur_radius *= scale as f32;
            comp.overlay_tint.inner_shadow_blur *= scale as f32;
            comp.portrait_effects.outer_shadow_blur *= scale as f32;
        }
        let ow = comp.overlay_width.max(64);
        let oh = comp.overlay_height.max(64);
        let unclipped = if comp.clip_portrait {
            (ow, oh)
        } else {
            ((ow * 2).min(2400), (oh * 2).min(2400))
        };
        compose_token_for_export_with_masks(
            &comp,
            self.current_overlay.as_ref(),
            self.background_image.as_ref(),
            self.portrait_image.as_ref(),
            Some(&self.portrait_masks),
            unclipped,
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

        #[cfg(target_arch = "wasm32")]
        {
            let token_img = self.render_export_token();
            let res = if self.config.save_options.export_rptok {
                let portrait = self.render_export_portrait();
                encode_rptok_bytes(
                    &self.config.save_options.token_name,
                    &token_img,
                    portrait.as_ref(),
                )
                .map(|b| (b, "application/zip"))
            } else {
                let fmt = self.config.save_options.token_format;
                encode_image_bytes_with_options(
                    &token_img,
                    fmt,
                    self.config.composition.export_quality,
                    self.config.save_options.jpg_matte_rgb,
                )
                .map(|b| (b, crate::platform_rt::mime_for_image_format(fmt)))
            };
            match res {
                Ok((bytes, mime)) => match tokentool_platform::download_bytes(&init_name, mime, &bytes)
                {
                    Ok(()) => {
                        if self.config.save_options.use_file_numbering {
                            self.config.save_options.file_name_suffix = suffix_copy;
                            let (_, next) = tokentool_core::format_numbered_stem(
                                &self.config.save_options.token_name,
                                &self.config.save_options.file_name_suffix,
                            );
                            self.config.save_options.file_name_suffix = next;
                        }
                        if let Some(ov_path) = self.config.composition.overlay_path.clone() {
                            self.config.push_recent_overlay(ov_path);
                        }
                        self.set_status(ctx, format!("Downloaded {init_name}"));
                    }
                    Err(e) => self.set_status(ctx, format!("Download error: {e}")),
                },
                Err(e) => self.set_status(ctx, format!("Encode error: {e}")),
            }
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            self.dialog_in_flight = true;
            let init_dir = self
                .config
                .last_save_file
                .as_deref()
                .and_then(|p| p.parent())
                .map(Path::to_path_buf);
            let preferred_fmt = self.config.save_options.token_format;
            let include_rptok = self.config.save_options.export_rptok;
            let tx = self.async_tx.clone();
            let ctx_c = ctx.clone();

            std::thread::spawn(move || {
                let chosen = tokentool_platform::pick_save_token(
                    init_dir.as_deref(),
                    &init_name,
                    preferred_fmt,
                    include_rptok,
                );
                let _ = tx.send(AsyncUiEvent::PickedSaveToken {
                    path: chosen,
                    suffix_snapshot: suffix_copy,
                });
                ctx_c.request_repaint();
            });
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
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
            write_image_file_with_options(
                &token_img,
                fmt,
                self.config.composition.export_quality,
                self.config.save_options.jpg_matte_rgb,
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
        #[cfg(target_arch = "wasm32")]
        {
            match encode_image_bytes_with_options(
                &token_img,
                OutputImageFormat::Png,
                95,
                self.config.save_options.jpg_matte_rgb,
            ) {
                Ok(png_bytes) => {
                    let tx = self.async_tx.clone();
                    let ctx_c = ctx.clone();
                    wasm_bindgen_futures::spawn_local(async move {
                        let res = tokentool_platform::clipboard_copy_png_web(&png_bytes).await;
                        let _ = tx.send(AsyncUiEvent::WebClipboardCopied(res));
                        ctx_c.request_repaint();
                    });
                }
                Err(e) => self.set_status(ctx, format!("Copy encode failed: {e}")),
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut suffix_copy = self.config.save_options.file_name_suffix.clone();
            let tmp_path = build_output_path(
                &transfer_temp_dir(),
                &self.config.save_options.token_name,
                self.config.save_options.token_format,
                self.config.save_options.use_file_numbering,
                &mut suffix_copy,
                false,
            );
            let written = write_image_file_with_options(
                &token_img,
                self.config.save_options.token_format,
                self.config.composition.export_quality,
                self.config.save_options.jpg_matte_rgb,
                &tmp_path,
            )
            .is_ok();
            match tokentool_platform::clipboard_copy_token(
                &token_img,
                written.then_some(tmp_path.as_path()),
            ) {
                Ok(()) => self.set_status(ctx, "Copied token image to clipboard"),
                Err(e) => {
                    let _ = std::fs::remove_file(&tmp_path);
                    self.set_status(ctx, format!("Copy failed: {e}"));
                }
            }
        }
    }

    pub fn paste_from_clipboard(&mut self, ctx: &egui::Context) {
        let tx = self.async_tx.clone();
        let ctx_c = ctx.clone();
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(async move {
            let res = tokentool_platform::clipboard_paste_web().await;
            let _ = tx.send(AsyncUiEvent::ClipboardPasted(res));
            ctx_c.request_repaint();
        });
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(move || {
            let res = tokentool_platform::clipboard_paste().map_err(|e| e.to_string());
            let _ = tx.send(AsyncUiEvent::ClipboardPasted(res));
            ctx_c.request_repaint();
        });
    }

    pub fn start_token_drag_out(&mut self, ctx: &egui::Context, secondary_drag: bool) {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = secondary_drag;
            self.save_token_dialog(ctx);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let tmp_dir = transfer_temp_dir();
            let mut drag_files = Vec::new();
            let mut next_suffix = self.config.save_options.file_name_suffix.clone();
            let mut drag_preview_img: Option<RgbaImage> = None;

            if secondary_drag {
                // Right-drag exports ONLY the portrait image into CF_HDROP (BUG-20)!
                let Some(port_img) = self.render_export_portrait() else {
                    self.set_status(ctx, "No portrait image loaded");
                    return;
                };
                let portrait_name = self.config.save_options.effective_portrait_name();
                let pfmt = if self.config.save_options.use_background_on_drag {
                    OutputImageFormat::Jpg
                } else {
                    self.config.save_options.portrait_format
                };
                let ppath = build_output_path(
                    &tmp_dir,
                    &portrait_name,
                    pfmt,
                    self.config.save_options.use_file_numbering,
                    &mut next_suffix,
                    true,
                );
                if write_image_file_with_options(
                    &port_img,
                    pfmt,
                    self.config.composition.export_quality,
                    self.config.save_options.jpg_matte_rgb,
                    &ppath,
                )
                .is_ok()
                {
                    drag_files.push(ppath);
                    drag_preview_img = Some(port_img);
                }
            } else {
                let token_img = self.render_export_token();
                if self.config.save_options.export_rptok {
                    let base = build_output_path(
                        &tmp_dir,
                        &self.config.save_options.token_name,
                        OutputImageFormat::Png,
                        self.config.save_options.use_file_numbering,
                        &mut next_suffix,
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
                    }
                } else {
                    let token_path = build_output_path(
                        &tmp_dir,
                        &self.config.save_options.token_name,
                        self.config.save_options.token_format,
                        self.config.save_options.use_file_numbering,
                        &mut next_suffix,
                        false,
                    );
                    if write_image_file_with_options(
                        &token_img,
                        self.config.save_options.token_format,
                        self.config.composition.export_quality,
                        self.config.save_options.jpg_matte_rgb,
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
                        &mut next_suffix,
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
                            if write_image_file_with_options(
                                &port_img,
                                pfmt,
                                self.config.composition.export_quality,
                                self.config.save_options.jpg_matte_rgb,
                                &ppath,
                            )
                            .is_ok()
                            {
                                drag_files.push(ppath);
                            }
                        }
                    }
                }
                drag_preview_img = Some(token_img);
            }

            if drag_files.is_empty() {
                self.set_status(ctx, "Drag-out failed: could not prepare temporary file");
                return;
            }

            match tokentool_platform::start_file_drag(&drag_files, drag_preview_img.as_ref()) {
                Ok(true) => {
                    if self.config.save_options.use_file_numbering {
                        self.config.save_options.file_name_suffix = next_suffix;
                    }
                    if let Some(ov_path) = self.config.composition.overlay_path.clone() {
                        self.config.push_recent_overlay(ov_path);
                    }
                    self.set_status(
                        ctx,
                        if secondary_drag {
                            "Portrait dragged out successfully"
                        } else {
                            "Token dragged out successfully"
                        },
                    );
                }
                Ok(false) => {
                    // Clean up temporary files & preserve numbering suffix when drag is cancelled!
                    for f in &drag_files {
                        let _ = std::fs::remove_file(f);
                    }
                }
                Err(e) => {
                    for f in &drag_files {
                        let _ = std::fs::remove_file(f);
                    }
                    self.set_status(ctx, format!("Drag-out unavailable: {e}"));
                }
            }
        }
    }

    pub fn reset_all_settings(&mut self, ctx: &egui::Context) {
        self.push_undo_snapshot();
        self.config = AppConfig::default();
        self.i18n = I18n::load_for_locale(&self.config.locale, None);
        self.portrait_image = Some(default_demo_portrait());
        self.portrait_gen = self.portrait_gen.wrapping_add(1);
        self.portrait_display_name = "demo_portrait".to_string();
        self.editing_batch_id = None;
        self.portrait_masks.clear_all();
        self.mark_erase_mask_dirty();
        self.mark_popout_mask_dirty();
        self.lasso_points.clear();
        self.wand_clip_polygon.clear();
        self.portrait_tex = None;
        self.raw_portrait_tex = None;
        self.popout_tex = None;
        self.portrait_display_dirty = true;
        self.background_image = None;
        self.background_gen = self.background_gen.wrapping_add(1);
        self.background_tex = None;
        #[cfg(target_arch = "wasm32")]
        {
            if let Some(ls) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
                let _ = ls.remove_item("tokentool_config_toml");
            }
            wasm_bindgen_futures::spawn_local(async move {
                let _ = tokentool_platform::idb_clear_autosave_draft().await;
            });
            self.last_autosave_hash = 0;
            self.last_web_saved_toml.clear();
            self.init_web_overlays(ctx);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.current_overlay = Some(default_demo_overlay(&self.paths.overlays_dir));
        }
        self.overlay_tex = None;
        self.overlay_tint_dirty = true;
        self.active_layer = ActiveLayer::Portrait;
        self.active_tool = CanvasTool::Move;
        self.config.composition = TokenComposition::default();
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = std::fs::remove_file(self.paths.last_session_project_path());
            let _ = std::fs::remove_file(self.paths.last_portrait_path());
            let _ = std::fs::remove_file(self.paths.last_background_path());
            let _ = save_config(&self.paths, &self.config);
        }
        self.preview_dirty = true;
        self.set_status(ctx, "All UI settings reset to defaults");
    }

    pub fn persist_on_exit(&mut self) {
        if let Some(ref pdf) = self.pdf_viewer {
            pdf.cancel_all();
            self.config.pdf.save_format = pdf.save_format;
            self.config.pdf.min_export_dimension = pdf.min_dimension;
            self.config.pdf.last_export_dir = pdf.last_export_dir.clone();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = self.paths.ensure_dirs();
            let sess_path = self.paths.last_session_project_path();
            if self.portrait_image.is_some() || self.background_image.is_some() {
                let proj = self.build_token_project();
                let _ = write_project_file(&proj, &sess_path);
            } else {
                let _ = std::fs::remove_file(&sess_path);
            }
            let _ = save_config(&self.paths, &self.config);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn transfer_temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join("tokentool-rs-transfer");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

#[cfg(not(target_arch = "wasm32"))]
fn cleanup_stale_transfer_temp_files() {
    let dir = std::env::temp_dir().join("tokentool-rs-transfer");
    if !dir.is_dir() {
        return;
    }
    let cutoff = std::time::Duration::from_secs(24 * 60 * 60);
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.filter_map(Result::ok) {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let stale = p
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.elapsed().ok())
                .map(|age| age > cutoff)
                .unwrap_or(false);
            if stale {
                let _ = std::fs::remove_file(p);
            }
        }
    }
}

pub fn rgba_to_texture(ctx: &egui::Context, name: &str, img: &RgbaImage) -> TextureHandle {
    let (w, h) = img.dimensions();
    let color = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw());
    ctx.load_texture(name, color, TextureOptions::LINEAR)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn scan_overlay_tree(root: &Path) -> OverlayDirNode {
    scan_overlay_tree_depth(root, 0)
}

#[cfg(not(target_arch = "wasm32"))]
fn scan_overlay_tree_depth(root: &Path, depth: usize) -> OverlayDirNode {
    const MAX_OVERLAY_TREE_DEPTH: usize = 8;
    let name = root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("overlays")
        .to_string();
    let mut subdirs = Vec::new();
    let mut files = Vec::new();

    if depth < MAX_OVERLAY_TREE_DEPTH {
        if let Ok(entries) = std::fs::read_dir(root) {
            for entry in entries.filter_map(Result::ok) {
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                // Never traverse symlinks/junctions to prevent directory escape & cycles (CRIT-SEC-03).
                if ft.is_symlink() {
                    continue;
                }
                let p = entry.path();
                if ft.is_dir() {
                    subdirs.push(scan_overlay_tree_depth(&p, depth + 1));
                } else if ft.is_file() && is_supported_overlay_path(&p) {
                    files.push(p);
                }
            }
        }
    }
    subdirs.sort_by_key(|a| a.name.to_lowercase());
    files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));

    OverlayDirNode {
        name,
        path: root.to_path_buf(),
        subdirs,
        files,
    }
}

#[cfg(target_arch = "wasm32")]
fn remove_path_from_tree(node: &mut OverlayDirNode, target: &Path) {
    node.files.retain(|p| p != target);
    for sub in &mut node.subdirs {
        remove_path_from_tree(sub, target);
    }
}

#[cfg(target_arch = "wasm32")]
fn prune_empty_dirs(node: &mut OverlayDirNode) {
    for sub in &mut node.subdirs {
        prune_empty_dirs(sub);
    }
    node.subdirs
        .retain(|d| !d.files.is_empty() || !d.subdirs.is_empty());
}

#[cfg(target_arch = "wasm32")]
pub fn scan_overlay_tree(root: &Path) -> OverlayDirNode {
    OverlayDirNode {
        name: root
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("overlays")
            .to_string(),
        path: root.to_path_buf(),
        subdirs: Vec::new(),
        files: Vec::new(),
    }
}

fn insert_path_into_tree(root: &mut OverlayDirNode, category: &str, vpath: PathBuf) {
    let segments: Vec<&str> = category
        .split(['/', '\\'])
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "overlays" && *s != "." && *s != "..")
        .collect();
    if segments.is_empty() {
        if !root.files.contains(&vpath) {
            root.files.push(vpath);
        }
        return;
    }
    let mut node = root;
    let mut acc_path = PathBuf::new();
    for seg in segments {
        acc_path.push(seg);
        let idx = if let Some(pos) = node.subdirs.iter().position(|d| d.name == seg) {
            pos
        } else {
            node.subdirs.push(OverlayDirNode {
                name: seg.to_string(),
                path: acc_path.clone(),
                subdirs: Vec::new(),
                files: Vec::new(),
            });
            node.subdirs
                .sort_by_key(|a| a.name.to_lowercase());
            node.subdirs
                .iter()
                .position(|d| d.name == seg)
                .unwrap_or(0)
        };
        node = &mut node.subdirs[idx];
    }
    if !node.files.contains(&vpath) {
        node.files.push(vpath);
    }
}

fn collect_tree_files(node: &OverlayDirNode, out: &mut Vec<PathBuf>) {
    for d in &node.subdirs {
        collect_tree_files(d, out);
    }
    out.extend(node.files.iter().cloned());
}
