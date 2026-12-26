use image::{GrayImage, Luma, RgbaImage};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Preset overlay sizes when aspect-ratio lock is active (matches Java TokenTool 2.2.1).
pub const OVERLAY_SIZE_STEPS: &[u32] = &[
    50, 64, 100, 128, 150, 200, 256, 300, 400, 500, 512, 600, 700, 750, 800, 900, 1000, 1024,
];

/// VTT grid-size presets: (label, grid_cells_multiplier).
pub const GRID_SIZE_PRESETS: &[(&str, u32)] = &[
    ("1x1 Med", 1),
    ("2x2 Lrg", 2),
    ("3x3 Huge", 3),
    ("4x4 Garg", 4),
    ("6x6 Col", 6),
];

/// Popular VTT pixels-per-grid-square presets (Roll20=70, Foundry=100/140, HD=256).
pub const GRID_BASE_DPI_PRESETS: &[u32] = &[70, 100, 140, 256];

/// One-click faction/rarity tint swatches: (name, [R, G, B, strength]).
pub const FACTION_TINT_SWATCHES: &[(&str, [u8; 4])] = &[
    ("None", [255, 255, 255, 0]),
    ("Ally Blue", [55, 135, 240, 165]),
    ("Enemy Red", [220, 45, 45, 175]),
    ("Boss Gold", [235, 180, 40, 175]),
    ("Poison Green", [55, 195, 75, 165]),
    ("Arcane Purple", [155, 70, 230, 170]),
    ("Frost Cyan", [65, 215, 235, 165]),
    ("Shadow Slate", [75, 82, 98, 190]),
];

pub const MIN_OVERLAY_SIZE: u32 = 50;
pub const MAX_OVERLAY_SIZE: u32 = 10_000;
pub const DEFAULT_OVERLAY_SIZE: u32 = 256;
pub const MAX_RECENT_OVERLAYS: usize = 10;
pub const THUMB_SIZE: u32 = 100;
pub const DEFAULT_WINDOW_WIDTH: f32 = 1280.0;
pub const DEFAULT_WINDOW_HEIGHT: f32 = 800.0;
pub const DEFAULT_TOKEN_NAME: &str = "token";
pub const DEFAULT_FILE_SUFFIX: &str = "0001";
pub const DEFAULT_PORTRAIT_SUFFIX: &str = " [Portrait]";
pub const RPTOOLS_URL: &str = "https://www.rptools.net";

/// Returns `true` if `path` is a Windows UNC / SMB network share or device path (`\\server\share`,
/// `//server/share`, `/\server\share`, `\/server/share`, `\\?\UNC\...`, `\??\...`, `\\.\...`),
/// which could trigger unsolicited outbound SMB/NTLM authentication when probed on Windows.
pub fn is_unsafe_unc_path(path: &Path) -> bool {
    let raw = path.to_string_lossy();
    let s = raw.trim_start();
    let bytes = s.as_bytes();
    if bytes.len() >= 2 {
        let b0 = bytes[0];
        let b1 = bytes[1];
        let is_sep = |b: u8| b == b'\\' || b == b'/';
        if is_sep(b0) && is_sep(b1) {
            return true;
        }
    }
    s.starts_with(r"\??\")
}

#[inline]
fn clean_f32(v: f32, default: f32, min: f32, max: f32) -> f32 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        default
    }
}

