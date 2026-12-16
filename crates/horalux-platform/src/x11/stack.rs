//! Keeping the override-redirect clock above other windows, or (with
//! `over_fullscreen = false`) out of sight while a full-screen window covers
//! its monitor, or (desktop layer without a stacking window manager) below
//! every window, driven by events only.
//!
//! Window managers stack the windows they manage; an override-redirect
//! window is ours to stack. Each time the root's children are restacked,
//! mapped or (for the full-screen rule) resized, the backend re-reads the
//! stacking order (`QueryTree`, pipelined attribute requests) and applies
//! [`decide`]: raise when a *managed* window is above us. Other unmanaged
//! windows (menus, tooltips, screen lockers, other OSDs) are left alone, so
//! two always-on-top programs never fight.
//!
//! "Managed" means: not override-redirect, or the top-level ancestor of a
//! client in `_NET_CLIENT_LIST` (i3 makes its frames override-redirect).
//!
//! [`StackFilter`] keeps the per-event cost near zero: moving a window
//! around (ConfigureNotify without a stacking change) does nothing.

use std::collections::HashMap;

use horalux_core::placement::Rect;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    AtomEnum, ConfigureWindowAux, ConnectionExt as _, MapState, StackMode, Window, WindowClass,
};

use super::Atoms;

/// What stacking needs to know about one child of the root window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TopLevel {
    pub(crate) id: Window,
    pub(crate) viewable: bool,
    /// A window manager's window (frame or client), see the module docs.
    pub(crate) managed: bool,
    pub(crate) input_only: bool,
    /// Outer rectangle in root coordinates (only read when needed).
    pub(crate) rect: Rect,
}

/// What to do with one of our windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StackAction {
    /// Already right.
    Keep,
    /// Raise to the top of the stack.
    Raise,
    /// Unmap: a full-screen window covers the monitor. (Restacking below it
    /// is not enough: Mutter and other compositors paint override-redirect
    /// windows above everything, whatever the X stacking order says.)
    Hide,
    /// Map again and raise: no full-screen window covers the monitor now.
    Show,
    /// Lower to the bottom of the stack (desktop layer without a stacking
    /// window manager).
    Lower,
    /// Map and lower (a new desktop-layer window).
    ShowLowered,
}

fn covers(r: Rect, m: Rect) -> bool {
    let (rx1, ry1) = (i64::from(r.x) + i64::from(r.width), i64::from(r.y) + i64::from(r.height));
    let (mx1, my1) = (i64::from(m.x) + i64::from(m.width), i64::from(m.y) + i64::from(m.height));
    r.x <= m.x && r.y <= m.y && rx1 >= mx1 && ry1 >= my1
}

/// The stacking rule for our window `me` on `monitor` (pixels). `stack` is
/// bottom to top; `ours` are all our windows; `is_fullscreen` tells whether
/// a managed top-level window holds a full-screen client.
///
/// * `over_fullscreen`: no visible managed window may be above us.
/// * otherwise: if the topmost visible managed window covering our monitor
///   is full-screen, stay unmapped; else as above (mapped).
pub(crate) fn decide(
    stack: &[TopLevel],
    ours: &[Window],
    me: Window,
    monitor: Rect,
    over_fullscreen: bool,
    mut is_fullscreen: impl FnMut(Window) -> bool,
) -> StackAction {
    let Some(pos) = stack.iter().position(|w| w.id == me) else { return StackAction::Keep };
    let mapped = stack[pos].viewable;
    let managed = |w: &&TopLevel| w.viewable && w.managed && !w.input_only && !ours.contains(&w.id);
    if !over_fullscreen
        && let Some(top) = stack.iter().rev().filter(managed).find(|w| covers(w.rect, monitor))
        && is_fullscreen(top.id)
    {
        return if mapped { StackAction::Hide } else { StackAction::Keep };
    }
    if !mapped {
        StackAction::Show
    } else if stack[pos + 1..].iter().any(|w| managed(&w)) {
        StackAction::Raise
    } else {
        StackAction::Keep
    }
}

