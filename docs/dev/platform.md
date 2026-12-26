# Platform layer (`horalux-platform`)

The platform crate puts the clock on screen: it takes premultiplied ARGB
[`Frame`](../../crates/horalux-core/src/frame.rs)s from the renderer and shows
them as **click-through overlays** on Wayland (layer-shell), X11 (also
GNOME through XWayland) and Windows. It has no GPU code: pixels go straight into
`wl_shm` buffers, X pixmaps or a Windows bitmap. It plugs into the daemon's single-threaded **calloop**
loop and costs nothing between presents: no timers, no frame callbacks, no
polling, no threads.

Environment detection, the X11 connection retry, Xft/RandR helpers, Wayland
output conversion and the verification approach are adapted from
[Sonolux](https://github.com/break-everything-dev/sonolux) (MIT, same owner).

## API in one page

```rust
pub use calloop; // the daemon must use this calloop (0.14)

impl Overlay {
    pub fn new<D: 'static>(handle: &calloop::LoopHandle<'static, D>, opts: OverlayOptions,
                           on_event: impl FnMut(PlatformEvent, &mut D) + 'static)
        -> Result<Overlay, PlatformError>;
    pub fn present(&mut self, target: &Target, render: &mut dyn FnMut(Scale) -> Frame);
    pub fn set_opacity(&mut self, opacity: f32);       // 0..=1, re-blits cached frames
    pub fn hide(&mut self);                             // destroy surfaces, free buffers
    pub fn showing_on(&self) -> Vec<String>;            // output names (Wayland auto: "auto" until known)
    pub fn is_visible(&self) -> bool;
    pub fn outputs(&self) -> Vec<OutputInfo>;           // logical px, display server order
    pub fn environment(&self) -> EnvironmentInfo;       // live (X11 compositing follows the compositor)
    pub fn backend_name(&self) -> &'static str;         // "layer-shell" | "x11" | "xwayland" | "windows" | "none"
}
pub fn detect_environment() -> EnvironmentInfo;         // probes both servers (doctor, no daemon)

pub struct OverlayOptions { pub backend: BackendChoice, pub namespace: String,
                            pub headless_outputs: Vec<OutputInfo> }
pub enum BackendChoice { Auto, LayerShell, X11, Windows, None } // FromStr: auto|layer-shell|x11|windows|none
pub struct Target { pub anchor: Anchor, pub offset: (i32, i32),
                    pub output: OutputSelector, pub stacking: Stacking } // From<&Position>
pub enum Stacking { AboveAll, AboveWindows, Desktop }   // Stacking::new(layer, over_fullscreen)
#[non_exhaustive] pub enum PlatformEvent {
    OutputsChanged, ScaleChanged, SurfaceClosed { output: Option<String> },
    CompositingChanged { active: bool }, ConnectionLost { reason: String } }
#[non_exhaustive] pub enum PlatformError { NoDisplay, Unsupported(String), Wayland(String),
                                           X11(String), EventLoop(String) }
```

`EnvironmentInfo` implements `Display` (one `key: value` line per field plus
`note:` lines) for `horalux doctor`.

### Contract

* **Events are delivered from the loop, never from inside an `Overlay`
  method.** Source callbacks borrow the shared backend state only to read
  the display connection and *queue* events; the borrow is released before
  `on_event` runs, so `on_event` may call any `Overlay` method (the daemon
  owns the `Overlay` in its loop data `D`). Events queued by a method (a lost
  connection noticed while presenting) are delivered through a calloop
  `Ping`. Repeated notifications are coalesced.
* **What to do with each event:** `OutputsChanged`, `ScaleChanged`,
  `SurfaceClosed`: present again if the clock is visible (a new monitor may
  need a surface; a new scale needs a new render). `CompositingChanged`:
  nothing (the backend already switched modes with its cached frames).
  `ConnectionLost`: exit with status 75; every call is a no-op afterwards and
  the source has removed itself from the loop (a dead socket would otherwise
  wake the loop forever).
* **`present`** creates or updates one surface per selected output and calls
  `render` once per *distinct* scale among them. An empty frame hides the
  clock. A frame equal to the one on screen is not uploaded again (cheap
  re-presents after events). Size changes and moves are applied atomically
  with the new picture.
* **Output selection** (`select.rs`): `auto` = the compositor's choice on
  Wayland (no output given to layer-shell; usually the focused monitor), the
  primary monitor on X11 (RandR) and Windows; `primary` = primary (KDE's output order on
  KWin Wayland, RandR primary on X11) else the first; a name or index that is
  not connected falls back to the primary, so a stale name never makes the
  clock disappear (it moves back on `OutputsChanged` + present); `all` = one
  surface per output.
* **Scale:** the scale passed to `render` is the compositor's preferred scale
  for that surface when known (`wp_fractional_scale_v1`, in 1/120 like
  `Scale`), else the output's (xdg-output logical size, or integer). On X11
  it is `Xft.dpi / 96` for every monitor. When it changes after a present,
  `ScaleChanged` asks for a re-render (once per change).
* **Placement by insets.** `Target::offset` measures to the **visible
  clock**, not to the frame: `Frame::insets()` (transparent margins kept for
  shadows and glows) are excluded. The maths is
  `horalux_core::placement` (`place_frame`, `place_axis`), the single
  placement engine shared with the GUI's preview. On an anchored axis the
  visible edge lands exactly `offset` from the output's edge; on a centred
  axis the visible box is centred, then shifted. Each frame uses its own
  insets (with `output = "all"` and mixed scales, every surface gets the
  frame rendered for its scale). The frame may then stick out of its output:
  that part is **cropped** (the surface or window covers only the part on
  the output), so a shadow never shows up on a neighbouring monitor.
* **`set_opacity`** multiplies the cached frames (same arithmetic as
  `Frame::write_with_opacity`) and shows them again without rendering; it
  also applies to later presents. Without an X11 compositor there is no
  alpha: 0.5 and above shows the clock, below hides it.
* **`hide`** destroys every surface and frees what the backend owns
  (`wl_shm` memory, X server pixmaps, cached frames). The connection stays
  open. The frame memory itself belongs to the caller: with glibc, freed
  heap pages may stay in the process until `malloc_trim`.
* **Stacking** (`Target::stacking`, from `position.layer` and
  `position.over_fullscreen`): `AboveAll` (above full-screen windows too),
  `AboveWindows` (a full-screen window covers it), `Desktop` (above the
  wallpaper and desktop icons, below every window; `over_fullscreen` does
  not apply). A change is applied by the next `present`, at once and without
  a gap: when the backend needs another kind of surface or window for the
  new stacking, it creates it and removes the old one once the new one is
  up. Click-through is the same in every mode.
* Dropping the `Overlay` removes its sources and closes the connection.

## Backend selection

`BackendChoice::Auto` (rule in `env::resolve`, unit-tested):

| Session | Backend | Surface |
|---|---|---|
| Wayland with `zwlr_layer_shell_v1` (KDE Plasma, sway, Hyprland, COSMIC) | **layer-shell** | layer surface per output, `wl_shm` |
| Wayland without it (GNOME/Mutter) | **xwayland** (X11 backend through XWayland) | override-redirect X window |
| X11 | **x11** | override-redirect X window |
| Windows | **windows** | layered window per monitor |
| `backend = none` | headless | nothing |

`auto` connects to Wayland first and never touches X11 when layer-shell is
there (connecting to `DISPLAY` can start XWayland on demand on GNOME). The
Wayland compositor is named from the socket's peer process (`SO_PEERCRED`),
the X11 window manager from `_NET_SUPPORTING_WM_CHECK`, XWayland from its
`XWAYLAND` extension.

## Wayland: layer-shell backend

smithay-client-toolkit 0.21 (pure-Rust `wayland-client`, no libwayland),
`wayland-protocols` (fractional scale, viewporter) and
`wayland-protocols-plasma` (blur, output order).

Surface setup, all before the first commit (verified with `WAYLAND_DEBUG=1`
on sway and KWin):

```
get_layer_surface(surface, output|null, overlay(3) | top(2) | bottom(1), "horalux" | "dock" on KWin 6)
set_exclusive_zone(0)  set_keyboard_interactivity(none)
set_input_region(<region with no rectangles>)          # click-through, always
wp_viewporter.get_viewport   wp_fractional_scale_manager.get_fractional_scale
set_size(logical w, h)  set_anchor(edges)  set_margin(t, r, b, l)    # horalux_core::placement
commit                                                  # no buffer yet
<- configure -> ack (sctk) -> attach buffer, damage, viewport.set_destination, commit
```

* **Layers.** `AboveAll` uses `overlay`, `AboveWindows` uses `top`, and
  `Desktop` uses `bottom`. Observed (screenshots): on KWin 5.27, KWin 6.3 and
  sway 1.9 an `overlay` surface is drawn above an active full-screen window
  and `top` is hidden under it; a `bottom` surface is drawn over a
  full-output `background` surface (standing in for the wallpaper) and under
  ordinary windows. Not `background`: that is where desktop shells put the
  wallpaper, and the order of two surfaces on one layer is up to the
  compositor (Plasma's wallpaper could end up over the clock). A live change
  of layer (either setting) **creates a new surface** on the other layer:
  `set_layer` (layer-shell v2), even committed, does not restack a mapped
  surface on KWin 5.27 (it does on sway). The old surface stays until the
  new one has committed its first buffer (same picture, same place), so the
  switch has no gap.
* **Namespace on KWin.** KWin turns the layer-shell namespace into a
  window type (`dock`, `desktop`, `on-screen-display` ...; anything else is
  an ordinary window), and from Plasma 6 its "Show Desktop" (Meta+D) hides
  every ordinary window, layer-shell ones too, until another window is
  activated (`Workspace::breaksShowingDesktop`). So on KWin 6 the namespace
  is `dock`, like Plasma's panels: Show Desktop leaves the clock alone and
  Overview does not list it. KWin 6 still stacks a layer-shell surface by
  its layer whatever its type, and an exclusive zone of 0 reserves no space.
  KWin 5.27 stacks a typed surface by its type instead (a `dock` would
  neither cover full-screen windows nor sit on the desktop), and its Show
  Desktop raises the desktop rather than hiding windows, so there the
  configured name stays. The two are told apart by the layer-shell version
  KWin advertises (3 on 5.27, 5 from 6.0); KWin itself by its process name
  or KDE-only globals (`layer_namespace`). Other compositors use the
  namespace only for user rules (Hyprland's `layerrule`), so it stays
  `horalux` there.
* **Anchors and margins** come from `layout::surface_layout` (on top of
  core's `place_axis`): the visible
  clock is placed in physical px, the frame around it is cropped to the
  output, and the result becomes an anchored edge, a margin (whole logical
  px, always >= 0) and a sub-logical-pixel padding inside the buffer, so the
  visible edge lands on the exact physical pixel at fractional scales too. A
  centred axis with a shift (or asymmetric insets) is anchored to its start
  edge, which needs the output's logical size (the bound output, else the
  output the surface entered, else the primary); a symmetric, unshifted one
  is left unanchored and centred by the compositor.
* **Why not negative margins.** The protocol allows them, and both
  compositors honour them (tested with screenshots): **sway 1.9** clips the
  overhang at the output edge, but **KWin 5.27** paints it on the
  neighbouring output (a surface on output 2 with margin -100 drew 100 px of
  the frame on output 1's right edge). Cropping ourselves gives the same
  picture on the clock's own output everywhere, never bleeds, and does not
  depend on compositor behaviour.
* **Fractional scaling.** The compositor's `preferred_scale` (1/120) is the
  render scale; the buffer is `round(logical * scale)` and a viewport maps it
  onto the logical size, so buffer pixels land 1:1 on screen pixels
  (`layout::surface_layout`).
  Frames whose size is not an exact multiple are padded by at most a pixel or
  two, on the side away from the anchored edge. Without fractional scale the
  output's xdg-output ratio is used with the viewport; without a viewport,
  the integer `wl_surface.set_buffer_scale`.
* **Buffers.** Two `wl_shm` ARGB8888 buffers per surface, each with its own
  memfd (so a buffer of a new size never waits for the other). A buffer is
  reused after `wl_buffer.release`; if both are busy the picture waits for
  the next release (no tearing, no extra allocation). Pixels are copied with
  the opacity multiply straight into the mapping.
* **Atomic changes.** New size, anchors, margins, buffer, viewport and blur
  region go out in one commit, so a resize or a move never shows a
  half-updated state (checked in the protocol trace on sway).
* **No frame callbacks, no idle traffic.** A commit happens only when the
  picture, opacity or placement changes (0 requests in 2 s of idle, sway).
* **KDE extras.** `org_kde_kwin_blur` behind `Frame::blur_behind()` (region
  converted to surface coordinates, rounded corners approximated by stepped
  rectangles); KWin only advertises it when its OpenGL blur effect runs.
  The global is followed at run time (`BlurGlobal`, an sctk
  `RegistryHandler`): when it appears, it is bound and every surface asks for
  its blur again; when it is removed, the inert proxies are dropped and the
  surfaces carry on without blur. Blur counts as sent only when a manager
  accepted it, so a manager that appears later picks up existing surfaces.
  `kde_output_order_v1` names the primary output (KWin 5.27 offers it to
  ordinary clients).
* **Hotplug.** sctk's output tracking (`wl_output` v4 names, `xdg_output`
  logical geometry) raises `OutputsChanged`; a surface on a removed output is
  closed (`SurfaceClosed`), whether or not the compositor sends `closed`.
* **Connection.** Our own calloop source (`Generic` on a dup of the socket)
  reads with `prepare_read`, dispatches pending events and flushes; any
  error becomes `ConnectionLost` instead of an error out of the daemon's
  `dispatch` (which is what `calloop-wayland-source` does).

## X11 backend (and GNOME through XWayland)

x11rb 0.14 (pure Rust, no Xlib/xcb), extensions SHAPE (input regions), RandR
1.5 (monitors), XFixes (selection notify).

### Why override-redirect

The classic xosd approach: an **override-redirect** window per shown
monitor. No window manager manages it, so it is on every workspace, never
focused, in no taskbar, pager or Alt+Tab, never tiled (i3), never moved, and
it appears exactly where we put it. The EWMH hints a managed window would
need (`_NET_WM_STATE` above/sticky/skip-taskbar/skip-pager,
`_KDE_NET_WM_STATE_SKIP_SWITCHER`, `_KDE_NET_WM_WINDOW_TYPE_ON_SCREEN_DISPLAY`
+ `_NET_WM_WINDOW_TYPE_NOTIFICATION`, `WM_HINTS input = False`,
`_NET_WM_DESKTOP = all`) are still set, for compositors and tools that look.
`_NET_WM_BYPASS_COMPOSITOR = 2` (never unredirect us) and `_COMPTON_SHADOW =
0` (no picom shadow) are honoured by compositors.

A managed `ABOVE` window was tried on Mutter: it stays above a focused
full-screen window just like an override-redirect one (see below), so a
managed type buys nothing for `over_fullscreen` and costs the per-WM
special cases Sonolux needed (tiling, focus stealing, show-desktop). The
desktop layer is different: below windows only the window manager can keep
the clock in order, so there it is managed where that works.

### Desktop layer (`layer = "desktop"`)

The window kind per window manager (`x11/policy.rs`, adapted from Sonolux's
per-WM rules for its desktop visualizer):

| Window manager (`_NET_SUPPORTING_WM_CHECK` name) | Window |
|---|---|
| KWin, Xfwm4, Openbox, Muffin/Marco/Metacity, any other stacking WM | managed, type `NORMAL`, `_NET_WM_STATE_BELOW` |
| Mutter / GNOME Shell (X11 and XWayland) | managed, type `_NET_WM_WINDOW_TYPE_DESKTOP` (Mutter's desktop layer) |
| i3, bspwm, awesome, dwm, xmonad, herbstluftwm, qtile and other tiling WMs; no WM | override-redirect, kept at the bottom by us |

* **Managed windows** carry `STICKY`, `SKIP_TASKBAR`, `SKIP_PAGER`,
  `_KDE_NET_WM_STATE_SKIP_SWITCHER`, `_NET_WM_DESKTOP = all`,
  `WM_HINTS input = False`, `_NET_WM_USER_TIME = 0` (never focused on map),
  Motif hints with no decorations, and `WM_NORMAL_HINTS` with user
  position and size (so the WM keeps our geometry). They are mapped at once:
  the WM keeps them in their layer, and we never restack them. When a WM
  reparents or maps one, the shapes are sent again (WMs that copy the
  client's input shape onto their frame do it on `ShapeNotify`, so the frame
  stays click-through), and `_NET_WM_STATE_DEMANDS_ATTENTION` is removed
  (KWin, Xfwm4 and Mutter set it on an unfocused new window). On Mutter
  the desktop type follows Sonolux: Mutter keeps desktop-type windows in its
  own bottom layer, under every window whatever gets focused.
* **Override-redirect, lowered** (tiling WMs, where a managed window would be
  tiled, and no WM): `stack::decide_lowered` restacks the window to the
  bottom whenever a viewable managed window is below it, from the same
  event-driven stack reads as above (no polling).
* **Switching layers** destroys the window and creates one of the new kind
  (an override-redirect window cannot become managed in place); the new one
  is up before the old one goes.
* **No compositor:** the shaped mode works in every kind (checked on
  Openbox, i3 and no WM by stopping picom).
* **KWin on X11, "Show Desktop":** KWin raises the desktop window (Plasma's
  wallpaper and icons) above every window while it lasts, so the clock is
  covered until it ends (our window stays mapped). `horalux doctor` says so.
* **Tiling WMs:** the clock is visible only where no tiled window covers the
  desktop (an empty workspace, around floating windows).

### Window contents

* 32-bit ARGB visual + colormap (falls back to the root visual, shaped mode
  only, if the server has none).
* The picture lives in a server-side **pixmap that is the window's
  background**: the X server repaints exposed areas itself (no Expose
  handling) and a new picture appears in one step with `ClearArea`. A size
  change fills a new pixmap first, then swaps background, bounding shape and
  geometry and frees the old pixmap, so it never flickers.
* Upload: `PutImage` in bands of about 64 KiB (well under the maximum
  request size) from a small reusable buffer; neither our heap nor x11rb's
  write buffer ever holds a whole frame. MIT-SHM is not used: at one
  240x80 frame per second the upload costs microseconds (CPU measured at 1
  tick per minute), and SHM segments would add a resource to clean up.
* **Click-through:** an empty XShape *input* region, always. Override-redirect
  windows are never reparented, so no WM frame can keep a full input region
  (the Openbox lesson from Sonolux does not apply).
* **No compositing manager** (`_NET_WM_CM_Sn` has no owner): alpha is
  ignored by the X server, so the backend switches to the classic xosd look:
  pixels with alpha >= 50 % become opaque with their un-premultiplied colour,
  and an XShape **bounding** region (y-x-banded rectangles from the alpha
  channel, `geometry::shaped`) cuts away the rest. XFixes selection
  notifications on `_NET_WM_CM_Sn` switch modes live, from the cached frames,
  and raise `CompositingChanged`.
* **KDE blur on X11:** `_KDE_NET_WM_BLUR_BEHIND_REGION` (sent only when it
  changes).

### Stacking (event-driven)

Window managers restack the windows they manage; some (KWin, and any WM
when a client raises itself) put managed windows above an override-redirect
window. While the clock is shown the backend selects `SubstructureNotify` on
the root and, when the stacking order may have changed (a `ConfigureNotify`
whose `above_sibling` changed, a map, a circulate; filtered per window by
`stack::StackFilter`, so moving a window costs nothing), re-reads the
stacking order (`QueryTree` + pipelined attribute requests) and applies
`stack::decide`:

* raise when a **managed** window is above us. "Managed" = not
  override-redirect, or the root-level ancestor of a client in
  `_NET_CLIENT_LIST` (i3's frames are themselves override-redirect). Other
  unmanaged windows above us (menus, tooltips, screen lockers, other OSDs)
  are left alone, so two always-on-top programs never fight;
* `AboveWindows` (`over_fullscreen = false`): while the topmost managed window covering our
  monitor holds a `_NET_WM_STATE_FULLSCREEN` client, the window is
  **unmapped**, and mapped again when that changes. Restacking *below* the
  full-screen window was tried first and is correct in the X stacking order,
  but Mutter's compositor (and, intermittently, Xfwm4's) paints
  override-redirect windows above everything regardless, so it is not
  enough. New windows are created unmapped and mapped by this rule, so they
  never flash above a full-screen window.

Root events are selected only while the clock is shown (plus
`StructureNotify`, which is rare), so a hidden clock is not woken by other
windows. Measured restacks: KWin 2 and none-WM 2 in the test sequence,
Openbox/Xfwm4/i3/Mutter 0 (they never stack managed windows above
override-redirect ones).

### Monitors and scale

RandR 1.5 monitors (falling back to the whole screen) in physical pixels;
`OutputInfo` holds them divided by `Xft.dpi / 96`. Frames are rendered at
that scale and placed in physical pixels with the offset scaled, the visible
clock `offset` from the edges (`horalux_core::placement::place_frame`); a frame sticking out
of its monitor is cropped (`geometry::crop`) so its shadow never appears on
the next monitor. RandR screen/CRTC/output notifications and
the root's `ConfigureNotify` (which is how `xrandr --setmonitor` changes
arrive) raise `OutputsChanged`; windows on a vanished monitor close at once
(`SurfaceClosed`). `RESOURCE_MANAGER` changes (`xrdb`) raise `ScaleChanged`.

### Event reading

The connection is a calloop `Generic` source on a dup of the socket. x11rb
buffers events that arrive while it waits for a reply, so every entry point
ends by draining events (`events.rs`), which also keeps the source from
sleeping on an event that is already read.

### GNOME (Mutter) through XWayland

Mutter has no layer-shell, so `auto` uses XWayland. Verified on headless
Mutter 46: the override-redirect ARGB window is placed from XWayland's RandR
monitor and injected clicks pass through it to a native Wayland window.
Native Wayland windows are invisible to X11, so on GNOME Wayland the clock
always stays above full-screen windows (`over_fullscreen = false` is not
honoured there). In the desktop layer it is a managed desktop-type window,
which Mutter stacks with Wayland and X11 windows alike.

## Windows backend

`src/windows/`: `window.rs` (one window), `monitors.rs`, `stack.rs` (its place
among other windows), `system.rs` (what the thread waits for) and `sockets.rs`
(sockets as event sources).

**The window** is a `WS_POPUP` with `WS_EX_LAYERED`, `WS_EX_TRANSPARENT` (the
mouse goes to what is below, in every process), `WS_EX_NOACTIVATE` and
`WS_EX_TOOLWINDOW` (no taskbar button, not in Alt+Tab). `UpdateLayeredWindow`
gives it place, size and premultiplied ARGB picture in one call, so changes are
atomic, and Windows keeps the picture: nothing is redrawn between ticks. Hidden
means destroyed.

**Monitors** come from `EnumDisplayMonitors`; each has its own scale (the
process is per-monitor DPI aware, version 2). The frame is rendered at that
scale and placed in real pixels by the shared placement engine.

**Stacking** follows events; nothing polls:

* `AboveAll`: topmost, and raised again when another window comes to the front
  (`SetWinEventHook`, out of context: called in our own message loop, nothing
  is injected into other programs).
* `AboveWindows`: the same, but behind a full-screen window. Windows tells
  programs registered as an app bar about full-screen windows
  (`ABN_FULLSCREENAPP`); the clock registers one that takes no space.
* `Desktop`: right above the window that shows the desktop (`Progman`, or the
  `WorkerW` that "Show desktop" raises), below every other window.

Some changes are announced before they are complete, so the order is looked at
once more 400 ms after the last one.

**Waiting:** see "One project, two systems" in
[ARCHITECTURE.md](ARCHITECTURE.md). A socket sets the thread's event through
`WSAEventSelect`, and `SocketSource` reads what happened with
`WSAEnumNetworkEvents` at the start of a round. calloop's own socket sources
must not be used on Windows: they report slightly later than the event, so a
round could miss them for good.

**Announcements** (clock set, time zone, accent colour, monitors, end of the
session) are window messages to top-level windows. The clock's windows come and
go, so one hidden window (`HoraluxControl`) receives them. `horalux stop` closes
that window when the socket does not answer.

## Verification

Everything for Linux runs headless in the container (no GPU, software rendering; picom
runs with shadows on, so the "no shadow" check is meaningful: ordinary windows
get one, the clock does not):
Xvfb 21.1, Xwayland 23.2, picom 10.2 (xrender), Openbox 3.6.1, Xfwm4 4.18, i3
4.23, KWin 5.27.11 (X11, Wayland virtual and nested), Mutter 46.2 (X11 and
headless Wayland), sway 1.9 (headless, pixman renderer).

Checks by pixel use a test pattern from `examples/overlay_demo.rs` (3 px
opaque green border, 40 % white fill, opaque red block, a fully transparent
hole; `--insets N` adds an N px dark translucent "shadow" declared as the
frame's insets) and screenshots (`import`, `grim`), comparing the exact bounding box
of the border colour with the expected rectangle. Click-through is proven
with **injected clicks reaching a logging window underneath**
(`x11_click_logger`, `wl_click_logger`), with a control: an ordinary window
on top does take the click.

**Placement by insets** (`insets_checks` in `scripts/platform/common.sh`):
with a 30 px shadow, the visible panel's edge is exactly 24 px (and 0 px)
from the screen edges for `top-right` and `bottom-left` on sway, KWin
Wayland (nested) and X11 (Openbox); the shadow is drawn beside the panel; at
offset 0 the overhang is cropped (sway/KWin: a 270x110 surface with margins
0, never negative; X11: a 270x110 window inside the monitor). sway also at
scale 1.5 with a 35 px shadow (panel still at 45,30 physical px). KWin with
two outputs: nothing of a cropped frame appears on the neighbour. (Without
an X11 compositor the translucent shadow is cut away by the shape, so that
check is skipped there.)

**Desktop layer** (end of each script): a full-screen "desktop" (a
`background`-layer surface on Wayland, a `_NET_WM_WINDOW_TYPE_DESKTOP`
window on X11 stacking WMs, the root window on i3 and without a WM) and an
ordinary window over half of the clock. Checked: the clock is visible over
the desktop and covered by the window (pixels; GNOME: the X stacking order);
clicks on the clock reach the desktop (2/0), a click on the window reaches
the window; the window kind and hints per WM (above), never focused, empty
input shape; the clock stays under the window after it is activated and
lowered (X11); live switches desktop -> above and above -> desktop with the
window still over it; on X11 the shaped mode (compositor stopped).

| Environment | 9 anchors + offset | Transparency | Above windows (restack) | Over full-screen: on / off | Click-through + control | Desktop layer | Other |
|---|---|---|---|---|---|---|---|
| X11 Openbox + picom | ✓ pixels | ✓ blended; shaped when picom stops, back when it starts | ✓ | ✓ / ✓ (unmapped) | ✓ 4/4, control 1/0; ✓ shaped | ✓ `BELOW` (sticky as desktop = all), clicks 2/0, live ✓, shaped ✓ | insets ✓, workspaces ✓, RandR monitors ✓, Xft.dpi 1.5 ✓, opacity ✓, resize ✓, hide ✓ (67/67) |
| X11 KWin (own compositor) | ✓ | ✓ blended | ✓ (KWin restacks; we re-raise) | ✓ / ✓ | ✓ 4/4, control 1/0 | ✓ `BELOW`, clicks 2/0, live ✓; "Show Desktop" covers it | RandR ✓, Xft.dpi ✓ (56/56, 4 skipped) |
| X11 Mutter (own compositor) | ✓ | ✓ blended | ✓ | ✓ / ✓ | ✓ 4/4, control 1/0 | ✓ desktop type, clicks 2/0, live ✓ | RandR + primary ✓ (58/58) |
| X11 Xfwm4 (own compositor) | ✓ | ✓ blended | ✓ | ✓ / ✓ | ✓ 4/4, control 1/0 | ✓ `BELOW`, clicks 2/0, live ✓ | insets ✓ (59/59) |
| X11 i3 + picom | ✓ | ✓ | ✓ | ✓ / ✓ | ✓ 4/4, control 1/0 | ✓ lowered override-redirect, live ✓, shaped ✓ | (65/65) |
| X11 no WM + picom | ✓ | ✓; shaped fallback ✓ | ✓ (client raises: 2 restacks) | n/a | ✓ 4/4, control 1/0 | ✓ lowered override-redirect (re-lowered when a window lowers itself), live ✓, shaped ✓ | (58/58) |
| Wayland sway | ✓ pixels | ✓ blended | ✓ overlay layer | ✓ / ✓ (overlay / top) | ✓ 4/4, control 1/0 (virtual pointer) | ✓ bottom layer, clicks 2/0, live ✓ | insets ✓ (also at 1.5), fractional 1.5 ✓ (360x120 buffer, 1:1), hotplug ✓, atomic resize ✓, idle 0 requests ✓ (61/61) |
| Wayland KWin 5.27 (virtual) | protocol | | | layer 3 / 2 | protocol: empty input region | | fractional 1.5 ✓, KDE output order (primary) ✓, blur: not offered without GL |
| Wayland KWin 5.27 (nested in Xvfb) | ✓ pixels | ✓ blended | ✓ | ✓ / ✓, live switch ✓ | ✓ 4/4 real `wl_pointer` clicks, control 1/0 | ✓ bottom layer, clicks 2/0, live ✓; "Show Desktop" keeps the clock on top, the raised desktop covers the desktop layer | insets ✓, two outputs at 150 % ✓ (58/58, 4 skipped) |
| Wayland KWin 6.3.4 (virtual + nested) | ✓ pixels | ✓ blended | ✓ | ✓ / ✓, live switch ✓ | ✓ 4/4, control 1/0 | ✓ bottom layer, clicks 2/0, live ✓; "Show Desktop" keeps the clock on both layers (`dock` namespace) | insets ✓ at 100 %; 150 % not applicable (see notes) (57/57, 4 skipped) |
| GNOME: Mutter Wayland + XWayland | ✓ window geometry | not observable (no screenshots) | | ✓ / ✗ (limitation) | ✓ 4/4 to a native Wayland window, control 1/0 | ✓ desktop type (X stacking order, not pixels), clicks 2/0, live ✓ | auto → xwayland ✓ (25/25) |

Performance (`scripts/verify-perf.sh`, release build, `overlay_demo`
presenting a changed 240x80 frame once per second for 60 s; the demo's own
renderer is trivial, so this is the backend's cost):

| Backend | RSS | CPU over 60 s | Wake-ups per present | Idle (20 s) | After `hide` |
|---|---|---|---|---|---|
| X11 (Xvfb + picom) | 3.8 MiB | 1 tick (0.017 %) | ~2 (timer + 1 X event) | 0 wake-ups, 0 ticks | X server pixmaps 2812 → 0 KiB |
| layer-shell (sway) | 3.8 MiB | 1 tick (0.017 %) | ~2 (timer + `wl_buffer.release`) | 0 wake-ups, 0 ticks | `wl_shm` memory 2816 → 0 KiB |

(1200x600 frame for the `hide` measurement. Process RSS drops by the shm
size on Wayland; the caller's freed frame stays in glibc's heap on both.)

**Windows** (`scripts/verify-windows.ps1`, release build, on GitHub's Windows
Server 2025 machines, whose session has a real desktop with Explorer and one
1024x768 or larger monitor at 100 %): window styles, place, picture, injected click to
the window below, focus, seconds, hide and show, above and behind a full-screen
window, the desktop layer and "Show desktop", processor time while idle and hidden,
start at login, and the settings window (Direct3D 12 on WARP). Not checked there:
other scales, several monitors, a GPU, sleep and resume, real games.

### How to reproduce

```sh
cargo build -p horalux-platform --examples
scripts/verify-x11.sh openbox 51     # kwin 52, mutter 53, xfwm4 54, i3 55, none 56
scripts/verify-sway.sh
scripts/verify-kwin-wayland.sh 57    # virtual + nested KWin
scripts/verify-gnome.sh              # headless Mutter + XWayland
cargo build -p horalux-platform --examples --release && scripts/verify-perf.sh 60 58
```

Each script starts its own servers (displays :50-:69, Wayland sockets
`wayland-hx-plat-*`, a private `XDG_RUNTIME_DIR`), prints `PASS`/`FAIL`/`SKIP`
lines and kills what it started (also what outlives its parent, such as the
bus of `dbus-run-session`: every process carries an `HX_PLAT_RUN` marker in
its environment). Xfwm4 runs with a private `XDG_CONFIG_HOME`, since a
`use_compositing = false` saved by an earlier session would silently turn its
compositor off. Helpers: `examples/overlay_demo.rs`
(`--anchor --offset --output --over-fullscreen --flip-after --layer
--layer-after --insets --seconds --size --tick --grow --fade --opacity --blur
--hide-after --env`), `x11_click_logger` (also as a desktop-type window),
`wl_click_logger` (also as a `background`-layer surface),
`wl_virtual_pointer` (gives headless sway a pointer for
`swaymsg seat - cursor`), `x11_probe` (root background, shape rectangles,
stacking order, lowering a window, XRes pixmap bytes),
`scripts/platform/common.sh`, `scripts/platform/mutter_rd.py` (Mutter
RemoteDesktop input).

The daemon path was checked by hand on headless sway with `WAYLAND_DEBUG`:
`horalux set position.layer desktop` on a running daemon creates a surface
on the bottom layer at once (hidden under a full-screen window), and
`horalux set position.layer above` brings it back on the overlay layer.

Sandbox notes: `kwin_wayland`'s file capability cannot be exec'd in a
container; a plain copy runs. KWin runs with `--no-lockscreen` (its screen
locker would start after 5 minutes). **KWin 6.3.4** was tested by
downloading Ubuntu 25.04's `kwin-wayland` with its dependency closure
(`apt-get download` with a private sources list, no system change),
extracting the packages and starting KWin with their own glibc loader
(`KWIN_FORCE_OWN_QPA=1`, `QT_PLUGIN_PATH`); `KWIN=/path/to/wrapper
scripts/verify-kwin-wayland.sh` runs the whole script against it. KWin 6's
`--scale` only sizes the nested window (the outputs stay at scale 1), so
fractional scaling was not verified on KWin 6; the script reads the scale
KWin actually applied. KWin's virtual backend has no input devices,
so clicks go through KWin nested in an Xvfb window. Xvfb needs `-noreset`
(it resets when the last client leaves, dropping the root background).
"Show Desktop" is toggled by a KWin script calling
`workspace.slotToggleShowDesktop()` (what Meta+D runs): KWin's D-Bus
`showDesktop(true)` is undone as soon as the calling client leaves the bus,
so a one-shot `dbus-send` cannot hold it. The stand-in desktop takes
keyboard focus on demand, as plasmashell's does, because KWin gives Show
Desktop up when it cannot focus a desktop window. Mutter picks XWayland's
display number itself. Headless Mutter has no
screenshot path without PipeWire.

## Known limitations

* GNOME Wayland: the clock is an XWayland window; it stays above full-screen
  Wayland windows even with `over_fullscreen = false`, and fractional
  scaling follows XWayland's (usually scaled-up) rendering.
* X11 without a compositing manager: no translucency (shaped, opaque
  pixels), fades are all-or-nothing.
* X11 `over_fullscreen = false` relies on `_NET_WM_STATE_FULLSCREEN` (EWMH
  WMs); full-screen windows of WMs without EWMH are not detected.
* While shown on X11, moving windows wakes the process: after a batch of
  pure moves the connection is not read for 100 ms (`overlay::MOVE_PAUSE`),
  so a drag costs ~10 wake-ups per second instead of ~60, and a restack
  right after a move is answered up to 100 ms late; idle desktops cost
  nothing. Daemon measurements: `docs/dev/performance.md`.
* KDE blur on Wayland could not be observed (KWin offers the protocol only
  with its OpenGL blur effect).
* Desktop layer: KWin's "Show Desktop" on X11 and on KWin 5.27 Wayland
  covers the clock while it lasts (it raises Plasma's desktop window over
  everything; KWin 6 Wayland hides windows instead and keeps the clock); on tiling WMs
  only uncovered desktop shows it; on GNOME Wayland its order against
  native Wayland windows comes from Mutter's single stack and was checked
  through the X stacking order only. Real desktop shells (plasmashell,
  xfdesktop, GNOME's desktop icons) were stood in for by test windows.
* Windows: no program outside a game can draw over *exclusive* full screen;
  `UpdateLayeredWindow` cannot blur what is behind the panel.
* Not verified anywhere: real GPUs and input devices, a full Plasma or GNOME
  Shell session (plasmashell, panels, effects), Hyprland and COSMIC (same
  protocols as sway), multi-monitor Wayland with mixed scales, real HiDPI
  hardware.
