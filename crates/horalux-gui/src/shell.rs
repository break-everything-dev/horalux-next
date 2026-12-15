//! The window's frame around the pages: sidebar, page header, the offline
//! banner, the action bar (Defaults · Revert · Apply, as in KDE System
//! Settings), toasts and the "unsaved changes" dialog.

use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Area, Color32, CornerRadius, Frame, Id, Layout, Margin, Order, Rect, RichText, Role,
    Sense, Stroke, Ui, WidgetInfo, pos2, vec2,
};

use crate::app::{Closing, HoraluxApp};
use crate::pages::Page;
use crate::paint::{self, Icon};
use crate::session::Link;
use crate::theme::{Tokens, fade, font, radius, space};
use crate::widgets::{self, Kind};

/// How long a toast stays.
pub const TOAST_TTL: Duration = Duration::from_secs(5);
/// Width of the sidebar.
const SIDE_WIDE: f32 = 212.0;
const SIDE_COMPACT: f32 = 68.0;
/// Below this window width the sidebar shows icons only.
const COMPACT_BELOW: f32 = 940.0;

/// Toast flavours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    /// Something worked or is worth knowing.
    Info,
    /// Something failed.
    Error,
}

/// A transient message at the bottom of the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    /// The message.
    pub text: String,
    /// Its flavour.
    pub kind: ToastKind,
    /// When it appeared.
    pub born: Instant,
}

/// The answer to "apply changes before closing?".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseChoice {
    /// Save, then close.
    Apply,
    /// Restore the saved settings on screen and close.
    Discard,
    /// Keep the window open.
    Cancel,
}

