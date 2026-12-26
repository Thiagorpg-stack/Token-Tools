use std::path::{Path, PathBuf};
use tokentool_core::{AnimatedOutputFormat, OutputImageFormat};

pub fn pick_open_image(title: &str, initial_dir: Option<&Path>) -> Option<PathBuf> {
    let mut dlg = rfd::FileDialog::new()
        .set_title(title)
        .add_filter(
            "All Images",
            &["png", "webp", "jpg", "jpeg", "jfif", "gif", "bmp", "tif", "tiff", "psd"],
        )
        .add_filter("WebP Image", &["webp"])
        .add_filter("PNG Image", &["png"])
        .add_filter("JPEG Image", &["jpg", "jpeg", "jfif"])
        .add_filter("GIF Image", &["gif"])
        .add_filter("TIFF Image", &["tif", "tiff"]);
    if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
        dlg = dlg.set_directory(dir);
    }
    dlg.pick_file()
}

pub fn pick_open_images_multi(title: &str, initial_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut dlg = rfd::FileDialog::new().set_title(title).add_filter(
        "All Images",
        &["png", "webp", "jpg", "jpeg", "jfif", "gif", "bmp", "tif", "tiff", "psd"],
    );
    if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
        dlg = dlg.set_directory(dir);
    }
    dlg.pick_files().unwrap_or_default()
}

pub fn pick_open_pdf(initial_dir: Option<&Path>) -> Option<PathBuf> {
    let mut dlg = rfd::FileDialog::new()
        .set_title("Select PDF")
        .add_filter("PDF Files", &["pdf"]);
    if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
        dlg = dlg.set_directory(dir);
    }
    dlg.pick_file()
}

pub fn pick_open_overlays_multi(initial_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut dlg = rfd::FileDialog::new()
        .set_title("Select Overlay Image Files")
        .add_filter(
            "All Overlay Images",
            &["psd", "png", "webp", "gif", "jpg", "jpeg", "jfif", "bmp"],
        )
        .add_filter("PSD Files", &["psd"])
        .add_filter("PNG Files", &["png"])
        .add_filter("WebP Files", &["webp"])
        .add_filter("JPEG Files", &["jpg", "jpeg", "jfif"])
        .add_filter("BMP Files", &["bmp"]);
    if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
        dlg = dlg.set_directory(dir);
    }
    dlg.pick_files().unwrap_or_default()
}

pub fn pick_save_token(
    initial_dir: Option<&Path>,
    initial_file_name: &str,
    preferred_format: OutputImageFormat,
    include_rptok: bool,
) -> Option<PathBuf> {
    let mut dlg = rfd::FileDialog::new()
        .set_title("Save as Image")
        .set_file_name(initial_file_name);

    // Put `.rptok` FIRST when exporting MapTool tokens so Windows Save dialog doesn't append `.webp`.
    if include_rptok {
        dlg = dlg.add_filter("MapTool Token (.rptok)", &["rptok"]);
    }
    dlg = dlg.add_filter(preferred_format.description(), &[preferred_format.extension()]);
    for &fmt in OutputImageFormat::ALL {
        if fmt != preferred_format {
            dlg = dlg.add_filter(fmt.description(), &[fmt.extension()]);
        }
    }
    if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
        dlg = dlg.set_directory(dir);
    }
    dlg.save_file()
}

pub fn pick_save_zip(initial_dir: Option<&Path>, default_name: &str) -> Option<PathBuf> {
    let mut dlg = rfd::FileDialog::new()
        .set_title("Export Batch ZIP Archive")
        .set_file_name(default_name)
        .add_filter("ZIP Archive", &["zip"]);
    if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
        dlg = dlg.set_directory(dir);
    }
    dlg.save_file()
}

pub fn pick_save_style_preset(initial_dir: Option<&Path>, default_name: &str) -> Option<PathBuf> {
    let mut dlg = rfd::FileDialog::new()
        .set_title("Save Style Preset")
        .set_file_name(default_name)
        .add_filter("TokenTool Style Preset", &["ttstyle"]);
    if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
        dlg = dlg.set_directory(dir);
    }
    dlg.save_file()
}

pub fn pick_open_style_preset(initial_dir: Option<&Path>) -> Option<PathBuf> {
    let mut dlg = rfd::FileDialog::new()
        .set_title("Load Style Preset")
        .add_filter("TokenTool Style Preset", &["ttstyle"]);
    if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
        dlg = dlg.set_directory(dir);
    }
    dlg.pick_file()
}

pub fn pick_export_folder(initial_dir: Option<&Path>) -> Option<PathBuf> {
    let mut dlg = rfd::FileDialog::new().set_title("Select Export Directory");
    if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
        dlg = dlg.set_directory(dir);
    }
    dlg.pick_folder()
}

pub fn pick_save_pdf(initial_dir: Option<&Path>, default_name: &str) -> Option<PathBuf> {
    let mut dlg = rfd::FileDialog::new()
        .set_title("Export Printable Token Sheet PDF")
        .set_file_name(default_name)
        .add_filter("PDF Document", &["pdf"]);
    if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
        dlg = dlg.set_directory(dir);
    }
    dlg.save_file()
}

