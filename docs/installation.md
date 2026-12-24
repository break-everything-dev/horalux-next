# Installation

Horalux is two programs: `horalux` (the clock and its command line) and
`horalux-gui` (the settings window). Install them properly before you set up
autostart: autostart remembers where the program is, so it must not point
into a build folder.

## What you need

* Linux with a Wayland compositor (KDE Plasma, GNOME, sway, Hyprland ...) or
  an X11 desktop.
* fontconfig (`libfontconfig.so.1`), which every desktop already has.
* For the settings window: OpenGL (Mesa).
* To build: [Rust](https://rustup.rs) 1.95 or newer and a C linker (`cc`,
  from `build-essential` on Debian and Ubuntu, `base-devel` on Arch,
  `gcc` on Fedora).
* For the first build, an internet connection: Cargo downloads Horalux's
  Rust dependencies from [crates.io](https://crates.io), the Rust package
  registry (which sees your IP address and which packages are fetched).
  To build on a machine without one, see
  [Building without a connection](#building-without-a-connection).

Once installed, Horalux does not use the network: neither the clock nor the
settings window opens a network connection (they talk only to your display
server, your session and each other, over local sockets), and nothing is
collected or sent anywhere. The one exception is a link you click yourself:
the project page in the settings window's **About** section opens in your
browser.

## Install for yourself (recommended)

```text
git clone https://github.com/break-everything-dev/horalux
cd horalux
scripts/install.sh
```

This builds Horalux and installs it into `~/.local`: no root needed. Then:

```text
horalux start              # the clock appears in the top-right corner
horalux autostart enable   # start it with every login
horalux gui                # the settings window (also in your application menu)
```

If your shell says `horalux: command not found`, `~/.local/bin` is not in
your `PATH` yet (most distributions add it at the next login once it
exists); the installer tells you when that is the case.

## Install for every user

Build as yourself, install as root:

```text
cargo build --release --locked -p horalux
cargo build --release --locked -p horalux-gui
sudo PREFIX=/usr/local scripts/install.sh --no-build
```

(Two builds, as `scripts/install.sh` does them: built together, the clock
would link the system Wayland library that only the settings window needs.)

## What goes where

With the default prefix `~/.local` (or the `PREFIX` you chose):

| File | Where |
|---|---|
| Programs | `bin/horalux`, `bin/horalux-gui` |
| Application menu entry | `share/applications/io.github.break_everything_dev.horalux.desktop` |
| Icon | `share/icons/hicolor/scalable/apps/io.github.break_everything_dev.horalux.svg`, `share/icons/hicolor/128x128/apps/io.github.break_everything_dev.horalux.png` |
| Software-centre description | `share/metainfo/io.github.break_everything_dev.horalux.metainfo.xml` |
| Man pages | `share/man/man1/horalux.1`, `horalux-*.1` |
| Completions | `share/bash-completion/completions/horalux`, `share/zsh/site-functions/_horalux`, `share/fish/vendor_completions.d/horalux.fish` |
| Licences | `share/licenses/horalux/` (Horalux's MIT licence, `THIRD_PARTY.md`, and the OFL licences of the fonts built into the programs) |

Outside `/usr` and `/usr/local`, the menu entry runs the programs by their
full path, so it works even when `~/.local/bin` is not on your session's
`PATH`.

Your settings live in `~/.config/horalux/` and are never touched by the
installer. `horalux autostart enable` adds `~/.config/systemd/user/horalux.service`
(or `~/.config/autostart/horalux.desktop`); see [Autostart](autostart.md).

## Update

```text
git pull
scripts/install.sh
horalux restart
```

## Uninstall

```text
scripts/install.sh --uninstall                     # or with the PREFIX you installed to
scripts/install.sh --uninstall --purge             # also delete the log and window state
```

This turns your autostart off, stops your clock and removes every file the
installer put in place (the table above, licences included). It does not
touch what you made or what the programs keep for you; the script lists
what exists when it finishes:

| Stays | Where (default) | |
|---|---|---|
| Your settings | `~/.config/horalux/` (or `$XDG_CONFIG_HOME/horalux`, or where `HORALUX_CONFIG` points) | delete to forget them |
| Your own styles | `~/.local/share/horalux/styles/` | delete if you do not want them |
| The clock's log and the settings window's size, page and appearance | `~/.local/state/horalux/` (`daemon.log`, `daemon.log.old`, `gui.toml`) | `--purge` deletes them |
| The runtime folder (socket and lock) | `$XDG_RUNTIME_DIR/horalux/`, or `/tmp/horalux-<uid>/` without `XDG_RUNTIME_DIR` | cleared at logout; the `/tmp` one when `/tmp` is cleaned |
| The application menu's cache | `~/.local/share/applications/mimeinfo.cache` (written by `update-desktop-database`, if your system has it) | shared with other applications; leave it |
| Empty folders the installer made | for example `~/.local/share/metainfo`, `~/.local/share/licenses` and the completion and icon folders | harmless; delete them if they are empty and you want to |
| The build | the `target/` folder of your clone, and the crates Cargo downloaded into `~/.cargo/registry` | delete `target/` (or the clone); Cargo's download cache is shared with your other Rust projects |

`horalux config path --all` prints these places for your environment while
Horalux is still installed.

### Uninstalling an install for every user

An install into `/usr/local` (or any prefix outside your home) is shared by
every user, but start at login and the running clock belong to each user.
Before you remove the programs, have every user who uses the clock run

```text
horalux autostart disable
horalux stop
```

then remove the programs as root:

```text
sudo PREFIX=/usr/local scripts/install.sh --uninstall
```

The script says what it cannot do for the other users. If a user skipped the
first step, their `~/.config/systemd/user/horalux.service` (or
`~/.config/autostart/horalux.desktop`) now points at a program that is gone:
`systemctl --user disable horalux.service` and deleting those two files
removes it.

## Other ways

* **Only the programs:** `cargo install --locked --path crates/horalux` and
  `cargo install --locked --path crates/horalux-gui` put them into
  `~/.cargo/bin` (no menu entry, icon, man pages or completions). To remove
  them, turn autostart off first (it points at the program), then uninstall:
  `horalux autostart disable && horalux stop && cargo uninstall horalux horalux-gui`.
* **Trying it out:** `cargo build --release`, then `./target/release/horalux
  start` works without installing. `horalux autostart enable` refuses to run
  from a build folder (`target/`), because the next rebuild, `cargo clean` or
  move would break autostart; install first (or pass `--force` if you really
  mean it).

## Building without a connection

Cargo needs the internet only to download the dependencies. On a machine
that has a connection, fetch them into Cargo's cache (or vendor them into
the clone with `cargo vendor`, which prints the configuration to use):

```text
cargo fetch --locked
```

Copy `~/.cargo/registry` (or the vendored clone) to the offline machine, and
build there with Cargo's offline mode:

```text
CARGO_NET_OFFLINE=true scripts/install.sh
```

## For packagers

```text
cargo build --release --locked -p horalux
cargo build --release --locked -p horalux-gui
DESTDIR="$pkgdir" PREFIX=/usr scripts/install.sh --no-build --systemd-unit
```

stages everything under `DESTDIR` (man pages and completions are generated
by the built program; `PREFIX` is required with `DESTDIR`). `--systemd-unit`
adds the systemd user unit as `/usr/lib/systemd/user/horalux.service`, from
`dist/horalux.service` with the program's path filled in (users then run
`systemctl --user enable --now horalux`, or `horalux autostart enable`, which
writes its own copy). `desktop-file-validate` and
`appstreamcli validate` pass on the files in `dist/`.
