//! The app frame around every page: the sidebar (navigation and live
//! status), callouts, toasts with actions, keyboard shortcuts and their
//! sheet, the one-time tray notice, and window/appearance bookkeeping.

use std::time::{Duration, Instant};

use eframe::egui;

use egui::accesskit::{AriaCurrent, Role};
use egui::{Align2, Color32, CornerRadius, FontId, Key, KeyboardShortcut, Modifiers, Rect, RichText, Sense, Stroke, Ui, Vec2, WidgetInfo};

use super::app::SoundboredApp;
use super::theme::{self, c, icon, pal};
use super::undo::UndoAction;
use super::widgets::{self, Button, Tone};
use crate::config::{Page, WindowGeometry};
use crate::input::keys::{key_label, sorted_chord};
use crate::listen::ListenStatus;
use crate::platform;

/// Below this window width the sidebar shows icons only.
pub const COLLAPSE_BELOW: f32 = 1100.0;
pub const SIDEBAR_WIDE: f32 = 216.0;
pub const SIDEBAR_NARROW: f32 = 64.0;

/// The smallest window (inner size, in points) every page is laid out for.
/// The real minimum grows with the interface size, so zooming in never
/// squeezes the pages below this.
pub const MIN_WINDOW: Vec2 = Vec2::new(1000.0, 620.0);
/// Interface size limits (Settings → General, Ctrl+= and Ctrl+−).
pub const MIN_SCALE: f32 = 0.9;
pub const MAX_SCALE: f32 = 1.5;
/// Room the title bar and window frame take around the inner area.
const WINDOW_FRAME: Vec2 = Vec2::new(16.0, 40.0);

/// The biggest interface size at which the minimum window still fits a
/// monitor work area of `work` (in points at 100 %), rounded down to a
/// whole percent and kept within [`MIN_SCALE`]..=[`MAX_SCALE`].
pub fn max_scale_for(work: Vec2) -> f32 {
    let room = work - WINDOW_FRAME;
    let fit = (room.x / MIN_WINDOW.x).min(room.y / MIN_WINDOW.y);
    ((fit * 100.0 + 1e-3).floor() / 100.0).clamp(MIN_SCALE, MAX_SCALE)
}

/// The interface size to use: what the user chose, capped by the screen.
pub fn effective_scale(chosen: f32, cap: f32) -> f32 {
    chosen.clamp(MIN_SCALE, MAX_SCALE).min(cap.max(MIN_SCALE))
}

/// The minimum inner size to ask for at interface size `zoom`, in egui
/// points (egui scales it by the zoom). It never exceeds the work area, so
/// on a tiny screen the window can at least still fit.
pub fn min_window_points(zoom: f32, work: Option<Vec2>) -> Vec2 {
    match work {
        Some(work) => MIN_WINDOW.min((work - WINDOW_FRAME) / zoom.max(0.1)),
        None => MIN_WINDOW,
    }
}

const INFO_TOAST: Duration = Duration::from_secs(8);
const UNDO_TOAST: Duration = Duration::from_secs(10);
const MAX_TOASTS: usize = 3;

#[derive(Clone, Debug, PartialEq)]
pub enum ToastAction {
    Undo,
    /// Copy these details to the clipboard (errors).
    Copy(String),
}

pub struct Toast {
    pub id: u64,
    pub text: String,
    pub tone: Tone,
    pub action: Option<ToastAction>,
    /// Time left on screen; paused while hovered or focused.
    pub remaining: Duration,
    /// Errors stay until dismissed.
    pub sticky: bool,
}

/// Shell state that isn't settings.
pub struct ShellState {
    pub toasts: Vec<Toast>,
    next_toast: u64,
    last_tick: Instant,
    /// Ctrl+F was pressed: the page focuses its search box.
    pub focus_search: bool,
    pub shortcut_sheet: bool,
    /// Showing the one-time "still running in the tray" dialog.
    pub tray_notice: bool,
    /// Highest player-clip bite id the user has seen on the page.
    pub bites_seen: u64,
    last_appearance_poll: Option<Instant>,
    /// The interface size last applied (the zoom factor).
    applied_scale: f32,
    /// `config.ui.scale` and the screen cap when they were last applied.
    chosen_scale: f32,
    seen_cap: f32,
    /// The biggest interface size the window's monitor fits.
    scale_cap: f32,
    /// Work area of the window's monitor: physical pixels, and in points at 100 %.
    work_area: Option<(Rect, Vec2)>,
    /// The minimum size last sent: (zoom, native pixels per point, size).
    min_size_sent: Option<(f32, f32, Vec2)>,
    /// After the minimum size grows, pull the window back on screen once
    /// the resize has landed: check from the first time until the second.
    fit_window: Option<(Instant, Instant)>,
    /// When the zoom last changed (window rects lag behind it briefly).
    zoom_changed_at: Option<Instant>,
    /// When the window was last enlarged to the minimum size.
    last_grow: Option<Instant>,
    /// The zoom factor seen last frame (window rects are stale for a frame
    /// after it changes).
    last_zoom: f32,
    last_tray_tip: String,
}

impl Default for ShellState {
    fn default() -> Self {
        Self {
            toasts: Vec::new(),
            next_toast: 1,
            last_tick: Instant::now(),
            focus_search: false,
            shortcut_sheet: false,
            tray_notice: false,
            bites_seen: 0,
            last_appearance_poll: None,
            applied_scale: 0.0,
            chosen_scale: 0.0,
            seen_cap: 0.0,
            scale_cap: MAX_SCALE,
            work_area: None,
            min_size_sent: None,
            fit_window: None,
            zoom_changed_at: None,
            last_grow: None,
            last_zoom: 0.0,
            last_tray_tip: String::new(),
        }
    }
}

