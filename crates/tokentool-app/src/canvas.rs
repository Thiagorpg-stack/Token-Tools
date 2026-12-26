use crate::state::{CanvasTool, MaskInputMode, TokenToolApp};
use crate::theme;
use crate::widgets;
use egui::{
    Align2, Color32, FontId, Key, Mesh, Pos2, Rect, RichText, Sense, Stroke, StrokeKind,
    TextureHandle, Ui, Vec2,
};
use tokentool_core::compositor::compute_fit_size;
use tokentool_core::{
    canvas_offset_to_portrait_pixel, fill_mask_polygon_feathered, magic_wand_mask_ex,
    paint_mask_stroke_shaped, ActiveLayer, BrushShape, LayerTransform,
};

const RULER_SIZE: f32 = 18.0;
const TOOL_STRIP_W: f32 = 40.0;
const FOOTER_H: f32 = 26.0;

/// Render the central darkroom token viewport:
/// - Optional 40px left vertical monochrome tool strip (Pro Mode / Cutout & FX)
/// - Optional 18px top & left pixel rulers
/// - Checkered WYSIWYG artboard with `#00A8FF` crop-frame ticks & Hold-to-Compare original mode
/// - Explicit dual drop targets (Main Canvas = Portrait, Bottom Inset Strip = Background)
/// - 26px bottom status & zoom footer
pub fn draw_composite_canvas(app: &mut TokenToolApp, ui: &mut Ui) {
    let show_tool_strip = app.is_pro_tools_visible();
    let total_rect = ui.available_rect_before_wrap();

    // Split off the 26px bottom footer bar first
    let main_h = (total_rect.height() - FOOTER_H).max(120.0);
    let main_rect = Rect::from_min_size(total_rect.min, Vec2::new(total_rect.width(), main_h));
    let footer_rect = Rect::from_min_size(
        Pos2::new(total_rect.left(), main_rect.bottom()),
        Vec2::new(total_rect.width(), FOOTER_H),
    );

    // Optional 40px left monochrome tool strip
    let viewport_rect = if show_tool_strip {
        let strip_rect = Rect::from_min_size(main_rect.min, Vec2::new(TOOL_STRIP_W, main_rect.height()));
        draw_left_tool_strip(app, ui, strip_rect);
        Rect::from_min_max(
            Pos2::new(strip_rect.right(), main_rect.top()),
            main_rect.max,
        )
    } else {
        main_rect
    };

    // Optional 18px top & left pixel rulers
    let show_rulers = app.config.show_rulers;
    let canvas_rect = if show_rulers {
        Rect::from_min_max(
            Pos2::new(viewport_rect.left() + RULER_SIZE, viewport_rect.top() + RULER_SIZE),
            viewport_rect.max,
        )
    } else {
        viewport_rect
    };

    // Allocate interactive canvas area
    let mut canvas_ui = ui.new_child(egui::UiBuilder::new().max_rect(canvas_rect));
    let (rect, response) =
        canvas_ui.allocate_exact_size(canvas_rect.size(), Sense::click_and_drag());
    app.last_viewport_px = rect.size();
    let vz = app.effective_view_zoom(rect.size());
    app.last_canvas_size = (
        (rect.width() / vz).round().max(64.0) as u32,
        (rect.height() / vz).round().max(64.0) as u32,
    );

    let painter = ui.painter_at(rect);

    // 1. Darkroom viewport fill + subtle checkerboard well
    painter.rect_filled(rect, 0.0, theme::BG_VIEWPORT);

    let checker = app.ensure_checker_texture(ui.ctx());
    let uv = Rect::from_min_max(
        Pos2::ZERO,
        Pos2::new(rect.width() / 16.0, rect.height() / 16.0),
    );
    painter.image(
        checker.id(),
        rect,
        uv,
        Color32::from_rgba_unmultiplied(255, 255, 255, 195),
    );

    // 2. Background solid color fill
    let [br, bg, bb, ba] = app.config.composition.background_color;
    if ba > 0 && !app.compare_original {
        painter.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(br, bg, bb, ba));
    }

    let center = rect.center() + app.view_pan;

    // Compute overlay bounds for guides and ticks (scaled by viewport zoom `vz`)
    let overlay_rect = app.current_overlay.as_ref().map(|ov| {
        let (fit_w, fit_h) = compute_fit_size(
            ov.native_width,
            ov.native_height,
            app.config.composition.overlay_width,
            app.config.composition.overlay_height,
            app.config.composition.overlay_aspect_locked,
        );
        Rect::from_center_size(center, Vec2::new(fit_w as f32 * vz, fit_h as f32 * vz))
    });

    if app.compare_original {
        // Hold/Toggle Compare Original: show raw unmasked portrait cleanly
        if let Some(ref raw_tex) = app.raw_portrait_tex {
            paint_transformed_texture(
                &painter,
                raw_tex,
                center,
                &app.config.composition.portrait_transform,
                1.0,
                vz,
            );
        }
        let pill = Rect::from_min_size(Pos2::new(rect.left() + 12.0, rect.top() + 10.0), Vec2::new(112.0, 20.0));
        painter.rect(
            pill,
            theme::RADIUS_SM,
            theme::BG_HEADER,
            Stroke::new(1.0_f32, theme::ACCENT),
            StrokeKind::Inside,
        );
        painter.text(
            pill.center(),
            Align2::CENTER_CENTER,
            app.i18n.t("ORIGINAL (RAW)"),
            FontId::monospace(10.0),
            theme::ICON_ACTIVE,
        );
    } else {
        // 3. Draw Background Image layer
        if let Some(ref bg_tex) = app.background_tex {
            paint_transformed_texture(
                &painter,
                bg_tex,
                center,
                &app.config.composition.background_transform,
                1.0,
                vz,
            );
        }

        let draw_overlay_layer = |app: &TokenToolApp| {
            if let (Some(ref ov_tex), Some(ov_rect)) = (&app.overlay_tex, overlay_rect) {
                let alpha = (app.config.composition.overlay_opacity.clamp(0.0, 1.0) * 255.0) as u8;
                painter.image(
                    ov_tex.id(),
                    ov_rect,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::from_rgba_unmultiplied(255, 255, 255, alpha),
                );
            }
        };

        let draw_portrait_layer = |app: &TokenToolApp| {
            if let Some(ref port_tex) = app.portrait_tex {
                paint_transformed_texture(
                    &painter,
                    port_tex,
                    center,
                    &app.config.composition.portrait_transform,
                    app.config.composition.portrait_effects.opacity,
                    vz,
                );
            }
        };

        // 4. Respect "Send to Back" (overlay_use_as_base) Z-order
        if app.config.composition.overlay_use_as_base {
            draw_overlay_layer(app);
            draw_portrait_layer(app);
        } else {
            draw_portrait_layer(app);
            draw_overlay_layer(app);
        }

        // 4b. Live Pop-Out ("3D Frame Break") layer rendered ON TOP of overlay!
        if let Some(ref pop_tex) = app.popout_tex {
            paint_transformed_texture(
                &painter,
                pop_tex,
                center,
                &app.config.composition.portrait_transform,
                app.config.composition.portrait_effects.opacity,
                vz,
            );
        }
    }

    // 5. Crisp #00A8FF crop-frame corner ticks, unclipped export bounds, & subtle artboard caption
    if let Some(ov_rect) = overlay_rect {
        if !app.config.composition.clip_portrait && !app.compare_original {
            let (ew, eh) = app.unclipped_export_canvas_size();
            let exp_rect =
                Rect::from_center_size(center, Vec2::new(ew as f32 * vz, eh as f32 * vz));
            draw_dashed_rect(
                &painter,
                exp_rect,
                Stroke::new(1.1_f32, Color32::from_rgba_unmultiplied(0xF5, 0xA6, 0x23, 185)),
                7.0,
                5.0,
            );
            let exp_label = format!("{}  ({ew}x{eh} px)", app.i18n.t("Export Area"));
            painter.text(
                Pos2::new(exp_rect.left() + 4.0, (exp_rect.top() - 4.0).max(rect.top() + 14.0)),
                Align2::LEFT_BOTTOM,
                exp_label,
                FontId::monospace(9.5),
                Color32::from_rgba_unmultiplied(0xF5, 0xB8, 0x4C, 215),
            );

            // Prominent top-left pill badge so the user never forgets Clip Portrait is off
            let badge_txt = app.i18n.t("POP-OUT / UNCLIPPED");
            let pill_w = (badge_txt.len() as f32 * 6.5 + 18.0).clamp(124.0, 210.0);
            let pill = Rect::from_min_size(
                Pos2::new(rect.left() + 12.0, rect.top() + 10.0),
                Vec2::new(pill_w, 20.0),
            );
            painter.rect(
                pill,
                theme::RADIUS_SM,
                Color32::from_rgba_unmultiplied(0x3B, 0x28, 0x0C, 220),
                Stroke::new(1.0_f32, Color32::from_rgb(0xF5, 0xA6, 0x23)),
                StrokeKind::Inside,
            );
            painter.text(
                pill.center(),
                Align2::CENTER_CENTER,
                badge_txt,
                FontId::monospace(10.0),
                Color32::from_rgb(0xFF, 0xD2, 0x7A),
            );
        }

        painter.rect_stroke(
            ov_rect,
            0.0,
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0x00, 0xA8, 0xFF, 90)),
            StrokeKind::Outside,
        );
        draw_crop_ticks(&painter, ov_rect, theme::OVERLAY_GUIDE);

        let caption = format!(
            "{}  •  {}x{} px  ({:.0}%)",
            app.portrait_display_name,
            app.config.composition.overlay_width,
            app.config.composition.overlay_height,
            vz * 100.0
        );
        let cap_pos = Pos2::new(ov_rect.left(), (ov_rect.top() - 10.0).max(rect.top() + 10.0));
        painter.text(
            cap_pos,
            Align2::LEFT_BOTTOM,
            caption,
            FontId::monospace(10.0),
            theme::TEXT_DIM,
        );
    }

    // Paint pixel rulers (18px top & left)
    if show_rulers {
        draw_pixel_rulers(ui, viewport_rect, canvas_rect, center, vz);
    }

    // 6. Explicit dual Drag-and-Drop zones (Main Canvas = Portrait, Bottom 68px Inset Strip = Background)
    let (hovered_files, dropped_files, pointer_pos, shift_down) = ui.ctx().input(|i| {
        (
            i.raw.hovered_files.clone(),
            i.raw.dropped_files.clone(),
            i.pointer.hover_pos(),
            i.modifiers.shift,
        )
    });

    let bg_strip_h = 68.0_f32.min(rect.height() * 0.25);
    let bg_strip = Rect::from_min_max(
        Pos2::new(rect.left() + 14.0, rect.bottom() - bg_strip_h - 10.0),
        Pos2::new(rect.right() - 14.0, rect.bottom() - 10.0),
    );
    let main_drop = Rect::from_min_max(
        Pos2::new(rect.left() + 14.0, rect.top() + 14.0),
        Pos2::new(rect.right() - 14.0, bg_strip.top() - 8.0),
    );

    if !hovered_files.is_empty() {
        let in_bg = pointer_pos.map(|p| bg_strip.contains(p)).unwrap_or(false);

        painter.rect_filled(rect, 0.0, Color32::from_black_alpha(150));

        // Portrait main drop card
        let port_fill = if !in_bg {
            Color32::from_rgba_unmultiplied(0x1D, 0x31, 0x4F, 185)
        } else {
            Color32::from_rgba_unmultiplied(0x21, 0x21, 0x21, 175)
        };
        let port_stroke = if !in_bg {
            Stroke::new(2.0_f32, theme::ACCENT)
        } else {
            Stroke::new(1.0_f32, theme::STROKE)
        };
        painter.rect(main_drop, theme::RADIUS, port_fill, port_stroke, StrokeKind::Inside);
        painter.text(
            main_drop.center(),
            Align2::CENTER_CENTER,
            app.i18n.t("Drop Image or PDF here as PORTRAIT"),
            FontId::proportional(15.0),
            if !in_bg { theme::ICON_ACTIVE } else { theme::TEXT_DIM },
        );

        // Background bottom inset strip
        let bg_fill = if in_bg {
            Color32::from_rgba_unmultiplied(0x1D, 0x31, 0x4F, 210)
        } else {
            Color32::from_rgba_unmultiplied(0x21, 0x21, 0x21, 185)
        };
        let bg_stroke = if in_bg {
            Stroke::new(2.0_f32, theme::OVERLAY_GUIDE)
        } else {
            Stroke::new(1.0_f32, theme::STROKE)
        };
        painter.rect(bg_strip, theme::RADIUS, bg_fill, bg_stroke, StrokeKind::Inside);
        painter.text(
            bg_strip.center(),
            Align2::CENTER_CENTER,
            app.i18n.t("Or drop here to set BACKGROUND LAYER"),
            FontId::proportional(12.5),
            if in_bg { theme::ICON_ACTIVE } else { theme::TEXT },
        );
    }

    if !dropped_files.is_empty() {
        let target = pointer_pos.map(|p| {
            if bg_strip.contains(p) {
                ActiveLayer::Background
            } else {
                ActiveLayer::Portrait
            }
        });
        for file in dropped_files {
            if let Some(path) = file.path {
                app.load_file_into_layer(ui.ctx(), &path, target);
            } else if let Some(bytes) = file.bytes {
                app.load_bytes_into_layer(ui.ctx(), &file.name, &bytes, target);
            }
        }
    }

    // 7a. Viewport Panning: Right-click drag (or Middle-click drag) pans the canvas in any tool
    let is_panning = response.dragged_by(egui::PointerButton::Secondary)
        || response.dragged_by(egui::PointerButton::Middle);
    if is_panning {
        let delta = response.drag_delta();
        if delta != Vec2::ZERO {
            let max_pan_x = (rect.width() * 0.75 + 600.0 * vz).max(400.0);
            let max_pan_y = (rect.height() * 0.75 + 600.0 * vz).max(400.0);
            app.view_pan.x = (app.view_pan.x + delta.x).clamp(-max_pan_x, max_pan_x);
            app.view_pan.y = (app.view_pan.y + delta.y).clamp(-max_pan_y, max_pan_y);
        }
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    }

    // 7b. Interactive Tool Handling (Move / Brushes / Lasso / Magic Wand)
    // Blocked while Compare Original or viewport panning is active.
    let active_tool = if show_tool_strip {
        app.active_tool
    } else {
        CanvasTool::Move
    };
    if !app.compare_original && !is_panning {
    match active_tool {
        CanvasTool::Move => {
            if response.drag_started_by(egui::PointerButton::Primary) {
                app.push_undo_snapshot();
            }
            if response.dragged_by(egui::PointerButton::Primary) {
                let delta = response.drag_delta();
                if delta != Vec2::ZERO {
                    app.active_transform_mut()
                        .nudge(delta.x as f64 / vz as f64, delta.y as f64 / vz as f64);
                    app.preview_dirty = true;
                }
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            } else if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            }
        }
        tool @ (CanvasTool::PopOutBrush
        | CanvasTool::ClipBrush
        | CanvasTool::EraserBrush
        | CanvasTool::RestoreBrush) => {
            let tool_color = match tool {
                CanvasTool::PopOutBrush => Color32::from_rgb(70, 235, 110),
                CanvasTool::ClipBrush => Color32::from_rgb(240, 175, 50),
                CanvasTool::EraserBrush => Color32::from_rgb(235, 75, 75),
                CanvasTool::RestoreBrush => Color32::from_rgb(75, 180, 250),
                _ => Color32::WHITE,
            };

            match app.mask_input_mode {
                MaskInputMode::Brush => {
                    if let Some(pos) = pointer_pos {
                        if rect.contains(pos) {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                            draw_brush_cursor(
                                &painter,
                                pos,
                                app.brush_radius * vz,
                                app.brush_hardness,
                                app.brush_shape,
                                app.config.composition.portrait_transform.rotation_deg as f32,
                                tool_color,
                            );
                        }
                    }

                    // Immediate paint on primary press (fixes missed initial tap / jumpy drag start!)
                    let primary_down = ui.ctx().input(|i| i.pointer.primary_down());
                    let pressed = (response.is_pointer_button_down_on() && primary_down)
                        || response.dragged_by(egui::PointerButton::Primary)
                        || response.clicked_by(egui::PointerButton::Primary);
                    if pressed {
                        if let (Some(pos), Some((pw, ph))) = (
                            pointer_pos,
                            app.portrait_image.as_ref().map(|i| i.dimensions()),
                        ) {
                            let tf = app.config.composition.portrait_transform;
                            if let Some(pt) = canvas_offset_to_portrait_pixel(
                                (pos.x - center.x) as f64 / vz as f64,
                                (pos.y - center.y) as f64 / vz as f64,
                                pw,
                                ph,
                                &tf,
                            ) {
                                let in_bounds = pt.0 >= -app.brush_radius
                                    && pt.1 >= -app.brush_radius
                                    && pt.0 < pw as f32 + app.brush_radius
                                    && pt.1 < ph as f32 + app.brush_radius;
                                if !in_bounds {
                                    app.last_brush_pt = None;
                                } else {
                                if !app.stroke_undo_pushed {
                                    app.push_undo_snapshot();
                                    app.stroke_undo_pushed = true;
                                }
                                let prev = app.last_brush_pt.unwrap_or(pt);
                                let portrait_radius =
                                    (app.brush_radius as f64 / tf.scale.max(0.02)) as f32;
                                let hardness = app.brush_hardness;
                                let shape = app.brush_shape;
                                match tool {
                                    CanvasTool::PopOutBrush => {
                                        let m = app.portrait_masks.ensure_popout_mask(pw, ph);
                                        paint_mask_stroke_shaped(
                                            m,
                                            prev,
                                            pt,
                                            portrait_radius,
                                            hardness,
                                            255,
                                            shape,
                                        );
                                        app.mark_popout_mask_dirty();
                                    }
                                    CanvasTool::ClipBrush => {
                                        let m = app.portrait_masks.ensure_popout_mask(pw, ph);
                                        paint_mask_stroke_shaped(
                                            m,
                                            prev,
                                            pt,
                                            portrait_radius,
                                            hardness,
                                            0,
                                            shape,
                                        );
                                        app.mark_popout_mask_dirty();
                                    }
                                    CanvasTool::EraserBrush => {
                                        let m = app.portrait_masks.ensure_erase_mask(pw, ph);
                                        paint_mask_stroke_shaped(
                                            m,
                                            prev,
                                            pt,
                                            portrait_radius,
                                            hardness,
                                            255,
                                            shape,
                                        );
                                        app.mark_erase_mask_dirty();
                                    }
                                    CanvasTool::RestoreBrush => {
                                        let m = app.portrait_masks.ensure_erase_mask(pw, ph);
                                        paint_mask_stroke_shaped(
                                            m,
                                            prev,
                                            pt,
                                            portrait_radius,
                                            hardness,
                                            0,
                                            shape,
                                        );
                                        app.mark_erase_mask_dirty();
                                    }
                                    _ => {}
                                }
                                app.last_brush_pt = Some(pt);
                                app.portrait_display_dirty = true;
                                app.preview_dirty = true;
                                }
                            }
                        }
                    } else {
                        app.last_brush_pt = None;
                        app.stroke_undo_pushed = false;
                    }
                }
                MaskInputMode::PolygonLasso => {
                    if response.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                    }
                    if response.clicked_by(egui::PointerButton::Primary) {
                        if let (Some(pos), Some((pw, ph))) = (
                            pointer_pos,
                            app.portrait_image.as_ref().map(|i| i.dimensions()),
                        ) {
                            let tf = app.config.composition.portrait_transform;
                            if let Some(pt) = canvas_offset_to_portrait_pixel(
                                (pos.x - center.x) as f64 / vz as f64,
                                (pos.y - center.y) as f64 / vz as f64,
                                pw,
                                ph,
                                &tf,
                            ) {
                                app.lasso_points.push(pt);
                            }
                        }
                    }
                    let commit_lasso = response.secondary_clicked()
                        || (!ui.ctx().wants_keyboard_input()
                            && ui.ctx().input(|i| i.key_pressed(Key::Enter)));
                    if commit_lasso && app.lasso_points.len() >= 3 {
                        apply_mask_polygon_for_tool(app, ui.ctx(), tool);
                    }
                    if !ui.ctx().wants_keyboard_input()
                        && ui.ctx().input(|i| i.key_pressed(Key::Escape))
                    {
                        app.lasso_points.clear();
                    }
                    draw_lasso_overlay(
                        app,
                        &painter,
                        rect,
                        center,
                        vz,
                        pointer_pos,
                        tool_color,
                        true,
                    );
                }
                MaskInputMode::FreehandLasso => {
                    if response.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                    }
                    let primary_down = ui.ctx().input(|i| i.pointer.primary_down());
                    let drawing = (response.is_pointer_button_down_on() && primary_down)
                        || response.dragged_by(egui::PointerButton::Primary);
                    if drawing {
                        if let (Some(pos), Some((pw, ph))) = (
                            pointer_pos,
                            app.portrait_image.as_ref().map(|i| i.dimensions()),
                        ) {
                            let tf = app.config.composition.portrait_transform;
                            if let Some(pt) = canvas_offset_to_portrait_pixel(
                                (pos.x - center.x) as f64 / vz as f64,
                                (pos.y - center.y) as f64 / vz as f64,
                                pw,
                                ph,
                                &tf,
                            ) {
                                let far_enough = app
                                    .lasso_points
                                    .last()
                                    .map(|&(lx, ly)| {
                                        let dx = pt.0 - lx;
                                        let dy = pt.1 - ly;
                                        dx * dx + dy * dy >= 9.0
                                    })
                                    .unwrap_or(true);
                                if far_enough {
                                    app.lasso_points.push(pt);
                                }
                            }
                        }
                    } else if app.lasso_points.len() >= 3 {
                        apply_mask_polygon_for_tool(app, ui.ctx(), tool);
                    } else if !app.lasso_points.is_empty() && !primary_down {
                        app.lasso_points.clear();
                    }
                    draw_lasso_overlay(
                        app,
                        &painter,
                        rect,
                        center,
                        vz,
                        None,
                        tool_color,
                        false,
                    );
                }
            }
        }
        CanvasTool::PopOutLasso => {
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            }
            let send_behind = app.popout_lasso_send_behind || shift_down;
            let lasso_col = if send_behind {
                Color32::from_rgb(240, 175, 50)
            } else {
                Color32::from_rgb(70, 240, 120)
            };
            if response.clicked_by(egui::PointerButton::Primary) {
                if let (Some(pos), Some((pw, ph))) = (
                    pointer_pos,
                    app.portrait_image.as_ref().map(|i| i.dimensions()),
                ) {
                    let tf = app.config.composition.portrait_transform;
                    if let Some(pt) = canvas_offset_to_portrait_pixel(
                        (pos.x - center.x) as f64 / vz as f64,
                        (pos.y - center.y) as f64 / vz as f64,
                        pw,
                        ph,
                        &tf,
                    ) {
                        app.lasso_points.push(pt);
                    }
                }
            }
            let commit_lasso = response.secondary_clicked()
                || (!ui.ctx().wants_keyboard_input()
                    && ui.ctx().input(|i| i.key_pressed(Key::Enter)));
            if commit_lasso && app.lasso_points.len() >= 3 {
                let effective_tool = if send_behind {
                    CanvasTool::ClipBrush
                } else {
                    CanvasTool::PopOutBrush
                };
                apply_mask_polygon_for_tool(app, ui.ctx(), effective_tool);
            }
            if !ui.ctx().wants_keyboard_input() && ui.ctx().input(|i| i.key_pressed(Key::Escape)) {
                app.lasso_points.clear();
            }
            draw_lasso_overlay(
                app,
                &painter,
                rect,
                center,
                vz,
                pointer_pos,
                lasso_col,
                true,
            );
        }
        CanvasTool::MagicWand => {
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            }
            let wand_fence_col = Color32::from_rgb(0x00, 0xC8, 0xFF);

            if app.wand_lasso_mode && app.wand_clip_polygon.is_empty() {
                // Step 1 of Lasso-Restricted Wand: draw protective fence polygon
                if response.clicked_by(egui::PointerButton::Primary) {
                    if let (Some(pos), Some((pw, ph))) = (
                        pointer_pos,
                        app.portrait_image.as_ref().map(|i| i.dimensions()),
                    ) {
                        let tf = app.config.composition.portrait_transform;
                        if let Some(pt) = canvas_offset_to_portrait_pixel(
                            (pos.x - center.x) as f64 / vz as f64,
                            (pos.y - center.y) as f64 / vz as f64,
                            pw,
                            ph,
                            &tf,
                        ) {
                            app.lasso_points.push(pt);
                        }
                    }
                }
                let lock_fence = response.secondary_clicked()
                    || (!ui.ctx().wants_keyboard_input()
                        && ui.ctx().input(|i| i.key_pressed(Key::Enter)));
                if lock_fence && app.lasso_points.len() >= 3 {
                    app.wand_clip_polygon = std::mem::take(&mut app.lasso_points);
                    app.set_status(
                        ui.ctx(),
                        "Wand Lasso region locked — click inside to erase/restore (Esc to clear)",
                    );
                }
                if !ui.ctx().wants_keyboard_input()
                    && ui.ctx().input(|i| i.key_pressed(Key::Escape))
                {
                    app.lasso_points.clear();
                }
                draw_lasso_overlay(
                    app,
                    &painter,
                    rect,
                    center,
                    vz,
                    pointer_pos,
                    wand_fence_col,
                    true,
                );
            } else {
                // Draw locked cyan fence if present
                if app.wand_clip_polygon.len() >= 3 {
                    if let Some((pw, ph)) = app.portrait_image.as_ref().map(|i| i.dimensions()) {
                        let tf = app.config.composition.portrait_transform;
                        let screen_pts: Vec<Pos2> = app
                            .wand_clip_polygon
                            .iter()
                            .map(|&(px, py)| {
                                portrait_pixel_to_canvas_pos(px, py, pw, ph, &tf, center, vz)
                            })
                            .collect();
                        let stroke = Stroke::new(1.8_f32, wand_fence_col);
                        for i in 0..screen_pts.len() {
                            let a = screen_pts[i];
                            let b = screen_pts[(i + 1) % screen_pts.len()];
                            painter.line_segment([a, b], stroke);
                        }
                    }
                    if !ui.ctx().wants_keyboard_input()
                        && ui.ctx().input(|i| i.key_pressed(Key::Escape))
                    {
                        app.wand_clip_polygon.clear();
                        app.set_status(ui.ctx(), "Cleared Magic Wand Lasso fence");
                    }
                }

                if response.clicked_by(egui::PointerButton::Primary) {
                    if let (Some(pos), Some(port)) = (pointer_pos, app.portrait_image.clone()) {
                        let (pw, ph) = port.dimensions();
                        let tf = app.config.composition.portrait_transform;
                        if let Some((px, py)) = canvas_offset_to_portrait_pixel(
                            (pos.x - center.x) as f64 / vz as f64,
                            (pos.y - center.y) as f64 / vz as f64,
                            pw,
                            ph,
                            &tf,
                        ) {
                            if px >= 0.0 && py >= 0.0 && px < pw as f32 && py < ph as f32 {
                                app.push_undo_snapshot();
                                let erase = !shift_down;
                                let tol = app.wand_tolerance;
                                let contig = app.wand_contiguous;
                                let feather = app.wand_feather;
                                let edge_aware = app.wand_edge_aware;
                                let clip_poly = if app.wand_clip_polygon.len() >= 3 {
                                    Some(app.wand_clip_polygon.as_slice())
                                } else {
                                    None
                                };
                                let m = app.portrait_masks.ensure_erase_mask(pw, ph);
                                magic_wand_mask_ex(
                                    &port,
                                    m,
                                    px as u32,
                                    py as u32,
                                    tol,
                                    contig,
                                    erase,
                                    feather,
                                    edge_aware,
                                    clip_poly,
                                );
                                app.mark_erase_mask_dirty();
                                app.portrait_display_dirty = true;
                                app.preview_dirty = true;
                                app.set_status(
                                    ui.ctx(),
                                    if erase {
                                        "Magic Wand erased region (Shift+Click restores)"
                                    } else {
                                        "Magic Wand restored region"
                                    },
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    } // !app.compare_original

    // Clicking or dragging on the canvas must SURRENDER focus from any active TextEdit
    // (NOT call `response.request_focus()`! Giving the canvas egui focus makes
    // `ctx.wants_keyboard_input()` return `true`, which activates eframe-web's hidden
    // `<input>` text agent and blocks 1-7 tool hotkeys, Ctrl+Z, [, ], and arrow nudging!)
    if response.clicked() || response.drag_started() || response.is_pointer_button_down_on() {
        if let Some(focused) = ui.ctx().memory(|m| m.focused()) {
            ui.ctx().memory_mut(|m| m.surrender_focus(focused));
        }
    }

    // 8. Scroll wheel: Ctrl+Scroll / Pinch = Viewport Zoom (frame + portrait together),
    //    Scroll = Layer Zoom, Shift+Scroll = Rotate, Alt+Scroll = Brush Size
    if response.hovered() {
        let (scroll, zoom_delta, mods) = ui
            .ctx()
            .input(|i| (i.raw_scroll_delta, i.zoom_delta(), i.modifiers));
        // egui 0.31 already turns Ctrl+Scroll & pinch into `zoom_delta()`; never apply BOTH in the same frame!
        if (zoom_delta - 1.0).abs() > 0.001 {
            app.step_view_zoom(zoom_delta.clamp(0.75, 1.35));
        } else if scroll != Vec2::ZERO {
            if active_tool.is_brush() && mods.alt {
                app.brush_radius = (app.brush_radius + scroll.y * 0.15).clamp(4.0, 140.0);
            } else if mods.ctrl || mods.command {
                if scroll.y.abs() > 0.0 {
                    let factor = 1.0025_f32.powf(scroll.y).clamp(0.75, 1.35);
                    app.step_view_zoom(factor);
                }
            } else if !app.compare_original && mods.shift {
                let d = if scroll.y.abs() > 0.0 {
                    scroll.y as f64
                } else {
                    scroll.x as f64
                };
                app.push_undo_coalesced("wheel_rotate");
                app.active_transform_mut().apply_scroll_rotate(d, false);
                app.preview_dirty = true;
            } else if !app.compare_original && scroll.y.abs() > 0.0 {
                app.push_undo_coalesced("wheel_zoom");
                app.active_transform_mut()
                    .apply_scroll_zoom(scroll.y as f64, false);
                app.preview_dirty = true;
            }
        }
    }

    // 9. 8-direction 1px keyboard nudging (suppressed when modals or Ctrl/Alt/Cmd are active)
    let modal_open = app.show_credits || app.show_reset_confirm || app.show_export_hub;
    if !app.compare_original && !modal_open && !ui.ctx().wants_keyboard_input() {
        let (dx, dy) = ui.ctx().input(|i| {
            let mut dx = 0.0;
            let mut dy = 0.0;
            let plain = !i.modifiers.ctrl && !i.modifiers.alt && !i.modifiers.command;
            if !plain {
                return (0.0, 0.0);
            }
            if i.key_pressed(Key::ArrowLeft) {
                dx -= 1.0;
            }
            if i.key_pressed(Key::ArrowRight) {
                dx += 1.0;
            }
            if i.key_pressed(Key::ArrowUp) {
                dy -= 1.0;
            }
            if i.key_pressed(Key::ArrowDown) {
                dy += 1.0;
            }
            if i.key_pressed(Key::Home) {
                dx -= 1.0;
                dy -= 1.0;
            }
            if i.key_pressed(Key::End) {
                dx -= 1.0;
                dy += 1.0;
            }
            if i.key_pressed(Key::PageUp) {
                dx += 1.0;
                dy -= 1.0;
            }
            if i.key_pressed(Key::PageDown) {
                dx += 1.0;
                dy += 1.0;
            }
            (dx, dy)
        });
        if dx != 0.0 || dy != 0.0 {
            app.push_undo_coalesced("nudge_keys");
            app.active_transform_mut().nudge(dx, dy);
            app.preview_dirty = true;
        }
    }

    // 10. Bottom 26px Viewport Status & Zoom Footer
    draw_viewport_footer(app, ui, footer_rect, active_tool, vz);
}

fn draw_left_tool_strip(app: &mut TokenToolApp, ui: &mut Ui, strip_rect: Rect) {
    let painter = ui.painter();
    painter.rect_filled(strip_rect, 0.0, theme::BG_PANEL);
    painter.line_segment(
        [
            Pos2::new(strip_rect.right(), strip_rect.top()),
            Pos2::new(strip_rect.right(), strip_rect.bottom()),
        ],
        Stroke::new(1.0_f32, theme::DIVIDER),
    );

    let mut strip_ui = ui.new_child(egui::UiBuilder::new().max_rect(strip_rect));
    strip_ui.vertical_centered(|ui| {
        ui.add_space(6.0);
        ui.spacing_mut().item_spacing.y = 3.0;
        for (idx, &tool) in CanvasTool::ALL.iter().enumerate() {
            if idx == 1 || idx == 4 {
                // Subtle hairline grouping: Move | Pop-Out/Clip/Lasso | Wand/Erase/Restore
                let (sep_r, _) = ui.allocate_exact_size(Vec2::new(24.0, 6.0), Sense::hover());
                ui.painter().line_segment(
                    [
                        Pos2::new(sep_r.left(), sep_r.center().y),
                        Pos2::new(sep_r.right(), sep_r.center().y),
                    ],
                    Stroke::new(1.0_f32, theme::DIVIDER),
                );
            }
            if widgets::tool_strip_button(
                ui,
                &mut app.icons,
                tool.icon(),
                app.active_tool == tool,
                app.i18n.t(tool.tooltip()),
            )
            .clicked()
            {
                if app.active_tool != tool {
                    app.lasso_points.clear();
                    app.wand_clip_polygon.clear();
                }
                app.active_tool = tool;
                if let Some(focused) = ui.ctx().memory(|m| m.focused()) {
                    ui.ctx().memory_mut(|m| m.surrender_focus(focused));
                }
            }
        }
    });
}

fn draw_pixel_rulers(ui: &mut Ui, viewport_rect: Rect, canvas_rect: Rect, center: Pos2, vz: f32) {
    let p = ui.painter();
    let top_rect = Rect::from_min_max(
        Pos2::new(canvas_rect.left(), viewport_rect.top()),
        Pos2::new(viewport_rect.right(), canvas_rect.top()),
    );
    let left_rect = Rect::from_min_max(
        Pos2::new(viewport_rect.left(), canvas_rect.top()),
        Pos2::new(canvas_rect.left(), viewport_rect.bottom()),
    );
    let corner_rect = Rect::from_min_max(viewport_rect.min, canvas_rect.min);

    p.rect_filled(top_rect, 0.0, theme::BG_RULER);
    p.rect_filled(left_rect, 0.0, theme::BG_RULER);
    p.rect_filled(corner_rect, 0.0, theme::BG_HEADER);
    p.line_segment(
        [
            Pos2::new(viewport_rect.left(), canvas_rect.top()),
            Pos2::new(viewport_rect.right(), canvas_rect.top()),
        ],
        Stroke::new(1.0_f32, theme::DIVIDER),
    );
    p.line_segment(
        [
            Pos2::new(canvas_rect.left(), viewport_rect.top()),
            Pos2::new(canvas_rect.left(), viewport_rect.bottom()),
        ],
        Stroke::new(1.0_f32, theme::DIVIDER),
    );

    let tick_col = Color32::from_rgb(0x52, 0x52, 0x52);
    // Choose readable logical pixel tick spacing for current viewport magnification
    let (step, major_step): (i32, i32) = if vz >= 3.0 {
        (5, 25)
    } else if vz >= 1.6 {
        (10, 50)
    } else if vz >= 0.75 {
        (20, 100)
    } else {
        (50, 200)
    };

    // Horizontal ticks in logical pixels centered on canvas center.x
    let first_x = (((canvas_rect.left() - center.x) / (step as f32 * vz)).floor() as i32) * step;
    let last_x = (((canvas_rect.right() - center.x) / (step as f32 * vz)).ceil() as i32) * step;
    let mut ox = first_x;
    while ox <= last_x {
        let sx = center.x + ox as f32 * vz;
        if sx >= canvas_rect.left() && sx <= canvas_rect.right() {
            let major = ox % major_step == 0;
            let th = if major { 8.0 } else { 4.0 };
            p.line_segment(
                [
                    Pos2::new(sx, top_rect.bottom() - th),
                    Pos2::new(sx, top_rect.bottom()),
                ],
                Stroke::new(1.0_f32, tick_col),
            );
            if major {
                p.text(
                    Pos2::new(sx + 2.0, top_rect.top() + 2.0),
                    Align2::LEFT_TOP,
                    format!("{ox}"),
                    FontId::monospace(8.5),
                    theme::TEXT_MUTED,
                );
            }
        }
        ox += step;
    }

    // Vertical ticks in logical pixels centered on canvas center.y
    let first_y = (((canvas_rect.top() - center.y) / (step as f32 * vz)).floor() as i32) * step;
    let last_y = (((canvas_rect.bottom() - center.y) / (step as f32 * vz)).ceil() as i32) * step;
    let mut oy = first_y;
    while oy <= last_y {
        let sy = center.y + oy as f32 * vz;
        if sy >= canvas_rect.top() && sy <= canvas_rect.bottom() {
            let major = oy % major_step == 0;
            let tw = if major { 8.0 } else { 4.0 };
            p.line_segment(
                [
                    Pos2::new(left_rect.right() - tw, sy),
                    Pos2::new(left_rect.right(), sy),
                ],
                Stroke::new(1.0_f32, tick_col),
            );
        }
        oy += step;
    }
}

fn draw_dashed_rect(painter: &egui::Painter, r: Rect, stroke: Stroke, dash: f32, gap: f32) {
    let step = (dash + gap).max(2.0);
    let draw_edge = |a: Pos2, b: Pos2| {
        let delta = b - a;
        let len = delta.length();
        if len < 1.0 {
            return;
        }
        let dir = delta / len;
        let mut d = 0.0_f32;
        while d < len {
            let end = (d + dash).min(len);
            painter.line_segment([a + dir * d, a + dir * end], stroke);
            d += step;
        }
    };
    draw_edge(r.left_top(), r.right_top());
    draw_edge(r.right_top(), r.right_bottom());
    draw_edge(r.right_bottom(), r.left_bottom());
    draw_edge(r.left_bottom(), r.left_top());
}

fn draw_crop_ticks(painter: &egui::Painter, r: Rect, col: Color32) {
    let s = Stroke::new(1.2_f32, col);
    let len = 9.0;
    let gap = 3.0;
    // Top-left
    painter.line_segment([Pos2::new(r.left() - gap - len, r.top()), Pos2::new(r.left() - gap, r.top())], s);
    painter.line_segment([Pos2::new(r.left(), r.top() - gap - len), Pos2::new(r.left(), r.top() - gap)], s);
    // Top-right
    painter.line_segment([Pos2::new(r.right() + gap, r.top()), Pos2::new(r.right() + gap + len, r.top())], s);
    painter.line_segment([Pos2::new(r.right(), r.top() - gap - len), Pos2::new(r.right(), r.top() - gap)], s);
    // Bottom-left
    painter.line_segment([Pos2::new(r.left() - gap - len, r.bottom()), Pos2::new(r.left() - gap, r.bottom())], s);
    painter.line_segment([Pos2::new(r.left(), r.bottom() + gap), Pos2::new(r.left(), r.bottom() + gap + len)], s);
    // Bottom-right
    painter.line_segment([Pos2::new(r.right() + gap, r.bottom()), Pos2::new(r.right() + gap + len, r.bottom())], s);
    painter.line_segment([Pos2::new(r.right(), r.bottom() + gap), Pos2::new(r.right(), r.bottom() + gap + len)], s);
}

fn draw_viewport_footer(
    app: &mut TokenToolApp,
    ui: &mut Ui,
    footer_rect: Rect,
    active_tool: CanvasTool,
    vz: f32,
) {
    let i18n = app.i18n.clone();
    let p = ui.painter();
    p.rect_filled(footer_rect, 0.0, theme::BG_PANEL);
    p.line_segment(
        [
            Pos2::new(footer_rect.left(), footer_rect.top()),
            Pos2::new(footer_rect.right(), footer_rect.top()),
        ],
        Stroke::new(1.0_f32, theme::DIVIDER),
    );

    let mut f_ui =
        ui.new_child(egui::UiBuilder::new().max_rect(footer_rect.shrink2(Vec2::new(8.0, 2.0))));
    f_ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;

        // 1. Viewport Zoom (magnifies Frame + Portrait together without changing output px!)
        if widgets::desktop_button(ui, "−", false)
            .on_hover_text(i18n.t("Zoom Out Viewport (Ctrl+-)"))
            .clicked()
        {
            app.step_view_zoom(1.0 / 1.25);
        }

        let mut view_pct = vz * 100.0;
        ui.allocate_ui(Vec2::new(98.0, 20.0), |ui| {
            if widgets::scrub_bar_f32(
                ui,
                "footer_view_zoom",
                i18n.t("Canvas"),
                &mut view_pct,
                25.0..=800.0,
                "%",
                0,
            ) {
                app.set_manual_view_zoom(view_pct / 100.0);
            }
        });

        if widgets::desktop_button(ui, "+", false)
            .on_hover_text(i18n.t("Zoom In Viewport (Ctrl++)"))
            .clicked()
        {
            app.step_view_zoom(1.25);
        }

        let is_auto_centered = app.view_zoom_auto && app.view_pan.length_sq() < 1.0;
        if widgets::desktop_button(ui, i18n.t("Auto"), is_auto_centered)
            .on_hover_text(i18n.t("Auto-fit frame comfortably to screen (Ctrl+0)"))
            .clicked()
        {
            app.reset_view_auto();
        }

        if widgets::desktop_button(
            ui,
            "1:1",
            !app.view_zoom_auto && (vz - 1.0).abs() < 0.01 && app.view_pan.length_sq() < 1.0,
        )
        .on_hover_text(i18n.t("Actual output pixels 100% (Ctrl+1)"))
        .clicked()
        {
            app.reset_view_one_to_one();
        }

        widgets::toolbar_separator(ui);

        // 2. Active Layer scale & position readout
        let tf = *app.active_transform_mut();
        let mut layer_pct = (tf.scale * 100.0) as f32;
        let layer_lbl = match app.active_layer {
            ActiveLayer::Portrait => i18n.t("Portrait"),
            ActiveLayer::Background => i18n.t("Background"),
        };
        ui.allocate_ui(Vec2::new(112.0, 20.0), |ui| {
            if widgets::scrub_bar_f32(
                ui,
                "footer_layer_scale",
                layer_lbl,
                &mut layer_pct,
                5.0..=500.0,
                "%",
                0,
            ) {
                app.push_undo_coalesced("footer_layer_scale");
                app.active_transform_mut().scale = (layer_pct as f64 / 100.0).clamp(0.02, 50.0);
                app.preview_dirty = true;
            }
        });

        ui.label(
            RichText::new(format!(
                "Rot {:.0}°  X {:.0}, Y {:.0}",
                tf.rotation_deg, tf.translate_x, tf.translate_y
            ))
            .size(10.0)
            .monospace()
            .color(theme::TEXT_DIM),
        );

        if ui.available_width() > 200.0 {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let hint_en = match active_tool {
                    CanvasTool::Move => "Right-Drag pan view  •  Ctrl+Wheel zoom  •  Wheel layer  •  Shift+Wheel rotate",
                    CanvasTool::PopOutBrush | CanvasTool::ClipBrush | CanvasTool::EraserBrush | CanvasTool::RestoreBrush => {
                        match app.mask_input_mode {
                            MaskInputMode::Brush => "Paint mask  •  Alt+Wheel or [ / ] size  •  Inner ring = 100% core",
                            MaskInputMode::PolygonLasso => "Click polygon vertices  •  Right-Click or Enter to fill  •  Esc cancels",
                            MaskInputMode::FreehandLasso => "Hold Left-Click & trace loop  •  Release to apply",
                        }
                    }
                    CanvasTool::PopOutLasso => "Click vertices  •  Right-Click/Enter = Pop-Out (Shift = Send Behind)",
                    CanvasTool::MagicWand => {
                        if app.wand_lasso_mode && app.wand_clip_polygon.is_empty() {
                            "Draw Lasso fence around target area  •  Right-Click/Enter locks fence"
                        } else if !app.wand_clip_polygon.is_empty() {
                            "Click inside cyan fence to Wand-erase (Shift+Click restores, Esc clears fence)"
                        } else {
                            "Click background color to erase  •  Shift+Click restores"
                        }
                    }
                };
                ui.add(
                    egui::Label::new(RichText::new(i18n.t(hint_en)).size(10.0).color(theme::TEXT_MUTED))
                        .truncate(),
                );
            });
        }
    });
}

