# The settings window

`horalux-gui` (or `horalux gui`, or **Horalux** in your application menu)
opens a window for the settings of the on-screen clock. It is a settings
window like the pages of KDE System Settings: open it, change things, apply,
close it. Nothing of it stays running afterwards; the clock itself is drawn by
the Horalux daemon, which the window controls. A few jobs that are not
settings are done in a terminal instead; see
[Only on the command line](#only-on-the-command-line).

![The Clock page in the dark theme](_static/gui/clock-dark.png)

## How it works

* **One clock.** The window never draws a second clock. It talks to the
  daemon that owns the on-screen clock, over the same socket as the `horalux`
  command. If the daemon is not running, the window starts it (as
  `horalux start` would) and waits for it.
* **Two previews.** The large preview at the top of the Clock, Style and
  Behaviour pages is rendered by the same code as the daemon, so it looks
  exactly like the clock will. And while you edit, the **real clock on your
  screen follows along**, about ten times a second at most, so you can judge a
  colour or a position against your own desktop.
* **Apply, Revert, Defaults.** The bar at the bottom works like KDE System
  Settings (on the System page it appears only while something is unsaved).
  Changes show on screen at once but are not saved until you press
  **Apply** (Ctrl+S). **Revert** puts the saved settings back, on screen too.
  **Defaults** loads the default settings into the window; nothing changes
  for good until you apply them. While something is unsaved the bar says
  *Unsaved changes · showing on screen*.
* **Closing with unsaved changes** asks whether to apply or discard them.
  Discarding restores the saved settings on screen before the window closes.
* **Changes made elsewhere show up live.** If you run `horalux set …` in a
  terminal, or edit the file and run `horalux reload`, the window updates
  immediately. Should that happen while the window has unsaved changes, the
  window keeps your unsaved edits on top of the new settings: settings you
  did not touch take the new values, and where both sides changed the same
  setting your edit is kept and the window lists those settings. **Apply**
  then saves the window's values, including over the change made elsewhere;
  **Revert** takes the new saved settings instead.

The preview's backdrop can be switched with the buttons in its top-right
corner: an abstract wallpaper, a dark desktop, a light desktop, or a
checkerboard to judge transparency. The caption in the bottom-right corner
says whether the preview is also live on screen.

### When the clock is not running

If the daemon cannot be started (for example because the `horalux` command
is not installed next to the window), the window keeps working **offline**:
a banner says so, **Apply** writes the settings file directly (keeping your
comments, like `horalux set` does), and the clock uses the file when it
starts. **Retry** tries to start the clock again; once it runs, the window
connects on its own and shows your unsaved edits on screen.

![Offline: editing the file while the clock is not running](_static/gui/offline.png)

## Clock

The **face**: digital, analog, binary or words. Each card shows a live
miniature of your clock with that face, in your current style.

For the **digital** face, choose 24-hour, 12-hour or no time, seconds, the
date (short, long, weekday only, ISO, or a pattern of your own) and where the
date goes. The other faces have their own options: dial size (32 to 2048
px), second hand, numerals and tick marks (analog; the second hand switch
turns seconds on or off for every face); 12- or 24-hour, a column per digit
or a row per unit, and labels (binary); precision and sentence or
letter-grid layout (words).

A **custom pattern** replaces the time and date settings with a layout of your
own, written with strftime tokens plus Horalux's extras (`%{fuzzy}`,
`%{beat}`, `%{tz:Asia/Tokyo}` …). The field is checked as you type; the line
under it shows what the clock would say right now, and the clock only follows
valid patterns. **All tokens** opens a cheat-sheet: every token with its
meaning and its value at this moment, in your time zone and language. Click a
token to add it. See [](formats.md) for the full reference.

![The pattern editor and its cheat-sheet](_static/gui/pattern-editor.png)

