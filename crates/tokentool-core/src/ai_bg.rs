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
use std::io::{BufRead, BufReader, Read, Write};
#[cfg(not(target_arch = "wasm32"))]
use std::process::{Child, ChildStdin, Command, Stdio};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Arc, Mutex};

pub const DEFAULT_ONNX_MODEL_FILENAME: &str = "u2netp.onnx";
pub const DEFAULT_ONNX_MODEL_URL: &str =
    "https://github.com/danielgatis/rembg/releases/download/v0.0.0/u2netp.onnx";
pub const DEFAULT_ONNX_MODEL_SHA256: &str =
    "309c8469258dda742793dce0ebea8e6dd393174f89934733ecc8b14c76f4ddd8";
pub const MAX_ONNX_MODEL_BYTES: u64 = 16 * 1024 * 1024;

pub const RMBG14_ONNX_MODEL_FILENAME: &str = "rmbg-1.4.onnx";
pub const RMBG14_ONNX_MODEL_URL: &str =
    "https://huggingface.co/briaai/RMBG-1.4/resolve/da1d078376e6691105a5530a374a010627fc60b5/onnx/model_quantized.onnx";
pub const RMBG14_ONNX_MODEL_SHA256: &str =
    "a6648479275dfd0ede0f3a8abc20aa5c437b394681b05e5af6d268250aaf40f3";
pub const MAX_RMBG14_MODEL_BYTES: u64 = 64 * 1024 * 1024;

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
        AiBgBackendStatus {
            ai_dir: ai_dir.to_path_buf(),
            installed_model: None,
            onnx_runner_available: false,
        }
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
fn resolve_trusted_python_candidates() -> Vec<PathBuf> {
    let cwd_canon = std::env::current_dir()
        .ok()
        .and_then(|d| std::fs::canonicalize(d).ok());

    let is_safe_dir = |dir: &Path| -> bool {
        if dir.as_os_str().is_empty() || dir == Path::new(".") || !dir.is_absolute() {
            return false;
        }
        if crate::model::is_unsafe_unc_path(dir) {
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

    let mut out = Vec::new();
    let mut push_unique = |cand: PathBuf| {
        if !cand.is_file() {
            return;
        }
        if crate::model::is_unsafe_unc_path(&cand) {
            return;
        }
        #[cfg(windows)]
        if cand
            .to_string_lossy()
            .to_ascii_lowercase()
            .contains(r"\windowsapps\")
        {
            return;
        }
        if !out.contains(&cand) {
            out.push(cand);
        }
    };

    if let Some(path_os) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_os) {
            if !is_safe_dir(&dir) {
                continue;
            }
            for name in exe_names {
                push_unique(dir.join(name));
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
                    push_unique(d.join("python.exe"));
                }
            }
        }
    }
    out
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
    mut child: Child,
    timeout: std::time::Duration,
) -> Result<std::process::Output, String> {
    // Drain stdout and stderr concurrently on helper threads so large output can never deadlock pipes.
    let stdout_handle = child.stdout.take().map(|mut s| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = s.by_ref().take(256 * 1024).read_to_end(&mut buf);
            buf
        })
    });
    let stderr_handle = child.stderr.take().map(|mut s| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = s.by_ref().take(256 * 1024).read_to_end(&mut buf);
            buf
        })
    });

    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_handle.map(|h| h.join());
                    let _ = stderr_handle.map(|h| h.join());
                    return Err("ONNX runner timed out".to_string());
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_handle.map(|h| h.join());
                let _ = stderr_handle.map(|h| h.join());
                return Err(format!("ONNX runner wait error: {e}"));
            }
        }
    };
    let stdout = stdout_handle.and_then(|h| h.join().ok()).unwrap_or_default();
    let stderr = stderr_handle.and_then(|h| h.join().ok()).unwrap_or_default();
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn cached_python_onnx_exe() -> Option<PathBuf> {
    static CACHED: Mutex<Option<PathBuf>> = Mutex::new(None);
    if let Ok(guard) = CACHED.lock() {
        if let Some(ref p) = *guard {
            if p.is_file() {
                return Some(p.clone());
            }
        }
    }
    let tmp = tempfile::tempdir().ok()?;
    for py_exe in resolve_trusted_python_candidates() {
        let mut cmd = configure_safe_python_cmd(&py_exe, tmp.path());
        cmd.args([
            "-I",
            "-E",
            "-c",
            "import onnxruntime, numpy, PIL; print('ok')",
        ]);
        let Ok(child) = cmd.spawn() else {
            continue;
        };
        if let Ok(out) = wait_with_timeout(child, std::time::Duration::from_secs(12)) {
            if out.status.success() {
                if let Ok(mut guard) = CACHED.lock() {
                    *guard = Some(py_exe.clone());
                }
                return Some(py_exe);
            }
        }
    }
    None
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
    smart_ai_remove_bg_with_options(portrait, ai_dir, sensitivity, false)
}

