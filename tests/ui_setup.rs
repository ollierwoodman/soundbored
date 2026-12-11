//! The first-run setup wizard: every step as a review snapshot, Next / Back
//! / Skip, focus on each step's heading, and finishing.

mod support;

use egui_kittest::SnapshotResults;
use egui_kittest::kittest::Queryable;
use soundbored::config::Page;

const HEADINGS: [&str; 7] = [
    "Play sounds into voice chat",
    "Install the virtual cable",
    "Check your microphone",
    "Point voice chat at the cable",
    "Your hotkey",
    "Add your first sounds",
    "You're all set",
];

#[test]
fn walks_every_step_with_focus_on_each_heading_then_finishes() {
    let mut results = SnapshotResults::new();
    let mut h = support::new_user_harness("setup_walk", support::WIDE);
    h.run_steps(3);
    for (i, heading) in HEADINGS.iter().enumerate() {
        let label = format!("Step {} of 7: {heading}", i + 1);
        let node = h.get_by_label(&label);
        if i > 0 {
            assert!(node.is_focused(), "focus moves to the heading of step {}", i + 1);
        }
        if i == 4 {
            h.state_mut().test_hud_opened();
            h.run_steps(2);
        }
        h.snapshot_options(format!("setup_{}", i + 1), &support::snapshot_options());
        let next = match i {
            0 => "Get started",
            6 => "Finish",
            _ => "Next",
        };
        h.get_by_label(next).click();
        h.run_steps(3);
    }
    assert!(h.state().config().ui.setup_done);
    assert_eq!(h.state().page(), Page::Board);
    results.extend_harness(&mut h);
    results.unwrap();
}

#[test]
fn back_and_skip() {
    let mut h = support::new_user_harness("setup_skip", support::WIDE);
    h.run_steps(3);
    h.get_by_label("Get started").click();
    h.run_steps(2);
    h.get_by_label("Step 2 of 7: Install the virtual cable");
    h.get_by_label("Back").click();
    h.run_steps(2);
    h.get_by_label("Step 1 of 7: Play sounds into voice chat");
    h.get_by_label("Skip setup for now").click();
    h.run_steps(2);
    assert!(h.state().config().ui.setup_done, "skipping counts as done");
    assert!(h.query_by_label("Skip setup for now").is_none());
}

#[test]
fn existing_users_never_see_the_wizard() {
    let mut h = support::app_harness("setup_existing", support::WIDE);
    h.run_steps(2);
    assert!(h.query_by_label("Skip setup for now").is_none());
}
