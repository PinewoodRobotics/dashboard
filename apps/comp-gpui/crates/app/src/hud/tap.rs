//! A tap on the HUD's field, told apart from the drag that peeks around, and traced through the
//! camera to the floor. The renderer owns the camera, so its rig runs again here on the same
//! drive state and fingers.

use std::time::Instant;

use camera_rig::{CameraRig, CameraView, FingerId, Mode, PeekInput, RigInput, RobotPose};
use dash_core::field::{Vec3, frame};
use gpui_kit::Size;
use protocol::{DriveMode, DriveState, FieldPose};

use crate::input::Phase;

/// The renderer's `look::CARPET_Y`, the floor the robot stands on.
const FLOOR_Y: f64 = -0.053;
pub const TAP_SLOP_PX: f32 = 16.0;
pub const TAP_MAX_US: i64 = 350_000;
const CATCH_UP_S: f64 = 5.0;
const STEP_S: f64 = 0.25;
const SURFACE: u32 = 0;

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

#[derive(Default)]
pub struct FieldCamera {
    rig: CameraRig,
    stepped: Option<Instant>,
    view: Option<CameraView>,
}

impl FieldCamera {
    pub fn advance(&mut self, now: Instant, drive: &DriveState) -> CameraView {
        let mut left = self
            .stepped
            .map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f64())
            .min(CATCH_UP_S);
        self.stepped = Some(now);
        let input = rig_input(drive);
        let view = loop {
            let dt = left.min(STEP_S);
            let view = self.rig.advance(dt, &input);
            left -= dt;
            if left <= 0.0 {
                break view;
            }
        };
        self.view = Some(view);
        view
    }

    pub fn peek(&mut self, id: u64, phase: Phase, [x, y]: [f32; 2]) {
        let finger = FingerId {
            surface: SURFACE,
            id,
        };
        let (x, y) = (f64::from(x), f64::from(y));
        self.rig.peek(match phase {
            Phase::Down => PeekInput::Down { finger, x, y },
            Phase::Move => PeekInput::Move { finger, x, y },
            Phase::Up | Phase::Cancel => PeekInput::Up { finger },
        });
    }

    pub fn view(&self) -> Option<CameraView> {
        self.view
    }
}

/// A perspective camera that looks down -Z with +Y up, over a picture of `size`.
#[derive(Clone, Copy, Debug)]
pub struct Lens {
    position: [f64; 3],
    rotation: [f64; 4],
    tan_half: f64,
    size: [f64; 2],
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn rotate([x, y, z, w]: [f64; 4], v: [f64; 3]) -> [f64; 3] {
    let u = [x, y, z];
    let t = cross(u, v).map(|c| 2.0 * c);
    let ut = cross(u, t);
    std::array::from_fn(|i| v[i] + w * t[i] + ut[i])
}

impl Lens {
    /// `None` while the field is not fully shown: there is nothing to tap on.
    pub fn of(view: &CameraView, size: Size<f32>) -> Option<Self> {
        (view.field_opacity >= 0.99).then(|| Self::new(view, size))
    }

    fn new(view: &CameraView, size: Size<f32>) -> Self {
        let p = view.position;
        Self {
            position: [p.x, p.y, p.z],
            rotation: view.rotation,
            tan_half: (view.fov_y_deg.to_radians() / 2.0).tan(),
            size: [f64::from(size.width), f64::from(size.height)],
        }
    }

    fn aspect(&self) -> f64 {
        self.size[0] / self.size[1]
    }

    /// The blue-origin point of the floor under `screen`, if the ray from it reaches the floor.
    pub fn floor_at(&self, [sx, sy]: [f32; 2]) -> Option<[f64; 2]> {
        let nx = 2.0 * f64::from(sx) / self.size[0] - 1.0;
        let ny = 1.0 - 2.0 * f64::from(sy) / self.size[1];
        let dir = rotate(
            self.rotation,
            [nx * self.tan_half * self.aspect(), ny * self.tan_half, -1.0],
        );
        if dir[1] >= -1e-9 {
            return None;
        }
        let t = (FLOOR_Y - self.position[1]) / dir[1];
        if t <= 0.0 {
            return None;
        }
        let hit = Vec3::new(
            self.position[0] + t * dir[0],
            FLOOR_Y,
            self.position[2] + t * dir[2],
        );
        let (x, y) = frame::from_world(hit);
        Some([x, y])
    }

