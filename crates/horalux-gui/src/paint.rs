//! Low-level painting: gradient fills, soft glows, the logo and vector icons.
//!
//! egui fills a shape with one colour; gradients and glows are built here as
//! small vertex-coloured meshes. Icons are vectors on a 24-unit grid so they
//! stay crisp at any scale and match the type weight. The mesh helpers are
//! adapted from Sonolux (MIT, same owner).

use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::sync::Arc;

use eframe::egui::{
    Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2,
    epaint::{Mesh, PathShape, PathStroke},
    pos2, vec2,
};

use crate::theme::fade;

/// Fill `rect` with a four-corner gradient (top-left, top-right,
/// bottom-right, bottom-left), split into `n`×`n` cells so corners blend
/// smoothly.
pub fn gradient_rect(painter: &Painter, rect: Rect, corners: [Color32; 4]) {
    let n = 6u32;
    let mut mesh = Mesh::default();
    let mix = |a: Color32, b: Color32, t: f32| crate::theme::lerp_color(a, b, t);
    for j in 0..=n {
        for i in 0..=n {
            let (u, v) = (i as f32 / n as f32, j as f32 / n as f32);
            let top = mix(corners[0], corners[1], u);
            let bottom = mix(corners[3], corners[2], u);
            let p = pos2(rect.left() + rect.width() * u, rect.top() + rect.height() * v);
            mesh.colored_vertex(p, mix(top, bottom, v));
        }
    }
    let row = n + 1;
    for j in 0..n {
        for i in 0..n {
            let a = j * row + i;
            mesh.add_triangle(a, a + 1, a + row);
            mesh.add_triangle(a + 1, a + row + 1, a + row);
        }
    }
    painter.add(Shape::Mesh(Arc::new(mesh)));
}

/// A soft round glow: bright centre, smooth falloff to transparent.
pub fn radial_glow(painter: &Painter, center: Pos2, radius: f32, color: Color32) {
    if radius <= 0.5 || color.a() == 0 {
        return;
    }
    // Rings at these radii/intensities approximate a Gaussian with few vertices.
    const RINGS: [(f32, f32); 4] = [(0.0, 1.0), (0.3, 0.62), (0.62, 0.22), (1.0, 0.0)];
    let segments = 40u32;
    let mut mesh = Mesh::default();
    mesh.colored_vertex(center, color);
    for &(r, k) in &RINGS[1..] {
        for s in 0..segments {
            let a = TAU * s as f32 / segments as f32;
            mesh.colored_vertex(center + radius * r * Vec2::angled(a), fade(color, k));
        }
    }
    for s in 0..segments {
        let t = (s + 1) % segments;
        mesh.add_triangle(0, 1 + s, 1 + t);
        for ring in 0..2 {
            let base = 1 + ring * segments;
            let next = base + segments;
            mesh.add_triangle(base + s, next + s, base + t);
            mesh.add_triangle(base + t, next + s, next + t);
        }
    }
    painter.add(Shape::Mesh(Arc::new(mesh)));
}

/// A checkerboard (for showing transparency) clipped to `rect`.
pub fn checker(painter: &Painter, rect: Rect, cell: f32, a: Color32, b: Color32) {
    painter.rect_filled(rect, 0.0, a);
    let cols = (rect.width() / cell).ceil() as i32;
    let rows = (rect.height() / cell).ceil() as i32;
    let mut mesh = Mesh::default();
    for j in 0..rows {
        for i in 0..cols {
            if (i + j) % 2 == 0 {
                continue;
            }
            let min = pos2(rect.left() + i as f32 * cell, rect.top() + j as f32 * cell);
            let r = Rect::from_min_size(min, vec2(cell, cell)).intersect(rect);
            mesh.add_colored_rect(r, b);
        }
    }
    painter.add(Shape::Mesh(Arc::new(mesh)));
}

/// The Horalux mark: a dial with hands at 10:09 inside a ring, the minute
/// hand in the accent colour.
pub fn logo(painter: &Painter, rect: Rect, ink: Color32, accent: Color32) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) / 2.0;
    let w = (r * 0.14).max(1.4);
    painter.circle_stroke(c, r - w / 2.0, Stroke::new(w, ink));
    for i in 0..4 {
        let d = Vec2::angled(FRAC_PI_2 * i as f32);
        painter.line_segment([c + d * r * 0.62, c + d * r * 0.74], Stroke::new(w * 0.7, fade(ink, 0.7)));
    }
    // 10:09 -- hour hand towards ten, minute hand towards nine minutes past.
    let hour = Vec2::angled(-FRAC_PI_2 - TAU * (2.0 - 9.0 / 60.0) / 12.0);
    let minute = Vec2::angled(-FRAC_PI_2 + TAU * 9.0 / 60.0);
    painter.line_segment([c, c + hour * r * 0.42], Stroke::new(w * 1.1, ink));
    painter.line_segment([c, c + minute * r * 0.66], Stroke::new(w * 1.1, accent));
    painter.circle_filled(c, w * 0.9, accent);
}

