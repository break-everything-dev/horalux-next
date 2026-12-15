//! Pure pixel and size maths shared by the backends: buffer sizes for
//! (fractional) scales, copying frames into buffers with an opacity, the
//! shaped fallback for X11 without a compositor, and blur rectangles.

use horalux_core::frame::{BlurRegion, Frame, Scale};
use horalux_core::placement::{Align, Anchor, Rect};

/// How a frame becomes a buffer on a surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct BufferLayout {
    /// Surface size in logical px.
    pub logical: (u32, u32),
    /// Buffer size in physical px (at least the frame's size).
    pub buffer: (u32, u32),
    /// Where the frame's top-left corner goes inside the buffer. Padding is
    /// put on the side away from the anchored edge, so the clock keeps its
    /// exact distance from that edge.
    pub pad: (u32, u32),
    /// `wl_surface.set_buffer_scale` value (1 when a viewport scales).
    pub buffer_scale: u32,
}

/// Layout for a `frame_w` x `frame_h` frame rendered at `scale`.
///
/// * With a viewport (`wp_viewporter`, needed for fractional scales) the
///   logical size is the frame size divided by the scale, rounded up, and
///   the buffer is `round(logical * scale)`, as `wp_fractional_scale_v1`
///   asks, so the compositor maps buffer pixels 1:1 to screen pixels.
/// * Without one, the buffer scale is the scale rounded to an integer and
///   the buffer a multiple of it (`wl_surface` requires that).
pub(crate) fn buffer_layout(
    frame_w: u32,
    frame_h: u32,
    scale: Scale,
    viewport: bool,
    anchor: Anchor,
) -> BufferLayout {
    let s = u64::from(scale.0.max(1));
    let (fw, fh) = (u64::from(frame_w.max(1)), u64::from(frame_h.max(1)));
    let (logical, buffer, buffer_scale) = if viewport {
        let lw = (fw * 120).div_ceil(s);
        let lh = (fh * 120).div_ceil(s);
        ((lw, lh), ((lw * s + 60) / 120, (lh * s + 60) / 120), 1)
    } else {
        let n = ((s + 60) / 120).max(1);
        let (lw, lh) = (fw.div_ceil(n), fh.div_ceil(n));
        ((lw, lh), (lw * n, lh * n), n)
    };
    let clamp = |v: u64| u32::try_from(v).unwrap_or(u32::MAX);
    let buffer = (clamp(buffer.0).max(frame_w), clamp(buffer.1).max(frame_h));
    let (ax, ay) = anchor.align();
    let pad_for = |align: Align, extra: u32| match align {
        Align::Start => 0,
        Align::Center => extra / 2,
        Align::End => extra,
    };
    BufferLayout {
        logical: (clamp(logical.0), clamp(logical.1)),
        pad: (pad_for(ax, buffer.0 - frame_w), pad_for(ay, buffer.1 - frame_h)),
        buffer,
        buffer_scale: clamp(buffer_scale),
    }
}

