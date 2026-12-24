use crate::jimage::{extract_jimage_entry, extract_overlays_from_jimage};
use image::{GrayImage, Luma, Rgba, RgbaImage};
use std::path::{Path, PathBuf};
use tokentool_core::{LoadedOverlay, OverlaySourceFormat};

/// Locate an installed TokenTool Java runtime JImage (`runtime/lib/modules`) if available.
pub fn discover_installed_jimage() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        for anc in exe.ancestors().take(5) {
            candidates.push(anc.join("runtime").join("lib").join("modules"));
        }
    }
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local_app_data)
                .join("TokenTool")
                .join("runtime")
                .join("lib")
                .join("modules"),
        );
    }
    if let Ok(cwd) = std::env::current_dir() {
        for anc in cwd.ancestors().take(4) {
            candidates.push(anc.join("runtime").join("lib").join("modules"));
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// Restore all default overlays (`v2` + `v2_1`) from installed JImage if present.
pub fn restore_default_overlays(target_dir: &Path) -> Result<usize, String> {
    if let Some(jimg) = discover_installed_jimage() {
        extract_overlays_from_jimage(&jimg, target_dir, "0.0").map_err(|e| e.to_string())
    } else {
        Err("No bundled TokenTool runtime/lib/modules JImage found on this machine.".to_string())
    }
}

/// Load the default demo portrait (prefers original CC portrait from JImage, falls back to procedural art).
pub fn default_demo_portrait() -> RgbaImage {
    if let Some(jimg) = discover_installed_jimage() {
        if let Ok(Some(bytes)) = extract_jimage_entry(
            &jimg,
            "net/rptools/tokentool/image/creative_commons_portrait.png",
        ) {
            if let Ok(img) = image::load_from_memory(&bytes) {
                return img.to_rgba8();
            }
        }
    }
    procedural_demo_portrait()
}

/// Load the default demo overlay (prefers `Gear, Chrome.psd`, falls back to procedural metallic ring).
pub fn default_demo_overlay(overlays_dir: &Path) -> LoadedOverlay {
    let gear = overlays_dir
        .join("Round")
        .join("Gears")
        .join("Gear, Chrome.psd");
    if gear.is_file() {
        if let Ok(ov) = tokentool_core::load_overlay(&gear) {
            return ov;
        }
    }
    if let Some(jimg) = discover_installed_jimage() {
        let ov_bytes = extract_jimage_entry(
            &jimg,
            "net/rptools/tokentool/image/gear-chrome-no-mask.png",
        )
        .ok()
        .flatten();
        let mask_bytes =
            extract_jimage_entry(&jimg, "net/rptools/tokentool/image/gear-chrome-mask.png")
                .ok()
                .flatten();
        if let (Some(ob), Some(mb)) = (ov_bytes, mask_bytes) {
            if let (Ok(oi), Ok(mi)) = (
                image::load_from_memory(&ob),
                image::load_from_memory(&mb),
            ) {
                let overlay_rgba = oi.to_rgba8();
                let mi_rgba = mi.to_rgba8();
                let (w, h) = overlay_rgba.dimensions();
                let mut mask_alpha = GrayImage::from_pixel(w, h, Luma([0]));
                for y in 0..h.min(mi_rgba.height()) {
                    for x in 0..w.min(mi_rgba.width()) {
                        mask_alpha.put_pixel(x, y, Luma([mi_rgba.get_pixel(x, y)[3]]));
                    }
                }
                return LoadedOverlay {
                    overlay_rgba,
                    mask_alpha,
                    source_format: OverlaySourceFormat::Psd,
                    native_width: w,
                    native_height: h,
                    name: "Gear, Chrome".to_string(),
                    file_type_label: "Built-in Overlay".to_string(),
                };
            }
        }
    }
    procedural_ring_overlay()
}

fn procedural_ring_overlay() -> LoadedOverlay {
    let size = 256u32;
    let c = size as f32 * 0.5;
    let outer_r = 124.0f32;
    let inner_r = 104.0f32;
    let mut ov = RgbaImage::from_pixel(size, size, Rgba([0, 0, 0, 0]));
    let mut mask = GrayImage::from_pixel(size, size, Luma([0]));

    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 + 0.5 - c;
            let dy = y as f32 + 0.5 - c;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist > outer_r {
                mask.put_pixel(x, y, Luma([255]));
            } else if dist >= inner_r {
                // Beveled metallic gold/steel ring
                let t = (dist - inner_r) / (outer_r - inner_r);
                let shade = (1.0 - (t - 0.45).abs() * 1.6).clamp(0.25, 1.0);
                let light = ((-dx - dy) / (outer_r * 1.4)).clamp(-0.3, 0.35);
                let v = (shade + light).clamp(0.15, 1.0);
                ov.put_pixel(
                    x,
                    y,
                    Rgba([
                        (212.0 * v) as u8,
                        (182.0 * v) as u8,
                        (120.0 * v) as u8,
                        255,
                    ]),
                );
            }
        }
    }

    LoadedOverlay {
        overlay_rgba: ov,
        mask_alpha: mask,
        source_format: OverlaySourceFormat::Raster,
        native_width: size,
        native_height: size,
        name: "Metallic Ring (Default)".to_string(),
        file_type_label: "Built-in Ring".to_string(),
    }
}

fn procedural_demo_portrait() -> RgbaImage {
    let size = 320u32;
    let mut img = RgbaImage::new(size, size);
    for y in 0..size {
        for x in 0..size {
            let u = x as f32 / size as f32;
            let v = y as f32 / size as f32;
            let r = (40.0 + 70.0 * (1.0 - v)) as u8;
            let g = (55.0 + 80.0 * u * (1.0 - v)) as u8;
            let b = (95.0 + 90.0 * (1.0 - u)) as u8;
            img.put_pixel(x, y, Rgba([r, g, b, 255]));
        }
    }
    img
}
