use std::path::Path;
use tokentool_assets::{
    default_demo_overlay, default_demo_portrait, discover_installed_jimage, extract_jimage_entry,
    I18n,
};

#[test]
fn test_default_demo_assets_and_i18n() {
    let portrait = default_demo_portrait();
    assert!(portrait.width() >= 64 && portrait.height() >= 64);

    // Test procedural fallback overlay when directory has no overlays
    let fallback_overlay = default_demo_overlay(Path::new("__nonexistent_tokentool_dir__"));
    assert!(fallback_overlay.native_width >= 64 && fallback_overlay.native_height >= 64);
    assert_eq!(
        fallback_overlay.overlay_rgba.dimensions(),
        (fallback_overlay.native_width, fallback_overlay.native_height)
    );
    assert_eq!(
        fallback_overlay.mask_alpha.dimensions(),
        (fallback_overlay.native_width, fallback_overlay.native_height)
    );

    let i18n_en = I18n::new_english();
    assert_eq!(i18n_en.menu("menu.title.file"), "File");

    let jimage = discover_installed_jimage();
    let i18n_de = I18n::load_for_locale("de", jimage.as_deref());
    assert!(!i18n_de.menu("menu.title.file").is_empty());
}

#[test]
fn test_jimage_extraction_against_installed_tokentool() {
    let Some(modules) = discover_installed_jimage() else {
        eprintln!("Skipping JImage test: TokenTool runtime/lib/modules not found");
        return;
    };

    let props = extract_jimage_entry(
        &modules,
        "net/rptools/tokentool/i18n/TokenTool.properties",
    )
    .expect("read JImage")
    .expect("TokenTool.properties must exist in JImage");
    let props_str = String::from_utf8_lossy(&props);
    assert!(
        props_str.contains("menu.title.file"),
        "Unexpected TokenTool.properties contents"
    );

    let gear = extract_jimage_entry(
        &modules,
        "net/rptools/tokentool/overlays/v2/Round/Gears/Gear, Chrome.psd",
    )
    .expect("read JImage")
    .expect("Gear, Chrome.psd must exist in JImage");
    assert_eq!(
        &gear[0..4],
        b"8BPS",
        "Gear, Chrome.psd must have 8BPS PSD header"
    );
}
