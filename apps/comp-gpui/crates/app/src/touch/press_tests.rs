//! What a press of the Start Self Driving button shows, and what it says when it starts nothing.

use std::time::Duration;

use dash_core::dash::wire::{Ack, AckResult, CAP_FSD, DashMotion};
use dash_core::dash::{DriveState, Sample};
use dash_core::nt::runner::Command;
use gpui_kit::*;

use super::home::button::EngageButton;
use super::home_tests::{BUTTON, button, driving_live, finger, touch, touch_after};
use super::redraw_tests::{Live, Rig, at};
use super::{SettingsPage, TabId};
use crate::anim::held;
use crate::mock::{MockData, Scenario};

const START: &str = "Start Self Driving";
const NOT_CONNECTED: &str = "Not connected";
const DISABLED: &str = "Robot is disabled";

pub(super) fn view(rig: &mut Rig) -> Entity<EngageButton> {
    rig.touch.update(&mut rig.cx, |t, _, _| t.home.button().clone()).unwrap()
}

pub(super) fn says(rig: &mut Rig) -> String {
    draw(rig);
    view(rig).read_with(&rig.cx, |b, _| b.words.says().to_string())
}

/// How strongly the button shows a press.
pub(super) fn lit(rig: &mut Rig) -> f32 {
    draw(rig);
    view(rig).read_with(&rig.cx, |b, _| b.marks().iter().map(|m| m.lift).fold(0.0, f32::max))
}

fn draw(rig: &mut Rig) {
    view(rig).update(&mut rig.cx, |_, cx| cx.notify());
    rig.cx.run_until_parked();
}

pub(super) fn wait(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
    held::pass(ms);
}

fn sent(live: &Live) -> Vec<i64> {
    let nonce = |c| match c {
        Command::Send { value: dash_core::nt::NtValue::StringArray(v), .. } => v[1].parse().ok(),
        _ => None,
    };
    live.cmds.try_iter().filter_map(nonce).collect()
}

fn tap(live: &mut Live) -> i64 {
    touch(&mut live.rig, &[BUTTON]);
    let sent = sent(live);
    assert_eq!(sent.len(), 1);
    sent[0]
}

fn answer(live: &mut Live, nonce: i64, code: i64) {
    live.rig.change(|d| d.put(Sample::Ack(Ack { nonce, result: AckResult::from_wire(code) })));
    live.rig.ticks(3);
}

fn refused(state: DriveState, code: i64) -> (Live, String) {
    let mut live = driving_live(state);
    let nonce = tap(&mut live);
    assert_eq!(says(&mut live.rig), START, "nothing is known yet");
    answer(&mut live, nonce, code);
    let text = says(&mut live.rig);
    (live, text)
}

#[std::prelude::v1::test]
fn each_refusal_has_its_reason() {
    use DriveState::*;
    for (state, code, text) in [
        (Parked, 1, DISABLED),
        (Hold, 1, DISABLED),
        (Fault, 1, DISABLED),
        (Estop, 1, "Robot is e-stopped"),
        (Auto, 1, "Auto is running"),
        (Test, 1, "Robot is in test mode"),
        (Human, 1, "Robot is not ready"),
        (Human, 6, "No safe path right now"),
        (Human, 3, "Not supported on this robot"),
        (Human, 4, "Robot restarted, tap again"),
        (Human, 2, "Robot refused (code 2)"),
        (Human, 9, "Robot refused (code 9)"),
    ] {
        assert_eq!(refused(state, code).1, text, "{state:?} {code}");
    }
}

#[std::prelude::v1::test]
fn the_stick_is_named_only_after_a_takeover_or_while_someone_drives() {
    let mut live = driving_live(DriveState::Fsd);
    live.rig.change(|d| d.put_drive(DriveState::Human));
    let nonce = tap(&mut live);
    answer(&mut live, nonce, 1);
    assert_eq!(says(&mut live.rig), "Center the stick");

    let mut live = driving_live(DriveState::Human);
    live.rig.change(|d| d.put(Sample::Motion(DashMotion { vx: 0.8, ..at(2.0, 3.0) })));
    let nonce = tap(&mut live);
    answer(&mut live, nonce, 1);
    assert_eq!(says(&mut live.rig), "Center the stick");
}

#[std::prelude::v1::test]
fn a_reason_goes_by_itself_and_at_once_when_it_no_longer_holds() {
    let (mut live, text) = refused(DriveState::Parked, 1);
    assert_eq!(text, DISABLED);
    wait(1500);
    assert_eq!(says(&mut live.rig), DISABLED);
    wait(750);
    assert_eq!(says(&mut live.rig), START);

    let (mut live, _) = refused(DriveState::Parked, 1);
    live.rig.change(|d| d.put_drive(DriveState::Human));
    assert_eq!(says(&mut live.rig), START, "it is enabled now");
}

