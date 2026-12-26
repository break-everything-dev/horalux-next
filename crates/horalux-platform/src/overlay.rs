//! [`Overlay`]: the backend-independent facade and its calloop glue.
//!
//! The backend state lives in an `Rc<RefCell<Shared>>` shared between the
//! `Overlay` (owned by the daemon's loop data `D`) and the calloop source
//! callbacks. Callbacks borrow it only to process display-server input and
//! *queue* [`PlatformEvent`]s; the borrow is released before `on_event` runs,
//! so `on_event` may call any `Overlay` method. Events queued by `Overlay`
//! methods themselves (rare: a lost connection noticed while presenting) are
//! delivered from the loop through a calloop `Ping`, never re-entrantly.
//!
//! While someone drags a window on X11, the server reports every step of
//! the move (about 60 a second), and none of them matters to the clock. After
//! a batch with nothing but moves, the connection is not read for
//! [`MOVE_PAUSE`]; a calloop timer turns it back on and everything that
//! arrived meanwhile (a window raised above the clock, say) is handled in one
//! go. That caps the wake-ups during a drag at about 10 a second, at the cost
//! of reacting up to 100 ms late to what happens right after a move.
//!
//! On Windows there is no connection to read: messages reach the thread's
//! queue, and `windows::system` wakes the overlay through a `Ping`.

#[cfg(unix)]
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt;
use std::rc::Rc;
#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
use calloop::generic::Generic;
use calloop::ping::{Ping, make_ping};
#[cfg(unix)]
use calloop::timer::{TimeoutAction, Timer};
#[cfg(unix)]
use calloop::{Interest, Mode};
use calloop::{LoopHandle, PostAction, RegistrationToken};
use horalux_core::frame::{Frame, Scale};
use horalux_core::output::OutputInfo;

use crate::env::EnvironmentInfo;
#[cfg(unix)]
use crate::env::{Resolved, resolve};
use crate::error::PlatformError;
use crate::event::PlatformEvent;
use crate::headless::Headless;
use crate::options::{BackendChoice, OverlayOptions, Target};
#[cfg(unix)]
use crate::wayland::WlBackend;
#[cfg(windows)]
use crate::windows::{WinBackend, system};
#[cfg(unix)]
use crate::x11::X11Backend;

/// How long the display connection is left unread after a batch of events
/// that only moved windows (see the module docs).
#[cfg(unix)]
pub(crate) const MOVE_PAUSE: Duration = Duration::from_millis(100);

/// The running backend.
pub(crate) enum Backend {
    Headless(Box<Headless>),
    #[cfg(unix)]
    Wayland(Box<WlBackend>),
    #[cfg(unix)]
    X11(Box<X11Backend>),
    #[cfg(windows)]
    Windows(Box<WinBackend>),
}

/// State shared between the [`Overlay`] and its event sources.
pub(crate) struct Shared {
    backend: Backend,
    events: VecDeque<PlatformEvent>,
    /// The connection is gone; every call is a no-op from now on.
    lost: bool,
}

impl Shared {
    /// Move the backend's pending events to the delivery queue.
    fn collect(&mut self) {
        let new = match &mut self.backend {
            Backend::Headless(_) => Vec::new(),
            #[cfg(unix)]
            Backend::Wayland(b) => b.take_events(),
            #[cfg(unix)]
            Backend::X11(b) => b.take_events(),
            #[cfg(windows)]
            Backend::Windows(b) => b.take_events(),
        };
        for ev in new {
            if matches!(ev, PlatformEvent::ConnectionLost { .. }) {
                if self.lost {
                    continue;
                }
                self.lost = true;
            }
            // Coalesce repeats of the same notification.
            if !matches!(ev, PlatformEvent::ConnectionLost { .. }) && self.events.contains(&ev) {
                continue;
            }
            self.events.push_back(ev);
        }
    }

    /// There is input from the display: process it. `Remove` once the
    /// connection is lost (a dead socket would otherwise wake us forever),
    /// `Disable` to pause after a batch of window moves (X11).
    fn readable(&mut self) -> PostAction {
        #[cfg_attr(windows, allow(unused_mut))]
        let mut pause = false;
        if !self.lost {
            match &mut self.backend {
                Backend::Headless(_) => {}
                #[cfg(unix)]
                Backend::Wayland(b) => b.dispatch(),
                #[cfg(unix)]
                Backend::X11(b) => {
                    b.dispatch();
                    pause = b.take_only_moves();
                }
                #[cfg(windows)]
                Backend::Windows(b) => b.dispatch(),
            }
            self.collect();
        }
        if self.lost {
            PostAction::Remove
        } else if pause && self.events.is_empty() {
            PostAction::Disable
        } else {
            PostAction::Continue
        }
    }
}

