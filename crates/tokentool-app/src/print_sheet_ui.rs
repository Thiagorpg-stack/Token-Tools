use crate::state::rgba_to_texture;
use egui::{Color32, Pos2, Rect, RichText, Stroke, StrokeKind, TextureHandle, Vec2};
use image::RgbaImage;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use tokentool_pdf::{
    compute_print_layout, export_printable_pdf, PaperSize, PrintLayoutMode, PrintSheetConfig,
    PrintSheetItem, PHYSICAL_SIZE_PRESETS_MM,
};

struct PrintUiEntry {
    name: String,
    image: RgbaImage,
    copies: u32,
    custom_size_mm: Option<f32>,
    thumb: Option<TextureHandle>,
}

enum PrintAsyncMsg {
    PickedFiles(Vec<PathBuf>),
    PickedSavePdf(Option<PathBuf>),
    ExportDone(Result<(usize, usize, PathBuf), String>),
}

pub struct PrintSheetState {
    entries: Vec<PrintUiEntry>,
    pub config: PrintSheetConfig,
    pub open: bool,
    busy: bool,
    status: Option<String>,
    last_exported_pdf: Option<PathBuf>,
    last_dir: Option<PathBuf>,
    tx: Sender<PrintAsyncMsg>,
    rx: Receiver<PrintAsyncMsg>,
}

