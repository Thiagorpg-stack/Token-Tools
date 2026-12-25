use image::{GrayImage, Luma, Rgba, RgbaImage};
use std::collections::VecDeque;

/// Perceptual weighted color distance normalized to roughly `0.0..=100.0`.
#[inline]
fn color_distance_pct(a: [u8; 3], b: [u8; 3]) -> f32 {
    let rmean = (a[0] as f32 + b[0] as f32) * 0.5;
    let dr = a[0] as f32 - b[0] as f32;
    let dg = a[1] as f32 - b[1] as f32;
    let db = a[2] as f32 - b[2] as f32;
    let wr = 2.0 + rmean / 256.0;
    let wg = 4.0;
    let wb = 2.0 + (255.0 - rmean) / 256.0;
    // Max possible squared weighted distance is ~ 9 * 255^2 ≈ 585_225; sqrt ≈ 765
    ((wr * dr * dr + wg * dg * dg + wb * db * db).sqrt() / 765.0) * 100.0
}

fn sample_patch_rgb(img: &RgbaImage, cx: u32, cy: u32) -> Option<[u8; 3]> {
    let (w, h) = img.dimensions();
    let mut sum = [0u32; 3];
    let mut count = 0u32;
    let x0 = cx.saturating_sub(1);
    let y0 = cy.saturating_sub(1);
    let x1 = (cx + 1).min(w.saturating_sub(1));
    let y1 = (cy + 1).min(h.saturating_sub(1));
    for y in y0..=y1 {
        for x in x0..=x1 {
            let p = img.get_pixel(x, y).0;
            if p[3] >= 16 {
                sum[0] += p[0] as u32;
                sum[1] += p[1] as u32;
                sum[2] += p[2] as u32;
                count += 1;
            }
        }
    }
    if count == 0 {
        None
    } else {
        Some([
            (sum[0] / count) as u8,
            (sum[1] / count) as u8,
            (sum[2] / count) as u8,
        ])
    }
}

/// 1-click Auto-Corner background removal (flood-fills from all 4 image corners).
/// Returns an erase mask (`255` = erased background, `0` = preserved subject).
pub fn auto_corner_remove_bg(img: &RgbaImage, tolerance: f32, feather_px: f32) -> GrayImage {
    let (w, h) = img.dimensions();
    let mut mask = GrayImage::from_pixel(w, h, Luma([0u8]));
    if w == 0 || h == 0 {
        return mask;
    }

    let corners = [
        (0u32, 0u32),
        (w - 1, 0),
        (0, h - 1),
        (w - 1, h - 1),
    ];

    let mut visited = vec![false; (w as usize) * (h as usize)];
    let tol = tolerance.clamp(1.0, 95.0);

    for (cx, cy) in corners {
        let Some(seed_rgb) = sample_patch_rgb(img, cx, cy) else {
            continue;
        };
        let mut queue = VecDeque::new();
        let start_idx = (cy as usize) * (w as usize) + (cx as usize);
        if visited[start_idx] {
            continue;
        }
        visited[start_idx] = true;
        queue.push_back((cx, cy));

        while let Some((x, y)) = queue.pop_front() {
            let p = img.get_pixel(x, y).0;
            if p[3] < 16 || color_distance_pct([p[0], p[1], p[2]], seed_rgb) <= tol {
                mask.put_pixel(x, y, Luma([255]));
                let neighbors = [
                    (x.wrapping_sub(1), y, x > 0),
                    (x + 1, y, x + 1 < w),
                    (x, y.wrapping_sub(1), y > 0),
                    (x, y + 1, y + 1 < h),
                ];
                for (nx, ny, ok) in neighbors {
                    if !ok {
                        continue;
                    }
                    let nidx = (ny as usize) * (w as usize) + (nx as usize);
                    if !visited[nidx] {
                        visited[nidx] = true;
                        queue.push_back((nx, ny));
                    }
                }
            }
        }
    }

    if feather_px > 0.1 {
        feather_mask_in_place(&mut mask, feather_px);
    }
    mask
}

