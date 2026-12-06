#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

#[cfg(target_arch = "wasm32")]
use crate::connection::ConnectionState;
use crate::ui::StatusBar;

/// How long a started recording is waited for before following it gives up:
/// the bridge may be streaming somewhere other than this viewer.
#[cfg(not(target_arch = "wasm32"))]
const FOLLOW_PATIENCE: std::time::Duration = std::time::Duration::from_secs(30);

/// Top-level eframe application that wraps [`re_viewer::App`] with a Rewire status bar and,
/// natively, the Bridges panel.
pub struct RewireApp {
    rerun_app: re_viewer::App,
    start_time: Instant,
    #[cfg(not(target_arch = "wasm32"))]
    link: crate::connection::RelayLink,
    #[cfg(not(target_arch = "wasm32"))]
    native: Native,
}

/// What only the native viewer carries.
#[cfg(not(target_arch = "wasm32"))]
struct Native {
    bridges: crate::bridge::Bridges,
    panel: crate::bridge::BridgesPanel,
    commands: re_viewer_context::CommandSender,
    /// A recording a bridge started from here, waited for until it arrives.
    following: Option<(String, Instant)>,
}

impl RewireApp {
    /// Creates a new native viewer observing the given relay link and driving `bridges`.
    ///
    /// `commands` must be the sender of the channel `rerun_app` was built with, so the
    /// Bridges panel can switch to a recording a bridge starts.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new(
        rerun_app: re_viewer::App,
        link: crate::connection::RelayLink,
        bridges: crate::bridge::Bridges,
        commands: re_viewer_context::CommandSender,
    ) -> Self {
        Self {
            rerun_app,
            start_time: Instant::now(),
            link,
            native: Native {
                bridges,
                panel: crate::bridge::BridgesPanel::default(),
                commands,
                following: None,
            },
        }
    }

    /// Creates a new WASM viewer (no relay link).
    #[cfg(target_arch = "wasm32")]
    pub fn new(rerun_app: re_viewer::App) -> Self {
        Self {
            rerun_app,
            start_time: Instant::now(),
        }
    }

    /// Bring the bridges up to date, and switch to a recording a bridge started from here
    /// once it arrives, when following is on.
    #[cfg(not(target_arch = "wasm32"))]
    fn update_bridges(&mut self) {
        use re_viewer_context::SystemCommandSender as _;

        let heartbeats = self
            .link
            .fleet()
            .map(|fleet| fleet.bridges)
            .unwrap_or_default();
        let native = &mut self.native;
        let started = native.bridges.update(&heartbeats);
        if native.bridges.follow {
            if let Some(id) = started.into_iter().last() {
                native.following = Some((id, Instant::now()));
            }
        }

        let Some((id, since)) = native.following.clone() else {
            return;
        };
        if since.elapsed() > FOLLOW_PATIENCE {
            re_log::debug!("Stopped waiting for recording {id} to arrive");
            native.following = None;
            return;
        }
        let arrived = self
            .rerun_app
            .store_hub()
            .store_bundle()
            .recordings()
            .find(|db| db.store_id().recording_id().as_str() == id)
            .map(|db| db.store_id().clone());
        if let Some(store_id) = arrived {
            native
                .commands
                .send_system(re_viewer_context::SystemCommand::SetRoute(
                    re_viewer_context::Route::LocalRecording {
                        recording_id: store_id,
                    },
                ));
            native.following = None;
        }
    }
}

impl eframe::App for RewireApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.rerun_app.save(storage);
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
        #[cfg(not(target_arch = "wasm32"))]
        self.update_bridges();
        self.rerun_app.logic(ctx, frame);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let db = self.rerun_app.recording_db();

        #[cfg(not(target_arch = "wasm32"))]
        let (state, fleet) = (self.link.state(), self.link.fleet());
        #[cfg(target_arch = "wasm32")]
        let (state, fleet) = (ConnectionState::Connecting, None);

        let status = StatusBar::new(db, state, fleet, self.start_time.elapsed());

        #[cfg(not(target_arch = "wasm32"))]
        let mut toggles = crate::ui::PanelToggles {
            bridges: Some(&mut self.native.panel.open),
        };
        #[cfg(target_arch = "wasm32")]
        let mut toggles = crate::ui::PanelToggles { bridges: None };

        egui::Panel::bottom("rewire_status_bar")
            .exact_size(24.0)
            .show(ui, |ui| {
                status.render(ui, &mut toggles);
            });

        #[cfg(not(target_arch = "wasm32"))]
        self.native.panel.show(ui, &mut self.native.bridges);

        self.rerun_app.ui(ui, frame);
    }
}
