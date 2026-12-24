use std::path::{Path, PathBuf};
use tokentool_core::OutputImageFormat;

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

    dlg = dlg.add_filter(preferred_format.description(), &[preferred_format.extension()]);
    for &fmt in OutputImageFormat::ALL {
        if fmt != preferred_format {
            dlg = dlg.add_filter(fmt.description(), &[fmt.extension()]);
        }
    }
    if include_rptok {
        dlg = dlg.add_filter("MapTool Token (.rptok)", &["rptok"]);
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
    prefer_gif: bool,
) -> Option<PathBuf> {
    let mut dlg = rfd::FileDialog::new()
        .set_title("Export Animated Token")
        .set_file_name(default_name);
    if prefer_gif {
        dlg = dlg
            .add_filter("Animated GIF", &["gif"])
            .add_filter("Animated WebP", &["webp"]);
    } else {
        dlg = dlg
            .add_filter("Animated WebP", &["webp"])
            .add_filter("Animated GIF", &["gif"]);
    }
    if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
        dlg = dlg.set_directory(dir);
    }
    dlg.save_file()
}

pub fn pick_open_gif(initial_dir: Option<&Path>) -> Option<PathBuf> {
    let mut dlg = rfd::FileDialog::new()
        .set_title("Open Animated GIF Portrait")
        .add_filter("Animated GIF", &["gif"]);
    if let Some(dir) = initial_dir.filter(|d| d.is_dir()) {
        dlg = dlg.set_directory(dir);
    }
    dlg.pick_file()
}

/// Download a remote asset (e.g., optional open-weight ONNX segmentation model) via native-tls.
pub fn download_file_to(url: &str, dest_path: &Path) -> Result<u64, String> {
    use std::io::Read;
    if let Some(parent) = dest_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let resp = ureq::get(url)
        .timeout(std::time::Duration::from_secs(120))
        .call()
        .map_err(|e| format!("Download failed: {e}"))?;
    let mut reader = resp.into_reader();
    let mut bytes = Vec::new();
    reader
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Read stream failed: {e}"))?;
    let len = bytes.len() as u64;
    let tmp = dest_path.with_extension("download.tmp");
    std::fs::write(&tmp, &bytes).map_err(|e| format!("Write temp file failed: {e}"))?;
    std::fs::rename(&tmp, dest_path).map_err(|e| format!("Move into place failed: {e}"))?;
    Ok(len)
}

pub fn open_url(url: &str) {
    let _ = open::that(url);
}
