# Performance: measurements and decisions

The daemon's budget (`ARCHITECTURE.md`): RSS ≤ 12 MB with a system font, no
wake-ups between ticks, one per minute (per second with seconds), ≈ 0 % CPU,
nothing while hidden or paused. User-facing summary: `docs/performance.md`.

## Method

`scripts/perf.sh BACKEND [SECONDS]` (backends `none`, `x11` = Xvfb + Openbox
+ picom, `sway` = headless sway, `kwin` = KWin Wayland `--virtual`) runs four
daemons at once, each with its own private environment, its own display
server and its **own copy of the binary** (synced to disk, so that page-cache
pages neither count as dirty nor are shared between the daemons, which would
lower PSS), with the default style:

* `always`: shown, no seconds; `seconds`: `clock.seconds = true`;
* `interval`: every 30 s for 8 s with the default 250 ms fade; memory sampled
  at :03-:06 (shown) and :18-:24 (hidden) of each half minute;
* `paused`: `horalux hide` after start.

After 3 s of settling it reads, over 65 s, `/proc/PID/stat` (utime + stime,
1 tick = 10 ms), `voluntary_ctxt_switches` (wake-ups: every time the thread
blocks, including blocking on a reply from the display server) and
`/proc/PID/smaps_rollup` (RSS, PSS, Private_Dirty). Reading `/proc` does not
wake the daemon. Machine: 2 cores, no GPU, glibc 2.39, Xvfb 21.1, sway 1.9,
KWin 5.27. Render times: `cargo run --release -p horalux-render --example
bench` (per frame, 300 frames, `first` = new scene incl. fonts). X11 drag:
a managed window moved 600 times with `xdotool windowmove` (~60/s).

## Before and after

Before = `5275400` (chrono-tz, thin LTO, no trimming); after = `66caadf`.
MiB; CPU ticks and wake-ups over 65 s.

| Backend, mode | RSS before → after | PSS | Private dirty | Peak | CPU ticks | Wake-ups |
|---|---|---|---|---|---|---|
| headless, always | 12.9 → **10.2** | 10.5 → 7.9 | 3.2 → 1.8 | 16.1 → 13.6 | 0 → 0 | 2 → 1 |
| headless, seconds | 13.0 → 10.6 | 10.6 → 8.3 | 3.2 → 1.9 | 16.1 → 13.7 | 4 → 4 | 65 → 65 |
| headless, interval shown / hidden | 12.9 / 12.9 → 10.9 / **8.5** | 10.5 → 8.5 / 6.6 | 3.2 → 2.1 / 1.2 | | 0 → 3 | 29 → 26 |
| headless, paused | 12.8 → **9.5** | 10.4 → 7.4 | 3.2 → 1.3 | | 0 → 0 | 0 → 0 |
| X11, always | 13.0 → 10.8 | 10.6 → 8.4 | 3.2 → 2.0 | 16.2 → 14.0 | 0 → 0 | 1 → 2 |
| X11, seconds | 13.2 → 11.1 | 10.7 → 8.7 | 3.4 → 2.3 | | 4 → 5 | 189 → 184 |
| X11, interval shown / hidden | 13.0 / 11.5 → 11.1 / 9.9 | | | | 2 → 4 | 78 → 91 |
| X11, paused | 13.1 → 9.8 | 10.7 → 7.6 | 3.2 → 1.4 | | 0 → 0 | 0 → 0 |
| sway, always | 13.4 → 10.9 | 10.8 → 8.5 | 3.3 → 1.9 | 16.3 → 14.0 | 0 → 0 | 1 → 1 |
| sway, seconds | 13.5 → 11.3 | 10.8 → 9.0 | 3.4 → 2.1 | | 4 → 5 | 130 → 122 |
| sway, interval shown / hidden | 13.4 / 13.2 → 11.3 / 10.1 | | | | 2 → 3 | 38 → 33 |
| sway, paused | 13.1 → 9.9 | 10.7 → 7.8 | 3.2 → 1.4 | | 0 → 0 | 0 → 0 |
| KWin Wayland, always | 13.2 → 11.0 | 10.6 → 8.5 | 3.3 → 1.9 | 16.2 → 13.9 | 0 → 0 | 1 → 2 |
| KWin Wayland, seconds | 13.6 → 11.0 | 10.9 → 8.4 | 3.3 → 2.1 | | 5 → 5 | 95 → 75 |
| KWin Wayland, interval shown / hidden | 13.4 / 11.6 → 11.3 / 10.1 | | | | 3 → 4 | 34 → 54 |
| KWin Wayland, paused | 13.1 → 9.9 | 10.7 → 7.8 | 3.2 → 1.4 | | 0 → 0 | 0 → 0 |

