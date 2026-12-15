//! Effects: outline, drop shadows and glow around a [`Layer`]'s ink, and the
//! background panel with its own shadows.
//!
//! Shadows and glow are the ink's alpha mask, blurred (three box blurs ≈ a
//! Gaussian; at reduced resolution for large radii), tinted and composited
//! under the ink. Blur radii are CSS-like: `blur = 2σ`.

use horalux_core::color::Color;
use horalux_core::style::{Panel, Style};
use tiny_skia::{FillRule, Mask, Pixmap, PixmapPaint, Rect, Transform};

use crate::paint::{self, Item, Layer};

/// A shadow in px.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ShadowFx {
    pub dx: f32,
    pub dy: f32,
    pub blur: f32,
    pub color: Color,
}

/// The style's text effects in px.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Effects {
    pub outline: Option<(Color, f32)>,
    pub shadows: Vec<ShadowFx>,
    /// Glow: radius, colour, strength.
    pub glow: Option<(f32, Color, f32)>,
    /// Strength of the effects on unlit elements, 0..=1.
    pub dim: f32,
}

/// Extents around a box, px.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Sides {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Sides {
    /// The same extent on every side.
    pub fn all(v: f32) -> Self {
        Self { left: v, top: v, right: v, bottom: v }
    }

    /// The larger of two extents on each side.
    #[must_use]
    pub fn max(self, o: Self) -> Self {
        Self {
            left: self.left.max(o.left),
            top: self.top.max(o.top),
            right: self.right.max(o.right),
            bottom: self.bottom.max(o.bottom),
        }
    }
}

/// How far a blurred, offset shadow reaches beyond its shape.
fn shadow_sides(s: &ShadowFx) -> Sides {
    let reach = s.blur * 1.5 + 1.0;
    Sides {
        left: (reach - s.dx).max(0.0),
        top: (reach - s.dy).max(0.0),
        right: (reach + s.dx).max(0.0),
        bottom: (reach + s.dy).max(0.0),
    }
}

fn shadows(list: &[horalux_core::style::Shadow], k: f32) -> Vec<ShadowFx> {
    list.iter()
        .filter(|s| s.color.a > 0)
        .map(|s| ShadowFx { dx: s.offset[0] * k, dy: s.offset[1] * k, blur: s.blur * k, color: s.color })
        .collect()
}

impl Effects {
    /// The style's effects at `k` px per logical px.
    pub fn from_style(style: &Style, k: f32) -> Self {
        Self {
            outline: style
                .outline
                .as_ref()
                .filter(|o| o.width > 0.0 && o.color.a > 0)
                .map(|o| (o.color, o.width * k)),
            shadows: shadows(&style.shadow, k),
            glow: style
                .glow
                .as_ref()
                .filter(|g| g.radius > 0.0 && g.color.a > 0 && g.strength > 0.0)
                .map(|g| (g.radius * k, g.color, g.strength)),
            dim: if style.dim_effects.is_finite() { style.dim_effects.clamp(0.0, 1.0) } else { 0.0 },
        }
    }

    /// How far the effects reach beyond the ink.
    pub fn sides(&self) -> Sides {
        let mut s = Sides::all(self.outline.map_or(0.0, |(_, w)| w) + 1.0);
        for sh in &self.shadows {
            s = s.max(shadow_sides(sh));
        }
        if let Some((r, ..)) = self.glow {
            s = s.max(Sides::all(r * 1.5 + 1.0));
        }
        s
    }
}

/// The panel's shadows' reach beyond the panel.
pub(crate) fn panel_sides(panel: &Panel, k: f32) -> Sides {
    shadows(&panel.shadow, k).iter().fold(Sides::default(), |acc, s| acc.max(shadow_sides(s)))
}

