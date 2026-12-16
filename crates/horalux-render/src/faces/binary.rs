//! The binary face: binary-coded decimal columns (one per digit, the least
//! significant bit at the bottom) or plain binary rows (hours, minutes,
//! seconds; the least significant bit on the right), with optional labels
//! and the date below. Unlit dots are static; lit dots are redrawn.

use horalux_core::color::{Color, Paint};
use horalux_core::config::{BinaryLayout, TimeFormat};
use horalux_core::format::Zone;
use horalux_core::placement::Align;
use horalux_core::style::{DotShape, TextTransform};
use jiff::Timestamp;

use super::{Ctx, DateLine, draw_line};
use crate::paint::{self, Item, Layer};
use crate::scene::LineStyle;

#[derive(Debug, Clone, Copy)]
struct Dot {
    x: f32,
    y: f32,
    /// 0 hours, 1 minutes, 2 seconds.
    unit: u8,
    /// BCD: `Some(true)` tens, `Some(false)` ones; plain binary: `None`.
    tens: Option<bool>,
    bit: u8,
}

#[derive(Debug, Clone)]
struct Label {
    text: String,
    /// Anchor point: centre x (or right edge with `right`) and ink centre y.
    x: f32,
    y: f32,
    right: bool,
}

/// Layout of the binary face.
#[derive(Debug, Clone)]
pub(crate) struct Binary {
    dots: Vec<Dot>,
    labels: Vec<Label>,
    label_style: LineStyle,
    dot: f32,
    width: f32,
    grid_h: f32,
    date: Option<DateLine>,
    shape: DotShape,
    on: Option<Color>,
    off: Color,
    fill: Paint,
    h12: bool,
    zone: Zone,
    /// 12-hour mode: centres of the `AM` and `PM` labels beside the dots.
    ampm: Option<[(f32, f32); 2]>,
}

