pub mod ai_bg;
pub mod anim_decode;
pub mod anim_fx;
pub mod animate;
pub mod auto_frame;
pub mod badge;
pub mod batch;
pub mod bg_remove;
pub mod compositor;
pub mod encode;
pub mod frame_studio;
pub mod model;
pub mod naming;
pub mod overlay;
pub mod project;
pub mod storage;
pub mod webm;

pub use ai_bg::{
    detect_ai_bg_status, postprocess_neural_mask, postprocess_neural_mask_with_options,
    refine_cutout_with_hints, smart_ai_remove_bg, smart_ai_remove_bg_with_options,
    smart_foreground_cutout, AiBgBackendStatus, DEFAULT_ONNX_MODEL_FILENAME,
    DEFAULT_ONNX_MODEL_SHA256, DEFAULT_ONNX_MODEL_URL, MAX_ONNX_MODEL_BYTES,
    MAX_RMBG14_MODEL_BYTES, RMBG14_ONNX_MODEL_FILENAME, RMBG14_ONNX_MODEL_SHA256,
    RMBG14_ONNX_MODEL_URL,
};
pub use anim_decode::{
    decode_animated_image_frames, decode_apng_frames, decode_webp_frames,
    overlays_from_animated_frames, slice_sprite_sheet, MAX_ANIM_MEDIA_FILE_BYTES,
};
pub use animate::{
    anim_out_size, composite_animated_portrait_frames,
    composite_animated_portrait_frames_with_effect, decode_gif_frames, encode_animated_apng,
    encode_animated_gif, encode_animated_token_bytes, encode_animated_token_bytes_with_quality,
    encode_animated_webp, encode_animated_webp_with_quality,
    render_animated_sources_with_progress, render_animation_frame, render_animation_frames,
    render_animation_frames_with_progress, write_animated_token_file,
    write_animated_token_file_with_quality, AnimatedOutputFormat, TokenAnimationEffect,
    TokenAnimationPreset, TokenAnimationSpec, TokenMotionEffect, TokenVfxEffect,
    ELEMENTAL_FX_SWATCHES,
};
pub use webm::{
    encode_animated_webm, encode_animated_webm_with_quality, encode_webm_frame, mux_webm_frames,
    prepare_webm_encoder_config, EncodedWebmFrame, WebmEncoderConfig, MAX_WEBM_DIM,
};
pub use auto_frame::{smart_auto_frame, SmartFrameFocus, SmartFrameResult};
pub use badge::{draw_token_badge, register_badge_fallback_fonts};
pub use batch::{
    export_swarm_variants, export_swarm_zip_bytes, run_batch_export,
    run_batch_export_with_options, run_batch_export_zip_bytes, BatchInputItem, BatchOutputTarget,
};
pub use bg_remove::{
    apply_erase_mask, auto_corner_remove_bg, auto_corner_remove_bg_ex, compute_auto_popout_mask,
    compute_auto_popout_mask_with_region, fill_mask_polygon, fill_mask_polygon_feathered,
    magic_wand_mask, magic_wand_mask_ex, paint_mask_stroke, paint_mask_stroke_shaped, BrushShape,
    PopOutRegion,
};
pub use compositor::{
    apply_overlay_tint, auto_crop, canvas_offset_to_portrait_pixel, center_on_canvas,
    clip_with_mask, compose_foundry_dynamic_subject, compose_portrait_with_background,
    compose_token, compose_token_for_export, compose_token_for_export_with_masks,
    compose_token_with_masks,
};
pub use encode::{
    encode_image_bytes, encode_image_bytes_with_options, encode_image_bytes_with_quality,
    encode_rptok_bytes, write_image_file, write_image_file_with_options,
    write_image_file_with_quality, write_rptok_file,
};
pub use frame_studio::{
    encode_tokentool_psd_bytes, generate_procedural_overlay, write_tokentool_psd, FrameFillStyle,
    FrameShape, ProceduralFrameSpec,
};
pub use model::*;
pub use naming::{
    clean_file_name, format_numbered_stem, search_url, strip_invalid_filename_chars,
    unique_file_path,
};
pub use overlay::{
    atomic_write_bytes, decode_rgba_from_bytes, is_magenta_rgba, is_supported_overlay_path,
    load_overlay, load_overlay_from_bytes, load_overlay_thumbnail, open_rgba_image,
    overlay_from_rgba_image, read_file_bounded, safe_image_limits, OverlayThumbCache,
};
pub use project::{
    decode_project_bytes, encode_project_bytes, read_project_file, write_project_file,
    ProjectManifest, TokenProject,
};
pub use storage::{
    compare_versions, config_from_toml_string, config_to_toml_string, default_app_home,
    is_newer_version, load_config, load_style_preset, save_config, save_style_preset,
    style_preset_from_toml_string, style_preset_to_toml_string, AppPaths,
};

