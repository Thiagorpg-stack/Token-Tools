//! Browser WebAssembly I/O layer (`wasm32-unknown-unknown`):
//! - Blob file downloads (`<a download>`)
//! - Async file pickers returning `(filename, Vec<u8>)` via `rfd::AsyncFileDialog`
//! - Web Clipboard image copy & paste (`navigator.clipboard`)
//! - Screen / Window / Tab single-frame capture via `navigator.mediaDevices.getDisplayMedia()`
//! - Async `fetch()` for lazy-loading static overlay catalogs

use image::RgbaImage;
use js_sys::{Array, Object, Promise, Reflect, Uint8Array};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    AbortController, Blob, BlobPropertyBag, CanvasRenderingContext2d, ClipboardEvent,
    DisplayMediaStreamConstraints, DomException, Event, HtmlAnchorElement, HtmlCanvasElement,
    HtmlVideoElement, IdbDatabase, IdbTransactionMode, IdbVersionChangeEvent, MediaStream,
    MediaStreamTrack, ReadableStreamDefaultReader, ReferrerPolicy, RequestCredentials,
    RequestInit, RequestMode, Response, Url,
};

const MAX_WEB_PICK_FILE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_WEB_FETCH_BYTES: usize = 32 * 1024 * 1024;
const MAX_WEB_CAPTURE_DIM: u32 = 16_384;
const MAX_WEB_CAPTURE_PIXELS: u64 = 64_000_000;

type PasteQueue = VecDeque<Result<ClipboardPayload, String>>;
type PasteClosure = Closure<dyn FnMut(ClipboardEvent)>;

thread_local! {
    static PENDING_PASTE_QUEUE: RefCell<PasteQueue> =
        const { RefCell::new(VecDeque::new()) };
    static PASTE_LISTENER_INSTALLED: RefCell<Option<PasteClosure>> =
        const { RefCell::new(None) };
}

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

    let el = match document.create_element("a") {
        Ok(e) => e,
        Err(e) => {
            let _ = Url::revoke_object_url(&url);
            return Err(js_err(e));
        }
    };
    let a: HtmlAnchorElement = match el.dyn_into() {
        Ok(a) => a,
        Err(e) => {
            let _ = Url::revoke_object_url(&url);
            return Err(js_err(e));
        }
    };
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

    // Revoke asynchronously without leaking a JS closure; wait 15s so large downloads never abort.
    wasm_bindgen_futures::spawn_local(async move {
        sleep_ms(15_000).await;
        let _ = Url::revoke_object_url(&url);
    });
    Ok(())
}

/// Open a browser file picker and read selected file(s) into `(filename, bytes)`, enforcing a
/// 128 MB per-file safety limit BEFORE allocating file bytes in WASM32 memory.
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
    let handles = if multi {
        dialog.pick_files().await.unwrap_or_default()
    } else {
        dialog.pick_file().await.into_iter().collect()
    };
    for h in handles {
        let name = h.file_name();
        let file = h.inner();
        let size = file.size();
        if !size.is_finite() || size > MAX_WEB_PICK_FILE_BYTES as f64 {
            continue;
        }
        let data = h.read().await;
        out.push((name, data));
    }
    out
}

