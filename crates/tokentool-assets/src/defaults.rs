use crate::jimage::extract_overlays_from_jimage;
#[cfg(not(target_arch = "wasm32"))]
use image::{GrayImage, Luma};
use image::{Rgba, RgbaImage};
use std::path::{Path, PathBuf};
use tokentool_core::LoadedOverlay;
#[cfg(not(target_arch = "wasm32"))]
use tokentool_core::OverlaySourceFormat;

/// Locate an installed TokenTool Java runtime JImage (`runtime/lib/modules`) if available.
/// Never searches CWD or high ancestor paths to prevent untrusted JImage hijacking (CRIT-SEC-02).
pub fn discover_installed_jimage() -> Option<PathBuf> {
    #[cfg(target_arch = "wasm32")]
    {
        None
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut candidates = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() {
                candidates.push(parent.join("runtime").join("lib").join("modules"));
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
        candidates.into_iter().find(|p| p.is_file())
    }
}

/// Complete royalty-free built-in overlay catalog: 8 Core Starter frames + 16 Extra Pack frames
/// across `Round`, `Hex`, `Shields`, `Square`, `Fantasy Metals`, `Elemental & Arcane`,
/// `Sci-Fi & Cyber`, and `Faction & Bosses`. Returns `(category, display_name, ProceduralFrameSpec)`.
pub fn builtin_overlay_pack_specs(size: u32) -> Vec<(&'static str, &'static str, tokentool_core::ProceduralFrameSpec)> {
    use tokentool_core::{FrameFillStyle, FrameShape, ProceduralFrameSpec};

    let mut specs: Vec<(&'static str, &'static str, ProceduralFrameSpec)> = Vec::with_capacity(24);

    // --- 1. Core Starter Frames (8) ---
    for (label, mut spec) in ProceduralFrameSpec::all_presets() {
        spec.size = size;
        let category = match spec.shape {
            FrameShape::Circle => "Round",
            FrameShape::Hexagon | FrameShape::Octagon => "Hex",
            FrameShape::Shield => "Shields",
            FrameShape::RoundedSquare | FrameShape::Diamond => "Square",
        };
        specs.push((category, label, spec));
    }

    let silver = ProceduralFrameSpec {
        name: "Silver_Ring".to_string(),
        size,
        primary_color: [218, 224, 232, 255],
        secondary_color: [96, 106, 122, 255],
        ..ProceduralFrameSpec::default()
    };
    specs.push(("Round", "Silver Ring", silver));

    let diamond = ProceduralFrameSpec {
        name: "Crimson_Diamond".to_string(),
        size,
        shape: FrameShape::Diamond,
        fill_style: FrameFillStyle::MetallicBevel,
        primary_color: [212, 62, 62, 255],
        secondary_color: [92, 18, 24, 255],
        ..ProceduralFrameSpec::default()
    };
    specs.push(("Square", "Crimson Diamond", diamond));

    // --- 2. Extra Pack: Fantasy Metals (4) ---
    specs.push((
        "Fantasy Metals",
        "Bronze Dungeon Ring",
        ProceduralFrameSpec {
            name: "Bronze_Dungeon_Ring".to_string(),
            shape: FrameShape::Circle,
            size,
            ring_thickness: 0.14,
            corner_radius: 0.20,
            fill_style: FrameFillStyle::MetallicBevel,
            primary_color: [198, 134, 78, 255],
            secondary_color: [78, 44, 20, 255],
            gradient_angle_deg: 45.0,
            outer_stroke_px: 3.5,
            outer_stroke_color: [28, 16, 8, 255],
            inner_stroke_px: 2.5,
            inner_stroke_color: [48, 28, 12, 255],
            double_ring: true,
            drop_shadow: true,
        },
    ));
    specs.push((
        "Fantasy Metals",
        "Royal Paladin Shield",
        ProceduralFrameSpec {
            name: "Royal_Paladin_Shield".to_string(),
            shape: FrameShape::Shield,
            size,
            ring_thickness: 0.13,
            corner_radius: 0.20,
            fill_style: FrameFillStyle::MetallicBevel,
            primary_color: [246, 214, 118, 255],
            secondary_color: [148, 102, 34, 255],
            gradient_angle_deg: 60.0,
            outer_stroke_px: 3.5,
            outer_stroke_color: [38, 24, 10, 255],
            inner_stroke_px: 2.5,
            inner_stroke_color: [255, 248, 224, 255],
            double_ring: true,
            drop_shadow: true,
        },
    ));
    specs.push((
        "Fantasy Metals",
        "Mithril Elven Ring",
        ProceduralFrameSpec {
            name: "Mithril_Elven_Ring".to_string(),
            shape: FrameShape::Circle,
            size,
            ring_thickness: 0.10,
            corner_radius: 0.20,
            fill_style: FrameFillStyle::MetallicBevel,
            primary_color: [204, 228, 248, 255],
            secondary_color: [104, 132, 166, 255],
            gradient_angle_deg: 25.0,
            outer_stroke_px: 2.5,
            outer_stroke_color: [28, 42, 62, 255],
            inner_stroke_px: 2.0,
            inner_stroke_color: [242, 250, 255, 255],
            double_ring: true,
            drop_shadow: true,
        },
    ));
    specs.push((
        "Fantasy Metals",
        "Dwarven Copper Octagon",
        ProceduralFrameSpec {
            name: "Dwarven_Copper_Octagon".to_string(),
            shape: FrameShape::Octagon,
            size,
            ring_thickness: 0.15,
            corner_radius: 0.18,
            fill_style: FrameFillStyle::MetallicBevel,
            primary_color: [214, 126, 86, 255],
            secondary_color: [74, 38, 28, 255],
            gradient_angle_deg: 115.0,
            outer_stroke_px: 3.5,
            outer_stroke_color: [24, 14, 12, 255],
            inner_stroke_px: 2.5,
            inner_stroke_color: [238, 198, 152, 255],
            double_ring: true,
            drop_shadow: true,
        },
    ));

    // --- 3. Extra Pack: Elemental & Arcane (4) ---
    specs.push((
        "Elemental & Arcane",
        "Hellfire Ember Ring",
        ProceduralFrameSpec {
            name: "Hellfire_Ember_Ring".to_string(),
            shape: FrameShape::Circle,
            size,
            ring_thickness: 0.11,
            corner_radius: 0.20,
            fill_style: FrameFillStyle::NeonGlow,
            primary_color: [255, 112, 34, 255],
            secondary_color: [198, 24, 28, 255],
            gradient_angle_deg: 55.0,
            outer_stroke_px: 1.5,
            outer_stroke_color: [68, 14, 10, 255],
            inner_stroke_px: 1.5,
            inner_stroke_color: [255, 232, 168, 255],
            double_ring: false,
            drop_shadow: false,
        },
    ));
    specs.push((
        "Elemental & Arcane",
        "Frostbite Crystal Hex",
        ProceduralFrameSpec {
            name: "Frostbite_Crystal_Hex".to_string(),
            shape: FrameShape::Hexagon,
            size,
            ring_thickness: 0.12,
            corner_radius: 0.18,
            fill_style: FrameFillStyle::RadialGradient,
            primary_color: [198, 246, 255, 255],
            secondary_color: [38, 124, 214, 255],
            gradient_angle_deg: 45.0,
            outer_stroke_px: 2.5,
            outer_stroke_color: [18, 48, 92, 255],
            inner_stroke_px: 2.0,
            inner_stroke_color: [236, 252, 255, 255],
            double_ring: true,
            drop_shadow: true,
        },
    ));
    specs.push((
        "Elemental & Arcane",
        "Venom Necro Ring",
        ProceduralFrameSpec {
            name: "Venom_Necro_Ring".to_string(),
            shape: FrameShape::Circle,
            size,
            ring_thickness: 0.10,
            corner_radius: 0.20,
            fill_style: FrameFillStyle::NeonGlow,
            primary_color: [78, 242, 96, 255],
            secondary_color: [22, 126, 68, 255],
            gradient_angle_deg: 135.0,
            outer_stroke_px: 1.5,
            outer_stroke_color: [12, 46, 22, 255],
            inner_stroke_px: 1.5,
            inner_stroke_color: [212, 255, 218, 255],
            double_ring: false,
            drop_shadow: false,
        },
    ));
    specs.push((
        "Elemental & Arcane",
        "Astral Void Diamond",
        ProceduralFrameSpec {
            name: "Astral_Void_Diamond".to_string(),
            shape: FrameShape::Diamond,
            size,
            ring_thickness: 0.11,
            corner_radius: 0.20,
            fill_style: FrameFillStyle::NeonGlow,
            primary_color: [176, 92, 255, 255],
            secondary_color: [72, 34, 198, 255],
            gradient_angle_deg: 45.0,
            outer_stroke_px: 1.5,
            outer_stroke_color: [28, 12, 62, 255],
            inner_stroke_px: 1.5,
            inner_stroke_color: [236, 212, 255, 255],
            double_ring: true,
            drop_shadow: false,
        },
    ));

    // --- 4. Extra Pack: Sci-Fi & Cyber (4) ---
    specs.push((
        "Sci-Fi & Cyber",
        "Cyber Magenta Hex",
        ProceduralFrameSpec {
            name: "Cyber_Magenta_Hex".to_string(),
            shape: FrameShape::Hexagon,
            size,
            ring_thickness: 0.10,
            corner_radius: 0.18,
            fill_style: FrameFillStyle::NeonGlow,
            primary_color: [255, 56, 178, 255],
            secondary_color: [42, 214, 255, 255],
            gradient_angle_deg: 20.0,
            outer_stroke_px: 1.5,
            outer_stroke_color: [46, 12, 48, 255],
            inner_stroke_px: 1.5,
            inner_stroke_color: [255, 216, 242, 255],
            double_ring: true,
            drop_shadow: false,
        },
    ));
    specs.push((
        "Sci-Fi & Cyber",
        "Tactical Amber Octagon",
        ProceduralFrameSpec {
            name: "Tactical_Amber_Octagon".to_string(),
            shape: FrameShape::Octagon,
            size,
            ring_thickness: 0.12,
            corner_radius: 0.18,
            fill_style: FrameFillStyle::LinearGradient,
            primary_color: [242, 176, 44, 255],
            secondary_color: [54, 48, 42, 255],
            gradient_angle_deg: 90.0,
            outer_stroke_px: 3.0,
            outer_stroke_color: [18, 18, 20, 255],
            inner_stroke_px: 2.0,
            inner_stroke_color: [255, 224, 134, 255],
            double_ring: true,
            drop_shadow: true,
        },
    ));
    specs.push((
        "Sci-Fi & Cyber",
        "Plasma Teal Square",
        ProceduralFrameSpec {
            name: "Plasma_Teal_Square".to_string(),
            shape: FrameShape::RoundedSquare,
            size,
            ring_thickness: 0.11,
            corner_radius: 0.18,
            fill_style: FrameFillStyle::NeonGlow,
            primary_color: [42, 232, 204, 255],
            secondary_color: [24, 96, 148, 255],
            gradient_angle_deg: 135.0,
            outer_stroke_px: 1.5,
            outer_stroke_color: [10, 34, 46, 255],
            inner_stroke_px: 1.5,
            inner_stroke_color: [210, 255, 246, 255],
            double_ring: true,
            drop_shadow: false,
        },
    ));
    specs.push((
        "Sci-Fi & Cyber",
        "Carbon Stealth Ring",
        ProceduralFrameSpec {
            name: "Carbon_Stealth_Ring".to_string(),
            shape: FrameShape::Circle,
            size,
            ring_thickness: 0.12,
            corner_radius: 0.20,
            fill_style: FrameFillStyle::MetallicBevel,
            primary_color: [68, 74, 86, 255],
            secondary_color: [20, 22, 28, 255],
            gradient_angle_deg: 45.0,
            outer_stroke_px: 2.5,
            outer_stroke_color: [10, 12, 16, 255],
            inner_stroke_px: 2.0,
            inner_stroke_color: [120, 196, 255, 255],
            double_ring: true,
            drop_shadow: true,
        },
    ));

    // --- 5. Extra Pack: Faction & Bosses (4) ---
    specs.push((
        "Faction & Bosses",
        "Legendary Boss Gold",
        ProceduralFrameSpec {
            name: "Legendary_Boss_Gold".to_string(),
            shape: FrameShape::Circle,
            size,
            ring_thickness: 0.16,
            corner_radius: 0.20,
            fill_style: FrameFillStyle::MetallicBevel,
            primary_color: [255, 206, 62, 255],
            secondary_color: [148, 56, 18, 255],
            gradient_angle_deg: 35.0,
            outer_stroke_px: 4.0,
            outer_stroke_color: [42, 16, 6, 255],
            inner_stroke_px: 3.0,
            inner_stroke_color: [255, 244, 182, 255],
            double_ring: true,
            drop_shadow: true,
        },
    ));
    specs.push((
        "Faction & Bosses",
        "Ally Azure Crest",
        ProceduralFrameSpec {
            name: "Ally_Azure_Crest".to_string(),
            shape: FrameShape::Shield,
            size,
            ring_thickness: 0.12,
            corner_radius: 0.20,
            fill_style: FrameFillStyle::LinearGradient,
            primary_color: [66, 152, 248, 255],
            secondary_color: [26, 64, 146, 255],
            gradient_angle_deg: 90.0,
            outer_stroke_px: 3.0,
            outer_stroke_color: [14, 28, 58, 255],
            inner_stroke_px: 2.0,
            inner_stroke_color: [218, 236, 255, 255],
            double_ring: true,
            drop_shadow: true,
        },
    ));
    specs.push((
        "Faction & Bosses",
        "Crimson Threat Ring",
        ProceduralFrameSpec {
            name: "Crimson_Threat_Ring".to_string(),
            shape: FrameShape::Circle,
            size,
            ring_thickness: 0.14,
            corner_radius: 0.20,
            fill_style: FrameFillStyle::MetallicBevel,
            primary_color: [218, 36, 44, 255],
            secondary_color: [76, 10, 14, 255],
            gradient_angle_deg: 40.0,
            outer_stroke_px: 3.5,
            outer_stroke_color: [28, 6, 8, 255],
            inner_stroke_px: 2.5,
            inner_stroke_color: [248, 174, 120, 255],
            double_ring: true,
            drop_shadow: true,
        },
    ));
    specs.push((
        "Faction & Bosses",
        "Shadow Lich Octagon",
        ProceduralFrameSpec {
            name: "Shadow_Lich_Octagon".to_string(),
            shape: FrameShape::Octagon,
            size,
            ring_thickness: 0.13,
            corner_radius: 0.18,
            fill_style: FrameFillStyle::LinearGradient,
            primary_color: [144, 96, 218, 255],
            secondary_color: [34, 22, 54, 255],
            gradient_angle_deg: 110.0,
            outer_stroke_px: 3.0,
            outer_stroke_color: [14, 10, 22, 255],
            inner_stroke_px: 2.0,
            inner_stroke_color: [232, 224, 206, 255],
            double_ring: true,
            drop_shadow: true,
        },
    ));

    specs
}

/// Curated procedural starter + extra packs for instant zero-network startup on WebAssembly.
/// Returns `(category, display_name, LoadedOverlay)`.
pub fn web_starter_overlays() -> Vec<(String, String, LoadedOverlay)> {
    builtin_overlay_pack_specs(256)
        .into_iter()
        .map(|(cat, label, spec)| {
            (
                cat.to_string(),
                label.to_string(),
                tokentool_core::generate_procedural_overlay(&spec),
            )
        })
        .collect()
}

/// Seed all 24 royalty-free built-in starter & extra pack overlays as 512×512 2-layer `.psd` files
/// into `target_dir/<Category>/<Name>.psd` (works 100% offline on clean machines without Java!).
pub fn seed_builtin_overlay_packs(target_dir: &Path) -> Result<usize, String> {
    std::fs::create_dir_all(target_dir).map_err(|e| e.to_string())?;
    let mut written = 0usize;
    for (category, _label, spec) in builtin_overlay_pack_specs(512) {
        let cat_dir = target_dir.join(category);
        std::fs::create_dir_all(&cat_dir).map_err(|e| e.to_string())?;
        let file_path = cat_dir.join(format!("{}.psd", spec.name));
        let ov = tokentool_core::generate_procedural_overlay(&spec);
        tokentool_core::write_tokentool_psd(&ov, &file_path)
            .map_err(|e| format!("Failed writing {}: {e}", file_path.display()))?;
        written += 1;
    }
    Ok(written)
}

/// Restore all built-in royalty-free starter + extra packs into `target_dir`, and also extract
/// legacy TokenTool JImage overlays when present in the standard install location.
pub fn restore_default_overlays(target_dir: &Path) -> Result<usize, String> {
    let mut total = seed_builtin_overlay_packs(target_dir)?;
    if let Some(jimg) = discover_installed_jimage() {
        if let Ok(extra) = extract_overlays_from_jimage(&jimg, target_dir, "0.0") {
            total += extra;
        }
    }
    Ok(total)
}

/// Generate a single 512px starter overlay lazily on demand (used by Web HD upgrade).
pub fn web_starter_overlay_hd(index: usize, size: u32) -> Option<(String, String, LoadedOverlay)> {
    let specs = builtin_overlay_pack_specs(size);
    let (cat, label, spec) = specs.into_iter().nth(index)?;
    Some((
        cat.to_string(),
        label.to_string(),
        tokentool_core::generate_procedural_overlay(&spec),
    ))
}

/// Read the installed Java TokenTool JImage only once per process when extracting default assets.
#[cfg(not(target_arch = "wasm32"))]
fn read_jimage_cached(jimg: &Path) -> Option<&'static [u8]> {
    static CACHE: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| tokentool_core::read_file_bounded(jimg, 512 * 1024 * 1024).ok())
        .as_deref()
}

