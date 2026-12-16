//! Where the clock goes: an [`Anchor`] on an output plus an offset. This is
//! the single placement engine: the platform layer (X11 windows, Wayland
//! layer surfaces) and the GUI's position preview all use it.
//!
//! On an axis where the anchor touches an edge, the offset is the distance
//! inwards from that edge (so `top-right` with `[24, 24]` sits 24 px from the
//! top and 24 px from the right). On a centred axis the offset is a signed
//! shift: positive moves right (x) or down (y).
//!
//! The offset measures to the **visible clock**: a frame's
//! [`insets`](crate::frame::Frame::insets) (transparent margins kept for
//! shadows and glows) are excluded, and on a centred axis the visible box is
//! centred. The frame may then stick out of the output; [`place_frame`]
//! crops it there, so a shadow never spills onto a neighbouring monitor.
//!
//! All functions work in one unit system of the caller's choice: logical px
//! (the GUI) or physical px (the platform layer, with the offset already
//! scaled).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// A rectangle in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Rect {
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
}

/// One of the nine screen positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Anchor {
    /// Top-left corner.
    TopLeft,
    /// Top edge, centred horizontally.
    Top,
    /// Top-right corner.
    #[default]
    TopRight,
    /// Left edge, centred vertically.
    Left,
    /// The centre of the screen.
    Center,
    /// Right edge, centred vertically.
    Right,
    /// Bottom-left corner.
    BottomLeft,
    /// Bottom edge, centred horizontally.
    Bottom,
    /// Bottom-right corner.
    BottomRight,
}

/// Alignment along one axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Align {
    /// Left or top edge.
    Start,
    /// Centred.
    Center,
    /// Right or bottom edge.
    End,
}

impl Anchor {
    /// Every anchor, in reading order (rows top to bottom).
    pub const ALL: [Self; 9] = [
        Self::TopLeft,
        Self::Top,
        Self::TopRight,
        Self::Left,
        Self::Center,
        Self::Right,
        Self::BottomLeft,
        Self::Bottom,
        Self::BottomRight,
    ];

    /// Horizontal and vertical alignment.
    pub const fn align(self) -> (Align, Align) {
        use Align::{Center as C, End as E, Start as S};
        match self {
            Self::TopLeft => (S, S),
            Self::Top => (C, S),
            Self::TopRight => (E, S),
            Self::Left => (S, C),
            Self::Center => (C, C),
            Self::Right => (E, C),
            Self::BottomLeft => (S, E),
            Self::Bottom => (C, E),
            Self::BottomRight => (E, E),
        }
    }

    /// The config spelling (`"top-right"` ...).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TopLeft => "top-left",
            Self::Top => "top",
            Self::TopRight => "top-right",
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
            Self::BottomLeft => "bottom-left",
            Self::Bottom => "bottom",
            Self::BottomRight => "bottom-right",
        }
    }
}

impl fmt::Display for Anchor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Anchor {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let norm = s.trim().to_ascii_lowercase().replace(['_', ' '], "-");
        let norm = match norm.as_str() {
            "centre" | "middle" => "center",
            "top-center" | "top-centre" | "top-middle" => "top",
            "bottom-center" | "bottom-centre" | "bottom-middle" => "bottom",
            "center-left" | "middle-left" | "left-center" => "left",
            "center-right" | "middle-right" | "right-center" => "right",
            "tl" => "top-left",
            "tr" => "top-right",
            "bl" => "bottom-left",
            "br" => "bottom-right",
            other => other,
        };
        Self::ALL.into_iter().find(|a| a.as_str() == norm).ok_or_else(|| {
            format!(
                "unknown position {s:?}; use one of: {}",
                Self::ALL.iter().map(|a| a.as_str()).collect::<Vec<_>>().join(", ")
            )
        })
    }
}

/// Start of a `visible` long box aligned in an `area` long space starting at
/// 0, `offset` from the anchored edge (a signed shift when centred). The one
/// formula every placement below uses.
fn visible_start(align: Align, offset: i64, area: i64, visible: i64) -> i64 {
    match align {
        Align::Start => offset,
        Align::End => area - offset - visible,
        Align::Center => (area - visible).div_euclid(2) + offset,
    }
}

