//! [`Renderer`]: turns a [`Scene`] and an instant into a [`Frame`].
//!
//! Per output scale it caches the day's layout, the frame geometry and a
//! *base* pixmap (panel plus the face's static layer with its effects). A
//! tick copies the base, draws the dynamic layer with its effects on top and
//! converts the result to premultiplied ARGB. The frame size depends only on
//! the scene, the scale and the day, so it is stable from tick to tick.

use horalux_core::frame::{BlurRegion, Frame, Scale};
use jiff::Timestamp;
use jiff::civil::Date;
use tiny_skia::{Pixmap, Rect};

use crate::effects::{self, Effects, Scratch, Sides};
use crate::faces::{Ctx, FaceLayout};
use crate::fonts::FontDb;
use crate::scene::Scene;
use crate::text::Shaper;

/// Frames are never larger than this many pixels on a side; a bigger
/// layout is scaled down to fit.
pub const MAX_SIDE: u32 = 2048;
/// How many output scales keep a cache at once.
const MAX_SCALES: usize = 4;

#[derive(Debug)]
struct Cached {
    scale: Scale,
    day: Date,
    k: f32,
    layout: FaceLayout,
    geometry: Geometry,
    base: Pixmap,
    /// The base plus this tick's dynamic layer; reused between ticks.
    canvas: Option<Pixmap>,
}

#[derive(Debug, Clone, Copy)]
struct Geometry {
    width: u32,
    height: u32,
    origin: (f32, f32),
    blur: Option<BlurRegion>,
    /// Frame edge to the visible clock (panel, else the face's box):
    /// `[top, right, bottom, left]`, physical px.
    insets: [u32; 4],
    /// The panel `(x, y, w, h)` relative to the face's box, and its radius.
    panel: Option<((f32, f32, f32, f32), f32)>,
}

impl Geometry {
    fn side(&self) -> u32 {
        self.width.max(self.height)
    }
}

/// The software renderer. Keep one for the life of the program; it caches
/// fonts and layers between frames. Not `Sync`; use one per thread.
#[derive(Debug, Default)]
pub struct Renderer {
    db: FontDb,
    shaper: Shaper,
    scratch: Scratch,
    scene_id: u64,
    caches: Vec<Cached>,
    /// The scene last warned about being too large.
    warned: u64,
}

impl Renderer {
    /// A renderer with empty caches. Fonts load lazily on the first frame.
    pub fn new() -> Self {
        Self { db: FontDb::new(), ..Self::default() }
    }

    /// Drop every cache (layers, buffers, open fonts). The next frame is
    /// slower; call it when the clock is hidden for a while.
    pub fn trim(&mut self) {
        self.caches = Vec::new();
        self.scratch = Scratch::default();
        self.shaper = Shaper::default();
        self.db.retain(&[]);
        self.db.end_batch();
        self.scene_id = 0;
    }

    /// Render `scene` at `now` for an output with the given scale. The
    /// result has the same size for every `now` of a local day (it may change
    /// at midnight, when the date's width changes).
    pub fn render(&mut self, scene: &Scene, now: Timestamp, scale: Scale) -> Frame {
        if scene.id() != self.scene_id {
            self.scene_id = scene.id();
            // Nothing sized for the old scene survives (a scale-8 frame is tens of MB).
            self.caches = Vec::new();
            self.scratch = Scratch::default();
            self.shaper = Shaper::default();
            let keep = [scene.primary().req, scene.secondary().req];
            self.db.retain(&keep);
        }
        let day = scene.formatter.zone().wall_time(now).date();
        let frame = self.render_cached(scene, now, scale, day);
        self.db.end_batch();
        frame
    }

    fn render_cached(&mut self, scene: &Scene, now: Timestamp, scale: Scale, day: Date) -> Frame {
        let idx = match self.caches.iter().position(|c| c.scale == scale && c.day == day) {
            Some(i) => i,
            None => {
                self.caches.retain(|c| c.scale != scale);
                if self.caches.len() >= MAX_SCALES {
                    self.caches.remove(0);
                }
                let Some(cached) = self.build(scene, now, scale, day, None) else {
                    return Frame::new(0, 0, scale);
                };
                self.caches.push(cached);
                self.caches.len() - 1
            }
        };
        // A digital line may outgrow its measured slot (rare: sampling missed
        // a width). Grow once, rebuild the base, and draw again.
        for _ in 0..3 {
            let c = &mut self.caches[idx];
            let mut ctx = Ctx { db: &mut self.db, shaper: &mut self.shaper, scene, k: c.k };
            match c.layout.dynamic_layer(&mut ctx, c.geometry.origin, now) {
                Some(layer) => {
                    let mut canvas = match c.canvas.take() {
                        Some(mut p) if p.width() == c.base.width() && p.height() == c.base.height() => {
                            p.data_mut().copy_from_slice(c.base.data());
                            p
                        }
                        _ => c.base.clone(),
                    };
                    effects::draw_layer(
                        &mut canvas,
                        &layer,
                        &Effects::from_style(&scene.style, c.k),
                        &mut self.scratch,
                    );
                    let mut frame = to_frame(&canvas, scale, scene.opacity, c.geometry.blur);
                    frame.set_insets(c.geometry.insets);
                    c.canvas = Some(canvas);
                    return frame;
                }
                None => {
                    // Re-plan around the grown slot; if that no longer fits
                    // the cap, lay everything out again a little smaller.
                    let geometry = plan(&ctx, &c.layout);
                    if geometry.side() > MAX_SIDE {
                        let k = c.k * MAX_SIDE as f32 / geometry.side() as f32 * 0.95;
                        let Some(rebuilt) = self.build(scene, now, scale, day, Some(k)) else { break };
                        self.caches[idx] = rebuilt;
                        continue;
                    }
                    let Some(base) = draw_base(&mut ctx, &c.layout, &geometry, now) else { break };
                    c.geometry = geometry;
                    c.base = base;
                    c.canvas = None;
                }
            }
        }
        Frame::new(0, 0, scale)
    }

