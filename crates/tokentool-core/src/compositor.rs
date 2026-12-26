use crate::badge::draw_token_badge;
use crate::bg_remove::apply_erase_mask;
use crate::model::{
    LayerTransform, LoadedOverlay, OverlayTint, PortraitEffects, PortraitMasks, TokenComposition,
};
use image::{imageops::FilterType, GrayImage, Rgba, RgbaImage};

/// Pure-Rust deterministic token compositing engine (backwards-compatible wrapper without masks).
pub fn compose_token(
    comp: &TokenComposition,
    overlay: Option<&LoadedOverlay>,
    background: Option<&RgbaImage>,
    portrait: Option<&RgbaImage>,
    unclipped_canvas_size: (u32, u32),
) -> RgbaImage {
    compose_token_with_masks(
        comp,
        overlay,
        background,
        portrait,
        None,
        unclipped_canvas_size,
    )
}

/// Pure-Rust deterministic token compositing engine with non-destructive erase & pop-out masks,
/// HSL border recoloring, inner ring shadow, portrait tone grading, outer drop shadow, and badges.
pub fn compose_token_with_masks(
    comp: &TokenComposition,
    overlay: Option<&LoadedOverlay>,
    background: Option<&RgbaImage>,
    portrait: Option<&RgbaImage>,
    masks: Option<&PortraitMasks>,
    unclipped_canvas_size: (u32, u32),
) -> RgbaImage {
    let out_w = comp.overlay_width.max(1);
    let out_h = comp.overlay_height.max(1);
    let has_popout = masks.map(PortraitMasks::has_popout).unwrap_or(false);

    // Reserve clean headroom around the overlay when pop-out ("3D frame break") is active
    // so protruding horns, heads, or weapons are never chopped at the frame boundary!
    let (canvas_w, canvas_h, ov_origin_x, ov_origin_y) = if comp.clip_portrait {
        if has_popout {
            let pad_x = (out_w / 4).max(16);
            let pad_y = (out_h / 4).max(16);
            (out_w + pad_x * 2, out_h + pad_y * 2, pad_x as i32, pad_y as i32)
        } else {
            (out_w, out_h, 0i32, 0i32)
        }
    } else {
        let cw = unclipped_canvas_size.0.max(out_w);
        let ch = unclipped_canvas_size.1.max(out_h);
        (cw, ch, ((cw - out_w) / 2) as i32, ((ch - out_h) / 2) as i32)
    };

    // 1. Background layer (solid color + transformed background image)
    let mut bg_layer = RgbaImage::from_pixel(canvas_w, canvas_h, Rgba(comp.background_color));
    if let Some(bg_img) = background {
        let rendered_bg = render_transformed_layer(
            bg_img,
            &comp.background_transform,
            canvas_w,
            canvas_h,
            1.0,
        );
        alpha_blend_over(&mut bg_layer, &rendered_bg, 0, 0, 1.0);
    }

    // 2. Portrait layer (erase mask -> tone grading -> transform + opacity -> post-transform Glow/Blur)
    let mut toned_portrait: Option<RgbaImage> = None;
    let mut portrait_layer = RgbaImage::from_pixel(canvas_w, canvas_h, Rgba([0, 0, 0, 0]));
    if let Some(port_img) = portrait {
        let erased = if let Some(em) = masks.and_then(|m| m.erase_mask.as_ref()) {
            apply_erase_mask(port_img, em, true)
        } else {
            port_img.clone()
        };
        let mut toned = erased;
        if comp.portrait_effects.has_tone_adjustments() {
            apply_portrait_tone_in_place(&mut toned, &comp.portrait_effects);
        }
        portrait_layer = render_transformed_layer(
            &toned,
            &comp.portrait_transform,
            canvas_w,
            canvas_h,
            comp.portrait_effects.opacity,
        );
        apply_portrait_glow_blur_in_place(&mut portrait_layer, &comp.portrait_effects);
        toned_portrait = Some(toned);
    }

    // 3. Scaled & tinted Overlay + Mask (respecting aspect lock / fit dimensions)
    let (scaled_overlay, scaled_mask) = if let Some(ov) = overlay {
        let (fit_w, fit_h) = compute_fit_size(
            ov.native_width,
            ov.native_height,
            out_w,
            out_h,
            comp.overlay_aspect_locked,
        );
        let mut ov_scaled = resize_rgba(&ov.overlay_rgba, fit_w, fit_h);
        if !comp.overlay_tint.is_color_identity() {
            apply_overlay_tint_in_place(&mut ov_scaled, &comp.overlay_tint);
        }
        let mask_scaled = resize_gray(&ov.mask_alpha, fit_w, fit_h);
        (Some(ov_scaled), Some(mask_scaled))
    } else {
        (None, None)
    };

    let ov_offset = if let Some(ref ov_img) = scaled_overlay {
        let (ow, oh) = ov_img.dimensions();
        (
            ov_origin_x + ((out_w.saturating_sub(ow)) / 2) as i32,
            ov_origin_y + ((out_h.saturating_sub(oh)) / 2) as i32,
        )
    } else {
        (ov_origin_x, ov_origin_y)
    };

    // 4. Mask clipping (when clip_portrait is true)
    if comp.clip_portrait {
        if let Some(ref mask) = scaled_mask {
            bg_layer = clip_region_with_mask(&bg_layer, mask, ov_offset.0, ov_offset.1);
            portrait_layer = clip_region_with_mask(&portrait_layer, mask, ov_offset.0, ov_offset.1);
        }
    }

    // 5. Z-Order composition + optional Inner Ring Shadow
    let mut composite = bg_layer;

    if comp.overlay_use_as_base {
        // Send to Back: Background -> Overlay -> Portrait
        if let Some(ref ov_img) = scaled_overlay {
            alpha_blend_over(
                &mut composite,
                ov_img,
                ov_offset.0,
                ov_offset.1,
                comp.overlay_opacity,
            );
        }
        alpha_blend_over(&mut composite, &portrait_layer, 0, 0, 1.0);
    } else {
        // Normal: Background -> Portrait -> Inner Ring Shadow -> Overlay
        alpha_blend_over(&mut composite, &portrait_layer, 0, 0, 1.0);
        if let Some(ref ov_img) = scaled_overlay {
            if comp.overlay_tint.inner_shadow_opacity > 0.005 {
                let inner_sh = build_alpha_shadow(
                    ov_img,
                    comp.overlay_tint.inner_shadow_blur,
                    comp.overlay_tint.inner_shadow_opacity * comp.overlay_opacity,
                );
                // Offset inner shadow (+2, +2) FIRST, then clip against the overlay mask so it
                // never bleeds 2px outside the outer border silhouette (BUG-24).
                let (sw, sh) = inner_sh.dimensions();
                let mut shifted = RgbaImage::from_pixel(sw, sh, Rgba([0, 0, 0, 0]));
                for y in 0..sh {
                    if y + 2 >= sh {
                        continue;
                    }
                    for x in 0..sw {
                        if x + 2 >= sw {
                            continue;
                        }
                        shifted.put_pixel(x + 2, y + 2, *inner_sh.get_pixel(x, y));
                    }
                }
                if comp.clip_portrait {
                    if let Some(ref mask) = scaled_mask {
                        shifted = clip_with_mask(&shifted, mask);
                    }
                }
                alpha_blend_over(&mut composite, &shifted, ov_offset.0, ov_offset.1, 1.0);
            }
            alpha_blend_over(
                &mut composite,
                ov_img,
                ov_offset.0,
                ov_offset.1,
                comp.overlay_opacity,
            );
        }
    }

    // 6. Pop-Out ("3D Frame Break") layer: renders painted portrait regions ABOVE the overlay
    //    with gentle edge feathering AND a realistic 3D contact shadow cast onto the border ring!
    if has_popout {
        if let (Some(ref toned_port), Some(pop_mask)) =
            (&toned_portrait, masks.and_then(|m| m.popout_mask.as_ref()))
        {
            let mut smooth_pop = pop_mask.clone();
            crate::bg_remove::feather_mask_in_place(&mut smooth_pop, 1.5);
            let pop_src = mask_portrait_keep_where(toned_port, &smooth_pop);
            let mut pop_layer = render_transformed_layer(
                &pop_src,
                &comp.portrait_transform,
                canvas_w,
                canvas_h,
                comp.portrait_effects.opacity,
            );
            apply_portrait_glow_blur_in_place(&mut pop_layer, &comp.portrait_effects);

            // 3D Contact Drop Shadow cast by the protruding subject onto the border ring beneath it
            let shadow_sigma = ((out_w.min(out_h) as f32) * 0.022).clamp(2.0, 14.0);
            let ox = ((out_w as f32) * 0.010).round() as i32;
            let oy = ((out_h as f32) * 0.018).round() as i32;
            let mut pop_shadow_src = RgbaImage::from_pixel(canvas_w, canvas_h, Rgba([0, 0, 0, 0]));
            for y in 0..canvas_h {
                for x in 0..canvas_w {
                    let a = pop_layer.get_pixel(x, y)[3];
                    if a == 0 {
                        continue;
                    }
                    let sx = x as i32 + ox;
                    let sy = y as i32 + oy;
                    if sx >= 0 && sy >= 0 && (sx as u32) < canvas_w && (sy as u32) < canvas_h {
                        pop_shadow_src.put_pixel(
                            sx as u32,
                            sy as u32,
                            Rgba([0, 0, 0, ((a as f32) * 0.56).round().clamp(0.0, 255.0) as u8]),
                        );
                    }
                }
            }
            let pop_shadow = gaussian_blur_rgba(&pop_shadow_src, shadow_sigma);
            // Clip contact shadow strictly onto existing underlying token/ring pixels so it falls
            // ON the ring (3D overlap depth) without muddying transparent canvas outside!
            for y in 0..canvas_h {
                for x in 0..canvas_w {
                    let dst = composite.get_pixel_mut(x, y);
                    if dst[3] == 0 {
                        continue;
                    }
                    let sh = pop_shadow.get_pixel(x, y);
                    if sh[3] == 0 {
                        continue;
                    }
                    let sa = (sh[3] as f32 / 255.0) * (dst[3] as f32 / 255.0);
                    let dim = 1.0 - sa;
                    dst[0] = (dst[0] as f32 * dim).round().clamp(0.0, 255.0) as u8;
                    dst[1] = (dst[1] as f32 * dim).round().clamp(0.0, 255.0) as u8;
                    dst[2] = (dst[2] as f32 * dim).round().clamp(0.0, 255.0) as u8;
                }
            }

            alpha_blend_over(&mut composite, &pop_layer, 0, 0, 1.0);
        }
    }

    // 7. Optional Outer Drop Shadow around the final token silhouette
    if comp.portrait_effects.outer_shadow_opacity > 0.005 {
        composite = apply_outer_drop_shadow(
            &composite,
            comp.portrait_effects.outer_shadow_blur,
            comp.portrait_effects.outer_shadow_opacity,
        );
    }

    // 8. Auto-crop (can be disabled for intentionally asymmetric frames)
    let mut final_img = if comp.auto_crop_export {
        auto_crop(&composite)
    } else {
        composite
    };

    // 9. Optional On-Token Number / Letter / Nameplate Badge
    draw_token_badge(&mut final_img, &comp.badge);

    final_img
}

