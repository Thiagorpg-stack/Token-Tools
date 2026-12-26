pub mod print_sheet;

pub use print_sheet::{
    compute_print_layout, compute_print_layout_specs, export_printable_pdf,
    export_printable_pdf_bytes, is_rectangular_token, CutGuideShape, PaperSize, PlacedPrintSlot,
    PrintLayoutMode, PrintLayoutPlan, PrintSheetConfig, PrintSheetItem, PrintSlotSpec,
    PHYSICAL_SIZE_PRESETS_MM,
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
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{mpsc, Arc, OnceLock};
use thiserror::Error;
use tokentool_core::{
    clean_file_name, decode_rgba_from_bytes, safe_image_limits, write_image_file, OutputImageFormat,
};

const MAX_PDF_STREAM_BYTES: usize = 64 * 1024 * 1024;
#[cfg(not(target_arch = "wasm32"))]
const MAX_PDF_FILE_BYTES: u64 = 512 * 1024 * 1024;
#[cfg(target_arch = "wasm32")]
const MAX_PDF_FILE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_PDF_IMAGE_DIM: u32 = 8192;
const MAX_PDF_IMAGE_PIXELS: u64 = 32_000_000;
const MAX_PDF_IMAGES_PER_PAGE: usize = 256;
const MAX_PAGE_DECODED_BYTES: usize = 256 * 1024 * 1024;
const MAX_PDF_TRAVERSAL_VISITS: usize = 4096;
const MAX_PDF_FILTER_STAGES: usize = 2;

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
    #[cfg(not(target_arch = "wasm32"))]
    source_bytes: Option<Arc<Vec<u8>>>,
}

#[cfg(not(target_arch = "wasm32"))]
struct PdfiumRenderJob {
    source_bytes: Option<Arc<Vec<u8>>>,
    path: PathBuf,
    page_index: u16,
    dpi: f32,
    reply: mpsc::Sender<Option<RgbaImage>>,
}

#[cfg(not(target_arch = "wasm32"))]
static PDFIUM_WORKER: OnceLock<Option<mpsc::Sender<PdfiumRenderJob>>> = OnceLock::new();

fn sanitize_pdf_name(raw: &str) -> String {
    let cleaned = clean_file_name(raw);
    if cleaned.is_empty() {
        "document".to_string()
    } else {
        cleaned
    }
}

struct ExtractBudget {
    remaining_visits: usize,
    decoded_bytes: usize,
    skipped_unsupported: usize,
}

impl ExtractBudget {
    fn new() -> Self {
        Self {
            remaining_visits: MAX_PDF_TRAVERSAL_VISITS,
            decoded_bytes: 0,
            skipped_unsupported: 0,
        }
    }

    fn take_visit(&mut self) -> bool {
        if self.remaining_visits == 0 {
            return false;
        }
        self.remaining_visits -= 1;
        true
    }

    fn reserve_bytes(&mut self, bytes: usize) -> bool {
        match self.decoded_bytes.checked_add(bytes) {
            Some(total) if total <= MAX_PAGE_DECODED_BYTES => {
                self.decoded_bytes = total;
                true
            }
            _ => false,
        }
    }
}

impl PdfDocumentHandle {
    pub fn open(path: &Path) -> Result<Self, PdfError> {
        let meta = std::fs::metadata(path).map_err(|e| PdfError::Load {
            path: path.to_path_buf(),
            message: e.to_string(),
        })?;
        if meta.len() > MAX_PDF_FILE_BYTES {
            return Err(PdfError::Load {
                path: path.to_path_buf(),
                message: format!(
                    "PDF size {} exceeds safety limit ({MAX_PDF_FILE_BYTES} bytes)",
                    meta.len()
                ),
            });
        }
        let doc = Document::load(path).map_err(|e| PdfError::Load {
            path: path.to_path_buf(),
            message: e.to_string(),
        })?;
        let mut pages: Vec<(u32, ObjectId)> = doc.get_pages().into_iter().collect();
        pages.sort_by_key(|(num, _)| *num);
        let page_ids = pages.into_iter().map(|(_, id)| id).collect();
        let pdf_name = sanitize_pdf_name(
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("document"),
        );

        Ok(Self {
            path: path.to_path_buf(),
            pdf_name,
            doc,
            page_ids,
            #[cfg(not(target_arch = "wasm32"))]
            source_bytes: None,
        })
    }

    /// Open a PDF directly from in-memory bytes (for WebAssembly & drag-and-drop buffers).
    pub fn open_bytes(name: &str, bytes: &[u8]) -> Result<Self, PdfError> {
        if (bytes.len() as u64) > MAX_PDF_FILE_BYTES {
            return Err(PdfError::Load {
                path: PathBuf::from(name),
                message: format!(
                    "PDF size {} exceeds safety limit ({MAX_PDF_FILE_BYTES} bytes)",
                    bytes.len()
                ),
            });
        }
        let doc = Document::load_mem(bytes).map_err(|e| PdfError::Load {
            path: PathBuf::from(name),
            message: e.to_string(),
        })?;
        let mut pages: Vec<(u32, ObjectId)> = doc.get_pages().into_iter().collect();
        pages.sort_by_key(|(num, _)| *num);
        let page_ids = pages.into_iter().map(|(_, id)| id).collect();
        let pdf_name = sanitize_pdf_name(
            Path::new(name)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("document"),
        );

        Ok(Self {
            path: PathBuf::from(name),
            pdf_name,
            doc,
            page_ids,
            #[cfg(not(target_arch = "wasm32"))]
            source_bytes: Some(Arc::new(bytes.to_vec())),
        })
    }

    pub fn page_count(&self) -> usize {
        self.page_ids.len()
    }

