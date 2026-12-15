//! The five pages. Each is an `impl HoraluxApp` block in its own module
//! with its own small UI state struct.

mod behaviour;
mod clock;
mod pattern;
mod position;
mod style;
mod system;

use eframe::egui::{self, Color32, Ui};
use horalux_core::config::Face;

pub use self::behaviour::BehaviourUi;
pub use self::clock::ClockUi;
pub use self::position::PositionUi;
pub use self::style::StyleUi;

use crate::app::HoraluxApp;
use crate::paint::{self, Icon};
use crate::theme::{Tokens, space};

/// Room the settings under the preview keep at least, in points.
const MIN_SETTINGS: f32 = 360.0;

/// Height of the fades where content scrolls out of view.
const FADE: f32 = 28.0;

/// Widest the settings column gets; wider windows leave a margin.
const MAX_CONTENT: f32 = 900.0;

/// A page of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// Face, format, time zone and language.
    Clock,
    /// Style gallery, font, colour, size, opacity.
    Style,
    /// Anchor, offset and monitor.
    Position,
    /// Always on screen or at intervals.
    Behaviour,
    /// Daemon status, start at login, files, about.
    System,
}

impl Page {
    /// Every page, in sidebar order.
    pub const ALL: [Self; 5] = [Self::Clock, Self::Style, Self::Position, Self::Behaviour, Self::System];

    /// Sidebar and title text.
    pub fn label(self) -> &'static str {
        match self {
            Self::Clock => "Clock",
            Self::Style => "Style",
            Self::Position => "Position",
            Self::Behaviour => "Behaviour",
            Self::System => "System",
        }
    }

    /// One line under the title.
    pub fn subtitle(self) -> &'static str {
        match self {
            Self::Clock => "What the clock shows: the face, the time and date format, the time zone.",
            Self::Style => "How it looks: pick a style, then fine-tune the font, colour and size.",
            Self::Position => "Where it sits on your screens. The clock never takes clicks.",
            Self::Behaviour => "When it is on screen: all the time, or for a moment at regular intervals.",
            Self::System => "The background clock, starting at login, files, and about Horalux.",
        }
    }

    /// Sidebar icon.
    pub fn icon(self) -> Icon {
        match self {
            Self::Clock => Icon::Clock,
            Self::Style => Icon::Style,
            Self::Position => Icon::Position,
            Self::Behaviour => Icon::Behaviour,
            Self::System => Icon::System,
        }
    }

    /// Stable id for the command line and the preferences file.
    pub fn id(self) -> &'static str {
        match self {
            Self::Clock => "clock",
            Self::Style => "style",
            Self::Position => "position",
            Self::Behaviour => "behaviour",
            Self::System => "system",
        }
    }

    /// Parse a page name.
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "clock" | "face" | "format" => Some(Self::Clock),
            "style" | "styles" | "look" | "appearance" => Some(Self::Style),
            "position" | "place" | "placement" => Some(Self::Position),
            "behaviour" | "behavior" | "when" => Some(Self::Behaviour),
            "system" | "about" | "status" => Some(Self::System),
            _ => None,
        }
    }

    /// Whether the preview stage sits above this page.
    fn has_stage(self) -> bool {
        matches!(self, Self::Clock | Self::Style | Self::Behaviour)
    }
}

impl HoraluxApp {
    /// The current page: the preview stage (where it helps) above a
    /// scrolling settings column.
    pub(crate) fn page_body(&mut self, ui: &mut Ui, tokens: &Tokens) {
        if self.page.has_stage() {
            // Tall faces (a dial, a dot grid) get a taller stage. The height
            // depends on the window and the face only, never on other
            // settings, so dragging a slider never moves the controls.
            let share = match self.session.draft().clock.face {
                Face::Analog | Face::Binary => 0.47,
                Face::Digital | Face::Word => 0.38,
            };
            // Short windows (a 1024×640 laptop): the settings keep at least
            // MIN_SETTINGS of room and the stage shrinks, down to a strip.
            let avail = ui.available_height();
            let target = (avail * share).min(avail - MIN_SETTINGS).clamp(100.0, 400.0);
            let h = ui.ctx().animate_value_with_time(egui::Id::unique("stage-height"), target, 0.2);
            self.stage(ui, tokens, h);
            ui.add_space(space::M);
        }
        // One scroll position per page: switching pages never lands in the
        // middle of another page's content.
        let output = egui::ScrollArea::vertical()
            .id_salt(("page-scroll", self.page.id()))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Leave room for the floating scroll bar on the right.
                let w = (ui.available_width() - 14.0).min(MAX_CONTENT);
                ui.set_max_width(w);
                match self.page {
                    Page::Clock => self.page_clock(ui, tokens),
                    Page::Style => self.page_style(ui, tokens),
                    Page::Position => self.page_position(ui, tokens),
                    Page::Behaviour => self.page_behaviour(ui, tokens),
                    Page::System => self.page_system(ui, tokens),
                }
                ui.add_space(space::L);
            });
        // Content scrolling under the stage or the action bar fades out
        // instead of being cut off.
        let view = output.inner_rect;
        let below = output.content_size.y - output.state.clamped_offset().y - view.height();
        let fade = |top: f32, from: Color32, to: Color32| {
            let r = egui::Rect::from_min_size(egui::pos2(view.left(), top), egui::vec2(view.width(), FADE));
            paint::gradient_rect(ui.painter(), r, [from, from, to, to]);
        };
        if below > 1.0 {
            fade(view.bottom() - FADE, Color32::TRANSPARENT, tokens.bg);
        }
        if output.state.clamped_offset().y > 1.0 {
            fade(view.top(), tokens.bg, Color32::TRANSPARENT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_round_trip_their_ids() {
        for page in Page::ALL {
            assert_eq!(Page::parse(page.id()), Some(page));
        }
        assert_eq!(Page::parse("Behavior"), Some(Page::Behaviour));
        assert_eq!(Page::parse("nope"), None);
    }
}
