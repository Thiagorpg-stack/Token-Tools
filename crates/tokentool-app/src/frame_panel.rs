use crate::icons::AppIcon;
use crate::overlay_tree::OverlayDirNode;
use crate::sidebar::rgba_swatch_picker;
use crate::state::{FramesSubTab, TokenToolApp, WorkspaceMode};
use crate::theme;
use crate::widgets;
use egui::{Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};
use std::path::PathBuf;
use tokentool_core::OverlayTint;

/// Left 254px docked Frame Library + bottom Border Tint & Shadow controls for `Create` workspace.
pub fn draw_frame_library_panel(app: &mut TokenToolApp, ui: &mut Ui) {
    let i18n = app.i18n.clone();
    let total_count = app.cached_overlay_file_count();

    widgets::panel_header(ui, i18n.t("FRAMES"), |ui| {
        if widgets::icon_button(
            ui,
            &mut app.icons,
            AppIcon::Add,
            20.0,
            12.0,
            false,
            true,
            i18n.t("Open Procedural Frame Studio (Ctrl+Shift+F)"),
        )
        .clicked()
        {
            app.open_frame_studio();
        }
        if widgets::icon_button(
            ui,
            &mut app.icons,
            AppIcon::FolderAdd,
            20.0,
            12.0,
            false,
            true,
            i18n.t("Manage Overlay Folders (Ctrl+M)"),
        )
        .clicked()
        {
            app.open_manage_overlays();
        }
        ui.label(
            RichText::new(format!("{total_count}"))
                .size(10.0)
                .monospace()
                .color(theme::TEXT_MUTED),
        );
    });

    // Search + Category strip
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(8, 6))
        .show(ui, |ui| {
            // Search input with Spectrum Search icon
            egui::Frame::NONE
                .fill(theme::BG_INPUT)
                .stroke(Stroke::new(1.0_f32, theme::DIVIDER))
                .corner_radius(theme::RADIUS)
                .inner_margin(egui::Margin::symmetric(6, 3))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let search_img =
                            app.icons
                                .image(ui.ctx(), AppIcon::Search, 12.5, theme::ICON_IDLE);
                        ui.add(search_img);
                        ui.add(
                            egui::TextEdit::singleline(&mut app.overlay_search)
                                .hint_text(i18n.t("Search frames..."))
                                .frame(false)
                                .desired_width((ui.available_width() - 22.0).max(60.0)),
                        );
                        if !app.overlay_search.is_empty()
                            && widgets::icon_button(
                                ui,
                                &mut app.icons,
                                AppIcon::Close,
                                16.0,
                                10.0,
                                false,
                                true,
                                i18n.t("Clear search"),
                            )
                            .clicked()
                        {
                            app.overlay_search.clear();
                        }
                    });
                });

            ui.add_space(5.0);

            // Caching progress bar (only while thumbnail cache populates)
            if app.thumb_rx.is_some() && app.thumb_total > 0 {
                let frac = (app.thumb_loaded as f32 / app.thumb_total as f32).clamp(0.0, 1.0);
                let remaining = app.thumb_total.saturating_sub(app.thumb_loaded);
                ui.add(
                    egui::ProgressBar::new(frac)
                        .fill(theme::ACCENT)
                        .desired_height(14.0)
                        .text(
                            RichText::new(if i18n.is_pt_br() {
                                format!("Carregando {remaining}...")
                            } else {
                                format!("Caching {remaining}...")
                            })
                            .size(10.0)
                            .color(theme::ICON_ACTIVE),
                        ),
                );
                ui.add_space(4.0);
            }

            // Horizontal category filter tabs (slim scrollbar visible when needed so mouse users can reach all packs!)
            let subdirs: Vec<String> = app
                .overlay_tree
                .subdirs
                .iter()
                .map(|d| d.name.clone())
                .collect();
            egui::ScrollArea::horizontal()
                .id_salt("frame_cat_strip")
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        category_chip(ui, &mut app.frame_category_filter, "", i18n.t("All"));
                        category_chip(ui, &mut app.frame_category_filter, "__favs__", i18n.t("Favs"));
                        category_chip(
                            ui,
                            &mut app.frame_category_filter,
                            "__recent__",
                            i18n.t("Recent"),
                        );
                        for name in &subdirs {
                            category_chip(ui, &mut app.frame_category_filter, name, name);
                        }
                    });
                });
        });

    // Bottom docked Border Tint & Shadow section reserved space
    let tint_reserve = 178.0;
    let grid_h = (ui.available_height() - tint_reserve).max(140.0);

    // Filtered list
    let items = collect_filtered_overlays(app);
    let mut clicked_overlay: Option<PathBuf> = None;
    let mut toggle_fav: Option<PathBuf> = None;
    let checker = app.ensure_checker_texture(ui.ctx());

    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(8, 0))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("frame_grid_scroll")
                .max_height(grid_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if items.is_empty() {
                        ui.add_space(20.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new(i18n.t("No frames match this filter."))
                                    .size(11.0)
                                    .color(theme::TEXT_MUTED),
                            );
                        });
                    } else {
                        draw_frame_grid(
                            app,
                            ui,
                            &items,
                            &checker,
                            3,
                            &mut clicked_overlay,
                            &mut toggle_fav,
                        );
                    }
                });
        });

    // Bottom docked Border Tint & Inner Shadow
    ui.add_space(4.0);
    widgets::collapsible_section(
        ui,
        "sec_border_tint",
        i18n.t("Border Tint & Shadow"),
        true,
        |ui| {
            let mut color_changed = false;
            let mut shadow_changed = false;
            let mut tint = app.config.composition.overlay_tint;

            if widgets::faction_swatch_grid(ui, &mut tint.tint_color, &i18n) {
                color_changed = true;
            }
            ui.add_space(5.0);

            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(i18n.t("Custom Tint"))
                        .size(11.0)
                        .color(theme::TEXT_DIM),
                );
                if rgba_swatch_picker(ui, &mut tint.tint_color) {
                    color_changed = true;
                }
                if !tint.is_color_identity()
                    && widgets::desktop_button(ui, i18n.t("Reset"), false).clicked()
                {
                    let sh_op = tint.inner_shadow_opacity;
                    let sh_bl = tint.inner_shadow_blur;
                    tint = OverlayTint {
                        inner_shadow_opacity: sh_op,
                        inner_shadow_blur: sh_bl,
                        ..OverlayTint::default()
                    };
                    color_changed = true;
                }
            });
            ui.add_space(4.0);

            let mut sh_pct = tint.inner_shadow_opacity * 100.0;
            if widgets::scrub_bar_f32(
                ui,
                "border_inner_shadow",
                i18n.t("Inner Shadow"),
                &mut sh_pct,
                0.0..=100.0,
                "%",
                0,
            ) {
                tint.inner_shadow_opacity = (sh_pct / 100.0).clamp(0.0, 1.0);
                shadow_changed = true;
            }
            ui.add_space(3.0);
            if widgets::scrub_bar_f32(
                ui,
                "border_shadow_blur",
                i18n.t("Shadow Blur"),
                &mut tint.inner_shadow_blur,
                0.0..=24.0,
                "px",
                0,
            ) {
                shadow_changed = true;
            }

            if color_changed || shadow_changed {
                app.push_undo_coalesced("border_tint");
                app.config.composition.overlay_tint = tint;
                if color_changed {
                    app.overlay_tint_dirty = true;
                }
                app.preview_dirty = true;
            }
        },
    );

    if let Some(p) = toggle_fav {
        let pinned = app.config.toggle_favorite_overlay(p);
        app.set_status(
            ui.ctx(),
            if pinned {
                i18n.t("Pinned frame to Favorites")
            } else {
                i18n.t("Removed frame from Favorites")
            },
        );
    }
    if let Some(p) = clicked_overlay {
        app.select_overlay_path(ui.ctx(), &p);
    }
}

