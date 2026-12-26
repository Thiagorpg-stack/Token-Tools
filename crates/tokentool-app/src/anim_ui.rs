use crate::icons::{AppIcon, IconAtlas};
use crate::platform_rt::{Duration, Instant};
use crate::texture_util::rgba_to_texture;
use crate::theme;
use crate::widgets;
use egui::{
    Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, TextureHandle, Ui,
    Vec2,
};
use image::RgbaImage;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
#[cfg(target_arch = "wasm32")]
use tokentool_core::{
    encode_animated_token_bytes_with_quality, encode_webm_frame, mux_webm_frames,
    prepare_webm_encoder_config, EncodedWebmFrame, WebmEncoderConfig,
};
#[cfg(not(target_arch = "wasm32"))]
use tokentool_core::{
    read_file_bounded, render_animated_sources_with_progress,
    write_animated_token_file_with_quality, MAX_ANIM_MEDIA_FILE_BYTES,
};
use tokentool_core::{
    anim_out_size, clean_file_name, compose_token_for_export_with_masks,
    decode_animated_image_frames, decode_rgba_from_bytes, encode_animated_webm_with_quality,
    encode_image_bytes_with_quality, overlays_from_animated_frames, render_animation_frame,
    slice_sprite_sheet, AnimatedOutputFormat, LayerTransform, LoadedOverlay, OutputImageFormat,
    PortraitMasks, TokenAnimationPreset, TokenAnimationSpec, TokenComposition, TokenMotionEffect,
    TokenVfxEffect, ELEMENTAL_FX_SWATCHES,
};

#[cfg(target_arch = "wasm32")]
const MAX_ANIM_PIXEL_BUDGET_BYTES: u64 = 64 * 1024 * 1024;
#[cfg(not(target_arch = "wasm32"))]
const MAX_ANIM_PIXEL_BUDGET_BYTES: u64 = 256 * 1024 * 1024;

fn scale_composition(comp: &TokenComposition, max_side: u32) -> TokenComposition {
    let mut out = comp.clone();
    let cur_max = out.overlay_width.max(out.overlay_height).max(1);
    if cur_max != max_side {
        let scale = max_side as f64 / cur_max as f64;
        out.overlay_width = ((out.overlay_width as f64) * scale).round().max(32.0) as u32;
        out.overlay_height = ((out.overlay_height as f64) * scale).round().max(32.0) as u32;
        out.portrait_transform.scale *= scale;
        out.portrait_transform.translate_x *= scale;
        out.portrait_transform.translate_y *= scale;
        out.background_transform.scale *= scale;
        out.background_transform.translate_x *= scale;
        out.background_transform.translate_y *= scale;
        out.portrait_effects.blur_radius *= scale as f32;
        out.overlay_tint.inner_shadow_blur *= scale as f32;
        out.portrait_effects.outer_shadow_blur *= scale as f32;
    }
    out
}

fn check_anim_memory_budget(w: u32, h: u32, frames: usize, clip_portrait: bool) -> Result<(), String> {
    let (ew, eh) = if clip_portrait {
        (w as u64, h as u64)
    } else {
        ((w as u64 * 2).min(4096), (h as u64 * 2).min(4096))
    };
    let est = ew
        .saturating_mul(eh)
        .saturating_mul(4)
        .saturating_mul(frames.max(1) as u64);
    if est > MAX_ANIM_PIXEL_BUDGET_BYTES {
        let mb = est as f64 / (1024.0 * 1024.0);
        let lim = MAX_ANIM_PIXEL_BUDGET_BYTES as f64 / (1024.0 * 1024.0);
        return Err(format!(
            "Animation requires ~{mb:.0} MB (limit {lim:.0} MB). Reduce size or frame count."
        ));
    }
    Ok(())
}

type PickedAnimPortraitLoad = Result<(String, Vec<(RgbaImage, u32)>, PathBuf), String>;
type PickedAnimOverlayLoad = Result<(String, Vec<(LoadedOverlay, u32)>, PathBuf), String>;
type PickedSpriteSheetLoad = Result<(String, RgbaImage, PathBuf), String>;

#[allow(dead_code)]
enum AnimAsyncMsg {
    PickedAnimPortrait(Option<PickedAnimPortraitLoad>),
    WebPickedAnimPortrait(Option<(String, Vec<u8>)>),
    PickedAnimOverlay(Option<PickedAnimOverlayLoad>),
    WebPickedAnimOverlay(Option<(String, Vec<u8>)>),
    PickedSpriteSheet(Option<PickedSpriteSheetLoad>),
    WebPickedSpriteSheet(Option<(String, Vec<u8>)>),
    PickedSave {
        path: Option<PathBuf>,
        format: AnimatedOutputFormat,
    },
    WebTriggerExport {
        filename: String,
        format: AnimatedOutputFormat,
    },
    ExportProgress(u32, u32),
    ExportDone(Result<(usize, PathBuf), String>),
}

#[cfg(target_arch = "wasm32")]
struct WebAnimExportJob {
    filename: String,
    format: AnimatedOutputFormat,
    comp: TokenComposition,
    overlay: Option<LoadedOverlay>,
    overlay_anim_frames: Option<Arc<Vec<(LoadedOverlay, u32)>>>,
    background: Option<RgbaImage>,
    portrait: Option<RgbaImage>,
    portrait_anim_frames: Option<Arc<Vec<(RgbaImage, u32)>>>,
    masks: Option<PortraitMasks>,
    spec: TokenAnimationSpec,
    apply_effect_over_media: bool,
    quality: u8,
    total_frames: usize,
    frames_out: Vec<(RgbaImage, u32)>,
    webm_cfg: Option<WebmEncoderConfig>,
    webm_encoded: Vec<EncodedWebmFrame>,
}

pub struct AnimStudioState {
    pub spec: TokenAnimationSpec,
    pub playing: bool,
    pub portrait_anim_frames: Option<Arc<Vec<(RgbaImage, u32)>>>,
    pub portrait_anim_transform: LayerTransform,
    pub portrait_anim_source_name: Option<String>,
    pub overlay_anim_frames: Option<Arc<Vec<(LoadedOverlay, u32)>>>,
    pub overlay_anim_source_name: Option<String>,
    pub apply_effect_over_media: bool,
    pub sheet_image: Option<(String, RgbaImage)>,
    pub sheet_cols: u32,
    pub sheet_rows: u32,
    pub sheet_max_frames: u32,
    pub sheet_fps: u32,
    pub sheet_target_overlay: bool,
    pub output_format: AnimatedOutputFormat,
    pub export_max_side: Option<u32>,
    pub quality: u8,
    preview_cache: Vec<Option<TextureHandle>>,
    preview_cache_hash: u64,
    cur_frame_idx: usize,
    last_tick: Instant,
    accum_ms: f32,
    last_input_hash: u64,
    est_sample_frame: Option<RgbaImage>,
    est_kb: Option<f32>,
    est_key: (u64, usize, Option<u32>, u8, u8, u8, u8, u32, bool, bool),
    busy: bool,
    export_progress: Option<(u32, u32)>,
    export_cancel: Arc<AtomicBool>,
    #[cfg(target_arch = "wasm32")]
    web_export_job: Option<WebAnimExportJob>,
    status: Option<String>,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    last_dir: Option<PathBuf>,
    tx: Sender<AnimAsyncMsg>,
    rx: Receiver<AnimAsyncMsg>,
}

impl AnimStudioState {
    pub fn new(last_dir: Option<PathBuf>) -> Self {
        let (tx, rx) = mpsc::channel();
        let mut spec = TokenAnimationSpec::default();
        spec.apply_preset(TokenAnimationPreset::BlazingBoss);
        spec.frame_count = 16;
        spec.fps = 16;
        Self {
            spec,
            playing: true,
            portrait_anim_frames: None,
            portrait_anim_transform: LayerTransform::default(),
            portrait_anim_source_name: None,
            overlay_anim_frames: None,
            overlay_anim_source_name: None,
            apply_effect_over_media: false,
            sheet_image: None,
            sheet_cols: 4,
            sheet_rows: 4,
            sheet_max_frames: 16,
            sheet_fps: 12,
            sheet_target_overlay: false,
            output_format: AnimatedOutputFormat::WebmVp8,
            export_max_side: Some(280),
            quality: 82,
            preview_cache: Vec::new(),
            preview_cache_hash: 0,
            cur_frame_idx: 0,
            last_tick: Instant::now(),
            accum_ms: 0.0,
            last_input_hash: 0,
            est_sample_frame: None,
            est_kb: None,
            est_key: (0, 0, None, 0, 0, 0, 0, 0, false, false),
            busy: false,
            export_progress: None,
            export_cancel: Arc::new(AtomicBool::new(false)),
            #[cfg(target_arch = "wasm32")]
            web_export_job: None,
            status: None,
            last_dir,
            tx,
            rx,
        }
    }

    pub fn has_animated_media(&self) -> bool {
        self.portrait_anim_frames.is_some() || self.overlay_anim_frames.is_some()
    }

