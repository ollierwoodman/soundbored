//! Player clips: the intro and consent dialog when off, and the feed when on
//! (clips injected; nothing is captured), with Save and Save to key….

mod support;

use eframe::egui;
use egui_kittest::SnapshotResults;
use egui_kittest::kittest::Queryable;

fn open_clips(name: &str) -> egui_kittest::Harness<'static, soundbored::ui::SoundboredApp> {
    let mut h = support::app_harness(name, support::WIDE);
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num4);
    h.run_steps(3);
    h
}

#[test]
fn off_state_intro_and_consent_dialog() {
    let mut results = SnapshotResults::new();
    let mut h = open_clips("clips_off");
    h.snapshot_options("clips_off", &support::snapshot_options());
    h.get_by_label("Turn on…").click();
    h.run_steps(2);
    h.get_by_label("Turn on player clips?");
    h.snapshot_options("clips_consent", &support::snapshot_options());
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(h.query_by_label("Turn on player clips?").is_none());
    assert!(h.get_by_label("Turn on…").is_focused(), "focus back on Turn on…");
    assert!(!h.state().config().player_clips.enabled, "cancel leaves it off");
    results.extend_harness(&mut h);
    results.unwrap();
}

#[test]
fn feed_snapshot_and_saving_to_a_key() {
    let mut results = SnapshotResults::new();
    let mut h = open_clips("clips_feed");
    h.state_mut().test_feed(&[("no way he just did that", "Discord"), ("who's got the bomb", "Discord"), ("nice shot", "cs2")]);
    h.run_steps(3);
    h.snapshot_options("clips_feed", &support::snapshot_options());
    h.get_by_label("Save to key: “nice shot”").click();
    h.run_steps(2);
    h.get_by_label("Save “nice shot” to a key");
    h.get_by_label("Y, free").click();
    h.run_steps(3);
    h.get_by_label("Saved · on Y");
    results.extend_harness(&mut h);
    results.unwrap();
}
