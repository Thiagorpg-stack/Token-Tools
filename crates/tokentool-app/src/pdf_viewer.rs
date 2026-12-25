use crate::icons::{AppIcon, IconAtlas};
use crate::state::rgba_to_texture;
use crate::theme;
use crate::widgets;
use egui::{Color32, RichText, Sense, Stroke, TextureHandle, Ui, Vec2};
use image::RgbaImage;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

const MAX_CACHED_PDF_PAGES: usize = 12;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
#[cfg(target_arch = "wasm32")]
use tokentool_core::encode_image_bytes;
#[cfg(not(target_arch = "wasm32"))]
use tokentool_core::write_image_file;
use tokentool_core::OutputImageFormat;
use tokentool_pdf::{ExtractedPdfImage, PageRenderResult, PdfDocumentHandle};

pub enum PdfViewerAction {
    SetPortrait(RgbaImage, String),
    SetBackground(RgbaImage),
    SendToBatch(Vec<(String, RgbaImage)>),
}

struct PageLoadResult {
    page_index: usize,
    render: Result<PageRenderResult, String>,
    images: Vec<ExtractedPdfImage>,
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
enum SaveAllProgress {
    Page(usize, usize),
    Done(Result<usize, String>),
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
enum FolderPickResult {
    SavePage(Option<PathBuf>),
    SaveAll(Option<PathBuf>),
}

pub struct PdfViewerState {
    #[allow(dead_code)]
    pub path: PathBuf,
    doc: Arc<PdfDocumentHandle>,
    pub title: String,
    pub page_count: usize,
    pub current_page: usize,
    pub page_jump_input: String,
    pub save_format: OutputImageFormat,
    pub min_dimension: u32,
    pub min_dim_input: String,
    pub last_export_dir: Option<PathBuf>,

    page_renders: HashMap<usize, PageRenderResult>,
    page_errors: HashMap<usize, String>,
    page_textures: HashMap<usize, TextureHandle>,
    page_images: HashMap<usize, Vec<ExtractedPdfImage>>,
    tile_textures: HashMap<String, TextureHandle>,
    page_lru: VecDeque<usize>,

    load_rx: Option<Receiver<PageLoadResult>>,
    loading_page: Option<usize>,
    page_cancel: Arc<AtomicBool>,

    save_all_rx: Option<Receiver<SaveAllProgress>>,
    save_all_cancel: Arc<AtomicBool>,
    save_all_status: Option<(usize, usize)>,

    folder_rx: Receiver<FolderPickResult>,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    folder_tx: Sender<FolderPickResult>,
    picking_folder: bool,

    status: Option<String>,
}

impl PdfViewerState {
    pub fn open(
        path: &Path,
        save_format: OutputImageFormat,
        min_dimension: u32,
        last_export_dir: Option<PathBuf>,
    ) -> Result<Self, String> {
        let handle = Arc::new(PdfDocumentHandle::open(path).map_err(|e| e.to_string())?);
        let page_count = handle.page_count();
        let title = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("PDF Rulebook")
            .to_string();
        let (folder_tx, folder_rx) = mpsc::channel();

        let mut st = Self {
            path: path.to_path_buf(),
            doc: handle,
            title,
            page_count,
            current_page: 0,
            page_jump_input: if page_count > 0 { "1".to_string() } else { "0".to_string() },
            save_format,
            min_dimension,
            min_dim_input: min_dimension.to_string(),
            last_export_dir,
            page_renders: HashMap::new(),
            page_errors: HashMap::new(),
            page_textures: HashMap::new(),
            page_images: HashMap::new(),
            tile_textures: HashMap::new(),
            page_lru: VecDeque::new(),
            load_rx: None,
            loading_page: None,
            page_cancel: Arc::new(AtomicBool::new(false)),
            save_all_rx: None,
            save_all_cancel: Arc::new(AtomicBool::new(false)),
            save_all_status: None,
            folder_rx,
            folder_tx,
            picking_folder: false,
            status: (page_count == 0).then(|| "Error: PDF contains 0 pages".to_string()),
        };
        if page_count > 0 {
            st.request_page(0, None);
        }
        Ok(st)
    }

