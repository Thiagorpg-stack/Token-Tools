use crate::icons::AppIcon;
use crate::state::TokenToolApp;
use crate::theme;
use crate::widgets;
use egui::{Align2, Color32, FontId, Pos2, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};
use tokentool_core::{strip_invalid_filename_chars, OutputImageFormat, VttExportPreset};

/// Slide-over right Export & VTT Platform Hub (356px) preserving 100% of legacy save & drag rules.
pub fn draw_export_hub(app: &mut TokenToolApp, ctx: &egui::Context, ui: &mut Ui) {
    let i18n = app.i18n.clone();
    widgets::panel_header(ui, i18n.t("EXPORT & VTT HUB"), |ui| {
        if widgets::icon_button(
            ui,
            &mut app.icons,
            AppIcon::Close,
            20.0,
            12.0,
            false,
            true,
            i18n.t("Close Export Hub (Esc)"),
        )
        .clicked()
        {
            app.show_export_hub = false;
        }
    });

    egui::ScrollArea::vertical()
        .id_salt("export_hub_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // 1. 1-Click VTT Platform Presets
            widgets::collapsible_section(
                ui,
                "exp_vtt_presets",
                i18n.t("1-Click VTT Platform Presets"),
                true,
                |ui| {
                    let gap = 6.0;
                    let card_w = (ui.available_width() - gap) * 0.5;
                    for pair in VttExportPreset::ALL.chunks(2) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for &preset in pair {
                                let (rect, resp) = ui.allocate_exact_size(
                                    Vec2::new(card_w, 44.0),
                                    Sense::click(),
                                );
                                let active = app.active_vtt_preset == Some(preset);
                                let fill = if active {
                                    theme::ACCENT_SUBTLE
                                } else if resp.hovered() {
                                    theme::BG_CONTROL_HOVER
                                } else {
                                    theme::BG_CONTROL
                                };
                                let stroke = if active || resp.hovered() {
                                    Stroke::new(1.0_f32, theme::ACCENT)
                                } else {
                                    Stroke::new(1.0_f32, theme::STROKE)
                                };
                                ui.painter().rect(
                                    rect,
                                    theme::RADIUS,
                                    fill,
                                    stroke,
                                    StrokeKind::Inside,
                                );
                                ui.painter().text(
                                    Pos2::new(rect.left() + 8.0, rect.top() + 14.0),
                                    Align2::LEFT_CENTER,
                                    i18n.t(preset.label()),
                                    FontId::proportional(11.5),
                                    if active {
                                        theme::ICON_ACTIVE
                                    } else {
                                        theme::TEXT_STRONG
                                    },
                                );
                                if preset == VttExportPreset::FoundryDynamicRing
                                    || app.auto_download_vtt_preset
                                {
                                    ui.painter().text(
                                        Pos2::new(rect.right() - 7.0, rect.top() + 13.0),
                                        Align2::RIGHT_CENTER,
                                        "⬇",
                                        FontId::proportional(10.0),
                                        theme::ACCENT,
                                    );
                                }
                                ui.painter().text(
                                    Pos2::new(rect.left() + 8.0, rect.top() + 30.0),
                                    Align2::LEFT_CENTER,
                                    i18n.t(preset.subtitle()),
                                    FontId::proportional(9.5),
                                    theme::TEXT_DIM,
                                );
                                if resp.clicked() {
                                    app.apply_vtt_export_preset(ctx, preset);
                                    if preset == VttExportPreset::FoundryDynamicRing {
                                        if app.portrait_image.is_some() {
                                            app.open_foundry_ring_save_async(ctx);
                                        }
                                    } else if app.auto_download_vtt_preset {
                                        app.save_token_dialog(ctx);
                                    }
                                }
                            }
                        });
                        ui.add_space(5.0);
                    }
                    ui.checkbox(
                        &mut app.auto_download_vtt_preset,
                        if crate::platform_rt::is_web() {
                            i18n.t("Auto-download when clicking a preset")
                        } else {
                            i18n.t("Auto-save when clicking a preset")
                        },
                    );
                },
            );

            // 2. Token Output Settings
            widgets::collapsible_section(
                ui,
                "exp_token_opts",
                i18n.t("Token Output Settings"),
                true,
                |ui| {
                    ui.label(
                        RichText::new(i18n.get("controls.token.filenameLabel.text"))
                            .size(11.0)
                            .color(theme::TEXT_DIM),
                    );
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut app.config.save_options.token_name)
                                .desired_width(ui.available_width()),
                        )
                        .changed()
                    {
                        app.config.save_options.token_name =
                            strip_invalid_filename_chars(&app.config.save_options.token_name);
                    }

                    ui.add_space(6.0);
                    let rptok_on = app.config.save_options.export_rptok;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(i18n.t("Format"))
                                .size(11.0)
                                .color(theme::TEXT_DIM),
                        );
                        ui.add_enabled_ui(!rptok_on, |ui| {
                            if widgets::format_combo(
                                ui,
                                "export_hub_fmt",
                                &mut app.config.save_options.token_format,
                            ) {
                                app.preview_dirty = true;
                            }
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
                                    "{}x{}  {}",
                                    app.config.composition.overlay_width,
                                    app.config.composition.overlay_height,
                                    est
                                ))
                                .size(10.5)
                                .monospace()
                                .color(theme::TEXT_DIM),
                            );
                        });
                    });

                    if !rptok_on && app.config.save_options.token_format == OutputImageFormat::Jpg {
                        ui.add_space(5.0);
                        let mut q = app.config.composition.export_quality as u32;
                        if widgets::scrub_bar_u32(
                            ui,
                            "exp_quality",
                            i18n.t("Quality"),
                            &mut q,
                            30..=100,
                            "%",
                        ) {
                            app.config.composition.export_quality = q.clamp(30, 100) as u8;
                            app.preview_dirty = true;
                        }
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(i18n.t("JPG Matte Background"))
                                    .size(10.5)
                                    .color(theme::TEXT_DIM),
                            );
                            let [mr, mg, mb] = app.config.save_options.jpg_matte_rgb;
                            let mut col = Color32::from_rgb(mr, mg, mb);
                            if egui::color_picker::color_edit_button_srgba(
                                ui,
                                &mut col,
                                egui::color_picker::Alpha::Opaque,
                            )
                            .changed()
                            {
                                app.config.save_options.jpg_matte_rgb =
                                    [col.r(), col.g(), col.b()];
                                app.preview_dirty = true;
                            }
                        });
                        ui.label(
                            RichText::new(i18n.t("Warning: JPG removes transparency!"))
                                .size(10.0)
                                .color(theme::STATUS_WARN),
                        );
                    } else if !rptok_on
                        && app.config.save_options.token_format == OutputImageFormat::Webp
                    {
                        ui.add_space(5.0);
                        let mut q = app.config.composition.export_quality as u32;
                        if widgets::scrub_bar_u32(
                            ui,
                            "exp_webp_quality",
                            i18n.t("WebP Quality"),
                            &mut q,
                            1..=100,
                            "%",
                        ) {
                            app.config.composition.export_quality = q.clamp(1, 100) as u8;
                            app.preview_dirty = true;
                        }
                        ui.label(
                            RichText::new(if app.config.composition.export_quality >= 100 {
                                i18n.t("Lossless RGBA WebP (full alpha preserved)")
                            } else {
                                i18n.t("100% = Lossless")
                            })
                            .size(10.0)
                            .color(theme::TEXT_MUTED),
                        );
                    }

                    ui.add_space(6.0);
                    ui.checkbox(
                        &mut app.config.save_options.use_file_numbering,
                        i18n.get("controls.useFileNumberingCheckbox.text"),
                    );
                    if app.config.save_options.use_file_numbering {
                        ui.horizontal(|ui| {
                            ui.add_space(16.0);
                            ui.label(
                                RichText::new(i18n.t("Start Suffix:"))
                                    .size(11.0)
                                    .color(theme::TEXT_DIM),
                            );
                            if ui
                                .add(
                                    egui::TextEdit::singleline(
                                        &mut app.config.save_options.file_name_suffix,
                                    )
                                    .desired_width(72.0),
                                )
                                .changed()
                            {
                                app.config.save_options.file_name_suffix = app
                                    .config
                                    .save_options
                                    .file_name_suffix
                                    .chars()
                                    .filter(|c| c.is_ascii_digit())
                                    .take(8)
                                    .collect();
                            }
                        });
                    }

                    if ui
                        .checkbox(
                            &mut app.config.composition.auto_crop_export,
                            i18n.t("Auto-crop transparent margins"),
                        )
                        .on_hover_text(i18n.t("Uncheck for intentionally asymmetric frames"))
                        .changed()
                    {
                        app.preview_dirty = true;
                    }

                    if ui
                        .checkbox(
                            &mut app.config.save_options.export_rptok,
                            i18n.t("Export / drag as MapTool .rptok archive"),
                        )
                        .on_hover_text(i18n.t(
                            "Packages token and portrait images inside a MapTool-compatible .rptok ZIP",
                        ))
                        .changed()
                    {
                        app.preview_dirty = true;
                    }

                    ui.add_space(10.0);

                    // Primary Export Commit Buttons
                    let full_w = ui.available_width();
                    if ui
                        .add_enabled(
                            !app.dialog_in_flight,
                            egui::Button::new(
                                RichText::new(if crate::platform_rt::is_web() {
                                    i18n.t("Download Token  (Ctrl+S)")
                                } else {
                                    i18n.t("Save Token As...  (Ctrl+S)")
                                })
                                .size(12.0)
                                .strong()
                                .color(Color32::WHITE),
                            )
                            .min_size(Vec2::new(full_w, 30.0))
                            .fill(theme::ACCENT)
                            .stroke(Stroke::new(1.0_f32, theme::ACCENT_HOVER))
                            .corner_radius(theme::RADIUS),
                        )
                        .clicked()
                    {
                        app.save_token_dialog(ctx);
                    }

                    ui.add_space(5.0);
                    ui.horizontal(|ui| {
                        let half = (full_w - 6.0) * 0.5;
                        if ui
                            .add_enabled(
                                !app.dialog_in_flight && app.portrait_image.is_some(),
                                egui::Button::new(
                                    RichText::new(i18n.t("Foundry Ring..."))
                                        .size(11.0)
                                        .color(theme::TEXT),
                                )
                                .min_size(Vec2::new(half, 26.0))
                                .fill(theme::BG_CONTROL)
                                .stroke(Stroke::new(1.0_f32, theme::STROKE))
                                .corner_radius(theme::RADIUS),
                            )
                            .on_hover_text(i18n.t(
                                "Export transparent subject centered for Foundry v12+ Dynamic Token Ring",
                            ))
                            .clicked()
                        {
                            app.open_foundry_ring_save_async(ctx);
                        }
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(i18n.t("Copy Clipboard"))
                                        .size(11.0)
                                        .color(theme::TEXT),
                                )
                                .min_size(Vec2::new(half, 26.0))
                                .fill(theme::BG_CONTROL)
                                .stroke(Stroke::new(1.0_f32, theme::STROKE))
                                .corner_radius(theme::RADIUS),
                            )
                            .clicked()
                        {
                            app.copy_token_to_clipboard(ctx);
                        }
                    });
                },
            );

            // 3. Collapsible Portrait & Drag-Out Rules (desktop only — browsers cannot drag files out)
            #[cfg(not(target_arch = "wasm32"))]
            widgets::collapsible_section(
                ui,
                "exp_portrait_rules",
                i18n.t("Portrait & Drag-Out Rules"),
                false,
                |ui| {
                    let so = &mut app.config.save_options;
                    ui.label(
                        RichText::new(i18n.get("controls.portrait.filenameLabel.text"))
                            .size(11.0)
                            .color(theme::TEXT_DIM),
                    );
                    if so.use_token_name_for_portrait {
                        let mut bound = so.effective_portrait_name();
                        ui.add_enabled(
                            false,
                            egui::TextEdit::singleline(&mut bound)
                                .desired_width(ui.available_width()),
                        );
                    } else if ui
                        .add(
                            egui::TextEdit::singleline(&mut so.portrait_name)
                                .desired_width(ui.available_width()),
                        )
                        .changed()
                    {
                        so.portrait_name = strip_invalid_filename_chars(&so.portrait_name);
                    }

                    ui.add_space(4.0);
                    ui.checkbox(
                        &mut so.use_token_name_for_portrait,
                        i18n.get("controls.useTokenNameCheckbox.text"),
                    );
                    ui.add_enabled_ui(so.use_token_name_for_portrait, |ui| {
                        ui.horizontal(|ui| {
                            ui.add_space(16.0);
                            ui.label(
                                RichText::new(i18n.t("Suffix:"))
                                    .size(11.0)
                                    .color(theme::TEXT_DIM),
                            );
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut so.portrait_name_suffix)
                                        .desired_width(110.0),
                                )
                                .changed()
                            {
                                so.portrait_name_suffix =
                                    strip_invalid_filename_chars(&so.portrait_name_suffix);
                            }
                        });
                    });

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(i18n.t("Portrait Format:"))
                                .size(11.0)
                                .color(theme::TEXT_DIM),
                        );
                        widgets::format_combo(ui, "exp_portrait_fmt", &mut so.portrait_format);
                    });

                    ui.add_space(4.0);
                    ui.checkbox(
                        &mut so.save_portrait_on_drag,
                        i18n.get("controls.save_portrait.text"),
                    );
                    ui.add_enabled_ui(so.save_portrait_on_drag, |ui| {
                        ui.horizontal(|ui| {
                            ui.add_space(16.0);
                            ui.checkbox(
                                &mut so.use_background_on_drag,
                                i18n.get("controls.use_background.text"),
                            );
                        });
                    });
                },
            );
        });
}
