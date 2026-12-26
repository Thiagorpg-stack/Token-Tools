//! Pure-Rust seamless procedural VFX & motion pixel shaders for Animated Token Studio.
//!
//! Every effect is mathematically periodic over `phase ∈ [0.0, 1.0)` so frame `N-1` loops
//! seamlessly into frame `0` with zero visual pop, deterministic hashes, and zero external deps.

use crate::compositor::gaussian_blur_rgba;
use image::{Rgba, RgbaImage};
use std::f32::consts::{PI, TAU};

/// Double-beat cardiac envelope (`lub-dub`) periodic on `[0.0, 1.0)`.
#[inline]
pub(crate) fn heartbeat_envelope(t: f32) -> f32 {
    let wrap_dist = |a: f32, b: f32| -> f32 {
        let d = (a - b).abs();
        d.min(1.0 - d)
    };
    let d1 = wrap_dist(t, 0.14);
    let d2 = wrap_dist(t, 0.32);
    let lub = (-((d1 / 0.048).powi(2))).exp();
    let dub = 0.68 * (-((d2 / 0.052).powi(2))).exp();
    (lub + dub).clamp(0.0, 1.0)
}

/// Apply a subtle crimson/accent heartbeat rage pulse & scale punch over a composed token.
pub(crate) fn apply_heartbeat_rage(
    base: &RgbaImage,
    accent: [u8; 4],
    t: f32,
    intensity: f32,
) -> RgbaImage {
    let (w, h) = base.dimensions();
    if w < 8 || h < 8 {
        return base.clone();
    }
    let beat = heartbeat_envelope(t);
    let inten = intensity.clamp(0.1, 2.0);
    // Keep slight headroom at rest (`0.93`) and punch outward toward `1.0` on every beat!
    let scale = (0.93 + 0.068 * beat * inten.min(1.4)).clamp(0.85, 1.03);
    let mut out = resample_scaled_centered(base, scale, 0.0, 0.0, 1.0);

    if beat > 0.02 {
        let glow_strength = (beat * 0.42 * inten * (accent[3] as f32 / 255.0)).clamp(0.0, 0.72);
        let cx = w as f32 * 0.5;
        let cy = h as f32 * 0.5;
        let max_r = (w.min(h) as f32 * 0.5).max(1.0);
        for y in 0..h {
            let dy = (y as f32 + 0.5 - cy) / max_r;
            for x in 0..w {
                let px = out.get_pixel_mut(x, y);
                if px[3] < 8 {
                    continue;
                }
                let dx = (x as f32 + 0.5 - cx) / max_r;
                let r = (dx * dx + dy * dy).sqrt();
                // Rim-focused rage surge so the center portrait remains crisp
                let rim = ((r - 0.35) / 0.65).clamp(0.15, 1.0);
                let mix = (glow_strength * rim).clamp(0.0, 0.65);
                px[0] = lerp_u8(px[0], accent[0], mix);
                px[1] = lerp_u8(px[1], accent[1], mix);
                px[2] = lerp_u8(px[2], accent[2], mix);
            }
        }
    }
    out
}

/// Apply wispy horizontal ethereal ripple + breathing spectral opacity.
pub(crate) fn apply_ethereal_ghost(
    base: &RgbaImage,
    accent: [u8; 4],
    t: f32,
    intensity: f32,
) -> RgbaImage {
    let (w, h) = base.dimensions();
    if w < 8 || h < 8 {
        return base.clone();
    }
    let inten = intensity.clamp(0.1, 2.0);
    let phase = t * TAU;
    let alpha_wave = (0.76 + 0.22 * phase.cos() * inten.min(1.2)).clamp(0.38, 0.98);
    let amp_x = (w as f32 * 0.012 * inten).clamp(0.5, 8.0);
    let tint_mix = (0.14 + 0.10 * (0.5 - 0.5 * phase.cos())) * inten.min(1.3);

    let mut out = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));
    for y in 0..h {
        let yn = y as f32 / h as f32;
        let dx = (yn * TAU * 2.5 + phase).sin() * amp_x;
        let dy = (yn * TAU * 1.0 - phase).cos() * (amp_x * 0.35);
        for x in 0..w {
            let sx = x as f32 + dx;
            let sy = y as f32 + dy;
            let mut px = sample_bilinear(base, sx, sy);
            if px[3] > 0 {
                px[0] = lerp_u8(px[0], accent[0], tint_mix.clamp(0.0, 0.4));
                px[1] = lerp_u8(px[1], accent[1], tint_mix.clamp(0.0, 0.4));
                px[2] = lerp_u8(px[2], accent[2], tint_mix.clamp(0.0, 0.4));
                px[3] = ((px[3] as f32) * alpha_wave).round().clamp(0.0, 255.0) as u8;
                out.put_pixel(x, y, px);
            }
        }
    }
    out
}

/// Render 2 translucent orbiting clones behind a centered crisp token (Mirror Image).
pub(crate) fn apply_mirror_image(base: &RgbaImage, t: f32, intensity: f32) -> RgbaImage {
    let (w, h) = base.dimensions();
    if w < 8 || h < 8 {
        return base.clone();
    }
    let inten = intensity.clamp(0.1, 2.0);
    let angle = t * TAU;
    let scale = 0.84;
    let orbit_x = (w as f32 * 0.095 * inten).min(w as f32 * 0.14);
    let orbit_y = (h as f32 * 0.028 * inten).min(h as f32 * 0.05);
    let dx = angle.sin() * orbit_x;
    let dy = (angle * 2.0).sin() * orbit_y;
    let ghost_alpha = (0.44 * inten.clamp(0.4, 1.3)).clamp(0.2, 0.62);

    let clone_a = resample_scaled_centered(base, scale * 0.96, -dx, -dy, ghost_alpha);
    let clone_b = resample_scaled_centered(base, scale * 0.96, dx, dy, ghost_alpha);
    let main_tok = resample_scaled_centered(base, scale, 0.0, 0.0, 1.0);

    let mut out = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));
    // Subtle cyan/lavender spectral shift on clones to read crisply against the main token
    blend_layer_tinted(&mut out, &clone_a, [185, 225, 255], 0.22);
    blend_layer_tinted(&mut out, &clone_b, [220, 195, 255], 0.22);
    blend_layer_over(&mut out, &main_tok);
    out
}

