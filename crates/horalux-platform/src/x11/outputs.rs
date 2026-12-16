//! Monitors through RandR 1.5 (falling back to the whole screen) and the
//! desktop scale from `Xft.dpi`. Adapted from Sonolux.

use horalux_core::output::OutputInfo;
use horalux_core::placement::Rect;
use x11rb::connection::Connection;
use x11rb::protocol::randr::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, Window};

/// A monitor with its pixel rectangle on the X screen. X11 has no logical
/// coordinates: `info` holds the pixels divided by the desktop scale.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct X11Monitor {
    pub(crate) info: OutputInfo,
    pub(crate) px: Rect,
}

/// Enumerate the monitors of the screen whose root is `root`. Never empty.
pub(crate) fn query_monitors(conn: &impl Connection, root: Window, scale: f64) -> Vec<X11Monitor> {
    let has_randr = conn.extension_information(randr::X11_EXTENSION_NAME).ok().flatten().is_some();
    let version = has_randr
        .then(|| conn.randr_query_version(1, 5).ok()?.reply().ok())
        .flatten()
        .map(|v| (v.major_version, v.minor_version));
    if version.is_some_and(|v| v >= (1, 5)) {
        match randr_monitors(conn, root, scale) {
            Some(m) if !m.is_empty() => return m,
            _ => tracing::debug!("no RandR monitors; using the whole screen"),
        }
    }
    let (w, h) = conn
        .get_geometry(root)
        .ok()
        .and_then(|c| c.reply().ok())
        .map_or((1920, 1080), |g| (u32::from(g.width), u32::from(g.height)));
    let px = Rect { x: 0, y: 0, width: w, height: h };
    vec![X11Monitor { info: info_from_px("screen", px, scale, true), px }]
}

fn randr_monitors(conn: &impl Connection, root: Window, scale: f64) -> Option<Vec<X11Monitor>> {
    let reply = conn.randr_get_monitors(root, true).ok()?.reply().ok()?;
    // Pipeline the name lookups.
    let cookies: Vec<_> = reply.monitors.iter().map(|m| conn.get_atom_name(m.name).ok()).collect();
    let mut out = Vec::with_capacity(reply.monitors.len());
    for (i, (m, cookie)) in reply.monitors.iter().zip(cookies).enumerate() {
        let name = cookie
            .and_then(|c| c.reply().ok())
            .map(|r| String::from_utf8_lossy(&r.name).into_owned())
            .unwrap_or_else(|| format!("monitor-{i}"));
        let px = Rect {
            x: i32::from(m.x),
            y: i32::from(m.y),
            width: u32::from(m.width),
            height: u32::from(m.height),
        };
        out.push(X11Monitor { info: info_from_px(&name, px, scale, m.primary), px });
    }
    Some(out)
}

fn info_from_px(name: &str, px: Rect, scale: f64, primary: bool) -> OutputInfo {
    // RandR geometry is INT16/CARD16 and the scale is clamped to 0.5..=4, so
    // the values fit; float-to-int `as` saturates in any case.
    let l = |v: f64| (v / scale).round();
    OutputInfo {
        name: name.to_string(),
        description: String::new(),
        x: l(f64::from(px.x)) as i32,
        y: l(f64::from(px.y)) as i32,
        width: l(f64::from(px.width)) as u32,
        height: l(f64::from(px.height)) as u32,
        scale,
        primary,
    }
}

/// The desktop's scale from `Xft.dpi` (96 dpi = 1.0), which KDE, GNOME and
/// Xfce set for HiDPI on X11. 1.0 when unset.
pub(crate) fn xft_scale(conn: &impl Connection, root: Window) -> f64 {
    let Some(reply) = conn
        .get_property(false, root, AtomEnum::RESOURCE_MANAGER, AtomEnum::STRING, 0, 1 << 16)
        .ok()
        .and_then(|c| c.reply().ok())
    else {
        return 1.0;
    };
    parse_xft_dpi(&String::from_utf8_lossy(&reply.value)).map_or(1.0, |dpi| (dpi / 96.0).clamp(0.5, 4.0))
}

fn parse_xft_dpi(resources: &str) -> Option<f64> {
    resources.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        (key.trim() == "Xft.dpi").then(|| value.trim().parse::<f64>().ok()).flatten().filter(|d| *d > 0.0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xft_dpi_parsing() {
        assert_eq!(parse_xft_dpi("Xft.antialias:\t1\nXft.dpi:\t192\n"), Some(192.0));
        assert_eq!(parse_xft_dpi("Xft.dpi: 120.5"), Some(120.5));
        assert_eq!(parse_xft_dpi("Xcursor.size: 24"), None);
        assert_eq!(parse_xft_dpi("Xft.dpi: bogus"), None);
    }

    #[test]
    fn logical_geometry_from_pixels() {
        let i = info_from_px("DP-1", Rect { x: 3840, y: 0, width: 3840, height: 2160 }, 2.0, false);
        assert_eq!((i.x, i.y, i.width, i.height), (1920, 0, 1920, 1080));
        let i = info_from_px("eDP-1", Rect { x: 0, y: 0, width: 2880, height: 1800 }, 1.5, true);
        assert_eq!((i.width, i.height, i.primary), (1920, 1200, true));
    }
}