#[inline]
fn clean_f64(v: f64, default: f64, min: f64, max: f64) -> f64 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        default
    }
}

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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputImageFormat {
    #[default]
    Webp,
    Png,
    Jpg,
    Gif,
    Tif,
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActiveLayer {
    #[default]
    Portrait,
    Background,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayerTransform {
    pub translate_x: f64,
    pub translate_y: f64,
    pub scale: f64,
    pub rotation_deg: f64,
    #[serde(default)]
    pub flip_x: bool,
    #[serde(default)]
    pub flip_y: bool,
}

impl Default for LayerTransform {
    fn default() -> Self {
        Self {
            translate_x: 0.0,
            translate_y: 0.0,
            scale: 1.0,
            rotation_deg: 0.0,
            flip_x: false,
            flip_y: false,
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
            flip_x: false,
            flip_y: false,
        }
    }

    /// Compute a centered transform that fits (`fill == false`) or covers (`fill == true`) `frame_w x frame_h`.
    pub fn fit_to_frame(img_w: u32, img_h: u32, frame_w: u32, frame_h: u32, fill: bool) -> Self {
        if img_w == 0 || img_h == 0 || frame_w == 0 || frame_h == 0 {
            return Self::default();
        }
        let sx = frame_w as f64 / img_w as f64;
        let sy = frame_h as f64 / img_h as f64;
        let scale = if fill { sx.max(sy) } else { sx.min(sy) }.clamp(0.02, 50.0);
        Self {
            translate_x: 0.0,
            translate_y: 0.0,
            scale,
            rotation_deg: 0.0,
            flip_x: false,
            flip_y: false,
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

    pub fn rotate_step(&mut self, deg: f64) {
        self.rotation_deg = (self.rotation_deg + deg) % 360.0;
    }

    pub fn nudge(&mut self, dx: f64, dy: f64) {
        self.translate_x += dx;
        self.translate_y += dy;
    }

    pub fn sanitize(&mut self) {
        self.translate_x = clean_f64(self.translate_x, 0.0, -50_000.0, 50_000.0);
        self.translate_y = clean_f64(self.translate_y, 0.0, -50_000.0, 50_000.0);
        self.scale = clean_f64(self.scale, 1.0, 0.02, 50.0);
        self.rotation_deg = clean_f64(self.rotation_deg, 0.0, -360.0, 360.0);
    }
}

fn default_shadow_blur() -> f32 {
    6.0
}

fn default_true() -> bool {
    true
}

fn default_export_quality() -> u8 {
    90
}

fn default_grid_base_px() -> u32 {
    140
}

/// Real-time HSL recoloring, colorize tint, and inner ring shadow for any overlay frame.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct OverlayTint {
    /// Hue rotation in degrees (-180..=180).
    #[serde(default)]
    pub hue_shift_deg: f32,
    /// Saturation shift (-1.0..=1.0).
    #[serde(default)]
    pub saturation: f32,
    /// Brightness/lightness shift (-1.0..=1.0).
    #[serde(default)]
    pub brightness: f32,
    /// Colorize/multiply tint RGB + blend strength alpha (0 = off, 255 = full tint).
    #[serde(default = "default_transparent_white")]
    pub tint_color: [u8; 4],
    /// Recessed inner shadow cast by the overlay border onto the portrait (0.0..=1.0).
    #[serde(default)]
    pub inner_shadow_opacity: f32,
    /// Inner shadow blur radius in pixels (0.0..=24.0).
    #[serde(default = "default_shadow_blur")]
    pub inner_shadow_blur: f32,
}

fn default_transparent_white() -> [u8; 4] {
    [255, 255, 255, 0]
}

impl Default for OverlayTint {
    fn default() -> Self {
        Self {
            hue_shift_deg: 0.0,
            saturation: 0.0,
            brightness: 0.0,
            tint_color: [255, 255, 255, 0],
            inner_shadow_opacity: 0.0,
            inner_shadow_blur: 6.0,
        }
    }
}

impl OverlayTint {
    pub fn is_color_identity(&self) -> bool {
        self.hue_shift_deg.abs() < 0.1
            && self.saturation.abs() < 0.005
            && self.brightness.abs() < 0.005
            && self.tint_color[3] == 0
    }

    pub fn sanitize(&mut self) {
        self.hue_shift_deg = clean_f32(self.hue_shift_deg, 0.0, -180.0, 180.0);
        self.saturation = clean_f32(self.saturation, 0.0, -1.0, 1.0);
        self.brightness = clean_f32(self.brightness, 0.0, -1.0, 1.0);
        self.inner_shadow_opacity = clean_f32(self.inner_shadow_opacity, 0.0, 0.0, 1.0);
        self.inner_shadow_blur = clean_f32(self.inner_shadow_blur, 6.0, 0.0, 24.0);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PortraitEffects {
    /// 0.0..=1.0
    pub opacity: f32,
    /// 0.0..=63.0 (Gaussian blur radius)
    pub blur_radius: f32,
    /// 0.0..=1.0 (Glow highlight level)
    pub glow_level: f32,
    /// -1.0..=1.0
    #[serde(default)]
    pub brightness: f32,
    /// -1.0..=1.0
    #[serde(default)]
    pub contrast: f32,
    /// -1.0..=1.0
    #[serde(default)]
    pub saturation: f32,
    /// -180.0..=180.0
    #[serde(default)]
    pub hue_shift_deg: f32,
    /// Convert portrait to grayscale (great for statues/petrified/undead).
    #[serde(default)]
    pub grayscale: bool,
    /// Invert portrait RGB channels (great for shadow/spectral variants).
    #[serde(default)]
    pub invert: bool,
    /// Portrait colorize tint RGB + strength alpha (0 = off).
    #[serde(default = "default_transparent_white")]
    pub tint_color: [u8; 4],
    /// Soft outer drop shadow around the final token silhouette (0.0..=1.0).
    #[serde(default)]
    pub outer_shadow_opacity: f32,
    /// Outer drop shadow blur radius (0.0..=24.0).
    #[serde(default = "default_shadow_blur")]
    pub outer_shadow_blur: f32,
}

impl Default for PortraitEffects {
    fn default() -> Self {
        Self {
            opacity: 1.0,
            blur_radius: 0.0,
            glow_level: 0.0,
            brightness: 0.0,
            contrast: 0.0,
            saturation: 0.0,
            hue_shift_deg: 0.0,
            grayscale: false,
            invert: false,
            tint_color: [255, 255, 255, 0],
            outer_shadow_opacity: 0.0,
            outer_shadow_blur: 6.0,
        }
    }
}

impl PortraitEffects {
    pub fn has_tone_adjustments(&self) -> bool {
        self.brightness.abs() > 0.005
            || self.contrast.abs() > 0.005
            || self.saturation.abs() > 0.005
            || self.hue_shift_deg.abs() > 0.1
            || self.grayscale
            || self.invert
            || self.tint_color[3] > 0
    }

    pub fn sanitize(&mut self) {
        self.opacity = clean_f32(self.opacity, 1.0, 0.0, 1.0);
        self.blur_radius = clean_f32(self.blur_radius, 0.0, 0.0, 63.0);
        self.glow_level = clean_f32(self.glow_level, 0.0, 0.0, 1.0);
        self.brightness = clean_f32(self.brightness, 0.0, -1.0, 1.0);
        self.contrast = clean_f32(self.contrast, 0.0, -1.0, 1.0);
        self.saturation = clean_f32(self.saturation, 0.0, -1.0, 1.0);
        self.hue_shift_deg = clean_f32(self.hue_shift_deg, 0.0, -180.0, 180.0);
        self.outer_shadow_opacity = clean_f32(self.outer_shadow_opacity, 0.0, 0.0, 1.0);
        self.outer_shadow_blur = clean_f32(self.outer_shadow_blur, 6.0, 0.0, 24.0);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BadgeCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    #[default]
    BottomRight,
    BottomCenter,
}

impl BadgeCorner {
    pub const ALL: &'static [BadgeCorner] = &[
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
        Self::BottomCenter,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::TopLeft => "Top Left",
            Self::TopRight => "Top Right",
            Self::BottomLeft => "Bottom Left",
            Self::BottomRight => "Bottom Right",
            Self::BottomCenter => "Bottom Center",
        }
    }
}

/// Optional on-token number / letter / nameplate badge overlay.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TokenBadge {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_badge_text")]
    pub text: String,
    #[serde(default)]
    pub corner: BadgeCorner,
    #[serde(default = "default_badge_bg")]
    pub bg_color: [u8; 4],
    #[serde(default = "default_badge_fg")]
    pub text_color: [u8; 4],
    #[serde(default = "default_badge_outline")]
    pub outline_color: [u8; 4],
    /// Relative badge height as fraction of token size (0.14..=0.45).
    #[serde(default = "default_badge_size")]
    pub size_ratio: f32,
}

fn default_badge_text() -> String {
    "1".to_string()
}
fn default_badge_bg() -> [u8; 4] {
    [175, 32, 32, 235]
}
fn default_badge_fg() -> [u8; 4] {
    [255, 255, 255, 255]
}
fn default_badge_outline() -> [u8; 4] {
    [240, 200, 90, 255]
}
fn default_badge_size() -> f32 {
    0.26
}

impl Default for TokenBadge {
    fn default() -> Self {
        Self {
            enabled: false,
            text: default_badge_text(),
            corner: BadgeCorner::BottomRight,
            bg_color: default_badge_bg(),
            text_color: default_badge_fg(),
            outline_color: default_badge_outline(),
            size_ratio: default_badge_size(),
        }
    }
}

impl TokenBadge {
    pub fn sanitize(&mut self) {
        self.size_ratio = clean_f32(self.size_ratio, 0.26, 0.14, 0.45);
        if self.text.chars().count() > 64 {
            self.text = self.text.chars().take(64).collect();
        }
    }
}

/// Non-destructive per-portrait masks stored in portrait-local pixel coordinates
/// so zooming, panning, rotating, or swapping overlays keeps cuts & pop-outs aligned!
#[derive(Clone, Debug, Default)]
pub struct PortraitMasks {
    /// Background-removal / eraser mask: 0 = keep original portrait alpha, 255 = fully erased.
    pub erase_mask: Option<GrayImage>,
    /// Pop-out ("3D frame break") mask: 0 = clipped behind/inside frame, >0 = rendered OVER frame!
    pub popout_mask: Option<GrayImage>,
}

impl PortraitMasks {
    pub fn ensure_erase_mask(&mut self, w: u32, h: u32) -> &mut GrayImage {
        let needs_new = self
            .erase_mask
            .as_ref()
            .map(|m| m.dimensions() != (w, h))
            .unwrap_or(true);
        if needs_new {
            self.erase_mask = Some(GrayImage::from_pixel(w, h, Luma([0u8])));
        }
        self.erase_mask.as_mut().unwrap()
    }

    pub fn ensure_popout_mask(&mut self, w: u32, h: u32) -> &mut GrayImage {
        let needs_new = self
            .popout_mask
            .as_ref()
            .map(|m| m.dimensions() != (w, h))
            .unwrap_or(true);
        if needs_new {
            self.popout_mask = Some(GrayImage::from_pixel(w, h, Luma([0u8])));
        }
        self.popout_mask.as_mut().unwrap()
    }

    pub fn has_erase(&self) -> bool {
        self.erase_mask
            .as_ref()
            .map(|m| m.as_raw().iter().any(|&v| v > 0))
            .unwrap_or(false)
    }

    pub fn has_popout(&self) -> bool {
        self.popout_mask
            .as_ref()
            .map(|m| m.as_raw().iter().any(|&v| v > 0))
            .unwrap_or(false)
    }

    pub fn clear_all(&mut self) {
        self.erase_mask = None;
        self.popout_mask = None;
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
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
    /// Real-time HSL recoloring, tint, and inner ring shadow for overlay frame.
    #[serde(default)]
    pub overlay_tint: OverlayTint,
    /// Optional on-token number / letter / nameplate badge.
    #[serde(default)]
    pub badge: TokenBadge,
    /// Auto-crop transparent margins before centering on export (can disable for asymmetric frames).
    #[serde(default = "default_true")]
    pub auto_crop_export: bool,
    /// Encoder quality for lossy formats (1..=100, default 90).
    #[serde(default = "default_export_quality")]
    pub export_quality: u8,
    /// When `true`, pop-out and outer-shadow export padding is symmetric so the ring stays
    /// centered inside the VTT grid cell.
    #[serde(default = "default_true")]
    pub center_popout_in_grid: bool,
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
            overlay_tint: OverlayTint::default(),
            badge: TokenBadge::default(),
            auto_crop_export: true,
            export_quality: default_export_quality(),
            center_popout_in_grid: true,
        }
    }
}

impl TokenComposition {
    pub fn sanitize(&mut self) {
        self.background_transform.sanitize();
        self.portrait_transform.sanitize();
        self.portrait_effects.sanitize();
        self.overlay_tint.sanitize();
        self.badge.sanitize();
        self.overlay_width = self.overlay_width.clamp(MIN_OVERLAY_SIZE, 4096);
        self.overlay_height = self.overlay_height.clamp(MIN_OVERLAY_SIZE, 4096);
        self.overlay_opacity = clean_f32(self.overlay_opacity, 1.0, 0.0, 1.0);
        self.export_quality = self.export_quality.clamp(1, 100);
        if self
            .overlay_path
            .as_deref()
            .map(is_unsafe_unc_path)
            .unwrap_or(false)
        {
            self.overlay_path = None;
        }
    }
}

/// Reusable campaign/faction visual style preset (serializable to `.ttstyle` TOML).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StylePreset {
    pub name: String,
    pub overlay_path: Option<PathBuf>,
    pub overlay_width: u32,
    pub overlay_height: u32,
    pub overlay_aspect_locked: bool,
    pub overlay_opacity: f32,
    pub overlay_use_as_base: bool,
    pub clip_portrait: bool,
    #[serde(default = "default_true")]
    pub auto_crop_export: bool,
    #[serde(default)]
    pub overlay_tint: OverlayTint,
    #[serde(default)]
    pub background_color: [u8; 4],
    #[serde(default)]
    pub portrait_effects: PortraitEffects,
    #[serde(default)]
    pub badge: TokenBadge,
    #[serde(default)]
    pub token_format: OutputImageFormat,
    #[serde(default = "default_export_quality")]
    pub export_quality: u8,
}

impl Default for StylePreset {
    fn default() -> Self {
        Self {
            name: "Preset".to_string(),
            overlay_path: None,
            overlay_width: DEFAULT_OVERLAY_SIZE,
            overlay_height: DEFAULT_OVERLAY_SIZE,
            overlay_aspect_locked: true,
            overlay_opacity: 1.0,
            overlay_use_as_base: false,
            clip_portrait: true,
            auto_crop_export: true,
            overlay_tint: OverlayTint::default(),
            background_color: [0, 0, 0, 0],
            portrait_effects: PortraitEffects::default(),
            badge: TokenBadge::default(),
            token_format: OutputImageFormat::Webp,
            export_quality: default_export_quality(),
        }
    }
}

impl StylePreset {
    pub fn sanitize(&mut self) {
        self.overlay_width = self.overlay_width.clamp(MIN_OVERLAY_SIZE, 4096);
        self.overlay_height = self.overlay_height.clamp(MIN_OVERLAY_SIZE, 4096);
        self.overlay_opacity = clean_f32(self.overlay_opacity, 1.0, 0.0, 1.0);
        self.overlay_tint.sanitize();
        self.portrait_effects.sanitize();
        self.badge.sanitize();
        self.export_quality = self.export_quality.clamp(1, 100);
        if self
            .overlay_path
            .as_deref()
            .map(is_unsafe_unc_path)
            .unwrap_or(false)
        {
            self.overlay_path = None;
        }
    }

    pub fn from_current(name: String, comp: &TokenComposition, save: &SaveOptions) -> Self {
        Self {
            name,
            overlay_path: comp.overlay_path.clone(),
            overlay_width: comp.overlay_width,
            overlay_height: comp.overlay_height,
            overlay_aspect_locked: comp.overlay_aspect_locked,
            overlay_opacity: comp.overlay_opacity,
            overlay_use_as_base: comp.overlay_use_as_base,
            clip_portrait: comp.clip_portrait,
            auto_crop_export: comp.auto_crop_export,
            overlay_tint: comp.overlay_tint,
            background_color: comp.background_color,
            portrait_effects: comp.portrait_effects,
            badge: comp.badge.clone(),
            token_format: save.token_format,
            export_quality: comp.export_quality,
        }
    }

    pub fn apply_to(&self, comp: &mut TokenComposition, save: &mut SaveOptions) {
        comp.overlay_path = self.overlay_path.clone();
        comp.overlay_width = self.overlay_width;
        comp.overlay_height = self.overlay_height;
        comp.overlay_aspect_locked = self.overlay_aspect_locked;
        comp.overlay_opacity = self.overlay_opacity;
        comp.overlay_use_as_base = self.overlay_use_as_base;
        comp.clip_portrait = self.clip_portrait;
        comp.auto_crop_export = self.auto_crop_export;
        comp.overlay_tint = self.overlay_tint;
        comp.background_color = self.background_color;
        comp.portrait_effects = self.portrait_effects;
        comp.badge = self.badge.clone();
        comp.export_quality = self.export_quality;
        save.token_format = self.token_format;
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MapPreviewStyle {
    #[default]
    DungeonStone,
    Grass,
    Parchment,
}

impl MapPreviewStyle {
    pub const ALL: &'static [MapPreviewStyle] = &[
        Self::DungeonStone,
        Self::Grass,
        Self::Parchment,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::DungeonStone => "Dungeon",
            Self::Grass => "Grass",
            Self::Parchment => "Parchment",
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
#[serde(default)]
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
    /// Matte background RGB used when flattening transparent tokens to JPG.
    #[serde(default = "default_jpg_matte_rgb")]
    pub jpg_matte_rgb: [u8; 3],
}

fn default_jpg_matte_rgb() -> [u8; 3] {
    [255, 255, 255]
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
            jpg_matte_rgb: default_jpg_matte_rgb(),
        }
    }
}

impl SaveOptions {
    pub fn sanitize(&mut self) {
        let digits: String = self
            .file_name_suffix
            .chars()
            .filter(|c| c.is_ascii_digit())
            .take(8)
            .collect();
        self.file_name_suffix = if digits.is_empty() {
            DEFAULT_FILE_SUFFIX.to_string()
        } else {
            digits
        };
    }

    pub fn effective_portrait_name(&self) -> String {
        if self.use_token_name_for_portrait {
            format!("{}{}", self.token_name, self.portrait_name_suffix)
        } else {
            self.portrait_name.clone()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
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
#[serde(default)]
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UiExperienceMode {
    #[default]
    Simple,
    Pro,
}

/// One-click atmospheric portrait & border mood presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoodPreset {
    Original,
    Spectral,
    Petrified,
    CrimsonRage,
    ShadowInvert,
    SoftDream,
}

impl MoodPreset {
    pub const ALL: &'static [MoodPreset] = &[
        Self::Original,
        Self::Spectral,
        Self::Petrified,
        Self::CrimsonRage,
        Self::ShadowInvert,
        Self::SoftDream,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Original => "Original",
            Self::Spectral => "Spectral",
            Self::Petrified => "Petrified",
            Self::CrimsonRage => "Crimson Rage",
            Self::ShadowInvert => "Shadow Invert",
            Self::SoftDream => "Soft Dream",
        }
    }

    pub fn apply_to(self, fx: &mut PortraitEffects, tint: &mut OverlayTint) {
        *fx = PortraitEffects::default();
        match self {
            Self::Original => {
                tint.tint_color = [255, 255, 255, 0];
            }
            Self::Spectral => {
                fx.saturation = -0.55;
                fx.brightness = 0.10;
                fx.glow_level = 0.35;
                fx.tint_color = [85, 215, 235, 130];
                fx.outer_shadow_opacity = 0.45;
                fx.outer_shadow_blur = 8.0;
                tint.tint_color = [65, 215, 235, 165];
            }
            Self::Petrified => {
                fx.grayscale = true;
                fx.contrast = 0.25;
                fx.brightness = -0.06;
                fx.tint_color = [175, 175, 170, 60];
                tint.tint_color = [110, 114, 122, 180];
            }
            Self::CrimsonRage => {
                fx.contrast = 0.22;
                fx.saturation = 0.25;
                fx.tint_color = [225, 45, 45, 110];
                fx.outer_shadow_opacity = 0.55;
                fx.outer_shadow_blur = 7.0;
                tint.tint_color = [220, 45, 45, 175];
            }
            Self::ShadowInvert => {
                fx.invert = true;
                fx.contrast = 0.18;
                fx.glow_level = 0.20;
                fx.tint_color = [130, 65, 225, 95];
                tint.tint_color = [90, 55, 150, 185];
            }
            Self::SoftDream => {
                fx.blur_radius = 1.2;
                fx.glow_level = 0.42;
                fx.brightness = 0.08;
                fx.saturation = -0.10;
                fx.tint_color = [245, 205, 160, 55];
                tint.tint_color = [235, 180, 40, 115];
            }
        }
    }
}

/// One-click Virtual Tabletop export platform presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VttExportPreset {
    FoundryVtt,
    Roll20,
    OwlbearRodeo,
    FoundryDynamicRing,
    MapToolRptok,
    DiscordAvatar,
}