type Callback<D> = Rc<RefCell<dyn FnMut(PlatformEvent, &mut D)>>;

/// Hand queued events to the daemon, one at a time, without holding a borrow
/// of the shared state while `on_event` runs.
fn deliver<D>(shared: &Rc<RefCell<Shared>>, on_event: &Callback<D>, data: &mut D) {
    loop {
        let next = match shared.try_borrow_mut() {
            Ok(mut s) => s.events.pop_front(),
            Err(_) => return,
        };
        let Some(ev) = next else { return };
        match on_event.try_borrow_mut() {
            Ok(mut f) => f(ev, data),
            Err(_) => {
                // Only possible if `on_event` dispatched the loop itself;
                // keep the event for the next wake-up.
                if let Ok(mut s) = shared.try_borrow_mut() {
                    s.events.push_front(ev);
                }
                return;
            }
        }
    }
}

/// The on-screen clock's surfaces: one click-through overlay per selected
/// output, fed with [`Frame`]s, driven by the daemon's calloop event loop.
///
/// * Every surface is **always click-through** (empty input region) and
///   never takes keyboard focus; there is no way to turn that off.
/// * Nothing runs between calls: no timers, no frame callbacks, no polling.
///   The display connection is a calloop source that only wakes the loop
///   when the display server has something to say.
/// * Dropping the `Overlay` removes its sources from the loop and closes the
///   display connection (all surfaces disappear).
///
/// ```no_run
/// use horalux_platform::calloop::EventLoop;
/// use horalux_platform::{Overlay, OverlayOptions, PlatformEvent, Target};
/// use horalux_core::frame::{Frame, Scale};
///
/// struct Daemon { overlay: Option<Overlay>, exit: Option<i32> }
/// let mut event_loop: EventLoop<'static, Daemon> = EventLoop::try_new()?;
/// let overlay = Overlay::new(&event_loop.handle(), OverlayOptions::default(), |ev, d: &mut Daemon| {
///     match ev {
///         PlatformEvent::ConnectionLost { .. } => d.exit = Some(75),
///         _ => { /* re-present */ }
///     }
/// })?;
/// let mut daemon = Daemon { overlay: Some(overlay), exit: None };
/// let target = Target::default();
/// if let Some(o) = daemon.overlay.as_mut() {
///     o.present(&target, &mut |scale: Scale| Frame::new(200, 60, scale));
/// }
/// event_loop.dispatch(None, &mut daemon)?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct Overlay {
    shared: Rc<RefCell<Shared>>,
    wake: Ping,
    unregister: Option<Box<dyn FnOnce()>>,
    name: &'static str,
}

impl fmt::Debug for Overlay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Overlay").field("backend", &self.name).finish_non_exhaustive()
    }
}

