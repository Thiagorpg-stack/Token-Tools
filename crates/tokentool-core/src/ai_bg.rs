//! Smart & Local AI Background Removal (Roadmap #13):
//! 1. Optional local ONNX neural segmentation (`~/.tokentool-rptools/ai/*.onnx`, supporting
//!    `u2netp.onnx`, `u2net.onnx`, `isnet-general-use.onnx`, `rmbg-1.4.onnx` via local `onnxruntime`),
//!    combined with full-resolution boundary snapping and detached speck cleanup.
//! 2. Built-in zero-download **Smart Cutout** (perceptual border-vs-core Lab k-means +
//!    edge-preserving GrabCut-style MRF relaxation + full-resolution boundary snapping +
//!    enclosed background-pocket removal + detached speck/watermark pruning).

use image::{imageops::FilterType, GrayImage, Luma, RgbaImage};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use std::process::{Command, Stdio};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::OnceLock;

pub const DEFAULT_ONNX_MODEL_FILENAME: &str = "u2netp.onnx";
pub const DEFAULT_ONNX_MODEL_URL: &str =
    "https://github.com/danielgatis/rembg/releases/download/v0.0.0/u2netp.onnx";
pub const DEFAULT_ONNX_MODEL_SHA256: &str =
    "309c8469258dda742793dce0ebea8e6dd393174f89934733ecc8b14c76f4ddd8";
pub const MAX_ONNX_MODEL_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct AiBgBackendStatus {
    pub ai_dir: PathBuf,
    pub installed_model: Option<PathBuf>,
    pub onnx_runner_available: bool,
}

impl AiBgBackendStatus {
    pub fn active_backend_label(&self) -> String {
        if let Some(ref model) = self.installed_model {
            let name = model
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("model.onnx");
            if self.onnx_runner_available {
                format!("Local ONNX ({name})")
            } else {
                format!(
                    "Smart Cutout (ONNX model '{name}' found; install python onnxruntime for neural mode)"
                )
            }
        } else {
            #[cfg(target_arch = "wasm32")]
            {
                "Built-in Smart Cutout (Browser WASM)".to_string()
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                "Built-in Smart Cutout (Offline)".to_string()
            }
        }
    }
}

/// Inspect `~/.tokentool-rptools/ai/` for installed ONNX segmentation models and runtime availability.
pub fn detect_ai_bg_status(ai_dir: &Path) -> AiBgBackendStatus {
    #[cfg(target_arch = "wasm32")]
    {
        return AiBgBackendStatus {
            ai_dir: ai_dir.to_path_buf(),
            installed_model: None,
            onnx_runner_available: false,
        };
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let preferred = [
            "rmbg-1.4.onnx",
            "isnet-general-use.onnx",
            "u2net.onnx",
            "u2netp.onnx",
        ];
        let mut installed_model = None;
        if ai_dir.is_dir() {
            for name in preferred {
                let p = ai_dir.join(name);
                if p.is_file() {
                    installed_model = Some(p);
                    break;
                }
            }
            if installed_model.is_none() {
                if let Ok(rd) = std::fs::read_dir(ai_dir) {
                    for entry in rd.flatten() {
                        let p = entry.path();
                        if p.extension()
                            .and_then(|e| e.to_str())
                            .map(|e| e.eq_ignore_ascii_case("onnx"))
                            .unwrap_or(false)
                        {
                            installed_model = Some(p);
                            break;
                        }
                    }
                }
            }
        }

        let onnx_runner_available = installed_model.is_some() && probe_local_onnx_runner();
        AiBgBackendStatus {
            ai_dir: ai_dir.to_path_buf(),
            installed_model,
            onnx_runner_available,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn resolve_trusted_python_exe() -> Option<PathBuf> {
    let cwd_canon = std::env::current_dir()
        .ok()
        .and_then(|d| std::fs::canonicalize(d).ok());

    let is_safe_dir = |dir: &Path| -> bool {
        if dir.as_os_str().is_empty() || dir == Path::new(".") {
            return false;
        }
        // Skip CWD so an attacker-controlled `python.exe` inside Downloads or an extracted folder is never run.
        if let (Some(ref cwd_c), Ok(dir_c)) = (&cwd_canon, std::fs::canonicalize(dir)) {
            if &dir_c == cwd_c {
                return false;
            }
        }
        true
    };

    #[cfg(windows)]
    let exe_names = ["python.exe", "python3.exe"];
    #[cfg(not(windows))]
    let exe_names = ["python3", "python"];

    if let Some(path_os) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_os) {
            if !is_safe_dir(&dir) {
                continue;
            }
            for name in exe_names {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    // Skip Windows Microsoft Store stub (`WindowsApps\python.exe`) which fails with exit code 9009
                    #[cfg(windows)]
                    if candidate
                        .to_string_lossy()
                        .to_ascii_lowercase()
                        .contains(r"\windowsapps\")
                    {
                        continue;
                    }
                    return Some(candidate);
                }
            }
        }
    }

    #[cfg(windows)]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let py_base = PathBuf::from(local).join("Programs").join("Python");
            if let Ok(rd) = std::fs::read_dir(&py_base) {
                let mut dirs: Vec<PathBuf> = rd
                    .filter_map(Result::ok)
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect();
                dirs.sort();
                dirs.reverse();
                for d in dirs {
                    let exe = d.join("python.exe");
                    if exe.is_file() {
                        return Some(exe);
                    }
                }
            }
        }
    }
    None
}

