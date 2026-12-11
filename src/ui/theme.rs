//! Look and feel: fonts, icons, egui visuals built from [`crate::palette`],
//! the keyboard focus ring, and a few small legacy helpers.

use eframe::egui;

use egui::{Color32, Context, CornerRadius, FontFamily, FontId, Id, Response, Sense, Shadow, Stroke, TextStyle, Ui, Vec2};

pub use crate::palette::{HIGH_CONTRAST, NORMAL, Palette, Rgb};
/// Phosphor icons (regular weight), e.g. `icon::PLAY`.
pub use egui_phosphor::regular as icon;

/// An egui colour from a palette colour.
pub const fn c(rgb: Rgb) -> Color32 {
    Color32::from_rgb(rgb.0, rgb.1, rgb.2)
}

// Legacy names still used by screens that haven't been rebuilt yet.
pub const ACCENT: Color32 = c(NORMAL.accent);
pub const ACCENT_DIM: Color32 = Color32::from_rgb(0x2A, 0x30, 0x45);
pub const OK: Color32 = c(NORMAL.ok);
pub const WARN: Color32 = c(NORMAL.warn);
pub const BAD: Color32 = c(NORMAL.bad);
pub const CELL_EMPTY: Color32 = c(NORMAL.key_empty);
pub const BORDER: Color32 = c(NORMAL.border);
pub const TEXT_DIM: Color32 = c(NORMAL.text_dim);

// ----- type scale ------------------------------------------------------------

pub const CAPTION: f32 = 12.0;
pub const SMALL: f32 = 13.0;
pub const BODY: f32 = 14.0;
pub const TITLE: f32 = 16.0;
pub const PAGE_HEADING: f32 = 20.0;

/// The semibold font family (Segoe UI Semibold when available).
pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub fn caption_style() -> TextStyle {
    TextStyle::Name("caption".into())
}

pub fn title_style() -> TextStyle {
    TextStyle::Name("title".into())
}

// ----- radii and spacing -----------------------------------------------------

pub const RADIUS_CONTROL: u8 = 6;
pub const RADIUS_CARD: u8 = 10;
pub const RADIUS_DIALOG: u8 = 12;
pub const CONTROL_HEIGHT: f32 = 32.0;
pub const CONTROL_HEIGHT_SMALL: f32 = 26.0;

// ----- modes -------------------------------------------------------------------

/// The resolved appearance: which palette, and whether to animate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Mode {
    pub high_contrast: bool,
    pub reduce_motion: bool,
}

impl Mode {
    pub fn palette(self) -> &'static Palette {
        if self.high_contrast { &HIGH_CONTRAST } else { &NORMAL }
    }
}

fn mode_id() -> Id {
    Id::unique("soundbored.theme.mode")
}

/// The appearance currently applied to `ctx`.
pub fn mode(ctx: &Context) -> Mode {
    ctx.data(|d| d.get_temp(mode_id())).unwrap_or_default()
}

/// The palette currently applied to `ctx`.
pub fn pal(ctx: &Context) -> &'static Palette {
    mode(ctx).palette()
}

/// Load fonts and apply the visuals for `mode`. Call once at start-up.
pub fn install(ctx: &Context, mode: Mode) {
    install_fonts(ctx);
    apply_mode(ctx, mode);
}

/// Re-style for a new appearance (contrast or motion setting changed).
pub fn apply_mode(ctx: &Context, mode: Mode) {
    ctx.data_mut(|d| d.insert_temp(mode_id(), mode));
    crate::hud::set_high_contrast(mode.high_contrast);
    let p = mode.palette();
    ctx.global_style_mut(|s| {
        s.visuals = visuals(p, mode.high_contrast);
        s.animation_time = if mode.reduce_motion { 0.0 } else { 0.12 };
        s.text_styles = text_styles();
        let sp = &mut s.spacing;
        sp.item_spacing = Vec2::new(8.0, 8.0);
        sp.button_padding = Vec2::new(12.0, 6.0);
        sp.interact_size = Vec2::new(32.0, 24.0);
        sp.icon_width = 18.0;
        sp.icon_width_inner = 10.0;
        sp.icon_spacing = 8.0;
        sp.combo_height = 320.0;
        sp.slider_width = 200.0;
        sp.slider_rail_height = 4.0;
        sp.menu_margin = egui::Margin::same(6);
        sp.window_margin = egui::Margin::same(16);
        sp.tooltip_width = 320.0;
        sp.scroll = egui::style::ScrollStyle::thin();
    });
}

