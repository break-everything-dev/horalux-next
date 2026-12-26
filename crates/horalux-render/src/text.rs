//! Text: shaping lines into positioned glyphs and turning them into paths.
//!
//! Lines are split into runs by font (fallback per character), shaped with
//! HarfRust (kerning, ligatures, `tnum` plus the style's features), then
//! digits are forced onto a common advance (the widest digit of the face)
//! even in fonts without tabular figures, so the clock never jiggles.
//! Procedural fonts are laid out directly.

use std::collections::HashMap;
use std::str::FromStr as _;

use horalux_core::style::{TextTransform, TileSplit};
use tiny_skia::{Path, PathBuilder, Transform};

use crate::fonts::{FaceId, FontDb, Procedural, Source};
use crate::scene::LineStyle;

/// Synthetic italic slant (x shift per unit of height).
const FAKE_ITALIC: f32 = 0.2;

/// A glyph id or, for procedural fonts, a character.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum GlyphRef {
    Id(u32),
    Char(char),
}

/// A positioned glyph, in px relative to the line's start and baseline (y down).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Glyph {
    pub src: Source,
    pub glyph: GlyphRef,
    pub x: f32,
    pub y: f32,
    /// The character of its cluster and the cluster's byte offset.
    pub ch: char,
    pub cluster: usize,
    /// Pen position before the glyph and its advance (without letter spacing).
    pub pen: f32,
    pub adv: f32,
}

/// A laid-out line.
#[derive(Debug, Clone, Default)]
pub(crate) struct Line {
    pub glyphs: Vec<Glyph>,
    /// Advance width, px.
    pub width: f32,
    /// Font size, px.
    pub size: f32,
    /// Ink extent above and below the baseline (both positive when inked), px.
    pub top: f32,
    pub bottom: f32,
    /// Synthetic bold stroke width, px (0 for none).
    pub embolden: f32,
    /// Split-flap cards: `(x0, x1)` px for each, when the style has tiles.
    pub tiles: Vec<(f32, f32)>,
}

/// Measured extent of a set of possible contents of one line.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Extent {
    pub width: f32,
    pub top: f32,
    pub bottom: f32,
}

impl Extent {
    /// Whether `line` is higher or deeper, by more than rounding hides.
    pub fn outgrown_by(&self, line: &Line) -> bool {
        line.top > self.top + 0.5 || line.bottom > self.bottom + 0.5
    }

    /// The union with a line's extent.
    pub fn include(&mut self, line: &Line) {
        self.width = self.width.max(line.width);
        self.top = self.top.max(line.top);
        self.bottom = self.bottom.max(line.bottom);
    }
}

/// Shaping state and caches.
#[derive(Debug, Default)]
pub(crate) struct Shaper {
    digit_advance: HashMap<(FaceId, Vec<String>), f32>,
    proc_paths: HashMap<(Procedural, char, u16, bool), Option<Path>>,
}

/// Make room for split-flap cards: each run of letters and digits (or each
/// character) gets `pad` on both sides, and `gap` between touching cards.
fn apply_tiles(line: &mut Line, pad: f32, gap: f32, split: TileSplit) {
    let mut shift = 0.0f32;
    let mut group = 0usize;
    let mut open: Option<(usize, f32)> = None;
    let mut last_end = 0.0f32;
    let mut tiles = Vec::new();
    for g in &mut line.glyphs {
        let key = g.ch.is_alphanumeric().then_some(match split {
            TileSplit::Group => group,
            TileSplit::Char => g.cluster,
        });
        if key.is_none() {
            group += 1;
        }
        if let Some((k, x0)) = open
            && Some(k) != key
        {
            tiles.push((x0, last_end + shift + pad));
            shift += pad + if key.is_some() { gap } else { 0.0 };
            open = None;
        }
        if let Some(k) = key
            && open.is_none()
        {
            shift += pad;
            open = Some((k, g.pen + shift - pad));
        }
        if key.is_some() {
            last_end = g.pen + g.adv;
        }
        g.x += shift;
    }
    if let Some((_, x0)) = open {
        tiles.push((x0, last_end + shift + pad));
        shift += pad;
    }
    line.width += shift;
    line.tiles = tiles;
}