impl Overlay {
    /// Connect to the display server chosen by `opts.backend` and register
    /// the connection with the event loop behind `handle`.
    ///
    /// `on_event` is called from the loop for every [`PlatformEvent`]; it
    /// gets the loop's data, so it can reach the `Overlay` the daemon owns
    /// and call any method on it.
    ///
    /// # Errors
    ///
    /// [`PlatformError::NoDisplay`] when no display server is reachable,
    /// [`PlatformError::Unsupported`] when the requested backend cannot work
    /// here, or a connection / event-loop error.
    pub fn new<D: 'static>(
        handle: &LoopHandle<'static, D>,
        opts: OverlayOptions,
        on_event: impl FnMut(PlatformEvent, &mut D) + 'static,
    ) -> Result<Self, PlatformError> {
        let backend = open_backend(&opts)?;
        let name = backend_name(&backend);
        tracing::info!("platform backend: {name}");
        let shared = Rc::new(RefCell::new(Shared { backend, events: VecDeque::new(), lost: false }));
        let on_event: Callback<D> = Rc::new(RefCell::new(on_event));
        let loop_err = |e: calloop::InsertError<_>| PlatformError::EventLoop(e.error.to_string());

        let mut tokens: Vec<RegistrationToken> = Vec::new();
        let (wake, ping_source) = make_ping().map_err(|e| PlatformError::EventLoop(e.to_string()))?;
        let (sh, cb) = (Rc::clone(&shared), Rc::clone(&on_event));
        tokens.push(
            handle
                .insert_source(ping_source, move |(), (), data| deliver(&sh, &cb, data))
                .map_err(loop_err)?,
        );

        #[cfg(windows)]
        if matches!(shared.borrow().backend, Backend::Windows(_)) {
            let (ping, source) = make_ping().map_err(|e| PlatformError::EventLoop(e.to_string()))?;
            let (sh, cb) = (Rc::clone(&shared), Rc::clone(&on_event));
            let token = handle.insert_source(source, move |(), (), data| {
                if let Ok(mut s) = sh.try_borrow_mut() {
                    s.readable();
                }
                deliver(&sh, &cb, data);
            });
            tokens.push(token.map_err(loop_err)?);
            system::set_display_ping(Some(ping));
        }
        #[cfg(unix)]
        let fd_source = match &shared.borrow().backend {
            Backend::Headless(_) => None,
            Backend::Wayland(b) => Some(b.poll_fd()?),
            Backend::X11(b) => Some(b.poll_fd()?),
        };
        #[cfg(unix)]
        if let Some(fd) = fd_source {
            let (sh, cb) = (Rc::clone(&shared), Rc::clone(&on_event));
            let source = Generic::new(fd, Interest::READ, Mode::Level);
            // The source's own token, to turn it back on after a pause.
            let own: Rc<Cell<Option<RegistrationToken>>> = Rc::new(Cell::new(None));
            let (own_cb, h) = (Rc::clone(&own), handle.clone());
            let token = handle.insert_source(source, move |_, _, data| {
                let action = match sh.try_borrow_mut() {
                    Ok(mut s) => s.readable(),
                    Err(_) => PostAction::Continue,
                };
                deliver(&sh, &cb, data);
                if let (PostAction::Disable, Some(t)) = (&action, own_cb.get()) {
                    let h2 = h.clone();
                    let resumed = h.insert_source(Timer::from_duration(MOVE_PAUSE), move |_, (), _| {
                        // Fails only if the overlay is gone: nothing to resume.
                        let _ = h2.enable(&t);
                        TimeoutAction::Drop
                    });
                    if resumed.is_err() {
                        return Ok(PostAction::Continue);
                    }
                }
                Ok(action)
            });
            match token {
                Ok(t) => {
                    own.set(Some(t));
                    tokens.push(t);
                }
                Err(e) => {
                    for t in tokens {
                        handle.remove(t);
                    }
                    return Err(PlatformError::EventLoop(e.error.to_string()));
                }
            }
        }
        let h = handle.clone();
        let unregister: Box<dyn FnOnce()> = Box::new(move || {
            for t in tokens {
                h.remove(t);
            }
            #[cfg(windows)]
            system::set_display_ping(None);
        });
        let overlay = Self { shared, wake, unregister: Some(unregister), name };
        overlay.after_call();
        Ok(overlay)
    }

    /// Show the clock: one surface per output selected by `target.output`,
    /// created or updated in place. `render` is called once per distinct
    /// scale among those outputs and must return a frame rendered at that
    /// scale (an empty frame hides the clock).
    ///
    /// `target.offset` measures to the visible clock, excluding the frame's
    /// insets (shadow and glow margins); a frame sticking out of its output
    /// is cropped there, never shown on a neighbouring monitor.
    ///
    /// Moves and size changes are applied atomically with the new picture
    /// (no flicker); an unchanged frame is not uploaded again. Problems are
    /// logged, or reported as events (a lost connection).
    pub fn present(&mut self, target: &Target, render: &mut dyn FnMut(Scale) -> Frame) {
        self.with(|b| match b {
            Backend::Headless(h) => h.present(target, render),
            #[cfg(unix)]
            Backend::Wayland(w) => w.present(target, render),
            #[cfg(unix)]
            Backend::X11(x) => x.present(target, render),
            #[cfg(windows)]
            Backend::Windows(w) => w.present(target, render),
        });
    }

    /// Multiply every shown frame by `opacity` (0..=1) and show it again,
    /// without rendering: for fades. Applies to later [`present`] calls too.
    /// Without an X11 compositing manager there is no alpha: the clock is
    /// shown at 0.5 and above and hidden below.
    ///
    /// [`present`]: Self::present
    pub fn set_opacity(&mut self, opacity: f32) {
        let opacity = if opacity.is_finite() { opacity.clamp(0.0, 1.0) } else { 1.0 };
        self.with(|b| match b {
            Backend::Headless(_) => {}
            #[cfg(unix)]
            Backend::Wayland(w) => w.set_opacity(opacity),
            #[cfg(unix)]
            Backend::X11(x) => x.set_opacity(opacity),
            #[cfg(windows)]
            Backend::Windows(w) => w.set_opacity(opacity),
        });
    }

    /// Remove every surface and free its buffers (memory goes back to the
    /// system). The connection stays open; [`present`](Self::present) shows
    /// the clock again.
    pub fn hide(&mut self) {
        self.with(|b| match b {
            Backend::Headless(h) => h.hide(),
            #[cfg(unix)]
            Backend::Wayland(w) => w.hide(),
            #[cfg(unix)]
            Backend::X11(x) => x.hide(),
            #[cfg(windows)]
            Backend::Windows(w) => w.hide(),
        });
    }

    /// Names of the outputs currently showing the clock (for Wayland `auto`,
    /// the output the compositor put it on once known, else `"auto"`).
    pub fn showing_on(&self) -> Vec<String> {
        self.read(Vec::new(), |b| match b {
            Backend::Headless(h) => h.showing_on(),
            #[cfg(unix)]
            Backend::Wayland(w) => w.showing_on(),
            #[cfg(unix)]
            Backend::X11(x) => x.showing_on(),
            #[cfg(windows)]
            Backend::Windows(w) => w.showing_on(),
        })
    }

    /// Whether any surface is on screen.
    pub fn is_visible(&self) -> bool {
        !self.showing_on().is_empty()
    }

    /// Every monitor, in the display server's order, geometry in logical px.
    pub fn outputs(&self) -> Vec<OutputInfo> {
        self.read(Vec::new(), |b| match b {
            Backend::Headless(h) => h.outputs(),
            #[cfg(unix)]
            Backend::Wayland(w) => w.outputs(),
            #[cfg(unix)]
            Backend::X11(x) => x.outputs(),
            #[cfg(windows)]
            Backend::Windows(w) => w.outputs(),
        })
    }

    /// What the running backend knows about the session (live: X11
    /// compositing follows the compositor starting and stopping).
    pub fn environment(&self) -> EnvironmentInfo {
        self.read(EnvironmentInfo::default(), |b| match b {
            Backend::Headless(h) => h.environment(),
            #[cfg(unix)]
            Backend::Wayland(w) => w.environment(),
            #[cfg(unix)]
            Backend::X11(x) => x.environment(),
            #[cfg(windows)]
            Backend::Windows(w) => w.environment(),
        })
    }

    /// `layer-shell`, `x11`, `xwayland`, `windows` or `none`.
    pub fn backend_name(&self) -> &'static str {
        self.name
    }

    fn with(&mut self, f: impl FnOnce(&mut Backend)) {
        {
            let Ok(mut s) = self.shared.try_borrow_mut() else {
                tracing::error!("overlay state busy (re-entrant call); ignored");
                return;
            };
            if s.lost {
                return;
            }
            f(&mut s.backend);
            s.collect();
        }
        self.after_call();
    }

    fn read<T>(&self, default: T, f: impl FnOnce(&Backend) -> T) -> T {
        match self.shared.try_borrow() {
            Ok(s) => f(&s.backend),
            Err(_) => default,
        }
    }

    /// Wake the loop if events are waiting (they are delivered from there).
    fn after_call(&self) {
        if self.shared.try_borrow().is_ok_and(|s| !s.events.is_empty()) {
            self.wake.ping();
            #[cfg(windows)]
            system::wake();
        }
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        if let Some(f) = self.unregister.take() {
            f();
        }
    }
}

