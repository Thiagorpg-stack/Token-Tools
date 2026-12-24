use crate::state::{CanvasTool, TokenToolApp};
use egui::{
    Align2, Color32, Key, Mesh, Pos2, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2,
};
use std::path::Path;
use tokentool_core::compositor::compute_fit_size;
use tokentool_core::{
    canvas_offset_to_portrait_pixel, fill_mask_polygon, magic_wand_mask, paint_mask_stroke,
    ActiveLayer, LayerTransform, SmartFrameFocus,
};

/// Render the left interactive compositing workspace:
/// - Top quick-action & Pop-Out/Mask tool strip
/// - Checkered WYSIWYG canvas with live tinted overlay, flip/rotate/zoom, Pop-Out top layer,
///   interactive brush/lasso/magic-wand tools, floating layer switcher, and drag-in drop zones.
pub fn draw_composite_canvas(app: &mut TokenToolApp, ui: &mut Ui) {
    draw_canvas_toolbar(app, ui);
    ui.add_space(2.0);

    let avail = ui.available_size();
    let (rect, response) = ui.allocate_exact_size(avail, Sense::click_and_drag());
    app.last_canvas_size = (
        rect.width().round().max(64.0) as u32,
        rect.height().round().max(64.0) as u32,
    );

    let painter = ui.painter_at(rect);

    // 1. Checkered transparency backdrop (20x20 grid.png equivalent)
    let checker = app.ensure_checker_texture(ui.ctx());
    let uv = Rect::from_min_max(
        Pos2::ZERO,
        Pos2::new(rect.width() / 20.0, rect.height() / 20.0),
    );
    painter.image(checker.id(), rect, uv, Color32::WHITE);

    // 2. Background solid color fill
    let [br, bg, bb, ba] = app.config.composition.background_color;
    if ba > 0 {
        painter.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(br, bg, bb, ba));
    }

    let center = rect.center();

    // 3. Draw Background Image layer
    if let Some(ref bg_tex) = app.background_tex {
        paint_transformed_texture(
            &painter,
            bg_tex,
            center,
            &app.config.composition.background_transform,
            1.0,
        );
    }

    let draw_overlay_layer = |app: &TokenToolApp| {
        if let (Some(ref ov_tex), Some(ref ov)) = (&app.overlay_tex, &app.current_overlay) {
            let (fit_w, fit_h) = compute_fit_size(
                ov.native_width,
                ov.native_height,
                app.config.composition.overlay_width,
                app.config.composition.overlay_height,
                app.config.composition.overlay_aspect_locked,
            );
            let ov_rect = Rect::from_center_size(center, Vec2::new(fit_w as f32, fit_h as f32));
            let alpha = (app.config.composition.overlay_opacity.clamp(0.0, 1.0) * 255.0) as u8;
            painter.image(
                ov_tex.id(),
                ov_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::from_rgba_unmultiplied(255, 255, 255, alpha),
            );
            painter.rect_stroke(
                ov_rect,
                0.0,
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0, 0, 0, 90)),
                StrokeKind::Outside,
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
        );
    }

    // 5. Outer 2px black border
    painter.rect_stroke(
        rect,
        0.0,
        Stroke::new(2.0_f32, Color32::BLACK),
        StrokeKind::Inside,
    );

    // 6. Drag-and-drop hover highlights (15% outer border = Background yellow, inner 70% = Portrait green)
    let (hovered_files, dropped_files, pointer_pos, shift_down) = ui.ctx().input(|i| {
        (
            i.raw.hovered_files.clone(),
            i.raw.dropped_files.clone(),
            i.pointer.hover_pos(),
            i.modifiers.shift,
        )
    });

    if !hovered_files.is_empty() && app.batch_factory.is_none() {
        let margin = rect.width().min(rect.height()) * 0.15;
        let inner = rect.shrink(margin);
        let in_border = pointer_pos
            .map(|p| rect.contains(p) && !inner.contains(p))
            .unwrap_or(false);

        if in_border {
            app.active_layer = ActiveLayer::Background;
            let yellow = Color32::from_rgba_unmultiplied(255, 255, 0, 0x55);
            painter.rect_stroke(rect, 0.0, Stroke::new(margin, yellow), StrokeKind::Inside);
            painter.text(
                Pos2::new(rect.center().x, rect.top() + margin * 0.5),
                Align2::CENTER_CENTER,
                "Drop to set Background Layer",
                egui::FontId::proportional(14.0),
                Color32::BLACK,
            );
        } else {
            app.active_layer = ActiveLayer::Portrait;
            let green = Color32::from_rgba_unmultiplied(0, 255, 0, 0x55);
            painter.rect_filled(inner, 0.0, green);
            painter.text(
                inner.center(),
                Align2::CENTER_CENTER,
                "Drop to set Portrait Layer",
                egui::FontId::proportional(16.0),
                Color32::BLACK,
            );
        }
    }

    if !dropped_files.is_empty() && app.batch_factory.is_none() {
        let target = pointer_pos.map(|p| {
            let margin = rect.width().min(rect.height()) * 0.15;
            if rect.contains(p) && !rect.shrink(margin).contains(p) {
                ActiveLayer::Background
            } else {
                ActiveLayer::Portrait
            }
        });
        for file in dropped_files {
            if let Some(path) = file.path {
                app.load_file_into_layer(ui.ctx(), &path, target);
            } else if let Some(bytes) = file.bytes {
                if let Ok(img) = image::load_from_memory(&bytes) {
                    let stem = Path::new(&file.name).file_stem().and_then(|s| s.to_str());
                    app.active_layer = target.unwrap_or(app.active_layer);
                    app.load_image_into_active_layer(ui.ctx(), img.to_rgba8(), stem);
                }
            }
        }
    }

    // 7. Interactive Tool Handling (Move / Pop-Out Brush / Clip Brush / Lasso / Magic Wand / Eraser / Restore)
    match app.active_tool {
        CanvasTool::Move => {
            if response.drag_started() {
                app.push_undo_snapshot();
            }
            if response.dragged() {
                let delta = response.drag_delta();
                if delta != Vec2::ZERO {
                    app.active_transform_mut()
                        .nudge(delta.x as f64, delta.y as f64);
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
            if let Some(pos) = pointer_pos {
                if rect.contains(pos) {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                    let ring_color = match tool {
                        CanvasTool::PopOutBrush => Color32::from_rgb(70, 235, 110),
                        CanvasTool::ClipBrush => Color32::from_rgb(240, 175, 50),
                        CanvasTool::EraserBrush => Color32::from_rgb(235, 75, 75),
                        CanvasTool::RestoreBrush => Color32::from_rgb(75, 180, 250),
                        _ => Color32::WHITE,
                    };
                    painter.circle_stroke(pos, app.brush_radius, Stroke::new(1.5_f32, ring_color));
                }
            }

            let pressed = response.dragged_by(egui::PointerButton::Primary)
                || response.clicked_by(egui::PointerButton::Primary);
            if pressed {
                if let (Some(pos), Some((pw, ph))) = (
                    pointer_pos,
                    app.portrait_image.as_ref().map(|i| i.dimensions()),
                ) {
                    let tf = app.config.composition.portrait_transform;
                    if let Some(pt) = canvas_offset_to_portrait_pixel(
                        (pos.x - center.x) as f64,
                        (pos.y - center.y) as f64,
                        pw,
                        ph,
                        &tf,
                    ) {
                        if !app.stroke_undo_pushed {
                            app.push_undo_snapshot();
                            app.stroke_undo_pushed = true;
                        }
                        let prev = app.last_brush_pt.unwrap_or(pt);
                        let portrait_radius =
                            (app.brush_radius as f64 / tf.scale.max(0.05)) as f32;
                        let hardness = app.brush_hardness;
                        match tool {
                            CanvasTool::PopOutBrush => {
                                let m = app.portrait_masks.ensure_popout_mask(pw, ph);
                                paint_mask_stroke(m, prev, pt, portrait_radius, hardness, 255);
                            }
                            CanvasTool::ClipBrush => {
                                let m = app.portrait_masks.ensure_popout_mask(pw, ph);
                                paint_mask_stroke(m, prev, pt, portrait_radius, hardness, 0);
                            }
                            CanvasTool::EraserBrush => {
                                let m = app.portrait_masks.ensure_erase_mask(pw, ph);
                                paint_mask_stroke(m, prev, pt, portrait_radius, hardness, 255);
                            }
                            CanvasTool::RestoreBrush => {
                                let m = app.portrait_masks.ensure_erase_mask(pw, ph);
                                paint_mask_stroke(m, prev, pt, portrait_radius, hardness, 0);
                            }
                            _ => {}
                        }
                        app.last_brush_pt = Some(pt);
                        app.portrait_display_dirty = true;
                        app.preview_dirty = true;
                    }
                }
            } else {
                app.last_brush_pt = None;
                app.stroke_undo_pushed = false;
            }
        }
        CanvasTool::PopOutLasso => {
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
                        (pos.x - center.x) as f64,
                        (pos.y - center.y) as f64,
                        pw,
                        ph,
                        &tf,
                    ) {
                        app.lasso_points.push(pt);
                    }
                }
            }
            // Right-click or Enter commits polygon into Pop-Out mask!
            let commit_lasso = response.secondary_clicked()
                || (!ui.ctx().wants_keyboard_input()
                    && ui.ctx().input(|i| i.key_pressed(Key::Enter)));
            if commit_lasso && app.lasso_points.len() >= 3 {
                if let Some((pw, ph)) = app.portrait_image.as_ref().map(|i| i.dimensions()) {
                    app.push_undo_snapshot();
                    let pts = std::mem::take(&mut app.lasso_points);
                    let m = app.portrait_masks.ensure_popout_mask(pw, ph);
                    fill_mask_polygon(m, &pts, 255);
                    app.portrait_display_dirty = true;
                    app.preview_dirty = true;
                    app.set_status(ui.ctx(), "Applied Pop-Out polygon (Ctrl+Z to undo)");
                }
            }
            if !ui.ctx().wants_keyboard_input() && ui.ctx().input(|i| i.key_pressed(Key::Escape)) {
                app.lasso_points.clear();
            }

            // Render active polygon rubber-band overlay on canvas
            if !app.lasso_points.is_empty() {
                if let Some((pw, ph)) = app.portrait_image.as_ref().map(|i| i.dimensions()) {
                    let tf = app.config.composition.portrait_transform;
                    let screen_pts: Vec<Pos2> = app
                        .lasso_points
                        .iter()
                        .map(|&(px, py)| portrait_pixel_to_canvas_pos(px, py, pw, ph, &tf, center))
                        .collect();
                    let stroke = Stroke::new(2.0_f32, Color32::from_rgb(70, 240, 120));
                    for pair in screen_pts.windows(2) {
                        painter.line_segment([pair[0], pair[1]], stroke);
                    }
                    if let (Some(&last), Some(cur)) = (screen_pts.last(), pointer_pos) {
                        if rect.contains(cur) {
                            painter.line_segment(
                                [last, cur],
                                Stroke::new(1.5_f32, Color32::from_rgba_unmultiplied(70, 240, 120, 160)),
                            );
                        }
                    }
                    for &sp in &screen_pts {
                        painter.circle_filled(sp, 3.5, Color32::from_rgb(255, 255, 100));
                    }
                }
            }
        }
        CanvasTool::MagicWand => {
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            }
            if response.clicked_by(egui::PointerButton::Primary) {
                if let (Some(pos), Some(port)) = (pointer_pos, app.portrait_image.clone()) {
                    let (pw, ph) = port.dimensions();
                    let tf = app.config.composition.portrait_transform;
                    if let Some((px, py)) = canvas_offset_to_portrait_pixel(
                        (pos.x - center.x) as f64,
                        (pos.y - center.y) as f64,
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
                            let m = app.portrait_masks.ensure_erase_mask(pw, ph);
                            magic_wand_mask(
                                &port,
                                m,
                                px as u32,
                                py as u32,
                                tol,
                                contig,
                                erase,
                                feather,
                            );
                            app.portrait_display_dirty = true;
                            app.preview_dirty = true;
                            app.set_status(
                                ui.ctx(),
                                if erase {
                                    "Magic Wand erased region (Shift+Click restores, Ctrl+Z undo)"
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

    if response.clicked() {
        response.request_focus();
    }

    // 8. Scroll wheel zoom / Shift+Scroll rotate / Ctrl fine mode / pinch zoom
    if response.hovered() {
        let (scroll, zoom_delta, mods) = ui.ctx().input(|i| {
            (i.raw_scroll_delta, i.zoom_delta(), i.modifiers)
        });
        if scroll != Vec2::ZERO {
            if app.active_tool.is_brush() && mods.alt {
                app.brush_radius = (app.brush_radius + scroll.y * 0.15).clamp(3.0, 140.0);
            } else if mods.shift {
                let d = if scroll.y.abs() > 0.0 {
                    scroll.y as f64
                } else {
                    scroll.x as f64
                };
                app.active_transform_mut().apply_scroll_rotate(d, mods.ctrl);
                app.preview_dirty = true;
            } else if scroll.y.abs() > 0.0 {
                app.active_transform_mut()
                    .apply_scroll_zoom(scroll.y as f64, mods.ctrl);
                app.preview_dirty = true;
            }
        }
        if (zoom_delta - 1.0).abs() > 0.001 {
            let tf = app.active_transform_mut();
            tf.scale = (tf.scale * zoom_delta as f64).clamp(0.02, 50.0);
            app.preview_dirty = true;
        }
    }

    // 9. 8-direction 1px keyboard nudging when canvas has focus
    if !ui.ctx().wants_keyboard_input() {
        let (dx, dy) = ui.ctx().input(|i| {
            let mut dx = 0.0;
            let mut dy = 0.0;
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
            app.active_transform_mut().nudge(dx, dy);
            app.preview_dirty = true;
        }
    }

    // 10. Floating top-right Layer Selector button
    let layer_btn_pos = Pos2::new(rect.right() - 150.0, rect.top() + 10.0);
    egui::Area::new(egui::Id::new("floating_layer_menu"))
        .fixed_pos(layer_btn_pos)
        .order(egui::Order::Foreground)
        .show(ui.ctx(), |ui| {
            egui::Frame::NONE
                .fill(Color32::from_rgba_unmultiplied(35, 38, 46, 210))
                .corner_radius(4.0)
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    let current_label = match app.active_layer {
                        ActiveLayer::Portrait => format!(
                            "{}{}",
                            app.i18n.get("controls.layers.menu.item.portrait"),
                            app.i18n.get("controls.layers.menu.layer.text")
                        ),
                        ActiveLayer::Background => format!(
                            "{}{}",
                            app.i18n.get("controls.layers.menu.item.background"),
                            app.i18n.get("controls.layers.menu.layer.text")
                        ),
                    };
                    egui::ComboBox::from_id_salt("active_layer_combo")
                        .selected_text(egui::RichText::new(current_label).strong().italics())
                        .width(125.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut app.active_layer,
                                ActiveLayer::Background,
                                "Background (Ctrl+B)",
                            );
                            ui.selectable_value(
                                &mut app.active_layer,
                                ActiveLayer::Portrait,
                                "Portrait (Ctrl+P)",
                            );
                        });
                });
        });
}

fn draw_canvas_toolbar(app: &mut TokenToolApp, ui: &mut Ui) {
    egui::Frame::NONE
        .fill(Color32::from_rgb(32, 35, 42))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                // Undo / Redo
                if ui
                    .add_enabled(app.can_undo(), egui::Button::new("Undo").small())
                    .on_hover_text("Undo (Ctrl+Z)")
                    .clicked()
                {
                    app.undo(ui.ctx());
                }
                if ui
                    .add_enabled(app.can_redo(), egui::Button::new("Redo").small())
                    .on_hover_text("Redo (Ctrl+Y)")
                    .clicked()
                {
                    app.redo(ui.ctx());
                }

                ui.separator();

                // Quick transform helpers
                if ui.small_button("Fit").on_hover_text("Fit entire layer inside frame").clicked() {
                    app.fit_active_layer(false);
                }
                if ui.small_button("Fill").on_hover_text("Scale layer to fill frame").clicked() {
                    app.fit_active_layer(true);
                }
                if ui
                    .small_button("Smart Frame")
                    .on_hover_text("Auto-detect character head & shoulders and center cleanly in token ring")
                    .clicked()
                {
                    app.run_smart_auto_frame(ui.ctx(), SmartFrameFocus::PortraitHead);
                }
                if ui.small_button("1:1").on_hover_text("Reset layer to 100% scale & center").clicked() {
                    app.push_undo_snapshot();
                    *app.active_transform_mut() = LayerTransform::default();
                    app.preview_dirty = true;
                }
                if ui.small_button("Flip H").on_hover_text("Mirror active layer horizontally").clicked() {
                    app.push_undo_snapshot();
                    let tf = app.active_transform_mut();
                    tf.flip_x = !tf.flip_x;
                    app.preview_dirty = true;
                }
                if ui.small_button("Flip V").on_hover_text("Mirror active layer vertically").clicked() {
                    app.push_undo_snapshot();
                    let tf = app.active_transform_mut();
                    tf.flip_y = !tf.flip_y;
                    app.preview_dirty = true;
                }
                if ui.small_button("-90°").on_hover_text("Rotate 90° counter-clockwise").clicked() {
                    app.push_undo_snapshot();
                    app.active_transform_mut().rotate_step(-90.0);
                    app.preview_dirty = true;
                }
                if ui.small_button("+90°").on_hover_text("Rotate 90° clockwise").clicked() {
                    app.push_undo_snapshot();
                    app.active_transform_mut().rotate_step(90.0);
                    app.preview_dirty = true;
                }

                ui.separator();

                // Tool selector: Move + Pop-Out + Background Removal
                let tools = [
                    (CanvasTool::Move, "Drag to pan, Scroll to zoom, Shift+Scroll to rotate"),
                    (CanvasTool::PopOutBrush, "Paint parts of portrait to break OVER the border (3D Pop-Out)"),
                    (CanvasTool::ClipBrush, "Push popped-out areas back behind the border"),
                    (CanvasTool::PopOutLasso, "Click polygon vertices around head/weapon; Right-Click or Enter to pop out"),
                    (CanvasTool::MagicWand, "Click background to erase matching colors (Shift+Click restores)"),
                    (CanvasTool::EraserBrush, "Manually erase portrait background pixels"),
                    (CanvasTool::RestoreBrush, "Restore erased portrait pixels"),
                ];
                for (tool, tip) in tools {
                    let selected = app.active_tool == tool;
                    if ui
                        .selectable_label(selected, tool.label())
                        .on_hover_text(tip)
                        .clicked()
                    {
                        app.active_tool = tool;
                        if tool != CanvasTool::PopOutLasso {
                            app.lasso_points.clear();
                        }
                    }
                }

                if ui
                    .small_button("Auto-BG")
                    .on_hover_text("1-Click Auto-Corner background removal (flood-fills from portrait corners)")
                    .clicked()
                {
                    app.run_auto_corner_bg_remove(ui.ctx());
                }
                if ui
                    .add_enabled(!app.ai_bg_busy, egui::Button::new("AI Cutout").small())
                    .on_hover_text("Smart foreground segmentation (handles gradient & textured backgrounds, or local ONNX model if installed)")
                    .clicked()
                {
                    app.run_smart_ai_bg_remove(ui.ctx());
                }
                if ui
                    .small_button("Auto Pop-Out")
                    .on_hover_text("1-Click 3D Pop-Out: cleanly breaks head/helmet/weapon over the top rim with 3D contact shadow while keeping side borders intact")
                    .clicked()
                {
                    app.run_auto_popout(ui.ctx());
                }
            });

            // Contextual second row when a brush, lasso, or magic wand tool is active
            if app.active_tool != CanvasTool::Move {
                ui.add_space(2.0);
                ui.horizontal_wrapped(|ui| {
                    if app.active_tool.is_brush() {
                        ui.label("Brush:");
                        ui.add(
                            egui::Slider::new(&mut app.brush_radius, 3.0..=120.0)
                                .suffix("px")
                                .fixed_decimals(0),
                        );
                        ui.label("Hardness:");
                        ui.add(egui::Slider::new(&mut app.brush_hardness, 0.0..=1.0).fixed_decimals(2));
                    } else if app.active_tool == CanvasTool::MagicWand {
                        ui.label("Tolerance:");
                        ui.add(egui::Slider::new(&mut app.wand_tolerance, 2.0..=60.0).fixed_decimals(0));
                        ui.checkbox(&mut app.wand_contiguous, "Contiguous");
                        ui.label("Feather:");
                        ui.add(egui::Slider::new(&mut app.wand_feather, 0.0..=5.0).fixed_decimals(1));
                    } else if app.active_tool == CanvasTool::PopOutLasso {
                        ui.label(format!("Vertices: {}", app.lasso_points.len()));
                        if ui
                            .add_enabled(app.lasso_points.len() >= 3, egui::Button::new("Fill Pop-Out").small())
                            .clicked()
                        {
                            if let Some((pw, ph)) = app.portrait_image.as_ref().map(|i| i.dimensions()) {
                                app.push_undo_snapshot();
                                let pts = std::mem::take(&mut app.lasso_points);
                                let m = app.portrait_masks.ensure_popout_mask(pw, ph);
                                fill_mask_polygon(m, &pts, 255);
                                app.portrait_display_dirty = true;
                                app.preview_dirty = true;
                            }
                        }
                        if ui
                            .add_enabled(!app.lasso_points.is_empty(), egui::Button::new("Cancel").small())
                            .clicked()
                        {
                            app.lasso_points.clear();
                        }
                    }

                    if app.portrait_masks.has_popout() {
                        if ui.small_button("Clear Pop-Out").clicked() {
                            app.push_undo_snapshot();
                            app.portrait_masks.popout_mask = None;
                            app.portrait_display_dirty = true;
                            app.preview_dirty = true;
                        }
                    }
                    if app.portrait_masks.has_erase() {
                        if ui.small_button("Clear Erase").clicked() {
                            app.push_undo_snapshot();
                            app.portrait_masks.erase_mask = None;
                            app.portrait_display_dirty = true;
                            app.preview_dirty = true;
                        }
                    }
                });
            }
        });
}

fn portrait_pixel_to_canvas_pos(
    px: f32,
    py: f32,
    pw: u32,
    ph: u32,
    tf: &LayerTransform,
    center: Pos2,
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
        center.x + (rx + tf.translate_x) as f32,
        center.y + (ry + tf.translate_y) as f32,
    )
}

/// Draw a rotated, scaled, flipped, translated textured quad inside the painter.
fn paint_transformed_texture(
    painter: &egui::Painter,
    tex: &TextureHandle,
    canvas_center: Pos2,
    tf: &LayerTransform,
    opacity: f32,
) {
    let size = tex.size_vec2();
    let hw = (size.x as f64 * tf.scale * 0.5) as f32;
    let hh = (size.y as f64 * tf.scale * 0.5) as f32;
    let cx = canvas_center.x + tf.translate_x as f32;
    let cy = canvas_center.y + tf.translate_y as f32;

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
