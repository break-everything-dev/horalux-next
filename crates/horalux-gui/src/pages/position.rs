//! The Position page: a diagram of the monitors with the clock where the
//! daemon will put it (drag it, or focus it and use the arrow keys), the
//! 3×3 anchor picker, offsets with nudge buttons, the monitor choice and the
//! full-screen switch.

use eframe::egui::{self, Align2, Color32, Key, Rect, RichText, Role, Sense, Stroke, StrokeKind, Ui, vec2};
use horalux_core::config::{Config, Layer, OutputSelector, limits};
use horalux_core::output::OutputInfo;
use horalux_core::placement::{self, Align as Axis, Anchor};

use crate::app::HoraluxApp;
use crate::paint::Icon;
use crate::pickers::{self, PickItem};
use crate::render::Footprint;
use crate::stage;
use crate::theme::{Tokens, fade, font, radius, space};
use crate::widgets::{self, setting_row};

/// Smallest size of the clock's handle on the monitor map, in points.
const HANDLE: egui::Vec2 = egui::Vec2::new(44.0, 24.0);

/// UI state of the Position page.
#[derive(Debug, Default)]
pub struct PositionUi {
    /// Offset when a drag started, and the drag's accumulated delta in logical px.
    drag: Option<([i32; 2], egui::Vec2)>,
    /// Monitor search (rarely needed, but the picker has one).
    output_query: String,
}

/// The monitors the clock appears on, by index into `outputs`.
pub fn targets(selector: &OutputSelector, outputs: &[OutputInfo]) -> Vec<usize> {
    let primary = || outputs.iter().position(|o| o.primary).unwrap_or(0);
    if outputs.is_empty() {
        return Vec::new();
    }
    match selector {
        OutputSelector::All => (0..outputs.len()).collect(),
        OutputSelector::Auto | OutputSelector::Primary => vec![primary()],
        OutputSelector::Name(n) => outputs.iter().position(|o| &o.name == n).into_iter().collect(),
        OutputSelector::Index(i) => {
            usize::try_from(*i).ok().filter(|i| *i < outputs.len()).into_iter().collect()
        }
    }
}

/// Moving the clock by `delta` on screen changes the offset by this much:
/// inwards from an anchored edge, a signed shift on a centred axis.
pub fn offset_delta(anchor: Anchor, delta: [i32; 2]) -> [i32; 2] {
    let (ax, ay) = anchor.align();
    let sign = |a: Axis| if a == Axis::End { -1 } else { 1 };
    [delta[0] * sign(ax), delta[1] * sign(ay)]
}

fn clamp_offset(v: i32) -> i32 {
    v.clamp(*limits::OFFSET.start(), *limits::OFFSET.end())
}

/// Where the overlay puts a frame of `footprint` on monitor `o`, which the
/// map draws as `screen`: the whole frame (to be drawn clipped to `screen`)
/// and the visible clock on the monitor. `None` if it is off the monitor.
fn clock_on(o: &OutputInfo, screen: Rect, config: &Config, footprint: Footprint) -> Option<(Rect, Rect)> {
    let offset = (config.position.offset[0], config.position.offset[1]);
    let p =
        placement::place_frame(config.position.anchor, offset, o.rect(), footprint.size, footprint.insets)?;
    // The monitor's own scale on the map, so that the clock lands exactly
    // inside the monitor as drawn (slightly inset from the desktop's box).
    let (sx, sy) = (screen.width() / o.width.max(1) as f32, screen.height() / o.height.max(1) as f32);
    let (fx, fy) = p.frame_origin();
    let (dx, dy) = (i64::from(fx) - i64::from(o.x), i64::from(fy) - i64::from(o.y));
    let origin = screen.min + vec2(dx as f32 * sx, dy as f32 * sy);
    let at = |x: u32, y: u32| origin + vec2(x as f32 * sx, y as f32 * sy);
    let ((w, h), [t, r, b, l]) = (footprint.size, footprint.insets);
    let frame = Rect::from_min_max(at(0, 0), at(w, h));
    let visible =
        Rect::from_min_max(at(l, t), at(w.saturating_sub(r), h.saturating_sub(b))).intersect(screen);
    Some((frame, if visible.is_positive() { visible } else { frame.intersect(screen) }))
}