/// Produce final export token image (backwards-compatible wrapper without masks).
pub fn compose_token_for_export(
    comp: &TokenComposition,
    overlay: Option<&LoadedOverlay>,
    background: Option<&RgbaImage>,
    portrait: Option<&RgbaImage>,
    unclipped_canvas_size: (u32, u32),
) -> RgbaImage {
    compose_token_for_export_with_masks(
        comp,
        overlay,
        background,
        portrait,
        None,
        unclipped_canvas_size,
    )
}

/// Produce final export token image with masks, badge, auto-crop toggle, and centering.
pub fn compose_token_for_export_with_masks(
    comp: &TokenComposition,
    overlay: Option<&LoadedOverlay>,
    background: Option<&RgbaImage>,
    portrait: Option<&RgbaImage>,
    masks: Option<&PortraitMasks>,
    unclipped_canvas_size: (u32, u32),
) -> RgbaImage {
    let has_popout = masks.map(PortraitMasks::has_popout).unwrap_or(false);
    if comp.clip_portrait && comp.auto_crop_export && comp.center_popout_in_grid && has_popout {
        let mut uncropped_comp = comp.clone();
        uncropped_comp.auto_crop_export = false;
        let composed = compose_token_with_masks(
            &uncropped_comp,
            overlay,
            background,
            portrait,
            masks,
            unclipped_canvas_size,
        );
        // Ring center sits at exact center of the uncropped composed canvas.
        let (cw, ch) = composed.dimensions();
        let half_out_w = comp.overlay_width.max(1) as f32 * 0.5;
        let half_out_h = comp.overlay_height.max(1) as f32 * 0.5;
        let cx = cw as f32 * 0.5;
        let cy = ch as f32 * 0.5;
        let (half_w, half_h) = if let Some((min_x, min_y, max_x, max_y)) = non_transparent_bounds(&composed) {
            let hw = (cx - min_x as f32)
                .max((max_x + 1) as f32 - cx)
                .max(half_out_w)
                .ceil() as u32;
            let hh = (cy - min_y as f32)
                .max((max_y + 1) as f32 - cy)
                .max(half_out_h)
                .ceil() as u32;
            (hw, hh)
        } else {
            (half_out_w.ceil() as u32, half_out_h.ceil() as u32)
        };
        let target_w = half_w.saturating_mul(2).max(comp.overlay_width.max(1));
        let target_h = half_h.saturating_mul(2).max(comp.overlay_height.max(1));
        return center_on_canvas(&composed, target_w, target_h);
    }

    let composed = compose_token_with_masks(
        comp,
        overlay,
        background,
        portrait,
        masks,
        unclipped_canvas_size,
    );
    if comp.clip_portrait && comp.auto_crop_export {
        let target_w = comp.overlay_width.max(composed.width());
        let target_h = comp.overlay_height.max(composed.height());
        center_on_canvas(&composed, target_w, target_h)
    } else {
        composed
    }
}