/// Keycap labels for a chord, in display order.
pub fn chord_keys(keys: &[crate::input::keys::KeyCode]) -> Vec<String> {
    sorted_chord(keys).into_iter().map(key_label).collect()
}

/// Is `geom` (logical points) visible on one of `monitors` (physical pixels)?
/// At least a 120×40 strip of its title bar must be on a work area.
pub fn geometry_on_screen(geom: &WindowGeometry, monitors: &[(i32, i32, i32, i32)]) -> bool {
    let ppp = if geom.ppp > 0.0 { geom.ppp } else { 1.0 };
    let (x, y, w) = (geom.x * ppp, geom.y * ppp, geom.w * ppp);
    monitors.iter().any(|&(l, t, r, b)| {
        let (l, t, r, b) = (l as f32, t as f32, r as f32, b as f32);
        let overlap_w = (x + w).min(r) - x.max(l);
        let title_visible = y >= t - 8.0 && y + 40.0 <= b;
        overlap_w >= 120.0 && title_visible
    })
}

impl SoundboredApp {
    // ----- toasts and undo -----------------------------------------------------

    fn push_toast(&mut self, text: String, tone: Tone, action: Option<ToastAction>, life: Duration, sticky: bool) {
        let id = self.shell.next_toast;
        self.shell.next_toast += 1;
        // A newer undo replaces the older offer.
        if action == Some(ToastAction::Undo) {
            for t in &mut self.shell.toasts {
                if t.action == Some(ToastAction::Undo) {
                    t.action = None;
                }
            }
        }
        self.shell.toasts.push(Toast { id, text, tone, action, remaining: life, sticky });
        let excess = self.shell.toasts.len().saturating_sub(MAX_TOASTS);
        self.shell.toasts.drain(..excess);
    }

    pub(super) fn toast(&mut self, text: impl Into<String>) {
        self.push_toast(text.into(), Tone::Ok, None, INFO_TOAST, false);
    }

    pub(super) fn toast_info(&mut self, text: impl Into<String>) {
        self.push_toast(text.into(), Tone::Info, None, INFO_TOAST, false);
    }

    /// Errors stay until dismissed and offer Copy details.
    pub(super) fn toast_err(&mut self, text: impl Into<String>) {
        let text = text.into();
        tracing::warn!("{text}");
        let details = format!("soundbored {}: {text}", env!("CARGO_PKG_VERSION"));
        self.push_toast(text, Tone::Bad, Some(ToastAction::Copy(details)), INFO_TOAST, true);
    }

    /// Report an edit that already happened and offer to undo it.
    pub(super) fn toast_undo(&mut self, text: impl Into<String>, action: UndoAction) {
        let text = text.into();
        self.undo.push(text.clone(), action);
        self.push_toast(text, Tone::Ok, Some(ToastAction::Undo), UNDO_TOAST, false);
    }

    /// Put back the last undoable edit (toast button or Ctrl+Z).
    pub(super) fn apply_undo(&mut self) {
        let Some((what, action)) = self.undo.take() else { return };
        for t in &mut self.shell.toasts {
            if t.action == Some(ToastAction::Undo) {
                t.action = None;
                t.remaining = Duration::ZERO;
            }
        }
        match action {
            UndoAction::Bindings(board) => self.config.board = *board,
            UndoAction::Tags { clip, tags } => {
                if let Some(c) = self.library.get_mut(&clip) {
                    c.tags = tags;
                }
            }
            UndoAction::Clips(clips) => {
                let trash = self.paths.trash_dir();
                for d in clips.into_iter().rev() {
                    let id = d.clip.id.clone();
                    if let Err(e) = self.library.restore(d.clip, d.index, &self.paths.clips_dir, &trash) {
                        self.toast_err(format!("Couldn't restore a clip: {e:#}"));
                        continue;
                    }
                    for slot in d.slots {
                        self.config.board.set(slot, Some(id.clone()));
                    }
                }
            }
        }
        self.toast(format!("Undone: {}", what.trim_end_matches('.')));
    }