/// Full-workspace Frame Gallery shown under `Frames -> Browse Library`.
pub fn draw_full_frame_gallery(app: &mut TokenToolApp, ui: &mut Ui) {
    let i18n = app.i18n.clone();
    let checker = app.ensure_checker_texture(ui.ctx());
    let mut clicked_overlay: Option<PathBuf> = None;
    let mut toggle_fav: Option<PathBuf> = None;

    egui::Frame::NONE
        .fill(theme::BG_PANEL)
        .inner_margin(egui::Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                egui::Frame::NONE
                    .fill(theme::BG_INPUT)
                    .stroke(Stroke::new(1.0_f32, theme::DIVIDER))
                    .corner_radius(theme::RADIUS)
                    .inner_margin(egui::Margin::symmetric(8, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let img =
                                app.icons
                                    .image(ui.ctx(), AppIcon::Search, 13.0, theme::ICON_IDLE);
                            ui.add(img);
                            ui.add(
                                egui::TextEdit::singleline(&mut app.overlay_search)
                                    .hint_text(i18n.t("Search all token frames by name or folder..."))
                                    .frame(false)
                                    .desired_width(240.0),
                            );
                        });
                    });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::icon_text_button(
                        ui,
                        &mut app.icons,
                        AppIcon::Add,
                        i18n.t("New Procedural Frame"),
                        false,
                        true,
                        true,
                    )
                    .clicked()
                    {
                        app.frames_subtab = FramesSubTab::Studio;
                    }
                });
            });
            ui.add_space(6.0);
            let subdirs: Vec<String> = app
                .overlay_tree
                .subdirs
                .iter()
                .map(|d| d.name.clone())
                .collect();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                category_chip(ui, &mut app.frame_category_filter, "", i18n.t("All"));
                category_chip(ui, &mut app.frame_category_filter, "__favs__", i18n.t("Favorites"));
                category_chip(ui, &mut app.frame_category_filter, "__recent__", i18n.t("Recent"));
                for name in &subdirs {
                    category_chip(ui, &mut app.frame_category_filter, name, name);
                }
            });
        });

    let items = collect_filtered_overlays(app);
    egui::Frame::NONE
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            let cols = ((ui.available_width() / 128.0).floor() as usize).clamp(4, 10);
            egui::ScrollArea::vertical()
                .id_salt("full_frame_gallery_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    draw_frame_grid(
                        app,
                        ui,
                        &items,
                        &checker,
                        cols,
                        &mut clicked_overlay,
                        &mut toggle_fav,
                    );
                });
        });

    if let Some(p) = toggle_fav {
        app.config.toggle_favorite_overlay(p);
    }
    if let Some(p) = clicked_overlay {
        app.select_overlay_path(ui.ctx(), &p);
        app.workspace = WorkspaceMode::Create;
    }
}