fn apply_mask_polygon_for_tool(app: &mut TokenToolApp, ctx: &egui::Context, tool: CanvasTool) {
    let Some((pw, ph)) = app.portrait_image.as_ref().map(|i| i.dimensions()) else {
        app.lasso_points.clear();
        return;
    };
    app.push_undo_snapshot();
    let pts = std::mem::take(&mut app.lasso_points);
    let feather = app.lasso_feather;
    let status = match tool {
        CanvasTool::PopOutBrush => {
            let m = app.portrait_masks.ensure_popout_mask(pw, ph);
            fill_mask_polygon_feathered(m, &pts, 255, feather);
            app.mark_popout_mask_dirty();
            "Applied Pop-Out Lasso (Ctrl+Z to undo)"
        }
        CanvasTool::ClipBrush => {
            let m = app.portrait_masks.ensure_popout_mask(pw, ph);
            fill_mask_polygon_feathered(m, &pts, 0, feather);
            app.mark_popout_mask_dirty();
            "Sent Lasso region behind frame (Ctrl+Z to undo)"
        }
        CanvasTool::EraserBrush => {
            let m = app.portrait_masks.ensure_erase_mask(pw, ph);
            fill_mask_polygon_feathered(m, &pts, 255, feather);
            app.mark_erase_mask_dirty();
            "Erased Lasso region (Ctrl+Z to undo)"
        }
        CanvasTool::RestoreBrush => {
            let m = app.portrait_masks.ensure_erase_mask(pw, ph);
            fill_mask_polygon_feathered(m, &pts, 0, feather);
            app.mark_erase_mask_dirty();
            "Restored Lasso region (Ctrl+Z to undo)"
        }
        _ => return,
    };
    app.portrait_display_dirty = true;
    app.preview_dirty = true;
    app.set_status(ctx, status);
}