    #[allow(clippy::too_many_arguments)]
    fn compute_input_hash(
        comp: &TokenComposition,
        overlay: Option<&LoadedOverlay>,
        overlay_anim: Option<&Arc<Vec<(LoadedOverlay, u32)>>>,
        background: Option<&RgbaImage>,
        portrait: Option<&RgbaImage>,
        portrait_anim: Option<&Arc<Vec<(RgbaImage, u32)>>>,
        portrait_anim_tf: &LayerTransform,
        masks: Option<&PortraitMasks>,
        spec: &TokenAnimationSpec,
        apply_effect_over_media: bool,
    ) -> u64 {
        let mut h = DefaultHasher::new();
        if let Some(pf) = portrait_anim {
            (Arc::as_ptr(pf) as usize).hash(&mut h);
            pf.len().hash(&mut h);
            portrait_anim_tf.scale.to_bits().hash(&mut h);
            portrait_anim_tf.translate_x.to_bits().hash(&mut h);
            portrait_anim_tf.translate_y.to_bits().hash(&mut h);
            portrait_anim_tf.rotation_deg.to_bits().hash(&mut h);
            portrait_anim_tf.flip_x.hash(&mut h);
            portrait_anim_tf.flip_y.hash(&mut h);
        } else if let Some(p) = portrait {
            (p.as_raw().as_ptr() as usize).hash(&mut h);
            p.dimensions().hash(&mut h);
        }
        if let Some(of) = overlay_anim {
            (Arc::as_ptr(of) as usize).hash(&mut h);
            of.len().hash(&mut h);
        } else if let Some(ov) = overlay {
            (ov.overlay_rgba.as_raw().as_ptr() as usize).hash(&mut h);
            ov.name.hash(&mut h);
            ov.native_width.hash(&mut h);
            ov.native_height.hash(&mut h);
        }
        apply_effect_over_media.hash(&mut h);
        if let Some(b) = background {
            (b.as_raw().as_ptr() as usize).hash(&mut h);
            b.dimensions().hash(&mut h);
        }
        if portrait_anim.is_none() {
            if let Some(m) = masks {
                if let Some(ref em) = m.erase_mask {
                    (em.as_raw().as_ptr() as usize).hash(&mut h);
                    em.dimensions().hash(&mut h);
                    for &b in em.as_raw().iter().step_by(257) {
                        b.hash(&mut h);
                    }
                }
                if let Some(ref pm) = m.popout_mask {
                    (pm.as_raw().as_ptr() as usize).hash(&mut h);
                    pm.dimensions().hash(&mut h);
                    for &b in pm.as_raw().iter().step_by(257) {
                        b.hash(&mut h);
                    }
                }
            }
        }
        (spec.resolved_motion() as u8).hash(&mut h);
        (spec.resolved_vfx() as u8).hash(&mut h);
        spec.frame_count.hash(&mut h);
        spec.fps.hash(&mut h);
        spec.intensity.to_bits().hash(&mut h);
        spec.reverse.hash(&mut h);
        spec.accent_color.hash(&mut h);

        comp.overlay_width.hash(&mut h);
        comp.overlay_height.hash(&mut h);
        comp.overlay_opacity.to_bits().hash(&mut h);
        comp.clip_portrait.hash(&mut h);
        comp.overlay_use_as_base.hash(&mut h);
        comp.background_color.hash(&mut h);
        comp.overlay_tint.tint_color.hash(&mut h);
        comp.overlay_tint.hue_shift_deg.to_bits().hash(&mut h);
        comp.overlay_tint.saturation.to_bits().hash(&mut h);
        comp.overlay_tint.brightness.to_bits().hash(&mut h);
        comp.overlay_tint.inner_shadow_opacity.to_bits().hash(&mut h);
        comp.overlay_tint.inner_shadow_blur.to_bits().hash(&mut h);
        for tf in [&comp.portrait_transform, &comp.background_transform] {
            tf.scale.to_bits().hash(&mut h);
            tf.translate_x.to_bits().hash(&mut h);
            tf.translate_y.to_bits().hash(&mut h);
            tf.rotation_deg.to_bits().hash(&mut h);
            tf.flip_x.hash(&mut h);
            tf.flip_y.hash(&mut h);
        }
        let fx = &comp.portrait_effects;
        fx.grayscale.hash(&mut h);
        fx.invert.hash(&mut h);
        fx.brightness.to_bits().hash(&mut h);
        fx.contrast.to_bits().hash(&mut h);
        fx.saturation.to_bits().hash(&mut h);
        fx.hue_shift_deg.to_bits().hash(&mut h);
        fx.opacity.to_bits().hash(&mut h);
        fx.blur_radius.to_bits().hash(&mut h);
        fx.glow_level.to_bits().hash(&mut h);
        fx.tint_color.hash(&mut h);
        fx.outer_shadow_opacity.to_bits().hash(&mut h);
        fx.outer_shadow_blur.to_bits().hash(&mut h);
        comp.badge.enabled.hash(&mut h);
        comp.badge.text.hash(&mut h);
        (comp.badge.corner as u8).hash(&mut h);
        comp.badge.size_ratio.to_bits().hash(&mut h);
        comp.badge.bg_color.hash(&mut h);
        comp.badge.text_color.hash(&mut h);
        comp.badge.outline_color.hash(&mut h);
        h.finish()
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    fn effective_export_comp(&self, comp: &TokenComposition) -> TokenComposition {
        let mut base = comp.clone();
        if self.portrait_anim_frames.is_some() {
            base.portrait_transform = self.portrait_anim_transform;
        }
        if let Some(target_side) = self.export_max_side {
            scale_composition(&base, target_side)
        } else {
            base
        }
    }

    fn total_timeline_frames(&self) -> usize {
        let p_len = self.portrait_anim_frames.as_ref().map_or(0, |v| v.len());
        let o_len = self.overlay_anim_frames.as_ref().map_or(0, |v| v.len());
        if p_len > 0 || o_len > 0 {
            p_len.max(o_len).max(1)
        } else {
            self.spec.frame_count.clamp(2, 60) as usize
        }
    }

    fn frame_delay_at(&self, idx: usize) -> u32 {
        let p_len = self.portrait_anim_frames.as_ref().map_or(0, |v| v.len());
        let o_len = self.overlay_anim_frames.as_ref().map_or(0, |v| v.len());
        if p_len >= o_len && p_len > 0 {
            self.portrait_anim_frames.as_ref().unwrap()[idx % p_len].1.max(16)
        } else if o_len > 0 {
            self.overlay_anim_frames.as_ref().unwrap()[idx % o_len].1.max(16)
        } else {
            self.spec.frame_delay_ms().max(16)
        }
    }

    fn invalidate_preview_cache(&mut self) {
        self.preview_cache.clear();
        self.preview_cache_hash = 0;
        self.est_sample_frame = None;
    }

    pub fn clear_portrait_anim(&mut self) {
        self.portrait_anim_frames = None;
        self.portrait_anim_source_name = None;
        self.cur_frame_idx = 0;
        self.accum_ms = 0.0;
        self.invalidate_preview_cache();
    }

    pub fn clear_overlay_anim(&mut self) {
        self.overlay_anim_frames = None;
        self.overlay_anim_source_name = None;
        self.cur_frame_idx = 0;
        self.accum_ms = 0.0;
        self.invalidate_preview_cache();
    }

    pub fn clear_all_animated_media(&mut self) {
        self.portrait_anim_frames = None;
        self.portrait_anim_source_name = None;
        self.overlay_anim_frames = None;
        self.overlay_anim_source_name = None;
        self.cur_frame_idx = 0;
        self.accum_ms = 0.0;
        self.invalidate_preview_cache();
    }

    pub fn pick_portrait_anim_async(&mut self, ctx: &egui::Context) {
        if self.busy {
            return;
        }
        let tx = self.tx.clone();
        let ctx_clone = ctx.clone();
        #[cfg(target_arch = "wasm32")]
        {
            wasm_bindgen_futures::spawn_local(async move {
                let mut files = tokentool_platform::pick_open_files_bytes(
                    "Load Animated Portrait (WebP / APNG / GIF)",
                    "Animated Images",
                    &["webp", "png", "apng", "gif"],
                    false,
                )
                .await;
                let _ = tx.send(AnimAsyncMsg::WebPickedAnimPortrait(files.pop()));
                ctx_clone.request_repaint();
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.busy = true;
            self.status = Some("Waiting for file dialog...".to_string());
            let dir = self.last_dir.clone();
            std::thread::spawn(move || {
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let p = tokentool_platform::pick_open_animated_media(
                        "Open Animated Portrait (WebP / APNG / GIF)",
                        dir.as_deref(),
                    )?;
                    let loaded = read_file_bounded(&p, MAX_ANIM_MEDIA_FILE_BYTES)
                        .map_err(|e| e.to_string())
                        .and_then(|b| decode_animated_image_frames(&b))
                        .map(|frames| {
                            let name = p
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("animated")
                                .to_string();
                            (name, frames, p)
                        });
                    Some(loaded)
                }))
                .unwrap_or_else(|_| Some(Err("Unexpected error loading animated portrait".to_string())));
                let _ = tx.send(AnimAsyncMsg::PickedAnimPortrait(res));
                ctx_clone.request_repaint();
            });
        }
    }

