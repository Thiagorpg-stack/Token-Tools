//! Printable Tabletop Token Sheet & Folded Paper Standee PDF Exporter (Roadmap #11).
//! Generates crisp 300 DPI multi-page PDFs (A4 / US Letter) directly via `lopdf` + JPEG XObjects,
//! supporting flat cut-out tokens (1", 2", 3", 4", custom mm) and folded tabletop paper standees.

use image::{imageops::FilterType, Rgb, RgbImage, RgbaImage};
use lopdf::{dictionary, Document, Object, ObjectId, Stream};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Cursor;
use std::path::Path;

const MM_TO_PT: f32 = 72.0 / 25.4;
const PRINT_DPI: f32 = 300.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaperSize {
    A4,
    UsLetter,
}

impl PaperSize {
    pub const ALL: [Self; 2] = [Self::A4, Self::UsLetter];

    pub fn label(self) -> &'static str {
        match self {
            Self::A4 => "A4 (210 × 297 mm)",
            Self::UsLetter => "US Letter (8.5 × 11 in)",
        }
    }

    pub fn dimensions_mm(self, landscape: bool) -> (f32, f32) {
        let (w, h) = match self {
            Self::A4 => (210.0, 297.0),
            Self::UsLetter => (215.9, 279.4),
        };
        if landscape {
            (h, w)
        } else {
            (w, h)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrintLayoutMode {
    FlatTokens,
    PaperStandees,
}

impl PrintLayoutMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::FlatTokens => "Flat Tabletop Tokens",
            Self::PaperStandees => "Folded Paper Standees",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrintSheetConfig {
    pub mode: PrintLayoutMode,
    pub paper: PaperSize,
    pub landscape: bool,
    pub margin_mm: f32,
    pub gap_mm: f32,
    /// Default physical token diameter / standee base width in mm (`25.4` = 1" Medium).
    pub default_size_mm: f32,
    /// Extra edge bleed in mm for flat tokens (`0.0..3.0`).
    pub bleed_mm: f32,
    /// Draw crisp vector cut circles / fold lines / crop marks.
    pub draw_cut_guides: bool,
    /// For Paper Standees: render the back side as a solid dark silhouette instead of full color.
    pub silhouette_back: bool,
    /// Base tab height in mm for Paper Standees (default `12.0`).
    pub standee_base_mm: f32,
    /// Standee figure height multiplier relative to base width (default `1.45`).
    pub standee_height_ratio: f32,
    /// Base tab fill color for Paper Standees.
    pub standee_base_color: [u8; 3],
}

impl Default for PrintSheetConfig {
    fn default() -> Self {
        Self {
            mode: PrintLayoutMode::FlatTokens,
            paper: PaperSize::A4,
            landscape: false,
            margin_mm: 10.0,
            gap_mm: 4.0,
            default_size_mm: 25.4,
            bleed_mm: 1.0,
            draw_cut_guides: true,
            silhouette_back: true,
            standee_base_mm: 12.0,
            standee_height_ratio: 1.45,
            standee_base_color: [34, 38, 46],
        }
    }
}

pub const PHYSICAL_SIZE_PRESETS_MM: &[(&str, f32)] = &[
    ("1\" Medium (25.4mm)", 25.4),
    ("2\" Large (50.8mm)", 50.8),
    ("3\" Huge (76.2mm)", 76.2),
    ("4\" Gargantuan (101.6mm)", 101.6),
];

#[derive(Debug, Clone)]
pub struct PrintSheetItem {
    pub name: String,
    pub image: RgbaImage,
    pub copies: u32,
    /// Optional per-item diameter/base override in mm (`None` uses `config.default_size_mm`).
    pub size_mm: Option<f32>,
}

#[derive(Debug, Clone, Copy)]
pub struct PrintSlotSpec {
    pub copies: u32,
    pub size_mm: Option<f32>,
}

#[derive(Debug, Clone, Copy)]
pub struct PlacedPrintSlot {
    pub page_index: usize,
    pub item_index: usize,
    /// Top-left position in mm (origin top-left of page for intuitive layout/preview).
    pub x_mm: f32,
    pub y_mm: f32,
    pub w_mm: f32,
    pub h_mm: f32,
    pub base_size_mm: f32,
    /// Effective scaled base-tab height in mm for standees (matches scaled slot height).
    pub standee_base_mm: f32,
}

#[derive(Debug, Clone)]
pub struct PrintLayoutPlan {
    pub page_w_mm: f32,
    pub page_h_mm: f32,
    pub page_count: usize,
    pub slots: Vec<PlacedPrintSlot>,
}

/// Compute multi-page shelf packing without cloning full-resolution images (used by live UI preview).
pub fn compute_print_layout_specs(
    specs: &[PrintSlotSpec],
    cfg: &PrintSheetConfig,
) -> PrintLayoutPlan {
    let (page_w, page_h) = cfg.paper.dimensions_mm(cfg.landscape);
    let margin = cfg.margin_mm.clamp(3.0, 35.0);
    let gap = cfg.gap_mm.clamp(0.0, 20.0);
    let avail_w = (page_w - 2.0 * margin).max(10.0);
    let avail_h = (page_h - 2.0 * margin).max(10.0);

    let mut slots = Vec::new();
    let mut page_idx = 0usize;
    let mut cursor_x = margin;
    let mut cursor_y = margin;
    let mut row_h = 0.0f32;

    for (item_idx, item) in specs.iter().enumerate() {
        let copies = item.copies.clamp(1, 200);
        let size_mm = item
            .size_mm
            .unwrap_or(cfg.default_size_mm)
            .clamp(12.0, avail_w.min(avail_h));

        let (slot_w, slot_h, eff_base_h) = match cfg.mode {
            PrintLayoutMode::FlatTokens => {
                let b = cfg.bleed_mm.clamp(0.0, 4.0) * 2.0;
                let s = (size_mm + b).min(avail_w).min(avail_h);
                (s, s, 0.0)
            }
            PrintLayoutMode::PaperStandees => {
                let art_h = size_mm * cfg.standee_height_ratio.clamp(0.9, 2.2);
                let base_h = cfg.standee_base_mm.clamp(6.0, 24.0);
                // Bottom base + Front art + Back art + Top base; scale uniformly if taller than page!
                let raw_total_h = art_h * 2.0 + base_h * 2.0;
                let fit_scale = (avail_w / size_mm).min(avail_h / raw_total_h).min(1.0);
                (size_mm * fit_scale, raw_total_h * fit_scale, base_h * fit_scale)
            }
        };

        for _ in 0..copies {
            if cursor_x + slot_w > page_w - margin + 0.01 && cursor_x > margin + 0.01 {
                cursor_x = margin;
                cursor_y += row_h + gap;
                row_h = 0.0;
            }
            if cursor_y + slot_h > page_h - margin + 0.01 && cursor_y > margin + 0.01 {
                page_idx += 1;
                cursor_x = margin;
                cursor_y = margin;
                row_h = 0.0;
            }
            slots.push(PlacedPrintSlot {
                page_index: page_idx,
                item_index: item_idx,
                x_mm: cursor_x,
                y_mm: cursor_y,
                w_mm: slot_w,
                h_mm: slot_h,
                base_size_mm: size_mm,
                standee_base_mm: eff_base_h,
            });
            cursor_x += slot_w + gap;
            row_h = row_h.max(slot_h);
        }
    }

    let page_count = if slots.is_empty() { 1 } else { page_idx + 1 };
    PrintLayoutPlan {
        page_w_mm: page_w,
        page_h_mm: page_h,
        page_count,
        slots,
    }
}

/// Compute multi-page shelf packing for all items and their requested copies.
pub fn compute_print_layout(
    items: &[PrintSheetItem],
    cfg: &PrintSheetConfig,
) -> PrintLayoutPlan {
    let specs: Vec<PrintSlotSpec> = items
        .iter()
        .map(|i| PrintSlotSpec {
            copies: i.copies,
            size_mm: i.size_mm,
        })
        .collect();
    compute_print_layout_specs(&specs, cfg)
}

/// Render a crisp 300 DPI multi-page PDF token sheet or folded paper standee sheet directly into
/// memory bytes (Desktop & WebAssembly). Returns `(page_count, total_slots_rendered, pdf_bytes)`.
pub fn export_printable_pdf_bytes(
    items: &[PrintSheetItem],
    cfg: &PrintSheetConfig,
) -> Result<(usize, usize, Vec<u8>), String> {
    if items.is_empty() {
        return Err("No tokens added to the printable sheet".to_string());
    }
    let plan = compute_print_layout(items, cfg);
    let mut doc = Document::with_version("1.5");

    let pages_id = doc.new_object_id();
    let mut page_ids = Vec::with_capacity(plan.page_count);

    // Pre-encode each unique item once as a 300 DPI JPEG XObject + record whether corners are opaque (rectangular token vs circular)
    let mut xobj_cache: HashMap<usize, (ObjectId, String, bool)> = HashMap::new();
    for (idx, item) in items.iter().enumerate() {
        let size_mm = item.size_mm.unwrap_or(cfg.default_size_mm).clamp(12.0, 180.0);
        let is_rect_token = is_rectangular_token(&item.image);
        let rgb_card = match cfg.mode {
            PrintLayoutMode::FlatTokens => render_flat_token_300dpi(&item.image, size_mm, cfg.bleed_mm),
            PrintLayoutMode::PaperStandees => render_paper_standee_300dpi(&item.image, size_mm, cfg),
        };
        let (iw, ih) = rgb_card.dimensions();
        let jpeg_bytes = encode_rgb_jpeg(&rgb_card, 93)?;
        let img_stream = Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => iw as i64,
                "Height" => ih as i64,
                "ColorSpace" => "DeviceRGB",
                "BitsPerComponent" => 8,
                "Filter" => "DCTDecode",
            },
            jpeg_bytes,
        );
        let xobj_id = doc.add_object(img_stream);
        xobj_cache.insert(idx, (xobj_id, format!("Im{idx}"), is_rect_token));
    }

    let page_w_pt = plan.page_w_mm * MM_TO_PT;
    let page_h_pt = plan.page_h_mm * MM_TO_PT;

    for page_idx in 0..plan.page_count {
        let mut ops = String::new();
        let mut page_xobjs = lopdf::Dictionary::new();

        for slot in plan.slots.iter().filter(|s| s.page_index == page_idx) {
            if let Some(&(xobj_id, ref res_name, is_rect_token)) = xobj_cache.get(&slot.item_index) {
                page_xobjs.set(res_name.as_bytes().to_vec(), Object::Reference(xobj_id));

                let x_pt = slot.x_mm * MM_TO_PT;
                let w_pt = slot.w_mm * MM_TO_PT;
                let h_pt = slot.h_mm * MM_TO_PT;
                // Convert top-left mm coordinate to PDF bottom-left coordinate
                let y_pt = page_h_pt - (slot.y_mm + slot.h_mm) * MM_TO_PT;

                // Draw embedded 300 DPI image XObject
                ops.push_str(&format!(
                    "q {w_pt:.3} 0 0 {h_pt:.3} {x_pt:.3} {y_pt:.3} cm /{res_name} Do Q\n"
                ));

                if cfg.draw_cut_guides {
                    match cfg.mode {
                        PrintLayoutMode::FlatTokens => {
                            let bleed_pt = cfg.bleed_mm.clamp(0.0, 4.0) * MM_TO_PT;
                            if is_rect_token {
                                // Rectangular / Card token: crisp box cut line inside bleed margin
                                let rx = x_pt + bleed_pt;
                                let ry = y_pt + bleed_pt;
                                let rw = (w_pt - bleed_pt * 2.0).max(4.0);
                                let rh = (h_pt - bleed_pt * 2.0).max(4.0);
                                ops.push_str(&format!(
                                    "q 0.45 w 0.45 0.45 0.45 RG {rx:.3} {ry:.3} {rw:.3} {rh:.3} re S Q\n"
                                ));
                            } else {
                                let cx = x_pt + w_pt * 0.5;
                                let cy = y_pt + h_pt * 0.5;
                                let r = ((w_pt.min(h_pt) * 0.5) - bleed_pt).max(4.0);
                                // Crisp subtle circular cut guide (4-arc cubic Bezier circle)
                                ops.push_str(&pdf_circle_stroke(cx, cy, r, 0.45, [0.45, 0.45, 0.45]));
                            }
                            // Subtle corner crop ticks outside bleed box
                            ops.push_str(&pdf_corner_ticks(x_pt, y_pt, w_pt, h_pt, 2.5));
                        }
                        PrintLayoutMode::PaperStandees => {
                            let base_pt = slot.standee_base_mm.max(2.0) * MM_TO_PT;
                            let mid_y = y_pt + h_pt * 0.5;
                            // Outer solid cut box
                            ops.push_str(&format!(
                                "q 0.55 w 0.35 0.35 0.35 RG {x_pt:.3} {y_pt:.3} {w_pt:.3} {h_pt:.3} re S Q\n"
                            ));
                            // Dashed gray fold creases for bottom/top base tabs
                            for fold_y in [y_pt + base_pt, y_pt + h_pt - base_pt] {
                                ops.push_str(&format!(
                                    "q 0.6 w [3 2] 0 d 0.50 0.50 0.50 RG {x_pt:.3} {fold_y:.3} m {:.3} {fold_y:.3} l S Q\n",
                                    x_pt + w_pt
                                ));
                            }
                            // Dashed crimson-red center top fold crease (matches live preview & Assembly Notes!)
                            ops.push_str(&format!(
                                "q 0.7 w [3 2] 0 d 0.80 0.25 0.25 RG {x_pt:.3} {mid_y:.3} m {:.3} {mid_y:.3} l S Q\n",
                                x_pt + w_pt
                            ));
                        }
                    }
                }
            }
        }

        let content_stream = Stream::new(dictionary! {}, ops.into_bytes());
        let content_id = doc.add_object(content_stream);
        let resources_id = doc.add_object(dictionary! {
            "XObject" => Object::Dictionary(page_xobjs),
        });

        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), (page_w_pt as f64).into(), (page_h_pt as f64).into()],
            "Resources" => resources_id,
            "Contents" => content_id,
        });
        page_ids.push(page_id);
    }

    let kids: Vec<Object> = page_ids.iter().copied().map(Object::Reference).collect();
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => page_ids.len() as i64,
        }),
    );

    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.compress();

    let mut buf = Vec::new();
    doc.save_to(&mut buf)
        .map_err(|e| format!("Failed encoding PDF: {e}"))?;
    Ok((plan.page_count, plan.slots.len(), buf))
}

