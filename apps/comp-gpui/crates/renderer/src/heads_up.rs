//! The heads-up scene: one robot on the field, seen by the camera rig. It knows the newest
//! [`DriveState`] and path it was sent, and nothing about where they come from.

use bevy::prelude::*;
use camera_rig::{CameraRig, CameraView, FingerId, Mode, PeekInput, RigInput, RobotPose};
use dash_core::field::frame;
use protocol::{DriveMode, DriveState, FieldPose, Pointer, PointerKind, PointerPhase, buttons};

use crate::centerline::Pose;
use crate::field::Field;
use crate::ground::Stance;
use crate::look::{self, CARPET_Y};
use crate::model::{Model, ModelKey};
use crate::path_line::PathLine;
use crate::robot_look::RobotLooks;
use crate::sight::Sight;
use crate::stage::{self, Shot, StageKind};
use crate::view::{CLEAR_COLOR, WARM_UP_FRAMES};

/// Half the bumper, and heights above the carpet between which the robot should be seen.
const ROBOT_HALF_M: f64 = 0.4;
const ROBOT_SEEN_M: [f32; 2] = [0.1, 0.6];
const ROBOT_MIDDLE_M: f32 = 0.3;
/// From how far the camera sees the far model instead of the near one, and from how near it goes
/// back. The parked close-up is at 1.96 m.
const FAR_FROM_M: f32 = 2.5;
const NEAR_FROM_M: f32 = 2.2;
const REPAINT_S: f64 = 0.35;

pub struct HeadsUp {
    rig: CameraRig,
    drive: DriveState,
    /// The last alliance that was known, like the rig's.
    is_red: Option<bool>,
    bumper: Option<BumperPaint>,
    robot: Entity,
    /// The robot itself, which leans with the ground under `robot`.
    body: Entity,
    near: RobotLooks,
    far: RobotLooks,
    is_far: bool,
    field: Field,
    path: PathLine,
    frames: u32,
    log_camera: bool,
}

impl HeadsUp {
    pub fn new(log_camera: bool, world: &mut World) -> Self {
        let layers = StageKind::HeadsUp.layers();
        let robot = world
            .spawn((Transform::default(), Visibility::default()))
            .id();
        let body = world
            .spawn((Transform::default(), Visibility::default(), ChildOf(robot)))
            .id();
        // The parked close-up is lit the same wherever the robot stands. Nothing else in the
        // scene takes light from entities.
        for light in stage::spawn_lights(StageKind::Robot, &layers, world) {
            world.entity_mut(light).insert(ChildOf(robot));
        }
        Self {
            rig: CameraRig::default(),
            drive: DriveState::UNKNOWN,
            is_red: None,
            bumper: None,
            robot,
            body,
            near: RobotLooks::default(),
            far: RobotLooks::default(),
            is_far: false,
            field: Field::new(robot, &layers, world),
            path: PathLine::new(&layers, world),
            frames: 0,
            log_camera,
        }
    }

    pub fn add_model(&mut self, key: ModelKey, model: &mut Model, world: &mut World) {
        match key {
            ModelKey::Robot | ModelKey::RobotFar => {
                let layers = StageKind::HeadsUp.layers();
                let parent = stage::upright(self.body, world);
                let looks = match key {
                    ModelKey::RobotFar => &mut self.far,
                    _ => &mut self.near,
                };
                looks.add_model(model, parent, &layers, world);
            }
            ModelKey::Field => {
                if let Some(parts) = model.take_field_parts() {
                    self.field.add_model(parts, world);
                }
            }
        }
    }

    pub fn set_drive(&mut self, drive: DriveState) {
        self.drive = drive;
        self.is_red = drive.is_red.or(self.is_red);
    }

    pub fn set_path(&mut self, points: &[[f32; 2]]) {
        self.path.set_points(points);
    }

    pub fn pointer(&mut self, pointer: &Pointer) {
        if let Some(input) = peek_input(pointer) {
            self.rig.peek(input);
        }
    }

    pub fn close_view(&mut self, view: u32) {
        self.rig.release_surface(view);
    }

