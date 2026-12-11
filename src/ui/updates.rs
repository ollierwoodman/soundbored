//! Updates: the daily check, the offer in Settings → About (and a callout above
//! every page until it's been seen), and installing: download, verify, swap the
//! exe and restart. The work itself is in `crate::update`.

use std::time::{Duration, Instant};

use eframe::egui::Ui;

use super::app::SoundboredApp;
use super::jobs::{JobResult, err_string};
use super::settings::{SettingsPage, group, rule};
use super::widgets::{self, Button, Tone};
use crate::config::Page;
use crate::update::{self, CURRENT, Release};

/// Longest release-notes text shown in the app; the release page has the rest.
const NOTES_MAX_CHARS: usize = 800;

/// A failed automatic check (often: started with Windows before the network
/// was up) is tried again this much later rather than the next day.
const RETRY_AFTER_FAILURE: Duration = Duration::from_secs(60 * 60);

/// What a check started with "Check now" found when there was nothing to offer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckOutcome {
    UpToDate,
    Failed(String),
}

#[derive(Default)]
pub struct UpdateState {
    pub checking: bool,
    /// A newer release than this build that hasn't been skipped.
    pub available: Option<Release>,
    pub installing: bool,
    pub outcome: Option<CheckOutcome>,
    /// The offer has been on screen in Settings → About, so the callout stops.
    pub seen: bool,
    /// `last_check_unix` before the check in flight, put back if it fails.
    previous_check: u64,
    /// No automatic check before this (after a failure).
    retry_at: Option<Instant>,
}

impl SoundboredApp {
    /// Start the daily check when it's due. Called every frame.
    pub(super) fn poll_updates(&mut self) {
        if !self.system || !update::enabled() || self.updates.checking || self.updates.installing {
            return;
        }
        if self.updates.retry_at.is_some_and(|t| Instant::now() < t) {
            return;
        }
        if update::check_due(&self.config.update, crate::library::unix_now()) {
            self.start_update_check(false);
        }
    }

    fn start_update_check(&mut self, manual: bool) {
        self.updates.previous_check = self.config.update.last_check_unix;
        self.config.update.last_check_unix = crate::library::unix_now();
        self.updates.checking = true;
        self.updates.outcome = None;
        // Asking by hand offers a skipped version again.
        let skipped = if manual { None } else { self.config.update.skipped_version.clone() };
        self.jobs.spawn(move || JobResult::UpdateChecked { manual, result: err_string(update::check(skipped.as_deref())) });
    }

    pub(super) fn on_update_checked(&mut self, manual: bool, result: Result<Option<Release>, String>) {
        self.updates.checking = false;
        self.updates.retry_at = None;
        match result {
            Ok(Some(release)) => {
                tracing::info!("update available: {}", release.version);
                self.updates.seen = false;
                self.updates.available = Some(release);
            }
            Ok(None) if manual => self.updates.outcome = Some(CheckOutcome::UpToDate),
            Ok(None) => {}
            Err(e) => {
                tracing::warn!("update check failed: {e}");
                // It didn't happen: keep "Last checked" truthful, and try again soon.
                self.config.update.last_check_unix = self.updates.previous_check;
                self.updates.retry_at = Some(Instant::now() + RETRY_AFTER_FAILURE);
                if manual {
                    self.updates.outcome = Some(CheckOutcome::Failed(e));
                }
            }
        }
    }

    /// Deliver a check's result as if it came back from GitHub (UI tests
    /// never go online). `manual`: as if started with "Check now".
    #[doc(hidden)]
    pub fn test_update_checked(&mut self, manual: bool, result: Result<Option<Release>, String>) {
        self.on_update_checked(manual, result);
    }

    fn install_update(&mut self) {
        let Some(release) = self.updates.available.clone() else { return };
        self.updates.installing = true;
        self.jobs.spawn(move || JobResult::UpdateInstalled(err_string(update::install(&release))));
    }

