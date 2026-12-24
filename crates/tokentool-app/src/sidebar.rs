use crate::state::{AccordionSection, OverlayDirNode, TokenToolApp};
use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};
use std::path::PathBuf;
use tokentool_core::{
    clean_file_name, step_overlay_size, BadgeCorner, MapPreviewStyle, OutputImageFormat,
    OverlayTint, StylePreset, FACTION_TINT_SWATCHES, GRID_BASE_DPI_PRESETS, GRID_SIZE_PRESETS,
    MAX_OVERLAY_SIZE, MIN_OVERLAY_SIZE,
};

pub fn draw_right_sidebar(app: &mut TokenToolApp, ui: &mut Ui) {
    // 1. Top Token Preview box (200x200 checkered, 190x190 preview image, drag-out source)
    ui.vertical_centered(|ui| {
        let box_size = Vec2::splat(200.0);
        let (rect, response) = ui.allocate_exact_size(box_size, Sense::click_and_drag());
        let painter = ui.painter_at(rect);

        let checker = app.ensure_checker_texture(ui.ctx());
        let uv = Rect::from_min_max(
            Pos2::ZERO,
            Pos2::new(rect.width() / 20.0, rect.height() / 20.0),
        );
        painter.image(checker.id(), rect, uv, Color32::WHITE);

        if let Some(ref tex) = app.preview_tex {
            let sz = tex.size_vec2();
            if sz.x > 0.0 && sz.y > 0.0 {
                let scale = (190.0 / sz.x).min(190.0 / sz.y);
                let draw_sz = sz * scale;
                let img_rect = Rect::from_center_size(rect.center(), draw_sz);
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
            0.0,
            Stroke::new(2.0_f32, Color32::BLACK),
            StrokeKind::Inside,
        );

        let hovered_tip = response.on_hover_text(
            "Drag token out to Explorer, MapTool, Foundry, or Discord.\nLeft-drag = token image, Right-drag = portrait bitmap.",
        );
        if hovered_tip.drag_started_by(egui::PointerButton::Primary) {
            app.start_token_drag_out(ui.ctx(), false);
        } else if hovered_tip.drag_started_by(egui::PointerButton::Secondary) {
            app.start_token_drag_out(ui.ctx(), true);
        }

        // Dimensions + estimated output file size + Map Preview toggle
        ui.horizontal(|ui| {
            let est_label = match app.preview_est_bytes {
                Some(b) if b >= 1024 * 1024 => format!("{:.1} MB", b as f64 / (1024.0 * 1024.0)),
                Some(b) => format!("~{} KB", (b / 1024).max(1)),
                None => String::new(),
            };
            ui.weak(format!(
                "{}x{} {} {}",
                app.config.composition.overlay_width,
                app.config.composition.overlay_height,
                app.config.save_options.token_format.extension().to_uppercase(),
                est_label
            ));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.toggle_value(&mut app.config.show_map_preview, "Map View")
                    .on_hover_text("Toggle life-size 70px / 140px VTT battle-map scale preview");
            });
        });

        // Optional Life-Size VTT Battle-Map Scale Preview
        if app.config.show_map_preview {
            draw_map_scale_preview(app, ui);
        }

        ui.add_space(3.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!app.dialog_in_flight, egui::Button::new("Save As..."))
                .clicked()
            {
                app.save_token_dialog(ui.ctx());
            }
            if ui.button("Copy").clicked() {
                app.copy_token_to_clipboard(ui.ctx());
            }
            if ui.button("Paste").clicked() {
                app.paste_from_clipboard(ui.ctx());
            }
        });
    });

    ui.separator();

    // 2. 4-Pane Accordion matching TokenTool.fxml
    draw_accordion_header(
        ui,
        app.i18n.get("options.pane.naming"),
        AccordionSection::Save,
        &mut app.open_section,
    );
    if app.open_section == AccordionSection::Save {
        draw_save_options(app, ui);
    }

    draw_accordion_header(
        ui,
        app.i18n.get("options.pane.background.title"),
        AccordionSection::Background,
        &mut app.open_section,
    );
    if app.open_section == AccordionSection::Background {
        draw_background_options(app, ui);
    }

    draw_accordion_header(
        ui,
        app.i18n.get("options.pane.portrait.title"),
        AccordionSection::Portrait,
        &mut app.open_section,
    );
    if app.open_section == AccordionSection::Portrait {
        draw_portrait_options(app, ui);
    }

    draw_accordion_header(
        ui,
        app.i18n.get("options.pane.overlay"),
        AccordionSection::Overlay,
        &mut app.open_section,
    );
    if app.open_section == AccordionSection::Overlay {
        draw_overlay_options(app, ui);
    }
}

