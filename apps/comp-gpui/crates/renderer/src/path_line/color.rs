//! The color of the ribbon as the heads-up view hands it to the GPU.

use bevy::prelude::*;
use protocol::{DriveMode, DriveState, FieldPose};

use super::{INVISIBLE, Pass, PathMaterial};
use crate::field::FieldMaterial;
use crate::fuel_map::FuelMaterial;
use crate::heads_up::HeadsUp;
use crate::others::OthersMaterial;
use crate::stage::StageKind;

const FPS: f64 = 120.0;
const GRAY: [f32; 3] = [163.0 / 255.0, 167.0 / 255.0, 173.0 / 255.0];
const BLUE: [f32; 3] = [26.0 / 255.0, 115.0 / 255.0, 1.0];
const PATH: &[[f32; 2]] = &[[8.0, 4.0], [9.0, 4.0], [10.0, 4.0], [11.0, 4.0]];

#[derive(Clone, Copy, Debug)]
struct Look {
    color: [f32; 3],
    opacity: f32,
}

impl Look {
    fn is(self, color: [f32; 3]) -> bool {
        (0..3).all(|i| (self.color[i] - color[i]).abs() < 0.004)
    }

    /// 0 for gray, 1 for blue.
    fn blue(self) -> f32 {
        (self.color[0] - GRAY[0]) / (BLUE[0] - GRAY[0])
    }
}

struct Drive {
    app: App,
    heads_up: HeadsUp,
}

impl Drive {
    fn new(mode: DriveMode, path: &[[f32; 2]]) -> Self {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<FieldMaterial>>()
            .init_resource::<Assets<OthersMaterial>>()
            .init_resource::<Assets<FuelMaterial>>()
            .init_resource::<Assets<PathMaterial>>();
        let heads_up = HeadsUp::new(false, app.world_mut());
        let mut drive = Self { app, heads_up };
        drive.switch(mode, path);
        drive.run(2.0);
        drive
    }

    fn switch(&mut self, mode: DriveMode, path: &[[f32; 2]]) {
        self.heads_up.set_drive(DriveState {
            mode,
            is_red: Some(false),
            pose: Some(FieldPose {
                x: 8.0,
                y: 4.0,
                heading: 0.0,
            }),
            pose_trusted: true,
        });
        self.heads_up.set_path(path, true);
    }

    /// The ribbon in every frame that shows it.
    fn run(&mut self, seconds: f64) -> Vec<Look> {
        (0..(seconds * FPS).round() as usize)
            .filter_map(|_| {
                self.heads_up.step(1.0 / FPS, self.app.world_mut());
                self.look()
            })
            .collect()
    }

    fn look(&mut self) -> Option<Look> {
        let world = self.app.world_mut();
        let mut layers = world.query::<(&MeshMaterial3d<PathMaterial>, &Visibility)>();
        let materials = world.resource::<Assets<PathMaterial>>();
        let (material, visibility) = layers
            .iter(world)
            .map(|(material, visibility)| (materials.get(material).unwrap(), *visibility))
            .find(|(material, _)| material.pass == Pass::Surface)
            .unwrap();
        let color = Srgba::from(material.line.color);
        (visibility != Visibility::Hidden && f64::from(color.alpha) > INVISIBLE).then_some(Look {
            color: [color.red, color.green, color.blue],
            opacity: color.alpha,
        })
    }
}

#[track_caller]
fn assert_fades(looks: &[Look], from: f32, to: f32) {
    let blue: Vec<f32> = looks.iter().map(|look| look.blue()).collect();
    assert!((blue[0] - from).abs() < 0.05, "starts at {}", blue[0]);
    let last = blue[blue.len() - 1];
    assert!((last - to).abs() < 0.01, "ends at {last}");
    for pair in blue.windows(2) {
        let step = pair[1] - pair[0];
        assert!(step * (to - from).signum() >= -1e-3, "turns back by {step}");
        assert!(step.abs() < 0.05, "jumps by {step}");
    }
    let halfway = blue.iter().filter(|b| (0.1..0.9).contains(*b)).count();
    assert!(halfway as f64 / FPS > 0.3, "only {halfway} frames between");
}