/// Export a clean transparent subject image tailored for Foundry VTT v12+ Dynamic Token Rings.
/// Clips the lower body & sides cleanly to Foundry's circular ring interior (`r = size * 0.5 * subject_scale_factor`)
/// so rectangular portrait edges NEVER bleed out beneath Foundry's ring, while allowing clean
/// transparent head/helmet/weapon pop-outs to rise above the upper arch!
pub fn compose_foundry_dynamic_subject(
    comp: &TokenComposition,
    portrait: &RgbaImage,
    masks: Option<&PortraitMasks>,
    target_size: u32,
    subject_scale_factor: f64,
) -> RgbaImage {
    let sz = target_size.max(64);
    let erased = if let Some(em) = masks.and_then(|m| m.erase_mask.as_ref()) {
        apply_erase_mask(portrait, em, true)
    } else {
        portrait.clone()
    };
    let processed = apply_portrait_effects(&erased, &comp.portrait_effects);

    let sf = if subject_scale_factor.is_finite() {
        subject_scale_factor.clamp(0.45, 0.96)
    } else {
        0.78
    };
    let center = sz as f32 * 0.5;
    let r_ring = center * sf as f32;

    // Detect if the portrait ITSELF has a transparent cutout around the border edge/corners
    // that map to the upper half of the Foundry canvas after `portrait_transform` (flip/rotation)
    // — NOT empty canvas padding outside an opaque rectangular image!
    // Full-bleed painted rectangles with opaque upper borders clip strictly to Foundry's circle.
    let (pw, ph) = processed.dimensions();
    let has_clean_upper_cutout = if pw >= 8 && ph >= 8 {
        let fx = if comp.portrait_transform.flip_x { -1.0f32 } else { 1.0 };
        let fy = if comp.portrait_transform.flip_y { -1.0f32 } else { 1.0 };
        let rad = (comp.portrait_transform.rotation_deg as f32).to_radians();
        let (sin_r, cos_r) = rad.sin_cos();
        let cx_p = (pw - 1) as f32 * 0.5;
        let cy_p = (ph - 1) as f32 * 0.5;
        let maps_to_upper = |x: u32, y: u32| -> bool {
            let dx = (x as f32 - cx_p) * fx;
            let dy = (y as f32 - cy_p) * fy;
            dx * sin_r + dy * cos_r <= 0.0
        };

        let mut upper_perim_total = 0u32;
        let mut upper_perim_trans = 0u32;
        for x in 0..pw {
            for y in [0, ph - 1] {
                if maps_to_upper(x, y) {
                    upper_perim_total += 1;
                    if processed.get_pixel(x, y)[3] < 30 {
                        upper_perim_trans += 1;
                    }
                }
            }
        }
        for y in 1..(ph - 1) {
            for x in [0, pw - 1] {
                if maps_to_upper(x, y) {
                    upper_perim_total += 1;
                    if processed.get_pixel(x, y)[3] < 30 {
                        upper_perim_trans += 1;
                    }
                }
            }
        }
        let corners = [(1, 1), (pw - 2, 1), (1, ph - 2), (pw - 2, ph - 2)];
        let corners_trans = corners
            .into_iter()
            .filter(|&(x, y)| maps_to_upper(x, y))
            .all(|(x, y)| processed.get_pixel(x, y)[3] < 30);
        corners_trans && upper_perim_total > 0 && (upper_perim_trans * 100 / upper_perim_total) >= 55
    } else {
        false
    };

    let scale_ratio = (sz as f64 / comp.overlay_width.max(comp.overlay_height).max(1) as f64) * sf;
    let mut tf = comp.portrait_transform;
    tf.translate_x *= scale_ratio;
    tf.translate_y *= scale_ratio;
    tf.scale *= scale_ratio;

    // For full-bleed non-cutout scenes (e.g., wide landscape illustrations like Ezequias),
    // guarantee the scaled portrait fills the entire Foundry circle diameter so the top & bottom
    // of the circle are NEVER flattened!
    if !has_clean_upper_cutout && pw > 0 && ph > 0 {
        let ring_diam = (r_ring as f64) * 2.0 + 2.0;
        let min_fill_scale = (ring_diam / pw as f64).max(ring_diam / ph as f64);
        if tf.scale < min_fill_scale {
            tf.scale = min_fill_scale;
        }
        let max_tx = (pw as f64 * 0.5 * tf.scale - r_ring as f64 - 1.0).max(0.0);
        let max_ty = (ph as f64 * 0.5 * tf.scale - r_ring as f64 - 1.0).max(0.0);
        tf.translate_x = tf.translate_x.clamp(-max_tx, max_tx);
        tf.translate_y = tf.translate_y.clamp(-max_ty, max_ty);
    }

    let mut rendered = render_transformed_layer(&processed, &tf, sz, sz, comp.portrait_effects.opacity);

    // Optional explicit pop-out mask projected to Foundry subject canvas (raw mask alpha at
    // opacity 1.0 so pop_cov is linear 0..1 without squaring portrait alpha).
    let explicit_pop: Option<RgbaImage> = masks
        .and_then(|m| m.popout_mask.as_ref())
        .filter(|pm| {
            masks.map(PortraitMasks::has_popout).unwrap_or(false)
                && pm.dimensions() == (pw, ph)
        })
        .map(|pm| {
            let mut smooth = pm.clone();
            crate::bg_remove::feather_mask_in_place(&mut smooth, 1.5);
            let mut mask_rgba = RgbaImage::from_pixel(pw, ph, Rgba([255, 255, 255, 0]));
            for (dst, &m) in mask_rgba.pixels_mut().zip(smooth.as_raw().iter()) {
                dst[3] = m;
            }
            render_transformed_layer(&mask_rgba, &tf, sz, sz, 1.0)
        });

    // Apply anti-aliased Foundry circular ring clip:
    // - Inside `r_ring`: keep 100%
    // - Outside `r_ring`: keep ONLY clean upper pop-out silhouette (or explicit pop-out mask),
    //   clipping lower/side rectangular edges cleanly to Foundry's circle!
    let aa = 1.5f32;
    let edge_fade = (sz as f32 * 0.03).clamp(2.0, 8.0);
    for y in 0..sz {
        let dy = y as f32 + 0.5 - center;
        let ny = dy / r_ring.max(1.0);
        for x in 0..sz {
            let dx = x as f32 + 0.5 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist <= r_ring - aa {
                continue;
            }
            let px = rendered.get_pixel_mut(x, y);
            if px[3] == 0 {
                continue;
            }

            // Smooth circle boundary coverage (1 inside -> 0 outside)
            let t_circ = ((dist - (r_ring - aa)) / (2.0 * aa)).clamp(0.0, 1.0);
            let circ_cov = 1.0 - (t_circ * t_circ * (3.0 - 2.0 * t_circ));

            let pop_cov = if let Some(ref pop_img) = explicit_pop {
                pop_img.get_pixel(x, y)[3] as f32 / 255.0
            } else if has_clean_upper_cutout {
                let nx = dx / r_ring.max(1.0);
                // Smooth upper parabolic pop-out zone: keeps bottom & side circle walls razor-clean!
                let arch_y = -0.14 - 0.62 * nx * nx;
                let f = 0.12f32;
                if ny < arch_y + f {
                    let pt = ((arch_y + f - ny) / (2.0 * f)).clamp(0.0, 1.0);
                    let mut p = pt * pt * (3.0 - 2.0 * pt);
                    // Prevent hard clipping at the very outer canvas top/side border
                    let d_edge = (x.min(sz - 1 - x).min(y).min(sz - 1 - y)) as f32;
                    if d_edge < edge_fade {
                        p *= (d_edge / edge_fade).clamp(0.0, 1.0);
                    }
                    p
                } else {
                    0.0
                }
            } else {
                0.0
            };

            let keep = circ_cov.max(pop_cov);
            px[3] = ((px[3] as f32) * keep).round().clamp(0.0, 255.0) as u8;
            if px[3] == 0 {
                *px = Rgba([0, 0, 0, 0]);
            }
        }
    }

    rendered
}