#[allow(clippy::too_many_arguments)]
fn draw_lasso_overlay(
    app: &TokenToolApp,
    painter: &egui::Painter,
    rect: Rect,
    center: Pos2,
    vz: f32,
    pointer_pos: Option<Pos2>,
    color: Color32,
    show_vertices: bool,
) {
    if app.lasso_points.is_empty() {
        return;
    }
    let Some((pw, ph)) = app.portrait_image.as_ref().map(|i| i.dimensions()) else {
        return;
    };
    let tf = app.config.composition.portrait_transform;
    let screen_pts: Vec<Pos2> = app
        .lasso_points
        .iter()
        .map(|&(px, py)| portrait_pixel_to_canvas_pos(px, py, pw, ph, &tf, center, vz))
        .collect();
    let stroke = Stroke::new(2.0_f32, color);
    for pair in screen_pts.windows(2) {
        painter.line_segment([pair[0], pair[1]], stroke);
    }
    if let (Some(&last), Some(cur)) = (screen_pts.last(), pointer_pos) {
        if rect.contains(cur) {
            painter.line_segment(
                [last, cur],
                Stroke::new(
                    1.4_f32,
                    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 155),
                ),
            );
        }
    }
    if show_vertices {
        for &sp in &screen_pts {
            painter.circle_filled(sp, 3.3, Color32::from_rgb(255, 255, 110));
        }
    }
}

