//! The component kit every screen is built from. Each widget paints from the
//! active palette (`theme::pal`) and reports its role, name and state to
//! AccessKit, so screen readers and the kittest harness can find it.

use eframe::egui;

use egui::accesskit::{Live, Role};
use egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontId, Id, Key, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
};

use super::theme::{self, Rgb, c, icon, pal};

// ----- text helpers ------------------------------------------------------------

/// Secondary text (descriptions under titles).
pub fn secondary(ui: &Ui, text: impl Into<String>) -> RichText {
    RichText::new(text).color(c(pal(ui.ctx()).text_secondary))
}

/// Dim text (hints, durations, captions).
pub fn dim(ui: &Ui, text: impl Into<String>) -> RichText {
    RichText::new(text).color(c(pal(ui.ctx()).text_dim))
}

/// Semibold text at `size`.
pub fn strong(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).family(theme::semibold()).size(size)
}

/// Attach a longer description to a widget for screen readers.
pub fn describe(ui: &Ui, resp: &Response, text: &str) {
    ui.ctx().accesskit_node_builder(resp.id, |n| n.set_description(text.to_owned()));
}

/// Replace the accessible name of a widget (keep it starting with any visible text).
pub fn name(ui: &Ui, resp: &Response, text: &str) {
    ui.ctx().accesskit_node_builder(resp.id, |n| n.set_label(text.to_owned()));
}

// ----- buttons ------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

/// A button: icon and/or text, four kinds, two sizes, optional toggle state.
#[must_use = "call .show(ui)"]
pub struct Button {
    text: String,
    icon: Option<&'static str>,
    kind: Kind,
    small: bool,
    name: Option<String>,
    tooltip: Option<String>,
    enabled: bool,
    selected: Option<bool>,
    min_width: f32,
    fill_width: bool,
}

impl Button {
    pub fn new(text: impl Into<String>) -> Button {
        Button {
            text: text.into(),
            icon: None,
            kind: Kind::Secondary,
            small: false,
            name: None,
            tooltip: None,
            enabled: true,
            selected: None,
            min_width: 0.0,
            fill_width: false,
        }
    }

    /// An icon-only button. `name` is its accessible name and tooltip.
    pub fn icon_only(icon: &'static str, name: impl Into<String>) -> Button {
        let name = name.into();
        Button { icon: Some(icon), kind: Kind::Ghost, tooltip: Some(name.clone()), name: Some(name), ..Button::new("") }
    }

