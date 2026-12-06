//! The focused bridge's sections: what it is, its topics, where its output
//! goes, its rate caps and how it joins the graph.
//!
//! The command line decides everything but the topics and the pause, so those
//! two are the only controls here; the rest is shown as it was set. Drawing
//! never touches the network: [`Sections`] queues [`Action`]s, which the panel
//! applies once the frame's UI is done.

use egui::NumExt as _;
use re_ui::list_item::{LabelContent, ListItemContentButtonsExt as _, PropertyContent};
use re_ui::{icons, ButtonExt as _, UiExt as _};
use rewire_extras::proto::v3 as pb;

use super::fleet::Signal;
use super::format;
use super::link::{LinkState, Reach};

/// Vertical space between form rows. The panel zeroes it for its list items, and
/// rows stacked with none touch.
const FORM_SPACING: f32 = 4.0;

/// What a section asks for, applied after the frame is drawn.
#[derive(Debug, Clone)]
pub enum Action {
    /// Change the bridge's topic selection.
    Select(pb::SetSelectionRequest),
    /// Send one signal to this bridge.
    Send(Signal),
}

/// One bridge's sections for one frame: what they draw from, read once, and
/// the actions they queue.
pub struct Sections<'a> {
    key: &'a str,
    state: &'a LinkState,
    endpoint: &'a str,
    actions: Vec<Action>,
}

impl<'a> Sections<'a> {
    /// The sections for the bridge `key`, in `state`, reached at `endpoint`.
    #[must_use]
    pub fn new(key: &'a str, state: &'a LinkState, endpoint: &'a str) -> Self {
        Self {
            key,
            state,
            endpoint,
            actions: Vec::new(),
        }
    }

    /// What the sections asked for this frame.
    #[must_use]
    pub fn into_actions(self) -> Vec<Action> {
        self.actions
    }

