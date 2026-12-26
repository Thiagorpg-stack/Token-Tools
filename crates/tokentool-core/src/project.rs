use crate::encode::encode_image_bytes;
use crate::frame_studio::encode_tokentool_psd_bytes;
use crate::model::{LoadedOverlay, OutputImageFormat, PortraitMasks, TokenComposition};
use crate::overlay::{
    atomic_write_bytes, decode_rgba_from_bytes, load_overlay_from_bytes, read_file_bounded,
    safe_image_limits, MAX_IMAGE_DIM, MAX_IMAGE_PIXELS,
};
use image::{GrayImage, RgbaImage};
use serde::{Deserialize, Serialize};
use std::io::{Cursor, Read, Write};
use std::path::Path;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const MAX_PROJECT_FILE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_PROJECT_ENTRY_BYTES: u64 = 128 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectManifest {
    #[serde(default = "default_project_version")]
    pub version: u32,
    #[serde(default)]
    pub token_name: String,
    #[serde(default)]
    pub portrait_display_name: String,
    #[serde(default = "default_grid_base")]
    pub grid_base_px: u32,
    #[serde(default)]
    pub composition: TokenComposition,
    #[serde(default)]
    pub overlay_name: Option<String>,
}

fn default_project_version() -> u32 {
    1
}

fn default_grid_base() -> u32 {
    256
}

#[derive(Debug, Clone)]
pub struct TokenProject {
    pub manifest: ProjectManifest,
    pub portrait: Option<RgbaImage>,
    pub background: Option<RgbaImage>,
    pub overlay: Option<LoadedOverlay>,
    pub masks: PortraitMasks,
}

fn encode_gray_png(mask: &GrayImage) -> Result<Vec<u8>, String> {
    use image::ImageEncoder;
    let mut buf = Vec::new();
    image::codecs::png::PngEncoder::new(Cursor::new(&mut buf))
        .write_image(
            mask.as_raw(),
            mask.width(),
            mask.height(),
            image::ExtendedColorType::L8,
        )
        .map_err(|e| format!("Failed encoding mask PNG: {e}"))?;
    Ok(buf)
}

fn decode_gray_png(bytes: &[u8]) -> Result<GrayImage, String> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("Failed guessing mask PNG format: {e}"))?;
    reader.limits(safe_image_limits());
    let (w, h) = reader
        .into_dimensions()
        .map_err(|e| format!("Invalid mask PNG header: {e}"))?;
    if w == 0 || h == 0 || w > MAX_IMAGE_DIM || h > MAX_IMAGE_DIM || (w as u64) * (h as u64) > MAX_IMAGE_PIXELS {
        return Err(format!("Mask dimensions {w}x{h} exceed safety limits"));
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("Failed reading mask PNG: {e}"))?;
    reader.limits(safe_image_limits());
    reader
        .decode()
        .map(|img| img.to_luma8())
        .map_err(|e| format!("Failed decoding mask PNG: {e}"))
}

fn read_zip_entry_limited<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    max_bytes: u64,
) -> Result<Option<Vec<u8>>, String> {
    let entry = match archive.by_name(name) {
        Ok(f) => f,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(format!("ZIP read error for '{name}': {e}")),
    };
    if entry.size() > max_bytes {
        return Err(format!("Project entry '{name}' exceeds safety size limit ({max_bytes} bytes)"));
    }
    let mut buf = Vec::with_capacity(entry.size().min(16 * 1024 * 1024) as usize);
    entry
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| format!("Failed reading '{name}': {e}"))?;
    if buf.len() as u64 > max_bytes {
        return Err(format!("Project entry '{name}' exceeded size limit ({max_bytes} bytes)"));
    }
    Ok(Some(buf))
}