    pub(super) fn draw_toasts(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let dt = now - self.shell.last_tick;
        self.shell.last_tick = now;
        if self.shell.toasts.is_empty() {
            return;
        }
        let p = pal(ctx);
        let mut dismiss = None;
        let mut undo = false;
        let mut copy = None;
        let mut paused = false;
        let area = egui::Area::new(egui::Id::unique("toasts"))
            .anchor(Align2::RIGHT_BOTTOM, [-20.0, -20.0])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.set_max_width(420.0);
                for t in &self.shell.toasts {
                    let frame = egui::Frame::new()
                        .fill(c(p.raised))
                        .stroke(Stroke::new(1.0, c(if t.tone == Tone::Bad { p.bad } else { p.border_strong })))
                        .corner_radius(theme::RADIUS_CARD)
                        .inner_margin(egui::Margin { left: 14, right: 8, top: 8, bottom: 8 })
                        .shadow(egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(110) })
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(t.tone.icon()).color(c(t.tone.color(p))).size(16.0));
                                ui.add(egui::Label::new(RichText::new(&t.text).color(c(p.text)).size(theme::SMALL)).wrap());
                                match &t.action {
                                    Some(ToastAction::Undo) => {
                                        let b = Button::new("Undo").icon(icon::ARROW_COUNTER_CLOCKWISE).small();
                                        undo |= b.tooltip("Undo (Ctrl+Z)").show(ui).clicked();
                                    }
                                    Some(ToastAction::Copy(details)) => {
                                        let clicked = Button::new("Copy details").small().show(ui).clicked();
                                        copy = copy.take().or_else(|| clicked.then(|| details.clone()));
                                    }
                                    None => {}
                                }
                                if Button::icon_only(icon::X, "Dismiss notification").small().show(ui).clicked() {
                                    dismiss = Some(t.id);
                                }
                            });
                        });
                    if frame.response.contains_pointer() {
                        paused = true;
                    }
                    ui.add_space(8.0);
                }
            });
        // Paused while hovered or while keyboard focus is inside a toast.
        let focus_inside =
            ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id)).is_some_and(|r| area.response.rect.contains_rect(r.rect));
        if !(paused || focus_inside) {
            for t in &mut self.shell.toasts {
                if !t.sticky {
                    t.remaining = t.remaining.saturating_sub(dt);
                }
            }
        }
        if let Some(id) = dismiss {
            self.shell.toasts.retain(|t| t.id != id);
        }
        if let Some(text) = copy {
            ctx.copy_text(text);
            self.toast("Copied the error details");
        }
        if undo {
            self.apply_undo();
        }
        self.shell.toasts.retain(|t| t.sticky || !t.remaining.is_zero());
        ctx.request_repaint_after(Duration::from_millis(250));
    }

    // ----- sidebar -------------------------------------------------------------------

    /// Unseen player-clip bites (badge on the nav item).
    fn unseen_bites(&self) -> usize {
        if !self.config.player_clips.enabled {
            return 0;
        }
        self.core.listener().feed().iter().filter(|b| b.id > self.shell.bites_seen).count()
    }

    pub(super) fn sidebar(&mut self, root: &mut Ui) {
        let ctx = root.ctx().clone();
        let p = pal(&ctx);
        let collapsed = ctx.content_rect().width() < COLLAPSE_BELOW;
        let width = if collapsed { SIDEBAR_NARROW } else { SIDEBAR_WIDE };
        let unseen = self.unseen_bites();
        let latest_toast = self.shell.toasts.last().map(|t| (t.text.clone(), t.tone == Tone::Bad));
        egui::Panel::left("sidebar")
            .exact_size(width)
            .resizable(false)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(c(p.sidebar))
                    .stroke(Stroke::new(1.0, c(p.border_faint)))
                    .inner_margin(egui::Margin::symmetric(12, 16)),
            )
            .show(root, |ui| {
                // Screen readers hear every toast, from a region that never moves.
                match &latest_toast {
                    Some((text, err)) => widgets::live_region(ui, "toasts", text, *err),
                    None => widgets::live_region(ui, "toasts", "", false),
                }
                ui.spacing_mut().item_spacing.y = 4.0;
                // Status sits at the bottom, sized to its content.
                egui::Panel::bottom("sidebar_status").resizable(false).show_separator_line(false).frame(egui::Frame::NONE).show(ui, |ui| {
                    if collapsed {
                        self.status_collapsed(ui);
                    } else {
                        self.status_card(ui);
                    }
                });
                self.logo(ui, collapsed);
                ui.add_space(12.0);
                for (page, glyph) in [
                    (Page::Board, icon::KEYBOARD),
                    (Page::Library, icon::MUSIC_NOTES),
                    (Page::Discover, icon::COMPASS),
                    (Page::PlayerClips, icon::MICROPHONE),
                    (Page::Settings, icon::GEAR_SIX),
                ] {
                    let badge = if page == Page::PlayerClips { unseen } else { 0 };
                    if nav_item(ui, page, glyph, self.tab == page, collapsed, badge).clicked() {
                        self.go(page);
                    }
                }
            });
    }

    fn logo(&self, ui: &mut Ui, collapsed: bool) {
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            let tex = self.logo_texture(ui.ctx());
            ui.add(egui::Image::new((tex.id(), Vec2::splat(28.0))).alt_text(""));
            if !collapsed {
                ui.label(widgets::strong("soundbored", theme::TITLE));
            }
        });
    }

    fn logo_texture(&self, ctx: &egui::Context) -> egui::TextureHandle {
        let id = egui::Id::unique("soundbored.logo");
        if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
            return t;
        }
        let size = 64;
        let img = egui::ColorImage::from_rgba_unmultiplied([size, size], &theme::app_icon(size as u32));
        let tex = ctx.load_texture("logo", img, egui::TextureOptions::LINEAR);
        ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
        tex
    }

    /// (tone, short value, long description) for voice chat.
    fn voice_chat_status(&self) -> (Tone, &'static str, String) {
        let (_, cable, _) = self.core.engine.status.snapshot();
        if cable.running {
            let dev = cable.device.unwrap_or_else(|| "the virtual cable".into());
            (Tone::Ok, "Connected", format!("Clips play into “{dev}”"))
        } else if let Some(e) = cable.error {
            (Tone::Bad, "Problem", e)
        } else {
            (Tone::Warn, "Not set up", "VB-Audio Virtual Cable wasn't found".into())
        }
    }

    fn listening_status(&self) -> Option<(Tone, String)> {
        if !self.config.player_clips.enabled {
            return None;
        }
        Some(match self.core.listener().status() {
            ListenStatus::Listening => (Tone::Ok, "On".to_owned()),
            ListenStatus::Paused => (Tone::Warn, "Paused".to_owned()),
            ListenStatus::Starting => (Tone::Info, "Starting".to_owned()),
            ListenStatus::NeedsSetup => (Tone::Warn, "Needs setup".to_owned()),
            ListenStatus::Error(_) => (Tone::Bad, "Stopped".to_owned()),
            ListenStatus::Off => (Tone::Neutral, "Off".to_owned()),
        })
    }

    fn status_card(&mut self, ui: &mut Ui) {
        let p = pal(ui.ctx());
        egui::Frame::new()
            .fill(c(p.page))
            .stroke(Stroke::new(1.0, c(p.border_faint)))
            .corner_radius(theme::RADIUS_CARD)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 10.0;
                ui.vertical(|ui| {
                    let (tone, value, detail) = self.voice_chat_status();
                    let row = status_row(ui, tone, "Voice chat", value);
                    let row = row.on_hover_text(&detail);
                    if row.clicked() && tone != Tone::Ok {
                        self.go(Page::Settings);
                    }
                    if let Some((tone, value)) = self.listening_status()
                        && status_row(ui, tone, "Player clips", &value).clicked()
                    {
                        self.go(Page::PlayerClips);
                    }
                    let keys = chord_keys(&self.config.hotkeys.trigger);
                    let hud = ui.horizontal(|ui| {
                        ui.label(RichText::new("HUD").color(c(p.text_secondary)).size(theme::SMALL));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for k in keys.iter().rev() {
                                widgets::keycap(ui, k);
                            }
                        });
                    });
                    let hud = ui.interact(hud.response.rect, egui::Id::unique("sidebar_hud"), Sense::click());
                    let spoken = format!("HUD shortcut: {}. Change it in Settings", keys.join("+"));
                    hud.widget_info(|| WidgetInfo::labeled(Role::Link, true, &spoken));
                    if hud.on_hover_text("Press in game to open the HUD (click to change)").clicked() {
                        self.go(Page::Settings);
                    }
                    if Button::new("Stop all sounds").icon(icon::STOP).fill_width().show(ui).clicked() {
                        self.core.stop_all();
                    }
                });
            });
    }

    fn status_collapsed(&mut self, ui: &mut Ui) {
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            let (tone, value, detail) = self.voice_chat_status();
            widgets::status_mark(ui, tone, &format!("Voice chat: {value}")).on_hover_text(format!("Voice chat: {value}. {detail}"));
            if let Some((tone, value)) = self.listening_status() {
                widgets::status_mark(ui, tone, &format!("Player clips: {value}")).on_hover_text(format!("Player clips: {value}"));
            }
            if Button::icon_only(icon::STOP, "Stop all sounds").secondary().show(ui).clicked() {
                self.core.stop_all();
            }
        });
    }

    /// Switch page (and remember it).
    pub(super) fn go(&mut self, page: Page) {
        if self.tab == Page::PlayerClips || page == Page::PlayerClips {
            self.mark_bites_seen();
        }
        self.tab = page;
        self.config.ui.last_page = page;
    }

    pub(super) fn mark_bites_seen(&mut self) {
        if let Some(max) = self.core.listener().feed().iter().map(|b| b.id).max() {
            self.shell.bites_seen = self.shell.bites_seen.max(max);
        }
    }

    // ----- callouts ------------------------------------------------------------------

    /// Problems that need the user, above the page content.
    pub(super) fn callouts(&mut self, ui: &mut Ui) {
        let (_, cable, _) = self.core.engine.status.snapshot();
        if !self.system {
            return;
        }
        if !cable.running
            && widgets::callout(
                ui,
                Tone::Warn,
                "Clips can't reach voice chat yet: VB-Audio Virtual Cable wasn't found. You'll still hear previews.",
                Some("Set it up"),
            )
        {
            self.go(Page::Settings);
        }
        if self.cable_defaults.0
            && widgets::callout(
                ui,
                Tone::Bad,
                "Windows is sending all sound to “CABLE Input”, so your game audio goes into voice chat and you hear nothing. \
                 Make your headphones the default playback device.",
                Some("Open Sound settings"),
            )
        {
            super::app::open_sound_settings();
        }
        if self.cable_defaults.1 {
            widgets::callout(
                ui,
                Tone::Warn,
                "Windows' default microphone is “CABLE Output”, so every app hears your mic through soundbored. That's fine \
                 while it's running; otherwise make your real mic the default recording device.",
                None,
            );
        }
        if let Some(e) = self.core.hotkey_error.clone() {
            widgets::callout(ui, Tone::Bad, &format!("Global hotkeys couldn't start: {e}"), None);
        }
        if self.hotkey_block_hint
            && widgets::callout(
                ui,
                Tone::Warn,
                "The focused app runs as administrator, so soundbored can't see your hotkeys there.",
                Some("Restart as administrator"),
            )
        {
            self.restart_as_admin();
        }
        self.update_callout(ui);
    }

    // ----- shortcuts ---------------------------------------------------------------

    /// App-wide shortcuts. None fire while typing in a text box or while a
    /// shortcut is being recorded, and none are single printable characters.
    pub(super) fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.settings.recording.is_some() || ctx.egui_wants_keyboard_input() || self.in_setup() {
            return;
        }
        let pages = [
            (Key::Num1, Page::Board),
            (Key::Num2, Page::Library),
            (Key::Num3, Page::Discover),
            (Key::Num4, Page::PlayerClips),
            (Key::Num5, Page::Settings),
        ];
        let mut go = None;
        let (find, sheet, undo) = ctx.input_mut(|i| {
            for (key, page) in pages {
                if i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, key)) {
                    go = Some(page);
                }
            }
            (
                i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::F)),
                i.consume_key(Modifiers::NONE, Key::F1) || i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Slash)),
                i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Z)),
            )
        });
        if let Some(page) = go {
            self.go(page);
        }
        if find {
            if !matches!(self.tab, Page::Board | Page::Library | Page::Discover) {
                self.go(Page::Library);
            }
            self.shell.focus_search = true;
        }
        if sheet {
            self.shell.shortcut_sheet = !self.shell.shortcut_sheet;
        }
        if undo {
            if self.undo.peek().is_some() {
                self.apply_undo();
            } else {
                self.toast_info("Nothing to undo");
            }
        }
    }

    /// Does this page's search box want focus (Ctrl+F)? Clears the request.
    pub(super) fn take_search_focus(&mut self) -> bool {
        std::mem::take(&mut self.shell.focus_search)
    }

    pub(super) fn shortcut_sheet(&mut self, ctx: &egui::Context) {
        if !self.shell.shortcut_sheet {
            return;
        }
        let p = pal(ctx);
        let rows: &[(&[&str], &str)] = &[
            (&["Ctrl", "1"], "Board"),
            (&["Ctrl", "2"], "Library"),
            (&["Ctrl", "3"], "Discover"),
            (&["Ctrl", "4"], "Player clips"),
            (&["Ctrl", "5"], "Settings"),
            (&["Ctrl", "F"], "Search"),
            (&["Ctrl", "Z"], "Undo the last change"),
            (&["Space"], "Preview the selected clip"),
            (&["F2"], "Rename the selected clip"),
            (&["Del"], "Delete the clip, or unbind the key"),
            (&["Ctrl", "="], "Bigger interface"),
            (&["Ctrl", "−"], "Smaller interface"),
            (&["F1"], "This list"),
        ];
        let trigger = chord_keys(&self.config.hotkeys.trigger);
        let modal = egui::Modal::new(egui::Id::unique("shortcut_sheet"))
            .frame(
                egui::Frame::new()
                    .fill(c(p.popover))
                    .stroke(Stroke::new(1.0, c(p.border_strong)))
                    .corner_radius(theme::RADIUS_DIALOG)
                    .inner_margin(20),
            )
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.horizontal(|ui| {
                    let h = ui.label(widgets::strong("Keyboard shortcuts", theme::TITLE));
                    h.widget_info(|| WidgetInfo::labeled(Role::Heading, true, "Keyboard shortcuts"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if Button::icon_only(icon::X, "Close").small().show(ui).clicked() {
                            self.shell.shortcut_sheet = false;
                        }
                    });
                });
                ui.add_space(8.0);
                ui.label(widgets::secondary(ui, "In soundbored").size(theme::SMALL));
                egui::Grid::new("shortcuts").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                    for (keys, what) in rows {
                        let keys: Vec<String> = keys.iter().map(|k| (*k).to_owned()).collect();
                        widgets::chord(ui, &keys);
                        ui.label(*what);
                        ui.end_row();
                    }
                });
                ui.add_space(10.0);
                ui.label(widgets::secondary(ui, "In game").size(theme::SMALL));
                egui::Grid::new("shortcuts_game").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                    widgets::chord(ui, &trigger);
                    ui.label("Open the HUD, then press a key to play its clip");
                    ui.end_row();
                    widgets::chord(ui, &["Enter".to_owned()]);
                    ui.label("Search your clips (while the HUD is open)");
                    ui.end_row();
                    widgets::chord(ui, &["Backspace".to_owned()]);
                    ui.label("Stop all sounds (while the HUD is open)");
                    ui.end_row();
                });
            });
        if modal.should_close() {
            self.shell.shortcut_sheet = false;
        }
    }

    // ----- tray notice -------------------------------------------------------------

    /// First close-to-tray: explain once that soundbored keeps running.
    pub(super) fn tray_notice(&mut self, ctx: &egui::Context) {
        if !self.shell.tray_notice {
            return;
        }
        let p = pal(ctx);
        let mut choice = None;
        egui::Modal::new(egui::Id::unique("tray_notice"))
            .frame(
                egui::Frame::new()
                    .fill(c(p.popover))
                    .stroke(Stroke::new(1.0, c(p.border_strong)))
                    .corner_radius(theme::RADIUS_DIALOG)
                    .inner_margin(20),
            )
            .show(ctx, |ui| {
                ui.set_width(400.0);
                let h = ui.label(widgets::strong("soundbored keeps running in the tray", theme::TITLE));
                h.widget_info(|| WidgetInfo::labeled(Role::Heading, true, "soundbored keeps running in the tray"));
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(widgets::secondary(
                        ui,
                        "So your hotkeys keep working while you play. Find it in the system tray (the ^ arrow on the \
                         taskbar); right-click its icon to quit. You can change this in Settings → General.",
                    ))
                    .wrap(),
                );
                ui.add_space(12.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let keep = Button::new("Keep running in the tray").primary().show(ui);
                    if !ui.ctx().memory(|m| m.focused().is_some()) {
                        keep.request_focus();
                    }
                    if keep.clicked() {
                        choice = Some(true);
                    }
                    if Button::new("Quit soundbored").show(ui).clicked() {
                        choice = Some(false);
                    }
                });
            });
        if let Some(keep) = choice {
            self.shell.tray_notice = false;
            self.config.ui.tray_notice_shown = true;
            if keep {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            } else {
                self.quit(ctx);
            }
        }
    }

    // ----- window and appearance ---------------------------------------------------

    /// Remember the window's size, position and state.
    pub(super) fn track_window(&mut self, ctx: &egui::Context) {
        let (outer, inner, maximized, minimized, ppp) = ctx.input(|i| {
            let v = i.viewport();
            (v.outer_rect, v.inner_rect, v.maximized, v.minimized, v.native_pixels_per_point)
        });
        // The window rects come in zoomed points, measured before a zoom
        // change took effect: skip the frame the interface size changes.
        let zoom = ctx.zoom_factor();
        let zoom_changed = (zoom - self.shell.last_zoom).abs() > 0.001;
        self.shell.last_zoom = zoom;
        if minimized == Some(true) || zoom_changed {
            return;
        }
        let (Some(outer), Some(inner)) = (outer, inner) else { return };
        let maximized = maximized.unwrap_or(false);
        // Saved in points at 100 % (what the window is created with).
        let mut geom = WindowGeometry {
            x: (outer.min.x * zoom).round(),
            y: (outer.min.y * zoom).round(),
            w: (inner.width() * zoom).round(),
            h: (inner.height() * zoom).round(),
            maximized,
            ppp: ppp.unwrap_or(1.0),
        };
        if maximized {
            // Keep the restored size and position for when it's un-maximised.
            if let Some(old) = self.config.ui.window {
                geom = WindowGeometry { maximized: true, ..old };
            }
        }
        if self.config.ui.window != Some(geom) {
            self.config.ui.window = Some(geom);
        }
    }

    /// Follow Windows' contrast and animation settings (on Auto), and keep
    /// the interface size in step with Ctrl+= / Ctrl+−.
    pub(super) fn track_appearance(&mut self, ctx: &egui::Context) {
        let due = self.shell.last_appearance_poll.is_none_or(|t| t.elapsed() > Duration::from_secs(2));
        if due {
            self.shell.last_appearance_poll = Some(Instant::now());
            let (hc, anim) = if self.system { (platform::high_contrast_on(), platform::animations_enabled()) } else { (false, true) };
            let mode = theme::Mode {
                high_contrast: self.config.ui.contrast.resolve(hc),
                reduce_motion: self.config.ui.reduce_motion.resolve(!anim),
            };
            if mode != theme::mode(ctx) {
                theme::apply_mode(ctx, mode);
            }
            self.shell.work_area = if self.system { window_work_area(ctx) } else { None };
            self.shell.scale_cap = self.shell.work_area.map_or(MAX_SCALE, |(_, pts)| max_scale_for(pts));
        }
        self.apply_interface_size(ctx);
    }

    /// The biggest interface size this screen fits, when it's below the
    /// biggest one offered.
    pub(super) fn interface_size_cap(&self) -> Option<f32> {
        (self.shell.scale_cap < MAX_SCALE).then_some(self.shell.scale_cap)
    }

    /// Keep the zoom factor, the window's minimum size and the screen in
    /// step: a settings change applies the chosen size (capped by what the
    /// screen fits); keyboard zoom (Ctrl+= / Ctrl+−) becomes the chosen size.
    fn apply_interface_size(&mut self, ctx: &egui::Context) {
        let zoom = ctx.zoom_factor();
        let cap = self.shell.scale_cap;
        let chosen = self.config.ui.scale;
        if (chosen - self.shell.chosen_scale).abs() > 0.001 || (cap - self.shell.seen_cap).abs() > 0.001 {
            let s = effective_scale(chosen, cap);
            if (s - zoom).abs() > 0.001 {
                ctx.set_zoom_factor(s);
                self.shell.zoom_changed_at = Some(Instant::now());
            }
            self.shell.applied_scale = s;
            self.shell.chosen_scale = chosen;
            self.shell.seen_cap = cap;
        } else if (zoom - self.shell.applied_scale).abs() > 0.001 {
            self.shell.zoom_changed_at = Some(Instant::now());
            let s = ((zoom * 100.0).round() / 100.0).clamp(MIN_SCALE, MAX_SCALE.min(cap).max(MIN_SCALE));
            if (s - zoom).abs() > 0.001 {
                ctx.set_zoom_factor(s);
            }
            self.shell.applied_scale = s;
            self.shell.chosen_scale = s;
            self.config.ui.scale = s;
        }

        // A new zoom takes effect next frame: size the window for it then.
        if (ctx.zoom_factor() - self.shell.applied_scale).abs() > 0.001 {
            return;
        }
        // The minimum window grows with the zoom (egui scales the points
        // it's given by the zoom factor that is in effect now).
        let native = ctx.input(|i| i.viewport().native_pixels_per_point).unwrap_or(1.0);
        let min = min_window_points(zoom, self.shell.work_area.map(|(_, pts)| pts));
        // (Not on start-up: the window opens where it was left.)
        let grew = self.shell.min_size_sent.is_some_and(|(z, _, m)| z * m.x < zoom * min.x - 0.5 || z * m.y < zoom * min.y - 0.5);
        if self.shell.min_size_sent != Some((zoom, native, min)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(min));
            self.shell.min_size_sent = Some((zoom, native, min));
            if grew && self.system {
                // The window's rects are a frame behind a zoom change, and
                // the resize happens after this frame: look a moment later.
                let now = Instant::now();
                self.shell.fit_window = Some((now + Duration::from_millis(150), now + Duration::from_millis(2000)));
            }
        }
        // Windows only holds a window to its minimum while the user drags
        // an edge: a window that opens, restores or stays smaller (say,
        // after a bigger interface size) is enlarged here.
        let settled = self.shell.zoom_changed_at.is_none_or(|t| t.elapsed() > Duration::from_millis(150));
        if self.system && settled {
            self.grow_to_min_size(ctx, min);
        } else if self.system {
            ctx.request_repaint_after(Duration::from_millis(160));
        }
        if let Some((from, until)) = self.shell.fit_window {
            let now = Instant::now();
            if now >= until {
                self.shell.fit_window = None;
            } else {
                if now >= from && self.keep_window_on_screen(ctx) {
                    self.shell.fit_window = None;
                }
                ctx.request_repaint_after(Duration::from_millis(40));
            }
        }
    }

    /// Make the window at least `min` (points) if it's smaller and not
    /// maximised or minimised.
    fn grow_to_min_size(&mut self, ctx: &egui::Context, min: Vec2) {
        let (inner, maximized, minimized) = ctx.input(|i| (i.viewport().inner_rect, i.viewport().maximized, i.viewport().minimized));
        let Some(inner) = inner else { return };
        if maximized == Some(true) || minimized == Some(true) {
            return;
        }
        let size = inner.size();
        if size.x >= min.x - 1.0 && size.y >= min.y - 1.0 {
            return;
        }
        // Once per half second at most, in case something else keeps
        // resizing it.
        if self.shell.last_grow.is_some_and(|t| t.elapsed() < Duration::from_millis(500)) {
            ctx.request_repaint_after(Duration::from_millis(500));
            return;
        }
        self.shell.last_grow = Some(Instant::now());
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size.max(min)));
    }

    /// After the window grew to a bigger minimum size, move it back inside
    /// its monitor's work area if it now hangs off an edge. Returns true
    /// once the window is in place.
    fn keep_window_on_screen(&self, ctx: &egui::Context) -> bool {
        let Some((work, _)) = self.shell.work_area else { return true };
        let (outer, inner, maximized) = ctx.input(|i| (i.viewport().outer_rect, i.viewport().inner_rect, i.viewport().maximized));
        let (Some(outer), Some(inner)) = (outer, inner) else { return false };
        if maximized == Some(true) {
            return true;
        }
        // Wait for the resize to land.
        let (_, _, min) = self.shell.min_size_sent.unwrap_or((1.0, 1.0, Vec2::ZERO));
        if inner.width() < min.x - 1.0 || inner.height() < min.y - 1.0 {
            return false;
        }
        let ppp = ctx.pixels_per_point();
        let px = Rect::from_min_max((outer.min.to_vec2() * ppp).to_pos2(), (outer.max.to_vec2() * ppp).to_pos2());
        // Windows' invisible resize borders may hang off the edge.
        let native = ppp / ctx.zoom_factor().max(0.1);
        let work = work.expand(8.0 * native);
        if work.contains_rect(px) {
            return true;
        }
        let x = px.min.x.min(work.max.x - px.width()).max(work.min.x);
        let y = px.min.y.min(work.max.y - px.height()).max(work.min.y);
        if (x - px.min.x).abs() < 1.0 && (y - px.min.y).abs() < 1.0 {
            return true; // bigger than the work area; nothing better to do
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(x / ppp, y / ppp)));
        false
    }

    /// Keep the tray tooltip in step with what matters.
    pub(super) fn update_tray_tooltip(&mut self) {
        let Some(tray) = &self.tray else { return };
        let (tone, _, _) = self.voice_chat_status();
        let tip = if !self.config.hotkeys.enabled {
            "soundbored — hotkeys off".to_owned()
        } else if tone == Tone::Ok {
            format!("soundbored — ready · {}", chord_keys(&self.config.hotkeys.trigger).join("+"))
        } else {
            "soundbored — voice chat not set up".to_owned()
        };
        if tip != self.shell.last_tray_tip {
            tray.set_tooltip(&tip);
            self.shell.last_tray_tip = tip;
        }
    }
}