    pub fn icon(mut self, icon: &'static str) -> Self {
        self.icon = Some(icon);
        self
    }
    pub fn primary(mut self) -> Self {
        self.kind = Kind::Primary;
        self
    }
    pub fn ghost(mut self) -> Self {
        self.kind = Kind::Ghost;
        self
    }
    pub fn danger(mut self) -> Self {
        self.kind = Kind::Danger;
        self
    }
    pub fn secondary(mut self) -> Self {
        self.kind = Kind::Secondary;
        self
    }
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }
    /// Accessible name. Should start with the visible text (WCAG 2.5.3).
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }
    pub fn tooltip(mut self, tip: impl Into<String>) -> Self {
        self.tooltip = Some(tip.into());
        self
    }
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Make it a toggle button (reported as pressed / not pressed).
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = Some(selected);
        self
    }
    pub fn min_width(mut self, w: f32) -> Self {
        self.min_width = w;
        self
    }
    pub fn fill_width(mut self) -> Self {
        self.fill_width = true;
        self
    }

    /// The size it will take (for laying out groups before drawing them).
    pub fn size(&self, ui: &Ui) -> Vec2 {
        let height = if self.small { theme::CONTROL_HEIGHT_SMALL } else { theme::CONTROL_HEIGHT };
        let font = FontId::proportional(if self.small { theme::CAPTION } else { theme::SMALL });
        let icon_font = FontId::proportional(if self.small { 14.0 } else { 16.0 });
        let pad = if self.small { 8.0 } else { 12.0 };
        let tw = (!self.text.is_empty()).then(|| ui.painter().layout_no_wrap(self.text.clone(), font, Color32::PLACEHOLDER).size().x);
        let iw = self.icon.map(|i| ui.painter().layout_no_wrap(i.to_owned(), icon_font, Color32::PLACEHOLDER).size().x);
        let content = iw.unwrap_or(0.0) + tw.unwrap_or(0.0) + if iw.is_some() && tw.is_some() { 6.0 } else { 0.0 };
        let w = if tw.is_none() { height.max(content + 12.0) } else { content + pad * 2.0 };
        Vec2::new(w.max(self.min_width), height)
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let p = pal(ui.ctx());
        let height = if self.small { theme::CONTROL_HEIGHT_SMALL } else { theme::CONTROL_HEIGHT };
        let font = FontId::proportional(if self.small { theme::CAPTION } else { theme::SMALL });
        let icon_font = FontId::proportional(if self.small { 14.0 } else { 16.0 });
        let pad = if self.small { 8.0 } else { 12.0 };
        let text_color = |hovered: bool| -> Color32 {
            let col = match (self.kind, self.selected) {
                (Kind::Primary, _) | (_, Some(true)) => p.on_accent,
                (Kind::Danger, _) => p.bad_text,
                (Kind::Ghost, _) if !hovered => p.text_secondary,
                _ => p.text,
            };
            if self.enabled { c(col) } else { c(col).gamma_multiply(0.45) }
        };
        let painter = ui.painter();
        let text_galley = (!self.text.is_empty()).then(|| painter.layout_no_wrap(self.text.clone(), font, Color32::PLACEHOLDER));
        let icon_galley = self.icon.map(|i| painter.layout_no_wrap(i.to_owned(), icon_font, Color32::PLACEHOLDER));
        let gap = 6.0;
        let content_w = icon_galley.as_ref().map_or(0.0, |g| g.size().x)
            + text_galley.as_ref().map_or(0.0, |g| g.size().x)
            + if icon_galley.is_some() && text_galley.is_some() { gap } else { 0.0 };
        let icon_only = text_galley.is_none();
        let mut width = if icon_only { height.max(content_w + 12.0) } else { content_w + pad * 2.0 };
        width = width.max(self.min_width);
        if self.fill_width {
            width = width.max(ui.available_width());
        }
        let sense = if self.enabled { Sense::click() } else { Sense::hover() };
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), sense);
        claim_pending_focus(&resp);
        if ui.is_rect_visible(rect) {
            let hovered = resp.hovered() && self.enabled;
            let down = resp.is_pointer_button_down_on();
            let (fill, stroke) = match (self.kind, self.selected) {
                (_, Some(true)) => (if hovered { p.accent_hover } else { p.accent }, Some(p.accent)),
                (Kind::Primary, _) => (if hovered { p.accent_hover } else { p.accent }, Some(p.accent)),
                (Kind::Secondary, _) => (if hovered || down { p.hover } else { p.raised }, Some(p.border_strong)),
                (Kind::Ghost | Kind::Danger, _) => {
                    if hovered || down {
                        (p.raised, None)
                    } else {
                        (Rgb(0, 0, 0), None)
                    }
                }
            };
            let transparent = matches!(self.kind, Kind::Ghost | Kind::Danger) && !(hovered || down) && self.selected != Some(true);
            let fill = if transparent { Color32::TRANSPARENT } else { c(fill) };
            let fill = if self.enabled { fill } else { fill.gamma_multiply(0.6) };
            let stroke = stroke.map_or(Stroke::NONE, |s| Stroke::new(1.0, c(s)));
            ui.painter().rect(rect, CornerRadius::same(theme::RADIUS_CONTROL), fill, stroke, StrokeKind::Inside);
            let col = text_color(hovered);
            let mut x = rect.center().x - content_w / 2.0;
            if let Some(g) = &icon_galley {
                let pos = egui::pos2(x, rect.center().y - g.size().y / 2.0);
                ui.painter().galley(pos, g.clone(), col);
                x += g.size().x + gap;
            }
            if let Some(g) = &text_galley {
                let pos = egui::pos2(x, rect.center().y - g.size().y / 2.0);
                ui.painter().galley(pos, g.clone(), col);
            }
        }
        let label = self.name.clone().unwrap_or_else(|| self.text.clone());
        let (enabled, selected) = (self.enabled, self.selected);
        resp.widget_info(|| {
            let mut info = WidgetInfo::labeled(Role::Button, enabled, &label);
            info.selected = selected;
            info
        });
        let resp = if self.enabled { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp };
        match self.tooltip {
            Some(t) => resp.on_hover_text(t),
            None => resp,
        }
    }
}

/// Shorthand for an icon-only ghost button.
pub fn icon_button(ui: &mut Ui, icon: &'static str, name: impl Into<String>) -> Response {
    Button::icon_only(icon, name).show(ui)
}

/// A main action with a ▾ beside it. Returns (main, caret).
pub fn split_button(ui: &mut Ui, main: Button, caret_name: impl Into<String>) -> (Response, Response) {
    let caret = Button::icon_only(icon::CARET_DOWN, caret_name).secondary();
    // Measured and laid out left-to-right, so it reads "Add ▾" in any row.
    let size = Vec2::new(main.size(ui).x + 1.0 + caret.size(ui).x, theme::CONTROL_HEIGHT);
    let ltr = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(size, ltr, |ui| {
        ui.spacing_mut().item_spacing.x = 1.0;
        let a = main.show(ui);
        let b = caret.show(ui);
        (a, b)
    })
    .inner
}