/// Seamless procedural Fire Ring: toroidal periodic value noise licking upward around the token silhouette.
pub(crate) fn apply_fire_ring(
    base: &RgbaImage,
    accent: [u8; 4],
    t: f32,
    intensity: f32,
) -> RgbaImage {
    let (w, h) = base.dimensions();
    if w < 8 || h < 8 {
        return base.clone();
    }
    let inten = intensity.clamp(0.1, 2.0);
    let (scaled, pad) = inset_base_for_halo(base, 0.12);
    let (inner_w, inner_h) = scaled.dimensions();

    // Build token silhouette mask placed centered inside (w, h)
    let mut sil = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));
    for y in 0..inner_h {
        for x in 0..inner_w {
            let a = scaled.get_pixel(x, y)[3];
            if a > 16 {
                sil.put_pixel(x + pad, y + pad, Rgba([255, 255, 255, a]));
            }
        }
    }
    let blur_sigma = (pad as f32 * 0.72).clamp(2.0, 18.0);
    let halo = gaussian_blur_rgba(&sil, blur_sigma);

    // Derive flame heat palette from accent_color (default fire orange, or blue/green/purple arcane fire!)
    let core_col = [
        lerp_u8(accent[0], 255, 0.82),
        lerp_u8(accent[1], 255, 0.82),
        lerp_u8(accent[2], 240, 0.65),
    ];
    let mid_col = [accent[0], accent[1], accent[2]];
    let tip_col = [
        (accent[0] as f32 * 0.55) as u8,
        (accent[1] as f32 * 0.28) as u8,
        (accent[2] as f32 * 0.28) as u8,
    ];
    let a_mult = (accent[3] as f32 / 255.0).clamp(0.15, 1.0);

    let mut out = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));
    let inv_w = 1.0 / w as f32;
    let inv_h = 1.0 / h as f32;

    for y in 0..h {
        let v = y as f32 * inv_h;
        // Sample slightly below current pixel so flames stretch organically upward!
        let sample_y = (y + (pad / 3).max(1)).min(h - 1);
        for x in 0..w {
            let halo_a = halo.get_pixel(x, sample_y)[3] as f32 / 255.0;
            let halo_here = halo.get_pixel(x, y)[3] as f32 / 255.0;
            let field = halo_a.max(halo_here * 0.85);
            if field < 0.015 {
                continue;
            }
            let u = x as f32 * inv_w;
            // Exact integer Y periods matched to integer scroll speeds => mathematically seamless loop!
            let n1 = periodic_value_noise(u * 6.0, v * 3.0 + t * 3.0, 6, 3);
            let n2 = periodic_value_noise(u * 12.0 + 3.1, v * 6.0 + t * 6.0, 12, 6);
            let n3 = periodic_value_noise(u * 24.0 + 1.7, v * 12.0 + t * 12.0, 24, 12);
            let fbm = n1 * 0.55 + n2 * 0.30 + n3 * 0.15;

            // Boost flame licking around the silhouette perimeter
            let flame = ((field * 1.45 - 0.18 + (fbm - 0.42) * 0.85 * inten) * 1.35).clamp(0.0, 1.0);
            if flame < 0.04 {
                continue;
            }
            let (r, g, b) = if flame > 0.65 {
                let k = (flame - 0.65) / 0.35;
                (
                    lerp_u8(mid_col[0], core_col[0], k),
                    lerp_u8(mid_col[1], core_col[1], k),
                    lerp_u8(mid_col[2], core_col[2], k),
                )
            } else {
                let k = flame / 0.65;
                (
                    lerp_u8(tip_col[0], mid_col[0], k),
                    lerp_u8(tip_col[1], mid_col[1], k),
                    lerp_u8(tip_col[2], mid_col[2], k),
                )
            };
            let fa = (flame.powf(0.75) * a_mult * 255.0).round().clamp(0.0, 255.0) as u8;
            out.put_pixel(x, y, Rgba([r, g, b, fa]));
        }
    }

    // Composite crisp token over the flame bed
    composite_inset_token(&mut out, &scaled, pad);

    // Subtle additive inner rim fire tongues over the outer edge of the token
    for y in 0..inner_h {
        let dy = y + pad;
        let v = dy as f32 * inv_h;
        for x in 0..inner_w {
            let dx = x + pad;
            let tok_a = scaled.get_pixel(x, y)[3];
            if tok_a < 24 {
                continue;
            }
            // Only kiss pixels near the transparent rim (halo_here < 0.90)
            let halo_here = halo.get_pixel(dx, dy)[3] as f32 / 255.0;
            if halo_here > 0.88 {
                continue;
            }
            let edge_w = ((0.88 - halo_here) / 0.55).clamp(0.0, 1.0);
            let u = dx as f32 * inv_w;
            let n = periodic_value_noise(u * 12.0, v * 6.0 + t * 6.0, 12, 6);
            let lick = (edge_w * (n - 0.32).max(0.0) * 1.15 * inten * a_mult).clamp(0.0, 0.72);
            if lick > 0.02 {
                let dst = out.get_pixel_mut(dx, dy);
                dst[0] = (dst[0] as f32 + core_col[0] as f32 * lick).min(255.0) as u8;
                dst[1] = (dst[1] as f32 + mid_col[1] as f32 * lick).min(255.0) as u8;
                dst[2] = (dst[2] as f32 + mid_col[2] as f32 * lick).min(255.0) as u8;
            }
        }
    }
    out
}