    /// Where a blue-origin point on the floor is in the picture, `None` behind the camera.
    pub fn screen_of(&self, [x, y]: [f64; 2]) -> Option<[f32; 2]> {
        let w = frame::to_world(x, y);
        let rel = [
            w.x - self.position[0],
            FLOOR_Y - self.position[1],
            w.z - self.position[2],
        ];
        let [qx, qy, qz, qw] = self.rotation;
        let c = rotate([-qx, -qy, -qz, qw], rel);
        if c[2] >= -1e-6 {
            return None;
        }
        let nx = c[0] / -c[2] / (self.tan_half * self.aspect());
        let ny = c[1] / -c[2] / self.tan_half;
        Some([
            ((nx + 1.0) / 2.0 * self.size[0]) as f32,
            ((1.0 - ny) / 2.0 * self.size[1]) as f32,
        ])
    }
}

struct Press<T> {
    id: u64,
    at: [f32; 2],
    since_us: i64,
    spoiled: bool,
    payload: T,
}

/// One finger that goes down and up again close to where it went down, soon, with no other
/// finger on the field meanwhile. Anything else is a peek.
pub struct Taps<T> {
    down: Vec<u64>,
    press: Option<Press<T>>,
}

impl<T> Default for Taps<T> {
    fn default() -> Self {
        Self {
            down: Vec::new(),
            press: None,
        }
    }
}

impl<T> Taps<T> {
    /// Returns the payload taken when a tap's finger went down, once it lifts.
    pub fn finger(
        &mut self,
        id: u64,
        phase: Phase,
        at: [f32; 2],
        now_us: i64,
        payload: impl FnOnce() -> T,
    ) -> Option<T> {
        match phase {
            Phase::Down => {
                self.down.retain(|d| *d != id);
                self.down.push(id);
                if self.down.len() == 1 {
                    self.press = Some(Press {
                        id,
                        at,
                        since_us: now_us,
                        spoiled: false,
                        payload: payload(),
                    });
                } else if let Some(p) = &mut self.press {
                    p.spoiled = true;
                }
                None
            }
            Phase::Move => {
                if let Some(p) = self.press.as_mut().filter(|p| p.id == id) {
                    let moved = (at[0] - p.at[0]).hypot(at[1] - p.at[1]);
                    p.spoiled |= moved > TAP_SLOP_PX;
                }
                None
            }
            Phase::Up | Phase::Cancel => {
                self.down.retain(|d| *d != id);
                let p = self.press.take_if(|p| p.id == id)?;
                let moved = (at[0] - p.at[0]).hypot(at[1] - p.at[1]);
                let tap = phase == Phase::Up
                    && !p.spoiled
                    && moved <= TAP_SLOP_PX
                    && now_us - p.since_us <= TAP_MAX_US;
                tap.then_some(p.payload)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use camera_rig::{CameraRig, Mode, RigInput, RobotPose};
    use gpui_kit::size;

    use super::{CameraView, Lens, Phase, Size, TAP_MAX_US, Taps, frame, rotate};

    const HUD: Size<f32> = Size {
        width: 1920.0,
        height: 1080.0,
    };

    fn driving(mode: Mode, is_red: bool) -> CameraView {
        let mut rig = CameraRig::default();
        let input = RigInput {
            pose: Some(RobotPose {
                x: 5.0,
                y: 3.0,
                heading: 0.4,
            }),
            pose_trusted: true,
            is_red: Some(is_red),
            mode,
        };
        let mut view = rig.advance(0.0, &input);
        for _ in 0..400 {
            view = rig.advance(1.0 / 60.0, &input);
        }
        view
    }

    #[test]
    fn the_scene_and_the_field_frame_agree() {
        let w = frame::to_world(0.0, 0.0);
        assert!((w.x - 8.2705).abs() < 1e-9 && (w.z + 4.0345).abs() < 1e-9);
        let (x, y) = frame::from_world(frame::to_world(3.25, 7.5));
        assert!((x - 3.25).abs() < 1e-12 && (y - 7.5).abs() < 1e-12);
    }

    #[test]
    fn the_camera_aims_at_the_middle_of_the_picture() {
        let view = driving(Mode::Human, false);
        let lens = Lens::of(&view, HUD).unwrap();
        let t = view.target;
        let c = rotate(
            {
                let [x, y, z, w] = lens.rotation;
                [-x, -y, -z, w]
            },
            [
                t.x - lens.position[0],
                t.y - lens.position[1],
                t.z - lens.position[2],
            ],
        );
        assert!(
            c[0].abs() < 1e-9 && c[1].abs() < 1e-9 && c[2] < 0.0,
            "{c:?}"
        );
    }

    #[test]
    fn floor_points_round_trip_through_the_picture() {
        for (mode, is_red) in [(Mode::Human, false), (Mode::Human, true), (Mode::Ai, false)] {
            let lens = Lens::of(&driving(mode, is_red), HUD).unwrap();
            for field in [[5.0, 3.0], [6.5, 2.0], [4.2, 4.4], [8.0, 3.0]] {
                let Some(screen) = lens.screen_of(field) else {
                    continue;
                };
                let back = lens.floor_at(screen).unwrap();
                assert!(
                    (back[0] - field[0]).abs() < 1e-3 && (back[1] - field[1]).abs() < 1e-3,
                    "{mode:?} {field:?} {screen:?} {back:?}"
                );
            }
            for screen in [[960.0, 700.0], [200.0, 1000.0], [1700.0, 600.0]] {
                let field = lens.floor_at(screen).unwrap();
                let again = lens.screen_of(field).unwrap();
                assert!(
                    (again[0] - screen[0]).abs() < 0.05 && (again[1] - screen[1]).abs() < 0.05,
                    "{screen:?} {again:?}"
                );
            }
        }
    }

    #[test]
    fn the_robot_is_on_screen_below_the_sky() {
        let lens = Lens::of(&driving(Mode::Human, false), HUD).unwrap();
        let [sx, sy] = lens.screen_of([5.0, 3.0]).unwrap();
        assert!(
            (0.0..1920.0).contains(&sx) && (0.0..1080.0).contains(&sy),
            "{sx} {sy}"
        );
        let beyond = lens.floor_at([960.0, 0.0]);
        assert!(
            !beyond.is_some_and(crate::fsd::on_field),
            "the top edge looks past the field"
        );
    }

    #[test]
    fn a_hidden_field_takes_no_taps() {
        let mut rig = CameraRig::default();
        let parked = RigInput {
            pose: None,
            pose_trusted: false,
            is_red: None,
            mode: Mode::Parked,
        };
        assert!(Lens::of(&rig.advance(0.0, &parked), size(1920.0, 1080.0)).is_none());
    }

    #[test]
    fn a_short_still_touch_is_a_tap_and_anything_else_a_peek() {
        let mut t = Taps::default();
        let press = |t: &mut Taps<u8>, moves: &[[f32; 2]], up_us: i64| {
            t.finger(1, Phase::Down, [100.0, 100.0], 0, || 7);
            for &m in moves {
                assert_eq!(t.finger(1, Phase::Move, m, up_us / 2, || 0), None);
            }
            t.finger(
                1,
                Phase::Up,
                *moves.last().unwrap_or(&[100.0, 100.0]),
                up_us,
                || 0,
            )
        };
        assert_eq!(press(&mut t, &[], 120_000), Some(7));
        assert_eq!(
            press(&mut t, &[[108.0, 104.0]], 200_000),
            Some(7),
            "a little wobble"
        );
        assert_eq!(press(&mut t, &[[140.0, 100.0]], 150_000), None, "a drag");
        assert_eq!(
            press(&mut t, &[[140.0, 100.0], [100.0, 100.0]], 150_000),
            None,
            "a drag that comes back"
        );
        assert_eq!(press(&mut t, &[], TAP_MAX_US + 1), None, "a hold");

        t.finger(1, Phase::Down, [100.0, 100.0], 0, || 7);
        t.finger(1, Phase::Cancel, [100.0, 100.0], 50_000, || 0);
        assert_eq!(t.finger(1, Phase::Up, [100.0, 100.0], 60_000, || 0), None);
    }

    #[test]
    fn a_second_finger_makes_it_a_pinch() {
        let mut t = Taps::default();
        t.finger(1, Phase::Down, [100.0, 100.0], 0, || 1);
        t.finger(2, Phase::Down, [300.0, 100.0], 10_000, || 2);
        assert_eq!(t.finger(2, Phase::Up, [300.0, 100.0], 50_000, || 0), None);
        assert_eq!(t.finger(1, Phase::Up, [100.0, 100.0], 60_000, || 0), None);
        t.finger(3, Phase::Down, [100.0, 100.0], 100_000, || 3);
        assert_eq!(
            t.finger(3, Phase::Up, [100.0, 100.0], 150_000, || 0),
            Some(3)
        );
    }
}
