use crate::icons::AppIcon;
use crate::state::TokenToolApp;
use crate::theme;
use crate::widgets;
use egui::{Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};
use tokentool_core::{
    BadgeCorner, MapPreviewStyle, MoodPreset, PortraitEffects, SmartFrameFocus, StylePreset,
    UiExperienceMode, GRID_BASE_DPI_PRESETS, GRID_SIZE_PRESETS, MAX_OVERLAY_SIZE,
    MIN_OVERLAY_SIZE,
};

/// Right 298px docked inspector for `Create` workspace (adapts cleanly to Simple vs Pro mode).
pub fn draw_create_inspector(app: &mut TokenToolApp, ui: &mut Ui) {
    let i18n = app.i18n.clone();
    widgets::panel_header(ui, i18n.t("INSPECTOR"), |ui| {
        let mode_label = match app.config.ui_mode {
            UiExperienceMode::Simple => i18n.t("SIMPLE"),
            UiExperienceMode::Pro => i18n.t("PRO"),
        };
        ui.label(
            RichText::new(mode_label)
                .size(9.5)
                .monospace()
                .color(if app.config.ui_mode == UiExperienceMode::Pro {
                    theme::OVERLAY_GUIDE
                } else {
                    theme::TEXT_MUTED
                }),
        );
    });

    egui::ScrollArea::vertical()
        .id_salt("create_inspector_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            draw_output_preview_section(app, ui);
            draw_vtt_grid_size_section(app, ui);
            draw_frame_layer_section(app, ui);
            draw_style_presets_section(app, ui);

            if app.config.ui_mode == UiExperienceMode::Pro {
                draw_ai_cutout_section(app, ui, false);
                draw_mood_presets_section(app, ui, false);
                draw_grading_section(app, ui, false);
                draw_background_section(app, ui, false);
                draw_badges_swarm_section(app, ui, false);
            } else {
                ui.add_space(6.0);
                egui::Frame::NONE
                    .fill(theme::BG_SECTION)
                    .stroke(Stroke::new(1.0_f32, theme::DIVIDER))
                    .corner_radius(theme::RADIUS)
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(i18n.t(
                                "Pro controls hidden (Cutout, Mood, Grading, Badges)",
                            ))
                            .size(10.5)
                            .color(theme::TEXT_MUTED),
                        );
                        ui.add_space(6.0);
                        let bw = ui.available_width();
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(i18n.t("Enable Pro Mode"))
                                        .size(11.0)
                                        .strong()
                                        .color(theme::TEXT_STRONG),
                                )
                                .min_size(Vec2::new(bw, 24.0))
                                .fill(theme::BG_CONTROL)
                                .stroke(Stroke::new(1.0_f32, theme::ACCENT))
                                .corner_radius(theme::RADIUS),
                            )
                            .clicked()
                        {
                            app.config.ui_mode = UiExperienceMode::Pro;
                            let msg = i18n.t("Switched to Pro Mode").to_string();
                            app.set_status(ui.ctx(), msg);
                        }
                    });
                ui.add_space(8.0);
            }
        });
}

/// Right 310px docked inspector for `Cutout & FX` workspace (masking, grading, badges & swarm first).
pub fn draw_cutout_fx_inspector(app: &mut TokenToolApp, ui: &mut Ui) {
    let i18n = app.i18n.clone();
    widgets::panel_header(ui, i18n.t("CUTOUT & FX"), |ui| {
        if widgets::desktop_button(ui, i18n.t("Export..."), false).clicked() {
            app.show_export_hub = true;
        }
    });

    egui::ScrollArea::vertical()
        .id_salt("cutout_fx_inspector_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            draw_output_preview_section(app, ui);
            draw_ai_cutout_section(app, ui, true);
            draw_mood_presets_section(app, ui, true);
            draw_grading_section(app, ui, true);
            draw_background_section(app, ui, false);
            draw_badges_swarm_section(app, ui, false);
        });
}

