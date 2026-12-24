use crate::sidebar::format_combo;
use crate::state::rgba_to_texture;
use egui::{Color32, RichText, Sense, TextureHandle, Vec2};
use image::RgbaImage;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use tokentool_core::{write_image_file, OutputImageFormat};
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

enum SaveAllProgress {
    Page(usize, usize),
    Done(Result<usize, String>),
}

enum FolderPickResult {
    SavePage(Option<PathBuf>),
    SaveAll(Option<PathBuf>),
}

pub struct PdfViewerState {
    pub path: PathBuf,
    pub title: String,
    pub page_count: usize,
    pub current_page: usize,
    pub page_jump_input: String,
    pub save_format: OutputImageFormat,
    pub min_dimension: u32,
    pub min_dim_input: String,
    pub last_export_dir: Option<PathBuf>,

    // Per-page cache
    page_renders: HashMap<usize, PageRenderResult>,
    page_textures: HashMap<usize, TextureHandle>,
    page_images: HashMap<usize, Vec<ExtractedPdfImage>>,
    tile_textures: HashMap<String, TextureHandle>,

    // Background page loading, folder picker, & Save All tasks
    load_rx: Option<Receiver<PageLoadResult>>,
    loading_page: Option<usize>,
    page_cancel: Arc<AtomicBool>,

    save_all_rx: Option<Receiver<SaveAllProgress>>,
    save_all_cancel: Arc<AtomicBool>,
    save_all_status: Option<(usize, usize)>,

    folder_rx: Receiver<FolderPickResult>,
    folder_tx: Sender<FolderPickResult>,
    picking_folder: bool,

    status: Option<String>,
    pub open: bool,
}

impl PdfViewerState {
    pub fn open(
        path: &Path,
        save_format: OutputImageFormat,
        min_dimension: u32,
        last_export_dir: Option<PathBuf>,
    ) -> Result<Self, String> {
        let handle = PdfDocumentHandle::open(path).map_err(|e| e.to_string())?;
        let page_count = handle.page_count().max(1);
        let title = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("PDF Viewer")
            .to_string();
        let (folder_tx, folder_rx) = mpsc::channel();

        let mut st = Self {
            path: path.to_path_buf(),
            title,
            page_count,
            current_page: 0,
            page_jump_input: "1".to_string(),
            save_format,
            min_dimension,
            min_dim_input: min_dimension.to_string(),
            last_export_dir,
            page_renders: HashMap::new(),
            page_textures: HashMap::new(),
            page_images: HashMap::new(),
            tile_textures: HashMap::new(),
            load_rx: None,
            loading_page: None,
            page_cancel: Arc::new(AtomicBool::new(false)),
            save_all_rx: None,
            save_all_cancel: Arc::new(AtomicBool::new(false)),
            save_all_status: None,
            folder_rx,
            folder_tx,
            picking_folder: false,
            status: None,
            open: true,
        };
        st.request_page(0, None);
        Ok(st)
    }

    pub fn cancel_all(&self) {
        self.page_cancel.store(true, Ordering::Relaxed);
        self.save_all_cancel.store(true, Ordering::Relaxed);
    }

    fn request_page(&mut self, page_index: usize, ctx: Option<egui::Context>) {
        let clamped = page_index.min(self.page_count.saturating_sub(1));
        self.current_page = clamped;
        self.page_jump_input = (clamped + 1).to_string();

        if self.page_renders.contains_key(&clamped) && self.page_images.contains_key(&clamped) {
            return;
        }

        self.page_cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        self.page_cancel = cancel.clone();
        self.loading_page = Some(clamped);

        let path = self.path.clone();
        let (tx, rx) = mpsc::channel();
        self.load_rx = Some(rx);

        std::thread::spawn(move || {
            let res = match PdfDocumentHandle::open(&path) {
                Ok(doc) => {
                    let render = doc.render_page(clamped, 144.0).map_err(|e| e.to_string());
                    let mut images = doc.extract_page_images(clamped, &cancel).unwrap_or_default();
                    images.sort_by(|a, b| {
                        let area_a = (a.width as u64) * (a.height as u64);
                        let area_b = (b.width as u64) * (b.height as u64);
                        area_b.cmp(&area_a)
                    });
                    PageLoadResult {
                        page_index: clamped,
                        render,
                        images,
                    }
                }
                Err(e) => PageLoadResult {
                    page_index: clamped,
                    render: Err(e.to_string()),
                    images: Vec::new(),
                },
            };
            let _ = tx.send(res);
            if let Some(c) = ctx {
                c.request_repaint();
            }
        });
    }

