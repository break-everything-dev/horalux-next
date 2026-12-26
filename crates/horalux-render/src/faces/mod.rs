//! Clock faces. Each face measures itself once per day ([`FaceLayout::new`]:
//! the box is the largest the face can need that day, so the frame never
//! changes size from tick to tick) and then produces a static [`Layer`]
//! (cached by the renderer) and a dynamic one per tick.
//!
//! Coordinates are physical px; `origin` is the top-left of the face's box
//! in the frame.

mod analog;
mod binary;
mod digital;
mod word;

use std::collections::BTreeSet;

use horalux_core::config::Face;
use horalux_core::format::Formatter;
use horalux_core::placement::Align;
use jiff::{SignedDuration, Timestamp};

use crate::fonts::FontDb;
use crate::paint::{self, Item, Layer};
use crate::scene::{LineStyle, Scene};
use crate::text::{Extent, Line, Shaper};

/// What faces need while laying out and drawing.
pub(crate) struct Ctx<'a> {
    pub db: &'a mut FontDb,
    pub shaper: &'a mut Shaper,
    pub scene: &'a Scene,
    /// Physical px per logical px (appearance scale × output scale).
    pub k: f32,
}

/// A face's layout for one day.
#[derive(Debug, Clone)]
pub(crate) enum FaceLayout {
    Digital(digital::Digital),
    Analog(analog::Analog),
    Binary(binary::Binary),
    Word(word::Word),
}

impl FaceLayout {
    /// Measure the face for the day of `now`.
    pub fn new(ctx: &mut Ctx<'_>, now: Timestamp) -> Self {
        match ctx.scene.face() {
            Face::Digital => Self::Digital(digital::Digital::new(ctx, now)),
            Face::Analog => Self::Analog(analog::Analog::new(ctx, now)),
            Face::Binary => Self::Binary(binary::Binary::new(ctx, now)),
            Face::Word => Self::Word(word::Word::new(ctx, now)),
        }
    }

    /// The box, px (whole pixels).
    pub fn size(&self) -> (f32, f32) {
        let (w, h) = match self {
            Self::Digital(f) => f.size(),
            Self::Analog(f) => f.size(),
            Self::Binary(f) => f.size(),
            Self::Word(f) => f.size(),
        };
        (w.ceil().max(1.0), h.ceil().max(1.0))
    }

    /// Whether a panel should pad all sides equally (a round dial in a
    /// round panel).
    pub fn uniform_padding(&self) -> bool {
        matches!(self, Self::Analog(_))
    }

    /// Whether the content is round (a dial alone), so a panel may become a
    /// circle around it.
    pub fn round_content(&self) -> bool {
        matches!(self, Self::Analog(a) if !a.has_date())
    }

    /// What does not change during the day.
    pub fn static_layer(&self, ctx: &mut Ctx<'_>, origin: (f32, f32), now: Timestamp) -> Layer {
        match self {
            Self::Digital(_) => Layer::default(),
            Self::Analog(f) => f.static_layer(ctx, origin, now),
            Self::Binary(f) => f.static_layer(ctx, origin, now),
            Self::Word(f) => f.static_layer(ctx, origin, now),
        }
    }

    /// What changes every tick. Returns `None` when the content no longer
    /// fits the box (the digital face then grows it; re-measure and retry).
    pub fn dynamic_layer(&mut self, ctx: &mut Ctx<'_>, origin: (f32, f32), now: Timestamp) -> Option<Layer> {
        match self {
            Self::Digital(f) => f.dynamic_layer(ctx, origin, now),
            Self::Analog(f) => Some(f.dynamic_layer(origin, now)),
            Self::Binary(f) => Some(f.dynamic_layer(ctx, origin, now)),
            Self::Word(f) => Some(f.dynamic_layer(ctx, origin, now)),
        }
    }
}

/// Replace ASCII digits with `0`: with tabular digits, strings that differ
/// only in digits have the same width.
pub(crate) fn canonical(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect()
}

/// The distinct (digit-canonical) outputs of `f` over the local day of
/// `now` (and a little beyond, to cover 25-hour days).
pub(crate) fn day_samples(f: &Formatter, pattern_hint: &str, now: Timestamp) -> Vec<String> {
    let wall = f.zone().wall_time(now);
    let into_day = i64::from(wall.hour()) * 3600 + i64::from(wall.minute()) * 60 + i64::from(wall.second());
    let start = now - SignedDuration::from_secs(into_day);
    let fine = ["%{words}", "%{fuzzy}", "%{hex}"].iter().any(|t| pattern_hint.contains(t));
    let step = if fine { 60 } else { 900 };
    let mut set = BTreeSet::new();
    set.insert(canonical(&f.format(now)));
    let mut t = 0;
    while t <= 25 * 3600 {
        set.insert(canonical(&f.format(start + SignedDuration::from_secs(t))));
        t += step;
    }
    set.into_iter().collect()
}

