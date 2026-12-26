# Time and date formats

The digital face shows the **time** and the **date**, chosen with a few
settings, or a **custom pattern** that you write yourself. Patterns use
strftime (as in `date +%H:%M`) plus Horalux's own `%{...}` tokens.

## Presets

```toml
[clock]
time = "24h"              # 24h | 12h | none
seconds = false
date = "short"            # none | short | long | weekday | iso, or a pattern
date_position = "below"   # below | above | before | after
locale = "auto"           # month and day names; auto = LC_ALL, LC_TIME, LANG
timezone = "local"        # or an IANA name such as "Europe/Berlin"
```

| Setting | Pattern | Example |
|---|---|---|
| `time = "24h"` | `%H:%M` | `21:05` |
| `time = "24h"`, `seconds = true` | `%H:%M:%S` | `21:05:09` |
| `time = "12h"` | `%-I:%M %p` | `9:05 PM` (no leading zero; `12:05 AM` after midnight) |
| `date = "short"` | `%a %-d %b` | `Tue 15 Dec` |
| `date = "long"` | `%A, %-d %B %Y` | `Tuesday, 15 December 2026` |
| `date = "weekday"` | `%A` | `Tuesday` |
| `date = "iso"` | `%Y-%m-%d` | `2026-12-15` |

The short and long dates follow the customs of the locale's language:

| Locale | `short` | `long` |
|---|---|---|
| `en_US` | `Tue, Dec 15` | `Tuesday, December 15, 2026` |
| `en_GB`, others | `Tue 15 Dec` | `Tuesday, 15 December 2026` |
| `de_DE` | `Di, 15. Dez` | `Dienstag, 15. Dezember 2026` |
| `fr_FR` | `mar. 15 déc.` | `mardi 15 décembre 2026` |
| `es_ES` | `mar 15 dic` | `martes, 15 de diciembre de 2026` |
| `ja_JP` | `12月15日(火)` | `2026年12月15日 火曜日` |

(also Italian, Dutch, Portuguese, Polish, Czech, Nordic, Chinese, Korean,
Hungarian ...). Locales without AM/PM strings (German, for instance) show
`9:05` in 12-hour mode.

`date_position` puts the date on its own line `below` or `above` the time
(the time stays the big line either way), or on the same line `before` or
`after` it, separated by ` · `. With both `time` and `date` set to `none` the
24-hour time is shown anyway.

The analog, binary and word faces show the date (if any) on a line below the
clock; they ignore `custom`.

## Custom patterns

```toml
[clock]
custom = "%H:%M\n%A %{week}"
```

When `custom` is not empty it replaces `time`, `seconds` and `date`. A newline
starts a new line; the first line is drawn at the main size, the others at the
style's secondary size. On a command line, type the two characters `\n`:

```console
$ horalux set clock.custom '%H:%M\n%a %-d %b'
```

`date` also accepts a pattern (for the date line only):
`date = "%d.%m.%Y"`.

### strftime

Examples are for Tuesday 15 December 2026, 21:05:07 in Berlin, `locale = "en_US"`.

| Spec | Meaning | Example |
|---|---|---|
| `%H` `%k` | Hour 00–23 (`%k`: space-padded) | `21`, `21` |
| `%I` `%l` | Hour 01–12 (`%l`: space-padded) | `09`, ` 9` |
| `%M` | Minute | `05` |
| `%S` | Second | `07` |
| `%p` `%P` | AM/PM, am/pm (localised) | `PM`, `pm` |
| `%R` `%T` | `%H:%M`, `%H:%M:%S` | `21:05`, `21:05:07` |
| `%r` | 12-hour time with seconds (localised) | `09:05:07 PM` |
| `%X` `%x` `%c` | Locale's time, date, date and time | `09:05:07 PM`, `12/15/2026`, `Tue 15 Dec 2026 09:05:07 PM CET` |
| `%a` `%A` | Weekday, short and long (localised) | `Tue`, `Tuesday` |
| `%b` `%B` | Month, short and long (localised) | `Dec`, `December` |
| `%d` `%e` | Day of month (`%e`: space-padded) | `15`, `15` |
| `%m` | Month number | `12` |
| `%y` `%Y` | Year | `26`, `2026` |
| `%C` | Century | `20` |
| `%j` | Day of the year | `349` |
| `%u` `%w` | Weekday number, Monday = 1 / Sunday = 0 | `2`, `2` |
| `%U` `%W` `%V` `%G` `%g` | Week numbers (Sunday, Monday, ISO) and ISO year | `50`, `50`, `51`, `2026`, `26` |
| `%D` `%F` | `%m/%d/%y`, `%Y-%m-%d` | `12/15/26`, `2026-12-15` |
| `%Z` | Time zone abbreviation | `CET` |
| `%z` `%:z` | UTC offset | `+0100`, `+01:00` |
| `%s` | Unix timestamp | `1797365107` |
| `%f` `%.3f` | Fraction of a second | `000000000`, `.000` |
| `%+` | ISO 8601 date and time | `2026-12-15T21:05:07+01:00` |
| `%n` `%t` `%%` | Newline, tab, a literal `%` | |