impl HoraluxApp {
    pub(crate) fn page_position(&mut self, ui: &mut Ui, tokens: &Tokens) {
        let draft = self.session.draft().clone();
        let mut config = draft.clone();
        self.diagram(ui, tokens, &mut config);
        ui.add_space(space::L);
        widgets::section(ui, tokens, "Placement", "", |ui| self.placement_rows(ui, tokens, &mut config));
        if config != draft {
            self.set_draft(config);
        }
    }

    fn diagram(&mut self, ui: &mut Ui, tokens: &Tokens, config: &mut Config) {
        let fallback = [OutputInfo {
            name: "Screen".into(),
            description: "Your screen".into(),
            width: 1920,
            height: 1080,
            scale: 1.0,
            primary: true,
            ..OutputInfo::default()
        }];
        let outputs: &[OutputInfo] =
            if self.daemon.outputs.is_empty() { &fallback } else { &self.daemon.outputs };
        let targets = targets(&config.position.output, outputs);
        let height = (ui.available_height() * 0.42).clamp(200.0, 300.0);
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
        let where_now = format!(
            "{}, offset {} by {} pixels",
            anchor_label(config.position.anchor),
            config.position.offset[0],
            config.position.offset[1]
        );
        response.widget_info(|| {
            widgets::info_with_value(
                Role::Group,
                "Clock position on your monitors: drag it, or use the arrow keys",
                &where_now,
            )
        });
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, radius::STAGE, tokens.surface);
        painter.rect_stroke(rect, radius::STAGE, Stroke::new(1.0_f32, tokens.line), StrokeKind::Inside);

        // Fit the desktop's bounding box into the diagram.
        let x0 = outputs.iter().map(|o| o.x).min().unwrap_or(0);
        let y0 = outputs.iter().map(|o| o.y).min().unwrap_or(0);
        let x1 = outputs.iter().map(|o| o.x + o.width as i32).max().unwrap_or(1920);
        let y1 = outputs.iter().map(|o| o.y + o.height as i32).max().unwrap_or(1080);
        let area = rect.shrink2(vec2(32.0, 36.0));
        let k = (area.width() / (x1 - x0).max(1) as f32).min(area.height() / (y1 - y0).max(1) as f32);
        let desk = vec2((x1 - x0) as f32 * k, (y1 - y0) as f32 * k);
        let origin = area.center() - desk / 2.0;
        let to_screen = |x: i32, y: i32| origin + vec2((x - x0) as f32 * k, (y - y0) as f32 * k);

        // The clock as the overlay places it (the same engine): the visible
        // clock `offset` from the anchored edges, its shadow margins around
        // it, cut off at the monitor's edges. Before the first render, a
        // typical size without margins.
        let rendered =
            self.renders.main(config, jiff::Timestamp::now(), ui.ctx().pixels_per_point()).cloned();
        let footprint =
            rendered.as_ref().map_or(Footprint { size: (150, 56), insets: [0; 4] }, |r| r.footprint);
        let mut clocks = Vec::new();
        for (i, o) in outputs.iter().enumerate() {
            let r = Rect::from_min_max(
                to_screen(o.x, o.y),
                to_screen(o.x + o.width as i32, o.y + o.height as i32),
            )
            .shrink(3.0);
            let target = targets.contains(&i);
            let screen = ui.painter_at(r);
            stage::paint_backdrop(&screen, r, self.backdrop);
            if target {
                painter.rect_stroke(r, 4.0, Stroke::new(2.0_f32, tokens.accent_fg), StrokeKind::Outside);
            } else {
                // Monitors without the clock recede; no outline, so nothing
                // looks selected that is not.
                screen.rect_filled(r, 0.0, Color32::from_black_alpha(110));
            }
            let label = format!("{} · {}×{}", o.name, o.width, o.height);
            let label_pos = r.left_bottom() + vec2(8.0, -8.0);
            let galley = painter.layout_no_wrap(label, font::caption(), Color32::WHITE);
            let pill = Rect::from_min_size(
                label_pos - vec2(0.0, galley.size().y + 4.0),
                galley.size() + vec2(12.0, 4.0),
            );
            painter.rect_filled(pill, 8.0, Color32::from_black_alpha(120));
            painter.galley(pill.min + vec2(6.0, 2.0), galley, Color32::WHITE);
            if target && let Some(clock) = clock_on(o, r, config, footprint) {
                clocks.push((r, clock));
            }
        }
        let dragging = response.dragged();
        let hover = response.hover_pos();
        for (monitor, (frame, visible)) in &clocks {
            // A handle at least 44×24 around the visible clock (often only a
            // few pixels at this scale), kept inside its monitor.
            let size = (visible.size() + vec2(10.0, 8.0)).max(vec2(HANDLE.x, HANDLE.y));
            let mut handle = Rect::from_center_size(visible.center(), size);
            let shift_x =
                (monitor.left() - handle.left()).max(0.0) + (monitor.right() - handle.right()).min(0.0);
            let shift_y =
                (monitor.top() - handle.top()).max(0.0) + (monitor.bottom() - handle.bottom()).min(0.0);
            handle = handle.translate(vec2(shift_x, shift_y));
            let hot = dragging || hover.is_some_and(|p| handle.contains(p));
            painter.rect_filled(handle, 6.0, fade(tokens.accent, if hot { 0.55 } else { 0.32 }));
            painter.rect_stroke(handle, 6.0, Stroke::new(1.5_f32, tokens.accent), StrokeKind::Inside);
            let screen = ui.painter_at(*monitor);
            match &rendered {
                Some(r) => {
                    let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                    screen.image(r.texture.id(), *frame, uv, Color32::WHITE);
                }
                None => {
                    screen.rect_filled(*visible, 2.0, tokens.accent);
                }
            }
        }