    /// The bridge's controls: Pause or Resume, whichever applies, and New
    /// recording. Disabled, with why, when the bridge cannot be controlled.
    pub fn controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            self.signals(ui, false);
        });
        let state = self.state;
        if state.run_state() == Some(pb::RunState::Paused) && state.controllable() {
            ui.add_space(6.0);
            ui.warning_label("Paused: messages are dropped before the output. Rates still show.");
        }
    }

    /// A button for each signal that applies, in the layout it is called in.
    fn signals(&mut self, ui: &mut egui::Ui, icons_only: bool) {
        let state = self.state;
        let toggle = if state.run_state() == Some(pb::RunState::Paused) {
            Signal::Resume
        } else {
            Signal::Pause
        };
        for signal in [toggle, Signal::NewRecording] {
            let refusal = signal.refusal(state);
            let response = ui.add_enabled(refusal.is_none(), signal.button(icons_only));
            let response = match refusal {
                Some(reason) => response.on_disabled_hover_text(format!("{} {reason}", self.key)),
                None => response.on_hover_text(signal.hover()),
            };
            if response.clicked() {
                self.actions.push(Action::Send(signal));
            }
        }
    }

    /// The closed panel's share of the bridge: how it stands, as a dot, and
    /// its controls as icons, laid out down the rail.
    pub fn rail(&mut self, ui: &mut egui::Ui) {
        let (word, color) = self.state.standing(ui);
        let side = ui.text_style_height(&egui::TextStyle::Body);
        let (rect, response) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
        format::dot(ui, rect, color);
        response.on_hover_text(format!("{}: {word}", self.key));
        self.signals(ui, true);
    }

    /// Every section, in order.
    pub fn show(&mut self, ui: &mut egui::Ui, topic_filter: &mut String) {
        self.overview(ui);
        let state = self.state;
        let Some(snapshot) = state.snapshot.as_ref().filter(|_| state.controllable()) else {
            return;
        };
        self.topics(ui, snapshot, topic_filter);
        output(ui, snapshot);
        throttles(ui, snapshot);
        connection(ui, snapshot);
    }

    fn overview(&self, ui: &mut egui::Ui) {
        let state = self.state;
        ui.section_collapsing_header("Overview")
            .with_help_text(
                "Who the focused bridge is and how it stands. It was started on its command \
                 line, which is also the only place to stop it.",
            )
            .show(ui, |ui| {
                let (word, color) = state.standing(ui);
                property(
                    ui,
                    PropertyContent::new("State").value_fn(move |ui, _| {
                        let height = ui.text_style_height(&egui::TextStyle::Body);
                        let (rect, _) = ui
                            .allocate_exact_size(egui::vec2(height, height), egui::Sense::hover());
                        format::dot(ui, rect, color);
                        ui.label(word);
                    }),
                );
                if let Some(info) = &state.info {
                    if !info.version.is_empty() {
                        property(
                            ui,
                            PropertyContent::new("Version").value_text(&info.version),
                        );
                    }
                    if !info.hostname.is_empty() {
                        property(ui, PropertyContent::new("Host").value_text(&info.hostname));
                    }
                    if info.pid != 0 {
                        property(
                            ui,
                            PropertyContent::new("Process").value_text(info.pid.to_string()),
                        );
                    }
                }
                property(
                    ui,
                    PropertyContent::new("Endpoint").value_text(self.endpoint),
                );
                if let Some(recording) = state
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.recording_id.as_ref())
                {
                    property(ui, PropertyContent::new("Recording").value_text(recording));
                }

                match &state.reach {
                    Reach::Lost(reason) => {
                        ui.add_space(4.0);
                        ui.error_label(format!("Not answering: {reason}"));
                    }
                    Reach::Connected if !state.controllable() => {
                        ui.add_space(4.0);
                        ui.info_label(
                            "This bridge is too old to be controlled from a viewer. Upgrade \
                             rewire and start it again.",
                        );
                    }
                    _ => {}
                }
            });
    }

    fn topics(&mut self, ui: &mut egui::Ui, snapshot: &pb::BridgeSnapshot, filter: &mut String) {
        ui.section_collapsing_header("Topics")
            .with_help_text(
                "Topics on the graph. A checked topic streams whenever it has a publisher. The \
                 bridge starts with the topics its command line chose; a change here takes \
                 effect at once, and the bridge keeps it, so every viewer attached to it sees \
                 the same one.",
            )
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = FORM_SPACING;
                let selected = snapshot.topics.iter().filter(|t| t.selected).count();
                let needle = filter.trim().to_lowercase();
                let shown: Vec<&pb::TopicStatus> = snapshot
                    .topics
                    .iter()
                    .filter(|t| needle.is_empty() || t.name.to_lowercase().contains(&needle))
                    .collect();

                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(filter)
                            .hint_text("Filter topics")
                            .desired_width(f32::INFINITY.at_most(ui.available_width() - 4.0)),
                    );
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.weak(format!("{selected} of {} selected", snapshot.topics.len()));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                selected > 0,
                                egui::Button::new("Clear").secondary().size_small(),
                            )
                            .on_hover_text("Deselect every topic")
                            .clicked()
                        {
                            self.actions.push(Action::Select(pb::SetSelectionRequest {
                                deselect: snapshot
                                    .topics
                                    .iter()
                                    .filter(|t| t.selected)
                                    .map(|t| t.name.clone())
                                    .collect(),
                                ..pb::SetSelectionRequest::default()
                            }));
                        }
                        let pickable: Vec<pb::TopicRef> = shown
                            .iter()
                            .filter(|t| t.supported && !t.selected)
                            .map(|t| topic_ref(t))
                            .collect();
                        if ui
                            .add_enabled(
                                !pickable.is_empty(),
                                egui::Button::new("Select shown").secondary().size_small(),
                            )
                            .on_hover_text("Select every supported topic the filter shows")
                            .clicked()
                        {
                            self.actions.push(Action::Select(pb::SetSelectionRequest {
                                select: pickable,
                                ..pb::SetSelectionRequest::default()
                            }));
                        }
                    });
                });
                ui.add_space(4.0);

                if snapshot.topics.is_empty() {
                    ui.weak("No topics on the graph yet.");
                    return;
                }
                if shown.is_empty() {
                    ui.weak("No topic matches the filter.");
                    return;
                }
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for topic in shown {
                        self.topic_row(ui, topic);
                    }
                });
            });
    }

    fn topic_row(&mut self, ui: &mut egui::Ui, topic: &pb::TopicStatus) {
        let tokens = ui.tokens();
        let visuals = ui.visuals();
        let color = match topic.activity() {
            pb::TopicActivity::Active => tokens.success_text_color,
            pb::TopicActivity::Pending => visuals.warn_fg_color,
            pb::TopicActivity::Refused => visuals.error_fg_color,
            pb::TopicActivity::Idle | pb::TopicActivity::Unspecified => {
                if topic.selected {
                    tokens.info_text_color
                } else {
                    visuals.weak_text_color().gamma_multiply(0.5)
                }
            }
        };
        let rate = topic.hz.map(format::hz).unwrap_or_default();
        let mut checked = topic.selected;
        let supported = topic.supported;
        let content = LabelContent::new(&topic.name)
            .truncate(true)
            .weak(!supported)
            .with_icon_fn(move |ui, rect, _| format::dot(ui, rect, color))
            .with_always_show_buttons(true)
            .with_buttons(|ui| {
                ui.add_enabled(supported, egui::Checkbox::without_text(&mut checked))
                    .on_hover_text("Stream this topic")
                    .on_disabled_hover_text("No converter for this type");
                if !rate.is_empty() {
                    ui.weak(rate);
                }
            });
        let response = ui
            .list_item()
            .interactive(true)
            .show_flat(ui, content)
            .on_hover_ui(|ui| topic_tooltip(ui, topic));
        if response.clicked() && supported {
            checked = !checked;
        }
        if checked != topic.selected {
            self.actions.push(Action::Select(if checked {
                pb::SetSelectionRequest {
                    select: vec![topic_ref(topic)],
                    ..pb::SetSelectionRequest::default()
                }
            } else {
                pb::SetSelectionRequest {
                    deselect: vec![topic.name.clone()],
                    ..pb::SetSelectionRequest::default()
                }
            }));
        }
    }
}

