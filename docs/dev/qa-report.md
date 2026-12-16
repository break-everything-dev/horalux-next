# QA report

Systematic validation of Horalux against its requirements (the user's list
and [`ARCHITECTURE.md`](ARCHITECTURE.md)), 15 December 2026.

* **Builds tested:** release binaries at `fa17f7d` (first pass), then every
  finding re-checked at `98d1bce` (code identical to `5275400`, the head when
  this report was written).
* **Method:** the real `horalux` daemon, CLI and `horalux-gui` in private
  environments (temporary `HOME`, `XDG_*`, `HORALUX_RUNTIME_DIR`), on real
  display servers: Xvfb + Openbox + picom (and without picom), Xvfb +
  `kwin_x11`, Xvfb + Mutter (X11, spot checks), headless sway 1.9, KWin 5.27
  Wayland nested in Xvfb, plus the headless backend. Placement by pixel
  measurement of screenshots, click-through with injected clicks reaching a
  logging window underneath (with a sanity click), cost from
  `/proc/PID/status` context switches and CPU ticks, time zones in a private
  mount namespace, schedules with `horalux daemon --fake-time`.
* **Tests left behind:** `tests/e2e/*.sh` (run all with
  `tests/e2e/run-all.sh`; `HX_QA_NO_DISPLAY=1` runs only the headless ones)
  and `crates/horalux/tests/qa_daemon.rs`. Checks tagged `[BUG-N]` reproduce a
  bug below and fail until it is fixed; Rust tests for open bugs are
  `#[ignore = "BUG-N ..."]` (run with `-- --ignored`).

At head: **147 e2e checks pass, 17 fail** (all of them open bugs below),
0 skipped; Rust QA tests: 3 pass, 3 ignored (open bugs).

## Status after the fix round (16 December 2026)

Every bug below was fixed by its owner after this report, then re-checked
with the end-to-end tests at `cddf141` and later. Three checks were outdated
rather than failing (`set` now *refuses* NaN and bad overrides instead of
warning, and a stopped daemon may linger as an unreaped zombie in a
container); they were updated to test the new, stricter behaviour.

| Bug | Severity | Fixed in |
|---|---|---|
| BUG-1 IPC listener spins when descriptors run out | High | `7db61df`, `c6d4f12` (32-client cap, 250 ms accept back-off, one descriptor per client) |
| BUG-2 frame cap does not work | Medium | `7d4f70c` (scale reduced to fit, planned before allocating) |
| BUG-3 unsaved GUI edits lost on outside change | Medium | `05793c6` (per-setting three-way merge) |
| BUG-4 deleted socket / runtime directory | Medium | `7db61df` (re-created via inotify, or the daemon gives way) |
| BUG-5 live `over_fullscreen` on layer-shell | Medium | `4e0e400` |
| BUG-6 unsavable changes reported as saved | Low/Medium | `7db61df` |
| BUG-7 unknown backend exits 75 | Low | `7db61df` (exit 78, excluded from restarts) |
| BUG-8 `status` says hidden during a flash | Low | `7db61df` |
| BUG-9 CRLF line endings lost | Low | `47c40ea` |
| BUG-10 NaN and wrongly typed overrides | Low | `47c40ea` |
| BUG-11 embedded newlines in warnings | Low | `4087f57` |
| BUG-12 seven-segment word face | Low | `06d2c86` |
| BUG-13 missing style reported twice | Low | `7db61df` |
| BUG-14 `config check` misses style problems | Low | `7db61df` |
| BUG-15 memory above the documented figures | Low | `e58471e`, `66caadf`, `473e60d` (10–11 MB RSS; see `docs/performance.md`) |

## Test matrix

Environments: **HL** headless backend · **OB** X11 Openbox + picom (and
shaped, picom stopped) · **KX** X11 `kwin_x11` · **MU** X11 Mutter (spot
checks) · **SW** sway, headless · **KW** KWin Wayland, nested · **GN** GNOME
Wayland (Mutter + XWayland) · **HW** real hardware / full Plasma session.

✓ pass · ✗ fail (bug) · ~ partly · – not tested here (reason in the notes) · n/a