/// Apply a case transformation.
pub(crate) fn transform_text(text: &str, t: TextTransform) -> String {
    match t {
        TextTransform::None => text.to_owned(),
        TextTransform::Upper => text.to_uppercase(),
        TextTransform::Lower => text.to_lowercase(),
    }
}

fn features(names: &[String]) -> Vec<harfrust::Feature> {
    let mut v: Vec<harfrust::Feature> = Vec::with_capacity(names.len() + 1);
    v.extend(harfrust::Feature::from_str("tnum"));
    v.extend(names.iter().filter_map(|n| harfrust::Feature::from_str(n.trim()).ok()));
    v
}

impl Shaper {
    /// Lay out one line of text with a style at `k` px per logical px.
    pub(crate) fn layout(&mut self, db: &mut FontDb, text: &str, style: &LineStyle, k: f32) -> Line {
        let text = transform_text(text, style.transform);
        let size = style.size * k;
        let spacing = style.letter_spacing * size;
        let mut line = Line { size, ..Line::default() };
        // Split into runs of one source; spaces join the run before them.
        let mut runs: Vec<(Source, usize, usize)> = Vec::new();
        for (i, c) in text.char_indices() {
            // Emoji joiners and variation selectors stay in the run before them;
            // spaces too, unless that run is an emoji font (its spaces are wide).
            let emoji_run = runs.last().is_some_and(|&(s, ..)| db.is_emoji_source(s));
            let joiner =
                (c == ' ' && !emoji_run) || c == '\u{200D}' || ('\u{FE00}'..='\u{FE0F}').contains(&c);
            let src = match runs.last() {
                Some(&(s, ..)) if joiner => s,
                _ => db.source_for(&style.req, c),
            };
            match runs.last_mut() {
                Some((s, _, end)) if *s == src => *end = i + c.len_utf8(),
                _ => runs.push((src, i, i + c.len_utf8())),
            }
        }
        let mut pen = 0.0f32;
        for (src, start, end) in runs {
            let run = &text[start..end];
            match src {
                Source::Proc(p, _) => {
                    let mut prev = None;
                    for (i, c) in run.char_indices() {
                        // Seven-segment displays write AM/PM as A/P: no legible M.
                        let after_ap = matches!(prev, Some('A' | 'a' | 'P' | 'p'));
                        prev = Some(c);
                        if p == Procedural::Segment && matches!(c, 'M' | 'm') && after_ap {
                            continue;
                        }
                        let adv = p.advance(c) * size;
                        let glyph = GlyphRef::Char(c);
                        line.glyphs.push(Glyph {
                            src,
                            glyph,
                            x: pen,
                            y: 0.0,
                            ch: c,
                            cluster: start + i,
                            pen,
                            adv,
                        });
                        pen += adv + spacing;
                    }
                }
                Source::Face(id) => {
                    pen = self.shape_run(db, id, (start, run), style, size, spacing, pen, &mut line);
                }
            }
        }
        line.width = (pen - spacing).max(0.0);
        self.ink(db, &mut line);
        if let Some(t) = &style.tiles {
            apply_tiles(&mut line, t.padding[0] * k, t.gap * k, t.split);
            line.top += t.padding[1] * k;
            line.bottom += t.padding[1] * k;
        }
        line
    }

    #[allow(clippy::too_many_arguments)]
    fn shape_run(
        &mut self,
        db: &mut FontDb,
        id: FaceId,
        (start, run): (usize, &str),
        style: &LineStyle,
        size: f32,
        spacing: f32,
        mut pen: f32,
        line: &mut Line,
    ) -> f32 {
        let digit = self.digit_advance(db, id, &style.features);
        let Some(face) = db.face(id) else { return pen };
        let k = size / face.upem;
        line.embolden = line.embolden.max(face.embolden * size);
        let feats = features(&style.features);
        let sf = harfrust::ShaperFont::new(&face.font);
        let mut buf = harfrust::Buffer::new();
        buf.push_str(run);
        buf.guess_segment_properties();
        if harfrust::shape(&sf, &mut buf, harfrust::ShapeOptions::new().features(&feats)).is_err() {
            return pen;
        }
        let infos = buf.glyph_infos();
        let positions = buf.glyph_positions();
        for (n, (info, pos)) in infos.iter().zip(positions).enumerate() {
            let ch = run.get(info.cluster as usize..).and_then(|s| s.chars().next()).unwrap_or(' ');
            let mut adv = pos.x_advance as f32 * k;
            let mut dx = pos.x_offset as f32 * k;
            if ch.is_ascii_digit() && digit > 0.0 {
                dx += (digit * size - adv) / 2.0;
                adv = digit * size;
            }
            line.glyphs.push(Glyph {
                src: Source::Face(id),
                glyph: GlyphRef::Id(info.glyph_id),
                x: pen + dx,
                y: -(pos.y_offset as f32) * k,
                ch,
                cluster: start + info.cluster as usize,
                pen,
                adv,
            });
            pen += adv;
            // Letter spacing goes after each cluster, not inside one.
            let next_cluster = infos.get(n + 1).map(|i| i.cluster);
            if next_cluster != Some(info.cluster) {
                pen += spacing;
            }
        }
        pen
    }