// ----- carets and disclosures --------------------------------------------------

/// The app's arrow: a chevron like Phosphor's caret (">"), `size` points
/// tall, turned `turn` quarter-turns clockwise (0 points right, 1 down,
/// -1 up). Used for disclosures and select boxes instead of egui's triangles.
pub fn paint_caret(painter: &egui::Painter, center: egui::Pos2, size: f32, turn: f32, color: Color32) {
    // Phosphor CaretRight on its 256 grid: (96,48) → (176,128) → (96,208).
    const POINTS: [(f32, f32); 3] = [(-0.3125, -0.625), (0.3125, 0.0), (-0.3125, 0.625)];
    let (sin, cos) = (turn * std::f32::consts::FRAC_PI_2).sin_cos();
    let half = size / 2.0;
    let points = POINTS.iter().map(|&(x, y)| center + Vec2::new(x * cos - y * sin, x * sin + y * cos) * half).collect();
    painter.add(egui::Shape::line(points, Stroke::new((size * 0.11).max(1.5), color)));
}

/// A section that opens and closes ("Advanced"), with a caret that turns
/// from ">" to "v" as it opens.
pub fn disclosure<R>(ui: &mut Ui, id_salt: &str, title: &str, add: impl FnOnce(&mut Ui) -> R) -> egui::CollapsingResponse<R> {
    let p = pal(ui.ctx());
    egui::CollapsingHeader::new(RichText::new(title).color(c(p.text)).size(theme::BODY))
        .id_salt(id_salt)
        .icon(move |ui, openness, resp| {
            let color = c(if resp.hovered() || resp.has_focus() { p.text } else { p.text_secondary });
            paint_caret(ui.painter(), resp.rect.center(), 13.0, openness, color);
        })
        .show(ui, add)
}

/// The select-box arrow: a caret pointing down, or up while open.
pub fn combo_caret(ui: &Ui, rect: Rect, visuals: &egui::style::WidgetVisuals, open: bool) {
    let turn = if open { -1.0 } else { 1.0 };
    paint_caret(ui.painter(), rect.center(), 13.0, turn, visuals.fg_stroke.color);
}

// ----- switches and segmented controls ---------------------------------------

/// An on/off switch. `name` is the setting's visible title (its accessible name).
pub fn toggle(ui: &mut Ui, on: &mut bool, name: &str) -> Response {
    let p = pal(ui.ctx());
    let size = Vec2::new(44.0, 24.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let t = ui.ctx().animate_bool_responsive(resp.id, *on);
        let radius = CornerRadius::same((size.y / 2.0) as u8);
        let (fill, stroke) =
            if *on { (c(p.accent), Stroke::new(1.0, c(p.accent))) } else { (c(p.raised), Stroke::new(1.0, c(p.control_edge))) };
        let fill = if resp.hovered() && !*on { c(p.hover) } else { fill };
        ui.painter().rect(rect, radius, fill, stroke, StrokeKind::Inside);
        let knob_r = 8.0;
        let x = egui::lerp((rect.left() + 12.0)..=(rect.right() - 12.0), t);
        let knob = if *on { c(p.on_accent) } else { c(p.text_secondary) };
        ui.painter().circle_filled(egui::pos2(x, rect.center().y), knob_r, knob);
    }
    let state = *on;
    let label = name.to_owned();
    resp.widget_info(|| WidgetInfo::selected(Role::Switch, true, state, &label));
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// A row of mutually exclusive options. Arrow keys move between them.
/// Returns true when the value changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)], group_name: &str) -> bool {
    let p = pal(ui.ctx());
    let mut changed = false;
    let frame = egui::Frame::new()
        .fill(c(p.sidebar))
        .stroke(Stroke::new(1.0, c(p.border_strong)))
        .corner_radius(CornerRadius::same(theme::RADIUS_CONTROL))
        .inner_margin(2);
    // Measure first, so it lays out left-to-right even inside a right-aligned row.
    let font = FontId::proportional(theme::SMALL);
    let width: f32 = options
        .iter()
        .map(|(_, l)| ui.painter().layout_no_wrap((*l).to_owned(), font.clone(), Color32::PLACEHOLDER).size().x + 20.0)
        .sum::<f32>()
        + 2.0 * (options.len().saturating_sub(1)) as f32
        + 6.0;
    let ltr = egui::Layout::left_to_right(egui::Align::Center);
    let outer = ui.allocate_ui_with_layout(Vec2::new(width, 32.0), ltr, |ui| {
        frame.show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.with_layout(ltr, |ui| {
                let mut responses = Vec::with_capacity(options.len());
                for (v, label) in options {
                    let selected = *v == *value;
                    let r = segment(ui, label, selected);
                    if r.clicked() && !selected {
                        *value = *v;
                        changed = true;
                    }
                    responses.push(r);
                }
                // Arrow keys move the selection (and focus) within the group.
                if let Some(i) = responses.iter().position(Response::has_focus) {
                    let step = ui.input(|inp| {
                        if inp.key_pressed(Key::ArrowRight) {
                            1
                        } else if inp.key_pressed(Key::ArrowLeft) {
                            -1
                        } else {
                            0
                        }
                    });
                    if step != 0 {
                        let j = (i as i32 + step).clamp(0, options.len() as i32 - 1) as usize;
                        if j != i {
                            *value = options[j].0;
                            changed = true;
                            responses[j].request_focus();
                        }
                    }
                }
            })
        })
    });
    let inner = outer.inner;
    ui.ctx().accesskit_node_builder(inner.response.id, |n| {
        n.set_role(Role::Group);
        n.set_label(group_name.to_owned());
    });
    changed
}