    pub fn step(&mut self, dt: f64, world: &mut World) -> Shot {
        let view = self.rig.advance(dt, &rig_input(&self.drive));
        if self.log_camera {
            log_camera(&view);
        }
        self.frames = self.frames.saturating_add(1);
        let warm_up = self.frames <= WARM_UP_FRAMES;

        let pose = view
            .robot
            .map(|RobotPose { x, y, heading }| Pose { x, y, heading });
        self.path.update(dt, pose, &view.path, warm_up, world);

        let driving = view.field_opacity as f32;
        // Parked there is no field, so the robot does not lean on one either.
        let stance = view.robot.map_or(Stance::default(), |robot| {
            let place = frame::to_world(robot.x, robot.y);
            Stance::at(place.x, place.z, robot.heading).scaled(view.field_opacity)
        });
        let raised = stance.height as f32;
        let seen = self.seen_points(&view, raised);
        let eye = stage::vec3(view.position);
        let sight = view.robot.filter(|_| driving > 0.0).map(|robot| Sight {
            eye,
            robot: on_field(robot.x, robot.y, ROBOT_MIDDLE_M + raised),
            points: &seen,
        });
        self.field.show(dt, driving, sight.as_ref(), warm_up, world);
        self.is_far = see_far(
            self.is_far,
            eye.distance(stage::vec3(view.target)),
            self.near.is_loaded(),
            self.far.is_loaded(),
        );
        let color = look::bumper_color(self.is_red);
        let bumper = self
            .bumper
            .get_or_insert(BumperPaint::new(color))
            .step(color, dt);
        // Warming up, both are drawn, so that the first switch does not have to prepare anything.
        for (looks, seen) in [(&mut self.near, !self.is_far), (&mut self.far, self.is_far)] {
            looks.show((seen || warm_up).then_some(driving), bumper, world);
        }

        // Until there is a pose the parked view still shows the robot, but the field must not
        // show it somewhere it is not.
        let robot = view.robot.unwrap_or(RobotPose {
            x: frame::HALF_LENGTH_M,
            y: frame::HALF_WIDTH_M,
            heading: 0.0,
        });
        let visibility = if view.robot.is_some() || driving == 0.0 {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        world.entity_mut(self.robot).insert((
            stage::robot_transform(robot.x, robot.y, robot.heading),
            visibility,
        ));
        world
            .entity_mut(self.body)
            .insert(lean(stance, frame::yaw(robot.heading)));

        Shot {
            transform: Transform {
                translation: eye,
                rotation: Quat::from_array(view.rotation.map(|c| c as f32)),
                scale: Vec3::ONE,
            },
            fov_y_deg: view.fov_y_deg as f32,
            ambient: stage::ambient(StageKind::Robot),
            background: CLEAR_COLOR.mix(&Color::BLACK, driving),
        }
    }

    fn seen_points(&self, view: &CameraView, raised: f32) -> Vec<Vec3> {
        let Some(robot) = view.robot else {
            return Vec::new();
        };
        let corners = [-ROBOT_HALF_M, ROBOT_HALF_M];
        let corners = corners.into_iter().flat_map(|x| corners.map(|y| (x, y)));
        let robot = corners.flat_map(|(x, y)| {
            ROBOT_SEEN_M.map(|height| on_field(robot.x + x, robot.y + y, height + raised))
        });
        let path = self.path.sight_points().into_iter();
        robot
            .chain(path.map(|[x, y]| on_field(x, y, 0.0)))
            .collect()
    }
}

/// The color of the bumper, which changes gradually.
struct BumperPaint {
    from: [u8; 3],
    to: [u8; 3],
    progress: f64,
}

impl BumperPaint {
    fn new(color: [u8; 3]) -> Self {
        Self {
            from: color,
            to: color,
            progress: 1.0,
        }
    }

    fn step(&mut self, target: [u8; 3], dt: f64) -> [u8; 3] {
        if target != self.to {
            *self = Self {
                from: self.color(),
                to: target,
                progress: 0.0,
            };
        }
        self.progress = (self.progress + dt / REPAINT_S).min(1.0);
        self.color()
    }

