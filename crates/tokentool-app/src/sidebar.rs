use crate::state::{AccordionSection, OverlayDirNode, TokenToolApp};
use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};
use std::path::PathBuf;
use tokentool_core::{
    clean_file_name, step_overlay_size, OutputImageFormat, MAX_OVERLAY_SIZE, MIN_OVERLAY_SIZE,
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

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.button("💾 Save As...").clicked() {
                app.save_token_dialog(ui.ctx());
            }
            if ui.button("📋 Copy").clicked() {
                app.copy_token_to_clipboard(ui.ctx());
            }
            if ui.button("📥 Paste").clicked() {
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

fn draw_accordion_header(
    ui: &mut Ui,
    title: &str,
    section: AccordionSection,
    current: &mut AccordionSection,
) {
    let is_open = *current == section;
    let arrow = if is_open { "▼ " } else { "▶ " };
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
                    ui.add_space(14.0);
                    ui.label(app.i18n.get("controls.filenameSuffixLabel.text"));
                    ui.add(egui::TextEdit::singleline(&mut so.file_name_suffix).desired_width(64.0));
                });
            });

            ui.horizontal(|ui| {
                ui.label(app.i18n.get("controls.tokenSaveFormat.text"));
                format_combo(ui, "token_save_fmt", &mut so.token_format);
            });

            ui.checkbox(
                &mut so.export_rptok,
                app.i18n.get("controls.dragAsTokenCheckbox.text"),
            )
            .on_hover_text("Package token & portrait as a MapTool-compatible .rptok ZIP archive.");

            ui.separator();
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
                    ui.add_space(14.0);
                    ui.label(app.i18n.get("controls.portraitNameSuffixLabel.text"));
                    ui.add(
                        egui::TextEdit::singleline(&mut so.portrait_name_suffix)
                            .desired_width(90.0),
                    );
                });
            });

            ui.horizontal(|ui| {
                ui.label(app.i18n.get("controls.tokenSaveFormat.text"));
                format_combo(ui, "portrait_save_fmt", &mut so.portrait_format);
            });

            ui.separator();
            ui.checkbox(
                &mut so.save_portrait_on_drag,
                app.i18n.get("controls.save_portrait.text"),
            );
            ui.add_enabled_ui(so.save_portrait_on_drag, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    ui.checkbox(
                        &mut so.use_background_on_drag,
                        app.i18n.get("controls.use_background.text"),
                    );
                });
            });
        });
}

fn draw_background_options(app: &mut TokenToolApp, ui: &mut Ui) {
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(6, 6))
        .show(ui, |ui| {
            ui.label(app.i18n.get("options.pane.portrait.label.Background_Color"));
            let [r, g, b, a] = app.config.composition.background_color;
            let mut c = Color32::from_rgba_unmultiplied(r, g, b, a);
            if egui::color_picker::color_edit_button_srgba(
                ui,
                &mut c,
                egui::color_picker::Alpha::OnlyBlend,
            )
            .changed()
            {
                app.config.composition.background_color = [c.r(), c.g(), c.b(), c.a()];
                app.preview_dirty = true;
            }

            if ui
                .button(app.i18n.get("options.pane.portrait.button.remove_Background_Color"))
                .clicked()
            {
                app.config.composition.background_color = [0, 0, 0, 0];
                app.preview_dirty = true;
            }

            ui.add_space(10.0);
            if ui
                .button(app.i18n.get("options.pane.portrait.button.add_Background_Image"))
                .clicked()
            {
                if let Some(p) = tokentool_platform::pick_open_image(
                    "Select Background Image",
                    app.config.last_background_dir.as_deref(),
                ) {
                    if let Some(parent) = p.parent() {
                        app.config.last_background_dir = Some(parent.to_path_buf());
                    }
                    app.load_file_into_layer(
                        ui.ctx(),
                        &p,
                        Some(tokentool_core::ActiveLayer::Background),
                    );
                }
            }
            if ui
                .button(app.i18n.get("options.pane.portrait.button.remove_Background_Image"))
                .clicked()
            {
                app.background_image = None;
                app.background_tex = None;
                app.active_layer = tokentool_core::ActiveLayer::Portrait;
                app.preview_dirty = true;
            }
        });
}

