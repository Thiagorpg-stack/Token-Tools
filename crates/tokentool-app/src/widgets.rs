use crate::icons::{AppIcon, IconAtlas};
use crate::theme;
use egui::{
    Align, Align2, Color32, FontId, Id, Layout, Pos2, Rect, Response, RichText, Sense, Shape,
    Stroke, StrokeKind, Ui, Vec2,
};
use std::ops::RangeInclusive;
use tokentool_core::{OutputImageFormat, FACTION_TINT_SWATCHES};

pub enum SimpleNoticeAction {
    SwitchToPro,
    Dismiss,
}

/// Top 28px header bar for docked panels (re_ui style).
pub fn panel_header(ui: &mut Ui, title: &str, right_content: impl FnOnce(&mut Ui)) {
    let rect = egui::Frame::NONE
        .fill(theme::BG_HEADER)
        .inner_margin(egui::Margin::symmetric(10, 5))
        .show(ui, |ui| {
            ui.set_min_height(18.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(title)
                        .size(10.5)
                        .strong()
                        .color(theme::TEXT_DIM),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    right_content(ui);
                });
            });
        })
        .response
        .rect;

    ui.painter().line_segment(
        [
            Pos2::new(rect.left(), rect.bottom()),
            Pos2::new(rect.right(), rect.bottom()),
        ],
        Stroke::new(1.0_f32, theme::DIVIDER),
    );
}

/// Flush collapsible section header (`#242323`) with crisp painted chevron and tight body padding.
pub fn collapsible_section<R>(
    ui: &mut Ui,
    id_salt: &str,
    title: &str,
    default_open: bool,
    body: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let id = ui.make_persistent_id(id_salt);
    let mut open = ui
        .ctx()
        .data_mut(|d| d.get_persisted::<bool>(id).unwrap_or(default_open));

    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 25.0), Sense::click());
    if resp.clicked() {
        open = !open;
        ui.ctx().data_mut(|d| d.insert_persisted(id, open));
    }

    let bg = if resp.hovered() {
        theme::BG_CONTROL
    } else {
        theme::BG_SECTION
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, bg);
    painter.line_segment(
        [
            Pos2::new(rect.left(), rect.top()),
            Pos2::new(rect.right(), rect.top()),
        ],
        Stroke::new(1.0_f32, theme::DIVIDER),
    );
    painter.line_segment(
        [
            Pos2::new(rect.left(), rect.bottom()),
            Pos2::new(rect.right(), rect.bottom()),
        ],
        Stroke::new(1.0_f32, theme::DIVIDER),
    );

    // Painted geometric chevron (no Unicode/emoji fallback differences).
    let cx = rect.left() + 12.0;
    let cy = rect.center().y;
    let chevron_color = if resp.hovered() {
        theme::TEXT_STRONG
    } else {
        theme::TEXT_DIM
    };
    let tri = if open {
        vec![
            Pos2::new(cx - 3.5, cy - 2.0),
            Pos2::new(cx + 3.5, cy - 2.0),
            Pos2::new(cx, cy + 2.5),
        ]
    } else {
        vec![
            Pos2::new(cx - 2.0, cy - 3.5),
            Pos2::new(cx + 2.5, cy),
            Pos2::new(cx - 2.0, cy + 3.5),
        ]
    };
    painter.add(Shape::convex_polygon(tri, chevron_color, Stroke::NONE));

    painter.text(
        Pos2::new(rect.left() + 22.0, rect.center().y),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(11.0),
        if open {
            theme::TEXT_STRONG
        } else {
            theme::TEXT
        },
    );

    if open {
        let out = egui::Frame::NONE
            .fill(theme::BG_PANEL)
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| body(ui))
            .inner;
        Some(out)
    } else {
        None
    }
}

