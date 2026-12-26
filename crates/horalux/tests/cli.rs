//! Every CLI command, with and without a running daemon (headless).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{Env, slashes};

#[test]
fn settings_commands_edit_the_file_without_a_daemon() {
    let env = Env::new("nodaemon");
    env.write_config("# my settings\n[clock]\nseconds = true # yes\n");
    let out = env.output(&["set", "clock.face", "analog"]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("Saved to"), "says where it went");
    env.run(&["position", "bottom-left", "--offset", "-8,16", "--output", "DP-1"]);
    env.run(&["time", "12h", "--no-seconds"]);
    env.run(&["date", "%A %d %B", "--position", "above"]);
    env.run(&["mode", "interval", "--every", "15m", "--for", "10s", "--fade", "400ms"]);
    env.run(&["font", "set", "DejaVu Sans"]);
    let text = env.read_config();
    for want in [
        "# my settings",
        "seconds = false # yes",
        "face = \"analog\"",
        "anchor = \"bottom-left\"",
        "offset = [-8, 16]",
        "output = \"DP-1\"",
        "time = \"12h\"",
        "date = \"%A %d %B\"",
        "date_position = \"above\"",
        "mode = \"interval\"",
        "every = \"15m\"",
        "duration = \"10s\"",
        "fade = \"400ms\"",
        "font = \"DejaVu Sans\"",
    ] {
        assert!(text.contains(want), "missing {want:?} in:\n{text}");
    }
    assert_eq!(env.run(&["get", "position.offset"]).trim(), "[-8, 16]");
    env.run(&["reset", "position"]);
    assert_eq!(env.run(&["get", "position.anchor"]).trim(), "top-right");
    assert!(!env.read_config().contains("anchor"), "reset keys leave the file");
    env.run(&["reset", "--all"]);
    // A commented key stays (set to its default) so the comment keeps its context.
    assert!(env.read_config().contains("seconds = false # yes"));
    // Invalid edits are refused and change nothing.
    let before = env.read_config();
    let e = env.fail(&["set", "position.anchor", "upstairs"]);
    assert!(e.contains("position.anchor: \"upstairs\" is not one of: top-left, top,"), "{e}");
    let e = env.fail(&["set", "clock.secnds", "true"]);
    assert!(e.contains("unknown setting \"clock.secnds\" (did you mean \"clock.seconds\"?)"), "{e}");
    assert!(env.fail(&["set", "no.such.key", "1"]).contains("unknown setting"));
    assert!(env.fail(&["style", "set", "no-such-style"]).contains("no style"));
    assert!(env.fail(&["set", "clock.timezone", "Mars/Base"]).contains("time zone"));
    assert_eq!(env.read_config(), before);
}