pub fn pick_save_animated(
    initial_dir: Option<&Path>,
    default_name: &str,
    preferred: AnimatedOutputFormat,
) -> Option<PathBuf> {
    let mut dlg = rfd::FileDialog::new()
        .set_title("Export Animated Token")
        .set_file_name(default_name)
        .add_filter(preferred.description(), &[preferred.extension()]);
    for &fmt in AnimatedOutputFormat::ALL {
        if fmt != preferred {
            dlg = dlg.add_filter(fmt.description(), &[fmt.extension()]);
        }
    }
    if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
        dlg = dlg.set_directory(dir);
    }
    dlg.save_file()
}

pub fn pick_open_animated_media(title: &str, initial_dir: Option<&Path>) -> Option<PathBuf> {
    let mut dlg = rfd::FileDialog::new()
        .set_title(title)
        .add_filter("Animated Images (WebP, APNG, GIF)", &["webp", "png", "apng", "gif"])
        .add_filter("Animated WebP", &["webp"])
        .add_filter("Animated PNG (APNG)", &["png", "apng"])
        .add_filter("Animated GIF", &["gif"]);
    if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
        dlg = dlg.set_directory(dir);
    }
    dlg.pick_file()
}

pub fn pick_open_gif(initial_dir: Option<&Path>) -> Option<PathBuf> {
    pick_open_animated_media("Open Animated Portrait (GIF / WebP / APNG)", initial_dir)
}

pub fn pick_save_project(initial_dir: Option<&Path>, default_name: &str) -> Option<PathBuf> {
    let mut dlg = rfd::FileDialog::new()
        .set_title("Save TokenTool Project")
        .set_file_name(default_name)
        .add_filter("TokenTool Project", &["ttproj"]);
    if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
        dlg = dlg.set_directory(dir);
    }
    dlg.save_file()
}

pub fn pick_open_project(initial_dir: Option<&Path>) -> Option<PathBuf> {
    let mut dlg = rfd::FileDialog::new()
        .set_title("Open TokenTool Project")
        .add_filter("TokenTool Project", &["ttproj"]);
    if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
        dlg = dlg.set_directory(dir);
    }
    dlg.pick_file()
}

pub fn pick_open_onnx(initial_dir: Option<&Path>) -> Option<PathBuf> {
    let mut dlg = rfd::FileDialog::new()
        .set_title("Load Local ONNX AI Model")
        .add_filter("ONNX Model", &["onnx"]);
    if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
        dlg = dlg.set_directory(dir);
    }
    dlg.pick_file()
}

/// Download a remote HTTPS asset (e.g., optional open-weight ONNX segmentation model) with strict
/// HTTPS-only redirect validation, SSRF IP blocking (`SafePublicResolver`), relative redirect
/// handling, hard byte cap, idle read timeout, atomic replacement, and SHA-256 verification.
pub fn download_file_to(
    url: &str,
    dest_path: &Path,
    max_bytes: u64,
    expected_sha256: Option<&str>,
) -> Result<u64, String> {
    use std::io::{Read, Write};

    if !url.starts_with("https://") {
        return Err("Refused non-HTTPS download URL".to_string());
    }
    if let Some(parent) = dest_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }

    let agent = ureq::AgentBuilder::new()
        .resolver(crate::clipboard::SafePublicResolver)
        .timeout_connect(std::time::Duration::from_secs(10))
        .timeout_read(std::time::Duration::from_secs(30))
        .redirects(0)
        .build();

    let mut cur_url = url.to_string();
    let mut final_resp = None;
    for _ in 0..=5 {
        if !cur_url.starts_with("https://") {
            return Err("Blocked redirect to non-HTTPS URL".to_string());
        }
        let resp = agent
            .get(&cur_url)
            .call()
            .map_err(|e| format!("Download failed: {e}"))?;
        if matches!(resp.status(), 301 | 302 | 303 | 307 | 308) {
            let loc = resp
                .header("location")
                .ok_or_else(|| "Redirect missing Location header".to_string())?;
            cur_url = crate::clipboard::resolve_redirect_url(&cur_url, loc)?;
            continue;
        }
        final_resp = Some(resp);
        break;
    }

    let resp = final_resp.ok_or_else(|| "Too many HTTPS redirects".to_string())?;
    let mut reader = resp.into_reader();

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_name = format!(
        "{}.{}.{}.download.tmp",
        dest_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("asset"),
        std::process::id(),
        stamp
    );
    let tmp = dest_path.with_file_name(tmp_name);

    let result: Result<u64, String> = (|| {
        let mut out_file =
            std::fs::File::create(&tmp).map_err(|e| format!("Create temp file failed: {e}"))?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 32 * 1024];
        let mut total = 0u64;
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|e| format!("Read stream failed: {e}"))?;
            if n == 0 {
                break;
            }
            total = total.saturating_add(n as u64);
            if total > max_bytes {
                return Err(format!(
                    "Download exceeded maximum allowed size ({} MB)",
                    max_bytes / (1024 * 1024)
                ));
            }
            hasher.update(&buf[..n]);
            out_file
                .write_all(&buf[..n])
                .map_err(|e| format!("Write temp file failed: {e}"))?;
        }
        out_file
            .flush()
            .map_err(|e| format!("Flush temp file failed: {e}"))?;
        let _ = out_file.sync_all();
        drop(out_file);

        if let Some(expected) = expected_sha256 {
            let actual = hasher.finalize_hex();
            if !actual.eq_ignore_ascii_case(expected.trim()) {
                return Err(format!(
                    "SHA-256 verification failed (expected {}, got {actual})",
                    expected.trim()
                ));
            }
        }
        replace_file_atomic(&tmp, dest_path)?;
        Ok(total)
    })();

    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

