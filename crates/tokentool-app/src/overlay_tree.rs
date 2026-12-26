use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use tokentool_core::is_supported_overlay_path;

#[derive(Clone, Debug)]
pub struct OverlayDirNode {
    pub name: String,
    pub path: PathBuf,
    pub subdirs: Vec<OverlayDirNode>,
    pub files: Vec<PathBuf>,
}

#[cfg(not(target_arch = "wasm32"))]
pub fn scan_overlay_tree(root: &Path) -> OverlayDirNode {
    scan_overlay_tree_depth(root, 0)
}

#[cfg(not(target_arch = "wasm32"))]
fn scan_overlay_tree_depth(root: &Path, depth: usize) -> OverlayDirNode {
    const MAX_OVERLAY_TREE_DEPTH: usize = 8;
    let name = root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("overlays")
        .to_string();
    let mut subdirs = Vec::new();
    let mut files = Vec::new();

    if depth < MAX_OVERLAY_TREE_DEPTH {
        if let Ok(entries) = std::fs::read_dir(root) {
            for entry in entries.filter_map(Result::ok) {
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                // Never traverse symlinks/junctions to prevent directory escape & cycles (CRIT-SEC-03).
                if ft.is_symlink() {
                    continue;
                }
                let p = entry.path();
                if ft.is_dir() {
                    subdirs.push(scan_overlay_tree_depth(&p, depth + 1));
                } else if ft.is_file() && is_supported_overlay_path(&p) {
                    files.push(p);
                }
            }
        }
    }
    subdirs.sort_by_key(|a| a.name.to_lowercase());
    files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));

    OverlayDirNode {
        name,
        path: root.to_path_buf(),
        subdirs,
        files,
    }
}

#[cfg(target_arch = "wasm32")]
pub fn remove_path_from_tree(node: &mut OverlayDirNode, target: &Path) {
    node.files.retain(|p| p != target);
    for sub in &mut node.subdirs {
        remove_path_from_tree(sub, target);
    }
}

#[cfg(target_arch = "wasm32")]
pub fn prune_empty_dirs(node: &mut OverlayDirNode) {
    for sub in &mut node.subdirs {
        prune_empty_dirs(sub);
    }
    node.subdirs
        .retain(|d| !d.files.is_empty() || !d.subdirs.is_empty());
}

#[cfg(target_arch = "wasm32")]
pub fn scan_overlay_tree(root: &Path) -> OverlayDirNode {
    OverlayDirNode {
        name: root
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("overlays")
            .to_string(),
        path: root.to_path_buf(),
        subdirs: Vec::new(),
        files: Vec::new(),
    }
}

pub fn insert_path_into_tree(root: &mut OverlayDirNode, category: &str, vpath: PathBuf) {
    let segments: Vec<&str> = category
        .split(['/', '\\'])
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "overlays" && *s != "." && *s != "..")
        .collect();
    if segments.is_empty() {
        if !root.files.contains(&vpath) {
            root.files.push(vpath);
        }
        return;
    }
    let mut node = root;
    let mut acc_path = PathBuf::new();
    for seg in segments {
        acc_path.push(seg);
        let idx = if let Some(pos) = node.subdirs.iter().position(|d| d.name == seg) {
            pos
        } else {
            node.subdirs.push(OverlayDirNode {
                name: seg.to_string(),
                path: acc_path.clone(),
                subdirs: Vec::new(),
                files: Vec::new(),
            });
            node.subdirs
                .sort_by_key(|a| a.name.to_lowercase());
            node.subdirs
                .iter()
                .position(|d| d.name == seg)
                .unwrap_or(0)
        };
        node = &mut node.subdirs[idx];
    }
    if !node.files.contains(&vpath) {
        node.files.push(vpath);
    }
}

pub fn collect_tree_files(node: &OverlayDirNode, out: &mut Vec<PathBuf>) {
    for d in &node.subdirs {
        collect_tree_files(d, out);
    }
    out.extend(node.files.iter().cloned());
}
