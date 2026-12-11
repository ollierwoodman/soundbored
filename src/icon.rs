// The app icon, drawn procedurally. Shared with `build.rs` via `include!`,
// so it must stay dependency-free.
//
// A bored emoji: a yellow face rolling its eyes, with a sound wave for a
// mouth ("sound" + "bored"), drawn in the same dark brown as the pupils.

type Rgb = [f32; 3];
type Point = (f32, f32);

const FACE_TOP: Rgb = [1.0, 0.882, 0.373]; // #FFE15F
const FACE_BOTTOM: Rgb = [0.976, 0.706, 0.192]; // #F9B431
const OUTLINE: Rgb = [0.835, 0.553, 0.106]; // #D58D1B
const INK: Rgb = [0.333, 0.196, 0.071]; // #553212
const EYE: Rgb = [1.0, 1.0, 1.0];

/// "Source over" a straight-alpha colour onto `dst` (straight alpha).
fn over(dst: &mut [f32; 4], c: Rgb, a: f32) {
    if a <= 0.0 {
        return;
    }
    let out_a = a + dst[3] * (1.0 - a);
    for i in 0..3 {
        dst[i] = (c[i] * a + dst[i] * dst[3] * (1.0 - a)) / out_a;
    }
    dst[3] = out_a;
}

/// Coverage of a filled shape from its signed distance (negative inside).
fn fill(d: f32) -> f32 {
    (0.5 - d).clamp(0.0, 1.0)
}

/// Coverage of a stroke of width `w` along a curve at distance `d`.
fn stroke(d: f32, w: f32) -> f32 {
    (w / 2.0 + 0.5 - d.abs()).clamp(0.0, 1.0)
}

/// Approximate signed distance to an axis-aligned ellipse.
fn ellipse(px: f32, py: f32, cx: f32, cy: f32, rx: f32, ry: f32) -> f32 {
    let k = (((px - cx) / rx).powi(2) + ((py - cy) / ry).powi(2)).sqrt();
    (k - 1.0) * rx.min(ry)
}

/// One bar of the sound-wave mouth (a box; rounded ends at large sizes).
struct Bar {
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
}

/// Bars for a voice-note style wave: thin, with a sharp peak in the middle
/// and uneven heights either side (an even ramp reads as a grille). Whole
/// pixels and odd heights at small sizes, so every bar shares one centre
/// row and the gaps stay visible.
fn wave_bars(s: f32, max_h: f32, cy: f32) -> (Vec<Bar>, f32) {
    let crisp = s <= 48.0;
    // (bar width, gap, profile) per size range.
    let (w, gap, profile): (f32, f32, &[f32]) = if s <= 20.0 {
        (1.0, 1.0, &[0.45, 0.75, 1.0, 0.75, 0.45])
    } else if s <= 28.0 {
        (1.0, 1.0, &[0.2, 0.55, 0.35, 1.0, 0.35, 0.55, 0.2])
    } else if s <= 40.0 {
        (1.0, 1.0, &[0.15, 0.4, 0.7, 0.4, 1.0, 0.4, 0.7, 0.4, 0.15])
    } else if s <= 56.0 {
        (2.0, 1.0, &[0.15, 0.4, 0.7, 0.4, 1.0, 0.4, 0.7, 0.4, 0.15])
    } else {
        let w = (s * 0.027).round();
        (w, (w * 0.8).round(), &[0.14, 0.35, 0.62, 0.4, 0.8, 1.0, 0.8, 0.4, 0.62, 0.35, 0.14])
    };
    let n = profile.len() as f32;
    let total = n * (w + gap) - gap;
    let left0 = (0.5 * s - total / 2.0).round();
    let cy = if crisp { cy.floor() + 0.5 } else { cy };
    let bars = profile
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let mut h = max_h * f;
            if crisp {
                h = (2.0 * ((h - 1.0) / 2.0).round() + 1.0).max(1.0);
            } else {
                h = h.max(w);
            }
            let left = left0 + i as f32 * (w + gap);
            Bar { left, right: left + w, top: cy - h / 2.0, bottom: cy + h / 2.0 }
        })
        .collect();
    (bars, if crisp { 0.0 } else { w / 2.0 })
}