#[test]
fn a_ribbon_that_appears_as_the_robot_starts_driving_is_blue_from_its_first_frame() {
    for path_comes_after in [0.0, 1.0 / FPS, 0.1, 0.3] {
        let mut drive = Drive::new(DriveMode::Human, &[]);
        assert!(drive.look().is_none());
        drive.switch(DriveMode::Ai, &[]);
        assert!(drive.run(path_comes_after).is_empty());
        drive.switch(DriveMode::Ai, PATH);
        let looks = drive.run(1.0);
        assert!(looks[0].opacity < 0.1, "{:?}", looks[0]);
        assert_eq!(looks[looks.len() - 1].opacity, 1.0);
        for look in looks {
            assert!(look.is(BLUE), "{path_comes_after}: {look:?}");
        }
    }
}

#[test]
fn a_gray_ribbon_fades_to_blue_as_the_robot_starts_driving() {
    let mut drive = Drive::new(DriveMode::Human, PATH);
    assert!(drive.look().unwrap().is(GRAY));
    drive.switch(DriveMode::Ai, PATH);
    let looks = drive.run(2.0);
    assert!(looks.iter().all(|look| look.opacity == 1.0));
    assert_fades(&looks, 0.0, 1.0);
}

#[test]
fn a_blue_ribbon_fades_to_gray_as_a_person_takes_over() {
    let mut drive = Drive::new(DriveMode::Ai, PATH);
    assert!(drive.look().unwrap().is(BLUE));
    drive.switch(DriveMode::Human, PATH);
    let looks = drive.run(2.0);
    assert!(looks.iter().all(|look| look.opacity == 1.0));
    assert_fades(&looks, 1.0, 0.0);
}

#[test]
fn a_ribbon_that_changes_to_another_plan_fades_to_the_other_color_as_ever() {
    const AROUND: [&[[f32; 2]]; 2] = [
        &[[8.0, 4.0], [9.0, 4.0], [10.0, 5.0], [10.0, 6.5]],
        &[[8.0, 4.0], [7.0, 4.0], [6.0, 3.0], [6.0, 1.5]],
    ];
    for (from, to, blue) in [
        (DriveMode::Human, DriveMode::Ai, [0.0, 1.0]),
        (DriveMode::Ai, DriveMode::Human, [1.0, 0.0]),
    ] {
        for frames_before in 0..30 {
            let mut drive = Drive::new(from, AROUND[0]);
            drive.switch(from, AROUND[1]);
            for _ in 0..frames_before {
                drive.run(1.0 / FPS);
            }
            drive.switch(to, AROUND[1]);
            let looks = drive.run(2.0);
            assert_eq!(looks.len(), (2.0 * FPS) as usize);
            assert!(looks.iter().all(|look| look.opacity == 1.0));
            assert_fades(&looks, blue[0], blue[1]);
        }
    }
}

#[test]
fn a_ribbon_still_fading_out_after_a_takeover_never_jumps_in_color_on_a_re_engage() {
    for frames_out in 1..=30 {
        let mut drive = Drive::new(DriveMode::Ai, PATH);
        drive.switch(DriveMode::Human, &[]);
        let mut looks = vec![drive.look().unwrap()];
        looks.extend(drive.run(f64::from(frames_out) / FPS));
        let is_gone = drive.look().is_none();
        assert_eq!(is_gone, frames_out >= 15, "{frames_out}");
        let shown_before = looks.len();
        drive.switch(DriveMode::Ai, PATH);
        looks.extend(drive.run(2.0));
        for (i, pair) in looks.windows(2).enumerate() {
            let step = (pair[1].blue() - pair[0].blue()).abs();
            let reappears = is_gone && i + 1 == shown_before;
            assert!(reappears || step < 0.05, "{frames_out}: jumps by {step}");
        }
        if is_gone {
            assert!(looks[shown_before..].iter().all(|look| look.is(BLUE)));
        }
        assert!(looks[looks.len() - 1].is(BLUE));
    }
}