| Other | Before | After |
|---|---|---|
| `appearance.scale 8`, then back to 1 (headless) | 32.9 → 32.9 MiB | 29.4 → **10.5** MiB |
| X11: dragging a window, 600 moves | 607 wake-ups | **133** |
| `horalux` / `horalux-gui` on disk | 14.3 / 30.0 MB | **8.2 / 17.2** MB |
| Render, glass digital / + seconds and date / word grid | 0.23 / 0.57 / 1.05 ms | 0.27 / 0.51 / 1.26 ms (noise: load 2.4) |

Wake-ups: the tick itself is one per period. The extra ones with seconds are
the display server's answers: `wl_buffer.release` on Wayland (~0.9 per
frame on sway, ~0.2 on KWin) and two reply round trips per frame on X11.
Interval mode: 2 per appearance plus 10 fade steps in and 10 out (25 ms
apart); with 2-3 appearances per 65 s the counts vary between runs. Paused and
hidden: none.

## What changed and why

1. **System tzdata instead of an embedded database** (chrono → jiff,
   RUSTSEC-2026-0543/-0555). jiff 1.1 is built with `std`, `tz-system` and
   `tzdb-zoneinfo` only, so nothing is bundled; it reads `$TZDIR` or
   `/usr/share/zoneinfo` at run time, caches zones and re-checks them every
   5 minutes, and `horalux_core::tz::reset()` (called when `/etc/localtime`
   changes) forgets them at once. chrono-tz's tables were relocated at start
   (`.data.rel.ro` 1.37 → 0.28 MB, `.rela.dyn` 1.24 → 0.40 MB): about
   -1.9 MB RSS in every process. Without any database a named zone shows UTC,
   the setting is kept and `config check` / `status` warn
   (`tests/tzdir_missing.rs`).
2. **Localised names kept** (`pure-rust-locales`, the glibc locale data
   chrono's `unstable-locales` used, through Horalux's own strftime in
   `format/strftime.rs`): it costs about 0.45 MB of relocated tables. Kept:
   the alternative (glibc `nl_langinfo`) only knows the locales installed on
   the machine, so `clock.locale = "de_DE"` would silently turn English on
   most systems.
3. **`malloc_trim(0)`** (glibc; `daemon/memory.rs`) after start-up (the font
   listing), after each new configuration is drawn, and when the clock
   hides; **`Renderer::trim()`** while hidden (interval, paused). Re-creating
   on show costs one "first" frame: 10-20 ms on this machine, once per
   appearance.
4. **Release profile**: fat LTO, one codegen unit, `strip = "symbols"`,
   opt-level 3, unwinding kept. Measured on the daemon (headless RSS / size):
   thin LTO + 4 units 10.8 MiB / 12.6 MB; fat + 1 unit 10.0 / 8.1;
   + opt-level "s" 9.7 / 6.5 but render time per tick ×1.7-2 (word grid
   2.4 ms, over the 2 ms budget); + `panic = "abort"` -0.7 MB on disk, but a
   panicking GUI worker thread would close the window (the GUI ignores worker
   panics today) and the daemon would die by SIGABRT. Full strip only shrinks
   the file (symbols are not mapped). **PIE stays on** (ASLR).
5. **X11 drags**: after a batch of events that only moved windows, the
   overlay stops polling the X socket for 100 ms (`MOVE_PAUSE`, calloop
   timer) and handles the backlog in one go. A window raised right after a
   move is put back under the clock at most 100 ms late (checked without a
   window manager: client raise during the pause, clock on top again after
   300 ms).

Not changed (looked at, no gain worth the risk): allocations per tick (one
frame `Vec` per tick, ~100 KB, freed at once); the renderer's base + canvas
pixmaps and the platform's copy are each one frame (~100 KB at scale 1).

## For packagers

* `RUSTFLAGS="-C link-arg=-Wl,-z,pack-relative-relocs"` (binutils ≥ 2.38,
  glibc ≥ 2.36) packs the relocation table: about 0.4 MB less to read at
  start-up (it was ~1 MB before chrono-tz went). Not the default because
  older glibc refuses such binaries.
* tzdata must be installed for named zones; `local` works without it.

## The GUI

On Xvfb with Mesa llvmpipe: RSS 125 MiB, PSS ~90-100 MiB, of which Mesa's
software renderer is 61 MiB (libLLVM 51, libgallium 10; mostly shared:
PSS 18), heap 33 MiB, the binary 12 MiB. Idle (nothing changes, 20 s): 0 CPU
ticks; the main thread sleeps until the preview's next minute (or second);
one helper thread from a dependency (`blocking-1`) wakes ~2 times a second
at no measurable CPU. No GPU here, so typical numbers on real
hardware were not measured.