impl HoraluxApp {
    /// Lay out the whole window.
    pub(crate) fn layout(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let tokens = self.tokens;
        let compact = ctx.content_rect().width() < COMPACT_BELOW;
        egui::Panel::left("side")
            .exact_size(if compact { SIDE_COMPACT } else { SIDE_WIDE })
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(tokens.side).inner_margin(Margin {
                left: 10,
                right: 10,
                top: 16,
                bottom: 12,
            }))
            .show(ui, |ui| self.sidebar(ui, &tokens, compact));
        // The System page has nothing to apply: the bar appears there only
        // while changes made on other pages are unsaved (or being saved).
        let footer = self.page != Page::System || self.session.is_dirty() || self.session.is_saving();
        if footer {
            egui::Panel::bottom("actions")
                .show_separator_line(false)
                .frame(Frame::new().fill(tokens.bg).inner_margin(Margin {
                    left: 28,
                    right: 28,
                    top: 10,
                    bottom: 12,
                }))
                .show(ui, |ui| self.action_bar(ui, &tokens));
        }
        let margin = if compact { 20 } else { 28 };
        egui::CentralPanel::default()
            .frame(Frame::new().fill(tokens.bg).inner_margin(Margin {
                left: margin,
                right: margin,
                top: 20,
                bottom: 0,
            }))
            .show(ui, |ui| {
                self.header(ui, &tokens);
                self.banner(ui, &tokens);
                self.page_body(ui, &tokens);
            });
        self.toasts(&ctx, &tokens);
        if self.closing == Closing::Asking {
            self.close_dialog(&ctx, &tokens);
        }
    }

    fn sidebar(&mut self, ui: &mut Ui, tokens: &Tokens, compact: bool) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
        let mark = if compact {
            Rect::from_center_size(rect.center(), vec2(30.0, 30.0))
        } else {
            Rect::from_min_size(pos2(rect.left() + 8.0, rect.center().y - 14.0), vec2(28.0, 28.0))
        };
        paint::logo(ui.painter(), mark, tokens.text, tokens.accent);
        if !compact {
            ui.painter().text(
                pos2(mark.right() + 10.0, rect.center().y),
                Align2::LEFT_CENTER,
                "Horalux",
                egui::FontId::new(19.0, crate::theme::display()),
                tokens.text,
            );
        }
        ui.add_space(space::XL);
        let pages = egui::UiBuilder::new().accessibility_role(Role::TabList).accessibility_label("Pages");
        ui.scope_builder(pages, |ui| {
            for page in Page::ALL {
                let r = widgets::nav_item(ui, tokens, page.icon(), page.label(), self.page == page, compact);
                if r.clicked() {
                    self.page = page;
                }
                ui.add_space(2.0);
            }
        });
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| self.connection_status(ui, tokens, compact));
    }

    fn connection_status(&self, ui: &mut Ui, tokens: &Tokens, compact: bool) {
        let (dot, title, detail) = match self.session.link() {
            Link::Online { version } => {
                let backend =
                    self.daemon.status.as_ref().map(|s| s.backend.clone()).filter(|b| !b.is_empty());
                let detail = match backend {
                    Some(b) => format!("{version} · {b}"),
                    None => format!("Version {version}"),
                };
                (tokens.good, "Clock running", detail)
            }
            Link::Connecting { starting: true } => (tokens.warn, "Starting", "One moment…".to_owned()),
            Link::Connecting { starting: false } => (tokens.text_faint, "Connecting", String::new()),
            Link::Offline { .. } => (tokens.text_faint, "Not running", "Editing the file".to_owned()),
        };
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
        let spoken = if detail.is_empty() { title.to_owned() } else { format!("{title}, {detail}") };
        response.widget_info(|| WidgetInfo::labeled(Role::Status, true, &spoken));
        let dot_pos = if compact { rect.center() } else { pos2(rect.left() + 14.0, rect.center().y) };
        if dot == tokens.good {
            paint::radial_glow(ui.painter(), dot_pos, 10.0, fade(dot, 0.4));
        }
        ui.painter().circle_filled(dot_pos, 4.0, dot);
        if compact {
            response.on_hover_text(format!("{title}. {detail}"));
            return;
        }
        let p = ui.painter();
        p.text(
            pos2(rect.left() + 28.0, rect.center().y - 8.0),
            Align2::LEFT_CENTER,
            title,
            font::label_small(),
            tokens.text,
        );
        p.text(
            pos2(rect.left() + 28.0, rect.center().y + 9.0),
            Align2::LEFT_CENTER,
            detail,
            font::caption(),
            tokens.text_dim,
        );
    }

    fn header(&mut self, ui: &mut Ui, tokens: &Tokens) {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new(self.page.label()).font(font::heading()).color(tokens.text));
            ui.label(RichText::new(self.page.subtitle()).font(font::body()).color(tokens.text_dim));
        });
        ui.add_space(space::L);
    }

    fn banner(&mut self, ui: &mut Ui, tokens: &Tokens) {
        let (title, body, retry) = match self.session.link() {
            Link::Offline { reason } => {
                let reason =
                    if reason.contains("isn't running") { String::new() } else { format!("{reason} ") };
                (
                    "Horalux isn't running",
                    format!(
                        "{reason}You can keep editing: Apply saves to the settings file, and the clock uses it when it starts."
                    ),
                    true,
                )
            }
            Link::Connecting { starting: true } => (
                "Starting Horalux…",
                "The clock will follow your changes as soon as it is up.".to_owned(),
                false,
            ),
            _ => return,
        };
        let ctx = ui.ctx().clone();
        Frame::new()
            .fill(fade(tokens.warn, if tokens.dark { 0.12 } else { 0.10 }))
            .stroke(Stroke::new(1.0_f32, fade(tokens.warn, 0.45)))
            .corner_radius(CornerRadius::same(radius::CARD))
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                let spoken = format!("{title}. {body}");
                let status =
                    egui::UiBuilder::new().accessibility_role(Role::Status).accessibility_label(spoken);
                ui.set_width(ui.available_width());
                ui.scope_builder(status, |ui| {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                        if retry {
                            paint::icon(ui.painter(), r, Icon::Warning, tokens.warn);
                        } else {
                            ui.put(r, egui::Spinner::new().size(16.0).color(tokens.warn));
                        }
                        ui.add_space(4.0);
                        let text_w = ui.available_width() - if retry { 110.0 } else { 0.0 };
                        ui.allocate_ui_with_layout(vec2(text_w, 0.0), Layout::top_down(Align::Min), |ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(RichText::new(title).font(font::label()).color(tokens.text));
                            widgets::caption(ui, tokens, body);
                        });
                        if retry {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if widgets::button(ui, tokens, Kind::Secondary, Some(Icon::Power), "Retry")
                                    .clicked()
                                {
                                    self.retry(&ctx);
                                }
                            });
                        }
                    })
                });
            });
        ui.add_space(space::L);
    }

    fn action_bar(&mut self, ui: &mut Ui, tokens: &Tokens) {
        let dirty = self.session.is_dirty();
        let saving = self.session.is_saving();
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(rect, 0.0, tokens.line);
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let r = widgets::button(ui, tokens, Kind::Quiet, Some(Icon::Revert), "Defaults")
                .on_hover_text("Load the default settings (nothing changes until you apply)");
            if r.clicked() {
                self.load_defaults();
            }
            ui.add_space(space::S);
            self.save_state(ui, tokens, dirty, saving);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let apply = widgets::button_enabled(
                    ui,
                    tokens,
                    Kind::Primary,
                    Some(Icon::Check),
                    "Apply",
                    dirty && !saving,
                )
                .on_hover_text("Save these settings (Ctrl+S)");
                if apply.clicked() {
                    self.apply();
                    // The status on the left was drawn before this click: show "Saved" now.
                    ui.ctx().request_repaint();
                }
                let revert = widgets::button_enabled(ui, tokens, Kind::Secondary, None, "Revert", dirty)
                    .on_hover_text("Go back to the saved settings");
                if revert.clicked() {
                    self.revert();
                }
            });
        });
    }

    fn save_state(&mut self, ui: &mut Ui, tokens: &Tokens, dirty: bool, saving: bool) {
        let now = Instant::now();
        let recently_saved = self.saved_at.is_some_and(|t| now.duration_since(t) < Duration::from_secs(3));
        let (color, text) = if saving {
            (tokens.text_dim, "Saving…".to_owned())
        } else if dirty && self.session.online() {
            (tokens.warn, "Unsaved changes · showing on screen".to_owned())
        } else if dirty {
            (tokens.warn, "Unsaved changes".to_owned())
        } else if recently_saved {
            if let Some(t) = self.saved_at {
                ui.ctx().request_repaint_after(Duration::from_secs(3).saturating_sub(now.duration_since(t)));
            }
            (tokens.good, "Saved".to_owned())
        } else {
            return;
        };
        let (r, _) = ui.allocate_exact_size(vec2(10.0, 20.0), Sense::hover());
        ui.painter().circle_filled(r.center(), 3.5, color);
        ui.label(RichText::new(text).font(font::caption()).color(tokens.text_dim));
    }

    fn toasts(&mut self, ctx: &egui::Context, tokens: &Tokens) {
        let now = Instant::now();
        self.toasts.retain(|t| now.duration_since(t.born) < TOAST_TTL);
        if self.toasts.is_empty() {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(100));
        let mut dismiss = None;
        Area::new(Id::unique("toasts"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -76.0))
            .interactable(true)
            .show(ctx, |ui| {
                ui.set_max_width(520.0);
                for (i, toast) in self.toasts.iter().enumerate() {
                    let age = now.duration_since(toast.born).as_secs_f32();
                    let left = TOAST_TTL.as_secs_f32() - age;
                    let alpha = (age / 0.15).min(1.0).min(left / 0.4).clamp(0.0, 1.0);
                    let (accent, icon) = match toast.kind {
                        ToastKind::Info => (tokens.good, Icon::Check),
                        ToastKind::Error => (tokens.bad, Icon::Warning),
                    };
                    let fill = if tokens.dark { tokens.raised } else { Color32::WHITE };
                    Frame::new()
                        .fill(fade(fill, alpha))
                        .stroke(Stroke::new(1.0_f32, fade(tokens.line, alpha)))
                        .corner_radius(CornerRadius::same(radius::CARD))
                        .inner_margin(Margin::symmetric(14, 10))
                        .shadow(egui::Shadow {
                            offset: [0, 6],
                            blur: 20,
                            spread: 0,
                            color: Color32::from_black_alpha((80.0 * alpha) as u8),
                        })
                        .show(ui, |ui| {
                            let role =
                                if toast.kind == ToastKind::Error { Role::Alert } else { Role::Status };
                            let alert = egui::UiBuilder::new()
                                .accessibility_role(role)
                                .accessibility_label(&toast.text);
                            ui.scope_builder(alert, |ui| {
                                ui.horizontal(|ui| {
                                    let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                                    paint::icon(ui.painter(), r, icon, fade(accent, alpha));
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&toast.text)
                                                .font(font::body())
                                                .color(fade(tokens.text, alpha)),
                                        )
                                        .wrap(),
                                    );
                                    if widgets::small_icon_button(ui, tokens, Icon::Close, "Dismiss")
                                        .clicked()
                                    {
                                        dismiss = Some(i);
                                    }
                                })
                            });
                        });
                    ui.add_space(space::S);
                }
            });
        if let Some(i) = dismiss {
            self.toasts.remove(i);
        }
    }

    fn close_dialog(&mut self, ctx: &egui::Context, tokens: &Tokens) {
        let mut choice = None;
        let modal = egui::Modal::new(Id::unique("unsaved"))
            .backdrop_color(Color32::from_black_alpha(if tokens.dark { 150 } else { 110 }))
            .frame(
                Frame::new()
                    .fill(tokens.surface)
                    .stroke(Stroke::new(1.0_f32, tokens.line))
                    .corner_radius(CornerRadius::same(radius::CARD))
                    .inner_margin(Margin::same(22)),
            );
        let response = modal.show(ctx, |ui| {
            ui.set_width(420.0);
            // The dialog's name for screen readers.
            let id = ui.unique_id();
            ui.ctx().accesskit_node_builder(id, |node| node.set_label("Apply your changes?"));
            ui.label(RichText::new("Apply your changes?").font(font::title()).color(tokens.text));
            ui.add_space(space::XS);
            widgets::caption(
                ui,
                tokens,
                "This window has unsaved changes. Apply them, or discard them and put the saved settings back on screen.",
            );
            ui.add_space(space::L);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::button(ui, tokens, Kind::Primary, Some(Icon::Check), "Apply").clicked() {
                    choice = Some(CloseChoice::Apply);
                }
                if widgets::button(ui, tokens, Kind::Secondary, None, "Discard").clicked() {
                    choice = Some(CloseChoice::Discard);
                }
                if widgets::button(ui, tokens, Kind::Quiet, None, "Cancel").clicked() {
                    choice = Some(CloseChoice::Cancel);
                }
            });
        });
        if response.should_close() && choice.is_none() {
            choice = Some(CloseChoice::Cancel);
        }
        if let Some(choice) = choice {
            self.close_choice(choice);
            if self.closing == Closing::Confirmed {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}