/// Map a point `(canvas_dx, canvas_dy)` relative to the canvas center into portrait-local pixel
/// coordinates `(px, py)` (exact inverse of `render_transformed_layer`, supporting flip + rotation!).
pub fn canvas_offset_to_portrait_pixel(
    dx: f64,
    dy: f64,
    portrait_w: u32,
    portrait_h: u32,
    tf: &LayerTransform,
) -> Option<(f32, f32)> {
    if portrait_w == 0
        || portrait_h == 0
        || !tf.scale.is_finite()
        || tf.scale <= 1e-6
        || !tf.translate_x.is_finite()
        || !tf.translate_y.is_finite()
        || !tf.rotation_deg.is_finite()
    {
        return None;
    }
    let vx = dx - tf.translate_x;
    let vy = dy - tf.translate_y;
    let rad = (-tf.rotation_deg).to_radians();
    let cos_r = rad.cos();
    let sin_r = rad.sin();
    let inv_scale = 1.0 / tf.scale;

    let mut rx = (vx * cos_r - vy * sin_r) * inv_scale;
    let mut ry = (vx * sin_r + vy * cos_r) * inv_scale;
    if tf.flip_x {
        rx = -rx;
    }
    if tf.flip_y {
        ry = -ry;
    }

    let px = (rx + portrait_w as f64 * 0.5) as f32;
    let py = (ry + portrait_h as f64 * 0.5) as f32;
    Some((px, py))
}

/// Compose portrait with background color & background image (used for `useBackgroundOnDrag`).
pub fn compose_portrait_with_background(
    portrait: &RgbaImage,
    bg_color: [u8; 4],
    bg_image: Option<&RgbaImage>,
) -> RgbaImage {
    let (w, h) = portrait.dimensions();
    let Some((min_x, min_y, max_x, max_y)) = non_transparent_bounds(portrait) else {
        return RgbaImage::from_pixel(1, 1, Rgba([0, 0, 0, 0]));
    };
    let cw = max_x - min_x + 1;
    let ch = max_y - min_y + 1;
    let mut out = RgbaImage::from_pixel(cw, ch, Rgba(bg_color));
    if let Some(bg) = bg_image {
        let bx = (w as i32 - bg.width() as i32) / 2 - min_x as i32;
        let by = (h as i32 - bg.height() as i32) / 2 - min_y as i32;
        alpha_blend_over(&mut out, bg, bx, by, 1.0);
    }
    alpha_blend_over(&mut out, portrait, -(min_x as i32), -(min_y as i32), 1.0);
    out
}

/// Compute fit dimensions honoring JavaFX `ImageView.preserveRatio`.
pub fn compute_fit_size(
    native_w: u32,
    native_h: u32,
    fit_w: u32,
    fit_h: u32,
    preserve_ratio: bool,
) -> (u32, u32) {
    if !preserve_ratio || native_w == 0 || native_h == 0 {
        return (fit_w.max(1), fit_h.max(1));
    }
    let scale = (fit_w as f64 / native_w as f64).min(fit_h as f64 / native_h as f64);
    let rw = ((native_w as f64) * scale).round().max(1.0) as u32;
    let rh = ((native_h as f64) * scale).round().max(1.0) as u32;
    (rw, rh)
}

/// Return a tinted copy of an overlay RGBA image (for live canvas preview & export).
pub fn apply_overlay_tint(src: &RgbaImage, tint: &OverlayTint) -> RgbaImage {
    let mut out = src.clone();
    if !tint.is_color_identity() {
        apply_overlay_tint_in_place(&mut out, tint);
    }
    out
}

