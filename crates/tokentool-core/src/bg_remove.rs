use image::{GrayImage, Luma, Rgba, RgbaImage};
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrushShape {
    Circle,
    Square,
    Diamond,
}

impl BrushShape {
    pub const ALL: &'static [Self] = &[Self::Circle, Self::Square, Self::Diamond];

    pub fn label(self) -> &'static str {
        match self {
            Self::Circle => "Circle",
            Self::Square => "Square",
            Self::Diamond => "Diamond",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopOutRegion {
    TopArch,
    TopAndSides,
    AllOutside,
}

impl PopOutRegion {
    pub const ALL: &'static [Self] = &[Self::TopArch, Self::TopAndSides, Self::AllOutside];

    pub fn label(self) -> &'static str {
        match self {
            Self::TopArch => "Top Arch",
            Self::TopAndSides => "Top & Sides",
            Self::AllOutside => "All Outside",
        }
    }
}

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
    let r = sum[0].checked_div(count)? as u8;
    let g = (sum[1] / count) as u8;
    let b = (sum[2] / count) as u8;
    Some([r, g, b])
}

/// 1-click Auto-Corner background removal (flood-fills from all 4 image corners with edge-aware barrier).
/// Returns an erase mask (`255` = erased background, `0` = preserved subject).
pub fn auto_corner_remove_bg(img: &RgbaImage, tolerance: f32, feather_px: f32) -> GrayImage {
    auto_corner_remove_bg_ex(img, tolerance, feather_px, true)
}

