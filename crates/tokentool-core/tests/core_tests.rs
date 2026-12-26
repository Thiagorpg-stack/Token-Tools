use image::{GrayImage, Luma, Rgba, RgbaImage};
use std::path::Path;
use tokentool_core::compositor::compose_token_for_export;
use tokentool_core::naming::build_output_path;
use tokentool_core::*;
use walkdir::WalkDir;

#[test]
fn test_all_shipped_overlays_decode_cleanly() {
    use rayon::prelude::*;

    let user_overlays = default_app_home().join("overlays");
    if !user_overlays.is_dir() {
        eprintln!("Skipping shipped overlay sweep: {:?} not present", user_overlays);
        return;
    }

    let paths: Vec<std::path::PathBuf> = WalkDir::new(&user_overlays)
        .into_iter()
        .filter_map(Result::ok)
        .map(|e| e.path().to_path_buf())
        .filter(|p| p.is_file() && is_supported_overlay_path(p))
        .collect();

    let results: Vec<OverlaySourceFormat> = paths
        .par_iter()
        .map(|p| {
            let ov = load_overlay(p)
                .unwrap_or_else(|e| panic!("Failed to load shipped overlay {:?}: {e}", p));
            assert!(ov.native_width > 0 && ov.native_height > 0);
            assert_eq!(ov.overlay_rgba.dimensions(), (ov.native_width, ov.native_height));
            assert_eq!(ov.mask_alpha.dimensions(), (ov.native_width, ov.native_height));
            ov.source_format
        })
        .collect();

    let psd_count = results.iter().filter(|f| matches!(f, OverlaySourceFormat::Psd)).count();
    let raster_count = results.iter().filter(|f| matches!(f, OverlaySourceFormat::Raster)).count();

    assert!(psd_count >= 150, "Expected >=150 PSD overlays, got {psd_count}");
    assert!(raster_count >= 20, "Expected >=20 raster overlays, got {raster_count}");
}

#[test]
fn test_psd_mask_polarity_gear_chrome() {
    let gear = default_app_home()
        .join("overlays")
        .join("Round")
        .join("Gears")
        .join("Gear, Chrome.psd");
    if !gear.is_file() {
        return;
    }
    let ov = load_overlay(&gear).expect("load Gear, Chrome.psd");
    assert_eq!((ov.native_width, ov.native_height), (256, 256));
    // Corner (0,0) is outside the gear => mask must be opaque (>0, cut out)
    assert!(ov.mask_alpha.get_pixel(0, 0)[0] > 0, "corner must be masked out");
    // Center (128,128) is inside the gear => mask must be transparent (0, keep portrait)
    assert_eq!(ov.mask_alpha.get_pixel(128, 128)[0], 0, "center must keep portrait");
    // Overlay ring must have visible pixels (not empty) and transparent center
    assert_eq!(ov.overlay_rgba.get_pixel(128, 128)[3], 0, "gear center must be transparent");
    let visible_ov_px = ov.overlay_rgba.pixels().filter(|p| p[3] > 200).count();
    assert!(visible_ov_px > 5000, "gear frame should have visible artwork, got {visible_ov_px}");

    // Edge-case shipped PSDs: oversized mask layer (131x131 on 128x128) & 0x0 empty layer (`Blank.psd`)
    let chain = default_app_home()
        .join("overlays")
        .join("Square")
        .join("Chain Link, Blue.psd");
    if chain.is_file() {
        let c = load_overlay(&chain).expect("load Chain Link, Blue.psd");
        assert_eq!((c.native_width, c.native_height), (128, 128));
        assert_eq!(c.mask_alpha.get_pixel(64, 64)[0], 0, "chain center must keep portrait");
    }
    let blank = default_app_home().join("overlays").join("Blank.psd");
    if blank.is_file() {
        let b = load_overlay(&blank).expect("load Blank.psd");
        assert_eq!((b.native_width, b.native_height), (10, 10));
        assert_eq!(b.mask_alpha.get_pixel(5, 5)[0], 0, "blank mask must keep all");
    }
}

#[test]
fn test_magenta_chroma_key_fixed_threshold() {
    // Pure magenta and near-magenta (within threshold=2) are keyed out
    assert!(is_magenta_rgba(Rgba([255, 0, 255, 255]), 2));
    assert!(is_magenta_rgba(Rgba([254, 1, 255, 255]), 2));
    assert!(!is_magenta_rgba(Rgba([255, 10, 255, 255]), 2));
    assert!(!is_magenta_rgba(Rgba([255, 0, 255, 0]), 2));
    assert!(!is_magenta_rgba(Rgba([100, 100, 100, 255]), 2));
}

#[test]
fn test_auto_crop_inclusive_bounds_fix() {
    // Place a 4x3 opaque rect at (2, 3)..=(5, 5) inside a 10x10 image
    let mut img = RgbaImage::from_pixel(10, 10, Rgba([0, 0, 0, 0]));
    for y in 3..=5 {
        for x in 2..=5 {
            img.put_pixel(x, y, Rgba([200, 100, 50, 255]));
        }
    }
    let cropped = auto_crop(&img);
    // Java v2.2.1 bug yielded (3, 2) by doing max-min instead of max-min+1!
    assert_eq!(cropped.dimensions(), (4, 3));
    assert_eq!(*cropped.get_pixel(3, 2), Rgba([200, 100, 50, 255]));
}

#[test]
fn test_compose_normal_vs_send_to_back_and_effects() {
    // Simple 64x64 overlay: red border ring, transparent center; mask cuts corners (0..8)
    let mut ov_rgba = RgbaImage::from_pixel(64, 64, Rgba([0, 0, 0, 0]));
    let mut mask = GrayImage::from_pixel(64, 64, Luma([0]));
    for y in 0..64 {
        for x in 0..64 {
            if x < 4 && y < 4 {
                mask.put_pixel(x, y, Luma([255]));
            }
            if (24..40).contains(&x) && (24..40).contains(&y) {
                ov_rgba.put_pixel(x, y, Rgba([255, 0, 0, 255]));
            }
        }
    }
    let overlay = LoadedOverlay {
        overlay_rgba: ov_rgba,
        mask_alpha: mask,
        source_format: OverlaySourceFormat::Psd,
        native_width: 64,
        native_height: 64,
        name: "test".into(),
        file_type_label: "Adobe Photoshop Image".into(),
    };
    let portrait = RgbaImage::from_pixel(64, 64, Rgba([0, 0, 255, 255]));

    // Normal: Overlay on top of Portrait -> center pixel is RED
    let mut comp = TokenComposition {
        overlay_width: 64,
        overlay_height: 64,
        portrait_transform: LayerTransform::default(),
        overlay_use_as_base: false,
        clip_portrait: true,
        ..TokenComposition::default()
    };
    let normal = compose_token_for_export(&comp, Some(&overlay), None, Some(&portrait), (64, 64));
    assert_eq!(normal.dimensions(), (64, 64));
    assert_eq!(normal.get_pixel(0, 0)[3], 0, "masked corner should be transparent");
    assert_eq!(*normal.get_pixel(32, 32), Rgba([255, 0, 0, 255]), "overlay should cover portrait");

    // Send to Back: Portrait on top of Overlay -> center pixel is BLUE
    comp.overlay_use_as_base = true;
    let base_mode = compose_token_for_export(&comp, Some(&overlay), None, Some(&portrait), (64, 64));
    assert_eq!(*base_mode.get_pixel(32, 32), Rgba([0, 0, 255, 255]), "portrait should cover base");

    // Effects: Glow + Blur + Opacity should execute cleanly without panicking
    comp.portrait_effects = PortraitEffects {
        opacity: 0.8,
        blur_radius: 4.0,
        glow_level: 0.5,
        ..PortraitEffects::default()
    };
    let fx = compose_token(&comp, Some(&overlay), None, Some(&portrait), (64, 64));
    assert!(fx.width() > 0 && fx.height() > 0);
}

#[test]
fn test_all_output_encoders_and_rptok() {
    let mut img = RgbaImage::from_pixel(32, 32, Rgba([0, 0, 0, 0]));
    for y in 4..28 {
        for x in 4..28 {
            img.put_pixel(x, y, Rgba([80, 160, 240, 255]));
        }
    }
    for &fmt in OutputImageFormat::ALL {
        let bytes = encode_image_bytes(&img, fmt)
            .unwrap_or_else(|e| panic!("Encoding {fmt:?} failed: {e}"));
        assert!(!bytes.is_empty());
        let decoded = image::load_from_memory(&bytes)
            .unwrap_or_else(|e| panic!("Round-trip decode for {fmt:?} failed: {e}"));
        assert_eq!((decoded.width(), decoded.height()), (32, 32));
    }

    let tmp_rptok = std::env::temp_dir().join("tokentool_rs_test_token.rptok");
    write_rptok_file("Orc Warrior", &img, Some(&img), &tmp_rptok).expect("write .rptok");
    assert!(tmp_rptok.is_file());
    let _ = std::fs::remove_file(&tmp_rptok);
}

#[test]
fn test_naming_and_version_comparison() {
    assert_eq!(clean_file_name("Orc%20King:1*?"), "Orc King_1__");
    assert_eq!(
        search_url("https://example.com/art/Red-Dragon.PNG?size=large"),
        "Red-Dragon"
    );

    let mut suffix = "0001".to_string();
    let p1 = build_output_path(
        Path::new("out"),
        "Goblin",
        OutputImageFormat::Webp,
        true,
        &mut suffix,
        true,
    );
    assert_eq!(p1, Path::new("out").join("Goblin_0001.webp"));
    assert_eq!(suffix, "0002");

    assert!(is_newer_version("2.2.1", "2.1"));
    assert!(is_newer_version("2.1", "2"));
    assert!(!is_newer_version("2.1", "2.1.0"));
    assert!(!is_newer_version("DEVELOPMENT", "2.1"));
}

