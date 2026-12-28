//! Each new color of the button grows over the old one, from the tap that caused it or else from
//! the center.

use std::time::{Duration, Instant};

use dash_core::dash::DriveState::{self, Estop, Fsd, Human};
use gpui_kit::*;

use super::engage_tests::{CENTER, TAPPED};
use super::home::dither::{CELL, Grid};
use super::home_tests::{BUTTON, button, driving_live, touch};
use super::press_tests::{draws_in, view, wait};
use super::redraw_tests::Live;

const COLS: usize = 160;
const ROWS: usize = 26;
const ELSEWHERE: Point<f32> = Point { x: 480.0, y: 70.0 };

fn tap_at(live: &mut Live, on_button: Point<f32>) {
    touch(&mut live.rig, &[BUTTON + (on_button - TAPPED)]);
}

fn drive(live: &mut Live, state: DriveState) {
    live.rig.change(|d| d.put_drive(state));
}

fn blue(live: &mut Live) -> Vec<bool> {
    let rig = &mut live.rig;
    let grid = Grid::new(COLS * CELL as usize, ROWS * CELL as usize, 1.0);
    let button = view(rig);
    button.update(&mut rig.cx, |_, cx| cx.notify());
    rig.cx.run_until_parked();
    button.update(&mut rig.cx, |b, _| b.blue_blocks(&grid))
}

/// How far around a point of the button every block has this color, in blocks.
fn disc(blue: &[bool], on: bool, from: Point<f32>) -> f32 {
    let away = |i: usize| {
        let (x, y) = ((i % COLS) as f32 + 0.5, (i / COLS) as f32 + 0.5);
        (x - from.x / CELL).hypot(y - from.y / CELL)
    };
    blue.iter().enumerate().filter(|(_, b)| **b != on).map(|(i, _)| away(i)).fold(f32::INFINITY, f32::min)
}

/// Watches the color that just came in until it is all there is.
#[track_caller]
fn grows(live: &mut Live, on: bool, from: Point<f32>) {
    let began = Instant::now();
    let (mut before, mut grew) = (0.0, false);
    loop {
        let blocks = blue(live);
        let now = disc(&blocks, on, from);
        assert!(now >= before, "from {before} back to {now}");
        let old = blocks.iter().filter(|b| **b != on).count();
        grew |= now >= 12.0 && old >= 400;
        before = now;
        if old == 0 {
            break;
        }
        assert!(began.elapsed() < Duration::from_secs(3), "{old} blocks are left");
        wait(8);
    }
    assert!(grew, "it did not grow from {from:?}");
}

fn resting(state: DriveState) -> Live {
    let mut live = driving_live(state);
    wait(850);
    blue(&mut live);
    live
}

#[std::prelude::v1::test]
fn a_start_and_a_stop_by_tap_grow_from_their_taps() {
    let mut live = resting(Human);
    tap_at(&mut live, TAPPED);
    drive(&mut live, Fsd);
    grows(&mut live, true, TAPPED);
    tap_at(&mut live, ELSEWHERE);
    drive(&mut live, Human);
    grows(&mut live, false, ELSEWHERE);
}

#[std::prelude::v1::test]
fn a_change_nobody_tapped_for_grows_from_the_center() {
    for ended in [Human, Estop] {
        let mut live = resting(Human);
        drive(&mut live, Fsd);
        grows(&mut live, true, CENTER);
        drive(&mut live, ended);
        grows(&mut live, false, CENTER);
        tap_at(&mut live, TAPPED);
        drive(&mut live, Fsd);
        grows(&mut live, true, TAPPED);
        drive(&mut live, ended);
        grows(&mut live, false, CENTER);
    }
}

#[std::prelude::v1::test]
fn a_lost_link_grows_the_gray_from_the_center() {
    let mut live = resting(Human);
    tap_at(&mut live, CENTER);
    drive(&mut live, Fsd);
    grows(&mut live, true, CENTER);
    live.rig.change(|d| d.dash.set_connected(false));
    grows(&mut live, false, CENTER);
}

#[std::prelude::v1::test]
fn a_stop_during_a_start_grows_from_its_own_tap() {
    for at in [TAPPED, point(180.0, 60.0)] {
        let mut live = resting(Human);
        tap_at(&mut live, TAPPED);
        drive(&mut live, Fsd);
        wait(380);
        let before = blue(&mut live);
        assert!(before.contains(&true) && before.contains(&false));
        tap_at(&mut live, at);
        drive(&mut live, Human);
        grows(&mut live, false, at);
    }
}

#[std::prelude::v1::test]
fn a_takeover_during_a_start_grows_from_the_center() {
    let mut live = resting(Human);
    drive(&mut live, Fsd);
    wait(350);
    drive(&mut live, Human);
    grows(&mut live, false, CENTER);
}

#[std::prelude::v1::test]
fn a_start_during_a_stop_grows_from_its_own_origin() {
    for stopped_at in [CENTER, TAPPED] {
        let mut live = resting(Fsd);
        tap_at(&mut live, stopped_at);
        drive(&mut live, Human);
        wait(220);
        let before = blue(&mut live);
        assert!(before.contains(&true) && before.contains(&false));
        drive(&mut live, Fsd);
        grows(&mut live, true, CENTER);
    }
}

#[std::prelude::v1::test]
fn a_tap_during_a_stop_grows_the_blue_from_itself() {
    let mut live = resting(Fsd);
    tap_at(&mut live, TAPPED);
    drive(&mut live, Human);
    wait(320);
    tap_at(&mut live, point(140.0, 50.0));
    drive(&mut live, Fsd);
    assert_eq!(button(&mut live.rig).2, point(140.0, 50.0));
    grows(&mut live, true, point(140.0, 50.0));
}

#[std::prelude::v1::test]
fn quick_reversals_end_on_the_last_state_and_rest() {
    let mut live = resting(Human);
    for _ in 0..8 {
        for state in [Fsd, Human] {
            drive(&mut live, state);
            draws_in(&mut live.rig, 60);
        }
    }
    drive(&mut live, Fsd);
    draws_in(&mut live.rig, 1700);
    assert!(blue(&mut live).iter().all(|b| *b));
    assert_eq!(draws_in(&mut live.rig, 30), 0);
}
