//! The renderer process against a stand-in host. Needs a GPU, and no models.
#![cfg(any(target_os = "macos", windows))]

mod common;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use common::{FakeHost, Image, Ring};
use protocol::{
    DriveMode, DriveState, FieldPose, Pointer, PointerKind, PointerPhase, Scene, ToHost, ToProducer,
};
use renderer::color_bars::{PATCHES, patch_center};

const RENDERER: &str = env!("CARGO_BIN_EXE_comp-renderer");
const TIMEOUT: Duration = Duration::from_secs(20);

fn assert_bars(image: &Image) {
    for (index, [r, g, b]) in PATCHES.into_iter().enumerate() {
        let (x, y) = patch_center(index);
        let pixel = image.pixel(
            (x * image.width as f32) as u32,
            (y * image.height as f32) as u32,
        );
        for (got, want) in pixel.into_iter().zip([r, g, b, 255]) {
            assert!(
                got.abs_diff(want) <= 1,
                "patch {index} is {pixel:?}, not {:?}",
                [r, g, b, 255]
            );
        }
    }
}

#[test]
fn colors_survive_the_trip_into_every_slot_and_through_a_resize() {
    let mut host = FakeHost::launch(RENDERER, &["--color-bars".into()]);
    host.open(1, Scene::Robot, (1920, 515), 120);
    let ring = host.ring(1, TIMEOUT);
    assert_eq!((ring.generation, ring.width, ring.height), (1, 1920, 515));
    assert_eq!(ring.ids.len(), 4);
    let frames: Vec<_> = (0..4).map(|_| host.unacked_frame(1, 1, TIMEOUT)).collect();
    let mut slots: Vec<_> = frames.iter().map(|frame| frame.slot).collect();
    slots.sort();
    assert_eq!(slots, [0, 1, 2, 3]);
    for slot in slots {
        assert_bars(&ring.read(slot));
    }

    host.send(&ToProducer::Resize {
        view: 1,
        width: 1001,
        height: 333,
        scale: 2.0,
    });
    let resized = host.ring(1, TIMEOUT);
    assert_eq!(
        (resized.generation, resized.width, resized.height),
        (2, 1001, 333)
    );
    let frame = host.frame(1, 2, TIMEOUT);
    let image = resized.read(frame.slot);
    assert_eq!((image.width, image.height), (1001, 333));
    assert_bars(&image);
}

#[test]
fn views_at_different_rates_are_complete_from_their_first_frame() {
    let mut host = FakeHost::launch(RENDERER, &[]);
    host.open(1, Scene::Cube, (640, 300), 120);
    host.open(2, Scene::Cube, (320, 200), 30);
    let mut rings = HashMap::new();
    let mut frames = [0; 2];
    while frames[1] < 30 {
        let message = host.next(Instant::now() + TIMEOUT).expect("stalled");
        if let Some(ring) = Ring::from_message(host.child.id(), &message) {
            rings.insert(ring.view, ring);
        }
        match message {
            ToHost::Frame {
                view,
                generation,
                slot,
                seq,
                ..
            } => {
                assert_bars(&rings[&view].read(slot));
                frames[view as usize - 1] += 1;
                host.send(&ToProducer::Ack {
                    view,
                    generation,
                    slot,
                    seq,
                    painted: None,
                });
            }
            ToHost::Surfaces { .. } | ToHost::Status { .. } => {}
        }
    }
    assert!(frames[0] > frames[1] * 2, "{frames:?}");
}

#[test]
fn a_view_that_is_never_acked_leaves_the_others_at_full_rate_and_resumes_on_its_ack() {
    const FPS: u32 = 60;
    const SECONDS: u32 = 3;
    let mut host = FakeHost::launch(RENDERER, &[]);
    host.open(1, Scene::Cube, (640, 300), FPS);
    host.open(2, Scene::Cube, (320, 200), FPS);

    let mut stalled = None;
    let mut run = |host: &mut FakeHost, ack_both: bool| {
        let mut frames = [0; 2];
        let end = Instant::now() + Duration::from_secs(SECONDS.into());
        while let Some(message) = host.next(end) {
            let ToHost::Frame {
                view,
                generation,
                slot,
                seq,
                ..
            } = message
            else {
                continue;
            };
            frames[view as usize - 1] += 1;
            let ack = ToProducer::Ack {
                view,
                generation,
                slot,
                seq,
                painted: None,
            };
            if view == 1 || ack_both {
                host.send(&ack);
            } else {
                stalled = Some(ack);
            }
        }
        (frames, stalled.take())
    };

    host.frame(1, 1, TIMEOUT);
    let full = FPS * SECONDS * 9 / 10;
    let (frames, newest) = run(&mut host, false);
    eprintln!("view 2 never acked: {frames:?} frames in {SECONDS} s");
    assert!(frames[0] >= full, "{frames:?}");
    assert!(frames[1] <= 4, "{frames:?}");

    host.send(&newest.expect("view 2 sent no frame"));
    let (frames, _) = run(&mut host, true);
    eprintln!("view 2 acked again: {frames:?} frames in {SECONDS} s");
    assert!(frames.iter().all(|&count| count >= full), "{frames:?}");
}

