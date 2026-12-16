//! The preview stage: the clock as the daemon will draw it, rendered by
//! `horalux-render` over a choice of backdrops, ticking only when the
//! picture changes (every second when seconds show, else every minute).

use std::time::Duration;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, Frame, Margin, Rect, Role, Sense, Stroke, StrokeKind, Ui,
    WidgetInfo, pos2, vec2,
};
use horalux_core::format;

use crate::app::HoraluxApp;
use crate::paint::{self, Icon};
use crate::theme::{Tokens, font, radius};
use crate::widgets;

/// What the preview clock is drawn over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Backdrop {
    /// An abstract dusk wallpaper.
    #[default]
    Wallpaper,
    /// A dark desktop.
    Dark,
    /// A light desktop or document.
    Light,
    /// A checkerboard, to judge transparency.
    Checker,
}

impl Backdrop {
    /// Every backdrop, in toggle order.
    pub const ALL: [Self; 4] = [Self::Wallpaper, Self::Dark, Self::Light, Self::Checker];

    /// Stable id for the preferences file.
    pub fn id(self) -> &'static str {
        match self {
            Self::Wallpaper => "wallpaper",
            Self::Dark => "dark",
            Self::Light => "light",
            Self::Checker => "checker",
        }
    }

    /// Parse an id.
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.id() == s)
    }

    fn icon(self) -> Icon {
        match self {
            Self::Wallpaper => Icon::Landscape,
            Self::Dark => Icon::Moon,
            Self::Light => Icon::Sun,
            Self::Checker => Icon::Checker,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Wallpaper => "Over a wallpaper",
            Self::Dark => "Over a dark desktop",
            Self::Light => "Over a light desktop",
            Self::Checker => "Over a checkerboard, to see transparency",
        }
    }
}

/// Paint `backdrop` into `rect` (clipped by the caller).
pub fn paint_backdrop(painter: &egui::Painter, rect: Rect, backdrop: Backdrop) {
    match backdrop {
        Backdrop::Wallpaper => {
            let hex = |v: u32| Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
            paint::gradient_rect(painter, rect, [hex(0x1b2a4e), hex(0x3b2f63), hex(0xc8644b), hex(0x6b3c66)]);
            let glow = |x: f32, y: f32, r: f32, c: Color32| {
                paint::radial_glow(
                    painter,
                    pos2(rect.left() + rect.width() * x, rect.top() + rect.height() * y),
                    r,
                    c,
                );
            };
            glow(0.82, 0.95, rect.width() * 0.45, Color32::from_rgba_unmultiplied(255, 170, 90, 120));
            glow(0.15, 0.1, rect.width() * 0.35, Color32::from_rgba_unmultiplied(90, 140, 255, 70));
            glow(0.45, 0.7, rect.width() * 0.3, Color32::from_rgba_unmultiplied(230, 90, 160, 60));
            // Two soft hills along the bottom, like a landscape wallpaper.
            let hill = |cx: f32, w: f32, h: f32, c: Color32| {
                let pts: Vec<egui::Pos2> = (0..=32)
                    .map(|i| {
                        let t = i as f32 / 32.0;
                        let x = rect.left() + rect.width() * (cx - w / 2.0 + w * t);
                        let y = rect.bottom() - rect.height() * h * (std::f32::consts::PI * t).sin();
                        pos2(x.clamp(rect.left(), rect.right()), y)
                    })
                    .collect();
                painter.add(egui::Shape::convex_polygon(pts, c, Stroke::NONE));
            };
            hill(0.25, 0.9, 0.32, Color32::from_rgba_unmultiplied(40, 26, 58, 200));
            hill(0.8, 0.8, 0.24, Color32::from_rgba_unmultiplied(28, 20, 44, 220));
        }
        Backdrop::Dark => {
            painter.rect_filled(rect, 0.0, Color32::from_rgb(0x23, 0x25, 0x2b));
        }
        Backdrop::Light => {
            painter.rect_filled(rect, 0.0, Color32::from_rgb(0xec, 0xee, 0xf1));
        }
        Backdrop::Checker => {
            paint::checker(
                painter,
                rect,
                12.0,
                Color32::from_rgb(0xcf, 0xd2, 0xd8),
                Color32::from_rgb(0xa9, 0xad, 0xb5),
            );
        }
    }
}

