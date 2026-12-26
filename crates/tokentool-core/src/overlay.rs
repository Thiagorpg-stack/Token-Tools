use crate::model::{LoadedOverlay, OverlaySourceFormat, THUMB_SIZE};
use image::{imageops::FilterType, GrayImage, Luma, Rgba, RgbaImage};
use md5::{Digest, Md5};
use psd::Psd;
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

pub const SUPPORTED_OVERLAY_EXTENSIONS: &[&str] = &["psd", "png", "webp", "gif", "jpg", "jpeg", "jfif", "bmp"];
pub const SUPPORTED_RASTER_EXTENSIONS: &[&str] = &["png", "gif", "jpg", "jpeg", "jfif", "bmp", "webp", "tif", "tiff"];

/// Hard safety caps preventing decompression/allocation OOM bombs on untrusted inputs.
pub const MAX_IMAGE_DIM: u32 = 16_384;
pub const MAX_IMAGE_PIXELS: u64 = 64_000_000;
pub const MAX_DECODE_ALLOC_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_OVERLAY_FILE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_PSD_LAYERS: usize = 512;

pub fn safe_image_limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_DIM);
    limits.max_image_height = Some(MAX_IMAGE_DIM);
    limits.max_alloc = Some(MAX_DECODE_ALLOC_BYTES);
    limits
}

/// Read a file with a strict upper bound checked both via metadata and streaming `.take()`.
pub fn read_file_bounded(path: &Path, max_bytes: u64) -> Result<Vec<u8>, OverlayError> {
    use std::io::Read;
    let file = fs::File::open(path).map_err(|source| OverlayError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let meta = file.metadata().map_err(|source| OverlayError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    if meta.len() > max_bytes {
        return Err(OverlayError::Io {
            path: path.to_path_buf(),
            source: std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("File size {} exceeds safety limit ({max_bytes} bytes)", meta.len()),
            ),
        });
    }
    let cap = meta.len().min(16 * 1024 * 1024) as usize;
    let mut buf = Vec::with_capacity(cap);
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|source| OverlayError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    if (buf.len() as u64) > max_bytes {
        return Err(OverlayError::Io {
            path: path.to_path_buf(),
            source: std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("File exceeded safety limit ({max_bytes} bytes)"),
            ),
        });
    }
    Ok(buf)
}

/// Write `bytes` atomically to `path` via a unique sibling temporary file + rename/replace.
pub fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    if !parent.as_os_str().is_empty() && parent != Path::new(".") {
        fs::create_dir_all(parent)?;
    }
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let base = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let tmp_path = parent.join(format!(".{base}.{pid}.{seq}.tmp"));

    let write_res = (|| -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        f.write_all(bytes)?;
        let _ = f.sync_all();
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }

    match fs::rename(&tmp_path, path) {
        Ok(()) => Ok(()),
        Err(first_err) => {
            // Windows does not always allow overwriting an existing file with plain MoveFile;
            // use a short retry loop + safe backup swap without deleting the destination first.
            #[cfg(windows)]
            {
                let bak_path = parent.join(format!(".{base}.{pid}.{seq}.bak"));
                let _ = fs::remove_file(&bak_path);
                if path.exists() && fs::rename(path, &bak_path).is_ok() {
                    match fs::rename(&tmp_path, path) {
                        Ok(()) => {
                            let _ = fs::remove_file(&bak_path);
                            return Ok(());
                        }
                        Err(e) => {
                            let _ = fs::rename(&bak_path, path);
                            let _ = fs::remove_file(&tmp_path);
                            return Err(e);
                        }
                    }
                }
            }
            let _ = fs::remove_file(&tmp_path);
            Err(first_err)
        }
    }
}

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
    let mut reader = image::ImageReader::open(path)
        .map_err(|e| format!("Failed opening {}: {e}", path.display()))?
        .with_guessed_format()
        .map_err(|e| format!("Failed detecting image format for {}: {e}", path.display()))?;
    reader.limits(safe_image_limits());
    let (w, h) = reader
        .into_dimensions()
        .map_err(|e| format!("Failed reading image dimensions for {}: {e}", path.display()))?;
    if w == 0 || h == 0 || w > MAX_IMAGE_DIM || h > MAX_IMAGE_DIM || (w as u64) * (h as u64) > MAX_IMAGE_PIXELS {
        return Err(format!(
            "Image dimensions {w}x{h} exceed safety limit ({MAX_IMAGE_DIM}px / {MAX_IMAGE_PIXELS} pixels)"
        ));
    }
    let mut reader = image::ImageReader::open(path)
        .map_err(|e| format!("Failed opening {}: {e}", path.display()))?
        .with_guessed_format()
        .map_err(|e| format!("Failed detecting image format for {}: {e}", path.display()))?;
    reader.limits(safe_image_limits());
    let dyn_img = reader
        .decode()
        .map_err(|e| format!("Failed decoding {}: {e}", path.display()))?;
    Ok(dyn_img.to_rgba8())
}

