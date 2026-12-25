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
    download_file_to, open_url, pick_export_folder, pick_open_gif, pick_open_image,
    pick_open_images_multi, pick_open_overlays_multi, pick_open_pdf, pick_open_style_preset,
    pick_save_animated, pick_save_pdf, pick_save_style_preset, pick_save_token, pick_save_zip,
};
#[cfg(not(target_arch = "wasm32"))]
pub use dnd_out::start_file_drag;
#[cfg(not(target_arch = "wasm32"))]
pub use screen_capture::{capture_screen_rect, open_native_region_selector, CaptureRect};

#[cfg(target_arch = "wasm32")]
pub use web::{
    capture_screen_web, clipboard_copy_png_web, clipboard_paste_web, download_bytes, fetch_bytes,
    fetch_text, open_url, pick_open_files_bytes, CaptureRect, ClipboardPayload,
};
