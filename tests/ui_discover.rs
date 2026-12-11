//! Discover: review snapshots (no network: results are injected), link
//! detection, the YouTube setup card, and the Add ▾ menu.

mod support;

use eframe::egui;
use egui_kittest::SnapshotResults;
use egui_kittest::kittest::Queryable;

fn open_discover(name: &str) -> egui_kittest::Harness<'static, soundbored::ui::SoundboredApp> {
    let mut h = support::app_harness(name, support::WIDE);
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num3);
    h.run_steps(3);
    h
}

#[test]
fn discover_snapshots() {
    let mut results = SnapshotResults::new();
    let mut h = open_discover("discover_empty");
    h.snapshot_options("discover_empty", &support::snapshot_options());
    h.state_mut().test_meme_results(&["Bruh", "Vine boom sound effect", "Airhorn (MLG)", "Sad violin", "Emotional damage"]);
    h.run_steps(2);
    h.snapshot_options("discover_results", &support::snapshot_options());
    results.extend_harness(&mut h);
    results.unwrap();
}

#[test]
fn pasting_a_link_changes_the_button() {
    let mut h = open_discover("discover_link");
    h.get_by_label("Search or paste a link").focus();
    h.run_steps(1);
    h.get_by_label("Search or paste a link").type_text("https://youtu.be/dQw4w9WgXcQ");
    h.run_steps(2);
    h.get_by_label("Get audio from link");
    assert!(h.query_all_by_label_contains("Link detected").next().is_some(), "announced");
    // Tools aren't installed in the test profile: the setup card shows.
    h.get_by_label("Download the tools");
}

#[test]
fn add_menu_offers_library_or_a_key() {
    let mut results = SnapshotResults::new();
    let mut h = open_discover("discover_menu");
    h.state_mut().test_meme_results(&["Bruh"]);
    h.run_steps(2);
    h.get_by_label("Add “Bruh” to library");
    h.get_by_label("More ways to add “Bruh”").click();
    h.run_steps(2);
    h.get_by_label("Add to library");
    h.get_by_label("Add to a key…").click();
    h.run_steps(2);
    h.get_by_label("Put “Bruh” on a key");
    h.snapshot_options("discover_key_picker", &support::snapshot_options());
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(h.query_by_label("Put “Bruh” on a key").is_none());
    results.extend_harness(&mut h);
    results.unwrap();
}
