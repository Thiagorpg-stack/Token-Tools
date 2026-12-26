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
use tokentool_core::encode_animated_token_bytes_with_quality;
#[cfg(not(target_arch = "wasm32"))]
use tokentool_core::{
    composite_animated_portrait_frames_with_effect, render_animation_frames_with_progress,
    write_animated_token_file_with_quality,
};
use tokentool_core::{
    clean_file_name, compose_token_for_export_with_masks, decode_gif_frames,
    encode_image_bytes_with_quality, render_animation_frame, AnimatedOutputFormat, LayerTransform,
    LoadedOverlay, OutputImageFormat, PortraitMasks, TokenAnimationEffect, TokenAnimationSpec,
    TokenComposition,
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

type PickedGifLoad = Result<(String, Vec<(RgbaImage, u32)>, PathBuf), String>;

#[allow(dead_code)]
enum AnimAsyncMsg {
    PickedGif(Option<PickedGifLoad>),
    WebPickedGif(Option<(String, Vec<u8>)>),
    PickedSave {
        path: Option<PathBuf>,
        prefer_gif: bool,
    },
    WebTriggerExport {
        filename: String,
        prefer_gif: bool,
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
    background: Option<RgbaImage>,
    portrait: Option<RgbaImage>,
    masks: Option<PortraitMasks>,
    spec: TokenAnimationSpec,
    gif_frames: Option<Arc<Vec<(RgbaImage, u32)>>>,
    apply_effect_over_gif: bool,
    webp_quality: u8,
    total_frames: usize,
    frames_out: Vec<(RgbaImage, u32)>,
}

pub struct AnimStudioState {
    pub spec: TokenAnimationSpec,
    pub playing: bool,
    pub gif_frames: Option<Arc<Vec<(RgbaImage, u32)>>>,
    pub gif_transform: LayerTransform,
    pub gif_source_name: Option<String>,
    pub apply_effect_over_gif: bool,
    pub export_max_side: Option<u32>,
    pub webp_quality: u8,
    preview_cache: Vec<Option<TextureHandle>>,
    preview_cache_hash: u64,
    cur_frame_idx: usize,
    last_tick: Instant,
    accum_ms: f32,
    last_input_hash: u64,
    est_webp_kb: Option<f32>,
    est_gif_kb: Option<f32>,
    est_key: (u64, usize, Option<u32>, u8, u8, u32, bool, bool),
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
        Self {
            spec: TokenAnimationSpec::default(),
            playing: true,
            gif_frames: None,
            gif_transform: LayerTransform::default(),
            gif_source_name: None,
            apply_effect_over_gif: false,
            export_max_side: Some(280),
            webp_quality: 82,
            preview_cache: Vec::new(),
            preview_cache_hash: 0,
            cur_frame_idx: 0,
            last_tick: Instant::now(),
            accum_ms: 0.0,
            last_input_hash: 0,
            est_webp_kb: None,
            est_gif_kb: None,
            est_key: (0, 0, None, 0, 0, 0, false, false),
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

    #[allow(clippy::too_many_arguments)]
    fn compute_input_hash(
        comp: &TokenComposition,
        overlay: Option<&LoadedOverlay>,
        background: Option<&RgbaImage>,
        portrait: Option<&RgbaImage>,
        masks: Option<&PortraitMasks>,
        spec: &TokenAnimationSpec,
        gif_frames: Option<&Arc<Vec<(RgbaImage, u32)>>>,
        gif_tf: &LayerTransform,
        apply_effect_over_gif: bool,
    ) -> u64 {
        let mut h = DefaultHasher::new();
        if let Some(gf) = gif_frames {
            (Arc::as_ptr(gf) as usize).hash(&mut h);
            gf.len().hash(&mut h);
            gif_tf.scale.to_bits().hash(&mut h);
            gif_tf.translate_x.to_bits().hash(&mut h);
            gif_tf.translate_y.to_bits().hash(&mut h);
            gif_tf.rotation_deg.to_bits().hash(&mut h);
            gif_tf.flip_x.hash(&mut h);
            gif_tf.flip_y.hash(&mut h);
            apply_effect_over_gif.hash(&mut h);
        } else if let Some(p) = portrait {
            (p.as_raw().as_ptr() as usize).hash(&mut h);
            p.dimensions().hash(&mut h);
        }
        if let Some(b) = background {
            (b.as_raw().as_ptr() as usize).hash(&mut h);
            b.dimensions().hash(&mut h);
        }
        if let Some(ov) = overlay {
            (ov.overlay_rgba.as_raw().as_ptr() as usize).hash(&mut h);
            ov.name.hash(&mut h);
            ov.native_width.hash(&mut h);
            ov.native_height.hash(&mut h);
        }
        if gif_frames.is_none() {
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
        (spec.effect as u8).hash(&mut h);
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
        if self.gif_frames.is_some() {
            base.portrait_transform = self.gif_transform;
        }
        if let Some(target_side) = self.export_max_side {
            scale_composition(&base, target_side)
        } else {
            base
        }
    }

    fn invalidate_preview_cache(&mut self) {
        self.preview_cache.clear();
        self.preview_cache_hash = 0;
    }

    pub fn clear_gif(&mut self) {
        self.gif_frames = None;
        self.gif_source_name = None;
        self.cur_frame_idx = 0;
        self.accum_ms = 0.0;
        self.invalidate_preview_cache();
    }

    pub fn pick_gif_async(&mut self, ctx: &egui::Context) {
        if self.busy {
            return;
        }
        let tx = self.tx.clone();
        let ctx_clone = ctx.clone();
        #[cfg(target_arch = "wasm32")]
        {
            wasm_bindgen_futures::spawn_local(async move {
                let mut files = tokentool_platform::pick_open_files_bytes(
                    "Load Animated GIF Portrait",
                    "GIF Image",
                    &["gif"],
                    false,
                )
                .await;
                let _ = tx.send(AnimAsyncMsg::WebPickedGif(files.pop()));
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
                    let p = tokentool_platform::pick_open_gif(dir.as_deref())?;
                    let loaded = std::fs::read(&p)
                        .map_err(|e| e.to_string())
                        .and_then(|b| decode_gif_frames(&b))
                        .map(|frames| {
                            let name = p
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("animated.gif")
                                .to_string();
                            (name, frames, p)
                        });
                    Some(loaded)
                }))
                .unwrap_or_else(|_| Some(Err("Unexpected error loading GIF".to_string())));
                let _ = tx.send(AnimAsyncMsg::PickedGif(res));
                ctx_clone.request_repaint();
            });
        }
    }

    pub fn pick_save_async(&mut self, ctx: &egui::Context, default_stem: &str, prefer_gif: bool) {
        if self.busy {
            return;
        }
        let ext = if prefer_gif { "gif" } else { "webp" };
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
                prefer_gif,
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
                    tokentool_platform::pick_save_animated(dir.as_deref(), &def, prefer_gif)
                }))
                .ok()
                .flatten();
                let _ = tx.send(AnimAsyncMsg::PickedSave { path, prefer_gif });
                ctx_clone.request_repaint();
            });
        }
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
                AnimAsyncMsg::PickedGif(res_opt) => {
                    self.busy = false;
                    #[cfg(not(target_arch = "wasm32"))]
                    match res_opt {
                        Some(Ok((name, frames, p))) => {
                            self.last_dir = p.parent().map(PathBuf::from);
                            let count = frames.len();
                            if let Some((first, _)) = frames.first() {
                                self.gif_transform = LayerTransform::fit_to_frame(
                                    first.width(),
                                    first.height(),
                                    comp.overlay_width,
                                    comp.overlay_height,
                                    true,
                                );
                            }
                            self.gif_frames = Some(Arc::new(frames));
                            self.gif_source_name = Some(name.clone());
                            self.invalidate_preview_cache();
                            self.cur_frame_idx = 0;
                            self.accum_ms = 0.0;
                            self.status = Some(format!(
                                "Loaded animated GIF '{name}' ({count} frames)."
                            ));
                        }
                        Some(Err(e)) => {
                            self.status = Some(format!("GIF load failed: {e}"));
                        }
                        None => {
                            self.status = None;
                        }
                    }
                    #[cfg(target_arch = "wasm32")]
                    let _ = res_opt;
                }
                AnimAsyncMsg::WebPickedGif(file_opt) => {
                    self.busy = false;
                    if let Some((name, bytes)) = file_opt {
                        match decode_gif_frames(&bytes) {
                            Ok(frames) => {
                                let count = frames.len();
                                if let Some((first, _)) = frames.first() {
                                    self.gif_transform = LayerTransform::fit_to_frame(
                                        first.width(),
                                        first.height(),
                                        comp.overlay_width,
                                        comp.overlay_height,
                                        true,
                                    );
                                }
                                self.gif_frames = Some(Arc::new(frames));
                                self.gif_source_name = Some(name.clone());
                                self.invalidate_preview_cache();
                                self.cur_frame_idx = 0;
                                self.accum_ms = 0.0;
                                self.status = Some(format!(
                                    "Loaded animated GIF '{name}' ({count} frames)."
                                ));
                            }
                            Err(e) => {
                                self.status = Some(format!("GIF load failed: {e}"));
                            }
                        }
                    }
                }
                AnimAsyncMsg::WebTriggerExport {
                    filename,
                    prefer_gif,
                } => {
                    #[cfg(target_arch = "wasm32")]
                    {
                        let eff_comp = self.effective_export_comp(comp);
                        let total = self
                            .gif_frames
                            .as_ref()
                            .map(|g| g.len().max(1))
                            .unwrap_or_else(|| self.spec.frame_count.clamp(2, 60) as usize);
                        if let Err(err) = check_anim_memory_budget(
                            eff_comp.overlay_width,
                            eff_comp.overlay_height,
                            total,
                            eff_comp.clip_portrait,
                        ) {
                            self.status = Some(err);
                            continue;
                        }
                        let format = if prefer_gif {
                            AnimatedOutputFormat::AnimatedGif
                        } else {
                            AnimatedOutputFormat::AnimatedWebp
                        };
                        self.export_cancel = Arc::new(AtomicBool::new(false));
                        self.busy = true;
                        self.export_progress = Some((0, total as u32));
                        self.web_export_job = Some(WebAnimExportJob {
                            filename,
                            format,
                            comp: eff_comp,
                            overlay: overlay.cloned(),
                            background: background.cloned(),
                            portrait: portrait.cloned(),
                            masks: masks.cloned(),
                            spec: self.spec.clone(),
                            gif_frames: self.gif_frames.clone(),
                            apply_effect_over_gif: self.apply_effect_over_gif,
                            webp_quality: self.webp_quality,
                            total_frames: total,
                            frames_out: Vec::with_capacity(total),
                        });
                        ctx.request_repaint();
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    let _ = (filename, prefer_gif);
                }
                AnimAsyncMsg::PickedSave { path, prefer_gif } => {
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(mut out_path) = path {
                        let ext = out_path
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        let fmt = if ext == "gif" || (ext.is_empty() && prefer_gif) {
                            AnimatedOutputFormat::AnimatedGif
                        } else {
                            AnimatedOutputFormat::AnimatedWebp
                        };
                        if ext.is_empty() {
                            out_path.set_extension(match fmt {
                                AnimatedOutputFormat::AnimatedGif => "gif",
                                AnimatedOutputFormat::AnimatedWebp => "webp",
                            });
                        }
                        self.last_dir = out_path.parent().map(PathBuf::from);
                        let comp_c = self.effective_export_comp(comp);
                        let total = self
                            .gif_frames
                            .as_ref()
                            .map(|g| g.len().max(1))
                            .unwrap_or_else(|| self.spec.frame_count.clamp(2, 60) as usize);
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
                        let bg_c = background.cloned();
                        let port_c = portrait.cloned();
                        let masks_c = masks.cloned();
                        let spec_c = self.spec.clone();
                        let gif_c = self.gif_frames.clone();
                        let apply_fx_gif = self.apply_effect_over_gif;
                        let webp_q = self.webp_quality;
                        let cancel = Arc::new(AtomicBool::new(false));
                        self.export_cancel = Arc::clone(&cancel);
                        self.export_progress = Some((0, total as u32));
                        let tx = self.tx.clone();
                        let ctx_clone = ctx.clone();
                        self.status = Some("Rendering animated token...".to_string());
                        std::thread::spawn(move || {
                            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                let frames = if let Some(ref gframes) = gif_c {
                                    let _ = tx.send(AnimAsyncMsg::ExportProgress(0, total as u32));
                                    ctx_clone.request_repaint();
                                    let out = composite_animated_portrait_frames_with_effect(
                                        &comp_c,
                                        ov_c.as_ref(),
                                        bg_c.as_ref(),
                                        gframes,
                                        None,
                                        if apply_fx_gif { Some(&spec_c) } else { None },
                                    );
                                    if cancel.load(Ordering::Relaxed) {
                                        return Err("Animation export cancelled".to_string());
                                    }
                                    out
                                } else {
                                    render_animation_frames_with_progress(
                                        &comp_c,
                                        ov_c.as_ref(),
                                        bg_c.as_ref(),
                                        port_c.as_ref(),
                                        masks_c.as_ref(),
                                        &spec_c,
                                        Some(&cancel),
                                        |cur, tot| {
                                            let _ =
                                                tx.send(AnimAsyncMsg::ExportProgress(cur, tot));
                                            ctx_clone.request_repaint();
                                        },
                                    )?
                                };
                                let count = frames.len();
                                write_animated_token_file_with_quality(&frames, fmt, webp_q, &out_path)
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
                        let _ = (path, prefer_gif);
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

        // Incremental WebAssembly export (2-3 frames per repaint) with progress + Cancel
        #[cfg(target_arch = "wasm32")]
        if let Some(mut job) = self.web_export_job.take() {
            if self.export_cancel.load(Ordering::Relaxed) {
                self.busy = false;
                self.export_progress = None;
                self.status = Some("Animation export cancelled".to_string());
            } else {
                let batch = 2usize;
                let mut done = false;
                for _ in 0..batch {
                    let idx = job.frames_out.len();
                    if idx >= job.total_frames {
                        done = true;
                        break;
                    }
                    let phase = idx as f32 / job.total_frames.max(1) as f32;
                    let (frame_img, delay_ms) = if let Some(ref gframes) = job.gif_frames {
                        let (ref gimg, d) = gframes[idx % gframes.len()];
                        let img = if job.apply_effect_over_gif {
                            let mut fx_comp = job.comp.clone();
                            fx_comp.auto_crop_export = false;
                            render_animation_frame(
                                &fx_comp,
                                job.overlay.as_ref(),
                                job.background.as_ref(),
                                Some(gimg),
                                None,
                                &job.spec,
                                phase,
                            )
                        } else {
                            compose_token_for_export_with_masks(
                                &job.comp,
                                job.overlay.as_ref(),
                                job.background.as_ref(),
                                Some(gimg),
                                None,
                                (job.comp.overlay_width, job.comp.overlay_height),
                            )
                        };
                        (img, d.max(20))
                    } else {
                        let img = render_animation_frame(
                            &job.comp,
                            job.overlay.as_ref(),
                            job.background.as_ref(),
                            job.portrait.as_ref(),
                            job.masks.as_ref(),
                            &job.spec,
                            phase,
                        );
                        (img, job.spec.frame_delay_ms().max(20))
                    };
                    job.frames_out.push((frame_img, delay_ms));
                    if job.frames_out.len() >= job.total_frames {
                        done = true;
                        break;
                    }
                }
                if done {
                    let count = job.frames_out.len();
                    let prefer_gif = matches!(job.format, AnimatedOutputFormat::AnimatedGif);
                    match encode_animated_token_bytes_with_quality(
                        &job.frames_out,
                        job.format,
                        job.webp_quality,
                    ) {
                        Ok(bytes) => {
                            let mime = if prefer_gif { "image/gif" } else { "image/webp" };
                            let kb = bytes.len() as f32 / 1024.0;
                            match tokentool_platform::download_bytes(&job.filename, mime, &bytes) {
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
                } else {
                    self.export_progress =
                        Some((job.frames_out.len() as u32, job.total_frames as u32));
                    self.web_export_job = Some(job);
                    ctx.request_repaint();
                }
            }
        }

        let input_hash = Self::compute_input_hash(
            comp,
            overlay,
            background,
            portrait,
            masks,
            &self.spec,
            self.gif_frames.as_ref(),
            &self.gif_transform,
            self.apply_effect_over_gif,
        );
        if input_hash != self.last_input_hash {
            self.last_input_hash = input_hash;
            self.invalidate_preview_cache();
        }

        let now = Instant::now();
        let dt_ms = (now.saturating_duration_since(self.last_tick).as_secs_f32() * 1000.0).min(250.0);
        self.last_tick = now;

        let total_frames = if let Some(ref gf) = self.gif_frames {
            gf.len().max(1)
        } else {
            self.spec.frame_count.clamp(2, 60) as usize
        };
        self.cur_frame_idx = self.cur_frame_idx.min(total_frames - 1);

        if self.playing && total_frames > 1 {
            self.accum_ms += dt_ms;
            let mut steps = 0usize;
            while steps < total_frames {
                let frame_delay = if let Some(ref gf) = self.gif_frames {
                    gf[self.cur_frame_idx % gf.len()].1.max(20) as f32
                } else {
                    self.spec.frame_delay_ms().max(16) as f32
                };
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
            if self.gif_frames.is_some() {
                let scale_ratio = 180.0 / comp.overlay_width.max(comp.overlay_height).max(1) as f64;
                preview_comp.portrait_transform = self.gif_transform;
                preview_comp.portrait_transform.scale *= scale_ratio;
                preview_comp.portrait_transform.translate_x *= scale_ratio;
                preview_comp.portrait_transform.translate_y *= scale_ratio;
            }

            let frame_img = if let Some(ref gf) = self.gif_frames {
                let (ref gimg, _d) = gf[cur_idx % gf.len()];
                if self.apply_effect_over_gif {
                    let phase = cur_idx as f32 / total_frames.max(1) as f32;
                    preview_comp.auto_crop_export = false;
                    render_animation_frame(
                        &preview_comp,
                        overlay,
                        background,
                        Some(gimg),
                        None,
                        &self.spec,
                        phase,
                    )
                } else {
                    compose_token_for_export_with_masks(
                        &preview_comp,
                        overlay,
                        background,
                        Some(gimg),
                        None,
                        (preview_comp.overlay_width, preview_comp.overlay_height),
                    )
                }
            } else {
                let phase = cur_idx as f32 / total_frames as f32;
                render_animation_frame(
                    &preview_comp,
                    overlay,
                    background,
                    portrait,
                    masks,
                    &self.spec,
                    phase,
                )
            };
            self.preview_cache[cur_idx] = Some(rgba_to_texture(
                &ctx,
                &format!("anim_studio_preview_{cur_idx}"),
                &frame_img,
            ));

            // Update fast file-size estimate whenever input, effect, quality, or export size changes
            let eff_comp = self.effective_export_comp(comp);
            let cur_est_key = (
                input_hash,
                total_frames,
                self.export_max_side,
                self.spec.effect as u8,
                self.webp_quality,
                self.spec.intensity.to_bits(),
                self.spec.reverse,
                self.apply_effect_over_gif,
            );
            if self.est_key != cur_est_key {
                self.est_key = cur_est_key;
                let area_scale = ((eff_comp.overlay_width as f64 * eff_comp.overlay_height as f64)
                    / (frame_img.width().max(1) as f64 * frame_img.height().max(1) as f64))
                .powf(0.85);
                let frame_mult = (total_frames as f64) * 0.78;
                self.est_webp_kb =
                    encode_image_bytes_with_quality(&frame_img, OutputImageFormat::Webp, self.webp_quality)
                        .ok()
                        .map(|b| ((b.len() as f64 * area_scale * frame_mult) / 1024.0) as f32);
                self.est_gif_kb =
                    encode_image_bytes_with_quality(&frame_img, OutputImageFormat::Gif, 100)
                        .ok()
                        .map(|b| ((b.len() as f64 * area_scale * frame_mult) / 1024.0) as f32);
            }
        }

        if self.playing && total_frames > 1 {
            let cur_delay = if let Some(ref gf) = self.gif_frames {
                gf[cur_idx % gf.len()].1.max(20) as f32
            } else {
                self.spec.frame_delay_ms().max(16) as f32
            };
            let wait_ms = ((cur_delay - self.accum_ms).ceil() as u64).clamp(16, 250);
            ctx.request_repaint_after(Duration::from_millis(wait_ms));
        }

        let total_rect = ui.available_rect_before_wrap();
        let right_w = 296.0_f32.min(total_rect.width() * 0.36);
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
            let info_text = if let Some(ref gf) = self.gif_frames {
                let dur_s = gf.iter().map(|(_, d)| (*d).max(20) as f32).sum::<f32>() / 1000.0;
                if i18n.is_pt_br() {
                    format!(
                        "{}x{} px  •  {} quadros GIF  (loop {:.2}s)",
                        eff_comp.overlay_width, eff_comp.overlay_height, total_frames, dur_s
                    )
                } else {
                    format!(
                        "{}x{} px  •  {} GIF frames  ({:.2}s loop)",
                        eff_comp.overlay_width, eff_comp.overlay_height, total_frames, dur_s
                    )
                }
            } else {
                let dur_s = total_frames as f32 / self.spec.fps.max(1) as f32;
                if i18n.is_pt_br() {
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
                }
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

        // RIGHT INSPECTOR: 5 Spectrum-Icon Loop Effects + Timing + GIF Source
        let mut right_ui = ui.new_child(egui::UiBuilder::new().max_rect(right_rect));
        widgets::panel_header(&mut right_ui, i18n.t("ANIMATION STUDIO"), |_| {});

        let mut changed = false;
        egui::ScrollArea::vertical()
            .id_salt("anim_right_scroll")
            .auto_shrink([false, false])
            .show(&mut right_ui, |ui| {
                widgets::collapsible_section(
                    ui,
                    "anim_effects",
                    i18n.t("Procedural Loop Effects"),
                    true,
                    |ui| {
                        let eff_rows = [
                            (TokenAnimationEffect::SpinOverlay, AppIcon::RotateAnim),
                            (TokenAnimationEffect::PulseAura, AppIcon::Glow),
                            (TokenAnimationEffect::ShimmerSweep, AppIcon::Shimmer),
                            (TokenAnimationEffect::FloatHover, AppIcon::Float),
                            (TokenAnimationEffect::HueCycleOverlay, AppIcon::Hue),
                        ];
                        let full_w = ui.available_width();
                        for (eff, ico) in eff_rows {
                            let active = (self.gif_frames.is_none() || self.apply_effect_over_gif)
                                && self.spec.effect == eff;
                            let (rect, resp) =
                                ui.allocate_exact_size(Vec2::new(full_w, 28.0), Sense::click());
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
                            ui.painter()
                                .rect(rect, theme::RADIUS, fill, stroke, StrokeKind::Inside);
                            let tex_id = icons.texture_id(&ctx, ico);
                            ui.painter().image(
                                tex_id,
                                Rect::from_center_size(
                                    Pos2::new(rect.left() + 16.0, rect.center().y),
                                    Vec2::splat(15.0),
                                ),
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                if active {
                                    theme::ICON_ACTIVE
                                } else {
                                    theme::ICON_IDLE
                                },
                            );
                            ui.painter().text(
                                Pos2::new(rect.left() + 32.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                i18n.t(eff.label()),
                                FontId::proportional(11.5),
                                if active {
                                    theme::ICON_ACTIVE
                                } else {
                                    theme::TEXT
                                },
                            );
                            if resp.clicked() {
                                self.spec.effect = eff;
                                if !self.apply_effect_over_gif {
                                    self.gif_frames = None;
                                    self.gif_source_name = None;
                                }
                                changed = true;
                            }
                            ui.add_space(3.0);
                        }
                    },
                );

                widgets::collapsible_section(
                    ui,
                    "anim_timing",
                    i18n.t("Playback & Tuning"),
                    true,
                    |ui| {
                        let is_gif = self.gif_frames.is_some();
                        if is_gif {
                            changed |= ui
                                .checkbox(
                                    &mut self.apply_effect_over_gif,
                                    i18n.t("Apply loop effect over GIF"),
                                )
                                .changed();
                            ui.add_space(4.0);
                            if !self.apply_effect_over_gif {
                                ui.label(
                                    RichText::new(i18n.t(
                                        "Using imported GIF frame timings. Enable the option above or click Use Static for procedural tuning.",
                                    ))
                                    .size(10.0)
                                    .color(theme::TEXT_MUTED),
                                );
                                ui.add_space(4.0);
                            }
                        }
                        ui.add_enabled_ui(!is_gif || self.apply_effect_over_gif, |ui| {
                            ui.add_enabled_ui(!is_gif, |ui| {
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

                            if matches!(
                                self.spec.effect,
                                TokenAnimationEffect::PulseAura | TokenAnimationEffect::ShimmerSweep
                            ) {
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(i18n.t("Accent Color"))
                                            .size(11.0)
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
                                });
                            }
                        });
                    },
                );

                widgets::collapsible_section(
                    ui,
                    "anim_gif_src",
                    i18n.t("Animated GIF Portrait"),
                    false,
                    |ui| {
                        if let Some(ref gname) = self.gif_source_name {
                            ui.label(
                                RichText::new(if i18n.is_pt_br() {
                                    format!("GIF Ativo: {gname}")
                                } else {
                                    format!("Active GIF: {gname}")
                                })
                                .size(11.0)
                                .color(theme::TEXT_STRONG),
                            );
                            ui.add_space(4.0);
                            if let Some(ref gf) = self.gif_frames {
                                if let Some((first, _)) = gf.first() {
                                    ui.horizontal(|ui| {
                                        if widgets::desktop_button(ui, i18n.t("Fill"), false)
                                            .clicked()
                                        {
                                            self.gif_transform = LayerTransform::fit_to_frame(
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
                                            self.gif_transform = LayerTransform::fit_to_frame(
                                                first.width(),
                                                first.height(),
                                                comp.overlay_width,
                                                comp.overlay_height,
                                                false,
                                            );
                                            changed = true;
                                        }
                                    });
                                    ui.add_space(4.0);
                                }
                            }
                        }
                        ui.horizontal(|ui| {
                            if widgets::icon_text_button(
                                ui,
                                icons,
                                AppIcon::Open,
                                i18n.t("Load GIF..."),
                                false,
                                false,
                                !self.busy,
                            )
                            .clicked()
                            {
                                self.pick_gif_async(&ctx);
                            }
                            if self.gif_frames.is_some()
                                && widgets::desktop_button(ui, i18n.t("Use Static"), false)
                                    .clicked()
                            {
                                self.clear_gif();
                                changed = true;
                            }
                        });
                    },
                );

                widgets::collapsible_section(
                    ui,
                    "anim_export",
                    i18n.t("Export Animated Token"),
                    true,
                    |ui| {
                        let full_w = ui.available_width();

                        let is_foundry_opt = self.export_max_side == Some(280)
                            && self.spec.frame_count == 16
                            && self.spec.fps == 16;
                        if widgets::desktop_button(
                            ui,
                            i18n.t("Foundry VTT (Optimized: 280px • 16fps)"),
                            is_foundry_opt,
                        )
                        .on_hover_text(i18n.t(
                            "Lightweight smooth looping WebP tuned for fast Foundry VTT loading",
                        ))
                        .clicked()
                        {
                            self.export_max_side = Some(280);
                            self.spec.frame_count = 16;
                            self.spec.fps = 16;
                            self.webp_quality = 82;
                            changed = true;
                        }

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
                                    changed = true;
                                }
                            }
                        });

                        ui.add_space(5.0);
                        let mut q_u32 = self.webp_quality as u32;
                        if widgets::scrub_bar_u32(
                            ui,
                            "anim_webp_q",
                            i18n.t("WebP Quality"),
                            &mut q_u32,
                            1..=100,
                            "%",
                        ) {
                            self.webp_quality = q_u32.clamp(1, 100) as u8;
                            changed = true;
                        }
                        if self.webp_quality >= 100 {
                            ui.label(
                                RichText::new(i18n.t("100% = Lossless"))
                                    .size(9.5)
                                    .color(theme::TEXT_MUTED),
                            );
                        }

                        if let (Some(wkb), Some(gkb)) = (self.est_webp_kb, self.est_gif_kb) {
                            let fmt_sz = |kb: f32| -> String {
                                if kb >= 1024.0 {
                                    format!("{:.1} MB", kb / 1024.0)
                                } else {
                                    format!("~{:.0} KB", kb.max(1.0))
                                }
                            };
                            ui.add_space(4.0);
                            let heavy = wkb > 2048.0;
                            ui.label(
                                RichText::new(format!(
                                    "{}:  WebP {}  •  GIF {}",
                                    i18n.t("Est. size"),
                                    fmt_sz(wkb),
                                    fmt_sz(gkb),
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
                                        "Large file for VTT — try Foundry VTT (Optimized) above",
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
                                    RichText::new(i18n.t("Export Animated WebP..."))
                                        .size(11.5)
                                        .strong()
                                        .color(Color32::WHITE),
                                )
                                .min_size(Vec2::new(full_w, 28.0))
                                .fill(theme::ACCENT)
                                .stroke(Stroke::new(1.0_f32, theme::ACCENT_HOVER))
                                .corner_radius(theme::RADIUS),
                            )
                            .on_hover_text(i18n.t(
                                "Lossy or lossless RGBA looping WebP for Foundry VTT, Roll20 & Alchemy",
                            ))
                            .clicked()
                        {
                            self.pick_save_async(&ctx, default_stem, false);
                        }
                        ui.add_space(5.0);
                        if ui
                            .add_enabled(
                                !self.busy,
                                egui::Button::new(
                                    RichText::new(i18n.t("Export Animated GIF..."))
                                        .size(11.5)
                                        .color(theme::TEXT),
                                )
                                .min_size(Vec2::new(full_w, 26.0))
                                .fill(theme::BG_CONTROL)
                                .stroke(Stroke::new(1.0_f32, theme::STROKE))
                                .corner_radius(theme::RADIUS),
                            )
                            .clicked()
                        {
                            self.pick_save_async(&ctx, default_stem, true);
                        }
                    },
                );
            });

        if changed {
            self.invalidate_preview_cache();
        }
    }
}