    /// Lay out and draw the static parts at the largest scale (at most
    /// `max_k`) whose frame fits within [`MAX_SIDE`]: the clock is scaled
    /// down rather than clipped.
    fn build(
        &mut self,
        scene: &Scene,
        now: Timestamp,
        scale: Scale,
        day: Date,
        max_k: Option<f32>,
    ) -> Option<Cached> {
        let wanted = scene.scale * scale.as_f32();
        let mut k = max_k.map_or(wanted, |m| m.min(wanted));
        let (mut layout, mut geometry);
        let mut tries = 0;
        loop {
            let ctx = Ctx { db: &mut self.db, shaper: &mut self.shaper, scene, k };
            let mut ctx = ctx;
            layout = FaceLayout::new(&mut ctx, now);
            geometry = plan(&ctx, &layout);
            tries += 1;
            if geometry.side() <= MAX_SIDE || tries >= 8 || k < 0.01 {
                break;
            }
            // Sizes are nearly proportional to k; aim a little under the cap.
            k *= MAX_SIDE as f32 / geometry.side() as f32 * 0.99;
        }
        if geometry.side() > MAX_SIDE {
            return None;
        }
        if k < wanted * 0.999 && self.warned != scene.id() {
            self.warned = scene.id();
            tracing::warn!(
                "the clock would be larger than {MAX_SIDE} px at scale {:.2}; drawing it at {:.2} instead",
                wanted,
                k
            );
        }
        let mut ctx = Ctx { db: &mut self.db, shaper: &mut self.shaper, scene, k };
        let base = draw_base(&mut ctx, &layout, &geometry, now)?;
        Some(Cached { scale, day, k, layout, geometry, base, canvas: None })
    }
}

/// Where everything goes in the frame (no drawing, no allocation).
fn plan(ctx: &Ctx<'_>, layout: &FaceLayout) -> Geometry {
    let k = ctx.k;
    let style = &ctx.scene.style;
    let (cw, ch) = layout.size();
    let fx = Effects::from_style(style, k);
    let ink = fx.sides();
    // Box edges relative to the face's top-left corner.
    let (mut l, mut t, mut r, mut b) = (-ink.left, -ink.top, cw + ink.right, ch + ink.bottom);
    let mut panel_geo = None;
    if let Some(panel) = &style.panel {
        let (mut px, mut py) = ((panel.padding[0] * k).round(), (panel.padding[1] * k).round());
        if layout.uniform_padding() {
            px = px.max(py);
            py = px;
        }
        let ps: Sides = effects::panel_sides(panel, k);
        l = l.min(-px - ps.left);
        t = t.min(-py - ps.top);
        r = r.max(cw + px + ps.right);
        b = b.max(ch + py + ps.bottom);
        // Corners must not cut into the content: a corner circle of radius r
        // clears the content's corner while r <= px + py + sqrt(2 px py).
        // A dial alone may sit in a full circle.
        let mut radius = panel.radius * k;
        if !layout.round_content() {
            radius = radius.min(px + py + (2.0 * px * py).sqrt());
        }
        panel_geo = Some(((-px, -py, cw + 2.0 * px, ch + 2.0 * py), radius));
    }
    let origin = ((-l).ceil(), (-t).ceil());
    // Saturating casts: absurd sizes become huge, and the caller scales down.
    let width = ((origin.0 + r).ceil() as u32).max(1);
    let height = ((origin.1 + b).ceil() as u32).max(1);
    let blur = match (&style.panel, panel_geo) {
        (Some(panel), Some(((x, y, w, h), radius))) if panel.blur_behind => Some(BlurRegion {
            x: (origin.0 + x).max(0.0) as u32,
            y: (origin.1 + y).max(0.0) as u32,
            width: w as u32,
            height: h as u32,
            radius: radius.min(w.min(h) / 2.0).round() as u32,
        }),
        _ => None,
    };
    // The visible clock: the panel, or the face's box grown by the outline
    // (an outline is part of the letters); shadows and glow are excluded.
    let (bx, by, bw, bh) = panel_geo.map_or_else(
        || {
            let o = fx.outline.map_or(0.0, |(_, w)| w.ceil());
            (-o, -o, cw + 2.0 * o, ch + 2.0 * o)
        },
        |(rect, _)| rect,
    );
    let (bx, by) = (origin.0 + bx, origin.1 + by);
    let inset = |v: f32| v.round().max(0.0) as u32;
    let insets = [inset(by), inset(width as f32 - bx - bw), inset(height as f32 - by - bh), inset(bx)];
    Geometry { width, height, origin, blur, insets, panel: panel_geo }
}

