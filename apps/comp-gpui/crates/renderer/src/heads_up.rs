//! The heads-up scene: one robot on the field, seen by the camera rig. It knows the newest
//! [`DriveState`] and path it was sent, and nothing about where they come from.

use bevy::prelude::*;
use camera_rig::{CameraRig, CameraView, FingerId, Mode, PeekInput, RigInput, RobotPose};
use dash_core::field::frame;
use protocol::{
    DriveMode, DriveState, FieldPose, Pointer, PointerKind, PointerPhase, Robots, buttons,
};

use crate::centerline::Pose;
use crate::field::Field;
use crate::ground::Stance;
use crate::look::{BACKGROUND, CARPET_Y};
use crate::model::{Model, ModelKey};
use crate::others::OtherRobots;
use crate::path_line::PathLine;
use crate::robot_look::{BUMPER_MATERIAL, RobotLooks};
use crate::sight::{Outline, RobotBox, Sight};
use crate::stage::{self, Shot, StageKind};
use crate::view::WARM_UP_FRAMES;

const ROBOT_MIDDLE_M: f32 = 0.25;
/// Until a robot model is loaded: about the bumper, and as high as a robot that fits under the
/// trench, in the model's frame, which has Z up.
const ROBOT_BOUNDS: (Vec3, Vec3) = (Vec3::new(-0.44, -0.44, -0.053), Vec3::new(0.44, 0.44, 0.5));
/// From how far the camera sees the far model instead of the near one, and from how near it goes
/// back. The parked close-up is at 1.96 m.
const FAR_FROM_M: f32 = 2.5;
const NEAR_FROM_M: f32 = 2.2;
/// Of the bumper, until a model with one is loaded, also in the model's frame.
const BUMPER_BOUNDS: (Vec3, Vec3) = (Vec3::new(-0.44, -0.44, -0.04), Vec3::new(0.44, 0.44, 0.09));
/// The robot's outline is drawn this far inside the edges of its bumper, at the top, so that it
/// stays off whatever the robot touches.
const OUTLINE_INSET_M: f32 = 0.02;