#[test]
fn test_overlay_hsl_tinting_and_inner_shadow() {
    let mut ov_rgba = RgbaImage::from_pixel(64, 64, Rgba([0, 0, 0, 0]));
    // Silver ring border (top/bottom/left/right 8px)
    for y in 0..64 {
        for x in 0..64 {
            if !(8..56).contains(&x) || !(8..56).contains(&y) {
                ov_rgba.put_pixel(x, y, Rgba([190, 190, 190, 255]));
            }
        }
    }
    let tint = OverlayTint {
        hue_shift_deg: 0.0,
        saturation: 0.0,
        brightness: 0.0,
        tint_color: [220, 40, 40, 200],
        inner_shadow_opacity: 0.6,
        inner_shadow_blur: 4.0,
    };
    let tinted = apply_overlay_tint(&ov_rgba, &tint);
    let corner = tinted.get_pixel(2, 2).0;
    assert!(corner[0] > corner[1] + 50 && corner[0] > corner[2] + 50, "border should be tinted red, got {corner:?}");
    assert_eq!(tinted.get_pixel(32, 32)[3], 0, "transparent center must stay transparent");

    // Inner shadow darkens bright portrait pixels right next to the border
    let overlay = LoadedOverlay {
        overlay_rgba: ov_rgba,
        mask_alpha: GrayImage::from_pixel(64, 64, Luma([0])),
        source_format: OverlaySourceFormat::Psd,
        native_width: 64,
        native_height: 64,
        name: "ring".into(),
        file_type_label: "PSD".into(),
    };
    let white_portrait = RgbaImage::from_pixel(64, 64, Rgba([255, 255, 255, 255]));
    let comp = TokenComposition {
        overlay_width: 64,
        overlay_height: 64,
        portrait_transform: LayerTransform::default(),
        overlay_tint: tint,
        ..TokenComposition::default()
    };
    let out = compose_token(&comp, Some(&overlay), None, Some(&white_portrait), (64, 64));
    let near_edge = out.get_pixel(10, 10).0;
    let center = out.get_pixel(32, 32).0;
    assert!(near_edge[0] < center[0], "inner shadow should darken interior near border: {near_edge:?} vs {center:?}");
}

#[test]
fn test_portrait_tone_grading_and_flip() {
    // Left half red, right half blue
    let mut portrait = RgbaImage::new(32, 32);
    for y in 0..32 {
        for x in 0..32 {
            let c = if x < 16 { Rgba([240, 20, 20, 255]) } else { Rgba([20, 20, 240, 255]) };
            portrait.put_pixel(x, y, c);
        }
    }
    let mut comp = TokenComposition {
        overlay_width: 32,
        overlay_height: 32,
        portrait_transform: LayerTransform {
            flip_x: true,
            ..LayerTransform::default()
        },
        auto_crop_export: false,
        ..TokenComposition::default()
    };

    let flipped = compose_token(&comp, None, None, Some(&portrait), (32, 32));
    // After flip_x, left side should now be blue!
    let left_px = flipped.get_pixel(4, 16).0;
    assert!(left_px[2] > 200 && left_px[0] < 50, "flip_x should move blue to left: {left_px:?}");

    // Grayscale mode makes R == G == B
    comp.portrait_effects.grayscale = true;
    let gray = compose_token(&comp, None, None, Some(&portrait), (32, 32));
    let gpx = gray.get_pixel(4, 16).0;
    assert!((gpx[0] as i16 - gpx[1] as i16).abs() <= 1 && (gpx[1] as i16 - gpx[2] as i16).abs() <= 1);
}

#[test]
fn test_popout_frame_break_renders_over_overlay_and_outside_clip() {
    // 64x64 overlay: solid red frame covering top half (y < 20), mask cuts out y < 12!
    let mut ov_rgba = RgbaImage::from_pixel(64, 64, Rgba([0, 0, 0, 0]));
    let mut mask = GrayImage::from_pixel(64, 64, Luma([0]));
    for y in 0..20 {
        for x in 0..64 {
            ov_rgba.put_pixel(x, y, Rgba([255, 0, 0, 255]));
            if y < 12 {
                mask.put_pixel(x, y, Luma([255]));
            }
        }
    }
    let overlay = LoadedOverlay {
        overlay_rgba: ov_rgba,
        mask_alpha: mask,
        source_format: OverlaySourceFormat::Psd,
        native_width: 64,
        native_height: 64,
        name: "frame".into(),
        file_type_label: "PSD".into(),
    };
    // Green portrait (64x64)
    let portrait = RgbaImage::from_pixel(64, 64, Rgba([0, 220, 0, 255]));
    let mut masks = PortraitMasks::default();
    let pm = masks.ensure_popout_mask(64, 64);
    // Paint center-top pop-out region (x=24..40, y=0..24) breaking OVER the red frame!
    fill_mask_polygon(pm, &[(24.0, 0.0), (40.0, 0.0), (40.0, 24.0), (24.0, 24.0)], 255);

    let comp = TokenComposition {
        overlay_width: 64,
        overlay_height: 64,
        portrait_transform: LayerTransform::default(),
        clip_portrait: true,
        auto_crop_export: false,
        ..TokenComposition::default()
    };

    let out = compose_token_with_masks(&comp, Some(&overlay), None, Some(&portrait), Some(&masks), (64, 64));
    // Working canvas is padded by 16px on each side (96x96) when pop-out is active:
    // Overlay top-left is at (16, 16); popped-out center-top (32+16, 10+16) = (48, 26) must be GREEN (over red frame!)
    let pop_px = out.get_pixel(48, 26).0;
    assert!(pop_px[1] > 180 && pop_px[0] < 40, "pop-out region must render green OVER red frame, got {pop_px:?}");
    // Non-popped corner on red frame (4+16, 16+16) = (20, 32) must still be RED!
    let frame_px = out.get_pixel(20, 32).0;
    assert!(frame_px[0] > 200 && frame_px[1] < 40, "non-popout frame must remain red, got {frame_px:?}");
}

#[test]
fn test_auto_corner_bg_removal_magic_wand_brush_and_polygon() {
    // 64x64 white background with a 24x24 solid blue square subject in the center
    let mut img = RgbaImage::from_pixel(64, 64, Rgba([250, 250, 250, 255]));
    for y in 20..44 {
        for x in 20..44 {
            img.put_pixel(x, y, Rgba([20, 60, 220, 255]));
        }
    }
    let erase_mask = auto_corner_remove_bg(&img, 12.0, 0.0);
    assert_eq!(erase_mask.get_pixel(2, 2)[0], 255, "white corner must be marked erased");
    assert_eq!(erase_mask.get_pixel(32, 32)[0], 0, "blue subject center must be preserved");

    let cutout = apply_erase_mask(&img, &erase_mask, true);
    assert_eq!(cutout.get_pixel(2, 2)[3], 0, "erased corner must be transparent");
    assert_eq!(cutout.get_pixel(32, 32)[3], 255, "subject center must stay opaque");

    // Brush stroke + magic wand restore
    let mut m = GrayImage::from_pixel(64, 64, Luma([0]));
    paint_mask_stroke(&mut m, (10.0, 10.0), (50.0, 10.0), 4.0, 0.8, 255);
    assert_eq!(m.get_pixel(30, 10)[0], 255);
    magic_wand_mask(&img, &mut m, 32, 32, 10.0, true, true, 0.0);
    assert_eq!(m.get_pixel(32, 32)[0], 255);
}

