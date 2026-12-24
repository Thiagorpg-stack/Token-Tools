//! Smart & Local AI Background Removal (Roadmap #13):
//! 1. Built-in zero-download **Smart Cutout** (perceptual border-vs-core k-means color model +
//!    edge-preserving GrabCut-style MRF relaxation + border connected-component pruning + halo matting).
//! 2. Optional local ONNX neural segmentation bridge (`~/.tokentool-rptools/ai/*.onnx`, supporting
//!    `u2netp.onnx`, `u2net.onnx`, `isnet-general-use.onnx`, `rmbg-1.4.onnx` via local `onnxruntime` / `rembg`
//!    without any fragile C ABI assumptions or C++ build dependencies).

use image::{imageops::FilterType, GrayImage, Luma, RgbaImage};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const DEFAULT_ONNX_MODEL_FILENAME: &str = "u2netp.onnx";
pub const DEFAULT_ONNX_MODEL_URL: &str =
    "https://github.com/danielgatis/rembg/releases/download/v0.0.0/u2netp.onnx";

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
                format!("Smart Cutout (ONNX model '{name}' found; install python onnxruntime for neural mode)")
            }
        } else {
            "Built-in Smart Cutout (Offline)".to_string()
        }
    }
}

/// Inspect `~/.tokentool-rptools/ai/` for installed ONNX segmentation models and runtime availability.
pub fn detect_ai_bg_status(ai_dir: &Path) -> AiBgBackendStatus {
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

fn probe_local_onnx_runner() -> bool {
    let mut cmd = Command::new("python");
    cmd.args(["-c", "import onnxruntime, numpy, PIL; print('ok')"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd.output()
        .map(|o| o.status.success())
        .unwrap_or(false)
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
    if let Some(dir) = ai_dir {
        let status = detect_ai_bg_status(dir);
        if status.onnx_runner_available {
            if let Some(ref model) = status.installed_model {
                if let Ok(mask) = run_local_onnx_segmentation(portrait, model) {
                    let name = model
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("model.onnx");
                    return (mask, format!("Local ONNX ({name})"));
                }
            }
        }
    }
    let mask = smart_foreground_cutout(portrait, sensitivity);
    (mask, "Built-in Smart Cutout".to_string())
}

/// Execute a local `.onnx` saliency model (`u2netp`, `u2net`, `isnet`, `rmbg-1.4`) out-of-process
/// via installed Python `onnxruntime` + `PIL` + `numpy` (zero fragile C ABI / DLL crashes).
fn run_local_onnx_segmentation(
    portrait: &RgbaImage,
    model_path: &Path,
) -> Result<GrayImage, String> {
    let tmp_dir = std::env::temp_dir().join("tokentool_ai_bg");
    let _ = std::fs::create_dir_all(&tmp_dir);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let in_png = tmp_dir.join(format!("in_{stamp}.png"));
    let out_png = tmp_dir.join(format!("out_{stamp}.png"));

    portrait
        .save(&in_png)
        .map_err(|e| format!("Failed writing temp input: {e}"))?;

    let py_script = r#"
import sys, numpy as np, onnxruntime as ort
from PIL import Image

model_path, in_path, out_path = sys.argv[1], sys.argv[2], sys.argv[3]
sess = ort.InferenceSession(model_path, providers=["DmlExecutionProvider", "CPUExecutionProvider"])
inp = sess.get_inputs()[0]
shape = inp.shape
th = shape[2] if isinstance(shape[2], int) and shape[2] > 0 else 320
tw = shape[3] if isinstance(shape[3], int) and shape[3] > 0 else 320

img = Image.open(in_path).convert("RGB")
ow, oh = img.size
resized = img.resize((tw, th), Image.Resampling.BILINEAR)
arr = np.asarray(resized, dtype=np.float32) / 255.0
if "rmbg" in model_path.lower():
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
# TokenTool erase_mask convention: 255 = erase background, 0 = keep foreground
erase = np.clip((1.0 - pred) * 255.0, 0, 255).astype(np.uint8)
Image.fromarray(erase, mode="L").resize((ow, oh), Image.Resampling.BILINEAR).save(out_path)
"#;

    let mut cmd = Command::new("python");
    cmd.arg("-c")
        .arg(py_script)
        .arg(model_path)
        .arg(&in_png)
        .arg(&out_png);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let output = cmd.output().map_err(|e| format!("ONNX runner spawn failed: {e}"))?;
    let _ = std::fs::remove_file(&in_png);
    if !output.status.success() {
        let _ = std::fs::remove_file(&out_png);
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("ONNX runner failed: {stderr}"));
    }

    let mask_res = image::open(&out_png)
        .map(|img| img.to_luma8())
        .map_err(|e| format!("Failed reading ONNX output mask: {e}"));
    let _ = std::fs::remove_file(&out_png);
    mask_res
}

/// Pure-Rust zero-download **Smart Foreground Cutout** designed for RPG portraits & illustrations
/// (solid, gradient, vignette, or lightly textured studio/book backgrounds).
///
/// Returns an **erase mask** (`255` = erase background, `0` = keep foreground subject).
pub fn smart_foreground_cutout(portrait: &RgbaImage, sensitivity: f32) -> GrayImage {
    let (ow, oh) = portrait.dimensions();
    if ow == 0 || oh == 0 {
        return GrayImage::new(ow, oh);
    }

    // If image already has a transparent outer border (>40% transparent perimeter),
    // preserve existing transparency rather than over-erasing an already-cutout asset.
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
    if border_total > 0 && (border_trans as f32 / border_total as f32) > 0.45 {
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
    //    (skipping bottom-center where character torsos/cloaks typically touch the lower edge).
    let border_w = ((w.min(h) as f32) * 0.06).round().max(2.0) as u32;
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

    // 2. Collect interior foreground samples from center-upper portrait core, filtering out
    //    pixels that closely match the border background clusters.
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
        // Fallback: take all center pixels
        for y in (h / 4)..((h * 3) / 4) {
            for x in (w / 4)..((w * 3) / 4) {
                fg_samples.push(lab[(y * w + x) as usize]);
            }
        }
    }
    let fg_clusters = kmeans_lab(&fg_samples, 6, 8);

    // 3. Compute Sobel edge energy to preserve crisp subject boundaries during relaxation.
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
    // Higher sensitivity lowers the distance needed to classify a pixel as background.
    let bg_scale = 18.0 + (1.0 - sens) * 20.0; // ~18..38 Lab units
    let mut prob_fg = vec![0.5f32; n];
    for y in 0..h {
        let ny = (y as f32 / (h - 1).max(1) as f32) * 2.0 - 1.0;
        for x in 0..w {
            let nx = (x as f32 / (w - 1).max(1) as f32) * 2.0 - 1.0;
            let idx = (y * w + x) as usize;
            let c = lab[idx];
            let d_bg = min_cluster_dist(&c, &bg_clusters);
            let d_fg = min_cluster_dist(&c, &fg_clusters);

            // Color likelihood ratio
            let color_score = (d_bg / bg_scale) - 0.55 * (d_fg / (bg_scale * 1.15));

            // Gentle spatial portrait prior (strong BG preference at top/side corners, gentle FG at center)
            let radial = (nx * nx * 0.9 + (ny - 0.08).powi(2) * 0.75).sqrt();
            let spatial = (0.85 - radial) * 0.35;

            // Strong edges resist being collapsed into BG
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
                for (dx, dy) in [(-1i32, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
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

    // 6. Connected-component exterior BFS: only regions connected to top/left/right borders
    //    (or outer bottom corners) with low P_fg are marked as background -> protects interior
    //    white eyes, metallic highlights, and clothing!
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

    // 7. Build soft feathered erase mask at working resolution:
    //    exterior_bg pixels -> high erase alpha; transition band smoothly ramps via prob_fg.
    let mut small_erase = GrayImage::from_pixel(w, h, Luma([0u8]));
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) as usize;
            if exterior_bg[idx] {
                let soft = ((bg_thresh + 0.14 - prob_fg[idx]) / 0.24).clamp(0.0, 1.0);
                // Check if adjacent to foreground -> feather boundary gently
                let mut touches_fg = false;
                for (dx, dy) in [(-1i32, 0), (1, 0), (0, -1), (0, 1)] {
                    let nx = x as i32 + dx;
                    let ny = y as i32 + dy;
                    if nx >= 0 && ny >= 0 && nx < w as i32 && ny < h as i32 {
                        if !exterior_bg[(ny as u32 * w + nx as u32) as usize] {
                            touches_fg = true;
                            break;
                        }
                    }
                }
                let val = if touches_fg {
                    (soft * 225.0).round() as u8
                } else {
                    255u8
                };
                small_erase.put_pixel(x, y, Luma([val]));
            }
        }
    }

    // Smooth upsample back to original portrait dimensions
    if w == ow && h == oh {
        small_erase
    } else {
        image::imageops::resize(&small_erase, ow, oh, FilterType::Triangle)
    }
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
    // Deterministic farthest-point seeding (fast k-means++ without RNG dependency)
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
