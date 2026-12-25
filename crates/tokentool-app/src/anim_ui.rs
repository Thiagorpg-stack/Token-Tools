use crate::icons::{AppIcon, IconAtlas};
use crate::platform_rt::{Duration, Instant};
use crate::state::rgba_to_texture;
use crate::theme;
use crate::widgets;
use egui::{Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2};
use image::RgbaImage;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
#[cfg(target_arch = "wasm32")]
use tokentool_core::encode_animated_token_bytes;
#[cfg(not(target_arch = "wasm32"))]
use tokentool_core::write_animated_token_file;
use tokentool_core::{
    composite_animated_portrait_frames, decode_gif_frames, render_animation_frame,
    render_animation_frames, AnimatedOutputFormat, LoadedOverlay, PortraitMasks,
    TokenAnimationEffect, TokenAnimationSpec, TokenComposition,
};

#[allow(dead_code)]
enum AnimAsyncMsg {
    PickedGif(Option<PathBuf>),
    WebPickedGif(Option<(String, Vec<u8>)>),
    PickedSave {
        path: Option<PathBuf>,
        prefer_gif: bool,
    },
    WebTriggerExport {
        filename: String,
        prefer_gif: bool,
    },
    ExportDone(Result<(usize, PathBuf), String>),
}

pub struct AnimStudioState {
    pub spec: TokenAnimationSpec,
    pub playing: bool,
    pub gif_frames: Option<Vec<(RgbaImage, u32)>>,
    pub gif_source_name: Option<String>,
    preview_tex: Option<TextureHandle>,
    last_frame_idx: usize,
    cur_frame_idx: usize,
    last_tick: Instant,
    accum_ms: f32,
    last_input_hash: u64,
    busy: bool,
    status: Option<String>,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    last_dir: Option<PathBuf>,
    tx: Sender<AnimAsyncMsg>,
    rx: Receiver<AnimAsyncMsg>,
}

