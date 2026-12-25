pub mod print_sheet;

pub use print_sheet::{
    compute_print_layout, compute_print_layout_specs, export_printable_pdf,
    export_printable_pdf_bytes, PaperSize, PlacedPrintSlot, PrintLayoutMode, PrintLayoutPlan,
    PrintSheetConfig, PrintSheetItem, PrintSlotSpec, PHYSICAL_SIZE_PRESETS_MM,
};

use flate2::read::ZlibDecoder;
use image::{Rgba, RgbaImage};
use lopdf::{Document, Object, ObjectId, Stream};
use md5::{Digest, Md5};
#[cfg(not(target_arch = "wasm32"))]
use pdfium_render::prelude::*;
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use thiserror::Error;
use tokentool_core::{decode_rgba_from_bytes, write_image_file, OutputImageFormat};

const MAX_PDF_STREAM_BYTES: usize = 64 * 1024 * 1024;
const MAX_PDF_IMAGE_DIM: u32 = 8192;
const MAX_PDF_IMAGE_PIXELS: u64 = 32_000_000;
const MAX_PDF_IMAGES_PER_PAGE: usize = 256;

#[derive(Debug, Error)]
pub enum PdfError {
    #[error("Failed to open PDF {path}: {message}")]
    Load { path: PathBuf, message: String },
    #[error("Invalid page index {0}")]
    InvalidPage(usize),
    #[error("Render error: {0}")]
    Render(String),
    #[error("I/O or encode error: {0}")]
    Encode(String),
}

#[derive(Clone, Debug)]
pub struct ExtractedPdfImage {
    pub name: String,
    pub image: RgbaImage,
    pub raw_md5: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug)]
pub struct PageRenderResult {
    pub image: RgbaImage,
    pub used_pdfium: bool,
    pub note: Option<String>,
}

pub struct PdfDocumentHandle {
    pub path: PathBuf,
    pub pdf_name: String,
    doc: Document,
    page_ids: Vec<ObjectId>,
}

impl PdfDocumentHandle {
    pub fn open(path: &Path) -> Result<Self, PdfError> {
        let doc = Document::load(path).map_err(|e| PdfError::Load {
            path: path.to_path_buf(),
            message: e.to_string(),
        })?;
        let mut pages: Vec<(u32, ObjectId)> = doc.get_pages().into_iter().collect();
        pages.sort_by_key(|(num, _)| *num);
        let page_ids = pages.into_iter().map(|(_, id)| id).collect();
        let pdf_name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("document")
            .to_string();

        Ok(Self {
            path: path.to_path_buf(),
            pdf_name,
            doc,
            page_ids,
        })
    }

