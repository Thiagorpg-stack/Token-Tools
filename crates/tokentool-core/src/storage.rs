use crate::model::{AppConfig, StylePreset};
use directories::{BaseDirs, ProjectDirs};
use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};

/// Resolved filesystem paths for TokenTool Rust.
/// Reads `~/.tokentool-rptools/overlays` by default so existing Java TokenTool overlays work immediately!
#[derive(Clone, Debug)]
pub struct AppPaths {
    pub rptools_home: PathBuf,
    pub overlays_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub thumbs_cache_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub config_file: PathBuf,
    pub version_file: PathBuf,
}

pub fn default_app_home() -> PathBuf {
    if let Some(base) = BaseDirs::new() {
        base.home_dir().join(".tokentool-rptools")
    } else {
        PathBuf::from(".tokentool-rptools")
    }
}

impl AppPaths {
    pub fn discover(custom_overlay_dir: Option<&Path>) -> Self {
        let rptools_home = default_app_home();
        let config_dir = ProjectDirs::from("net", "rptools", "TokenTool-RS")
            .map(|p| p.config_dir().to_path_buf())
            .unwrap_or_else(|| rptools_home.clone());
        let overlays_dir = custom_overlay_dir
            .map(Path::to_path_buf)
            .unwrap_or_else(|| rptools_home.join("overlays"));
        let cache_dir = rptools_home.join("cache");
        let thumbs_cache_dir = cache_dir.join("thumbs-rs");
        let logs_dir = rptools_home.join("logs");
        let config_file = config_dir.join("config.toml");
        let version_file = rptools_home.join("version.txt");

        Self {
            rptools_home,
            overlays_dir,
            cache_dir,
            thumbs_cache_dir,
            logs_dir,
            config_file,
            version_file,
        }
    }

    pub fn ensure_dirs(&self) -> std::io::Result<()> {
        fs::create_dir_all(&self.rptools_home)?;
        fs::create_dir_all(&self.overlays_dir)?;
        fs::create_dir_all(&self.cache_dir)?;
        fs::create_dir_all(&self.thumbs_cache_dir)?;
        fs::create_dir_all(&self.logs_dir)?;
        if let Some(parent) = self.config_file.parent() {
            fs::create_dir_all(parent)?;
        }
        Ok(())
    }

    pub fn last_portrait_path(&self) -> PathBuf {
        self.cache_dir.join("last_portrait.png")
    }

    pub fn last_background_path(&self) -> PathBuf {
        self.cache_dir.join("last_background.png")
    }

    pub fn ai_models_dir(&self) -> PathBuf {
        self.rptools_home.join("ai")
    }

    pub fn custom_overlays_dir(&self) -> PathBuf {
        self.overlays_dir.join("Custom")
    }
}

pub fn load_config(paths: &AppPaths) -> AppConfig {
    match fs::read_to_string(&paths.config_file) {
        Ok(text) => toml::from_str(&text).unwrap_or_default(),
        Err(_) => AppConfig::default(),
    }
}

pub fn save_config(paths: &AppPaths, cfg: &AppConfig) -> std::io::Result<()> {
    if let Some(parent) = paths.config_file.parent() {
        fs::create_dir_all(parent)?;
    }
    let toml_str = toml::to_string_pretty(cfg)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
    fs::write(&paths.config_file, toml_str)
}

pub fn save_style_preset(path: &Path, preset: &StylePreset) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let toml_str = toml::to_string_pretty(preset)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
    fs::write(path, toml_str)
}

pub fn load_style_preset(path: &Path) -> std::io::Result<StylePreset> {
    let text = fs::read_to_string(path)?;
    toml::from_str(&text).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// Compare dot-separated version strings (matching `AppSetup.isNewerVersion`).
pub fn compare_versions(a: &str, b: &str) -> Option<Ordering> {
    if a == "DEVELOPMENT" || b == "DEVELOPMENT" {
        return None;
    }
    let pa: Vec<u32> = a
        .trim()
        .split('.')
        .map(|s| s.parse::<u32>())
        .collect::<Result<_, _>>()
        .ok()?;
    let pb: Vec<u32> = b
        .trim()
        .split('.')
        .map(|s| s.parse::<u32>())
        .collect::<Result<_, _>>()
        .ok()?;
    let max_len = pa.len().max(pb.len());
    for i in 0..max_len {
        let va = *pa.get(i).unwrap_or(&0);
        let vb = *pb.get(i).unwrap_or(&0);
        match va.cmp(&vb) {
            Ordering::Equal => continue,
            non_eq => return Some(non_eq),
        }
    }
    Some(Ordering::Equal)
}

pub fn is_newer_version(candidate: &str, installed: &str) -> bool {
    matches!(compare_versions(candidate, installed), Some(Ordering::Greater))
}
