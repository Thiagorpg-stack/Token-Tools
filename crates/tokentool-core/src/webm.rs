//! Pure-Rust WebM (VP8 + Alpha) encoder & EBML/Matroska v4 muxer.
//!
//! Encodes animated RGBA token sequences into standards-compliant `.webm` files
//! (`DocType = "webm"`, `CodecID = "V_VP8"`, `AlphaMode = 1`, `BlockAdditions` /
//! `BlockAddID = 1`) compatible with Foundry VTT (PIXI.js/WebGL canvas),
//! Fantasy Grounds Unity (VP8 + alpha), Roll20, and modern browsers — with zero
//! FFmpeg or C/FFI dependencies and full WebAssembly support.

use image::{Rgba, RgbaImage};
#[cfg(not(target_arch = "wasm32"))]
use rayon::prelude::*;

const MAX_WEBM_DIM: u32 = 16384;
/// Maximum cluster span before opening a new WebM Cluster (leaves safe headroom below `i16::MAX` = 32767 ms).
const MAX_CLUSTER_SPAN_MS: u64 = 30_000;

/// Encode `(RgbaImage, delay_ms)` frames into a transparent **WebM (VP8 + Alpha)** video
/// (quality `82`, compatible with Foundry VTT, Fantasy Grounds Unity, and Roll20).
pub fn encode_animated_webm(frames: &[(RgbaImage, u32)]) -> Result<Vec<u8>, String> {
    encode_animated_webm_with_quality(frames, 82)
}

/// Encode `(RgbaImage, delay_ms)` frames into a **WebM (VP8 + Alpha)** video with configurable
/// quality `1..=100`.
///
/// - Dimensions are padded up to even width/height (with transparent pixels) for strict YUV 4:2:0
///   compatibility across Unity VideoPlayer and Chromium/Firefox decoders.
/// - When any frame has alpha < 255, writes WebM v4 `AlphaMode = 1` + `MaxBlockAdditionID = 1`
///   and packages each frame's VP8-encoded alpha plane (`Y = alpha`, `U = V = 128`) inside
///   `BlockAdditions` (`BlockAddID = 1`).
/// - When all frames are 100% opaque, writes compact `SimpleBlock` keyframes without alpha overhead.
pub fn encode_animated_webm_with_quality(
    frames: &[(RgbaImage, u32)],
    quality: u8,
) -> Result<Vec<u8>, String> {
    if frames.is_empty() {
        return Err("Cannot encode empty WebM animation".to_string());
    }
    let (raw_w, raw_h) = frames[0].0.dimensions();
    if raw_w == 0 || raw_h == 0 || raw_w > MAX_WEBM_DIM || raw_h > MAX_WEBM_DIM {
        return Err(format!("Unsupported WebM dimensions: {raw_w}x{raw_h}"));
    }

    // YUV 4:2:0 video codecs (and Unity's VideoPlayer) expect even dimensions.
    let w = (raw_w + (raw_w & 1)).min(MAX_WEBM_DIM);
    let h = (raw_h + (raw_h & 1)).min(MAX_WEBM_DIM);
    let color_q = quality.clamp(1, 100) as f32;
    let alpha_q = quality.clamp(1, 100).max(88) as f32;

    let has_alpha = frames
        .iter()
        .any(|(img, _)| {
            img.width() != w
                || img.height() != h
                || img.pixels().any(|p| p[3] < 255)
        });

    let encode_one = |(img, delay_ms): &(RgbaImage, u32)| -> Result<EncodedWebmFrame, String> {
        let dur_ms = (*delay_ms).max(16) as u64;
        let normalized = normalize_frame_even(img, raw_w, raw_h, w, h);

        let rgb = extract_bleed_rgb(&normalized, has_alpha);
        let color_cfg = zenwebp::LossyConfig::new().with_quality(color_q);
        let color_webp = zenwebp::EncodeRequest::lossy(
            &color_cfg,
            &rgb,
            zenwebp::PixelLayout::Rgb8,
            w,
            h,
        )
        .encode()
        .map_err(|e| format!("WebM VP8 color encode error: {e}"))?;
        let color_vp8 = extract_vp8_bitstream(&color_webp)?;

        let alpha_vp8 = if has_alpha {
            let yuv = extract_alpha_yuv420(&normalized);
            let alpha_cfg = zenwebp::LossyConfig::new().with_quality(alpha_q);
            let alpha_webp = zenwebp::EncodeRequest::lossy(
                &alpha_cfg,
                &yuv,
                zenwebp::PixelLayout::Yuv420,
                w,
                h,
            )
            .encode()
            .map_err(|e| format!("WebM VP8 alpha encode error: {e}"))?;
            Some(extract_vp8_bitstream(&alpha_webp)?)
        } else {
            None
        };

        Ok(EncodedWebmFrame {
            color_vp8,
            alpha_vp8,
            duration_ms: dur_ms,
        })
    };

    #[cfg(not(target_arch = "wasm32"))]
    let encoded_frames: Vec<EncodedWebmFrame> = frames
        .par_iter()
        .map(encode_one)
        .collect::<Result<Vec<_>, _>>()?;

    #[cfg(target_arch = "wasm32")]
    let encoded_frames: Vec<EncodedWebmFrame> = frames
        .iter()
        .map(encode_one)
        .collect::<Result<Vec<_>, _>>()?;

    Ok(mux_webm_vp8(w, h, has_alpha, &encoded_frames))
}

