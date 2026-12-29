use super::geometry::{
    GRIP_LOOP, LEFT_BUTTONS, RIGHT_BUTTONS, RING, TWIST_LEFT, TWIST_RIGHT, distance_from_base_mm,
    x_mm,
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
    f.iter().all(|&c| is(c, hex))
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
    for i in GRIP_LOOP.iter().chain(&LEFT_BUTTONS).chain(&RIGHT_BUTTONS) {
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
fn connecting_grows_white_then_green_then_rests_dark() {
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
    let level = |t: f64| RING.iter().map(|&i| whiteness(at(t)[i])).sum::<f32>();
    assert!(
        level(3.0 + tuning::BOOT_WHITE_DELAY_S - 0.02) > 2.0 * level(2.98),
        "the spinner brightens"
    );
    for i in 0..LED_COUNT {
        let white = frames
            .iter()
            .position(|(t, f)| *t >= 3.0 && whiteness(f[i]) > 0.5);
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
    assert!(GRIP_LOOP.iter().all(|&i| first[i] == Rgb::BLACK));
    let frames = run(&mut e, 60.0, 1.0 / 60.0, 4.0, |t| {
        live(t, DriveState::Human)
    });
    for i in 0..LED_COUNT {
        assert!(
            frames.iter().any(|(_, f)| whiteness(f[i]) > 0.5),
            "LED {i} goes white"
        );
    }
    assert!(
        filled_with(&last(&frames), tuning::GREEN),
        "ends in the current state, HUMAN"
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
        GRIP_LOOP.iter().all(|&i| lost[i] == Rgb::BLACK),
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

    for from in [
        DriveState::Hold,
        DriveState::Test,
        DriveState::Auto,
        DriveState::Fault,
    ] {
        for into in [0.1, 2.37] {
            let mut e = StickLedEngine::new(StickRole::Rotation);
            let t = settled_in(&mut e, DriveState::Human);
            run(&mut e, 60.0, t, t + into, |t| live(t, from));
            assert!(
                red(&e.tick(&live(t + into, DriveState::Estop))),
                "from {from:?}, {into} s in"
            );
        }
    }
}

fn spread_of(f: &StickLeds, level: impl Fn(Rgb) -> f32) -> f32 {
    let (lo, hi) = (0..LED_COUNT)
        .map(|i| level(f[i]))
        .fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
    hi - lo
}

fn settled_then(drive: DriveState, from: f64, to: f64) -> Vec<(f64, StickLeds)> {
    let mut e = StickLedEngine::new(StickRole::Driving);
    let t = settled_in(&mut e, DriveState::Human);
    run(&mut e, 60.0, t, t + to, |t| live(t, drive))
        .into_iter()
        .filter(|(ft, _)| *ft >= t + from)
        .map(|(ft, f)| (ft - t, f))
        .collect()
}

#[test]
fn estop_stays_red_and_spatial_after_the_entry() {
    for (t, f) in settled_then(DriveState::Estop, 0.9, 6.0) {
        for (i, &c) in f.iter().enumerate() {
            assert!(
                c.r > 0.25 && c.r >= c.g && c.r >= c.b && c.r - c.g.max(c.b) > 0.2,
                "LED {i} red at {t:.2}: {c:?}"
            );
        }
        let spread = spread_of(&f, |c| c.r);
        assert!(spread > 0.1, "not one flat colour at {t:.2}: {spread}");
    }
}

#[test]
fn estop_shockwave_runs_out_from_the_base() {
    let frames = settled_then(DriveState::Estop, 0.0, 1.0);
    let mut hottest: Vec<(f32, f64)> = (0..LED_COUNT)
        .map(|i| {
            let (t, _) = frames
                .iter()
                .max_by(|a, b| whiteness(a.1[i]).total_cmp(&whiteness(b.1[i])))
                .unwrap();
            assert!(
                frames.iter().any(|(_, f)| whiteness(f[i]) > 0.3),
                "LED {i} flashes white-hot"
            );
            (distance_from_base_mm(i), *t)
        })
        .collect();
    hottest.sort_by(|a, b| a.0.total_cmp(&b.0));
    for pair in hottest.windows(2) {
        assert!(pair[0].1 <= pair[1].1 + 1e-9, "{pair:?}");
    }
}

#[test]
fn estop_heartbeat_collapses_inward() {
    let beat = tuning::ESTOP_BEAT_START_S + 2.0 * tuning::ESTOP_BEAT_PERIOD_S;
    let frames = settled_then(DriveState::Estop, beat, beat + tuning::ESTOP_BEAT_PERIOD_S);
    let lit = |i: usize| frames.iter().find(|(_, f)| f[i].r > 0.95).unwrap().0;
    assert!(lit(4) < lit(10) && lit(10) < lit(12), "grip, buttons, ring");
    assert!(
        lit(6) <= lit(4) && lit(5) <= lit(3),
        "the top of the loop beats first"
    );
}

#[test]
fn estop_lights_the_whole_stick_harder_than_fault() {
    let levels = |drive: DriveState| {
        let frames = settled_then(drive, 1.0, 5.0);
        let all: Vec<f32> = frames
            .iter()
            .flat_map(|(_, f)| {
                (0..LED_COUNT)
                    .map(|i| f[i].max_channel())
                    .collect::<Vec<_>>()
            })
            .collect();
        let min = all.iter().copied().fold(f32::MAX, f32::min);
        (min, all.iter().sum::<f32>() / all.len() as f32)
    };
    let ((estop_min, estop_mean), (fault_min, fault_mean)) =
        (levels(DriveState::Estop), levels(DriveState::Fault));
    assert!(
        estop_min > 2.0 * fault_min,
        "dimmest LED: {estop_min} vs {fault_min}"
    );
    assert!(
        estop_mean > fault_mean,
        "average: {estop_mean} vs {fault_mean}"
    );
}

#[test]
fn fault_is_amber_and_never_flat() {
    for (t, f) in settled_then(DriveState::Fault, 0.4, 5.0) {
        for (i, &c) in f.iter().enumerate() {
            assert!(
                c.r > 0.05 && c.g > 0.2 * c.r && c.g < 0.6 * c.r && c.b < 0.01,
                "LED {i} amber at {t:.2}: {c:?}"
            );
        }
        let spread = spread_of(&f, |c| c.r);
        assert!(spread > 0.3, "not one flat colour at {t:.2}: {spread}");
    }
}

fn brightest_ring_slot(f: &StickLeds) -> usize {
    (0..RING.len())
        .max_by(|&a, &b| {
            f[RING[a]]
                .max_channel()
                .total_cmp(&f[RING[b]].max_channel())
        })
        .unwrap()
}

/// Two evenly spaced heads moving clockwise: the brightest slot only ever steps forward, modulo
/// the half ring between the heads.
fn assert_two_heads_turn_clockwise(frames: &[(f64, StickLeds)], min_steps: usize) {
    let half = RING.len() / 2;
    let mut prev = brightest_ring_slot(&frames[0].1) % half;
    let mut steps = 0;
    for (t, f) in frames {
        let now = brightest_ring_slot(f) % half;
        if now != prev {
            assert_eq!(now, (prev + 1) % half, "steps clockwise at {t:.2}");
            steps += 1;
            prev = now;
        }
    }
    assert!(steps >= min_steps, "{steps} steps");
}

#[test]
fn fault_beacon_turns_clockwise() {
    let frames = settled_then(DriveState::Fault, 0.4, 3.0);
    assert_two_heads_turn_clockwise(&frames, 12);
}

#[test]
fn fault_buttons_wig_wag_with_the_grip_chase() {
    let frames = settled_then(DriveState::Fault, 0.4, 3.0);
    let sum = |f: &StickLeds, leds: &[usize]| leds.iter().map(|&i| f[i].r).sum::<f32>();
    let side = |f: &StickLeds, right: bool| {
        GRIP_LOOP
            .iter()
            .filter(|&&i| (x_mm(i) > 5.0) == right)
            .map(|&i| f[i].r)
            .sum::<f32>()
    };
    let (mut left_lit, mut right_lit) = (0, 0);
    for (t, f) in &frames {
        let (l, r) = (sum(f, &LEFT_BUTTONS) / 4.0, sum(f, &RIGHT_BUTTONS) / 4.0);
        let (grip_left, grip_right) = (side(f, false), side(f, true));
        if l > 0.9 {
            left_lit += 1;
            assert!(r < 0.3, "one side at a time at {t:.2}: {l} {r}");
            assert!(grip_left > grip_right, "the chase is on the left at {t:.2}");
        }
        if r > 0.9 {
            right_lit += 1;
            assert!(l < 0.3, "one side at a time at {t:.2}: {l} {r}");
            assert!(
                grip_right > grip_left,
                "the chase is on the right at {t:.2}"
            );
        }
    }
    assert!(left_lit > 10 && right_lit > 10);
}

#[test]
fn hold_dots_orbit_the_ring_clockwise() {
    let frames = settled_then(DriveState::Hold, 1.0, 7.0);
    assert_two_heads_turn_clockwise(&frames, 12);
    for (t, f) in &frames {
        let spread = spread_of(f, |c| c.b);
        assert!(spread > 0.3, "dots over a glow at {t:.2}: {spread}");
        assert!(
            (0..LED_COUNT).all(|i| f[i].b > f[i].r && f[i].r > f[i].g),
            "purple at {t:.2}"
        );
    }
}

/// Each grip LED peaks once a lap, in `GRIP_LOOP` order from wherever the lap starts, and the dot
/// is as bright on every LED, 5 and 6 included.
fn assert_laps_the_grip_loop(frames: &[(f64, StickLeds)], level: fn(Rgb) -> f32) {
    let peak = |i: usize| {
        frames
            .iter()
            .max_by(|a, b| level(a.1[i]).total_cmp(&level(b.1[i])))
            .unwrap()
    };
    let order: Vec<f64> = GRIP_LOOP.iter().map(|&i| peak(i).0).collect();
    let first = order
        .iter()
        .enumerate()
        .min_by(|a, b| a.1.total_cmp(b.1))
        .unwrap()
        .0;
    let n = GRIP_LOOP.len();
    for step in 1..n {
        let (a, b) = (order[(first + step - 1) % n], order[(first + step) % n]);
        assert!(a < b, "{GRIP_LOOP:?} peaks at {order:?}");
    }
    let peaks: Vec<f32> = GRIP_LOOP.iter().map(|&i| level(peak(i).1[i])).collect();
    let (lo, hi) = peaks
        .iter()
        .fold((f32::MAX, 0.0f32), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    assert!(lo > 0.85 * hi, "an even lap: {peaks:?}");
}

#[test]
fn hold_dot_laps_the_whole_grip_loop() {
    let frames = settled_then(DriveState::Hold, 1.0, 1.0 + tuning::HOLD_ORBIT_PERIOD_S);
    assert_laps_the_grip_loop(&frames, |c| c.b);
}

#[test]
fn fault_chase_laps_the_whole_grip_loop() {
    let frames = settled_then(DriveState::Fault, 1.0, 1.0 + tuning::FAULT_CHASE_PERIOD_S);
    assert_laps_the_grip_loop(&frames, |c| c.r);
}

#[test]
fn test_scanner_sweeps_across_by_x() {
    let p = tuning::TEST_SCAN_PERIOD_S;
    let frames = settled_then(DriveState::Test, p, 1.5 * p);
    let peak = |i: usize| {
        frames
            .iter()
            .max_by(|a, b| a.1[i].b.total_cmp(&b.1[i].b))
            .unwrap()
            .0
    };
    let rightward = [11, 18, 4, 2, 17, 16, 1, 7, 14, 20];
    let rising = |leds: &[usize]| leds.windows(2).all(|w| x_mm(w[0]) <= x_mm(w[1]));
    assert!(rising(&rightward));
    let times: Vec<f64> = rightward.iter().map(|&i| peak(i)).collect();
    assert!(
        times.windows(2).all(|w| w[0] <= w[1]),
        "peaks in x order: {times:?}"
    );
    assert!(
        times[rightward.len() - 1] - times[0] > 0.4 * p,
        "a sweep, not a flash"
    );
}

#[test]
fn test_shows_the_stick_at_70_percent() {
    let mut e = StickLedEngine::new(StickRole::Driving);
    let t = settled_in(&mut e, DriveState::Test);
    let rest = e.tick(&live(t, DriveState::Test));
    let mut pushed = live(t, DriveState::Test);
    pushed.controls.axes[0] = 1.0;
    let f = e.tick(&pushed);
    for i in [14, 15] {
        assert!(
            whiteness(f[i]) > whiteness(rest[i]) + 0.15,
            "push right lights the right side"
        );
    }
    for i in [18, 19] {
        assert_eq!(f[i], rest[i], "and leaves the left side");
    }
    let mut human = StickLedEngine::new(StickRole::Driving);
    let t = settled_in(&mut human, DriveState::Human);
    let mut pushed = live(t, DriveState::Human);
    pushed.controls.axes[0] = 1.0;
    assert!(whiteness(human.tick(&pushed)[15]) > whiteness(f[15]));
}

#[test]
fn auto_streams_where_fsd_swells() {
    let measure = |drive: DriveState| {
        let frames = settled_then(drive, 2.0, 6.0);
        for (t, f) in &frames {
            assert!(
                (0..LED_COUNT).all(|i| f[i].b > 0.25 && f[i].b > 1.5 * f[i].g && f[i].r < 0.1),
                "{drive:?} blue at {t:.2}"
            );
        }
        let spread = frames
            .iter()
            .map(|(_, f)| spread_of(f, |c| c.b))
            .fold(0.0, f32::max);
        let tint = frames
            .iter()
            .flat_map(|(_, f)| (0..LED_COUNT).map(|i| f[i].g / f[i].b))
            .fold(0.0, f32::max);
        (spread, tint)
    };
    let (auto_spread, auto_tint) = measure(DriveState::Auto);
    let (fsd_spread, fsd_tint) = measure(DriveState::Fsd);
    assert!(
        auto_spread > 1.5 * fsd_spread,
        "{auto_spread} vs {fsd_spread}"
    );
    assert!(
        auto_tint > fsd_tint + 0.1,
        "AUTO crests lean cyan: {auto_tint} vs {fsd_tint}"
    );
}

#[test]
fn transitions_move_across_the_stick() {
    let became = |frames: &[(f64, StickLeds)], i: usize, test: fn(Rgb) -> bool| {
        frames
            .iter()
            .find(|(_, f)| test(f[i]))
            .unwrap_or_else(|| panic!("LED {i} never changes"))
            .0
    };
    type Looks = fn(Rgb) -> bool;
    let amber: Looks = |c| c.r > 2.0 * c.g && c.r > 0.05;
    let green: Looks = |c| c.g > 2.0 * c.r && c.g > 0.05;
    let purple: Looks = |c| c.b > 2.0 * c.g && c.b > 0.05;
    let dark: Looks = |c| c.max_channel() < 0.01;
    let cases = [
        (DriveState::Human, DriveState::Fault, amber, 16, 5),
        (DriveState::Human, DriveState::Hold, purple, 16, 5),
        (DriveState::Human, DriveState::Test, purple, 11, 8),
        (DriveState::Fault, DriveState::Human, green, 16, 5),
        (DriveState::Estop, DriveState::Human, green, 16, 5),
        (DriveState::Hold, DriveState::Parked, dark, 5, 16),
    ];
    for (from, to, test, first, last) in cases {
        let mut e = StickLedEngine::new(StickRole::Driving);
        let t = settled_in(&mut e, from);
        let frames = run(&mut e, 120.0, t, t + 1.5, |t| live(t, to));
        let (a, b) = (became(&frames, first, test), became(&frames, last, test));
        assert!(
            a + 0.05 < b,
            "{from:?} to {to:?}: LED {first} at {a}, LED {last} at {b}"
        );
    }
}

#[test]
fn a_flapping_state_keeps_animating() {
    let mut e = StickLedEngine::new(StickRole::Driving);
    let t = settled_in(&mut e, DriveState::Human);
    let flap = |t: f64| {
        let n = (t * 20.0) as i64;
        live(
            t,
            [DriveState::Fault, DriveState::Hold, DriveState::Test][(n % 3) as usize],
        )
    };
    let frames = run(&mut e, 60.0, t, t + 3.0, flap);
    assert!(
        frames
            .iter()
            .all(|(_, f)| f.iter().all(|c| c.max_channel() <= 1.0))
    );
    run(&mut e, 60.0, t + 3.0, t + 5.0, |t| {
        live(t, DriveState::Hold)
    });
    let f = e.tick(&live(t + 5.0, DriveState::Hold));
    assert!((0..LED_COUNT).all(|i| f[i].b > f[i].g), "settles into HOLD");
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

fn greenish(c: Rgb) -> bool {
    c.g > 0.1 && c.g > 2.0 * c.r && c.g > 2.0 * c.b
}

fn pushed(now_s: f64, drive: DriveState, push: [f32; 2]) -> StickInput {
    let mut i = live(now_s, drive);
    i.controls.axes[0] = push[0];
    i.controls.axes[1] = -push[1];
    i
}

#[test]
fn a_takeover_starts_at_the_driver_wherever_the_stick_is_pushed() {
    for from in [DriveState::Fsd, DriveState::Auto] {
        let mut changes = [[0.0, 0.0], [0.0, 1.0], [1.0, 0.0], [-1.0, 0.0]].map(|push| {
            let mut e = StickLedEngine::new(StickRole::Driving);
            let t = settled_in(&mut e, from);
            (0..40)
                .map(|n| {
                    e.tick(&pushed(t + f64::from(n) / 60.0, DriveState::Human, push));
                    e.still()
                })
                .collect::<Vec<_>>()
        });
        assert!(whiteness(changes[0][0][16]) > 0.8 && whiteness(changes[0][0][17]) > 0.8);
        let first = changes[0].clone();
        assert!(changes.iter_mut().all(|c| *c == first), "{from:?}");
    }
}

#[test]
fn leaving_fsd_fades_through_black_to_green() {
    for from in [DriveState::Fsd, DriveState::Auto] {
        let mut e = StickLedEngine::new(StickRole::Driving);
        let t = settled_in(&mut e, from);
        let change = t;
        let frames = run(&mut e, 60.0, t, t + 1.0, |t| {
            pushed(
                t,
                DriveState::Human,
                if t == change { [0.0, 1.0] } else { [0.0; 2] },
            )
        });
        for i in GRIP_LOOP {
            let dark = frames
                .iter()
                .position(|(_, f)| f[i].max_channel() < 0.01)
                .unwrap_or_else(|| panic!("{from:?}: LED {i} never goes dark"));
            let green = frames.iter().position(|(_, f)| greenish(f[i])).unwrap();
            assert!(
                dark < green,
                "{from:?}: LED {i} dark at {dark}, green at {green}"
            );
        }
        let at = |age: f64| frames.iter().find(|(ft, _)| *ft >= t + age).unwrap().1;
        assert!(!filled_with(&at(tuning::CIRCLE_S - 0.1), tuning::GREEN));
        assert!(filled_with(&at(tuning::CIRCLE_S), tuning::GREEN));
    }
}

#[test]
fn enabling_into_human_grows_green_from_in_front_of_the_driver() {
    for from in [DriveState::Parked, DriveState::Hold, DriveState::Test] {
        let mut e = StickLedEngine::new(StickRole::Rotation);
        let t = settled_in(&mut e, from);
        let frames = run(&mut e, 120.0, t, t + 1.0, |t| live(t, DriveState::Human));
        let first = frames[0].1;
        assert!(whiteness(first[16]) > 0.8, "{from:?}");
        let lit = |i: usize| {
            frames
                .iter()
                .find(|(_, f)| is(f[i], tuning::GREEN))
                .unwrap_or_else(|| panic!("{from:?}: LED {i} never turns green"))
                .0
        };
        let (front, back) = (lit(16), lit(12));
        let grip = GRIP_LOOP.iter().map(|&i| lit(i)).fold(0.0, f64::max);
        assert!(
            front < back && back < grip,
            "{from:?}: {front} {back} {grip}"
        );
        assert!(
            grip - t <= tuning::CIRCLE_S + 1.0 / 120.0,
            "{from:?}: {}",
            grip - t
        );
    }
}

#[test]
fn still_follows_the_change_without_highlights() {
    let script = |buttons: u32| {
        move |t: f64| {
            let mut i = live(
                t,
                if t < 4.0 {
                    DriveState::Fsd
                } else {
                    DriveState::Human
                },
            );
            i.controls.buttons = buttons;
            i
        }
    };
    let (mut quiet, mut pressing) = (
        StickLedEngine::new(StickRole::Driving),
        StickLedEngine::new(StickRole::Driving),
    );
    run(&mut quiet, 60.0, 0.0, 4.0, script(0));
    run(&mut pressing, 60.0, 0.0, 4.0, script(0xFFFF));
    let mut stills = Vec::new();
    for n in 0..60 {
        let t = 4.0 + f64::from(n) / 60.0;
        let calm = quiet.tick(&script(0)(t));
        let lit = pressing.tick(&script(0xFFFF)(t));
        assert_eq!(pressing.still(), quiet.still(), "{t}");
        let worst = (0..LED_COUNT)
            .map(|i| quiet.still()[i].distance(calm[i]))
            .fold(0.0, f32::max);
        assert!(worst < 1e-4, "{t}: {worst}");
        if n > 6 {
            assert_ne!(lit, calm, "highlights show in the animated frame");
        }
        let age = t - 4.0;
        if (age - tuning::CIRCLE_S).abs() > 1e-6 {
            assert_eq!(quiet.settling(), age < tuning::CIRCLE_S, "{t}");
        }
        stills.push(quiet.still());
    }
    assert!(stills.windows(2).filter(|w| w[0] != w[1]).count() > 20);
    assert!(filled_with(stills.last().unwrap(), tuning::GREEN));
}

/// The settled looks, the spinner and the link-lost drain, as levels sent at commit bca63b4a. Each
/// line: the state, the time since it began, then 72 levels.
const IDLE_LEVELS: &str = include_str!("idle_levels.txt");

#[test]
fn idle_and_loading_looks_are_unchanged() {
    let mut checked = 0;
    for line in IDLE_LEVELS.lines() {
        let words: Vec<&str> = line.split(' ').collect();
        let since: f64 = words[1].parse().unwrap();
        let mut e = StickLedEngine::new(StickRole::Driving);
        let f = match words[0] {
            "Loading" => {
                run(&mut e, 60.0, 0.0, 0.1, |t| input(t, Link::NoLink, None));
                e.tick(&input(since, Link::NoLink, None))
            }
            "LinkLost" => {
                let t = settled_in(&mut e, DriveState::Human);
                e.tick(&input(t, Link::NoLink, Some(DriveState::Human)));
                e.tick(&input(t + since, Link::NoLink, Some(DriveState::Human)))
            }
            name => {
                let drive = DriveState::ALL
                    .into_iter()
                    .find(|d| format!("{d:?}") == name)
                    .unwrap();
                let before = match drive {
                    DriveState::Test => DriveState::Human,
                    _ => DriveState::Test,
                };
                let t = settled_in(&mut e, before);
                e.tick(&live(t, drive));
                e.tick(&live(t + since, drive));
                e.tick(&live(t + since, drive))
            }
        };
        let got = f.map(device_rgb).concat();
        assert_eq!(words.len(), 2 + got.len());
        for (n, (got, want)) in got.iter().zip(&words[2..]).enumerate() {
            let want: u8 = want.parse().unwrap();
            assert!(
                got.abs_diff(want) <= 1,
                "{} at {since}: LED {} is {got}, was {want}",
                words[0],
                n / 3
            );
        }
        checked += 1;
    }
    assert!(checked > 30, "{checked}");
}

const FINE_HZ: f64 = 1000.0;

fn change(from: DriveState, to: DriveState) -> Vec<(f64, StickLeds)> {
    let mut e = StickLedEngine::new(StickRole::Driving);
    let t = settled_in(&mut e, from);
    run(&mut e, FINE_HZ, t, t + 0.6, |t| live(t, to))
        .into_iter()
        .map(|(ft, f)| (ft - t, f))
        .collect()
}

fn whitest_at(frames: &[(f64, StickLeds)], led: usize) -> f64 {
    let (at, f) = frames
        .iter()
        .max_by(|a, b| whiteness(a.1[led]).total_cmp(&whiteness(b.1[led])))
        .unwrap();
    assert!(whiteness(f[led]) > 0.9, "LED {led} flashes white");
    *at
}

#[test]
fn the_circle_grows_from_the_driver_up_both_sides_at_once() {
    let ways = [
        (DriveState::Parked, DriveState::Human),
        (DriveState::Auto, DriveState::Human),
        (DriveState::Human, DriveState::Fsd),
        (DriveState::Parked, DriveState::Auto),
    ];
    for (from, to) in ways {
        let frames = change(from, to);
        let at = |led: usize| whitest_at(&frames, led);
        for (a, b) in [
            (17, 16),
            (18, 15),
            (19, 14),
            (12, 13),
            (2, 1),
            (3, 0),
            (4, 7),
            (5, 6),
            (11, 23),
            (10, 22),
            (9, 21),
            (8, 20),
        ] {
            assert!((at(a) - at(b)).abs() < 1e-6, "{from:?} to {to:?}: {a}, {b}");
        }
        for path in [[16, 15, 14, 13], [1, 0, 7, 6], [23, 22, 21, 20]] {
            assert!(
                path.windows(2).all(|w| at(w[0]) < at(w[1])),
                "{from:?} to {to:?}: {path:?}"
            );
        }
        assert!(at(16) < 0.02, "the driver's side is first");
        assert!(
            at(1) < at(13) && at(13) < at(6),
            "the grip overlaps the ring"
        );
        let share = (at(23) - at(16)) / (at(6) - at(16));
        assert!((0.15..0.30).contains(&share), "keys start at {share}");
    }
}

#[test]
fn white_then_a_dark_gap_run_ahead_of_the_new_look() {
    let frames = change(DriveState::Auto, DriveState::Human);
    for led in 0..LED_COUNT {
        let white = whitest_at(&frames, led);
        let gap = frames
            .iter()
            .find(|(t, f)| *t > white && f[led] == Rgb::BLACK)
            .unwrap_or_else(|| panic!("LED {led} has no gap"))
            .0;
        let green = frames
            .iter()
            .find(|(t, f)| *t > gap && is(f[led], tuning::GREEN))
            .unwrap()
            .0;
        assert!(
            green - gap > 0.045,
            "LED {led}: gap at {gap}, green at {green}"
        );
    }
}

#[test]
fn changes_take_their_time_and_no_more() {
    for (from, to, lasts) in [
        (DriveState::Parked, DriveState::Human, tuning::CIRCLE_S),
        (DriveState::Human, DriveState::Fsd, tuning::CIRCLE_S),
        (DriveState::Human, DriveState::Parked, tuning::CIRCLE_S),
        (DriveState::Human, DriveState::Fault, tuning::CIRCLE_FAULT_S),
    ] {
        let mut e = StickLedEngine::new(StickRole::Driving);
        let t = settled_in(&mut e, from);
        for n in 0..600 {
            let age = f64::from(n) / FINE_HZ;
            e.tick(&live(t + age, to));
            if (age - lasts).abs() > 0.002 {
                assert_eq!(e.settling(), age < lasts, "{from:?} to {to:?} at {age}");
            }
        }
    }
}

#[test]
fn going_dark_is_growing_backwards() {
    let (up, down) = (
        change(DriveState::Parked, DriveState::Human),
        change(DriveState::Human, DriveState::Parked),
    );
    let n = (tuning::CIRCLE_S * FINE_HZ) as usize;
    for k in 1..n {
        for (a, b) in up[k].1.iter().zip(&down[n - k].1) {
            assert!(a.distance(*b) < 0.01, "{k}: {a:?} {b:?}");
        }
    }
    assert!(all_dark(&down[n + 1].1));
}

fn biggest_step(frames: &[(f64, StickLeds)]) -> f32 {
    frames
        .windows(2)
        .flat_map(|w| (0..LED_COUNT).map(|i| w[0].1[i].distance(w[1].1[i])))
        .fold(0.0, f32::max)
}

#[test]
fn a_change_undone_midway_turns_round_without_a_jump() {
    for (rest, to) in [
        (DriveState::Parked, DriveState::Human),
        (DriveState::Parked, DriveState::Auto),
        (DriveState::Human, DriveState::Parked),
        (DriveState::Fsd, DriveState::Parked),
    ] {
        let smooth_step = biggest_step(&change(rest, to)[1..400]);
        for turn in [0.05, 0.2, 0.4] {
            let mut e = StickLedEngine::new(StickRole::Driving);
            let t = settled_in(&mut e, rest);
            let frames = run(&mut e, FINE_HZ, t, t + 1.0, |now| {
                let out = (t + turn..t + turn + 0.03).contains(&now) || now >= t + turn + 0.06;
                live(now, if out { rest } else { to })
            });
            let at = (turn * FINE_HZ) as usize;
            let step = biggest_step(&frames[at - 2..at + 78]);
            assert!(step < 1.5 * smooth_step, "{rest:?} {to:?} {turn}: {step}");
            assert!(!e.settling());
        }
    }
}

#[test]
fn a_third_state_midway_starts_over_what_is_showing() {
    let mut e = StickLedEngine::new(StickRole::Driving);
    let t = settled_in(&mut e, DriveState::Parked);
    let before = last(&run(&mut e, FINE_HZ, t, t + 0.2, |t| {
        live(t, DriveState::Human)
    }));
    let after = e.tick(&live(t + 0.2, DriveState::Auto));
    for led in [12, 13, 4, 5, 6, 7, 8, 20] {
        assert!(before[led].distance(after[led]) < 0.05, "LED {led}");
    }
    let end = last(&run(&mut e, FINE_HZ, t + 0.201, t + 0.7, |t| {
        live(t, DriveState::Auto)
    }));
    assert!((0..LED_COUNT).all(|i| end[i].b > 0.25 && end[i].r < 0.1));
}

#[test]
fn going_dark_never_flashes_leds_that_are_already_dark() {
    let mut e = StickLedEngine::new(StickRole::Driving);
    let t = settled_in(&mut e, DriveState::Parked);
    let frames = run(&mut e, FINE_HZ, t, t + 1.0, |now| match now - t {
        a if a < 0.08 => live(now, DriveState::Human),
        a if a < 0.12 => live(now, DriveState::Auto),
        _ => live(now, DriveState::Parked),
    });
    let top = frames[120..220]
        .iter()
        .flat_map(|(_, f)| [whiteness(f[5]), whiteness(f[6])])
        .fold(0.0, f32::max);
    assert!(top < 0.01, "{top}");
    assert!(all_dark(&last(&frames)));
}

#[test]
fn reconnecting_into_human_stays_green_once_the_circle_is_full() {
    let mut e = StickLedEngine::new(StickRole::Driving);
    let frames = run(&mut e, 120.0, 0.0, 3.0, |t| live(t, DriveState::Human));
    assert!(
        frames
            .iter()
            .filter(|(t, _)| *t > tuning::CIRCLE_S)
            .all(|(_, f)| filled_with(f, tuning::GREEN))
    );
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

const STORY_S: f64 = 34.0;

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
        t if t < 19.5 => DriveState::Parked,
        t if t < 21.5 => DriveState::Hold,
        t if t < 23.3 => DriveState::Test,
        t if t < 25.0 => DriveState::Auto,
        t if t < 26.6 => DriveState::Fsd,
        t if t < 28.7 => DriveState::Fault,
        t if t < 30.9 => DriveState::Estop,
        t if t < 31.2 => DriveState::Hold,
        t if t < 31.5 => DriveState::Test,
        _ => DriveState::Auto,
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
        let frames = |hz: f64| run(&mut StickLedEngine::new(role), hz, 0.0, STORY_S, story);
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
fn colours_stay_in_range() {
    for role in [StickRole::Driving, StickRole::Rotation] {
        for (_, f) in run(&mut StickLedEngine::new(role), 60.0, 0.0, STORY_S, story) {
            assert!(
                f.iter()
                    .all(|c| [c.r, c.g, c.b].iter().all(|v| (0.0..=1.0).contains(v)))
            );
        }
    }
}

#[test]
fn leds_5_and_6_light_with_their_loop_neighbours_once_settled() {
    for role in [StickRole::Driving, StickRole::Rotation] {
        let mut e = StickLedEngine::new(role);
        for n in 0..(STORY_S * 60.0) as i32 {
            let t = f64::from(n) / 60.0;
            let f = e.tick(&story(t));
            if e.settling() {
                continue;
            }
            let level = |i: usize| f[i].max_channel();
            let neighbours = level(4).min(level(7));
            let top = level(5).min(level(6));
            if neighbours > 0.05 {
                assert!(top > 0.005, "{role:?} at {t:.2}: {:?} {:?}", f[5], f[6]);
            }
            if level(4).max(level(7)) < 0.002 {
                assert!(
                    level(5).max(level(6)) < 0.01,
                    "{role:?} at {t:.2}: dark with the grip"
                );
            }
        }
    }
}

#[test]
fn twisting_lights_the_top_of_the_loop_on_that_side() {
    let mut e = StickLedEngine::new(StickRole::Rotation);
    let t = settled_in(&mut e, DriveState::Human);
    for (twist, near, far) in [(1.0, 6, 5), (-1.0, 5, 6)] {
        let mut i = live(t, DriveState::Human);
        i.controls.axes[2] = twist;
        let f = e.tick(&i);
        assert!(
            whiteness(f[near]) > 0.04 && whiteness(f[far]) < 1e-3,
            "twist {twist}: {:?} {:?}",
            f[near],
            f[far]
        );
    }
    for side in [TWIST_LEFT, TWIST_RIGHT] {
        let along: Vec<usize> = side
            .iter()
            .map(|&(i, _)| GRIP_LOOP.iter().position(|&g| g == i).unwrap())
            .collect();
        let ends = along
            .iter()
            .filter(|&&n| !along.contains(&((n + 1) % GRIP_LOOP.len())))
            .count();
        assert_eq!(ends, 1, "one unbroken arc of the loop: {along:?}");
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

#[test]
fn still_mode_ignores_the_stick_buttons_and_motion() {
    let mut e = StickLedEngine::new(StickRole::Driving);
    let t = settled_in(&mut e, DriveState::Human);
    let rest = e.still();
    assert!(filled_with(&rest, tuning::GREEN));
    let mut i = live(t, DriveState::Human);
    i.controls.axes = [1.0, -1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    i.controls.buttons = 0xFFFF_FFFF;
    i.motion = Some(RobotMotion {
        vx: 3.0,
        vy: 1.0,
        heading: 0.5,
        omega: 2.0,
    });
    let animated = e.tick(&i);
    assert_ne!(animated, rest, "the animated frame shows the input");
    assert_eq!(e.still(), rest);
}

#[test]
fn still_mode_holds_every_look_steady() {
    for drive in DriveState::ALL {
        for role in [StickRole::Driving, StickRole::Rotation] {
            let mut e = StickLedEngine::new(role);
            let t = settled_in(&mut e, drive);
            let first = e.still();
            for step in 1..40 {
                let mut i = live(t + f64::from(step) * 0.05, drive);
                i.motion = Some(RobotMotion {
                    vx: 2.0,
                    vy: 0.0,
                    heading: f32::from(step as u8) * 0.2,
                    omega: 1.5,
                });
                e.tick(&i);
                assert_eq!(e.still(), first, "{drive:?} {role:?} moved at step {step}");
            }
        }
    }
}

#[test]
fn still_mode_plays_each_change_then_holds_the_look() {
    let mut e = StickLedEngine::new(StickRole::Driving);
    let t = settled_in(&mut e, DriveState::Human);
    let mut stills = Vec::new();
    for n in 0..120 {
        let t = t + f64::from(n) / 60.0;
        e.tick(&live(t, DriveState::Fsd));
        stills.push((t, e.still()));
    }
    assert!(stills.windows(2).filter(|w| w[0].1 != w[1].1).count() > 20);
    assert!(!e.settling());
    let fsd = last(&stills);
    assert!(
        fsd.iter().all(|c| c.b > c.g && c.b > c.r && c.b > 0.5),
        "{fsd:?}"
    );
    e.tick(&live(t + 2.0, DriveState::Estop));
    assert!(
        e.still()
            .iter()
            .all(|c| c.r > 0.2 && c.g < 0.01 && c.b < 0.01),
        "ESTOP still cuts in"
    );
    assert!(!e.settling());
    run(&mut e, 60.0, t + 2.01, t + 4.0, |t| {
        live(t, DriveState::Parked)
    });
    assert!(all_dark(&e.still()));
}

#[test]
fn still_mode_shows_the_boot_and_the_spinner_while_waiting() {
    let mut e = StickLedEngine::new(StickRole::Driving);
    let frames = run(&mut e, 60.0, 0.0, 2.0, |t| input(t, Link::NoLink, None));
    let waiting = e.still();
    assert_eq!(waiting, last(&frames));
    assert_ne!(waiting, frames[frames.len() - 2].1, "the spinner moves");
    let boot = e.tick(&live(2.0, DriveState::Human));
    assert_eq!(e.phase(), StickPhase::Booting);
    assert!(e.settling());
    assert_eq!(e.still(), boot);
    assert_ne!(e.still(), waiting);
    run(&mut e, 60.0, 2.0 + 1.0 / 60.0, 5.0, |t| {
        live(t, DriveState::Human)
    });
    assert!(!e.settling());
    assert!(filled_with(&e.still(), tuning::GREEN));
}

#[test]
fn looks_send_their_colours_at_the_host_tools_levels() {
    let host = |hex: u32, scale: f32| {
        [16, 8, 0].map(|s| {
            let byte = (((hex >> s) & 0xff) as f32 * scale).round();
            (byte * 99.0 / 255.0).round() as u8
        })
    };
    let colours = [
        (tuning::green(), tuning::GREEN),
        (tuning::ai_blue(), tuning::AI_BLUE),
        (tuning::purple(), tuning::PURPLE),
        (tuning::amber(), tuning::AMBER),
        (tuning::red(), tuning::RED),
    ];
    for (colour, hex) in colours {
        assert_eq!(
            device_rgb(colour.at_level(1.0)),
            host(hex, 1.0),
            "{hex:06x}"
        );
    }
    assert_eq!(device_rgb(tuning::green()), [33, 89, 0]);
    assert_eq!(device_rgb(tuning::ai_blue()), [10, 45, 99]);
    assert_eq!(device_rgb(tuning::purple()), [56, 35, 99]);
    assert_eq!(device_rgb(tuning::amber()), [99, 62, 0]);
    assert_eq!(device_rgb(tuning::red()), [99, 0, 0]);
    let dim = device_rgb(tuning::purple().at_level(0.42));
    let want = host(tuning::PURPLE, 0.42);
    assert!(
        dim.iter()
            .zip(want)
            .all(|(&got, want)| got.abs_diff(want) <= 2),
        "purple at 0.42: {dim:?} vs {want:?}"
    );

    let mut e = StickLedEngine::new(StickRole::Driving);
    let t = settled_in(&mut e, DriveState::Human);
    let f = e.tick(&live(t, DriveState::Human));
    assert_eq!(f.map(device_rgb), [[33, 89, 0]; LED_COUNT]);
}