/// Graphite/Blender-style horizontal fill-bar numeric scrubber (`f32`).
/// Drag horizontally to scrub (hold Shift for 0.1x precision), or click to type an exact value.
pub fn scrub_bar_f32(
    ui: &mut Ui,
    id_salt: &str,
    label: &str,
    value: &mut f32,
    range: RangeInclusive<f32>,
    suffix: &str,
    decimals: usize,
) -> bool {
    let min = *range.start();
    let max = *range.end();
    let span = (max - min).max(1e-6);
    let id = ui.make_persistent_id(id_salt);
    let edit_id = Id::new((id, "edit_buf"));
    let mut editing: Option<String> = ui.ctx().data_mut(|d| d.get_temp(edit_id));
    let mut changed = false;

    let width = ui.available_width().max(80.0);
    let height = 22.0;

    if let Some(mut buf) = editing.take() {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
        let mut child_ui = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        let te = child_ui.add(
            egui::TextEdit::singleline(&mut buf)
                .desired_width(width)
                .font(FontId::monospace(11.0)),
        );
        if !te.has_focus() {
            te.request_focus();
        }
        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
        let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
        if enter || te.lost_focus() {
            if !esc {
                let normalized = buf.trim().replace(',', ".");
                if let Ok(parsed) = normalized.parse::<f32>() {
                    if parsed.is_finite() {
                        let clamped = parsed.clamp(min, max);
                        if (clamped - *value).abs() > 1e-6 {
                            *value = clamped;
                            changed = true;
                        }
                    }
                }
            }
            te.surrender_focus();
            ui.ctx().data_mut(|d| d.remove_temp::<String>(edit_id));
        } else if esc {
            te.surrender_focus();
            ui.ctx().data_mut(|d| d.remove_temp::<String>(edit_id));
        } else {
            ui.ctx().data_mut(|d| d.insert_temp(edit_id, buf));
        }
        return changed;
    }

    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }

    if resp.dragged() {
        let delta_x = resp.drag_delta().x;
        if delta_x.abs() > 0.0 {
            let fine = ui.input(|i| i.modifiers.shift);
            let mult = if fine { 0.1 } else { 1.0 };
            let next = (*value + (delta_x / rect.width().max(60.0)) * span * mult).clamp(min, max);
            if (next - *value).abs() > 1e-6 {
                *value = next;
                changed = true;
            }
        }
    } else if resp.clicked() {
        let text = format!("{:.*}", decimals, *value);
        ui.ctx().data_mut(|d| d.insert_temp(edit_id, text));
    }

    let frac = ((*value - min) / span).clamp(0.0, 1.0);
    let painter = ui.painter();
    painter.rect_filled(rect, theme::RADIUS, theme::BG_INPUT);
    if frac > 0.001 {
        let fill_rect = Rect::from_min_max(
            Pos2::new(rect.left() + 1.0, rect.top() + 1.0),
            Pos2::new(
                rect.left() + 1.0 + (rect.width() - 2.0) * frac,
                rect.bottom() - 1.0,
            ),
        );
        painter.rect_filled(fill_rect, theme::RADIUS_SM, theme::SCRUB_FILL);
    }
    let border = if resp.dragged() {
        theme::ACCENT
    } else if resp.hovered() {
        Color32::from_rgb(0x5A, 0x59, 0x59)
    } else {
        theme::DIVIDER
    };
    painter.rect_stroke(rect, theme::RADIUS, Stroke::new(1.0_f32, border), StrokeKind::Inside);

    if !label.is_empty() {
        painter.text(
            Pos2::new(rect.left() + 7.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(11.0),
            theme::TEXT_DIM,
        );
    }
    let val_str = format!("{:.*}{}", decimals, *value, suffix);
    painter.text(
        Pos2::new(rect.right() - 7.0, rect.center().y),
        Align2::RIGHT_CENTER,
        val_str,
        FontId::monospace(11.0),
        theme::TEXT_STRONG,
    );

    changed
}

/// Graphite/Blender-style horizontal fill-bar numeric scrubber (`u32`) with fractional drag
/// accumulator so slow drags advance smoothly across integer steps.
pub fn scrub_bar_u32(
    ui: &mut Ui,
    id_salt: &str,
    label: &str,
    value: &mut u32,
    range: RangeInclusive<u32>,
    suffix: &str,
) -> bool {
    let min = *range.start();
    let max = *range.end();
    let acc_id = ui.make_persistent_id((id_salt, "u32_frac_acc"));
    let mut fval = ui
        .ctx()
        .data_mut(|d| d.get_temp::<f32>(acc_id))
        .unwrap_or(*value as f32);
    // Sync accumulator if value was changed externally
    if (fval.round() as i64 - *value as i64).abs() > 0 {
        fval = *value as f32;
    }
    let _ = scrub_bar_f32(
        ui,
        id_salt,
        label,
        &mut fval,
        (min as f32)..=(max as f32),
        suffix,
        0,
    );
    let rounded = fval.round().clamp(min as f32, max as f32) as u32;
    let is_dragging = ui.ctx().input(|i| i.pointer.any_down());
    if is_dragging {
        ui.ctx().data_mut(|d| d.insert_temp(acc_id, fval));
    } else {
        ui.ctx().data_mut(|d| d.remove_temp::<f32>(acc_id));
    }
    if rounded != *value {
        *value = rounded;
        true
    } else {
        false
    }
}

