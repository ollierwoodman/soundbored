//! Settings: a sub-navigation of six pages (General, Audio & voice chat,
//! Hotkeys & push-to-talk, HUD, Player clips, About).

mod about;
mod audio;
mod general;
pub mod hotkeys;
mod hud;
mod player_clips;

use eframe::egui;

use egui::accesskit::{AriaCurrent, Role};
use egui::{Align2, CornerRadius, FontId, RichText, Sense, Stroke, Ui, Vec2, WidgetInfo};

use super::app::SoundboredApp;
use super::theme::{self, c, icon, pal};
use super::widgets;
use crate::audio::devices::DeviceLists;
use crate::input::keys::KeyCode;

pub use hotkeys::RecordTarget;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsPage {
    #[default]
    General,
    Audio,
    Hotkeys,
    Hud,
    PlayerClips,
    About,
}

impl SettingsPage {
    pub const ALL: [SettingsPage; 6] = [
        SettingsPage::General,
        SettingsPage::Audio,
        SettingsPage::Hotkeys,
        SettingsPage::Hud,
        SettingsPage::PlayerClips,
        SettingsPage::About,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SettingsPage::General => "General",
            SettingsPage::Audio => "Audio & voice chat",
            SettingsPage::Hotkeys => "Hotkeys & push-to-talk",
            SettingsPage::Hud => "HUD",
            SettingsPage::PlayerClips => "Player clips",
            SettingsPage::About => "About",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            SettingsPage::General => icon::SLIDERS,
            SettingsPage::Audio => icon::SPEAKER_HIGH,
            SettingsPage::Hotkeys => icon::KEYBOARD,
            SettingsPage::Hud => icon::EYE,
            SettingsPage::PlayerClips => icon::MICROPHONE,
            SettingsPage::About => icon::INFO,
        }
    }
}

#[derive(Default)]
pub struct SettingsState {
    pub page: SettingsPage,
    /// The hook is capturing keys for this target right now.
    pub recording: Option<RecordTarget>,
    /// Keys heard so far in the current recording (live keycaps).
    pub heard: Vec<KeyCode>,
    /// The recorder dialog is open for this target.
    pub recorder: Option<RecordTarget>,
    /// Keys captured, waiting for Save.
    pub captured: Option<Vec<KeyCode>>,
    /// The recording ended without any key reaching the hook.
    pub timed_out: bool,
    /// Where focus goes when the recorder closes (its Change… button).
    pub return_focus: Option<egui::Id>,
    pub reset_confirm: bool,
    devices: Option<DeviceLists>,
    meters: [f32; 3],
    hud_preview: Option<(String, egui::TextureHandle, Vec2)>,
}

impl SoundboredApp {
    pub(super) fn settings_tab(&mut self, ui: &mut Ui) {
        if self.settings.devices.is_none() {
            self.settings.devices = Some(if self.system { crate::audio::devices::list_devices() } else { DeviceLists::default() });
        }
        widgets::page_header(ui, "Settings", None, |_| {});
        ui.add_space(12.0);
        let height = ui.available_height();
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(Vec2::new(212.0, height), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(212.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                for page in SettingsPage::ALL {
                    if subnav_item(ui, page, self.settings.page == page).clicked() {
                        self.settings.page = page;
                    }
                }
            });
            ui.add_space(16.0);
            egui::ScrollArea::vertical().id_salt(("settings_page", self.settings.page as u8)).auto_shrink([false, false]).show(ui, |ui| {
                ui.vertical(|ui| {
                    // Cap the width (`set_max_width` alone would widen a narrower column).
                    ui.set_max_width(ui.available_width().min(760.0));
                    let h = ui.label(widgets::strong(self.settings.page.label(), theme::TITLE));
                    h.widget_info(|| WidgetInfo::labeled(Role::Heading, true, self.settings.page.label()));
                    ui.add_space(8.0);
                    match self.settings.page {
                        SettingsPage::General => self.settings_general(ui),
                        SettingsPage::Audio => self.settings_audio(ui),
                        SettingsPage::Hotkeys => self.settings_hotkeys(ui),
                        SettingsPage::Hud => self.settings_hud(ui),
                        SettingsPage::PlayerClips => self.settings_player_clips(ui),
                        SettingsPage::About => self.settings_about(ui),
                    }
                    ui.add_space(24.0);
                })
            });
        });
        let ctx = ui.ctx().clone();
        self.recorder_dialog(&ctx);
        self.reset_dialog(&ctx);
    }
}