/// Should the UI animate? (Windows *Animation effects*, or the setting.)
pub fn reduce_motion(ctx: &Context) -> bool {
    mode(ctx).reduce_motion
}

fn text_styles() -> std::collections::BTreeMap<TextStyle, FontId> {
    use FontFamily::{Monospace, Proportional};
    [
        (TextStyle::Small, FontId::new(SMALL, Proportional)),
        (TextStyle::Body, FontId::new(BODY, Proportional)),
        (TextStyle::Button, FontId::new(SMALL, Proportional)),
        (TextStyle::Monospace, FontId::new(SMALL, Monospace)),
        (TextStyle::Heading, FontId::new(PAGE_HEADING, semibold())),
        (caption_style(), FontId::new(CAPTION, Proportional)),
        (title_style(), FontId::new(TITLE, semibold())),
    ]
    .into()
}

fn visuals(p: &Palette, high_contrast: bool) -> egui::Visuals {
    let mut v = egui::Visuals::dark();
    let radius = CornerRadius::same(RADIUS_CONTROL);
    v.panel_fill = c(p.page);
    v.window_fill = c(p.popover);
    v.window_stroke = Stroke::new(1.0, c(p.border_strong));
    v.window_corner_radius = CornerRadius::same(RADIUS_DIALOG);
    v.menu_corner_radius = CornerRadius::same(RADIUS_CARD);
    v.window_shadow = Shadow { offset: [0, 12], blur: 32, spread: 0, color: Color32::from_black_alpha(115) };
    v.popup_shadow = Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(100) };
    v.faint_bg_color = c(p.card);
    v.extreme_bg_color = c(p.sidebar);
    v.text_edit_bg_color = Some(c(p.sidebar));
    v.hyperlink_color = c(p.link);
    v.warn_fg_color = c(p.warn);
    v.error_fg_color = c(p.bad_text);
    v.weak_text_color = Some(c(p.text_dim));
    v.selection.bg_fill = c(p.accent).gamma_multiply(0.45);
    v.selection.stroke = Stroke::new(1.0, c(p.accent));
    v.text_cursor.stroke = Stroke::new(2.0, c(p.text));
    v.slider_trailing_fill = true;
    v.grid.striped = false;
    v.indent_has_left_vline = false;

    let w = &mut v.widgets;
    // Labels, separators, frames.
    w.noninteractive.bg_fill = c(p.card);
    w.noninteractive.weak_bg_fill = c(p.card);
    w.noninteractive.bg_stroke = Stroke::new(1.0, c(p.border));
    w.noninteractive.fg_stroke = Stroke::new(1.0, c(p.text));
    w.noninteractive.corner_radius = radius;
    // Controls at rest. `bg_stroke` is the edge of checkboxes, selects, text
    // fields and slider rails, so it uses the 3:1 control edge.
    w.inactive.bg_fill = c(p.sidebar);
    w.inactive.weak_bg_fill = c(p.raised);
    w.inactive.bg_stroke = Stroke::new(1.0, c(p.control_edge));
    w.inactive.fg_stroke = Stroke::new(1.0, c(p.text));
    w.inactive.corner_radius = radius;
    w.inactive.expansion = 0.0;
    w.hovered.bg_fill = c(p.hover);
    w.hovered.weak_bg_fill = c(p.hover);
    w.hovered.bg_stroke = Stroke::new(1.0, c(p.control_edge));
    w.hovered.fg_stroke = Stroke::new(1.0, c(p.text));
    w.hovered.corner_radius = radius;
    w.hovered.expansion = 0.0;
    w.active.bg_fill = c(p.hover);
    w.active.weak_bg_fill = c(p.hover);
    w.active.bg_stroke = Stroke::new(1.0, c(p.accent));
    w.active.fg_stroke = Stroke::new(1.0, c(p.text));
    w.active.corner_radius = radius;
    w.active.expansion = 0.0;
    w.open.bg_fill = c(p.raised);
    w.open.weak_bg_fill = c(p.raised);
    w.open.bg_stroke = Stroke::new(1.0, c(p.accent));
    w.open.fg_stroke = Stroke::new(1.0, c(p.text));
    w.open.corner_radius = radius;
    if high_contrast {
        v.window_stroke = Stroke::new(2.0, c(p.border_strong));
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, c(p.border_strong));
    }
    v
}

