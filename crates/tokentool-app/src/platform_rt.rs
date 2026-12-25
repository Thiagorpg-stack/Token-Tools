//! Cross-platform runtime helpers bridging Native Desktop and Browser WebAssembly (`wasm32`).

#[cfg(not(target_arch = "wasm32"))]
pub use std::time::{Duration, Instant};

#[cfg(target_arch = "wasm32")]
pub use web_time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokentool_core::OutputImageFormat;

pub const fn is_web() -> bool {
    cfg!(target_arch = "wasm32")
}

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub fn mime_for_image_format(fmt: OutputImageFormat) -> &'static str {
    match fmt {
        OutputImageFormat::Webp => "image/webp",
        OutputImageFormat::Png => "image/png",
        OutputImageFormat::Jpg => "image/jpeg",
        OutputImageFormat::Gif => "image/gif",
        OutputImageFormat::Tif => "image/tiff",
    }
}

/// Optional static overlay manifest (`overlays/manifest.toml`) fetched lazily on Web builds
/// when `pack_web_overlays.ps1` has been used to host a full overlay library alongside `dist-web/`.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct WebOverlayManifest {
    #[serde(default)]
    pub frames: Vec<WebManifestFrame>,
}

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WebManifestFrame {
    pub name: String,
    pub category: String,
    pub thumb_url: String,
    pub file_url: String,
    #[serde(default = "default_ext")]
    pub ext: String,
}

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
fn default_ext() -> String {
    "png".to_string()
}
