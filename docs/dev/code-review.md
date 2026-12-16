# Horalux code review

*Independent review of `main` at `5275400` (2026-12-15), for the owners of
each area. Read `ARCHITECTURE.md` first; this document assumes it.*

Areas: **core** (`horalux-core`), **render**, **platform**,
**daemon-cli** (`horalux`), **gui**, **dist** (`dist/`, `scripts/install.sh`),
**docs**, **ci**.

Work in progress during the review, and so not reviewed:

* **Timezone and performance work.** `horalux-core/src/tz.rs` (removing
  chrono-tz in favour of system tzdata), `malloc_trim`, the release profile
  and `scripts/perf.sh` (untracked).
* **QA work.** `tests/e2e/` (untracked) and `crates/horalux/tests/qa_daemon.rs`
  (modified).

Findings that touch this work are marked **(in flight)**.

## Executive summary

**Grade: B+.** The codebase is well above average for its age. It has clear
crate boundaries and module docs, and `clippy -D warnings` is clean with
`missing_docs`, `unwrap_used` and `expect_used` turned on: there is no
`unwrap`/`expect` outside tests. 264 tests pass in 47 s. The `unsafe` code
is small and every block has a `SAFETY:` comment, and the daemon's
instance/IPC/timer design is careful. Somebody new could maintain it. What
keeps it from an A is a few robustness bugs that break the project's own
rules, a red CI job, and helpers that were written two to four times
because five people worked in parallel.

The five most important points:

1. **A single bad value crashes the daemon** (H1, H2: core). If
   `behavior.every = 1e300` is in the config file, the daemon panics at every
   start, systemd restarts it 5 times and then gives up. One IPC `set` line
   with a deeply nested `appearance.override.*` key, or a float duration that
   is too large, kills a running daemon. Both break "a typo must never stop
   the clock from starting". The fixes are small.
2. **CI's `cargo deny` job fails on every run today** (H3: ci, core). The
   advisory database now flags `chrono` (RUSTSEC-2026-0543) and `chrono-tz`
   (RUSTSEC-2026-0555) as unmaintained. A permanently red job teaches people
   to ignore CI. Decide between migrating and a documented ignore.
   **(in flight for chrono-tz)**
3. **Hidden I/O inside a "pure" call** (M1: core, gui, daemon-cli).
   `StyleRegistry::resolve` can read `kdeglobals` and spawn `gsettings` (with
   no timeout) for accent styles. The GUI calls it on the UI thread **every
   frame**, and the daemon calls it 3 times per settings change on its only
   thread.
4. **Duplicated logic that has already drifted** (M2, M3, M4: core,
   platform, gui, daemon-cli):
   * 3 XDG path helpers with different fallbacks;
   * 2 `kdeglobals` parsers;
   * 4 desktop detectors;
   * 2 lists of generic font families that disagree;
   * 2 placement engines, where the GUI uses the old one and the core one is
     dead in production;
   * 2 runtime-directory setups, where the GUI's lacks the daemon's security
     checks.
5. **Safety nets are missing** (M5, M6: dist, ci; docs).
   * The systemd unit has no hardening.
   * CI runs none of the existing Xvfb/sway verification scripts, no
     shellcheck and no install test.
   * The `unsafe_code` lint is never denied, so the "no unsafe" rule is not
     enforced.
   * There was no `CONTRIBUTING.md` or `AGENTS.md`. The drafts written for
     this review are now `CONTRIBUTING.md` and `AGENTS.md` at the root.

What is already good, and should stay that way:

* **Single-instance setup.** `flock`, a 0700 runtime directory, `SO_PEERCRED`
  on both sides, and the stale socket removed only by the lock holder.
* **Timer.** Absolute `CLOCK_REALTIME` timerfd with `TFD_TIMER_CANCEL_ON_SET`.
* **IPC framing.** Resynchronises after an over-long line.
* **Render sanitising.** I tried `text.size = 1e30`, `glow.radius = 1e9`,
  NaN, negative sizes and huge paddings: every frame stayed within
  `MAX_SIDE`.
* **Deterministic render tests.** Pinned to UTC and `en_US`, plus a
  hostile-configuration test.