| Requirement | HL | OB | KX | MU | SW | KW | GN | HW |
|---|---|---|---|---|---|---|---|---|
| 1. Always mode | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | – | – |
| 1. Interval: wall-clock alignment, DST, odd periods, zones (fake time) | ✓ | ✓ | – | – | – | – | – | – |
| 1. Interval on screen: surface only while shown | ✓ | ✓ | – | – | – | – | – | – |
| 1. `flash` / `hide` / `show` / `toggle` | ✓ | ~ BUG-8 | – | – | – | – | – | – |
| 1. Fades (timing of wake-ups only, not looked at) | ~ | – | – | – | – | – | – | – |
| 2. Click-through, `horalux start` | n/a | ✓ (+ shaped) | ✓ | ✓ | ✓ | ✓ | – | – |
| 2. Click-through, foreground `horalux daemon` (systemd) | n/a | ✓ | ✓ | – | ✓ | ✓ | – | – |
| 2. Click-through, started by the GUI | n/a | ✓ | ✓ | – | ✓ | ✓ | – | – |
| 3. 9 anchors, offset to the visible clock (pixel-exact) | n/a | ✓ | ✓ | ~ by eye | ✓ | ✓ | – | – |
| 3. Fractional scale 1.5 (offset and panel) | n/a | – | – | – | ✓ | – | – | – |
| 3. Monitors: auto / primary / all / name / index / hotplug | n/a | ✓ RandR | – | – | – | – | – | – |
| 3. Above full-screen; under it with `over_fullscreen = false`, changed live | n/a | ✓ | ✓ | – | ✓ (BUG-5 fixed) | ✓ (BUG-5 fixed) | – | – |
| 3. Stays above a raised, active window | n/a | ✓ | ✓ | – | ✓ | ✓ | – | – |
| 4. Single instance (6 daemons + 6 `start` at once) | ✓ | – | – | – | – | – | – | – |
| 4. Single instance after the socket / runtime dir is deleted | ✗ BUG-4 | – | – | – | – | – | – | – |
| 4. GUI starts or attaches to the one daemon, never a second | ✓ | ✓ | ✓ | – | ✓ | ✓ | – | – |
| 4. Settings without a daemon: CLI and GUI (offline) | ✓ | ✓ | – | – | – | – | – | – |
| 4. GUI unsaved edit + CLI change meanwhile | – | ✗ BUG-3 | – | – | – | – | – | – |
| 4. Persistence: comments, unknown keys, dotted keys, inline tables | ✓ (CRLF ✗ BUG-9) | – | – | – | – | – | – | – |
| 4. Unwritable config file | ✗ BUG-6 | – | – | – | – | – | – | – |
| 4. Autostart: XDG entry (valid, starts a working daemon) | ✓ | – | – | – | – | – | – | – |
| 4. Autostart: systemd user unit | – | – | – | – | – | – | – | – |
| 5. Wake-ups: 1/min, 1/s with seconds, 0 paused, ~2 per appearance | ✓ | ✓ (X adds ~1 per present) | – | – | – | – | – | – |
| 5. CPU ≈ 0 % | ✓ | ✓ (≤ 0.1 %) | – | – | – | – | – | – |
| 5. RSS ≤ 12 MB | ✗ BUG-15 | ✗ BUG-15 | – | – | – | – | – | – |
| 5. Time zone change shows at once (no wait for the tick) | n/a | ✓ | – | – | – | – | – | – |
| 5. Wall-clock jumps, suspend / resume | – | – | – | – | – | – | – | – |
| 5. Descriptor exhaustion by idle clients | ✗ BUG-1 | – | – | – | – | – | – | – |
| 5. Display lost: exit 75 (Xvfb / sway / KWin killed) | n/a | ✓ | – | – | ✓ | ✓ | – | – |
| 5. Robustness: malformed config, SIGHUP / SIGTERM, start races | ✓ | – | – | – | – | – | – | – |
| 7. 31 built-in styles × 4 faces render | ✓ (124 previews) | – | – | – | – | – | – | – |
| 7. User styles (new id, overriding a built-in, broken file reported) | ✓ | – | – | – | – | – | – | – |
| 7. `[appearance.override]`, any installed font, missing font warned | ✓ | – | – | – | – | – | – | – |
| 7. Extreme but legal sizes stay whole | ✗ BUG-2 | – | – | – | – | – | – | – |
| 7. Every style on every face looks right | ~ BUG-12 | – | – | – | – | – | – | – |
| 8. 24h / 12h (en_GB "pm", de_DE without AM/PM), seconds | n/a | ✓ | – | – | – | – | – | – |
| 8. Date presets and positions (en_US, fr_FR, ja_JP; above/below/before/after) | n/a | ✓ | – | – | – | – | – | – |
| 8. `%{unix hex bin beat doy week day% words fuzzy tz:…}`, `%c %r %Z %:z` (values checked) | n/a | ✓ | – | – | – | – | – | – |
| 8. Analog (quarters, roman, minute ticks, second hand), binary BCD / plain ± labels, word sentence / grid, exact / five | n/a | ✓ | – | – | – | – | – | – |

