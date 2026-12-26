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
    A3,
    UsLetter,
}

impl PaperSize {
    pub const ALL: [Self; 3] = [Self::A4, Self::A3, Self::UsLetter];

    pub fn label(self) -> &'static str {
        match self {
            Self::A4 => "A4 (210 × 297 mm)",
            Self::A3 => "A3 (297 × 420 mm)",
            Self::UsLetter => "US Letter (8.5 × 11 in)",
        }
    }

    pub fn dimensions_mm(self, landscape: bool) -> (f32, f32) {
        let (w, h) = match self {
            Self::A4 => (210.0, 297.0),
            Self::A3 => (297.0, 420.0),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CutGuideShape {
    #[default]
    Auto,
    Circle,
    Square,
    RoundedSquare,
    None,
}

impl CutGuideShape {
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::Circle,
        Self::Square,
        Self::RoundedSquare,
        Self::None,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Circle => "Circle",
            Self::Square => "Square",
            Self::RoundedSquare => "Rounded Square",
            Self::None => "None",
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
    /// Auto-number duplicate copies (`1, 2, 3...`) with a crisp badge on each copy for tabletop tracking.
    #[serde(default)]
    pub number_copies: bool,
    /// Override cut guide shape for flat tokens.
    #[serde(default)]
    pub cut_guide_shape: CutGuideShape,
    /// Print item names on standee bases or beneath flat tokens.
    #[serde(default)]
    pub print_labels: bool,
    /// Draw a 50 mm scale calibration ruler in the bottom page margin.
    #[serde(default)]
    pub calibration_ruler: bool,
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
            number_copies: false,
            cut_guide_shape: CutGuideShape::Auto,
            print_labels: false,
            calibration_ruler: true,
        }
    }
}

impl PrintSheetConfig {
    pub fn sanitize(&mut self) {
        let finite = |v: f32, d: f32, lo: f32, hi: f32| {
            if v.is_finite() { v.clamp(lo, hi) } else { d }
        };
        self.margin_mm = finite(self.margin_mm, 10.0, 3.0, 35.0);
        self.gap_mm = finite(self.gap_mm, 4.0, 0.0, 20.0);
        self.default_size_mm = finite(self.default_size_mm, 25.4, 12.0, 260.0);
        self.bleed_mm = finite(self.bleed_mm, 1.0, 0.0, 4.0);
        self.standee_base_mm = finite(self.standee_base_mm, 12.0, 6.0, 24.0);
        self.standee_height_ratio = finite(self.standee_height_ratio, 1.45, 0.9, 2.2);
    }
}

pub const PHYSICAL_SIZE_PRESETS_MM: &[(&str, f32)] = &[
    ("0.5\" Tiny (12.7mm)", 12.7),
    ("20mm", 20.0),
    ("1\" Medium (25.4mm)", 25.4),
    ("32mm", 32.0),
    ("40mm", 40.0),
    ("2\" Large (50.8mm)", 50.8),
    ("3\" Huge (76.2mm)", 76.2),
    ("4\" Gargantuan (101.6mm)", 101.6),
];

