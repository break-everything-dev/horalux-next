//! The System page: the background clock's status, start at login, the
//! files Horalux uses, this window's appearance, and about.

use eframe::egui::{self, Align, Layout, Rect, RichText, Sense, Ui, vec2};
use horalux_core::ipc::Request;
use horalux_core::paths;

use crate::app::HoraluxApp;
use crate::desktop;
use crate::paint::{self, Icon};
use crate::session::Link;
use crate::shell::ToastKind;
use crate::summary;
use crate::system::Task;
use crate::theme::{Appearance, Tokens, font, space};
use crate::widgets::{self, Kind, setting_row};

/// "7.8 MB".
pub fn memory(kib: u64) -> String {
    let mb = kib as f64 * 1024.0 / 1_000_000.0;
    if mb < 10.0 { format!("{mb:.1} MB") } else { format!("{mb:.0} MB") }
}

impl HoraluxApp {
    pub(crate) fn page_system(&mut self, ui: &mut Ui, tokens: &Tokens) {
        let ctx = ui.ctx().clone();
        widgets::section(ui, tokens, "Background clock", "", |ui| self.status_rows(ui, tokens, &ctx));
        widgets::section(ui, tokens, "Startup", "", |ui| {
            let busy = self.autostart_busy;
            let help = match self.autostart {
                Some(true) => "Starts with your desktop session",
                Some(false) => "Start it by hand, or from this window",
                None => "Checking…",
            };
            setting_row(ui, tokens, "Start at login", help, None, |ui| {
                if busy {
                    ui.spinner();
                } else {
                    let mut on = self.autostart.unwrap_or(false);
                    if widgets::switch(ui, tokens, &mut on).changed() {
                        self.run_task(&ctx, if on { Task::EnableAutostart } else { Task::DisableAutostart });
                    }
                }
            });
        });
        widgets::section(ui, tokens, "Files", "", |ui| {
            let config = paths::config_file();
            for (label, path, icon) in [
                ("Settings file", config.clone(), Icon::File),
                (
                    "Settings folder",
                    config.parent().map(std::path::Path::to_path_buf).unwrap_or_default(),
                    Icon::Folder,
                ),
                ("Your styles", paths::user_styles_dir(), Icon::Folder),
            ] {
                let is_file = icon == Icon::File;
                let shown = path.display().to_string();
                let home = std::env::var("HOME").unwrap_or_default();
                let shown = if !home.is_empty() && shown.starts_with(&home) {
                    format!("~{}", &shown[home.len()..])
                } else {
                    shown
                };
                setting_row(ui, tokens, label, &shown, None, |ui| {
                    let open = widgets::button(ui, tokens, Kind::Secondary, Some(icon), "Open")
                        .accessible_name(format!("Open {}", label.to_lowercase()));
                    let opened = || {
                        if is_file {
                            desktop::open_file(
                                &path,
                                "there is none yet; it is written the first time you apply a change",
                            )
                        } else {
                            desktop::open_folder(&path)
                        }
                    };
                    if open.clicked()
                        && let Err(e) = opened()
                    {
                        self.toast(format!("Couldn't open {label}: {e:#}"), ToastKind::Error);
                    }
                });
            }
            if self.session.online() {
                setting_row(
                    ui,
                    tokens,
                    "Edited the file by hand?",
                    "Load it into the running clock",
                    None,
                    |ui| {
                        if widgets::button(ui, tokens, Kind::Secondary, Some(Icon::Revert), "Reload")
                            .accessible_name("Reload the settings file")
                            .clicked()
                        {
                            self.send(Request::Reload, "reload the settings file");
                        }
                    },
                );
            }
        });
        widgets::section(ui, tokens, "This window", "", |ui| {
            setting_row(ui, tokens, "Appearance", "", None, |ui| {
                let mut a = self.appearance();
                let opts = [
                    (Appearance::Dark, "Dark"),
                    (Appearance::Light, "Light"),
                    (Appearance::System, "Follow system"),
                ];
                if widgets::segmented(ui, tokens, &opts, &mut a) {
                    self.set_appearance(&ctx, a);
                }
            });
        });
        widgets::section(ui, tokens, "About", "", |ui| self.about(ui, tokens));
    }

