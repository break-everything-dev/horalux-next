//! Built-in procedural fonts that need no font file.
//!
//! * `builtin:segment` (aliases `builtin:seven-segment`, `builtin:lcd`): a
//!   slightly slanted seven-segment display. Digits, `:` `.` `,` `·` `-`
//!   `_` `=` `°` space, and the letters a seven-segment display can suggest
//!   (`A b C c d E F G H h I J L n o P q r S t U u Y`, plus `M` and `W` with
//!   an extra centre segment). Upper and lower case map to the same shape
//!   where the display has only one.
//! * `builtin:dotmatrix` (aliases `builtin:dot-matrix`, `builtin:vfd`,
//!   `builtin:led`): a 5 × 7 LED/VFD matrix with round dots and a descender
//!   row: printable ASCII, `°` `·` `’` `–`, and accented lowercase letters.
//!
//! Characters a font lacks fall back to a normal font. Both fonts can draw
//! their *unlit* segments or dots ("ghosts", `text.ghost` in a style) for the
//! look of a real display. Geometry is in em units with the baseline at
//! y = 0 and y pointing **up**; the renderer flips and scales it.

use tiny_skia::{Path, PathBuilder};

use super::dotmatrix_glyphs::GLYPHS;

/// A procedural font.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Procedural {
    /// Seven-segment LCD/LED.
    Segment,
    /// 5 × 7 dot matrix.
    DotMatrix,
}

/// Names of the built-in procedural families, for font pickers.
pub const BUILTIN_FAMILIES: [(&str, &str); 2] = [
    ("builtin:segment", "Seven-segment display (built in)"),
    ("builtin:dotmatrix", "5 × 7 dot-matrix display (built in)"),
];

/// Cap height of both fonts, in em.
const CAP: f32 = 0.72;
/// Seven-segment: glyph width, advance, slant, gap between segments.
const SEG_W: f32 = 0.44;
const SEG_ADV: f32 = 0.62;
const SLANT: f32 = 0.07;
const GAP: f32 = 0.014;
/// Dot matrix: dot pitch.
const PITCH: f32 = CAP / 7.0;

// Segment bits: a b c d e f g, then the upper and lower centre strokes.
const A: u16 = 1;
const B: u16 = 2;
const C: u16 = 4;
const D: u16 = 8;
const E: u16 = 16;
const F: u16 = 32;
const G: u16 = 64;
const I: u16 = 128;
const J: u16 = 256;
const ALL7: u16 = A | B | C | D | E | F | G;

fn segments(c: char) -> Option<u16> {
    Some(match c {
        '0' | 'O' | 'D' => A | B | C | D | E | F,
        '1' => B | C,
        '2' | 'Z' | 'z' => A | B | D | E | G,
        '3' => A | B | C | D | G,
        '4' => B | C | F | G,
        '5' | 'S' | 's' => A | C | D | F | G,
        '6' => A | C | D | E | F | G,
        '7' => A | B | C,
        '8' | 'B' => ALL7,
        '9' => A | B | C | D | F | G,
        'A' | 'a' => A | B | C | E | F | G,
        'b' => C | D | E | F | G,
        'C' => A | D | E | F,
        'c' => D | E | G,
        'd' => B | C | D | E | G,
        'E' => A | D | E | F | G,
        'e' => A | B | D | E | F | G,
        'F' | 'f' => A | E | F | G,
        'G' | 'g' => A | C | D | E | F,
        'H' | 'X' => B | C | E | F | G,
        'h' | 'k' | 'K' => C | E | F | G,
        'I' | 'l' => E | F,
        'i' => E,
        'J' => B | C | D | E,
        'j' => B | C | D,
        'L' => D | E | F,
        'M' | 'm' => A | B | C | E | F | I,
        'N' => A | B | C | E | F,
        'n' => C | E | G,
        'o' => C | D | E | G,
        'P' | 'p' => A | B | E | F | G,
        'Q' | 'q' => A | B | C | F | G,
        'R' | 'r' => E | G,
        'T' | 't' => D | E | F | G,
        'U' | 'V' => B | C | D | E | F,
        'u' | 'v' => C | D | E,
        'W' | 'w' => B | C | D | E | F | J,
        'Y' | 'y' => B | C | D | F | G,
        '-' | '\u{2013}' | '\u{2212}' => G,
        '_' => D,
        '=' => D | G,
        '°' => A | B | F | G,
        '"' => B | F,
        '\'' | '\u{2019}' => B,
        '[' => A | D | E | F,
        ']' => A | B | C | D,
        ' ' => 0,
        _ => return None,
    })
}

