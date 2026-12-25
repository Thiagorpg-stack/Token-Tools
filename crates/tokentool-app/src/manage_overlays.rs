use crate::icons::{AppIcon, IconAtlas};
use crate::state::{rgba_to_texture, scan_overlay_tree, OverlayDirNode};
use crate::theme;
use crate::widgets;
use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2};
use image::{Rgba, RgbaImage};
use std::collections::{HashMap, HashSet};
#[cfg(not(target_arch = "wasm32"))]
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
#[cfg(not(target_arch = "wasm32"))]
use tokentool_core::{
    is_supported_overlay_path, load_overlay, unique_file_path, LoadedOverlay, OverlayThumbCache,
};
#[cfg(target_arch = "wasm32")]
use tokentool_core::{load_overlay_from_bytes, LoadedOverlay};
#[cfg(not(target_arch = "wasm32"))]
use walkdir::WalkDir;

#[allow(dead_code)]
#[derive(Default)]
pub struct ManageOverlaysResult {
    pub web_imported: Vec<(String, LoadedOverlay)>,
    pub web_deleted: Vec<PathBuf>,
    pub web_restore_defaults: bool,
}

#[cfg(not(target_arch = "wasm32"))]
fn is_strictly_inside_root(target: &Path, root: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(target) else {
        return false;
    };
    if meta.file_type().is_symlink() {
        return false;
    }
    let (Ok(canon_root), Ok(canon_target)) = (fs::canonicalize(root), fs::canonicalize(target))
    else {
        return false;
    };
    canon_target.starts_with(&canon_root) && canon_target != canon_root
}

#[cfg(not(target_arch = "wasm32"))]
fn is_dir_inside_or_equal_root(dir: &Path, root: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return false;
    };
    if meta.file_type().is_symlink() {
        return false;
    }
    let (Ok(canon_root), Ok(canon_dir)) = (fs::canonicalize(root), fs::canonicalize(dir)) else {
        return false;
    };
    canon_dir.starts_with(&canon_root)
}

#[cfg(target_arch = "wasm32")]
fn find_tree_node<'a>(node: &'a OverlayDirNode, target: &Path) -> Option<&'a OverlayDirNode> {
    if node.path == target {
        return Some(node);
    }
    for sub in &node.subdirs {
        if let Some(found) = find_tree_node(sub, target) {
            return Some(found);
        }
    }
    None
}

#[allow(dead_code)]
enum MgrAsyncEvent {
    PickedOverlays(Vec<PathBuf>),
    WebPickedOverlays(Vec<(String, Vec<u8>)>),
    RestoredDefaults(Result<usize, String>),
    LoadedThumb(PathBuf, RgbaImage),
}

pub struct ManageOverlaysState {
    pub overlays_root: PathBuf,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub thumb_cache_dir: PathBuf,
    pub tree: OverlayDirNode,
    pub current_dir: PathBuf,
    pub files_in_dir: Vec<PathBuf>,
    pub local_thumbs: HashMap<PathBuf, TextureHandle>,
    pub selected_files: HashSet<PathBuf>,
    pub detail_overlay: Option<LoadedOverlay>,
    pub detail_overlay_tex: Option<TextureHandle>,
    pub detail_mask_tex: Option<TextureHandle>,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub last_import_dir: Option<PathBuf>,

    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub show_new_folder_prompt: bool,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub new_folder_name: String,
    pub confirm_delete_files: bool,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub confirm_delete_folder: bool,
    pub confirm_restore_defaults: bool,
    pub status: Option<String>,
    pub modified: bool,

