//! Board: the keyboard of clips (the hero), an inspector for the selected
//! key, and the clip list to bind from.

use std::collections::HashMap;
use std::time::Duration;

use eframe::egui;

use egui::accesskit::{AriaCurrent, Role};
use egui::{Align2, Color32, CornerRadius, FontId, Id, Key, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo};

use super::app::SoundboredApp;
use super::pickers::{self, ClipChoice, ClipPicker, spoken_key};
use super::shell::chord_keys;
use super::theme::{self, c, icon, pal};
use super::undo::UndoAction;
use super::widgets::{self, Button, Tone};
use crate::board::Board;
use crate::input::keys::{BOARD_UNITS, ROW_OFFSETS, Slot};
use crate::library::{Clip, ClipId, ClipSource, TagId};
use crate::palette::{self, Rgb, UNTAGGED};

const TIP_ID: &str = "board_how_to";

#[derive(Default)]
pub struct BoardState {
    pub selected: Option<Slot>,
    pub filter: String,
    pub tag_filter: Vec<TagId>,
    picker: ClipPicker,
}

/// What is being dragged.
#[derive(Clone, Debug)]
enum DragItem {
    Clip(ClipId),
    Slot(Slot),
}

fn source_label(s: &ClipSource) -> &'static str {
    match s {
        ClipSource::MyInstants => "MyInstants",
        ClipSource::VoiceChat => "Player clip",
        ClipSource::Local => "Imported file",
        ClipSource::YtDlp => "YouTube or link",
    }
}

impl SoundboredApp {
    /// The tag colour a clip shows (its primary tag, grey without one).
    pub(super) fn clip_color(&self, clip: &Clip) -> Rgb {
        self.library.primary_tag(clip).map(|t| Rgb::from_array(t.color)).unwrap_or(UNTAGGED)
    }

    /// Key labels each clip is on.
    pub(super) fn keys_by_clip(&self) -> HashMap<ClipId, Vec<Slot>> {
        let mut keys: HashMap<ClipId, Vec<Slot>> = HashMap::new();
        for (slot, id) in self.config.board.iter() {
            keys.entry(id.clone()).or_default().push(slot);
        }
        keys
    }

    fn key_names(&self, slots: &[Slot]) -> Vec<String> {
        slots.iter().map(|s| self.slot_labels[s.index()].clone()).collect()
    }

    /// Change bindings, then offer Undo.
    pub(super) fn rebind(&mut self, what: impl Into<String>, change: impl FnOnce(&mut Board)) {
        let before = self.config.board.clone();
        change(&mut self.config.board);
        if self.config.board != before {
            self.toast_undo(what, UndoAction::Bindings(Box::new(before)));
        }
    }

    fn put_on(&mut self, slot: Slot, id: ClipId) {
        let name = self.library.get(&id).map(|c| c.name.clone()).unwrap_or_default();
        let key = self.slot_labels[slot.index()].clone();
        self.rebind(format!("Put “{name}” on {key}"), |b| b.set(slot, Some(id)));
        self.board.selected = Some(slot);
    }

    fn unbind(&mut self, slot: Slot) {
        let Some(name) = self.config.board.get(slot).and_then(|id| self.library.get(id)).map(|c| c.name.clone()) else { return };
        let key = self.slot_labels[slot.index()].clone();
        self.rebind(format!("Unbound “{name}” from {key}"), |b| b.set(slot, None));
    }

