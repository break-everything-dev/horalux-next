# Contributing to Horalux

Thank you for helping. This page tells you how to:

* build, test and run Horalux without disturbing your own clock;
* make the most common kinds of change.

Read [`docs/dev/ARCHITECTURE.md`](../ARCHITECTURE.md) first. It describes the
design and the coding rules, and reviews hold changes to it.
[`docs/dev/platform.md`](../platform.md) covers the display backends.

## The clean-room rule

Horalux is MIT-licensed and replaces the GPL `osd_clock` and libxosd.

* **Do not copy, translate or paraphrase their code.** You may use their
  publicly documented *features* as inspiration.
* **Code from other projects** may be used only if it is
  MIT/Apache/BSD/Zlib/CC0/Unlicense. Record the attribution in
  [`THIRD_PARTY.md`](../../../THIRD_PARTY.md) and in a module comment.
* **Sonolux** (same owner, MIT) may be adapted freely. Say "adapted from
  Sonolux" in the module comment.
* **Fonts, palettes and images** need an entry in `THIRD_PARTY.md` and a
  licence file next to them.

## What you need

* **Rust.** At least the `rust-version` in `Cargo.toml` (1.95). CI lints with
  **1.97**, so use that to see the same clippy warnings.
* **A C linker.**
* **No `-dev` packages.** Wayland and X11 are pure Rust, and fontconfig is
  loaded at run time.
* **At run time:** `libfontconfig1` and some fonts (`fonts-dejavu-core`,
  `fonts-noto-core`).
* **For metadata checks:** `desktop-file-utils` and `appstream`.
* **For the user docs:** Python 3.13 and `pip install -r docs/requirements.txt`.
* **For the verification scripts:**
  * `Xvfb`, `xdotool`, `x11-utils`, `wmctrl` and ImageMagick;
  * window managers and compositors: `openbox`, `picom`, `sway`, `kwin`,
    `mutter`, `i3`, `xfwm4`;
  * each script lists exactly what it needs at the top.

### On Windows

Rust with the Visual Studio Build Tools ("Desktop development with C++") is
enough to build and test. Inno Setup 6 makes the installer.

From Linux you can at least check that a change compiles for Windows, which
catches most mistakes before CI does (`mingw-w64` provides the linker and the
resource compiler):

```sh
rustup target add x86_64-pc-windows-gnu
cargo clippy --workspace --lib --bins --tests --target x86_64-pc-windows-gnu -- -D warnings
```

## Build and run

```sh
cargo build                                   # horalux + horalux-gui (default members)
cargo build --release -p horalux -p horalux-gui
scripts/install.sh                            # build and install into ~/.local
```

### Run a private clock

To run a clock that does not touch your real settings, daemon or systemd,
set these variables and give `--backend none` for a headless daemon:

```sh
export HORALUX_RUNTIME_DIR=/tmp/hx-dev/rt HORALUX_CONFIG=/tmp/hx-dev/config.toml HORALUX_NO_SYSTEMD=1
cargo run -p horalux -- daemon --backend none &
cargo run -p horalux -- status
cargo run -p horalux -- set clock.seconds true
cargo run -p horalux -- preview --out /tmp/hx-dev/clock.png    # render without a display
```

For a real overlay, drop `--backend none`; with no backend option, `auto`
picks layer-shell or X11. On a desktop where Horalux is installed, stop your
own clock first (`horalux stop`), or keep `HORALUX_RUNTIME_DIR` set so the
two daemons do not meet.

### Work on the settings window without a daemon

The mock daemon lets you develop and screenshot the GUI without a display
server running a real clock:

```sh
HORALUX_SOCKET=/tmp/hx-mock.sock cargo run -p horalux-gui --example mock_daemon &
HORALUX_SOCKET=/tmp/hx-mock.sock cargo run -p horalux-gui
```

### Environment variables

| Variable | Effect |
|---|---|
| `HORALUX_CONFIG` | Config file path |
| `HORALUX_RUNTIME_DIR` | Runtime directory (lock, socket) |
| `HORALUX_SOCKET` | Socket path (CLI and GUI) |
| `HORALUX_BACKEND` | Daemon backend: `auto`, `layer-shell`, `x11` or `none` |
| `HORALUX_NO_SYSTEMD` | Never go through `systemctl --user` |
| `HORALUX_LOG` | A log level (`debug`) or `EnvFilter` directives |
| `HORALUX_BIN` | Which `horalux` binary the GUI runs |
| `HORALUX_BLESS=1` | Rewrite generated docs in tests (see below) |
| `HORALUX_SMAPS` | Memory detail in `examples/bench.rs` |

## Before you open a pull request

