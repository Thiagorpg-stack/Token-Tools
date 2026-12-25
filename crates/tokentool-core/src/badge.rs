use crate::model::{BadgeCorner, TokenBadge};
use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use image::{Rgba, RgbaImage};
use std::sync::OnceLock;

static FALLBACK_FONTS: OnceLock<Vec<(FontArc, bool)>> = OnceLock::new();

/// Register bundled TTF/OTF fallback fonts (e.g. from `egui::FontDefinitions::default()`)
/// so WebAssembly & headless platforms render crisp Unicode/accented/symbol badges (`★`, `Dragão`)
/// with zero extra binary bloat! Each entry is `(font_bytes, is_bold)`.
pub fn register_badge_fallback_fonts(fonts: Vec<(Vec<u8>, bool)>) {
    let _ = FALLBACK_FONTS.get_or_init(|| {
        fonts
            .into_iter()
            .filter_map(|(bytes, is_bold)| FontArc::try_from_vec(bytes).ok().map(|f| (f, is_bold)))
            .collect()
    });
}

fn load_system_bold_font() -> Option<&'static FontArc> {
    static FONT: OnceLock<Option<FontArc>> = OnceLock::new();
    FONT.get_or_init(|| {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let candidates = [
                r"C:\Windows\Fonts\segoeuib.ttf",
                r"C:\Windows\Fonts\arialbd.ttf",
                r"C:\Windows\Fonts\calibrib.ttf",
                r"C:\Windows\Fonts\verdanab.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
                "/System/Library/Fonts/Helvetica.ttc",
            ];
            for path in candidates {
                if let Ok(bytes) = std::fs::read(path) {
                    if let Ok(font) = FontArc::try_from_vec(bytes) {
                        return Some(font);
                    }
                }
            }
        }
        None
    })
    .as_ref()
}

/// Ordered font chain: system bold font (Desktop) followed by registered bundled fallback fonts (WASM/symbols).
fn resolve_font_for_char(ch: char) -> Option<(&'static FontArc, bool)> {
    if let Some(sys) = load_system_bold_font() {
        if sys.glyph_id(ch).0 != 0 {
            return Some((sys, true));
        }
    }
    if let Some(fallbacks) = FALLBACK_FONTS.get() {
        for (f, is_bold) in fallbacks {
            if f.glyph_id(ch).0 != 0 {
                return Some((f, *is_bold));
            }
        }
        if let Some((f, is_bold)) = fallbacks.first() {
            return Some((f, *is_bold));
        }
    }
    load_system_bold_font().map(|sys| (sys, true))
}

fn has_any_vector_font() -> bool {
    load_system_bold_font().is_some()
        || FALLBACK_FONTS.get().map(|v| !v.is_empty()).unwrap_or(false)
}

/// Draw an anti-aliased corner number/letter/nameplate badge onto `img`.
pub fn draw_token_badge(img: &mut RgbaImage, badge: &TokenBadge) {
    if !badge.enabled {
        return;
    }
    let text = badge.text.trim();
    if text.is_empty() {
        return;
    }

    let (w, h) = img.dimensions();
    if w < 16 || h < 16 {
        return;
    }

    let min_side = w.min(h) as f32;
    let badge_h = (min_side * badge.size_ratio.clamp(0.14, 0.45)).round().max(18.0);
    let char_count = text.chars().count();
    let mut font_px = (badge_h * if char_count <= 2 { 0.68 } else { 0.56 }).max(10.0);

    // Measure text width and shrink font size cleanly if long labels would overflow max pill width
    let max_badge_w = (w as f32 * 0.90).max(badge_h);
    let pad_x = if char_count <= 2 {
        badge_h * 0.45
    } else {
        badge_h * 0.65
    };
    let mut text_w = measure_text_width(text, font_px);
    let max_text_w = (max_badge_w - pad_x).max(8.0);
    if text_w > max_text_w && text_w > 0.0 {
        let shrink = (max_text_w / text_w).clamp(0.35, 1.0);
        font_px = (font_px * shrink).max(8.0);
        text_w = measure_text_width(text, font_px);
    }
    let badge_w = if char_count <= 2 {
        badge_h.max(text_w + pad_x).min(max_badge_w)
    } else {
        (text_w + pad_x).min(max_badge_w).max(badge_h)
    };

    let margin = (min_side * 0.04).max(3.0);
    let (bx, by) = match badge.corner {
        BadgeCorner::TopLeft => (margin, margin),
        BadgeCorner::TopRight => (w as f32 - badge_w - margin, margin),
        BadgeCorner::BottomLeft => (margin, h as f32 - badge_h - margin),
        BadgeCorner::BottomRight => (w as f32 - badge_w - margin, h as f32 - badge_h - margin),
        BadgeCorner::BottomCenter => ((w as f32 - badge_w) * 0.5, h as f32 - badge_h - margin),
    };

    let rx = badge_h * 0.5;
    let border_w = (badge_h * 0.08).clamp(1.5, 4.0);

    // 1. Subtle drop shadow underneath badge
    draw_rounded_pill(
        img,
        bx + 1.5,
        by + 2.0,
        badge_w,
        badge_h,
        rx,
        [0, 0, 0, 120],
        0.0,
        [0, 0, 0, 0],
    );

    // 2. Badge fill + crisp outline ring
    draw_rounded_pill(
        img,
        bx,
        by,
        badge_w,
        badge_h,
        rx,
        badge.bg_color,
        border_w,
        badge.outline_color,
    );

    // 3. Crisp centered text with subtle 1px dark legibility shadow
    let cx = bx + badge_w * 0.5;
    let cy = by + badge_h * 0.5;
    draw_centered_text(img, text, cx + 1.0, cy + 1.0, font_px, [0, 0, 0, 175]);
    draw_centered_text(img, text, cx, cy, font_px, badge.text_color);
}

