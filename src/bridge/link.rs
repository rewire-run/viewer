//! One bridge's control link: what the bridge says it is and how it stands,
//! kept current, plus the requests a viewer sends it.
//!
//! A supervisor task dials the bridge's control endpoint, asks who it is, then
//! follows its snapshot and log streams until the connection drops, and dials
//! again with backoff. The UI reads the latest state each frame and never
//! waits on the network: every request runs as its own task and reports its
//! outcome on a channel the fleet drains.

use std::collections::VecDeque;
use std::future::Future;
use std::sync::{mpsc, Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rewire_extras::proto::v3 as pb;
use rewire_extras::proto::v3::bridge_service_client::BridgeServiceClient;
use tokio_stream::StreamExt as _;
use tonic::transport::{Channel, Endpoint};

use super::registry::Announcement;

/// Log records kept per bridge.
const LOG_CAPACITY: usize = 1000;
/// Records asked for when a log stream opens.
const LOG_BACKLOG: u32 = 500;
const BACKOFF_MIN: Duration = Duration::from_millis(500);
const BACKOFF_MAX: Duration = Duration::from_secs(5);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// How often a connected link checks the bridge still answers. The streams
/// alone cannot tell: a bridge that publishes no log and takes no direction
/// sends nothing on either.
const PING_INTERVAL: Duration = Duration::from_secs(2);

type Client = BridgeServiceClient<Channel>;

/// Whether the viewer can reach the bridge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reach {
    /// Dialing for the first time.
    Connecting,
    /// Connected and answering.
    Connected,
    /// Not answering, with why. Redialing.
    Lost(String),
}

/// What a finished request reports.
#[derive(Debug, Clone)]
pub struct Outcome {
    /// The bridge it went to.
    pub bridge: String,
    /// What was asked, e.g. `Start`.
    pub action: &'static str,
    /// What came back.
    pub result: Result<Done, String>,
}

impl Outcome {
    /// Raise this as a notification, worded for a person.
    pub fn report(&self) {
        let Self {
            bridge,
            action,
            result,
        } = self;
        match result {
            Ok(Done::Quiet) => {}
            Ok(Done::Said(said)) => {
                re_log::info!(target: "rerun::bridges", "{bridge}: {action}: {said}");
            }
            Ok(Done::Recording(id)) => {
                re_log::info!(target: "rerun::bridges", "{bridge}: {action}: recording {id}");
            }
            Err(reason) => {
                re_log::warn!(target: "rerun::bridges", "{bridge}: {action} failed: {reason}");
            }
        }
    }
}

/// What a request that worked produced.
#[derive(Debug, Clone)]
pub enum Done {
    /// A sentence for a person.
    Said(String),
    /// A recording began, under this id.
    Recording(String),
    /// Worked, with nothing worth saying.
    Quiet,
}

/// The latest of everything the link has heard.
#[derive(Debug, Clone)]
pub struct LinkState {
    /// Whether the bridge answers.
    pub reach: Reach,
    /// Who the bridge says it is, once it has said.
    pub info: Option<pb::BridgeInfo>,
    /// How it stands, for a bridge that reports it.
    pub snapshot: Option<pb::BridgeSnapshot>,
    /// Its log, oldest first.
    pub logs: VecDeque<pb::LogRecord>,
    /// Requests sent and not yet answered.
    pub busy: usize,
}

impl Default for LinkState {
    fn default() -> Self {
        Self {
            reach: Reach::Connecting,
            info: None,
            snapshot: None,
            logs: VecDeque::new(),
            busy: 0,
        }
    }
}

impl LinkState {
    /// Whether the bridge takes control: reachable, and reporting how it
    /// stands. A bridge from before the control protocol reports nothing and
    /// is shown read-only.
    #[must_use]
    pub fn controllable(&self) -> bool {
        self.reach == Reach::Connected && self.snapshot.is_some()
    }

    /// Whether the output is streaming or paused, when the bridge says.
    #[must_use]
    pub fn run_state(&self) -> Option<pb::RunState> {
        self.snapshot.as_ref().map(pb::BridgeSnapshot::state)
    }

    /// How many topics are selected.
    #[must_use]
    pub fn selected(&self) -> usize {
        self.snapshot.as_ref().map_or(0, |snapshot| {
            snapshot
                .topics
                .iter()
                .filter(|topic| topic.selected)
                .count()
        })
    }
}