fn segment(ui: &mut Ui, label: &str, selected: bool) -> Response {
    let p = pal(ui.ctx());
    let font = FontId::proportional(theme::SMALL);
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, Color32::PLACEHOLDER);
    let size = Vec2::new(galley.size().x + 20.0, 26.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let (fill, text) = if selected {
            (c(p.raised), c(p.text))
        } else if resp.hovered() {
            (c(p.card), c(p.text))
        } else {
            (Color32::TRANSPARENT, c(p.text_secondary))
        };
        let stroke = if selected { Stroke::new(1.0, c(p.control_edge)) } else { Stroke::NONE };
        ui.painter().rect(rect, CornerRadius::same(4), fill, stroke, StrokeKind::Inside);
        let pos = rect.center() - galley.size() / 2.0;
        ui.painter().galley(pos, galley, text);
    }
    let l = label.to_owned();
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, &l));
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

// ----- text fields -------------------------------------------------------------

/// A search box with a magnifier and a clear button. `name` is its
/// accessible name; `hint` the placeholder.
pub fn search_field(ui: &mut Ui, text: &mut String, hint: &str, name: &str, width: f32) -> Response {
    let p = pal(ui.ctx());
    let edit = egui::TextEdit::singleline(text)
        .hint_text(RichText::new(hint).color(c(p.text_dim)))
        .desired_width(width - 60.0)
        .margin(egui::Margin { left: 30, right: 28, top: 7, bottom: 7 })
        .font(FontId::proportional(theme::SMALL));
    let resp = ui.add_sized([width, theme::CONTROL_HEIGHT], edit);
    let rect = resp.rect;
    ui.painter().text(
        egui::pos2(rect.left() + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        icon::MAGNIFYING_GLASS,
        FontId::proportional(15.0),
        c(p.text_dim),
    );
    ui.ctx().accesskit_node_builder(resp.id, |n| {
        n.set_role(Role::SearchInput);
        n.set_label(name.to_owned());
    });
    if !text.is_empty() {
        let clear = Rect::from_center_size(egui::pos2(rect.right() - 15.0, rect.center().y), Vec2::splat(24.0));
        let cr = ui.interact(clear, resp.id.with("clear"), Sense::click());
        let col = if cr.hovered() { p.text } else { p.text_dim };
        ui.painter().text(clear.center(), Align2::CENTER_CENTER, icon::X, FontId::proportional(13.0), c(col));
        cr.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Clear search"));
        if cr.on_hover_text("Clear search").clicked() {
            text.clear();
            resp.request_focus();
        }
    }
    resp
}

// ----- keycaps -----------------------------------------------------------------

fn keycap_rect(ui: &mut Ui, text: &str, height: f32, font_size: f32) -> Response {
    let p = pal(ui.ctx());
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::new(font_size, theme::semibold()), c(p.text));
    let w = (galley.size().x + 12.0).max(height - 2.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, height), Sense::hover());
    if ui.is_rect_visible(rect) {
        let r = CornerRadius::same(5);
        // Thicker bottom edge, like the HUD.
        ui.painter().rect_filled(rect, r, c(p.border_strong));
        let face = Rect::from_min_max(rect.min, rect.max - Vec2::new(0.0, 2.0));
        ui.painter().rect(face.shrink(1.0), CornerRadius::same(4), c(p.raised), Stroke::NONE, StrokeKind::Inside);
        let pos = face.center() - galley.size() / 2.0;
        ui.painter().galley(pos, galley, c(p.text));
    }
    resp
}