#[cfg(not(target_arch = "wasm32"))]
fn configure_safe_python_cmd(py_exe: &Path, work_dir: &Path) -> Command {
    let mut cmd = Command::new(py_exe);
    cmd.current_dir(work_dir)
        .env_remove("PYTHONPATH")
        .env_remove("PYTHONHOME")
        .env_remove("PYTHONSTARTUP")
        .env_remove("PYTHONUSERBASE")
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

#[cfg(not(target_arch = "wasm32"))]
fn wait_with_timeout(
    mut child: std::process::Child,
    timeout: std::time::Duration,
) -> Result<std::process::Output, String> {
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                return child
                    .wait_with_output()
                    .map_err(|e| format!("Failed collecting runner output: {e}"));
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("ONNX runner timed out".to_string());
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                return Err(format!("ONNX runner wait error: {e}"));
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn cached_python_onnx_exe() -> Option<&'static PathBuf> {
    static CACHED: OnceLock<Option<PathBuf>> = OnceLock::new();
    CACHED
        .get_or_init(|| {
            let py_exe = resolve_trusted_python_exe()?;
            let tmp = tempfile::tempdir().ok()?;
            let mut cmd = configure_safe_python_cmd(&py_exe, tmp.path());
            cmd.args([
                "-c",
                "import os, sys; sys.path = [p for p in sys.path if p not in ('', '.', os.getcwd())]; import onnxruntime, numpy, PIL; print('ok')",
            ]);
            let child = cmd.spawn().ok()?;
            let out = wait_with_timeout(child, std::time::Duration::from_secs(12)).ok()?;
            if out.status.success() {
                Some(py_exe)
            } else {
                None
            }
        })
        .as_ref()
}

#[cfg(not(target_arch = "wasm32"))]
fn probe_local_onnx_runner() -> bool {
    cached_python_onnx_exe().is_some()
}

fn has_transparent_perimeter(portrait: &RgbaImage) -> bool {
    let (ow, oh) = portrait.dimensions();
    if ow == 0 || oh == 0 {
        return false;
    }
    let mut border_total = 0u32;
    let mut border_trans = 0u32;
    for x in 0..ow {
        border_total += 2;
        if portrait.get_pixel(x, 0)[3] < 20 {
            border_trans += 1;
        }
        if portrait.get_pixel(x, oh - 1)[3] < 20 {
            border_trans += 1;
        }
    }
    for y in 0..oh {
        border_total += 2;
        if portrait.get_pixel(0, y)[3] < 20 {
            border_trans += 1;
        }
        if portrait.get_pixel(ow - 1, y)[3] < 20 {
            border_trans += 1;
        }
    }
    border_total > 0 && (border_trans as f32 / border_total as f32) > 0.45
}

/// High-level Smart / AI background remover returning an **erase mask** (`255` = erase background,
/// `0` = keep subject) compatible with `PortraitMasks.erase_mask`, plus the backend name used.
///
/// `sensitivity`: `0.0..1.0` (default `0.50`; higher values erase more aggressively).
pub fn smart_ai_remove_bg(
    portrait: &RgbaImage,
    ai_dir: Option<&Path>,
    sensitivity: f32,
) -> (GrayImage, String) {
    let (ow, oh) = portrait.dimensions();
    if ow == 0 || oh == 0 {
        return (GrayImage::new(ow, oh), "No-op".to_string());
    }

    // Preserve already-transparent PNG cutouts losslessly (never degrade clean original alpha!)
    if has_transparent_perimeter(portrait) {
        return (
            GrayImage::from_pixel(ow, oh, Luma([0u8])),
            "Existing Alpha Preserved".to_string(),
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    if let Some(dir) = ai_dir {
        let status = detect_ai_bg_status(dir);
        if status.onnx_runner_available {
            if let Some(ref model) = status.installed_model {
                match run_local_onnx_segmentation(portrait, model) {
                    Ok(mut mask) => {
                        let name = model
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("model.onnx");
                        // Sanity guard: if neural model erased >94% of the image (e.g. a full-bleed
                        // painted scene with no isolatable subject like a landscape), keep the full scene
                        // intact rather than returning a shredded 1% smear!
                        let kept = mask.as_raw().iter().filter(|&&v| v < 128).count();
                        let total = mask.as_raw().len().max(1);
                        if kept * 100 < total * 6 {
                            return (
                                GrayImage::from_pixel(ow, oh, Luma([0u8])),
                                format!("Local ONNX ({name}, full scene preserved)"),
                            );
                        }
                        // Light boundary tightening + detached watermark speck cleanup ONLY
                        let bg_clusters = sample_fullres_border_clusters(portrait);
                        refine_mask_fullres_and_clean_specks(
                            portrait,
                            &mut mask,
                            &bg_clusters,
                            sensitivity,
                            true,
                        );
                        return (mask, format!("Local ONNX ({name})"));
                    }
                    Err(_) => {}
                }
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = ai_dir;
    let mask = smart_foreground_cutout(portrait, sensitivity);
    (mask, "Built-in Smart Cutout".to_string())
}

/// Execute a local `.onnx` saliency model (`u2netp`, `u2net`, `isnet`, `rmbg-1.4`) out-of-process
/// via installed Python `onnxruntime` + `PIL` + `numpy` (zero fragile C ABI / DLL crashes).
#[cfg(not(target_arch = "wasm32"))]
fn run_local_onnx_segmentation(
    portrait: &RgbaImage,
    model_path: &Path,
) -> Result<GrayImage, String> {
    let py_exe = cached_python_onnx_exe()
        .ok_or_else(|| "Trusted Python ONNX runtime not available".to_string())?;
    let tmp_dir = tempfile::Builder::new()
        .prefix("tokentool_ai_bg_")
        .tempdir()
        .map_err(|e| format!("Failed creating temp directory: {e}"))?;
    let in_png = tmp_dir.path().join("in.png");
    let out_png = tmp_dir.path().join("out.png");

    portrait
        .save(&in_png)
        .map_err(|e| format!("Failed writing temp input: {e}"))?;

    let py_script = r#"
import os, sys
sys.path = [p for p in sys.path if p not in ('', '.', os.getcwd())]
import numpy as np, onnxruntime as ort
from PIL import Image

model_path, in_path, out_path = sys.argv[1], sys.argv[2], sys.argv[3]
so = ort.SessionOptions()
so.log_severity_level = 3
avail = ort.get_available_providers()
providers = [p for p in ("DmlExecutionProvider", "CPUExecutionProvider") if p in avail] or ["CPUExecutionProvider"]
sess = ort.InferenceSession(model_path, sess_options=so, providers=providers)
inp = sess.get_inputs()[0]
shape = inp.shape
th = shape[2] if isinstance(shape[2], int) and shape[2] > 0 else 320
tw = shape[3] if isinstance(shape[3], int) and shape[3] > 0 else 320

img = Image.open(in_path).convert("RGB")
ow, oh = img.size
resized = img.resize((tw, th), Image.Resampling.BILINEAR)
arr = np.asarray(resized, dtype=np.float32) / 255.0
ml = model_path.lower()
if "rmbg" in ml or "isnet" in ml:
    arr = (arr - 0.5) / 1.0
else:
    mean = np.array([0.485, 0.456, 0.406], dtype=np.float32)
    std = np.array([0.229, 0.224, 0.225], dtype=np.float32)
    arr = (arr - mean) / std
tensor = np.transpose(arr, (2, 0, 1))[None, :, :, :].astype(np.float32)

out = sess.run(None, {inp.name: tensor})[0]
pred = np.squeeze(out)
if pred.ndim == 3:
    pred = pred[0]
mn, mx = float(pred.min()), float(pred.max())
if mx > mn:
    pred = (pred - mn) / (mx - mn)
# Crisp S-curve contrast tightening so semi-transparent background fog cleans up cleanly
pred = np.clip((pred - 0.28) / 0.44, 0.0, 1.0)
pred = pred * pred * (3.0 - 2.0 * pred)
# TokenTool erase_mask convention: 255 = erase background, 0 = keep foreground
erase = np.clip((1.0 - pred) * 255.0, 0, 255).astype(np.uint8)
Image.fromarray(erase, mode="L").resize((ow, oh), Image.Resampling.BILINEAR).save(out_path)
"#;

    let mut cmd = configure_safe_python_cmd(py_exe, tmp_dir.path());
    cmd.arg("-c")
        .arg(py_script)
        .arg(model_path)
        .arg(&in_png)
        .arg(&out_png);

    let child = cmd
        .spawn()
        .map_err(|e| format!("ONNX runner spawn failed: {e}"))?;
    let output = wait_with_timeout(child, std::time::Duration::from_secs(60))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("ONNX runner failed: {stderr}"));
    }

    image::open(&out_png)
        .map(|img| img.to_luma8())
        .map_err(|e| format!("Failed reading ONNX output mask: {e}"))
}

/// Pure-Rust zero-download **Smart Foreground Cutout** designed for RPG portraits & illustrations
/// (solid, studio white, gradient, vignette, or lightly textured book backgrounds).
///
/// Includes full-resolution boundary snapping (eliminates chunky white halos), enclosed
/// background-pocket removal (clears white pockets trapped between weapons & armor),
/// and detached tiny speck/watermark removal.
///
/// Returns an **erase mask** (`255` = erase background, `0` = keep foreground subject).
pub fn smart_foreground_cutout(portrait: &RgbaImage, sensitivity: f32) -> GrayImage {
    let (ow, oh) = portrait.dimensions();
    if ow == 0 || oh == 0 {
        return GrayImage::new(ow, oh);
    }

    if has_transparent_perimeter(portrait) {
        return GrayImage::from_pixel(ow, oh, Luma([0u8]));
    }

    // Downsample working resolution to <= 256px on longest edge for < 25ms interactive speed.
    let max_dim = 256u32;
    let scale = (max_dim as f32 / ow.max(oh) as f32).min(1.0);
    let w = ((ow as f32 * scale).round() as u32).max(16);
    let h = ((oh as f32 * scale).round() as u32).max(16);
    let small = if w == ow && h == oh {
        portrait.clone()
    } else {
        image::imageops::resize(portrait, w, h, FilterType::Triangle)
    };

    let n = (w * h) as usize;
    let mut lab = vec![[0.0f32; 3]; n];
    for y in 0..h {
        for x in 0..w {
            let px = small.get_pixel(x, y);
            lab[(y * w + x) as usize] = rgb_to_approx_lab(px[0], px[1], px[2]);
        }
    }

    // 1. Collect background samples from top/left/right border strips & bottom outer corners
    let border_w = ((w.min(h) as f32) * 0.05).round().max(2.0) as u32;
    let mut bg_samples = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let near_top = y < border_w;
            let near_side = x < border_w || x >= w - border_w;
            let near_bottom_corner = y >= h - border_w && (x < w / 5 || x >= (w * 4) / 5);
            if near_top || near_side || near_bottom_corner {
                bg_samples.push(lab[(y * w + x) as usize]);
            }
        }
    }
    let bg_clusters = kmeans_lab(&bg_samples, 6, 8);

    // 2. Collect interior foreground samples from center-upper portrait core
    let mut fg_samples = Vec::new();
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.48;
    let rx = w as f32 * 0.28;
    let ry = h as f32 * 0.34;
    for y in 0..h {
        for x in 0..w {
            let dx = (x as f32 - cx) / rx.max(1.0);
            let dy = (y as f32 - cy) / ry.max(1.0);
            if dx * dx + dy * dy <= 1.0 {
                let c = lab[(y * w + x) as usize];
                let d_bg = min_cluster_dist(&c, &bg_clusters);
                if d_bg > 10.0 {
                    fg_samples.push(c);
                }
            }
        }
    }
    if fg_samples.len() < 16 {
        for y in (h / 4)..((h * 3) / 4) {
            for x in (w / 4)..((w * 3) / 4) {
                fg_samples.push(lab[(y * w + x) as usize]);
            }
        }
    }
    let fg_clusters = kmeans_lab(&fg_samples, 6, 8);

    // 3. Sobel edge energy
    let mut edge = vec![0.0f32; n];
    for y in 1..(h - 1) {
        for x in 1..(w - 1) {
            let idx = (y * w + x) as usize;
            let gx = lab_dist(&lab[idx + 1], &lab[idx - 1]);
            let gy = lab_dist(&lab[idx + w as usize], &lab[idx - w as usize]);
            edge[idx] = (gx * gx + gy * gy).sqrt();
        }
    }

    // 4. Initial foreground probability P_fg in [0, 1]
    let sens = sensitivity.clamp(0.0, 1.0);
    let bg_scale = 18.0 + (1.0 - sens) * 20.0;
    let mut prob_fg = vec![0.5f32; n];
    for y in 0..h {
        let ny = (y as f32 / (h - 1).max(1) as f32) * 2.0 - 1.0;
        for x in 0..w {
            let nx = (x as f32 / (w - 1).max(1) as f32) * 2.0 - 1.0;
            let idx = (y * w + x) as usize;
            let c = lab[idx];
            let d_bg = min_cluster_dist(&c, &bg_clusters);
            let d_fg = min_cluster_dist(&c, &fg_clusters);

            let color_score = (d_bg / bg_scale) - 0.55 * (d_fg / (bg_scale * 1.15));
            let radial = (nx * nx * 0.9 + (ny - 0.08).powi(2) * 0.75).sqrt();
            let spatial = (0.85 - radial) * 0.35;
            let edge_boost = (edge[idx] / 65.0).min(0.45);

            let logit = (color_score + spatial + edge_boost - (sens - 0.5) * 0.85) * 3.0;
            prob_fg[idx] = 1.0 / (1.0 + (-logit).exp());
        }
    }

    // 5. Iterative edge-preserving bilateral MRF spatial smoothing (4 passes)
    let mut next_prob = vec![0.0f32; n];
    let inv_two_sigma2 = 1.0 / (2.0 * 18.0 * 18.0);
    for _ in 0..4 {
        for y in 0..h {
            for x in 0..w {
                let idx = (y * w + x) as usize;
                let c0 = lab[idx];
                let mut wsum = 1.4f32;
                let mut vsum = prob_fg[idx] * 1.4;
                for (dx, dy) in [
                    (-1i32, 0),
                    (1, 0),
                    (0, -1),
                    (0, 1),
                    (-1, -1),
                    (1, -1),
                    (-1, 1),
                    (1, 1),
                ] {
                    let nx = x as i32 + dx;
                    let ny = y as i32 + dy;
                    if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                        continue;
                    }
                    let nidx = (ny as u32 * w + nx as u32) as usize;
                    let d2 = lab_dist_sq(&c0, &lab[nidx]);
                    let weight = (-d2 * inv_two_sigma2).exp();
                    wsum += weight;
                    vsum += prob_fg[nidx] * weight;
                }
                next_prob[idx] = (vsum / wsum).clamp(0.0, 1.0);
            }
        }
        std::mem::swap(&mut prob_fg, &mut next_prob);
    }

    // 6. Connected-component exterior BFS
    let bg_thresh = 0.44 + (sens - 0.5) * 0.22;
    let mut exterior_bg = vec![false; n];
    let mut queue = VecDeque::new();
    let seed_if_bg = |x: u32, y: u32, ext: &mut [bool], q: &mut VecDeque<(u32, u32)>| {
        let idx = (y * w + x) as usize;
        if !ext[idx] && prob_fg[idx] < bg_thresh + 0.10 {
            ext[idx] = true;
            q.push_back((x, y));
        }
    };
    for x in 0..w {
        seed_if_bg(x, 0, &mut exterior_bg, &mut queue);
        if x < w / 5 || x >= (w * 4) / 5 {
            seed_if_bg(x, h - 1, &mut exterior_bg, &mut queue);
        }
    }
    for y in 0..h {
        seed_if_bg(0, y, &mut exterior_bg, &mut queue);
        seed_if_bg(w - 1, y, &mut exterior_bg, &mut queue);
    }

    while let Some((x, y)) = queue.pop_front() {
        for (dx, dy) in [(-1i32, 0), (1, 0), (0, -1), (0, 1)] {
            let nx = x as i32 + dx;
            let ny = y as i32 + dy;
            if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                continue;
            }
            let nidx = (ny as u32 * w + nx as u32) as usize;
            if !exterior_bg[nidx] && prob_fg[nidx] < bg_thresh {
                exterior_bg[nidx] = true;
                queue.push_back((nx as u32, ny as u32));
            }
        }
    }

    // 7. Build working-resolution erase mask
    let mut small_erase = GrayImage::from_pixel(w, h, Luma([0u8]));
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) as usize;
            if exterior_bg[idx] {
                small_erase.put_pixel(x, y, Luma([255u8]));
            }
        }
    }

    let mut full_erase = if w == ow && h == oh {
        small_erase
    } else {
        image::imageops::resize(&small_erase, ow, oh, FilterType::Triangle)
    };

    // 8. Full-resolution boundary snapping + enclosed pocket clearing + speck removal!
    refine_mask_fullres_and_clean_specks(portrait, &mut full_erase, &bg_clusters, sens, false);
    full_erase
}

