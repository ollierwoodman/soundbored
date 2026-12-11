//! Trim editor: pick the part of a clip (or a long download) to keep.

use eframe::egui;

use std::sync::Arc;

use egui::{Id, Pos2, Rect, Sense, Stroke, Ui, Vec2};

use super::app::SoundboredApp;
use super::jobs::{JobResult, TrimSource, TrimTarget, err_string};
use super::theme;
use super::widgets;
use crate::audio::decode::{self, MAX_CLIP_MS};
use crate::library::{Clip, new_clip_id, unix_now};

const BUCKETS: usize = 800;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Handle {
    Start,
    End,
}

pub struct TrimEditor {
    target: TrimTarget,
    source: TrimSource,
    pub previewing: bool,
    start_ms: u64,
    end_ms: u64,
    name: String,
    dragging: Option<Handle>,
    error: Option<String>,
}

impl TrimEditor {
    pub fn new(target: TrimTarget, source: TrimSource, existing: Option<&Clip>) -> TrimEditor {
        let duration = source.scan.duration_ms;
        let (start_ms, end_ms, name) = match (&target, existing) {
            (TrimTarget::Existing(_), Some(c)) => {
                (c.trim_start_ms.min(duration), c.trim_end_ms.unwrap_or(duration).min(duration), c.name.clone())
            }
            (TrimTarget::New { name, .. }, _) => (0, duration.min(10_000), name.clone()),
            _ => (0, duration, String::new()),
        };
        TrimEditor { target, source, previewing: false, start_ms, end_ms: end_ms.max(start_ms + 1), name, dragging: None, error: None }
    }

    fn duration(&self) -> u64 {
        self.source.scan.duration_ms.max(1)
    }

    /// Delete the temporary download, if any.
    pub fn discard(&self) {
        if self.source.temporary {
            let _ = std::fs::remove_file(&self.source.path);
        }
    }

