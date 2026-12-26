//! Universal animated media decoder (WebP, APNG, GIF), Sprite Sheet slicer,
//! and animated overlay frame converter — 100% pure Rust (Desktop + WebAssembly).

use crate::animate::decode_gif_frames;
use crate::model::LoadedOverlay;
use crate::overlay::{decode_rgba_from_bytes, overlay_from_rgba_image};
use image::{Rgba, RgbaImage};
use std::io::Cursor;

const MAX_ANIM_DIM: u32 = 4096;
const MAX_ANIM_PIXELS: u64 = 16_000_000;
const MAX_ANIM_FRAMES: usize = 300;
const MAX_ANIM_TOTAL_BYTES: usize = 256 * 1024 * 1024;
/// Maximum raw compressed file size accepted when reading animated media files from disk.
pub const MAX_ANIM_MEDIA_FILE_BYTES: u64 = 128 * 1024 * 1024;

/// Inspect RIFF/WEBP container chunks to determine whether the WebP declares animation
/// (`VP8X` animation bit `0x02` or an `ANIM` chunk).
fn webp_has_animation_chunks(bytes: &[u8]) -> bool {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return false;
    }
    let mut pos = 12usize;
    while pos + 8 <= bytes.len() {
        let fourcc = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        let payload_start = pos + 8;
        let Some(payload_end) = payload_start.checked_add(size) else {
            return false;
        };
        if payload_end > bytes.len() {
            return false;
        }
        if fourcc == b"ANIM" {
            return true;
        }
        if fourcc == b"VP8X" && size >= 1 && (bytes[payload_start] & 0x02) != 0 {
            return true;
        }
        let Some(next) = payload_end.checked_add(size & 1) else {
            return false;
        };
        pos = next;
    }
    false
}

/// Decode all composited frames `(RgbaImage, delay_ms)` from an animated (or static) **WebP**
/// buffer using `zenwebp`'s spec-compliant canvas compositor.
pub fn decode_webp_frames(bytes: &[u8]) -> Result<Vec<(RgbaImage, u32)>, String> {
    let cfg = zenwebp::decoder::DecodeConfig {
        limits: zenwebp::decoder::Limits::default()
            .max_dimensions(MAX_ANIM_DIM, MAX_ANIM_DIM)
            .max_total_pixels(MAX_ANIM_PIXELS)
            .max_frame_count(MAX_ANIM_FRAMES as u64)
            .max_memory(MAX_ANIM_TOTAL_BYTES as u64),
        ..Default::default()
    };

    match zenwebp::mux::AnimationDecoder::new_with_config(bytes, &cfg) {
        Ok(mut dec) => {
            let info = dec.info().clone();
            let w = info.canvas_width;
            let h = info.canvas_height;
            if w == 0 || h == 0 || w > MAX_ANIM_DIM || h > MAX_ANIM_DIM {
                return Err(format!("Unsupported WebP dimensions: {w}x{h}"));
            }
            let frame_bytes = (w as usize).saturating_mul(h as usize).saturating_mul(4);
            let max_frames_by_mem = (MAX_ANIM_TOTAL_BYTES / frame_bytes.max(1)).max(1);
            let frame_limit = MAX_ANIM_FRAMES.min(max_frames_by_mem);

            let mut frames = Vec::new();
            while let Some(frame) = dec
                .next_frame()
                .map_err(|e| format!("Animated WebP frame decode error: {e}"))?
            {
                if frames.len() >= frame_limit {
                    break;
                }
                let expected_rgba = (frame.width as usize)
                    .saturating_mul(frame.height as usize)
                    .saturating_mul(4);
                let expected_rgb = (frame.width as usize)
                    .saturating_mul(frame.height as usize)
                    .saturating_mul(3);
                let rgba_buf = if frame.data.len() == expected_rgba {
                    frame.data
                } else if frame.data.len() == expected_rgb {
                    let mut out = Vec::with_capacity(expected_rgba);
                    for px in frame.data.as_chunks::<3>().0 {
                        out.extend_from_slice(&[px[0], px[1], px[2], 255]);
                    }
                    out
                } else {
                    return Err("Unexpected WebP animation frame buffer size".to_string());
                };
                let img = RgbaImage::from_raw(frame.width, frame.height, rgba_buf)
                    .ok_or_else(|| "Invalid WebP frame dimensions".to_string())?;
                let delay = frame.duration_ms.clamp(16, 60_000);
                frames.push((img, delay));
            }
            if frames.is_empty() {
                return Err("Animated WebP contained no frames".to_string());
            }
            Ok(frames)
        }
        Err(anim_err) => {
            if webp_has_animation_chunks(bytes) {
                return Err(format!("Animated WebP decode error: {anim_err}"));
            }
            // Static WebP fallback (still strictly bounded by animation safety limits)
            let img = decode_rgba_from_bytes(bytes)?;
            let (w, h) = img.dimensions();
            if w == 0
                || h == 0
                || w > MAX_ANIM_DIM
                || h > MAX_ANIM_DIM
                || (w as u64).saturating_mul(h as u64) > MAX_ANIM_PIXELS
            {
                return Err(format!(
                    "WebP dimensions {w}x{h} exceed animation safety limit ({MAX_ANIM_DIM}px)"
                ));
            }
            Ok(vec![(img, 100)])
        }
    }
}