* **Hermetic integration-test harness.**
* **Docs kept in sync by tests.** `docs/configuration.md` is checked by a test.
* **Desktop metadata.** Validates with `desktop-file-validate` and
  `appstreamcli --pedantic`.

## Findings

Each finding gives:

* **Where**: file and line.
* **What** is wrong, and **why** it matters.
* **Fix**: a concrete fix.
* **Area**: the owning area.

### Critical

None.

### High

**H1. Float durations panic the CLI and the daemon.** Area: **core**

* **Where:**
  * `crates/horalux-core/src/duration.rs:71`: `FromStr`, a bare number
    such as `"1e30"`.
  * `crates/horalux-core/src/duration.rs:141`: `Deserialize`, a TOML or JSON
    float.
* **What:** both call `Duration::from_secs_f64(secs)` after checking only
  `is_finite() && >= 0`. That call panics for values above about 1.8e19 s.
  Verified:
  * `every = 1e300` in `config.toml` makes `horalux daemon` exit 101 at start.
  * `horalux set behavior.every 1e30` panics.
  * A raw IPC `{"type":"set","key":"behavior.every","value":"1e30"}` kills a
    running daemon.
  * A `set_config` whose JSON has `"every":1e30` panics while the request is
    decoded.
* **Why:** a persisted value means a crash loop. systemd stops retrying after
  `StartLimitBurst=5`, and the clock is gone until the user finds the line.
* **Fix:**
  * Use `Duration::try_from_secs_f64(secs)` in both places and map the error
    to "too large".
  * Add tests for `1e30`, `1e300`, `inf`, `nan` and `-0`.
  * Add a property test: for every key in `config::keys::KEYS` and a set of
    hostile values, `Config::from_toml_str` and `Config::set_key_str` never
    panic.

**H2. Deeply nested override keys overflow the stack.** Area: **core**
(triggered through **daemon-cli**)

* **Where:** `crates/horalux-core/src/config/mod.rs:734` accepts any
  `appearance.override.<anything>`. `insert_path` (`:835`) recurses once per
  dot, and the table then goes through a recursive serde round trip.
* **What:** `horalux set appearance.override.a.a.….a 1` with 2,000 segments
  aborts with "stack overflow", in both debug and release builds. The same
  request over IPC kills the daemon. The TOML parser has its own depth limit,
  so config files are safe.
* **Why:** any local client, a script or a GUI bug can take the clock down,
  and an abort skips the shutdown path.
* **Fix:**
  * Accept at most 4 segments after `appearance.override`. The style schema
    is at most two levels deep, as in `text.size` and `analog.hand.width`.
  * Require each segment to match `[A-Za-z0-9_-]+`.
  * Preferably, check the path against the style schema so that typos are
    reported.
  * Make `insert_path` iterative.

**H3. The `deny` CI job is red: chrono and chrono-tz are flagged
unmaintained.** Area: **ci**, **core** **(in flight for chrono-tz)**

* **Where:** `.github/workflows/ci.yml:56-61`, `deny.toml`, `Cargo.lock`.
* **What:** `cargo deny check` (0.22.3) reports two errors:
  * RUSTSEC-2026-0543: chrono is unmaintained.
  * RUSTSEC-2026-0555: chrono-tz is unmaintained.

  The `bans`, `licenses` and `sources` checks pass. The action fetches the
  advisory database on every run, so every push and pull request now fails.
* **Why:**
  * A permanently red check gets ignored, and real advisories will be missed.
  * chrono runs through the formatter, the scheduler, the renderer and the IPC
    types.
* **Fix:**
  * **Short term:** in `deny.toml`, set
    `[advisories] ignore = [{ id = "RUSTSEC-2026-0543", reason = "…, tracked
    in #N" }]`. Do the same for -0555 until `tz.rs` lands.
  * **Medium term:** decide whether to migrate to `jiff`. It reads the
    system TZif data, which fits the tzdata work. Its gap is localised
    month and day names, which today come from chrono's `unstable-locales`.
    Record the decision in `ARCHITECTURE.md`.

### Medium

**M1. `StyleRegistry::resolve` does hidden I/O: file reads and process
spawns.** Area: **core**, **gui**, **daemon-cli**

