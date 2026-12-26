# Command line

`horalux` is one small program with two jobs: it **is** the clock (the
background daemon, `horalux daemon`) and it **controls** the clock (every
other command). There is only ever one clock: commands and the settings window
talk to the running daemon over a private socket.

```text
horalux                      short status and hints
horalux --help               every command, with examples
horalux COMMAND --help       details of one command
```

Options for every command:

| Option | Meaning |
|---|---|
| `--json` | Machine-readable output (`status`, `get`, `style list`, `font list`, `config show`, `config keys`, `config check`, `doctor`, `autostart status`) |
| `-q`, `--quiet` | Print only errors |
| `--color auto\|always\|never` | Colours; `auto` honours [`NO_COLOR`](https://no-color.org) and whether the output is a terminal |

## Settings work with or without the clock running

Commands that change settings (`set`, `reset`, `style set`, `position`,
`time` ...) go **through the daemon** when it runs, so the clock changes at
once and the daemon saves the change. When it does not run they **edit the
config file** directly (keeping your comments; see
[Configuration](configuration.md)) and say so. Invalid values are refused
with an explanation, and nothing changes.

## The clock

`horalux start [--no-systemd]`
: Start the clock if it is not running and wait until it answers. When the
  systemd user unit is installed (`horalux autostart enable`) and a systemd
  user session runs, it is started through systemd; otherwise as a detached
  background process whose log is `~/.local/state/horalux/daemon.log`
  (Windows: `%LOCALAPPDATA%\horalux\daemon.log`).

`horalux stop`
: Stop the clock. If the last changes could not be saved (an unwritable
  config file), the clock still stops, and `stop` says so with exit status 1.

`horalux restart [--no-systemd]`
: Stop and start it (through systemd when systemd runs it).

`horalux status`
: Whether the clock runs, whether it is visible (and on which monitors), the
  mode, the next appearance in interval mode, the display backend, the config
  file, memory use and any warnings. During a `flash` of a hidden clock it
  says "visible for a flash, then paused again". Exit status 3 when the
  clock is not running (like `systemctl status`), so scripts can test it.
  If the clock runs but cannot be reached (its socket was deleted and could
  not be made again), `status` names its pid and exits with status 1;
  `stop` and `restart` still work then.

`horalux reload`
: Re-read the config file after editing it by hand (same as sending the
  daemon `SIGHUP`). A file with a syntax error is reported and the current
  settings stay.

`horalux daemon [--backend auto|layer-shell|x11|windows|none]`
: Run the clock in the foreground. This is what systemd and `start` run; you
  rarely need it yourself. `--backend none` (or `HORALUX_BACKEND=none`) shows
  nothing, for tests. If a daemon already runs, it says so and exits with
  status 0. Exit status 75 means the display went away (systemd restarts it);
  78 means a configuration problem a restart cannot fix: an unknown
  `--backend`, or an unsafe runtime directory or socket path. If the runtime
  directory or the socket is deleted while it runs, the daemon makes them
  again at once (or, if another daemon took over meanwhile, stops).

## Showing and hiding

`horalux hide`
: Hide the clock until `show`, including interval appearances. Not saved: a
  restart shows the clock again.

`horalux show`
: Show it again (starts the clock if it is not running). In interval mode it
  says when the clock appears next.

`horalux toggle`
: `hide` when shown, `show` when hidden. Bind it to a keyboard shortcut.

`horalux flash [DURATION]`
: Show the clock now for `DURATION` (default `behavior.duration`), in any
  mode and even when hidden. Bind it to a shortcut to glance at the time.

:::{tip}
In KDE Plasma: *System Settings → Keyboard → Shortcuts → Add New → Command
or Script*, command `horalux flash`. In GNOME: *Settings → Keyboard → View
and Customise Shortcuts → Custom Shortcuts*. In sway:
`bindsym $mod+t exec horalux flash`.
:::

## Changing settings

`horalux set KEY VALUE`
: Set any setting by its dotted key; `horalux config keys` lists them all.
  Values are read like TOML when they look like it (`true`, `1.5`,
  `[24, 48]`) and as text otherwise.

  ```text
  horalux set clock.seconds true
  horalux set appearance.scale 1.5
  horalux set position.offset '[32, 32]'
  horalux set clock.custom '%H:%M  %{beat}'
  horalux set appearance.override.text.size 64
  ```

  `set` is strict: a value the key does not take (also `nan`, or a wrong
  type or misspelt key under `appearance.override`) is refused with the
  reason. When the clock runs, the change shows at once; if the config file
  cannot be written, `set` says so (exit status 1), the change stays on
  screen, and `horalux status` warns until a later save works (the next
  change, or `horalux stop`, saves everything still pending).

`horalux set --try KEY VALUE` / `horalux save`
: Try a change without saving it: the clock shows it at once, but the file
  is not written. `horalux save` keeps what the clock shows; `horalux
  reload` goes back to the saved settings (so does a restart). `horalux
  status` says when unsaved changes are on screen. Needs the running clock;
  a plain `set` (or the settings window's **Apply**) saves as usual and
  replaces whatever was being tried.

`horalux get [KEY]`
: Print one setting, or all of them (`--json` for the whole configuration).

`horalux reset KEY` / `horalux reset --all`
: Back to the default: one key, a section such as `position`, or everything.

### Shortcuts

`horalux position [ANCHOR] [--offset X,Y] [--output NAME] [--layer above|desktop]`
: `ANCHOR` is one of `top-left`, `top`, `top-right`, `left`, `center`,
  `right`, `bottom-left`, `bottom`, `bottom-right`. The offset is in logical
  pixels, inwards from the anchored edges (a signed shift on centred axes).
  `--output` picks the monitor: `auto` (the default: the focused monitor on
  Wayland, the primary one on X11 and Windows), `all`, `primary`, a connector name such
  as `DP-1` (also one that is not connected right now), or an index counted
  from 0, as `horalux outputs` numbers them. `--layer above` (the default) keeps the clock
  on top of every window; `--layer desktop` puts it on the desktop, below
  every window, like a widget. Give any of them; the rest stay as they are
  (`horalux position --layer desktop`).

`horalux face digital|analog|binary|word`
: The kind of clock.

`horalux time 24h|12h|none [--seconds|--no-seconds]`
: The time format (`none` shows only the date).

`horalux date none|short|long|weekday|iso|PATTERN [--position below|above|before|after]`
: The date line: a preset or a strftime pattern such as `'%A %d %B'`.

`horalux mode always|interval [--every 5m] [--for 8s] [--fade 250ms]`
: Always on screen, or shown every `--every` (aligned to the clock: every
  5 minutes means :00, :05, :10 ...) for `--for`, fading in and out.

`horalux style list [FILTER]` / `style set ID` / `style show ID` / `style copy ID NEW_ID [--force]`
: The styles (built-in and yours, the current one marked; a filter keeps
  those whose id, name, description or tags contain it), choose one, print
  one's definition, or copy one into your styles folder as a starting point
  for your own: `horalux style copy glass mine` writes `mine.toml` there
  (making the folder if needed; `--force` replaces an existing file) and
  prints its path; edit it, then `horalux style set mine`. A running clock
  loads the copy at once; after editing, `horalux reload` loads the changes.

`horalux font list [FILTER]` / `font set FAMILY`
: Installed font families (plus the built-in `builtin:*` fonts), and use one
  instead of the style's font; `horalux font set ""` goes back to the style's.

### The config file

`horalux config path [--all]`
: Where the config file is. With `--all`, every place Horalux keeps files:
  the settings file, your styles folder, the state folder (the clock's log
  and the settings window's preferences), the runtime folder and the
  autostart files, with the real paths for your environment.

`horalux config tokens`
: Every token a custom pattern (`clock.custom`) can use, what it means and
  what it shows right now, and ready-made patterns to start from (the
  settings window's **All tokens** sheet).

`horalux config show [--defaults]`
: The settings in effect (or the defaults) as TOML.

`horalux config edit`
: Open the file in `$VISUAL` / `$EDITOR`, check it when the editor closes and
  apply it to the running clock.

`horalux config check`
: Report syntax errors (exit status 1), unknown keys, invalid values, a
  missing style and broken user styles.

`horalux config keys [--markdown]`
: Every setting with its values and meaning.

## Other commands

`horalux preview [--style ID] [--out FILE.png] [--scale 2]`
: Render the clock with the current settings into a PNG file, without
  showing it.

`horalux outputs`
: The monitors: name (for `--output`), size and position, scale, which is
  primary, and a description. Windows names monitors `DISPLAY1`, `DISPLAY2`
  and so on. From the running clock, or straight from the
  display server when it is not running.

`horalux autostart enable [--xdg] [--no-start] [--force]` / `disable` / `status`
: Start the clock with every login; see [Autostart](autostart.md). Refused
  for a program inside a build folder (`target/`) unless `--force`: install
  it first ([Installation](installation.md)).

`horalux doctor`
: Check the session (Wayland or X11, compositor, how the overlay is shown,
  compositing), whether KWin can blur the panel of glass styles, the daemon,
  the config file, whether the style's font is installed, and autostart
  (including whether systemd knows your display; on Windows, whether it is
  switched off in the startup apps), with a hint for every
  problem. Exit status 1 if something is broken.

`horalux gui`
: Open the settings window (`horalux-gui`), starting the clock first.

`horalux completions bash|zsh|fish|elvish|powershell`
: Print a completion script, for example
  `horalux completions bash > ~/.local/share/bash-completion/completions/horalux`.
  For PowerShell, add `horalux completions powershell | Out-String | Invoke-Expression`
  to your profile (`notepad $PROFILE`).

`horalux man [--out DIR]`
: Print the man page, or write one page per command into `DIR`.

## Environment

| Variable | Effect |
|---|---|
| `HORALUX_CONFIG` | Use this config file instead of `~/.config/horalux/config.toml` (Windows: `%APPDATA%\horalux\config.toml`) |
| `HORALUX_RUNTIME_DIR` | Directory for the socket and the lock (default `$XDG_RUNTIME_DIR/horalux`; Windows: `%LOCALAPPDATA%\horalux\run`) |
| `HORALUX_SOCKET` | Socket path (default `<runtime dir>/horalux.sock`) |
| `HORALUX_BACKEND` | Backend for `horalux daemon`: `auto`, `layer-shell`, `x11`, `windows`, `none` |
| `HORALUX_LOG` | Log filter, such as `debug` or `horalux=debug` |
| `HORALUX_NO_SYSTEMD` | When set, `start` and `autostart` never use systemd |
| `NO_COLOR` | No colours in the output |

## Exit statuses

| Status | Meaning |
|---|---|
| 0 | Success (for `daemon`: stopped normally, or another daemon already runs) |
| 1 | Failure (the message says why) |
| 2 | Wrong command-line usage |
| 3 | `status`: the clock is not running |
| 75 | `daemon`: no display, or the display went away (temporary) |
| 78 | `daemon`: unknown backend, unsafe runtime directory or socket path |