**Time zone** (searchable, with each zone's current UTC offset) and
**language** for month and day names complete the page. The language list
holds common locales; type any other locale name the system knows (such as
`pt_AO`) and choose *Use … as typed*.

## Style

![The Style page in the light theme](_static/gui/style-light.png)

The gallery shows **every style**, built-in and your own (from
`~/.local/share/horalux/styles/`, or `%APPDATA%\horalux\styles\` on Windows), rendered with your current face and
format. Styles made for light desktops are shown over a light backdrop
(unless you pick another backdrop in the preview). Search by name or
description, or filter by tag. Click one to use it.

Under **Adjust**, fine-tune the style without editing it:

* **Font**: a searchable list of every font installed on your system, plus
  Horalux's built-in seven-segment and dot-matrix fonts. Each row shows your
  clock in that font. Typing a name that is not in the list (for example a
  fontconfig pattern such as `monospace:bold`) offers it as is.
* **Colour**: the main colour of the text and hands, with a colour picker and
  a hex field; the arrow button returns to the style's colour.
* **Size** and **Opacity**.

**Advanced: override style keys** opens an editor for
`[appearance.override]`: any key of the style file, merged over the chosen
style, such as `text.size = 56` or `panel.radius = 4` (see
[](custom-styles.md)). It is checked against the style schema as you type,
and the clock follows only valid text.

![Every installed font, each previewing the clock](_static/gui/font-picker.png)

## Position

![The Position page](_static/gui/position-dark.png)

A diagram of your monitors shows the clock where the daemon will put it, at
true scale. **Drag** it to move it, or click the diagram and use the **arrow
keys** (with Shift for 10 px steps). Below:

* **Corner or edge**: nine positions; arrow keys work here too.
* **Horizontal and vertical offset**: the distance from the anchored edge (or
  a shift from the centre). Type a value, drag the field, use the arrow keys
  in it, or press − and + (with Shift, steps of 10).
* **Monitor**: automatic (the focused monitor on Wayland, the primary one on
  X11 and Windows), all monitors, the primary monitor, or a specific one. Type a
  connector name to choose a monitor that is not connected right now, or a
  number counted from 0, as `horalux outputs` numbers them.
* **Layer**: *On top of windows* (the default) shows the clock over
  everything, like an on-screen display; *On the desktop* puts it above your
  wallpaper and below every window, like a desktop widget, for when a clock
  over your work feels intrusive.
* **Over full-screen windows** (on top of windows only): keep the clock above
  videos and games, or let them cover it.

The clock always lets clicks through to whatever is below it.

## Behaviour

![The Behaviour page in interval mode](_static/gui/behaviour-light.png)

Show the clock **always**, or **at intervals**: every 1, 5, 10, 15 or 30
minutes or every hour (or any period you type, such as `2m30s`), for a few
seconds each time, with a quick (150 ms), smooth (250 ms) or slow (600 ms)
fade, or one you type (up to 3 s). Intervals are counted
from midnight, so *every 5 minutes* means :00, :05, :10 and so on. A sentence
under the settings says in plain words what will happen.

**Flash now** shows the clock immediately for the chosen duration, whatever
the mode. **Hide** pauses the clock (no interval flashes either) until you
press **Show**. Both act at once; they are not settings. Tip: bind
`horalux flash` or `horalux toggle` to a keyboard shortcut in your desktop's
settings.

## System

![The System page](_static/gui/system-dark.png)

* **Background clock**: whether it runs, its version, the display backend
  (`layer-shell` on KDE Plasma and other wlroots-style compositors, `x11` or
  `xwayland` elsewhere, `windows` on Windows), whether it is on screen, and how much memory it uses.
  **Start Horalux** appears when it is not running; while it runs,
  **Restart** stops it and starts it again (after an update, for example) and
  **Stop** stops it until you start it again or log in again with **Start at
  login** on.
* **Start at login** runs `horalux autostart enable` or `disable` (see
  [](autostart.md)).
* **Files**: open the settings file, its folder, or your styles folder; after
  editing the file by hand, **Reload** loads it into the running clock.
* **This window**: follow the system's light or dark appearance, or choose
  one.
* **About**: version, licence and links.

## Only on the command line

The window covers every setting and the everyday controls (start, stop,
restart, show, hide, flash). These jobs are done with `horalux` in a terminal
(see [](cli.md)):

| Job | Command |
|---|---|
| Find out why the clock does not appear (session, compositor, fonts, autostart) | `horalux doctor` |
| Save a picture of the clock to a file | `horalux preview --out FILE [--style ID] [--scale N]` |
| Print a style, or copy one into your styles folder to start your own | `horalux style show ID`, `horalux style copy ID NEW_ID` |
| Reset one setting or one section (the window's **Defaults** resets everything; font and colours have their own reset buttons) | `horalux reset KEY` |
| Check the settings file, or print the settings in effect or the defaults | `horalux config check`, `horalux config show [--defaults]` |
| Choose how autostart works (an XDG entry instead of systemd, without starting now, from a build folder) and see whether the unit is out of date | `horalux autostart enable --xdg`, `--no-start`, `--force`; `horalux autostart status` |
| Flash the clock for a time given on the spot (**Flash now** uses the **For** setting) | `horalux flash 10s` |

## Looks

The window follows your desktop's **light or dark** preference (the XDG
desktop portal's `color-scheme`, KDE's colour scheme, GNOME's setting, or
Windows' app mode) and, on KDE Plasma and Windows, your **accent colour**.
Elsewhere it uses Horalux's amber.
The System page can force light or dark.

![On KDE Plasma the window uses your accent colour](_static/gui/kde-accent.png)

## Graphics: GPU or software

The settings window draws with OpenGL: on your GPU when there is a working
driver, otherwise with Mesa's software renderer (llvmpipe) on the CPU, which
Mesa picks by itself. Nothing about this is remembered between launches, so
every time the window opens it uses the best renderer available *then*.

* **Not using the GPU on purpose.** Start it with
  `horalux-gui --software-rendering`, or set `HORALUX_GUI_SOFTWARE=1` (in
  your environment, or in a copy of the desktop entry), to draw the window on
  the CPU even when a GPU is available.
* **A GPU that has gone away.** If the GPU driver your system is set up for is
  missing or broken (an external GPU was unplugged, a driver was half removed,
  the system now runs in a virtual machine), OpenGL cannot start. The window
  then tries once more in software instead of failing, and says so in its log.
* **A GPU that is new or back.** Nothing to do: the next time the window opens,
  it uses the GPU again.

On Windows the window draws with Direct3D 12 instead of OpenGL. The same
options choose Windows' own software renderer (WARP).

If the GPU disappears *while* the window is open, the window may close; open
it again and it comes back in software. The clock itself is not affected: it
never uses the GPU (see {doc}`performance`).

## Screen readers

The window is accessible to screen readers such as Orca (through AT-SPI) and
Narrator or NVDA (through UI Automation), by way of AccessKit. Every control has a name: settings are named after their
row ("Seconds", "Time zone"), icon-only controls after what they do (for
example "Horizontal offset: plus 10 pixels", or the preview backdrop
buttons), and the preview reads out the time it shows. Pages are tabs in a
"Pages" tab list, and messages at the bottom of the window are announced.

Text in other scripts (for example Japanese or Arabic month names) is drawn
with the fonts installed on your system.

## Keyboard

| Keys | Action |
|---|---|
| Ctrl+1 … Ctrl+5 | Clock, Style, Position, Behaviour, System |
| Ctrl+S | Apply |
| Ctrl+F | Search styles |
| Tab, Shift+Tab | Move between controls |
| Enter, Space | Activate the focused control |
| Arrow keys | Adjust a focused slider or anchor picker; move the clock in the focused monitor diagram |
| Esc | Clear a search field; close a list or dialog |

## Command line

```text
horalux-gui [--page PAGE] [--theme system|light|dark] [--socket PATH] [--no-start]
```

`--page` opens `clock`, `style`, `position`, `behaviour` or `system`;
`--theme` overrides the appearance for this run; `--socket` (or
`HORALUX_SOCKET`) talks to a daemon on another socket; `--no-start` does not
start the daemon when it is not running (the window opens offline).

There is only ever one settings window: launching `horalux-gui` again
brings the open one to the front (on Wayland with the activation token your
launcher passes, as KDE's menu and KRunner do; without one the window asks
for attention instead) and exits.

The window remembers its size, the last page and the preview backdrop in
`~/.local/state/horalux/gui.toml` (Windows:
`%LOCALAPPDATA%\horalux\gui.toml`). It finds the `horalux` command next to
itself, then in `PATH` (`HORALUX_BIN` overrides both).

![Closing with unsaved changes](_static/gui/unsaved-changes.png)

## For developers

`cargo run -p horalux-gui --example mock_daemon` starts a fake daemon that
speaks the real protocol (two monitors, every style, a plausible status,
events), so the window can be developed and screenshot-tested without a
display server for the clock:

```sh
export HORALUX_SOCKET=/tmp/horalux-mock.sock
cargo run -p horalux-gui --example mock_daemon -- --verbose &
cargo run -p horalux-gui -- --page style
```

`--verbose` logs every request; `--set KEY=VALUE --later N` changes a setting
after N seconds, as the command line would. The screenshots on this page were
taken this way on Xvfb with Mesa's software OpenGL.
