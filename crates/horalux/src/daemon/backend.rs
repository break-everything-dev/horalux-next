//! The two seams between the daemon and the outside world: a [`Painter`]
//! (configuration + time in, [`Frame`] out) and a [`Display`] (frames on
//! screen). The daemon logic only sees these traits, so it is tested with
//! the stand-ins below (unit tests); `integration.rs` provides the real ones
//! on top of `horalux-render` and `horalux-platform`.

use horalux_core::config::{Config, Position};
use horalux_core::frame::{Frame, Scale};
use horalux_core::output::OutputInfo;
use horalux_core::style::Style;
use jiff::Timestamp;

/// Renders the clock.
pub trait Painter {
    /// Rebuild for a new configuration and its already resolved `style`
    /// (accent and overrides applied: no I/O happens here); returns
    /// warnings for the user (an invalid pattern ...).
    fn configure(&mut self, config: &Config, style: Style) -> Vec<String>;

    /// The picture at `now`, at `scale`.
    fn render(&mut self, now: Timestamp, scale: Scale) -> Frame;

    /// Whether the current picture uses the desktop's accent colour (then
    /// the daemon watches for accent changes and calls `configure` again).
    fn uses_accent(&self) -> bool {
        false
    }

    /// Drop caches (fonts, layers, buffers) while nothing is shown; the next
    /// render builds them again.
    fn trim(&mut self) {}
}

/// Something the display wants the daemon to know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DisplayEvent {
    /// Present again (scale changed, a surface was closed ...).
    Repaint,
    /// Monitors changed: present again and tell subscribers.
    OutputsChanged,
    /// The display connection is gone: exit with status 75.
    Lost(String),
}

/// Shows frames on screen.
pub trait Display {
    /// Show (or update) the clock at `position`; `render` is called once per
    /// distinct output scale.
    fn present(&mut self, position: &Position, render: &mut dyn FnMut(Scale) -> Frame);
    /// Multiply what is shown by `opacity` (fades), without rendering.
    fn set_opacity(&mut self, opacity: f32);
    /// Remove every surface (memory is returned).
    fn hide(&mut self);
    /// Outputs currently showing the clock.
    fn showing_on(&self) -> Vec<String>;
    /// Every monitor.
    fn outputs(&self) -> Vec<OutputInfo>;
    /// `layer-shell`, `x11`, `xwayland` or `none`.
    fn backend(&self) -> String;
    /// A short description of the session (compositor or window manager).
    fn environment(&self) -> String;
}

/// The display while the connection is being re-established: shows nothing.
#[derive(Debug, Default)]
pub struct Detached;

impl Display for Detached {
    fn present(&mut self, _position: &Position, _render: &mut dyn FnMut(Scale) -> Frame) {}
    fn set_opacity(&mut self, _opacity: f32) {}
    fn hide(&mut self) {}
    fn showing_on(&self) -> Vec<String> {
        Vec::new()
    }
    fn outputs(&self) -> Vec<OutputInfo> {
        Vec::new()
    }
    fn backend(&self) -> String {
        "none (reconnecting)".into()
    }
    fn environment(&self) -> String {
        "the display connection was lost".into()
    }
}

/// A display that shows nothing but records what it would show (unit tests;
/// shared so the test can look at it while the daemon owns it).
#[cfg(test)]
#[derive(Debug, Default)]
pub struct NullDisplay {
    /// Whether a surface "exists".
    pub visible: bool,
    /// The last opacity set.
    pub opacity: f32,
    /// Number of `present` calls.
    pub presents: u64,
    /// Size of the last frame.
    pub last_size: (u32, u32),
    /// How often the daemon tried to open the display again.
    pub reopen_attempts: usize,
    /// How many of those attempts fail.
    pub reopen_failures: usize,
}

#[cfg(test)]
impl Display for std::rc::Rc<std::cell::RefCell<NullDisplay>> {
    fn present(&mut self, _position: &Position, render: &mut dyn FnMut(Scale) -> Frame) {
        let frame = render(Scale::ONE);
        let mut d = self.borrow_mut();
        d.last_size = (frame.width(), frame.height());
        d.visible = !frame.is_empty();
        d.presents += 1;
    }

    fn set_opacity(&mut self, opacity: f32) {
        self.borrow_mut().opacity = opacity;
    }

    fn hide(&mut self) {
        self.borrow_mut().visible = false;
    }

    fn showing_on(&self) -> Vec<String> {
        if self.borrow().visible { vec!["HEADLESS-1".into()] } else { Vec::new() }
    }

    fn outputs(&self) -> Vec<OutputInfo> {
        vec![OutputInfo {
            name: "HEADLESS-1".into(),
            description: "headless".into(),
            width: 1920,
            height: 1080,
            scale: 1.0,
            primary: true,
            ..OutputInfo::default()
        }]
    }

    fn backend(&self) -> String {
        "none".into()
    }

    fn environment(&self) -> String {
        "headless (no display)".into()
    }
}

/// A painter that draws a plain translucent box sized after the clock's
/// text: enough to exercise the daemon without fonts (unit tests).
#[cfg(test)]
#[derive(Debug, Default)]
pub struct BoxPainter {
    formatter: Option<horalux_core::format::Formatter>,
}

#[cfg(test)]
impl Painter for BoxPainter {
    fn configure(&mut self, config: &Config, _style: Style) -> Vec<String> {
        let pattern = horalux_core::format::pattern_for(&config.clock);
        self.formatter = Some(horalux_core::format::Formatter::new(&pattern, &config.clock));
        Vec::new()
    }

    fn render(&mut self, now: Timestamp, scale: Scale) -> Frame {
        let text = self.formatter.as_ref().map(|f| f.format(now)).unwrap_or_default();
        let lines = u32::try_from(text.lines().count().max(1)).unwrap_or(1);
        let chars = u32::try_from(text.lines().map(|l| l.chars().count()).max().unwrap_or(1)).unwrap_or(1);
        let s = scale.as_f64();
        let px = |v: u32| -> u32 {
            // Small positive values: the cast cannot truncate meaningfully.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let p = (f64::from(v) * s).round() as u32;
            p.max(1)
        };
        let mut frame = Frame::new(px(chars * 20 + 24), px(lines * 40 + 16), scale);
        // 50 % black, premultiplied.
        frame.pixels_mut().fill(0x8000_0000);
        frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stand_ins_behave() {
        let mut p = BoxPainter::default();
        p.configure(&Config::default(), Style::default());
        let mut d = std::rc::Rc::new(std::cell::RefCell::new(NullDisplay::default()));
        let now = Timestamp::now();
        d.present(&Position::default(), &mut |s| p.render(now, s));
        assert!(d.borrow().visible);
        assert_eq!(d.showing_on(), ["HEADLESS-1"]);
        let size = d.borrow().last_size;
        assert!(size.0 > 24 && size.1 > 16);
        d.hide();
        assert!(d.showing_on().is_empty());
        let big = p.render(now, Scale::from_f64(2.0));
        assert!(big.width() > size.0);
    }
}
