use crate::icons::{AppIcon, IconAtlas};
use crate::texture_util::rgba_to_texture;
use crate::theme;
use crate::widgets;
use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2};
use image::{Rgba, RgbaImage};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use tokentool_core::{
    clean_file_name, compose_token_with_masks, generate_procedural_overlay,
    strip_invalid_filename_chars, FrameFillStyle, FrameShape, LoadedOverlay, PortraitMasks,
    ProceduralFrameSpec, TokenComposition,
};
#[cfg(target_arch = "wasm32")]
use tokentool_core::encode_tokentool_psd_bytes;
#[cfg(not(target_arch = "wasm32"))]
use tokentool_core::write_tokentool_psd;

pub enum FrameStudioAction {
    ApplyOverlay(LoadedOverlay),
    SavedOverlay {
        path: PathBuf,
        overlay: LoadedOverlay,
        psd_bytes: Option<Vec<u8>>,
    },
}

pub struct FrameStudioState {
    pub spec: ProceduralFrameSpec,
    pub preview_with_portrait: bool,
    preview_tex: Option<TextureHandle>,
    composite_tex: Option<TextureHandle>,
    mask_tex: Option<TextureHandle>,
    last_input_hash: u64,
    dirty: bool,
    status: Option<String>,
}

impl FrameStudioState {
    pub fn new() -> Self {
        Self {
            spec: ProceduralFrameSpec::default(),
            preview_with_portrait: true,
            preview_tex: None,
            composite_tex: None,
            mask_tex: None,
            last_input_hash: 0,
            dirty: true,
            status: None,
        }
    }