/// The opacity as a 0..=256 multiplier (as `Frame::write_with_opacity`).
pub(crate) fn opacity_factor(opacity: f32) -> u32 {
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

/// Copy `frame` times `opacity` into `dst`, a `buf_w` x `buf_h` image of
/// native-endian ARGB32 pixels (`wl_shm` ARGB8888 / X11 32-bit `ZPixmap`)
/// with a stride of `buf_w * 4` bytes, at offset `pad`. Everything outside
/// the frame is cleared to transparent.
pub(crate) fn blit(frame: &Frame, opacity: f32, pad: (u32, u32), buf_w: u32, buf_h: u32, dst: &mut [u8]) {
    let k = opacity_factor(opacity);
    let stride = buf_w as usize * 4;
    let (px, py) = (pad.0 as usize, pad.1 as usize);
    let (fw, fh) = (frame.width() as usize, frame.height() as usize);
    for (y, row) in dst.chunks_exact_mut(stride).take(buf_h as usize).enumerate() {
        let Some(src) = y.checked_sub(py).filter(|&fy| fy < fh).map(|fy| frame.row(fy as u32)) else {
            row.fill(0);
            continue;
        };
        let (left, rest) = row.split_at_mut((px * 4).min(stride));
        left.fill(0);
        let n = fw.min(rest.len() / 4);
        let (mid, right) = rest.split_at_mut(n * 4);
        right.fill(0);
        for (d, &p) in mid.chunks_exact_mut(4).zip(src) {
            d.copy_from_slice(&scale_pixel(p, k).to_ne_bytes());
        }
    }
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
        rects.extend(runs.iter().map(|&(x, w)| PxRect { x: x as i32, y: y0 as i32, w, h: (y1 - y0) as u32 }));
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
    let rect = |x: i64, y: i64, w: i64, h: i64| PxRect { x: x as i32, y: y as i32, w: w as u32, h: h as u32 };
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

/// Top-left corner (physical px) for a `size` (physical px) frame anchored
/// on a monitor whose pixel rectangle is `area`, with a logical `offset`
/// scaled by `scale`.
pub(crate) fn place_physical(
    anchor: Anchor,
    offset: (i32, i32),
    scale: f64,
    area: Rect,
    size: (u32, u32),
) -> (i32, i32) {
    let s = |v: i32| (f64::from(v) * scale).round() as i32;
    horalux_core::placement::place(anchor, (s(offset.0), s(offset.1)), area, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_fractional_scales() {
        // 1.5: 301 px -> 201 logical -> round(301.5) = 302 px buffer.
        let l = buffer_layout(301, 90, Scale::from_f64(1.5), true, Anchor::TopRight);
        assert_eq!(l.logical, (201, 60));
        assert_eq!(l.buffer, (302, 90));
        assert_eq!(l.pad, (1, 0), "padding away from the right edge");
        assert_eq!(l.buffer_scale, 1);
        // 1.25 with an exact fit.
        let l = buffer_layout(250, 50, Scale::from_f64(1.25), true, Anchor::TopLeft);
        assert_eq!((l.logical, l.buffer, l.pad), ((200, 40), (250, 50), (0, 0)));
        // Every scale from 1.0 to 3.0 in 1/120 steps maps buffer px 1:1 and covers the frame.
        for s in 120..=360 {
            for fw in [1, 2, 99, 100, 301, 777] {
                let l = buffer_layout(fw, fw, Scale(s), true, Anchor::Center);
                assert!(l.buffer.0 >= fw && l.buffer.0 - fw <= 3, "scale {s} width {fw}: {l:?}");
                assert_eq!(l.buffer.0, ((u64::from(l.logical.0) * u64::from(s) + 60) / 120) as u32);
            }
        }
    }

    #[test]
    fn layout_integer_fallback() {
        let l = buffer_layout(301, 101, Scale::from_f64(2.0), false, Anchor::BottomLeft);
        assert_eq!((l.logical, l.buffer, l.buffer_scale), ((151, 51), (302, 102), 2));
        assert_eq!(l.pad, (0, 1), "bottom anchor pads at the top");
        let l = buffer_layout(100, 40, Scale::ONE, false, Anchor::Center);
        assert_eq!((l.logical, l.buffer, l.pad, l.buffer_scale), ((100, 40), (100, 40), (0, 0), 1));
    }

    #[test]
    fn blit_matches_core_opacity_and_pads() {
        let pixels = vec![0xffff_ffff, 0x8040_2010, 0x0000_0000, 0x7f7f_7f7f];
        let f = Frame::from_pixels(2, 2, Scale::ONE, pixels).unwrap();
        for op in [0.0, 0.3, 0.5, 0.99, 1.0] {
            let mut expect = vec![0u32; 4];
            f.write_with_opacity(op, &mut expect);
            let mut buf = vec![0xaau8; 3 * 3 * 4];
            blit(&f, op, (1, 1), 3, 3, &mut buf);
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
        blit(&f, 0.7, (0, 0), 3, 4, &mut whole);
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
    fn physical_placement_scales_offsets() {
        let mon = Rect { x: 1920, y: 0, width: 2880, height: 1620 };
        assert_eq!(
            place_physical(Anchor::TopRight, (24, 24), 1.5, mon, (300, 90)),
            (1920 + 2880 - 300 - 36, 36)
        );
        assert_eq!(place_physical(Anchor::Center, (0, 0), 1.0, mon, (100, 20)), (1920 + 1390, 800));
    }
}
