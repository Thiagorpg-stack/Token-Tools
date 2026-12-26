#[cfg(not(target_arch = "wasm32"))]
pub mod clipboard;
#[cfg(not(target_arch = "wasm32"))]
pub mod dialogs;
#[cfg(not(target_arch = "wasm32"))]
pub mod dnd_out;
#[cfg(not(target_arch = "wasm32"))]
pub mod screen_capture;

#[cfg(target_arch = "wasm32")]
pub mod web;

#[cfg(not(target_arch = "wasm32"))]
pub use clipboard::{clipboard_copy_token, clipboard_paste, fetch_image_from_url, ClipboardPayload};
#[cfg(not(target_arch = "wasm32"))]
pub use dialogs::{
    download_file_to, harden_windows_dll_search, open_local_pdf, open_url, pick_export_folder,
    pick_open_animated_media, pick_open_gif, pick_open_image, pick_open_images_multi,
    pick_open_onnx,
    pick_open_overlays_multi, pick_open_pdf, pick_open_project, pick_open_style_preset,
    pick_save_animated, pick_save_pdf, pick_save_project, pick_save_style_preset, pick_save_token,
    pick_save_zip,
};
#[cfg(not(target_arch = "wasm32"))]
pub use dnd_out::start_file_drag;
#[cfg(not(target_arch = "wasm32"))]
pub use screen_capture::{
    capture_screen_rect, open_native_region_selector, open_native_region_selector_localized,
    CaptureRect,
};

#[cfg(target_arch = "wasm32")]
pub use web::{
    capture_screen_web, clipboard_copy_png_web, clipboard_paste_web, download_bytes, fetch_bytes,
    fetch_bytes_bounded, fetch_text, idb_clear_autosave_draft, idb_delete_custom_overlay,
    idb_list_custom_overlays, idb_load_autosave_draft, idb_put_autosave_draft,
    idb_put_custom_overlay, install_web_paste_listener, open_url, pick_open_files_bytes,
    take_pending_web_paste, web_ai_cached_model_name, web_ai_download_model,
    web_ai_run_neural_cutout, web_ai_save_model_bytes, CaptureRect, ClipboardPayload,
};
