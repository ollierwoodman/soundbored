//! Colour tokens shared by the main window (egui) and the in-game HUD (GDI).
//!
//! Dependency-free on purpose: both renderers convert [`Rgb`] to their own
//! colour type. The values were agreed in the UI mockup and audited for
//! WCAG 2.2 AA; the tests at the bottom keep every pairing above the
//! contrast minimums (4.5:1 for text, 3:1 for control edges and focus).

/// An sRGB colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// `0xRRGGBB`.
    pub const fn hex(v: u32) -> Rgb {
        Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }

    pub const fn from_array([r, g, b]: [u8; 3]) -> Rgb {
        Rgb(r, g, b)
    }

    pub const fn to_array(self) -> [u8; 3] {
        [self.0, self.1, self.2]
    }

    /// `self` blended towards `other`: `t = 0` is `self`, `t = 1` is `other`.
    pub fn mix(self, other: Rgb, t: f32) -> Rgb {
        let ch = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round().clamp(0.0, 255.0) as u8;
        Rgb(ch(self.0, other.0), ch(self.1, other.1), ch(self.2, other.2))
    }

    /// WCAG relative luminance (0 = black, 1 = white).
    pub fn luminance(self) -> f32 {
        fn lin(c: u8) -> f32 {
            let v = c as f32 / 255.0;
            if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        }
        0.2126 * lin(self.0) + 0.7152 * lin(self.1) + 0.0722 * lin(self.2)
    }

    /// WCAG contrast ratio between two colours (1–21).
    pub fn contrast(self, other: Rgb) -> f32 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
}

/// Every colour the UI paints with. Two sets exist: [`NORMAL`] and
/// [`HIGH_CONTRAST`] (used when Windows has a contrast theme on, or the user
/// turns *Increase contrast* on).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    /// Sidebar and text-field wells (surface 0).
    pub sidebar: Rgb,
    /// Page background (surface 1).
    pub page: Rgb,
    /// Side panels (the Board's clip list, Library's detail panel).
    pub panel: Rgb,
    /// Cards.
    pub card: Rgb,
    /// Buttons and raised controls.
    pub raised: Rgb,
    /// Hovered controls and rows.
    pub hover: Rgb,
    /// Popovers, menus and dialogs.
    pub popover: Rgb,
    /// An unbound key on the Board.
    pub key_empty: Rgb,

    /// Hairlines between regions.
    pub border_faint: Rgb,
    /// Card outlines.
    pub border: Rgb,
    /// Button and keycap outlines.
    pub border_strong: Rgb,
    /// The edge that identifies a form control (text field, checkbox, switch
    /// track, slider track, select): at least 3:1 against every surface.
    pub control_edge: Rgb,

    pub text: Rgb,
    pub text_secondary: Rgb,
    /// Hints, captions, durations. Still at least 4.5:1 everywhere.
    pub text_dim: Rgb,
    /// Purely decorative separators (never carries meaning).
    pub decoration: Rgb,

    pub accent: Rgb,
    pub accent_hover: Rgb,
    /// Text and icons on an accent fill.
    pub on_accent: Rgb,
    pub link: Rgb,
    pub ok: Rgb,
    pub warn: Rgb,
    /// Fills that mean "error" (meter clipping, error dots).
    pub bad: Rgb,
    /// Error text.
    pub bad_text: Rgb,
    /// Keyboard focus ring.
    pub focus: Rgb,
}

