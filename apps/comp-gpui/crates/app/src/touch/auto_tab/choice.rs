//! What the top of the Auto tab says about the current choice: which auto it
//! is and whether the robot has it.

use dash_core::dash::auto_select::{NONE, Status};
use dash_core::dash::wire::AckResult;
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

fn refused(result: AckResult) -> &'static str {
    match result {
        AckResult::NotAllowed => "Refused: the robot does not allow it now",
        AckResult::BadArguments => "Refused: the robot does not have this auto",
        AckResult::UnknownCommand => "Refused: the robot cannot select autos",
        AckResult::WrongBootId => "Refused: the robot had restarted. Tap Retry",
        AckResult::Applied
        | AckResult::Malformed
        | AckResult::EngageRefused
        | AckResult::Other(_) => "Refused by the robot",
    }
}

pub fn current_choice(status: &Status, title: impl Fn(&str) -> String) -> Choice {
    const SELECTED: &str = "Selected auto";
    const ON_ROBOT: &str = "Auto on the robot";
    let bad = |label, name: &str, status: String| Choice {
        label,
        name: name.to_owned(),
        tone: Tone::Bad,
        icon: "triangle-alert",
        status,
    };
    let wait = |label, name: &str, status: &str| Choice {
        label,
        name: name.to_owned(),
        tone: Tone::Wait,
        icon: "clock-alert",
        status: status.to_owned(),
    };
    match status {
        Status::NoLink(robot) => Choice {
            label: if robot.is_some() { ON_ROBOT } else { SELECTED },
            name: robot.clone().unwrap_or_default(),
            tone: Tone::Wait,
            icon: "unplug",
            status: if robot.is_some() {
                "No robot connection: last reported, not confirmed".to_owned()
            } else {
                "No robot connection".to_owned()
            },
        },
        Status::Unavailable => wait(SELECTED, "", "The robot is not reporting its autos"),
        Status::Nothing => Choice {
            label: SELECTED,
            name: String::new(),
            tone: Tone::Idle,
            icon: "route",
            status: "Tap an auto below, then tap Select".to_owned(),
        },
        Status::Robot(r) => Choice {
            label: ON_ROBOT,
            name: r.clone(),
            tone: Tone::Idle,
            icon: "bot",
            status: "Set on the robot, not chosen here".to_owned(),
        },
        Status::Confirmed(c) => Choice {
            label: SELECTED,
            name: c.clone(),
            tone: Tone::Good,
            icon: "circle-check",
            status: "Confirmed by the robot".to_owned(),
        },
        Status::Sending(c) => wait(SELECTED, c, "Sent: waiting for the robot to confirm"),
        Status::Applied(c) => wait(SELECTED, c, "Accepted: waiting for the robot to report it"),
        Status::Mismatch { choice, robot } => bad(
            SELECTED,
            choice,
            format!("Not confirmed: the robot has {}", title(robot)),
        ),
        Status::Refused { choice, result } => bad(SELECTED, choice, refused(*result).to_owned()),
        Status::NoAnswer(c) => bad(
            SELECTED,
            c,
            "Not confirmed: no answer from the robot. Tap Retry".to_owned(),
        ),
        Status::RestartedBeforeAnswer(c) => bad(
            SELECTED,
            c,
            "Not confirmed: the robot restarted. Tap Retry".to_owned(),
        ),
        Status::NotSent(c) => bad(SELECTED, c, "Not sent: no robot connection".to_owned()),
        Status::Restarted { was, now } => Choice {
            label: ON_ROBOT,
            name: now.clone(),
            tone: Tone::Bad,
            icon: "rotate-ccw",
            status: format!("The robot restarted and dropped {}", title(was)),
        },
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
    use dash_core::dash::auto_select::{NONE, Status};
    use dash_core::dash::wire::AckResult;

    use super::{Choice, Tone, current_choice, title_of};

    fn choice(status: Status) -> Choice {
        current_choice(&status, |n| title_of(n, str::to_owned))
    }

    #[test]
    fn only_a_confirmation_looks_good() {
        let s = |n: &str| n.to_owned();
        let good: Vec<Tone> = [
            Status::Confirmed(s("Left")),
            Status::Sending(s("Left")),
            Status::Applied(s("Left")),
            Status::Robot(s("Left")),
            Status::NoLink(Some(s("Left"))),
            Status::NoAnswer(s("Left")),
        ]
        .into_iter()
        .map(|st| choice(st).tone)
        .collect();
        assert_eq!(
            good,
            [
                Tone::Good,
                Tone::Wait,
                Tone::Wait,
                Tone::Idle,
                Tone::Wait,
                Tone::Bad
            ]
        );
    }

    #[test]
    fn failures_say_why_and_offer_a_retry() {
        let c = choice(Status::NoAnswer("Left".into()));
        assert_eq!((c.name.as_str(), c.tone), ("Left", Tone::Bad));
        assert!(c.status.contains("Retry"));
        let c = choice(Status::Refused {
            choice: "Left".into(),
            result: AckResult::BadArguments,
        });
        assert_eq!(c.status, "Refused: the robot does not have this auto");
        let c = choice(Status::Mismatch {
            choice: "Left".into(),
            robot: NONE.into(),
        });
        assert_eq!(c.status, "Not confirmed: the robot has No Auto");
        assert!(
            choice(Status::RestartedBeforeAnswer("Left".into()))
                .status
                .contains("restarted")
        );
    }

    #[test]
    fn disconnected_never_looks_confirmed() {
        let c = choice(Status::NoLink(Some("Left".into())));
        assert_eq!(
            (c.label, c.name.as_str(), c.icon),
            ("Auto on the robot", "Left", "unplug")
        );
        assert_eq!(choice(Status::NoLink(None)).status, "No robot connection");
    }

    #[test]
    fn a_restart_that_lost_the_auto_is_an_error() {
        let c = choice(Status::Restarted {
            was: "Left".into(),
            now: NONE.into(),
        });
        assert_eq!((c.name.as_str(), c.tone), (NONE, Tone::Bad));
        assert_eq!(c.status, "The robot restarted and dropped Left");
    }
}