#[cfg(test)]
mod web_bytes_api_tests {
    use super::*;
    use image::{Rgba, RgbaImage};
    use std::io::Cursor;

    #[test]
    fn psd_encode_and_load_overlay_from_bytes_roundtrip() {
        let spec = ProceduralFrameSpec {
            size: 128,
            ..ProceduralFrameSpec::default()
        };
        let ov = generate_procedural_overlay(&spec);
        let psd_bytes = encode_tokentool_psd_bytes(&ov);
        assert!(psd_bytes.starts_with(b"8BPS"));

        let decoded = load_overlay_from_bytes("GoldRing", "psd", &psd_bytes)
            .expect("decode psd overlay bytes");
        assert_eq!(decoded.native_width, 128);
        assert_eq!(decoded.native_height, 128);
        assert_eq!(decoded.mask_alpha.dimensions(), (128, 128));
    }

    #[test]
    fn rptok_batch_swarm_and_animation_bytes_are_valid() {
        let spec = ProceduralFrameSpec {
            size: 64,
            ..ProceduralFrameSpec::default()
        };
        let ov = generate_procedural_overlay(&spec);
        let portrait = RgbaImage::from_pixel(64, 64, Rgba([180, 90, 50, 255]));
        let comp = TokenComposition {
            overlay_width: 64,
            overlay_height: 64,
            ..TokenComposition::default()
        };

        // 1. RPTOK ZIP bytes
        let rptok = encode_rptok_bytes("Hero", &portrait, Some(&portrait)).expect("rptok bytes");
        let mut zr = zip::ZipArchive::new(Cursor::new(rptok)).expect("valid rptok zip");
        assert!(zr.by_name("content.xml").is_ok());

        // 2. Batch ZIP bytes
        let items = vec![BatchInputItem {
            name: "Goblin".to_string(),
            portrait: portrait.clone(),
            transform: LayerTransform::default(),
            masks: None,
        }];
        let (count, batch_zip) =
            run_batch_export_zip_bytes(&items, &comp, Some(&ov), None, OutputImageFormat::Png)
                .expect("batch zip bytes");
        assert_eq!(count, 1);
        let mut bzr = zip::ZipArchive::new(Cursor::new(batch_zip)).expect("valid batch zip");
        assert!(bzr.by_name("Goblin.png").is_ok());

        // 3. Swarm ZIP bytes
        let (scount, swarm_zip) = export_swarm_zip_bytes(
            &comp,
            Some(&ov),
            None,
            Some(&portrait),
            None,
            (64, 64),
            "Orc",
            OutputImageFormat::Png,
            3,
            false,
            true,
        )
        .expect("swarm zip bytes");
        assert_eq!(scount, 3);
        let szr = zip::ZipArchive::new(Cursor::new(swarm_zip)).expect("valid swarm zip");
        assert_eq!(szr.len(), 3);

        // 4. Animated WebP & GIF bytes
        let frames = vec![(portrait.clone(), 60), (portrait, 60)];
        let webp = encode_animated_token_bytes(&frames, AnimatedOutputFormat::AnimatedWebp)
            .expect("animated webp bytes");
        assert!(webp.starts_with(b"RIFF"));
        let gif = encode_animated_token_bytes(&frames, AnimatedOutputFormat::AnimatedGif)
            .expect("animated gif bytes");
        assert!(gif.starts_with(b"GIF89a"));
    }

    #[test]
    fn config_and_preset_toml_string_roundtrip() {
        let cfg = AppConfig {
            ui_mode: UiExperienceMode::Pro,
            grid_base_px: 140,
            ..AppConfig::default()
        };
        let toml = config_to_toml_string(&cfg).expect("serialize config toml");
        let parsed = config_from_toml_string(&toml);
        assert_eq!(parsed.ui_mode, UiExperienceMode::Pro);
        assert_eq!(parsed.grid_base_px, 140);

        let preset = StylePreset::from_current(
            "Boss Aura".to_string(),
            &cfg.composition,
            &cfg.save_options,
        );
        let ptoml = style_preset_to_toml_string(&preset).expect("serialize preset");
        let pparsed = style_preset_from_toml_string(&ptoml).expect("parse preset");
        assert_eq!(pparsed.name, "Boss Aura");
    }
}
