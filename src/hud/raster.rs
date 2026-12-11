//! A tiny anti-aliased rasteriser for the HUD's shapes (rounded rectangles,
//! keycaps, selection bars) on a 32-bit BGRA pixel buffer, so the HUD's
//! corners and edges are as smooth as the egui window's. Text is drawn on top
//! by the platform renderer.
//!
//! Platform-independent: the Win32 renderer hands it the bits of a DIB
//! section; other renderers can hand it any top-down BGRA buffer.

use super::model::Rect;
use crate::palette::Rgb;

/// A rectangle in pixels; fractional edges are anti-aliased.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> RectF {
        RectF { x, y, w, h }
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    /// Smaller on every side by `d` (bigger when `d` is negative).
    pub fn shrink(self, d: f32) -> RectF {
        RectF::new(self.x + d, self.y + d, (self.w - 2.0 * d).max(0.0), (self.h - 2.0 * d).max(0.0))
    }
}

impl From<Rect> for RectF {
    fn from(r: Rect) -> RectF {
        RectF::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32)
    }
}

/// Signed distance from (`px`, `py`) to the edge of a rounded rectangle:
/// negative inside, positive outside.
fn rounded_rect_sdf(px: f32, py: f32, r: RectF, radius: f32) -> f32 {
    let (hw, hh) = (r.w / 2.0, r.h / 2.0);
    let rad = radius.min(hw).min(hh).max(0.0);
    let qx = (px - r.x - hw).abs() - (hw - rad);
    let qy = (py - r.y - hh).abs() - (hh - rad);
    let (ox, oy) = (qx.max(0.0), qy.max(0.0));
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - rad
}

/// How much of a pixel at signed distance `d` is covered (0–1).
fn coverage(d: f32) -> f32 {
    (0.5 - d).clamp(0.0, 1.0)
}

/// How much of the pixel column/row `[p, p + 1)` lies inside `[lo, hi)`.
fn span_coverage(p: f32, lo: f32, hi: f32) -> f32 {
    ((p + 1.0).min(hi) - p.max(lo)).clamp(0.0, 1.0)
}

/// Draws into a top-down BGRA buffer, `w` × `h` pixels.
pub struct Canvas<'a> {
    px: &'a mut [u8],
    w: usize,
    h: usize,
}

