# What Horalux costs

Horalux runs all day, so it is built to cost next to nothing. The daemon
(`horalux daemon`, the process that draws the clock) has one thread, no GPU
code and no polling: it sleeps until the picture next changes.

## In numbers

Measured on the release build with the default settings (style `glass`,
digital face, 24-hour time) over 65 seconds per mode; KDE Plasma, sway and
X11 (Openbox with picom) were run in virtual displays. RSS is what `top`
shows as RES; PSS shares libraries fairly between the processes that use
them.

| | Memory (RSS) | CPU | Wake-ups |
|---|---|---|---|
| Clock shown, no seconds | 10–11 MB (PSS 8–8.5 MB) | 0.00 % | 1 a minute |
| Seconds shown | 10.5–11.5 MB | 0.07 % | 1 a second (2–3 on X11) |
| Hidden between interval appearances | 8.5–10 MB | 0.00 % | none until the next appearance |
| Paused (`horalux hide`) | 9.5–10 MB | 0.00 % | none at all |

* **Start-up** briefly needs about 14 MB (the installed fonts are listed
  once to check the font you chose); the extra is given back right away.
* **Drawing a frame** takes 0.3 ms for the default style (0.6 ms with the
  date and seconds, about 1.3 ms for the largest faces), once a minute or once
  a second.
* **Interval mode** wakes up about 20 times per appearance for the default
  250 ms fade (one step every 25 ms in and out), and twice with `fade = "0s"`.
* **On X11**, dragging a window across the screen wakes the clock about ten
  times a second while the drag lasts (it checks whether the window ended up
  above it); an idle desktop costs nothing.
* **On Windows** the clock takes about 16 MB of working set, of which 4 MB are
  its own and the rest is shared with other programs. Hidden, it used no
  processor time at all during the test.
* The binaries are 8.2 MB (`horalux`) and 17 MB (`horalux-gui`).

## Settings that cost more

* **Seconds** (`clock.seconds`, a second hand, `%S`, `%{beat}` ...): one
  wake-up and one frame per second instead of per minute. Still well under
  0.1 % of one CPU core.
* **Big clocks** (`appearance.scale`): memory grows with the picture. A
  clock at scale 8 needs about 30 MB while it is shown; going back to a
  smaller scale returns the memory.
* **Glow and blurred shadows** (styles such as `neon`) take about twice as
  long to draw per frame as flat styles; a blurred background (`glass` on KDE)
  is drawn by the compositor, not by Horalux.
* **Fades** in interval mode cost about 20 short wake-ups per appearance.
* **`output = "all"`** draws one clock per monitor (one frame per distinct
  monitor scale).

Nothing else changes the cost: colours, fonts, faces and formats are all
about the same.

## The GPU

The clock never uses the GPU. The daemon draws every frame on the CPU into
shared memory (about 0.1 to 1.3 ms per frame) and hands it to your display
server, which composites it the way it composites every other window: on the
GPU if it has one, in software if not. So the clock works the same with a GPU,
without one, and when one comes or goes while it runs. The only GPU-dependent
extra is KDE's blur behind glass styles, which KWin provides only while its
Blur effect (and therefore OpenGL compositing) runs; Horalux follows it
live, and without it the glass panel is simply drawn without the blur.

The settings window uses OpenGL; see the "Graphics" section of {doc}`gui`
for running it without the GPU.

## The settings window

`horalux-gui` is an ordinary windowed application (egui on OpenGL): it uses
memory only while it is open, and does nothing when nothing changes (its
preview redraws once a minute, or once a second with seconds shown). Its
memory depends mostly on your graphics driver: in a virtual display with
software OpenGL it used 125 MB, half of it the software renderer (Mesa's
llvmpipe, shared with other OpenGL programs). Close it when you are done;
the clock does not need it.

## Measure it yourself

```sh
pid=$(pgrep -f 'horalux daemon')
grep -E 'VmRSS|voluntary_ctxt' /proc/$pid/status    # memory, wake-ups so far
grep -E '^(Rss|Pss|Private_Dirty)' /proc/$pid/smaps_rollup
horalux status                                       # also shows the memory
```

Read `voluntary_ctxt_switches` twice, a minute apart: the difference is the
number of wake-ups (about 1 without seconds). `top -p $pid` shows the CPU.

The repository has a script that runs each mode in a private environment and
prints a table (`scripts/perf.sh none|x11|sway|kwin [seconds]`); see
[the measurements](dev/performance.md) for the method and the history.
