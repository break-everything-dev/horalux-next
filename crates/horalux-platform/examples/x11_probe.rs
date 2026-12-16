//! Small X11 helper for the verification scripts.
//!
//! ```text
//! x11_probe root-bg 204060     # paint the root and set _XROOTPMAP_ID (compositors read it)
//! x11_probe shape 0x400001     # print "input=N bounding=N" (rectangle counts)
//! x11_probe stack              # root children, top first: "0x... or=yes|no viewable=yes|no NAME"
//! x11_probe overlay            # the id of the Horalux clock window(s), anywhere in the tree
//! x11_probe pixmap-bytes PID   # server-side pixmap memory of the client with that pid (XRes)
//! x11_probe lower WINDOW       # ask for WINDOW (hex 0x… or decimal, as xdotool prints) to go to the bottom
//! ```

use x11rb::connection::Connection;
use x11rb::protocol::shape::{ConnectionExt as _, SK};
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, CloseDown, ConfigureWindowAux, ConnectionExt as _, CreateGCAux,
    MapState, PropMode, Rectangle, StackMode, Window,
};
use x11rb::wrapper::ConnectionExt as _;

fn name(conn: &impl Connection, w: Window) -> String {
    conn.get_property(false, w, AtomEnum::WM_NAME, AtomEnum::ANY, 0, 64)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| String::from_utf8_lossy(&r.value).into_owned())
        .unwrap_or_default()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (conn, screen) = x11rb::connect(None)?;
    let s = &conn.setup().roots[screen];
    let root = s.root;
    let parse = |v: &str| u32::from_str_radix(v.trim_start_matches("0x"), 16);
    match args.first().map(String::as_str) {
        Some("root-bg") => {
            let color = parse(args.get(1).map_or("204060", String::as_str))?;
            let pm = conn.generate_id()?;
            conn.create_pixmap(s.root_depth, pm, root, s.width_in_pixels, s.height_in_pixels)?;
            let gc = conn.generate_id()?;
            conn.create_gc(gc, pm, &CreateGCAux::new().foreground(color))?;
            let r = Rectangle { x: 0, y: 0, width: s.width_in_pixels, height: s.height_in_pixels };
            conn.poly_fill_rectangle(pm, gc, &[r])?;
            for prop in [&b"_XROOTPMAP_ID"[..], b"ESETROOT_PMAP_ID"] {
                let atom = conn.intern_atom(false, prop)?.reply()?.atom;
                conn.change_property32(PropMode::REPLACE, root, atom, AtomEnum::PIXMAP, &[pm])?;
            }
            conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().background_pixmap(pm))?;
            conn.clear_area(false, root, 0, 0, 0, 0)?;
            conn.set_close_down_mode(CloseDown::RETAIN_PERMANENT)?;
            conn.sync()?;
        }
        Some("shape") => {
            let w = parse(args.get(1).ok_or("shape WINDOW")?)?;
            let input = conn.shape_get_rectangles(w, SK::INPUT)?.reply()?.rectangles.len();
            let bounding = conn.shape_get_rectangles(w, SK::BOUNDING)?.reply()?.rectangles.len();
            println!("input={input} bounding={bounding}");
        }
        Some("stack") => {
            let tree = conn.query_tree(root)?.reply()?;
            for &w in tree.children.iter().rev() {
                let a = conn.get_window_attributes(w)?.reply()?;
                let yn = |b: bool| if b { "yes" } else { "no" };
                println!(
                    "{w:#x} or={} viewable={} {}",
                    yn(a.override_redirect),
                    yn(a.map_state == MapState::VIEWABLE),
                    name(&conn, w)
                );
            }
        }
        Some("overlay") => {
            // Anywhere in the tree: managed (desktop-layer) windows are
            // reparented into window-manager frames.
            let mut level = vec![root];
            while !level.is_empty() {
                let mut next = Vec::new();
                for w in level {
                    let Ok(Ok(tree)) = conn.query_tree(w).map(|c| c.reply()) else { continue };
                    for &c in &tree.children {
                        if name(&conn, c) == "Horalux clock" {
                            println!("{c:#x}");
                        }
                        next.push(c);
                    }
                }
                level = next;
            }
        }
        Some("lower") => {
            // A plain ConfigureRequest: window managers get it redirected
            // and restack within their rules; without one it is applied.
            let v = args.get(1).ok_or("lower WINDOW")?;
            let w = match v.strip_prefix("0x") {
                Some(hex) => u32::from_str_radix(hex, 16)?,
                None => v.parse()?,
            };
            conn.configure_window(w, &ConfigureWindowAux::new().stack_mode(StackMode::BELOW))?;
            conn.sync()?;
        }
        Some("pixmap-bytes") => {
            use x11rb::protocol::res::{ClientIdMask, ClientIdSpec, ConnectionExt as _};
            let pid: u32 = args.get(1).ok_or("pixmap-bytes PID")?.parse()?;
            conn.res_query_version(1, 2)?.reply()?;
            let spec = [ClientIdSpec { client: 0, mask: ClientIdMask::LOCAL_CLIENT_PID }];
            let ids = conn.res_query_client_ids(&spec)?.reply()?;
            let mut total = 0u64;
            for id in ids.ids.iter().filter(|id| id.value.first() == Some(&pid)) {
                let r = conn.res_query_client_pixmap_bytes(id.spec.client)?.reply()?;
                total += u64::from(r.bytes) + (u64::from(r.bytes_overflow) << 32);
            }
            println!("{total}");
        }
        _ => {
            return Err(
                "usage: x11_probe root-bg HEX | shape WINDOW | stack | overlay | pixmap-bytes PID | lower WINDOW"
                    .into()
            );
        }
    }
    Ok(())
}
