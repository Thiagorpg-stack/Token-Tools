//! Exhaustive End-to-End Verification & Stress Showcase Suite (`tokentool-e2e`).
//! Exercises EVERY feature, format, studio, variation, and CLI subcommand of TokenTool-RS
//! using real portraits & overlays, validates every output programmatically, and writes an
//! interactive HTML visual gallery (`index.html`) for effortless visual inspection.

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    native_suite::run_main()
}

#[cfg(not(target_arch = "wasm32"))]
mod native_suite {
use image::{GrayImage, Luma, RgbaImage};
use std::collections::BTreeMap;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Instant;
use tokentool_core::{
    auto_corner_remove_bg, clean_file_name, compose_foundry_dynamic_subject,
    compose_token_for_export_with_masks, composite_animated_portrait_frames,
    compute_auto_popout_mask, decode_gif_frames, encode_animated_gif, encode_animated_webp,
    encode_animated_webp_with_quality, encode_image_bytes_with_options, encode_tokentool_psd_bytes,
    export_swarm_variants, generate_procedural_overlay, load_overlay, load_overlay_from_bytes,
    load_style_preset, magic_wand_mask, open_rgba_image, paint_mask_stroke,
    render_animation_frames, run_batch_export, run_batch_export_zip_bytes, save_style_preset,
    smart_ai_remove_bg, smart_auto_frame, write_animated_token_file,
    write_image_file_with_quality, write_rptok_file, write_tokentool_psd, AnimatedOutputFormat,
    AppPaths, BadgeCorner, BatchInputItem, BatchOutputTarget, FrameFillStyle, FrameShape,
    LayerTransform, LoadedOverlay, OutputImageFormat, OverlayTint, PortraitEffects, PortraitMasks,
    ProceduralFrameSpec, SaveOptions, SmartFrameFocus, StylePreset, TokenAnimationEffect,
    TokenAnimationSpec, TokenBadge, TokenComposition, FACTION_TINT_SWATCHES,
};
use tokentool_pdf::{
    compute_print_layout, export_printable_pdf, export_printable_pdf_bytes, CutGuideShape,
    PaperSize, PdfDocumentHandle, PrintLayoutMode, PrintSheetConfig, PrintSheetItem,
};
use walkdir::WalkDir;

struct TestRecord {
    section: String,
    name: String,
    passed: bool,
    detail: String,
    /// Relative path inside `out_dir` for HTML gallery embedding/linking.
    rel_file: Option<String>,
    /// True if `rel_file` can be shown as `<img>` in the HTML gallery.
    is_image: bool,
}

struct SuiteRunner {
    out_dir: PathBuf,
    records: Vec<TestRecord>,
}

impl SuiteRunner {
    fn new(out_dir: PathBuf) -> Self {
        Self {
            out_dir,
            records: Vec::new(),
        }
    }

    fn record(
        &mut self,
        section: &str,
        name: &str,
        passed: bool,
        detail: impl Into<String>,
        rel_file: Option<String>,
        is_image: bool,
    ) {
        let detail = detail.into();
        let status = if passed { "PASS" } else { "FAIL" };
        println!("[{status}] [{section}] {name} — {detail}");
        self.records.push(TestRecord {
            section: section.to_string(),
            name: name.to_string(),
            passed,
            detail,
            rel_file,
            is_image,
        });
    }

    fn section_dir(&self, sub: &str) -> PathBuf {
        let d = self.out_dir.join(sub);
        let _ = fs::create_dir_all(&d);
        d
    }