/// The desktop-layer rule for an override-redirect window (tiling window
/// managers, no window manager), the mirror of [`decide`]: no visible managed
/// window may be *below* us. Unmanaged windows (other desktop widgets) are
/// left alone.
pub(crate) fn decide_lowered(stack: &[TopLevel], ours: &[Window], me: Window) -> StackAction {
    let Some(pos) = stack.iter().position(|w| w.id == me) else { return StackAction::Keep };
    let managed = |w: &&TopLevel| w.viewable && w.managed && !w.input_only && !ours.contains(&w.id);
    if !stack[pos].viewable {
        StackAction::ShowLowered
    } else if stack[..pos].iter().any(|w| managed(&w)) {
        StackAction::Lower
    } else {
        StackAction::Keep
    }
}

/// Decides, from root `SubstructureNotify` events, whether the stacking
/// order may have changed in a way that matters.
#[derive(Debug, Default)]
pub(crate) struct StackFilter {
    /// Last seen `above_sibling` and "covers a monitor" per root child.
    seen: HashMap<Window, (Window, bool)>,
}

impl StackFilter {
    /// A ConfigureNotify for a root child: relevant when its stacking
    /// position changed, or (for the full-screen rule) when it started or
    /// stopped covering a monitor.
    pub(crate) fn configure(&mut self, win: Window, above: Window, rect: Rect, monitors: &[Rect]) -> bool {
        let cov = monitors.iter().any(|&m| covers(rect, m));
        self.seen.insert(win, (above, cov)).is_none_or(|old| old != (above, cov))
    }

    /// Forget a destroyed window.
    pub(crate) fn forget(&mut self, win: Window) {
        self.seen.remove(&win);
    }

    /// Forget everything (hidden: no need to track).
    pub(crate) fn clear(&mut self) {
        self.seen = HashMap::new();
    }
}

/// The root children that hold the clients listed in `_NET_CLIENT_LIST`
/// (walking up the tree level by level, requests pipelined per level).
fn client_tops(conn: &impl Connection, root: Window, atoms: &Atoms) -> Vec<Window> {
    let clients: Vec<Window> = conn
        .get_property(false, root, atoms._NET_CLIENT_LIST, AtomEnum::WINDOW, 0, 4096)
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| r.value32().map(Iterator::collect))
        .unwrap_or_default();
    let mut tops = Vec::with_capacity(clients.len());
    let mut level = clients;
    for _ in 0..4 {
        if level.is_empty() {
            break;
        }
        let cookies: Vec<_> = level.iter().map(|&w| conn.query_tree(w).ok()).collect();
        let mut next = Vec::new();
        for (w, c) in level.iter().zip(cookies) {
            match c.and_then(|c| c.reply().ok()) {
                Some(t) if t.parent == root => tops.push(*w),
                Some(t) if t.parent != x11rb::NONE => next.push(t.parent),
                _ => {}
            }
        }
        level = next;
    }
    tops
}

/// Read the root's children with what [`decide`] needs, in a few round
/// trips (requests pipelined).
pub(crate) fn read_stack(
    conn: &impl Connection,
    root: Window,
    atoms: &Atoms,
    with_geometry: bool,
) -> Option<Vec<TopLevel>> {
    let tops = client_tops(conn, root, atoms);
    let tree = conn.query_tree(root).ok()?.reply().ok()?;
    let attr_cookies: Vec<_> = tree.children.iter().map(|&w| conn.get_window_attributes(w).ok()).collect();
    let geo_cookies: Vec<_> =
        tree.children.iter().map(|&w| if with_geometry { conn.get_geometry(w).ok() } else { None }).collect();
    let mut out = Vec::with_capacity(tree.children.len());
    for ((&id, a), g) in tree.children.iter().zip(attr_cookies).zip(geo_cookies) {
        // Windows destroyed meanwhile simply drop out.
        let Some(a) = a.and_then(|c| c.reply().ok()) else { continue };
        let rect = g.and_then(|c| c.reply().ok()).map_or(Rect::default(), |g| {
            let b = 2 * u32::from(g.border_width);
            Rect {
                x: i32::from(g.x),
                y: i32::from(g.y),
                width: u32::from(g.width) + b,
                height: u32::from(g.height) + b,
            }
        });
        out.push(TopLevel {
            id,
            viewable: a.map_state == MapState::VIEWABLE,
            managed: !a.override_redirect || tops.contains(&id),
            input_only: a.class == WindowClass::INPUT_ONLY,
            rect,
        });
    }
    Some(out)
}

