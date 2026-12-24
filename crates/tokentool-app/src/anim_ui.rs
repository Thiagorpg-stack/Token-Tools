use crate::state::rgba_to_texture;
use egui::{Color32, Pos2, Rect, RichText, Stroke, StrokeKind, TextureHandle, Vec2};
use image::RgbaImage;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Instant;
use tokentool_core::{
    composite_animated_portrait_frames, decode_gif_frames, render_animation_frame,
    render_animation_frames, write_animated_token_file, AnimatedOutputFormat, LoadedOverlay,
    PortraitMasks, TokenAnimationEffect, TokenAnimationSpec, TokenComposition,
};

enum AnimAsyncMsg {
    PickedGif(Option<PathBuf>),
    PickedSave {
        path: Option<PathBuf>,
        prefer_gif: bool,
    },
    ExportDone(Result<(usize, PathBuf), String>),
}

pub struct AnimStudioState {
    pub spec: TokenAnimationSpec,
    pub open: bool,
    pub playing: bool,
    pub gif_frames: Option<Vec<(RgbaImage, u32)>>,
    pub gif_source_name: Option<String>,
    preview_tex: Option<TextureHandle>,
    last_frame_idx: usize,
    start_time: Instant,
    busy: bool,
    status: Option<String>,
    last_dir: Option<PathBuf>,
    tx: Sender<AnimAsyncMsg>,
    rx: Receiver<AnimAsyncMsg>,
}