/// Apply HSL hue/saturation/brightness + luminance-preserving colorize tint in place.
pub fn apply_overlay_tint_in_place(img: &mut RgbaImage, tint: &OverlayTint) {
    let do_hsl = tint.hue_shift_deg.abs() >= 0.1
        || tint.saturation.abs() >= 0.005
        || tint.brightness.abs() >= 0.005;
    let tint_strength = tint.tint_color[3] as f32 / 255.0;
    let tr = tint.tint_color[0] as f32 / 255.0;
    let tg = tint.tint_color[1] as f32 / 255.0;
    let tb = tint.tint_color[2] as f32 / 255.0;
    let (th, ts, _) = rgb_to_hsl(tr, tg, tb);

    for px in img.pixels_mut() {
        if px[3] == 0 {
            continue;
        }
        let mut r = px[0] as f32 / 255.0;
        let mut g = px[1] as f32 / 255.0;
        let mut b = px[2] as f32 / 255.0;

        if do_hsl {
            let (mut h, mut s, mut l) = rgb_to_hsl(r, g, b);
            h = (h + tint.hue_shift_deg / 360.0).rem_euclid(1.0);
            s = (s + tint.saturation).clamp(0.0, 1.0);
            l = (l + tint.brightness * 0.5).clamp(0.0, 1.0);
            let rgb = hsl_to_rgb(h, s, l);
            r = rgb[0];
            g = rgb[1];
            b = rgb[2];
        }

        if tint_strength > 0.0 {
            // Luminance-preserving colorize + soft multiply hybrid keeps metallic specular sheen crisp!
            let (_, _, lum) = rgb_to_hsl(r, g, b);
            let col = hsl_to_rgb(th, ts.max(0.45), lum);
            let mul = [r * tr, g * tg, b * tb];
            let target_r = col[0] * 0.65 + mul[0] * 0.35;
            let target_g = col[1] * 0.65 + mul[1] * 0.35;
            let target_b = col[2] * 0.65 + mul[2] * 0.35;
            let inv = 1.0 - tint_strength;
            r = r * inv + target_r * tint_strength;
            g = g * inv + target_g * tint_strength;
            b = b * inv + target_b * tint_strength;
        }

        px[0] = (r * 255.0).round().clamp(0.0, 255.0) as u8;
        px[1] = (g * 255.0).round().clamp(0.0, 255.0) as u8;
        px[2] = (b * 255.0).round().clamp(0.0, 255.0) as u8;
    }
}

fn mask_portrait_keep_where(portrait: &RgbaImage, mask: &GrayImage) -> RgbaImage {
    let (w, h) = portrait.dimensions();
    if mask.dimensions() != (w, h) {
        return RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));
    }
    let mut out = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));
    for y in 0..h {
        for x in 0..w {
            let m = mask.get_pixel(x, y)[0];
            if m == 0 {
                continue;
            }
            let mut p = *portrait.get_pixel(x, y);
            if m < 255 {
                p[3] = ((p[3] as u32 * m as u32) / 255) as u8;
            }
            if p[3] > 0 {
                out.put_pixel(x, y, p);
            }
        }
    }
    out
}

fn build_alpha_shadow(src: &RgbaImage, blur_radius: f32, opacity: f32) -> RgbaImage {
    let (w, h) = src.dimensions();
    let op = if opacity.is_finite() {
        opacity.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mut sh = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));
    for (x, y, p) in src.enumerate_pixels() {
        if p[3] > 0 {
            let a = ((p[3] as f32) * op).round().clamp(0.0, 255.0) as u8;
            sh.put_pixel(x, y, Rgba([0, 0, 0, a]));
        }
    }
    if blur_radius.is_finite() && blur_radius > 0.1 {
        gaussian_blur_rgba(&sh, blur_radius.clamp(0.0, 24.0))
    } else {
        sh
    }
}

fn apply_outer_drop_shadow(src: &RgbaImage, blur_radius: f32, opacity: f32) -> RgbaImage {
    let br = if blur_radius.is_finite() {
        blur_radius.clamp(0.0, 24.0)
    } else {
        0.0
    };
    let pad = (br.ceil() as u32 + 4).min(28);
    let (w, h) = src.dimensions();
    let mut padded = RgbaImage::from_pixel(w + pad * 2, h + pad * 2, Rgba([0, 0, 0, 0]));
    alpha_blend_over(&mut padded, src, pad as i32, pad as i32, 1.0);
    let shadow = build_alpha_shadow(&padded, blur_radius, opacity);
    let mut out = RgbaImage::from_pixel(w + pad * 2, h + pad * 2, Rgba([0, 0, 0, 0]));
    alpha_blend_over(&mut out, &shadow, 2, 3, 1.0);
    alpha_blend_over(&mut out, src, pad as i32, pad as i32, 1.0);
    out
}

fn resize_rgba(img: &RgbaImage, w: u32, h: u32) -> RgbaImage {
    if img.width() == w && img.height() == h {
        return img.clone();
    }
    image::imageops::resize(img, w, h, FilterType::CatmullRom)
}

fn resize_gray(img: &GrayImage, w: u32, h: u32) -> GrayImage {
    if img.width() == w && img.height() == h {
        return img.clone();
    }
    image::imageops::resize(img, w, h, FilterType::Triangle)
}

/// Clip `src` against `mask` directly with smooth anti-aliased alpha preservation:
/// `mask == 0` keeps 100% alpha, `mask == 255` cuts out completely, intermediate values blend smoothly.
pub fn clip_with_mask(src: &RgbaImage, mask: &GrayImage) -> RgbaImage {
    let w = mask.width().min(src.width());
    let h = mask.height().min(src.height());
    let mut out = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));
    for y in 0..h {
        for x in 0..w {
            let m = mask.get_pixel(x, y)[0];
            if m == 0 {
                out.put_pixel(x, y, *src.get_pixel(x, y));
            } else if m < 255 {
                let mut px = *src.get_pixel(x, y);
                let keep = (255 - m) as u32;
                px[3] = ((px[3] as u32 * keep + 127) / 255) as u8;
                if px[3] > 0 {
                    out.put_pixel(x, y, px);
                }
            }
        }
    }
    out
}

fn clip_region_with_mask(src: &RgbaImage, mask: &GrayImage, ox: i32, oy: i32) -> RgbaImage {
    let (sw, sh) = src.dimensions();
    let (mw, mh) = mask.dimensions();
    let mut out = RgbaImage::from_pixel(sw, sh, Rgba([0, 0, 0, 0]));
    for my in 0..mh {
        let sy = oy + my as i32;
        if sy < 0 || sy >= sh as i32 {
            continue;
        }
        for mx in 0..mw {
            let sx = ox + mx as i32;
            if sx < 0 || sx >= sw as i32 {
                continue;
            }
            let m = mask.get_pixel(mx, my)[0];
            if m == 0 {
                out.put_pixel(sx as u32, sy as u32, *src.get_pixel(sx as u32, sy as u32));
            } else if m < 255 {
                let mut px = *src.get_pixel(sx as u32, sy as u32);
                let keep = (255 - m) as u32;
                px[3] = ((px[3] as u32 * keep + 127) / 255) as u8;
                if px[3] > 0 {
                    out.put_pixel(sx as u32, sy as u32, px);
                }
            }
        }
    }
    out
}

