//! Browser WebAssembly I/O layer (`wasm32-unknown-unknown`):
//! - Blob file downloads (`<a download>`)
//! - Async file pickers returning `(filename, Vec<u8>)` via `rfd::AsyncFileDialog`
//! - Web Clipboard image copy & paste (`navigator.clipboard`)
//! - Screen / Window / Tab single-frame capture via `navigator.mediaDevices.getDisplayMedia()`
//! - Async `fetch()` for lazy-loading static overlay catalogs

use image::RgbaImage;
use js_sys::{Array, Object, Promise, Reflect, Uint8Array};
use std::path::PathBuf;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    Blob, BlobPropertyBag, CanvasRenderingContext2d, DisplayMediaStreamConstraints,
    HtmlAnchorElement, HtmlCanvasElement, HtmlVideoElement, MediaStream, MediaStreamTrack,
    Response, Url,
};

#[derive(Clone, Copy, Debug)]
pub struct CaptureRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

pub enum ClipboardPayload {
    Files(Vec<PathBuf>),
    Image(RgbaImage),
    ImageFromUrl {
        image: RgbaImage,
        suggested_name: String,
    },
    Empty,
}

fn js_err(v: impl Into<JsValue>) -> String {
    let v: JsValue = v.into();
    v.as_string()
        .or_else(|| {
            Reflect::get(&v, &JsValue::from_str("message"))
                .ok()
                .and_then(|m| m.as_string())
        })
        .unwrap_or_else(|| format!("{v:?}"))
}

/// Trigger an immediate browser file download for any in-memory byte buffer.
pub fn download_bytes(filename: &str, mime: &str, bytes: &[u8]) -> Result<(), String> {
    let window = web_sys::window().ok_or("No browser window")?;
    let document = window.document().ok_or("No DOM document")?;

    let u8_arr = Uint8Array::from(bytes);
    let parts = Array::new();
    parts.push(&u8_arr.buffer());

    let props = BlobPropertyBag::new();
    props.set_type(mime);
    let blob = Blob::new_with_u8_array_sequence_and_options(&parts, &props).map_err(js_err)?;
    let url = Url::create_object_url_with_blob(&blob).map_err(js_err)?;

    let el = document.create_element("a").map_err(js_err)?;
    let a: HtmlAnchorElement = el.dyn_into().map_err(js_err)?;
    a.set_href(&url);
    a.set_download(filename);
    let _ = a.set_attribute("style", "display:none");

    if let Some(body) = document.body() {
        let _ = body.append_child(&a);
        a.click();
        let _ = body.remove_child(&a);
    } else {
        a.click();
    }

    // Revoke after a short tick so slower browsers finish initiating download.
    let url_clone = url.clone();
    let cb = Closure::once(move || {
        let _ = Url::revoke_object_url(&url_clone);
    });
    let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
        cb.as_ref().unchecked_ref(),
        1500,
    );
    cb.forget();
    Ok(())
}

/// Open a browser file picker and read selected file(s) into `(filename, bytes)`.
pub async fn pick_open_files_bytes(
    title: &str,
    filter_name: &str,
    extensions: &[&str],
    multi: bool,
) -> Vec<(String, Vec<u8>)> {
    let mut dialog = rfd::AsyncFileDialog::new().set_title(title);
    if !extensions.is_empty() {
        dialog = dialog.add_filter(filter_name, extensions);
    }
    let mut out = Vec::new();
    if multi {
        if let Some(handles) = dialog.pick_files().await {
            for h in handles {
                let name = h.file_name();
                let data = h.read().await;
                out.push((name, data));
            }
        }
    } else if let Some(h) = dialog.pick_file().await {
        let name = h.file_name();
        let data = h.read().await;
        out.push((name, data));
    }
    out
}

fn get_navigator_clipboard(window: &web_sys::Window) -> Result<JsValue, String> {
    let nav = window.navigator();
    let clip = Reflect::get(&nav, &JsValue::from_str("clipboard")).map_err(js_err)?;
    if clip.is_undefined() || clip.is_null() {
        return Err(
            "Clipboard API unavailable in this browser context (requires HTTPS or localhost)"
                .to_string(),
        );
    }
    Ok(clip)
}