fn draw_output_preview_section(app: &mut TokenToolApp, ui: &mut Ui) {
    let i18n = app.i18n.clone();
    widgets::collapsible_section(ui, "sec_output_preview", i18n.t("Output Preview"), true, |ui| {
        // 1:1 | Battle Map segmented toggle + dimensions readout
        ui.horizontal(|ui| {
            egui::Frame::NONE
                .fill(theme::BG_INPUT)
                .stroke(Stroke::new(1.0_f32, theme::DIVIDER))
                .corner_radius(theme::RADIUS)
                .inner_margin(egui::Margin::same(1))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 1.0;
                        if widgets::segmented_item(ui, "1:1", !app.config.show_map_preview, 40.0)
                            .clicked()
                        {
                            app.config.show_map_preview = false;
                        }
                        if widgets::segmented_item(
                            ui,
                            i18n.t("Battle Map"),
                            app.config.show_map_preview,
                            68.0,
                        )
                        .clicked()
                        {
                            app.config.show_map_preview = true;
                        }
                    });
                });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let est = match app.preview_est_bytes {
                    Some(b) if b >= 1024 * 1024 => {
                        format!("{:.1} MB", b as f64 / (1024.0 * 1024.0))
                    }
                    Some(b) => format!("~{} KB", (b / 1024).max(1)),
                    None => String::new(),
                };
                ui.label(
                    RichText::new(format!(
                        "{}x{} {}",
                        app.config.composition.overlay_width,
                        app.config.composition.overlay_height,
                        est
                    ))
                    .size(10.0)
                    .monospace()
                    .color(theme::TEXT_DIM),
                );
            });
        });

        ui.add_space(6.0);

        // Preview canvas (either 1:1 checkerboard OR Battle Map scale view)
        let avail_w = ui.available_width();
        if app.config.show_map_preview {
            draw_map_scale_preview(app, ui, avail_w);
        } else {
            ui.vertical_centered(|ui| {
                let side = 164.0_f32.min(avail_w);
                let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), Sense::click_and_drag());
                let painter = ui.painter_at(rect);

                let checker = app.ensure_checker_texture(ui.ctx());
                let uv = Rect::from_min_max(
                    Pos2::ZERO,
                    Pos2::new(rect.width() / 16.0, rect.height() / 16.0),
                );
                painter.image(checker.id(), rect, uv, Color32::WHITE);

                if let Some(ref tex) = app.preview_tex {
                    let sz = tex.size_vec2();
                    if sz.x > 0.0 && sz.y > 0.0 {
                        let scale = ((side - 14.0) / sz.x).min((side - 14.0) / sz.y);
                        let img_rect = Rect::from_center_size(rect.center(), sz * scale);
                        painter.image(
                            tex.id(),
                            img_rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }
                }
                painter.rect_stroke(
                    rect,
                    theme::RADIUS,
                    Stroke::new(1.0_f32, theme::DIVIDER),
                    StrokeKind::Inside,
                );

                let tip = resp.on_hover_text(i18n.t(
                    "Drag directly to Foundry, Roll20, MapTool, Discord, or Explorer.\nLeft-drag = Token • Right-drag = Portrait",
                ));
                if tip.drag_started_by(egui::PointerButton::Primary) {
                    app.start_token_drag_out(ui.ctx(), false);
                } else if tip.drag_started_by(egui::PointerButton::Secondary) {
                    app.start_token_drag_out(ui.ctx(), true);
                }
            });
        }

        ui.add_space(7.0);

        // Desktop: Dedicated Drag Token Out bar; Browser: 1-Click Download Token bar
        let (drag_rect, drag_resp) =
            ui.allocate_exact_size(Vec2::new(avail_w, 26.0), Sense::click_and_drag());
        let drag_bg = if drag_resp.hovered() || drag_resp.dragged() {
            theme::BG_CONTROL_HOVER
        } else {
            theme::BG_CONTROL
        };
        ui.painter().rect(
            drag_rect,
            theme::RADIUS,
            drag_bg,
            Stroke::new(1.0_f32, theme::STROKE),
            StrokeKind::Inside,
        );
        let bar_icon = if crate::platform_rt::is_web() {
            AppIcon::Save
        } else {
            AppIcon::Drag
        };
        let drag_ico = app.icons.texture_id(ui.ctx(), bar_icon);
        ui.painter().image(
            drag_ico,
            Rect::from_center_size(
                Pos2::new(drag_rect.left() + 14.0, drag_rect.center().y),
                Vec2::splat(13.0),
            ),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            theme::ICON_IDLE,
        );
        let bar_label = if crate::platform_rt::is_web() {
            i18n.t("Download Token  (Ctrl+S)")
        } else {
            i18n.t("Drag Token Out  (R-Click: Portrait)")
        };
        ui.painter().text(
            drag_rect.center() + Vec2::new(4.0, 0.0),
            Align2::CENTER_CENTER,
            bar_label,
            FontId::proportional(11.0),
            theme::TEXT_STRONG,
        );
        if drag_resp.hovered() {
            ui.ctx().set_cursor_icon(if crate::platform_rt::is_web() {
                egui::CursorIcon::PointingHand
            } else {
                egui::CursorIcon::Grab
            });
        }
        let drag_tip = drag_resp.on_hover_text(if crate::platform_rt::is_web() {
            i18n.t("Download finished token image directly from your browser")
        } else {
            i18n.t("Drag onto your desktop, Discord, MapTool, or VTT browser window")
        });
        if crate::platform_rt::is_web() {
            if drag_tip.clicked() {
                app.save_token_dialog(ui.ctx());
            }
        } else if drag_tip.drag_started_by(egui::PointerButton::Primary) {
            app.start_token_drag_out(ui.ctx(), false);
        } else if drag_tip.drag_started_by(egui::PointerButton::Secondary) {
            app.start_token_drag_out(ui.ctx(), true);
        }

        ui.add_space(5.0);

        // Quick Copy, + Print Sheet, & Save As row
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let third = ((avail_w - 8.0) / 3.0).max(58.0);
            ui.allocate_ui(Vec2::new(third, 24.0), |ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new(i18n.t("Copy")).size(11.0).color(theme::TEXT))
                            .min_size(Vec2::new(third, 24.0))
                            .fill(theme::BG_CONTROL)
                            .stroke(Stroke::new(1.0_f32, theme::STROKE))
                            .corner_radius(theme::RADIUS),
                    )
                    .on_hover_text(i18n.t("Copy token image to clipboard (Ctrl+C)"))
                    .clicked()
                {
                    app.copy_token_to_clipboard(ui.ctx());
                }
            });
            ui.allocate_ui(Vec2::new(third, 24.0), |ui| {
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(i18n.t("+ Print")).size(11.0).color(theme::TEXT),
                        )
                        .min_size(Vec2::new(third, 24.0))
                        .fill(theme::BG_CONTROL)
                        .stroke(Stroke::new(1.0_f32, theme::STROKE))
                        .corner_radius(theme::RADIUS),
                    )
                    .on_hover_text(i18n.t(
                        "Add current token at 300 DPI directly to the Print Sheet queue",
                    ))
                    .clicked()
                {
                    app.add_current_token_to_print_sheet(ui.ctx());
                }
            });
            ui.allocate_ui(Vec2::new(third, 24.0), |ui| {
                if ui
                    .add_enabled(
                        !app.dialog_in_flight,
                        egui::Button::new(
                            RichText::new(i18n.t("Save As..."))
                                .size(11.0)
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .min_size(Vec2::new(third, 24.0))
                        .fill(theme::ACCENT)
                        .stroke(Stroke::new(1.0_f32, theme::ACCENT_HOVER))
                        .corner_radius(theme::RADIUS),
                    )
                    .on_hover_text(i18n.t("Save token to file (Ctrl+S)"))
                    .clicked()
                {
                    app.save_token_dialog(ui.ctx());
                }
            });
        });
    });
}

