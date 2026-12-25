use crate::icons::{AppIcon, IconAtlas};
use crate::state::rgba_to_texture;
use crate::theme;
use crate::widgets;
use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2};
use image::RgbaImage;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
#[cfg(not(target_arch = "wasm32"))]
use tokentool_pdf::export_printable_pdf;
#[cfg(target_arch = "wasm32")]
use tokentool_pdf::export_printable_pdf_bytes;
use tokentool_pdf::{
    compute_print_layout_specs, PaperSize, PrintLayoutMode, PrintSheetConfig, PrintSheetItem,
    PrintSlotSpec, PHYSICAL_SIZE_PRESETS_MM,
};

struct PrintUiEntry {
    name: String,
    image: RgbaImage,
    copies: u32,
    custom_size_mm: Option<f32>,
    thumb: Option<TextureHandle>,
}

#[allow(dead_code)]
enum PrintAsyncMsg {
    PickedFiles(Vec<PathBuf>),
    WebPickedFiles(Vec<(String, Vec<u8>)>),
    PickedSavePdf(Option<PathBuf>),
    ExportDone(Result<(usize, usize, PathBuf), String>),
}

pub struct PrintSheetState {
    entries: Vec<PrintUiEntry>,
    pub config: PrintSheetConfig,
    pub preview_page: usize,
    busy: bool,
    status: Option<String>,
    last_exported_pdf: Option<PathBuf>,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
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
            preview_page: 0,
            busy: false,
            status: None,
            last_exported_pdf: None,
            last_dir,
            tx,
            rx,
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
        self.preview_page = 0;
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

    pub fn pick_files_async(&mut self, ctx: &egui::Context) {
        if self.busy {
            return;
        }
        self.busy = true;
        let tx = self.tx.clone();
        let ctx_clone = ctx.clone();
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(async move {
            let files = tokentool_platform::pick_open_files_bytes(
                "Select Tokens / Art for Print Sheet",
                "Images",
                &["png", "jpg", "jpeg", "jfif", "webp", "gif", "bmp"],
                true,
            )
            .await;
            let _ = tx.send(PrintAsyncMsg::WebPickedFiles(files));
            ctx_clone.request_repaint();
        });
        #[cfg(not(target_arch = "wasm32"))]
        {
            let dir = self.last_dir.clone();
            std::thread::spawn(move || {
                let files = tokentool_platform::pick_open_images_multi(
                    "Select Tokens / Art for Print Sheet",
                    dir.as_deref(),
                );
                let _ = tx.send(PrintAsyncMsg::PickedFiles(files));
                ctx_clone.request_repaint();
            });
        }
    }

