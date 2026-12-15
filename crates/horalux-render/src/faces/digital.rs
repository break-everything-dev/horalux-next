//! The digital face: the lines of the formatted pattern, the primary line
//! large and the others at the secondary size, stacked with tight
//! (ink-based) line boxes so panels hug the text.

use chrono::{DateTime, Utc};
use horalux_core::placement::Align;

use horalux_core::style::Tiles;
use tiny_skia::LineCap;

use super::{Ctx, align_x, day_samples, draw_line, measure};
use crate::paint::{self, Item, Layer};
use crate::scene::LineStyle;
use crate::text::Extent;
use crate::text::Line;

#[derive(Debug, Clone)]
struct Slot {
    style: LineStyle,
    extent: Extent,
    baseline: f32,
}

/// Layout of the digital face for a day.
#[derive(Debug, Clone)]
pub(crate) struct Digital {
    slots: Vec<Slot>,
    width: f32,
    height: f32,
    align: Align,
}

impl Digital {
    /// Measure every line over the day.
    pub fn new(ctx: &mut Ctx<'_>, now: DateTime<Utc>) -> Self {
        let scene = ctx.scene;
        let samples = day_samples(&scene.formatter, &scene.pattern, now);
        let lines = samples.iter().map(|s| s.split('\n').count()).max().unwrap_or(1);
        let mut slots = Vec::with_capacity(lines);
        for i in 0..lines {
            let style = if i == scene.primary_line { scene.primary() } else { scene.secondary() };
            let texts: Vec<&str> = samples.iter().filter_map(|s| s.split('\n').nth(i)).collect();
            let extent = measure(ctx, texts, &style);
            slots.push(Slot { style, extent, baseline: 0.0 });
        }
        let mut d = Self { slots, width: 0.0, height: 0.0, align: scene.align() };
        d.stack(ctx);
        d
    }

    /// Place the lines vertically and compute the box.
    fn stack(&mut self, ctx: &Ctx<'_>) {
        let spacing = ctx.scene.style.text.line_spacing;
        let mut y = 0.0f32;
        let mut width = 0.0f32;
        for i in 0..self.slots.len() {
            if i > 0 {
                let size = self.slots[i].style.size.min(self.slots[i - 1].style.size) * ctx.k;
                y += (size * (spacing - 0.75)).max(size * 0.1);
            }
            let s = &mut self.slots[i];
            s.baseline = (y + s.extent.top).ceil();
            y = s.baseline + s.extent.bottom;
            width = width.max(s.extent.width);
        }
        self.width = width.ceil();
        self.height = y.ceil();
    }

    /// The box.
    pub fn size(&self) -> (f32, f32) {
        (self.width, self.height)
    }

    /// The text at `now`; `None` if a line outgrew its slot (the slot has
    /// grown; lay the frame out again).
    pub fn dynamic_layer(
        &mut self,
        ctx: &mut Ctx<'_>,
        origin: (f32, f32),
        now: DateTime<Utc>,
    ) -> Option<Layer> {
        let text = ctx.scene.formatter.format(now);
        let mut grew = false;
        let mut lines = Vec::with_capacity(self.slots.len());
        for (slot, line) in self.slots.iter_mut().zip(text.split('\n')) {
            let l = ctx.shaper.layout(ctx.db, line, &slot.style, ctx.k);
            if l.width > slot.extent.width + 0.5
                || l.top > slot.extent.top + 0.5
                || l.bottom > slot.extent.bottom + 0.5
            {
                slot.extent.include(&l);
                grew = true;
            }
            lines.push(l);
        }
        if grew {
            self.stack(ctx);
            return None;
        }
        let mut layer = Layer::default();
        let Some(bbox) = paint::rect(origin.0, origin.1, self.width, self.height) else { return Some(layer) };
        // In a panel the text block is centred so the padding stays even when
        // the reserved width exceeds today's text; lines align within it.
        // Without a panel the text hugs the anchored edge.
        let (block_x, block_w) = if ctx.scene.style.panel.is_some() {
            let w = lines.iter().map(|l| l.width).fold(0.0, f32::max);
            (((self.width - w) / 2.0).round(), w)
        } else {
            (0.0, self.width)
        };
        for (slot, l) in self.slots.iter().zip(&lines) {
            let x = origin.0 + block_x + align_x(self.align, block_w, l.width);
            let baseline = origin.1 + slot.baseline;
            if let Some(t) = &slot.style.tiles {
                tiles(
                    &mut layer,
                    t,
                    l,
                    x,
                    baseline - slot.extent.top,
                    slot.extent.top + slot.extent.bottom,
                    ctx.k,
                );
            }
            draw_line(ctx, &mut layer, l, &slot.style, x, baseline, bbox);
        }
        Some(layer)
    }
}

/// Split-flap cards behind a line: fill and border under the text, the
/// hinge across the middle over it.
fn tiles(layer: &mut Layer, t: &Tiles, line: &Line, x: f32, top: f32, height: f32, k: f32) {
    for &(x0, x1) in &line.tiles {
        let (l, r) = ((x + x0).round(), (x + x1).round());
        let Some(rect) = paint::rect(l, top.round(), r - l, height.round()) else { continue };
        let Some(card) = paint::rounded_rect(rect, t.radius * k) else { continue };
        layer.under.push(Item::fill(card.clone(), t.fill.clone(), rect));
        if let Some(b) = t.border.as_ref().filter(|b| b.width > 0.0 && b.color.a > 0) {
            layer.under.push(Item::stroke(card, b.color, b.width * k, LineCap::Butt));
        }
        if let Some(h) = t.hinge.as_ref().filter(|h| h.width > 0.0 && h.color.a > 0)
            && let Some(p) = paint::segment(
                rect.left(),
                rect.top() + rect.height() / 2.0,
                rect.right(),
                rect.top() + rect.height() / 2.0,
            )
        {
            layer.over.push(Item::stroke(p, h.color, h.width * k, LineCap::Butt));
        }
    }
}
