//! Procedural Vector Frame Studio (Roadmap #12):
//! Analytic anti-aliased SDF frame & mask generator + native 2-layer TokenTool `.psd` writer.

use crate::compositor::gaussian_blur_rgba;
use crate::model::{LoadedOverlay, OverlaySourceFormat};
use image::{GrayImage, Luma, Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrameShape {
    Circle,
    RoundedSquare,
    Hexagon,
    Octagon,
    Diamond,
    Shield,
}

impl FrameShape {
    pub const ALL: [Self; 6] = [
        Self::Circle,
        Self::RoundedSquare,
        Self::Hexagon,
        Self::Octagon,
        Self::Diamond,
        Self::Shield,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Circle => "Circle",
            Self::RoundedSquare => "Rounded Square",
            Self::Hexagon => "Hexagon",
            Self::Octagon => "Octagon",
            Self::Diamond => "Diamond",
            Self::Shield => "Heater Shield",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrameFillStyle {
    Solid,
    LinearGradient,
    RadialGradient,
    MetallicBevel,
    NeonGlow,
}

impl FrameFillStyle {
    pub const ALL: [Self; 5] = [
        Self::MetallicBevel,
        Self::LinearGradient,
        Self::RadialGradient,
        Self::NeonGlow,
        Self::Solid,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Solid => "Solid",
            Self::LinearGradient => "Linear Gradient",
            Self::RadialGradient => "Radial Gradient",
            Self::MetallicBevel => "Metallic Bevel",
            Self::NeonGlow => "Neon Glow",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProceduralFrameSpec {
    pub name: String,
    pub shape: FrameShape,
    pub size: u32,
    /// Border ring thickness as fraction of half-canvas radius (0.04..0.28).
    pub ring_thickness: f32,
    /// Corner rounding for RoundedSquare (0.05..0.48).
    pub corner_radius: f32,
    pub fill_style: FrameFillStyle,
    pub primary_color: [u8; 4],
    pub secondary_color: [u8; 4],
    pub gradient_angle_deg: f32,
    pub outer_stroke_px: f32,
    pub outer_stroke_color: [u8; 4],
    pub inner_stroke_px: f32,
    pub inner_stroke_color: [u8; 4],
    pub double_ring: bool,
    pub drop_shadow: bool,
}

impl Default for ProceduralFrameSpec {
    fn default() -> Self {
        Self::preset_gold_bevel()
    }
}

impl ProceduralFrameSpec {
    pub fn preset_gold_bevel() -> Self {
        Self {
            name: "Gold_Bevel_Ring".to_string(),
            shape: FrameShape::Circle,
            size: 512,
            ring_thickness: 0.13,
            corner_radius: 0.22,
            fill_style: FrameFillStyle::MetallicBevel,
            primary_color: [228, 184, 72, 255],
            secondary_color: [115, 72, 18, 255],
            gradient_angle_deg: 35.0,
            outer_stroke_px: 3.0,
            outer_stroke_color: [38, 22, 8, 255],
            inner_stroke_px: 2.5,
            inner_stroke_color: [54, 32, 10, 255],
            double_ring: true,
            drop_shadow: true,
        }
    }

    pub fn preset_arcane_neon() -> Self {
        Self {
            name: "Arcane_Neon_Cyan".to_string(),
            shape: FrameShape::Circle,
            size: 512,
            ring_thickness: 0.10,
            corner_radius: 0.22,
            fill_style: FrameFillStyle::NeonGlow,
            primary_color: [60, 238, 255, 255],
            secondary_color: [68, 72, 255, 255],
            gradient_angle_deg: 45.0,
            outer_stroke_px: 1.5,
            outer_stroke_color: [16, 48, 72, 255],
            inner_stroke_px: 1.5,
            inner_stroke_color: [210, 252, 255, 255],
            double_ring: false,
            drop_shadow: false,
        }
    }

    pub fn preset_blood_iron_hex() -> Self {
        Self {
            name: "Blood_Iron_Hex".to_string(),
            shape: FrameShape::Hexagon,
            size: 512,
            ring_thickness: 0.13,
            corner_radius: 0.18,
            fill_style: FrameFillStyle::MetallicBevel,
            primary_color: [188, 42, 46, 255],
            secondary_color: [52, 14, 18, 255],
            gradient_angle_deg: 120.0,
            outer_stroke_px: 3.5,
            outer_stroke_color: [22, 10, 12, 255],
            inner_stroke_px: 2.5,
            inner_stroke_color: [235, 195, 110, 255],
            double_ring: true,
            drop_shadow: true,
        }
    }

    pub fn preset_emerald_shield() -> Self {
        Self {
            name: "Emerald_Heater_Shield".to_string(),
            shape: FrameShape::Shield,
            size: 512,
            ring_thickness: 0.12,
            corner_radius: 0.20,
            fill_style: FrameFillStyle::LinearGradient,
            primary_color: [44, 192, 116, 255],
            secondary_color: [18, 78, 56, 255],
            gradient_angle_deg: 90.0,
            outer_stroke_px: 3.5,
            outer_stroke_color: [12, 34, 24, 255],
            inner_stroke_px: 2.5,
            inner_stroke_color: [228, 206, 122, 255],
            double_ring: true,
            drop_shadow: true,
        }
    }

    pub fn preset_obsidian_square() -> Self {
        Self {
            name: "Obsidian_Rounded_Square".to_string(),
            shape: FrameShape::RoundedSquare,
            size: 512,
            ring_thickness: 0.12,
            corner_radius: 0.24,
            fill_style: FrameFillStyle::MetallicBevel,
            primary_color: [96, 106, 124, 255],
            secondary_color: [24, 28, 36, 255],
            gradient_angle_deg: 40.0,
            outer_stroke_px: 3.0,
            outer_stroke_color: [10, 12, 16, 255],
            inner_stroke_px: 2.0,
            inner_stroke_color: [198, 212, 232, 255],
            double_ring: true,
            drop_shadow: true,
        }
    }

    pub fn preset_scifi_octagon() -> Self {
        Self {
            name: "SciFi_Holo_Octagon".to_string(),
            shape: FrameShape::Octagon,
            size: 512,
            ring_thickness: 0.11,
            corner_radius: 0.20,
            fill_style: FrameFillStyle::NeonGlow,
            primary_color: [255, 132, 36, 255],
            secondary_color: [220, 42, 92, 255],
            gradient_angle_deg: 30.0,
            outer_stroke_px: 2.0,
            outer_stroke_color: [40, 14, 10, 255],
            inner_stroke_px: 2.0,
            inner_stroke_color: [255, 224, 165, 255],
            double_ring: true,
            drop_shadow: false,
        }
    }

    pub fn all_presets() -> Vec<(&'static str, Self)> {
        vec![
            ("Gold Bevel", Self::preset_gold_bevel()),
            ("Arcane Neon", Self::preset_arcane_neon()),
            ("Blood Hex", Self::preset_blood_iron_hex()),
            ("Emerald Shield", Self::preset_emerald_shield()),
            ("Obsidian Sq", Self::preset_obsidian_square()),
            ("Holo Octagon", Self::preset_scifi_octagon()),
        ]
    }

    /// Sanitize all numeric fields against NaN/Infinity/out-of-range values.
    pub fn sanitize(&mut self) {
        self.size = self.size.clamp(64, 2048);
        self.ring_thickness = if self.ring_thickness.is_finite() {
            self.ring_thickness.clamp(0.03, 0.35)
        } else {
            0.12
        };
        self.corner_radius = if self.corner_radius.is_finite() {
            self.corner_radius.clamp(0.02, 0.48)
        } else {
            0.22
        };
        self.gradient_angle_deg = if self.gradient_angle_deg.is_finite() {
            self.gradient_angle_deg.rem_euclid(360.0)
        } else {
            35.0
        };
        self.outer_stroke_px = if self.outer_stroke_px.is_finite() {
            self.outer_stroke_px.clamp(0.0, 48.0)
        } else {
            2.0
        };
        self.inner_stroke_px = if self.inner_stroke_px.is_finite() {
            self.inner_stroke_px.clamp(0.0, 48.0)
        } else {
            2.0
        };
    }
}

fn polygon_normals_6() -> &'static [(f32, f32); 6] {
    static N: std::sync::OnceLock<[(f32, f32); 6]> = std::sync::OnceLock::new();
    N.get_or_init(|| {
        let step = std::f32::consts::TAU / 6.0;
        std::array::from_fn(|i| {
            let a = i as f32 * step;
            (a.cos(), a.sin())
        })
    })
}

fn polygon_normals_8() -> &'static [(f32, f32); 8] {
    static N: std::sync::OnceLock<[(f32, f32); 8]> = std::sync::OnceLock::new();
    N.get_or_init(|| {
        let step = std::f32::consts::TAU / 8.0;
        std::array::from_fn(|i| {
            let a = std::f32::consts::FRAC_PI_8 + i as f32 * step;
            (a.cos(), a.sin())
        })
    })
}

/// Signed distance to unit-scale shape (`0` on boundary, `< 0` inside, `> 0` outside),
/// where `(px, py)` are normalized in `[-1.0, 1.0]` with outer half-extent `radius`.
fn shape_sdf(shape: FrameShape, px: f32, py: f32, radius: f32, corner_radius: f32) -> f32 {
    match shape {
        FrameShape::Circle => (px * px + py * py).sqrt() - radius,
        FrameShape::RoundedSquare => {
            let cr = (corner_radius.clamp(0.02, 0.48)) * radius;
            let bx = radius - cr;
            let by = radius - cr;
            let qx = px.abs() - bx;
            let qy = py.abs() - by;
            let out_len = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
            out_len + qx.max(qy).min(0.0) - cr
        }
        FrameShape::Hexagon => {
            // Regular 6-gon inradius = circumradius * cos(pi/6) so all 6 tips stay cleanly inside `radius`.
            let inradius = radius * std::f32::consts::FRAC_PI_6.cos();
            let mut max_d = f32::NEG_INFINITY;
            for &(nx, ny) in polygon_normals_6() {
                let d = px * nx + py * ny - inradius;
                if d > max_d {
                    max_d = d;
                }
            }
            max_d
        }
        FrameShape::Octagon => {
            // Regular 8-gon inradius = circumradius * cos(pi/8) so all 8 vertices stay cleanly inside `radius`.
            let inradius = radius * std::f32::consts::FRAC_PI_8.cos();
            let mut max_d = f32::NEG_INFINITY;
            for &(nx, ny) in polygon_normals_8() {
                let d = px * nx + py * ny - inradius;
                if d > max_d {
                    max_d = d;
                }
            }
            max_d
        }
        FrameShape::Diamond => {
            // Exact L1 rotated square SDF with vertices at (±radius, 0) and (0, ±radius).
            let d = (px.abs() + py.abs()) * std::f32::consts::FRAC_1_SQRT_2;
            d - radius * std::f32::consts::FRAC_1_SQRT_2
        }
        FrameShape::Shield => shield_sdf(px, py, radius),
    }
}

/// Smooth heater-shield SDF (flat/gently arched top, tapered curved sides meeting at lower point).
fn shield_sdf(px: f32, py: f32, radius: f32) -> f32 {
    let x = px.abs() / radius;
    let y = py / radius; // -1 at top, +1 at bottom

    // Top edge at y = -0.88 with gentle upward arch
    let top_y = -0.86 - 0.06 * (1.0 - (x * 1.15).min(1.0).powi(2));
    let d_top = top_y - y;

    // Side profile width w(y): nearly straight upper third, tapering smoothly to a point at y = +0.96
    let t = ((y + 0.86) / 1.82).clamp(0.0, 1.0);
    let half_w = if t < 0.30 {
        0.84
    } else {
        let u = (t - 0.30) / 0.70;
        0.84 * (1.0 - u.powf(1.85)).max(0.0)
    };
    let d_side = (x - half_w) * 0.88;
    let d_bottom = y - 0.96;

    d_top.max(d_side).max(d_bottom) * radius
}

/// Renders a `ProceduralFrameSpec` into a ready-to-use `LoadedOverlay`.
pub fn generate_procedural_overlay(spec: &ProceduralFrameSpec) -> LoadedOverlay {
    let mut clean_spec = spec.clone();
    clean_spec.sanitize();
    let spec = &clean_spec;
    let size = spec.size;
    let half = size as f32 * 0.5;
    let pad = if spec.drop_shadow || spec.fill_style == FrameFillStyle::NeonGlow {
        0.10
    } else {
        0.04
    };
    let outer_r = 1.0 - pad;
    let thickness = spec.ring_thickness;
    let inner_r = (outer_r - thickness).max(0.15);
    let px_norm = 1.0 / half;
    let size_scale = size as f32 / 512.0;

    let angle = spec.gradient_angle_deg.to_radians();
    let gx_dir = angle.cos();
    let gy_dir = angle.sin();
    // Rotate metallic bevel light vector by gradient_angle_deg so the slider visibly steers highlights!
    let base_lx = -0.58f32;
    let base_ly = -0.81f32;
    let light_x = base_lx * gx_dir - base_ly * gy_dir;
    let light_y = base_lx * gy_dir + base_ly * gx_dir;

    let mut frame = RgbaImage::from_pixel(size, size, Rgba([0, 0, 0, 0]));
    let mut mask_alpha = GrayImage::from_pixel(size, size, Luma([0u8]));

    let outer_stroke = (spec.outer_stroke_px * size_scale * px_norm).min(thickness * 0.45);
    let inner_stroke = (spec.inner_stroke_px * size_scale * px_norm).min(thickness * 0.45);
    let aa = 1.35 * px_norm;

    // Mask interior cut line sits halfway through the ring so portraits sit tucked right under the border.
    let mask_r = inner_r + thickness * 0.32;

    for y in 0..size {
        let py = (y as f32 + 0.5 - half) / half;
        for x in 0..size {
            let px = (x as f32 + 0.5 - half) / half;

            let d_outer = shape_sdf(spec.shape, px, py, outer_r, spec.corner_radius);
            let d_inner = shape_sdf(spec.shape, px, py, inner_r, spec.corner_radius);
            let d_mask = shape_sdf(spec.shape, px, py, mask_r, spec.corner_radius);

            // TokenTool PSD mask polarity: 255 = cut out (outside frame), 0 = keep interior portrait.
            let m_t = smoothstep(-aa, aa, d_mask);
            mask_alpha.put_pixel(x, y, Luma([(m_t * 255.0).round() as u8]));

            // Ring coverage: inside outer boundary AND outside inner boundary
            let cov_outer = 1.0 - smoothstep(-aa, aa, d_outer);
            let cov_inner = smoothstep(-aa, aa, d_inner);
            let ring_cov = (cov_outer * cov_inner).clamp(0.0, 1.0);

            if ring_cov <= 0.001 {
                continue;
            }

            // Normalized radial position across ring: 0 = inner edge, 1 = outer edge
            let ring_t = ((d_inner) / (d_inner - d_outer).max(1e-4)).clamp(0.0, 1.0);

            // Base fill color (interpolating alpha as well as RGB)
            let grad_lin = (((px * gx_dir + py * gy_dir) * 0.5) + 0.5).clamp(0.0, 1.0);
            let mut fill_a = spec.primary_color[3] as f32 / 255.0;
            let mut rgb = match spec.fill_style {
                FrameFillStyle::Solid => [
                    spec.primary_color[0] as f32,
                    spec.primary_color[1] as f32,
                    spec.primary_color[2] as f32,
                ],
                FrameFillStyle::LinearGradient => {
                    let c = lerp_rgba(spec.primary_color, spec.secondary_color, grad_lin);
                    fill_a = c[3] / 255.0;
                    [c[0], c[1], c[2]]
                }
                FrameFillStyle::RadialGradient => {
                    let c = lerp_rgba(spec.primary_color, spec.secondary_color, ring_t);
                    fill_a = c[3] / 255.0;
                    [c[0], c[1], c[2]]
                }
                FrameFillStyle::MetallicBevel => {
                    // Finite-difference surface normal for directional metallic bevel highlight
                    let eps = px_norm * 1.5;
                    let d_dx = shape_sdf(spec.shape, px + eps, py, outer_r, spec.corner_radius)
                        - shape_sdf(spec.shape, px - eps, py, outer_r, spec.corner_radius);
                    let d_dy = shape_sdf(spec.shape, px, py + eps, outer_r, spec.corner_radius)
                        - shape_sdf(spec.shape, px, py - eps, outer_r, spec.corner_radius);
                    let nlen = (d_dx * d_dx + d_dy * d_dy).sqrt().max(1e-4);
                    let nx = d_dx / nlen;
                    let ny = d_dy / nlen;

                    // Cross-section dome curvature across ring thickness
                    let slope = (ring_t - 0.5) * 2.0; // -1 inner bevel -> 0 ridge -> +1 outer bevel
                    let directional = (nx * light_x + ny * light_y) * slope;
                    let ridge = 1.0 - (ring_t - 0.45).abs() * 2.0;
                    let base = lerp_rgba(spec.primary_color, spec.secondary_color, (grad_lin * 0.65 + (1.0 - ridge.max(0.0)) * 0.35).clamp(0.0, 1.0));
                    fill_a = base[3] / 255.0;
                    let spec_hi = (directional * 0.55 + ridge.max(0.0) * 0.35).clamp(-0.45, 0.75);
                    if spec_hi >= 0.0 {
                        [
                            base[0] + (255.0 - base[0]) * spec_hi * 0.78,
                            base[1] + (255.0 - base[1]) * spec_hi * 0.78,
                            base[2] + (255.0 - base[2]) * spec_hi * 0.78,
                        ]
                    } else {
                        let dim = 1.0 + spec_hi * 0.85;
                        [base[0] * dim, base[1] * dim, base[2] * dim]
                    }
                }
                FrameFillStyle::NeonGlow => {
                    let core = (1.0 - (ring_t - 0.5).abs() * 2.0).clamp(0.0, 1.0).powf(1.6);
                    let base = lerp_rgba(spec.primary_color, spec.secondary_color, grad_lin);
                    fill_a = base[3] / 255.0;
                    [
                        base[0] + (255.0 - base[0]) * core * 0.72,
                        base[1] + (255.0 - base[1]) * core * 0.72,
                        base[2] + (255.0 - base[2]) * core * 0.72,
                    ]
                }
            };

            // Optional decorative double pinstripe ring
            if spec.double_ring {
                let pin_dist = (ring_t - 0.25).abs().min((ring_t - 0.75).abs());
                let pin_w = 0.065;
                if pin_dist < pin_w {
                    let pin_t = 1.0 - (pin_dist / pin_w);
                    for ch in &mut rgb {
                        *ch = *ch * (1.0 - 0.38 * pin_t) + 255.0 * 0.16 * pin_t;
                    }
                }
            }

            // Inner & outer anti-aliased strokes
            if outer_stroke > 0.0 && d_outer > -outer_stroke {
                let st = smoothstep(-outer_stroke - aa, -outer_stroke + aa, d_outer);
                let sa = (spec.outer_stroke_color[3] as f32 / 255.0) * st;
                for (ch, &sc) in rgb.iter_mut().zip(&spec.outer_stroke_color[..3]) {
                    *ch = *ch * (1.0 - sa) + sc as f32 * sa;
                }
            }
            if inner_stroke > 0.0 && d_inner < inner_stroke {
                let st = 1.0 - smoothstep(inner_stroke - aa, inner_stroke + aa, d_inner);
                let sa = (spec.inner_stroke_color[3] as f32 / 255.0) * st;
                for c in 0..3 {
                    rgb[c] = rgb[c] * (1.0 - sa) + spec.inner_stroke_color[c] as f32 * sa;
                }
            }

            let a = (ring_cov * fill_a * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
            frame.put_pixel(
                x,
                y,
                Rgba([
                    rgb[0].round().clamp(0.0, 255.0) as u8,
                    rgb[1].round().clamp(0.0, 255.0) as u8,
                    rgb[2].round().clamp(0.0, 255.0) as u8,
                    a,
                ]),
            );
        }
    }

    // Allow combining NeonGlow halo AND drop shadow sequentially!
    let mut final_frame = if spec.drop_shadow {
        let mut shadow_src = RgbaImage::from_pixel(size, size, Rgba([0, 0, 0, 0]));
        let offset = (size as f32 * 0.012).round() as i32;
        for y in 0..size {
            for x in 0..size {
                let a = frame.get_pixel(x, y)[3];
                if a == 0 {
                    continue;
                }
                let nx = x as i32 + offset;
                let ny = y as i32 + offset;
                if nx >= 0 && ny >= 0 && (nx as u32) < size && (ny as u32) < size {
                    shadow_src.put_pixel(
                        nx as u32,
                        ny as u32,
                        Rgba([0, 0, 0, (a as f32 * 0.52).round() as u8]),
                    );
                }
            }
        }
        let sigma = (size as f32 * 0.014).max(1.5);
        gaussian_blur_rgba(&shadow_src, sigma)
    } else {
        RgbaImage::from_pixel(size, size, Rgba([0, 0, 0, 0]))
    };

    if spec.fill_style == FrameFillStyle::NeonGlow {
        let mut glow_src = RgbaImage::from_pixel(size, size, Rgba([0, 0, 0, 0]));
        for (px, dst) in frame.pixels().zip(glow_src.pixels_mut()) {
            if px[3] > 0 {
                *dst = Rgba([
                    spec.primary_color[0],
                    spec.primary_color[1],
                    spec.primary_color[2],
                    px[3],
                ]);
            }
        }
        let sigma = (size as f32 * 0.022).max(2.0);
        let blurred = gaussian_blur_rgba(&glow_src, sigma);
        composite_over(&mut final_frame, &blurred);
    }

    if spec.drop_shadow || spec.fill_style == FrameFillStyle::NeonGlow {
        composite_over(&mut final_frame, &frame);
    } else {
        final_frame = frame;
    }

    LoadedOverlay {
        overlay_rgba: final_frame,
        mask_alpha,
        source_format: OverlaySourceFormat::Psd,
        native_width: size,
        native_height: size,
        name: spec.name.clone(),
        file_type_label: "Procedural Frame".to_string(),
    }
}

/// Encodes a real 2-layer TokenTool-compatible 8-bit RGBA `.psd` buffer using PackBits RLE compression:
/// - Layer 0 (`Mask`): opaque magenta outside frame, transparent inside interior (`mask_alpha`).
/// - Layer 1 (`Overlay`): full RGBA border artwork.
pub fn encode_tokentool_psd_bytes(overlay: &LoadedOverlay) -> Vec<u8> {
    let w = overlay.native_width;
    let h = overlay.native_height;

    // Build Layer 0 (Mask): alpha = mask_alpha, RGB = magenta (255, 0, 255) where masked
    let mut mask_layer = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));
    for y in 0..h {
        for x in 0..w {
            let ma = overlay.mask_alpha.get_pixel(x, y)[0];
            if ma > 0 {
                mask_layer.put_pixel(x, y, Rgba([255, 0, 255, ma]));
            }
        }
    }

    let layers: [(&str, &RgbaImage); 2] = [("Mask", &mask_layer), ("Overlay", &overlay.overlay_rgba)];

    // Encode each layer's 4 channels (-1 = A, 0 = R, 1 = G, 2 = B) with PackBits RLE (compression = 1)
    let mut encoded_layers: Vec<Vec<(i16, Vec<u8>)>> = Vec::with_capacity(2);
    for (_, img) in &layers {
        let mut chs = Vec::with_capacity(4);
        for (cid, ch_idx) in [(-1i16, 3usize), (0i16, 0usize), (1i16, 1usize), (2i16, 2usize)] {
            let data = encode_psd_channel_packbits(img, ch_idx);
            chs.push((cid, data));
        }
        encoded_layers.push(chs);
    }

    // Assemble Layer Info block
    let mut layer_info = Vec::new();
    // Layer count (negative indicates first alpha channel contains transparency data for merged result)
    layer_info.extend_from_slice(&(-2i16).to_be_bytes());

    for (idx, (name, _)) in layers.iter().enumerate() {
        // top, left, bottom, right
        layer_info.extend_from_slice(&0i32.to_be_bytes());
        layer_info.extend_from_slice(&0i32.to_be_bytes());
        layer_info.extend_from_slice(&(h as i32).to_be_bytes());
        layer_info.extend_from_slice(&(w as i32).to_be_bytes());
        // num channels = 4
        layer_info.extend_from_slice(&4u16.to_be_bytes());
        for (cid, cdata) in &encoded_layers[idx] {
            layer_info.extend_from_slice(&cid.to_be_bytes());
            layer_info.extend_from_slice(&(cdata.len() as u32).to_be_bytes());
        }
        // Blend mode signature + 'norm'
        layer_info.extend_from_slice(b"8BIMnorm");
        // opacity (255), clipping (0), flags (0), filler (0)
        layer_info.extend_from_slice(&[255u8, 0, 0, 0]);

        // Extra data: mask_len(4)=0 + blending_ranges_len(4)=0 + Pascal layer name padded to multiple of 4
        let mut extra = Vec::new();
        extra.extend_from_slice(&0u32.to_be_bytes());
        extra.extend_from_slice(&0u32.to_be_bytes());
        let nb = name.as_bytes();
        let nlen = nb.len().min(255);
        extra.push(nlen as u8);
        extra.extend_from_slice(&nb[..nlen]);
        while (1 + nlen + (extra.len() - 8 - 1 - nlen)) % 4 != 0 {
            extra.push(0);
        }
        layer_info.extend_from_slice(&(extra.len() as u32).to_be_bytes());
        layer_info.extend_from_slice(&extra);
    }

    // Append channel image data for all layers
    for chs in &encoded_layers {
        for (_, cdata) in chs {
            layer_info.extend_from_slice(cdata);
        }
    }
    if layer_info.len() % 2 != 0 {
        layer_info.push(0);
    }

    // Layer and Mask Information section
    let mut layer_mask_section = Vec::new();
    layer_mask_section.extend_from_slice(&(layer_info.len() as u32).to_be_bytes());
    layer_mask_section.extend_from_slice(&layer_info);
    // Global layer mask info length = 0
    layer_mask_section.extend_from_slice(&0u32.to_be_bytes());

    // Final PSD buffer
    let mut out = Vec::with_capacity(26 + 12 + layer_mask_section.len() + 1024);
    // 1. File Header (26 bytes)
    out.extend_from_slice(b"8BPS");
    out.extend_from_slice(&1u16.to_be_bytes()); // version 1
    out.extend_from_slice(&[0u8; 6]); // reserved
    out.extend_from_slice(&4u16.to_be_bytes()); // channels (RGBA)
    out.extend_from_slice(&h.to_be_bytes());
    out.extend_from_slice(&w.to_be_bytes());
    out.extend_from_slice(&8u16.to_be_bytes()); // depth = 8 bit
    out.extend_from_slice(&3u16.to_be_bytes()); // color mode = RGB

    // 2. Color Mode Data Section (0)
    out.extend_from_slice(&0u32.to_be_bytes());
    // 3. Image Resources Section (0)
    out.extend_from_slice(&0u32.to_be_bytes());
    // 4. Layer and Mask Info Section
    out.extend_from_slice(&(layer_mask_section.len() as u32).to_be_bytes());
    out.extend_from_slice(&layer_mask_section);

    // 5. Merged Composite Image Data (PackBits RLE, R, G, B, A planes of overlay frame)
    out.extend_from_slice(&1u16.to_be_bytes()); // RLE compression
    let mut merged_rows: Vec<Vec<u8>> = Vec::with_capacity((h as usize) * 4);
    for ch_idx in [0usize, 1, 2, 3] {
        for y in 0..h {
            let mut row = Vec::with_capacity(w as usize);
            for x in 0..w {
                row.push(overlay.overlay_rgba.get_pixel(x, y)[ch_idx]);
            }
            merged_rows.push(packbits_encode_row(&row));
        }
    }
    for r in &merged_rows {
        out.extend_from_slice(&(r.len() as u16).to_be_bytes());
    }
    for r in &merged_rows {
        out.extend_from_slice(r);
    }

    out
}

/// Writes a 2-layer TokenTool-compatible `.psd` file to `path`.
pub fn write_tokentool_psd(overlay: &LoadedOverlay, path: &Path) -> std::io::Result<()> {
    let out = encode_tokentool_psd_bytes(overlay);
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let mut file = std::fs::File::create(path)?;
    file.write_all(&out)?;
    Ok(())
}

fn encode_psd_channel_packbits(img: &RgbaImage, ch_idx: usize) -> Vec<u8> {
    let w = img.width();
    let h = img.height();
    let mut rows = Vec::with_capacity(h as usize);
    let mut total_body = 0usize;
    for y in 0..h {
        let mut row = Vec::with_capacity(w as usize);
        for x in 0..w {
            row.push(img.get_pixel(x, y)[ch_idx]);
        }
        let enc = packbits_encode_row(&row);
        total_body += enc.len();
        rows.push(enc);
    }
    let mut out = Vec::with_capacity(2 + (h as usize) * 2 + total_body);
    out.extend_from_slice(&1u16.to_be_bytes()); // compression = PackBits RLE
    for r in &rows {
        out.extend_from_slice(&(r.len() as u16).to_be_bytes());
    }
    for r in &rows {
        out.extend_from_slice(r);
    }
    out
}

fn packbits_encode_row(row: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(row.len());
    let mut i = 0;
    let n = row.len();
    while i < n {
        // Count identical run
        let mut run = 1;
        while i + run < n && run < 128 && row[i + run] == row[i] {
            run += 1;
        }
        if run >= 3 {
            let hdr = (1i16 - run as i16) as i8 as u8;
            out.push(hdr);
            out.push(row[i]);
            i += run;
        } else {
            let start = i;
            i += 1;
            while i < n && (i - start) < 128 {
                if i + 2 < n && row[i] == row[i + 1] && row[i] == row[i + 2] {
                    break;
                }
                i += 1;
            }
            let lit = i - start;
            out.push((lit - 1) as u8);
            out.extend_from_slice(&row[start..i]);
        }
    }
    out
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn lerp_rgba(a: [u8; 4], b: [u8; 4], t: f32) -> [f32; 4] {
    [
        a[0] as f32 * (1.0 - t) + b[0] as f32 * t,
        a[1] as f32 * (1.0 - t) + b[1] as f32 * t,
        a[2] as f32 * (1.0 - t) + b[2] as f32 * t,
        a[3] as f32 * (1.0 - t) + b[3] as f32 * t,
    ]
}

fn composite_over(dst: &mut RgbaImage, src: &RgbaImage) {
    for (d, s) in dst.pixels_mut().zip(src.pixels()) {
        let sa = s[3] as f32 / 255.0;
        if sa <= 0.0 {
            continue;
        }
        let da = d[3] as f32 / 255.0;
        let out_a = sa + da * (1.0 - sa);
        if out_a <= 1e-6 {
            continue;
        }
        for c in 0..3 {
            let v = (s[c] as f32 * sa + d[c] as f32 * da * (1.0 - sa)) / out_a;
            d[c] = v.round().clamp(0.0, 255.0) as u8;
        }
        d[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
    }
}