/// Draw the panel (shadows, fill, border) into `pm` at `r` with corner
/// radius `radius` (px).
pub(crate) fn draw_panel(pm: &mut Pixmap, panel: &Panel, r: Rect, k: f32, radius: f32) {
    let Some(shape) = paint::rounded_rect(r, radius) else { return };
    let fx = shadows(&panel.shadow, k);
    if !fx.is_empty()
        && let Some(mut mask) = Mask::new(pm.width(), pm.height())
    {
        mask.fill_path(&shape, FillRule::Winding, true, Transform::identity());
        let (w, h) = (pm.width() as usize, pm.height() as usize);
        for s in &fx {
            let blurred = blur(mask.data(), w, h, s.blur / 2.0);
            let m = MaskRef {
                data: &blurred,
                width: w,
                height: h,
                x: s.dx.round() as i32,
                y: s.dy.round() as i32,
            };
            composite_mask(pm, &m, s.color, 1.0, Some(mask.data()));
        }
    }
    paint::draw_item(pm, &Item::fill(shape, panel.fill.clone(), r), None, Transform::identity());
    if let Some(b) = panel.border.as_ref().filter(|b| b.width > 0.0 && b.color.a > 0) {
        let w = b.width * k;
        let inner =
            Rect::from_ltrb(r.left() + w / 2.0, r.top() + w / 2.0, r.right() - w / 2.0, r.bottom() - w / 2.0);
        if let Some(path) = inner.and_then(|i| paint::rounded_rect(i, (radius - w / 2.0).max(0.0))) {
            paint::draw_item(
                pm,
                &Item::stroke(path, b.color, w, tiny_skia::LineCap::Butt),
                None,
                Transform::identity(),
            );
        }
    }
}

/// Reusable buffers for [`draw_layer`].
#[derive(Debug, Default)]
pub(crate) struct Scratch {
    ink: Option<Pixmap>,
}

impl Scratch {
    /// Bytes held.
    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.ink.as_ref().map_or(0, |p| p.data().len())
    }
}

/// Draw a layer onto `canvas`: `under` items, shadows and glow, `dim`
/// items, the ink with its outline, then `over` items. Effects are computed
/// only over the ink's bounding box (plus the effects' reach), not the whole
/// canvas.
pub(crate) fn draw_layer(canvas: &mut Pixmap, layer: &Layer, fx: &Effects, scratch: &mut Scratch) {
    let id = Transform::identity();
    for item in &layer.under {
        paint::draw_item(canvas, item, None, id);
    }
    let dim_fx = fx.dim > 0.0;
    if !dim_fx {
        for item in &layer.dim {
            paint::draw_item(canvas, item, None, id);
        }
    }
    draw_with_effects(canvas, layer, fx, scratch, dim_fx);
    for item in &layer.over {
        paint::draw_item(canvas, item, None, id);
    }
}