        // Drag the clock (or anywhere on the diagram) to move it.
        if response.drag_started() {
            self.ui.position.drag = Some((config.position.offset, egui::Vec2::ZERO));
        }
        if let Some((start, acc)) = &mut self.ui.position.drag {
            *acc += response.drag_delta() / k.max(1e-3);
            let d = offset_delta(config.position.anchor, [acc.x.round() as i32, acc.y.round() as i32]);
            config.position.offset = [clamp_offset(start[0] + d[0]), clamp_offset(start[1] + d[1])];
        }
        if response.drag_stopped() {
            self.ui.position.drag = None;
        }
        if response.hovered() {
            ui.ctx().set_cursor_icon(if dragging {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            });
        }
        if response.clicked() {
            response.request_focus();
        }
        // Arrow keys nudge by 1 px, with Shift by 10 px.
        if response.has_focus() {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    response.id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        ..Default::default()
                    },
                );
            });
            let (dx, dy, shift) = ui.input(|i| {
                let n = |k: Key| i.num_presses(k) as i32;
                (
                    n(Key::ArrowRight) - n(Key::ArrowLeft),
                    n(Key::ArrowDown) - n(Key::ArrowUp),
                    i.modifiers.shift,
                )
            });
            if dx != 0 || dy != 0 {
                let step = if shift { 10 } else { 1 };
                let d = offset_delta(config.position.anchor, [dx * step, dy * step]);
                config.position.offset = [
                    clamp_offset(config.position.offset[0] + d[0]),
                    clamp_offset(config.position.offset[1] + d[1]),
                ];
            }
        }
        widgets::focus_ring(ui, &response, rect, f32::from(radius::STAGE), tokens);
        let hint = if self.daemon.outputs.is_empty() {
            "Drag the clock to move it. Monitors appear here when Horalux is running."
        } else {
            "Drag the clock to move it, or click here and use the arrow keys (Shift for 10 px)."
        };
        painter.text(
            rect.center_top() + vec2(0.0, 18.0),
            Align2::CENTER_CENTER,
            hint,
            font::caption(),
            tokens.text_dim,
        );
    }

    fn placement_rows(&mut self, ui: &mut Ui, tokens: &Tokens, config: &mut Config) {
        setting_row(
            ui,
            tokens,
            "Corner or edge",
            anchor_label(config.position.anchor),
            Some("position.anchor"),
            |ui| {
                pickers::anchor_picker(ui, tokens, &mut config.position.anchor);
            },
        );
        let (ax, ay) = config.position.anchor.align();
        let axis_help = |a: Axis, along: &str, plus: &str| match a {
            Axis::Center => format!("Shift from the centre, + moves {plus}"),
            _ => format!("Distance from the {along} edge"),
        };
        let x_edge = if ax == Axis::End { "right" } else { "left" };
        let y_edge = if ay == Axis::End { "bottom" } else { "top" };
        for (i, label, help) in [
            (0usize, "Horizontal offset", axis_help(ax, x_edge, "right")),
            (1usize, "Vertical offset", axis_help(ay, y_edge, "down")),
        ] {
            setting_row(ui, tokens, label, &help, Some("position.offset"), |ui| {
                let v = &mut config.position.offset[i];
                pickers::spin_field(ui, tokens, v, limits::OFFSET, " px", label);
            });
        }
        let outputs = self.daemon.outputs.clone();
        let label_of = |sel: &OutputSelector| -> String {
            match sel {
                OutputSelector::Auto => "Automatic".into(),
                OutputSelector::All => "All monitors".into(),
                OutputSelector::Primary => "Primary monitor".into(),
                OutputSelector::Name(n) => outputs
                    .iter()
                    .find(|o| &o.name == n)
                    .map_or_else(|| format!("{n} (not connected)"), output_label),
                // Counted from 0, as `horalux outputs` and the setting count.
                OutputSelector::Index(i) => format!("Monitor {i}"),
            }
        };
        let current = label_of(&config.position.output);
        let current_value = config.position.output.to_string();
        setting_row(
            ui,
            tokens,
            "Monitor",
            if cfg!(windows) {
                "Automatic is the primary monitor. Type a name such as DISPLAY2, or a number counted \
                 from 0, for a monitor that is not connected now"
            } else {
                "Automatic is the focused monitor on Wayland, the primary on X11. Type a connector name, \
                 or a number counted from 0, for a monitor that is not connected now"
            },
            Some("position.output"),
            |ui| {
                let width = ui.available_width().min(300.0);
                let chosen = pickers::search_picker(
                    ui,
                    tokens,
                    "output",
                    &current,
                    &current_value,
                    width,
                    &mut self.ui.position.output_query,
                    |q| {
                        let mut items: Vec<PickItem> =
                            [OutputSelector::Auto, OutputSelector::All, OutputSelector::Primary]
                                .iter()
                                .map(|s| PickItem {
                                    value: s.to_string(),
                                    label: label_of(s),
                                    detail: String::new(),
                                })
                                .collect();
                        for o in &outputs {
                            items.push(PickItem {
                                value: o.name.clone(),
                                label: output_label(o),
                                detail: o.name.clone(),
                            });
                        }
                        items.retain(|i| pickers::matches(q, &format!("{} {}", i.label, i.detail)));
                        items.extend(typed_output(q, &outputs));
                        items
                    },
                );
                if let Some(v) = chosen {
                    config.position.output = v.parse().unwrap_or_default();
                    self.ui.position.output_query.clear();
                }
            },
        );
        setting_row(
            ui,
            tokens,
            "Layer",
            "On top of every window, or on the desktop behind them like a widget",
            Some("position.layer"),
            |ui| {
                // The row lays out right to left, so the first segment is listed last.
                let opts = [(Layer::Desktop, "On the desktop"), (Layer::Above, "On top of windows")];
                widgets::segmented(ui, tokens, &opts, &mut config.position.layer);
            },
        );
        // Full-screen windows only matter when the clock is above windows:
        // on the desktop every window covers it anyway.
        if config.position.layer == Layer::Above {
            setting_row(
                ui,
                tokens,
                "Over full-screen windows",
                "Keep the clock above videos and games; off hides it under them",
                Some("position.over_fullscreen"),
                |ui| {
                    widgets::switch(ui, tokens, &mut config.position.over_fullscreen);
                },
            );
        }
        ui.add_space(space::XS);
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
            crate::paint::icon(ui.painter(), r, Icon::Info, tokens.text_dim);
            ui.label(
                RichText::new("The clock is always click-through: clicks reach whatever is below it.")
                    .font(font::caption())
                    .color(tokens.text_dim),
            );
        });
    }
}

