use super::geometry::{
    GRIP_STRIP, LEFT_BUTTONS, RIGHT_BUTTONS, RING, distance_from_base_mm, visible,
};
use super::*;
use crate::dash::{DriveState, Link};

fn input(now_s: f64, link: Link, drive: Option<DriveState>) -> StickInput {
    StickInput {
        now_s,
        link,
        drive,
        is_red: Some(false),
        motion: None,
        controls: StickControls::default(),
    }
}

fn live(now_s: f64, drive: DriveState) -> StickInput {
    input(now_s, Link::Live, Some(drive))
}

fn run(
    engine: &mut StickLedEngine,
    hz: f64,
    from: f64,
    to: f64,
    script: impl Fn(f64) -> StickInput,
) -> Vec<(f64, StickLeds)> {
    let first = (from * hz).round() as i64;
    let last = (to * hz).round() as i64;
    (first..last)
        .map(|i| {
            let t = i as f64 / hz;
            (t, engine.tick(&script(t)))
        })
        .collect()
}

fn last(frames: &[(f64, StickLeds)]) -> StickLeds {
    frames.last().unwrap().1
}

fn whiteness(c: Rgb) -> f32 {
    c.r.min(c.g).min(c.b)
}

fn all_dark(f: &StickLeds) -> bool {
    f.iter().all(|c| c.max_channel() < 0.01)
}

fn is(c: Rgb, hex: u32) -> bool {
    c.distance(Rgb::from_srgb_hex(hex)) < 0.02
}

fn filled_with(f: &StickLeds, hex: u32) -> bool {
    (0..LED_COUNT).all(|i| {
        if visible(i) {
            is(f[i], hex)
        } else {
            f[i] == Rgb::BLACK
        }
    })
}

fn settled_in(engine: &mut StickLedEngine, drive: DriveState) -> f64 {
    run(engine, 60.0, 0.0, 4.0, |t| live(t, drive));
    4.0
}

