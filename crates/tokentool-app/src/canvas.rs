use crate::state::TokenToolApp;
use egui::{
    Align2, Color32, Key, Mesh, Pos2, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2,
};
use tokentool_core::compositor::compute_fit_size;
use tokentool_core::{ActiveLayer, LayerTransform};

/// Render the left interactive compositing canvas (with checkerboard, transformed layers,
/// floating layer switcher, 8-way keyboard nudging, scroll zoom/rotate, and 15% border drop zones).
pub fn draw_composite_canvas(app: &mut TokenToolApp, ui: &mut Ui) {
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
            // Subtle dashed/thin framing guide around overlay bounds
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

    // 5. Outer 2px black border (matches .composite-view-checkered CSS)
    painter.rect_stroke(
        rect,
        0.0,
        Stroke::new(2.0_f32, Color32::BLACK),
        StrokeKind::Inside,
    );

    // 6. Drag-and-drop hover highlights (15% outer border = Background yellow, inner 70% = Portrait green)
    let (hovered_files, dropped_files, pointer_pos) = ui.ctx().input(|i| {
        (
            i.raw.hovered_files.clone(),
            i.raw.dropped_files.clone(),
            i.pointer.hover_pos(),
        )
    });

    if !hovered_files.is_empty() {
        let margin = rect.width().min(rect.height()) * 0.15;
        let inner = rect.shrink(margin);
        let in_border = pointer_pos
            .map(|p| rect.contains(p) && !inner.contains(p))
            .unwrap_or(false);

        if in_border {
            // Yellow 15% border -> Background layer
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
            // Green 70% center -> Portrait layer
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

    if !dropped_files.is_empty() {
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

    // 7. Mouse drag translation on active layer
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

    if response.clicked() {
        response.request_focus();
    }

    // 8. Scroll wheel zoom / Shift+Scroll rotate / Ctrl fine mode / pinch zoom
    if response.hovered() {
        let (scroll, zoom_delta, mods) = ui.ctx().input(|i| {
            (i.raw_scroll_delta, i.zoom_delta(), i.modifiers)
        });
        if scroll != Vec2::ZERO {
            if mods.shift {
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

    // 9. 8-direction 1px keyboard nudging when canvas has focus (or no text widget wants keyboard)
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

    // 10. Floating top-right Layer Selector button (matches FXML AnchorPane MenuButton)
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

/// Draw a rotated, scaled, translated textured quad inside the painter.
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

    let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    let tint = Color32::from_rgba_unmultiplied(255, 255, 255, alpha);

    let mut mesh = Mesh::with_texture(tex.id());
    mesh.vertices.push(egui::epaint::Vertex {
        pos: p0,
        uv: Pos2::new(0.0, 0.0),
        color: tint,
    });
    mesh.vertices.push(egui::epaint::Vertex {
        pos: p1,
        uv: Pos2::new(1.0, 0.0),
        color: tint,
    });
    mesh.vertices.push(egui::epaint::Vertex {
        pos: p2,
        uv: Pos2::new(1.0, 1.0),
        color: tint,
    });
    mesh.vertices.push(egui::epaint::Vertex {
        pos: p3,
        uv: Pos2::new(0.0, 1.0),
        color: tint,
    });
    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    painter.add(egui::Shape::mesh(mesh));
}

use std::path::Path;
