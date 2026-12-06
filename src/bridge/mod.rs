//! The bridges on this machine, and their control.
//!
//! The viewer attaches to bridges; it never starts or stops one. A bridge is
//! started by `rewire record`, whose command line decides how it joins the
//! graph, where its output goes and the topics it starts with. It announces
//! its control endpoint to the viewer over gRPC, and over that endpoint the
//! viewer changes
//! which topics it streams, pauses and resumes its output, and rotates its
//! recording.
//!
//! * `registry` — the gRPC service bridges announce themselves to.
//! * `link` — one bridge's control link, kept current in the background.
//! * `fleet` — every bridge known, and the signals sent to the chosen one.
//! * `panel`, `sections`, `format` — the Bridges panel and the bridge log.
//!
//! Native only: a control endpoint listens on loopback, which a browser
//! cannot dial.

mod fleet;
mod format;
mod link;
mod panel;
mod registry;
mod sections;

pub use fleet::{Bridges, RemoteBridge, Signal};
pub use link::{BridgeLink, LinkState, Reach};
pub use panel::BridgesPanel;
pub use registry::{Announcement, Registry};