/// Shared between the link's tasks and the UI.
struct Shared {
    state: Mutex<LinkState>,
    client: Mutex<Option<Client>>,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, LinkState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn client(&self) -> Option<Client> {
        self.client
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set_client(&self, client: Option<Client>) {
        *self.client.lock().unwrap_or_else(PoisonError::into_inner) = client;
    }
}

/// A link to one bridge. Dropping it stops the link.
pub struct BridgeLink {
    entry: Announcement,
    shared: Arc<Shared>,
    outcomes: mpsc::Sender<Outcome>,
    runtime: tokio::runtime::Handle,
    egui: egui::Context,
    supervisor: tokio::task::JoinHandle<()>,
}

impl Drop for BridgeLink {
    fn drop(&mut self) {
        self.supervisor.abort();
    }
}

impl BridgeLink {
    /// Start linking to the bridge `entry` announced.
    #[must_use]
    pub fn open(
        entry: Announcement,
        runtime: &tokio::runtime::Handle,
        egui: egui::Context,
        outcomes: mpsc::Sender<Outcome>,
    ) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(LinkState::default()),
            client: Mutex::new(None),
        });
        let supervisor = runtime.spawn(
            Supervisor {
                endpoint: entry.endpoint.clone(),
                shared: Arc::clone(&shared),
                egui: egui.clone(),
            }
            .run(),
        );
        Self {
            entry,
            shared,
            outcomes,
            runtime: runtime.clone(),
            egui,
            supervisor,
        }
    }

    /// The announcement this link was opened from.
    #[must_use]
    pub fn entry(&self) -> &Announcement {
        &self.entry
    }

    /// A copy of the latest state.
    #[must_use]
    pub fn state(&self) -> LinkState {
        self.shared.state().clone()
    }

    /// Look at the latest state without copying it, log and all.
    pub fn read<R>(&self, look: impl FnOnce(&LinkState) -> R) -> R {
        look(&self.shared.state())
    }

    /// Run `call` against the bridge, reporting its outcome as `action`.
    fn request<F, Fut>(&self, action: &'static str, call: F)
    where
        F: FnOnce(Client) -> Fut + Send + 'static,
        Fut: Future<Output = Result<Done, tonic::Status>> + Send,
    {
        let bridge = self.entry.key();
        let shared = Arc::clone(&self.shared);
        let outcomes = self.outcomes.clone();
        let egui = self.egui.clone();
        let Some(client) = shared.client() else {
            let _ = outcomes.send(Outcome {
                bridge,
                action,
                result: Err("the bridge is not connected".to_owned()),
            });
            return;
        };
        shared.state().busy += 1;
        egui.request_repaint();
        self.runtime.spawn(async move {
            let result = call(client).await.map_err(|status| describe(&status));
            {
                let mut state = shared.state();
                state.busy = state.busy.saturating_sub(1);
            }
            let _ = outcomes.send(Outcome {
                bridge,
                action,
                result,
            });
            egui.request_repaint();
        });
    }

    /// Stop sending messages to the output. Subscriptions stay up.
    pub fn pause(&self) {
        self.request("Pause", |mut client| async move {
            client.pause_output(pb::PauseOutputRequest {}).await?;
            Ok(Done::Quiet)
        });
    }

    /// Send messages to the output again.
    pub fn resume(&self) {
        self.request("Resume", |mut client| async move {
            client.resume_output(pb::ResumeOutputRequest {}).await?;
            Ok(Done::Quiet)
        });
    }

    /// Rotate the output onto a fresh recording.
    pub fn new_recording(&self) {
        self.request("New recording", |mut client| async move {
            let id = client
                .new_recording(pb::NewRecordingRequest {
                    app_id: None,
                    recording_id: None,
                })
                .await?
                .into_inner()
                .recording_id;
            Ok(Done::Recording(id))
        });
    }

    /// Change which topics stream.
    pub fn set_selection(&self, request: pb::SetSelectionRequest) {
        self.request("Select", move |mut client| async move {
            let outcomes = client.set_selection(request).await?.into_inner().outcomes;
            let refused: Vec<&str> = outcomes
                .iter()
                .filter(|outcome| outcome.error.is_some())
                .map(|outcome| outcome.topic.as_str())
                .collect();
            if refused.is_empty() {
                Ok(Done::Quiet)
            } else {
                Ok(Done::Said(format!(
                    "could not bridge {}",
                    refused.join(", ")
                )))
            }
        });
    }
}

