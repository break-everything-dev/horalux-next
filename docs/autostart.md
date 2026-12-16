# Autostart

```text
horalux autostart enable     start the clock now and with every login
horalux autostart status     how it is started
horalux autostart disable    stop starting it at login
```

Install Horalux first ([Installation](installation.md)): autostart
remembers where the program is, so `enable` refuses a copy inside a build
folder.

`enable` picks the best way your session offers and installs exactly one of
them (with two, two daemons would race at every login; the second would
notice the first and quit, but it is pointless work):

1. **A systemd user unit** (`~/.config/systemd/user/horalux.service`) when a
   systemd user session runs, which is the case on practically every current
   distribution. It is bound to `graphical-session.target`: it starts once
   the desktop is up, stops when you log out, and systemd restarts it if the
   display goes away (for example when the compositor restarts). Logs:
   `journalctl --user -u horalux`.
2. **An XDG autostart entry** (`~/.config/autostart/horalux.desktop`)
   otherwise, or with `horalux autostart enable --xdg`. Every desktop that
   follows the XDG autostart specification runs it at login (Xfce, LXQt,
   MATE, and Openbox or i3 with an autostart helper such as `dex`).

`horalux autostart enable --no-start` installs without starting the clock
now. The files point at the absolute path of the `horalux` you ran; run
`enable` again after moving the program.

## The display must be known to systemd

The daemon needs to know which display to draw on: `WAYLAND_DISPLAY` on
Wayland, `DISPLAY` on X11. A systemd service does not inherit your
terminal's environment; it gets the user manager's. The unit only starts
when one of those variables is there (`ConditionEnvironment=`), so a missing
variable shows as a skipped unit rather than an error loop.

* **KDE Plasma** (5.25 and later) and **GNOME** start their sessions through
  systemd and import these variables themselves: nothing to do.
* **sway, Hyprland, river, niri, labwc ...**: import them once per login from
  the compositor's startup, then start the target. For sway:

  ```text
  exec systemctl --user import-environment WAYLAND_DISPLAY DISPLAY XDG_CURRENT_DESKTOP
  exec systemctl --user start graphical-session.target
  ```

  (Many distributions ship a `sway-session.target` or similar that does
  this; `uwsm` does it for any compositor.)
* **X11 window managers** started with `startx` or a display manager: add
  `systemctl --user import-environment DISPLAY XAUTHORITY` to `~/.xinitrc` or
  `~/.xprofile`, or use the XDG entry (`horalux autostart enable --xdg`).

`horalux autostart status` and `horalux doctor` warn when the user manager has
no display variable, and print the command to fix it.

## Under the hood

The unit (shipped as `dist/horalux.service`; packagers can install it to
`/usr/lib/systemd/user/` with the binary path filled in):

```ini
[Unit]
Description=Horalux on-screen clock
PartOf=graphical-session.target
After=graphical-session.target
ConditionEnvironment=|WAYLAND_DISPLAY
ConditionEnvironment=|DISPLAY
StartLimitIntervalSec=120
StartLimitBurst=5

[Service]
Type=exec
ExecStart=/usr/bin/horalux daemon
ExecReload=/usr/bin/horalux reload
Restart=on-failure
RestartSec=3
RestartPreventExitStatus=78
Slice=app-graphical.slice
NoNewPrivileges=yes
LockPersonality=yes
RestrictRealtime=yes
RestrictSUIDSGID=yes
RestrictNamespaces=yes
MemoryDenyWriteExecute=yes
SystemCallArchitectures=native
UMask=0077

[Install]
WantedBy=graphical-session.target
```

* `Restart=on-failure` restarts the daemon when it exits with status 75
  (display lost) or crashes; five failed starts within two minutes stop the
  retries. Status 78 (a configuration problem such as an unknown backend or
  an unsafe runtime directory, see `horalux doctor`) is not retried: a
  restart cannot fix it.
* The sandboxing options need no user namespaces, so they work in every
  user manager. Options that do need them (`ProtectSystem=`, `ProtectHome=`,
  `PrivateTmp=`) are left out: where a distribution turns user namespaces
  off, the clock would not start at all, and `PrivateTmp=` would hide the
  X11 socket. The unit file says why for each option it leaves out.
* `systemctl --user reload horalux` re-reads the config file, like
  `horalux reload`.
* `horalux start`, `stop` and `restart` use systemd when the unit is
  installed, so systemd always knows the clock's state.

## Only one clock

However the daemon is started (systemd, the XDG entry, `horalux start`, the
settings window), only one runs per user session: each daemon first takes a
lock in `$XDG_RUNTIME_DIR/horalux/`; a second one says
`already running (pid N)` and exits successfully.

## Removing it

`horalux autostart disable` removes the unit (after disabling it) and the
XDG entry. The running clock keeps running until `horalux stop` or logout.
