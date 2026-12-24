use crate::state::{rgba_to_texture, scan_overlay_tree, OverlayDirNode};
use egui::{Color32, RichText, Sense, TextureHandle, Vec2, ViewportBuilder, ViewportId};
use image::{Rgba, RgbaImage};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use tokentool_core::{
    is_supported_overlay_path, load_overlay, unique_file_path, LoadedOverlay, OverlayThumbCache,
};
use walkdir::WalkDir;

pub struct ManageOverlaysState {
    pub overlays_root: PathBuf,
    pub thumb_cache_dir: PathBuf,
    pub tree: OverlayDirNode,
    pub current_dir: PathBuf,
    pub files_in_dir: Vec<PathBuf>,
    pub thumbs: HashMap<PathBuf, TextureHandle>,
    pub selected_files: HashSet<PathBuf>,
    pub detail_overlay: Option<LoadedOverlay>,
    pub detail_overlay_tex: Option<TextureHandle>,
    pub detail_mask_tex: Option<TextureHandle>,
    pub last_import_dir: Option<PathBuf>,

    // Dialog states
    pub show_new_folder_prompt: bool,
    pub new_folder_name: String,
    pub confirm_delete_files: bool,
    pub confirm_delete_folder: bool,
    pub confirm_restore_defaults: bool,
    pub status: Option<String>,
    pub open: bool,
    pub modified: bool,
}

