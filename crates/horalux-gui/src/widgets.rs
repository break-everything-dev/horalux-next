//! Horalux widgets: navigation items, buttons, chips, switches, sliders,
//! segmented controls, cards and setting rows. Adapted from Sonolux (MIT,
//! same owner).
//!
//! All of them are focusable with Tab, activate with Enter/Space (egui's
//! `clicked()` covers keyboard activation) and draw a visible focus ring.
//!
//! Every interactive widget has an accessible name for screen readers
//! (AccessKit, AT-SPI on Linux). A control inside a [`setting_row`] that has
//! no name of its own is named after the row's label (see [`a11y_name`]).

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Frame, Key, Layout, Margin, Rect, Response, RichText, Role,
    Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2,
};

use crate::paint::{self, Icon};
use crate::theme::{Tokens, fade, font, lerp_color, radius, space};

fn row_name_id() -> egui::Id {
    egui::Id::unique("horalux-setting-row-name")
}

/// The accessible name of a control: `own` when not empty, else the label of
/// the setting row the control is in.
pub fn a11y_name(ui: &Ui, own: &str) -> String {
    if own.is_empty() {
        ui.data(|d| d.get_temp::<String>(row_name_id())).unwrap_or_default()
    } else {
        own.to_owned()
    }
}

/// Accessibility info: a `role` named `name` whose current value reads `value`.
pub fn info_with_value(role: Role, name: &str, value: &str) -> WidgetInfo {
    let mut info = WidgetInfo::labeled(role, true, name);
    info.current_text_value = Some(value.to_owned());
    info
}

/// Run `f` with `label` as the accessible name of unnamed controls in it.
fn with_row_name<R>(ui: &mut Ui, label: &str, f: impl FnOnce(&mut Ui) -> R) -> R {
    let previous = ui.data(|d| d.get_temp::<String>(row_name_id()));
    ui.data_mut(|d| d.insert_temp(row_name_id(), label.to_owned()));
    let r = f(ui);
    ui.data_mut(|d| match previous {
        Some(p) => {
            d.insert_temp(row_name_id(), p);
        }
        None => d.remove::<String>(row_name_id()),
    });
    r
}

/// Draw a focus ring around `rect` if `response` has keyboard focus.
pub fn focus_ring(ui: &Ui, response: &Response, rect: Rect, corner: f32, tokens: &Tokens) {
    if response.has_focus() {
        let painter = ui.painter();
        painter.rect_stroke(
            rect.expand(2.0),
            corner + 2.0,
            Stroke::new(2.0_f32, tokens.bg),
            StrokeKind::Outside,
        );
        painter.rect_stroke(
            rect.expand(4.0),
            corner + 4.0,
            Stroke::new(2.0_f32, tokens.accent_fg),
            StrokeKind::Outside,
        );
    }
}

/// The size of `text` in `font`.
pub fn text_size(ui: &Ui, text: &str, font: egui::FontId) -> Vec2 {
    ui.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), font, Color32::WHITE).size())
}

/// An entry in the sidebar.
pub fn nav_item(
    ui: &mut Ui,
    tokens: &Tokens,
    icon: Icon,
    label: &str,
    selected: bool,
    compact: bool,
) -> Response {
    let size = vec2(ui.available_width(), 38.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Tab, true, selected, label));
    let painter = ui.painter();
    let hovered = response.hovered();
    let corner = f32::from(radius::CONTROL + 1);
    if selected {
        painter.rect_filled(rect, corner, tokens.accent_soft());
        let bar = Rect::from_center_size(pos2(rect.left() + 1.5, rect.center().y), vec2(3.0, 16.0));
        painter.rect_filled(bar, 1.5, tokens.accent);
    } else if hovered {
        painter.rect_filled(rect, corner, fade(tokens.raised, 0.7));
    }
    let fg = if selected || hovered { tokens.text } else { tokens.text_dim };
    let icon_rect = if compact {
        Rect::from_center_size(rect.center(), vec2(20.0, 20.0))
    } else {
        Rect::from_center_size(pos2(rect.left() + 24.0, rect.center().y), vec2(19.0, 19.0))
    };
    paint::icon(painter, icon_rect, icon, if selected { tokens.accent_fg } else { fg });
    if !compact {
        painter.text(
            pos2(rect.left() + 44.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            if selected { font::label() } else { font::body() },
            fg,
        );
    }
    focus_ring(ui, &response, rect, corner, tokens);
    if compact { response.on_hover_text(label) } else { response }
}

