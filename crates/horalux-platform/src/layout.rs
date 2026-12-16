//! Layer-shell geometry for a frame: anchors, margins, surface and buffer
//! sizes, built on the placement engine in [`horalux_core::placement`]
//! (`place_axis`), which puts the visible clock `offset` from the edges and
//! crops the frame to its output.
//!
//! Cropping instead of negative margins: layer-shell accepts negative
//! margins, but KWin 5.27 then paints the overhang on the adjacent output
//! (sway clips it). Cropping ourselves gives the same picture everywhere, with
//! margins >= 0.

use horalux_core::frame::Scale;
use horalux_core::placement::{Align, Anchor, place_axis};

use crate::geometry::{PxRect, to_i32};

/// Round `a / b` half up (b > 0), for possibly negative `a`.
fn round_div(a: i64, b: i64) -> i64 {
    (2 * a + b).div_euclid(2 * b)
}

/// Which edge a layer surface is anchored to along one axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Edge {
    Start,
    End,
    /// Neither: the compositor centres the surface.
    None,
}

/// One axis of a [`SurfaceLayout`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct AxisLayout {
    pub edge: Edge,
    /// Margin from the anchored edge, logical px, >= 0.
    pub margin: i32,
    /// Surface length, logical px.
    pub logical: u32,
    /// Buffer length, physical px.
    pub buffer: u32,
    /// Shown part of the frame: first pixel and length.
    pub src: u32,
    pub len: u32,
    /// Where that part starts in the buffer.
    pub dst: u32,
}

/// A layer surface for one frame: anchors, margins, surface and buffer sizes,
/// and which part of the frame goes where in the buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct SurfaceLayout {
    pub x: AxisLayout,
    pub y: AxisLayout,
    /// `wl_surface.set_buffer_scale` (1 when a viewport scales).
    pub buffer_scale: u32,
}

impl SurfaceLayout {
    /// Surface size, logical px.
    pub fn logical(&self) -> (u32, u32) {
        (self.x.logical, self.y.logical)
    }
    /// Buffer size, physical px.
    pub fn buffer(&self) -> (u32, u32) {
        (self.x.buffer, self.y.buffer)
    }
    /// The shown frame region.
    pub fn src(&self) -> PxRect {
        PxRect { x: to_i32(self.x.src), y: to_i32(self.y.src), w: self.x.len, h: self.y.len }
    }
    /// Where it goes in the buffer.
    pub fn dst(&self) -> (u32, u32) {
        (self.x.dst, self.y.dst)
    }
    /// Anchored edges `[top, right, bottom, left]`.
    pub fn edges(&self) -> [bool; 4] {
        [
            self.y.edge == Edge::Start,
            self.x.edge == Edge::End,
            self.y.edge == Edge::End,
            self.x.edge == Edge::Start,
        ]
    }
    /// Margins `[top, right, bottom, left]` (0 on unanchored edges).
    pub fn margins(&self) -> [i32; 4] {
        let m = |a: &AxisLayout, e: Edge| if a.edge == e { a.margin } else { 0 };
        [m(&self.y, Edge::Start), m(&self.x, Edge::End), m(&self.y, Edge::End), m(&self.x, Edge::Start)]
    }
}

/// Lay out one axis. `frame` is `(length, inset at the start, inset at the
/// end)` in physical px; `sc` the scale in 1/120 (physical = logical * sc /
/// 120); `area` the output's logical length; `offset` logical.
fn axis_layout(
    align: Align,
    offset: i32,
    area: u32,
    (frame, is, ie): (u32, u32, u32),
    sc: i64,
    viewport: bool,
) -> Option<AxisLayout> {
    let a = round_div(i64::from(area) * sc, 120);
    let off = round_div(i64::from(offset) * sc, 120);
    let span = place_axis(align, off, a, frame, is, ie)?;
    let logical_for = |content: i64| (content * 120 + sc - 1) / sc;
    let buffer_for = |logical: i64| if viewport { round_div(logical * sc, 120) } else { logical * sc / 120 };
    let to_u32 = |v: i64| u32::try_from(v.max(0)).unwrap_or(u32::MAX);
    let to_i32 = |v: i64| i32::try_from(v.max(0)).unwrap_or(i32::MAX);
    let len = i64::from(span.len);
    let uncropped = span.len == frame;
    if align == Align::Center && offset == 0 && is == ie && uncropped {
        // Symmetric and centred: let the compositor centre it exactly.
        let logical = logical_for(len);
        let buffer = buffer_for(logical);
        return Some(AxisLayout {
            edge: Edge::None,
            margin: 0,
            logical: to_u32(logical),
            buffer: to_u32(buffer),
            src: span.src,
            len: span.len,
            dst: to_u32((buffer - len) / 2),
        });
    }
    // Margins are whole logical px; the remainder becomes padding inside the
    // buffer, so the visible edge lands on the exact physical pixel.
    let (edge, dist) = match align {
        Align::End => (Edge::End, a - span.pos - len),
        Align::Start | Align::Center => (Edge::Start, span.pos),
    };
    let margin = (dist * 120).div_euclid(sc);
    let rest = dist - round_div(margin * sc, 120);
    let logical = logical_for(len + rest);
    let buffer = buffer_for(logical);
    let dst = if edge == Edge::End { buffer - rest - len } else { rest };
    Some(AxisLayout {
        edge,
        margin: to_i32(margin),
        logical: to_u32(logical),
        buffer: to_u32(buffer),
        src: span.src,
        len: span.len,
        dst: to_u32(dst),
    })
}

