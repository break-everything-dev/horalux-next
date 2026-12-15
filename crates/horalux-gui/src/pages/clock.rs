//! The Clock page: the face (with live mini previews), the time and date
//! format or a custom pattern with a token cheat-sheet, the face's own
//! options, and the time zone and language.

use chrono::Utc;
use eframe::egui::{self, Align2, Color32, Rect, RichText, Sense, Stroke, StrokeKind, Ui, vec2};
use horalux_core::config::{
    BinaryLayout, ClockConfig, Config, DateFormat, DatePosition, Face, Numerals, Ticks, TimeFormat,
    WordLayout, WordPrecision,
};
use horalux_core::format;

use crate::app::HoraluxApp;
use crate::format_help;
use crate::paint::{self, Icon};
use crate::pickers::{self, PickItem};
use crate::render::{ThumbKind, config_hash};
use crate::stage;
use crate::theme::{Tokens, fade, font, radius, space};
use crate::widgets::{self, setting_row};

/// UI state of the Clock page.
#[derive(Debug, Default)]
pub struct ClockUi {
    /// The custom pattern being typed (applied while valid).
    pub custom_text: String,
    /// The custom date pattern being typed.
    pub date_text: String,
    /// Reload the text buffers from the draft on the next frame.
    pub sync_custom: bool,
    /// The custom pattern editor is open.
    pub custom_open: bool,
    /// The token cheat-sheet is open.
    pub tokens_open: bool,
    /// Time zone search.
    pub tz_query: String,
    /// Language search.
    pub locale_query: String,
    synced: bool,
}

/// Every face, with its card text.
const FACES: [(Face, &str, &str); 4] = [
    (Face::Digital, "Digital", "Time and date as text"),
    (Face::Analog, "Analog", "A dial with hands"),
    (Face::Binary, "Binary", "Hours and minutes in dots"),
    (Face::Word, "Words", "“Quarter past ten”"),
];

impl HoraluxApp {
    pub(crate) fn page_clock(&mut self, ui: &mut Ui, tokens: &Tokens) {
        let draft = self.session.draft().clone();
        if !self.ui.clock.synced || self.ui.clock.sync_custom {
            let c = &mut self.ui.clock;
            c.custom_text = draft.clock.custom.clone();
            c.date_text = match &draft.clock.date {
                DateFormat::Custom(p) => p.clone(),
                _ => String::new(),
            };
            c.custom_open = !draft.clock.custom.trim().is_empty();
            c.synced = true;
            c.sync_custom = false;
        }
        let mut config = draft.clone();
        widgets::section(ui, tokens, "Face", "", |ui| self.face_cards(ui, tokens, &mut config));
        match config.clock.face {
            Face::Digital => self.digital_settings(ui, tokens, &mut config),
            Face::Analog => {
                widgets::section(ui, tokens, "Dial", "", |ui| self.analog_settings(ui, tokens, &mut config))
            }
            Face::Binary => {
                widgets::section(ui, tokens, "Dots", "", |ui| self.binary_settings(ui, tokens, &mut config))
            }
            Face::Word => {
                widgets::section(ui, tokens, "Words", "", |ui| self.word_settings(ui, tokens, &mut config))
            }
        }
        widgets::section(ui, tokens, "Time zone and language", "", |ui| {
            self.zone_settings(ui, tokens, &mut config)
        });
        if config != draft {
            self.set_draft(config);
        }
    }