fn replace_file_atomic(tmp: &Path, dest: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::{
            MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        };
        let src_w: Vec<u16> = tmp.as_os_str().encode_wide().chain(Some(0)).collect();
        let dst_w: Vec<u16> = dest.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe {
            MoveFileExW(
                PCWSTR(src_w.as_ptr()),
                PCWSTR(dst_w.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
            .map_err(|e| format!("Atomic replace failed: {e}"))?;
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        std::fs::rename(tmp, dest).map_err(|e| format!("Move into place failed: {e}"))
    }
}

/// Harden Windows DLL search order so runtime libraries (e.g. `pdfium.dll`) cannot be hijacked
/// from CWD or untrusted directories.
pub fn harden_windows_dll_search() {
    #[cfg(windows)]
    {
        use windows::Win32::System::LibraryLoader::{
            SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
        };
        unsafe {
            let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
        }
    }
}

/// Open a local PDF file in the OS default viewer after strict safety validation
/// (blocks UNC/SMB paths, non-files, and non-`.pdf` extensions).
pub fn open_local_pdf(path: &Path) -> Result<(), String> {
    if tokentool_core::is_unsafe_unc_path(path) {
        return Err("Refused to open UNC/network PDF path".to_string());
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if ext != "pdf" {
        return Err("Refused to open non-PDF file".to_string());
    }
    if !path.is_file() {
        return Err(format!("PDF file not found: {}", path.display()));
    }
    let canon = std::fs::canonicalize(path)
        .map_err(|e| format!("Failed resolving PDF path: {e}"))?;
    if tokentool_core::is_unsafe_unc_path(&canon) {
        // On Windows, `canonicalize` prefixes local paths with `\\?\C:\...`; only block `\\?\UNC\`.
        let s = canon.to_string_lossy();
        if s.starts_with(r"\\?\UNC\") || s.starts_with(r"\\?\unc\") {
            return Err("Refused to open UNC PDF path".to_string());
        }
    }
    open::that(&canon).map_err(|e| format!("Failed opening PDF viewer: {e}"))
}

pub fn open_url(url: &str) {
    let trimmed = url.trim();
    if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        let _ = open::that(trimmed);
    }
}

/// Minimal pure-Rust FIPS 180-4 SHA-256 implementation for verified asset downloads (zero extra deps).
pub struct Sha256 {
    h: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_bytes: u64,
}

impl Sha256 {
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

    pub fn new() -> Self {
        Self {
            h: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
                0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total_bytes: 0,
        }
    }
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.h;
        for (&k, &wi) in Self::K.iter().zip(w.iter()) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(k)
                .wrapping_add(wi);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        self.h[0] = self.h[0].wrapping_add(a);
        self.h[1] = self.h[1].wrapping_add(b);
        self.h[2] = self.h[2].wrapping_add(c);
        self.h[3] = self.h[3].wrapping_add(d);
        self.h[4] = self.h[4].wrapping_add(e);
        self.h[5] = self.h[5].wrapping_add(f);
        self.h[6] = self.h[6].wrapping_add(g);
        self.h[7] = self.h[7].wrapping_add(h);
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total_bytes = self.total_bytes.saturating_add(data.len() as u64);
        if self.buf_len > 0 {
            let need = 64 - self.buf_len;
            let take = need.min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let block: [u8; 64] = data[..64].try_into().unwrap();
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    pub fn finalize_hex(mut self) -> String {
        let bit_len = self.total_bytes.wrapping_mul(8);
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            for b in &mut self.buf[self.buf_len..64] {
                *b = 0;
            }
            let block = self.buf;
            self.compress(&block);
            self.buf_len = 0;
        }
        for b in &mut self.buf[self.buf_len..56] {
            *b = 0;
        }
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buf;
        self.compress(&block);

        let mut out = String::with_capacity(64);
        for word in self.h {
            out.push_str(&format!("{word:08x}"));
        }
        out
    }
}

#[cfg(test)]
mod sha256_tests {
    use super::Sha256;

    #[test]
    fn nist_sha256_vectors() {
        let h0 = Sha256::new().finalize_hex();
        assert_eq!(
            h0,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let mut h1 = Sha256::new();
        h1.update(b"abc");
        assert_eq!(
            h1.finalize_hex(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
