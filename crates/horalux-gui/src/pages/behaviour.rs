//! The Behaviour page: always on screen or at intervals, with interval,
//! duration and fade presets, a plain-language summary, and the "right now"
//! actions (flash, hide/show).

use std::time::Duration;

use eframe::egui::{self, Align, CornerRadius, Frame, Layout, Margin, RichText, Sense, Ui, vec2};
use horalux_core::config::{Config, Mode, limits};
use horalux_core::duration::Dur;
use horalux_core::ipc::Request;

use crate::app::HoraluxApp;
use crate::paint::{self, Icon};
use crate::summary;
use crate::theme::{Tokens, fade, font, radius, space};
use crate::widgets::{self, Kind, setting_row};

/// UI state of the Behaviour page.
#[derive(Debug, Default)]
pub struct BehaviourUi {
    every_text: String,
    duration_text: String,
    every_custom: bool,
    duration_custom: bool,
}

const EVERY: [(u64, &str); 6] =
    [(60, "1 min"), (300, "5 min"), (600, "10 min"), (900, "15 min"), (1800, "30 min"), (3600, "1 hour")];
const DURATION: [(u64, &str); 5] = [(3, "3 s"), (5, "5 s"), (8, "8 s"), (15, "15 s"), (30, "30 s")];
const FADE: [(u64, &str); 4] = [(0, "None"), (150, "Quick"), (250, "Smooth"), (600, "Slow")];

/// Parse a duration typed by the user and check it against `range` (ms).
pub fn parse_in_range(text: &str, range: std::ops::RangeInclusive<u64>) -> Result<Dur, String> {
    let d: Dur =
        text.trim().parse().map_err(|e: horalux_core::duration::ParseDurationError| e.to_string())?;
    let ms = u64::try_from(d.get().as_millis()).unwrap_or(u64::MAX);
    if range.contains(&ms) {
        Ok(d)
    } else {
        Err(format!(
            "use {} to {}",
            summary::human(Duration::from_millis(*range.start())),
            summary::human(Duration::from_millis(*range.end()))
        ))
    }
}

impl HoraluxApp {
    pub(crate) fn page_behaviour(&mut self, ui: &mut Ui, tokens: &Tokens) {
        let draft = self.session.draft().clone();
        let mut config = draft.clone();
        widgets::section(ui, tokens, "When", "", |ui| self.when_rows(ui, tokens, &mut config));
        widgets::section(ui, tokens, "Right now", "", |ui| self.now_rows(ui, tokens, &config));
        if config != draft {
            self.set_draft(config);
        }
    }

