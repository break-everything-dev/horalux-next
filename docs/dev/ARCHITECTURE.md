# Horalux architecture

Horalux is a clean-room, MIT-licensed successor to the classic X11 `osd_clock`
(Jon Beckham, 2001, GPL-2.0, built on libxosd). It shows the time as a
transparent, **always click-through** on-screen display in a corner of the
screen, on X11 and Wayland (KDE Plasma first, then GNOME, wlroots compositors
and the common X11 window managers) and on Windows. It can stay on screen or flash the time
at intervals. A **daemon** owns the one and only on-screen clock; the **CLI**
and the **GUI** are clients of that daemon.

> **Clean-room rule.** `osd_clock` and libxosd are GPL. Do not copy,
> translate or paraphrase their code. Use only their publicly documented
> *features* (strftime format, top/bottom, offset, shadow, colour, "n times
> per hour") as inspiration. The same goes for any other project you look at:
> take ideas, never code, unless it is MIT/Apache/BSD/Zlib/CC0/Unlicense, and
> then record the attribution in `THIRD_PARTY.md`. Sonolux
> (`break-everything-dev/sonolux`, MIT, same owner) is the exception: adapt its
> code freely and say "adapted from Sonolux" in a module comment.

## Goals, in priority order

1. **Negligible cost.** A background clock must be invisible in `top`. Targets
   for the daemon, measured on a real session: **RSS ≤ 12 MB** with a system
   font (≤ 8 MB with a built-in procedural font), **0 wake-ups between ticks**,
   one wake-up per minute (or per second only when seconds are shown), **CPU
   ≈ 0.0 %** averaged over a minute. No GPU, no GL/EGL, no threads in the
   daemon, no polling loops.
2. **Always click-through**, on every backend, with no option to turn it off:
   every pointer event passes to whatever is below.
3. **Correct**: right time after suspend/resume, clock changes, DST and
   timezone changes; never two clocks; never a stuck or stale display.
4. **Beautiful**: 20+ polished styles (classic and modern), any installed font,
   crisp at any scale, stable layout (digits do not jiggle).
5. **KDE Plasma first** (Wayland, then X11), then GNOME, sway/Hyprland/wlroots,
   Xfce, Openbox, i3 and friends.
6. **Maintainable**: small crates with clear contracts, documented, tested,
   `clippy -D warnings` clean, no `unsafe` outside tiny audited FFI spots.

## Crates

```
crates/
  horalux-core      pure Rust, no display or font code: config, styles (schema +
                    built-ins), time formatting, scheduling, placement maths,
                    IPC protocol + transport, XDG paths, Frame type
  horalux-render    software renderer: fonts (fontconfig), shaping, faces
                    (digital, analog, binary, word), effects; Frame out
  horalux-platform  on-screen surfaces from Frames: Wayland layer-shell + wl_shm,
                    X11 (also XWayland) with ARGB visual + XShape, Windows
                    layered windows; outputs, environment detection
  horalux           the `horalux` binary: daemon + CLI (one binary, small)
  horalux-gui       the `horalux-gui` binary: settings window (egui), a client
                    of the daemon
crates/horalux-core/styles/   built-in styles, one TOML file each (embedded by build.rs;
                    display order in styles/order.txt)
dist/               systemd user unit, .desktop files, AppStream metainfo, icon,
                    Windows installer script
scripts/            verification scripts (compositors, click-through, perf)
docs/               user docs (Sphinx + MyST, Read the Docs) and docs/dev/
```

Dependency direction (no cycles, no other edges):

```
horalux-core  <-  horalux-render  <-  horalux (daemon/CLI)  ->  horalux-platform -> horalux-core
                                  <-  horalux-gui
```

`horalux-render` and `horalux-platform` do **not** depend on each other; they
meet at `horalux_core::frame::Frame`. The GUI never links the platform crate
(it never draws an on-screen clock itself: it previews in its own window and
drives the daemon's clock over IPC).

## Runtime model

```
               +---------------------- horalux daemon (one per user session) ---------------------+
 horalux CLI --|-> IPC (Unix socket, NDJSON)                                                      |
 horalux-gui --|->     |                                                                         |
               |   calloop event loop (single thread)                                            |
               |     sources: IPC listener + clients | realtime timerfd (ticks, schedule)         |
               |              display connection (Wayland or X11) | signals (TERM/INT/HUP)       |
               |     state:   Config -> Scene -> Renderer -> Frame(s) -> Overlay surfaces        |
               +-----------------------------------------------------------------------------------+
```

* **Single instance.** The daemon takes an exclusive `flock` on
  `<runtime_dir>/daemon.lock` before anything else. If the lock is held, it
  says so and exits with status 0 (`horalux start` treats that as success).
  Only the lock holder may remove a stale socket and bind
  `<runtime_dir>/horalux.sock`. `runtime_dir` is `$XDG_RUNTIME_DIR/horalux`
  (mode 0700), or `/tmp/horalux-$UID` when `XDG_RUNTIME_DIR` is unset (must be
  a 0700 directory owned by us, else refuse). Clients refuse sockets served by
  another uid (`SO_PEERCRED`).
* **CLI and GUI never draw the clock.** They talk to the daemon. If no daemon
  is running, `horalux start`, `horalux gui` and the GUI itself start one
  (through systemd when the user unit is installed, otherwise as a detached
  child: `setsid`, stdio to `$XDG_STATE_HOME/horalux/daemon.log`) and wait
  until it answers `Ping`. Commands that only change settings work without a
  daemon by editing the config file.
* **Ticks.** The daemon sleeps until the next moment the picture changes: the
  next second when seconds are shown (digital `%S`, analog second hand, binary
  seconds), otherwise the next minute. Timers are **absolute `CLOCK_REALTIME`
  timerfds with `TFD_TIMER_CANCEL_ON_SET`** (via `rustix`), wrapped as a
  calloop source. That way the clock is right immediately after suspend/resume
  (a monotonic timer would sleep through the suspend) and after the time or
  timezone is changed (the cancel wakes us; we recompute). Never `sleep(1)`.
* **Interval ("flash") mode.** The clock appears every `behavior.every`
  (aligned to local wall-clock boundaries counted from local midnight: every
  5 min means :00, :05, :10 ...), stays for `behavior.duration`, fades in and
  out over `behavior.fade`. While hidden, surfaces and buffers are destroyed
  (memory goes back) and the only thing alive is one timer.
* **Show / hide / toggle / flash.** `hide` pauses the clock (nothing is shown,
  not even interval flashes) until `show`; `toggle` flips that. Paused state is
  runtime only (a restart resumes). `flash [DURATION]` shows the clock now for
  DURATION (default `behavior.duration`) in any mode, even when paused. Bind
  `horalux flash` or `horalux toggle` to a global shortcut in your desktop.
* **Config ownership.** While the daemon runs it is the only writer of
  `config.toml`: IPC changes apply live and are saved (atomically, comments
  preserved via `toml_edit`, debounced ~500 ms). Without a daemon, the CLI edits
  the file the same way. `SIGHUP` or `horalux reload` re-reads the file after
  hand edits.
* **Lifetime.** If the display connection is lost (compositor exit or crash)
  the daemon exits with status 75 (`EX_TEMPFAIL`) so systemd can restart it
  (`Restart=on-failure`) and so it stops with the session. `SIGTERM`/`SIGINT`
  exit 0 after removing the socket.
* **Autostart.** `horalux autostart enable` installs and enables a systemd user
  unit (`WantedBy=graphical-session.target`, `PartOf=graphical-session.target`,
  `After=graphical-session.target`); Plasma 6 and GNOME reach that target.
  Without a systemd user session it writes an XDG autostart entry instead.
  `autostart status` reports which is active; `disable` removes both.

## One project, two systems

Windows is not a port kept beside this one: it is the same crates, with a second
implementation behind the few seams where the systems differ. Everything else
(settings, styles, formats, schedule, placement, faces, effects, the protocol, the
daemon's logic, the commands and the settings window's pages) is shared, and a
change to it needs no second edit.

| Seam | Linux | Windows |
|---|---|---|
| Folders (`horalux_core::paths`) | XDG | `%APPDATA%`, `%LOCALAPPDATA%`; `XDG_*` and `HORALUX_*` win on both |
| Local sockets (`horalux_core::local`) | `std` | `uds_windows` (`AF_UNIX`) |
| Accent colour, locale (`desktop.rs`, `format.rs`) | KDE, GNOME; `LC_TIME` | registry; regional format |
| Finding fonts (`horalux-render/src/fonts/`) | `fontconfig.rs` | `directwrite.rs`, same `Session` |
| The clock's window (`horalux-platform/src/`) | `wayland/`, `x11/` | `windows/` |
| Waiting (`horalux_platform::dispatch`) | calloop | `windows/system.rs`, then calloop |
| Timer, clock and time zone changes, stop (`horalux/src/daemon/`) | `timer.rs`, `watch.rs` (timerfd, inotify, signals) | `windows.rs` (waitable timer, window messages) |
| Start at login (`horalux/src/`) | `service.rs`, `commands/autostart.rs` | `service_windows.rs`, `commands/autostart_windows.rs` |
| Settings window graphics | OpenGL | Direct3D 12 |

Rules for this: put a difference behind the seam it belongs to, not into shared
code; keep both sides of a seam to one interface; prefer a dependency that covers
both systems. What each dependency is for on Windows is in `Cargo.toml`.

**The daemon is one thread on Windows too.** calloop can wait for sockets there,
but not for windows or a wall-clock timer. So the thread waits in
`MsgWaitForMultipleObjectsEx` for one event (sockets, Ctrl+C, its own wake-ups), one
absolute waitable timer and the message queue, and then lets calloop run what is
ready. There is still no polling and no wake-up between ticks.

## Configuration (`$XDG_CONFIG_HOME/horalux/config.toml`)

Every key is optional; an empty or missing file is valid. Types live in
`horalux_core::config` and are the single source of truth (the CLI's
`set`/`get`, the GUI and the docs all follow them).

```toml
[clock]
face = "digital"          # digital | analog | binary | word
time = "24h"              # 24h | 12h | none
seconds = false
date = "none"             # none | short | long | weekday | iso, or a custom pattern
date_position = "below"   # below | above | before | after
custom = ""               # full custom pattern; when set it replaces time+date
timezone = "local"        # local, or an IANA name such as "Europe/Berlin"
locale = "auto"           # auto (LC_TIME / LANG) or e.g. "de_DE"; month and day names

[clock.analog]
size = 140                # dial diameter, logical px
second_hand = true
numerals = "quarters"     # none | quarters | all | roman
ticks = "hours"           # none | hours | minutes

[clock.binary]
layout = "bcd"            # bcd (one column per digit) | binary (one row per unit)
labels = false            # show H M S labels

[clock.word]
precision = "five"        # exact | five | quarter
layout = "sentence"       # sentence | grid

[appearance]
style = "glass"           # built-in or user style id (see `horalux style list`)
font = ""                 # override the style's font family ("" keeps it)
color = ""                # override the main colour, "#rrggbb" or "#rrggbbaa"
scale = 1.0               # overall size multiplier (0.25 .. 8)
opacity = 1.0             # overall opacity (0.05 .. 1)

[appearance.override]     # advanced: any style key, merged over the chosen style

[position]
anchor = "top-right"      # top-left | top | top-right | left | center | right |
                          # bottom-left | bottom | bottom-right
offset = [24, 24]         # logical px. On an anchored axis: distance inwards from
                          # that edge. On a centred axis: signed shift (+ right/down).
output = "auto"           # auto (compositor's choice / X11 primary) | all | primary |
                          # a connector name such as "DP-1" | a 0-based index
over_fullscreen = true    # true: above full-screen windows; false: hidden under them

[behavior]
mode = "always"           # always | interval
every = "5m"              # interval mode: period, aligned to the wall clock
duration = "8s"           # interval mode and `flash`: how long it stays
fade = "250ms"            # fade in/out; "0s" disables
```

Durations are strings: `"250ms"`, `"8s"`, `"5m"`, `"1h"`, `"1h30m"`
(`horalux_core::duration`). Unknown keys are reported by `horalux config check`
and logged by the daemon as warnings, never fatal; invalid values fall back to
the default with a warning (a typo must never stop the clock from starting).

### Formats (`horalux_core::format`)

The digital face shows `time` and `date` (or `custom`) through one formatter:
**strftime** (chrono's specifier set, implemented in `format/strftime.rs`; month
and day names from glibc's locale data via `pure-rust-locales`) plus Horalux
extensions written `%{name}`:

| Token | Meaning | Example |
|---|---|---|
| `%{unix}` | Unix timestamp | `1797955200` |
| `%{hex}` | Seconds since local midnight, hex | `0x9A3F` |
| `%{bin}` | `HH:MM` in binary | `1010:010111` |
| `%{beat}` | Internet time, `@` + beats (UTC+1 days, 1000 beats) | `@431` |
| `%{words}` | Time in words, exact | `ten twenty-three` |
| `%{fuzzy}` | Fuzzy time (respects `clock.word.precision`) | `quarter past ten` |
| `%{doy}` | Day of year | `349` |
| `%{week}` | ISO week | `51` |
| `%{tz:Area/City}` | Wall time in another zone, `HH:MM` | `%{tz:Asia/Tokyo}` |
| `%{day%}` | Percentage of the day elapsed | `42%` |

`\n` (a real newline) separates lines; line 1 is the primary line, later lines
are drawn at the style's secondary size. `format::needs_seconds(pattern)`
tells the daemon whether to tick every second.

## Styles (`horalux_core::style`, files in `styles/`)

A style is a TOML file: metadata (`id`, `name`, `description`, `tags`) plus
text, panel, outline, shadow and glow settings, and colours for the analog,
binary and word faces (derived from the text colour when absent). Built-ins are
embedded in the binary; user styles live in `$XDG_DATA_HOME/horalux/styles/`
and override built-ins with the same id. `[appearance.override]` is merged over
the chosen style as TOML before deserialising, so any style key can be
overridden. Fonts may be a system family name, a fontconfig pattern, or a
built-in procedural font (`builtin:segment`, `builtin:dotmatrix`, ...) that
needs no font file at all. The full schema is documented in
`docs/custom-styles.md` and in the rustdoc of `horalux_core::style`.

Target: **at least 20 built-in styles**, a mix of classics (the original
xosd green-with-shadow look, terminal, LCD seven-segment, VFD dot matrix,
nixie, amber CRT) and modern ones (glass, minimal, pill, neon, gradient,
outline, poster, paper, Breeze-like, and palettes from popular open themes such
as Catppuccin, Nord, Dracula, Gruvbox, Tokyo Night, Rosé Pine, Solarized,
credited in `THIRD_PARTY.md`). Every style must look good on every face.

## Rendering (`horalux-render`)

* **Software only.** `tiny-skia` paths and fills, text outlines from `skrifa`
  (fontations), shaping with `harfrust` so `tnum` (tabular digits) and
  kerning work; colour emoji from CBDT/sbix bitmaps. Fonts are found through
  **fontconfig** (`dlopen`, so it is not a hard link-time dependency), which
  honours the user's aliases and is fast because it uses fontconfig's cache.
  Missing glyphs fall back through fontconfig. A small bundled font is the last
  resort.
* **Output:** `horalux_core::frame::Frame`, premultiplied ARGB32
  (`0xAARRGGBB` in a `u32`, i.e. bytes B,G,R,A on little-endian), which is
  exactly `wl_shm` `ARGB8888` and the X11 32-bit ARGB visual: no conversion in
  the platform layer.
* **Stable layout:** the frame size for a given scene and scale does not change
  from tick to tick (digits are laid out at the width of the widest digit, or
  tabular figures). It changes only when the configuration, the date width or
  the scale changes.
* **Scale:** rendered at the output's scale (integer or fractional), so text is
  crisp on HiDPI.
* **Caching:** static layers (panel, dial, binary grid) are cached; a tick
  re-renders only what changed. Rendering a frame must take well under 2 ms.
* **Opacity** for fades is a cheap multiply of a cached frame.
* **Insets:** every frame records the transparent margins it keeps around the
  visible clock for shadows and glows (`Frame::insets`). Placement measures
  `position.offset` to the visible clock, not to those margins.
* **Size cap:** frames never exceed 2048 px on a side; the effective scale is
  reduced (with one warning) rather than clipping the clock.
* **Time:** `jiff` (system tzdata at run time, no embedded database);
  localised month and day names come from `pure-rust-locales` through
  `horalux_core::format`'s own strftime engine.

## Platform (`horalux-platform`)

Surfaces are fed `Frame`s; there is no GPU code at all.

| Session | Backend | Overlay window | Click-through |
|---|---|---|---|
| Wayland with `zwlr_layer_shell_v1` (KDE Plasma, sway, Hyprland, wlroots, COSMIC) | layer-shell + `wl_shm` | layer `overlay` (`top` when `over_fullscreen = false`), anchors + margins, `keyboard_interactivity = none`, exclusive zone 0 | empty input region |
| Wayland without layer-shell (GNOME/Mutter) | X11 through XWayland | as X11 below | empty XShape input |
| Windows | `UpdateLayeredWindow` | topmost (or just above the desktop) layered tool window, never activated | `WS_EX_TRANSPARENT` |
| X11 | x11rb, 32-bit ARGB visual | override-redirect (or per-WM type), `ABOVE`, sticky, skip taskbar/pager/switcher, no focus; restacked on top when something is raised over it | empty XShape input region |

* Without a compositing manager on X11 there is no per-pixel alpha: use an
  XShape **bounding** mask from the frame's alpha (the classic xosd look) and
  follow compositor start/stop (`_NET_WM_CM_Sn` selection).
* Placement: anchor + offset on the selected output (logical px), computed by
  the single inset-aware engine in `horalux_core::placement` and recomputed
  when outputs change (hotplug, resolution, scale). `output = "all"` gives one
  surface per output.
* Buffers: two `wl_shm` buffers per surface (double buffered, reused); on X11
  `PutImage` (MIT-SHM only if it measurably helps). Hidden = destroyed.
* Environment detection (`doctor`): session type, compositor / WM name,
  layer-shell availability, compositing on X11, outputs. Adapted from Sonolux.
* A **headless backend** (`backend = none`) accepts frames and does nothing,
  for tests and CI.

## IPC (`horalux_core::ipc`)

Newline-delimited JSON over the Unix socket. Each line from a client is
`{"v":1,"id":N,"request":{"type":"..." ...}}`; the daemon answers each with
exactly one `{"v":1,"id":N,"response":{...}}`. After `subscribe`, it also
pushes `{"v":1,"event":{...}}` lines. Unknown fields are ignored; the version
lets future changes stay compatible. Messages are capped at 1 MiB. Types:
`horalux_core::ipc::protocol`.

## Testing and verification

* Unit tests: config defaults and round trips, validation, duration parsing,
  formatter (every token, locales, DST days), schedule maths (boundaries, DST,
  long gaps), placement maths, IPC framing.
* Render tests: every style x face renders; size is stable across a day of
  ticks; alpha is valid premultiplied; a contact sheet
  (`cargo run -p horalux-render --example contact_sheet`) for human review.
* Platform: scripts in `scripts/` run the overlay on Xvfb+Openbox+picom,
  Xvfb+KWin(X11), Xvfb+Mutter(X11), i3, sway, KWin Wayland (virtual and nested
  in Xvfb for real input), Mutter Wayland via XWayland; they check placement,
  stacking, transparency, and click-through with injected clicks reaching a
  logging window underneath.
* Daemon: integration tests with the headless backend (single instance, every
  CLI command, config persistence, interval schedule with a fake clock).
* Performance: `scripts/perf.sh` reports RSS/PSS and CPU ticks over a period
  for each mode.
* Windows: `scripts/verify-windows.ps1` runs the clock and the settings window on
  a real desktop, with injected clicks; `scripts/verify-windows-installer.ps1`
  installs, updates and uninstalls. CI runs both.
* CI: fmt, clippy `-D warnings`, tests, docs, `cargo deny`, on Linux; clippy, tests,
  the desktop checks and the installer on Windows.

## Coding rules

* Edition 2024, MSRV (`rust-version`) set in the workspace `Cargo.toml`.
* Errors: `thiserror` in libraries, `anyhow` in binaries. No `unwrap`/`expect`
  outside tests except with a comment proving it cannot fail.
* `unsafe` only for FFI that has no safe wrapper, each block with a `SAFETY:`
  comment. Prefer `rustix` over `libc`.
* Logging with `tracing`; the daemon logs one line per state change, never per
  tick.
* Every public item has a doc comment. Modules start with a `//!` overview.
* Keep files under ~600 lines; split by responsibility.
* Conventional commit messages (`feat(render): ...`, `fix(platform): ...`).
