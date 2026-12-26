//! Pure pixel and size maths shared by the backends: buffer sizes for
//! (fractional) scales, copying frames into buffers with an opacity, the
//! shaped fallback for X11 without a compositor, and blur rectangles.

// Buffers, shapes and blur rectangles are Wayland and X11 matters.
#![cfg_attr(windows, allow(dead_code))]

use std::rc::Rc;

use horalux_core::frame::{BlurRegion, Frame};
use horalux_core::placement::{Rect, place_frame};

use crate::options::Target;

/// `v` as an `i32`, saturating. For pixel positions and sizes, which come
/// from frames and outputs far smaller than `i32::MAX`.
pub(crate) fn to_i32(v: u32) -> i32 {
    i32::try_from(v).unwrap_or(i32::MAX)
}

/// `v` as a `u32`, saturating (negative becomes 0).
pub(crate) fn to_u32(v: i64) -> u32 {
    u32::try_from(v.max(0)).unwrap_or(u32::MAX)
}

/// The opacity as a 0..=256 multiplier (as `Frame::write_with_opacity`).
pub(crate) fn opacity_factor(opacity: f32) -> u32 {
    // Clamped to 0..=256 first, so the cast is exact.
    (opacity.clamp(0.0, 1.0) * 256.0).round() as u32
}

/// One premultiplied pixel times `k / 256` (0..=256), the same arithmetic
/// as `Frame::write_with_opacity`.
#[inline]
fn scale_pixel(p: u32, k: u32) -> u32 {
    if k >= 256 {
        return p;
    }
    let ag = (((p >> 8) & 0x00ff_00ff) * k) & 0xff00_ff00;
    let rb = (((p & 0x00ff_00ff) * k) >> 8) & 0x00ff_00ff;
    ag | rb
}

/// Copy the `src` region of `frame` times `opacity` into `dst`, a `buf_w` x
/// `buf_h` image of native-endian ARGB32 pixels (`wl_shm` ARGB8888 / X11
/// 32-bit `ZPixmap`) with a stride of `buf_w * 4` bytes, at `at`. Everything
/// else is cleared to transparent.
pub(crate) fn blit(
    frame: &Frame,
    opacity: f32,
    src: PxRect,
    at: (u32, u32),
    buf_w: u32,
    buf_h: u32,
    dst: &mut [u8],
) {
    let k = opacity_factor(opacity);
    let stride = buf_w as usize * 4;
    let (ax, ay) = (at.0 as usize, at.1 as usize);
    let (sx, sy) = (src.x.max(0) as usize, src.y.max(0) as usize);
    let w = (src.w as usize).min((frame.width() as usize).saturating_sub(sx));
    let h = (src.h as usize).min((frame.height() as usize).saturating_sub(sy));
    for (y, row) in dst.chunks_exact_mut(stride).take(buf_h as usize).enumerate() {
        let Some(fy) = y.checked_sub(ay).filter(|&r| r < h).map(|r| sy + r) else {
            row.fill(0);
            continue;
        };
        let (left, rest) = row.split_at_mut((ax * 4).min(stride));
        left.fill(0);
        let n = w.min(rest.len() / 4);
        let (mid, right) = rest.split_at_mut(n * 4);
        right.fill(0);
        for (d, &p) in mid.chunks_exact_mut(4).zip(&frame.row(fy as u32)[sx..sx + n]) {
            d.copy_from_slice(&scale_pixel(p, k).to_ne_bytes());
        }
    }
}

/// The `r` region of `frame` as a new frame (same scale; the blur region is
/// moved and clipped with it). For a frame that sticks out of its monitor.
pub(crate) fn crop(frame: &Frame, r: PxRect) -> Frame {
    let (x0, y0) = (to_u32(r.x.into()), to_u32(r.y.into()));
    let w = r.w.min(frame.width().saturating_sub(x0));
    let h = r.h.min(frame.height().saturating_sub(y0));
    let mut out = Frame::new(w, h, frame.scale());
    for (y, row) in out.pixels_mut().chunks_exact_mut(w.max(1) as usize).enumerate().take(h as usize) {
        // y < h <= frame height, a u32.
        row.copy_from_slice(&frame.row(y0 + y as u32)[x0 as usize..(x0 + w) as usize]);
    }
    let blur = frame.blur_behind().and_then(|b| {
        let (bx0, by0) = (b.x.max(x0), b.y.max(y0));
        let (bx1, by1) = ((b.x + b.width).min(x0 + w), (b.y + b.height).min(y0 + h));
        (bx1 > bx0 && by1 > by0).then_some(BlurRegion {
            x: bx0 - x0,
            y: by0 - y0,
            width: bx1 - bx0,
            height: by1 - by0,
            ..b
        })
    });
    out.set_blur_behind(blur);
    out
}