fn draw_map_scale_preview(app: &mut TokenToolApp, ui: &mut Ui, avail_w: f32) {
    let i18n = app.i18n.clone();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        for &style in MapPreviewStyle::ALL {
            if widgets::desktop_button(
                ui,
                i18n.t(style.label()),
                app.config.map_preview_style == style,
            )
            .clicked()
            {
                app.config.map_preview_style = style;
            }
        }
    });
    ui.add_space(4.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(avail_w, 108.0), Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let (bg_a, bg_b, grid_col) = match app.config.map_preview_style {
        MapPreviewStyle::DungeonStone => (
            Color32::from_rgb(38, 40, 45),
            Color32::from_rgb(47, 50, 56),
            Color32::from_rgba_unmultiplied(15, 15, 20, 140),
        ),
        MapPreviewStyle::Grass => (
            Color32::from_rgb(52, 82, 42),
            Color32::from_rgb(62, 94, 50),
            Color32::from_rgba_unmultiplied(20, 40, 15, 110),
        ),
        MapPreviewStyle::Parchment => (
            Color32::from_rgb(204, 188, 154),
            Color32::from_rgb(194, 176, 140),
            Color32::from_rgba_unmultiplied(90, 72, 46, 110),
        ),
    };
    let tile = 34.0;
    let cols = (rect.width() / tile).ceil() as i32;
    let rows = (rect.height() / tile).ceil() as i32;
    for r in 0..rows {
        for c in 0..cols {
            let tr = Rect::from_min_size(
                Pos2::new(rect.left() + c as f32 * tile, rect.top() + r as f32 * tile),
                Vec2::splat(tile),
            );
            painter.rect_filled(tr, 0.0, if (r + c) % 2 == 0 { bg_a } else { bg_b });
            painter.rect_stroke(tr, 0.0, Stroke::new(1.0_f32, grid_col), StrokeKind::Inside);
        }
    }
    if let Some(ref tex) = app.preview_tex {
        let full_uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        let tsz = tex.size_vec2();
        let fit = |max_side: f32| -> Vec2 {
            if tsz.x > 0.0 && tsz.y > 0.0 {
                let s = (max_side / tsz.x).min(max_side / tsz.y);
                tsz * s
            } else {
                Vec2::splat(max_side)
            }
        };
        let r_small = Rect::from_center_size(
            Pos2::new(rect.left() + avail_w * 0.28, rect.center().y - 6.0),
            fit(50.0),
        );
        let r_med = Rect::from_center_size(
            Pos2::new(rect.left() + avail_w * 0.72, rect.center().y - 4.0),
            fit(76.0),
        );
        painter.image(tex.id(), r_small, full_uv, Color32::WHITE);
        painter.image(tex.id(), r_med, full_uv, Color32::WHITE);
        painter.text(
            Pos2::new(r_small.center().x, rect.bottom() - 9.0),
            Align2::CENTER_CENTER,
            "Roll20 70px",
            FontId::monospace(9.0),
            Color32::from_rgba_unmultiplied(240, 240, 240, 200),
        );
        painter.text(
            Pos2::new(r_med.center().x, rect.bottom() - 9.0),
            Align2::CENTER_CENTER,
            "Foundry 140px",
            FontId::monospace(9.0),
            Color32::from_rgba_unmultiplied(240, 240, 240, 200),
        );
    }
    painter.rect_stroke(
        rect,
        theme::RADIUS,
        Stroke::new(1.0_f32, theme::DIVIDER),
        StrokeKind::Inside,
    );
    if resp.drag_started_by(egui::PointerButton::Primary) {
        app.start_token_drag_out(ui.ctx(), false);
    }
}

fn draw_vtt_grid_size_section(app: &mut TokenToolApp, ui: &mut Ui) {
    let i18n = app.i18n.clone();
    widgets::collapsible_section(ui, "sec_vtt_grid", i18n.t("VTT Grid & Output Size"), true, |ui| {
        // Base DPI row
        ui.horizontal(|ui| {
            ui.label(RichText::new(i18n.t("Grid px")).size(10.5).color(theme::TEXT_DIM));
            ui.spacing_mut().item_spacing.x = 3.0;
            for &base in GRID_BASE_DPI_PRESETS {
                let tag = match base {
                    70 => "70 R20",
                    100 => "100 Fdy",
                    140 => "140 HD",
                    _ => "256",
                };
                if widgets::desktop_button(ui, tag, app.config.grid_base_px == base).clicked() {
                    app.config.grid_base_px = base;
                }
            }
        });
        ui.add_space(4.0);

        // Grid multiplier chips (1x1..6x6)
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let base = app.config.grid_base_px;
            for &(label, mult) in GRID_SIZE_PRESETS {
                let px = (base * mult).clamp(MIN_OVERLAY_SIZE, MAX_OVERLAY_SIZE);
                let active = app.config.composition.overlay_width == px
                    && app.config.composition.overlay_height == px;
                if widgets::desktop_button(ui, i18n.t(label), active)
                    .on_hover_text(format!("{px} x {px} px"))
                    .clicked()
                {
                    app.push_undo_snapshot();
                    app.config.composition.overlay_width = px;
                    app.config.composition.overlay_height = px;
                    app.preview_dirty = true;
                }
            }
        });

        ui.add_space(6.0);

        // W / H scrub bars + Spectrum Lock button (preserves active overlay's native aspect ratio!)
        let locked = app.config.composition.overlay_aspect_locked;
        let native_ratio = app
            .current_overlay
            .as_ref()
            .map(|ov| ov.native_width.max(1) as f64 / ov.native_height.max(1) as f64)
            .unwrap_or(1.0);
        let max_scrub_w = app.config.composition.overlay_width.clamp(2048, 4096);
        let max_scrub_h = app.config.composition.overlay_height.clamp(2048, 4096);
        ui.horizontal(|ui| {
            let scrub_w = ((ui.available_width() - 34.0) * 0.5).max(70.0);
            ui.allocate_ui(Vec2::new(scrub_w, 22.0), |ui| {
                let mut w = app.config.composition.overlay_width;
                if widgets::scrub_bar_u32(
                    ui,
                    "out_w",
                    i18n.t("W"),
                    &mut w,
                    MIN_OVERLAY_SIZE..=max_scrub_w,
                    "px",
                ) {
                    app.push_undo_coalesced("out_size");
                    app.config.composition.overlay_width = w;
                    if locked {
                        app.config.composition.overlay_height = (w as f64 / native_ratio)
                            .round()
                            .clamp(MIN_OVERLAY_SIZE as f64, 4096.0)
                            as u32;
                    }
                    app.preview_dirty = true;
                }
            });
            ui.allocate_ui(Vec2::new(scrub_w, 22.0), |ui| {
                let mut h = app.config.composition.overlay_height;
                if widgets::scrub_bar_u32(
                    ui,
                    "out_h",
                    i18n.t("H"),
                    &mut h,
                    MIN_OVERLAY_SIZE..=max_scrub_h,
                    "px",
                ) {
                    app.push_undo_coalesced("out_size");
                    app.config.composition.overlay_height = h;
                    if locked {
                        app.config.composition.overlay_width = (h as f64 * native_ratio)
                            .round()
                            .clamp(MIN_OVERLAY_SIZE as f64, 4096.0)
                            as u32;
                    }
                    app.preview_dirty = true;
                }
            });
            if widgets::icon_button(
                ui,
                &mut app.icons,
                AppIcon::Lock,
                22.0,
                13.0,
                locked,
                true,
                if locked {
                    i18n.t("Aspect ratio locked (click to unlock)")
                } else {
                    i18n.t("Aspect ratio unlocked (click to lock)")
                },
            )
            .clicked()
            {
                app.push_undo_snapshot();
                app.config.composition.overlay_aspect_locked = !locked;
                if app.config.composition.overlay_aspect_locked {
                    app.config.composition.overlay_height =
                        (app.config.composition.overlay_width as f64 / native_ratio)
                            .round()
                            .clamp(MIN_OVERLAY_SIZE as f64, 4096.0) as u32;
                    app.preview_dirty = true;
                }
            }
        });
    });
}