    fn status_rows(&mut self, ui: &mut Ui, tokens: &Tokens, ctx: &egui::Context) {
        let link = self.session.link().clone();
        let status = self.daemon.status.clone();
        let (dot, headline) = match (&link, &status) {
            (Link::Online { .. }, Some(s)) if s.paused => (tokens.warn, "Running, hidden".to_owned()),
            (Link::Online { .. }, _) => (tokens.good, "Running".to_owned()),
            (Link::Connecting { starting: true }, _) => (tokens.warn, "Starting…".to_owned()),
            (Link::Connecting { .. }, _) => (tokens.text_faint, "Connecting…".to_owned()),
            (Link::Offline { .. }, _) => (tokens.text_faint, "Not running".to_owned()),
        };
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(14.0, 24.0), Sense::hover());
            paint::radial_glow(ui.painter(), r.center(), 9.0, crate::theme::fade(dot, 0.35));
            ui.painter().circle_filled(r.center(), 4.5, dot);
            ui.label(RichText::new(headline).font(font::title()).color(tokens.text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if matches!(link, Link::Online { .. }) {
                    // Right to left: Stop ends up rightmost.
                    let idle = !self.daemon_busy;
                    if widgets::button_enabled(ui, tokens, Kind::Secondary, Some(Icon::Power), "Stop", idle)
                        .on_hover_text(
                            "Stop the clock. It starts again when you press Start Horalux, \
                             or at the next login if Start at login is on.",
                        )
                        .clicked()
                    {
                        self.run_task(ctx, Task::StopDaemon);
                    }
                    if widgets::button_enabled(
                        ui,
                        tokens,
                        Kind::Secondary,
                        Some(Icon::Revert),
                        "Restart",
                        idle,
                    )
                    .on_hover_text("Stop the clock and start it again, for example after an update.")
                    .clicked()
                    {
                        self.run_task(ctx, Task::RestartDaemon);
                    }
                }
                if !matches!(link, Link::Online { .. }) {
                    let starting = matches!(link, Link::Connecting { starting: true });
                    if widgets::button_enabled(
                        ui,
                        tokens,
                        Kind::Primary,
                        Some(Icon::Power),
                        "Start Horalux",
                        !starting,
                    )
                    .clicked()
                    {
                        self.retry(ctx);
                    }
                }
            });
        });
        ui.add_space(space::S);
        let Some(s) = status.filter(|_| matches!(link, Link::Online { .. })) else {
            let why = match &link {
                Link::Offline { reason } => reason.clone(),
                _ => String::new(),
            };
            widgets::caption(
                ui,
                tokens,
                format!(
                    "{why} The settings in this window are saved to the file and used when the clock starts."
                ),
            );
            return;
        };
        let uptime = summary::human(std::time::Duration::from_secs(s.uptime_secs.max(1)));
        let rows: Vec<(&str, String)> = vec![
            ("Version", format!("{} (process {})", s.version, s.pid)),
            (
                "Display",
                if s.environment.is_empty() {
                    s.backend.clone()
                } else {
                    format!("{} · {}", s.backend, s.environment)
                },
            ),
            (
                "On screen",
                if s.visible {
                    format!(
                        "Yes, on {}",
                        if s.showing_on.is_empty() {
                            "the screen".to_owned()
                        } else {
                            s.showing_on.join(", ")
                        }
                    )
                } else {
                    "Not right now".to_owned()
                },
            ),
            ("Memory", s.rss_kib.map_or("Unknown".to_owned(), memory)),
            ("Running for", uptime),
        ];
        egui::Grid::new("status").num_columns(2).spacing(vec2(space::XL, 6.0)).show(ui, |ui| {
            for (k, v) in rows {
                ui.label(RichText::new(k).font(font::body()).color(tokens.text_dim));
                ui.label(RichText::new(v).font(font::body()).color(tokens.text));
                ui.end_row();
            }
        });
        for w in &s.warnings {
            ui.add_space(space::XS);
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                paint::icon(ui.painter(), r, Icon::Warning, tokens.warn);
                ui.add(egui::Label::new(RichText::new(w).font(font::caption()).color(tokens.text)).wrap());
            });
        }
    }

    fn about(&mut self, ui: &mut Ui, tokens: &Tokens) {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(52.0, 52.0), Sense::hover());
            paint::logo(
                ui.painter(),
                Rect::from_center_size(r.center(), vec2(46.0, 46.0)),
                tokens.text,
                tokens.accent,
            );
            ui.add_space(space::S);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(
                    RichText::new(format!("Horalux {}", horalux_core::VERSION))
                        .font(font::title())
                        .color(tokens.text),
                );
                widgets::caption(
                    ui,
                    tokens,
                    "A modern on-screen clock for Linux and Windows. Free software under the MIT licence.",
                );
                widgets::caption(
                    ui,
                    tokens,
                    "This window uses DM Sans and DM Mono (SIL Open Font License 1.1).",
                );
                let url = "https://github.com/break-everything-dev/horalux";
                let link = ui
                    .link(RichText::new("github.com/break-everything-dev/horalux").font(font::caption()))
                    .on_hover_text(url);
                if link.clicked()
                    && let Err(e) = desktop::open_url(url)
                {
                    self.toast(format!("Couldn't open the link: {e:#}"), ToastKind::Error);
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_reads_well() {
        assert_eq!(memory(7_620), "7.8 MB");
        assert_eq!(memory(20_000), "20 MB");
    }
}