/// Load the default demo portrait (prefers original CC portrait from JImage, falls back to procedural art).
pub fn default_demo_portrait() -> RgbaImage {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(jimg) = discover_installed_jimage() {
        if let Some(jbytes) = read_jimage_cached(&jimg) {
            if let Ok(Some(bytes)) = crate::jimage::extract_jimage_entry_from_bytes(
                jbytes,
                "net/rptools/tokentool/image/creative_commons_portrait.png",
            ) {
                if let Ok(img) = tokentool_core::decode_rgba_from_bytes(&bytes) {
                    return img;
                }
            }
        }
    }
    procedural_demo_portrait()
}

/// Load the default demo overlay (prefers seeded `Round/Gold_Bevel_Ring.psd` or `Gear, Chrome.psd`,
/// falling back to an anti-aliased procedural gold bevel ring).
pub fn default_demo_overlay(overlays_dir: &Path) -> LoadedOverlay {
    let gold_seeded = overlays_dir.join("Round").join("Gold_Bevel_Ring.psd");
    if gold_seeded.is_file() {
        if let Ok(ov) = tokentool_core::load_overlay(&gold_seeded) {
            return ov;
        }
    }
    let gear = overlays_dir
        .join("Round")
        .join("Gears")
        .join("Gear, Chrome.psd");
    if gear.is_file() {
        if let Ok(ov) = tokentool_core::load_overlay(&gear) {
            return ov;
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(jimg) = discover_installed_jimage() {
        if let Some(jbytes) = read_jimage_cached(&jimg) {
            let ov_bytes = crate::jimage::extract_jimage_entry_from_bytes(
                jbytes,
                "net/rptools/tokentool/image/gear-chrome-no-mask.png",
            )
            .ok()
            .flatten();
            let mask_bytes = crate::jimage::extract_jimage_entry_from_bytes(
                jbytes,
                "net/rptools/tokentool/image/gear-chrome-mask.png",
            )
            .ok()
            .flatten();
            if let (Some(ob), Some(mb)) = (ov_bytes, mask_bytes) {
                if let (Ok(overlay_rgba), Ok(mi_rgba)) = (
                    tokentool_core::decode_rgba_from_bytes(&ob),
                    tokentool_core::decode_rgba_from_bytes(&mb),
                ) {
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
    }
    procedural_ring_overlay()
}

fn procedural_ring_overlay() -> LoadedOverlay {
    let mut spec = tokentool_core::ProceduralFrameSpec::preset_gold_bevel();
    spec.size = 256;
    spec.name = "Metallic Ring (Default)".to_string();
    tokentool_core::generate_procedural_overlay(&spec)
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