    fn compute_input_hash(
        comp: &TokenComposition,
        portrait: Option<&RgbaImage>,
        background: Option<&RgbaImage>,
        masks: Option<&PortraitMasks>,
    ) -> u64 {
        let mut h = DefaultHasher::new();
        if let Some(p) = portrait {
            (p.as_raw().as_ptr() as usize).hash(&mut h);
            p.dimensions().hash(&mut h);
        }
        if let Some(b) = background {
            (b.as_raw().as_ptr() as usize).hash(&mut h);
            b.dimensions().hash(&mut h);
        }
        if let Some(m) = masks {
            if let Some(ref em) = m.erase_mask {
                (em.as_raw().as_ptr() as usize).hash(&mut h);
                em.dimensions().hash(&mut h);
                for &b in em.as_raw().iter().step_by(257) {
                    b.hash(&mut h);
                }
            }
            if let Some(ref pm) = m.popout_mask {
                (pm.as_raw().as_ptr() as usize).hash(&mut h);
                pm.dimensions().hash(&mut h);
                for &b in pm.as_raw().iter().step_by(257) {
                    b.hash(&mut h);
                }
            }
        }
        comp.overlay_width.hash(&mut h);
        comp.overlay_height.hash(&mut h);
        comp.clip_portrait.hash(&mut h);
        comp.overlay_use_as_base.hash(&mut h);
        comp.background_color.hash(&mut h);
        for tf in [&comp.portrait_transform, &comp.background_transform] {
            tf.scale.to_bits().hash(&mut h);
            tf.translate_x.to_bits().hash(&mut h);
            tf.translate_y.to_bits().hash(&mut h);
            tf.rotation_deg.to_bits().hash(&mut h);
            tf.flip_x.hash(&mut h);
            tf.flip_y.hash(&mut h);
        }
        let fx = &comp.portrait_effects;
        fx.grayscale.hash(&mut h);
        fx.invert.hash(&mut h);
        fx.brightness.to_bits().hash(&mut h);
        fx.contrast.to_bits().hash(&mut h);
        fx.saturation.to_bits().hash(&mut h);
        fx.hue_shift_deg.to_bits().hash(&mut h);
        fx.opacity.to_bits().hash(&mut h);
        fx.blur_radius.to_bits().hash(&mut h);
        fx.glow_level.to_bits().hash(&mut h);
        fx.tint_color.hash(&mut h);
        fx.outer_shadow_opacity.to_bits().hash(&mut h);
        fx.outer_shadow_blur.to_bits().hash(&mut h);
        comp.badge.enabled.hash(&mut h);
        comp.badge.text.hash(&mut h);
        (comp.badge.corner as u8).hash(&mut h);
        comp.badge.size_ratio.to_bits().hash(&mut h);
        comp.badge.bg_color.hash(&mut h);
        comp.badge.text_color.hash(&mut h);
        comp.badge.outline_color.hash(&mut h);
        h.finish()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show_embedded(
        &mut self,
        ui: &mut Ui,
        icons: &mut IconAtlas,
        i18n: &tokentool_assets::I18n,
        custom_overlays_dir: &Path,
        checker_tex: Option<&TextureHandle>,
        comp: &TokenComposition,
        portrait: Option<&RgbaImage>,
        background: Option<&RgbaImage>,
        masks: Option<&PortraitMasks>,
    ) -> Option<FrameStudioAction> {
        let ctx = ui.ctx().clone();
        let mut action = None;

        let input_hash = Self::compute_input_hash(comp, portrait, background, masks);
        if input_hash != self.last_input_hash {
            self.last_input_hash = input_hash;
            self.dirty = true;
        }

        if self.dirty || self.preview_tex.is_none() {
            let mut preview_spec = self.spec.clone();
            let preview_sz = self.spec.size.min(256);
            let stroke_scale = preview_sz as f32 / self.spec.size.max(1) as f32;
            preview_spec.size = preview_sz;
            preview_spec.outer_stroke_px *= stroke_scale;
            preview_spec.inner_stroke_px *= stroke_scale;
            let ov = generate_procedural_overlay(&preview_spec);
            self.preview_tex = Some(rgba_to_texture(&ctx, "frame_studio_preview", &ov.overlay_rgba));

            // Magenta Layer 2 PSD mask preview
            let (mw, mh) = ov.mask_alpha.dimensions();
            let mut mask_rgba = RgbaImage::from_pixel(mw, mh, Rgba([0, 0, 0, 0]));
            for y in 0..mh {
                for x in 0..mw {
                    let a = ov.mask_alpha.get_pixel(x, y)[0];
                    if a > 0 {
                        mask_rgba.put_pixel(x, y, Rgba([235, 45, 220, a]));
                    }
                }
            }
            self.mask_tex = Some(rgba_to_texture(&ctx, "frame_studio_mask", &mask_rgba));

            // Portrait-aware composite preview preserving non-square aspect and scaled blurs
            let mut pcomp = comp.clone();
            pcomp.overlay_tint = tokentool_core::OverlayTint::default();
            pcomp.overlay_opacity = comp.overlay_opacity;
            let max_dim = comp.overlay_width.max(comp.overlay_height).max(1) as f64;
            let scale = 256.0 / max_dim;
            pcomp.overlay_width = ((comp.overlay_width as f64) * scale).round().max(16.0) as u32;
            pcomp.overlay_height = ((comp.overlay_height as f64) * scale).round().max(16.0) as u32;
            pcomp.portrait_transform.scale *= scale;
            pcomp.portrait_transform.translate_x *= scale;
            pcomp.portrait_transform.translate_y *= scale;
            pcomp.background_transform.scale *= scale;
            pcomp.background_transform.translate_x *= scale;
            pcomp.background_transform.translate_y *= scale;
            pcomp.portrait_effects.blur_radius *= scale as f32;
            pcomp.portrait_effects.outer_shadow_blur *= scale as f32;
            pcomp.overlay_tint.inner_shadow_blur *= scale as f32;
            let comp_img = compose_token_with_masks(
                &pcomp,
                Some(&ov),
                background,
                portrait,
                masks,
                (pcomp.overlay_width, pcomp.overlay_height),
            );
            self.composite_tex = Some(rgba_to_texture(&ctx, "frame_studio_composite", &comp_img));

            self.dirty = false;
        }

        let total_rect = ui.available_rect_before_wrap();
        let right_w = 332.0_f32.min(total_rect.width() * 0.40);
        let left_w = (total_rect.width() - right_w).max(320.0);

        let left_rect = Rect::from_min_size(total_rect.min, Vec2::new(left_w, total_rect.height()));
        let right_rect = Rect::from_min_size(
            Pos2::new(left_rect.right(), total_rect.top()),
            Vec2::new(right_w, total_rect.height()),
        );

        // Divider hairline
        ui.painter().rect_filled(right_rect, 0.0, theme::BG_PANEL);
        ui.painter().line_segment(
            [right_rect.left_top(), right_rect.left_bottom()],
            Stroke::new(1.0_f32, theme::DIVIDER),
        );

        // LEFT / CENTER: Presets strip + Portrait-Aware Live Stage + Layer 2 PSD Mask Card
        let mut left_ui = ui.new_child(egui::UiBuilder::new().max_rect(left_rect));
        egui::Frame::NONE
            .fill(theme::BG_PANEL)
            .stroke(Stroke::new(1.0_f32, theme::DIVIDER))
            .inner_margin(egui::Margin::symmetric(12, 6))
            .show(&mut left_ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(i18n.t("PRESETS"))
                            .size(10.0)
                            .strong()
                            .color(theme::TEXT_MUTED),
                    );
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for (label, preset) in ProceduralFrameSpec::all_presets() {
                        if widgets::desktop_button(ui, label, self.spec.name == preset.name)
                            .clicked()
                        {
                            self.spec = preset;
                            self.dirty = true;
                        }
                    }
                });
            });

        egui::ScrollArea::vertical()
            .id_salt("frame_studio_stage_scroll")
            .auto_shrink([false, false])
            .show(&mut left_ui, |ui| {
                egui::Frame::NONE
                    .inner_margin(egui::Margin::same(18))
                    .show(ui, |ui| {
                ui.horizontal(|ui| {
                    egui::Frame::NONE
                        .fill(theme::BG_INPUT)
                        .stroke(Stroke::new(1.0_f32, theme::DIVIDER))
                        .corner_radius(theme::RADIUS)
                        .inner_margin(egui::Margin::same(1))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 1.0;
                                if widgets::segmented_item(
                                    ui,
                                    i18n.t("With Active Portrait"),
                                    self.preview_with_portrait,
                                    122.0,
                                )
                                .clicked()
                                {
                                    self.preview_with_portrait = true;
                                }
                                if widgets::segmented_item(
                                    ui,
                                    i18n.t("Frame Only"),
                                    !self.preview_with_portrait,
                                    96.0,
                                )
                                .clicked()
                                {
                                    self.preview_with_portrait = false;
                                }
                            });
                        });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{}x{} px  •  2-Layer PSD", self.spec.size, self.spec.size))
                                .size(10.5)
                                .monospace()
                                .color(theme::TEXT_DIM),
                        );
                    });
                });

                ui.add_space(16.0);

                // Side-by-side Live Composite Preview + Layer 2 Mask Preview
                ui.horizontal_top(|ui| {
                    let avail = ui.available_width();
                    let main_side = (avail * 0.56).clamp(210.0, 320.0);
                    let mask_side = (avail * 0.34).clamp(140.0, 210.0);

                    ui.add_space(((avail - main_side - mask_side - 24.0) * 0.5).max(0.0));

                    // Main live frame/portrait card
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(if self.preview_with_portrait {
                                i18n.t("LIVE COMPOSITE PREVIEW")
                            } else {
                                i18n.t("LAYER 1 — FRAME OVERLAY")
                            })
                            .size(10.0)
                            .strong()
                            .color(theme::TEXT_DIM),
                        );
                        ui.add_space(4.0);
                        let (rect, _) =
                            ui.allocate_exact_size(Vec2::splat(main_side), Sense::hover());
                        let painter = ui.painter_at(rect);
                        if let Some(chk) = checker_tex {
                            let uv = Rect::from_min_max(
                                Pos2::ZERO,
                                Pos2::new(rect.width() / 16.0, rect.height() / 16.0),
                            );
                            painter.image(chk.id(), rect, uv, Color32::WHITE);
                        } else {
                            painter.rect_filled(rect, theme::RADIUS, theme::BG_CONTROL);
                        }
                        let tex_opt = if self.preview_with_portrait && portrait.is_some() {
                            self.composite_tex.as_ref()
                        } else {
                            self.preview_tex.as_ref()
                        };
                        if let Some(tex) = tex_opt {
                            painter.image(
                                tex.id(),
                                rect.shrink(10.0),
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                        painter.rect_stroke(
                            rect,
                            theme::RADIUS,
                            Stroke::new(1.0_f32, theme::STROKE),
                            StrokeKind::Inside,
                        );
                    });

                    ui.add_space(20.0);

                    // Layer 2 Magenta Mask Preview card
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(i18n.t("LAYER 2 — PSD MASK"))
                                .size(10.0)
                                .strong()
                                .color(theme::TEXT_DIM),
                        );
                        ui.add_space(4.0);
                        let (rect, _) =
                            ui.allocate_exact_size(Vec2::splat(mask_side), Sense::hover());
                        let painter = ui.painter_at(rect);
                        painter.rect_filled(rect, theme::RADIUS, theme::BG_INPUT);
                        if let Some(ref tex) = self.mask_tex {
                            painter.image(
                                tex.id(),
                                rect.shrink(8.0),
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                        painter.rect_stroke(
                            rect,
                            theme::RADIUS,
                            Stroke::new(1.0_f32, theme::DIVIDER),
                            StrokeKind::Inside,
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(i18n.t(
                                "Magenta exterior clips portraits\nautomatically in TokenTool & PSD.",
                            ))
                            .size(10.0)
                            .color(theme::TEXT_MUTED),
                        );
                    });
                });

                ui.add_space(20.0);

                // Name + Apply / Save bar
                egui::Frame::NONE
                    .fill(theme::BG_PANEL)
                    .stroke(Stroke::new(1.0_f32, theme::DIVIDER))
                    .corner_radius(theme::RADIUS)
                    .inner_margin(egui::Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(i18n.t("Frame Name"))
                                    .size(11.0)
                                    .color(theme::TEXT_DIM),
                            );
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut self.spec.name)
                                        .desired_width(190.0),
                                )
                                .changed()
                            {
                                self.spec.name = strip_invalid_filename_chars(&self.spec.name);
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if widgets::icon_text_button(
                                    ui,
                                    icons,
                                    AppIcon::Disk,
                                    i18n.t("Save Custom .psd"),
                                    false,
                                    true,
                                    true,
                                )
                                .on_hover_text(i18n.t(
                                    "Write a 2-layer TokenTool PSD into your Custom overlays folder",
                                ))
                                .clicked()
                                {
                                    let full_ov = generate_procedural_overlay(&self.spec);
                                    let cleaned = clean_file_name(&self.spec.name);
                                    let stem = if cleaned.is_empty() {
                                        "Custom_Frame".to_string()
                                    } else {
                                        cleaned
                                    };
                                    let path = tokentool_core::unique_file_path(
                                        custom_overlays_dir,
                                        &stem,
                                        "psd",
                                    );
                                    let saved_stem = path
                                        .file_stem()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or(&stem)
                                        .to_string();
                                    #[cfg(target_arch = "wasm32")]
                                    {
                                        let psd_bytes = encode_tokentool_psd_bytes(&full_ov);
                                        let fname = format!("{saved_stem}.psd");
                                        match tokentool_platform::download_bytes(
                                            &fname,
                                            "application/octet-stream",
                                            &psd_bytes,
                                        ) {
                                            Ok(()) => {
                                                self.status = Some(format!(
                                                    "Added '{saved_stem}' to Custom library & downloaded {fname}"
                                                ));
                                            }
                                            Err(e) => {
                                                self.status = Some(format!(
                                                    "Added '{saved_stem}' (download failed: {e})"
                                                ));
                                            }
                                        }
                                        action = Some(FrameStudioAction::SavedOverlay {
                                            path,
                                            overlay: full_ov,
                                            psd_bytes: Some(psd_bytes),
                                        });
                                    }
                                    #[cfg(not(target_arch = "wasm32"))]
                                    match write_tokentool_psd(&full_ov, &path) {
                                        Ok(()) => {
                                            self.status = Some(format!(
                                                "Saved 2-layer PSD: Custom/{saved_stem}.psd"
                                            ));
                                            action = Some(FrameStudioAction::SavedOverlay {
                                                path,
                                                overlay: full_ov,
                                                psd_bytes: None,
                                            });
                                        }
                                        Err(e) => {
                                            self.status = Some(format!("Save failed: {e}"));
                                        }
                                    }
                                }

                                if widgets::icon_text_button(
                                    ui,
                                    icons,
                                    AppIcon::Check,
                                    i18n.t("Apply to Canvas"),
                                    false,
                                    false,
                                    true,
                                )
                                .clicked()
                                {
                                    let full_ov = generate_procedural_overlay(&self.spec);
                                    action = Some(FrameStudioAction::ApplyOverlay(full_ov));
                                    self.status = Some(
                                        i18n.t("Applied procedural frame to active canvas.")
                                            .to_string(),
                                    );
                                }
                            });
                        });

                        if let Some(ref msg) = self.status {
                            ui.add_space(4.0);
                            ui.label(RichText::new(msg).size(10.5).color(theme::status_color(msg)));
                        }
                    });
            });
            });

        // RIGHT INSPECTOR: Shape icons, Fill Style, Dimensions, Colors, Strokes
        let mut right_ui = ui.new_child(egui::UiBuilder::new().max_rect(right_rect));
        widgets::panel_header(&mut right_ui, i18n.t("FRAME PARAMETERS"), |ui| {
            ui.label(
                RichText::new(i18n.t(self.spec.shape.label()))
                    .size(10.0)
                    .color(theme::TEXT_MUTED),
            );
        });

        let mut changed = false;
        egui::ScrollArea::vertical()
            .id_salt("frame_studio_right_scroll")
            .auto_shrink([false, false])
            .show(&mut right_ui, |ui| {
                widgets::collapsible_section(
                    ui,
                    "fs_shape",
                    i18n.t("Geometry & Shape"),
                    true,
                    |ui| {
                        // 6 Spectrum shape icons in one clean row
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let shapes = [
                                (FrameShape::Circle, AppIcon::ShapeCircle),
                                (FrameShape::RoundedSquare, AppIcon::ShapeSq),
                                (FrameShape::Hexagon, AppIcon::ShapeHex),
                                (FrameShape::Octagon, AppIcon::ShapeOct),
                                (FrameShape::Diamond, AppIcon::ShapeDiam),
                                (FrameShape::Shield, AppIcon::ShapeShield),
                            ];
                            for (sh, ico) in shapes {
                                if widgets::icon_button(
                                    ui,
                                    icons,
                                    ico,
                                    36.0,
                                    18.0,
                                    self.spec.shape == sh,
                                    true,
                                    i18n.t(sh.label()),
                                )
                                .clicked()
                                {
                                    self.spec.shape = sh;
                                    changed = true;
                                }
                            }
                        });

                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(i18n.t("Output Size"))
                                    .size(11.0)
                                    .color(theme::TEXT_DIM),
                            );
                            for sz in [256u32, 512, 1024] {
                                if widgets::desktop_button(ui, &format!("{sz}px"), self.spec.size == sz)
                                    .clicked()
                                {
                                    self.spec.size = sz;
                                    changed = true;
                                }
                            }
                        });

                        ui.add_space(5.0);
                        let mut thick = self.spec.ring_thickness * 100.0;
                        if widgets::scrub_bar_f32(
                            ui,
                            "fs_thick",
                            i18n.t("Border Thickness"),
                            &mut thick,
                            4.0..=28.0,
                            "%",
                            1,
                        ) {
                            self.spec.ring_thickness = (thick / 100.0).clamp(0.04, 0.28);
                            changed = true;
                        }

                        if self.spec.shape == FrameShape::RoundedSquare {
                            ui.add_space(4.0);
                            let mut cr = self.spec.corner_radius * 100.0;
                            if widgets::scrub_bar_f32(
                                ui,
                                "fs_cr",
                                i18n.t("Corner Radius"),
                                &mut cr,
                                5.0..=48.0,
                                "%",
                                0,
                            ) {
                                self.spec.corner_radius = (cr / 100.0).clamp(0.05, 0.48);
                                changed = true;
                            }
                        }
                    },
                );

                widgets::collapsible_section(
                    ui,
                    "fs_material",
                    i18n.t("Material & Fill"),
                    true,
                    |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for st in FrameFillStyle::ALL {
                                if widgets::desktop_button(
                                    ui,
                                    i18n.t(st.label()),
                                    self.spec.fill_style == st,
                                )
                                .clicked()
                                {
                                    self.spec.fill_style = st;
                                    changed = true;
                                }
                            }
                        });

                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(i18n.t("Primary"))
                                    .size(11.0)
                                    .color(theme::TEXT_DIM),
                            );
                            changed |= color_btn(ui, &mut self.spec.primary_color);
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new(i18n.t("Secondary"))
                                    .size(11.0)
                                    .color(theme::TEXT_DIM),
                            );
                            changed |= color_btn(ui, &mut self.spec.secondary_color);
                        });

                        if matches!(
                            self.spec.fill_style,
                            FrameFillStyle::LinearGradient
                                | FrameFillStyle::MetallicBevel
                                | FrameFillStyle::NeonGlow
                        ) {
                            ui.add_space(5.0);
                            changed |= widgets::scrub_bar_f32(
                                ui,
                                "fs_angle",
                                i18n.t("Gradient / Bevel Angle"),
                                &mut self.spec.gradient_angle_deg,
                                0.0..=360.0,
                                "°",
                                0,
                            );
                        }
                    },
                );

                widgets::collapsible_section(
                    ui,
                    "fs_rims",
                    i18n.t("Strokes & Detailing"),
                    true,
                    |ui| {
                        changed |= widgets::scrub_bar_f32(
                            ui,
                            "fs_outer_s",
                            i18n.t("Outer Stroke"),
                            &mut self.spec.outer_stroke_px,
                            0.0..=10.0,
                            "px",
                            1,
                        );
                        if self.spec.outer_stroke_px > 0.1 {
                            ui.add_space(3.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(i18n.t("Outer Color"))
                                        .size(11.0)
                                        .color(theme::TEXT_DIM),
                                );
                                changed |= color_btn(ui, &mut self.spec.outer_stroke_color);
                            });
                        }

                        ui.add_space(5.0);
                        changed |= widgets::scrub_bar_f32(
                            ui,
                            "fs_inner_s",
                            i18n.t("Inner Stroke"),
                            &mut self.spec.inner_stroke_px,
                            0.0..=10.0,
                            "px",
                            1,
                        );
                        if self.spec.inner_stroke_px > 0.1 {
                            ui.add_space(3.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(i18n.t("Inner Color"))
                                        .size(11.0)
                                        .color(theme::TEXT_DIM),
                                );
                                changed |= color_btn(ui, &mut self.spec.inner_stroke_color);
                            });
                        }

                        ui.add_space(6.0);
                        changed |= ui
                            .checkbox(&mut self.spec.double_ring, i18n.t("Decorative Double Ring"))
                            .changed();
                        changed |= ui
                            .checkbox(&mut self.spec.drop_shadow, i18n.t("Baked Drop Shadow"))
                            .changed();
                    },
                );
            });

        if changed {
            self.dirty = true;
        }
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
