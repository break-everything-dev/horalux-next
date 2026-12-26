# Horalux

*Horalux, from Latin* hora *"hour" +* lux *"light": time made light.*

Horalux is a modern on-screen clock for Linux and Windows: always on top, always
click-through, on X11 and Wayland (KDE Plasma first, then GNOME, sway,
Hyprland and the common X11 window managers) and on Windows 10 and 11. Keep it on screen, or let it
flash the time every few minutes. It is MIT-licensed, and a clean-room
successor to the classic X11 `osd_clock`.

## What is in this manual

| If you want to... | Read |
|---|---|
| Install it | {doc}`installation` |
| Click around instead of typing | {doc}`gui` |
| Control everything from a terminal or a keyboard shortcut | {doc}`cli` |
| Start the clock with every login | {doc}`autostart` |
| Change a setting | {doc}`configuration` |
| Write your own time pattern | {doc}`formats` |
| Browse every style | {doc}`styles` |
| Design your own style | {doc}`custom-styles` |
| See what was tested, on which desktops | {doc}`compatibility` |

```{toctree}
:maxdepth: 2
:caption: Using Horalux
:hidden:

installation
gui
cli
autostart
styles
```

```{toctree}
:maxdepth: 2
:caption: Reference
:hidden:

configuration
formats
custom-styles
compatibility
performance
```

```{toctree}
:maxdepth: 1
:caption: Developers
:hidden:

dev/ARCHITECTURE
dev/platform
dev/performance
dev/qa-report
dev/code-review
```
