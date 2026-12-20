//! The heads-up scene: one robot on the field, seen by the camera rig. It knows the newest
//! [`DriveState`] and path it was sent, and nothing about where they come from.

use bevy::prelude::*;
use camera_rig::{CameraRig, Mode, RigInput, RobotPose};
use dash_core::field::frame;
use protocol::{DriveMode, DriveState, FieldPose};

use crate::field_fade::FadingField;
use crate::model::{Model, ModelKey};
use crate::path_line::PathLine;
use crate::stage::{self, Shot, StageKind};
use crate::view::WARM_UP_FRAMES;

/// The robot model's origin is this far above the bottom of its wheels. The field is lowered
/// rather than the robot raised, which keeps the parked close-up framed as it was designed.
pub const CARPET_Y: f32 = -0.053;

pub struct HeadsUp {
    rig: CameraRig,
    drive: DriveState,
    robot: Entity,
    field: FadingField,
    path: PathLine,
    driving_lights: Vec<(Entity, f32)>,
    /// Children of `robot`: the parked close-up is lit the same wherever the robot stands.
    parked_lights: Vec<(Entity, f32)>,
    frames: u32,
}

impl HeadsUp {
    pub fn new(world: &mut World) -> Self {
        let layers = StageKind::HeadsUp.layers();
        let robot = world
            .spawn((Transform::default(), Visibility::default()))
            .id();
        let driving_lights = stage::spawn_lights(StageKind::Minimap, &layers, world);
        let parked_lights = stage::spawn_lights(StageKind::Robot, &layers, world);
        for &(light, _) in &parked_lights {
            world.entity_mut(light).insert(ChildOf(robot));
        }
        Self {
            rig: CameraRig::default(),
            drive: DriveState::UNKNOWN,
            robot,
            field: FadingField::new(world),
            path: PathLine::new(&layers, world),
            driving_lights,
            parked_lights,
            frames: 0,
        }
    }

    pub fn add_model(&mut self, key: ModelKey, model: &Model, world: &mut World) {
        let layers = StageKind::HeadsUp.layers();
        match key {
            ModelKey::Robot => stage::spawn_robot(model, self.robot, &layers, world),
            ModelKey::Field => self.field.add_model(model, &layers, world),
        }
    }

    pub fn set_drive(&mut self, drive: DriveState) {
        self.drive = drive;
    }

    pub fn set_path(&mut self, points: &[[f32; 2]], world: &mut World) {
        self.path.set_points(points, world);
    }

    pub fn step(&mut self, dt: f64, world: &mut World) -> Shot {
        let view = self.rig.advance(dt, &rig_input(&self.drive));
        self.frames = self.frames.saturating_add(1);

        let field = view.field_opacity as f32;
        self.field
            .set_opacity(field, self.frames <= WARM_UP_FRAMES, world);
        self.path.update(
            dt,
            view.robot.map(|robot| (robot.x, robot.y)),
            &view.path,
            world,
        );

        // Until there is a pose the parked view still shows the robot, but the field must not
        // show it somewhere it is not.
        let robot = view.robot.unwrap_or(RobotPose {
            x: frame::HALF_LENGTH_M,
            y: frame::HALF_WIDTH_M,
            heading: 0.0,
        });
        let visibility = if view.robot.is_some() || field == 0.0 {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        world.entity_mut(self.robot).insert((
            stage::robot_transform(robot.x, robot.y, robot.heading),
            visibility,
        ));

        for (lights, weight) in [
            (&self.driving_lights, field),
            (&self.parked_lights, 1.0 - field),
        ] {
            for &(light, intensity) in lights {
                if let Some(mut light) = world.get_mut::<DirectionalLight>(light) {
                    light.illuminance = intensity * weight;
                }
            }
        }

        Shot {
            transform: Transform {
                translation: stage::vec3(view.position),
                rotation: Quat::from_array(view.rotation.map(|c| c as f32)),
                scale: Vec3::ONE,
            },
            fov_y_deg: view.fov_y_deg as f32,
            ambient: stage::ambient(StageKind::Robot)
                .lerp(stage::ambient(StageKind::Minimap), field),
        }
    }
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