Run what CI runs:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace            # NOT plain `cargo test`: that skips the library crates
RUSTDOCFLAGS=-D\ warnings cargo doc --workspace --no-deps
desktop-file-validate dist/*.desktop
appstreamcli validate --no-net dist/*.metainfo.xml
cargo deny check                  # if you have cargo-deny
sphinx-build -W --keep-going -b html docs docs/_build/html   # if you touched docs/
```

If you changed anything that reaches the screen, also run the relevant
verification script (see below). Say in the pull request which scripts you
ran.

The workflows run with a read-only token (`permissions: contents: read`) and
pin every action to a commit, with its version in a comment (`uses:
owner/action@<commit> # v1.2.3`). `scripts/pin-actions.sh` lists newer
releases of the same major version; `scripts/pin-actions.sh --write` moves
the pins to them. Review the action's changes before you commit the result.
A job that needs more than read access asks for it in its own
`permissions:` block.

## Tests

### Where they live

* **Unit tests** are next to the code: `#[cfg(test)] mod tests`, or a
  `tests.rs` beside the module.
* **Renderer tests** are in `crates/horalux-render/tests/`. They draw every
  style × face × scale.
* **Daemon and CLI integration tests** are in `crates/horalux/tests/`. They
  run the real binary with the headless backend in a private environment
  (`tests/common/mod.rs`).

### Rules that keep tests reliable

* **Never depend on the time of day.** Use fixed instants such as
  `Utc.with_ymd_and_hms(2026, 12, 15, …)`, or the daemon's fake clock
  (`Clock::starting_at`, `horalux daemon --fake-time`).
* **Pin the time zone and locale** (`clock.timezone = "UTC"`, `locale =
  "en_US"`) when the output matters.
* **Never depend on a particular installed font.** Assert validity and
  stability, not pixels from a specific font. Tests must pass with only
  the bundled font.
* **Use private temporary directories** named after the test and the pid.
  Clean them up. Never touch `~/.config`, the real socket or systemd.
* **Keep timing bounds generous.** CI has 2 cores and builds in debug.
  Prefer "at least" checks to "at most" checks.

### Generated documentation

`docs/configuration.md` is generated from `config::keys::KEYS`, and a test
fails when it is stale. Regenerate it with:

```sh
HORALUX_BLESS=1 cargo test -p horalux configuration_docs
```

### Verification scripts (real compositors, virtual displays)

These are described in [`docs/dev/platform.md`](../platform.md#how-to-reproduce).

```sh
cargo build -p horalux-platform --examples
scripts/verify-x11.sh openbox 51     # kwin 52, mutter 53, xfwm4 54, i3 55, none 56
scripts/verify-sway.sh
scripts/verify-kwin-wayland.sh 57
scripts/verify-gnome.sh
cargo build -p horalux-platform --examples --release && scripts/verify-perf.sh 60 58
```

Each script:

* starts its own servers (displays :50–:69 and a private
  `XDG_RUNTIME_DIR`);
* prints `PASS`, `FAIL` or `SKIP` lines;
* cleans up after itself.

On Windows, on a desktop you can leave alone for two minutes:

```text
cargo build --release -p horalux -p horalux-gui
powershell -ExecutionPolicy Bypass -File scripts\verify-windows.ps1
```

CI runs it for every change, saves screenshots, and also builds, installs and
uninstalls the installer (`scripts/verify-windows-installer.ps1`, only for a
clean machine). You can download both from the page of the run.

End-to-end tests of the installed programs are being added in `tests/e2e/`
(`tests/e2e/run-all.sh`).

## How to …

### Add a built-in style

1. **Create the style file.** Add `crates/horalux-core/styles/<id>.toml`.
   The schema is documented in `docs/custom-styles.md` and in
   `horalux_core::style`. Give it `name`, `description` and `tags`.
2. **Place it in the list.** Add the id to
   `crates/horalux-core/styles/order.txt`. The build script embeds every
   `*.toml` and fails if `order.txt` names a missing file.
3. **Look at it** on every face and at several scales:
   * `cargo run --release -p horalux-render --example contact_sheet -- <id>`
   * `horalux preview --style <id>`
4. **Check legibility and regenerate the gallery.** Run
   `tools/gen_style_gallery.sh`; it needs Python with numpy, scipy and
   Pillow. It rewrites `docs/_static/styles/`, `docs/styles.md` and the
   hero image, and prints the legibility check.
5. **Credit borrowed palettes.** If the palette comes from a theme, add it to
   `THIRD_PARTY.md`.
6. **Update counts.** Fix the style counts in `README.md` and `docs/index.md`.
7. **Test.** `cargo test --workspace` parses every built-in style and renders
   it on every face.

### Add a `%{…}` format token

* **Code.** Add a variant to `Ext` in `crates/horalux-core/src/format.rs`.
  Handle it in `Ext::parse`, in `Ext::needs_seconds` (if the token changes
  more often than once a minute) and in the formatter.
* **Tests.** Add them in `format/tests.rs`.
* **Docs and GUI.** Document the token in `docs/formats.md`, the table in
  `ARCHITECTURE.md`, and the token help the GUI shows
  (`crates/horalux-core/src/format/help.rs`).

### Add a configuration key

1. **The type.** Add the field to the type in `horalux_core::config`
   (`config/mod.rs`), with a default.
2. **Clamping.** Add a range to `config::limits` and a clamp in
   `Config::normalize` if the value needs one.
3. **Documentation.** Document the key in `config::keys::KEYS`. A test
   checks that `KEYS` and the struct agree.
4. **Generated docs.** Regenerate `docs/configuration.md` with
   `HORALUX_BLESS=1` (see above).
5. **Use it** in the renderer, the daemon or both, and add a control in
   the GUI page that owns it.

The CLI `set`/`get`/`reset`, the persistence code and IPC (`SetConfig`
carries the whole `Config`) pick it up automatically.

### Add a clock face

* **Config.** Add the variant to `config::Face` and its `[clock.<face>]`
  options.
* **Ticks.** Teach `format::tick_for` when the face needs seconds.
* **Renderer.** Add `crates/horalux-render/src/faces/<face>.rs` and a
  `FaceLayout` variant in `faces/mod.rs`. A face measures itself once per
  day (a stable size), then draws a static and a dynamic layer.
* **Tests.** Extend `configs()` in `crates/horalux-render/tests/render.rs`
  so every style is tested on the new face.
* **GUI, CLI and docs.** Add it to the GUI face list
  (`pages/clock.rs`), CLI help and docs.

### Add an IPC request

* **Protocol.** Add the variant to `Request` (and `Response`/`Event` if
  needed) in `crates/horalux-core/src/ipc/protocol.rs`. Only *add*: unknown
  fields are ignored, so additions keep `PROTOCOL_VERSION = 1`.
* **Daemon.** Answer it in `crates/horalux/src/daemon/requests.rs`. Every
  request gets exactly one response.
* **Mock daemon.** Update `crates/horalux-gui/examples/mock_daemon.rs`, or
  the GUI will be tested against a stale protocol.
* **CLI.** Add a CLI command in `crates/horalux/src/cli.rs` and
  `commands/`, with docs in `docs/cli.md`.

### Add or change a display backend

* **Contract first.** Read `docs/dev/platform.md`, which covers the contract
  and the per-compositor behaviour.
* **Where it lives.** A backend is a module under
  `crates/horalux-platform/src/` behind the `Overlay` facade (`overlay.rs`),
  selected by `BackendChoice` and `env.rs`.
* **Non-negotiable:**
  * Always click-through (an empty input region).
  * No focus.
  * No GPU, no threads and no timers.
  * Events are queued and delivered from the loop, never re-entrantly.
  * Hidden means destroyed: surfaces and buffers are released.
* **Prove it.** Add or extend a `scripts/verify-*.sh` script that checks
  placement, stacking, transparency and click-through with injected clicks.
  Record what you verified in `docs/dev/platform.md`.

## Code style

These rules restate `ARCHITECTURE.md`:

* **Errors:** `thiserror` in libraries, `anyhow` in binaries.
* **No `unwrap`/`expect` outside tests**, unless a comment proves the call
  cannot fail. Clippy enforces this.
* **`unsafe` only for FFI without a safe wrapper**, each block with a
  `// SAFETY:` comment. Prefer `rustix` to `libc`.
* **Docs:** every public item has a doc comment, and every module starts
  with `//!`. Comments explain *why*.
* **Logging:** use `tracing`. The daemon logs one line per state change and
  never one per tick.
* **Size:** keep files under about 600 lines, and split by responsibility.
* **Untrusted input must not panic or allocate without bound.** That covers
  config files, user styles, IPC messages and CLI values. Add a test with
  hostile values when you add a parser.
* **Shared logic belongs in one crate.** If two crates need the same helper
  (XDG paths, desktop detection, placement maths), put it in
  `horalux-core` and do not copy it.

## Commits and pull requests

* **Commit messages:** conventional commits, scoped by crate or area:
  `feat(render): …`, `fix(platform): …`, `docs: …`, `test(daemon): …`.
* **One concern per commit.** Do not mix reformatting with behaviour changes.
* **Generated assets** (style thumbnails, screenshots) go in the same commit
  as the change that caused them.
* **Pull request description:** say what you verified and on which
  desktop(s).

## Reporting bugs

Please include:

* `horalux doctor` output (`--json` is fine);
* `horalux --version`;
* the daemon log: `journalctl --user -u horalux` under systemd, otherwise
  `~/.local/state/horalux/daemon.log`;
* your desktop and session type (Wayland or X11).