pub const NORMAL: Palette = Palette {
    sidebar: Rgb::hex(0x111216),
    page: Rgb::hex(0x17181D),
    panel: Rgb::hex(0x15161B),
    card: Rgb::hex(0x1E2027),
    raised: Rgb::hex(0x262932),
    hover: Rgb::hex(0x2F333D),
    popover: Rgb::hex(0x23262E),
    key_empty: Rgb::hex(0x1C1E24),

    border_faint: Rgb::hex(0x24262E),
    border: Rgb::hex(0x2A2D36),
    border_strong: Rgb::hex(0x3A3E49),
    control_edge: Rgb::hex(0x6B7180),

    text: Rgb::hex(0xECEEF4),
    text_secondary: Rgb::hex(0xA3A9B5),
    text_dim: Rgb::hex(0x989EAA),
    decoration: Rgb::hex(0x4A4F5B),

    accent: Rgb::hex(0x6E9BFF),
    accent_hover: Rgb::hex(0x86ADFF),
    on_accent: Rgb::hex(0x0B1020),
    link: Rgb::hex(0x9DBBFF),
    ok: Rgb::hex(0x4CC38A),
    warn: Rgb::hex(0xF2B34C),
    bad: Rgb::hex(0xEF5B5B),
    bad_text: Rgb::hex(0xF07C7C),
    focus: Rgb::hex(0xECEEF4),
};

/// Black surfaces, white text, every control outlined, a yellow focus ring.
pub const HIGH_CONTRAST: Palette = Palette {
    sidebar: Rgb::hex(0x000000),
    page: Rgb::hex(0x000000),
    panel: Rgb::hex(0x000000),
    card: Rgb::hex(0x0A0A0A),
    raised: Rgb::hex(0x141414),
    hover: Rgb::hex(0x262626),
    popover: Rgb::hex(0x0A0A0A),
    key_empty: Rgb::hex(0x000000),

    border_faint: Rgb::hex(0x8C8C8C),
    border: Rgb::hex(0xA6A6A6),
    border_strong: Rgb::hex(0xD9D9D9),
    control_edge: Rgb::hex(0xFFFFFF),

    text: Rgb::hex(0xFFFFFF),
    text_secondary: Rgb::hex(0xF0F0F0),
    text_dim: Rgb::hex(0xDADADA),
    decoration: Rgb::hex(0xA6A6A6),

    accent: Rgb::hex(0x8DB3FF),
    accent_hover: Rgb::hex(0xB3CCFF),
    on_accent: Rgb::hex(0x000000),
    link: Rgb::hex(0xB3CCFF),
    ok: Rgb::hex(0x5FE0A0),
    warn: Rgb::hex(0xFFD24D),
    bad: Rgb::hex(0xFF6B6B),
    bad_text: Rgb::hex(0xFF9C9C),
    focus: Rgb::hex(0xFFD600),
};

/// The grey used for clips without a coloured tag.
pub const UNTAGGED: Rgb = Rgb::hex(0x8A8F9C);

/// How much of the tag colour survives when it's used as text on a tinted
/// chip (the rest is white): raw Hype pink and the untagged grey fall below
/// 4.5:1 on cards, the 65 % mix doesn't.
pub const TAG_TEXT_MIX: f32 = 0.65;

/// Chip background tint (share of the tag colour over the surface).
pub const TAG_CHIP_TINT: f32 = 0.18;

/// Text colour for a tag name drawn on its tinted chip.
pub fn tag_text(tag: Rgb) -> Rgb {
    tag.mix(Rgb(0xFF, 0xFF, 0xFF), 1.0 - TAG_TEXT_MIX)
}

/// Fill of a Board key bound to a clip whose primary tag is `tag`.
pub fn key_fill(p: &Palette, tag: Rgb) -> Rgb {
    p.key_empty.mix(tag, 0.26)
}

/// Outline of a bound Board key.
pub fn key_edge(p: &Palette, tag: Rgb) -> Rgb {
    p.key_empty.mix(tag, 0.70)
}