fn topic_tooltip(ui: &mut egui::Ui, topic: &pb::TopicStatus) {
    ui.strong(&topic.name);
    ui.label(egui::RichText::new(&topic.type_name).monospace());
    ui.add_space(4.0);
    egui::Grid::new("topic_tooltip")
        .num_columns(2)
        .show(ui, |ui| {
            let mut row = |label: &str, value: String| {
                ui.weak(label);
                ui.label(value);
                ui.end_row();
            };
            row(
                "Endpoints",
                format!("{} pub · {} sub", topic.publishers, topic.subscribers),
            );
            row(
                "QoS",
                format!(
                    "{}, {}",
                    format::reliability(topic.reliability()),
                    format::durability(topic.durability())
                ),
            );
            if let Some(hz) = topic.hz {
                row("Rate", format::hz(hz));
            }
            if let Some(bytes) = topic.bytes_per_sec {
                row("Bandwidth", format::bytes_per_sec(bytes));
            }
            if let Some(cap) = topic.max_hz {
                row("Capped at", format::hz(cap));
            }
            if let Some(latency) = topic.latency_ms {
                row("Latency", format!("{latency:.1} ms"));
            }
            if topic.dropped > 0 {
                row("Dropped", topic.dropped.to_string());
            }
        });
    if !topic.supported {
        ui.add_space(4.0);
        ui.warning_label("No converter for this type; a mappings file can add one.");
    }
    if let Some(refusal) = &topic.refusal {
        ui.add_space(4.0);
        ui.error_label(refusal);
    }
}

fn output(ui: &mut egui::Ui, snapshot: &pb::BridgeSnapshot) {
    let output = snapshot.output.clone().unwrap_or_default();
    ui.section_collapsing_header("Output")
        .with_help_text("Where the bridge's output goes, as its command line set it.")
        .show(ui, |ui| {
            let streams = if output.no_live {
                "Nowhere, saving only".to_owned()
            } else {
                output
                    .connect
                    .clone()
                    .unwrap_or_else(|| "A viewer it found".to_owned())
            };
            property(ui, PropertyContent::new("Streams to").value_text(streams));
            property(
                ui,
                PropertyContent::new("Saves to")
                    .value_text(output.save.as_deref().unwrap_or("Not saved")),
            );
            property(
                ui,
                PropertyContent::new("App id")
                    .value_text(output.app_id.as_deref().unwrap_or("rewire")),
            );
        });
}

fn throttles(ui: &mut egui::Ui, snapshot: &pb::BridgeSnapshot) {
    ui.section_collapsing_header("Rate caps")
        .default_open(false)
        .with_help_text(
            "Most messages a second a topic is bridged at, from `--throttle` or the config.",
        )
        .show(ui, |ui| {
            if snapshot.throttles.is_empty() {
                ui.weak("No topic is capped.");
                return;
            }
            for cap in &snapshot.throttles {
                property(
                    ui,
                    PropertyContent::new(&cap.topic).value_text(format::hz(cap.max_hz)),
                );
            }
        });
}

fn connection(ui: &mut egui::Ui, snapshot: &pb::BridgeSnapshot) {
    let joined = snapshot.joined.clone().unwrap_or_default();
    ui.section_collapsing_header("Connection")
        .default_open(false)
        .with_help_text("How the bridge joined the ROS 2 graph, as its command line set it.")
        .show(ui, |ui| {
            property(
                ui,
                PropertyContent::new("Transport").value_text(format::transport(joined.transport())),
            );
            let domain = joined
                .domain_id
                .map_or_else(|| "Not reported".to_owned(), |id| id.to_string());
            property(ui, PropertyContent::new("Domain").value_text(domain));
            property(
                ui,
                PropertyContent::new("Mappings")
                    .value_text(joined.mappings.as_deref().unwrap_or("Built-in only")),
            );
        });
}

impl Signal {
    /// The button this signal is drawn as: Rerun's small panel button,
    /// primary for the one that undoes a pause and secondary otherwise.
    /// On the rail it is the icon alone, named for a screen reader.
    fn button(self, icon_only: bool) -> egui::Button<'static> {
        let icon = match self {
            Self::Pause => &icons::PAUSE,
            Self::Resume => &icons::PLAY,
            Self::NewRecording => &icons::RECORDING,
        };
        let button = if icon_only {
            egui::Button::icon(*icon, self.label())
        } else {
            egui::Button::new((icon.as_image(), self.label()))
        }
        .size_small();
        if self == Self::Resume {
            button.primary()
        } else {
            button.secondary()
        }
    }
}

fn property(ui: &mut egui::Ui, content: PropertyContent<'_>) {
    ui.list_item_flat_noninteractive(content);
}

fn topic_ref(topic: &pb::TopicStatus) -> pb::TopicRef {
    pb::TopicRef {
        name: topic.name.clone(),
        type_name: topic.type_name.clone(),
    }
}