/// Button flavours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The one main action: filled with the accent.
    Primary,
    /// Everything else.
    Secondary,
    /// Text-only, for low-emphasis actions.
    Quiet,
}

/// A button with an optional icon.
pub fn button(ui: &mut Ui, tokens: &Tokens, kind: Kind, icon: Option<Icon>, text: &str) -> Response {
    button_enabled(ui, tokens, kind, icon, text, true)
}

/// A button that can be disabled.
pub fn button_enabled(
    ui: &mut Ui,
    tokens: &Tokens,
    kind: Kind,
    icon: Option<Icon>,
    text: &str,
    enabled: bool,
) -> Response {
    let label_size = text_size(ui, text, font::label());
    let icon_w = if icon.is_some() { 16.0 + space::S } else { 0.0 };
    let pad = if kind == Kind::Quiet { 10.0 } else { 16.0 };
    let size = vec2(label_size.x + icon_w + pad * 2.0, 34.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, text));
    let painter = ui.painter();
    let hovered = enabled && response.hovered();
    let pressed = enabled && response.is_pointer_button_down_on();
    let r = f32::from(radius::CONTROL);
    let fg = match kind {
        Kind::Primary => tokens.on_accent,
        Kind::Secondary => tokens.text,
        Kind::Quiet if hovered => tokens.text,
        Kind::Quiet => tokens.text_dim,
    };
    match kind {
        Kind::Primary => {
            let fill = if !enabled {
                fade(tokens.accent, 0.35)
            } else if pressed {
                lerp_color(tokens.accent, Color32::BLACK, 0.12)
            } else if hovered {
                lerp_color(tokens.accent, Color32::WHITE, 0.10)
            } else {
                tokens.accent
            };
            painter.rect_filled(rect, r, fill);
        }
        Kind::Secondary => {
            let fill = if pressed {
                lerp_color(tokens.raised, tokens.text, 0.12)
            } else if hovered {
                tokens.hover()
            } else {
                tokens.raised
            };
            painter.rect_filled(rect, r, fill);
            painter.rect_stroke(rect, r, Stroke::new(1.0_f32, tokens.line), StrokeKind::Inside);
        }
        Kind::Quiet => {
            if hovered {
                painter.rect_filled(rect, r, fade(tokens.raised, 0.8));
            }
        }
    }
    let fg = if enabled { fg } else { fade(fg, if kind == Kind::Primary { 0.7 } else { 0.4 }) };
    let mut x = rect.left() + pad;
    if let Some(icon) = icon {
        paint::icon(painter, Rect::from_min_size(pos2(x, rect.center().y - 8.0), vec2(16.0, 16.0)), icon, fg);
        x += icon_w;
    }
    painter.text(pos2(x, rect.center().y), Align2::LEFT_CENTER, text, font::label(), fg);
    focus_ring(ui, &response, rect, r, tokens);
    response
}

/// A small, flat icon button (for rows and overlays).
pub fn small_icon_button(ui: &mut Ui, tokens: &Tokens, icon: Icon, tooltip: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, tooltip));
    let hovered = response.hovered();
    if hovered {
        ui.painter().rect_filled(rect, radius::CONTROL, tokens.raised);
    }
    let fg = if hovered { tokens.text } else { tokens.text_dim };
    paint::icon(ui.painter(), Rect::from_center_size(rect.center(), Vec2::splat(17.0)), icon, fg);
    focus_ring(ui, &response, rect, f32::from(radius::CONTROL), tokens);
    response.on_hover_text(tooltip)
}