/// Register a global DOM `paste` listener so Firefox/Safari users can paste images or URLs
/// with Ctrl+V without intrusive `navigator.clipboard.read()` permission prompts.
pub fn install_web_paste_listener() {
    let Some(window) = web_sys::window() else {
        return;
    };
    PASTE_LISTENER_INSTALLED.with(|slot| {
        if slot.borrow().is_some() {
            return;
        }
        let cb = Closure::<dyn FnMut(ClipboardEvent)>::new(move |ev: ClipboardEvent| {
            let Some(dt) = ev.clipboard_data() else {
                return;
            };
            // 1. Check image files/items first
            if let Some(files) = dt.files() {
                for i in 0..files.length() {
                    if let Some(file) = files.get(i) {
                        let ftype = file.type_();
                        if ftype.starts_with("image/") {
                            let size = file.size();
                            if size.is_finite() && size <= MAX_WEB_PICK_FILE_BYTES as f64 {
                                let blob: Blob = file.into();
                                wasm_bindgen_futures::spawn_local(async move {
                                    match JsFuture::from(blob.array_buffer()).await {
                                        Ok(ab) => {
                                            let bytes = Uint8Array::new(&ab).to_vec();
                                            match tokentool_core::decode_rgba_from_bytes(&bytes) {
                                                Ok(img) => PENDING_PASTE_QUEUE.with(|q| {
                                                    q.borrow_mut()
                                                        .push_back(Ok(ClipboardPayload::Image(img)));
                                                }),
                                                Err(e) => PENDING_PASTE_QUEUE.with(|q| {
                                                    q.borrow_mut().push_back(Err(e));
                                                }),
                                            }
                                        }
                                        Err(e) => PENDING_PASTE_QUEUE.with(|q| {
                                            q.borrow_mut().push_back(Err(js_err(e)));
                                        }),
                                    }
                                });
                                return;
                            }
                        }
                    }
                }
            }
            // 2. Check pasted HTTP(S) image URL
            if let Ok(text) = dt.get_data("text/plain") {
                let trimmed = text.trim().to_string();
                if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                    wasm_bindgen_futures::spawn_local(async move {
                        match fetch_bytes_bounded(&trimmed, MAX_WEB_FETCH_BYTES, 20_000, true).await
                        {
                            Ok(bytes) => match tokentool_core::decode_rgba_from_bytes(&bytes) {
                                Ok(img) => {
                                    let suggested = tokentool_core::search_url(&trimmed);
                                    PENDING_PASTE_QUEUE.with(|q| {
                                        q.borrow_mut().push_back(Ok(
                                            ClipboardPayload::ImageFromUrl {
                                                image: img,
                                                suggested_name: suggested,
                                            },
                                        ));
                                    });
                                }
                                Err(e) => PENDING_PASTE_QUEUE.with(|q| {
                                    q.borrow_mut().push_back(Err(format!(
                                        "Pasted URL is not a valid image: {e}"
                                    )));
                                }),
                            },
                            Err(e) => PENDING_PASTE_QUEUE.with(|q| {
                                q.borrow_mut().push_back(Err(format!(
                                    "Could not fetch pasted URL (CORS or network error): {e}"
                                )));
                            }),
                        }
                    });
                }
            }
        });
        let _ = window.add_event_listener_with_callback("paste", cb.as_ref().unchecked_ref());
        *slot.borrow_mut() = Some(cb);
    });
}

