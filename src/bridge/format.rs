//! Wording and colors shared by the bridge panels.

use re_ui::UiExt as _;
use rewire_extras::proto::v3 as pb;

use super::link::{LinkState, Reach};

/// A rate as a person reads it: `12.5 Hz`, `0.20 Hz`, `1.2 kHz`.
#[must_use]
pub fn hz(hz: f64) -> String {
    if hz >= 1000.0 {
        format!("{:.1} kHz", hz / 1000.0)
    } else if hz >= 10.0 {
        format!("{hz:.0} Hz")
    } else if hz >= 1.0 {
        format!("{hz:.1} Hz")
    } else {
        format!("{hz:.2} Hz")
    }
}

/// A byte rate: `512 B/s`, `3.4 KB/s`, `12.0 MB/s`.
#[must_use]
pub fn bytes_per_sec(bytes: f64) -> String {
    const KB: f64 = 1024.0;
    if bytes >= KB * KB {
        format!("{:.1} MB/s", bytes / (KB * KB))
    } else if bytes >= KB {
        format!("{:.1} KB/s", bytes / KB)
    } else {
        format!("{bytes:.0} B/s")
    }
}

impl LinkState {
    /// How the bridge stands, in a word or two, and the color its dot takes.
    #[must_use]
    pub fn standing(&self, ui: &egui::Ui) -> (String, egui::Color32) {
        let tokens = ui.tokens();
        let visuals = ui.visuals();
        let weak = visuals.weak_text_color();
        match &self.reach {
            Reach::Connecting => return ("Connecting…".to_owned(), weak),
            Reach::Lost(_) => return ("Unreachable".to_owned(), visuals.error_fg_color),
            Reach::Connected => {}
        }
        match self.run_state() {
            Some(pb::RunState::Streaming) => ("Streaming".to_owned(), tokens.success_text_color),
            Some(pb::RunState::Paused) => ("Paused".to_owned(), visuals.warn_fg_color),
            Some(pb::RunState::Unspecified) => ("Unknown".to_owned(), weak),
            // Connected, but reporting nothing: a bridge from before the
            // control protocol, which still records.
            None => ("Recording".to_owned(), tokens.info_text_color),
        }
    }
}

/// A wire transport as a person reads it.
#[must_use]
pub fn transport(transport: pb::Transport) -> &'static str {
    match transport {
        pb::Transport::Dds => "DDS",
        pb::Transport::Zenoh => "Zenoh",
        pb::Transport::All | pb::Transport::Unspecified => "DDS and Zenoh",
    }
}

/// QoS reliability as it reads in a tooltip.
#[must_use]
pub fn reliability(reliability: pb::Reliability) -> &'static str {
    match reliability {
        pb::Reliability::BestEffort => "best effort",
        pb::Reliability::Reliable => "reliable",
        pb::Reliability::BestAvailable => "best available",
        pb::Reliability::Unspecified => "unknown",
    }
}

/// QoS durability as it reads in a tooltip.
#[must_use]
pub fn durability(durability: pb::Durability) -> &'static str {
    match durability {
        pb::Durability::Volatile => "volatile",
        pb::Durability::TransientLocal => "transient local",
        pb::Durability::BestAvailable => "best available",
        pb::Durability::Unspecified => "unknown",
    }
}

/// Paint a status dot centered in `rect`.
pub fn dot(ui: &egui::Ui, rect: egui::Rect, color: egui::Color32) {
    let radius = rect.height().min(rect.width()) * 0.25;
    ui.painter().circle_filled(rect.center(), radius, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_read_at_a_sensible_precision() {
        assert_eq!(hz(0.2), "0.20 Hz");
        assert_eq!(hz(5.25), "5.2 Hz");
        assert_eq!(hz(30.4), "30 Hz");
        assert_eq!(hz(1500.0), "1.5 kHz");
        assert_eq!(bytes_per_sec(100.0), "100 B/s");
        assert_eq!(bytes_per_sec(2048.0), "2.0 KB/s");
    }

    #[test]
    fn transports_read_as_their_names() {
        assert_eq!(transport(pb::Transport::Dds), "DDS");
        assert_eq!(
            transport(pb::Transport::Unspecified),
            "DDS and Zenoh",
            "unspecified is the default, both"
        );
    }
}
