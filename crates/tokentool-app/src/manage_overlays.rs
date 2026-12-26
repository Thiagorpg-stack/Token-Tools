use crate::icons::{AppIcon, IconAtlas};
use crate::overlay_tree::{scan_overlay_tree, OverlayDirNode};
use crate::texture_util::rgba_to_texture;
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
    clean_file_name, is_supported_overlay_path, load_overlay, unique_file_path, LoadedOverlay,
    OverlayThumbCache,
};
#[cfg(target_arch = "wasm32")]
use tokentool_core::{load_overlay_from_bytes, LoadedOverlay};
#[cfg(not(target_arch = "wasm32"))]
use walkdir::WalkDir;

#[allow(dead_code)]
#[derive(Default)]
pub struct ManageOverlaysResult {
    pub web_imported: Vec<(String, String, LoadedOverlay)>,
    pub web_deleted: Vec<PathBuf>,
    pub web_restore_defaults: bool,
    pub web_fetch_preview: Option<PathBuf>,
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

#[cfg(not(target_arch = "wasm32"))]
fn collect_all_folders(node: &OverlayDirNode, out: &mut Vec<PathBuf>) {
    out.push(node.path.clone());
    for sub in &node.subdirs {
        collect_all_folders(sub, out);
    }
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
    #[cfg(target_arch = "wasm32")]
    pending_web_detail: Option<PathBuf>,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub last_import_dir: Option<PathBuf>,

    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub show_new_folder_prompt: bool,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub new_folder_name: String,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    show_rename_prompt: bool,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    rename_input: String,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    rename_target: Option<PathBuf>,
    pub confirm_delete_files: bool,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub confirm_delete_folder: bool,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    delete_folder_counts: Option<(usize, usize)>,
    pub confirm_restore_defaults: bool,
    pub status: Option<String>,
    pub modified: bool,

    async_rx: Receiver<MgrAsyncEvent>,
    async_tx: mpsc::Sender<MgrAsyncEvent>,
    #[cfg(not(target_arch = "wasm32"))]
    thumb_req_tx: Option<mpsc::Sender<PathBuf>>,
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
            #[cfg(target_arch = "wasm32")]
            pending_web_detail: None,
            last_import_dir: None,
            show_new_folder_prompt: false,
            new_folder_name: String::new(),
            show_rename_prompt: false,
            rename_input: String::new(),
            rename_target: None,
            confirm_delete_files: false,
            confirm_delete_folder: false,
            delete_folder_counts: None,
            confirm_restore_defaults: false,
            status: None,
            modified: false,
            async_rx,
            async_tx,
            #[cfg(not(target_arch = "wasm32"))]
            thumb_req_tx: None,
            busy_dialog: false,
            requested_thumbs: HashSet::new(),
        };
        st.reload_current_dir();
        st
    }

    pub fn reload_tree(&mut self) {
        self.tree = scan_overlay_tree(&self.overlays_root);
        #[cfg(not(target_arch = "wasm32"))]
        {
            if !self.current_dir.is_dir()
                || !is_dir_inside_or_equal_root(&self.current_dir, &self.overlays_root)
            {
                self.current_dir = self.overlays_root.clone();
            }
            // Incrementally prune thumbs whose files no longer exist instead of clearing all.
            self.local_thumbs.retain(|p, _| p.is_file());
            self.requested_thumbs.retain(|p| p.is_file());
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
        match load_overlay(path) {
            Ok(ov) => self.set_detail_overlay(ctx, ov),
            Err(e) => self.status = Some(format!("Failed reading overlay: {e}")),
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

    #[cfg(target_arch = "wasm32")]
    fn current_web_category(&self) -> String {
        let rel = self
            .current_dir
            .strip_prefix(&self.tree.path)
            .unwrap_or(&self.current_dir);
        let s = rel.to_string_lossy().replace('\\', "/");
        if s.is_empty() || s == "." || s == "overlays" {
            "Custom".to_string()
        } else {
            s
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn validated_copy_into_current_dir(&self, src: &Path) -> Result<PathBuf, String> {
        if !is_dir_inside_or_equal_root(&self.current_dir, &self.overlays_root) {
            return Err("Blocked import outside overlays root".to_string());
        }
        if !src.is_file() || !is_supported_overlay_path(src) {
            return Err("Unsupported overlay file".to_string());
        }
        // Validate decode before copying into the overlays library.
        load_overlay(src).map_err(|e| format!("Invalid overlay '{}': {e}", src.display()))?;
        let stem = src
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("overlay");
        let ext = src.extension().and_then(|s| s.to_str()).unwrap_or("png");
        let dst = unique_file_path(&self.current_dir, stem, ext);
        fs::copy(src, &dst).map_err(|e| format!("Copy failed: {e}"))?;
        Ok(dst)
    }

    fn poll_async(
        &mut self,
        ctx: &egui::Context,
        web_imported: &mut Vec<(String, String, LoadedOverlay)>,
    ) {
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
                        let mut last_err = None;
                        for src in &picked {
                            match self.validated_copy_into_current_dir(src) {
                                Ok(_) => added += 1,
                                Err(e) => last_err = Some(e),
                            }
                        }
                        if added > 0 {
                            self.modified = true;
                            self.status = Some(if let Some(err) = last_err {
                                format!("Imported {added} overlay(s) (some skipped: {err})")
                            } else {
                                format!("Imported {added} overlay(s)")
                            });
                            self.reload_current_dir();
                        } else if let Some(err) = last_err {
                            self.status = Some(err);
                        }
                    }
                    #[cfg(target_arch = "wasm32")]
                    let _ = picked;
                }
                MgrAsyncEvent::WebPickedOverlays(files) => {
                    self.busy_dialog = false;
                    #[cfg(target_arch = "wasm32")]
                    {
                        let category = self.current_web_category();
                        let mut added = 0usize;
                        let mut last_err = None;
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
                            match load_overlay_from_bytes(&stem, ext, &bytes) {
                                Ok(ov) => {
                                    self.set_detail_overlay(ctx, ov.clone());
                                    web_imported.push((category.clone(), stem, ov));
                                    added += 1;
                                }
                                Err(e) => last_err = Some(e),
                            }
                        }
                        if added > 0 {
                            self.status = Some(format!(
                                "Imported {added} custom overlay(s) and saved to browser storage"
                            ));
                        } else if let Some(err) = last_err {
                            self.status = Some(format!("Import failed: {err}"));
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
    fn ensure_thumb_worker(&mut self, ctx: &egui::Context) {
        if self.thumb_req_tx.is_some() {
            return;
        }
        let (req_tx, req_rx) = mpsc::channel::<PathBuf>();
        let cache_dir = self.thumb_cache_dir.clone();
        let tx = self.async_tx.clone();
        let ctx_clone = ctx.clone();
        std::thread::spawn(move || {
            let cache = OverlayThumbCache::new(cache_dir);
            while let Ok(p) = req_rx.recv() {
                if let Ok(thumb) = cache.get_or_generate(&p) {
                    if tx.send(MgrAsyncEvent::LoadedThumb(p, thumb)).is_err() {
                        break;
                    }
                    ctx_clone.request_repaint();
                }
            }
        });
        self.thumb_req_tx = Some(req_tx);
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
        self.ensure_thumb_worker(ctx);
        if let Some(ref req_tx) = self.thumb_req_tx {
            for p in missing {
                if req_tx.send(p.clone()).is_ok() {
                    self.requested_thumbs.insert(p);
                }
            }
        }
    }

    /// Embedded 3-column Manage Overlays view inside `Frames -> Manage Folders`.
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
            if let Some(pending) = self.pending_web_detail.clone() {
                if let Some(ov) = in_memory_overlays.get(&pending).cloned() {
                    self.set_detail_overlay(&ctx, ov);
                    self.pending_web_detail = None;
                }
            }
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
                let category = self.current_web_category();
                let mut added = 0usize;
                let mut last_err = None;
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
                        match load_overlay_from_bytes(&stem, ext, &bytes) {
                            Ok(ov) => {
                                self.set_detail_overlay(&ctx, ov.clone());
                                res.web_imported.push((category.clone(), stem, ov));
                                added += 1;
                            }
                            Err(e) => last_err = Some(e),
                        }
                    }
                }
                if added > 0 {
                    self.status = Some(format!(
                        "Imported {added} custom overlay(s) and saved to browser storage"
                    ));
                } else if let Some(err) = last_err {
                    self.status = Some(format!("Import failed: {err}"));
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                let mut added = 0usize;
                let mut last_err = None;
                for df in dropped {
                    if let Some(src) = df.path {
                        match self.validated_copy_into_current_dir(&src) {
                            Ok(_) => added += 1,
                            Err(e) => last_err = Some(e),
                        }
                    } else if let Some(bytes) = df.bytes {
                        if is_dir_inside_or_equal_root(&self.current_dir, &self.overlays_root) {
                            let ext = Path::new(&df.name)
                                .extension()
                                .and_then(|s| s.to_str())
                                .unwrap_or("png");
                            if tokentool_core::load_overlay_from_bytes("dropped", ext, bytes.as_ref())
                                .is_ok()
                            {
                                let dst =
                                    unique_file_path(&self.current_dir, "dropped_overlay", ext);
                                match fs::write(&dst, bytes.as_ref()) {
                                    Ok(()) => added += 1,
                                    Err(e) => last_err = Some(format!("Write failed: {e}")),
                                }
                            } else {
                                last_err = Some("Dropped file is not a valid overlay".to_string());
                            }
                        } else {
                            last_err = Some("Blocked import outside overlays root".to_string());
                        }
                    }
                }
                if added > 0 {
                    self.modified = true;
                    self.status = Some(format!("Imported {added} overlay(s)"));
                    self.reload_current_dir();
                } else if let Some(err) = last_err {
                    self.status = Some(err);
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
        left_ui.set_clip_rect(left_rect.intersect(ui.clip_rect()));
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
                    self.delete_folder_counts = Some((total_files, ov_count));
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
        center_ui.set_clip_rect(center_rect.intersect(ui.clip_rect()));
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
                #[cfg(not(target_arch = "wasm32"))]
                if self.selected_files.len() == 1
                    && widgets::desktop_button(ui, i18n.t("Rename"), false).clicked()
                {
                    if let Some(target) = self.selected_files.iter().next().cloned() {
                        self.rename_input = target
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("")
                            .to_string();
                        self.rename_target = Some(target);
                        self.show_rename_prompt = true;
                    }
                }
                #[cfg(not(target_arch = "wasm32"))]
                if has_sel {
                    let mut all_folders = Vec::new();
                    collect_all_folders(&self.tree, &mut all_folders);
                    let mut move_target: Option<PathBuf> = None;
                    egui::ComboBox::from_id_salt("mgr_move_to_folder")
                        .selected_text(i18n.t("Move to..."))
                        .width(96.0)
                        .show_ui(ui, |ui| {
                            for folder in all_folders {
                                if folder == self.current_dir {
                                    continue;
                                }
                                let rel = folder
                                    .strip_prefix(&self.overlays_root)
                                    .map(|r| r.display().to_string())
                                    .unwrap_or_default();
                                let label = if rel.is_empty() {
                                    "overlays".to_string()
                                } else {
                                    rel.replace('\\', "/")
                                };
                                if ui.selectable_label(false, label).clicked() {
                                    move_target = Some(folder);
                                }
                            }
                        });
                    if let Some(dst_dir) = move_target {
                        if is_dir_inside_or_equal_root(&dst_dir, &self.overlays_root) {
                            let mut moved = 0usize;
                            let mut last_err = None;
                            let selected: Vec<PathBuf> =
                                self.selected_files.iter().cloned().collect();
                            for src in selected {
                                if !is_strictly_inside_root(&src, &self.overlays_root) {
                                    continue;
                                }
                                let stem = src
                                    .file_stem()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("overlay");
                                let ext =
                                    src.extension().and_then(|s| s.to_str()).unwrap_or("png");
                                let dst = unique_file_path(&dst_dir, stem, ext);
                                match fs::rename(&src, &dst) {
                                    Ok(()) => {
                                        if let Some(t) = self.local_thumbs.remove(&src) {
                                            self.local_thumbs.insert(dst, t);
                                        }
                                        self.requested_thumbs.remove(&src);
                                        moved += 1;
                                    }
                                    Err(e) => last_err = Some(format!("Move failed: {e}")),
                                }
                            }
                            if moved > 0 {
                                self.modified = true;
                                self.status = Some(format!("Moved {moved} overlay(s)"));
                                self.reload_current_dir();
                            } else if let Some(err) = last_err {
                                self.status = Some(err);
                            }
                        }
                    }
                }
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
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        self.busy_dialog = true;
                    }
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
                            let picked =
                                tokentool_platform::pick_open_overlays_multi(init_dir.as_deref());
                            let _ = tx.send(MgrAsyncEvent::PickedOverlays(picked));
                            ctx_c.request_repaint();
                        });
                    }
                }
            },
        );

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
                        let gap = 8.0;
                        let avail = ui.available_width().max(112.0);
                        let cols = ((avail + gap) / (112.0 + gap)).floor().max(1.0) as usize;
                        let card_w = ((avail - gap * (cols.saturating_sub(1) as f32))
                            / cols as f32)
                            .clamp(92.0, 128.0);
                        let thumb_side = (card_w - 12.0).max(64.0);
                        let card_h = thumb_side + 26.0;

                        for row in self.files_in_dir.chunks(cols) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                for p in row {
                                    let is_sel = self.selected_files.contains(p);
                                    let (rect, resp) = ui.allocate_exact_size(
                                        Vec2::new(card_w, card_h),
                                        Sense::click(),
                                    );
                                    let painter = ui.painter_at(rect);

                                    let bg = if is_sel {
                                        theme::ACCENT_SUBTLE
                                    } else if resp.hovered() {
                                        theme::BG_CONTROL
                                    } else {
                                        theme::BG_SECTION
                                    };
                                    let stroke = if is_sel {
                                        Stroke::new(1.5_f32, theme::ACCENT)
                                    } else if resp.hovered() {
                                        Stroke::new(1.0_f32, theme::STROKE)
                                    } else {
                                        Stroke::new(1.0_f32, theme::DIVIDER)
                                    };
                                    painter.rect(
                                        rect,
                                        theme::RADIUS,
                                        bg,
                                        stroke,
                                        StrokeKind::Inside,
                                    );

                                    let thumb_rect = Rect::from_min_size(
                                        Pos2::new(rect.left() + 6.0, rect.top() + 6.0),
                                        Vec2::splat(thumb_side),
                                    );
                                    let tex_opt =
                                        shared_thumbs.get(p).or_else(|| self.local_thumbs.get(p));
                                    if let Some(tex) = tex_opt {
                                        let sz = fit_box(tex.size_vec2(), thumb_side - 4.0);
                                        let draw_rect =
                                            Rect::from_center_size(thumb_rect.center(), sz);
                                        painter.image(
                                            tex.id(),
                                            draw_rect,
                                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                            Color32::WHITE,
                                        );
                                    } else {
                                        let fallback = p
                                            .file_stem()
                                            .and_then(|s| s.to_str())
                                            .unwrap_or("...");
                                        painter.text(
                                            thumb_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            fallback,
                                            egui::FontId::proportional(10.0),
                                            theme::TEXT_MUTED,
                                        );
                                    }

                                    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                                    let short: String = if stem.chars().count() > 13 {
                                        format!(
                                            "{}...",
                                            stem.chars().take(11).collect::<String>()
                                        )
                                    } else {
                                        stem.to_string()
                                    };
                                    painter.text(
                                        Pos2::new(rect.center().x, rect.bottom() - 10.0),
                                        egui::Align2::CENTER_CENTER,
                                        short,
                                        egui::FontId::proportional(10.0),
                                        if is_sel {
                                            theme::ICON_ACTIVE
                                        } else {
                                            theme::TEXT_DIM
                                        },
                                    );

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
                            ui.add_space(gap);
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
            #[cfg(not(target_arch = "wasm32"))]
            self.load_details(&ctx, &p);
            #[cfg(target_arch = "wasm32")]
            if let Some(ov) = in_memory_overlays.get(&p).cloned() {
                self.set_detail_overlay(&ctx, ov);
                self.pending_web_detail = None;
            } else {
                // Request on-demand remote manifest fetch into in_memory_overlays
                self.pending_web_detail = Some(p.clone());
                res.web_fetch_preview = Some(p);
            }
        }

        // RIGHT: Layer & Mask Inspector
        let mut right_ui = ui.new_child(egui::UiBuilder::new().max_rect(right_rect));
        right_ui.set_clip_rect(right_rect.intersect(ui.clip_rect()));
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
                            let name = clean_file_name(&self.new_folder_name);
                            if !name.is_empty()
                                && is_dir_inside_or_equal_root(
                                    &self.current_dir,
                                    &self.overlays_root,
                                )
                            {
                                let target = self.current_dir.join(&name);
                                match fs::create_dir(&target) {
                                    Ok(()) => {
                                        self.modified = true;
                                        self.status = Some(format!("Created folder '{name}'"));
                                        self.reload_tree();
                                    }
                                    Err(e) => {
                                        self.status = Some(format!("Create folder failed: {e}"));
                                    }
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

        if self.show_rename_prompt {
            egui::Window::new(i18n.t("Rename Overlay"))
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(i18n.t("New name:"));
                    ui.text_edit_singleline(&mut self.rename_input);
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if widgets::primary_button(ui, i18n.t("Rename")).clicked() {
                            if let Some(src) = self.rename_target.take() {
                                let stem = clean_file_name(&self.rename_input);
                                if !stem.is_empty()
                                    && is_strictly_inside_root(&src, &self.overlays_root)
                                {
                                    let ext =
                                        src.extension().and_then(|s| s.to_str()).unwrap_or("png");
                                    if let Some(parent) = src.parent() {
                                        let dst = unique_file_path(parent, &stem, ext);
                                        match fs::rename(&src, &dst) {
                                            Ok(()) => {
                                                if let Some(t) = self.local_thumbs.remove(&src) {
                                                    self.local_thumbs.insert(dst.clone(), t);
                                                }
                                                self.requested_thumbs.remove(&src);
                                                self.modified = true;
                                                self.status = Some(format!(
                                                    "Renamed to '{}'",
                                                    dst.file_name()
                                                        .and_then(|s| s.to_str())
                                                        .unwrap_or(&stem)
                                                ));
                                                self.reload_current_dir();
                                            }
                                            Err(e) => {
                                                self.status =
                                                    Some(format!("Rename failed: {e}"));
                                            }
                                        }
                                    }
                                }
                            }
                            self.show_rename_prompt = false;
                        }
                        if widgets::desktop_button(ui, i18n.t("Cancel"), false).clicked() {
                            self.rename_target = None;
                            self.show_rename_prompt = false;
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
                            let mut deleted = 0usize;
                            let mut last_err = None;
                            for p in &self.selected_files {
                                if is_strictly_inside_root(p, &self.overlays_root) {
                                    match fs::remove_file(p) {
                                        Ok(()) => {
                                            self.local_thumbs.remove(p);
                                            self.requested_thumbs.remove(p);
                                            deleted += 1;
                                        }
                                        Err(e) => last_err = Some(format!("Delete failed: {e}")),
                                    }
                                }
                            }
                            self.modified = deleted > 0;
                            self.status = if let Some(err) = last_err {
                                Some(err)
                            } else {
                                Some(format!("Deleted {deleted} overlay(s)"))
                            };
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
            let (total_files, ov_count) = self.delete_folder_counts.unwrap_or((0, 0));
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
                                match fs::remove_dir_all(&self.current_dir) {
                                    Ok(()) => {
                                        self.modified = true;
                                        self.status = Some(format!("Deleted folder '{dir_name}'"));
                                        self.current_dir = self.overlays_root.clone();
                                        self.reload_tree();
                                    }
                                    Err(e) => {
                                        self.status = Some(format!("Delete folder failed: {e}"));
                                    }
                                }
                            } else {
                                self.status = Some(
                                    "Blocked unsafe folder delete outside overlays root"
                                        .to_string(),
                                );
                            }
                            self.delete_folder_counts = None;
                            self.confirm_delete_folder = false;
                        }
                        if widgets::desktop_button(ui, i18n.t("Cancel"), false).clicked() {
                            self.delete_folder_counts = None;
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