fn draw_portrait_options(app: &mut TokenToolApp, ui: &mut Ui) {
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(6, 6))
        .show(ui, |ui| {
            if ui
                .button(app.i18n.get("options.pane.portrait.button.add_Portrait_Image"))
                .clicked()
            {
                if let Some(p) = tokentool_platform::pick_open_image(
                    "Select Portrait Image",
                    app.config.last_portrait_dir.as_deref(),
                ) {
                    if let Some(parent) = p.parent() {
                        app.config.last_portrait_dir = Some(parent.to_path_buf());
                    }
                    app.load_file_into_layer(
                        ui.ctx(),
                        &p,
                        Some(tokentool_core::ActiveLayer::Portrait),
                    );
                }
            }
            if ui
                .button(app.i18n.get("options.pane.portrait.button.remove_Portrait_Image"))
                .clicked()
            {
                app.portrait_image = None;
                app.portrait_tex = None;
                app.active_layer = tokentool_core::ActiveLayer::Portrait;
                app.preview_dirty = true;
            }

            ui.add_space(10.0);
            ui.label(RichText::new(app.i18n.get("options.pane.portrait.label.effects")).strong());
            ui.separator();

            let fx = &mut app.config.composition.portrait_effects;
            ui.label(app.i18n.get("options.pane.portrait.label.Opacity"));
            if ui.add(egui::Slider::new(&mut fx.opacity, 0.0..=1.0)).changed() {
                app.preview_dirty = true;
            }
            ui.label(app.i18n.get("options.pane.portrait.label.Gaussian_Blur"));
            if ui
                .add(egui::Slider::new(&mut fx.blur_radius, 0.0..=63.0))
                .changed()
            {
                app.preview_dirty = true;
            }
            ui.label(app.i18n.get("options.pane.portrait.label.Glow"));
            if ui
                .add(egui::Slider::new(&mut fx.glow_level, 0.0..=1.0))
                .changed()
            {
                app.preview_dirty = true;
            }
        });
}

fn draw_overlay_options(app: &mut TokenToolApp, ui: &mut Ui) {
    let mut clicked_overlay: Option<PathBuf> = None;

    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            // Selected overlay title + native dimensions OR caching progress bar
            if app.thumb_rx.is_some() && app.thumb_total > 0 {
                let frac = (app.thumb_loaded as f32 / app.thumb_total as f32).clamp(0.0, 1.0);
                let remaining = app.thumb_total.saturating_sub(app.thumb_loaded);
                ui.add(
                    egui::ProgressBar::new(frac)
                        .text(format!("Caching {remaining}..."))
                        .animate(true),
                );
            } else if let Some(ref ov) = app.current_overlay {
                ui.label(
                    RichText::new(&ov.name)
                        .color(Color32::from_rgb(220, 80, 80))
                        .strong()
                        .italics(),
                );
                ui.label(
                    RichText::new(format!("{} x {}", ov.native_width, ov.native_height))
                        .small()
                        .italics(),
                );
            }

            // Reserve space for bottom controls (~140px) so the tree scrolls cleanly
            let tree_h = (ui.available_height() - 145.0).max(120.0);
            egui::ScrollArea::vertical()
                .id_salt("overlay_tree_scroll")
                .max_height(tree_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // Virtual Recent folder (most recent first, max 10)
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
                                    if draw_overlay_leaf(app, ui, p) {
                                        clicked_overlay = Some(p.clone());
                                    }
                                }
                            });
                    }

                    // Overlay filesystem tree
                    let root = app.overlay_tree.clone();
                    for sub in &root.subdirs {
                        draw_overlay_dir_node(app, ui, sub, &mut clicked_overlay);
                    }
                    for f in &root.files {
                        if draw_overlay_leaf(app, ui, f) {
                            clicked_overlay = Some(f.clone());
                        }
                    }
                });

            ui.separator();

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
                    // Width row
                    ui.horizontal(|ui| {
                        ui.label("W");
                        if ui.small_button("−").clicked() {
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
                    // Height row
                    ui.horizontal(|ui| {
                        ui.label("H");
                        if ui.small_button("−").clicked() {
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
                    "🔒"
                } else {
                    "🔓"
                };
                if ui
                    .add_sized(Vec2::new(34.0, 44.0), egui::Button::new(lock_icon))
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

    if let Some(p) = clicked_overlay {
        app.select_overlay_path(ui.ctx(), &p);
    }
}

fn draw_overlay_dir_node(
    app: &TokenToolApp,
    ui: &mut Ui,
    node: &OverlayDirNode,
    clicked: &mut Option<PathBuf>,
) {
    egui::CollapsingHeader::new(&node.name)
        .id_salt(&node.path)
        .show(ui, |ui| {
            for sub in &node.subdirs {
                draw_overlay_dir_node(app, ui, sub, clicked);
            }
            for f in &node.files {
                if draw_overlay_leaf(app, ui, f) {
                    *clicked = Some(f.clone());
                }
            }
        });
}

fn draw_overlay_leaf(app: &TokenToolApp, ui: &mut Ui, path: &PathBuf) -> bool {
    let selected = app.config.composition.overlay_path.as_ref() == Some(path);
    let label = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Overlay");

    if let Some(tex) = app.overlay_thumbs.get(path) {
        let sz = tex.size_vec2();
        let scale = (96.0 / sz.x.max(1.0)).min(96.0 / sz.y.max(1.0));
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
                ui.add(
                    egui::Image::new((tex.id(), draw_sz))
                        .sense(Sense::click()),
                )
            })
            .inner;
        resp.on_hover_text(label).clicked()
    } else {
        ui.selectable_label(selected, label).clicked()
    }
}

pub fn format_combo(ui: &mut Ui, id: &str, fmt: &mut OutputImageFormat) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(fmt.extension())
        .width(80.0)
        .show_ui(ui, |ui| {
            for &candidate in OutputImageFormat::ALL {
                ui.selectable_value(fmt, candidate, candidate.extension());
            }
        });
}
