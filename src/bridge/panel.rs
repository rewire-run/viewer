//! The Bridges panel on the left, and the bridge log along the bottom.
//!
//! Laid out the way Rerun lays out its own side panels: a title bar with its
//! buttons on the right, a picker for the bridge, its controls, and its
//! details in collapsible sections below them.

use re_ui::list_item::{self, LabelContent, ListItemContentButtonsExt as _};
use re_ui::menu::menu_style;
use re_ui::{icons, ButtonExt as _, ComboItem, ComboItemHeader, UiExt as _};
use rewire_extras::proto::v3 as pb;

use super::fleet::Bridges;
use super::format;
use super::sections::{self, Action, View};

const HELP: &str = "The rewire bridges running on this machine. Choose one to pause or resume \
                    its output, start a new recording, and choose what it streams. Bridges start \
                    and stop on their command line, with `rewire record`.";

const REMOTE: &str = "Seen through the relay. It runs on another machine, and a viewer controls \
                      only the bridges on its own.";

/// Lowest log level shown, as a menu offers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum LogFloor {
    Debug,
    Info,
    Warn,
    Error,
}

impl LogFloor {
    const ALL: [Self; 4] = [Self::Debug, Self::Info, Self::Warn, Self::Error];

    fn label(self) -> &'static str {
        match self {
            Self::Debug => "Debug",
            Self::Info => "Info",
            Self::Warn => "Warn",
            Self::Error => "Error",
        }
    }

    fn admits(self, level: pb::LogLevel) -> bool {
        let rank = match level {
            pb::LogLevel::Trace | pb::LogLevel::Debug | pb::LogLevel::Unspecified => Self::Debug,
            pb::LogLevel::Info => Self::Info,
            pb::LogLevel::Warn => Self::Warn,
            pb::LogLevel::Error => Self::Error,
        };
        rank >= self
    }
}

/// The panels' own state: what is open and how the lists are filtered.
pub struct BridgesPanel {
    /// Whether the side panel is expanded.
    pub open: bool,
    /// Whether the log panel is shown.
    pub log_open: bool,
    topic_filter: String,
    log_floor: LogFloor,
}

impl Default for BridgesPanel {
    fn default() -> Self {
        Self {
            open: true,
            log_open: false,
            topic_filter: String::new(),
            log_floor: LogFloor::Info,
        }
    }
}

impl BridgesPanel {
    /// Draw the side panel, and the log panel when it is open.
    pub fn show(&mut self, ui: &mut egui::Ui, bridges: &mut Bridges) {
        if self.log_open {
            self.log_panel(ui, bridges);
        }
        let mut open = self.open;
        egui::Panel::left("rewire_bridges")
            .resizable(true)
            .frame(egui::Frame {
                fill: ui.visuals().panel_fill,
                ..Default::default()
            })
            .min_size(220.0)
            .default_size(300.0)
            .show_collapsible(ui, &mut open, |ui| self.contents(ui, bridges));
        self.open = open;
    }

