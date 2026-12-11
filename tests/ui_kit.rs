//! The component kit: every widget on one page (the review image for the
//! visual system), plus behaviour checks for the widgets with state.
//!
//! Regenerate the snapshots after an intended visual change with
//! `UPDATE_SNAPSHOTS=1 cargo test --test ui_kit`.

mod support;

use eframe::egui;
use egui_kittest::kittest::Queryable;
use soundbored::ui::theme::{self, icon};
use soundbored::ui::widgets::{self, Button, Tone};

fn gallery(ui: &mut egui::Ui, on: &mut bool, seg: &mut u8, query: &mut String, chip: &mut bool) {
    egui::Frame::new().fill(theme::c(theme::pal(ui.ctx()).page)).inner_margin(20).show(ui, |ui| {
        widgets::page_header(ui, "Component kit", Some("every widget, as drawn"), |ui| {
            Button::new("Primary").primary().icon(icon::PLAY).show(ui);
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            Button::new("Play to voice chat").primary().icon(icon::PLAY).show(ui);
            Button::new("Preview").icon(icon::HEADPHONES).show(ui);
            Button::new("Unbind").ghost().icon(icon::X).show(ui);
            Button::new("Delete").danger().icon(icon::TRASH).show(ui);
            Button::new("Small").small().show(ui);
            widgets::icon_button(ui, icon::DOTS_THREE, "More actions");
            Button::new("Disabled").enabled(false).show(ui);
            widgets::split_button(ui, Button::new("Add").icon(icon::PLUS), "More ways to add");
        });
        ui.horizontal(|ui| {
            widgets::toggle(ui, on, "Start with Windows");
            ui.label("Switch");
            widgets::segmented(ui, seg, &[(0, "Meme sounds"), (1, "YouTube"), (2, "Imported")], "Source");
            widgets::search_field(ui, query, "Search clips  (Ctrl+F)", "Search clips", 260.0);
        });
        ui.horizontal(|ui| {
            widgets::chord(ui, &["Ctrl".into(), "Alt".into(), "S".into()]);
            widgets::keycap(ui, "Enter");
            widgets::keycap_large(ui, "Q", "Key Q");
            widgets::tag_chip(ui, "Memes", theme::Rgb::hex(0xF28C5B), true);
            widgets::tag_chip(ui, "Hype", theme::Rgb::hex(0xE06CC0), false);
            if widgets::filter_chip(ui, "PGA 3", theme::Rgb::hex(0x5CC98B), *chip, "PGA, 3 clips").clicked() {
                *chip = !*chip;
            }
            widgets::filter_chip(ui, "Sad 1", theme::Rgb::hex(0xE8C14F), true, "Sad, 1 clip");
            widgets::badge(ui, 3);
        });
        ui.horizontal(|ui| {
            widgets::status_mark(ui, Tone::Ok, "Voice chat: connected");
            ui.label("Connected");
            widgets::status_mark(ui, Tone::Warn, "Voice chat: not set up");
            ui.label("Not set up");
            widgets::pill(ui, "Listening", Tone::Ok);
            widgets::pill(ui, "Paused", Tone::Warn);
            widgets::pill(ui, "Update available · 0.2.0", Tone::Info);
        });
        ui.horizontal(|ui| {
            widgets::meter(ui, 0.3, 160.0, "Microphone level");
            widgets::meter(ui, 0.85, 160.0, "Cable level");
            widgets::progress(ui, 0.4, 160.0, "Downloading yt-dlp");
        });
        widgets::callout(
            ui,
            Tone::Warn,
            "Windows is sending all sound to “CABLE Input”, so your game audio goes into voice chat.",
            Some("Open Sound settings"),
        );
        widgets::callout(ui, Tone::Bad, "Global hotkeys couldn't start: access denied.", None);
        widgets::card(ui, |ui| {
            let mut tray = true;
            widgets::setting_row(ui, "Close to tray", "Keep running in the tray when you close the window.", |ui, name| {
                widgets::toggle(ui, &mut tray, name)
            });
        });
    });
}

#[test]
fn widget_gallery_snapshot_and_names() {
    let (mut on, mut seg, mut query, mut chip) = (true, 0u8, String::from("vine"), false);
    let mut h = support::ui_harness(egui::vec2(1100.0, 560.0), |ui| gallery(ui, &mut on, &mut seg, &mut query, &mut chip));
    h.run();
    // Every control is named (kittest's accessibility check runs on `run`),
    // and named the way the user sees it.
    h.get_by_label("Play to voice chat");
    h.get_by_label("More actions");
    h.get_by_label("More ways to add");
    h.get_by_label("Clear search");
    h.snapshot_options("widget_gallery", &support::snapshot_options());
}

#[test]
fn toggle_and_segmented_report_and_change_state() {
    let (mut on, mut seg, mut query, mut chip) = (false, 0u8, String::new(), false);
    {
        let mut h = support::ui_harness(egui::vec2(1100.0, 560.0), |ui| gallery(ui, &mut on, &mut seg, &mut query, &mut chip));
        h.run();
        h.get_by_label("Start with Windows").click();
        h.run();
        h.get_by_label("YouTube").click();
        h.run();
        // Arrow keys move within the segmented control once it has focus.
        h.get_by_label("YouTube").focus();
        h.run();
        h.key_press(egui::Key::ArrowRight);
        h.run();
        h.get_by_label("PGA, 3 clips").click();
        h.run();
    }
    assert!(on, "clicking the switch turns it on");
    assert_eq!(seg, 2, "click picks YouTube, then → moves to Imported");
    assert!(chip, "filter chip toggles");
}