#[test]
fn every_command_round_trips_through_the_daemon() {
    let mut env = Env::new("roundtrip");
    env.spawn_daemon(&[]);
    // set / get / reset
    assert_eq!(env.run(&["set", "appearance.scale", "1.5"]).trim(), "appearance.scale = 1.5");
    assert_eq!(env.run(&["get", "appearance.scale"]).trim(), "1.5");
    let json: serde_json::Value =
        serde_json::from_str(&env.run(&["--json", "get", "appearance.scale"])).unwrap();
    assert_eq!(json, serde_json::json!(1.5));
    let all = env.run(&["get"]);
    assert!(all.lines().any(|l| l.starts_with("appearance.scale") && l.ends_with("1.5")), "{all}");
    env.run(&["reset", "appearance.scale"]);
    assert_eq!(env.run(&["get", "appearance.scale"]).trim(), "1.0");
    // shortcuts
    env.run(&["face", "word"]);
    env.run(&["time", "24h", "--seconds"]);
    env.run(&["date", "iso", "--position", "after"]);
    env.run(&["position", "center", "--offset", "0,-40"]);
    env.run(&["mode", "always"]);
    let cfg: serde_json::Value = serde_json::from_str(&env.run(&["--json", "config", "show"])).unwrap();
    assert_eq!(cfg["clock"]["face"], "word");
    assert_eq!(cfg["clock"]["seconds"], true);
    assert_eq!(cfg["clock"]["date"], "iso");
    assert_eq!(cfg["clock"]["date_position"], "after");
    assert_eq!(cfg["position"]["anchor"], "center");
    assert_eq!(cfg["position"]["offset"], serde_json::json!([0, -40]));
    // styles
    let styles: serde_json::Value = serde_json::from_str(&env.run(&["--json", "style", "list"])).unwrap();
    let first = styles[0]["id"].as_str().unwrap().to_owned();
    assert!(env.run(&["style", "list"]).contains(&first));
    env.run(&["style", "set", &first]);
    assert_eq!(env.run(&["get", "appearance.style"]).trim(), first);
    assert!(env.run(&["style", "show", &first]).starts_with(&format!("# Style {first:?}")));
    // config
    assert!(env.run(&["config", "path"]).trim().ends_with("config/horalux/config.toml"));
    assert!(env.run(&["config", "show", "--defaults"]).contains("[behavior]"));
    assert!(env.run(&["config", "keys"]).contains("position.anchor"));
    assert!(env.run(&["config", "keys", "--markdown"]).starts_with("| Key |"));
    env.wait_until("the settings are saved", || env.read_config().contains("word"));
    assert!(env.run(&["config", "check"]).contains("is valid"));
    // status, reload, bare command, doctor
    let status: serde_json::Value = serde_json::from_str(&env.run(&["--json", "status"])).unwrap();
    assert_eq!(status["running"], true);
    assert_eq!(status["backend"], "none");
    assert!(env.run(&["status"]).contains("visible on HEADLESS-1"));
    assert!(env.run(&["reload"]).contains("Reloaded"));
    assert!(env.run(&[]).contains("horalux"));
    // Exit status 1 on Linux: the test environment has no display.
    let doctor = env.output(&["--json", "doctor"]);
    let doctor: serde_json::Value = serde_json::from_slice(&doctor.stdout).unwrap();
    let session = if cfg!(windows) { "ok" } else { "fail" };
    assert!(doctor.as_array().unwrap().iter().any(|c| c["area"] == "session" && c["state"] == session));
    assert!(doctor.as_array().unwrap().iter().any(|c| c["area"] == "daemon" && c["state"] == "ok"));
    // restart keeps the settings
    let old = env.status().pid;
    env.run(&["restart"]);
    assert_ne!(env.status().pid, old);
    assert_eq!(env.run(&["get", "clock.face"]).trim(), "word");
}

#[test]
fn preview_completions_and_man_pages() {
    let env = Env::new("misc");
    let png = env.dir.join("p.png");
    env.run(&["preview", "--out", png.to_str().unwrap(), "--scale", "2"]);
    let bytes = std::fs::read(&png).unwrap();
    assert!(bytes.starts_with(b"\x89PNG"));
    for shell in ["bash", "zsh", "fish", "powershell"] {
        assert!(env.run(&["completions", shell]).contains("horalux"));
    }
    assert!(env.run(&["man"]).contains(".TH horalux"));
    let dir = env.dir.join("man");
    env.run(&["man", "--out", dir.to_str().unwrap()]);
    assert!(dir.join("horalux.1").exists());
    assert!(dir.join("horalux-set.1").exists());
    let help = env.run(&["--help"]);
    assert!(help.contains("Examples:") && help.contains("horalux flash 5s"));
}

// On Windows this would change the registry of whoever runs the tests;
// scripts/verify-windows.ps1 covers it.
#[cfg(unix)]
#[test]
fn autostart_without_systemd_uses_an_xdg_entry() {
    let env = Env::new("autostart");
    let status: serde_json::Value =
        serde_json::from_str(&env.run(&["--json", "autostart", "status"])).unwrap();
    assert_eq!(status["active"], "none");
    // A development build is refused (autostart would point into target/).
    let e = env.fail(&["autostart", "enable", "--no-start"]);
    assert!(e.contains("development build") && e.contains("scripts/install.sh"), "{e}");
    env.run(&["autostart", "enable", "--no-start", "--force"]);
    let entry = env.dir.join("config/autostart/horalux.desktop");
    let text = std::fs::read_to_string(&entry).unwrap();
    assert!(text.contains(&format!("Exec={} daemon", env!("CARGO_BIN_EXE_horalux"))), "{text}");
    let status: serde_json::Value =
        serde_json::from_str(&env.run(&["--json", "autostart", "status"])).unwrap();
    assert_eq!(status["active"], "xdg");
    assert!(env.run(&["autostart", "status"]).contains("XDG autostart entry"));
    env.run(&["autostart", "disable"]);
    assert!(!entry.exists());
    assert!(env.run(&["autostart", "disable"]).contains("was not enabled"));
}