Notes on what was not tested:

* **Wall-clock jumps and suspend/resume.** Setting `CLOCK_REALTIME` needs
  `CAP_SYS_TIME` and would disturb everything else on the shared machine;
  time namespaces do not cover the real-time clock. Code review: one
  absolute `CLOCK_REALTIME` timerfd with `TFD_TIMER_CANCEL_ON_SET`, re-armed
  from scratch on `ECANCELED` (which the kernel also delivers after resume),
  everything recomputed from "now". One small finding: after a backward jump,
  `Visibility::clamp_flash` gives a running flash its full length again rather
  than what was left of it.
* **systemd user unit:** no user manager in the container (`systemctl
  --user` has no bus); only the XDG autostart path ran.
* **GNOME Wayland, Hyprland, COSMIC, real hardware, full Plasma
  (plasmashell), KWin blur, mixed-scale multi-monitor Wayland:** not
  available here or covered only by the platform scripts with `overlay_demo`,
  not with the real daemon.
* Interval mode, `flash` and the fades were exercised on X11 and headless; on
  Wayland only always mode (the logic is shared, the surfaces are not).

## Bugs, by severity

Components: core · render · platform · daemon-cli · gui · styles · docs.

### BUG-1 (High) — IPC listener spins at 100 % CPU and floods the log when descriptors run out
*Component: daemon-cli (`daemon/ipc.rs`, `accept_all`). Open.*

* **Environment:** any (reproduced headless and on X11).
* **Steps:**
  ```sh
  (ulimit -n 41; HORALUX_BACKEND=none horalux daemon >d.log 2>&1) &
  python3 -c 'import socket,time,os; p=os.environ["XDG_RUNTIME_DIR"]+"/horalux/horalux.sock"
  s=[socket.socket(socket.AF_UNIX) for _ in range(60)]; [x.connect(p) for x in s]; time.sleep(5)'
  ```
  (limits 40 and 42 fail a later `dup` instead and only drop the client;
  41 makes `accept()` itself fail.)
* **Expected:** extra clients are refused or dropped, CPU stays near 0, at
  most an occasional warning.
* **Actual:** 100 % CPU (150 ticks in 1.5 s) and about a million
  `WARN cannot accept an IPC connection: Too many open files` lines in 2.5 s
  (380 MB of log in 5 s in one run). The listener is level-triggered and the
  error path says "try again on the next wake-up", which is immediately. The
  detached daemon's log is only rotated at start, so it can fill the disk.
  Each client costs 3 descriptors and there is no client cap, so with the
  usual soft limit of 1024 about 340 idle connections from any process of the
  user are enough.
* **Suggestion:** cap clients (say 64), pause the listener source for a
  second on `EMFILE`/`ENFILE` (or accept and close with a reserve fd),
  rate-limit the warning.
* **Test:** `tests/e2e/daemon-robustness.sh`.

### BUG-2 (Medium) — the 2048 px frame cap does not work: legal settings give a clipped clock and huge frames
*Component: render (`renderer.rs`, `Renderer::build` / `base_layer`). Open.*

* **Steps:** `horalux set appearance.scale 8; horalux face analog; horalux set clock.analog.size 2048; horalux preview --out a.png`.
  Also `clock.custom '%A %d %B %Y %H:%M:%S %Z %{beat} %{fuzzy}'` at scale 8,
  and `appearance.override.text.size 4000` at scale 8.
* **Expected:** the renderer scales the clock down to `MAX_SIDE` (2048 px) and
  the whole clock is visible.
* **Actual:** a 4096 × 4096 frame with only the top-left quarter of the dial
  ([evidence](../../tests/e2e/evidence/bug2-analog-scale8-clipped.png)); the
  long line is 4096 px wide and cut off on the right
  ([evidence](../../tests/e2e/evidence/bug2-long-line-scale8-clipped.png));
  the text override gives 4096 × 3285 showing "17" only, `preview` peaks at
  270–305 MB RSS, and the daemon holds 45 MB with the long line.
* **Likely cause:** `side` is measured after `base_layer` clamped the size to
  `MAX_SIDE * 2`, so the correction factor comes from 4096 instead of the real
  size (16384 for the dial), and it is applied once without checking again.
  Override sizes are not bounded.
* **Test:** `tests/e2e/config-robustness.sh`.

