//! Bringing the window to the front when `horalux-gui` is launched again.
//!
//! * **Windows**: un-minimise, then ask for the focus. The second launch, which
//!   the user just started, passes its right to take it on (`instance.rs`).
//! * **X11**: un-minimise, then `_NET_ACTIVE_WINDOW` (winit's focus request).
//! * **Wayland**: a client cannot raise itself; it needs an activation token
//!   from the compositor. The second launch forwards the token its launcher
//!   gave it (`XDG_ACTIVATION_TOKEN`, set by KDE's launcher, KRunner and
//!   `kstart`), and this module hands it to `xdg_activation_v1.activate` for
//!   our surface, on winit's own Wayland connection. Without a token (or
//!   without the protocol) the window asks for attention instead, which
//!   compositors show as a highlighted taskbar entry.

use eframe::egui::{self, ViewportCommand};

/// Bring the window forward.
#[cfg(windows)]
pub fn bring_forward(ctx: &egui::Context, _frame: &eframe::Frame, _token: Option<&str>) {
    tracing::info!("launched again: bringing the window forward");
    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
    ctx.send_viewport_cmd(ViewportCommand::Focus);
}

/// Bring the window forward, with the launcher's `token` if there is one.
#[cfg(unix)]
pub fn bring_forward(ctx: &egui::Context, frame: &eframe::Frame, token: Option<&str>) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    tracing::info!("launched again: bringing the window forward (token: {})", token.is_some());
    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
    let wayland = frame.window_handle().is_ok_and(|h| matches!(h.as_raw(), RawWindowHandle::Wayland(_)));
    if !wayland {
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        return;
    }
    let activated = match token {
        Some(token) => match wayland::activate(frame, token) {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!("cannot activate the window with the launcher's token: {e:#}");
                false
            }
        },
        None => false,
    };
    if !activated {
        ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
    }
}

#[cfg(unix)]
mod wayland {
    use anyhow::Context as _;
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
    use wayland_backend::client::{Backend, ObjectId};
    use wayland_client::globals::{GlobalListContents, registry_queue_init};
    use wayland_client::protocol::{wl_registry, wl_surface::WlSurface};
    use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
    use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::{self, XdgActivationV1};

    struct State;

    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
        fn event(
            _: &mut Self,
            _: &wl_registry::WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<XdgActivationV1, ()> for State {
        fn event(
            _: &mut Self,
            _: &XdgActivationV1,
            _: xdg_activation_v1::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    /// `xdg_activation_v1.activate(token, surface)` for this window. The
    /// GUI's only `unsafe` code (two FFI handle conversions; review L1).
    #[allow(unsafe_code)]
    pub fn activate(frame: &eframe::Frame, token: &str) -> anyhow::Result<()> {
        let display = frame.display_handle()?.as_raw();
        let window = frame.window_handle()?.as_raw();
        let (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(window)) = (display, window) else {
            anyhow::bail!("not a Wayland window");
        };
        // SAFETY: `display` is winit's live `wl_display` (libwayland, winit
        // uses wayland-backend's `client_system`), valid as long as the window
        // that `frame` belongs to; a foreign-display backend only adds its own
        // event queue and never closes the display.
        let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
        let conn = Connection::from_backend(backend);
        let (globals, queue) = registry_queue_init::<State>(&conn)?;
        let activation: XdgActivationV1 =
            globals.bind(&queue.handle(), 1..=1, ()).context("the compositor has no xdg-activation")?;
        // SAFETY: `window.surface` is the live `wl_surface` of this window on
        // that same display; the proxy made from it is only used for the
        // request below, while the window exists.
        let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), window.surface.as_ptr().cast()) }?;
        let surface = WlSurface::from_id(&conn, id)?;
        activation.activate(token.to_owned(), &surface);
        activation.destroy();
        conn.flush()?;
        Ok(())
    }
}
