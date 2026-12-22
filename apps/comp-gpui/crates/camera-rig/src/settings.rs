use std::f64::consts::{FRAC_PI_2, PI};

use dash_core::field::Vec3;

/// A camera on a sphere around a point `look_ahead` meters past the robot, the way the camera
/// faces. `polar` is measured down from straight up, `target_height` from the robot's origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Framing {
    pub distance: f64,
    pub polar: f64,
    pub target_height: f64,
    pub look_ahead: f64,
    pub fov_y_deg: f64,
}

/// Times are seconds until 98% of a change is done.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RigSettings {
    pub human: Framing,
    pub ai: Framing,
    pub parked: Framing,
    /// Where the parked camera stands around the robot: 0 is its front, +90 deg its left.
    pub parked_azimuth: f64,

    pub to_human_s: f64,
    pub to_ai_s: f64,
    pub to_parked_s: f64,
    pub from_parked_s: f64,
    /// A turn the camera was making when its goal changed dies out in this
    /// long, instead of carrying it on the wrong way.
    pub turn_coast_s: f64,
    pub field_fade_out_s: f64,
    pub field_fade_in_s: f64,
    /// A robot that cuts to a new pose over the field as the view changes fades out as it was,
    /// in this long, and then back in where it is.
    pub robot_fade_out_s: f64,
    pub robot_fade_in_s: f64,

    /// A pose missing for longer than this glides back into view instead of
    /// being treated as one late sample.
    pub pose_gap_s: f64,
    pub pose_return_s: f64,

    /// Natural frequency (rad/s) of the critically damped AI heading follow.
    pub chase_response: f64,
    /// Fastest the AI camera turns, rad/s.
    pub chase_max_rate: f64,
    /// Robot yaw rates (rad/s) between which the AI camera stops following
    /// the heading and waits for the spin to end.
    pub spin_follow_below: f64,
    pub spin_hold_above: f64,
    pub spin_smoothing_s: f64,

    /// How far a dragged pixel turns the view. The touchscreen's 515 px high
    /// robot view turned half a circle over its height.
    pub peek_rad_per_px: f64,
    /// Polar angles past which a drag only stretches the view.
    pub peek_polar: [f64; 2],
    /// Furthest a drag stretches the view past either, rad, or less where the
    /// camera would come nearer to looking straight down or level.
    pub peek_stretch: f64,
    /// Past a limit the view follows 1 / stiffness of the finger at first, and
    /// is stretched half as far as it can be once the finger is stiffness times
    /// that far past.
    pub peek_stretch_stiffness: f64,
    /// From the last finger lifting to the stretch being gone.
    pub peek_settle_s: f64,
    /// Nearest and farthest zoom, as a factor on the framing's distance.
    pub driving_zoom: [f64; 2],
    pub parked_zoom: [f64; 2],
    /// From the last finger lifting to the start of the return, and its length.
    /// The return eases in and out.
    pub peek_wait_s: f64,
    pub peek_return_s: f64,

    /// sRGB, 0..1.
    pub path_ai_color: [f64; 3],
    pub path_human_color: [f64; 3],
    pub path_opacity: f64,
}

impl Default for RigSettings {
    fn default() -> Self {
        let eye = Vec3::new(1.38, 0.45, 1.38);
        let look = Vec3::new(0.0, 0.25, 0.0);
        let parked_distance = eye.distance_to(look);
        Self {
            human: Framing {
                distance: 5.8,
                polar: 54f64.to_radians(),
                target_height: 0.15,
                look_ahead: 0.9,
                fov_y_deg: 50.0,
            },
            ai: Framing {
                distance: 5.2,
                polar: 57f64.to_radians(),
                target_height: 0.15,
                look_ahead: 1.35,
                fov_y_deg: 50.0,
            },
            parked: Framing {
                distance: parked_distance,
                polar: ((eye.y - look.y) / parked_distance).acos(),
                target_height: look.y,
                look_ahead: 0.0,
                fov_y_deg: 50.0,
            },
            parked_azimuth: FRAC_PI_2 / 2.0,

            to_human_s: 1.0,
            to_ai_s: 1.0,
            to_parked_s: 1.1,
            from_parked_s: 0.8,
            turn_coast_s: 0.2,
            field_fade_out_s: 0.4,
            field_fade_in_s: 1.0,
            robot_fade_out_s: 0.12,
            robot_fade_in_s: 0.25,

            pose_gap_s: 0.25,
            pose_return_s: 0.5,

            chase_response: 8.0,
            chase_max_rate: 2.6,
            spin_follow_below: 2.0,
            spin_hold_above: 4.0,
            spin_smoothing_s: 0.1,

            peek_rad_per_px: PI / 515.0,
            peek_polar: [0.26, FRAC_PI_2 - 0.24],
            peek_stretch: 0.21,
            peek_stretch_stiffness: 1.5,
            peek_settle_s: 0.45,
            // The minimap's 2 to 11.05 m around its 6.525 m follow camera.
            driving_zoom: [2.0 / 6.525, 11.05 / 6.525],
            parked_zoom: [0.5 / parked_distance, 4.0 / parked_distance],
            peek_wait_s: 1.0,
            peek_return_s: 0.6,

            path_ai_color: rgb(0x1a73ff),
            path_human_color: rgb(0xa3a7ad),
            path_opacity: 1.0,
        }
    }
}

fn rgb(hex: u32) -> [f64; 3] {
    [16, 8, 0].map(|shift| ((hex >> shift) & 0xff) as f64 / 255.0)
}
