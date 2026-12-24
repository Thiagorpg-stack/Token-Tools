use crate::model::{LoadedOverlay, OverlaySourceFormat, THUMB_SIZE};
use image::{imageops::FilterType, GrayImage, Luma, Rgba, RgbaImage};
use md5::{Digest, Md5};
use psd::Psd;
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

pub const SUPPORTED_OVERLAY_EXTENSIONS: &[&str] = &["psd", "png", "gif", "jpg", "jpeg", "jfif", "bmp"];
pub const SUPPORTED_RASTER_EXTENSIONS: &[&str] = &["png", "gif", "jpg", "jpeg", "jfif", "bmp", "webp", "tif", "tiff"];

/// Fixed magenta tolerance in 0..=255 integer channel space (fixing Java v2.2.1's 0..1 float bug).
pub const MAGENTA_COLOR_THRESHOLD: i16 = 2;

#[derive(Debug, Error)]
pub enum OverlayError {
    #[error("I/O error reading overlay {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("Unsupported overlay format: {0}")]
    UnsupportedFormat(PathBuf),
    #[error("PSD decode error for {path}: {message}")]
    PsdDecode { path: PathBuf, message: String },
    #[error("Image decode error for {path}: {source}")]
    ImageDecode {
        path: PathBuf,
        #[source]
        source: image::ImageError,
    },
}

pub fn is_supported_overlay_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| SUPPORTED_OVERLAY_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// Open any raster image (including `.jfif` or misnamed files) using magic-byte format detection.
pub fn open_rgba_image(path: &Path) -> Result<RgbaImage, String> {
    let reader = image::ImageReader::open(path)
        .map_err(|e| format!("Failed opening {}: {e}", path.display()))?
        .with_guessed_format()
        .map_err(|e| format!("Failed detecting image format for {}: {e}", path.display()))?;
    let dyn_img = reader
        .decode()
        .map_err(|e| format!("Failed decoding {}: {e}", path.display()))?;
    Ok(dyn_img.to_rgba8())
}

pub fn is_psd_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("psd"))
        .unwrap_or(false)
}

pub fn file_type_label(path: &Path) -> String {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "psd" {
        "Adobe Photoshop Image".to_string()
    } else if ext.is_empty() {
        "Image File".to_string()
    } else {
        format!("{} File", ext.to_ascii_uppercase())
    }
}

/// Checks if a pixel is magenta chroma-key (`#FF00FF` within `threshold` in 0..=255 space).
/// Fixes TokenTool v2.2.1's `isMagenta` bug where `COLOR_THRESHOLD = 1` was applied to `[0.0, 1.0]` floats.
#[inline]
pub fn is_magenta_rgba(px: Rgba<u8>, threshold: i16) -> bool {
    if px[3] == 0 {
        return false;
    }
    let r = px[0] as i16;
    let g = px[1] as i16;
    let b = px[2] as i16;
    if r == 255 && g == 0 && b == 255 {
        return true;
    }
    // High red & blue, very low green, matching original chroma-key intent cleanly.
    if (r - b).abs() > threshold {
        return false;
    }
    r >= 255 - threshold && b >= 255 - threshold && g <= threshold
}