impl AnimStudioState {
    pub fn new(last_dir: Option<PathBuf>) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            spec: TokenAnimationSpec::default(),
            open: true,
            playing: true,
            gif_frames: None,
            gif_source_name: None,
            preview_tex: None,
            last_frame_idx: usize::MAX,
            start_time: Instant::now(),
            busy: false,
            status: None,
            last_dir,
            tx,
            rx,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        comp: &TokenComposition,
        overlay: Option<&LoadedOverlay>,
        background: Option<&RgbaImage>,
        portrait: Option<&RgbaImage>,
        masks: Option<&PortraitMasks>,
        default_stem: &str,
        checker_tex: Option<&TextureHandle>,
    ) -> bool {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                AnimAsyncMsg::PickedGif(path_opt) => {
                    self.busy = false;
                    if let Some(p) = path_opt {
                        self.last_dir = p.parent().map(PathBuf::from);
                        match std::fs::read(&p).map_err(|e| e.to_string()).and_then(|b| decode_gif_frames(&b)) {
                            Ok(frames) => {
                                let count = frames.len();
                                let name = p
                                    .file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("animated.gif")
                                    .to_string();
                                self.gif_frames = Some(frames);
                                self.gif_source_name = Some(name.clone());
                                self.last_frame_idx = usize::MAX;
                                self.status = Some(format!("Loaded animated GIF '{name}' ({count} frames)."));
                            }
                            Err(e) => {
                                self.status = Some(format!("GIF load failed: {e}"));
                            }
                        }
                    }
                }
                AnimAsyncMsg::PickedSave { path, prefer_gif } => {
                    if let Some(out_path) = path {
                        self.last_dir = out_path.parent().map(PathBuf::from);
                        let ext = out_path
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        let fmt = if ext == "gif" || (ext.is_empty() && prefer_gif) {
                            AnimatedOutputFormat::AnimatedGif
                        } else {
                            AnimatedOutputFormat::AnimatedWebp
                        };
                        let comp_c = comp.clone();
                        let ov_c = overlay.cloned();
                        let bg_c = background.cloned();
                        let port_c = portrait.cloned();
                        let masks_c = masks.cloned();
                        let spec_c = self.spec.clone();
                        let gif_c = self.gif_frames.clone();
                        let tx = self.tx.clone();
                        let ctx_clone = ctx.clone();
                        self.status = Some("Rendering animated token in parallel...".to_string());
                        std::thread::spawn(move || {
                            let frames = if let Some(ref gframes) = gif_c {
                                composite_animated_portrait_frames(
                                    &comp_c,
                                    ov_c.as_ref(),
                                    bg_c.as_ref(),
                                    gframes,
                                    masks_c.as_ref(),
                                )
                            } else {
                                render_animation_frames(
                                    &comp_c,
                                    ov_c.as_ref(),
                                    bg_c.as_ref(),
                                    port_c.as_ref(),
                                    masks_c.as_ref(),
                                    &spec_c,
                                )
                            };
                            let count = frames.len();
                            let res = write_animated_token_file(&frames, fmt, &out_path)
                                .map(|()| (count, out_path));
                            let _ = tx.send(AnimAsyncMsg::ExportDone(res));
                            ctx_clone.request_repaint();
                        });
                    } else {
                        self.busy = false;
                    }
                }
                AnimAsyncMsg::ExportDone(res) => {
                    self.busy = false;
                    match res {
                        Ok((count, path)) => {
                            let kb = std::fs::metadata(&path)
                                .map(|m| m.len() as f32 / 1024.0)
                                .unwrap_or(0.0);
                            self.status = Some(format!(
                                "Exported {count}-frame animation ({kb:.1} KB) -> {}",
                                path.file_name().and_then(|s| s.to_str()).unwrap_or("token")
                            ));
                        }
                        Err(e) => {
                            self.status = Some(format!("Animation export failed: {e}"));
                        }
                    }
                }
            }
        }

        // Update live preview frame at 160px so playback runs smoothly at real FPS
        let total_frames = if let Some(ref gf) = self.gif_frames {
            gf.len().max(1)
        } else {
            self.spec.frame_count.clamp(2, 60) as usize
        };
        let elapsed = self.start_time.elapsed().as_secs_f32();
        let cur_idx = if self.playing {
            ((elapsed * self.spec.fps.clamp(1, 30) as f32) as usize) % total_frames
        } else {
            self.last_frame_idx.min(total_frames - 1)
        };

        if cur_idx != self.last_frame_idx || self.preview_tex.is_none() {
            let mut preview_comp = comp.clone();
            let scale_ratio = 160.0 / comp.overlay_width.max(comp.overlay_height).max(1) as f64;
            preview_comp.overlay_width = ((comp.overlay_width as f64 * scale_ratio).round() as u32).max(32);
            preview_comp.overlay_height = ((comp.overlay_height as f64 * scale_ratio).round() as u32).max(32);
            preview_comp.portrait_transform.scale *= scale_ratio;
            preview_comp.portrait_transform.translate_x *= scale_ratio;
            preview_comp.portrait_transform.translate_y *= scale_ratio;
            preview_comp.background_transform.scale *= scale_ratio;
            preview_comp.background_transform.translate_x *= scale_ratio;
            preview_comp.background_transform.translate_y *= scale_ratio;

            let frame_img = if let Some(ref gf) = self.gif_frames {
                let (ref gimg, _) = gf[cur_idx % gf.len()];
                tokentool_core::compose_token_for_export_with_masks(
                    &preview_comp,
                    overlay,
                    background,
                    Some(gimg),
                    masks,
                    (preview_comp.overlay_width, preview_comp.overlay_height),
                )
            } else {
                let phase = cur_idx as f32 / total_frames as f32;
                render_animation_frame(
                    &preview_comp,
                    overlay,
                    background,
                    portrait,
                    masks,
                    &self.spec,
                    phase,
                )
            };
            self.preview_tex = Some(rgba_to_texture(ctx, "anim_studio_preview", &frame_img));
            self.last_frame_idx = cur_idx;
        }

        if self.playing && self.open {
            ctx.request_repaint_after(std::time::Duration::from_millis(
                self.spec.frame_delay_ms().max(33) as u64,
            ));
        }

        let mut open = self.open;
        egui::Window::new("Animated Token Studio (WebP / GIF)")
            .id(egui::Id::new("anim_studio_window"))
            .open(&mut open)
            .default_size(Vec2::new(600.0, 420.0))
            .min_size(Vec2::new(520.0, 360.0))
            .resizable(true)
            .collapsible(true)
            .show(ctx, |ui| {
                ui.columns(2, |cols| {
                    // Left: live looping preview
                    cols[0].vertical_centered(|ui| {
                        let side = 220.0f32;
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(side), egui::Sense::hover());
                        let painter = ui.painter_at(rect);
                        if let Some(chk) = checker_tex {
                            let uv = Rect::from_min_max(
                                Pos2::ZERO,
                                Pos2::new(rect.width() / 16.0, rect.height() / 16.0),
                            );
                            painter.image(chk.id(), rect, uv, Color32::WHITE);
                        } else {
                            painter.rect_filled(rect, 4.0, Color32::from_gray(38));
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

                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if ui
                                .button(if self.playing { "Pause" } else { "Play" })
                                .clicked()
                            {
                                self.playing = !self.playing;
                            }
                            ui.label(format!(
                                "Frame {}/{}  ({}x{} px)",
                                cur_idx + 1,
                                total_frames,
                                comp.overlay_width,
                                comp.overlay_height
                            ));
                        });

                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(
                                    !self.busy,
                                    egui::Button::new(RichText::new("Export Animated WebP").strong()),
                                )
                                .on_hover_text("Lossless RGBA looping WebP for Foundry VTT / Roll20 / Alchemy")
                                .clicked()
                            {
                                self.busy = true;
                                let tx = self.tx.clone();
                                let dir = self.last_dir.clone();
                                let def = format!("{default_stem}_anim.webp");
                                let ctx_clone = ctx.clone();
                                std::thread::spawn(move || {
                                    let path = tokentool_platform::pick_save_animated(
                                        dir.as_deref(),
                                        &def,
                                        false,
                                    );
                                    let _ = tx.send(AnimAsyncMsg::PickedSave {
                                        path,
                                        prefer_gif: false,
                                    });
                                    ctx_clone.request_repaint();
                                });
                            }
                            if ui
                                .add_enabled(!self.busy, egui::Button::new("Export GIF"))
                                .clicked()
                            {
                                self.busy = true;
                                let tx = self.tx.clone();
                                let dir = self.last_dir.clone();
                                let def = format!("{default_stem}_anim.gif");
                                let ctx_clone = ctx.clone();
                                std::thread::spawn(move || {
                                    let path = tokentool_platform::pick_save_animated(
                                        dir.as_deref(),
                                        &def,
                                        true,
                                    );
                                    let _ = tx.send(AnimAsyncMsg::PickedSave {
                                        path,
                                        prefer_gif: true,
                                    });
                                    ctx_clone.request_repaint();
                                });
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

                    // Right: animation parameters & GIF source
                    cols[1].vertical(|ui| {
                        ui.label(RichText::new("Procedural Loop Effect").strong());
                        let mut changed = false;
                        for eff in TokenAnimationEffect::ALL {
                            if ui
                                .radio_value(&mut self.spec.effect, eff, eff.label())
                                .changed()
                            {
                                self.gif_frames = None;
                                self.gif_source_name = None;
                                changed = true;
                            }
                        }

                        ui.separator();
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut self.spec.frame_count, 8..=48)
                                    .text("Frames"),
                            )
                            .changed();
                        changed |= ui
                            .add(egui::Slider::new(&mut self.spec.fps, 6..=30).text("FPS"))
                            .changed();
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut self.spec.intensity, 0.2..=1.8)
                                    .fixed_decimals(2)
                                    .text("Intensity"),
                            )
                            .changed();
                        changed |= ui.checkbox(&mut self.spec.reverse, "Reverse Direction").changed();

                        if matches!(
                            self.spec.effect,
                            TokenAnimationEffect::PulseAura | TokenAnimationEffect::ShimmerSweep
                        ) {
                            ui.horizontal(|ui| {
                                ui.label("Effect Color:");
                                let mut c = Color32::from_rgba_unmultiplied(
                                    self.spec.accent_color[0],
                                    self.spec.accent_color[1],
                                    self.spec.accent_color[2],
                                    self.spec.accent_color[3],
                                );
                                if egui::color_picker::color_edit_button_srgba(
                                    ui,
                                    &mut c,
                                    egui::color_picker::Alpha::OnlyBlend,
                                )
                                .changed()
                                {
                                    self.spec.accent_color = [c.r(), c.g(), c.b(), c.a()];
                                    changed = true;
                                }
                            });
                        }

                        ui.separator();
                        ui.label(RichText::new("Or Use Animated GIF Portrait").strong());
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(!self.busy, egui::Button::new("Load Animated GIF..."))
                                .clicked()
                            {
                                self.busy = true;
                                let tx = self.tx.clone();
                                let dir = self.last_dir.clone();
                                let ctx_clone = ctx.clone();
                                std::thread::spawn(move || {
                                    let p = tokentool_platform::pick_open_gif(dir.as_deref());
                                    let _ = tx.send(AnimAsyncMsg::PickedGif(p));
                                    ctx_clone.request_repaint();
                                });
                            }
                            if self.gif_frames.is_some() && ui.small_button("Use Static Portrait").clicked() {
                                self.gif_frames = None;
                                self.gif_source_name = None;
                                changed = true;
                            }
                        });
                        if let Some(ref gname) = self.gif_source_name {
                            ui.label(RichText::new(format!("Active GIF: {gname}")).small().italics());
                        }

                        if changed {
                            self.last_frame_idx = usize::MAX;
                        }
                    });
                });
            });

        self.open = open;
        self.open
    }
}