fn clamp_i32(v: i64) -> i32 {
    // Real desktops are far smaller than i32; clamp instead of wrapping.
    v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// The top-left position of a `size` box anchored in `area`, for a box with
/// no insets and no cropping (the whole box is the visible clock). Frames
/// with shadow margins use [`place_frame`].
pub fn place(anchor: Anchor, offset: (i32, i32), area: Rect, size: (u32, u32)) -> (i32, i32) {
    let (ax, ay) = anchor.align();
    let x = visible_start(ax, i64::from(offset.0), i64::from(area.width), i64::from(size.0));
    let y = visible_start(ay, i64::from(offset.1), i64::from(area.height), i64::from(size.1));
    (clamp_i32(i64::from(area.x) + x), clamp_i32(i64::from(area.y) + y))
}

/// The shown part of a frame along one axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    /// Where the shown part starts, from the area's start edge (>= 0).
    pub pos: i64,
    /// The first shown pixel of the frame.
    pub src: u32,
    /// How many pixels are shown (> 0).
    pub len: u32,
}

/// Place a `frame` long frame on an `area` long axis so that its visible
/// part (without `inset_start` and `inset_end`) is `offset` from the anchored
/// edge, or centred and shifted by `offset`. Cropped to `0..area`; `None` if
/// nothing of the frame is inside.
pub fn place_axis(
    align: Align,
    offset: i64,
    area: i64,
    frame: u32,
    inset_start: u32,
    inset_end: u32,
) -> Option<Span> {
    let (frame, is, ie) = (i64::from(frame), i64::from(inset_start), i64::from(inset_end));
    let fstart = visible_start(align, offset, area, (frame - is - ie).max(0)) - is;
    let (start, end) = (fstart.max(0), (fstart + frame).min(area));
    // Both differences are within 0..=frame, which is a u32.
    (end > start).then(|| Span { pos: start, src: (start - fstart) as u32, len: (end - start) as u32 })
}

/// Where a frame goes on an output (see [`place_frame`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Placement {
    /// Top-left corner of the shown part, in the area's coordinates.
    pub x: i32,
    /// Top-left corner of the shown part, in the area's coordinates.
    pub y: i32,
    /// The shown part of the frame, in frame coordinates: the whole frame
    /// unless it sticks out of the area.
    pub crop: Rect,
}

impl Placement {
    /// Where the frame's top-left corner would be without cropping (may be
    /// outside the area): for drawing the whole frame clipped to the output.
    pub fn frame_origin(&self) -> (i32, i32) {
        (self.x - self.crop.x, self.y - self.crop.y)
    }

    /// Whether the frame is shown whole.
    pub fn is_whole(&self, frame: (u32, u32)) -> bool {
        (self.crop.x, self.crop.y, self.crop.width, self.crop.height) == (0, 0, frame.0, frame.1)
    }
}