fn downscale_2x_premul(src: &RgbaImage) -> RgbaImage {
    let nw = (src.width() / 2).max(1);
    let nh = (src.height() / 2).max(1);
    let mut out = RgbaImage::new(nw, nh);
    for y in 0..nh {
        let sy = y * 2;
        for x in 0..nw {
            let sx = x * 2;
            let mut sum = [0.0f32; 4];
            for dy in 0..2 {
                for dx in 0..2 {
                    let p = src.get_pixel(sx + dx, sy + dy).0;
                    let a = p[3] as f32 / 255.0;
                    sum[0] += p[0] as f32 * a;
                    sum[1] += p[1] as f32 * a;
                    sum[2] += p[2] as f32 * a;
                    sum[3] += a;
                }
            }
            let a = sum[3] * 0.25;
            if a <= 1e-5 {
                out.put_pixel(x, y, Rgba([0, 0, 0, 0]));
            } else {
                out.put_pixel(
                    x,
                    y,
                    Rgba([
                        (sum[0] / sum[3]).round().clamp(0.0, 255.0) as u8,
                        (sum[1] / sum[3]).round().clamp(0.0, 255.0) as u8,
                        (sum[2] / sum[3]).round().clamp(0.0, 255.0) as u8,
                        (a * 255.0).round().clamp(0.0, 255.0) as u8,
                    ]),
                );
            }
        }
    }
    out
}

/// Render an image centered inside `(dst_w, dst_h)` with `(translate_x, translate_y, scale, rotation_deg, flip_x, flip_y)`.
pub fn render_transformed_layer(
    src: &RgbaImage,
    tf: &LayerTransform,
    dst_w: u32,
    dst_h: u32,
    opacity: f32,
) -> RgbaImage {
    let mut dst = RgbaImage::from_pixel(dst_w, dst_h, Rgba([0, 0, 0, 0]));
    if src.width() == 0
        || src.height() == 0
        || !tf.scale.is_finite()
        || tf.scale <= 1e-6
        || !tf.translate_x.is_finite()
        || !tf.translate_y.is_finite()
        || !tf.rotation_deg.is_finite()
        || !opacity.is_finite()
        || opacity <= 0.0
    {
        return dst;
    }

    // Premultiplied 2x box-filter mipmap pre-downscale to prevent aliasing shimmer when shrinking < 0.5x.
    let mut mip_owned: Option<RgbaImage> = None;
    let mut eff_scale = tf.scale;
    while eff_scale < 0.5 {
        let cur = mip_owned.as_ref().unwrap_or(src);
        if cur.width() < 4 || cur.height() < 4 {
            break;
        }
        let next = downscale_2x_premul(cur);
        eff_scale *= 2.0;
        mip_owned = Some(next);
    }
    let sample_src = mip_owned.as_ref().unwrap_or(src);
    let (sw, sh) = sample_src.dimensions();

    let dcx = dst_w as f64 * 0.5 + tf.translate_x;
    let dcy = dst_h as f64 * 0.5 + tf.translate_y;
    let scx = sw as f64 * 0.5;
    let scy = sh as f64 * 0.5;

    let rad = (-tf.rotation_deg).to_radians();
    let cos_r = rad.cos();
    let sin_r = rad.sin();
    let inv_scale = 1.0 / eff_scale;
    let op = opacity.clamp(0.0, 1.0);
    let sign_x = if tf.flip_x { -1.0 } else { 1.0 };
    let sign_y = if tf.flip_y { -1.0 } else { 1.0 };

    for dy in 0..dst_h {
        let vy = (dy as f64 + 0.5) - dcy;
        for dx in 0..dst_w {
            let vx = (dx as f64 + 0.5) - dcx;
            let sx = (vx * cos_r - vy * sin_r) * inv_scale * sign_x + scx - 0.5;
            let sy = (vx * sin_r + vy * cos_r) * inv_scale * sign_y + scy - 0.5;

            if sx < -1.0 || sy < -1.0 || sx >= sw as f64 || sy >= sh as f64 {
                continue;
            }

            let mut px = sample_bilinear(sample_src, sx, sy);
            if op < 1.0 {
                px[3] = ((px[3] as f32) * op).round().clamp(0.0, 255.0) as u8;
            }
            if px[3] > 0 {
                dst.put_pixel(dx, dy, px);
            }
        }
    }
    dst
}

#[inline]
fn sample_bilinear(img: &RgbaImage, sx: f64, sy: f64) -> Rgba<u8> {
    let w = img.width() as i32;
    let h = img.height() as i32;
    let x0 = sx.floor() as i32;
    let y0 = sy.floor() as i32;
    let fx = (sx - x0 as f64) as f32;
    let fy = (sy - y0 as f64) as f32;

    let get = |x: i32, y: i32| -> [f32; 4] {
        if x < 0 || y < 0 || x >= w || y >= h {
            return [0.0; 4];
        }
        let p = img.get_pixel(x as u32, y as u32).0;
        let a = p[3] as f32 / 255.0;
        [p[0] as f32 * a, p[1] as f32 * a, p[2] as f32 * a, a]
    };

    let c00 = get(x0, y0);
    let c10 = get(x0 + 1, y0);
    let c01 = get(x0, y0 + 1);
    let c11 = get(x0 + 1, y0 + 1);

    let w00 = (1.0 - fx) * (1.0 - fy);
    let w10 = fx * (1.0 - fy);
    let w01 = (1.0 - fx) * fy;
    let w11 = fx * fy;

    let a = c00[3] * w00 + c10[3] * w10 + c01[3] * w01 + c11[3] * w11;
    if a <= 1e-5 {
        return Rgba([0, 0, 0, 0]);
    }
    let r = (c00[0] * w00 + c10[0] * w10 + c01[0] * w01 + c11[0] * w11) / a;
    let g = (c00[1] * w00 + c10[1] * w10 + c01[1] * w01 + c11[1] * w11) / a;
    let b = (c00[2] * w00 + c10[2] * w10 + c01[2] * w01 + c11[2] * w11) / a;

    Rgba([
        r.round().clamp(0.0, 255.0) as u8,
        g.round().clamp(0.0, 255.0) as u8,
        b.round().clamp(0.0, 255.0) as u8,
        (a * 255.0).round().clamp(0.0, 255.0) as u8,
    ])
}