    /// Run a single dedicated background thread owning the `Pdfium` instance so `pdfium.dll` is
    /// bound at most once strictly next to our executable and `FPDF_InitLibrary`/`DestroyLibrary`
    /// never race across threads.
    #[cfg(not(target_arch = "wasm32"))]
    fn global_pdfium_sender() -> Option<&'static mpsc::Sender<PdfiumRenderJob>> {
        PDFIUM_WORKER
            .get_or_init(|| {
                let exe = std::env::current_exe().ok()?;
                let exe_dir = exe.parent()?;
                let lib_path = Pdfium::pdfium_platform_library_name_at_path(exe_dir);
                if !lib_path.is_file() {
                    return None;
                }
                let canon = std::fs::canonicalize(&lib_path).ok()?;
                let (tx, rx) = mpsc::channel::<PdfiumRenderJob>();
                let (ready_tx, ready_rx) = mpsc::channel::<bool>();
                std::thread::Builder::new()
                    .name("tokentool-pdfium".to_string())
                    .spawn(move || {
                        let Ok(bindings) = Pdfium::bind_to_library(canon) else {
                            let _ = ready_tx.send(false);
                            return;
                        };
                        let pdfium = Pdfium::new(bindings);
                        let _ = ready_tx.send(true);
                        while let Ok(job) = rx.recv() {
                            let rendered = (|| -> Option<RgbaImage> {
                                let document = if let Some(ref bytes) = job.source_bytes {
                                    pdfium.load_pdf_from_byte_slice(bytes.as_slice(), None).ok()?
                                } else {
                                    pdfium.load_pdf_from_file(&job.path, None).ok()?
                                };
                                let page = document.pages().get(job.page_index).ok()?;
                                let scale = (job.dpi / 72.0).clamp(1.0, 4.0);
                                let target_w =
                                    (page.width().value * scale).round().clamp(64.0, 4096.0) as i32;
                                let cfg = PdfRenderConfig::new()
                                    .set_target_width(target_w)
                                    .render_form_data(true);
                                let bitmap = page.render_with_config(&cfg).ok()?;
                                Some(bitmap.as_image().to_rgba8())
                            })();
                            let _ = job.reply.send(rendered);
                        }
                    })
                    .ok()?;
                if ready_rx.recv().unwrap_or(false) {
                    Some(tx)
                } else {
                    None
                }
            })
            .as_ref()
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn try_render_with_pdfium(&self, page_index: usize, dpi: f32) -> Option<RgbaImage> {
        let page_u16 = u16::try_from(page_index).ok()?;
        let sender = Self::global_pdfium_sender()?;
        let (reply_tx, reply_rx) = mpsc::channel();
        sender
            .send(PdfiumRenderJob {
                source_bytes: self.source_bytes.clone(),
                path: self.path.clone(),
                page_index: page_u16,
                dpi,
                reply: reply_tx,
            })
            .ok()?;
        reply_rx.recv().ok().flatten()
    }

    /// Render a page AND extract its embedded artwork in one pass (avoiding double extraction when
    /// running in pure-Rust fallback or WebAssembly mode).
    /// Returns `(page_render, extracted_images, skipped_unsupported_count)`.
    pub fn load_page_render_and_images(
        &self,
        page_index: usize,
        dpi: f32,
        cancel: &AtomicBool,
    ) -> Result<(PageRenderResult, Vec<ExtractedPdfImage>, usize), PdfError> {
        if page_index >= self.page_ids.len() {
            return Err(PdfError::InvalidPage(page_index));
        }

        let (images, skipped) = self.extract_page_images_with_stats(page_index, cancel)?;

        #[cfg(not(target_arch = "wasm32"))]
        if !cancel.load(Ordering::Relaxed) {
            if let Some(rgba) = self.try_render_with_pdfium(page_index, dpi) {
                return Ok((
                    PageRenderResult {
                        image: rgba,
                        used_pdfium: true,
                        note: None,
                    },
                    images,
                    skipped,
                ));
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = dpi;

        let sheet = render_fallback_page_sheet(&images);
        let skipped_note = if skipped > 0 {
            format!(" ({skipped} unsupported image(s) skipped)")
        } else {
            String::new()
        };
        #[cfg(target_arch = "wasm32")]
        let note = Some(format!(
            "Showing extracted page artwork (pure-Rust browser PDF engine).{skipped_note}"
        ));
        #[cfg(not(target_arch = "wasm32"))]
        let note = Some(format!(
            "Full vector/text page rendering requires pdfium.dll next to tokentool.exe; showing extracted page artwork.{skipped_note}"
        ));
        Ok((
            PageRenderResult {
                image: sheet,
                used_pdfium: false,
                note,
            },
            images,
            skipped,
        ))
    }

    /// Render a single 0-indexed page at `dpi` (using PDFium if available, otherwise synthetic sheet).
    pub fn render_page(&self, page_index: usize, dpi: f32) -> Result<PageRenderResult, PdfError> {
        let cancel = AtomicBool::new(false);
        let (render, _, _) = self.load_page_render_and_images(page_index, dpi, &cancel)?;
        Ok(render)
    }

    /// Extract embedded images from both page annotations and page XObject resources (recursively),
    /// including `/Resources` inherited from ancestor `/Pages` nodes.
    pub fn extract_page_images(
        &self,
        page_index: usize,
        cancel: &AtomicBool,
    ) -> Result<Vec<ExtractedPdfImage>, PdfError> {
        let (images, _) = self.extract_page_images_with_stats(page_index, cancel)?;
        Ok(images)
    }

    /// Extract embedded images plus the count of skipped unsupported image streams (e.g. JPX/CCITT).
    pub fn extract_page_images_with_stats(
        &self,
        page_index: usize,
        cancel: &AtomicBool,
    ) -> Result<(Vec<ExtractedPdfImage>, usize), PdfError> {
        let Some(&page_id) = self.page_ids.get(page_index) else {
            return Err(PdfError::InvalidPage(page_index));
        };
        let mut seen_ids: HashSet<ObjectId> = HashSet::new();
        let mut out: Vec<ExtractedPdfImage> = Vec::new();
        let mut counter = 0usize;
        let mut budget = ExtractBudget::new();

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
                    &mut budget,
                );
            }
        }
        // 2. Page Resources -> XObjects (supports direct AND inherited inline/indirect /Resources!)
        if let Ok((Some(res_dict), _)) = self.doc.get_page_resources(page_id) {
            let res_obj = Object::Dictionary(res_dict.clone());
            self.walk_resources_owned(
                &res_obj,
                page_index,
                &mut seen_ids,
                &mut counter,
                &mut out,
                cancel,
                0,
                &mut budget,
            );
        } else if let Ok(page_dict) = self.doc.get_dictionary(page_id) {
            if let Ok(res_obj) = page_dict.get(b"Resources") {
                self.walk_resources(
                    res_obj,
                    page_index,
                    &mut seen_ids,
                    &mut counter,
                    &mut out,
                    cancel,
                    0,
                    &mut budget,
                );
            }
        }

        Ok((out, budget.skipped_unsupported))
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
                let safe_stem = {
                    let s = clean_file_name(&item.name);
                    if s.is_empty() {
                        format!("pdf_img_{}", saved + 1)
                    } else {
                        s
                    }
                };
                let filename = format!("{safe_stem}.{}", format.extension());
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

