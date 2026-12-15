# Third-party material

Horalux is MIT-licensed. This file lists everything in the repository that
was written by someone else, or adapted from someone else's work, with its
licence. Rust crate dependencies are listed by `cargo deny list` and checked
in CI against the allow-list in `deny.toml`.

## Code

| What | Where | Source | Licence |
|---|---|---|---|
| Platform, IPC and service code patterns | `crates/horalux-platform`, `crates/horalux-core/src/ipc`, `crates/horalux/src` | [Sonolux](https://github.com/break-everything-dev/sonolux) (same owner) | MIT |

## Fonts

| What | Where | Source | Licence |
|---|---|---|---|
| Inter Medium, Latin subset (the renderer's last-resort font when fontconfig finds nothing); subset with fontTools, copied from Sonolux's bundled Inter | `crates/horalux-render/assets/fonts/Inter-Medium-Latin.otf` (licence text next to it) | [Inter](https://github.com/rsms/inter) by The Inter Project Authors | OFL-1.1 |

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