const MAX_TOTAL_PRINT_SLOTS: usize = 2000;
const MAX_CARD_PX_300: u32 = 3600;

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
    /// 1-based copy index for this item (`1..=total_copies`).
    pub copy_index: u32,
    /// Total number of copies requested for this item.
    pub total_copies: u32,
    /// Top-left position in mm (origin top-left of page for intuitive layout/preview).
    pub x_mm: f32,
    pub y_mm: f32,
    pub w_mm: f32,
    pub h_mm: f32,
    pub base_size_mm: f32,
    /// Effective scaled base-tab height in mm for standees (matches scaled slot height).
    pub standee_base_mm: f32,
    /// True if the slot had to be scaled down to fit the printable page area (no longer 1:1).
    pub was_scaled_down: bool,
    /// Effective inner token diameter / standee base width in mm after scaling.
    pub effective_size_mm: f32,
    /// Effective bleed margin in mm after scaling.
    pub effective_bleed_mm: f32,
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
    let mut c = cfg.clone();
    c.sanitize();
    let (page_w, page_h) = c.paper.dimensions_mm(c.landscape);
    let margin = c.margin_mm;
    let gap = c.gap_mm;
    let ruler_reserve = if c.calibration_ruler { 7.0 } else { 0.0 };
    let label_reserve = if c.print_labels && c.mode == PrintLayoutMode::FlatTokens {
        4.2
    } else {
        0.0
    };
    let avail_w = (page_w - 2.0 * margin).max(10.0);
    let avail_h = (page_h - 2.0 * margin - ruler_reserve).max(10.0);

    let mut slots = Vec::new();
    let mut page_idx = 0usize;
    let mut cursor_x = margin;
    let mut cursor_y = margin;
    let mut row_h = 0.0f32;

    'outer: for (item_idx, item) in specs.iter().enumerate() {
        if item.copies == 0 {
            continue;
        }
        let copies = item.copies.min(200);
        let raw_size_mm = item
            .size_mm
            .filter(|v| v.is_finite())
            .unwrap_or(c.default_size_mm)
            .clamp(12.0, 280.0);

        let (slot_w, slot_h, eff_base_h, eff_size_mm, eff_bleed_mm, was_scaled_down) = match c.mode {
            PrintLayoutMode::FlatTokens => {
                let raw_bleed = c.bleed_mm;
                let raw_s = raw_size_mm + raw_bleed * 2.0;
                let fit_scale = (avail_w / raw_s).min((avail_h - label_reserve).max(10.0) / raw_s).min(1.0);
                let s = raw_s * fit_scale;
                (
                    s,
                    s,
                    0.0,
                    raw_size_mm * fit_scale,
                    raw_bleed * fit_scale,
                    fit_scale < 0.999,
                )
            }
            PrintLayoutMode::PaperStandees => {
                let art_h = raw_size_mm * c.standee_height_ratio;
                let base_h = c.standee_base_mm;
                let raw_total_h = art_h * 2.0 + base_h * 2.0;
                let fit_scale = (avail_w / raw_size_mm).min(avail_h / raw_total_h).min(1.0);
                (
                    raw_size_mm * fit_scale,
                    raw_total_h * fit_scale,
                    base_h * fit_scale,
                    raw_size_mm * fit_scale,
                    0.0,
                    fit_scale < 0.999,
                )
            }
        };
        let cell_h = slot_h + label_reserve;

        for copy_i in 0..copies {
            if slots.len() >= MAX_TOTAL_PRINT_SLOTS {
                break 'outer;
            }
            if cursor_x + slot_w > page_w - margin + 0.01 && cursor_x > margin + 0.01 {
                cursor_x = margin;
                cursor_y += row_h + gap;
                row_h = 0.0;
            }
            if cursor_y + cell_h > page_h - margin - ruler_reserve + 0.01 && cursor_y > margin + 0.01 {
                page_idx += 1;
                cursor_x = margin;
                cursor_y = margin;
                row_h = 0.0;
            }
            slots.push(PlacedPrintSlot {
                page_index: page_idx,
                item_index: item_idx,
                copy_index: copy_i + 1,
                total_copies: copies,
                x_mm: cursor_x,
                y_mm: cursor_y,
                w_mm: slot_w,
                h_mm: slot_h,
                base_size_mm: raw_size_mm,
                standee_base_mm: eff_base_h,
                was_scaled_down,
                effective_size_mm: eff_size_mm,
                effective_bleed_mm: eff_bleed_mm,
            });
            cursor_x += slot_w + gap;
            row_h = row_h.max(cell_h);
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
    let mut clean_cfg = cfg.clone();
    clean_cfg.sanitize();
    let cfg = &clean_cfg;
    let plan = compute_print_layout(items, cfg);
    if plan.slots.is_empty() {
        return Err("No token copies requested (all copies = 0)".to_string());
    }
    let mut doc = Document::with_version("1.5");

    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica-Bold",
    });
    let mut page_ids = Vec::with_capacity(plan.page_count);

    // Pre-encode each unique item once as a 300 DPI JPEG XObject using the unified plan dimensions.
    let mut xobj_cache: HashMap<usize, (ObjectId, String, bool)> = HashMap::new();
    for slot in &plan.slots {
        if xobj_cache.contains_key(&slot.item_index) {
            continue;
        }
        let item = &items[slot.item_index];
        let is_rect_token = is_rectangular_token(&item.image);
        let rgb_card = match cfg.mode {
            PrintLayoutMode::FlatTokens => {
                render_flat_token_300dpi(&item.image, slot.effective_size_mm, slot.effective_bleed_mm)
            }
            PrintLayoutMode::PaperStandees => {
                render_paper_standee_300dpi(&item.image, slot.effective_size_mm, slot.standee_base_mm, cfg)
            }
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
        xobj_cache.insert(slot.item_index, (xobj_id, format!("Im{}", slot.item_index), is_rect_token));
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

                // Optional auto-numbered copy badge (`1, 2, 3...`) for tabletop tracking
                if cfg.number_copies && slot.total_copies > 1 {
                    let label = slot.copy_index.to_string();
                    match cfg.mode {
                        PrintLayoutMode::FlatTokens => {
                            let r = (w_pt.min(h_pt) * 0.145).clamp(6.0, 16.0);
                            let cx = x_pt + w_pt * 0.74;
                            let cy = y_pt + h_pt * 0.26;
                            ops.push_str(&pdf_copy_badge(cx, cy, r, &label, false));
                        }
                        PrintLayoutMode::PaperStandees => {
                            let base_pt = slot.standee_base_mm.max(2.0) * MM_TO_PT;
                            let r = (base_pt * 0.38).min(w_pt * 0.18).clamp(5.0, 13.0);
                            let cx = x_pt + w_pt * 0.5;
                            // Upright number on bottom (front) base tab
                            ops.push_str(&pdf_copy_badge(cx, y_pt + base_pt * 0.5, r, &label, false));
                            // Upside-down number on top (back) base tab so it reads upright when folded!
                            ops.push_str(&pdf_copy_badge(
                                cx,
                                y_pt + h_pt - base_pt * 0.5,
                                r,
                                &label,
                                true,
                            ));
                        }
                    }
                }

                if cfg.print_labels {
                    let raw_name = items[slot.item_index].name.trim();
                    if !raw_name.is_empty() {
                        let max_chars = ((w_pt / 4.0).floor() as usize).clamp(4, 28);
                        let short: String = raw_name.chars().take(max_chars).collect();
                        let esc = escape_pdf_literal(&short);
                        match cfg.mode {
                            PrintLayoutMode::FlatTokens => {
                                let font_sz = 6.5f32;
                                let approx_w = esc.len() as f32 * font_sz * 0.50;
                                let tx = x_pt + (w_pt - approx_w) * 0.5;
                                let ty = y_pt - font_sz - 1.5;
                                ops.push_str(&format!(
                                    "q BT 0.2 0.2 0.2 rg /F1 {font_sz:.2} Tf {tx:.3} {ty:.3} Td ({esc}) Tj ET Q\n"
                                ));
                            }
                            PrintLayoutMode::PaperStandees => {
                                let base_pt = slot.standee_base_mm.max(2.0) * MM_TO_PT;
                                let font_sz = (base_pt * 0.28).clamp(5.0, 9.0);
                                let approx_w = esc.len() as f32 * font_sz * 0.52;
                                let lum = cfg.standee_base_color[0] as u32 * 299
                                    + cfg.standee_base_color[1] as u32 * 587
                                    + cfg.standee_base_color[2] as u32 * 114;
                                let text_rgb = if lum > 140_000 { "0.1 0.1 0.12" } else { "0.95 0.95 0.97" };
                                let offset_x = if cfg.number_copies && slot.total_copies > 1 {
                                    -approx_w * 0.5 - 8.0
                                } else {
                                    -approx_w * 0.5
                                };
                                // Front base tab label
                                ops.push_str(&format!(
                                    "q 1 0 0 1 {:.3} {:.3} cm BT {text_rgb} rg /F1 {font_sz:.2} Tf {offset_x:.3} {:.3} Td ({esc}) Tj ET Q\n",
                                    x_pt + w_pt * 0.5,
                                    y_pt + base_pt * 0.5,
                                    -font_sz * 0.34,
                                ));
                                // Back base tab label (upside-down so upright when folded!)
                                ops.push_str(&format!(
                                    "q -1 0 0 -1 {:.3} {:.3} cm BT {text_rgb} rg /F1 {font_sz:.2} Tf {offset_x:.3} {:.3} Td ({esc}) Tj ET Q\n",
                                    x_pt + w_pt * 0.5,
                                    y_pt + h_pt - base_pt * 0.5,
                                    -font_sz * 0.34,
                                ));
                            }
                        }
                    }
                }

                if cfg.draw_cut_guides && cfg.cut_guide_shape != CutGuideShape::None {
                    match cfg.mode {
                        PrintLayoutMode::FlatTokens => {
                            let bleed_pt = slot.effective_bleed_mm * MM_TO_PT;
                            let draw_shape = match cfg.cut_guide_shape {
                                CutGuideShape::Auto => {
                                    if is_rect_token {
                                        CutGuideShape::Square
                                    } else {
                                        CutGuideShape::Circle
                                    }
                                }
                                other => other,
                            };
                            match draw_shape {
                                CutGuideShape::Square => {
                                    let rx = x_pt + bleed_pt;
                                    let ry = y_pt + bleed_pt;
                                    let rw = (w_pt - bleed_pt * 2.0).max(4.0);
                                    let rh = (h_pt - bleed_pt * 2.0).max(4.0);
                                    ops.push_str(&format!(
                                        "q 0.45 w 0.45 0.45 0.45 RG {rx:.3} {ry:.3} {rw:.3} {rh:.3} re S Q\n"
                                    ));
                                }
                                CutGuideShape::RoundedSquare => {
                                    let rx = x_pt + bleed_pt;
                                    let ry = y_pt + bleed_pt;
                                    let rw = (w_pt - bleed_pt * 2.0).max(4.0);
                                    let rh = (h_pt - bleed_pt * 2.0).max(4.0);
                                    let rad = (rw.min(rh) * 0.14).clamp(2.0, 12.0);
                                    ops.push_str(&pdf_rounded_rect_stroke(rx, ry, rw, rh, rad, 0.45, [0.45, 0.45, 0.45]));
                                }
                                CutGuideShape::Circle | CutGuideShape::Auto => {
                                    let cx = x_pt + w_pt * 0.5;
                                    let cy = y_pt + h_pt * 0.5;
                                    let r = ((w_pt.min(h_pt) * 0.5) - bleed_pt).max(4.0);
                                    ops.push_str(&pdf_circle_stroke(cx, cy, r, 0.45, [0.45, 0.45, 0.45]));
                                }
                                CutGuideShape::None => {}
                            }
                            ops.push_str(&pdf_corner_ticks(x_pt, y_pt, w_pt, h_pt, 2.5));
                        }
                        PrintLayoutMode::PaperStandees => {
                            let base_pt = slot.standee_base_mm.max(2.0) * MM_TO_PT;
                            let mid_y = y_pt + h_pt * 0.5;
                            ops.push_str(&format!(
                                "q 0.55 w 0.35 0.35 0.35 RG {x_pt:.3} {y_pt:.3} {w_pt:.3} {h_pt:.3} re S Q\n"
                            ));
                            for fold_y in [y_pt + base_pt, y_pt + h_pt - base_pt] {
                                ops.push_str(&format!(
                                    "q 0.6 w [3 2] 0 d 0.50 0.50 0.50 RG {x_pt:.3} {fold_y:.3} m {:.3} {fold_y:.3} l S Q\n",
                                    x_pt + w_pt
                                ));
                            }
                            ops.push_str(&format!(
                                "q 0.7 w [3 2] 0 d 0.80 0.25 0.25 RG {x_pt:.3} {mid_y:.3} m {:.3} {mid_y:.3} l S Q\n",
                                x_pt + w_pt
                            ));
                        }
                    }
                }
            }
        }

        if cfg.calibration_ruler {
            ops.push_str(&pdf_calibration_ruler(
                cfg.margin_mm * MM_TO_PT,
                (cfg.margin_mm * 0.5).max(3.0) * MM_TO_PT,
            ));
        }

        let content_stream = Stream::new(dictionary! {}, ops.into_bytes());
        let content_id = doc.add_object(content_stream);
        let resources_id = doc.add_object(dictionary! {
            "XObject" => Object::Dictionary(page_xobjs),
            "Font" => dictionary! {
                "F1" => Object::Reference(font_id),
            },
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
    tokentool_core::atomic_write_bytes(out_path, &bytes)
        .map_err(|e| format!("Failed saving PDF: {e}"))?;
    Ok((pages, slots))
}

fn render_flat_token_300dpi(token: &RgbaImage, size_mm: f32, bleed_mm: f32) -> RgbImage {
    let bleed = bleed_mm.clamp(0.0, 4.0);
    let raw_inner = ((size_mm / 25.4) * PRINT_DPI).round().max(32.0);
    let raw_pad = if bleed > 0.05 {
        ((bleed / 25.4) * PRINT_DPI).round()
    } else {
        0.0
    };
    let raw_total = raw_inner + raw_pad * 2.0;
    let px_scale = (MAX_CARD_PX_300 as f32 / raw_total).min(1.0);
    let inner_px = (raw_inner * px_scale).round().max(16.0) as u32;
    let pad_px = (raw_pad * px_scale).round() as u32;
    let total_px = inner_px + pad_px * 2;

    // Preserve aspect ratio for non-square tokens inside the `inner_px x inner_px` cell
    let (sw, sh) = token.dimensions();
    let fit = (inner_px as f32 / sw.max(1) as f32).min(inner_px as f32 / sh.max(1) as f32);
    let fw = ((sw as f32 * fit).round() as u32).max(1).min(inner_px);
    let fh = ((sh as f32 * fit).round() as u32).max(1).min(inner_px);
    let resized = image::imageops::resize(token, fw, fh, FilterType::Lanczos3);
    let ox = pad_px + (inner_px - fw) / 2;
    let oy = pad_px + (inner_px - fh) / 2;

    // Compose centered onto an RGBA canvas first, then extend nearest opaque border color
    // outward into the bleed margin (eliminates ghosted double-halo bleed!).
    let mut canvas = RgbaImage::from_pixel(total_px, total_px, image::Rgba([0, 0, 0, 0]));
    for y in 0..fh {
        for x in 0..fw {
            canvas.put_pixel(ox + x, oy + y, *resized.get_pixel(x, y));
        }
    }

    let mut rgb = RgbImage::from_pixel(total_px, total_px, Rgb([255, 255, 255]));
    if pad_px > 0 {
        let tw = total_px as usize;
        let th = total_px as usize;
        let mut color_buf = vec![[0u8; 3]; tw * th];
        let mut filled = vec![false; tw * th];
        let mut frontier = Vec::new();
        for y in 0..th {
            for x in 0..tw {
                let p = canvas.get_pixel(x as u32, y as u32).0;
                if p[3] >= 200 {
                    let idx = y * tw + x;
                    color_buf[idx] = [p[0], p[1], p[2]];
                    filled[idx] = true;
                    frontier.push((x, y));
                }
            }
        }
        // Dilate nearest opaque edge color outward by `pad_px + 2` pixels
        let max_steps = (pad_px as usize) + 2;
        let mut cur = frontier;
        for _ in 0..max_steps {
            if cur.is_empty() {
                break;
            }
            let mut next = Vec::new();
            for (x, y) in cur {
                let col = color_buf[y * tw + x];
                for (nx, ny) in [
                    (x.wrapping_sub(1), y),
                    (x + 1, y),
                    (x, y.wrapping_sub(1)),
                    (x, y + 1),
                ] {
                    if nx < tw && ny < th {
                        let nidx = ny * tw + nx;
                        if !filled[nidx] {
                            filled[nidx] = true;
                            color_buf[nidx] = col;
                            next.push((nx, ny));
                        }
                    }
                }
            }
            cur = next;
        }
        for y in 0..th {
            for x in 0..tw {
                let idx = y * tw + x;
                if filled[idx] {
                    rgb.put_pixel(x as u32, y as u32, Rgb(color_buf[idx]));
                }
            }
        }
    }

    // Crisp token alpha-composited on top of bleed/white
    for y in 0..fh {
        for x in 0..fw {
            let p = resized.get_pixel(x, y).0;
            let a = p[3] as f32 / 255.0;
            if a <= 0.0 {
                continue;
            }
            let bg = rgb.get_pixel(ox + x, oy + y).0;
            let r = (p[0] as f32 * a + bg[0] as f32 * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
            let g = (p[1] as f32 * a + bg[1] as f32 * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
            let b = (p[2] as f32 * a + bg[2] as f32 * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
            rgb.put_pixel(ox + x, oy + y, Rgb([r, g, b]));
        }
    }
    rgb
}

/// Render a 300 DPI folded tabletop paper standee card scaling width, art, and base uniformly
/// when hitting `MAX_CARD_PX_300` (prevents squishing 4" Gargantuan & A3 standees).
fn render_paper_standee_300dpi(
    token: &RgbaImage,
    eff_base_width_mm: f32,
    eff_base_h_mm: f32,
    cfg: &PrintSheetConfig,
) -> RgbImage {
    let raw_w = (eff_base_width_mm / 25.4) * PRINT_DPI;
    let raw_art_h = (eff_base_width_mm * cfg.standee_height_ratio.clamp(0.9, 2.2) / 25.4) * PRINT_DPI;
    let raw_base_h = (eff_base_h_mm / 25.4) * PRINT_DPI;
    let raw_total_h = raw_base_h * 2.0 + raw_art_h * 2.0;

    let uniform_scale = (MAX_CARD_PX_300 as f32 / raw_w.max(raw_total_h).max(1.0)).min(1.0);
    let w = (raw_w * uniform_scale).round().max(32.0) as u32;
    let art_h = (raw_art_h * uniform_scale).round().max(16.0) as u32;
    let base_h = (raw_base_h * uniform_scale).round().max(8.0) as u32;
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

/// Heuristic check for whether a token has opaque rectangular corners (rather than a circular/hex cutout).
pub fn is_rectangular_token(img: &RgbaImage) -> bool {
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
    let k = 0.552_284_8 * r;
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

fn escape_pdf_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let ch = match c {
            '\\' => {
                out.push_str("\\\\");
                continue;
            }
            '(' => {
                out.push_str("\\(");
                continue;
            }
            ')' => {
                out.push_str("\\)");
                continue;
            }
            ' '..='~' => c,
            // Transliterate common Portuguese/Latin-1 accents for Type1 WinAnsi / ASCII safety
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'Á' | 'À' | 'Â' | 'Ã' | 'Ä' => 'A',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'É' | 'È' | 'Ê' | 'Ë' => 'E',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'Í' | 'Ì' | 'Î' | 'Ï' => 'I',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'Ó' | 'Ò' | 'Ô' | 'Õ' | 'Ö' => 'O',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'Ú' | 'Ù' | 'Û' | 'Ü' => 'U',
            'ç' => 'c',
            'Ç' => 'C',
            'ñ' => 'n',
            'Ñ' => 'N',
            _ => continue,
        };
        out.push(ch);
    }
    out
}

fn pdf_rounded_rect_stroke(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    width: f32,
    rgb: [f32; 3],
) -> String {
    let k = 0.552_284_8 * r;
    let x1 = x + w;
    let y1 = y + h;
    format!(
        "q {width:.2} w {:.2} {:.2} {:.2} RG \
         {:.3} {:.3} m \
         {:.3} {:.3} l {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c \
         {:.3} {:.3} l {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c \
         {:.3} {:.3} l {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c \
         {:.3} {:.3} l {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c S Q\n",
        rgb[0], rgb[1], rgb[2],
        x + r, y,
        x1 - r, y, x1 - r + k, y, x1, y + r - k, x1, y + r,
        x1, y1 - r, x1, y1 - r + k, x1 - r + k, y1, x1 - r, y1,
        x + r, y1, x + r - k, y1, x, y1 - r + k, x, y1 - r,
        x, y + r, x, y + r - k, x + r - k, y, x + r, y,
    )
}

fn pdf_calibration_ruler(x_pt: f32, y_pt: f32) -> String {
    let len_50 = 50.0 * MM_TO_PT;
    let mut s = format!(
        "q 0.6 w 0.25 0.25 0.28 RG {x_pt:.3} {y_pt:.3} m {:.3} {y_pt:.3} l S ",
        x_pt + len_50
    );
    for mm in (0..=50).step_by(10) {
        let tx = x_pt + (mm as f32) * MM_TO_PT;
        let tick_h = if mm == 0 || mm == 50 { 5.5 } else { 3.5 };
        s.push_str(&format!(
            "{tx:.3} {y_pt:.3} m {tx:.3} {:.3} l S ",
            y_pt + tick_h
        ));
    }
    let tx_label = x_pt + len_50 + 5.0;
    s.push_str(&format!(
        "BT 0.30 0.30 0.34 rg /F1 6.2 Tf {tx_label:.3} {:.3} Td (50 mm \\(1:1 scale check\\)) Tj ET Q\n",
        y_pt + 0.8
    ));
    s
}

fn pdf_copy_badge(cx: f32, cy: f32, r: f32, text: &str, upside_down: bool) -> String {
    let esc = escape_pdf_literal(text);
    let k = 0.552_284_8 * r;
    let font_sz = if esc.len() >= 3 {
        r * 0.92
    } else if esc.len() == 2 {
        r * 1.08
    } else {
        r * 1.25
    };
    let approx_w = esc.len() as f32 * font_sz * 0.56;
    let tx = -approx_w * 0.5;
    let ty = -font_sz * 0.34;
    let rot = if upside_down { "-1 0 0 -1" } else { "1 0 0 1" };
    format!(
        "q {rot} {cx:.3} {cy:.3} cm \
         0.95 w 0.11 0.12 0.15 rg 1 1 1 RG \
         {r:.3} 0 m \
         {r:.3} {k:.3} {k:.3} {r:.3} 0 {r:.3} c \
         -{k:.3} {r:.3} -{r:.3} {k:.3} -{r:.3} 0 c \
         -{r:.3} -{k:.3} -{k:.3} -{r:.3} 0 -{r:.3} c \
         {k:.3} -{r:.3} {r:.3} -{k:.3} {r:.3} 0 c B \
         BT 1 1 1 rg /F1 {font_sz:.2} Tf {tx:.3} {ty:.3} Td ({esc}) Tj ET Q\n"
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
