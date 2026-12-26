# Instructions for AI coding agents

You are working on **Horalux**, a Rust workspace for an always-on-top,
always click-through on-screen clock for Linux (Wayland and X11) and Windows. Read
`docs/dev/ARCHITECTURE.md` before changing code, and
`CONTRIBUTING.md` for the workflow.
This file lists what agents most often get wrong here.

## Hard rules

1. **Clean room.** Never copy, translate or paraphrase code from `osd_clock`
   or libxosd (GPL).
   * Other projects: only MIT/Apache/BSD/Zlib/CC0/Unlicense code, with an
     entry in `THIRD_PARTY.md`.
   * Sonolux (`break-everything-dev/sonolux`) may be adapted. Say "adapted
     from Sonolux" in the module comment.
2. **Click-through is not an option.** Every surface on every backend has an
   empty input region and never takes focus. Do not add a setting that
   changes this.
3. **The daemon is cheap.** Keep it that way:
   * one thread;
   * no GPU, GL or EGL;
   * no polling and no `sleep` loops;
   * no wake-ups between ticks (one per minute, or per second only when
     seconds are shown);
   * no per-tick logging.

   Do not add a dependency to the daemon (`horalux`, `horalux-core`,
   `horalux-render`, `horalux-platform`) without saying why in
   `Cargo.toml`.
4. **The dependency direction is fixed:** `core <- render`, `core <-
   platform`, `render + platform <- horalux`, `core + render <- gui`.
   * `render` and `platform` never depend on each other.
   * The GUI never links `horalux-platform`.
5. **Untrusted input never panics or allocates without bound.** That
   covers config files, user style files, IPC messages and CLI values.
   * Lenient loading turns an invalid value into a warning plus the default.
   * Strict editing (`set`) rejects it.
   * When you add a parser, add tests with hostile values: huge and
     negative numbers, NaN, deep nesting, long strings.
6. **No `unwrap`/`expect` outside tests** (clippy denies them), unless a
   comment proves the call cannot fail.
   * Use `unsafe` only for FFI with no safe wrapper, with a
     `// SAFETY:` comment.
   * Prefer `rustix` to `libc`.
7. **One project for Linux and Windows.** Put a difference behind one of the
   seams listed in `docs/dev/ARCHITECTURE.md` ("One project, two systems"), with
   the same interface on both sides; never copy shared logic.
   * On Windows, watch sockets with `SocketSource`, not calloop's `Generic`.
   * Check both targets (see Commands).
8. **Do not duplicate helpers across crates.** XDG paths, desktop detection,
   `kdeglobals` parsing, placement maths, runtime-directory checks and
   generic font names belong in one place, normally `horalux-core`. Search
   before you write (`grep -rn` across `crates/`).

## Commands