impl ManageOverlaysState {
    pub fn new(overlays_root: PathBuf, thumb_cache_dir: PathBuf) -> Self {
        let tree = scan_overlay_tree(&overlays_root);
        let mut st = Self {
            current_dir: overlays_root.clone(),
            overlays_root,
            thumb_cache_dir,
            tree,
            files_in_dir: Vec::new(),
            thumbs: HashMap::new(),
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
            // Visualize mask layer as solid magenta on transparent (matching TokenTool's visual mask view)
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

    /// Render Manage Overlays in its own native OS viewport. Returns `true` when closed.
    pub fn show(&mut self, ctx: &egui::Context) -> bool {
        let vp_id = ViewportId::from_hash_of("tokentool_manage_overlays");
        let builder = ViewportBuilder::default()
            .with_title("Manage Overlays")
            .with_inner_size([860.0, 620.0])
            .with_min_inner_size([640.0, 420.0]);

        ctx.show_viewport_immediate(vp_id, builder, |ctx, _class| {
            if ctx.input(|i| i.viewport().close_requested()) {
                self.open = false;
                return;
            }

            // Lazy-load a few thumbnails per frame from persistent disk cache
            let cache = OverlayThumbCache::new(self.thumb_cache_dir.clone());
            let mut loaded_this_frame = 0;
            for p in &self.files_in_dir {
                if !self.thumbs.contains_key(p) {
                    if let Ok(thumb) = cache.get_or_generate(p) {
                        let tex =
                            rgba_to_texture(ctx, &format!("mgr_thumb_{}", p.display()), &thumb);
                        self.thumbs.insert(p.clone(), tex);
                    }
                    loaded_this_frame += 1;
                    if loaded_this_frame >= 4 {
                        ctx.request_repaint();
                        break;
                    }
                }
            }

            // Accept dropped files directly into current overlay folder (fixes hardcoded `somefilename.png`)
            let dropped = ctx.input(|i| i.raw.dropped_files.clone());
            if !dropped.is_empty() {
                let mut added = 0usize;
                for df in dropped {
                    if let Some(src) = df.path {
                        if src.is_file() && is_supported_overlay_path(&src) {
                            let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("overlay");
                            let ext = src.extension().and_then(|s| s.to_str()).unwrap_or("png");
                            let dst = unique_file_path(&self.current_dir, stem, ext);
                            if fs::copy(&src, &dst).is_ok() {
                                added += 1;
                            }
                        }
                    } else if let Some(bytes) = df.bytes {
                        let dst = unique_file_path(&self.current_dir, "dropped_overlay", "png");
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

            // Left panel: Directory Tree + Folder CRUD + Restore Defaults
            egui::SidePanel::left("mgr_dir_panel")
                .default_width(210.0)
                .resizable(true)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Directory").strong().size(18.0));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let is_root = self.current_dir == self.overlays_root;
                            if ui
                                .add_enabled(!is_root, egui::Button::new("🗑"))
                                .on_hover_text("Delete selected folder")
                                .clicked()
                            {
                                self.confirm_delete_folder = true;
                            }
                            if ui
                                .button("📁+")
                                .on_hover_text("Create new folder")
                                .clicked()
                            {
                                self.new_folder_name.clear();
                                self.show_new_folder_prompt = true;
                            }
                        });
                    });
                    ui.separator();

                    let tree_h = (ui.available_height() - 36.0).max(100.0);
                    egui::ScrollArea::vertical()
                        .max_height(tree_h)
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
                        .add_sized(
                            Vec2::new(ui.available_width(), 28.0),
                            egui::Button::new("Restore Default Overlays"),
                        )
                        .clicked()
                    {
                        self.confirm_restore_defaults = true;
                    }
                });

            // Right panel: Details (Name, Type, Dimensions, Overlay Layer, Mask Layer)
            egui::SidePanel::right("mgr_details_panel")
                .default_width(230.0)
                .resizable(true)
                .show(ctx, |ui| {
                    ui.label(RichText::new("Details").strong().size(18.0));
                    ui.separator();
                    if let Some(ref ov) = self.detail_overlay {
                        ui.label(RichText::new(&ov.name).strong().size(15.0));
                        ui.label(&ov.file_type_label);
                        ui.label(format!("{} x {}", ov.native_width, ov.native_height));
                        ui.add_space(8.0);
                        if let Some(ref tex) = self.detail_overlay_tex {
                            ui.label(RichText::new("Overlay Layer").small());
                            let sz = fit_box(tex.size_vec2(), 195.0);
                            ui.image((tex.id(), sz));
                        }
                        ui.add_space(8.0);
                        if let Some(ref tex) = self.detail_mask_tex {
                            ui.label(RichText::new("Mask Layer").small());
                            let sz = fit_box(tex.size_vec2(), 195.0);
                            ui.image((tex.id(), sz));
                        }
                    } else {
                        ui.weak("Select an overlay to inspect its layers and mask.");
                    }
                });

            // Center panel: Overlays Thumbnail Grid
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Overlays").strong().size(18.0));
                    if let Some(ref st) = self.status {
                        ui.weak(st);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let has_sel = !self.selected_files.is_empty();
                        if ui
                            .add_enabled(has_sel, egui::Button::new("🗑 Delete"))
                            .clicked()
                        {
                            self.confirm_delete_files = true;
                        }
                        if ui.button("➕ Add Overlays").clicked() {
                            let picked = tokentool_platform::pick_open_overlays_multi(
                                self.last_import_dir.as_deref(),
                            );
                            if !picked.is_empty() {
                                if let Some(parent) = picked[0].parent() {
                                    self.last_import_dir = Some(parent.to_path_buf());
                                }
                                for src in &picked {
                                    if let Some(name) = src.file_name() {
                                        let dst = self.current_dir.join(name);
                                        let _ = fs::copy(src, dst);
                                    }
                                }
                                self.modified = true;
                                self.status = Some(format!("Added {} overlay(s)", picked.len()));
                                self.reload_current_dir();
                            }
                        }
                    });
                });
                ui.separator();

                let ctrl_down = ctx.input(|i| i.modifiers.ctrl || i.modifiers.command);
                let mut clicked_path: Option<PathBuf> = None;

                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for p in &self.files_in_dir {
                            let is_sel = self.selected_files.contains(p);
                            let frame = egui::Frame::NONE
                                .fill(if is_sel {
                                    Color32::from_rgba_unmultiplied(0xcc, 0xe8, 0xff, 0xaa)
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

                            let resp = frame
                                .show(ui, |ui| {
                                    ui.set_min_size(Vec2::splat(104.0));
                                    ui.centered_and_justified(|ui| {
                                        if let Some(tex) = self.thumbs.get(p) {
                                            let sz = fit_box(tex.size_vec2(), 96.0);
                                            ui.add(egui::Image::new((tex.id(), sz)).sense(Sense::click()))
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
                                    p.file_name().and_then(|s| s.to_str()).unwrap_or(""),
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

            // Modals: New Folder, Delete Overlays, Delete Folder, Restore Defaults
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
                                match tokentool_assets::restore_default_overlays(&self.overlays_root)
                                {
                                    Ok(n) => {
                                        self.status = Some(format!("Restored {n} default overlays"));
                                        self.modified = true;
                                        self.reload_tree();
                                    }
                                    Err(e) => {
                                        self.status = Some(e);
                                    }
                                }
                                self.confirm_restore_defaults = false;
                            }
                            if ui.button("Cancel").clicked() {
                                self.confirm_restore_defaults = false;
                            }
                        });
                    });
            }
        });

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
        if ui.selectable_label(selected, format!("📁 {}", node.name)).clicked() {
            *picked = Some(node.path.clone());
        }
    } else {
        egui::CollapsingHeader::new(format!("📁 {}", node.name))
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