    pub(super) fn on_update_installed(&mut self, result: Result<(), String>) {
        if let Err(e) = result {
            self.updates.installing = false;
            self.toast_err(format!("Couldn't install the update: {e}"));
            return;
        }
        // The new exe is in place: start it, the same way "Restart as administrator" does.
        self.save_config();
        match update::relaunch() {
            Ok(()) => std::process::exit(0),
            Err(e) => {
                self.updates.installing = false;
                self.updates.available = None;
                self.toast_err(format!("The update is installed, but soundbored couldn't restart ({e:#}). Quit and start it again."));
            }
        }
    }

    fn skip_update(&mut self) {
        if let Some(release) = self.updates.available.take() {
            self.toast(format!("Skipped version {}. soundbored will tell you about the next one.", release.version));
            self.config.update.skipped_version = Some(release.version);
        }
    }

    /// A callout above every page while an offer is waiting and unseen.
    pub(super) fn update_callout(&mut self, ui: &mut Ui) {
        let Some(release) = &self.updates.available else { return };
        if self.updates.seen || self.updates.installing {
            return;
        }
        let text = format!("soundbored {} is available.", release.version);
        if widgets::callout(ui, Tone::Info, &text, Some("See what's new")) {
            self.go(Page::Settings);
            self.settings.page = SettingsPage::About;
        }
    }

    /// Settings → About → Updates.
    pub(super) fn updates_group(&mut self, ui: &mut Ui) {
        let (mut check, mut install, mut skip) = (false, false, false);
        let updates = &mut self.updates;
        let config = &mut self.config.update;
        group(ui, "Updates", |ui| {
            if let Some(release) = &updates.available {
                updates.seen = true;
                let title = format!("Version {} is available", release.version);
                let description = if updates.installing {
                    "Downloading and checking the update. soundbored restarts when it's done.".to_owned()
                } else {
                    format!("You have {CURRENT}.")
                };
                widgets::setting_row(ui, &title, &description, |ui, _| {
                    if updates.installing {
                        widgets::status_mark(ui, Tone::Info, "Installing the update");
                    } else {
                        install = Button::new("Install and restart").primary().show(ui).clicked();
                        skip = Button::new("Skip this version").show(ui).clicked();
                    }
                });
                let notes = release.notes.trim();
                if !notes.is_empty() {
                    let mut shown: String = notes.chars().take(NOTES_MAX_CHARS).collect();
                    if shown.len() < notes.len() {
                        shown.push('…');
                    }
                    ui.label(widgets::secondary(ui, shown));
                }
                if !release.page.is_empty() {
                    ui.hyperlink_to("Release page on GitHub", &release.page);
                }
            } else {
                let (title, description) = if updates.checking {
                    ("Checking for updates…", format!("You have {CURRENT}."))
                } else {
                    match &updates.outcome {
                        Some(CheckOutcome::UpToDate) => ("soundbored is up to date", format!("You have the latest version, {CURRENT}.")),
                        Some(CheckOutcome::Failed(e)) => ("Couldn't check for updates", e.clone()),
                        None if config.last_check_unix == 0 => ("Check for updates", format!("You have {CURRENT}. Not checked yet.")),
                        None => (
                            "Check for updates",
                            format!("You have {CURRENT}. Last checked {}.", super::library::ago(config.last_check_unix)),
                        ),
                    }
                };
                widgets::setting_row(ui, title, &description, |ui, _| {
                    check = Button::new("Check now").enabled(!updates.checking).show(ui).clicked();
                });
            }
            rule(ui);
            widgets::setting_row(
                ui,
                "Check for updates automatically",
                "Once a day, soundbored asks GitHub for its latest release. Nothing about you is sent.",
                |ui, name| widgets::toggle(ui, &mut config.check, name),
            );
        });
        if check {
            self.start_update_check(true);
        }
        if install {
            self.install_update();
        }
        if skip {
            self.skip_update();
        }
    }
}