fn backend_name(b: &Backend) -> &'static str {
    match b {
        Backend::Headless(_) => "none",
        #[cfg(unix)]
        Backend::Wayland(_) => "layer-shell",
        #[cfg(unix)]
        Backend::X11(x) if x.is_xwayland() => "xwayland",
        #[cfg(unix)]
        Backend::X11(_) => "x11",
        #[cfg(windows)]
        Backend::Windows(_) => "windows",
    }
}

/// Open the backend of this system, or the headless one.
#[cfg(windows)]
fn open_backend(opts: &OverlayOptions) -> Result<Backend, PlatformError> {
    match opts.backend {
        BackendChoice::Auto | BackendChoice::Windows => {
            Ok(Backend::Windows(Box::new(WinBackend::connect()?)))
        }
        BackendChoice::None => Ok(Backend::Headless(Box::new(Headless::new(opts.headless_outputs.clone())))),
        BackendChoice::LayerShell | BackendChoice::X11 => Err(PlatformError::Unsupported(format!(
            "the {} backend is for Linux; use backend windows or auto",
            opts.backend
        ))),
    }
}

/// Connect per `opts.backend` (rule: [`resolve`]).
#[cfg(unix)]
fn open_backend(opts: &OverlayOptions) -> Result<Backend, PlatformError> {
    let has_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    let wl = match opts.backend {
        BackendChoice::Auto | BackendChoice::LayerShell if has_wayland => {
            match WlBackend::connect(&opts.namespace) {
                Ok(b) => Some(b),
                Err(e) => {
                    tracing::warn!("cannot use the Wayland compositor: {e}");
                    None
                }
            }
        }
        _ => None,
    };
    let layer_shell = wl.as_ref().map(|b| b.has_layer_shell());
    let wayland_env = wl.as_ref().map(|b| b.environment());
    let mut x11: Option<Result<X11Backend, PlatformError>> = None;
    let resolved = resolve(opts.backend, layer_shell, || {
        let r = X11Backend::connect(&opts.namespace, wayland_env.as_ref());
        let ok = r.is_ok();
        x11 = Some(r);
        ok
    });
    match resolved {
        Ok(Resolved::Headless) => {
            Ok(Backend::Headless(Box::new(Headless::new(opts.headless_outputs.clone()))))
        }
        Ok(Resolved::LayerShell) => wl.map(|b| Backend::Wayland(Box::new(b))).ok_or(PlatformError::NoDisplay),
        Ok(Resolved::X11) => match x11 {
            Some(Ok(b)) => Ok(Backend::X11(Box::new(b))),
            Some(Err(e)) => Err(e),
            None => X11Backend::connect(&opts.namespace, None).map(|b| Backend::X11(Box::new(b))),
        },
        Err(e) => match x11 {
            Some(Err(x)) if matches!(e, PlatformError::NoDisplay) => Err(x),
            _ => Err(e),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horalux_core::config::OutputSelector;
    use std::time::Duration;

    struct Data {
        overlay: Option<Overlay>,
        renders: Vec<Scale>,
    }

    fn outputs() -> Vec<OutputInfo> {
        let o = |name: &str, scale: f64, primary: bool| OutputInfo {
            name: name.into(),
            width: 1920,
            height: 1080,
            scale,
            primary,
            ..OutputInfo::default()
        };
        vec![o("A", 1.0, false), o("B", 1.5, true), o("C", 1.0, false)]
    }

    #[test]
    fn headless_overlay_renders_once_per_scale_and_hides() {
        let mut ev: calloop::EventLoop<'static, Data> = calloop::EventLoop::try_new().unwrap();
        let opts = OverlayOptions { headless_outputs: outputs(), ..OverlayOptions::new(BackendChoice::None) };
        let overlay = Overlay::new(&ev.handle(), opts, |_, _: &mut Data| {}).unwrap();
        assert_eq!(overlay.backend_name(), "none");
        let mut data = Data { overlay: Some(overlay), renders: Vec::new() };
        let target = Target { output: OutputSelector::All, ..Target::default() };
        let Data { overlay, renders } = &mut data;
        let o = overlay.as_mut().unwrap();
        o.present(&target, &mut |s| {
            renders.push(s);
            Frame::new(10, 10, s)
        });
        assert_eq!(renders, &vec![Scale::ONE, Scale::from_f64(1.5)]);
        assert_eq!(o.showing_on(), vec!["A", "B", "C"]);
        o.present(&Target::default(), &mut |s| Frame::new(10, 10, s));
        assert_eq!(o.showing_on(), vec!["B"], "auto = primary off Wayland");
        o.set_opacity(0.5);
        o.hide();
        assert!(!o.is_visible());
        assert_eq!(o.outputs().len(), 3);
        ev.dispatch(Some(Duration::ZERO), &mut data).unwrap();
        drop(data);
    }
}