/// One key drawn as a keycap.
pub fn keycap(ui: &mut Ui, text: &str) -> Response {
    let resp = keycap_rect(ui, text, 22.0, 11.5);
    let t = text.to_owned();
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &t));
    resp
}

/// A large keycap (inspector, wizard).
pub fn keycap_large(ui: &mut Ui, text: &str, spoken: &str) -> Response {
    let resp = keycap_rect(ui, text, 36.0, 17.0);
    let s = spoken.to_owned();
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &s));
    resp
}

/// A key combination as keycaps; read out as one name ("Ctrl+Alt+S").
pub fn chord(ui: &mut Ui, keys: &[String]) -> Response {
    let font = FontId::new(11.5, theme::semibold());
    let width: f32 = keys
        .iter()
        .map(|k| (ui.painter().layout_no_wrap(k.clone(), font.clone(), Color32::PLACEHOLDER).size().x + 12.0).max(20.0))
        .sum::<f32>()
        + 4.0 * keys.len().saturating_sub(1) as f32;
    let ltr = egui::Layout::left_to_right(egui::Align::Center);
    let inner = ui.allocate_ui_with_layout(Vec2::new(width, 22.0), ltr, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for k in keys {
            keycap_rect(ui, k, 22.0, 11.5);
        }
    });
    let resp = inner.response;
    let spoken = keys.join("+");
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &spoken));
    resp
}

// ----- chips, pills, badges, status ------------------------------------------

/// A tag name on its tinted chip (not interactive).
pub fn tag_chip(ui: &mut Ui, text: &str, color: Rgb, primary: bool) -> Response {
    let p = pal(ui.ctx());
    let bg = c(p.card.mix(color, crate::palette::TAG_CHIP_TINT));
    let stroke = Stroke::new(1.0, c(p.card.mix(color, 0.55)));
    let shown = if primary { format!("{} {text}", icon::STAR) } else { text.to_owned() };
    let galley = ui.painter().layout_no_wrap(shown, FontId::proportional(11.5), c(crate::palette::tag_text(color)));
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(galley.size().x + 16.0, 20.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().rect(rect, CornerRadius::same(10), bg, stroke, StrokeKind::Inside);
        ui.painter().galley(rect.center() - galley.size() / 2.0, galley, Color32::PLACEHOLDER);
    }
    let spoken = if primary { format!("Primary tag: {text}") } else { format!("Tag: {text}") };
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &spoken));
    resp
}

/// A toggleable filter chip, 24 px tall. Reported as a pressed/unpressed button.
pub fn filter_chip(ui: &mut Ui, text: &str, color: Rgb, on: bool, name: &str) -> Response {
    let p = pal(ui.ctx());
    let (fill, stroke, text_col) = if on {
        (c(color), Stroke::new(1.0, c(color)), Color32::from_rgb(0x14, 0x15, 0x1A))
    } else {
        (c(p.panel.mix(color, 0.14)), Stroke::new(1.0, c(p.panel.mix(color, 0.5))), c(crate::palette::tag_text(color)))
    };
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(theme::CAPTION), text_col);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(galley.size().x + 18.0, 24.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if resp.hovered() && !on { c(p.panel.mix(color, 0.24)) } else { fill };
        ui.painter().rect(rect, CornerRadius::same(12), fill, stroke, StrokeKind::Inside);
        ui.painter().galley(rect.center() - galley.size() / 2.0, galley, Color32::PLACEHOLDER);
    }
    let n = name.to_owned();
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, on, &n));
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Ok,
    Info,
    Warn,
    Bad,
    Neutral,
}

impl Tone {
    pub fn color(self, p: &theme::Palette) -> Rgb {
        match self {
            Tone::Ok => p.ok,
            Tone::Info => p.accent,
            Tone::Warn => p.warn,
            Tone::Bad => p.bad,
            Tone::Neutral => p.text_dim,
        }
    }

    /// Text-safe colour for this tone.
    pub fn text(self, p: &theme::Palette) -> Rgb {
        match self {
            Tone::Bad => p.bad_text,
            Tone::Info => p.link,
            t => t.color(p),
        }
    }

    /// The shape that carries the meaning without colour.
    pub fn icon(self) -> &'static str {
        match self {
            Tone::Ok => icon::CHECK_CIRCLE,
            Tone::Info => icon::INFO,
            Tone::Warn => icon::WARNING,
            Tone::Bad => icon::X_CIRCLE,
            Tone::Neutral => icon::CIRCLE,
        }
    }
}