* **Where:**
  * `crates/horalux-core/src/style/mod.rs:206` calls
    `desktop::accent_or_default`.
  * `crates/horalux-core/src/desktop.rs:25-29`, `:95-104` read `kdeglobals`
    and run `gsettings` through `Command::output()`, with no timeout.
* **What:** for any style that uses `"accent"` (built-in: `plasma`), these
  calls do the I/O:
  * **GUI:** `pages/style.rs:237-241` (`tweaks`) resolves the style **on
    the UI thread every frame**. On GNOME, and on other desktops with
    `gsettings` installed and no `kdeglobals`, that is one process spawn per
    repaint.
  * **Daemon:** `state.rs:215` (`configure_painter`) resolves the style three
    times per change: `settings::check`, `Scene::new` and
    `integration::font_family`. All three block the single-threaded loop.
    While a GUI slider is dragged, every transient preview pays this cost.
  * **Tests:** they inherit the host's desktop.
* **Why:**
  * The core is described as pure logic, but a function that looks pure
    spawns processes.
  * The GUI stutters.
  * The daemon delays ticks.
* **Fix:**
  * Make `resolve` take the accent as a value (`resolve_with_accent(…,
    Color)` already exists) and delete the lazy desktop lookup.
  * **Daemon:** read the accent once at start and again on its inotify
    accent watch (already there), and pass it in. Resolve once per
    configure, then use `Scene::with_style`.
  * **GUI:** take the accent from its off-thread desktop look (`app.rs:230`).
  * If `gsettings` stays, give it a timeout. The portal's
    `org.freedesktop.appearance` `accent-color` key is an alternative.

**M2. Helpers duplicated across crates, and already diverging.** Area:
**core** (owner), **gui**, **daemon-cli**, **render**, **platform**

| Concern | Copies | Divergence |
|---|---|---|
| XDG config home | `core/src/paths.rs:83` (`directories`), `core/src/desktop.rs:44`, `gui/src/desktop.rs:44` | When `HOME` is unset the fallbacks are passwd, `/` and `/tmp`. `state_dir` (`paths.rs:45`) and `home()` (`paths.rs:15`, falls back to `/tmp`) are hand-rolled again. |
| `kdeglobals` INI and KDE colour parsing | `core/src/desktop.rs:62-90`, `gui/src/desktop.rs:116-142` | Two parsers. The GUI ignores alpha; the core keeps it. |
| Which desktop is running | `core/src/desktop.rs:26` (`contains("gnome")`), `gui/src/desktop.rs:39` (split on `:` plus `KDE_FULL_SESSION`), `horalux/src/commands/doctor.rs:44` (`to_uppercase().contains("KDE")`), `platform/src/env.rs` | Four different rules. |
| Generic font families | `horalux/src/daemon/integration.rs:180` (7 names), `render/src/fonts/mod.rs:111` (9 names) | `cursive` and `fantasy` are generic to the renderer. If the user sets one of them as the font, the daemon warns "not installed" (my reading of the code; not run). |
| Finding the sibling binary | `horalux/src/commands/misc.rs:98`, `gui/src/system.rs:60` | Only the GUI honours `HORALUX_BIN`. |
| Runtime directory setup | `horalux/src/daemon/instance.rs:51` (careful), `gui/src/instance.rs:96-103` (careless) | See M4. |

* **Why:** a fix applied to one copy leaves the others wrong. Every one of
  these differences is a bug waiting to be reported.
* **Fix:** one home per concern:
  * `core::paths`: XDG base directories per the spec (absolute values only,
    passwd fallback, never `/tmp`), `ensure_runtime_dir()`, and
    `sibling_binary(name, env_var)`.
  * `core::desktop`: `DesktopKind::detect()` and a tiny `kdeglobals` reader
    used by both the accent and the GUI theme code.
  * `render`: export `is_generic_family()`.

  Then drop the `directories` crate and with it the MPL `option-ext`
  exception in `deny.toml`.

**M3. Two placement engines; the core one is dead in production and the GUI
uses it.** Area: **core**, **platform**, **gui**

* **Where:**
  * `crates/horalux-core/src/placement.rs:154` (`place`), `:166`
    (`layer_margins`), `:188` (`layer_anchor_edges`).
  * `crates/horalux-platform/src/layout.rs:60` (`place_frame`), `:205`
    (`surface_layout`, which handles insets and cropping).
