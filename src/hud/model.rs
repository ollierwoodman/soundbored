//! Platform-independent HUD geometry. The Win32 renderer (and future
//! Linux/macOS renderers) only paint what this module lays out.

use crate::config::{HudPosition, OverlayPosition};
use crate::input::keys::{ROW_OFFSETS, SLOT_COUNT, SLOT_ROWS, Slot};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
}

/// Base metrics at scale 1.0 (96 DPI, default text size), in the same
/// points as the main window so the HUD looks like a piece of it.
struct Metrics {
    pad: f32,
    title_h: f32,
    /// Space between the header and the grid, and the grid and the footer.
    section_gap: f32,
    footer_h: f32,
    cell_w: f32,
    gap: f32,
    cell_pad_x: f32,
    cell_pad_top: f32,
    cell_pad_bottom: f32,
    key_line_h: f32,
    key_font: f32,
    name_font: f32,
    title_font: f32,
}

const BASE: Metrics = Metrics {
    pad: 14.0,
    title_h: 28.0,
    section_gap: 10.0,
    footer_h: 22.0,
    cell_w: 78.0,
    gap: 6.0,
    cell_pad_x: 7.0,
    cell_pad_top: 5.0,
    cell_pad_bottom: 6.0,
    key_line_h: 16.0,
    key_font: 13.0,
    name_font: 12.0,
    title_font: 14.0,
};

/// Corner radii and keycap metrics, matching `ui::theme` (dialogs 12,
/// Board keys 8, rows 6, keycaps 5 with a 2-point bottom edge).
const WINDOW_RADIUS: f32 = 12.0;
const CELL_RADIUS: f32 = 8.0;
const ROW_RADIUS: f32 = 6.0;
const KEYCAP_H: f32 = 20.0;
const KEYCAP_RADIUS: f32 = 5.0;
const KEYCAP_FONT: f32 = 11.5;
const LOGO: f32 = 22.0;

/// Clip names get this many lines in a key cell.
pub const NAME_LINES: i32 = 2;
/// Allowed range for the clip-name text size multiplier.
pub const TEXT_SCALE_RANGE: std::ops::RangeInclusive<f32> = 0.7..=2.0;

#[derive(Clone, Debug, PartialEq)]
pub struct HudLayout {
    /// Pixels per point (monitor DPI × HUD size).
    pub scale: f32,
    pub width: i32,
    pub height: i32,
    /// The header row: logo, name, view title, and something on the right.
    pub title: Rect,
    pub footer: Rect,
    pub cells: Vec<(Slot, Rect)>,
    /// Window corner radius.
    pub radius: i32,
    /// Key cell, list row and keycap corner radii.
    pub cell_radius: f32,
    pub row_radius: f32,
    pub keycap_radius: f32,
    /// Keycap height (hints, chord, bound keys in lists); its face is
    /// `keycap_edge` shorter, like the main window's keycaps.
    pub keycap_h: i32,
    pub keycap_edge: i32,
    /// Side of the logo in the header.
    pub logo: i32,
    /// Hairline width (1 px at 100 %).
    pub border: f32,
    /// Font sizes in pixels.
    pub key_font_px: i32,
    pub name_font_px: i32,
    pub title_font_px: i32,
    /// Hints/footer text; doesn't follow the clip-name size.
    pub small_font_px: i32,
    pub keycap_font_px: i32,
    /// Icons drawn from the icon font.
    pub icon_font_px: i32,
    pub cell_pad_x: i32,
    pub cell_pad_top: i32,
    pub key_line_h: i32,
    pub name_line_h: i32,
    /// Small gaps between parts of a line (keycap and its label).
    pub space: i32,
}