/// Draw the panel and the face's static layer for a planned frame.
fn draw_base(ctx: &mut Ctx<'_>, layout: &FaceLayout, g: &Geometry, now: Timestamp) -> Option<Pixmap> {
    let mut base = Pixmap::new(g.width, g.height)?;
    let style = &ctx.scene.style;
    if let (Some(panel), Some(((x, y, w, h), radius))) = (&style.panel, g.panel)
        && let Some(rect) = Rect::from_xywh(g.origin.0 + x, g.origin.1 + y, w, h)
    {
        effects::draw_panel(&mut base, panel, rect, ctx.k, radius);
    }
    let fx = Effects::from_style(style, ctx.k);
    let layer = layout.static_layer(ctx, g.origin, now);
    effects::draw_layer(&mut base, &layer, &fx, &mut Scratch::default());
    Some(base)
}

/// A pixmap as an opaque-scale frame with no extras.
pub(crate) fn pixmap_to_frame(pm: &Pixmap, scale: Scale) -> Frame {
    to_frame(pm, scale, 1.0, None)
}

/// Convert a tiny-skia pixmap (premultiplied RGBA bytes) to a frame
/// (premultiplied ARGB words), applying the overall opacity.
fn to_frame(pm: &Pixmap, scale: Scale, opacity: f32, blur: Option<BlurRegion>) -> Frame {
    let k = (opacity.clamp(0.0, 1.0) * 256.0).round() as u32;
    let pixels: Vec<u32> = pm
        .pixels()
        .iter()
        .map(|p| {
            let (r, g, b, a) =
                (u32::from(p.red()), u32::from(p.green()), u32::from(p.blue()), u32::from(p.alpha()));
            if k >= 256 {
                (a << 24) | (r << 16) | (g << 8) | b
            } else {
                (((a * k) >> 8) << 24) | (((r * k) >> 8) << 16) | (((g * k) >> 8) << 8) | ((b * k) >> 8)
            }
        })
        .collect();
    let mut frame =
        Frame::from_pixels(pm.width(), pm.height(), scale, pixels).unwrap_or_else(|| Frame::new(0, 0, scale));
    frame.set_blur_behind(blur);
    frame
}

/// Encode a frame as a PNG (straight alpha, as PNG requires). Returns an
/// empty vector for an empty frame or if encoding fails.
pub fn encode_png(frame: &Frame) -> Vec<u8> {
    let Some(size) = tiny_skia::IntSize::from_wh(frame.width(), frame.height()) else { return Vec::new() };
    let data: Vec<u8> = frame
        .pixels()
        .iter()
        .flat_map(|p| {
            let [b, g, r, a] = p.to_le_bytes();
            [r, g, b, a]
        })
        .collect();
    Pixmap::from_vec(data, size).and_then(|pm| pm.encode_png().ok()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_smaller_scene_releases_big_buffers() {
        let reg = horalux_core::style::StyleRegistry::builtin();
        let mut c = horalux_core::config::Config::default();
        c.appearance.scale = 8.0;
        let (big, _) = Scene::new(&c, &reg);
        let now = jiff::Timestamp::now();
        let mut r = Renderer::new();
        let f = r.render(&big, now, Scale::ONE);
        assert!(f.width() > 1000, "{f:?}");
        c.appearance.scale = 1.0;
        let (small, _) = Scene::new(&c, &reg);
        let f = r.render(&small, now, Scale::ONE);
        let held: usize = r
            .caches
            .iter()
            .map(|c| c.base.data().len() + c.canvas.as_ref().map_or(0, |p| p.data().len()))
            .sum::<usize>()
            + r.scratch.bytes();
        assert!(held <= 3 * 4 * (f.width() * f.height()) as usize, "{held} bytes held for a {f:?}");
        r.trim();
        assert!(r.caches.is_empty() && r.scratch.bytes() == 0);
    }

    #[test]
    fn renderer_and_scene_can_move_between_threads() {
        fn send<T: Send>() {}
        send::<Renderer>();
        send::<Scene>();
        send::<Frame>();
    }
}