    async_rx: Receiver<MgrAsyncEvent>,
    async_tx: mpsc::Sender<MgrAsyncEvent>,
    busy_dialog: bool,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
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
        self.local_thumbs.clear();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.requested_thumbs.clear();
            if !self.current_dir.is_dir()
                || !is_dir_inside_or_equal_root(&self.current_dir, &self.overlays_root)
            {
                self.current_dir = self.overlays_root.clone();
            }
        }
        self.reload_current_dir();
    }

    pub fn reload_current_dir(&mut self) {
        self.selected_files.clear();
        self.detail_overlay = None;
        self.detail_overlay_tex = None;
        self.detail_mask_tex = None;

        #[cfg(not(target_arch = "wasm32"))]
        {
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
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn load_details(&mut self, ctx: &egui::Context, path: &Path) {
        if let Ok(ov) = load_overlay(path) {
            self.set_detail_overlay(ctx, ov);
        }
    }

    fn set_detail_overlay(&mut self, ctx: &egui::Context, ov: LoadedOverlay) {
        let ov_tex = rgba_to_texture(ctx, "mgr_detail_ov", &ov.overlay_rgba);
        let (w, h) = ov.mask_alpha.dimensions();
        let mut mask_rgba = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));
        for y in 0..h {
            for x in 0..w {
                let a = ov.mask_alpha.get_pixel(x, y)[0];
                if a > 0 {
                    mask_rgba.put_pixel(x, y, Rgba([235, 45, 220, a]));
                }
            }
        }
        let mask_tex = rgba_to_texture(ctx, "mgr_detail_mask", &mask_rgba);
        self.detail_overlay = Some(ov);
        self.detail_overlay_tex = Some(ov_tex);
        self.detail_mask_tex = Some(mask_tex);
    }

    fn poll_async(&mut self, ctx: &egui::Context, web_imported: &mut Vec<(String, LoadedOverlay)>) {
        while let Ok(ev) = self.async_rx.try_recv() {
            match ev {
                MgrAsyncEvent::PickedOverlays(picked) => {
                    self.busy_dialog = false;
                    #[cfg(not(target_arch = "wasm32"))]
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
                            self.status = Some(format!("Imported {added} overlay(s)"));
                            self.reload_current_dir();
                        }
                    }
                    #[cfg(target_arch = "wasm32")]
                    let _ = picked;
                }
                MgrAsyncEvent::WebPickedOverlays(files) => {
                    self.busy_dialog = false;
                    #[cfg(target_arch = "wasm32")]
                    {
                        let mut added = 0usize;
                        for (fname, bytes) in files {
                            let stem = Path::new(&fname)
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or("custom_frame")
                                .to_string();
                            let ext = Path::new(&fname)
                                .extension()
                                .and_then(|s| s.to_str())
                                .unwrap_or("png");
                            if let Ok(ov) = load_overlay_from_bytes(&stem, ext, &bytes) {
                                self.set_detail_overlay(ctx, ov.clone());
                                web_imported.push((stem, ov));
                                added += 1;
                            }
                        }
                        if added > 0 {
                            self.status = Some(format!(
                                "Imported {added} custom overlay(s) into browser session"
                            ));
                        }
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    let _ = (files, &*web_imported);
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

    #[cfg(not(target_arch = "wasm32"))]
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

    /// Embedded 3-column Manage Overlays view inside `Frames -> Manage Folders`.
    /// On WebAssembly, synchronizes with the live session tree and returns session mutations.
    pub fn show_embedded(
        &mut self,
        ui: &mut Ui,
        icons: &mut IconAtlas,
        i18n: &tokentool_assets::I18n,
        shared_thumbs: &HashMap<PathBuf, TextureHandle>,
        app_tree: &OverlayDirNode,
        in_memory_overlays: &HashMap<PathBuf, LoadedOverlay>,
    ) -> ManageOverlaysResult {
        let ctx = ui.ctx().clone();
        let mut res = ManageOverlaysResult::default();
        self.poll_async(&ctx, &mut res.web_imported);

        #[cfg(target_arch = "wasm32")]
        {
            self.tree = app_tree.clone();
            if find_tree_node(&self.tree, &self.current_dir).is_none() {
                self.current_dir = self
                    .tree
                    .subdirs
                    .first()
                    .map(|d| d.path.clone())
                    .unwrap_or_else(|| self.tree.path.clone());
            }
            self.files_in_dir = find_tree_node(&self.tree, &self.current_dir)
                .map(|n| n.files.clone())
                .unwrap_or_default();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (app_tree, in_memory_overlays);
            self.queue_missing_thumbs(&ctx, shared_thumbs);
        }

        // Accept dropped files directly into overlay manager
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if !dropped.is_empty() {
            #[cfg(target_arch = "wasm32")]
            {
                let mut added = 0usize;
                for df in dropped {
                    if let Some(bytes) = df.bytes {
                        let stem = Path::new(&df.name)
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("dropped_overlay")
                            .to_string();
                        let ext = Path::new(&df.name)
                            .extension()
                            .and_then(|s| s.to_str())
                            .unwrap_or("png");
                        if let Ok(ov) = load_overlay_from_bytes(&stem, ext, &bytes) {
                            self.set_detail_overlay(&ctx, ov.clone());
                            res.web_imported.push((stem, ov));
                            added += 1;
                        }
                    }
                }
                if added > 0 {
                    self.status = Some(format!("Imported {added} overlay(s) into browser session"));
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                let mut added = 0usize;
                for df in dropped {
                    if let Some(src) = df.path {
                        if src.is_file() && is_supported_overlay_path(&src) {
                            let stem = src
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or("overlay");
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
        }

        let total = ui.available_rect_before_wrap();
        let left_w = 224.0_f32.min(total.width() * 0.26);
        let right_w = 256.0_f32.min(total.width() * 0.28);
        let center_w = (total.width() - left_w - right_w).max(240.0);

        let left_rect = Rect::from_min_size(total.min, Vec2::new(left_w, total.height()));
        let center_rect = Rect::from_min_size(
            Pos2::new(left_rect.right(), total.top()),
            Vec2::new(center_w, total.height()),
        );
        let right_rect = Rect::from_min_size(
            Pos2::new(center_rect.right(), total.top()),
            Vec2::new(right_w, total.height()),
        );

        ui.painter().rect_filled(left_rect, 0.0, theme::BG_PANEL);
        ui.painter().rect_filled(right_rect, 0.0, theme::BG_PANEL);
        ui.painter().line_segment(
            [left_rect.right_top(), left_rect.right_bottom()],
            Stroke::new(1.0_f32, theme::DIVIDER),
        );
        ui.painter().line_segment(
            [right_rect.left_top(), right_rect.left_bottom()],
            Stroke::new(1.0_f32, theme::DIVIDER),
        );

        // LEFT: Directory tree + folder actions
        let mut left_ui = ui.new_child(egui::UiBuilder::new().max_rect(left_rect));
        widgets::panel_header(&mut left_ui, i18n.t("FOLDERS"), |ui| {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let is_root = self.current_dir == self.overlays_root;
                if widgets::icon_button(
                    ui,
                    icons,
                    AppIcon::Delete,
                    20.0,
                    12.0,
                    false,
                    !is_root,
                    i18n.t("Delete selected folder"),
                )
                .clicked()
                {
                    self.confirm_delete_folder = true;
                }
                if widgets::icon_button(
                    ui,
                    icons,
                    AppIcon::FolderAdd,
                    20.0,
                    12.0,
                    false,
                    true,
                    i18n.t("Create new subfolder"),
                )
                .clicked()
                {
                    self.new_folder_name.clear();
                    self.show_new_folder_prompt = true;
                }
            }
            #[cfg(target_arch = "wasm32")]
            let _ = ui;
        });

        egui::Frame::NONE
            .inner_margin(egui::Margin::same(8))
            .show(&mut left_ui, |ui| {
                let tree_h = (ui.available_height() - 40.0).max(120.0);
                egui::ScrollArea::vertical()
                    .id_salt("mgr_dir_tree_scroll")
                    .max_height(tree_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let root = self.tree.clone();
                        let mut next_dir = None;
                        draw_folder_tree(ui, &root, &self.current_dir, &mut next_dir, i18n);
                        if let Some(dir) = next_dir {
                            self.current_dir = dir;
                            self.reload_current_dir();
                        }
                    });
                ui.add_space(6.0);
                let bw = ui.available_width();
                if ui
                    .add_enabled(
                        !self.busy_dialog,
                        egui::Button::new(
                            RichText::new(i18n.t("Restore Default Overlays"))
                                .size(11.0)
                                .color(theme::TEXT),
                        )
                        .min_size(Vec2::new(bw, 26.0))
                        .fill(theme::BG_CONTROL)
                        .stroke(Stroke::new(1.0_f32, theme::STROKE))
                        .corner_radius(theme::RADIUS),
                    )
                    .clicked()
                {
                    self.confirm_restore_defaults = true;
                }
            });

        // CENTER: Overlay Grid
        let mut center_ui = ui.new_child(egui::UiBuilder::new().max_rect(center_rect));
        let dir_label = self
            .current_dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("overlays")
            .to_uppercase();
        widgets::panel_header(
            &mut center_ui,
            &format!("{} — {dir_label}", i18n.t("FRAMES")),
            |ui| {
                let has_sel = !self.selected_files.is_empty();
                if widgets::icon_text_button(
                    ui,
                    icons,
                    AppIcon::Delete,
                    i18n.t("Delete"),
                    false,
                    false,
                    has_sel,
                )
                .clicked()
                {
                    self.confirm_delete_files = true;
                }
                if widgets::icon_text_button(
                    ui,
                    icons,
                    AppIcon::Add,
                    i18n.t("Import Files..."),
                    false,
                    true,
                    !self.busy_dialog,
                )
                .clicked()
            {
                self.busy_dialog = true;
                let tx = self.async_tx.clone();
                let ctx_c = ctx.clone();
                #[cfg(target_arch = "wasm32")]
                wasm_bindgen_futures::spawn_local(async move {
                    let files = tokentool_platform::pick_open_files_bytes(
                        "Import Custom Overlay Frames (.psd / .png)",
                        "Overlays",
                        &["psd", "png", "webp", "gif", "jpg", "jpeg"],
                        true,
                    )
                    .await;
                    let _ = tx.send(MgrAsyncEvent::WebPickedOverlays(files));
                    ctx_c.request_repaint();
                });
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let init_dir = self.last_import_dir.clone();
                    std::thread::spawn(move || {
                        let picked = tokentool_platform::pick_open_overlays_multi(init_dir.as_deref());
                        let _ = tx.send(MgrAsyncEvent::PickedOverlays(picked));
                        ctx_c.request_repaint();
                    });
                }
            }
        });

        if let Some(ref st) = self.status {
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(12, 4))
                .show(&mut center_ui, |ui| {
                    ui.label(RichText::new(st).size(10.5).color(theme::status_color(st)));
                });
        }

        let ctrl_down = ctx.input(|i| i.modifiers.ctrl || i.modifiers.command);
        let mut clicked_path: Option<PathBuf> = None;

        egui::Frame::NONE
            .inner_margin(egui::Margin::same(12))
            .show(&mut center_ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("mgr_grid_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if self.files_in_dir.is_empty() {
                            ui.add_space(32.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new(i18n.t(
                                        "This folder has no overlays yet. Drag PNG/PSD files here or click Import Files.",
                                    ))
                                    .size(11.5)
                                    .color(theme::TEXT_MUTED),
                                );
                            });
                            return;
                        }
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::splat(8.0);
                            for p in &self.files_in_dir {
                                let is_sel = self.selected_files.contains(p);
                                let frame = egui::Frame::NONE
                                    .fill(if is_sel {
                                        theme::ACCENT_SUBTLE
                                    } else {
                                        theme::BG_SECTION
                                    })
                                    .stroke(Stroke::new(
                                        if is_sel { 1.5_f32 } else { 1.0_f32 },
                                        if is_sel { theme::ACCENT } else { theme::DIVIDER },
                                    ))
                                    .corner_radius(theme::RADIUS)
                                    .inner_margin(egui::Margin::same(6));

                                let tex_opt =
                                    shared_thumbs.get(p).or_else(|| self.local_thumbs.get(p));
                                let resp = frame
                                    .show(ui, |ui| {
                                        ui.set_min_size(Vec2::splat(96.0));
                                        ui.vertical_centered(|ui| {
                                            let r = if let Some(tex) = tex_opt {
                                                let sz = fit_box(tex.size_vec2(), 84.0);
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
                                            };
                                            let stem = p
                                                .file_stem()
                                                .and_then(|s| s.to_str())
                                                .unwrap_or("");
                                            let short: String = if stem.chars().count() > 12 {
                                                format!("{}...", stem.chars().take(10).collect::<String>())
                                            } else {
                                                stem.to_string()
                                            };
                                            ui.label(
                                                RichText::new(short)
                                                    .size(10.0)
                                                    .color(if is_sel {
                                                        theme::ICON_ACTIVE
                                                    } else {
                                                        theme::TEXT_DIM
                                                    }),
                                            );
                                            r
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
            #[cfg(not(target_arch = "wasm32"))]
            self.load_details(&ctx, &p);
            #[cfg(target_arch = "wasm32")]
            if let Some(ov) = in_memory_overlays.get(&p).cloned() {
                self.set_detail_overlay(&ctx, ov);
            }
        }

        // RIGHT: Layer & Mask Inspector
        let mut right_ui = ui.new_child(egui::UiBuilder::new().max_rect(right_rect));
        widgets::panel_header(&mut right_ui, i18n.t("LAYER INSPECTOR"), |_| {});
        egui::Frame::NONE
            .inner_margin(egui::Margin::same(12))
            .show(&mut right_ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("mgr_details_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if let Some(ref ov) = self.detail_overlay {
                            ui.label(
                                RichText::new(&ov.name)
                                    .strong()
                                    .size(13.0)
                                    .color(theme::TEXT_STRONG),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "{}  •  {}x{} px",
                                    ov.file_type_label, ov.native_width, ov.native_height
                                ))
                                .size(10.5)
                                .monospace()
                                .color(theme::TEXT_DIM),
                            );
                            ui.add_space(10.0);
                            if let Some(ref tex) = self.detail_overlay_tex {
                                ui.label(
                                    RichText::new(i18n.t("OVERLAY LAYER"))
                                        .size(9.5)
                                        .strong()
                                        .color(theme::TEXT_MUTED),
                                );
                                ui.add_space(3.0);
                                let sz = fit_box(tex.size_vec2(), (right_w - 28.0).min(190.0));
                                let (r, _) = ui.allocate_exact_size(sz, Sense::hover());
                                ui.painter().rect_filled(r, theme::RADIUS_SM, theme::BG_INPUT);
                                ui.painter().image(
                                    tex.id(),
                                    r,
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                                ui.painter().rect_stroke(
                                    r,
                                    theme::RADIUS_SM,
                                    Stroke::new(1.0_f32, theme::DIVIDER),
                                    StrokeKind::Inside,
                                );
                            }
                            ui.add_space(10.0);
                            if let Some(ref tex) = self.detail_mask_tex {
                                ui.label(
                                    RichText::new(i18n.t("CLIPPING MASK LAYER"))
                                        .size(9.5)
                                        .strong()
                                        .color(theme::TEXT_MUTED),
                                );
                                ui.add_space(3.0);
                                let sz = fit_box(tex.size_vec2(), (right_w - 28.0).min(190.0));
                                let (r, _) = ui.allocate_exact_size(sz, Sense::hover());
                                ui.painter().rect_filled(r, theme::RADIUS_SM, theme::BG_INPUT);
                                ui.painter().image(
                                    tex.id(),
                                    r,
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                                ui.painter().rect_stroke(
                                    r,
                                    theme::RADIUS_SM,
                                    Stroke::new(1.0_f32, theme::DIVIDER),
                                    StrokeKind::Inside,
                                );
                            }
                        } else {
                            ui.label(
                                RichText::new(i18n.t(
                                    "Select an overlay to inspect its visible border layer and magenta clipping mask.",
                                ))
                                .size(11.0)
                                .color(theme::TEXT_MUTED),
                            );
                        }
                    });
            });

        // Confirmation Modals
        #[cfg(not(target_arch = "wasm32"))]
        self.draw_confirm_modals(&ctx, i18n);
        #[cfg(target_arch = "wasm32")]
        self.draw_web_confirm_modals(&ctx, i18n, &mut res);
        res
    }

    #[cfg(target_arch = "wasm32")]
    fn draw_web_confirm_modals(
        &mut self,
        ctx: &egui::Context,
        i18n: &tokentool_assets::I18n,
        res: &mut ManageOverlaysResult,
    ) {
        if self.confirm_delete_files {
            let count = self.selected_files.len();
            egui::Window::new(i18n.t("Delete Overlays"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(if i18n.is_pt_br() {
                        format!("Remover {count} moldura(s) desta sessão do navegador?")
                    } else {
                        format!("Remove {count} selected overlay(s) from this browser session?")
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if widgets::primary_button(ui, i18n.t("Delete")).clicked() {
                            res.web_deleted.extend(self.selected_files.drain());
                            self.detail_overlay = None;
                            self.detail_overlay_tex = None;
                            self.detail_mask_tex = None;
                            self.confirm_delete_files = false;
                        }
                        if widgets::desktop_button(ui, i18n.t("Cancel"), false).clicked() {
                            self.confirm_delete_files = false;
                        }
                    });
                });
        }

        if self.confirm_restore_defaults {
            egui::Window::new(i18n.t("Restore Default Overlays"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(i18n.t("Restore all default shipped overlays into the library?"));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if widgets::primary_button(ui, i18n.t("Restore")).clicked() {
                            res.web_restore_defaults = true;
                            self.status = Some(
                                if i18n.is_pt_br() {
                                    "Molduras padrão restauradas na sessão"
                                } else {
                                    "Restored built-in starter & extra overlay packs"
                                }
                                .to_string(),
                            );
                            self.confirm_restore_defaults = false;
                        }
                        if widgets::desktop_button(ui, i18n.t("Cancel"), false).clicked() {
                            self.confirm_restore_defaults = false;
                        }
                    });
                });
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn draw_confirm_modals(&mut self, ctx: &egui::Context, i18n: &tokentool_assets::I18n) {
        if self.show_new_folder_prompt {
            egui::Window::new(i18n.t("Create New Folder"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(i18n.t("Folder name:"));
                    ui.text_edit_singleline(&mut self.new_folder_name);
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if widgets::primary_button(ui, i18n.t("Create")).clicked() {
                            let name = tokentool_core::clean_file_name(&self.new_folder_name);
                            if !name.is_empty()
                                && is_dir_inside_or_equal_root(&self.current_dir, &self.overlays_root)
                            {
                                let target = self.current_dir.join(&name);
                                if fs::create_dir(&target).is_ok() {
                                    self.modified = true;
                                    self.reload_tree();
                                }
                            }
                            self.show_new_folder_prompt = false;
                        }
                        if widgets::desktop_button(ui, i18n.t("Cancel"), false).clicked() {
                            self.show_new_folder_prompt = false;
                        }
                    });
                });
        }

        if self.confirm_delete_files {
            let count = self.selected_files.len();
            egui::Window::new(i18n.t("Delete Overlays"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(if i18n.is_pt_br() {
                        format!("Excluir {count} arquivo(s) de moldura selecionado(s)?")
                    } else {
                        format!("Delete {count} selected overlay file(s)?")
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if widgets::primary_button(ui, i18n.t("Delete")).clicked() {
                            for p in &self.selected_files {
                                if is_strictly_inside_root(p, &self.overlays_root) {
                                    let _ = fs::remove_file(p);
                                    self.local_thumbs.remove(p);
                                }
                            }
                            self.modified = true;
                            self.confirm_delete_files = false;
                            self.reload_current_dir();
                        }
                        if widgets::desktop_button(ui, i18n.t("Cancel"), false).clicked() {
                            self.confirm_delete_files = false;
                        }
                    });
                });
        }

        if self.confirm_delete_folder {
            let mut ov_count = 0usize;
            let mut total_files = 0usize;
            for entry in WalkDir::new(&self.current_dir)
                .follow_links(false)
                .into_iter()
                .filter_map(Result::ok)
            {
                if entry.file_type().is_file() {
                    total_files += 1;
                    if is_supported_overlay_path(entry.path()) {
                        ov_count += 1;
                    }
                }
            }
            let dir_name = self
                .current_dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("folder")
                .to_string();
            egui::Window::new(i18n.t("Delete Folder"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(if i18n.is_pt_br() {
                        format!(
                            "Excluir '{dir_name}' contendo {total_files} arquivo(s) ({ov_count} moldura(s))?"
                        )
                    } else {
                        format!(
                            "Delete '{dir_name}' containing {total_files} file(s) ({ov_count} overlay(s))?"
                        )
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if widgets::primary_button(ui, i18n.t("Delete")).clicked() {
                            if is_strictly_inside_root(&self.current_dir, &self.overlays_root) {
                                let _ = fs::remove_dir_all(&self.current_dir);
                                self.modified = true;
                                self.current_dir = self.overlays_root.clone();
                                self.reload_tree();
                            } else {
                                self.status = Some(
                                    "Blocked unsafe folder delete outside overlays root".to_string(),
                                );
                            }
                            self.confirm_delete_folder = false;
                        }
                        if widgets::desktop_button(ui, i18n.t("Cancel"), false).clicked() {
                            self.confirm_delete_folder = false;
                        }
                    });
                });
        }

        if self.confirm_restore_defaults {
            egui::Window::new(i18n.t("Restore Default Overlays"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(i18n.t("Restore all default shipped overlays into the library?"));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if widgets::primary_button(ui, i18n.t("Restore")).clicked() {
                            self.confirm_restore_defaults = false;
                            self.busy_dialog = true;
                            self.status = Some(
                                if i18n.is_pt_br() {
                                    "Restaurando molduras padrão..."
                                } else {
                                    "Restoring default overlays..."
                                }
                                .to_string(),
                            );
                            let root = self.overlays_root.clone();
                            let tx = self.async_tx.clone();
                            let ctx_c = ctx.clone();
                            std::thread::spawn(move || {
                                let res = tokentool_assets::restore_default_overlays(&root);
                                let _ = tx.send(MgrAsyncEvent::RestoredDefaults(res));
                                ctx_c.request_repaint();
                            });
                        }
                        if widgets::desktop_button(ui, i18n.t("Cancel"), false).clicked() {
                            self.confirm_restore_defaults = false;
                        }
                    });
                });
        }
    }
}

fn draw_folder_tree(
    ui: &mut egui::Ui,
    node: &OverlayDirNode,
    current_dir: &Path,
    picked: &mut Option<PathBuf>,
    i18n: &tokentool_assets::I18n,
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
                if ui.selectable_label(selected, i18n.t("(open folder)")).clicked() {
                    *picked = Some(node.path.clone());
                }
                for sub in &node.subdirs {
                    draw_folder_tree(ui, sub, current_dir, picked, i18n);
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