/// A status as a person reads it. The bridge already phrases its refusals
/// for one, so the message is used as it comes.
fn describe(status: &tonic::Status) -> String {
    match status.code() {
        tonic::Code::Unavailable => "the bridge is not answering".to_owned(),
        tonic::Code::Unimplemented => {
            "this bridge is too old to be controlled from a viewer; upgrade it".to_owned()
        }
        _ if status.message().is_empty() => status.code().description().to_owned(),
        _ => status.message().to_owned(),
    }
}

/// Dial, follow, and dial again, until the link is dropped.
/// Keeps one link connected: dials the bridge, follows it while it answers,
/// and redials with backoff when it stops.
struct Supervisor {
    endpoint: String,
    shared: Arc<Shared>,
    egui: egui::Context,
}

impl Supervisor {
    /// Run until the task is aborted.
    async fn run(self) {
        let mut backoff = BACKOFF_MIN;
        loop {
            let reason = match self.connect().await {
                Ok(client) => {
                    backoff = BACKOFF_MIN;
                    self.follow(client).await
                }
                Err(reason) => reason,
            };
            self.shared.set_client(None);
            {
                let mut state = self.shared.state();
                state.reach = Reach::Lost(reason);
                state.busy = 0;
            }
            self.egui.request_repaint();
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(BACKOFF_MAX);
        }
    }

    async fn connect(&self) -> Result<Client, String> {
        let endpoint = &self.endpoint;
        let channel = Endpoint::from_shared(endpoint.clone())
            .map_err(|error| format!("bad endpoint `{endpoint}`: {error}"))?
            .connect_timeout(CONNECT_TIMEOUT)
            .connect()
            .await
            .map_err(|_| "the bridge is not answering".to_owned())?;
        Ok(BridgeServiceClient::new(channel))
    }

    /// Follow a connected bridge until it stops answering, returning why.
    async fn follow(&self, mut client: Client) -> String {
        let shared = &self.shared;
        let egui = &self.egui;
        let info = match client.get_bridge_info(pb::GetBridgeInfoRequest {}).await {
            Ok(info) => info.into_inner(),
            // A bridge from before the control protocol still lists its topics.
            // It is shown read-only.
            Err(status) if status.code() == tonic::Code::Unimplemented => pb::BridgeInfo::default(),
            Err(status) => return describe(&status),
        };
        {
            let mut state = shared.state();
            state.reach = Reach::Connected;
            state.info = Some(info);
            state.snapshot = None;
            // The log is reopened with a backlog, which would repeat what is kept.
            state.logs.clear();
        }
        shared.set_client(Some(client.clone()));
        egui.request_repaint();

        let snapshots = {
            let mut client = client.clone();
            async move {
                let mut stream = match client.watch_bridge(pb::WatchBridgeRequest {}).await {
                    Ok(stream) => stream.into_inner(),
                    // Too old to report how it stands, or not willing to: shown
                    // read-only rather than lost.
                    Err(status)
                        if matches!(
                            status.code(),
                            tonic::Code::Unimplemented | tonic::Code::FailedPrecondition
                        ) =>
                    {
                        return std::future::pending().await;
                    }
                    Err(status) => return describe(&status),
                };
                while let Some(next) = stream.next().await {
                    match next {
                        Ok(snapshot) => {
                            shared.state().snapshot = Some(snapshot);
                            egui.request_repaint();
                        }
                        Err(status) => return describe(&status),
                    }
                }
                "the bridge closed its snapshot stream".to_owned()
            }
        };

        let logs = {
            let mut client = client.clone();
            async move {
                let mut stream = match client
                    .watch_logs(pb::WatchLogsRequest {
                        backlog: LOG_BACKLOG,
                    })
                    .await
                {
                    Ok(stream) => stream.into_inner(),
                    // A bridge that publishes no log is not a lost one.
                    Err(_) => return std::future::pending().await,
                };
                while let Some(Ok(record)) = stream.next().await {
                    let mut state = shared.state();
                    if state.logs.len() == LOG_CAPACITY {
                        state.logs.pop_front();
                    }
                    state.logs.push_back(record);
                    drop(state);
                    egui.request_repaint();
                }
                std::future::pending().await
            }
        };

        let ping = async move {
            loop {
                tokio::time::sleep(PING_INTERVAL).await;
                if let Err(status) = client.get_bridge_info(pb::GetBridgeInfoRequest {}).await {
                    if status.code() != tonic::Code::Unimplemented {
                        return describe(&status);
                    }
                }
            }
        };

        tokio::select! {
            reason = snapshots => reason,
            reason = logs => reason,
            reason = ping => reason,
        }
    }
}