/// Load a PSD or raster overlay into its `(overlay_rgba, mask_alpha)` planes.
pub fn load_overlay(path: &Path) -> Result<LoadedOverlay, OverlayError> {
    let bytes = fs::read(path).map_err(|source| OverlayError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Overlay")
        .to_string();
    let label = file_type_label(path);

    if is_psd_path(path) {
        load_psd_overlay_bytes(&bytes, path, name, label)
    } else if is_supported_overlay_path(path) {
        load_raster_overlay_bytes(&bytes, path, name, label)
    } else {
        Err(OverlayError::UnsupportedFormat(path.to_path_buf()))
    }
}

pub fn load_psd_overlay_bytes(
    bytes: &[u8],
    path: &Path,
    name: String,
    file_type_label: String,
) -> Result<LoadedOverlay, OverlayError> {
    // Fast, exact Adobe-spec 8-bit RGB PSD layer decoder that properly clips out-of-bounds
    // layers (e.g., `Chain Link, Blue.psd` 131x131 on 128x128, `Leaves, Large.psd` y=1..576
    // on 575x575) and empty 0x0 layers (e.g., `Blank.psd`), keeping native PSD file layer order:
    //   file layer[0] = Mask layer (opaque = cut out, alpha == 0 = keep interior)
    //   file layer[1] = Overlay frame/base artwork
    if let Some((w, h, layers)) = decode_psd_8bit_rgb_layers(bytes) {
        let mut mask_alpha = GrayImage::from_pixel(w, h, Luma([0u8]));
        let overlay_rgba = if layers.len() >= 2 {
            for y in 0..h {
                for x in 0..w {
                    mask_alpha.put_pixel(x, y, Luma([layers[0].get_pixel(x, y)[3]]));
                }
            }
            layers[1].clone()
        } else if layers.len() == 1 {
            layers[0].clone()
        } else {
            return load_psd_overlay_fallback(bytes, path, name, file_type_label);
        };
        return Ok(LoadedOverlay {
            overlay_rgba,
            mask_alpha,
            source_format: OverlaySourceFormat::Psd,
            native_width: w,
            native_height: h,
            name,
            file_type_label,
        });
    }

    load_psd_overlay_fallback(bytes, path, name, file_type_label)
}

fn load_psd_overlay_fallback(
    bytes: &[u8],
    path: &Path,
    name: String,
    file_type_label: String,
) -> Result<LoadedOverlay, OverlayError> {
    let psd = Psd::from_bytes(bytes).map_err(|e| OverlayError::PsdDecode {
        path: path.to_path_buf(),
        message: format!("{e:?}"),
    })?;

    let w = psd.width();
    let h = psd.height();
    let layers = psd.layers();

    // Note: `psd` crate reverses file layer order into top-to-bottom order,
    // so bottom-most file layer[0] (mask) is `layers[len - 1]`, and overlay layer[1] is `layers[len - 2]`.
    let mut mask_alpha = GrayImage::from_pixel(w, h, Luma([0u8]));
    let overlay_rgba = if layers.len() >= 2 {
        let mask_layer_rgba = layers[layers.len() - 1].rgba();
        if mask_layer_rgba.len() == (w as usize) * (h as usize) * 4 {
            for (i, chunk) in mask_layer_rgba.chunks_exact(4).enumerate() {
                let x = (i as u32) % w;
                let y = (i as u32) / w;
                mask_alpha.put_pixel(x, y, Luma([chunk[3]]));
            }
        }
        let ov_layer_rgba = layers[layers.len() - 2].rgba();
        RgbaImage::from_raw(w, h, ov_layer_rgba).ok_or_else(|| OverlayError::PsdDecode {
            path: path.to_path_buf(),
            message: "Invalid RGBA buffer size for PSD overlay layer".to_string(),
        })?
    } else if layers.len() == 1 {
        let ov_layer_rgba = layers[0].rgba();
        RgbaImage::from_raw(w, h, ov_layer_rgba).ok_or_else(|| OverlayError::PsdDecode {
            path: path.to_path_buf(),
            message: "Invalid RGBA buffer size for single-layer PSD".to_string(),
        })?
    } else {
        let flat = psd.rgba();
        RgbaImage::from_raw(w, h, flat).ok_or_else(|| OverlayError::PsdDecode {
            path: path.to_path_buf(),
            message: "Invalid RGBA buffer size for flattened PSD".to_string(),
        })?
    };

    Ok(LoadedOverlay {
        overlay_rgba,
        mask_alpha,
        source_format: OverlaySourceFormat::Psd,
        native_width: w,
        native_height: h,
        name,
        file_type_label,
    })
}

/// Exact Adobe-spec 8-bit RGB PSD layer decoder (Raw + PackBits RLE), preserving native
/// bottom-to-top PSD file order and strictly clipping layer rectangles to `(0..w, 0..h)`.
fn decode_psd_8bit_rgb_layers(bytes: &[u8]) -> Option<(u32, u32, Vec<RgbaImage>)> {
    if bytes.len() < 26 || &bytes[0..4] != b"8BPS" {
        return None;
    }
    let version = read_u16_be(bytes, 4)?;
    if version != 1 {
        return None;
    }
    let height = read_u32_be(bytes, 14)?;
    let width = read_u32_be(bytes, 18)?;
    let depth = read_u16_be(bytes, 22)?;
    let color_mode = read_u16_be(bytes, 24)?;
    // Handle 8-bit RGB PSDs directly; delegate exotic bit depths/modes to `psd` fallback.
    if depth != 8 || color_mode != 3 || width == 0 || height == 0 {
        return None;
    }

    let mut off = 26usize;
    let color_mode_len = read_u32_be(bytes, off)? as usize;
    off = off.checked_add(4)?.checked_add(color_mode_len)?;
    let image_res_len = read_u32_be(bytes, off)? as usize;
    off = off.checked_add(4)?.checked_add(image_res_len)?;
    let layer_mask_len = read_u32_be(bytes, off)? as usize;
    off = off.checked_add(4)?;
    if layer_mask_len == 0 {
        return None;
    }
    let layer_info_len = read_u32_be(bytes, off)? as usize;
    off = off.checked_add(4)?;
    if layer_info_len == 0 {
        return None;
    }
    let raw_count = read_i16_be(bytes, off)?;
    off = off.checked_add(2)?;
    let layer_count = raw_count.unsigned_abs() as usize;
    if layer_count == 0 {
        return None;
    }

    struct RawLayerMeta {
        top: i32,
        left: i32,
        bottom: i32,
        right: i32,
        opacity: u8,
        channels: Vec<(i16, usize)>,
    }

    let mut metas = Vec::with_capacity(layer_count);
    for _ in 0..layer_count {
        let top = read_i32_be(bytes, off)?;
        let left = read_i32_be(bytes, off + 4)?;
        let bottom = read_i32_be(bytes, off + 8)?;
        let right = read_i32_be(bytes, off + 12)?;
        let nch = read_u16_be(bytes, off + 16)? as usize;
        off = off.checked_add(18)?;

        let mut channels = Vec::with_capacity(nch);
        for _ in 0..nch {
            let cid = read_i16_be(bytes, off)?;
            let clen = read_u32_be(bytes, off + 2)? as usize;
            off = off.checked_add(6)?;
            channels.push((cid, clen));
        }

        // 4 blend sig + 4 blend key + 1 opacity + 1 clipping + 1 flags + 1 filler + 4 extra_len
        if off + 16 > bytes.len() {
            return None;
        }
        let opacity = bytes[off + 8];
        let extra_len = read_u32_be(bytes, off + 12)? as usize;
        off = off.checked_add(16)?.checked_add(extra_len)?;
        if off > bytes.len() {
            return None;
        }

        metas.push(RawLayerMeta {
            top,
            left,
            bottom,
            right,
            opacity,
            channels,
        });
    }

    let mut images = Vec::with_capacity(layer_count);
    for meta in metas {
        let lw = (meta.right - meta.left).max(0) as usize;
        let lh = (meta.bottom - meta.top).max(0) as usize;
        let pixel_count = lw.checked_mul(lh)?;

        let mut ch_r: Option<Vec<u8>> = None;
        let mut ch_g: Option<Vec<u8>> = None;
        let mut ch_b: Option<Vec<u8>> = None;
        let mut ch_a: Option<Vec<u8>> = None;

        for (cid, clen) in meta.channels {
            let end = off.checked_add(clen)?;
            if end > bytes.len() {
                return None;
            }
            let cdata = &bytes[off..end];
            off = end;

            if pixel_count == 0 || clen < 2 {
                continue;
            }
            if !matches!(cid, -1 | 0 | 1 | 2) {
                continue;
            }

            let compression = read_u16_be(cdata, 0)?;
            let decoded = match compression {
                0 => {
                    let payload = &cdata[2..];
                    if payload.len() < pixel_count {
                        return None;
                    }
                    payload[..pixel_count].to_vec()
                }
                1 => {
                    // Per-row PackBits RLE: `lh` big-endian u16 row byte counts followed by row streams.
                    let table_end = 2usize.checked_add(lh.checked_mul(2)?)?;
                    if table_end > cdata.len() {
                        return None;
                    }
                    let mut out = Vec::with_capacity(pixel_count);
                    let mut roff = table_end;
                    for row in 0..lh {
                        let rlen = read_u16_be(cdata, 2 + row * 2)? as usize;
                        let rend = roff.checked_add(rlen)?;
                        if rend > cdata.len() {
                            return None;
                        }
                        let row_start = out.len();
                        decode_packbits_row(&cdata[roff..rend], lw, &mut out);
                        if out.len() < row_start + lw {
                            out.resize(row_start + lw, 0);
                        } else if out.len() > row_start + lw {
                            out.truncate(row_start + lw);
                        }
                        roff = rend;
                    }
                    out
                }
                _ => return None, // Let `psd` crate fallback handle ZIP or other codecs
            };

            match cid {
                0 => ch_r = Some(decoded),
                1 => ch_g = Some(decoded),
                2 => ch_b = Some(decoded),
                -1 => ch_a = Some(decoded),
                _ => {}
            }
        }

        let mut img = RgbaImage::from_pixel(width, height, Rgba([0, 0, 0, 0]));
        if pixel_count > 0 {
            let op_scale = meta.opacity as f32 / 255.0;
            for ly in 0..lh {
                let cy = meta.top + ly as i32;
                if cy < 0 || cy >= height as i32 {
                    continue;
                }
                for lx in 0..lw {
                    let cx = meta.left + lx as i32;
                    if cx < 0 || cx >= width as i32 {
                        continue;
                    }
                    let idx = ly * lw + lx;
                    let r = ch_r.as_ref().map(|v| v[idx]).unwrap_or(0);
                    let g = ch_g.as_ref().map(|v| v[idx]).unwrap_or(0);
                    let b = ch_b.as_ref().map(|v| v[idx]).unwrap_or(0);
                    let raw_a = ch_a.as_ref().map(|v| v[idx]).unwrap_or(255);
                    let a = if meta.opacity == 255 {
                        raw_a
                    } else {
                        ((raw_a as f32) * op_scale).round().clamp(0.0, 255.0) as u8
                    };
                    img.put_pixel(cx as u32, cy as u32, Rgba([r, g, b, a]));
                }
            }
        }
        images.push(img);
    }

    Some((width, height, images))
}

fn decode_packbits_row(src: &[u8], expected_len: usize, out: &mut Vec<u8>) {
    let mut i = 0usize;
    let target = out.len() + expected_len;
    while i < src.len() && out.len() < target {
        let header = src[i] as i8;
        i += 1;
        if header >= 0 {
            let count = (header as usize) + 1;
            let end = (i + count).min(src.len());
            out.extend_from_slice(&src[i..end]);
            i = end;
        } else if header != -128 {
            let count = (-(header as i16) + 1) as usize;
            if i < src.len() {
                let val = src[i];
                i += 1;
                let avail = target.saturating_sub(out.len()).min(count);
                out.resize(out.len() + avail, val);
            }
        }
    }
}

#[inline]
fn read_u16_be(b: &[u8], off: usize) -> Option<u16> {
    let s = b.get(off..off + 2)?;
    Some(u16::from_be_bytes([s[0], s[1]]))
}

#[inline]
fn read_i16_be(b: &[u8], off: usize) -> Option<i16> {
    let s = b.get(off..off + 2)?;
    Some(i16::from_be_bytes([s[0], s[1]]))
}

#[inline]
fn read_u32_be(b: &[u8], off: usize) -> Option<u32> {
    let s = b.get(off..off + 4)?;
    Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

#[inline]
fn read_i32_be(b: &[u8], off: usize) -> Option<i32> {
    let s = b.get(off..off + 4)?;
    Some(i32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

pub fn load_raster_overlay_bytes(
    bytes: &[u8],
    path: &Path,
    name: String,
    file_type_label: String,
) -> Result<LoadedOverlay, OverlayError> {
    let img = image::load_from_memory(bytes)
        .map_err(|source| OverlayError::ImageDecode {
            path: path.to_path_buf(),
            source,
        })?
        .to_rgba8();
    let (w, h) = img.dimensions();

    let mut overlay_rgba = RgbaImage::new(w, h);
    let mut mask_alpha = GrayImage::from_pixel(w, h, Luma([0u8]));

    for y in 0..h {
        for x in 0..w {
            let px = *img.get_pixel(x, y);
            if is_magenta_rgba(px, MAGENTA_COLOR_THRESHOLD) {
                // Magenta pixels are transparent in overlay and opaque (clip-out) in mask
                overlay_rgba.put_pixel(x, y, Rgba([0, 0, 0, 0]));
                mask_alpha.put_pixel(x, y, Luma([255]));
            } else {
                overlay_rgba.put_pixel(x, y, px);
                mask_alpha.put_pixel(x, y, Luma([0]));
            }
        }
    }

    Ok(LoadedOverlay {
        overlay_rgba,
        mask_alpha,
        source_format: OverlaySourceFormat::Raster,
        native_width: w,
        native_height: h,
        name,
        file_type_label,
    })
}

/// Generate a 100px-wide aspect-preserving thumbnail for an overlay.
pub fn load_overlay_thumbnail(path: &Path, max_width: u32) -> Result<RgbaImage, OverlayError> {
    let loaded = load_overlay(path)?;
    Ok(resize_thumb(&loaded.overlay_rgba, max_width))
}

pub fn resize_thumb(img: &RgbaImage, max_width: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 || w <= max_width {
        return img.clone();
    }
    let target_w = max_width.max(1);
    let target_h = ((h as f64) * (target_w as f64 / w as f64)).round().max(1.0) as u32;
    image::imageops::resize(img, target_w, target_h, FilterType::Triangle)
}

/// Persistent disk thumbnail cache (fixes Java v2.2.1's slow synchronous re-decoding on every startup).
pub struct OverlayThumbCache {
    cache_dir: PathBuf,
}

impl OverlayThumbCache {
    pub fn new(cache_dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&cache_dir);
        Self { cache_dir }
    }

    fn cache_key(path: &Path) -> Option<String> {
        let meta = fs::metadata(path).ok()?;
        let len = meta.len();
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut hasher = Md5::new();
        hasher.update(path.to_string_lossy().as_bytes());
        hasher.update(len.to_le_bytes());
        hasher.update(mtime.to_le_bytes());
        Some(hex::encode(hasher.finalize()))
    }

    pub fn get_or_generate(&self, path: &Path) -> Result<RgbaImage, OverlayError> {
        if let Some(key) = Self::cache_key(path) {
            let cached = self.cache_dir.join(format!("{key}.png"));
            if cached.is_file() {
                if let Ok(img) = image::open(&cached) {
                    return Ok(img.to_rgba8());
                }
            }
            let thumb = load_overlay_thumbnail(path, THUMB_SIZE)?;
            let _ = thumb.save(&cached);
            return Ok(thumb);
        }
        load_overlay_thumbnail(path, THUMB_SIZE)
    }
}