#[test]
fn spinner_waits_for_the_robot_on_the_ring_only() {
    let mut e = StickLedEngine::new(StickRole::Driving);
    let frames = run(&mut e, 60.0, 0.0, 3.0, |t| input(t, Link::NoLink, None));
    assert!(all_dark(&frames[10].1), "dark during the launch grace");
    assert_eq!(e.phase(), StickPhase::Waiting);
    let f = last(&frames);
    let ring: Vec<f32> = RING.iter().map(|&i| f[i].max_channel()).collect();
    let (lo, hi) = ring
        .iter()
        .fold((1.0f32, 0.0f32), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    assert!(
        lo > 0.0 && hi > 0.3 && hi > 3.0 * lo,
        "a bright head over a dim ring: {ring:?}"
    );
    assert!(
        RING.iter().all(|&i| whiteness(f[i]) == f[i].max_channel()),
        "white"
    );
    for i in GRIP_STRIP.iter().chain(&LEFT_BUTTONS).chain(&RIGHT_BUTTONS) {
        assert_eq!(f[*i], Rgb::BLACK);
    }
}

#[test]
fn spinner_turns_clockwise_seen_from_above() {
    let mut e = StickLedEngine::new(StickRole::Driving);
    let frames = run(&mut e, 60.0, 0.0, 4.0, |t| input(t, Link::NoLink, None));
    let brightest = |f: &StickLeds| {
        *RING
            .iter()
            .max_by(|&&a, &&b| f[a].r.total_cmp(&f[b].r))
            .unwrap()
    };
    let mut steps = 0;
    let mut prev = brightest(&frames[60].1);
    for (_, f) in &frames[60..] {
        let now = brightest(f);
        if now != prev {
            let pos = |led: usize| RING.iter().position(|&r| r == led).unwrap();
            assert_eq!(pos(now), (pos(prev) + 1) % 8, "clockwise is up the index");
            steps += 1;
            prev = now;
        }
    }
    assert!(steps >= 8);
}

#[test]
fn connecting_spreads_white_then_green_then_rests_dark() {
    let mut e = StickLedEngine::new(StickRole::Driving);
    let script = |t: f64| {
        if t < 3.0 {
            input(t, Link::NoLink, None)
        } else {
            live(t, DriveState::Parked)
        }
    };
    let frames = run(&mut e, 60.0, 0.0, 8.0, script);
    let at = |t: f64| frames.iter().find(|(ft, _)| *ft >= t).unwrap().1;
    let brightened = at(3.0 + tuning::BOOT_BRIGHTEN_S);
    assert!(
        RING.iter().all(|&i| whiteness(brightened[i]) > 0.9),
        "the spinner brightens to white"
    );
    for i in (0..LED_COUNT).filter(|&i| visible(i)) {
        let white = frames
            .iter()
            .position(|(t, f)| *t >= 3.0 && whiteness(f[i]) > 0.8);
        let green = frames
            .iter()
            .position(|(t, f)| *t >= 3.0 && is(f[i], tuning::GREEN));
        let (Some(white), Some(green)) = (white, green) else {
            panic!("LED {i} went white {white:?} and green {green:?}");
        };
        assert!(white < green, "LED {i} is white before green");
    }
    assert!(all_dark(&last(&frames)));
    assert_eq!(e.phase(), StickPhase::Showing);
}

#[test]
fn already_connected_skips_the_spinner() {
    let mut e = StickLedEngine::new(StickRole::Driving);
    let first = e.tick(&live(0.0, DriveState::Human));
    assert_eq!(e.phase(), StickPhase::Booting);
    assert!(all_dark(&first));
    let frames = run(&mut e, 60.0, 1.0 / 60.0, 4.0, |t| {
        live(t, DriveState::Human)
    });
    for i in (0..LED_COUNT).filter(|&i| visible(i)) {
        assert!(
            frames.iter().any(|(_, f)| whiteness(f[i]) > 0.8),
            "LED {i} goes white"
        );
    }
    assert!(
        filled_with(&last(&frames), tuning::GREEN),
        "ends in the current state, HUMAN"
    );
}

#[test]
fn spread_order_follows_distance_from_the_base() {
    let mut e = StickLedEngine::new(StickRole::Rotation);
    let frames = run(&mut e, 120.0, 0.0, 3.0, |t| live(t, DriveState::Parked));
    let mut lit: Vec<(f32, f64)> = (0..LED_COUNT)
        .filter(|&i| visible(i))
        .map(|i| {
            let t = frames
                .iter()
                .find(|(_, f)| whiteness(f[i]) > 0.5)
                .unwrap()
                .0;
            (distance_from_base_mm(i), t)
        })
        .collect();
    lit.sort_by(|a, b| a.0.total_cmp(&b.0));
    for pair in lit.windows(2) {
        assert!(pair[0].1 <= pair[1].1, "{pair:?}");
    }
    assert!(
        lit.last().unwrap().1 - lit[0].1 > 0.2,
        "a visible spread, not a flash"
    );
}

#[test]
fn reconnecting_plays_the_sequence_and_ends_in_the_current_state() {
    let mut e = StickLedEngine::new(StickRole::Driving);
    let script = |t: f64| match t {
        t if t < 4.0 => live(t, DriveState::Human),
        t if t < 7.0 => input(t, Link::NoLink, Some(DriveState::Human)),
        t => live(t, DriveState::Fsd),
    };
    let frames = run(&mut e, 60.0, 0.0, 6.9, script);
    assert_eq!(e.phase(), StickPhase::Waiting);
    let lost = last(&frames);
    assert!(
        GRIP_STRIP.iter().all(|&i| lost[i] == Rgb::BLACK),
        "back to the spinner"
    );
    let frames = run(&mut e, 60.0, 6.9, 11.0, script);
    assert!(
        frames.iter().any(|(_, f)| is(f[2], tuning::GREEN)),
        "the green spread plays again"
    );
    let end = last(&frames);
    assert!(
        RING.iter().all(|&i| end[i].b > 0.6 && end[i].r < 0.05),
        "ends blue for FSD: {:?}",
        end[12]
    );
}

#[test]
fn estop_takes_over_on_the_same_tick() {
    let red = |f: &StickLeds| filled_with(f, tuning::RED);

    let mut e = StickLedEngine::new(StickRole::Driving);
    let t = settled_in(&mut e, DriveState::Human);
    let mut pushed = live(t, DriveState::Estop);
    pushed.controls.axes[0] = 1.0;
    pushed.controls.buttons = 1;
    assert!(red(&e.tick(&pushed)), "from HUMAN, highlights gone too");

    let mut e = StickLedEngine::new(StickRole::Driving);
    run(&mut e, 60.0, 0.0, 0.3, |t| live(t, DriveState::Parked));
    assert!(
        red(&e.tick(&live(0.3, DriveState::Estop))),
        "during the boot"
    );

    let mut e = StickLedEngine::new(StickRole::Driving);
    let t = settled_in(&mut e, DriveState::Human);
    run(&mut e, 60.0, t, t + 0.4, |t| live(t, DriveState::Fsd));
    assert!(
        red(&e.tick(&live(t + 0.4, DriveState::Estop))),
        "in the middle of the FSD grow"
    );

    let mut e = StickLedEngine::new(StickRole::Driving);
    run(&mut e, 60.0, 0.0, 2.0, |t| input(t, Link::NoLink, None));
    assert!(
        red(&e.tick(&live(2.0, DriveState::Estop))),
        "connecting to an e-stopped robot"
    );
}

fn ring_whiteness(f: &StickLeds) -> Vec<(usize, f32)> {
    RING.iter().map(|&i| (i, whiteness(f[i]))).collect()
}

fn brightest_two(f: &StickLeds) -> [usize; 2] {
    let mut ring = ring_whiteness(f);
    ring.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut two = [ring[0].0, ring[1].0];
    two.sort();
    two
}

#[test]
fn pushing_the_stick_lights_the_ring_that_way() {
    let mut e = StickLedEngine::new(StickRole::Driving);
    let t = settled_in(&mut e, DriveState::Human);
    let rest = e.tick(&live(t, DriveState::Human));
    assert!(filled_with(&rest, tuning::GREEN), "no highlight at rest");
    for (axes, expected) in [
        ([1.0, 0.0], [14, 15]),
        ([-1.0, 0.0], [18, 19]),
        ([0.0, -1.0], [12, 13]),
        ([0.0, 1.0], [16, 17]),
    ] {
        let mut i = live(t, DriveState::Human);
        i.controls.axes[0] = axes[0];
        i.controls.axes[1] = axes[1];
        let f = e.tick(&i);
        assert_eq!(
            brightest_two(&f),
            expected,
            "push {axes:?}: {:?}",
            ring_whiteness(&f)
        );
    }
    let mut deflected = |x: f32| {
        let mut i = live(t, DriveState::Human);
        i.controls.axes[0] = x;
        whiteness(e.tick(&i)[15])
    };
    let (small, half, full) = (deflected(0.03), deflected(0.5), deflected(1.0));
    assert!(
        small < 1e-3 && small < half && half < full,
        "{small} {half} {full}"
    );
}

#[test]
fn fsd_ring_shows_the_driver_relative_direction_of_travel() {
    for (vx, vy, is_red, expected) in [
        (3.0, 0.0, Some(false), [12, 13]),
        (3.0, 0.0, Some(true), [16, 17]),
        (3.0, 0.0, None, [12, 13]),
        (0.0, 3.0, Some(false), [18, 19]),
        (0.0, -3.0, Some(false), [14, 15]),
    ] {
        let mut e = StickLedEngine::new(StickRole::Driving);
        let script = |t: f64| {
            let mut i = live(
                t,
                if t < 2.0 {
                    DriveState::Human
                } else {
                    DriveState::Fsd
                },
            );
            i.is_red = is_red;
            i.motion = Some(RobotMotion {
                vx,
                vy,
                ..Default::default()
            });
            i
        };
        let f = last(&run(&mut e, 60.0, 0.0, 6.0, script));
        assert_eq!(brightest_two(&f), expected, "v ({vx}, {vy}) red {is_red:?}");
        assert!(whiteness(f[expected[0]]).max(whiteness(f[expected[1]])) > 0.3);
    }
}

#[test]
fn rotation_stick_trails_its_comet_behind_the_turn() {
    let ring_for = |omega: f32| {
        let mut e = StickLedEngine::new(StickRole::Rotation);
        let script = |t: f64| {
            let mut i = live(
                t,
                if t < 2.0 {
                    DriveState::Human
                } else {
                    DriveState::Fsd
                },
            );
            i.motion = Some(RobotMotion {
                omega,
                ..Default::default()
            });
            i
        };
        last(&run(&mut e, 60.0, 0.0, 6.0, script))
    };
    let ccw = ring_for(2.0);
    assert!(
        whiteness(ccw[13]) > whiteness(ccw[12]),
        "turning left, the tail is on the right"
    );
    let cw = ring_for(-2.0);
    assert!(
        whiteness(cw[12]) > whiteness(cw[13]),
        "turning right, the tail is on the left"
    );
    let still = ring_for(0.0);
    assert!(
        RING.iter().all(|&i| whiteness(still[i]) < 0.02),
        "no comet when not turning"
    );
}

#[test]
fn rotation_comet_follows_the_heading() {
    let mut e = StickLedEngine::new(StickRole::Rotation);
    let script = |t: f64| {
        let mut i = live(
            t,
            if t < 2.0 {
                DriveState::Human
            } else {
                DriveState::Fsd
            },
        );
        i.motion = Some(RobotMotion {
            heading: -std::f32::consts::FRAC_PI_2,
            omega: 2.0,
            ..Default::default()
        });
        i
    };
    let f = last(&run(&mut e, 60.0, 0.0, 6.0, script));
    let top = brightest_two(&f);
    assert!(
        top.contains(&14) || top.contains(&15),
        "facing the driver's right: {top:?}"
    );
}

#[test]
fn button_presses_flash_their_own_led_and_decay() {
    let mut e = StickLedEngine::new(StickRole::Driving);
    let t = settled_in(&mut e, DriveState::Human);
    let press = |t0: f64| {
        move |t: f64| {
            let mut i = live(t, DriveState::Human);
            if (t0..t0 + 0.1).contains(&t) {
                i.controls.buttons = 1 << 5;
            }
            i
        }
    };
    let frames = run(&mut e, 60.0, t, t + 1.0, press(t));
    let pressed = frames[0].1;
    assert!(whiteness(pressed[21]) > 0.8, "B6 lights LED 21");
    assert!(is(pressed[20], tuning::GREEN) && is(pressed[22], tuning::GREEN));
    let mid = frames[9].1[21];
    assert!(whiteness(mid) > 0.1 && whiteness(mid) < whiteness(pressed[21]));
    assert!(is(last(&frames)[21], tuning::GREEN), "decays back");
}

#[test]
fn trigger_lights_the_grip_strip() {
    let mut e = StickLedEngine::new(StickRole::Rotation);
    let t = settled_in(&mut e, DriveState::Human);
    let mut i = live(t, DriveState::Human);
    i.controls.buttons = 1 << 17;
    let f = e.tick(&i);
    assert!(whiteness(f[2]) > 0.8 && whiteness(f[1]) > 0.8);
    assert!(RING.iter().all(|&r| is(f[r], tuning::GREEN)));
}

#[test]
fn engaging_fsd_grows_white_then_blue() {
    let mut e = StickLedEngine::new(StickRole::Driving);
    let t = settled_in(&mut e, DriveState::Human);
    let frames = run(&mut e, 60.0, t, t + 3.0, |t| live(t, DriveState::Fsd));
    for i in [12, 9, 4] {
        let white = frames
            .iter()
            .position(|(_, f)| whiteness(f[i]) > 0.8)
            .unwrap();
        let blue = frames
            .iter()
            .position(|(_, f)| f[i].b > 0.6 && f[i].r < 0.05)
            .unwrap();
        assert!(white < blue, "LED {i}");
    }
    let ring_first = frames
        .iter()
        .position(|(_, f)| whiteness(f[12]) > 0.8)
        .unwrap();
    let grip_first = frames
        .iter()
        .position(|(_, f)| whiteness(f[4]) > 0.8)
        .unwrap();
    assert!(ring_first < grip_first, "grows from the base");
}

#[test]
fn leaving_fsd_fades_through_black_to_green() {
    let mut e = StickLedEngine::new(StickRole::Driving);
    let t = settled_in(&mut e, DriveState::Fsd);
    let frames = run(&mut e, 60.0, t, t + 2.0, |t| live(t, DriveState::Human));
    let dark_at = t + tuning::LEAVE_AI_OUT_S + tuning::LEAVE_AI_DARK_S / 2.0;
    let dark = frames.iter().find(|(ft, _)| *ft >= dark_at).unwrap().1;
    assert!(all_dark(&dark));
    assert!(filled_with(&last(&frames), tuning::GREEN));
}

#[test]
fn disabling_fades_to_black() {
    let mut e = StickLedEngine::new(StickRole::Driving);
    let t = settled_in(&mut e, DriveState::Human);
    let frames = run(&mut e, 60.0, t, t + 1.5, |t| live(t, DriveState::Parked));
    let mid = frames[(tuning::DISABLE_FADE_S * 30.0) as usize].1;
    assert!(
        mid[12].g > 0.02 && mid[12].g < 0.7,
        "eased, not cut: {:?}",
        mid[12]
    );
    assert!(all_dark(&last(&frames)));
}

#[test]
fn state_palette() {
    let settled = |drive: DriveState, at: f64| {
        let mut e = StickLedEngine::new(StickRole::Driving);
        last(&run(&mut e, 60.0, 0.0, at, |t| live(t, drive)))
    };
    let hold = settled(DriveState::Hold, 4.0);
    assert!(
        hold[12].b > hold[12].r && hold[12].r > hold[12].g && hold[12].b < 0.4,
        "dim purple"
    );
    let test = settled(DriveState::Test, 4.0);
    assert!(test[12].b > test[12].g && test[12].b < 0.4);
    let fault: Vec<f32> = (0..12)
        .map(|n| settled(DriveState::Fault, 4.0 + n as f64 * 0.1)[12].r)
        .collect();
    let (lo, hi) = fault
        .iter()
        .fold((1.0f32, 0.0f32), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    assert!(hi > 0.8 && lo < 0.2, "amber pulses: {fault:?}");
    let auto = settled(DriveState::Auto, 4.0);
    assert!(auto[12].b > 0.6 && auto[12].r < 0.05);
}

#[test]
fn a_short_pause_in_robot_data_keeps_the_look() {
    let mut e = StickLedEngine::new(StickRole::Driving);
    let t = settled_in(&mut e, DriveState::Human);
    let stale = |t: f64| input(t, Link::Stale, Some(DriveState::Human));
    run(&mut e, 60.0, t, t + tuning::STALE_GRACE_S - 0.1, stale);
    assert_eq!(e.phase(), StickPhase::Showing);
    run(
        &mut e,
        60.0,
        t + tuning::STALE_GRACE_S - 0.1,
        t + tuning::STALE_GRACE_S + 0.1,
        stale,
    );
    assert_eq!(e.phase(), StickPhase::Waiting);
}

fn story(t: f64) -> StickInput {
    let at = |a: f64, b: f64| (a..b).contains(&t);
    let drive = match t {
        t if t < 5.0 => DriveState::Parked,
        t if t < 8.0 => DriveState::Human,
        t if t < 11.0 => DriveState::Fsd,
        t if t < 12.5 => DriveState::Human,
        t if t < 13.5 => DriveState::Fault,
        t if t < 14.5 => DriveState::Estop,
        t if t < 18.0 => DriveState::Human,
        _ => DriveState::Parked,
    };
    let link = if t < 2.0 || at(15.0, 16.0) {
        Link::NoLink
    } else {
        Link::Live
    };
    let mut i = input(t, link, Some(drive));
    i.controls.axes[0] = (t as f32 * 1.7).sin();
    i.controls.axes[1] = (t as f32 * 1.1).cos();
    i.controls.axes[2] = (t as f32 * 0.7).sin();
    if at(6.0, 6.2) || at(7.0, 7.5) {
        i.controls.buttons = 1 | 1 << 17;
    }
    let step = (t * 2.0).floor() as f32;
    i.motion = Some(RobotMotion {
        vx: 3.0 * step.cos(),
        vy: 3.0 * step.sin(),
        heading: step * 0.4,
        omega: if step as i32 % 2 == 0 { 2.0 } else { -1.5 },
    });
    i
}

#[test]
fn the_same_at_30_60_and_120_hz() {
    for role in [StickRole::Driving, StickRole::Rotation] {
        let frames = |hz: f64| run(&mut StickLedEngine::new(role), hz, 0.0, 20.0, story);
        let slow = frames(30.0);
        for hz in [60.0, 120.0] {
            let fast = frames(hz);
            let step = (hz / 30.0) as usize;
            let mut worst = 0.0f32;
            for (n, (t, f)) in slow.iter().enumerate() {
                let (ft, g) = &fast[n * step];
                assert_eq!(t, ft);
                for (a, b) in f.iter().zip(g) {
                    worst = worst.max(a.distance(*b));
                }
            }
            assert!(worst < 2e-3, "{role:?} at {hz} Hz differs by {worst}");
        }
    }
}

#[test]
fn hidden_leds_never_light() {
    for role in [StickRole::Driving, StickRole::Rotation] {
        for (_, f) in run(&mut StickLedEngine::new(role), 60.0, 0.0, 20.0, story) {
            assert_eq!(f[5], Rgb::BLACK);
            assert_eq!(f[6], Rgb::BLACK);
            assert!(
                f.iter()
                    .all(|c| (0.0..=1.0).contains(&c.r) && (0.0..=1.0).contains(&c.g))
            );
        }
    }
}

#[test]
fn driver_relative_matches_the_hud_driver_view() {
    let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 1e-5 && (a[1] - b[1]).abs() < 1e-5;
    assert!(near(driver_relative(1.0, 0.0, Some(false)), [0.0, 1.0]));
    assert!(near(driver_relative(0.0, 1.0, Some(false)), [-1.0, 0.0]));
    assert!(near(driver_relative(1.0, 0.0, Some(true)), [0.0, -1.0]));
    assert!(near(driver_relative(0.0, 1.0, Some(true)), [1.0, 0.0]));
    assert!(near(driver_relative(1.0, 0.0, None), [0.0, 1.0]));
}