/// Decode any raster image from raw bytes using magic-byte format detection (WASM & desktop).
pub fn decode_rgba_from_bytes(bytes: &[u8]) -> Result<RgbaImage, String> {
    let mut dim_reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("Failed detecting image format: {e}"))?;
    dim_reader.limits(safe_image_limits());
    let (w, h) = dim_reader
        .into_dimensions()
        .map_err(|e| format!("Failed reading image dimensions: {e}"))?;
    if w == 0 || h == 0 || w > MAX_IMAGE_DIM || h > MAX_IMAGE_DIM || (w as u64) * (h as u64) > MAX_IMAGE_PIXELS {
        return Err(format!(
            "Image dimensions {w}x{h} exceed safety limit ({MAX_IMAGE_DIM}px / {MAX_IMAGE_PIXELS} pixels)"
        ));
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("Failed detecting image format: {e}"))?;
    reader.limits(safe_image_limits());
    let dyn_img = reader
        .decode()
        .map_err(|e| format!("Failed decoding image bytes: {e}"))?;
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

/// Load a PSD or raster overlay from raw in-memory bytes (for WebAssembly & memory catalogs).
pub fn load_overlay_from_bytes(
    name: &str,
    ext: &str,
    bytes: &[u8],
) -> Result<LoadedOverlay, OverlayError> {
    let clean_ext = ext.trim_start_matches('.').to_ascii_lowercase();
    let fake_path = PathBuf::from(format!("{name}.{clean_ext}"));
    let label = file_type_label(&fake_path);
    let is_psd = clean_ext == "psd" || (bytes.len() >= 4 && &bytes[0..4] == b"8BPS");
    if is_psd {
        load_psd_overlay_bytes(bytes, &fake_path, name.to_string(), label)
    } else {
        load_raster_overlay_bytes(bytes, &fake_path, name.to_string(), label)
    }
}

