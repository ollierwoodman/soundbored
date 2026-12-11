//! Board: review snapshots, keyboard use of the key grid, the clip picker,
//! click-to-bind, and Undo.

mod support;

use eframe::egui;
use egui::accesskit::Role;
use egui_kittest::SnapshotResults;
use egui_kittest::kittest::Queryable;
use soundbored::input::keys::Slot;

#[test]
fn board_snapshots() {
    let mut results = SnapshotResults::new();
    for (name, size) in [("board_wide", support::WIDE), ("board_narrow", support::NARROW)] {
        let mut h = support::app_harness(name, size);
        h.run_steps(3);
        h.snapshot_options(name, &support::snapshot_options());
        results.extend_harness(&mut h);
    }
    results.unwrap();
}

#[test]
fn keys_read_their_clip_tag_and_duplicates() {
    let mut h = support::app_harness("board_names", support::WIDE);
    h.run_steps(3);
    h.get_by_label("1, BRUH, Memes, also on X");
    h.get_by_label("Q, windows xp shutdown, Retro");
    h.get_by_label("Y, empty");
}

#[test]
fn arrows_move_delete_unbinds_and_undo_restores() {
    let mut h = support::app_harness("board_keys", support::WIDE);
    h.run_steps(3);
    h.get_by_label("1, BRUH, Memes, also on X").focus();
    h.run_steps(1);
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(2);
    assert_eq!(h.state().selected_key(), Some(Slot(2)));
    assert!(h.get_by_label("2, vine boom bass boosted, Memes").is_focused(), "focus follows the selection");
    h.key_press(egui::Key::Delete);
    h.run_steps(2);
    assert!(h.state().config().board.get(Slot(2)).is_none(), "Delete unbinds");
    h.get_by_label("Undo").click();
    h.run_steps(2);
    assert!(h.state().config().board.get(Slot(2)).is_some(), "Undo puts it back");
}

#[test]
fn enter_opens_the_clip_picker_and_picking_binds() {
    let mut results = SnapshotResults::new();
    let mut h = support::app_harness("board_picker", support::WIDE);
    h.run_steps(3);
    h.get_by_label("Y, empty").click();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
    h.get_by_label("Put a clip on Y");
    h.snapshot_options("board_clip_picker", &support::snapshot_options());
    h.get_by_label("airhorn, 0.6 s, on 4").click();
    h.run_steps(2);
    assert!(h.query_by_label("Put a clip on Y").is_none(), "picker closes");
    h.get_by_label("Y, airhorn, Hype, also on 4");
    results.extend_harness(&mut h);
    results.unwrap();
}

#[test]
fn clicking_a_clip_in_the_list_binds_it_to_the_selected_key() {
    let mut h = support::app_harness("board_list", support::WIDE);
    h.run_steps(3);
    h.get_by_label("T, empty").click();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "sad violin, 0.5 s, on 3. Put on T").click();
    h.run_steps(2);
    h.get_by_label("T, sad violin, Sad, also on 3");
}
