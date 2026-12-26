use crate::icons::{AppIcon, IconAtlas};
use crate::texture_util::rgba_to_texture;
use crate::theme;
use crate::widgets;
use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, TextureHandle, Ui, Vec2};
use image::RgbaImage;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use tokentool_core::{
    compose_token_with_masks, load_overlay, run_batch_export_with_options, smart_auto_frame,
    BatchInputItem, BatchOutputTarget, LayerTransform, LoadedOverlay, OutputImageFormat,
    PortraitMasks, SmartFrameFocus, StylePreset, TokenComposition,
};
#[cfg(target_arch = "wasm32")]
use tokentool_core::{
    clean_file_name, compose_token_for_export_with_masks, compose_token_with_masks,
    decode_rgba_from_bytes, encode_image_bytes_with_options, load_overlay_from_bytes,
    smart_auto_frame, LayerTransform, LoadedOverlay, OutputImageFormat, PortraitMasks,
    SmartFrameFocus, StylePreset, TokenComposition,
};
#[cfg(not(target_arch = "wasm32"))]
use walkdir::WalkDir;

#[cfg(not(target_arch = "wasm32"))]
const MAX_FOLDER_SCAN_FILES: usize = 250;
#[cfg(not(target_arch = "wasm32"))]
const MAX_FOLDER_DECODED_BYTES: u64 = 1024 * 1024 * 1024; // 1 GiB decoded RGBA cap

#[allow(dead_code)]
pub enum BatchFactoryAction {
    EditInCreate {
        id: u64,
        name: String,
        portrait: RgbaImage,
        transform: LayerTransform,
        masks: PortraitMasks,
    },
    ApplyStylePreset(StylePreset),
    SetOverlayTint([u8; 4]),
    SendToPrint(Vec<(String, RgbaImage)>),
    OpenPdfPath(PathBuf),
    OpenPdfBytes(String, Vec<u8>),
}

struct BatchUiEntry {
    id: u64,
    name: String,
    portrait: Arc<RgbaImage>,
    transform: LayerTransform,
    masks: PortraitMasks,
    fill_frame: bool,
    preview_tex: Option<TextureHandle>,
    preview_dirty: bool,
}

#[allow(dead_code)]
enum BatchAsyncMsg {
    PickedFiles(Vec<PathBuf>),
    WebPickedFiles(Vec<(String, Vec<u8>)>),
    PickedFolder(Option<PathBuf>),
    FolderLoaded {
        items: Vec<(String, RgbaImage)>,
        skipped: usize,
        failed: usize,
    },
    PickedExportDir(Option<PathBuf>),
    PickedExportZip(Option<PathBuf>),
    ExportDone(Result<(usize, String), String>),
}

#[cfg(target_arch = "wasm32")]
struct WebZipJob {
    items: Vec<(String, Arc<RgbaImage>, LayerTransform, PortraitMasks)>,
    next_idx: usize,
    comp: TokenComposition,
    overlay: Option<LoadedOverlay>,
    background: Option<RgbaImage>,
    format: OutputImageFormat,
    quality: u8,
    jpg_matte_rgb: [u8; 3],
    unclipped_size: (u32, u32),
    zip_buf: Vec<u8>,
    used_names: std::collections::HashSet<String>,
    exported: usize,
}

#[cfg(target_arch = "wasm32")]
struct WebPrintJob {
    items: Vec<(String, Arc<RgbaImage>, LayerTransform, PortraitMasks)>,
    next_idx: usize,
    comp: TokenComposition,
    overlay: Option<LoadedOverlay>,
    background: Option<RgbaImage>,
    rendered: Vec<(String, RgbaImage)>,
}

pub struct BatchFactoryState {
    entries: Vec<BatchUiEntry>,
    next_entry_id: u64,
    pub output_format: OutputImageFormat,
    pub export_quality: u8,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub overwrite_existing: bool,
    pub default_fill: bool,
    pub status: Option<String>,
    busy: bool,
    last_frame_size: (u32, u32),
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    last_dir: Option<PathBuf>,
    #[cfg(target_arch = "wasm32")]
    web_zip_job: Option<WebZipJob>,
    #[cfg(target_arch = "wasm32")]
    web_print_job: Option<WebPrintJob>,
    rx: Receiver<BatchAsyncMsg>,
    tx: Sender<BatchAsyncMsg>,
    last_style_hash: u64,
}

