//! Tag widgets: coloured chips, the filter bar, the per-clip tag picker and
//! the Tags… manager window.

use eframe::egui;

use egui::{Color32, Response, RichText, Stroke, Ui};

use super::app::SoundboredApp;
use super::theme;
use crate::library::{Clip, ClipId, DEFAULT_TAG_COLOR, Library, TAG_PALETTE, Tag, TagId};

pub fn tag_color(tag: &Tag) -> Color32 {
    let [r, g, b] = tag.color;
    Color32::from_rgb(r, g, b)
}

/// Black or white, whichever reads better on `fill`.
fn text_on(fill: Color32) -> Color32 {
    let l = 0.299 * fill.r() as f32 + 0.587 * fill.g() as f32 + 0.114 * fill.b() as f32;
    if l > 150.0 { Color32::from_rgb(0x14, 0x15, 0x19) } else { Color32::WHITE }
}

/// A rounded, coloured tag label. `active` chips are filled; inactive ones
/// are outlined.
pub fn tag_chip(ui: &mut Ui, text: &str, color: Color32, active: bool) -> Response {
    let (fill, fg) = if active { (color, text_on(color)) } else { (color.gamma_multiply(0.18), color) };
    ui.add(
        egui::Button::new(RichText::new(text).small().color(fg))
            .fill(fill)
            .stroke(Stroke::new(1.0, color.gamma_multiply(if active { 1.0 } else { 0.6 })))
            .corner_radius(9.0)
            .min_size(egui::vec2(0.0, 18.0)),
    )
}

/// Grey (the default) plus the suggested colours; returns the one clicked.
fn color_swatches(ui: &mut Ui, current: [u8; 3]) -> Option<[u8; 3]> {
    let mut picked = None;
    ui.label(RichText::new("Colour").small().color(theme::TEXT_DIM));
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for c in std::iter::once(DEFAULT_TAG_COLOR).chain(TAG_PALETTE) {
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::click());
            let [r, g, b] = c;
            ui.painter().rect_filled(rect, 4.0, Color32::from_rgb(r, g, b));
            if c == current {
                ui.painter().rect_stroke(rect.expand(1.5), 5.0, Stroke::new(2.0, Color32::WHITE), egui::StrokeKind::Middle);
            }
            let resp = if c == DEFAULT_TAG_COLOR { resp.on_hover_text("Grey (no colour)") } else { resp };
            if resp.clicked() {
                picked = Some(c);
            }
        }
    });
    picked
}

/// A change requested from the per-clip tag picker or chips.
pub enum TagEdit {
    Set {
        clip: ClipId,
        tag: TagId,
        on: bool,
    },
    CreateAndAdd {
        clip: ClipId,
        name: String,
    },
    /// Move a tag to this position on the clip (0 = primary).
    Move {
        clip: ClipId,
        tag: TagId,
        to: usize,
    },
}

const PRIMARY_HINT: &str = "The first tag is the primary one: it colours this clip's key on the HUD.";

/// Contents of the 🏷 menu for one clip: its tags in order (reorder or
/// remove), then the other tags to add, then a new-tag box.
pub fn tag_picker(ui: &mut Ui, library: &Library, clip: &Clip, new_name: &mut String) -> Option<TagEdit> {
    let mut edit = None;
    ui.set_min_width(220.0);
    let mine = library.clip_tags(clip);
    if !mine.is_empty() {
        ui.label(RichText::new("On this clip").small().strong());
        let last = mine.len() - 1;
        for (i, tag) in mine.iter().enumerate() {
            ui.horizontal(|ui| {
                let star = if i == 0 { "★" } else { "  " };
                ui.label(RichText::new(star).color(tag_color(tag))).on_hover_text(if i == 0 { PRIMARY_HINT } else { "" });
                ui.label(RichText::new(&tag.name).color(tag_color(tag)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("✕").on_hover_text("Remove from this clip").clicked() {
                        edit = Some(TagEdit::Set { clip: clip.id.clone(), tag: tag.id, on: false });
                    }
                    if ui.add_enabled(i < last, egui::Button::new("▼").small()).on_hover_text("Move down").clicked() {
                        edit = Some(TagEdit::Move { clip: clip.id.clone(), tag: tag.id, to: i + 1 });
                    }
                    if ui.add_enabled(i > 0, egui::Button::new("▲").small()).on_hover_text("Move up").clicked() {
                        edit = Some(TagEdit::Move { clip: clip.id.clone(), tag: tag.id, to: i - 1 });
                    }
                });
            });
        }
        ui.label(RichText::new(PRIMARY_HINT).small().color(theme::TEXT_DIM));
        ui.separator();
    }
    let others: Vec<&Tag> = library.tags.iter().filter(|t| !clip.tags.contains(&t.id)).collect();
    if library.tags.is_empty() {
        ui.label(RichText::new("No tags yet — create one below.").small().color(theme::TEXT_DIM));
    } else if !others.is_empty() {
        ui.label(RichText::new("Add").small().strong());
    }
    for tag in others {
        let mut on = false;
        if ui.checkbox(&mut on, RichText::new(&tag.name).color(tag_color(tag))).changed() {
            edit = Some(TagEdit::Set { clip: clip.id.clone(), tag: tag.id, on: true });
        }
    }
    ui.separator();
    ui.horizontal(|ui| {
        let resp = ui.add(egui::TextEdit::singleline(new_name).hint_text("New tag").desired_width(120.0));
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if (ui.button("Add").clicked() || enter) && !new_name.trim().is_empty() {
            edit = Some(TagEdit::CreateAndAdd { clip: clip.id.clone(), name: std::mem::take(new_name) });
        }
    });
    edit
}

