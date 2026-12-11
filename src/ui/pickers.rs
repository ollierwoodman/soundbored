//! Shared pickers: the searchable clip picker (Board → Change clip…) and the
//! mini key picker (Library, Discover and Player clips → "Put on a key…").
//! Both are popovers: focus moves in when they open, Esc or a click outside
//! closes them, and focus goes back to the button that opened them.

use eframe::egui;

use egui::accesskit::Role;
use egui::{Align2, Color32, CornerRadius, FontId, Id, Key, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2, WidgetInfo};

use super::theme::{self, c, icon, pal};
use super::widgets::{self, Button};
use crate::input::keys::{ROW_OFFSETS, SLOT_ROWS, Slot};
use crate::palette::Rgb;

/// A spoken name for a key label ("[" → "Left bracket").
pub fn spoken_key(label: &str) -> String {
    match label {
        "`" => "Backtick",
        "-" => "Minus",
        "=" => "Equals",
        "[" => "Left bracket",
        "]" => "Right bracket",
        "\\" => "Backslash",
        ";" => "Semicolon",
        "'" => "Apostrophe",
        "," => "Comma",
        "." => "Period",
        "/" => "Slash",
        other => return other.to_owned(),
    }
    .to_owned()
}

/// The slot at (row, col) on the board grid.
pub fn slot_at(row: usize, col: usize) -> Slot {
    let before: usize = SLOT_ROWS[..row].iter().map(|r| r.len()).sum();
    Slot((before + col) as u8)
}

/// The key reached from `slot` with an arrow / Home / End key, by visual
/// column (rows are staggered like a real keyboard).
pub fn step_slot(slot: Slot, key: Key) -> Slot {
    let (row, col) = slot.row_col();
    let len = SLOT_ROWS[row].len();
    let to_row = |r2: usize| {
        let x = ROW_OFFSETS[row] + col as f32;
        let c2 = (x - ROW_OFFSETS[r2]).round().clamp(0.0, (SLOT_ROWS[r2].len() - 1) as f32) as usize;
        slot_at(r2, c2)
    };
    match key {
        Key::ArrowLeft => slot_at(row, col.saturating_sub(1)),
        Key::ArrowRight => slot_at(row, (col + 1).min(len - 1)),
        Key::Home => slot_at(row, 0),
        Key::End => slot_at(row, len - 1),
        Key::ArrowUp if row > 0 => to_row(row - 1),
        Key::ArrowDown if row + 1 < SLOT_ROWS.len() => to_row(row + 1),
        _ => slot,
    }
}

/// Give arrow keys to the focused widget instead of egui's focus movement.
pub fn capture_arrows(ui: &egui::Ui, id: Id) {
    ui.memory_mut(|m| {
        m.set_focus_lock_filter(id, egui::EventFilter { tab: false, horizontal_arrows: true, vertical_arrows: true, escape: false })
    });
}

/// An arrow / Home / End key pressed this frame, if any.
pub fn nav_key(ui: &egui::Ui) -> Option<Key> {
    ui.input(|i| {
        [Key::ArrowLeft, Key::ArrowRight, Key::ArrowUp, Key::ArrowDown, Key::Home, Key::End].into_iter().find(|k| i.key_pressed(*k))
    })
}

/// Shared popover frame.
fn popover_frame(p: &theme::Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(c(p.popover))
        .stroke(Stroke::new(1.0, c(p.border_strong)))
        .corner_radius(theme::RADIUS_CARD)
        .inner_margin(10)
        .shadow(egui::Shadow { offset: [0, 12], blur: 32, spread: 0, color: Color32::from_black_alpha(115) })
}

/// Where a popover goes: under the button, opening leftwards when the
/// button is in the right half of the window (so it stays on screen).
fn place(ctx: &egui::Context, (left, right): (Pos2, Pos2), gap: f32) -> (Pos2, Align2) {
    if left.x > ctx.content_rect().center().x {
        (right + Vec2::new(0.0, gap), Align2::RIGHT_TOP)
    } else {
        (left + Vec2::new(0.0, gap), Align2::LEFT_TOP)
    }
}

/// Did a click land outside `rect` this frame (and not on the frame it opened)?
fn clicked_outside(ctx: &egui::Context, rect: Rect, opened_now: bool) -> bool {
    !opened_now && ctx.input(|i| i.pointer.any_click() && i.pointer.interact_pos().is_some_and(|p| !rect.contains(p)))
}

// ----- clip picker ---------------------------------------------------------------

/// One row in the clip picker.
pub struct ClipChoice {
    pub id: String,
    pub name: String,
    pub length: String,
    /// Key labels it's already on.
    pub keys: Vec<String>,
    pub color: Rgb,
}