struct EncodedWebmFrame {
    color_vp8: Vec<u8>,
    alpha_vp8: Option<Vec<u8>>,
    duration_ms: u64,
}

/// Resize mismatched frames to `(raw_w, raw_h)` and pad by at most 1 transparent pixel on the
/// right/bottom edges when `(w, h)` was rounded up to even dimensions.
fn normalize_frame_even(
    img: &RgbaImage,
    raw_w: u32,
    raw_h: u32,
    w: u32,
    h: u32,
) -> RgbaImage {
    let base = if img.dimensions() == (raw_w, raw_h) {
        if raw_w == w && raw_h == h {
            return img.clone();
        }
        img.clone()
    } else {
        let resized = image::imageops::resize(
            img,
            raw_w,
            raw_h,
            image::imageops::FilterType::Lanczos3,
        );
        if raw_w == w && raw_h == h {
            return resized;
        }
        resized
    };

    let mut padded = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));
    for y in 0..raw_h {
        for x in 0..raw_w {
            padded.put_pixel(x, y, *base.get_pixel(x, y));
        }
    }
    padded
}

/// Extract an `Rgb8` buffer from an RGBA image with a fast 3-pass edge color bleed into adjacent
/// `alpha == 0` pixels so YUV 4:2:0 chroma subsampling never introduces dark fringes around
/// translucent token rims or glows, while keeping distant transparent pixels `(0, 0, 0)` for compression.
fn extract_bleed_rgb(img: &RgbaImage, has_alpha: bool) -> Vec<u8> {
    let (w, h) = img.dimensions();
    let w_us = w as usize;
    let h_us = h as usize;
    let raw = img.as_raw();
    let mut rgb = vec![0u8; w_us * h_us * 3];

    if !has_alpha {
        for i in 0..(w_us * h_us) {
            let s = i * 4;
            let d = i * 3;
            rgb[d] = raw[s];
            rgb[d + 1] = raw[s + 1];
            rgb[d + 2] = raw[s + 2];
        }
        return rgb;
    }

    let mut filled = vec![false; w_us * h_us];
    for i in 0..(w_us * h_us) {
        let s = i * 4;
        if raw[s + 3] > 0 {
            let d = i * 3;
            rgb[d] = raw[s];
            rgb[d + 1] = raw[s + 1];
            rgb[d + 2] = raw[s + 2];
            filled[i] = true;
        }
    }

    // 3 dilation passes cover a 3px collar (more than enough for 2x2 chroma subsampling + 4x4 DCT).
    let mut next_rgb = rgb.clone();
    let mut next_filled = filled.clone();
    const OFFSETS: [(isize, isize); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];
    for _ in 0..3 {
        let mut any_added = false;
        for y in 0..h_us {
            let row = y * w_us;
            for x in 0..w_us {
                let idx = row + x;
                if filled[idx] {
                    continue;
                }
                let mut sr = 0u32;
                let mut sg = 0u32;
                let mut sb = 0u32;
                let mut cnt = 0u32;
                for (dx, dy) in OFFSETS {
                    let nx = x as isize + dx;
                    let ny = y as isize + dy;
                    if nx >= 0 && nx < w_us as isize && ny >= 0 && ny < h_us as isize {
                        let nidx = ny as usize * w_us + nx as usize;
                        if filled[nidx] {
                            let nd = nidx * 3;
                            sr += rgb[nd] as u32;
                            sg += rgb[nd + 1] as u32;
                            sb += rgb[nd + 2] as u32;
                            cnt += 1;
                        }
                    }
                }
                if cnt > 0 {
                    let d = idx * 3;
                    next_rgb[d] = (sr / cnt) as u8;
                    next_rgb[d + 1] = (sg / cnt) as u8;
                    next_rgb[d + 2] = (sb / cnt) as u8;
                    next_filled[idx] = true;
                    any_added = true;
                }
            }
        }
        rgb.copy_from_slice(&next_rgb);
        filled.copy_from_slice(&next_filled);
        if !any_added {
            break;
        }
    }
    rgb
}

