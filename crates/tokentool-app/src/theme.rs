use egui::{Color32, CornerRadius, FontFamily, FontId, Margin, Stroke, TextStyle, Vec2, Visuals};

// Native darkroom palette grounded in rerun-io/rerun (re_ui) & GraphiteEditor/Graphite.
pub const BG_CHROME: Color32 = Color32::from_rgb(0x0D, 0x0D, 0x0D);
pub const BG_VIEWPORT: Color32 = Color32::from_rgb(0x14, 0x14, 0x14);
pub const BG_INPUT: Color32 = Color32::from_rgb(0x14, 0x14, 0x14);
pub const BG_PANEL: Color32 = Color32::from_rgb(0x17, 0x17, 0x17);
pub const BG_RULER: Color32 = Color32::from_rgb(0x19, 0x19, 0x19);
pub const BG_TOOLBAR: Color32 = Color32::from_rgb(0x1C, 0x1C, 0x1C);
pub const BG_HEADER: Color32 = Color32::from_rgb(0x21, 0x21, 0x21);
pub const BG_SECTION: Color32 = Color32::from_rgb(0x24, 0x23, 0x23);
pub const BG_CONTROL: Color32 = Color32::from_rgb(0x2C, 0x2B, 0x2B);
pub const BG_CONTROL_HOVER: Color32 = Color32::from_rgb(0x34, 0x33, 0x33);
pub const BG_CONTROL_ACTIVE: Color32 = Color32::from_rgb(0x3D, 0x3C, 0x3C);

pub const BG_NOTICE: Color32 = Color32::from_rgb(0x16, 0x20, 0x30);
pub const STROKE_NOTICE: Color32 = Color32::from_rgb(0x26, 0x3D, 0x5E);

pub const DIVIDER: Color32 = Color32::from_rgb(0x35, 0x34, 0x34);
pub const STROKE: Color32 = Color32::from_rgb(0x43, 0x42, 0x42);

pub const ACCENT: Color32 = Color32::from_rgb(0x35, 0x74, 0xD4);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(0x44, 0x82, 0xDF);
pub const ACCENT_SUBTLE: Color32 = Color32::from_rgb(0x1D, 0x31, 0x4F);
pub const SCRUB_FILL: Color32 = Color32::from_rgb(0x20, 0x34, 0x52);
pub const OVERLAY_GUIDE: Color32 = Color32::from_rgb(0x00, 0xA8, 0xFF);

pub const TEXT_STRONG: Color32 = Color32::from_rgb(0xF0, 0xEF, 0xEF);
pub const TEXT: Color32 = Color32::from_rgb(0xD4, 0xD3, 0xD3);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x9E, 0x9D, 0x9D);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x72, 0x70, 0x70);

pub const ICON_IDLE: Color32 = Color32::from_rgb(0xA8, 0xA8, 0xA8);
pub const ICON_HOVER: Color32 = Color32::from_rgb(0xD4, 0xD3, 0xD3);
pub const ICON_ACTIVE: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);

pub const STATUS_OK: Color32 = Color32::from_rgb(0x65, 0xC4, 0x66);
pub const STATUS_WARN: Color32 = Color32::from_rgb(0xE5, 0xA9, 0x3C);
pub const STATUS_ERR: Color32 = Color32::from_rgb(0xE0, 0x5A, 0x5A);
pub const STATUS_INFO: Color32 = Color32::from_rgb(0x7C, 0xC8, 0xFF);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusKind {
    Info,
    Success,
    Warning,
    Error,
}

impl StatusKind {
    pub fn color(self) -> Color32 {
        match self {
            Self::Info => STATUS_INFO,
            Self::Success => STATUS_OK,
            Self::Warning => STATUS_WARN,
            Self::Error => STATUS_ERR,
        }
    }
}

/// Classify a status or toast message into red (error), amber (warning/busy), or green (ok).
/// Kept as fallback helper for legacy string-only callers while migrating to `StatusKind`.
pub fn status_color(msg: &str) -> Color32 {
    let lower = msg.to_ascii_lowercase();
    if lower.contains("error")
        || lower.contains("failed")
        || lower.contains("erro ")
        || lower.ends_with("erro")
        || lower.contains("falha")
        || lower.contains("blocked")
        || lower.contains("unavailable")
        || lower.contains("invalid")
        || lower.contains("denied")
    {
        STATUS_ERR
    } else if lower.contains("cancel")
        || lower.contains("no portrait")
        || lower.contains("nenhuma imagem")
        || lower.contains("warn")
        || lower.contains("aviso")
        || lower.contains("downloading")
        || lower.contains("running")
        || lower.contains("rendering")
        || lower.contains("exporting")
        || lower.contains("loading")
    {
        STATUS_WARN
    } else {
        STATUS_OK
    }
}

