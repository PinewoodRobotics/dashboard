//! The blocking bar, top centre: the robot cannot be driven, or what is on screen is old.

use dash_core::dash::{DriveState, Link};
use gpui_kit::*;

use super::{BAR_AMBER, BAR_RED, INK, MARGIN, PAD_X, RADIUS, UNIT_H, soft_shadow};
use crate::icons::lucide;
use crate::theme::{HUD_DESIGN, INTER, WHITE, u, weight};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Warning {
    Estop,
    Disabled,
    LinkLost,
}

impl Warning {
    /// `state` is the last one known. Without one there has been no robot to lose.
    pub fn of(state: Option<DriveState>, link: Link) -> Option<Self> {
        let state = state?;
        if link != Link::Live {
            return Some(Self::LinkLost);
        }
        match state {
            DriveState::Estop => Some(Self::Estop),
            DriveState::Fault => Some(Self::Disabled),
            _ => None,
        }
    }

    fn says(self) -> &'static str {
        match self {
            Self::Estop => "E-stopped: restart the robot to drive",
            Self::Disabled => "Robot is disabled",
            Self::LinkLost => "Lost the link to the robot",
        }
    }

    pub fn render(self, rem: f32) -> impl IntoElement {
        let (icon, fill, ink) = match self {
            Self::Estop => ("octagon-x", BAR_RED, WHITE),
            Self::Disabled => ("octagon-pause", BAR_RED, WHITE),
            Self::LinkLost => ("unplug", BAR_AMBER, INK),
        };
        div()
            .absolute()
            .left_0()
            .top(u(MARGIN))
            .w(u(HUD_DESIGN.width))
            .flex()
            .justify_center()
            .child(
                div()
                    .h(u(UNIT_H))
                    .px(u(PAD_X))
                    .flex()
                    .items_center()
                    .gap(u(16.))
                    .rounded(u(RADIUS))
                    .bg(fill)
                    .shadow(vec![soft_shadow(rem, 6.0, 28.0, 0.45)])
                    .text_color(ink)
                    .font_family(INTER)
                    .font_weight(weight(600))
                    .text_size(u(30.))
                    .whitespace_nowrap()
                    .child(lucide(icon, 32., ink))
                    .child(self.says()),
            )
    }
}

#[cfg(test)]
mod tests {
    use dash_core::dash::{DriveState, Link};

    use super::Warning;

    #[test]
    fn warnings_need_a_robot_and_old_data_comes_first() {
        use DriveState as D;
        use Link as L;
        assert_eq!(Warning::of(None, L::NoLink), None);
        assert_eq!(Warning::of(Some(D::Human), L::Live), None);
        assert_eq!(
            Warning::of(Some(D::Hold), L::Live),
            None,
            "a pause keeps the field up"
        );
        assert_eq!(
            Warning::of(Some(D::Fault), L::Live),
            Some(Warning::Disabled)
        );
        assert_eq!(Warning::of(Some(D::Estop), L::Live), Some(Warning::Estop));
        assert_eq!(
            Warning::of(Some(D::Estop), L::Stale),
            Some(Warning::LinkLost)
        );
    }

    #[test]
    fn each_bar_is_one_short_sentence() {
        assert_eq!(
            Warning::Estop.says(),
            "E-stopped: restart the robot to drive"
        );
        assert_eq!(Warning::Disabled.says(), "Robot is disabled");
        assert_eq!(Warning::LinkLost.says(), "Lost the link to the robot");
    }
}