fn draw_with_effects(canvas: &mut Pixmap, layer: &Layer, fx: &Effects, scratch: &mut Scratch, dim_fx: bool) {
    let outline = fx.outline.map_or(0.0, |(_, w)| w);
    let dims: &[Item] = if dim_fx { &layer.dim } else { &[] };
    let Some(bounds) = layer.ink.iter().chain(dims).map(|i| (i.path.bounds(), i.bleed(outline))).fold(
        None,
        |acc, (b, e)| {
            let (l, t, r, bt) = (b.left() - e, b.top() - e, b.right() + e, b.bottom() + e);
            Some(match acc {
                None => (l, t, r, bt),
                Some((al, at, ar, ab)) => {
                    (f32::min(al, l), f32::min(at, t), f32::max(ar, r), f32::max(ab, bt))
                }
            })
        },
    ) else {
        return;
    };
    let sides = fx.sides();
    let (cw, ch) = (canvas.width() as f32, canvas.height() as f32);
    let x0 = (bounds.0 - sides.left).floor().clamp(0.0, cw);
    let y0 = (bounds.1 - sides.top).floor().clamp(0.0, ch);
    let x1 = (bounds.2 + sides.right).ceil().clamp(0.0, cw);
    let y1 = (bounds.3 + sides.bottom).ceil().clamp(0.0, ch);
    let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
    if w == 0 || h == 0 {
        return;
    }
    let ink = match scratch.ink.take() {
        Some(mut p) if p.width() == w && p.height() == h => {
            p.fill(tiny_skia::Color::TRANSPARENT);
            Some(p)
        }
        _ => Pixmap::new(w, h),
    };
    let Some(mut ink) = ink else { return };
    let ts = Transform::from_translate(-x0, -y0);
    for item in &layer.ink {
        paint::draw_item(&mut ink, item, fx.outline, ts);
    }
    let (ox, oy) = (x0 as i32, y0 as i32);
    if !fx.shadows.is_empty() || fx.glow.is_some() {
        let mut alpha: Vec<u8> = ink.pixels().iter().map(|p| p.alpha()).collect();
        // Shapes whose effects do not follow their pixels: faint items with
        // full effects, and unlit items with weak ones.
        let full: Vec<&Item> = layer.ink.iter().filter(|i| i.full_effects).collect();
        let weak: Vec<&Item> = dims.iter().collect();
        for (items, weight) in [(full, 1.0), (weak, fx.dim)] {
            if items.is_empty() {
                continue;
            }
            let Some(mut m) = Mask::new(w, h) else { continue };
            for item in items {
                coverage(&mut m, item, outline, ts);
            }
            let k = (weight * 256.0) as u32;
            for (a, &c) in alpha.iter_mut().zip(m.data()) {
                *a = (*a).max(((u32::from(c) * k) >> 8).min(255) as u8);
            }
        }
        let (wu, hu) = (w as usize, h as usize);
        let mut cache: Vec<(f32, Vec<u8>)> = Vec::new();
        let blurred = |cache: &mut Vec<(f32, Vec<u8>)>, sigma: f32| -> usize {
            if let Some(i) = cache.iter().position(|(s, _)| (s - sigma).abs() < 0.01) {
                return i;
            }
            cache.push((sigma, blur(&alpha, wu, hu, sigma)));
            cache.len() - 1
        };
        for s in &fx.shadows {
            let i = blurred(&mut cache, s.blur / 2.0);
            let (x, y) = (ox + s.dx.round() as i32, oy + s.dy.round() as i32);
            let m = MaskRef { data: &cache[i].1, width: wu, height: hu, x, y };
            composite_mask(canvas, &m, s.color, 1.0, None);
        }
        if let Some((r, color, strength)) = fx.glow {
            let i = blurred(&mut cache, r / 2.0);
            let m = MaskRef { data: &cache[i].1, width: wu, height: hu, x: ox, y: oy };
            composite_mask(canvas, &m, color, strength, None);
        }
    }
    // Unlit elements sit above the shadows and under the lit ones, with a
    // weak outline.
    let weak_outline = fx.outline.map(|(c, w)| (c.with_alpha_factor(fx.dim), w));
    for item in dims {
        paint::draw_item(canvas, item, weak_outline, Transform::identity());
    }
    canvas.draw_pixmap(ox, oy, ink.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    scratch.ink = Some(ink);
}

/// Add an item's shape (with its outline) at full coverage to a mask.
fn coverage(m: &mut Mask, item: &Item, outline: f32, ts: Transform) {
    let ow = outline * item.outline_scale;
    let stroked = |width: f32, cap: tiny_skia::LineCap| {
        let stroke = tiny_skia::Stroke {
            width,
            line_cap: cap,
            line_join: tiny_skia::LineJoin::Round,
            ..Default::default()
        };
        item.path.stroke(&stroke, 1.0)
    };
    match &item.fill {
        paint::Fill::Paint { .. } => {
            m.fill_path(&item.path, FillRule::Winding, true, ts);
            if ow > 0.0
                && let Some(p) = stroked(2.0 * ow + item.embolden, tiny_skia::LineCap::Butt)
            {
                m.fill_path(&p, FillRule::Winding, true, ts);
            }
        }
        paint::Fill::Stroke { width, cap, .. } => {
            if let Some(p) = stroked(width + 2.0 * ow, *cap) {
                m.fill_path(&p, FillRule::Winding, true, ts);
            }
        }
        paint::Fill::Image { .. } => m.fill_path(&item.path, FillRule::Winding, true, ts),
    }
}

/// An alpha mask placed at `(x, y)` on a canvas.
struct MaskRef<'a> {
    data: &'a [u8],
    width: usize,
    height: usize,
    x: i32,
    y: i32,
}