#[test]
fn stops_at_the_ring_limit_and_echoes_input_stamps() {
    let mut host = FakeHost::launch(RENDERER, &["--color-bars".into()]);
    host.open(7, Scene::Robot, (320, 200), 120);
    host.ring(7, TIMEOUT);
    let mut unacked = Vec::new();
    let mut deadline = Instant::now() + TIMEOUT;
    while let Some(message) = host.next(deadline) {
        if let ToHost::Frame { slot, seq, .. } = message {
            unacked.push((slot, seq));
            deadline = Instant::now() + Duration::from_millis(500);
        }
    }
    assert_eq!(unacked.len(), 4);

    host.send(&ToProducer::Pointer(Pointer {
        view: 7,
        kind: PointerKind::Mouse,
        id: 0,
        phase: PointerPhase::Move,
        x: 1.0,
        y: 1.0,
        button: 0,
        mods: 0,
        wheel_x: 0.0,
        wheel_y: 0.0,
        magnify: 1.0,
        stamp: 1234,
    }));
    host.send(&ToProducer::Ack {
        view: 7,
        generation: 1,
        slot: unacked[3].0,
        seq: unacked[3].1,
        painted: None,
    });
    assert_eq!(host.frame(7, 1, TIMEOUT).input_stamp, 1234);
}

#[test]
fn inactive_views_send_nothing_and_reopened_ones_start_over() {
    let mut host = FakeHost::launch(RENDERER, &["--color-bars".into()]);
    host.open(1, Scene::Robot, (320, 200), 60);
    host.ring(1, TIMEOUT);
    host.frame(1, 1, TIMEOUT);
    host.send(&ToProducer::SetActive {
        view: 1,
        active: false,
    });
    std::thread::sleep(Duration::from_millis(300));
    while host.next(Instant::now()).is_some() {}
    assert!(
        host.next(Instant::now() + Duration::from_millis(300))
            .is_none()
    );
    host.send(&ToProducer::CloseView { view: 1 });
    host.open(1, Scene::Robot, (200, 320), 60);
    let ring = host.ring(1, TIMEOUT);
    assert_eq!((ring.width, ring.height), (200, 320));
    let frame = host.frame(1, ring.generation, TIMEOUT);
    assert_bars(&ring.read(frame.slot));
}

