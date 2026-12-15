//! The image handed from the renderer to the platform layer.
//!
//! Pixels are **premultiplied ARGB32**: one `u32` per pixel, `0xAARRGGBB`,
//! rows top to bottom with no padding. On little-endian machines the bytes are
//! B, G, R, A, which is exactly `wl_shm` `ARGB8888` and the X11 32-bit ARGB
//! visual, so the platform layer copies rows without converting.

/// A premultiplied ARGB32 image.
#[derive(Clone, PartialEq, Eq)]
pub struct Frame {
    width: u32,
    height: u32,
    /// The scale the frame was rendered at (physical px per logical px), so
    /// the platform layer can set the buffer scale or viewport accordingly.
    scale: Scale,
    pixels: Vec<u32>,
    /// Where the compositor should blur what is behind the frame, if anywhere.
    blur_behind: Option<BlurRegion>,
    /// Transparent margins reserved for shadows and glows around the visible
    /// clock, `[top, right, bottom, left]` in physical px.
    insets: [u32; 4],
}

/// A rounded rectangle (physical px, frame coordinates) behind which the
/// compositor should blur, for glass-like panels. Only KDE Plasma (KWin's
/// blur effect) honours it; elsewhere it is ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BlurRegion {
    /// Left edge.
    pub x: u32,
    /// Top edge.
    pub y: u32,
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
    /// Corner radius (the platform may approximate it with rectangles).
    pub radius: u32,
}

/// A rendering scale, stored as 1/120ths like `wp_fractional_scale_v1`
/// (120 = 1.0, 180 = 1.5, 240 = 2.0), so it is exact and hashable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Scale(pub u32);

impl Scale {
    /// Scale 1.0.
    pub const ONE: Self = Self(120);

    /// From a floating-point factor (rounded to the nearest 1/120, at least 1/120).
    pub fn from_f64(factor: f64) -> Self {
        // Clamped to a sane range before the cast.
        Self((factor.clamp(0.25, 16.0) * 120.0).round() as u32)
    }

    /// As a floating-point factor.
    pub fn as_f64(self) -> f64 {
        f64::from(self.0) / 120.0
    }

    /// As an `f32` factor (for renderers).
    pub fn as_f32(self) -> f32 {
        self.0 as f32 / 120.0
    }

    /// Whether the scale is a whole number (1, 2, 3 ...).
    pub fn is_integer(self) -> bool {
        self.0.is_multiple_of(120)
    }
}

impl Default for Scale {
    fn default() -> Self {
        Self::ONE
    }
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Frame")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("scale", &self.scale.as_f64())
            .finish_non_exhaustive()
    }
}

impl Frame {
    /// A fully transparent frame. Zero-sized frames are allowed (nothing to show).
    pub fn new(width: u32, height: u32, scale: Scale) -> Self {
        let len = width as usize * height as usize;
        Self { width, height, scale, pixels: vec![0; len], blur_behind: None, insets: [0; 4] }
    }

    /// A frame from existing pixels; `None` if the length does not match.
    pub fn from_pixels(width: u32, height: u32, scale: Scale, pixels: Vec<u32>) -> Option<Self> {
        (pixels.len() == width as usize * height as usize).then_some(Self {
            width,
            height,
            scale,
            pixels,
            blur_behind: None,
            insets: [0; 4],
        })
    }

    /// Width in physical pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Height in physical pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// The scale the frame was rendered at.
    pub fn scale(&self) -> Scale {
        self.scale
    }

    /// Size in logical pixels (physical size divided by the scale, rounded up).
    pub fn logical_size(&self) -> (u32, u32) {
        let s = self.scale.as_f64();
        // Sizes are small positive numbers; the casts cannot overflow.
        ((f64::from(self.width) / s).ceil() as u32, (f64::from(self.height) / s).ceil() as u32)
    }

    /// Where the compositor should blur behind the frame, if anywhere.
    pub fn blur_behind(&self) -> Option<BlurRegion> {
        self.blur_behind
    }

    /// Ask for (or stop asking for) a blur behind part of the frame.
    pub fn set_blur_behind(&mut self, region: Option<BlurRegion>) {
        self.blur_behind = region;
    }

    /// Transparent margins around the visible clock (its panel, or its
    /// text and shapes when there is no panel) that exist only for shadows
    /// and glows: `[top, right, bottom, left]` in physical px. The platform
    /// layer places the frame so that `position.offset` measures to the
    /// visible clock, not to these margins; shadows may then extend past the
    /// screen edge, which is what users expect.
    pub fn insets(&self) -> [u32; 4] {
        self.insets
    }