/// A titled group of settings in a card.
pub(super) fn group(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    let p = pal(ui.ctx());
    let h = ui.label(RichText::new(title).family(theme::semibold()).size(theme::SMALL).color(c(p.text_secondary)));
    h.widget_info(|| WidgetInfo::labeled(Role::Heading, true, title));
    ui.add_space(2.0);
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 10.0;
        add(ui);
    });
    ui.add_space(18.0);
}

/// A hairline between rows inside a group.
pub(super) fn rule(ui: &mut Ui) {
    let p = pal(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, c(p.border));
}

/// A slider with an accessible name (its row title) and spoken value text.
pub(super) fn named_slider<N: egui::emath::Numeric>(
    ui: &mut Ui,
    value: &mut N,
    range: std::ops::RangeInclusive<N>,
    name: &str,
    spoken: impl Fn(f64) -> String,
    shown: impl Fn(f64) -> String + 'static,
) -> egui::Response {
    // Fixed width, left-to-right, so the value sits after the rail in a right-aligned row.
    let width = ui.spacing().slider_width + 76.0;
    let ltr = egui::Layout::left_to_right(egui::Align::Center);
    let resp = ui
        .allocate_ui_with_layout(Vec2::new(width, 24.0), ltr, |ui| {
            ui.add(egui::Slider::new(value, range).custom_formatter(move |v, _| shown(v)))
        })
        .inner;
    let text = spoken(value.to_f64());
    ui.ctx().accesskit_node_builder(resp.id, |n| {
        n.set_label(name.to_owned());
        n.set_value(text);
    });
    resp
}

/// A select box (ComboBox) whose accessible name is its row title.
pub(in crate::ui) fn named_combo<R>(
    ui: &mut Ui,
    id: &str,
    selected: &str,
    width: f32,
    name: &str,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let r = egui::ComboBox::from_id_salt(id).selected_text(selected).width(width).icon(widgets::combo_caret).show_ui(ui, add);
    widgets::name(ui, &r.response, name);
    r
}

fn subnav_item(ui: &mut Ui, page: SettingsPage, current: bool) -> egui::Response {
    let p = pal(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::click());
    if ui.is_rect_visible(rect) {
        if current {
            ui.painter().rect_filled(rect, CornerRadius::same(6), c(p.page.mix(p.accent, 0.14)));
            let bar = egui::Rect::from_min_size(rect.min, Vec2::new(3.0, rect.height()));
            ui.painter().rect_filled(bar, CornerRadius { nw: 6, sw: 6, ne: 0, se: 0 }, c(p.accent));
        } else if resp.hovered() {
            ui.painter().rect_filled(rect, CornerRadius::same(6), c(p.card));
        }
        let col = c(if current || resp.hovered() { p.text } else { p.text_secondary });
        ui.painter().text(
            egui::pos2(rect.left() + 18.0, rect.center().y),
            Align2::CENTER_CENTER,
            page.icon(),
            FontId::proportional(16.0),
            col,
        );
        let family = if current { theme::semibold() } else { egui::FontFamily::Proportional };
        ui.painter().text(
            egui::pos2(rect.left() + 34.0, rect.center().y),
            Align2::LEFT_CENTER,
            page.label(),
            FontId::new(theme::SMALL + 0.5, family),
            col,
        );
        let _ = Stroke::NONE;
    }
    let name = page.label();
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    if current {
        ui.ctx().accesskit_node_builder(resp.id, |n| n.set_aria_current(AriaCurrent::Page));
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}