pub struct HeadsUp {
    rig: CameraRig,
    drive: DriveState,
    robot: Entity,
    /// The robot itself, which leans with the ground under `robot`.
    body: Entity,
    near: RobotLooks,
    far: RobotLooks,
    is_far: bool,
    /// Of every robot model loaded, in the models' frame.
    bounds: Option<(Vec3, Vec3)>,
    bumper: Option<(Vec3, Vec3)>,
    field: Field,
    path: PathLine,
    others: OtherRobots,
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
            robot,
            body,
            near: RobotLooks::default(),
            far: RobotLooks::default(),
            is_far: false,
            bounds: None,
            bumper: None,
            field: Field::new(robot, &layers, world),
            path: PathLine::new(&layers, world),
            others: OtherRobots::new(&layers, world),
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
                if let Some((low, high)) = model.bounds() {
                    let (low, high) = self
                        .bounds
                        .map_or((low, high), |(l, h)| (l.min(low), h.max(high)));
                    self.bounds = Some((low, high));
                }
                self.bumper = model.bounds_of(BUMPER_MATERIAL).or(self.bumper);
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
    }

    pub fn set_path(&mut self, points: &[[f32; 2]], rolling: bool) {
        self.path.set_points(points, rolling);
    }

    pub fn set_robots(&mut self, robots: &Robots) {
        self.others.set(robots);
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
        self.rig.set_path_shown(self.path.is_shown());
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
        let shown = view.robot_shown.map(|shown| shown.pose);
        let opacity = view.robot_shown.map_or(1.0, |shown| shown.opacity) as f32;
        // Parked there is no field, so the robot does not lean on one either.
        let stance = shown.map_or(Stance::default(), |robot| {
            let place = frame::to_world(robot.x, robot.y);
            Stance::at(place.x, place.z, robot.heading).scaled(view.field_opacity)
        });
        let raised = stance.height as f32;
        let eye = stage::vec3(view.position);
        let bounds = self.bounds.unwrap_or(ROBOT_BOUNDS);
        let drawn = shown
            .filter(|_| driving > 0.0 && view.robot.is_some())
            .map(|robot| {
                let yaw = frame::yaw(robot.heading);
                let body =
                    stage::robot_transform(robot.x, robot.y, robot.heading) * lean(stance, yaw);
                (body, yaw as f32)
            });
        let sight = drawn.map(|(body, yaw)| Sight {
            eye,
            robot: robot_box(bounds, body, yaw),
        });
        let bumper = self.bumper.unwrap_or(BUMPER_BOUNDS);
        let outline = drawn.map(|(body, _)| outline(bumper, body, driving * opacity));
        let standing = shown.map(|robot| on_field(robot.x, robot.y, 0.0));
        self.field.show(
            driving,
            standing,
            opacity,
            sight.as_ref(),
            outline.as_ref(),
            warm_up,
            world,
        );
        self.others.update(dt, eye, driving, warm_up, world);
        self.is_far = see_far(
            self.is_far,
            eye.distance(stage::vec3(view.target)),
            self.near.is_loaded(),
            self.far.is_loaded(),
        );
        let light = shown.map_or([1.0; 2], |robot| {
            let middle = on_field(robot.x, robot.y, ROBOT_MIDDLE_M + raised);
            self.field
                .light_at(middle)
                .map(|lit| 1.0 + (lit - 1.0) * driving)
        });
        // Warming up, both are drawn, so that the first switch does not have to prepare anything.
        for (looks, seen) in [(&mut self.near, !self.is_far), (&mut self.far, self.is_far)] {
            let driving = (seen || warm_up).then_some(driving);
            looks.show(driving, opacity, light, warm_up, world);
        }

        // Until there is a pose the parked view still shows the robot, but the field must not
        // show it somewhere it is not.
        let robot = shown.unwrap_or(RobotPose {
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
            background: BACKGROUND,
        }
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

fn cad_z_up(v: Vec3) -> Vec3 {
    Vec3::new(v.x, v.z, -v.y)
}

/// The box of a robot model with `bounds` in `body`, the robot as it is drawn, turned by `yaw`.
/// It stays upright where the robot leans.
fn robot_box((low, high): (Vec3, Vec3), body: Transform, yaw: f32) -> RobotBox {
    RobotBox {
        middle: body.transform_point(cad_z_up(low.midpoint(high))),
        half: cad_z_up((high - low) / 2.0).abs(),
        yaw,
    }
}

fn outline((low, high): (Vec3, Vec3), body: Transform, opacity: f32) -> Outline {
    let middle = low.midpoint(high).with_z(high.z);
    let half = (high - low).truncate() / 2.0 - OUTLINE_INSET_M;
    Outline {
        middle: body.transform_point(cad_z_up(middle)),
        rotation: body.rotation,
        half,
        opacity,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::field_parts::bodies_of;
    use crate::field_places::Kind;
    use crate::sight::{Block, Obstacle, Presence};

    const FRAME_S: f64 = 1.0 / 60.0;
    const CALGAMES_BOUNDS: (Vec3, Vec3) = (
        Vec3::new(-0.444, -0.545, -0.053),
        Vec3::new(0.446, 0.431, 0.488),
    );

    /// What the camera sees as a finger turns it all the way around a robot, after a wheel turn
    /// and a drag up or down.
    fn orbit(mode: DriveMode, pose: [f64; 3], wheel: f64, drag: f64) -> Vec<Sight> {
        const STEPS: usize = 90;
        const TURN_PX: f64 = 1030.0;
        let [x, y, heading] = pose;
        let input = rig_input(&DriveState {
            mode,
            is_red: Some(false),
            pose: Some(FieldPose { x, y, heading }),
            pose_trusted: true,
        });
        let finger = FingerId { surface: 1, id: 1 };
        let mut rig = CameraRig::default();
        rig.advance(FRAME_S, &input);
        rig.peek(PeekInput::Wheel { delta_y: wheel });
        rig.advance(FRAME_S, &input);
        rig.peek(PeekInput::Down {
            finger,
            x: 0.0,
            y: 0.0,
        });
        rig.peek(PeekInput::Move {
            finger,
            x: 0.0,
            y: drag,
        });
        for _ in 0..60 {
            rig.advance(FRAME_S, &input);
        }
        let sights = (0..=STEPS).map(|step| {
            let x = TURN_PX * step as f64 / STEPS as f64;
            rig.peek(PeekInput::Move { finger, x, y: drag });
            let view = rig.advance(FRAME_S, &input);
            sight_of(&view)
        });
        sights.collect()
    }

    fn sight_of(view: &CameraView) -> Sight {
        let robot = view.robot.expect("a pose was given");
        let body = stage::robot_transform(robot.x, robot.y, robot.heading);
        let yaw = frame::yaw(robot.heading) as f32;
        Sight {
            eye: stage::vec3(view.position),
            robot: robot_box(CALGAMES_BOUNDS, body, yaw),
        }
    }

    /// Orbits of robots all around the hub in the middle of `x`, zoomed all the way in, not at all and all the
    /// way out, from the usual height and from low down.
    fn orbits_around_the_hub(x: f64, mut see: impl FnMut(&str, bool, &Sight)) {
        for mode in [DriveMode::Human, DriveMode::Ai] {
            for away in [1.15, 1.5, 2.0, 2.6, 3.4, 4.4] {
                for sixth in 0..6 {
                    let angle = std::f64::consts::TAU * f64::from(sixth) / 6.0;
                    let (sin, cos) = angle.sin_cos();
                    let pose = [x + away * cos, 4.035 + away * sin, 0.7 * angle];
                    for (wheel, drag) in [
                        (0.0, 0.0),
                        (-4000.0, 0.0),
                        (4000.0, 0.0),
                        (0.0, -200.0),
                        (-4000.0, -200.0),
                    ] {
                        let name = format!("{mode:?} {away} m, {sixth}/6, {wheel}, {drag}");
                        for sight in orbit(mode, pose, wheel, drag) {
                            see(&name, (wheel, drag) == (0.0, 0.0), &sight);
                        }
                    }
                }
            }
        }
    }

    fn obstacle(kind: Kind, low: Vec3, high: Vec3) -> Obstacle {
        let on_carpet = |(low, high): (Vec3, Vec3)| Block {
            low: low + Vec3::Y * CARPET_Y,
            high: high + Vec3::Y * CARPET_Y,
        };
        Obstacle {
            bounds: on_carpet((low, high)),
            bodies: bodies_of(kind, low, high)
                .into_iter()
                .map(on_carpet)
                .collect(),
            stays_whole: kind == Kind::Trench,
        }
    }

    const BLUE_HUB_X: f64 = 4.625;
    const RED_HUB_X: f64 = 11.915;

    fn hub(from: f32, to: f32) -> Obstacle {
        let low = Vec3::new(from, 0.003, -0.742);
        obstacle(Kind::Hub, low, Vec3::new(to, 3.057, 0.742))
    }

    /// Whether anything of the robot's box is behind the hub, whose edges are cut off by a little
    /// less than `CUT_OFF_M`.
    fn is_obstructed(hub: &Obstacle, sight: &Sight) -> bool {
        const CUT_OFF_M: f32 = 0.07;
        const STEPS: usize = 6;
        let robot = &sight.robot;
        let turn = Quat::from_rotation_y(robot.yaw);
        let at = |step: usize| 2.0 * step as f32 / STEPS as f32 - 1.0;
        (0..=STEPS).any(|x| {
            (0..=STEPS).any(|z| {
                [-1.0, 0.0, 1.0].into_iter().any(|y| {
                    let place = robot.middle + turn * (Vec3::new(at(x), y, at(z)) * robot.half);
                    hub.bodies[0].holds(sight.eye, place, CUT_OFF_M)
                })
            })
        })
    }

    #[test]
    fn a_hub_never_changes_while_the_robot_is_in_view() {
        let hubs = [
            (BLUE_HUB_X, hub(2.774, 4.258)),
            (RED_HUB_X, hub(-4.258, -2.774)),
        ];
        for (x, hub) in hubs {
            let (mut in_view, mut cleared, mut faded) = (0, 0, 0);
            orbits_around_the_hub(x, |name, is_usual, sight| {
                let presence = Presence::new(&hub, sight);
                if !is_obstructed(&hub, sight) {
                    in_view += 1;
                    let state = (presence.opacity, presence.footprint, presence.clear);
                    assert_eq!(state, (1.0, 0.0, 0.0), "{name}: {:?}", sight.eye);
                }
                if is_usual {
                    assert_eq!(presence.opacity, 1.0, "{name}: {:?}", sight.eye);
                }
                cleared += usize::from(presence.clear > 0.5);
                faded += usize::from(presence.opacity < 0.5);
            });
            assert!(
                in_view > 10_000 && cleared > 100 && faded > 10,
                "{in_view} {cleared} {faded}"
            );
        }
    }

    #[test]
    fn a_trench_never_changes_but_for_the_outline() {
        let low = Vec3::new(3.048, 0.0, -4.117);
        let trench = obstacle(Kind::Trench, low, Vec3::new(4.242, 1.022, -2.4505));
        let mut hiding = 0;
        let mut check = |name: &str, sight: &Sight| {
            let presence = Presence::new(&trench, sight);
            let outlined = presence.outlined;
            let whole = Presence {
                outlined,
                ..Presence::default()
            };
            assert_eq!(presence, whole, "{name}: {:?}", sight.eye);
            assert!(!presence.is_in_parts());
            hiding += usize::from(outlined > 0.5);
        };
        orbits_around_the_hub(BLUE_HUB_X, |name, _, sight| check(name, sight));
        for x in [3.0, 4.0, 4.6, 5.2, 5.75, 6.6, 8.0] {
            for wheel in [-4000.0, 0.0, 4000.0] {
                for drag in [-300.0, -100.0, 0.0, 200.0] {
                    for sight in orbit(DriveMode::Ai, [x, 0.66, 0.0], wheel, drag) {
                        check(&format!("{x} m, {wheel}, {drag}"), &sight);
                    }
                }
            }
        }
        assert!(hiding > 1000, "{hiding}");
    }

    fn walls() -> [Obstacle; 2] {
        let (low, high) = (
            Vec3::new(8.251, 0.0, -4.175),
            Vec3::new(9.228, 1.991, 4.124),
        );
        let turned = |v: Vec3| Vec3::new(-v.x, v.y, -v.z);
        let (red_low, red_high) = (turned(high).with_y(0.0), turned(low).with_y(high.y));
        [(low, high), (red_low, red_high)].map(|(low, high)| obstacle(Kind::Wall, low, high))
    }

    /// What a driver behind their wall sees of a robot `from_wall` in front of it, where the wall
    /// is solid.
    fn at_the_wall(mode: DriveMode, is_red: bool, from_wall: f64, heading: f64) -> Sight {
        let (x, y) = (from_wall, frame::HALF_WIDTH_M - 0.2);
        let turned = std::f64::consts::PI + heading;
        let pose = if is_red {
            [
                2.0 * frame::HALF_LENGTH_M - x,
                2.0 * frame::HALF_WIDTH_M - y,
                turned,
            ]
        } else {
            [x, y, heading]
        };
        first_sight(mode, is_red, pose)
    }

    fn first_sight(mode: DriveMode, is_red: bool, [x, y, heading]: [f64; 3]) -> Sight {
        let input = rig_input(&DriveState {
            mode,
            is_red: Some(is_red),
            pose: Some(FieldPose { x, y, heading }),
            pose_trusted: true,
        });
        sight_of(&CameraRig::default().advance(FRAME_S, &input))
    }

    #[test]
    fn a_wall_that_hides_a_third_of_the_robot_shows_its_outline() {
        let sight = first_sight(DriveMode::Human, true, [14.426, 4.235, 0.601]);
        let presence = Presence::new(&walls()[1], &sight);
        assert!(presence.outlined > 0.9, "{presence:?}");
        assert_eq!(presence.opacity, 1.0);
    }

    #[test]
    fn a_wall_comes_to_show_the_robot_gradually_as_it_drives_up() {
        const STEP_M: f64 = 0.005;
        for mode in [DriveMode::Human, DriveMode::Ai] {
            for heading in [0.0, 0.3, 0.6, 0.785] {
                let mut before: Option<[Presence; 2]> = None;
                for step in 0..=500 {
                    let from_wall = 3.2 - STEP_M * f64::from(step);
                    let [blue, red] = walls();
                    let now = [(blue, false), (red, true)].map(|(wall, is_red)| {
                        Presence::new(&wall, &at_the_wall(mode, is_red, from_wall, heading))
                    });
                    let name = format!("{mode:?} {heading} {from_wall:.3}: {now:?}");
                    assert!((now[0].outlined - now[1].outlined).abs() < 0.01, "{name}");
                    if let Some(before) = before {
                        for (a, b) in before.iter().zip(&now) {
                            assert!(b.outlined >= a.outlined - 1e-3, "{name}");
                            assert!(b.outlined - a.outlined < 0.1, "{name}");
                            assert!((b.clear - a.clear).abs() < 0.07, "{name}");
                            assert_eq!(b.opacity, 1.0, "{name}");
                        }
                    }
                    before = Some(now);
                }
                let [blue, red] = before.expect("it drove");
                assert_eq!((blue.outlined, red.outlined), (1.0, 1.0));
            }
        }
    }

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
    fn the_outline_lies_on_the_top_of_the_bumper() {
        let bumper = (
            Vec3::new(-0.444, -0.445, -0.037),
            Vec3::new(0.445, 0.43, 0.09),
        );
        let outline = outline(bumper, Transform::IDENTITY, 1.0);
        assert!((outline.middle - Vec3::new(0.0005, 0.09, 0.0075)).length() < 1e-5);
        assert!((outline.half - Vec2::new(0.4245, 0.4175)).length() < 1e-5);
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