/// Vector icons, drawn on a 24-unit grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// A clock face: the Clock page.
    Clock,
    /// A brush stroke over a swatch: the Style page.
    Style,
    /// A screen with a marker in a corner: the Position page.
    Position,
    /// A stopwatch: the Behaviour page.
    Behaviour,
    /// A gear: the System page.
    System,
    /// Search.
    Search,
    /// Done.
    Check,
    /// Close / clear.
    Close,
    /// Undo / revert.
    Revert,
    /// Power: start.
    Power,
    /// A flash of light: flash the clock now.
    Flash,
    /// Visible.
    Eye,
    /// Hidden.
    EyeOff,
    /// Chevron pointing down (expanded).
    ChevronDown,
    /// Chevron pointing right (collapsed).
    ChevronRight,
    /// A folder.
    Folder,
    /// A document.
    File,
    /// Something needs attention.
    Warning,
    /// Information.
    Info,
    /// A sun (light backdrop).
    Sun,
    /// A moon (dark backdrop).
    Moon,
    /// A landscape (wallpaper backdrop).
    Landscape,
    /// A checkerboard (transparency backdrop).
    Checker,
}

/// Outline of a rounded rectangle, clockwise from the top-left corner.
fn rounded_rect_points(rect: Rect, radius: f32) -> Vec<Pos2> {
    let r = radius.min(rect.width() / 2.0).min(rect.height() / 2.0).max(0.0);
    if r < 0.5 {
        return vec![rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()];
    }
    let segments = ((r * 0.6).ceil() as usize).clamp(3, 12);
    let corners = [
        (pos2(rect.left() + r, rect.top() + r), PI),
        (pos2(rect.right() - r, rect.top() + r), PI + FRAC_PI_2),
        (pos2(rect.right() - r, rect.bottom() - r), 0.0),
        (pos2(rect.left() + r, rect.bottom() - r), FRAC_PI_2),
    ];
    let mut points = Vec::with_capacity(4 * (segments + 1));
    for (center, start) in corners {
        for i in 0..=segments {
            let a = start + FRAC_PI_2 * i as f32 / segments as f32;
            points.push(center + r * Vec2::angled(a));
        }
    }
    points
}

