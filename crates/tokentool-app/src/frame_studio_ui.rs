use crate::state::rgba_to_texture;
use egui::{Color32, Pos2, Rect, RichText, Stroke, StrokeKind, TextureHandle, Vec2};
use std::path::{Path, PathBuf};
use tokentool_core::{
    clean_file_name, generate_procedural_overlay, write_tokentool_psd, FrameFillStyle, FrameShape,
    LoadedOverlay, ProceduralFrameSpec,
};

pub enum FrameStudioAction {
    ApplyOverlay(LoadedOverlay),
    SavedOverlay {
        path: PathBuf,
        overlay: LoadedOverlay,
    },
}

pub struct FrameStudioState {
    pub spec: ProceduralFrameSpec,
    pub open: bool,
    cached_overlay: Option<LoadedOverlay>,
    preview_tex: Option<TextureHandle>,
    dirty: bool,
    status: Option<String>,
}

impl FrameStudioState {
    pub fn new() -> Self {
        Self {
            spec: ProceduralFrameSpec::default(),
            open: true,
            cached_overlay: None,
            preview_tex: None,
            dirty: true,
            status: None,
        }
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        custom_overlays_dir: &Path,
        checker_tex: Option<&TextureHandle>,
    ) -> Option<FrameStudioAction> {
        let mut action = None;

        if self.dirty {
            let mut preview_spec = self.spec.clone();
            preview_spec.size = preview_spec.size.min(256);
            let ov = generate_procedural_overlay(&preview_spec);
            self.preview_tex = Some(rgba_to_texture(ctx, "frame_studio_preview", &ov.overlay_rgba));
            self.cached_overlay = Some(ov);
            self.dirty = false;
        }

        let mut open = self.open;
        egui::Window::new("Procedural Vector Frame Studio")
            .id(egui::Id::new("frame_studio_window"))
            .open(&mut open)
            .default_size(Vec2::new(640.0, 470.0))
            .min_size(Vec2::new(540.0, 400.0))
            .resizable(true)
            .collapsible(true)
            .show(ctx, |ui| {
                // Top Preset Bar
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Presets:").strong());
                    for (label, preset) in ProceduralFrameSpec::all_presets() {
                        if ui.small_button(label).clicked() {
                            self.spec = preset;
                            self.dirty = true;
                        }
                    }
                });
                ui.separator();

                ui.columns(2, |cols| {
                    // Left column: live checkerboard preview + action buttons
                    cols[0].vertical_centered(|ui| {
                        let side = 240.0f32;
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(side), egui::Sense::hover());
                        let painter = ui.painter_at(rect);
                        if let Some(chk) = checker_tex {
                            let uv = Rect::from_min_max(
                                Pos2::ZERO,
                                Pos2::new(rect.width() / 16.0, rect.height() / 16.0),
                            );
                            painter.image(chk.id(), rect, uv, Color32::WHITE);
                        } else {
                            painter.rect_filled(rect, 4.0, Color32::from_gray(42));
                        }
                        if let Some(ref tex) = self.preview_tex {
                            painter.image(
                                tex.id(),
                                rect,
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                        painter.rect_stroke(
                            rect,
                            4.0,
                            Stroke::new(1.0_f32, Color32::from_gray(110)),
                            StrokeKind::Inside,
                        );

                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.label("Name:");
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut self.spec.name)
                                        .desired_width(160.0),
                                )
                                .changed()
                            {
                                self.spec.name = clean_file_name(&self.spec.name);
                            }
                        });
                        ui.add_space(6.0);

                        ui.horizontal(|ui| {
                            if ui
                                .button(RichText::new("Apply to Canvas").strong())
                                .on_hover_text("Use this generated frame right now on the active token")
                                .clicked()
                            {
                                let full_ov = generate_procedural_overlay(&self.spec);
                                action = Some(FrameStudioAction::ApplyOverlay(full_ov));
                                self.status = Some("Applied procedural frame to active canvas.".to_string());
                            }
                            if ui
                                .button("Save to Overlays (.psd)")
                                .on_hover_text("Write a TokenTool-compatible 2-layer .psd into Custom overlays")
                                .clicked()
                            {
                                let full_ov = generate_procedural_overlay(&self.spec);
                                let stem = if self.spec.name.trim().is_empty() {
                                    "Custom_Frame".to_string()
                                } else {
                                    clean_file_name(&self.spec.name)
                                };
                                let path = custom_overlays_dir.join(format!("{stem}.psd"));
                                match write_tokentool_psd(&full_ov, &path) {
                                    Ok(()) => {
                                        self.status = Some(format!(
                                            "Saved 2-layer PSD: Custom/{stem}.psd"
                                        ));
                                        action = Some(FrameStudioAction::SavedOverlay {
                                            path,
                                            overlay: full_ov,
                                        });
                                    }
                                    Err(e) => {
                                        self.status = Some(format!("Save failed: {e}"));
                                    }
                                }
                            }
                        });

                        if let Some(ref msg) = self.status {
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(msg)
                                    .small()
                                    .color(Color32::from_rgb(130, 220, 155)),
                            );
                        }
                    });

                    // Right column: parametric controls
                    egui::ScrollArea::vertical()
                        .id_salt("frame_studio_controls")
                        .show(&mut cols[1], |ui| {
                            let mut changed = false;

                            ui.horizontal(|ui| {
                                ui.label("Shape:");
                                egui::ComboBox::from_id_salt("frame_shape_cb")
                                    .selected_text(self.spec.shape.label())
                                    .show_ui(ui, |ui| {
                                        for s in FrameShape::ALL {
                                            if ui
                                                .selectable_value(&mut self.spec.shape, s, s.label())
                                                .changed()
                                            {
                                                changed = true;
                                            }
                                        }
                                    });
                            });

                            ui.horizontal(|ui| {
                                ui.label("Style:");
                                egui::ComboBox::from_id_salt("frame_style_cb")
                                    .selected_text(self.spec.fill_style.label())
                                    .show_ui(ui, |ui| {
                                        for st in FrameFillStyle::ALL {
                                            if ui
                                                .selectable_value(
                                                    &mut self.spec.fill_style,
                                                    st,
                                                    st.label(),
                                                )
                                                .changed()
                                            {
                                                changed = true;
                                            }
                                        }
                                    });
                            });

                            ui.horizontal(|ui| {
                                ui.label("Output px:");
                                for sz in [256u32, 512, 1024] {
                                    if ui
                                        .selectable_value(&mut self.spec.size, sz, format!("{sz}"))
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                }
                            });

                            ui.separator();
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut self.spec.ring_thickness, 0.04..=0.28)
                                        .text("Thickness"),
                                )
                                .changed();

                            if self.spec.shape == FrameShape::RoundedSquare {
                                changed |= ui
                                    .add(
                                        egui::Slider::new(
                                            &mut self.spec.corner_radius,
                                            0.05..=0.48,
                                        )
                                        .text("Corner Radius"),
                                    )
                                    .changed();
                            }

                            if matches!(
                                self.spec.fill_style,
                                FrameFillStyle::LinearGradient
                                    | FrameFillStyle::MetallicBevel
                                    | FrameFillStyle::NeonGlow
                            ) {
                                changed |= ui
                                    .add(
                                        egui::Slider::new(
                                            &mut self.spec.gradient_angle_deg,
                                            0.0..=360.0,
                                        )
                                        .suffix("°")
                                        .text("Angle"),
                                    )
                                    .changed();
                            }

                            ui.separator();
                            ui.horizontal(|ui| {
                                ui.label("Primary:");
                                changed |= color_btn(ui, &mut self.spec.primary_color);
                                ui.label("Secondary:");
                                changed |= color_btn(ui, &mut self.spec.secondary_color);
                            });

                            ui.separator();
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut self.spec.outer_stroke_px, 0.0..=10.0)
                                        .text("Outer Stroke"),
                                )
                                .changed();
                            if self.spec.outer_stroke_px > 0.1 {
                                ui.horizontal(|ui| {
                                    ui.label("Outer Color:");
                                    changed |= color_btn(ui, &mut self.spec.outer_stroke_color);
                                });
                            }

                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut self.spec.inner_stroke_px, 0.0..=10.0)
                                        .text("Inner Stroke"),
                                )
                                .changed();
                            if self.spec.inner_stroke_px > 0.1 {
                                ui.horizontal(|ui| {
                                    ui.label("Inner Color:");
                                    changed |= color_btn(ui, &mut self.spec.inner_stroke_color);
                                });
                            }

                            ui.separator();
                            changed |= ui
                                .checkbox(&mut self.spec.double_ring, "Decorative Double Ring")
                                .changed();
                            changed |= ui
                                .checkbox(&mut self.spec.drop_shadow, "Baked Drop Shadow")
                                .changed();

                            if changed {
                                self.dirty = true;
                            }
                        });
                });
            });

        self.open = open;
        action
    }
}

fn color_btn(ui: &mut egui::Ui, rgba: &mut [u8; 4]) -> bool {
    let mut c = Color32::from_rgba_unmultiplied(rgba[0], rgba[1], rgba[2], rgba[3]);
    let resp = egui::color_picker::color_edit_button_srgba(
        ui,
        &mut c,
        egui::color_picker::Alpha::OnlyBlend,
    );
    if resp.changed() {
        *rgba = [c.r(), c.g(), c.b(), c.a()];
        true
    } else {
        false
    }
}