    /// Open a PDF directly from in-memory bytes (for WebAssembly & drag-and-drop buffers).
    pub fn open_bytes(name: &str, bytes: &[u8]) -> Result<Self, PdfError> {
        let doc = Document::load_mem(bytes).map_err(|e| PdfError::Load {
            path: PathBuf::from(name),
            message: e.to_string(),
        })?;
        let mut pages: Vec<(u32, ObjectId)> = doc.get_pages().into_iter().collect();
        pages.sort_by_key(|(num, _)| *num);
        let page_ids = pages.into_iter().map(|(_, id)| id).collect();
        let pdf_name = Path::new(name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("document")
            .to_string();

        Ok(Self {
            path: PathBuf::from(name),
            pdf_name,
            doc,
            page_ids,
        })
    }

    pub fn page_count(&self) -> usize {
        self.page_ids.len()
    }

    /// Try binding to a runtime `pdfium.dll` / `libpdfium` strictly next to our own executable.
    /// Never probes CWD or system PATH to prevent DLL search-order hijacking (CRIT-SEC-01).
    #[cfg(not(target_arch = "wasm32"))]
    fn try_bind_pdfium() -> Option<Pdfium> {
        let exe = std::env::current_exe().ok()?;
        let exe_dir = exe.parent()?;
        let lib_path = Pdfium::pdfium_platform_library_name_at_path(exe_dir);
        if !lib_path.is_file() {
            return None;
        }
        let canon = std::fs::canonicalize(&lib_path).ok()?;
        Pdfium::bind_to_library(canon).ok().map(Pdfium::new)
    }

    /// Render a single 0-indexed page at `dpi` (using PDFium if available, otherwise synthetic sheet).
    pub fn render_page(&self, page_index: usize, dpi: f32) -> Result<PageRenderResult, PdfError> {
        if page_index >= self.page_ids.len() {
            return Err(PdfError::InvalidPage(page_index));
        }

        #[cfg(not(target_arch = "wasm32"))]
        if let Some(pdfium) = Self::try_bind_pdfium() {
            if let Ok(document) = pdfium.load_pdf_from_file(&self.path, None) {
                if let Ok(page) = document.pages().get(page_index as u16) {
                    let scale = (dpi / 72.0).clamp(1.0, 4.0);
                    let target_w = (page.width().value * scale).round().clamp(64.0, 4096.0) as i32;
                    let cfg = PdfRenderConfig::new()
                        .set_target_width(target_w)
                        .render_form_data(true);
                    if let Ok(bitmap) = page.render_with_config(&cfg) {
                        let rgba = bitmap.as_image().to_rgba8();
                        return Ok(PageRenderResult {
                            image: rgba,
                            used_pdfium: true,
                            note: None,
                        });
                    }
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = dpi;

        // Pure-Rust fallback page sheet when pdfium.dll is not bundled (or on WebAssembly):
        // arranges extracted embedded images onto a white letter-proportioned canvas.
        let cancel = AtomicBool::new(false);
        let imgs = self.extract_page_images(page_index, &cancel)?;
        let sheet = render_fallback_page_sheet(&imgs);
        #[cfg(target_arch = "wasm32")]
        let note = Some("Showing extracted page artwork (pure-Rust browser PDF engine).".to_string());
        #[cfg(not(target_arch = "wasm32"))]
        let note = Some(
            "Full vector/text page rendering requires pdfium.dll next to tokentool.exe; showing extracted page artwork."
                .to_string(),
        );
        Ok(PageRenderResult {
            image: sheet,
            used_pdfium: false,
            note,
        })
    }

    /// Extract embedded images from both page annotations and page XObject resources (recursively).
    /// Mirrors `ExtractImagesFromPDF.class` order and semantics.
    pub fn extract_page_images(
        &self,
        page_index: usize,
        cancel: &AtomicBool,
    ) -> Result<Vec<ExtractedPdfImage>, PdfError> {
        let Some(&page_id) = self.page_ids.get(page_index) else {
            return Err(PdfError::InvalidPage(page_index));
        };
        let mut seen_ids: HashSet<ObjectId> = HashSet::new();
        let mut out: Vec<ExtractedPdfImage> = Vec::new();
        let mut counter = 0usize;

        if let Ok(page_dict) = self.doc.get_dictionary(page_id) {
            // 1. Annotation appearance streams (Down, Normal, Rollover)
            if let Ok(annots_obj) = page_dict.get(b"Annots") {
                self.walk_annotations(
                    annots_obj,
                    page_index,
                    &mut seen_ids,
                    &mut counter,
                    &mut out,
                    cancel,
                );
            }
            // 2. Page Resources -> XObjects
            if let Ok(res_obj) = page_dict.get(b"Resources") {
                self.walk_resources(
                    res_obj,
                    page_index,
                    &mut seen_ids,
                    &mut counter,
                    &mut out,
                    cancel,
                    0,
                );
            }
        }

        Ok(out)
    }

    /// Export all images across all pages with MD5 raw-stream deduplication and min-size filtering.
    pub fn save_all_images(
        &self,
        out_dir: &Path,
        format: OutputImageFormat,
        min_dimension: u32,
        cancel: &AtomicBool,
        on_progress: impl Fn(usize, usize),
    ) -> Result<usize, PdfError> {
        let total = self.page_ids.len();
        let mut seen_hashes: HashSet<String> = HashSet::new();
        let mut saved = 0usize;

        for page_idx in 0..total {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            on_progress(page_idx + 1, total);
            let images = self.extract_page_images(page_idx, cancel)?;
            for item in images {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                if !seen_hashes.insert(item.raw_md5.clone()) {
                    continue;
                }
                if item.width < min_dimension || item.height < min_dimension {
                    continue;
                }
                let filename = format!("{}.{}", item.name, format.extension());
                let path = out_dir.join(filename);
                write_image_file(&item.image, format, &path)
                    .map_err(|e| PdfError::Encode(e.to_string()))?;
                saved += 1;
            }
        }
        Ok(saved)
    }

    fn resolve_obj<'a>(&'a self, obj: &'a Object) -> Option<&'a Object> {
        match obj {
            Object::Reference(id) => self.doc.get_object(*id).ok(),
            other => Some(other),
        }
    }

    fn walk_annotations(
        &self,
        annots_obj: &Object,
        page_index: usize,
        seen: &mut HashSet<ObjectId>,
        counter: &mut usize,
        out: &mut Vec<ExtractedPdfImage>,
        cancel: &AtomicBool,
    ) {
        let Some(Object::Array(annots)) = self.resolve_obj(annots_obj) else {
            return;
        };
        for annot_ref in annots {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let Some(Object::Dictionary(annot)) = self.resolve_obj(annot_ref) else {
                continue;
            };
            let Ok(ap_obj) = annot.get(b"AP") else {
                continue;
            };
            let Some(Object::Dictionary(ap)) = self.resolve_obj(ap_obj) else {
                continue;
            };
            for key in [b"D".as_slice(), b"N".as_slice(), b"R".as_slice()] {
                if let Ok(entry) = ap.get(key) {
                    self.walk_appearance_entry(entry, page_index, seen, counter, out, cancel, 0);
                }
            }
        }
    }

    fn walk_appearance_entry(
        &self,
        entry: &Object,
        page_index: usize,
        seen: &mut HashSet<ObjectId>,
        counter: &mut usize,
        out: &mut Vec<ExtractedPdfImage>,
        cancel: &AtomicBool,
        depth: usize,
    ) {
        if depth > 8 || out.len() >= MAX_PDF_IMAGES_PER_PAGE || cancel.load(Ordering::Relaxed) {
            return;
        }
        if let Object::Reference(id) = entry {
            if !seen.insert(*id) {
                return;
            }
        }
        match self.resolve_obj(entry) {
            Some(Object::Stream(stream)) => {
                if let Ok(res) = stream.dict.get(b"Resources") {
                    self.walk_resources(res, page_index, seen, counter, out, cancel, depth + 1);
                }
            }
            Some(Object::Dictionary(sub)) => {
                for (_, val) in sub.iter() {
                    self.walk_appearance_entry(val, page_index, seen, counter, out, cancel, depth + 1);
                }
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_resources(
        &self,
        res_obj: &Object,
        page_index: usize,
        seen: &mut HashSet<ObjectId>,
        counter: &mut usize,
        out: &mut Vec<ExtractedPdfImage>,
        cancel: &AtomicBool,
        depth: usize,
    ) {
        if depth > 12 || out.len() >= MAX_PDF_IMAGES_PER_PAGE || cancel.load(Ordering::Relaxed) {
            return;
        }
        let Some(Object::Dictionary(res_dict)) = self.resolve_obj(res_obj) else {
            return;
        };
        let Ok(xobjs_obj) = res_dict.get(b"XObject") else {
            return;
        };
        let Some(Object::Dictionary(xobjs)) = self.resolve_obj(xobjs_obj) else {
            return;
        };

        // Match Java ExtractImagesFromPDF reversed traversal order
        let mut entries: Vec<(&Vec<u8>, &Object)> = xobjs.iter().collect();
        entries.reverse();

        for (_, xobj_ref) in entries {
            if out.len() >= MAX_PDF_IMAGES_PER_PAGE || cancel.load(Ordering::Relaxed) {
                return;
            }
            let obj_id = match xobj_ref {
                Object::Reference(id) => Some(*id),
                _ => None,
            };
            let Some(Object::Stream(stream)) = self.resolve_obj(xobj_ref) else {
                continue;
            };
            let subtype = stream
                .dict
                .get(b"Subtype")
                .ok()
                .and_then(|o| o.as_name().ok());

            match subtype {
                Some(b"Form") => {
                    // Mark Form XObjects visited to prevent exponential cyclic-reference DoS!
                    if let Some(id) = obj_id {
                        if !seen.insert(id) {
                            continue;
                        }
                    }
                    if let Ok(sub_res) = stream.dict.get(b"Resources") {
                        self.walk_resources(
                            sub_res,
                            page_index,
                            seen,
                            counter,
                            out,
                            cancel,
                            depth + 1,
                        );
                    }
                }
                Some(b"Image") => {
                    if let Some(id) = obj_id {
                        if !seen.insert(id) {
                            continue;
                        }
                    }
                    if let Some(rgba) = self.decode_pdf_image_stream(stream) {
                        *counter += 1;
                        let raw_md5 = hex::encode(Md5::digest(&stream.content));
                        let (w, h) = rgba.dimensions();
                        let name = format!(
                            "{} - pg {} - img {}",
                            self.pdf_name,
                            page_index + 1,
                            *counter
                        );
                        out.push(ExtractedPdfImage {
                            name,
                            image: rgba,
                            raw_md5,
                            width: w,
                            height: h,
                        });
                    }
                }
                _ => {}
            }
        }
    }

    fn decompress_stream_bounded(&self, stream: &Stream, max_bytes: usize) -> Option<Vec<u8>> {
        if stream.content.len() > MAX_PDF_STREAM_BYTES {
            return None;
        }
        let filters = self.extract_filter_names(stream);
        if filters.is_empty() {
            return if stream.content.len() <= max_bytes {
                Some(stream.content.clone())
            } else {
                None
            };
        }
        if filters.len() == 1 && filters[0] == "FlateDecode" {
            // Always verify compressed expansion stays within `max_bytes` BEFORE calling lopdf predictor!
            let probe = zlib_decompress_bounded(&stream.content, max_bytes.saturating_add(65536)).ok()?;
            if stream.dict.get(b"DecodeParms").is_err() {
                return if probe.len() <= max_bytes {
                    Some(probe)
                } else {
                    None
                };
            }
            let out = stream.decompressed_content().ok()?;
            return if out.len() <= max_bytes {
                Some(out)
            } else {
                None
            };
        }
        // Only allow bounded single-pass decompression for other filter chains
        if filters.iter().any(|f| f == "FlateDecode") {
            let _ = zlib_decompress_bounded(&stream.content, max_bytes.saturating_add(65536)).ok()?;
        }
        let out = stream.decompressed_content().ok()?;
        if out.len() <= max_bytes {
            Some(out)
        } else {
            None
        }
    }

    fn decode_pdf_image_stream(&self, stream: &Stream) -> Option<RgbaImage> {
        let filters = self.extract_filter_names(stream);

        // 1. Direct JPEG stream
        if filters.iter().any(|f| f == "DCTDecode") {
            let jpeg_bytes = if filters.len() == 1 {
                if stream.content.len() > MAX_PDF_STREAM_BYTES {
                    return None;
                }
                stream.content.clone()
            } else {
                self.decompress_stream_bounded(stream, MAX_PDF_STREAM_BYTES)?
            };
            if let Ok(mut rgba) = decode_rgba_from_bytes(&jpeg_bytes) {
                self.apply_smask_if_present(stream, &mut rgba);
                return Some(rgba);
            }
        }

        // 2. Raw / FlateDecode pixel stream
        let w_i64 = stream.dict.get(b"Width").ok()?.as_i64().ok()?;
        let h_i64 = stream.dict.get(b"Height").ok()?.as_i64().ok()?;
        if w_i64 <= 0 || h_i64 <= 0 {
            return None;
        }
        let w = w_i64 as u32;
        let h = h_i64 as u32;
        if w > MAX_PDF_IMAGE_DIM
            || h > MAX_PDF_IMAGE_DIM
            || (w as u64).saturating_mul(h as u64) > MAX_PDF_IMAGE_PIXELS
        {
            return None;
        }
        let bpc = stream
            .dict
            .get(b"BitsPerComponent")
            .ok()
            .and_then(|o| o.as_i64().ok())
            .unwrap_or(8) as u32;
        if bpc != 8 {
            return None;
        }

        let pixels = (w as usize).checked_mul(h as usize)?;
        let max_expected = pixels.checked_mul(4)?.min(MAX_PDF_STREAM_BYTES);
        let raw = if filters.iter().any(|f| f == "FlateDecode") {
            self.decompress_stream_bounded(stream, max_expected)?
        } else if filters.is_empty() {
            if stream.content.len() > max_expected {
                return None;
            }
            stream.content.clone()
        } else {
            return None;
        };
        let cs = self.detect_color_space(stream);

        let mut rgba = match cs {
            ColorSpaceKind::Rgb if raw.len() >= pixels * 3 => {
                let mut img = RgbaImage::new(w, h);
                for (i, chunk) in raw[..pixels * 3].chunks_exact(3).enumerate() {
                    img.put_pixel(
                        (i as u32) % w,
                        (i as u32) / w,
                        Rgba([chunk[0], chunk[1], chunk[2], 255]),
                    );
                }
                img
            }
            ColorSpaceKind::Gray if raw.len() >= pixels => {
                let mut img = RgbaImage::new(w, h);
                for (i, &g) in raw[..pixels].iter().enumerate() {
                    img.put_pixel((i as u32) % w, (i as u32) / w, Rgba([g, g, g, 255]));
                }
                img
            }
            ColorSpaceKind::Cmyk if raw.len() >= pixels * 4 => {
                let mut img = RgbaImage::new(w, h);
                for (i, chunk) in raw[..pixels * 4].chunks_exact(4).enumerate() {
                    let c = chunk[0] as f32 / 255.0;
                    let m = chunk[1] as f32 / 255.0;
                    let y = chunk[2] as f32 / 255.0;
                    let k = chunk[3] as f32 / 255.0;
                    let r = ((1.0 - c) * (1.0 - k) * 255.0).round().clamp(0.0, 255.0) as u8;
                    let g = ((1.0 - m) * (1.0 - k) * 255.0).round().clamp(0.0, 255.0) as u8;
                    let b = ((1.0 - y) * (1.0 - k) * 255.0).round().clamp(0.0, 255.0) as u8;
                    img.put_pixel((i as u32) % w, (i as u32) / w, Rgba([r, g, b, 255]));
                }
                img
            }
            ColorSpaceKind::Indexed(palette) if raw.len() >= pixels => {
                let mut img = RgbaImage::new(w, h);
                for (i, &idx) in raw[..pixels].iter().enumerate() {
                    let off = (idx as usize) * 3;
                    let rgb = if off + 2 < palette.len() {
                        [palette[off], palette[off + 1], palette[off + 2]]
                    } else {
                        [0, 0, 0]
                    };
                    img.put_pixel(
                        (i as u32) % w,
                        (i as u32) / w,
                        Rgba([rgb[0], rgb[1], rgb[2], 255]),
                    );
                }
                img
            }
            _ => return None,
        };

        self.apply_smask_if_present(stream, &mut rgba);
        Some(rgba)
    }

    fn apply_smask_if_present(&self, stream: &Stream, rgba: &mut RgbaImage) {
        let Ok(smask_ref) = stream.dict.get(b"SMask") else {
            return;
        };
        let Some(Object::Stream(smask_stream)) = self.resolve_obj(smask_ref) else {
            return;
        };
        let Ok(sw) = smask_stream.dict.get(b"Width").and_then(|o| o.as_i64()) else {
            return;
        };
        let Ok(sh) = smask_stream.dict.get(b"Height").and_then(|o| o.as_i64()) else {
            return;
        };
        let (rw, rh) = rgba.dimensions();
        if sw <= 0 || sh <= 0 || sw as u32 != rw || sh as u32 != rh {
            return;
        }
        let expected = (rw as usize).saturating_mul(rh as usize);
        let Some(raw_alpha) = self.decompress_stream_bounded(smask_stream, expected.max(4096)) else {
            return;
        };
        if raw_alpha.len() >= expected {
            for (i, &a) in raw_alpha[..expected].iter().enumerate() {
                let px = rgba.get_pixel_mut((i as u32) % rw, (i as u32) / rw);
                px[3] = a;
            }
        }
    }

    fn extract_filter_names(&self, stream: &Stream) -> Vec<String> {
        let Ok(f_obj) = stream.dict.get(b"Filter") else {
            return Vec::new();
        };
        match self.resolve_obj(f_obj) {
            Some(Object::Name(n)) => vec![String::from_utf8_lossy(n).into_owned()],
            Some(Object::Array(arr)) => arr
                .iter()
                .filter_map(|o| self.resolve_obj(o)?.as_name().ok())
                .map(|n| String::from_utf8_lossy(n).into_owned())
                .collect(),
            _ => Vec::new(),
        }
    }

    fn detect_color_space(&self, stream: &Stream) -> ColorSpaceKind {
        let Ok(cs_obj) = stream.dict.get(b"ColorSpace") else {
            return ColorSpaceKind::Rgb;
        };
        match self.resolve_obj(cs_obj) {
            Some(Object::Name(n)) if n.as_slice() == b"DeviceRGB" => ColorSpaceKind::Rgb,
            Some(Object::Name(n)) if n.as_slice() == b"DeviceGray" => ColorSpaceKind::Gray,
            Some(Object::Name(n)) if n.as_slice() == b"DeviceCMYK" => ColorSpaceKind::Cmyk,
            Some(Object::Array(arr)) if !arr.is_empty() => {
                match self.resolve_obj(&arr[0]).and_then(|o| o.as_name().ok()) {
                    Some(b"ICCBased") => {
                        if let Some(Object::Stream(icc)) = arr.get(1).and_then(|o| self.resolve_obj(o)) {
                            match icc.dict.get(b"N").ok().and_then(|o| o.as_i64().ok()) {
                                Some(1) => ColorSpaceKind::Gray,
                                Some(4) => ColorSpaceKind::Cmyk,
                                _ => ColorSpaceKind::Rgb,
                            }
                        } else {
                            ColorSpaceKind::Rgb
                        }
                    }
                    Some(b"Indexed") => {
                        if let Some(lookup) = arr.get(3).and_then(|o| self.resolve_obj(o)) {
                            let bytes = match lookup {
                                Object::String(s, _) => s.clone(),
                                Object::Stream(st) => self
                                    .decompress_stream_bounded(st, 65_536)
                                    .unwrap_or_default(),
                                _ => Vec::new(),
                            };
                            if !bytes.is_empty() {
                                return ColorSpaceKind::Indexed(bytes);
                            }
                        }
                        ColorSpaceKind::Rgb
                    }
                    _ => ColorSpaceKind::Rgb,
                }
            }
            _ => ColorSpaceKind::Rgb,
        }
    }
}

enum ColorSpaceKind {
    Rgb,
    Gray,
    Cmyk,
    Indexed(Vec<u8>),
}

fn zlib_decompress_bounded(data: &[u8], max_bytes: usize) -> Result<Vec<u8>, std::io::Error> {
    let mut dec = ZlibDecoder::new(data).take((max_bytes as u64).saturating_add(1));
    let mut out = Vec::new();
    dec.read_to_end(&mut out)?;
    if out.len() > max_bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "compressed stream exceeds safety limit",
        ));
    }
    Ok(out)
}

fn render_fallback_page_sheet(images: &[ExtractedPdfImage]) -> RgbaImage {
    let w = 612u32;
    let h = 792u32;
    let mut canvas = RgbaImage::from_pixel(w, h, Rgba([245, 245, 248, 255]));
    if images.is_empty() {
        return canvas;
    }
    let shown = images.len().min(8);
    let cols = if shown == 1 { 1u32 } else { 2u32 };
    let rows = ((shown as u32 + cols - 1) / cols).max(1);
    let pad = 20u32;
    let cell_w = w.saturating_sub(pad * (cols + 1)) / cols;
    let cell_h = h.saturating_sub(pad * (rows + 1)) / rows;
    if cell_w == 0 || cell_h == 0 {
        return canvas;
    }

    for (idx, item) in images.iter().take(shown).enumerate() {
        let c = (idx as u32) % cols;
        let r = (idx as u32) / cols;
        let scale = (cell_w as f64 / item.width.max(1) as f64)
            .min(cell_h as f64 / item.height.max(1) as f64)
            .min(1.0);
        let tw = ((item.width as f64) * scale).round().max(1.0) as u32;
        let th = ((item.height as f64) * scale).round().max(1.0) as u32;
        let resized = image::imageops::resize(&item.image, tw, th, image::imageops::FilterType::Triangle);
        let ox = (pad + c * (cell_w + pad) + (cell_w - tw) / 2) as i32;
        let oy = (pad + r * (cell_h + pad) + (cell_h - th) / 2) as i32;
        tokentool_core::compositor::alpha_blend_over(&mut canvas, &resized, ox, oy, 1.0);
    }
    canvas
}

#[cfg(test)]
mod web_bytes_pdf_tests {
    use super::*;
    use crate::print_sheet::{export_printable_pdf_bytes, PrintSheetConfig, PrintSheetItem};
    use image::{Rgba, RgbaImage};
    use std::sync::atomic::AtomicBool;

    #[test]
    fn export_printable_pdf_bytes_and_open_bytes_roundtrip() {
        let token = RgbaImage::from_pixel(128, 128, Rgba([40, 120, 210, 255]));
        let items = vec![PrintSheetItem {
            name: "Paladin".to_string(),
            image: token,
            size_mm: Some(25.4),
            copies: 2,
        }];
        let cfg = PrintSheetConfig::default();
        let (pages, slots, pdf_bytes) =
            export_printable_pdf_bytes(&items, &cfg).expect("export printable pdf bytes");
        assert_eq!(pages, 1);
        assert_eq!(slots, 2);
        assert!(pdf_bytes.starts_with(b"%PDF-"));

        let handle = PdfDocumentHandle::open_bytes("Sheet.pdf", &pdf_bytes)
            .expect("open pdf from bytes");
        assert_eq!(handle.page_count(), 1);
        let cancel = AtomicBool::new(false);
        let extracted = handle
            .extract_page_images(0, &cancel)
            .expect("extract embedded images");
        assert!(!extracted.is_empty());
    }
}