impl Binary {
    /// Lay out the dots.
    pub fn new(ctx: &mut Ctx<'_>, now: Timestamp) -> Self {
        let s = ctx.scene;
        let st = &s.style;
        let dot = (st.text.size * ctx.k * 0.36).round().max(3.0);
        let pitch = dot * (1.0 + st.binary.gap);
        let group_gap = dot * 0.9;
        let h12 = s.clock.time == TimeFormat::H12;
        let units: u8 = if s.clock.seconds { 3 } else { 2 };
        let labels_on = s.clock.binary.labels;
        let mut label_style = s.letters(s.secondary());
        label_style.size = (dot * 0.8 / ctx.k).max(label_style.size * 0.75);
        label_style.transform = TextTransform::None;
        label_style.letter_spacing = 0.0;
        label_style.ghost = None;
        // Two-digit bit values ("32") must fit the dot pitch.
        let w32 = ctx.shaper.layout(ctx.db, "32", &label_style, ctx.k).width;
        if w32 > pitch * 0.8 {
            label_style.size *= pitch * 0.8 / w32;
        }
        let label_w = |ctx: &mut Ctx<'_>, t: &str| ctx.shaper.layout(ctx.db, t, &label_style, ctx.k).width;
        let mut dots = Vec::new();
        let mut labels = Vec::new();
        let (width, grid_h);
        match s.clock.binary.layout {
            BinaryLayout::Bcd => {
                let left = if labels_on { label_w(ctx, "8").ceil() + dot * 0.6 } else { 0.0 };
                let mut x = left;
                for unit in 0..units {
                    let tens_bits = match (unit, h12) {
                        (0, true) => 1,
                        (0, false) => 2,
                        _ => 3,
                    };
                    let group_start = x;
                    for (tens, bits) in [(true, tens_bits), (false, 4)] {
                        for bit in 0..bits {
                            let y = (3 - bit) as f32 * pitch + dot / 2.0;
                            dots.push(Dot { x: x + dot / 2.0, y, unit, tens: Some(tens), bit });
                        }
                        x += pitch;
                    }
                    if labels_on {
                        let cx = group_start + pitch / 2.0 + dot / 2.0;
                        labels.push(Label {
                            text: ["H", "M", "S"][unit as usize].into(),
                            x: cx,
                            y: 0.0,
                            right: false,
                        });
                    }
                    x += group_gap;
                }
                width = x - group_gap - (pitch - dot);
                let rows_h = 3.0 * pitch + dot;
                if labels_on {
                    for (i, v) in ["8", "4", "2", "1"].iter().enumerate() {
                        let y = i as f32 * pitch + dot / 2.0;
                        labels.push(Label { text: (*v).into(), x: left - dot * 0.6, y, right: true });
                    }
                    let ly = rows_h + dot * 0.9;
                    for l in labels.iter_mut().filter(|l| !l.right) {
                        l.y = ly;
                    }
                    grid_h = rows_h + dot * 1.5;
                } else {
                    grid_h = rows_h;
                }
            }
            BinaryLayout::Binary => {
                let left = if labels_on { label_w(ctx, "M").ceil() + dot * 0.7 } else { 0.0 };
                let top = if labels_on { dot * 1.2 } else { 0.0 };
                for unit in 0..units {
                    let bits = match (unit, h12) {
                        (0, true) => 4,
                        (0, false) => 5,
                        _ => 6,
                    };
                    let y = top + f32::from(unit) * pitch + dot / 2.0;
                    for bit in 0..bits {
                        let x = left + f32::from(5 - bit) * pitch + dot / 2.0;
                        dots.push(Dot { x, y, unit, tens: None, bit });
                    }
                    if labels_on {
                        let text = ["H", "M", "S"][unit as usize].into();
                        labels.push(Label { text, x: left - dot * 0.7, y, right: true });
                    }
                }
                if labels_on {
                    for bit in 0..6u8 {
                        let x = left + f32::from(5 - bit) * pitch + dot / 2.0;
                        labels.push(Label {
                            text: (1u32 << bit).to_string(),
                            x,
                            y: dot * 0.35,
                            right: false,
                        });
                    }
                }
                width = left + 5.0 * pitch + dot;
                grid_h = top + f32::from(units - 1) * pitch + dot;
            }
        }
        // 12-hour mode: AM above PM beside the dots, the current one lit.
        let (rows_top, rows_h) = match s.clock.binary.layout {
            BinaryLayout::Bcd => (0.0, 3.0 * pitch + dot),
            BinaryLayout::Binary => {
                let top = if labels_on { dot * 1.2 } else { 0.0 };
                (top, f32::from(units - 1) * pitch + dot)
            }
        };
        let mut width = width;
        let mut ampm = None;
        if h12 {
            let am = ctx.shaper.layout(ctx.db, "AM", &label_style, ctx.k);
            let pm = ctx.shaper.layout(ctx.db, "PM", &label_style, ctx.k);
            let w = am.width.max(pm.width).ceil();
            let x = width + dot * 0.8 + w / 2.0;
            let mid = rows_top + rows_h / 2.0;
            let half = (label_style.size * ctx.k * 0.68).max(dot * 0.55);
            ampm = Some([(x, mid - half), (x, mid + half)]);
            width += dot * 0.8 + w;
        }
        let date = DateLine::new(ctx, now);
        let full_w = width.max(date.as_ref().map_or(0.0, |d| d.extent.width.ceil()));
        let dx = ((full_w - width) / 2.0).round();
        for d in &mut dots {
            d.x += dx;
        }
        for l in &mut labels {
            l.x += dx;
        }
        if let Some(ap) = &mut ampm {
            for p in ap.iter_mut() {
                p.0 += dx;
            }
        }
        let on = st.binary.on;
        let off = st.binary.off.unwrap_or_else(|| on.unwrap_or_else(|| s.base()).with_alpha_factor(0.2));
        Self {
            dots,
            labels,
            label_style,
            dot,
            width: full_w,
            grid_h,
            date,
            shape: st.binary.shape,
            on,
            off,
            fill: st.text.fill.clone(),
            h12,
            zone: s.formatter.zone().clone(),
            ampm,
        }
    }

    /// The box.
    pub fn size(&self) -> (f32, f32) {
        (self.width, self.grid_h + self.date.as_ref().map_or(0.0, DateLine::height))
    }