/// Load a PSD or raster overlay into its `(overlay_rgba, mask_alpha)` planes.
pub fn load_overlay(path: &Path) -> Result<LoadedOverlay, OverlayError> {
    let bytes = read_file_bounded(path, MAX_OVERLAY_FILE_BYTES)?;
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
    match decode_psd_8bit_rgb_layers(bytes, path)? {
        Some((w, h, layers)) => {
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
        None => load_psd_overlay_fallback(bytes, path, name, file_type_label),
    }
}

fn load_psd_overlay_fallback(
    bytes: &[u8],
    path: &Path,
    name: String,
    file_type_label: String,
) -> Result<LoadedOverlay, OverlayError> {
    // Pre-validate PSD header dimensions BEFORE delegating to `psd` crate to block OOM bombs.
    if bytes.len() < 26 || &bytes[0..4] != b"8BPS" {
        return Err(OverlayError::PsdDecode {
            path: path.to_path_buf(),
            message: "Invalid PSD signature".to_string(),
        });
    }
    let hdr_h = read_u32_be(bytes, 14).unwrap_or(0);
    let hdr_w = read_u32_be(bytes, 18).unwrap_or(0);
    if hdr_w == 0
        || hdr_h == 0
        || hdr_w > MAX_IMAGE_DIM
        || hdr_h > MAX_IMAGE_DIM
        || (hdr_w as u64).saturating_mul(hdr_h as u64) > MAX_IMAGE_PIXELS
    {
        return Err(OverlayError::PsdDecode {
            path: path.to_path_buf(),
            message: format!("PSD dimensions {hdr_w}x{hdr_h} exceed safety limit"),
        });
    }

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
            for (i, chunk) in mask_layer_rgba.as_chunks::<4>().0.iter().enumerate() {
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
/// Returns `Ok(None)` only for unsupported modes/bit-depths/ZIP codecs that may safely fall back;
/// returns `Err(...)` immediately on safety limit violations or truncated/malformed structures so
/// the fallback parser can never bypass limits.
fn decode_psd_8bit_rgb_layers(
    bytes: &[u8],
    path: &Path,
) -> Result<Option<(u32, u32, Vec<RgbaImage>)>, OverlayError> {
    let psd_err = |msg: String| OverlayError::PsdDecode {
        path: path.to_path_buf(),
        message: msg,
    };
    if bytes.len() < 26 || &bytes[0..4] != b"8BPS" {
        return Err(psd_err("Invalid PSD signature".to_string()));
    }
    let version = read_u16_be(bytes, 4).ok_or_else(|| psd_err("Truncated PSD version".into()))?;
    if version != 1 {
        return Ok(None);
    }
    let height = read_u32_be(bytes, 14).ok_or_else(|| psd_err("Truncated PSD height".into()))?;
    let width = read_u32_be(bytes, 18).ok_or_else(|| psd_err("Truncated PSD width".into()))?;
    let depth = read_u16_be(bytes, 22).ok_or_else(|| psd_err("Truncated PSD depth".into()))?;
    let color_mode =
        read_u16_be(bytes, 24).ok_or_else(|| psd_err("Truncated PSD color mode".into()))?;
    if width == 0
        || height == 0
        || width > MAX_IMAGE_DIM
        || height > MAX_IMAGE_DIM
        || (width as u64).saturating_mul(height as u64) > MAX_IMAGE_PIXELS
    {
        return Err(psd_err(format!("PSD dimensions {width}x{height} exceed safety limit")));
    }
    // Handle 8-bit RGB PSDs directly; delegate exotic bit depths/modes to `psd` fallback.
    if depth != 8 || color_mode != 3 {
        return Ok(None);
    }

    let mut off = 26usize;
    let color_mode_len = read_u32_be(bytes, off)
        .ok_or_else(|| psd_err("Truncated PSD color mode length".into()))?
        as usize;
    off = off
        .checked_add(4)
        .and_then(|v| v.checked_add(color_mode_len))
        .ok_or_else(|| psd_err("PSD color mode section overflow".into()))?;
    let image_res_len = read_u32_be(bytes, off)
        .ok_or_else(|| psd_err("Truncated PSD image resources length".into()))?
        as usize;
    off = off
        .checked_add(4)
        .and_then(|v| v.checked_add(image_res_len))
        .ok_or_else(|| psd_err("PSD image resources section overflow".into()))?;
    let layer_mask_len = read_u32_be(bytes, off)
        .ok_or_else(|| psd_err("Truncated PSD layer mask length".into()))?
        as usize;
    off = off
        .checked_add(4)
        .ok_or_else(|| psd_err("PSD layer mask section overflow".into()))?;
    if layer_mask_len == 0 {
        return Ok(None);
    }
    let layer_info_len = read_u32_be(bytes, off)
        .ok_or_else(|| psd_err("Truncated PSD layer info length".into()))?
        as usize;
    off = off
        .checked_add(4)
        .ok_or_else(|| psd_err("PSD layer info section overflow".into()))?;
    if layer_info_len == 0 {
        return Ok(None);
    }
    let raw_count =
        read_i16_be(bytes, off).ok_or_else(|| psd_err("Truncated PSD layer count".into()))?;
    off = off
        .checked_add(2)
        .ok_or_else(|| psd_err("PSD layer count overflow".into()))?;
    let layer_count = raw_count.unsigned_abs() as usize;
    if layer_count == 0 {
        return Ok(None);
    }
    if layer_count > MAX_PSD_LAYERS {
        return Err(psd_err(format!(
            "PSD layer count {layer_count} exceeds safety limit ({MAX_PSD_LAYERS})"
        )));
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
        let top = read_i32_be(bytes, off)
            .ok_or_else(|| psd_err("Truncated PSD layer record".into()))?;
        let left = read_i32_be(bytes, off + 4)
            .ok_or_else(|| psd_err("Truncated PSD layer record".into()))?;
        let bottom = read_i32_be(bytes, off + 8)
            .ok_or_else(|| psd_err("Truncated PSD layer record".into()))?;
        let right = read_i32_be(bytes, off + 12)
            .ok_or_else(|| psd_err("Truncated PSD layer record".into()))?;
        let nch = read_u16_be(bytes, off + 16)
            .ok_or_else(|| psd_err("Truncated PSD layer channels".into()))?
            as usize;
        if nch > 64 {
            return Err(psd_err(format!(
                "PSD layer channel count {nch} exceeds safety limit (64)"
            )));
        }
        off = off
            .checked_add(18)
            .ok_or_else(|| psd_err("PSD layer header overflow".into()))?;

        let mut channels = Vec::with_capacity(nch);
        for _ in 0..nch {
            let cid = read_i16_be(bytes, off)
                .ok_or_else(|| psd_err("Truncated PSD channel id".into()))?;
            let clen = read_u32_be(bytes, off + 2)
                .ok_or_else(|| psd_err("Truncated PSD channel len".into()))?
                as usize;
            off = off
                .checked_add(6)
                .ok_or_else(|| psd_err("PSD channel entry overflow".into()))?;
            channels.push((cid, clen));
        }

        // 4 blend sig + 4 blend key + 1 opacity + 1 clipping + 1 flags + 1 filler + 4 extra_len
        if off.checked_add(16).map(|e| e > bytes.len()).unwrap_or(true) {
            return Err(psd_err("Truncated PSD layer metadata".into()));
        }
        let opacity = bytes[off + 8];
        let extra_len = read_u32_be(bytes, off + 12)
            .ok_or_else(|| psd_err("Truncated PSD layer extra length".into()))?
            as usize;
        off = off
            .checked_add(16)
            .and_then(|v| v.checked_add(extra_len))
            .ok_or_else(|| psd_err("PSD layer extra length overflow".into()))?;
        if off > bytes.len() {
            return Err(psd_err("PSD layer extra data out of bounds".into()));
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

    // TokenTool only uses file layer[0] (Mask) and layer[1] (Overlay); never allocate unused layers!
    let decode_limit = layer_count.min(2);
    let mut images = Vec::with_capacity(decode_limit);
    for meta in metas.into_iter().take(decode_limit) {
        let lw_i64 = (meta.right as i64).saturating_sub(meta.left as i64);
        let lh_i64 = (meta.bottom as i64).saturating_sub(meta.top as i64);
        if lw_i64 > MAX_IMAGE_DIM as i64 || lh_i64 > MAX_IMAGE_DIM as i64 {
            return Err(psd_err(format!(
                "PSD layer dimensions {lw_i64}x{lh_i64} exceed safety limit"
            )));
        }
        let lw = lw_i64.max(0) as usize;
        let lh = lh_i64.max(0) as usize;
        let pixel_count_u64 = (lw as u64).saturating_mul(lh as u64);
        if pixel_count_u64 > MAX_IMAGE_PIXELS {
            return Err(psd_err(format!(
                "PSD layer pixel count {pixel_count_u64} exceeds safety limit"
            )));
        }
        let pixel_count = usize::try_from(pixel_count_u64)
            .map_err(|_| psd_err("PSD layer pixel count overflow".into()))?;

        let mut ch_r: Option<Vec<u8>> = None;
        let mut ch_g: Option<Vec<u8>> = None;
        let mut ch_b: Option<Vec<u8>> = None;
        let mut ch_a: Option<Vec<u8>> = None;

        for (cid, clen) in meta.channels {
            let end = off
                .checked_add(clen)
                .ok_or_else(|| psd_err("PSD channel offset overflow".into()))?;
            if end > bytes.len() {
                return Err(psd_err("PSD channel data truncated".into()));
            }
            let cdata = &bytes[off..end];
            off = end;

            if pixel_count == 0 || clen < 2 {
                continue;
            }
            if !matches!(cid, -1..=2) {
                continue;
            }

            let compression = read_u16_be(cdata, 0)
                .ok_or_else(|| psd_err("Truncated PSD compression header".into()))?;
            let decoded = match compression {
                0 => {
                    let payload = &cdata[2..];
                    if payload.len() < pixel_count {
                        return Err(psd_err("Truncated raw PSD channel data".into()));
                    }
                    payload[..pixel_count].to_vec()
                }
                1 => {
                    // Per-row PackBits RLE: `lh` big-endian u16 row byte counts followed by row streams.
                    let table_end = 2usize
                        .checked_add(lh.checked_mul(2).ok_or_else(|| psd_err("PSD RLE table overflow".into()))?)
                        .ok_or_else(|| psd_err("PSD RLE table overflow".into()))?;
                    if table_end > cdata.len() {
                        return Err(psd_err("Truncated PSD RLE row table".into()));
                    }
                    // Pre-verify row byte table fits inside `cdata` before allocating the full pixel buffer.
                    let mut total_rle_bytes = table_end;
                    for row in 0..lh {
                        let rlen = read_u16_be(cdata, 2 + row * 2)
                            .ok_or_else(|| psd_err("Truncated PSD RLE row count".into()))?
                            as usize;
                        total_rle_bytes = total_rle_bytes
                            .checked_add(rlen)
                            .ok_or_else(|| psd_err("PSD RLE total length overflow".into()))?;
                        if total_rle_bytes > cdata.len() {
                            return Err(psd_err("PSD RLE row lengths exceed channel size".into()));
                        }
                    }
                    let mut out = Vec::with_capacity(pixel_count);
                    let mut roff = table_end;
                    for row in 0..lh {
                        let rlen = read_u16_be(cdata, 2 + row * 2)
                            .ok_or_else(|| psd_err("Truncated PSD RLE row count".into()))?
                            as usize;
                        let rend = roff
                            .checked_add(rlen)
                            .ok_or_else(|| psd_err("PSD RLE offset overflow".into()))?;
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
                _ => return Ok(None), // Let `psd` crate fallback handle ZIP or other codecs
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
                let cy = (meta.top as i64) + (ly as i64);
                if cy < 0 || cy >= height as i64 {
                    continue;
                }
                for lx in 0..lw {
                    let cx = (meta.left as i64) + (lx as i64);
                    if cx < 0 || cx >= width as i64 {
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

    Ok(Some((width, height, images)))
}

fn decode_packbits_row(src: &[u8], expected_len: usize, out: &mut Vec<u8>) {
    let mut i = 0usize;
    let target = out.len().saturating_add(expected_len);
    while i < src.len() && out.len() < target {
        let header = src[i] as i8;
        i += 1;
        if header >= 0 {
            let count = ((header as usize) + 1).min(target.saturating_sub(out.len()));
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
    let img = decode_rgba_from_bytes(bytes).map_err(|msg| OverlayError::PsdDecode {
        path: path.to_path_buf(),
        message: msg,
    })?;
    Ok(overlay_from_rgba_image(img, name, file_type_label))
}

/// Convert an already-decoded RGBA frame into a `LoadedOverlay` with automatic
/// magenta chroma-key (`#FF00FF`) or exterior alpha transparency ring masking.
pub fn overlay_from_rgba_image(
    img: RgbaImage,
    name: String,
    file_type_label: String,
) -> LoadedOverlay {
    let (w, h) = img.dimensions();

    let mut overlay_rgba = img.clone();
    let mut mask_alpha = GrayImage::from_pixel(w, h, Luma([0u8]));

    // Detect whether this raster overlay actually uses classic TokenTool magenta chroma-keying
    // (opaque #FF00FF covering the canvas perimeter/exterior) vs modern alpha transparency
    // (which may incidentally contain a few decorative purple/magenta sparkle pixels!).
    let mut border_magenta = 0usize;
    let mut border_trans = 0usize;
    let border_total = ((w + h) * 2).max(1) as usize;
    for x in 0..w {
        for y in [0, h.saturating_sub(1)] {
            let px = *img.get_pixel(x, y);
            if px[3] < 160 {
                border_trans += 1;
            } else if is_magenta_rgba(px, MAGENTA_COLOR_THRESHOLD) {
                border_magenta += 1;
            }
        }
    }
    for y in 0..h {
        for x in [0, w.saturating_sub(1)] {
            let px = *img.get_pixel(x, y);
            if px[3] < 160 {
                border_trans += 1;
            } else if is_magenta_rgba(px, MAGENTA_COLOR_THRESHOLD) {
                border_magenta += 1;
            }
        }
    }

    let uses_magenta_key = (border_magenta as u64) * 100 >= (border_total as u64) * 2
        || ((border_trans as u64) * 100 < (border_total as u64) * 5
            && (img
                .pixels()
                .filter(|&&px| is_magenta_rgba(px, MAGENTA_COLOR_THRESHOLD))
                .count() as u64)
                * 100
                >= (w as u64) * (h as u64));

    if uses_magenta_key {
        for y in 0..h {
            for x in 0..w {
                let px = *img.get_pixel(x, y);
                if is_magenta_rgba(px, MAGENTA_COLOR_THRESHOLD) {
                    // Classic TokenTool magenta chroma-key: transparent in overlay, opaque (clip-out) in mask
                    overlay_rgba.put_pixel(x, y, Rgba([0, 0, 0, 0]));
                    mask_alpha.put_pixel(x, y, Luma([255]));
                }
            }
        }
    } else if let Some(auto_mask) = compute_exterior_transparency_mask(&overlay_rgba) {
        // Modern transparent PNG/WebP borders (Tormenta20, Foundry Tokenizer, OMFG, community packs):
        // derive clip mask automatically from exterior transparency while preserving decorative purple pixels!
        mask_alpha = auto_mask;
    }

    LoadedOverlay {
        overlay_rgba,
        mask_alpha,
        source_format: OverlaySourceFormat::Raster,
        native_width: w,
        native_height: h,
        name,
        file_type_label,
    }
}

/// Automatically derives a TokenTool clip mask (`255` = cut out exterior, `0` = keep interior)
/// for transparent PNG/WebP frame overlays without magenta chroma-keying.
fn compute_exterior_transparency_mask(img: &RgbaImage) -> Option<GrayImage> {
    use std::collections::VecDeque;

    let (w, h) = img.dimensions();
    if w < 8 || h < 8 {
        return None;
    }
    let n = (w as usize) * (h as usize);

    let raw = img.as_raw();
    let wu = w as usize;
    let hu = h as usize;

    // Check if the canvas perimeter actually has transparent pixels (skip opaque square borders like Base, Camo.png)
    let mut border_trans = 0usize;
    let border_total = (wu + hu) * 2;
    for x in 0..wu {
        if raw[x * 4 + 3] < 160 {
            border_trans += 1;
        }
        if raw[((hu - 1) * wu + x) * 4 + 3] < 160 {
            border_trans += 1;
        }
    }
    for y in 0..hu {
        if raw[(y * wu) * 4 + 3] < 160 {
            border_trans += 1;
        }
        if raw[(y * wu + wu - 1) * 4 + 3] < 160 {
            border_trans += 1;
        }
    }
    if (border_trans as u64) * 100 < (border_total as u64) * 5 {
        return None;
    }

    // Wall threshold: treat pixels with alpha >= 165 as solid ring wall so soft outer drop shadows
    // around the border are traversed by exterior flood-fill (preventing portrait bleed under shadows!).
    let base_wall: Vec<bool> = (0..n).map(|i| raw[i * 4 + 3] >= 165).collect();
    let total_non_wall = base_wall.iter().filter(|&&b| !b).count();
    if total_non_wall == 0 {
        return None;
    }

    let run_bfs = |wall: &[bool]| -> Vec<bool> {
        let mut ext = vec![false; n];
        let mut q = VecDeque::with_capacity(border_total * 2);
        let mut seed = |idx: usize| {
            if !wall[idx] && !ext[idx] {
                ext[idx] = true;
                q.push_back(idx);
            }
        };
        for x in 0..wu {
            seed(x);
            seed((hu - 1) * wu + x);
        }
        for y in 0..hu {
            seed(y * wu);
            seed(y * wu + wu - 1);
        }
        while let Some(idx) = q.pop_front() {
            let x = idx % wu;
            let y = idx / wu;
            if x > 0 {
                let ni = idx - 1;
                if !wall[ni] && !ext[ni] {
                    ext[ni] = true;
                    q.push_back(ni);
                }
            }
            if x + 1 < wu {
                let ni = idx + 1;
                if !wall[ni] && !ext[ni] {
                    ext[ni] = true;
                    q.push_back(ni);
                }
            }
            if y > 0 {
                let ni = idx - wu;
                if !wall[ni] && !ext[ni] {
                    ext[ni] = true;
                    q.push_back(ni);
                }
            }
            if y + 1 < hu {
                let ni = idx + wu;
                if !wall[ni] && !ext[ni] {
                    ext[ni] = true;
                    q.push_back(ni);
                }
            }
        }
        ext
    };

    let mut exterior = run_bfs(&base_wall);
    let center_idx = (hu / 2) * wu + (wu / 2);

    // If the ring has decorative gaps/notches that let BFS leak into a transparent center,
    // seal micro-gaps with separable O(N*r) morphological dilation (horizontal + vertical pass).
    if !base_wall[center_idx] && exterior[center_idx] {
        let mut tmp_horiz = vec![false; n];
        let mut sealed = vec![false; n];
        for dilate_r in [2usize, 4, 8] {
            // Horizontal box dilation via running count
            for y in 0..hu {
                let row = y * wu;
                let mut count = 0usize;
                let init_end = dilate_r.min(wu.saturating_sub(1));
                for x in 0..=init_end {
                    if base_wall[row + x] {
                        count += 1;
                    }
                }
                for x in 0..wu {
                    tmp_horiz[row + x] = count > 0;
                    if x >= dilate_r && base_wall[row + x - dilate_r] {
                        count -= 1;
                    }
                    if x + dilate_r + 1 < wu && base_wall[row + x + dilate_r + 1] {
                        count += 1;
                    }
                }
            }
            // Vertical box dilation via running count
            for x in 0..wu {
                let mut count = 0usize;
                let init_end = dilate_r.min(hu.saturating_sub(1));
                for y in 0..=init_end {
                    if tmp_horiz[y * wu + x] {
                        count += 1;
                    }
                }
                for y in 0..hu {
                    sealed[y * wu + x] = count > 0;
                    if y >= dilate_r && tmp_horiz[(y - dilate_r) * wu + x] {
                        count -= 1;
                    }
                    if y + dilate_r + 1 < hu && tmp_horiz[(y + dilate_r + 1) * wu + x] {
                        count += 1;
                    }
                }
            }
            let cand = run_bfs(&sealed);
            if !cand[center_idx] {
                let mut refined = cand;
                let mut next = vec![false; n];
                for _ in 0..dilate_r {
                    next.copy_from_slice(&refined);
                    for y in 0..hu {
                        let row = y * wu;
                        for x in 0..wu {
                            let idx = row + x;
                            if refined[idx] || base_wall[idx] {
                                continue;
                            }
                            let touches = (x > 0 && refined[idx - 1])
                                || (x + 1 < wu && refined[idx + 1])
                                || (y > 0 && refined[idx - wu])
                                || (y + 1 < hu && refined[idx + wu]);
                            if touches {
                                next[idx] = true;
                            }
                        }
                    }
                    std::mem::swap(&mut refined, &mut next);
                }
                exterior = refined;
                break;
            }
        }
    }

    // Tuck the clip boundary 1-3px underneath opaque outer border pixels so anti-aliased edges
    // and decorative spikes (like Tormenta20 crimson thorns) never leak 1px of rectangular portrait!
    let tuck_px = ((w.min(h) / 180) as usize).clamp(1, 3);
    let mut final_mask = exterior;
    let mut next_mask = vec![false; n];
    for _ in 0..tuck_px {
        next_mask.copy_from_slice(&final_mask);
        for y in 0..hu {
            let row = y * wu;
            for x in 0..wu {
                let idx = row + x;
                if final_mask[idx] || !base_wall[idx] {
                    continue;
                }
                let touches_ext = (x > 0 && final_mask[idx - 1])
                    || (x + 1 < wu && final_mask[idx + 1])
                    || (y > 0 && final_mask[idx - wu])
                    || (y + 1 < hu && final_mask[idx + wu]);
                if touches_ext {
                    next_mask[idx] = true;
                }
            }
        }
        std::mem::swap(&mut final_mask, &mut next_mask);
    }

    let mut out_raw = vec![0u8; n];
    for (dst, &is_ext) in out_raw.iter_mut().zip(final_mask.iter()) {
        if is_ext {
            *dst = 255;
        }
    }
    GrayImage::from_raw(w, h, out_raw)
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
        let (secs, nanos) = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| (d.as_secs(), d.subsec_nanos()))
            .unwrap_or((0, 0));
        let mut hasher = Md5::new();
        hasher.update(path.to_string_lossy().as_bytes());
        hasher.update(len.to_le_bytes());
        hasher.update(secs.to_le_bytes());
        hasher.update(nanos.to_le_bytes());
        hasher.update(THUMB_SIZE.to_le_bytes());
        Some(hex::encode(hasher.finalize()))
    }

    pub fn get_or_generate(&self, path: &Path) -> Result<RgbaImage, OverlayError> {
        if let Some(key) = Self::cache_key(path) {
            let cached = self.cache_dir.join(format!("{key}.png"));
            if cached.is_file() {
                if let Ok(img) = open_rgba_image(&cached) {
                    return Ok(img);
                }
            }
            let thumb = load_overlay_thumbnail(path, THUMB_SIZE)?;
            let mut png_bytes = Vec::new();
            use image::ImageEncoder;
            if image::codecs::png::PngEncoder::new(std::io::Cursor::new(&mut png_bytes))
                .write_image(
                    thumb.as_raw(),
                    thumb.width(),
                    thumb.height(),
                    image::ExtendedColorType::Rgba8,
                )
                .is_ok()
            {
                let _ = atomic_write_bytes(&cached, &png_bytes);
            }
            return Ok(thumb);
        }
        load_overlay_thumbnail(path, THUMB_SIZE)
    }

    /// Remove cached thumbnail PNGs older than `max_age_secs` (and stale `.tmp` files).
    pub fn prune_orphans(&self, max_age_secs: u64) -> usize {
        let Ok(entries) = fs::read_dir(&self.cache_dir) else {
            return 0;
        };
        let now = std::time::SystemTime::now();
        let mut removed = 0usize;
        for entry in entries.flatten() {
            let p = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if !ft.is_file() {
                continue;
            }
            let is_tmp = p.extension().and_then(|e| e.to_str()) == Some("tmp");
            let is_old = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| now.duration_since(t).ok())
                .map(|d| d.as_secs() >= max_age_secs)
                .unwrap_or(false);
            if (is_tmp || is_old) && fs::remove_file(&p).is_ok() {
                removed += 1;
            }
        }
        removed
    }
}