/// Decode all composited frames `(RgbaImage, delay_ms)` from an **APNG** (or static PNG) buffer,
/// honoring `acTL`, `fcTL` subframe offsets, `BlendOp::Source`/`Over`, `DisposeOp::None`/
/// `Background`/`Previous`, and optional non-animated default `IDAT` frames.
pub fn decode_apng_frames(bytes: &[u8]) -> Result<Vec<(RgbaImage, u32)>, String> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(
        png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA,
    );
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("PNG/APNG header error: {e}"))?;

    let canvas_w = reader.info().width;
    let canvas_h = reader.info().height;
    if canvas_w == 0
        || canvas_h == 0
        || canvas_w > MAX_ANIM_DIM
        || canvas_h > MAX_ANIM_DIM
        || (canvas_w as u64).saturating_mul(canvas_h as u64) > MAX_ANIM_PIXELS
    {
        return Err(format!(
            "APNG dimensions {canvas_w}x{canvas_h} exceed safety limit ({MAX_ANIM_DIM}px)"
        ));
    }

    let Some(actl) = reader.info().animation_control() else {
        // Static PNG fallback
        let buf_sz = reader
            .output_buffer_size()
            .ok_or_else(|| "PNG buffer size overflow".to_string())?;
        let mut buf = vec![0u8; buf_sz];
        let out_info = reader
            .next_frame(&mut buf)
            .map_err(|e| format!("PNG frame decode error: {e}"))?;
        let img = raw_png_frame_to_rgba(&buf[..out_info.buffer_size()], out_info)?;
        return Ok(vec![(img, 100)]);
    };

    let frame_bytes = (canvas_w as usize)
        .saturating_mul(canvas_h as usize)
        .saturating_mul(4);
    let max_frames_by_mem = (MAX_ANIM_TOTAL_BYTES / frame_bytes.max(1)).max(1);
    let frame_limit = MAX_ANIM_FRAMES.min(max_frames_by_mem);
    let total_to_read = (actl.num_frames as usize).min(frame_limit);
    if total_to_read == 0 {
        return Err("APNG contained 0 frames".to_string());
    }

    let buf_sz = reader
        .output_buffer_size()
        .ok_or_else(|| "APNG buffer size overflow".to_string())?;
    let mut raw_buf = vec![0u8; buf_sz];

    // Per APNG spec: if no `fcTL` precedes `IDAT`, `IDAT` is a static fallback image and NOT frame 0.
    let idat_is_default_only = reader.info().frame_control().is_none();
    if idat_is_default_only {
        reader
            .next_frame(&mut raw_buf)
            .map_err(|e| format!("APNG default IDAT skip error: {e}"))?;
    }

    let mut canvas = RgbaImage::from_pixel(canvas_w, canvas_h, Rgba([0, 0, 0, 0]));
    let mut frames = Vec::with_capacity(total_to_read);

    for idx in 0..total_to_read {
        let fc = if idx == 0 && !idat_is_default_only {
            *reader
                .info()
                .frame_control()
                .ok_or_else(|| "APNG missing initial fcTL".to_string())?
        } else {
            *reader
                .next_frame_info()
                .map_err(|e| format!("APNG frame {idx} fcTL error: {e}"))?
        };

        let out_info = reader
            .next_frame(&mut raw_buf)
            .map_err(|e| format!("APNG frame {idx} decode error: {e}"))?;
        let sub = raw_png_frame_to_rgba(&raw_buf[..out_info.buffer_size()], out_info)?;

        let prev_canvas = if fc.dispose_op == png::DisposeOp::Previous {
            Some(canvas.clone())
        } else {
            None
        };

        // Composite subframe onto full canvas honoring BlendOp
        let (sw, sh) = sub.dimensions();
        for y in 0..sh {
            let Some(dy) = fc.y_offset.checked_add(y) else {
                continue;
            };
            if dy >= canvas_h {
                continue;
            }
            for x in 0..sw {
                let Some(dx) = fc.x_offset.checked_add(x) else {
                    continue;
                };
                if dx >= canvas_w {
                    continue;
                }
                let src = *sub.get_pixel(x, y);
                match fc.blend_op {
                    png::BlendOp::Source => canvas.put_pixel(dx, dy, src),
                    png::BlendOp::Over => {
                        let dst = *canvas.get_pixel(dx, dy);
                        canvas.put_pixel(dx, dy, blend_over_straight(dst, src));
                    }
                }
            }
        }

        let den = if fc.delay_den == 0 { 100 } else { fc.delay_den as u32 };
        let delay_ms = if fc.delay_num == 0 {
            100
        } else {
            (((fc.delay_num as u64) * 1000 + (den as u64 / 2)) / den as u64)
                .clamp(16, 60_000) as u32
        };
        frames.push((canvas.clone(), delay_ms));

        // Apply post-frame DisposeOp
        match fc.dispose_op {
            png::DisposeOp::None => {}
            png::DisposeOp::Background => {
                for y in 0..sh {
                    let Some(dy) = fc.y_offset.checked_add(y) else {
                        continue;
                    };
                    if dy >= canvas_h {
                        continue;
                    }
                    for x in 0..sw {
                        let Some(dx) = fc.x_offset.checked_add(x) else {
                            continue;
                        };
                        if dx < canvas_w {
                            canvas.put_pixel(dx, dy, Rgba([0, 0, 0, 0]));
                        }
                    }
                }
            }
            png::DisposeOp::Previous => {
                if let Some(prev) = prev_canvas {
                    canvas = prev;
                }
            }
        }
    }

    if frames.is_empty() {
        return Err("APNG contained no frames".to_string());
    }
    Ok(frames)
}