* **What:**
  * The platform crate rewrote placement; `layer_*` are now used only by
    tests.
  * The GUI position diagram (`gui/src/pages/position.rs:148`) still calls
    `placement::place`. That ignores frame insets and cropping, so for styles
    with shadow or glow the preview can differ from the screen.
  * `ARCHITECTURE.md` still says placement maths live in core, and
    `wayland/surface.rs:6` says margins come from `horalux_core::placement`.
* **Why:** there are two sources of truth for the project's main user-visible
  promise, "offset measures to the visible clock".
* **Fix:**
  * Move `place_axis` and `place_frame` (pure maths, no platform types) into
    `core::placement`.
  * Delete the dead functions.
  * Have the GUI call the same function with the rendered frame's insets.

**M4. The GUI's single-instance code skips the runtime directory checks and
the peer check.** Area: **gui** (security)

* **Where:** `crates/horalux-gui/src/instance.rs:96-103` (`claim`) and `:160`
  (`forward`).
* **What:** without `XDG_RUNTIME_DIR`, the GUI uses `/tmp/horalux-$UID` as it
  finds it. It does not check ownership or mode, unlike the daemon's
  `prepare_runtime_dir`. It puts its lock and its `.gui` socket inside, and
  `forward()` connects with no `SO_PEERCRED` check.
* **Why:** another user who creates that directory first can receive the
  launcher's activation token, and can stop the settings window from opening.
  The impact is low, but the code is inconsistent with the daemon's careful
  model.
* **Fix:**
  * Use the shared `ensure_runtime_dir()` from M2.
  * Check `peer_uid(&stream)` in `forward()`.

**M5. The systemd user unit has no hardening.** Area: **dist**

* **Where:** `dist/horalux.service`.
* **What:** the unit has none of the cheap sandboxing options. Also,
  `ExecReload=/bin/kill` assumes `/bin/kill` exists, which is not true on
  NixOS.
* **Why:** the daemon parses user-writable files, uses `dlopen` and talks to
  the display server. Defence in depth is nearly free.
* **Fix:**
  * Add the options below. Untested, because there is no user systemd in
    the review container. Verify them with
    `systemd-analyze --user security horalux.service` and the verification
    scripts.

    ```ini
    Type=exec
    ExecReload=@HORALUX_BIN@ reload
    NoNewPrivileges=yes
    LockPersonality=yes
    RestrictRealtime=yes
    RestrictSUIDSGID=yes
    RestrictNamespaces=yes
    MemoryDenyWriteExecute=yes
    SystemCallArchitectures=native
    SystemCallFilter=@system-service
    RestrictAddressFamilies=AF_UNIX
    UMask=0077
    # Optional (user units need user namespaces for these):
    # ProtectSystem=strict
    # ReadWritePaths=%h/.config/horalux %h/.cache/fontconfig %t
    ```

  * Do not use `PrivateTmp` or `ProtectHome`. The X11 socket lives in
    `/tmp/.X11-unix`, and the daemon writes `~/.config/horalux` and reads
    fonts and styles from `$HOME`.
  * `AF_UNIX` alone breaks only `DISPLAY=host:0`; document that.
  * Consider `Slice=app-graphical.slice`, per systemd's desktop-environment
    integration conventions.

**M6. CI does not run what catches platform and packaging regressions.**
Area: **ci**

* **Where:** `.github/workflows/ci.yml`.
* **What CI does well:** fmt, clippy, tests, rustdoc with `-D warnings`,
  desktop metadata, a release smoke render, MSRV, deny and Sphinx.
* **What it misses:**
  * The existing `scripts/verify-x11.sh openbox` and `none`. They run in a
    container on Xvfb with picom.
  * Headless sway for layer-shell (`scripts/verify-sway.sh`).
  * The headless e2e subset (`HX_QA_NO_DISPLAY=1 tests/e2e/run-all.sh`, once
    QA commits it).
  * `shellcheck` on `scripts/**/*.sh`.
  * An `install.sh` staging and uninstall test under a `DESTDIR` whose path
    contains a space (see L9).
  * A build of `tools/style-lab`, which is a separate workspace and will rot.
