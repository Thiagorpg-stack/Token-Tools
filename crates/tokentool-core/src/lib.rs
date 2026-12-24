pub mod badge;
pub mod batch;
pub mod bg_remove;
pub mod compositor;
pub mod encode;
pub mod model;
pub mod naming;
pub mod overlay;
pub mod storage;

pub use badge::draw_token_badge;
pub use batch::{export_swarm_variants, run_batch_export, BatchInputItem, BatchOutputTarget};
pub use bg_remove::{
    apply_erase_mask, auto_corner_remove_bg, fill_mask_polygon, magic_wand_mask, paint_mask_stroke,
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
pub use model::*;
pub use naming::{clean_file_name, format_numbered_stem, search_url, unique_file_path};
pub use overlay::{
    is_magenta_rgba, is_supported_overlay_path, load_overlay, load_overlay_thumbnail,
    OverlayThumbCache,
};
pub use storage::{
    compare_versions, default_app_home, is_newer_version, load_config, load_style_preset,
    save_config, save_style_preset, AppPaths,
};
