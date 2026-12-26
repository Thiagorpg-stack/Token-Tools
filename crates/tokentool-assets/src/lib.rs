pub mod defaults;
pub mod i18n;
pub mod jimage;

pub use defaults::{
    builtin_overlay_pack_specs, default_demo_overlay, default_demo_portrait,
    discover_installed_jimage, restore_default_overlays, seed_builtin_overlay_packs,
    web_starter_overlay_hd, web_starter_overlays,
};
pub use i18n::I18n;
pub use jimage::{extract_jimage_entry, extract_overlays_from_jimage};

#[cfg(test)]
mod web_starter_tests {
    use super::*;

    #[test]
    fn web_starter_overlays_contains_starter_and_extra_packs() {
        let frames = web_starter_overlays();
        assert_eq!(frames.len(), 24);
        for (cat, name, ov) in frames {
            assert!(!cat.is_empty());
            assert!(!name.is_empty());
            assert_eq!(ov.native_width, 256);
            assert_eq!(ov.native_height, 256);
            assert_eq!(ov.mask_alpha.dimensions(), (256, 256));
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn seed_builtin_overlay_packs_works_offline_on_clean_dir() {
        let tmp = std::env::temp_dir().join("tokentool_rs_clean_seed_test");
        let _ = std::fs::remove_dir_all(&tmp);
        let count = seed_builtin_overlay_packs(&tmp).expect("seed built-in packs");
        assert_eq!(count, 24);
        let gold = tmp.join("Round").join("Gold_Bevel_Ring.psd");
        assert!(gold.is_file());
        let loaded = tokentool_core::load_overlay(&gold).expect("reload seeded psd");
        assert_eq!((loaded.native_width, loaded.native_height), (512, 512));
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