    fn start_save_all(&mut self, out_dir: PathBuf, ctx: egui::Context) {
        self.save_all_cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        self.save_all_cancel = cancel.clone();
        let path = self.path.clone();
        let fmt = self.save_format;
        let min_dim = self.min_dimension;
        let (tx, rx) = mpsc::channel();
        self.save_all_rx = Some(rx);
        self.save_all_status = Some((0, self.page_count));

        std::thread::spawn(move || {
            let result = match PdfDocumentHandle::open(&path) {
                Ok(doc) => doc
                    .save_all_images(&out_dir, fmt, min_dim, &cancel, |cur, total| {
                        let _ = tx.send(SaveAllProgress::Page(cur, total));
                        ctx.request_repaint();
                    })
                    .map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            let _ = tx.send(SaveAllProgress::Done(result));
            ctx.request_repaint();
        });
    }

    /// Render PDF Viewer as a safe single-context in-app `egui::Window`.
    pub fn show(&mut self, ctx: &egui::Context) -> (bool, Vec<PdfViewerAction>) {
        let mut actions = Vec::new();

        // Poll page loader
        if let Some(ref rx) = self.load_rx {
            if let Ok(done) = rx.try_recv() {
                self.loading_page = None;
                if let Ok(render) = done.render {
                    let tex = rgba_to_texture(
                        ctx,
                        &format!("pdf_page_{}", done.page_index),
                        &render.image,
                    );
                    self.page_textures.insert(done.page_index, tex);
                    self.page_renders.insert(done.page_index, render);
                }
                for img in &done.images {
                    let tex = rgba_to_texture(ctx, &format!("pdf_tile_{}", img.name), &img.image);
                    self.tile_textures.insert(img.name.clone(), tex);
                }
                self.page_images.insert(done.page_index, done.images);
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

        // Poll async export folder picker
        while let Ok(res) = self.folder_rx.try_recv() {
            self.picking_folder = false;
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
        }

        let busy_saving = self.save_all_status.is_some();
        let mut open = self.open;

        egui::Window::new(format!("PDF Viewer — {}", self.title))
            .id(egui::Id::new("tokentool_pdf_viewer_win"))
            .open(&mut open)
            .resizable(true)
            .collapsible(false)
            .default_size([880.0, 620.0])
            .min_size([560.0, 400.0])
            .show(ctx, |ui| {
                let total_h = ui.available_height().max(340.0);
                let total_w = ui.available_width().max(520.0);
                let side_w = 240.0_f32.min(total_w * 0.36);
                let left_w = (total_w - side_w - 16.0).max(240.0);

                ui.horizontal_top(|ui| {
                    // Left: Dark page preview + pagination
                    ui.allocate_ui(Vec2::new(left_w, total_h), |ui| {
                        egui::Frame::NONE
                            .fill(Color32::BLACK)
                            .inner_margin(8.0)
                            .show(ui, |ui| {
                                ui.set_min_size(Vec2::new(left_w - 16.0, total_h - 16.0));
                                ui.vertical(|ui| {
                                    if let Some(ref st) = self.status {
                                        ui.label(
                                            RichText::new(st)
                                                .color(Color32::from_rgb(140, 220, 140)),
                                        );
                                    }
                                    if let Some(render) = self.page_renders.get(&self.current_page)
                                    {
                                        if let Some(ref note) = render.note {
                                            ui.label(
                                                RichText::new(note)
                                                    .small()
                                                    .color(Color32::from_rgb(230, 195, 95)),
                                            );
                                        }
                                    }

                                    let page_area_h = (ui.available_height() - 44.0).max(160.0);
                                    let page_resp = ui
                                        .allocate_ui(
                                            Vec2::new(ui.available_width(), page_area_h),
                                            |ui| {
                                                ui.centered_and_justified(|ui| {
                                                    if let Some(tex) =
                                                        self.page_textures.get(&self.current_page)
                                                    {
                                                        let sz = tex.size_vec2();
                                                        let avail = ui.available_size();
                                                        let scale = (avail.x / sz.x.max(1.0))
                                                            .min(avail.y / sz.y.max(1.0))
                                                            .min(1.0);
                                                        ui.image((tex.id(), sz * scale));
                                                    } else {
                                                        ui.spinner();
                                                    }
                                                })
                                            },
                                        )
                                        .response;

                                    if page_resp.hovered() && !busy_saving {
                                        let scroll = ctx.input(|i| i.raw_scroll_delta);
                                        if scroll.y > 1.0 && self.current_page > 0 {
                                            self.request_page(
                                                self.current_page - 1,
                                                Some(ctx.clone()),
                                            );
                                        } else if scroll.y < -1.0
                                            && self.current_page + 1 < self.page_count
                                        {
                                            self.request_page(
                                                self.current_page + 1,
                                                Some(ctx.clone()),
                                            );
                                        }
                                    }

                                    ui.separator();
                                    ui.horizontal(|ui| {
                                        ui.add_enabled_ui(
                                            !busy_saving && self.current_page > 0,
                                            |ui| {
                                                if ui.button("< Prev").clicked() {
                                                    self.request_page(
                                                        self.current_page - 1,
                                                        Some(ctx.clone()),
                                                    );
                                                }
                                            },
                                        );
                                        ui.label("Page");
                                        let jump_resp = ui.add(
                                            egui::TextEdit::singleline(&mut self.page_jump_input)
                                                .desired_width(48.0),
                                        );
                                        if jump_resp.lost_focus()
                                            && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                        {
                                            if let Ok(p1) =
                                                self.page_jump_input.trim().parse::<usize>()
                                            {
                                                if p1 >= 1 {
                                                    self.request_page(p1 - 1, Some(ctx.clone()));
                                                }
                                            }
                                        }
                                        ui.label(format!("of {}", self.page_count));
                                        ui.add_enabled_ui(
                                            !busy_saving
                                                && self.current_page + 1 < self.page_count,
                                            |ui| {
                                                if ui.button("Next >").clicked() {
                                                    self.request_page(
                                                        self.current_page + 1,
                                                        Some(ctx.clone()),
                                                    );
                                                }
                                            },
                                        );
                                    });
                                });
                            });
                    });

                    ui.separator();

                    // Right: Extracted images gallery + export controls
                    ui.allocate_ui(Vec2::new(side_w, total_h), |ui| {
                        ui.add_enabled_ui(!busy_saving, |ui| {
                            let gallery_h = (total_h - 90.0).max(120.0);
                            egui::ScrollArea::vertical()
                                .id_salt("pdf_gallery_scroll")
                                .max_height(gallery_h)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    if let Some(imgs) = self.page_images.get(&self.current_page) {
                                        let min_d = self.min_dimension;
                                        let visible: Vec<&ExtractedPdfImage> = imgs
                                            .iter()
                                            .filter(|im| im.width >= min_d && im.height >= min_d)
                                            .collect();
                                        if visible.is_empty() {
                                            ui.weak("No images matching Min Size on this page.");
                                        }
                                        for item in visible {
                                            if let Some(tex) = self.tile_textures.get(&item.name) {
                                                let sz = tex.size_vec2();
                                                let s = (180.0 / sz.x.max(1.0))
                                                    .min(180.0 / sz.y.max(1.0))
                                                    .min(1.0);
                                                let draw_sz = sz * s;
                                                let frame = egui::Frame::NONE
                                                    .fill(Color32::from_rgb(30, 32, 38))
                                                    .corner_radius(4.0)
                                                    .inner_margin(egui::Margin::same(6));
                                                let resp = frame
                                                    .show(ui, |ui| {
                                                        ui.vertical_centered(|ui| {
                                                            let r = ui.add(
                                                                egui::Image::new((
                                                                    tex.id(),
                                                                    draw_sz,
                                                                ))
                                                                .sense(Sense::click_and_drag()),
                                                            );
                                                            ui.label(
                                                                RichText::new(format!(
                                                                    "{}x{}",
                                                                    item.width, item.height
                                                                ))
                                                                .small(),
                                                            );
                                                            r
                                                        })
                                                        .inner
                                                    })
                                                    .inner
                                                    .on_hover_text(format!(
                                                        "{}\nLeft-click: Portrait | Right-click: Background | Drag: Export",
                                                        item.name
                                                    ));

                                                if resp.clicked() {
                                                    actions.push(PdfViewerAction::SetPortrait(
                                                        item.image.clone(),
                                                        item.name.clone(),
                                                    ));
                                                } else if resp.secondary_clicked() {
                                                    actions.push(PdfViewerAction::SetBackground(
                                                        item.image.clone(),
                                                    ));
                                                } else if resp.drag_started() {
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
                                                        let _ = tokentool_platform::start_file_drag(
                                                            &[tmp],
                                                            Some(&item.image),
                                                        );
                                                    }
                                                }
                                                ui.add_space(6.0);
                                            }
                                        }
                                    } else if self.loading_page.is_some() {
                                        ui.centered_and_justified(|ui| ui.spinner());
                                    }
                                });

                            ui.separator();
                            ui.horizontal(|ui| {
                                ui.label("Format");
                                format_combo(ui, "pdf_save_fmt", &mut self.save_format);
                                ui.label("Min");
                                if ui
                                    .add(
                                        egui::TextEdit::singleline(&mut self.min_dim_input)
                                            .desired_width(44.0),
                                    )
                                    .changed()
                                {
                                    self.min_dimension =
                                        self.min_dim_input.trim().parse().unwrap_or(0);
                                }
                            });
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled(
                                        !self.picking_folder,
                                        egui::Button::new("Save Page"),
                                    )
                                    .clicked()
                                {
                                    self.picking_folder = true;
                                    let init = self.last_export_dir.clone();
                                    let tx = self.folder_tx.clone();
                                    let ctx_c = ctx.clone();
                                    std::thread::spawn(move || {
                                        let dir =
                                            tokentool_platform::pick_export_folder(init.as_deref());
                                        let _ = tx.send(FolderPickResult::SavePage(dir));
                                        ctx_c.request_repaint();
                                    });
                                }
                                if ui
                                    .add_enabled(
                                        !self.picking_folder,
                                        egui::Button::new("Save All"),
                                    )
                                    .clicked()
                                {
                                    self.picking_folder = true;
                                    let init = self.last_export_dir.clone();
                                    let tx = self.folder_tx.clone();
                                    let ctx_c = ctx.clone();
                                    std::thread::spawn(move || {
                                        let dir =
                                            tokentool_platform::pick_export_folder(init.as_deref());
                                        let _ = tx.send(FolderPickResult::SaveAll(dir));
                                        ctx_c.request_repaint();
                                    });
                                }
                                if ui
                                    .button("-> Batch")
                                    .on_hover_text("Send visible images on this page to Batch Token Factory")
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
                                            self.status = Some(format!(
                                                "Sent {} image(s) to Batch Factory.",
                                                batch.len()
                                            ));
                                            actions.push(PdfViewerAction::SendToBatch(batch));
                                        }
                                    }
                                }
                            });
                        });
                    });
                });
            });

        // Save All progress modal
        if let Some((cur, total)) = self.save_all_status {
            egui::Window::new("Exporting All PDF Images")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    let frac = if total > 0 {
                        cur as f32 / total as f32
                    } else {
                        0.0
                    };
                    ui.add(
                        egui::ProgressBar::new(frac)
                            .text(format!("Extracting page {cur} of {total}"))
                            .desired_width(280.0),
                    );
                    if ui.button("Cancel").clicked() {
                        self.save_all_cancel.store(true, Ordering::Relaxed);
                    }
                });
        }

        if !open {
            self.cancel_all();
            self.open = false;
        }
        (!self.open, actions)
    }
}