fn draw_map_scale_preview(app: &mut TokenToolApp, ui: &mut Ui) {
    ui.horizontal(|ui| {
        for &style in MapPreviewStyle::ALL {
            ui.selectable_value(&mut app.config.map_preview_style, style, style.label());
        }
    });
    let (rect, _) = ui.allocate_exact_size(Vec2::new(210.0, 96.0), Sense::hover());
    let painter = ui.painter_at(rect);
    let (bg_a, bg_b, grid_col) = match app.config.map_preview_style {
        MapPreviewStyle::DungeonStone => (
            Color32::from_rgb(42, 44, 50),
            Color32::from_rgb(52, 55, 62),
            Color32::from_rgba_unmultiplied(15, 15, 20, 140),
        ),
        MapPreviewStyle::Grass => (
            Color32::from_rgb(54, 86, 44),
            Color32::from_rgb(64, 98, 52),
            Color32::from_rgba_unmultiplied(20, 40, 15, 110),
        ),
        MapPreviewStyle::Parchment => (
            Color32::from_rgb(208, 192, 158),
            Color32::from_rgb(198, 180, 144),
            Color32::from_rgba_unmultiplied(90, 72, 46, 110),
        ),
    };
    let tile = 35.0;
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
        // Draw 1x1 Roll20 size (~50px) and 1x1 HD/Foundry size (~78px) side-by-side
        let r_small = Rect::from_center_size(
            Pos2::new(rect.left() + 48.0, rect.center().y),
            Vec2::splat(52.0),
        );
        let r_med = Rect::from_center_size(
            Pos2::new(rect.left() + 142.0, rect.center().y),
            Vec2::splat(80.0),
        );
        let full_uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        painter.image(tex.id(), r_small, full_uv, Color32::WHITE);
        painter.image(tex.id(), r_med, full_uv, Color32::WHITE);
    }
    painter.rect_stroke(rect, 2.0, Stroke::new(1.0_f32, Color32::BLACK), StrokeKind::Inside);
}

fn draw_accordion_header(
    ui: &mut Ui,
    title: &str,
    section: AccordionSection,
    current: &mut AccordionSection,
) {
    let is_open = *current == section;
    let arrow = if is_open { "v " } else { "> " };
    let btn = egui::Button::new(RichText::new(format!("{arrow}{title}")).strong())
        .min_size(Vec2::new(ui.available_width(), 24.0))
        .fill(if is_open {
            Color32::from_rgb(54, 62, 78)
        } else {
            Color32::from_rgb(40, 44, 52)
        });
    if ui.add(btn).clicked() {
        *current = section;
    }
}