Use `CARGO_BUILD_JOBS=2` on small machines. Wait for "Blocking waiting for
file lock" to clear. Never run `cargo clean` in a shared tree.

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                       # plain `cargo test` skips the library crates
RUSTDOCFLAGS=-D\ warnings cargo doc --workspace --no-deps
HORALUX_BLESS=1 cargo test -p horalux configuration_docs   # after adding/changing a config key
cargo clippy --workspace --lib --bins --tests --target x86_64-pc-windows-gnu -- -D warnings   # needs mingw-w64
```

To run anything that talks to a daemon, isolate it:

```sh
export HORALUX_RUNTIME_DIR=$(mktemp -d) HORALUX_CONFIG=$HORALUX_RUNTIME_DIR/config.toml HORALUX_NO_SYSTEMD=1
cargo run -p horalux -- daemon --backend none &
cargo run -p horalux -- status
```

Never:

* run `horalux autostart enable`;
* run `systemctl --user` against the real session;
* stop a daemon you did not start;
* write to `~/.config/horalux`.

Other people's daemons and test runs may be on the same machine. Stop only
processes you started, by pid.

## Where things are

| You want to change | Look in |
|---|---|
| A setting (type, default, limits, docs) | `horalux-core/src/config/{mod.rs,keys.rs}`, then `docs/configuration.md` (generated) |
| Time formatting, `%{…}` tokens | `horalux-core/src/format.rs`, `format/` |
| Interval schedule, ticks | `horalux-core/src/schedule.rs` (pure; test with fixed instants and DST zones) |
| Time zones | `horalux-core/src/tz.rs` (a thin wrapper over `jiff`, which reads the system tzdata) |
| A built-in style | `horalux-core/styles/<id>.toml` + `order.txt`, then `tools/gen_style_gallery.sh` |
| Drawing, fonts, effects | `horalux-render/src/{faces,fonts,effects.rs,paint.rs,text.rs}` |
| Placement on screen | `horalux-core/src/placement.rs` (the one inset-aware engine; the platform and the GUI use it) |
| Wayland / X11 surfaces | `horalux-platform/src/{wayland,x11}/` and `docs/dev/platform.md` |
| The clock on Windows | `horalux-platform/src/windows/`, `horalux/src/{daemon/windows.rs,service_windows.rs,commands/autostart_windows.rs}`, `horalux-render/src/fonts/directwrite.rs` |
| Daemon behaviour | `horalux/src/daemon/{state.rs,visibility.rs,requests.rs}` |
| IPC protocol | `horalux-core/src/ipc/protocol.rs` (additive changes only), `horalux/src/daemon/requests.rs`, and `horalux-gui/examples/mock_daemon.rs` |
| CLI | `horalux/src/{cli.rs,commands/}`, `docs/cli.md` |
| Settings window | `horalux-gui/src/{app.rs,session.rs,pages/}` (keep the UI thread free of I/O: use `worker.rs` / `render.rs` threads); GPU or software rendering in `graphics.rs` |
| Packaging | `dist/`, `scripts/install.sh`; `dist/windows/horalux.iss`, `scripts/build-windows-installer.ps1` |

## Testing expectations

* **Deterministic tests only.**
  * Fixed instants, or the daemon's fake clock (`Clock::starting_at`,
    `--fake-time`), never `Utc::now()` assertions near a boundary.
  * Pin `clock.timezone = "UTC"` and `locale = "en_US"` when the output
    matters.
  * Do not depend on a particular installed font.
* **Temporary paths:** use `std::env::temp_dir()` joined with the test name
  and pid, and clean up.
* **Daemon behaviour changes:** add a unit test in
  `horalux/src/daemon/tests.rs` (`NullDisplay` and `BoxPainter`) or an
  integration test in `horalux/tests/` (the real binary, headless backend).
* **Platform changes:** cannot be proven by unit tests. Run the matching
  `scripts/verify-*.sh` (Windows: `verify-windows.ps1`, which CI also runs) and
  report PASS/FAIL. If you cannot run it, say so
  plainly rather than claiming it works.

## Style of the code and docs

* **Comments explain why.**
  * Every public item has a doc comment.
  * Every module starts with `//!`.
  * Keep files under about 600 lines.
* **Logging:** use `tracing`, and log state changes only.
* **Errors:** `thiserror` in libraries, `anyhow` in binaries.
  * Messages are plain sentences that tell the user what to do.
* **Spelling:** config keys use US spelling (`behavior`, `color`); prose
  in docs and the GUI uses British spelling. Do not rename keys.
* **Commits:** conventional commits (`fix(render): …`), one concern each.
  * Commit only the files you changed, with explicit paths:
    `git add <paths> && git commit -m "…" -- <paths>`.
  * Never `git add -A` in a shared tree.
  * Never amend or force-push shared history.

## When unsure

* Prefer the smaller change that keeps the daemon cheap and the code shared.
* If a rule above blocks you, stop and ask: the user, or the person who
  launched you. Do not work around the rule.