    fn when_rows(&mut self, ui: &mut Ui, tokens: &Tokens, config: &mut Config) {
        let b = &mut config.behavior;
        setting_row(ui, tokens, "Show the clock", "", Some("behavior.mode"), |ui| {
            widgets::segmented(
                ui,
                tokens,
                &[(Mode::Interval, "At intervals"), (Mode::Always, "Always")],
                &mut b.mode,
            );
        });
        if b.mode == Mode::Interval {
            let st = &mut self.ui.behaviour;
            let every_ms = (limits::EVERY_SECS.start() * 1000)..=(limits::EVERY_SECS.end() * 1000);
            preset_row(
                ui,
                tokens,
                "Every",
                "Counted from midnight, so 5 min means :00, :05, :10 …",
                "behavior.every",
                &EVERY,
                1000,
                &mut b.every,
                &mut st.every_custom,
                &mut st.every_text,
                every_ms,
            );
            preset_row(
                ui,
                tokens,
                "For",
                "How long it stays each time",
                "behavior.duration",
                &DURATION,
                1000,
                &mut b.duration,
                &mut st.duration_custom,
                &mut st.duration_text,
                limits::DURATION_MS,
            );
        }
        setting_row(ui, tokens, "Fade", "In and out", Some("behavior.fade"), |ui| {
            let mut ms = u64::try_from(b.fade.get().as_millis()).unwrap_or(0);
            let opts: Vec<(u64, &str)> = FADE.iter().rev().copied().collect();
            if widgets::segmented(ui, tokens, &opts, &mut ms) {
                b.fade = Dur::from_millis(ms);
            }
        });
        ui.add_space(space::XS);
        Frame::new()
            .fill(fade(tokens.accent, if tokens.dark { 0.10 } else { 0.08 }))
            .corner_radius(CornerRadius::same(radius::TILE))
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                    paint::icon(ui.painter(), r, Icon::Info, tokens.accent_fg);
                    ui.add(
                        egui::Label::new(
                            RichText::new(summary::behaviour(b)).font(font::body()).color(tokens.text),
                        )
                        .wrap(),
                    );
                });
            });
    }

    fn now_rows(&mut self, ui: &mut Ui, tokens: &Tokens, config: &Config) {
        let online = self.session.online();
        let status = self.daemon.status.clone();
        let (dot, state) = match &status {
            _ if !online => (tokens.text_faint, "Horalux isn't running.".to_owned()),
            Some(s) if s.paused => (tokens.warn, "Hidden until you show it again.".to_owned()),
            Some(s) if s.visible => (tokens.good, "On screen now.".to_owned()),
            Some(s) => {
                let next = s
                    .next_show_unix_ms
                    .and_then(chrono::DateTime::from_timestamp_millis)
                    .map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string());
                (
                    tokens.text_dim,
                    next.map_or("Not on screen right now.".to_owned(), |t| {
                        format!("Not on screen. Next at {t}.")
                    }),
                )
            }
            None => (tokens.text_faint, "Checking…".to_owned()),
        };
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(12.0, 20.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 4.0, dot);
            ui.label(RichText::new(state).font(font::body()).color(tokens.text));
        });
        ui.add_space(space::S);
        let paused = status.as_ref().is_some_and(|s| s.paused);
        ui.horizontal(|ui| {
            let ms = u64::try_from(config.behavior.duration.get().as_millis()).ok();
            let flash =
                widgets::button_enabled(ui, tokens, Kind::Secondary, Some(Icon::Flash), "Flash now", online)
                    .on_hover_text(format!(
                        "Show the clock now for {}",
                        summary::human(config.behavior.duration.get())
                    ));
            if flash.clicked() {
                self.send(Request::Flash { duration_ms: ms }, "flash the clock");
            }
            let (icon, text, req) = if paused {
                (Icon::Eye, "Show", Request::Show)
            } else {
                (Icon::EyeOff, "Hide", Request::Hide)
            };
            let tip = if paused {
                "Resume the clock"
            } else {
                "Hide the clock, including interval flashes, until you show it again"
            };
            if widgets::button_enabled(ui, tokens, Kind::Secondary, Some(icon), text, online)
                .on_hover_text(tip)
                .clicked()
            {
                self.send(req, if paused { "show the clock" } else { "hide the clock" });
            }
        });
        ui.add_space(space::S);
        ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
            widgets::caption(
                ui,
                tokens,
                "Tip: bind the commands horalux flash or horalux toggle to a keyboard shortcut in your desktop's settings.",
            );
        });
    }
}

/// A row of preset chips plus "Custom…" with a duration field.
#[allow(clippy::too_many_arguments)]
fn preset_row(
    ui: &mut Ui,
    tokens: &Tokens,
    label: &str,
    help: &str,
    key: &str,
    presets: &[(u64, &str)],
    unit_ms: u64,
    value: &mut Dur,
    custom: &mut bool,
    text: &mut String,
    range: std::ops::RangeInclusive<u64>,
) {
    let current_ms = u64::try_from(value.get().as_millis()).unwrap_or(0);
    let is_preset = presets.iter().any(|(v, _)| v * unit_ms == current_ms);
    if !is_preset {
        *custom = true;
    }
    let error = if *custom {
        parse_in_range(text, range.clone()).err().filter(|_| !text.trim().is_empty())
    } else {
        None
    };
    let help = error.as_deref().unwrap_or(help);
    setting_row(ui, tokens, label, help, Some(key), |ui| {
        ui.with_layout(Layout::left_to_right(Align::Center).with_main_wrap(true), |ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for (v, name) in presets {
                if widgets::chip(ui, tokens, name, !*custom && v * unit_ms == current_ms).clicked() {
                    *value = Dur::from_millis(v * unit_ms);
                    *custom = false;
                }
            }
            if widgets::chip(ui, tokens, "Custom", *custom).clicked() && !*custom {
                *custom = true;
                *text = value.to_string();
            }
            if *custom {
                if text.is_empty() {
                    *text = value.to_string();
                }
                let edit = ui.add(
                    egui::TextEdit::singleline(text)
                        .desired_width(70.0)
                        .font(font::mono())
                        .margin(Margin::symmetric(8, 6))
                        .hint_text("2m30s"),
                );
                if edit.changed()
                    && let Ok(d) = parse_in_range(text, range.clone())
                {
                    *value = d;
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_durations_are_checked() {
        assert_eq!(parse_in_range("2m30s", 10_000..=86_400_000), Ok(Dur::from_secs(150)));
        assert!(parse_in_range("5s", 10_000..=86_400_000).unwrap_err().contains("10 s"));
        assert!(parse_in_range("soon", 0..=10).is_err());
    }

    #[test]
    fn presets_are_within_limits() {
        for (s, _) in EVERY {
            assert!(limits::EVERY_SECS.contains(&s));
        }
        for (s, _) in DURATION {
            assert!(limits::DURATION_MS.contains(&(s * 1000)));
        }
        for (ms, _) in FADE {
            assert!(limits::FADE_MS.contains(&ms));
        }
    }
}