impl SoundboredApp {
    pub(super) fn apply_tag_edit(&mut self, edit: TagEdit) {
        match edit {
            TagEdit::Set { clip, tag, on } => self.library.set_clip_tag(&clip, tag, on),
            TagEdit::CreateAndAdd { clip, name } => match self.library.ensure_tag(&name) {
                Some(tag) => self.library.set_clip_tag(&clip, tag, true),
                None => self.toast_err("Tag names can't be empty."),
            },
            TagEdit::Move { clip, tag, to } => self.library.move_clip_tag(&clip, tag, to),
        }
    }

    /// The Tags… window: create, rename, recolour and delete tags.
    pub(super) fn tags_window(&mut self, ctx: &egui::Context) {
        if !self.lib.tags_open {
            return;
        }
        let mut open = true;
        let p = theme::pal(ctx);
        let modal = egui::Modal::new(egui::Id::unique("tags_dialog"))
            .frame(
                egui::Frame::new()
                    .fill(theme::c(p.popover))
                    .stroke(Stroke::new(1.0, theme::c(p.border_strong)))
                    .corner_radius(theme::RADIUS_DIALOG)
                    .inner_margin(20),
            )
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.horizontal(|ui| {
                    let h = ui.label(super::widgets::strong("Tags", theme::TITLE));
                    h.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Heading, true, "Tags"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if super::widgets::Button::icon_only(theme::icon::X, "Close").small().show(ui).clicked() {
                            open = false;
                        }
                    });
                });
                ui.label(super::widgets::secondary(ui, "A clip's first tag colours its key on the Board and the HUD."));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let resp = ui.add(egui::TextEdit::singleline(&mut self.lib.new_tag).hint_text("New tag name").desired_width(240.0));
                    super::widgets::name(ui, &resp, "New tag name");
                    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if super::widgets::Button::new("Create").icon(theme::icon::PLUS).show(ui).clicked() || enter {
                        match self.library.create_tag(&self.lib.new_tag) {
                            Ok(_) => self.lib.new_tag.clear(),
                            Err(e) => self.lib.tag_error = Some(format!("{e:#}")),
                        }
                    }
                });
                if let Some(e) = &self.lib.tag_error {
                    ui.colored_label(theme::BAD, e);
                }
                ui.separator();
                if self.library.tags.is_empty() {
                    ui.label(RichText::new("No tags yet.").color(theme::TEXT_DIM));
                }
                let tags = self.library.tags.clone();
                for tag in tags {
                    ui.horizontal(|ui| {
                        let mut color = tag.color;
                        let mut changed = egui::color_picker::color_edit_button_srgb(ui, &mut color)
                            .on_hover_text("Tag colour: keys whose clip has this as its first tag use it on the HUD")
                            .changed();
                        ui.menu_button(theme::icon::CARET_DOWN, |ui| {
                            if let Some(c) = color_swatches(ui, color) {
                                color = c;
                                changed = true;
                                ui.close();
                            }
                        })
                        .response
                        .on_hover_text("Pick a colour");
                        if changed && let Some(t) = self.library.tags.iter_mut().find(|t| t.id == tag.id) {
                            t.color = color;
                        }
                        let renaming = self.lib.tag_rename.as_ref().is_some_and(|(id, _)| *id == tag.id);
                        if renaming {
                            let (_, text) = self.lib.tag_rename.as_mut().unwrap();
                            let resp = ui.add(egui::TextEdit::singleline(text).desired_width(150.0));
                            resp.request_focus();
                            if resp.lost_focus() {
                                let (_, text) = self.lib.tag_rename.take().unwrap();
                                match self.library.rename_tag(tag.id, &text) {
                                    Ok(()) => {
                                        self.lib.tag_error = None;
                                        if self.config.player_clips.save_tag.eq_ignore_ascii_case(&tag.name) {
                                            self.config.player_clips.save_tag = text.trim().trim_start_matches('#').to_string();
                                        }
                                    }
                                    Err(e) => self.lib.tag_error = Some(format!("{e:#}")),
                                }
                            }
                        } else if tag_chip(ui, &tag.name, tag_color(&tag), true).on_hover_text("Click to rename").clicked() {
                            self.lib.tag_rename = Some((tag.id, tag.name.clone()));
                        }
                        let count = self.library.tag_count(tag.id);
                        ui.label(
                            RichText::new(format!("{count} clip{}", if count == 1 { "" } else { "s" })).small().color(theme::TEXT_DIM),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if self.lib.confirm_delete_tag == Some(tag.id) {
                                if ui.button(RichText::new("Delete").color(theme::BAD)).clicked() {
                                    self.library.delete_tag(tag.id);
                                    self.lib.confirm_delete_tag = None;
                                }
                                if ui.button("Keep").clicked() {
                                    self.lib.confirm_delete_tag = None;
                                }
                            } else if super::widgets::Button::icon_only(
                                theme::icon::TRASH,
                                format!("Delete tag {} (the clips stay)", tag.name),
                            )
                            .small()
                            .show(ui)
                            .clicked()
                            {
                                self.lib.confirm_delete_tag = Some(tag.id);
                            }
                        });
                    });
                }
            });
        if modal.should_close() {
            open = false;
        }
        if !open {
            self.lib.tags_open = false;
            self.lib.tag_rename = None;
            self.lib.confirm_delete_tag = None;
            self.lib.tag_error = None;
        }
    }
}