/// Seamless rising embers / floating glowing particles (reverse = falling snow / ash / starlight).
pub(crate) fn apply_floating_embers(
    base: &RgbaImage,
    accent: [u8; 4],
    t: f32,
    intensity: f32,
) -> RgbaImage {
    let (w, h) = base.dimensions();
    if w < 8 || h < 8 {
        return base.clone();
    }
    let mut out = base.clone();
    let inten = intensity.clamp(0.1, 2.0);
    let a_mult = (accent[3] as f32 / 255.0).clamp(0.2, 1.0);
    let count = ((24.0 * inten.clamp(0.5, 1.6)).round() as u32).clamp(10, 42);
    let min_side = w.min(h) as f32;

    let hot_r = lerp_u8(accent[0], 255, 0.75);
    let hot_g = lerp_u8(accent[1], 255, 0.75);
    let hot_b = lerp_u8(accent[2], 255, 0.65);

    for idx in 0..count {
        let h1 = hash_u32(idx.wrapping_mul(73856093) ^ 0x9E37_79B9);
        let h2 = hash_u32(idx.wrapping_mul(19349663) ^ 0x85EB_CA6B);
        let h3 = hash_u32(idx.wrapping_mul(83492791) ^ 0xC2B2_AE35);

        let phase_off = (h1 & 0xFFFF) as f32 / 65536.0;
        let speed_mult = if (h1 >> 16) & 3 == 0 { 2.0 } else { 1.0 };
        let lt = (t * speed_mult + phase_off).rem_euclid(1.0);

        // Smooth fade-in and fade-out at both ends of lifetime => zero pop!
        let life_alpha = (lt * PI).sin().powf(0.75);
        if life_alpha < 0.02 {
            continue;
        }

        let base_x = 0.14 + 0.72 * ((h2 & 0xFFFF) as f32 / 65536.0);
        let sway_amp = 0.025 + 0.045 * (((h2 >> 16) & 0xFF) as f32 / 255.0);
        let sway_phase = (((h2 >> 24) & 0xFF) as f32 / 255.0) * TAU;
        let px = (base_x + (lt * TAU + sway_phase).sin() * sway_amp) * w as f32;
        let py = (0.90 - lt * 0.80) * h as f32;

        // Soft circular margin fade so embers never hard-clip at square corners
        let nx = (px / w as f32 - 0.5) * 2.0;
        let ny = (py / h as f32 - 0.5) * 2.0;
        let radial = (nx * nx + ny * ny).sqrt();
        let margin_fade = ((0.98 - radial) / 0.24).clamp(0.0, 1.0);
        if margin_fade <= 0.01 {
            continue;
        }

        let radius = (min_side * (0.010 + 0.014 * ((h3 & 0xFF) as f32 / 255.0)) * inten.clamp(0.7, 1.35))
            .clamp(1.6, 12.0);
        let brightness = (0.65 + 0.35 * (((h3 >> 8) & 0xFF) as f32 / 255.0))
            * life_alpha
            * margin_fade
            * a_mult;

        draw_glow_disc(
            &mut out,
            px,
            py,
            radius,
            [hot_r, hot_g, hot_b],
            [accent[0], accent[1], accent[2]],
            brightness,
        );
    }
    out
}

/// Procedural jagged electric arcs crackling around the token perimeter.
pub(crate) fn apply_lightning_arcs(
    base: &RgbaImage,
    accent: [u8; 4],
    t: f32,
    intensity: f32,
) -> RgbaImage {
    let (w, h) = base.dimensions();
    if w < 8 || h < 8 {
        return base.clone();
    }
    let inten = intensity.clamp(0.1, 2.0);
    let (scaled, pad) = inset_base_for_halo(base, 0.09);
    let mut out = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));
    composite_inset_token(&mut out, &scaled, pad);

    let (cx, cy, rx, ry) = estimate_token_ellipse(&out);
    let min_side = w.min(h) as f32;
    let a_mult = (accent[3] as f32 / 255.0).clamp(0.2, 1.0);
    let core_col = [
        lerp_u8(accent[0], 255, 0.85),
        lerp_u8(accent[1], 255, 0.88),
        lerp_u8(accent[2], 255, 0.92),
    ];

    // 8 crisp crackling states per loop (wraps cleanly from 7 -> 0)
    let step = ((t * 8.0).floor() as u32) % 8;
    let arc_count = ((4.0 + 2.0 * inten).round() as u32).clamp(3, 8);
    let core_w = (min_side * 0.0065).clamp(1.0, 2.6);
    let glow_w = (min_side * 0.024 * inten.clamp(0.6, 1.4)).clamp(3.0, 12.0);
    let jitter = (min_side * 0.055 * inten.clamp(0.5, 1.5)).clamp(3.0, 24.0);

    for arc_idx in 0..arc_count {
        let seed = hash_u32(step.wrapping_mul(2654435761) ^ arc_idx.wrapping_mul(40503));
        let start_ang = (arc_idx as f32 / arc_count as f32) * TAU
            + t * TAU
            + ((seed & 0xFF) as f32 / 255.0 - 0.5) * 0.55;
        let span = (0.45 + 0.55 * (((seed >> 8) & 0xFF) as f32 / 255.0)) * inten.clamp(0.7, 1.3);

        // Build 9 polyline vertices around the token rim with jagged radial displacement
        let segs = 8usize;
        let mut pts = Vec::with_capacity(segs + 1);
        for s in 0..=segs {
            let frac = s as f32 / segs as f32;
            let ang = start_ang + frac * span;
            let end_taper = (frac * PI).sin();
            let jh = hash_u32(seed ^ (s as u32).wrapping_mul(1597334677));
            let rand_signed = ((jh & 0xFFFF) as f32 / 32768.0) - 1.0;
            let rad_off = rand_signed * jitter * end_taper;
            let px = cx + ang.cos() * (rx + rad_off);
            let py = cy + ang.sin() * (ry + rad_off);
            pts.push((px, py));
        }

        let bolt_alpha = (0.72 + 0.28 * (((seed >> 16) & 0xFF) as f32 / 255.0)) * a_mult;
        for pair in pts.windows(2) {
            draw_glow_segment(
                &mut out,
                pair[0],
                pair[1],
                core_w,
                glow_w,
                core_col,
                [accent[0], accent[1], accent[2]],
                bolt_alpha,
            );
        }
    }
    out
}

