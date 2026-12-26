//! Command-line interface definition (clap derive). Adapted from Sonolux's
//! `cli.rs` (MIT, same owner).
//!
//! Settings commands work without a daemon (they edit the config file,
//! keeping comments) and go through the daemon when it runs (so the change
//! shows at once). See `docs/cli.md`.

use std::path::PathBuf;

use clap::builder::PossibleValuesParser;
use clap::{Args, Parser, Subcommand, ValueEnum};
use horalux_core::duration::Dur;

const ABOUT: &str = "A modern on-screen clock for Linux desktops: always on top, always click-through";

const EXAMPLES: &str = "\
Examples:
  horalux start                     start the clock (and keep it running in the background)
  horalux position bottom-right --offset 32,32
  horalux style list                see every style; then: horalux style set neon
  horalux time 12h --seconds        12-hour time with seconds
  horalux date short --position after
  horalux mode interval --every 15m --for 10s
  horalux flash 5s                  show the clock now for 5 seconds (bind to a shortcut)
  horalux set appearance.scale 1.5  any setting by key (see `horalux config keys`)
  horalux autostart enable          start with every graphical login
  horalux gui                       open the settings window
";

/// `horalux`: the on-screen clock and its daemon.
#[derive(Debug, Parser)]
#[command(name = "horalux", version, about = ABOUT, after_help = EXAMPLES, max_term_width = 100)]
pub struct Cli {
    /// Options for every command.
    #[command(flatten)]
    pub global: GlobalArgs,
    /// What to do; without a command, print a short status.
    #[command(subcommand)]
    pub command: Option<Command>,
}

/// Options accepted by every command.
#[derive(Debug, Clone, Args)]
pub struct GlobalArgs {
    /// Print JSON instead of text (status, get, lists, doctor, autostart status).
    #[arg(long, global = true)]
    pub json: bool,
    /// Print only errors.
    #[arg(short, long, global = true)]
    pub quiet: bool,
    /// Colours: auto honours NO_COLOR and whether output is a terminal.
    #[arg(long, global = true, value_enum, default_value_t = ColorChoice::Auto, value_name = "WHEN")]
    pub color: ColorChoice,
}

/// When to use colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ColorChoice {
    /// On a terminal, unless NO_COLOR is set.
    Auto,
    /// Always.
    Always,
    /// Never.
    Never,
}

/// Every command.
#[derive(Debug, Subcommand)]
pub enum Command {
    // --- the daemon -------------------------------------------------------
    /// Start the clock daemon if it is not running (through systemd when the
    /// user unit is installed, otherwise as a detached process).
    Start(StartArgs),
    /// Stop the clock daemon.
    Stop,
    /// Stop and start the clock daemon.
    Restart(StartArgs),
    /// Show whether the daemon runs, what it shows and where.
    Status,
    /// Make the daemon re-read the config file (after editing it by hand).
    Reload,
    /// Run the daemon in the foreground (used by systemd and `start`).
    Daemon(DaemonArgs),

    // --- visibility -------------------------------------------------------
    /// Show the clock again after `hide` (starts the daemon if needed).
    Show,
    /// Hide the clock until `show` (also stops interval appearances). Not
    /// saved: restarting the clock or logging in again shows it.
    Hide,
    /// Hide the clock if shown, show it if hidden.
    Toggle,
    /// Show the clock now for a while, in any mode, even when hidden.
    #[command(after_help = "Example: horalux flash 5s   (default: behavior.duration)")]
    Flash {
        /// How long, such as 5s or 1m30s.
        #[arg(value_parser = parse_dur)]
        duration: Option<Dur>,
    },

