//! Compound controls: a searchable drop-down list (time zones, languages,
//! fonts), the 3×3 anchor picker and the colour row.

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Frame, Id, Key, Layout, Margin, PopupCloseBehavior, Rect,
    Response, RichText, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2,
};
use horalux_core::placement::Anchor;

use crate::paint::{self, Icon};
use crate::theme::{Tokens, fade, font, radius, space};
use crate::widgets;

/// One entry of a [`search_picker`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickItem {
    /// The value it selects.
    pub value: String,
    /// What the row says.
    pub label: String,
    /// Dim text on the right of the row.
    pub detail: String,
}

/// A button that looks like a combo box.
pub fn combo_button(ui: &mut Ui, tokens: &Tokens, text: &str, width: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 32.0), Sense::click());
    // Named after its setting row ("Time zone"), reading out the current choice.
    let row = widgets::a11y_name(ui, "");
    let name = if row.is_empty() { text.to_owned() } else { row };
    response.widget_info(|| widgets::info_with_value(Role::ComboBox, &name, text));
    let painter = ui.painter();
    let fill = if response.hovered() { tokens.hover() } else { tokens.raised };
    let r = f32::from(radius::CONTROL);
    painter.rect_filled(rect, r, fill);
    painter.rect_stroke(rect, r, Stroke::new(1.0_f32, tokens.line), StrokeKind::Inside);
    let clip = Rect::from_min_max(rect.min, pos2(rect.right() - 28.0, rect.bottom()));
    painter.with_clip_rect(clip).text(
        pos2(rect.left() + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        font::body(),
        tokens.text,
    );
    paint::icon(
        painter,
        Rect::from_center_size(pos2(rect.right() - 15.0, rect.center().y), vec2(14.0, 14.0)),
        Icon::ChevronDown,
        tokens.text_dim,
    );
    widgets::focus_ring(ui, &response, rect, r, tokens);
    response
}

/// A drop-down attached to `button`: right-aligned with it, below it or
/// above it, whichever side has more room, with a gap of 4 pt. Returns the
/// popup and the height its list may take on that side (at most `wanted`);
/// `chrome` is the height of everything in the popup besides the list. The
/// side depends only on where the button is, so the popup never jumps while
/// its list is filtered.
pub fn dropdown(
    button: &Response,
    id: Id,
    width: f32,
    chrome: f32,
    wanted: f32,
) -> (egui::Popup<'static>, f32) {
    let screen = button.ctx.content_rect();
    let below = screen.bottom() - button.rect.bottom() - 12.0;
    let above = button.rect.top() - screen.top() - 12.0;
    let under = below >= wanted + chrome || below >= above;
    let room = if under { below } else { above };
    let list = (room - chrome).clamp(90.0, wanted);
    let align = if under { egui::RectAlign::BOTTOM_END } else { egui::RectAlign::TOP_END };
    let popup = egui::Popup::from_toggle_button_response(button)
        .id(id)
        .align(align)
        .align_alternatives(&[])
        .gap(4.0)
        .width(width)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    (popup, list)
}

/// Run popup content so that scroll requests from inside it (a text field
/// keeping its cursor in view) stay inside the popup instead of scrolling
/// the page underneath.
pub fn contained<R>(ui: &mut Ui, id: &str, content: impl FnOnce(&mut Ui) -> R) -> R {
    egui::ScrollArea::neither().id_salt(("contained", id)).show(ui, content).inner
}

/// A drop-down with a search field. `items` is called with the query while
/// the list is open. Returns the chosen value.
#[allow(clippy::too_many_arguments)]
pub fn search_picker(
    ui: &mut Ui,
    tokens: &Tokens,
    id: &str,
    current: &str,
    selected_value: &str,
    width: f32,
    query: &mut String,
    items: impl FnOnce(&str) -> Vec<PickItem>,
) -> Option<String> {
    let button = combo_button(ui, tokens, current, width);
    let mut chosen = None;
    let popup_id = Id::unique(("picker", id));
    let opened_now = button.clicked() && !egui::Popup::is_id_open(ui.ctx(), popup_id);
    let (popup, list_h) = dropdown(&button, popup_id, width.max(320.0), 64.0, 300.0);
    popup.frame(popup_frame(tokens)).show(|ui| {
        contained(ui, id, |ui| {
            let search = widgets::search_field(ui, tokens, query, "Search", width.max(320.0) - 80.0);
            // Keep the keyboard in the search field until something else takes it.
            if opened_now || ui.memory(|m| m.focused().is_none()) {
                search.request_focus();
            }
            ui.add_space(space::XS);
            let list = items(query);
            let enter = search.has_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if enter && let Some(first) = list.first() {
                chosen = Some(first.value.clone());
            }
            if list.is_empty() {
                widgets::caption(ui, tokens, "Nothing matches.");
            }
            // A constant height: the popup keeps its size and place while the
            // list is filtered.
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .max_height(list_h)
                .min_scrolled_height(list_h)
                .show(ui, |ui| {
                    for item in &list {
                        let selected = item.value == selected_value;
                        if pick_row(ui, tokens, item, selected, opened_now && selected).clicked() {
                            chosen = Some(item.value.clone());
                        }
                    }
                });
            if chosen.is_some() {
                ui.close();
            }
        });
    });
    chosen
}