/// Whether the top-level window `top` (a WM frame, or a client for
/// non-reparenting WMs) holds a client in the `_NET_WM_STATE_FULLSCREEN`
/// state. The client is the first window with `WM_STATE` at most three
/// levels down (KWin: frame, wrapper, client).
pub(crate) fn is_fullscreen(conn: &impl Connection, atoms: &Atoms, top: Window) -> bool {
    let mut level = vec![top];
    for _ in 0..3 {
        let cookies: Vec<_> = level
            .iter()
            .map(|&w| conn.get_property(false, w, atoms.WM_STATE, AtomEnum::ANY, 0, 0).ok())
            .collect();
        let client = level
            .iter()
            .zip(cookies)
            .find_map(|(&w, c)| c.and_then(|c| c.reply().ok()).filter(|r| r.type_ != x11rb::NONE).map(|_| w));
        if let Some(client) = client {
            return conn
                .get_property(false, client, atoms._NET_WM_STATE, AtomEnum::ATOM, 0, 64)
                .ok()
                .and_then(|c| c.reply().ok())
                .and_then(|r| r.value32().map(|mut v| v.any(|a| a == atoms._NET_WM_STATE_FULLSCREEN)))
                .unwrap_or(false);
        }
        let trees: Vec<_> = level.iter().map(|&w| conn.query_tree(w).ok()).collect();
        level = trees
            .into_iter()
            .filter_map(|c| c.and_then(|c| c.reply().ok()))
            .flat_map(|t| t.children)
            .collect();
        if level.is_empty() {
            break;
        }
    }
    false
}