fn category_chip(ui: &mut Ui, current: &mut String, key: &str, label: &str) {
    let active = current == key;
    let fill = if active {
        theme::ACCENT_SUBTLE
    } else {
        theme::BG_CONTROL
    };
    let stroke = if active {
        Stroke::new(1.0_f32, theme::ACCENT)
    } else {
        Stroke::new(1.0_f32, theme::DIVIDER)
    };
    let fg = if active {
        theme::ICON_ACTIVE
    } else {
        theme::TEXT_DIM
    };
    let resp = ui.add(
        egui::Button::new(RichText::new(label).size(10.5).color(fg))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(theme::RADIUS_SM),
    );
    if resp.clicked() {
        *current = key.to_string();
    }
}

fn collect_filtered_overlays(app: &TokenToolApp) -> Vec<PathBuf> {
    let query = app.overlay_search.trim().to_ascii_lowercase();
    let mut base: Vec<PathBuf> = match app.frame_category_filter.as_str() {
        "__favs__" => app
            .config
            .favorite_overlays
            .iter()
            .filter(|p| app.overlay_exists(p))
            .cloned()
            .collect(),
        "__recent__" => app
            .config
            .recent_overlays
            .iter()
            .filter(|p| app.overlay_exists(p))
            .cloned()
            .collect(),
        "" => app.collect_all_overlay_files(),
        dir_name => {
            let mut out = Vec::new();
            if let Some(sub) = app
                .overlay_tree
                .subdirs
                .iter()
                .find(|d| d.name == dir_name)
            {
                collect_node_files(sub, &mut out);
            }
            out
        }
    };

    if !query.is_empty() {
        base.retain(|p| {
            let s = p.to_string_lossy().to_ascii_lowercase();
            s.contains(&query)
        });
    }
    base
}

fn collect_node_files(node: &OverlayDirNode, out: &mut Vec<PathBuf>) {
    out.extend(node.files.iter().cloned());
    for d in &node.subdirs {
        collect_node_files(d, out);
    }
}