#[test]
fn test_badge_rendering_and_swarm_multi_variants() {
    let mut img = RgbaImage::from_pixel(128, 128, Rgba([40, 80, 120, 255]));
    let badge = TokenBadge {
        enabled: true,
        text: "7".into(),
        corner: BadgeCorner::BottomRight,
        ..TokenBadge::default()
    };
    draw_token_badge(&mut img, &badge);
    // Bottom-right region around badge center should now be crimson badge bg or white text, not original blue
    let p = img.get_pixel(110, 110).0;
    assert!(p[0] > 100, "badge must paint over bottom-right corner, got {p:?}");

    let tmp_dir = std::env::temp_dir().join("tokentool_rs_swarm_test");
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let comp = TokenComposition {
        overlay_width: 64,
        overlay_height: 64,
        portrait_transform: LayerTransform::default(),
        ..TokenComposition::default()
    };
    let port = RgbaImage::from_pixel(64, 64, Rgba([90, 140, 200, 255]));
    let paths = export_swarm_variants(
        &comp,
        None,
        None,
        Some(&port),
        None,
        (64, 64),
        &tmp_dir,
        "Goblin",
        OutputImageFormat::Png,
        4,
        false,
        true,
    )
    .expect("swarm export");
    assert_eq!(paths.len(), 4);
    assert!(tmp_dir.join("Goblin_1.png").is_file());
    assert!(tmp_dir.join("Goblin_4.png").is_file());
    // Exporting a second swarm into the same directory must deduplicate rather than overwrite
    let paths2 = export_swarm_variants(
        &comp,
        None,
        None,
        Some(&port),
        None,
        (64, 64),
        &tmp_dir,
        "Goblin",
        OutputImageFormat::Png,
        2,
        false,
        true,
    )
    .expect("swarm export dedup");
    assert_eq!(paths2.len(), 2);
    assert!(tmp_dir.join("Goblin_1_2.png").is_file());
    assert!(tmp_dir.join("Goblin_2_2.png").is_file());
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_parallel_batch_export_dir_and_zip() {
    let tmp_dir = std::env::temp_dir().join("tokentool_rs_batch_test");
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let out_dir = tmp_dir.join("dir_out");
    let out_zip = tmp_dir.join("tokens.zip");

    let items = vec![
        BatchInputItem {
            name: "Orc".into(),
            portrait: RgbaImage::from_pixel(48, 48, Rgba([40, 160, 40, 255])),
            transform: LayerTransform::default(),
            masks: None,
        },
        BatchInputItem {
            name: "Orc".into(), // duplicate name must auto-deduplicate to Orc_2
            portrait: RgbaImage::from_pixel(48, 48, Rgba([160, 40, 40, 255])),
            transform: LayerTransform::default(),
            masks: None,
        },
    ];
    let comp = TokenComposition {
        overlay_width: 64,
        overlay_height: 64,
        ..TokenComposition::default()
    };
    let n1 = run_batch_export(
        &items,
        &comp,
        None,
        None,
        OutputImageFormat::Png,
        &BatchOutputTarget::Directory(out_dir.clone()),
    )
    .expect("batch dir");
    assert_eq!(n1, 2);
    assert!(out_dir.join("Orc.png").is_file());
    assert!(out_dir.join("Orc_2.png").is_file());

    let n2 = run_batch_export(
        &items,
        &comp,
        None,
        None,
        OutputImageFormat::Webp,
        &BatchOutputTarget::ZipArchive(out_zip.clone()),
    )
    .expect("batch zip");
    assert_eq!(n2, 2);
    assert!(out_zip.is_file());
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_foundry_dynamic_ring_and_style_preset_roundtrip() {
    let portrait = RgbaImage::from_pixel(100, 100, Rgba([200, 120, 60, 255]));
    let comp = TokenComposition {
        overlay_width: 256,
        overlay_height: 256,
        portrait_transform: LayerTransform::fit_to_frame(100, 100, 256, 256, false),
        ..TokenComposition::default()
    };

    let foundry = compose_foundry_dynamic_subject(&comp, &portrait, None, 256, 0.80);
    assert_eq!(foundry.dimensions(), (256, 256));
    assert_eq!(foundry.get_pixel(0, 0)[3], 0, "outer ring headroom must be transparent");
    assert_eq!(foundry.get_pixel(128, 128)[3], 255, "subject center must be opaque");

    let save = SaveOptions::default();
    let preset = StylePreset::from_current("Tormenta Boss".into(), &comp, &save);
    let tmp = std::env::temp_dir().join("tokentool_rs_preset.ttstyle");
    save_style_preset(&tmp, &preset).expect("save preset");
    let loaded = load_style_preset(&tmp).expect("load preset");
    assert_eq!(loaded, preset);
    let _ = std::fs::remove_file(&tmp);
}


#[test]
fn test_procedural_frame_studio_all_shapes_and_psd_roundtrip() {
    use tokentool_core::{
        generate_procedural_overlay, load_overlay, write_tokentool_psd, FrameFillStyle, FrameShape,
        ProceduralFrameSpec,
    };

    for shape in FrameShape::ALL {
        let spec = ProceduralFrameSpec {
            shape,
            size: 128,
            ..ProceduralFrameSpec::default()
        };
        let ov = generate_procedural_overlay(&spec);
        assert_eq!(ov.native_width, 128);
        assert_eq!(ov.native_height, 128);
        // Center must be unmasked interior (mask_alpha == 0)
        assert_eq!(
            ov.mask_alpha.get_pixel(64, 64)[0],
            0,
            "shape {:?} center should be open interior",
            shape
        );
        // Outer corner must be masked cutout (mask_alpha == 255)
        assert_eq!(
            ov.mask_alpha.get_pixel(0, 0)[0],
            255,
            "shape {:?} outer corner should be cut out",
            shape
        );
        // At least some visible ring pixels must be drawn
        let opaque_ring = ov.overlay_rgba.pixels().filter(|p| p[3] > 200).count();
        assert!(opaque_ring > 500, "shape {:?} ring should be visible", shape);
    }

    // Write a real 2-layer TokenTool PSD and reload through load_overlay()
    let mut spec = ProceduralFrameSpec::preset_arcane_neon();
    spec.size = 128;
    spec.fill_style = FrameFillStyle::NeonGlow;
    let generated = generate_procedural_overlay(&spec);

    let tmp = std::env::temp_dir().join("tokentool_rs_frame_studio_test.psd");
    write_tokentool_psd(&generated, &tmp).expect("write 2-layer psd");

    let reloaded = load_overlay(&tmp).expect("reload generated 2-layer psd");
    assert_eq!(reloaded.native_width, 128);
    assert_eq!(reloaded.native_height, 128);
    assert_eq!(reloaded.mask_alpha.get_pixel(64, 64)[0], 0);
    assert_eq!(reloaded.mask_alpha.get_pixel(0, 0)[0], 255);
    assert_eq!(
        reloaded.overlay_rgba.as_raw(),
        generated.overlay_rgba.as_raw(),
        "reloaded PSD overlay pixels must round-trip losslessly"
    );
    let _ = std::fs::remove_file(&tmp);
}

#[test]
fn test_smart_foreground_cutout_gradient_background() {
    use tokentool_core::smart_foreground_cutout;

    // Synthetic portrait with a vertical sky-to-parchment gradient background and a distinct crimson knight at center
    let mut img = RgbaImage::new(160, 160);
    for y in 0..160 {
        let t = y as f32 / 159.0;
        let bg_r = (210.0 + 35.0 * t) as u8;
        let bg_g = (225.0 - 15.0 * t) as u8;
        let bg_b = (242.0 - 40.0 * t) as u8;
        for x in 0..160 {
            let dx = x as f32 - 80.0;
            let dy = y as f32 - 80.0;
            if dx * dx + dy * dy <= 42.0 * 42.0 {
                img.put_pixel(x, y, Rgba([165, 32, 38, 255]));
            } else {
                img.put_pixel(x, y, Rgba([bg_r, bg_g, bg_b, 255]));
            }
        }
    }

    let erase = smart_foreground_cutout(&img, 0.50);
    // Outer corners of gradient background must be erased (>= 200)
    assert!(erase.get_pixel(4, 4)[0] > 200, "top-left corner should be erased");
    assert!(erase.get_pixel(155, 4)[0] > 200, "top-right corner should be erased");
    assert!(erase.get_pixel(4, 155)[0] > 200, "bottom-left corner should be erased");
    // Center character subject must be preserved (== 0)
    assert_eq!(erase.get_pixel(80, 80)[0], 0, "center subject must remain intact");
}

#[test]
fn test_smart_auto_frame_full_body_centers_head() {
    use tokentool_core::{smart_auto_frame, SmartFrameFocus};

    // Tall 200x400 transparent full-body character:
    // Head circle centered at (100, 62), radius 28; torso/legs down to y = 370.
    let mut img = RgbaImage::from_pixel(200, 400, Rgba([0, 0, 0, 0]));
    for y in 30..370 {
        for x in 45..155 {
            let dx_h = x as f32 - 100.0;
            let dy_h = y as f32 - 62.0;
            if dx_h * dx_h + dy_h * dy_h <= 28.0 * 28.0 {
                img.put_pixel(x, y, Rgba([220, 170, 130, 255]));
            } else if (92..=365).contains(&y) && (62..=138).contains(&x) {
                img.put_pixel(x, y, Rgba([45, 58, 92, 255]));
            }
        }
    }
    // Add high-contrast eyes in head
    for y in 56..64 {
        for x in 86..94 {
            img.put_pixel(x, y, Rgba([20, 20, 20, 255]));
        }
        for x in 106..114 {
            img.put_pixel(x, y, Rgba([20, 20, 20, 255]));
        }
    }

    let res = smart_auto_frame(&img, None, 256, 256, SmartFrameFocus::PortraitHead);
    // Focal point should detect the upper head (y < 140), NOT the torso midpoint (y = 200)!
    assert!(
        res.focal_center[1] < 140.0,
        "expected focal_center y in upper head zone, got {:?}",
        res.focal_center
    );
    // Verify transform places head center (100, 62) in the upper half of the 256x256 token!
    let dst_head_y = 128.0 + res.transform.translate_y + (62.0 - 200.0) * res.transform.scale;
    assert!(
        (45.0..=155.0).contains(&dst_head_y),
        "head should map cleanly into token frame (45..155), got dst_head_y={dst_head_y:.1} (scale={:.2}, ty={:.1})",
        res.transform.scale,
        res.transform.translate_y
    );
    assert!(
        res.transform.scale > 1.0,
        "full-body portrait should zoom in onto head/shoulders, got scale={:.2}",
        res.transform.scale
    );
}

#[test]
fn test_animated_token_webp_and_gif_roundtrip() {
    use std::io::Cursor;
    use tokentool_core::{
        decode_gif_frames, encode_animated_gif, encode_animated_webp, generate_procedural_overlay,
        render_animation_frames, ProceduralFrameSpec, TokenAnimationEffect, TokenAnimationSpec,
        TokenComposition,
    };

    let mut ov_spec = ProceduralFrameSpec::preset_gold_bevel();
    ov_spec.size = 64;
    let ov = generate_procedural_overlay(&ov_spec);
    let portrait = RgbaImage::from_pixel(64, 64, Rgba([65, 110, 185, 255]));

    let comp = TokenComposition {
        overlay_width: 64,
        overlay_height: 64,
        ..TokenComposition::default()
    };

    // Test every procedural animation effect renders cleanly
    for eff in TokenAnimationEffect::ALL {
        let anim_spec = TokenAnimationSpec {
            effect: eff,
            frame_count: 6,
            fps: 12,
            ..TokenAnimationSpec::default()
        };
        let frames = render_animation_frames(&comp, Some(&ov), None, Some(&portrait), None, &anim_spec);
        assert_eq!(frames.len(), 6);
        assert_eq!(frames[0].0.dimensions(), (64, 64));
    }

    // Encode & round-trip verify Animated WebP (VP8X/ANIM/ANMF/VP8L) with image-webp decoder
    let spin_spec = TokenAnimationSpec {
        effect: TokenAnimationEffect::SpinOverlay,
        frame_count: 6,
        fps: 15,
        ..TokenAnimationSpec::default()
    };
    let frames = render_animation_frames(&comp, Some(&ov), None, Some(&portrait), None, &spin_spec);
    let webp_bytes = encode_animated_webp(&frames).expect("encode animated webp");
    let mut dec = image_webp::WebPDecoder::new(Cursor::new(&webp_bytes)).expect("decode animated webp");
    assert!(dec.is_animated(), "WebP must report is_animated() == true");
    assert_eq!(dec.num_frames(), 6, "WebP must contain exactly 6 frames");
    assert_eq!(dec.dimensions(), (64, 64));
    let mut first_buf = vec![0u8; dec.output_buffer_size().unwrap()];
    dec.read_frame(&mut first_buf).expect("read first WebP animation frame");

    // Encode & round-trip verify Animated GIF
    let gif_bytes = encode_animated_gif(&frames).expect("encode animated gif");
    let decoded_gif = decode_gif_frames(&gif_bytes).expect("decode animated gif");
    assert_eq!(decoded_gif.len(), 6, "GIF must round-trip 6 frames");
    assert_eq!(decoded_gif[0].0.dimensions(), (64, 64));
}


#[test]
fn test_transparent_png_ring_auto_masking_and_tormenta_overlays() {
    use tokentool_core::{compose_token, load_overlay, overlay::load_raster_overlay_bytes, TokenComposition};

    // 1. Synthetic transparent PNG ring (no magenta!) like Tormenta20 & Foundry Tokenizer frames
    let mut ring = RgbaImage::from_pixel(128, 128, Rgba([0, 0, 0, 0]));
    for y in 0..128u32 {
        for x in 0..128u32 {
            let d = ((x as f32 - 64.0).powi(2) + (y as f32 - 64.0).powi(2)).sqrt();
            if (48.0..=58.0).contains(&d) {
                ring.put_pixel(x, y, Rgba([185, 24, 24, 255]));
            }
        }
    }
    let mut png_bytes = Vec::new();
    ring.write_to(&mut std::io::Cursor::new(&mut png_bytes), image::ImageFormat::Png)
        .expect("encode png");

    let ov = load_raster_overlay_bytes(
        &png_bytes,
        Path::new("tormenta_ring.png"),
        "Tormenta Ring".to_string(),
        "PNG File".to_string(),
    )
    .expect("load transparent png overlay");

    // Exterior corners MUST be masked out (255), interior center MUST be open (0)!
    assert_eq!(ov.mask_alpha.get_pixel(0, 0)[0], 255, "outer corner must be clipped");
    assert_eq!(ov.mask_alpha.get_pixel(127, 127)[0], 255, "bottom-right corner must be clipped");
    assert_eq!(ov.mask_alpha.get_pixel(64, 64)[0], 0, "interior center must remain visible");

    // Composing a solid portrait with this ring MUST leave outer corners 100% transparent!
    let portrait = RgbaImage::from_pixel(128, 128, Rgba([40, 180, 90, 255]));
    let comp = TokenComposition {
        portrait_transform: LayerTransform::default(),
        overlay_width: 128,
        overlay_height: 128,
        auto_crop_export: false,
        ..TokenComposition::default()
    };
    let tok = compose_token(&comp, Some(&ov), None, Some(&portrait), (128, 128));
    assert_eq!(tok.get_pixel(0, 0)[3], 0, "portrait must NOT bleed into top-left corner outside ring");
    assert_eq!(tok.get_pixel(127, 0)[3], 0, "portrait must NOT bleed into top-right corner outside ring");
    assert_eq!(tok.get_pixel(64, 64)[3], 255, "portrait must be visible inside ring center");

    // 2. If user's Tormenta overlays exist locally, verify ALL of them clip corners cleanly!
    let tormenta_dir = tokentool_core::default_app_home().join("overlays").join("Tormenta");
    if tormenta_dir.is_dir() {
        for entry in std::fs::read_dir(&tormenta_dir).unwrap().flatten() {
            let p = entry.path();
            if p.is_file() && tokentool_core::is_supported_overlay_path(&p) {
                let loaded = load_overlay(&p).expect("load Tormenta overlay");
                let (w, h) = (loaded.native_width, loaded.native_height);
                assert_eq!(
                    loaded.mask_alpha.get_pixel(0, 0)[0],
                    255,
                    "Tormenta overlay {:?} must mask outer corner",
                    p
                );
                assert_eq!(
                    loaded.mask_alpha.get_pixel(w / 2, h / 2)[0],
                    0,
                    "Tormenta overlay {:?} must keep center open",
                    p
                );
            }
        }
    }
}

#[test]
fn test_auto_popout_preserves_side_ring_and_breaks_top_arch() {
    use tokentool_core::{
        compose_token_with_masks, compute_auto_popout_mask, generate_procedural_overlay,
        PortraitMasks, ProceduralFrameSpec, TokenComposition,
    };

    let mut ov_spec = ProceduralFrameSpec::preset_gold_bevel();
    ov_spec.size = 128;
    let ov = generate_procedural_overlay(&ov_spec);

    // Transparent portrait with a knight figure occupying center & rising above top of ring
    let mut port = RgbaImage::from_pixel(128, 128, Rgba([0, 0, 0, 0]));
    for y in 4..120u32 {
        for x in 28..100u32 {
            port.put_pixel(x, y, Rgba([30, 80, 210, 255]));
        }
    }

    let comp = TokenComposition {
        portrait_transform: LayerTransform {
            translate_y: -18.0,
            ..LayerTransform::default()
        },
        overlay_width: 128,
        overlay_height: 128,
        ..TokenComposition::default()
    };

    let (em, pop) = compute_auto_popout_mask(&port, None, &comp);
    // Top of head (x=64, y=10 -> canvas y=-8) should be popped out (> 200)
    assert!(pop.get_pixel(64, 10)[0] > 200, "top of head must be popped out");
    // Lower torso/bottom (x=64, y=105 -> canvas y=87) must NOT be popped out (== 0)
    assert_eq!(pop.get_pixel(64, 105)[0], 0, "lower body must stay behind bottom ring");
    // Side walls at canvas midline (x=30, y=82 -> canvas y=64) must stay behind side ring (== 0)!
    assert_eq!(pop.get_pixel(30, 82)[0], 0, "side body must stay behind side ring");

    let masks = PortraitMasks {
        erase_mask: em,
        popout_mask: Some(pop),
    };
    let tok = compose_token_with_masks(&comp, Some(&ov), None, Some(&port), Some(&masks), (128, 128));
    assert!(tok.height() > 128, "pop-out headroom should expand canvas");
}


#[test]
fn test_smart_cutout_pocket_speck_cleanup_and_foundry_circular_clip() {
    use tokentool_core::{
        compose_foundry_dynamic_subject, smart_foreground_cutout, LayerTransform, TokenComposition,
    };

    // 1. White studio background with a dark hollow donut (trapping a white interior pocket!) + tiny corner speck
    let mut img = RgbaImage::from_pixel(160, 160, Rgba([252, 252, 252, 255]));
    for y in 0..160u32 {
        for x in 0..160u32 {
            let d = ((x as f32 - 80.0).powi(2) + (y as f32 - 80.0).powi(2)).sqrt();
            if (26.0..=54.0).contains(&d) {
                img.put_pixel(x, y, Rgba([38, 42, 54, 255]));
            }
        }
    }
    // Tiny 3x3 detached watermark speck in bottom-right corner
    for y in 148..151 {
        for x in 148..151 {
            img.put_pixel(x, y, Rgba([25, 25, 25, 255]));
        }
    }

    let erase = smart_foreground_cutout(&img, 0.50);
    // Exterior white corner erased
    assert!(erase.get_pixel(2, 2)[0] > 200, "exterior white must be erased");
    // Trapped interior white pocket erased!
    assert!(erase.get_pixel(80, 80)[0] > 200, "enclosed white pocket must be erased");
    // Tiny detached corner speck erased!
    assert!(erase.get_pixel(149, 149)[0] > 200, "tiny detached watermark speck must be erased");
    // Dark armor ring body kept!
    assert!(erase.get_pixel(80, 40)[0] < 40, "dark subject ring must be preserved");

    // 2. Foundry Dynamic Ring on a full-bleed solid portrait MUST clip cleanly to Foundry's circular ring!
    let solid = RgbaImage::from_pixel(256, 256, Rgba([160, 40, 45, 255]));
    let comp = TokenComposition {
        overlay_width: 256,
        overlay_height: 256,
        portrait_transform: LayerTransform::default(),
        ..TokenComposition::default()
    };
    let ring_out = compose_foundry_dynamic_subject(&comp, &solid, None, 256, 0.80);
    // Center inside circle (r = 102.4) must be opaque
    assert_eq!(ring_out.get_pixel(128, 128)[3], 255, "center inside Foundry ring must be opaque");
    // Bottom edge outside circle (128, 245 -> dist=117 > 102.4) MUST be clipped transparent!
    assert_eq!(ring_out.get_pixel(128, 245)[3], 0, "bottom outside Foundry circle must be transparent");
    // Top-left outside circle (40, 40 -> dist=124 > 102.4) MUST be clipped transparent!
    assert_eq!(ring_out.get_pixel(40, 40)[3], 0, "corner outside Foundry circle must be transparent");
}

#[test]
fn test_p0_security_and_bug_regressions() {
    // 1. Unicode PT-BR filename preservation + path traversal & Windows device blocking
    assert_eq!(clean_file_name("Dragão Vermelho"), "Dragão Vermelho");
    assert_eq!(clean_file_name("Ameaça Élfica... "), "Ameaça Élfica");
    assert_eq!(clean_file_name(".."), "");
    assert_eq!(clean_file_name("."), "");
    assert_eq!(clean_file_name("CON"), "_CON");
    assert_eq!(clean_file_name("nul.png"), "_nul.png");
    assert_eq!(strip_invalid_filename_chars("Dragão: 1*"), "Dragão_ 1_");
    assert!(is_unsafe_unc_path(Path::new(r"\\attacker\share\evil.png")));
    assert!(is_unsafe_unc_path(Path::new("//attacker/share/evil.png")));
    assert!(!is_unsafe_unc_path(Path::new(r"C:\Users\hero\token.png")));

    // 2. Diamond / Hexagon / Octagon tips must stay intact inside the canvas (BUG-09)
    for shape in [FrameShape::Diamond, FrameShape::Hexagon, FrameShape::Octagon] {
        let spec = ProceduralFrameSpec {
            shape,
            size: 128,
            drop_shadow: false,
            ..ProceduralFrameSpec::default()
        };
        let ov = generate_procedural_overlay(&spec);
        // Very top/bottom/left/right border pixels must be masked exterior (no clipped open holes!)
        assert_eq!(ov.mask_alpha.get_pixel(64, 0)[0], 255, "{shape:?} top edge must be masked exterior");
        assert_eq!(ov.mask_alpha.get_pixel(64, 127)[0], 255, "{shape:?} bottom edge must be masked exterior");
        assert_eq!(ov.mask_alpha.get_pixel(0, 64)[0], 255, "{shape:?} left edge must be masked exterior");
        assert_eq!(ov.mask_alpha.get_pixel(127, 64)[0], 255, "{shape:?} right edge must be masked exterior");
    }

    // 3. SpinOverlay rotates mask_alpha alongside overlay_rgba (BUG-10)
    let dspec = ProceduralFrameSpec {
        shape: FrameShape::Diamond,
        size: 128,
        ..ProceduralFrameSpec::default()
    };
    let diamond = generate_procedural_overlay(&dspec);
    let solid_port = RgbaImage::from_pixel(128, 128, Rgba([50, 180, 90, 255]));
    let comp = TokenComposition {
        overlay_width: 128,
        overlay_height: 128,
        portrait_transform: LayerTransform::default(),
        ..TokenComposition::default()
    };
    let anim_spec = TokenAnimationSpec {
        effect: TokenAnimationEffect::SpinOverlay,
        ..TokenAnimationSpec::default()
    };
    // At phase=0.125 (45 deg rotation), diamond becomes axis-aligned square: top-mid (64, 6) is now cut out!
    let f0 = render_animation_frame(&comp, Some(&diamond), None, Some(&solid_port), None, &anim_spec, 0.0);
    let f45 = render_animation_frame(&comp, Some(&diamond), None, Some(&solid_port), None, &anim_spec, 0.125);
    assert_ne!(f0.as_raw(), f45.as_raw(), "SpinOverlay must rotate frame & mask");

    // 4. fill_mask_polygon on 0-dim mask & out-of-bounds polygon must NOT panic or paint edges (BUG-05)
    let mut zero_mask = GrayImage::new(0, 0);
    fill_mask_polygon(&mut zero_mask, &[(0.0, 0.0), (10.0, 0.0), (5.0, 10.0)], 255);
    let mut oob_mask = GrayImage::from_pixel(32, 32, Luma([0]));
    fill_mask_polygon(&mut oob_mask, &[(-50.0, -50.0), (-10.0, -50.0), (-30.0, -10.0)], 255);
    assert!(oob_mask.as_raw().iter().all(|&v| v == 0), "out-of-bounds polygon must not paint border stripes");

    // 5. smart_auto_frame on bottom-row-only opaque pixels must NOT panic (BUG-04)
    let mut bottom_only = RgbaImage::from_pixel(64, 64, Rgba([0, 0, 0, 0]));
    for x in 10..54 {
        bottom_only.put_pixel(x, 63, Rgba([220, 180, 140, 255]));
    }
    let _ = smart_auto_frame(&bottom_only, None, 128, 128, SmartFrameFocus::PortraitHead);

    // 6. compute_auto_popout_mask with mismatched erase_mask dims must NOT panic (BUG-01 defense)
    let small_mask = GrayImage::from_pixel(32, 32, Luma([0]));
    let big_port = RgbaImage::from_pixel(96, 96, Rgba([100, 120, 140, 255]));
    let (_, pop) = compute_auto_popout_mask(&big_port, Some(&small_mask), &comp);
    assert_eq!(pop.dimensions(), (96, 96));

    // 7. Malicious TOML preset with NaN/Inf/UNC/huge dimensions is sanitized (HIGH-SEC-03)
    let evil_toml = r#"
        name = "Evil"
        overlay_path = "\\\\evil.example\\share\\ntlm.png"
        overlay_width = 999999
        overlay_height = 999999
        overlay_opacity = nan
        [portrait_effects]
        outer_shadow_blur = inf
        blur_radius = nan
    "#;
    let parsed = style_preset_from_toml_string(evil_toml).expect("parse sanitized preset");
    assert!(parsed.overlay_path.is_none(), "UNC overlay_path must be stripped");
    assert!(parsed.overlay_width <= 4096 && parsed.overlay_height <= 4096);
    assert!(parsed.overlay_opacity.is_finite());
    assert!(parsed.portrait_effects.outer_shadow_blur.is_finite());
    assert!(parsed.portrait_effects.blur_radius.is_finite());

    // 8. Malicious PSD header claiming 30000x30000 must be rejected immediately without OOM (CRIT-SEC-04)
    let mut bomb_psd = vec![0u8; 64];
    bomb_psd[0..4].copy_from_slice(b"8BPS");
    bomb_psd[4..6].copy_from_slice(&1u16.to_be_bytes());
    bomb_psd[14..18].copy_from_slice(&30_000u32.to_be_bytes());
    bomb_psd[18..22].copy_from_slice(&30_000u32.to_be_bytes());
    bomb_psd[22..24].copy_from_slice(&8u16.to_be_bytes());
    bomb_psd[24..26].copy_from_slice(&3u16.to_be_bytes());
    assert!(
        load_overlay_from_bytes("bomb", "psd", &bomb_psd).is_err(),
        "30000x30000 PSD bomb must fail safely"
    );
}

#[test]
fn test_p1_compositor_quality_foundry_and_batch_masks() {
    // 1. Inner shadow must NOT leak outside the clipped border exterior (BUG-09)
    let spec = ProceduralFrameSpec {
        size: 128,
        drop_shadow: false,
        ..ProceduralFrameSpec::default()
    };
    let ov = generate_procedural_overlay(&spec);
    let portrait = RgbaImage::from_pixel(128, 128, Rgba([240, 240, 240, 255]));
    let comp = TokenComposition {
        overlay_width: 128,
        overlay_height: 128,
        portrait_transform: LayerTransform::default(),
        overlay_tint: OverlayTint {
            inner_shadow_opacity: 0.85,
            inner_shadow_blur: 6.0,
            ..OverlayTint::default()
        },
        auto_crop_export: false,
        ..TokenComposition::default()
    };
    let out = compose_token(&comp, Some(&ov), None, Some(&portrait), (128, 128));
    // Corners (0,0) and (127,127) are outside the circular frame and must remain strictly transparent!
    assert_eq!(out.get_pixel(0, 0)[3], 0, "top-left exterior must not leak inner shadow");
    assert_eq!(out.get_pixel(127, 127)[3], 0, "bottom-right exterior must not leak inner shadow");

    // 2. Smooth anti-aliased clipping preserves fractional mask alpha (not harsh 0/255 cutoff)
    let mut soft_mask = GrayImage::from_pixel(32, 32, Luma([0]));
    soft_mask.put_pixel(16, 16, Luma([128])); // 50% masked
    let soft_ov = LoadedOverlay {
        overlay_rgba: RgbaImage::from_pixel(32, 32, Rgba([0, 0, 0, 0])),
        mask_alpha: soft_mask,
        source_format: OverlaySourceFormat::Psd,
        native_width: 32,
        native_height: 32,
        name: "soft".into(),
        file_type_label: "PSD".into(),
    };
    let solid = RgbaImage::from_pixel(32, 32, Rgba([200, 100, 50, 255]));
    let c32 = TokenComposition {
        overlay_width: 32,
        overlay_height: 32,
        portrait_transform: LayerTransform::default(),
        auto_crop_export: false,
        ..TokenComposition::default()
    };
    let clipped = compose_token(&c32, Some(&soft_ov), None, Some(&solid), (32, 32));
    let mid_alpha = clipped.get_pixel(16, 16)[3];
    assert!(
        (110..=145).contains(&mid_alpha),
        "50% mask alpha must produce smooth ~127 alpha, got {mid_alpha}"
    );

    // 3. Glow must weight by bloom alpha so transparent corners never brighten into a square halo
    let mut center_dot = RgbaImage::from_pixel(64, 64, Rgba([0, 0, 0, 0]));
    for y in 24..40 {
        for x in 24..40 {
            center_dot.put_pixel(x, y, Rgba([255, 220, 180, 255]));
        }
    }
    let glow_comp = TokenComposition {
        overlay_width: 64,
        overlay_height: 64,
        portrait_transform: LayerTransform::default(),
        portrait_effects: PortraitEffects {
            glow_level: 1.0,
            ..PortraitEffects::default()
        },
        auto_crop_export: false,
        ..TokenComposition::default()
    };
    let glowed = compose_token(&glow_comp, None, None, Some(&center_dot), (64, 64));
    assert_eq!(glowed.get_pixel(0, 0)[3], 0, "transparent corner must stay transparent under glow");

    // 4. FoundryDynamicRing preset matches its PNG subtitle
    let mut fcomp = TokenComposition::default();
    let mut fsave = SaveOptions::default();
    let mut grid_px = 140u32;
    VttExportPreset::FoundryDynamicRing.apply_to(&mut fcomp, &mut fsave, &mut grid_px);
    assert_eq!(fsave.token_format, OutputImageFormat::Png);

    // 5. Batch export preserves PortraitMasks (erase_mask makes erased corners transparent)
    let tmp_dir = std::env::temp_dir().join("tokentool_rs_p1_batch_masks");
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let mut em = GrayImage::from_pixel(64, 64, Luma([255]));
    for y in 20..44 {
        for x in 20..44 {
            em.put_pixel(x, y, Luma([0]));
        }
    }
    let item = BatchInputItem {
        name: "masked_hero".into(),
        portrait: RgbaImage::from_pixel(64, 64, Rgba([80, 160, 240, 255])),
        transform: LayerTransform::default(),
        masks: Some(PortraitMasks {
            erase_mask: Some(em),
            popout_mask: None,
        }),
    };
    let bcomp = TokenComposition {
        overlay_width: 64,
        overlay_height: 64,
        auto_crop_export: false,
        ..TokenComposition::default()
    };
    let written = run_batch_export(
        &[item],
        &bcomp,
        None,
        None,
        OutputImageFormat::Png,
        &BatchOutputTarget::Directory(tmp_dir.clone()),
    )
    .expect("batch export with masks");
    assert_eq!(written, 1);
    let rendered = open_rgba_image(&tmp_dir.join("masked_hero.png")).expect("read batch output");
    assert_eq!(rendered.get_pixel(2, 2)[3], 0, "batch export must apply erase_mask");
    assert_eq!(rendered.get_pixel(32, 32)[3], 255, "batch export must preserve non-erased subject");
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_phase6_security_webp_naming_dedup_bg_and_compositor() {
    use std::io::Write;

    // 1. Malicious .ttproj (path traversal entry + corrupt manifest / images) must be rejected safely
    {
        let mut cur = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut cur);
            let opts = zip::write::SimpleFileOptions::default();
            z.start_file("../evil.txt", opts).unwrap();
            z.write_all(b"pwn").unwrap();
            z.start_file("manifest.toml", opts).unwrap();
            z.write_all(b"version = 1\nnot valid toml === [" ).unwrap();
            z.finish().unwrap();
        }
        assert!(decode_project_bytes(cur.get_ref()).is_err());

        // Valid manifest but mismatched/corrupt portrait.png
        let mut cur2 = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut cur2);
            let opts = zip::write::SimpleFileOptions::default();
            z.start_file("../escape.png", opts).unwrap();
            z.write_all(b"x").unwrap();
            z.start_file("manifest.toml", opts).unwrap();
            let man = toml::to_string(&ProjectManifest {
                version: 1,
                token_name: "evil".into(),
                portrait_display_name: "evil".into(),
                grid_base_px: 100,
                composition: TokenComposition::default(),
                overlay_name: None,
            })
            .unwrap();
            z.write_all(man.as_bytes()).unwrap();
            z.start_file("portrait.png", opts).unwrap();
            z.write_all(b"corrupt-png-bytes").unwrap();
            z.finish().unwrap();
        }
        assert!(decode_project_bytes(cur2.get_ref()).is_err());
    }

    // 2. PSD fallback rejection: invalid bytes or PNG disguised as .psd must fail
    {
        assert!(load_overlay_from_bytes("bad", "psd", b"not a psd").is_err());
        let png_img = RgbaImage::from_pixel(16, 16, Rgba([200, 100, 50, 255]));
        let mut png_bytes = Vec::new();
        png_img
            .write_to(&mut std::io::Cursor::new(&mut png_bytes), image::ImageFormat::Png)
            .unwrap();
        assert!(
            load_overlay_from_bytes("disguised", "psd", &png_bytes).is_err(),
            "PNG bytes labeled .psd must be rejected, not silently decoded as raster"
        );
    }

    // 3. zenwebp lossy (q75) < lossless (q100) with transparent alpha preserved
    {
        let mut grad = RgbaImage::from_pixel(128, 128, Rgba([0, 0, 0, 0]));
        let mut rng: u32 = 0x1234_5678;
        for y in 16..112u32 {
            for x in 16..112u32 {
                rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                let n1 = ((rng >> 24) as i32 - 128) / 8;
                let n2 = (((rng >> 16) & 0xFF) as i32 - 128) / 8;
                let r = ((x as i32 * 2) + (y as i32 / 2) + n1).clamp(0, 255) as u8;
                let g = ((y as i32 * 2) + (x as i32 / 3) + n2).clamp(0, 255) as u8;
                let b = (180 - (x as i32 + y as i32) / 2 + n1).clamp(0, 255) as u8;
                grad.put_pixel(x, y, Rgba([r, g, b, 255]));
            }
        }
        let lossy =
            encode_image_bytes_with_quality(&grad, OutputImageFormat::Webp, 75).expect("lossy webp");
        let lossless = encode_image_bytes_with_quality(&grad, OutputImageFormat::Webp, 100)
            .expect("lossless webp");
        assert!(
            lossy.len() < lossless.len(),
            "lossy ({}) should be smaller than lossless ({})",
            lossy.len(),
            lossless.len()
        );
        let dec_l = image::load_from_memory(&lossy).expect("decode lossy webp").to_rgba8();
        let dec_ll = image::load_from_memory(&lossless).expect("decode lossless webp").to_rgba8();
        assert_eq!(dec_l.get_pixel(0, 0)[3], 0, "lossy corner alpha must stay 0");
        assert_eq!(dec_l.get_pixel(64, 64)[3], 255, "lossy center alpha must stay 255");
        assert_eq!(dec_ll.get_pixel(0, 0)[3], 0, "lossless corner alpha must stay 0");
        assert_eq!(dec_ll.get_pixel(64, 64)[3], 255, "lossless center alpha must stay 255");

        let frames = vec![(grad.clone(), 80), (grad, 80)];
        let anim_lossy = encode_animated_webp_with_quality(&frames, 75).expect("anim lossy");
        let anim_ll = encode_animated_webp_with_quality(&frames, 100).expect("anim lossless");
        assert!(
            anim_lossy.len() < anim_ll.len(),
            "animated lossy ({}) should be smaller than lossless ({})",
            anim_lossy.len(),
            anim_ll.len()
        );
    }

    // 4. naming.rs hardening: query/fragment, BiDi override, reserved names, 8-digit cap
    {
        assert_eq!(
            search_url("https://example.com/art/Knight_Hero.webp?token=abc#top"),
            "Knight_Hero"
        );
        let bidi = clean_file_name("hero\u{202E}gnp.txt");
        assert!(!bidi.contains('\u{202E}'));
        let ctrl = clean_file_name("gob\x00lin\x1f!");
        assert!(!ctrl.chars().any(|c| c.is_control()));
        let con = clean_file_name("CON");
        assert_ne!(con.to_ascii_uppercase(), "CON");
        let nul = clean_file_name("NUL.png");
        assert!(!nul.to_ascii_uppercase().starts_with("NUL."));
        let (stemmed, next_suf) = format_numbered_stem("Orc", "123456789012345");
        assert!(stemmed.len() <= "Orc_".len() + 8, "stem too long: {stemmed}");
        assert!(next_suf.len() <= 8, "suffix must be capped at 8 digits: {next_suf}");
    }

    // 5. Case-insensitive batch dedup (dir & zip)
    {
        let tmp_dir = std::env::temp_dir().join("tokentool_rs_case_dedup");
        let _ = std::fs::remove_dir_all(&tmp_dir);
        let items: Vec<BatchInputItem> = ["Hero", "hero", "HERO"]
            .iter()
            .map(|n| BatchInputItem {
                name: (*n).to_string(),
                portrait: RgbaImage::from_pixel(24, 24, Rgba([100, 120, 200, 255])),
                transform: LayerTransform::default(),
                masks: None,
            })
            .collect();
        let comp = TokenComposition {
            overlay_width: 32,
            overlay_height: 32,
            ..TokenComposition::default()
        };
        let out_dir = tmp_dir.join("out");
        let n = run_batch_export(
            &items,
            &comp,
            None,
            None,
            OutputImageFormat::Png,
            &BatchOutputTarget::Directory(out_dir.clone()),
        )
        .expect("case-insensitive dir batch");
        assert_eq!(n, 3);
        let count = std::fs::read_dir(&out_dir).unwrap().filter_map(Result::ok).count();
        assert_eq!(count, 3, "must produce 3 distinct files on case-insensitive FS");

        let zip_path = tmp_dir.join("out.zip");
        let nz = run_batch_export(
            &items,
            &comp,
            None,
            None,
            OutputImageFormat::Png,
            &BatchOutputTarget::ZipArchive(zip_path.clone()),
        )
        .expect("case-insensitive zip batch");
        assert_eq!(nz, 3);
        let z = zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap();
        assert_eq!(z.len(), 3);
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    // 6. bg_remove: 4-corner distinct gradient, alpha-aware Magic Wand, NaN/Inf safety
    {
        let mut img = RgbaImage::new(64, 64);
        for y in 0..64u32 {
            for x in 0..64u32 {
                let dx = x as i32 - 32;
                let dy = y as i32 - 32;
                if dx * dx + dy * dy <= 10 * 10 {
                    img.put_pixel(x, y, Rgba([255, 255, 0, 255]));
                } else if y < 32 && x < 32 {
                    img.put_pixel(x, y, Rgba([20, 40, 220, 255]));
                } else if y < 32 && x >= 32 {
                    img.put_pixel(x, y, Rgba([220, 40, 20, 255]));
                } else if y >= 32 && x < 32 {
                    img.put_pixel(x, y, Rgba([20, 200, 40, 255]));
                } else {
                    img.put_pixel(x, y, Rgba([200, 20, 200, 255]));
                }
            }
        }
        let em = auto_corner_remove_bg(&img, 12.0, f32::NAN);
        assert_eq!(em.get_pixel(2, 2)[0], 255);
        assert_eq!(em.get_pixel(61, 2)[0], 255);
        assert_eq!(em.get_pixel(2, 61)[0], 255);
        assert_eq!(em.get_pixel(61, 61)[0], 255);
        assert_eq!(em.get_pixel(32, 32)[0], 0);

        // Alpha-aware magic wand distinguishes transparent vs opaque identical RGB
        let mut alpha_img = RgbaImage::from_pixel(32, 32, Rgba([100, 100, 100, 255]));
        for y in 0..32 {
            for x in 0..16 {
                alpha_img.put_pixel(x, y, Rgba([100, 100, 100, 0]));
            }
        }
        let mut wm = GrayImage::from_pixel(32, 32, Luma([0]));
        magic_wand_mask_ex(&alpha_img, &mut wm, 4, 16, 10.0, true, true, f32::INFINITY, false, None);
        assert_eq!(wm.get_pixel(4, 16)[0], 255, "transparent seed region selected");
        assert_eq!(wm.get_pixel(24, 16)[0], 0, "opaque same-RGB region must NOT be selected");

        paint_mask_stroke_shaped(
            &mut wm,
            (f32::NAN, 10.0),
            (20.0, f32::INFINITY),
            f32::NAN,
            0.5,
            255,
            BrushShape::Diamond,
        );
    }

    // 7. compositor: center_popout_in_grid symmetric ring centering & non-square Foundry linear popout
    {
        let mut ov_spec = ProceduralFrameSpec::preset_gold_bevel();
        ov_spec.size = 64;
        let ov = generate_procedural_overlay(&ov_spec);
        let port = RgbaImage::from_pixel(64, 80, Rgba([40, 160, 220, 255]));
        let mut masks = PortraitMasks::default();
        let pm = masks.ensure_popout_mask(64, 80);
        // Only pop out the very top edge
        fill_mask_polygon(pm, &[(20.0, 0.0), (44.0, 0.0), (44.0, 16.0), (20.0, 16.0)], 255);

        let comp = TokenComposition {
            overlay_width: 64,
            overlay_height: 64,
            portrait_transform: LayerTransform {
                translate_y: -16.0,
                ..LayerTransform::default()
            },
            center_popout_in_grid: true,
            auto_crop_export: true,
            ..TokenComposition::default()
        };
        let centered = compose_token_for_export_with_masks(
            &comp,
            Some(&ov),
            None,
            Some(&port),
            Some(&masks),
            (64, 64),
        );
        assert!(centered.height() > 64, "centered pop-out must expand canvas symmetrically");
        assert_eq!(
            centered.get_pixel(centered.width() / 2, centered.height() - 1)[3],
            0,
            "symmetric padding should leave transparent headroom/margin on opposite side"
        );

        // Non-square Foundry dynamic ring with explicit half-alpha popout mask
        let ns_comp = TokenComposition {
            overlay_width: 96,
            overlay_height: 64,
            portrait_transform: LayerTransform::default(),
            ..TokenComposition::default()
        };
        let mut f_masks = PortraitMasks::default();
        let fpm = f_masks.ensure_popout_mask(64, 80);
        fpm.fill(128);
        let foundry =
            compose_foundry_dynamic_subject(&ns_comp, &port, Some(&f_masks), 128, 0.80);
        assert_eq!(foundry.dimensions(), (128, 128));
        // Must not panic and center should stay visible
        assert!(foundry.get_pixel(64, 64)[3] > 0);

        // Rotated/flipped portrait upper-cutout detection in Foundry Dynamic Ring:
        // Portrait has opaque top half & transparent bottom half, flipped vertically (`flip_y = true`)
        // so the transparent cutout is now on TOP of the Foundry ring!
        let mut half_cut = RgbaImage::from_pixel(64, 64, Rgba([0, 0, 0, 0]));
        for y in 0..32 {
            for x in 0..64 {
                half_cut.put_pixel(x, y, Rgba([220, 60, 60, 255]));
            }
        }
        for y in 32..60 {
            for x in 16..48 {
                half_cut.put_pixel(x, y, Rgba([220, 60, 60, 255]));
            }
        }
        let flip_comp = TokenComposition {
            overlay_width: 64,
            overlay_height: 64,
            portrait_transform: LayerTransform {
                flip_y: true,
                translate_y: -14.0,
                ..LayerTransform::default()
            },
            ..TokenComposition::default()
        };
        let flipped_foundry =
            compose_foundry_dynamic_subject(&flip_comp, &half_cut, None, 128, 0.72);
        // Because flip_y moved the transparent cutout half to the top, upper pop-out headroom
        // above the ring (around y=10) must be preserved rather than clipped to the ring!
        assert!(
            flipped_foundry.get_pixel(64, 12)[3] > 180,
            "flip_y transparent upper cutout must allow Foundry upper arch pop-out"
        );
    }
}