/// A status mark: a dot for OK, a distinct icon otherwise, so colour is never
/// the only signal. `spoken` is read by screen readers.
pub fn status_mark(ui: &mut Ui, tone: Tone, spoken: &str) -> Response {
    let p = pal(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
    if tone == Tone::Ok {
        ui.painter().circle_filled(rect.center(), 4.5, c(p.ok));
    } else {
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, tone.icon(), FontId::proportional(13.0), c(tone.color(p)));
    }
    let s = spoken.to_owned();
    resp.widget_info(|| WidgetInfo::labeled(Role::Image, true, &s));
    resp
}

/// Rounded pill with a tone (status chips, "Update available").
pub fn pill(ui: &mut Ui, text: &str, tone: Tone) -> Response {
    let p = pal(ui.ctx());
    let col = tone.color(p);
    let galley = ui.painter().layout_no_wrap(
        format!("{}  {text}", if tone == Tone::Ok { "●" } else { tone.icon() }),
        FontId::new(theme::CAPTION, theme::semibold()),
        c(tone.text(p)),
    );
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(galley.size().x + 20.0, 26.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(rect, CornerRadius::same(13), c(p.page.mix(col, 0.16)));
        ui.painter().galley(rect.center() - galley.size() / 2.0, galley, Color32::PLACEHOLDER);
    }
    let t = text.to_owned();
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &t));
    resp
}

/// A small count badge (accent fill).
pub fn badge(ui: &mut Ui, count: usize) -> Rect {
    let p = pal(ui.ctx());
    let galley = ui.painter().layout_no_wrap(count.min(99).to_string(), FontId::new(11.0, theme::semibold()), c(p.on_accent));
    let (rect, _) = ui.allocate_exact_size(Vec2::new((galley.size().x + 12.0).max(20.0), 18.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(9), c(p.accent));
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, Color32::PLACEHOLDER);
    rect
}

// ----- layout pieces -----------------------------------------------------------

/// A card: raised surface, hairline, 10 px corners, 16 px padding.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let p = pal(ui.ctx());
    egui::Frame::new()
        .fill(c(p.card))
        .stroke(Stroke::new(1.0, c(p.border)))
        .corner_radius(theme::RADIUS_CARD)
        .inner_margin(16)
        .show(ui, add)
        .inner
}

/// The page title row: heading on the left, actions on the right.
pub fn page_header(ui: &mut Ui, title: &str, subtitle: Option<&str>, actions: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        let h = ui.label(strong(title, theme::PAGE_HEADING));
        h.widget_info(|| WidgetInfo::labeled(Role::Heading, true, title));
        if let Some(s) = subtitle {
            ui.add_space(4.0);
            ui.label(dim(ui, s).size(theme::SMALL));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), actions);
    });
}

/// A section heading inside a page.
pub fn section_heading(ui: &mut Ui, title: &str) -> Response {
    let r = ui.label(strong(title, theme::TITLE));
    r.widget_info(|| WidgetInfo::labeled(Role::Heading, true, title));
    r
}

/// Narrowest the title and description of a [`setting_row`] get before its
/// control moves below them.
pub const SETTING_TEXT_MIN: f32 = 220.0;
const SETTING_GAP: f32 = 16.0;

/// A setting: title and description on the left, its control on the right.
/// When the row is too narrow for both, the control goes under the text, so
/// the row never grows wider than the space it's given. The control gets the
/// title as its accessible name via `name`.
pub fn setting_row<R>(ui: &mut Ui, title: &str, description: &str, control: impl FnOnce(&mut Ui, &str) -> R) -> R {
    let p = pal(ui.ctx());
    // The control is laid out after the text, so size the text from the
    // control's width last frame.
    let width_id = ui.scope_id().with(("setting_row_control", title));
    let known = ui.data(|d| d.get_temp::<f32>(width_id));
    let control_w = known.unwrap_or(260.0);
    let avail = ui.available_width();
    let stacked = avail - control_w - SETTING_GAP < SETTING_TEXT_MIN;
    let text = |ui: &mut Ui, width: f32| {
        ui.allocate_ui_with_layout(Vec2::new(width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new(title).color(c(p.text)).size(theme::BODY));
            if !description.is_empty() {
                ui.label(RichText::new(description).color(c(p.text_secondary)).size(theme::SMALL));
            }
        });
    };
    let rtl = egui::Layout::right_to_left(egui::Align::Center);
    let (out, measured) = if stacked {
        text(ui, avail);
        ui.add_space(2.0);
        // Right-to-left like the side-by-side row (same order of parts),
        // in a box exactly as wide as the control, at the left.
        let size = Vec2::new(control_w.min(avail), ui.spacing().interact_size.y);
        let r = ui.allocate_ui_with_layout(size, rtl, |ui| control(ui, title));
        (r.inner, r.response.rect.width())
    } else {
        let row = ui.horizontal(|ui| {
            text(ui, avail - control_w - SETTING_GAP);
            let r = ui.with_layout(rtl, |ui| control(ui, title));
            (r.inner, r.response.rect.width())
        });
        row.inner
    };
    if known.is_none_or(|w| (w - measured).abs() > 0.5) {
        ui.data_mut(|d| d.insert_temp(width_id, measured));
        // Lay the frame out again with the real width (no visible jump).
        ui.ctx().request_discard("setting row control width");
    }
    ui.add_space(4.0);
    out
}