/// A selectable chip (filters, presets such as "5 min").
pub fn chip(ui: &mut Ui, tokens: &Tokens, text: &str, selected: bool) -> Response {
    let label = text_size(ui, text, font::label_small());
    let size = vec2((label.x + 26.0).max(44.0), 30.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, selected, text));
    let painter = ui.painter();
    let r = rect.height() / 2.0;
    let hovered = response.hovered();
    let (fill, fg, stroke) = if selected {
        (tokens.accent_soft(), tokens.text, Stroke::new(1.0_f32, fade(tokens.accent_fg, 0.85)))
    } else if hovered {
        (tokens.raised, tokens.text, Stroke::new(1.0_f32, tokens.line))
    } else {
        (Color32::TRANSPARENT, tokens.text_dim, Stroke::new(1.0_f32, tokens.line))
    };
    painter.rect_filled(rect, r, fill);
    painter.rect_stroke(rect, r, stroke, StrokeKind::Inside);
    painter.text(rect.center(), Align2::CENTER_CENTER, text, font::label_small(), fg);
    focus_ring(ui, &response, rect, r, tokens);
    response
}

/// An on/off switch.
pub fn switch(ui: &mut Ui, tokens: &Tokens, on: &mut bool) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(42.0, 24.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let name = a11y_name(ui, "");
    response.widget_info(|| WidgetInfo::selected(Role::Switch, true, *on, &name));
    let t = ui.ctx().animate_bool_responsive(response.id, *on);
    let painter = ui.painter();
    let r = rect.height() / 2.0;
    painter.rect_filled(rect, r, lerp_color(tokens.raised, tokens.accent, t));
    painter.rect_stroke(rect, r, Stroke::new(1.0_f32, fade(tokens.line, 1.0 - t)), StrokeKind::Inside);
    let x = egui::lerp(rect.left() + r..=rect.right() - r, t);
    let knob = pos2(x, rect.center().y);
    painter.circle_filled(knob + vec2(0.0, 1.0), r - 3.0, Color32::from_black_alpha(45));
    let knob_color = if t > 0.5 {
        tokens.on_accent
    } else if tokens.dark {
        tokens.text_dim
    } else {
        Color32::WHITE
    };
    painter.circle_filled(knob, r - 3.5, knob_color);
    if !tokens.dark && t <= 0.5 {
        painter.circle_stroke(knob, r - 3.5, Stroke::new(1.0_f32, tokens.line));
    }
    focus_ring(ui, &response, rect, r, tokens);
    response
}

