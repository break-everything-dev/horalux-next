# Horalux

*Horalux, from Latin* hora *"hour" +* lux *"light": time made light.*

A modern on-screen clock for Linux and Windows. It sits in a corner of your screen
(or anywhere you like, to the pixel), stays on top, and is **always
click-through**: every click goes to whatever is underneath. Keep it on screen
all the time, or let it flash the time every few minutes like a quiet hourly
chime.

<p align="center">
  <img src="docs/_static/hero.png" alt="A selection of Horalux clock styles: digital, analog, binary and word clocks in glass, neon, nixie, LCD and other looks" width="100%">
</p>

Horalux is a clean-room, MIT-licensed successor to the classic X11
`osd_clock` (2001). Same idea, brand-new code, built for today's desktops.

> **Status: early preview (0.1), under active development.** It builds and runs
> on X11 and Wayland and has been tested extensively in virtual sessions
> (KWin 5.27 and 6.3, Mutter, sway, Openbox, Xfwm4, i3), but not yet on many
> real desktops. Windows support is new and has only been tested on
> automated test machines. See [Compatibility](docs/compatibility.md). Reports are very
> welcome.

## Highlights

- **Always click-through, on every backend.** It never takes focus, never
  appears in the taskbar or Alt+Tab, and never eats a click.
- **Wayland and X11.** KDE Plasma first (layer-shell, fractional scaling,
  Plasma's blur behind glass styles), GNOME (through XWayland), sway, Hyprland
  and other wlroots compositors, and the usual X11 window managers. Without a
  compositor on X11 it falls back to the classic shaped-window look.
- **Windows 10 and 11.** The same clock, styles, settings window and command
  line, with an installer or as a zip to unpack.
- **Always on, or at intervals.** Show it continuously, or every 5, 15 or 60
  minutes for a few seconds with a gentle fade, aligned to the clock (:00,
  :05, :10 ...). Or bind `horalux flash` to a key.
- **Clock faces.** 24-hour, 12-hour, with or without seconds; short, long or
  ISO dates; analog dials; binary (BCD or plain binary); a word clock ("quarter
  past ten"), as a sentence or a letter grid; and fully custom strftime
  patterns with extras such as `%{unix}`, `%{hex}`, `%{beat}` and
  `%{tz:Asia/Tokyo}`.
- **33 styles**, from the original xosd look, LCD, VFD, nixie, flip clock and
  amber CRT to glass, pill, neon, paper, an accent style that follows
  your desktop colour and palettes from Catppuccin, Nord, Dracula,
  Gruvbox, Tokyo Night, Rosé Pine and Solarized. Any installed font. Write
  your own style in a few lines of TOML.
- **Place it anywhere.** Nine anchors, pixel offsets, any monitor or all of
  them. On top of every window like an on-screen display (above or below
  full-screen apps), or down on the desktop behind your windows like a
  widget.
- **A GUI, a CLI and a daemon.** One background daemon owns the clock; the
  settings window and the command line both talk to it, so you never get two
  clocks. It starts at login through systemd, XDG autostart or Windows'
  startup apps.
- **Practically free to run.** No GPU, one thread, about 10–11 MB of memory
  (RSS), 0 % CPU: it sleeps until the next minute (or second, if you show
  seconds). Hidden or paused, it does nothing at all. See
  [Performance](docs/performance.md).

## Quick start

### Windows

Download the installer (`…-setup.exe`) or the portable zip from the
[releases page](https://github.com/break-everything-dev/horalux/releases). The
installer needs no administrator rights, and offers to start the clock at
login. Windows may warn about an unknown publisher:
[Installation](docs/installation.md#windows) says why and how to check the
file.

### Linux

You need [Rust](https://rustup.rs) 1.95 or newer and a C linker. No system
development packages are needed: Horalux talks to the display server in pure
Rust and loads fontconfig at run time. The first build downloads the Rust
dependencies from crates.io; after that Horalux never uses the network (see
[Installation](docs/installation.md)).

```sh
git clone https://github.com/break-everything-dev/horalux.git
cd horalux
scripts/install.sh            # builds and installs into ~/.local (no root)

horalux start                 # the clock appears in the top-right corner
horalux autostart enable      # start it with every login
horalux-gui                   # open the settings window (also in your app menu)
```

`scripts/install.sh --uninstall` removes what it installed; your settings,
styles and log stay ([what stays, and how to remove it](docs/installation.md#uninstall)).
`PREFIX` and `DESTDIR` work for packagers. See [Installation](docs/installation.md)
for details.

A few more things to try:

```sh
horalux style list                         # see every style
horalux style set nixie                    # warm orange tubes
horalux position bottom-left --offset 16,16
horalux time 12h --seconds
horalux date long
horalux face analog
horalux mode interval --every 15m --for 8s # flash the time every quarter hour
horalux flash                              # show it now (bind this to a key)
horalux doctor                             # what Horalux sees on your desktop
```

## The settings window

<p align="center">
  <img src="docs/_static/gui/style-dark.png" alt="The Horalux settings window showing the style gallery" width="80%">
</p>

Every setting has a live preview, and the clock on your screen follows your
edits as you make them; **Apply** keeps them, **Revert** goes back.

## Documentation

- [Installation](docs/installation.md)
- [Settings window](docs/gui.md)
- [Command line](docs/cli.md)
- [Configuration reference](docs/configuration.md)
- [Formats and patterns](docs/formats.md)
- [Style gallery](docs/styles.md)
- [Custom styles](docs/custom-styles.md)
- [Starting at login](docs/autostart.md)
- [Compatibility](docs/compatibility.md) and [Performance](docs/performance.md)
- [Contributing](CONTRIBUTING.md) and [Architecture](docs/dev/ARCHITECTURE.md) (for contributors)

## Licence

MIT. See [LICENSE](LICENSE) and [THIRD_PARTY.md](THIRD_PARTY.md) for the fonts
and palettes Horalux bundles or borrows from.

Horalux is an independent project. The desktops, programs, colour schemes and
fonts it names (KDE Plasma, GNOME, `osd_clock`, Catppuccin, Dracula and the
others listed in [THIRD_PARTY.md](THIRD_PARTY.md#names-and-trademarks)) belong
to their owners, who are not affiliated with Horalux and do not endorse it.
