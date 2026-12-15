//! Where the clock goes: an [`Anchor`] on an output plus an offset.
//!
//! On an axis where the anchor touches an edge, the offset is the distance
//! inwards from that edge (so `top-right` with `[24, 24]` sits 24 px from the
//! top and 24 px from the right). On a centred axis the offset is a signed
//! shift: positive moves right (x) or down (y).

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

fn place_axis(align: Align, offset: i32, start: i32, area: u32, size: u32) -> i32 {
    let (area, size) = (i64::from(area), i64::from(size));
    let start = i64::from(start);
    let offset = i64::from(offset);
    let pos = match align {
        Align::Start => start + offset,
        Align::End => start + area - size - offset,
        Align::Center => start + (area - size) / 2 + offset,
    };
    // Clamp into i32 range; real desktops are far smaller.
    pos.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// The top-left position of a `size` (logical px) box anchored in `area`.
pub fn place(anchor: Anchor, offset: (i32, i32), area: Rect, size: (u32, u32)) -> (i32, i32) {
    let (ax, ay) = anchor.align();
    (
        place_axis(ax, offset.0, area.x, area.width, size.0),
        place_axis(ay, offset.1, area.y, area.height, size.1),
    )
}

/// Margins for a Wayland layer surface anchored per `anchor`: `(top, right,
/// bottom, left)`. For a centred axis the layer-shell protocol has no margin,
/// so a non-zero shift is expressed by anchoring that axis to its start edge
/// instead; [`layer_anchor_edges`] reports which edges to anchor.
pub fn layer_margins(anchor: Anchor, offset: (i32, i32), area: (u32, u32), size: (u32, u32)) -> [i32; 4] {
    let (ax, ay) = anchor.align();
    let (mut top, mut right, mut bottom, mut left) = (0, 0, 0, 0);
    match ax {
        Align::Start => left = offset.0,
        Align::End => right = offset.0,
        Align::Center if offset.0 != 0 => left = place_axis(Align::Center, offset.0, 0, area.0, size.0),
        Align::Center => {}
    }
    match ay {
        Align::Start => top = offset.1,
        Align::End => bottom = offset.1,
        Align::Center if offset.1 != 0 => top = place_axis(Align::Center, offset.1, 0, area.1, size.1),
        Align::Center => {}
    }
    [top, right, bottom, left]
}

/// Which edges to anchor a layer surface to: `(top, right, bottom, left)`.
/// A centred axis with a non-zero shift anchors its start edge (see
/// [`layer_margins`]); with no shift it is left unanchored so the compositor
/// centres it exactly.
pub fn layer_anchor_edges(anchor: Anchor, offset: (i32, i32)) -> [bool; 4] {
    let (ax, ay) = anchor.align();
    let left = matches!(ax, Align::Start) || (matches!(ax, Align::Center) && offset.0 != 0);
    let right = matches!(ax, Align::End);
    let top = matches!(ay, Align::Start) || (matches!(ay, Align::Center) && offset.1 != 0);
    let bottom = matches!(ay, Align::End);
    [top, right, bottom, left]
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

    #[test]
    fn layer_shell_mapping() {
        assert_eq!(layer_anchor_edges(Anchor::TopRight, (24, 24)), [true, true, false, false]);
        assert_eq!(layer_margins(Anchor::TopRight, (24, 12), (1920, 1080), (200, 60)), [12, 24, 0, 0]);
        // Centred with no shift: unanchored horizontally.
        assert_eq!(layer_anchor_edges(Anchor::Top, (0, 10)), [true, false, false, false]);
        // Centred with a shift: anchored left with a computed margin.
        assert_eq!(layer_anchor_edges(Anchor::Top, (50, 10)), [true, false, false, true]);
        assert_eq!(layer_margins(Anchor::Top, (50, 10), (1920, 1080), (200, 60)), [10, 0, 0, 910]);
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