/// Chilled frost mist halo + twinkling 6-pointed ice crystals around the token rim.
pub(crate) fn apply_frost_aura(
    base: &RgbaImage,
    accent: [u8; 4],
    t: f32,
    intensity: f32,
) -> RgbaImage {
    let (w, h) = base.dimensions();
    if w < 8 || h < 8 {
        return base.clone();
    }
    let inten = intensity.clamp(0.1, 2.0);
    let (scaled, pad) = inset_base_for_halo(base, 0.10);
    let (inner_w, inner_h) = scaled.dimensions();

    // Soft swirling frosty mist silhouette behind the token
    let mut sil = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));
    let a_mult = (accent[3] as f32 / 255.0).clamp(0.2, 1.0);
    let pulse = 0.62 + 0.38 * (t * TAU).sin();
    let mist_r = lerp_u8(accent[0], 225, 0.35);
    let mist_g = lerp_u8(accent[1], 245, 0.35);
    let mist_b = lerp_u8(accent[2], 255, 0.45);
    for y in 0..inner_h {
        for x in 0..inner_w {
            let a = scaled.get_pixel(x, y)[3];
            if a > 20 {
                let fa = ((a as f32) * a_mult * pulse * inten.clamp(0.5, 1.4))
                    .round()
                    .clamp(0.0, 255.0) as u8;
                sil.put_pixel(x + pad, y + pad, Rgba([mist_r, mist_g, mist_b, fa]));
            }
        }
    }
    let sigma = (pad as f32 * 0.95).clamp(2.0, 20.0);
    let mut out = gaussian_blur_rgba(&sil, sigma);
    composite_inset_token(&mut out, &scaled, pad);

    // Twinkling 6-point ice crystals around the rim
    let (cx, cy, rx, ry) = estimate_token_ellipse(&out);
    let min_side = w.min(h) as f32;
    let crystal_count = 14u32;
    for i in 0..crystal_count {
        let h1 = hash_u32(i.wrapping_mul(1103515245) ^ 0x517C_C1B7);
        let phase_off = (h1 & 0xFFFF) as f32 / 65536.0;
        let twinkle = (0.5 + 0.5 * ((t + phase_off) * TAU).sin()).powi(2);
        if twinkle < 0.08 {
            continue;
        }
        let ang = (i as f32 / crystal_count as f32) * TAU + (((h1 >> 16) & 0xFF) as f32 / 255.0 - 0.5) * 0.25;
        let rad_mul = 0.88 + 0.22 * (((h1 >> 24) & 0xFF) as f32 / 255.0);
        let px = cx + ang.cos() * rx * rad_mul;
        let py = cy + ang.sin() * ry * rad_mul;
        let arm = (min_side * (0.022 + 0.018 * twinkle) * inten.clamp(0.6, 1.4)).clamp(2.5, 14.0);
        let rot = t * PI * (if i % 2 == 0 { 1.0 } else { -1.0 }) + phase_off * TAU;
        let alpha = (twinkle * 0.92 * a_mult).clamp(0.0, 1.0);

        for k in 0..3 {
            let a = rot + k as f32 * (PI / 3.0);
            let p0 = (px - a.cos() * arm, py - a.sin() * arm);
            let p1 = (px + a.cos() * arm, py + a.sin() * arm);
            draw_glow_segment(
                &mut out,
                p0,
                p1,
                (min_side * 0.0045).clamp(0.9, 1.8),
                (min_side * 0.014).clamp(2.0, 6.0),
                [245, 252, 255],
                [accent[0], accent[1], accent[2]],
                alpha,
            );
        }
    }
    out
}

/// Counter-rotating concentric arcane rune circle & hexagram behind the token.
pub(crate) fn apply_arcane_runes(
    base: &RgbaImage,
    accent: [u8; 4],
    t: f32,
    intensity: f32,
) -> RgbaImage {
    let (w, h) = base.dimensions();
    if w < 16 || h < 16 {
        return base.clone();
    }
    let inten = intensity.clamp(0.1, 2.0);
    let (scaled, pad) = inset_base_for_halo(base, 0.14);
    let a_mult = (accent[3] as f32 / 255.0).clamp(0.2, 1.0);
    let pulse = 0.72 + 0.28 * (t * TAU).sin();
    let alpha = (pulse * a_mult * inten.clamp(0.5, 1.3)).clamp(0.2, 1.0);

    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    let min_side = w.min(h) as f32;
    let r_outer = min_side * 0.465;
    let r_inner = min_side * 0.395;
    let r_mid = (r_outer + r_inner) * 0.5;
    let core_w = (min_side * 0.0055).clamp(1.0, 2.2);
    let glow_w = (min_side * 0.018).clamp(2.5, 8.0);
    let core_col = [
        lerp_u8(accent[0], 255, 0.72),
        lerp_u8(accent[1], 255, 0.72),
        lerp_u8(accent[2], 255, 0.72),
    ];
    let glow_col = [accent[0], accent[1], accent[2]];

    let mut rune_layer = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));

    // 1. Two crisp concentric glowing rings
    let ring_segs = 64usize;
    for r in [r_outer, r_inner] {
        for s in 0..ring_segs {
            let a0 = (s as f32 / ring_segs as f32) * TAU;
            let a1 = ((s + 1) as f32 / ring_segs as f32) * TAU;
            draw_glow_segment(
                &mut rune_layer,
                (cx + a0.cos() * r, cy + a0.sin() * r),
                (cx + a1.cos() * r, cy + a1.sin() * r),
                core_w,
                glow_w,
                core_col,
                glow_col,
                alpha * 0.85,
            );
        }
    }

    // 2. Clockwise rotating runic glyphs/notches in the band between inner & outer rings
    let glyph_count = 12u32;
    let rot_cw = t * TAU;
    for g in 0..glyph_count {
        let ang = rot_cw + (g as f32 / glyph_count as f32) * TAU;
        let p_in = (cx + ang.cos() * (r_inner + 1.5), cy + ang.sin() * (r_inner + 1.5));
        let p_out = (cx + ang.cos() * (r_outer - 1.5), cy + ang.sin() * (r_outer - 1.5));
        draw_glow_segment(
            &mut rune_layer,
            p_in,
            p_out,
            core_w,
            glow_w * 0.8,
            core_col,
            glow_col,
            alpha,
        );
        // Add angled rune tick to give unmistakable arcane glyph silhouette
        let tang = ang + PI * 0.5;
        let mid_p = (cx + ang.cos() * r_mid, cy + ang.sin() * r_mid);
        let tick_len = (r_outer - r_inner) * 0.55;
        let tip = (
            mid_p.0 + tang.cos() * tick_len * (if g % 2 == 0 { 1.0 } else { -1.0 }),
            mid_p.1 + tang.sin() * tick_len * (if g % 2 == 0 { 1.0 } else { -1.0 }),
        );
        draw_glow_segment(
            &mut rune_layer,
            mid_p,
            tip,
            core_w * 0.9,
            glow_w * 0.7,
            core_col,
            glow_col,
            alpha * 0.9,
        );
    }

    // 3. Counter-rotating hexagram (two overlaid equilateral triangles) + glowing corner nodes
    let rot_ccw = -t * TAU;
    for tri in 0..2 {
        let base_off = rot_ccw + (tri as f32) * (PI / 3.0);
        let verts: [(f32, f32); 3] = std::array::from_fn(|k| {
            let a = base_off + (k as f32) * (TAU / 3.0);
            (cx + a.cos() * r_outer, cy + a.sin() * r_outer)
        });
        for k in 0..3 {
            draw_glow_segment(
                &mut rune_layer,
                verts[k],
                verts[(k + 1) % 3],
                core_w * 0.85,
                glow_w * 0.75,
                core_col,
                glow_col,
                alpha * 0.65,
            );
            draw_glow_disc(
                &mut rune_layer,
                verts[k].0,
                verts[k].1,
                (min_side * 0.015).clamp(2.0, 6.0),
                core_col,
                glow_col,
                alpha,
            );
        }
    }

    // Place crisp token centered on top of the arcane rune circle
    composite_inset_token(&mut rune_layer, &scaled, pad);
    rune_layer
}