/// Signed distance to a box with rounded corners.
fn rounded_box(p: Point, b: &Bar, radius: f32) -> f32 {
    let (cx, cy) = ((b.left + b.right) / 2.0, (b.top + b.bottom) / 2.0);
    let (hx, hy) = ((b.right - b.left) / 2.0, (b.bottom - b.top) / 2.0);
    let r = radius.min(hx).min(hy);
    let qx = (p.0 - cx).abs() - hx + r;
    let qy = (p.1 - cy).abs() - hy + r;
    (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r
}

/// RGBA icon, `size`×`size`.
pub fn rgba(size: u32) -> Vec<u8> {
    let s = size as f32;
    // Lines never get thinner than about a pixel, so small sizes stay legible.
    let line = |frac: f32, min: f32| (s * frac).max(min);
    let (cx, cy, r) = (0.5 * s, 0.5 * s, 0.47 * s);
    let outline_w = line(0.035, 1.0);
    // At tiny sizes eye outlines would swallow the whites: drop them, make
    // the eyes a bit bigger, and centre them on pixels.
    let small = s <= 24.0;
    let eye_line_w = if small { 0.0 } else { line(0.022, 0.9) };
    let snap = |v: f32| if small { v.floor() + 0.5 } else { v };
    let eyes = [(snap(0.335 * s), snap(0.4 * s)), (snap(0.665 * s), snap(0.4 * s))];
    let (eye_rx, eye_ry) = if small { (0.135 * s, 0.16 * s) } else { (0.115 * s, 0.135 * s) };
    let pupil_r = if small { 0.075 * s } else { 0.068 * s };
    // Tall at small sizes (it has to carry the icon), calmer when big.
    let wave_h = if s <= 48.0 { 0.4 * s } else { 0.3 * s };
    let (bars, bar_radius) = wave_bars(s, wave_h, 0.73 * s);

    let mut px = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let p = (x as f32 + 0.5, y as f32 + 0.5);
            let mut c = [0.0f32; 4];

            // Face: vertical gradient, darker rim.
            let d_face = ((p.0 - cx).powi(2) + (p.1 - cy).powi(2)).sqrt() - r;
            let t = (p.1 / s).clamp(0.0, 1.0);
            let face: Rgb = std::array::from_fn(|i| FACE_TOP[i] * (1.0 - t) + FACE_BOTTOM[i] * t);
            over(&mut c, face, fill(d_face));
            over(&mut c, OUTLINE, stroke(d_face + outline_w / 2.0, outline_w) * fill(d_face));

            // Eyes rolled up: pupils pressed against the top of the whites.
            for &(ex, ey) in &eyes {
                let d_eye = ellipse(p.0, p.1, ex, ey, eye_rx, eye_ry);
                over(&mut c, EYE, fill(d_eye));
                let pupil_y = ey - eye_ry + pupil_r * 0.8;
                let d_pupil = ((p.0 - ex).powi(2) + (p.1 - pupil_y).powi(2)).sqrt() - pupil_r;
                over(&mut c, INK, fill(d_pupil) * fill(d_eye));
                if eye_line_w > 0.0 {
                    over(&mut c, INK, stroke(d_eye, eye_line_w));
                }
            }

            // Sound-wave mouth.
            let d_mouth = bars.iter().map(|b| rounded_box(p, b, bar_radius)).fold(f32::MAX, f32::min);
            over(&mut c, INK, fill(d_mouth));

            let i = ((y * size + x) * 4) as usize;
            for k in 0..3 {
                px[i + k] = (c[k].clamp(0.0, 1.0) * 255.0).round() as u8;
            }
            px[i + 3] = (c[3].clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    px
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_face_with_transparent_corners() {
        for size in [16u32, 32, 256] {
            let px = rgba(size);
            let at = |x: u32, y: u32| &px[((y * size + x) * 4) as usize..((y * size + x) * 4 + 4) as usize];
            assert_eq!(at(0, 0)[3], 0, "corner is transparent at {size}");
            assert_eq!(at(size / 2, size / 2)[3], 255, "centre is opaque at {size}");
            // The forehead is yellow (red and green high, blue low).
            let f = at(size / 2, size / 6);
            assert!(f[0] > 200 && f[1] > 150 && f[2] < 140, "{f:?} at {size}");
        }
        // Save previews: SOUNDBORED_HUD_PNG=<dir> cargo test icon
        if let Some(dir) = std::env::var_os("SOUNDBORED_HUD_PNG") {
            for size in [16u32, 24, 32, 48, 256] {
                let path = std::path::Path::new(&dir).join(format!("icon_{size}.png"));
                image::save_buffer(&path, &rgba(size), size, size, image::ColorType::Rgba8).unwrap();
            }
        }
    }
}