fn draw_frame_grid(
    app: &mut TokenToolApp,
    ui: &mut Ui,
    items: &[PathBuf],
    checker: &egui::TextureHandle,
    cols: usize,
    clicked_overlay: &mut Option<PathBuf>,
    toggle_fav: &mut Option<PathBuf>,
) {
    let gap = 6.0;
    let avail = ui.available_width();
    let card_w = ((avail - gap * (cols.saturating_sub(1) as f32)) / cols as f32).max(60.0);
    let thumb_h = card_w - 8.0;
    let card_h = thumb_h + 22.0;

    let star_tex_id = app.icons.texture_id(ui.ctx(), AppIcon::Star);

    for row in items.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for path in row {
                let selected = app.config.composition.overlay_path.as_ref() == Some(path);
                let is_fav = app.config.is_favorite_overlay(path);
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Overlay");
                let parent = path
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|s| s.to_str())
                    .unwrap_or("");

                let (rect, resp) =
                    ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::click());
                let painter = ui.painter_at(rect);

                let card_bg = if selected {
                    theme::ACCENT_SUBTLE
                } else if resp.hovered() {
                    theme::BG_CONTROL
                } else {
                    theme::BG_SECTION
                };
                let card_stroke = if selected {
                    Stroke::new(1.5_f32, theme::ACCENT)
                } else if resp.hovered() {
                    Stroke::new(1.0_f32, theme::STROKE)
                } else {
                    Stroke::new(1.0_f32, theme::DIVIDER)
                };
                painter.rect(rect, theme::RADIUS, card_bg, card_stroke, StrokeKind::Inside);

                // Thumbnail well with darkroom checkerboard
                let thumb_rect = Rect::from_min_size(
                    Pos2::new(rect.left() + 4.0, rect.top() + 4.0),
                    Vec2::new(card_w - 8.0, thumb_h - 4.0),
                );
                let uv = Rect::from_min_max(
                    Pos2::ZERO,
                    Pos2::new(thumb_rect.width() / 16.0, thumb_rect.height() / 16.0),
                );
                painter.image(checker.id(), thumb_rect, uv, Color32::WHITE);

                if let Some(tex) = app.overlay_thumbs.get(path) {
                    let sz = tex.size_vec2();
                    let s = ((thumb_rect.width() - 4.0) / sz.x.max(1.0))
                        .min((thumb_rect.height() - 4.0) / sz.y.max(1.0));
                    let draw_rect = Rect::from_center_size(thumb_rect.center(), sz * s);
                    painter.image(
                        tex.id(),
                        draw_rect,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }

                // Truncated caption
                let short_name: String = if stem.chars().count() > 11 {
                    format!("{}...", stem.chars().take(9).collect::<String>())
                } else {
                    stem.to_string()
                };
                painter.text(
                    Pos2::new(rect.center().x, rect.bottom() - 9.0),
                    Align2::CENTER_CENTER,
                    short_name,
                    FontId::proportional(10.0),
                    if selected {
                        theme::ICON_ACTIVE
                    } else {
                        theme::TEXT
                    },
                );

                // Favorite star hit target in top-right corner
                let star_rect = Rect::from_min_size(
                    Pos2::new(rect.right() - 18.0, rect.top() + 4.0),
                    Vec2::splat(14.0),
                );
                let pointer_in_star = ui
                    .input(|i| i.pointer.hover_pos())
                    .map(|p| star_rect.contains(p))
                    .unwrap_or(false);
                if is_fav || resp.hovered() {
                    let star_tint = if is_fav {
                        Color32::from_rgb(0xE8, 0xBC, 0x45)
                    } else if pointer_in_star {
                        theme::ICON_ACTIVE
                    } else {
                        theme::ICON_IDLE
                    };
                    painter.image(
                        star_tex_id,
                        star_rect.shrink(1.0),
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        star_tint,
                    );
                }

                let tip = if parent.is_empty() {
                    stem.to_string()
                } else {
                    format!("{stem}  ({parent})")
                };
                let clicked = resp.on_hover_text(tip).clicked();
                if clicked {
                    if pointer_in_star {
                        *toggle_fav = Some(path.clone());
                    } else {
                        *clicked_overlay = Some(path.clone());
                    }
                }
            }
        });
        ui.add_space(gap);
    }
}