/// The extent of the widest of `texts` (from [`day_samples`]) in a style.
pub(crate) fn measure<'s>(
    ctx: &mut Ctx<'_>,
    texts: impl IntoIterator<Item = &'s str>,
    style: &LineStyle,
) -> Extent {
    let mut e = Extent::default();
    let mut digits = false;
    for t in texts {
        let line = ctx.shaper.layout(ctx.db, t, style, ctx.k);
        e.include(&line);
        digits |= t.contains('0');
    }
    if digits {
        // `0` stands for every digit, but in a font with old-style figures
        // (Georgia) others reach further up or down.
        let all = ctx.shaper.layout(ctx.db, "0123456789", style, ctx.k);
        if e.outgrown_by(&all) {
            e.include(&Line { width: 0.0, ..all });
        }
    }
    if e.top <= 0.0 {
        // Nothing inked (an empty line): keep a line's worth of space.
        e.top = style.size * ctx.k * 0.7;
    }
    e
}

/// Horizontal position of a line of width `w` in a box of width `box_w`.
pub(crate) fn align_x(align: Align, box_w: f32, w: f32) -> f32 {
    match align {
        Align::Start => 0.0,
        Align::Center => ((box_w - w) / 2.0).round(),
        Align::End => (box_w - w).round(),
    }
}

/// Draw a laid-out line into a layer: its ghost segments under, the text as
/// ink (gradients span `bbox`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_line(
    ctx: &mut Ctx<'_>,
    layer: &mut Layer,
    line: &Line,
    style: &LineStyle,
    x: f32,
    baseline: f32,
    bbox: tiny_skia::Rect,
) {
    if let Some(ghost) = style.ghost
        && let Some(p) = ctx.shaper.path(ctx.db, line, x, baseline, true)
    {
        layer.dim.push(Item::solid(p, ghost).with_alpha(style.opacity));
    }
    for (bitmap, rect) in ctx.shaper.images(ctx.db, line, x, baseline) {
        layer.ink.push(Item::image(bitmap, rect).with_alpha(style.opacity));
    }
    if let Some(p) = ctx.shaper.path(ctx.db, line, x, baseline, false) {
        let mut item = Item::fill(p, style.fill.clone(), bbox).with_alpha(style.opacity);
        item.embolden = line.embolden;
        let primary = ctx.scene.style.text.size * ctx.k;
        item.outline_scale = (line.size / primary).sqrt().clamp(0.4, 1.0);
        layer.ink.push(item);
    }
}

/// A date line below another face (analog, binary, word): style and extent.
#[derive(Debug, Clone)]
pub(crate) struct DateLine {
    pub style: LineStyle,
    pub extent: Extent,
    /// Gap above the line, px.
    pub gap: f32,
}

impl DateLine {
    /// Measure the scene's date line for the day, if it has one.
    pub fn new(ctx: &mut Ctx<'_>, now: Timestamp) -> Option<Self> {
        let f = ctx.scene.date.clone()?;
        let style = ctx.scene.secondary();
        let hint = horalux_core::format::date_pattern(&ctx.scene.clock).unwrap_or_default();
        let samples = day_samples(&f, &hint, now);
        let extent = measure(ctx, samples.iter().map(String::as_str), &style);
        let gap = (style.size * ctx.k * (ctx.scene.style.text.line_spacing - 0.75).max(0.1) * 1.2).round();
        Some(Self { style, extent, gap })
    }

    /// Height including the gap.
    pub fn height(&self) -> f32 {
        self.gap + self.extent.top + self.extent.bottom
    }

    /// Draw the date centred (or aligned) in a box of width `box_w` whose
    /// date area starts at `top`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        ctx: &mut Ctx<'_>,
        layer: &mut Layer,
        origin: (f32, f32),
        box_w: f32,
        top: f32,
        now: Timestamp,
        align: Align,
    ) {
        let Some(f) = ctx.scene.date.clone() else { return };
        let text = f.format(now);
        let line = ctx.shaper.layout(ctx.db, &text, &self.style, ctx.k);
        let x = origin.0 + align_x(align, box_w, line.width);
        let baseline = (origin.1 + top + self.gap + self.extent.top).round();
        if let Some(bbox) = paint::rect(origin.0, origin.1 + top, box_w, self.height()) {
            draw_line(ctx, layer, &line, &self.style, x, baseline, bbox);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horalux_core::config::ClockConfig;

    #[test]
    fn samples_cover_the_day() {
        let mut c = ClockConfig { timezone: "UTC".into(), locale: "en_US".into(), ..ClockConfig::default() };
        c.time = horalux_core::config::TimeFormat::H12;
        let p = horalux_core::format::pattern_for(&c);
        let f = Formatter::new(&p, &c);
        let now: Timestamp = "2026-12-15T09:30:00Z".parse().unwrap();
        let s = day_samples(&f, &p, now);
        assert_eq!(s, ["00:00 AM", "00:00 PM", "0:00 AM", "0:00 PM"]);
        let f = Formatter::new("%{fuzzy}", &c);
        assert!(day_samples(&f, "%{fuzzy}", now).len() > 100);
    }
}