/// Serialize a full TokenTool editing project (composition + portrait + background + overlay + masks)
/// into a portable `.ttproj` ZIP byte buffer.
pub fn encode_project_bytes(project: &TokenProject) -> Result<Vec<u8>, String> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut cursor);
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

        let toml_str = toml::to_string_pretty(&project.manifest)
            .map_err(|e| format!("Failed serializing project manifest: {e}"))?;
        zip.start_file("project.toml", deflated)
            .map_err(|e| format!("ZIP error: {e}"))?;
        zip.write_all(toml_str.as_bytes())
            .map_err(|e| format!("ZIP write error: {e}"))?;

        if let Some(ref port) = project.portrait {
            let png = encode_image_bytes(port, OutputImageFormat::Png).map_err(|e| e.to_string())?;
            zip.start_file("portrait.png", stored)
                .map_err(|e| format!("ZIP error: {e}"))?;
            zip.write_all(&png)
                .map_err(|e| format!("ZIP write error: {e}"))?;
        }
        if let Some(ref bg) = project.background {
            let png = encode_image_bytes(bg, OutputImageFormat::Png).map_err(|e| e.to_string())?;
            zip.start_file("background.png", stored)
                .map_err(|e| format!("ZIP error: {e}"))?;
            zip.write_all(&png)
                .map_err(|e| format!("ZIP write error: {e}"))?;
        }
        if let Some(ref ov) = project.overlay {
            let psd = encode_tokentool_psd_bytes(ov);
            zip.start_file("overlay.psd", deflated)
                .map_err(|e| format!("ZIP error: {e}"))?;
            zip.write_all(&psd)
                .map_err(|e| format!("ZIP write error: {e}"))?;
        }
        if let Some(ref em) = project.masks.erase_mask {
            let png = encode_gray_png(em)?;
            zip.start_file("erase_mask.png", stored)
                .map_err(|e| format!("ZIP error: {e}"))?;
            zip.write_all(&png)
                .map_err(|e| format!("ZIP write error: {e}"))?;
        }
        if let Some(ref pm) = project.masks.popout_mask {
            let png = encode_gray_png(pm)?;
            zip.start_file("popout_mask.png", stored)
                .map_err(|e| format!("ZIP error: {e}"))?;
            zip.write_all(&png)
                .map_err(|e| format!("ZIP write error: {e}"))?;
        }
        zip.finish().map_err(|e| format!("ZIP finish error: {e}"))?;
    }
    Ok(cursor.into_inner())
}

/// Deserialize a `.ttproj` ZIP byte buffer into a full `TokenProject`.
pub fn decode_project_bytes(bytes: &[u8]) -> Result<TokenProject, String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| format!("Invalid .ttproj archive: {e}"))?;

    let toml_bytes = read_zip_entry_limited(&mut archive, "project.toml", MAX_MANIFEST_BYTES)?
        .ok_or_else(|| "Missing project.toml inside .ttproj archive".to_string())?;
    let toml_str =
        String::from_utf8(toml_bytes).map_err(|e| format!("Invalid UTF-8 in project.toml: {e}"))?;
    let mut manifest: ProjectManifest = toml::from_str(&toml_str)
        .map_err(|e| format!("Failed parsing project.toml: {e}"))?;
    manifest.composition.sanitize();
    manifest.grid_base_px = manifest.grid_base_px.clamp(32, 1024);

    let portrait = match read_zip_entry_limited(&mut archive, "portrait.png", MAX_PROJECT_ENTRY_BYTES)? {
        Some(b) => Some(decode_rgba_from_bytes(&b)?),
        None => None,
    };
    let background = match read_zip_entry_limited(&mut archive, "background.png", MAX_PROJECT_ENTRY_BYTES)? {
        Some(b) => Some(decode_rgba_from_bytes(&b)?),
        None => None,
    };
    let overlay = match read_zip_entry_limited(&mut archive, "overlay.psd", MAX_PROJECT_ENTRY_BYTES)? {
        Some(b) => {
            let ov_name = manifest
                .overlay_name
                .clone()
                .unwrap_or_else(|| "Project_Frame".to_string());
            Some(load_overlay_from_bytes(&ov_name, "psd", &b).map_err(|e| e.to_string())?)
        }
        None => None,
    };

    let mut masks = PortraitMasks::default();
    if let Some(ref port) = portrait {
        let dims = port.dimensions();
        if let Some(b) = read_zip_entry_limited(&mut archive, "erase_mask.png", MAX_PROJECT_ENTRY_BYTES)? {
            if let Ok(m) = decode_gray_png(&b) {
                if m.dimensions() == dims {
                    masks.erase_mask = Some(m);
                }
            }
        }
        if let Some(b) = read_zip_entry_limited(&mut archive, "popout_mask.png", MAX_PROJECT_ENTRY_BYTES)? {
            if let Ok(m) = decode_gray_png(&b) {
                if m.dimensions() == dims {
                    masks.popout_mask = Some(m);
                }
            }
        }
    }

    Ok(TokenProject {
        manifest,
        portrait,
        background,
        overlay,
        masks,
    })
}

