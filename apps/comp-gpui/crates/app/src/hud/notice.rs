//! What the driver has to know besides the view: that the robot cannot drive or that what is on
//! screen is old, large at the top; everything calmer small at the bottom.

use dash_core::drive_state::DriveState;
use dash_core::match_model::Banner;
use gpui_kit::*;

use crate::icons::lucide;
use crate::theme::{BLACK, HUD_DESIGN, INTER, OUTLINE, RED_500, WHITE, YELLOW, ZINC_300, alpha, u, weight};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Warning {
    Estop,
    Disabled,
    LinkLost(Banner),
}

impl Warning {
    /// `state` is the last one known. Without one there has been no robot to lose.
    pub fn of(state: Option<DriveState>, banner: Banner) -> Option<Self> {
        let state = state?;
        if banner != Banner::None {
            return Some(Self::LinkLost(banner));
        }
        match state {
            DriveState::Estop => Some(Self::Estop),
            DriveState::Fault => Some(Self::Disabled),
            _ => None,
        }
    }

    fn texts(self) -> (&'static str, &'static str) {
        match self {
            Self::Estop => ("E-STOP", "Restart the robot to drive again"),
            Self::Disabled => ("ROBOT DISABLED", "The match is still running"),
            Self::LinkLost(Banner::Disconnected) => {
                ("CONNECTION LOST", "Showing what was last known")
            }
            Self::LinkLost(Banner::NoData) => ("NO ROBOT DATA", "Showing what was last known"),
            Self::LinkLost(_) => ("ROBOT DATA STOPPED", "Showing what was last known"),
        }
    }

    pub fn render(self) -> impl IntoElement {
        let (title, detail) = self.texts();
        let (icon, fill, text) = match self {
            Self::Estop => ("octagon-x", RED_500, WHITE),
            Self::Disabled => ("triangle-alert", RED_500, WHITE),
            Self::LinkLost(_) => ("unplug", YELLOW, BLACK),
        };
        div()
            .absolute()
            .left_0()
            .top(u(28.))
            .w(u(HUD_DESIGN.width))
            .flex()
            .justify_center()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(22.))
                    .pl(u(28.))
                    .pr(u(36.))
                    .py(u(16.))
                    .rounded(u(24.))
                    .bg(fill)
                    .text_color(text)
                    .font_family(INTER)
                    .whitespace_nowrap()
                    .child(lucide(icon, 60., text))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .font_weight(weight(700))
                                    .text_size(u(48.))
                                    .line_height(u(54.))
                                    .child(title),
                            )
                            .child(
                                div()
                                    .font_weight(weight(500))
                                    .text_size(u(24.))
                                    .line_height(u(32.))
                                    .child(detail),
                            ),
                    ),
            )
    }
}

/// Before there ever was a robot.
pub fn waiting(banner: Banner) -> &'static str {
    match banner {
        Banner::NoData => "Connected, waiting for robot data",
        _ => "Waiting for the robot",
    }
}

pub fn chip(icon: &'static str, text: impl Into<SharedString>, color: Rgba) -> Div {
    div()
        .flex()
        .items_center()
        .gap(u(12.))
        .h(u(50.))
        .px(u(20.))
        .rounded_full()
        .border(u(2.))
        .border_color(OUTLINE)
        .bg(alpha(BLACK, 0.72))
        .font_family(INTER)
        .font_weight(weight(500))
        .text_size(u(24.))
        .text_color(color)
        .whitespace_nowrap()
        .child(lucide(icon, 26., color))
        .child(text.into())
}

pub fn calm_chip(icon: &'static str, text: &'static str) -> Div {
    chip(icon, text, ZINC_300)
}

#[cfg(test)]
mod tests {
    use dash_core::drive_state::DriveState;
    use dash_core::match_model::Banner;

    use super::Warning;

    #[test]
    fn warnings_need_a_robot_and_old_data_comes_first() {
        use Banner as B;
        use DriveState as D;
        assert_eq!(Warning::of(None, B::Disconnected), None);
        assert_eq!(Warning::of(Some(D::Human), B::None), None);
        assert_eq!(Warning::of(Some(D::Hold), B::None), None);
        assert_eq!(Warning::of(Some(D::Fault), B::None), Some(Warning::Disabled));
        assert_eq!(Warning::of(Some(D::Estop), B::None), Some(Warning::Estop));
        assert_eq!(
            Warning::of(Some(D::Estop), B::Stale),
            Some(Warning::LinkLost(B::Stale))
        );
    }
}
