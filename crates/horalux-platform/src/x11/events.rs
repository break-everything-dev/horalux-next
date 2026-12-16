//! Handling X11 events: compositing manager start/stop (XFixes selection
//! notify on `_NET_WM_CM_Sn`), monitor changes (RandR), `Xft.dpi` changes
//! (`RESOURCE_MANAGER`), and root `SubstructureNotify` events that may call
//! for a restack (filtered by `StackFilter`).

use horalux_core::placement::Rect;
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::AtomEnum;

use super::outputs::{query_monitors, xft_scale};
use super::{X11Backend, selection_owned, wm_name};
use crate::event::PlatformEvent;
use crate::options::Stacking;

impl X11Backend {
    /// Handle everything the server sent (and everything x11rb buffered
    /// while waiting for replies). Never blocks.
    pub(crate) fn dispatch(&mut self) {
        self.only_moves = false;
        let mut moves = 0u32;
        let mut relevant = false;
        // Acting on events (restacking) can buffer more; restacking is
        // idempotent, so this settles after a round or two.
        for _ in 0..16 {
            let mut restack = false;
            let mut reshape = Vec::new();
            let mut outputs = false;
            let mut resources = false;
            let mut compositor = false;
            let mut any = false;
            loop {
                let ev = match self.conn.poll_for_event() {
                    Ok(Some(ev)) => ev,
                    Ok(None) => break,
                    Err(e) => return self.lost(e),
                };
                any = true;
                tracing::trace!("X11 event {ev:?}");
                match ev {
                    Event::XfixesSelectionNotify(e) if e.selection == self.cm_atom => compositor = true,
                    Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_) => outputs = true,
                    Event::PropertyNotify(e) if e.window == self.root => {
                        if e.atom == u32::from(AtomEnum::RESOURCE_MANAGER) {
                            resources = true;
                        } else if e.atom == self.atoms._NET_SUPPORTING_WM_CHECK {
                            self.env.x11_wm = wm_name(&self.conn, self.root, &self.atoms);
                        }
                    }
                    // The root itself: screen size or RandR monitor list changed.
                    Event::ConfigureNotify(e) if e.window == self.root => outputs = true,
                    Event::ConfigureNotify(e) if e.event == self.root => {
                        let rect = Rect {
                            x: i32::from(e.x),
                            y: i32::from(e.y),
                            width: u32::from(e.width) + 2 * u32::from(e.border_width),
                            height: u32::from(e.height) + 2 * u32::from(e.border_width),
                        };
                        let mons: Vec<Rect> = self.windows.iter().map(|w| w.monitor_px).collect();
                        let ours = self.windows.iter().any(|w| w.win == e.window);
                        // Override-redirect frames count too (i3's frames are).
                        if !ours && self.filter.configure(e.window, e.above_sibling, rect, &mons) {
                            restack = true;
                        } else {
                            moves += 1;
                        }
                    }
                    // A window manager took one of our managed (desktop-layer)
                    // windows, or mapped it again: shapes must be re-sent.
                    Event::ReparentNotify(e) if e.event == e.window && self.is_ours(e.window) => {
                        reshape.push(e.window);
                    }
                    Event::MapNotify(e) if e.event == e.window && self.is_ours(e.window) => {
                        reshape.push(e.window)
                    }
                    Event::MapNotify(e) if e.event == self.root => {
                        restack |= !self.windows.iter().any(|w| w.win == e.window);
                    }
                    Event::UnmapNotify(e) if e.event == self.root => {
                        restack |= self.target.as_ref().is_some_and(|t| t.stacking == Stacking::AboveWindows);
                    }
                    Event::CirculateNotify(e) if e.event == self.root => restack = true,
                    Event::DestroyNotify(e) if e.event == self.root => self.filter.forget(e.window),
                    Event::Error(e) => tracing::debug!("X11 error (ignored): {e:?}"),
                    _ => {}
                }
            }
            if !any {
                break;
            }
            relevant |= restack || outputs || resources || compositor;
            if compositor {
                self.compositor_changed();
            }
            if outputs || resources {
                self.outputs_changed(resources);
            }
            if restack && !self.windows.is_empty() {
                self.restack();
            }
            if !reshape.is_empty() {
                self.reshape(&reshape);
                relevant = true;
            }
            self.flush();
            if self.lost {
                return;
            }
        }
        self.only_moves = moves > 0 && !relevant;
    }

    /// Whether the last batch of events was nothing but windows moving
    /// (someone drags a window: about 60 events a second). The overlay then
    /// stops reading the connection for a moment and takes the rest in one
    /// go ([`crate::overlay`]), instead of waking up for each event.
    fn is_ours(&self, win: x11rb::protocol::xproto::Window) -> bool {
        self.windows.iter().any(|w| w.win == win)
    }

    /// Send the shapes of these (managed) windows again.
    fn reshape(&mut self, wins: &[x11rb::protocol::xproto::Window]) {
        let mode = self.mode();
        let k = self.effective_opacity(mode);
        let mut windows = std::mem::take(&mut self.windows);
        for w in windows.iter_mut().filter(|w| wins.contains(&w.win)) {
            tracing::debug!("re-applying the shapes of {:#x} (managed by the window manager)", w.win);
            if let Err(e) = self.ctx().reshape(w, k, mode) {
                tracing::debug!("reshape failed: {e}");
            }
        }
        self.windows = windows;
    }

    pub(crate) fn take_only_moves(&mut self) -> bool {
        std::mem::take(&mut self.only_moves)
    }

    fn compositor_changed(&mut self) {
        let now = selection_owned(&self.conn, self.cm_atom);
        if now != self.compositing {
            tracing::info!("X11 compositing manager {}", if now { "started" } else { "stopped" });
            self.compositing = now;
            self.reupload();
            self.push(PlatformEvent::CompositingChanged { active: now });
        }
    }

    fn outputs_changed(&mut self, resources: bool) {
        let scale = if resources { xft_scale(&self.conn, self.root) } else { self.scale };
        let monitors = query_monitors(&self.conn, self.root, scale);
        if (scale - self.scale).abs() > 1e-6 {
            self.scale = scale;
            self.push(PlatformEvent::ScaleChanged);
        }
        if monitors != self.monitors {
            self.monitors = monitors;
            // Windows on a monitor that went away close now; the others keep
            // their place until the daemon presents again.
            let names: Vec<String> = self.monitors.iter().map(|m| m.info.name.clone()).collect();
            let (keep, gone): (Vec<_>, Vec<_>) =
                std::mem::take(&mut self.windows).into_iter().partition(|w| names.contains(&w.monitor));
            for w in gone {
                let output = Some(w.monitor.clone());
                self.ctx().destroy(w);
                self.push(PlatformEvent::SurfaceClosed { output });
            }
            self.windows = keep;
            for w in &mut self.windows {
                if let Some(m) = self.monitors.iter().find(|m| m.info.name == w.monitor) {
                    w.monitor_px = m.px;
                }
            }
            if self.windows.is_empty() {
                self.watch(false);
            }
            self.push(PlatformEvent::OutputsChanged);
        }
    }
}