    fn color(&self) -> [u8; 3] {
        std::array::from_fn(|i| {
            let [from, to] = [self.from[i], self.to[i]].map(f64::from);
            (from + (to - from) * self.progress).round() as u8
        })
    }
}

fn see_far(is_far: bool, distance: f32, has_near: bool, has_far: bool) -> bool {
    let from = if is_far { NEAR_FROM_M } else { FAR_FROM_M };
    has_far && (!has_near || distance > from)
}

/// Puts the robot's wheels on the plane of `stance`, inside an entity that is turned by `yaw`.
fn lean(stance: Stance, yaw: f64) -> Transform {
    let yaw = Quat::from_rotation_y(yaw as f32);
    let rotation = yaw.inverse() * Quat::from_rotation_z(stance.slope.atan() as f32) * yaw;
    let wheels = Vec3::Y * CARPET_Y;
    Transform::from_translation(wheels + Vec3::Y * stance.height as f32 - rotation * wheels)
        .with_rotation(rotation)
}

fn on_field(x: f64, y: f64, height: f32) -> Vec3 {
    stage::vec3(frame::to_world(x, y)).with_y(CARPET_Y + height)
}

/// Like the original, the mouse turns the view with its left button only. Moves of any other
/// button belong to a finger the rig never saw go down.
fn peek_input(pointer: &Pointer) -> Option<PeekInput> {
    let finger = FingerId {
        surface: pointer.view,
        id: match pointer.kind {
            PointerKind::Touch => pointer.id,
            PointerKind::Mouse => u64::MAX,
        },
    };
    let (x, y) = (f64::from(pointer.x), f64::from(pointer.y));
    match pointer.phase {
        PointerPhase::Down
            if pointer.kind == PointerKind::Touch || pointer.button == buttons::LEFT =>
        {
            Some(PeekInput::Down { finger, x, y })
        }
        PointerPhase::Down => None,
        PointerPhase::Move => Some(PeekInput::Move { finger, x, y }),
        PointerPhase::Up | PointerPhase::Cancel => Some(PeekInput::Up { finger }),
        PointerPhase::Wheel => Some(PeekInput::Wheel {
            delta_y: f64::from(pointer.wheel_y),
        }),
        PointerPhase::Pinch => Some(PeekInput::TrackpadPinch {
            scale: f64::from(pointer.magnify),
        }),
    }
}

/// Wall clock microseconds as in the protocol, then degrees, degrees and meters.
fn log_camera(view: &CameraView) {
    let back = stage::vec3(view.position) - stage::vec3(view.target);
    eprintln!(
        "camera {} azimuth {:.3} polar {:.3} distance {:.4}",
        protocol::now_us(),
        back.x.atan2(back.z).to_degrees(),
        (back.y / back.length()).acos().to_degrees(),
        back.length()
    );
}

fn rig_input(drive: &DriveState) -> RigInput {
    RigInput {
        pose: drive
            .pose
            .map(|FieldPose { x, y, heading }| RobotPose { x, y, heading }),
        pose_trusted: drive.pose_trusted,
        is_red: drive.is_red,
        mode: match drive.mode {
            DriveMode::Human => Mode::Human,
            DriveMode::Ai => Mode::Ai,
            DriveMode::Parked => Mode::Parked,
            DriveMode::Unknown => Mode::Unknown,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_far_robot_takes_over_once_per_trip() {
        let trip = |distances: &[f32]| {
            let mut is_far = false;
            let mut switches = 0;
            for &distance in distances {
                let before = is_far;
                is_far = see_far(before, distance, true, true);
                switches += u32::from(before != is_far);
            }
            (is_far, switches)
        };
        assert_eq!(trip(&[1.96, 2.4, 1.96]), (false, 0));
        assert_eq!(trip(&[1.96, 2.49, 2.51, 2.49, 2.51, 5.8]), (true, 1));
        assert_eq!(trip(&[5.8, 2.21, 2.19, 2.21, 1.96]), (false, 2));
        assert!(!see_far(false, 5.8, true, false));
        assert!(see_far(false, 1.0, false, true));
    }

    #[test]
    fn the_bumper_changes_color_gradually() {
        let [unknown, red, blue] = [None, Some(true), Some(false)].map(look::bumper_color);
        let mut paint = BumperPaint::new(unknown);
        assert_eq!(paint.step(unknown, 1.0), unknown);
        let mut before = unknown;
        for target in [blue, red] {
            for _ in 0..50 {
                let color = paint.step(target, 1.0 / 120.0);
                for (a, b) in before.iter().zip(color) {
                    assert!(a.abs_diff(b) <= 5, "{before:?} {color:?}");
                }
                before = color;
            }
            assert_eq!(before, target);
        }
    }

    #[test]
    fn the_leaning_robot_stands_on_the_plane_of_its_stance() {
        let stance = Stance {
            height: 0.1,
            slope: 0.2,
        };
        for heading in [0.0, 0.7, -2.0] {
            let pose = stage::robot_transform(5.0, 2.0, heading);
            let body = pose * lean(stance, frame::yaw(heading));
            for wheel in [Vec3::ZERO, Vec3::X, Vec3::Z] {
                let at = body * (wheel * 0.3 + Vec3::Y * CARPET_Y);
                let plane = 0.1 + 0.2 * (at.x - pose.translation.x) + CARPET_Y;
                assert!((at.y - plane).abs() < 1e-5, "{heading}: {at} {plane}");
            }
        }
        let level = lean(Stance::default(), 1.0);
        assert!(
            level.translation.length() < 1e-6
                && level.rotation.angle_between(Quat::IDENTITY) < 1e-3
        );
    }
}