/// Extended Smart / AI background remover allowing opt-in `clean_white_pockets` for neural masks.
pub fn smart_ai_remove_bg_with_options(
    portrait: &RgbaImage,
    ai_dir: Option<&Path>,
    sensitivity: f32,
    clean_white_pockets: bool,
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
    let mut onnx_fallback_err: Option<String> = None;
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(dir) = ai_dir {
        let status = detect_ai_bg_status(dir);
        if status.onnx_runner_available {
            if let Some(ref model) = status.installed_model {
                match run_local_onnx_segmentation(portrait, model) {
                    Ok(fg_prob) => {
                        let name = model
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("model.onnx");
                        let mask = postprocess_neural_mask_with_options(
                            portrait,
                            &fg_prob,
                            sensitivity,
                            clean_white_pockets,
                        );
                        let kept = mask.as_raw().iter().filter(|&&v| v < 128).count() as u64;
                        let total = (mask.as_raw().len() as u64).max(1);
                        if kept == total {
                            return (
                                mask,
                                format!("Local ONNX ({name}, full scene preserved)"),
                            );
                        }
                        return (mask, format!("Local ONNX ({name})"));
                    }
                    Err(e) => {
                        onnx_fallback_err = Some(e);
                    }
                }
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (ai_dir, clean_white_pockets);
    let mask = smart_foreground_cutout(portrait, sensitivity);
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(err) = onnx_fallback_err {
        return (mask, format!("Built-in Smart Cutout (ONNX fallback: {err})"));
    }
    (mask, "Built-in Smart Cutout".to_string())
}

/// Post-process a neural foreground saliency mask (`255 = subject`, `0 = background`) produced
/// by either Browser ONNX Runtime Web or Desktop ONNX into a clean full-resolution erase mask
/// (`255 = erase background`, `0 = keep subject`) with boundary snapping and speck cleanup.
pub fn postprocess_neural_mask(
    portrait: &RgbaImage,
    fg_prob_mask: &GrayImage,
    sensitivity: f32,
) -> GrayImage {
    postprocess_neural_mask_with_options(portrait, fg_prob_mask, sensitivity, false)
}

/// Post-process a neural foreground saliency mask with optional pure-white pocket cleanup.
pub fn postprocess_neural_mask_with_options(
    portrait: &RgbaImage,
    fg_prob_mask: &GrayImage,
    sensitivity: f32,
    clean_white_pockets: bool,
) -> GrayImage {
    let (ow, oh) = portrait.dimensions();
    if ow == 0 || oh == 0 {
        return GrayImage::new(ow, oh);
    }
    let resized_fg = if fg_prob_mask.dimensions() == (ow, oh) {
        fg_prob_mask.clone()
    } else {
        image::imageops::resize(fg_prob_mask, ow, oh, FilterType::Triangle)
    };

    let sens = if sensitivity.is_finite() {
        sensitivity.clamp(0.0, 1.0)
    } else {
        0.5
    };
    // Higher sensitivity raises foreground threshold slightly (erasing more fringe/background)
    let center = (0.50 + (sens - 0.5) * 0.36).clamp(0.18, 0.82);
    let band = 0.12f32;

    let mut erase_mask = GrayImage::new(ow, oh);
    for (dst, &fg_u8) in erase_mask.as_mut().iter_mut().zip(resized_fg.as_raw().iter()) {
        let fg = fg_u8 as f32 / 255.0;
        let t = ((fg - (center - band)) / (2.0 * band)).clamp(0.0, 1.0);
        let keep = t * t * (3.0 - 2.0 * t);
        *dst = ((1.0 - keep) * 255.0).round().clamp(0.0, 255.0) as u8;
    }

    // Sanity guard: if neural model erased >95% of the image, keep full scene intact
    let kept = erase_mask.as_raw().iter().filter(|&&v| v < 128).count() as u64;
    let total = (erase_mask.as_raw().len() as u64).max(1);
    if kept.saturating_mul(100) < total.saturating_mul(5) {
        return GrayImage::from_pixel(ow, oh, Luma([0u8]));
    }

    let bg_clusters = sample_fullres_border_clusters(portrait);
    refine_mask_fullres_and_clean_specks(
        portrait,
        &mut erase_mask,
        &bg_clusters,
        sens,
        true,
        clean_white_pockets,
    );
    erase_mask
}

/// Guided GrabCut-style cutout refinement using the current `erase_mask` (e.g. user Eraser/Restore
/// strokes + previous cutout) as Foreground/Background color seeds and spatial anchors.
pub fn refine_cutout_with_hints(
    portrait: &RgbaImage,
    current_erase: &GrayImage,
    sensitivity: f32,
) -> GrayImage {
    let (ow, oh) = portrait.dimensions();
    if ow == 0 || oh == 0 || current_erase.dimensions() != (ow, oh) {
        return smart_foreground_cutout(portrait, sensitivity);
    }

    let max_dim = 256u32;
    let scale = (max_dim as f32 / ow.max(oh) as f32).min(1.0);
    let w = ((ow as f32 * scale).round() as u32).max(16);
    let h = ((oh as f32 * scale).round() as u32).max(16);
    let small = if w == ow && h == oh {
        portrait.clone()
    } else {
        image::imageops::resize(portrait, w, h, FilterType::Triangle)
    };
    let small_mask = if w == ow && h == oh {
        current_erase.clone()
    } else {
        image::imageops::resize(current_erase, w, h, FilterType::Triangle)
    };

    let n = (w * h) as usize;
    let mut lab = vec![[0.0f32; 3]; n];
    let mut bg_samples = Vec::new();
    let mut fg_samples = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) as usize;
            let px = small.get_pixel(x, y);
            let c = rgb_to_approx_lab(px[0], px[1], px[2]);
            lab[idx] = c;
            let m = small_mask.get_pixel(x, y)[0];
            if m >= 210 {
                bg_samples.push(c);
            } else if m <= 45 {
                fg_samples.push(c);
            }
        }
    }
    if bg_samples.len() < 16 || fg_samples.len() < 16 {
        return smart_foreground_cutout(portrait, sensitivity);
    }

    let bg_clusters = kmeans_lab(&bg_samples, 7, 8);
    let fg_clusters = kmeans_lab(&fg_samples, 7, 8);
    let sens = sensitivity.clamp(0.0, 1.0);
    let bg_scale = 17.0 + (1.0 - sens) * 18.0;

    let mut prob_fg = vec![0.5f32; n];
    for idx in 0..n {
        let c = lab[idx];
        let d_bg = min_cluster_dist(&c, &bg_clusters);
        let d_fg = min_cluster_dist(&c, &fg_clusters);
        let m = small_mask.as_raw()[idx];
        let prior = if m >= 240 {
            -1.45
        } else if m <= 15 {
            1.25
        } else {
            (0.5 - (m as f32 / 255.0)) * 1.4
        };
        let color_score = (d_bg / bg_scale) - 0.72 * (d_fg / (bg_scale * 1.1));
        let logit = (color_score + prior - (sens - 0.5) * 0.7) * 2.8;
        prob_fg[idx] = 1.0 / (1.0 + (-logit).exp());
    }

    // 6 passes of edge-preserving bilateral MRF relaxation snapping to artwork contours
    let mut next_prob = vec![0.0f32; n];
    let inv_two_sigma2 = 1.0 / (2.0 * 16.0 * 16.0);
    for _ in 0..6 {
        for y in 0..h {
            for x in 0..w {
                let idx = (y * w + x) as usize;
                let c0 = lab[idx];
                let mut wsum = 1.5f32;
                let mut vsum = prob_fg[idx] * 1.5;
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

    let mut small_erase = GrayImage::new(w, h);
    for (dst, &p) in small_erase.as_mut().iter_mut().zip(prob_fg.iter()) {
        let t = ((p - 0.36) / 0.28).clamp(0.0, 1.0);
        let keep = t * t * (3.0 - 2.0 * t);
        *dst = ((1.0 - keep) * 255.0).round().clamp(0.0, 255.0) as u8;
    }

    let mut full_erase = if w == ow && h == oh {
        small_erase
    } else {
        image::imageops::resize(&small_erase, ow, oh, FilterType::Triangle)
    };
    let full_bg = sample_fullres_border_clusters(portrait);
    refine_mask_fullres_and_clean_specks(portrait, &mut full_erase, &full_bg, sens, true, false);
    full_erase
}

#[cfg(not(target_arch = "wasm32"))]
fn sha256_file_hex(path: &Path) -> Result<String, String> {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    fn compress(h: &mut [u32; 8], block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([block[i * 4], block[i * 4 + 1], block[i * 4 + 2], block[i * 4 + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = *h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g; g = f; f = e; e = d.wrapping_add(t1); d = c; c = b; b = a; a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a); h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c); h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e); h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g); h[7] = h[7].wrapping_add(hh);
    }

    let mut file = std::fs::File::open(path).map_err(|e| format!("Failed opening model: {e}"))?;
    let mut h = [
        0x6a09e667u32, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let mut buf = [0u8; 64];
    let mut buf_len = 0usize;
    let mut total = 0u64;
    let mut chunk = vec![0u8; 65536];
    loop {
        let n = file.read(&mut chunk).map_err(|e| format!("Failed reading model: {e}"))?;
        if n == 0 { break; }
        total = total.saturating_add(n as u64);
        let mut data = &chunk[..n];
        if buf_len > 0 {
            let take = (64 - buf_len).min(data.len());
            buf[buf_len..buf_len + take].copy_from_slice(&data[..take]);
            buf_len += take;
            data = &data[take..];
            if buf_len == 64 {
                compress(&mut h, &buf);
                buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let block: [u8; 64] = data[..64].try_into().unwrap();
            compress(&mut h, &block);
            data = &data[64..];
        }
        if !data.is_empty() {
            buf[..data.len()].copy_from_slice(data);
            buf_len = data.len();
        }
    }
    let bit_len = total.wrapping_mul(8);
    buf[buf_len] = 0x80;
    buf_len += 1;
    if buf_len > 56 {
        buf[buf_len..64].fill(0);
        compress(&mut h, &buf);
        buf_len = 0;
    }
    buf[buf_len..56].fill(0);
    buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
    compress(&mut h, &buf);
    let mut out = String::with_capacity(64);
    for w in h {
        out.push_str(&format!("{w:08x}"));
    }
    Ok(out)
}

#[cfg(not(target_arch = "wasm32"))]
fn validate_onnx_model_file(model_path: &Path) -> Result<(u64, u128), String> {
    if crate::model::is_unsafe_unc_path(model_path) {
        return Err("Refused UNC ONNX model path".to_string());
    }
    let meta = std::fs::symlink_metadata(model_path)
        .map_err(|e| format!("Cannot inspect ONNX model: {e}"))?;
    if meta.file_type().is_symlink() {
        return Err("Refused symlinked ONNX model".to_string());
    }
    if !meta.is_file() {
        return Err("ONNX model path is not a regular file".to_string());
    }
    let size = meta.len();
    if !(1024..=MAX_RMBG14_MODEL_BYTES).contains(&size) {
        return Err(format!("ONNX model size ({size} bytes) out of allowed bounds"));
    }
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);

    // Mandatory SHA-256 verification for known built-in model filenames (cached by path+size+mtime).
    let fname = model_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let expected_sha = if fname == DEFAULT_ONNX_MODEL_FILENAME {
        Some(DEFAULT_ONNX_MODEL_SHA256)
    } else if fname == RMBG14_ONNX_MODEL_FILENAME || fname == "rmbg-1.4-quant.onnx" {
        Some(RMBG14_ONNX_MODEL_SHA256)
    } else {
        None
    };

    if let Some(expected) = expected_sha {
        static VERIFIED: Mutex<Option<(PathBuf, u64, u128, String)>> = Mutex::new(None);
        let key = model_path.to_path_buf();
        let already_ok = VERIFIED
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .map(|(p, sz, mt, sha)| p == key && sz == size && mt == mtime_nanos && sha == expected)
            .unwrap_or(false);
        if !already_ok {
            let actual = sha256_file_hex(model_path)?;
            if actual != expected {
                return Err(format!(
                    "ONNX model SHA-256 mismatch for {fname} (expected {expected}, got {actual})"
                ));
            }
            if let Ok(mut g) = VERIFIED.lock() {
                *g = Some((key, size, mtime_nanos, actual));
            }
        }
    }
    Ok((size, mtime_nanos))
}

#[cfg(not(target_arch = "wasm32"))]
struct PersistentAiWorker {
    child: Child,
    stdin: ChildStdin,
    stdout_rx: std::sync::mpsc::Receiver<Result<String, String>>,
    last_stderr: Arc<Mutex<String>>,
    _work_dir: tempfile::TempDir,
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for PersistentAiWorker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl PersistentAiWorker {
    fn spawn(py_exe: &Path) -> Result<Self, String> {
        let work_dir = tempfile::Builder::new()
            .prefix("tokentool_ai_worker_")
            .tempdir()
            .map_err(|e| format!("Failed creating worker temp dir: {e}"))?;

        let worker_script = r#"
import json, os, sys
import numpy as np, onnxruntime as ort
from PIL import Image

cached_key = None
cached_sess = None

def get_session(model_path, mtime, size):
    global cached_key, cached_sess
    key = (model_path, str(mtime), int(size))
    if cached_sess is not None and cached_key == key:
        return cached_sess
    so = ort.SessionOptions()
    so.log_severity_level = 3
    avail = ort.get_available_providers()
    providers = [p for p in ("DmlExecutionProvider", "CPUExecutionProvider") if p in avail] or ["CPUExecutionProvider"]
    cached_sess = ort.InferenceSession(model_path, sess_options=so, providers=providers)
    cached_key = key
    return cached_sess

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    try:
        req = json.loads(line)
        model_path = req["model"]
        in_path = req["input"]
        out_path = req["output"]
        mtime = req.get("mtime", "0")
        size = req.get("size", 0)
        sess = get_session(model_path, mtime, size)
        inp = sess.get_inputs()[0]
        shape = inp.shape
        ml = os.path.basename(model_path).lower()
        is_rmbg = ("rmbg" in ml) or ("isnet" in ml)
        fallback_sz = 1024 if is_rmbg else 320
        th = shape[2] if len(shape) >= 3 and isinstance(shape[2], int) and shape[2] > 0 else fallback_sz
        tw = shape[3] if len(shape) >= 4 and isinstance(shape[3], int) and shape[3] > 0 else fallback_sz

        img = Image.open(in_path).convert("RGB")
        ow, oh = img.size
        resized = img.resize((tw, th), Image.Resampling.BILINEAR)
        arr = np.asarray(resized, dtype=np.float32) / 255.0
        if is_rmbg:
            arr = arr - 0.5
        else:
            mean = np.array([0.485, 0.456, 0.406], dtype=np.float32)
            std = np.array([0.229, 0.224, 0.225], dtype=np.float32)
            arr = (arr - mean) / std
        tensor = np.transpose(arr, (2, 0, 1))[None, :, :, :].astype(np.float32)

        out = sess.run(None, {inp.name: tensor})[0]
        pred = np.squeeze(out)
        if pred.ndim == 3:
            pred = pred[0]
        pred = np.nan_to_num(pred, nan=0.0, posinf=1.0, neginf=0.0)
        mn, mx = float(pred.min()), float(pred.max())
        if mx > mn:
            pred = (pred - mn) / (mx - mn)
        else:
            pred = np.zeros_like(pred, dtype=np.float32)
        fg_u8 = np.clip(pred * 255.0, 0, 255).astype(np.uint8)
        Image.fromarray(fg_u8, mode="L").resize((ow, oh), Image.Resampling.BILINEAR).save(out_path)
        sys.stdout.write(json.dumps({"ok": True}) + "\n")
        sys.stdout.flush()
    except Exception as exc:
        sys.stdout.write(json.dumps({"ok": False, "error": str(exc)}) + "\n")
        sys.stdout.flush()
"#;

        let mut cmd = configure_safe_python_cmd(py_exe, work_dir.path());
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .args(["-I", "-E", "-u", "-c", worker_script]);

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("ONNX worker spawn failed: {e}"))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "Missing worker stdin".to_string())?;
        let stdout_pipe = child
            .stdout
            .take()
            .ok_or_else(|| "Missing worker stdout".to_string())?;
        let (stdout_tx, stdout_rx) = std::sync::mpsc::channel::<Result<String, String>>();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout_pipe);
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(0) => {
                        let _ = stdout_tx.send(Ok(String::new()));
                        break;
                    }
                    Ok(_) => {
                        if stdout_tx.send(Ok(line)).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = stdout_tx.send(Err(e.to_string()));
                        break;
                    }
                }
            }
        });
        let stderr = child.stderr.take();
        let last_stderr = Arc::new(Mutex::new(String::new()));
        if let Some(se) = stderr {
            let err_dst = Arc::clone(&last_stderr);
            std::thread::spawn(move || {
                let reader = BufReader::new(se);
                for line in reader.lines().map_while(Result::ok) {
                    if let Ok(mut g) = err_dst.lock() {
                        if g.len() > 4096 {
                            g.clear();
                        }
                        g.push_str(&line);
                        g.push('\n');
                    }
                }
            });
        }
        Ok(Self {
            child,
            stdin,
            stdout_rx,
            last_stderr,
            _work_dir: work_dir,
        })
    }

    fn run_job(
        &mut self,
        model_path: &Path,
        in_png: &Path,
        out_png: &Path,
        size: u64,
        mtime_nanos: u128,
    ) -> Result<(), String> {
        let escape_json = |s: &str| -> String {
            let mut out = String::with_capacity(s.len() + 4);
            for ch in s.chars() {
                match ch {
                    '\\' => out.push_str("\\\\"),
                    '"' => out.push_str("\\\""),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
                    c => out.push(c),
                }
            }
            out
        };
        let req = format!(
            "{{\"model\":\"{}\",\"input\":\"{}\",\"output\":\"{}\",\"size\":{},\"mtime\":\"{}\"}}\n",
            escape_json(&model_path.to_string_lossy()),
            escape_json(&in_png.to_string_lossy()),
            escape_json(&out_png.to_string_lossy()),
            size,
            mtime_nanos
        );
        self.stdin
            .write_all(req.as_bytes())
            .and_then(|_| self.stdin.flush())
            .map_err(|e| format!("ONNX worker write failed: {e}"))?;

        let resp = match self
            .stdout_rx
            .recv_timeout(std::time::Duration::from_secs(60))
        {
            Ok(Ok(line)) => line,
            Ok(Err(e)) => return Err(format!("ONNX worker read failed: {e}")),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                return Err("ONNX worker timed out".to_string());
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => String::new(),
        };
        if resp.is_empty() {
            let stderr = self
                .last_stderr
                .lock()
                .map(|g| g.trim().to_string())
                .unwrap_or_default();
            return Err(if stderr.is_empty() {
                "ONNX worker exited unexpectedly".to_string()
            } else {
                format!("ONNX worker exited: {stderr}")
            });
        }
        if resp.contains("\"ok\": true") || resp.contains("\"ok\":true") {
            Ok(())
        } else {
            Err(format!("ONNX inference error: {}", resp.trim()))
        }
    }
}