/// Apply an action.
pub(crate) fn apply(conn: &impl Connection, win: Window, action: StackAction) {
    tracing::debug!("restack {win:#x}: {action:?}");
    let raise = ConfigureWindowAux::new().stack_mode(StackMode::ABOVE);
    let lower = ConfigureWindowAux::new().stack_mode(StackMode::BELOW);
    let result = match action {
        StackAction::Keep => return,
        StackAction::Raise => conn.configure_window(win, &raise),
        StackAction::Hide => conn.unmap_window(win),
        StackAction::Show => conn.map_window(win).and_then(|_| conn.configure_window(win, &raise)),
        StackAction::Lower => conn.configure_window(win, &lower),
        // Lowered before mapping, so it never shows above other windows.
        StackAction::ShowLowered => conn.configure_window(win, &lower).and_then(|_| conn.map_window(win)),
    };
    if let Err(e) = result {
        tracing::debug!("restack failed: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MON: Rect = Rect { x: 0, y: 0, width: 1920, height: 1080 };
    const ME: Window = 100;

    fn w(id: Window, unmanaged: bool, rect: Rect) -> TopLevel {
        TopLevel { id, viewable: true, managed: !unmanaged, input_only: false, rect }
    }
    fn small(id: Window) -> TopLevel {
        w(id, false, Rect { x: 100, y: 100, width: 300, height: 200 })
    }
    fn full(id: Window) -> TopLevel {
        w(id, false, MON)
    }

    #[test]
    fn raise_above_managed_windows_only() {
        let never = |_| panic!("not asked when over_fullscreen");
        let stack = [small(1), w(ME, true, MON), small(2)];
        assert_eq!(decide(&stack, &[ME], ME, MON, true, never), StackAction::Raise);
        let stack = [small(1), w(ME, true, MON), w(3, true, MON)];
        assert_eq!(decide(&stack, &[ME], ME, MON, true, never), StackAction::Keep, "menus/OSDs above: leave");
        let mut hidden = small(4);
        hidden.viewable = false;
        let mut input_only = small(5);
        input_only.input_only = true;
        let stack = [small(1), w(ME, true, MON), hidden, input_only, w(101, true, MON)];
        assert_eq!(decide(&stack, &[ME, 101], ME, MON, true, never), StackAction::Keep);
        // A full-screen window does not matter when over_fullscreen.
        let stack = [w(ME, true, MON), full(6)];
        assert_eq!(decide(&stack, &[ME], ME, MON, true, never), StackAction::Raise);
    }

    #[test]
    fn hides_under_full_screen_windows() {
        let fs = |id| id == 6;
        let me_hidden = TopLevel { viewable: false, ..w(ME, true, MON) };
        // Desktop window (covers, not full-screen) at the bottom: be on top.
        let stack = [full(7), small(1), w(ME, true, MON), small(2)];
        assert_eq!(decide(&stack, &[ME], ME, MON, false, fs), StackAction::Raise);
        let stack = [full(7), small(1), w(ME, true, MON)];
        assert_eq!(decide(&stack, &[ME], ME, MON, false, fs), StackAction::Keep);
        // A full-screen window on our monitor: unmap, and stay unmapped.
        let stack = [full(7), w(ME, true, MON), small(1), full(6)];
        assert_eq!(decide(&stack, &[ME], ME, MON, false, fs), StackAction::Hide);
        let stack = [full(7), small(1), full(6), w(ME, true, MON)];
        assert_eq!(decide(&stack, &[ME], ME, MON, false, fs), StackAction::Hide);
        let stack = [full(7), small(1), full(6), me_hidden];
        assert_eq!(decide(&stack, &[ME], ME, MON, false, fs), StackAction::Keep, "stable once hidden");
        // A small window raised above the full-screen one changes nothing.
        let stack = [full(7), me_hidden, full(6), small(2)];
        assert_eq!(decide(&stack, &[ME], ME, MON, false, fs), StackAction::Keep);
        // It left full-screen (or closed): show again.
        let stack = [full(7), me_hidden, small(1)];
        assert_eq!(decide(&stack, &[ME], ME, MON, false, fs), StackAction::Show);
        // Full-screen on another monitor does not cover ours.
        let other = Rect { x: 1920, ..MON };
        let stack = [w(ME, true, MON), w(6, false, other)];
        assert_eq!(decide(&stack, &[ME], ME, MON, false, fs), StackAction::Raise);
    }

    #[test]
    fn desktop_override_redirect_stays_at_the_bottom() {
        let hidden = TopLevel { viewable: false, ..w(ME, true, MON) };
        assert_eq!(decide_lowered(&[small(1), hidden], &[ME], ME), StackAction::ShowLowered);
        assert_eq!(decide_lowered(&[w(ME, true, MON), small(1), full(2)], &[ME], ME), StackAction::Keep);
        assert_eq!(decide_lowered(&[small(1), w(ME, true, MON)], &[ME], ME), StackAction::Lower);
        // Unmanaged (other widgets, menus) and our own windows below do not count.
        let stack = [w(5, true, MON), w(101, true, MON), w(ME, true, MON), small(1)];
        assert_eq!(decide_lowered(&stack, &[ME, 101], ME), StackAction::Keep);
    }

    #[test]
    fn filter_ignores_plain_moves() {
        let mut f = StackFilter::default();
        let r = |x| Rect { x, y: 0, width: 100, height: 100 };
        assert!(f.configure(1, 0, r(0), &[MON]), "first sight");
        assert!(!f.configure(1, 0, r(50), &[MON]), "moved, same stacking");
        assert!(f.configure(1, 7, r(50), &[MON]), "restacked");
        assert!(f.configure(1, 7, MON, &[MON]), "now covers the monitor");
        assert!(!f.configure(1, 7, MON, &[MON]));
        f.forget(1);
        assert!(f.configure(1, 7, MON, &[MON]));
    }
}
