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
    if points.len() < 3 {
        return;
    }
    let (w, h) = mask.dimensions();
    let mut min_y = h as f32;
    let mut max_y = 0.0f32;
    for &(_, y) in points {
        min_y = min_y.min(y);
        max_y = max_y.max(y);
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
            let x_start = (pair[0].floor() as i32).clamp(0, w as i32 - 1);
            let x_end = (pair[1].ceil() as i32).clamp(0, w as i32 - 1);
            for x in x_start..=x_end {
                mask.put_pixel(x as u32, y as u32, Luma([value]));
            }
        }
    }
}

/// Apply `erase_mask` (`255` = fully transparent) to `img`, optionally softening color fringes.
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

    // Light halo decontamination on semi-transparent boundary pixels: pulls RGB from nearest opaque interior neighbor
    if decontaminate_halos {
        let snapshot = out.clone();
        for y in 1..h.saturating_sub(1) {
            for x in 1..w.saturating_sub(1) {
                let p = snapshot.get_pixel(x, y).0;
                if p[3] == 0 || p[3] >= 245 {
                    continue;
                }
                let mut sum = [0u32; 3];
                let mut cnt = 0u32;
                for ny in (y - 1)..=(y + 1) {
                    for nx in (x - 1)..=(x + 1) {
                        let np = snapshot.get_pixel(nx, ny).0;
                        if np[3] >= 245 {
                            sum[0] += np[0] as u32;
                            sum[1] += np[1] as u32;
                            sum[2] += np[2] as u32;
                            cnt += 1;
                        }
                    }
                }
                if cnt > 0 {
                    let r = ((p[0] as u32 + (sum[0] / cnt) * 2) / 3) as u8;
                    let g = ((p[1] as u32 + (sum[1] / cnt) * 2) / 3) as u8;
                    let b = ((p[2] as u32 + (sum[2] / cnt) * 2) / 3) as u8;
                    out.put_pixel(x, y, Rgba([r, g, b, p[3]]));
                }
            }
        }
    }
    out
}

/// Fast separable box/Gaussian feather on a single-channel mask.
fn feather_mask_in_place(mask: &mut GrayImage, radius: f32) {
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