impl PrintSheetState {
    pub fn new(last_dir: Option<PathBuf>) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            entries: Vec::new(),
            config: PrintSheetConfig::default(),
            open: true,
            busy: false,
            status: None,
            last_exported_pdf: None,
            last_dir,
            tx,
            rx,
        }
    }

    pub fn add_token(&mut self, name: String, image: RgbaImage, copies: u32) {
        self.entries.push(PrintUiEntry {
            name,
            image,
            copies: copies.max(1),
            custom_size_mm: None,
            thumb: None,
        });
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        current_token_name: &str,
        current_token_img: Option<&RgbaImage>,
    ) -> bool {
        // Poll async events
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                PrintAsyncMsg::PickedFiles(files) => {
                    self.busy = false;
                    if let Some(p) = files.first().and_then(|f| f.parent()) {
                        self.last_dir = Some(p.to_path_buf());
                    }
                    let mut added = 0usize;
                    for p in files {
                        if let Ok(img) = tokentool_core::open_rgba_image(&p) {
                            let stem = p
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or("token")
                                .to_string();
                            self.add_token(stem, img, 1);
                            added += 1;
                        }
                    }
                    if added > 0 {
                        self.status = Some(format!("Added {added} image(s) to print sheet."));
                    }
                }
                PrintAsyncMsg::PickedSavePdf(path_opt) => {
                    if let Some(out_path) = path_opt {
                        self.last_dir = out_path.parent().map(PathBuf::from);
                        let items: Vec<PrintSheetItem> = self
                            .entries
                            .iter()
                            .map(|e| PrintSheetItem {
                                name: e.name.clone(),
                                image: e.image.clone(),
                                copies: e.copies,
                                size_mm: e.custom_size_mm,
                            })
                            .collect();
                        let cfg = self.config.clone();
                        let tx = self.tx.clone();
                        let ctx_clone = ctx.clone();
                        self.status = Some("Rendering 300 DPI PDF...".to_string());
                        std::thread::spawn(move || {
                            let res = export_printable_pdf(&items, &cfg, &out_path)
                                .map(|(pages, slots)| (pages, slots, out_path));
                            let _ = tx.send(PrintAsyncMsg::ExportDone(res));
                            ctx_clone.request_repaint();
                        });
                    } else {
                        self.busy = false;
                    }
                }
                PrintAsyncMsg::ExportDone(res) => {
                    self.busy = false;
                    match res {
                        Ok((pages, slots, path)) => {
                            self.last_exported_pdf = Some(path.clone());
                            self.status = Some(format!(
                                "Exported {slots} item(s) across {pages} page(s) -> {}",
                                path.file_name().and_then(|s| s.to_str()).unwrap_or("sheet.pdf")
                            ));
                        }
                        Err(e) => {
                            self.status = Some(format!("PDF export error: {e}"));
                        }
                    }
                }
            }
        }

        // Lazily create thumbnails
        for (idx, e) in self.entries.iter_mut().enumerate() {
            if e.thumb.is_none() {
                let small = image::imageops::thumbnail(&e.image, 48, 48);
                e.thumb = Some(rgba_to_texture(ctx, &format!("print_thumb_{idx}"), &small));
            }
        }

        let plan_items: Vec<PrintSheetItem> = self
            .entries
            .iter()
            .map(|e| PrintSheetItem {
                name: e.name.clone(),
                image: e.image.clone(),
                copies: e.copies,
                size_mm: e.custom_size_mm,
            })
            .collect();
        let plan = compute_print_layout(&plan_items, &self.config);

        let mut open = self.open;
        egui::Window::new("Printable Token Sheet & Paper Standees (300 DPI PDF)")
            .id(egui::Id::new("print_sheet_window"))
            .open(&mut open)
            .default_size(Vec2::new(760.0, 520.0))
            .min_size(Vec2::new(620.0, 420.0))
            .resizable(true)
            .collapsible(true)
            .show(ctx, |ui| {
                // Top action toolbar
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            current_token_img.is_some(),
                            egui::Button::new("+ Current Token"),
                        )
                        .clicked()
                    {
                        if let Some(img) = current_token_img {
                            self.add_token(current_token_name.to_string(), img.clone(), 1);
                            self.status = Some(format!("Added '{current_token_name}' to print sheet."));
                        }
                    }
                    if ui
                        .add_enabled(!self.busy, egui::Button::new("+ Image Files..."))
                        .clicked()
                    {
                        self.busy = true;
                        let tx = self.tx.clone();
                        let dir = self.last_dir.clone();
                        let ctx_clone = ctx.clone();
                        std::thread::spawn(move || {
                            let files = tokentool_platform::pick_open_images_multi(
                                "Select Tokens / Art for Print Sheet",
                                dir.as_deref(),
                            );
                            let _ = tx.send(PrintAsyncMsg::PickedFiles(files));
                            ctx_clone.request_repaint();
                        });
                    }
                    if ui
                        .add_enabled(!self.entries.is_empty(), egui::Button::new("Clear"))
                        .clicked()
                    {
                        self.entries.clear();
                    }

                    ui.separator();
                    ui.selectable_value(
                        &mut self.config.mode,
                        PrintLayoutMode::FlatTokens,
                        "Flat Tokens",
                    );
                    ui.selectable_value(
                        &mut self.config.mode,
                        PrintLayoutMode::PaperStandees,
                        "Folded Standees",
                    );
                });

                ui.separator();

                ui.columns(2, |cols| {
                    // Left column: settings + queued tokens
                    cols[0].vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label("Paper:");
                            egui::ComboBox::from_id_salt("print_paper_cb")
                                .selected_text(self.config.paper.label())
                                .show_ui(ui, |ui| {
                                    for p in PaperSize::ALL {
                                        ui.selectable_value(&mut self.config.paper, p, p.label());
                                    }
                                });
                            ui.checkbox(&mut self.config.landscape, "Landscape");
                        });

                        ui.horizontal_wrapped(|ui| {
                            ui.label("Default Size:");
                            for &(label, mm) in PHYSICAL_SIZE_PRESETS_MM {
                                let short = label.split_whitespace().next().unwrap_or(label);
                                if ui
                                    .selectable_label(
                                        (self.config.default_size_mm - mm).abs() < 0.2,
                                        short,
                                    )
                                    .on_hover_text(label)
                                    .clicked()
                                {
                                    self.config.default_size_mm = mm;
                                }
                            }
                            ui.add(
                                egui::DragValue::new(&mut self.config.default_size_mm)
                                    .range(12.0..=150.0)
                                    .speed(0.5)
                                    .suffix(" mm"),
                            );
                        });

                        ui.horizontal_wrapped(|ui| {
                            ui.checkbox(&mut self.config.draw_cut_guides, "Cut / Fold Guides");
                            if self.config.mode == PrintLayoutMode::FlatTokens {
                                ui.label("Bleed:");
                                ui.add(
                                    egui::DragValue::new(&mut self.config.bleed_mm)
                                        .range(0.0..=3.0)
                                        .speed(0.1)
                                        .suffix(" mm"),
                                );
                            } else {
                                ui.checkbox(&mut self.config.silhouette_back, "Silhouette Back");
                            }
                        });

                        ui.separator();
                        ui.label(
                            RichText::new(format!(
                                "Tokens in Sheet ({} entries, {} total prints, {} page(s))",
                                self.entries.len(),
                                plan.slots.len(),
                                plan.page_count
                            ))
                            .strong(),
                        );

                        let mut remove_idx = None;
                        egui::ScrollArea::vertical()
                            .id_salt("print_entries_scroll")
                            .max_height(260.0)
                            .show(ui, |ui| {
                                if self.entries.is_empty() {
                                    ui.weak("Click '+ Current Token' or '+ Image Files...' to populate your sheet.");
                                }
                                for (idx, entry) in self.entries.iter_mut().enumerate() {
                                    ui.horizontal(|ui| {
                                        if let Some(ref tex) = entry.thumb {
                                            ui.image((tex.id(), Vec2::splat(32.0)));
                                        }
                                        ui.add(
                                            egui::TextEdit::singleline(&mut entry.name)
                                                .desired_width(110.0),
                                        );
                                        ui.label("×");
                                        ui.add(
                                            egui::DragValue::new(&mut entry.copies)
                                                .range(1..=48)
                                                .speed(0.2),
                                        );
                                        if ui.small_button("X").clicked() {
                                            remove_idx = Some(idx);
                                        }
                                    });
                                }
                            });
                        if let Some(i) = remove_idx {
                            self.entries.remove(i);
                        }

                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(
                                    !self.busy && !self.entries.is_empty(),
                                    egui::Button::new(RichText::new("Export 300 DPI PDF...").strong()),
                                )
                                .clicked()
                            {
                                self.busy = true;
                                let tx = self.tx.clone();
                                let dir = self.last_dir.clone();
                                let def_name = match self.config.mode {
                                    PrintLayoutMode::FlatTokens => "token_sheet.pdf",
                                    PrintLayoutMode::PaperStandees => "paper_standees.pdf",
                                };
                                let ctx_clone = ctx.clone();
                                std::thread::spawn(move || {
                                    let path = tokentool_platform::pick_save_pdf(
                                        dir.as_deref(),
                                        def_name,
                                    );
                                    let _ = tx.send(PrintAsyncMsg::PickedSavePdf(path));
                                    ctx_clone.request_repaint();
                                });
                            }
                            if let Some(ref pdf_path) = self.last_exported_pdf {
                                if ui.button("Open PDF").clicked() {
                                    tokentool_platform::open_url(&pdf_path.to_string_lossy());
                                }
                            }
                        });

                        if let Some(ref msg) = self.status {
                            ui.label(
                                RichText::new(msg)
                                    .small()
                                    .color(Color32::from_rgb(130, 220, 155)),
                            );
                        }
                    });

                    // Right column: live Page 1 layout diagram
                    cols[1].vertical_centered(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "Page 1 Preview ({:.0} × {:.0} mm)",
                                plan.page_w_mm, plan.page_h_mm
                            ))
                            .strong(),
                        );
                        let max_w = 310.0f32;
                        let max_h = 390.0f32;
                        let scale = (max_w / plan.page_w_mm).min(max_h / plan.page_h_mm);
                        let pw = plan.page_w_mm * scale;
                        let ph = plan.page_h_mm * scale;

                        let (rect, _) = ui.allocate_exact_size(Vec2::new(pw, ph), egui::Sense::hover());
                        let painter = ui.painter_at(rect);
                        painter.rect_filled(rect, 2.0, Color32::WHITE);
                        painter.rect_stroke(
                            rect,
                            2.0,
                            Stroke::new(1.0_f32, Color32::from_gray(80)),
                            StrokeKind::Inside,
                        );

                        // Margin guide
                        let m = self.config.margin_mm * scale;
                        painter.rect_stroke(
                            rect.shrink(m),
                            0.0,
                            Stroke::new(0.6_f32, Color32::from_rgb(190, 210, 235)),
                            StrokeKind::Inside,
                        );

                        for slot in plan.slots.iter().filter(|s| s.page_index == 0) {
                            let srect = Rect::from_min_size(
                                Pos2::new(rect.left() + slot.x_mm * scale, rect.top() + slot.y_mm * scale),
                                Vec2::new(slot.w_mm * scale, slot.h_mm * scale),
                            );
                            if let Some(entry) = self.entries.get(slot.item_index) {
                                if let Some(ref tex) = entry.thumb {
                                    let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                                    match self.config.mode {
                                        PrintLayoutMode::FlatTokens => {
                                            painter.image(tex.id(), srect, uv, Color32::WHITE);
                                            painter.circle_stroke(
                                                srect.center(),
                                                srect.width().min(srect.height()) * 0.48,
                                                Stroke::new(0.8_f32, Color32::from_gray(130)),
                                            );
                                        }
                                        PrintLayoutMode::PaperStandees => {
                                            let base_px = self.config.standee_base_mm * scale;
                                            let mid_y = srect.center().y;
                                            // Base tabs
                                            painter.rect_filled(
                                                Rect::from_min_max(
                                                    srect.min,
                                                    Pos2::new(srect.max.x, srect.min.y + base_px),
                                                ),
                                                0.0,
                                                Color32::from_rgb(40, 44, 52),
                                            );
                                            painter.rect_filled(
                                                Rect::from_min_max(
                                                    Pos2::new(srect.min.x, srect.max.y - base_px),
                                                    srect.max,
                                                ),
                                                0.0,
                                                Color32::from_rgb(40, 44, 52),
                                            );
                                            // Upright front art (lower half)
                                            let front_rect = Rect::from_min_max(
                                                Pos2::new(srect.min.x + 1.0, mid_y + 1.0),
                                                Pos2::new(srect.max.x - 1.0, srect.max.y - base_px - 1.0),
                                            );
                                            painter.image(tex.id(), front_rect, uv, Color32::WHITE);
                                            // Flipped back art (upper half)
                                            let back_rect = Rect::from_min_max(
                                                Pos2::new(srect.min.x + 1.0, srect.min.y + base_px + 1.0),
                                                Pos2::new(srect.max.x - 1.0, mid_y - 1.0),
                                            );
                                            let tint = if self.config.silhouette_back {
                                                Color32::from_rgb(35, 38, 46)
                                            } else {
                                                Color32::WHITE
                                            };
                                            painter.image(
                                                tex.id(),
                                                back_rect,
                                                Rect::from_min_max(Pos2::new(0.0, 1.0), Pos2::new(1.0, 0.0)),
                                                tint,
                                            );
                                            painter.rect_stroke(
                                                srect,
                                                0.0,
                                                Stroke::new(0.8_f32, Color32::from_gray(110)),
                                                StrokeKind::Inside,
                                            );
                                            painter.line_segment(
                                                [Pos2::new(srect.left(), mid_y), Pos2::new(srect.right(), mid_y)],
                                                Stroke::new(0.8_f32, Color32::from_rgb(200, 80, 80)),
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    });
                });
            });

        self.open = open;
        self.open
    }
}