/// Where `frame` goes on the monitor at `monitor` (physical px, scaled by
/// `scale`), and the part of it to show there: the visible clock is
/// `target.offset` from the edges, and what sticks out is cropped. `None` when
/// nothing of it is on the monitor.
pub(crate) fn place_on(
    frame: &Rc<Frame>,
    target: &Target,
    scale: f64,
    monitor: Rect,
) -> Option<(Rc<Frame>, (i32, i32))> {
    // The logical offset in physical px; |offset| is bounded by the config.
    let scaled = |v: i32| (f64::from(v) * scale).round() as i32;
    let offset = (scaled(target.offset.0), scaled(target.offset.1));
    let size = (frame.width(), frame.height());
    let placed = place_frame(target.anchor, offset, monitor, size, frame.insets())?;
    let shown = if placed.is_whole(size) {
        Rc::clone(frame)
    } else {
        let c = placed.crop;
        Rc::new(crop(frame, PxRect { x: c.x, y: c.y, w: c.width, h: c.height }))
    };
    Some((shown, (placed.x, placed.y)))
}

/// Copy rows of `frame`, starting at row `y0`, times `opacity`, into `dst`
/// (native-endian ARGB32, stride = frame width): as many rows as `dst` holds.
/// For uploading a frame in small bands.
pub(crate) fn blit_rows(frame: &Frame, opacity: f32, y0: u32, dst: &mut [u8]) {
    let k = opacity_factor(opacity);
    let stride = frame.width() as usize * 4;
    if stride == 0 {
        return;
    }
    for (i, row) in dst.chunks_exact_mut(stride).enumerate() {
        // i counts rows of dst, which holds at most the frame's u32 rows.
        let y = y0 + i as u32;
        if y >= frame.height() {
            break;
        }
        for (d, &p) in row.chunks_exact_mut(4).zip(frame.row(y)) {
            d.copy_from_slice(&scale_pixel(p, k).to_ne_bytes());
        }
    }
}

/// A rectangle in pixels (X11 shape rectangles, blur regions).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct PxRect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

/// The shaped fallback for X11 without a compositing manager, where alpha
/// is ignored: pixels whose alpha (times `opacity`) is at least half become
/// fully opaque with their un-premultiplied colour, the rest transparent.
/// Returns the pixel bytes (`ZPixmap`, native-endian) and the opaque area as
/// y-x-banded rectangles for an XShape bounding region.
pub(crate) fn shaped(frame: &Frame, opacity: f32) -> (Vec<u8>, Vec<PxRect>) {
    let k = opacity_factor(opacity);
    let (w, h) = (frame.width(), frame.height());
    let mut bytes = vec![0u8; w as usize * h as usize * 4];
    let mut rects: Vec<PxRect> = Vec::new();
    // Rectangles of the previous band (same runs on consecutive rows merge).
    let mut band_start = 0usize;
    let mut prev_runs: Vec<(u32, u32)> = Vec::new();
    for y in 0..h {
        let mut runs = Vec::new();
        let mut start: Option<u32> = None;
        let row = frame.row(y);
        let out = &mut bytes[y as usize * w as usize * 4..][..w as usize * 4];
        // x indexes a row of `w` (a u32) pixels, so `x as u32` is exact below.
        for (x, (&p, d)) in row.iter().zip(out.chunks_exact_mut(4)).enumerate() {
            let p = scale_pixel(p, k);
            let a = p >> 24;
            let on = a >= 128;
            if on {
                let un = |c: u32| ((c * 255 + a / 2) / a).min(255);
                let q = 0xff00_0000 | un((p >> 16) & 0xff) << 16 | un((p >> 8) & 0xff) << 8 | un(p & 0xff);
                d.copy_from_slice(&q.to_ne_bytes());
            }
            match (on, start) {
                (true, None) => start = Some(x as u32),
                (false, Some(s)) => {
                    runs.push((s, x as u32 - s));
                    start = None;
                }
                _ => {}
            }
        }
        if let Some(s) = start {
            runs.push((s, w - s));
        }
        if runs != prev_runs {
            flush_band(&mut rects, &prev_runs, band_start, y as usize);
            prev_runs = runs;
            band_start = y as usize;
        }
    }
    flush_band(&mut rects, &prev_runs, band_start, h as usize);
    (bytes, rects)
}

