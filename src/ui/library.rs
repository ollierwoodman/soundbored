//! Library: every clip in a sortable, filterable table, with multi-select,
//! bulk actions and a detail panel (rename, volume, tags, keys, transcript).

use std::collections::{HashMap, HashSet};

use eframe::egui;

use egui::accesskit::Role;
use egui::{Align2, Color32, CornerRadius, FontId, Id, Key, Modifiers, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo};

use super::app::SoundboredApp;
use super::pickers::{self, KeyPicker, spoken_key};
use super::tags::{TagEdit, tag_picker};
use super::theme::{self, c, icon, pal};
use super::undo::UndoAction;
use super::widgets::{self, Button, Tone};
use crate::library::{Clip, ClipId, ClipSource, SUPPORTED_EXTENSIONS, TagId, unix_now};
use crate::palette::Rgb;

const ROW_H: f32 = 40.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SourceFilter {
    #[default]
    All,
    Meme,
    Links,
    Imported,
    PlayerClips,
}

impl SourceFilter {
    fn matches(self, s: ClipSource) -> bool {
        match self {
            SourceFilter::All => true,
            SourceFilter::Meme => s == ClipSource::MyInstants,
            SourceFilter::Links => s == ClipSource::YtDlp,
            SourceFilter::Imported => s == ClipSource::Local,
            SourceFilter::PlayerClips => s == ClipSource::VoiceChat,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Newest,
    Name,
    Length,
}

impl Sort {
    fn label(self) -> &'static str {
        match self {
            Sort::Newest => "Newest first",
            Sort::Name => "Name (A–Z)",
            Sort::Length => "Shortest first",
        }
    }
}

#[derive(Default)]
pub struct LibraryState {
    pub filter: String,
    pub tag_filter: Vec<TagId>,
    pub source: SourceFilter,
    pub sort: Sort,
    /// Ticked rows (bulk actions).
    pub selected: Vec<ClipId>,
    /// The row with keyboard focus; its clip is shown in the detail panel.
    pub current: Option<ClipId>,
    anchor: Option<ClipId>,
    /// Name being edited in the detail panel.
    pub name_edit: Option<(ClipId, String)>,
    focus_name: bool,
    pub picker_new_tag: String,
    key_picker: KeyPicker,
    /// Waveform peaks per clip (from the decoded audio).
    peaks: HashMap<ClipId, Vec<f32>>,
    /// The Tags… manager.
    pub tags_open: bool,
    pub new_tag: String,
    pub tag_rename: Option<(TagId, String)>,
    pub confirm_delete_tag: Option<TagId>,
    pub tag_error: Option<String>,
}

/// "3 min ago", "yesterday", "12 Mar".
pub fn ago(unix: u64) -> String {
    let now = unix_now();
    let s = now.saturating_sub(unix);
    match s {
        0..60 => "just now".into(),
        60..3_600 => format!("{} min ago", s / 60),
        3_600..86_400 => format!("{} h ago", s / 3_600),
        86_400..172_800 => "yesterday".into(),
        _ => format!("{} days ago", s / 86_400),
    }
}

fn source_name(s: ClipSource) -> &'static str {
    match s {
        ClipSource::MyInstants => "MyInstants",
        ClipSource::YtDlp => "YouTube or link",
        ClipSource::Local => "Imported",
        ClipSource::VoiceChat => "Player clip",
    }
}

fn row_id(id: &str) -> Id {
    Id::unique(("library_row", id))
}

impl SoundboredApp {
    /// The clips shown, filtered and sorted.
    fn library_rows(&self) -> Vec<Clip> {
        let mut rows: Vec<Clip> = self
            .library
            .search(&self.lib.filter, &self.lib.tag_filter)
            .into_iter()
            .filter(|c| self.lib.source.matches(c.source))
            .cloned()
            .collect();
        match self.lib.sort {
            Sort::Newest => {}
            Sort::Name => rows.sort_by_key(|c| c.name.to_lowercase()),
            Sort::Length => rows.sort_by_key(Clip::trimmed_ms),
        }
        rows
    }