/// Two staggered luminous shockwave rings expanding smoothly outward from the token rim.
pub(crate) fn apply_shockwave_ring(
    base: &RgbaImage,
    accent: [u8; 4],
    t: f32,
    intensity: f32,
) -> RgbaImage {
    let (w, h) = base.dimensions();
    if w < 16 || h < 16 {
        return base.clone();
    }
    let inten = intensity.clamp(0.1, 2.0);
    let (scaled, pad) = inset_base_for_halo(base, 0.13);
    let a_mult = (accent[3] as f32 / 255.0).clamp(0.2, 1.0);
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    let min_side = w.min(h) as f32;
    let r_start = min_side * 0.34;
    let r_end = min_side * 0.485;
    let core_col = [
        lerp_u8(accent[0], 255, 0.7),
        lerp_u8(accent[1], 255, 0.7),
        lerp_u8(accent[2], 255, 0.7),
    ];

    let mut out = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));
    let waves = [t, (t + 0.5).rem_euclid(1.0)];

    for y in 0..h {
        let dy = y as f32 + 0.5 - cy;
        for x in 0..w {
            let dx = x as f32 + 0.5 - cx;
            let dist = (dx * dx + dy * dy).sqrt();
            let mut best_ring = 0.0f32;
            for &p in &waves {
                let rad = r_start + (r_end - r_start) * p;
                let band = (min_side * (0.028 * (1.15 - 0.55 * p)) * inten.clamp(0.6, 1.5))
                    .clamp(2.0, 16.0);
                let delta = (dist - rad).abs();
                if delta < band {
                    let profile = (1.0 - delta / band).powi(2);
                    let fade = (p * PI).sin() * (1.0 - p * 0.45);
                    best_ring = best_ring.max(profile * fade);
                }
            }
            if best_ring > 0.01 {
                let s = (best_ring * a_mult * inten.clamp(0.6, 1.4)).clamp(0.0, 1.0);
                let k = (s * 0.85).clamp(0.0, 1.0);
                let r = lerp_u8(accent[0], core_col[0], k);
                let g = lerp_u8(accent[1], core_col[1], k);
                let b = lerp_u8(accent[2], core_col[2], k);
                let a = (s * 255.0).round().clamp(0.0, 255.0) as u8;
                out.put_pixel(x, y, Rgba([r, g, b, a]));
            }
        }
    }

    composite_inset_token(&mut out, &scaled, pad);
    out
}

/// Cyberpunk / sci-fi hologram glitch: chromatic RGB split, CRT scanlines, and periodic slice shifts.
pub(crate) fn apply_hologram_glitch(
    base: &RgbaImage,
    accent: [u8; 4],
    t: f32,
    intensity: f32,
) -> RgbaImage {
    let (w, h) = base.dimensions();
    if w < 8 || h < 8 {
        return base.clone();
    }
    let inten = intensity.clamp(0.1, 2.0);
    // Periodic glitch bursts centered near t=0.22 and t=0.72
    let wrap_dist = |a: f32, b: f32| -> f32 {
        let d = (a - b).abs();
        d.min(1.0 - d)
    };
    let b1 = (-((wrap_dist(t, 0.22) / 0.065).powi(2))).exp();
    let b2 = 0.85 * (-((wrap_dist(t, 0.72) / 0.055).powi(2))).exp();
    let burst = (b1 + b2).clamp(0.0, 1.0);

    let step = ((t * 16.0).floor() as u32) % 16;
    let chroma_dx = ((1.2 + 4.5 * burst) * inten * (w as f32 / 256.0)).clamp(1.0, 14.0);
    // Keep scanline scroll an exact multiple of 3 so CRT scanlines loop seamlessly at any height.
    let scan_cycles = ((h / 12).max(1) * 3) as f32;
    let scan_phase = (t * scan_cycles).floor() as i32;
    let a_mult = (accent[3] as f32 / 255.0).clamp(0.2, 1.0);

    // Pick 3 horizontal glitch slice bands active during bursts
    let mut bands = [(0u32, 0u32, 0.0f32); 3];
    for (idx, band) in bands.iter_mut().enumerate() {
        let bh = hash_u32(step.wrapping_mul(747796405) ^ (idx as u32).wrapping_mul(2891336453));
        let y0 = (((bh & 0xFFFF) as u64 * h as u64) >> 16) as u32;
        let height = ((h as f32 * (0.04 + 0.07 * (((bh >> 16) & 0xFF) as f32 / 255.0))) as u32)
            .clamp(2, h / 4);
        let dir = if (bh >> 24) & 1 == 0 { 1.0 } else { -1.0 };
        let shift = dir * burst * inten * (w as f32 * 0.045);
        *band = (y0, (y0 + height).min(h), shift);
    }

    let mut out = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));
    for y in 0..h {
        let mut row_shift = 0.0f32;
        for &(y0, y1, sh) in &bands {
            if y >= y0 && y < y1 {
                row_shift += sh;
            }
        }
        let scan_dim = if ((y as i32 + scan_phase).rem_euclid(3)) == 0 {
            1.0 - (0.16 * inten.min(1.4))
        } else {
            1.0
        };
        for x in 0..w {
            let sx = x as f32 + row_shift;
            let p_g = sample_bilinear(base, sx, y as f32);
            let p_r = sample_bilinear(base, sx - chroma_dx, y as f32);
            let p_b = sample_bilinear(base, sx + chroma_dx, y as f32);

            let max_a = p_g[3].max(((p_r[3] as f32) * 0.72) as u8).max(((p_b[3] as f32) * 0.72) as u8);
            if max_a < 4 {
                continue;
            }
            let r = (p_r[0] as f32 * scan_dim).clamp(0.0, 255.0) as u8;
            let g = (p_g[1] as f32 * scan_dim).clamp(0.0, 255.0) as u8;
            let b = (p_b[2] as f32 * scan_dim).clamp(0.0, 255.0) as u8;
            // Subtle holographic accent wash on scanlines/bursts
            let wash = ((0.06 + 0.14 * burst) * a_mult * inten.min(1.3)).clamp(0.0, 0.35);
            out.put_pixel(
                x,
                y,
                Rgba([
                    lerp_u8(r, accent[0], wash),
                    lerp_u8(g, accent[1], wash),
                    lerp_u8(b, accent[2], wash),
                    max_a,
                ]),
            );
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Internal Math & Drawing Helpers
// ---------------------------------------------------------------------------

#[inline]
fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    (a as f32 + (b as f32 - a as f32) * t.clamp(0.0, 1.0))
        .round()
        .clamp(0.0, 255.0) as u8
}

#[inline]
fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^= x >> 16;
    x
}