/// Auto-detect animated (or static) image format by magic bytes and decode all frames
/// `(RgbaImage, delay_ms)`. Supports **GIF**, **Animated WebP**, **APNG**, and static rasters.
pub fn decode_animated_image_frames(bytes: &[u8]) -> Result<Vec<(RgbaImage, u32)>, String> {
    if bytes.len() >= 6 && (&bytes[0..6] == b"GIF87a" || &bytes[0..6] == b"GIF89a") {
        decode_gif_frames(bytes)
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        decode_webp_frames(bytes)
    } else if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        decode_apng_frames(bytes)
    } else {
        let img = decode_rgba_from_bytes(bytes)?;
        Ok(vec![(img, 100)])
    }
}

/// Slice a static Sprite Sheet image into a `cols × rows` grid of animation frames
/// (left-to-right, top-to-bottom), optionally limiting to `max_frames` to trim trailing blank cells.
pub fn slice_sprite_sheet(
    img: &RgbaImage,
    cols: u32,
    rows: u32,
    max_frames: Option<u32>,
    fps: u32,
) -> Result<Vec<(RgbaImage, u32)>, String> {
    if cols == 0 || rows == 0 {
        return Err("Sprite sheet columns and rows must be at least 1".to_string());
    }
    let total_cells = cols
        .checked_mul(rows)
        .ok_or_else(|| "Sprite sheet grid overflow".to_string())?;
    let count = max_frames.unwrap_or(total_cells).clamp(1, total_cells);
    if count as usize > MAX_ANIM_FRAMES {
        return Err(format!(
            "Sprite sheet frame count ({count}) exceeds safety limit ({MAX_ANIM_FRAMES})"
        ));
    }
    let cell_w = img.width() / cols;
    let cell_h = img.height() / rows;
    if cell_w < 4 || cell_h < 4 {
        return Err(format!(
            "Sprite sheet cells ({cell_w}x{cell_h}) are too small for {cols}x{rows} grid on {}x{} image",
            img.width(),
            img.height()
        ));
    }
    let est_bytes = (cell_w as usize)
        .saturating_mul(cell_h as usize)
        .saturating_mul(4)
        .saturating_mul(count as usize);
    if est_bytes > MAX_ANIM_TOTAL_BYTES {
        return Err("Sprite sheet decoded frames exceed memory safety limit".to_string());
    }

    let delay_ms = (1000 / fps.clamp(1, 60)).max(16);
    let mut out = Vec::with_capacity(count as usize);
    for idx in 0..count {
        let c = idx % cols;
        let r = idx / cols;
        let ox = c * cell_w;
        let oy = r * cell_h;
        let mut cell = RgbaImage::new(cell_w, cell_h);
        for y in 0..cell_h {
            for x in 0..cell_w {
                cell.put_pixel(x, y, *img.get_pixel(ox + x, oy + y));
            }
        }
        out.push((cell, delay_ms));
    }
    Ok(out)
}