    pub(super) fn library_tab(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let p = pal(&ctx);
        let rows = self.library_rows();
        if self.lib.current.as_ref().is_none_or(|id| self.library.get(id).is_none()) {
            self.lib.current = rows.first().map(|c| c.id.clone());
        }
        self.lib.selected.retain(|id| self.library.get(id).is_some());

        // Detail panel on the right.
        if !self.library.clips.is_empty() {
            egui::Panel::right("library_detail")
                .resizable(false)
                .exact_size(330.0)
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(c(p.panel))
                        .stroke(Stroke::new(1.0, c(p.border_faint)))
                        .inner_margin(egui::Margin::symmetric(16, 16)),
                )
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.clip_detail(ui));
                });
        }

        let total = self.library.clips.len();
        let mut import = false;
        widgets::page_header(ui, "Library", Some(&format!("{total} clips")), |ui| {
            if Button::new("Tags…").icon(icon::TAG).tooltip("Create, rename, recolour or delete tags").show(ui).clicked() {
                self.lib.tags_open = true;
            }
            import = Button::new("Import files…").icon(icon::FOLDER_OPEN).show(ui).clicked();
        });
        if import
            && let Some(files) =
                rfd::FileDialog::new().set_title("Import audio clips").add_filter("Audio", SUPPORTED_EXTENSIONS).pick_files()
        {
            self.import_files(files);
        }
        ui.add_space(10.0);
        if total == 0 {
            if widgets::empty_state(
                ui,
                icon::MUSIC_NOTES,
                "Your library is empty",
                "Find meme sounds, grab audio from a link, or drop audio files onto this window.",
                Some("Find sounds"),
            ) {
                self.go(crate::config::Page::Discover);
            }
            self.tags_window(&ctx);
            return;
        }

        // Toolbar: search, source, sort (wraps when narrow).
        ui.horizontal_wrapped(|ui| {
            let focus = self.take_search_focus();
            let r = widgets::search_field(ui, &mut self.lib.filter, "Search your clips  (Ctrl+F)", "Search your clips", 260.0);
            if focus {
                r.request_focus();
            }
            widgets::segmented(
                ui,
                &mut self.lib.source,
                &[
                    (SourceFilter::All, "All"),
                    (SourceFilter::Meme, "Meme sites"),
                    (SourceFilter::Links, "Links"),
                    (SourceFilter::Imported, "Imported"),
                    (SourceFilter::PlayerClips, "Player clips"),
                ],
                "Source",
            );
            super::settings::named_combo(
                ui,
                "library_sort",
                self.lib.sort.label(),
                130.0,
                &format!("Sort: {}", self.lib.sort.label()),
                |ui| {
                    for s in [Sort::Newest, Sort::Name, Sort::Length] {
                        ui.selectable_value(&mut self.lib.sort, s, s.label());
                    }
                },
            );
        });
        // Tag filter chips.
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
            let tags = self.library.tags.clone();
            for t in tags {
                let n = self.library.tag_count(t.id);
                let on = self.lib.tag_filter.contains(&t.id);
                if widgets::filter_chip(ui, &format!("{} {n}", t.name), Rgb::from_array(t.color), on, &format!("{}, {n} clips", t.name))
                    .clicked()
                {
                    if on {
                        self.lib.tag_filter.retain(|x| *x != t.id);
                    } else {
                        self.lib.tag_filter.push(t.id);
                    }
                }
            }
        });
        let shown = if rows.len() == total { format!("{total} clips") } else { format!("{} of {total} clips shown", rows.len()) };
        widgets::live_region(ui, "library_count", &shown, false);
        ui.add_space(6.0);
        if self.lib.selected.len() > 1 {
            self.bulk_bar(ui);
            ui.add_space(6.0);
        }
        if rows.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| ui.label(widgets::secondary(ui, "No clips match.")));
        } else {
            self.library_table(ui, &rows);
        }
        self.tags_window(&ctx);
        // The detail panel's key picker.
        if let Some(id) = self.lib.current.clone() {
            let name = self.library.get(&id).map(|c| c.name.clone()).unwrap_or_default();
            let owner = |s: crate::input::keys::Slot| {
                self.config.board.get(s).filter(|o| **o != id).and_then(|o| self.library.get(o)).map(|c| c.name.clone())
            };
            let labels = self.slot_labels.clone();
            if let Some(slot) = self.lib.key_picker.show(&ctx, &format!("Put “{name}” on a key"), &labels, owner) {
                let key = self.slot_labels[slot.index()].clone();
                self.rebind(format!("Put “{name}” on {key}"), |b| b.set(slot, Some(id.clone())));
            }
        }
    }

    fn bulk_bar(&mut self, ui: &mut Ui) {
        let p = pal(ui.ctx());
        let n = self.lib.selected.len();
        let mut delete = false;
        let mut unbind = false;
        let mut clear = false;
        let mut add_tag: Option<TagId> = None;
        egui::Frame::new()
            .fill(c(p.page.mix(p.accent, 0.10)))
            .stroke(Stroke::new(1.0, c(p.page.mix(p.accent, 0.4))))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(widgets::strong(format!("{n} selected"), theme::SMALL));
                    widgets::live_region(ui, "library_selected", &format!("{n} clips selected"), false);
                    ui.menu_button(RichText::new(format!("{}  Add tag", icon::TAG)), |ui| {
                        for t in &self.library.tags {
                            if ui.button(&t.name).clicked() {
                                add_tag = Some(t.id);
                                ui.close();
                            }
                        }
                    });
                    unbind = Button::new("Unbind from keys").small().show(ui).clicked();
                    delete = Button::new("Delete").icon(icon::TRASH).danger().small().show(ui).clicked();
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        clear = Button::new("Clear selection").ghost().small().show(ui).clicked();
                    });
                });
            });
        let selected = self.lib.selected.clone();
        if let Some(tag) = add_tag {
            for id in &selected {
                self.library.set_clip_tag(id, tag, true);
            }
            let name = self.library.tag(tag).map(|t| t.name.clone()).unwrap_or_default();
            self.toast(format!("Tagged {n} clips “{name}”"));
        }
        if unbind {
            self.rebind(format!("Unbound {n} clips"), |b| {
                for id in &selected {
                    b.unbind_clip(id);
                }
            });
        }
        if delete {
            self.lib.selected.clear();
            self.delete_clips(&selected);
        }
        if clear {
            self.lib.selected.clear();
        }
    }

    fn library_table(&mut self, ui: &mut Ui, rows: &[Clip]) {
        let p = pal(ui.ctx());
        let keys_of = self.keys_by_clip();
        let cols = Columns::new(ui.available_width() - 16.0);
        // Header.
        let (head, _) = ui.allocate_exact_size(Vec2::new(cols.width, 28.0), Sense::hover());
        let header = |ui: &mut Ui, x: f32, w: f32, label: &str, sort: Option<Sort>, current: Sort| -> bool {
            let rect = Rect::from_min_size(egui::pos2(head.left() + x, head.top()), Vec2::new(w, head.height()));
            let active = sort == Some(current);
            let text = if active { format!("{label} {}", icon::CARET_DOWN) } else { label.to_owned() };
            let col = c(if active { p.text } else { p.text_dim });
            ui.painter().text(
                rect.left_center() + Vec2::new(4.0, 0.0),
                Align2::LEFT_CENTER,
                text,
                FontId::new(theme::CAPTION, theme::semibold()),
                col,
            );
            let Some(_) = sort else { return false };
            let r = ui.interact(rect, Id::unique(("library_head", label)), Sense::click());
            let spoken = if active { format!("{label}, sorted") } else { format!("Sort by {label}") };
            r.widget_info(|| WidgetInfo::labeled(Role::ColumnHeader, true, &spoken));
            r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
        };
        let current = self.lib.sort;
        if header(ui, cols.name, cols.name_w, "Name", Some(Sort::Name), current) {
            self.lib.sort = Sort::Name;
        }
        header(ui, cols.keys, cols.keys_w, "Keys", None, current);
        if header(ui, cols.len, cols.len_w, "Length", Some(Sort::Length), current) {
            self.lib.sort = Sort::Length;
        }
        if cols.source_w > 0.0 {
            header(ui, cols.source, cols.source_w, "Source", None, current);
        }
        if cols.added_w > 0.0 && header(ui, cols.added, cols.added_w, "Added", Some(Sort::Newest), current) {
            self.lib.sort = Sort::Newest;
        }
        ui.painter().hline(head.x_range(), head.bottom(), Stroke::new(1.0, c(p.border)));

        let mut clicked: Option<(usize, Modifiers)> = None;
        let mut toggled: Option<ClipId> = None;
        let mut preview: Option<ClipId> = None;
        let mut nav: Option<(usize, Key, Modifiers)> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("library_rows").show_rows(ui, ROW_H, rows.len(), |ui, range| {
            for i in range {
                let clip = &rows[i];
                let (rect, _) = ui.allocate_exact_size(Vec2::new(cols.width, ROW_H), Sense::hover());
                let is_current = self.lib.current.as_deref() == Some(clip.id.as_str());
                let ticked = self.lib.selected.contains(&clip.id);
                // Only the current row is a Tab stop; arrows move between rows.
                let sense = if is_current { Sense::click() } else { Sense::CLICK };
                let main_rect = Rect::from_min_max(egui::pos2(rect.left() + cols.name, rect.top()), rect.max);
                let row = ui.interact(main_rect, row_id(&clip.id), sense);
                widgets::claim_pending_focus(&row);
                if row.clicked() {
                    clicked = Some((i, ui.input(|inp| inp.modifiers)));
                    ui.memory_mut(|m| m.request_focus(row_id(&clip.id)));
                }
                if row.double_clicked() {
                    preview = Some(clip.id.clone());
                }
                if row.has_focus() {
                    pickers::capture_arrows(ui, row_id(&clip.id));
                    let mods = ui.input(|inp| inp.modifiers);
                    for k in [Key::ArrowUp, Key::ArrowDown, Key::Home, Key::End, Key::Space, Key::F2, Key::Delete, Key::A] {
                        if ui.input(|inp| inp.key_pressed(k)) {
                            nav = Some((i, k, mods));
                        }
                    }
                }
                // Paint the row.
                if ui.is_rect_visible(rect) {
                    let bg = if is_current {
                        Some(p.page.mix(p.accent, 0.12))
                    } else if ticked {
                        Some(p.page.mix(p.accent, 0.07))
                    } else if row.hovered() {
                        Some(p.card)
                    } else {
                        None
                    };
                    if let Some(bg) = bg {
                        ui.painter().rect_filled(rect, CornerRadius::same(6), c(bg));
                    }
                    if is_current {
                        ui.painter().rect_filled(
                            Rect::from_min_size(rect.min, Vec2::new(3.0, rect.height())),
                            CornerRadius::same(2),
                            c(p.accent),
                        );
                    }
                    let mid = rect.center().y;
                    // Name + tag chips.
                    let color = self.clip_color(clip);
                    ui.painter().circle_filled(egui::pos2(rect.left() + cols.name + 6.0, mid), 4.0, c(color));
                    let mut job = egui::text::LayoutJob::simple_singleline(clip.name.clone(), FontId::proportional(13.5), c(p.text));
                    job.wrap.max_width = cols.name_w - 24.0;
                    job.wrap.max_rows = 1;
                    job.wrap.overflow_character = Some('…');
                    let g = ui.painter().layout_job(job);
                    let name_w = g.size().x;
                    ui.painter().galley(egui::pos2(rect.left() + cols.name + 16.0, mid - g.size().y / 2.0), g, Color32::PLACEHOLDER);
                    let mut x = rect.left() + cols.name + 22.0 + name_w;
                    for t in clip.tags.iter().filter_map(|t| self.library.tag(*t)) {
                        let tc = Rgb::from_array(t.color);
                        let tg = ui.painter().layout_no_wrap(t.name.clone(), FontId::proportional(11.0), c(crate::palette::tag_text(tc)));
                        let w = tg.size().x + 12.0;
                        if x + w > rect.left() + cols.name + cols.name_w - 4.0 {
                            break;
                        }
                        let chip = Rect::from_min_size(egui::pos2(x, mid - 9.0), Vec2::new(w, 18.0));
                        ui.painter().rect(
                            chip,
                            CornerRadius::same(9),
                            c(p.page.mix(tc, 0.18)),
                            Stroke::new(1.0, c(p.page.mix(tc, 0.5))),
                            StrokeKind::Inside,
                        );
                        ui.painter().galley(chip.center() - tg.size() / 2.0, tg, Color32::PLACEHOLDER);
                        x += w + 4.0;
                    }
                    // Keys, length, source, added.
                    let keys = keys_of
                        .get(&clip.id)
                        .map(|s| s.iter().map(|k| self.slot_labels[k.index()].clone()).collect::<Vec<_>>().join(" "))
                        .unwrap_or_default();
                    let dup = keys_of.get(&clip.id).is_some_and(|k| k.len() > 1);
                    let cell = |ui: &Ui, x: f32, text: &str, col: Rgb| {
                        ui.painter().text(
                            egui::pos2(rect.left() + x + 4.0, mid),
                            Align2::LEFT_CENTER,
                            text,
                            FontId::proportional(theme::SMALL),
                            c(col),
                        );
                    };
                    cell(
                        ui,
                        cols.keys,
                        if keys.is_empty() { "—" } else { &keys },
                        if dup {
                            p.warn
                        } else if keys.is_empty() {
                            p.text_dim
                        } else {
                            p.text_secondary
                        },
                    );
                    cell(ui, cols.len, &theme::fmt_duration(clip.trimmed_ms()), p.text_dim);
                    if cols.source_w > 0.0 {
                        cell(ui, cols.source, source_name(clip.source), p.text_dim);
                    }
                    if cols.added_w > 0.0 {
                        cell(ui, cols.added, &ago(clip.added_unix), p.text_dim);
                    }
                }
                // Accessible row name: the whole row in one sentence.
                let tags: Vec<String> = clip.tags.iter().filter_map(|t| self.library.tag(*t)).map(|t| t.name.clone()).collect();
                let keys_spoken = keys_of
                    .get(&clip.id)
                    .map(|s| format!("on {}", s.iter().map(|k| spoken_key(&self.slot_labels[k.index()])).collect::<Vec<_>>().join(" and ")))
                    .unwrap_or_else(|| "not on a key".into());
                let spoken = format!(
                    "{}{}, {keys_spoken}, {}, {}, added {}",
                    clip.name,
                    if tags.is_empty() { String::new() } else { format!(", {}", tags.join(", ")) },
                    theme::fmt_duration(clip.trimmed_ms()),
                    source_name(clip.source),
                    ago(clip.added_unix)
                );
                row.widget_info(|| {
                    let mut info = WidgetInfo::labeled(Role::Row, true, &spoken);
                    info.selected = Some(ticked);
                    info
                });
                // Checkbox and preview, drawn over the left of the row.
                let check_rect = Rect::from_center_size(egui::pos2(rect.left() + cols.check + 12.0, rect.center().y), Vec2::splat(24.0));
                let check = ui.interact(check_rect, Id::unique(("library_check", &clip.id)), Sense::click());
                let box_rect = Rect::from_center_size(check_rect.center(), Vec2::splat(16.0));
                ui.painter().rect(
                    box_rect,
                    CornerRadius::same(4),
                    c(if ticked { p.accent } else { p.sidebar }),
                    Stroke::new(1.0, c(if ticked { p.accent } else { p.control_edge })),
                    StrokeKind::Inside,
                );
                if ticked {
                    ui.painter().text(box_rect.center(), Align2::CENTER_CENTER, icon::CHECK, FontId::proportional(12.0), c(p.on_accent));
                }
                let check_name = format!("Select “{}”", clip.name);
                check.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, ticked, &check_name));
                if check.clicked() {
                    toggled = Some(clip.id.clone());
                }
                let play_rect = Rect::from_center_size(egui::pos2(rect.left() + cols.play + 14.0, rect.center().y), Vec2::new(28.0, 26.0));
                let play = ui.put(play_rect, |ui: &mut Ui| {
                    Button::icon_only(icon::PLAY, format!("Preview “{}” on headphones", clip.name)).small().show(ui)
                });
                if play.clicked() {
                    preview = Some(clip.id.clone());
                }
            }
        });

        if let Some(id) = toggled {
            if let Some(i) = self.lib.selected.iter().position(|x| *x == id) {
                self.lib.selected.remove(i);
            } else {
                self.lib.selected.push(id);
            }
        }
        if let Some((i, mods)) = clicked {
            let id = rows[i].id.clone();
            if mods.command {
                if let Some(j) = self.lib.selected.iter().position(|x| *x == id) {
                    self.lib.selected.remove(j);
                } else {
                    self.lib.selected.push(id.clone());
                }
            } else if mods.shift {
                self.select_range(rows, &id);
            } else {
                self.lib.selected.clear();
                self.lib.anchor = Some(id.clone());
            }
            self.lib.current = Some(id);
        }
        if let Some(id) = preview {
            self.preview_clip(&id);
        }
        if let Some((i, key, mods)) = nav {
            let id = rows[i].id.clone();
            match key {
                Key::Space => self.preview_clip(&id),
                Key::F2 => self.lib.focus_name = true,
                Key::Delete => {
                    let ids = if self.lib.selected.is_empty() { vec![id.clone()] } else { self.lib.selected.clone() };
                    self.lib.selected.clear();
                    // Focus moves to the next row (or the previous at the end).
                    let next = rows
                        .iter()
                        .skip(i + 1)
                        .find(|c| !ids.contains(&c.id))
                        .or_else(|| rows[..i].iter().rev().find(|c| !ids.contains(&c.id)));
                    if let Some(n) = next {
                        self.lib.current = Some(n.id.clone());
                        widgets::focus_next_frame(ui.ctx(), row_id(&n.id));
                    }
                    self.delete_clips(&ids);
                }
                Key::A if mods.command => self.lib.selected = rows.iter().map(|c| c.id.clone()).collect(),
                Key::A => {}
                k => {
                    let j = match k {
                        Key::ArrowUp => i.saturating_sub(1),
                        Key::ArrowDown => (i + 1).min(rows.len() - 1),
                        Key::Home => 0,
                        _ => rows.len() - 1,
                    };
                    let next = rows[j].id.clone();
                    if mods.shift {
                        self.select_range(rows, &next);
                    } else {
                        self.lib.anchor = Some(next.clone());
                    }
                    self.lib.current = Some(next.clone());
                    ui.memory_mut(|m| m.request_focus(row_id(&next)));
                }
            }
        }
    }

    /// Select everything between the anchor row and `to`.
    fn select_range(&mut self, rows: &[Clip], to: &str) {
        let anchor = self.lib.anchor.clone().or_else(|| self.lib.current.clone()).unwrap_or_else(|| to.to_owned());
        let a = rows.iter().position(|c| c.id == anchor).unwrap_or(0);
        let b = rows.iter().position(|c| c.id == to).unwrap_or(a);
        let (lo, hi) = (a.min(b), a.max(b));
        let mut set: HashSet<ClipId> = self.lib.selected.iter().cloned().collect();
        for c in &rows[lo..=hi] {
            if set.insert(c.id.clone()) {
                self.lib.selected.push(c.id.clone());
            }
        }
    }

    fn waveform_peaks(&mut self, clip: &Clip) -> Option<Vec<f32>> {
        if let Some(p) = self.lib.peaks.get(&clip.id) {
            return Some(p.clone());
        }
        let Some((_, pcm)) = self.cache.get(&clip.id) else {
            if !self.is_loading(&clip.id) {
                self.request_load(clip);
            }
            return None;
        };
        let samples = pcm.samples();
        let buckets = 120;
        let per = (samples.len() / buckets).max(2);
        let peaks: Vec<f32> = samples.chunks(per).map(|ch| ch.iter().fold(0f32, |m, v| m.max(v.abs())).min(1.0)).collect();
        self.lib.peaks.insert(clip.id.clone(), peaks.clone());
        Some(peaks)
    }

    fn clip_detail(&mut self, ui: &mut Ui) {
        let p = pal(ui.ctx());
        let Some(id) = self.lib.current.clone() else {
            ui.label(widgets::secondary(ui, "Select a clip to see its details."));
            return;
        };
        let Some(clip) = self.library.get(&id).cloned() else { return };
        let h = ui.label(RichText::new("Clip details").family(theme::semibold()).size(theme::SMALL).color(c(p.text_secondary)));
        h.widget_info(|| WidgetInfo::labeled(Role::Heading, true, "Clip details"));
        ui.add_space(4.0);

        // Name (F2 / click to edit).
        let editing = self.lib.name_edit.as_ref().is_some_and(|(e, _)| *e == id);
        if !editing {
            self.lib.name_edit = Some((id.clone(), clip.name.clone()));
        }
        let mut commit = false;
        if let Some((_, text)) = self.lib.name_edit.as_mut() {
            let r =
                ui.add(egui::TextEdit::singleline(text).font(FontId::new(theme::TITLE, theme::semibold())).desired_width(f32::INFINITY));
            widgets::name(ui, &r, "Clip name");
            if std::mem::take(&mut self.lib.focus_name) {
                r.request_focus();
            }
            commit = r.lost_focus();
        }
        if commit && let Some((eid, text)) = self.lib.name_edit.take() {
            let name = crate::library::clean_name(&text);
            if let Some(cl) = self.library.get_mut(&eid)
                && !name.is_empty()
                && cl.name != name
            {
                cl.name = name;
            }
        }
        ui.label(
            widgets::dim(
                ui,
                format!("{} · {} · added {}", theme::fmt_duration(clip.trimmed_ms()), source_name(clip.source), ago(clip.added_unix)),
            )
            .size(theme::SMALL),
        );
        ui.add_space(8.0);

        // Waveform.
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 56.0), Sense::hover());
        ui.painter().rect_filled(rect, CornerRadius::same(6), c(p.sidebar));
        if let Some(peaks) = self.waveform_peaks(&clip) {
            let n = peaks.len().max(1);
            for (i, v) in peaks.iter().enumerate() {
                let x = rect.left() + 4.0 + (rect.width() - 8.0) * (i as f32 + 0.5) / n as f32;
                let h = (rect.height() * 0.45 * v).max(0.75);
                ui.painter()
                    .line_segment([egui::pos2(x, rect.center().y - h), egui::pos2(x, rect.center().y + h)], Stroke::new(1.5, c(p.accent)));
            }
        }
        ui.horizontal(|ui| {
            if Button::new("Preview").icon(icon::HEADPHONES).small().show(ui).clicked() {
                self.preview_clip(&id);
            }
            if Button::new("Trim").icon(icon::SCISSORS).small().show(ui).clicked() {
                self.open_trim(&id);
            }
        });
        ui.add_space(8.0);

        // Volume.
        if let Some(cl) = self.library.get_mut(&id) {
            ui.label(widgets::secondary(ui, "Volume").size(theme::SMALL));
            let r = ui.add(egui::Slider::new(&mut cl.gain_db, -24.0..=12.0).step_by(0.5).custom_formatter(|v, _| format!("{v:+.1} dB")));
            let spoken = format!("{:+.1} decibels", cl.gain_db);
            ui.ctx().accesskit_node_builder(r.id, |n| {
                n.set_label("Volume".to_owned());
                n.set_value(spoken);
            });
        }
        ui.add_space(10.0);

        // Tags.
        ui.label(widgets::secondary(ui, "Tags").size(theme::SMALL));
        let mut edit: Option<TagEdit> = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
            let tags: Vec<_> = clip.tags.iter().filter_map(|t| self.library.tag(*t).cloned()).collect();
            for (i, t) in tags.iter().enumerate() {
                widgets::tag_chip(ui, &t.name, Rgb::from_array(t.color), i == 0 && tags.len() > 1);
                if Button::icon_only(icon::X, format!("Remove tag {}", t.name)).small().show(ui).clicked() {
                    edit = Some(TagEdit::Set { clip: id.clone(), tag: t.id, on: false });
                }
            }
            let mut new_tag = std::mem::take(&mut self.lib.picker_new_tag);
            ui.menu_button(RichText::new(format!("{} Edit tags", icon::PLUS)).size(theme::CAPTION), |ui| {
                if let Some(e) = tag_picker(ui, &self.library, &clip, &mut new_tag) {
                    edit = Some(e);
                }
            });
            self.lib.picker_new_tag = new_tag;
        });
        if let Some(e) = edit {
            let before = clip.tags.clone();
            self.apply_tag_edit(e);
            if self.library.get(&id).is_some_and(|c| c.tags != before) {
                self.toast_undo(format!("Changed the tags on “{}”", clip.name), UndoAction::Tags { clip: id.clone(), tags: before });
            }
        }
        ui.add_space(10.0);

        // Keys.
        ui.label(widgets::secondary(ui, "Keys").size(theme::SMALL));
        let slots = self.config.board.slots_for(&id);
        let mut unbind = None;
        let mut open_picker = None;
        ui.horizontal_wrapped(|ui| {
            for s in &slots {
                let label = self.slot_labels[s.index()].clone();
                widgets::keycap(ui, &label);
                if Button::icon_only(icon::X, format!("Unbind from {}", spoken_key(&label))).small().show(ui).clicked() {
                    unbind = Some(*s);
                }
            }
            if slots.is_empty() {
                ui.label(widgets::dim(ui, "Not on a key").size(theme::SMALL));
            }
            let b = Button::new("Put on a key…").icon(icon::KEYBOARD).small().show(ui);
            widgets::claim_pending_focus(&b);
            ui.ctx().accesskit_node_builder(b.id, |n| n.set_has_popup(egui::accesskit::HasPopup::Dialog));
            if b.clicked() {
                open_picker = Some((b.rect, b.id));
            }
        });
        if let Some(s) = unbind {
            let key = self.slot_labels[s.index()].clone();
            self.rebind(format!("Unbound “{}” from {key}", clip.name), |b| b.set(s, None));
        }
        if let Some((rect, from)) = open_picker {
            self.lib.key_picker.open(rect, from, ui.ctx().cumulative_frame_nr(), slots.first().copied());
        }

        if let Some(t) = &clip.transcript {
            ui.add_space(10.0);
            ui.label(widgets::secondary(ui, "What was said").size(theme::SMALL));
            ui.add(egui::Label::new(RichText::new(format!("“{t}”")).italics().color(c(p.text))).wrap());
        }
        if let Some(url) = &clip.source_url {
            ui.add_space(10.0);
            ui.hyperlink_to(format!("{} Source", icon::ARROW_SQUARE_OUT), url);
        }
        if self.load_errors.contains_key(&id) {
            widgets::callout(ui, Tone::Bad, "This clip's audio can't be decoded.", None);
        }
        ui.add_space(16.0);
        if Button::new("Delete clip").icon(icon::TRASH).danger().show(ui).clicked() {
            let rows = self.library_rows();
            if let Some(i) = rows.iter().position(|c| c.id == id)
                && let Some(n) = rows.get(i + 1).or_else(|| i.checked_sub(1).and_then(|j| rows.get(j)))
            {
                self.lib.current = Some(n.id.clone());
            }
            self.delete_clip(&id);
        }
    }
}

