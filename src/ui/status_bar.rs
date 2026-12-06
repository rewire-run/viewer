use std::time::Duration;

use re_ui::UiExt as _;
use rewire_extras::{ROS2NodeInfo, ROS2TopicInfo};

use crate::connection::{ConnectionState, FleetSnapshot};

const CONNECTING_COLOR: egui::Color32 = egui::Color32::GRAY;
const CONNECTED_COLOR: egui::Color32 = egui::Color32::from_rgb(80, 200, 120);
const RECONNECTING_COLOR: egui::Color32 = egui::Color32::from_rgb(200, 80, 80);

/// Panels the status bar can show and hide, each present only where the build has it.
#[derive(Default)]
pub struct PanelToggles<'a> {
    /// Whether the Bridges panel is expanded; native builds only.
    pub bridges: Option<&'a mut bool>,
}

/// Bottom bar showing connection state, bridge fleet, node/topic counts, and uptime.
pub struct StatusBar {
    has_db: bool,
    state: ConnectionState,
    fleet: Option<FleetSnapshot>,
    node_count: usize,
    topic_count: usize,
    app_id: String,
    uptime: Duration,
}

impl StatusBar {
    /// Snapshots the current viewer state for rendering.
    pub fn new(
        db: Option<&re_entity_db::EntityDb>,
        state: ConnectionState,
        fleet: Option<FleetSnapshot>,
        uptime: Duration,
    ) -> Self {
        Self {
            has_db: db.is_some(),
            state,
            fleet,
            node_count: db.map_or(0, |db| {
                latest_len(
                    db,
                    "/rewire/nodes",
                    ROS2NodeInfo::descriptor_node_name().component,
                )
            }),
            topic_count: db.map_or(0, |db| {
                latest_len(
                    db,
                    "/rewire/topics",
                    ROS2TopicInfo::descriptor_topic_name().component,
                )
            }),
            app_id: db
                .and_then(|db| db.store_info().map(|i| i.application_id().to_string()))
                .unwrap_or_default(),
            uptime,
        }
    }

    /// Draws the status bar into the given `Ui`, with a button for each panel in `toggles`.
    pub fn render(&self, ui: &mut egui::Ui, toggles: &mut PanelToggles<'_>) {
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.add_space(8.0);

            if let Some(open) = toggles.bridges.as_deref_mut() {
                ui.medium_icon_toggle_button(
                    &re_ui::icons::LEFT_PANEL_TOGGLE,
                    "Bridges panel",
                    open,
                );
            }

            let (color, label) = match self.state {
                ConnectionState::Connecting => (CONNECTING_COLOR, "Connecting..."),
                ConnectionState::Connected => (CONNECTED_COLOR, "Connected"),
                ConnectionState::Reconnecting => (RECONNECTING_COLOR, "Reconnecting..."),
            };
            status_dot(ui, color);
            ui.label(label);

            if let Some(fleet) = &self.fleet {
                ui.separator();
                let suffix = if fleet.bridge_count == 1 { "" } else { "s" };
                let activity = if fleet.bridge_count == 0 {
                    ""
                } else if fleet.any_active {
                    " (active)"
                } else {
                    " (idle)"
                };
                ui.label(format!("{} bridge{suffix}{activity}", fleet.bridge_count));
            }

            if !self.has_db {
                return;
            }

            ui.separator();

            if !self.app_id.is_empty() {
                ui.label(format!("App: {}", self.app_id));
                ui.separator();
            }

            let node_suffix = if self.node_count == 1 { "" } else { "s" };
            ui.label(format!("{} node{node_suffix}", self.node_count));
            ui.separator();

            ui.label(format!("{} topics", self.topic_count));
            ui.separator();

            let secs = self.uptime.as_secs();
            let mins = secs / 60;
            let hours = mins / 60;
            if hours > 0 {
                ui.label(format!("{}h {}m", hours, mins % 60));
            } else if mins > 0 {
                ui.label(format!("{}m {}s", mins, secs % 60));
            } else {
                ui.label(format!("{}s", secs));
            }
        });
    }
}

/// Paints the connection indicator as a filled circle on the text row.
///
/// It is a shape rather than a circle character because the bundled fonts have no
/// such glyph: it only showed where a system fallback font supplied one, and came
/// out as an empty box on Windows.
fn status_dot(ui: &mut egui::Ui, color: egui::Color32) {
    let height = ui.text_style_height(&egui::TextStyle::Body);
    let radius = height * 0.3;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(radius * 2.0, height), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), radius, color);
}

fn latest_len(
    db: &re_entity_db::EntityDb,
    path: &str,
    id: re_sdk_types::ComponentIdentifier,
) -> usize {
    let query = re_chunk_store::LatestAtQuery::latest(re_log_types::TimelineName::log_time());
    db.storage_engine()
        .cache()
        .latest_at(
            re_chunk_store::ChunkTrackingMode::Report,
            &query,
            &re_log_types::EntityPath::from(path),
            [id],
        )
        .component_batch_raw(id)
        .map_or(0, |arr| arrow::array::Array::len(&*arr))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Renders the bar headlessly and returns the fill of every circle it painted.
    fn painted_circles(state: ConnectionState) -> Vec<egui::Color32> {
        let bar = StatusBar::new(None, state, None, Duration::ZERO);
        let output = egui::Context::default().run_ui(egui::RawInput::default(), |ui| {
            bar.render(ui, &mut PanelToggles::default());
        });
        let fills = output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Circle(circle) => Some(circle.fill),
                _ => None,
            })
            .collect();
        output.drop_without_applying_deltas();
        fills
    }

    #[test]
    fn each_state_paints_one_dot_in_its_color() {
        for (state, color) in [
            (ConnectionState::Connecting, CONNECTING_COLOR),
            (ConnectionState::Connected, CONNECTED_COLOR),
            (ConnectionState::Reconnecting, RECONNECTING_COLOR),
        ] {
            assert_eq!(painted_circles(state), [color], "{state:?}");
        }
    }
}