* **Hygiene gaps:**
  * No workflow `permissions: contents: read`.
  * Actions pinned by tag rather than by SHA, and no Dependabot.
  * No `concurrency` cancel.
  * No `rust-toolchain.toml`, so local clippy can differ from CI's 1.97.
* **Fix:** add an `e2e-x11` job and a `scripts` job (shellcheck plus the
  install test) on `ubuntu-24.04`. The x11 job installs `xvfb openbox picom
  xdotool x11-utils wmctrl imagemagick`, then runs
  `cargo build -p horalux-platform --examples` and
  `scripts/verify-x11.sh openbox 51`. Add a sway job next if runtime allows.

### Low

**L1. The `unsafe` policy is not enforced by a lint.** Area: **core**
(workspace)

* **Where:** `Cargo.toml` `[workspace.lints]`;
  `crates/horalux-render/src/fonts/fontconfig.rs:15` has
  `#![allow(unsafe_code)]`, which does nothing because the lint is never
  denied.
* **What:** there are four `unsafe` sites:
  * fontconfig FFI;
  * the font `mmap` (`fonts/mod.rs:280`);
  * the `setsid` `pre_exec` (`horalux/src/client.rs:151`);
  * the GUI Wayland activation (`gui/src/activate.rs:85,93`).

  All have sound `SAFETY:` comments.
* **Fix:** set `unsafe_code = "deny"` in the workspace lints and
  `#[allow(unsafe_code)]` at those four sites, so that a fifth needs a
  reviewed allow.

**L2. The public API is larger than needed and hides dead code.** Area:
**core**

* **What:** core items such as `placement::layer_margins` and
  `layer_anchor_edges`, `paths::cache_dir`, `LineReader::get_ref` and
  `desktop::{kde_accent, gnome_accent, parse_kdeglobals}` are `pub` but used
  only inside the crate. The glob re-exports `pub use self::protocol::*` and
  `schema::*` widen it further.
* **Why:** every crate is `publish = false`, so `pub` buys nothing and stops
  `dead_code` from firing. That is how M3's dead code went unnoticed.
* **Fix:** use `pub(crate)` wherever there is no outside caller, and list
  re-exports explicitly.

**L3. `EventStream::next(timeout)` shadows `Iterator::next`.** Area: **core**

* **Where:** `crates/horalux-core/src/ipc/transport.rs:416,426`.
* **What:** the inherent method and the trait method share a name but behave
  differently. Readers will mix them up.
* **Fix:** rename the inherent one to `recv_timeout`.

**L4. The IPC accept loop can spin, and nothing caps resources.** Area:
**daemon-cli**

* **Where:** `crates/horalux/src/daemon/ipc.rs:256-269`.
* **What:**
  * On `EMFILE` the listener stays readable (level-triggered), so the loop
    spins at 100 % CPU.
  * There is no cap on clients (each may buffer 1 MiB in plus 4 MiB out).
  * `read_requests` answers every queued line before yielding, and each `set`
    costs a full reconfigure.
* **Fix:**
  * Cap clients at about 32.
  * On `EMFILE`, deregister the listener for a second.
  * Process at most N lines per wake-up.

**L5. Watching `/etc` wakes the daemon for unrelated files.** Area:
**daemon-cli**

* **Where:** `crates/horalux/src/daemon/watch.rs:110`.
* **What:** names are filtered after the wake-up, so every change in `/etc`
  (for example `resolv.conf` on DHCP or VPN changes) is a wake-up. That
  undermines the "0 wake-ups between ticks" goal.
* **Fix:**
  * Watch `/etc/localtime` itself (`IN_DONT_FOLLOW | IN_ATTRIB |
    IN_DELETE_SELF | IN_MOVE_SELF`), and watch the directory only while that
    file is missing.
  * Measure with `tests/e2e/wakeups.sh`.
  * Coordinate with `tz.rs` **(in flight)**.

**L6. The `HORALUX_RUNTIME_DIR` override is chmod-ed.** Area: **daemon-cli**

* **Where:** `crates/horalux/src/daemon/instance.rs:83-85`.
* **What:** an existing directory given in the override is silently changed
  to 0700. Pointing it at `$HOME` or `~/.cache` changes that directory's
  mode.