/// Drain the next event delivered by the global DOM `paste` listener, if any.
pub fn take_pending_web_paste() -> Option<Result<ClipboardPayload, String>> {
    PENDING_PASTE_QUEUE.with(|q| q.borrow_mut().pop_front())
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
        let bytes = fetch_bytes_bounded(trimmed, MAX_WEB_FETCH_BYTES, 20_000, true)
            .await
            .map_err(|e| format!("URL blocked by CORS or network error: {e}"))?;
        let img = tokentool_core::decode_rgba_from_bytes(&bytes)
            .map_err(|e| format!("URL did not return a valid image: {e}"))?;
        let suggested = tokentool_core::search_url(trimmed);
        return Ok(ClipboardPayload::ImageFromUrl {
            image: img,
            suggested_name: suggested,
        });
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
    let _ = video.set_attribute("playsinline", "true");
    video.set_src_object(Some(&stream));
    guard.video = Some(video.clone());

    if let Ok(play_prom) = video.play() {
        JsFuture::from(play_prom)
            .await
            .map_err(|e| format!("Could not start capture video stream: {}", js_err(e)))?;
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
        if w > MAX_WEB_CAPTURE_DIM
            || h > MAX_WEB_CAPTURE_DIM
            || (w as u64).saturating_mul(h as u64) > MAX_WEB_CAPTURE_PIXELS
        {
            return Err(format!(
                "Captured frame {w}x{h} exceeds safety limit ({MAX_WEB_CAPTURE_DIM}px)"
            ));
        }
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

fn is_forbidden_external_host(url: &str) -> bool {
    let rest = if let Some(r) = url.strip_prefix("https://") {
        r
    } else if let Some(r) = url.strip_prefix("http://") {
        r
    } else {
        return true;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = if host_port.starts_with('[') {
        let end = host_port.find(']').unwrap_or(host_port.len());
        &host_port[1..end]
    } else {
        host_port.split(':').next().unwrap_or(host_port)
    }
    .trim_end_matches('.')
    .to_ascii_lowercase();
    if host.is_empty()
        || host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || host == "::1"
        || host == "0.0.0.0"
    {
        return true;
    }
    if let Ok(v4) = host.parse::<std::net::Ipv4Addr>() {
        let o = v4.octets();
        return v4.is_loopback()
            || v4.is_private()
            || v4.is_link_local()
            || v4.is_unspecified()
            || o[0] == 0
            || (o[0] == 100 && (o[1] & 0b1100_0000) == 64);
    }
    false
}

/// Fetch bytes with AbortController timeout, streaming byte cap, and optional CORS/no-credentials
/// hardening for external user-pasted URLs.
pub async fn fetch_bytes_bounded(
    url: &str,
    max_bytes: usize,
    timeout_ms: i32,
    external: bool,
) -> Result<Vec<u8>, String> {
    if external && is_forbidden_external_host(url) {
        return Err("Local/private hosts are blocked for external URL fetch".to_string());
    }
    let window = web_sys::window().ok_or("No browser window")?;
    let controller = AbortController::new().map_err(js_err)?;
    let signal = controller.signal();

    let ctrl_abort = controller.clone();
    let abort_cb = Closure::once(move || {
        ctrl_abort.abort();
    });
    let timer_id = window
        .set_timeout_with_callback_and_timeout_and_arguments_0(
            abort_cb.as_ref().unchecked_ref(),
            timeout_ms.max(1000),
        )
        .unwrap_or(-1);

    let init = RequestInit::new();
    init.set_signal(Some(&signal));
    if external {
        init.set_mode(RequestMode::Cors);
        init.set_credentials(RequestCredentials::Omit);
        init.set_referrer_policy(ReferrerPolicy::NoReferrer);
    }

    let fetch_res = JsFuture::from(window.fetch_with_str_and_init(url, &init)).await;
    if timer_id >= 0 {
        window.clear_timeout_with_handle(timer_id);
    }
    drop(abort_cb);

    let resp_val = fetch_res.map_err(js_err)?;
    let resp: Response = resp_val.dyn_into().map_err(js_err)?;
    if !resp.ok() {
        return Err(format!("HTTP {} fetching {url}", resp.status()));
    }
    if let Ok(Some(cl)) = resp.headers().get("content-length") {
        if let Ok(n) = cl.trim().parse::<u64>() {
            if n > max_bytes as u64 {
                return Err(format!("Response size ({n} bytes) exceeds limit ({max_bytes} bytes)"));
            }
        }
    }

    // Stream body incrementally so oversized responses abort early without buffering gigabytes.
    if let Some(body) = resp.body() {
        let reader_val = body.get_reader();
        if let Ok(reader) = reader_val.dyn_into::<ReadableStreamDefaultReader>() {
            let mut out = Vec::new();
            loop {
                let chunk_val = JsFuture::from(reader.read()).await.map_err(js_err)?;
                let done = Reflect::get(&chunk_val, &JsValue::from_str("done"))
                    .ok()
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                if done {
                    break;
                }
                if let Ok(val) = Reflect::get(&chunk_val, &JsValue::from_str("value")) {
                    let u8_chunk = Uint8Array::new(&val);
                    let len = u8_chunk.length() as usize;
                    if out.len().saturating_add(len) > max_bytes {
                        controller.abort();
                        return Err(format!("Response exceeded {max_bytes} byte safety limit"));
                    }
                    let start = out.len();
                    out.resize(start + len, 0);
                    u8_chunk.copy_to(&mut out[start..start + len]);
                }
            }
            return Ok(out);
        }
    }

    let ab = JsFuture::from(resp.array_buffer().map_err(js_err)?)
        .await
        .map_err(js_err)?;
    let u8_all = Uint8Array::new(&ab);
    if (u8_all.length() as usize) > max_bytes {
        return Err(format!("Response exceeded {max_bytes} byte safety limit"));
    }
    Ok(u8_all.to_vec())
}

/// Fetch raw bytes from a relative or CORS-enabled URL (bounded to 32 MB, 30s timeout).
pub async fn fetch_bytes(url: &str) -> Result<Vec<u8>, String> {
    let external = url.starts_with("http://") || url.starts_with("https://");
    fetch_bytes_bounded(url, MAX_WEB_FETCH_BYTES, 30_000, external).await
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

const IDB_NAME: &str = "tokentool_custom_overlays_v1";
const IDB_VERSION: u32 = 2;
const IDB_STORE: &str = "overlays";
const IDB_DRAFTS_STORE: &str = "drafts";
const IDB_AUTOSAVE_KEY: &str = "__autosave_draft__";

struct IdbGuard(IdbDatabase);
impl Drop for IdbGuard {
    fn drop(&mut self) {
        self.0.close();
    }
}

fn idb_req_error_message(req: &web_sys::IdbRequest, fallback: &str) -> String {
    if let Ok(Some(err)) = req.error() {
        let dom: DomException = err;
        let name = dom.name();
        let msg = dom.message();
        if !name.is_empty() || !msg.is_empty() {
            return format!("{name}: {msg}");
        }
    }
    fallback.to_string()
}

async fn open_custom_overlays_db() -> Result<IdbGuard, String> {
    let window = web_sys::window().ok_or("No browser window")?;
    let idb = window
        .indexed_db()
        .map_err(js_err)?
        .ok_or("IndexedDB unavailable in this browser")?;
    let req = idb.open_with_u32(IDB_NAME, IDB_VERSION).map_err(js_err)?;

    let on_upgrade = Closure::once(move |e: IdbVersionChangeEvent| {
        if let Some(target) = e.target() {
            if let Ok(req) = target.dyn_into::<web_sys::IdbOpenDbRequest>() {
                if let Ok(res) = req.result() {
                    if let Ok(db) = res.dyn_into::<IdbDatabase>() {
                        if !db.object_store_names().contains(IDB_STORE) {
                            let _ = db.create_object_store(IDB_STORE);
                        }
                        if !db.object_store_names().contains(IDB_DRAFTS_STORE) {
                            let _ = db.create_object_store(IDB_DRAFTS_STORE);
                        }
                    }
                }
            }
        }
    });
    req.set_onupgradeneeded(Some(on_upgrade.as_ref().unchecked_ref()));

    let req_clone = req.clone();
    let mut ok_holder: Option<Closure<dyn FnMut(Event)>> = None;
    let mut err_holder: Option<Closure<dyn FnMut(Event)>> = None;
    let mut blk_holder: Option<Closure<dyn FnMut(Event)>> = None;
    let promise = Promise::new(&mut |resolve, reject| {
        let req_err = req_clone.clone();
        let reject_blk = reject.clone();
        let ok_cb = Closure::once(move |_e: Event| {
            let _ = resolve.call0(&JsValue::NULL);
        });
        let err_cb = Closure::once(move |_e: Event| {
            let msg = idb_req_error_message(&req_err, "IndexedDB open failed");
            let _ = reject.call1(&JsValue::NULL, &JsValue::from_str(&msg));
        });
        let blk_cb = Closure::once(move |_e: Event| {
            let _ = reject_blk.call1(
                &JsValue::NULL,
                &JsValue::from_str("IndexedDB blocked by another open tab"),
            );
        });
        req_clone.set_onsuccess(Some(ok_cb.as_ref().unchecked_ref()));
        req_clone.set_onerror(Some(err_cb.as_ref().unchecked_ref()));
        req_clone.set_onblocked(Some(blk_cb.as_ref().unchecked_ref()));
        ok_holder = Some(ok_cb);
        err_holder = Some(err_cb);
        blk_holder = Some(blk_cb);
    });

    let wait = JsFuture::from(promise).await;
    // Clear handlers BEFORE dropping closures so ZERO closures leak!
    req.set_onsuccess(None);
    req.set_onerror(None);
    req.set_onblocked(None);
    req.set_onupgradeneeded(None);
    drop(ok_holder);
    drop(err_holder);
    drop(blk_holder);
    drop(on_upgrade);
    wait.map_err(js_err)?;

    let db_val = req.result().map_err(js_err)?;
    let db = db_val.dyn_into::<IdbDatabase>().map_err(js_err)?;
    Ok(IdbGuard(db))
}

async fn await_idb_request(req: &web_sys::IdbRequest) -> Result<JsValue, String> {
    let req_clone = req.clone();
    let mut ok_holder: Option<Closure<dyn FnMut(Event)>> = None;
    let mut err_holder: Option<Closure<dyn FnMut(Event)>> = None;
    let promise = Promise::new(&mut |resolve, reject| {
        let req_err = req_clone.clone();
        let ok_cb = Closure::once(move |_e: Event| {
            let _ = resolve.call0(&JsValue::NULL);
        });
        let err_cb = Closure::once(move |_e: Event| {
            let msg = idb_req_error_message(&req_err, "IndexedDB request failed");
            let _ = reject.call1(&JsValue::NULL, &JsValue::from_str(&msg));
        });
        req_clone.set_onsuccess(Some(ok_cb.as_ref().unchecked_ref()));
        req_clone.set_onerror(Some(err_cb.as_ref().unchecked_ref()));
        ok_holder = Some(ok_cb);
        err_holder = Some(err_cb);
    });
    let wait = JsFuture::from(promise).await;
    req.set_onsuccess(None);
    req.set_onerror(None);
    drop(ok_holder);
    drop(err_holder);
    wait.map_err(js_err)?;
    req.result().map_err(js_err)
}

struct IdbTxWatcher<'a> {
    tx: &'a web_sys::IdbTransaction,
    promise: Promise,
    _ok: Option<Closure<dyn FnMut(Event)>>,
    _err: Option<Closure<dyn FnMut(Event)>>,
    _abort: Option<Closure<dyn FnMut(Event)>>,
}

impl<'a> IdbTxWatcher<'a> {
    /// Register `oncomplete`/`onerror`/`onabort` SYNCHRONOUSLY right after enqueueing IDB
    /// requests so the transaction cannot auto-commit before the handlers are attached.
    fn attach(tx: &'a web_sys::IdbTransaction) -> Self {
        let tx_clone = tx.clone();
        let mut ok_holder: Option<Closure<dyn FnMut(Event)>> = None;
        let mut err_holder: Option<Closure<dyn FnMut(Event)>> = None;
        let mut abort_holder: Option<Closure<dyn FnMut(Event)>> = None;
        let promise = Promise::new(&mut |resolve, reject| {
            let tx_err = tx_clone.clone();
            let tx_ab = tx_clone.clone();
            let reject_ab = reject.clone();
            let ok_cb = Closure::once(move |_e: Event| {
                let _ = resolve.call0(&JsValue::NULL);
            });
            let err_cb = Closure::once(move |_e: Event| {
                let msg = tx_err
                    .error()
                    .map(|e| format!("{}: {}", e.name(), e.message()))
                    .unwrap_or_else(|| "IndexedDB transaction failed".to_string());
                let _ = reject.call1(&JsValue::NULL, &JsValue::from_str(&msg));
            });
            let abort_cb = Closure::once(move |_e: Event| {
                let msg = tx_ab
                    .error()
                    .map(|e| format!("{}: {}", e.name(), e.message()))
                    .unwrap_or_else(|| "IndexedDB transaction aborted".to_string());
                let _ = reject_ab.call1(&JsValue::NULL, &JsValue::from_str(&msg));
            });
            tx_clone.set_oncomplete(Some(ok_cb.as_ref().unchecked_ref()));
            tx_clone.set_onerror(Some(err_cb.as_ref().unchecked_ref()));
            tx_clone.set_onabort(Some(abort_cb.as_ref().unchecked_ref()));
            ok_holder = Some(ok_cb);
            err_holder = Some(err_cb);
            abort_holder = Some(abort_cb);
        });
        Self {
            tx,
            promise,
            _ok: ok_holder,
            _err: err_holder,
            _abort: abort_holder,
        }
    }

    async fn wait(self) -> Result<(), String> {
        let wait = JsFuture::from(self.promise).await;
        self.tx.set_oncomplete(None);
        self.tx.set_onerror(None);
        self.tx.set_onabort(None);
        drop(self._ok);
        drop(self._err);
        drop(self._abort);
        wait.map_err(js_err)?;
        Ok(())
    }
}

/// Persist a custom imported/procedural overlay (encoded as TokenTool PSD bytes) in browser IndexedDB.
pub async fn idb_put_custom_overlay(key: &str, name: &str, bytes: &[u8]) -> Result<(), String> {
    let db = open_custom_overlays_db().await?;
    let tx = db
        .0
        .transaction_with_str_and_mode(IDB_STORE, IdbTransactionMode::Readwrite)
        .map_err(js_err)?;
    let store = tx.object_store(IDB_STORE).map_err(js_err)?;

    let obj = Object::new();
    Reflect::set(&obj, &JsValue::from_str("key"), &JsValue::from_str(key)).map_err(js_err)?;
    Reflect::set(&obj, &JsValue::from_str("name"), &JsValue::from_str(name)).map_err(js_err)?;
    let u8_arr = Uint8Array::from(bytes);
    Reflect::set(&obj, &JsValue::from_str("bytes"), &u8_arr).map_err(js_err)?;

    let _req = store
        .put_with_key(&obj, &JsValue::from_str(key))
        .map_err(js_err)?;
    let watcher = IdbTxWatcher::attach(&tx);
    watcher.wait().await
}

/// Remove a custom overlay from browser IndexedDB by its virtual path key.
pub async fn idb_delete_custom_overlay(key: &str) -> Result<(), String> {
    let db = open_custom_overlays_db().await?;
    let tx = db
        .0
        .transaction_with_str_and_mode(IDB_STORE, IdbTransactionMode::Readwrite)
        .map_err(js_err)?;
    let store = tx.object_store(IDB_STORE).map_err(js_err)?;
    let _req = store.delete(&JsValue::from_str(key)).map_err(js_err)?;
    let watcher = IdbTxWatcher::attach(&tx);
    watcher.wait().await
}

/// Load all persisted custom overlays `(key, name, psd_bytes)` from browser IndexedDB.
pub async fn idb_list_custom_overlays() -> Result<Vec<(String, String, Vec<u8>)>, String> {
    let db = open_custom_overlays_db().await?;
    let tx = db
        .0
        .transaction_with_str_and_mode(IDB_STORE, IdbTransactionMode::Readonly)
        .map_err(js_err)?;
    let store = tx.object_store(IDB_STORE).map_err(js_err)?;
    let req = store.get_all().map_err(js_err)?;
    let all_val = await_idb_request(&req).await?;

    let arr = Array::from(&all_val);
    let mut out = Vec::with_capacity(arr.length() as usize);
    for i in 0..arr.length() {
        let item = arr.get(i);
        let key = Reflect::get(&item, &JsValue::from_str("key"))
            .ok()
            .and_then(|v| v.as_string())
            .unwrap_or_default();
        let name = Reflect::get(&item, &JsValue::from_str("name"))
            .ok()
            .and_then(|v| v.as_string())
            .unwrap_or_default();
        if key == IDB_AUTOSAVE_KEY {
            continue;
        }
        if let Ok(bytes_val) = Reflect::get(&item, &JsValue::from_str("bytes")) {
            let u8_arr = Uint8Array::new(&bytes_val);
            let bytes = u8_arr.to_vec();
            if !name.is_empty() && !bytes.is_empty() {
                out.push((key, name, bytes));
            }
        }
    }
    Ok(out)
}

/// Persist the active browser editing session (`.ttproj` bytes) in the dedicated `"drafts"` store.
pub async fn idb_put_autosave_draft(bytes: &[u8]) -> Result<(), String> {
    let db = open_custom_overlays_db().await?;
    let tx = db
        .0
        .transaction_with_str_and_mode(IDB_DRAFTS_STORE, IdbTransactionMode::Readwrite)
        .map_err(js_err)?;
    let store = tx.object_store(IDB_DRAFTS_STORE).map_err(js_err)?;
    let obj = Object::new();
    Reflect::set(&obj, &JsValue::from_str("key"), &JsValue::from_str(IDB_AUTOSAVE_KEY))
        .map_err(js_err)?;
    Reflect::set(&obj, &JsValue::from_str("bytes"), &Uint8Array::from(bytes)).map_err(js_err)?;
    let _req = store
        .put_with_key(&obj, &JsValue::from_str(IDB_AUTOSAVE_KEY))
        .map_err(js_err)?;
    let watcher = IdbTxWatcher::attach(&tx);
    watcher.wait().await
}

/// Load the last auto-saved browser editing session (`.ttproj` bytes) from IndexedDB, checking the
/// dedicated `"drafts"` store first (and migrating any legacy v1 entry transparently).
pub async fn idb_load_autosave_draft() -> Result<Option<Vec<u8>>, String> {
    let db = open_custom_overlays_db().await?;
    let tx = db
        .0
        .transaction_with_str_and_mode(IDB_DRAFTS_STORE, IdbTransactionMode::Readonly)
        .map_err(js_err)?;
    let store = tx.object_store(IDB_DRAFTS_STORE).map_err(js_err)?;
    let req = store.get(&JsValue::from_str(IDB_AUTOSAVE_KEY)).map_err(js_err)?;
    let val = await_idb_request(&req).await?;
    if !val.is_undefined() && !val.is_null() {
        if let Ok(bytes_val) = Reflect::get(&val, &JsValue::from_str("bytes")) {
            if !bytes_val.is_undefined() && !bytes_val.is_null() {
                let bytes = Uint8Array::new(&bytes_val).to_vec();
                if !bytes.is_empty() {
                    return Ok(Some(bytes));
                }
            }
        }
    }
    // Legacy v1 fallback read from `overlays` store
    let tx_old = db
        .0
        .transaction_with_str_and_mode(IDB_STORE, IdbTransactionMode::Readonly)
        .map_err(js_err)?;
    let store_old = tx_old.object_store(IDB_STORE).map_err(js_err)?;
    let req_old = store_old
        .get(&JsValue::from_str(IDB_AUTOSAVE_KEY))
        .map_err(js_err)?;
    let val_old = await_idb_request(&req_old).await?;
    if !val_old.is_undefined() && !val_old.is_null() {
        if let Ok(bytes_val) = Reflect::get(&val_old, &JsValue::from_str("bytes")) {
            if !bytes_val.is_undefined() && !bytes_val.is_null() {
                let bytes = Uint8Array::new(&bytes_val).to_vec();
                if !bytes.is_empty() {
                    return Ok(Some(bytes));
                }
            }
        }
    }
    Ok(None)
}

/// Remove the auto-saved browser editing session (from both v2 `"drafts"` and legacy `"overlays"`).
pub async fn idb_clear_autosave_draft() -> Result<(), String> {
    let db = open_custom_overlays_db().await?;
    let tx = db
        .0
        .transaction_with_str_and_mode(IDB_DRAFTS_STORE, IdbTransactionMode::Readwrite)
        .map_err(js_err)?;
    let store = tx.object_store(IDB_DRAFTS_STORE).map_err(js_err)?;
    let _req = store
        .delete(&JsValue::from_str(IDB_AUTOSAVE_KEY))
        .map_err(js_err)?;
    let watcher = IdbTxWatcher::attach(&tx);
    watcher.wait().await?;
    // Best-effort cleanup of legacy v1 key
    if let Ok(tx_old) = db
        .0
        .transaction_with_str_and_mode(IDB_STORE, IdbTransactionMode::Readwrite)
    {
        if let Ok(s_old) = tx_old.object_store(IDB_STORE) {
            if s_old.delete(&JsValue::from_str(IDB_AUTOSAVE_KEY)).is_ok() {
                let watcher_old = IdbTxWatcher::attach(&tx_old);
                let _ = watcher_old.wait().await;
            }
        }
    }
    Ok(())
}

fn get_neural_ai_bridge() -> Result<JsValue, String> {
    let window = web_sys::window().ok_or("No browser window")?;
    let bridge = Reflect::get(&window, &JsValue::from_str("TokenToolNeuralAI")).map_err(js_err)?;
    if bridge.is_undefined() || bridge.is_null() {
        return Err("TokenToolNeuralAI JS bridge unavailable".to_string());
    }
    Ok(bridge)
}

/// Check if a neural `.onnx` model is cached in browser IndexedDB (`Some(model_name)`).
pub async fn web_ai_cached_model_name() -> Option<String> {
    let bridge = get_neural_ai_bridge().ok()?;
    let func = Reflect::get(&bridge, &JsValue::from_str("hasCachedModel"))
        .ok()?
        .dyn_into::<js_sys::Function>()
        .ok()?;
    let prom = func.call0(&bridge).ok()?.dyn_into::<Promise>().ok()?;
    let val = JsFuture::from(prom).await.ok()?;
    let s = val.as_string()?;
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

/// Download a neural segmentation model (`"u2netp"` ~4.7 MB or `"rmbg14"` ~44 MB) into IndexedDB.
pub async fn web_ai_download_model(kind: &str) -> Result<(String, usize), String> {
    let bridge = get_neural_ai_bridge()?;
    let func = Reflect::get(&bridge, &JsValue::from_str("downloadModel"))
        .map_err(js_err)?
        .dyn_into::<js_sys::Function>()
        .map_err(js_err)?;
    let prom = func
        .call1(&bridge, &JsValue::from_str(kind))
        .map_err(js_err)?
        .dyn_into::<Promise>()
        .map_err(js_err)?;
    let res = JsFuture::from(prom).await.map_err(js_err)?;
    let name = Reflect::get(&res, &JsValue::from_str("name"))
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_else(|| "model.onnx".to_string());
    let size = Reflect::get(&res, &JsValue::from_str("size"))
        .ok()
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0) as usize;
    Ok((name, size))
}

/// Store a user-picked local `.onnx` model file inside browser IndexedDB for offline neural AI cutouts.
pub async fn web_ai_save_model_bytes(name: &str, bytes: &[u8]) -> Result<String, String> {
    let bridge = get_neural_ai_bridge()?;
    let func = Reflect::get(&bridge, &JsValue::from_str("saveModelBytes"))
        .map_err(js_err)?
        .dyn_into::<js_sys::Function>()
        .map_err(js_err)?;
    let u8_arr = Uint8Array::from(bytes);
    let prom = func
        .call2(&bridge, &JsValue::from_str(name), &u8_arr)
        .map_err(js_err)?
        .dyn_into::<Promise>()
        .map_err(js_err)?;
    let val = JsFuture::from(prom).await.map_err(js_err)?;
    Ok(val.as_string().unwrap_or_else(|| name.to_string()))
}

/// Run real local ONNX neural foreground segmentation in browser via `onnxruntime-web`.
/// Returns `(foreground_saliency_gray_mask, model_name)`.
pub async fn web_ai_run_neural_cutout(
    rgba: &RgbaImage,
) -> Result<(image::GrayImage, String), String> {
    let bridge = get_neural_ai_bridge()?;
    let func = Reflect::get(&bridge, &JsValue::from_str("runInference"))
        .map_err(js_err)?
        .dyn_into::<js_sys::Function>()
        .map_err(js_err)?;
    let (w, h) = rgba.dimensions();
    let u8_arr = Uint8Array::from(rgba.as_raw().as_slice());
    let prom = func
        .call3(
            &bridge,
            &u8_arr,
            &JsValue::from_f64(w as f64),
            &JsValue::from_f64(h as f64),
        )
        .map_err(js_err)?
        .dyn_into::<Promise>()
        .map_err(js_err)?;
    let res = JsFuture::from(prom).await.map_err(js_err)?;
    let ow_f = Reflect::get(&res, &JsValue::from_str("width"))
        .map_err(js_err)?
        .as_f64()
        .ok_or("Missing neural mask width")?;
    let oh_f = Reflect::get(&res, &JsValue::from_str("height"))
        .map_err(js_err)?
        .as_f64()
        .ok_or("Missing neural mask height")?;
    if !ow_f.is_finite()
        || !oh_f.is_finite()
        || ow_f < 1.0
        || oh_f < 1.0
        || ow_f > MAX_WEB_CAPTURE_DIM as f64
        || oh_f > MAX_WEB_CAPTURE_DIM as f64
    {
        return Err("Invalid neural mask dimensions returned from AI worker".to_string());
    }
    let ow = ow_f as u32;
    let oh = oh_f as u32;
    if (ow as u64).saturating_mul(oh as u64) > MAX_WEB_CAPTURE_PIXELS {
        return Err("Neural mask exceeds pixel safety limit".to_string());
    }
    let model_name = Reflect::get(&res, &JsValue::from_str("modelName"))
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_else(|| "onnx".to_string());
    let mask_val = Reflect::get(&res, &JsValue::from_str("mask")).map_err(js_err)?;
    let mask_bytes = Uint8Array::new(&mask_val).to_vec();
    if mask_bytes.len() != (ow as usize) * (oh as usize) {
        return Err("Neural mask byte length mismatch".to_string());
    }
    let gray = image::GrayImage::from_raw(ow, oh, mask_bytes)
        .ok_or_else(|| "Invalid neural mask dimensions".to_string())?;
    Ok((gray, model_name))
}
