//! Library: review snapshots, row names, selecting, deleting with Undo
//! (file and keys come back), filtering, and the key picker.

mod support;

use eframe::egui;
use egui::accesskit::Role;
use egui_kittest::SnapshotResults;
use egui_kittest::kittest::Queryable;
use soundbored::input::keys::Slot;

fn open_library(name: &str, size: egui::Vec2) -> egui_kittest::Harness<'static, soundbored::ui::SoundboredApp> {
    let mut h = support::app_harness(name, size);
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num2);
    h.run_steps(3);
    h
}

#[test]
fn library_snapshots() {
    let mut results = SnapshotResults::new();
    for (name, size) in [("library_wide", support::WIDE), ("library_narrow", support::NARROW)] {
        let mut h = open_library(name, size);
        h.snapshot_options(name, &support::snapshot_options());
        results.extend_harness(&mut h);
    }
    results.unwrap();
}

#[test]
fn rows_read_as_one_sentence() {
    let h = open_library("library_names", support::WIDE);
    h.get_by_label_contains("BRUH, Memes, on 1 and X, ");
    h.get_by_label_contains("老师你好, not on a key, ");
    h.get_by_label("Select “BRUH”");
    h.get_by_label("Preview “BRUH” on headphones");
}

#[test]
fn delete_then_undo_restores_the_file_and_its_keys() {
    let mut h = open_library("library_delete", support::WIDE);
    h.get_by_label_contains("BRUH, Memes, on 1 and X, ").click();
    h.run_steps(2);
    h.key_press(egui::Key::Delete);
    h.run_steps(3);
    assert!(h.query_by_label_contains("BRUH, Memes").is_none(), "row gone");
    assert!(h.state().config().board.get(Slot(1)).is_none(), "keys unbound");
    assert_eq!(h.state().library_len(), support::CLIPS.len() - 1);
    h.get_by_label("Undo").click();
    h.run_steps(3);
    assert_eq!(h.state().library_len(), support::CLIPS.len(), "clip back");
    assert!(h.state().config().board.get(Slot(1)).is_some(), "on 1 again");
    assert!(h.state().config().board.get(Slot(38)).is_some(), "and on X");
    h.get_by_label_contains("BRUH, Memes, on 1 and X, ");
}

#[test]
fn filters_narrow_the_table() {
    let mut h = open_library("library_filter", support::WIDE);
    h.get_by_role_and_label(Role::Button, "Sad, 1 clips").click();
    h.run_steps(2);
    h.get_by_label_contains("sad violin, Sad");
    assert!(h.query_by_label_contains("BRUH, Memes").is_none());
}

#[test]
fn ticking_two_rows_shows_the_bulk_bar() {
    let mut results = SnapshotResults::new();
    let mut h = open_library("library_bulk", support::WIDE);
    h.get_by_label("Select “BRUH”").click();
    h.run_steps(1);
    h.get_by_label("Select “airhorn”").click();
    h.run_steps(2);
    h.get_by_label("2 selected");
    h.snapshot_options("library_bulk", &support::snapshot_options());
    results.extend_harness(&mut h);
    results.unwrap();
}

#[test]
fn trim_editor_opens_and_handles_move_with_arrows() {
    let mut results = SnapshotResults::new();
    let mut h = open_library("library_trim", support::WIDE);
    h.get_by_label("Trim").click();
    // The clip is scanned on a background thread.
    for _ in 0..60 {
        h.run_steps(1);
        if h.query_by_label("Trim clip").is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    h.get_by_label("Trim clip");
    h.run_steps(2);
    h.snapshot_options("trim_editor", &support::snapshot_options());
    let start = h.get_by_label("Start: 0.00 seconds");
    start.focus();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowRight);
    h.run_steps(2);
    h.get_by_label("Start: 0.10 seconds");
    results.extend_harness(&mut h);
    results.unwrap();
}

#[test]
fn tags_dialog_snapshot() {
    let mut results = SnapshotResults::new();
    let mut h = open_library("library_tags", support::WIDE);
    h.get_by_label("Tags…").click();
    h.run_steps(3);
    h.get_by_label("New tag name");
    h.snapshot_options("library_tags_dialog", &support::snapshot_options());
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(h.query_by_label("New tag name").is_none(), "Esc closes it");
    results.extend_harness(&mut h);
    results.unwrap();
}
