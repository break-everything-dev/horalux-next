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
cargo build --release --locked
sudo PREFIX=/usr/local scripts/install.sh --no-build
```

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
```

This turns autostart off, stops the clock and removes every installed file.
Your settings stay in `~/.config/horalux/`; delete that folder to forget
them too.

## Other ways

* **Only the programs:** `cargo install --locked --path crates/horalux` and
  `cargo install --locked --path crates/horalux-gui` put them into
  `~/.cargo/bin` (no menu entry, icon, man pages or completions).
* **Trying it out:** `cargo build --release`, then `./target/release/horalux
  start` works without installing. `horalux autostart enable` refuses to run
  from a build folder (`target/`), because the next rebuild, `cargo clean` or
  move would break autostart; install first (or pass `--force` if you really
  mean it).

## For packagers

```text
cargo build --release --locked
DESTDIR="$pkgdir" PREFIX=/usr scripts/install.sh --no-build --systemd-unit
```

stages everything under `DESTDIR` (man pages and completions are generated
by the built program; `PREFIX` is required with `DESTDIR`). `--systemd-unit`
adds the systemd user unit as `/usr/lib/systemd/user/horalux.service`, from
`dist/horalux.service` with the program's path filled in (users then run
`systemctl --user enable --now horalux`, or `horalux autostart enable`, which
writes its own copy). `desktop-file-validate` and
`appstreamcli validate` pass on the files in `dist/`.