    pub(super) fn board_tab(&mut self, ui: &mut Ui) {
        if self.board.selected.is_none() {
            self.board.selected = Some(Slot(1));
        }
        let p = pal(ui.ctx());
        egui::Panel::right("board_clips")
            .resizable(false)
            .exact_size(300.0)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(c(p.panel))
                    .stroke(Stroke::new(1.0, c(p.border_faint)))
                    .inner_margin(egui::Margin::symmetric(16, 4)),
            )
            .show(ui, |ui| self.board_clip_list(ui));
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(ui.available_width() - 20.0);
            let bound = self.config.board.iter().count();
            let mut preview = false;
            widgets::page_header(ui, "Board", Some(&format!("{bound} of 47 keys have a clip")), |ui| {
                preview = Button::new("Preview HUD").icon(icon::EYE).tooltip("Shows the HUD on screen for 3 seconds").show(ui).clicked();
            });
            if preview {
                self.core.preview_hud();
            }
            ui.add_space(12.0);
            self.board_tips(ui);
            self.keyboard_grid(ui);
            ui.add_space(14.0);
            self.inspector(ui);
        });
        let choices = self.clip_choices();
        let key = self.board.selected.map(|s| self.slot_labels[s.index()].clone()).unwrap_or_default();
        if let Some(id) = self.board.picker.show(ui.ctx(), &format!("Put a clip on {key}"), &choices)
            && let Some(slot) = self.board.selected
        {
            self.put_on(slot, id);
        }
    }

    pub(super) fn clip_choices(&self) -> Vec<ClipChoice> {
        let keys = self.keys_by_clip();
        self.library
            .search("", &[])
            .into_iter()
            .map(|c| ClipChoice {
                id: c.id.clone(),
                name: c.name.clone(),
                length: theme::fmt_duration(c.trimmed_ms()),
                keys: keys.get(&c.id).map(|s| self.key_names(s)).unwrap_or_default(),
                color: self.clip_color(c),
            })
            .collect()
    }

    fn board_tips(&mut self, ui: &mut Ui) {
        if self.config.ui.dismissed_tips.iter().any(|t| t == TIP_ID) {
            return;
        }
        let p = pal(ui.ctx());
        let trigger = chord_keys(&self.config.hotkeys.trigger);
        let mut hide = false;
        egui::Frame::new()
            .fill(c(p.card))
            .stroke(Stroke::new(1.0, c(p.border)))
            .corner_radius(theme::RADIUS_CARD)
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(widgets::strong("In game:", theme::SMALL));
                    widgets::chord(ui, &trigger);
                    ui.label(widgets::secondary(ui, "then a key to play it").size(theme::SMALL));
                    for (keys, what) in [(&["Enter"][..], "search"), (&["Tab"][..], "player clips"), (&["Backspace"][..], "stop all")] {
                        ui.label(RichText::new("·").color(c(p.decoration)));
                        widgets::chord(ui, &keys.iter().map(|k| (*k).to_owned()).collect::<Vec<_>>());
                        ui.label(widgets::secondary(ui, what).size(theme::SMALL));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        hide = Button::icon_only(icon::X, "Hide these tips").small().show(ui).clicked();
                    });
                });
            });
        ui.add_space(10.0);
        if hide {
            self.config.ui.dismissed_tips.push(TIP_ID.to_owned());
            if let Some(s) = self.board.selected {
                widgets::focus_next_frame(ui.ctx(), key_id(s));
            }
        }
    }

    fn keyboard_grid(&mut self, ui: &mut Ui) {
        let p = pal(ui.ctx());
        let width = ui.available_width().clamp(560.0, 1100.0);
        let gap = 4.0;
        let unit = (width + gap) / BOARD_UNITS;
        let cell = Vec2::new(unit - gap, 62.0);
        let (area, _) = ui.allocate_exact_size(Vec2::new(width, 4.0 * (cell.y + gap) - gap), Sense::hover());
        let flash = self.played.filter(|(_, t)| t.elapsed() < Duration::from_millis(600)).map(|(s, _)| s);
        let keys_of = self.keys_by_clip();
        let selected = self.board.selected;
        let mut dropped: Option<(Slot, DragItem)> = None;
        let mut new_selection = None;
        let mut action: Option<(Slot, Key)> = None;

        for slot in Slot::all() {
            let (row, col) = slot.row_col();
            let min = area.min + Vec2::new((ROW_OFFSETS[row] + col as f32) * unit, row as f32 * (cell.y + gap));
            let rect = Rect::from_min_size(min, cell);
            let is_sel = selected == Some(slot);
            // Only the selected key is a Tab stop; arrows move between keys.
            let sense = if is_sel { Sense::click_and_drag() } else { Sense::CLICK | Sense::DRAG };
            let mut resp = ui.interact(rect, key_id(slot), sense);
            widgets::claim_pending_focus(&resp);
            let clip = self.config.board.get(slot).and_then(|id| self.library.get(id)).cloned();
            if clip.is_some() {
                resp.dnd_set_drag_payload(DragItem::Slot(slot));
            }
            let hovering_drop = resp.dnd_hover_payload::<DragItem>().is_some();
            if let Some(pl) = resp.dnd_release_payload::<DragItem>() {
                dropped = Some((slot, (*pl).clone()));
            }
            if resp.clicked() {
                new_selection = Some(slot);
                // Clicking a key moves keyboard focus there too.
                ui.memory_mut(|m| m.request_focus(key_id(slot)));
            }
            if resp.double_clicked()
                && let Some(c) = &clip
            {
                self.preview_clip(&c.id);
            }
            if resp.has_focus() {
                pickers::capture_arrows(ui, key_id(slot));
                if let Some(k) = pickers::nav_key(ui) {
                    action = Some((slot, k));
                }
                for k in [Key::Enter, Key::Delete, Key::Space] {
                    if ui.input(|i| i.key_pressed(k)) {
                        action = Some((slot, k));
                    }
                }
            }
            let dup = clip.as_ref().and_then(|c| keys_of.get(&c.id)).filter(|k| k.len() > 1).cloned();

            // Paint.
            if ui.is_rect_visible(rect) {
                let color = clip.as_ref().map(|c| self.clip_color(c));
                let (fill, edge) = if flash == Some(slot) {
                    (p.page.mix(p.accent, 0.45), p.accent)
                } else if hovering_drop {
                    (p.page.mix(p.accent, 0.25), p.accent)
                } else if let Some(col) = color {
                    (palette::key_fill(p, col), palette::key_edge(p, col))
                } else {
                    (p.key_empty, p.border_strong)
                };
                let r = CornerRadius::same(8);
                ui.painter().rect(rect, r, c(fill), Stroke::new(1.0, c(edge)), StrokeKind::Inside);
                if resp.hovered() {
                    ui.painter().rect_filled(rect, r, Color32::from_white_alpha(10));
                }
                if is_sel {
                    ui.painter().rect_stroke(rect, r, Stroke::new(2.0, c(p.accent)), StrokeKind::Outside);
                }
                if let Some(d) = &dup {
                    let ring = rect.shrink(2.0);
                    let corners = [ring.left_top(), ring.right_top(), ring.right_bottom(), ring.left_bottom(), ring.left_top()];
                    ui.painter().extend(egui::Shape::dashed_line(&corners, Stroke::new(1.5, c(p.warn)), 5.0, 3.0));
                    let badge = ui.painter().layout_no_wrap(
                        format!("×{}", d.len()),
                        FontId::new(11.0, theme::semibold()),
                        Color32::from_rgb(0x1A, 0x14, 0x05),
                    );
                    let b = Rect::from_min_size(
                        egui::pos2(rect.right() - badge.size().x - 14.0, rect.top() + 5.0),
                        badge.size() + Vec2::new(8.0, 2.0),
                    );
                    ui.painter().rect_filled(b, CornerRadius::same(8), c(p.warn));
                    ui.painter().galley(b.min + Vec2::new(4.0, 1.0), badge, Color32::PLACEHOLDER);
                }
                let label = &self.slot_labels[slot.index()];
                let label_col = color.map_or(p.text_dim, palette::key_label);
                ui.painter().text(
                    rect.min + Vec2::new(6.0, 5.0),
                    Align2::LEFT_TOP,
                    label,
                    FontId::new(12.0, theme::semibold()),
                    c(label_col),
                );
                if let Some(cl) = &clip {
                    let error = self.load_errors.contains_key(&cl.id);
                    let mut job = egui::text::LayoutJob::simple(
                        cl.name.clone(),
                        FontId::proportional(12.0),
                        c(if error { p.bad_text } else { p.text }),
                        rect.width() - 10.0,
                    );
                    job.wrap.max_rows = 2;
                    job.wrap.overflow_character = Some('…');
                    let g = ui.painter().layout_job(job);
                    ui.painter().galley(rect.min + Vec2::new(6.0, 21.0), g, Color32::PLACEHOLDER);
                }
            }

            // Accessibility: "Q, emotional damage, Memes, also on X".
            let label = spoken_key(&self.slot_labels[slot.index()]);
            let spoken = match &clip {
                Some(cl) => {
                    let tag = self.library.primary_tag(cl).map(|t| format!(", {}", t.name)).unwrap_or_default();
                    let also = dup
                        .as_ref()
                        .map(|d| {
                            let others: Vec<String> =
                                d.iter().filter(|&&s| s != slot).map(|s| spoken_key(&self.slot_labels[s.index()])).collect();
                            format!(", also on {}", others.join(" and "))
                        })
                        .unwrap_or_default();
                    format!("{label}, {}{tag}{also}", cl.name)
                }
                None => format!("{label}, empty"),
            };
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &spoken));
            if is_sel {
                ui.ctx().accesskit_node_builder(resp.id, |n| n.set_aria_current(AriaCurrent::True));
            }
            if let Some(d) = &dup {
                let others = self.key_names(&d.iter().copied().filter(|&s| s != slot).collect::<Vec<_>>()).join(", ");
                resp = resp.on_hover_text(format!("Also on {others}"));
            }
            let _ = resp;
        }

        if let Some(s) = new_selection {
            self.board.selected = Some(s);
        }
        if let Some((slot, key)) = action {
            match key {
                Key::Enter => {
                    let rect = ui.ctx().read_response(key_id(slot)).map_or(Rect::NOTHING, |r| r.rect);
                    self.board.picker.open(rect, key_id(slot), ui.ctx().cumulative_frame_nr());
                }
                Key::Delete => self.unbind(slot),
                Key::Space => {
                    if let Some(id) = self.config.board.get(slot).cloned() {
                        self.preview_clip(&id);
                    }
                }
                k => {
                    let next = pickers::step_slot(slot, k);
                    self.board.selected = Some(next);
                    ui.memory_mut(|m| m.request_focus(key_id(next)));
                }
            }
        }
        if let Some((target, item)) = dropped {
            match item {
                DragItem::Clip(id) => self.put_on(target, id),
                DragItem::Slot(from) if from != target => {
                    let (a, b) = (self.config.board.get(from).cloned(), self.config.board.get(target).cloned());
                    let (fk, tk) = (self.slot_labels[from.index()].clone(), self.slot_labels[target.index()].clone());
                    let what = if b.is_some() { format!("Swapped {fk} and {tk}") } else { format!("Moved {fk} to {tk}") };
                    self.rebind(what, |board| {
                        board.set(target, a);
                        board.set(from, b);
                    });
                    self.board.selected = Some(target);
                }
                DragItem::Slot(_) => {}
            }
        }
    }

    fn inspector(&mut self, ui: &mut Ui) {
        let Some(slot) = self.board.selected else { return };
        let p = pal(ui.ctx());
        let key = self.slot_labels[slot.index()].clone();
        let clip = self.config.board.get(slot).and_then(|id| self.library.get(id)).cloned();
        let mut open_picker: Option<Rect> = None;
        let mut picker_from = None;
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width());
            match &clip {
                Some(cl) => {
                    ui.horizontal(|ui| {
                        widgets::keycap_large(ui, &key, &format!("Key {}", spoken_key(&key)));
                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            let h = ui.label(widgets::strong(&cl.name, theme::TITLE));
                            h.widget_info(|| WidgetInfo::labeled(Role::Heading, true, &cl.name));
                            ui.horizontal_wrapped(|ui| {
                                let tags: Vec<_> = cl.tags.iter().filter_map(|t| self.library.tag(*t)).collect();
                                for (i, t) in tags.iter().enumerate() {
                                    widgets::tag_chip(ui, &t.name, Rgb::from_array(t.color), i == 0 && tags.len() > 1);
                                }
                                ui.label(
                                    widgets::dim(ui, format!("{} · {}", theme::fmt_duration(cl.trimmed_ms()), source_label(&cl.source)))
                                        .size(theme::SMALL),
                                );
                                if self.is_loading(&cl.id) {
                                    ui.add(egui::Spinner::new());
                                }
                            });
                        });
                    });
                    ui.add_space(10.0);
                    ui.horizontal_wrapped(|ui| {
                        if Button::new("Play to voice chat").icon(icon::PLAY).primary().show(ui).clicked() {
                            self.core.play_slot(slot);
                        }
                        if Button::new("Preview")
                            .icon(icon::HEADPHONES)
                            .tooltip("Hear it in your headphones only (Space)")
                            .show(ui)
                            .clicked()
                        {
                            self.preview_clip(&cl.id);
                        }
                        if Button::new("Trim").icon(icon::SCISSORS).show(ui).clicked() {
                            self.open_trim(&cl.id);
                        }
                        let change = Button::new("Change clip…").icon(icon::ARROWS_LEFT_RIGHT).show(ui);
                        widgets::claim_pending_focus(&change);
                        ui.ctx().accesskit_node_builder(change.id, |n| n.set_has_popup(egui::accesskit::HasPopup::Dialog));
                        if change.clicked() {
                            open_picker = Some(change.rect);
                            picker_from = Some(change.id);
                        }
                        if Button::new("Unbind").icon(icon::X).danger().tooltip("Unbind (Delete)").show(ui).clicked() {
                            self.unbind(slot);
                            widgets::focus_next_frame(ui.ctx(), key_id(slot));
                        }
                    });
                    let others: Vec<Slot> = self.config.board.slots_for(&cl.id).into_iter().filter(|&s| s != slot).collect();
                    if !others.is_empty() {
                        ui.add_space(8.0);
                        let names = self.key_names(&others).join(", ");
                        let keep = widgets::callout(
                            ui,
                            Tone::Warn,
                            &format!("This clip is also on {names}."),
                            Some(&format!("Keep it only on {key}")),
                        );
                        if keep {
                            let name = cl.name.clone();
                            self.rebind(format!("“{name}” is now only on {key}"), |b| {
                                for s in &others {
                                    b.set(*s, None);
                                }
                            });
                            widgets::focus_next_frame(ui.ctx(), key_id(slot));
                        }
                    }
                    if let Some(e) = self.load_errors.get(&cl.id) {
                        widgets::callout(ui, Tone::Bad, &format!("Couldn't load this clip: {e}"), None);
                    }
                }
                None => {
                    ui.horizontal(|ui| {
                        widgets::keycap_large(ui, &key, &format!("Key {}", spoken_key(&key)));
                        let h = ui.label(RichText::new("This key is empty.").size(15.0).color(c(p.text_secondary)));
                        h.widget_info(|| WidgetInfo::labeled(Role::Heading, true, "This key is empty."));
                        let choose = Button::new("Choose a clip…").icon(icon::PLUS).primary().show(ui);
                        widgets::claim_pending_focus(&choose);
                        if choose.clicked() {
                            open_picker = Some(choose.rect);
                            picker_from = Some(choose.id);
                        }
                        ui.label(widgets::dim(ui, "or click one in the list, or drag it onto any key").size(theme::SMALL));
                    });
                }
            }
        });
        if let (Some(rect), Some(from)) = (open_picker, picker_from) {
            self.board.picker.open(rect, from, ui.ctx().cumulative_frame_nr());
        }
    }

    fn board_clip_list(&mut self, ui: &mut Ui) {
        let p = pal(ui.ctx());
        ui.add_space(16.0);
        let total = self.library.clips.len();
        let hits: Vec<Clip> = self.library.search(&self.board.filter, &self.board.tag_filter).into_iter().cloned().collect();
        ui.horizontal(|ui| {
            widgets::section_heading(ui, "Your clips");
            let count = if hits.len() == total { format!("{total} clips") } else { format!("{} of {total} clips", hits.len()) };
            ui.label(widgets::dim(ui, &count).size(theme::SMALL));
            widgets::live_region(ui, "board_clip_count", &count, false);
        });
        if self.library.clips.is_empty() {
            if widgets::empty_state(
                ui,
                icon::MUSIC_NOTES,
                "No clips yet",
                "Find meme sounds, grab audio from a link, or drop files onto this window.",
                Some("Find sounds"),
            ) {
                self.go(crate::config::Page::Discover);
            }
            return;
        }
        let focus = self.take_search_focus();
        let w = ui.available_width();
        let r = widgets::search_field(ui, &mut self.board.filter, "Filter  (Ctrl+F)", "Filter clips", w);
        if focus {
            r.request_focus();
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
            let tags = self.library.tags.clone();
            for t in tags {
                let n = self.library.tag_count(t.id);
                if n == 0 {
                    continue;
                }
                let on = self.board.tag_filter.contains(&t.id);
                let chip =
                    widgets::filter_chip(ui, &format!("{} {n}", t.name), Rgb::from_array(t.color), on, &format!("{}, {n} clips", t.name));
                if chip.clicked() {
                    if on {
                        self.board.tag_filter.retain(|x| *x != t.id);
                    } else {
                        self.board.tag_filter.push(t.id);
                    }
                }
            }
        });
        let key = self.board.selected.map(|s| self.slot_labels[s.index()].clone()).unwrap_or_default();
        ui.label(RichText::new(format!("Click a clip to put it on {key}, or drag it onto any key")).color(c(p.link)).size(theme::SMALL));
        ui.add_space(2.0);
        let keys_of = self.keys_by_clip();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for cl in &hits {
                let keys = keys_of.get(&cl.id).map(|s| self.key_names(s)).unwrap_or_default();
                let mut bind = false;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if Button::icon_only(icon::PLAY, format!("Preview “{}” on headphones", cl.name)).small().show(ui).clicked() {
                        self.preview_clip(&cl.id);
                    }
                    let choice = ClipChoice {
                        id: cl.id.clone(),
                        name: cl.name.clone(),
                        length: theme::fmt_duration(cl.trimmed_ms()),
                        keys: keys.clone(),
                        color: self.clip_color(cl),
                    };
                    let row = clip_list_row(ui, &choice, &key);
                    row.dnd_set_drag_payload(DragItem::Clip(cl.id.clone()));
                    bind = row.clicked();
                });
                if bind && let Some(slot) = self.board.selected {
                    self.put_on(slot, cl.id.clone());
                }
            }
        });
    }
}