    #[allow(clippy::too_many_arguments)]
    fn walk_annotations(
        &self,
        annots_obj: &Object,
        page_index: usize,
        seen: &mut HashSet<ObjectId>,
        counter: &mut usize,
        out: &mut Vec<ExtractedPdfImage>,
        cancel: &AtomicBool,
        budget: &mut ExtractBudget,
    ) {
        let Some(Object::Array(annots)) = self.resolve_obj(annots_obj) else {
            return;
        };
        for annot_ref in annots {
            if cancel.load(Ordering::Relaxed) || !budget.take_visit() {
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
                    self.walk_appearance_entry(
                        entry,
                        page_index,
                        seen,
                        counter,
                        out,
                        cancel,
                        0,
                        budget,
                    );
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_appearance_entry(
        &self,
        entry: &Object,
        page_index: usize,
        seen: &mut HashSet<ObjectId>,
        counter: &mut usize,
        out: &mut Vec<ExtractedPdfImage>,
        cancel: &AtomicBool,
        depth: usize,
        budget: &mut ExtractBudget,
    ) {
        if depth > 8
            || out.len() >= MAX_PDF_IMAGES_PER_PAGE
            || cancel.load(Ordering::Relaxed)
            || !budget.take_visit()
        {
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
                    self.walk_resources(
                        res,
                        page_index,
                        seen,
                        counter,
                        out,
                        cancel,
                        depth + 1,
                        budget,
                    );
                }
            }
            Some(Object::Dictionary(sub)) => {
                for (_, val) in sub.iter() {
                    self.walk_appearance_entry(
                        val,
                        page_index,
                        seen,
                        counter,
                        out,
                        cancel,
                        depth + 1,
                        budget,
                    );
                }
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_resources_owned(
        &self,
        res_obj: &Object,
        page_index: usize,
        seen: &mut HashSet<ObjectId>,
        counter: &mut usize,
        out: &mut Vec<ExtractedPdfImage>,
        cancel: &AtomicBool,
        depth: usize,
        budget: &mut ExtractBudget,
    ) {
        self.walk_resources_inner(
            res_obj,
            page_index,
            seen,
            counter,
            out,
            cancel,
            depth,
            None,
            budget,
        );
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
        budget: &mut ExtractBudget,
    ) {
        self.walk_resources_inner(
            res_obj,
            page_index,
            seen,
            counter,
            out,
            cancel,
            depth,
            None,
            budget,
        );
    }

    /// Detect Adobe InDesign's single-image transparency-group soft mask pattern:
    /// `/Resources -> /ExtGState -> /GS* -> /SMask -> /G (Form) -> /Resources -> /XObject -> 1 Image`.
    fn find_single_extgstate_smask_image<'a>(&'a self, res_obj: &'a Object) -> Option<&'a Stream> {
        let Object::Dictionary(res_dict) = self.resolve_obj(res_obj)? else {
            return None;
        };
        let Object::Dictionary(ext_gs) = self.resolve_obj(res_dict.get(b"ExtGState").ok()?)? else {
            return None;
        };
        let mut found: Option<&'a Stream> = None;
        for (_, gs_ref) in ext_gs.iter() {
            let Some(Object::Dictionary(gs_dict)) = self.resolve_obj(gs_ref) else {
                continue;
            };
            let Ok(smask_obj) = gs_dict.get(b"SMask") else {
                continue;
            };
            let Some(Object::Dictionary(smask_dict)) = self.resolve_obj(smask_obj) else {
                continue;
            };
            let Ok(g_obj) = smask_dict.get(b"G") else {
                continue;
            };
            let Some(Object::Stream(g_form)) = self.resolve_obj(g_obj) else {
                continue;
            };
            let Ok(g_res) = g_form.dict.get(b"Resources") else {
                continue;
            };
            let Some(Object::Dictionary(g_res_dict)) = self.resolve_obj(g_res) else {
                continue;
            };
            let Ok(g_xobjs_obj) = g_res_dict.get(b"XObject") else {
                continue;
            };
            let Some(Object::Dictionary(g_xobjs)) = self.resolve_obj(g_xobjs_obj) else {
                continue;
            };
            let mut img_streams = Vec::new();
            for (_, x_ref) in g_xobjs.iter() {
                if let Some(Object::Stream(st)) = self.resolve_obj(x_ref) {
                    if st.dict.get(b"Subtype").ok().and_then(|o| o.as_name().ok()) == Some(b"Image")
                    {
                        img_streams.push(st);
                    }
                }
            }
            if img_streams.len() == 1 {
                if found.is_some() {
                    return None; // Ambiguous multiple soft masks in same resource dict
                }
                found = Some(img_streams[0]);
            }
        }
        found
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_resources_inner<'a>(
        &'a self,
        res_obj: &'a Object,
        page_index: usize,
        seen: &mut HashSet<ObjectId>,
        counter: &mut usize,
        out: &mut Vec<ExtractedPdfImage>,
        cancel: &AtomicBool,
        depth: usize,
        group_smask: Option<&'a Stream>,
        budget: &mut ExtractBudget,
    ) {
        if depth > 12
            || out.len() >= MAX_PDF_IMAGES_PER_PAGE
            || cancel.load(Ordering::Relaxed)
            || !budget.take_visit()
        {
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
        let entry_count = entries.len();

        for (_, xobj_ref) in entries {
            if out.len() >= MAX_PDF_IMAGES_PER_PAGE
                || cancel.load(Ordering::Relaxed)
                || !budget.take_visit()
            {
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
                        let gmask = self.find_single_extgstate_smask_image(sub_res);
                        self.walk_resources_inner(
                            sub_res,
                            page_index,
                            seen,
                            counter,
                            out,
                            cancel,
                            depth + 1,
                            gmask,
                            budget,
                        );
                    }
                }
                Some(b"Image") => {
                    if let Some(id) = obj_id {
                        if !seen.insert(id) {
                            continue;
                        }
                    }
                    match self.decode_pdf_image_stream(stream, budget) {
                        Some(mut rgba) => {
                            let mut applied_mask_bytes: Option<&[u8]> = None;
                            if let Some(gmask) = group_smask {
                                if stream.dict.get(b"SMask").is_err()
                                    && stream.dict.get(b"Mask").is_err()
                                    && entry_count == 1
                                    && self.apply_explicit_smask_stream(gmask, &mut rgba)
                                {
                                    applied_mask_bytes = Some(&gmask.content);
                                }
                            }
                            let byte_cost = rgba.as_raw().len();
                            if !budget.reserve_bytes(byte_cost) {
                                return;
                            }
                            *counter += 1;
                            let mut hasher = Md5::new();
                            hasher.update(&stream.content);
                            if let Some(mb) = applied_mask_bytes {
                                hasher.update(b"|gmask|");
                                hasher.update(mb);
                            } else if let Ok(sm_ref) = stream.dict.get(b"SMask") {
                                if let Some(Object::Stream(sm)) = self.resolve_obj(sm_ref) {
                                    hasher.update(b"|smask|");
                                    hasher.update(&sm.content);
                                }
                            } else if let Ok(m_ref) = stream.dict.get(b"Mask") {
                                if let Some(Object::Stream(ms)) = self.resolve_obj(m_ref) {
                                    hasher.update(b"|mask|");
                                    hasher.update(&ms.content);
                                }
                            }
                            let raw_md5 = hex::encode(hasher.finalize());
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
                        None => {
                            budget.skipped_unsupported += 1;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn resolve_i64(&self, dict: &lopdf::Dictionary, key: &[u8]) -> Option<i64> {
        let obj = dict.get(key).ok()?;
        self.resolve_obj(obj)?.as_i64().ok()
    }

    fn resolve_f32_array(&self, dict: &lopdf::Dictionary, key: &[u8]) -> Option<Vec<f32>> {
        let obj = dict.get(key).ok()?;
        let Object::Array(arr) = self.resolve_obj(obj)? else {
            return None;
        };
        let mut out = Vec::with_capacity(arr.len());
        for item in arr {
            match self.resolve_obj(item)? {
                Object::Real(v) => out.push(*v as f32),
                Object::Integer(v) => out.push(*v as f32),
                _ => return None,
            }
        }
        Some(out)
    }

    /// Strict stage-by-stage bounded stream decompression (max 2 stages).
    /// Blocks Flate+Flate, LZWDecode, RunLengthDecode, and ASCII85/Hex bombs.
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
        if filters.len() > MAX_PDF_FILTER_STAGES {
            return None;
        }

        // Resolve DecodeParms (array aligned with filters or single dict)
        let dp_for_stage = |idx: usize| -> Option<&lopdf::Dictionary> {
            let dp_obj = stream.dict.get(b"DecodeParms").ok()?;
            match self.resolve_obj(dp_obj)? {
                Object::Dictionary(d) => Some(d),
                Object::Array(arr) => arr
                    .get(idx)
                    .and_then(|o| self.resolve_obj(o))
                    .and_then(|o| match o {
                        Object::Dictionary(d) => Some(d),
                        _ => None,
                    }),
                _ => None,
            }
        };

        let mut current = stream.content.clone();
        for (stage_idx, fname) in filters.iter().enumerate() {
            let next = match fname.as_str() {
                "FlateDecode" | "Fl" => {
                    let stage_cap = max_bytes.saturating_add(65536).min(MAX_PDF_STREAM_BYTES);
                    let raw = zlib_decompress_bounded(&current, stage_cap).ok()?;
                    if let Some(dp) = dp_for_stage(stage_idx) {
                        apply_pdf_predictor_bounded(&raw, dp, max_bytes)?
                    } else {
                        raw
                    }
                }
                "ASCIIHexDecode" | "AHx" => ascii_hex_decode_bounded(&current, max_bytes)?,
                "ASCII85Decode" | "A85" => ascii85_decode_bounded(&current, max_bytes)?,
                "RunLengthDecode" | "RL" => run_length_decode_bounded(&current, max_bytes)?,
                // Reject LZWDecode and exotic filters that bypass per-stage bounds
                _ => return None,
            };
            if next.len() > max_bytes.saturating_add(65536) {
                return None;
            }
            current = next;
        }

        if current.len() <= max_bytes {
            Some(current)
        } else {
            None
        }
    }

    fn decode_pdf_image_stream(&self, stream: &Stream, _budget: &mut ExtractBudget) -> Option<RgbaImage> {
        let filters = self.extract_filter_names(stream);

        // 1. Direct JPEG or `[/FlateDecode /DCTDecode]` stream
        if filters.last().map(|f| f == "DCTDecode" || f == "DCT").unwrap_or(false) {
            let jpeg_bytes = if filters.len() == 1 {
                if stream.content.len() > MAX_PDF_STREAM_BYTES {
                    return None;
                }
                stream.content.clone()
            } else if filters.len() == 2 && (filters[0] == "FlateDecode" || filters[0] == "Fl") {
                zlib_decompress_bounded(&stream.content, MAX_PDF_STREAM_BYTES).ok()?
            } else {
                return None;
            };
            if let Ok(mut rgba) = decode_rgba_from_bytes(&jpeg_bytes) {
                if rgba.width() > MAX_PDF_IMAGE_DIM
                    || rgba.height() > MAX_PDF_IMAGE_DIM
                    || (rgba.width() as u64) * (rgba.height() as u64) > MAX_PDF_IMAGE_PIXELS
                {
                    return None;
                }
                self.apply_smask_if_present(stream, &mut rgba);
                return Some(rgba);
            }
            return None;
        }

        // Reject unsupported compressed image codecs explicitly (JPXDecode / CCITTFaxDecode / JBIG2Decode)
        if filters.iter().any(|f| {
            matches!(
                f.as_str(),
                "JPXDecode" | "CCITTFaxDecode" | "CCF" | "JBIG2Decode" | "LZWDecode" | "LZW"
            )
        }) {
            return None;
        }

        // 2. Raw / bounded-filter pixel stream (1/2/4/8/16-bpc)
        let w_i64 = self.resolve_i64(&stream.dict, b"Width")?;
        let h_i64 = self.resolve_i64(&stream.dict, b"Height")?;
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
        let bpc = self.resolve_i64(&stream.dict, b"BitsPerComponent").unwrap_or(8) as u32;
        if !matches!(bpc, 1 | 2 | 4 | 8 | 16) {
            return None;
        }

        let cs = self.detect_color_space(stream);
        let n_comps = cs.components();
        let row_bits = (w as usize).checked_mul(n_comps)?.checked_mul(bpc as usize)?;
        let row_bytes = row_bits.div_ceil(8);
        let expected_raw = row_bytes.checked_mul(h as usize)?;
        if expected_raw > MAX_PDF_STREAM_BYTES {
            return None;
        }
        let max_expected = expected_raw.clamp(4096, MAX_PDF_STREAM_BYTES);
        let raw = if filters.is_empty() {
            if stream.content.len() > max_expected {
                return None;
            }
            stream.content.clone()
        } else {
            self.decompress_stream_bounded(stream, max_expected)?
        };
        if raw.len() < expected_raw {
            return None;
        }

        let samples = unpack_pdf_samples(&raw, w as usize, h as usize, n_comps, bpc)?;
        let decode_arr = self.resolve_f32_array(&stream.dict, b"Decode");
        let max_sample = ((1u32 << bpc.min(16)) - 1) as f32;

        let map_sample = |s: u16, comp_idx: usize| -> f32 {
            let norm = (s as f32) / max_sample;
            if let Some(ref d) = decode_arr {
                if d.len() >= (comp_idx + 1) * 2 {
                    let d0 = d[comp_idx * 2];
                    let d1 = d[comp_idx * 2 + 1];
                    return (d0 + norm * (d1 - d0)).clamp(0.0, 1.0);
                }
            }
            norm
        };

        let mut rgba = RgbaImage::new(w, h);
        match cs {
            ColorSpaceKind::Rgb => {
                for (i, ch) in samples.as_chunks::<3>().0.iter().enumerate() {
                    let r = (map_sample(ch[0], 0) * 255.0).round() as u8;
                    let g = (map_sample(ch[1], 1) * 255.0).round() as u8;
                    let b = (map_sample(ch[2], 2) * 255.0).round() as u8;
                    rgba.put_pixel((i as u32) % w, (i as u32) / w, Rgba([r, g, b, 255]));
                }
            }
            ColorSpaceKind::Gray => {
                for (i, &g_s) in samples.iter().enumerate() {
                    let g = (map_sample(g_s, 0) * 255.0).round() as u8;
                    rgba.put_pixel((i as u32) % w, (i as u32) / w, Rgba([g, g, g, 255]));
                }
            }
            ColorSpaceKind::Cmyk => {
                for (i, ch) in samples.as_chunks::<4>().0.iter().enumerate() {
                    let c = map_sample(ch[0], 0);
                    let m = map_sample(ch[1], 1);
                    let y = map_sample(ch[2], 2);
                    let k = map_sample(ch[3], 3);
                    let r = ((1.0 - c) * (1.0 - k) * 255.0).round().clamp(0.0, 255.0) as u8;
                    let g = ((1.0 - m) * (1.0 - k) * 255.0).round().clamp(0.0, 255.0) as u8;
                    let b = ((1.0 - y) * (1.0 - k) * 255.0).round().clamp(0.0, 255.0) as u8;
                    rgba.put_pixel((i as u32) % w, (i as u32) / w, Rgba([r, g, b, 255]));
                }
            }
            ColorSpaceKind::Indexed { base, palette } => {
                for (i, &idx_s) in samples.iter().enumerate() {
                    let idx = idx_s as usize;
                    let rgb = match base {
                        IndexedBase::Rgb => {
                            let off = idx * 3;
                            if off + 2 < palette.len() {
                                [palette[off], palette[off + 1], palette[off + 2]]
                            } else {
                                [0, 0, 0]
                            }
                        }
                        IndexedBase::Gray => {
                            let g = palette.get(idx).copied().unwrap_or(0);
                            [g, g, g]
                        }
                        IndexedBase::Cmyk => {
                            let off = idx * 4;
                            if off + 3 < palette.len() {
                                let c = palette[off] as f32 / 255.0;
                                let m = palette[off + 1] as f32 / 255.0;
                                let y = palette[off + 2] as f32 / 255.0;
                                let k = palette[off + 3] as f32 / 255.0;
                                [
                                    ((1.0 - c) * (1.0 - k) * 255.0).round().clamp(0.0, 255.0) as u8,
                                    ((1.0 - m) * (1.0 - k) * 255.0).round().clamp(0.0, 255.0) as u8,
                                    ((1.0 - y) * (1.0 - k) * 255.0).round().clamp(0.0, 255.0) as u8,
                                ]
                            } else {
                                [0, 0, 0]
                            }
                        }
                    };
                    rgba.put_pixel(
                        (i as u32) % w,
                        (i as u32) / w,
                        Rgba([rgb[0], rgb[1], rgb[2], 255]),
                    );
                }
            }
        }

        self.apply_smask_if_present(stream, &mut rgba);
        Some(rgba)
    }

    fn decode_mask_stream(&self, mask_stream: &Stream) -> Option<image::GrayImage> {
        let sw_i64 = self.resolve_i64(&mask_stream.dict, b"Width")?;
        let sh_i64 = self.resolve_i64(&mask_stream.dict, b"Height")?;
        if sw_i64 <= 0 || sh_i64 <= 0 {
            return None;
        }
        let sw = sw_i64 as u32;
        let sh = sh_i64 as u32;
        if sw > MAX_PDF_IMAGE_DIM
            || sh > MAX_PDF_IMAGE_DIM
            || (sw as u64).saturating_mul(sh as u64) > MAX_PDF_IMAGE_PIXELS
        {
            return None;
        }

        let filters = self.extract_filter_names(mask_stream);
        let mut gray = if filters.last().map(|f| f == "DCTDecode" || f == "DCT").unwrap_or(false) {
            // InDesign / Acrobat PDFs frequently compress grayscale SMasks with JPEG (DCTDecode)!
            let jpeg_bytes = if filters.len() == 1 {
                if mask_stream.content.len() > MAX_PDF_STREAM_BYTES {
                    return None;
                }
                mask_stream.content.clone()
            } else if filters.len() == 2 && (filters[0] == "FlateDecode" || filters[0] == "Fl") {
                zlib_decompress_bounded(&mask_stream.content, MAX_PDF_STREAM_BYTES).ok()?
            } else {
                return None;
            };
            // Always apply explicit ImageReader limits to block declared-tiny/actual-huge JPEG bombs!
            let mut dim_reader = image::ImageReader::new(std::io::Cursor::new(&jpeg_bytes))
                .with_guessed_format()
                .ok()?;
            dim_reader.limits(safe_image_limits());
            let (jw, jh) = dim_reader.into_dimensions().ok()?;
            if jw == 0
                || jh == 0
                || jw > MAX_PDF_IMAGE_DIM
                || jh > MAX_PDF_IMAGE_DIM
                || (jw as u64).saturating_mul(jh as u64) > MAX_PDF_IMAGE_PIXELS
            {
                return None;
            }
            let mut reader = image::ImageReader::new(std::io::Cursor::new(&jpeg_bytes))
                .with_guessed_format()
                .ok()?;
            reader.limits(safe_image_limits());
            reader.decode().ok()?.to_luma8()
        } else {
            let is_image_mask = mask_stream
                .dict
                .get(b"ImageMask")
                .ok()
                .and_then(|o| self.resolve_obj(o))
                .and_then(|o| o.as_bool().ok())
                .unwrap_or(false);
            let default_bpc = if is_image_mask { 1 } else { 8 };
            let bpc = self
                .resolve_i64(&mask_stream.dict, b"BitsPerComponent")
                .unwrap_or(default_bpc) as u32;
            if !matches!(bpc, 1 | 2 | 4 | 8) {
                return None;
            }
            let row_bytes = ((sw as usize) * (bpc as usize)).div_ceil(8);
            let expected = row_bytes.checked_mul(sh as usize)?;
            let raw = self.decompress_stream_bounded(mask_stream, expected.max(4096))?;
            if raw.len() < expected {
                return None;
            }
            let mut img = image::GrayImage::new(sw, sh);
            match bpc {
                8 => {
                    for y in 0..sh {
                        let row = &raw[(y as usize) * row_bytes..];
                        for x in 0..sw {
                            img.put_pixel(x, y, image::Luma([row[x as usize]]));
                        }
                    }
                }
                4 => {
                    for y in 0..sh {
                        let row = &raw[(y as usize) * row_bytes..];
                        for x in 0..sw {
                            let byte = row[(x / 2) as usize];
                            let nib = if x % 2 == 0 { byte >> 4 } else { byte & 0x0F };
                            img.put_pixel(x, y, image::Luma([nib * 17]));
                        }
                    }
                }
                2 => {
                    for y in 0..sh {
                        let row = &raw[(y as usize) * row_bytes..];
                        for x in 0..sw {
                            let byte = row[(x / 4) as usize];
                            let shift = 6 - (x % 4) * 2;
                            let val = (byte >> shift) & 0x03;
                            img.put_pixel(x, y, image::Luma([val * 85]));
                        }
                    }
                }
                1 => {
                    for y in 0..sh {
                        let row = &raw[(y as usize) * row_bytes..];
                        for x in 0..sw {
                            let byte = row[(x / 8) as usize];
                            let bit = (byte >> (7 - (x % 8))) & 1;
                            // For ImageMask stencils, PDF default Decode is [0 1] (0=paint/opaque, 1=transparent);
                            // for explicit 1-bit SMask/Mask streams, 1=opaque, 0=transparent.
                            let a = if is_image_mask {
                                if bit == 0 { 255 } else { 0 }
                            } else if bit != 0 {
                                255
                            } else {
                                0
                            };
                            img.put_pixel(x, y, image::Luma([a]));
                        }
                    }
                }
                _ => return None,
            }
            img
        };

        // Honor PDF `/Decode [d0 d1]` polarity inversion (e.g. `[1 0]`)
        if let Some(decode) = self.resolve_f32_array(&mask_stream.dict, b"Decode") {
            if decode.len() >= 2 && decode[0] > decode[1] {
                for p in gray.pixels_mut() {
                    p[0] = 255 - p[0];
                }
            }
        }
        Some(gray)
    }

    fn apply_explicit_smask_stream(&self, smask_stream: &Stream, rgba: &mut RgbaImage) -> bool {
        let (rw, rh) = rgba.dimensions();
        let Some(mut alpha_img) = self.decode_mask_stream(smask_stream) else {
            return false;
        };
        if alpha_img.dimensions() != (rw, rh) {
            alpha_img = image::imageops::resize(
                &alpha_img,
                rw,
                rh,
                image::imageops::FilterType::Triangle,
            );
        }
        // Check for `/Matte [...]` pre-blended background color (Gray=1, RGB=3, or CMYK=4) and un-matte cleanly
        let matte_rgb: Option<[f32; 3]> =
            self.resolve_f32_array(&smask_stream.dict, b"Matte").and_then(|m| {
                if m.len() == 4 {
                    let c = m[0].clamp(0.0, 1.0);
                    let mg = m[1].clamp(0.0, 1.0);
                    let y = m[2].clamp(0.0, 1.0);
                    let k = m[3].clamp(0.0, 1.0);
                    Some([
                        (1.0 - c) * (1.0 - k),
                        (1.0 - mg) * (1.0 - k),
                        (1.0 - y) * (1.0 - k),
                    ])
                } else if m.len() >= 3 {
                    Some([
                        m[0].clamp(0.0, 1.0),
                        m[1].clamp(0.0, 1.0),
                        m[2].clamp(0.0, 1.0),
                    ])
                } else if m.len() == 1 {
                    let g = m[0].clamp(0.0, 1.0);
                    Some([g, g, g])
                } else {
                    None
                }
            });

        for (px, a_px) in rgba.pixels_mut().zip(alpha_img.pixels()) {
            let a = a_px[0];
            px[3] = a;
            if let Some(m) = matte_rgb {
                if a == 0 {
                    px[0] = 0;
                    px[1] = 0;
                    px[2] = 0;
                } else if a < 255 {
                    let af = a as f32 / 255.0;
                    for c in 0..3 {
                        let cf = px[c] as f32 / 255.0;
                        let unmatted = ((cf - m[c] * (1.0 - af)) / af).clamp(0.0, 1.0);
                        px[c] = (unmatted * 255.0).round() as u8;
                    }
                }
            }
        }
        true
    }

    fn apply_smask_if_present(&self, stream: &Stream, rgba: &mut RgbaImage) {
        let (rw, rh) = rgba.dimensions();

        // 1. Soft Mask (`/SMask`): supports FlateDecode, DCTDecode (JPEG), 1/2/4/8 bpc,
        //    independent resolution scaling, `/Decode` inversion, and `/Matte` un-premultiplication.
        if let Ok(smask_ref) = stream.dict.get(b"SMask") {
            if let Some(Object::Stream(smask_stream)) = self.resolve_obj(smask_ref) {
                if self.apply_explicit_smask_stream(smask_stream, rgba) {
                    return;
                }
            }
        }

        // 2. Explicit `/Mask` (either a 1-bit/8-bit mask Image XObject or Color-Key array `[min max ...]`)
        if let Ok(mask_ref) = stream.dict.get(b"Mask") {
            match self.resolve_obj(mask_ref) {
                Some(Object::Stream(mask_stream)) => {
                    if let Some(mut alpha_img) = self.decode_mask_stream(mask_stream) {
                        if alpha_img.dimensions() != (rw, rh) {
                            alpha_img = image::imageops::resize(
                                &alpha_img,
                                rw,
                                rh,
                                image::imageops::FilterType::Nearest,
                            );
                        }
                        for (px, a_px) in rgba.pixels_mut().zip(alpha_img.pixels()) {
                            px[3] = a_px[0];
                        }
                    }
                }
                Some(Object::Array(arr)) if arr.len() >= 6 => {
                    let vals: Option<Vec<i64>> = arr
                        .iter()
                        .take(6)
                        .map(|o| self.resolve_obj(o)?.as_i64().ok())
                        .collect();
                    if let Some(v) = vals {
                        let (r0, r1) = (v[0].clamp(0, 255) as u8, v[1].clamp(0, 255) as u8);
                        let (g0, g1) = (v[2].clamp(0, 255) as u8, v[3].clamp(0, 255) as u8);
                        let (b0, b1) = (v[4].clamp(0, 255) as u8, v[5].clamp(0, 255) as u8);
                        for px in rgba.pixels_mut() {
                            if px[0] >= r0
                                && px[0] <= r1
                                && px[1] >= g0
                                && px[1] <= g1
                                && px[2] >= b0
                                && px[2] <= b1
                            {
                                px[3] = 0;
                            }
                        }
                    }
                }
                _ => {}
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
        self.parse_color_space_obj(cs_obj)
    }

    fn parse_color_space_obj(&self, cs_obj: &Object) -> ColorSpaceKind {
        match self.resolve_obj(cs_obj) {
            Some(Object::Name(n)) if n.as_slice() == b"DeviceRGB" => ColorSpaceKind::Rgb,
            Some(Object::Name(n)) if n.as_slice() == b"DeviceGray" => ColorSpaceKind::Gray,
            Some(Object::Name(n)) if n.as_slice() == b"DeviceCMYK" => ColorSpaceKind::Cmyk,
            Some(Object::Array(arr)) if !arr.is_empty() => {
                match self.resolve_obj(&arr[0]).and_then(|o| o.as_name().ok()) {
                    Some(b"CalGray") => ColorSpaceKind::Gray,
                    Some(b"CalRGB") => ColorSpaceKind::Rgb,
                    Some(b"Separation") | Some(b"DeviceN") => {
                        if let Some(alt) = arr.get(2) {
                            self.parse_color_space_obj(alt)
                        } else {
                            ColorSpaceKind::Gray
                        }
                    }
                    Some(b"ICCBased") => {
                        if let Some(Object::Stream(icc)) =
                            arr.get(1).and_then(|o| self.resolve_obj(o))
                        {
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
                        let base = match arr.get(1).map(|o| self.parse_color_space_obj(o)) {
                            Some(ColorSpaceKind::Gray) => IndexedBase::Gray,
                            Some(ColorSpaceKind::Cmyk) => IndexedBase::Cmyk,
                            _ => IndexedBase::Rgb,
                        };
                        if let Some(lookup) = arr.get(3).and_then(|o| self.resolve_obj(o)) {
                            let bytes = match lookup {
                                Object::String(s, _) => s.clone(),
                                Object::Stream(st) => self
                                    .decompress_stream_bounded(st, 65_536)
                                    .unwrap_or_default(),
                                _ => Vec::new(),
                            };
                            if !bytes.is_empty() {
                                return ColorSpaceKind::Indexed { base, palette: bytes };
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

enum IndexedBase {
    Rgb,
    Gray,
    Cmyk,
}

enum ColorSpaceKind {
    Rgb,
    Gray,
    Cmyk,
    Indexed { base: IndexedBase, palette: Vec<u8> },
}

impl ColorSpaceKind {
    fn components(&self) -> usize {
        match self {
            ColorSpaceKind::Rgb => 3,
            ColorSpaceKind::Gray => 1,
            ColorSpaceKind::Cmyk => 4,
            ColorSpaceKind::Indexed { .. } => 1,
        }
    }
}

fn unpack_pdf_samples(
    raw: &[u8],
    w: usize,
    h: usize,
    n_comps: usize,
    bpc: u32,
) -> Option<Vec<u16>> {
    let total_samples = w.checked_mul(h)?.checked_mul(n_comps)?;
    let row_bits = w.checked_mul(n_comps)?.checked_mul(bpc as usize)?;
    let row_bytes = row_bits.div_ceil(8);
    if raw.len() < row_bytes.checked_mul(h)? {
        return None;
    }
    let mut out = Vec::with_capacity(total_samples);
    match bpc {
        8 => {
            let row_samples = w * n_comps;
            for y in 0..h {
                let row = &raw[y * row_bytes..];
                for &b in &row[..row_samples] {
                    out.push(b as u16);
                }
            }
        }
        16 => {
            for y in 0..h {
                let row = &raw[y * row_bytes..];
                for x in 0..(w * n_comps) {
                    let hi = row[x * 2] as u16;
                    let lo = row[x * 2 + 1] as u16;
                    out.push((hi << 8) | lo);
                }
            }
        }
        4 => {
            for y in 0..h {
                let row = &raw[y * row_bytes..];
                for x in 0..(w * n_comps) {
                    let b = row[x / 2];
                    let v = if x % 2 == 0 { b >> 4 } else { b & 0x0F };
                    out.push(v as u16);
                }
            }
        }
        2 => {
            for y in 0..h {
                let row = &raw[y * row_bytes..];
                for x in 0..(w * n_comps) {
                    let b = row[x / 4];
                    let shift = 6 - (x % 4) * 2;
                    out.push(((b >> shift) & 0x03) as u16);
                }
            }
        }
        1 => {
            for y in 0..h {
                let row = &raw[y * row_bytes..];
                for x in 0..(w * n_comps) {
                    let b = row[x / 8];
                    let bit = (b >> (7 - (x % 8))) & 1;
                    out.push(bit as u16);
                }
            }
        }
        _ => return None,
    }
    Some(out)
}

fn ascii_hex_decode_bounded(data: &[u8], max_bytes: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut high: Option<u8> = None;
    for &b in data {
        if b == b'>' {
            break;
        }
        if matches!(b, b' ' | b'\t' | b'\r' | b'\n' | 0x0C | 0x00) {
            continue;
        }
        let nib = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            _ => return None,
        };
        if let Some(h) = high.take() {
            if out.len() >= max_bytes {
                return None;
            }
            out.push((h << 4) | nib);
        } else {
            high = Some(nib);
        }
    }
    if let Some(h) = high {
        if out.len() >= max_bytes {
            return None;
        }
        out.push(h << 4);
    }
    Some(out)
}

fn ascii85_decode_bounded(data: &[u8], max_bytes: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut group = [0u8; 5];
    let mut count = 0usize;
    let mut i = 0usize;
    while i < data.len() {
        let b = data[i];
        i += 1;
        if matches!(b, b' ' | b'\t' | b'\r' | b'\n' | 0x0C | 0x00) {
            continue;
        }
        if b == b'~' {
            break;
        }
        if b == b'z' {
            if count != 0 || out.len().saturating_add(4) > max_bytes {
                return None;
            }
            out.extend_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        if !(b'!'..=b'u').contains(&b) {
            return None;
        }
        group[count] = b - b'!';
        count += 1;
        if count == 5 {
            let mut val = 0u64;
            for &g in &group {
                val = val * 85 + g as u64;
            }
            if val > u32::MAX as u64 || out.len().saturating_add(4) > max_bytes {
                return None;
            }
            out.extend_from_slice(&(val as u32).to_be_bytes());
            count = 0;
        }
    }
    if count >= 2 {
        for g in group.iter_mut().skip(count) {
            *g = 84;
        }
        let mut val = 0u64;
        for &g in &group {
            val = val * 85 + g as u64;
        }
        let emit = count - 1;
        if out.len().saturating_add(emit) > max_bytes {
            return None;
        }
        let bytes = (val.min(u32::MAX as u64) as u32).to_be_bytes();
        out.extend_from_slice(&bytes[..emit]);
    } else if count == 1 {
        return None;
    }
    Some(out)
}

fn run_length_decode_bounded(data: &[u8], max_bytes: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < data.len() {
        let len = data[i];
        i += 1;
        if len == 128 {
            break;
        }
        if len < 128 {
            let n = (len as usize) + 1;
            let end = i.checked_add(n)?;
            if end > data.len() || out.len().saturating_add(n) > max_bytes {
                return None;
            }
            out.extend_from_slice(&data[i..end]);
            i = end;
        } else {
            let n = 257usize - (len as usize);
            let val = *data.get(i)?;
            i += 1;
            if out.len().saturating_add(n) > max_bytes {
                return None;
            }
            out.resize(out.len() + n, val);
        }
    }
    Some(out)
}

fn apply_pdf_predictor_bounded(
    raw: &[u8],
    dp: &lopdf::Dictionary,
    max_bytes: usize,
) -> Option<Vec<u8>> {
    let predictor = dp.get(b"Predictor").ok().and_then(|o| o.as_i64().ok()).unwrap_or(1);
    if predictor <= 1 {
        return if raw.len() <= max_bytes {
            Some(raw.to_vec())
        } else {
            None
        };
    }
    let colors = dp.get(b"Colors").ok().and_then(|o| o.as_i64().ok()).unwrap_or(1).clamp(1, 16) as usize;
    let bpc = dp.get(b"BitsPerComponent").ok().and_then(|o| o.as_i64().ok()).unwrap_or(8).clamp(1, 16) as usize;
    let columns = dp.get(b"Columns").ok().and_then(|o| o.as_i64().ok()).unwrap_or(1).max(1) as usize;
    let bpp = (colors.checked_mul(bpc)?).div_ceil(8).max(1);
    let row_len = (columns.checked_mul(colors)?.checked_mul(bpc)?).div_ceil(8);
    if row_len == 0 || row_len > max_bytes {
        return None;
    }

    if predictor == 2 {
        // TIFF Predictor 2 (horizontal differencing)
        let mut out = raw.to_vec();
        if out.len() > max_bytes {
            return None;
        }
        if bpc == 8 {
            for row in out.chunks_mut(row_len) {
                for i in bpp..row.len() {
                    row[i] = row[i].wrapping_add(row[i - bpp]);
                }
            }
        }
        return Some(out);
    }

    if (10..=15).contains(&predictor) {
        let stride = row_len.checked_add(1)?;
        let rows = raw.len() / stride;
        let total = rows.checked_mul(row_len)?;
        if total > max_bytes {
            return None;
        }
        let mut out = vec![0u8; total];
        for r in 0..rows {
            let src = &raw[r * stride..r * stride + stride];
            let filter = src[0];
            let dst_start = r * row_len;
            let prev_start = dst_start.saturating_sub(row_len);
            for c in 0..row_len {
                let x = src[1 + c];
                let a = if c >= bpp { out[dst_start + c - bpp] } else { 0 };
                let b = if r > 0 { out[prev_start + c] } else { 0 };
                let cc = if r > 0 && c >= bpp {
                    out[prev_start + c - bpp]
                } else {
                    0
                };
                out[dst_start + c] = match filter {
                    0 => x,
                    1 => x.wrapping_add(a),
                    2 => x.wrapping_add(b),
                    3 => x.wrapping_add(((a as u16 + b as u16) / 2) as u8),
                    4 => {
                        let p = a as i32 + b as i32 - cc as i32;
                        let pa = (p - a as i32).abs();
                        let pb = (p - b as i32).abs();
                        let pc = (p - cc as i32).abs();
                        let pr = if pa <= pb && pa <= pc {
                            a
                        } else if pb <= pc {
                            b
                        } else {
                            cc
                        };
                        x.wrapping_add(pr)
                    }
                    _ => return None,
                };
            }
        }
        return Some(out);
    }

    None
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
    let extra = images.len().saturating_sub(shown);
    let cols = if shown == 1 { 1u32 } else { 2u32 };
    let rows = (shown as u32).div_ceil(cols).max(1);
    let pad = 20u32;
    let bottom_reserve = if extra > 0 { 26u32 } else { 0u32 };
    let cell_w = w.saturating_sub(pad * (cols + 1)) / cols;
    let cell_h = h.saturating_sub(pad * (rows + 1) + bottom_reserve) / rows;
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
    if extra > 0 {
        // Draw a subtle bottom indicator bar showing there are "+N more" images in the panel
        let bar_y0 = h.saturating_sub(24);
        for y in bar_y0..h.saturating_sub(4) {
            for x in 20..w.saturating_sub(20) {
                canvas.put_pixel(x, y, Rgba([40, 48, 62, 235]));
            }
        }
        let label = format!("+{extra} more");
        let mut badge_comp = tokentool_core::TokenComposition::default();
        badge_comp.badge.text = label;
        badge_comp.badge.corner = tokentool_core::BadgeCorner::BottomCenter;
        badge_comp.badge.size_ratio = 0.04;
        tokentool_core::badge::draw_token_badge(&mut canvas, &badge_comp.badge);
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

    #[test]
    fn jpeg_smask_downsampled_and_1bit_mask_extract_transparent() {
        use image::{GrayImage, Luma, Rgb, RgbImage};
        use lopdf::{dictionary, Document, Object, Stream};
        use std::io::Cursor;

        // Build a 64x64 JPEG RGB image with black corners and red center
        let mut rgb = RgbImage::from_pixel(64, 64, Rgb([0, 0, 0]));
        for y in 16..48 {
            for x in 16..48 {
                rgb.put_pixel(x, y, Rgb([220, 40, 40]));
            }
        }
        let mut main_jpg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut main_jpg, 95)
            .encode(rgb.as_raw(), 64, 64, image::ExtendedColorType::Rgb8)
            .unwrap();

        // Build a 32x32 (downsampled!) JPEG grayscale SMask: 0 outside, 255 in center
        let mut smask_gray = GrayImage::from_pixel(32, 32, Luma([0]));
        for y in 8..24 {
            for x in 8..24 {
                smask_gray.put_pixel(x, y, Luma([255]));
            }
        }
        let mut smask_jpg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut smask_jpg, 95)
            .encode(smask_gray.as_raw(), 32, 32, image::ExtendedColorType::L8)
            .unwrap();

        let mut doc = Document::with_version("1.5");
        let smask_id = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => 32,
                "Height" => 32,
                "ColorSpace" => "DeviceGray",
                "BitsPerComponent" => 8,
                "Filter" => "DCTDecode",
                "Matte" => vec![0.0_f32.into(), 0.0_f32.into(), 0.0_f32.into()],
            },
            smask_jpg,
        ));
        let img_id = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => 64,
                "Height" => 64,
                "ColorSpace" => "DeviceRGB",
                "BitsPerComponent" => 8,
                "Filter" => "DCTDecode",
                "SMask" => Object::Reference(smask_id),
            },
            main_jpg,
        ));
        let pages_id = doc.new_object_id();
        let res_id = doc.add_object(dictionary! {
            "XObject" => dictionary! { "Im0" => Object::Reference(img_id) },
        });
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 200.into(), 200.into()],
            "Resources" => res_id,
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page_id)],
                "Count" => 1,
            }),
        );
        let cat_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", cat_id);

        let mut pdf_bytes = Vec::new();
        doc.save_to(&mut Cursor::new(&mut pdf_bytes)).unwrap();

        let handle = PdfDocumentHandle::open_bytes("indesign.pdf", &pdf_bytes).unwrap();
        let cancel = AtomicBool::new(false);
        let imgs = handle.extract_page_images(0, &cancel).unwrap();
        assert_eq!(imgs.len(), 1);
        let out = &imgs[0].image;
        assert_eq!(out.dimensions(), (64, 64));
        assert!(
            out.get_pixel(2, 2)[3] < 20,
            "corner should be transparent, got alpha={}",
            out.get_pixel(2, 2)[3]
        );
        assert!(
            out.get_pixel(32, 32)[3] > 235,
            "center should be opaque, got alpha={}",
            out.get_pixel(32, 32)[3]
        );
    }
}
