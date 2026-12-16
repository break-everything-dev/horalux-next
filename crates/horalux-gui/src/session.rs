//! The settings being edited, independent of egui and of I/O.
//!
//! A [`Session`] holds three configurations:
//!
//! * **saved**: what the daemon (or the config file) has persisted;
//! * **draft**: what the user is editing in the window;
//! * **live**: what the on-screen clock shows right now, i.e. the last draft
//!   sent with `SetConfig { transient: true }`.
//!
//! Edits change the draft. While connected, the draft follows to the screen
//! at most every [`LIVE_DEBOUNCE`] (the first edit after a quiet period opens
//! a window; every edit inside it is folded into one send at its end, so a
//! slider drag updates the clock ten times a second and the final value
//! always arrives). **Apply** flushes and persists, **Revert** puts the saved
//! configuration back on screen, as in KDE System Settings.
//!
//! The session never performs I/O itself: methods return [`Effect`]s, and the
//! application carries them out (requests on the IPC worker, or writing the
//! file in offline mode). That keeps every rule here unit-testable.

mod merge;

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use horalux_core::config::Config;

/// How often, at most, the draft is pushed to the on-screen clock.
pub const LIVE_DEBOUNCE: Duration = Duration::from_millis(100);

/// How many recently sent configurations are remembered to recognise the
/// daemon's `ConfigChanged` echoes of our own changes.
const ECHO_MEMORY: usize = 16;

/// Whether and how the window talks to the daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// Looking for the daemon, or starting it.
    Connecting {
        /// A `horalux start` is in progress.
        starting: bool,
    },
    /// Connected to a running daemon.
    Online {
        /// The daemon's version.
        version: String,
    },
    /// No daemon: edits are saved straight to the configuration file.
    Offline {
        /// Why, for the banner.
        reason: String,
    },
}

/// Something the application must do on the session's behalf.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Show `config` on screen without saving (`SetConfig { transient: true }`).
    Preview(Box<Config>),
    /// Ask the daemon to save its current configuration (`Save`).
    Save,
    /// No daemon: write `config` to the configuration file.
    WriteFile(Box<Config>),
}

/// What happened when the daemon reported a configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    /// It was our own change coming back; nothing to do.
    Echo,
    /// Someone else changed the settings and the window had nothing unsaved:
    /// the window now shows them.
    Followed,
    /// Someone else changed the settings while the window had unsaved
    /// edits: the window now shows the new settings with the user's edits
    /// on top (and puts them back on screen). The user should be told.
    Merged {
        /// Settings changed on both sides (dotted keys); the user's edit won.
        conflicts: Vec<String>,
    },
}

/// The editing session. See the [module docs](self).
#[derive(Debug, Clone)]
pub struct Session {
    saved: Config,
    draft: Config,
    live: Option<Config>,
    live_due: Option<Instant>,
    echoes: VecDeque<Config>,
    saving: Option<Config>,
    link: Link,
}

impl Session {
    /// A session starting from `config` (normally the configuration file),
    /// while the daemon is being looked for.
    pub fn new(config: Config) -> Self {
        Self {
            saved: config.clone(),
            draft: config,
            live: None,
            live_due: None,
            echoes: VecDeque::new(),
            saving: None,
            link: Link::Connecting { starting: false },
        }
    }

    /// The persisted configuration.
    #[cfg(test)]
    pub fn saved(&self) -> &Config {
        &self.saved
    }

    /// The configuration being edited.
    pub fn draft(&self) -> &Config {
        &self.draft
    }

    /// The connection state.
    pub fn link(&self) -> &Link {
        &self.link
    }

    /// Whether the window is connected to the daemon.
    pub fn online(&self) -> bool {
        matches!(self.link, Link::Online { .. })
    }

    /// Whether the draft differs from the saved configuration.
    pub fn is_dirty(&self) -> bool {
        self.draft != self.saved
    }

    /// Whether an Apply is waiting for the daemon's answer.
    pub fn is_saving(&self) -> bool {
        self.saving.is_some()
    }

    /// Whether the on-screen clock differs from the saved configuration (the
    /// live preview is showing unsaved settings).
    pub fn live_differs(&self) -> bool {
        self.live.as_ref().is_some_and(|l| *l != self.saved)
    }

    /// When the next live push is due, for scheduling a repaint.
    pub fn next_deadline(&self) -> Option<Instant> {
        self.live_due
    }

    /// Replace the draft with `config` (normalised first, so the draft never
    /// holds a value the daemon would change). Returns whether it changed.
    pub fn edit(&mut self, mut config: Config, now: Instant) -> bool {
        // Clamping warnings are irrelevant here: the widgets keep values in
        // range, and anything typed is shown as it was clamped.
        let _ = config.normalize();
        if config == self.draft {
            return false;
        }
        self.draft = config;
        self.schedule_live(now);
        true
    }

    /// Change the draft in place with `f`; see [`Session::edit`].
    #[cfg(test)]
    pub fn update(&mut self, now: Instant, f: impl FnOnce(&mut Config)) -> bool {
        let mut next = self.draft.clone();
        f(&mut next);
        self.edit(next, now)
    }

    fn schedule_live(&mut self, now: Instant) {
        if !self.online() {
            return;
        }
        if self.live.as_ref() == Some(&self.draft) {
            // Back to what is on screen already (e.g. a value toggled twice).
            self.live_due = None;
        } else if self.live_due.is_none() {
            self.live_due = Some(now + LIVE_DEBOUNCE);
        }
    }

    /// Call on every frame: the live push, when it is due.
    pub fn poll(&mut self, now: Instant) -> Option<Effect> {
        let due = self.live_due?;
        if now < due {
            return None;
        }
        self.live_due = None;
        self.push_live()
    }