fn key_id(slot: Slot) -> Id {
    Id::unique(("board_key", slot.0))
}

/// A clip in the Board's list: click binds it to the selected key, drag
/// drops it on any key.
fn clip_list_row(ui: &mut Ui, choice: &ClipChoice, target_key: &str) -> egui::Response {
    let p = pal(ui.ctx());
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 30.0), Sense::click_and_drag());
    if ui.is_rect_visible(rect) {
        if resp.hovered() {
            ui.painter().rect_filled(rect, CornerRadius::same(5), c(p.card));
        }
        ui.painter().circle_filled(egui::pos2(rect.left() + 8.0, rect.center().y), 4.0, c(choice.color));
        let mut x = rect.right() - 4.0;
        if !choice.keys.is_empty() {
            let dup = choice.keys.len() > 1;
            let g = ui.painter().layout_no_wrap(
                choice.keys.join(" "),
                FontId::new(11.5, theme::semibold()),
                c(if dup { p.warn } else { p.text_secondary }),
            );
            let b = Rect::from_min_size(egui::pos2(x - g.size().x - 10.0, rect.center().y - 9.0), Vec2::new(g.size().x + 10.0, 18.0));
            ui.painter().rect_filled(b, CornerRadius::same(4), c(if dup { p.panel.mix(p.warn, 0.16) } else { p.raised }));
            ui.painter().galley(b.min + Vec2::new(5.0, (18.0 - g.size().y) / 2.0), g, Color32::PLACEHOLDER);
            x = b.left() - 8.0;
        }
        let len = ui.painter().layout_no_wrap(choice.length.clone(), FontId::proportional(theme::CAPTION), c(p.text_dim));
        x -= len.size().x;
        ui.painter().galley(egui::pos2(x, rect.center().y - len.size().y / 2.0), len, Color32::PLACEHOLDER);
        let mut job = egui::text::LayoutJob::simple_singleline(choice.name.clone(), FontId::proportional(13.5), c(p.text));
        job.wrap.max_width = (x - rect.left() - 28.0).max(40.0);
        job.wrap.max_rows = 1;
        job.wrap.overflow_character = Some('…');
        let g = ui.painter().layout_job(job);
        ui.painter().galley(egui::pos2(rect.left() + 18.0, rect.center().y - g.size().y / 2.0), g, Color32::PLACEHOLDER);
    }
    let on = if choice.keys.is_empty() {
        String::new()
    } else {
        format!(", on {}", choice.keys.iter().map(|k| spoken_key(k)).collect::<Vec<_>>().join(" and "))
    };
    let spoken = format!("{}, {}{on}. Put on {}", choice.name, choice.length, spoken_key(target_key));
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &spoken));
    resp.on_hover_text("Click to put it on the selected key, or drag it onto any key")
}
