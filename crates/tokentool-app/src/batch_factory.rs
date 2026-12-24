use crate::sidebar::format_combo;
use crate::state::rgba_to_texture;
use egui::{Color32, RichText, TextureHandle, Vec2};
use image::RgbaImage;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use tokentool_core::{
    compose_token, load_overlay, run_batch_export, smart_auto_frame, BatchInputItem,
    BatchOutputTarget, LayerTransform, LoadedOverlay, OutputImageFormat, SmartFrameFocus,
    TokenComposition,
};
use walkdir::WalkDir;

struct BatchUiEntry {
    name: String,
    portrait: RgbaImage,
    transform: LayerTransform,
    fill_frame: bool,
    preview_tex: Option<TextureHandle>,
    preview_dirty: bool,
}

enum BatchAsyncMsg {
    PickedFiles(Vec<PathBuf>),
    PickedFolder(Option<PathBuf>),
    PickedExportDir(Option<PathBuf>),
    PickedExportZip(Option<PathBuf>),
    ExportDone(Result<(usize, String), String>),
}

pub struct BatchFactoryState {
    entries: Vec<BatchUiEntry>,
    pub output_format: OutputImageFormat,
    pub default_fill: bool,
    pub open: bool,
    pub status: Option<String>,
    busy: bool,
    last_dir: Option<PathBuf>,
    rx: Receiver<BatchAsyncMsg>,
    tx: Sender<BatchAsyncMsg>,
    last_style_hash: u64,
}