/// Magic Wand selection into `mask` starting at `(seed_x, seed_y)`.
/// - `contiguous == true`: flood-fill contiguous matching pixels.
/// - `contiguous == false`: match all pixels across the image within `tolerance`.
/// - `erase == true`: writes `255` (erase); `false`: writes `0` (restore).
pub fn magic_wand_mask(
    img: &RgbaImage,
    mask: &mut GrayImage,
    seed_x: u32,
    seed_y: u32,
    tolerance: f32,
    contiguous: bool,
    erase: bool,
    feather_px: f32,
) {
    let (w, h) = img.dimensions();
    if seed_x >= w || seed_y >= h || mask.dimensions() != (w, h) {
        return;
    }
    let sp = img.get_pixel(seed_x, seed_y).0;
    let seed_rgb = [sp[0], sp[1], sp[2]];
    let tol = tolerance.clamp(1.0, 95.0);
    let target = if erase { 255u8 } else { 0u8 };

    let mut delta = GrayImage::from_pixel(w, h, Luma([0u8]));

    if contiguous {
        let mut visited = vec![false; (w as usize) * (h as usize)];
        let mut queue = VecDeque::new();
        visited[(seed_y as usize) * (w as usize) + (seed_x as usize)] = true;
        queue.push_back((seed_x, seed_y));

        while let Some((x, y)) = queue.pop_front() {
            let p = img.get_pixel(x, y).0;
            if color_distance_pct([p[0], p[1], p[2]], seed_rgb) <= tol {
                delta.put_pixel(x, y, Luma([255]));
                let neighbors = [
                    (x.wrapping_sub(1), y, x > 0),
                    (x + 1, y, x + 1 < w),
                    (x, y.wrapping_sub(1), y > 0),
                    (x, y + 1, y + 1 < h),
                ];
                for (nx, ny, ok) in neighbors {
                    if !ok {
                        continue;
                    }
                    let nidx = (ny as usize) * (w as usize) + (nx as usize);
                    if !visited[nidx] {
                        visited[nidx] = true;
                        queue.push_back((nx, ny));
                    }
                }
            }
        }
    } else {
        for y in 0..h {
            for x in 0..w {
                let p = img.get_pixel(x, y).0;
                if color_distance_pct([p[0], p[1], p[2]], seed_rgb) <= tol {
                    delta.put_pixel(x, y, Luma([255]));
                }
            }
        }
    }

    if feather_px > 0.1 {
        feather_mask_in_place(&mut delta, feather_px);
    }

    for (dst, src) in mask.as_mut().iter_mut().zip(delta.as_raw().iter()) {
        let a = *src as f32 / 255.0;
        if a > 0.0 {
            if target == 255 {
                *dst = (*dst).max(*src);
            } else {
                *dst = ((*dst as f32) * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// Paint a smooth circular anti-aliased brush stroke between `p0` and `p1` in mask pixel space.
pub fn paint_mask_stroke(
    mask: &mut GrayImage,
    p0: (f32, f32),
    p1: (f32, f32),
    radius: f32,
    hardness: f32,
    target_value: u8,
) {
    let r = radius.max(1.0);
    let dx = p1.0 - p0.0;
    let dy = p1.1 - p0.1;
    let dist = (dx * dx + dy * dy).sqrt();
    let step = (r * 0.25).max(1.0);
    let steps = (dist / step).ceil().max(1.0) as u32;
    let hard = hardness.clamp(0.0, 1.0);

    let (w, h) = mask.dimensions();
    let wi = w as i32;
    let hi = h as i32;
    let ir = r.ceil() as i32;

    for s in 0..=steps {
        let t = s as f32 / steps as f32;
        let cx = p0.0 + dx * t;
        let cy = p0.1 + dy * t;
        let x0 = (cx.floor() as i32 - ir).max(0);
        let y0 = (cy.floor() as i32 - ir).max(0);
        let x1 = (cx.ceil() as i32 + ir).min(wi - 1);
        let y1 = (cy.ceil() as i32 + ir).min(hi - 1);

        for y in y0..=y1 {
            let py = y as f32 + 0.5 - cy;
            for x in x0..=x1 {
                let px = x as f32 + 0.5 - cx;
                let d = (px * px + py * py).sqrt() / r;
                if d >= 1.0 {
                    continue;
                }
                let strength = if d <= hard || hard >= 0.999 {
                    1.0
                } else {
                    let u = (1.0 - (d - hard) / (1.0 - hard)).clamp(0.0, 1.0);
                    u * u * (3.0 - 2.0 * u) // smoothstep
                };
                let cur = mask.get_pixel(x as u32, y as u32)[0];
                let next = if target_value == 255 {
                    let v = (strength * 255.0).round() as u8;
                    cur.max(v)
                } else {
                    ((cur as f32) * (1.0 - strength)).round().clamp(0.0, 255.0) as u8
                };
                mask.put_pixel(x as u32, y as u32, Luma([next]));
            }
        }
    }
}

/// Scanline even-odd polygon fill into `mask` (for Pop-Out Polygon Lasso).
pub fn fill_mask_polygon(mask: &mut GrayImage, points: &[(f32, f32)], value: u8) {
    let (w, h) = mask.dimensions();
    if points.len() < 3 || w == 0 || h == 0 {
        return;
    }
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for &(_, y) in points {
        if y.is_finite() {
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
    }
    if !min_y.is_finite() || !max_y.is_finite() || max_y < 0.0 || min_y >= h as f32 {
        return;
    }
    let y0 = (min_y.floor() as i32).clamp(0, h as i32 - 1);
    let y1 = (max_y.ceil() as i32).clamp(0, h as i32 - 1);

    let mut xs = Vec::with_capacity(points.len());
    for y in y0..=y1 {
        let sy = y as f32 + 0.5;
        xs.clear();
        let n = points.len();
        for i in 0..n {
            let (x_a, y_a) = points[i];
            let (x_b, y_b) = points[(i + 1) % n];
            if (y_a <= sy && y_b > sy) || (y_b <= sy && y_a > sy) {
                let t = (sy - y_a) / (y_b - y_a);
                xs.push(x_a + t * (x_b - x_a));
            }
        }
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        for pair in xs.chunks_exact(2) {
            if pair[1] < 0.0 || pair[0] >= w as f32 {
                continue;
            }
            let x_start = (pair[0].floor() as i32).clamp(0, w as i32 - 1);
            let x_end = (pair[1].ceil() as i32).clamp(0, w as i32 - 1);
            for x in x_start..=x_end {
                mask.put_pixel(x as u32, y as u32, Luma([value]));
            }
        }
    }
}

/// Apply `erase_mask` (`255` = fully transparent) to `img`, with 2-stage edge halo defringing
/// (eliminates white/bright background crusts around fur, weapons, capes, and hair).
pub fn apply_erase_mask(
    img: &RgbaImage,
    erase_mask: &GrayImage,
    decontaminate_halos: bool,
) -> RgbaImage {
    let (w, h) = img.dimensions();
    if erase_mask.dimensions() != (w, h) {
        return img.clone();
    }
    let mut out = img.clone();
    for y in 0..h {
        for x in 0..w {
            let em = erase_mask.get_pixel(x, y)[0];
            if em == 0 {
                continue;
            }
            let mut p = *out.get_pixel(x, y);
            if em == 255 {
                out.put_pixel(x, y, Rgba([0, 0, 0, 0]));
            } else {
                let keep = (255 - em) as f32 / 255.0;
                p[3] = ((p[3] as f32) * keep).round().clamp(0.0, 255.0) as u8;
                out.put_pixel(x, y, p);
            }
        }
    }

    if decontaminate_halos && w >= 5 && h >= 5 {
        let snapshot = out.clone();
        // Identify deeply-interior opaque pixels (not directly adjacent to transparency)
        let mut deep_opaque = vec![false; (w as usize) * (h as usize)];
        for y in 1..(h - 1) {
            for x in 1..(w - 1) {
                let p = snapshot.get_pixel(x, y).0;
                if p[3] < 248 {
                    continue;
                }
                let all_solid = snapshot.get_pixel(x - 1, y)[3] >= 240
                    && snapshot.get_pixel(x + 1, y)[3] >= 240
                    && snapshot.get_pixel(x, y - 1)[3] >= 240
                    && snapshot.get_pixel(x, y + 1)[3] >= 240;
                deep_opaque[(y * w + x) as usize] = all_solid;
            }
        }

        // Pull true foreground RGB from nearby deeply-interior pixels onto semi-transparent
        // and 1px outer boundary pixels to eliminate bright/white halo crusts!
        let wi = w as i32;
        let hi = h as i32;
        for y in 1..(h - 1) {
            for x in 1..(w - 1) {
                let p = snapshot.get_pixel(x, y).0;
                if p[3] == 0 {
                    continue;
                }
                let idx = (y * w + x) as usize;
                let is_boundary = !deep_opaque[idx];
                if !is_boundary {
                    continue;
                }

                // Sample deeply-interior opaque pixels in a 5x5 neighborhood
                let mut sum = [0u32; 3];
                let mut cnt = 0u32;
                let y0 = (y as i32 - 2).max(0);
                let y1 = (y as i32 + 2).min(hi - 1);
                let x0 = (x as i32 - 2).max(0);
                let x1 = (x as i32 + 2).min(wi - 1);
                for ny in y0..=y1 {
                    for nx in x0..=x1 {
                        let nidx = (ny as u32 * w + nx as u32) as usize;
                        if deep_opaque[nidx] {
                            let np = snapshot.get_pixel(nx as u32, ny as u32).0;
                            sum[0] += np[0] as u32;
                            sum[1] += np[1] as u32;
                            sum[2] += np[2] as u32;
                            cnt += 1;
                        }
                    }
                }
                if cnt > 0 {
                    let avg_r = (sum[0] / cnt) as f32;
                    let avg_g = (sum[1] / cnt) as f32;
                    let avg_b = (sum[2] / cnt) as f32;
                    let p_luma = 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32;
                    let avg_luma = 0.299 * avg_r + 0.587 * avg_g + 0.114 * avg_b;

                    // Stronger color replacement if semi-transparent OR suspiciously bright white fringe
                    let is_white_fringe = p_luma > 215.0 && (p_luma - avg_luma) > 28.0;
                    if p[3] < 245 || is_white_fringe {
                        let blend = if is_white_fringe { 0.85 } else { 0.72 };
                        let r = (p[0] as f32 * (1.0 - blend) + avg_r * blend).round().clamp(0.0, 255.0) as u8;
                        let g = (p[1] as f32 * (1.0 - blend) + avg_g * blend).round().clamp(0.0, 255.0) as u8;
                        let b = (p[2] as f32 * (1.0 - blend) + avg_b * blend).round().clamp(0.0, 255.0) as u8;
                        let a = if is_white_fringe && p[3] >= 200 {
                            (p[3] as f32 * 0.78).round() as u8
                        } else {
                            p[3]
                        };
                        out.put_pixel(x, y, Rgba([r, g, b, a]));
                    }
                }
            }
        }
    }
    out
}

/// 1-Click **Auto Pop-Out ("3D Frame Break")** mask generator!
/// Uses a smooth parabolic upper-arch transition inside the token ring interior (`y_cut(x) = -0.04 - 0.65 * x^2`)
/// so the character's head, helmet, horns, ears, or raised weapon cleanly break OVER the top border
/// while keeping the side & bottom border 100% continuous and unbroken!
///
/// If the portrait has an opaque background and no `existing_erase` mask, automatically runs
/// `smart_foreground_cutout` first so background pixels never bleed over the ring.
/// Returns `(optional_new_erase_mask, popout_mask)`.
pub fn compute_auto_popout_mask(
    portrait: &RgbaImage,
    existing_erase: Option<&GrayImage>,
    comp: &crate::model::TokenComposition,
) -> (Option<GrayImage>, GrayImage) {
    let (pw, ph) = portrait.dimensions();
    if pw == 0 || ph == 0 {
        return (None, GrayImage::new(pw, ph));
    }

    // 1. Ensure clean subject cutout (transparent background) so Pop-Out never floats a square background block!
    // Guard against mismatched mask dimensions (defense-in-depth against portrait/mask desync).
    let existing_erase = existing_erase.filter(|m| m.dimensions() == (pw, ph));
    let mut new_erase: Option<GrayImage> = None;
    let effective_erase: Option<&GrayImage> = if existing_erase.is_some() {
        existing_erase
    } else {
        // Check if portrait already has transparent perimeter
        let mut trans = 0u32;
        let perim = (pw + ph) * 2;
        for x in 0..pw {
            if portrait.get_pixel(x, 0)[3] < 30 { trans += 1; }
            if portrait.get_pixel(x, ph - 1)[3] < 30 { trans += 1; }
        }
        for y in 0..ph {
            if portrait.get_pixel(0, y)[3] < 30 { trans += 1; }
            if portrait.get_pixel(pw - 1, y)[3] < 30 { trans += 1; }
        }
        if trans * 100 < perim * 35 {
            new_erase = Some(crate::ai_bg::smart_foreground_cutout(portrait, 0.52));
            new_erase.as_ref()
        } else {
            None
        }
    };

    // 2. Project each portrait pixel into normalized ring coordinates `(nx, ny)` in `[-1..1]`
    //    matching `render_transformed_layer` exactly.
    let tf = &comp.portrait_transform;
    let half_w = (comp.overlay_width.max(1) as f64) * 0.5;
    let half_h = (comp.overlay_height.max(1) as f64) * 0.5;
    let scx = pw as f64 * 0.5;
    let scy = ph as f64 * 0.5;
    let rad = tf.rotation_deg.to_radians();
    let cos_r = rad.cos();
    let sin_r = rad.sin();
    let sign_x = if tf.flip_x { -1.0 } else { 1.0 };
    let sign_y = if tf.flip_y { -1.0 } else { 1.0 };

    let mut pop = GrayImage::from_pixel(pw, ph, Luma([0u8]));

    for py in 0..ph {
        let ly = (py as f64 + 0.5 - scy) * sign_y * tf.scale;
        for px in 0..pw {
            // Respect subject alpha cleanly (skip background pixels!)
            let mut a = portrait.get_pixel(px, py)[3];
            if let Some(em) = effective_erase {
                let keep = 255u16.saturating_sub(em.get_pixel(px, py)[0] as u16);
                a = ((a as u16 * keep) / 255) as u8;
            }
            if a < 12 {
                continue;
            }

            let lx = (px as f64 + 0.5 - scx) * sign_x * tf.scale;
            let dx = lx * cos_r - ly * sin_r + tf.translate_x;
            let dy = lx * sin_r + ly * cos_r + tf.translate_y;

            let nx = (dx / half_w) as f32;
            let ny = (dy / half_h) as f32;

            // Parabolic arch curve:
            //   - At center (nx = 0): transition at ny = -0.16 (safely inside upper ring opening)
            //   - At sides (|nx| = 0.85): rises to ny = -0.68 (keeps left & right ring walls 100% intact!)
            //   - Prevents hard horizontal slicing across left/right sides of the circular frame!
            let arch_y = -0.16 - 0.72 * nx * nx;
            let feather = 0.14f32;
            if ny < arch_y + feather {
                let t = ((arch_y + feather - ny) / (2.0 * feather)).clamp(0.0, 1.0);
                // Smoothstep curve for invisible internal junction
                let s = t * t * (3.0 - 2.0 * t);
                let val = (s * 255.0).round().clamp(0.0, 255.0) as u8;
                pop.put_pixel(px, py, Luma([val]));
            }
        }
    }

    (new_erase, pop)
}

/// Fast separable box/Gaussian feather on a single-channel mask.
pub(crate) fn feather_mask_in_place(mask: &mut GrayImage, radius: f32) {
    let r = radius.ceil() as i32;
    if r <= 0 {
        return;
    }
    let (w, h) = mask.dimensions();
    let wi = w as i32;
    let hi = h as i32;
    let sigma = (radius / 2.0).max(0.4);
    let two_sq = 2.0 * sigma * sigma;
    let mut kernel = Vec::with_capacity((2 * r + 1) as usize);
    let mut sum = 0.0f32;
    for k in -r..=r {
        let v = (-(k * k) as f32 / two_sq).exp();
        kernel.push(v);
        sum += v;
    }
    for v in &mut kernel {
        *v /= sum;
    }

    let raw = mask.as_raw();
    let mut tmp = vec![0.0f32; raw.len()];
    for y in 0..hi {
        let row = (y * wi) as usize;
        for x in 0..wi {
            let mut acc = 0.0f32;
            for (ki, &wt) in kernel.iter().enumerate() {
                let sx = (x + ki as i32 - r).clamp(0, wi - 1) as usize;
                acc += raw[row + sx] as f32 * wt;
            }
            tmp[row + x as usize] = acc;
        }
    }

    for y in 0..hi {
        for x in 0..wi {
            let mut acc = 0.0f32;
            for (ki, &wt) in kernel.iter().enumerate() {
                let sy = (y + ki as i32 - r).clamp(0, hi - 1) as usize;
                acc += tmp[sy * (w as usize) + x as usize] * wt;
            }
            mask.put_pixel(x as u32, y as u32, Luma([acc.round().clamp(0.0, 255.0) as u8]));
        }
    }
}