/// Punctuation drawn as dots in the seven-segment font: `(advance, dots as
/// (x, y) centres in em relative to the glyph origin)`.
fn segment_dots(c: char) -> Option<(f32, &'static [(f32, f32)])> {
    Some(match c {
        ':' => (0.26, &[(0.13, CAP * 0.27), (0.13, CAP * 0.73)]),
        '.' => (0.2, &[(0.1, 0.045)]),
        ',' => (0.2, &[(0.1, 0.045)]),
        '·' => (0.26, &[(0.13, CAP * 0.5)]),
        _ => return None,
    })
}

fn dot_rows(c: char) -> Option<&'static [u8; 8]> {
    GLYPHS.binary_search_by_key(&c, |&(ch, _)| ch).ok().map(|i| &GLYPHS[i].1)
}

impl Procedural {
    /// The font for a `builtin:` family name.
    pub(crate) fn from_family(family: &str) -> Option<Self> {
        let f = family.trim().to_ascii_lowercase();
        let name = f.strip_prefix("builtin:")?;
        match name {
            "segment" | "seven-segment" | "7seg" | "lcd" => Some(Self::Segment),
            "dotmatrix" | "dot-matrix" | "vfd" | "led" => Some(Self::DotMatrix),
            _ => None,
        }
    }

    /// Whether the font has a glyph for `c`.
    pub(crate) fn has(self, c: char) -> bool {
        match self {
            Self::Segment => segments(c).is_some() || segment_dots(c).is_some(),
            Self::DotMatrix => dot_rows(c).is_some(),
        }
    }

    /// Ascent and descent in em (descent positive below the baseline).
    pub(crate) fn line_metrics(self) -> (f32, f32) {
        match self {
            Self::Segment => (CAP, 0.0),
            Self::DotMatrix => (CAP, PITCH),
        }
    }

    /// Advance of `c` in em (every digit has the same advance).
    pub(crate) fn advance(self, c: char) -> f32 {
        match self {
            Self::Segment => match segment_dots(c) {
                Some((adv, _)) => adv,
                None if c == ' ' => 0.36,
                None => SEG_ADV,
            },
            Self::DotMatrix if c == ' ' => 4.0 * PITCH,
            Self::DotMatrix => 6.0 * PITCH,
        }
    }

    /// The outline of `c` (lit parts, or with `ghost` the unlit parts) in em
    /// units, y up. `weight` is the CSS weight; it sets stroke thickness or dot
    /// size. `None` when there is nothing to draw.
    pub(crate) fn outline(self, c: char, weight: u16, ghost: bool) -> Option<Path> {
        let mut pb = PathBuilder::new();
        let k = (f32::from(weight.clamp(100, 900)) / 400.0).powf(0.6);
        match self {
            Self::Segment => {
                let t = 0.085 * k;
                if let Some((_, dots)) = segment_dots(c) {
                    let ghost_dots: &[(f32, f32)] = if c == ':' || c == '·' { dots } else { &[] };
                    for &(x, y) in if ghost { ghost_dots } else { dots } {
                        let r = t * 0.62;
                        pb.push_rect(tiny_skia::Rect::from_xywh(x + SLANT * y - r, y - r, 2.0 * r, 2.0 * r)?);
                    }
                    if c == ',' && !ghost {
                        let (x, y) = (0.1 + t * 0.62, 0.045 - t * 0.62);
                        pb.move_to(x, y);
                        pb.line_to(x - t * 1.1, y - t * 1.6);
                        pb.line_to(x - t * 1.24, y);
                        pb.close();
                    }
                } else {
                    let lit = segments(c)?;
                    let mask = if ghost { ALL7 & !lit } else { lit };
                    seven_segment(&mut pb, mask, t);
                }
            }
            Self::DotMatrix => {
                let rows = dot_rows(c)?;
                let r = PITCH * 0.4 * k.min(1.2);
                for (row, bits) in rows.iter().enumerate() {
                    for col in 0..5 {
                        let on = bits & (0x10 >> col) != 0;
                        let shown = if ghost { !on && row < 7 && c != ' ' } else { on };
                        if shown {
                            let x = (col as f32 + 0.5) * PITCH + 0.5 * PITCH;
                            let y = CAP - (row as f32 + 0.5) * PITCH;
                            pb.push_circle(x, y, r);
                        }
                    }
                }
            }
        }
        pb.finish()
    }
}