* **Fix:** tighten only directories the daemon created, or always use a
  `horalux/` subdirectory, as with `XDG_RUNTIME_DIR`.

**L7. Latent panics.** Area: **daemon-cli**

* **Where and what:**
  * `daemon/visibility.rs:84-87`: `flash` falls back to
    `chrono::Duration::MAX` and then adds it to `now`, which panics on
    overflow. It is reachable only if a caller stops clamping.
  * `Clock::starting_at` with an absurd `--fake-time`, which is test-only.
* **Fix:** use `checked_add_signed` and saturate.

**L8. Timing-dependent tests.** Area: **daemon-cli**, **core**

* **Where:**
  * `crates/horalux/src/daemon/tests.rs:81-88` asserts "no re-render within
    the same minute" against real time, so it fails if it starts at
    hh:mm:59.9.
  * `crates/horalux-core/src/ipc/transport.rs:598-600` asserts that elapsed
    time is under 400 ms, which is flaky on a loaded 2-core runner.
* **Fix:**
  * Use `Clock::starting_at("…T12:00:30Z")`, as the interval test already
    does.
  * Widen the upper bounds, or assert only lower bounds.

**L9. `install.sh` word-splits paths.** Area: **dist**

* **Where:** `scripts/install.sh:44-53` (`FILES`), `:71-73`
  (`for f in $FILES`).
* **What:**
  * A `PREFIX`, `DESTDIR` or `HOME` containing a space breaks uninstall: the
    fragments are tested and removed, and `set -e` aborts halfway. Globbing
    is not disabled either.
  * `DESTDIR` without `PREFIX` stages files under `$HOME/.local`.
* **Fix:**
  * Keep the file list in a function, or loop with `while IFS= read -r f`,
    and `set -f`.
  * Require `PREFIX` when `DESTDIR` is set.
  * Optionally install the systemd unit for packagers
    (`$PREFIX/lib/systemd/user/`, placeholder filled in with `sed`).

**L10. Desktop integration gaps.** Area: **dist**

* **What:**
  * The `.desktop` `Exec=` lines rely on `PATH`. With `~/.local` installs on
    sessions whose `PATH` lacks `~/.local/bin`, the menu entry and its actions
    fail without telling anyone.
  * There is only a scalable SVG icon.
  * The metainfo has no `<screenshots>`, `<branding>`, or `<requires>` /
    `<recommends>` (`display_length`, `control`).
  * There is no man page for `horalux-gui`.
* **Fix:**
  * Have `install.sh` write absolute `Exec=` paths for non-system prefixes.
  * Add a 128 px PNG icon.
  * Add screenshots from `docs/_static/gui/` to the metainfo.
  * Generate `horalux-gui.1` with `clap_mangen`.

**L11. The broken-pipe handling is brittle.** Area: **daemon-cli**

* **Where:** `crates/horalux/src/main.rs:94-108`.
* **What:** it matches the text of std's panic message, which can change.
* **Fix:** write through a helper that maps `ErrorKind::BrokenPipe` to exit
  0.

**L12. Some files and functions are past the project's size rule.** Area:
**core**, **daemon-cli**, **gui**, **render**

* **Files** (ARCHITECTURE asks for about 600 lines at most):
  * `core/src/config/mod.rs`: 866 lines. Split into types, lenient loading
    and editing.
  * `core/src/ipc/transport.rs`: 640 lines. Move the tests out.
  * `horalux/src/daemon/state.rs`: 609 lines.
* **Functions** (clippy pedantic `too_many_lines`):
  * `render/src/faces/binary.rs:59`: 151 lines.
  * `gui/src/pages/position.rs:70`: 172 lines.
  * `gui/src/pages/style.rs:299`: 129 lines.
  * `gui/src/paint.rs:188`: 133 lines.

**L13. Error types are inconsistent.** Area: **daemon-cli**, **render**,
**gui**

* **What:** `Result<_, String>` appears in:
  * `Daemon::save_now` and `Daemon::reload`;
  * `fontconfig::Api::load`;
  * several GUI paths.

  `InstanceError` is a hand-written error type.