impl AnimStudioState {
    pub fn new(last_dir: Option<PathBuf>) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            spec: TokenAnimationSpec::default(),
            playing: true,
            gif_frames: None,
            gif_source_name: None,
            preview_tex: None,
            last_frame_idx: usize::MAX,
            cur_frame_idx: 0,
            last_tick: Instant::now(),
            accum_ms: 0.0,
            last_input_hash: 0,
            busy: false,
            status: None,
            last_dir,
            tx,
            rx,
        }
    }

    fn compute_input_hash(
        comp: &TokenComposition,
        overlay: Option<&LoadedOverlay>,
        background: Option<&RgbaImage>,
        portrait: Option<&RgbaImage>,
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
        if let Some(ov) = overlay {
            (ov.overlay_rgba.as_raw().as_ptr() as usize).hash(&mut h);
            ov.name.hash(&mut h);
            ov.native_width.hash(&mut h);
            ov.native_height.hash(&mut h);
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
        comp.overlay_opacity.to_bits().hash(&mut h);
        comp.clip_portrait.hash(&mut h);
        comp.overlay_use_as_base.hash(&mut h);
        comp.background_color.hash(&mut h);
        comp.overlay_tint.tint_color.hash(&mut h);
        comp.overlay_tint.hue_shift_deg.to_bits().hash(&mut h);
        comp.overlay_tint.saturation.to_bits().hash(&mut h);
        comp.overlay_tint.brightness.to_bits().hash(&mut h);
        comp.overlay_tint.inner_shadow_opacity.to_bits().hash(&mut h);
        comp.overlay_tint.inner_shadow_blur.to_bits().hash(&mut h);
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

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    pub fn clear_gif(&mut self) {
        self.gif_frames = None;
        self.gif_source_name = None;
        self.cur_frame_idx = 0;
        self.accum_ms = 0.0;
        self.last_frame_idx = usize::MAX;
    }

    pub fn pick_gif_async(&mut self, ctx: &egui::Context) {
        if self.busy {
            return;
        }
        self.busy = true;
        let tx = self.tx.clone();
        let ctx_clone = ctx.clone();
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(async move {
            let mut files = tokentool_platform::pick_open_files_bytes(
                "Load Animated GIF Portrait",
                "GIF Image",
                &["gif"],
                false,
            )
            .await;
            let _ = tx.send(AnimAsyncMsg::WebPickedGif(files.pop()));
            ctx_clone.request_repaint();
        });
        #[cfg(not(target_arch = "wasm32"))]
        {
            let dir = self.last_dir.clone();
            std::thread::spawn(move || {
                let p = tokentool_platform::pick_open_gif(dir.as_deref());
                let _ = tx.send(AnimAsyncMsg::PickedGif(p));
                ctx_clone.request_repaint();
            });
        }
    }

    pub fn pick_save_async(&mut self, ctx: &egui::Context, default_stem: &str, prefer_gif: bool) {
        if self.busy {
            return;
        }
        let ext = if prefer_gif { "gif" } else { "webp" };
        let def = format!("{default_stem}_anim.{ext}");
        #[cfg(target_arch = "wasm32")]
        {
            let _ = self.tx.send(AnimAsyncMsg::WebTriggerExport {
                filename: def,
                prefer_gif,
            });
            ctx.request_repaint();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.busy = true;
            let tx = self.tx.clone();
            let dir = self.last_dir.clone();
            let ctx_clone = ctx.clone();
            std::thread::spawn(move || {
                let path = tokentool_platform::pick_save_animated(dir.as_deref(), &def, prefer_gif);
                let _ = tx.send(AnimAsyncMsg::PickedSave { path, prefer_gif });
                ctx_clone.request_repaint();
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show_embedded(
        &mut self,
        ui: &mut Ui,
        icons: &mut IconAtlas,
        i18n: &tokentool_assets::I18n,
        comp: &TokenComposition,
        overlay: Option<&LoadedOverlay>,
        background: Option<&RgbaImage>,
        portrait: Option<&RgbaImage>,
        masks: Option<&PortraitMasks>,
        default_stem: &str,
        checker_tex: Option<&TextureHandle>,
    ) {
        let ctx = ui.ctx().clone();

        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                AnimAsyncMsg::PickedGif(path_opt) => {
                    self.busy = false;
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(p) = path_opt {
                        self.last_dir = p.parent().map(PathBuf::from);
                        match std::fs::read(&p)
                            .map_err(|e| e.to_string())
                            .and_then(|b| decode_gif_frames(&b))
                        {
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
                                self.cur_frame_idx = 0;
                                self.accum_ms = 0.0;
                                self.status = Some(format!(
                                    "Loaded animated GIF '{name}' ({count} frames)."
                                ));
                            }
                            Err(e) => {
                                self.status = Some(format!("GIF load failed: {e}"));
                            }
                        }
                    }
                    #[cfg(target_arch = "wasm32")]
                    let _ = path_opt;
                }
                AnimAsyncMsg::WebPickedGif(file_opt) => {
                    self.busy = false;
                    if let Some((name, bytes)) = file_opt {
                        match decode_gif_frames(&bytes) {
                            Ok(frames) => {
                                let count = frames.len();
                                self.gif_frames = Some(frames);
                                self.gif_source_name = Some(name.clone());
                                self.last_frame_idx = usize::MAX;
                                self.cur_frame_idx = 0;
                                self.accum_ms = 0.0;
                                self.status = Some(format!(
                                    "Loaded animated GIF '{name}' ({count} frames)."
                                ));
                            }
                            Err(e) => {
                                self.status = Some(format!("GIF load failed: {e}"));
                            }
                        }
                    }
                }
                AnimAsyncMsg::WebTriggerExport {
                    filename,
                    prefer_gif,
                } => {
                    #[cfg(target_arch = "wasm32")]
                    {
                        let fmt = if prefer_gif {
                            AnimatedOutputFormat::AnimatedGif
                        } else {
                            AnimatedOutputFormat::AnimatedWebp
                        };
                        let frames = if let Some(ref gframes) = self.gif_frames {
                            composite_animated_portrait_frames(
                                comp,
                                overlay,
                                background,
                                gframes,
                                masks,
                            )
                        } else {
                            render_animation_frames(
                                comp,
                                overlay,
                                background,
                                portrait,
                                masks,
                                &self.spec,
                            )
                        };
                        let count = frames.len();
                        match encode_animated_token_bytes(&frames, fmt) {
                            Ok(bytes) => {
                                let mime = if prefer_gif { "image/gif" } else { "image/webp" };
                                let kb = bytes.len() as f32 / 1024.0;
                                match tokentool_platform::download_bytes(&filename, mime, &bytes) {
                                    Ok(()) => {
                                        self.status = Some(format!(
                                            "Downloaded {count}-frame animation ({kb:.1} KB) -> {filename}"
                                        ));
                                    }
                                    Err(e) => self.status = Some(format!("Download failed: {e}")),
                                }
                            }
                            Err(e) => self.status = Some(format!("Animation encode failed: {e}")),
                        }
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    let _ = (filename, prefer_gif);
                }
                AnimAsyncMsg::PickedSave { path, prefer_gif } => {
                    #[cfg(not(target_arch = "wasm32"))]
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
                    #[cfg(target_arch = "wasm32")]
                    {
                        let _ = (path, prefer_gif);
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

        let input_hash = Self::compute_input_hash(comp, overlay, background, portrait, masks);
        if input_hash != self.last_input_hash {
            self.last_input_hash = input_hash;
            self.last_frame_idx = usize::MAX;
        }

        let now = Instant::now();
        let dt_ms = (now.saturating_duration_since(self.last_tick).as_secs_f32() * 1000.0).min(250.0);
        self.last_tick = now;

        let total_frames = if let Some(ref gf) = self.gif_frames {
            gf.len().max(1)
        } else {
            self.spec.frame_count.clamp(2, 60) as usize
        };
        self.cur_frame_idx = self.cur_frame_idx.min(total_frames - 1);

        if self.playing && total_frames > 1 {
            self.accum_ms += dt_ms;
            let mut steps = 0usize;
            while steps < total_frames {
                let frame_delay = if let Some(ref gf) = self.gif_frames {
                    gf[self.cur_frame_idx % gf.len()].1.max(20) as f32
                } else {
                    self.spec.frame_delay_ms().max(16) as f32
                };
                if self.accum_ms >= frame_delay {
                    self.accum_ms -= frame_delay;
                    self.cur_frame_idx = (self.cur_frame_idx + 1) % total_frames;
                    steps += 1;
                } else {
                    break;
                }
            }
            if steps >= total_frames {
                self.accum_ms = 0.0;
            }
        } else {
            self.accum_ms = 0.0;
        }
        let cur_idx = self.cur_frame_idx;

        if cur_idx != self.last_frame_idx || self.preview_tex.is_none() {
            let mut preview_comp = comp.clone();
            let scale_ratio = 180.0 / comp.overlay_width.max(comp.overlay_height).max(1) as f64;
            preview_comp.overlay_width =
                ((comp.overlay_width as f64 * scale_ratio).round() as u32).max(32);
            preview_comp.overlay_height =
                ((comp.overlay_height as f64 * scale_ratio).round() as u32).max(32);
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
            self.preview_tex = Some(rgba_to_texture(&ctx, "anim_studio_preview", &frame_img));
            self.last_frame_idx = cur_idx;
        }

        if self.playing && total_frames > 1 {
            let cur_delay = if let Some(ref gf) = self.gif_frames {
                gf[cur_idx % gf.len()].1.max(20) as f32
            } else {
                self.spec.frame_delay_ms().max(16) as f32
            };
            let wait_ms = ((cur_delay - self.accum_ms).ceil() as u64).clamp(16, 250);
            ctx.request_repaint_after(Duration::from_millis(wait_ms));
        }

        let total_rect = ui.available_rect_before_wrap();
        let right_w = 296.0_f32.min(total_rect.width() * 0.36);
        let stage_w = (total_rect.width() - right_w).max(320.0);
        let timeline_h = 56.0;

        let stage_rect = Rect::from_min_size(
            total_rect.min,
            Vec2::new(stage_w, (total_rect.height() - timeline_h).max(200.0)),
        );
        let timeline_rect = Rect::from_min_size(
            Pos2::new(total_rect.left(), stage_rect.bottom()),
            Vec2::new(stage_w, timeline_h),
        );
        let right_rect = Rect::from_min_size(
            Pos2::new(stage_rect.right(), total_rect.top()),
            Vec2::new(right_w, total_rect.height()),
        );

        ui.painter().rect_filled(right_rect, 0.0, theme::BG_PANEL);
        ui.painter().rect_filled(timeline_rect, 0.0, theme::BG_PANEL);
        ui.painter().line_segment(
            [right_rect.left_top(), right_rect.left_bottom()],
            Stroke::new(1.0_f32, theme::DIVIDER),
        );
        ui.painter().line_segment(
            [timeline_rect.left_top(), timeline_rect.right_top()],
            Stroke::new(1.0_f32, theme::DIVIDER),
        );

        // CENTER STAGE: Live Animated Preview
        let mut stage_ui = ui.new_child(egui::UiBuilder::new().max_rect(stage_rect));
        stage_ui.vertical_centered(|ui| {
            let side = (stage_rect.height() - 78.0).min(stage_rect.width() - 80.0).clamp(180.0, 320.0);
            let top_pad = ((stage_rect.height() - side - 52.0) * 0.5).max(16.0);
            ui.add_space(top_pad);

            let (rect, _) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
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
            if let Some(ref tex) = self.preview_tex {
                painter.image(
                    tex.id(),
                    rect.shrink(12.0),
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

            ui.add_space(8.0);
            let info_text = if let Some(ref gf) = self.gif_frames {
                let dur_s = gf.iter().map(|(_, d)| (*d).max(20) as f32).sum::<f32>() / 1000.0;
                if i18n.is_pt_br() {
                    format!(
                        "{}x{} px  •  {} quadros GIF  (loop {:.2}s)",
                        comp.overlay_width, comp.overlay_height, total_frames, dur_s
                    )
                } else {
                    format!(
                        "{}x{} px  •  {} GIF frames  ({:.2}s loop)",
                        comp.overlay_width, comp.overlay_height, total_frames, dur_s
                    )
                }
            } else {
                let dur_s = total_frames as f32 / self.spec.fps.max(1) as f32;
                if i18n.is_pt_br() {
                    format!(
                        "{}x{} px  •  {} quadros @ {} FPS  (loop {:.2}s)",
                        comp.overlay_width, comp.overlay_height, total_frames, self.spec.fps, dur_s
                    )
                } else {
                    format!(
                        "{}x{} px  •  {} frames @ {} FPS  ({:.2}s loop)",
                        comp.overlay_width, comp.overlay_height, total_frames, self.spec.fps, dur_s
                    )
                }
            };
            ui.label(
                RichText::new(info_text)
                    .size(10.5)
                    .monospace()
                    .color(theme::TEXT_DIM),
            );
            if let Some(ref msg) = self.status {
                ui.add_space(3.0);
                ui.label(RichText::new(msg).size(10.5).color(theme::status_color(msg)));
            }
        });

        // BOTTOM TIMELINE SCRUBBER
        let mut tl_ui = ui.new_child(
            egui::UiBuilder::new().max_rect(timeline_rect.shrink2(Vec2::new(14.0, 10.0))),
        );
        tl_ui.horizontal_centered(|ui| {
            let play_ico = if self.playing {
                AppIcon::Pause
            } else {
                AppIcon::Play
            };
            if widgets::icon_button(
                ui,
                icons,
                play_ico,
                28.0,
                14.0,
                self.playing,
                true,
                if self.playing { i18n.t("Pause") } else { i18n.t("Play") },
            )
            .clicked()
            {
                self.playing = !self.playing;
            }
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!("F {:02}/{:02}", cur_idx + 1, total_frames))
                    .size(11.0)
                    .monospace()
                    .color(theme::TEXT_STRONG),
            );
            ui.add_space(6.0);

            let mut frame_f = (cur_idx + 1) as f32;
            let slider_w = (ui.available_width() - 10.0).max(120.0);
            ui.allocate_ui(Vec2::new(slider_w, 22.0), |ui| {
                if widgets::scrub_bar_f32(
                    ui,
                    "anim_timeline_scrub",
                    i18n.t("Timeline"),
                    &mut frame_f,
                    1.0..=(total_frames as f32),
                    "",
                    0,
                ) {
                    self.playing = false;
                    self.cur_frame_idx =
                        (frame_f.round() as usize).saturating_sub(1).min(total_frames - 1);
                    self.accum_ms = 0.0;
                    self.last_frame_idx = usize::MAX;
                }
            });
        });

        // RIGHT INSPECTOR: 5 Spectrum-Icon Loop Effects + Timing + GIF Source
        let mut right_ui = ui.new_child(egui::UiBuilder::new().max_rect(right_rect));
        widgets::panel_header(&mut right_ui, i18n.t("ANIMATION STUDIO"), |_| {});

        let mut changed = false;
        egui::ScrollArea::vertical()
            .id_salt("anim_right_scroll")
            .auto_shrink([false, false])
            .show(&mut right_ui, |ui| {
                widgets::collapsible_section(
                    ui,
                    "anim_effects",
                    i18n.t("Procedural Loop Effects"),
                    true,
                    |ui| {
                        let eff_rows = [
                            (TokenAnimationEffect::SpinOverlay, AppIcon::RotateAnim),
                            (TokenAnimationEffect::PulseAura, AppIcon::Glow),
                            (TokenAnimationEffect::ShimmerSweep, AppIcon::Shimmer),
                            (TokenAnimationEffect::FloatHover, AppIcon::Float),
                            (TokenAnimationEffect::HueCycleOverlay, AppIcon::Hue),
                        ];
                        let full_w = ui.available_width();
                        for (eff, ico) in eff_rows {
                            let active = self.gif_frames.is_none() && self.spec.effect == eff;
                            let (rect, resp) =
                                ui.allocate_exact_size(Vec2::new(full_w, 28.0), Sense::click());
                            let fill = if active {
                                theme::ACCENT_SUBTLE
                            } else if resp.hovered() {
                                theme::BG_CONTROL_HOVER
                            } else {
                                theme::BG_CONTROL
                            };
                            let stroke = if active {
                                Stroke::new(1.0_f32, theme::ACCENT)
                            } else {
                                Stroke::new(1.0_f32, theme::DIVIDER)
                            };
                            ui.painter()
                                .rect(rect, theme::RADIUS, fill, stroke, StrokeKind::Inside);
                            let tex_id = icons.texture_id(&ctx, ico);
                            ui.painter().image(
                                tex_id,
                                Rect::from_center_size(
                                    Pos2::new(rect.left() + 16.0, rect.center().y),
                                    Vec2::splat(15.0),
                                ),
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                if active {
                                    theme::ICON_ACTIVE
                                } else {
                                    theme::ICON_IDLE
                                },
                            );
                            ui.painter().text(
                                Pos2::new(rect.left() + 32.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                i18n.t(eff.label()),
                                FontId::proportional(11.5),
                                if active {
                                    theme::ICON_ACTIVE
                                } else {
                                    theme::TEXT
                                },
                            );
                            if resp.clicked() {
                                self.spec.effect = eff;
                                self.gif_frames = None;
                                self.gif_source_name = None;
                                changed = true;
                            }
                            ui.add_space(3.0);
                        }
                    },
                );

                widgets::collapsible_section(
                    ui,
                    "anim_timing",
                    i18n.t("Playback & Tuning"),
                    true,
                    |ui| {
                        let is_gif = self.gif_frames.is_some();
                        if is_gif {
                            ui.label(
                                RichText::new(i18n.t(
                                    "Using imported GIF frame timings. Pick an effect or click Use Static for procedural tuning.",
                                ))
                                .size(10.0)
                                .color(theme::TEXT_MUTED),
                            );
                            ui.add_space(4.0);
                        }
                        ui.add_enabled_ui(!is_gif, |ui| {
                            changed |= widgets::scrub_bar_u32(
                                ui,
                                "anim_frames",
                                i18n.t("Frame Count"),
                                &mut self.spec.frame_count,
                                8..=48,
                                "",
                            );
                            ui.add_space(4.0);
                            changed |= widgets::scrub_bar_u32(
                                ui,
                                "anim_fps",
                                i18n.t("Frame Rate"),
                                &mut self.spec.fps,
                                6..=30,
                                " fps",
                            );
                            ui.add_space(4.0);
                            let mut inten = self.spec.intensity * 100.0;
                            if widgets::scrub_bar_f32(
                                ui,
                                "anim_int",
                                i18n.t("Intensity"),
                                &mut inten,
                                20.0..=180.0,
                                "%",
                                0,
                            ) {
                                self.spec.intensity = (inten / 100.0).clamp(0.2, 1.8);
                                changed = true;
                            }
                            ui.add_space(5.0);
                            changed |= ui
                                .checkbox(&mut self.spec.reverse, i18n.t("Reverse Direction"))
                                .changed();

                            if matches!(
                                self.spec.effect,
                                TokenAnimationEffect::PulseAura | TokenAnimationEffect::ShimmerSweep
                            ) {
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(i18n.t("Accent Color"))
                                            .size(11.0)
                                            .color(theme::TEXT_DIM),
                                    );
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
                        });
                    },
                );

                widgets::collapsible_section(
                    ui,
                    "anim_gif_src",
                    i18n.t("Animated GIF Portrait"),
                    false,
                    |ui| {
                        if let Some(ref gname) = self.gif_source_name {
                            ui.label(
                                RichText::new(if i18n.is_pt_br() {
                                    format!("GIF Ativo: {gname}")
                                } else {
                                    format!("Active GIF: {gname}")
                                })
                                .size(11.0)
                                .color(theme::TEXT_STRONG),
                            );
                            ui.add_space(4.0);
                        }
                        ui.horizontal(|ui| {
                            if widgets::icon_text_button(
                                ui,
                                icons,
                                AppIcon::Open,
                                i18n.t("Load GIF..."),
                                false,
                                false,
                                !self.busy,
                            )
                            .clicked()
                            {
                                self.pick_gif_async(&ctx);
                            }
                            if self.gif_frames.is_some()
                                && widgets::desktop_button(ui, i18n.t("Use Static"), false)
                                    .clicked()
                            {
                                self.clear_gif();
                                changed = true;
                            }
                        });
                    },
                );

                widgets::collapsible_section(
                    ui,
                    "anim_export",
                    i18n.t("Export Animated Token"),
                    true,
                    |ui| {
                        let full_w = ui.available_width();
                        if ui
                            .add_enabled(
                                !self.busy,
                                egui::Button::new(
                                    RichText::new(i18n.t("Export Animated WebP..."))
                                        .size(11.5)
                                        .strong()
                                        .color(Color32::WHITE),
                                )
                                .min_size(Vec2::new(full_w, 28.0))
                                .fill(theme::ACCENT)
                                .stroke(Stroke::new(1.0_f32, theme::ACCENT_HOVER))
                                .corner_radius(theme::RADIUS),
                            )
                            .on_hover_text(i18n.t(
                                "Lossless RGBA looping WebP for Foundry VTT, Roll20 & Alchemy",
                            ))
                            .clicked()
                        {
                            self.pick_save_async(&ctx, default_stem, false);
                        }
                        ui.add_space(5.0);
                        if ui
                            .add_enabled(
                                !self.busy,
                                egui::Button::new(
                                    RichText::new(i18n.t("Export Animated GIF..."))
                                        .size(11.5)
                                        .color(theme::TEXT),
                                )
                                .min_size(Vec2::new(full_w, 26.0))
                                .fill(theme::BG_CONTROL)
                                .stroke(Stroke::new(1.0_f32, theme::STROKE))
                                .corner_radius(theme::RADIUS),
                            )
                            .clicked()
                        {
                            self.pick_save_async(&ctx, default_stem, true);
                        }
                    },
                );
            });

        if changed {
            self.last_frame_idx = usize::MAX;
        }
    }
}
