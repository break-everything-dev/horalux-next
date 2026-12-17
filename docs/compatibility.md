# Compatibility: what was tested, and what was not

Horalux is new, so here is exactly what has been tried rather than a list of
promises. Everything below was tested **headlessly in a container without a
GPU**: virtual X servers, headless or nested compositors, screenshots checked
pixel by pixel, and injected (fake) mouse clicks. That is a good way to check
the logic, and no substitute for your real desktop. Please treat the ✗ and ~
marks as invitations to report back.

**Legend:** ✓ checked and working. ~ partly checked (see the note). ✗ not
checked or not possible.

## The on-screen clock, by environment

| Environment | Placed correctly (all 9 positions) | Transparent | Stays above windows | Above full-screen windows (`over_fullscreen = true`) | Hidden by full-screen windows (`over_fullscreen = false`) | Click-through |
|---|---|---|---|---|---|---|
| **KDE Plasma 5, Wayland** (KWin 5.27) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ [1] |
| **KDE Plasma 6, Wayland** (KWin 6.3) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ [6] |
| KDE Plasma 5, X11 (KWin 5.27) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| KDE Plasma 6, X11 | ✗ | ✗ | ✗ | ✗ | ✗ | ✗ |
| GNOME, Wayland (Mutter, through XWayland) | ✓ [2] | ~ [2] | ✓ | ✓ | ✗ [3] | ✓ |
| GNOME, X11 (Mutter) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| sway (and other wlroots compositors) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| Xfce (Xfwm4 with its compositor) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| Openbox + picom | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| i3 + picom | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| Any X11 window manager **without** a compositor | ✓ | ~ [4] | ✓ | ✓ | ✓ | ✓ |
| Hyprland, COSMIC, river, other layer-shell compositors | ✗ [5] | ✗ | ✗ | ✗ | ✗ | ✗ |

On every environment the clock is never focused, never shows up in a taskbar,
pager or Alt+Tab, and is on every workspace (checked where the window manager
has workspaces). On KDE Plasma Wayland, "Show Desktop" (Meta+D) leaves the
clock on screen (KWin 5.27 and 6.3; for the desktop layer on Plasma 5 see
note [a] below).

### Also checked

* **Fractional scaling** (125 %, 150 % ... as KDE users often run): checked at
  150 % on KWin 5.27 (also with two monitors) and sway; not yet on KWin 6.
  The clock is rendered at exactly 1.5× and shown pixel for pixel, so text
  stays sharp.
* **HiDPI on X11** (`Xft.dpi`, as KDE, GNOME and Xfce set it): checked at
  144 dpi (1.5×), including a change while the clock is shown.
