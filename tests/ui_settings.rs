//! Settings: every page as a review snapshot, the shortcut recorder dialog,
//! an update offer, and Reset with its confirmation.

mod support;

use eframe::egui;
use egui::accesskit::Role;
use egui_kittest::SnapshotResults;
use egui_kittest::kittest::Queryable;
use soundbored::config::Page;
use soundbored::input::keys::KeyCode;
use soundbored::update::Release;

fn open_settings(name: &str) -> egui_kittest::Harness<'static, soundbored::ui::SoundboredApp> {
    let mut h = support::app_harness(name, support::WIDE);
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num5);
    h.run_steps(2);
    assert_eq!(h.state().page(), Page::Settings);
    h
}

#[test]
fn every_settings_page_snapshot() {
    let mut results = SnapshotResults::new();
    let mut h = open_settings("settings_pages");
    for (label, file) in [
        ("General", "settings_general"),
        ("Audio & voice chat", "settings_audio"),
        ("Hotkeys & push-to-talk", "settings_hotkeys"),
        ("HUD", "settings_hud"),
        ("Player clips", "settings_player_clips"),
        ("About", "settings_about"),
    ] {
        // The sub-nav entry (the sidebar also has a "Player clips").
        h.get_all_by_role_and_label(Role::Button, label).last().unwrap().click();
        h.run_steps(3);
        h.snapshot_options(file, &support::snapshot_options());
    }
    results.extend_harness(&mut h);
    results.unwrap();
}

#[test]
fn recorder_rejects_a_lone_key_then_saves_a_chord() {
    let mut results = SnapshotResults::new();
    let mut h = open_settings("recorder");
    h.get_by_role_and_label(Role::Button, "Hotkeys & push-to-talk").click();
    h.run_steps(2);
    h.get_by_label("Change HUD shortcut").click();
    h.run_steps(2);
    h.get_by_label("Change the HUD shortcut");

    h.state_mut().test_record(vec![KeyCode::KeyS]);
    h.run_steps(2);
    assert!(h.query_all_by_label_contains("Not allowed: S on its own").next().is_some());
    h.snapshot_options("settings_recorder_not_allowed", &support::snapshot_options());

    h.get_by_label("Try again").click();
    h.run_steps(2);
    h.state_mut().test_record(vec![KeyCode::ControlLeft, KeyCode::ShiftLeft, KeyCode::KeyF]);
    h.run_steps(2);
    assert!(h.query_all_by_label("Looks good.").next().is_some());
    h.get_by_label("Save").click();
    h.run_steps(3);
    assert_eq!(h.state().config().hotkeys.trigger, vec![KeyCode::ControlLeft, KeyCode::ShiftLeft, KeyCode::KeyF]);
    assert!(h.query_by_label("Change the HUD shortcut").is_none(), "dialog closed");
    assert!(h.get_by_label("Change HUD shortcut").is_focused(), "focus back on Change…");
    results.extend_harness(&mut h);
    results.unwrap();
}

#[test]
fn update_check_failures_show_and_offers_can_be_skipped() {
    let mut results = SnapshotResults::new();
    let mut h = open_settings("update");
    h.get_by_role_and_label(Role::Button, "About").click();
    h.run_steps(2);
    assert!(h.state().config().update.check, "automatic checks are on by default");
    h.get_by_role_and_label(Role::Switch, "Check for updates automatically");
    h.get_by_role_and_label(Role::Button, "Check now");

    // UI tests never go online: hand the page results as a check would.
    h.state_mut().test_update_checked(true, Err("fetching the release: no internet".into()));
    h.run_steps(2);
    assert!(h.query_all_by_label("Couldn't check for updates").next().is_some());
    assert_eq!(h.state().config().update.last_check_unix, 0, "a failed check doesn't count as checked");

    let release = Release {
        version: "9.9.9".into(),
        notes: "- Faster HUD\n- Fixes for exclusive fullscreen".into(),
        page: "https://github.com/ollierwoodman/soundbored/releases/tag/v9.9.9".into(),
        assets: vec![],
    };
    h.state_mut().test_update_checked(false, Ok(Some(release)));
    h.run_steps(3);
    assert!(h.query_all_by_label_contains("9.9.9 is available").next().is_some());
    h.get_by_role_and_label(Role::Button, "Install and restart");
    h.snapshot_options("settings_about_update", &support::snapshot_options());

    h.get_by_role_and_label(Role::Button, "Skip this version").click();
    h.run_steps(2);
    assert_eq!(h.state().config().update.skipped_version.as_deref(), Some("9.9.9"));
    assert!(h.query_by_role_and_label(Role::Button, "Install and restart").is_none(), "the offer is gone");
    h.get_by_role_and_label(Role::Button, "Check now");
    results.extend_harness(&mut h);
    results.unwrap();
}

#[test]
fn reset_asks_first_and_keeps_the_board() {
    let mut h = open_settings("reset");
    h.get_by_role_and_label(Role::Button, "About").click();
    h.run_steps(2);
    h.get_by_label("Reset all settings…").scroll_to_me();
    h.run(); // let the scroll animation settle before clicking
    h.get_by_label("Reset all settings…").click();
    h.run_steps(2);
    h.get_by_label("Reset all settings?");
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert!(h.query_by_label("Reset all settings?").is_none());
    let board_before = h.state().config().board.clone();
    h.get_by_label("Reset all settings…").click();
    h.run_steps(2);
    h.get_by_label("Reset settings").click();
    h.run_steps(2);
    assert_eq!(h.state().config().board, board_before, "keys stay bound");
    assert!(h.state().config().ui.setup_done, "no wizard after a reset");
}