/// Build a packed `PixelLayout::Yuv420` buffer `[Y, U, V]` where `Y` holds the raw 0..=255 alpha
/// plane verbatim (no studio-range 16..235 clipping) and `U`/`V` are neutral chroma (`128`).
fn extract_alpha_yuv420(img: &RgbaImage) -> Vec<u8> {
    let (w, h) = img.dimensions();
    let y_size = (w as usize) * (h as usize);
    let uv_size = (w as usize).div_ceil(2) * (h as usize).div_ceil(2);
    let mut yuv = vec![128u8; y_size + uv_size * 2];
    let raw = img.as_raw();
    for (i, dst) in yuv[..y_size].iter_mut().enumerate() {
        *dst = raw[i * 4 + 3];
    }
    yuv
}

/// Walk a RIFF/WEBP container and extract the exact payload of the `"VP8 "` keyframe chunk
/// (excluding any trailing RIFF even-alignment padding byte).
fn extract_vp8_bitstream(webp: &[u8]) -> Result<Vec<u8>, String> {
    if webp.len() < 20 || &webp[0..4] != b"RIFF" || &webp[8..12] != b"WEBP" {
        return Err("Internal error: invalid WebP container produced by VP8 encoder".to_string());
    }
    let mut pos = 12usize;
    while pos + 8 <= webp.len() {
        let fourcc = &webp[pos..pos + 4];
        let size = u32::from_le_bytes([
            webp[pos + 4],
            webp[pos + 5],
            webp[pos + 6],
            webp[pos + 7],
        ]) as usize;
        let payload_start = pos + 8;
        let payload_end = payload_start
            .checked_add(size)
            .ok_or_else(|| "RIFF chunk size overflow".to_string())?;
        if payload_end > webp.len() {
            return Err("Truncated RIFF chunk in VP8 output".to_string());
        }
        if fourcc == b"VP8 " {
            return Ok(webp[payload_start..payload_end].to_vec());
        }
        let pad = size & 1;
        pos = payload_end
            .checked_add(pad)
            .ok_or_else(|| "RIFF chunk offset overflow".to_string())?;
    }
    Err("Internal error: VP8 chunk not found in lossy WebP output".to_string())
}

// ---------------------------------------------------------------------------
// EBML / WebM v4 Muxer (RFC 8794 / WebM Container Guidelines)
// ---------------------------------------------------------------------------

