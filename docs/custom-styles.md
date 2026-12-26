# Custom styles

A **style** decides how the clock looks: font, colours, outline, shadows,
glow, the background panel, and the colours and shapes of the analog, binary
and word faces. Horalux ships 33 built-in styles (see the {doc}`styles`); pick one with

```console
$ horalux set appearance.style nord
```

and list them with `horalux style list`. You can tweak any style without
copying it (see [Overrides](#overrides)) or write your own.

## Where style files live

A style is one TOML file. Your own styles go in
`$XDG_DATA_HOME/horalux/styles/<id>.toml` (normally
`~/.local/share/horalux/styles/`; on Windows `%APPDATA%\horalux\styles\`). The file name without `.toml` is the
style's **id**, the value of `appearance.style`. A user style with the same id
as a built-in replaces it. A broken file is reported (by `horalux config check`
and in the daemon's log) and skipped; the clock keeps running.

The quickest start is a copy of a style you like:

```console
$ horalux style copy glass mine
Wrote ~/.local/share/horalux/styles/mine.toml
```

That creates the styles folder if it does not exist yet. Edit the file, run
`horalux reload` (or press **Reload** in the settings window), and choose it
with `horalux style set mine`.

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

### The desktop's accent colour

Any colour may be `"accent"`: the accent colour of your desktop. Add an
opacity in percent after a slash: `"accent/60"` (`"accent/0.6"` works too).

```toml
[text]
fill = "#ffffff"
[secondary]
fill = "accent"
[panel]
border = { width = 1, color = "accent/50" }
[analog]
second_hand = "accent"
```

Horalux reads KDE Plasma's accent (`~/.config/kdeglobals`: `[General]
AccentColor`, else the selection colour), then GNOME's (`gsettings get
org.gnome.desktop.interface accent-color`; GNOME is asked first on a GNOME
session), or the accent colour chosen in Windows' settings; without any of them it uses Breeze blue `#3daee9`. When you change the
accent, the clock follows.

### Gradients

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
* On Windows, DirectWrite finds the fonts instead of fontconfig. Lists and
  generic names work the same; fontconfig properties (`:width=75`) are ignored.
* Characters the font lacks (a month name in another script, a symbol) are
  drawn with a fallback font chosen by fontconfig.
* Digits always have one width (tabular figures are requested, and enforced
  when the font has none), so the clock never jiggles.
* `appearance.font` in the configuration replaces the family of any style
  (main and secondary lines alike).

### Built-in display fonts

Two procedural fonts need no font file at all:

| Family | Look | Characters |
|---|---|---|
| `builtin:segment` (also `builtin:lcd`) | Slanted seven-segment LCD | digits, `: . , · - _ = °`, space, and the letters a seven-segment display can suggest (`A b C c d E F G H h I J L n o P q r S t U u Y`, plus `M` and `W`) |
| `builtin:dotmatrix` (also `builtin:vfd`, `builtin:led`) | 5 × 7 LED / VFD matrix with round dots | printable ASCII, `° · ’ –`, accented lowercase letters |

Seven-segment displays cannot draw a legible M, so `builtin:segment` writes
AM and PM the way digital alarm clocks do: `9:41 P`. Nor can they spell
words: text that is mostly letters (the word face, roman numerals, the
binary face's labels) uses the style's `secondary.family` instead, or
sans-serif when that is `builtin:segment` too. Times and dates keep the
segments. Other characters fall
back to a normal sans-serif font. `font.weight` sets the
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
| `align` | `"auto"` | How lines line up: `"auto"` (follows `position.anchor`: left anchors align left, right anchors right, others centre), `"start"`, `"center"`, `"end"`. Without a panel the text also hugs that edge; in a panel the block of lines is centred, so the padding stays even when today's text is narrower than the widest of the day |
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
| `family` | `font.family` | Another font for the date, such as `"serif"` or `"builtin:dotmatrix"` |
| `italic` | `font.italic` | Italic date |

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
Faint dial ticks get them at full strength. *Unlit* elements (unlit binary
dots and word-grid letters, ghost segments) are flat unless `dim_effects`
is set:

| Key (top level) | Default | Meaning |
|---|---|---|
| `dim_effects` | `0` | Strength (0 to 1) of the outline, shadows and glow on unlit elements; `0.3` gives them a faint halo on busy wallpapers |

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
| `radius` | `12` | Corner radius px. It never grows so large that a corner would cut into the content (at most `padding_x + padding_y + √(2·padding_x·padding_y)`), so `999` means "as round as possible": a pill around text, a circle around a dial alone |
| `padding` | `[16, 8]` | `[horizontal, vertical]` px around the content |
| `border` | none | `{ width = 1, color = "#ffffff26" }`, drawn inside the edge |
| `shadow` | none | Shadows of the panel itself (`[[panel.shadow]]`, same keys as above); hidden under the panel |
| `blur_behind` | `false` | Ask the compositor to blur what is behind the panel (KDE Plasma; ignored elsewhere) |

### `[tiles]`: split-flap cards

Present only if the table is: a card behind each group of letters and
digits of the main line (`21`, `05`, `PM`) or behind every character, for a
flip-clock look. The digital face only; date lines and other faces have no
cards.

```toml
[tiles]
fill = { linear = ["#2c2c2e", "#1c1c1e"] }
radius = 6
padding = [6, 6]
gap = 4
hinge = { width = 1.5, color = "#000000b0" }
split = "char"
```

| Key | Default | Meaning |
|---|---|---|
| `fill` | `"#1c1c1ef0"` | Paint of each card (gradients span the card) |
| `radius` | `6` | Corner radius px |
| `padding` | `[6, 6]` | `[horizontal, vertical]` px around the characters |
| `gap` | `4` | Extra space between cards that touch, px (with `split = "char"`) |
| `hinge` | none | `{ width, color }`: the split line across the middle of each card, drawn over the digits |
| `border` | none | `{ width, color }` around each card |
| `split` | `"group"` | `"group"`: one card per run of letters and digits, separators (`:`, spaces) outside; `"char"`: one card per letter or digit |

The cards are part of the clock's box, so the frame still keeps one size all
day; style effects apply to the text, not to the cards.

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

Every built-in style, with pictures, is in the {doc}`styles`. Their files are
in `crates/horalux-core/styles/` in the source tree: a good starting point
for your own.

The palettes of the theme-based styles are used with thanks; see
`THIRD_PARTY.md`. Only colours were taken, never theme code or assets.