/// The work area of the monitor the window is on: in physical pixels, and
/// its size in points at 100 %.
fn window_work_area(ctx: &egui::Context) -> Option<(Rect, Vec2)> {
    let (outer, native) = ctx.input(|i| (i.viewport().outer_rect, i.viewport().native_pixels_per_point));
    let native = native.unwrap_or(1.0).max(0.1);
    let areas: Vec<Rect> = platform::monitor_work_areas()
        .into_iter()
        .map(|(l, t, r, b)| Rect::from_min_max(egui::pos2(l as f32, t as f32), egui::pos2(r as f32, b as f32)))
        .collect();
    let center = outer.map(|o| (o.center().to_vec2() * ctx.pixels_per_point()).to_pos2());
    let area = match center {
        Some(c) => areas.iter().copied().min_by(|a, b| a.distance_sq_to_pos(c).total_cmp(&b.distance_sq_to_pos(c))),
        None => areas.first().copied(),
    }?;
    Some((area, area.size() / native))
}

/// One status line in the sidebar card. Clickable (opens the related page).
fn status_row(ui: &mut Ui, tone: Tone, label: &str, value: &str) -> egui::Response {
    let p = pal(ui.ctx());
    let row = ui.horizontal(|ui| {
        widgets::status_mark(ui, tone, &format!("{label}: {value}"));
        ui.label(RichText::new(label).color(c(p.text_secondary)).size(theme::SMALL));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(value).color(c(p.text)).size(theme::SMALL));
        });
    });
    let resp = ui.interact(row.response.rect, egui::Id::unique(("status_row", label)), Sense::click());
    let spoken = format!("{label}: {value}");
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &spoken));
    resp
}