/// Execute a local `.onnx` saliency model (`u2netp`, `u2net`, `isnet`, `rmbg-1.4`) using a
/// persistent isolated Python `onnxruntime` worker returning a raw grayscale foreground probability
/// mask (`255` = subject, `0` = background).
#[cfg(not(target_arch = "wasm32"))]
fn run_local_onnx_segmentation(
    portrait: &RgbaImage,
    model_path: &Path,
) -> Result<GrayImage, String> {
    let (size, mtime_nanos) = validate_onnx_model_file(model_path)?;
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

    static WORKER: Mutex<Option<PersistentAiWorker>> = Mutex::new(None);
    let mut last_err = String::new();
    for attempt in 0..2 {
        let mut guard = WORKER
            .lock()
            .map_err(|_| "ONNX worker mutex poisoned".to_string())?;
        if guard.is_none() || attempt > 0 {
            *guard = Some(PersistentAiWorker::spawn(&py_exe)?);
        }
        let res = guard
            .as_mut()
            .unwrap()
            .run_job(model_path, &in_png, &out_png, size, mtime_nanos);
        match res {
            Ok(()) => {
                drop(guard);
                let bytes = crate::overlay::read_file_bounded(&out_png, 64 * 1024 * 1024)
                    .map_err(|e| format!("Failed reading ONNX output mask: {e}"))?;
                let mut reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
                    .with_guessed_format()
                    .map_err(|e| format!("Invalid ONNX output format: {e}"))?;
                reader.limits(crate::overlay::safe_image_limits());
                let img = reader
                    .decode()
                    .map_err(|e| format!("Failed decoding ONNX output mask: {e}"))?;
                return Ok(img.to_luma8());
            }
            Err(e) => {
                last_err = e;
                *guard = None;
            }
        }
    }
    Err(last_err)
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
    refine_mask_fullres_and_clean_specks(portrait, &mut full_erase, &bg_clusters, sens, false, true);
    full_erase
}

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
    clean_white_pockets: bool,
) {
    let (w, h) = portrait.dimensions();
    if w < 16 || h < 16 || mask.dimensions() != (w, h) {
        return;
    }
    let wu = w as usize;
    let hu = h as usize;
    let n = wu * hu;
    let n_u64 = n as u64;
    let raw = portrait.as_raw();
    let mraw = mask.as_mut();

    // Measure border color uniformity: if >= 62% of outer perimeter pixels are within 16 Lab units
    // of a single dominant corner cluster, this portrait has a clean studio/solid background!
    let mut corner_samples = Vec::new();
    for (cx, cy) in [(1, 1), (w - 2, 1), (1, h / 3), (w - 2, h / 3)] {
        let p = portrait.get_pixel(cx, cy);
        corner_samples.push(rgb_to_approx_lab(p[0], p[1], p[2]));
    }
    let mut border_match = 0u64;
    let mut border_total = 0u64;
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
    let is_uniform_backdrop = border_total > 0 && (border_match.saturating_mul(100) / border_total) >= 62;

    // Step 1: Full-resolution inward boundary snapping (kills upsampled white halos!)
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

    // Step 2: Enclosed background-pocket clearing (heuristic Smart Cutout only)
    if !is_neural_mask && is_uniform_backdrop {
        let pocket_tol = 9.0 + sensitivity.clamp(0.0, 1.0) * 4.0;
        let min_pocket_area = (n / 420).max(48);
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

            if comp_buf.len() >= min_pocket_area
                && (comp_buf.len() as u64).saturating_mul(100) < n_u64.saturating_mul(35)
            {
                for &idx in &comp_buf {
                    mraw[idx] = 255;
                }
            }
        }
    }

    // Step 2b: Flat pure-white (#F6F6F6..#FFFFFF) sticker-backdrop pocket cleanup (disabled by
    // default for neural masks so light armor/robes/white hair are preserved!).
    if clean_white_pockets {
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
                    if !ok || mraw[ni] >= 180 {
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
                && (wcomp.len() as u64).saturating_mul(100) < n_u64.saturating_mul(35)
            {
                for &idx in &wcomp {
                    mraw[idx] = 255;
                }
            }
        }
    }

    // Step 3: Detached tiny speck / corner watermark removal using flat label buffer (low memory).
    let mut labels = vec![0u32; n];
    let mut counts: Vec<u32> = vec![0]; // index 0 unused
    let mut fq = VecDeque::new();
    let mut next_label = 1u32;
    let mut largest = 0u32;

    for start in 0..n {
        if labels[start] != 0 || mraw[start] >= 160 {
            continue;
        }
        let lbl = next_label;
        next_label = next_label.saturating_add(1);
        let mut count = 0u32;
        labels[start] = lbl;
        fq.push_back(start);
        while let Some(idx) = fq.pop_front() {
            count = count.saturating_add(1);
            let px = idx % wu;
            let py = idx / wu;
            let neigh = [
                (px > 0, idx.wrapping_sub(1)),
                (px + 1 < wu, idx + 1),
                (py > 0, idx.wrapping_sub(wu)),
                (py + 1 < hu, idx + wu),
            ];
            for (ok, ni) in neigh {
                if !ok || labels[ni] != 0 || mraw[ni] >= 160 {
                    continue;
                }
                labels[ni] = lbl;
                fq.push_back(ni);
            }
        }
        if count > largest {
            largest = count;
        }
        counts.push(count);
    }

    if counts.len() > 2 && largest > 0 {
        let divisor = if is_neural_mask { 180 } else { 60 };
        let speck_limit = (largest / divisor).max(24);
        for i in 0..n {
            let lbl = labels[i];
            if lbl != 0 && counts[lbl as usize] < speck_limit {
                mraw[i] = 255;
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
        sums.fill([0.0; 3]);
        counts.fill(0);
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
