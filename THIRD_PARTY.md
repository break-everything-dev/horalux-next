# Third-party material

Horalux is MIT-licensed. This file lists everything in the repository that
was written by someone else, or adapted from someone else's work, with its
licence. Rust crate dependencies are listed by `cargo deny list` and checked
in CI against the allow-list in `deny.toml`.

## Code

| What | Where | Source | Licence |
|---|---|---|---|
| Platform, IPC and service code patterns | `crates/horalux-platform`, `crates/horalux-core/src/ipc`, `crates/horalux/src` | [Sonolux](https://github.com/break-everything-dev/sonolux) (same owner) | MIT |
| Platform layer: session detection, X11 connection retry, RandR/`Xft.dpi` helpers, Wayland output conversion, the desktop-layer window kind per X11 window manager (`x11/policy.rs`) | `crates/horalux-platform/src/{env.rs,x11/,wayland/outputs.rs}` (modules say "adapted from Sonolux") | [Sonolux](https://github.com/break-everything-dev/sonolux) `sonolux-platform` (same owner) | MIT |
| Click-through test clients, virtual pointer, Mutter RemoteDesktop input helper, the compositor verification method (KWin nested in Xvfb, headless sway/Mutter) | `crates/horalux-platform/examples/{x11_click_logger,wl_click_logger,wl_virtual_pointer}.rs`, `scripts/platform/mutter_rd.py`, `scripts/verify-*.sh` | [Sonolux](https://github.com/break-everything-dev/sonolux) `sonolux-platform` (same owner) | MIT |
| Settings window: IPC worker threads, widget kit, painting helpers, theme detection, mock daemon | `crates/horalux-gui` (modules say "adapted from Sonolux") | [Sonolux](https://github.com/break-everything-dev/sonolux) `sonolux-gui` (same owner) | MIT |

## Fonts

| What | Where | Source | Licence |
|---|---|---|---|
| Inter Medium, Latin subset (the renderer's last-resort font when fontconfig finds nothing); subset with fontTools, copied from Sonolux's bundled Inter | `crates/horalux-render/assets/fonts/Inter-Medium-Latin.otf` (licence text next to it) | [Inter](https://github.com/rsms/inter) by The Inter Project Authors | OFL-1.1 |
| DM Sans, the settings window's UI font: static instances (450 at 14 pt, 600 at 14 pt, 700 at 28 pt optical size) made from the variable font with fontTools, subset to Latin, punctuation and arrows | `crates/horalux-gui/assets/fonts/DMSans-*.ttf` (licence text in `OFL.txt` next to them) | [DM Sans](https://github.com/googlefonts/dm-fonts) by The DM Sans Project Authors | OFL-1.1 |
| DM Mono Regular, the settings window's monospace font (patterns, TOML), subset to Latin, punctuation and arrows with fontTools | `crates/horalux-gui/assets/fonts/DMMono-Regular.ttf` (licence text in `OFL.txt` next to it) | [DM Mono](https://github.com/googlefonts/dm-mono) by The DM Mono Project Authors | OFL-1.1 |

The 5 × 7 dot-matrix and seven-segment fonts (`builtin:dotmatrix`,
`builtin:segment`) and the word-clock letter grid are Horalux's own designs.

## Colour palettes (colours only; no theme code or assets)

| Built-in style | Palette | Licence |
|---|---|---|
| `catppuccin` | [Catppuccin](https://catppuccin.com) Mocha | MIT |
| `nord` | [Nord](https://www.nordtheme.com) by Arctic Ice Studio | MIT |
| `dracula` | [Dracula](https://draculatheme.com) | MIT |
| `gruvbox` | [Gruvbox](https://github.com/morhetz/gruvbox) by Pavel Pertsev | MIT |
| `tokyo-night` | [Tokyo Night](https://github.com/enkia/tokyo-night-vscode-theme) by enkia | MIT |
| `rose-pine` | [Rosé Pine](https://rosepinetheme.com) | MIT |
| `solarized` | [Solarized](https://ethanschoonover.com/solarized) by Ethan Schoonover | MIT |
| `breeze` | A few colour values of KDE's Breeze colour scheme (inspiration) | n/a |
| `material` | Material Design 3 baseline tonal colours (inspiration) | n/a |

## Inspiration only (no code used)

* `osd_clock` by Jon Beckham (2001, GPL-2.0) and libxosd: the idea of a
  minimal on-screen clock with a strftime format, a shadow, top/bottom
  placement and "n times per hour" display. Horalux is a clean-room rewrite.