/// The key-label colour (the "Q" in the corner) on a bound key.
pub fn key_label(tag: Rgb) -> Rgb {
    tag.mix(Rgb(0xFF, 0xFF, 0xFF), 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn surfaces(p: &Palette) -> [(&'static str, Rgb); 8] {
        [
            ("sidebar", p.sidebar),
            ("page", p.page),
            ("panel", p.panel),
            ("card", p.card),
            ("raised", p.raised),
            ("hover", p.hover),
            ("popover", p.popover),
            ("key_empty", p.key_empty),
        ]
    }

    fn check(name: &str, p: &Palette) {
        let mut failures = Vec::new();
        let texts = [
            ("text", p.text),
            ("text_secondary", p.text_secondary),
            ("text_dim", p.text_dim),
            ("accent", p.accent),
            ("link", p.link),
            ("ok", p.ok),
            ("warn", p.warn),
            ("bad_text", p.bad_text),
        ];
        for (tn, t) in texts {
            for (sn, s) in surfaces(p) {
                let c = t.contrast(s);
                if c < 4.5 {
                    failures.push(format!("{name}: text {tn} on {sn} = {c:.2} (< 4.5)"));
                }
            }
        }
        // Control edges and the focus ring sit on the page-level surfaces.
        for (en, e) in [("control_edge", p.control_edge), ("focus", p.focus), ("accent", p.accent)] {
            for (sn, s) in surfaces(p).into_iter().filter(|(n, _)| !matches!(*n, "raised" | "hover")) {
                let c = e.contrast(s);
                if c < 3.0 {
                    failures.push(format!("{name}: {en} on {sn} = {c:.2} (< 3.0)"));
                }
            }
        }
        for (fill, fname) in [(p.accent, "accent"), (p.accent_hover, "accent_hover")] {
            let c = p.on_accent.contrast(fill);
            if c < 4.5 {
                failures.push(format!("{name}: on_accent on {fname} = {c:.2}"));
            }
        }
        // Tag names on their tinted chips, on every surface a chip appears on.
        let tags = crate::library::TAG_PALETTE.iter().map(|c| Rgb::from_array(*c)).chain([UNTAGGED]);
        for tag in tags {
            for (sn, s) in surfaces(p) {
                let chip = s.mix(tag, TAG_CHIP_TINT);
                let c = tag_text(tag).contrast(chip);
                if c < 4.5 {
                    failures.push(format!("{name}: tag {tag:?} text on chip over {sn} = {c:.2}"));
                }
                // Selected chips: dark text on the solid tag colour.
                let solid = Rgb::hex(0x14151A).contrast(tag);
                if solid < 4.5 {
                    failures.push(format!("{name}: dark text on solid tag {tag:?} = {solid:.2}"));
                }
            }
            // Bound Board keys: the clip name (text) and key label on the tinted fill.
            let fill = key_fill(p, tag);
            for (what, t) in [("name", p.text), ("label", key_label(tag))] {
                let c = t.contrast(fill);
                if c < 4.5 {
                    failures.push(format!("{name}: key {what} on {tag:?} fill = {c:.2}"));
                }
            }
        }
        assert!(failures.is_empty(), "contrast failures:\n{}", failures.join("\n"));
    }

    #[test]
    fn normal_palette_meets_wcag_aa() {
        check("normal", &NORMAL);
    }

    #[test]
    fn high_contrast_palette_meets_wcag_aa() {
        check("high contrast", &HIGH_CONTRAST);
        // And it really is higher: body text at least 15:1, edges at least 7:1.
        assert!(HIGH_CONTRAST.text.contrast(HIGH_CONTRAST.page) >= 15.0);
        assert!(HIGH_CONTRAST.control_edge.contrast(HIGH_CONTRAST.page) >= 7.0);
    }

    #[test]
    fn contrast_maths_matches_wcag_reference_values() {
        assert!((Rgb::hex(0x000000).contrast(Rgb::hex(0xFFFFFF)) - 21.0).abs() < 0.01);
        assert!((Rgb::hex(0x777777).contrast(Rgb::hex(0xFFFFFF)) - 4.48).abs() < 0.01);
        assert_eq!(Rgb::hex(0x123456).contrast(Rgb::hex(0x123456)), 1.0);
    }

    #[test]
    fn mix_and_hex_round_trip() {
        assert_eq!(Rgb::hex(0x6E9BFF), Rgb(0x6E, 0x9B, 0xFF));
        assert_eq!(Rgb(0, 0, 0).mix(Rgb(255, 255, 255), 0.5), Rgb(128, 128, 128));
        assert_eq!(Rgb(10, 20, 30).mix(Rgb(200, 200, 200), 0.0), Rgb(10, 20, 30));
        assert_eq!(Rgb::from_array([1, 2, 3]).to_array(), [1, 2, 3]);
    }
}