/// Draw a precise dual-outline brush cursor showing BOTH:
/// - outer boundary (`radius_px`, subtle translucent stroke = full feather reach)
/// - inner core (`radius_px * hardness`, solid crisp stroke = 100% strength zone)
/// - exact center dot (`1.5px`)
fn draw_brush_cursor(
    painter: &egui::Painter,
    pos: Pos2,
    radius_px: f32,
    hardness: f32,
    shape: BrushShape,
    rotation_deg: f32,
    color: Color32,
) {
    let r = radius_px.max(2.0);
    let inner_r = (r * hardness.clamp(0.0, 1.0)).max(1.5);
    let outer_col = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 125);
    let outer_stroke = Stroke::new(1.1_f32, outer_col);
    let inner_stroke = Stroke::new(1.6_f32, color);
    let (sin_r, cos_r) = rotation_deg.to_radians().sin_cos();
    let rot_pt = |dx: f32, dy: f32| -> Pos2 {
        Pos2::new(pos.x + dx * cos_r - dy * sin_r, pos.y + dx * sin_r + dy * cos_r)
    };

    let draw_shape = |rad: f32, stroke: Stroke| match shape {
        BrushShape::Circle => {
            painter.circle_stroke(pos, rad, stroke);
        }
        BrushShape::Square => {
            let pts = [
                rot_pt(-rad, -rad),
                rot_pt(rad, -rad),
                rot_pt(rad, rad),
                rot_pt(-rad, rad),
            ];
            for i in 0..4 {
                painter.line_segment([pts[i], pts[(i + 1) % 4]], stroke);
            }
        }
        BrushShape::Diamond => {
            let pts = [
                rot_pt(0.0, -rad),
                rot_pt(rad, 0.0),
                rot_pt(0.0, rad),
                rot_pt(-rad, 0.0),
            ];
            for i in 0..4 {
                painter.line_segment([pts[i], pts[(i + 1) % 4]], stroke);
            }
        }
    };

    if hardness < 0.96 {
        draw_shape(r, outer_stroke);
    }
    draw_shape(inner_r, inner_stroke);
    painter.circle_filled(pos, 1.5, color);
}

