use image::{GrayImage, RgbaImage};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Preset overlay sizes when aspect-ratio lock is active (matches Java TokenTool 2.2.1).
pub const OVERLAY_SIZE_STEPS: &[u32] = &[
    50, 64, 100, 128, 150, 200, 256, 300, 400, 500, 512, 600, 700, 750, 800, 900, 1000, 1024,
];

pub const MIN_OVERLAY_SIZE: u32 = 50;
pub const MAX_OVERLAY_SIZE: u32 = 10_000;
pub const DEFAULT_OVERLAY_SIZE: u32 = 256;
pub const MAX_RECENT_OVERLAYS: usize = 10;
pub const THUMB_SIZE: u32 = 100;
pub const DEFAULT_WINDOW_WIDTH: f32 = 825.0;
pub const DEFAULT_WINDOW_HEIGHT: f32 = 825.0;
pub const DEFAULT_TOKEN_NAME: &str = "token";
pub const DEFAULT_FILE_SUFFIX: &str = "0001";
pub const DEFAULT_PORTRAIT_SUFFIX: &str = " [Portrait]";
pub const RPTOOLS_URL: &str = "http://www.rptools.net";

/// Snap to next larger or smaller preset size when stepping while aspect-locked.
pub fn step_overlay_size(current: u32, increase: bool) -> u32 {
    if increase {
        OVERLAY_SIZE_STEPS
            .iter()
            .copied()
            .find(|&s| s > current)
            .unwrap_or(*OVERLAY_SIZE_STEPS.last().unwrap())
    } else {
        OVERLAY_SIZE_STEPS
            .iter()
            .rev()
            .copied()
            .find(|&s| s < current)
            .unwrap_or(OVERLAY_SIZE_STEPS[0])
    }
}

/// Supported image output formats matching TokenTool's `VALID_IMAGE_EXTENSIONS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputImageFormat {
    Webp,
    Png,
    Jpg,
    Gif,
    Tif,
}

impl Default for OutputImageFormat {
    fn default() -> Self {
        Self::Webp
    }
}

