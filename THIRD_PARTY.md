# Third-party material

Horalux is MIT-licensed. This file lists everything in the repository that
was written by someone else, or adapted from someone else's work, with its
licence. Rust crate dependencies are listed by `cargo deny list` and checked
in CI against the allow-list in `deny.toml`.

## Code

| What | Where | Source | Licence |
|---|---|---|---|
| Platform, IPC and service code patterns | `crates/horalux-platform`, `crates/horalux-core/src/ipc`, `crates/horalux/src` | [Sonolux](https://github.com/break-everything-dev/sonolux) (same owner) | MIT |

## Inspiration only (no code used)

* `osd_clock` by Jon Beckham (2001, GPL-2.0) and libxosd: the idea of a
  minimal on-screen clock with a strftime format, a shadow, top/bottom
  placement and "n times per hour" display. Horalux is a clean-room rewrite.