impl BatchFactoryState {
    pub fn new(output_format: OutputImageFormat, last_dir: Option<PathBuf>) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            entries: Vec::new(),
            next_entry_id: 1,
            output_format,
            export_quality: 88,
            overwrite_existing: true,
            default_fill: true,
            status: None,
            busy: false,
            last_frame_size: (0, 0),
            last_dir,
            #[cfg(target_arch = "wasm32")]
            web_zip_job: None,
            #[cfg(target_arch = "wasm32")]
            web_print_job: None,
            rx,
            tx,
            last_style_hash: 0,
        }
    }

    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    pub fn clear_entries(&mut self) {
        self.entries.clear();
    }

    pub fn update_entry_by_id(
        &mut self,
        id: u64,
        tf: LayerTransform,
        masks: PortraitMasks,
    ) -> bool {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.transform = tf;
            entry.masks = masks;
            entry.preview_dirty = true;
            true
        } else {
            false
        }
    }

    pub fn pick_files_async(&mut self, ctx: &egui::Context) {
        if self.busy {
            return;
        }
        let tx = self.tx.clone();
        let ctx_c = ctx.clone();
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(async move {
            let files = tokentool_platform::pick_open_files_bytes(
                "Select Batch Portrait Images",
                "Images",
                &["png", "jpg", "jpeg", "jfif", "webp", "gif", "bmp", "tif", "tiff", "psd"],
                true,
            )
            .await;
            let _ = tx.send(BatchAsyncMsg::WebPickedFiles(files));
            ctx_c.request_repaint();
        });
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.busy = true;
            let init = self.last_dir.clone();
            std::thread::spawn(move || {
                let files = tokentool_platform::pick_open_images_multi(
                    "Select Batch Portrait Images",
                    init.as_deref(),
                );
                let _ = tx.send(BatchAsyncMsg::PickedFiles(files));
                ctx_c.request_repaint();
            });
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn pick_folder_async(&mut self, ctx: &egui::Context) {
        if self.busy {
            return;
        }
        self.busy = true;
        let init = self.last_dir.clone();
        let tx = self.tx.clone();
        let ctx_c = ctx.clone();
        std::thread::spawn(move || {
            let dir = tokentool_platform::pick_export_folder(init.as_deref());
            let _ = tx.send(BatchAsyncMsg::PickedFolder(dir));
            ctx_c.request_repaint();
        });
    }

    #[cfg(target_arch = "wasm32")]
    fn push_web_files(&mut self, files: Vec<(String, Vec<u8>)>, frame_w: u32, frame_h: u32) {
        let mut loaded = Vec::new();
        let mut failed = 0usize;
        for (fname, bytes) in files {
            let stem = std::path::Path::new(&fname)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("token")
                .to_string();
            let img_res = if fname.to_ascii_lowercase().ends_with(".psd") {
                load_overlay_from_bytes(&stem, "psd", &bytes)
                    .map(|o| o.overlay_rgba)
                    .ok()
            } else {
                decode_rgba_from_bytes(&bytes).ok()
            };
            if let Some(rgba) = img_res {
                loaded.push((stem, rgba));
            } else {
                failed += 1;
            }
        }
        let count = loaded.len();
        self.push_images(loaded, frame_w, frame_h);
        if count > 0 || failed > 0 {
            self.status = Some(if failed > 0 {
                format!("Loaded {count} image(s) into batch queue ({failed} failed).")
            } else {
                format!("Loaded {count} image(s) into batch queue.")
            });
        }
    }

    pub fn push_images(&mut self, images: Vec<(String, RgbaImage)>, frame_w: u32, frame_h: u32) {
        let fill = self.default_fill;
        if self.last_frame_size == (0, 0) {
            self.last_frame_size = (frame_w.max(1), frame_h.max(1));
        }
        for (name, portrait) in images {
            let tf = LayerTransform::fit_to_frame(
                portrait.width(),
                portrait.height(),
                frame_w,
                frame_h,
                fill,
            );
            let id = self.next_entry_id;
            self.next_entry_id = self.next_entry_id.wrapping_add(1);
            self.entries.push(BatchUiEntry {
                id,
                name,
                portrait: Arc::new(portrait),
                transform: tf,
                masks: PortraitMasks::default(),
                fill_frame: fill,
                preview_tex: None,
                preview_dirty: true,
            });
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn push_paths(&mut self, paths: Vec<PathBuf>, frame_w: u32, frame_h: u32) {
        let mut loaded = Vec::new();
        let mut failed = 0usize;
        for p in paths {
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let img_res = if ext == "psd" {
                load_overlay(&p).map(|o| o.overlay_rgba).ok()
            } else {
                tokentool_core::open_rgba_image(&p).ok()
            };
            if let Some(rgba) = img_res {
                let stem = p
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("token")
                    .to_string();
                loaded.push((stem, rgba));
            } else {
                failed += 1;
            }
        }
        let count = loaded.len();
        self.push_images(loaded, frame_w, frame_h);
        if count > 0 || failed > 0 {
            self.status = Some(if failed > 0 {
                format!("Loaded {count} image(s) into batch queue ({failed} failed).")
            } else {
                format!("Loaded {count} image(s) into batch queue.")
            });
        }
    }

    /// Docked Batch Contact Sheet + Right Shared Style & Export Inspector inside `Batch & PDF`.
    #[allow(clippy::too_many_arguments)]
    pub fn show_embedded(
        &mut self,
        ui: &mut Ui,
        icons: &mut IconAtlas,
        i18n: &tokentool_assets::I18n,
        active_comp: &TokenComposition,
        active_overlay: Option<&LoadedOverlay>,
        active_background: Option<&RgbaImage>,
        style_presets: &[StylePreset],
        jpg_matte_rgb: [u8; 3],
    ) -> Vec<BatchFactoryAction> {
        let ctx = ui.ctx().clone();
        let mut actions = Vec::new();
        let fw = active_comp.overlay_width.max(1);
        let fh = active_comp.overlay_height.max(1);

        // Rescale existing transforms proportionally when frame dimensions change
        if self.last_frame_size != (0, 0) && self.last_frame_size != (fw, fh) {
            let sx = fw as f64 / self.last_frame_size.0.max(1) as f64;
            let sy = fh as f64 / self.last_frame_size.1.max(1) as f64;
            let s = sx.max(sy);
            for e in &mut self.entries {
                e.transform.translate_x *= sx;
                e.transform.translate_y *= sy;
                e.transform.scale *= s;
                e.preview_dirty = true;
            }
        }
        self.last_frame_size = (fw, fh);

        // Detect main composition style OR overlay/background/quality changes and refresh thumbnails lazily
        let style_hash = compute_style_fingerprint(
            active_comp,
            active_overlay,
            active_background,
            self.export_quality,
        );
        if style_hash != self.last_style_hash {
            self.last_style_hash = style_hash;
            for e in &mut self.entries {
                e.preview_dirty = true;
            }
        }

        // Poll async events
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                BatchAsyncMsg::PickedFiles(files) => {
                    self.busy = false;
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        if let Some(first) = files.first().and_then(|p| p.parent()) {
                            self.last_dir = Some(first.to_path_buf());
                        }
                        self.push_paths(files, fw, fh);
                    }
                    #[cfg(target_arch = "wasm32")]
                    let _ = files;
                }
                BatchAsyncMsg::WebPickedFiles(files) => {
                    self.busy = false;
                    #[cfg(target_arch = "wasm32")]
                    self.push_web_files(files, fw, fh);
                    #[cfg(not(target_arch = "wasm32"))]
                    let _ = files;
                }
                BatchAsyncMsg::PickedFolder(dir_opt) => {
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(dir) = dir_opt {
                        self.last_dir = Some(dir.clone());
                        self.status = Some("Scanning & loading folder...".to_string());
                        let tx = self.tx.clone();
                        let ctx_c = ctx.clone();
                        std::thread::spawn(move || {
                            let mut files = Vec::new();
                            for entry in WalkDir::new(&dir)
                                .follow_links(false)
                                .max_depth(3)
                                .into_iter()
                                .filter_map(Result::ok)
                            {
                                let p = entry.path();
                                if p.is_file() && is_batch_image(p) {
                                    files.push(p.to_path_buf());
                                }
                            }
                            files.sort();
                            let mut items = Vec::new();
                            let mut skipped = 0usize;
                            let mut failed = 0usize;
                            let mut decoded_bytes = 0u64;
                            for p in files {
                                if items.len() >= MAX_FOLDER_SCAN_FILES
                                    || decoded_bytes >= MAX_FOLDER_DECODED_BYTES
                                {
                                    skipped += 1;
                                    continue;
                                }
                                let ext = p
                                    .extension()
                                    .and_then(|e| e.to_str())
                                    .unwrap_or("")
                                    .to_ascii_lowercase();
                                let img_res = if ext == "psd" {
                                    load_overlay(&p).map(|o| o.overlay_rgba).ok()
                                } else {
                                    tokentool_core::open_rgba_image(&p).ok()
                                };
                                if let Some(rgba) = img_res {
                                    let bytes = (rgba.width() as u64)
                                        .saturating_mul(rgba.height() as u64)
                                        .saturating_mul(4);
                                    if decoded_bytes.saturating_add(bytes) > MAX_FOLDER_DECODED_BYTES
                                        && !items.is_empty()
                                    {
                                        skipped += 1;
                                        continue;
                                    }
                                    decoded_bytes = decoded_bytes.saturating_add(bytes);
                                    let stem = p
                                        .file_stem()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("token")
                                        .to_string();
                                    items.push((stem, rgba));
                                } else {
                                    failed += 1;
                                }
                            }
                            let _ = tx.send(BatchAsyncMsg::FolderLoaded {
                                items,
                                skipped,
                                failed,
                            });
                            ctx_c.request_repaint();
                        });
                    } else {
                        self.busy = false;
                    }
                    #[cfg(target_arch = "wasm32")]
                    {
                        let _ = dir_opt;
                        self.busy = false;
                    }
                }
                BatchAsyncMsg::FolderLoaded {
                    items,
                    skipped,
                    failed,
                } => {
                    self.busy = false;
                    let count = items.len();
                    self.push_images(items, fw, fh);
                    let mut parts = vec![format!("Loaded {count} image(s) from folder")];
                    if skipped > 0 {
                        parts.push(format!("{skipped} skipped (limit)"));
                    }
                    if failed > 0 {
                        parts.push(format!("{failed} failed"));
                    }
                    self.status = Some(parts.join(", "));
                }
                BatchAsyncMsg::PickedExportDir(dir_opt) => {
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(dir) = dir_opt {
                        self.last_dir = Some(dir.clone());
                        self.start_export(
                            &ctx,
                            active_comp,
                            active_overlay,
                            active_background,
                            jpg_matte_rgb,
                            BatchOutputTarget::Directory(dir),
                        );
                    } else {
                        self.busy = false;
                    }
                    #[cfg(target_arch = "wasm32")]
                    {
                        let _ = dir_opt;
                        self.busy = false;
                    }
                }
                BatchAsyncMsg::PickedExportZip(zip_opt) => {
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(zip_path) = zip_opt {
                        if let Some(p) = zip_path.parent() {
                            self.last_dir = Some(p.to_path_buf());
                        }
                        self.start_export(
                            &ctx,
                            active_comp,
                            active_overlay,
                            active_background,
                            jpg_matte_rgb,
                            BatchOutputTarget::ZipArchive(zip_path),
                        );
                    } else {
                        self.busy = false;
                    }
                    #[cfg(target_arch = "wasm32")]
                    {
                        let _ = zip_opt;
                        self.busy = false;
                    }
                }
                BatchAsyncMsg::ExportDone(res) => {
                    self.busy = false;
                    self.status = Some(match res {
                        Ok((n, dest)) => format!("Exported {n} token(s) to {dest}"),
                        Err(e) => format!("Batch export failed: {e}"),
                    });
                }
            }
        }

        // Incremental WebAssembly ZIP export (2 items per frame)
        #[cfg(target_arch = "wasm32")]
        if let Some(mut job) = self.web_zip_job.take() {
            use std::io::Write;
            let batch_end = (job.next_idx + 2).min(job.items.len());
            for i in job.next_idx..batch_end {
                let (ref name, ref portrait, tf, ref masks) = job.items[i];
                let mut c = job.comp.clone();
                c.portrait_transform = tf;
                let img = compose_token_for_export_with_masks(
                    &c,
                    job.overlay.as_ref(),
                    job.background.as_ref(),
                    Some(portrait.as_ref()),
                    Some(masks),
                    job.unclipped_size,
                );
                let stem = clean_file_name(name);
                let base_stem = if stem.is_empty() { "token" } else { stem.as_str() };
                let mut candidate = format!("{base_stem}.{}", job.format.extension());
                let mut n = 2usize;
                while job.used_names.contains(&candidate.to_ascii_lowercase()) {
                    candidate = format!("{base_stem}_{n}.{}", job.format.extension());
                    n += 1;
                }
                job.used_names.insert(candidate.to_ascii_lowercase());
                if let Ok(bytes) = encode_image_bytes_with_options(
                    &img,
                    job.format,
                    job.quality,
                    job.jpg_matte_rgb,
                ) {
                    // Append raw record: encode length-prefixed into zip_buf and build ZIP on completion
                    let nb = candidate.as_bytes();
                    job.zip_buf.extend_from_slice(&(nb.len() as u32).to_le_bytes());
                    job.zip_buf.extend_from_slice(nb);
                    job.zip_buf.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
                    job.zip_buf.extend_from_slice(&bytes);
                    job.exported += 1;
                }
            }
            job.next_idx = batch_end;
            if job.next_idx >= job.items.len() {
                let mut cursor = std::io::Cursor::new(Vec::new());
                let write_res = (|| -> Result<(), String> {
                    let mut zip = zip::ZipWriter::new(&mut cursor);
                    let method = match job.format {
                        OutputImageFormat::Png
                        | OutputImageFormat::Webp
                        | OutputImageFormat::Jpg
                        | OutputImageFormat::Gif => zip::CompressionMethod::Stored,
                        OutputImageFormat::Tif => zip::CompressionMethod::Deflated,
                    };
                    let opts = zip::write::SimpleFileOptions::default().compression_method(method);
                    let mut pos = 0usize;
                    let raw = &job.zip_buf;
                    while pos + 8 <= raw.len() {
                        let nlen = u32::from_le_bytes([
                            raw[pos],
                            raw[pos + 1],
                            raw[pos + 2],
                            raw[pos + 3],
                        ]) as usize;
                        pos += 4;
                        if pos + nlen + 4 > raw.len() {
                            break;
                        }
                        let fname = String::from_utf8_lossy(&raw[pos..pos + nlen]).into_owned();
                        pos += nlen;
                        let blen = u32::from_le_bytes([
                            raw[pos],
                            raw[pos + 1],
                            raw[pos + 2],
                            raw[pos + 3],
                        ]) as usize;
                        pos += 4;
                        if pos + blen > raw.len() {
                            break;
                        }
                        let data = &raw[pos..pos + blen];
                        pos += blen;
                        zip.start_file(fname, opts).map_err(|e| e.to_string())?;
                        zip.write_all(data).map_err(|e| e.to_string())?;
                    }
                    zip.finish().map_err(|e| e.to_string())?;
                    Ok(())
                })();
                self.busy = false;
                match write_res {
                    Ok(()) => {
                        match tokentool_platform::download_bytes(
                            "tokens_batch.zip",
                            "application/zip",
                            cursor.get_ref(),
                        ) {
                            Ok(()) => {
                                self.status = Some(format!(
                                    "Downloaded {} token(s) in tokens_batch.zip",
                                    job.exported
                                ));
                            }
                            Err(e) => self.status = Some(format!("ZIP download failed: {e}")),
                        }
                    }
                    Err(e) => self.status = Some(format!("Batch ZIP failed: {e}")),
                }
            } else {
                self.status = Some(format!(
                    "Rendering batch ZIP {}/{}...",
                    job.next_idx,
                    job.items.len()
                ));
                self.web_zip_job = Some(job);
                ctx.request_repaint();
            }
        }

        // Incremental WebAssembly Send-to-Print (2 items per frame)
        #[cfg(target_arch = "wasm32")]
        if let Some(mut job) = self.web_print_job.take() {
            let batch_end = (job.next_idx + 2).min(job.items.len());
            let jfw = job.comp.overlay_width.max(1);
            let jfh = job.comp.overlay_height.max(1);
            let print_scale = if jfw.max(jfh) < 1024 {
                (1024.0 / jfw.max(jfh).max(1) as f64).min(6.0)
            } else {
                1.0
            };
            for i in job.next_idx..batch_end {
                let (ref name, ref portrait, tf, ref masks) = job.items[i];
                let mut c = job.comp.clone();
                c.portrait_transform = tf;
                if print_scale > 1.001 {
                    c.overlay_width =
                        ((c.overlay_width as f64) * print_scale).round().min(2400.0) as u32;
                    c.overlay_height =
                        ((c.overlay_height as f64) * print_scale).round().min(2400.0) as u32;
                    c.portrait_transform.translate_x *= print_scale;
                    c.portrait_transform.translate_y *= print_scale;
                    c.portrait_transform.scale *= print_scale;
                    c.background_transform.translate_x *= print_scale;
                    c.background_transform.translate_y *= print_scale;
                    c.background_transform.scale *= print_scale;
                    c.portrait_effects.blur_radius *= print_scale as f32;
                    c.overlay_tint.inner_shadow_blur *= print_scale as f32;
                    c.portrait_effects.outer_shadow_blur *= print_scale as f32;
                }
                let pw = c.overlay_width.max(64);
                let ph = c.overlay_height.max(64);
                let unclipped = if c.clip_portrait {
                    (pw, ph)
                } else {
                    ((pw * 2).min(2400), (ph * 2).min(2400))
                };
                let img = compose_token_for_export_with_masks(
                    &c,
                    job.overlay.as_ref(),
                    job.background.as_ref(),
                    Some(portrait.as_ref()),
                    Some(masks),
                    unclipped,
                );
                job.rendered.push((name.clone(), img));
            }
            job.next_idx = batch_end;
            if job.next_idx >= job.items.len() {
                self.busy = false;
                self.status = Some(format!(
                    "Sent {} token(s) to Print Sheet.",
                    job.rendered.len()
                ));
                actions.push(BatchFactoryAction::SendToPrint(job.rendered));
            } else {
                self.status = Some(format!(
                    "Preparing Print Sheet {}/{}...",
                    job.next_idx,
                    job.items.len()
                ));
                self.web_print_job = Some(job);
                ctx.request_repaint();
            }
        }

        // Render up to 3 small 112px previews per frame so contact sheet updates remain silky smooth
        let mut rendered_this_frame = 0;
        for entry in &mut self.entries {
            if entry.preview_dirty {
                let mut preview_comp = active_comp.clone();
                let scale = 112.0 / fw.max(fh) as f64;
                preview_comp.overlay_width = ((fw as f64) * scale).round().max(16.0) as u32;
                preview_comp.overlay_height = ((fh as f64) * scale).round().max(16.0) as u32;
                preview_comp.portrait_transform = entry.transform;
                preview_comp.portrait_transform.translate_x *= scale;
                preview_comp.portrait_transform.translate_y *= scale;
                preview_comp.portrait_transform.scale *= scale;
                preview_comp.background_transform.translate_x *= scale;
                preview_comp.background_transform.translate_y *= scale;
                preview_comp.background_transform.scale *= scale;
                preview_comp.portrait_effects.blur_radius *= scale as f32;
                preview_comp.overlay_tint.inner_shadow_blur *= scale as f32;

                let img = compose_token_with_masks(
                    &preview_comp,
                    active_overlay,
                    active_background,
                    Some(entry.portrait.as_ref()),
                    Some(&entry.masks),
                    (preview_comp.overlay_width, preview_comp.overlay_height),
                );
                entry.preview_tex = Some(rgba_to_texture(
                    &ctx,
                    &format!("batch_prev_{}", entry.id),
                    &img,
                ));
                entry.preview_dirty = false;
                rendered_this_frame += 1;
                if rendered_this_frame >= 3 {
                    ctx.request_repaint();
                    break;
                }
            }
        }

        // Accept dropped files directly onto Batch & PDF workspace
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if !dropped.is_empty() {
            #[cfg(target_arch = "wasm32")]
            {
                let mut web_images = Vec::new();
                for df in dropped {
                    if let Some(b) = df.bytes {
                        if df.name.to_ascii_lowercase().ends_with(".pdf") {
                            actions.push(BatchFactoryAction::OpenPdfBytes(df.name, b.to_vec()));
                        } else {
                            web_images.push((df.name, b.to_vec()));
                        }
                    }
                }
                if !web_images.is_empty() {
                    self.push_web_files(web_images, fw, fh);
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                let mut img_paths = Vec::new();
                for df in dropped {
                    if let Some(p) = df.path {
                        if p.is_file() {
                            if p.extension()
                                .and_then(|e| e.to_str())
                                .map(|e| e.eq_ignore_ascii_case("pdf"))
                                .unwrap_or(false)
                            {
                                actions.push(BatchFactoryAction::OpenPdfPath(p));
                            } else if is_batch_image(&p) {
                                img_paths.push(p);
                            }
                        }
                    }
                }
                if !img_paths.is_empty() {
                    self.push_paths(img_paths, fw, fh);
                }
            }
        }

        let total = ui.available_rect_before_wrap();
        let right_w = 282.0_f32.min(total.width() * 0.36);
        let center_w = (total.width() - right_w).max(280.0);

        let center_rect = Rect::from_min_size(total.min, Vec2::new(center_w, total.height()));
        let right_rect = Rect::from_min_size(
            Pos2::new(center_rect.right(), total.top()),
            Vec2::new(right_w, total.height()),
        );

        ui.painter().rect_filled(right_rect, 0.0, theme::BG_PANEL);
        ui.painter().line_segment(
            [right_rect.left_top(), right_rect.left_bottom()],
            Stroke::new(1.0_f32, theme::DIVIDER),
        );

        // CENTER: Live Contact Sheet
        let mut center_ui = ui.new_child(egui::UiBuilder::new().max_rect(center_rect));
        widgets::panel_header(&mut center_ui, i18n.t("LIVE BATCH CONTACT SHEET"), |ui| {
            if self.busy {
                ui.spinner();
            }
            if let Some(ref st) = self.status {
                ui.label(RichText::new(st).size(10.0).color(theme::status_color(st)));
            }
        });

        let mut remove_idx: Option<usize> = None;
        egui::Frame::NONE
            .inner_margin(egui::Margin::same(12))
            .show(&mut center_ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("batch_grid_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if self.entries.is_empty() {
                            ui.add_space(56.0);
                            ui.vertical_centered(|ui| {
                                let ico = icons.image(&ctx, AppIcon::Layers, 36.0, theme::TEXT_MUTED);
                                ui.add(ico);
                                ui.add_space(10.0);
                                ui.label(
                                    RichText::new(i18n.t("Batch Queue is Empty"))
                                        .size(13.5)
                                        .strong()
                                        .color(theme::TEXT_STRONG),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(i18n.t(
                                        "Drag & drop portraits here, click Add Files / Add Folder above, or send images from the PDF Rulebook Drawer.",
                                    ))
                                    .size(11.0)
                                    .color(theme::TEXT_DIM),
                                );
                            });
                            return;
                        }

                        let avail = ui.available_width();
                        let gap = 10.0;
                        let cols = ((avail / 156.0).floor() as usize).clamp(2, 6);
                        let card_w = ((avail - gap * (cols.saturating_sub(1) as f32)) / cols as f32)
                            .max(132.0);
                        let thumb_s = (card_w - 18.0).clamp(88.0, 136.0);

                        for chunk_start in (0..self.entries.len()).step_by(cols) {
                            let chunk_end = (chunk_start + cols).min(self.entries.len());
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                for (idx, entry) in self
                                    .entries
                                    .iter_mut()
                                    .enumerate()
                                    .take(chunk_end)
                                    .skip(chunk_start)
                                {
                                    egui::Frame::NONE
                                        .fill(theme::BG_SECTION)
                                        .stroke(Stroke::new(1.0_f32, theme::DIVIDER))
                                        .corner_radius(theme::RADIUS)
                                        .inner_margin(egui::Margin::same(8))
                                        .show(ui, |ui| {
                                            ui.set_width(card_w - 16.0);
                                            ui.vertical_centered(|ui| {
                                                let (trect, _) = ui.allocate_exact_size(
                                                    Vec2::splat(thumb_s),
                                                    Sense::hover(),
                                                );
                                                ui.painter().rect_filled(
                                                    trect,
                                                    theme::RADIUS_SM,
                                                    theme::BG_INPUT,
                                                );
                                                if let Some(ref tex) = entry.preview_tex {
                                                    ui.painter().image(
                                                        tex.id(),
                                                        trect.shrink(4.0),
                                                        Rect::from_min_max(
                                                            Pos2::ZERO,
                                                            Pos2::new(1.0, 1.0),
                                                        ),
                                                        Color32::WHITE,
                                                    );
                                                }
                                                ui.add_space(5.0);
                                                ui.add(
                                                    egui::TextEdit::singleline(&mut entry.name)
                                                        .desired_width(card_w - 20.0),
                                                );
                                                ui.add_space(4.0);
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 2.0;
                                                    if widgets::icon_button(
                                                        ui,
                                                        icons,
                                                        AppIcon::Head,
                                                        22.0,
                                                        13.0,
                                                        false,
                                                        true,
                                                        i18n.t("Smart Auto-Frame Head"),
                                                    )
                                                    .clicked()
                                                    {
                                                        entry.transform = smart_auto_frame(
                                                            entry.portrait.as_ref(),
                                                            entry.masks.erase_mask.as_ref(),
                                                            fw,
                                                            fh,
                                                            SmartFrameFocus::PortraitHead,
                                                        )
                                                        .transform;
                                                        entry.preview_dirty = true;
                                                    }
                                                    if widgets::desktop_button(
                                                        ui,
                                                        i18n.t("Fill"),
                                                        entry.fill_frame,
                                                    )
                                                    .clicked()
                                                    {
                                                        entry.fill_frame = true;
                                                        entry.transform =
                                                            LayerTransform::fit_to_frame(
                                                                entry.portrait.width(),
                                                                entry.portrait.height(),
                                                                fw,
                                                                fh,
                                                                true,
                                                            );
                                                        entry.preview_dirty = true;
                                                    }
                                                    if widgets::desktop_button(
                                                        ui,
                                                        i18n.t("Fit"),
                                                        !entry.fill_frame,
                                                    )
                                                    .clicked()
                                                    {
                                                        entry.fill_frame = false;
                                                        entry.transform =
                                                            LayerTransform::fit_to_frame(
                                                                entry.portrait.width(),
                                                                entry.portrait.height(),
                                                                fw,
                                                                fh,
                                                                false,
                                                            );
                                                        entry.preview_dirty = true;
                                                    }
                                                    if widgets::icon_button(
                                                        ui,
                                                        icons,
                                                        AppIcon::Edit,
                                                        22.0,
                                                        12.5,
                                                        false,
                                                        true,
                                                        i18n.t("Fine-tune framing in Create canvas"),
                                                    )
                                                    .clicked()
                                                    {
                                                        actions.push(
                                                            BatchFactoryAction::EditInCreate {
                                                                id: entry.id,
                                                                name: entry.name.clone(),
                                                                portrait: (*entry.portrait).clone(),
                                                                transform: entry.transform,
                                                                masks: entry.masks.clone(),
                                                            },
                                                        );
                                                    }
                                                    if widgets::icon_button(
                                                        ui,
                                                        icons,
                                                        AppIcon::Close,
                                                        22.0,
                                                        11.0,
                                                        false,
                                                        true,
                                                        i18n.t("Remove from batch"),
                                                    )
                                                    .clicked()
                                                    {
                                                        remove_idx = Some(idx);
                                                    }
                                                });
                                            });
                                        });
                                }
                            });
                            ui.add_space(gap);
                        }
                    });
            });

        if let Some(i) = remove_idx {
            self.entries.remove(i);
        }

        // RIGHT: Shared Style & Export Panel
        let mut right_ui = ui.new_child(egui::UiBuilder::new().max_rect(right_rect));
        widgets::panel_header(&mut right_ui, i18n.t("SHARED STYLE & EXPORT"), |_| {});

        egui::ScrollArea::vertical()
            .id_salt("batch_right_scroll")
            .auto_shrink([false, false])
            .show(&mut right_ui, |ui| {
                widgets::collapsible_section(
                    ui,
                    "batch_style_sec",
                    i18n.t("Live Shared Style"),
                    true,
                    |ui| {
                        let ov_name = active_overlay
                            .map(|o| o.name.as_str())
                            .unwrap_or_else(|| i18n.t("No Frame"));
                        ui.label(
                            RichText::new(if i18n.is_pt_br() {
                                format!("Moldura Ativa: {ov_name}")
                            } else {
                                format!("Active Frame: {ov_name}")
                            })
                            .size(11.0)
                            .strong()
                            .color(theme::TEXT_STRONG),
                        );
                        ui.label(
                            RichText::new(if i18n.is_pt_br() {
                                format!("Saída: {fw}x{fh} px  •  Atualiza em tempo real")
                            } else {
                                format!("Output: {fw}x{fh} px  •  All batch tokens update live")
                            })
                            .size(10.0)
                            .monospace()
                            .color(theme::TEXT_DIM),
                        );

                        if !style_presets.is_empty() {
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(i18n.t("Apply Saved Style (.ttstyle)"))
                                    .size(10.5)
                                    .color(theme::TEXT_DIM),
                            );
                            egui::ComboBox::from_id_salt("batch_style_preset_cb")
                                .selected_text(i18n.t("Choose saved style..."))
                                .width(ui.available_width())
                                .show_ui(ui, |ui| {
                                    for preset in style_presets {
                                        if ui.selectable_label(false, &preset.name).clicked() {
                                            actions.push(BatchFactoryAction::ApplyStylePreset(
                                                preset.clone(),
                                            ));
                                        }
                                    }
                                });
                        }

                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(i18n.t("Quick Faction Tint"))
                                .size(10.5)
                                .color(theme::TEXT_DIM),
                        );
                        let mut tint = active_comp.overlay_tint.tint_color;
                        if widgets::faction_swatch_grid(ui, &mut tint, i18n) {
                            actions.push(BatchFactoryAction::SetOverlayTint(tint));
                        }
                    },
                );

                widgets::collapsible_section(
                    ui,
                    "batch_framing_sec",
                    i18n.t("Batch Framing"),
                    true,
                    |ui| {
                        if ui
                            .checkbox(&mut self.default_fill, i18n.t("Auto-Fill Frame (Crop)"))
                            .changed()
                        {
                            let fill = self.default_fill;
                            for e in &mut self.entries {
                                e.fill_frame = fill;
                                e.transform = LayerTransform::fit_to_frame(
                                    e.portrait.width(),
                                    e.portrait.height(),
                                    fw,
                                    fh,
                                    fill,
                                );
                                e.preview_dirty = true;
                            }
                        }
                        ui.add_space(4.0);
                        let full_w = ui.available_width();
                        if ui
                            .add_enabled(
                                !self.entries.is_empty() && !self.busy,
                                egui::Button::new(
                                    RichText::new(i18n.t("Smart Head-Frame All"))
                                        .size(11.0)
                                        .color(theme::TEXT_STRONG),
                                )
                                .min_size(Vec2::new(full_w, 25.0))
                                .fill(theme::BG_CONTROL)
                                .stroke(Stroke::new(1.0_f32, theme::STROKE))
                                .corner_radius(theme::RADIUS),
                            )
                            .clicked()
                        {
                            for e in &mut self.entries {
                                let res = smart_auto_frame(
                                    e.portrait.as_ref(),
                                    e.masks.erase_mask.as_ref(),
                                    fw,
                                    fh,
                                    SmartFrameFocus::PortraitHead,
                                );
                                e.transform = res.transform;
                                e.preview_dirty = true;
                            }
                            self.status = Some(if i18n.is_pt_br() {
                                format!(
                                    "{} retrato(s) enquadrado(s) no rosto/ombros.",
                                    self.entries.len()
                                )
                            } else {
                                format!(
                                    "Smart-framed {} portrait(s) on head/shoulders.",
                                    self.entries.len()
                                )
                            });
                        }
                    },
                );

                widgets::collapsible_section(
                    ui,
                    "batch_export_sec",
                    i18n.t("Batch Export"),
                    true,
                    |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(i18n.t("Format"))
                                    .size(11.0)
                                    .color(theme::TEXT_DIM),
                            );
                            widgets::format_combo(ui, "batch_fmt_combo", &mut self.output_format);
                        });

                        if matches!(
                            self.output_format,
                            OutputImageFormat::Jpg | OutputImageFormat::Webp
                        ) {
                            ui.add_space(5.0);
                            let mut q_u32 = self.export_quality as u32;
                            if widgets::scrub_bar_u32(
                                ui,
                                "batch_export_quality",
                                i18n.t("Quality"),
                                &mut q_u32,
                                1..=100,
                                "%",
                            ) {
                                self.export_quality = q_u32.clamp(1, 100) as u8;
                            }
                            if self.output_format == OutputImageFormat::Webp
                                && self.export_quality >= 100
                            {
                                ui.label(
                                    RichText::new(i18n.t("100% = Lossless"))
                                        .size(9.5)
                                        .color(theme::TEXT_MUTED),
                                );
                            }
                        }

                        #[cfg(not(target_arch = "wasm32"))]
                        {
                            ui.add_space(5.0);
                            ui.checkbox(
                                &mut self.overwrite_existing,
                                i18n.t("Overwrite existing files"),
                            );
                        }

                        ui.add_space(8.0);
                        let full_w = ui.available_width();
                        let can_export = !self.entries.is_empty() && !self.busy;

                        if ui
                            .add_enabled(
                                can_export,
                                egui::Button::new(
                                    RichText::new(if crate::platform_rt::is_web() {
                                        i18n.t("Download All as ZIP")
                                    } else {
                                        i18n.t("Export All to ZIP...")
                                    })
                                    .size(11.5)
                                    .strong()
                                    .color(Color32::WHITE),
                                )
                                .min_size(Vec2::new(full_w, 28.0))
                                .fill(theme::ACCENT)
                                .stroke(Stroke::new(1.0_f32, theme::ACCENT_HOVER))
                                .corner_radius(theme::RADIUS),
                            )
                            .clicked()
                        {
                            #[cfg(target_arch = "wasm32")]
                            {
                                let mut c = active_comp.clone();
                                c.export_quality = self.export_quality;
                                let unclipped_size = if c.clip_portrait {
                                    (fw, fh)
                                } else {
                                    ((fw * 2).min(4096), (fh * 2).min(4096))
                                };
                                let items = self
                                    .entries
                                    .iter()
                                    .map(|e| {
                                        (
                                            e.name.clone(),
                                            Arc::clone(&e.portrait),
                                            e.transform,
                                            e.masks.clone(),
                                        )
                                    })
                                    .collect();
                                self.busy = true;
                                self.web_zip_job = Some(WebZipJob {
                                    items,
                                    next_idx: 0,
                                    comp: c,
                                    overlay: active_overlay.cloned(),
                                    background: active_background.cloned(),
                                    format: self.output_format,
                                    quality: self.export_quality,
                                    jpg_matte_rgb,
                                    unclipped_size,
                                    zip_buf: Vec::new(),
                                    used_names: std::collections::HashSet::new(),
                                    exported: 0,
                                });
                                ctx.request_repaint();
                            }
                            #[cfg(not(target_arch = "wasm32"))]
                            {
                                self.busy = true;
                                let init = self.last_dir.clone();
                                let tx = self.tx.clone();
                                let ctx_c = ctx.clone();
                                std::thread::spawn(move || {
                                    let z = tokentool_platform::pick_save_zip(
                                        init.as_deref(),
                                        "tokens_batch.zip",
                                    );
                                    let _ = tx.send(BatchAsyncMsg::PickedExportZip(z));
                                    ctx_c.request_repaint();
                                });
                            }
                        }

                        #[cfg(not(target_arch = "wasm32"))]
                        {
                            ui.add_space(5.0);
                            if ui
                                .add_enabled(
                                    can_export,
                                    egui::Button::new(
                                        RichText::new(i18n.t("Export All to Folder..."))
                                            .size(11.5)
                                            .color(theme::TEXT),
                                    )
                                    .min_size(Vec2::new(full_w, 26.0))
                                    .fill(theme::BG_CONTROL)
                                    .stroke(Stroke::new(1.0_f32, theme::STROKE))
                                    .corner_radius(theme::RADIUS),
                                )
                                .clicked()
                            {
                                self.busy = true;
                                let init = self.last_dir.clone();
                                let tx = self.tx.clone();
                                let ctx_c = ctx.clone();
                                std::thread::spawn(move || {
                                    let d = tokentool_platform::pick_export_folder(init.as_deref());
                                    let _ = tx.send(BatchAsyncMsg::PickedExportDir(d));
                                    ctx_c.request_repaint();
                                });
                            }
                        }

                        ui.add_space(5.0);
                        if ui
                            .add_enabled(
                                can_export,
                                egui::Button::new(
                                    RichText::new(i18n.t("Send All to Print Sheet"))
                                        .size(11.0)
                                        .color(theme::TEXT_DIM),
                                )
                                .min_size(Vec2::new(full_w, 24.0))
                                .fill(theme::BG_CONTROL)
                                .stroke(Stroke::new(1.0_f32, theme::DIVIDER))
                                .corner_radius(theme::RADIUS),
                            )
                            .clicked()
                        {
                            #[cfg(target_arch = "wasm32")]
                            {
                                let items = self
                                    .entries
                                    .iter()
                                    .map(|e| {
                                        (
                                            e.name.clone(),
                                            Arc::clone(&e.portrait),
                                            e.transform,
                                            e.masks.clone(),
                                        )
                                    })
                                    .collect();
                                self.busy = true;
                                self.web_print_job = Some(WebPrintJob {
                                    items,
                                    next_idx: 0,
                                    comp: active_comp.clone(),
                                    overlay: active_overlay.cloned(),
                                    background: active_background.cloned(),
                                    rendered: Vec::new(),
                                });
                                ctx.request_repaint();
                            }
                            #[cfg(not(target_arch = "wasm32"))]
                            {
                                let print_scale = if fw.max(fh) < 1024 {
                                    (1024.0 / fw.max(fh).max(1) as f64).min(6.0)
                                } else {
                                    1.0
                                };
                                let rendered: Vec<(String, RgbaImage)> = self
                                    .entries
                                    .iter()
                                    .map(|e| {
                                        let mut c = active_comp.clone();
                                        c.portrait_transform = e.transform;
                                        if print_scale > 1.001 {
                                            c.overlay_width = ((c.overlay_width as f64)
                                                * print_scale)
                                                .round()
                                                .min(2400.0)
                                                as u32;
                                            c.overlay_height = ((c.overlay_height as f64)
                                                * print_scale)
                                                .round()
                                                .min(2400.0)
                                                as u32;
                                            c.portrait_transform.translate_x *= print_scale;
                                            c.portrait_transform.translate_y *= print_scale;
                                            c.portrait_transform.scale *= print_scale;
                                            c.background_transform.translate_x *= print_scale;
                                            c.background_transform.translate_y *= print_scale;
                                            c.background_transform.scale *= print_scale;
                                            c.portrait_effects.blur_radius *= print_scale as f32;
                                            c.overlay_tint.inner_shadow_blur *= print_scale as f32;
                                            c.portrait_effects.outer_shadow_blur *=
                                                print_scale as f32;
                                        }
                                        let pw = c.overlay_width.max(64);
                                        let ph = c.overlay_height.max(64);
                                        let unclipped = if c.clip_portrait {
                                            (pw, ph)
                                        } else {
                                            ((pw * 2).min(2400), (ph * 2).min(2400))
                                        };
                                        let img =
                                            tokentool_core::compose_token_for_export_with_masks(
                                                &c,
                                                active_overlay,
                                                active_background,
                                                Some(e.portrait.as_ref()),
                                                Some(&e.masks),
                                                unclipped,
                                            );
                                        (e.name.clone(), img)
                                    })
                                    .collect();
                                actions.push(BatchFactoryAction::SendToPrint(rendered));
                            }
                        }
                    },
                );
            });

        actions
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn start_export(
        &mut self,
        ctx: &egui::Context,
        active_comp: &TokenComposition,
        active_overlay: Option<&LoadedOverlay>,
        active_background: Option<&RgbaImage>,
        jpg_matte_rgb: [u8; 3],
        target: BatchOutputTarget,
    ) {
        let items: Vec<BatchInputItem> = self
            .entries
            .iter()
            .map(|e| BatchInputItem {
                name: e.name.clone(),
                portrait: (*e.portrait).clone(),
                transform: e.transform,
                masks: Some(e.masks.clone()),
            })
            .collect();
        let mut comp = active_comp.clone();
        comp.export_quality = self.export_quality;
        let fw = comp.overlay_width.max(1);
        let fh = comp.overlay_height.max(1);
        let unclipped_size = if comp.clip_portrait {
            (fw, fh)
        } else {
            ((fw * 2).min(4096), (fh * 2).min(4096))
        };
        let overlay = active_overlay.cloned();
        let bg = active_background.cloned();
        let fmt = self.output_format;
        let overwrite = self.overwrite_existing;
        let dest_label = match &target {
            BatchOutputTarget::Directory(d) => d.display().to_string(),
            BatchOutputTarget::ZipArchive(z) => z.display().to_string(),
        };
        let tx = self.tx.clone();
        let ctx_c = ctx.clone();
        self.status = Some(format!("Exporting {} tokens in parallel...", items.len()));

        std::thread::spawn(move || {
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_batch_export_with_options(
                    &items,
                    &comp,
                    overlay.as_ref(),
                    bg.as_ref(),
                    fmt,
                    &target,
                    overwrite,
                    jpg_matte_rgb,
                    unclipped_size,
                )
                .map(|n| (n, dest_label))
                .map_err(|e| e.to_string())
            }))
            .unwrap_or_else(|_| Err("Unexpected error during batch export".to_string()));
            let _ = tx.send(BatchAsyncMsg::ExportDone(res));
            ctx_c.request_repaint();
        });
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn is_batch_image(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "jfif" | "webp" | "gif" | "bmp" | "tif" | "tiff" | "psd"
            )
        })
        .unwrap_or(false)
}