* **Several monitors:** `output = "all"`, a named monitor and the primary
  monitor, monitors added and removed while the clock is shown (sway,
  KWin's primary output, X11 RandR monitors).
* **Turning the compositor off and on** (X11): the clock switches between
  translucent and the shaped look by itself.
* **Changing "above full-screen windows" while the clock is shown** applies at
  once (KWin 5.27 and 6.3, sway, X11).
* **Distances are measured to the clock itself**, not to its shadow: with
  `offset = [24, 24]` the panel's edge is exactly 24 px from the screen edges
  (24 logical px, 36 pixels, at 150 %); with `[0, 0]` it touches them and the
  shadow is cut at the screen edge rather than spilling onto the next monitor.
* **Fades and size changes:** opacity changes and frames growing and
  shrinking keep the clock exactly in its corner; the new size and the new
  picture are applied together (checked in the Wayland protocol on sway).
* **Cost:** about 10-11 MB of memory (RSS) while the clock is shown, 0.07 %
  of a CPU core with seconds shown and nothing measurable without; no
  wake-ups while hidden or paused, and the memory of a hidden clock goes back
  to the system. Details: [What Horalux costs](performance.md).

### Notes

1. KWin was run nested inside a virtual X display, which made screenshots and
   real pointer clicks possible: every click on the clock reached the window
   behind it. This is KWin's own Wayland server, but not a full Plasma
   desktop on real hardware. Glass styles ask KWin to blur behind the panel;
   that could not be observed (KWin's blur needs a GPU). Horalux follows the
   blur protocol coming and going at run time (the Blur effect switched on or
   off, or the GPU appearing or vanishing); that path could not be exercised
   here either, because KWin in this sandbox never offers the protocol.
2. GNOME's compositor has no layer-shell protocol, so the clock is an X11
   window through XWayland there. Its position was checked from the window
   geometry; headless GNOME offers no screenshots, so transparency was not
   seen.
3. The XWayland window cannot see GNOME's native Wayland windows, so on GNOME
   Wayland the clock stays above full-screen windows even with
   `over_fullscreen = false`.
4. Without a compositor, X11 cannot blend: the clock is drawn like the
   classic `osd_clock` (solid pixels, cut to shape), and fades become a
   simple show/hide. Start a compositor (picom, or your window manager's
   own) for smooth edges.
5. Hyprland, COSMIC and other compositors with the layer-shell protocol use
   the same code path as KDE Plasma and sway, so they are expected to work,
   but nobody has checked yet.
6. KWin 6.3.4 (from Ubuntu 25.04 packages, run without installing them) passed
   the same checks as KWin 5.27, at 100 % scale only: the test setup could not
   give KWin 6's virtual monitors a fractional scale. This is KWin's Wayland
   server, not a full Plasma 6 session; Plasma 6 on X11 was not tested.

Versions used: KWin 5.27.11 (Plasma 5) and 6.3.4 (Plasma 6, Wayland only), Mutter 46, sway 1.9, Xfwm4 4.18, Openbox 3.6, i3
4.23, picom 10.2, Xvfb 21.1, XWayland 23.2. How each check works, and the
commands to repeat them, are in the developer document,
[`dev/platform.md`](dev/platform.md#verification).

## The clock on the desktop (`layer = "desktop"`)

With `position.layer = "desktop"` the clock sits on the desktop like a
widget: above the wallpaper and desktop icons, below every window. It stays
click-through, and switching between `above` and `desktop` applies at once.
Each environment was checked with a stand-in desktop (a full-screen
"desktop" window, or the wallpaper layer on Wayland) and an ordinary window
over half of the clock.

| Environment | How the clock is shown | Visible on the desktop | Covered by windows | Click-through to the desktop | Live switch both ways |
|---|---|---|---|---|---|
| **KDE Plasma 5, Wayland** (KWin 5.27) | layer-shell `bottom` layer | ✓ [a] | ✓ | ✓ | ✓ |
| **KDE Plasma 6, Wayland** (KWin 6.3) | layer-shell `bottom` layer | ✓ | ✓ | ✓ | ✓ |
| KDE Plasma 5, X11 (KWin 5.27) | window kept below others | ✓ [a] | ✓ | ✓ | ✓ |
| GNOME, Wayland (through XWayland) | desktop-type window | ~ [b] | ~ [b] | ✓ | ✓ |
| GNOME, X11 (Mutter) | desktop-type window | ✓ | ✓ | ✓ | ✓ |
| sway | layer-shell `bottom` layer | ✓ | ✓ | ✓ | ✓ |
| Xfce (Xfwm4) | window kept below others | ✓ | ✓ | ✓ | ✓ |
| Openbox + picom | window kept below others | ✓ | ✓ | ✓ | ✓ |
| i3 + picom | kept at the bottom by Horalux | ✓ [c] | ✓ | ✓ | ✓ |
| Any X11 window manager **without** a compositor | as above, cut to shape | ✓ | ✓ | ✓ | ✓ |

The clock also stays below a window that is activated or lowered (X11), is
never focused, and does not show up in a taskbar, pager or Alt+Tab.

a. **Plasma 5, and Plasma on X11:** "Show Desktop" raises Plasma's desktop
   over every window, so it covers a clock on the desktop layer until you
   leave it. `horalux doctor` says so. Plasma 6 on Wayland hides the windows
   instead and the clock stays.
b. **GNOME Wayland:** headless GNOME offers no screenshots, so the clock's
   place under other windows was read from the window order, not seen.
c. **Tiling window managers:** the desktop shows only where no tiled window
   covers it, so the clock is seen on an empty workspace or around floating
   windows.

Not tested: real desktop shells drawing the wallpaper and icons
(`plasmashell`, `xfdesktop`, GNOME's desktop icons extension); test windows
stood in for them.

## Never verified anywhere

* **Real hardware:** real GPUs, displays, mice and keyboards.
* **Plasma 6 / KWin 6** beyond the checks in note 6: fractional scaling, X11
  sessions, and a real Plasma 6 desktop.
* **Full desktops:** Plasma with `plasmashell` and its panels and effects,
  GNOME Shell with extensions, Xfce with real panels.
* **Hyprland, COSMIC, Cinnamon, MATE**, and other desktops.
* **Multi-monitor setups with different scales** on Wayland.

If your setup is not in the table, run `horalux doctor` and tell us what it
says, whether the clock worked or not:
<https://github.com/break-everything-dev/horalux/issues>.
