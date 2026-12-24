use egui::{ColorImage, TextureHandle, TextureOptions};
use image::RgbaImage;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use tokentool_assets::{
    default_demo_overlay, default_demo_portrait, discover_installed_jimage, I18n,
};
use tokentool_core::compositor::compose_token_for_export;
use tokentool_core::naming::build_output_path;
use tokentool_core::{
    compose_portrait_with_background, compose_token, is_supported_overlay_path, load_config,
    load_overlay, save_config, write_image_file, write_rptok_file, ActiveLayer, AppConfig,
    AppPaths, LayerTransform, LoadedOverlay, OutputImageFormat, OverlayThumbCache,
    TokenComposition, WindowGeometry,
};
use tokentool_platform::{CaptureRect, ClipboardPayload};
use walkdir::WalkDir;

use crate::manage_overlays::ManageOverlaysState;
use crate::pdf_viewer::PdfViewerState;
use crate::region_selector::initial_capture_rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccordionSection {
    Save,
    Background,
    Portrait,
    Overlay,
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
    PickedPortraitImage(Option<PathBuf>),
    PickedBackgroundImage(Option<PathBuf>),
    ClipboardPasted(Result<ClipboardPayload, String>),
    ScreenCaptured(Result<Option<(RgbaImage, CaptureRect)>, String>),
    LocaleLoaded(String, I18n),
}

pub struct TokenToolApp {
    pub paths: AppPaths,
    pub config: AppConfig,
    pub i18n: I18n,
    pub active_layer: ActiveLayer,
    pub open_section: AccordionSection,

    // Layer images & GPU textures
    pub portrait_image: Option<RgbaImage>,
    pub portrait_tex: Option<TextureHandle>,
    pub background_image: Option<RgbaImage>,
    pub background_tex: Option<TextureHandle>,
    pub current_overlay: Option<LoadedOverlay>,
    pub overlay_tex: Option<TextureHandle>,
    pub preview_image: Option<RgbaImage>,
    pub preview_tex: Option<TextureHandle>,
    pub preview_dirty: bool,
    pub last_canvas_size: (u32, u32),
    pub checker_tex: Option<TextureHandle>,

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
    pub show_credits: bool,
    pub show_reset_confirm: bool,

    // UI status message (uses std::time::Instant to avoid ever nesting egui Context locks)
    pub status_msg: Option<(String, std::time::Instant)>,
}

impl TokenToolApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let jimage = discover_installed_jimage();
        // Load custom Horta font if available from installed JImage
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

        // First-run: if overlays dir is empty and installed JImage exists, install defaults!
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

        // Restore cached last portrait / background, or load default demo assets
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
        let (async_tx, async_rx) = mpsc::channel();

        let mut app = Self {
            paths,
            config,
            i18n,
            active_layer: ActiveLayer::Portrait,
            open_section: AccordionSection::Overlay,
            portrait_image,
            portrait_tex: None,
            background_image,
            background_tex: None,
            current_overlay,
            overlay_tex: None,
            preview_image: None,
            preview_tex: None,
            preview_dirty: true,
            last_canvas_size: (571, 769),
            checker_tex: None,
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
            show_credits: false,
            show_reset_confirm: false,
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
            }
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
                self.config.composition.overlay_path = Some(path.to_path_buf());
                self.overlay_tex = Some(rgba_to_texture(ctx, "active_overlay", &loaded.overlay_rgba));
                self.current_overlay = Some(loaded);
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
        self.portrait_tex = Some(rgba_to_texture(ctx, "active_portrait", &img));
        self.portrait_image = Some(img);
        self.config.composition.portrait_transform = LayerTransform::default();
        if let Some(name) = suggested_name {
            self.update_token_name_if_unnumbered(name);
        }
        self.preview_dirty = true;
    }

    pub fn set_background(&mut self, ctx: &egui::Context, img: RgbaImage) {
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
            image::open(path)
                .map(|i| i.to_rgba8())
                .map_err(|e| e.to_string())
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
        if self.portrait_tex.is_none() {
            if let Some(ref img) = self.portrait_image {
                self.portrait_tex = Some(rgba_to_texture(ctx, "active_portrait", img));
            }
        }
        if self.background_tex.is_none() {
            if let Some(ref img) = self.background_image {
                self.background_tex = Some(rgba_to_texture(ctx, "active_background", img));
            }
        }
        if self.overlay_tex.is_none() {
            if let Some(ref ov) = self.current_overlay {
                self.overlay_tex = Some(rgba_to_texture(ctx, "active_overlay", &ov.overlay_rgba));
            }
        }
    }

    /// Recomputes the 200x200 sidebar preview at capped preview resolution (<= 256px)
    /// so continuous drags & sliders stay 60 FPS even on 2048x2048 backgrounds.
    /// Actual exports always use `render_export_token()` at full requested dimensions.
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

        let composed = compose_token(
            &preview_comp,
            self.current_overlay.as_ref(),
            self.background_image.as_ref(),
            self.portrait_image.as_ref(),
            preview_canvas,
        );
        self.preview_tex = Some(rgba_to_texture(ctx, "token_preview", &composed));
        self.preview_image = Some(composed);
    }

    pub fn render_export_token(&self) -> RgbaImage {
        compose_token_for_export(
            &self.config.composition,
            self.current_overlay.as_ref(),
            self.background_image.as_ref(),
            self.portrait_image.as_ref(),
            self.last_canvas_size,
        )
    }

    pub fn render_export_portrait(&self) -> Option<RgbaImage> {
        let port = self.portrait_image.as_ref()?;
        if self.config.save_options.use_background_on_drag
            && (self.config.composition.background_color[3] > 0 || self.background_image.is_some())
        {
            Some(compose_portrait_with_background(
                port,
                self.config.composition.background_color,
                self.background_image.as_ref(),
            ))
        } else {
            Some(port.clone())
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
            write_image_file(&token_img, fmt, &chosen)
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
        let written =
            write_image_file(&token_img, self.config.save_options.token_format, &tmp_path).is_ok();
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
            if write_image_file(&token_img, self.config.save_options.token_format, &token_path)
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
                    if write_image_file(&port_img, pfmt, &ppath).is_ok() {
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
        self.config = AppConfig::default();
        self.portrait_image = Some(default_demo_portrait());
        self.portrait_tex = None;
        self.background_image = None;
        self.background_tex = None;
        self.current_overlay = Some(default_demo_overlay(&self.paths.overlays_dir));
        self.overlay_tex = None;
        self.active_layer = ActiveLayer::Portrait;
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