/// Composite `color × mask × strength` onto `pm`. With `cutout` (a
/// canvas-sized mask), the result is hidden where the cutout is opaque (a
/// panel's shadow must not darken a translucent panel itself).
fn composite_mask(pm: &mut Pixmap, m: &MaskRef<'_>, color: Color, strength: f32, cutout: Option<&[u8]>) {
    let (w, h) = (pm.width() as i32, pm.height() as i32);
    let ca = u32::from(color.a);
    let k = (strength.clamp(0.0, 8.0) * 256.0) as u32;
    let (mw, mh) = (m.width as i32, m.height as i32);
    let (ys, ye) = (m.y.max(0), (m.y + mh).min(h));
    let (xs, xe) = (m.x.max(0), (m.x + mw).min(w));
    let data = pm.data_mut();
    for y in ys..ye {
        let mrow = ((y - m.y) * mw) as usize;
        for x in xs..xe {
            let mv = u32::from(m.data[mrow + (x - m.x) as usize]);
            if mv == 0 {
                continue;
            }
            let i = (y * w + x) as usize;
            let mv = ((mv * k) >> 8).min(255);
            let mv = match cutout {
                Some(c) => mv * (255 - u32::from(c[i])) / 255,
                None => mv,
            };
            let a = mv * ca / 255;
            if a == 0 {
                continue;
            }
            let px = &mut data[i * 4..i * 4 + 4];
            let inv = 255 - a;
            px[0] = ((u32::from(color.r) * a + u32::from(px[0]) * inv + 127) / 255) as u8;
            px[1] = ((u32::from(color.g) * a + u32::from(px[1]) * inv + 127) / 255) as u8;
            px[2] = ((u32::from(color.b) * a + u32::from(px[2]) * inv + 127) / 255) as u8;
            px[3] = ((255 * a + u32::from(px[3]) * inv + 127) / 255) as u8;
        }
    }
}

/// Box sizes for three box blurs approximating a Gaussian of `sigma`.
fn box_radii(sigma: f32) -> [usize; 3] {
    let n = 3.0;
    let ideal = (12.0 * sigma * sigma / n + 1.0).sqrt();
    let mut wl = ideal.floor() as i64;
    if wl % 2 == 0 {
        wl -= 1;
    }
    let wl = wl.max(1);
    let wu = wl + 2;
    let wlf = wl as f32;
    let m = ((12.0 * sigma * sigma - n * wlf * wlf - 4.0 * n * wlf - 3.0 * n) / (-4.0 * wlf - 4.0)).round()
        as i64;
    let size = |i: i64| if i < m { wl } else { wu };
    [0, 1, 2].map(|i| ((size(i) - 1) / 2).max(0) as usize)
}

/// Blur an alpha mask (`w × h`) with a Gaussian of `sigma` px. Large blurs
/// run at a reduced resolution.
pub(crate) fn blur(src: &[u8], w: usize, h: usize, sigma: f32) -> Vec<u8> {
    if sigma < 0.3 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let f = if sigma > 6.0 { ((sigma / 3.0).floor() as usize).clamp(2, 8) } else { 1 };
    if f == 1 {
        let mut a = src.to_vec();
        blur_full(&mut a, w, h, sigma);
        return a;
    }
    // Downsample by averaging f × f blocks.
    let (sw, sh) = (w.div_ceil(f), h.div_ceil(f));
    let mut small = vec![0u8; sw * sh];
    for sy in 0..sh {
        for sx in 0..sw {
            let (mut sum, mut n) = (0u32, 0u32);
            for y in sy * f..((sy + 1) * f).min(h) {
                for x in sx * f..((sx + 1) * f).min(w) {
                    sum += u32::from(src[y * w + x]);
                    n += 1;
                }
            }
            small[sy * sw + sx] = (sum / n.max(1)) as u8;
        }
    }
    blur_full(&mut small, sw, sh, sigma / f as f32);
    // Upsample bilinearly (sample centres).
    let mut out = vec![0u8; w * h];
    let ff = f as f32;
    for y in 0..h {
        let fy = ((y as f32 + 0.5) / ff - 0.5).clamp(0.0, (sh - 1) as f32);
        let (y0, ty) = (fy.floor() as usize, fy.fract());
        let y1 = (y0 + 1).min(sh - 1);
        for x in 0..w {
            let fx = ((x as f32 + 0.5) / ff - 0.5).clamp(0.0, (sw - 1) as f32);
            let (x0, tx) = (fx.floor() as usize, fx.fract());
            let x1 = (x0 + 1).min(sw - 1);
            let p = |xx: usize, yy: usize| f32::from(small[yy * sw + xx]);
            let top = p(x0, y0) * (1.0 - tx) + p(x1, y0) * tx;
            let bot = p(x0, y1) * (1.0 - tx) + p(x1, y1) * tx;
            out[y * w + x] = (top * (1.0 - ty) + bot * ty).round() as u8;
        }
    }
    out
}