pub const CHECKER_DARK: [u8; 4] = [0x20, 0x20, 0x20, 0xFF];
pub const CHECKER_LIGHT: [u8; 4] = [0x29, 0x29, 0x29, 0xFF];

pub const RADIUS: CornerRadius = CornerRadius::same(3);
pub const RADIUS_SM: CornerRadius = CornerRadius::same(2);

pub fn apply_tokentool_theme(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();

    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(14.5, FontFamily::Proportional),
    );
    style
        .text_styles
        .insert(TextStyle::Body, FontId::new(12.0, FontFamily::Proportional));
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(11.5, FontFamily::Proportional),
    );
    style
        .text_styles
        .insert(TextStyle::Small, FontId::new(10.5, FontFamily::Proportional));
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::new(11.0, FontFamily::Monospace),
    );

    style.spacing.item_spacing = Vec2::new(6.0, 5.0);
    style.spacing.button_padding = Vec2::new(7.0, 3.0);
    style.spacing.interact_size = Vec2::new(32.0, 22.0);
    style.spacing.window_margin = Margin::same(10);
    style.spacing.indent = 12.0;
    style.spacing.combo_width = 120.0;
    style.spacing.slider_width = 130.0;
    style.spacing.scroll.bar_width = 7.0;
    style.spacing.scroll.bar_inner_margin = 2.0;
    style.spacing.scroll.bar_outer_margin = 2.0;

    let mut vis = Visuals::dark();
    vis.override_text_color = Some(TEXT);
    vis.panel_fill = BG_PANEL;
    vis.window_fill = BG_HEADER;
    vis.extreme_bg_color = BG_INPUT;
    vis.faint_bg_color = BG_SECTION;
    vis.code_bg_color = BG_INPUT;
    vis.warn_fg_color = STATUS_WARN;
    vis.error_fg_color = STATUS_ERR;

    vis.window_corner_radius = RADIUS;
    vis.menu_corner_radius = RADIUS;
    vis.window_stroke = Stroke::new(1.0_f32, STROKE);

    vis.selection.bg_fill = ACCENT_SUBTLE;
    vis.selection.stroke = Stroke::new(1.0_f32, ACCENT);

    vis.widgets.noninteractive.bg_fill = BG_PANEL;
    vis.widgets.noninteractive.weak_bg_fill = BG_PANEL;
    vis.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, DIVIDER);
    vis.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    vis.widgets.noninteractive.corner_radius = RADIUS;

    vis.widgets.inactive.bg_fill = BG_CONTROL;
    vis.widgets.inactive.weak_bg_fill = BG_CONTROL;
    vis.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, STROKE);
    vis.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    vis.widgets.inactive.corner_radius = RADIUS;

    vis.widgets.hovered.bg_fill = BG_CONTROL_HOVER;
    vis.widgets.hovered.weak_bg_fill = BG_CONTROL_HOVER;
    vis.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(0x5A, 0x59, 0x59));
    vis.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT_STRONG);
    vis.widgets.hovered.corner_radius = RADIUS;
    vis.widgets.hovered.expansion = 0.0;

    vis.widgets.active.bg_fill = BG_CONTROL_ACTIVE;
    vis.widgets.active.weak_bg_fill = BG_CONTROL_ACTIVE;
    vis.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    vis.widgets.active.fg_stroke = Stroke::new(1.0_f32, ICON_ACTIVE);
    vis.widgets.active.corner_radius = RADIUS;
    vis.widgets.active.expansion = 0.0;

    vis.widgets.open.bg_fill = BG_CONTROL_ACTIVE;
    vis.widgets.open.weak_bg_fill = BG_CONTROL_ACTIVE;
    vis.widgets.open.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    vis.widgets.open.fg_stroke = Stroke::new(1.0_f32, TEXT_STRONG);
    vis.widgets.open.corner_radius = RADIUS;

    vis.popup_shadow = egui::epaint::Shadow {
        offset: [0, 4],
        blur: 12,
        spread: 0,
        color: Color32::from_black_alpha(120),
    };
    vis.window_shadow = vis.popup_shadow;

    style.visuals = vis;
    ctx.options_mut(|o| o.theme_preference = egui::ThemePreference::Dark);
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_style_of(egui::Theme::Dark, style.clone());
    ctx.set_style_of(egui::Theme::Light, style);
}
