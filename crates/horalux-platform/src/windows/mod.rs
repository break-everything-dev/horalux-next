//! The Windows backend: click-through layered windows ([`window`]) on the
//! monitors Windows reports ([`monitors`]), kept in their place among other
//! windows ([`stack`]), driven by the daemon's one thread ([`system`]), which
//! also serves its sockets ([`sockets`]).

mod monitors;
mod sockets;
mod stack;
pub mod system;
mod window;

use std::rc::Rc;
use std::time::Duration;

use horalux_core::frame::{Frame, Scale};
use horalux_core::output::OutputInfo;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};

use self::monitors::Monitor;
use self::stack::Watch;
use self::window::OsdWindow;
use crate::env::{EnvironmentInfo, SessionType};
use crate::error::PlatformError;
use crate::event::PlatformEvent;
use crate::geometry::place_on;
use crate::options::{Stacking, Target};
use crate::select::{Selection, select};

/// After windows changed places, look once more when they have settled.
const SETTLE: Duration = Duration::from_millis(400);

/// State of the Windows backend.
#[derive(Debug)]
pub(crate) struct WinBackend {
    monitors: Vec<Monitor>,
    windows: Vec<OsdWindow>,
    opacity: u8,
    stacking: Stacking,
    watch: Option<Watch>,
    events: Vec<PlatformEvent>,
}

impl WinBackend {
    /// Look at the monitors.
    ///
    /// # Errors
    ///
    /// [`PlatformError::NoDisplay`] when there is none (a session without a
    /// desktop).
    pub(crate) fn connect() -> Result<Self, PlatformError> {
        // Real pixels on every monitor, instead of a picture that Windows
        // enlarges. Fails if it was chosen already, which is just as good.
        // SAFETY: a constant argument.
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let monitors = monitors::query();
        if monitors.is_empty() {
            return Err(PlatformError::NoDisplay);
        }
        // Monitor changes are announced to it, also while no clock is shown.
        system::control_window();
        Ok(Self {
            monitors,
            windows: Vec::new(),
            opacity: u8::MAX,
            stacking: Stacking::default(),
            watch: None,
            events: Vec::new(),
        })
    }

    /// Something happened on the display side.
    pub(crate) fn dispatch(&mut self) {
        let news = system::take_display_news();
        if news.outputs {
            let now = monitors::query();
            if now != self.monitors {
                self.monitors = now;
                self.events.push(PlatformEvent::OutputsChanged);
            }
        }
        if (news.restack || news.settled) && !self.windows.is_empty() {
            stack::restack(&self.windows, self.stacking);
            if news.restack {
                system::look_again(SETTLE);
            }
        }
    }

    pub(crate) fn take_events(&mut self) -> Vec<PlatformEvent> {
        std::mem::take(&mut self.events)
    }

    pub(crate) fn outputs(&self) -> Vec<OutputInfo> {
        self.monitors.iter().map(|m| m.info.clone()).collect()
    }

    pub(crate) fn environment(&self) -> EnvironmentInfo {
        environment()
    }

    pub(crate) fn present(&mut self, target: &Target, render: &mut dyn FnMut(Scale) -> Frame) {
        let wanted = match select(&target.output, &self.outputs(), false) {
            Selection::Outputs(v) => v,
            Selection::CompositorChoice => vec![0],
        };
        let mut frames: Vec<(Scale, Rc<Frame>)> = Vec::new();
        let mut before = std::mem::take(&mut self.windows);
        for m in wanted.into_iter().filter_map(|i| self.monitors.get(i)) {
            let scale = Scale::from_f64(m.info.scale);
            let frame = match frames.iter().find(|(s, _)| *s == scale) {
                Some((_, f)) => Rc::clone(f),
                None => {
                    let f = Rc::new(render(scale));
                    frames.push((scale, Rc::clone(&f)));
                    f
                }
            };
            if frame.is_empty() {
                continue;
            }
            let Some((shown, pos)) = place_on(&frame, target, m.info.scale, m.px) else { continue };
            let window = match before.iter().position(|w| w.monitor == m.info.name) {
                Some(i) => Ok(before.swap_remove(i)),
                None => OsdWindow::create(&m.info.name),
            };
            let updated = window.and_then(|mut w| {
                w.monitor_px = m.px;
                w.update(shown, pos, self.opacity).map(|()| w)
            });
            match updated {
                Ok(w) => self.windows.push(w),
                Err(e) => tracing::warn!("cannot show the clock on {}: {e}", m.info.name),
            }
        }
        // Windows of monitors that no longer show the clock.
        drop(before);
        if self.windows.is_empty() {
            self.watch = None;
        } else if self.watch.is_none() || self.stacking != target.stacking {
            // Only one at a time: both would use the same announcement window.
            self.watch = None;
            self.watch = Some(Watch::start(target.stacking));
        }
        self.stacking = target.stacking;
        stack::restack(&self.windows, self.stacking);
    }

    pub(crate) fn set_opacity(&mut self, opacity: f32) {
        // Clamped to 0..=255 first, so the cast is exact.
        self.opacity = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
        for w in &mut self.windows {
            if let Err(e) = w.set_opacity(self.opacity) {
                tracing::debug!("cannot fade the clock on {}: {e}", w.monitor);
            }
        }
    }

    pub(crate) fn hide(&mut self) {
        self.windows = Vec::new();
        self.watch = None;
    }

    pub(crate) fn showing_on(&self) -> Vec<String> {
        self.windows.iter().map(|w| w.monitor.clone()).collect()
    }
}

/// What `horalux doctor` and the daemon's status say about the session.
pub(crate) fn environment() -> EnvironmentInfo {
    EnvironmentInfo {
        session: Some(SessionType::Windows),
        desktop: Some(windows_version()),
        backend: Some("windows"),
        desktop_layer: Some("above the desktop icons, below every window"),
        ..EnvironmentInfo::default()
    }
}

/// `Windows 11 (build 26100)`.
fn windows_version() -> String {
    let build = windows_registry::LOCAL_MACHINE
        .open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
        .and_then(|k| k.get_string("CurrentBuild"));
    match build {
        // The registry (like much else) still says "Windows 10" on 11.
        Ok(b) => {
            let eleven = b.trim().parse::<u32>().is_ok_and(|n| n >= 22_000);
            format!("Windows {} (build {})", if eleven { "11" } else { "10" }, b.trim())
        }
        Err(_) => "Windows".into(),
    }
}