    fn contents(&mut self, ui: &mut egui::Ui, bridges: &mut Bridges) {
        ui.name_panel("Bridges panel");
        // List items bring their own spacing.
        ui.spacing_mut().item_spacing.y = 0.0;
        top_bar_strip(ui);

        ui.panel_content(|ui| {
            ui.panel_title_bar_with_buttons("Bridges", Some(HELP), |ui| {
                ui.medium_icon_toggle_button(
                    &icons::BOTTOM_PANEL_TOGGLE,
                    "Show the focused bridge's log",
                    &mut self.log_open,
                );
                ui.medium_icon_toggle_button(
                    &icons::RECORDING,
                    "Follow recordings: switch to a recording a bridge rotates to from this viewer, once it arrives",
                    &mut bridges.follow,
                );
            });
        });

        egui::ScrollArea::vertical()
            .id_salt("rewire_bridges_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.panel_content(|ui| {
                    let style = list_item::ListItemStyle::default()
                        .with_background_inset(ui.tokens().panel_list_item_background_inset())
                        .with_corner_radius(ui.tokens().normal_corner_radius());
                    list_item::list_item_scope_with_style(ui, "rewire_bridges_list", style, |ui| {
                        Self::picker(ui, bridges);
                        self.focused(ui, bridges);
                    });
                });
            });
    }

    fn picker(ui: &mut egui::Ui, bridges: &mut Bridges) {
        if bridges.links().next().is_none() {
            Self::empty(ui, bridges);
            return;
        }

        let rows: Vec<(String, String, egui::Color32)> = bridges
            .links()
            .map(|(key, link)| {
                let (word, color) = link.read(|state| format::standing(ui, state));
                (key.clone(), word, color)
            })
            .collect();
        let focus = bridges.focus.clone().unwrap_or_default();
        let (label, dot) = rows.iter().find(|(key, ..)| *key == focus).map_or_else(
            || (egui::RichText::new("Choose a bridge").weak(), None),
            |(key, _, color)| (egui::RichText::new(key.as_str()), Some(*color)),
        );

        // Laid out the way Rerun's blueprint dropdown is: a painted icon, the
        // label, and the dropdown arrow, on an outlined button. Here it spans
        // the panel and the icon is the bridge's status dot.
        ui.add_space(8.0);
        let tokens = ui.tokens();
        let dot_id = egui::IdSalt::new("rewire_bridge_dot");
        let button = egui::Button::new((
            egui::Atom::custom(dot_id, tokens.small_icon_size),
            label,
            egui::Atom::grow(),
            &icons::DROPDOWN_ARROW,
        ))
        .gap(tokens.text_to_icon_padding())
        .outlined()
        .size_small()
        .truncate()
        .min_size(egui::vec2(ui.available_width(), 0.0));
        let popup_id = ui.make_persistent_id("rewire_bridge_picker");
        let open = egui::Popup::is_id_open(ui.ctx(), popup_id);
        let shown = button.highlighted(open).atom_ui(ui);
        if let (Some(rect), Some(color)) = (shown.rect(dot_id), dot) {
            format::dot(ui, rect, color);
        }
        let response = shown.response.on_hover_text("Choose the bridge to control");

        let mut chosen = None;
        egui::Popup::menu(&response)
            .id(popup_id)
            .style(menu_style())
            .width(response.rect.width())
            .show(|ui| {
                for (key, word, color) in &rows {
                    let item = ComboItem::new(key.as_str())
                        .value(egui::RichText::new(word.as_str()).color(*color))
                        .selected(*key == focus);
                    if ui.add(item).clicked() {
                        chosen = Some(key.clone());
                    }
                }
                if !bridges.remote().is_empty() {
                    ui.add(ComboItemHeader::new("On other machines"));
                    for remote in bridges.remote() {
                        let word = if remote.active { "Streaming" } else { "Idle" };
                        ui.add_enabled(
                            false,
                            ComboItem::new(remote.bridge_id.as_str()).value(word),
                        )
                        .on_disabled_hover_text(REMOTE);
                    }
                }
            });
        if let Some(key) = chosen {
            bridges.choose(key);
        }
    }

    fn empty(ui: &mut egui::Ui, bridges: &Bridges) {
        ui.add_space(8.0);
        ui.weak("No bridges running on this machine.");
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.weak("Start one with");
            ui.code("rewire record");
        });
        if bridges.remote().is_empty() {
            return;
        }
        ui.add_space(8.0);
        for remote in bridges.remote() {
            let word = if remote.active { "Streaming" } else { "Idle" };
            let content = LabelContent::new(remote.bridge_id.as_str())
                .truncate(true)
                .weak(true)
                .with_icon(&icons::DATA_SOURCE)
                .with_always_show_buttons(true)
                .with_buttons(move |ui| {
                    ui.weak(word);
                });
            ui.list_item()
                .interactive(false)
                .show_flat(ui, content)
                .on_hover_text(REMOTE);
        }
    }

    fn focused(&mut self, ui: &mut egui::Ui, bridges: &mut Bridges) {
        let Some(key) = bridges.focus.clone() else {
            return;
        };
        let Some(link) = bridges.link(&key) else {
            return;
        };
        let state = link.read(|state| {
            let mut copy = state.clone();
            copy.logs.clear();
            copy
        });
        let endpoint = link.entry().endpoint.clone();

        let mut actions = Vec::new();
        let view = View {
            key: &key,
            state: &state,
            endpoint: &endpoint,
        };
        ui.add_space(8.0);
        sections::controls(ui, &view, &mut actions);
        ui.add_space(8.0);
        sections::show(ui, &view, &mut self.topic_filter, &mut actions);
        apply(bridges, &key, actions);
    }

    fn log_panel(&mut self, ui: &mut egui::Ui, bridges: &Bridges) {
        egui::Panel::bottom("rewire_bridge_log")
            .resizable(true)
            .frame(egui::Frame {
                fill: ui.visuals().panel_fill,
                ..Default::default()
            })
            .min_size(80.0)
            .default_size(180.0)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let focus = bridges.focus.clone();
                let title = focus.as_ref().map_or_else(
                    || "Bridge log".to_owned(),
                    |key| format!("Bridge log · {key}"),
                );
                ui.panel_content(|ui| {
                    ui.panel_title_bar_with_buttons(
                        &title,
                        Some("The focused bridge's log, as it writes it."),
                        |ui| {
                            if ui
                                .small_icon_button(&icons::CLOSE, "Hide the log")
                                .clicked()
                            {
                                self.log_open = false;
                            }
                            // As Rerun's timeline selector: a ghost dropdown
                            // button opening a menu of combo items.
                            let response = ui
                                .add(
                                    egui::Button::dropdown(self.log_floor.label())
                                        .ghost()
                                        .size_tiny(),
                                )
                                .on_hover_text("The lowest level shown");
                            egui::Popup::menu(&response).style(menu_style()).show(|ui| {
                                for floor in LogFloor::ALL {
                                    let item = ComboItem::new(floor.label())
                                        .selected(floor == self.log_floor);
                                    if ui.add(item).clicked() {
                                        self.log_floor = floor;
                                    }
                                }
                            });
                        },
                    );
                });
                let Some(link) = focus.as_deref().and_then(|key| bridges.link(key)) else {
                    ui.panel_content(|ui| {
                        ui.weak("Choose a bridge to follow its log.");
                    });
                    return;
                };
                let floor = self.log_floor;
                let records: Vec<pb::LogRecord> = link.read(|state| {
                    state
                        .logs
                        .iter()
                        .filter(|record| floor.admits(record.level()))
                        .cloned()
                        .collect()
                });
                let row_height = ui.text_style_height(&egui::TextStyle::Monospace) + 2.0;
                egui::ScrollArea::both()
                    .id_salt("bridge_log_scroll")
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show_rows(ui, row_height, records.len(), |ui, rows| {
                        ui.panel_content(|ui| {
                            if records.is_empty() {
                                ui.weak("Nothing logged yet.");
                            }
                            for record in &records[rows] {
                                log_row(ui, record);
                            }
                        });
                    });
            });
    }
}

