//! The whole app, headless: the shell (sidebar, pages, shortcuts) and the
//! review snapshots of each page.

mod support;

use eframe::egui;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;

#[test]
fn app_starts_headless_with_fixture_profile() {
    let mut h = support::app_harness("starts", support::WIDE);
    h.run_steps(3);
    assert_eq!(h.state().library_len(), support::CLIPS.len());
}

#[test]
fn sidebar_navigates_and_ctrl_number_switches_pages() {
    let mut h = support::app_harness("nav", support::WIDE);
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Library").click();
    h.run_steps(2);
    assert_eq!(h.state().page(), soundbored::config::Page::Library);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num5);
    h.run_steps(2);
    assert_eq!(h.state().page(), soundbored::config::Page::Settings);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num1);
    h.run_steps(2);
    assert_eq!(h.state().page(), soundbored::config::Page::Board);
}

#[test]
fn shortcut_sheet_opens_with_f1_and_closes_with_escape() {
    let mut h = support::app_harness("sheet", support::WIDE);
    h.run_steps(2);
    h.key_press(egui::Key::F1);
    h.run_steps(2);
    h.get_by_label("Keyboard shortcuts");
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(h.query_by_label("Keyboard shortcuts").is_none());
}

/// The snapshots draw the fixture's Chinese clip name in Microsoft YaHei UI.
/// If this fails, the snapshot failures that come with it are about the
/// machine's fonts, not the UI.
#[test]
fn chinese_text_uses_the_snapshot_font() {
    use egui::epaint::text::{FallbackRequest, FontFamily, FontProvider};
    let provider = support::font_provider();
    for c in "老师你好".chars() {
        let cluster = c.to_string();
        let font = provider.font_for(&FallbackRequest { cluster: &cluster, family: &FontFamily::Proportional }).map(|f| f.name);
        assert!(font.as_deref().is_some_and(|name| name.contains("Microsoft YaHei")), "{c} would be drawn with {font:?}");
    }
}

#[test]
fn shell_snapshots() {
    let mut results = egui_kittest::SnapshotResults::new();
    for (name, size) in [("shell_wide", support::WIDE), ("shell_narrow", support::NARROW)] {
        let mut h = support::app_harness(name, size);
        h.run_steps(3);
        h.snapshot_options(name, &support::snapshot_options());
        results.extend_harness(&mut h);
    }
    results.unwrap();
}