/// A slider with an accent fill. Arrow keys adjust it when focused. With
/// `log`, the track is logarithmic (for scales).
pub fn slider(
    ui: &mut Ui,
    tokens: &Tokens,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    width: f32,
    log: bool,
) -> Response {
    let (lo, hi) = (*range.start(), *range.end());
    let (rect, mut response) = ui.allocate_exact_size(vec2(width, 28.0), Sense::click_and_drag());
    let name = a11y_name(ui, "");
    let track = Rect::from_center_size(rect.center(), vec2(rect.width() - 16.0, 5.0));
    let to_t = |v: f32| {
        if log && lo > 0.0 { (v / lo).ln() / (hi / lo).ln() } else { (v - lo) / (hi - lo) }.clamp(0.0, 1.0)
    };
    let from_t = |t: f32| if log && lo > 0.0 { lo * (hi / lo).powf(t) } else { lo + t * (hi - lo) };
    let snap = |v: f32| {
        let v = if step > 0.0 { (v / step).round() * step } else { v };
        v.clamp(lo, hi)
    };
    let before = *value;
    if let Some(pos) = response.interact_pointer_pos() {
        let t = ((pos.x - track.left()) / track.width()).clamp(0.0, 1.0);
        *value = snap(from_t(t));
    }
    if response.has_focus() {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                response.id,
                egui::EventFilter { horizontal_arrows: true, vertical_arrows: false, ..Default::default() },
            );
        });
        let nudge = if step > 0.0 { step } else { (hi - lo) / 100.0 };
        let (left, right) = ui.input(|i| {
            (
                i.num_presses(Key::ArrowLeft) + i.num_presses(Key::ArrowDown),
                i.num_presses(Key::ArrowRight) + i.num_presses(Key::ArrowUp),
            )
        });
        let delta = (right as f32 - left as f32) * nudge;
        if delta != 0.0 {
            *value = snap(*value + delta);
        }
    }
    if *value != before {
        response.mark_changed();
    }
    let now = f64::from(*value);
    response.widget_info(|| WidgetInfo::slider(true, now, &name));
    let t = if hi > lo { to_t(*value) } else { 0.0 };
    let painter = ui.painter();
    painter.rect_filled(track, 2.5, tokens.raised);
    let fill = Rect::from_min_max(track.left_top(), pos2(track.left() + track.width() * t, track.bottom()));
    if fill.width() > 0.5 {
        painter.rect_filled(fill, 2.5, tokens.accent);
    }
    let knob = pos2(fill.right(), track.center().y);
    let active = response.hovered() || response.dragged() || response.has_focus();
    painter.circle_filled(knob + vec2(0.0, 1.0), 9.0, Color32::from_black_alpha(50));
    painter.circle_filled(knob, if active { 9.0 } else { 8.0 }, Color32::WHITE);
    painter.circle_stroke(knob, 8.5, Stroke::new(1.0_f32, fade(tokens.line, 0.8)));
    painter.circle_filled(knob, 3.0, tokens.accent);
    if response.has_focus() {
        painter.circle_stroke(knob, 12.0, Stroke::new(2.0_f32, tokens.accent_fg));
    }
    response
}

/// A slider with its value printed to the right.
pub fn slider_row(
    ui: &mut Ui,
    tokens: &Tokens,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    log: bool,
    format: impl Fn(f32) -> String,
) -> Response {
    let text = format(*value);
    let value_w = 52.0;
    let width = (ui.available_width() - value_w - space::S).max(80.0);
    let mut response = None;
    // An explicit left-to-right row, so the value sits right of the slider
    // even inside a right-to-left parent.
    let row = vec2(ui.available_width(), 28.0);
    ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
        response = Some(slider(ui, tokens, value, range, step, width, log));
        ui.add_sized(
            vec2(value_w, 28.0),
            egui::Label::new(RichText::new(text).font(font::label_small()).color(tokens.text_dim)),
        );
    });
    response.unwrap_or_else(|| ui.label(""))
}

/// A card container.
pub fn card(tokens: &Tokens) -> Frame {
    Frame::new()
        .fill(tokens.surface)
        .stroke(Stroke::new(1.0_f32, tokens.line))
        .corner_radius(CornerRadius::same(radius::CARD))
        .inner_margin(Margin::symmetric(20, 16))
}

/// A titled group inside a page: title, optional help, then a card.
pub fn section<R>(
    ui: &mut Ui,
    tokens: &Tokens,
    title: &str,
    help: &str,
    content: impl FnOnce(&mut Ui) -> R,
) -> R {
    ui.label(RichText::new(title).font(font::title()).color(tokens.text));
    if !help.is_empty() {
        ui.add(egui::Label::new(RichText::new(help).font(font::caption()).color(tokens.text_dim)).wrap());
    }
    ui.add_space(2.0);
    let inner = card(tokens)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            content(ui)
        })
        .inner;
    ui.add_space(space::XL);
    inner
}

