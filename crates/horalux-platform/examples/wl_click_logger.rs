//! Test client (adapted from Sonolux) for click-through checks on Wayland:
//! an xdg toplevel filled with a solid colour that prints `CLICK x y button`
//! (surface coordinates) for every pointer button press, `ENTER x y` when the
//! pointer enters, and `CONFIGURED w h` when mapped.
//!
//! ```text
//! cargo run -p horalux-platform --example wl_click_logger -- 336699 [WIDTHxHEIGHT] [fullscreen] [title=NAME]
//! ```
//!
//! The title and app id are `click-logger` unless `title=NAME` is given.
//! With `background` it is instead a full-output layer surface on the
//! layer-shell `background` layer (where a desktop shell's wallpaper and
//! icons live), so clicks that pass through a desktop-layer clock land on it.

use std::io::Write;

use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::{
    wl_output, wl_pointer, wl_seat, wl_shm, wl_surface,
};
use smithay_client_toolkit::reexports::client::{Connection, Proxy, QueueHandle};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::pointer::{PointerEvent, PointerEventKind, PointerHandler};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure,
};
use smithay_client_toolkit::shell::xdg::XdgShell;
use smithay_client_toolkit::shell::xdg::window::{Window, WindowConfigure, WindowDecorations, WindowHandler};
use smithay_client_toolkit::shm::slot::SlotPool;
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{delegate_dispatch2, delegate_registry, registry_handlers};

/// An ordinary window, or a background layer surface.
enum Role {
    Window(Window),
    Layer(LayerSurface),
}

impl Role {
    fn wl_surface(&self) -> &wl_surface::WlSurface {
        match self {
            Self::Window(w) => w.wl_surface(),
            Self::Layer(l) => l.wl_surface(),
        }
    }

    fn commit(&self) {
        match self {
            Self::Window(w) => w.commit(),
            Self::Layer(l) => l.commit(),
        }
    }
}

struct Logger {
    registry: RegistryState,
    seats: SeatState,
    outputs: OutputState,
    shm: Shm,
    pool: SlotPool,
    role: Role,
    pointer: Option<wl_pointer::WlPointer>,
    size: (u32, u32),
    color: u32,
    exit: bool,
}

impl Logger {
    fn draw(&mut self) {
        let (w, h) = self.size;
        let stride = w as i32 * 4;
        let Ok((buffer, canvas)) =
            self.pool.create_buffer(w as i32, h as i32, stride, wl_shm::Format::Xrgb8888)
        else {
            return;
        };
        for px in canvas.chunks_exact_mut(4) {
            px.copy_from_slice(&self.color.to_le_bytes());
        }
        let surface = self.role.wl_surface();
        surface.damage_buffer(0, 0, w as i32, h as i32);
        if buffer.attach_to(surface).is_ok() {
            self.role.commit();
        }
    }
}

fn say(line: String) {
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

impl CompositorHandler for Logger {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: i32,
    ) {
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for Logger {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for Logger {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.exit = true;
    }
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &LayerSurface,
        c: LayerSurfaceConfigure,
        _: u32,
    ) {
        if c.new_size.0 > 0 && c.new_size.1 > 0 {
            self.size = c.new_size;
        }
        say(format!("CONFIGURED {} {}", self.size.0, self.size.1));
        self.draw();
    }
}

impl WindowHandler for Logger {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.exit = true;
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window, c: WindowConfigure, _: u32) {
        self.size =
            (c.new_size.0.map_or(self.size.0, |v| v.get()), c.new_size.1.map_or(self.size.1, |v| v.get()));
        say(format!("CONFIGURED {} {}", self.size.0, self.size.1));
        self.draw();
    }
}

impl SeatHandler for Logger {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        cap: Capability,
    ) {
        if cap == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seats.get_pointer(qh, &seat).ok();
            say("POINTER".into());
        }
    }
    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        cap: Capability,
    ) {
        // Virtual pointers come and go: bind again later.
        if cap == Capability::Pointer
            && let Some(p) = self.pointer.take()
            && p.version() >= 3
        {
            p.release();
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for Logger {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for e in events {
            match e.kind {
                PointerEventKind::Enter { .. } => {
                    say(format!("ENTER {:.0} {:.0}", e.position.0, e.position.1))
                }
                PointerEventKind::Press { button, .. } => {
                    say(format!("CLICK {:.0} {:.0} {button:#x}", e.position.0, e.position.1));
                }
                _ => {}
            }
        }
    }
}

impl ShmHandler for Logger {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for Logger {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

delegate_registry!(Logger);
delegate_dispatch2!(Logger);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let color = args.first().and_then(|c| u32::from_str_radix(c, 16).ok()).unwrap_or(0x33_66_99);
    let size = args
        .get(1)
        .and_then(|s| {
            let (w, h) = s.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?))
        })
        .unwrap_or((640, 480));
    let fullscreen = args.iter().any(|a| a == "fullscreen");
    let title = args.iter().find_map(|a| a.strip_prefix("title=")).unwrap_or("click-logger").to_string();
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init(&conn)?;
    let qh = queue.handle();
    let compositor = CompositorState::bind(&globals, &qh)?;
    let xdg = XdgShell::bind(&globals, &qh)?;
    let shm = Shm::bind(&globals, &qh)?;
    let surface = compositor.create_surface(&qh);
    let role = if args.iter().any(|a| a == "background") {
        let shell = LayerShell::bind(&globals, &qh)?;
        let layer = shell.create_layer_surface(&qh, surface, Layer::Background, Some(title), None);
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer.set_size(0, 0);
        layer.set_exclusive_zone(-1);
        // Like a desktop shell (plasmashell's desktop takes focus on demand):
        // KWin's Show Desktop focuses the desktop, and gives up if it cannot.
        layer.set_keyboard_interactivity(KeyboardInteractivity::OnDemand);
        layer.commit();
        Role::Layer(layer)
    } else {
        let window = xdg.create_window(surface, WindowDecorations::RequestServer, &qh);
        window.set_title(title.clone());
        window.set_app_id(title);
        if fullscreen {
            window.set_fullscreen(None);
        }
        window.commit();
        Role::Window(window)
    };
    let pool = SlotPool::new((size.0 * size.1 * 4) as usize, &shm)?;
    let mut state = Logger {
        registry: RegistryState::new(&globals),
        seats: SeatState::new(&globals, &qh),
        outputs: OutputState::new(&globals, &qh),
        shm,
        pool,
        role,
        pointer: None,
        size,
        color,
        exit: false,
    };
    while !state.exit {
        queue.blocking_dispatch(&mut state)?;
    }
    Ok(())
}