    /// The common digit advance of a face (em): the widest of `0`..`9` with
    /// the style's features.
    fn digit_advance(&mut self, db: &FontDb, id: FaceId, feats: &[String]) -> f32 {
        let key = (id, feats.to_vec());
        if let Some(a) = self.digit_advance.get(&key) {
            return *a;
        }
        let Some(face) = db.face(id) else { return 0.0 };
        let sf = harfrust::ShaperFont::new(&face.font);
        let mut buf = harfrust::Buffer::new();
        buf.push_str("0123456789");
        buf.guess_segment_properties();
        let f = features(feats);
        let a = if harfrust::shape(&sf, &mut buf, harfrust::ShapeOptions::new().features(&f)).is_ok() {
            buf.glyph_positions().iter().map(|p| p.x_advance).max().unwrap_or(0) as f32 / face.upem
        } else {
            0.0
        };
        self.digit_advance.insert(key, a);
        a
    }

    /// Fill in a line's ink extent from its glyph outlines.
    fn ink(&mut self, db: &mut FontDb, line: &mut Line) {
        let (mut top, mut bottom) = (0.0f32, f32::NEG_INFINITY);
        for g in &line.glyphs {
            match (g.src, g.glyph) {
                (Source::Proc(p, _), GlyphRef::Char(c)) if c != ' ' => {
                    let (a, d) = p.line_metrics();
                    top = top.max(a * line.size - g.y);
                    bottom = bottom.max(d * line.size + g.y);
                }
                (Source::Face(id), GlyphRef::Id(gid)) => {
                    if let Some(p) = db.glyph_path(id, gid) {
                        let b = p.bounds();
                        top = top.max(b.bottom() * line.size - g.y);
                        bottom = bottom.max(-b.top() * line.size + g.y);
                    } else if let Some(b) = db.bitmap(id, gid, line.size) {
                        top = top.max(b.top * line.size - g.y);
                        bottom = bottom.max((b.height - b.top) * line.size + g.y);
                    }
                }
                _ => {}
            }
        }
        line.top = top + line.embolden / 2.0;
        line.bottom = bottom.max(0.0) + line.embolden / 2.0;
    }

    /// The colour glyphs (emoji) of a line placed at `(x, baseline)`, as
    /// images and the rectangles they fill.
    pub(crate) fn images(
        &mut self,
        db: &mut FontDb,
        line: &Line,
        x: f32,
        baseline: f32,
    ) -> Vec<(std::sync::Arc<crate::fonts::Bitmap>, tiny_skia::Rect)> {
        let mut out = Vec::new();
        for g in &line.glyphs {
            let (Source::Face(id), GlyphRef::Id(gid)) = (g.src, g.glyph) else { continue };
            if db.glyph_path(id, gid).is_some() {
                continue;
            }
            let Some(b) = db.bitmap(id, gid, line.size) else { continue };
            let s = line.size;
            let (l, t) = ((x + g.x + b.left * s).round(), (baseline + g.y - b.top * s).round());
            if let Some(r) =
                tiny_skia::Rect::from_xywh(l, t, b.pixmap.width() as f32, b.pixmap.height() as f32)
            {
                out.push((b, r));
            }
        }
        out
    }