* **Fix:** use `thiserror` enums in libraries and `anyhow` at the binary
  edges, as `ARCHITECTURE.md` says.

**L14. Narrowing casts with unstated invariants.** Area: **platform**

* **Where:**
  * `x11/window.rs:106-107`: `pos as i16`, while the same file already has a
    clamping `c16` helper.
  * `wayland/surface.rs:303-359`: `u32 as i32` on buffer sizes.
* **What:** these are safe today only because `MAX_SIDE` caps frame sizes.
* **Fix:** use the clamp helper or `try_from`, and say what bounds them.

**L15. Duplicate dependencies make the GUI binary large.** Area: **gui**

* **What:**
  * The daemon has only one duplicate (`miniz_oxide`).
  * The GUI carries two copies each of `harfrust`, `skrifa` and `read-fonts`
    (egui 0.38 uses older versions than `horalux-render`), `x11rb` 0.13 and
    0.14, three `smithay-client-toolkit` versions and two `calloop`
    versions: 30 MB in release.
* **Fix:** align `horalux-render`'s shaping crates with egui's versions until
  egui upgrades, or accept this and document it.

### Nit

* **`deny.toml`.** The `MIT-0` allowance is never used, and cargo-deny warns
  about it.
* **Contributor traps.** `default-members` leaves out the libraries, so a
  plain `cargo test` skips most tests. Drop `default-members` or document it;
  the CONTRIBUTING draft documents it.
* **`ARCHITECTURE.md` drift:**
  * placement location (M3);
  * the `styles/` path, which is `crates/horalux-core/styles/`;
  * "refuse another uid": root is accepted;
  * `scripts/perf.sh`, which is being added now.
* **Spelling.** The config uses US spelling (`behavior`, `color`) while the
  GUI page and `--page behaviour` use UK spelling. State the convention in
  the docs.
* **`write_atomically`.** It opens its temporary file without `create_new`
  (`core/src/config/persist.rs:387-389`).
* **`Option<Option<BlurRegion>>`** in `platform/src/x11/window.rs:56`. A
  three-state enum reads better.
* **Pedantic clippy.** 800 warnings, mostly `must_use_candidate` (124) and
  casts (around 250). Worth turning on in the workspace lints:
  * `semicolon_if_nothing_returned`, `ignored_unit_patterns`,
    `redundant_closure_for_method_calls`;
  * `match_same_arms`, `needless_pass_by_value`, `unused_self`,
    `items_after_statements`;
  * `too_many_lines`, with `too-many-lines-threshold = 150` in `clippy.toml`.
* **Font `mmap`.** It can `SIGBUS` if a font file is truncated in place. This
  is documented and accepted, and is normal practice.

## What was run

| Check | Result |
|---|---|
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `… -W clippy::pedantic` | 800 warnings; notable ones listed above |
| `cargo test --workspace` | 264 passed, 4 ignored (QA's known bugs), 47 s |
| `cargo doc --workspace --no-deps` with `RUSTDOCFLAGS=-D warnings`, also `--document-private-items` | clean |
| `cargo fmt --check` | clean |
| `cargo deny check` (0.22.3, installed under `/tmp`) | advisories **failed** (H3); bans, licences and sources ok; 21 duplicate warnings |
| `cargo-machete` | did not build on 1.97 (needs an unstable feature); checked by hand: no unused dependencies (`fontique` is used only for a feature flag, which is documented) |
| `desktop-file-validate` | clean |
| `appstreamcli validate --pedantic` | clean |
| Probes with the debug and release binaries against a private runtime directory | reproduced H1 and H2; the render sanitising held |

## Not assessed

* **Real desktop sessions and the compositor verification scripts.** They
  need compositors; QA is running them.
* **Performance (RSS, wake-ups, binary size).** Not reviewed because the work
  is in flight. For reference, the release `horalux` binary is 14 MB, with
  10 MB of text.
* **`tz.rs` and chrono-tz removal.** In flight.
* **`tests/e2e`, `qa_daemon.rs` and `scripts/perf.sh`.** In flight.
* **The proposed systemd hardening.** There is no user systemd in the review
  container.
* **The Sphinx build.** CI covers it.
* **GUI visual design and accessibility.**