/// The panel takes the full window height, beside Rerun's top bar rather than under it. This
/// continues the top bar over the panel, so the window reads as having one: same height, same
/// fill, and it drags and maximizes the window the way Rerun's does. On macOS it is also where
/// the native window buttons sit.
fn top_bar_strip(ui: &mut egui::Ui) {
    let height = ui.tokens().top_bar_height();
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::click_and_drag(),
    );
    ui.painter()
        .rect_filled(rect, 0.0, ui.tokens().top_bar_color);
    if response.double_clicked() {
        let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        ui.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
    } else if response.drag_started_by(egui::PointerButton::Primary) {
        ui.send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
}

/// Apply what the sections asked for, now that nothing borrows the fleet.
fn apply(bridges: &mut Bridges, key: &str, actions: Vec<Action>) {
    for action in actions {
        if let Action::Send(signal) = action {
            bridges.send(key, signal);
            continue;
        }
        let Some(link) = bridges.link(key) else {
            return;
        };
        if let Action::Select(request) = action {
            link.set_selection(request);
        }
    }
}

fn log_row(ui: &mut egui::Ui, record: &pb::LogRecord) {
    let tokens = ui.tokens();
    let visuals = ui.visuals();
    let (level, color) = match record.level() {
        pb::LogLevel::Error => ("ERROR", visuals.error_fg_color),
        pb::LogLevel::Warn => ("WARN ", visuals.warn_fg_color),
        pb::LogLevel::Info => ("INFO ", tokens.info_log_text_color),
        pb::LogLevel::Debug => ("DEBUG", tokens.debug_log_text_color),
        pb::LogLevel::Trace | pb::LogLevel::Unspecified => ("TRACE", tokens.trace_log_text_color),
    };
    // Wall-clock time of day in the viewer's zone: a log is read against a clock, and the
    // date is the same for every row worth scrolling back to.
    let time = re_log_types::Timestamp::from_nanos_since_epoch(
        record.timestamp_ms.saturating_mul(1_000_000),
    )
    .to_jiff_zoned(re_log_types::TimestampFormat::local_timezone_implicit())
    .strftime("%H:%M:%S%.3f")
    .to_string();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(egui::RichText::new(time).monospace().weak());
        ui.label(egui::RichText::new(level).monospace().color(color));
        ui.label(egui::RichText::new(&record.target).monospace().weak())
            .on_hover_text(&record.target);
        ui.add(egui::Label::new(egui::RichText::new(&record.message).monospace()).extend());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_floor_admits_what_is_at_or_above_it() {
        assert!(LogFloor::Info.admits(pb::LogLevel::Warn));
        assert!(LogFloor::Info.admits(pb::LogLevel::Info));
        assert!(!LogFloor::Info.admits(pb::LogLevel::Debug));
        assert!(LogFloor::Debug.admits(pb::LogLevel::Trace));
        assert!(!LogFloor::Error.admits(pb::LogLevel::Warn));
    }
}
