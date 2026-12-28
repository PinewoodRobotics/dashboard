use std::time::Duration;

use dash_core::dash::wire::{Ack, AckResult, CAP_FSD, CAP_FSD_CMD, CAP_FSD_ENGAGE, CMD};
use dash_core::dash::{DriveState, Sample};
use dash_core::nt::NtValue;
use dash_core::nt::runner::Command;
use gpui_kit::*;

use super::home::button::Reported;
use super::home_tests::{BUTTON, button, driving_live, finger, touch, touch_after};
use super::redraw_tests::{Live, Rig, at};
use super::{SettingsPage, TabId};
use crate::mock::Scenario;

pub(super) const TAPPED: Point<f32> = Point { x: 100.0, y: 30.0 };
pub(super) const CENTER: Point<f32> = Point { x: 320.0, y: 52.0 };

pub(super) fn sent(live: &Live) -> Vec<Vec<String>> {
    live.cmds
        .try_iter()
        .filter_map(|c| match c {
            Command::Send { topic, value: NtValue::StringArray(value), .. } if topic == CMD => Some(value),
            Command::Send { .. } => panic!("{c:?}"),
            _ => None,
        })
        .collect()
}

pub(super) fn tap(live: &mut Live) -> i64 {
    touch(&mut live.rig, &[BUTTON]);
    match &sent(live)[..] {
        [cmd] => cmd[1].parse().unwrap(),
        other => panic!("one tap sent {other:?}"),
    }
}

pub(super) fn ack(live: &mut Live, nonce: i64, result: AckResult) {
    live.rig.change(|d| d.put(Sample::Ack(Ack { nonce, result })));
}

pub(super) fn reconnect(live: &mut Live, repeated: Option<Ack>) {
    live.rig.change(|d| d.dash.set_connected(false));
    live.rig.ticks(5);
    live.rig.change(|d| {
        d.connect_robot(true);
        repeated.into_iter().for_each(|a| d.put(Sample::Ack(a)));
        d.put_drive(DriveState::Human);
        d.put(Sample::Motion(at(2.0, 3.0)));
    });
    live.rig.ticks(5);
}

#[std::prelude::v1::test]
fn each_tap_sends_one_engage_whatever_state_the_robot_is_in() {
    for state in [DriveState::Human, DriveState::Parked, DriveState::Hold, DriveState::Auto, DriveState::Fault] {
        let mut live = driving_live(state);
        touch(&mut live.rig, &[BUTTON]);
        live.rig.ticks(20);
        let first = sent(&live);
        assert_eq!(first.len(), 1, "{state:?}");
        let boot = live.rig.data.read_with(&live.rig.cx, |d, _| d.robot.boot_id.to_string());
        assert_eq!((&first[0][0], &first[0][2], first[0].len()), (&boot, &"fsd.engage".to_string(), 3));
        let nonce: i64 = first[0][1].parse().unwrap();
        assert_eq!(tap(&mut live), nonce + 1);
    }
}

#[std::prelude::v1::test]
fn a_tap_that_waited_out_a_hang_sends_nothing() {
    for (ms, count) in [(50, 1), (300, 1), (600, 0), (1200, 0), (30_000, 0)] {
        let mut live = driving_live(DriveState::Human);
        touch_after(&mut live.rig, &[BUTTON], Duration::from_millis(ms));
        live.rig.ticks(20);
        assert_eq!(sent(&live).len(), count, "{ms} ms");
        if count == 0 {
            reconnect(&mut live, None);
            assert_eq!(sent(&live), [[""; 0]; 0]);
            live.rig.change(|d| d.put_drive(DriveState::Fsd));
            assert_eq!(button(&mut live.rig), (Reported::On, 1.0, CENTER), "the tap was not sent");
            live.rig.change(|d| d.put_drive(DriveState::Human));
        }
        tap(&mut live);
    }
}

#[std::prelude::v1::test]
fn a_tap_while_it_drives_itself_sends_nothing_to_a_robot_that_takes_no_stop() {
    let mut live = driving_live(DriveState::Fsd);
    live.rig.change(|d| {
        d.robot.caps = 63;
        d.put(Sample::Hello(d.robot.hello()));
    });
    touch(&mut live.rig, &[BUTTON]);
    assert_eq!(sent(&live), [[""; 0]; 0]);
}