/// Convert a sequence of animated frame images into `LoadedOverlay` frames with automatic
/// ring/exterior masking. If an intermediate frame's flickering border momentarily lacks a
/// closed clip mask while an earlier frame produced one, falls back to that reference mask
/// so the portrait never flickers unclipped.
pub fn overlays_from_animated_frames(
    frames: &[(RgbaImage, u32)],
    name: &str,
) -> Vec<(LoadedOverlay, u32)> {
    let mut overlays: Vec<(LoadedOverlay, u32)> = frames
        .iter()
        .enumerate()
        .map(|(idx, (img, delay))| {
            let ov = overlay_from_rgba_image(
                img.clone(),
                format!("{name}#{idx}"),
                "Animated Overlay".to_string(),
            );
            (ov, (*delay).max(16))
        })
        .collect();

    // Find first frame that produced a non-empty exterior clip mask (`mask_alpha > 0`).
    let ref_mask = overlays
        .iter()
        .find(|(ov, _)| ov.mask_alpha.as_raw().iter().any(|&v| v > 127))
        .map(|(ov, _)| ov.mask_alpha.clone());

    if let Some(rmask) = ref_mask {
        for (ov, _) in &mut overlays {
            let has_clip = ov.mask_alpha.as_raw().iter().any(|&v| v > 127);
            if !has_clip && ov.mask_alpha.dimensions() == rmask.dimensions() {
                ov.mask_alpha = rmask.clone();
            }
        }
    }
    overlays
}