    pub fn open_bytes(
        filename: &str,
        bytes: &[u8],
        save_format: OutputImageFormat,
        min_dimension: u32,
        last_export_dir: Option<PathBuf>,
    ) -> Result<Self, String> {
        let handle = Arc::new(
            PdfDocumentHandle::open_bytes(filename, bytes).map_err(|e| e.to_string())?,
        );
        let page_count = handle.page_count();
        let title = Path::new(filename)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("PDF Rulebook")
            .to_string();
        let (folder_tx, folder_rx) = mpsc::channel();

        let mut st = Self {
            path: PathBuf::from(filename),
            doc: handle,
            title,
            page_count,
            current_page: 0,
            page_jump_input: if page_count > 0 { "1".to_string() } else { "0".to_string() },
            save_format,
            min_dimension,
            min_dim_input: min_dimension.to_string(),
            last_export_dir,
            page_renders: HashMap::new(),
            page_errors: HashMap::new(),
            page_textures: HashMap::new(),
            page_images: HashMap::new(),
            tile_textures: HashMap::new(),
            page_lru: VecDeque::new(),
            load_rx: None,
            loading_page: None,
            page_cancel: Arc::new(AtomicBool::new(false)),
            save_all_rx: None,
            save_all_cancel: Arc::new(AtomicBool::new(false)),
            save_all_status: None,
            folder_rx,
            folder_tx,
            picking_folder: false,
            status: (page_count == 0).then(|| "Error: PDF contains 0 pages".to_string()),
        };
        if page_count > 0 {
            let doc = st.doc.clone();
            st.load_page_sync_from_handle(&doc, 0);
        }
        Ok(st)
    }

    fn touch_lru_and_evict(&mut self, page_idx: usize) {
        self.page_lru.retain(|&p| p != page_idx);
        self.page_lru.push_back(page_idx);
        while self.page_lru.len() > MAX_CACHED_PDF_PAGES {
            if let Some(evict) = self.page_lru.pop_front() {
                if evict == self.current_page {
                    self.page_lru.push_back(evict);
                    break;
                }
                self.page_renders.remove(&evict);
                self.page_textures.remove(&evict);
                self.page_errors.remove(&evict);
                if let Some(imgs) = self.page_images.remove(&evict) {
                    for im in imgs {
                        self.tile_textures.remove(&im.name);
                    }
                }
            }
        }
    }

    fn load_page_sync_from_handle(&mut self, doc: &PdfDocumentHandle, clamped: usize) {
        let cancel = AtomicBool::new(false);
        let render = doc.render_page(clamped, 144.0).map_err(|e| e.to_string());
        let mut images = doc.extract_page_images(clamped, &cancel).unwrap_or_default();
        images.sort_by(|a, b| {
            let area_a = (a.width as u64) * (a.height as u64);
            let area_b = (b.width as u64) * (b.height as u64);
            area_b.cmp(&area_a)
        });
        match render {
            Ok(r) => {
                self.page_errors.remove(&clamped);
                self.page_renders.insert(clamped, r);
            }
            Err(e) => {
                self.page_errors.insert(clamped, e);
            }
        }
        self.page_images.insert(clamped, images);
        self.touch_lru_and_evict(clamped);
    }

    pub fn cancel_all(&self) {
        self.page_cancel.store(true, Ordering::Relaxed);
        self.save_all_cancel.store(true, Ordering::Relaxed);
    }