fn mux_webm_vp8(width: u32, height: u32, has_alpha: bool, frames: &[EncodedWebmFrame]) -> Vec<u8> {
    let total_duration_ms: u64 = frames.iter().map(|f| f.duration_ms).sum();
    let default_dur_ns: u64 = frames
        .first()
        .map(|f| f.duration_ms.saturating_mul(1_000_000))
        .unwrap_or(62_500_000);

    // 1. EBML Header (0x1A45DFA3)
    let mut ebml_body = Vec::with_capacity(48);
    write_elem_uint(&mut ebml_body, 0x4286, 1); // EBMLVersion
    write_elem_uint(&mut ebml_body, 0x42F7, 1); // EBMLReadVersion
    write_elem_uint(&mut ebml_body, 0x42F2, 4); // EBMLMaxIDLength
    write_elem_uint(&mut ebml_body, 0x42F3, 8); // EBMLMaxSizeLength
    write_elem_bytes(&mut ebml_body, 0x4282, b"webm"); // DocType
    write_elem_uint(&mut ebml_body, 0x4287, 4); // DocTypeVersion (v4 for AlphaMode/BlockAdditions)
    write_elem_uint(&mut ebml_body, 0x4285, 2); // DocTypeReadVersion

    // 2. Segment -> Info (0x1549A966)
    let mut info_body = Vec::with_capacity(64);
    write_elem_uint(&mut info_body, 0x2AD7B1, 1_000_000); // TimestampScale = 1 ms
    write_elem_bytes(&mut info_body, 0x4D80, b"tokentool-rs"); // MuxingApp
    write_elem_bytes(&mut info_body, 0x5741, b"tokentool-rs"); // WritingApp
    write_elem_f64(&mut info_body, 0x4489, total_duration_ms as f64); // Duration (ticks = ms)

    // 3. Segment -> Tracks (0x1654AE6B) -> TrackEntry (0xAE)
    let mut video_body = Vec::with_capacity(24);
    write_elem_uint(&mut video_body, 0xB0, width as u64); // PixelWidth
    write_elem_uint(&mut video_body, 0xBA, height as u64); // PixelHeight
    if has_alpha {
        write_elem_uint(&mut video_body, 0x53C0, 1); // AlphaMode = 1
    }

    let mut track_entry = Vec::with_capacity(64);
    write_elem_uint(&mut track_entry, 0xD7, 1); // TrackNumber
    write_elem_uint(&mut track_entry, 0x73C5, 1); // TrackUID
    write_elem_uint(&mut track_entry, 0x83, 1); // TrackType = video
    write_elem_uint(&mut track_entry, 0x9C, 0); // FlagLacing = 0
    write_elem_bytes(&mut track_entry, 0x86, b"V_VP8"); // CodecID
    write_elem_uint(&mut track_entry, 0x23E383, default_dur_ns); // DefaultDuration
    if has_alpha {
        write_elem_uint(&mut track_entry, 0x55EE, 1); // MaxBlockAdditionID = 1
    }
    write_elem_master(&mut track_entry, 0xE0, &video_body); // Video

    let mut tracks_body = Vec::with_capacity(track_entry.len() + 8);
    write_elem_master(&mut tracks_body, 0xAE, &track_entry); // TrackEntry

    // 4. Segment -> Clusters (0x1F43B675)
    let est_payload: usize = frames
        .iter()
        .map(|f| f.color_vp8.len() + f.alpha_vp8.as_ref().map_or(0, Vec::len) + 48)
        .sum();
    let mut segment_body = Vec::with_capacity(info_body.len() + tracks_body.len() + est_payload + 128);
    write_elem_master(&mut segment_body, 0x1549A966, &info_body);
    write_elem_master(&mut segment_body, 0x1654AE6B, &tracks_body);

    let mut cur_ts_ms: u64 = 0;
    let mut cluster_start_ms: u64 = 0;
    let mut cluster_body = Vec::new();
    let mut cluster_open = false;

    for frame in frames {
        if !cluster_open || cur_ts_ms.saturating_sub(cluster_start_ms) > MAX_CLUSTER_SPAN_MS {
            if cluster_open {
                write_elem_master(&mut segment_body, 0x1F43B675, &cluster_body);
                cluster_body.clear();
            }
            cluster_start_ms = cur_ts_ms;
            write_elem_uint(&mut cluster_body, 0xE7, cluster_start_ms); // Cluster Timestamp
            cluster_open = true;
        }

        let rel_ts = (cur_ts_ms - cluster_start_ms) as i16;
        let rel_be = rel_ts.to_be_bytes();

        if let Some(ref alpha_vp8) = frame.alpha_vp8 {
            // BlockGroup (0xA0) with Block (0xA1), BlockDuration (0x9B), BlockAdditions (0x75A1)
            let mut block_payload = Vec::with_capacity(4 + frame.color_vp8.len());
            block_payload.push(0x81); // TrackNumber VINT = 1
            block_payload.extend_from_slice(&rel_be);
            block_payload.push(0x00); // Flags (no lacing; keyframe signaled by no ReferenceBlock)
            block_payload.extend_from_slice(&frame.color_vp8);

            let mut block_more = Vec::with_capacity(16 + alpha_vp8.len());
            write_elem_uint(&mut block_more, 0xEE, 1); // BlockAddID = 1
            write_elem_bytes(&mut block_more, 0xA5, alpha_vp8); // BlockAdditional

            let mut block_additions = Vec::with_capacity(8 + block_more.len());
            write_elem_master(&mut block_additions, 0xA6, &block_more); // BlockMore

            let mut block_group =
                Vec::with_capacity(block_payload.len() + block_additions.len() + 24);
            write_elem_bytes(&mut block_group, 0xA1, &block_payload); // Block
            write_elem_uint(&mut block_group, 0x9B, frame.duration_ms); // BlockDuration
            write_elem_master(&mut block_group, 0x75A1, &block_additions); // BlockAdditions

            write_elem_master(&mut cluster_body, 0xA0, &block_group); // BlockGroup
        } else {
            // SimpleBlock (0xA3) for opaque frames (keyframe flag = 0x80)
            let mut simple = Vec::with_capacity(4 + frame.color_vp8.len());
            simple.push(0x81); // TrackNumber VINT = 1
            simple.extend_from_slice(&rel_be);
            simple.push(0x80); // Keyframe flag
            simple.extend_from_slice(&frame.color_vp8);
            write_elem_bytes(&mut cluster_body, 0xA3, &simple);
        }

        cur_ts_ms = cur_ts_ms.saturating_add(frame.duration_ms);
    }

    if cluster_open {
        write_elem_master(&mut segment_body, 0x1F43B675, &cluster_body);
    }

    let mut out = Vec::with_capacity(ebml_body.len() + segment_body.len() + 24);
    write_elem_master(&mut out, 0x1A45DFA3, &ebml_body);
    write_elem_master(&mut out, 0x18538067, &segment_body);
    out
}