/// An info / warning / error box with an optional action. Returns true when
/// the action was clicked.
pub fn callout(ui: &mut Ui, tone: Tone, text: &str, action: Option<&str>) -> bool {
    let p = pal(ui.ctx());
    let col = tone.color(p);
    let mut clicked = false;
    egui::Frame::new()
        .fill(c(p.page.mix(col, 0.10)))
        .stroke(Stroke::new(1.0, c(p.page.mix(col, 0.45))))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                // Icon and text in one layout job, so they share a baseline.
                let mut job = egui::text::LayoutJob::default();
                let fmt = |color: Color32, size: f32| egui::TextFormat {
                    font_id: FontId::proportional(size),
                    color,
                    valign: egui::Align::Center,
                    ..Default::default()
                };
                job.append(tone.icon(), 0.0, fmt(c(col), 16.0));
                job.append(text, 8.0, fmt(c(p.text), theme::BODY));
                let button_w = action.map_or(0.0, |a| {
                    ui.painter().layout_no_wrap(a.to_owned(), FontId::proportional(theme::CAPTION), Color32::WHITE).size().x + 28.0
                });
                job.wrap.max_width = (ui.available_width() - button_w).max(120.0);
                let r = ui.add(egui::Label::new(job).wrap());
                let lead = match tone {
                    Tone::Bad => "Error: ",
                    Tone::Warn => "Warning: ",
                    _ => "",
                };
                let spoken = format!("{lead}{text}");
                r.widget_info(|| WidgetInfo::labeled(Role::Label, true, &spoken));
                if let Some(a) = action {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        clicked = Button::new(a).small().show(ui).clicked();
                    });
                }
            });
        });
    clicked
}

/// Centered placeholder for an empty list. Returns true if the action was clicked.
pub fn empty_state(ui: &mut Ui, glyph: &'static str, title: &str, text: &str, action: Option<&str>) -> bool {
    let p = pal(ui.ctx());
    let mut clicked = false;
    ui.vertical_centered(|ui| {
        ui.add_space(40.0);
        ui.label(RichText::new(glyph).size(36.0).color(c(p.text_dim)));
        ui.add_space(6.0);
        ui.label(strong(title, theme::TITLE));
        ui.label(RichText::new(text).color(c(p.text_secondary)));
        if let Some(a) = action {
            ui.add_space(8.0);
            clicked = Button::new(a).primary().show(ui).clicked();
        }
        ui.add_space(40.0);
    });
    clicked
}

// ----- meters and progress -----------------------------------------------------

/// A level meter (0–1, log scale). Reported as a meter with a percentage.
pub fn meter(ui: &mut Ui, level: f32, width: f32, name: &str) -> Response {
    let p = pal(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 8.0), Sense::hover());
    let db = 20.0 * level.max(1e-5).log10();
    let frac = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
    if ui.is_rect_visible(rect) {
        ui.painter().rect(rect, CornerRadius::same(4), c(p.sidebar), Stroke::new(1.0, c(p.border_strong)), StrokeKind::Inside);
        let mut fill = rect.shrink(1.0);
        fill.set_width(fill.width() * frac);
        let col = if level > 0.95 {
            p.bad
        } else if level > 0.7 {
            p.warn
        } else {
            p.ok
        };
        ui.painter().rect_filled(fill, CornerRadius::same(3), c(col));
    }
    let n = name.to_owned();
    resp.widget_info(|| WidgetInfo::labeled(Role::Meter, true, &n));
    ui.ctx().accesskit_node_builder(resp.id, |node| {
        node.set_min_numeric_value(0.0);
        node.set_max_numeric_value(100.0);
        node.set_numeric_value((frac * 100.0).round() as f64);
    });
    resp
}