    pub fn pick_save_pdf_async(&mut self, ctx: &egui::Context) {
        if self.busy || self.entries.is_empty() {
            return;
        }
        let def_name = match self.config.mode {
            PrintLayoutMode::FlatTokens => "token_sheet.pdf",
            PrintLayoutMode::PaperStandees => "paper_standees.pdf",
        };
        #[cfg(target_arch = "wasm32")]
        {
            let _ = ctx;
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
            match export_printable_pdf_bytes(&items, &self.config) {
                Ok((pages, slots, bytes)) => {
                    match tokentool_platform::download_bytes(def_name, "application/pdf", &bytes) {
                        Ok(()) => {
                            self.status = Some(format!(
                                "Downloaded {slots} item(s) across {pages} page(s) ({def_name})"
                            ));
                        }
                        Err(e) => self.status = Some(format!("PDF download error: {e}")),
                    }
                }
                Err(e) => self.status = Some(format!("PDF encode error: {e}")),
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.busy = true;
            let tx = self.tx.clone();
            let dir = self.last_dir.clone();
            let ctx_clone = ctx.clone();
            std::thread::spawn(move || {
                let path = tokentool_platform::pick_save_pdf(dir.as_deref(), def_name);
                let _ = tx.send(PrintAsyncMsg::PickedSavePdf(path));
                ctx_clone.request_repaint();
            });
        }
    }

    /// Docked 300 DPI Print Sheet & Folded Standees workspace (`WorkspaceMode::Print`).
    /// Returns `true` if the user clicked `Add Current` (caller renders full-resolution export token!).
    pub fn show_embedded(
        &mut self,
        ui: &mut Ui,
        icons: &mut IconAtlas,
        i18n: &tokentool_assets::I18n,
        has_current_token: bool,
    ) -> bool {
        let mut add_current_requested = false;
        let ctx = ui.ctx().clone();

        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                PrintAsyncMsg::PickedFiles(files) => {
                    self.busy = false;
                    #[cfg(not(target_arch = "wasm32"))]
                    {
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
                    #[cfg(target_arch = "wasm32")]
                    let _ = files;
                }
                PrintAsyncMsg::WebPickedFiles(files) => {
                    self.busy = false;
                    let mut added = 0usize;
                    for (fname, bytes) in files {
                        if let Ok(img) = tokentool_core::decode_rgba_from_bytes(&bytes) {
                            let stem = std::path::Path::new(&fname)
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
                    #[cfg(not(target_arch = "wasm32"))]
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
                    #[cfg(target_arch = "wasm32")]
                    {
                        let _ = path_opt;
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

        for (idx, e) in self.entries.iter_mut().enumerate() {
            if e.thumb.is_none() {
                let small = image::imageops::thumbnail(&e.image, 64, 64);
                e.thumb = Some(rgba_to_texture(&ctx, &format!("print_thumb_{idx}"), &small));
            }
        }

        // Zero-copy layout calculation (never clone full-resolution RgbaImages at 60 FPS!)
        let plan_specs: Vec<PrintSlotSpec> = self
            .entries
            .iter()
            .map(|e| PrintSlotSpec {
                copies: e.copies,
                size_mm: e.custom_size_mm,
            })
            .collect();
        let plan = compute_print_layout_specs(&plan_specs, &self.config);
        let max_page = plan.page_count.saturating_sub(1);
        if self.preview_page > max_page {
            self.preview_page = max_page;
        }

        let total = ui.available_rect_before_wrap();
        let left_w = 374.0_f32.min(total.width() * 0.42);
        let right_w = (total.width() - left_w).max(320.0);

        let left_rect = Rect::from_min_size(total.min, Vec2::new(left_w, total.height()));
        let right_rect = Rect::from_min_size(
            Pos2::new(left_rect.right(), total.top()),
            Vec2::new(right_w, total.height()),
        );

        ui.painter().rect_filled(left_rect, 0.0, theme::BG_PANEL);
        ui.painter().line_segment(
            [left_rect.right_top(), left_rect.right_bottom()],
            Stroke::new(1.0_f32, theme::DIVIDER),
        );

        // LEFT PANEL: Sheet Layout Settings + Mixed-Size Token Queue
        let mut left_ui = ui.new_child(egui::UiBuilder::new().max_rect(left_rect));
        widgets::panel_header(
            &mut left_ui,
            i18n.t("PRINT SHEET & STANDEES (300 DPI)"),
            |ui| {
                ui.label(
                    RichText::new(format!(
                        "{} {} • {} {}",
                        plan.slots.len(),
                        if i18n.is_pt_br() { "espaços" } else { "slots" },
                        plan.page_count,
                        if i18n.is_pt_br() { "pág." } else { "pp" }
                    ))
                    .size(10.0)
                    .monospace()
                    .color(theme::TEXT_DIM),
                );
            },
        );

        egui::ScrollArea::vertical()
            .id_salt("print_left_scroll")
            .auto_shrink([false, false])
            .show(&mut left_ui, |ui| {
                widgets::collapsible_section(ui, "pr_layout_sec", i18n.t("Layout & Paper"), true, |ui| {
                    // Mode segmented switch
                    egui::Frame::NONE
                        .fill(theme::BG_INPUT)
                        .stroke(Stroke::new(1.0_f32, theme::DIVIDER))
                        .corner_radius(theme::RADIUS)
                        .inner_margin(egui::Margin::same(1))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 1.0;
                                let half = (ui.available_width() - 2.0) * 0.5;
                                if widgets::segmented_item(
                                    ui,
                                    i18n.t("Flat Tokens"),
                                    self.config.mode == PrintLayoutMode::FlatTokens,
                                    half,
                                )
                                .clicked()
                                {
                                    self.config.mode = PrintLayoutMode::FlatTokens;
                                }
                                if widgets::segmented_item(
                                    ui,
                                    i18n.t("Folded Standees"),
                                    self.config.mode == PrintLayoutMode::PaperStandees,
                                    half,
                                )
                                .clicked()
                                {
                                    self.config.mode = PrintLayoutMode::PaperStandees;
                                }
                            });
                        });

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(i18n.t("Paper")).size(11.0).color(theme::TEXT_DIM));
                        egui::ComboBox::from_id_salt("print_paper_cb")
                            .selected_text(i18n.t(self.config.paper.label()))
                            .width(150.0)
                            .show_ui(ui, |ui| {
                                for p in PaperSize::ALL {
                                    ui.selectable_value(&mut self.config.paper, p, i18n.t(p.label()));
                                }
                            });
                        ui.checkbox(&mut self.config.landscape, i18n.t("Landscape"));
                    });

                    ui.add_space(5.0);
                    ui.label(
                        RichText::new(i18n.t("Default Physical Base Size"))
                            .size(10.5)
                            .color(theme::TEXT_DIM),
                    );
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for &(label, mm) in PHYSICAL_SIZE_PRESETS_MM {
                            let loc_label = i18n.t(label);
                            let short = loc_label.split_whitespace().next().unwrap_or(loc_label);
                            if widgets::desktop_button(
                                ui,
                                short,
                                (self.config.default_size_mm - mm).abs() < 0.2,
                            )
                            .on_hover_text(loc_label)
                            .clicked()
                            {
                                self.config.default_size_mm = mm;
                            }
                        }
                    });
                    ui.add_space(4.0);
                    widgets::scrub_bar_f32(
                        ui,
                        "pr_def_mm",
                        i18n.t("Custom Base"),
                        &mut self.config.default_size_mm,
                        12.0..=150.0,
                        " mm",
                        1,
                    );

                    ui.add_space(5.0);
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.config.draw_cut_guides, i18n.t("Cut / Fold Guides"));
                        if self.config.mode == PrintLayoutMode::PaperStandees {
                            ui.checkbox(
                                &mut self.config.silhouette_back,
                                i18n.t("Silhouette Back"),
                            );
                        }
                    });
                    if self.config.mode == PrintLayoutMode::FlatTokens {
                        ui.add_space(3.0);
                        widgets::scrub_bar_f32(
                            ui,
                            "pr_bleed",
                            i18n.t("Print Bleed"),
                            &mut self.config.bleed_mm,
                            0.0..=3.0,
                            " mm",
                            1,
                        );
                    }
                    ui.add_space(3.0);
                    widgets::scrub_bar_f32(
                        ui,
                        "pr_margin",
                        i18n.t("Page Margin"),
                        &mut self.config.margin_mm,
                        3.0..=30.0,
                        " mm",
                        1,
                    );
                    ui.add_space(3.0);
                    widgets::scrub_bar_f32(
                        ui,
                        "pr_gap",
                        i18n.t("Token Gap"),
                        &mut self.config.gap_mm,
                        0.0..=15.0,
                        " mm",
                        1,
                    );
                });

                widgets::collapsible_section(
                    ui,
                    "pr_queue_sec",
                    &if i18n.is_pt_br() {
                        format!("Fila de Tokens ({} itens)", self.entries.len())
                    } else {
                        format!("Token Queue ({} items)", self.entries.len())
                    },
                    true,
                    |ui| {
                        let mut remove_idx = None;
                        if self.entries.is_empty() {
                            ui.label(
                                RichText::new(i18n.t(
                                    "Click Add Current Token or Add Images above to populate your printable sheet.",
                                ))
                                .size(11.0)
                                .color(theme::TEXT_MUTED),
                            );
                        } else {
                            for (idx, entry) in self.entries.iter_mut().enumerate() {
                                egui::Frame::NONE
                                    .fill(theme::BG_SECTION)
                                    .stroke(Stroke::new(1.0_f32, theme::DIVIDER))
                                    .corner_radius(theme::RADIUS_SM)
                                    .inner_margin(egui::Margin::symmetric(6, 5))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            if let Some(ref tex) = entry.thumb {
                                                ui.image((tex.id(), Vec2::splat(30.0)));
                                            }
                                            ui.add(
                                                egui::TextEdit::singleline(&mut entry.name)
                                                    .desired_width(108.0),
                                            );
                                            // Per-item physical size override (mixed sizes on 1 sheet!)
                                            let sz_label = match entry.custom_size_mm {
                                                None => i18n.t("Default").to_string(),
                                                Some(mm) => format!("{mm:.0}mm"),
                                            };
                                            egui::ComboBox::from_id_salt(("pr_sz_cb", idx))
                                                .selected_text(sz_label)
                                                .width(68.0)
                                                .show_ui(ui, |ui| {
                                                    if ui
                                                        .selectable_label(
                                                            entry.custom_size_mm.is_none(),
                                                            i18n.t("Default"),
                                                        )
                                                        .clicked()
                                                    {
                                                        entry.custom_size_mm = None;
                                                    }
                                                    for &(lbl, mm) in PHYSICAL_SIZE_PRESETS_MM {
                                                        let sel = entry
                                                            .custom_size_mm
                                                            .map(|v| (v - mm).abs() < 0.2)
                                                            .unwrap_or(false);
                                                        if ui
                                                            .selectable_label(sel, i18n.t(lbl))
                                                            .clicked()
                                                        {
                                                            entry.custom_size_mm = Some(mm);
                                                        }
                                                    }
                                                });
                                            ui.label(
                                                RichText::new("×")
                                                    .size(11.0)
                                                    .color(theme::TEXT_DIM),
                                            );
                                            ui.add(
                                                egui::DragValue::new(&mut entry.copies)
                                                    .range(1..=48)
                                                    .speed(0.2),
                                            );
                                            if widgets::icon_button(
                                                ui,
                                                icons,
                                                AppIcon::Close,
                                                20.0,
                                                10.0,
                                                false,
                                                true,
                                                i18n.t("Remove token"),
                                            )
                                            .clicked()
                                            {
                                                remove_idx = Some(idx);
                                            }
                                        });
                                    });
                                ui.add_space(4.0);
                            }
                        }
                        if let Some(i) = remove_idx {
                            self.entries.remove(i);
                        }

                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if widgets::icon_text_button(
                                ui,
                                icons,
                                AppIcon::Add,
                                i18n.t("Add Current"),
                                false,
                                false,
                                has_current_token,
                            )
                            .clicked()
                            {
                                add_current_requested = true;
                            }
                            if let Some(ref pdf_path) = self.last_exported_pdf {
                                if widgets::icon_text_button(
                                    ui,
                                    icons,
                                    AppIcon::Doc,
                                    i18n.t("Open Last PDF"),
                                    false,
                                    false,
                                    true,
                                )
                                .clicked()
                                {
                                    tokentool_platform::open_url(&pdf_path.to_string_lossy());
                                }
                            }
                        });

                        if let Some(ref msg) = self.status {
                            ui.add_space(5.0);
                            ui.label(RichText::new(msg).size(10.5).color(theme::status_color(msg)));
                        }
                    },
                );
            });

        // CENTER / RIGHT: Full-Canvas True-Scale Desk Preview + Assembly Notes
        let mut desk_ui = ui.new_child(egui::UiBuilder::new().max_rect(right_rect));
        widgets::panel_header(
            &mut desk_ui,
            &if i18n.is_pt_br() {
                format!(
                    "PRÉVIA EM ESCALA REAL ({:.0} × {:.0} MM)",
                    plan.page_w_mm, plan.page_h_mm
                )
            } else {
                format!(
                    "TRUE-SCALE PREVIEW ({:.0} × {:.0} MM)",
                    plan.page_w_mm, plan.page_h_mm
                )
            },
            |ui| {
                if widgets::icon_button(
                    ui,
                    icons,
                    AppIcon::Next,
                    20.0,
                    11.0,
                    false,
                    self.preview_page < max_page,
                    i18n.t("Next page"),
                )
                .clicked()
                {
                    self.preview_page += 1;
                }
                ui.label(
                    RichText::new(format!(
                        "{} {} / {}",
                        if i18n.is_pt_br() { "Página" } else { "Page" },
                        self.preview_page + 1,
                        plan.page_count.max(1)
                    ))
                    .size(10.5)
                    .monospace()
                    .color(theme::TEXT),
                );
                if widgets::icon_button(
                    ui,
                    icons,
                    AppIcon::Prev,
                    20.0,
                    11.0,
                    false,
                    self.preview_page > 0,
                    i18n.t("Previous page"),
                )
                .clicked()
                {
                    self.preview_page = self.preview_page.saturating_sub(1);
                }
            },
        );

        let notes_h = 54.0;
        let sheet_area_h = (desk_ui.available_height() - notes_h - 18.0).max(200.0);
        let sheet_area_w = (desk_ui.available_width() - 32.0).max(200.0);

        desk_ui.vertical_centered(|ui| {
            ui.add_space(12.0);
            let scale = (sheet_area_w / plan.page_w_mm).min(sheet_area_h / plan.page_h_mm);
            let pw = (plan.page_w_mm * scale).max(120.0);
            let ph = (plan.page_h_mm * scale).max(120.0);

            let (rect, _) = ui.allocate_exact_size(Vec2::new(pw, ph), Sense::hover());
            let painter = ui.painter_at(rect);

            // Subtle sheet shadow & white paper surface
            painter.rect_filled(
                rect.translate(Vec2::new(4.0, 5.0)),
                2.0,
                Color32::from_black_alpha(110),
            );
            painter.rect_filled(rect, 2.0, Color32::WHITE);
            painter.rect_stroke(
                rect,
                2.0,
                Stroke::new(1.0_f32, Color32::from_gray(90)),
                StrokeKind::Inside,
            );

            // Margin guide
            let m = self.config.margin_mm * scale;
            painter.rect_stroke(
                rect.shrink(m),
                0.0,
                Stroke::new(0.7_f32, Color32::from_rgb(180, 205, 232)),
                StrokeKind::Inside,
            );

            for slot in plan.slots.iter().filter(|s| s.page_index == self.preview_page) {
                let srect = Rect::from_min_size(
                    Pos2::new(
                        rect.left() + slot.x_mm * scale,
                        rect.top() + slot.y_mm * scale,
                    ),
                    Vec2::new(slot.w_mm * scale, slot.h_mm * scale),
                );
                if let Some(entry) = self.entries.get(slot.item_index) {
                    if let Some(ref tex) = entry.thumb {
                        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                        match self.config.mode {
                            PrintLayoutMode::FlatTokens => {
                                painter.image(tex.id(), srect, uv, Color32::WHITE);
                                if self.config.draw_cut_guides {
                                    painter.circle_stroke(
                                        srect.center(),
                                        srect.width().min(srect.height()) * 0.48,
                                        Stroke::new(0.9_f32, Color32::from_gray(125)),
                                    );
                                }
                            }
                            PrintLayoutMode::PaperStandees => {
                                let base_px = slot.standee_base_mm * scale;
                                let mid_y = srect.center().y;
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
                                let front_rect = Rect::from_min_max(
                                    Pos2::new(srect.min.x + 1.0, mid_y + 1.0),
                                    Pos2::new(srect.max.x - 1.0, srect.max.y - base_px - 1.0),
                                );
                                painter.image(tex.id(), front_rect, uv, Color32::WHITE);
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
                                    [
                                        Pos2::new(srect.left(), mid_y),
                                        Pos2::new(srect.right(), mid_y),
                                    ],
                                    Stroke::new(0.9_f32, Color32::from_rgb(205, 75, 75)),
                                );
                            }
                        }
                    }
                }
            }
        });

        // Bottom Assembly Notes box
        egui::Frame::NONE
            .fill(theme::BG_PANEL)
            .stroke(Stroke::new(1.0_f32, theme::DIVIDER))
            .inner_margin(egui::Margin::symmetric(14, 8))
            .show(&mut desk_ui, |ui| {
                let note = match self.config.mode {
                    PrintLayoutMode::FlatTokens => i18n.t(
                        "Assembly Notes: Print at 100% Actual Size (disable 'Fit to Page'). Use a 1-inch (25.4mm) circle punch or craft knife along the gray cut rings; glue onto washer or chipboard bases.",
                    ),
                    PrintLayoutMode::PaperStandees => i18n.t(
                        "Assembly Notes: Print at 100% Actual Size on 200+ gsm cardstock. Cut outer borders, score & fold the red top crease in half, then fold the dark bottom tabs outward and tape or clip into a standee base.",
                    ),
                };
                ui.label(RichText::new(note).size(10.5).color(theme::TEXT_DIM));
            });

        add_current_requested
    }
}