fn draw_save_options(app: &mut TokenToolApp, ui: &mut Ui) {
    let scroll_h = (ui.available_height() - 90.0).max(160.0);
    egui::ScrollArea::vertical()
        .id_salt("save_options_scroll")
        .max_height(scroll_h)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(6, 6))
                .show(ui, |ui| {
                    let so = &mut app.config.save_options;
                    ui.label(app.i18n.get("controls.token.filenameLabel.text"));
                    if ui.text_edit_singleline(&mut so.token_name).changed() {
                        so.token_name = clean_file_name(&so.token_name);
                    }

                    ui.checkbox(
                        &mut so.use_file_numbering,
                        app.i18n.get("controls.useFileNumberingCheckbox.text"),
                    );
                    ui.add_enabled_ui(so.use_file_numbering, |ui| {
                        ui.horizontal(|ui| {
                            ui.add_space(10.0);
                            ui.label(app.i18n.get("controls.filenameSuffixLabel.text"));
                            ui.add(
                                egui::TextEdit::singleline(&mut so.file_name_suffix)
                                    .desired_width(60.0),
                            );
                        });
                    });

                    ui.horizontal(|ui| {
                        ui.label(app.i18n.get("controls.tokenSaveFormat.text"));
                        let before = so.token_format;
                        format_combo(ui, "token_save_fmt", &mut so.token_format);
                        if so.token_format != before {
                            app.preview_dirty = true;
                        }
                    });

                    if app.config.save_options.token_format == OutputImageFormat::Jpg {
                        ui.horizontal(|ui| {
                            ui.label("JPG Quality:");
                            if ui
                                .add(egui::Slider::new(
                                    &mut app.config.composition.export_quality,
                                    30..=100,
                                ))
                                .changed()
                            {
                                app.preview_dirty = true;
                            }
                        });
                    }

                    if ui
                        .checkbox(&mut app.config.composition.auto_crop_export, "Auto-Crop Export")
                        .on_hover_text("Uncheck for intentionally asymmetric overlays")
                        .changed()
                    {
                        app.preview_dirty = true;
                    }

                    ui.checkbox(
                        &mut app.config.save_options.export_rptok,
                        app.i18n.get("controls.dragAsTokenCheckbox.text"),
                    )
                    .on_hover_text(
                        "Package token & portrait as a MapTool-compatible .rptok ZIP archive.",
                    );

                    ui.separator();

                    // On-Token Number / Badge / Nameplate + Swarm Variant Generator
                    egui::CollapsingHeader::new("Number / Badge & Swarm")
                        .default_open(app.config.composition.badge.enabled)
                        .show(ui, |ui| {
                            let badge = &mut app.config.composition.badge;
                            let mut changed = false;
                            changed |= ui.checkbox(&mut badge.enabled, "Show Badge on Token").changed();
                            ui.add_enabled_ui(badge.enabled, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label("Text:");
                                    changed |= ui
                                        .add(
                                            egui::TextEdit::singleline(&mut badge.text)
                                                .desired_width(90.0),
                                        )
                                        .changed();
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Corner:");
                                    egui::ComboBox::from_id_salt("badge_corner_combo")
                                        .selected_text(badge.corner.label())
                                        .width(105.0)
                                        .show_ui(ui, |ui| {
                                            for &c in BadgeCorner::ALL {
                                                if ui
                                                    .selectable_value(&mut badge.corner, c, c.label())
                                                    .changed()
                                                {
                                                    changed = true;
                                                }
                                            }
                                        });
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Size:");
                                    changed |= ui
                                        .add(egui::Slider::new(&mut badge.size_ratio, 0.14..=0.42))
                                        .changed();
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Fill");
                                    changed |= rgba_swatch_picker(ui, &mut badge.bg_color);
                                    ui.label("Text");
                                    changed |= rgba_swatch_picker(ui, &mut badge.text_color);
                                    ui.label("Rim");
                                    changed |= rgba_swatch_picker(ui, &mut badge.outline_color);
                                });
                            });
                            if changed {
                                app.preview_dirty = true;
                            }

                            ui.separator();
                            ui.label(RichText::new("Swarm Variants (1..N)").small().strong());
                            ui.horizontal(|ui| {
                                ui.label("Count:");
                                ui.add(egui::DragValue::new(&mut app.swarm_count).range(2..=30));
                                ui.checkbox(&mut app.swarm_use_letters, "A-Z");
                            });
                            ui.checkbox(&mut app.swarm_cycle_tints, "Cycle Faction Tints");
                            if ui
                                .add_enabled(
                                    !app.dialog_in_flight,
                                    egui::Button::new(format!("Export {} Variants...", app.swarm_count)),
                                )
                                .clicked()
                            {
                                app.open_swarm_export_async(ui.ctx());
                            }
                        });

                    ui.separator();

                    // Foundry Dynamic Token Ring + Batch Factory + Print Sheet + Animator shortcuts
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(
                                !app.dialog_in_flight,
                                egui::Button::new("Foundry Dynamic Ring..."),
                            )
                            .on_hover_text(
                                "Export transparent subject centered with safe Foundry v12+ Dynamic Token Ring padding",
                            )
                            .clicked()
                        {
                            app.open_foundry_ring_save_async(ui.ctx());
                        }
                        if ui.button("Batch Factory...").clicked() {
                            app.open_batch_factory();
                        }
                        if ui
                            .button("Print Sheet / Standees...")
                            .on_hover_text("Export 300 DPI printable A4/Letter token sheets & folded paper standees (Ctrl+Shift+P)")
                            .clicked()
                        {
                            app.open_print_sheet();
                        }
                        if ui
                            .button("Animate (WebP/GIF)...")
                            .on_hover_text("Create spinning, pulsing, shimmering, or animated GIF tokens (Ctrl+Shift+A)")
                            .clicked()
                        {
                            app.open_anim_studio();
                        }
                    });

                    ui.separator();

                    // Reusable Style Presets (.ttstyle)
                    egui::CollapsingHeader::new("Style Presets (.ttstyle)").show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut app.preset_name_input)
                                    .hint_text("Preset name...")
                                    .desired_width(110.0),
                            );
                            if ui.small_button("Pin").clicked() {
                                let name = if app.preset_name_input.trim().is_empty() {
                                    format!("Style {}", app.config.style_presets.len() + 1)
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
                                app.set_status(ui.ctx(), format!("Pinned style '{name}'"));
                            }
                        });
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(!app.dialog_in_flight, egui::Button::new("Save .ttstyle").small())
                                .clicked()
                            {
                                app.open_save_preset_async(ui.ctx());
                            }
                            if ui
                                .add_enabled(!app.dialog_in_flight, egui::Button::new("Load .ttstyle").small())
                                .clicked()
                            {
                                app.open_load_preset_async(ui.ctx());
                            }
                        });
                        let mut apply_preset: Option<StylePreset> = None;
                        let mut delete_idx: Option<usize> = None;
                        for (idx, preset) in app.config.style_presets.iter().enumerate() {
                            ui.horizontal(|ui| {
                                if ui.button(&preset.name).clicked() {
                                    apply_preset = Some(preset.clone());
                                }
                                if ui.small_button("X").clicked() {
                                    delete_idx = Some(idx);
                                }
                            });
                        }
                        if let Some(p) = apply_preset {
                            app.apply_style_preset(ui.ctx(), &p);
                        }
                        if let Some(i) = delete_idx {
                            app.config.style_presets.remove(i);
                        }
                    });

                    ui.separator();

                    // Portrait save options
                    let so = &mut app.config.save_options;
                    ui.label(app.i18n.get("controls.portrait.filenameLabel.text"));
                    if so.use_token_name_for_portrait {
                        let mut bound = so.effective_portrait_name();
                        ui.add_enabled(false, egui::TextEdit::singleline(&mut bound));
                    } else if ui.text_edit_singleline(&mut so.portrait_name).changed() {
                        so.portrait_name = clean_file_name(&so.portrait_name);
                    }

                    ui.checkbox(
                        &mut so.use_token_name_for_portrait,
                        app.i18n.get("controls.useTokenNameCheckbox.text"),
                    );
                    ui.add_enabled_ui(so.use_token_name_for_portrait, |ui| {
                        ui.horizontal(|ui| {
                            ui.add_space(10.0);
                            ui.label(app.i18n.get("controls.portraitNameSuffixLabel.text"));
                            ui.add(
                                egui::TextEdit::singleline(&mut so.portrait_name_suffix)
                                    .desired_width(86.0),
                            );
                        });
                    });

                    ui.horizontal(|ui| {
                        ui.label(app.i18n.get("controls.tokenSaveFormat.text"));
                        format_combo(ui, "portrait_save_fmt", &mut so.portrait_format);
                    });

                    ui.checkbox(
                        &mut so.save_portrait_on_drag,
                        app.i18n.get("controls.save_portrait.text"),
                    );
                    ui.add_enabled_ui(so.save_portrait_on_drag, |ui| {
                        ui.horizontal(|ui| {
                            ui.add_space(10.0);
                            ui.checkbox(
                                &mut so.use_background_on_drag,
                                app.i18n.get("controls.use_background.text"),
                            );
                        });
                    });
                });
        });
}