    /// The outline of a line placed at `(x, baseline)` (px), or of its
    /// procedural "ghost" segments with `ghost`.
    pub(crate) fn path(
        &mut self,
        db: &mut FontDb,
        line: &Line,
        x: f32,
        baseline: f32,
        ghost: bool,
    ) -> Option<Path> {
        let mut pb = PathBuilder::new();
        let s = line.size;
        for g in &line.glyphs {
            let (path, skew) = match (g.src, g.glyph) {
                (Source::Proc(p, w), GlyphRef::Char(c)) => {
                    let key = (p, c, w, ghost);
                    self.proc_paths.entry(key).or_insert_with(|| p.outline(c, w, ghost));
                    (self.proc_paths.get(&key).and_then(Option::as_ref), 0.0)
                }
                (Source::Face(id), GlyphRef::Id(gid)) if !ghost => {
                    let skew = if db.face(id).is_some_and(|f| f.fake_italic) { FAKE_ITALIC } else { 0.0 };
                    (db.glyph_path(id, gid), skew)
                }
                _ => continue,
            };
            let Some(path) = path else { continue };
            let ts = Transform::from_row(s, 0.0, skew * s, -s, x + g.x, baseline + g.y);
            if let Some(p) = path.clone().transform(ts) {
                pb.push_path(&p);
            }
        }
        pb.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::FontRequest;
    use horalux_core::color::Paint;

    fn style(family: &str) -> LineStyle {
        LineStyle {
            req: FontRequest { family: family.into(), weight: 400, italic: false },
            size: 40.0,
            fill: Paint::default(),
            letter_spacing: 0.0,
            transform: TextTransform::None,
            opacity: 1.0,
            features: Vec::new(),
            ghost: None,
            tiles: None,
        }
    }

    #[test]
    fn digits_have_one_width() {
        let mut db = FontDb::new();
        let mut sh = Shaper::default();
        for fam in ["sans-serif", "serif", "builtin:segment", "builtin:dotmatrix", "DejaVu Sans"] {
            let st = style(fam);
            let w: Vec<f32> = ["11:11", "00:00", "88:88", "17:47"]
                .iter()
                .map(|t| sh.layout(&mut db, t, &st, 1.0).width)
                .collect();
            assert!(w.iter().all(|x| (x - w[0]).abs() < 0.01), "{fam}: {w:?}");
            assert!(w[0] > 40.0, "{fam}: {w:?}");
        }
    }

    #[test]
    fn seven_segment_am_pm_drop_the_m() {
        let mut db = FontDb::new();
        let mut sh = Shaper::default();
        let st = style("builtin:segment");
        let chars = |t: &str, sh: &mut Shaper, db: &mut FontDb| -> String {
            sh.layout(db, t, &st, 1.0).glyphs.iter().map(|g| g.ch).collect()
        };
        assert_eq!(chars("9:41 PM", &mut sh, &mut db), "9:41 P");
        assert_eq!(chars("9:41 am", &mut sh, &mut db), "9:41 a");
        assert_eq!(chars("Mon", &mut sh, &mut db), "Mon");
        let dots = style("builtin:dotmatrix");
        assert_eq!(sh.layout(&mut db, "PM", &dots, 1.0).glyphs.len(), 2, "only segments drop it");
    }

    #[test]
    fn layout_measures_ink_and_spacing() {
        let mut db = FontDb::new();
        let mut sh = Shaper::default();
        let mut st = style("sans-serif");
        let plain = sh.layout(&mut db, "Tuesday", &st, 1.0);
        assert!(plain.top > 20.0 && plain.top < 40.0, "{plain:?}");
        assert!(plain.bottom > 4.0, "y has a descender: {plain:?}");
        st.letter_spacing = 0.1;
        let spaced = sh.layout(&mut db, "Tuesday", &st, 1.0);
        assert!((spaced.width - plain.width - 6.0 * 4.0).abs() < 0.5, "{} {}", spaced.width, plain.width);
        st.transform = TextTransform::Upper;
        assert!(sh.layout(&mut db, "tue", &st, 2.0).size > 79.0);
        assert!(sh.path(&mut db, &plain, 0.0, 30.0, false).is_some());
        assert!(sh.layout(&mut db, "", &st, 1.0).glyphs.is_empty());
    }
}
