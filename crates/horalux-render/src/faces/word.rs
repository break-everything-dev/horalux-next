//! The word face: the time as people say it, either as a sentence on two
//! balanced lines ("twenty-five to" / "eleven") or as a lit 12 × 10 letter
//! grid of Horalux's own design (with four minute dots for exact precision),
//! plus the date below.

use std::collections::HashMap;

use horalux_core::color::{Color, Paint};
use horalux_core::config::{WordLayout, WordPrecision};
use horalux_core::format::Zone;
use horalux_core::format::words::{GRID, GRID_COLUMNS, Phrase};
use horalux_core::placement::Align;
use horalux_core::style::TextTransform;
use jiff::Timestamp;
use tiny_skia::PathBuilder;

use super::{Ctx, DateLine, align_x, draw_line, measure};
use crate::paint::{self, Item, Layer};
use crate::scene::LineStyle;
use crate::text::{Extent, Line};

#[derive(Debug, Clone)]
enum Mode {
    Sentence { extents: [Extent; 2], baselines: [f32; 2] },
    Grid { cell: f32, letters: HashMap<char, Line>, cap: f32, dots: bool },
}

/// Layout of the word face.
#[derive(Debug, Clone)]
pub(crate) struct Word {
    mode: Mode,
    style: LineStyle,
    width: f32,
    body_h: f32,
    date: Option<DateLine>,
    precision: WordPrecision,
    dim: Color,
    align: Align,
    zone: Zone,
    lower: bool,
    panel: bool,
}

fn every_phrase(precision: WordPrecision) -> impl Iterator<Item = Phrase> {
    (0..24 * 60).map(move |m| Phrase::new(m / 60, m % 60, precision))
}

impl Word {
    /// Measure the face.
    pub fn new(ctx: &mut Ctx<'_>, now: Timestamp) -> Self {
        let s = ctx.scene;
        let precision = s.clock.word.precision;
        let mut style = s.letters(s.primary());
        style.tiles = None;
        let lower = style.transform == TextTransform::Lower;
        let (mode, width, body_h);
        match s.clock.word.layout {
            WordLayout::Sentence => {
                style.size *= 0.58;
                let mut firsts: Vec<String> = Vec::new();
                let mut seconds: Vec<String> = Vec::new();
                for p in every_phrase(precision) {
                    let lines = p.lines();
                    for (i, l) in lines.into_iter().enumerate() {
                        let set = if i == 0 { &mut firsts } else { &mut seconds };
                        if !set.contains(&l) {
                            set.push(l);
                        }
                    }
                }
                let e0 = measure(ctx, firsts.iter().map(String::as_str), &style);
                let e1 = measure(ctx, seconds.iter().map(String::as_str), &style);
                let size = style.size * ctx.k;
                let gap = (size * (s.style.text.line_spacing - 0.75)).max(size * 0.1);
                let b0 = e0.top.ceil();
                let b1 = (b0 + e0.bottom + gap + e1.top).ceil();
                width = e0.width.max(e1.width).ceil();
                body_h = (b1 + e1.bottom).ceil();
                mode = Mode::Sentence { extents: [e0, e1], baselines: [b0, b1] };
            }
            WordLayout::Grid => {
                // A grid grows more slowly than the text: big display styles
                // would otherwise make it enormous.
                style.size = 16.0 * (style.size / 40.0).sqrt();
                style.letter_spacing = 0.0;
                style.transform = TextTransform::None;
                let mut letters = HashMap::new();
                for row in GRID {
                    for c in row.chars() {
                        let c = if lower { c.to_ascii_lowercase() } else { c };
                        if let std::collections::hash_map::Entry::Vacant(e) = letters.entry(c) {
                            e.insert(ctx.shaper.layout(ctx.db, &c.to_string(), &style, ctx.k));
                        }
                    }
                }
                let cap = ctx.shaper.layout(ctx.db, if lower { "x" } else { "E" }, &style, ctx.k).top;
                let cell = (style.size * ctx.k * 1.32).round();
                let dots = precision == WordPrecision::Exact;
                width = cell * GRID_COLUMNS as f32;
                body_h = cell * GRID.len() as f32 + if dots { cell * 0.7 } else { 0.0 };
                mode = Mode::Grid { cell, letters, cap, dots };
            }
        }
        let date = DateLine::new(ctx, now);
        let base = s.base();
        Self {
            width: width.max(date.as_ref().map_or(0.0, |d| d.extent.width.ceil())),
            body_h,
            mode,
            date,
            precision,
            dim: s.style.word.dim.unwrap_or_else(|| base.with_alpha_factor(0.16)),
            align: s.align(),
            zone: s.formatter.zone().clone(),
            lower,
            panel: s.style.panel.is_some(),
            style,
        }
    }

    /// The box.
    pub fn size(&self) -> (f32, f32) {
        (self.width, self.body_h + self.date.as_ref().map_or(0.0, DateLine::height))
    }

    fn grid_origin(&self, origin: (f32, f32), cell: f32) -> (f32, f32) {
        let gw = cell * GRID_COLUMNS as f32;
        (origin.0 + ((self.width - gw) / 2.0).round(), origin.1)
    }