fn draw_background_options(app: &mut TokenToolApp, ui: &mut Ui) {
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(6, 6))
        .show(ui, |ui| {
            ui.label(app.i18n.get("options.pane.portrait.label.Background_Color"));
            if rgba_swatch_picker(ui, &mut app.config.composition.background_color) {
                app.preview_dirty = true;
            }

            if ui
                .button(app.i18n.get("options.pane.portrait.button.remove_Background_Color"))
                .clicked()
            {
                app.push_undo_snapshot();
                app.config.composition.background_color = [0, 0, 0, 0];
                app.preview_dirty = true;
            }

            ui.add_space(10.0);
            if ui
                .add_enabled(
                    !app.dialog_in_flight,
                    egui::Button::new(
                        app.i18n.get("options.pane.portrait.button.add_Background_Image"),
                    ),
                )
                .clicked()
            {
                app.open_background_dialog_async(ui.ctx());
            }
            if ui
                .button(app.i18n.get("options.pane.portrait.button.remove_Background_Image"))
                .clicked()
            {
                app.push_undo_snapshot();
                app.background_image = None;
                app.background_tex = None;
                app.active_layer = tokentool_core::ActiveLayer::Portrait;
                app.preview_dirty = true;
            }
        });
}

fn draw_portrait_options(app: &mut TokenToolApp, ui: &mut Ui) {
    let scroll_h = (ui.available_height() - 60.0).max(160.0);
    egui::ScrollArea::vertical()
        .id_salt("portrait_options_scroll")
        .max_height(scroll_h)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(6, 6))
                .show(ui, |ui| {
                    if ui
                        .add_enabled(
                            !app.dialog_in_flight,
                            egui::Button::new(
                                app.i18n.get("options.pane.portrait.button.add_Portrait_Image"),
                            ),
                        )
                        .clicked()
                    {
                        app.open_portrait_dialog_async(ui.ctx());
                    }
                    if ui
                        .button(app.i18n.get("options.pane.portrait.button.remove_Portrait_Image"))
                        .clicked()
                    {
                        app.push_undo_snapshot();
                        app.portrait_image = None;
                        app.portrait_masks.clear_all();
                        app.portrait_tex = None;
                        app.popout_tex = None;
                        app.active_layer = tokentool_core::ActiveLayer::Portrait;
                        app.preview_dirty = true;
                    }

                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .button("Auto-Remove BG")
                            .on_hover_text("1-click flood-fill background removal from image corners")
                            .clicked()
                        {
                            app.run_auto_corner_bg_remove(ui.ctx());
                        }
                        if ui
                            .add_enabled(!app.ai_bg_busy, egui::Button::new("Smart AI Cutout"))
                            .on_hover_text("Perceptual foreground segmentation (or installed local ONNX model)")
                            .clicked()
                        {
                            app.run_smart_ai_bg_remove(ui.ctx());
                        }
                        if ui
                            .button("3D Auto Pop-Out")
                            .on_hover_text("Automatically break the character's head/top over the upper border with a 3D contact shadow")
                            .clicked()
                        {
                            app.run_auto_popout(ui.ctx());
                        }
                        if app.portrait_masks.has_erase() || app.portrait_masks.has_popout() {
                            if ui.button("Clear Masks").clicked() {
                                app.push_undo_snapshot();
                                app.portrait_masks.clear_all();
                                app.portrait_display_dirty = true;
                                app.preview_dirty = true;
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Cutout:");
                        ui.add(
                            egui::Slider::new(&mut app.ai_bg_sensitivity, 0.15..=0.85)
                                .fixed_decimals(2),
                        );
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(app.ai_backend_status.active_backend_label())
                                .small()
                                .weak(),
                        );
                        if app.ai_backend_status.installed_model.is_none()
                            && ui
                                .add_enabled(
                                    !app.ai_bg_busy,
                                    egui::Button::new("Get U2NetP ONNX").small(),
                                )
                                .on_hover_text("Download optional open-weight u2netp.onnx (~4.7 MB) into ~/.tokentool-rptools/ai/")
                                .clicked()
                        {
                            app.download_u2netp_model_async(ui.ctx());
                        }
                    });

                    ui.horizontal_wrapped(|ui| {
                        ui.label("Smart Frame:");
                        if ui.small_button("Head").clicked() {
                            app.run_smart_auto_frame(ui.ctx(), tokentool_core::SmartFrameFocus::PortraitHead);
                        }
                        if ui.small_button("Bust").clicked() {
                            app.run_smart_auto_frame(ui.ctx(), tokentool_core::SmartFrameFocus::UpperBody);
                        }
                        if ui.small_button("Full").clicked() {
                            app.run_smart_auto_frame(ui.ctx(), tokentool_core::SmartFrameFocus::FullSubject);
                        }
                    });

                    ui.add_space(8.0);
                    ui.label(RichText::new("Tone & Color Grading").strong());
                    ui.separator();

                    let fx = &mut app.config.composition.portrait_effects;
                    let mut tone_changed = false;
                    let mut fx_changed = false;

                    ui.horizontal(|ui| {
                        tone_changed |= ui.checkbox(&mut fx.grayscale, "Grayscale").changed();
                        tone_changed |= ui.checkbox(&mut fx.invert, "Invert").changed();
                    });
                    ui.horizontal(|ui| {
                        ui.label("Tint:");
                        tone_changed |= rgba_swatch_picker(ui, &mut fx.tint_color);
                        if fx.tint_color[3] > 0 && ui.small_button("Reset").clicked() {
                            fx.tint_color = [255, 255, 255, 0];
                            tone_changed = true;
                        }
                    });

                    ui.label("Brightness");
                    tone_changed |= ui
                        .add(egui::Slider::new(&mut fx.brightness, -1.0..=1.0).fixed_decimals(2))
                        .changed();
                    ui.label("Contrast");
                    tone_changed |= ui
                        .add(egui::Slider::new(&mut fx.contrast, -1.0..=1.0).fixed_decimals(2))
                        .changed();
                    ui.label("Saturation");
                    tone_changed |= ui
                        .add(egui::Slider::new(&mut fx.saturation, -1.0..=1.0).fixed_decimals(2))
                        .changed();
                    ui.label("Hue Shift");
                    tone_changed |= ui
                        .add(
                            egui::Slider::new(&mut fx.hue_shift_deg, -180.0..=180.0)
                                .suffix("°")
                                .fixed_decimals(0),
                        )
                        .changed();

                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(app.i18n.get("options.pane.portrait.label.effects")).strong(),
                    );
                    ui.separator();

                    ui.label(app.i18n.get("options.pane.portrait.label.Opacity"));
                    fx_changed |= ui.add(egui::Slider::new(&mut fx.opacity, 0.0..=1.0)).changed();
                    ui.label(app.i18n.get("options.pane.portrait.label.Gaussian_Blur"));
                    fx_changed |= ui
                        .add(egui::Slider::new(&mut fx.blur_radius, 0.0..=63.0))
                        .changed();
                    ui.label(app.i18n.get("options.pane.portrait.label.Glow"));
                    fx_changed |= ui
                        .add(egui::Slider::new(&mut fx.glow_level, 0.0..=1.0))
                        .changed();

                    ui.label("Outer Drop Shadow");
                    fx_changed |= ui
                        .add(egui::Slider::new(&mut fx.outer_shadow_opacity, 0.0..=1.0))
                        .changed();
                    if fx.outer_shadow_opacity > 0.01 {
                        ui.label("Shadow Blur");
                        fx_changed |= ui
                            .add(egui::Slider::new(&mut fx.outer_shadow_blur, 0.0..=24.0))
                            .changed();
                    }

                    if tone_changed {
                        app.portrait_display_dirty = true;
                        app.preview_dirty = true;
                    } else if fx_changed {
                        app.preview_dirty = true;
                    }
                });
        });
}