impl OutputImageFormat {
    pub const ALL: &'static [OutputImageFormat] = &[
        Self::Webp,
        Self::Png,
        Self::Jpg,
        Self::Gif,
        Self::Tif,
    ];

    pub fn extension(self) -> &'static str {
        match self {
            Self::Webp => "webp",
            Self::Png => "png",
            Self::Jpg => "jpg",
            Self::Gif => "gif",
            Self::Tif => "tif",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Webp => "WebP Image",
            Self::Png => "PNG Image",
            Self::Jpg => "JPEG Image",
            Self::Gif => "GIF Image",
            Self::Tif => "TIFF Image",
        }
    }

    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.trim_start_matches('.').to_ascii_lowercase().as_str() {
            "webp" => Some(Self::Webp),
            "png" => Some(Self::Png),
            "jpg" | "jpeg" => Some(Self::Jpg),
            "gif" => Some(Self::Gif),
            "tif" | "tiff" => Some(Self::Tif),
            _ => None,
        }
    }

    pub fn supports_alpha(self) -> bool {
        !matches!(self, Self::Jpg)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActiveLayer {
    Portrait,
    Background,
}

impl Default for ActiveLayer {
    fn default() -> Self {
        Self::Portrait
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayerTransform {
    pub translate_x: f64,
    pub translate_y: f64,
    pub scale: f64,
    pub rotation_deg: f64,
}

impl Default for LayerTransform {
    fn default() -> Self {
        Self {
            translate_x: 0.0,
            translate_y: 0.0,
            scale: 1.0,
            rotation_deg: 0.0,
        }
    }
}

impl LayerTransform {
    /// Default built-in portrait framing from `TokenTool.fxml`.
    pub fn default_portrait_demo() -> Self {
        Self {
            translate_x: 49.0,
            translate_y: 128.0,
            scale: 0.65,
            rotation_deg: 0.0,
        }
    }

    /// Apply scroll wheel zoom (`scale *= 1.001 ^ (delta * mult)`), clamped to safe bounds.
    pub fn apply_scroll_zoom(&mut self, delta_y: f64, fine: bool) {
        let mult = if fine { 0.1 } else { 1.0 };
        let factor = 1.001_f64.powf(delta_y * mult);
        self.scale = (self.scale * factor).clamp(0.02, 50.0);
    }

    /// Apply scroll wheel rotation (`angle += delta * mult / 20.0`), wrapping into (-360, 360).
    pub fn apply_scroll_rotate(&mut self, delta: f64, fine: bool) {
        let mult = if fine { 0.1 } else { 1.0 };
        let mut next = self.rotation_deg + (delta * mult) / 20.0;
        if next < -360.0 || next > 360.0 {
            next %= 360.0;
        }
        self.rotation_deg = next;
    }

    pub fn nudge(&mut self, dx: f64, dy: f64) {
        self.translate_x += dx;
        self.translate_y += dy;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PortraitEffects {
    /// 0.0..=1.0
    pub opacity: f32,
    /// 0.0..=63.0 (Gaussian blur radius)
    pub blur_radius: f32,
    /// 0.0..=1.0 (Glow highlight level)
    pub glow_level: f32,
}

impl Default for PortraitEffects {
    fn default() -> Self {
        Self {
            opacity: 1.0,
            blur_radius: 0.0,
            glow_level: 0.0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TokenComposition {
    /// RGBA sRGB color; alpha == 0 means transparent (no fill).
    pub background_color: [u8; 4],
    pub background_transform: LayerTransform,
    pub portrait_transform: LayerTransform,
    pub portrait_effects: PortraitEffects,
    pub overlay_path: Option<PathBuf>,
    pub overlay_width: u32,
    pub overlay_height: u32,
    pub overlay_aspect_locked: bool,
    pub overlay_opacity: f32,
    /// "Send to Back": draws overlay behind portrait (for token bases).
    pub overlay_use_as_base: bool,
    /// "Clip Portrait": clips portrait and background against mask & centers export.
    pub clip_portrait: bool,
}

impl Default for TokenComposition {
    fn default() -> Self {
        Self {
            background_color: [0, 0, 0, 0],
            background_transform: LayerTransform::default(),
            portrait_transform: LayerTransform::default_portrait_demo(),
            portrait_effects: PortraitEffects::default(),
            overlay_path: None,
            overlay_width: DEFAULT_OVERLAY_SIZE,
            overlay_height: DEFAULT_OVERLAY_SIZE,
            overlay_aspect_locked: true,
            overlay_opacity: 1.0,
            overlay_use_as_base: false,
            clip_portrait: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlaySourceFormat {
    Psd,
    Raster,
}

/// Decoded two-plane overlay ready for compositing.
#[derive(Clone, Debug)]
pub struct LoadedOverlay {
    /// Visible frame or base layer (full document canvas size, RGBA8).
    pub overlay_rgba: RgbaImage,
    /// Clipping stencil (same dimensions): 0 = keep interior, >0 = mask/cut out exterior.
    pub mask_alpha: GrayImage,
    pub source_format: OverlaySourceFormat,
    pub native_width: u32,
    pub native_height: u32,
    pub name: String,
    pub file_type_label: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SaveOptions {
    pub token_name: String,
    pub use_file_numbering: bool,
    pub file_name_suffix: String,
    pub token_format: OutputImageFormat,
    pub portrait_name: String,
    pub use_token_name_for_portrait: bool,
    pub portrait_name_suffix: String,
    pub portrait_format: OutputImageFormat,
    pub save_portrait_on_drag: bool,
    pub use_background_on_drag: bool,
    /// Optional revived MapTool .rptok drag/export option.
    pub export_rptok: bool,
}

impl Default for SaveOptions {
    fn default() -> Self {
        Self {
            token_name: DEFAULT_TOKEN_NAME.to_string(),
            use_file_numbering: false,
            file_name_suffix: DEFAULT_FILE_SUFFIX.to_string(),
            token_format: OutputImageFormat::Webp,
            portrait_name: format!("{DEFAULT_TOKEN_NAME}{DEFAULT_PORTRAIT_SUFFIX}"),
            use_token_name_for_portrait: true,
            portrait_name_suffix: DEFAULT_PORTRAIT_SUFFIX.to_string(),
            portrait_format: OutputImageFormat::Webp,
            save_portrait_on_drag: false,
            use_background_on_drag: false,
            export_rptok: false,
        }
    }
}

impl SaveOptions {
    pub fn effective_portrait_name(&self) -> String {
        if self.use_token_name_for_portrait {
            format!("{}{}", self.token_name, self.portrait_name_suffix)
        } else {
            self.portrait_name.clone()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Default for WindowGeometry {
    fn default() -> Self {
        Self {
            x: 100.0,
            y: 100.0,
            width: DEFAULT_WINDOW_WIDTH,
            height: DEFAULT_WINDOW_HEIGHT,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PdfPreferences {
    pub save_format: OutputImageFormat,
    pub min_export_dimension: u32,
    pub last_pdf_dir: Option<PathBuf>,
    pub last_export_dir: Option<PathBuf>,
}

impl Default for PdfPreferences {
    fn default() -> Self {
        Self {
            save_format: OutputImageFormat::Webp,
            min_export_dimension: 200,
            last_pdf_dir: None,
            last_export_dir: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppConfig {
    pub composition: TokenComposition,
    pub save_options: SaveOptions,
    pub pdf: PdfPreferences,
    pub recent_overlays: Vec<PathBuf>,
    pub last_save_file: Option<PathBuf>,
    pub last_portrait_dir: Option<PathBuf>,
    pub last_background_dir: Option<PathBuf>,
    pub window_main: WindowGeometry,
    pub window_manage_overlays: Option<WindowGeometry>,
    pub window_pdf: Option<WindowGeometry>,
    pub window_region_selector: Option<WindowGeometry>,
    pub locale: String,
    pub custom_overlay_dir: Option<PathBuf>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            composition: TokenComposition::default(),
            save_options: SaveOptions::default(),
            pdf: PdfPreferences::default(),
            recent_overlays: Vec::new(),
            last_save_file: None,
            last_portrait_dir: None,
            last_background_dir: None,
            window_main: WindowGeometry::default(),
            window_manage_overlays: None,
            window_pdf: None,
            window_region_selector: None,
            locale: "en".to_string(),
            custom_overlay_dir: None,
        }
    }
}

impl AppConfig {
    /// Push a path to the LRU recent overlays list (most-recent first, capped at 10).
    pub fn push_recent_overlay(&mut self, path: PathBuf) {
        self.recent_overlays.retain(|p| p != &path);
        self.recent_overlays.insert(0, path);
        self.recent_overlays.truncate(MAX_RECENT_OVERLAYS);
    }
}
