//! Test harness: runs the real `horalux` binary with the headless backend
//! in a private temporary environment (runtime dir, config, XDG dirs), so
//! tests never touch the machine's real settings or daemon.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use horalux_core::ipc::transport::Client;
use horalux_core::ipc::{Request, Response, StatusInfo};

/// A private environment for one test.
pub struct Env {
    pub dir: PathBuf,
    daemons: Vec<Child>,
}

impl Env {
    pub fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("horalux-it-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir, daemons: Vec::new() }
    }

    pub fn runtime_dir(&self) -> PathBuf {
        self.dir.join("rt")
    }

    pub fn socket(&self) -> PathBuf {
        self.runtime_dir().join("horalux.sock")
    }

    pub fn config_path(&self) -> PathBuf {
        self.dir.join("config/horalux/config.toml")
    }

    pub fn write_config(&self, text: &str) {
        std::fs::create_dir_all(self.config_path().parent().unwrap()).unwrap();
        std::fs::write(self.config_path(), text).unwrap();
    }

    pub fn read_config(&self) -> String {
        std::fs::read_to_string(self.config_path()).unwrap_or_default()
    }

    /// `horalux ARGS` in this environment.
    pub fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_horalux"));
        c.args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.dir.join("home"))
            .env("HORALUX_RUNTIME_DIR", self.runtime_dir())
            .env("HORALUX_CONFIG", self.config_path())
            .env("XDG_CONFIG_HOME", self.dir.join("config"))
            .env("XDG_DATA_HOME", self.dir.join("data"))
            .env("XDG_STATE_HOME", self.dir.join("state"))
            .env("XDG_CACHE_HOME", self.dir.join("cache"))
            .env("HORALUX_BACKEND", "none")
            .env("HORALUX_NO_SYSTEMD", "1")
            .env("NO_COLOR", "1")
            .env("TZ", "UTC")
            .stdin(Stdio::null());
        // Windows programs need to find the system, and their profile.
        #[cfg(windows)]
        c.env("SystemRoot", std::env::var_os("SystemRoot").unwrap())
            .env("TEMP", std::env::temp_dir())
            .env("USERPROFILE", self.dir.join("home"));
        c
    }

    /// Run and return the output, whatever the status.
    pub fn output(&self, args: &[&str]) -> Output {
        self.cmd(args).output().unwrap()
    }

    /// Run, require success, return stdout.
    pub fn run(&self, args: &[&str]) -> String {
        let out = self.output(args);
        assert!(
            out.status.success(),
            "horalux {args:?} failed ({}):\nstdout: {}\nstderr: {}",
            out.status,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// Run, require failure, return stderr.
    pub fn fail(&self, args: &[&str]) -> String {
        let out = self.output(args);
        assert!(
            !out.status.success(),
            "horalux {args:?} should fail: {}",
            String::from_utf8_lossy(&out.stdout)
        );
        String::from_utf8_lossy(&out.stderr).into_owned()
    }

    /// Start `horalux daemon EXTRA...` in the foreground (a child of the
    /// test) and wait until it answers.
    pub fn spawn_daemon(&mut self, extra: &[&str]) -> u32 {
        let mut args = vec!["daemon"];
        args.extend_from_slice(extra);
        let log = std::fs::File::create(self.dir.join(format!("daemon-{}.log", self.daemons.len()))).unwrap();
        let child = self.cmd(&args).stdout(log.try_clone().unwrap()).stderr(log).spawn().unwrap();
        let pid = child.id();
        self.daemons.push(child);
        self.wait_until("the daemon answers", || self.client().is_some());
        pid
    }

    /// The last spawned daemon process.
    pub fn daemon(&mut self) -> &mut Child {
        self.daemons.last_mut().unwrap()
    }

    /// Wait for the last spawned daemon to exit; its status code.
    pub fn wait_daemon_exit(&mut self) -> Option<i32> {
        let child = self.daemons.last_mut().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                return status.code();
            }
            assert!(Instant::now() < deadline, "the daemon did not exit");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn daemon_log(&self, n: usize) -> String {
        std::fs::read_to_string(self.dir.join(format!("daemon-{n}.log"))).unwrap_or_default()
    }

    pub fn client(&self) -> Option<Client> {
        let mut c = Client::connect(&self.socket()).ok()?;
        c.ping().ok()?;
        Some(c)
    }

    pub fn status(&self) -> StatusInfo {
        match self.client().expect("daemon").request(Request::Status).unwrap() {
            Response::Status(s) => *s,
            other => panic!("{other:?}"),
        }
    }

    pub fn wait_until(&self, what: &str, mut cond: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !cond() {
            assert!(Instant::now() < deadline, "timed out waiting until {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Send a signal to process `pid`.
    #[cfg(unix)]
    pub fn signal(pid: u32, sig: rustix::process::Signal) {
        let pid = rustix::process::Pid::from_raw(i32::try_from(pid).unwrap()).unwrap();
        rustix::process::kill_process(pid, sig).unwrap();
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        // Stop daemons started with `start` (detached) and as children.
        let _ = self.cmd(&["stop"]).output();
        for mut child in self.daemons.drain(..) {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// `text` with the `/` that tests write in paths, whatever the system uses.
pub fn slashes(text: &str) -> String {
    text.replace('\\', "/")
}

/// Whether `path` exists.
pub fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}
