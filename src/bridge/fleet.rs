//! Every bridge the viewer knows of, and the signals sent to them.
//!
//! Bridges on this machine come from the registry and get a control link.
//! Bridges elsewhere are known only from the relay's heartbeats: the viewer
//! shows them, but cannot control them, since a control endpoint listens on
//! loopback.
//!
//! A bridge is started and stopped on its command line. From here a bridge's
//! output can be paused and resumed, its recording rotated, and the topics it
//! streams changed, one bridge at a time: the *focus*, the bridge chosen in the
//! panel, takes every signal and edit.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::time::Duration;

use rewire_extras::proto::v3 as pb;

use super::link::{BridgeLink, Done, LinkState, Outcome};
use super::registry::{self, RegistryEntry};

/// How often the registry directory is reread.
const SCAN_INTERVAL: Duration = Duration::from_secs(1);

/// A signal, sent to the focused bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    /// Stop sending the bridge's messages to its output.
    Pause,
    /// Send them again.
    Resume,
    /// Rotate the output onto a fresh recording.
    NewRecording,
}

impl Signal {
    /// Every signal, in button order.
    pub const ALL: [Self; 3] = [Self::Pause, Self::Resume, Self::NewRecording];

    /// What a button calls it.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Pause => "Pause",
            Self::Resume => "Resume",
            Self::NewRecording => "New recording",
        }
    }

    /// What hovering its button says.
    #[must_use]
    pub fn hover(self) -> &'static str {
        match self {
            Self::Pause => {
                "Stop sending this bridge's messages to its output, leaving a gap in the recording"
            }
            Self::Resume => "Send this bridge's messages to its output again",
            Self::NewRecording => "Rotate this bridge's output onto a fresh recording",
        }
    }

    /// Why the signal does not apply to a bridge in `state`, or `None` when
    /// it does.
    #[must_use]
    pub fn refusal(self, state: &LinkState) -> Option<&'static str> {
        if !state.controllable() {
            return Some("cannot be controlled from here");
        }
        let run = state.run_state();
        match self {
            Self::Pause => (run != Some(pb::RunState::Streaming)).then_some("is already paused"),
            Self::Resume => (run != Some(pb::RunState::Paused)).then_some("is not paused"),
            Self::NewRecording => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteBridge {
    /// Its name.
    pub bridge_id: String,
    /// Whether it says it is streaming.
    pub active: bool,
}

/// Every bridge the viewer knows of.
pub struct Bridges {
    runtime: tokio::runtime::Handle,
    egui: egui::Context,
    scanned: Arc<Mutex<Vec<RegistryEntry>>>,
    scanner: tokio::task::JoinHandle<()>,
    links: BTreeMap<String, BridgeLink>,
    remote: Vec<RemoteBridge>,
    outcomes: mpsc::Receiver<Outcome>,
    outcome_tx: mpsc::Sender<Outcome>,
    /// The chosen bridge: where signals and edits go. Set it with [`choose`](Self::choose).
    pub focus: Option<String>,
    /// The bridge the user last chose, while it is gone. A bridge restarted
    /// under the same name takes the focus back, unless another was chosen
    /// in the meantime.
    chosen_gone: Option<String>,
    /// Switch to a recording a bridge rotates to from this viewer.
    pub follow: bool,
}

impl Drop for Bridges {
    fn drop(&mut self) {
        self.scanner.abort();
    }
}

impl Bridges {
    /// Start watching the registry in `dir`.
    #[must_use]
    pub fn new(runtime: &tokio::runtime::Handle, egui: egui::Context, dir: PathBuf) -> Self {
        let scanned = Arc::new(Mutex::new(Vec::new()));
        let scanner = runtime.spawn(scan(dir, Arc::clone(&scanned), egui.clone()));
        let (outcome_tx, outcomes) = mpsc::channel();
        Self {
            runtime: runtime.clone(),
            egui,
            scanned,
            scanner,
            links: BTreeMap::new(),
            remote: Vec::new(),
            outcomes,
            outcome_tx,
            focus: None,
            chosen_gone: None,
            follow: false,
        }
    }

    /// Bring the links in line with the registry and the relay, and report
    /// finished requests. Returns the recordings rotated to, for following.
    pub fn update(&mut self, heartbeats: &[(String, bool)]) -> Vec<String> {
        let scanned = self
            .scanned
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        self.sync(scanned);

        self.remote = heartbeats
            .iter()
            .filter(|(id, _)| !self.links.contains_key(id))
            .map(|(id, active)| RemoteBridge {
                bridge_id: id.clone(),
                active: *active,
            })
            .collect();

        let mut started = Vec::new();
        while let Ok(outcome) = self.outcomes.try_recv() {
            report(&outcome);
            if let Ok(Done::Recording(id)) = &outcome.result {
                if !id.is_empty() {
                    started.push(id.clone());
                }
            }
        }
        started
    }

    fn sync(&mut self, scanned: Vec<RegistryEntry>) {
        let keys: BTreeSet<String> = scanned.iter().map(RegistryEntry::key).collect();
        self.links.retain(|key, _| keys.contains(key));
        for entry in scanned {
            let key = entry.key();
            // A bridge restarted under the same name is a new process on a
            // new port, so its old link would dial nothing.
            let stale = self
                .links
                .get(&key)
                .is_some_and(|link| link.entry().pid != entry.pid);
            if stale || !self.links.contains_key(&key) {
                let link = BridgeLink::open(
                    entry,
                    &self.runtime,
                    self.egui.clone(),
                    self.outcome_tx.clone(),
                );
                self.links.insert(key, link);
            }
        }
        let known = |key: &String| self.links.contains_key(key);
        if let Some(key) = self.focus.take_if(|key| !known(key)) {
            self.chosen_gone = Some(key);
        }
        if let Some(key) = self.chosen_gone.take_if(|key| known(key)) {
            self.focus = Some(key);
        }
        if self.focus.is_none() {
            self.focus = self.links.keys().next().cloned();
        }
    }

    /// Focus `key`: the user chose it.
    pub fn choose(&mut self, key: String) {
        self.chosen_gone = None;
        self.focus = Some(key);
    }

    /// The bridges on this machine, by name.
    pub fn links(&self) -> impl Iterator<Item = (&String, &BridgeLink)> {
        self.links.iter()
    }

    /// One bridge on this machine.
    #[must_use]
    pub fn link(&self, key: &str) -> Option<&BridgeLink> {
        self.links.get(key)
    }

    /// Bridges known only from the relay.
    #[must_use]
    pub fn remote(&self) -> &[RemoteBridge] {
        &self.remote
    }

    /// Whether no bridge is known at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.links.is_empty() && self.remote.is_empty()
    }

    /// Send `signal` to one bridge.
    pub fn send(&self, key: &str, signal: Signal) {
        let Some(link) = self.links.get(key) else {
            return;
        };
        match signal {
            Signal::Pause => link.pause(),
            Signal::Resume => link.resume(),
            Signal::NewRecording => link.new_recording(),
        }
    }
}