/// Flat desktop button (`#2C2B2B`, `#3D3C3C` when active).
pub fn desktop_button(ui: &mut Ui, label: &str, active: bool) -> Response {
    let fill = if active {
        theme::ACCENT_SUBTLE
    } else {
        theme::BG_CONTROL
    };
    let stroke = if active {
        Stroke::new(1.0_f32, theme::ACCENT)
    } else {
        Stroke::new(1.0_f32, theme::STROKE)
    };
    let text_col = if active {
        theme::ICON_ACTIVE
    } else {
        theme::TEXT
    };
    ui.add(
        egui::Button::new(RichText::new(label).size(11.5).color(text_col))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(theme::RADIUS),
    )
}

/// Primary `#3574D4` accent desktop button (reserved strictly for main commit/export actions).
pub fn primary_button(ui: &mut Ui, label: &str) -> Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(11.5).strong().color(theme::ICON_ACTIVE))
            .fill(theme::ACCENT)
            .stroke(Stroke::new(1.0_f32, theme::ACCENT_HOVER))
            .corner_radius(theme::RADIUS),
    )
}

/// Square icon-only toolbar button with Spectrum monochrome silhouette tinting.
#[allow(clippy::too_many_arguments)]
pub fn icon_button(
    ui: &mut Ui,
    icons: &mut IconAtlas,
    icon: AppIcon,
    btn_size: f32,
    icon_size: f32,
    active: bool,
    enabled: bool,
    tooltip: &str,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::splat(btn_size),
        if enabled { Sense::click() } else { Sense::hover() },
    );

    let fill = if !enabled {
        Color32::TRANSPARENT
    } else if active {
        theme::ACCENT_SUBTLE
    } else if resp.hovered() {
        theme::BG_CONTROL
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if active && enabled {
        Stroke::new(1.0_f32, theme::ACCENT)
    } else if resp.hovered() && enabled {
        Stroke::new(1.0_f32, theme::STROKE)
    } else {
        Stroke::NONE
    };
    ui.painter().rect(rect, theme::RADIUS, fill, stroke, StrokeKind::Inside);

    let tint = if !enabled {
        theme::TEXT_MUTED
    } else if active {
        theme::ICON_ACTIVE
    } else if resp.hovered() {
        theme::ICON_HOVER
    } else {
        theme::ICON_IDLE
    };

    let tex_id = icons.texture_id(ui.ctx(), icon);
    let img_rect = Rect::from_center_size(rect.center(), Vec2::splat(icon_size));
    ui.painter().image(
        tex_id,
        img_rect,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        tint,
    );

    if !tooltip.is_empty() {
        resp.on_hover_text(tooltip)
    } else {
        resp
    }
}