fn apply_portrait_glow_blur_in_place(img: &mut RgbaImage, effects: &PortraitEffects) {
    if effects.glow_level.is_finite() && effects.glow_level > 0.001 {
        apply_glow_in_place(img, effects.glow_level.clamp(0.0, 1.0));
    }
    if effects.blur_radius.is_finite() && effects.blur_radius > 0.05 {
        *img = gaussian_blur_rgba(img, effects.blur_radius.clamp(0.0, 63.0));
    }
}

/// Apply portrait color/tone grading followed by `Glow(level)` and `GaussianBlur(radius)`.
pub fn apply_portrait_effects(src: &RgbaImage, effects: &PortraitEffects) -> RgbaImage {
    let mut img = src.clone();
    if effects.has_tone_adjustments() {
        apply_portrait_tone_in_place(&mut img, effects);
    }
    apply_portrait_glow_blur_in_place(&mut img, effects);
    img
}

fn apply_portrait_tone_in_place(img: &mut RgbaImage, fx: &PortraitEffects) {
    let contrast_factor = if fx.contrast >= 0.0 {
        1.0 + fx.contrast * 2.0
    } else {
        (1.0 + fx.contrast).max(0.05)
    };
    let do_hsl = fx.hue_shift_deg.abs() >= 0.1 || fx.saturation.abs() >= 0.005;
    let tint_strength = fx.tint_color[3] as f32 / 255.0;
    let tr = fx.tint_color[0] as f32 / 255.0;
    let tg = fx.tint_color[1] as f32 / 255.0;
    let tb = fx.tint_color[2] as f32 / 255.0;

    for px in img.pixels_mut() {
        if px[3] == 0 {
            continue;
        }
        let mut r = px[0] as f32 / 255.0;
        let mut g = px[1] as f32 / 255.0;
        let mut b = px[2] as f32 / 255.0;

        if fx.grayscale {
            let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            r = l;
            g = l;
            b = l;
        }
        if do_hsl {
            let (mut h, mut s, l) = rgb_to_hsl(r, g, b);
            h = (h + fx.hue_shift_deg / 360.0).rem_euclid(1.0);
            s = (s + fx.saturation).clamp(0.0, 1.0);
            let rgb = hsl_to_rgb(h, s, l);
            r = rgb[0];
            g = rgb[1];
            b = rgb[2];
        }
        if fx.brightness.abs() > 0.005 {
            r += fx.brightness * 0.5;
            g += fx.brightness * 0.5;
            b += fx.brightness * 0.5;
        }
        if fx.contrast.abs() > 0.005 {
            r = (r - 0.5) * contrast_factor + 0.5;
            g = (g - 0.5) * contrast_factor + 0.5;
            b = (b - 0.5) * contrast_factor + 0.5;
        }
        if fx.invert {
            r = 1.0 - r.clamp(0.0, 1.0);
            g = 1.0 - g.clamp(0.0, 1.0);
            b = 1.0 - b.clamp(0.0, 1.0);
        }
        if tint_strength > 0.0 {
            let inv = 1.0 - tint_strength;
            r = r * inv + (r * tr * 0.5 + tr * 0.5) * tint_strength;
            g = g * inv + (g * tg * 0.5 + tg * 0.5) * tint_strength;
            b = b * inv + (b * tb * 0.5 + tb * 0.5) * tint_strength;
        }

        px[0] = (r * 255.0).round().clamp(0.0, 255.0) as u8;
        px[1] = (g * 255.0).round().clamp(0.0, 255.0) as u8;
        px[2] = (b * 255.0).round().clamp(0.0, 255.0) as u8;
    }
}