    fn face_cards(&mut self, ui: &mut Ui, tokens: &Tokens, config: &mut Config) {
        let gap = space::M;
        let (cols, w) = pickers::tile_size(ui.available_width(), FACES.len(), gap, 150.0);
        let ppp = ui.ctx().pixels_per_point();
        for (i, row) in FACES.chunks(cols).enumerate() {
            if i > 0 {
                ui.add_space(gap);
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for &(face, name, blurb) in row {
                    let (rect, response) = ui.allocate_exact_size(vec2(w, 132.0), Sense::click());
                    let selected = config.clock.face == face;
                    let painter = ui.painter();
                    let r = f32::from(radius::TILE);
                    let fill = if response.hovered() { tokens.hover() } else { tokens.raised };
                    painter.rect_filled(rect, r, if selected { tokens.accent_soft() } else { fill });
                    let stroke = if selected {
                        Stroke::new(1.5_f32, tokens.accent_fg)
                    } else {
                        Stroke::new(1.0_f32, tokens.line)
                    };
                    painter.rect_stroke(rect, r, stroke, StrokeKind::Inside);
                    // Mini preview over a mini backdrop.
                    let thumb_rect =
                        Rect::from_min_size(rect.min + vec2(8.0, 8.0), vec2(rect.width() - 16.0, 78.0));
                    let mut face_config = config.clone();
                    face_config.clock.face = face;
                    let basis = config_hash(&face_config);
                    let backdrop = self.backdrop;
                    let painter = ui.painter_at(thumb_rect);
                    stage::paint_backdrop(&painter, thumb_rect, backdrop);
                    let thumb = self.renders.thumb(ThumbKind::Face(face), ppp * 0.5, basis, || face_config);
                    match thumb {
                        Some(t) => {
                            let fit = ((thumb_rect.width() - 12.0) / t.size.x)
                                .min((thumb_rect.height() - 12.0) / t.size.y)
                                .min(1.0);
                            let img = Rect::from_center_size(thumb_rect.center(), t.size * fit);
                            painter.image(
                                t.texture.id(),
                                img,
                                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                        None => face_glyph(&painter, thumb_rect, face),
                    }
                    let painter = ui.painter();
                    painter.text(
                        rect.left_bottom() + vec2(12.0, -28.0),
                        Align2::LEFT_CENTER,
                        name,
                        font::label(),
                        tokens.text,
                    );
                    painter.text(
                        rect.left_bottom() + vec2(12.0, -11.0),
                        Align2::LEFT_CENTER,
                        blurb,
                        font::caption(),
                        tokens.text_dim,
                    );
                    if selected {
                        let badge = Rect::from_center_size(
                            rect.right_bottom() + vec2(-18.0, -20.0),
                            vec2(20.0, 20.0),
                        );
                        painter.circle_filled(badge.center(), 10.0, tokens.accent);
                        paint::icon(painter, badge.shrink(4.0), Icon::Check, tokens.on_accent);
                    }
                    widgets::focus_ring(ui, &response, rect, r, tokens);
                    if response.clicked() {
                        config.clock.face = face;
                    }
                }
            });
        }
    }

    fn digital_settings(&mut self, ui: &mut Ui, tokens: &Tokens, config: &mut Config) {
        let custom = !config.clock.custom.trim().is_empty();
        widgets::section(ui, tokens, "Time and date", "", |ui| {
            ui.add_enabled_ui(!custom, |ui| {
                setting_row(ui, tokens, "Time", "", Some("clock.time"), |ui| {
                    let opts = [
                        (TimeFormat::None, "Off"),
                        (TimeFormat::H12, "12-hour"),
                        (TimeFormat::H24, "24-hour"),
                    ];
                    widgets::segmented(ui, tokens, &opts, &mut config.clock.time);
                });
                setting_row(ui, tokens, "Seconds", "Ticks every second", Some("clock.seconds"), |ui| {
                    widgets::switch(ui, tokens, &mut config.clock.seconds);
                });
                self.date_rows(ui, tokens, config, true);
            });
            if custom {
                widgets::caption(ui, tokens, "The custom pattern below replaces these settings.");
            }
        });
        widgets::section(
            ui,
            tokens,
            "Custom pattern",
            "Write your own layout with strftime and Horalux tokens. Type \\n for a new line.",
            |ui| self.custom_editor(ui, tokens, config),
        );
    }

    /// Date preset, custom date pattern and (for the digital face) position.
    fn date_rows(&mut self, ui: &mut Ui, tokens: &Tokens, config: &mut Config, with_position: bool) {
        let now = Utc::now();
        let example = |date: DateFormat| {
            let clock =
                ClockConfig { date, time: TimeFormat::None, custom: String::new(), ..config.clock.clone() };
            format::date_pattern(&clock).map(|p| format::format(&p, &clock, now)).unwrap_or_default()
        };
        let current = match &config.clock.date {
            DateFormat::None => "No date".to_owned(),
            DateFormat::Custom(p) if !p.trim().is_empty() => example(config.clock.date.clone()),
            DateFormat::Custom(_) => "Custom pattern".to_owned(),
            other => example(other.clone()),
        };
        #[derive(Clone, Copy, PartialEq)]
        enum D {
            None,
            Short,
            Long,
            Weekday,
            Iso,
            Custom,
        }
        let mut d = match &config.clock.date {
            DateFormat::None => D::None,
            DateFormat::Short => D::Short,
            DateFormat::Long => D::Long,
            DateFormat::Weekday => D::Weekday,
            DateFormat::Iso => D::Iso,
            DateFormat::Custom(_) => D::Custom,
        };
        setting_row(ui, tokens, "Date", &current, Some("clock.date"), |ui| {
            let opts = [
                (D::Custom, "Custom"),
                (D::Iso, "ISO"),
                (D::Weekday, "Day"),
                (D::Long, "Long"),
                (D::Short, "Short"),
                (D::None, "None"),
            ];
            if widgets::segmented(ui, tokens, &opts, &mut d) {
                config.clock.date = match d {
                    D::None => DateFormat::None,
                    D::Short => DateFormat::Short,
                    D::Long => DateFormat::Long,
                    D::Weekday => DateFormat::Weekday,
                    D::Iso => DateFormat::Iso,
                    D::Custom => {
                        if self.ui.clock.date_text.trim().is_empty() {
                            self.ui.clock.date_text = "%a %-d %B".into();
                        }
                        DateFormat::Custom(self.ui.clock.date_text.clone())
                    }
                };
            }
        });
        if d == D::Custom {
            let error = format::validate(&self.ui.clock.date_text).err();
            setting_row(
                ui,
                tokens,
                "Date pattern",
                error.as_deref().unwrap_or(""),
                Some("clock.date"),
                |ui| {
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut self.ui.clock.date_text)
                            .desired_width(ui.available_width().min(300.0))
                            .font(font::mono())
                            .margin(egui::Margin::symmetric(8, 6)),
                    );
                    if edit.changed() && format::validate(&self.ui.clock.date_text).is_ok() {
                        config.clock.date = DateFormat::Custom(self.ui.clock.date_text.clone());
                    }
                },
            );
        }
        if with_position {
            let enabled = config.clock.date != DateFormat::None && config.clock.time != TimeFormat::None;
            setting_row(ui, tokens, "Date position", "", Some("clock.date_position"), |ui| {
                let opts = [
                    (DatePosition::After, "After"),
                    (DatePosition::Before, "Before"),
                    (DatePosition::Above, "Above"),
                    (DatePosition::Below, "Below"),
                ];
                widgets::segmented_enabled(ui, tokens, &opts, &mut config.clock.date_position, enabled);
            });
        }
    }

    fn custom_editor(&mut self, ui: &mut Ui, tokens: &Tokens, config: &mut Config) {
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
        let edit = ui.add(
            egui::TextEdit::singleline(&mut st.custom_text)
                .desired_width(f32::INFINITY)
                .font(egui::FontId::new(15.0, egui::FontFamily::Monospace))
                .margin(egui::Margin::symmetric(10, 8))
                .hint_text("%H:%M\\n%A"),
        );
        let result = format::validate(&st.custom_text);
        if edit.changed() && result.is_ok() && !st.custom_text.trim().is_empty() {
            config.clock.custom = st.custom_text.clone();
        }
        ui.add_space(2.0);
        ui.horizontal(|ui| match &result {
            Ok(()) => {
                let clock = ClockConfig { custom: st.custom_text.clone(), ..config.clock.clone() };
                let text =
                    format::format(&format::pattern_for(&clock), &clock, Utc::now()).replace('\n', "  ⏎  ");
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

    fn analog_settings(&mut self, ui: &mut Ui, tokens: &Tokens, config: &mut Config) {
        let a = &mut config.clock.analog;
        setting_row(
            ui,
            tokens,
            "Size",
            "Dial diameter, before the overall scale",
            Some("clock.analog.size"),
            |ui| {
                let mut size = a.size as f32;
                if widgets::slider_row(ui, tokens, &mut size, 64.0..=480.0, 4.0, false, |v| {
                    format!("{v:.0} px")
                })
                .changed()
                {
                    a.size = size.round() as u32;
                }
            },
        );
        let mut second = config.clock.seconds && config.clock.analog.second_hand;
        setting_row(
            ui,
            tokens,
            "Second hand",
            "Moves every second",
            Some("clock.analog.second_hand"),
            |ui| {
                if widgets::switch(ui, tokens, &mut second).changed() {
                    config.clock.seconds = second;
                    config.clock.analog.second_hand = second;
                }
            },
        );
        let a = &mut config.clock.analog;
        setting_row(ui, tokens, "Numerals", "", Some("clock.analog.numerals"), |ui| {
            let opts = [
                (Numerals::Roman, "I–XII"),
                (Numerals::All, "1–12"),
                (Numerals::Quarters, "12 · 3 · 6 · 9"),
                (Numerals::None, "None"),
            ];
            widgets::segmented(ui, tokens, &opts, &mut a.numerals);
        });
        setting_row(ui, tokens, "Tick marks", "", Some("clock.analog.ticks"), |ui| {
            let opts = [(Ticks::Minutes, "Minutes"), (Ticks::Hours, "Hours"), (Ticks::None, "None")];
            widgets::segmented(ui, tokens, &opts, &mut a.ticks);
        });
        widgets::divider(ui, tokens);
        self.date_rows(ui, tokens, config, false);
    }

    fn binary_settings(&mut self, ui: &mut Ui, tokens: &Tokens, config: &mut Config) {
        let b = &mut config.clock.binary;
        setting_row(ui, tokens, "Layout", "", Some("clock.binary.layout"), |ui| {
            let opts = [(BinaryLayout::Binary, "A row per unit"), (BinaryLayout::Bcd, "A column per digit")];
            widgets::segmented(ui, tokens, &opts, &mut b.layout);
        });
        setting_row(
            ui,
            tokens,
            "Labels",
            "Name the groups and bit values",
            Some("clock.binary.labels"),
            |ui| {
                widgets::switch(ui, tokens, &mut b.labels);
            },
        );
        setting_row(ui, tokens, "Seconds", "Ticks every second", Some("clock.seconds"), |ui| {
            widgets::switch(ui, tokens, &mut config.clock.seconds);
        });
        widgets::divider(ui, tokens);
        self.date_rows(ui, tokens, config, false);
    }

    fn word_settings(&mut self, ui: &mut Ui, tokens: &Tokens, config: &mut Config) {
        let example = format::format("%{fuzzy}", &config.clock, Utc::now());
        let w = &mut config.clock.word;
        setting_row(
            ui,
            tokens,
            "Precision",
            &format!("Now: “{example}”"),
            Some("clock.word.precision"),
            |ui| {
                let opts = [
                    (WordPrecision::Quarter, "Quarter hour"),
                    (WordPrecision::Five, "Five minutes"),
                    (WordPrecision::Exact, "Exact"),
                ];
                widgets::segmented(ui, tokens, &opts, &mut w.precision);
            },
        );
        setting_row(ui, tokens, "Layout", "", Some("clock.word.layout"), |ui| {
            let opts = [(WordLayout::Grid, "Letter grid"), (WordLayout::Sentence, "Sentence")];
            widgets::segmented(ui, tokens, &opts, &mut w.layout);
        });
        widgets::divider(ui, tokens);
        self.date_rows(ui, tokens, config, false);
    }

    fn zone_settings(&mut self, ui: &mut Ui, tokens: &Tokens, config: &mut Config) {
        let now = Utc::now();
        let tz = config.clock.timezone.clone();
        let local = tz.eq_ignore_ascii_case("local");
        let current = if local { "Local time".to_owned() } else { tz.replace('_', " ") };
        let offset_of = |name: &str| -> String {
            match format::Zone::from_setting(name) {
                format::Zone::Local => {
                    utc_offset(now.with_timezone(&chrono::Local).offset().local_minus_utc())
                }
                format::Zone::Named(z) => {
                    use chrono::Offset as _;
                    utc_offset(now.with_timezone(&z).offset().fix().local_minus_utc())
                }
            }
        };
        let width = ui.available_width().min(300.0);
        let clock_now = format::format("%H:%M", &config.clock, now);
        let zone_help = format!("Now {clock_now} ({})", offset_of(&tz));
        setting_row(ui, tokens, "Time zone", &zone_help, Some("clock.timezone"), |ui| {
            let chosen = pickers::search_picker(
                ui,
                tokens,
                "tz",
                &current,
                &tz,
                width,
                &mut self.ui.clock.tz_query,
                |q| {
                    let mut items = Vec::new();
                    if pickers::matches(q, "local time system") {
                        items.push(PickItem {
                            value: "local".into(),
                            label: "Local time".into(),
                            detail: offset_of("local"),
                        });
                    }
                    for z in chrono_tz::TZ_VARIANTS {
                        let name = z.name();
                        if pickers::matches(q, &name.replace(['_', '/'], " ")) || pickers::matches(q, name) {
                            items.push(PickItem {
                                value: name.into(),
                                label: name.replace('_', " "),
                                detail: offset_of(name),
                            });
                        }
                    }
                    items
                },
            );
            if let Some(v) = chosen {
                config.clock.timezone = v;
                self.ui.clock.tz_query.clear();
            }
        });
        let loc = config.clock.locale.clone();
        let auto = loc.eq_ignore_ascii_case("auto");
        let env = ["LC_ALL", "LC_TIME", "LANG"]
            .iter()
            .filter_map(|k| std::env::var(k).ok())
            .find(|v| !v.trim().is_empty());
        let auto_label = match &env {
            Some(e) => format!("Automatic ({})", e.split('.').next().unwrap_or(e)),
            None => "Automatic".to_owned(),
        };
        let current = if auto {
            auto_label.clone()
        } else {
            pickers::LOCALES.iter().find(|(c, _)| *c == loc).map_or(loc.clone(), |(_, n)| (*n).to_owned())
        };
        let sample = format::format("%A %-d %B", &config.clock, now);
        let sample = if sample.chars().all(|c| (c as u32) < 0x0530) {
            format!("“{sample}”")
        } else {
            String::new()
        };
        setting_row(
            ui,
            tokens,
            "Language",
            &format!("Month and day names {sample}"),
            Some("clock.locale"),
            |ui| {
                let chosen = pickers::search_picker(
                    ui,
                    tokens,
                    "locale",
                    &current,
                    &loc,
                    width,
                    &mut self.ui.clock.locale_query,
                    |q| {
                        let mut items = Vec::new();
                        if pickers::matches(q, &format!("{auto_label} auto")) {
                            items.push(PickItem {
                                value: "auto".into(),
                                label: auto_label.clone(),
                                detail: String::new(),
                            });
                        }
                        for (code, name) in pickers::LOCALES {
                            if pickers::matches(q, &format!("{name} {code}")) {
                                items.push(PickItem {
                                    value: (*code).into(),
                                    label: (*name).into(),
                                    detail: (*code).into(),
                                });
                            }
                        }
                        items
                    },
                );
                if let Some(v) = chosen {
                    config.clock.locale = v;
                    self.ui.clock.locale_query.clear();
                }
            },
        );
    }
}

/// "UTC+09:30".
fn utc_offset(secs: i32) -> String {
    let sign = if secs < 0 { '−' } else { '+' };
    let m = secs.unsigned_abs() / 60;
    if m.is_multiple_of(60) {
        format!("UTC{sign}{}", m / 60)
    } else {
        format!("UTC{sign}{}:{:02}", m / 60, m % 60)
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
    let now = Utc::now();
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
                    let tag = Rect::from_min_size(rect.left_top() + vec2(4.0, 4.0), vec2(118.0, 22.0));
                    p.rect_filled(tag, 5.0, fade(tokens.accent, 0.12));
                    p.text(
                        tag.left_center() + vec2(6.0, 0.0),
                        Align2::LEFT_CENTER,
                        *token,
                        font::mono(),
                        tokens.accent_fg,
                    );
                    let example = if token.starts_with('\\') || *token == "%%" {
                        String::new()
                    } else {
                        format::format(token, clock, now)
                    };
                    p.with_clip_rect(rect).text(
                        tag.right_center() + vec2(8.0, -1.0),
                        Align2::LEFT_CENTER,
                        *meaning,
                        font::caption(),
                        tokens.text,
                    );
                    let hint = if example.is_empty() {
                        meaning.to_string()
                    } else {
                        format!("{meaning}: now “{example}”")
                    };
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

/// A simple drawing of a face, shown until its preview is rendered.
fn face_glyph(painter: &egui::Painter, rect: Rect, face: Face) {
    let c = rect.center();
    let ink = Color32::from_white_alpha(230);
    match face {
        Face::Digital => {
            painter.text(
                c,
                Align2::CENTER_CENTER,
                "10:09",
                egui::FontId::new(30.0, crate::theme::display()),
                ink,
            );
        }
        Face::Analog => {
            paint::logo(painter, Rect::from_center_size(c, vec2(56.0, 56.0)), ink, crate::theme::LUME)
        }
        Face::Binary => {
            for col in 0..4 {
                for row in 0..4 {
                    let on = (0x2_0_9_3u32 >> (col * 4 + row)) & 1 == 1;
                    let p = c + vec2((col as f32 - 1.5) * 14.0, (row as f32 - 1.5) * 14.0);
                    painter.circle_filled(p, 4.5, if on { ink } else { Color32::from_white_alpha(50) });
                }
            }
        }
        Face::Word => {
            painter.text(
                c,
                Align2::CENTER_CENTER,
                "ten past ten",
                egui::FontId::new(18.0, crate::theme::display()),
                ink,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_read_well() {
        assert_eq!(utc_offset(0), "UTC+0");
        assert_eq!(utc_offset(34_200), "UTC+9:30");
        assert_eq!(utc_offset(-18_000), "UTC−5");
    }
}