#[std::prelude::v1::test]
fn a_press_that_meets_blue_at_any_time_sends_nothing() {
    use DriveState::{Fsd, Human};
    for (down_in, then) in [(Fsd, &[Human][..]), (Human, &[Fsd, Human])] {
        let mut live = driving_live(down_in);
        finger(&mut live.rig, TouchPhase::Started, BUTTON, Duration::ZERO);
        for state in then {
            live.rig.change(|d| d.put_drive(*state));
        }
        finger(&mut live.rig, TouchPhase::Ended, BUTTON, Duration::ZERO);
        assert_eq!(sent(&live), [[""; 0]; 0], "pressed in {down_in:?}");
        tap(&mut live);
    }
}

#[std::prelude::v1::test]
fn a_press_that_waited_until_the_robot_stopped_driving_itself_sends_nothing() {
    let mut live = driving_live(DriveState::Fsd);
    live.rig.change(|d| d.put_drive(DriveState::Human));
    touch_after(&mut live.rig, &[BUTTON], Duration::from_millis(300));
    assert_eq!(sent(&live), [[""; 0]; 0], "the button was blue when it was pressed");
    tap(&mut live);
}

#[std::prelude::v1::test]
fn a_finger_that_lifts_just_off_the_button_leaves_no_tap_behind() {
    let mut live = driving_live(DriveState::Human);
    touch(&mut live.rig, &[point(360.0, 1322.0), point(360.0, 1312.0)]);
    touch(&mut live.rig, &[point(360.0, 700.0), point(300.0, 1000.0), BUTTON]);
    assert_eq!(sent(&live), [[""; 0]; 0]);
    tap(&mut live);
}

#[std::prelude::v1::test]
fn a_new_connection_is_not_blue_before_the_robot_reports_its_state() {
    for restarted in [false, true] {
        let mut live = driving_live(DriveState::Fsd);
        assert_eq!(button(&mut live.rig).0, Reported::On);
        live.rig.change(|d| d.dash.set_connected(false));
        live.rig.change(|d| {
            d.robot.boot_id += i64::from(restarted);
            d.connect_robot(true);
            d.put(Sample::Motion(at(2.0, 3.0)));
            assert!(d.dash.is_live());
        });
        assert_eq!(button(&mut live.rig).0, Reported::Unknown);
        assert_eq!(button(&mut live.rig).1, 0.0);
        live.rig.change(|d| d.put_drive(DriveState::Fsd));
        assert_eq!(button(&mut live.rig).0, Reported::On);
    }
}

#[std::prelude::v1::test]
fn a_robot_without_the_capability_is_sent_nothing() {
    for caps in [0, CAP_FSD, CAP_FSD | CAP_FSD_CMD, CAP_FSD | CAP_FSD_ENGAGE, 31] {
        let mut live = driving_live(DriveState::Human);
        live.rig.change(|d| {
            d.robot.caps = caps;
            d.put(Sample::Hello(d.robot.hello()));
        });
        touch(&mut live.rig, &[BUTTON]);
        live.rig.change(|d| {
            d.robot.caps = 63;
            d.put(Sample::Hello(d.robot.hello()));
        });
        live.rig.ticks(20);
        assert_eq!(sent(&live), [[""; 0]; 0], "caps {caps}");
        live.rig.change(|d| d.put_drive(DriveState::Fsd));
        assert_eq!(button(&mut live.rig), (Reported::On, 1.0, CENTER), "the tap was not sent");
    }
}

#[std::prelude::v1::test]
fn a_tap_without_a_live_robot_is_forgotten() {
    let mut live = driving_live(DriveState::Human);
    live.rig.change(|d| d.dash.set_connected(false));
    touch(&mut live.rig, &[BUTTON]);
    reconnect(&mut live, None);
    live.rig.change(|d| d.clock.advance_s(1.5));
    touch(&mut live.rig, &[BUTTON]);
    live.rig.change(|d| d.put(Sample::Motion(at(2.0, 3.0))));
    live.rig.ticks(20);
    assert_eq!(sent(&live), [[""; 0]; 0]);
}