#[inline]
fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d <= 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - r).abs() <= 1e-6 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() <= 1e-6 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h /= 6.0;
    (h.rem_euclid(1.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

#[inline]
fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [f32; 3] {
    if s <= 1e-6 {
        return [l, l, l];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hue2rgb = |mut t: f32| -> f32 {
        t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [
        hue2rgb(h + 1.0 / 3.0),
        hue2rgb(h),
        hue2rgb(h - 1.0 / 3.0),
    ]
}

/// Highlight bloom/glow modeled after JavaFX's `Glow` effect.
fn apply_glow_in_place(img: &mut RgbaImage, level: f32) {
    let (w, h) = img.dimensions();
    let threshold = (1.0 - 0.7 * level).clamp(0.15, 0.95);
    let mut highlights = RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 0]));
    for (x, y, px) in img.enumerate_pixels() {
        let a = px[3] as f32 / 255.0;
        if a <= 0.0 {
            continue;
        }
        let r = px[0] as f32 / 255.0;
        let g = px[1] as f32 / 255.0;
        let b = px[2] as f32 / 255.0;
        let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        if lum > threshold {
            let boost = ((lum - threshold) / (1.0 - threshold + 1e-4)).clamp(0.0, 1.0);
            highlights.put_pixel(
                x,
                y,
                Rgba([
                    (r * boost * 255.0).round().clamp(0.0, 255.0) as u8,
                    (g * boost * 255.0).round().clamp(0.0, 255.0) as u8,
                    (b * boost * 255.0).round().clamp(0.0, 255.0) as u8,
                    px[3],
                ]),
            );
        }
    }
    let bloom = gaussian_blur_rgba(&highlights, 3.0 + level * 6.0);
    for y in 0..h {
        for x in 0..w {
            let p = img.get_pixel(x, y).0;
            if p[3] == 0 {
                continue;
            }
            let b = bloom.get_pixel(x, y).0;
            // Weight blurred highlight RGB by its premultiplied alpha so glow decays smoothly without boxy halos!
            let ba = b[3] as f32 / 255.0;
            let lift = 1.0 + level * 0.35;
            let nr = (p[0] as f32 * lift + b[0] as f32 * ba * level * 0.85)
                .round()
                .clamp(0.0, 255.0) as u8;
            let ng = (p[1] as f32 * lift + b[1] as f32 * ba * level * 0.85)
                .round()
                .clamp(0.0, 255.0) as u8;
            let nb = (p[2] as f32 * lift + b[2] as f32 * ba * level * 0.85)
                .round()
                .clamp(0.0, 255.0) as u8;
            img.put_pixel(x, y, Rgba([nr, ng, nb, p[3]]));
        }
    }
}

/// Fast separable premultiplied-alpha Gaussian blur (`radius` in `0..=63`, `sigma = radius / 3.0`).
pub fn gaussian_blur_rgba(src: &RgbaImage, radius: f32) -> RgbaImage {
    if !radius.is_finite() || radius <= 0.0 {
        return src.clone();
    }
    let radius = radius.clamp(0.0, 63.0);
    let r = radius.ceil() as i32;
    if r <= 0 {
        return src.clone();
    }
    let sigma = (radius / 3.0).max(0.35);
    let two_sigma_sq = 2.0 * sigma * sigma;
    let mut kernel = Vec::with_capacity((2 * r + 1) as usize);
    let mut sum = 0.0f32;
    for k in -r..=r {
        let v = (-(k * k) as f32 / two_sigma_sq).exp();
        kernel.push(v);
        sum += v;
    }
    for v in &mut kernel {
        *v /= sum;
    }

    let (w, h) = src.dimensions();
    let wi = w as i32;
    let hi = h as i32;

    let mut buf_a = vec![[0.0f32; 4]; (w * h) as usize];
    for (i, px) in src.pixels().enumerate() {
        let a = px[3] as f32 / 255.0;
        buf_a[i] = [px[0] as f32 * a, px[1] as f32 * a, px[2] as f32 * a, a];
    }

    let mut buf_b = vec![[0.0f32; 4]; (w * h) as usize];
    for y in 0..hi {
        let row = (y * wi) as usize;
        for x in 0..wi {
            let mut acc = [0.0f32; 4];
            for (ki, &weight) in kernel.iter().enumerate() {
                let sx = (x + ki as i32 - r).clamp(0, wi - 1) as usize;
                let s = buf_a[row + sx];
                acc[0] += s[0] * weight;
                acc[1] += s[1] * weight;
                acc[2] += s[2] * weight;
                acc[3] += s[3] * weight;
            }
            buf_b[row + x as usize] = acc;
        }
    }

    let mut out = RgbaImage::new(w, h);
    for y in 0..hi {
        for x in 0..wi {
            let mut acc = [0.0f32; 4];
            for (ki, &weight) in kernel.iter().enumerate() {
                let sy = (y + ki as i32 - r).clamp(0, hi - 1) as usize;
                let s = buf_b[sy * (w as usize) + x as usize];
                acc[0] += s[0] * weight;
                acc[1] += s[1] * weight;
                acc[2] += s[2] * weight;
                acc[3] += s[3] * weight;
            }
            let a = acc[3];
            if a <= 1e-5 {
                out.put_pixel(x as u32, y as u32, Rgba([0, 0, 0, 0]));
            } else {
                out.put_pixel(
                    x as u32,
                    y as u32,
                    Rgba([
                        (acc[0] / a).round().clamp(0.0, 255.0) as u8,
                        (acc[1] / a).round().clamp(0.0, 255.0) as u8,
                        (acc[2] / a).round().clamp(0.0, 255.0) as u8,
                        (a * 255.0).round().clamp(0.0, 255.0) as u8,
                    ]),
                );
            }
        }
    }
    out
}

/// Porter-Duff SrcOver alpha blend of `src` onto `dst` at `(ox, oy)` with extra `opacity`.
pub fn alpha_blend_over(dst: &mut RgbaImage, src: &RgbaImage, ox: i32, oy: i32, opacity: f32) {
    let (dw, dh) = dst.dimensions();
    let (sw, sh) = src.dimensions();
    let op = opacity.clamp(0.0, 1.0);
    if op <= 0.0 {
        return;
    }

    for sy in 0..sh {
        let dy = oy + sy as i32;
        if dy < 0 || dy >= dh as i32 {
            continue;
        }
        for sx in 0..sw {
            let dx = ox + sx as i32;
            if dx < 0 || dx >= dw as i32 {
                continue;
            }
            let sp = src.get_pixel(sx, sy).0;
            let sa = (sp[3] as f32 / 255.0) * op;
            if sa <= 0.0 {
                continue;
            }
            let dp = dst.get_pixel(dx as u32, dy as u32).0;
            let da = dp[3] as f32 / 255.0;
            let out_a = sa + da * (1.0 - sa);
            if out_a <= 1e-5 {
                dst.put_pixel(dx as u32, dy as u32, Rgba([0, 0, 0, 0]));
            } else {
                let r = (sp[0] as f32 * sa + dp[0] as f32 * da * (1.0 - sa)) / out_a;
                let g = (sp[1] as f32 * sa + dp[1] as f32 * da * (1.0 - sa)) / out_a;
                let b = (sp[2] as f32 * sa + dp[2] as f32 * da * (1.0 - sa)) / out_a;
                dst.put_pixel(
                    dx as u32,
                    dy as u32,
                    Rgba([
                        r.round().clamp(0.0, 255.0) as u8,
                        g.round().clamp(0.0, 255.0) as u8,
                        b.round().clamp(0.0, 255.0) as u8,
                        (out_a * 255.0).round().clamp(0.0, 255.0) as u8,
                    ]),
                );
            }
        }
    }
}

pub fn non_transparent_bounds(img: &RgbaImage) -> Option<(u32, u32, u32, u32)> {
    let (w, h) = img.dimensions();
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut found = false;

    for y in 0..h {
        for x in 0..w {
            if img.get_pixel(x, y)[3] > 0 {
                found = true;
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    if found {
        Some((min_x, min_y, max_x, max_y))
    } else {
        None
    }
}

/// Crop tightly to inclusive non-transparent pixel bounds (fixing Java v2.2.1's 1px truncation bug).
pub fn auto_crop(img: &RgbaImage) -> RgbaImage {
    let Some((min_x, min_y, max_x, max_y)) = non_transparent_bounds(img) else {
        return RgbaImage::from_pixel(1, 1, Rgba([0, 0, 0, 0]));
    };
    let cw = max_x - min_x + 1;
    let ch = max_y - min_y + 1;
    let mut out = RgbaImage::new(cw, ch);
    for y in 0..ch {
        for x in 0..cw {
            out.put_pixel(x, y, *img.get_pixel(min_x + x, min_y + y));
        }
    }
    out
}

/// Center `img` on a transparent canvas of `(target_w, target_h)` (matches `ImageUtil.resizeCanvas`).
pub fn center_on_canvas(img: &RgbaImage, target_w: u32, target_h: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    if w == target_w && h == target_h {
        return img.clone();
    }
    let mut out = RgbaImage::from_pixel(target_w.max(1), target_h.max(1), Rgba([0, 0, 0, 0]));
    let ox = (target_w as i32 - w as i32) / 2;
    let oy = (target_h as i32 - h as i32) / 2;
    alpha_blend_over(&mut out, img, ox, oy, 1.0);
    out
}