### BUG-3 (Medium) — an unsaved edit in the settings window is lost when the CLI changes any setting meanwhile
*Component: gui (session handling of `ConfigChanged` while there is a draft); the
protocol cannot tell a client what is saved. Open.*

* **Environment:** X11 Openbox, daemon running.
* **Steps:** `horalux-gui --page position`; click the stage, press → five times
  (the clock moves live, offset `[19, 24]`, unsaved); run `horalux set
  clock.face analog`; press Ctrl+S in the window.
* **Expected:** Apply saves the window's offset as well (or the window still
  shows it as unsaved, or says that it was replaced).
* **Actual at `fa17f7d`:** the preview stays on screen, but Apply and Revert go
  grey (the draft is taken for saved); the file gets the face but not the
  offset, and `horalux restart` drops it
  ([evidence](../../tests/e2e/evidence/bug3-gui-preview-marked-saved.png)).
  **At head** (after `7313a5d`, the CLI change discards the preview): the
  window silently adopts the daemon's settings as its draft; the 5 px edit
  disappears from the window without notice and Ctrl+S saves nothing of it.
* **Test:** `tests/e2e/gui.sh`.

### BUG-4 (Medium) — a deleted socket makes the daemon unreachable; a deleted runtime directory allows two clocks
*Component: daemon-cli (`daemon/instance.rs`, `client.rs`). Open.*

* **Steps:** `horalux start; rm "$XDG_RUNTIME_DIR/horalux/horalux.sock"`, then
  `horalux status`, `horalux start`, `horalux stop`. Separately:
  `horalux start; rm -rf "$XDG_RUNTIME_DIR/horalux"; horalux start`.
* **Expected:** never two clocks; the CLI notices that daemon *N* (its pid is
  in `daemon.lock`) runs without a socket and can stop it, or the daemon
  re-creates its socket (inotify on the runtime dir, or on `SIGHUP`).
* **Actual:** `status` says "The clock is not running" (exit 3) while the clock
  is on screen; `start` waits 8 s and fails ("the daemon does not answer", the
  new daemon logs "already running (pid N)"); `stop` cannot stop it. With the
  runtime directory deleted, a second daemon starts: two clocks.
* **Test:** `tests/e2e/daemon-robustness.sh`.

### BUG-5 (Medium, fixed in `4e0e400`) — `over_fullscreen` changed while shown did not apply on layer-shell
*Component: platform. Fixed; regression checks in `sway.sh` and `kwin-wayland.sh`.*

On sway, `set_layer` was sent without a commit, so the change applied at the
next minute tick; KWin 5.27 ignored `set_layer`, so it applied only after a
restart (both directions). The surface is now recreated; both tests pass at
head.

### BUG-6 (Low/Medium) — changes that cannot be saved are accepted and silently lost
*Component: daemon-cli. Open.*

* **Steps (as a normal user):** `chmod 444 config.toml; chmod 555 ~/.config/horalux; horalux start; horalux set clock.seconds true; horalux set clock.date iso; horalux stop`.
* **Expected:** `set` (or at least `stop`) says the change could not be saved.
* **Actual:** every command exits 0 with no warning, `stop` says "Stopped the
  clock", and the changes are gone. Only `horalux status` shows "cannot save
  the settings". Without a daemon the error is printed twice:
  "Permission denied (os error 13): Permission denied (os error 13)".
* **Test:** `tests/e2e/daemon-robustness.sh` (needs root to drop to `nobody`).

### BUG-7 (Low) — an unknown backend exits 75, so systemd retries a typo
*Component: daemon-cli. Open.* `HORALUX_BACKEND=bogus horalux daemon` (or
`--backend bogus`) exits 75 (temporary failure); the unit restarts it five
times. Expected 78 (`RestartPreventExitStatus`) or 2 (usage).
Tests: `daemon-robustness.sh`, `qa_daemon.rs` (ignored).

### BUG-8 (Low) — `horalux status` says "hidden" during a flash
*Component: daemon-cli. Open.* `horalux hide; horalux flash 3s; horalux status`
prints "clock hidden (resume with `horalux show`)" while the clock is on
screen (`--json`: `visible: true, paused: true`). Tests: `x11-openbox.sh`,
`qa_daemon.rs` (ignored).

### BUG-9 (Low) — saving turns CRLF line endings into LF
*Component: core (`config/persist.rs`). Open.* A config written with CRLF
endings comes back with LF after any `horalux set`; the docs promise the
layout stays exactly as written. Test: `config-robustness.sh`.