fn flush_band(rects: &mut Vec<PxRect>, runs: &[(u32, u32)], y0: usize, y1: usize) {
    if y1 > y0 {
        // Rows come from a u32 range (the frame height).
        let (y, h) = (to_i32(y0 as u32), (y1 - y0) as u32);
        rects.extend(runs.iter().map(|&(x, w)| PxRect { x: to_i32(x), y, w, h }));
    }
}

/// Rectangles approximating a rounded [`BlurRegion`] (physical px) divided
/// by `div` (the scale for Wayland's logical coordinates, 1 for X11): a
/// middle band plus up to four stepped bands at the top and at the bottom,
/// each inset as much as the corner needs (never blurring outside it).
pub(crate) fn blur_rects(b: BlurRegion, div: f64) -> Vec<PxRect> {
    let d = if div > 0.0 { div } else { 1.0 };
    let f = |v: u32| (f64::from(v) / d).round() as i64;
    let (x, y, w, h) = (f(b.x), f(b.y), f(b.width), f(b.height));
    if w <= 0 || h <= 0 {
        return Vec::new();
    }
    let r = f(b.radius).min(w / 2).min(h / 2);
    let i = |v: i64| i32::try_from(v).unwrap_or(if v < 0 { i32::MIN } else { i32::MAX });
    let rect = |x: i64, y: i64, w: i64, h: i64| PxRect { x: i(x), y: i(y), w: to_u32(w), h: to_u32(h) };
    if r <= 1 {
        return vec![rect(x, y, w, h)];
    }
    let bands = r.min(4);
    let step = (r + bands - 1) / bands;
    let mut out = Vec::with_capacity(2 * bands as usize + 1);
    let mut y0 = 0;
    while y0 < r {
        let y1 = (y0 + step).min(r);
        // The inset at the band's top row is the largest within the band.
        let dy = (r - y0) as f64;
        let rf = r as f64;
        let inset = (rf - (rf * rf - dy * dy).max(0.0).sqrt()).ceil() as i64;
        let bw = w - 2 * inset;
        if bw > 0 {
            out.push(rect(x + inset, y + y0, bw, y1 - y0));
            out.push(rect(x + inset, y + h - y1, bw, y1 - y0));
        }
        y0 = y1;
    }
    if h - 2 * r > 0 {
        out.push(rect(x, y + r, w, h - 2 * r));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use horalux_core::frame::Scale;

    #[test]
    fn blit_matches_core_opacity_and_pads() {
        let pixels = vec![0xffff_ffff, 0x8040_2010, 0x0000_0000, 0x7f7f_7f7f];
        let f = Frame::from_pixels(2, 2, Scale::ONE, pixels).unwrap();
        for op in [0.0, 0.3, 0.5, 0.99, 1.0] {
            let mut expect = vec![0u32; 4];
            f.write_with_opacity(op, &mut expect);
            let mut buf = vec![0xaau8; 3 * 3 * 4];
            blit(&f, op, PxRect { x: 0, y: 0, w: 2, h: 2 }, (1, 1), 3, 3, &mut buf);
            let got: Vec<u32> =
                buf.chunks_exact(4).map(|c| u32::from_ne_bytes([c[0], c[1], c[2], c[3]])).collect();
            assert_eq!(got, vec![0, 0, 0, 0, expect[0], expect[1], 0, expect[2], expect[3]], "opacity {op}");
        }
    }

    #[test]
    fn blit_rows_matches_blit() {
        let px: Vec<u32> = (0..12u32).map(|i| ((i * 20) << 24) | ((i * 10) << 16) | (i * 5)).collect();
        let f = Frame::from_pixels(3, 4, Scale::ONE, px).unwrap();
        let mut whole = vec![0u8; 3 * 4 * 4];
        blit(&f, 0.7, PxRect { x: 0, y: 0, w: 3, h: 4 }, (0, 0), 3, 4, &mut whole);
        let mut band = vec![0u8; 3 * 2 * 4];
        blit_rows(&f, 0.7, 2, &mut band);
        assert_eq!(band, whole[3 * 2 * 4..]);
    }

    #[test]
    fn shaped_fallback_is_opaque_and_banded() {
        // Row 0: [opaque red 50%-alpha premultiplied, transparent, opaque]; row 1 the same.
        let row = [0x8080_0000, 0x0000_0000, 0xff00_ff00];
        let mut px = row.to_vec();
        px.extend_from_slice(&row);
        px.extend_from_slice(&[0x4040_4040, 0, 0]); // 25 % alpha: excluded
        let f = Frame::from_pixels(3, 3, Scale::ONE, px).unwrap();
        let (bytes, rects) = shaped(&f, 1.0);
        let p0 = u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        assert_eq!(p0, 0xffff_0000, "un-premultiplied and opaque");
        assert_eq!(
            rects,
            vec![PxRect { x: 0, y: 0, w: 1, h: 2 }, PxRect { x: 2, y: 0, w: 1, h: 2 }],
            "two identical rows merge into one band; the faint row adds nothing"
        );
        let (_, fewer) = shaped(&f, 0.6);
        assert_eq!(
            fewer,
            vec![PxRect { x: 2, y: 0, w: 1, h: 2 }],
            "opacity lowers alpha below the threshold"
        );
    }

    #[test]
    fn blur_rects_stay_inside_the_rounded_rect() {
        let b = BlurRegion { x: 10, y: 20, width: 200, height: 80, radius: 16 };
        let rects = blur_rects(b, 1.0);
        assert!(rects.len() > 3);
        let area: u64 = rects.iter().map(|r| u64::from(r.w) * u64::from(r.h)).sum();
        assert!(area < 200 * 80 && area > 200 * 80 * 9 / 10, "{area}");
        for r in &rects {
            assert!(r.x >= 10 && r.y >= 20 && r.x + r.w as i32 <= 210 && r.y + r.h as i32 <= 100, "{r:?}");
        }
        // Corner pixel (10,20) is outside every rectangle.
        assert!(!rects.iter().any(|r| r.x <= 10 && r.y <= 20));
        let half = blur_rects(BlurRegion { radius: 0, ..b }, 2.0);
        assert_eq!(half, vec![PxRect { x: 5, y: 10, w: 100, h: 40 }]);
    }

    #[test]
    fn blit_and_crop_take_a_source_region() {
        let px: Vec<u32> = (1..=12u32).map(|i| 0xff00_0000 | i).collect();
        let f = Frame::from_pixels(4, 3, Scale::ONE, px).unwrap();
        let mut buf = vec![0u8; 3 * 2 * 4];
        blit(&f, 1.0, PxRect { x: 1, y: 1, w: 2, h: 2 }, (1, 0), 3, 2, &mut buf);
        let got: Vec<u32> =
            buf.chunks_exact(4).map(|c| u32::from_ne_bytes([c[0], c[1], c[2], c[3]]) & 0xff).collect();
        assert_eq!(got, vec![0, 6, 7, 0, 10, 11]);
        let mut g = f.clone();
        g.set_blur_behind(Some(BlurRegion { x: 0, y: 0, width: 3, height: 3, radius: 1 }));
        let c = crop(&g, PxRect { x: 1, y: 1, w: 3, h: 2 });
        assert_eq!((c.width(), c.height()), (3, 2));
        assert_eq!(c.pixels().iter().map(|p| p & 0xff).collect::<Vec<_>>(), vec![6, 7, 8, 10, 11, 12]);
        assert_eq!(c.blur_behind(), Some(BlurRegion { x: 0, y: 0, width: 2, height: 2, radius: 1 }));
    }
}