/// Paint `icon` centred in `rect`, sized to the smaller side.
pub fn icon(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let size = rect.width().min(rect.height());
    let scale = size / 24.0;
    let origin = rect.center() - vec2(12.0, 12.0) * scale;
    let p = |x: f32, y: f32| origin + vec2(x, y) * scale;
    let w = (1.7 * scale).max(1.2);
    let stroke = Stroke::new(w, color);
    let line = |pts: Vec<Pos2>| {
        painter.add(PathShape::line(pts, PathStroke::new(w, color)));
    };
    let closed = |pts: Vec<Pos2>| {
        painter.add(PathShape::closed_line(pts, PathStroke::new(w, color)));
    };
    let fill = |pts: Vec<Pos2>| {
        painter.add(PathShape::convex_polygon(pts, color, Stroke::NONE));
    };
    let arc = |c: Pos2, r: f32, a0: f32, a1: f32| -> Vec<Pos2> {
        (0..=24).map(|i| c + r * scale * Vec2::angled(a0 + (a1 - a0) * i as f32 / 24.0)).collect()
    };
    let rrect = |x0: f32, y0: f32, x1: f32, y1: f32, r: f32| {
        painter.rect_stroke(Rect::from_min_max(p(x0, y0), p(x1, y1)), r * scale, stroke, StrokeKind::Middle);
    };
    match icon {
        Icon::Clock => {
            painter.circle_stroke(p(12.0, 12.0), 8.5 * scale, stroke);
            line(vec![p(12.0, 7.0), p(12.0, 12.0), p(15.5, 14.0)]);
        }
        Icon::Style => {
            // A swatch card with a brush tip crossing it.
            closed(rounded_rect_points(Rect::from_min_max(p(3.5, 4.0), p(14.5, 20.0)), 2.0 * scale));
            painter.circle_filled(p(9.0, 15.5), 1.6 * scale, color);
            line(vec![p(20.5, 4.5), p(13.0, 12.0)]);
            fill(vec![p(13.8, 10.5), p(15.5, 12.2), p(12.5, 14.5), p(11.0, 13.2)]);
        }
        Icon::Position => {
            rrect(3.0, 4.5, 21.0, 17.0, 2.5);
            line(vec![p(9.0, 20.0), p(15.0, 20.0)]);
            painter.rect_filled(Rect::from_min_max(p(14.0, 7.0), p(18.5, 9.5)), 1.0 * scale, color);
        }
        Icon::Behaviour => {
            painter.circle_stroke(p(12.0, 13.5), 7.5 * scale, stroke);
            line(vec![p(10.0, 3.5), p(14.0, 3.5)]);
            line(vec![p(12.0, 3.5), p(12.0, 6.0)]);
            line(vec![p(12.0, 13.5), p(15.0, 10.5)]);
        }
        Icon::System => {
            painter.circle_stroke(p(12.0, 12.0), 3.0 * scale, stroke);
            painter.circle_stroke(p(12.0, 12.0), 6.6 * scale, stroke);
            for i in 0..8 {
                let d = Vec2::angled(TAU * i as f32 / 8.0);
                painter.line_segment(
                    [p(12.0, 12.0) + d * 6.6 * scale, p(12.0, 12.0) + d * 9.2 * scale],
                    Stroke::new(w * 1.5, color),
                );
            }
        }
        Icon::Search => {
            painter.circle_stroke(p(10.5, 10.5), 5.8 * scale, stroke);
            line(vec![p(15.0, 15.0), p(19.5, 19.5)]);
        }
        Icon::Check => line(vec![p(5.0, 12.5), p(10.0, 17.5), p(19.0, 7.0)]),
        Icon::Close => {
            line(vec![p(6.5, 6.5), p(17.5, 17.5)]);
            line(vec![p(17.5, 6.5), p(6.5, 17.5)]);
        }
        Icon::Revert => {
            let pts = arc(p(12.5, 13.0), 6.5, -PI * 0.95, PI * 0.6);
            line(pts);
            let tip = p(12.5, 13.0) + 6.5 * scale * Vec2::angled(-PI * 0.95);
            line(vec![tip + vec2(-0.3, -4.0) * scale, tip, tip + vec2(3.8, -0.6) * scale]);
        }
        Icon::Power => {
            line(arc(p(12.0, 13.0), 7.0, -PI * 0.32, PI * 1.32));
            line(vec![p(12.0, 3.5), p(12.0, 11.0)]);
        }
        Icon::Flash => {
            fill(vec![p(13.5, 2.5), p(5.5, 13.5), p(11.5, 13.5)]);
            fill(vec![p(11.5, 13.5), p(13.0, 10.5), p(18.5, 10.5), p(10.5, 21.5)]);
            fill(vec![p(13.5, 2.5), p(11.5, 13.5), p(13.0, 10.5)]);
        }
        Icon::Eye | Icon::EyeOff => {
            let top = arc(p(12.0, 19.0), 11.0, -PI * 0.82, -PI * 0.18);
            let bottom = arc(p(12.0, 5.0), 11.0, PI * 0.18, PI * 0.82);
            line(top);
            line(bottom);
            painter.circle_stroke(p(12.0, 12.0), 2.8 * scale, stroke);
            if icon == Icon::EyeOff {
                line(vec![p(4.5, 4.5), p(19.5, 19.5)]);
            }
        }
        Icon::ChevronDown => line(vec![p(7.0, 10.0), p(12.0, 15.0), p(17.0, 10.0)]),
        Icon::ChevronRight => line(vec![p(10.0, 7.0), p(15.0, 12.0), p(10.0, 17.0)]),
        Icon::Folder => {
            closed(vec![p(3.5, 6.5), p(9.5, 6.5), p(11.5, 8.5), p(20.5, 8.5), p(20.5, 18.5), p(3.5, 18.5)]);
        }
        Icon::File => {
            closed(vec![p(6.0, 3.5), p(14.0, 3.5), p(18.5, 8.0), p(18.5, 20.5), p(6.0, 20.5)]);
            line(vec![p(13.5, 3.5), p(13.5, 8.5), p(18.5, 8.5)]);
        }
        Icon::Warning => {
            closed(vec![p(12.0, 3.5), p(21.0, 19.5), p(3.0, 19.5)]);
            line(vec![p(12.0, 9.5), p(12.0, 14.0)]);
            painter.circle_filled(p(12.0, 16.8), 1.1 * scale, color);
        }
        Icon::Info => {
            painter.circle_stroke(p(12.0, 12.0), 8.5 * scale, stroke);
            line(vec![p(12.0, 11.0), p(12.0, 16.5)]);
            painter.circle_filled(p(12.0, 7.8), 1.1 * scale, color);
        }
        Icon::Sun => {
            painter.circle_stroke(p(12.0, 12.0), 4.0 * scale, stroke);
            for i in 0..8 {
                let d = Vec2::angled(TAU * i as f32 / 8.0);
                line(vec![p(12.0, 12.0) + d * 6.8 * scale, p(12.0, 12.0) + d * 9.0 * scale]);
            }
        }
        Icon::Moon => {
            // A crescent: the outer arc round the left and bottom, closed by
            // an inner arc of a circle centred up and to the right.
            let mut pts = arc(p(12.0, 12.0), 8.0, -0.40 * PI, -1.90 * PI);
            let mut inner = arc(p(19.5, 8.5), 6.2, -2.454, -4.729);
            inner.reverse();
            pts.extend(inner);
            closed(pts);
        }
        Icon::Landscape => {
            rrect(3.0, 5.0, 21.0, 19.0, 2.5);
            line(vec![p(3.5, 16.5), p(9.0, 11.0), p(13.0, 15.0), p(15.5, 12.5), p(20.5, 17.0)]);
            painter.circle_filled(p(16.0, 8.8), 1.6 * scale, color);
        }
        Icon::Checker => {
            rrect(4.0, 4.0, 20.0, 20.0, 2.0);
            for (x, y) in [(4.0, 4.0), (12.0, 12.0)] {
                painter.rect_filled(Rect::from_min_size(p(x, y), vec2(8.0, 8.0) * scale), 0.0, color);
            }
        }
    }
}