### BUG-10 (Low, partly fixed) — `set` is not strict for NaN and style overrides
*Component: core (`config`). Open.* `horalux set appearance.scale nan` stores
1.0 without a warning; `horalux set appearance.override.text.size abc` and
`appearance.override.nonsense.key 1` are accepted (the docs say `set` is
strict), and the renderer then ignores the whole override. Fixed in
`4087f57`: out-of-range offsets and negative sizes now get a clear message.
Tests: `config-robustness.sh`, `qa_daemon.rs` (ignored).

### BUG-11 (Low, fixed in `4087f57`) — warnings with embedded newlines and internal type names
*Component: core.* Load warnings read "…\nin \`clock.face\`\n; using the
default" and "data did not match any variant of untagged enum Raw". Fixed;
regression checks in `config-robustness.sh` and `qa_daemon.rs`.

### BUG-12 (Low) — seven-segment styles make the word face hard to read
*Component: styles / render. Open.* With `lcd` and `led`, the word face draws
"twenty-five past six" as "tWEnty-FiuE PASt / S,x": the "i" looks like a
comma and the "x" comes from a fallback font
([evidence](../../tests/e2e/evidence/bug12-seven-segment-word-face.png)). Dates
were made readable in `b481149`; the word face was not.

### BUG-13 (Low) — a missing style is reported twice in `status`
*Component: daemon-cli. Open.* With `style = "nope"`: "appearance.style: no
style "nope"; "glass" is used instead" and "unknown style "nope"; using
"glass"".

### BUG-14 (Low) — `config check` misses some style problems
*Component: core / styles. Open.* Unknown keys under `[appearance.override]`
and user styles whose font is not installed (or an unknown `builtin:` font)
pass `config check`; they surface only at render time (log line in `preview`).

### BUG-15 (Low) — memory above the documented figures
*Component: docs / perf. Open.* Idle RSS: 12.7 MB headless, 12.4–13.5 MB on X11
(16 MB after an hour of edits), against "≤ 12 MB" in `ARCHITECTURE.md` and
"about 10 MB" in the README. About 8.4 MB of it is the mapped 14 MB binary
(shared); PSS is 8.5 MB, private dirty 6.5 MB. Either trim or document PSS.
Test: `wakeups.sh`.

### Observations (not bugs)

* In interval mode between appearances, `toggle` pauses the clock, so nothing
  visible happens (as documented, but surprising on a shortcut).
* `status` says "visible" while `over_fullscreen = false` keeps the clock under
  a full-screen window.
* One clock per user: a second, concurrent graphical session of the same user
  gets none (the lock lives in `XDG_RUNTIME_DIR`).
* On X11 each present also brings an X event: about 2.5 wake-ups a minute,
  2.8 a second with seconds, 5 a second for an analog face with a second hand;
  CPU stays at or below 0.1 %.
* Commit `4087f57` (another agent's) swept an early version of
  `crates/horalux/tests/qa_daemon.rs` into the tree; the QA commit updates it.

## End-to-end tests

| Script | Needs | Time | Covers |
|---|---|---|---|
| `config-robustness.sh` | — | 20 s | broken configs, layout preservation, extremes, `set` messages |
| `daemon-robustness.sh` | — (root for one check) | 40 s | start races, deleted socket, fd exhaustion, signals, exit statuses, unwritable file |
| `wakeups.sh` | — (`HX_WAKEUPS_X11=1` for X11) | 70 s | wake-ups, CPU, RSS per mode |
| `x11-openbox.sh` | Xvfb, openbox, picom | 70 s | anchors, click-through ×3, full-screen, interval, flash, shaped, exit 75 |
| `kwin-x11.sh` | Xvfb, kwin_x11 | 60 s | anchors, click-through ×3, restacking, full-screen |
| `sway.sh` | sway, grim | 60 s | click-through ×3, full-screen, scale 1.5, anchors, exit 75 |
| `kwin-wayland.sh` | kwin_wayland, Xvfb | 80 s | anchors, click-through ×3, full-screen, exit 75 |
| `gui.sh` | Xvfb, openbox | 40 s | attach, offline save with comments, draft + CLI change |
| `timezone.sh` | root (`unshare -m`), Xvfb | 15 s | time-zone change repaints at once |

Build first: `cargo build --release -p horalux -p horalux-gui` and
`cargo build -p horalux-platform --examples`. Each script prints
PASS/FAIL/SKIP lines, kills what it started by PID, and keeps its screenshots
and logs in `/tmp/hx-e2e-*` when something fails (`KEEP=1` always keeps them).
