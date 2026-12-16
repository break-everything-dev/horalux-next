//! Font samples for pickers: a short text in one family, plain (no panel,
//! no effects), as cheaply as possible.
//!
//! [`TextSampler`] keeps fontconfig loaded while it lives (so each sample
//! costs well under a millisecond after the first) but keeps only the last
//! [`TextSampler::KEEP`] families' font files open: scrolling through hundreds
//! of families never maps them all. Drop the sampler (or call
//! [`TextSampler::release`]) when the picker closes. [`render_text_sample`]
//! is the one-off form.

use std::collections::VecDeque;

use horalux_core::color::{Color, Paint};
use horalux_core::frame::{Frame, Scale};
use horalux_core::style::TextTransform;
use tiny_skia::{Pixmap, Transform};

use crate::fonts::{FontDb, FontRequest};
use crate::paint::{self, Item};
use crate::scene::LineStyle;
use crate::text::Shaper;

/// Renders font samples for pickers: a short text in one family, plain (no
/// panel, no effects). It keeps fontconfig loaded while it lives, so samples
/// after the first are cheap, but keeps only the last [`TextSampler::KEEP`]
/// families' font files open. Drop it, or call [`TextSampler::release`], when
/// the picker closes.
#[derive(Debug, Default)]
pub struct TextSampler {
    db: FontDb,
    shaper: Shaper,
    recent: VecDeque<FontRequest>,
}

impl TextSampler {
    /// How many families stay open between samples.
    pub const KEEP: usize = 8;

    /// A sampler with nothing loaded yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// `text` (one line) in `family` (any `font.family` value, including
    /// fontconfig lists and `builtin:` fonts) at `px` logical px, regular
    /// weight, in `color`, at output `scale`. The frame fits the text's ink
    /// plus a 1 px margin; it is empty for empty text.
    pub fn render(&mut self, family: &str, text: &str, px: f32, color: Color, scale: Scale) -> Frame {
        let req = FontRequest { family: family.to_owned(), weight: 400, italic: false };
        let style = LineStyle {
            req: req.clone(),
            size: if px.is_finite() { px.clamp(4.0, 400.0) } else { 16.0 },
            fill: Paint::Solid(color),
            letter_spacing: 0.0,
            transform: TextTransform::None,
            opacity: 1.0,
            features: Vec::new(),
            ghost: None,
            tiles: None,
        };
        // Samples are small: cap the size in pixels (and so the frame).
        let k = scale.as_f32().min(512.0 / style.size);
        let line = self.shaper.layout(&mut self.db, text, &style, k);
        let frame = (|| {
            let (w, h) = ((line.width.ceil() + 2.0) as u32, (line.top + line.bottom).ceil() as u32 + 2);
            if line.glyphs.is_empty() || line.width <= 0.0 {
                return None;
            }
            let mut pm = Pixmap::new(w.min(crate::MAX_SIDE), h.min(crate::MAX_SIDE))?;
            let baseline = (line.top + 1.0).round();
            for (bitmap, rect) in self.shaper.images(&mut self.db, &line, 1.0, baseline) {
                paint::draw_item(&mut pm, &Item::image(bitmap, rect), None, Transform::identity());
            }
            if let Some(path) = self.shaper.path(&mut self.db, &line, 1.0, baseline, false) {
                let mut item = Item::solid(path, color);
                item.embolden = line.embolden;
                paint::draw_item(&mut pm, &item, None, Transform::identity());
            }
            Some(crate::renderer::pixmap_to_frame(&pm, scale))
        })()
        .unwrap_or_else(|| Frame::new(0, 0, scale));
        self.remember(req);
        frame
    }

    fn remember(&mut self, req: FontRequest) {
        self.recent.retain(|r| *r != req);
        self.recent.push_back(req);
        if self.recent.len() > Self::KEEP {
            self.recent.pop_front();
            let keep: Vec<FontRequest> = self.recent.iter().cloned().collect();
            self.db.retain(&keep);
            // Cached digit widths refer to closed faces; start afresh.
            self.shaper = Shaper::default();
        }
    }

    /// Close every font file and unload fontconfig until the next sample.
    pub fn release(&mut self) {
        self.recent.clear();
        self.db.retain(&[]);
        self.db.end_batch();
        self.shaper = Shaper::default();
    }

    /// How many font faces are open (for tests and diagnostics).
    pub fn open_faces(&self) -> usize {
        self.db.face_count()
    }
}

/// One sample with a throw-away [`TextSampler`]: simple, but loads
/// fontconfig every time (milliseconds); prefer a sampler for lists.
pub fn render_text_sample(family: &str, text: &str, px: f32, color: Color, scale: Scale) -> Frame {
    TextSampler::new().render(family, text, px, color, scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_render_and_stay_small() {
        let mut s = TextSampler::new();
        let f = s.render("sans-serif", "10:09", 24.0, Color::WHITE, Scale::ONE);
        assert!(f.width() > 40 && f.height() > 12 && f.height() < 40, "{f:?}");
        assert!(f.is_valid_premultiplied() && f.content_bounds().is_some());
        let big = s.render("sans-serif", "10:09", 24.0, Color::WHITE, Scale::from_f64(2.0));
        assert!(big.width() >= 2 * f.width() - 4);
        assert!(
            s.render("builtin:segment", "10:09", 24.0, Color::BLACK, Scale::ONE).content_bounds().is_some()
        );
        assert!(s.render("sans-serif", "", 24.0, Color::WHITE, Scale::ONE).is_empty());
        let _ = s.render("sans-serif", "x", f32::NAN, Color::WHITE, Scale::ONE);
        let f = render_text_sample("monospace", "10:09", 16.0, Color::WHITE, Scale::ONE);
        assert!(f.content_bounds().is_some());
    }

    #[test]
    fn only_recent_families_stay_open() {
        let mut s = TextSampler::new();
        let families = crate::list_font_families();
        for f in families.iter().filter(|f| !f.builtin).take(30) {
            let _ = s.render(&f.name, "10:09", 18.0, Color::WHITE, Scale::ONE);
        }
        // Each family may also open a fallback face, but nothing piles up.
        assert!(s.open_faces() <= 2 * TextSampler::KEEP, "{} faces open", s.open_faces());
        s.release();
        assert_eq!(s.open_faces(), 0);
    }
}