#[test]
fn show_and_flash_start_the_daemon_hide_does_not() {
    let env = Env::new("autostartcmd");
    assert!(env.run(&["hide"]).contains("not running"));
    assert!(env.client().is_none());
    env.run(&["show"]);
    assert!(env.status().visible);
    env.run(&["toggle"]);
    assert!(env.status().paused);
}

#[test]
fn a_broken_config_is_reported_and_left_alone() {
    let env = Env::new("broken");
    env.write_config("[clock\nface = ");
    let out = env.output(&["config", "check"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stdout).contains("not valid TOML"));
    assert!(env.fail(&["set", "clock.seconds", "true"]).contains("not valid TOML"));
    assert_eq!(env.read_config(), "[clock\nface = ");
    // The daemon still starts (with defaults) and says why.
    env.run(&["start"]);
    let s = env.status();
    assert!(s.visible);
    assert!(s.warnings.iter().any(|w| w.contains("not valid TOML")), "{:?}", s.warnings);
}

#[test]
fn plain_answers_for_common_mistakes() {
    let mut env = Env::new("plain");
    // `X,Y` as documented; floats as typed; the emptied section goes.
    env.run(&["set", "position.offset", "10,10"]);
    assert_eq!(env.run(&["get", "position.offset"]).trim(), "[10, 10]");
    assert_eq!(env.run(&["set", "appearance.opacity", "0.05"]).trim(), "appearance.opacity = 0.05");
    env.run(&["reset", "position"]);
    assert!(!env.read_config().contains("[position]"), "{}", env.read_config());
    // A missing font is reported with close names.
    let out = env.output(&["font", "set", "Surely Not A Real Font"]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("is not installed"), "{out:?}");
    // A mistyped style in the file: status shows what is in effect.
    env.write_config("[appearance]\nstyle = \"glas\"\n");
    let check = env.run(&["config", "check"]);
    assert!(check.contains("no style \"glas\" (did you mean \"glass\"?)"), "{check}");
    env.spawn_daemon(&[]);
    let status = env.run(&["status"]);
    assert!(status.contains("style glass (no style \"glas\")"), "{status}");
    // Each warning once.
    let reload = env.output(&["reload"]);
    let err = String::from_utf8_lossy(&reload.stderr);
    assert_eq!(err.matches("no style \"glas\"").count(), 1, "{err}");
    // Replies say what happened.
    assert!(env.run(&["show"]).contains("not hidden"));
    assert!(env.run(&["hide"]).contains("Hidden until"));
    assert!(env.run(&["hide"]).contains("already hidden"));
    assert!(env.run(&["show"]).starts_with("Resumed."));
    assert!(env.run(&["flash", "2s"]).contains("Showing the clock for 2s"));
    // Monitors.
    let outputs: serde_json::Value = serde_json::from_str(&env.run(&["--json", "outputs"])).unwrap();
    assert_eq!(outputs[0]["name"], "HEADLESS-1");
    let out = env.output(&["position", "top", "--output", "DP-7"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("\"DP-7\" matches no monitor"), "{out:?}");
    let status: serde_json::Value = serde_json::from_str(&env.run(&["--json", "status"])).unwrap();
    assert_eq!(status["showing_on"], serde_json::json!(["HEADLESS-1"]), "falls back to the primary monitor");
    assert!(status["warnings"].to_string().contains("matches no monitor"));
    // Closing the pipe early is not an error.
    let mut child = env
        .cmd(&["config", "keys"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(!String::from_utf8_lossy(&out.stderr).contains("panicked"), "{out:?}");
}

#[test]
fn style_copy_writes_a_new_style_into_a_fresh_styles_folder() {
    let mut env = Env::new("stylecopy");
    let styles = env.dir.join("data/horalux/styles");
    assert!(!styles.exists(), "a fresh install has no styles folder");
    let out = env.run(&["style", "copy", "glass", "mine"]);
    assert!(out.contains("mine.toml"), "{out}");
    let text = std::fs::read_to_string(styles.join("mine.toml")).unwrap();
    assert!(text.starts_with("# Copied from the style \"glass\""), "{text}");
    assert!(text.contains("name = \"mine\""), "{text}");
    // Never overwritten by accident.
    assert!(env.fail(&["style", "copy", "glass", "mine"]).contains("--force"));
    env.run(&["style", "copy", "neon", "mine", "--force"]);
    assert!(env.fail(&["style", "copy", "no-such-style", "other"]).contains("no style"));
    // An id is a file name in that folder, nothing else.
    let long = "x".repeat(65);
    for bad in ["../escape", "a/b", "", ".hidden", "a b", "a.b", long.as_str()] {
        let err = env.fail(&["style", "copy", "glass", bad]);
        assert!(err.contains("style id"), "{bad:?}: {err}");
    }
    assert_eq!(std::fs::read_dir(&styles).unwrap().count(), 1, "only mine.toml");
    // The list marks it, and the hint names the real folder.
    let list = env.output(&["style", "list"]);
    let both = format!("{}{}", String::from_utf8_lossy(&list.stdout), String::from_utf8_lossy(&list.stderr));
    assert!(both.lines().any(|l| l.contains("mine") && l.contains("(yours)")), "{both}");
    assert!(
        both.contains("style copy ID NEW_ID") && slashes(&both).contains("data/horalux/styles"),
        "{both}"
    );
    // A running clock can use a new copy straight away.
    env.spawn_daemon(&[]);
    env.run(&["style", "copy", "glass", "second"]);
    env.run(&["style", "set", "second"]);
    assert_eq!(env.run(&["get", "appearance.style"]).trim(), "second");
}

#[test]
fn a_change_can_be_tried_then_kept_or_dropped() {
    let mut env = Env::new("tryset");
    // Without a clock there is nothing to try it on.
    assert!(env.fail(&["set", "--try", "appearance.scale", "2"]).contains("running clock"));
    env.spawn_daemon(&[]);
    let tried = env.run(&["set", "--try", "appearance.scale", "2"]);
    assert!(tried.contains("not saved"), "{tried}");
    assert_eq!(env.run(&["get", "appearance.scale"]).trim(), "2.0");
    assert!(!env.read_config().contains("scale"), "not written: {}", env.read_config());
    assert!(env.run(&["status"]).contains("unsaved changes"));
    let status: serde_json::Value = serde_json::from_str(&env.run(&["--json", "status"])).unwrap();
    assert_eq!(status["unsaved"], true);
    // Dropped: back to the saved settings.
    env.run(&["reload"]);
    assert_eq!(env.run(&["get", "appearance.scale"]).trim(), "1.0");
    assert!(!env.run(&["status"]).contains("unsaved changes"));
    // Kept.
    env.run(&["set", "--try", "appearance.scale", "1.5"]);
    env.run(&["save"]);
    assert!(env.read_config().contains("scale = 1.5"), "{}", env.read_config());
    let status: serde_json::Value = serde_json::from_str(&env.run(&["--json", "status"])).unwrap();
    assert_eq!(status["unsaved"], false);
    // A value that is not one is refused before anything reaches the screen.
    assert!(!env.fail(&["set", "--try", "appearance.scale", "huge"]).is_empty());
    assert!(!env.fail(&["set", "--try", "no.such.key", "1"]).is_empty());
    assert_eq!(env.run(&["get", "appearance.scale"]).trim(), "1.5");
}

#[test]
fn tokens_paths_and_style_filters_on_the_command_line() {
    let env = Env::new("cliparity");
    env.write_config("[clock]\ntimezone = \"UTC\"\nlocale = \"en_US\"\n");
    let tokens = env.run(&["config", "tokens"]);
    assert!(tokens.contains("%{fuzzy}") && tokens.contains("As people say it"), "{tokens}");
    assert!(tokens.contains("Patterns to start from"), "{tokens}");
    let json: serde_json::Value = serde_json::from_str(&env.run(&["--json", "config", "tokens"])).unwrap();
    let year = json["groups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|g| g["tokens"].as_array().unwrap())
        .find(|t| t["token"] == "%Y")
        .unwrap();
    assert_eq!(year["now"].as_str().unwrap().len(), 4, "{year}");
    // Every place, with the real folders of this environment.
    let paths = slashes(&env.run(&["config", "path", "--all"]));
    for want in ["config/horalux/config.toml", "data/horalux/styles", "state/horalux", "rt"] {
        assert!(paths.contains(want), "{want}: {paths}");
    }
    assert_eq!(env.run(&["config", "path"]).trim(), env.config_path().display().to_string());
    // A filter narrows the list; nothing matching is said plainly.
    let dark = env.run(&["style", "list", "nord"]);
    assert!(dark.contains("nord") && !dark.contains("glass"), "{dark}");
    let none = env.output(&["style", "list", "no-such-thing-at-all"]);
    assert!(none.status.success());
    assert!(String::from_utf8_lossy(&none.stderr).contains("No matching styles"), "{none:?}");
}
