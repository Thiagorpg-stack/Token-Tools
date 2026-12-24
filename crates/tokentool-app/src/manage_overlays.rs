use crate::state::{rgba_to_texture, scan_overlay_tree, OverlayDirNode};
use egui::{Color32, RichText, Sense, TextureHandle, Vec2};
use image::{Rgba, RgbaImage};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use tokentool_core::{
    is_supported_overlay_path, load_overlay, unique_file_path, LoadedOverlay, OverlayThumbCache,
};
use walkdir::WalkDir;

enum MgrAsyncEvent {
    PickedOverlays(Vec<PathBuf>),
    RestoredDefaults(Result<usize, String>),
    LoadedThumb(PathBuf, RgbaImage),
}

pub struct ManageOverlaysState {
    pub overlays_root: PathBuf,
    pub thumb_cache_dir: PathBuf,
    pub tree: OverlayDirNode,
    pub current_dir: PathBuf,
    pub files_in_dir: Vec<PathBuf>,
    pub local_thumbs: HashMap<PathBuf, TextureHandle>,
    pub selected_files: HashSet<PathBuf>,
    pub detail_overlay: Option<LoadedOverlay>,
    pub detail_overlay_tex: Option<TextureHandle>,
    pub detail_mask_tex: Option<TextureHandle>,
    pub last_import_dir: Option<PathBuf>,

    // Dialog / modal states
    pub show_new_folder_prompt: bool,
    pub new_folder_name: String,
    pub confirm_delete_files: bool,
    pub confirm_delete_folder: bool,
    pub confirm_restore_defaults: bool,
    pub status: Option<String>,
    pub open: bool,
    pub modified: bool,

    // Non-blocking worker events (file picker, restore defaults, extra thumbs)
    async_rx: Receiver<MgrAsyncEvent>,
    async_tx: mpsc::Sender<MgrAsyncEvent>,
    busy_dialog: bool,
    requested_thumbs: HashSet<PathBuf>,
}

impl ManageOverlaysState {
    pub fn new(overlays_root: PathBuf, thumb_cache_dir: PathBuf) -> Self {
        let tree = scan_overlay_tree(&overlays_root);
        let (async_tx, async_rx) = mpsc::channel();
        let mut st = Self {
            current_dir: overlays_root.clone(),
            overlays_root,
            thumb_cache_dir,
            tree,
            files_in_dir: Vec::new(),
            local_thumbs: HashMap::new(),
            selected_files: HashSet::new(),
            detail_overlay: None,
            detail_overlay_tex: None,
            detail_mask_tex: None,
            last_import_dir: None,
            show_new_folder_prompt: false,
            new_folder_name: String::new(),
            confirm_delete_files: false,
            confirm_delete_folder: false,
            confirm_restore_defaults: false,
            status: None,
            open: true,
            modified: false,
            async_rx,
            async_tx,
            busy_dialog: false,
            requested_thumbs: HashSet::new(),
        };
        st.reload_current_dir();
        st
    }

    pub fn reload_tree(&mut self) {
        self.tree = scan_overlay_tree(&self.overlays_root);
        if !self.current_dir.is_dir() {
            self.current_dir = self.overlays_root.clone();
        }
        self.reload_current_dir();
    }

    pub fn reload_current_dir(&mut self) {
        self.selected_files.clear();
        self.detail_overlay = None;
        self.detail_overlay_tex = None;
        self.detail_mask_tex = None;

        let mut files = Vec::new();
        if let Ok(rd) = fs::read_dir(&self.current_dir) {
            for e in rd.filter_map(Result::ok) {
                let p = e.path();
                if p.is_file() && is_supported_overlay_path(&p) {
                    files.push(p);
                }
            }
        }
        files.sort();
        self.files_in_dir = files;
    }