/// Extended Auto-Corner background removal with optional Sobel/step edge-aware contour barrier
/// so flood-fill stops cleanly at character ink outlines instead of leaking into fur or armor.
pub fn auto_corner_remove_bg_ex(
    img: &RgbaImage,
    tolerance: f32,
    feather_px: f32,
    edge_aware: bool,
) -> GrayImage {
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

    let mut visited = vec![0u8; (w as usize) * (h as usize)];
    let tol = if tolerance.is_finite() {
        tolerance.clamp(1.0, 95.0)
    } else {
        18.0
    };
    let feather_px = if feather_px.is_finite() {
        feather_px.clamp(0.0, 64.0)
    } else {
        0.0
    };
    let step_tol = (tol * 0.72).max(9.0);

    for (ci, (cx, cy)) in corners.into_iter().enumerate() {
        let tag = (ci + 1) as u8;
        let Some(seed_rgb) = sample_patch_rgb(img, cx, cy) else {
            continue;
        };
        let mut queue = VecDeque::new();
        let start_idx = (cy as usize) * (w as usize) + (cx as usize);
        if visited[start_idx] == tag || mask.get_pixel(cx, cy)[0] == 255 {
            continue;
        }
        visited[start_idx] = tag;
        queue.push_back((cx, cy));

        while let Some((x, y)) = queue.pop_front() {
            let p = img.get_pixel(x, y).0;
            let p_rgb = [p[0], p[1], p[2]];
            if p[3] < 16 || color_distance_pct(p_rgb, seed_rgb) <= tol {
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
                    if visited[nidx] == tag {
                        continue;
                    }
                    let np = img.get_pixel(nx, ny).0;
                    if edge_aware && p[3] >= 16 && np[3] >= 16 {
                        let step_d = color_distance_pct(p_rgb, [np[0], np[1], np[2]]);
                        if step_d > step_tol {
                            continue;
                        }
                    }
                    visited[nidx] = tag;
                    queue.push_back((nx, ny));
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
#[allow(clippy::too_many_arguments)]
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
    magic_wand_mask_ex(
        img,
        mask,
        seed_x,
        seed_y,
        tolerance,
        contiguous,
        erase,
        feather_px,
        false,
        None,
    );
}

/// Extended Magic Wand supporting:
/// - `edge_aware`: stops flood-fill from crossing strong character ink/outline contrast jumps
/// - `clip_polygon`: optionally restricts selection strictly inside a user-drawn Lasso polygon
#[allow(clippy::too_many_arguments)]
pub fn magic_wand_mask_ex(
    img: &RgbaImage,
    mask: &mut GrayImage,
    seed_x: u32,
    seed_y: u32,
    tolerance: f32,
    contiguous: bool,
    erase: bool,
    feather_px: f32,
    edge_aware: bool,
    clip_polygon: Option<&[(f32, f32)]>,
) {
    let (w, h) = img.dimensions();
    if seed_x >= w || seed_y >= h || mask.dimensions() != (w, h) {
        return;
    }

    let allowed_region: Option<GrayImage> = clip_polygon.filter(|pts| pts.len() >= 3).map(|pts| {
        let mut r = GrayImage::from_pixel(w, h, Luma([0u8]));
        fill_mask_polygon(&mut r, pts, 255);
        r
    });
    if let Some(ref region) = allowed_region {
        if region.get_pixel(seed_x, seed_y)[0] == 0 {
            return;
        }
    }

    let sp = img.get_pixel(seed_x, seed_y).0;
    let seed_rgb = [sp[0], sp[1], sp[2]];
    let seed_transparent = sp[3] < 16;
    let tol = if tolerance.is_finite() {
        tolerance.clamp(1.0, 95.0)
    } else {
        18.0
    };
    let feather_px = if feather_px.is_finite() {
        feather_px.clamp(0.0, 64.0)
    } else {
        0.0
    };
    let step_tol = (tol * 0.72).max(8.5);
    let target = if erase { 255u8 } else { 0u8 };
    let matches_seed = |p: [u8; 4]| -> bool {
        if seed_transparent {
            p[3] < 16
        } else {
            p[3] >= 16 && color_distance_pct([p[0], p[1], p[2]], seed_rgb) <= tol
        }
    };

    let mut delta = GrayImage::from_pixel(w, h, Luma([0u8]));

    if contiguous {
        let mut visited = vec![false; (w as usize) * (h as usize)];
        let mut queue = VecDeque::new();
        visited[(seed_y as usize) * (w as usize) + (seed_x as usize)] = true;
        queue.push_back((seed_x, seed_y));

        while let Some((x, y)) = queue.pop_front() {
            if let Some(ref region) = allowed_region {
                if region.get_pixel(x, y)[0] == 0 {
                    continue;
                }
            }
            let p = img.get_pixel(x, y).0;
            let p_rgb = [p[0], p[1], p[2]];
            if matches_seed(p) {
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
                    if visited[nidx] {
                        continue;
                    }
                    if let Some(ref region) = allowed_region {
                        if region.get_pixel(nx, ny)[0] == 0 {
                            continue;
                        }
                    }
                    if edge_aware && !seed_transparent {
                        let np = img.get_pixel(nx, ny).0;
                        if np[3] < 16 || color_distance_pct(p_rgb, [np[0], np[1], np[2]]) > step_tol {
                            continue;
                        }
                    }
                    visited[nidx] = true;
                    queue.push_back((nx, ny));
                }
            }
        }
    } else {
        for y in 0..h {
            for x in 0..w {
                if let Some(ref region) = allowed_region {
                    if region.get_pixel(x, y)[0] == 0 {
                        continue;
                    }
                }
                let p = img.get_pixel(x, y).0;
                if matches_seed(p) {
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
    paint_mask_stroke_shaped(mask, p0, p1, radius, hardness, target_value, BrushShape::Circle);
}

/// Paint an anti-aliased brush stroke with selectable shape (`Circle`, `Square`, or `Diamond`).
pub fn paint_mask_stroke_shaped(
    mask: &mut GrayImage,
    p0: (f32, f32),
    p1: (f32, f32),
    radius: f32,
    hardness: f32,
    target_value: u8,
    shape: BrushShape,
) {
    if !p0.0.is_finite()
        || !p0.1.is_finite()
        || !p1.0.is_finite()
        || !p1.1.is_finite()
        || !radius.is_finite()
    {
        return;
    }
    let r = radius.clamp(0.75, 512.0);
    let r_sq = r * r;
    let dx = p1.0 - p0.0;
    let dy = p1.1 - p0.1;
    let dist = (dx * dx + dy * dy).sqrt();
    let step = (r * 0.22).max(0.75);
    let steps = (dist / step).ceil().clamp(1.0, 4096.0) as u32;
    let hard = if hardness.is_finite() {
        hardness.clamp(0.0, 1.0)
    } else {
        0.5
    };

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
                let d = match shape {
                    BrushShape::Circle => {
                        let d2 = px * px + py * py;
                        if d2 >= r_sq {
                            continue;
                        }
                        d2.sqrt() / r
                    }
                    BrushShape::Square => px.abs().max(py.abs()) / r,
                    BrushShape::Diamond => (px.abs() + py.abs()) / r,
                };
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

/// Polygon fill with optional smooth border feathering (works for Pop-Out, Clip, Eraser, and Restore lassos).
pub fn fill_mask_polygon_feathered(
    mask: &mut GrayImage,
    points: &[(f32, f32)],
    value: u8,
    feather_px: f32,
) {
    let (w, h) = mask.dimensions();
    if points.len() < 3 || w == 0 || h == 0 {
        return;
    }
    if feather_px <= 0.1 {
        fill_mask_polygon(mask, points, value);
        return;
    }
    let mut delta = GrayImage::from_pixel(w, h, Luma([0u8]));
    fill_mask_polygon(&mut delta, points, 255);
    feather_mask_in_place(&mut delta, feather_px);
    for (dst, src) in mask.as_mut().iter_mut().zip(delta.as_raw().iter()) {
        if *src == 0 {
            continue;
        }
        if value >= 128 {
            *dst = (*dst).max(*src);
        } else {
            let a = *src as f32 / 255.0;
            *dst = ((*dst as f32) * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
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
        for &[x0, x1] in xs.as_chunks::<2>().0 {
            if x1 < 0.0 || x0 >= w as f32 {
                continue;
            }
            let x_start = (x0.floor() as i32).clamp(0, w as i32 - 1);
            let x_end = (x1.ceil() as i32).clamp(0, w as i32 - 1);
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
                if let Some(avg_r_u) = sum[0].checked_div(cnt) {
                    let avg_r = avg_r_u as f32;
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
    compute_auto_popout_mask_with_region(portrait, existing_erase, comp, PopOutRegion::TopArch)
}

/// Configurable 1-Click Auto Pop-Out supporting `TopArch`, `TopAndSides`, and `AllOutside`.
pub fn compute_auto_popout_mask_with_region(
    portrait: &RgbaImage,
    existing_erase: Option<&GrayImage>,
    comp: &crate::model::TokenComposition,
    region: PopOutRegion,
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

            let val_opt: Option<u8> = match region {
                PopOutRegion::TopArch => {
                    // Parabolic arch curve: head/helmet/horns break top arch while side & bottom walls stay unbroken
                    let arch_y = -0.16 - 0.72 * nx * nx;
                    let feather = 0.14f32;
                    if ny < arch_y + feather {
                        let t = ((arch_y + feather - ny) / (2.0 * feather)).clamp(0.0, 1.0);
                        let s = t * t * (3.0 - 2.0 * t);
                        Some((s * 255.0).round().clamp(0.0, 255.0) as u8)
                    } else {
                        None
                    }
                }
                PopOutRegion::TopAndSides => {
                    // Top + Left/Right arms/weapons break over the ring while bottom-center waist stays tucked behind the rim
                    let bottom_anchor = (ny - 0.34) - (nx.abs() - 0.56).max(0.0) * 1.45;
                    let feather = 0.14f32;
                    if bottom_anchor < feather {
                        let t = ((feather - bottom_anchor) / (2.0 * feather)).clamp(0.0, 1.0);
                        let s = t * t * (3.0 - 2.0 * t);
                        Some((s * 255.0).round().clamp(0.0, 255.0) as u8)
                    } else {
                        None
                    }
                }
                PopOutRegion::AllOutside => {
                    // Everything protruding outside the inner ring radius pops cleanly in front of the frame
                    let r = (nx * nx + ny * ny).sqrt();
                    let cut = 0.74f32;
                    let feather = 0.10f32;
                    if r > cut - feather {
                        let t = ((r - (cut - feather)) / (2.0 * feather)).clamp(0.0, 1.0);
                        let s = t * t * (3.0 - 2.0 * t);
                        Some((s * 255.0).round().clamp(0.0, 255.0) as u8)
                    } else {
                        None
                    }
                }
            };
            if let Some(val) = val_opt {
                pop.put_pixel(px, py, Luma([val]));
            }
        }
    }

    (new_erase, pop)
}

/// Fast separable box/Gaussian feather on a single-channel mask.
pub(crate) fn feather_mask_in_place(mask: &mut GrayImage, radius: f32) {
    if !radius.is_finite() || radius <= 0.0 {
        return;
    }
    let radius = radius.clamp(0.0, 128.0);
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

#[cfg(test)]
mod v101_tests {
    use super::*;
    use crate::ai_bg::{postprocess_neural_mask, refine_cutout_with_hints};

    #[test]
    fn shaped_brushes_lasso_fence_and_popout_regions_work() {
        // 1. Square vs Circle brush at corner (18, 18) with radius 10 centered at (10, 10)
        let mut sq_mask = GrayImage::from_pixel(32, 32, Luma([0]));
        let mut ci_mask = GrayImage::from_pixel(32, 32, Luma([0]));
        paint_mask_stroke_shaped(&mut sq_mask, (10.0, 10.0), (10.0, 10.0), 10.0, 1.0, 255, BrushShape::Square);
        paint_mask_stroke_shaped(&mut ci_mask, (10.0, 10.0), (10.0, 10.0), 10.0, 1.0, 255, BrushShape::Circle);
        assert_eq!(sq_mask.get_pixel(18, 18)[0], 255);
        assert_eq!(ci_mask.get_pixel(18, 18)[0], 0);

        // 2. Diamond brush hits axis (18, 10) but not square corner (18, 18)
        let mut di_mask = GrayImage::from_pixel(32, 32, Luma([0]));
        paint_mask_stroke_shaped(&mut di_mask, (10.0, 10.0), (10.0, 10.0), 10.0, 1.0, 255, BrushShape::Diamond);
        assert_eq!(di_mask.get_pixel(18, 10)[0], 255);
        assert_eq!(di_mask.get_pixel(18, 18)[0], 0);

        // 3. Feathered polygon fill supports both adding (255) and sending behind/restoring (0)
        let poly = [(4.0, 4.0), (28.0, 4.0), (28.0, 28.0), (4.0, 28.0)];
        let mut pmask = GrayImage::from_pixel(32, 32, Luma([0]));
        fill_mask_polygon_feathered(&mut pmask, &poly, 255, 1.5);
        assert_eq!(pmask.get_pixel(16, 16)[0], 255);
        let inner = [(10.0, 10.0), (22.0, 10.0), (22.0, 22.0), (10.0, 22.0)];
        fill_mask_polygon_feathered(&mut pmask, &inner, 0, 1.0);
        assert_eq!(pmask.get_pixel(16, 16)[0], 0);
        assert_eq!(pmask.get_pixel(6, 6)[0], 255);

        // 4. Magic Wand with Lasso fence never touches pixels outside the fence
        let img = RgbaImage::from_pixel(40, 40, Rgba([220, 220, 220, 255]));
        let mut wmask = GrayImage::from_pixel(40, 40, Luma([0]));
        let fence = [(2.0, 2.0), (18.0, 2.0), (18.0, 18.0), (2.0, 18.0)];
        magic_wand_mask_ex(&img, &mut wmask, 10, 10, 20.0, true, true, 0.0, true, Some(&fence));
        assert_eq!(wmask.get_pixel(10, 10)[0], 255);
        assert_eq!(wmask.get_pixel(30, 30)[0], 0);

        // 5. Postprocess neural mask & guided GrabCut refinement
        let mut scene = RgbaImage::from_pixel(64, 64, Rgba([240, 240, 245, 255]));
        let mut neural_fg = GrayImage::from_pixel(32, 32, Luma([0]));
        for y in 16..48 {
            for x in 16..48 {
                scene.put_pixel(x, y, Rgba([120, 45, 35, 255]));
            }
        }
        for y in 8..24 {
            for x in 8..24 {
                neural_fg.put_pixel(x, y, Luma([255]));
            }
        }
        let erase = postprocess_neural_mask(&scene, &neural_fg, 0.5);
        assert!(erase.get_pixel(2, 2)[0] > 200);
        assert!(erase.get_pixel(32, 32)[0] < 30);

        let refined = refine_cutout_with_hints(&scene, &erase, 0.5);
        assert!(refined.get_pixel(2, 2)[0] > 200);
        assert!(refined.get_pixel(32, 32)[0] < 30);

        // 6. Configurable PopOutRegion variants
        let comp = crate::model::TokenComposition::default();
        let (_, pop_all) =
            compute_auto_popout_mask_with_region(&scene, Some(&erase), &comp, PopOutRegion::AllOutside);
        let (_, pop_sides) =
            compute_auto_popout_mask_with_region(&scene, Some(&erase), &comp, PopOutRegion::TopAndSides);
        assert_eq!(pop_all.dimensions(), (64, 64));
        assert_eq!(pop_sides.dimensions(), (64, 64));
    }
}