    fn cell_letter(&self, row: usize, col: usize) -> char {
        let c = char::from(GRID[row].as_bytes()[col]);
        if self.lower { c.to_ascii_lowercase() } else { c }
    }

    /// Push the letters of `cells` into a path.
    fn letters_path(
        &self,
        ctx: &mut Ctx<'_>,
        origin: (f32, f32),
        cells: &[(usize, usize)],
    ) -> Option<tiny_skia::Path> {
        let Mode::Grid { cell, letters, cap, .. } = &self.mode else { return None };
        let (gx, gy) = self.grid_origin(origin, *cell);
        let mut pb = PathBuilder::new();
        for &(row, col) in cells {
            let Some(line) = letters.get(&self.cell_letter(row, col)) else { continue };
            let x = (gx + col as f32 * cell + (cell - line.width) / 2.0).round();
            let baseline = (gy + row as f32 * cell + (cell + cap) / 2.0).round();
            if let Some(p) = ctx.shaper.path(ctx.db, line, x, baseline, false) {
                pb.push_path(&p);
            }
        }
        pb.finish()
    }

    fn minute_dots(&self, origin: (f32, f32), lit: Option<u32>) -> Vec<tiny_skia::Path> {
        let Mode::Grid { cell, dots: true, .. } = &self.mode else { return Vec::new() };
        let (gx, gy) = self.grid_origin(origin, *cell);
        let y = gy + cell * GRID.len() as f32 + cell * 0.3;
        let cx = gx + cell * GRID_COLUMNS as f32 / 2.0;
        (0..4u32)
            .filter(|i| lit.is_none_or(|n| *i < n))
            .filter_map(|i| paint::circle(cx + (i as f32 - 1.5) * cell * 0.75, y, cell * 0.12))
            .collect()
    }

    /// Unlit grid letters and dots, the date.
    pub fn static_layer(&self, ctx: &mut Ctx<'_>, origin: (f32, f32), now: Timestamp) -> Layer {
        let mut layer = Layer::default();
        if let Mode::Grid { .. } = self.mode {
            let all: Vec<(usize, usize)> =
                (0..GRID.len()).flat_map(|r| (0..GRID_COLUMNS).map(move |c| (r, c))).collect();
            if let Some(p) = self.letters_path(ctx, origin, &all) {
                layer.dim.push(Item::solid(p, self.dim));
            }
            for p in self.minute_dots(origin, None) {
                layer.dim.push(Item::solid(p, self.dim));
            }
        }
        if let Some(date) = &self.date {
            let align = if matches!(self.mode, Mode::Grid { .. }) { Align::Center } else { self.align };
            date.draw(ctx, &mut layer, origin, self.width, self.body_h, now, align);
        }
        layer
    }

    /// The words of the moment.
    pub fn dynamic_layer(&self, ctx: &mut Ctx<'_>, origin: (f32, f32), now: Timestamp) -> Layer {
        let t = self.zone.wall_time(now);
        let mut layer = Layer::default();
        let Some(bbox) = paint::rect(origin.0, origin.1, self.width, self.body_h) else { return layer };
        match &self.mode {
            Mode::Sentence { extents, baselines } => {
                let (h, m) = (t.hour().unsigned_abs().into(), t.minute().unsigned_abs().into());
                let lines = Phrase::new(h, m, self.precision).lines();
                let laid: Vec<_> =
                    lines.iter().map(|l| ctx.shaper.layout(ctx.db, l, &self.style, ctx.k)).collect();
                // Centred in a panel (even padding), aligned to the anchor without one.
                let (block_x, block_w) = if self.panel {
                    let w = laid.iter().map(|l| l.width).fold(0.0, f32::max);
                    (((self.width - w) / 2.0).round(), w)
                } else {
                    (0.0, self.width)
                };
                // A single line ("noon") is centred on the two-line block.
                let single = lines.len() == 1;
                for (i, line) in laid.iter().enumerate().take(2) {
                    let baseline = if single {
                        let block = baselines[1] + extents[1].bottom;
                        ((block - line.top - line.bottom) / 2.0 + line.top).round()
                    } else {
                        baselines[i]
                    };
                    let x = origin.0 + block_x + align_x(self.align, block_w, line.width);
                    draw_line(ctx, &mut layer, line, &self.style, x, origin.1 + baseline, bbox);
                }
            }
            Mode::Grid { .. } => {
                let (h, m) = (t.hour().unsigned_abs().into(), t.minute().unsigned_abs().into());
                let phrase = Phrase::for_grid(h, m, self.precision);
                let cells: Vec<(usize, usize)> = phrase
                    .grid_cells()
                    .iter()
                    .flat_map(|&(r, c, n)| (c..c + n).map(move |c| (r, c)))
                    .collect();
                if let Some(p) = self.letters_path(ctx, origin, &cells) {
                    layer.ink.push(Item::fill(p, self.style.fill.clone(), bbox));
                }
                let fill = match &self.style.fill {
                    Paint::Solid(c) => *c,
                    other => other.primary(),
                };
                for p in self.minute_dots(origin, Some(phrase.extra)) {
                    layer.ink.push(Item::solid(p, fill));
                }
            }
        }
        layer
    }
}