Padding modifiers: `%-d` (no padding: `5`), `%_d` (spaces), `%0e` (zeros).
Names follow `clock.locale`.

### Horalux tokens

| Token | Meaning | Example (21:05:07 in Berlin) |
|---|---|---|
| `%{unix}` | Unix timestamp | `1797365107` |
| `%{hex}` | Seconds since local midnight in hexadecimal | `0x12883` |
| `%{bin}` | Hours and minutes in binary: 5 + 6 bits (4 + 6 with `time = "12h"`) | `10101:000101` |
| `%{beat}` | Swatch Internet Time: `@` and beats (1000 a day, UTC+1) | `@878` |
| `%{words}` | The time read aloud | `nine oh five` |
| `%{fuzzy}` | The time as people say it, at `clock.word.precision` | `five past nine` |
| `%{doy}` | Day of the year, unpadded | `349` |
| `%{week}` | ISO week number, unpadded | `51` |
| `%{tz:Area/City}` | Wall time in another zone, `HH:MM` | `%{tz:Asia/Tokyo}` → `05:05` |
| `%{day%}` | Percentage of the day gone | `87%` |

Words are English. `%{words}` says `midnight`, `noon` and `ten o’clock` on
the hour. `%{fuzzy}` follows `clock.word.precision`:

| Precision | 10:23 | 10:37 | 11:58 |
|---|---|---|---|
| `exact` | twenty-three minutes past ten | twenty-three minutes to eleven | two minutes to twelve |
| `five` (default) | twenty-five past ten | twenty-five to eleven | noon |
| `quarter` | half past ten | half past ten | noon |

### Examples

| Pattern | Shows |
|---|---|
| `%H:%M` | `21:05` |
| `%-I:%M %p\n%A` | `9:05 PM` / `Tuesday` |
| `%a %-d %b · %H:%M` | `Tue 15 Dec · 21:05` |
| `%H:%M\nTokyo %{tz:Asia/Tokyo} · NYC %{tz:America/New_York}` | `21:05` / `Tokyo 05:05 · NYC 15:05` |
| `It's %{fuzzy}` | `It's five past nine` |
| `%{beat}` | `@878` |
| `week %{week} · day %{doy}` | `week 51 · day 349` |
| `%H:%M\n%{day%} of the day` | `21:05` / `87% of the day` |

## Emoji and other scripts

Patterns may contain any text, emoji included (`"%H:%M ☕"`). Characters the
style's font lacks come from another installed font, chosen by fontconfig.
Emoji are drawn **in colour** from bitmap emoji fonts such as Noto Color Emoji
in its usual CBDT form (also Apple-style `sbix` fonts), with skin tones, flags
and joined sequences. Emoji fonts that only have vector colour layers (COLR)
are not drawn in colour yet (Windows' Segoe UI Emoji is one: its emoji appear
in the colour of the text); Horalux then uses a black-and-white emoji font
such as Noto Emoji or Symbola if one is installed. Emoji take the style's
shadows and glow but not its outline or text colour.

## Checking a pattern

`horalux set` (and the GUI) check a pattern before saving it and refuse an
invalid one, saying what is wrong; nothing changes:

```console
$ horalux set clock.custom '%H:%M %Q'
horalux: invalid value for clock.custom: unknown or incomplete specifier "%Q" (see `docs/formats.md`)
```

A pattern typed into `config.toml` by hand is not checked when it is saved,
but it never stops the clock either: unknown specifiers and tokens are shown
as written, and `horalux config check` reports them:

```console
$ horalux config check
clock.custom: unknown or incomplete specifier "%Q" (see `docs/formats.md`)
```

## How often the clock redraws

Horalux sleeps until the picture changes: every minute, or every second when
the face shows seconds (`%S`, `%T`, `%r`, `%X`, `%c`, `%s`, `%f`, `%+`,
`%{unix}`, `%{hex}`, `%{beat}`; the analog second hand, which needs
`clock.seconds = true` and `clock.analog.second_hand = true`; binary seconds,
with `clock.seconds = true`). The word face redraws every minute.

## Time zones and locales

`timezone = "local"` follows the system zone, including changes while the
clock runs and daylight-saving transitions. Any IANA name works
(`"Europe/Berlin"`, `"America/New_York"`); an unknown name falls back to local
time with a warning.

`locale = "auto"` reads `LC_ALL`, then `LC_TIME`, then `LANG`. Explicit
values may be `"de_DE"`, `"de_DE.UTF-8"`, `"pt-BR"` or just `"fr"`; unknown
locales use English names.
