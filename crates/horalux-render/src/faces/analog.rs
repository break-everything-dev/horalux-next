//! The analog face: dial, rim, tick marks and numerals (static), hands
//! (dynamic), and an optional date line below. Proportions are relative to
//! the dial radius; line widths given by the style are for the default
//! 140 px dial and scale with `clock.analog.size`.

use std::f32::consts::TAU;

use horalux_core::color::{Color, Paint};
use horalux_core::config::{Numerals, Ticks};
use horalux_core::format::Zone;
use horalux_core::placement::Align;
use horalux_core::style::{HandShape, TextTransform};
use jiff::Timestamp;
use tiny_skia::LineCap;

use super::{Ctx, DateLine, draw_line};
use crate::paint::{self, Item, Layer};

const ROMAN: [&str; 12] = ["XII", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X", "XI"];

/// Layout of the analog face.
#[derive(Debug, Clone)]
pub(crate) struct Analog {
    radius: f32,
    width: f32,
    date: Option<DateLine>,
    shape: HandShape,
    seconds: bool,
    hour: Color,
    minute: Color,
    second: Color,
    zone: Zone,
}

/// A point at `angle` (0 = 12 o'clock, clockwise, in turns) and distance `r`.
fn polar(c: (f32, f32), turns: f32, r: f32) -> (f32, f32) {
    let a = turns * TAU;
    (c.0 + r * a.sin(), c.1 - r * a.cos())
}

impl Analog {
    /// Measure the face.
    pub fn new(ctx: &mut Ctx<'_>, now: Timestamp) -> Self {
        let s = ctx.scene;
        let a = &s.style.analog;
        let base = s.base();
        let radius = (s.clock.analog.size as f32 * ctx.k / 2.0).round();
        let date = DateLine::new(ctx, now);
        let width = (2.0 * radius).max(date.as_ref().map_or(0.0, |d| d.extent.width.ceil()));
        Self {
            radius,
            width,
            date,
            shape: a.hands,
            seconds: s.clock.seconds && s.clock.analog.second_hand,
            hour: a.hour_hand.unwrap_or(base),
            minute: a.minute_hand.or(a.hour_hand).unwrap_or(base),
            second: a.second_hand.unwrap_or(base),
            zone: s.formatter.zone().clone(),
        }
    }

    /// Whether a date line is shown below the dial.
    pub fn has_date(&self) -> bool {
        self.date.is_some()
    }

    /// The box.
    pub fn size(&self) -> (f32, f32) {
        (self.width, 2.0 * self.radius + self.date.as_ref().map_or(0.0, DateLine::height))
    }

    fn center(&self, origin: (f32, f32)) -> (f32, f32) {
        (origin.0 + self.width / 2.0, origin.1 + self.radius)
    }

    /// Dial, rim, ticks, numerals, date.
    pub fn static_layer(&self, ctx: &mut Ctx<'_>, origin: (f32, f32), now: Timestamp) -> Layer {
        let s = ctx.scene;
        let a = &s.style.analog;
        let cfg = &s.clock.analog;
        let base = s.base();
        let r = self.radius;
        let c = self.center(origin);
        // Style widths are for the 140 px dial at scale 1.
        let u = r * 2.0 / 140.0;
        let mut layer = Layer::default();
        if let Some(dial) = &a.dial
            && let (Some(p), Some(bbox)) =
                (paint::circle(c.0, c.1, r), paint::rect(c.0 - r, c.1 - r, 2.0 * r, 2.0 * r))
        {
            layer.under.push(Item::fill(p, dial.clone(), bbox));
        }
        let mut inset = r * 0.05;
        if let Some(rim) = a.rim.as_ref().filter(|rim| rim.width > 0.0) {
            let w = (rim.width * u).max(1.0);
            if let Some(p) = paint::circle(c.0, c.1, r - w / 2.0) {
                layer.ink.push(Item::stroke(p, rim.color, w, LineCap::Butt));
            }
            inset += w;
        }
        let tick_color = a.ticks.unwrap_or(base);
        let cap = if self.shape == HandShape::Rounded { LineCap::Round } else { LineCap::Butt };
        let outer = r - inset;
        let bold_quarters = cfg.numerals == Numerals::None;
        let mut tick_len = 0.0f32;
        if cfg.ticks == Ticks::Minutes {
            let (len, w) = (r * 0.05, (r * 0.014).max(0.8));
            for i in (0..60).filter(|i| i % 5 != 0) {
                let (p0, p1) = (polar(c, i as f32 / 60.0, outer - len), polar(c, i as f32 / 60.0, outer));
                if let Some(p) = paint::segment(p0.0, p0.1, p1.0, p1.1) {
                    layer.ink.push(
                        Item::stroke(p, tick_color.with_alpha_factor(0.6), w, LineCap::Butt)
                            .with_full_effects(),
                    );
                }
            }
        }
        if cfg.ticks != Ticks::None {
            for i in 0..12 {
                let quarter = i % 3 == 0;
                let numeral = match cfg.numerals {
                    Numerals::None => false,
                    Numerals::Quarters => quarter,
                    Numerals::All | Numerals::Roman => true,
                };
                if numeral && cfg.ticks == Ticks::Hours {
                    continue;
                }
                let (len, w) =
                    if quarter && bold_quarters { (r * 0.16, r * 0.05) } else { (r * 0.1, r * 0.035) };
                tick_len = tick_len.max(len);
                let t = i as f32 / 12.0;
                let (p0, p1) = (polar(c, t, outer - len + w / 2.0), polar(c, t, outer - w / 2.0));
                if let Some(p) = paint::segment(p0.0, p0.1, p1.0, p1.1) {
                    layer.ink.push(Item::stroke(p, tick_color, w.max(1.0), cap));
                }
            }
        }
        self.numerals(ctx, &mut layer, c, outer - tick_len);
        if let Some(d) = &self.date {
            d.draw(ctx, &mut layer, origin, self.width, 2.0 * r, now, Align::Center);
        }
        layer
    }

    fn numerals(&self, ctx: &mut Ctx<'_>, layer: &mut Layer, c: (f32, f32), outer: f32) {
        let s = ctx.scene;
        let which: Vec<usize> = match s.clock.analog.numerals {
            Numerals::None => return,
            Numerals::Quarters => vec![0, 3, 6, 9],
            Numerals::All | Numerals::Roman => (0..12).collect(),
        };
        let roman = s.clock.analog.numerals == Numerals::Roman;
        let r = self.radius;
        let size_px = r * match s.clock.analog.numerals {
            Numerals::Quarters => 0.25,
            Numerals::Roman => 0.15,
            _ => 0.2,
        };
        let mut style = if roman { s.letters(s.primary()) } else { s.primary() };
        style.size = size_px / ctx.k;
        style.letter_spacing = if roman { -0.02 } else { 0.0 };
        style.transform = TextTransform::None;
        style.fill = Paint::Solid(s.style.analog.numerals.unwrap_or_else(|| s.base()));
        style.opacity = 1.0;
        style.tiles = None;
        // Numerals sit inside the ticks; their centre ring leaves room for the widest.
        let ring = outer - size_px * if roman { 0.75 } else { 0.62 } - r * 0.02;
        for i in which {
            let text = if roman { ROMAN[i].to_owned() } else { (if i == 0 { 12 } else { i }).to_string() };
            let line = ctx.shaper.layout(ctx.db, &text, &style, ctx.k);
            let (px, py) = polar(c, i as f32 / 12.0, ring);
            let x = (px - line.width / 2.0).round();
            let baseline = (py + (line.top - line.bottom) / 2.0).round();
            if let Some(bbox) = paint::rect(x, baseline - line.top, line.width, line.top + line.bottom) {
                draw_line(ctx, layer, &line, &style, x, baseline, bbox);
            }
        }
    }

    /// Hands.
    pub fn dynamic_layer(&self, origin: (f32, f32), now: Timestamp) -> Layer {
        let mut layer = Layer::default();
        let c = self.center(origin);
        let r = self.radius;
        let t = self.zone.wall_time(now);
        let (h, m, sec) = (f32::from(t.hour()), f32::from(t.minute()), f32::from(t.second()));
        let secs = if self.seconds { sec } else { 0.0 };
        let hour_turn = ((h % 12.0) + m / 60.0 + secs / 3600.0) / 12.0;
        let minute_turn = (m + secs / 60.0) / 60.0;
        self.hand(&mut layer, c, hour_turn, r * 0.52, r * 0.075, self.hour);
        self.hand(&mut layer, c, minute_turn, r * 0.8, r * 0.052, self.minute);
        let cap_r = r * if self.shape == HandShape::Line { 0.045 } else { 0.07 };
        if let Some(p) = paint::circle(c.0, c.1, cap_r) {
            layer.ink.push(Item::solid(p, self.minute));
        }
        if self.seconds {
            let turn = sec / 60.0;
            let w = (r * 0.018).max(1.0);
            let (tip, tail) = (polar(c, turn, r * 0.86), polar(c, turn, -r * 0.2));
            if let Some(p) = paint::segment(tail.0, tail.1, tip.0, tip.1) {
                layer.ink.push(Item::stroke(p, self.second, w, LineCap::Butt));
            }
            if self.shape == HandShape::Rounded {
                let cw = polar(c, turn, -r * 0.13);
                if let Some(p) = paint::circle(cw.0, cw.1, r * 0.04) {
                    layer.ink.push(Item::solid(p, self.second));
                }
            }
            if let Some(p) = paint::circle(c.0, c.1, (r * 0.035).max(1.5)) {
                layer.ink.push(Item::solid(p, self.second));
            }
        }
        layer
    }

    fn hand(&self, layer: &mut Layer, c: (f32, f32), turn: f32, len: f32, width: f32, color: Color) {
        let tail = -self.radius * 0.1;
        match self.shape {
            HandShape::Rounded => {
                let (a, b) = (polar(c, turn, tail), polar(c, turn, len));
                if let Some(p) = paint::segment(a.0, a.1, b.0, b.1) {
                    layer.ink.push(Item::stroke(p, color, width.max(1.0), LineCap::Round));
                }
            }
            HandShape::Line => {
                let (a, b) = (polar(c, turn, tail * 0.8), polar(c, turn, len));
                if let Some(p) = paint::segment(a.0, a.1, b.0, b.1) {
                    layer.ink.push(Item::stroke(p, color, (width * 0.5).max(1.0), LineCap::Square));
                }
            }
            HandShape::Tapered => {
                let side = |r: f32, half: f32, sign: f32| {
                    let (x, y) = polar(c, turn, r);
                    let a = turn * TAU;
                    (x + sign * half * a.cos(), y + sign * half * a.sin())
                };
                let pts = [
                    side(tail, width * 0.35, -1.0),
                    side(0.0, width * 0.75, -1.0),
                    side(len, width * 0.12, -1.0),
                    polar(c, turn, len + width * 0.15),
                    side(len, width * 0.12, 1.0),
                    side(0.0, width * 0.75, 1.0),
                    side(tail, width * 0.35, 1.0),
                ];
                if let Some(p) = paint::polygon(&pts) {
                    layer.ink.push(Item::solid(p, color));
                }
            }
        }
    }
}