fn compute_style_fingerprint(
    c: &TokenComposition,
    ov: Option<&LoadedOverlay>,
    bg: Option<&RgbaImage>,
    export_quality: u8,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    export_quality.hash(&mut h);
    if let Some(b) = bg {
        (b.as_raw().as_ptr() as usize).hash(&mut h);
        b.dimensions().hash(&mut h);
    }
    c.overlay_path.hash(&mut h);
    if let Some(o) = ov {
        o.name.hash(&mut h);
        o.native_width.hash(&mut h);
        o.native_height.hash(&mut h);
        (o.overlay_rgba.as_raw().as_ptr() as usize).hash(&mut h);
    }
    c.overlay_width.hash(&mut h);
    c.overlay_height.hash(&mut h);
    c.overlay_aspect_locked.hash(&mut h);
    c.overlay_opacity.to_bits().hash(&mut h);
    c.overlay_use_as_base.hash(&mut h);
    c.clip_portrait.hash(&mut h);
    c.auto_crop_export.hash(&mut h);
    c.background_color.hash(&mut h);
    c.background_transform.translate_x.to_bits().hash(&mut h);
    c.background_transform.translate_y.to_bits().hash(&mut h);
    c.background_transform.scale.to_bits().hash(&mut h);
    c.background_transform.rotation_deg.to_bits().hash(&mut h);
    c.background_transform.flip_x.hash(&mut h);
    c.background_transform.flip_y.hash(&mut h);
    c.overlay_tint.hue_shift_deg.to_bits().hash(&mut h);
    c.overlay_tint.saturation.to_bits().hash(&mut h);
    c.overlay_tint.brightness.to_bits().hash(&mut h);
    c.overlay_tint.tint_color.hash(&mut h);
    c.overlay_tint.inner_shadow_opacity.to_bits().hash(&mut h);
    c.overlay_tint.inner_shadow_blur.to_bits().hash(&mut h);
    c.badge.enabled.hash(&mut h);
    c.badge.text.hash(&mut h);
    (c.badge.corner as u8).hash(&mut h);
    c.badge.bg_color.hash(&mut h);
    c.badge.text_color.hash(&mut h);
    c.badge.outline_color.hash(&mut h);
    c.badge.size_ratio.to_bits().hash(&mut h);
    c.portrait_effects.opacity.to_bits().hash(&mut h);
    c.portrait_effects.blur_radius.to_bits().hash(&mut h);
    c.portrait_effects.glow_level.to_bits().hash(&mut h);
    c.portrait_effects.brightness.to_bits().hash(&mut h);
    c.portrait_effects.contrast.to_bits().hash(&mut h);
    c.portrait_effects.saturation.to_bits().hash(&mut h);
    c.portrait_effects.hue_shift_deg.to_bits().hash(&mut h);
    c.portrait_effects.grayscale.hash(&mut h);
    c.portrait_effects.invert.hash(&mut h);
    c.portrait_effects.tint_color.hash(&mut h);
    c.portrait_effects.outer_shadow_opacity.to_bits().hash(&mut h);
    c.portrait_effects.outer_shadow_blur.to_bits().hash(&mut h);
    h.finish()
}
