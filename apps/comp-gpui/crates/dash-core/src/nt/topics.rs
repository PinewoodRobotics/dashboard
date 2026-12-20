//! Every topic the dashboard reads or writes (core/nt/topics.gd).

use super::protocol::SubOptions;

pub const MATCH_STATE_PREFIX: &str = "/matchhud/state/";

/// Every /matchhud/state/* topic the robot publishes (MatchStatusSubsystem.java).
pub const MATCH_STATE: [(&str, &str); 28] = [
    ("seq", "int"),
    ("robot_time_us", "int"),
    ("connected", "boolean"),
    ("is_red_alliance", "boolean"),
    ("enabled", "boolean"),
    ("autonomous", "boolean"),
    ("game_specific_message", "string"),
    ("match_phase", "int"),
    ("hub_status", "int"),
    ("header_color", "int"),
    ("total_time_remaining_s", "double"),
    ("period_time_remaining_s", "double"),
    ("shift_time_remaining_s", "double"),
    ("shift_time_with_buffer_s", "double"),
    ("buffer_remaining_s", "double"),
    ("is_shooting", "boolean"),
    ("show_shift_indicator", "boolean"),
    ("show_buffer", "boolean"),
    ("robot_pose_x_m", "double"),
    ("robot_pose_y_m", "double"),
    ("robot_heading_rad", "double"),
    ("robot_pose_valid", "boolean"),
    ("auto_align_active", "boolean"),
    ("auto_align_distance_m", "double"),
    ("auto_align_ready", "boolean"),
    ("driver_override", "boolean"),
    ("aim_mode", "int"),
    ("camera_topic", "string"),
];

pub const JOINT_WRIST: &str = "/AdvantageKit/RealOutputs/IntakeSubsystem/WristPosition";
pub const JOINT_TURRET: &str = "/AdvantageKit/RealOutputs/Turret/PositionRot";
pub const JOINT_CLIMBER: &str = "/AdvantageKit/RealOutputs/Climber/CurrentHeightMeters";
pub const JOINT_TOPICS: [&str; 3] = [JOINT_WRIST, JOINT_TURRET, JOINT_CLIMBER];

pub const LANE_ADJUSTING_VELOCITY: &str = "/AdvantageKit/RealOutputs/SwerveSubsystem/AdjustingVelocity";

pub const PP_CURRENT_SELECTED_AUTO: &str = "/AdvantageKit/RealOutputs/PathPlanner/CurrentSelectedAuto";
pub const PP_SELECTED_AUTO_VALID: &str = "/AdvantageKit/RealOutputs/PathPlanner/SelectedAutoValid";
pub const PP_VALID_AUTOS: &str = "/AdvantageKit/RealOutputs/PathPlanner/ValidNames/Autos";
/// Optional: published only by robot code with the README's snippet.
pub const PP_DEPLOY_HASH: &str = "/AdvantageKit/RealOutputs/PathPlanner/DeployHash";

/// Published by WPILib itself: enabled, e-stop and the like as bits.
pub const FMS_CONTROL_DATA: &str = "/FMSInfo/FMSControlData";

pub const PERIODIC_FAST: f64 = 0.02;
pub const PERIODIC_DEFAULT: f64 = 0.1;

pub fn match_topic(key: &str) -> String {
    format!("{MATCH_STATE_PREFIX}{key}")
}

#[derive(Clone, Debug, PartialEq)]
pub struct SubscriptionGroup {
    pub topics: Vec<String>,
    pub options: SubOptions,
}

/// Sent in one batch on connect: the match table and the joints at 20 ms,
/// everything else at the server default 100 ms. `auto_state` is the State
/// topic of the auto selection's Request/State pair.
pub fn subscription_groups(auto_state: &str) -> Vec<SubscriptionGroup> {
    let slow = [
        LANE_ADJUSTING_VELOCITY,
        auto_state,
        PP_CURRENT_SELECTED_AUTO,
        PP_SELECTED_AUTO_VALID,
        PP_VALID_AUTOS,
        PP_DEPLOY_HASH,
        FMS_CONTROL_DATA,
    ]
    .map(String::from)
    .to_vec();
    vec![
        SubscriptionGroup {
            topics: vec![MATCH_STATE_PREFIX.into()],
            options: SubOptions {
                prefix: true,
                periodic: Some(PERIODIC_FAST),
                ..Default::default()
            },
        },
        SubscriptionGroup {
            topics: JOINT_TOPICS.map(String::from).to_vec(),
            options: SubOptions {
                periodic: Some(PERIODIC_FAST),
                ..Default::default()
            },
        },
        SubscriptionGroup {
            topics: slow,
            options: SubOptions {
                periodic: Some(PERIODIC_DEFAULT),
                ..Default::default()
            },
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_cover_every_read_topic() {
        let g = subscription_groups("/Shared/PathPlanner/SelectedPath/State");
        assert_eq!(g.len(), 3);
        assert!(g[0].options.prefix);
        assert_eq!(g[0].topics, vec!["/matchhud/state/".to_string()]);
        assert_eq!(g[1].topics.len(), 3);
        assert_eq!(g[2].topics.len(), 7);
        assert!(g[2].topics.contains(&"/Shared/PathPlanner/SelectedPath/State".to_string()));
        assert_eq!(match_topic("seq"), "/matchhud/state/seq");
    }
}