#[derive(Default)]
pub struct ClipPicker {
    pub open: bool,
    pub query: String,
    /// Bottom corners (left, right) of the button that opened it.
    anchor: (Pos2, Pos2),
    return_to: Option<Id>,
    opened_at: u64,
}

impl ClipPicker {
    pub fn open(&mut self, anchor: Rect, from: Id, frame: u64) {
        *self = ClipPicker {
            open: true,
            anchor: (anchor.left_bottom(), anchor.right_bottom()),
            return_to: Some(from),
            opened_at: frame,
            ..Default::default()
        };
    }

    fn close(&mut self, ctx: &egui::Context) {
        self.open = false;
        if let Some(id) = self.return_to.take() {
            widgets::focus_next_frame(ctx, id);
        }
    }

    /// Draw it (if open). Returns the clip picked.
    pub fn show(&mut self, ctx: &egui::Context, title: &str, choices: &[ClipChoice]) -> Option<String> {
        if !self.open {
            return None;
        }
        let p = pal(ctx);
        let frame_now = ctx.cumulative_frame_nr();
        let first = frame_now <= self.opened_at + 1;
        let mut picked = None;
        let mut close = false;
        let area = egui::Area::new(Id::unique("clip_picker"))
            .order(egui::Order::Foreground)
            .fixed_pos(place(ctx, self.anchor, 6.0).0)
            .pivot(place(ctx, self.anchor, 6.0).1)
            .show(ctx, |ui| {
                popover_frame(p).show(ui, |ui| {
                    ui.set_width(380.0);
                    ui.horizontal(|ui| {
                        let h = ui.label(widgets::strong(title, theme::SMALL));
                        h.widget_info(|| WidgetInfo::labeled(Role::Heading, true, title));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            close |= Button::icon_only(icon::X, "Close").small().tooltip("Close (Esc)").show(ui).clicked();
                        });
                    });
                    let search = widgets::search_field(ui, &mut self.query, "Search by name or #tag", "Search clips", 360.0);
                    if first {
                        search.request_focus();
                    }
                    let q = self.query.trim().to_lowercase();
                    let shown: Vec<&ClipChoice> = choices.iter().filter(|c| q.is_empty() || c.name.to_lowercase().contains(&q)).collect();
                    widgets::live_region(ui, "clip_picker_count", &format!("{} clips", shown.len()), false);
                    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        for choice in shown {
                            if clip_row(ui, choice, ui.available_width()).clicked() {
                                picked = Some(choice.id.clone());
                            }
                        }
                    });
                    // Enter picks the first match.
                    // (Not on the first frame: that Enter may be the one that opened it.)
                    if !first
                        && search.has_focus()
                        && ui.input(|i| i.key_pressed(Key::Enter))
                        && let Some(first) = choices.iter().find(|c| q.is_empty() || c.name.to_lowercase().contains(&q))
                    {
                        picked = Some(first.id.clone());
                    }
                })
            });
        let rect = area.response.rect;
        if picked.is_some() || close || ctx.input(|i| i.key_pressed(Key::Escape)) || clicked_outside(ctx, rect, first) {
            self.close(ctx);
        }
        picked
    }
}

fn clip_row(ui: &mut egui::Ui, choice: &ClipChoice, width: f32) -> egui::Response {
    let p = pal(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 32.0), Sense::click());
    if ui.is_rect_visible(rect) {
        if resp.hovered() || resp.has_focus() {
            ui.painter().rect_filled(rect, CornerRadius::same(6), c(p.hover));
        }
        ui.painter().circle_filled(egui::pos2(rect.left() + 12.0, rect.center().y), 4.0, c(choice.color));
        let keys = choice.keys.join(" ");
        let right = ui.painter().layout_no_wrap(
            keys.clone(),
            FontId::new(11.5, theme::semibold()),
            c(if choice.keys.len() > 1 { p.warn } else { p.text_secondary }),
        );
        let len = ui.painter().layout_no_wrap(choice.length.clone(), FontId::proportional(theme::CAPTION), c(p.text_dim));
        let mut x = rect.right() - 8.0;
        if !keys.is_empty() {
            x -= right.size().x;
            ui.painter().galley(egui::pos2(x, rect.center().y - right.size().y / 2.0), right, Color32::PLACEHOLDER);
            x -= 10.0;
        }
        x -= len.size().x;
        ui.painter().galley(egui::pos2(x, rect.center().y - len.size().y / 2.0), len, Color32::PLACEHOLDER);
        let name_w = x - (rect.left() + 24.0) - 10.0;
        let mut job = egui::text::LayoutJob::simple_singleline(choice.name.clone(), FontId::proportional(theme::SMALL), c(p.text));
        job.wrap.max_width = name_w.max(40.0);
        job.wrap.max_rows = 1;
        job.wrap.overflow_character = Some('…');
        let g = ui.painter().layout_job(job);
        ui.painter().galley(egui::pos2(rect.left() + 24.0, rect.center().y - g.size().y / 2.0), g, Color32::PLACEHOLDER);
    }
    let on = if choice.keys.is_empty() {
        String::new()
    } else {
        format!(", on {}", choice.keys.iter().map(|k| spoken_key(k)).collect::<Vec<_>>().join(" and "))
    };
    let spoken = format!("{}, {}{on}", choice.name, choice.length);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &spoken));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

