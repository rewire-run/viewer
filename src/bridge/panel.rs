//! The Bridges panel on the left, and the bridge log along the bottom.
//!
//! Laid out the way Rerun lays out its own side panels: a title bar with its
//! buttons on the right, a picker for the bridge, its controls, and its
//! details in collapsible sections below them.

use egui::class::HasClasses as _;
use re_ui::list_item::{self, LabelContent, ListItemContentButtonsExt as _};
use re_ui::menu::menu_style;
use re_ui::{
    icons, ButtonExt as _, ComboItem, ComboItemHeader, ContextExt as _, Help, Size, UiExt as _,
};
use rewire_extras::proto::v3 as pb;

use crate::connection::ConnectionState;

use super::fleet::Bridges;
use super::format;
use super::sections::Sections;

const HELP: &str = "The rewire bridges running on this machine. Choose one to pause or resume \
                    its output, start a new recording, and choose what it streams. Bridges start \
                    and stop on their command line, with `rewire record`.";

const REMOTE: &str = "Seen through the relay. It runs on another machine, and a viewer controls \
                      only the bridges on its own.";

const PANEL_TIP: &str = "Shows the bridges running on this machine, to pause, resume, record \
                         and choose what they stream.";

const LOG_TIP: &str = "Shows the chosen bridge's log in a panel along the bottom, newest last.";

const FOLLOW_TIP: &str = "After **New recording**, switch to the bridge's new recording once it \
                          arrives. Gives up after 30 seconds, in case the bridge streams to \
                          another viewer.";