impl VttExportPreset {
    pub const ALL: &'static [VttExportPreset] = &[
        Self::FoundryVtt,
        Self::Roll20,
        Self::OwlbearRodeo,
        Self::FoundryDynamicRing,
        Self::MapToolRptok,
        Self::DiscordAvatar,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::FoundryVtt => "Foundry VTT",
            Self::Roll20 => "Roll20",
            Self::OwlbearRodeo => "Owlbear Rodeo",
            Self::FoundryDynamicRing => "Foundry Ring",
            Self::MapToolRptok => "MapTool .rptok",
            Self::DiscordAvatar => "Discord Avatar",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::FoundryVtt => "280px WebP • 90% • Crisp HD",
            Self::Roll20 => "140px PNG • Lightweight",
            Self::OwlbearRodeo => "256px WebP • Alpha",
            Self::FoundryDynamicRing => "Subject PNG • Dynamic Ring",
            Self::MapToolRptok => "256px PNG • Packed .rptok",
            Self::DiscordAvatar => "512px PNG • High-Res",
        }
    }

    pub fn apply_to(
        self,
        comp: &mut TokenComposition,
        save: &mut SaveOptions,
        grid_base_px: &mut u32,
    ) {
        match self {
            Self::FoundryVtt => {
                comp.overlay_width = 280;
                comp.overlay_height = 280;
                comp.overlay_aspect_locked = true;
                comp.export_quality = 90;
                save.token_format = OutputImageFormat::Webp;
                save.export_rptok = false;
                *grid_base_px = 140;
            }
            Self::Roll20 => {
                comp.overlay_width = 140;
                comp.overlay_height = 140;
                comp.overlay_aspect_locked = true;
                comp.export_quality = 90;
                save.token_format = OutputImageFormat::Png;
                save.export_rptok = false;
                *grid_base_px = 70;
            }
            Self::OwlbearRodeo => {
                comp.overlay_width = 256;
                comp.overlay_height = 256;
                comp.overlay_aspect_locked = true;
                comp.export_quality = 90;
                save.token_format = OutputImageFormat::Webp;
                save.export_rptok = false;
                *grid_base_px = 256;
            }
            Self::FoundryDynamicRing => {
                comp.overlay_width = 400;
                comp.overlay_height = 400;
                comp.overlay_aspect_locked = true;
                save.token_format = OutputImageFormat::Png;
                save.export_rptok = false;
            }
            Self::MapToolRptok => {
                comp.overlay_width = 256;
                comp.overlay_height = 256;
                comp.overlay_aspect_locked = true;
                save.token_format = OutputImageFormat::Png;
                save.export_rptok = true;
                *grid_base_px = 256;
            }
            Self::DiscordAvatar => {
                comp.overlay_width = 512;
                comp.overlay_height = 512;
                comp.overlay_aspect_locked = true;
                save.token_format = OutputImageFormat::Png;
                save.export_rptok = false;
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub composition: TokenComposition,
    pub save_options: SaveOptions,
    pub pdf: PdfPreferences,
    pub recent_overlays: Vec<PathBuf>,
    #[serde(default)]
    pub favorite_overlays: Vec<PathBuf>,
    #[serde(default = "default_grid_base_px")]
    pub grid_base_px: u32,
    #[serde(default)]
    pub show_map_preview: bool,
    #[serde(default)]
    pub map_preview_style: MapPreviewStyle,
    #[serde(default)]
    pub style_presets: Vec<StylePreset>,
    #[serde(default)]
    pub ui_mode: UiExperienceMode,
    #[serde(default = "default_true")]
    pub show_simple_notice: bool,
    #[serde(default = "default_true")]
    pub show_rulers: bool,
    #[serde(default = "default_true")]
    pub batch_pdf_drawer_open: bool,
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
            favorite_overlays: Vec::new(),
            grid_base_px: default_grid_base_px(),
            show_map_preview: false,
            map_preview_style: MapPreviewStyle::DungeonStone,
            style_presets: Vec::new(),
            ui_mode: UiExperienceMode::Simple,
            show_simple_notice: true,
            show_rulers: true,
            batch_pdf_drawer_open: true,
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
    pub fn sanitize(&mut self) {
        fn sanitize_opt_path(opt: &mut Option<PathBuf>) {
            if opt.as_deref().map(is_unsafe_unc_path).unwrap_or(false) {
                *opt = None;
            }
        }
        fn sanitize_win(g: &mut WindowGeometry, min_w: f32, min_h: f32) {
            g.width = clean_f32(g.width, DEFAULT_WINDOW_WIDTH, min_w, 8192.0);
            g.height = clean_f32(g.height, DEFAULT_WINDOW_HEIGHT, min_h, 8192.0);
            if !g.x.is_finite() {
                g.x = 100.0;
            }
            if !g.y.is_finite() {
                g.y = 100.0;
            }
        }

        self.composition.sanitize();
        self.save_options.sanitize();
        self.grid_base_px = self.grid_base_px.clamp(32, 1024);
        self.pdf.min_export_dimension = self.pdf.min_export_dimension.clamp(16, 4096);
        self.recent_overlays.retain(|p| !is_unsafe_unc_path(p));
        self.recent_overlays.truncate(MAX_RECENT_OVERLAYS);
        self.favorite_overlays.retain(|p| !is_unsafe_unc_path(p));
        for p in &mut self.style_presets {
            p.sanitize();
        }
        sanitize_win(&mut self.window_main, 920.0, 600.0);
        if let Some(ref mut g) = self.window_manage_overlays {
            sanitize_win(g, 320.0, 240.0);
        }
        if let Some(ref mut g) = self.window_pdf {
            sanitize_win(g, 320.0, 240.0);
        }
        if let Some(ref mut g) = self.window_region_selector {
            sanitize_win(g, 240.0, 200.0);
        }
        sanitize_opt_path(&mut self.last_save_file);
        sanitize_opt_path(&mut self.last_portrait_dir);
        sanitize_opt_path(&mut self.last_background_dir);
        sanitize_opt_path(&mut self.pdf.last_pdf_dir);
        sanitize_opt_path(&mut self.pdf.last_export_dir);
        sanitize_opt_path(&mut self.custom_overlay_dir);
        if self.custom_overlay_dir.as_ref().map(|p| p.as_os_str().is_empty()).unwrap_or(false) {
            self.custom_overlay_dir = None;
        }
    }

    /// Push a path to the LRU recent overlays list (most-recent first, capped at 10).
    pub fn push_recent_overlay(&mut self, path: PathBuf) {
        self.recent_overlays.retain(|p| p != &path);
        self.recent_overlays.insert(0, path);
        self.recent_overlays.truncate(MAX_RECENT_OVERLAYS);
    }

    pub fn is_favorite_overlay(&self, path: &Path) -> bool {
        self.favorite_overlays.iter().any(|p| p == path)
    }

    pub fn toggle_favorite_overlay(&mut self, path: PathBuf) -> bool {
        if let Some(pos) = self.favorite_overlays.iter().position(|p| p == &path) {
            self.favorite_overlays.remove(pos);
            false
        } else {
            self.favorite_overlays.push(path);
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_config_defaults_and_backwards_compat_toml() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.ui_mode, UiExperienceMode::Simple);
        assert!(cfg.show_simple_notice);
        assert!(cfg.show_rulers);
        assert!(cfg.batch_pdf_drawer_open);
        assert_eq!(cfg.window_main.width, 1280.0);
        assert_eq!(cfg.window_main.height, 800.0);

        // Strip newly added keys to verify legacy config.toml files deserialize cleanly.
        let serialized = toml::to_string(&cfg).expect("serialize");
        let legacy: String = serialized
            .lines()
            .filter(|l| {
                !l.starts_with("ui_mode")
                    && !l.starts_with("show_simple_notice")
                    && !l.starts_with("show_rulers")
                    && !l.starts_with("batch_pdf_drawer_open")
            })
            .collect::<Vec<_>>()
            .join("\n");
        let parsed: AppConfig = toml::from_str(&legacy).expect("legacy deserialize");
        assert_eq!(parsed.ui_mode, UiExperienceMode::Simple);
        assert!(parsed.show_simple_notice);
        assert!(parsed.show_rulers);
        assert!(parsed.batch_pdf_drawer_open);
    }

    #[test]
    fn mood_and_vtt_presets_apply_cleanly() {
        let mut fx = PortraitEffects::default();
        let mut tint = OverlayTint::default();
        MoodPreset::Petrified.apply_to(&mut fx, &mut tint);
        assert!(fx.grayscale);
        MoodPreset::Original.apply_to(&mut fx, &mut tint);
        assert!(!fx.grayscale);
        assert_eq!(tint.tint_color[3], 0);

        let mut comp = TokenComposition::default();
        let mut save = SaveOptions::default();
        let mut base = 140;
        VttExportPreset::Roll20.apply_to(&mut comp, &mut save, &mut base);
        assert_eq!(comp.overlay_width, 140);
        assert_eq!(save.token_format, OutputImageFormat::Png);
        assert_eq!(base, 70);

        VttExportPreset::MapToolRptok.apply_to(&mut comp, &mut save, &mut base);
        assert!(save.export_rptok);
    }
}