fn blur_full(a: &mut [u8], w: usize, h: usize, sigma: f32) {
    let mut tmp = vec![0u8; a.len()];
    for r in box_radii(sigma) {
        if r == 0 {
            continue;
        }
        box_pass(a, &mut tmp, w, h, r, 1, w);
        box_pass(&tmp, a, h, w, r, w, 1);
    }
}

/// One box blur along lines: `n` samples per line `step` apart, lines
/// `stride` apart; zero outside.
fn box_pass(src: &[u8], dst: &mut [u8], n: usize, lines: usize, r: usize, step: usize, stride: usize) {
    let div = (2 * r + 1) as u32;
    for line in 0..lines {
        let base = line * stride;
        let at = |i: usize| u32::from(src[base + i * step]);
        let mut sum: u32 = (0..=r.min(n - 1)).map(at).sum();
        for i in 0..n {
            dst[base + i * step] = ((sum + div / 2) / div) as u8;
            if i + r + 1 < n {
                sum += at(i + r + 1);
            }
            if i >= r {
                sum -= at(i - r);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blur_spreads_and_keeps_mass() {
        let (w, h) = (64, 64);
        let mut m = vec![0u8; w * h];
        for y in 24..40 {
            for x in 24..40 {
                m[y * w + x] = 255;
            }
        }
        let total: u32 = m.iter().map(|&v| u32::from(v)).sum();
        for sigma in [0.0, 1.0, 3.0, 10.0] {
            let b = blur(&m, w, h, sigma);
            let t: u32 = b.iter().map(|&v| u32::from(v)).sum();
            assert!((t as f32 - total as f32).abs() / (total as f32) < 0.06, "sigma {sigma}: {t} vs {total}");
            if sigma > 0.0 {
                assert!(b[23 * w + 32] > 0, "spreads at sigma {sigma}");
            }
        }
        assert_eq!(box_radii(2.0).len(), 3);
        assert!(blur(&[], 0, 0, 5.0).is_empty());
    }

    #[test]
    fn faint_items_can_keep_full_effects() {
        let fx = Effects { glow: Some((6.0, Color::WHITE, 1.0)), ..Effects::default() };
        let line = paint::segment(10.0, 20.0, 50.0, 20.0).unwrap();
        let halo = |color: Color, full: bool| {
            let mut item = Item::stroke(line.clone(), color, 3.0, tiny_skia::LineCap::Butt);
            item.full_effects = full;
            let layer = Layer { ink: vec![item], ..Layer::default() };
            let mut pm = Pixmap::new(60, 40).unwrap();
            draw_layer(&mut pm, &layer, &fx, &mut Scratch::default());
            pm.pixel(30, 24).unwrap().alpha()
        };
        let solid = halo(Color::rgb(20, 20, 20), false);
        let faint_full = halo(Color::rgba(20, 20, 20, 153), true);
        let faint = halo(Color::rgba(20, 20, 20, 153), false);
        assert!(solid > 20, "{solid}");
        assert!(faint_full.abs_diff(solid) <= 2, "{faint_full} vs {solid}");
        assert!(faint + 5 < solid, "{faint} vs {solid}");
    }

    #[test]
    fn composite_stays_premultiplied() {
        let mut pm = Pixmap::new(8, 8).unwrap();
        let mask = vec![200u8; 64];
        let m = MaskRef { data: &mask, width: 8, height: 8, x: 2, y: -1 };
        composite_mask(&mut pm, &m, Color::rgba(255, 128, 0, 180), 2.0, None);
        assert!(pm.pixels().iter().all(|p| p.red() <= p.alpha() && p.green() <= p.alpha()));
        assert_eq!(pm.pixel(0, 0).map(|p| p.alpha()), Some(0), "shifted right by 2");
    }
}