/// `scale` = monitor DPI / 96 × user HUD size; `text_scale` sizes clip
/// names. Cells grow to fit [`NAME_LINES`] lines of name text.
pub fn layout(scale: f32, text_scale: f32) -> HudLayout {
    let scale = scale.clamp(0.5, 4.0);
    let ts = text_scale.clamp(*TEXT_SCALE_RANGE.start(), *TEXT_SCALE_RANGE.end());
    let px = |v: f32| (v * scale).round() as i32;

    let name_font = BASE.name_font * ts;
    let name_line_h = (name_font * 1.25).ceil();
    // Bigger text gets wider cells too (half as fast), so it doesn't wrap
    // after a couple of letters.
    let cell_w = BASE.cell_w * (0.5 + 0.5 * ts);
    let cell_h = BASE.cell_pad_top + BASE.key_line_h + NAME_LINES as f32 * name_line_h + BASE.cell_pad_bottom;
    let unit = cell_w + BASE.gap;

    let rows_w =
        SLOT_ROWS.iter().zip(ROW_OFFSETS).map(|(keys, off)| off * unit + keys.len() as f32 * unit - BASE.gap).fold(0.0f32, f32::max);
    let width = BASE.pad * 2.0 + rows_w;
    let grid_top = BASE.pad + BASE.title_h + BASE.section_gap;
    let grid_h = SLOT_ROWS.len() as f32 * (cell_h + BASE.gap) - BASE.gap;
    let footer_top = grid_top + grid_h + BASE.section_gap;
    let height = footer_top + BASE.footer_h + BASE.pad;

    let mut cells = Vec::with_capacity(SLOT_COUNT);
    for slot in Slot::all() {
        let (row, col) = slot.row_col();
        let x = BASE.pad + ROW_OFFSETS[row] * unit + col as f32 * unit;
        let y = grid_top + row as f32 * (cell_h + BASE.gap);
        cells.push((slot, Rect { x: px(x), y: px(y), w: px(cell_w), h: px(cell_h) }));
    }

    HudLayout {
        scale,
        width: px(width),
        height: px(height),
        title: Rect { x: px(BASE.pad), y: px(BASE.pad), w: px(width - 2.0 * BASE.pad), h: px(BASE.title_h) },
        footer: Rect { x: px(BASE.pad), y: px(footer_top), w: px(width - 2.0 * BASE.pad), h: px(BASE.footer_h) },
        cells,
        radius: px(WINDOW_RADIUS),
        cell_radius: CELL_RADIUS * scale,
        row_radius: ROW_RADIUS * scale,
        keycap_radius: KEYCAP_RADIUS * scale,
        keycap_h: px(KEYCAP_H),
        keycap_edge: px(2.0).max(1),
        logo: px(LOGO),
        border: scale.round().max(1.0),
        key_font_px: px(BASE.key_font),
        name_font_px: px(name_font),
        title_font_px: px(BASE.title_font),
        small_font_px: px(12.0),
        keycap_font_px: px(KEYCAP_FONT),
        icon_font_px: px(16.0),
        cell_pad_x: px(BASE.cell_pad_x),
        cell_pad_top: px(BASE.cell_pad_top),
        key_line_h: px(BASE.key_line_h),
        name_line_h: px(name_line_h),
        space: px(6.0),
    }
}

/// Split `text` into two lines that fit `max_w` (as measured by `measure`).
/// Line 1 breaks at the last space that fits, or mid-word when a word (or a
/// name without spaces, e.g. Chinese) is too long. Line 2 holds the rest;
/// the renderer ellipsizes it if it still doesn't fit.
pub fn wrap_two_lines(text: &str, max_w: i32, measure: impl Fn(&str) -> i32) -> (String, String) {
    let text = text.trim();
    if text.is_empty() || measure(text) <= max_w {
        return (text.to_string(), String::new());
    }
    let ends: Vec<usize> = text.char_indices().map(|(i, c)| i + c.len_utf8()).collect();
    // Longest prefix (in chars) that fits; always at least one char.
    let (mut lo, mut hi) = (1usize, ends.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if measure(&text[..ends[mid - 1]]) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let fit_end = ends[lo - 1];
    // Prefer the last space inside the fitting prefix, or right after it.
    let split = if text[fit_end..].starts_with(' ') { Some(fit_end) } else { text[..fit_end].rfind(' ').filter(|&i| i > 0) };
    let (first, rest) = match split {
        Some(i) => (&text[..i], &text[i..]),
        None => (&text[..fit_end], &text[fit_end..]),
    };
    (first.trim_end().to_string(), rest.trim_start().to_string())
}

/// Rows of results the search view shows.
pub const SEARCH_ROWS: usize = 7;

/// Geometry of the HUD in search mode (same window size as the key grid).
#[derive(Clone, Debug, PartialEq)]
pub struct SearchLayout {
    pub width: i32,
    pub height: i32,
    pub title: Rect,
    /// The search field (search view) or the explanation line (feed view).
    pub query: Rect,
    pub rows: Vec<Rect>,
    pub footer: Rect,
    pub radius: i32,
    /// Inner padding of a row or the search field.
    pub pad: i32,
}

pub fn search_layout(scale: f32, text_scale: f32) -> SearchLayout {
    let grid = layout(scale, text_scale);
    let s = scale.clamp(0.5, 4.0);
    let px = |v: f32| (v * s).round() as i32;
    let inner_x = grid.title.x;
    let inner_w = grid.title.w;
    let query = Rect { x: inner_x, y: grid.title.bottom() + px(BASE.section_gap), w: inner_w, h: px(34.0) };
    let top = query.bottom() + px(8.0);
    let bottom = grid.footer.y - px(BASE.section_gap);
    let row_h = (bottom - top) / SEARCH_ROWS as i32;
    let rows = (0..SEARCH_ROWS as i32).map(|i| Rect { x: inner_x, y: top + i * row_h, w: inner_w, h: row_h - px(2.0) }).collect();
    SearchLayout {
        width: grid.width,
        height: grid.height,
        title: grid.title,
        query,
        rows,
        footer: grid.footer,
        radius: grid.radius,
        pad: px(12.0),
    }
}

/// "12s ago", "3m ago", "2h ago".
pub fn age_label(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs}s ago"),
        60..3600 => format!("{}m ago", secs / 60),
        _ => format!("{}h ago", secs / 3600),
    }
}