    // --- settings ---------------------------------------------------------
    /// Change a setting by its key.
    #[command(
        after_help = "Examples:\n  horalux set clock.seconds true\n  horalux set position.offset '[24, 48]'\n  \
                            horalux set clock.custom '%H:%M %{beat}'\n\nEvery key: horalux config keys"
    )]
    Set {
        /// Dotted key, such as position.anchor.
        key: String,
        /// The new value.
        #[arg(allow_hyphen_values = true)]
        value: String,
        /// Show the change on screen without saving it: `horalux save` keeps
        /// what is shown, `horalux reload` goes back to the saved settings.
        /// Needs the running clock.
        #[arg(long = "try")]
        try_it: bool,
    },
    /// Save what the clock shows now (changes tried with `set --try`).
    Save,
    /// Print a setting, or every setting.
    Get {
        /// Dotted key; all keys when absent.
        key: Option<String>,
    },
    /// Reset a setting (or a section such as `position`) to its default.
    Reset {
        /// Dotted key or section.
        #[arg(required_unless_present = "all")]
        key: Option<String>,
        /// Reset every setting.
        #[arg(long, conflicts_with = "key")]
        all: bool,
    },
    /// The configuration file.
    Config {
        /// What to do with it.
        #[command(subcommand)]
        action: ConfigAction,
    },
    /// Styles: how the clock looks.
    Style {
        /// What to do.
        #[command(subcommand)]
        action: StyleAction,
    },
    /// Fonts.
    Font {
        /// What to do.
        #[command(subcommand)]
        action: FontAction,
    },
    /// Where the clock is on screen.
    #[command(after_help = "Examples:\n  horalux position bottom-left --offset 32,-8 --output DP-1\n  \
                            horalux position --layer desktop   # on the desktop, below every window\n  \
                            horalux position --layer above     # on top of every window (the default)")]
    Position {
        /// Screen position (keeps the current one when left out).
        #[arg(value_parser = PossibleValuesParser::new(ANCHORS), required_unless_present_any = ["offset", "output", "layer"])]
        anchor: Option<String>,
        /// X,Y in logical pixels, inwards from the anchored edges.
        #[arg(long, value_parser = parse_offset, allow_hyphen_values = true, value_name = "X,Y")]
        offset: Option<[i32; 2]>,
        /// Monitor: auto (the focused monitor on Wayland, the primary on X11),
        /// all, primary, a connector name (DP-1), or an index counted from 0 as
        /// `horalux outputs` lists them.
        #[arg(long)]
        output: Option<String>,
        /// above: on top of every window; desktop: on the desktop, below every window.
        #[arg(long, value_parser = PossibleValuesParser::new(["above", "desktop"]))]
        layer: Option<String>,
    },
    /// The kind of clock.
    Face {
        /// digital, analog, binary or word.
        #[arg(value_parser = PossibleValuesParser::new(["digital", "analog", "binary", "word"]))]
        face: String,
    },
    /// The time format.
    Time {
        /// 24h, 12h, or none (date only).
        #[arg(value_parser = PossibleValuesParser::new(["24h", "12h", "none"]))]
        format: String,
        /// Show seconds.
        #[arg(long)]
        seconds: bool,
        /// Hide seconds.
        #[arg(long, conflicts_with = "seconds")]
        no_seconds: bool,
    },
    /// The date line.
    #[command(after_help = "Examples:\n  horalux date short\n  horalux date '%A %d %B' --position above")]
    Date {
        /// none, short, long, weekday, iso, or a strftime pattern.
        format: String,
        /// Where the date goes relative to the time.
        #[arg(long, value_parser = PossibleValuesParser::new(["below", "above", "before", "after"]))]
        position: Option<String>,
    },
    /// Always visible, or shown at intervals.
    #[command(after_help = "Example: horalux mode interval --every 15m --for 10s --fade 400ms")]
    Mode {
        /// always or interval.
        #[arg(value_parser = PossibleValuesParser::new(["always", "interval"]))]
        mode: String,
        /// Interval mode: how often, aligned to the clock (5m = :00, :05 ...).
        #[arg(long, value_parser = parse_dur)]
        every: Option<Dur>,
        /// How long the clock stays each time.
        #[arg(long = "for", value_parser = parse_dur, value_name = "DURATION")]
        duration: Option<Dur>,
        /// Fade-in and fade-out time.
        #[arg(long, value_parser = parse_dur)]
        fade: Option<Dur>,
    },
    /// Render the clock to a PNG file without showing it.
    Preview {
        /// Use this style instead of the configured one.
        #[arg(long)]
        style: Option<String>,
        /// Output file.
        #[arg(long, short, default_value = "horalux-preview.png")]
        out: PathBuf,
        /// Rendering scale (2 for HiDPI).
        #[arg(long, default_value_t = 1.0)]
        scale: f64,
    },

    // --- setup ------------------------------------------------------------
    /// Start the clock with every graphical login.
    Autostart {
        /// What to do.
        #[command(subcommand)]
        action: AutostartAction,
    },
    /// List the monitors: name, description, size, position, scale.
    Outputs,
    /// Check the session, the daemon, the configuration and fonts.
    Doctor,
    /// Open the settings window (starts the daemon first).
    Gui,
    /// Print a shell completion script.
    #[command(
        after_help = "Example: horalux completions bash > ~/.local/share/bash-completion/completions/horalux"
    )]
    Completions {
        /// The shell.
        shell: clap_complete::Shell,
    },
    /// Print the man page (roff), or write all man pages to a directory.
    Man {
        /// Write horalux.1 and one page per command into this directory.
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

/// The nine screen positions.
pub const ANCHORS: [&str; 9] =
    ["top-left", "top", "top-right", "left", "center", "right", "bottom-left", "bottom", "bottom-right"];

/// Options of `start` and `restart`.
#[derive(Debug, Clone, Args)]
pub struct StartArgs {
    /// Do not use systemd even when the user unit is installed.
    #[arg(long)]
    #[cfg_attr(windows, arg(hide = true))]
    pub no_systemd: bool,
}

/// Options of `daemon`.
#[derive(Debug, Clone, Args)]
pub struct DaemonArgs {
    /// Display backend: auto, layer-shell, x11, windows, or none (headless).
    #[arg(long, env = "HORALUX_BACKEND", default_value = "auto")]
    pub backend: String,
    /// Pretend the clock reads this RFC 3339 time at start (tests).
    #[arg(long, hide = true)]
    pub fake_time: Option<String>,
}

/// `config` actions.
#[derive(Debug, Subcommand)]
pub enum ConfigAction {
    /// Print the path of the config file.
    Path {
        /// Every place Horalux keeps files: settings, your styles, the log and
        /// window state, the runtime folder and the autostart files.
        #[arg(long)]
        all: bool,
    },
    /// List the tokens a custom pattern (clock.custom) can use, with what
    /// each shows right now, and patterns to start from.
    Tokens,
    /// Print the settings in effect as TOML.
    Show {
        /// Print the defaults instead.
        #[arg(long)]
        defaults: bool,
    },
    /// Open the config file in $VISUAL / $EDITOR, then check and reload it.
    Edit,
    /// Check the config file for errors and unknown keys.
    Check,
    /// List every setting with its values and meaning.
    Keys {
        /// As a Markdown table (for documentation).
        #[arg(long)]
        markdown: bool,
    },
}

/// `style` actions.
#[derive(Debug, Subcommand)]
pub enum StyleAction {
    /// List the styles (built-in and yours).
    List {
        /// Only styles whose id, name, description or tags contain this text
        /// (case-insensitive), such as "dark" or "retro".
        filter: Option<String>,
    },
    /// Use a style.
    Set {
        /// Style id from `horalux style list`.
        id: String,
    },
    /// Print a style's definition (a starting point for your own).
    Show {
        /// Style id.
        id: String,
    },
    /// Copy a style into your styles folder as a new style to edit.
    #[command(after_help = "Example: horalux style copy glass mine   (then edit the file it names)")]
    Copy {
        /// The style to start from.
        id: String,
        /// Id of the new style (letters, digits, - and _); the file is
        /// NEW_ID.toml. A built-in's own id replaces that built-in.
        new_id: String,
        /// Replace NEW_ID.toml if it already exists.
        #[arg(long)]
        force: bool,
    },
}

/// `font` actions.
#[derive(Debug, Subcommand)]
pub enum FontAction {
    /// List installed font families.
    List {
        /// Only families containing this text (case-insensitive).
        filter: Option<String>,
    },
    /// Use a font family (overrides the style's); "" goes back to the style's.
    Set {
        /// Family name, such as "Inter" or "JetBrains Mono".
        family: String,
    },
}

/// `autostart` actions.
#[derive(Debug, Subcommand)]
pub enum AutostartAction {
    /// Start with every graphical login (systemd user unit, or an XDG
    /// autostart entry without a systemd user session; on Windows, an entry
    /// in Settings > Apps > Startup); starts it now too.
    Enable {
        /// Use an XDG autostart entry even when systemd is available.
        #[arg(long)]
        #[cfg_attr(windows, arg(hide = true))]
        xdg: bool,
        /// Do not start the daemon now.
        #[arg(long)]
        no_start: bool,
        /// Enable it even for a development build (a binary under target/).
        #[arg(long)]
        force: bool,
    },
    /// Do not start at login any more (removes the unit or the entry).
    Disable,
    /// Show how the clock is started at login.
    Status,
}

/// Parse a duration such as `5s` or `1m30s`.
pub fn parse_dur(s: &str) -> Result<Dur, String> {
    s.parse::<Dur>().map_err(|e| e.to_string())
}

/// Parse `X,Y` (also `X Y`, `XxY` or `[X, Y]`).
pub fn parse_offset(s: &str) -> Result<[i32; 2], String> {
    let cleaned = s.trim().trim_start_matches('[').trim_end_matches(']');
    let parts: Vec<&str> = cleaned.split([',', ' ', 'x']).map(str::trim).filter(|p| !p.is_empty()).collect();
    match parts.as_slice() {
        [x, y] => {
            let num = |v: &str| v.parse::<i32>().map_err(|_| format!("{v:?} is not a whole number"));
            Ok([num(x)?, num(y)?])
        }
        _ => Err(format!("expected X,Y such as 24,24, got {s:?}")),
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn the_cli_is_well_formed() {
        Cli::command().debug_assert();
    }

    #[test]
    fn offsets_and_durations_parse() {
        assert_eq!(parse_offset("24,24"), Ok([24, 24]));
        assert_eq!(parse_offset("[10, -4]"), Ok([10, -4]));
        assert_eq!(parse_offset("-8x16"), Ok([-8, 16]));
        assert!(parse_offset("1,2,3").is_err());
        assert!(parse_offset("a,b").is_err());
        assert_eq!(parse_dur("1m30s"), Ok(Dur::from_secs(90)));
        assert!(parse_dur("soon").is_err());
    }

    #[test]
    fn commands_parse() {
        let cli = Cli::try_parse_from(["horalux", "position", "bottom-left", "--offset", "-8,16"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Position { offset: Some([-8, 16]), .. })));
        let cli = Cli::try_parse_from(["horalux", "position", "--layer", "desktop"]).unwrap();
        assert!(
            matches!(&cli.command, Some(Command::Position { anchor: None, layer: Some(l), .. }) if l == "desktop"),
            "the layer alone is enough"
        );
        assert!(Cli::try_parse_from(["horalux", "position"]).is_err(), "position needs something to change");
        assert!(Cli::try_parse_from(["horalux", "position", "--layer", "sideways"]).is_err());
        let cli = Cli::try_parse_from(["horalux", "set", "position.offset", "-3"]).unwrap();
        assert!(matches!(cli.command, Some(Command::Set { .. })));
        assert!(Cli::try_parse_from(["horalux", "reset"]).is_err(), "reset needs a key or --all");
        assert!(Cli::try_parse_from(["horalux", "reset", "--all"]).is_ok());
        let cli = Cli::try_parse_from(["horalux", "--json", "status"]).unwrap();
        assert!(cli.global.json);
        let cli = Cli::try_parse_from(["horalux", "status", "--json"]).unwrap();
        assert!(cli.global.json, "global options work after the command too");
        assert!(Cli::try_parse_from(["horalux", "face", "sundial"]).is_err());
    }
}