fn draw_frame_layer_section(app: &mut TokenToolApp, ui: &mut Ui) {
    let i18n = app.i18n.clone();
    widgets::collapsible_section(ui, "sec_frame_layer", i18n.t("Frame Layer"), true, |ui| {
        let mut op_pct = app.config.composition.overlay_opacity * 100.0;
        if widgets::scrub_bar_f32(
            ui,
            "frame_op",
            i18n.t("Opacity"),
            &mut op_pct,
            0.0..=100.0,
            "%",
            0,
        ) {
            app.push_undo_coalesced("frame_opacity");
            app.config.composition.overlay_opacity = (op_pct / 100.0).clamp(0.0, 1.0);
            app.preview_dirty = true;
        }
        ui.add_space(5.0);
        let mut clip = app.config.composition.clip_portrait;
        if ui
            .checkbox(&mut clip, i18n.t("Clip portrait inside frame"))
            .changed()
        {
            app.push_undo_snapshot();
            app.config.composition.clip_portrait = clip;
            app.preview_dirty = true;
        }
        let mut as_base = app.config.composition.overlay_use_as_base;
        if ui
            .checkbox(
                &mut as_base,
                i18n.t("Send frame behind portrait (base)"),
            )
            .changed()
        {
            app.push_undo_snapshot();
            app.config.composition.overlay_use_as_base = as_base;
            app.preview_dirty = true;
        }
    });
}

fn draw_style_presets_section(app: &mut TokenToolApp, ui: &mut Ui) {
    let i18n = app.i18n.clone();
    widgets::collapsible_section(
        ui,
        "sec_style_presets",
        i18n.t("Style Presets (.ttstyle)"),
        false,
        |ui| {
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut app.preset_name_input)
                        .hint_text(i18n.t("Campaign / faction name..."))
                        .desired_width((ui.available_width() - 48.0).max(90.0)),
                );
                if widgets::desktop_button(ui, i18n.t("Pin"), false).clicked() {
                    let name = if app.preset_name_input.trim().is_empty() {
                        format!(
                            "{} {}",
                            if i18n.is_pt_br() { "Estilo" } else { "Style" },
                            app.config.style_presets.len() + 1
                        )
                    } else {
                        app.preset_name_input.trim().to_string()
                    };
                    let preset = StylePreset::from_current(
                        name.clone(),
                        &app.config.composition,
                        &app.config.save_options,
                    );
                    app.config.style_presets.retain(|p| p.name != preset.name);
                    app.config.style_presets.push(preset);
                    app.preset_name_input.clear();
                    app.set_status(
                        ui.ctx(),
                        if i18n.is_pt_br() {
                            format!("Estilo '{name}' fixado")
                        } else {
                            format!("Pinned style '{name}'")
                        },
                    );
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if widgets::icon_text_button(
                    ui,
                    &mut app.icons,
                    AppIcon::Disk,
                    i18n.t("Save .ttstyle"),
                    false,
                    false,
                    !app.dialog_in_flight,
                )
                .clicked()
                {
                    app.open_save_preset_async(ui.ctx());
                }
                if widgets::icon_text_button(
                    ui,
                    &mut app.icons,
                    AppIcon::Open,
                    i18n.t("Load .ttstyle"),
                    false,
                    false,
                    !app.dialog_in_flight,
                )
                .clicked()
                {
                    app.open_load_preset_async(ui.ctx());
                }
            });

            let mut apply_preset: Option<StylePreset> = None;
            let mut delete_idx: Option<usize> = None;
            if !app.config.style_presets.is_empty() {
                ui.add_space(5.0);
                for (idx, preset) in app.config.style_presets.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let bw = (ui.available_width() - 26.0).max(80.0);
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(&preset.name).size(11.0).color(theme::TEXT),
                                )
                                .min_size(Vec2::new(bw, 22.0))
                                .fill(theme::BG_CONTROL)
                                .stroke(Stroke::new(1.0_f32, theme::DIVIDER))
                                .corner_radius(theme::RADIUS_SM),
                            )
                            .clicked()
                        {
                            apply_preset = Some(preset.clone());
                        }
                        if widgets::icon_button(
                            ui,
                            &mut app.icons,
                            AppIcon::Close,
                            20.0,
                            10.0,
                            false,
                            true,
                            i18n.t("Remove preset"),
                        )
                        .clicked()
                        {
                            delete_idx = Some(idx);
                        }
                    });
                }
            }
            if let Some(p) = apply_preset {
                app.apply_style_preset(ui.ctx(), &p);
            }
            if let Some(i) = delete_idx {
                app.config.style_presets.remove(i);
            }
        },
    );
}

