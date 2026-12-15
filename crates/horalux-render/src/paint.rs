//! Drawing primitives: what a face hands to the compositor ([`Layer`] of
//! [`Item`]s), style paints as tiny-skia shaders, and shape helpers.

use horalux_core::color::{Color, Paint};
use tiny_skia::{
    FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Path, PathBuilder, Pixmap, Point,
    RadialGradient, Rect, Shader, SpreadMode, Stroke, Transform,
};

/// How an item is painted.
#[derive(Debug, Clone)]
pub(crate) enum Fill {
    /// Fill the path with a style paint; gradients span `bbox`.
    Paint { paint: Paint, bbox: Rect },
    /// Stroke the path (thin lines: hands, ticks, rims).
    Stroke { color: Color, width: f32, cap: LineCap },
    /// Draw an image (a colour emoji) into `rect`; the path is the rect.
    Image { pixmap: std::sync::Arc<crate::fonts::Bitmap>, rect: Rect },
}

/// One shape to draw.
#[derive(Debug, Clone)]
pub(crate) struct Item {
    pub path: Path,
    pub fill: Fill,
    /// Opacity multiplier.
    pub alpha: f32,
    /// Synthetic bold: also stroke the outline with the fill at this width (px).
    pub embolden: f32,
    /// Multiplier for the style's outline width (smaller for small text).
    pub outline_scale: f32,
    /// Give the item full-strength effects even if it is drawn faint (the
    /// shape, not its pixels, casts the shadows and glow).
    pub full_effects: bool,
}

impl Item {
    /// An image (colour glyph) drawn into `rect`.
    pub fn image(bitmap: std::sync::Arc<crate::fonts::Bitmap>, rect: Rect) -> Self {
        Self {
            path: PathBuilder::from_rect(rect),
            fill: Fill::Image { pixmap: bitmap, rect },
            alpha: 1.0,
            embolden: 0.0,
            outline_scale: 1.0,
            full_effects: false,
        }
    }

    /// A filled item.
    pub fn fill(path: Path, paint: Paint, bbox: Rect) -> Self {
        Self {
            path,
            fill: Fill::Paint { paint, bbox },
            alpha: 1.0,
            embolden: 0.0,
            outline_scale: 1.0,
            full_effects: false,
        }
    }

    /// A solid-colour item.
    pub fn solid(path: Path, color: Color) -> Self {
        let bbox = path.bounds();
        Self::fill(path, Paint::Solid(color), bbox)
    }

    /// A stroked item.
    pub fn stroke(path: Path, color: Color, width: f32, cap: LineCap) -> Self {
        Self {
            path,
            fill: Fill::Stroke { color, width, cap },
            alpha: 1.0,
            embolden: 0.0,
            outline_scale: 1.0,
            full_effects: false,
        }
    }

    /// With an opacity multiplier.
    #[must_use]
    pub fn with_alpha(mut self, alpha: f32) -> Self {
        self.alpha *= alpha;
        self
    }

    /// With full-strength effects (see [`Item::full_effects`]).
    #[must_use]
    pub fn with_full_effects(mut self) -> Self {
        self.full_effects = true;
        self
    }

    /// Whether nothing of the fill is visible (hollow, outline-only shapes).
    pub fn is_transparent(&self) -> bool {
        match &self.fill {
            Fill::Paint { paint, .. } => match paint {
                Paint::Solid(c) => c.a == 0,
                Paint::Linear { linear: s, .. } | Paint::Radial { radial: s } => s.iter().all(|c| c.a == 0),
            },
            Fill::Stroke { color, .. } => color.a == 0,
            Fill::Image { .. } => false,
        }
    }
}

/// What a face draws at one moment, back to front: `under` as is (dials,
/// tiles); `dim`, the unlit elements (unlit dots and letters, ghost
/// segments), with the style's effects at `dim_effects` strength; `ink`
/// with the style's outline, shadows and glow; `over` as is, on top (tile
/// hinges).
#[derive(Debug, Clone, Default)]
pub(crate) struct Layer {
    pub under: Vec<Item>,
    pub dim: Vec<Item>,
    pub ink: Vec<Item>,
    pub over: Vec<Item>,
}

/// A style colour as a tiny-skia colour, with an extra opacity.
pub(crate) fn sk_color(c: Color, alpha: f32) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba8(c.r, c.g, c.b, (f32::from(c.a) * alpha.clamp(0.0, 1.0)).round() as u8)
}