/// Push the segments in `mask` as pointed hexagons.
fn seven_segment(pb: &mut PathBuilder, mask: u16, t: f32) {
    let h = t / 2.0;
    let lsb = (SEG_ADV - SEG_W) / 2.0;
    let (xl, xr, xm) = (lsb + h, lsb + SEG_W - h, lsb + SEG_W / 2.0);
    let (yb, yt, ym) = (h, CAP - h, CAP / 2.0);
    let mut poly = |pts: [(f32, f32); 6]| {
        let skew = |(x, y): (f32, f32)| (x + SLANT * y, y);
        let (x, y) = skew(pts[0]);
        pb.move_to(x, y);
        for p in &pts[1..] {
            let (x, y) = skew(*p);
            pb.line_to(x, y);
        }
        pb.close();
    };
    let horiz = |y: f32| {
        let (x0, x1) = (xl + GAP, xr - GAP);
        [(x0, y), (x0 + h, y + h), (x1 - h, y + h), (x1, y), (x1 - h, y - h), (x0 + h, y - h)]
    };
    let vert = |x: f32, y0: f32, y1: f32| {
        let (y0, y1) = (y0 + GAP, y1 - GAP);
        [(x, y0), (x + h, y0 + h), (x + h, y1 - h), (x, y1), (x - h, y1 - h), (x - h, y0 + h)]
    };
    let parts: [(u16, [(f32, f32); 6]); 9] = [
        (A, horiz(yt)),
        (B, vert(xr, ym, yt)),
        (C, vert(xr, yb, ym)),
        (D, horiz(yb)),
        (E, vert(xl, yb, ym)),
        (F, vert(xl, ym, yt)),
        (G, horiz(ym)),
        (I, vert(xm, ym, yt)),
        (J, vert(xm, yb, ym)),
    ];
    for (bit, pts) in parts {
        if mask & bit != 0 {
            poly(pts);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families_resolve() {
        assert_eq!(Procedural::from_family("builtin:segment"), Some(Procedural::Segment));
        assert_eq!(Procedural::from_family(" Builtin:LCD "), Some(Procedural::Segment));
        assert_eq!(Procedural::from_family("builtin:dotmatrix"), Some(Procedural::DotMatrix));
        assert_eq!(Procedural::from_family("builtin:nope"), None);
        assert_eq!(Procedural::from_family("Inter"), None);
    }

    #[test]
    fn coverage() {
        for f in [Procedural::Segment, Procedural::DotMatrix] {
            for c in "0123456789: -AMPampm".chars() {
                assert!(f.has(c), "{f:?} {c:?}");
            }
            assert!(!f.has('€'), "{f:?}");
        }
        assert!(Procedural::DotMatrix.has('é') && Procedural::DotMatrix.has('ß'));
        assert!(!Procedural::Segment.has('é'));
        // The glyph table must stay sorted for binary search.
        assert!(GLYPHS.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn digits_are_tabular_and_drawable() {
        for f in [Procedural::Segment, Procedural::DotMatrix] {
            let a0 = f.advance('0');
            for c in '0'..='9' {
                assert!((f.advance(c) - a0).abs() < 1e-6);
                assert!(f.outline(c, 400, false).is_some(), "{f:?} {c}");
            }
            assert!(f.outline('8', 400, true).is_none() || f == Procedural::DotMatrix);
            assert!(f.outline(' ', 400, false).is_none());
        }
        // `1` lights two segments; its ghost is the other five.
        assert!(Procedural::Segment.outline('1', 400, true).is_some());
    }
}
