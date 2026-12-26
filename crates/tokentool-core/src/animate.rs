//! Animated Token Studio (Roadmap #15):
//! Pure-Rust parallel multi-frame token compositor (5 procedural loop effects + animated GIF input)
//! with standards-compliant Animated WebP (VP8X/ANIM/ANMF/VP8L) and Animated GIF encoders.

use crate::compositor::{compose_token_for_export_with_masks, gaussian_blur_rgba, render_transformed_layer};
use crate::model::{LayerTransform, LoadedOverlay, PortraitMasks, TokenComposition};
use crate::overlay::atomic_write_bytes;
use image::{GrayImage, Luma, Rgba, RgbaImage};
#[cfg(not(target_arch = "wasm32"))]
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::io::Cursor;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

const MAX_GIF_DIM: u32 = 4096;
const MAX_GIF_PIXELS: u64 = 16_000_000;
const MAX_GIF_FRAMES: usize = 300;
const MAX_GIF_TOTAL_BYTES: usize = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TokenAnimationEffect {
    SpinOverlay,
    PulseAura,
    ShimmerSweep,
    FloatHover,
    HueCycleOverlay,
}

impl TokenAnimationEffect {
    pub const ALL: [Self; 5] = [
        Self::SpinOverlay,
        Self::PulseAura,
        Self::ShimmerSweep,
        Self::FloatHover,
        Self::HueCycleOverlay,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::SpinOverlay => "Spin Border / Gear",
            Self::PulseAura => "Pulsing Arcane Aura",
            Self::ShimmerSweep => "Metallic Shimmer Sweep",
            Self::FloatHover => "Floating / Hover Idle",
            Self::HueCycleOverlay => "Rainbow / Hue Cycle Ring",
        }
    }

    pub fn from_cli_str(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "spin" | "rotate" => Some(Self::SpinOverlay),
            "pulse" | "aura" | "glow" => Some(Self::PulseAura),
            "shimmer" | "shine" | "sweep" => Some(Self::ShimmerSweep),
            "float" | "hover" | "bob" => Some(Self::FloatHover),
            "hue" | "rainbow" | "cycle" => Some(Self::HueCycleOverlay),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnimatedOutputFormat {
    AnimatedWebp,
    AnimatedGif,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TokenAnimationSpec {
    pub effect: TokenAnimationEffect,
    pub frame_count: u32,
    pub fps: u32,
    /// Effect intensity / amplitude in `0.1..2.0` (default `1.0`).
    pub intensity: f32,
    /// Accent color for PulseAura & ShimmerSweep.
    pub accent_color: [u8; 4],
    /// Reverse spin/sweep direction.
    pub reverse: bool,
}

impl Default for TokenAnimationSpec {
    fn default() -> Self {
        Self {
            effect: TokenAnimationEffect::SpinOverlay,
            frame_count: 24,
            fps: 16,
            intensity: 1.0,
            accent_color: [75, 220, 255, 220],
            reverse: false,
        }
    }
}

impl TokenAnimationSpec {
    pub fn frame_delay_ms(&self) -> u32 {
        (1000 / self.fps.clamp(1, 60)).max(16)
    }
}

fn has_opaque_outside_inscribed_circle(img: &RgbaImage) -> bool {
    let (w, h) = img.dimensions();
    if w < 8 || h < 8 {
        return false;
    }
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    let r_sq = (w.min(h) as f32 * 0.49).powi(2);
    let step = (w.max(h) / 64).max(1);
    let mut y = 0;
    while y < h {
        let dy = y as f32 + 0.5 - cy;
        let mut x = 0;
        while x < w {
            let dx = x as f32 + 0.5 - cx;
            if dx * dx + dy * dy > r_sq && img.get_pixel(x, y)[3] > 24 {
                return true;
            }
            x += step;
        }
        y += step;
    }
    false
}

fn anim_out_size(comp: &TokenComposition) -> (u32, u32) {
    let ow = comp.overlay_width.max(1);
    let oh = comp.overlay_height.max(1);
    if comp.clip_portrait {
        (ow, oh)
    } else {
        // Leave headroom for unclipped portraits during animation frames.
        (((ow as f32) * 1.25).ceil() as u32, ((oh as f32) * 1.25).ceil() as u32)
    }
}

fn apply_effect_over_base(base: &RgbaImage, spec: &TokenAnimationSpec, t: f32) -> RgbaImage {
    let angle_tau = t * std::f32::consts::TAU;
    let intensity = if spec.intensity.is_finite() {
        spec.intensity.clamp(0.1, 2.0)
    } else {
        1.0
    };
    match spec.effect {
        TokenAnimationEffect::PulseAura => {
            let pulse = 0.35 + 0.65 * (0.5 + 0.5 * angle_tau.sin());
            apply_pulse_aura(base, spec.accent_color, pulse * intensity)
        }
        TokenAnimationEffect::ShimmerSweep => {
            let mut img = base.clone();
            apply_shimmer_sweep(&mut img, spec.accent_color, t, intensity);
            img
        }
        _ => base.clone(),
    }
}

/// Render a single frame at normalized phase `phase` in `[0.0, 1.0)` for live preview or export.
pub fn render_animation_frame(
    comp: &TokenComposition,
    overlay: Option<&LoadedOverlay>,
    background: Option<&RgbaImage>,
    portrait: Option<&RgbaImage>,
    masks: Option<&PortraitMasks>,
    spec: &TokenAnimationSpec,
    phase: f32,
) -> RgbaImage {
    let safe_phase = if phase.is_finite() { phase } else { 0.0 };
    let t = if spec.reverse {
        (1.0 - safe_phase.rem_euclid(1.0)).rem_euclid(1.0)
    } else {
        safe_phase.rem_euclid(1.0)
    };
    let angle_tau = t * std::f32::consts::TAU;
    let intensity = if spec.intensity.is_finite() {
        spec.intensity.clamp(0.1, 2.0)
    } else {
        1.0
    };

    let mut frame_comp = comp.clone();
    // Keep constant canvas dimensions across all animation frames!
    frame_comp.auto_crop_export = false;
    let out_size = anim_out_size(&frame_comp);

    match spec.effect {
        TokenAnimationEffect::SpinOverlay => {
            if let Some(ov) = overlay {
                let mut rotated_ov = ov.clone();
                // Scale non-circular overlays (hex, square, diamond, shield) slightly inward so
                // corners are never chopped off while spinning at 45 degrees!
                let rot_scale = if has_opaque_outside_inscribed_circle(&ov.overlay_rgba) {
                    (1.0 / std::f64::consts::SQRT_2).max(0.72)
                } else {
                    1.0
                };
                let rot_tf = LayerTransform {
                    rotation_deg: (t * 360.0) as f64,
                    scale: rot_scale,
                    ..LayerTransform::default()
                };
                rotated_ov.overlay_rgba = render_transformed_layer(
                    &ov.overlay_rgba,
                    &rot_tf,
                    ov.native_width,
                    ov.native_height,
                    1.0,
                );
                // Rotate mask_alpha in lockstep with overlay_rgba so non-circular frames
                // (hexagons, diamonds, shields, ornate gears) clip portraits accurately!
                // Encode interior-keep (`255 - mask`) into alpha so out-of-bounds becomes 0 (cut out).
                let (mw, mh) = ov.mask_alpha.dimensions();
                let mut keep_rgba = RgbaImage::from_pixel(mw, mh, Rgba([255, 255, 255, 0]));
                for y in 0..mh {
                    for x in 0..mw {
                        let keep = 255u8.saturating_sub(ov.mask_alpha.get_pixel(x, y)[0]);
                        keep_rgba.put_pixel(x, y, Rgba([255, 255, 255, keep]));
                    }
                }
                let rot_keep = render_transformed_layer(
                    &keep_rgba,
                    &rot_tf,
                    ov.native_width,
                    ov.native_height,
                    1.0,
                );
                let mut rot_mask = GrayImage::from_pixel(ov.native_width, ov.native_height, Luma([255u8]));
                for y in 0..ov.native_height {
                    for x in 0..ov.native_width {
                        let cut = 255u8.saturating_sub(rot_keep.get_pixel(x, y)[3]);
                        rot_mask.put_pixel(x, y, Luma([cut]));
                    }
                }
                rotated_ov.mask_alpha = rot_mask;
                compose_token_for_export_with_masks(
                    &frame_comp,
                    Some(&rotated_ov),
                    background,
                    portrait,
                    masks,
                    out_size,
                )
            } else {
                frame_comp.portrait_transform.rotation_deg += (t * 360.0) as f64;
                compose_token_for_export_with_masks(
                    &frame_comp,
                    overlay,
                    background,
                    portrait,
                    masks,
                    out_size,
                )
            }
        }
        TokenAnimationEffect::HueCycleOverlay => {
            let shift = ((frame_comp.overlay_tint.hue_shift_deg + t * 360.0 + 180.0).rem_euclid(360.0)) - 180.0;
            frame_comp.overlay_tint.hue_shift_deg = shift;
            // OverlayTint.saturation is an additive shift in -1.0..=1.0 (0.0 = original).
            frame_comp.overlay_tint.saturation =
                (frame_comp.overlay_tint.saturation + 0.22 * intensity).clamp(-1.0, 0.85);
            compose_token_for_export_with_masks(
                &frame_comp,
                overlay,
                background,
                portrait,
                masks,
                out_size,
            )
        }
        TokenAnimationEffect::FloatHover => {
            let amp = (out_size.1 as f64 * 0.035) * intensity as f64;
            let dy = (angle_tau.sin() as f64) * amp;
            frame_comp.portrait_transform.translate_y += dy;
            // Subtle breathing scale pulse
            frame_comp.portrait_transform.scale *= 1.0 + (angle_tau.cos() as f64) * 0.014 * intensity as f64;
            compose_token_for_export_with_masks(
                &frame_comp,
                overlay,
                background,
                portrait,
                masks,
                out_size,
            )
        }
        TokenAnimationEffect::PulseAura | TokenAnimationEffect::ShimmerSweep => {
            let base = compose_token_for_export_with_masks(
                &frame_comp,
                overlay,
                background,
                portrait,
                masks,
                out_size,
            );
            apply_effect_over_base(&base, spec, t)
        }
    }
}

/// Render all frames of a procedural animation loop (parallel via `rayon` on desktop, sequential on WASM).
pub fn render_animation_frames(
    comp: &TokenComposition,
    overlay: Option<&LoadedOverlay>,
    background: Option<&RgbaImage>,
    portrait: Option<&RgbaImage>,
    masks: Option<&PortraitMasks>,
    spec: &TokenAnimationSpec,
) -> Vec<(RgbaImage, u32)> {
    render_animation_frames_with_progress(
        comp,
        overlay,
        background,
        portrait,
        masks,
        spec,
        None,
        |_, _| {},
    )
    .unwrap_or_default()
}

/// Render all frames with pre-composed base optimization (for PulseAura/ShimmerSweep),
/// optional cancellation flag, and progress callback `(done, total)`.
#[allow(clippy::too_many_arguments)]
pub fn render_animation_frames_with_progress<F>(
    comp: &TokenComposition,
    overlay: Option<&LoadedOverlay>,
    background: Option<&RgbaImage>,
    portrait: Option<&RgbaImage>,
    masks: Option<&PortraitMasks>,
    spec: &TokenAnimationSpec,
    cancel: Option<&AtomicBool>,
    mut on_progress: F,
) -> Result<Vec<(RgbaImage, u32)>, String>
where
    F: FnMut(u32, u32),
{
    let count = spec.frame_count.clamp(2, 120);
    let delay = spec.frame_delay_ms();

    // Fast path: pre-compose base image once for pixel-post-effect loops (PulseAura / ShimmerSweep).
    let precomposed_base = if matches!(
        spec.effect,
        TokenAnimationEffect::PulseAura | TokenAnimationEffect::ShimmerSweep
    ) {
        let mut frame_comp = comp.clone();
        frame_comp.auto_crop_export = false;
        let out_size = anim_out_size(&frame_comp);
        Some(compose_token_for_export_with_masks(
            &frame_comp,
            overlay,
            background,
            portrait,
            masks,
            out_size,
        ))
    } else {
        None
    };

    let render_idx = |i: u32| -> (RgbaImage, u32) {
        let raw_phase = i as f32 / count as f32;
        if let Some(ref base) = precomposed_base {
            let t = if spec.reverse {
                (1.0 - raw_phase.rem_euclid(1.0)).rem_euclid(1.0)
            } else {
                raw_phase.rem_euclid(1.0)
            };
            (apply_effect_over_base(base, spec, t), delay)
        } else {
            let img = render_animation_frame(comp, overlay, background, portrait, masks, spec, raw_phase);
            (img, delay)
        }
    };

    let mut out = Vec::with_capacity(count as usize);
    let chunk_size = 8u32;
    let mut done = 0u32;
    while done < count {
        if cancel.map(|c| c.load(Ordering::Relaxed)).unwrap_or(false) {
            return Err("Animation render cancelled".to_string());
        }
        let end = (done + chunk_size).min(count);
        #[cfg(not(target_arch = "wasm32"))]
        let chunk: Vec<(RgbaImage, u32)> = (done..end).into_par_iter().map(render_idx).collect();
        #[cfg(target_arch = "wasm32")]
        let chunk: Vec<(RgbaImage, u32)> = (done..end).map(render_idx).collect();
        out.extend(chunk);
        done = end;
        on_progress(done, count);
    }
    Ok(out)
}

/// Composite an animated portrait sequence (e.g. decoded from an animated `.gif`) through
/// the full TokenTool compositor.
pub fn composite_animated_portrait_frames(
    comp: &TokenComposition,
    overlay: Option<&LoadedOverlay>,
    background: Option<&RgbaImage>,
    portrait_frames: &[(RgbaImage, u32)],
    masks: Option<&PortraitMasks>,
) -> Vec<(RgbaImage, u32)> {
    composite_animated_portrait_frames_with_effect(
        comp,
        overlay,
        background,
        portrait_frames,
        masks,
        None,
    )
}

/// Composite an animated portrait sequence with an optional procedural loop effect layered on top.
pub fn composite_animated_portrait_frames_with_effect(
    comp: &TokenComposition,
    overlay: Option<&LoadedOverlay>,
    background: Option<&RgbaImage>,
    portrait_frames: &[(RgbaImage, u32)],
    masks: Option<&PortraitMasks>,
    effect_spec: Option<&TokenAnimationSpec>,
) -> Vec<(RgbaImage, u32)> {
    let total = portrait_frames.len().max(1) as f32;
    let mut frame_comp = comp.clone();
    frame_comp.auto_crop_export = false;
    let out_size = anim_out_size(&frame_comp);
    let render_one = |(idx, (p_img, delay)): (usize, &(RgbaImage, u32))| {
        let out = if let Some(spec) = effect_spec {
            let phase = idx as f32 / total;
            render_animation_frame(&frame_comp, overlay, background, Some(p_img), masks, spec, phase)
        } else {
            compose_token_for_export_with_masks(
                &frame_comp,
                overlay,
                background,
                Some(p_img),
                masks,
                out_size,
            )
        };
        (out, (*delay).max(20))
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        portrait_frames.par_iter().enumerate().map(render_one).collect()
    }
    #[cfg(target_arch = "wasm32")]
    {
        portrait_frames.iter().enumerate().map(render_one).collect()
    }
}

/// Decode all frames `(RgbaImage, delay_ms)` from an animated GIF file/buffer, properly honoring
/// frame offsets and disposal methods.
pub fn decode_gif_frames(bytes: &[u8]) -> Result<Vec<(RgbaImage, u32)>, String> {
    let mut opts = gif::DecodeOptions::new();
    opts.set_color_output(gif::ColorOutput::RGBA);
    let mut decoder = opts
        .read_info(Cursor::new(bytes))
        .map_err(|e| format!("GIF header error: {e}"))?;

    let canvas_w = decoder.width() as u32;
    let canvas_h = decoder.height() as u32;
    if canvas_w == 0 || canvas_h == 0 {
        return Err("Empty GIF dimensions".to_string());
    }
    if canvas_w > MAX_GIF_DIM
        || canvas_h > MAX_GIF_DIM
        || (canvas_w as u64).saturating_mul(canvas_h as u64) > MAX_GIF_PIXELS
    {
        return Err(format!(
            "GIF dimensions {canvas_w}x{canvas_h} exceed safety limit ({MAX_GIF_DIM}px)"
        ));
    }

    let frame_bytes = (canvas_w as usize)
        .saturating_mul(canvas_h as usize)
        .saturating_mul(4);
    let max_frames_by_mem = (MAX_GIF_TOTAL_BYTES / frame_bytes.max(1)).max(1);
    let frame_limit = MAX_GIF_FRAMES.min(max_frames_by_mem);

    let mut canvas = RgbaImage::from_pixel(canvas_w, canvas_h, Rgba([0, 0, 0, 0]));
    let mut frames = Vec::new();

    while let Some(frame) = decoder
        .read_next_frame()
        .map_err(|e| format!("GIF frame decode error: {e}"))?
    {
        if frames.len() >= frame_limit {
            break;
        }
        let prev = if frame.dispose == gif::DisposalMethod::Previous {
            Some(canvas.clone())
        } else {
            None
        };

        let left = frame.left as u32;
        let top = frame.top as u32;
        let fw = frame.width as u32;
        let fh = frame.height as u32;
        if fw > MAX_GIF_DIM
            || fh > MAX_GIF_DIM
            || (fw as u64).saturating_mul(fh as u64) > MAX_GIF_PIXELS
        {
            return Err(format!(
                "GIF sub-frame {fw}x{fh} exceeds safety limit ({MAX_GIF_DIM}px)"
            ));
        }
        let fw_usize = fw as usize;
        for y in 0..fh {
            let Some(dy) = top.checked_add(y) else {
                continue;
            };
            if dy >= canvas_h {
                continue;
            }
            let row_base = (y as usize).saturating_mul(fw_usize);
            for x in 0..fw {
                let Some(dx) = left.checked_add(x) else {
                    continue;
                };
                if dx >= canvas_w {
                    continue;
                }
                let Some(idx) = row_base.checked_add(x as usize).and_then(|p| p.checked_mul(4)) else {
                    continue;
                };
                if idx + 3 < frame.buffer.len() {
                    let px = Rgba([
                        frame.buffer[idx],
                        frame.buffer[idx + 1],
                        frame.buffer[idx + 2],
                        frame.buffer[idx + 3],
                    ]);
                    if px[3] > 0 {
                        canvas.put_pixel(dx, dy, px);
                    }
                }
            }
        }

        let delay_ms = if frame.delay == 0 {
            100
        } else {
            (frame.delay as u32 * 10).max(30)
        };
        frames.push((canvas.clone(), delay_ms));

        match frame.dispose {
            gif::DisposalMethod::Background => {
                for y in 0..fh {
                    let dy = top + y;
                    if dy >= canvas_h {
                        continue;
                    }
                    for x in 0..fw {
                        let dx = left + x;
                        if dx < canvas_w {
                            canvas.put_pixel(dx, dy, Rgba([0, 0, 0, 0]));
                        }
                    }
                }
            }
            gif::DisposalMethod::Previous => {
                if let Some(p) = prev {
                    canvas = p;
                }
            }
            _ => {}
        }
    }

    if frames.is_empty() {
        return Err("GIF contained no frames".to_string());
    }
    Ok(frames)
}

/// Encode `(RgbaImage, delay_ms)` frames into a standards-compliant **Animated WebP**
/// (`RIFF` / `WEBP` / `VP8X` / `ANIM` / `ANMF`) using `zenwebp` lossy VP8+alpha (`quality < 100`)
/// or lossless VP8L (`quality >= 100`).
pub fn encode_animated_webp_with_quality(
    frames: &[(RgbaImage, u32)],
    quality: u8,
) -> Result<Vec<u8>, String> {
    if frames.is_empty() {
        return Err("Cannot encode empty animation".to_string());
    }
    let (w, h) = frames[0].0.dimensions();
    if w == 0 || h == 0 || w > 16384 || h > 16384 {
        return Err(format!("Unsupported WebP animation dimensions: {w}x{h}"));
    }

    let cfg = zenwebp::mux::AnimationConfig {
        loop_count: zenwebp::decoder::LoopCount::Forever,
        minimize_size: true,
        ..Default::default()
    };

    let mut anim = zenwebp::mux::AnimationEncoder::new(w, h, cfg)
        .map_err(|e| format!("WebP animation init error: {e}"))?;
    let frame_cfg = if quality >= 100 {
        zenwebp::EncoderConfig::new_lossless()
    } else {
        zenwebp::EncoderConfig::new_lossy().with_quality(quality.clamp(1, 99) as f32)
    };

    let mut timestamp_ms = 0u32;
    let mut last_dur = 40u32;
    for (img, delay_ms) in frames {
        let dur = (*delay_ms).max(16);
        let resized = if img.dimensions() == (w, h) {
            None
        } else {
            Some(image::imageops::resize(
                img,
                w,
                h,
                image::imageops::FilterType::Lanczos3,
            ))
        };
        let src = resized.as_ref().unwrap_or(img);
        anim.add_frame(src.as_raw(), zenwebp::PixelLayout::Rgba8, timestamp_ms, &frame_cfg)
            .map_err(|e| format!("WebP animation frame encode error: {e}"))?;
        timestamp_ms = timestamp_ms.saturating_add(dur);
        last_dur = dur;
    }

    anim.finalize(last_dur)
        .map_err(|e| format!("WebP animation finalize error: {e}"))
}

/// Encode `(RgbaImage, delay_ms)` frames into a compact high-quality lossy **Animated WebP**
/// (quality `82`, full RGBA alpha). Use `encode_animated_webp_with_quality(..., 100)` for lossless.
pub fn encode_animated_webp(frames: &[(RgbaImage, u32)]) -> Result<Vec<u8>, String> {
    encode_animated_webp_with_quality(frames, 82)
}

/// Encode `(RgbaImage, delay_ms)` frames into a looping transparent **Animated GIF**.
pub fn encode_animated_gif(frames: &[(RgbaImage, u32)]) -> Result<Vec<u8>, String> {
    if frames.is_empty() {
        return Err("Cannot encode empty animation".to_string());
    }
    let (w, h) = frames[0].0.dimensions();
    let gw = u16::try_from(w).map_err(|_| "GIF width exceeds 65535")?;
    let gh = u16::try_from(h).map_err(|_| "GIF height exceeds 65535")?;

    let mut out = Vec::new();
    {
        let mut encoder = gif::Encoder::new(&mut out, gw, gh, &[])
            .map_err(|e| format!("GIF encoder init error: {e}"))?;
        encoder
            .set_repeat(gif::Repeat::Infinite)
            .map_err(|e| format!("GIF repeat header error: {e}"))?;

        for (img, delay_ms) in frames {
            let resized = if img.dimensions() == (w, h) {
                img.clone()
            } else {
                image::imageops::resize(img, w, h, image::imageops::FilterType::Lanczos3)
            };
            let mut raw = resized.into_raw();
            let mut frame = gif::Frame::from_rgba_speed(gw, gh, &mut raw, 10);
            frame.dispose = gif::DisposalMethod::Background;
            frame.delay = (((*delay_ms) + 5) / 10).max(2) as u16;
            encoder
                .write_frame(&frame)
                .map_err(|e| format!("GIF frame write error: {e}"))?;
        }
    }
    Ok(out)
}

/// Encode an animated `.webp` or `.gif` directly into memory bytes (Desktop & WebAssembly).
pub fn encode_animated_token_bytes(
    frames: &[(RgbaImage, u32)],
    format: AnimatedOutputFormat,
) -> Result<Vec<u8>, String> {
    encode_animated_token_bytes_with_quality(frames, format, 82)
}

/// Encode an animated `.webp` (with quality `1..=100`, where `100` = lossless) or `.gif` to bytes.
pub fn encode_animated_token_bytes_with_quality(
    frames: &[(RgbaImage, u32)],
    format: AnimatedOutputFormat,
    webp_quality: u8,
) -> Result<Vec<u8>, String> {
    match format {
        AnimatedOutputFormat::AnimatedWebp => encode_animated_webp_with_quality(frames, webp_quality),
        AnimatedOutputFormat::AnimatedGif => encode_animated_gif(frames),
    }
}

/// Convenience helper: render and write an animated `.webp` or `.gif` directly to disk atomically.
pub fn write_animated_token_file(
    frames: &[(RgbaImage, u32)],
    format: AnimatedOutputFormat,
    path: &Path,
) -> Result<(), String> {
    write_animated_token_file_with_quality(frames, format, 82, path)
}

/// Convenience helper: render and write an animated `.webp` (with quality) or `.gif` atomically.
pub fn write_animated_token_file_with_quality(
    frames: &[(RgbaImage, u32)],
    format: AnimatedOutputFormat,
    webp_quality: u8,
    path: &Path,
) -> Result<(), String> {
    let bytes = encode_animated_token_bytes_with_quality(frames, format, webp_quality)?;
    atomic_write_bytes(path, &bytes).map_err(|e| e.to_string())
}

fn apply_pulse_aura(base: &RgbaImage, accent: [u8; 4], strength: f32) -> RgbaImage {
    let (w, h) = base.dimensions();
    if w < 8 || h < 8 {
        return base.clone();
    }
    let max_pad = (w.min(h) / 5).max(2);
    let pad = ((w.min(h) as f32) * 0.08 * (0.8 + 0.35 * strength.clamp(0.0, 2.0)))
        .ceil()
        .clamp(2.0, max_pad as f32) as u32;
    let inner_w = (w - pad * 2).max(1);
    let inner_h = (h - pad * 2).max(1);
    let scaled_base = image::imageops::resize(
        base,
        inner_w,
        inner_h,
        image::imageops::FilterType::CatmullRom,
    );
    let mut silhouette = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));
    let a_scale = (accent[3] as f32 / 255.0) * strength.clamp(0.0, 1.8);
    for y in 0..inner_h {
        for x in 0..inner_w {
            let src = scaled_base.get_pixel(x, y);
            if src[3] > 20 {
                silhouette.put_pixel(
                    x + pad,
                    y + pad,
                    Rgba([
                        accent[0],
                        accent[1],
                        accent[2],
                        ((src[3] as f32) * a_scale).round().clamp(0.0, 255.0) as u8,
                    ]),
                );
            }
        }
    }
    let sigma = (pad as f32 * 0.95).clamp(1.5, 22.0);
    let mut out = gaussian_blur_rgba(&silhouette, sigma);
    // Composite crisp scaled token centered over the unclipped pulsing halo while preserving exact (w, h)
    for y in 0..inner_h {
        for x in 0..inner_w {
            let s = scaled_base.get_pixel(x, y);
            let d = out.get_pixel_mut(x + pad, y + pad);
            let sa = s[3] as f32 / 255.0;
            let da = d[3] as f32 / 255.0;
            let out_a = sa + da * (1.0 - sa);
            if out_a <= 1e-6 {
                continue;
            }
            for c in 0..3 {
                let blended = (s[c] as f32 * sa + d[c] as f32 * da * (1.0 - sa)) / out_a;
                d[c] = blended.round().clamp(0.0, 255.0) as u8;
            }
            d[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

fn apply_shimmer_sweep(img: &mut RgbaImage, accent: [u8; 4], phase: f32, intensity: f32) {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return;
    }
    // Sweep diagonal coordinate (u + v) across [-0.4 .. 2.4] so shimmer enters & exits smoothly
    let band_pos = -0.35 + phase * 2.70;
    let band_width = 0.22f32;
    let strength = (0.48 * intensity * (accent[3] as f32 / 255.0)).clamp(0.0, 0.85);
    let inv_w = 1.0 / w as f32;
    let inv_h = 1.0 / h as f32;

    for y in 0..h {
        let v = y as f32 * inv_h;
        for x in 0..w {
            let px = img.get_pixel_mut(x, y);
            if px[3] < 8 {
                continue;
            }
            let u = x as f32 * inv_w;
            let diag = u + v;
            let dist = (diag - band_pos).abs();
            if dist < band_width {
                let falloff = (1.0 - dist / band_width).powi(2) * strength;
                // Brighten toward white-tinted accent color
                let hi_r = 255.0 * 0.65 + accent[0] as f32 * 0.35;
                let hi_g = 255.0 * 0.65 + accent[1] as f32 * 0.35;
                let hi_b = 255.0 * 0.65 + accent[2] as f32 * 0.35;
                px[0] = (px[0] as f32 + (hi_r - px[0] as f32) * falloff)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                px[1] = (px[1] as f32 + (hi_g - px[1] as f32) * falloff)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                px[2] = (px[2] as f32 + (hi_b - px[2] as f32) * falloff)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
        }
    }
}