#[test]
fn exits_when_the_host_goes_away() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    let mut child = std::process::Command::new(RENDERER)
        .args(["--port", &port])
        .spawn()
        .unwrap();
    let (stream, _) = listener.accept().unwrap();
    std::thread::sleep(Duration::from_millis(500));
    drop(stream);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success(), "{status}");
            break;
        }
        if Instant::now() > deadline {
            child.kill().unwrap();
            panic!("still running");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_planned_path_is_blue_under_ai_gray_under_human_and_gone_when_parked() {
    const BLUE: [u8; 3] = [0x1a, 0x73, 0xff];
    const GRAY: [u8; 3] = [0xa3, 0xa7, 0xad];
    const CLEAR: [u8; 3] = [0x0b, 0x0d, 0x12];
    let flags = ["--max-ahead", "1", "--step-hz", "10"].map(String::from);
    let mut host = FakeHost::launch(RENDERER, &flags);
    let drive = |mode| {
        ToProducer::Drive(DriveState {
            mode,
            is_red: Some(false),
            pose: Some(FieldPose {
                x: 8.0,
                y: 4.0,
                heading: 0.0,
            }),
            pose_trusted: true,
        })
    };
    host.send(&ToProducer::PlannedPath {
        points: vec![[8.0, 4.0], [12.0, 4.0]],
        rolling: false,
    });
    host.send(&drive(DriveMode::Ai));
    host.open(1, Scene::HeadsUp, (640, 360), 1000);
    let ring = host.ring(1, TIMEOUT);
    for (mode, want) in [
        (DriveMode::Ai, BLUE),
        (DriveMode::Human, GRAY),
        (DriveMode::Unknown, GRAY),
        (DriveMode::Parked, CLEAR),
        (DriveMode::Ai, BLUE),
    ] {
        host.send(&drive(mode));
        let mut slot = 0;
        for _ in 0..40 {
            slot = host.frame(1, 1, TIMEOUT).slot;
        }
        // A little ahead of the robot, seen from behind it.
        let pixel = ring.read(slot).pixel(320, 144);
        for (got, want) in pixel.into_iter().zip(want) {
            assert!(got.abs_diff(want) <= 1, "{mode:?}: {pixel:?}");
        }
    }
}

#[test]
fn the_path_neither_flickers_nor_shakes_while_it_is_replanned() {
    const BLUE: [u8; 3] = [0x1a, 0x73, 0xff];
    const HZ: f64 = 60.0;
    let flags = ["--max-ahead", "1", "--step-hz", "60"].map(String::from);
    let mut host = FakeHost::launch(RENDERER, &flags);
    let state_at = |frame: u32| {
        let x = 4.0 + 3.0 * f64::from(frame) / HZ;
        let wobble = |x: f64| 0.015 * (f64::from(frame) * 2.4 + x * 3.0).sin();
        let points = (0..=40)
            .map(|i| x + f64::from(i) * 0.1)
            .map(|x| [x as f32, (4.0 + wobble(x)) as f32])
            .collect();
        let drive = DriveState {
            mode: DriveMode::Ai,
            is_red: Some(false),
            pose: Some(FieldPose {
                x,
                y: 4.0,
                heading: 0.0,
            }),
            pose_trusted: true,
        };
        [
            ToProducer::PlannedPath {
                points,
                rolling: true,
            },
            ToProducer::Drive(drive),
        ]
    };
    for message in state_at(0) {
        host.send(&message);
    }
    host.open(1, Scene::HeadsUp, (640, 360), 1000);
    let ring = host.ring(1, TIMEOUT);
    let mut edges: Option<[u32; 2]> = None;
    for frame in 1..=180 {
        let drawn = host.unacked_frame(1, ring.generation, TIMEOUT);
        let image = ring.read(drawn.slot);
        if frame > 60 {
            let is_path = |x: &u32| {
                let pixel = image.pixel(*x, 144);
                pixel.into_iter().zip(BLUE).all(|(a, b)| a.abs_diff(b) <= 1)
            };
            let first = (0..640).find(is_path).expect("the path");
            let last = (0..640).rev().find(is_path).expect("the path");
            assert!(
                (first..=last).all(|x| is_path(&x)),
                "a gap in frame {frame}"
            );
            assert!(last - first > 30, "{first} to {last} in frame {frame}");
            if let Some(before) = edges {
                let moved = first.abs_diff(before[0]).max(last.abs_diff(before[1]));
                assert!(moved <= 1, "the edge jumped {moved} px in frame {frame}");
            }
            edges = Some([first, last]);
        }
        for message in state_at(frame) {
            host.send(&message);
        }
        host.send(&ToProducer::Ack {
            view: 1,
            generation: ring.generation,
            slot: drawn.slot,
            seq: drawn.seq,
            painted: None,
        });
    }
}

#[test]
fn a_finger_turns_the_heads_up_view_until_it_lifts_even_across_a_driver_change() {
    const BLUE: [u8; 3] = [0x1a, 0x73, 0xff];
    const GRAY: [u8; 3] = [0xa3, 0xa7, 0xad];
    let flags = ["--max-ahead", "1", "--step-hz", "30"].map(String::from);
    let mut host = FakeHost::launch(RENDERER, &flags);
    let drive = |mode| {
        ToProducer::Drive(DriveState {
            mode,
            is_red: Some(false),
            pose: Some(FieldPose {
                x: 8.0,
                y: 4.0,
                heading: 0.0,
            }),
            pose_trusted: true,
        })
    };
    let touch = |view, phase, x| {
        ToProducer::Pointer(Pointer {
            view,
            kind: PointerKind::Touch,
            id: 5,
            phase,
            x,
            y: 100.0,
            button: 0,
            mods: 0,
            wheel_x: 0.0,
            wheel_y: 0.0,
            magnify: 1.0,
            stamp: 1,
        })
    };
    host.send(&ToProducer::PlannedPath {
        points: vec![[8.0, 4.0], [12.0, 4.0]],
        rolling: false,
    });
    host.send(&drive(DriveMode::Human));
    host.open(1, Scene::HeadsUp, (640, 360), 1000);
    let ring = host.ring(1, TIMEOUT);
    let path_is = |host: &mut FakeHost, seconds: u32, color: [u8; 3]| {
        let mut slot = 0;
        for _ in 0..seconds * 30 {
            slot = host.frame(1, 1, TIMEOUT).slot;
        }
        let pixel = ring.read(slot).pixel(320, 144);
        pixel
            .into_iter()
            .zip(color)
            .all(|(a, b)| a.abs_diff(b) <= 1)
    };
    assert!(path_is(&mut host, 1, GRAY));

    host.send(&touch(2, PointerPhase::Down, 250.0));
    host.send(&touch(2, PointerPhase::Move, 50.0));
    assert!(path_is(&mut host, 1, GRAY), "a view that is not open");

    host.send(&touch(1, PointerPhase::Down, 250.0));
    host.send(&touch(1, PointerPhase::Move, 50.0));
    assert!(!path_is(&mut host, 5, GRAY), "held");
    host.send(&touch(1, PointerPhase::Cancel, 50.0));
    assert!(path_is(&mut host, 2, GRAY), "returned");

    host.send(&touch(1, PointerPhase::Down, 250.0));
    host.send(&touch(1, PointerPhase::Move, 50.0));
    assert!(!path_is(&mut host, 1, GRAY), "turned again");
    host.send(&drive(DriveMode::Ai));
    assert!(
        !path_is(&mut host, 2, BLUE),
        "held across the driver change"
    );
    host.send(&touch(1, PointerPhase::Move, 450.0));
    assert!(!path_is(&mut host, 1, BLUE), "the same finger");
    host.send(&touch(1, PointerPhase::Move, 250.0));
    assert!(
        path_is(&mut host, 1, BLUE),
        "turned back by the same finger"
    );
    host.send(&touch(1, PointerPhase::Move, 50.0));
    host.send(&touch(1, PointerPhase::Up, 50.0));
    assert!(path_is(&mut host, 3, BLUE), "lifted");
}

#[test]
fn a_still_scene_is_held_unchanged_and_shows_the_next_move() {
    const HELD: Duration = Duration::from_millis(300);
    let mut host = FakeHost::launch(RENDERER, &[]);
    let drive = |x| {
        ToProducer::Drive(DriveState {
            mode: DriveMode::Ai,
            is_red: Some(false),
            pose: Some(FieldPose {
                x,
                y: 4.0,
                heading: 0.0,
            }),
            pose_trusted: true,
        })
    };
    host.send(&ToProducer::PlannedPath {
        points: vec![[8.0, 4.0], [12.0, 4.0]],
        rolling: false,
    });
    host.send(&drive(8.0));
    host.open(1, Scene::HeadsUp, (640, 360), 60);
    let ring = host.ring(1, TIMEOUT);

    let deadline = Instant::now() + TIMEOUT;
    let mut before = host.frame(1, 1, TIMEOUT);
    let (last_moving, held) = loop {
        let asked = Instant::now();
        let image = ring.read(before.slot);
        let frame = host.frame(1, 1, TIMEOUT);
        if asked.elapsed() > HELD {
            break (image, ring.read(frame.slot));
        }
        before = frame;
        assert!(Instant::now() < deadline, "it never came to rest");
    };
    assert!(last_moving.rgba == held.rgba, "the held frame changed");

    host.send(&drive(9.0));
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let frame = host.frame(1, 1, TIMEOUT);
        if ring.read(frame.slot).rgba != held.rgba {
            break;
        }
        assert!(Instant::now() < deadline, "the move never showed");
    }
}

