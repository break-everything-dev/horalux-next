//! Print an xdg-activation token from the Wayland compositor, as a launcher
//! (KDE's KRunner, `kstart`) would pass one in `XDG_ACTIVATION_TOKEN`. A test
//! tool for the settings window's single-instance hand-over on Wayland:
//!
//! ```sh
//! XDG_ACTIVATION_TOKEN=$(cargo run -q -p horalux-gui --example activation_token) horalux-gui
//! ```

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry;
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_token_v1::{self, XdgActivationTokenV1};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::{self, XdgActivationV1};

#[derive(Default)]
struct State {
    token: Option<String>,
}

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

impl Dispatch<XdgActivationTokenV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token } = event {
            state.token = Some(token);
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
    let activation: XdgActivationV1 = globals.bind(&queue.handle(), 1..=1, ())?;
    let request = activation.get_activation_token(&queue.handle(), ());
    request.set_app_id("io.github.break_everything_dev.horalux".into());
    request.commit();
    let mut state = State::default();
    while state.token.is_none() {
        queue.blocking_dispatch(&mut state)?;
    }
    if let Some(token) = state.token {
        println!("{token}");
    }
    Ok(())
}