fn portrait_pixel_to_canvas_pos(
    px: f32,
    py: f32,
    pw: u32,
    ph: u32,
    tf: &LayerTransform,
    center: Pos2,
    vz: f32,
) -> Pos2 {
    let mut lx = (px as f64 - pw as f64 * 0.5) * tf.scale;
    let mut ly = (py as f64 - ph as f64 * 0.5) * tf.scale;
    if tf.flip_x {
        lx = -lx;
    }
    if tf.flip_y {
        ly = -ly;
    }
    let rad = tf.rotation_deg.to_radians();
    let cos_r = rad.cos();
    let sin_r = rad.sin();
    let rx = lx * cos_r - ly * sin_r;
    let ry = lx * sin_r + ly * cos_r;
    Pos2::new(
        center.x + ((rx + tf.translate_x) * vz as f64) as f32,
        center.y + ((ry + tf.translate_y) * vz as f64) as f32,
    )
}

/// Draw a rotated, scaled, flipped, translated textured quad inside the painter.
fn paint_transformed_texture(
    painter: &egui::Painter,
    tex: &TextureHandle,
    canvas_center: Pos2,
    tf: &LayerTransform,
    opacity: f32,
    vz: f32,
) {
    let size = tex.size_vec2();
    let hw = (size.x as f64 * tf.scale * vz as f64 * 0.5) as f32;
    let hh = (size.y as f64 * tf.scale * vz as f64 * 0.5) as f32;
    let cx = canvas_center.x + (tf.translate_x * vz as f64) as f32;
    let cy = canvas_center.y + (tf.translate_y * vz as f64) as f32;

    let rad = (tf.rotation_deg as f32).to_radians();
    let (sin_r, cos_r) = rad.sin_cos();

    let rot = |x: f32, y: f32| -> Pos2 {
        Pos2::new(cx + x * cos_r - y * sin_r, cy + x * sin_r + y * cos_r)
    };

    let p0 = rot(-hw, -hh);
    let p1 = rot(hw, -hh);
    let p2 = rot(hw, hh);
    let p3 = rot(-hw, hh);

    let (u0, u1) = if tf.flip_x { (1.0, 0.0) } else { (0.0, 1.0) };
    let (v0, v1) = if tf.flip_y { (1.0, 0.0) } else { (0.0, 1.0) };

    let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    let tint = Color32::from_rgba_unmultiplied(255, 255, 255, alpha);

    let mut mesh = Mesh::with_texture(tex.id());
    mesh.vertices.push(egui::epaint::Vertex {
        pos: p0,
        uv: Pos2::new(u0, v0),
        color: tint,
    });
    mesh.vertices.push(egui::epaint::Vertex {
        pos: p1,
        uv: Pos2::new(u1, v0),
        color: tint,
    });
    mesh.vertices.push(egui::epaint::Vertex {
        pos: p2,
        uv: Pos2::new(u1, v1),
        color: tint,
    });
    mesh.vertices.push(egui::epaint::Vertex {
        pos: p3,
        uv: Pos2::new(u0, v1),
        color: tint,
    });
    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    painter.add(egui::Shape::mesh(mesh));
}