/// Compact horizontal button with monochrome Spectrum icon + label.
pub fn icon_text_button(
    ui: &mut Ui,
    icons: &mut IconAtlas,
    icon: AppIcon,
    label: &str,
    active: bool,
    primary: bool,
    enabled: bool,
) -> Response {
    let icon_size = 13.5;
    let font = FontId::proportional(11.5);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, theme::TEXT);
    let w = 8.0 + icon_size + 5.0 + galley.size().x + 8.0;
    let h = 23.0;
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(w, h),
        if enabled { Sense::click() } else { Sense::hover() },
    );

    let (fill, stroke, fg) = if !enabled {
        (theme::BG_PANEL, Stroke::new(1.0_f32, theme::DIVIDER), theme::TEXT_MUTED)
    } else if primary {
        let bg = if resp.hovered() {
            theme::ACCENT_HOVER
        } else {
            theme::ACCENT
        };
        (bg, Stroke::new(1.0_f32, theme::ACCENT_HOVER), theme::ICON_ACTIVE)
    } else if active {
        (
            theme::ACCENT_SUBTLE,
            Stroke::new(1.0_f32, theme::ACCENT),
            theme::ICON_ACTIVE,
        )
    } else if resp.hovered() {
        (
            theme::BG_CONTROL_HOVER,
            Stroke::new(1.0_f32, Color32::from_rgb(0x5A, 0x59, 0x59)),
            theme::TEXT_STRONG,
        )
    } else {
        (theme::BG_CONTROL, Stroke::new(1.0_f32, theme::STROKE), theme::TEXT)
    };

    ui.painter()
        .rect(rect, theme::RADIUS, fill, stroke, StrokeKind::Inside);

    let icon_tint = if !enabled {
        theme::TEXT_MUTED
    } else if primary || active {
        theme::ICON_ACTIVE
    } else if resp.hovered() {
        theme::ICON_HOVER
    } else {
        theme::ICON_IDLE
    };
    let tex_id = icons.texture_id(ui.ctx(), icon);
    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.left() + 8.0 + icon_size * 0.5, rect.center().y),
        Vec2::splat(icon_size),
    );
    ui.painter().image(
        tex_id,
        icon_rect,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        icon_tint,
    );

    ui.painter().text(
        Pos2::new(icon_rect.right() + 5.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(11.5),
        fg,
    );

    resp
}

/// 40px left tool-strip square button with 2px `#3574D4` left indicator bar when active.
pub fn tool_strip_button(
    ui: &mut Ui,
    icons: &mut IconAtlas,
    icon: AppIcon,
    active: bool,
    tooltip: &str,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(32.0, 30.0), Sense::click());
    let fill = if active {
        theme::ACCENT_SUBTLE
    } else if resp.hovered() {
        theme::BG_CONTROL
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if active {
        Stroke::new(1.0_f32, Color32::from_rgb(0x2F, 0x5A, 0x9C))
    } else {
        Stroke::NONE
    };
    ui.painter()
        .rect(rect, theme::RADIUS, fill, stroke, StrokeKind::Inside);

    if active {
        let bar = Rect::from_min_max(
            Pos2::new(rect.left(), rect.top() + 3.0),
            Pos2::new(rect.left() + 2.5, rect.bottom() - 3.0),
        );
        ui.painter().rect_filled(bar, 1.0, theme::ACCENT);
    }

    let tint = if active {
        theme::ICON_ACTIVE
    } else if resp.hovered() {
        theme::ICON_HOVER
    } else {
        theme::ICON_IDLE
    };
    let tex_id = icons.texture_id(ui.ctx(), icon);
    let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(16.0));
    ui.painter().image(
        tex_id,
        icon_rect,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        tint,
    );

    resp.on_hover_text(tooltip)
}

/// Single item inside a dark segmented toggle control.
pub fn segmented_item(ui: &mut Ui, label: &str, selected: bool, min_width: f32) -> Response {
    let font = FontId::proportional(11.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), theme::TEXT);
    let w = (galley.size().x + 14.0).max(min_width);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 20.0), Sense::click());

    let fill = if selected {
        theme::BG_CONTROL_ACTIVE
    } else if resp.hovered() {
        theme::BG_CONTROL
    } else {
        Color32::TRANSPARENT
    };
    let fg = if selected {
        theme::ICON_ACTIVE
    } else if resp.hovered() {
        theme::TEXT_STRONG
    } else {
        theme::TEXT_DIM
    };
    ui.painter().rect_filled(rect, theme::RADIUS_SM, fill);
    if selected {
        ui.painter().rect_stroke(
            rect,
            theme::RADIUS_SM,
            Stroke::new(1.0_f32, theme::STROKE),
            StrokeKind::Inside,
        );
    }
    ui.painter()
        .text(rect.center(), Align2::CENTER_CENTER, label, font, fg);
    resp
}