const ANOTHER_VIEWER: &str =
    "Another Rewire Viewer on this machine controls its bridges. Close it \
                              to control them from here.";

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
    pub fn show(&mut self, ui: &mut egui::Ui, bridges: &mut Bridges, relay: ConnectionState) {
        // The log is a bridge's, so there is none to show without one.
        if self.log_open && bridges.links().next().is_some() {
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
            .show_collapsible(ui, &mut open, |ui| self.contents(ui, bridges, relay));
        self.open = open;
    }

    /// The button that shows and hides the panel, drawn in Rerun's top bar
    /// just left of the buttons Rerun puts at its right end.
    ///
    /// Rerun's top bar takes no buttons from outside, so this lays out a copy of
    /// the bar's right end without drawing it, to find where it ends, and draws
    /// the toggle there in an area above the bar. That end does not change with
    /// Rerun's diagnostics, which sit at the left. `rerun` is the area Rerun
    /// draws in, top bar included. The copy follows `top_bar_ui` and
    /// `panel_buttons_r2l` in re_viewer 0.45 and needs checking when re_viewer
    /// is upgraded.
    pub fn top_bar_toggle(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame, rerun: egui::Rect) {
        let style = ui.top_bar_style(frame, false);
        let custom = re_ui::custom_window_decorations_default();
        let margin = ui.tokens().top_bar_margin();
        let right_margin = if custom { 0.0 } else { f32::from(margin.right) };
        let bar = egui::Rect::from_min_max(
            egui::pos2(rerun.left() + f32::from(margin.left), rerun.top()),
            egui::pos2(rerun.right() - right_margin, rerun.top() + style.height),
        );

        let mut probe = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(bar)
                .layout(egui::Layout::right_to_left(egui::Align::Center))
                .with_class(Size::Small.class_name())
                .invisible(),
        );
        probe.spacing_mut().item_spacing.x = 4.0;
        if custom {
            probe.native_window_buttons_ui();
            probe.separator();
        } else {
            let extra = (probe.available_height() - Size::inherited(&probe).height()) / 2.0;
            probe.add_space(extra);
        }
        probe.spacing_mut().item_spacing.x = 2.0;
        // Agent, selection, time and blueprint panels.
        for icon in [
            &icons::AGENT,
            &icons::RIGHT_PANEL_TOGGLE,
            &icons::BOTTOM_PANEL_TOGGLE,
            &icons::LEFT_PANEL_TOGGLE,
        ] {
            probe.medium_icon_toggle_button(icon, "", &mut false);
        }
        probe.add_space(4.0);
        // Notifications, then Share, which Rerun leaves out on its welcome
        // page; room is kept for it either way, so the toggle does not move.
        probe.medium_icon_toggle_button(&icons::NOTIFICATION, "", &mut false);
        let share = probe.image_button_widget(
            icons::SHARE
                .as_image()
                .fit_to_exact_size(egui::Vec2::splat(16.0)),
            "Share",
        );
        probe.add(share);
        probe.add_space(4.0);
        let right = probe.cursor().right();

        let slot = egui::Rect::from_min_max(
            egui::pos2(right - style.height, bar.top()),
            egui::pos2(right, bar.bottom()),
        );
        egui::Area::new(egui::Id::unique("rewire_bridges_toggle"))
            .order(egui::Order::Middle)
            .fixed_pos(slot.min)
            .show(ui.ctx(), |ui| {
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(slot)
                        .layout(egui::Layout::right_to_left(egui::Align::Center))
                        .with_class(Size::Small.class_name()),
                    |ui| {
                        // Styled as Rerun's own toggles are, in its menu
                        // bar, without the menu bar's row moving it off centre.
                        egui::containers::menu::menu_style(ui.style_mut());
                        ui.medium_icon_toggle_button(
                            &icons::DATA_SOURCE,
                            "Bridges panel",
                            &mut self.open,
                        )
                        .on_hover_ui(|ui| {
                            Help::new("Bridges panel").markdown(PANEL_TIP).ui(ui);
                        });
                    },
                );
            });
    }

    fn contents(&mut self, ui: &mut egui::Ui, bridges: &mut Bridges, relay: ConnectionState) {
        ui.name_panel("Bridges panel");
        // List items bring their own spacing.
        ui.spacing_mut().item_spacing.y = 0.0;
        top_bar_strip(ui);

        ui.panel_content(|ui| {
            ui.panel_title_bar_with_buttons("Bridges", Some(HELP), |ui| {
                // Both act on a bridge, so they wait for one.
                if bridges.links().next().is_some() {
                    ui.medium_icon_toggle_button(
                        &icons::BOTTOM_PANEL_TOGGLE,
                        "Bridge log",
                        &mut self.log_open,
                    )
                    .on_hover_ui(|ui| {
                        Help::new("Bridge log").markdown(LOG_TIP).ui(ui);
                    });
                    // A mode rather than a panel, so it takes Rerun's blue
                    // selected look when on, as its Play and Loop buttons do.
                    let follow = ui
                        .add(
                            egui::Button::icon(icons::RECORDING, "Follow recordings")
                                .ghost()
                                .selected(bridges.follow),
                        )
                        .on_hover_ui(|ui| {
                            Help::new("Follow recordings").markdown(FOLLOW_TIP).ui(ui);
                        });
                    if follow.clicked() {
                        bridges.follow = !bridges.follow;
                    }
                }
                relay_dot(ui, relay);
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
                let (word, color) = link.read(|state| state.standing(ui));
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
                        let word = remote.standing();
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
        if bridges.hosting_error().is_some() {
            ui.warning_label(ANOTHER_VIEWER);
            return;
        }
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
            let word = remote.standing();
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

        let mut sections = Sections::new(&key, &state, &endpoint);
        ui.add_space(8.0);
        sections.controls(ui);
        ui.add_space(8.0);
        sections.show(ui, &mut self.topic_filter);
        let actions = sections.into_actions();
        bridges.apply(&key, actions);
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
/// How the viewer's link to the relay stands, as a dot with the story on hover.
/// The relay is where every bridge's data reaches this viewer.
fn relay_dot(ui: &mut egui::Ui, relay: ConnectionState) {
    let tokens = ui.tokens();
    let visuals = ui.visuals();
    let (color, title, said) = match relay {
        ConnectionState::Connected => (
            tokens.success_text_color,
            "Relay connected",
            "The bridges' data reaches this viewer through the relay.",
        ),
        ConnectionState::Connecting => (
            visuals.weak_text_color(),
            "Connecting to the relay",
            "Data shows once a bridge streams through the relay.",
        ),
        ConnectionState::Reconnecting => (
            visuals.error_fg_color,
            "Relay lost",
            "Reconnecting. No bridge's data reaches this viewer until the relay is back.",
        ),
    };
    let side = Size::inherited(ui).height();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
    format::dot(ui, rect, color);
    response.on_hover_ui(|ui| Help::new(title).markdown(said).ui(ui));
}

fn top_bar_strip(ui: &mut egui::Ui) {
    let height = ui.tokens().top_bar_height();
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::click_and_drag(),
    );
    let tokens = ui.tokens();
    ui.painter().rect_filled(rect, 0.0, tokens.top_bar_color);
    // The strip carries Rerun's top bar across the panel: paint over the
    // panel's edge line where it crosses the bar, above the panel's layer, so
    // the two read as one bar with the panel below it.
    let crossing =
        egui::Rect::from_min_max(rect.right_top(), rect.right_bottom() + egui::vec2(3.0, 0.0));
    ui.ctx()
        .layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::unique("rewire_bar_crossing"),
        ))
        .rect_filled(
            crossing.expand2(egui::vec2(1.0, 0.0)),
            0.0,
            tokens.top_bar_color,
        );
    // And Rerun's line under its bar, carried along under the strip.
    ui.ctx()
        .layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::unique("rewire_bar_crossing"),
        ))
        .hline(
            rect.x_range().expand(2.0),
            rect.bottom() - 0.5,
            ui.visuals().widgets.noninteractive.bg_stroke,
        );
    if response.double_clicked() {
        let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        ui.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
    } else if response.drag_started_by(egui::PointerButton::Primary) {
        ui.send_viewport_cmd(egui::ViewportCommand::StartDrag);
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