#[std::prelude::v1::test]
fn a_reason_blocks_no_tap() {
    let (mut live, _) = refused(DriveState::Parked, 1);
    let second = tap(&mut live);
    let third = tap(&mut live);
    assert_eq!(third, second + 1);
    answer(&mut live, second, 6);
    assert_eq!(says(&mut live.rig), "No safe path right now", "the newest answer shows");
    live.rig.change(|d| d.put_drive(DriveState::Fsd));
    assert_eq!(says(&mut live.rig), "Stop Self Driving");
    assert_eq!(button(&mut live.rig).2, point(100.0, 30.0));
}

#[std::prelude::v1::test]
fn a_tap_nobody_answers_says_so() {
    let mut live = driving_live(DriveState::Human);
    tap(&mut live);
    for _ in 0..3 {
        live.rig.change(|d| {
            d.clock.advance_s(0.6);
            d.put(Sample::Motion(at(2.0, 3.0)));
        });
        live.rig.ticks(3);
    }
    assert_eq!(says(&mut live.rig), "No answer from the robot");
}

#[std::prelude::v1::test]
fn a_tap_the_robot_took_without_starting_says_so() {
    let mut live = driving_live(DriveState::Human);
    let nonce = tap(&mut live);
    answer(&mut live, nonce, 0);
    assert_eq!(says(&mut live.rig), START);
    assert!(lit(&mut live.rig) > 0.0);
    wait(1550);
    live.rig.ticks(10);
    assert_eq!(says(&mut live.rig), "Robot did not start");
}

#[std::prelude::v1::test]
fn a_tap_that_is_not_sent_says_why() {
    let mut live = driving_live(DriveState::Human);
    touch_after(&mut live.rig, &[BUTTON], Duration::from_millis(600));
    assert_eq!((sent(&live).len(), says(&mut live.rig).as_str()), (0, "Too late, tap again"));

    let mut live = driving_live(DriveState::Human);
    live.rig.data.update(&mut live.rig.cx, |d, _| d.clock.advance_s(0.7));
    touch_after(&mut live.rig, &[BUTTON], Duration::from_millis(400));
    live.rig.change(|d| d.put(Sample::Motion(at(2.0, 3.0))));
    let text = "Not sent, tap again";
    assert_eq!((sent(&live).len(), says(&mut live.rig).as_str()), (0, text), "with the newest values still unread");
    tap(&mut live);

    let mut live = driving_live(DriveState::Human);
    live.rig.change(|d| {
        d.robot.caps = CAP_FSD;
        d.put(Sample::Hello(d.robot.hello()));
    });
    assert_eq!(says(&mut live.rig), START);
    touch(&mut live.rig, &[BUTTON]);
    assert_eq!((sent(&live).len(), says(&mut live.rig).as_str()), (0, "Not supported on this robot"));
}

#[std::prelude::v1::test]
fn without_a_live_link_it_says_so_and_a_press_shows_nothing() {
    for lose in [|d: &mut MockData| d.dash.set_connected(false), |d: &mut MockData| d.clock.advance_s(1.5)] {
        let mut live = driving_live(DriveState::Human);
        live.rig.change(lose);
        assert_eq!(says(&mut live.rig), NOT_CONNECTED);
        finger(&mut live.rig, TouchPhase::Started, BUTTON, Duration::ZERO);
        assert_eq!(lit(&mut live.rig), 0.0);
        finger(&mut live.rig, TouchPhase::Ended, BUTTON, Duration::ZERO);
        assert_eq!((sent(&live).len(), lit(&mut live.rig)), (0, 0.0));
        assert_eq!(says(&mut live.rig), NOT_CONNECTED);
    }
}

#[std::prelude::v1::test]
fn a_link_lost_before_the_answer_leaves_no_reason_behind() {
    let mut live = driving_live(DriveState::Human);
    let nonce = tap(&mut live);
    live.rig.change(|d| d.dash.set_connected(false));
    assert_eq!(says(&mut live.rig), NOT_CONNECTED);
    live.rig.change(|d| d.relink(true));
    answer(&mut live, nonce, 1);
    assert_eq!(says(&mut live.rig), START);
}

#[std::prelude::v1::test]
fn a_press_shows_from_the_finger_and_settles_when_nothing_starts() {
    let mut live = driving_live(DriveState::Parked);
    finger(&mut live.rig, TouchPhase::Started, BUTTON, Duration::ZERO);
    assert!(lit(&mut live.rig) > 1.0);
    let marks = view(&mut live.rig).read_with(&live.rig.cx, |b, _| b.marks());
    assert_eq!((marks.len(), marks[0].from), (1, point(100.0, 30.0)));
    finger(&mut live.rig, TouchPhase::Ended, BUTTON, Duration::ZERO);
    assert!(lit(&mut live.rig) > 1.0, "it waits for the robot");
    let nonce = sent(&live)[0];
    answer(&mut live, nonce, 1);
    wait(200);
    let settling = lit(&mut live.rig);
    assert!(settling > 0.0 && settling < 1.2, "{settling}");
    wait(400);
    assert_eq!(lit(&mut live.rig), 0.0);
}