    fn rel(&self, full: &Path) -> String {
        full.strip_prefix(&self.out_dir)
            .unwrap_or(full)
            .to_string_lossy()
            .replace('\\', "/")
    }
}

struct LoadedPortrait {
    name: String,
    path: PathBuf,
    image: RgbaImage,
}

pub fn run_main() -> Result<(), Box<dyn std::error::Error>> {
    let t0 = Instant::now();
    let args: Vec<String> = std::env::args().collect();

    let mut images_dir: Option<PathBuf> = None;
    let mut overlays_dir: Option<PathBuf> = None;
    let mut out_dir: Option<PathBuf> = None;
    let mut cli_exe: Option<PathBuf> = None;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--images" => {
                i += 1;
                images_dir = args.get(i).map(PathBuf::from);
            }
            "--overlays" => {
                i += 1;
                overlays_dir = args.get(i).map(PathBuf::from);
            }
            "--out" => {
                i += 1;
                out_dir = args.get(i).map(PathBuf::from);
            }
            "--cli-exe" => {
                i += 1;
                cli_exe = args.get(i).map(PathBuf::from);
            }
            _ => {}
        }
        i += 1;
    }

    let paths = AppPaths::discover(overlays_dir.as_deref());
    let overlays_root = paths.overlays_dir.clone();
    let out_dir = out_dir.unwrap_or_else(|| PathBuf::from("e2e-output"));
    fs::create_dir_all(&out_dir)?;
    // Selective cleanup of known E2E outputs only (never nuke unrelated user files).
    if let Ok(rd) = fs::read_dir(&out_dir) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_known_section = (0u8..=15).any(|n| name.starts_with(&format!("{n:02}_")));
            if is_known_section || name == "index.html" {
                let p = entry.path();
                if p.is_dir() {
                    let _ = fs::remove_dir_all(&p);
                } else {
                    let _ = fs::remove_file(&p);
                }
            }
        }
    }

    let bin_name = format!("tokentool{}", std::env::consts::EXE_SUFFIX);
    let cli_exe = cli_exe.unwrap_or_else(|| {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join(&bin_name)))
            .unwrap_or_else(|| PathBuf::from("target/release").join(&bin_name))
    });

    let mut suite = SuiteRunner::new(out_dir.clone());

    println!("=================================================================");
    println!("  TokenTool-RS Exhaustive End-to-End Verification Suite");
    println!("  Images dir  : {:?}", images_dir);
    println!("  Overlays dir: {}", overlays_root.display());
    println!("  Output dir  : {}", out_dir.display());
    println!("  CLI binary  : {}", cli_exe.display());
    println!("=================================================================");

    // -------------------------------------------------------------------------
    // 0. Discover & load real portraits (and real overlays)
    // -------------------------------------------------------------------------
    let mut portraits: Vec<LoadedPortrait> = Vec::new();
    let mut extra_overlays: Vec<PathBuf> = Vec::new();

    if let Some(ref img_dir) = images_dir {
        if img_dir.is_dir() {
            let mut entries: Vec<PathBuf> = WalkDir::new(img_dir)
                .max_depth(3)
                .into_iter()
                .filter_map(Result::ok)
                .filter(|e| e.path().is_file())
                .map(|e| e.path().to_path_buf())
                .collect();
            entries.sort();

            for p in entries {
                // Separate the user's `PNG/` Tormenta overlay frames from portrait/scene art
                let in_png_sub = p
                    .parent()
                    .and_then(|d| d.file_name())
                    .and_then(|n| n.to_str())
                    .map(|n| n.eq_ignore_ascii_case("PNG"))
                    .unwrap_or(false);
                if in_png_sub {
                    extra_overlays.push(p);
                    continue;
                }
                let stem = p
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("art")
                    .trim()
                    .to_string();
                match open_rgba_image(&p) {
                    Ok(rgba) => {
                        let (w, h) = rgba.dimensions();
                        // Cap extreme >1600px illustrations for speedy multi-hundred-variant generation
                        // while preserving aspect ratio (full-res files are still directly tested by CLI!)
                        let working = if w.max(h) > 1024 {
                            let s = 1024.0 / w.max(h) as f32;
                            image::imageops::resize(
                                &rgba,
                                (w as f32 * s).round().max(1.0) as u32,
                                (h as f32 * s).round().max(1.0) as u32,
                                image::imageops::FilterType::Triangle,
                            )
                        } else {
                            rgba
                        };
                        suite.record(
                            "00_Input_Ingestion",
                            &format!("Load {}", p.file_name().unwrap_or_default().to_string_lossy()),
                            w > 0 && h > 0,
                            format!("{w}x{h} decoded cleanly"),
                            None,
                            false,
                        );
                        portraits.push(LoadedPortrait {
                            name: stem,
                            path: p,
                            image: working,
                        });
                    }
                    Err(e) => {
                        suite.record(
                            "00_Input_Ingestion",
                            &format!("Load {}", p.file_name().unwrap_or_default().to_string_lossy()),
                            false,
                            format!("Decode failed: {e}"),
                            None,
                            false,
                        );
                    }
                }
            }
        }
    }

    if portraits.is_empty() {
        let demo = tokentool_assets::default_demo_portrait();
        let demo_path = out_dir.join("00_demo_hero.png");
        let _ = demo.save(&demo_path);
        portraits.push(LoadedPortrait {
            name: "DemoHero".to_string(),
            path: demo_path,
            image: demo,
        });
    }

    // Helper to pick portraits cyclically by index or name substring
    let pick_portrait = |idx: usize| -> &LoadedPortrait { &portraits[idx % portraits.len()] };
    let find_portrait = |needle: &str, fallback_idx: usize| -> &LoadedPortrait {
        portraits
            .iter()
            .find(|p| p.name.to_ascii_lowercase().contains(&needle.to_ascii_lowercase()))
            .unwrap_or_else(|| &portraits[fallback_idx % portraits.len()])
    };

    // Discover representative overlays across EVERY folder in `~/.tokentool-rptools/overlays`
    let mut overlay_paths: Vec<(String, PathBuf)> = Vec::new();
    let mut seen_dirs = std::collections::HashSet::new();
    for entry in WalkDir::new(&overlays_root)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.path().is_file() && tokentool_core::is_supported_overlay_path(e.path()))
    {
        let p = entry.path().to_path_buf();
        let cat = p
            .parent()
            .and_then(|d| d.strip_prefix(&overlays_root).ok())
            .map(|rel| rel.to_string_lossy().replace('\\', "_"))
            .unwrap_or_else(|| "Root".to_string());
        // Include ALL Tormenta overlays + up to 2 overlays per other category
        let is_tormenta = cat.to_ascii_lowercase().contains("tormenta");
        let is_gear_chrome = p
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| s.eq_ignore_ascii_case("Gear, Chrome.psd"))
            .unwrap_or(false);
        if is_tormenta || is_gear_chrome || seen_dirs.insert(cat.clone()) {
            let label = format!(
                "{}_{}",
                cat,
                p.file_stem().and_then(|s| s.to_str()).unwrap_or("ov")
            );
            overlay_paths.push((clean_file_name(&label), p));
        }
    }
    for ep in &extra_overlays {
        let stem = ep.file_stem().and_then(|s| s.to_str()).unwrap_or("extra");
        overlay_paths.push((format!("UserPNG_{}", clean_file_name(stem)), ep.clone()));
    }

    let gear_overlay_path = overlay_paths
        .iter()
        .find(|(_, p)| {
            p.file_name()
                .and_then(|s| s.to_str())
                .map(|s| s.eq_ignore_ascii_case("Gear, Chrome.psd"))
                .unwrap_or(false)
        })
        .map(|(_, p)| p.clone())
        .or_else(|| overlay_paths.first().map(|(_, p)| p.clone()));

    let gear_overlay = gear_overlay_path
        .as_deref()
        .and_then(|p| load_overlay(p).ok())
        .unwrap_or_else(|| generate_procedural_overlay(&ProceduralFrameSpec::preset_gold_bevel()));

    let hero_primary = find_portrait("ezequias", 0);
    let hero_knight = find_portrait("knight", 1);
    let hero_fred = find_portrait("frederick", 2);
    let hero_viktor = find_portrait("viktor", 3);
    let hero_rhond = find_portrait("rhond", 4);
    let hero_ezzayn = find_portrait("ezzayn", 5);
    let hero_wolf = find_portrait("lobo", 6);
    let hero_golem = find_portrait("golem", 7);
    let hero_jfif = find_portrait("experimento", 8);
    let hero_paradox = find_portrait("paradoxo", 9);
    let bg_scene = find_portrait("vulc", portraits.len().saturating_sub(1));

    // Collect curated tokens for multi-page Print Sheets & Standees later
    let mut printable_tokens: Vec<(String, RgbaImage)> = Vec::new();
    let mut standee_art: Vec<(String, RgbaImage)> = Vec::new();

    // =========================================================================
    // SECTION 1: All Output Encoders (.webp, .png, .jpg q45/q95, .gif, .tif, .rptok)
    // =========================================================================
    {
        let sec = "01_All_Formats";
        let dir = suite.section_dir(sec);
        let comp = TokenComposition {
            overlay_width: 256,
            overlay_height: 256,
            portrait_transform: smart_auto_frame(
                &hero_primary.image,
                None,
                256,
                256,
                SmartFrameFocus::PortraitHead,
            )
            .transform,
            ..TokenComposition::default()
        };
        let token = compose_token_for_export_with_masks(
            &comp,
            Some(&gear_overlay),
            None,
            Some(&hero_primary.image),
            None,
            (256, 256),
        );

        for &fmt in OutputImageFormat::ALL {
            let p = dir.join(format!("hero_format_{}.{}", fmt.extension(), fmt.extension()));
            let res = write_image_file_with_quality(&token, fmt, 92, &p)
                .map_err(|e| e.to_string())
                .and_then(|()| {
                    let dec = open_rgba_image(&p)?;
                    let sz = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                    Ok((dec.dimensions(), sz))
                });
            match res {
                Ok(((w, h), sz)) => suite.record(
                    sec,
                    &format!("Format .{} (q92)", fmt.extension()),
                    w > 0 && h > 0 && sz > 200,
                    format!("{w}x{h}, {:.1} KB", sz as f64 / 1024.0),
                    Some(suite.rel(&p)),
                    !matches!(fmt, OutputImageFormat::Tif),
                ),
                Err(e) => suite.record(sec, &format!("Format .{}", fmt.extension()), false, e, None, false),
            }
        }

        // JPG Quality comparison (q40 vs q95)
        let p_low = dir.join("hero_jpg_q40.jpg");
        let p_hi = dir.join("hero_jpg_q95.jpg");
        let _ = write_image_file_with_quality(&token, OutputImageFormat::Jpg, 40, &p_low);
        let _ = write_image_file_with_quality(&token, OutputImageFormat::Jpg, 95, &p_hi);
        let s_low = fs::metadata(&p_low).map(|m| m.len()).unwrap_or(0);
        let s_hi = fs::metadata(&p_hi).map(|m| m.len()).unwrap_or(0);
        suite.record(
            sec,
            "JPG Quality Control (q40 < q95)",
            s_low > 500 && s_hi > s_low,
            format!("q40={s_low}B < q95={s_hi}B"),
            Some(suite.rel(&p_low)),
            true,
        );

        // MapTool .rptok integrity check (including accented & JFIF portraits!)
        for (label, port) in [
            ("Ezequias", hero_primary),
            ("Experimento_JFIF", hero_jfif),
            ("Paradoxo_Arcano", hero_paradox),
        ] {
            let mut c = comp.clone();
            c.portrait_transform = smart_auto_frame(
                &port.image,
                None,
                256,
                256,
                SmartFrameFocus::PortraitHead,
            )
            .transform;
            let tok = compose_token_for_export_with_masks(
                &c,
                Some(&gear_overlay),
                None,
                Some(&port.image),
                None,
                (256, 256),
            );
            let rptok = dir.join(format!("{label}.rptok"));
            let check = write_rptok_file(label, &tok, Some(&port.image), &rptok)
                .map_err(|e| e.to_string())
                .and_then(|()| verify_rptok_zip(&rptok));
            match check {
                Ok(info) => suite.record(
                    sec,
                    &format!("MapTool .rptok ({label})"),
                    true,
                    info,
                    Some(suite.rel(&rptok)),
                    false,
                ),
                Err(e) => suite.record(sec, &format!("MapTool .rptok ({label})"), false, e, None, false),
            }
        }
    }

    // =========================================================================
    // SECTION 2: Every Overlay Category + Normal/Base/Clipped/Unclipped/AutoCrop/BG
    // =========================================================================
    {
        let sec = "02_Overlay_Categories";
        let dir = suite.section_dir(sec);
        for (idx, (label, ov_path)) in overlay_paths.iter().enumerate() {
            let port = pick_portrait(idx);
            match load_overlay(ov_path) {
                Ok(ov) => {
                    let comp = TokenComposition {
                        overlay_width: 256,
                        overlay_height: 256,
                        // Classic "Base, ..." TokenTool overlays are opaque disc bases meant for Send-to-Back!
                        overlay_use_as_base: ov.name.to_ascii_lowercase().starts_with("base,"),
                        portrait_transform: smart_auto_frame(
                            &port.image,
                            None,
                            256,
                            256,
                            SmartFrameFocus::PortraitHead,
                        )
                        .transform,
                        ..TokenComposition::default()
                    };
                    let tok = compose_token_for_export_with_masks(
                        &comp,
                        Some(&ov),
                        None,
                        Some(&port.image),
                        None,
                        (256, 256),
                    );
                    let out = dir.join(format!("{idx:02}_{label}.webp"));
                    let ok = write_image_file_with_quality(&tok, OutputImageFormat::Webp, 90, &out).is_ok();
                    if printable_tokens.len() < 16 {
                        printable_tokens.push((format!("{}_{}", port.name, label), tok.clone()));
                    }
                    suite.record(
                        sec,
                        &format!("Overlay {label} + {}", port.name),
                        ok && tok.width() > 0 && tok.height() > 0,
                        format!("native {}x{} -> {}x{}", ov.native_width, ov.native_height, tok.width(), tok.height()),
                        Some(suite.rel(&out)),
                        true,
                    );
                }
                Err(e) => suite.record(sec, &format!("Overlay {label}"), false, format!("{e}"), None, false),
            }
        }

        // Mode variations: Send to Back (--base), Unclipped, Auto-Crop OFF, Background Scene + Solid Color
        let modes: [(&str, bool, bool, bool, bool); 4] = [
            ("Send_To_Back_Base", true, true, true, false),
            ("Unclipped_Canvas", false, false, true, false),
            ("AutoCrop_Disabled", false, true, false, false),
            ("With_Scene_Background_And_Color", false, true, true, true),
        ];
        for (mname, base, clip, autocrop, use_bg) in modes {
            let mut comp = TokenComposition {
                overlay_width: 256,
                overlay_height: 256,
                overlay_use_as_base: base,
                clip_portrait: clip,
                auto_crop_export: autocrop,
                background_color: [32, 14, 48, 255],
                ..TokenComposition::default()
            };
            let masks = if use_bg {
                let (em, _) = smart_ai_remove_bg(&hero_knight.image, None, 0.50);
                PortraitMasks {
                    erase_mask: Some(em),
                    popout_mask: None,
                }
            } else {
                PortraitMasks::default()
            };
            comp.portrait_transform = smart_auto_frame(
                &hero_knight.image,
                masks.erase_mask.as_ref(),
                256,
                256,
                SmartFrameFocus::PortraitHead,
            )
            .transform;
            if use_bg {
                comp.background_transform = LayerTransform::fit_to_frame(
                    bg_scene.image.width(),
                    bg_scene.image.height(),
                    256,
                    256,
                    true,
                );
            }
            let tok = compose_token_for_export_with_masks(
                &comp,
                Some(&gear_overlay),
                if use_bg { Some(&bg_scene.image) } else { None },
                Some(&hero_knight.image),
                Some(&masks),
                (340, 340),
            );
            let out = dir.join(format!("mode_{mname}.png"));
            let ok = write_image_file_with_quality(&tok, OutputImageFormat::Png, 95, &out).is_ok();
            suite.record(
                sec,
                mname,
                ok && tok.width() > 0,
                format!("{}x{}", tok.width(), tok.height()),
                Some(suite.rel(&out)),
                true,
            );
        }
    }

    // =========================================================================
    // SECTION 3: Overlay Tinting (7 Faction Swatches + HSL Shifts + Inner Ring Shadow)
    // =========================================================================
    {
        let sec = "03_Border_Tints_Shadows";
        let dir = suite.section_dir(sec);
        for (idx, &(swatch_name, rgba)) in FACTION_TINT_SWATCHES.iter().enumerate() {
            let port = pick_portrait(idx + 2);
            let comp = TokenComposition {
                overlay_width: 256,
                overlay_height: 256,
                overlay_tint: OverlayTint {
                    tint_color: rgba,
                    inner_shadow_opacity: 0.55,
                    inner_shadow_blur: 8.0,
                    ..OverlayTint::default()
                },
                portrait_transform: smart_auto_frame(
                    &port.image,
                    None,
                    256,
                    256,
                    SmartFrameFocus::PortraitHead,
                )
                .transform,
                ..TokenComposition::default()
            };
            let tok = compose_token_for_export_with_masks(
                &comp,
                Some(&gear_overlay),
                None,
                Some(&port.image),
                None,
                (256, 256),
            );
            let out = dir.join(format!("faction_{idx:02}_{swatch_name}.png"));
            let ok = write_image_file_with_quality(&tok, OutputImageFormat::Png, 95, &out).is_ok();
            suite.record(
                sec,
                &format!("Faction {swatch_name} + Inner Shadow"),
                ok,
                format!("rgba={rgba:?}"),
                Some(suite.rel(&out)),
                true,
            );
        }

        // HSL hue sweep & inner shadow intensity ladder
        for (hue, sat, inner_op) in [
            (-120.0f32, 1.4f32, 0.0f32),
            (-45.0, 1.3, 0.35),
            (60.0, 1.5, 0.65),
            (150.0, 1.6, 0.90),
        ] {
            let comp = TokenComposition {
                overlay_width: 256,
                overlay_height: 256,
                overlay_tint: OverlayTint {
                    hue_shift_deg: hue,
                    saturation: sat,
                    brightness: 0.05,
                    tint_color: [220, 130, 50, 120],
                    inner_shadow_opacity: inner_op,
                    inner_shadow_blur: 10.0,
                },
                portrait_transform: smart_auto_frame(
                    &hero_fred.image,
                    None,
                    256,
                    256,
                    SmartFrameFocus::PortraitHead,
                )
                .transform,
                ..TokenComposition::default()
            };
            let tok = compose_token_for_export_with_masks(
                &comp,
                Some(&gear_overlay),
                None,
                Some(&hero_fred.image),
                None,
                (256, 256),
            );
            let out = dir.join(format!("hsl_hue{hue:+.0}_shadow{:.0}.png", inner_op * 100.0));
            let ok = write_image_file_with_quality(&tok, OutputImageFormat::Png, 95, &out).is_ok();
            suite.record(
                sec,
                &format!("HSL Hue {hue:+.0}°, InnerShadow {inner_op:.2}"),
                ok,
                format!("{}x{}", tok.width(), tok.height()),
                Some(suite.rel(&out)),
                true,
            );
        }
    }

    // =========================================================================
    // SECTION 4: Portrait Tone Grading, Effects & Quick Transforms
    // =========================================================================
    {
        let sec = "04_Portrait_Effects_Transforms";
        let dir = suite.section_dir(sec);
        let fx_cases: Vec<(&str, PortraitEffects, LayerTransform)> = vec![
            (
                "Ghost_Spectral",
                PortraitEffects {
                    saturation: -0.75,
                    brightness: 0.15,
                    glow_level: 0.55,
                    tint_color: [90, 235, 255, 135],
                    opacity: 0.92,
                    ..PortraitEffects::default()
                },
                LayerTransform::default(),
            ),
            (
                "Petrified_Stone_Statue",
                PortraitEffects {
                    grayscale: true,
                    contrast: 0.45,
                    brightness: -0.05,
                    ..PortraitEffects::default()
                },
                LayerTransform::default(),
            ),
            (
                "Shadow_Inverted",
                PortraitEffects {
                    invert: true,
                    contrast: 0.20,
                    ..PortraitEffects::default()
                },
                LayerTransform::default(),
            ),
            (
                "Warm_Crimson_Rage",
                PortraitEffects {
                    hue_shift_deg: -18.0,
                    saturation: 0.45,
                    contrast: 0.25,
                    tint_color: [220, 45, 30, 85],
                    ..PortraitEffects::default()
                },
                LayerTransform::default(),
            ),
            (
                "Soft_Dream_Blur",
                PortraitEffects {
                    blur_radius: 4.5,
                    glow_level: 0.35,
                    ..PortraitEffects::default()
                },
                LayerTransform::default(),
            ),
            (
                "Outer_Drop_Shadow_Unclipped",
                PortraitEffects {
                    outer_shadow_opacity: 0.85,
                    outer_shadow_blur: 10.0,
                    ..PortraitEffects::default()
                },
                LayerTransform::default(),
            ),
            (
                "Flip_Horizontal",
                PortraitEffects::default(),
                LayerTransform {
                    flip_x: true,
                    ..LayerTransform::default()
                },
            ),
            (
                "Flip_Vertical",
                PortraitEffects::default(),
                LayerTransform {
                    flip_y: true,
                    ..LayerTransform::default()
                },
            ),
            (
                "Rotate_90_CW",
                PortraitEffects::default(),
                LayerTransform {
                    rotation_deg: 90.0,
                    ..LayerTransform::default()
                },
            ),
            (
                "Rotate_25_Tilt",
                PortraitEffects::default(),
                LayerTransform {
                    rotation_deg: 25.0,
                    ..LayerTransform::default()
                },
            ),
        ];

        for (cname, fx, tf_delta) in fx_cases {
            let mut tf = smart_auto_frame(
                &hero_viktor.image,
                None,
                256,
                256,
                SmartFrameFocus::PortraitHead,
            )
            .transform;
            tf.flip_x = tf_delta.flip_x;
            tf.flip_y = tf_delta.flip_y;
            tf.rotation_deg = tf_delta.rotation_deg;
            let comp = TokenComposition {
                overlay_width: 256,
                overlay_height: 256,
                portrait_effects: fx,
                portrait_transform: tf,
                ..TokenComposition::default()
            };

            let tok = compose_token_for_export_with_masks(
                &comp,
                Some(&gear_overlay),
                None,
                Some(&hero_viktor.image),
                None,
                (256, 256),
            );
            let out = dir.join(format!("fx_{cname}.png"));
            let ok = write_image_file_with_quality(&tok, OutputImageFormat::Png, 95, &out).is_ok();
            suite.record(sec, cname, ok, format!("{}x{}", tok.width(), tok.height()), Some(suite.rel(&out)), true);
        }
    }

    // =========================================================================
    // SECTION 5: Smart Head Auto-Framing + All Background Removal Engines
    // =========================================================================
    {
        let sec = "05_Smart_Frame_And_BG_Removal";
        let dir = suite.section_dir(sec);

        // Compare PortraitHead vs UpperBody vs FullSubject on real characters
        for (pname, port) in [
            ("Ezequias", hero_primary),
            ("Rhond", hero_rhond),
            ("Golem", hero_golem),
            ("Lobo", hero_wolf),
        ] {
            for (flabel, focus) in [
                ("Head", SmartFrameFocus::PortraitHead),
                ("Bust", SmartFrameFocus::UpperBody),
                ("Full", SmartFrameFocus::FullSubject),
            ] {
                let res = smart_auto_frame(&port.image, None, 256, 256, focus);
                let comp = TokenComposition {
                    overlay_width: 256,
                    overlay_height: 256,
                    portrait_transform: res.transform,
                    ..TokenComposition::default()
                };
                let tok = compose_token_for_export_with_masks(
                    &comp,
                    Some(&gear_overlay),
                    None,
                    Some(&port.image),
                    None,
                    (256, 256),
                );
                let out = dir.join(format!("smartframe_{pname}_{flabel}.png"));
                let ok = write_image_file_with_quality(&tok, OutputImageFormat::Png, 95, &out).is_ok();
                suite.record(
                    sec,
                    &format!("SmartFrame {pname} ({flabel})"),
                    ok,
                    format!("scale={:.2}, focal=({:.0},{:.0})", res.transform.scale, res.focal_center[0], res.focal_center[1]),
                    Some(suite.rel(&out)),
                    true,
                );
            }
        }

        // Compare ALL 4 background removal methods on real RPG portraits
        for (pname, port) in [
            ("Knight", hero_knight),
            ("Frederick", hero_fred),
            ("Ezzayn", hero_ezzayn),
            ("Experimento_JFIF", hero_jfif),
        ] {
            // 1. Auto-Corner Flood Fill
            let m_auto = auto_corner_remove_bg(&port.image, 22.0, 1.5);
            // 2. Smart AI Cutout (built-in MRF / ONNX)
            let (m_ai, backend) = smart_ai_remove_bg(&port.image, Some(&paths.ai_models_dir()), 0.50);
            // 3. Magic Wand Contiguous from top-left pixel (2, 2)
            let mut m_wand = GrayImage::from_pixel(port.image.width(), port.image.height(), Luma([0u8]));
            magic_wand_mask(&port.image, &mut m_wand, 2, 2, 24.0, true, true, 1.5);
            // 4. Manual Erase + Restore Brush stroke on mask
            let mut m_brush = m_ai.clone();
            let p0 = (port.image.width() as f32 * 0.12, port.image.height() as f32 * 0.12);
            let p1 = (port.image.width() as f32 * 0.22, port.image.height() as f32 * 0.20);
            paint_mask_stroke(&mut m_brush, p0, p1, port.image.width() as f32 * 0.12, 0.7, 255);
            let pc = (port.image.width() as f32 * 0.50, port.image.height() as f32 * 0.45);
            paint_mask_stroke(&mut m_brush, pc, pc, port.image.width() as f32 * 0.15, 0.8, 0);

            // Save Smart AI cutout portrait for Paper Standees!
            let ai_cutout_rgba = tokentool_core::apply_erase_mask(&port.image, &m_ai, true);
            standee_art.push((pname.to_string(), ai_cutout_rgba));

            for (method, mask) in [
                ("AutoCorner", m_auto),
                ("SmartAI", m_ai),
                ("MagicWand", m_wand),
                ("BrushEdited", m_brush),
            ] {
                let masks = PortraitMasks {
                    erase_mask: Some(mask),
                    popout_mask: None,
                };
                let comp = TokenComposition {
                    overlay_width: 256,
                    overlay_height: 256,
                    portrait_transform: smart_auto_frame(
                        &port.image,
                        masks.erase_mask.as_ref(),
                        256,
                        256,
                        SmartFrameFocus::PortraitHead,
                    )
                    .transform,
                    ..TokenComposition::default()
                };
                let cutout_only = compose_foundry_dynamic_subject(&comp, &port.image, Some(&masks), 256, 0.86);
                let out = dir.join(format!("bg_{pname}_{method}.png"));
                let ok = write_image_file_with_quality(&cutout_only, OutputImageFormat::Png, 95, &out).is_ok();
                suite.record(
                    sec,
                    &format!("BG Remove {pname} ({method})"),
                    ok,
                    if method == "SmartAI" { backend.clone() } else { "mask applied".to_string() },
                    Some(suite.rel(&out)),
                    true,
                );
            }
        }
    }

    // =========================================================================
    // SECTION 6: Pop-Out ("3D Frame Break") — Clean Parabolic Auto Pop-Out + 3D Contact Shadow
    // =========================================================================
    {
        let sec = "06_PopOut_3D_Frame_Break";
        let dir = suite.section_dir(sec);
        let gold_frame = generate_procedural_overlay(&ProceduralFrameSpec::preset_gold_bevel());
        let neon_frame = generate_procedural_overlay(&ProceduralFrameSpec::preset_arcane_neon());
        let tormenta_ov = overlay_paths
            .iter()
            .find(|(lbl, _)| lbl.contains("Tormenta") && lbl.contains("1q"))
            .and_then(|(_, p)| load_overlay(p).ok())
            .unwrap_or_else(|| gear_overlay.clone());

        for (pname, port, ov, lift_px, zoom_boost) in [
            ("Knight_Gold_3DPopout", hero_knight, &gold_frame, 26.0f64, 1.12f64),
            ("Viktor_Neon_3DPopout", hero_viktor, &neon_frame, 30.0, 1.10),
            ("Lobo_Tormenta_3DPopout", hero_wolf, &tormenta_ov, 22.0, 1.05),
            ("Golem_Gear_3DPopout", hero_golem, &gear_overlay, 24.0, 1.08),
            ("Experimento_Gold_3DPopout", hero_jfif, &gold_frame, 20.0, 1.05),
        ] {
            let (erase_mask, _) = smart_ai_remove_bg(&port.image, Some(&paths.ai_models_dir()), 0.52);
            let frame_res = smart_auto_frame(
                &port.image,
                Some(&erase_mask),
                256,
                256,
                SmartFrameFocus::PortraitHead,
            );

            let mut tf = frame_res.transform;
            tf.scale *= zoom_boost;
            tf.translate_y -= lift_px;
            let comp = TokenComposition {
                overlay_width: 256,
                overlay_height: 256,
                portrait_transform: tf,
                overlay_tint: OverlayTint {
                    inner_shadow_opacity: 0.45,
                    ..OverlayTint::default()
                },
                portrait_effects: PortraitEffects {
                    outer_shadow_opacity: 0.48,
                    ..PortraitEffects::default()
                },
                ..TokenComposition::default()
            };

            let (extra_erase, pop_mask) =
                compute_auto_popout_mask(&port.image, Some(&erase_mask), &comp);
            let masks = PortraitMasks {
                erase_mask: extra_erase.or(Some(erase_mask)),
                popout_mask: Some(pop_mask),
            };

            let tok = compose_token_for_export_with_masks(
                &comp,
                Some(ov),
                None,
                Some(&port.image),
                Some(&masks),
                (256, 256),
            );
            let out = dir.join(format!("popout_{pname}.png"));
            let ok = write_image_file_with_quality(&tok, OutputImageFormat::Png, 95, &out).is_ok();
            printable_tokens.push((format!("PopOut_{pname}"), tok.clone()));
            suite.record(
                sec,
                pname,
                ok && tok.height() >= 256,
                format!("3D Auto Pop-Out + contact shadow ({}x{})", tok.width(), tok.height()),
                Some(suite.rel(&out)),
                true,
            );
        }
    }

    // =========================================================================
    // SECTION 7: Badges (All 5 Corners) & Swarm Variant Exporters (1..6 & A..F)
    // =========================================================================
    {
        let sec = "07_Badges_And_Swarms";
        let dir = suite.section_dir(sec);
        let corners: [(BadgeCorner, &str, &str, [u8; 4]); 5] = [
            (BadgeCorner::TopLeft, "TopLeft", "1", [195, 32, 36, 245]),
            (BadgeCorner::TopRight, "TopRight", "A", [36, 115, 215, 245]),
            (BadgeCorner::BottomLeft, "BottomLeft", "99", [34, 150, 72, 245]),
            (BadgeCorner::BottomRight, "BottomRight", "★", [145, 58, 215, 245]),
            (BadgeCorner::BottomCenter, "BottomCenter", "BOSS", [200, 140, 24, 245]),
        ];
        for (corner, cname, text, bg) in corners {
            let comp = TokenComposition {
                overlay_width: 256,
                overlay_height: 256,
                badge: TokenBadge {
                    enabled: true,
                    text: text.to_string(),
                    corner,
                    bg_color: bg,
                    text_color: [255, 255, 255, 255],
                    outline_color: [248, 224, 130, 255],
                    size_ratio: 0.27,
                },
                portrait_transform: smart_auto_frame(
                    &hero_golem.image,
                    None,
                    256,
                    256,
                    SmartFrameFocus::PortraitHead,
                )
                .transform,
                ..TokenComposition::default()
            };
            let tok = compose_token_for_export_with_masks(
                &comp,
                Some(&gear_overlay),
                None,
                Some(&hero_golem.image),
                None,
                (256, 256),
            );
            let out = dir.join(format!("badge_{cname}.png"));
            let ok = write_image_file_with_quality(&tok, OutputImageFormat::Png, 95, &out).is_ok();
            suite.record(sec, &format!("Badge {cname} ({text})"), ok, format!("{}x{}", tok.width(), tok.height()), Some(suite.rel(&out)), true);
        }

        // Numeric Swarm 1..6 (Enxame de Escaravelhos!)
        let swarm_port = find_portrait("enxame", 10);
        let comp = TokenComposition {
            overlay_width: 256,
            overlay_height: 256,
            badge: TokenBadge {
                enabled: true,
                ..TokenBadge::default()
            },
            overlay_tint: OverlayTint {
                inner_shadow_opacity: 0.45,
                ..OverlayTint::default()
            },
            portrait_transform: smart_auto_frame(
                &swarm_port.image,
                None,
                256,
                256,
                SmartFrameFocus::PortraitHead,
            )
            .transform,
            ..TokenComposition::default()
        };

        let swarm_num_dir = dir.join("swarm_numeric_1_6");
        let num_res = export_swarm_variants(
            &comp,
            Some(&gear_overlay),
            None,
            Some(&swarm_port.image),
            None,
            (256, 256),
            &swarm_num_dir,
            "Escaravelho",
            OutputImageFormat::Png,
            6,
            false,
            false,
        );
        match num_res {
            Ok(files) => {
                for f in &files {
                    suite.record(
                        sec,
                        &format!("Swarm Numeric {}", f.file_name().unwrap_or_default().to_string_lossy()),
                        f.is_file(),
                        "generated".to_string(),
                        Some(suite.rel(f)),
                        true,
                    );
                }
            }
            Err(e) => suite.record(sec, "Swarm Numeric 1..6", false, format!("{e}"), None, false),
        }

        // Letter Swarm A..F with automatic Faction Tint Cycling!
        let swarm_alpha_dir = dir.join("swarm_letters_tinted_A_F");
        let alpha_res = export_swarm_variants(
            &comp,
            Some(&gear_overlay),
            None,
            Some(&hero_wolf.image),
            None,
            (256, 256),
            &swarm_alpha_dir,
            "LoboInvernal",
            OutputImageFormat::Png,
            6,
            true,
            true,
        );
        match alpha_res {
            Ok(files) => {
                for f in &files {
                    suite.record(
                        sec,
                        &format!("Swarm Tinted {}", f.file_name().unwrap_or_default().to_string_lossy()),
                        f.is_file(),
                        "letter + faction tint cycle".to_string(),
                        Some(suite.rel(f)),
                        true,
                    );
                }
            }
            Err(e) => suite.record(sec, "Swarm Tinted A..F", false, format!("{e}"), None, false),
        }
    }

    // =========================================================================
    // SECTION 8: Procedural Vector Frame Studio (ALL 6 Shapes × 5 Fill Styles + 6 Presets + 2-Layer .PSD Roundtrip)
    // =========================================================================
    {
        let sec = "08_Procedural_Frames_PSD";
        let dir = suite.section_dir(sec);

        // A. All 6 Built-in Presets saved as real 2-layer .psd, reloaded via load_overlay, and rendered with real portraits!
        for (idx, (pname, mut spec)) in ProceduralFrameSpec::all_presets().into_iter().enumerate() {
            spec.size = 256;
            let generated = generate_procedural_overlay(&spec);
            let psd_path = dir.join(format!("preset_{idx:02}_{}.psd", clean_file_name(pname)));
            let roundtrip = write_tokentool_psd(&generated, &psd_path)
                .map_err(|e| e.to_string())
                .and_then(|()| load_overlay(&psd_path).map_err(|e| e.to_string()));
            match roundtrip {
                Ok(reloaded) => {
                    let exact = reloaded.overlay_rgba.as_raw() == generated.overlay_rgba.as_raw()
                        && reloaded.mask_alpha.as_raw() == generated.mask_alpha.as_raw();
                    let port = pick_portrait(idx + 4);
                    let comp = TokenComposition {
                        overlay_width: 256,
                        overlay_height: 256,
                        portrait_transform: smart_auto_frame(
                            &port.image,
                            None,
                            256,
                            256,
                            SmartFrameFocus::PortraitHead,
                        )
                        .transform,
                        ..TokenComposition::default()
                    };
                    let tok = compose_token_for_export_with_masks(
                        &comp,
                        Some(&reloaded),
                        None,
                        Some(&port.image),
                        None,
                        (256, 256),
                    );
                    let png_out = dir.join(format!("preset_{idx:02}_{}_token.png", clean_file_name(pname)));
                    let _ = write_image_file_with_quality(&tok, OutputImageFormat::Png, 95, &png_out);
                    printable_tokens.push((format!("Frame_{pname}"), tok));
                    let psd_kb = fs::metadata(&psd_path).map(|m| m.len() as f64 / 1024.0).unwrap_or(0.0);
                    suite.record(
                        sec,
                        &format!("Preset '{pname}' (.psd roundtrip + render)"),
                        exact,
                        format!("2-layer PSD {psd_kb:.1} KB, pixel-exact={exact}"),
                        Some(suite.rel(&png_out)),
                        true,
                    );
                }
                Err(e) => suite.record(sec, &format!("Preset '{pname}'"), false, e, None, false),
            }
        }

        // B. Full 6 Shapes × 5 Fill Styles Matrix = 30 distinct procedural frames!
        let palette = [
            ([230, 175, 55, 255], [98, 52, 16, 255]),
            ([62, 232, 255, 255], [58, 70, 235, 255]),
            ([215, 45, 65, 255], [64, 12, 24, 255]),
            ([55, 210, 118, 255], [16, 72, 46, 255]),
            ([185, 78, 245, 255], [52, 18, 92, 255]),
        ];
        for (si, shape) in FrameShape::ALL.iter().enumerate() {
            for (fi, style) in FrameFillStyle::ALL.iter().enumerate() {
                let (c1, c2) = palette[fi % palette.len()];
                let spec = ProceduralFrameSpec {
                    name: format!("{:?}_{:?}", shape, style),
                    shape: *shape,
                    size: 192,
                    ring_thickness: 0.13,
                    corner_radius: 0.22,
                    fill_style: *style,
                    primary_color: c1,
                    secondary_color: c2,
                    gradient_angle_deg: 35.0 + (si as f32) * 30.0,
                    outer_stroke_px: 2.5,
                    outer_stroke_color: [24, 20, 22, 255],
                    inner_stroke_px: 2.0,
                    inner_stroke_color: [240, 225, 170, 255],
                    double_ring: (si + fi) % 2 == 0,
                    drop_shadow: *style != FrameFillStyle::NeonGlow,
                };
                let ov = generate_procedural_overlay(&spec);
                let port = pick_portrait(si * 5 + fi);
                let comp = TokenComposition {
                    overlay_width: 192,
                    overlay_height: 192,
                    portrait_transform: smart_auto_frame(
                        &port.image,
                        None,
                        192,
                        192,
                        SmartFrameFocus::PortraitHead,
                    )
                    .transform,
                    ..TokenComposition::default()
                };
                let tok = compose_token_for_export_with_masks(
                    &comp,
                    Some(&ov),
                    None,
                    Some(&port.image),
                    None,
                    (192, 192),
                );
                let out = dir.join(format!("matrix_{si}_{fi}_{:?}_{:?}.png", shape, style));
                let ok = write_image_file_with_quality(&tok, OutputImageFormat::Png, 95, &out).is_ok();
                suite.record(
                    sec,
                    &format!("Matrix {} × {}", shape.label(), style.label()),
                    ok && ov.mask_alpha.get_pixel(96, 96)[0] == 0 && ov.mask_alpha.get_pixel(0, 0)[0] == 255,
                    format!("{}x{}", tok.width(), tok.height()),
                    Some(suite.rel(&out)),
                    true,
                );
            }
        }
    }

    // =========================================================================
    // SECTION 9: Foundry VTT Dynamic Token Rings & .ttstyle Style Presets
    // =========================================================================
    {
        let sec = "09_Foundry_Rings_And_Presets";
        let dir = suite.section_dir(sec);

        for (pname, port, sz) in [
            ("Ezequias_512", hero_primary, 512u32),
            ("Frederick_256", hero_fred, 256),
            ("Viktor_256", hero_viktor, 256),
            ("Knight_256", hero_knight, 256),
            ("Rhond_256", hero_rhond, 256),
            ("Golem_256", hero_golem, 256),
        ] {
            let (em, _) = smart_ai_remove_bg(&port.image, Some(&paths.ai_models_dir()), 0.50);
            let masks = PortraitMasks {
                erase_mask: Some(em),
                popout_mask: None,
            };
            let comp = TokenComposition {
                overlay_width: sz,
                overlay_height: sz,
                portrait_transform: smart_auto_frame(
                    &port.image,
                    masks.erase_mask.as_ref(),
                    sz,
                    sz,
                    SmartFrameFocus::PortraitHead,
                )
                .transform,
                ..TokenComposition::default()
            };
            let ring = compose_foundry_dynamic_subject(&comp, &port.image, Some(&masks), sz, 0.80);
            let out = dir.join(format!("foundry_ring_{pname}.webp"));
            let ok = write_image_file_with_quality(&ring, OutputImageFormat::Webp, 95, &out).is_ok();
            // Corners must be transparent (alpha == 0) so Foundry Dynamic Ring draws cleanly around subject
            let corner_trans = ring.get_pixel(0, 0)[3] == 0 && ring.get_pixel(sz - 1, 0)[3] == 0;
            suite.record(
                sec,
                &format!("Foundry Dynamic Ring {pname}"),
                ok && corner_trans && ring.dimensions() == (sz, sz),
                format!("{sz}x{sz}, transparent_margin={corner_trans}"),
                Some(suite.rel(&out)),
                true,
            );
        }

        // .ttstyle Style Preset round-trip
        let comp = TokenComposition {
            overlay_width: 256,
            overlay_height: 256,
            overlay_tint: OverlayTint {
                tint_color: [180, 40, 220, 175],
                inner_shadow_opacity: 0.60,
                ..OverlayTint::default()
            },
            badge: TokenBadge {
                enabled: true,
                text: "B".to_string(),
                ..TokenBadge::default()
            },
            ..TokenComposition::default()
        };
        let save_opts = SaveOptions::default();
        let preset = StylePreset::from_current("Tormenta_Arcane_Boss".to_string(), &comp, &save_opts);
        let preset_path = dir.join("Tormenta_Arcane_Boss.ttstyle");
        let pcheck = save_style_preset(&preset_path, &preset)
            .map_err(|e| e.to_string())
            .and_then(|()| load_style_preset(&preset_path).map_err(|e| e.to_string()));
        match pcheck {
            Ok(loaded) => {
                let matches = loaded.name == preset.name
                    && loaded.overlay_tint.tint_color == preset.overlay_tint.tint_color
                    && loaded.badge.text == "B";
                suite.record(
                    sec,
                    "Style Preset .ttstyle Round-Trip",
                    matches,
                    format!("saved & reloaded '{}'", loaded.name),
                    Some(suite.rel(&preset_path)),
                    false,
                );
            }
            Err(e) => suite.record(sec, "Style Preset .ttstyle Round-Trip", false, e, None, false),
        }
    }

    // =========================================================================
    // SECTION 10: Parallel Batch Token Factory (ALL Real User Portraits -> Folder & ZIP)
    // =========================================================================
    {
        let sec = "10_Batch_Factory";
        let dir = suite.section_dir(sec);
        let batch_items: Vec<BatchInputItem> = portraits
            .iter()
            .map(|p| BatchInputItem {
                name: clean_file_name(&p.name),
                portrait: p.image.clone(),
                transform: smart_auto_frame(
                    &p.image,
                    None,
                    256,
                    256,
                    SmartFrameFocus::PortraitHead,
                )
                .transform,
                masks: None,
            })
            .collect();

        let comp = TokenComposition {
            overlay_width: 256,
            overlay_height: 256,
            overlay_tint: OverlayTint {
                inner_shadow_opacity: 0.45,
                ..OverlayTint::default()
            },
            ..TokenComposition::default()
        };

        // 1. Export ALL real portraits into a folder as WebP
        let folder_out = dir.join("all_portraits_webp");
        let n_dir = run_batch_export(
            &batch_items,
            &comp,
            Some(&gear_overlay),
            None,
            OutputImageFormat::Webp,
            &BatchOutputTarget::Directory(folder_out.clone()),
        );
        match n_dir {
            Ok(n) => {
                // Show first 8 batch tokens in gallery
                let mut sample_rel = None;
                if let Ok(rd) = fs::read_dir(&folder_out) {
                    let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
                    files.sort();
                    sample_rel = files.first().map(|f| suite.rel(f));
                    for f in files.iter().take(8) {
                        suite.record(
                            sec,
                            &format!("Batch Item {}", f.file_name().unwrap_or_default().to_string_lossy()),
                            f.is_file(),
                            "Smart-Framed parallel WebP".to_string(),
                            Some(suite.rel(f)),
                            true,
                        );
                    }
                }
                suite.record(
                    sec,
                    "Batch Directory Export (ALL user portraits)",
                    n == batch_items.len(),
                    format!("exported {n}/{} WebP tokens in parallel", batch_items.len()),
                    sample_rel,
                    false,
                );
            }
            Err(e) => suite.record(sec, "Batch Directory Export", false, format!("{e}"), None, false),
        }

        // 2. Export ALL real portraits into a ZIP archive as PNG
        let zip_out = dir.join("all_portraits_png.zip");
        let n_zip = run_batch_export(
            &batch_items,
            &comp,
            Some(&gear_overlay),
            None,
            OutputImageFormat::Png,
            &BatchOutputTarget::ZipArchive(zip_out.clone()),
        );
        match n_zip {
            Ok(n) => {
                let entries = count_zip_entries(&zip_out).unwrap_or(0);
                let mb = fs::metadata(&zip_out).map(|m| m.len() as f64 / (1024.0 * 1024.0)).unwrap_or(0.0);
                suite.record(
                    sec,
                    "Batch ZIP Archive Export (ALL user portraits)",
                    n == batch_items.len() && entries == batch_items.len(),
                    format!("{entries} PNGs in ZIP ({mb:.2} MB)"),
                    Some(suite.rel(&zip_out)),
                    false,
                );
            }
            Err(e) => suite.record(sec, "Batch ZIP Archive Export", false, format!("{e}"), None, false),
        }
    }

    // =========================================================================
    // SECTION 11: 300 DPI Printable Token Sheets & Folded Paper Standees (7 Variations!)
    // =========================================================================
    {
        let sec = "11_Printable_PDFs_And_Standees";
        let dir = suite.section_dir(sec);

        // Ensure plenty of standee artwork from real characters
        for p in [hero_primary, hero_viktor, hero_rhond, hero_wolf, hero_golem] {
            if standee_art.len() < 10 {
                let (em, _) = smart_ai_remove_bg(&p.image, Some(&paths.ai_models_dir()), 0.50);
                standee_art.push((p.name.clone(), tokentool_core::apply_erase_mask(&p.image, &em, true)));
            }
        }

        // Sheet 1: A4 Flat 1" Medium Tokens (24 tokens)
        let items_s1: Vec<PrintSheetItem> = printable_tokens
            .iter()
            .take(12)
            .map(|(n, img)| PrintSheetItem {
                name: n.clone(),
                image: img.clone(),
                copies: 2,
                size_mm: None,
            })
            .collect();
        let cfg_s1 = PrintSheetConfig {
            mode: PrintLayoutMode::FlatTokens,
            paper: PaperSize::A4,
            landscape: false,
            default_size_mm: 25.4,
            bleed_mm: 1.0,
            draw_cut_guides: true,
            ..PrintSheetConfig::default()
        };
        run_pdf_sheet_case(&mut suite, sec, &dir, "01_A4_1in_Medium_Tokens.pdf", &items_s1, &cfg_s1);

        // Sheet 2: US Letter 2" Large Monsters
        let items_s2: Vec<PrintSheetItem> = printable_tokens
            .iter()
            .take(6)
            .map(|(n, img)| PrintSheetItem {
                name: n.clone(),
                image: img.clone(),
                copies: 2,
                size_mm: Some(50.8),
            })
            .collect();
        let cfg_s2 = PrintSheetConfig {
            mode: PrintLayoutMode::FlatTokens,
            paper: PaperSize::UsLetter,
            landscape: false,
            default_size_mm: 50.8,
            bleed_mm: 1.5,
            draw_cut_guides: true,
            ..PrintSheetConfig::default()
        };
        run_pdf_sheet_case(&mut suite, sec, &dir, "02_Letter_2in_Large_Tokens.pdf", &items_s2, &cfg_s2);

        // Sheet 3: Multi-Page Mixed Encounter (1" Minions + 2" Brutes + 3" Huge + 4" Gargantuan Boss!)
        let mut items_s3 = Vec::new();
        if let Some((n, img)) = printable_tokens.first() {
            items_s3.push(PrintSheetItem { name: format!("{n}_Minion"), image: img.clone(), copies: 18, size_mm: Some(25.4) });
        }
        if let Some((n, img)) = printable_tokens.get(1) {
            items_s3.push(PrintSheetItem { name: format!("{n}_Large"), image: img.clone(), copies: 6, size_mm: Some(50.8) });
        }
        if let Some((n, img)) = printable_tokens.get(2) {
            items_s3.push(PrintSheetItem { name: format!("{n}_Huge"), image: img.clone(), copies: 3, size_mm: Some(76.2) });
        }
        if let Some((n, img)) = printable_tokens.get(3) {
            items_s3.push(PrintSheetItem { name: format!("{n}_Gargantuan"), image: img.clone(), copies: 1, size_mm: Some(101.6) });
        }
        let cfg_s3 = PrintSheetConfig {
            mode: PrintLayoutMode::FlatTokens,
            paper: PaperSize::A4,
            landscape: false,
            default_size_mm: 25.4,
            bleed_mm: 1.0,
            draw_cut_guides: true,
            ..PrintSheetConfig::default()
        };
        run_pdf_sheet_case(&mut suite, sec, &dir, "03_A4_Mixed_Sizes_Multipage.pdf", &items_s3, &cfg_s3);

        // Sheet 4: A4 Landscape Tokens (No Bleed, No Guides)
        let cfg_s4 = PrintSheetConfig {
            mode: PrintLayoutMode::FlatTokens,
            paper: PaperSize::A4,
            landscape: true,
            default_size_mm: 25.4,
            bleed_mm: 0.0,
            draw_cut_guides: false,
            ..PrintSheetConfig::default()
        };
        run_pdf_sheet_case(&mut suite, sec, &dir, "04_A4_Landscape_NoGuides.pdf", &items_s1, &cfg_s4);

        // Sheet 5: A4 Folded Paper Standees — Dark Silhouette Back (1" Medium Minis!)
        let items_st: Vec<PrintSheetItem> = standee_art
            .iter()
            .take(8)
            .map(|(n, img)| PrintSheetItem {
                name: n.clone(),
                image: img.clone(),
                copies: 2,
                size_mm: Some(25.4),
            })
            .collect();
        let cfg_s5 = PrintSheetConfig {
            mode: PrintLayoutMode::PaperStandees,
            paper: PaperSize::A4,
            landscape: false,
            default_size_mm: 25.4,
            draw_cut_guides: true,
            silhouette_back: true,
            ..PrintSheetConfig::default()
        };
        run_pdf_sheet_case(&mut suite, sec, &dir, "05_A4_Standees_SilhouetteBack.pdf", &items_st, &cfg_s5);

        // Sheet 6: A4 Folded Paper Standees — Full-Color 1:1 Mirrored Back!
        let cfg_s6 = PrintSheetConfig {
            mode: PrintLayoutMode::PaperStandees,
            paper: PaperSize::A4,
            landscape: false,
            default_size_mm: 25.4,
            draw_cut_guides: true,
            silhouette_back: false,
            standee_base_color: [72, 22, 28],
            ..PrintSheetConfig::default()
        };
        run_pdf_sheet_case(&mut suite, sec, &dir, "06_A4_Standees_ColorBack.pdf", &items_st, &cfg_s6);

        // Sheet 7: US Letter Landscape 2" Large Boss Paper Standees!
        let items_st_lg: Vec<PrintSheetItem> = standee_art
            .iter()
            .take(4)
            .map(|(n, img)| PrintSheetItem {
                name: n.clone(),
                image: img.clone(),
                copies: 1,
                size_mm: Some(50.8),
            })
            .collect();
        let cfg_s7 = PrintSheetConfig {
            mode: PrintLayoutMode::PaperStandees,
            paper: PaperSize::UsLetter,
            landscape: true,
            default_size_mm: 50.8,
            draw_cut_guides: true,
            silhouette_back: true,
            standee_height_ratio: 1.35,
            ..PrintSheetConfig::default()
        };
        run_pdf_sheet_case(&mut suite, sec, &dir, "07_Letter_Landscape_2in_Boss_Standees.pdf", &items_st_lg, &cfg_s7);

        // Sheet 8: A3 RoundedSquare Cut Guides + Copy Numbering + 50mm Calibration Ruler + Labels
        let cfg_s8 = PrintSheetConfig {
            mode: PrintLayoutMode::FlatTokens,
            paper: PaperSize::A3,
            landscape: false,
            default_size_mm: 32.0,
            bleed_mm: 1.5,
            draw_cut_guides: true,
            cut_guide_shape: CutGuideShape::RoundedSquare,
            number_copies: true,
            print_labels: true,
            calibration_ruler: true,
            ..PrintSheetConfig::default()
        };
        run_pdf_sheet_case(&mut suite, sec, &dir, "08_A3_Rounded_Numbered_Ruler.pdf", &items_s1, &cfg_s8);
    }

    // =========================================================================
    // SECTION 12: Animated Tokens (ALL 5 Effects × WebP & GIF + Animated GIF Portrait Input!)
    // =========================================================================
    {
        let sec = "12_Animated_Tokens";
        let dir = suite.section_dir(sec);
        let neon_ov = generate_procedural_overlay(&ProceduralFrameSpec::preset_arcane_neon());
        let hex_ov = generate_procedural_overlay(&ProceduralFrameSpec::preset_blood_iron_hex());

        let anim_cases: [(&str, TokenAnimationEffect, &LoadedPortrait, &LoadedOverlay, [u8; 4]); 5] = [
            ("SpinOverlay_Gear", TokenAnimationEffect::SpinOverlay, hero_primary, &gear_overlay, [255, 220, 120, 220]),
            ("PulseAura_Arcane", TokenAnimationEffect::PulseAura, hero_paradox, &neon_ov, [65, 235, 255, 230]),
            ("ShimmerSweep_BloodHex", TokenAnimationEffect::ShimmerSweep, hero_knight, &hex_ov, [255, 240, 190, 230]),
            ("FloatHover_Ghost", TokenAnimationEffect::FloatHover, hero_rhond, &neon_ov, [110, 255, 220, 210]),
            ("HueCycle_RainbowRing", TokenAnimationEffect::HueCycleOverlay, hero_fred, &gear_overlay, [255, 100, 255, 220]),
        ];

        let mut first_gif_bytes: Option<Vec<u8>> = None;

        for (aname, effect, port, ov, color) in anim_cases {
            let comp = TokenComposition {
                overlay_width: 160,
                overlay_height: 160,
                overlay_tint: OverlayTint {
                    inner_shadow_opacity: 0.45,
                    ..OverlayTint::default()
                },
                portrait_transform: smart_auto_frame(
                    &port.image,
                    None,
                    160,
                    160,
                    SmartFrameFocus::PortraitHead,
                )
                .transform,
                ..TokenComposition::default()
            };

            let spec = TokenAnimationSpec {
                effect,
                frame_count: 14,
                fps: 14,
                intensity: 1.0,
                accent_color: color,
                reverse: false,
                ..TokenAnimationSpec::default()
            };
            let frames = render_animation_frames(&comp, Some(ov), None, Some(&port.image), None, &spec);

            // Export & decode-verify Animated WebP
            let webp_path = dir.join(format!("anim_{aname}.webp"));
            let w_ok = encode_animated_webp(&frames).and_then(|bytes| {
                fs::write(&webp_path, &bytes).map_err(|e| e.to_string())?;
                let dec = image_webp::WebPDecoder::new(Cursor::new(&bytes))
                    .map_err(|e| format!("WebP decode error: {e:?}"))?;
                if !dec.is_animated() || dec.num_frames() != 14 {
                    return Err(format!("Expected 14 animated frames, got animated={} n={}", dec.is_animated(), dec.num_frames()));
                }
                Ok(bytes.len())
            });
            match w_ok {
                Ok(sz) => suite.record(
                    sec,
                    &format!("Animated WebP: {aname}"),
                    true,
                    format!("14 frames verified by WebPDecoder ({:.1} KB)", sz as f64 / 1024.0),
                    Some(suite.rel(&webp_path)),
                    true,
                ),
                Err(e) => suite.record(sec, &format!("Animated WebP: {aname}"), false, e, None, false),
            }

            // Export & decode-verify Animated GIF
            let gif_path = dir.join(format!("anim_{aname}.gif"));
            let g_ok = encode_animated_gif(&frames).and_then(|bytes| {
                fs::write(&gif_path, &bytes).map_err(|e| e.to_string())?;
                let dec = decode_gif_frames(&bytes)?;
                if dec.len() != 14 {
                    return Err(format!("Expected 14 GIF frames, got {}", dec.len()));
                }
                if first_gif_bytes.is_none() {
                    first_gif_bytes = Some(bytes.clone());
                }
                Ok(bytes.len())
            });
            match g_ok {
                Ok(sz) => suite.record(
                    sec,
                    &format!("Animated GIF: {aname}"),
                    true,
                    format!("14 frames round-trip verified ({:.1} KB)", sz as f64 / 1024.0),
                    Some(suite.rel(&gif_path)),
                    true,
                ),
                Err(e) => suite.record(sec, &format!("Animated GIF: {aname}"), false, e, None, false),
            }
        }

        // Animated GIF Portrait Input -> Re-Framed Animated Bordered WebP!
        if let Some(ref gbytes) = first_gif_bytes {
            let dec_in = decode_gif_frames(gbytes);
            let shield_ov = generate_procedural_overlay(&ProceduralFrameSpec::preset_emerald_shield());
            let comp = TokenComposition {
                overlay_width: 160,
                overlay_height: 160,
                ..TokenComposition::default()
            };
            let res = dec_in.and_then(|in_frames| {
                let out_frames = composite_animated_portrait_frames(&comp, Some(&shield_ov), None, &in_frames, None);
                let out_path = dir.join("anim_gif_input_reframed_shield.webp");
                write_animated_token_file(&out_frames, AnimatedOutputFormat::AnimatedWebp, &out_path)?;
                Ok((out_frames.len(), out_path))
            });
            match res {
                Ok((n, p)) => suite.record(
                    sec,
                    "Animated GIF Portrait Input -> Shield WebP",
                    n == 14 && p.is_file(),
                    format!("composited {n} animated input frames"),
                    Some(suite.rel(&p)),
                    true,
                ),
                Err(e) => suite.record(sec, "Animated GIF Input Pipeline", false, e, None, false),
            }
        }
    }

    // =========================================================================
    // SECTION 13: Direct CLI Subprocess Matrix (`tokentool.exe render / batch / print / animate`)
    // =========================================================================
    {
        let sec = "13_CLI_End_To_End";
        let dir = suite.section_dir(sec);
        if cli_exe.is_file() {
            let ov_arg = gear_overlay_path
                .as_ref()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();

            // 13a. CLI render with tint + inner-shadow + badge + smart-bg + smart-frame (on real .jfif & .png!)
            let cli_out_1 = dir.join("cli_render_smart_tinted_badge.webp");
            let r1 = run_cli(
                &cli_exe,
                &[
                    "render",
                    "--portrait",
                    &hero_jfif.path.to_string_lossy(),
                    "--overlay",
                    &ov_arg,
                    "--tint",
                    "220,45,45,180",
                    "--inner-shadow",
                    "0.55",
                    "--badge",
                    "1",
                    "--smart-bg",
                    "--smart-frame",
                    "--size",
                    "256",
                    "--out",
                    &cli_out_1.to_string_lossy(),
                ],
            );
            suite.record(
                sec,
                "CLI render (.jfif + --smart-bg --smart-frame --tint --badge)",
                r1.is_ok() && cli_out_1.is_file(),
                r1.unwrap_or_else(|e| e),
                Some(suite.rel(&cli_out_1)),
                true,
            );

            // 13b. CLI render --foundry-ring --smart-bg --smart-frame
            let cli_out_2 = dir.join("cli_render_foundry_ring.png");
            let r2 = run_cli(
                &cli_exe,
                &[
                    "render",
                    "--portrait",
                    &hero_primary.path.to_string_lossy(),
                    "--smart-bg",
                    "--smart-frame",
                    "--foundry-ring",
                    "--size",
                    "256",
                    "--out",
                    &cli_out_2.to_string_lossy(),
                ],
            );
            suite.record(
                sec,
                "CLI render (--foundry-ring --smart-bg --smart-frame)",
                r2.is_ok() && cli_out_2.is_file(),
                r2.unwrap_or_else(|e| e),
                Some(suite.rel(&cli_out_2)),
                true,
            );

            // 13c. CLI render .rptok + --grayscale --flip-x
            let cli_out_3 = dir.join("cli_render_statue.rptok");
            let r3 = run_cli(
                &cli_exe,
                &[
                    "render",
                    "--portrait",
                    &hero_knight.path.to_string_lossy(),
                    "--overlay",
                    &ov_arg,
                    "--grayscale",
                    "--flip-x",
                    "--smart-frame",
                    "--size",
                    "256",
                    "--out",
                    &cli_out_3.to_string_lossy(),
                ],
            );
            let rptok_ok = r3.is_ok() && verify_rptok_zip(&cli_out_3).is_ok();
            suite.record(
                sec,
                "CLI render (.rptok + --grayscale --flip-x)",
                rptok_ok,
                r3.unwrap_or_else(|e| e),
                Some(suite.rel(&cli_out_3)),
                false,
            );

            // 13d. CLI batch on a subset folder -> .zip with --smart-frame & --tint
            let batch_in = dir.join("_cli_batch_src");
            let _ = fs::create_dir_all(&batch_in);
            for p in portraits.iter().take(6) {
                let dst = batch_in.join(format!("{}.png", clean_file_name(&p.name)));
                let _ = p.image.save(&dst);
            }
            let cli_zip = dir.join("cli_batch_smart_tinted.zip");
            let r4 = run_cli(
                &cli_exe,
                &[
                    "batch",
                    "--input",
                    &batch_in.to_string_lossy(),
                    "--overlay",
                    &ov_arg,
                    "--size",
                    "256",
                    "--format",
                    "webp",
                    "--tint",
                    "45,140,230,165",
                    "--smart-frame",
                    "--out",
                    &cli_zip.to_string_lossy(),
                ],
            );
            let expected_batch = portraits.len().min(6);
            let zcount = count_zip_entries(&cli_zip).unwrap_or(0);
            suite.record(
                sec,
                &format!("CLI batch ({expected_batch} portrait(s) -> .zip with --smart-frame --tint)"),
                r4.is_ok() && zcount == expected_batch,
                format!("entries={zcount}; {}", r4.unwrap_or_else(|e| e)),
                Some(suite.rel(&cli_zip)),
                false,
            );
            let _ = fs::remove_dir_all(&batch_in);

            // 13e. CLI print (Standees PDF)
            let cli_pdf = dir.join("cli_print_standees.pdf");
            let r5 = run_cli(
                &cli_exe,
                &[
                    "print",
                    "--input",
                    &cli_out_2.to_string_lossy(),
                    "--mode",
                    "standees",
                    "--paper",
                    "a4",
                    "--size-mm",
                    "25.4",
                    "--copies",
                    "4",
                    "--silhouette-back",
                    "--out",
                    &cli_pdf.to_string_lossy(),
                ],
            );
            let pdf_ok = r5.is_ok() && PdfDocumentHandle::open(&cli_pdf).is_ok();
            suite.record(
                sec,
                "CLI print (--mode standees --silhouette-back)",
                pdf_ok,
                r5.unwrap_or_else(|e| e),
                Some(suite.rel(&cli_pdf)),
                false,
            );

            // 13f. CLI animate (WebP & GIF)
            let cli_anim_w = dir.join("cli_animate_shimmer.webp");
            let r6 = run_cli(
                &cli_exe,
                &[
                    "animate",
                    "--portrait",
                    &hero_viktor.path.to_string_lossy(),
                    "--overlay",
                    &ov_arg,
                    "--effect",
                    "shimmer",
                    "--frames",
                    "12",
                    "--fps",
                    "14",
                    "--size",
                    "160",
                    "--smart-frame",
                    "--out",
                    &cli_anim_w.to_string_lossy(),
                ],
            );
            suite.record(
                sec,
                "CLI animate (--effect shimmer -> Animated WebP)",
                r6.is_ok() && cli_anim_w.is_file(),
                r6.unwrap_or_else(|e| e),
                Some(suite.rel(&cli_anim_w)),
                true,
            );

            let cli_anim_g = dir.join("cli_animate_pulse.gif");
            let r7 = run_cli(
                &cli_exe,
                &[
                    "animate",
                    "--portrait",
                    &hero_ezzayn.path.to_string_lossy(),
                    "--overlay",
                    &ov_arg,
                    "--effect",
                    "pulse",
                    "--color",
                    "220,75,255,220",
                    "--frames",
                    "10",
                    "--fps",
                    "12",
                    "--size",
                    "160",
                    "--smart-frame",
                    "--out",
                    &cli_anim_g.to_string_lossy(),
                ],
            );
            suite.record(
                sec,
                "CLI animate (--effect pulse -> Animated GIF)",
                r7.is_ok() && cli_anim_g.is_file(),
                r7.unwrap_or_else(|e| e),
                Some(suite.rel(&cli_anim_g)),
                true,
            );

            let cli_anim_webm = dir.join("cli_animate_spin.webm");
            let r8 = run_cli(
                &cli_exe,
                &[
                    "animate",
                    "--portrait",
                    &hero_viktor.path.to_string_lossy(),
                    "--overlay",
                    &ov_arg,
                    "--effect",
                    "spin",
                    "--frames",
                    "10",
                    "--fps",
                    "14",
                    "--size",
                    "160",
                    "--quality",
                    "82",
                    "--smart-frame",
                    "--out",
                    &cli_anim_webm.to_string_lossy(),
                ],
            );
            let webm_sig_ok = std::fs::read(&cli_anim_webm)
                .map(|b| b.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) && b.windows(5).any(|w| w == b"V_VP8"))
                .unwrap_or(false);
            suite.record(
                sec,
                "CLI animate (--effect spin -> WebM VP8 + Alpha)",
                r8.is_ok() && webm_sig_ok,
                r8.unwrap_or_else(|e| e),
                Some(suite.rel(&cli_anim_webm)),
                false,
            );

            let cli_anim_apng = dir.join("cli_animate_float.png");
            let r9 = run_cli(
                &cli_exe,
                &[
                    "animate",
                    "--portrait",
                    &hero_ezzayn.path.to_string_lossy(),
                    "--overlay",
                    &ov_arg,
                    "--effect",
                    "float",
                    "--frames",
                    "8",
                    "--fps",
                    "12",
                    "--size",
                    "128",
                    "--out",
                    &cli_anim_apng.to_string_lossy(),
                ],
            );
            let apng_sig_ok = std::fs::read(&cli_anim_apng)
                .map(|b| b.starts_with(b"\x89PNG\r\n\x1a\n") && b.windows(4).any(|w| w == b"acTL"))
                .unwrap_or(false);
            suite.record(
                sec,
                "CLI animate (--effect float -> APNG)",
                r9.is_ok() && apng_sig_ok,
                r9.unwrap_or_else(|e| e),
                Some(suite.rel(&cli_anim_apng)),
                true,
            );

            let cli_anim_boss = dir.join("cli_animate_blazing_boss.webm");
            let r10 = run_cli(
                &cli_exe,
                &[
                    "animate",
                    "--portrait",
                    &hero_viktor.path.to_string_lossy(),
                    "--overlay",
                    &ov_arg,
                    "--preset",
                    "blazing-boss",
                    "--frames",
                    "10",
                    "--fps",
                    "14",
                    "--size",
                    "160",
                    "--smart-frame",
                    "--out",
                    &cli_anim_boss.to_string_lossy(),
                ],
            );
            let boss_ok = std::fs::read(&cli_anim_boss)
                .map(|b| b.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) && b.windows(5).any(|w| w == b"V_VP8"))
                .unwrap_or(false);
            suite.record(
                sec,
                "CLI animate (--preset blazing-boss -> WebM VP8 + Alpha)",
                r10.is_ok() && boss_ok,
                r10.unwrap_or_else(|e| e),
                Some(suite.rel(&cli_anim_boss)),
                false,
            );

            let cli_anim_stack = dir.join("cli_animate_stacked_lightning.webm");
            let r11 = run_cli(
                &cli_exe,
                &[
                    "animate",
                    "--portrait",
                    &hero_ezzayn.path.to_string_lossy(),
                    "--animated-overlay",
                    &cli_anim_apng.to_string_lossy(),
                    "--motion",
                    "breathing",
                    "--vfx",
                    "lightning",
                    "--size",
                    "128",
                    "--out",
                    &cli_anim_stack.to_string_lossy(),
                ],
            );
            let stack_ok = std::fs::read(&cli_anim_stack)
                .map(|b| b.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]))
                .unwrap_or(false);
            suite.record(
                sec,
                "CLI animate (--animated-overlay + --motion breathing --vfx lightning)",
                r11.is_ok() && stack_ok,
                r11.unwrap_or_else(|e| e),
                Some(suite.rel(&cli_anim_stack)),
                false,
            );
        } else {
            suite.record(
                sec,
                "Locate tokentool.exe",
                false,
                format!("Not found at {}", cli_exe.display()),
                None,
                false,
            );
        }
    }

    // =========================================================================
    // SECTION 14: Security, Pixel-Diff Verification & Edge Cases
    // =========================================================================
    {
        let sec = "14_Security_And_EdgeCases";
        let _dir = suite.section_dir(sec);

        // 14a. Pixel-diff assertions across compositor features (base vs tint, effects, badge, pop-out)
        let base_comp = TokenComposition {
            overlay_width: 160,
            overlay_height: 160,
            portrait_transform: LayerTransform::fit_to_frame(
                hero_primary.image.width(),
                hero_primary.image.height(),
                160,
                160,
                true,
            ),
            ..TokenComposition::default()
        };
        let base_tok = compose_token_for_export_with_masks(
            &base_comp,
            Some(&gear_overlay),
            None,
            Some(&hero_primary.image),
            None,
            (160, 160),
        );

        let mut tint_comp = base_comp.clone();
        tint_comp.overlay_tint.tint_color = [220, 35, 35, 200];
        let tint_tok = compose_token_for_export_with_masks(
            &tint_comp,
            Some(&gear_overlay),
            None,
            Some(&hero_primary.image),
            None,
            (160, 160),
        );
        let d_tint = pixel_diff_count(&base_tok, &tint_tok);
        suite.record(sec, "PixelDiff: Tint changes border pixels", d_tint > 200, format!("{d_tint} changed px"), None, false);

        let mut fx_comp = base_comp.clone();
        fx_comp.portrait_effects.grayscale = true;
        let fx_tok = compose_token_for_export_with_masks(
            &fx_comp,
            Some(&gear_overlay),
            None,
            Some(&hero_primary.image),
            None,
            (160, 160),
        );
        let d_fx = pixel_diff_count(&base_tok, &fx_tok);
        suite.record(sec, "PixelDiff: Grayscale changes portrait pixels", d_fx > 200, format!("{d_fx} changed px"), None, false);

        let mut badge_comp = base_comp.clone();
        badge_comp.badge.enabled = true;
        badge_comp.badge.text = "7".to_string();
        let badge_tok = compose_token_for_export_with_masks(
            &badge_comp,
            Some(&gear_overlay),
            None,
            Some(&hero_primary.image),
            None,
            (160, 160),
        );
        let d_badge = pixel_diff_count(&base_tok, &badge_tok);
        suite.record(sec, "PixelDiff: Badge renders visibly", d_badge > 100, format!("{d_badge} changed px"), None, false);

        let mut base_mode_comp = base_comp.clone();
        base_mode_comp.overlay_use_as_base = true;
        let base_mode_tok = compose_token_for_export_with_masks(
            &base_mode_comp,
            Some(&gear_overlay),
            None,
            Some(&hero_primary.image),
            None,
            (160, 160),
        );
        let d_mode = pixel_diff_count(&base_tok, &base_mode_tok);
        suite.record(sec, "PixelDiff: Send-to-Back changes compositing", d_mode > 100, format!("{d_mode} changed px"), None, false);

        // 14b. Filename sanitization against path traversal, BiDi & reserved names
        let dirty = "../../CON\u{202E}evil?foo=1#bar.png";
        let cleaned = clean_file_name(dirty);
        let safe_ok = !cleaned.contains('/')
            && !cleaned.contains('\\')
            && !cleaned.contains('?')
            && !cleaned.contains('\u{202E}')
            && cleaned != ".."
            && cleaned != "."
            && std::path::Path::new(&cleaned).components().count() == 1;
        suite.record(sec, "clean_file_name strips traversal & BiDi", safe_ok, format!("'{dirty}' -> '{cleaned}'"), None, false);

        // 14c. ProceduralFrameSpec::sanitize handles NaN/Inf safely without panic
        let mut nan_spec = ProceduralFrameSpec::preset_gold_bevel();
        nan_spec.ring_thickness = f32::NAN;
        nan_spec.gradient_angle_deg = f32::INFINITY;
        nan_spec.size = 0;
        nan_spec.sanitize();
        let nan_ov = generate_procedural_overlay(&nan_spec);
        suite.record(sec, "ProceduralFrameSpec NaN/Inf sanitized", nan_ov.overlay_rgba.width() >= 32, format!("{}x{}", nan_ov.overlay_rgba.width(), nan_ov.overlay_rgba.height()), None, false);

        // 14d. PrintSheetConfig::sanitize handles NaN/Inf safely
        let mut nan_cfg = PrintSheetConfig {
            default_size_mm: f32::NAN,
            bleed_mm: f32::INFINITY,
            standee_height_ratio: -5.0,
            ..PrintSheetConfig::default()
        };
        nan_cfg.sanitize();
        let p_ok = nan_cfg.default_size_mm.is_finite() && nan_cfg.default_size_mm > 0.0 && nan_cfg.bleed_mm.is_finite();
        suite.record(sec, "PrintSheetConfig NaN/Inf sanitized", p_ok, format!("size={} bleed={}", nan_cfg.default_size_mm, nan_cfg.bleed_mm), None, false);

        // 14e. Corrupt overlay bytes rejected cleanly
        let bad_res = load_overlay_from_bytes("evil", "psd", b"not a valid psd file");
        suite.record(sec, "Corrupt PSD bytes rejected", bad_res.is_err(), format!("is_err={}", bad_res.is_err()), None, false);
    }

    // =========================================================================
    // SECTION 15: Web Byte-Pipeline Verification (WASM code paths executed natively)
    // =========================================================================
    {
        let sec = "15_Web_Byte_Pipelines";
        let _dir = suite.section_dir(sec);

        // 15a. PSD bytes round-trip (used by IndexedDB custom overlays)
        let gen = generate_procedural_overlay(&ProceduralFrameSpec::preset_emerald_shield());
        let psd_bytes = encode_tokentool_psd_bytes(&gen);
        let reloaded = load_overlay_from_bytes("Emerald", "psd", &psd_bytes);
        suite.record(
            sec,
            "encode_tokentool_psd_bytes -> load_overlay_from_bytes",
            reloaded.as_ref().map(|r| r.overlay_rgba.dimensions() == gen.overlay_rgba.dimensions()).unwrap_or(false),
            format!("{} bytes", psd_bytes.len()),
            None,
            false,
        );

        // 15b. Lossy WebP < Lossless WebP with alpha preserved
        let tok_img = compose_token_for_export_with_masks(
            &TokenComposition {
                overlay_width: 192,
                overlay_height: 192,
                ..TokenComposition::default()
            },
            Some(&gen),
            None,
            Some(&hero_primary.image),
            None,
            (192, 192),
        );
        let webp_lossy = encode_image_bytes_with_options(&tok_img, OutputImageFormat::Webp, 75, [0, 0, 0]);
        let webp_lossless = encode_image_bytes_with_options(&tok_img, OutputImageFormat::Webp, 100, [0, 0, 0]);
        let size_ok = match (&webp_lossy, &webp_lossless) {
            (Ok(l), Ok(ll)) => l.len() > 200 && l.len() < ll.len(),
            _ => false,
        };
        suite.record(
            sec,
            "WebP zenwebp lossy (q75) < lossless (q100)",
            size_ok,
            format!(
                "lossy={}B lossless={}B",
                webp_lossy.as_ref().map(|b| b.len()).unwrap_or(0),
                webp_lossless.as_ref().map(|b| b.len()).unwrap_or(0)
            ),
            None,
            false,
        );

        // 15c. Animated WebP quality knob
        let anim_spec = TokenAnimationSpec {
            effect: TokenAnimationEffect::SpinOverlay,
            frame_count: 6,
            fps: 10,
            ..TokenAnimationSpec::default()
        };
        let anim_frames = render_animation_frames(
            &TokenComposition {
                overlay_width: 96,
                overlay_height: 96,
                ..TokenComposition::default()
            },
            Some(&gen),
            None,
            Some(&hero_primary.image),
            None,
            &anim_spec,
        );
        let aw_lossy = encode_animated_webp_with_quality(&anim_frames, 75);
        let aw_lossless = encode_animated_webp_with_quality(&anim_frames, 100);
        let aw_ok = match (&aw_lossy, &aw_lossless) {
            (Ok(l), Ok(ll)) => l.len() > 200 && l.len() < ll.len(),
            _ => false,
        };
        suite.record(
            sec,
            "Animated WebP lossy (q75) < lossless (q100)",
            aw_ok,
            format!(
                "lossy={}B lossless={}B",
                aw_lossy.as_ref().map(|b| b.len()).unwrap_or(0),
                aw_lossless.as_ref().map(|b| b.len()).unwrap_or(0)
            ),
            None,
            false,
        );

        let webm_bytes = tokentool_core::encode_animated_webm_with_quality(&anim_frames, 82);
        let apng_bytes = tokentool_core::encode_animated_apng(&anim_frames);
        suite.record(
            sec,
            "Animated WebM (VP8+Alpha) & APNG in-memory encoders",
            webm_bytes.as_ref().map(|b| b.starts_with(&[0x1A, 0x45, 0xDF, 0xA3])).unwrap_or(false)
                && apng_bytes.as_ref().map(|b| b.starts_with(b"\x89PNG\r\n\x1a\n")).unwrap_or(false),
            format!(
                "webm={}B apng={}B",
                webm_bytes.as_ref().map(|b| b.len()).unwrap_or(0),
                apng_bytes.as_ref().map(|b| b.len()).unwrap_or(0)
            ),
            None,
            false,
        );

        // 15d. Batch ZIP in-memory bytes
        let b_items = vec![
            BatchInputItem {
                name: "HeroA".to_string(),
                portrait: hero_primary.image.clone(),
                transform: LayerTransform::fit_to_frame(hero_primary.image.width(), hero_primary.image.height(), 128, 128, true),
                masks: None,
            },
            BatchInputItem {
                name: "HeroB".to_string(),
                portrait: hero_knight.image.clone(),
                transform: LayerTransform::fit_to_frame(hero_knight.image.width(), hero_knight.image.height(), 128, 128, true),
                masks: None,
            },
        ];
        let bzip = run_batch_export_zip_bytes(
            &b_items,
            &TokenComposition { overlay_width: 128, overlay_height: 128, ..TokenComposition::default() },
            Some(&gen),
            None,
            OutputImageFormat::Webp,
        );
        let bzip_ok = matches!(&bzip, Ok((2, bytes)) if bytes.len() > 500);
        suite.record(
            sec,
            "run_batch_export_zip_bytes (2 items)",
            bzip_ok,
            format!("{} bytes", bzip.as_ref().map(|(_, b)| b.len()).unwrap_or(0)),
            None,
            false,
        );

        // 15e. Printable PDF in-memory bytes
        let pdf_items = vec![PrintSheetItem {
            name: "Hero".to_string(),
            image: tok_img,
            copies: 2,
            size_mm: None,
        }];
        let pdf_bytes = export_printable_pdf_bytes(&pdf_items, &PrintSheetConfig::default());
        let pdf_ok = matches!(&pdf_bytes, Ok((1, 2, bytes)) if bytes.starts_with(b"%PDF-"));
        suite.record(
            sec,
            "export_printable_pdf_bytes",
            pdf_ok,
            format!("{} bytes", pdf_bytes.as_ref().map(|(_, _, b)| b.len()).unwrap_or(0)),
            None,
            false,
        );
    }

    // =========================================================================
    // Write interactive HTML Visual Gallery + Summary
    // =========================================================================
    let total = suite.records.len();
    let passed = suite.records.iter().filter(|r| r.passed).count();
    let failed = total - passed;
    let elapsed = t0.elapsed().as_secs_f64();

    write_html_gallery(&out_dir, &suite.records, elapsed)?;

    println!("=================================================================");
    println!("  E2E SUITE FINISHED in {elapsed:.1}s");
    println!("  PASSED : {passed} / {total}");
    println!("  FAILED : {failed}");
    println!("  GALLERY: {}", out_dir.join("index.html").display());
    println!("=================================================================");

    if failed > 0 {
        std::process::exit(1);
    }
    Ok(())
}