    fn load_details(&mut self, ctx: &egui::Context, path: &Path) {
        if let Ok(ov) = load_overlay(path) {
            let ov_tex = rgba_to_texture(ctx, "mgr_detail_ov", &ov.overlay_rgba);
            let (w, h) = ov.mask_alpha.dimensions();
            let mut mask_rgba = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));
            for y in 0..h {
                for x in 0..w {
                    let a = ov.mask_alpha.get_pixel(x, y)[0];
                    if a > 0 {
                        mask_rgba.put_pixel(x, y, Rgba([255, 0, 255, a]));
                    }
                }
            }
            let mask_tex = rgba_to_texture(ctx, "mgr_detail_mask", &mask_rgba);
            self.detail_overlay = Some(ov);
            self.detail_overlay_tex = Some(ov_tex);
            self.detail_mask_tex = Some(mask_tex);
        }
    }

    fn poll_async(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.async_rx.try_recv() {
            match ev {
                MgrAsyncEvent::PickedOverlays(picked) => {
                    self.busy_dialog = false;
                    if !picked.is_empty() {
                        if let Some(parent) = picked[0].parent() {
                            self.last_import_dir = Some(parent.to_path_buf());
                        }
                        let mut added = 0usize;
                        for src in &picked {
                            let stem = src
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or("overlay");
                            let ext = src.extension().and_then(|s| s.to_str()).unwrap_or("png");
                            let dst = unique_file_path(&self.current_dir, stem, ext);
                            if fs::copy(src, dst).is_ok() {
                                added += 1;
                            }
                        }
                        if added > 0 {
                            self.modified = true;
                            self.status = Some(format!("Added {added} overlay(s)"));
                            self.reload_current_dir();
                        }
                    }
                }
                MgrAsyncEvent::RestoredDefaults(res) => {
                    self.busy_dialog = false;
                    match res {
                        Ok(n) => {
                            self.status = Some(format!("Restored {n} default overlays"));
                            self.modified = true;
                            self.reload_tree();
                        }
                        Err(e) => {
                            self.status = Some(e);
                        }
                    }
                }
                MgrAsyncEvent::LoadedThumb(path, thumb) => {
                    let tex = rgba_to_texture(ctx, &format!("mgr_thumb_{}", path.display()), &thumb);
                    self.local_thumbs.insert(path, tex);
                }
            }
        }
    }

    fn queue_missing_thumbs(
        &mut self,
        ctx: &egui::Context,
        shared_thumbs: &HashMap<PathBuf, TextureHandle>,
    ) {
        let missing: Vec<PathBuf> = self
            .files_in_dir
            .iter()
            .filter(|p| {
                !shared_thumbs.contains_key(*p)
                    && !self.local_thumbs.contains_key(*p)
                    && !self.requested_thumbs.contains(*p)
            })
            .cloned()
            .collect();
        if missing.is_empty() {
            return;
        }
        for p in &missing {
            self.requested_thumbs.insert(p.clone());
        }
        let cache_dir = self.thumb_cache_dir.clone();
        let tx = self.async_tx.clone();
        let ctx_clone = ctx.clone();
        std::thread::spawn(move || {
            let cache = OverlayThumbCache::new(cache_dir);
            for p in missing {
                if let Ok(thumb) = cache.get_or_generate(&p) {
                    if tx.send(MgrAsyncEvent::LoadedThumb(p, thumb)).is_err() {
                        break;
                    }
                    ctx_clone.request_repaint();
                }
            }
        });
    }

    /// Render Manage Overlays as a safe single-context in-app `egui::Window`.
    /// Returns `true` when closed.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        shared_thumbs: &HashMap<PathBuf, TextureHandle>,
    ) -> bool {
        self.poll_async(ctx);
        self.queue_missing_thumbs(ctx, shared_thumbs);

        let mut open = self.open;
        egui::Window::new("Manage Overlays")
            .id(egui::Id::new("tokentool_manage_overlays_win"))
            .open(&mut open)
            .resizable(true)
            .collapsible(false)
            .default_size([840.0, 560.0])
            .min_size([560.0, 380.0])
            .show(ctx, |ui| {
                // Accept dropped files when hovering this window
                if ui.rect_contains_pointer(ui.max_rect()) {
                    let dropped = ctx.input(|i| i.raw.dropped_files.clone());
                    if !dropped.is_empty() {
                        let mut added = 0usize;
                        for df in dropped {
                            if let Some(src) = df.path {
                                if src.is_file() && is_supported_overlay_path(&src) {
                                    let stem = src
                                        .file_stem()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("overlay");
                                    let ext =
                                        src.extension().and_then(|s| s.to_str()).unwrap_or("png");
                                    let dst = unique_file_path(&self.current_dir, stem, ext);
                                    if fs::copy(&src, &dst).is_ok() {
                                        added += 1;
                                    }
                                }
                            } else if let Some(bytes) = df.bytes {
                                let dst =
                                    unique_file_path(&self.current_dir, "dropped_overlay", "png");
                                if fs::write(&dst, bytes.as_ref()).is_ok() {
                                    added += 1;
                                }
                            }
                        }
                        if added > 0 {
                            self.modified = true;
                            self.status = Some(format!("Imported {added} overlay(s)"));
                            self.reload_current_dir();
                        }
                    }
                }

                let total_h = ui.available_height().max(320.0);
                let total_w = ui.available_width().max(520.0);
                let left_w = 190.0_f32.min(total_w * 0.28);
                let right_w = 210.0_f32.min(total_w * 0.30);
                let center_w = (total_w - left_w - right_w - 24.0).max(160.0);

                ui.horizontal_top(|ui| {
                    // Left column: Directory Tree + Folder CRUD + Restore Defaults
                    ui.allocate_ui(Vec2::new(left_w, total_h), |ui| {
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Directory").strong().size(16.0));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let is_root = self.current_dir == self.overlays_root;
                                        if ui
                                            .add_enabled(!is_root, egui::Button::new("Del"))
                                            .on_hover_text("Delete selected folder")
                                            .clicked()
                                        {
                                            self.confirm_delete_folder = true;
                                        }
                                        if ui
                                            .button("+Dir")
                                            .on_hover_text("Create new folder")
                                            .clicked()
                                        {
                                            self.new_folder_name.clear();
                                            self.show_new_folder_prompt = true;
                                        }
                                    },
                                );
                            });
                            ui.separator();

                            let tree_h = (total_h - 68.0).max(120.0);
                            egui::ScrollArea::vertical()
                                .id_salt("mgr_dir_tree_scroll")
                                .max_height(tree_h)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    let root = self.tree.clone();
                                    let mut next_dir = None;
                                    draw_folder_tree(ui, &root, &self.current_dir, &mut next_dir);
                                    if let Some(dir) = next_dir {
                                        self.current_dir = dir;
                                        self.reload_current_dir();
                                    }
                                });

                            ui.separator();
                            if ui
                                .add_enabled(
                                    !self.busy_dialog,
                                    egui::Button::new("Restore Defaults")
                                        .min_size(Vec2::new(left_w - 4.0, 26.0)),
                                )
                                .clicked()
                            {
                                self.confirm_restore_defaults = true;
                            }
                        });
                    });

                    ui.separator();

                    // Center column: Overlays Thumbnail Grid
                    ui.allocate_ui(Vec2::new(center_w, total_h), |ui| {
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Overlays").strong().size(16.0));
                                if let Some(ref st) = self.status {
                                    ui.weak(st);
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let has_sel = !self.selected_files.is_empty();
                                        if ui
                                            .add_enabled(has_sel, egui::Button::new("Delete"))
                                            .clicked()
                                        {
                                            self.confirm_delete_files = true;
                                        }
                                        if ui
                                            .add_enabled(
                                                !self.busy_dialog,
                                                egui::Button::new("+ Add Overlays"),
                                            )
                                            .clicked()
                                        {
                                            self.busy_dialog = true;
                                            let init_dir = self.last_import_dir.clone();
                                            let tx = self.async_tx.clone();
                                            let ctx_c = ctx.clone();
                                            std::thread::spawn(move || {
                                                let picked =
                                                    tokentool_platform::pick_open_overlays_multi(
                                                        init_dir.as_deref(),
                                                    );
                                                let _ =
                                                    tx.send(MgrAsyncEvent::PickedOverlays(picked));
                                                ctx_c.request_repaint();
                                            });
                                        }
                                    },
                                );
                            });
                            ui.separator();

                            let ctrl_down = ctx.input(|i| i.modifiers.ctrl || i.modifiers.command);
                            let mut clicked_path: Option<PathBuf> = None;

                            let grid_h = (total_h - 36.0).max(120.0);
                            egui::ScrollArea::vertical()
                                .id_salt("mgr_grid_scroll")
                                .max_height(grid_h)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        for p in &self.files_in_dir {
                                            let is_sel = self.selected_files.contains(p);
                                            let frame = egui::Frame::NONE
                                                .fill(if is_sel {
                                                    Color32::from_rgba_unmultiplied(
                                                        0xcc, 0xe8, 0xff, 0xaa,
                                                    )
                                                } else {
                                                    Color32::from_rgb(38, 41, 48)
                                                })
                                                .stroke(egui::Stroke::new(
                                                    2.0_f32,
                                                    if is_sel {
                                                        Color32::from_rgb(0x88, 0xcc, 0xff)
                                                    } else {
                                                        Color32::TRANSPARENT
                                                    },
                                                ))
                                                .corner_radius(4.0)
                                                .inner_margin(egui::Margin::same(4));

                                            let tex_opt = shared_thumbs
                                                .get(p)
                                                .or_else(|| self.local_thumbs.get(p));
                                            let resp = frame
                                                .show(ui, |ui| {
                                                    ui.set_min_size(Vec2::splat(96.0));
                                                    ui.centered_and_justified(|ui| {
                                                        if let Some(tex) = tex_opt {
                                                            let sz = fit_box(tex.size_vec2(), 88.0);
                                                            ui.add(
                                                                egui::Image::new((tex.id(), sz))
                                                                    .sense(Sense::click()),
                                                            )
                                                        } else {
                                                            ui.add(
                                                                egui::Label::new(
                                                                    p.file_stem()
                                                                        .and_then(|s| s.to_str())
                                                                        .unwrap_or("..."),
                                                                )
                                                                .sense(Sense::click()),
                                                            )
                                                        }
                                                    })
                                                    .inner
                                                })
                                                .inner;

                                            if resp
                                                .on_hover_text(
                                                    p.file_name()
                                                        .and_then(|s| s.to_str())
                                                        .unwrap_or(""),
                                                )
                                                .clicked()
                                            {
                                                clicked_path = Some(p.clone());
                                            }
                                        }
                                    });
                                });

                            if let Some(p) = clicked_path {
                                if ctrl_down {
                                    if !self.selected_files.remove(&p) {
                                        self.selected_files.insert(p.clone());
                                    }
                                } else {
                                    self.selected_files.clear();
                                    self.selected_files.insert(p.clone());
                                }
                                self.load_details(ctx, &p);
                            }
                        });
                    });

                    ui.separator();

                    // Right column: Details (Name, Type, Dimensions, Overlay Layer, Mask Layer)
                    ui.allocate_ui(Vec2::new(right_w, total_h), |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("mgr_details_scroll")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.label(RichText::new("Details").strong().size(16.0));
                                ui.separator();
                                if let Some(ref ov) = self.detail_overlay {
                                    ui.label(RichText::new(&ov.name).strong().size(14.0));
                                    ui.label(&ov.file_type_label);
                                    ui.label(format!("{} x {}", ov.native_width, ov.native_height));
                                    ui.add_space(6.0);
                                    if let Some(ref tex) = self.detail_overlay_tex {
                                        ui.label(RichText::new("Overlay Layer").small());
                                        let sz = fit_box(tex.size_vec2(), (right_w - 16.0).min(170.0));
                                        ui.image((tex.id(), sz));
                                    }
                                    ui.add_space(6.0);
                                    if let Some(ref tex) = self.detail_mask_tex {
                                        ui.label(RichText::new("Mask Layer").small());
                                        let sz = fit_box(tex.size_vec2(), (right_w - 16.0).min(170.0));
                                        ui.image((tex.id(), sz));
                                    }
                                } else {
                                    ui.weak("Select an overlay to inspect its layers and mask.");
                                }
                            });
                    });
                });
            });

        // Sub-modals
        if self.show_new_folder_prompt {
            egui::Window::new("Create New Directory")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label("Name of Directory:");
                    ui.text_edit_singleline(&mut self.new_folder_name);
                    ui.horizontal(|ui| {
                        if ui.button("Create").clicked() {
                            let name = tokentool_core::clean_file_name(&self.new_folder_name);
                            if !name.is_empty() {
                                let target = self.current_dir.join(&name);
                                if fs::create_dir(&target).is_ok() {
                                    self.modified = true;
                                    self.reload_tree();
                                }
                            }
                            self.show_new_folder_prompt = false;
                        }
                        if ui.button("Cancel").clicked() {
                            self.show_new_folder_prompt = false;
                        }
                    });
                });
        }

        if self.confirm_delete_files {
            let count = self.selected_files.len();
            egui::Window::new("Delete Overlays")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(format!("Are you sure you want to delete {count} overlay(s)?"));
                    ui.horizontal(|ui| {
                        if ui.button("Delete").clicked() {
                            for p in &self.selected_files {
                                let _ = fs::remove_file(p);
                            }
                            self.modified = true;
                            self.confirm_delete_files = false;
                            self.reload_current_dir();
                        }
                        if ui.button("Cancel").clicked() {
                            self.confirm_delete_files = false;
                        }
                    });
                });
        }

        if self.confirm_delete_folder {
            let ov_count = WalkDir::new(&self.current_dir)
                .into_iter()
                .filter_map(Result::ok)
                .filter(|e| e.path().is_file() && is_supported_overlay_path(e.path()))
                .count();
            let dir_name = self
                .current_dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("directory")
                .to_string();
            egui::Window::new("Delete Directory")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(format!(
                        "Delete '{dir_name}' containing {ov_count} overlay(s)?"
                    ));
                    ui.horizontal(|ui| {
                        if ui.button("Delete").clicked() {
                            if self.current_dir != self.overlays_root {
                                let _ = fs::remove_dir_all(&self.current_dir);
                                self.modified = true;
                                self.current_dir = self.overlays_root.clone();
                                self.reload_tree();
                            }
                            self.confirm_delete_folder = false;
                        }
                        if ui.button("Cancel").clicked() {
                            self.confirm_delete_folder = false;
                        }
                    });
                });
        }

        if self.confirm_restore_defaults {
            egui::Window::new("Restore Overlays")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label("Are you sure you want to restore all the default overlays?");
                    ui.horizontal(|ui| {
                        if ui.button("Restore").clicked() {
                            self.confirm_restore_defaults = false;
                            self.busy_dialog = true;
                            self.status = Some("Restoring default overlays...".to_string());
                            let root = self.overlays_root.clone();
                            let tx = self.async_tx.clone();
                            let ctx_c = ctx.clone();
                            std::thread::spawn(move || {
                                let res = tokentool_assets::restore_default_overlays(&root);
                                let _ = tx.send(MgrAsyncEvent::RestoredDefaults(res));
                                ctx_c.request_repaint();
                            });
                        }
                        if ui.button("Cancel").clicked() {
                            self.confirm_restore_defaults = false;
                        }
                    });
                });
        }

        self.open = open;
        !self.open
    }
}

fn draw_folder_tree(
    ui: &mut egui::Ui,
    node: &OverlayDirNode,
    current_dir: &Path,
    picked: &mut Option<PathBuf>,
) {
    let selected = node.path == current_dir;
    if node.subdirs.is_empty() {
        if ui.selectable_label(selected, &node.name).clicked() {
            *picked = Some(node.path.clone());
        }
    } else {
        egui::CollapsingHeader::new(&node.name)
            .id_salt(&node.path)
            .default_open(node.name == "overlays")
            .show(ui, |ui| {
                if ui.selectable_label(selected, "(open folder)").clicked() {
                    *picked = Some(node.path.clone());
                }
                for sub in &node.subdirs {
                    draw_folder_tree(ui, sub, current_dir, picked);
                }
            });
    }
}

fn fit_box(sz: Vec2, max_side: f32) -> Vec2 {
    if sz.x <= 0.0 || sz.y <= 0.0 {
        return Vec2::splat(max_side);
    }
    let s = (max_side / sz.x).min(max_side / sz.y).min(1.0);
    sz * s
}