#[allow(clippy::too_many_arguments)]
fn draw_rounded_pill(
    img: &mut RgbaImage,
    x: f32,
    y: f32,
    bw: f32,
    bh: f32,
    radius: f32,
    fill: [u8; 4],
    border_w: f32,
    outline: [u8; 4],
) {
    let (iw, ih) = img.dimensions();
    let r = radius.min(bw * 0.5).min(bh * 0.5);
    let cx = x + bw * 0.5;
    let cy = y + bh * 0.5;
    let half_w = bw * 0.5 - r;
    let half_h = bh * 0.5 - r;

    let x0 = ((x - 2.0).floor() as i32).max(0);
    let y0 = ((y - 2.0).floor() as i32).max(0);
    let x1 = ((x + bw + 2.0).ceil() as i32).min(iw as i32 - 1);
    let y1 = ((y + bh + 2.0).ceil() as i32).min(ih as i32 - 1);

    for py in y0..=y1 {
        let dy = (py as f32 + 0.5 - cy).abs() - half_h;
        for px in x0..=x1 {
            let dx = (px as f32 + 0.5 - cx).abs() - half_w;
            let qx = dx.max(0.0);
            let qy = dy.max(0.0);
            let sdf = (qx * qx + qy * qy).sqrt() + dx.max(dy).min(0.0) - r;
            if sdf > 1.0 {
                continue;
            }
            let outer_cov = (0.5 - sdf).clamp(0.0, 1.0);
            if outer_cov <= 0.0 {
                continue;
            }

            if border_w > 0.0 && outline[3] > 0 && sdf > -border_w - 0.5 {
                let inner_cov = (0.5 - (sdf + border_w)).clamp(0.0, 1.0);
                // Blend fill inside, outline along border ring
                if inner_cov > 0.0 {
                    blend_pixel(img, px as u32, py as u32, fill, inner_cov);
                }
                let ring_cov = (outer_cov - inner_cov).clamp(0.0, 1.0);
                if ring_cov > 0.0 {
                    blend_pixel(img, px as u32, py as u32, outline, ring_cov);
                }
            } else {
                blend_pixel(img, px as u32, py as u32, fill, outer_cov);
            }
        }
    }
}

fn measure_text_width(text: &str, font_px: f32) -> f32 {
    if has_any_vector_font() {
        let scale = PxScale::from(font_px);
        let mut w = 0.0f32;
        let mut prev: Option<(*const FontArc, ab_glyph::GlyphId)> = None;
        for ch in text.chars() {
            if let Some((font, _)) = resolve_font_for_char(ch) {
                let sf = font.as_scaled(scale);
                let gid = sf.glyph_id(ch);
                if let Some((pf, pgid)) = prev {
                    if std::ptr::eq(pf, font as *const FontArc) {
                        w += sf.kern(pgid, gid);
                    }
                }
                w += sf.h_advance(gid);
                prev = Some((font as *const FontArc, gid));
            }
        }
        w
    } else {
        text.chars().count() as f32 * (font_px * 0.62)
    }
}

