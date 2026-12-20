//! The heads-up scene: one robot on the field, seen by the camera rig. It knows the newest
//! [`DriveState`] and path it was sent, and nothing about where they come from.

use bevy::prelude::*;
use camera_rig::{CameraRig, CameraView, FingerId, Mode, PeekInput, RigInput, RobotPose};
use dash_core::field::frame;
use protocol::{DriveMode, DriveState, FieldPose, Pointer, PointerKind, PointerPhase, buttons};

use crate::centerline::Pose;
use crate::field::Field;
use crate::look::CARPET_Y;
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

pub struct HeadsUp {
    rig: CameraRig,
    drive: DriveState,
    /// The last alliance that was known, like the rig's.
    is_red: Option<bool>,
    robot: Entity,
    looks: RobotLooks,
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
        // The parked close-up is lit the same wherever the robot stands. Nothing else in the
        // scene takes light from entities.
        for light in stage::spawn_lights(StageKind::Robot, &layers, world) {
            world.entity_mut(light).insert(ChildOf(robot));
        }
        Self {
            rig: CameraRig::default(),
            drive: DriveState::UNKNOWN,
            is_red: None,
            robot,
            looks: RobotLooks::default(),
            field: Field::new(robot, &layers, world),
            path: PathLine::new(&layers, world),
            frames: 0,
            log_camera,
        }
    }

    pub fn add_model(&mut self, key: ModelKey, model: &mut Model, world: &mut World) {
        match key {
            ModelKey::Robot => {
                let layers = StageKind::HeadsUp.layers();
                let parent = stage::upright(self.robot, world);
                self.looks.add_model(model, parent, &layers, world);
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
        let seen = self.seen_points(&view);
        let eye = stage::vec3(view.position);
        let sight = view.robot.filter(|_| driving > 0.0).map(|robot| Sight {
            eye,
            robot: on_field(robot.x, robot.y, ROBOT_MIDDLE_M),
            points: &seen,
        });
        self.field.show(dt, driving, sight.as_ref(), warm_up, world);
        self.looks.show(driving, self.is_red, world);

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

    fn seen_points(&self, view: &CameraView) -> Vec<Vec3> {
        let Some(robot) = view.robot else {
            return Vec::new();
        };
        let corners = [-ROBOT_HALF_M, ROBOT_HALF_M];
        let corners = corners.into_iter().flat_map(|x| corners.map(|y| (x, y)));
        let robot = corners.flat_map(|(x, y)| {
            ROBOT_SEEN_M.map(|height| on_field(robot.x + x, robot.y + y, height))
        });
        let path = self.path.sight_points().into_iter();
        robot
            .chain(path.map(|[x, y]| on_field(x, y, 0.0)))
            .collect()
    }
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