/// Export a crisp 300 DPI multi-page PDF token sheet or folded paper standee sheet to `out_path`.
/// Returns `(page_count, total_slots_rendered)`.
pub fn export_printable_pdf(
    items: &[PrintSheetItem],
    cfg: &PrintSheetConfig,
    out_path: &Path,
) -> Result<(usize, usize), String> {
    let (pages, slots, bytes) = export_printable_pdf_bytes(items, cfg)?;
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    std::fs::write(out_path, bytes).map_err(|e| format!("Failed saving PDF: {e}"))?;
    Ok((pages, slots))
}

fn mm_to_px_300(mm: f32) -> u32 {
    ((mm / 25.4) * PRINT_DPI).round().clamp(32.0, 2400.0) as u32
}

fn render_flat_token_300dpi(token: &RgbaImage, size_mm: f32, bleed_mm: f32) -> RgbImage {
    let bleed = bleed_mm.clamp(0.0, 4.0);
    let inner_px = mm_to_px_300(size_mm);
    let pad_px = if bleed > 0.05 {
        ((bleed / 25.4) * PRINT_DPI).round() as u32
    } else {
        0
    };
    let total_px = inner_px + pad_px * 2;
    let resized = image::imageops::resize(token, inner_px, inner_px, FilterType::Lanczos3);

    // Optional soft radial edge extension into bleed margin so punch misalignment avoids white fringes
    let mut rgb = RgbImage::from_pixel(total_px, total_px, Rgb([255, 255, 255]));
    if pad_px > 0 {
        let bleed_resized = image::imageops::resize(token, total_px, total_px, FilterType::Triangle);
        for y in 0..total_px {
            for x in 0..total_px {
                let p = bleed_resized.get_pixel(x, y);
                if p[3] > 20 {
                    let a = p[3] as f32 / 255.0;
                    rgb.put_pixel(
                        x,
                        y,
                        Rgb([
                            (p[0] as f32 * a + 255.0 * (1.0 - a)).round() as u8,
                            (p[1] as f32 * a + 255.0 * (1.0 - a)).round() as u8,
                            (p[2] as f32 * a + 255.0 * (1.0 - a)).round() as u8,
                        ]),
                    );
                }
            }
        }
    }

    // Crisp token centered inside bleed box on white background
    for y in 0..inner_px {
        for x in 0..inner_px {
            let p = resized.get_pixel(x, y);
            let a = p[3] as f32 / 255.0;
            if a <= 0.0 {
                continue;
            }
            let bg = rgb.get_pixel(x + pad_px, y + pad_px);
            let r = (p[0] as f32 * a + bg[0] as f32 * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
            let g = (p[1] as f32 * a + bg[1] as f32 * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
            let b = (p[2] as f32 * a + bg[2] as f32 * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
            rgb.put_pixel(x + pad_px, y + pad_px, Rgb([r, g, b]));
        }
    }
    rgb
}

/// Render a 300 DPI folded tabletop paper standee card:
/// Top -> Bottom: `[Top Base Tab] [Vertically-Flipped Back Art] --fold-- [Upright Front Art] [Bottom Base Tab]`.
/// Vertical flip (without horizontal flip) guarantees front and back silhouettes align 1:1 when folded!
fn render_paper_standee_300dpi(
    token: &RgbaImage,
    base_width_mm: f32,
    cfg: &PrintSheetConfig,
) -> RgbImage {
    let w = mm_to_px_300(base_width_mm);
    let art_h = mm_to_px_300(base_width_mm * cfg.standee_height_ratio.clamp(0.9, 2.2));
    let base_h = mm_to_px_300(cfg.standee_base_mm.clamp(6.0, 24.0));
    let total_h = base_h * 2 + art_h * 2;

    let mut card = RgbImage::from_pixel(w, total_h, Rgb([255, 255, 255]));
    let base_rgb = Rgb(cfg.standee_base_color);

    // Fill top and bottom fold base tabs
    for y in 0..base_h {
        for x in 0..w {
            card.put_pixel(x, y, base_rgb);
            card.put_pixel(x, total_h - 1 - y, base_rgb);
        }
    }

    // Trim empty transparent margins so cutout sprites print heroically tall & full-scale!
    let cropped = tokentool_core::auto_crop(token);
    let max_aw = ((w as f32) * 0.92).round().max(16.0) as u32;
    let max_ah = ((art_h as f32) * 0.94).round().max(16.0) as u32;
    let (sw, sh) = cropped.dimensions();
    let scale = (max_aw as f32 / sw.max(1) as f32).min(max_ah as f32 / sh.max(1) as f32);
    let fw = ((sw as f32 * scale).round() as u32).max(1);
    let fh = ((sh as f32 * scale).round() as u32).max(1);
    let front = image::imageops::resize(&cropped, fw, fh, FilterType::Lanczos3);

    let ox = (w.saturating_sub(fw)) / 2;
    let front_top = base_h + art_h + art_h.saturating_sub(fh);
    let fold_y = base_h + art_h;

    // 1. Front upright panel (lower half, feet resting right on bottom base tab)
    for y in 0..fh {
        let dy = front_top + y;
        if dy >= total_h - base_h {
            continue;
        }
        for x in 0..fw {
            let p = front.get_pixel(x, y);
            let a = p[3] as f32 / 255.0;
            if a <= 0.01 {
                continue;
            }
            let r = (p[0] as f32 * a + 255.0 * (1.0 - a)).round() as u8;
            let g = (p[1] as f32 * a + 255.0 * (1.0 - a)).round() as u8;
            let b = (p[2] as f32 * a + 255.0 * (1.0 - a)).round() as u8;
            card.put_pixel(ox + x, dy, Rgb([r, g, b]));
        }
    }

    // 2. Back panel (upper half, vertically mirrored across `fold_y` so cutout silhouettes match 1:1!)
    let back_bottom = fold_y.saturating_sub(art_h.saturating_sub(fh));
    for y in 0..fh {
        // Vertical mirror: front top (y=0, head) sits closest to `fold_y`!
        let dy = back_bottom.saturating_sub(1 + y);
        if dy < base_h || dy >= fold_y {
            continue;
        }
        for x in 0..fw {
            let p = front.get_pixel(x, y);
            let a = p[3] as f32 / 255.0;
            if a <= 0.01 {
                continue;
            }
            let (sr, sg, sb) = if cfg.silhouette_back {
                (32.0f32, 36.0f32, 46.0f32)
            } else {
                (p[0] as f32, p[1] as f32, p[2] as f32)
            };
            let r = (sr * a + 255.0 * (1.0 - a)).round() as u8;
            let g = (sg * a + 255.0 * (1.0 - a)).round() as u8;
            let b = (sb * a + 255.0 * (1.0 - a)).round() as u8;
            card.put_pixel(ox + x, dy, Rgb([r, g, b]));
        }
    }

    card
}

fn is_rectangular_token(img: &RgbaImage) -> bool {
    let (w, h) = img.dimensions();
    if w < 8 || h < 8 {
        return false;
    }
    let inset = (w.min(h) / 24).max(2);
    let corners = [
        img.get_pixel(inset, inset)[3],
        img.get_pixel(w - 1 - inset, inset)[3],
        img.get_pixel(inset, h - 1 - inset)[3],
        img.get_pixel(w - 1 - inset, h - 1 - inset)[3],
    ];
    corners.iter().filter(|&&a| a > 160).count() >= 3
}

fn encode_rgb_jpeg(img: &RgbImage, quality: u8) -> Result<Vec<u8>, String> {
    let mut buf = Cursor::new(Vec::new());
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, quality);
    enc.encode(img.as_raw(), img.width(), img.height(), image::ExtendedColorType::Rgb8)
        .map_err(|e| format!("JPEG encode error: {e}"))?;
    Ok(buf.into_inner())
}

fn pdf_circle_stroke(cx: f32, cy: f32, r: f32, width: f32, rgb: [f32; 3]) -> String {
    let k = 0.55228475 * r;
    format!(
        "q {width:.2} w {:.2} {:.2} {:.2} RG \
         {:.3} {:.3} m \
         {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c \
         {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c \
         {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c \
         {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c S Q\n",
        rgb[0], rgb[1], rgb[2],
        cx + r, cy,
        cx + r, cy + k, cx + k, cy + r, cx, cy + r,
        cx - k, cy + r, cx - r, cy + k, cx - r, cy,
        cx - r, cy - k, cx - k, cy - r, cx, cy - r,
        cx + k, cy - r, cx + r, cy - k, cx + r, cy,
    )
}

fn pdf_corner_ticks(x: f32, y: f32, w: f32, h: f32, len: f32) -> String {
    format!(
        "q 0.35 w 0.65 0.65 0.65 RG \
         {:.3} {:.3} m {:.3} {:.3} l {:.3} {:.3} m {:.3} {:.3} l \
         {:.3} {:.3} m {:.3} {:.3} l {:.3} {:.3} m {:.3} {:.3} l \
         {:.3} {:.3} m {:.3} {:.3} l {:.3} {:.3} m {:.3} {:.3} l \
         {:.3} {:.3} m {:.3} {:.3} l {:.3} {:.3} m {:.3} {:.3} l S Q\n",
        x, y, x + len, y, x, y, x, y + len,
        x + w, y, x + w - len, y, x + w, y, x + w, y + len,
        x, y + h, x + len, y + h, x, y + h, x, y + h - len,
        x + w, y + h, x + w - len, y + h, x + w, y + h, x + w, y + h - len,
    )
}