/// Tileable 2D value noise with independent integer periods `(period_x, period_y)`
/// (guarantees exact seamless loops across both axes).
fn periodic_value_noise(x: f32, y: f32, period_x: i32, period_y: i32) -> f32 {
    let px = period_x.max(1);
    let py = period_y.max(1);
    let xi = x.floor() as i32;
    let yi = y.floor() as i32;
    let xf = x - xi as f32;
    let yf = y - yi as f32;
    let u = xf * xf * (3.0 - 2.0 * xf);
    let v = yf * yf * (3.0 - 2.0 * yf);

    let grid = |gx: i32, gy: i32| -> f32 {
        let wx = gx.rem_euclid(px) as u32;
        let wy = gy.rem_euclid(py) as u32;
        let h = hash_u32(
            wx.wrapping_mul(374761393)
                ^ wy.wrapping_mul(668265263)
                ^ (px as u32).wrapping_mul(2246822519)
                ^ (py as u32),
        );
        (h & 0xFFFF) as f32 / 65535.0
    };

    let c00 = grid(xi, yi);
    let c10 = grid(xi + 1, yi);
    let c01 = grid(xi, yi + 1);
    let c11 = grid(xi + 1, yi + 1);
    let nx0 = c00 + (c10 - c00) * u;
    let nx1 = c01 + (c11 - c01) * u;
    nx0 + (nx1 - nx0) * v
}

fn inset_base_for_halo(base: &RgbaImage, frac: f32) -> (RgbaImage, u32) {
    let (w, h) = base.dimensions();
    let max_pad = (w.min(h) / 5).max(2);
    let pad = ((w.min(h) as f32) * frac)
        .ceil()
        .clamp(2.0, max_pad as f32) as u32;
    let inner_w = (w - pad * 2).max(1);
    let inner_h = (h - pad * 2).max(1);
    let scaled = image::imageops::resize(
        base,
        inner_w,
        inner_h,
        image::imageops::FilterType::CatmullRom,
    );
    (scaled, pad)
}

fn composite_inset_token(dst: &mut RgbaImage, scaled: &RgbaImage, pad: u32) {
    let (inner_w, inner_h) = scaled.dimensions();
    let (dw, dh) = dst.dimensions();
    for y in 0..inner_h {
        let dy = y + pad;
        if dy >= dh {
            continue;
        }
        for x in 0..inner_w {
            let dx = x + pad;
            if dx >= dw {
                continue;
            }
            let s = *scaled.get_pixel(x, y);
            let d = dst.get_pixel_mut(dx, dy);
            *d = blend_over(*d, s);
        }
    }
}

#[inline]
fn blend_over(d: Rgba<u8>, s: Rgba<u8>) -> Rgba<u8> {
    let sa = s[3] as f32 / 255.0;
    if sa >= 1.0 {
        return s;
    }
    if sa <= 0.0 {
        return d;
    }
    let da = d[3] as f32 / 255.0;
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 1e-6 {
        return Rgba([0, 0, 0, 0]);
    }
    let inv = 1.0 / out_a;
    Rgba([
        ((s[0] as f32 * sa + d[0] as f32 * da * (1.0 - sa)) * inv)
            .round()
            .clamp(0.0, 255.0) as u8,
        ((s[1] as f32 * sa + d[1] as f32 * da * (1.0 - sa)) * inv)
            .round()
            .clamp(0.0, 255.0) as u8,
        ((s[2] as f32 * sa + d[2] as f32 * da * (1.0 - sa)) * inv)
            .round()
            .clamp(0.0, 255.0) as u8,
        (out_a * 255.0).round().clamp(0.0, 255.0) as u8,
    ])
}

fn blend_layer_over(dst: &mut RgbaImage, src: &RgbaImage) {
    let (w, h) = dst.dimensions();
    for y in 0..h {
        for x in 0..w {
            let s = *src.get_pixel(x, y);
            if s[3] > 0 {
                let d = dst.get_pixel_mut(x, y);
                *d = blend_over(*d, s);
            }
        }
    }
}