fn pick_row(ui: &mut Ui, tokens: &Tokens, item: &PickItem, selected: bool, reveal: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    let name =
        if item.detail.is_empty() { item.label.clone() } else { format!("{}, {}", item.label, item.detail) };
    response.widget_info(|| WidgetInfo::selected(Role::ListBoxOption, true, selected, &name));
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, radius::CONTROL, tokens.accent_soft());
        painter.rect_stroke(rect, radius::CONTROL, tokens.selected_stroke(), StrokeKind::Inside);
    } else if response.hovered() || response.has_focus() {
        painter.rect_filled(rect, radius::CONTROL, tokens.raised);
    }
    painter.text(
        pos2(rect.left() + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        &item.label,
        font::body(),
        tokens.text,
    );
    painter.text(
        pos2(rect.right() - 10.0, rect.center().y),
        Align2::RIGHT_CENTER,
        &item.detail,
        font::caption(),
        tokens.text_dim,
    );
    if reveal {
        response.scroll_to_me(Some(Align::Center));
    }
    response
}

/// The frame of drop-downs.
pub fn popup_frame(tokens: &Tokens) -> Frame {
    // Raised above the page: a lighter fill and edge in the dark theme (a
    // shadow alone is invisible on a dark page), a soft wide shadow in both.
    let (fill, edge) = if tokens.dark {
        (crate::theme::lerp_color(tokens.surface, tokens.text, 0.04), fade(tokens.text, 0.16))
    } else {
        (tokens.surface, tokens.line)
    };
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, edge))
        .corner_radius(CornerRadius::same(radius::CARD))
        .inner_margin(Margin::same(8))
        .shadow(egui::Shadow {
            offset: [0, 10],
            blur: 32,
            spread: 2,
            color: Color32::from_black_alpha(if tokens.dark { 170 } else { 60 }),
        })
}

/// Whether every word of `query` occurs in `haystack` (case-insensitive).
pub fn matches(query: &str, haystack: &str) -> bool {
    let hay = haystack.to_lowercase();
    query.split_whitespace().all(|w| hay.contains(&w.to_lowercase()))
}

/// The 3×3 anchor picker: a tiny screen with nine targets. Arrow keys move
/// the selection while it has focus. Returns true when the anchor changed.
pub fn anchor_picker(ui: &mut Ui, tokens: &Tokens, anchor: &mut Anchor) -> bool {
    let size = vec2(132.0, 88.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let name = widgets::a11y_name(ui, "Corner or edge");
    let value = anchor.as_str().replace('-', " ");
    response.widget_info(|| widgets::info_with_value(Role::RadioGroup, &name, &value));
    let painter = ui.painter();
    painter.rect_filled(rect, 8.0, tokens.raised);
    painter.rect_stroke(rect, 8.0, Stroke::new(1.0_f32, tokens.line), StrokeKind::Inside);
    let inner = rect.shrink(8.0);
    let cell = vec2(inner.width() / 3.0, inner.height() / 3.0);
    let mut changed = false;
    let index = Anchor::ALL.iter().position(|a| a == anchor).unwrap_or(2);
    for (i, a) in Anchor::ALL.iter().enumerate() {
        let (col, row) = ((i % 3) as f32, (i / 3) as f32);
        let c = Rect::from_min_size(inner.min + vec2(col * cell.x, row * cell.y), cell);
        let target = Rect::from_center_size(c.center(), vec2(cell.x - 8.0, cell.y - 8.0));
        let hovered = response.hover_pos().is_some_and(|p| c.contains(p));
        let selected = i == index;
        if selected {
            painter.rect_filled(target, 4.0, tokens.accent);
        } else {
            let fill = if hovered { fade(tokens.text, 0.22) } else { fade(tokens.text, 0.08) };
            painter.rect_filled(target, 4.0, fill);
        }
        if response.clicked() && response.interact_pointer_pos().is_some_and(|p| c.contains(p)) && !selected {
            *anchor = *a;
            changed = true;
        }
    }
    if response.has_focus() {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                response.id,
                egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() },
            );
        });
        let (mut col, mut row) = ((index % 3) as i32, (index / 3) as i32);
        ui.input(|i| {
            col += i.num_presses(Key::ArrowRight) as i32 - i.num_presses(Key::ArrowLeft) as i32;
            row += i.num_presses(Key::ArrowDown) as i32 - i.num_presses(Key::ArrowUp) as i32;
        });
        let next = (row.clamp(0, 2) * 3 + col.clamp(0, 2)) as usize;
        if next != index {
            *anchor = Anchor::ALL[next];
            changed = true;
        }
    }
    widgets::focus_ring(ui, &response, rect, 8.0, tokens);
    changed
}