    fn dot_path(&self, x: f32, y: f32) -> Option<tiny_skia::Path> {
        let d = self.dot;
        let r = d / 2.0;
        match self.shape {
            DotShape::Circle => paint::circle(x, y, r),
            DotShape::Square => paint::rect(x - r, y - r, d, d).map(tiny_skia::PathBuilder::from_rect),
            DotShape::Rounded => {
                paint::rect(x - r, y - r, d, d).and_then(|b| paint::rounded_rect(b, d * 0.3))
            }
            DotShape::Diamond => {
                let q = r * 1.18;
                paint::polygon(&[(x, y - q), (x + q, y), (x, y + q), (x - q, y)])
            }
        }
    }

    /// Unlit dots, labels, date.
    pub fn static_layer(&self, ctx: &mut Ctx<'_>, origin: (f32, f32), now: Timestamp) -> Layer {
        let mut layer = Layer::default();
        for d in &self.dots {
            if let Some(p) = self.dot_path(origin.0 + d.x, origin.1 + d.y) {
                layer.dim.push(Item::solid(p, self.off));
            }
        }
        for l in &self.labels {
            let line = ctx.shaper.layout(ctx.db, &l.text, &self.label_style, ctx.k);
            let x = origin.0 + if l.right { l.x - line.width } else { l.x - line.width / 2.0 };
            let baseline = (origin.1 + l.y + (line.top - line.bottom) / 2.0).round();
            if let Some(bbox) = paint::rect(x, baseline - line.top, line.width, line.top + line.bottom) {
                draw_line(ctx, &mut layer, &line, &self.label_style, x.round(), baseline, bbox);
            }
        }
        for (text, c) in ["AM", "PM"].into_iter().zip(self.ampm.iter().flatten()) {
            if let Some(p) = self.label_path(ctx, origin, text, *c) {
                layer.dim.push(Item::solid(p, self.off));
            }
        }
        if let Some(date) = &self.date {
            date.draw(ctx, &mut layer, origin, self.width, self.grid_h, now, Align::Center);
        }
        layer
    }

    /// The outline of a short label centred on `c` (relative to `origin`).
    fn label_path(
        &self,
        ctx: &mut Ctx<'_>,
        origin: (f32, f32),
        text: &str,
        c: (f32, f32),
    ) -> Option<tiny_skia::Path> {
        let line = ctx.shaper.layout(ctx.db, text, &self.label_style, ctx.k);
        let x = (origin.0 + c.0 - line.width / 2.0).round();
        let baseline = (origin.1 + c.1 + (line.top - line.bottom) / 2.0).round();
        ctx.shaper.path(ctx.db, &line, x, baseline, false)
    }

    /// Lit dots (and the lit AM/PM label).
    pub fn dynamic_layer(&self, ctx: &mut Ctx<'_>, origin: (f32, f32), now: Timestamp) -> Layer {
        let t = self.zone.wall_time(now);
        let unit = |v: i8| u32::from(v.unsigned_abs());
        let h = if self.h12 { (unit(t.hour()) + 11) % 12 + 1 } else { unit(t.hour()) };
        let values = [h, unit(t.minute()), unit(t.second())];
        let bbox = paint::rect(origin.0, origin.1, self.width, self.grid_h);
        let mut layer = Layer::default();
        for d in &self.dots {
            let v = values[d.unit as usize];
            let v = match d.tens {
                Some(true) => v / 10,
                Some(false) => v % 10,
                None => v,
            };
            if (v >> d.bit) & 1 == 0 {
                continue;
            }
            let Some(p) = self.dot_path(origin.0 + d.x, origin.1 + d.y) else { continue };
            match (self.on, bbox) {
                (Some(c), _) => layer.ink.push(Item::solid(p, c)),
                (None, Some(b)) => layer.ink.push(Item::fill(p, self.fill.clone(), b)),
                (None, None) => {}
            }
        }
        if let Some(ap) = self.ampm {
            let (text, c) = if t.hour() < 12 { ("AM", ap[0]) } else { ("PM", ap[1]) };
            if let Some(p) = self.label_path(ctx, origin, text, c) {
                let color = self.on.unwrap_or_else(|| self.fill.primary());
                layer.ink.push(Item::solid(p, color));
            }
        }
        layer
    }
}