    fn push_live(&mut self) -> Option<Effect> {
        if !self.online() || self.live.as_ref() == Some(&self.draft) {
            return None;
        }
        self.live = Some(self.draft.clone());
        self.remember_echo(self.draft.clone());
        Some(Effect::Preview(Box::new(self.draft.clone())))
    }

    fn remember_echo(&mut self, config: Config) {
        if self.echoes.back() != Some(&config) {
            self.echoes.push_back(config);
        }
        while self.echoes.len() > ECHO_MEMORY {
            self.echoes.pop_front();
        }
    }

    /// **Apply**: persist the draft. Online this flushes the live preview and
    /// asks the daemon to save; offline it asks for the file to be written.
    /// The saved configuration changes once [`Session::save_succeeded`] is
    /// called.
    pub fn apply(&mut self) -> Vec<Effect> {
        if !self.is_dirty() && self.live.as_ref().is_none_or(|l| *l == self.draft) {
            return Vec::new();
        }
        self.saving = Some(self.draft.clone());
        if self.online() {
            self.live_due = None;
            let mut effects: Vec<Effect> = self.push_live().into_iter().collect();
            effects.push(Effect::Save);
            effects
        } else {
            vec![Effect::WriteFile(Box::new(self.draft.clone()))]
        }
    }

    /// The save requested by [`Session::apply`] succeeded. Returns false
    /// when an outside change overtook it (see [`Session::config_event`]).
    pub fn save_succeeded(&mut self) -> bool {
        match self.saving.take() {
            Some(config) => {
                self.saved = config;
                true
            }
            None => false,
        }
    }

    /// The save failed; the draft stays unsaved.
    pub fn save_failed(&mut self) {
        self.saving = None;
    }

    /// **Revert**: drop unsaved edits and put the saved settings back on screen.
    pub fn revert(&mut self) -> Option<Effect> {
        self.draft = self.saved.clone();
        self.live_due = None;
        self.push_live()
    }

    /// **Defaults**: load the default settings into the draft (not applied
    /// until the user presses Apply).
    pub fn load_defaults(&mut self, now: Instant) -> bool {
        self.edit(Config::default(), now)
    }

    /// The window is closing without saving: what restores the screen.
    pub fn discard_on_close(&mut self) -> Option<Effect> {
        self.revert()
    }

    /// The window is closing with nothing unsaved: send any pending push now
    /// so the clock does not keep showing an intermediate value.
    pub fn flush_on_close(&mut self) -> Option<Effect> {
        self.live_due = None;
        self.push_live()
    }

    /// A `horalux start` was launched (or not).
    pub fn set_starting(&mut self, starting: bool) {
        if !self.online() {
            self.link = Link::Connecting { starting };
        }
    }

    /// Connected to a daemon of `version`. Its configuration follows with
    /// [`Session::daemon_config`].
    pub fn connected(&mut self, version: String) {
        self.link = Link::Online { version };
        self.live = None;
        self.echoes.clear();
    }

    /// The daemon is unreachable: keep editing offline.
    pub fn disconnected(&mut self, reason: String) {
        self.link = Link::Offline { reason };
        self.live = None;
        self.live_due = None;
        self.echoes.clear();
        if self.saving.is_some() {
            // The daemon went away before confirming; the user can apply again.
            self.saving = None;
        }
    }

    /// The daemon's configuration, fetched after connecting. With unsaved
    /// edits (made offline), they are kept and pushed to the screen;
    /// otherwise the window shows the daemon's settings.
    pub fn daemon_config(&mut self, config: Config, now: Instant) {
        let dirty = self.is_dirty();
        self.saved = config.clone();
        self.live = Some(config.clone());
        if dirty {
            self.live_due = None;
            self.schedule_live(now);
        } else {
            self.draft = config;
        }
    }

    /// The daemon announced a configuration change (`ConfigChanged`).
    ///
    /// Our own pushes come back as echoes and are ignored. Anything else came
    /// from the command line, a reload or another client, and is what the
    /// daemon has saved and shows: a saved change discards a transient
    /// preview. The window takes it as its new baseline. Unsaved edits are
    /// kept on top of it ([`merge::three_way`]: settings the user did not
    /// touch take the new value) and go back on screen within
    /// [`LIVE_DEBOUNCE`].
    ///
    /// A save still in flight is overtaken: its answer no longer says what
    /// is saved, so it is ignored ([`Session::save_succeeded`] then returns
    /// false) and whatever the merge leaves unsaved stays unsaved.
    pub fn config_event(&mut self, config: Config, now: Instant) -> Incoming {
        if let Some(i) = self.echoes.iter().position(|c| *c == config) {
            self.echoes.drain(..=i);
            return Incoming::Echo;
        }
        if self.live.as_ref() == Some(&config) {
            return Incoming::Echo;
        }
        self.saving = None;
        let had_edits = self.is_dirty();
        let merged = had_edits.then(|| merge::three_way(&self.saved, &self.draft, &config));
        self.saved = config.clone();
        self.live = Some(config.clone());
        self.live_due = None;
        match merged {
            Some(m) if m.config != config => {
                self.draft = m.config;
                self.schedule_live(now);
                Incoming::Merged { conflicts: m.conflicts }
            }
            // No edits, or the edits are exactly what changed elsewhere.
            _ => {
                self.draft = config;
                Incoming::Followed
            }
        }
    }

    /// The daemon answered a transient `SetConfig` with the configuration it
    /// actually applied. If it differs from what we sent (it normalised
    /// something), remember it as an echo and as what is on screen.
    pub fn preview_applied(&mut self, config: Config) {
        if self.live.as_ref() != Some(&config) {
            self.remember_echo(config.clone());
            self.live = Some(config);
        }
    }
}

#[cfg(test)]
mod tests;