impl HoraluxApp {
    /// The preview stage, `height` points tall. Its height depends on the
    /// window only, never on the clock, so editing never moves the controls
    /// under the pointer; a clock too big for it is scaled down to fit.
    pub(crate) fn stage(&mut self, ui: &mut Ui, tokens: &Tokens, height: f32) {
        let (rect, stage) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let corner = CornerRadius::same(radius::STAGE);
        let painter = ui.painter_at(rect);
        // Backdrop, clipped to a rounded rectangle by drawing it and then the corners' frame.
        paint_backdrop(&painter, rect, self.backdrop);
        let ring = tokens.bg;
        for (c, a) in [
            (rect.left_top(), (0.0, 0.0)),
            (rect.right_top(), (-1.0, 0.0)),
            (rect.right_bottom(), (-1.0, -1.0)),
            (rect.left_bottom(), (0.0, -1.0)),
        ] {
            mask_corner(&painter, c, a, f32::from(radius::STAGE), ring);
        }
        painter.rect_stroke(rect, corner, Stroke::new(1.0_f32, tokens.line), StrokeKind::Inside);

        let now = jiff::Timestamp::now();
        let config = self.session.draft().clone();
        let ppp = ui.ctx().pixels_per_point();
        let inner = rect.shrink2(vec2(24.0, 14.0));
        let rendered = self.renders.main(&config, now, ppp).cloned();
        match rendered {
            Some(r) => {
                let (img, fit) = r.place_in(inner);
                painter.image(
                    r.texture.id(),
                    img,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
                if fit < 0.995 && rect.height() >= 140.0 {
                    let text = format!("Scaled to fit: {:.0} %", fit * 100.0);
                    caption_pill(
                        &painter,
                        rect.left_bottom() + vec2(12.0, -12.0),
                        Align2::LEFT_BOTTOM,
                        &text,
                    );
                }
            }
            None if self.renders.main_failed() => {
                // The renderer is unavailable: show the text it would draw.
                let text = format::format(&format::pattern_for(&config.clock), &config.clock, now);
                let color = config
                    .appearance
                    .color
                    .map_or(Color32::WHITE, |c| Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a));
                let size = (34.0 * config.appearance.scale).clamp(12.0, 120.0);
                painter.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    text,
                    egui::FontId::new(size, crate::theme::display()),
                    color,
                );
                caption_pill(
                    &painter,
                    rect.left_bottom() + vec2(12.0, -12.0),
                    Align2::LEFT_BOTTOM,
                    "Approximate preview",
                );
            }
            None => {}
        }

        // For screen readers: what the preview shows.
        let spoken = format!(
            "Preview of the clock: {}",
            format::format(&format::pattern_for(&config.clock), &config.clock, now).replace('\n', ", ")
        );
        stage.widget_info(|| WidgetInfo::labeled(Role::Image, true, &spoken));

        // Backdrop toggle, top right.
        let toggle = Rect::from_min_size(
            rect.right_top() + vec2(-12.0 - 4.0 * 30.0 - 8.0, 12.0),
            vec2(4.0 * 30.0 + 8.0, 36.0),
        );
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(toggle));
        Frame::new()
            .fill(Color32::from_black_alpha(110))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(3))
            .show(&mut child, |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.horizontal(|ui| {
                    for b in Backdrop::ALL {
                        let (r, resp) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
                        let selected = self.backdrop == b;
                        let name = format!("Preview {}", b.label().to_lowercase());
                        resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, selected, &name));
                        if selected {
                            ui.painter().rect_filled(r, 7.0, Color32::from_white_alpha(46));
                        } else if resp.hovered() {
                            ui.painter().rect_filled(r, 7.0, Color32::from_white_alpha(22));
                        }
                        let fg = if selected { Color32::WHITE } else { Color32::from_white_alpha(170) };
                        paint::icon(
                            ui.painter(),
                            Rect::from_center_size(r.center(), vec2(16.0, 16.0)),
                            b.icon(),
                            fg,
                        );
                        widgets::focus_ring(ui, &resp, r, 7.0, tokens);
                        if resp.on_hover_text(b.label()).clicked() {
                            self.backdrop = b;
                        }
                    }
                });
            });

        // Live indicator, bottom right.
        let live = match (self.session.online(), self.session.live_differs()) {
            (true, true) => "On screen now, not saved",
            (true, false) => "Live on screen",
            (false, _) => "Preview only",
        };
        caption_pill(&painter, rect.right_bottom() + vec2(-12.0, -12.0), Align2::RIGHT_BOTTOM, live);

        // Tick: redraw when the picture next changes.
        let next = format::tick_for(&config.clock).next_after(now);
        let wait = Duration::try_from(next.duration_since(now)).unwrap_or(Duration::from_millis(200));
        ui.ctx().request_repaint_after(wait + Duration::from_millis(5));
    }
}

/// Paint the area outside a rounded corner in `color`, so content drawn as a
/// plain rectangle looks rounded.
fn mask_corner(painter: &egui::Painter, corner: egui::Pos2, dir: (f32, f32), r: f32, color: Color32) {
    let sx = if dir.0 < 0.0 { -1.0 } else { 1.0 };
    let sy = if dir.1 < 0.0 { -1.0 } else { 1.0 };
    let center = corner + vec2(sx * r, sy * r);
    let mut pts = vec![corner];
    let start = match (sx > 0.0, sy > 0.0) {
        (true, true) => std::f32::consts::PI,
        (false, true) => 1.5 * std::f32::consts::PI,
        (false, false) => 0.0,
        (true, false) => 0.5 * std::f32::consts::PI,
    };
    for i in 0..=12 {
        let a = start + std::f32::consts::FRAC_PI_2 * i as f32 / 12.0;
        pts.push(center + r * egui::Vec2::angled(a));
    }
    // A fan from the corner point covers the area between the corner and the arc.
    let mut mesh = egui::Mesh::default();
    for p in &pts {
        mesh.colored_vertex(*p, color);
    }
    for i in 1..pts.len() as u32 - 1 {
        mesh.add_triangle(0, i, i + 1);
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// A small dark pill with white text, readable over any backdrop.
fn caption_pill(painter: &egui::Painter, anchor: egui::Pos2, align: Align2, text: &str) {
    let galley = painter.layout_no_wrap(text.to_owned(), font::caption(), Color32::from_white_alpha(230));
    let size = galley.size() + vec2(16.0, 8.0);
    let rect = align.anchor_size(anchor, size);
    painter.rect_filled(rect, rect.height() / 2.0, Color32::from_black_alpha(110));
    painter.galley(rect.min + vec2(8.0, 4.0), galley, Color32::WHITE);
}