/// Copy a PNG image into the browser clipboard (`navigator.clipboard.write([new ClipboardItem(...)])`).
pub async fn clipboard_copy_png_web(png_bytes: &[u8]) -> Result<(), String> {
    let window = web_sys::window().ok_or("No browser window")?;
    let clipboard = get_navigator_clipboard(&window)?;

    let u8_arr = Uint8Array::from(png_bytes);
    let parts = Array::new();
    parts.push(&u8_arr.buffer());
    let props = BlobPropertyBag::new();
    props.set_type("image/png");
    let blob = Blob::new_with_u8_array_sequence_and_options(&parts, &props).map_err(js_err)?;

    let item_dict = Object::new();
    Reflect::set(&item_dict, &JsValue::from_str("image/png"), &blob).map_err(js_err)?;

    let ctor = Reflect::get(&window, &JsValue::from_str("ClipboardItem"))
        .map_err(js_err)?
        .dyn_into::<js_sys::Function>()
        .map_err(|_| "ClipboardItem API unavailable in this browser context (requires HTTPS or localhost)".to_string())?;

    let args = Array::of1(&item_dict);
    let clip_item = Reflect::construct(&ctor, &args).map_err(js_err)?;
    let items = Array::of1(&clip_item);

    let write_fn = Reflect::get(&clipboard, &JsValue::from_str("write"))
        .map_err(js_err)?
        .dyn_into::<js_sys::Function>()
        .map_err(|_| "navigator.clipboard.write() is unavailable in this browser".to_string())?;
    let prom_val = write_fn.call1(&clipboard, &items).map_err(js_err)?;
    let promise: Promise = prom_val.dyn_into().map_err(js_err)?;
    JsFuture::from(promise).await.map_err(js_err)?;
    Ok(())
}