/// A compact number field: `−`, the value (drag it, type it, or use the
/// arrow keys while it has focus), `+`. Shift+click on − or + steps by 10.
/// `name` is the accessible name ("Horizontal offset"). Returns true when
/// the value changed.
pub fn spin_field(
    ui: &mut Ui,
    tokens: &Tokens,
    value: &mut i32,
    range: std::ops::RangeInclusive<i32>,
    suffix: &str,
    name: &str,
) -> bool {
    let before = *value;
    let size = vec2(30.0 + 80.0 + 30.0 + 6.0, 32.0);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        Frame::new()
            .fill(tokens.raised)
            .stroke(Stroke::new(1.0_f32, tokens.line))
            .corner_radius(CornerRadius::same(radius::CONTROL))
            .inner_margin(Margin::same(1))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 1.0;
                let step = |ui: &mut Ui, sign: i32, text: &str| {
                    let (rect, response) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
                    let what = if sign > 0 { "plus" } else { "minus" };
                    let spoken = format!("{name}: {what} 1 (Shift: 10)");
                    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &spoken));
                    if response.hovered() {
                        ui.painter().rect_filled(rect.shrink(1.0), radius::CONTROL - 1, tokens.hover());
                    }
                    let fg = if response.hovered() { tokens.text } else { tokens.text_dim };
                    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, font::title(), fg);
                    widgets::focus_ring(ui, &response, rect, f32::from(radius::CONTROL), tokens);
                    let shift = ui.input(|i| i.modifiers.shift);
                    let tip = format!(
                        "{} 1 · with Shift: {} 10",
                        if sign > 0 { "+" } else { "−" },
                        if sign > 0 { "+" } else { "−" }
                    );
                    response.on_hover_text(tip).clicked().then_some(sign * if shift { 10 } else { 1 })
                };
                if let Some(d) = step(ui, -1, "−") {
                    *value = (*value + d).clamp(*range.start(), *range.end());
                }
                ui.add_sized(
                    vec2(80.0, 30.0),
                    egui::DragValue::new(value).range(range.clone()).speed(1.0).suffix(suffix),
                )
                .accessible_name(format!("{name}, in pixels"));
                if let Some(d) = step(ui, 1, "+") {
                    *value = (*value + d).clamp(*range.start(), *range.end());
                }
            });
    });
    *value != before
}

/// Convert a Horalux colour for egui.
pub fn to_color32(c: horalux_core::color::Color) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
}

/// Convert an egui colour to a Horalux colour.
pub fn from_color32(c: Color32) -> horalux_core::color::Color {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    horalux_core::color::Color::rgba(r, g, b, a)
}

/// A colour override: swatch with picker, hex field, and "use the style's"
/// reset. `hex` is the text buffer of the hex field. Returns the new value
/// when it changed (`Some(None)` = back to the style's colour).
pub fn color_row(
    ui: &mut Ui,
    tokens: &Tokens,
    value: Option<horalux_core::color::Color>,
    style_color: Color32,
    hex: &mut String,
) -> Option<Option<horalux_core::color::Color>> {
    let mut out = None;
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if value.is_some() {
            if widgets::small_icon_button(ui, tokens, Icon::Revert, "Use the style's colour").clicked() {
                out = Some(None);
            }
        } else {
            ui.add_space(30.0);
        }
        let edit = ui
            .add(
                egui::TextEdit::singleline(hex)
                    .desired_width(96.0)
                    .font(font::mono())
                    .margin(Margin::symmetric(8, 6))
                    .hint_text("#rrggbb"),
            )
            .accessible_name("Colour as hex");
        if edit.changed()
            && let Ok(c) = hex.trim().parse::<horalux_core::color::Color>()
        {
            out = Some(Some(c));
        }
        let mut c = value.map_or(style_color, to_color32);
        let before = c;
        let picker = egui::widgets::color_picker::color_edit_button_srgba(
            ui,
            &mut c,
            egui::widgets::color_picker::Alpha::OnlyBlend,
        )
        .accessible_name("Pick a colour");
        if picker.changed() && c != before {
            out = Some(Some(from_color32(c)));
        }
        if !edit.has_focus() {
            *hex = value.map(|c| c.to_string()).unwrap_or_default();
        }
        let label = if value.is_some() { "Custom" } else { "Style's colour" };
        ui.label(RichText::new(label).font(font::caption()).color(tokens.text_dim));
    });
    out
}

