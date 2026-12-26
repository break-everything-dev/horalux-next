//! Talking to the daemon from the CLI, and starting it when needed.
//!
//! [`start_daemon`] uses the systemd user unit when it is installed and a
//! user manager runs (so systemd supervises it), otherwise it spawns
//! `horalux daemon` as a detached process (new session, or without a console
//! on Windows; stdio to `$XDG_STATE_HOME/horalux/daemon.log`). Either way it
//! waits until the daemon answers `Ping`.

use std::io::{Read as _, Seek as _, SeekFrom};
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

/// A daemon that holds the single-instance lock but cannot be reached (its
/// socket is gone and it could not make a new one): its pid.
pub fn unreachable_daemon() -> Option<u32> {
    crate::daemon::instance::lock_holder(&paths::lock_path())
}

fn unreachable_message(pid: u32) -> String {
    format!(
        "a Horalux daemon (pid {pid}) runs but does not answer on {}; stop it with `horalux stop`",
        crate::output::pretty_path(&paths::socket_path())
    )
}

fn wait_for_ping(deadline: Instant, mut child: Option<&mut std::process::Child>) -> Result<Option<u32>> {
    let mut delay = Duration::from_millis(20);
    let mut gave_way: Option<Instant> = None;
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
            gave_way.get_or_insert_with(Instant::now);
        }
        // The other daemon should answer at once; one that holds the lock
        // without a socket never will: say so instead of waiting.
        if gave_way.is_some_and(|t| t.elapsed() >= Duration::from_secs(1))
            && let Some(pid) = unreachable_daemon()
        {
            bail!(unreachable_message(pid));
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
    cmd.arg("daemon").stdin(Stdio::null()).stdout(log).stderr(err);
    detach(&mut cmd);
    cmd.spawn().context("cannot start the daemon")
}

/// Detach the daemon from our terminal and process group, so that closing the
/// terminal does not stop the clock.
#[cfg(unix)]
fn detach(cmd: &mut Command) {
    use std::os::unix::process::CommandExt as _;
    cmd.current_dir("/");
    // SAFETY: `setsid` is async-signal-safe and touches no memory of the
    // parent.
    unsafe {
        cmd.pre_exec(|| rustix::process::setsid().map(|_| ()).map_err(std::io::Error::from));
    }
}

/// Start the daemon without a console window, and not as a part of ours.
#[cfg(windows)]
fn detach(cmd: &mut Command) {
    use std::os::windows::process::CommandExt as _;
    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
    use windows_sys::Win32::System::Console::{
        GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };
    use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS};
    // A new process gets every inheritable handle, also those it is not told
    // about. With ours, a program that reads our output through a pipe would
    // wait for the daemon to end.
    for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: handles owned by the process, or none (then this fails).
        unsafe { SetHandleInformation(GetStdHandle(which), HANDLE_FLAG_INHERIT, 0) };
    }
    // Not the folder we happen to be in, which could not be deleted meanwhile:
    // the program's own cannot be anyway while it runs.
    if let Some(dir) = std::path::Path::new(cmd.get_program()).parent().map(std::path::Path::to_owned) {
        cmd.current_dir(dir);
    }
    cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
}

/// Ask the daemon to quit and wait until it is gone. Returns its pid, or
/// `None` when none was running.
///
/// When the last changes could not be saved, the daemon still stops and
/// this returns the error that says so.
pub fn stop_daemon() -> Result<Option<u32>> {
    use horalux_core::ipc::Request;
    let Some(mut client) = connect()? else { return stop_unreachable() };
    let pid = client.ping()?.1;
    let mut unsaved = None;
    if service::unit_is_active() {
        // Save first: systemd's SIGTERM could not tell us that saving failed.
        if let Err(IpcError::Remote { message, .. }) = client.request(Request::Save) {
            unsaved = Some(format!("the clock stopped, but the last changes could not be saved: {message}"));
        }
        service::systemctl_ok(&["stop", service::UNIT_NAME])?;
    } else {
        match client.request(Request::Quit) {
            Ok(_) | Err(IpcError::Closed) => {}
            Err(IpcError::Remote { message, .. }) => unsaved = Some(message),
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
    if let Some(message) = unsaved {
        bail!(message);
    }
    Ok(Some(pid))
}

/// No socket answers, but a daemon may still hold the lock: ask it to stop
/// with a signal (it saves and exits as usual).
fn stop_unreachable() -> Result<Option<u32>> {
    let Some(pid) = unreachable_daemon() else { return Ok(None) };
    terminate(pid)?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while unreachable_daemon().is_some() {
        if Instant::now() >= deadline {
            bail!("the daemon (pid {pid}) did not stop within 5 s");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(Some(pid))
}

#[cfg(unix)]
fn terminate(pid: u32) -> Result<()> {
    let target = i32::try_from(pid).ok().and_then(rustix::process::Pid::from_raw);
    let target = target.ok_or_else(|| anyhow::anyhow!("the lock file names no valid pid ({pid})"))?;
    rustix::process::kill_process(target, rustix::process::Signal::TERM)
        .with_context(|| format!("cannot stop the daemon (pid {pid})"))
}

#[cfg(windows)]
fn terminate(pid: u32) -> Result<()> {
    if !horalux_platform::system::stop_daemon(pid) {
        bail!("cannot reach the daemon (pid {pid}); end horalux.exe in the Task Manager");
    }
    Ok(())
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
