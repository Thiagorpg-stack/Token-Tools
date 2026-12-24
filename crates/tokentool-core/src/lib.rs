pub mod ai_bg;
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
pub mod storage;

pub use ai_bg::{
    detect_ai_bg_status, smart_ai_remove_bg, smart_foreground_cutout, AiBgBackendStatus,
    DEFAULT_ONNX_MODEL_FILENAME, DEFAULT_ONNX_MODEL_URL,
};
pub use animate::{
    composite_animated_portrait_frames, decode_gif_frames, encode_animated_gif,
    encode_animated_webp, render_animation_frame, render_animation_frames,
    write_animated_token_file, AnimatedOutputFormat, TokenAnimationEffect, TokenAnimationSpec,
};
pub use auto_frame::{smart_auto_frame, SmartFrameFocus, SmartFrameResult};
pub use badge::draw_token_badge;
pub use batch::{export_swarm_variants, run_batch_export, BatchInputItem, BatchOutputTarget};
pub use bg_remove::{
    apply_erase_mask, auto_corner_remove_bg, compute_auto_popout_mask, fill_mask_polygon,
    magic_wand_mask, paint_mask_stroke,
};
pub use compositor::{
    apply_overlay_tint, auto_crop, canvas_offset_to_portrait_pixel, center_on_canvas,
    clip_with_mask, compose_foundry_dynamic_subject, compose_portrait_with_background,
    compose_token, compose_token_for_export, compose_token_for_export_with_masks,
    compose_token_with_masks,
};
pub use encode::{
    encode_image_bytes, encode_image_bytes_with_quality, write_image_file,
    write_image_file_with_quality, write_rptok_file,
};
pub use frame_studio::{
    generate_procedural_overlay, write_tokentool_psd, FrameFillStyle, FrameShape,
    ProceduralFrameSpec,
};
pub use model::*;
pub use naming::{clean_file_name, format_numbered_stem, search_url, unique_file_path};
pub use overlay::{
    is_magenta_rgba, is_supported_overlay_path, load_overlay, load_overlay_thumbnail,
    open_rgba_image, OverlayThumbCache,
};
pub use storage::{
    compare_versions, default_app_home, is_newer_version, load_config, load_style_preset,
    save_config, save_style_preset, AppPaths,
};
