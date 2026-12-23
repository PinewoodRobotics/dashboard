//! The heads-up view's camera: one field and robot scene, framed for human
//! driving, AI driving or a parked robot, in the world frame of
//! `dash_core::field::frame`.
//!
//! The view is always the current mode's goal plus an offset that decays to
//! zero. A change of goal only re-measures the offset, so any change can be
//! interrupted without a jump. Looking around by hand is a third layer on top
//! of both, which the first two do not know about.

mod motion;
mod peek;
mod settings;

use std::f64::consts::{FRAC_PI_2, PI};

use dash_core::field::{CameraMode, MinimapCamera, PoseSmoother, Vec3, frame, wrap};

use motion::{ChaseHeading, Decay, response_for};
pub use peek::{FingerId, PeekInput};
use peek::{Peek, PitchRange, Turn};
pub use settings::{Framing, RigSettings};

const MAX_FRAME_S: f64 = 0.25;
const MAX_STEP_S: f64 = 1.0 / 240.0;
/// Nearest the camera comes to looking straight down and to looking level.
const POLAR_RANGE: [f64; 2] = [0.05, FRAC_PI_2 - 0.03];
/// Farther or more turned than this from one sample to the next, the robot
/// cannot have driven there. Turned that far it always jumps; moved that far it
/// jumps where a slide would be seen against a moving camera or no field.
const LEAP_M: f64 = 0.3;
const LEAP_RAD: f64 = 30.0 * PI / 180.0;
/// A turn swept while the view changes would hand its speed to the camera.
const LEAP_RAD_CHANGING_VIEW: f64 = 10.0 * PI / 180.0;

/// A pose the robot cannot have driven to: the sample, and where to draw the
/// robot now.
#[derive(Clone, Copy, Debug)]
struct Leap {
    sample: RobotPose,
    robot: RobotPose,
    glide: bool,
    /// A cut the robot fades through: one it could not have driven, as the view changes.
    fade: bool,
}

#[derive(Clone, Copy, Debug)]
struct Cut {
    /// The heading the robot was drawn at before it, which it keeps while it fades out.
    heading: f64,
    elapsed: f64,
}

impl Cut {
    fn is_leaving(self, s: &RigSettings) -> bool {
        self.elapsed < s.robot_fade_out_s
    }

    fn is_over(self, s: &RigSettings) -> bool {
        self.elapsed >= s.robot_fade_out_s + s.robot_fade_in_s
    }