#[std::prelude::v1::test]
fn a_reconnect_sends_nothing_and_its_repeated_ack_answers_no_newer_tap() {
    let mut live = driving_live(DriveState::Human);
    let old = tap(&mut live);
    let repeated = Ack { nonce: old, result: AckResult::Applied };
    reconnect(&mut live, Some(repeated));
    assert_eq!(sent(&live), [[""; 0]; 0]);
    assert_eq!(button(&mut live.rig).1, 0.0, "an ack is never blue");

    let refused = tap(&mut live);
    ack(&mut live, refused, AckResult::NotAllowed);
    reconnect(&mut live, Some(Ack { nonce: refused, result: AckResult::NotAllowed }));
    tap(&mut live);
    live.rig.change(|d| d.put_drive(DriveState::Fsd));
    assert_eq!(button(&mut live.rig), (Reported::On, 1.0, TAPPED));
}

#[std::prelude::v1::test]
fn an_accepted_tap_turns_blue_from_the_finger_only_once_the_robot_says_so() {
    for ack_first in [true, false] {
        let mut live = driving_live(DriveState::Human);
        let nonce = tap(&mut live);
        if ack_first {
            ack(&mut live, nonce, AckResult::Applied);
            live.rig.ticks(5);
        }
        assert_eq!(button(&mut live.rig).1, 0.0);
        live.rig.change(|d| d.put_drive(DriveState::Fsd));
        assert_eq!(button(&mut live.rig), (Reported::On, 1.0, TAPPED));
    }
}

#[std::prelude::v1::test]
fn a_refused_tap_stays_gray_and_a_later_engage_grows_from_the_center() {
    for result in [AckResult::NotAllowed, AckResult::EngageRefused, AckResult::UnknownCommand] {
        let mut live = driving_live(DriveState::Human);
        let nonce = tap(&mut live);
        ack(&mut live, nonce, result);
        live.rig.ticks(5);
        assert_eq!((button(&mut live.rig).0, button(&mut live.rig).1), (Reported::Off, 0.0));
        live.rig.change(|d| d.put_drive(DriveState::Fsd));
        assert_eq!(button(&mut live.rig), (Reported::On, 1.0, CENTER), "{result:?}");
    }
}

#[std::prelude::v1::test]
fn a_refusal_that_arrives_with_the_engage_still_counts() {
    let mut live = driving_live(DriveState::Human);
    let nonce = tap(&mut live);
    live.rig.change(|d| {
        d.put(Sample::Ack(Ack { nonce, result: AckResult::NotAllowed }));
        d.put_drive(DriveState::Fsd);
    });
    assert_eq!(button(&mut live.rig), (Reported::On, 1.0, CENTER));
}

#[std::prelude::v1::test]
fn of_two_quick_taps_the_one_the_robot_took_counts() {
    let mut live = driving_live(DriveState::Human);
    let refused = tap(&mut live);
    touch(&mut live.rig, &[point(300.0, 1348.0)]);
    assert_eq!(sent(&live).len(), 1);
    ack(&mut live, refused, AckResult::NotAllowed);
    live.rig.change(|d| d.put_drive(DriveState::Fsd));
    assert_eq!(button(&mut live.rig), (Reported::On, 1.0, point(260.0, 30.0)));
}

#[std::prelude::v1::test]
fn a_tap_that_engaged_once_does_not_claim_the_next_engage() {
    let mut live = driving_live(DriveState::Human);
    let nonce = tap(&mut live);
    ack(&mut live, nonce, AckResult::Applied);
    for (state, from) in [(DriveState::Fsd, TAPPED), (DriveState::Human, CENTER)] {
        live.rig.change(|d| d.put_drive(state));
        assert_eq!(button(&mut live.rig).2, from);
        std::thread::sleep(Duration::from_millis(850));
    }
    live.rig.change(|d| d.put_drive(DriveState::Fsd));
    assert_eq!(button(&mut live.rig), (Reported::On, 1.0, CENTER));
}

#[std::prelude::v1::test]
fn the_mock_robot_engages_from_human_and_refuses_when_parked() {
    for (scenario, reported) in [(Scenario::Teleop, Reported::On), (Scenario::PreMatch, Reported::Off)] {
        let mut rig = Rig::new(scenario, None::<TabId>, SettingsPage::Connection);
        touch(&mut rig, &[BUTTON]);
        std::thread::sleep(Duration::from_millis(270));
        rig.ticks(3);
        assert_eq!(button(&mut rig).0, reported, "{scenario:?}");
    }
}
