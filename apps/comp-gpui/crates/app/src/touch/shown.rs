use dash_core::dash::Link;

use crate::mock::{ConnectionSettings, MockData, VisualSettings};
use crate::updates::{Blocker, install_blocker};

/// Everything of the robot data that the touchscreen draws outside the Auto tab. Drawing reads
/// this and never the `MockData` entity: GPUI redraws a window for every notify of an entity it
/// read, and that one notifies for every robot value.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub robot_link: Link,
    pub connection: ConnectionSettings,
    pub visual: VisualSettings,
    pub diagnostics: Vec<(&'static str, String)>,
    pub link: String,
    pub blocker: Option<Blocker>,
}

impl Shown {
    pub fn connected(&self) -> bool {
        self.robot_link != Link::NoLink
    }

    pub fn of(d: &MockData) -> Self {
        let connected = d.nt_connected();
        Self {
            robot_link: d.dash.link(),
            connection: d.connection.clone(),
            visual: d.visual.clone(),
            diagnostics: d.nt.rows(),
            link: match (connected, d.nt.rtt_ms()) {
                (false, _) => "DISCONNECTED".to_owned(),
                (true, Some(r)) => format!("{} ({r:.1} ms)", d.nt.state.name()),
                (true, None) => d.nt.state.name().to_owned(),
            },
            blocker: install_blocker(d),
        }
    }
}