fn write_ebml_id(out: &mut Vec<u8>, id: u32) {
    if id <= 0xFF {
        out.push(id as u8);
    } else if id <= 0xFFFF {
        out.extend_from_slice(&(id as u16).to_be_bytes());
    } else if id <= 0xFF_FFFF {
        out.push((id >> 16) as u8);
        out.push((id >> 8) as u8);
        out.push(id as u8);
    } else {
        out.extend_from_slice(&id.to_be_bytes());
    }
}

/// Write an EBML VINT data size, strictly avoiding the all-ones "unknown size" sentinel at each width.
fn write_ebml_size(out: &mut Vec<u8>, size: u64) {
    if size < (1u64 << 7) - 1 {
        out.push(0x80 | (size as u8));
    } else if size < (1u64 << 14) - 1 {
        let v = 0x4000u16 | (size as u16);
        out.extend_from_slice(&v.to_be_bytes());
    } else if size < (1u64 << 21) - 1 {
        let v = 0x20_0000u32 | (size as u32);
        out.push((v >> 16) as u8);
        out.push((v >> 8) as u8);
        out.push(v as u8);
    } else if size < (1u64 << 28) - 1 {
        let v = 0x1000_0000u32 | (size as u32);
        out.extend_from_slice(&v.to_be_bytes());
    } else {
        // 8-byte VINT covers up to 2^56 - 2 bytes.
        let v = 0x0100_0000_0000_0000u64 | (size & 0x00FF_FFFF_FFFF_FFFF);
        out.extend_from_slice(&v.to_be_bytes());
    }
}

fn write_elem_master(out: &mut Vec<u8>, id: u32, body: &[u8]) {
    write_ebml_id(out, id);
    write_ebml_size(out, body.len() as u64);
    out.extend_from_slice(body);
}

fn write_elem_bytes(out: &mut Vec<u8>, id: u32, data: &[u8]) {
    write_ebml_id(out, id);
    write_ebml_size(out, data.len() as u64);
    out.extend_from_slice(data);
}

fn write_elem_uint(out: &mut Vec<u8>, id: u32, val: u64) {
    let be = val.to_be_bytes();
    let first_nz = be.iter().position(|&b| b != 0).unwrap_or(7);
    let slice = &be[first_nz..];
    write_ebml_id(out, id);
    write_ebml_size(out, slice.len() as u64);
    out.extend_from_slice(slice);
}