/// Raise a finished request as a notification, worded for a person.
fn report(outcome: &Outcome) {
    let Outcome {
        bridge,
        action,
        result,
    } = outcome;
    match result {
        Ok(Done::Quiet) => {}
        Ok(Done::Said(said)) => {
            re_log::info!(target: "rerun::bridges", "{bridge}: {action}: {said}")
        }
        Ok(Done::Recording(id)) => {
            re_log::info!(target: "rerun::bridges", "{bridge}: {action}: recording {id}");
        }
        Err(reason) => {
            re_log::warn!(target: "rerun::bridges", "{bridge}: {action} failed: {reason}")
        }
    }
}

/// Reread the registry until the fleet is dropped. Off the UI thread, since
/// the temp dir it falls back to can hold a great many files.
async fn scan(dir: PathBuf, scanned: Arc<Mutex<Vec<RegistryEntry>>>, egui: egui::Context) {
    loop {
        let dir_for_scan = dir.clone();
        if let Ok(entries) =
            tokio::task::spawn_blocking(move || registry::scan(&dir_for_scan)).await
        {
            let mut current = scanned.lock().unwrap_or_else(PoisonError::into_inner);
            if *current != entries {
                *current = entries;
                egui.request_repaint();
            }
        }
        tokio::time::sleep(SCAN_INTERVAL).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::link::Reach;

    fn connected(run: pb::RunState) -> LinkState {
        LinkState {
            reach: Reach::Connected,
            info: Some(pb::BridgeInfo::default()),
            snapshot: Some(pb::BridgeSnapshot {
                state: run.into(),
                ..pb::BridgeSnapshot::default()
            }),
            ..LinkState::default()
        }
    }

    #[test]
    fn a_bridge_that_reports_nothing_takes_no_signal() {
        let mut state = connected(pb::RunState::Streaming);
        state.snapshot = None;
        for signal in Signal::ALL {
            assert!(signal.refusal(&state).is_some(), "{signal:?}");
        }
    }

    #[test]
    fn pause_and_resume_each_need_the_other_state() {
        let streaming = connected(pb::RunState::Streaming);
        let paused = connected(pb::RunState::Paused);
        assert_eq!(Signal::Pause.refusal(&streaming), None);
        assert!(Signal::Pause.refusal(&paused).is_some());
        assert_eq!(Signal::Resume.refusal(&paused), None);
        assert!(Signal::Resume.refusal(&streaming).is_some());
    }

    #[test]
    fn a_recording_rotates_paused_or_not() {
        assert_eq!(
            Signal::NewRecording.refusal(&connected(pb::RunState::Streaming)),
            None
        );
        assert_eq!(
            Signal::NewRecording.refusal(&connected(pb::RunState::Paused)),
            None
        );
    }

    #[test]
    fn an_unreachable_bridge_takes_no_signal() {
        let mut state = connected(pb::RunState::Streaming);
        state.reach = Reach::Lost("gone".to_owned());
        assert!(Signal::Pause.refusal(&state).is_some());
    }

    fn entry(name: &str, pid: u32) -> RegistryEntry {
        RegistryEntry {
            pid,
            bridge_id: name.to_owned(),
            endpoint: "http://127.0.0.1:9".to_owned(),
            app_id: String::new(),
            recording_id: String::new(),
            started_at: String::new(),
            version: String::new(),
        }
    }

    #[test]
    fn a_restarted_bridge_takes_its_focus_back_unless_another_was_chosen() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let dir = std::env::temp_dir().join("rewire-viewer-fleet-test-none");
        let mut bridges = Bridges::new(runtime.handle(), egui::Context::default(), dir);
        let _guard = runtime.enter();

        bridges.sync(vec![entry("Alpha", 1), entry("arm", 2)]);
        bridges.choose("arm".to_owned());

        bridges.sync(vec![entry("Alpha", 1)]);
        assert_eq!(
            bridges.focus.as_deref(),
            Some("Alpha"),
            "falls back while it is gone"
        );
        bridges.sync(vec![entry("Alpha", 1), entry("arm", 3)]);
        assert_eq!(
            bridges.focus.as_deref(),
            Some("arm"),
            "and comes back with it"
        );

        bridges.sync(vec![entry("Alpha", 1)]);
        bridges.choose("Alpha".to_owned());
        bridges.sync(vec![entry("Alpha", 1), entry("arm", 4)]);
        assert_eq!(
            bridges.focus.as_deref(),
            Some("Alpha"),
            "a choice made meanwhile stands"
        );
    }
}