/// Common locales for month and day names: `(code, English name)`.
pub const LOCALES: &[(&str, &str)] = &[
    ("en_US", "English (United States)"),
    ("en_GB", "English (United Kingdom)"),
    ("en_AU", "English (Australia)"),
    ("en_CA", "English (Canada)"),
    ("en_IN", "English (India)"),
    ("de_DE", "German"),
    ("de_AT", "German (Austria)"),
    ("de_CH", "German (Switzerland)"),
    ("fr_FR", "French"),
    ("fr_CA", "French (Canada)"),
    ("es_ES", "Spanish (Spain)"),
    ("es_MX", "Spanish (Mexico)"),
    ("it_IT", "Italian"),
    ("pt_BR", "Portuguese (Brazil)"),
    ("pt_PT", "Portuguese (Portugal)"),
    ("nl_NL", "Dutch"),
    ("sv_SE", "Swedish"),
    ("da_DK", "Danish"),
    ("nb_NO", "Norwegian Bokmål"),
    ("fi_FI", "Finnish"),
    ("is_IS", "Icelandic"),
    ("pl_PL", "Polish"),
    ("cs_CZ", "Czech"),
    ("sk_SK", "Slovak"),
    ("hu_HU", "Hungarian"),
    ("ro_RO", "Romanian"),
    ("hr_HR", "Croatian"),
    ("sl_SI", "Slovenian"),
    ("bg_BG", "Bulgarian"),
    ("el_GR", "Greek"),
    ("ru_RU", "Russian"),
    ("uk_UA", "Ukrainian"),
    ("et_EE", "Estonian"),
    ("lv_LV", "Latvian"),
    ("lt_LT", "Lithuanian"),
    ("tr_TR", "Turkish"),
    ("he_IL", "Hebrew"),
    ("ar_EG", "Arabic"),
    ("fa_IR", "Persian"),
    ("hi_IN", "Hindi"),
    ("bn_BD", "Bengali"),
    ("ja_JP", "Japanese"),
    ("zh_CN", "Chinese (Simplified)"),
    ("zh_TW", "Chinese (Traditional)"),
    ("ko_KR", "Korean"),
    ("vi_VN", "Vietnamese"),
    ("th_TH", "Thai"),
    ("id_ID", "Indonesian"),
    ("ms_MY", "Malay"),
    ("ca_ES", "Catalan"),
    ("eu_ES", "Basque"),
    ("gl_ES", "Galician"),
    ("ga_IE", "Irish"),
    ("cy_GB", "Welsh"),
    ("af_ZA", "Afrikaans"),
];

/// Columns and tile width for a grid of tiles at least `min` wide filling
/// `width` with `gap` between. Tiles keep their size when there are fewer
/// than a full row (`_n` is accepted for symmetry with callers).
pub fn tile_size(width: f32, _n: usize, gap: f32, min: f32) -> (usize, f32) {
    let cols = (((width + gap) / (min + gap)).floor() as usize).max(1);
    let w = ((width - gap * (cols - 1) as f32) / cols as f32).floor();
    (cols, w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locales_parse() {
        for (code, _) in LOCALES {
            assert!(horalux_core::format::parse_locale(code).is_some(), "{code}");
        }
    }

    #[test]
    fn search_matches_every_word() {
        assert!(matches("australia dar", "Australia/Darwin UTC+09:30"));
        assert!(!matches("asia tokyo", "Australia/Darwin"));
        assert!(matches("", "anything"));
    }

    #[test]
    fn colours_round_trip() {
        let c = horalux_core::color::Color::rgb(10, 200, 30);
        assert_eq!(from_color32(to_color32(c)), c);
        // Translucent colours survive premultiplication within one step.
        let t = from_color32(to_color32(horalux_core::color::Color::rgba(10, 200, 30, 128)));
        assert_eq!(t.a, 128);
        assert!((i16::from(t.g) - 200).abs() <= 1);
    }

    #[test]
    fn tiles_fill_the_row() {
        assert_eq!(tile_size(1000.0, 20, 16.0, 200.0), (4, 238.0));
        assert_eq!(tile_size(100.0, 20, 16.0, 200.0).0, 1);
        assert_eq!(tile_size(1000.0, 1, 16.0, 200.0), (4, 238.0), "a lone tile keeps its size");
    }
}