fn draw_overlay_options(app: &mut TokenToolApp, ui: &mut Ui) {
    let mut clicked_overlay: Option<PathBuf> = None;
    let mut toggle_fav_overlay: Option<PathBuf> = None;

    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            // Selected overlay title + favorite star + native dimensions OR caching progress
            if app.thumb_rx.is_some() && app.thumb_total > 0 {
                let frac = (app.thumb_loaded as f32 / app.thumb_total as f32).clamp(0.0, 1.0);
                let remaining = app.thumb_total.saturating_sub(app.thumb_loaded);
                ui.add(
                    egui::ProgressBar::new(frac)
                        .text(format!("Caching {remaining}..."))
                        .animate(true),
                );
            } else if let Some(ref ov) = app.current_overlay {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(&ov.name)
                            .color(Color32::from_rgb(220, 80, 80))
                            .strong()
                            .italics(),
                    );
                    if let Some(ref cur_path) = app.config.composition.overlay_path.clone() {
                        let is_fav = app.config.is_favorite_overlay(cur_path);
                        let star = if is_fav { "★" } else { "☆" };
                        if ui
                            .small_button(star)
                            .on_hover_text("Pin/unpin overlay to Favorites")
                            .clicked()
                        {
                            toggle_fav_overlay = Some(cur_path.clone());
                        }
                    }
                });
                ui.label(
                    RichText::new(format!("{} x {}", ov.native_width, ov.native_height))
                        .small()
                        .italics(),
                );
            }

            // Instant search filter bar + Procedural Frame Studio shortcut
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut app.overlay_search)
                        .hint_text("Search overlays...")
                        .desired_width((ui.available_width() - 96.0).max(80.0)),
                );
                if !app.overlay_search.is_empty() && ui.small_button("X").clicked() {
                    app.overlay_search.clear();
                }
                if ui
                    .small_button("+ Frame Studio")
                    .on_hover_text("Create custom Circle/Hex/Shield/Neon/Metallic frames & save .psd (Ctrl+Shift+F)")
                    .clicked()
                {
                    app.open_frame_studio();
                }
            });

            let query = app.overlay_search.trim().to_ascii_lowercase();
            let tree_h = (ui.available_height() - 230.0).max(100.0);
            egui::ScrollArea::vertical()
                .id_salt("overlay_tree_scroll")
                .max_height(tree_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if !query.is_empty() {
                        let mut matches = Vec::new();
                        collect_matching_overlays(&app.overlay_tree, &query, &mut matches);
                        if matches.is_empty() {
                            ui.weak("No overlays match search.");
                        } else {
                            for p in &matches {
                                if draw_overlay_leaf(app, ui, p, &mut toggle_fav_overlay) {
                                    clicked_overlay = Some(p.clone());
                                }
                            }
                        }
                    } else {
                        // Virtual Favorites folder
                        let valid_favs: Vec<PathBuf> = app
                            .config
                            .favorite_overlays
                            .iter()
                            .filter(|p| p.is_file())
                            .cloned()
                            .collect();
                        if !valid_favs.is_empty() {
                            egui::CollapsingHeader::new("★ Favorites")
                                .default_open(true)
                                .show(ui, |ui| {
                                    for p in &valid_favs {
                                        if draw_overlay_leaf(app, ui, p, &mut toggle_fav_overlay) {
                                            clicked_overlay = Some(p.clone());
                                        }
                                    }
                                });
                        }

                        // Virtual Recent folder
                        let valid_recent: Vec<PathBuf> = app
                            .config
                            .recent_overlays
                            .iter()
                            .filter(|p| p.is_file())
                            .cloned()
                            .collect();
                        if !valid_recent.is_empty() {
                            egui::CollapsingHeader::new("Recent")
                                .default_open(true)
                                .show(ui, |ui| {
                                    for p in &valid_recent {
                                        if draw_overlay_leaf(app, ui, p, &mut toggle_fav_overlay) {
                                            clicked_overlay = Some(p.clone());
                                        }
                                    }
                                });
                        }

                        // Overlay filesystem tree
                        let root = app.overlay_tree.clone();
                        for sub in &root.subdirs {
                            draw_overlay_dir_node(
                                app,
                                ui,
                                sub,
                                &mut clicked_overlay,
                                &mut toggle_fav_overlay,
                            );
                        }
                        for f in &root.files {
                            if draw_overlay_leaf(app, ui, f, &mut toggle_fav_overlay) {
                                clicked_overlay = Some(f.clone());
                            }
                        }
                    }
                });

            ui.separator();

            // Border Recoloring / Faction Tints + Inner Ring Shadow
            egui::CollapsingHeader::new("Border Tint & Inner Shadow").show(ui, |ui| {
                let tint = &mut app.config.composition.overlay_tint;
                let mut color_changed = false;
                let mut shadow_changed = false;

                // One-click Faction Swatches
                ui.horizontal_wrapped(|ui| {
                    for &(label, rgba) in FACTION_TINT_SWATCHES {
                        let fill = if rgba[3] == 0 {
                            Color32::from_rgb(70, 74, 82)
                        } else {
                            Color32::from_rgb(rgba[0], rgba[1], rgba[2])
                        };
                        let btn = egui::Button::new(RichText::new(" ").size(11.0))
                            .fill(fill)
                            .min_size(Vec2::splat(18.0));
                        if ui.add(btn).on_hover_text(label).clicked() {
                            tint.tint_color = rgba;
                            color_changed = true;
                        }
                    }
                });

                ui.horizontal(|ui| {
                    ui.label("Tint:");
                    color_changed |= rgba_swatch_picker(ui, &mut tint.tint_color);
                    if !tint.is_color_identity() && ui.small_button("Reset").clicked() {
                        let sh_op = tint.inner_shadow_opacity;
                        let sh_bl = tint.inner_shadow_blur;
                        *tint = OverlayTint {
                            inner_shadow_opacity: sh_op,
                            inner_shadow_blur: sh_bl,
                            ..OverlayTint::default()
                        };
                        color_changed = true;
                    }
                });

                ui.horizontal(|ui| {
                    ui.label("Hue");
                    color_changed |= ui
                        .add(
                            egui::Slider::new(&mut tint.hue_shift_deg, -180.0..=180.0)
                                .suffix("°")
                                .fixed_decimals(0),
                        )
                        .changed();
                });
                ui.horizontal(|ui| {
                    ui.label("Sat");
                    color_changed |= ui
                        .add(egui::Slider::new(&mut tint.saturation, -1.0..=1.0).fixed_decimals(2))
                        .changed();
                });
                ui.horizontal(|ui| {
                    ui.label("Lum");
                    color_changed |= ui
                        .add(egui::Slider::new(&mut tint.brightness, -1.0..=1.0).fixed_decimals(2))
                        .changed();
                });

                ui.horizontal(|ui| {
                    ui.label("Inner Shadow");
                    shadow_changed |= ui
                        .add(
                            egui::Slider::new(&mut tint.inner_shadow_opacity, 0.0..=1.0)
                                .fixed_decimals(2),
                        )
                        .changed();
                });
                if tint.inner_shadow_opacity > 0.01 {
                    ui.horizontal(|ui| {
                        ui.label("Shadow Blur");
                        shadow_changed |= ui
                            .add(
                                egui::Slider::new(&mut tint.inner_shadow_blur, 0.0..=24.0)
                                    .fixed_decimals(0),
                            )
                            .changed();
                    });
                }

                if color_changed {
                    app.overlay_tint_dirty = true;
                    app.preview_dirty = true;
                } else if shadow_changed {
                    app.preview_dirty = true;
                }
            });

            // VTT Grid-Size Presets (1x1..6x6 @ 70/100/140/256px)
            egui::CollapsingHeader::new("VTT Grid Size Presets").show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Grid px:");
                    for &base in GRID_BASE_DPI_PRESETS {
                        ui.selectable_value(&mut app.config.grid_base_px, base, format!("{base}"));
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    let base = app.config.grid_base_px;
                    for &(label, mult) in GRID_SIZE_PRESETS {
                        let px = (base * mult).clamp(MIN_OVERLAY_SIZE, MAX_OVERLAY_SIZE);
                        if ui
                            .small_button(label)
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
            });

            // Send to Back + Clip Portrait checkboxes
            ui.horizontal_wrapped(|ui| {
                if ui
                    .checkbox(
                        &mut app.config.composition.overlay_use_as_base,
                        app.i18n.get("options.pane.overlay.checkbox.use_as_base"),
                    )
                    .changed()
                {
                    app.preview_dirty = true;
                }
                if ui
                    .checkbox(
                        &mut app.config.composition.clip_portrait,
                        app.i18n.get("options.pane.overlay.checkbox.clip_portrait"),
                    )
                    .changed()
                {
                    app.preview_dirty = true;
                }
            });

            // Overlay Opacity slider
            ui.horizontal(|ui| {
                if ui
                    .add(egui::Slider::new(
                        &mut app.config.composition.overlay_opacity,
                        0.0..=1.0,
                    ))
                    .changed()
                {
                    app.preview_dirty = true;
                }
                ui.label(app.i18n.get("options.pane.overlay.slider.Opacity"));
            });

            // Overlay Width / Height spinners + Aspect Lock toggle
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    let locked = app.config.composition.overlay_aspect_locked;
                    ui.horizontal(|ui| {
                        ui.label("W");
                        if ui.small_button("-").clicked() {
                            let w = app.config.composition.overlay_width;
                            let next = if locked {
                                step_overlay_size(w, false)
                            } else {
                                w.saturating_sub(1).max(MIN_OVERLAY_SIZE)
                            };
                            app.config.composition.overlay_width = next;
                            if locked {
                                app.config.composition.overlay_height = next;
                            }
                            app.preview_dirty = true;
                        }
                        let mut w = app.config.composition.overlay_width;
                        if ui
                            .add(
                                egui::DragValue::new(&mut w)
                                    .range(MIN_OVERLAY_SIZE..=MAX_OVERLAY_SIZE),
                            )
                            .changed()
                        {
                            app.config.composition.overlay_width = w;
                            if locked {
                                app.config.composition.overlay_height = w;
                            }
                            app.preview_dirty = true;
                        }
                        if ui.small_button("+").clicked() {
                            let w = app.config.composition.overlay_width;
                            let next = if locked {
                                step_overlay_size(w, true)
                            } else {
                                (w + 1).min(MAX_OVERLAY_SIZE)
                            };
                            app.config.composition.overlay_width = next;
                            if locked {
                                app.config.composition.overlay_height = next;
                            }
                            app.preview_dirty = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("H");
                        if ui.small_button("-").clicked() {
                            let h = app.config.composition.overlay_height;
                            let next = if locked {
                                step_overlay_size(h, false)
                            } else {
                                h.saturating_sub(1).max(MIN_OVERLAY_SIZE)
                            };
                            app.config.composition.overlay_height = next;
                            if locked {
                                app.config.composition.overlay_width = next;
                            }
                            app.preview_dirty = true;
                        }
                        let mut h = app.config.composition.overlay_height;
                        if ui
                            .add(
                                egui::DragValue::new(&mut h)
                                    .range(MIN_OVERLAY_SIZE..=MAX_OVERLAY_SIZE),
                            )
                            .changed()
                        {
                            app.config.composition.overlay_height = h;
                            if locked {
                                app.config.composition.overlay_width = h;
                            }
                            app.preview_dirty = true;
                        }
                        if ui.small_button("+").clicked() {
                            let h = app.config.composition.overlay_height;
                            let next = if locked {
                                step_overlay_size(h, true)
                            } else {
                                (h + 1).min(MAX_OVERLAY_SIZE)
                            };
                            app.config.composition.overlay_height = next;
                            if locked {
                                app.config.composition.overlay_width = next;
                            }
                            app.preview_dirty = true;
                        }
                    });
                });

                let lock_icon = if app.config.composition.overlay_aspect_locked {
                    "Lock"
                } else {
                    "Free"
                };
                if ui
                    .add_sized(Vec2::new(40.0, 42.0), egui::Button::new(lock_icon))
                    .on_hover_text("Keep the aspect ratio of the overlay (snaps to preset sizes)")
                    .clicked()
                {
                    app.config.composition.overlay_aspect_locked =
                        !app.config.composition.overlay_aspect_locked;
                    if app.config.composition.overlay_aspect_locked {
                        app.config.composition.overlay_height =
                            app.config.composition.overlay_width;
                    }
                    app.preview_dirty = true;
                }
            });
        });

    if let Some(p) = toggle_fav_overlay {
        let pinned = app.config.toggle_favorite_overlay(p);
        app.set_status(
            ui.ctx(),
            if pinned {
                "Pinned overlay to Favorites"
            } else {
                "Removed overlay from Favorites"
            },
        );
    }
    if let Some(p) = clicked_overlay {
        app.select_overlay_path(ui.ctx(), &p);
    }
}