#[cfg(not(target_arch = "wasm32"))]
fn sample_fullres_border_clusters(portrait: &RgbaImage) -> Vec<[f32; 3]> {
    let (w, h) = portrait.dimensions();
    let step = (w.max(h) / 64).max(1);
    let mut samples = Vec::new();
    let mut x = 0;
    while x < w {
        let p0 = portrait.get_pixel(x, 0);
        samples.push(rgb_to_approx_lab(p0[0], p0[1], p0[2]));
        if x < w / 5 || x >= (w * 4) / 5 {
            let p1 = portrait.get_pixel(x, h - 1);
            samples.push(rgb_to_approx_lab(p1[0], p1[1], p1[2]));
        }
        x += step;
    }
    let mut y = 0;
    while y < h {
        let p0 = portrait.get_pixel(0, y);
        let p1 = portrait.get_pixel(w - 1, y);
        samples.push(rgb_to_approx_lab(p0[0], p0[1], p0[2]));
        samples.push(rgb_to_approx_lab(p1[0], p1[1], p1[2]));
        y += step;
    }
    kmeans_lab(&samples, 4, 6)
}

/// Three precision post-processing steps run at full portrait resolution:
/// 1. **High-Res Boundary Snapping**: tightens upsampled soft masks right onto crisp subject edges
///    (eliminates chunky 5px white halos around dark armor/hair on studio backdrops).
/// 2. **Enclosed Background-Pocket Clearing**: removes large trapped background triangles (e.g. white
///    space between a spear shaft and armor) when the border background is uniform/clean.
/// 3. **Detached Speck / Watermark Pruning**: removes tiny disconnected specks in outer corners.
fn refine_mask_fullres_and_clean_specks(
    portrait: &RgbaImage,
    mask: &mut GrayImage,
    bg_clusters: &[[f32; 3]],
    sensitivity: f32,
    is_neural_mask: bool,
) {
    let (w, h) = portrait.dimensions();
    if w < 16 || h < 16 || mask.dimensions() != (w, h) {
        return;
    }
    let wu = w as usize;
    let hu = h as usize;
    let n = wu * hu;
    let raw = portrait.as_raw();
    let mraw = mask.as_mut();

    // Measure border color uniformity: if >= 65% of outer perimeter pixels are within 14 Lab units
    // of a single dominant corner cluster, this portrait has a clean studio/solid background!
    let mut corner_samples = Vec::new();
    for (cx, cy) in [(1, 1), (w - 2, 1), (1, h / 3), (w - 2, h / 3)] {
        let p = portrait.get_pixel(cx, cy);
        corner_samples.push(rgb_to_approx_lab(p[0], p[1], p[2]));
    }
    let mut border_match = 0usize;
    let mut border_total = 0usize;
    let step = (w.max(h) / 48).max(1);
    let mut x = 0;
    while x < w {
        let p = portrait.get_pixel(x, 1);
        let c = rgb_to_approx_lab(p[0], p[1], p[2]);
        if min_cluster_dist(&c, &corner_samples) < 16.0 {
            border_match += 1;
        }
        border_total += 1;
        x += step;
    }
    let mut y = 0;
    while y < h {
        for bx in [1, w - 2] {
            let p = portrait.get_pixel(bx, y);
            let c = rgb_to_approx_lab(p[0], p[1], p[2]);
            if min_cluster_dist(&c, &corner_samples) < 16.0 {
                border_match += 1;
            }
            border_total += 1;
        }
        y += step;
    }
    let is_uniform_backdrop = border_total > 0 && (border_match * 100 / border_total) >= 62;

    // Step 1: Full-resolution inward boundary snapping (kills upsampled white halos!)
    // For neural masks, stay conservative (max 6px, strict tolerance) so white collars or light armor
    // are NEVER eaten; for heuristic Smart Cutout on uniform backdrops, snap aggressively onto dark silhouettes.
    let max_snap_steps: u16 = if is_neural_mask {
        if is_uniform_backdrop {
            6
        } else {
            2
        }
    } else if is_uniform_backdrop {
        ((w.max(h) / 28) as u16).clamp(8, 32)
    } else {
        ((w.max(h) / 64) as u16).clamp(4, 14)
    };
    let snap_tol = if is_neural_mask {
        9.5
    } else if is_uniform_backdrop {
        14.0 + sensitivity.clamp(0.0, 1.0) * 10.0
    } else {
        11.0 + sensitivity.clamp(0.0, 1.0) * 8.0
    };
    let snap_clusters = if is_uniform_backdrop {
        &corner_samples[..]
    } else {
        bg_clusters
    };

    let mut snap_dist = vec![u16::MAX; n];
    let mut q = VecDeque::new();
    for i in 0..n {
        if mraw[i] >= 180 {
            snap_dist[i] = 0;
            // Only enqueue pixels on the frontier adjacent to non-erased pixels
            let px = i % wu;
            let py = i / wu;
            let on_edge = (px > 0 && mraw[i - 1] < 180)
                || (px + 1 < wu && mraw[i + 1] < 180)
                || (py > 0 && mraw[i - wu] < 180)
                || (py + 1 < hu && mraw[i + wu] < 180);
            if on_edge {
                q.push_back(i);
            }
        }
    }

    while let Some(idx) = q.pop_front() {
        let d = snap_dist[idx];
        if d >= max_snap_steps {
            continue;
        }
        let px = idx % wu;
        let py = idx / wu;
        let neigh = [
            (px > 0, idx.wrapping_sub(1)),
            (px + 1 < wu, idx + 1),
            (py > 0, idx.wrapping_sub(wu)),
            (py + 1 < hu, idx + wu),
        ];
        for (ok, ni) in neigh {
            if !ok || snap_dist[ni] != u16::MAX {
                continue;
            }
            let c = rgb_to_approx_lab(raw[ni * 4], raw[ni * 4 + 1], raw[ni * 4 + 2]);
            if min_cluster_dist(&c, snap_clusters) <= snap_tol {
                snap_dist[ni] = d + 1;
                mraw[ni] = 255;
                q.push_back(ni);
            }
        }
    }

    // Step 2: Enclosed background-pocket clearing (ONLY for heuristic Smart Cutout when backdrop
    // is clean/uniform — neural ONNX models already segment enclosed pockets semantically without
    // accidentally eating white shirt collars or light armor plates!)
    if !is_neural_mask && is_uniform_backdrop {
        let pocket_tol = 9.0 + sensitivity.clamp(0.0, 1.0) * 4.0;
        let min_pocket_area = (n / 420).max(48); // >= 0.24% of canvas so eyes/teeth stay untouched!
        let mut visited = vec![false; n];
        let mut comp_buf = Vec::new();
        let mut pq = VecDeque::new();

        for start in 0..n {
            if visited[start] || mraw[start] >= 180 {
                continue;
            }
            let c0 = rgb_to_approx_lab(raw[start * 4], raw[start * 4 + 1], raw[start * 4 + 2]);
            if min_cluster_dist(&c0, &corner_samples) > pocket_tol {
                visited[start] = true;
                continue;
            }

            comp_buf.clear();
            visited[start] = true;
            pq.push_back(start);
            while let Some(idx) = pq.pop_front() {
                comp_buf.push(idx);
                let px = idx % wu;
                let py = idx / wu;
                let neigh = [
                    (px > 0, idx.wrapping_sub(1)),
                    (px + 1 < wu, idx + 1),
                    (py > 0, idx.wrapping_sub(wu)),
                    (py + 1 < hu, idx + wu),
                ];
                for (ok, ni) in neigh {
                    if !ok || visited[ni] || mraw[ni] >= 180 {
                        continue;
                    }
                    let c = rgb_to_approx_lab(raw[ni * 4], raw[ni * 4 + 1], raw[ni * 4 + 2]);
                    if min_cluster_dist(&c, &corner_samples) <= pocket_tol {
                        visited[ni] = true;
                        pq.push_back(ni);
                    }
                }
            }

            if comp_buf.len() >= min_pocket_area {
                // Only erase pocket if it isn't a huge solid white character body (> 35% of image)
                if comp_buf.len() * 100 < n * 35 {
                    for &idx in &comp_buf {
                        mraw[idx] = 255;
                    }
                }
            }
        }
    }

    // Step 2b: Flat pure-white (#F6F6F6..#FFFFFF) sticker-backdrop pocket cleanup
    // (catches pre-framed white-circle tokens like Golem whose outer corners are black but whose
    // interior backdrop between arms/legs is flat pure white #FFFFFF, without touching shaded clothing!)
    {
        let min_white_pocket = (n / 300).max(64);
        let mut wvis = vec![false; n];
        let mut wcomp = Vec::new();
        let mut wq = VecDeque::new();
        let is_pure_white = |i: usize| -> bool {
            let r = raw[i * 4];
            let g = raw[i * 4 + 1];
            let b = raw[i * 4 + 2];
            r >= 246 && g >= 246 && b >= 246
        };
        for start in 0..n {
            if wvis[start] || mraw[start] >= 180 || !is_pure_white(start) {
                continue;
            }
            wcomp.clear();
            let mut touches_erased_edge = false;
            wvis[start] = true;
            wq.push_back(start);
            while let Some(idx) = wq.pop_front() {
                wcomp.push(idx);
                let px = idx % wu;
                let py = idx / wu;
                let neigh = [
                    (px > 0, idx.wrapping_sub(1)),
                    (px + 1 < wu, idx + 1),
                    (py > 0, idx.wrapping_sub(wu)),
                    (py + 1 < hu, idx + wu),
                ];
                for (ok, ni) in neigh {
                    if !ok {
                        touches_erased_edge = true;
                        continue;
                    }
                    if mraw[ni] >= 180 {
                        touches_erased_edge = true;
                        continue;
                    }
                    if !wvis[ni] && is_pure_white(ni) {
                        wvis[ni] = true;
                        wq.push_back(ni);
                    }
                }
            }
            if touches_erased_edge
                && wcomp.len() >= min_white_pocket
                && wcomp.len() * 100 < n * 35
            {
                for &idx in &wcomp {
                    mraw[idx] = 255;
                }
            }
        }
    }

    // Step 3: Detached tiny speck / corner watermark removal
    let mut fg_visited = vec![false; n];
    let mut components: Vec<Vec<usize>> = Vec::new();
    let mut fq = VecDeque::new();
    let mut total_fg = 0usize;

    for start in 0..n {
        if fg_visited[start] || mraw[start] >= 160 {
            continue;
        }
        let mut comp = Vec::new();
        fg_visited[start] = true;
        fq.push_back(start);
        while let Some(idx) = fq.pop_front() {
            comp.push(idx);
            let px = idx % wu;
            let py = idx / wu;
            let neigh = [
                (px > 0, idx.wrapping_sub(1)),
                (px + 1 < wu, idx + 1),
                (py > 0, idx.wrapping_sub(wu)),
                (py + 1 < hu, idx + wu),
            ];
            for (ok, ni) in neigh {
                if !ok || fg_visited[ni] || mraw[ni] >= 160 {
                    continue;
                }
                fg_visited[ni] = true;
                fq.push_back(ni);
            }
        }
        total_fg += comp.len();
        components.push(comp);
    }

    if components.len() > 1 && total_fg > 0 {
        let largest = components.iter().map(Vec::len).max().unwrap_or(0);
        let speck_limit = (largest / 60).max(24);
        for comp in components {
            if comp.len() < speck_limit {
                for idx in comp {
                    mraw[idx] = 255;
                }
            }
        }
    }

    // Gentle 1px anti-alias feather along hard snapped transitions
    crate::bg_remove::feather_mask_in_place(mask, 1.0);
}