    fn opacity(self, s: &RigSettings) -> f64 {
        if self.is_leaving(s) {
            1.0 - smoothstep(self.elapsed / s.robot_fade_out_s)
        } else {
            smoothstep((self.elapsed - s.robot_fade_out_s) / s.robot_fade_in_s)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Human,
    Ai,
    Parked,
    Unknown,
}

/// WPILib blue-origin meters and radians.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RobotPose {
    pub x: f64,
    pub y: f64,
    pub heading: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RigInput {
    /// The latest raw pose; the rig does the smoothing.
    pub pose: Option<RobotPose>,
    /// False while `pose` is a stale or invalid leftover, which holds the view.
    pub pose_trusted: bool,
    pub is_red: Option<bool>,
    pub mode: Mode,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathLine {
    /// sRGB, 0..1.
    pub color: [f64; 3],
    pub opacity: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraView {
    pub position: Vec3,
    pub target: Vec3,
    /// Unit quaternion (x, y, z, w) for a camera that looks down -Z with +Y up.
    pub rotation: [f64; 4],
    pub fov_y_deg: f64,
    pub field_opacity: f64,
    pub path: PathLine,
    /// The robot, smoothed so that it cannot jitter against the camera. `None`
    /// until a first trusted pose.
    pub robot: Option<RobotPose>,
    /// How to draw it: as `robot`, unless it is fading through a cut.
    pub robot_shown: Option<ShownRobot>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShownRobot {
    pub pose: RobotPose,
    pub opacity: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum View {
    Human { is_red: bool },
    Ai,
    Parked,
}

impl View {
    fn field_opacity(self) -> f64 {
        if self == View::Parked { 0.0 } else { 1.0 }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Tracked {
    robot: PoseSmoother,
    chase: ChaseHeading,
}

const CHANNELS: usize = 8;
const CENTER_X: usize = 0;
const CENTER_Z: usize = 2;
const AZIMUTH: usize = 3;
const POLAR: usize = 4;
const DISTANCE: usize = 5;
const LOOK_AHEAD: usize = 7;

#[derive(Clone, Copy, Debug)]
struct Orbit {
    /// The robot's place on the field, at the height the camera aims at.
    center: Vec3,
    azimuth: f64,
    polar: f64,
    distance: f64,
    fov_y_deg: f64,
    look_ahead: f64,
}

impl Orbit {
    fn channels(self) -> [f64; CHANNELS] {
        [
            self.center.x,
            self.center.y,
            self.center.z,
            self.azimuth,
            self.polar,
            self.distance,
            self.fov_y_deg,
            self.look_ahead,
        ]
    }

    fn from_channels(
        [x, y, z, azimuth, polar, distance, fov_y_deg, look_ahead]: [f64; CHANNELS],
    ) -> Self {
        Self {
            center: Vec3::new(x, y, z),
            azimuth,
            polar,
            distance,
            fov_y_deg,
            look_ahead,
        }
    }

    fn minus(self, other: Orbit) -> [f64; CHANNELS] {
        let (a, b) = (self.channels(), other.channels());
        std::array::from_fn(|i| a[i] - b[i])
    }

    /// Turns and zooms around the robot itself, which keeps its place in the
    /// picture: what the camera sees ahead of it turns and shrinks along.
    fn peeked(self, turn: Turn) -> Self {
        Self {
            azimuth: self.azimuth + turn.yaw,
            polar: self.polar + turn.pitch,
            distance: self.distance * turn.zoom,
            look_ahead: self.look_ahead * turn.zoom,
            ..self
        }
    }

    fn target(self) -> Vec3 {
        let (sa, ca) = self.azimuth.sin_cos();
        Vec3::new(
            self.center.x - self.look_ahead * sa,
            self.center.y,
            self.center.z - self.look_ahead * ca,
        )
    }

    fn position(self) -> Vec3 {
        let target = self.target();
        let (sp, cp) = self.polar.sin_cos();
        let (sa, ca) = self.azimuth.sin_cos();
        Vec3::new(
            target.x + self.distance * sp * sa,
            target.y + self.distance * cp,
            target.z + self.distance * sp * ca,
        )
    }

    fn rotation(self) -> [f64; 4] {
        let (sy, cy) = (self.azimuth / 2.0).sin_cos();
        let (sx, cx) = ((self.polar - FRAC_PI_2) / 2.0).sin_cos();
        [cy * sx, sy * cx, -sy * sx, cy * cx]
    }
}

#[derive(Clone, Debug)]
pub struct CameraRig {
    settings: RigSettings,
    started: bool,
    view: View,
    /// The view the driving asks for, which waits for the fingers to lift.
    wanted: View,
    is_red: bool,
    now: Tracked,
    /// `now` one step earlier, for the goal's velocity.
    before: Tracked,
    step_s: f64,
    sample_from: RobotPose,
    sample_to: RobotPose,
    robot_seen: bool,
    missing_s: f64,
    offset: [Decay; CHANNELS],
    offset_response: f64,
    /// The azimuth's turn from before a change of goal that would not go its way.
    coast: Decay,
    /// The drawn robot's heading on top of its pose, while it glides back.
    robot_turn: Decay,
    fade: Decay,
    path_is_ai: bool,
    path_tint: Decay,
    path_shown: bool,
    cut: Option<Cut>,
    peek: Peek,
}

impl Default for CameraRig {
    fn default() -> Self {
        Self::new(RigSettings::default())
    }
}

impl CameraRig {
    pub fn new(settings: RigSettings) -> Self {
        let center = RobotPose {
            x: frame::HALF_LENGTH_M,
            y: frame::HALF_WIDTH_M,
            heading: 0.0,
        };
        let mut robot = PoseSmoother::default();
        robot.snap(center.x, center.y, center.heading);
        let tracked = Tracked {
            robot,
            chase: ChaseHeading::default(),
        };
        Self {
            settings,
            started: false,
            view: View::Parked,
            wanted: View::Parked,
            is_red: false,
            now: tracked,
            before: tracked,
            step_s: MAX_STEP_S,
            sample_from: center,
            sample_to: center,
            robot_seen: false,
            missing_s: 0.0,
            offset: [Decay::default(); CHANNELS],
            offset_response: response_for(settings.to_parked_s),
            coast: Decay::default(),
            robot_turn: Decay::default(),
            fade: Decay::default(),
            path_is_ai: false,
            path_tint: Decay::default(),
            path_shown: true,
            cut: None,
            peek: Peek::default(),
        }
    }

    pub fn settings(&self) -> &RigSettings {
        &self.settings
    }

    /// Applies at the next [`advance`](Self::advance). While a finger is down
    /// the camera stays framed as it was, and goes over to the latest driving
    /// once the last one lifts.
    pub fn peek(&mut self, input: PeekInput) {
        let zoom_limits = if self.view == View::Parked {
            self.settings.parked_zoom
        } else {
            self.settings.driving_zoom
        };
        self.peek.input(input, zoom_limits, &self.settings);
    }

    /// Lifts the fingers of a window that is gone.
    pub fn release_surface(&mut self, surface: u32) {
        self.peek.release_surface(surface);
    }

    /// Whether the last frame showed any of the path. Without one its color does
    /// not fade, so that the next appears in the color of its driving.
    pub fn set_path_shown(&mut self, shown: bool) {
        self.path_shown = shown;
    }

    /// Moves the view on by `dt` seconds. The first call starts settled, in
    /// the parked view if the mode is unknown, and around the robot even if
    /// its pose is a leftover: there is no view yet to hold.
    pub fn advance(&mut self, dt: f64, input: &RigInput) -> CameraView {
        let newest = input
            .pose
            .filter(|p| [p.x, p.y, p.heading].iter().all(|v| v.is_finite()));
        let pose = newest.filter(|_| input.pose_trusted);
        if let Some(is_red) = input.is_red {
            self.is_red = is_red;
        }
        let wanted = self.requested_view(input.mode);
        if !self.started {
            self.start(wanted, newest);
            return self.view();
        }
        let reframe = (wanted != self.view && !self.peek.is_held()).then_some(wanted);
        let elapsed = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        let dt = elapsed.min(MAX_FRAME_S);
        self.cut = self
            .cut
            .map(|cut| Cut {
                elapsed: cut.elapsed + dt,
                ..cut
            })
            .filter(|cut| !cut.is_over(&self.settings));
        let teleport = self.take_sample(pose, dt, reframe.is_some());
        let steps = (dt / MAX_STEP_S - 1e-6).ceil().max(0.0) as u32;
        for i in 1..=steps {
            let progress = f64::from(i) / f64::from(steps);
            self.step(dt / f64::from(steps), progress, dt);
        }
        self.peek.step(elapsed, self.peek_pitch(), &self.settings);
        // New state counts from this frame's time, not from the start of the
        // frame, so that the motion does not depend on the frame length.
        if let Some(leap) = teleport {
            self.teleport(leap);
        }
        if wanted != self.wanted {
            self.wanted = wanted;
            self.retint(wanted);
        }
        if !self.path_shown {
            self.path_tint = Decay::default();
        }
        if let Some(view) = reframe {
            self.change_view(view);
        }
        self.view()
    }

    fn requested_view(&self, mode: Mode) -> View {
        match (mode, self.wanted) {
            (Mode::Human, _) | (Mode::Unknown, View::Human { .. }) => View::Human {
                is_red: self.is_red,
            },
            (Mode::Ai, _) => View::Ai,
            (Mode::Parked, _) => View::Parked,
            (Mode::Unknown, view) => view,
        }
    }

    fn start(&mut self, view: View, pose: Option<RobotPose>) {
        self.started = true;
        self.view = view;
        self.wanted = view;
        self.path_is_ai = view == View::Ai;
        if let Some(p) = pose {
            self.robot_seen = true;
            self.sample_from = p;
            self.sample_to = p;
            self.now.robot.snap(p.x, p.y, p.heading);
            self.now.chase = ChaseHeading::at(p.heading);
            self.before = self.now;
        }
    }

    /// A robot that jumps takes the sample's step, so that whatever it still
    /// had to catch up with stays as it was. One that comes back starts over.
    fn take_sample(
        &mut self,
        pose: Option<RobotPose>,
        dt: f64,
        changing_view: bool,
    ) -> Option<Leap> {
        self.sample_from = self.sample_to;
        let Some(p) = pose else {
            self.missing_s += dt;
            return None;
        };
        let seen = self.robot_seen;
        let returned = !seen || self.missing_s > self.settings.pose_gap_s;
        self.robot_seen = true;
        self.missing_s = 0.0;
        let reach = (p.x - self.now.robot.x).hypot(p.y - self.now.robot.y);
        if returned {
            return Some(Leap {
                sample: p,
                robot: p,
                glide: seen && reach <= PoseSmoother::SNAP_DISTANCE_M,
                fade: false,
            });
        }
        let last = self.sample_to;
        let moved = (p.x - last.x).hypot(p.y - last.y);
        let turned = wrap(p.heading - last.heading, -PI, PI);
        let unwatched = changing_view || self.field_opacity() < 0.5;
        let most_turn = if changing_view {
            LEAP_RAD_CHANGING_VIEW
        } else {
            LEAP_RAD
        };
        if reach > PoseSmoother::SNAP_DISTANCE_M
            || turned.abs() > most_turn
            || (unwatched && moved > LEAP_M)
        {
            let at = self.now.robot;
            return Some(Leap {
                sample: p,
                robot: RobotPose {
                    x: at.x + p.x - last.x,
                    y: at.y + p.y - last.y,
                    heading: at.heading + turned,
                },
                glide: false,
                fade: changing_view
                    && (reach > PoseSmoother::SNAP_DISTANCE_M
                        || moved > LEAP_M
                        || turned.abs() > LEAP_RAD),
            });
        }
        self.sample_to = p;
        None
    }

    /// With the field hidden only the robot is visible, so the camera moves
    /// rigidly with it. Over a visible field the camera never turns abruptly:
    /// a robot back in contact nearby glides there with the camera, so that it
    /// keeps its place in the picture, and any other cuts sideways with the
    /// camera so that it stays in frame. Either way the camera keeps the
    /// velocity it had, not one from the jump. A cut as the view changes
    /// fades the robot out and back in, so that it does not snap round.
    fn teleport(&mut self, leap: Leap) {
        let old_goal = self.goal(self.view, &self.now);
        let old_velocity = self.goal_velocity(self.view);
        let (old, to) = (self.now.robot, leap.robot);
        let turn = to.heading - old.heading;
        let drawn_heading = old.heading + self.robot_turn.value;
        self.now.robot.snap(to.x, to.y, to.heading);
        self.sample_to = leap.sample;
        self.before.robot.x += to.x - old.x;
        self.before.robot.y += to.y - old.y;
        self.before.robot.heading += turn;

        if self.field_opacity() < 0.5 {
            self.now.chase.angle += turn;
            self.before.chase.angle += turn;
            let left_behind = old_goal.minus(self.goal(self.view, &self.now))[AZIMUTH];
            self.offset[AZIMUTH].value += left_behind + turn;
            self.turn_the_short_way();
            if let Some(cut) = &mut self.cut {
                cut.heading += turn;
            }
        } else if leap.glide {
            self.before.robot = self.now.robot;
            self.offset_response = response_for(self.settings.pose_return_s);
            self.robot_turn.value = wrap(self.robot_turn.value - turn, -PI, PI);
            self.rebase_offset(old_goal, old_velocity);
        } else {
            let turned = old_goal.minus(self.goal(self.view, &self.now))[AZIMUTH];
            self.offset[AZIMUTH].value += turned;
            self.turn_the_short_way();
            if leap.fade {
                self.start_cut(drawn_heading);
            }
        }
    }

    fn start_cut(&mut self, heading: f64) {
        let s = &self.settings;
        self.cut = Some(match self.cut {
            Some(cut) if cut.is_leaving(s) => cut,
            Some(cut) => Cut {
                heading,
                elapsed: s.robot_fade_out_s * inverse_smoothstep(1.0 - cut.opacity(s)),
            },
            None => Cut {
                heading,
                elapsed: 0.0,
            },
        });
    }

    fn change_view(&mut self, view: View) {
        let s = &self.settings;
        let seconds = match (self.view, view) {
            (_, View::Parked) => s.to_parked_s,
            (View::Parked, _) => s.from_parked_s,
            (_, View::Human { .. }) => s.to_human_s,
            (_, View::Ai) => s.to_ai_s,
        };
        self.offset_response = response_for(seconds);
        self.end_peek();
        let old_goal = self.goal(self.view, &self.now);
        let old_velocity = self.goal_velocity(self.view);
        self.fade.value += self.view.field_opacity() - view.field_opacity();
        self.view = view;
        self.rebase_offset(old_goal, old_velocity);
    }

    /// The path shows the driving at once, even while the camera waits.
    fn retint(&mut self, view: View) {
        if view == View::Parked {
            return;
        }
        let is_ai = view == View::Ai;
        if self.field_opacity() == 0.0 {
            self.path_tint = Decay::default();
        } else {
            self.path_tint.value += weight(self.path_is_ai) - weight(is_ai);
        }
        self.path_is_ai = is_ai;
    }

    /// Hands the peek over to the offset, with the speed of its glide or return.
    fn end_peek(&mut self) {
        let peek = std::mem::take(&mut self.peek);
        let (turn, rate) = (peek.turn(), peek.rate(&self.settings));
        let base = self.unpeeked().channels();
        for channel in [DISTANCE, LOOK_AHEAD] {
            self.offset[channel].rate *= turn.zoom;
        }
        let mut add = |channel: usize, value: f64, rate: f64| {
            let fastest = self.offset_response * value.abs();
            let offset = &mut self.offset[channel];
            offset.value += value;
            // Faster than this, the offset would swing past zero.
            offset.rate += rate.clamp(-fastest, fastest);
        };
        add(AZIMUTH, wrap(turn.yaw, -PI, PI), rate.yaw);
        add(POLAR, turn.pitch, rate.pitch);
        for channel in [DISTANCE, LOOK_AHEAD] {
            let away = base[channel] * (turn.zoom - 1.0);
            add(channel, away, base[channel] * rate.zoom);
        }
    }

    fn peek_pitch(&self) -> PitchRange {
        let home = self.unpeeked().polar;
        let [lowest, highest] = self.settings.peek_polar;
        let limits = [(lowest - home).min(0.0), (highest - home).max(0.0)];
        let room = [
            home + limits[0] - POLAR_RANGE[0],
            POLAR_RANGE[1] - home - limits[1],
        ];
        PitchRange {
            limits,
            stretch: room.map(|r| r.clamp(0.0, self.settings.peek_stretch)),
        }
    }

    /// Keeps the view and its velocity unchanged now that the goal is no longer `old_goal`.
    fn rebase_offset(&mut self, old_goal: Orbit, old_velocity: [f64; CHANNELS]) {
        let moved = old_goal.minus(self.goal(self.view, &self.now));
        let velocity = self.goal_velocity(self.view);
        for (i, o) in self.offset.iter_mut().enumerate() {
            o.value += moved[i];
            o.rate += old_velocity[i] - velocity[i];
        }
        self.turn_the_short_way();
        self.coast_against_the_turn();
    }

    /// Of the azimuth's speed, keeps what turns towards the goal without
    /// passing it. The rest coasts out quickly, which keeps the speed
    /// continuous but cannot wind the camera up.
    fn coast_against_the_turn(&mut self) {
        let offset = &mut self.offset[AZIMUTH];
        let fastest = self.offset_response * offset.value.abs();
        let kept = if offset.rate * offset.value < 0.0 {
            offset.rate.clamp(-fastest, fastest)
        } else {
            0.0
        };
        self.coast.rate += offset.rate - kept;
        offset.rate = kept;
    }

    /// Hands the turn the AI camera still has to make to get behind the robot
    /// to the offset as well, so that both go as one move, the short way.
    fn turn_the_short_way(&mut self) {
        if self.view == View::Ai {
            let ahead = self
                .now
                .chase
                .still_to_turn(self.now.robot.heading, &self.settings);
            self.now.chase.angle += ahead;
            self.before.chase.angle += ahead;
            self.offset[AZIMUTH].value -= ahead;
        }
        self.offset[AZIMUTH].value = wrap(self.offset[AZIMUTH].value, -PI, PI);
    }

    fn goal(&self, view: View, t: &Tracked) -> Orbit {
        let (framing, azimuth) = match view {
            View::Human { is_red } => (
                &self.settings.human,
                MinimapCamera::desired_theta(CameraMode::Driver, 0.0, Some(is_red)),
            ),
            View::Ai => (
                &self.settings.ai,
                MinimapCamera::desired_theta(CameraMode::Follow, t.chase.angle, None),
            ),
            View::Parked => (
                &self.settings.parked,
                frame::yaw(t.robot.heading) + self.settings.parked_azimuth,
            ),
        };
        let mut center = frame::to_world(t.robot.x, t.robot.y);
        center.y = framing.target_height;
        Orbit {
            center,
            azimuth,
            polar: framing.polar,
            distance: framing.distance,
            fov_y_deg: framing.fov_y_deg,
            look_ahead: framing.look_ahead,
        }
    }

    fn goal_velocity(&self, view: View) -> [f64; CHANNELS] {
        self.goal(view, &self.now)
            .minus(self.goal(view, &self.before))
            .map(|d| d / self.step_s)
    }

    fn step(&mut self, dt: f64, progress: f64, frame_s: f64) {
        self.before = self.now;
        self.step_s = dt;
        let (from, to) = (self.sample_from, self.sample_to);
        let turn = wrap(to.heading - from.heading, -PI, PI);
        self.now.robot.step(
            from.x + (to.x - from.x) * progress,
            from.y + (to.y - from.y) * progress,
            from.heading + turn * progress,
            dt,
        );
        self.now
            .chase
            .step(self.now.robot.heading, turn / frame_s, &self.settings, dt);
        for o in &mut self.offset {
            o.step(self.offset_response, dt);
        }
        self.coast
            .step(response_for(self.settings.turn_coast_s), dt);
        self.path_tint.step(self.offset_response, dt);
        self.robot_turn.step(self.offset_response, dt);
        let fade_s = if self.view == View::Parked {
            self.settings.field_fade_out_s
        } else {
            self.settings.field_fade_in_s
        };
        self.fade.step(response_for(fade_s), dt);
    }

    /// Reaches exactly 0 and 1 so the renderer can skip a hidden field and
    /// draw a solid one opaque.
    fn field_opacity(&self) -> f64 {
        const INVISIBLE: f64 = 0.002;
        let goal = self.view.field_opacity();
        let opacity = (goal + self.fade.value).clamp(0.0, 1.0);
        if (opacity - goal).abs() < INVISIBLE {
            goal
        } else {
            opacity
        }
    }

    fn unpeeked(&self) -> Orbit {
        let goal = self.goal(self.view, &self.now).channels();
        let mut orbit =
            Orbit::from_channels(std::array::from_fn(|i| goal[i] + self.offset[i].value));
        orbit.azimuth += self.coast.value;
        orbit
    }

    fn view(&self) -> CameraView {
        let mut orbit = self.unpeeked().peeked(self.peek.turn());
        orbit.polar = orbit.polar.clamp(POLAR_RANGE[0], POLAR_RANGE[1]);
        let s = &self.settings;
        let field_opacity = self.field_opacity();
        let ai = (weight(self.path_is_ai) + self.path_tint.value).clamp(0.0, 1.0);
        // Only a glide moves the center away from the goal's, so the robot
        // rides along with it.
        let robot = self.robot_seen.then_some(RobotPose {
            x: self.now.robot.x - self.offset[CENTER_X].value,
            y: self.now.robot.y + self.offset[CENTER_Z].value,
            heading: self.now.robot.heading + self.robot_turn.value,
        });
        CameraView {
            position: orbit.position(),
            target: orbit.target(),
            rotation: orbit.rotation(),
            fov_y_deg: orbit.fov_y_deg,
            field_opacity,
            path: PathLine {
                color: std::array::from_fn(|i| {
                    s.path_human_color[i] + (s.path_ai_color[i] - s.path_human_color[i]) * ai
                }),
                opacity: s.path_opacity * field_opacity,
            },
            robot,
            robot_shown: robot.map(|pose| match self.cut {
                Some(cut) => ShownRobot {
                    pose: if cut.is_leaving(s) {
                        RobotPose {
                            heading: cut.heading,
                            ..pose
                        }
                    } else {
                        pose
                    },
                    opacity: cut.opacity(s),
                },
                None => ShownRobot { pose, opacity: 1.0 },
            }),
        }
    }
}

fn weight(on: bool) -> f64 {
    if on { 1.0 } else { 0.0 }
}

fn smoothstep(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn inverse_smoothstep(y: f64) -> f64 {
    0.5 - ((1.0 - 2.0 * y.clamp(0.0, 1.0)).asin() / 3.0).sin()
}