fn blend_layer_tinted(dst: &mut RgbaImage, src: &RgbaImage, tint: [u8; 3], mix: f32) {
    let (w, h) = dst.dimensions();
    for y in 0..h {
        for x in 0..w {
            let mut s = *src.get_pixel(x, y);
            if s[3] > 0 {
                s[0] = lerp_u8(s[0], tint[0], mix);
                s[1] = lerp_u8(s[1], tint[1], mix);
                s[2] = lerp_u8(s[2], tint[2], mix);
                let d = dst.get_pixel_mut(x, y);
                *d = blend_over(*d, s);
            }
        }
    }
}

fn sample_bilinear(img: &RgbaImage, x: f32, y: f32) -> Rgba<u8> {
    let (w, h) = img.dimensions();
    if x < -0.5 || y < -0.5 || x > (w as f32 - 0.5) || y > (h as f32 - 0.5) {
        return Rgba([0, 0, 0, 0]);
    }
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;

    let get = |ix: i32, iy: i32| -> [f32; 4] {
        if ix < 0 || iy < 0 || ix >= w as i32 || iy >= h as i32 {
            [0.0; 4]
        } else {
            let p = img.get_pixel(ix as u32, iy as u32);
            let a = p[3] as f32 / 255.0;
            // Premultiplied interpolation prevents dark transparent edge bleeding!
            [p[0] as f32 * a, p[1] as f32 * a, p[2] as f32 * a, a]
        }
    };

    let c00 = get(x0, y0);
    let c10 = get(x0 + 1, y0);
    let c01 = get(x0, y0 + 1);
    let c11 = get(x0 + 1, y0 + 1);

    let mut acc = [0.0f32; 4];
    for k in 0..4 {
        let top = c00[k] + (c10[k] - c00[k]) * fx;
        let bot = c01[k] + (c11[k] - c01[k]) * fx;
        acc[k] = top + (bot - top) * fy;
    }
    let a = acc[3].clamp(0.0, 1.0);
    if a <= 1e-5 {
        return Rgba([0, 0, 0, 0]);
    }
    let inv_a = 1.0 / a;
    Rgba([
        (acc[0] * inv_a).round().clamp(0.0, 255.0) as u8,
        (acc[1] * inv_a).round().clamp(0.0, 255.0) as u8,
        (acc[2] * inv_a).round().clamp(0.0, 255.0) as u8,
        (a * 255.0).round().clamp(0.0, 255.0) as u8,
    ])
}

fn resample_scaled_centered(
    base: &RgbaImage,
    scale: f32,
    offset_x: f32,
    offset_y: f32,
    alpha_mult: f32,
) -> RgbaImage {
    let (w, h) = base.dimensions();
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    let inv_s = 1.0 / scale.max(0.05);
    let mut out = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));
    for y in 0..h {
        let sy = (y as f32 - cy - offset_y) * inv_s + cy;
        for x in 0..w {
            let sx = (x as f32 - cx - offset_x) * inv_s + cx;
            let mut px = sample_bilinear(base, sx, sy);
            if px[3] > 0 {
                if alpha_mult < 0.999 {
                    px[3] = ((px[3] as f32) * alpha_mult).round().clamp(0.0, 255.0) as u8;
                }
                out.put_pixel(x, y, px);
            }
        }
    }
    out
}

fn estimate_token_ellipse(img: &RgbaImage) -> (f32, f32, f32, f32) {
    let (w, h) = img.dimensions();
    let mut min_x = w;
    let mut max_x = 0u32;
    let mut min_y = h;
    let mut max_y = 0u32;
    for y in 0..h {
        for x in 0..w {
            if img.get_pixel(x, y)[3] > 40 {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }
    }
    if min_x >= max_x || min_y >= max_y {
        return (w as f32 * 0.5, h as f32 * 0.5, w as f32 * 0.4, h as f32 * 0.4);
    }
    let cx = (min_x + max_x) as f32 * 0.5;
    let cy = (min_y + max_y) as f32 * 0.5;
    let rx = ((max_x - min_x) as f32 * 0.48).max(4.0);
    let ry = ((max_y - min_y) as f32 * 0.48).max(4.0);
    (cx, cy, rx, ry)
}

/// Additive/luminous radial particle disc (bright core + soft colored halo).
fn draw_glow_disc(
    img: &mut RgbaImage,
    cx: f32,
    cy: f32,
    radius: f32,
    core: [u8; 3],
    glow: [u8; 3],
    strength: f32,
) {
    let (w, h) = img.dimensions();
    if w == 0
        || h == 0
        || !cx.is_finite()
        || !cy.is_finite()
        || !radius.is_finite()
        || cx + radius < 0.0
        || cy + radius < 0.0
        || cx - radius >= w as f32
        || cy - radius >= h as f32
    {
        return;
    }
    let x0 = (cx - radius).floor().max(0.0) as u32;
    let y0 = (cy - radius).floor().max(0.0) as u32;
    let x1 = (cx + radius).ceil().min((w - 1) as f32) as u32;
    let y1 = (cy + radius).ceil().min((h - 1) as f32) as u32;
    let inv_r = 1.0 / radius.max(0.5);

    for y in y0..=y1 {
        let dy = y as f32 + 0.5 - cy;
        for x in x0..=x1 {
            let dx = x as f32 + 0.5 - cx;
            let d = (dx * dx + dy * dy).sqrt() * inv_r;
            if d >= 1.0 {
                continue;
            }
            let halo = (1.0 - d).powi(2) * strength;
            let hot = (1.0 - (d * 2.2).min(1.0)).powi(2) * strength;
            let sr = lerp_u8(glow[0], core[0], (hot / halo.max(1e-4)).clamp(0.0, 1.0));
            let sg = lerp_u8(glow[1], core[1], (hot / halo.max(1e-4)).clamp(0.0, 1.0));
            let sb = lerp_u8(glow[2], core[2], (hot / halo.max(1e-4)).clamp(0.0, 1.0));
            blend_luminous_pixel(img.get_pixel_mut(x, y), [sr, sg, sb], halo);
        }
    }
}

/// Anti-aliased glowing line segment (white-hot core + soft colored bloom).
#[allow(clippy::too_many_arguments)]
fn draw_glow_segment(
    img: &mut RgbaImage,
    p0: (f32, f32),
    p1: (f32, f32),
    core_w: f32,
    glow_w: f32,
    core: [u8; 3],
    glow: [u8; 3],
    alpha: f32,
) {
    let (w, h) = img.dimensions();
    let pad = glow_w.ceil();
    if w == 0
        || h == 0
        || !p0.0.is_finite()
        || !p0.1.is_finite()
        || !p1.0.is_finite()
        || !p1.1.is_finite()
        || p0.0.max(p1.0) + pad < 0.0
        || p0.1.max(p1.1) + pad < 0.0
        || p0.0.min(p1.0) - pad >= w as f32
        || p0.1.min(p1.1) - pad >= h as f32
    {
        return;
    }
    let min_x = (p0.0.min(p1.0) - pad).floor().max(0.0) as u32;
    let max_x = (p0.0.max(p1.0) + pad).ceil().min((w - 1) as f32) as u32;
    let min_y = (p0.1.min(p1.1) - pad).floor().max(0.0) as u32;
    let max_y = (p0.1.max(p1.1) + pad).ceil().min((h - 1) as f32) as u32;

    let vx = p1.0 - p0.0;
    let vy = p1.1 - p0.1;
    let len_sq = (vx * vx + vy * vy).max(1e-6);

    for y in min_y..=max_y {
        let py = y as f32 + 0.5;
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let proj = (((px - p0.0) * vx + (py - p0.1) * vy) / len_sq).clamp(0.0, 1.0);
            let qx = p0.0 + proj * vx;
            let qy = p0.1 + proj * vy;
            let dist = ((px - qx).powi(2) + (py - qy).powi(2)).sqrt();
            if dist >= glow_w {
                continue;
            }
            let halo = (1.0 - dist / glow_w).powi(2) * alpha;
            let core_hit = if dist < core_w {
                (1.0 - dist / core_w) * alpha
            } else {
                0.0
            };
            let mix = (core_hit / halo.max(1e-4)).clamp(0.0, 1.0);
            let col = [
                lerp_u8(glow[0], core[0], mix),
                lerp_u8(glow[1], core[1], mix),
                lerp_u8(glow[2], core[2], mix),
            ];
            blend_luminous_pixel(img.get_pixel_mut(x, y), col, halo);
        }
    }
}