    fn waveform(&mut self, ui: &mut Ui) {
        let p = theme::pal(ui.ctx());
        let size = Vec2::new(ui.available_width(), 132.0);
        let (outer, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let ruler_h = 18.0;
        // Inset so the handle grips are never clipped at the ends.
        let rect = Rect::from_min_max(outer.min + Vec2::new(8.0, ruler_h), outer.max - Vec2::new(8.0, 0.0));
        let painter = ui.painter_at(outer);
        painter.rect_filled(rect, 6.0, theme::c(p.sidebar));
        let dur = self.duration() as f32;
        let x_of = |ms: u64| rect.left() + rect.width() * (ms as f32 / dur);
        let ms_at = |x: f32| (((x - rect.left()) / rect.width()).clamp(0.0, 1.0) * dur) as u64;

        // Time ruler: a tick per second (per 5 s on long downloads).
        let step = if dur > 30_000.0 {
            5_000.0
        } else if dur > 8_000.0 {
            1_000.0
        } else {
            500.0
        };
        let mut t = 0.0;
        while t <= dur {
            let x = rect.left() + rect.width() * t / dur;
            painter.line_segment([Pos2::new(x, outer.top() + 12.0), Pos2::new(x, rect.top())], Stroke::new(1.0, theme::c(p.border_strong)));
            if ((t / step) as u64).is_multiple_of(2) {
                painter.text(
                    Pos2::new(x + 2.0, outer.top()),
                    egui::Align2::LEFT_TOP,
                    format!("{:.1}s", t / 1000.0),
                    egui::FontId::proportional(10.5),
                    theme::c(p.text_dim),
                );
            }
            t += step;
        }

        let sel = Rect::from_x_y_ranges(x_of(self.start_ms)..=x_of(self.end_ms), rect.y_range());
        painter.rect_filled(sel, 0.0, theme::c(p.accent).gamma_multiply(0.16));
        let mid = rect.center().y;
        let columns = (rect.width().max(1.0) as usize).min(BUCKETS * 2);
        let peaks = &self.source.scan.peaks;
        for c in 0..columns {
            // Max over the scan blocks that fall into this pixel column.
            let a = c * peaks.len() / columns;
            let b = ((c + 1) * peaks.len() / columns).max(a + 1).min(peaks.len());
            let pk = peaks.get(a..b).map_or(0.0, |s| s.iter().fold(0f32, |m, v| m.max(*v))).min(1.0);
            let x = rect.left() + (c as f32 + 0.5) * rect.width() / columns as f32;
            let h = (rect.height() * 0.46 * pk).max(0.5);
            let inside = x >= sel.left() && x <= sel.right();
            let color = if inside { theme::c(p.accent) } else { theme::c(p.text_dim).gamma_multiply(0.5) };
            painter.line_segment([Pos2::new(x, mid - h), Pos2::new(x, mid + h)], Stroke::new(1.0, color));
        }

        // Handles: grips you can drag, or focus (Tab) and nudge with the arrows.
        for (ms, handle, name) in [(self.start_ms, Handle::Start, "Start"), (self.end_ms, Handle::End, "End")] {
            let x = x_of(ms);
            let grip = Rect::from_center_size(Pos2::new(x, rect.top() + 10.0), Vec2::new(14.0, 20.0));
            let id = Id::unique(("trim_handle", name));
            let h = ui.interact(grip.expand(4.0), id, Sense::click_and_drag());
            let active = self.dragging == Some(handle) || h.has_focus() || h.hovered();
            painter.line_segment(
                [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
                Stroke::new(if active { 3.0 } else { 2.0 }, theme::c(p.text)),
            );
            painter.rect_filled(grip, 4.0, theme::c(if active { p.accent } else { p.text }));
            if h.drag_started() {
                self.dragging = Some(handle);
            }
            if h.has_focus() {
                crate::ui::pickers::capture_arrows(ui, id);
                let (left, right, shift) =
                    ui.input(|i| (i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight), i.modifiers.shift));
                let step = if shift { 100 } else { 10 };
                let delta: i64 = if left {
                    -step
                } else if right {
                    step
                } else {
                    0
                };
                if delta != 0 {
                    match handle {
                        Handle::Start => self.start_ms = (self.start_ms as i64 + delta).clamp(0, self.end_ms as i64 - 10) as u64,
                        Handle::End => {
                            self.end_ms = (self.end_ms as i64 + delta).clamp(self.start_ms as i64 + 10, self.duration() as i64) as u64
                        }
                    }
                }
            }
            let value = match handle {
                Handle::Start => self.start_ms,
                Handle::End => self.end_ms,
            };
            let spoken = format!("{name}: {:.2} seconds", value as f32 / 1000.0);
            h.widget_info(|| egui::WidgetInfo::slider(true, value as f64 / 1000.0, &spoken));
            h.on_hover_text(format!("{name} — drag, or focus and use ← → (Shift for bigger steps)"));
        }

        if let Some(pos) = resp.interact_pointer_pos()
            && (resp.drag_started() || resp.clicked())
        {
            let to_start = (pos.x - x_of(self.start_ms)).abs();
            let to_end = (pos.x - x_of(self.end_ms)).abs();
            self.dragging = Some(if to_start <= to_end { Handle::Start } else { Handle::End });
        }
        let pointer = ui.input(|i| i.pointer.interact_pos());
        if let (Some(h), Some(pos)) = (self.dragging, pointer)
            && ui.input(|i| i.pointer.primary_down())
        {
            let ms = ms_at(pos.x);
            match h {
                Handle::Start => self.start_ms = ms.min(self.end_ms.saturating_sub(10)),
                Handle::End => self.end_ms = ms.max(self.start_ms + 10),
            }
        }
        if !ui.input(|i| i.pointer.primary_down()) {
            self.dragging = None;
        }
    }
}

impl SoundboredApp {
    pub(super) fn trim_modal(&mut self, ctx: &egui::Context) {
        let Some(editor) = self.trim.as_mut() else { return };
        let mut preview = false;
        let mut save = false;
        let mut cancel = false;
        let p = theme::pal(ctx);
        let modal = egui::Modal::new(Id::unique("trim_editor"))
            .frame(
                egui::Frame::new()
                    .fill(theme::c(p.popover))
                    .stroke(Stroke::new(1.0, theme::c(p.border_strong)))
                    .corner_radius(theme::RADIUS_DIALOG)
                    .inner_margin(20),
            )
            .show(ctx, |ui| {
                ui.set_width(720.0);
                let heading = match editor.target {
                    TrimTarget::Existing(_) => "Trim clip",
                    TrimTarget::New { .. } => "Choose the part to keep",
                };
                let h = ui.label(widgets::strong(heading, theme::TITLE));
                h.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Heading, true, heading));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(widgets::secondary(ui, "Name"));
                    let r = ui.add(egui::TextEdit::singleline(&mut editor.name).desired_width(460.0));
                    widgets::name(ui, &r, "Clip name");
                });
                ui.add_space(8.0);
                editor.waveform(ui);
                ui.add_space(8.0);
                let dur = editor.duration();
                ui.horizontal(|ui| {
                    let mut start = editor.start_ms as f64 / 1000.0;
                    let mut end = editor.end_ms as f64 / 1000.0;
                    ui.label(widgets::secondary(ui, "Start"));
                    let r = ui
                        .add(egui::DragValue::new(&mut start).range(0.0..=dur as f64 / 1000.0).speed(0.01).suffix(" s").fixed_decimals(2));
                    widgets::name(ui, &r, "Start time in seconds");
                    if r.changed() {
                        editor.start_ms = ((start * 1000.0) as u64).min(editor.end_ms.saturating_sub(10));
                    }
                    ui.label(widgets::secondary(ui, "End"));
                    let r =
                        ui.add(egui::DragValue::new(&mut end).range(0.0..=dur as f64 / 1000.0).speed(0.01).suffix(" s").fixed_decimals(2));
                    widgets::name(ui, &r, "End time in seconds");
                    if r.changed() {
                        editor.end_ms = ((end * 1000.0) as u64).clamp(editor.start_ms + 10, dur);
                    }
                    let len = editor.end_ms - editor.start_ms;
                    ui.label(widgets::dim(ui, format!("Length {}", theme::fmt_duration(len))));
                });
                if editor.end_ms - editor.start_ms > MAX_CLIP_MS {
                    widgets::callout(
                        ui,
                        widgets::Tone::Warn,
                        &format!("Clips are limited to {} s; only the first {} s will play.", MAX_CLIP_MS / 1000, MAX_CLIP_MS / 1000),
                        None,
                    );
                }
                if let Some(e) = &editor.error {
                    widgets::callout(ui, widgets::Tone::Bad, e, None);
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if editor.previewing {
                        ui.add(egui::Spinner::new());
                    } else {
                        preview =
                            widgets::Button::new("Preview selection").icon(theme::icon::HEADPHONES).tooltip("Space").show(ui).clicked();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        save = widgets::Button::new("Save").primary().show(ui).clicked();
                        cancel = widgets::Button::new("Cancel").show(ui).clicked();
                    });
                });
                // Space previews (unless typing in a field).
                if !ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.key_pressed(egui::Key::Space)) && !editor.previewing {
                    preview = true;
                }
            });
        if modal.should_close() {
            cancel = true;
        }

        if preview {
            let editor = self.trim.as_mut().unwrap();
            editor.previewing = true;
            let (path, start, end) = (editor.source.path.clone(), editor.start_ms, editor.end_ms);
            self.jobs.spawn(move || {
                JobResult::TrimPreview(err_string(decode::load_clip(&path, start, Some(end)).map(|(pcm, _)| Arc::new(pcm))))
            });
        }
        if save {
            match self.save_trim() {
                Ok(()) => {
                    if let Some(t) = self.trim.take() {
                        t.discard();
                    }
                }
                Err(e) => self.trim.as_mut().unwrap().error = Some(format!("{e:#}")),
            }
        } else if cancel && let Some(t) = self.trim.take() {
            t.discard();
        }
    }

    fn save_trim(&mut self) -> anyhow::Result<()> {
        let editor = self.trim.as_ref().expect("editor open");
        let name = crate::library::clean_name(&editor.name);
        match editor.target.clone() {
            TrimTarget::Existing(id) => {
                let (start, end, full) = (editor.start_ms, editor.end_ms, editor.duration());
                if let Some(c) = self.library.get_mut(&id) {
                    c.trim_start_ms = start;
                    c.trim_end_ms = (end < full).then_some(end);
                    c.name = name;
                }
            }
            TrimTarget::New { source, url, bind, .. } => {
                // Keep only the chosen part, as a small WAV in the library.
                let (pcm, _) = decode::load_clip(&editor.source.path, editor.start_ms, Some(editor.end_ms))?;
                std::fs::create_dir_all(&self.paths.clips_dir)?;
                let id = new_clip_id();
                let file = format!("{id}.wav");
                decode::write_wav(&self.paths.clips_dir.join(&file), &pcm)?;
                self.library.clips.push(Clip {
                    id: id.clone(),
                    name,
                    file,
                    source,
                    source_url: url,
                    duration_ms: pcm.duration_ms(),
                    trim_start_ms: 0,
                    trim_end_ms: None,
                    gain_db: 0.0,
                    loudness_gain_db: None,
                    added_unix: unix_now(),
                    tags: Vec::new(),
                    transcript: None,
                });
                self.web_clip_added(id, bind);
            }
        }
        Ok(())
    }
}
