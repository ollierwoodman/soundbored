//! Settings → HUD: a live preview drawn by the HUD's own painter, and the
//! HUD's position, size, opacity and timing.

use eframe::egui;

use egui::accesskit::Role;
use egui::{Ui, Vec2, WidgetInfo};

use super::{group, named_slider, rule};
use crate::config::HudPosition;
use crate::ui::app::SoundboredApp;
use crate::ui::theme::icon;
use crate::ui::widgets::{self, Button};

impl SoundboredApp {
    /// The preview texture, re-rendered when the HUD settings change.
    fn hud_preview(&mut self, ctx: &egui::Context) -> Option<(egui::TextureHandle, Vec2)> {
        #[cfg(windows)]
        {
            let content = self.hud_content();
            let hud = &self.config.hud;
            let high_contrast = crate::ui::theme::mode(ctx).high_contrast;
            let key = format!(
                "{:?}|{}|{}|{}|{}|{high_contrast}",
                content.cells.iter().map(|c| (&c.key, &c.name, c.color)).collect::<Vec<_>>(),
                content.chord,
                content.feed,
                hud.scale,
                hud.text_scale
            );
            if let Some((k, tex, size)) = &self.settings.hud_preview
                && *k == key
            {
                return Some((tex.clone(), *size));
            }
            let (w, h, rgba) = crate::hud::win32::render_grid_rgba(content, hud.scale, hud.text_scale);
            let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
            let tex = ctx.load_texture("hud_preview", img, egui::TextureOptions::LINEAR);
            let size = Vec2::new(w as f32, h as f32);
            self.settings.hud_preview = Some((key, tex.clone(), size));
            Some((tex, size))
        }
        #[cfg(not(windows))]
        {
            let _ = ctx;
            None
        }
    }

    pub(super) fn settings_hud(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let mut show = false;
        let preview = self.hud_preview(&ctx);
        let bound = self.config.board.iter().count();
        group(ui, "Preview", |ui| {
            if let Some((tex, size)) = preview {
                let w = ui.available_width().min(size.x);
                let shown = Vec2::new(w, w * size.y / size.x);
                let alt = format!(
                    "Preview of the HUD: {bound} of 47 keys have a clip; size {:.2}×, {} of the screen, {:.0}% opaque.",
                    self.config.hud.scale,
                    match self.config.hud.position {
                        HudPosition::Top => "top",
                        HudPosition::Center => "centre",
                        HudPosition::Bottom => "bottom",
                    },
                    self.config.hud.opacity * 100.0
                );
                let tint = egui::Color32::from_white_alpha((self.config.hud.opacity * 255.0) as u8);
                // The render has its own rounded, transparent corners.
                let r = ui.add(egui::Image::new((tex.id(), shown)).tint(tint).alt_text(&alt));
                r.widget_info(|| WidgetInfo::labeled(Role::Image, true, &alt));
            }
            show = Button::new("Show it on screen").icon(icon::EYE).tooltip("Shows the HUD for 3 seconds").show(ui).clicked();
        });

        group(ui, "Look", |ui| {
            let hud = &mut self.config.hud;
            widgets::setting_row(ui, "Position", "", |ui, name| {
                widgets::segmented(
                    ui,
                    &mut hud.position,
                    &[(HudPosition::Top, "Top"), (HudPosition::Center, "Centre"), (HudPosition::Bottom, "Bottom")],
                    name,
                )
            });
            rule(ui);
            widgets::setting_row(ui, "Size", "", |ui, name| {
                named_slider(ui, &mut hud.scale, 0.6..=1.6, name, |v| format!("{v:.2} times"), |v| format!("{v:.2}×"))
            });
            rule(ui);
            widgets::setting_row(ui, "Clip name size", "Names wrap onto two lines; keys grow to fit.", |ui, name| {
                named_slider(
                    ui,
                    &mut hud.text_scale,
                    crate::hud::model::TEXT_SCALE_RANGE,
                    name,
                    |v| format!("{v:.2} times"),
                    |v| format!("{v:.2}×"),
                )
            });
            rule(ui);
            widgets::setting_row(ui, "Opacity", "", |ui, name| {
                named_slider(
                    ui,
                    &mut hud.opacity,
                    0.4..=1.0,
                    name,
                    |v| format!("{:.0} percent", v * 100.0),
                    |v| format!("{:.0}%", v * 100.0),
                )
            });
        });

        group(ui, "Behaviour", |ui| {
            let hud = &mut self.config.hud;
            let mut secs = hud.timeout_ms as f32 / 1000.0;
            widgets::setting_row(ui, "Close by itself after", "If you don't press anything.", |ui, name| {
                named_slider(ui, &mut secs, 1.0..=15.0, name, |v| format!("{v:.1} seconds"), |v| format!("{v:.1} s"))
            });
            hud.timeout_ms = (secs * 1000.0).round() as u64;
            rule(ui);
            widgets::setting_row(ui, "Stay open after playing", "Play several clips in a row.", |ui, name| {
                widgets::toggle(ui, &mut hud.keep_open, name)
            });
            rule(ui);
            widgets::setting_row(
                ui,
                "Beep when the HUD can't show",
                "Exclusive-fullscreen games hide it; you'll hear a short tone in your headphones instead.",
                |ui, name| widgets::toggle(ui, &mut hud.fullscreen_cue, name),
            );
            widgets::disclosure(ui, "hud_advanced", "Advanced", |ui| {
                widgets::setting_row(
                    ui,
                    "Show after",
                    "A short delay avoids a flash when you press the shortcut and a key together.",
                    |ui, name| {
                        named_slider(
                            ui,
                            &mut hud.show_delay_ms,
                            0..=400,
                            name,
                            |v| format!("{v:.0} milliseconds"),
                            |v| format!("{v:.0} ms"),
                        )
                    },
                );
            });
        });
        if show {
            self.core.preview_hud();
        }
    }
}