fn raw_png_frame_to_rgba(raw: &[u8], info: png::OutputInfo) -> Result<RgbaImage, String> {
    let w = info.width;
    let h = info.height;
    let pixels = (w as usize).saturating_mul(h as usize);
    let rgba = match info.color_type {
        png::ColorType::Rgba => {
            if raw.len() < pixels * 4 {
                return Err("Truncated RGBA PNG frame".to_string());
            }
            raw[..pixels * 4].to_vec()
        }
        png::ColorType::Rgb => {
            if raw.len() < pixels * 3 {
                return Err("Truncated RGB PNG frame".to_string());
            }
            let mut out = Vec::with_capacity(pixels * 4);
            for c in raw[..pixels * 3].as_chunks::<3>().0 {
                out.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            if raw.len() < pixels * 2 {
                return Err("Truncated GrayscaleAlpha PNG frame".to_string());
            }
            let mut out = Vec::with_capacity(pixels * 4);
            for c in raw[..pixels * 2].as_chunks::<2>().0 {
                out.extend_from_slice(&[c[0], c[0], c[0], c[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            if raw.len() < pixels {
                return Err("Truncated Grayscale PNG frame".to_string());
            }
            let mut out = Vec::with_capacity(pixels * 4);
            for &g in &raw[..pixels] {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        png::ColorType::Indexed => {
            return Err("Unexpected Indexed PNG frame after EXPAND transformation".to_string());
        }
    };
    RgbaImage::from_raw(w, h, rgba).ok_or_else(|| "Invalid PNG frame buffer size".to_string())
}

#[inline]
fn blend_over_straight(dst: Rgba<u8>, src: Rgba<u8>) -> Rgba<u8> {
    let sa = src[3] as f32 / 255.0;
    if sa >= 1.0 {
        return src;
    }
    if sa <= 0.0 {
        return dst;
    }
    let da = dst[3] as f32 / 255.0;
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 1e-6 {
        return Rgba([0, 0, 0, 0]);
    }
    let inv_a = 1.0 / out_a;
    let r = ((src[0] as f32 * sa + dst[0] as f32 * da * (1.0 - sa)) * inv_a)
        .round()
        .clamp(0.0, 255.0) as u8;
    let g = ((src[1] as f32 * sa + dst[1] as f32 * da * (1.0 - sa)) * inv_a)
        .round()
        .clamp(0.0, 255.0) as u8;
    let b = ((src[2] as f32 * sa + dst[2] as f32 * da * (1.0 - sa)) * inv_a)
        .round()
        .clamp(0.0, 255.0) as u8;
    let a = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
    Rgba([r, g, b, a])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animate::{encode_animated_apng, encode_animated_webp};

    #[test]
    fn decode_webp_and_apng_roundtrip_via_universal_decoder() {
        let f0 = RgbaImage::from_pixel(32, 32, Rgba([220, 40, 40, 255]));
        let f1 = RgbaImage::from_pixel(32, 32, Rgba([40, 220, 40, 200]));
        let f2 = RgbaImage::from_pixel(32, 32, Rgba([40, 40, 220, 128]));
        let frames = vec![(f0, 60), (f1, 80), (f2, 100)];

        let webp_bytes = encode_animated_webp(&frames).expect("encode webp");
        let dec_w = decode_animated_image_frames(&webp_bytes).expect("decode webp");
        assert_eq!(dec_w.len(), 3);
        assert_eq!(dec_w[0].0.dimensions(), (32, 32));
        assert_eq!(dec_w[0].1, 60);
        assert_eq!(dec_w[1].1, 80);

        let apng_bytes = encode_animated_apng(&frames).expect("encode apng");
        let dec_p = decode_animated_image_frames(&apng_bytes).expect("decode apng");
        assert_eq!(dec_p.len(), 3);
        assert_eq!(dec_p[0].0.dimensions(), (32, 32));
        assert_eq!(dec_p[0].1, 60);
        assert_eq!(dec_p[2].1, 100);
        assert_eq!(dec_p[2].0.get_pixel(16, 16), &Rgba([40, 40, 220, 128]));
    }

    #[test]
    fn slice_sprite_sheet_extracts_cells_in_row_major_order() {
        // 4 cols x 2 rows of 16x16 cells = 64x32 sheet, each cell colored uniquely
        let mut sheet = RgbaImage::new(64, 32);
        for r in 0..2u32 {
            for c in 0..4u32 {
                let idx = (r * 4 + c) as u8;
                for y in 0..16 {
                    for x in 0..16 {
                        sheet.put_pixel(c * 16 + x, r * 16 + y, Rgba([idx * 30, 100, 200, 255]));
                    }
                }
            }
        }
        let frames = slice_sprite_sheet(&sheet, 4, 2, Some(6), 12).expect("slice sheet");
        assert_eq!(frames.len(), 6);
        assert_eq!(frames[0].0.dimensions(), (16, 16));
        assert_eq!(frames[0].0.get_pixel(8, 8)[0], 0);
        assert_eq!(frames[5].0.get_pixel(8, 8)[0], 150); // row 1, col 1
        assert_eq!(frames[0].1, 83); // 1000/12
    }

    #[test]
    fn animated_overlay_frames_derive_exterior_ring_mask() {
        let mut ring = RgbaImage::from_pixel(64, 64, Rgba([0, 0, 0, 0]));
        for y in 0..64u32 {
            for x in 0..64u32 {
                let d = ((x as f32 - 32.0).powi(2) + (y as f32 - 32.0).powi(2)).sqrt();
                if (22.0..=28.0).contains(&d) {
                    ring.put_pixel(x, y, Rgba([255, 140, 30, 255]));
                }
            }
        }
        let ovs = overlays_from_animated_frames(&[(ring.clone(), 60), (ring, 60)], "FireRing");
        assert_eq!(ovs.len(), 2);
        assert_eq!(ovs[0].0.mask_alpha.get_pixel(0, 0)[0], 255);
        assert_eq!(ovs[0].0.mask_alpha.get_pixel(32, 32)[0], 0);
    }

    #[test]
    fn decode_apng_handles_sep_default_img_blend_over_and_dispose_previous() {
        let mut apng_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut apng_bytes, 16, 16);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.set_animated(3, 0).unwrap();
            enc.set_sep_def_img(true).unwrap();
            let mut writer = enc.write_header().unwrap();

            // Separate static fallback IDAT (must be skipped by APNG animation decoder)
            let fallback = RgbaImage::from_pixel(16, 16, Rgba([10, 10, 10, 255]));
            writer.write_image_data(fallback.as_raw()).unwrap();

            // Frame 0: solid blue canvas, DisposeOp::None, 40ms
            writer.set_frame_delay(40, 1000).unwrap();
            writer.set_dispose_op(png::DisposeOp::None).unwrap();
            writer.set_blend_op(png::BlendOp::Source).unwrap();
            let f0 = RgbaImage::from_pixel(16, 16, Rgba([0, 0, 200, 255]));
            writer.write_image_data(f0.as_raw()).unwrap();

            // Frame 1: semi-transparent red over blue with DisposeOp::Previous, 85ms
            writer.set_frame_delay(85, 1000).unwrap();
            writer.set_dispose_op(png::DisposeOp::Previous).unwrap();
            writer.set_blend_op(png::BlendOp::Over).unwrap();
            let f1 = RgbaImage::from_pixel(16, 16, Rgba([255, 0, 0, 128]));
            writer.write_image_data(f1.as_raw()).unwrap();

            // Frame 2: transparent frame with BlendOp::Over -> must restore Frame 0 blue canvas (not red!)
            writer.set_frame_delay(120, 1000).unwrap();
            writer.set_dispose_op(png::DisposeOp::None).unwrap();
            writer.set_blend_op(png::BlendOp::Over).unwrap();
            let f2 = RgbaImage::from_pixel(16, 16, Rgba([0, 0, 0, 0]));
            writer.write_image_data(f2.as_raw()).unwrap();
            writer.finish().unwrap();
        }

        let frames = decode_apng_frames(&apng_bytes).expect("decode complex apng");
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[0].1, 40);
        assert_eq!(frames[1].1, 85);
        assert_eq!(frames[2].1, 120);
        assert_eq!(frames[0].0.get_pixel(8, 8), &Rgba([0, 0, 200, 255]));
        // Frame 1 blended semi-transparent red over blue -> both R and B non-zero
        let p1 = frames[1].0.get_pixel(8, 8);
        assert!(p1[0] > 100 && p1[2] > 80 && p1[3] == 255);
        // Frame 2 restored Frame 0 via DisposeOp::Previous
        assert_eq!(frames[2].0.get_pixel(8, 8), &Rgba([0, 0, 200, 255]));
    }

    #[test]
    fn decode_webp_rejects_corrupt_animated_stream_instead_of_fallback() {
        // Minimal RIFF/WEBP with VP8X animation flag (0x02) and truncated payload
        let mut fake = Vec::new();
        fake.extend_from_slice(b"RIFF");
        fake.extend_from_slice(&22u32.to_le_bytes());
        fake.extend_from_slice(b"WEBP");
        fake.extend_from_slice(b"VP8X");
        fake.extend_from_slice(&10u32.to_le_bytes());
        fake.extend_from_slice(&[0x02, 0, 0, 0, 15, 0, 0, 15, 0, 0]);
        assert!(webp_has_animation_chunks(&fake));
        let err = decode_webp_frames(&fake).unwrap_err();
        assert!(
            err.contains("Animated WebP"),
            "Expected animated WebP error, got: {err}"
        );
    }
}