/// Read an image (or image URL) from the browser clipboard (`navigator.clipboard.read()` / `readText()`).
pub async fn clipboard_paste_web() -> Result<ClipboardPayload, String> {
    let window = web_sys::window().ok_or("No browser window")?;
    let clipboard = get_navigator_clipboard(&window)?;

    // 1. Try reading binary image items from navigator.clipboard.read()
    if let Ok(read_fn) = Reflect::get(&clipboard, &JsValue::from_str("read")) {
        if let Ok(func) = read_fn.dyn_into::<js_sys::Function>() {
            if let Ok(prom_val) = func.call0(&clipboard) {
                if let Ok(prom) = prom_val.dyn_into::<Promise>() {
                    if let Ok(items_val) = JsFuture::from(prom).await {
                        let items = Array::from(&items_val);
                        for i in 0..items.length() {
                            let item = items.get(i);
                            if let Ok(types_val) = Reflect::get(&item, &JsValue::from_str("types"))
                            {
                                let types = Array::from(&types_val);
                                for j in 0..types.length() {
                                    let mime = types.get(j).as_string().unwrap_or_default();
                                    if mime.starts_with("image/") {
                                        if let Ok(get_type) =
                                            Reflect::get(&item, &JsValue::from_str("getType"))
                                        {
                                            if let Ok(gt_fn) =
                                                get_type.dyn_into::<js_sys::Function>()
                                            {
                                                if let Ok(bp) = gt_fn.call1(&item, &JsValue::from_str(&mime)) {
                                                    if let Ok(bp_prom) = bp.dyn_into::<Promise>() {
                                                        if let Ok(blob_val) = JsFuture::from(bp_prom).await {
                                                            if let Ok(blob) = blob_val.dyn_into::<Blob>() {
                                                                if let Ok(ab) = JsFuture::from(blob.array_buffer()).await {
                                                                    let bytes = Uint8Array::new(&ab).to_vec();
                                                                    if let Ok(img) = tokentool_core::decode_rgba_from_bytes(&bytes) {
                                                                        return Ok(ClipboardPayload::Image(img));
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // 2. Fallback: read text URL and try fetching image (gracefully handles missing readText)
    let read_text_fn = Reflect::get(&clipboard, &JsValue::from_str("readText"))
        .map_err(js_err)?
        .dyn_into::<js_sys::Function>()
        .map_err(|_| "Clipboard readText() unavailable in this browser".to_string())?;
    let prom_val = read_text_fn.call0(&clipboard).map_err(js_err)?;
    let prom: Promise = prom_val.dyn_into().map_err(js_err)?;
    let text_val = JsFuture::from(prom)
        .await
        .map_err(|e| format!("Clipboard access denied or empty: {}", js_err(e)))?;
    let text = text_val.as_string().unwrap_or_default();
    let trimmed = text.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        if let Ok(bytes) = fetch_bytes(trimmed).await {
            if let Ok(img) = tokentool_core::decode_rgba_from_bytes(&bytes) {
                let suggested = tokentool_core::search_url(trimmed);
                return Ok(ClipboardPayload::ImageFromUrl {
                    image: img,
                    suggested_name: suggested,
                });
            }
        }
    }

    Ok(ClipboardPayload::Empty)
}

struct MediaStreamGuard {
    stream: MediaStream,
    video: Option<HtmlVideoElement>,
}

impl Drop for MediaStreamGuard {
    fn drop(&mut self) {
        let tracks = self.stream.get_tracks();
        for i in 0..tracks.length() {
            if let Ok(track) = tracks.get(i).dyn_into::<MediaStreamTrack>() {
                track.stop();
            }
        }
        if let Some(ref v) = self.video {
            v.set_src_object(None);
        }
    }
}

/// Capture a single frame from a browser tab, window, or monitor using `getDisplayMedia()`.
pub async fn capture_screen_web() -> Result<Option<(RgbaImage, CaptureRect)>, String> {
    let window = web_sys::window().ok_or("No browser window")?;
    let document = window.document().ok_or("No DOM document")?;
    let media_devices = window
        .navigator()
        .media_devices()
        .map_err(|e| format!("Screen capture requires HTTPS or localhost: {}", js_err(e)))?;

    let constraints = DisplayMediaStreamConstraints::new();
    constraints.set_video(&JsValue::TRUE);
    constraints.set_audio(&JsValue::FALSE);

    let stream_prom = media_devices
        .get_display_media_with_constraints(&constraints)
        .map_err(js_err)?;
    let stream_val = match JsFuture::from(stream_prom).await {
        Ok(v) => v,
        Err(_) => return Ok(None), // User cancelled browser picker
    };
    let stream: MediaStream = stream_val.dyn_into().map_err(js_err)?;
    // RAII guard ensures tracks are ALWAYS stopped even if any `?` below returns early (BUG-22).
    let mut guard = MediaStreamGuard {
        stream: stream.clone(),
        video: None,
    };

    let video: HtmlVideoElement = document
        .create_element("video")
        .map_err(js_err)?
        .dyn_into()
        .map_err(js_err)?;
    video.set_muted(true);
    video.set_src_object(Some(&stream));
    guard.video = Some(video.clone());

    if let Ok(play_prom) = video.play() {
        let _ = JsFuture::from(play_prom).await;
    }

    // Wait until a real video frame is decoded (`ready_state >= 2` / HAVE_CURRENT_DATA) to avoid black captures.
    let mut w = video.video_width();
    let mut h = video.video_height();
    for _ in 0..40 {
        if video.ready_state() >= 2 && w > 0 && h > 0 {
            break;
        }
        sleep_ms(50).await;
        w = video.video_width();
        h = video.video_height();
    }

    if video.ready_state() >= 2 && w > 0 && h > 0 {
        let canvas: HtmlCanvasElement = document
            .create_element("canvas")
            .map_err(js_err)?
            .dyn_into()
            .map_err(js_err)?;
        canvas.set_width(w);
        canvas.set_height(h);
        let ctx: CanvasRenderingContext2d = canvas
            .get_context("2d")
            .map_err(js_err)?
            .ok_or("No 2d canvas context")?
            .dyn_into()
            .map_err(js_err)?;
        ctx.draw_image_with_html_video_element(&video, 0.0, 0.0)
            .map_err(js_err)?;
        let img_data = ctx
            .get_image_data(0.0, 0.0, w as f64, h as f64)
            .map_err(js_err)?;
        let raw = img_data.data().0;
        let rgba = RgbaImage::from_raw(w, h, raw)
            .ok_or_else(|| "Failed building RGBA buffer from screen capture".to_string())?;
        Ok(Some((
            rgba,
            CaptureRect {
                x: 0,
                y: 0,
                width: w,
                height: h,
            },
        )))
    } else {
        Ok(None)
    }
}

async fn sleep_ms(ms: i32) {
    let promise = Promise::new(&mut |resolve, _| {
        if let Some(w) = web_sys::window() {
            let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
        }
    });
    let _ = JsFuture::from(promise).await;
}

/// Fetch raw bytes from a relative or CORS-enabled URL.
pub async fn fetch_bytes(url: &str) -> Result<Vec<u8>, String> {
    let window = web_sys::window().ok_or("No browser window")?;
    let resp_val = JsFuture::from(window.fetch_with_str(url))
        .await
        .map_err(js_err)?;
    let resp: Response = resp_val.dyn_into().map_err(js_err)?;
    if !resp.ok() {
        return Err(format!("HTTP {} fetching {url}", resp.status()));
    }
    let ab = JsFuture::from(resp.array_buffer().map_err(js_err)?)
        .await
        .map_err(js_err)?;
    Ok(Uint8Array::new(&ab).to_vec())
}

/// Fetch UTF-8 text from a relative or CORS-enabled URL.
pub async fn fetch_text(url: &str) -> Result<String, String> {
    let bytes = fetch_bytes(url).await?;
    String::from_utf8(bytes).map_err(|e| e.to_string())
}

/// Open an external HTTP(S) URL in a new browser tab with `noopener,noreferrer`.
pub fn open_url(url: &str) {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return;
    }
    if let Some(window) = web_sys::window() {
        let _ = window.open_with_url_and_target_and_features(
            trimmed,
            "_blank",
            "noopener,noreferrer",
        );
    }
}
