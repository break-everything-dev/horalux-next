//! Page structure: sections, cards, setting rows, and the frame of picture
//! cards in the galleries.

use eframe::egui::{
    self, Align, CornerRadius, Frame, Layout, Margin, Rect, RichText, Role, Sense, Stroke, StrokeKind, Ui,
    pos2, vec2,
};

use super::with_row_name;
use crate::paint::{self, Icon};
use crate::theme::{Tokens, fade, font, radius, space};

/// Frame a picture card (face and style galleries): rounds the picture's
/// top corners into the card, paints the caption strip, and marks the
/// selected card with a 2 px accent ring and a check badge. The caption stays
/// neutral so its text keeps full contrast.
pub fn card_frame(
    ui: &Ui,
    tokens: &Tokens,
    rect: Rect,
    picture: Rect,
    caption: Rect,
    selected: bool,
    hovered: bool,
) {
    let p = ui.painter();
    let r = radius::TILE;
    let fill = if hovered { tokens.hover() } else { tokens.raised };
    p.rect_filled(caption, CornerRadius { nw: 0, ne: 0, sw: r, se: r }, fill);
    // Cover the picture's square top corners with the colour of the section
    // card the gallery sits in.
    let behind = tokens.surface;
    let rr = f32::from(r);
    for (corner, sx) in [(picture.left_top(), 1.0), (picture.right_top(), -1.0)] {
        let center = corner + vec2(sx * rr, rr);
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(corner, behind);
        for i in 0..=10 {
            let t = i as f32 / 10.0 * std::f32::consts::FRAC_PI_2;
            mesh.colored_vertex(center + vec2(-sx * t.cos(), -t.sin()) * rr, behind);
        }
        for i in 1..11u32 {
            mesh.add_triangle(0, i, i + 1);
        }
        p.add(egui::Shape::mesh(mesh));
    }
    let stroke = if selected {
        Stroke::new(2.0_f32, tokens.accent_fg)
    } else if hovered {
        Stroke::new(1.0_f32, fade(tokens.text, 0.35))
    } else {
        Stroke::new(1.0_f32, tokens.line)
    };
    p.rect_stroke(rect, rr, stroke, StrokeKind::Inside);
    if selected {
        let c = pos2(rect.right() - 16.0, rect.top() + 16.0);
        p.circle_filled(c, 10.5, tokens.accent);
        p.circle_stroke(c, 10.5, Stroke::new(1.5_f32, tokens.on_accent));
        paint::icon(p, Rect::from_center_size(c, vec2(12.0, 12.0)), Icon::Check, tokens.on_accent);
    }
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
    ui.label(RichText::new(title).font(font::section()).color(tokens.text));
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