#[test]
fn the_parked_view_is_the_same_wherever_the_robot_stands() {
    let flags = ["--max-ahead", "1", "--step-hz", "60"].map(String::from);
    let mut parked_at = |x, y| {
        let mut host = FakeHost::launch(RENDERER, &flags);
        host.send(&ToProducer::Drive(DriveState {
            mode: DriveMode::Parked,
            is_red: Some(true),
            pose: Some(FieldPose {
                x,
                y,
                heading: std::f64::consts::PI,
            }),
            pose_trusted: true,
        }));
        host.open(1, Scene::HeadsUp, (1280, 720), 1000);
        let ring = host.ring(1, TIMEOUT);
        let mut slot = 0;
        for _ in 0..30 {
            slot = host.frame(1, ring.generation, TIMEOUT).slot;
        }
        ring.read(slot)
    };
    let mid_field = parked_at(8.27, 4.035);
    for (place, x, y) in [
        ("where a match starts", 14.141, 1.3),
        ("on a bump", 12.2, 2.6),
        ("in a trench", 11.9, 0.66),
    ] {
        let image = parked_at(x, y);
        let pairs = image.rgba.iter().zip(&mid_field.rgba);
        let most = pairs.map(|(a, b)| a.abs_diff(*b)).max();
        let differing = image.rgba.chunks(4).zip(mid_field.rgba.chunks(4));
        let differing = differing.filter(|(a, b)| a != b).count();
        eprintln!("{place}: {differing} pixels differ, by up to {most:?}");
        assert!(most <= Some(1), "{place}: {differing} pixels, {most:?}");
    }
}