// ----- fonts -------------------------------------------------------------------

fn install_fonts(ctx: &Context) {
    let mut fonts = egui::FontDefinitions::default();
    let windir = std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into());
    let read = |name: &str| std::fs::read(windir.join("Fonts").join(name)).ok();
    let regular = read("segoeui.ttf");
    let semibold_bytes = read("seguisb.ttf");
    if let Some(bytes) = regular {
        fonts.font_data.insert("segoe".into(), egui::FontData::from_owned(bytes).into());
        if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
            list.insert(0, "segoe".into());
        }
    } else {
        tracing::info!("Segoe UI not found; using egui's default font");
    }
    // Icons are a fallback of the text font, so they mix into labels.
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    let mut semi = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    if let Some(bytes) = semibold_bytes {
        fonts.font_data.insert("segoe-semibold".into(), egui::FontData::from_owned(bytes).into());
        semi.insert(0, "segoe-semibold".into());
    }
    fonts.families.insert(semibold(), semi);
    ctx.set_fonts(fonts);
}

// ----- keyboard focus ring ---------------------------------------------------

fn keyboard_focus_id() -> Id {
    Id::unique("soundbored.theme.keyboard_focus")
}

/// Draw the focus ring around the focused widget, but only while the user is
/// navigating with the keyboard (a mouse click hides it, like `:focus-visible`).
/// Call once per frame, after all widgets.
pub fn paint_focus_ring(ctx: &Context) {
    let (keyboard, pointer) = ctx.input(|i| {
        let keyboard = i.events.iter().any(|e| {
            matches!(
                e,
                egui::Event::Key {
                    key: egui::Key::Tab
                        | egui::Key::ArrowUp
                        | egui::Key::ArrowDown
                        | egui::Key::ArrowLeft
                        | egui::Key::ArrowRight
                        | egui::Key::Home
                        | egui::Key::End,
                    pressed: true,
                    ..
                }
            )
        });
        (keyboard, i.pointer.any_pressed())
    });
    let mut visible = ctx.data(|d| d.get_temp::<bool>(keyboard_focus_id())).unwrap_or(false);
    if keyboard {
        visible = true;
    } else if pointer {
        visible = false;
    }
    ctx.data_mut(|d| d.insert_temp(keyboard_focus_id(), visible));
    if !visible {
        return;
    }
    let Some(id) = ctx.memory(|m| m.focused()) else { return };
    let Some(resp) = ctx.read_response(id) else { return };
    let rect = resp.rect.expand(3.0);
    let painter = ctx.layer_painter(resp.layer_id).with_clip_rect(resp.interact_rect.expand(6.0).union(rect));
    painter.rect_stroke(rect, CornerRadius::same(RADIUS_CONTROL + 3), Stroke::new(2.0, c(pal(ctx).focus)), egui::StrokeKind::Outside);
}

// ----- formatting and legacy helpers -----------------------------------------

/// RGBA app icon (see `src/icon.rs`).
pub fn app_icon(size: u32) -> Vec<u8> {
    crate::icon::rgba(size)
}

pub fn fmt_duration(ms: u64) -> String {
    let secs = ms as f64 / 1000.0;
    if secs < 60.0 { format!("{secs:.1} s") } else { format!("{}:{:02}", (secs / 60.0) as u64, secs as u64 % 60) }
}

/// Coloured dot + label (legacy; new code uses `widgets::status`).
pub fn status(ui: &mut Ui, color: Color32, label: impl Into<egui::WidgetText>) -> Response {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 4.5, color);
        ui.label(label)
    })
    .inner
}

/// Horizontal level meter, 0.0–1.0 (log-ish scale).
pub fn meter(ui: &mut Ui, level: f32, width: f32) {
    crate::ui::widgets::meter(ui, level, width, "Level");
}

pub fn section(ui: &mut Ui, title: &str) {
    ui.add_space(10.0);
    ui.label(egui::RichText::new(title).strong().size(TITLE));
    ui.add_space(2.0);
}

pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    crate::ui::widgets::card(ui, add)
}
