//! The Clock page: the face (with live mini previews), the time and date
//! format or a custom pattern with a token cheat-sheet, the face's own
//! options, and the time zone and language.

use eframe::egui::{self, Align2, Color32, Rect, Role, Sense, Ui, WidgetInfo, vec2};
use horalux_core::config::{
    BinaryLayout, ClockConfig, Config, DateFormat, DatePosition, Face, Numerals, Ticks, TimeFormat,
    WordLayout, WordPrecision, limits,
};
use horalux_core::format;
use jiff::Timestamp;

use crate::app::HoraluxApp;
use crate::paint;
use crate::pickers::{self, PickItem};
use crate::render::{ThumbKind, config_hash};
use crate::stage;
use crate::theme::{Tokens, font, radius, space};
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
    /// The zones of the system's tz database with their UTC offsets, read
    /// when the picker opens and again each minute (offsets change at DST).
    tz_list: Option<(i64, Vec<(String, String)>)>,
    /// Language search.
    pub locale_query: String,
    synced: bool,
}

/// Height of a face card and of its caption.
const CARD_H: f32 = 150.0;
const CAPTION_H: f32 = 44.0;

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
                    let (rect, response) = ui.allocate_exact_size(vec2(w, CARD_H), Sense::click());
                    let selected = config.clock.face == face;
                    let spoken = format!("{name} face: {blurb}");
                    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, selected, &spoken));
                    let r = f32::from(radius::TILE);
                    // The face alone, as large as the card allows: no date, no custom pattern.
                    let thumb_rect = Rect::from_min_size(rect.min, vec2(rect.width(), CARD_H - CAPTION_H));
                    let mut face_config = config.clone();
                    face_config.clock.face = face;
                    face_config.clock.date = DateFormat::None;
                    face_config.clock.custom.clear();
                    let basis = config_hash(&face_config);
                    let painter = ui.painter_at(thumb_rect);
                    stage::paint_backdrop(&painter, thumb_rect, self.backdrop);
                    let area = thumb_rect.shrink2(vec2(12.0, 10.0));
                    let thumb =
                        self.renders.thumb(ThumbKind::Face(face), area.size(), ppp, basis, || face_config);
                    match thumb {
                        Some(t) => {
                            let (img, _) = t.place_in(area);
                            painter.image(
                                t.texture.id(),
                                img,
                                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                        None => face_glyph(&painter, thumb_rect, face),
                    }
                    let caption = Rect::from_min_max(egui::pos2(rect.left(), thumb_rect.bottom()), rect.max);
                    widgets::card_frame(ui, tokens, rect, thumb_rect, caption, selected, response.hovered());
                    let painter = ui.painter().with_clip_rect(caption.shrink2(vec2(8.0, 0.0)));
                    painter.text(
                        caption.left_center() + vec2(12.0, -8.0),
                        Align2::LEFT_CENTER,
                        name,
                        font::label(),
                        tokens.text,
                    );
                    painter.text(
                        caption.left_center() + vec2(12.0, 9.0),
                        Align2::LEFT_CENTER,
                        blurb,
                        font::caption(),
                        tokens.text_dim,
                    );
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
        let now = Timestamp::now();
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
                    let edit = ui
                        .add(
                            egui::TextEdit::singleline(&mut self.ui.clock.date_text)
                                .desired_width(ui.available_width().min(300.0))
                                .font(font::mono())
                                .margin(egui::Margin::symmetric(8, 6)),
                        )
                        .accessible_name("Date pattern");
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

    fn analog_settings(&mut self, ui: &mut Ui, tokens: &Tokens, config: &mut Config) {
        let a = &mut config.clock.analog;
        setting_row(
            ui,
            tokens,
            "Size",
            "Dial diameter, before the overall scale",
            Some("clock.analog.size"),
            |ui| {
                // The whole range the setting accepts, on a log scale so the
                // usual sizes keep most of the slider.
                let range = (*limits::ANALOG_SIZE.start() as f32)..=(*limits::ANALOG_SIZE.end() as f32);
                let mut size = a.size as f32;
                if widgets::slider_row(ui, tokens, &mut size, range, 4.0, true, |v| format!("{v:.0} px"))
                    .changed()
                {
                    a.size =
                        (size.round() as u32).clamp(*limits::ANALOG_SIZE.start(), *limits::ANALOG_SIZE.end());
                }
            },
        );
        let mut second = config.clock.seconds && config.clock.analog.second_hand;
        setting_row(
            ui,
            tokens,
            "Second hand",
            "Also turns seconds on or off for the digital and binary faces",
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
        // The binary face has no "off": anything but 12-hour is 24-hour.
        setting_row(ui, tokens, "Hours", "", Some("clock.time"), |ui| {
            let mut time =
                if config.clock.time == TimeFormat::H12 { TimeFormat::H12 } else { TimeFormat::H24 };
            let opts = [(TimeFormat::H12, "12-hour"), (TimeFormat::H24, "24-hour")];
            if widgets::segmented(ui, tokens, &opts, &mut time) {
                config.clock.time = time;
            }
        });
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
        let example = format::format("%{fuzzy}", &config.clock, Timestamp::now());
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
        let now = Timestamp::now();
        let tz = config.clock.timezone.clone();
        let local = tz.eq_ignore_ascii_case("local");
        let current = if local { "Local time".to_owned() } else { tz.replace('_', " ") };
        let offset_of = |name: &str| -> String {
            utc_offset(format::Zone::from_setting(name).time_zone().to_offset(now).seconds())
        };
        let width = ui.available_width().min(300.0);
        let clock_now = format::format("%H:%M", &config.clock, now);
        let zone_help = format!("Now {clock_now} ({})", offset_of(&tz));
        let tz_list = &mut self.ui.clock.tz_list;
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
                    let minute = now.as_second().div_euclid(60);
                    if tz_list.as_ref().is_none_or(|(m, _)| *m != minute) {
                        let zones = horalux_core::tz::zone_names().into_iter().map(|n| {
                            let off = offset_of(&n);
                            (n, off)
                        });
                        *tz_list = Some((minute, zones.collect()));
                    }
                    for (name, offset) in tz_list.iter().flat_map(|(_, l)| l) {
                        if pickers::matches(q, &name.replace(['_', '/'], " ")) || pickers::matches(q, name) {
                            items.push(PickItem {
                                value: name.clone(),
                                label: name.replace('_', " "),
                                detail: offset.clone(),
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
        // Any script: characters the bundled fonts lack come from the system's fonts.
        let sample = format!("“{sample}”");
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
                        // Any other locale the locale data knows, typed by its name.
                        if let Some(item) = typed_locale(q) {
                            items.push(item);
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

/// A locale typed into the search box (such as `pt_AO` or `sr_RS@latin`) as
/// a choice, when the locale data knows it and the common list does not
/// already hold it.
fn typed_locale(query: &str) -> Option<PickItem> {
    let typed = query.trim();
    let plausible = (2..=32).contains(&typed.len())
        && typed.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'@'));
    if !plausible || typed.eq_ignore_ascii_case("auto") || format::parse_locale(typed).is_none() {
        return None;
    }
    if pickers::LOCALES.iter().any(|(code, _)| code.eq_ignore_ascii_case(typed)) {
        return None;
    }
    Some(PickItem {
        value: typed.to_owned(),
        label: format!("Use “{typed}” as typed"),
        detail: String::new(),
    })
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
    }

    #[test]
    fn locales_can_be_typed() {
        let item = typed_locale(" pt_AO ").unwrap();
        assert_eq!((item.value.as_str(), item.label.as_str()), ("pt_AO", "Use “pt_AO” as typed"));
        assert!(typed_locale("de_DE").is_none(), "already in the list");
        assert!(typed_locale("auto").is_none());
        assert!(typed_locale("xx_YY").is_none(), "unknown to the locale data");
        assert!(typed_locale("").is_none());
        assert!(typed_locale("../../etc").is_none());
        assert!(typed_locale(&"a".repeat(1000)).is_none());
        assert_eq!(utc_offset(-18_000), "UTC−5");
    }
}