/// Column positions in the table.
struct Columns {
    width: f32,
    check: f32,
    play: f32,
    name: f32,
    name_w: f32,
    keys: f32,
    keys_w: f32,
    len: f32,
    len_w: f32,
    source: f32,
    source_w: f32,
    added: f32,
    added_w: f32,
}

impl Columns {
    fn new(width: f32) -> Columns {
        // Narrow windows drop Added, then Source (the row's name still says both).
        let source_w = if width >= 640.0 { 110.0 } else { 0.0 };
        let added_w = if width >= 740.0 { 96.0 } else { 0.0 };
        let (keys_w, len_w) = (80.0, 64.0);
        let name = 64.0;
        let name_w = (width - name - keys_w - len_w - source_w - added_w).max(140.0);
        let keys = name + name_w;
        let len = keys + keys_w;
        let source = len + len_w;
        let added = source + source_w;
        Columns { width, check: 2.0, play: 30.0, name, name_w, keys, keys_w, len, len_w, source, source_w, added, added_w }
    }
}

pub(super) fn open_folder(path: &std::path::Path) {
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(path).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_filter_matches_each_source() {
        assert!(SourceFilter::All.matches(ClipSource::Local));
        assert!(SourceFilter::Meme.matches(ClipSource::MyInstants) && !SourceFilter::Meme.matches(ClipSource::Local));
        assert!(SourceFilter::PlayerClips.matches(ClipSource::VoiceChat));
        assert!(SourceFilter::Links.matches(ClipSource::YtDlp));
    }

    #[test]
    fn ages_read_naturally() {
        let now = unix_now();
        assert_eq!(ago(now), "just now");
        assert_eq!(ago(now - 180), "3 min ago");
        assert_eq!(ago(now - 7_200), "2 h ago");
        assert_eq!(ago(now - 90_000), "yesterday");
        assert_eq!(ago(now - 5 * 86_400), "5 days ago");
    }
}