fn run_pdf_sheet_case(
    suite: &mut SuiteRunner,
    sec: &str,
    dir: &Path,
    filename: &str,
    items: &[PrintSheetItem],
    cfg: &PrintSheetConfig,
) {
    let out = dir.join(filename);
    let plan = compute_print_layout(items, cfg);
    let res = export_printable_pdf(items, cfg, &out).and_then(|(pages, slots)| {
        let h = PdfDocumentHandle::open(&out).map_err(|e| e.to_string())?;
        let cancel = AtomicBool::new(false);
        let imgs = h.extract_page_images(0, &cancel).map_err(|e| e.to_string())?;
        let sz = fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
        if h.page_count() != pages || imgs.is_empty() {
            return Err(format!("PDF verification mismatch: pages={} extracted={}", h.page_count(), imgs.len()));
        }
        Ok((pages, slots, imgs.len(), sz))
    });
    match res {
        Ok((pages, slots, xobjs, sz)) => suite.record(
            sec,
            filename,
            pages == plan.page_count && slots == plan.slots.len(),
            format!(
                "{slots} prints, {pages} page(s), {xobjs} embedded 300 DPI XObjects, {:.1} KB",
                sz as f64 / 1024.0
            ),
            Some(suite.rel(&out)),
            false,
        ),
        Err(e) => suite.record(sec, filename, false, e, None, false),
    }
}