    /// Set the effect margins (see [`Frame::insets`]).
    pub fn set_insets(&mut self, insets: [u32; 4]) {
        self.insets = insets;
    }

    /// The effect margins in logical px, rounded: `[top, right, bottom, left]`.
    pub fn logical_insets(&self) -> [i32; 4] {
        let s = self.scale.as_f64();
        // Margins are small; the cast cannot overflow.
        self.insets.map(|v| (f64::from(v) / s).round() as i32)
    }

    /// Whether the frame has no pixels.
    pub fn is_empty(&self) -> bool {
        self.pixels.is_empty()
    }

    /// The pixels, row-major.
    pub fn pixels(&self) -> &[u32] {
        &self.pixels
    }

    /// Mutable pixels, row-major.
    pub fn pixels_mut(&mut self) -> &mut [u32] {
        &mut self.pixels
    }

    /// One row of pixels.
    pub fn row(&self, y: u32) -> &[u32] {
        let w = self.width as usize;
        let start = y as usize * w;
        &self.pixels[start..start + w]
    }

    /// The pixels as native-endian bytes (B,G,R,A on little-endian).
    pub fn as_bytes(&self) -> Vec<u8> {
        self.pixels.iter().flat_map(|p| p.to_ne_bytes()).collect()
    }

    /// Write the pixels multiplied by `opacity` (0..=1) into `out`, which must
    /// hold exactly `width * height` pixels. Used for fades: premultiplied
    /// pixels scale by multiplying every channel.
    pub fn write_with_opacity(&self, opacity: f32, out: &mut [u32]) {
        debug_assert_eq!(out.len(), self.pixels.len());
        let k = (opacity.clamp(0.0, 1.0) * 256.0).round() as u32; // 0..=256
        if k >= 256 {
            out.copy_from_slice(&self.pixels);
            return;
        }
        for (dst, &src) in out.iter_mut().zip(&self.pixels) {
            // Scale the two 8-bit lanes at a time (A_G_ and R_B_ pairs).
            let ag = (((src >> 8) & 0x00ff_00ff) * k) & 0xff00_ff00;
            let rb = (((src & 0x00ff_00ff) * k) >> 8) & 0x00ff_00ff;
            *dst = ag | rb;
        }
    }

    /// Whether every pixel's colour channels are at most its alpha, as
    /// premultiplied pixels must be. For tests.
    pub fn is_valid_premultiplied(&self) -> bool {
        self.pixels.iter().all(|&p| {
            let a = p >> 24;
            ((p >> 16) & 0xff) <= a && ((p >> 8) & 0xff) <= a && (p & 0xff) <= a
        })
    }

    /// The bounding box `(x, y, w, h)` of the non-transparent pixels, if any.
    pub fn content_bounds(&self) -> Option<(u32, u32, u32, u32)> {
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for y in 0..self.height {
            for (x, &p) in self.row(y).iter().enumerate() {
                if p >> 24 != 0 {
                    let x = x as u32;
                    x0 = x0.min(x);
                    x1 = x1.max(x);
                    y0 = y0.min(y);
                    y1 = y1.max(y);
                }
            }
        }
        (x0 <= x1).then(|| (x0, y0, x1 - x0 + 1, y1 - y0 + 1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opacity_scales_every_channel() {
        let f = Frame::from_pixels(2, 1, Scale::ONE, vec![0xffff_ffff, 0x8040_2010]).unwrap();
        let mut out = vec![0; 2];
        f.write_with_opacity(0.5, &mut out);
        assert_eq!(out[0], 0x7f7f_7f7f, "{:08x}", out[0]);
        assert!(Frame::from_pixels(2, 1, Scale::ONE, out.clone()).unwrap().is_valid_premultiplied());
        f.write_with_opacity(1.0, &mut out);
        assert_eq!(out, f.pixels());
        f.write_with_opacity(0.0, &mut out);
        assert_eq!(out, vec![0, 0]);
    }

    #[test]
    fn logical_size_rounds_up() {
        let f = Frame::new(301, 100, Scale::from_f64(1.5));
        assert_eq!(f.logical_size(), (201, 67));
        assert!(Scale::from_f64(2.0).is_integer());
        assert!(!Scale::from_f64(1.25).is_integer());
    }

    #[test]
    fn content_bounds_finds_opaque_area() {
        let mut f = Frame::new(4, 3, Scale::ONE);
        f.pixels_mut()[4 + 1] = 0xff00_0000;
        f.pixels_mut()[2 * 4 + 2] = 0x1000_0000;
        assert_eq!(f.content_bounds(), Some((1, 1, 2, 2)));
        assert_eq!(Frame::new(3, 3, Scale::ONE).content_bounds(), None);
    }
}