fn draw_ai_cutout_section(app: &mut TokenToolApp, ui: &mut Ui, default_open: bool) {
    let i18n = app.i18n.clone();
    widgets::collapsible_section(
        ui,
        "sec_ai_cutout",
        i18n.t("AI Cutout & 3D Pop-Out"),
        default_open,
        |ui| {
            let full_w = ui.available_width();
            if ui
                .add_enabled(
                    !app.ai_bg_busy && app.portrait_image.is_some(),
                    egui::Button::new(
                        RichText::new(if app.ai_bg_busy {
                            i18n.t("Running Smart AI Cutout...")
                        } else {
                            i18n.t("1-Click Smart AI Cutout")
                        })
                        .size(11.5)
                        .strong()
                        .color(Color32::WHITE),
                    )
                    .min_size(Vec2::new(full_w, 26.0))
                    .fill(theme::ACCENT)
                    .stroke(Stroke::new(1.0_f32, theme::ACCENT_HOVER))
                    .corner_radius(theme::RADIUS),
                )
                .on_hover_text(i18n.t(
                    "Automatically segments character subject from background (uses local U2NetP ONNX when installed)",
                ))
                .clicked()
            {
                app.run_smart_ai_bg_remove(ui.ctx());
            }

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let half = (full_w - 6.0) * 0.5;
                if ui
                    .add_enabled(
                        app.portrait_image.is_some(),
                        egui::Button::new(
                            RichText::new(i18n.t("Auto 3D Pop-Out"))
                                .size(11.0)
                                .color(theme::TEXT),
                        )
                        .min_size(Vec2::new(half, 24.0))
                        .fill(theme::BG_CONTROL)
                        .stroke(Stroke::new(1.0_f32, theme::STROKE))
                        .corner_radius(theme::RADIUS),
                    )
                    .on_hover_text(i18n.t(
                        "Break head/helmet/weapon over the top ring border with 3D contact shadow",
                    ))
                    .clicked()
                {
                    app.run_auto_popout(ui.ctx());
                }
                if ui
                    .add_enabled(
                        app.portrait_image.is_some(),
                        egui::Button::new(
                            RichText::new(i18n.t("Quick Corner BG"))
                                .size(11.0)
                                .color(theme::TEXT),
                        )
                        .min_size(Vec2::new(half, 24.0))
                        .fill(theme::BG_CONTROL)
                        .stroke(Stroke::new(1.0_f32, theme::STROKE))
                        .corner_radius(theme::RADIUS),
                    )
                    .on_hover_text(i18n.t(
                        "Flood-fill background removal starting from portrait corners",
                    ))
                    .clicked()
                {
                    app.run_auto_corner_bg_remove(ui.ctx());
                }
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(i18n.t("Pop-Out:"))
                        .size(10.0)
                        .color(theme::TEXT_DIM),
                );
                ui.spacing_mut().item_spacing.x = 3.0;
                for &reg in tokentool_core::PopOutRegion::ALL {
                    if widgets::desktop_button(ui, i18n.t(reg.label()), app.popout_region == reg)
                        .clicked()
                    {
                        app.popout_region = reg;
                    }
                }
            });

            if app.portrait_masks.has_erase() {
                ui.add_space(4.0);
                if ui
                    .add_enabled(
                        app.portrait_image.is_some() && !app.ai_bg_busy,
                        egui::Button::new(
                            RichText::new(i18n.t("Refine Cutout from Strokes (GrabCut)"))
                                .size(10.5)
                                .color(theme::TEXT),
                        )
                        .min_size(Vec2::new(full_w, 23.0))
                        .fill(theme::BG_CONTROL)
                        .stroke(Stroke::new(1.0_f32, theme::ACCENT))
                        .corner_radius(theme::RADIUS),
                    )
                    .on_hover_text(i18n.t(
                        "Uses your Eraser and Restore strokes as Foreground/Background seeds to snap edges cleanly",
                    ))
                    .clicked()
                {
                    app.run_refine_cutout(ui.ctx());
                }
            }

                ui.horizontal(|ui| {
                    let mut center_pop = app.config.composition.center_popout_in_grid;
                    if ui
                        .checkbox(&mut center_pop, i18n.t("Center Pop-Out in Grid"))
                        .on_hover_text(i18n.t(
                            "Keep token ring centered in the VTT grid cell when pop-out art extends above/beside the frame",
                        ))
                        .changed()
                    {
                        app.push_undo_snapshot();
                        app.config.composition.center_popout_in_grid = center_pop;
                        app.preview_dirty = true;
                    }
                });
                ui.checkbox(
                    &mut app.ai_clean_white_pockets,
                    i18n.t("Clean White Pockets"),
                );

                ui.add_space(5.0);
                let mut sens = app.ai_bg_sensitivity * 100.0;
            if widgets::scrub_bar_f32(
                ui,
                "ai_sens",
                i18n.t("Sensitivity"),
                &mut sens,
                15.0..=85.0,
                "%",
                0,
            ) {
                app.ai_bg_sensitivity = (sens / 100.0).clamp(0.15, 0.85);
            }

            ui.add_space(5.0);
            ui.label(
                RichText::new(app.active_ai_backend_label())
                    .size(10.0)
                    .monospace()
                    .color(theme::TEXT_MUTED),
            );
            ui.add_space(3.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if ui
                    .add_enabled(
                        !app.ai_bg_busy,
                        egui::Button::new(
                            RichText::new(i18n.t("U2NetP (4.7MB)"))
                                .size(10.0)
                                .color(theme::TEXT),
                        )
                        .fill(theme::BG_CONTROL)
                        .stroke(Stroke::new(1.0_f32, theme::STROKE))
                        .corner_radius(theme::RADIUS_SM),
                    )
                    .on_hover_text(i18n.t(
                        "Download fast U2NetP neural ONNX model (~4.7 MB, cached locally)",
                    ))
                    .clicked()
                {
                    app.download_neural_model_async(ui.ctx(), "u2netp");
                }
                if ui
                    .add_enabled(
                        !app.ai_bg_busy,
                        egui::Button::new(
                            RichText::new(i18n.t("RMBG-1.4 HD"))
                                .size(10.0)
                                .color(theme::TEXT),
                        )
                        .fill(theme::BG_CONTROL)
                        .stroke(Stroke::new(1.0_f32, theme::STROKE))
                        .corner_radius(theme::RADIUS_SM),
                    )
                    .on_hover_text(i18n.t(
                        "Download studio-grade RMBG-1.4 neural ONNX model (~44 MB) — best for painted RPG scenes",
                    ))
                    .clicked()
                {
                    app.download_neural_model_async(ui.ctx(), "rmbg14");
                }
                ui.label(
                    RichText::new(i18n.t("Personal / non-commercial use"))
                        .size(9.0)
                        .italics()
                        .color(theme::TEXT_MUTED),
                );
                if ui
                    .add_enabled(
                        !app.ai_bg_busy && !app.dialog_in_flight,
                        egui::Button::new(
                            RichText::new(i18n.t("Load .onnx..."))
                                .size(10.0)
                                .color(theme::TEXT),
                        )
                        .fill(theme::BG_CONTROL)
                        .stroke(Stroke::new(1.0_f32, theme::STROKE))
                        .corner_radius(theme::RADIUS_SM),
                    )
                    .on_hover_text(i18n.t("Load any local .onnx segmentation model from disk"))
                    .clicked()
                {
                    app.load_local_onnx_model_async(ui.ctx());
                }
            });

            // Smart Frame focus buttons + mask clear controls
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(i18n.t("Focus:")).size(10.5).color(theme::TEXT_DIM));
                if widgets::desktop_button(ui, i18n.t("Head"), false).clicked() {
                    app.run_smart_auto_frame(ui.ctx(), SmartFrameFocus::PortraitHead);
                }
                if widgets::desktop_button(ui, i18n.t("Bust"), false).clicked() {
                    app.run_smart_auto_frame(ui.ctx(), SmartFrameFocus::UpperBody);
                }
                if widgets::desktop_button(ui, i18n.t("Full"), false).clicked() {
                    app.run_smart_auto_frame(ui.ctx(), SmartFrameFocus::FullSubject);
                }
            });

            if app.portrait_masks.has_erase() || app.portrait_masks.has_popout() {
                ui.add_space(5.0);
                ui.horizontal(|ui| {
                    if app.portrait_masks.has_popout()
                        && widgets::desktop_button(ui, i18n.t("Clear Pop-Out"), false).clicked()
                    {
                        app.push_undo_snapshot();
                        app.portrait_masks.popout_mask = None;
                        app.portrait_display_dirty = true;
                        app.preview_dirty = true;
                    }
                    if app.portrait_masks.has_erase()
                        && widgets::desktop_button(ui, i18n.t("Clear Cutout"), false).clicked()
                    {
                        app.push_undo_snapshot();
                        app.portrait_masks.erase_mask = None;
                        app.portrait_display_dirty = true;
                        app.preview_dirty = true;
                    }
                });
            }
        },
    );
}

