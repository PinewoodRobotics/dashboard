//! What the top of the Auto tab says about the current choice: which auto it
//! is and whether the robot has it.

use dash_core::request_state::ControlLink;
use dash_core::selection_sync::{AutoSelectionSync, NONE, Validity};
use gpui_kit::Rgba;

use super::kit::{AMBER, ROSE_TEXT};
use crate::theme::{ACCENT, ZINC_400};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Good,
    Wait,
    Bad,
    Idle,
}

impl Tone {
    pub fn color(self) -> Rgba {
        match self {
            Tone::Good => ACCENT,
            Tone::Wait => AMBER,
            Tone::Bad => ROSE_TEXT,
            Tone::Idle => ZINC_400,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub label: &'static str,
    /// Wire name, or "" when nothing is chosen.
    pub name: String,
    pub tone: Tone,
    pub icon: &'static str,
    pub status: String,
}

pub fn current_choice(
    sync: &AutoSelectionSync,
    link: &dyn ControlLink,
    title: impl Fn(&str) -> String,
) -> Choice {
    let mirrored = sync.selected.is_empty();
    let name = if mirrored {
        sync.active_name(link)
    } else {
        sync.selected.clone()
    };
    let label = if mirrored && !name.is_empty() {
        "Auto on the robot"
    } else {
        "Selected auto"
    };
    let (tone, icon, status) = if !link.connected() {
        let text = if sync.enforceable() {
            "No robot connection: sent once it connects"
        } else if sync.held_back() {
            "No robot connection: sent once a robot has this auto"
        } else {
            "No robot connection"
        };
        (Tone::Wait, "unplug", text.to_owned())
    } else if name.is_empty() {
        (
            Tone::Idle,
            "route",
            "Tap an auto below, then tap Select".to_owned(),
        )
    } else if mirrored {
        (
            Tone::Idle,
            "bot",
            "Set on the robot, not chosen here".to_owned(),
        )
    } else if sync.unavailable() {
        (
            Tone::Bad,
            "triangle-alert",
            "Not available on this robot".to_owned(),
        )
    } else if sync.held_back() {
        (
            Tone::Wait,
            "clock-alert",
            "Held back until the robot lists this auto".to_owned(),
        )
    } else {
        let validity = sync.validity(link, &name);
        if matches!(validity, Validity::NotOnRobot | Validity::LoadFailed) {
            (Tone::Bad, "triangle-alert", validity.text().to_owned())
        } else if !sync.robot_known(link) {
            (
                Tone::Wait,
                "clock-alert",
                "Not confirmed: the robot is not reporting its auto".to_owned(),
            )
        } else if sync.robot_confirms_selection(link) {
            (
                Tone::Good,
                "circle-check",
                "Confirmed by the robot".to_owned(),
            )
        } else {
            let robot = title(&sync.robot_auto(link));
            if sync.locked(link) {
                (
                    Tone::Bad,
                    "triangle-alert",
                    format!("Not confirmed: the robot has {robot}"),
                )
            } else {
                (
                    Tone::Wait,
                    "clock-alert",
                    format!("Not confirmed yet: the robot has {robot}"),
                )
            }
        }
    };
    Choice {
        label,
        name,
        tone,
        icon,
        status,
    }
}

pub fn title_of(name: &str, display: impl Fn(&str) -> String) -> String {
    if name == NONE {
        "No Auto".to_owned()
    } else {
        display(name)
    }
}

#[cfg(test)]
mod tests {
    use dash_core::request_state::{FakeLink, RequestTopics, Value};
    use dash_core::selection_sync::{
        AutoSelectionSync, LOCK_TOPIC, NONE, PP_SELECTED_AUTO_VALID, PP_VALID_AUTOS,
    };

    use super::{Choice, Tone, current_choice, title_of};

    const REQ: &str = "/Shared/Auto/Request";
    const STATE: &str = "/Shared/Auto/State";

    fn choice(stored: &str, link: &FakeLink) -> Choice {
        let topics = RequestTopics {
            request: REQ.into(),
            state: STATE.into(),
        };
        let mut sync = AutoSelectionSync::new(topics, stored);
        sync.set_library(link, vec!["Left".into(), "Right".into()], 0);
        current_choice(&sync, link, |n| title_of(n, str::to_owned))
    }

    fn up(state: Option<&str>) -> FakeLink {
        let mut link = FakeLink {
            up: true,
            ..Default::default()
        };
        if let Some(s) = state {
            link.set(STATE, Value::String(s.into()));
        }
        link
    }

    #[test]
    fn confirmed_only_when_the_robot_reports_the_choice() {
        let c = choice("Left", &up(Some("Left")));
        assert_eq!((c.name.as_str(), c.tone), ("Left", Tone::Good));

        let c = choice("Left", &up(Some("Right")));
        assert_eq!(c.tone, Tone::Wait);
        assert_eq!(c.status, "Not confirmed yet: the robot has Right");

        let c = choice("Left", &up(Some(NONE)));
        assert_eq!(c.status, "Not confirmed yet: the robot has No Auto");

        assert_eq!(choice("Left", &up(None)).tone, Tone::Wait);
        assert_eq!(choice(NONE, &up(Some(NONE))).tone, Tone::Good);
    }

    #[test]
    fn a_mismatch_is_an_error_once_locked() {
        let mut link = up(Some("Right"));
        link.set(LOCK_TOPIC, Value::Bool(true));
        let c = choice("Left", &link);
        assert_eq!(c.tone, Tone::Bad);
        assert_eq!(c.status, "Not confirmed: the robot has Right");
    }

    #[test]
    fn disconnected_never_looks_confirmed() {
        let mut link = up(Some("Left"));
        link.up = false;
        let c = choice("Left", &link);
        assert_eq!((c.name.as_str(), c.tone), ("Left", Tone::Wait));
        assert_eq!(c.icon, "unplug");
        assert_eq!(choice("", &link).status, "No robot connection");
    }

    #[test]
    fn the_robot_refusing_the_auto_wins_over_waiting() {
        let mut link = up(Some("Right"));
        link.set(PP_VALID_AUTOS, Value::StringArray(vec!["Right".into()]));
        assert_eq!(choice("Left", &link).tone, Tone::Bad);

        let mut link = up(Some("Left"));
        link.set(PP_SELECTED_AUTO_VALID, Value::Bool(false));
        assert_eq!(choice("Left", &link).tone, Tone::Bad);
    }

    #[test]
    fn a_choice_this_robot_lacks_is_shown_as_unavailable() {
        let mut link = up(Some("Right"));
        assert_eq!(
            choice("New", &link).status,
            "Held back until the robot lists this auto"
        );
        link.set(PP_VALID_AUTOS, Value::StringArray(vec!["Right".into()]));
        let c = choice("New", &link);
        assert_eq!((c.name.as_str(), c.tone), ("New", Tone::Bad));
        assert_eq!(c.status, "Not available on this robot");
        link.up = false;
        assert_eq!(
            choice("New", &link).status,
            "No robot connection: sent once a robot has this auto"
        );
    }

    #[test]
    fn nothing_chosen_mirrors_the_robot() {
        let c = choice("", &up(Some("right")));
        assert_eq!((c.label, c.name.as_str()), ("Auto on the robot", "Right"));
        assert_eq!(c.tone, Tone::Idle);
        let c = choice("", &up(Some(NONE)));
        assert_eq!((c.label, c.name.as_str()), ("Selected auto", ""));
    }
}