/// A hairline between rows inside a card.
pub fn divider(ui: &mut Ui, tokens: &Tokens) {
    ui.add_space(2.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, tokens.line);
    ui.add_space(space::S + 2.0);
}

/// One setting: label and help on the left, the control on the right, both
/// centred vertically on the row. `key` is a dotted config key whose
/// documentation becomes the label's tooltip.
pub fn setting_row<R>(
    ui: &mut Ui,
    tokens: &Tokens,
    label: &str,
    help: &str,
    key: Option<&str>,
    control: impl FnOnce(&mut Ui) -> R,
) -> R {
    let row_w = ui.available_width();
    let control_w = (row_w * 0.58).clamp(200.0, 460.0);
    let text_w = (row_w - control_w - space::L).max(120.0);
    let label_g = ui.painter().layout(label.to_owned(), font::label(), tokens.text, text_w);
    let help_g = (!help.is_empty())
        .then(|| ui.painter().layout(help.to_owned(), font::caption(), tokens.text_dim, text_w));
    let text_h = label_g.size().y + help_g.as_ref().map_or(0.0, |g| g.size().y + 2.0);
    let top_left = ui.cursor().min;
    let base_h = (text_h + 8.0).max(40.0);
    let area = Rect::from_min_size(pos2(top_left.x + row_w - control_w, top_left.y), vec2(control_w, base_h));
    let mut child =
        ui.new_child(egui::UiBuilder::new().max_rect(area).layout(Layout::right_to_left(Align::Center)));
    let inner = with_row_name(&mut child, label, control);
    let h = base_h.max(child.min_rect().height());
    let y = top_left.y + (h - text_h) / 2.0;
    let label_rect = Rect::from_min_size(pos2(top_left.x, y), label_g.size());
    let help_pos = pos2(top_left.x, label_rect.bottom() + 2.0);
    ui.painter().galley(label_rect.min, label_g, tokens.text);
    if let Some(g) = help_g {
        ui.painter().galley(help_pos, g, tokens.text_dim);
    }
    if let Some(doc) = key.and_then(horalux_core::config::keys::find) {
        let id = ui.scope_id().with(("setting", label));
        ui.interact(label_rect, id, Sense::hover())
            .on_hover_text(format!("{}\n\n{} = {}", doc.doc, doc.key, doc.values));
    }
    let row = Rect::from_min_size(top_left, vec2(row_w, h)).union(child.min_rect());
    // Rows are spaced by the item spacing alone, so a card's last row
    // leaves no extra gap above the card's padding.
    ui.advance_cursor_after_rect(row);
    inner
}

/// A setting whose control is too wide for the right-hand column (a row of
/// chips): label and help, then the control below, left-aligned.
pub fn setting_stack<R>(
    ui: &mut Ui,
    tokens: &Tokens,
    label: &str,
    help: &str,
    key: Option<&str>,
    control: impl FnOnce(&mut Ui) -> R,
) -> R {
    ui.add_space(4.0);
    let r = ui.label(RichText::new(label).font(font::label()).color(tokens.text));
    if let Some(doc) = key.and_then(horalux_core::config::keys::find) {
        r.on_hover_text(format!("{}\n\n{} = {}", doc.doc, doc.key, doc.values));
    }
    if !help.is_empty() {
        ui.add_space(-6.0);
        ui.add(egui::Label::new(RichText::new(help).font(font::caption()).color(tokens.text_dim)).wrap());
    }
    ui.add_space(2.0);
    let builder = egui::UiBuilder::new().accessibility_role(Role::RadioGroup).accessibility_label(label);
    let inner = ui
        .scope_builder(builder, |ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            with_row_name(ui, label, |ui| ui.horizontal_wrapped(control).inner)
        })
        .inner;
    ui.add_space(6.0);
    inner
}

/// A row of segment buttons; returns true when the value changed.
pub fn segmented<T: PartialEq + Copy>(
    ui: &mut Ui,
    tokens: &Tokens,
    options: &[(T, &str)],
    value: &mut T,
) -> bool {
    segmented_enabled(ui, tokens, options, value, true)
}