/// 8-swatch faction border tint strip matching `FACTION_TINT_SWATCHES`.
pub fn faction_swatch_grid(
    ui: &mut Ui,
    current_tint: &mut [u8; 4],
    i18n: &tokentool_assets::I18n,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let avail = ui.available_width();
        let sw = ((avail - 7.0 * 4.0) / 8.0).clamp(18.0, 30.0);
        for &(name, rgba) in FACTION_TINT_SWATCHES {
            let selected = *current_tint == rgba || (rgba[3] == 0 && current_tint[3] == 0);
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(sw, 18.0), Sense::click());
            let painter = ui.painter();
            if rgba[3] == 0 {
                painter.rect_filled(rect, theme::RADIUS_SM, theme::BG_INPUT);
                painter.line_segment(
                    [
                        Pos2::new(rect.left() + 3.0, rect.bottom() - 3.0),
                        Pos2::new(rect.right() - 3.0, rect.top() + 3.0),
                    ],
                    Stroke::new(1.5_f32, theme::STATUS_ERR),
                );
            } else {
                painter.rect_filled(
                    rect,
                    theme::RADIUS_SM,
                    Color32::from_rgb(rgba[0], rgba[1], rgba[2]),
                );
            }
            let border = if selected {
                Stroke::new(1.5_f32, theme::ICON_ACTIVE)
            } else if resp.hovered() {
                Stroke::new(1.0_f32, theme::TEXT_STRONG)
            } else {
                Stroke::new(1.0_f32, theme::STROKE)
            };
            painter.rect_stroke(rect, theme::RADIUS_SM, border, StrokeKind::Inside);
            if resp.on_hover_text(i18n.t(name)).clicked() {
                *current_tint = rgba;
                changed = true;
            }
        }
    });
    changed
}

/// Flush 25px Simple Mode notice strip with one-click switch to Pro Mode.
pub fn simple_mode_notice_bar(
    ui: &mut Ui,
    icons: &mut IconAtlas,
    i18n: &tokentool_assets::I18n,
) -> Option<SimpleNoticeAction> {
    let mut action = None;
    egui::Frame::NONE
        .fill(theme::BG_NOTICE)
        .stroke(Stroke::new(1.0_f32, theme::STROKE_NOTICE))
        .inner_margin(egui::Margin::symmetric(12, 3))
        .show(ui, |ui| {
            ui.set_min_height(19.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(i18n.t("Simple Mode"))
                        .size(11.0)
                        .strong()
                        .color(Color32::from_rgb(0x8C, 0xBB, 0xFF)),
                );
                ui.label(
                    RichText::new(i18n.t(
                        "— showing essential framing & export tools. Need AI cutout, 3D pop-out, grading, badges, or swarm?",
                    ))
                    .size(11.0)
                    .color(theme::TEXT),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(
                        ui,
                        icons,
                        AppIcon::Close,
                        18.0,
                        11.0,
                        false,
                        true,
                        i18n.t("Dismiss notice (re-enable anytime in View menu)"),
                    )
                    .clicked()
                    {
                        action = Some(SimpleNoticeAction::Dismiss);
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(i18n.t("Switch to Pro Mode"))
                                    .size(10.5)
                                    .strong()
                                    .color(theme::ICON_ACTIVE),
                            )
                            .fill(theme::ACCENT)
                            .stroke(Stroke::NONE)
                            .corner_radius(theme::RADIUS_SM),
                        )
                        .clicked()
                    {
                        action = Some(SimpleNoticeAction::SwitchToPro);
                    }
                });
            });
        });
    action
}

/// Shared image format combo box styled for darkroom panels.
pub fn format_combo(ui: &mut Ui, id_salt: &str, fmt: &mut OutputImageFormat) -> bool {
    let mut changed = false;
    egui::ComboBox::from_id_salt(id_salt)
        .selected_text(fmt.extension().to_uppercase())
        .width(74.0)
        .show_ui(ui, |ui| {
            for &opt in OutputImageFormat::ALL {
                if ui
                    .selectable_value(fmt, opt, format!("{} ({})", opt.extension().to_uppercase(), opt.description()))
                    .changed()
                {
                    changed = true;
                }
            }
        });
    changed
}

/// Small vertical divider bar for toolbars.
pub fn toolbar_separator(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(7.0, 18.0), Sense::hover());
    ui.painter().line_segment(
        [
            Pos2::new(rect.center().x, rect.top() + 2.0),
            Pos2::new(rect.center().x, rect.bottom() - 2.0),
        ],
        Stroke::new(1.0_f32, theme::DIVIDER),
    );
}