/// A paint as a shader over `bbox`. Gradient angles are CSS-like: 0° points
/// up, 90° right.
pub(crate) fn shader(paint: &Paint, bbox: Rect, alpha: f32) -> Shader<'static> {
    let stops = |colors: &[Color]| -> Vec<GradientStop> {
        let n = colors.len().max(2) - 1;
        colors
            .iter()
            .enumerate()
            .map(|(i, c)| GradientStop::new(i as f32 / n as f32, sk_color(*c, alpha)))
            .collect()
    };
    let solid = |c: Color| Shader::SolidColor(sk_color(c, alpha));
    match paint {
        Paint::Solid(c) => solid(*c),
        Paint::Linear { linear, angle } => {
            let Some(first) = linear.first() else { return solid(Color::WHITE) };
            if linear.len() < 2 {
                return solid(*first);
            }
            let a = angle.to_radians();
            let (dx, dy) = (a.sin(), -a.cos());
            let len = (bbox.width() * dx.abs() + bbox.height() * dy.abs()).max(1.0) / 2.0;
            let (cx, cy) = (bbox.x() + bbox.width() / 2.0, bbox.y() + bbox.height() / 2.0);
            LinearGradient::new(
                Point::from_xy(cx - dx * len, cy - dy * len),
                Point::from_xy(cx + dx * len, cy + dy * len),
                stops(linear),
                SpreadMode::Pad,
                Transform::identity(),
            )
            .unwrap_or_else(|| solid(*first))
        }
        Paint::Radial { radial } => {
            let Some(first) = radial.first() else { return solid(Color::WHITE) };
            if radial.len() < 2 {
                return solid(*first);
            }
            let c = Point::from_xy(bbox.x() + bbox.width() / 2.0, bbox.y() + bbox.height() / 2.0);
            let r = (bbox.width().hypot(bbox.height()) / 2.0).max(1.0);
            RadialGradient::new(c, 0.0, c, r, stops(radial), SpreadMode::Pad, Transform::identity())
                .unwrap_or_else(|| solid(*first))
        }
    }
}