/// "Top right", "Centre" ...
fn anchor_label(a: Anchor) -> &'static str {
    match a {
        Anchor::TopLeft => "Top left",
        Anchor::Top => "Top, centred",
        Anchor::TopRight => "Top right",
        Anchor::Left => "Left, centred",
        Anchor::Center => "Centre of the screen",
        Anchor::Right => "Right, centred",
        Anchor::BottomLeft => "Bottom left",
        Anchor::Bottom => "Bottom, centred",
        Anchor::BottomRight => "Bottom right",
    }
}

fn output_label(o: &OutputInfo) -> String {
    let what = if o.description.is_empty() { o.name.clone() } else { o.description.clone() };
    let primary = if o.primary { ", primary" } else { "" };
    format!("{what} ({}×{}{primary})", o.width, o.height)
}

/// A monitor typed into the search box: a connector name (one that is not
/// connected right now) or a number counted from 0. Names of connected
/// monitors and the three keywords are listed already.
fn typed_output(query: &str, outputs: &[OutputInfo]) -> Option<PickItem> {
    let typed = query.trim();
    let plausible = (1..=64).contains(&typed.len())
        && typed.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    if !plausible {
        return None;
    }
    match typed.parse::<OutputSelector>().ok()? {
        OutputSelector::Index(i) => Some(PickItem {
            value: i.to_string(),
            label: format!("Monitor {i}"),
            detail: "by number, from 0".into(),
        }),
        OutputSelector::Name(n) if !outputs.iter().any(|o| o.name == n) => Some(PickItem {
            value: n.clone(),
            label: format!("Use “{n}” as typed"),
            detail: "connector name".into(),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(name: &str, primary: bool) -> OutputInfo {
        OutputInfo { name: name.into(), width: 1920, height: 1080, primary, ..OutputInfo::default() }
    }

    #[test]
    fn selectors_pick_monitors() {
        let outs = [out("DP-1", false), out("HDMI-A-1", true)];
        assert_eq!(targets(&OutputSelector::Auto, &outs), vec![1]);
        assert_eq!(targets(&OutputSelector::All, &outs), vec![0, 1]);
        assert_eq!(targets(&OutputSelector::Name("DP-1".into()), &outs), vec![0]);
        assert_eq!(targets(&OutputSelector::Index(5), &outs), Vec::<usize>::new());
        assert!(targets(&OutputSelector::All, &[]).is_empty());
    }

    #[test]
    fn the_map_places_the_visible_clock_like_the_overlay() {
        // 1920×1080 drawn at a tenth; a 300×100 frame with 20 px shadow margins.
        let o = out("DP-1", true);
        let screen = Rect::from_min_size(egui::pos2(10.0, 10.0), vec2(192.0, 108.0));
        let shadowed = Footprint { size: (300, 100), insets: [20; 4] };
        let mut config = Config::default();
        config.position.anchor = Anchor::BottomLeft;
        config.position.offset = [0, 0];
        // At offset 0 the visible clock is flush with the corner and the
        // shadow sticks out (cut off by the clip).
        let (frame, visible) = clock_on(&o, screen, &config, shadowed).unwrap();
        assert!((frame.min.x - 8.0).abs() < 1e-3 && (frame.max.y - 120.0).abs() < 1e-3, "{frame:?}");
        assert!((visible.min.x - 10.0).abs() < 1e-3 && (visible.max.y - 118.0).abs() < 1e-3, "{visible:?}");
        assert!((visible.width() - 26.0).abs() < 1e-3 && (visible.height() - 6.0).abs() < 1e-3);
        // An offset of 24 is measured to the visible clock, not the frame.
        config.position.offset = [24, 24];
        let (_, visible) = clock_on(&o, screen, &config, shadowed).unwrap();
        assert!((visible.min.x - 12.4).abs() < 1e-3 && (visible.max.y - 115.6).abs() < 1e-3, "{visible:?}");
        // Pushed entirely off the monitor: nothing to draw.
        config.position.offset = [-2000, 0];
        assert!(clock_on(&o, screen, &config, shadowed).is_none());
    }

    #[test]
    fn dragging_moves_inwards_from_anchored_edges() {
        assert_eq!(offset_delta(Anchor::TopLeft, [5, 5]), [5, 5]);
        assert_eq!(offset_delta(Anchor::BottomRight, [5, 5]), [-5, -5]);
        assert_eq!(offset_delta(Anchor::Top, [5, -3]), [5, -3]);
        assert_eq!(offset_delta(Anchor::Right, [5, 2]), [-5, 2]);
    }

    #[test]
    fn monitors_can_be_typed() {
        let connected = [OutputInfo { name: "DP-1".into(), ..OutputInfo::default() }];
        let by_number = typed_output(" 1 ", &connected).unwrap();
        assert_eq!((by_number.value.as_str(), by_number.label.as_str()), ("1", "Monitor 1"));
        let unplugged = typed_output("HDMI-A-2", &connected).unwrap();
        assert_eq!(unplugged.value, "HDMI-A-2");
        assert!(typed_output("DP-1", &connected).is_none(), "already listed");
        for listed in ["auto", "all", "primary", ""] {
            assert!(typed_output(listed, &connected).is_none(), "{listed:?}");
        }
        assert!(typed_output("a b", &connected).is_none());
        assert!(typed_output(&"x".repeat(65), &connected).is_none());
    }
}