fn draw_mood_presets_section(app: &mut TokenToolApp, ui: &mut Ui, default_open: bool) {
    let i18n = app.i18n.clone();
    widgets::collapsible_section(ui, "sec_mood_presets", i18n.t("Mood Presets"), default_open, |ui| {
        let gap = 4.0;
        let w = (ui.available_width() - gap * 2.0) / 3.0;
        for row in MoodPreset::ALL.chunks(3) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for &preset in row {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(i18n.t(preset.label()))
                                    .size(10.5)
                                    .color(theme::TEXT),
                            )
                            .min_size(Vec2::new(w, 23.0))
                            .fill(theme::BG_CONTROL)
                            .stroke(Stroke::new(1.0_f32, theme::STROKE))
                            .corner_radius(theme::RADIUS_SM),
                        )
                        .clicked()
                    {
                        app.apply_mood_preset(ui.ctx(), preset);
                    }
                }
            });
            ui.add_space(3.0);
        }
    });
}

fn draw_grading_section(app: &mut TokenToolApp, ui: &mut Ui, default_open: bool) {
    let i18n = app.i18n.clone();
    widgets::collapsible_section(
        ui,
        "sec_grading",
        i18n.t("Border HSL & Portrait Grading"),
        default_open,
        |ui| {
            // Border HSL
            ui.label(
                RichText::new(i18n.t("BORDER COLOR (HSL)"))
                    .size(9.5)
                    .strong()
                    .color(theme::TEXT_MUTED),
            );
            ui.add_space(3.0);
            let mut ov_changed = false;
            let mut tint = app.config.composition.overlay_tint;
            {
                ov_changed |= widgets::scrub_bar_f32(
                    ui,
                    "ov_hue",
                    i18n.t("Border Hue"),
                    &mut tint.hue_shift_deg,
                    -180.0..=180.0,
                    "°",
                    0,
                );
                ui.add_space(3.0);
                let mut sat = tint.saturation * 100.0;
                if widgets::scrub_bar_f32(
                    ui,
                    "ov_sat",
                    i18n.t("Border Sat"),
                    &mut sat,
                    -100.0..=100.0,
                    "%",
                    0,
                ) {
                    tint.saturation = (sat / 100.0).clamp(-1.0, 1.0);
                    ov_changed = true;
                }
                ui.add_space(3.0);
                let mut lum = tint.brightness * 100.0;
                if widgets::scrub_bar_f32(
                    ui,
                    "ov_lum",
                    i18n.t("Border Light"),
                    &mut lum,
                    -100.0..=100.0,
                    "%",
                    0,
                ) {
                    tint.brightness = (lum / 100.0).clamp(-1.0, 1.0);
                    ov_changed = true;
                }
            }
            if ov_changed {
                app.push_undo_coalesced("border_hsl");
                app.config.composition.overlay_tint = tint;
                app.overlay_tint_dirty = true;
                app.preview_dirty = true;
            }

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(i18n.t("PORTRAIT GRADING & FX"))
                        .size(9.5)
                        .strong()
                        .color(theme::TEXT_MUTED),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::desktop_button(ui, i18n.t("Reset"), false).clicked() {
                        app.push_undo_snapshot();
                        app.config.composition.portrait_effects = PortraitEffects::default();
                        app.portrait_display_dirty = true;
                        app.preview_dirty = true;
                    }
                });
            });
            ui.add_space(3.0);

            let mut tone_changed = false;
            let mut fx_changed = false;
            let mut fx = app.config.composition.portrait_effects;
            {
                ui.horizontal(|ui| {
                    tone_changed |= ui.checkbox(&mut fx.grayscale, i18n.t("Grayscale")).changed();
                    tone_changed |= ui.checkbox(&mut fx.invert, i18n.t("Invert")).changed();
                    ui.label(RichText::new(i18n.t("Tint")).size(10.5).color(theme::TEXT_DIM));
                    tone_changed |= rgba_swatch_picker(ui, &mut fx.tint_color);
                });
                ui.add_space(3.0);

                let mut br = fx.brightness * 100.0;
                if widgets::scrub_bar_f32(
                    ui,
                    "p_bright",
                    i18n.t("Brightness"),
                    &mut br,
                    -100.0..=100.0,
                    "%",
                    0,
                ) {
                    fx.brightness = (br / 100.0).clamp(-1.0, 1.0);
                    tone_changed = true;
                }
                ui.add_space(3.0);
                let mut ct = fx.contrast * 100.0;
                if widgets::scrub_bar_f32(
                    ui,
                    "p_contrast",
                    i18n.t("Contrast"),
                    &mut ct,
                    -100.0..=100.0,
                    "%",
                    0,
                ) {
                    fx.contrast = (ct / 100.0).clamp(-1.0, 1.0);
                    tone_changed = true;
                }
                ui.add_space(3.0);
                let mut ps = fx.saturation * 100.0;
                if widgets::scrub_bar_f32(
                    ui,
                    "p_sat",
                    i18n.t("Saturation"),
                    &mut ps,
                    -100.0..=100.0,
                    "%",
                    0,
                ) {
                    fx.saturation = (ps / 100.0).clamp(-1.0, 1.0);
                    tone_changed = true;
                }
                ui.add_space(3.0);
                tone_changed |= widgets::scrub_bar_f32(
                    ui,
                    "p_hue",
                    i18n.t("Hue Shift"),
                    &mut fx.hue_shift_deg,
                    -180.0..=180.0,
                    "°",
                    0,
                );

                ui.add_space(5.0);
                let mut op = fx.opacity * 100.0;
                if widgets::scrub_bar_f32(
                    ui,
                    "p_op",
                    i18n.t("Opacity"),
                    &mut op,
                    0.0..=100.0,
                    "%",
                    0,
                ) {
                    fx.opacity = (op / 100.0).clamp(0.0, 1.0);
                    fx_changed = true;
                }
                ui.add_space(3.0);
                fx_changed |= widgets::scrub_bar_f32(
                    ui,
                    "p_blur",
                    i18n.t("Gaussian Blur"),
                    &mut fx.blur_radius,
                    0.0..=63.0,
                    "px",
                    1,
                );
                ui.add_space(3.0);
                let mut gl = fx.glow_level * 100.0;
                if widgets::scrub_bar_f32(
                    ui,
                    "p_glow",
                    i18n.t("Glow"),
                    &mut gl,
                    0.0..=100.0,
                    "%",
                    0,
                ) {
                    fx.glow_level = (gl / 100.0).clamp(0.0, 1.0);
                    fx_changed = true;
                }
                ui.add_space(3.0);
                let mut sh = fx.outer_shadow_opacity * 100.0;
                if widgets::scrub_bar_f32(
                    ui,
                    "p_osh",
                    i18n.t("Outer Shadow"),
                    &mut sh,
                    0.0..=100.0,
                    "%",
                    0,
                ) {
                    fx.outer_shadow_opacity = (sh / 100.0).clamp(0.0, 1.0);
                    fx_changed = true;
                }
                if fx.outer_shadow_opacity > 0.01 {
                    ui.add_space(3.0);
                    fx_changed |= widgets::scrub_bar_f32(
                        ui,
                        "p_osh_b",
                        i18n.t("Shadow Blur"),
                        &mut fx.outer_shadow_blur,
                        0.0..=24.0,
                        "px",
                        0,
                    );
                }
            }
            if tone_changed || fx_changed {
                app.push_undo_coalesced("portrait_fx");
                app.config.composition.portrait_effects = fx;
                if tone_changed {
                    app.portrait_display_dirty = true;
                }
                app.preview_dirty = true;
            }
        },
    );
}