/// First item to show so that `selected` is visible in a list of `rows`
/// rows (the selection stays on the last row while scrolling down).
pub fn scroll_start(selected: usize, len: usize, rows: usize) -> usize {
    if rows == 0 || len <= rows {
        return 0;
    }
    selected.saturating_sub(rows - 1).min(len - rows)
}

/// Geometry of the corner overlay that lists new player clips.
#[derive(Clone, Debug, PartialEq)]
pub struct OverlayLayout {
    pub width: i32,
    pub height: i32,
    /// Header: icon and "Player clips".
    pub title: Rect,
    pub notice: Option<Rect>,
    pub rows: Vec<Rect>,
    pub hint: Rect,
    pub radius: i32,
    /// Inner padding of a row.
    pub pad: i32,
}

/// `scale` includes the monitor DPI; `text_scale` sizes the clip text.
pub fn overlay_layout(scale: f32, text_scale: f32, rows: usize, notice: bool) -> OverlayLayout {
    let scale = scale.clamp(0.5, 4.0);
    let ts = text_scale.clamp(*TEXT_SCALE_RANGE.start(), *TEXT_SCALE_RANGE.end());
    let px = |v: f32| (v * scale).round() as i32;
    let pad = 12.0;
    let gap = 4.0;
    let width = 340.0 * (0.6 + 0.4 * ts);
    let row_h = (BASE.name_font * ts * 1.25).ceil() + 12.0;
    let title_h = 20.0;
    let hint_h = 18.0;
    let full = |y: f32, h: f32| Rect { x: px(pad), y: px(y), w: px(width - 2.0 * pad), h: px(h) };
    let title = full(pad, title_h);
    let mut y = pad + title_h + 6.0;
    let notice_rect = notice.then(|| {
        let r = full(y, row_h);
        y += row_h + gap;
        r
    });
    let rows = (0..rows)
        .map(|_| {
            let r = full(y, row_h);
            y += row_h + gap;
            r
        })
        .collect();
    let hint = full(y + 2.0, hint_h);
    y += 2.0 + hint_h + pad;
    OverlayLayout { width: px(width), height: px(y), title, notice: notice_rect, rows, hint, radius: px(WINDOW_RADIUS), pad: px(10.0) }
}

/// Top-left corner for the overlay in a monitor's `work` area.
pub fn place_overlay(work: Rect, size: (i32, i32), position: OverlayPosition) -> (i32, i32) {
    let (w, h) = size;
    let margin_x = work.w / 60;
    let margin_y = work.h / 12;
    let left = work.x + margin_x;
    let right = work.right() - w - margin_x;
    let top = work.y + margin_y;
    let middle = work.y + (work.h - h) / 2;
    let bottom = work.bottom() - h - margin_y;
    let (x, y) = match position {
        OverlayPosition::TopLeft => (left, top),
        OverlayPosition::TopRight => (right, top),
        OverlayPosition::Left => (left, middle),
        OverlayPosition::Right => (right, middle),
        OverlayPosition::BottomLeft => (left, bottom),
        OverlayPosition::BottomRight => (right, bottom),
    };
    (x.clamp(work.x, (work.right() - w).max(work.x)), y.clamp(work.y, (work.bottom() - h).max(work.y)))
}