#[test]
fn test_animated_token_webm_vp8_alpha_and_apng_roundtrip() {
    use std::io::Cursor;
    use tokentool_core::{
        encode_animated_apng, encode_animated_token_bytes_with_quality, encode_animated_webm,
        encode_animated_webm_with_quality, generate_procedural_overlay, render_animation_frames,
        AnimatedOutputFormat, ProceduralFrameSpec, TokenAnimationEffect, TokenAnimationSpec,
        TokenComposition,
    };

    // Minimal EBML reader helpers to verify real WebM v4 structure byte-by-byte
    fn read_vint_id(buf: &[u8], pos: &mut usize) -> u32 {
        let first = buf[*pos];
        let len = first.leading_zeros() as usize + 1;
        let mut id = 0u32;
        for i in 0..len {
            id = (id << 8) | buf[*pos + i] as u32;
        }
        *pos += len;
        id
    }
    fn read_vint_size(buf: &[u8], pos: &mut usize) -> usize {
        let first = buf[*pos];
        let len = first.leading_zeros() as usize + 1;
        let mask = (1u8 << (8 - len)) - 1;
        let mut val = (first & mask) as usize;
        for i in 1..len {
            val = (val << 8) | buf[*pos + i] as usize;
        }
        *pos += len;
        val
    }
    fn read_uint(slice: &[u8]) -> u64 {
        slice.iter().fold(0u64, |acc, &b| (acc << 8) | b as u64)
    }
    fn wrap_vp8_as_webp(vp8: &[u8]) -> Vec<u8> {
        let pad = vp8.len() & 1;
        let riff_size = (4 + 8 + vp8.len() + pad) as u32;
        let mut out = Vec::with_capacity(8 + riff_size as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&riff_size.to_le_bytes());
        out.extend_from_slice(b"WEBP");
        out.extend_from_slice(b"VP8 ");
        out.extend_from_slice(&(vp8.len() as u32).to_le_bytes());
        out.extend_from_slice(vp8);
        if pad == 1 {
            out.push(0);
        }
        out
    }

    let mut ov_spec = ProceduralFrameSpec::preset_gold_bevel();
    ov_spec.size = 64;
    let ov = generate_procedural_overlay(&ov_spec);
    let portrait = RgbaImage::from_pixel(64, 64, Rgba([65, 110, 185, 255]));
    let comp = TokenComposition {
        overlay_width: 64,
        overlay_height: 64,
        portrait_transform: tokentool_core::LayerTransform::default(),
        ..TokenComposition::default()
    };
    let anim_spec = TokenAnimationSpec {
        effect: TokenAnimationEffect::SpinOverlay,
        frame_count: 6,
        fps: 15,
        ..TokenAnimationSpec::default()
    };
    let frames = render_animation_frames(&comp, Some(&ov), None, Some(&portrait), None, &anim_spec);
    assert_eq!(frames.len(), 6);
    assert_eq!(frames[0].0.get_pixel(0, 0)[3], 0, "outer corner must be transparent");
    assert_eq!(frames[0].0.get_pixel(32, 32)[3], 255, "center must be opaque");

    // 1. WebM (VP8 + Alpha) full EBML + VP8 bitstream round-trip
    let webm_bytes = encode_animated_webm(&frames).expect("encode animated webm");
    assert_eq!(&webm_bytes[..4], &[0x1A, 0x45, 0xDF, 0xA3], "EBML signature");

    let mut pos = 0usize;
    let mut doc_type = String::new();
    let mut codec_id = String::new();
    let mut alpha_mode = 0u64;
    let mut max_block_add_id = 0u64;
    let mut pixel_w = 0u64;
    let mut pixel_h = 0u64;
    let mut block_groups = Vec::<(Vec<u8>, Vec<u8>, u64)>::new();

    while pos < webm_bytes.len() {
        let id = read_vint_id(&webm_bytes, &mut pos);
        let sz = read_vint_size(&webm_bytes, &mut pos);
        let body = &webm_bytes[pos..pos + sz];
        pos += sz;
        match id {
            0x1A45DFA3 => {
                let mut p = 0;
                while p < body.len() {
                    let cid = read_vint_id(body, &mut p);
                    let csz = read_vint_size(body, &mut p);
                    let cbody = &body[p..p + csz];
                    p += csz;
                    if cid == 0x4282 {
                        doc_type = String::from_utf8_lossy(cbody).into_owned();
                    }
                }
            }
            0x18538067 => {
                let mut p = 0;
                while p < body.len() {
                    let cid = read_vint_id(body, &mut p);
                    let csz = read_vint_size(body, &mut p);
                    let cbody = &body[p..p + csz];
                    p += csz;
                    if cid == 0x1654AE6B {
                        // Tracks -> TrackEntry
                        let mut tp = 0;
                        while tp < cbody.len() {
                            let tid = read_vint_id(cbody, &mut tp);
                            let tsz = read_vint_size(cbody, &mut tp);
                            let tbody = &cbody[tp..tp + tsz];
                            tp += tsz;
                            if tid == 0xAE {
                                let mut ep = 0;
                                while ep < tbody.len() {
                                    let eid = read_vint_id(tbody, &mut ep);
                                    let esz = read_vint_size(tbody, &mut ep);
                                    let ebody = &tbody[ep..ep + esz];
                                    ep += esz;
                                    match eid {
                                        0x86 => codec_id = String::from_utf8_lossy(ebody).into_owned(),
                                        0x55EE => max_block_add_id = read_uint(ebody),
                                        0xE0 => {
                                            let mut vp = 0;
                                            while vp < ebody.len() {
                                                let vid = read_vint_id(ebody, &mut vp);
                                                let vsz = read_vint_size(ebody, &mut vp);
                                                let vbody = &ebody[vp..vp + vsz];
                                                vp += vsz;
                                                match vid {
                                                    0xB0 => pixel_w = read_uint(vbody),
                                                    0xBA => pixel_h = read_uint(vbody),
                                                    0x53C0 => alpha_mode = read_uint(vbody),
                                                    _ => {}
                                                }
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                    } else if cid == 0x1F43B675 {
                        // Cluster -> BlockGroup
                        let mut cp = 0;
                        while cp < cbody.len() {
                            let blkid = read_vint_id(cbody, &mut cp);
                            let blksz = read_vint_size(cbody, &mut cp);
                            let blkbody = &cbody[cp..cp + blksz];
                            cp += blksz;
                            if blkid == 0xA0 {
                                let mut gp = 0;
                                let mut color_vp8 = Vec::new();
                                let mut alpha_vp8 = Vec::new();
                                let mut dur = 0u64;
                                while gp < blkbody.len() {
                                    let gid = read_vint_id(blkbody, &mut gp);
                                    let gsz = read_vint_size(blkbody, &mut gp);
                                    let gbody = &blkbody[gp..gp + gsz];
                                    gp += gsz;
                                    match gid {
                                        0xA1 => {
                                            assert_eq!(gbody[0], 0x81, "Block track number must be 1");
                                            color_vp8 = gbody[4..].to_vec();
                                        }
                                        0x9B => dur = read_uint(gbody),
                                        0x75A1 => {
                                            let mut ap = 0;
                                            while ap < gbody.len() {
                                                let aid = read_vint_id(gbody, &mut ap);
                                                let asz = read_vint_size(gbody, &mut ap);
                                                let abody = &gbody[ap..ap + asz];
                                                ap += asz;
                                                if aid == 0xA6 {
                                                    let mut mp = 0;
                                                    let mut add_id = 0u64;
                                                    while mp < abody.len() {
                                                        let mid = read_vint_id(abody, &mut mp);
                                                        let msz = read_vint_size(abody, &mut mp);
                                                        let mbody = &abody[mp..mp + msz];
                                                        mp += msz;
                                                        match mid {
                                                            0xEE => add_id = read_uint(mbody),
                                                            0xA5 => alpha_vp8 = mbody.to_vec(),
                                                            _ => {}
                                                        }
                                                    }
                                                    assert_eq!(add_id, 1, "BlockAddID must be 1 for alpha");
                                                }
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                                block_groups.push((color_vp8, alpha_vp8, dur));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    assert_eq!(doc_type, "webm");
    assert_eq!(codec_id, "V_VP8");
    assert_eq!(pixel_w, 64);
    assert_eq!(pixel_h, 64);
    assert_eq!(alpha_mode, 1, "Transparent WebM must declare AlphaMode=1");
    assert_eq!(max_block_add_id, 1, "Transparent WebM must declare MaxBlockAdditionID=1");
    assert_eq!(block_groups.len(), 6, "WebM must contain 6 BlockGroup frames");

    // Decode both VP8 color and VP8 alpha bitstreams of every frame via image_webp
    for (idx, (color_vp8, alpha_vp8, dur)) in block_groups.iter().enumerate() {
        assert_eq!(*dur, 66, "frame {idx} duration should match 15fps delay");

        let color_webp = wrap_vp8_as_webp(color_vp8);
        let mut cdec = image_webp::WebPDecoder::new(Cursor::new(&color_webp))
            .expect("VP8 color bitstream must decode cleanly");
        assert_eq!(cdec.dimensions(), (64, 64));
        let mut cbuf = vec![0u8; cdec.output_buffer_size().unwrap()];
        cdec.read_image(&mut cbuf).expect("read color VP8 pixels");

        let alpha_webp = wrap_vp8_as_webp(alpha_vp8);
        let mut adec = image_webp::WebPDecoder::new(Cursor::new(&alpha_webp))
            .expect("VP8 alpha bitstream must decode cleanly");
        assert_eq!(adec.dimensions(), (64, 64));
        let mut abuf = vec![0u8; adec.output_buffer_size().unwrap()];
        adec.read_image(&mut abuf).expect("read alpha VP8 pixels");
        let bpp = if adec.has_alpha() { 4 } else { 3 };
        let corner_alpha = abuf[0];
        let center_alpha = abuf[(32 * 64 + 32) * bpp];
        assert!(
            corner_alpha <= 16,
            "WebM frame {idx} outer corner alpha must be transparent (~0), got {corner_alpha}"
        );
        assert!(
            center_alpha >= 235,
            "WebM frame {idx} center alpha must be opaque (~255), got {center_alpha}"
        );
    }

    // Quality knob check: lower quality produces smaller WebM
    let webm_q50 = encode_animated_webm_with_quality(&frames, 50).expect("webm q50");
    let webm_q95 = encode_animated_webm_with_quality(&frames, 95).expect("webm q95");
    assert!(
        webm_q50.len() < webm_q95.len(),
        "WebM q50 ({}B) should be smaller than q95 ({}B)",
        webm_q50.len(),
        webm_q95.len()
    );

    // 2. APNG lossless RGBA round-trip
    let apng_bytes = encode_animated_apng(&frames).expect("encode apng");
    assert!(apng_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    let decoder = png::Decoder::new(Cursor::new(&apng_bytes));
    let mut reader = decoder.read_info().expect("read apng header");
    let actl = reader
        .info()
        .animation_control()
        .expect("APNG must contain acTL chunk");
    assert_eq!(actl.num_frames, 6);
    assert_eq!(actl.num_plays, 0, "APNG must loop forever");
    let mut fbuf = vec![0u8; reader.output_buffer_size().unwrap()];
    for (idx, (orig_img, orig_delay)) in frames.iter().enumerate() {
        let fctl = reader
            .info()
            .frame_control()
            .expect("APNG frame must have fcTL");
        assert_eq!(fctl.delay_num, (*orig_delay).max(16) as u16);
        assert_eq!(fctl.delay_den, 1000);
        let out_info = reader.next_frame(&mut fbuf).expect("decode apng frame");
        assert_eq!((out_info.width, out_info.height), (64, 64));
        assert_eq!(
            &fbuf[..out_info.buffer_size()],
            orig_img.as_raw().as_slice(),
            "APNG frame {idx} must be pixel-exact lossless RGBA"
        );
    }

    // 3. Unified dispatcher handles every AnimatedOutputFormat variant
    for &fmt in AnimatedOutputFormat::ALL {
        let bytes = encode_animated_token_bytes_with_quality(&frames, fmt, 80)
            .expect("unified animated encode");
        assert!(bytes.len() > 100, "{fmt:?} should produce non-trivial output");
    }
}

#[test]
fn test_stacked_motion_vfx_presets_animated_overlay_and_sprite_sheet() {
    use tokentool_core::{
        decode_animated_image_frames, encode_animated_apng, encode_animated_webm_with_quality,
        encode_animated_webp, generate_procedural_overlay, overlays_from_animated_frames,
        render_animated_sources_with_progress, render_animation_frames, slice_sprite_sheet,
        LayerTransform, ProceduralFrameSpec, TokenAnimationPreset, TokenAnimationSpec,
        TokenComposition, TokenMotionEffect, TokenVfxEffect,
    };

    let mut ov_spec = ProceduralFrameSpec::preset_gold_bevel();
    ov_spec.size = 64;
    let ov = generate_procedural_overlay(&ov_spec);
    let portrait = RgbaImage::from_pixel(64, 64, Rgba([75, 115, 190, 255]));
    let comp = TokenComposition {
        overlay_width: 64,
        overlay_height: 64,
        portrait_transform: LayerTransform::default(),
        ..TokenComposition::default()
    };

    // 1. Every curated 1-click RPG preset renders cleanly & encodes to WebM (VP8 + Alpha)
    for &preset in TokenAnimationPreset::ALL {
        let mut spec = TokenAnimationSpec {
            frame_count: 6,
            fps: 12,
            ..TokenAnimationSpec::default()
        };
        spec.apply_preset(preset);
        assert_eq!(spec.matching_preset(), Some(preset));
        let frames = render_animation_frames(&comp, Some(&ov), None, Some(&portrait), None, &spec);
        assert_eq!(frames.len(), 6);
        assert_eq!(frames[0].0.dimensions(), (64, 64));
        assert_ne!(
            frames[0].0.as_raw(),
            frames[1].0.as_raw(),
            "preset {preset:?} must produce animated frames"
        );
        let webm = encode_animated_webm_with_quality(&frames, 75).expect("preset webm");
        assert!(webm.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]));
    }

    // 2. Explicit custom Motion + VFX stacking (MirrorImage + ShockwaveRing)
    let mut custom = TokenAnimationSpec {
        frame_count: 4,
        fps: 12,
        ..TokenAnimationSpec::default()
    };
    custom.set_layers(TokenMotionEffect::MirrorImage, TokenVfxEffect::ShockwaveRing);
    assert_eq!(custom.resolved_motion(), TokenMotionEffect::MirrorImage);
    assert_eq!(custom.resolved_vfx(), TokenVfxEffect::ShockwaveRing);
    let custom_frames =
        render_animation_frames(&comp, Some(&ov), None, Some(&portrait), None, &custom);
    assert_eq!(custom_frames.len(), 4);
    assert_ne!(custom_frames[0].0.as_raw(), custom_frames[1].0.as_raw());

    // 3. Animated Overlay (WebP & APNG decoded -> overlays_from_animated_frames -> composed over static portrait)
    let mut ring_frames = Vec::new();
    for i in 0..4u32 {
        let mut ring = RgbaImage::from_pixel(64, 64, Rgba([0, 0, 0, 0]));
        let c = (180 + i * 18) as u8;
        for y in 0..64u32 {
            for x in 0..64u32 {
                let d = ((x as f32 - 32.0).powi(2) + (y as f32 - 32.0).powi(2)).sqrt();
                if (22.0..=28.0).contains(&d) {
                    ring.put_pixel(x, y, Rgba([c, 90, 255 - i as u8 * 40, 255]));
                }
            }
        }
        ring_frames.push((ring, 70u32));
    }
    let webp_border = encode_animated_webp(&ring_frames).expect("encode webp border");
    let dec_webp_border = decode_animated_image_frames(&webp_border).expect("decode webp border");
    assert_eq!(dec_webp_border.len(), 4);
    let anim_ovs = overlays_from_animated_frames(&dec_webp_border, "NeonRing");
    let composed_ov = render_animated_sources_with_progress(
        &comp,
        None,
        Some(&anim_ovs),
        None,
        Some(&portrait),
        None,
        None,
        &custom,
        true, // layer procedural VFX on top of animated overlay
        None,
        |_, _| {},
    )
    .expect("compose animated overlay + vfx");
    assert_eq!(composed_ov.len(), 4);
    assert_eq!(composed_ov[0].0.dimensions(), (64, 64));

    // 4. Sprite Sheet -> APNG -> decode_animated_image_frames -> Animated Portrait + Static Overlay -> WebM
    let mut sheet = RgbaImage::new(128, 64); // 2x1 cells of 64x64
    for y in 0..64 {
        for x in 0..64 {
            sheet.put_pixel(x, y, Rgba([220, 60, 60, 255]));
            sheet.put_pixel(x + 64, y, Rgba([60, 220, 60, 255]));
        }
    }
    let sliced = slice_sprite_sheet(&sheet, 2, 1, None, 10).expect("slice sprite sheet");
    let apng_bytes = encode_animated_apng(&sliced).expect("encode apng from sheet");
    let dec_apng = decode_animated_image_frames(&apng_bytes).expect("decode apng");
    assert_eq!(dec_apng.len(), 2);
    let final_frames = render_animated_sources_with_progress(
        &comp,
        Some(&ov),
        None,
        None,
        None,
        Some(&dec_apng),
        None,
        &custom,
        false,
        None,
        |_, _| {},
    )
    .expect("compose animated portrait");
    assert_eq!(final_frames.len(), 2);
    // Center pixel should be reddish on frame 0 and greenish on frame 1
    assert!(final_frames[0].0.get_pixel(32, 32)[0] > 180);
    assert!(final_frames[1].0.get_pixel(32, 32)[1] > 180);
}

#[test]
fn test_variable_delay_apng_and_webm_semitransparent_alpha() {
    use tokentool_core::{
        decode_animated_image_frames, encode_animated_apng, encode_animated_webm_with_quality,
    };

    let make_frame = |r: u8, g: u8, b: u8, mid_a: u8| {
        let mut img = RgbaImage::from_pixel(32, 32, Rgba([0, 0, 0, 0]));
        for y in 4..28 {
            for x in 4..28 {
                let a = if (10..22).contains(&x) && (10..22).contains(&y) {
                    255
                } else {
                    mid_a
                };
                img.put_pixel(x, y, Rgba([r, g, b, a]));
            }
        }
        img
    };

    let frames = vec![
        (make_frame(220, 60, 40, 128), 35u32),
        (make_frame(60, 210, 90, 96), 110u32),
        (make_frame(50, 120, 230, 180), 220u32),
    ];

    // 1. Variable-delay APNG preserves exact per-frame delays & semi-transparent alpha pixels
    let apng = encode_animated_apng(&frames).expect("encode variable-delay apng");
    let dec = decode_animated_image_frames(&apng).expect("decode variable-delay apng");
    assert_eq!(dec.len(), 3);
    assert_eq!(dec[0].1, 35);
    assert_eq!(dec[1].1, 110);
    assert_eq!(dec[2].1, 220);
    assert_eq!(dec[0].0.get_pixel(6, 6)[3], 128);
    assert_eq!(dec[1].0.get_pixel(6, 6)[3], 96);
    assert_eq!(dec[2].0.get_pixel(6, 6)[3], 180);

    // 2. Variable-delay transparent WebM omits DefaultDuration and encodes exact BlockDuration per frame
    let webm = encode_animated_webm_with_quality(&frames, 85).expect("encode variable-delay webm");
    assert!(webm.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]));
    assert!(!webm.windows(3).any(|w| w == [0x23, 0xE3, 0x83]));
    assert!(webm.windows(3).any(|w| w == [0x9B, 0x81, 35]));
    assert!(webm.windows(3).any(|w| w == [0x9B, 0x81, 110]));
    assert!(webm.windows(3).any(|w| w == [0x9B, 0x81, 220]));
}
