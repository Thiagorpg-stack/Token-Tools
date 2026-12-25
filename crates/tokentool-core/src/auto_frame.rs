//! Smart Face / Head Auto-Framing (Roadmap #14):
//! Pure-Rust multi-cue subject + head/upper-body localization that cleanly frames full-body
//! fantasy/RPG art, transparent cutouts, and portraits into token rings (single & batch).

use crate::ai_bg::smart_foreground_cutout;
use crate::model::LayerTransform;
use image::{imageops::FilterType, GrayImage, RgbaImage};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SmartFrameFocus {
    /// Zooms tightly onto head & upper shoulders (best for VTT circular/shield tokens).
    PortraitHead,
    /// Shows head, shoulders, and upper chest/weapon framing.
    UpperBody,
    /// Tightly fits the full foreground subject inside the token.
    FullSubject,
}

impl Default for SmartFrameFocus {
    fn default() -> Self {
        Self::PortraitHead
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SmartFrameResult {
    pub transform: LayerTransform,
    /// Tight subject bounding box `[x0, y0, x1, y1]` in original portrait pixel coordinates.
    pub subject_bbox: [u32; 4],
    /// Estimated head/focal center `(x, y)` in original portrait pixel coordinates.
    pub focal_center: [f32; 2],
    /// Estimated head/focal radius in original portrait pixels.
    pub focal_radius: f32,
}

/// Computes an optimal `LayerTransform` framing the character's head/face (or full subject)
/// inside a `(target_w, target_h)` token canvas.
pub fn smart_auto_frame(
    portrait: &RgbaImage,
    erase_mask: Option<&GrayImage>,
    target_w: u32,
    target_h: u32,
    focus: SmartFrameFocus,
) -> SmartFrameResult {
    let (ow, oh) = portrait.dimensions();
    if ow == 0 || oh == 0 || target_w == 0 || target_h == 0 {
        return SmartFrameResult {
            transform: LayerTransform::default(),
            subject_bbox: [0, 0, ow, oh],
            focal_center: [ow as f32 * 0.5, oh as f32 * 0.5],
            focal_radius: ow.min(oh) as f32 * 0.25,
        };
    }

    // Work on <= 192px downsampled portrait for blistering < 8 ms batch speed.
    let scale_work = (192.0 / ow.max(oh) as f32).min(1.0);
    let w = ((ow as f32 * scale_work).round() as u32).max(16);
    let h = ((oh as f32 * scale_work).round() as u32).max(16);
    let small = if w == ow && h == oh {
        portrait.clone()
    } else {
        image::imageops::resize(portrait, w, h, FilterType::Triangle)
    };

    // 1. Build foreground weight map `fg[y * w + x]` in [0.0, 1.0]
    let mut fg = vec![0.0f32; (w * h) as usize];
    let mut opaque_count = 0u32;
    let mut trans_count = 0u32;
    let small_erase = erase_mask.map(|m| {
        if m.dimensions() == (w, h) {
            m.clone()
        } else {
            image::imageops::resize(m, w, h, FilterType::Triangle)
        }
    });

    for y in 0..h {
        for x in 0..w {
            let mut a = small.get_pixel(x, y)[3] as f32 / 255.0;
            if let Some(ref em) = small_erase {
                a *= 1.0 - (em.get_pixel(x, y)[0] as f32 / 255.0);
            }
            if a > 0.15 {
                opaque_count += 1;
            } else {
                trans_count += 1;
            }
            fg[(y * w + x) as usize] = a;
        }
    }

    // If image is mostly opaque (no pre-existing cutout), derive foreground via Smart Cutout!
    let has_alpha_cutout = trans_count > (w * h) / 14 && opaque_count > (w * h) / 40;
    if !has_alpha_cutout {
        let auto_erase = smart_foreground_cutout(&small, 0.48);
        let mut fg_sum = 0.0f32;
        for y in 0..h {
            for x in 0..w {
                let v = 1.0 - (auto_erase.get_pixel(x, y)[0] as f32 / 255.0);
                fg[(y * w + x) as usize] = v;
                fg_sum += v;
            }
        }
        // Guard against completely uniform solid images
        if fg_sum < (w * h) as f32 * 0.03 {
            for v in &mut fg {
                *v = 1.0;
            }
        }
    }

    // 2. Compute tight foreground bounding box using exact crown/edge threshold
    //    (using peak-relative row/col presence instead of cumulative mass quantiles so a narrow
    //    head above a wide cloak/armor is NEVER clipped off!)
    let mut row_mass = vec![0.0f32; h as usize];
    let mut col_mass = vec![0.0f32; w as usize];
    let mut peak_row = 0.0f32;
    let mut peak_col = 0.0f32;
    for y in 0..h {
        let mut rm = 0.0f32;
        for x in 0..w {
            let v = fg[(y * w + x) as usize];
            rm += v;
            col_mass[x as usize] += v;
        }
        row_mass[y as usize] = rm;
        if rm > peak_row {
            peak_row = rm;
        }
    }
    for &cm in &col_mass {
        if cm > peak_col {
            peak_col = cm;
        }
    }

    let (fy0, fy1) = presence_bounds(&row_mass, peak_row * 0.03);
    let (fx0, fx1) = presence_bounds(&col_mass, peak_col * 0.03);
    let fw = (fx1 - fx0).max(4) as f32;
    let fh = (fy1 - fy0).max(4) as f32;

    // 3. Compute Sobel edge/detail energy map (faces, eyes, helmets, crests have dense detail)
    let mut detail = vec![0.0f32; (w * h) as usize];
    for y in 1..(h - 1) {
        for x in 1..(w - 1) {
            let idx = (y * w + x) as usize;
            let l_l = luma_of(small.get_pixel(x - 1, y));
            let l_r = luma_of(small.get_pixel(x + 1, y));
            let l_u = luma_of(small.get_pixel(x, y - 1));
            let l_d = luma_of(small.get_pixel(x, y + 1));
            let grad = ((l_r - l_l).powi(2) + (l_d - l_u).powi(2)).sqrt();
            detail[idx] = grad * fg[idx];
        }
    }

    // 4. Localize head / face center inside the upper zone of the foreground subject
    let aspect_fg = fh / fw.max(1.0);
    let is_full_or_three_quarter = aspect_fg > 1.22 || (oh as f32 / ow.max(1) as f32) > 1.25;

    let (focal_x_w, focal_y_w, focal_r_w) = match focus {
        SmartFrameFocus::FullSubject => {
            let cx = (fx0 + fx1) as f32 * 0.5;
            let cy = (fy0 + fy1) as f32 * 0.5;
            let r = fw.max(fh) * 0.5;
            (cx, cy, r)
        }
        SmartFrameFocus::PortraitHead | SmartFrameFocus::UpperBody => {
            // Search band for head/face: for tall full-body standing figures, a humanoid head
            // sits in the top ~24% of the subject height; for busts/squares, top ~50%.
            let band_top = fy0.min(h.saturating_sub(1));
            let band_frac = if is_full_or_three_quarter { 0.25 } else { 0.50 };
            let band_bot = (band_top + (fh * band_frac).round() as u32)
                .min(fy1.saturating_add(1))
                .max(band_top.saturating_add(1))
                .min(h);

            let mut w_x_sum = 0.0f32;
            let mut w_y_sum = 0.0f32;
            let mut w_total = 0.0f32;
            let mut head_width_sum = 0.0f32;
            let mut head_rows = 0u32;

            for y in band_top..band_bot {
                let rel_y = (y - band_top) as f32 / (band_bot - band_top).max(1) as f32;
                // Bell preference peaking around eye/face level of head band
                let y_prior = (1.0 - (rel_y - 0.46).abs() * 1.35).clamp(0.25, 1.0);
                let mut row_x0 = w;
                let mut row_x1 = 0u32;
                let mut row_wx = 0.0f32;
                let mut row_w = 0.0f32;
                for x in fx0..=fx1.min(w - 1) {
                    let idx = (y * w + x) as usize;
                    let m = fg[idx];
                    if m > 0.25 {
                        row_x0 = row_x0.min(x);
                        row_x1 = row_x1.max(x);
                    }
                    let px = small.get_pixel(x, y);
                    let skin_cue = skin_or_focal_cue(px[0], px[1], px[2]);
                    let weight = m * (0.45 + 0.9 * (detail[idx] / 40.0).min(1.5) + 0.40 * skin_cue);
                    row_wx += x as f32 * weight;
                    row_w += weight;
                }
                if row_w > 1e-4 {
                    // Normalize per-row mass so wide armored shoulders NEVER drown out the narrower head!
                    let row_cx = row_wx / row_w;
                    let row_score = y_prior * (0.6 + 0.4 * (row_w / fw.max(1.0)).min(1.5));
                    w_x_sum += row_cx * row_score;
                    w_y_sum += y as f32 * row_score;
                    w_total += row_score;
                }
                if row_x1 > row_x0 {
                    head_width_sum += (row_x1 - row_x0) as f32;
                    head_rows += 1;
                }
            }

            let hx = if w_total > 1e-3 {
                w_x_sum / w_total
            } else {
                (fx0 + fx1) as f32 * 0.5
            };
            let hy = if w_total > 1e-3 {
                w_y_sum / w_total
            } else {
                fy0 as f32 + fh * if is_full_or_three_quarter { 0.13 } else { 0.34 }
            };

            let avg_head_w = if head_rows > 0 {
                head_width_sum / head_rows as f32
            } else {
                fw * 0.42
            };

            // Estimate head+shoulders framing radius
            let base_r = if is_full_or_three_quarter {
                let head_h_est = (fh * 0.18).max(avg_head_w * 0.85);
                head_h_est.max(fw * 0.28).min(fw * 0.62)
            } else {
                fw.min(fh) * 0.44
            };
            let r = match focus {
                SmartFrameFocus::PortraitHead => base_r * 1.18,
                SmartFrameFocus::UpperBody => base_r * 1.60,
                SmartFrameFocus::FullSubject => fw.max(fh) * 0.5,
            };
            (hx, hy, r.max(8.0))
        }
    };

    // Map back to original portrait pixel coordinates
    let inv_s = 1.0 / scale_work;
    let orig_fx = focal_x_w * inv_s;
    let orig_fy = focal_y_w * inv_s;
    let orig_r = focal_r_w * inv_s;
    let bbox = [
        ((fx0 as f32 * inv_s).floor() as u32).min(ow),
        ((fy0 as f32 * inv_s).floor() as u32).min(oh),
        ((fx1 as f32 * inv_s).ceil() as u32).min(ow),
        ((fy1 as f32 * inv_s).ceil() as u32).min(oh),
    ];

    // Desired scale: place focal diameter (`2 * orig_r`) comfortably inside target token diameter
    let target_min = target_w.min(target_h) as f64;
    let desired_frac = match focus {
        SmartFrameFocus::PortraitHead => 0.86,
        SmartFrameFocus::UpperBody => 0.90,
        SmartFrameFocus::FullSubject => 0.88,
    };
    let mut scale = (target_min * desired_frac) / (2.0 * orig_r as f64).max(1.0);
    // Clamp sensible scale bounds so tiny noise can't zoom 20x or shrink to invisibility
    let fit_scale = (target_w as f64 / ow as f64).min(target_h as f64 / oh as f64);
    let fill_scale = (target_w as f64 / ow as f64).max(target_h as f64 / oh as f64);
    scale = match focus {
        SmartFrameFocus::FullSubject => scale.clamp(fit_scale * 0.75, fill_scale * 2.5),
        SmartFrameFocus::UpperBody => scale.clamp(fit_scale * 0.90, fill_scale * 3.5),
        SmartFrameFocus::PortraitHead => scale.clamp(fit_scale * 0.95, fill_scale * 4.5),
    };

    // Place focal point slightly above vertical center (y = 43% for head tokens) for natural headroom
    let target_x = target_w as f64 * 0.5;
    let target_y = match focus {
        SmartFrameFocus::PortraitHead => target_h as f64 * 0.43,
        SmartFrameFocus::UpperBody => target_h as f64 * 0.46,
        SmartFrameFocus::FullSubject => target_h as f64 * 0.50,
    };

    let mut tx = (target_x - target_w as f64 * 0.5) - (orig_fx as f64 - ow as f64 * 0.5) * scale;
    let mut ty = (target_y - target_h as f64 * 0.5) - (orig_fy as f64 - oh as f64 * 0.5) * scale;

    // Ensure the subject's top crown (`bbox[1]`) stays comfortably inside the upper token edge (min ~12% headroom)
    if focus != SmartFrameFocus::FullSubject {
        let crown_dst_y = target_h as f64 * 0.5 + ty + (bbox[1] as f64 - oh as f64 * 0.5) * scale;
        let min_crown_y = target_h as f64 * 0.12;
        let max_crown_y = target_h as f64 * 0.24;
        if crown_dst_y < min_crown_y {
            ty += min_crown_y - crown_dst_y;
        } else if crown_dst_y > max_crown_y {
            ty -= (crown_dst_y - max_crown_y) * 0.5;
        }
    }

    // Prevent horizontal blank gaps when the portrait is opaque & wider than target
    if !has_alpha_cutout {
        let half_scaled_w = ow as f64 * 0.5 * scale;
        let half_scaled_h = oh as f64 * 0.5 * scale;
        let max_tx = (half_scaled_w - target_w as f64 * 0.5).max(0.0);
        let max_ty = (half_scaled_h - target_h as f64 * 0.5).max(0.0);
        tx = tx.clamp(-max_tx, max_tx);
        ty = ty.clamp(-max_ty, max_ty);
    }

    SmartFrameResult {
        transform: LayerTransform {
            translate_x: tx,
            translate_y: ty,
            scale,
            rotation_deg: 0.0,
            flip_x: false,
            flip_y: false,
        },
        subject_bbox: bbox,
        focal_center: [orig_fx, orig_fy],
        focal_radius: orig_r,
    }
}

fn presence_bounds(hist: &[f32], min_val: f32) -> (u32, u32) {
    if hist.is_empty() || min_val <= 1e-6 {
        return (0, hist.len().saturating_sub(1) as u32);
    }
    let lo = hist
        .iter()
        .position(|&v| v >= min_val)
        .unwrap_or(0) as u32;
    let hi = hist
        .iter()
        .rposition(|&v| v >= min_val)
        .unwrap_or(hist.len().saturating_sub(1)) as u32;
    (lo, hi.max(lo))
}

#[inline]
fn luma_of(px: &image::Rgba<u8>) -> f32 {
    0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32
}

/// Soft multi-species facial/helm focal cue (responds gently to human/elf/tiefling skin tones
/// AND bright glowing eyes/metallic highlights without excluding armored or monstrous art).
#[inline]
fn skin_or_focal_cue(r: u8, g: u8, b: u8) -> f32 {
    let rf = r as f32;
    let gf = g as f32;
    let bf = b as f32;
    // Broad YCbCr skin gamut
    let cb = 128.0 - 0.168736 * rf - 0.331264 * gf + 0.5 * bf;
    let cr = 128.0 + 0.5 * rf - 0.418688 * gf - 0.081312 * bf;
    let skin: f32 = if (75.0..=130.0).contains(&cb) && (130.0..=178.0).contains(&cr) {
        1.0
    } else {
        0.0
    };
    // High-saturation focal accents (glowing visor, magic eyes, plumes)
    let mx = rf.max(gf).max(bf);
    let mn = rf.min(gf).min(bf);
    let sat = if mx > 40.0 { (mx - mn) / mx } else { 0.0 };
    let glow: f32 = if sat > 0.55 && mx > 160.0 { 0.8 } else { 0.0 };
    skin.max(glow)
}