fn draw_centered_text(
    img: &mut RgbaImage,
    text: &str,
    cx: f32,
    cy: f32,
    font_px: f32,
    color: [u8; 4],
) {
    if has_any_vector_font() {
        let scale = PxScale::from(font_px);
        let mut glyphs = Vec::new();
        let mut pen_x = 0.0f32;
        let mut prev: Option<(*const FontArc, ab_glyph::GlyphId)> = None;
        let mut min_x = f32::MAX;
        let mut max_x = f32::MIN;
        let mut min_y = f32::MAX;
        let mut max_y = f32::MIN;

        for ch in text.chars() {
            let Some((font, is_bold)) = resolve_font_for_char(ch) else {
                continue;
            };
            let sf = font.as_scaled(scale);
            let gid = sf.glyph_id(ch);
            if let Some((pf, pgid)) = prev {
                if std::ptr::eq(pf, font as *const FontArc) {
                    pen_x += sf.kern(pgid, gid);
                }
            }
            let g = gid.with_scale_and_position(scale, ab_glyph::point(pen_x, 0.0));
            if let Some(og) = font.outline_glyph(g) {
                let bb = og.px_bounds();
                min_x = min_x.min(bb.min.x);
                max_x = max_x.max(bb.max.x);
                min_y = min_y.min(bb.min.y);
                max_y = max_y.max(bb.max.y);
                glyphs.push((og, is_bold));
            }
            pen_x += sf.h_advance(gid);
            prev = Some((font as *const FontArc, gid));
        }
        if glyphs.is_empty() {
            return;
        }
        let off_x = cx - (min_x + max_x) * 0.5;
        let off_y = cy - (min_y + max_y) * 0.5;
        let (iw, ih) = img.dimensions();

        for (og, is_bold) in glyphs {
            let bb = og.px_bounds();
            og.draw(|gx, gy, cov| {
                if cov <= 0.004 {
                    return;
                }
                let px = (bb.min.x + gx as f32 + off_x).round() as i32;
                let py = (bb.min.y + gy as f32 + off_y).round() as i32;
                if px >= 0 && py >= 0 && px < iw as i32 && py < ih as i32 {
                    blend_pixel(img, px as u32, py as u32, color, cov);
                    // Synthesize crisp bold weight when falling back to light/regular fonts (e.g. WASM)
                    if !is_bold && px + 1 < iw as i32 {
                        blend_pixel(img, (px + 1) as u32, py as u32, color, cov * 0.55);
                    }
                }
            });
        }
    } else {
        draw_fallback_bitmap_text(img, text, cx, cy, font_px, color);
    }
}

/// Crisp fallback 5x7 uppercase/digit bitmap renderer when no system TTF is installed.
fn draw_fallback_bitmap_text(
    img: &mut RgbaImage,
    text: &str,
    cx: f32,
    cy: f32,
    font_px: f32,
    color: [u8; 4],
) {
    let pixel_sz = (font_px / 7.5).max(1.0);
    let chars: Vec<char> = text.chars().collect();
    let total_w = chars.len() as f32 * 6.0 * pixel_sz - pixel_sz;
    let total_h = 7.0 * pixel_sz;
    let start_x = cx - total_w * 0.5;
    let start_y = cy - total_h * 0.5;
    let (iw, ih) = img.dimensions();

    for (ci, ch) in chars.into_iter().enumerate() {
        let rows = glyph_5x7(ch.to_ascii_uppercase());
        let gx = start_x + ci as f32 * 6.0 * pixel_sz;
        for (ry, &bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if (bits >> (4 - rx)) & 1 == 1 {
                    let x0 = (gx + rx as f32 * pixel_sz).floor() as i32;
                    let y0 = (start_y + ry as f32 * pixel_sz).floor() as i32;
                    let x1 = (gx + (rx + 1) as f32 * pixel_sz).ceil() as i32;
                    let y1 = (start_y + (ry + 1) as f32 * pixel_sz).ceil() as i32;
                    for py in y0.max(0)..y1.min(ih as i32) {
                        for px in x0.max(0)..x1.min(iw as i32) {
                            blend_pixel(img, px as u32, py as u32, color, 1.0);
                        }
                    }
                }
            }
        }
    }
}

#[inline]
fn blend_pixel(img: &mut RgbaImage, x: u32, y: u32, src: [u8; 4], cov: f32) {
    let sa = (src[3] as f32 / 255.0) * cov.clamp(0.0, 1.0);
    if sa <= 0.0 {
        return;
    }
    let dp = img.get_pixel(x, y).0;
    let da = dp[3] as f32 / 255.0;
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 1e-5 {
        return;
    }
    let r = (src[0] as f32 * sa + dp[0] as f32 * da * (1.0 - sa)) / out_a;
    let g = (src[1] as f32 * sa + dp[1] as f32 * da * (1.0 - sa)) / out_a;
    let b = (src[2] as f32 * sa + dp[2] as f32 * da * (1.0 - sa)) / out_a;
    img.put_pixel(
        x,
        y,
        Rgba([
            r.round().clamp(0.0, 255.0) as u8,
            g.round().clamp(0.0, 255.0) as u8,
            b.round().clamp(0.0, 255.0) as u8,
            (out_a * 255.0).round().clamp(0.0, 255.0) as u8,
        ]),
    );
}

fn glyph_5x7(c: char) -> [u8; 7] {
    match c {
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '+' => [0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000],
        '-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        '!' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00000, 0b00100],
        _ => [0b00000; 7],
    }
}