// ----- small menu ------------------------------------------------------------------

/// A small list of actions under a button (a disclosure, not an ARIA menu:
/// plain buttons, Tab between them, Esc or a click outside closes it).
#[derive(Default)]
pub struct MenuPopover {
    /// What it's open for (e.g. a result's URL).
    pub open_for: Option<String>,
    anchor: (Pos2, Pos2),
    return_to: Option<Id>,
    opened_at: u64,
}

impl MenuPopover {
    pub fn open(&mut self, key: String, anchor: Rect, from: Id, frame: u64) {
        *self = MenuPopover {
            open_for: Some(key),
            anchor: (anchor.left_bottom(), anchor.right_bottom()),
            return_to: Some(from),
            opened_at: frame,
        };
    }

    pub fn is_open_for(&self, key: &str) -> bool {
        self.open_for.as_deref() == Some(key)
    }

    /// Draw it (if open). Returns the index of the item chosen.
    pub fn show(&mut self, ctx: &egui::Context, label: &str, items: &[(&'static str, &str)]) -> Option<usize> {
        self.open_for.as_ref()?;
        let p = pal(ctx);
        let first = ctx.cumulative_frame_nr() <= self.opened_at + 1;
        let mut chosen = None;
        let area = egui::Area::new(Id::unique("menu_popover"))
            .order(egui::Order::Foreground)
            .fixed_pos(place(ctx, self.anchor, 4.0).0)
            .pivot(place(ctx, self.anchor, 4.0).1)
            .show(ctx, |ui| {
                popover_frame(p).inner_margin(6).show(ui, |ui| {
                    ui.set_min_width(180.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (i, (glyph, text)) in items.iter().enumerate() {
                        let b = Button::new(*text).icon(glyph).ghost().fill_width().show(ui);
                        if first && i == 0 {
                            b.request_focus();
                        }
                        if b.clicked() {
                            chosen = Some(i);
                        }
                    }
                })
            });
        ctx.accesskit_node_builder(area.response.id, |n| {
            n.set_role(Role::Group);
            n.set_label(label.to_owned());
        });
        let rect = area.response.rect;
        if chosen.is_some() || ctx.input(|i| i.key_pressed(Key::Escape)) || clicked_outside(ctx, rect, first) {
            self.open_for = None;
            if chosen.is_none()
                && let Some(id) = self.return_to.take()
            {
                widgets::focus_next_frame(ctx, id);
            }
        }
        chosen
    }
}

// ----- key picker ------------------------------------------------------------------

#[derive(Default)]
pub struct KeyPicker {
    pub open: bool,
    /// Bottom corners (left, right) of the button that opened it.
    anchor: (Pos2, Pos2),
    focus: Option<Slot>,
    return_to: Option<Id>,
    opened_at: u64,
}

impl KeyPicker {
    pub fn open(&mut self, anchor: Rect, from: Id, frame: u64, start: Option<Slot>) {
        *self = KeyPicker {
            open: true,
            anchor: (anchor.left_bottom(), anchor.right_bottom()),
            return_to: Some(from),
            opened_at: frame,
            focus: start,
        };
    }

    pub fn close(&mut self, ctx: &egui::Context) {
        self.open = false;
        if let Some(id) = self.return_to.take() {
            widgets::focus_next_frame(ctx, id);
        }
    }

    /// Draw it (if open). `taken(slot)` names the clip already on a key.
    /// Returns the key picked.
    pub fn show(&mut self, ctx: &egui::Context, title: &str, labels: &[String], taken: impl Fn(Slot) -> Option<String>) -> Option<Slot> {
        if !self.open {
            return None;
        }
        let p = pal(ctx);
        let first = ctx.cumulative_frame_nr() <= self.opened_at + 1;
        let start = self.focus.unwrap_or_else(|| (0..47).map(|i| Slot(i as u8)).find(|s| taken(*s).is_none()).unwrap_or(Slot(13)));
        let mut picked = None;
        let mut close = false;
        let area = egui::Area::new(Id::unique("key_picker"))
            .order(egui::Order::Foreground)
            .fixed_pos(place(ctx, self.anchor, 6.0).0)
            .pivot(place(ctx, self.anchor, 6.0).1)
            .show(ctx, |ui| {
                popover_frame(p).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let h = ui.label(widgets::strong(title, theme::SMALL));
                        h.widget_info(|| WidgetInfo::labeled(Role::Heading, true, title));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            close |= Button::icon_only(icon::X, "Close").small().tooltip("Close (Esc)").show(ui).clicked();
                        });
                    });
                    ui.label(widgets::secondary(ui, "Keys with a dot already have a clip.").size(theme::CAPTION));
                    ui.add_space(4.0);
                    let unit = 29.0;
                    let size = Vec2::new(unit * crate::input::keys::BOARD_UNITS, unit * 4.0);
                    let (area_rect, _) = ui.allocate_exact_size(size, Sense::hover());
                    for slot in (0..47).map(|i| Slot(i as u8)) {
                        let (row, col) = slot.row_col();
                        let min = area_rect.min + Vec2::new((ROW_OFFSETS[row] + col as f32) * unit, row as f32 * unit);
                        let rect = Rect::from_min_size(min, Vec2::splat(unit - 3.0));
                        let is_focus = slot == start;
                        let sense = if is_focus { Sense::click() } else { Sense::CLICK };
                        let id = Id::unique(("key_picker_key", slot.0));
                        let resp = ui.interact(rect, id, sense);
                        if first && is_focus {
                            resp.request_focus();
                        }
                        let owner = taken(slot);
                        let label = &labels[slot.index()];
                        let fill = if resp.hovered() || resp.has_focus() {
                            c(p.hover)
                        } else if owner.is_some() {
                            c(p.raised)
                        } else {
                            c(p.key_empty)
                        };
                        let stroke = if resp.has_focus() { Stroke::new(1.5, c(p.accent)) } else { Stroke::new(1.0, c(p.border_strong)) };
                        ui.painter().rect(rect, CornerRadius::same(5), fill, stroke, StrokeKind::Inside);
                        ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, FontId::new(11.5, theme::semibold()), c(p.text));
                        if owner.is_some() {
                            ui.painter().circle_filled(rect.right_top() + Vec2::new(-5.0, 5.0), 2.0, c(p.text));
                        }
                        let spoken = match &owner {
                            Some(name) => format!("{}, replaces “{name}”", spoken_key(label)),
                            None => format!("{}, free", spoken_key(label)),
                        };
                        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &spoken));
                        let resp = resp.on_hover_text(match &owner {
                            Some(name) => format!("Replaces “{name}”"),
                            None => "Free".to_owned(),
                        });
                        if resp.has_focus() {
                            capture_arrows(ui, id);
                            if let Some(k) = nav_key(ui) {
                                let next = step_slot(slot, k);
                                self.focus = Some(next);
                                ui.memory_mut(|m| m.request_focus(Id::unique(("key_picker_key", next.0))));
                            }
                        }
                        if resp.clicked() {
                            picked = Some(slot);
                        }
                    }
                    if self.focus.is_none() {
                        self.focus = Some(start);
                    }
                })
            });
        let rect = area.response.rect;
        if picked.is_some() || close || ctx.input(|i| i.key_pressed(Key::Escape)) || clicked_outside(ctx, rect, first) {
            self.close(ctx);
        }
        picked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_move_by_visual_column() {
        // `1` is slot 1 (row 0, col 1); Q is slot 13 (row 1, col 0).
        assert_eq!(step_slot(Slot(1), Key::ArrowRight), Slot(2));
        assert_eq!(step_slot(Slot(1), Key::ArrowDown), Slot(13), "1 sits above Q");
        assert_eq!(step_slot(Slot(13), Key::ArrowUp), Slot(2), "Q is offset 1.5 keys: closest above is 2");
        assert_eq!(step_slot(Slot(0), Key::ArrowLeft), Slot(0), "stops at the edge");
        assert_eq!(step_slot(Slot(13), Key::End), slot_at(1, SLOT_ROWS[1].len() - 1));
        assert_eq!(step_slot(slot_at(3, 0), Key::ArrowDown), slot_at(3, 0), "bottom row stays");
    }

    #[test]
    fn punctuation_keys_have_spoken_names() {
        assert_eq!(spoken_key("["), "Left bracket");
        assert_eq!(spoken_key("Q"), "Q");
    }
}