/// A navigation entry: icon, label, current-page bar, optional badge.
fn nav_item(ui: &mut Ui, page: Page, glyph: &str, current: bool, collapsed: bool, badge: usize) -> egui::Response {
    let p = pal(ui.ctx());
    let size = if collapsed { Vec2::new(40.0, 40.0) } else { Vec2::new(ui.available_width(), 36.0) };
    let (rect, resp) = if collapsed {
        ui.vertical_centered(|ui| ui.allocate_exact_size(size, Sense::click())).inner
    } else {
        ui.allocate_exact_size(size, Sense::click())
    };
    if ui.is_rect_visible(rect) {
        let r = CornerRadius::same(8);
        if current {
            ui.painter().rect_filled(rect, r, c(p.sidebar.mix(p.accent, 0.15)));
            let bar = Rect::from_min_size(rect.min, Vec2::new(3.0, rect.height()));
            ui.painter().rect_filled(bar, CornerRadius { nw: 8, sw: 8, ne: 0, se: 0 }, c(p.accent));
        } else if resp.hovered() {
            ui.painter().rect_filled(rect, r, c(p.card));
        }
        let col = c(if current || resp.hovered() { p.text } else { p.text_secondary });
        let icon_pos = if collapsed { rect.center() } else { egui::pos2(rect.left() + 20.0, rect.center().y) };
        ui.painter().text(icon_pos, Align2::CENTER_CENTER, glyph, FontId::proportional(18.0), col);
        if !collapsed {
            let family = if current { theme::semibold() } else { egui::FontFamily::Proportional };
            ui.painter().text(
                egui::pos2(rect.left() + 38.0, rect.center().y),
                Align2::LEFT_CENTER,
                page.label(),
                FontId::new(theme::BODY, family),
                col,
            );
        }
        if badge > 0 {
            let text = badge.min(99).to_string();
            let galley = ui.painter().layout_no_wrap(text, FontId::new(11.0, theme::semibold()), c(p.on_accent));
            let w = (galley.size().x + 10.0).max(18.0);
            let b = if collapsed {
                Rect::from_center_size(rect.right_top() + Vec2::new(-8.0, 8.0), Vec2::new(w, 16.0))
            } else {
                Rect::from_center_size(egui::pos2(rect.right() - 8.0 - w / 2.0, rect.center().y), Vec2::new(w, 18.0))
            };
            ui.painter().rect_filled(b, CornerRadius::same(9), c(p.accent));
            ui.painter().galley(b.center() - galley.size() / 2.0, galley, Color32::PLACEHOLDER);
        }
    }
    let shortcut = Page::ALL.iter().position(|&x| x == page).map_or(0, |i| i + 1);
    let name = if badge > 0 { format!("{}, {badge} new", page.label()) } else { page.label().to_owned() };
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
    if current {
        ui.ctx().accesskit_node_builder(resp.id, |n| n.set_aria_current(AriaCurrent::Page));
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if collapsed {
        resp.on_hover_text(format!("{} (Ctrl+{shortcut})", page.label()))
    } else {
        resp.on_hover_text(format!("Ctrl+{shortcut}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geom(x: f32, y: f32, ppp: f32) -> WindowGeometry {
        WindowGeometry { x, y, w: 1320.0, h: 760.0, maximized: false, ppp }
    }

    #[test]
    fn interface_size_is_capped_by_what_the_screen_fits() {
        // 1080p at 100 % fits every size.
        assert_eq!(max_scale_for(Vec2::new(1920.0, 1032.0)), MAX_SCALE);
        // 1080p at 125 % (1536×826 points): 125 % fits, 150 % doesn't.
        let cap = max_scale_for(Vec2::new(1536.0, 825.6));
        assert!((1.25..1.5).contains(&cap), "{cap}");
        // 1366×768 laptop: 110 % fits.
        assert_eq!(max_scale_for(Vec2::new(1366.0, 728.0)), 1.1);
        // Tiny screens still allow the smallest size.
        assert_eq!(max_scale_for(Vec2::new(800.0, 560.0)), MIN_SCALE);

        assert_eq!(effective_scale(1.5, 1.26), 1.26);
        assert_eq!(effective_scale(1.1, 1.26), 1.1);
        assert_eq!(effective_scale(3.0, 9.0), MAX_SCALE);
        assert_eq!(effective_scale(0.5, 0.2), MIN_SCALE);
    }

    #[test]
    fn the_minimum_window_scales_with_the_interface_and_fits_the_screen() {
        for work in [Vec2::new(1920.0, 1032.0), Vec2::new(1536.0, 825.6), Vec2::new(1366.0, 728.0)] {
            let cap = max_scale_for(work);
            for chosen in [0.9, 1.0, 1.1, 1.25, 1.5] {
                let zoom = effective_scale(chosen, cap);
                let min = min_window_points(zoom, Some(work));
                // The pages always get their designed minimum...
                assert_eq!(min, MIN_WINDOW, "{work:?} at {chosen}");
                // ...and the window (frame included) still fits the screen.
                let px = min * zoom + WINDOW_FRAME;
                assert!(px.x <= work.x + 0.5 && px.y <= work.y + 0.5, "{work:?} at {chosen}: {px:?}");
            }
        }
        // A screen too small for even the smallest size: fit it anyway.
        let tiny = Vec2::new(800.0, 560.0);
        let min = min_window_points(MIN_SCALE, Some(tiny));
        assert!(min.x * MIN_SCALE + WINDOW_FRAME.x <= 800.5 && min.y * MIN_SCALE + WINDOW_FRAME.y <= 560.5);
        assert_eq!(min_window_points(1.5, None), MIN_WINDOW);
    }

    #[test]
    fn saved_windows_must_land_on_a_monitor() {
        let one = [(0, 0, 1920, 1040)];
        assert!(geometry_on_screen(&geom(100.0, 80.0, 1.0), &one));
        assert!(!geometry_on_screen(&geom(2500.0, 80.0, 1.0), &one), "monitor unplugged");
        assert!(!geometry_on_screen(&geom(100.0, 1100.0, 1.0), &one), "title bar below the screen");
        assert!(!geometry_on_screen(&geom(-1300.0, 80.0, 1.0), &one), "only a sliver visible");
        // A second monitor to the left (negative coordinates).
        let two = [(0, 0, 1920, 1040), (-2560, 0, 0, 1400)];
        assert!(geometry_on_screen(&geom(-2000.0, 100.0, 1.0), &two));
        // At 150 % the same logical position is further right in pixels.
        assert!(geometry_on_screen(&geom(1000.0, 80.0, 1.0), &one));
        assert!(!geometry_on_screen(&geom(1250.0, 80.0, 1.5), &one));
    }
}
