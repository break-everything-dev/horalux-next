//! The custom pattern editor of the Clock page: the pattern field with live
//! validation and preview, ready-made examples, and the token cheat-sheet
//! (every token with its meaning and its value right now).

use eframe::egui::{self, Align2, Rect, RichText, Role, Sense, Ui, WidgetInfo, vec2};
use horalux_core::config::{ClockConfig, Config};
use horalux_core::format;
use jiff::Timestamp;

use crate::app::HoraluxApp;
use crate::format_help;
use crate::paint::{self, Icon};
use crate::pickers;
use crate::theme::{Tokens, fade, font, radius, space};
use crate::widgets::{self, setting_row};

impl HoraluxApp {
    pub(super) fn custom_editor(&mut self, ui: &mut Ui, tokens: &Tokens, config: &mut Config) {
        let st = &mut self.ui.clock;
        let mut open = st.custom_open;
        setting_row(ui, tokens, "Use a custom pattern", "", Some("clock.custom"), |ui| {
            widgets::switch(ui, tokens, &mut open);
        });
        if open != st.custom_open {
            st.custom_open = open;
            if open {
                if st.custom_text.trim().is_empty() {
                    st.custom_text = format::pattern_for(&config.clock).replace('\n', "\\n");
                }
                config.clock.custom = st.custom_text.clone();
            } else {
                config.clock.custom.clear();
            }
        }
        if !st.custom_open {
            return;
        }
        let edit = ui
            .add(
                egui::TextEdit::singleline(&mut st.custom_text)
                    .desired_width(f32::INFINITY)
                    .font(egui::FontId::new(15.0, egui::FontFamily::Monospace))
                    .margin(egui::Margin::symmetric(10, 8))
                    .hint_text("%H:%M\\n%A"),
            )
            .accessible_name("Custom pattern");
        let result = format::validate(&st.custom_text);
        if edit.changed() && result.is_ok() && !st.custom_text.trim().is_empty() {
            config.clock.custom = st.custom_text.clone();
        }
        ui.add_space(2.0);
        ui.horizontal(|ui| match &result {
            Ok(()) => {
                let clock = ClockConfig { custom: st.custom_text.clone(), ..config.clock.clone() };
                let text = format::format(&format::pattern_for(&clock), &clock, Timestamp::now());
                paint_status(ui, tokens, true);
                ui.label(RichText::new(text).font(font::mono()).color(tokens.text));
            }
            Err(e) => {
                paint_status(ui, tokens, false);
                ui.label(RichText::new(e).font(font::caption()).color(tokens.bad));
            }
        });
        ui.add_space(space::S);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Start from").font(font::caption()).color(tokens.text_dim));
            for (name, pattern) in format_help::EXAMPLES {
                if widgets::chip(ui, tokens, name, st.custom_text == *pattern)
                    .on_hover_text(*pattern)
                    .clicked()
                {
                    st.custom_text = (*pattern).to_owned();
                    config.clock.custom = st.custom_text.clone();
                }
            }
        });
        ui.add_space(space::S);
        let header = if st.tokens_open { Icon::ChevronDown } else { Icon::ChevronRight };
        if widgets::button(ui, tokens, widgets::Kind::Quiet, Some(header), "All tokens").clicked() {
            st.tokens_open = !st.tokens_open;
        }
        if st.tokens_open {
            let clock = config.clock.clone();
            token_sheet(ui, tokens, &clock, &mut st.custom_text, &mut config.clock.custom);
        }
    }
}

fn paint_status(ui: &mut Ui, tokens: &Tokens, ok: bool) {
    let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
    let (icon, color) = if ok { (Icon::Check, tokens.good) } else { (Icon::Warning, tokens.bad) };
    paint::icon(ui.painter(), r, icon, color);
}

/// The cheat-sheet: every token with its meaning and its value right now.
/// Clicking a token appends it to the pattern.
fn token_sheet(ui: &mut Ui, tokens: &Tokens, clock: &ClockConfig, text: &mut String, custom: &mut String) {
    let now = Timestamp::now();
    for group in format_help::GROUPS {
        ui.add_space(space::S);
        ui.label(RichText::new(group.title).font(font::label_small()).color(tokens.text_dim));
        let (cols, w) = pickers::tile_size(ui.available_width(), group.tokens.len(), space::S, 250.0);
        for row in group.tokens.chunks(cols) {
            ui.horizontal(|ui| {
                for (token, meaning) in row {
                    let (rect, resp) = ui.allocate_exact_size(vec2(w, 30.0), Sense::click());
                    let p = ui.painter();
                    if resp.hovered() {
                        p.rect_filled(rect, radius::CONTROL, tokens.raised);
                    }
                    let galley = p.layout_no_wrap((*token).to_owned(), font::mono(), tokens.accent_fg);
                    let tag_w = (galley.size().x + 14.0).max(40.0);
                    let tag = Rect::from_min_size(rect.left_top() + vec2(4.0, 4.0), vec2(tag_w, 22.0));
                    p.rect_filled(tag, 5.0, fade(tokens.accent, if tokens.dark { 0.14 } else { 0.12 }));
                    p.galley(tag.left_center() + vec2(7.0, -galley.size().y / 2.0), galley, tokens.accent_fg);
                    let example = if token.starts_with('\\') || *token == "%%" {
                        String::new()
                    } else {
                        format::format(token, clock, now)
                    };
                    let clip = p.with_clip_rect(rect.shrink2(vec2(6.0, 0.0)));
                    clip.text(
                        tag.right_center() + vec2(8.0, -1.0),
                        Align2::LEFT_CENTER,
                        *meaning,
                        font::caption(),
                        tokens.text,
                    );
                    // The token's value right now, in the user's zone and language.
                    let shown = if example.chars().count() > 18 {
                        format!("{}…", example.chars().take(17).collect::<String>())
                    } else {
                        example.clone()
                    };
                    clip.text(
                        rect.right_center() - vec2(8.0, 1.0),
                        Align2::RIGHT_CENTER,
                        shown,
                        font::caption(),
                        tokens.text_faint,
                    );
                    let hint = if example.is_empty() {
                        meaning.to_string()
                    } else {
                        format!("{meaning}: now “{example}”")
                    };
                    let name = format!("Insert {token}, {hint}");
                    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
                    widgets::focus_ring(ui, &resp, rect, f32::from(radius::CONTROL), tokens);
                    if resp.on_hover_text(hint).clicked() {
                        text.push_str(token);
                        if format::validate(text).is_ok() {
                            custom.clone_from(text);
                        }
                    }
                }
            });
        }
    }
}