/// The window icon: the Horalux mark, rasterised in code. (On Windows the
/// program file carries its icon.)
#[cfg(unix)]
pub fn icon_data() -> eframe::egui::IconData {
    let size = 64u32;
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    let c = size as f32 / 2.0;
    let seg = |px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32| {
        let (dx, dy) = (bx - ax, by - ay);
        let t = (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        ((px - ax - t * dx).powi(2) + (py - ay - t * dy).powi(2)).sqrt()
    };
    let hour = (-std::f32::consts::FRAC_PI_2) - std::f32::consts::TAU * (2.0 - 9.0 / 60.0) / 12.0;
    let minute = (-std::f32::consts::FRAC_PI_2) + std::f32::consts::TAU * 9.0 / 60.0;
    for y in 0..size {
        for x in 0..size {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = ((px - c).powi(2) + (py - c).powi(2)).sqrt();
            let cover = |dist: f32, half: f32| (half + 0.5 - dist).clamp(0.0, 1.0);
            let disk = cover(d, 30.0);
            let ring = cover((d - 25.5).abs(), 2.6);
            let h = cover(seg(px, py, c, c, c + hour.cos() * 13.0, c + hour.sin() * 13.0), 2.6);
            let m = cover(seg(px, py, c, c, c + minute.cos() * 19.0, c + minute.sin() * 19.0), 2.4);
            let dot = cover(d, 3.6);
            let light = ring.max(h);
            let amber = m.max(dot);
            let (bg, fg, ac): ([u8; 3], [u8; 3], [u8; 3]) =
                ([0x1e, 0x21, 0x27], [0xeb, 0xed, 0xf1], [0xf2, 0xa3, 0x3a]);
            let mut px = [0.0f32; 3];
            for i in 0..3 {
                let v = f32::from(bg[i]) * (1.0 - light) + f32::from(fg[i]) * light;
                px[i] = v * (1.0 - amber) + f32::from(ac[i]) * amber;
            }
            rgba.extend([px[0] as u8, px[1] as u8, px[2] as u8, (disk * 255.0) as u8]);
        }
    }
    eframe::egui::IconData { rgba, width: size, height: size }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_rect_points_stay_inside() {
        let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(100.0, 40.0));
        let pts = rounded_rect_points(rect, 12.0);
        assert!(pts.len() > 8);
        for p in &pts {
            assert!(rect.expand(0.01).contains(*p), "{p:?} outside {rect:?}");
        }
        assert_eq!(rounded_rect_points(rect, 0.0).len(), 4);
    }
}