/// A determinate progress bar (0–1).
pub fn progress(ui: &mut Ui, frac: f32, width: f32, name: &str) -> Response {
    let p = pal(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 6.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(rect, CornerRadius::same(3), c(p.raised));
        let mut fill = rect;
        fill.set_width(rect.width() * frac.clamp(0.0, 1.0));
        ui.painter().rect_filled(fill, CornerRadius::same(3), c(p.accent));
    }
    let n = name.to_owned();
    resp.widget_info(|| WidgetInfo::labeled(Role::ProgressIndicator, true, &n));
    ui.ctx().accesskit_node_builder(resp.id, |node| {
        node.set_min_numeric_value(0.0);
        node.set_max_numeric_value(100.0);
        node.set_numeric_value((frac.clamp(0.0, 1.0) * 100.0).round() as f64);
    });
    resp
}

// ----- screen-reader announcements -----------------------------------------------

/// A live region: screen readers announce `text` whenever it changes.
/// It takes no space. `assertive` interrupts (errors); otherwise polite.
pub fn live_region(ui: &mut Ui, id_salt: impl std::hash::Hash + std::fmt::Debug, text: &str, assertive: bool) {
    let id = Id::unique(("live_region", id_salt));
    let rect = Rect::from_min_size(ui.cursor().min, Vec2::ZERO);
    let resp = ui.interact(rect, id, Sense::hover());
    ui.ctx().accesskit_node_builder(resp.id, |n| {
        n.set_role(if assertive { Role::Alert } else { Role::Status });
        n.set_live(if assertive { Live::Assertive } else { Live::Polite });
        n.set_value(text.to_owned());
        if !text.is_empty() {
            n.set_label(text.to_owned());
        }
    });
}

// ----- dialogs -------------------------------------------------------------------

/// Give keyboard focus to the widget `id` the next time it's drawn (after a
/// dialog closes, the widget under it can't take focus in the same frame).
pub fn focus_next_frame(ctx: &egui::Context, id: Id) {
    ctx.data_mut(|d| d.insert_temp(Id::unique("focus_next_frame"), id));
}

/// If `resp` is waiting for [`focus_next_frame`], focus it. Widgets call this.
pub fn claim_pending_focus(resp: &Response) {
    let key = Id::unique("focus_next_frame");
    if resp.ctx.data(|d| d.get_temp::<Id>(key)) == Some(resp.id) {
        resp.ctx.data_mut(|d| d.remove::<Id>(key));
        resp.request_focus();
    }
}

/// Outcome of a confirm dialog this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confirm {
    Pending,
    Confirmed,
    Cancelled,
}

/// A modal confirmation for irreversible actions. Focus starts on Cancel;
/// Esc cancels.
pub fn confirm_dialog(ctx: &egui::Context, id: &str, title: &str, body: &str, confirm: &str, danger: bool) -> Confirm {
    let p = pal(ctx);
    let mut result = Confirm::Pending;
    // The click that opened the dialog must not count as a click outside it.
    let opened = Id::unique(("confirm_opened", id));
    let was_open = ctx.data(|d| d.get_temp::<bool>(opened).unwrap_or(false));
    let modal = egui::Modal::new(Id::unique(("confirm", id)))
        .frame(
            egui::Frame::new()
                .fill(c(p.popover))
                .stroke(Stroke::new(1.0, c(p.border_strong)))
                .corner_radius(theme::RADIUS_DIALOG)
                .inner_margin(20),
        )
        .show(ctx, |ui| {
            ui.set_width(380.0);
            let h = ui.label(strong(title, theme::TITLE));
            h.widget_info(|| WidgetInfo::labeled(Role::Heading, true, title));
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new(body).color(c(p.text_secondary))).wrap());
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let ok = Button::new(confirm);
                let ok = if danger { ok.danger() } else { ok.primary() };
                if ok.show(ui).clicked() {
                    result = Confirm::Confirmed;
                }
                let cancel = Button::new("Cancel").show(ui);
                // Focus Cancel when the dialog opens.
                if !was_open {
                    cancel.request_focus();
                }
                if cancel.clicked() {
                    result = Confirm::Cancelled;
                }
            });
        });
    if was_open && modal.should_close() && result == Confirm::Pending {
        result = Confirm::Cancelled;
    }
    if result == Confirm::Pending {
        ctx.data_mut(|d| d.insert_temp(opened, true));
    } else {
        ctx.data_mut(|d| d.remove::<bool>(opened));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tone_icons_differ_so_colour_is_not_the_only_signal() {
        let icons = [Tone::Ok, Tone::Info, Tone::Warn, Tone::Bad].map(Tone::icon);
        for (i, a) in icons.iter().enumerate() {
            for b in &icons[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }
}