    fn request_page(&mut self, page_index: usize, ctx: Option<egui::Context>) {
        if self.page_count == 0 {
            return;
        }
        let clamped = page_index.min(self.page_count.saturating_sub(1));
        self.current_page = clamped;
        self.page_jump_input = (clamped + 1).to_string();

        if (self.page_renders.contains_key(&clamped) || self.page_errors.contains_key(&clamped))
            && self.page_images.contains_key(&clamped)
        {
            self.touch_lru_and_evict(clamped);
            return;
        }

        #[cfg(target_arch = "wasm32")]
        {
            let _ = ctx;
            let doc = self.doc.clone();
            self.load_page_sync_from_handle(&doc, clamped);
            return;
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            self.page_cancel.store(true, Ordering::Relaxed);
            let cancel = Arc::new(AtomicBool::new(false));
            self.page_cancel = cancel.clone();
            self.loading_page = Some(clamped);

            // Reuse the already-parsed Arc<PdfDocumentHandle> instead of re-opening the PDF on every page turn!
            let doc = self.doc.clone();
            let (tx, rx) = mpsc::channel();
            self.load_rx = Some(rx);

            std::thread::spawn(move || {
                let render = doc.render_page(clamped, 144.0).map_err(|e| e.to_string());
                let mut images = doc.extract_page_images(clamped, &cancel).unwrap_or_default();
                images.sort_by(|a, b| {
                    let area_a = (a.width as u64) * (a.height as u64);
                    let area_b = (b.width as u64) * (b.height as u64);
                    area_b.cmp(&area_a)
                });
                let res = PageLoadResult {
                    page_index: clamped,
                    render,
                    images,
                };
                let _ = tx.send(res);
                if let Some(c) = ctx {
                    c.request_repaint();
                }
            });
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn start_save_all(&mut self, out_dir: PathBuf, ctx: egui::Context) {
        self.save_all_cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        self.save_all_cancel = cancel.clone();
        let doc = self.doc.clone();
        let fmt = self.save_format;
        let min_dim = self.min_dimension;
        let (tx, rx) = mpsc::channel();
        self.save_all_rx = Some(rx);
        self.save_all_status = Some((0, self.page_count));

        std::thread::spawn(move || {
            let result = doc
                .save_all_images(&out_dir, fmt, min_dim, &cancel, |cur, total| {
                    let _ = tx.send(SaveAllProgress::Page(cur, total));
                    ctx.request_repaint();
                })
                .map_err(|e| e.to_string());
            let _ = tx.send(SaveAllProgress::Done(result));
            ctx.request_repaint();
        });
    }

    /// Docked Left PDF Rulebook Extractor Drawer inside `Batch & PDF`.
    pub fn show_embedded(
        &mut self,
        ui: &mut Ui,
        icons: &mut IconAtlas,
        i18n: &tokentool_assets::I18n,
    ) -> Vec<PdfViewerAction> {
        let ctx = ui.ctx().clone();
        let mut actions = Vec::new();

        // Poll page loader
        if let Some(ref rx) = self.load_rx {
            if let Ok(done) = rx.try_recv() {
                self.loading_page = None;
                match done.render {
                    Ok(render) => {
                        let tex = rgba_to_texture(
                            &ctx,
                            &format!("pdf_page_{}", done.page_index),
                            &render.image,
                        );
                        self.page_errors.remove(&done.page_index);
                        self.page_textures.insert(done.page_index, tex);
                        self.page_renders.insert(done.page_index, render);
                    }
                    Err(e) => {
                        self.page_errors.insert(done.page_index, e);
                    }
                }
                for img in &done.images {
                    let tex = rgba_to_texture(&ctx, &format!("pdf_tile_{}", img.name), &img.image);
                    self.tile_textures.insert(img.name.clone(), tex);
                }
                self.page_images.insert(done.page_index, done.images);
                self.touch_lru_and_evict(done.page_index);
                self.load_rx = None;
            }
        }

        // Poll Save All task
        if let Some(ref rx) = self.save_all_rx {
            let mut done = false;
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    SaveAllProgress::Page(c, t) => {
                        self.save_all_status = Some((c, t));
                    }
                    SaveAllProgress::Done(res) => {
                        done = true;
                        self.save_all_status = None;
                        self.status = Some(match res {
                            Ok(n) => format!("Exported {n} unique image(s) from PDF."),
                            Err(e) => format!("Export error: {e}"),
                        });
                    }
                }
            }
            if done {
                self.save_all_rx = None;
            }
        }

        // Ensure GPU textures exist for synchronously loaded pages (WebAssembly)
        if !self.page_textures.contains_key(&self.current_page) {
            if let Some(render) = self.page_renders.get(&self.current_page) {
                let tex = rgba_to_texture(
                    &ctx,
                    &format!("pdf_page_{}", self.current_page),
                    &render.image,
                );
                self.page_textures.insert(self.current_page, tex);
            }
        }
        if let Some(imgs) = self.page_images.get(&self.current_page) {
            for img in imgs {
                if !self.tile_textures.contains_key(&img.name) {
                    let tex = rgba_to_texture(&ctx, &format!("pdf_tile_{}", img.name), &img.image);
                    self.tile_textures.insert(img.name.clone(), tex);
                }
            }
        }

        // Poll async folder pickers
        while let Ok(res) = self.folder_rx.try_recv() {
            self.picking_folder = false;
            #[cfg(not(target_arch = "wasm32"))]
            match res {
                FolderPickResult::SavePage(Some(dir)) => {
                    self.last_export_dir = Some(dir.clone());
                    if let Some(imgs) = self.page_images.get(&self.current_page) {
                        let mut count = 0;
                        for item in imgs {
                            if item.width >= self.min_dimension
                                && item.height >= self.min_dimension
                            {
                                let p = dir.join(format!(
                                    "{}.{}",
                                    item.name,
                                    self.save_format.extension()
                                ));
                                if write_image_file(&item.image, self.save_format, &p).is_ok() {
                                    count += 1;
                                }
                            }
                        }
                        self.status = Some(format!("Saved {count} image(s) from page."));
                    }
                }
                FolderPickResult::SaveAll(Some(dir)) => {
                    self.last_export_dir = Some(dir.clone());
                    self.start_save_all(dir, ctx.clone());
                }
                _ => {}
            }
            #[cfg(target_arch = "wasm32")]
            let _ = res;
        }

        let busy_saving = self.save_all_status.is_some();

        // Panel Header with truncated PDF filename
        let short_title: String = if self.title.chars().count() > 24 {
            format!("{}...", self.title.chars().take(22).collect::<String>())
        } else {
            self.title.clone()
        };
        widgets::panel_header(ui, &format!("PDF — {}", short_title.to_uppercase()), |ui| {
            ui.label(
                RichText::new(format!("{} pp", self.page_count))
                    .size(10.0)
                    .monospace()
                    .color(theme::TEXT_MUTED),
            );
        });

        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(8, 6))
            .show(ui, |ui| {
                // Page Navigation Row (wide non-wrapping counter)
                ui.horizontal(|ui| {
                    if widgets::icon_button(
                        ui,
                        icons,
                        AppIcon::Prev,
                        22.0,
                        12.0,
                        false,
                        !busy_saving && self.current_page > 0,
                        i18n.t("Previous Page"),
                    )
                    .clicked()
                    {
                        self.request_page(self.current_page - 1, Some(ctx.clone()));
                    }

                    let jump_resp = ui.add(
                        egui::TextEdit::singleline(&mut self.page_jump_input).desired_width(42.0),
                    );
                    if jump_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        if let Ok(p1) = self.page_jump_input.trim().parse::<usize>() {
                            if p1 >= 1 {
                                self.request_page(p1 - 1, Some(ctx.clone()));
                            }
                        }
                    }
                    ui.label(
                        RichText::new(format!("/ {}", self.page_count))
                            .size(11.0)
                            .monospace()
                            .color(theme::TEXT_DIM),
                    );

                    if widgets::icon_button(
                        ui,
                        icons,
                        AppIcon::Next,
                        22.0,
                        12.0,
                        false,
                        !busy_saving && self.current_page + 1 < self.page_count,
                        i18n.t("Next Page"),
                    )
                    .clicked()
                    {
                        self.request_page(self.current_page + 1, Some(ctx.clone()));
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(i18n.t("Min")).size(10.0).color(theme::TEXT_DIM));
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut self.min_dim_input)
                                    .desired_width(40.0),
                            )
                            .changed()
                        {
                            self.min_dimension = self.min_dim_input.trim().parse().unwrap_or(0);
                        }
                    });
                });

                ui.add_space(6.0);

                // Compact Page Preview Thumbnail
                let page_h = 156.0;
                let preview_frame = egui::Frame::NONE
                    .fill(theme::BG_INPUT)
                    .stroke(Stroke::new(1.0_f32, theme::DIVIDER))
                    .corner_radius(theme::RADIUS)
                    .inner_margin(egui::Margin::same(4));
                let page_resp = preview_frame
                    .show(ui, |ui| {
                        ui.set_height(page_h);
                        ui.set_width(ui.available_width());
                        ui.centered_and_justified(|ui| {
                            if let Some(tex) = self.page_textures.get(&self.current_page) {
                                let sz = tex.size_vec2();
                                let avail = ui.available_size();
                                let scale = (avail.x / sz.x.max(1.0))
                                    .min(avail.y / sz.y.max(1.0))
                                    .min(1.0);
                                ui.image((tex.id(), sz * scale));
                            } else if self.page_count == 0 {
                                ui.label(
                                    RichText::new(i18n.t("PDF contains 0 pages."))
                                        .size(11.0)
                                        .color(theme::STATUS_ERR),
                                );
                            } else if let Some(err) = self.page_errors.get(&self.current_page) {
                                ui.label(
                                    RichText::new(format!("Render error: {err}"))
                                        .size(10.5)
                                        .color(theme::STATUS_ERR),
                                );
                            } else {
                                ui.spinner();
                            }
                        });
                    })
                    .response;

                if page_resp.hovered() && !busy_saving {
                    let scroll = ctx.input(|i| i.raw_scroll_delta);
                    if scroll.y > 1.0 && self.current_page > 0 {
                        self.request_page(self.current_page - 1, Some(ctx.clone()));
                    } else if scroll.y < -1.0 && self.current_page + 1 < self.page_count {
                        self.request_page(self.current_page + 1, Some(ctx.clone()));
                    }
                }

                if let Some(render) = self.page_renders.get(&self.current_page) {
                    if let Some(ref note) = render.note {
                        ui.label(RichText::new(note).size(10.0).color(theme::STATUS_WARN));
                    }
                }
                if let Some(ref st) = self.status {
                    ui.label(RichText::new(st).size(10.0).color(theme::status_color(st)));
                }

                ui.add_space(6.0);

                // Send Page to Batch action bar
                let full_w = ui.available_width();
                if ui
                    .add_enabled(
                        !busy_saving,
                        egui::Button::new(
                            RichText::new(i18n.t("Send Page Art to Batch Queue ->"))
                                .size(11.0)
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .min_size(Vec2::new(full_w, 25.0))
                        .fill(theme::ACCENT)
                        .stroke(Stroke::new(1.0_f32, theme::ACCENT_HOVER))
                        .corner_radius(theme::RADIUS),
                    )
                    .clicked()
                {
                    if let Some(imgs) = self.page_images.get(&self.current_page) {
                        let min_d = self.min_dimension;
                        let batch: Vec<(String, RgbaImage)> = imgs
                            .iter()
                            .filter(|im| im.width >= min_d && im.height >= min_d)
                            .map(|im| (im.name.clone(), im.image.clone()))
                            .collect();
                        if !batch.is_empty() {
                            self.status = Some(format!("Sent {} image(s) to Batch.", batch.len()));
                            actions.push(PdfViewerAction::SendToBatch(batch));
                        }
                    }
                }

                ui.add_space(6.0);

                // Extracted images scroll gallery
                let list_h = (ui.available_height() - 56.0).max(120.0);
                egui::ScrollArea::vertical()
                    .id_salt("pdf_drawer_gallery")
                    .max_height(list_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if let Some(imgs) = self.page_images.get(&self.current_page) {
                            let min_d = self.min_dimension;
                            let visible: Vec<&ExtractedPdfImage> = imgs
                                .iter()
                                .filter(|im| im.width >= min_d && im.height >= min_d)
                                .collect();
                            if visible.is_empty() {
                                ui.label(
                                    RichText::new(i18n.t(
                                        "No embedded images matching Min px on this page.",
                                    ))
                                    .size(10.5)
                                    .color(theme::TEXT_MUTED),
                                );
                            }
                            for item in visible {
                                if let Some(tex) = self.tile_textures.get(&item.name) {
                                    egui::Frame::NONE
                                        .fill(theme::BG_SECTION)
                                        .stroke(Stroke::new(1.0_f32, theme::DIVIDER))
                                        .corner_radius(theme::RADIUS)
                                        .inner_margin(egui::Margin::same(6))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                let sz = tex.size_vec2();
                                                let s = (56.0 / sz.x.max(1.0))
                                                    .min(56.0 / sz.y.max(1.0))
                                                    .min(1.0);
                                                let resp = ui.add(
                                                    egui::Image::new((tex.id(), sz * s))
                                                        .sense(Sense::click_and_drag()),
                                                );
                                                #[cfg(not(target_arch = "wasm32"))]
                                                if resp.drag_started() {
                                                    let tmp = std::env::temp_dir().join(format!(
                                                        "{}.{}",
                                                        tokentool_core::clean_file_name(&item.name),
                                                        self.save_format.extension()
                                                    ));
                                                    if write_image_file(
                                                        &item.image,
                                                        self.save_format,
                                                        &tmp,
                                                    )
                                                    .is_ok()
                                                    {
                                                        let _ =
                                                            tokentool_platform::start_file_drag(
                                                                &[tmp],
                                                                Some(&item.image),
                                                            );
                                                    }
                                                }
                                                #[cfg(target_arch = "wasm32")]
                                                let _ = resp;
                                                ui.vertical(|ui| {
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "{}x{} px",
                                                            item.width, item.height
                                                        ))
                                                        .size(10.5)
                                                        .monospace()
                                                        .color(theme::TEXT_STRONG),
                                                    );
                                                    ui.add_space(4.0);
                                                    ui.horizontal(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 3.0;
                                                        if widgets::desktop_button(
                                                            ui,
                                                            i18n.t("+Batch"),
                                                            false,
                                                        )
                                                        .clicked()
                                                        {
                                                            actions.push(
                                                                PdfViewerAction::SendToBatch(vec![
                                                                    (
                                                                        item.name.clone(),
                                                                        item.image.clone(),
                                                                    ),
                                                                ]),
                                                            );
                                                        }
                                                        if widgets::desktop_button(
                                                            ui,
                                                            i18n.t("Portrait"),
                                                            false,
                                                        )
                                                        .clicked()
                                                        {
                                                            actions.push(
                                                                PdfViewerAction::SetPortrait(
                                                                    item.image.clone(),
                                                                    item.name.clone(),
                                                                ),
                                                            );
                                                        }
                                                        if widgets::desktop_button(
                                                            ui,
                                                            i18n.t("BG"),
                                                            false,
                                                        )
                                                        .clicked()
                                                        {
                                                            actions.push(
                                                                PdfViewerAction::SetBackground(
                                                                    item.image.clone(),
                                                                ),
                                                            );
                                                        }
                                                    });
                                                });
                                            });
                                        });
                                    ui.add_space(5.0);
                                }
                            }
                        } else if self.loading_page.is_some() {
                            ui.centered_and_justified(|ui| ui.spinner());
                        }
                    });

                ui.add_space(4.0);

                // Bottom Save Page / Save All controls
                ui.horizontal(|ui| {
                    widgets::format_combo(ui, "pdf_drawer_fmt", &mut self.save_format);
                    if widgets::desktop_button(
                        ui,
                        if crate::platform_rt::is_web() {
                            i18n.t("Download Page ZIP")
                        } else {
                            i18n.t("Save Page")
                        },
                        false,
                    )
                    .on_hover_text(i18n.t("Export images on this page"))
                    .clicked()
                        && !self.picking_folder
                        && !busy_saving
                    {
                        #[cfg(target_arch = "wasm32")]
                        {
                            use std::io::Write;
                            if let Some(imgs) = self.page_images.get(&self.current_page) {
                                let mut cur = std::io::Cursor::new(Vec::new());
                                let mut count = 0usize;
                                {
                                    let mut zip = zip::ZipWriter::new(&mut cur);
                                    let opts = zip::write::SimpleFileOptions::default()
                                        .compression_method(zip::CompressionMethod::Deflated);
                                    for item in imgs {
                                        if item.width >= self.min_dimension
                                            && item.height >= self.min_dimension
                                        {
                                            if let Ok(bytes) =
                                                encode_image_bytes(&item.image, self.save_format)
                                            {
                                                let fname = format!(
                                                    "{}.{}",
                                                    tokentool_core::clean_file_name(&item.name),
                                                    self.save_format.extension()
                                                );
                                                if zip.start_file(fname, opts).is_ok()
                                                    && zip.write_all(&bytes).is_ok()
                                                {
                                                    count += 1;
                                                }
                                            }
                                        }
                                    }
                                    let _ = zip.finish();
                                }
                                if count > 0 {
                                    let zname = format!("pdf_page_{}.zip", self.current_page + 1);
                                    let _ = tokentool_platform::download_bytes(
                                        &zname,
                                        "application/zip",
                                        cur.get_ref(),
                                    );
                                    self.status = Some(format!("Downloaded {count} image(s) ({zname})"));
                                }
                            }
                        }
                        #[cfg(not(target_arch = "wasm32"))]
                        {
                            self.picking_folder = true;
                            let init = self.last_export_dir.clone();
                            let tx = self.folder_tx.clone();
                            let ctx_c = ctx.clone();
                            std::thread::spawn(move || {
                                let dir = tokentool_platform::pick_export_folder(init.as_deref());
                                let _ = tx.send(FolderPickResult::SavePage(dir));
                                ctx_c.request_repaint();
                            });
                        }
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    if widgets::desktop_button(ui, i18n.t("Save All"), false)
                        .on_hover_text(i18n.t("Extract unique images from every page of this PDF"))
                        .clicked()
                        && !self.picking_folder
                        && !busy_saving
                    {
                        self.picking_folder = true;
                        let init = self.last_export_dir.clone();
                        let tx = self.folder_tx.clone();
                        let ctx_c = ctx.clone();
                        std::thread::spawn(move || {
                            let dir = tokentool_platform::pick_export_folder(init.as_deref());
                            let _ = tx.send(FolderPickResult::SaveAll(dir));
                            ctx_c.request_repaint();
                        });
                    }
                });
            });

        // Save All progress modal
        if let Some((cur, total)) = self.save_all_status {
            egui::Window::new(i18n.t("Exporting All PDF Images"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(&ctx, |ui| {
                    let frac = if total > 0 {
                        cur as f32 / total as f32
                    } else {
                        0.0
                    };
                    ui.add(
                        egui::ProgressBar::new(frac)
                            .text(if i18n.is_pt_br() {
                                format!("Extraindo página {cur} de {total}")
                            } else {
                                format!("Extracting page {cur} of {total}")
                            })
                            .desired_width(280.0),
                    );
                    ui.add_space(6.0);
                    if widgets::desktop_button(ui, i18n.t("Cancel"), false).clicked() {
                        self.save_all_cancel.store(true, Ordering::Relaxed);
                    }
                });
        }

        actions
    }
}