#[std::prelude::v1::test]
fn a_press_stays_under_the_blue_until_it_is_covered() {
    let mut live = driving_live(DriveState::Human);
    tap(&mut live);
    live.rig.change(|d| d.put_drive(DriveState::Fsd));
    assert!(lit(&mut live.rig) > 1.0);
    wait(850);
    assert_eq!(lit(&mut live.rig), 0.0);
}

#[std::prelude::v1::test]
fn a_finger_that_slides_off_lets_go() {
    let mut live = driving_live(DriveState::Human);
    finger(&mut live.rig, TouchPhase::Started, BUTTON, Duration::ZERO);
    finger(&mut live.rig, TouchPhase::Moved, point(140.0, 1500.0), Duration::ZERO);
    wait(600);
    assert_eq!(lit(&mut live.rig), 0.0);
}

#[std::prelude::v1::test]
fn a_press_without_a_release_does_not_stick() {
    let mut live = driving_live(DriveState::Human);
    finger(&mut live.rig, TouchPhase::Started, BUTTON, Duration::ZERO);
    wait(1300);
    assert!(lit(&mut live.rig) > 1.0);
    wait(250);
    lit(&mut live.rig);
    wait(600);
    assert_eq!(lit(&mut live.rig), 0.0);
    assert!(sent(&live).is_empty());
    finger(&mut live.rig, TouchPhase::Ended, BUTTON, Duration::ZERO);
    assert_eq!(sent(&live).len(), 1, "a long press is still one tap");
    assert!(lit(&mut live.rig) > 1.0);
    tap(&mut live);
}

const FRAME_MS: u64 = 13;

/// Draws of the button over the display's frames in this long.
#[track_caller]
pub(super) fn draws_in(rig: &mut Rig, ms: u64) -> usize {
    let mut drawn = 0;
    for _ in 0..ms.div_ceil(FRAME_MS) {
        wait(FRAME_MS);
        let before = rig.draws();
        rig.touch.update(&mut rig.cx, |_, window, cx| window.simulate_next_frame(cx)).unwrap();
        rig.cx.run_until_parked();
        let now = rig.draws() - before;
        assert!(now <= 1, "{now} draws in one frame");
        drawn += now;
    }
    drawn
}

#[std::prelude::v1::test]
fn it_draws_once_a_frame_while_it_moves_and_then_rests() {
    let mut live = driving_live(DriveState::Parked);
    draws_in(&mut live.rig, 600);
    assert_eq!(draws_in(&mut live.rig, 100), 0, "only its slow drift, by the clock");
    let nonce = tap(&mut live);
    for frame in 0..40 {
        assert_eq!(draws_in(&mut live.rig, FRAME_MS), 1, "draws in frame {frame} of the press");
    }
    answer(&mut live, nonce, 1);
    draws_in(&mut live.rig, 900);
    assert_eq!(draws_in(&mut live.rig, 100), 0);
}

#[std::prelude::v1::test]
fn a_lost_link_settles_to_a_still_button() {
    let mut rig = Rig::new(Scenario::Fsd, None::<TabId>, SettingsPage::Connection);
    rig.hold_time();
    rig.change(|d| d.dash.set_connected(false));
    draws_in(&mut rig, 900);
    assert_eq!(says(&mut rig), NOT_CONNECTED);
    let before = rig.draws();
    assert_eq!(draws_in(&mut rig, 200), 0);
    rig.ticks(100);
    assert_eq!(rig.draws(), before);
}

#[std::prelude::v1::test]
fn changes_faster_than_the_label_can_follow_end_on_the_last_one() {
    let mut live = driving_live(DriveState::Human);
    for i in 0..9 {
        live.rig.change(|d| if i % 2 == 0 { d.dash.set_connected(false) } else { d.relink(true) });
        assert_eq!(says(&mut live.rig), if i % 2 == 0 { NOT_CONNECTED } else { START }, "at once");
        draws_in(&mut live.rig, 70);
        assert!(view(&mut live.rig).read_with(&live.rig.cx, |b, _| b.words.running()));
    }
    draws_in(&mut live.rig, 900);
    assert_eq!(says(&mut live.rig), NOT_CONNECTED);
    assert!(!view(&mut live.rig).read_with(&live.rig.cx, |b, _| b.words.running()));
    assert_eq!(draws_in(&mut live.rig, 100), 0);
}
