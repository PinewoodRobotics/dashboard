//! What the views look at. Bevy has one world, so each stage keeps its models and lights on its
//! own render layer, and cameras see only their stage's layer.

use std::f32::consts::{FRAC_PI_2, PI};

use bevy::camera::Exposure;
use bevy::camera::visibility::RenderLayers;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::light::AmbientLight;
use bevy::prelude::*;
use dash_core::field::{self, MapView, MinimapCamera, frame};

use crate::color_bars;
use crate::model::{Model, ModelKey};

/// Multiplies light like three.js at exposure 1, whose ACES curve then divides by 0.6: Bevy's
/// exposure is 1 / (1.2 * 2^ev100), so directional light intensities are the web's own.
const THREE_ACES_EXPOSURE: Exposure = Exposure { ev100: -1.0 };
const ROBOT_FOV_DEG: f32 = 50.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageKind {
    /// The robot alone, lit like DriverRobotViewer.tsx.
    Robot,
    /// The robot driving a loop on the field, lit like MiniMap3D.tsx.
    Minimap,
    ColorBars,
}

impl StageKind {
    const ALL: [Self; 3] = [Self::Robot, Self::Minimap, Self::ColorBars];

    pub fn needs(self) -> &'static [ModelKey] {
        match self {
            Self::Robot => &[ModelKey::Robot],
            Self::Minimap => &[ModelKey::Robot, ModelKey::Field],
            Self::ColorBars => &[],
        }
    }

    pub fn layers(self) -> RenderLayers {
        RenderLayers::layer(1 + self as usize)
    }
}

fn lights(kind: StageKind) -> &'static [(Vec3, f32)] {
    // The spot light of the web's driver view adds under 1% and is left out.
    const DRIVER: &[(Vec3, f32)] = &[
        (Vec3::new(5.0, 8.0, 5.0), 1.0),
        (Vec3::new(-3.0, 4.0, -2.0), 0.4),
    ];
    const MINIMAP: &[(Vec3, f32)] = &[
        (Vec3::new(10.0, 20.0, 10.0), 0.6),
        (Vec3::new(-6.0, 8.0, -6.0), 0.4),
        (Vec3::new(0.0, 10.0, -10.0), 0.2),
        (
            Vec3::Y,
            HEMISPHERE * (HEMISPHERE_SKY - HEMISPHERE_GROUND) / 2.0,
        ),
    ];
    match kind {
        StageKind::Robot => DRIVER,
        StageKind::Minimap => MINIMAP,
        StageKind::ColorBars => &[],
    }
}

/// three's hemisphere light falls off linearly from sky to ground with the normal's height. Bevy
/// has none, so it becomes its mean as ambient plus a light from above, which is exact for every
/// surface that does not face down.
const HEMISPHERE: f32 = 0.5;
const HEMISPHERE_SKY: f32 = 1.0;
/// #444444, linear.
const HEMISPHERE_GROUND: f32 = 0.0578;

fn ambient(kind: StageKind) -> f32 {
    match kind {
        StageKind::Robot => 0.3,
        StageKind::Minimap => HEMISPHERE * (HEMISPHERE_SKY + HEMISPHERE_GROUND) / 2.0,
        StageKind::ColorBars => 0.0,
    }
}

pub struct ViewCamera {
    kind: StageKind,
    minimap: MinimapCamera,
}

impl ViewCamera {
    pub fn new(kind: StageKind) -> Self {
        Self {
            kind,
            minimap: MinimapCamera::default(),
        }
    }

    pub fn bundle(&self) -> impl Bundle {
        let perspective = |fov: f32, near: f32, far: f32| {
            Projection::Perspective(PerspectiveProjection {
                fov: fov.to_radians(),
                near,
                far,
                ..default()
            })
        };
        let (projection, tonemapping) = match self.kind {
            StageKind::Robot => (
                perspective(ROBOT_FOV_DEG, 0.01, 50.0),
                Tonemapping::AcesFitted,
            ),
            StageKind::Minimap => (
                perspective(
                    MinimapCamera::FOV_DEG as f32,
                    MinimapCamera::NEAR as f32,
                    MinimapCamera::FAR as f32,
                ),
                Tonemapping::AcesFitted,
            ),
            StageKind::ColorBars => (color_bars::projection(), Tonemapping::None),
        };
        (
            projection,
            tonemapping,
            THREE_ACES_EXPOSURE,
            AmbientLight {
                brightness: ambient(self.kind) / PI,
                ..default()
            },
            self.kind.layers(),
        )
    }