impl<'a> Canvas<'a> {
    pub fn new(px: &'a mut [u8], w: usize, h: usize) -> Canvas<'a> {
        assert!(px.len() >= w * h * 4, "buffer too small for {w}×{h}");
        Canvas { px, w, h }
    }

    /// Fill everything with `color`, fully opaque.
    pub fn clear(&mut self, color: Rgb) {
        for p in self.px.as_chunks_mut::<4>().0.iter_mut().take(self.w * self.h) {
            *p = [color.2, color.1, color.0, 255];
        }
    }

    /// The colour at (`x`, `y`) as RGB.
    pub fn rgb_at(&self, x: usize, y: usize) -> Rgb {
        let i = (y * self.w + x) * 4;
        Rgb(self.px[i + 2], self.px[i + 1], self.px[i])
    }

    /// A rounded rectangle filled with `fill` (if any), with a `stroke` of
    /// (width, colour) along the inside of its edge (if any).
    pub fn round_rect(&mut self, r: RectF, radius: f32, fill: Option<Rgb>, stroke: Option<(f32, Rgb)>) {
        self.shape(r, radius, fill, stroke, None);
    }

    /// Only the part of a filled rounded rectangle inside `clip`: a bar that
    /// follows the rounded corners of a bigger shape (the selection marker).
    pub fn round_rect_clipped(&mut self, r: RectF, radius: f32, fill: Rgb, clip: RectF) {
        self.shape(r, radius, Some(fill), None, Some(clip));
    }

    fn shape(&mut self, r: RectF, radius: f32, fill: Option<Rgb>, stroke: Option<(f32, Rgb)>, clip: Option<RectF>) {
        if r.w <= 0.0 || r.h <= 0.0 {
            return;
        }
        let bounds = clip.map_or(r, |c| {
            let (x0, y0) = (r.x.max(c.x), r.y.max(c.y));
            RectF::new(x0, y0, (r.right().min(c.right()) - x0).max(0.0), (r.bottom().min(c.bottom()) - y0).max(0.0))
        });
        let x0 = bounds.x.floor().max(0.0) as usize;
        let y0 = bounds.y.floor().max(0.0) as usize;
        let x1 = (bounds.right().ceil().max(0.0) as usize).min(self.w);
        let y1 = (bounds.bottom().ceil().max(0.0) as usize).min(self.h);
        // Pixels well inside the fill (inside the stroke) need no edge maths.
        let rad = radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
        let (core, core_rad) = match stroke {
            Some((w, _)) => (r.shrink(w), (rad - w).max(0.0)),
            None => (r, rad),
        };
        let fill_px = fill.map(|c| [c.2, c.1, c.0]);
        for y in y0..y1 {
            let (solid_lo, solid_hi) = if clip.is_none() { solid_span(core, core_rad, y) } else { (0, 0) };
            let cy = y as f32 + 0.5;
            let clip_y = clip.map_or(1.0, |c| span_coverage(y as f32, c.y, c.bottom()));
            let row = y * self.w;
            let mut x = x0;
            while x < x1 {
                if x >= solid_lo && x < solid_hi {
                    let end = solid_hi.min(x1);
                    if let Some(f) = fill_px {
                        for px in self.px[(row + x) * 4..(row + end) * 4].as_chunks_mut::<4>().0 {
                            px[..3].copy_from_slice(&f);
                        }
                    }
                    x = end;
                    continue;
                }
                let d = rounded_rect_sdf(x as f32 + 0.5, cy, r, radius);
                let clip_a = clip.map_or(1.0, |c| span_coverage(x as f32, c.x, c.right())) * clip_y;
                let outer = coverage(d) * clip_a;
                if outer > 0.0 {
                    let inner = stroke.map_or(outer, |(w, _)| coverage(d + w) * clip_a);
                    let i = (row + x) * 4;
                    let dst = [self.px[i + 2] as f32, self.px[i + 1] as f32, self.px[i] as f32];
                    let fill_c = fill.map_or(dst, |c| [c.0 as f32, c.1 as f32, c.2 as f32]);
                    let stroke_c = stroke.map_or(fill_c, |(_, c)| [c.0 as f32, c.1 as f32, c.2 as f32]);
                    let out: [f32; 3] = std::array::from_fn(|k| dst[k] * (1.0 - outer) + stroke_c[k] * (outer - inner) + fill_c[k] * inner);
                    self.px[i + 2] = to_u8(out[0]);
                    self.px[i + 1] = to_u8(out[1]);
                    self.px[i] = to_u8(out[2]);
                }
                x += 1;
            }
        }
    }

    /// Draw a straight-alpha RGBA image (`iw` × `ih`) with its top-left at
    /// (`x`, `y`), blended over what's there.
    pub fn blit_rgba(&mut self, x: i32, y: i32, iw: usize, ih: usize, rgba: &[u8]) {
        for sy in 0..ih {
            let dy = y + sy as i32;
            if dy < 0 || dy as usize >= self.h {
                continue;
            }
            for sx in 0..iw {
                let dx = x + sx as i32;
                if dx < 0 || dx as usize >= self.w {
                    continue;
                }
                let s = &rgba[(sy * iw + sx) * 4..][..4];
                let a = s[3] as f32 / 255.0;
                if a <= 0.0 {
                    continue;
                }
                let i = (dy as usize * self.w + dx as usize) * 4;
                for (k, ch) in [2usize, 1, 0].into_iter().enumerate() {
                    self.px[i + ch] = to_u8(self.px[i + ch] as f32 * (1.0 - a) + s[k] as f32 * a);
                }
            }
        }
    }

    /// Make everything outside the rounded rectangle `r` transparent (with
    /// smooth edges) and premultiply colours by alpha, as per-pixel-alpha
    /// windows expect. Everything inside becomes fully opaque, whatever the
    /// text renderer left in the alpha channel.
    pub fn mask_premultiplied(&mut self, r: RectF, radius: f32) {
        let rad = radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
        for y in 0..self.h {
            let (solid_lo, solid_hi) = solid_span(r, rad, y);
            let row = y * self.w;
            let mut x = 0;
            while x < self.w {
                if x >= solid_lo && x < solid_hi {
                    for px in self.px[(row + x) * 4..(row + solid_hi) * 4].as_chunks_mut::<4>().0 {
                        px[3] = 255;
                    }
                    x = solid_hi;
                    continue;
                }
                let a = coverage(rounded_rect_sdf(x as f32 + 0.5, y as f32 + 0.5, r, radius));
                let i = (row + x) * 4;
                for ch in 0..3 {
                    self.px[i + ch] = to_u8(self.px[i + ch] as f32 * a);
                }
                self.px[i + 3] = to_u8(a * 255.0);
                x += 1;
            }
        }
    }
}

/// A non-negative channel value, rounded (cheaper than `f32::round`, which
/// is a library call on some targets).
fn to_u8(v: f32) -> u8 {
    (v + 0.5) as u8
}

/// The pixel columns `lo..hi` of row `y` that a rounded rectangle covers
/// completely, so they need no anti-aliasing (empty if none). `radius` must
/// already be clamped to the rectangle.
fn solid_span(r: RectF, radius: f32, y: usize) -> (usize, usize) {
    let (top, bottom) = (y as f32, y as f32 + 1.0);
    if top < r.y || bottom > r.bottom() {
        return (0, 0);
    }
    // Between the corners the whole width is solid; level with a corner,
    // only the part between the corners.
    let inset = if top >= r.y + radius && bottom <= r.bottom() - radius { 0.0 } else { radius };
    let lo = (r.x + inset).ceil().max(0.0);
    let hi = (r.right() - inset).floor().max(0.0);
    if hi > lo { (lo as usize, hi as usize) } else { (0, 0) }
}

/// Premultiplied BGRA → straight RGBA (for previews and PNGs).
pub fn bgra_premultiplied_to_rgba(px: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(px.len());
    for p in px.as_chunks::<4>().0 {
        let a = p[3];
        let un = |c: u8| if a == 0 { 0 } else { ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8 };
        out.extend_from_slice(&[un(p[2]), un(p[1]), un(p[0]), a]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const BG: Rgb = Rgb(0, 0, 0);
    const RED: Rgb = Rgb(255, 0, 0);
    const BLUE: Rgb = Rgb(0, 0, 255);

    fn canvas(w: usize, h: usize) -> Vec<u8> {
        vec![0u8; w * h * 4]
    }

    #[test]
    fn fills_the_inside_and_leaves_the_outside() {
        let mut buf = canvas(20, 20);
        let mut c = Canvas::new(&mut buf, 20, 20);
        c.clear(BG);
        c.round_rect(RectF::new(2.0, 2.0, 16.0, 16.0), 4.0, Some(RED), None);
        assert_eq!(c.rgb_at(10, 10), RED);
        assert_eq!(c.rgb_at(0, 0), BG);
        assert_eq!(c.rgb_at(19, 10), BG);
        // The corner pixel is cut off by the radius, and smoothed.
        assert_eq!(c.rgb_at(2, 2), BG);
        let edge = c.rgb_at(3, 3).0;
        assert!(edge > 0 && edge < 255, "anti-aliased corner: {edge}");
    }

    #[test]
    fn strokes_sit_inside_the_edge() {
        let mut buf = canvas(20, 20);
        let mut c = Canvas::new(&mut buf, 20, 20);
        c.clear(BG);
        c.round_rect(RectF::new(2.0, 2.0, 16.0, 16.0), 0.0, Some(RED), Some((2.0, BLUE)));
        assert_eq!(c.rgb_at(2, 10), BLUE);
        assert_eq!(c.rgb_at(3, 10), BLUE);
        assert_eq!(c.rgb_at(4, 10), RED);
        assert_eq!(c.rgb_at(1, 10), BG);
        // Outline only: the inside keeps what was there.
        c.clear(BG);
        c.round_rect(RectF::new(2.0, 2.0, 16.0, 16.0), 3.0, None, Some((1.0, BLUE)));
        assert_eq!(c.rgb_at(10, 10), BG);
        assert_eq!(c.rgb_at(2, 10), BLUE);
    }

    #[test]
    fn clipped_bars_follow_the_shape() {
        let mut buf = canvas(20, 20);
        let mut c = Canvas::new(&mut buf, 20, 20);
        c.clear(BG);
        let row = RectF::new(0.0, 0.0, 20.0, 20.0);
        c.round_rect_clipped(row, 6.0, BLUE, RectF::new(0.0, 0.0, 3.0, 20.0));
        assert_eq!(c.rgb_at(1, 10), BLUE);
        assert_eq!(c.rgb_at(4, 10), BG, "clipped at x = 3");
        assert_eq!(c.rgb_at(0, 0), BG, "rounded like the row");
    }

    #[test]
    fn mask_makes_corners_transparent_and_premultiplies() {
        let mut buf = canvas(10, 10);
        let mut c = Canvas::new(&mut buf, 10, 10);
        c.clear(Rgb(200, 100, 50));
        c.mask_premultiplied(RectF::new(0.0, 0.0, 10.0, 10.0), 4.0);
        let at = |x: usize, y: usize| &buf[(y * 10 + x) * 4..][..4];
        assert_eq!(at(5, 5), &[50, 100, 200, 255]);
        assert_eq!(at(0, 0)[3], 0);
        let rgba = bgra_premultiplied_to_rgba(&buf);
        assert_eq!(&rgba[(5 * 10 + 5) * 4..][..4], &[200, 100, 50, 255]);
    }

    /// The solid-span shortcut must paint exactly what the per-pixel edge
    /// maths would.
    #[test]
    fn fast_path_matches_the_per_pixel_reference() {
        let (w, h) = (40usize, 30usize);
        let base = Rgb(10, 20, 30);
        let cases = [
            (RectF::new(2.3, 1.7, 33.1, 25.4), 6.0, Some(RED), Some((1.5, BLUE))),
            (RectF::new(0.0, 0.0, 40.0, 30.0), 12.0, None, Some((2.0, BLUE))),
            (RectF::new(5.0, 5.0, 10.0, 8.0), 20.0, Some(RED), None),
            (RectF::new(4.5, 3.5, 20.0, 20.0), 1.0, Some(RED), Some((4.0, BLUE))),
        ];
        for (r, radius, fill, stroke) in cases {
            let mut buf = canvas(w, h);
            let mut c = Canvas::new(&mut buf, w, h);
            c.clear(base);
            c.round_rect(r, radius, fill, stroke);
            for y in 0..h {
                for x in 0..w {
                    let d = rounded_rect_sdf(x as f32 + 0.5, y as f32 + 0.5, r, radius);
                    let outer = coverage(d);
                    let inner = stroke.map_or(outer, |(sw, _)| coverage(d + sw));
                    let f = fill.unwrap_or(base);
                    let s = stroke.map_or(f, |(_, c)| c);
                    let ch = |b: u8, s: u8, f: u8| to_u8(b as f32 * (1.0 - outer) + s as f32 * (outer - inner) + f as f32 * inner);
                    let want = Rgb(ch(base.0, s.0, f.0), ch(base.1, s.1, f.1), ch(base.2, s.2, f.2));
                    assert_eq!(c.rgb_at(x, y), want, "{r:?} at ({x}, {y})");
                }
            }
            // And the mask.
            let mut c = Canvas::new(&mut buf, w, h);
            c.mask_premultiplied(r, radius);
            for y in 0..h {
                for x in 0..w {
                    let a = to_u8(coverage(rounded_rect_sdf(x as f32 + 0.5, y as f32 + 0.5, r, radius)) * 255.0);
                    assert_eq!(buf[(y * w + x) * 4 + 3], a, "mask {r:?} at ({x}, {y})");
                }
            }
        }
    }

    #[test]
    fn blits_with_alpha() {
        let mut buf = canvas(4, 4);
        let mut c = Canvas::new(&mut buf, 4, 4);
        c.clear(BG);
        let img = [255, 0, 0, 255, 255, 0, 0, 128, 0, 0, 255, 0, 0, 0, 255, 255];
        c.blit_rgba(1, 1, 2, 2, &img);
        assert_eq!(c.rgb_at(1, 1), RED);
        assert_eq!(c.rgb_at(2, 1), Rgb(128, 0, 0));
        assert_eq!(c.rgb_at(1, 2), BG, "transparent pixels are skipped");
        assert_eq!(c.rgb_at(2, 2), BLUE);
        // Off the edge: clipped, no panic.
        c.blit_rgba(3, 3, 2, 2, &img);
        c.blit_rgba(-1, -1, 2, 2, &img);
    }
}