impl BatchFactoryState {
    pub fn new(output_format: OutputImageFormat, last_dir: Option<PathBuf>) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            entries: Vec::new(),
            output_format,
            default_fill: true,
            open: true,
            status: None,
            busy: false,
            last_dir,
            rx,
            tx,
            last_style_hash: 0,
        }
    }

    pub fn push_images(
        &mut self,
        images: Vec<(String, RgbaImage)>,
        frame_w: u32,
        frame_h: u32,
    ) {
        let fill = self.default_fill;
        for (name, portrait) in images {
            let tf = LayerTransform::fit_to_frame(
                portrait.width(),
                portrait.height(),
                frame_w,
                frame_h,
                fill,
            );
            self.entries.push(BatchUiEntry {
                name,
                portrait,
                transform: tf,
                fill_frame: fill,
                preview_tex: None,
                preview_dirty: true,
            });
        }
    }

    fn push_paths(&mut self, paths: Vec<PathBuf>, frame_w: u32, frame_h: u32) {
        let mut loaded = Vec::new();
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
            }
        }
        let count = loaded.len();
        self.push_images(loaded, frame_w, frame_h);
        if count > 0 {
            self.status = Some(format!("Loaded {count} image(s) into batch queue."));
        }
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        active_comp: &TokenComposition,
        active_overlay: Option<&LoadedOverlay>,
        active_background: Option<&RgbaImage>,
    ) -> bool {
        let fw = active_comp.overlay_width.max(1);
        let fh = active_comp.overlay_height.max(1);

        // Detect if the main editor's overlay/tint/effects changed and mark previews dirty
        let style_hash = compute_style_fingerprint(active_comp);
        if style_hash != self.last_style_hash {
            self.last_style_hash = style_hash;
            for e in &mut self.entries {
                e.preview_dirty = true;
            }
        }

        // Poll async dialog / export worker
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                BatchAsyncMsg::PickedFiles(files) => {
                    self.busy = false;
                    if let Some(first) = files.first().and_then(|p| p.parent()) {
                        self.last_dir = Some(first.to_path_buf());
                    }
                    self.push_paths(files, fw, fh);
                }
                BatchAsyncMsg::PickedFolder(dir_opt) => {
                    self.busy = false;
                    if let Some(dir) = dir_opt {
                        self.last_dir = Some(dir.clone());
                        let mut files = Vec::new();
                        for entry in WalkDir::new(&dir).max_depth(3).into_iter().filter_map(Result::ok) {
                            let p = entry.path();
                            if p.is_file() && is_batch_image(p) {
                                files.push(p.to_path_buf());
                            }
                        }
                        files.sort();
                        self.push_paths(files, fw, fh);
                    }
                }
                BatchAsyncMsg::PickedExportDir(dir_opt) => {
                    if let Some(dir) = dir_opt {
                        self.last_dir = Some(dir.clone());
                        self.start_export(
                            ctx,
                            active_comp,
                            active_overlay,
                            active_background,
                            BatchOutputTarget::Directory(dir),
                        );
                    } else {
                        self.busy = false;
                    }
                }
                BatchAsyncMsg::PickedExportZip(zip_opt) => {
                    if let Some(zip_path) = zip_opt {
                        if let Some(p) = zip_path.parent() {
                            self.last_dir = Some(p.to_path_buf());
                        }
                        self.start_export(
                            ctx,
                            active_comp,
                            active_overlay,
                            active_background,
                            BatchOutputTarget::ZipArchive(zip_path),
                        );
                    } else {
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

        // Render up to 3 small 96px previews per frame so UI stays butter-smooth
        let mut rendered_this_frame = 0;
        for (idx, entry) in self.entries.iter_mut().enumerate() {
            if entry.preview_dirty {
                let mut preview_comp = active_comp.clone();
                let scale = 96.0 / fw.max(fh) as f64;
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

                let img = compose_token(
                    &preview_comp,
                    active_overlay,
                    active_background,
                    Some(&entry.portrait),
                    (preview_comp.overlay_width, preview_comp.overlay_height),
                );
                entry.preview_tex =
                    Some(rgba_to_texture(ctx, &format!("batch_prev_{idx}"), &img));
                entry.preview_dirty = false;
                rendered_this_frame += 1;
                if rendered_this_frame >= 3 {
                    ctx.request_repaint();
                    break;
                }
            }
        }

        let mut open = self.open;
        egui::Window::new("Batch Token Factory")
            .id(egui::Id::new("tokentool_batch_factory_win"))
            .open(&mut open)
            .resizable(true)
            .collapsible(false)
            .default_size([780.0, 540.0])
            .min_size([520.0, 360.0])
            .show(ctx, |ui| {
                // Accept drag-and-drop directly onto Batch Factory
                if ui.rect_contains_pointer(ui.max_rect()) {
                    let dropped = ctx.input(|i| i.raw.dropped_files.clone());
                    if !dropped.is_empty() {
                        let paths: Vec<PathBuf> = dropped
                            .into_iter()
                            .filter_map(|df| df.path)
                            .filter(|p| p.is_file() && is_batch_image(p))
                            .collect();
                        if !paths.is_empty() {
                            self.push_paths(paths, fw, fh);
                        }
                    }
                }

                // Top toolbar
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(!self.busy, egui::Button::new("+ Add Images"))
                        .clicked()
                    {
                        self.busy = true;
                        let init = self.last_dir.clone();
                        let tx = self.tx.clone();
                        let ctx_c = ctx.clone();
                        std::thread::spawn(move || {
                            let files = tokentool_platform::pick_open_images_multi(
                                "Select Batch Portrait Images",
                                init.as_deref(),
                            );
                            let _ = tx.send(BatchAsyncMsg::PickedFiles(files));
                            ctx_c.request_repaint();
                        });
                    }
                    if ui
                        .add_enabled(!self.busy, egui::Button::new("+ Add Folder"))
                        .clicked()
                    {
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
                    if ui
                        .add_enabled(!self.entries.is_empty() && !self.busy, egui::Button::new("Clear"))
                        .clicked()
                    {
                        self.entries.clear();
                    }

                    ui.separator();
                    if ui
                        .checkbox(&mut self.default_fill, "Auto-Fill Frame")
                        .on_hover_text("Checked = crop-fill frame; Unchecked = fit full image inside frame")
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

                    if ui
                        .add_enabled(!self.entries.is_empty() && !self.busy, egui::Button::new("Smart Frame All"))
                        .on_hover_text("Auto-detect character heads/faces across every queued portrait")
                        .clicked()
                    {
                        for e in &mut self.entries {
                            let res = smart_auto_frame(
                                &e.portrait,
                                None,
                                fw,
                                fh,
                                SmartFrameFocus::PortraitHead,
                            );
                            e.transform = res.transform;
                            e.preview_dirty = true;
                        }
                        self.status = Some(format!(
                            "Smart-framed {} portrait(s) on head/shoulders.",
                            self.entries.len()
                        ));
                    }

                    ui.label("Format:");
                    format_combo(ui, "batch_fmt_combo", &mut self.output_format);
                });

                if let Some(ref st) = self.status {
                    ui.label(RichText::new(st).small().color(Color32::LIGHT_GREEN));
                } else {
                    ui.weak(
                        "Uses your current overlay, border tint, shadow, effects, and badge settings. Drop images here or click + Add Images/Folder.",
                    );
                }

                ui.separator();

                // Scrollable contact sheet
                let grid_h = (ui.available_height() - 42.0).max(160.0);
                let mut remove_idx: Option<usize> = None;
                egui::ScrollArea::vertical()
                    .id_salt("batch_grid_scroll")
                    .max_height(grid_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if self.entries.is_empty() {
                            ui.centered_and_justified(|ui| {
                                ui.weak("Queue is empty. Add images/folder or send pages from the PDF Viewer.");
                            });
                            return;
                        }
                        ui.horizontal_wrapped(|ui| {
                            for (idx, entry) in self.entries.iter_mut().enumerate() {
                                let frame = egui::Frame::NONE
                                    .fill(Color32::from_rgb(36, 40, 48))
                                    .corner_radius(6.0)
                                    .inner_margin(egui::Margin::same(6));
                                frame.show(ui, |ui| {
                                    ui.set_width(126.0);
                                    ui.vertical_centered(|ui| {
                                        if let Some(ref tex) = entry.preview_tex {
                                            ui.image((tex.id(), Vec2::splat(96.0)));
                                        } else {
                                            ui.allocate_space(Vec2::splat(96.0));
                                        }
                                        ui.add(
                                            egui::TextEdit::singleline(&mut entry.name)
                                                .desired_width(114.0),
                                        );
                                        ui.horizontal(|ui| {
                                            if ui.small_button("Fit").clicked() {
                                                entry.fill_frame = false;
                                                entry.transform = LayerTransform::fit_to_frame(
                                                    entry.portrait.width(),
                                                    entry.portrait.height(),
                                                    fw,
                                                    fh,
                                                    false,
                                                );
                                                entry.preview_dirty = true;
                                            }
                                            if ui.small_button("Fill").clicked() {
                                                entry.fill_frame = true;
                                                entry.transform = LayerTransform::fit_to_frame(
                                                    entry.portrait.width(),
                                                    entry.portrait.height(),
                                                    fw,
                                                    fh,
                                                    true,
                                                );
                                                entry.preview_dirty = true;
                                            }
                                            if ui
                                                .small_button("Head")
                                                .on_hover_text("Smart Head Auto-Frame")
                                                .clicked()
                                            {
                                                entry.transform = smart_auto_frame(
                                                    &entry.portrait,
                                                    None,
                                                    fw,
                                                    fh,
                                                    SmartFrameFocus::PortraitHead,
                                                )
                                                .transform;
                                                entry.preview_dirty = true;
                                            }
                                            if ui.small_button("X").on_hover_text("Remove").clicked()
                                            {
                                                remove_idx = Some(idx);
                                            }
                                        });
                                    });
                                });
                            }
                        });
                    });

                if let Some(i) = remove_idx {
                    self.entries.remove(i);
                }

                ui.separator();

                // Bottom export bar
                ui.horizontal(|ui| {
                    ui.label(format!("{} token(s) queued", self.entries.len()));
                    if self.busy {
                        ui.spinner();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let can_export = !self.entries.is_empty() && !self.busy;
                        if ui
                            .add_enabled(can_export, egui::Button::new("Export to ZIP..."))
                            .clicked()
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
                        if ui
                            .add_enabled(can_export, egui::Button::new("Export to Folder..."))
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
                    });
                });
            });

        self.open = open;
        !self.open
    }

    fn start_export(
        &mut self,
        ctx: &egui::Context,
        active_comp: &TokenComposition,
        active_overlay: Option<&LoadedOverlay>,
        active_background: Option<&RgbaImage>,
        target: BatchOutputTarget,
    ) {
        let items: Vec<BatchInputItem> = self
            .entries
            .iter()
            .map(|e| BatchInputItem {
                name: e.name.clone(),
                portrait: e.portrait.clone(),
                transform: e.transform,
            })
            .collect();
        let comp = active_comp.clone();
        let overlay = active_overlay.cloned();
        let bg = active_background.cloned();
        let fmt = self.output_format;
        let dest_label = match &target {
            BatchOutputTarget::Directory(d) => d.display().to_string(),
            BatchOutputTarget::ZipArchive(z) => z.display().to_string(),
        };
        let tx = self.tx.clone();
        let ctx_c = ctx.clone();
        self.status = Some(format!("Exporting {} tokens in parallel...", items.len()));

        std::thread::spawn(move || {
            let res = run_batch_export(
                &items,
                &comp,
                overlay.as_ref(),
                bg.as_ref(),
                fmt,
                &target,
            )
            .map(|n| (n, dest_label))
            .map_err(|e| e.to_string());
            let _ = tx.send(BatchAsyncMsg::ExportDone(res));
            ctx_c.request_repaint();
        });
    }
}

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

fn compute_style_fingerprint(c: &TokenComposition) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    c.overlay_path.hash(&mut h);
    c.overlay_width.hash(&mut h);
    c.overlay_height.hash(&mut h);
    c.overlay_aspect_locked.hash(&mut h);
    c.overlay_opacity.to_bits().hash(&mut h);
    c.overlay_use_as_base.hash(&mut h);
    c.clip_portrait.hash(&mut h);
    c.background_color.hash(&mut h);
    c.overlay_tint.hue_shift_deg.to_bits().hash(&mut h);
    c.overlay_tint.saturation.to_bits().hash(&mut h);
    c.overlay_tint.brightness.to_bits().hash(&mut h);
    c.overlay_tint.tint_color.hash(&mut h);
    c.overlay_tint.inner_shadow_opacity.to_bits().hash(&mut h);
    c.badge.enabled.hash(&mut h);
    c.badge.text.hash(&mut h);
    c.portrait_effects.grayscale.hash(&mut h);
    c.portrait_effects.invert.hash(&mut h);
    c.portrait_effects.tint_color.hash(&mut h);
    h.finish()
}