/// Largest scale ≤ `scale` at which the key grid fits in `max_w` pixels
/// (e.g. 96% of the monitor's work area).
pub fn fit_scale(scale: f32, text_scale: f32, max_w: i32) -> f32 {
    let width = layout(scale, text_scale).width;
    if width <= max_w || width <= 0 {
        return scale;
    }
    let mut s = scale * max_w as f32 / width as f32;
    // Rounding can leave it a pixel or two over; nudge down until it fits.
    while s > 0.5 && layout(s, text_scale).width > max_w {
        s *= 0.99;
    }
    s.max(0.5)
}

/// Top-left corner for a HUD of `size` inside a monitor's `work` area.
pub fn place(work: Rect, size: (i32, i32), position: HudPosition) -> (i32, i32) {
    let (w, h) = size;
    let x = work.x + (work.w - w) / 2;
    let y = match position {
        HudPosition::Top => work.y + work.h / 20,
        HudPosition::Center => work.y + (work.h - h) / 2,
        HudPosition::Bottom => work.bottom() - h - work.h / 12,
    };
    (x.max(work.x), y.clamp(work.y, (work.bottom() - h).max(work.y)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_are_inside_and_do_not_overlap() {
        for (scale, ts) in [(1.0, 1.0), (1.5, 1.0), (2.25, 1.0), (1.0, 0.7), (1.5, 2.0)] {
            let l = layout(scale, ts);
            assert_eq!(l.cells.len(), SLOT_COUNT);
            for (_, r) in &l.cells {
                assert!(r.x >= 0 && r.y >= l.title.bottom());
                assert!(r.right() <= l.width && r.bottom() <= l.footer.y);
            }
            for (i, (_, a)) in l.cells.iter().enumerate() {
                for (_, b) in &l.cells[i + 1..] {
                    let overlap = a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom();
                    assert!(!overlap, "{a:?} overlaps {b:?}");
                }
            }
        }
    }

    #[test]
    fn rows_are_staggered_like_a_keyboard() {
        let l = layout(1.0, 1.0);
        let x_of = |name: &str| l.cells[Slot::from_name(name).unwrap().index()].1.x;
        assert!(x_of("1") < x_of("Q") && x_of("Q") < x_of("A") && x_of("A") < x_of("Z"));
        assert!(x_of("`") < x_of("1") && x_of("=") > x_of("0"));
        assert_eq!(l.width, 1240);
        assert_eq!(layout(2.0, 1.0).width, 2480);
    }

    #[test]
    fn search_layout_fits_the_same_window() {
        for (scale, ts) in [(1.0, 1.0), (1.5, 1.0), (2.0, 1.0), (1.0, 0.7), (1.0, 2.0)] {
            let g = layout(scale, ts);
            let s = search_layout(scale, ts);
            assert_eq!((s.width, s.height), (g.width, g.height));
            assert_eq!(s.rows.len(), SEARCH_ROWS);
            assert!(s.query.y >= s.title.bottom());
            assert!(s.rows[0].y >= s.query.bottom());
            assert!(s.rows.windows(2).all(|w| w[0].bottom() <= w[1].y));
            assert!(s.rows.last().unwrap().bottom() <= s.footer.y);
            assert!(s.rows[0].h as f32 >= g.name_font_px as f32 * 1.4, "rows too small: {}", s.rows[0].h);
        }
    }

    #[test]
    fn cells_fit_two_lines_of_name_text_at_any_size() {
        for (scale, ts) in [(1.0, 0.7), (1.0, 1.0), (1.5, 1.4), (1.0, 2.0), (2.0, 2.0)] {
            let l = layout(scale, ts);
            let cell = l.cells[0].1;
            let used = l.cell_pad_top + l.key_line_h + NAME_LINES * l.name_line_h;
            assert!(used <= cell.h, "scale {scale} ts {ts}: {used} > {}", cell.h);
            assert!(l.name_line_h >= l.name_font_px);
        }
        // Bigger text → bigger cells and fonts; HUD grows to match.
        let (small, big) = (layout(1.0, 1.0), layout(1.0, 2.0));
        assert!(big.name_font_px == 2 * small.name_font_px);
        assert!(big.cells[0].1.h > small.cells[0].1.h && big.width > small.width);
        // Out-of-range text scales are clamped.
        assert_eq!(layout(1.0, 9.0), layout(1.0, 2.0));
    }

    /// 10 px per character.
    fn ten(s: &str) -> i32 {
        s.chars().count() as i32 * 10
    }

    #[test]
    fn wraps_at_the_last_space_that_fits() {
        assert_eq!(wrap_two_lines("vine boom", 200, ten), ("vine boom".into(), "".into()));
        assert_eq!(wrap_two_lines("vine boom bass", 100, ten), ("vine boom".into(), "bass".into()));
        // A space exactly at the limit is used too.
        assert_eq!(wrap_two_lines("abcde fghij", 50, ten), ("abcde".into(), "fghij".into()));
        // Whatever doesn't fit on line 2 is left for the renderer to ellipsize.
        assert_eq!(wrap_two_lines("a very long clip title indeed", 70, ten), ("a very".into(), "long clip title indeed".into()));
    }

    #[test]
    fn breaks_long_words_and_unspaced_text_mid_word() {
        assert_eq!(wrap_two_lines("supercalifragilistic", 50, ten), ("super".into(), "califragilistic".into()));
        assert_eq!(wrap_two_lines("老师你好世界", 30, ten), ("老师你".into(), "好世界".into()));
        // Too narrow for even one char: still makes progress.
        assert_eq!(wrap_two_lines("ab", 5, ten), ("a".into(), "b".into()));
        assert_eq!(wrap_two_lines("   ", 50, ten), ("".into(), "".into()));
    }

    #[test]
    fn ages_read_naturally() {
        assert_eq!(age_label(0), "0s ago");
        assert_eq!(age_label(59), "59s ago");
        assert_eq!(age_label(61), "1m ago");
        assert_eq!(age_label(7_300), "2h ago");
    }

    #[test]
    fn scrolling_keeps_the_selection_visible() {
        assert_eq!(scroll_start(0, 3, 7), 0);
        assert_eq!(scroll_start(6, 20, 7), 0);
        assert_eq!(scroll_start(7, 20, 7), 1);
        assert_eq!(scroll_start(19, 20, 7), 13);
        assert_eq!(scroll_start(99, 20, 7), 13);
    }

    #[test]
    fn overlay_rows_stack_inside_the_panel() {
        for (scale, ts, rows, notice) in [(1.0, 1.0, 4, true), (1.5, 2.0, 2, false), (1.0, 0.7, 0, true)] {
            let o = overlay_layout(scale, ts, rows, notice);
            assert_eq!(o.rows.len(), rows);
            let mut boxes: Vec<Rect> = [o.title].into_iter().chain(o.notice).chain(o.rows.iter().copied()).collect();
            boxes.push(o.hint);
            assert!(boxes.windows(2).all(|w| w[0].bottom() <= w[1].y), "{boxes:?}");
            assert!(boxes.iter().all(|r| r.x >= 0 && r.right() <= o.width && r.bottom() <= o.height));
        }
        assert!(overlay_layout(1.0, 2.0, 1, false).width > overlay_layout(1.0, 1.0, 1, false).width);
    }

    #[test]
    fn overlay_sits_in_the_chosen_corner() {
        let work = Rect { x: 0, y: 0, w: 1920, h: 1040 };
        let size = (340, 200);
        let (x, y) = place_overlay(work, size, OverlayPosition::Right);
        assert!(x + 340 <= 1920 && x > 1500 && (y - (1040 - 200) / 2).abs() <= 1);
        let (x, y) = place_overlay(work, size, OverlayPosition::TopLeft);
        assert!(x < 100 && y < 120);
        let (_, y) = place_overlay(work, size, OverlayPosition::BottomRight);
        assert!(y + 200 <= 1040 && y > 700);
        // Too big: stays on screen.
        assert_eq!(place_overlay(Rect { x: 10, y: 10, w: 100, h: 100 }, size, OverlayPosition::BottomRight), (10, 10));
    }

    #[test]
    fn wide_grids_shrink_to_fit_the_monitor() {
        assert_eq!(fit_scale(1.0, 1.0, 1920), 1.0);
        let s = fit_scale(2.0, 2.0, 1843);
        assert!(s < 2.0 && layout(s, 2.0).width <= 1843, "{s}");
        assert!(layout(s, 2.0).width > 1843 - 40, "shrunk too far: {s}");
    }

    #[test]
    fn placement_stays_on_the_monitor() {
        let work = Rect { x: 1920, y: 0, w: 1920, h: 1040 };
        let (x, y) = place(work, (900, 286), HudPosition::Center);
        assert_eq!((x, y), (1920 + 510, 377));
        let (_, top) = place(work, (900, 286), HudPosition::Top);
        let (_, bottom) = place(work, (900, 286), HudPosition::Bottom);
        assert!(top < y && y < bottom && bottom + 286 <= 1040);
        // Too big: clamp to the work area's corner.
        assert_eq!(place(Rect { x: 0, y: 0, w: 800, h: 200 }, (900, 286), HudPosition::Center), (0, 0));
    }
}