fn draw_background_section(app: &mut TokenToolApp, ui: &mut Ui, default_open: bool) {
    let i18n = app.i18n.clone();
    widgets::collapsible_section(
        ui,
        "sec_background",
        i18n.t("Background & Portrait Files"),
        default_open,
        |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(i18n.t("BG Fill Color"))
                        .size(11.0)
                        .color(theme::TEXT_DIM),
                );
                let mut bg_col = app.config.composition.background_color;
                if rgba_swatch_picker(ui, &mut bg_col) {
                    app.push_undo_coalesced("bg_color");
                    app.config.composition.background_color = bg_col;
                    app.preview_dirty = true;
                }
                if app.config.composition.background_color[3] > 0
                    && widgets::desktop_button(ui, i18n.t("Clear"), false).clicked()
                {
                    app.push_undo_snapshot();
                    app.config.composition.background_color = [0, 0, 0, 0];
                    app.preview_dirty = true;
                }
            });

            ui.add_space(5.0);
            ui.horizontal(|ui| {
                if widgets::icon_text_button(
                    ui,
                    &mut app.icons,
                    AppIcon::Image,
                    i18n.t("Load BG..."),
                    false,
                    false,
                    !app.dialog_in_flight,
                )
                .clicked()
                {
                    app.open_background_dialog_async(ui.ctx());
                }
                if app.background_image.is_some()
                    && widgets::desktop_button(ui, i18n.t("Remove BG"), false).clicked()
                {
                    app.push_undo_snapshot();
                    app.background_image = None;
                    app.background_tex = None;
                    app.active_layer = tokentool_core::ActiveLayer::Portrait;
                    app.preview_dirty = true;
                }
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if widgets::icon_text_button(
                    ui,
                    &mut app.icons,
                    AppIcon::Open,
                    i18n.t("Load Portrait..."),
                    false,
                    false,
                    !app.dialog_in_flight,
                )
                .clicked()
                {
                    app.open_portrait_dialog_async(ui.ctx());
                }
                if app.portrait_image.is_some()
                    && widgets::desktop_button(ui, i18n.t("Remove Portrait"), false).clicked()
                {
                    app.push_undo_snapshot();
                    app.portrait_image = None;
                    app.portrait_gen = app.portrait_gen.wrapping_add(1);
                    app.portrait_masks.clear_all();
                    app.portrait_tex = None;
                    app.raw_portrait_tex = None;
                    app.popout_tex = None;
                    app.preview_dirty = true;
                }
            });

            if app.background_image.is_some() {
                ui.add_space(4.0);
                let swap_label = if app.portrait_image.is_none() {
                    i18n.t("Use BG as Portrait")
                } else {
                    i18n.t("Swap BG ↔ Portrait")
                };
                if widgets::desktop_button(ui, swap_label, false).clicked() {
                    app.swap_background_and_portrait(ui.ctx());
                }
            }
        },
    );
}