    pub fn step(&mut self, dt: f64, robot: RobotPose) -> Transform {
        match self.kind {
            StageKind::Robot => {
                Transform::from_xyz(1.38, 0.45, 1.38).looking_at(Vec3::new(0.0, 0.25, 0.0), Vec3::Y)
            }
            StageKind::Minimap => {
                let world = frame::to_world(robot.x, robot.y);
                self.minimap
                    .step(dt, world, robot.heading, MapView::default(), None);
                Transform::from_translation(vec3(self.minimap.position()))
                    .looking_at(vec3(self.minimap.target), Vec3::Y)
            }
            StageKind::ColorBars => Transform::from_xyz(0.0, 0.0, 5.0),
        }
    }
}

fn vec3(v: field::Vec3) -> Vec3 {
    Vec3::new(v.x as f32, v.y as f32, v.z as f32)
}

#[derive(Debug, Clone, Copy)]
pub struct RobotPose {
    pub x: f64,
    pub y: f64,
    pub heading: f64,
}

impl RobotPose {
    /// The host sends no poses yet, so the robot drives the loop the Godot producer drives.
    pub fn demo(seconds: f64) -> Self {
        let a = seconds * 0.25;
        Self {
            x: 8.27 + 4.0 * a.cos(),
            y: 4.03 + 2.2 * a.sin(),
            heading: a + std::f64::consts::FRAC_PI_2,
        }
    }
}

struct Stage {
    kind: StageKind,
    robot: Entity,
    field: Entity,
}

pub struct Stages(Vec<Stage>);

impl Stages {
    pub fn new(world: &mut World) -> Self {
        Self(
            StageKind::ALL
                .into_iter()
                .map(|kind| Self::spawn(kind, world))
                .collect(),
        )
    }

    fn spawn(kind: StageKind, world: &mut World) -> Stage {
        for &(direction, intensity) in lights(kind) {
            let up = if direction.normalize().y > 0.99 {
                Vec3::Z
            } else {
                Vec3::Y
            };
            world.spawn((
                DirectionalLight {
                    illuminance: intensity,
                    shadow_maps_enabled: false,
                    ..default()
                },
                Transform::from_translation(direction).looking_at(Vec3::ZERO, up),
                kind.layers(),
            ));
        }
        if kind == StageKind::ColorBars {
            color_bars::spawn(world, &kind.layers());
        }
        let mut root = || {
            world
                .spawn((Transform::default(), Visibility::default()))
                .id()
        };
        Stage {
            kind,
            robot: root(),
            field: root(),
        }
    }

    pub fn add_model(&self, key: ModelKey, model: &Model, world: &mut World) {
        for stage in &self.0 {
            if !stage.kind.needs().contains(&key) {
                continue;
            }
            let parent = match key {
                ModelKey::Robot => {
                    let cad_z_up = Transform::from_rotation(Quat::from_rotation_x(-FRAC_PI_2));
                    world
                        .spawn((cad_z_up, Visibility::default(), ChildOf(stage.robot)))
                        .id()
                }
                ModelKey::Field => stage.field,
            };
            model.spawn(world, parent, &stage.kind.layers());
        }
    }

    pub fn place_robot(&self, pose: RobotPose, world: &mut World) {
        let transform = Transform::from_translation(vec3(frame::to_world(pose.x, pose.y)))
            .with_rotation(Quat::from_rotation_y(frame::yaw(pose.heading) as f32));
        for stage in self.0.iter().filter(|s| s.kind == StageKind::Minimap) {
            world.entity_mut(stage.robot).insert(transform);
        }
    }
}
