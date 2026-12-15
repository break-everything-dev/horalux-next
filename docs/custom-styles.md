# Custom styles

A **style** decides how the clock looks: font, colours, outline, shadows,
glow, the background panel, and the colours and shapes of the analog, binary
and word faces. Horalux ships 26 built-in styles; pick one with

```console
$ horalux set appearance.style nord
```

and list them with `horalux style list`. You can tweak any style without
copying it (see [Overrides](#overrides)) or write your own.

## Where style files live

A style is one TOML file. Your own styles go in
`$XDG_DATA_HOME/horalux/styles/<id>.toml` (normally
`~/.local/share/horalux/styles/`). The file name without `.toml` is the
style's **id**, the value of `appearance.style`. A user style with the same id
as a built-in replaces it. A broken file is reported (by `horalux config check`
and in the daemon's log) and skipped; the clock keeps running.

Every key is optional: a style only states what differs from the defaults
below. Sizes are logical pixels at `appearance.scale = 1`; Horalux scales
everything for `appearance.scale` and for HiDPI outputs.

## A complete example

```toml
# ~/.local/share/horalux/styles/harbour.toml
name = "Harbour"
description = "Sea blue on a dark slate card"
tags = ["dark", "panel"]

[font]
family = "Inter,Noto Sans,sans-serif"   # first installed family wins
weight = 600

[text]
size = 40
fill = { linear = ["#7fdbff", "#39a0ed"], angle = 90 }

[secondary]                 # the date (and any line after the first)
scale = 0.4
fill = "#cfe8ff"
opacity = 0.9

[[shadow]]
offset = [0, 1]
blur = 3
color = "#00000066"

[panel]
fill = "#16202ae6"
radius = 14
padding = [18, 10]
border = { width = 1, color = "#ffffff22" }
blur_behind = true           # KDE Plasma blurs what is behind the panel

[[panel.shadow]]
offset = [0, 6]
blur = 20
color = "#00000055"

[analog]
second_hand = "#ff6b5b"

[binary]
off = "#7fdbff24"
shape = "rounded"
```

## Colours and paints

Colours are `"#rgb"`, `"#rgba"`, `"#rrggbb"`, `"#rrggbbaa"` (alpha last,
`00` transparent, `ff` opaque) or `"transparent"`.

Wherever a key says *paint*, a gradient works too:

```toml
fill = "#ffffff"                                             # a colour
fill = { linear = ["#ffd36e", "#ff7a59", "#ff3d7f"], angle = 135 }
fill = { radial = ["#2a160c", "#120a06"] }                   # centre first
```

Stops are evenly spaced. `angle` is in degrees like CSS: `0` runs bottom to
top, `90` left to right, `180` (the default) top to bottom. A gradient spans
the box of what it fills: the whole text block, the panel, the dial, the dot
grid.

## Fonts

```toml
[font]
family = "Inter"        # any installed family
weight = 500            # 100 (thin) to 900 (black)
italic = false
features = ["ss01"]     # OpenType features, HarfBuzz syntax ("-liga", "cv11=2")
```

* **Family** is resolved by fontconfig, so generic names (`sans-serif`,
  `serif`, `monospace`, `system-ui`), your fontconfig aliases and every
  installed family work. It may also be a fontconfig pattern: a **list of
  families**, tried in order (`"Inter,Noto Sans,sans-serif"`), and properties
  such as `"Roboto Condensed:width=75"`. Built-in styles use lists ending in a
  generic family so they look right everywhere.
* Variable fonts get the exact weight; static families get the nearest face,
  and fontconfig's synthetic bold and italic when the face is missing.
* Characters the font lacks (a month name in another script, a symbol) are
  drawn with a fallback font chosen by fontconfig.
* Digits always have one width (tabular figures are requested, and enforced
  when the font has none), so the clock never jiggles.
* `appearance.font` in the configuration replaces the family of any style.

### Built-in display fonts

Two procedural fonts need no font file at all:

| Family | Look | Characters |
|---|---|---|
| `builtin:segment` (also `builtin:lcd`) | Slanted seven-segment LCD | digits, `: . , · - _ = °`, space, and the letters a seven-segment display can suggest (`A b C c d E F G H h I J L n o P q r S t U u Y`, plus `M` and `W`) |
| `builtin:dotmatrix` (also `builtin:vfd`, `builtin:led`) | 5 × 7 LED / VFD matrix with round dots | printable ASCII, `° · ’ –`, accented lowercase letters |

Other characters fall back to a normal sans-serif font. `font.weight` sets the
segment thickness or dot size. With `text.ghost` set, the unlit segments or
dots are drawn too, like a real display:

```toml
[font]
family = "builtin:segment"

[text]
fill = "#1d2618"
ghost = "#1d26181a"     # unlit segments, faint
```

## Reference

Defaults are given for each key; "from the text" means derived from
`text.fill` (its first colour for gradients).

### Metadata

| Key | Default | Meaning |
|---|---|---|
| `name` | the id | Display name |
| `description` | `""` | One line for pickers |
| `tags` | `[]` | Filters: `modern`, `classic`, `retro`, `dark`, `light`, `panel`, `no-panel`, `glow`, `palette` ... |
| `credits` | `""` | Attribution for a palette or design you based it on |

### `[font]`

| Key | Default | Meaning |
|---|---|---|
| `family` | `"sans-serif"` | Family, fontconfig pattern or `builtin:` font |
| `weight` | `500` | 100 to 900 |
| `italic` | `false` | Italic or oblique |
| `features` | `[]` | Extra OpenType features (`tnum` is always on) |

### `[text]`: the main line

| Key | Default | Meaning |
|---|---|---|
| `size` | `40` | Font size (em), px |
| `fill` | `"#ffffff"` | Paint of the text |
| `letter_spacing` | `0` | Extra space between letters, in em (`0.1` = a tenth of the size) |
| `line_spacing` | `1.15` | Spacing between lines (larger is looser) |
| `transform` | `"none"` | `"none"`, `"upper"`, `"lower"` |
| `align` | `"auto"` | `"auto"` (follows `position.anchor`: left anchors align left, right anchors right, others centre), `"start"`, `"center"`, `"end"` |
| `ghost` | none | Unlit segments/dots of the built-in display fonts |

### `[secondary]`: the date and later lines

| Key | Default | Meaning |
|---|---|---|
| `scale` | `0.42` | Size relative to `text.size` |
| `fill` | `text.fill` | Paint |
| `weight` | `font.weight` | Weight |
| `letter_spacing` | `text.letter_spacing` | In em |
| `transform` | `text.transform` | Case |
| `opacity` | `0.85` | Opacity multiplier |

### `[outline]`

Present only if the table is: a contour around glyphs and shapes.

| Key | Default | Meaning |
|---|---|---|
| `width` | `1` | Visible width outside the glyph, px (thinner on smaller text) |
| `color` | `"#000000c8"` | Colour |

With a transparent `text.fill` the outline alone draws hollow letters.

### `[[shadow]]`: drop shadows

Any number, drawn back to front (a single `[shadow]` table works too).

| Key | Default | Meaning |
|---|---|---|
| `offset` | `[0, 2]` | `[x, y]` px, positive is right and down |
| `blur` | `4` | Blur radius px (like CSS: `0` is a hard shadow, the classic OSD look) |
| `color` | `"#000000a0"` | Colour |

Shadows and glow apply to everything the face draws in the text's role:
digits and dates, dial ticks, numerals and hands, lit binary dots, lit words.

### `[glow]`

| Key | Default | Meaning |
|---|---|---|
| `radius` | `10` | How far the glow reaches, px |
| `color` | `"#ffffffa0"` | Colour |
| `strength` | `1` | Intensity (2 is strong; useful for halos) |

### `[panel]`: the background

Present only if the table is.

| Key | Default | Meaning |
|---|---|---|
| `fill` | `"#14141cc8"` | Paint |
| `radius` | `12` | Corner radius px; a large value (`999`) gives a pill, or a circle around a dial |
| `padding` | `[16, 8]` | `[horizontal, vertical]` px around the content |
| `border` | none | `{ width = 1, color = "#ffffff26" }`, drawn inside the edge |
| `shadow` | none | Shadows of the panel itself (`[[panel.shadow]]`, same keys as above); hidden under the panel |
| `blur_behind` | `false` | Ask the compositor to blur what is behind the panel (KDE Plasma; ignored elsewhere) |

### `[analog]`

Line widths here are for the default 140 px dial and scale with
`clock.analog.size`.

| Key | Default | Meaning |
|---|---|---|
| `dial` | none (transparent) | Paint of the dial disc |
| `rim` | none | `{ width = 2, color = "#ffffff" }` around the dial |
| `ticks` | from the text | Tick colour (minute ticks are fainter) |
| `numerals` | from the text | Numeral colour (font from `[font]`) |
| `hour_hand` | from the text | Colour |
| `minute_hand` | `hour_hand` | Colour |
| `second_hand` | from the text | Colour; an accent looks best |
| `hands` | `"rounded"` | `"rounded"`, `"line"` (thin), `"tapered"` |

### `[binary]`

| Key | Default | Meaning |
|---|---|---|
| `on` | `text.fill` (gradients span the grid) | Lit dots |
| `off` | `on` at 20 % alpha | Unlit dots |
| `shape` | `"circle"` | `"circle"`, `"square"`, `"rounded"`, `"diamond"` |
| `gap` | `0.35` | Space between dots relative to the dot size |

### `[word]`

| Key | Default | Meaning |
|---|---|---|
| `dim` | the text colour at 16 % alpha | Unlit letters of the word grid |

## Overrides

`[appearance.override]` in `config.toml` is merged over the chosen style, so
you can adjust one key without writing a style:

```toml
[appearance]
style = "glass"

[appearance.override]
text.size = 56
secondary.fill = "#ffd36e"
panel.radius = 999
analog.hands = "tapered"
```

From the command line:

```console
$ horalux set appearance.override.text.size 56
$ horalux set appearance.color "#ffd36e"     # shortcut for text.fill
$ horalux set appearance.font "JetBrains Mono"
```

An override that does not fit the schema is ignored with a warning.

## Designing for every wallpaper

The clock floats over whatever is on screen, so a style must stay legible on
light and dark wallpapers:

* **With a panel**, choose a panel fill with enough alpha (`e0` to `f5` for
  dark panels) and the text colour contrasting with it.
* **Without a panel**, give light text a dark shadow (a tight one such as
  `blur = 2` plus a wide soft one) or an `[outline]`; give dark text a light
  `[glow]` (`strength = 2`) as a halo. See the built-in `minimal`, `outline`
  and `ink`.
* Check every face: the analog face uses the text colour for ticks and hands,
  the binary face for dots, the word face for lit letters; set `[analog]`,
  `[binary]` and `[word]` colours where the defaults are not what you want.
* `horalux preview --style <id> --out clock.png` renders a PNG of the clock
  with your settings. From a source checkout, the contact sheet
  (`cargo run --release -p horalux-render --example contact_sheet -- <id>`)
  renders a style on every face over dark, light and busy backgrounds into
  `out/`.

## Built-in styles

| Id | Name | Description | Tags |
|---|---|---|---|
| `glass` | Glass | Frosted dark glass with crisp white type; the default | modern, dark, panel, default |
| `minimal` | Minimal | Light white type on nothing but a soft shadow | modern, no-panel, light-weight |
| `pill` | Pill | A compact dark capsule, like a notification badge | modern, dark, panel, compact |
| `breeze` | Breeze | KDE Breeze colours: charcoal panel, Noto Sans, blue accent | modern, dark, panel, kde |
| `paper` | Paper | Dark ink on a light card with a soft shadow | modern, light, panel |
| `material` | Tonal | A soft Material-style tonal card with rounded corners | modern, light, panel |
| `neon` | Neon | Electric cyan tubes with a magenta accent | modern, glow, dark, panel |
| `gradient` | Sunset | Bold type filled with a warm sunset gradient | modern, gradient, no-panel |
| `outline` | Outline | White letters with a strong dark contour; legible on anything | modern, no-panel, high-contrast |
| `poster` | Poster | Heavy condensed type with a bold offset shadow | modern, bold, no-panel |
| `hairline` | Hairline | Large, ultra-thin numerals for an airy look | modern, light-weight, no-panel, elegant |
| `ink` | Ink | Dark type with a soft white halo, for light wallpapers | modern, no-panel, light |
| `mono` | Mono | A crisp monospace readout on a black bar | modern, monospace, dark, panel |
| `classic` | Classic OSD | The original xosd look: bright green, a hard 2 px shadow, no panel | classic, retro, no-panel |
| `terminal` | Terminal | Phosphor green monospace on a black console | classic, retro, monospace, dark, panel |
| `lcd` | LCD | A seven-segment liquid crystal display with ghost segments | classic, retro, segment, light, panel |
| `vfd` | VFD | A glowing vacuum fluorescent dot-matrix display | classic, retro, dot-matrix, glow, dark, panel |
| `nixie` | Nixie | Warm orange filaments glowing in a dark tube | classic, retro, glow, dark, panel |
| `amber` | Amber CRT | Amber monospace with a phosphor bloom, like an old terminal | classic, retro, monospace, glow, dark, panel |
| `catppuccin` | Catppuccin Mocha | Soothing pastel on Catppuccin Mocha's base | palette, dark, panel, pastel |
| `nord` | Nord | Arctic frost blue on Nord's polar night | palette, dark, panel |
| `dracula` | Dracula | Dracula's purple and pink on its dark background | palette, dark, panel |
| `gruvbox` | Gruvbox | Gruvbox's retro warm yellow on dark brown, in monospace | palette, dark, panel, monospace, retro |
| `tokyo-night` | Tokyo Night | Neon-lit blues of Tokyo Night | palette, dark, panel |
| `rose-pine` | Rosé Pine | Rosé Pine's muted rose and iris on a deep base | palette, dark, panel, pastel |
| `solarized` | Solarized Light | Solarized's calm base tones on a cream card | palette, light, panel |

The palettes of the theme-based styles are used with thanks; see
`THIRD_PARTY.md`. Only colours were taken, never theme code or assets.