fn rgba_swatch_picker(ui: &mut Ui, rgba: &mut [u8; 4]) -> bool {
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

fn collect_matching_overlays(node: &OverlayDirNode, query: &str, out: &mut Vec<PathBuf>) {
    for f in &node.files {
        let name = f
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let parent = node.name.to_ascii_lowercase();
        if name.contains(query) || parent.contains(query) {
            out.push(f.clone());
        }
    }
    for sub in &node.subdirs {
        collect_matching_overlays(sub, query, out);
    }
}

fn draw_overlay_dir_node(
    app: &TokenToolApp,
    ui: &mut Ui,
    node: &OverlayDirNode,
    clicked: &mut Option<PathBuf>,
    toggle_fav: &mut Option<PathBuf>,
) {
    egui::CollapsingHeader::new(&node.name)
        .id_salt(&node.path)
        .show(ui, |ui| {
            for sub in &node.subdirs {
                draw_overlay_dir_node(app, ui, sub, clicked, toggle_fav);
            }
            for f in &node.files {
                if draw_overlay_leaf(app, ui, f, toggle_fav) {
                    *clicked = Some(f.clone());
                }
            }
        });
}

fn draw_overlay_leaf(
    app: &TokenToolApp,
    ui: &mut Ui,
    path: &PathBuf,
    toggle_fav: &mut Option<PathBuf>,
) -> bool {
    let selected = app.config.composition.overlay_path.as_ref() == Some(path);
    let is_fav = app.config.is_favorite_overlay(path);
    let label = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Overlay");

    let mut was_clicked = false;
    ui.horizontal(|ui| {
        if let Some(tex) = app.overlay_thumbs.get(path) {
            let sz = tex.size_vec2();
            let scale = (84.0 / sz.x.max(1.0)).min(84.0 / sz.y.max(1.0));
            let draw_sz = sz * scale;
            let frame = egui::Frame::NONE
                .fill(if selected {
                    Color32::from_rgba_unmultiplied(0xcc, 0xe8, 0xff, 0x77)
                } else {
                    Color32::TRANSPARENT
                })
                .corner_radius(4.0)
                .inner_margin(egui::Margin::same(3));
            let resp = frame
                .show(ui, |ui| {
                    ui.add(egui::Image::new((tex.id(), draw_sz)).sense(Sense::click()))
                })
                .inner;
            if resp.on_hover_text(label).clicked() {
                was_clicked = true;
            }
        } else if ui.selectable_label(selected, label).clicked() {
            was_clicked = true;
        }
        if ui
            .small_button(if is_fav { "★" } else { "☆" })
            .on_hover_text("Toggle favorite")
            .clicked()
        {
            *toggle_fav = Some(path.clone());
        }
    });
    was_clicked
}

pub fn format_combo(ui: &mut Ui, id: &str, fmt: &mut OutputImageFormat) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(fmt.extension())
        .width(74.0)
        .show_ui(ui, |ui| {
            for &candidate in OutputImageFormat::ALL {
                ui.selectable_value(fmt, candidate, candidate.extension());
            }
        });
}
