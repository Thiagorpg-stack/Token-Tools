use crate::state::PendingScreenCapture;
use egui::{
    Color32, CursorIcon, Key, Pos2, Rect, ResizeDirection, Sense, Stroke, StrokeKind, Vec2,
    ViewportBuilder, ViewportCommand, ViewportId,
};
use tokentool_core::WindowGeometry;

pub struct RegionSelectorState {
    pub initial_geometry: WindowGeometry,
    pub open: bool,
    pub captured_rect: Option<(PendingScreenCapture, WindowGeometry)>,
}

impl RegionSelectorState {
    pub fn new(saved: Option<WindowGeometry>) -> Self {
        Self {
            initial_geometry: saved.unwrap_or(WindowGeometry {
                x: 200.0,
                y: 200.0,
                width: 360.0,
                height: 360.0,
            }),
            open: true,
            captured_rect: None,
        }
    }

    /// Show frameless translucent green RegionSelector viewport.
    /// Returns `true` when the window should be closed.
    pub fn show(&mut self, ctx: &egui::Context) -> bool {
        let vp_id = ViewportId::from_hash_of("tokentool_region_selector");
        let g = self.initial_geometry;
        let builder = ViewportBuilder::default()
            .with_title("Capture Screen Region")
            .with_position([g.x, g.y])
            .with_inner_size([g.width.max(300.0), g.height.max(300.0)])
            .with_min_inner_size([300.0, 300.0])
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top();

        ctx.show_viewport_immediate(vp_id, builder, |ctx, _class| {
            if ctx.input(|i| i.viewport().close_requested() || i.key_pressed(Key::Escape)) {
                self.open = false;
                return;
            }

            let panel_frame = egui::Frame::NONE.fill(Color32::from_rgba_unmultiplied(0, 255, 9, 0x26));
            egui::CentralPanel::default()
                .frame(panel_frame)
                .show(ctx, |ui| {
                    let rect = ui.max_rect();
                    let painter = ui.painter();

                    // Draw crisp green corner brackets & side handles (matching RegionSelector.fxml)
                    let green = Color32::from_rgb(20, 220, 60);
                    let stroke = Stroke::new(4.0_f32, green);
                    let b = 28.0;
                    // Top-left
                    painter.line_segment([rect.left_top(), Pos2::new(rect.left() + b, rect.top())], stroke);
                    painter.line_segment([rect.left_top(), Pos2::new(rect.left(), rect.top() + b)], stroke);
                    // Top-right
                    painter.line_segment([rect.right_top(), Pos2::new(rect.right() - b, rect.top())], stroke);
                    painter.line_segment([rect.right_top(), Pos2::new(rect.right(), rect.top() + b)], stroke);
                    // Bottom-left
                    painter.line_segment([rect.left_bottom(), Pos2::new(rect.left() + b, rect.bottom())], stroke);
                    painter.line_segment([rect.left_bottom(), Pos2::new(rect.left(), rect.bottom() - b)], stroke);
                    // Bottom-right
                    painter.line_segment([rect.right_bottom(), Pos2::new(rect.right() - b, rect.bottom())], stroke);
                    painter.line_segment([rect.right_bottom(), Pos2::new(rect.right(), rect.bottom() - b)], stroke);
                    // Thin outer frame
                    painter.rect_stroke(
                        rect,
                        0.0,
                        Stroke::new(1.5_f32, Color32::from_rgba_unmultiplied(20, 220, 60, 180)),
                        StrokeKind::Inside,
                    );

                    // 10px 8-way resize border + interior move (matching StageResizeMoveUtil)
                    let border = 10.0;
                    let pointer = ctx.input(|i| i.pointer.hover_pos());
                    let mut resize_dir: Option<ResizeDirection> = None;
                    if let Some(p) = pointer {
                        let left = p.x < rect.left() + border;
                        let right = p.x > rect.right() - border;
                        let top = p.y < rect.top() + border;
                        let bottom = p.y > rect.bottom() - border;
                        resize_dir = match (left, right, top, bottom) {
                            (true, _, true, _) => Some(ResizeDirection::NorthWest),
                            (_, true, true, _) => Some(ResizeDirection::NorthEast),
                            (true, _, _, true) => Some(ResizeDirection::SouthWest),
                            (_, true, _, true) => Some(ResizeDirection::SouthEast),
                            (true, _, _, _) => Some(ResizeDirection::West),
                            (_, true, _, _) => Some(ResizeDirection::East),
                            (_, _, true, _) => Some(ResizeDirection::North),
                            (_, _, _, true) => Some(ResizeDirection::South),
                            _ => None,
                        };
                    }

                    // Bottom-center Capture button
                    let btn_rect = Rect::from_center_size(
                        Pos2::new(rect.center().x, rect.bottom() - 36.0),
                        Vec2::new(120.0, 34.0),
                    );
                    let capture_clicked = ui
                        .put(
                            btn_rect,
                            egui::Button::new(
                                egui::RichText::new("Capture")
                                    .size(18.0)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(Color32::from_rgb(35, 130, 55)),
                        )
                        .clicked()
                        || ctx.input(|i| i.key_pressed(Key::Enter));

                    if capture_clicked {
                        let ppp = ctx.pixels_per_point();
                        let outer = ctx.input(|i| i.viewport().outer_rect);
                        if let Some(r) = outer {
                            let phys_x = (r.min.x * ppp).round() as i32;
                            let phys_y = (r.min.y * ppp).round() as i32;
                            let phys_w = (r.width() * ppp).round().max(1.0) as u32;
                            let phys_h = (r.height() * ppp).round().max(1.0) as u32;
                            let saved_geom = WindowGeometry {
                                x: r.min.x,
                                y: r.min.y,
                                width: r.width(),
                                height: r.height(),
                            };
                            self.captured_rect = Some((
                                PendingScreenCapture {
                                    x: phys_x,
                                    y: phys_y,
                                    width: phys_w,
                                    height: phys_h,
                                    frames_to_wait: 3,
                                },
                                saved_geom,
                            ));
                        }
                        self.open = false;
                        return;
                    }

                    // Handle window resize / drag when not pressing the Capture button
                    let over_btn = pointer.map(|p| btn_rect.contains(p)).unwrap_or(false);
                    if !over_btn {
                        let cursor = match resize_dir {
                            Some(ResizeDirection::NorthWest) | Some(ResizeDirection::SouthEast) => {
                                CursorIcon::ResizeNwSe
                            }
                            Some(ResizeDirection::NorthEast) | Some(ResizeDirection::SouthWest) => {
                                CursorIcon::ResizeNeSw
                            }
                            Some(ResizeDirection::West) | Some(ResizeDirection::East) => {
                                CursorIcon::ResizeHorizontal
                            }
                            Some(ResizeDirection::North) | Some(ResizeDirection::South) => {
                                CursorIcon::ResizeVertical
                            }
                            None => CursorIcon::Move,
                        };
                        ctx.set_cursor_icon(cursor);

                        let bg_resp = ui.interact(rect, ui.id().with("region_bg"), Sense::drag());
                        if bg_resp.drag_started() {
                            if let Some(dir) = resize_dir {
                                ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
                            } else {
                                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                            }
                        }
                    }
                });
        });

        !self.open
    }
}