fn write_elem_f64(out: &mut Vec<u8>, id: u32, val: f64) {
    let bytes = val.to_be_bytes();
    write_ebml_id(out, id);
    write_ebml_size(out, 8);
    out.extend_from_slice(&bytes);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ebml_size_avoids_all_ones_sentinels() {
        let mut buf = Vec::new();
        write_ebml_size(&mut buf, 126);
        assert_eq!(buf, vec![0xFE]); // max 1-byte size (0xFF is unknown-size sentinel)

        buf.clear();
        write_ebml_size(&mut buf, 127);
        assert_eq!(buf, vec![0x40, 0x7F]); // must promote to 2-byte VINT

        buf.clear();
        write_ebml_size(&mut buf, 16382);
        assert_eq!(buf, vec![0x7F, 0xFE]);

        buf.clear();
        write_ebml_size(&mut buf, 16383);
        assert_eq!(buf, vec![0x20, 0x3F, 0xFF]); // must promote to 3-byte VINT
    }

    #[test]
    fn odd_dimensions_pad_to_even_with_transparent_edge() {
        let img = RgbaImage::from_pixel(63, 65, Rgba([100, 150, 200, 255]));
        let frames = vec![(img.clone(), 60), (img, 60)];
        let webm = encode_animated_webm_with_quality(&frames, 80).expect("encode odd-dim webm");
        assert!(webm.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]));
        // Encoded width=64 (0xB0 0x81 0x40), height=66 (0xBA 0x81 0x42), AlphaMode=1 (0x53 0xC0 0x81 0x01)
        assert!(webm.windows(3).any(|w| w == [0xB0, 0x81, 0x40]));
        assert!(webm.windows(3).any(|w| w == [0xBA, 0x81, 0x42]));
        assert!(webm.windows(4).any(|w| w == [0x53, 0xC0, 0x81, 0x01]));
    }

    #[test]
    fn opaque_frames_use_simple_block_without_alpha_mode() {
        let img = RgbaImage::from_pixel(64, 64, Rgba([40, 90, 200, 255]));
        let frames = vec![(img.clone(), 50), (img, 50)];
        let webm = encode_animated_webm_with_quality(&frames, 80).expect("encode opaque webm");
        assert!(webm.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]));
        assert!(webm.windows(5).any(|w| w == b"V_VP8"));
        // AlphaMode element 0x53C0 should NOT be present when all pixels are opaque & even
        assert!(!webm.windows(4).any(|w| w == [0x53, 0xC0, 0x81, 0x01]));
    }

    #[test]
    fn edge_color_bleed_fills_collar_and_keeps_far_transparent_zero() {
        let mut img = RgbaImage::from_pixel(16, 16, Rgba([0, 0, 0, 0]));
        img.put_pixel(8, 8, Rgba([220, 60, 40, 255]));
        let rgb = extract_bleed_rgb(&img, true);
        // Immediate neighbor (7,8) should bleed the opaque pixel color
        let n_idx = (8 * 16 + 7) * 3;
        assert_eq!(&rgb[n_idx..n_idx + 3], &[220, 60, 40]);
        // Distant corner (0,0) remains (0,0,0)
        assert_eq!(&rgb[0..3], &[0, 0, 0]);
    }

    #[test]
    fn long_animation_splits_into_multiple_clusters() {
        let img = RgbaImage::from_pixel(32, 32, Rgba([10, 20, 30, 180]));
        // 4 frames * 12_000 ms = 48_000 ms > MAX_CLUSTER_SPAN_MS (30_000 ms) -> >= 2 clusters
        let frames = vec![
            (img.clone(), 12_000),
            (img.clone(), 12_000),
            (img.clone(), 12_000),
            (img, 12_000),
        ];
        let webm = encode_animated_webm_with_quality(&frames, 75).expect("encode long webm");
        let cluster_count = webm
            .windows(4)
            .filter(|w| *w == [0x1F, 0x43, 0xB6, 0x75])
            .count();
        assert!(
            cluster_count >= 2,
            "Expected >= 2 WebM clusters for 48s animation, got {cluster_count}"
        );
    }
}