fn sk_paint(shader: Shader<'static>) -> tiny_skia::Paint<'static> {
    tiny_skia::Paint { shader, anti_alias: true, ..tiny_skia::Paint::default() }
}

/// Draw an item, optionally with an outline (colour, width px) under it,
/// moved by `ts` (paths and gradients alike).
pub(crate) fn draw_item(pm: &mut Pixmap, item: &Item, outline: Option<(Color, f32)>, ts: Transform) {
    let transparent = item.is_transparent();
    let outline = outline.map(|(c, w)| (c, w * item.outline_scale));
    match &item.fill {
        Fill::Paint { paint, bbox } => {
            if let Some((color, w)) = outline.filter(|(c, w)| *w > 0.0 && c.a > 0) {
                // The outline shows `w` outside the glyph; hollow shapes get a centred line.
                let width = if transparent { w } else { 2.0 * w + item.embolden };
                let stroke = Stroke { width, line_join: LineJoin::Round, ..Stroke::default() };
                pm.stroke_path(
                    &item.path,
                    &sk_paint(Shader::SolidColor(sk_color(color, item.alpha))),
                    &stroke,
                    ts,
                    None,
                );
            }
            if !transparent {
                let p = sk_paint(shader(paint, *bbox, item.alpha));
                pm.fill_path(&item.path, &p, FillRule::Winding, ts, None);
                if item.embolden > 0.0 {
                    let stroke =
                        Stroke { width: item.embolden, line_join: LineJoin::Round, ..Stroke::default() };
                    pm.stroke_path(&item.path, &p, &stroke, ts, None);
                }
            }
        }
        Fill::Image { pixmap, rect } => {
            let pm_src = &pixmap.pixmap;
            let ts = ts
                .pre_translate(rect.x(), rect.y())
                .pre_scale(rect.width() / pm_src.width() as f32, rect.height() / pm_src.height() as f32);
            let paint = tiny_skia::PixmapPaint {
                opacity: item.alpha.clamp(0.0, 1.0),
                quality: tiny_skia::FilterQuality::Bilinear,
                ..tiny_skia::PixmapPaint::default()
            };
            pm.draw_pixmap(0, 0, pm_src.as_ref(), &paint, ts, None);
        }
        Fill::Stroke { color, width, cap } => {
            if let Some((oc, w)) = outline.filter(|(c, w)| *w > 0.0 && c.a > 0) {
                let stroke = Stroke {
                    width: width + 2.0 * w,
                    line_cap: *cap,
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                };
                pm.stroke_path(
                    &item.path,
                    &sk_paint(Shader::SolidColor(sk_color(oc, item.alpha))),
                    &stroke,
                    ts,
                    None,
                );
            }
            if !transparent {
                let stroke =
                    Stroke { width: *width, line_cap: *cap, line_join: LineJoin::Round, ..Stroke::default() };
                pm.stroke_path(
                    &item.path,
                    &sk_paint(Shader::SolidColor(sk_color(*color, item.alpha))),
                    &stroke,
                    ts,
                    None,
                );
            }
        }
    }
}

impl Item {
    /// How far the item's pixels can reach beyond its path's bounds, px.
    pub fn bleed(&self, outline: f32) -> f32 {
        let stroke = match &self.fill {
            Fill::Stroke { width, .. } => width / 2.0 + outline,
            Fill::Paint { .. } => outline + self.embolden / 2.0,
            Fill::Image { .. } => 0.0,
        };
        // Square caps and round joins reach a little further than half a width.
        stroke * 1.5 + 1.0
    }
}

/// A rounded rectangle (radius clamped to half the shorter side).
pub(crate) fn rounded_rect(r: Rect, radius: f32) -> Option<Path> {
    let rad = radius.clamp(0.0, r.width().min(r.height()) / 2.0);
    if rad <= 0.01 {
        return Some(PathBuilder::from_rect(r));
    }
    // Cubic approximation of a quarter circle.
    let k = rad * 0.552_284_8;
    let (l, t, rt, b) = (r.left(), r.top(), r.right(), r.bottom());
    let mut pb = PathBuilder::new();
    pb.move_to(l + rad, t);
    pb.line_to(rt - rad, t);
    pb.cubic_to(rt - rad + k, t, rt, t + rad - k, rt, t + rad);
    pb.line_to(rt, b - rad);
    pb.cubic_to(rt, b - rad + k, rt - rad + k, b, rt - rad, b);
    pb.line_to(l + rad, b);
    pb.cubic_to(l + rad - k, b, l, b - rad + k, l, b - rad);
    pb.line_to(l, t + rad);
    pb.cubic_to(l, t + rad - k, l + rad - k, t, l + rad, t);
    pb.close();
    pb.finish()
}

/// A circle.
pub(crate) fn circle(cx: f32, cy: f32, r: f32) -> Option<Path> {
    PathBuilder::from_circle(cx, cy, r.max(0.01))
}

/// A straight line.
pub(crate) fn segment(x0: f32, y0: f32, x1: f32, y1: f32) -> Option<Path> {
    let mut pb = PathBuilder::new();
    pb.move_to(x0, y0);
    pb.line_to(x1, y1);
    pb.finish()
}

/// A closed polygon.
pub(crate) fn polygon(points: &[(f32, f32)]) -> Option<Path> {
    let (first, rest) = points.split_first()?;
    let mut pb = PathBuilder::new();
    pb.move_to(first.0, first.1);
    for p in rest {
        pb.line_to(p.0, p.1);
    }
    pb.close();
    pb.finish()
}

/// A rectangle from position and size; `None` for empty or non-finite input.
pub(crate) fn rect(x: f32, y: f32, w: f32, h: f32) -> Option<Rect> {
    Rect::from_xywh(x, y, w.max(0.01), h.max(0.01))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_and_paints_draw() {
        let mut pm = Pixmap::new(40, 40).unwrap();
        let r = rect(4.0, 4.0, 32.0, 20.0).unwrap();
        let path = rounded_rect(r, 100.0).unwrap();
        for paint in [
            Paint::Solid(Color::rgb(200, 0, 0)),
            Paint::Linear { linear: vec![Color::WHITE, Color::BLACK], angle: 90.0 },
            Paint::Linear { linear: vec![Color::WHITE], angle: 0.0 },
            Paint::Radial { radial: vec![Color::WHITE, Color::TRANSPARENT] },
            Paint::Radial { radial: vec![] },
        ] {
            draw_item(
                &mut pm,
                &Item::fill(path.clone(), paint, r),
                Some((Color::BLACK, 1.0)),
                Transform::identity(),
            );
        }
        let line = segment(2.0, 2.0, 30.0, 30.0).unwrap();
        let item = Item::stroke(line, Color::WHITE, 2.0, LineCap::Round);
        assert!(item.bleed(1.0) > 2.0);
        draw_item(&mut pm, &item, Some((Color::BLACK, 1.0)), Transform::identity());
        assert!(pm.pixels().iter().any(|p| p.alpha() == 255));
        assert!(polygon(&[]).is_none());
        assert!(circle(5.0, 5.0, 0.0).is_some());
    }
}