/// Place a `frame` (with `insets` `[top, right, bottom, left]`, see
/// [`Frame::insets`](crate::frame::Frame::insets)) on `area` so that the
/// visible clock is `offset` from the anchored edges (or centred and shifted),
/// cropped to the area. `offset`, `area`, `frame` and `insets` share one unit
/// (logical or physical px). `None` if nothing of the frame is on the area.
pub fn place_frame(
    anchor: Anchor,
    offset: (i32, i32),
    area: Rect,
    frame: (u32, u32),
    insets: [u32; 4],
) -> Option<Placement> {
    let (ax, ay) = anchor.align();
    let [t, r, b, l] = insets;
    let x = place_axis(ax, i64::from(offset.0), i64::from(area.width), frame.0, l, r)?;
    let y = place_axis(ay, i64::from(offset.1), i64::from(area.height), frame.1, t, b)?;
    Some(Placement {
        x: clamp_i32(i64::from(area.x) + x.pos),
        y: clamp_i32(i64::from(area.y) + y.pos),
        crop: Rect { x: x.src as i32, y: y.src as i32, width: x.len, height: y.len },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect { x: 0, y: 0, width: 1920, height: 1080 };

    #[test]
    fn corners_measure_inwards() {
        assert_eq!(place(Anchor::TopLeft, (24, 10), SCREEN, (200, 60)), (24, 10));
        assert_eq!(place(Anchor::TopRight, (24, 10), SCREEN, (200, 60)), (1920 - 200 - 24, 10));
        assert_eq!(place(Anchor::BottomRight, (0, 0), SCREEN, (200, 60)), (1720, 1020));
    }

    #[test]
    fn centred_axes_shift() {
        assert_eq!(place(Anchor::Center, (0, 0), SCREEN, (200, 60)), (860, 510));
        assert_eq!(place(Anchor::Top, (-30, 5), SCREEN, (200, 60)), (830, 5));
    }

    #[test]
    fn respects_output_origin() {
        let second = Rect { x: 1920, y: -200, width: 2560, height: 1440 };
        assert_eq!(place(Anchor::TopLeft, (8, 8), second, (100, 40)), (1928, -192));
    }

    const HD: Rect = Rect { x: 0, y: 0, width: 1920, height: 1080 };

    #[test]
    fn visible_edge_measures_the_offset() {
        // 300x100 frame with a 20 px shadow margin all round: visible 260x60.
        let ins = [20; 4];
        let p = place_frame(Anchor::TopRight, (24, 24), HD, (300, 100), ins).unwrap();
        assert_eq!((p.x + 300 - 20, p.y + 20), (1920 - 24, 24), "visible right/top edges at the offset");
        assert!(p.is_whole((300, 100)));
        // Offset 0: the shadow sticks out and is cropped.
        let p = place_frame(Anchor::BottomLeft, (0, 0), HD, (300, 100), ins).unwrap();
        assert_eq!((p.x, p.y), (0, 1080 - 80));
        assert_eq!(p.crop, Rect { x: 20, y: 0, width: 280, height: 80 });
        assert_eq!(p.frame_origin(), (-20, 1000));
        // Centred: the visible box is centred even with asymmetric insets.
        let p = place_frame(Anchor::Center, (0, 0), HD, (300, 100), [0, 40, 0, 0]).unwrap();
        assert_eq!(p.x, (1920 - 260) / 2);
        // A second output: positions are in the area's coordinates.
        let second = Rect { x: 1920, y: -200, width: 2560, height: 1440 };
        let p = place_frame(Anchor::TopLeft, (8, 8), second, (100, 40), [4; 4]).unwrap();
        assert_eq!((p.x + 4, p.y + 4), (1928, -192));
        // Entirely off the area.
        assert!(place_frame(Anchor::TopLeft, (-5000, 0), HD, (300, 100), ins).is_none());
    }

    #[test]
    fn without_insets_place_frame_agrees_with_place() {
        for a in Anchor::ALL {
            for off in [(0, 0), (24, 24), (-30, 17)] {
                let p = place_frame(a, off, HD, (200, 60), [0; 4]).unwrap();
                assert_eq!(p.frame_origin(), place(a, off, HD, (200, 60)), "{a} {off:?}");
            }
        }
    }

    #[test]
    fn axis_crops_both_ends() {
        let s = place_axis(Align::Center, 0, 100, 140, 30, 30).unwrap();
        assert_eq!(s, Span { pos: 0, src: 20, len: 100 }, "wider than the area: cropped on both sides");
        assert_eq!(place_axis(Align::End, 0, 100, 50, 10, 10), Some(Span { pos: 60, src: 0, len: 40 }));
    }

    #[test]
    fn parses_friendly_names() {
        assert_eq!("top-right".parse::<Anchor>().unwrap(), Anchor::TopRight);
        assert_eq!("Bottom Center".parse::<Anchor>().unwrap(), Anchor::Bottom);
        assert_eq!("br".parse::<Anchor>().unwrap(), Anchor::BottomRight);
        assert_eq!("centre".parse::<Anchor>().unwrap(), Anchor::Center);
        assert!("upper-left".parse::<Anchor>().is_err());
    }
}
