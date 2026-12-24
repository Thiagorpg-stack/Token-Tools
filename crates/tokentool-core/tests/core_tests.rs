use image::{GrayImage, Luma, Rgba, RgbaImage};
use std::path::Path;
use tokentool_core::compositor::compose_token_for_export;
use tokentool_core::naming::build_output_path;
use tokentool_core::*;
use walkdir::WalkDir;

#[test]
fn test_all_shipped_overlays_decode_cleanly() {
    let user_overlays = default_app_home().join("overlays");
    if !user_overlays.is_dir() {
        eprintln!("Skipping shipped overlay sweep: {:?} not present", user_overlays);
        return;
    }

    let mut psd_count = 0usize;
    let mut raster_count = 0usize;

    for entry in WalkDir::new(&user_overlays).into_iter().filter_map(Result::ok) {
        let p = entry.path();
        if !p.is_file() || !is_supported_overlay_path(p) {
            continue;
        }
        let ov = load_overlay(p)
            .unwrap_or_else(|e| panic!("Failed to load shipped overlay {:?}: {e}", p));
        assert!(ov.native_width > 0 && ov.native_height > 0);
        assert_eq!(ov.overlay_rgba.dimensions(), (ov.native_width, ov.native_height));
        assert_eq!(ov.mask_alpha.dimensions(), (ov.native_width, ov.native_height));
        match ov.source_format {
            OverlaySourceFormat::Psd => psd_count += 1,
            OverlaySourceFormat::Raster => raster_count += 1,
        }
    }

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
            if x >= 24 && x < 40 && y >= 24 && y < 40 {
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
    let mut comp = TokenComposition::default();
    comp.overlay_width = 64;
    comp.overlay_height = 64;
    comp.portrait_transform = LayerTransform::default();
    comp.overlay_use_as_base = false;
    comp.clip_portrait = true;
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