fn draw_badges_swarm_section(app: &mut TokenToolApp, ui: &mut Ui, default_open: bool) {
    let i18n = app.i18n.clone();
    widgets::collapsible_section(
        ui,
        "sec_badges_swarm",
        i18n.t("Badges & Swarm Variants"),
        default_open || app.config.composition.badge.enabled,
        |ui| {
            let mut changed = false;
            let mut badge = app.config.composition.badge.clone();
            {
                changed |= ui
                    .checkbox(&mut badge.enabled, i18n.t("Show Number / Nameplate Badge"))
                    .changed();
                ui.add_enabled_ui(badge.enabled, |ui| {
                    ui.add_space(3.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(i18n.t("Text")).size(11.0).color(theme::TEXT_DIM));
                        changed |= ui
                            .add(egui::TextEdit::singleline(&mut badge.text).desired_width(76.0))
                            .changed();
                        egui::ComboBox::from_id_salt("badge_corner_combo")
                            .selected_text(i18n.t(badge.corner.label()))
                            .width(96.0)
                            .show_ui(ui, |ui| {
                                for &c in BadgeCorner::ALL {
                                    if ui
                                        .selectable_value(&mut badge.corner, c, i18n.t(c.label()))
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                }
                            });
                    });
                    ui.add_space(4.0);
                    let mut sz_pct = badge.size_ratio * 100.0;
                    if widgets::scrub_bar_f32(
                        ui,
                        "badge_sz",
                        i18n.t("Badge Size"),
                        &mut sz_pct,
                        14.0..=42.0,
                        "%",
                        0,
                    ) {
                        badge.size_ratio = (sz_pct / 100.0).clamp(0.14, 0.42);
                        changed = true;
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(i18n.t("Fill")).size(10.5).color(theme::TEXT_DIM));
                        changed |= rgba_swatch_picker(ui, &mut badge.bg_color);
                        ui.label(RichText::new(i18n.t("Text")).size(10.5).color(theme::TEXT_DIM));
                        changed |= rgba_swatch_picker(ui, &mut badge.text_color);
                        ui.label(RichText::new(i18n.t("Rim")).size(10.5).color(theme::TEXT_DIM));
                        changed |= rgba_swatch_picker(ui, &mut badge.outline_color);
                    });
                });
            }
            if changed {
                app.push_undo_coalesced("badge");
                app.config.composition.badge = badge;
                app.preview_dirty = true;
            }

            ui.add_space(8.0);
            ui.label(
                RichText::new(i18n.t("SWARM GENERATOR (1..N)"))
                    .size(9.5)
                    .strong()
                    .color(theme::TEXT_MUTED),
            );
            ui.add_space(3.0);
            let mut cnt = app.swarm_count as u32;
            if widgets::scrub_bar_u32(ui, "swarm_cnt", i18n.t("Variants"), &mut cnt, 2..=30, "") {
                app.swarm_count = cnt as usize;
            }
            ui.add_space(3.0);
            ui.horizontal(|ui| {
                ui.checkbox(&mut app.swarm_use_letters, i18n.t("A-Z Letters"));
                ui.checkbox(&mut app.swarm_cycle_tints, i18n.t("Cycle Faction Tints"));
            });
            ui.add_space(4.0);
            let full_w = ui.available_width();
            let swarm_btn = if crate::platform_rt::is_web() {
                if i18n.is_pt_br() {
                    format!("Baixar {} Variações (.zip)", app.swarm_count)
                } else {
                    format!("Download {} Swarm (.zip)", app.swarm_count)
                }
            } else if i18n.is_pt_br() {
                format!("Exportar {} Variações...", app.swarm_count)
            } else {
                format!("Export {} Swarm Variants...", app.swarm_count)
            };
            if ui
                .add_enabled(
                    !app.dialog_in_flight,
                    egui::Button::new(
                        RichText::new(swarm_btn)
                            .size(11.0)
                            .color(theme::TEXT_STRONG),
                    )
                    .min_size(Vec2::new(full_w, 24.0))
                    .fill(theme::BG_CONTROL)
                    .stroke(Stroke::new(1.0_f32, theme::STROKE))
                    .corner_radius(theme::RADIUS),
                )
                .clicked()
            {
                app.open_swarm_export_async(ui.ctx());
            }
        },
    );
}

pub fn rgba_swatch_picker(ui: &mut Ui, rgba: &mut [u8; 4]) -> bool {
    let mut c = Color32::from_rgba_unmultiplied(rgba[0], rgba[1], rgba[2], rgba[3]);
    let changed = egui::color_picker::color_edit_button_srgba(
        ui,
        &mut c,
        egui::color_picker::Alpha::OnlyBlend,
    )
    .changed();
    if changed {
        *rgba = [c.r(), c.g(), c.b(), c.a()];
    }
    changed
}