/// Luminous blend that paints cleanly over transparent pixels and brightens opaque pixels.
#[inline]
fn blend_luminous_pixel(dst: &mut Rgba<u8>, rgb: [u8; 3], strength: f32) {
    let s = strength.clamp(0.0, 1.0);
    if s <= 0.004 {
        return;
    }
    let da = dst[3] as f32 / 255.0;
    let out_a = (da + s * (1.0 - da)).clamp(0.0, 1.0);
    if out_a <= 1e-5 {
        return;
    }
    // Additive screen-like glow on existing opaque pixels, straight color on transparent backdrop
    let new_r = (dst[0] as f32 * da + rgb[0] as f32 * s).min(255.0 * out_a) / out_a;
    let new_g = (dst[1] as f32 * da + rgb[1] as f32 * s).min(255.0 * out_a) / out_a;
    let new_b = (dst[2] as f32 * da + rgb[2] as f32 * s).min(255.0 * out_a) / out_a;
    dst[0] = new_r.round().clamp(0.0, 255.0) as u8;
    dst[1] = new_g.round().clamp(0.0, 255.0) as u8;
    dst[2] = new_b.round().clamp(0.0, 255.0) as u8;
    dst[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_circle_token() -> RgbaImage {
        let mut img = RgbaImage::from_pixel(64, 64, Rgba([0, 0, 0, 0]));
        for y in 0..64u32 {
            for x in 0..64u32 {
                let d = ((x as f32 - 32.0).powi(2) + (y as f32 - 32.0).powi(2)).sqrt();
                if d <= 24.0 {
                    img.put_pixel(x, y, Rgba([90, 130, 210, 255]));
                }
            }
        }
        img
    }

    type FxShaderFn = fn(&RgbaImage, [u8; 4], f32, f32) -> RgbaImage;

    #[test]
    fn all_procedural_fx_preserve_dims_and_animate_across_phases() {
        let base = sample_circle_token();
        let accent = [255, 120, 30, 235];
        let effects: [(&str, FxShaderFn); 10] = [
            ("heartbeat", apply_heartbeat_rage),
            ("ghost", apply_ethereal_ghost),
            ("mirror", |b, _, t, i| apply_mirror_image(b, t, i)),
            ("fire", apply_fire_ring),
            ("embers", apply_floating_embers),
            ("lightning", apply_lightning_arcs),
            ("frost", apply_frost_aura),
            ("runes", apply_arcane_runes),
            ("shockwave", apply_shockwave_ring),
            ("glitch", apply_hologram_glitch),
        ];

        for (name, f) in effects {
            let a = f(&base, accent, 0.12, 1.0);
            let b = f(&base, accent, 0.58, 1.0);
            assert_eq!(a.dimensions(), (64, 64), "{name} changed dimensions");
            assert_eq!(b.dimensions(), (64, 64), "{name} changed dimensions");
            assert_ne!(
                a.as_raw(),
                b.as_raw(),
                "{name} produced identical frames at t=0.12 and t=0.58"
            );

            // Seamless loop verification: phase 0.0 and phase 1.0 must match within <= 1 LSB (f32 trig rounding)
            let f0 = f(&base, accent, 0.0, 1.0);
            let f1 = f(&base, accent, 1.0, 1.0);
            let max_diff = f0
                .as_raw()
                .iter()
                .zip(f1.as_raw().iter())
                .map(|(&p0, &p1)| p0.abs_diff(p1))
                .max()
                .unwrap_or(0);
            assert!(
                max_diff <= 1,
                "{name} loop seam discontinuity between t=0.0 and t=1.0 (max channel diff={max_diff})"
            );
        }
    }

    #[test]
    fn periodic_noise_loops_exactly_at_period_boundary() {
        let a = periodic_value_noise(1.75, 2.35, 6, 3);
        let b = periodic_value_noise(1.75 + 6.0, 2.35 + 3.0, 6, 3);
        assert!((a - b).abs() < 1e-6);
    }
}