/// [`segmented`] that can be disabled.
pub fn segmented_enabled<T: PartialEq + Copy>(
    ui: &mut Ui,
    tokens: &Tokens,
    options: &[(T, &str)],
    value: &mut T,
    enabled: bool,
) -> bool {
    let mut changed = false;
    let name = a11y_name(ui, "");
    Frame::new()
        .fill(tokens.raised)
        .corner_radius(CornerRadius::same(radius::CONTROL + 1))
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let group = egui::UiBuilder::new().accessibility_role(Role::RadioGroup).accessibility_label(name);
            ui.scope_builder(group, |ui| {
                ui.horizontal(|ui| {
                    for (option, label) in options {
                        let selected = *value == *option;
                        let size = text_size(ui, label, font::label_small()) + vec2(22.0, 0.0);
                        let sense = if enabled { Sense::click() } else { Sense::hover() };
                        let (rect, response) = ui.allocate_exact_size(vec2(size.x.max(40.0), 26.0), sense);
                        response.widget_info(|| {
                            WidgetInfo::selected(Role::RadioButton, enabled, selected, *label)
                        });
                        let r = f32::from(radius::CONTROL - 1);
                        if selected {
                            let fill = if tokens.dark { tokens.hover() } else { tokens.surface };
                            ui.painter().rect_filled(rect, r, fill);
                            ui.painter().rect_stroke(
                                rect,
                                r,
                                Stroke::new(
                                    1.0_f32,
                                    if tokens.dark { fade(tokens.text, 0.08) } else { tokens.line },
                                ),
                                StrokeKind::Inside,
                            );
                        } else if enabled && response.hovered() {
                            ui.painter().rect_filled(rect, r, fade(tokens.hover(), 0.6));
                        }
                        let fg = if selected || (enabled && response.hovered()) {
                            tokens.text
                        } else {
                            tokens.text_dim
                        };
                        let fg = if enabled { fg } else { fade(fg, 0.45) };
                        ui.painter().text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            *label,
                            font::label_small(),
                            fg,
                        );
                        focus_ring(ui, &response, rect, r, tokens);
                        if enabled && response.clicked() && !selected {
                            *value = *option;
                            changed = true;
                        }
                    }
                })
            });
        });
    changed
}

/// A search field with a magnifier and a clear button.
pub fn search_field(ui: &mut Ui, tokens: &Tokens, text: &mut String, hint: &str, width: f32) -> Response {
    Frame::new()
        .fill(tokens.raised)
        .corner_radius(CornerRadius::same(radius::CONTROL))
        .inner_margin(Margin { left: 10, right: 4, top: 0, bottom: 0 })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let (r, _) = ui.allocate_exact_size(vec2(16.0, 30.0), Sense::hover());
                paint::icon(
                    ui.painter(),
                    Rect::from_center_size(r.center(), vec2(15.0, 15.0)),
                    Icon::Search,
                    tokens.text_dim,
                );
                let edit = egui::TextEdit::singleline(text)
                    .hint_text(hint)
                    .frame(Frame::NONE)
                    .desired_width(width)
                    .margin(Margin::symmetric(4, 6))
                    .font(font::body());
                let response = ui.add(edit).accessible_name(hint);
                if response.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                    text.clear();
                }
                if text.is_empty() {
                    ui.add_space(30.0);
                } else if small_icon_button(ui, tokens, Icon::Close, "Clear").clicked() {
                    text.clear();
                }
                response
            })
            .inner
        })
        .inner
}

/// Dim caption text.
pub fn caption(ui: &mut Ui, tokens: &Tokens, text: impl Into<String>) -> Response {
    ui.add(egui::Label::new(RichText::new(text.into()).font(font::caption()).color(tokens.text_dim)).wrap())
}