fn run_cli(exe: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new(exe)
        .args(args)
        .output()
        .map_err(|e| format!("spawn failed: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if out.status.success() {
        Ok(if stdout.is_empty() { "ok".to_string() } else { stdout })
    } else {
        Err(format!("exit={:?} stderr={stderr}", out.status.code()))
    }
}

fn verify_rptok_zip(path: &Path) -> Result<String, String> {
    let f = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    let mut names = Vec::new();
    for i in 0..z.len() {
        let entry = z.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?.into_owned();
        names.push(name);
    }
    let has_content = names.iter().any(|n| n == "content.xml");
    let has_props = names.iter().any(|n| n == "properties.xml");
    let has_thumb = names.iter().any(|n| n == "thumbnail");
    let has_asset = names.iter().any(|n| n.starts_with("assets/"));
    if has_content && has_props && has_thumb && has_asset {
        Ok(format!("valid ZIP ({} entries: content.xml, properties.xml, thumbnail, assets/)", names.len()))
    } else {
        Err(format!("incomplete .rptok entries: {names:?}"))
    }
}

fn count_zip_entries(path: &Path) -> Result<usize, String> {
    let f = fs::File::open(path).map_err(|e| e.to_string())?;
    let z = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    Ok(z.len())
}

fn pixel_diff_count(a: &RgbaImage, b: &RgbaImage) -> usize {
    if a.dimensions() != b.dimensions() {
        return a.width().max(b.width()) as usize * a.height().max(b.height()) as usize;
    }
    a.pixels()
        .zip(b.pixels())
        .filter(|(pa, pb)| {
            (pa[0] as i16 - pb[0] as i16).abs() > 2
                || (pa[1] as i16 - pb[1] as i16).abs() > 2
                || (pa[2] as i16 - pb[2] as i16).abs() > 2
                || (pa[3] as i16 - pb[3] as i16).abs() > 2
        })
        .count()
}

fn url_encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn write_html_gallery(out_dir: &Path, records: &[TestRecord], elapsed_s: f64) -> std::io::Result<()> {
    let total = records.len();
    let passed = records.iter().filter(|r| r.passed).count();
    let failed = total - passed;

    let mut by_section: BTreeMap<&str, Vec<&TestRecord>> = BTreeMap::new();
    for r in records {
        by_section.entry(&r.section).or_default().push(r);
    }

    let mut html = String::new();
    html.push_str(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>TokenTool-RS E2E Showcase & Verification Gallery</title>
<style>
  body { background:#14171f; color:#e6eaf2; font-family:Segoe UI,system-ui,sans-serif; margin:0; padding:24px; }
  h1 { margin:0 0 8px; }
  .summary { display:flex; gap:16px; flex-wrap:wrap; margin:12px 0 24px; }
  .pill { padding:8px 14px; border-radius:8px; font-weight:600; background:#1f2430; border:1px solid #303748; }
  .pill.ok { border-color:#2e8b57; color:#7ff0a8; }
  .pill.bad { border-color:#c94242; color:#ff8c8c; }
  .nav { display:flex; gap:8px; flex-wrap:wrap; margin-bottom:24px; }
  .nav a { color:#9ec5ff; text-decoration:none; background:#1d2230; padding:5px 10px; border-radius:6px; font-size:13px; }
  .nav a:hover { background:#2a3246; }
  section { margin-bottom:36px; border-top:1px solid #2b3142; padding-top:18px; }
  .grid { display:grid; grid-template-columns:repeat(auto-fill, minmax(195px, 1fr)); gap:14px; }
  .card { background:#1c202b; border:1px solid #2c3345; border-radius:10px; padding:10px; display:flex; flex-direction:column; gap:6px; }
  .card.fail { border-color:#d94848; background:#2b1a1d; }
  .thumb-wrap { background:repeating-conic-gradient(#262b38 0% 25%, #32394a 0% 50%) 50% / 16px 16px; border-radius:6px; display:flex; align-items:center; justify-content:center; height:168px; overflow:hidden; }
  .thumb-wrap img { max-width:160px; max-height:160px; object-fit:contain; }
  .name { font-size:13px; font-weight:600; word-break:break-word; }
  .meta { font-size:11px; color:#9aa4b8; word-break:break-word; }
  .badge { font-size:11px; font-weight:700; padding:2px 6px; border-radius:4px; align-self:flex-start; }
  .badge.ok { background:#1c4730; color:#7ff0a8; }
  .badge.fail { background:#5c1e1e; color:#ff9090; }
  a.file-link { color:#8ac0ff; font-size:12px; text-decoration:none; }
  a.file-link:hover { text-decoration:underline; }
  table { width:100%; border-collapse:collapse; margin-top:8px; font-size:13px; }
  td, th { border:1px solid #2b3142; padding:6px 10px; text-align:left; }
  th { background:#1c202b; }
</style>
</head>
<body>
<h1>TokenTool-RS — Exhaustive E2E Test & Showcase Gallery</h1>
"#,
    );

    html.push_str(&format!(
        "<div class=\"summary\">\
         <div class=\"pill ok\">PASSED: {passed} / {total}</div>\
         <div class=\"pill {}\">FAILED: {failed}</div>\
         <div class=\"pill\">DURATION: {elapsed_s:.1}s</div>\
         </div>",
        if failed == 0 { "ok" } else { "bad" }
    ));

    html.push_str("<div class=\"nav\">");
    for sec in by_section.keys() {
        html.push_str(&format!("<a href=\"#{sec}\">{sec}</a>"));
    }
    html.push_str("</div>");

    for (sec, recs) in &by_section {
        let sec_pass = recs.iter().filter(|r| r.passed).count();
        html.push_str(&format!(
            "<section id=\"{sec}\"><h2>{sec} ({sec_pass}/{})</h2>",
            recs.len()
        ));

        let img_recs: Vec<&&TestRecord> = recs.iter().filter(|r| r.is_image && r.rel_file.is_some()).collect();
        let file_recs: Vec<&&TestRecord> = recs.iter().filter(|r| !(r.is_image && r.rel_file.is_some())).collect();

        if !img_recs.is_empty() {
            html.push_str("<div class=\"grid\">");
            for r in img_recs {
                let rel = r.rel_file.as_deref().unwrap_or("");
                let rel_url = html_escape(&url_encode_path(rel));
                let cls = if r.passed { "card" } else { "card fail" };
                let bcls = if r.passed { "badge ok" } else { "badge fail" };
                let blbl = if r.passed { "PASS" } else { "FAIL" };
                html.push_str(&format!(
                    "<div class=\"{cls}\">\
                     <div class=\"thumb-wrap\"><a href=\"{rel_url}\" target=\"_blank\"><img src=\"{rel_url}\" loading=\"lazy\" alt=\"{}\"></a></div>\
                     <span class=\"{bcls}\">{blbl}</span>\
                     <div class=\"name\">{}</div>\
                     <div class=\"meta\">{}</div>\
                     </div>",
                    html_escape(&r.name),
                    html_escape(&r.name),
                    html_escape(&r.detail),
                ));
            }
            html.push_str("</div>");
        }

        if !file_recs.is_empty() {
            html.push_str("<table><tr><th>Status</th><th>Case</th><th>Details</th><th>File</th></tr>");
            for r in file_recs {
                let bcls = if r.passed { "badge ok" } else { "badge fail" };
                let blbl = if r.passed { "PASS" } else { "FAIL" };
                let link = match &r.rel_file {
                    Some(rel) => {
                        let rel_url = html_escape(&url_encode_path(rel));
                        format!(
                            "<a class=\"file-link\" href=\"{rel_url}\" target=\"_blank\">{}</a>",
                            html_escape(rel)
                        )
                    }
                    None => "—".to_string(),
                };
                html.push_str(&format!(
                    "<tr><td><span class=\"{bcls}\">{blbl}</span></td><td>{}</td><td>{}</td><td>{link}</td></tr>",
                    html_escape(&r.name),
                    html_escape(&r.detail),
                ));
            }
            html.push_str("</table>");
        }

        html.push_str("</section>");
    }

    html.push_str("</body></html>");
    fs::write(out_dir.join("index.html"), html)
}
} // mod native_suite