/// Layer-shell layout for a `frame` (physical px, with `insets`) rendered at
/// `scale` on an output of logical size `area`. With a viewport the buffer is
/// `round(logical * scale)` (`wp_fractional_scale_v1`); without one the buffer
/// scale is the scale rounded to an integer. `None`: nothing would be visible.
pub(crate) fn surface_layout(
    frame: (u32, u32),
    insets: [u32; 4],
    scale: Scale,
    viewport: bool,
    anchor: Anchor,
    offset: (i32, i32),
    area: (u32, u32),
) -> Option<SurfaceLayout> {
    let (sc, buffer_scale) = if viewport {
        (i64::from(scale.0.max(1)), 1)
    } else {
        let n = ((scale.0 + 60) / 120).max(1);
        (i64::from(n) * 120, n)
    };
    let (ax, ay) = anchor.align();
    let [t, r, b, l] = insets;
    Some(SurfaceLayout {
        x: axis_layout(ax, offset.0, area.0, (frame.0.max(1), l, r), sc, viewport)?,
        y: axis_layout(ay, offset.1, area.1, (frame.1.max(1), t, b), sc, viewport)?,
        buffer_scale,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: (u32, u32) = (1920, 1080);

    #[test]
    fn layer_layout_without_insets_matches_plain_anchoring() {
        let l = surface_layout((240, 80), [0; 4], Scale::ONE, true, Anchor::TopRight, (30, 20), HD).unwrap();
        assert_eq!((l.edges(), l.margins()), ([true, true, false, false], [20, 30, 0, 0]));
        assert_eq!((l.logical(), l.buffer(), l.dst()), ((240, 80), (240, 80), (0, 0)));
        let l = surface_layout((240, 80), [0; 4], Scale::ONE, true, Anchor::Center, (0, 0), HD).unwrap();
        assert_eq!(l.edges(), [false; 4], "centred: unanchored");
        let l = surface_layout((240, 80), [0; 4], Scale::ONE, true, Anchor::Top, (50, 10), HD).unwrap();
        assert_eq!((l.edges(), l.margins()), ([true, false, false, true], [10, 0, 0, (1920 - 240) / 2 + 50]));
    }

    #[test]
    fn layer_layout_with_insets() {
        // 30 px shadow, offset 24: margin 0 and 6 px cropped on each outer side.
        let l =
            surface_layout((300, 100), [30; 4], Scale::ONE, true, Anchor::TopRight, (24, 24), HD).unwrap();
        assert_eq!(l.margins(), [0, 0, 0, 0]);
        assert_eq!(l.src(), PxRect { x: 0, y: 6, w: 294, h: 94 });
        assert_eq!((l.logical(), l.dst()), ((294, 94), (0, 0)));
        // Visible right edge: surface left + dst - src.x + (frame width - right inset).
        let (dst, src) = (l.dst().0 as i32, l.src().x);
        assert_eq!(1920 - 294 + dst - src + (300 - 30), 1920 - 24);
        // Offset 40: no crop, margin 10.
        let l =
            surface_layout((300, 100), [30; 4], Scale::ONE, true, Anchor::BottomLeft, (40, 40), HD).unwrap();
        assert_eq!((l.margins(), l.src()), ([0, 0, 10, 10], PxRect { x: 0, y: 0, w: 300, h: 100 }));
    }

    #[test]
    fn fractional_layout_is_pixel_exact() {
        // Scale 1.5, 35 px insets (23.33 logical), offset 24 (36 px).
        let sc = Scale::from_f64(1.5);
        let l =
            surface_layout((400, 140), [35; 4], sc, true, Anchor::TopLeft, (24, 24), (1280, 720)).unwrap();
        let (mx, dx) = (i64::from(l.margins()[3]), i64::from(l.dst().0));
        // Physical position of the visible left edge: margin*1.5 + dst - src + inset.
        assert_eq!(round_div(mx * 180, 120) + dx - i64::from(l.src().x) + 35, 36);
        assert!(l.buffer().0 >= l.dst().0 + l.src().w);
        assert_eq!(i64::from(l.buffer().0), round_div(i64::from(l.logical().0) * 180, 120));
        // End-anchored at 1.25 with odd numbers.
        let sc = Scale::from_f64(1.25);
        let l =
            surface_layout((301, 77), [13; 4], sc, true, Anchor::BottomRight, (7, 9), (1536, 864)).unwrap();
        let a = round_div(1536 * 150, 120);
        let right = round_div(i64::from(l.margins()[1]) * 150, 120);
        let buf_left = a - right - i64::from(l.buffer().0);
        let visible_right = buf_left + i64::from(l.dst().0) - i64::from(l.src().x) + (301 - 13);
        assert_eq!(a - visible_right, round_div(7 * 150, 120));
    }

    #[test]
    fn integer_fallback_uses_buffer_scale() {
        let l =
            surface_layout((301, 101), [0; 4], Scale::from_f64(2.0), false, Anchor::BottomLeft, (0, 0), HD)
                .unwrap();
        assert_eq!((l.buffer_scale, l.logical(), l.buffer()), (2, (151, 51), (302, 102)));
        assert_eq!(l.dst(), (0, 1), "padding away from the bottom edge");
    }
}
