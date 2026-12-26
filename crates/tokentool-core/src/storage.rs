use crate::model::{is_unsafe_unc_path, AppConfig, StylePreset};
use crate::overlay::{atomic_write_bytes, read_file_bounded};
#[cfg(not(target_arch = "wasm32"))]
use directories::{BaseDirs, ProjectDirs};
use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_CONFIG_FILE_BYTES: u64 = 4 * 1024 * 1024;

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
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(base) = BaseDirs::new() {
        return base.home_dir().join(".tokentool-rptools");
    }
    PathBuf::from(".tokentool-rptools")
}

impl AppPaths {
    pub fn discover(custom_overlay_dir: Option<&Path>) -> Self {
        let rptools_home = default_app_home();
        #[cfg(not(target_arch = "wasm32"))]
        let config_dir = ProjectDirs::from("net", "rptools", "TokenTool-RS")
            .map(|p| p.config_dir().to_path_buf())
            .unwrap_or_else(|| rptools_home.clone());
        #[cfg(target_arch = "wasm32")]
        let config_dir = rptools_home.clone();
        let overlays_dir = custom_overlay_dir
            .filter(|p| !p.as_os_str().is_empty() && !is_unsafe_unc_path(p))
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

    pub fn last_session_project_path(&self) -> PathBuf {
        self.cache_dir.join("last_session.ttproj")
    }
}

pub fn config_to_toml_string(cfg: &AppConfig) -> Result<String, String> {
    toml::to_string_pretty(cfg).map_err(|e| e.to_string())
}

pub fn config_from_toml_string(text: &str) -> AppConfig {
    let mut cfg: AppConfig = toml::from_str(text).unwrap_or_default();
    cfg.sanitize();
    cfg
}

pub fn style_preset_to_toml_string(preset: &StylePreset) -> Result<String, String> {
    toml::to_string_pretty(preset).map_err(|e| e.to_string())
}

pub fn style_preset_from_toml_string(text: &str) -> Result<StylePreset, String> {
    let mut preset: StylePreset = toml::from_str(text).map_err(|e| e.to_string())?;
    preset.sanitize();
    Ok(preset)
}

pub fn load_config(paths: &AppPaths) -> AppConfig {
    match read_file_bounded(&paths.config_file, MAX_CONFIG_FILE_BYTES)
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
    {
        Some(text) => config_from_toml_string(&text),
        None => AppConfig::default(),
    }
}

pub fn save_config(paths: &AppPaths, cfg: &AppConfig) -> std::io::Result<()> {
    let toml_str = config_to_toml_string(cfg).map_err(std::io::Error::other)?;
    atomic_write_bytes(&paths.config_file, toml_str.as_bytes())
}

pub fn save_style_preset(path: &Path, preset: &StylePreset) -> std::io::Result<()> {
    let toml_str = style_preset_to_toml_string(preset).map_err(std::io::Error::other)?;
    atomic_write_bytes(path, toml_str.as_bytes())
}

pub fn load_style_preset(path: &Path) -> std::io::Result<StylePreset> {
    let bytes = read_file_bounded(path, MAX_CONFIG_FILE_BYTES)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))?;
    let text = String::from_utf8(bytes)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    style_preset_from_toml_string(&text)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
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