pub fn write_project_file(project: &TokenProject, path: &Path) -> Result<(), String> {
    let bytes = encode_project_bytes(project)?;
    atomic_write_bytes(path, &bytes).map_err(|e| e.to_string())
}

pub fn read_project_file(path: &Path) -> Result<TokenProject, String> {
    let bytes = read_file_bounded(path, MAX_PROJECT_FILE_BYTES).map_err(|e| e.to_string())?;
    decode_project_bytes(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame_studio::{generate_procedural_overlay, ProceduralFrameSpec};
    use image::{Luma, Rgba};

    #[test]
    fn ttproj_roundtrip_preserves_layers_and_masks() {
        let spec = ProceduralFrameSpec {
            size: 64,
            name: "CrimsonRing".to_string(),
            ..ProceduralFrameSpec::default()
        };
        let ov = generate_procedural_overlay(&spec);

        let port = RgbaImage::from_pixel(48, 32, Rgba([200, 80, 40, 255]));
        let bg = RgbaImage::from_pixel(32, 32, Rgba([20, 40, 80, 255]));
        let mut erase = GrayImage::from_pixel(48, 32, Luma([255]));
        erase.put_pixel(10, 10, Luma([0]));
        let mut pop = GrayImage::from_pixel(48, 32, Luma([0]));
        pop.put_pixel(12, 12, Luma([255]));

        let comp = TokenComposition {
            overlay_width: 400,
            overlay_height: 400,
            clip_portrait: false,
            ..TokenComposition::default()
        };

        let proj = TokenProject {
            manifest: ProjectManifest {
                version: 1,
                token_name: "Boss".to_string(),
                portrait_display_name: "BossArt".to_string(),
                grid_base_px: 140,
                composition: comp,
                overlay_name: Some("CrimsonRing".to_string()),
            },
            portrait: Some(port),
            background: Some(bg),
            overlay: Some(ov),
            masks: PortraitMasks {
                erase_mask: Some(erase),
                popout_mask: Some(pop),
            },
        };

        let bytes = encode_project_bytes(&proj).expect("encode .ttproj");
        let decoded = decode_project_bytes(&bytes).expect("decode .ttproj");

        assert_eq!(decoded.manifest.token_name, "Boss");
        assert_eq!(decoded.manifest.portrait_display_name, "BossArt");
        assert_eq!(decoded.manifest.grid_base_px, 140);
        assert_eq!(decoded.manifest.composition.overlay_width, 400);
        assert!(!decoded.manifest.composition.clip_portrait);
        assert_eq!(decoded.portrait.as_ref().unwrap().dimensions(), (48, 32));
        assert_eq!(decoded.background.as_ref().unwrap().dimensions(), (32, 32));
        assert_eq!(decoded.overlay.as_ref().unwrap().native_width, 64);
        assert_eq!(
            decoded.masks.erase_mask.as_ref().unwrap().get_pixel(10, 10)[0],
            0
        );
        assert_eq!(
            decoded.masks.popout_mask.as_ref().unwrap().get_pixel(12, 12)[0],
            255
        );
    }
}
