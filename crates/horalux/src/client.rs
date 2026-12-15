//! Talking to the daemon from the CLI, and starting it when needed.
//!
//! [`start_daemon`] uses the systemd user unit when it is installed and a
//! user manager runs (so systemd supervises it), otherwise it spawns
//! `horalux daemon` as a detached process (new session, stdio to
//! `$XDG_STATE_HOME/horalux/daemon.log`). Either way it waits until the
//! daemon answers `Ping`.

use std::io::{Read as _, Seek as _, SeekFrom};
use std::os::unix::process::CommandExt as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use horalux_core::ipc::transport::{Client, IpcError};
use horalux_core::paths;

use crate::service;

/// How long `start` waits for a new daemon to answer.
const START_TIMEOUT: Duration = Duration::from_secs(8);
/// The detached daemon's log is started afresh beyond this size.
const MAX_LOG_BYTES: u64 = 1 << 20;

/// Connect to the running daemon: `Ok(None)` when none runs. Other problems
/// (another user's socket, a wedged daemon) are errors.
pub fn connect() -> Result<Option<Client>> {
    match Client::connect_default() {
        Ok(mut c) => match c.ping() {
            Ok(_) => Ok(Some(c)),
            Err(IpcError::Closed) => Ok(None),
            Err(e) => Err(e.into()),
        },
        Err(e) if e.is_not_running() => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Connect to the running daemon or fail with a helpful message.
pub fn require() -> Result<Client> {
    connect()?
        .ok_or_else(|| anyhow::anyhow!("the Horalux daemon is not running (start it with `horalux start`)"))
}

/// How a daemon was made available.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Started {
    /// It was running already (pid).
    AlreadyRunning(u32),
    /// Started through systemd (pid).
    Systemd(u32),
    /// Started as a detached process (pid).
    Detached(u32),
}

impl Started {
    /// The daemon's pid.
    pub fn pid(self) -> u32 {
        match self {
            Self::AlreadyRunning(p) | Self::Systemd(p) | Self::Detached(p) => p,
        }
    }
}

/// The detached daemon's log file.
pub fn log_path() -> PathBuf {
    paths::state_dir().join("daemon.log")
}

fn wait_for_ping(deadline: Instant, mut child: Option<&mut std::process::Child>) -> Result<Option<u32>> {
    let mut delay = Duration::from_millis(20);
    loop {
        if let Some(mut c) = connect()? {
            return Ok(Some(c.ping()?.1));
        }
        if let Some(child) = child.as_deref_mut()
            && let Some(status) = child.try_wait()?
        {
            // Exit 0 means another daemon won the race: it answers shortly.
            if !status.success() {
                bail!(
                    "the daemon exited at start ({status}). Its log ({}):\n{}",
                    crate::output::pretty_path(&log_path()),
                    log_tail(12)
                );
            }
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        std::thread::sleep(delay);
        delay = (delay * 2).min(Duration::from_millis(200));
    }
}

/// The last `lines` lines of the detached daemon's log, indented.
pub fn log_tail(lines: usize) -> String {
    let text = std::fs::read_to_string(log_path()).unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].iter().map(|l| format!("  {l}\n")).collect()
}

/// Make sure a daemon runs; start one if needed.
pub fn start_daemon(no_systemd: bool) -> Result<Started> {
    if let Some(mut c) = connect()? {
        return Ok(Started::AlreadyRunning(c.ping()?.1));
    }
    if !no_systemd && service::systemd_can_start() {
        service::systemctl_ok(&["start", service::UNIT_NAME])?;
        let pid = wait_for_ping(Instant::now() + START_TIMEOUT, None)?.ok_or_else(|| {
            anyhow::anyhow!(
                "systemd started {} but the daemon does not answer; see `journalctl --user -u horalux`",
                service::UNIT_NAME
            )
        })?;
        return Ok(Started::Systemd(pid));
    }
    let mut child = spawn_detached()?;
    let pid = wait_for_ping(Instant::now() + START_TIMEOUT, Some(&mut child))?.ok_or_else(|| {
        anyhow::anyhow!("the daemon does not answer; its log ({}):\n{}", log_path().display(), log_tail(12))
    })?;
    Ok(Started::Detached(pid))
}

fn open_log() -> Result<std::fs::File> {
    let path = log_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    }
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_LOG_BYTES) {
        let _ = std::fs::rename(&path, path.with_extension("log.old"));
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .with_context(|| format!("cannot open {}", path.display()))
}

/// Spawn `horalux daemon` in a new session with its output in the log.
fn spawn_detached() -> Result<std::process::Child> {
    let exe = std::env::current_exe().context("cannot find the horalux binary")?;
    let log = open_log()?;
    let err = log.try_clone()?;
    let mut cmd = Command::new(exe);
    cmd.arg("daemon").stdin(Stdio::null()).stdout(log).stderr(err).current_dir("/");
    // SAFETY: `setsid` is async-signal-safe and touches no memory of the
    // parent; it detaches the daemon from our terminal and process group so
    // closing the terminal does not stop the clock.
    unsafe {
        cmd.pre_exec(|| rustix::process::setsid().map(|_| ()).map_err(std::io::Error::from));
    }
    cmd.spawn().context("cannot start the daemon")
}

/// Ask the daemon to quit and wait until it is gone. Returns its pid, or
/// `None` when none was running.
pub fn stop_daemon() -> Result<Option<u32>> {
    let Some(mut client) = connect()? else { return Ok(None) };
    let pid = client.ping()?.1;
    if service::unit_is_active() {
        service::systemctl_ok(&["stop", service::UNIT_NAME])?;
    } else {
        match client.request(horalux_core::ipc::Request::Quit) {
            Ok(_) | Err(IpcError::Closed) => {}
            Err(e) => return Err(e.into()),
        }
    }
    drop(client);
    let deadline = Instant::now() + Duration::from_secs(5);
    while connect()?.is_some() {
        if Instant::now() >= deadline {
            bail!("the daemon (pid {pid}) did not stop within 5 s");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(Some(pid))
}

/// The last `max` bytes of a file (for `doctor`).
pub fn file_tail(path: &std::path::Path, max: u64) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(max))).ok()?;
    let mut s = String::new();
    f.read_to_string(&mut s).ok()?;
    Some(s)
}