    pub fn pick_overlay_anim_async(&mut self, ctx: &egui::Context) {
        if self.busy {
            return;
        }
        let tx = self.tx.clone();
        let ctx_clone = ctx.clone();
        #[cfg(target_arch = "wasm32")]
        {
            wasm_bindgen_futures::spawn_local(async move {
                let mut files = tokentool_platform::pick_open_files_bytes(
                    "Load Animated Frame / Overlay (WebP / APNG / GIF)",
                    "Animated Images",
                    &["webp", "png", "apng", "gif"],
                    false,
                )
                .await;
                let _ = tx.send(AnimAsyncMsg::WebPickedAnimOverlay(files.pop()));
                ctx_clone.request_repaint();
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.busy = true;
            self.status = Some("Waiting for file dialog...".to_string());
            let dir = self.last_dir.clone();
            std::thread::spawn(move || {
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let p = tokentool_platform::pick_open_animated_media(
                        "Open Animated Frame / Overlay (WebP / APNG / GIF)",
                        dir.as_deref(),
                    )?;
                    let loaded = read_file_bounded(&p, MAX_ANIM_MEDIA_FILE_BYTES)
                        .map_err(|e| e.to_string())
                        .and_then(|b| decode_animated_image_frames(&b))
                        .map(|frames| {
                            let name = p
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("animated_frame")
                                .to_string();
                            let ovs = overlays_from_animated_frames(&frames, &name);
                            (name, ovs, p)
                        });
                    Some(loaded)
                }))
                .unwrap_or_else(|_| Some(Err("Unexpected error loading animated overlay".to_string())));
                let _ = tx.send(AnimAsyncMsg::PickedAnimOverlay(res));
                ctx_clone.request_repaint();
            });
        }
    }

    pub fn pick_sprite_sheet_async(&mut self, ctx: &egui::Context) {
        if self.busy {
            return;
        }
        let tx = self.tx.clone();
        let ctx_clone = ctx.clone();
        #[cfg(target_arch = "wasm32")]
        {
            wasm_bindgen_futures::spawn_local(async move {
                let mut files = tokentool_platform::pick_open_files_bytes(
                    "Load Sprite Sheet Image",
                    "Image",
                    &["png", "webp", "jpg", "jpeg", "gif", "bmp"],
                    false,
                )
                .await;
                let _ = tx.send(AnimAsyncMsg::WebPickedSpriteSheet(files.pop()));
                ctx_clone.request_repaint();
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.busy = true;
            self.status = Some("Waiting for file dialog...".to_string());
            let dir = self.last_dir.clone();
            std::thread::spawn(move || {
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let p = tokentool_platform::pick_open_image(
                        "Open Sprite Sheet Image",
                        dir.as_deref(),
                    )?;
                    let loaded = read_file_bounded(&p, MAX_ANIM_MEDIA_FILE_BYTES)
                        .map_err(|e| e.to_string())
                        .and_then(|b| decode_rgba_from_bytes(&b))
                        .map(|img| {
                            let name = p
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("spritesheet.png")
                                .to_string();
                            (name, img, p)
                        });
                    Some(loaded)
                }))
                .unwrap_or_else(|_| Some(Err("Unexpected error loading sprite sheet".to_string())));
                let _ = tx.send(AnimAsyncMsg::PickedSpriteSheet(res));
                ctx_clone.request_repaint();
            });
        }
    }

    pub fn pick_save_async(
        &mut self,
        ctx: &egui::Context,
        default_stem: &str,
        format: AnimatedOutputFormat,
    ) {
        if self.busy {
            return;
        }
        let ext = format.extension();
        let clean_stem = clean_file_name(default_stem);
        let stem = if clean_stem.is_empty() {
            "token"
        } else {
            clean_stem.as_str()
        };
        let def = format!("{stem}_anim.{ext}");
        #[cfg(target_arch = "wasm32")]
        {
            let _ = self.tx.send(AnimAsyncMsg::WebTriggerExport {
                filename: def,
                format,
            });
            ctx.request_repaint();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.busy = true;
            self.status = Some("Waiting for save dialog...".to_string());
            let tx = self.tx.clone();
            let dir = self.last_dir.clone();
            let ctx_clone = ctx.clone();
            std::thread::spawn(move || {
                let path = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    tokentool_platform::pick_save_animated(dir.as_deref(), &def, format)
                }))
                .ok()
                .flatten();
                let _ = tx.send(AnimAsyncMsg::PickedSave { path, format });
                ctx_clone.request_repaint();
            });
        }
    }

    fn install_portrait_frames(
        &mut self,
        name: String,
        frames: Vec<(RgbaImage, u32)>,
        comp: &TokenComposition,
    ) {
        let count = frames.len();
        if let Some((first, _)) = frames.first() {
            self.portrait_anim_transform = LayerTransform::fit_to_frame(
                first.width(),
                first.height(),
                comp.overlay_width,
                comp.overlay_height,
                true,
            );
        }
        self.portrait_anim_frames = Some(Arc::new(frames));
        self.portrait_anim_source_name = Some(name.clone());
        self.invalidate_preview_cache();
        self.cur_frame_idx = 0;
        self.accum_ms = 0.0;
        self.status = Some(format!(
            "Loaded animated portrait '{name}' ({count} frames)."
        ));
    }

    fn install_overlay_frames(&mut self, name: String, overlays: Vec<(LoadedOverlay, u32)>) {
        let count = overlays.len();
        self.overlay_anim_frames = Some(Arc::new(overlays));
        self.overlay_anim_source_name = Some(name.clone());
        self.invalidate_preview_cache();
        self.cur_frame_idx = 0;
        self.accum_ms = 0.0;
        self.status = Some(format!(
            "Loaded animated frame '{name}' ({count} frames)."
        ));
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show_embedded(
        &mut self,
        ui: &mut Ui,
        icons: &mut IconAtlas,
        i18n: &tokentool_assets::I18n,
        comp: &TokenComposition,
        overlay: Option<&LoadedOverlay>,
        background: Option<&RgbaImage>,
        portrait: Option<&RgbaImage>,
        masks: Option<&PortraitMasks>,
        default_stem: &str,
        checker_tex: Option<&TextureHandle>,
    ) {
        let ctx = ui.ctx().clone();

        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                AnimAsyncMsg::PickedAnimPortrait(res_opt) => {
                    self.busy = false;
                    #[cfg(not(target_arch = "wasm32"))]
                    match res_opt {
                        Some(Ok((name, frames, p))) => {
                            self.last_dir = p.parent().map(PathBuf::from);
                            self.install_portrait_frames(name, frames, comp);
                        }
                        Some(Err(e)) => {
                            self.status = Some(format!("Animated portrait load failed: {e}"));
                        }
                        None => self.status = None,
                    }
                    #[cfg(target_arch = "wasm32")]
                    let _ = res_opt;
                }
                AnimAsyncMsg::WebPickedAnimPortrait(file_opt) => {
                    self.busy = false;
                    if let Some((name, bytes)) = file_opt {
                        match decode_animated_image_frames(&bytes) {
                            Ok(frames) => self.install_portrait_frames(name, frames, comp),
                            Err(e) => {
                                self.status = Some(format!("Animated portrait load failed: {e}"));
                            }
                        }
                    }
                }
                AnimAsyncMsg::PickedAnimOverlay(res_opt) => {
                    self.busy = false;
                    #[cfg(not(target_arch = "wasm32"))]
                    match res_opt {
                        Some(Ok((name, ovs, p))) => {
                            self.last_dir = p.parent().map(PathBuf::from);
                            self.install_overlay_frames(name, ovs);
                        }
                        Some(Err(e)) => {
                            self.status = Some(format!("Animated frame load failed: {e}"));
                        }
                        None => self.status = None,
                    }
                    #[cfg(target_arch = "wasm32")]
                    let _ = res_opt;
                }
                AnimAsyncMsg::WebPickedAnimOverlay(file_opt) => {
                    self.busy = false;
                    if let Some((name, bytes)) = file_opt {
                        match decode_animated_image_frames(&bytes) {
                            Ok(frames) => {
                                let ovs = overlays_from_animated_frames(&frames, &name);
                                self.install_overlay_frames(name, ovs);
                            }
                            Err(e) => {
                                self.status = Some(format!("Animated frame load failed: {e}"));
                            }
                        }
                    }
                }
                AnimAsyncMsg::PickedSpriteSheet(res_opt) => {
                    self.busy = false;
                    #[cfg(not(target_arch = "wasm32"))]
                    match res_opt {
                        Some(Ok((name, img, p))) => {
                            self.last_dir = p.parent().map(PathBuf::from);
                            let (w, h) = img.dimensions();
                            self.sheet_image = Some((name.clone(), img));
                            self.status = Some(format!(
                                "Loaded sprite sheet '{name}' ({w}x{h}). Set grid and click Slice & Apply."
                            ));
                        }
                        Some(Err(e)) => {
                            self.status = Some(format!("Sprite sheet load failed: {e}"));
                        }
                        None => self.status = None,
                    }
                    #[cfg(target_arch = "wasm32")]
                    let _ = res_opt;
                }
                AnimAsyncMsg::WebPickedSpriteSheet(file_opt) => {
                    self.busy = false;
                    if let Some((name, bytes)) = file_opt {
                        match decode_rgba_from_bytes(&bytes) {
                            Ok(img) => {
                                let (w, h) = img.dimensions();
                                self.sheet_image = Some((name.clone(), img));
                                self.status = Some(format!(
                                    "Loaded sprite sheet '{name}' ({w}x{h}). Set grid and click Slice & Apply."
                                ));
                            }
                            Err(e) => {
                                self.status = Some(format!("Sprite sheet load failed: {e}"));
                            }
                        }
                    }
                }
                AnimAsyncMsg::WebTriggerExport { filename, format } => {
                    #[cfg(target_arch = "wasm32")]
                    {
                        let eff_comp = self.effective_export_comp(comp);
                        let total = self.total_timeline_frames();
                        if let Err(err) = check_anim_memory_budget(
                            eff_comp.overlay_width,
                            eff_comp.overlay_height,
                            total,
                            eff_comp.clip_portrait,
                        ) {
                            self.status = Some(err);
                            continue;
                        }
                        self.export_cancel = Arc::new(AtomicBool::new(false));
                        self.busy = true;
                        self.export_progress = Some((0, total as u32));
                        self.web_export_job = Some(WebAnimExportJob {
                            filename,
                            format,
                            comp: eff_comp,
                            overlay: overlay.cloned(),
                            overlay_anim_frames: self.overlay_anim_frames.clone(),
                            background: background.cloned(),
                            portrait: portrait.cloned(),
                            portrait_anim_frames: self.portrait_anim_frames.clone(),
                            masks: masks.cloned(),
                            spec: self.spec.clone(),
                            apply_effect_over_media: self.apply_effect_over_media,
                            quality: self.quality,
                            total_frames: total,
                            frames_out: Vec::with_capacity(total),
                            webm_cfg: None,
                            webm_encoded: Vec::new(),
                        });
                        self.status = Some("Rendering animated token...".to_string());
                        ctx.request_repaint();
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    let _ = (filename, format);
                }
                AnimAsyncMsg::PickedSave { path, format } => {
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(mut out_path) = path {
                        let ext = out_path
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        let detected_fmt = AnimatedOutputFormat::from_extension(&ext);
                        let fmt = detected_fmt.unwrap_or(format);
                        if detected_fmt.is_none() {
                            let mut os = out_path.into_os_string();
                            os.push(".");
                            os.push(fmt.extension());
                            out_path = PathBuf::from(os);
                        }
                        self.last_dir = out_path.parent().map(PathBuf::from);
                        let comp_c = self.effective_export_comp(comp);
                        let total = self.total_timeline_frames();
                        if let Err(err) = check_anim_memory_budget(
                            comp_c.overlay_width,
                            comp_c.overlay_height,
                            total,
                            comp_c.clip_portrait,
                        ) {
                            self.busy = false;
                            self.status = Some(err);
                            continue;
                        }
                        let ov_c = overlay.cloned();
                        let ov_anim_c = self.overlay_anim_frames.clone();
                        let bg_c = background.cloned();
                        let port_c = portrait.cloned();
                        let port_anim_c = self.portrait_anim_frames.clone();
                        let masks_c = masks.cloned();
                        let spec_c = self.spec.clone();
                        let apply_fx_media = self.apply_effect_over_media;
                        let quality = self.quality;
                        let cancel = Arc::new(AtomicBool::new(false));
                        self.export_cancel = Arc::clone(&cancel);
                        self.export_progress = Some((0, total as u32));
                        let tx = self.tx.clone();
                        let ctx_clone = ctx.clone();
                        self.status = Some("Rendering animated token...".to_string());
                        std::thread::spawn(move || {
                            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                let frames = render_animated_sources_with_progress(
                                    &comp_c,
                                    ov_c.as_ref(),
                                    ov_anim_c.as_deref().map(|v| v.as_slice()),
                                    bg_c.as_ref(),
                                    port_c.as_ref(),
                                    port_anim_c.as_deref().map(|v| v.as_slice()),
                                    masks_c.as_ref(),
                                    &spec_c,
                                    apply_fx_media,
                                    Some(&cancel),
                                    |cur, tot| {
                                        let _ = tx.send(AnimAsyncMsg::ExportProgress(cur, tot));
                                        ctx_clone.request_repaint();
                                    },
                                )?;
                                let count = frames.len();
                                write_animated_token_file_with_quality(&frames, fmt, quality, &out_path)
                                    .map(|()| (count, out_path))
                            }))
                            .unwrap_or_else(|_| {
                                Err("Unexpected error during animation export".to_string())
                            });
                            let _ = tx.send(AnimAsyncMsg::ExportDone(res));
                            ctx_clone.request_repaint();
                        });
                    } else {
                        self.busy = false;
                        self.export_progress = None;
                        self.status = None;
                    }
                    #[cfg(target_arch = "wasm32")]
                    {
                        let _ = (path, format);
                        self.busy = false;
                    }
                }
                AnimAsyncMsg::ExportProgress(cur, tot) => {
                    self.export_progress = Some((cur, tot));
                }
                AnimAsyncMsg::ExportDone(res) => {
                    self.busy = false;
                    self.export_progress = None;
                    match res {
                        Ok((count, path)) => {
                            let kb = std::fs::metadata(&path)
                                .map(|m| m.len() as f32 / 1024.0)
                                .unwrap_or(0.0);
                            self.status = Some(format!(
                                "Exported {count}-frame animation ({kb:.1} KB) -> {}",
                                path.file_name().and_then(|s| s.to_str()).unwrap_or("token")
                            ));
                        }
                        Err(e) => {
                            self.status = Some(format!("Animation export failed: {e}"));
                        }
                    }
                }
            }
        }

        // Incremental WebAssembly export:
        // Phase 1 renders 2 frames per repaint; Phase 2 (for WebM) encodes 2 VP8+Alpha frames
        // per repaint and muxes at the end so the browser tab never freezes and Cancel stays live.
        #[cfg(target_arch = "wasm32")]
        if let Some(mut job) = self.web_export_job.take() {
            if self.export_cancel.load(Ordering::Relaxed) {
                self.busy = false;
                self.export_progress = None;
                self.status = Some("Animation export cancelled".to_string());
            } else if job.frames_out.len() < job.total_frames {
                let batch = 2usize;
                let has_anim_p = job.portrait_anim_frames.as_ref().is_some_and(|v| !v.is_empty());
                let has_anim_o = job.overlay_anim_frames.as_ref().is_some_and(|v| !v.is_empty());
                let has_media = has_anim_p || has_anim_o;
                for _ in 0..batch {
                    let idx = job.frames_out.len();
                    if idx >= job.total_frames {
                        break;
                    }
                    let phase = idx as f32 / job.total_frames.max(1) as f32;
                    let port_ref = if has_anim_p {
                        let pf = job.portrait_anim_frames.as_ref().unwrap();
                        let pi = ((phase * pf.len() as f32).floor() as usize).min(pf.len() - 1);
                        Some(&pf[pi].0)
                    } else {
                        job.portrait.as_ref()
                    };
                    let ov_ref = if has_anim_o {
                        let of = job.overlay_anim_frames.as_ref().unwrap();
                        let oi = ((phase * of.len() as f32).floor() as usize).min(of.len() - 1);
                        Some(&of[oi].0)
                    } else {
                        job.overlay.as_ref()
                    };
                    let delay_ms = if has_anim_p && has_anim_o {
                        let pf = job.portrait_anim_frames.as_ref().unwrap();
                        let of = job.overlay_anim_frames.as_ref().unwrap();
                        if pf.len() >= of.len() {
                            pf[idx % pf.len()].1.max(16)
                        } else {
                            of[idx % of.len()].1.max(16)
                        }
                    } else if has_anim_p {
                        let pf = job.portrait_anim_frames.as_ref().unwrap();
                        pf[idx % pf.len()].1.max(16)
                    } else if has_anim_o {
                        let of = job.overlay_anim_frames.as_ref().unwrap();
                        of[idx % of.len()].1.max(16)
                    } else {
                        job.spec.frame_delay_ms().max(16)
                    };
                    let eff_masks = if has_anim_p { None } else { job.masks.as_ref() };

                    let frame_img = if !has_media || job.apply_effect_over_media {
                        let mut fx_comp = job.comp.clone();
                        fx_comp.auto_crop_export = false;
                        render_animation_frame(
                            &fx_comp,
                            ov_ref,
                            job.background.as_ref(),
                            port_ref,
                            eff_masks,
                            &job.spec,
                            phase,
                        )
                    } else {
                        let mut fc = job.comp.clone();
                        fc.auto_crop_export = false;
                        let out_size = anim_out_size(&fc);
                        compose_token_for_export_with_masks(
                            &fc,
                            ov_ref,
                            job.background.as_ref(),
                            port_ref,
                            eff_masks,
                            out_size,
                        )
                    };
                    job.frames_out.push((frame_img, delay_ms));
                }

                if job.frames_out.len() >= job.total_frames {
                    if job.format == AnimatedOutputFormat::WebmVp8 {
                        match prepare_webm_encoder_config(&job.frames_out, job.quality) {
                            Ok(cfg) => {
                                job.webm_cfg = Some(cfg);
                                job.webm_encoded = Vec::with_capacity(job.frames_out.len());
                                self.status = Some("Encoding WebM (VP8 + Alpha)...".to_string());
                                self.export_progress = Some((0, job.frames_out.len() as u32));
                                self.web_export_job = Some(job);
                                ctx.request_repaint();
                            }
                            Err(e) => {
                                self.status = Some(format!("Animation encode failed: {e}"));
                                self.busy = false;
                                self.export_progress = None;
                            }
                        }
                    } else {
                        let count = job.frames_out.len();
                        match encode_animated_token_bytes_with_quality(
                            &job.frames_out,
                            job.format,
                            job.quality,
                        ) {
                            Ok(bytes) => {
                                let mime = job.format.mime_type();
                                let kb = bytes.len() as f32 / 1024.0;
                                match tokentool_platform::download_bytes(&job.filename, mime, &bytes)
                                {
                                    Ok(()) => {
                                        self.status = Some(format!(
                                            "Downloaded {count}-frame animation ({kb:.1} KB) -> {}",
                                            job.filename
                                        ));
                                    }
                                    Err(e) => self.status = Some(format!("Download failed: {e}")),
                                }
                            }
                            Err(e) => self.status = Some(format!("Animation encode failed: {e}")),
                        }
                        self.busy = false;
                        self.export_progress = None;
                    }
                } else {
                    self.export_progress =
                        Some((job.frames_out.len() as u32, job.total_frames as u32));
                    self.web_export_job = Some(job);
                    ctx.request_repaint();
                }
            } else if let Some(cfg) = job.webm_cfg {
                // Phase 2 (WebM): encode up to 2 VP8 (+Alpha) frames per repaint
                let batch = 2usize;
                let total = job.frames_out.len();
                let mut enc_err: Option<String> = None;
                for _ in 0..batch {
                    let idx = job.webm_encoded.len();
                    if idx >= total {
                        break;
                    }
                    let (ref img, delay_ms) = job.frames_out[idx];
                    match encode_webm_frame(img, delay_ms, &cfg) {
                        Ok(frame) => job.webm_encoded.push(frame),
                        Err(e) => {
                            enc_err = Some(e);
                            break;
                        }
                    }
                }

                if let Some(e) = enc_err {
                    self.status = Some(format!("Animation encode failed: {e}"));
                    self.busy = false;
                    self.export_progress = None;
                } else if job.webm_encoded.len() >= total {
                    match mux_webm_frames(&cfg, &job.webm_encoded) {
                        Ok(bytes) => {
                            let kb = bytes.len() as f32 / 1024.0;
                            match tokentool_platform::download_bytes(
                                &job.filename,
                                job.format.mime_type(),
                                &bytes,
                            ) {
                                Ok(()) => {
                                    self.status = Some(format!(
                                        "Downloaded {total}-frame animation ({kb:.1} KB) -> {}",
                                        job.filename
                                    ));
                                }
                                Err(e) => self.status = Some(format!("Download failed: {e}")),
                            }
                        }
                        Err(e) => self.status = Some(format!("Animation encode failed: {e}")),
                    }
                    self.busy = false;
                    self.export_progress = None;
                } else {
                    self.export_progress = Some((job.webm_encoded.len() as u32, total as u32));
                    self.web_export_job = Some(job);
                    ctx.request_repaint();
                }
            } else {
                self.busy = false;
                self.export_progress = None;
            }
        }

        let input_hash = Self::compute_input_hash(
            comp,
            overlay,
            self.overlay_anim_frames.as_ref(),
            background,
            portrait,
            self.portrait_anim_frames.as_ref(),
            &self.portrait_anim_transform,
            masks,
            &self.spec,
            self.apply_effect_over_media,
        );
        if input_hash != self.last_input_hash {
            self.last_input_hash = input_hash;
            self.invalidate_preview_cache();
        }

        let now = Instant::now();
        let dt_ms = (now.saturating_duration_since(self.last_tick).as_secs_f32() * 1000.0).min(250.0);
        self.last_tick = now;

        let total_frames = self.total_timeline_frames();
        self.cur_frame_idx = self.cur_frame_idx.min(total_frames - 1);

        if self.playing && total_frames > 1 {
            self.accum_ms += dt_ms;
            let mut steps = 0usize;
            while steps < total_frames {
                let frame_delay = self.frame_delay_at(self.cur_frame_idx) as f32;
                if self.accum_ms >= frame_delay {
                    self.accum_ms -= frame_delay;
                    self.cur_frame_idx = (self.cur_frame_idx + 1) % total_frames;
                    steps += 1;
                } else {
                    break;
                }
            }
            if steps >= total_frames {
                self.accum_ms = 0.0;
            }
        } else {
            self.accum_ms = 0.0;
        }
        let cur_idx = self.cur_frame_idx;

        if self.preview_cache_hash != input_hash || self.preview_cache.len() != total_frames {
            self.preview_cache = vec![None; total_frames];
            self.preview_cache_hash = input_hash;
        }

        if self.preview_cache[cur_idx].is_none() {
            let mut preview_comp = scale_composition(comp, 180);
            if self.portrait_anim_frames.is_some() {
                let scale_ratio =
                    180.0 / comp.overlay_width.max(comp.overlay_height).max(1) as f64;
                preview_comp.portrait_transform = self.portrait_anim_transform;
                preview_comp.portrait_transform.scale *= scale_ratio;
                preview_comp.portrait_transform.translate_x *= scale_ratio;
                preview_comp.portrait_transform.translate_y *= scale_ratio;
            }
            preview_comp.auto_crop_export = false;

            let phase = cur_idx as f32 / total_frames.max(1) as f32;
            let has_anim_p = self.portrait_anim_frames.as_ref().is_some_and(|v| !v.is_empty());
            let has_anim_o = self.overlay_anim_frames.as_ref().is_some_and(|v| !v.is_empty());
            let has_media = has_anim_p || has_anim_o;
            let port_ref = if has_anim_p {
                let pf = self.portrait_anim_frames.as_ref().unwrap();
                let pi = ((phase * pf.len() as f32).floor() as usize).min(pf.len() - 1);
                Some(&pf[pi].0)
            } else {
                portrait
            };
            let ov_ref = if has_anim_o {
                let of = self.overlay_anim_frames.as_ref().unwrap();
                let oi = ((phase * of.len() as f32).floor() as usize).min(of.len() - 1);
                Some(&of[oi].0)
            } else {
                overlay
            };
            let eff_masks = if has_anim_p { None } else { masks };

            let frame_img = if !has_media || self.apply_effect_over_media {
                render_animation_frame(
                    &preview_comp,
                    ov_ref,
                    background,
                    port_ref,
                    eff_masks,
                    &self.spec,
                    phase,
                )
            } else {
                let out_size = anim_out_size(&preview_comp);
                compose_token_for_export_with_masks(
                    &preview_comp,
                    ov_ref,
                    background,
                    port_ref,
                    eff_masks,
                    out_size,
                )
            };
            self.preview_cache[cur_idx] = Some(rgba_to_texture(
                &ctx,
                &format!("anim_studio_preview_{cur_idx}"),
                &frame_img,
            ));
            if self.est_sample_frame.is_none() {
                self.est_sample_frame = Some(frame_img);
            }
        }

        // Update fast file-size estimate whenever input, layers, format, quality, or export size changes.
        // Defer synchronous WebM VP8 trial encoding while dragging sliders so scrubbing stays fluid.
        let pointer_down = ui.input(|i| i.pointer.any_down());
        if let Some(ref sample) = self.est_sample_frame {
            let eff_comp = self.effective_export_comp(comp);
            let cur_est_key = (
                input_hash,
                total_frames,
                self.export_max_side,
                self.spec.resolved_motion() as u8,
                self.spec.resolved_vfx() as u8,
                self.output_format as u8,
                self.quality,
                self.spec.intensity.to_bits(),
                self.spec.reverse,
                self.apply_effect_over_media,
            );
            let defer_webm_drag =
                pointer_down && self.output_format == AnimatedOutputFormat::WebmVp8 && self.est_kb.is_some();
            if self.est_key != cur_est_key && !defer_webm_drag {
                self.est_key = cur_est_key;
                let area_scale = ((eff_comp.overlay_width as f64 * eff_comp.overlay_height as f64)
                    / (sample.width().max(1) as f64 * sample.height().max(1) as f64))
                .powf(0.85);
                let n = total_frames as f64;
                self.est_kb = match self.output_format {
                    AnimatedOutputFormat::WebmVp8 => {
                        encode_animated_webm_with_quality(&[(sample.clone(), 62)], self.quality)
                            .ok()
                            .map(|b| {
                                let frame_bytes = b.len().saturating_sub(180).max(64) as f64;
                                ((frame_bytes * area_scale * n * 0.98) / 1024.0) as f32
                            })
                    }
                    AnimatedOutputFormat::AnimatedWebp => {
                        encode_image_bytes_with_quality(sample, OutputImageFormat::Webp, self.quality)
                            .ok()
                            .map(|b| ((b.len() as f64 * area_scale * n * 0.78) / 1024.0) as f32)
                    }
                    AnimatedOutputFormat::AnimatedGif => {
                        encode_image_bytes_with_quality(sample, OutputImageFormat::Gif, 100)
                            .ok()
                            .map(|b| ((b.len() as f64 * area_scale * n * 0.78) / 1024.0) as f32)
                    }
                    AnimatedOutputFormat::AnimatedPng => {
                        encode_image_bytes_with_quality(sample, OutputImageFormat::Png, 100)
                            .ok()
                            .map(|b| ((b.len() as f64 * area_scale * n * 0.95) / 1024.0) as f32)
                    }
                };
            }
        }

        if self.playing && total_frames > 1 {
            let cur_delay = self.frame_delay_at(cur_idx) as f32;
            let wait_ms = ((cur_delay - self.accum_ms).ceil() as u64).clamp(16, 250);
            ctx.request_repaint_after(Duration::from_millis(wait_ms));
        }

        let total_rect = ui.available_rect_before_wrap();
        let right_w = 304.0_f32.min(total_rect.width() * 0.37);
        let stage_w = (total_rect.width() - right_w).max(320.0);
        let timeline_h = 56.0;

        let stage_rect = Rect::from_min_size(
            total_rect.min,
            Vec2::new(stage_w, (total_rect.height() - timeline_h).max(200.0)),
        );
        let timeline_rect = Rect::from_min_size(
            Pos2::new(total_rect.left(), stage_rect.bottom()),
            Vec2::new(stage_w, timeline_h),
        );
        let right_rect = Rect::from_min_size(
            Pos2::new(stage_rect.right(), total_rect.top()),
            Vec2::new(right_w, total_rect.height()),
        );

        ui.painter().rect_filled(right_rect, 0.0, theme::BG_PANEL);
        ui.painter().rect_filled(timeline_rect, 0.0, theme::BG_PANEL);
        ui.painter().line_segment(
            [right_rect.left_top(), right_rect.left_bottom()],
            Stroke::new(1.0_f32, theme::DIVIDER),
        );
        ui.painter().line_segment(
            [timeline_rect.left_top(), timeline_rect.right_top()],
            Stroke::new(1.0_f32, theme::DIVIDER),
        );

        // CENTER STAGE: Live Animated Preview
        let mut stage_ui = ui.new_child(egui::UiBuilder::new().max_rect(stage_rect));
        stage_ui.vertical_centered(|ui| {
            let side = (stage_rect.height() - 78.0)
                .min(stage_rect.width() - 80.0)
                .clamp(180.0, 320.0);
            let top_pad = ((stage_rect.height() - side - 52.0) * 0.5).max(16.0);
            ui.add_space(top_pad);

            let (rect, _) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
            let painter = ui.painter_at(rect);
            if let Some(chk) = checker_tex {
                let uv = Rect::from_min_max(
                    Pos2::ZERO,
                    Pos2::new(rect.width() / 16.0, rect.height() / 16.0),
                );
                painter.image(chk.id(), rect, uv, Color32::WHITE);
            } else {
                painter.rect_filled(rect, theme::RADIUS, theme::BG_CONTROL);
            }
            if let Some(Some(ref tex)) = self.preview_cache.get(cur_idx) {
                painter.image(
                    tex.id(),
                    rect.shrink(12.0),
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            painter.rect_stroke(
                rect,
                theme::RADIUS,
                Stroke::new(1.0_f32, theme::STROKE),
                StrokeKind::Inside,
            );

            ui.add_space(8.0);
            let eff_comp = self.effective_export_comp(comp);
            let dur_s: f32 = if self.has_animated_media() {
                (0..total_frames)
                    .map(|i| self.frame_delay_at(i) as f32)
                    .sum::<f32>()
                    / 1000.0
            } else {
                total_frames as f32 / self.spec.fps.max(1) as f32
            };
            let info_text = if self.has_animated_media() {
                if i18n.is_pt_br() {
                    format!(
                        "{}x{} px  •  {} quadros importados  (loop {:.2}s)",
                        eff_comp.overlay_width, eff_comp.overlay_height, total_frames, dur_s
                    )
                } else {
                    format!(
                        "{}x{} px  •  {} imported frames  ({:.2}s loop)",
                        eff_comp.overlay_width, eff_comp.overlay_height, total_frames, dur_s
                    )
                }
            } else if i18n.is_pt_br() {
                format!(
                    "{}x{} px  •  {} quadros @ {} FPS  (loop {:.2}s)",
                    eff_comp.overlay_width,
                    eff_comp.overlay_height,
                    total_frames,
                    self.spec.fps,
                    dur_s
                )
            } else {
                format!(
                    "{}x{} px  •  {} frames @ {} FPS  ({:.2}s loop)",
                    eff_comp.overlay_width,
                    eff_comp.overlay_height,
                    total_frames,
                    self.spec.fps,
                    dur_s
                )
            };
            ui.label(
                RichText::new(info_text)
                    .size(10.5)
                    .monospace()
                    .color(theme::TEXT_DIM),
            );
            if let Some((cur, tot)) = self.export_progress {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let frac = if tot > 0 {
                        cur as f32 / tot as f32
                    } else {
                        0.0
                    };
                    ui.add(
                        egui::ProgressBar::new(frac)
                            .desired_width(220.0)
                            .text(format!("{cur} / {tot}")),
                    );
                    if widgets::desktop_button(ui, i18n.t("Cancel"), false).clicked() {
                        self.export_cancel.store(true, Ordering::Relaxed);
                    }
                });
            }
            if let Some(ref msg) = self.status {
                ui.add_space(3.0);
                ui.label(RichText::new(msg).size(10.5).color(theme::status_color(msg)));
            }
        });

        // BOTTOM TIMELINE SCRUBBER
        let mut tl_ui = ui.new_child(
            egui::UiBuilder::new().max_rect(timeline_rect.shrink2(Vec2::new(14.0, 10.0))),
        );
        tl_ui.horizontal_centered(|ui| {
            let play_ico = if self.playing {
                AppIcon::Pause
            } else {
                AppIcon::Play
            };
            if widgets::icon_button(
                ui,
                icons,
                play_ico,
                28.0,
                14.0,
                self.playing,
                true,
                if self.playing {
                    i18n.t("Pause")
                } else {
                    i18n.t("Play")
                },
            )
            .clicked()
            {
                self.playing = !self.playing;
            }
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!("F {:02}/{:02}", cur_idx + 1, total_frames))
                    .size(11.0)
                    .monospace()
                    .color(theme::TEXT_STRONG),
            );
            ui.add_space(6.0);

            let mut frame_f = (cur_idx + 1) as f32;
            let slider_w = (ui.available_width() - 10.0).max(120.0);
            ui.allocate_ui(Vec2::new(slider_w, 22.0), |ui| {
                if widgets::scrub_bar_f32(
                    ui,
                    "anim_timeline_scrub",
                    i18n.t("Timeline"),
                    &mut frame_f,
                    1.0..=(total_frames as f32),
                    "",
                    0,
                ) {
                    self.playing = false;
                    self.cur_frame_idx = (frame_f.round() as usize)
                        .saturating_sub(1)
                        .min(total_frames - 1);
                    self.accum_ms = 0.0;
                }
            });
        });

        // RIGHT INSPECTOR: RPG Quick Presets + Motion/VFX Layers + Tuning + Animated Media + Export
        let mut right_ui = ui.new_child(egui::UiBuilder::new().max_rect(right_rect));
        widgets::panel_header(&mut right_ui, i18n.t("ANIMATION STUDIO"), |_| {});

        let mut changed = false;
        let has_media = self.has_animated_media();
        egui::ScrollArea::vertical()
            .id_salt("anim_right_scroll")
            .auto_shrink([false, false])
            .show(&mut right_ui, |ui| {
                // 1. Curated 1-Click RPG Presets (2x4 grid)
                widgets::collapsible_section(
                    ui,
                    "anim_presets",
                    i18n.t("RPG Quick Presets"),
                    true,
                    |ui| {
                        let gap = 5.0;
                        let btn_w = (ui.available_width() - gap) * 0.5;
                        let active_preset = self.spec.matching_preset();
                        for pair in TokenAnimationPreset::ALL.chunks(2) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                for &preset in pair {
                                    let active = active_preset == Some(preset)
                                        && (!has_media || self.apply_effect_over_media);
                                    let (rect, resp) = ui.allocate_exact_size(
                                        Vec2::new(btn_w, 25.0),
                                        Sense::click(),
                                    );
                                    let fill = if active {
                                        theme::ACCENT_SUBTLE
                                    } else if resp.hovered() {
                                        theme::BG_CONTROL_HOVER
                                    } else {
                                        theme::BG_CONTROL
                                    };
                                    let stroke = if active {
                                        Stroke::new(1.0_f32, theme::ACCENT)
                                    } else {
                                        Stroke::new(1.0_f32, theme::DIVIDER)
                                    };
                                    ui.painter().rect(
                                        rect,
                                        theme::RADIUS,
                                        fill,
                                        stroke,
                                        StrokeKind::Inside,
                                    );
                                    let ac = preset.accent_color();
                                    ui.painter().circle_filled(
                                        Pos2::new(rect.left() + 11.0, rect.center().y),
                                        3.8,
                                        Color32::from_rgb(ac[0], ac[1], ac[2]),
                                    );
                                    ui.painter().text(
                                        Pos2::new(rect.left() + 20.0, rect.center().y),
                                        Align2::LEFT_CENTER,
                                        i18n.t(preset.label()),
                                        FontId::proportional(10.5),
                                        if active {
                                            theme::ICON_ACTIVE
                                        } else {
                                            theme::TEXT
                                        },
                                    );
                                    if resp.clicked() {
                                        self.spec.apply_preset(preset);
                                        if has_media {
                                            self.apply_effect_over_media = true;
                                        }
                                        changed = true;
                                    }
                                }
                            });
                            ui.add_space(4.0);
                        }
                    },
                );

                // 2. Stackable Motion + VFX Layers
                widgets::collapsible_section(
                    ui,
                    "anim_layers",
                    i18n.t("Motion & VFX Layers"),
                    true,
                    |ui| {
                        let cur_motion = self.spec.resolved_motion();
                        let cur_vfx = self.spec.resolved_vfx();
                        let combo_w = (ui.available_width() - 68.0).max(140.0);

                        ui.horizontal(|ui| {
                            ui.allocate_ui(Vec2::new(62.0, 22.0), |ui| {
                                ui.label(
                                    RichText::new(i18n.t("Motion"))
                                        .size(10.5)
                                        .color(theme::TEXT_DIM),
                                );
                            });
                            egui::ComboBox::from_id_salt("anim_motion_combo")
                                .width(combo_w)
                                .selected_text(i18n.t(cur_motion.label()))
                                .show_ui(ui, |ui| {
                                    for &m in TokenMotionEffect::ALL {
                                        if ui
                                            .selectable_label(cur_motion == m, i18n.t(m.label()))
                                            .clicked()
                                        {
                                            self.spec.set_motion(m);
                                            if has_media {
                                                self.apply_effect_over_media = true;
                                            }
                                            changed = true;
                                        }
                                    }
                                });
                        });

                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.allocate_ui(Vec2::new(62.0, 22.0), |ui| {
                                ui.label(
                                    RichText::new(i18n.t("VFX Overlay"))
                                        .size(10.5)
                                        .color(theme::TEXT_DIM),
                                );
                            });
                            egui::ComboBox::from_id_salt("anim_vfx_combo")
                                .width(combo_w)
                                .selected_text(i18n.t(cur_vfx.label()))
                                .show_ui(ui, |ui| {
                                    for &v in TokenVfxEffect::ALL {
                                        if ui
                                            .selectable_label(cur_vfx == v, i18n.t(v.label()))
                                            .clicked()
                                        {
                                            self.spec.set_vfx(v);
                                            if has_media {
                                                self.apply_effect_over_media = true;
                                            }
                                            changed = true;
                                        }
                                    }
                                });
                        });

                        if cur_motion != TokenMotionEffect::None && cur_vfx != TokenVfxEffect::None {
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(format!(
                                    "{} + {}",
                                    i18n.t(cur_motion.short_label()),
                                    i18n.t(cur_vfx.short_label())
                                ))
                                .size(9.5)
                                .monospace()
                                .color(theme::ACCENT),
                            );
                        }
                    },
                );

                // 3. Playback & Tuning + Elemental Accent Color Swatches
                widgets::collapsible_section(
                    ui,
                    "anim_timing",
                    i18n.t("Playback & Tuning"),
                    true,
                    |ui| {
                        if has_media {
                            changed |= ui
                                .checkbox(
                                    &mut self.apply_effect_over_media,
                                    i18n.t("Apply Motion & VFX over imported media"),
                                )
                                .changed();
                            ui.add_space(4.0);
                            if !self.apply_effect_over_media {
                                ui.label(
                                    RichText::new(i18n.t(
                                        "Using imported animation timings. Enable the option above to layer Motion & VFX on top.",
                                    ))
                                    .size(9.5)
                                    .color(theme::TEXT_MUTED),
                                );
                                ui.add_space(4.0);
                            }
                        }
                        ui.add_enabled_ui(!has_media || self.apply_effect_over_media, |ui| {
                            ui.add_enabled_ui(!has_media, |ui| {
                                changed |= widgets::scrub_bar_u32(
                                    ui,
                                    "anim_frames",
                                    i18n.t("Frame Count"),
                                    &mut self.spec.frame_count,
                                    8..=48,
                                    "",
                                );
                                ui.add_space(4.0);
                                changed |= widgets::scrub_bar_u32(
                                    ui,
                                    "anim_fps",
                                    i18n.t("Frame Rate"),
                                    &mut self.spec.fps,
                                    6..=30,
                                    " fps",
                                );
                                ui.add_space(4.0);
                            });
                            let mut inten = self.spec.intensity * 100.0;
                            if widgets::scrub_bar_f32(
                                ui,
                                "anim_int",
                                i18n.t("Intensity"),
                                &mut inten,
                                20.0..=180.0,
                                "%",
                                0,
                            ) {
                                self.spec.intensity = (inten / 100.0).clamp(0.2, 1.8);
                                changed = true;
                            }
                            ui.add_space(5.0);
                            changed |= ui
                                .checkbox(&mut self.spec.reverse, i18n.t("Reverse Direction"))
                                .changed();

                            if self.spec.uses_accent_color() {
                                ui.add_space(5.0);
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(i18n.t("Accent Color"))
                                            .size(10.5)
                                            .color(theme::TEXT_DIM),
                                    );
                                    let mut c = Color32::from_rgba_unmultiplied(
                                        self.spec.accent_color[0],
                                        self.spec.accent_color[1],
                                        self.spec.accent_color[2],
                                        self.spec.accent_color[3],
                                    );
                                    if egui::color_picker::color_edit_button_srgba(
                                        ui,
                                        &mut c,
                                        egui::color_picker::Alpha::OnlyBlend,
                                    )
                                    .changed()
                                    {
                                        self.spec.accent_color = [c.r(), c.g(), c.b(), c.a()];
                                        changed = true;
                                    }
                                    ui.add_space(4.0);
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    for &(sname, rgba) in ELEMENTAL_FX_SWATCHES {
                                        let (srect, sresp) = ui.allocate_exact_size(
                                            Vec2::splat(16.0),
                                            Sense::click(),
                                        );
                                        let selected = self.spec.accent_color[0..3] == rgba[0..3];
                                        ui.painter().rect(
                                            srect,
                                            3.0,
                                            Color32::from_rgb(rgba[0], rgba[1], rgba[2]),
                                            Stroke::new(
                                                if selected { 1.8_f32 } else { 1.0_f32 },
                                                if selected {
                                                    Color32::WHITE
                                                } else {
                                                    theme::STROKE
                                                },
                                            ),
                                            StrokeKind::Inside,
                                        );
                                        if sresp.on_hover_text(i18n.t(sname)).clicked() {
                                            self.spec.accent_color = rgba;
                                            changed = true;
                                        }
                                    }
                                });
                            }
                        });
                    },
                );

                // 4. Animated Media (Portrait + Overlay) & Sprite Sheet Slicer
                widgets::collapsible_section(
                    ui,
                    "anim_media_src",
                    i18n.t("Animated Media & Sprite Sheets"),
                    has_media || self.sheet_image.is_some(),
                    |ui| {
                        // 4a. Animated Portrait (GIF / WebP / APNG)
                        ui.label(
                            RichText::new(i18n.t("Animated Portrait (GIF / WebP / APNG)"))
                                .size(10.0)
                                .strong()
                                .color(theme::TEXT_DIM),
                        );
                        if let Some(ref pname) = self.portrait_anim_source_name {
                            let n = self.portrait_anim_frames.as_ref().map_or(0, |v| v.len());
                            ui.label(
                                RichText::new(format!("{pname} ({n})"))
                                    .size(10.5)
                                    .color(theme::TEXT_STRONG),
                            );
                            if let Some(ref pf) = self.portrait_anim_frames {
                                if let Some((first, _)) = pf.first() {
                                    ui.horizontal(|ui| {
                                        if widgets::desktop_button(ui, i18n.t("Fill"), false)
                                            .clicked()
                                        {
                                            self.portrait_anim_transform =
                                                LayerTransform::fit_to_frame(
                                                    first.width(),
                                                    first.height(),
                                                    comp.overlay_width,
                                                    comp.overlay_height,
                                                    true,
                                                );
                                            changed = true;
                                        }
                                        if widgets::desktop_button(ui, i18n.t("Fit"), false)
                                            .clicked()
                                        {
                                            self.portrait_anim_transform =
                                                LayerTransform::fit_to_frame(
                                                    first.width(),
                                                    first.height(),
                                                    comp.overlay_width,
                                                    comp.overlay_height,
                                                    false,
                                                );
                                            changed = true;
                                        }
                                    });
                                }
                            }
                        }
                        ui.horizontal(|ui| {
                            if widgets::icon_text_button(
                                ui,
                                icons,
                                AppIcon::Open,
                                i18n.t("Load Portrait..."),
                                false,
                                false,
                                !self.busy,
                            )
                            .clicked()
                            {
                                self.pick_portrait_anim_async(&ctx);
                            }
                            if self.portrait_anim_frames.is_some()
                                && widgets::desktop_button(ui, i18n.t("Use Static"), false)
                                    .clicked()
                            {
                                self.clear_portrait_anim();
                                changed = true;
                            }
                        });

                        ui.add_space(7.0);
                        ui.separator();
                        ui.add_space(5.0);

                        // 4b. Animated Frame / Overlay (GIF / WebP / APNG)
                        ui.label(
                            RichText::new(i18n.t("Animated Frame / Overlay"))
                                .size(10.0)
                                .strong()
                                .color(theme::TEXT_DIM),
                        );
                        if let Some(ref oname) = self.overlay_anim_source_name {
                            let n = self.overlay_anim_frames.as_ref().map_or(0, |v| v.len());
                            ui.label(
                                RichText::new(format!("{oname} ({n})"))
                                    .size(10.5)
                                    .color(theme::TEXT_STRONG),
                            );
                        }
                        ui.horizontal(|ui| {
                            if widgets::icon_text_button(
                                ui,
                                icons,
                                AppIcon::Layers,
                                i18n.t("Load Animated Frame..."),
                                false,
                                false,
                                !self.busy,
                            )
                            .clicked()
                            {
                                self.pick_overlay_anim_async(&ctx);
                            }
                            if self.overlay_anim_frames.is_some()
                                && widgets::desktop_button(ui, i18n.t("Use Static Frame"), false)
                                    .clicked()
                            {
                                self.clear_overlay_anim();
                                changed = true;
                            }
                        });

                        ui.add_space(7.0);
                        ui.separator();
                        ui.add_space(5.0);

                        // 4c. Sprite Sheet Slicer
                        ui.label(
                            RichText::new(i18n.t("Sprite Sheet Slicer"))
                                .size(10.0)
                                .strong()
                                .color(theme::TEXT_DIM),
                        );
                        if widgets::icon_text_button(
                            ui,
                            icons,
                            AppIcon::Image,
                            i18n.t("Load Sprite Sheet..."),
                            false,
                            false,
                            !self.busy,
                        )
                        .clicked()
                        {
                            self.pick_sprite_sheet_async(&ctx);
                        }

                        if let Some((sname, sw, sh)) = self
                            .sheet_image
                            .as_ref()
                            .map(|(n, img)| (n.clone(), img.width(), img.height()))
                        {
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(format!("{sname}  ({sw}×{sh})"))
                                    .size(10.0)
                                    .color(theme::TEXT_STRONG),
                            );
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(i18n.t("Target"))
                                        .size(10.0)
                                        .color(theme::TEXT_DIM),
                                );
                                if widgets::desktop_button(
                                    ui,
                                    i18n.t("Portrait"),
                                    !self.sheet_target_overlay,
                                )
                                .clicked()
                                {
                                    self.sheet_target_overlay = false;
                                }
                                if widgets::desktop_button(
                                    ui,
                                    i18n.t("Overlay"),
                                    self.sheet_target_overlay,
                                )
                                .clicked()
                                {
                                    self.sheet_target_overlay = true;
                                }
                            });
                            let prev_total = self.sheet_cols * self.sheet_rows;
                            let mut grid_changed = false;
                            ui.add_space(3.0);
                            grid_changed |= widgets::scrub_bar_u32(
                                ui,
                                "sheet_cols",
                                i18n.t("Cols"),
                                &mut self.sheet_cols,
                                1..=16,
                                "",
                            );
                            ui.add_space(3.0);
                            grid_changed |= widgets::scrub_bar_u32(
                                ui,
                                "sheet_rows",
                                i18n.t("Rows"),
                                &mut self.sheet_rows,
                                1..=16,
                                "",
                            );
                            let total_cells = (self.sheet_cols * self.sheet_rows).max(1);
                            if grid_changed && self.sheet_max_frames == prev_total {
                                self.sheet_max_frames = total_cells;
                            }
                            self.sheet_max_frames = self.sheet_max_frames.clamp(1, total_cells);
                            ui.add_space(3.0);
                            widgets::scrub_bar_u32(
                                ui,
                                "sheet_frames",
                                i18n.t("Frame Count"),
                                &mut self.sheet_max_frames,
                                1..=total_cells,
                                "",
                            );
                            ui.add_space(3.0);
                            widgets::scrub_bar_u32(
                                ui,
                                "sheet_fps",
                                i18n.t("Frame Rate"),
                                &mut self.sheet_fps,
                                4..=30,
                                " fps",
                            );
                            let cw = sw / self.sheet_cols.max(1);
                            let ch = sh / self.sheet_rows.max(1);
                            ui.add_space(3.0);
                            ui.label(
                                RichText::new(format!(
                                    "{}×{} → {} ({}×{} px)",
                                    self.sheet_cols,
                                    self.sheet_rows,
                                    self.sheet_max_frames,
                                    cw,
                                    ch
                                ))
                                .size(9.5)
                                .monospace()
                                .color(theme::TEXT_MUTED),
                            );
                            ui.add_space(4.0);
                            if widgets::desktop_button(ui, i18n.t("Slice & Apply"), true).clicked() {
                                let slice_res = self.sheet_image.as_ref().map(|(_, simg)| {
                                    slice_sprite_sheet(
                                        simg,
                                        self.sheet_cols,
                                        self.sheet_rows,
                                        Some(self.sheet_max_frames),
                                        self.sheet_fps,
                                    )
                                });
                                if let Some(res) = slice_res {
                                    match res {
                                        Ok(frames) => {
                                            if self.sheet_target_overlay {
                                                let ovs =
                                                    overlays_from_animated_frames(&frames, &sname);
                                                self.install_overlay_frames(sname, ovs);
                                            } else {
                                                self.install_portrait_frames(sname, frames, comp);
                                            }
                                            changed = true;
                                        }
                                        Err(e) => {
                                            self.status = Some(format!("Sprite sheet error: {e}"));
                                        }
                                    }
                                }
                            }
                        }
                    },
                );

                // 5. Export Animated Token (WebM / WebP / GIF / APNG)
                widgets::collapsible_section(
                    ui,
                    "anim_export",
                    i18n.t("Export Animated Token"),
                    true,
                    |ui| {
                        let full_w = ui.available_width();

                        let is_vtt_opt = self.output_format == AnimatedOutputFormat::WebmVp8
                            && self.export_max_side == Some(280)
                            && self.spec.frame_count == 16
                            && self.spec.fps == 16;
                        if widgets::desktop_button(
                            ui,
                            i18n.t("Foundry / FGU (Optimized: 280px • 16fps)"),
                            is_vtt_opt,
                        )
                        .on_hover_text(i18n.t(
                            "Smooth VP8 + Alpha WebM tuned for Foundry VTT canvas, Fantasy Grounds Unity & Roll20",
                        ))
                        .clicked()
                        {
                            self.output_format = AnimatedOutputFormat::WebmVp8;
                            self.export_max_side = Some(280);
                            self.spec.frame_count = 16;
                            self.spec.fps = 16;
                            self.quality = 82;
                            changed = true;
                        }

                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(i18n.t("Format"))
                                    .size(10.5)
                                    .color(theme::TEXT_DIM),
                            );
                            ui.spacing_mut().item_spacing.x = 3.0;
                            for &fmt in AnimatedOutputFormat::ALL {
                                if widgets::desktop_button(
                                    ui,
                                    fmt.short_label(),
                                    self.output_format == fmt,
                                )
                                .on_hover_text(i18n.t(fmt.vtt_hint()))
                                .clicked()
                                {
                                    self.output_format = fmt;
                                }
                            }
                        });
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(i18n.t(self.output_format.vtt_hint()))
                                .size(9.5)
                                .color(theme::TEXT_MUTED),
                        );

                        ui.add_space(5.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(i18n.t("Size"))
                                    .size(10.5)
                                    .color(theme::TEXT_DIM),
                            );
                            ui.spacing_mut().item_spacing.x = 3.0;
                            let presets: &[(&str, Option<u32>)] = &[
                                ("Token", None),
                                ("256", Some(256)),
                                ("280", Some(280)),
                                ("400", Some(400)),
                            ];
                            for &(lbl, sz) in presets {
                                if widgets::desktop_button(ui, lbl, self.export_max_side == sz)
                                    .clicked()
                                {
                                    self.export_max_side = sz;
                                }
                            }
                        });

                        if self.output_format.supports_quality() {
                            ui.add_space(5.0);
                            let mut q_u32 = self.quality as u32;
                            if widgets::scrub_bar_u32(
                                ui,
                                "anim_quality",
                                i18n.t("Quality"),
                                &mut q_u32,
                                1..=100,
                                "%",
                            ) {
                                self.quality = q_u32.clamp(1, 100) as u8;
                            }
                            if self.output_format == AnimatedOutputFormat::AnimatedWebp
                                && self.quality >= 100
                            {
                                ui.label(
                                    RichText::new(i18n.t("100% = Lossless"))
                                        .size(9.5)
                                        .color(theme::TEXT_MUTED),
                                );
                            }
                        }

                        if let Some(est_kb) = self.est_kb {
                            let fmt_sz = |kb: f32| -> String {
                                if kb >= 1024.0 {
                                    format!("{:.1} MB", kb / 1024.0)
                                } else {
                                    format!("~{:.0} KB", kb.max(1.0))
                                }
                            };
                            ui.add_space(4.0);
                            let heavy = est_kb > 2048.0;
                            ui.label(
                                RichText::new(format!(
                                    "{}:  {} {}",
                                    i18n.t("Est. size"),
                                    self.output_format.short_label(),
                                    fmt_sz(est_kb),
                                ))
                                .size(10.0)
                                .monospace()
                                .color(if heavy {
                                    Color32::from_rgb(0xF5, 0xB8, 0x4C)
                                } else {
                                    theme::TEXT_DIM
                                }),
                            );
                            if heavy {
                                ui.label(
                                    RichText::new(i18n.t(
                                        "Large file for VTT — try Foundry / FGU (Optimized) above",
                                    ))
                                    .size(9.5)
                                    .color(Color32::from_rgb(0xF5, 0xB8, 0x4C)),
                                );
                            }
                        }

                        ui.add_space(6.0);
                        if ui
                            .add_enabled(
                                !self.busy,
                                egui::Button::new(
                                    RichText::new(i18n.t(self.output_format.export_button_label()))
                                        .size(11.5)
                                        .strong()
                                        .color(Color32::WHITE),
                                )
                                .min_size(Vec2::new(full_w, 28.0))
                                .fill(theme::ACCENT)
                                .stroke(Stroke::new(1.0_f32, theme::ACCENT_HOVER))
                                .corner_radius(theme::RADIUS),
                            )
                            .on_hover_text(i18n.t(self.output_format.vtt_hint()))
                            .clicked()
                        {
                            self.pick_save_async(&ctx, default_stem, self.output_format);
                        }
                    },
                );
            });

        if changed {
            self.invalidate_preview_cache();
        }
    }
}