/// Fast approximate perceptual Lab conversion (good distance metric without slow cbrt per pixel).
#[inline]
pub(crate) fn rgb_to_approx_lab(r: u8, g: u8, b: u8) -> [f32; 3] {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let l = (0.299 * rf + 0.587 * gf + 0.114 * bf) * 100.0;
    let a = (rf - gf) * 110.0;
    let bb = (0.5 * (rf + gf) - bf) * 110.0;
    [l, a, bb]
}

#[inline]
fn lab_dist_sq(a: &[f32; 3], b: &[f32; 3]) -> f32 {
    let dl = a[0] - b[0];
    let da = a[1] - b[1];
    let db = a[2] - b[2];
    dl * dl + da * da + db * db
}

#[inline]
fn lab_dist(a: &[f32; 3], b: &[f32; 3]) -> f32 {
    lab_dist_sq(a, b).sqrt()
}

fn min_cluster_dist(c: &[f32; 3], clusters: &[[f32; 3]]) -> f32 {
    let mut best = f32::MAX;
    for cl in clusters {
        let d = lab_dist_sq(c, cl);
        if d < best {
            best = d;
        }
    }
    best.sqrt()
}

fn kmeans_lab(samples: &[[f32; 3]], k: usize, iters: usize) -> Vec<[f32; 3]> {
    if samples.is_empty() {
        return vec![[50.0, 0.0, 0.0]];
    }
    let k = k.min(samples.len()).max(1);
    let mut centers = Vec::with_capacity(k);
    centers.push(samples[0]);
    while centers.len() < k {
        let mut best_idx = 0usize;
        let mut best_d = -1.0f32;
        for (i, s) in samples.iter().enumerate() {
            let mut min_d = f32::MAX;
            for c in &centers {
                let d = lab_dist_sq(s, c);
                if d < min_d {
                    min_d = d;
                }
            }
            if min_d > best_d {
                best_d = min_d;
                best_idx = i;
            }
        }
        centers.push(samples[best_idx]);
    }

    let mut sums = vec![[0.0f32; 3]; k];
    let mut counts = vec![0u32; k];
    for _ in 0..iters {
        for s in &mut sums {
            *s = [0.0; 3];
        }
        for c in &mut counts {
            *c = 0;
        }
        for s in samples {
            let mut best = 0usize;
            let mut best_d = f32::MAX;
            for (ci, c) in centers.iter().enumerate() {
                let d = lab_dist_sq(s, c);
                if d < best_d {
                    best_d = d;
                    best = ci;
                }
            }
            sums[best][0] += s[0];
            sums[best][1] += s[1];
            sums[best][2] += s[2];
            counts[best] += 1;
        }
        for ci in 0..k {
            if counts[ci] > 0 {
                let inv = 1.0 / counts[ci] as f32;
                centers[ci] = [sums[ci][0] * inv, sums[ci][1] * inv, sums[ci][2] * inv];
            }
        }
    }
    centers
}
