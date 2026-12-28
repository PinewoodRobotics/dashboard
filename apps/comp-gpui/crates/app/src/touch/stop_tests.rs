//! Taps on the button while the robot drives itself: each asks it to stop, if it can be asked.

use std::time::{Duration, Instant};

use dash_core::dash::wire::{self, Ack, AckResult};
use dash_core::dash::{DriveState, Sample};
use dash_core::nt::client::{ClientEvent, TopicValue};
use dash_core::nt::runner::{Command, Event};
use dash_core::nt::{Clock, NtValue};
use gpui_kit::*;

use super::engage_tests::{CENTER, TAPPED, ack, reconnect, sent, tap};
use super::home::button::Reported;
use super::home_tests::{BUTTON, button, driving_live, finger, touch, touch_after};
use super::press_tests::{draws_in, lit, says, view, wait};
use super::redraw_tests::{Live, Rig, at};
use super::{SettingsPage, TabId};
use crate::mock::{MockData, Scenario};

const STOP: &str = "Stop Self Driving";
const NOT_STOPPED: &str = "Not stopped, use trim wheel";
const NOTHING: [[&str; 0]; 0] = [];

fn names(live: &Live) -> Vec<String> {
    sent(live).into_iter().map(|cmd| cmd[2..].join(" ")).collect()
}

fn stamped(live: &Live) -> Vec<(Vec<String>, Option<i64>)> {
    live.cmds
        .try_iter()
        .filter_map(|c| match c {
            Command::Send { value: NtValue::StringArray(v), stamp_us, .. } => Some((v, stamp_us)),
            _ => None,
        })
        .collect()
}

/// A command of another dashboard.
fn overhear(live: &mut Live, name: &str, server_ts: i64) {
    let value = NtValue::StringArray(["1", "2", name].map(String::from).to_vec());
    let values = vec![TopicValue { name: wire::CMD.into(), type_str: wire::CMD_TYPE.into(), value, server_ts }];
    live.events.send(vec![Event::Client(ClientEvent::Values(values))]).unwrap();
    live.rig.change(|d| {
        d.nt_link.as_ref().unwrap().borrow_mut().pump(0);
    });
}

fn hear_as_of(live: &mut Live, server_us: i64) {
    live.rig.change(|d| {
        let now = d.now_us();
        d.dash.apply_at(Sample::Motion(at(2.0, 3.0)), now, server_us);
    });
}

fn drive(live: &mut Live, state: DriveState) {
    live.rig.change(|d| d.put_drive(state));
}

fn receding(rig: &mut Rig) -> bool {
    view(rig).read_with(&rig.cx, |b, _| b.receding)
}

fn go_on(live: &mut Live, seconds: f64) {
    for _ in 0..(seconds / 0.02).round() as usize {
        live.rig.change(|d| {
            d.clock.advance_s(0.02);
            d.put(Sample::Motion(at(2.0, 3.0)));
        });
        live.rig.ticks(1);
    }
}

#[std::prelude::v1::test]
fn a_tap_on_blue_sends_one_cancel_and_the_gray_spreads_from_it_once_the_robot_stopped() {
    let mut live = driving_live(DriveState::Fsd);
    assert_eq!(says(&mut live.rig), STOP);
    wait(850);
    let nonce = tap(&mut live);
    ack(&mut live, nonce, AckResult::Applied);
    live.rig.ticks(5);
    assert_eq!((button(&mut live.rig).0, button(&mut live.rig).1), (Reported::On, 1.0), "an ack is never gray");
    assert_eq!(says(&mut live.rig), STOP);
    drive(&mut live, DriveState::Human);
    assert_eq!(button(&mut live.rig), (Reported::Off, 0.0, TAPPED));
    assert!(receding(&mut live.rig));
    assert_eq!(says(&mut live.rig), "Start Self Driving");
}

#[std::prelude::v1::test]
fn the_cancel_has_no_arguments_and_counts_as_sent_when_the_finger_went_down() {
    let mut live = driving_live(DriveState::Fsd);
    wait(400);
    let waited = Duration::from_millis(300);
    let pressed = Clock::real().us_at(Instant::now()) - 300_000;
    finger(&mut live.rig, TouchPhase::Started, BUTTON, waited);
    wait(250);
    finger(&mut live.rig, TouchPhase::Ended, BUTTON, waited);
    let cmds = stamped(&live);
    let [(value, Some(stamp))] = &cmds[..] else {
        panic!("{cmds:?}");
    };
    assert_eq!((value.len(), value[2].as_str()), (3, "fsd.cancel"));
    assert!((stamp - pressed).abs() < 30_000, "{} us off", stamp - pressed);
}

#[std::prelude::v1::test]
fn a_command_sent_during_the_press_does_not_lose_the_stop() {
    for name in [wire::FSD_STANCE, wire::FSD_ENGAGE] {
        let mut live = driving_live(DriveState::Fsd);
        finger(&mut live.rig, TouchPhase::Started, BUTTON, Duration::ZERO);
        let newest = Clock::real().now_us() + 1000;
        overhear(&mut live, name, newest);
        hear_as_of(&mut live, newest + 60_000_000);
        finger(&mut live.rig, TouchPhase::Ended, BUTTON, Duration::ZERO);
        let cmds = stamped(&live);
        assert_eq!(cmds.len(), 1, "{name}");
        assert_eq!((cmds[0].0[2].as_str(), cmds[0].1), (wire::FSD_CANCEL, Some(newest)), "{name}");
    }
}

#[std::prelude::v1::test]
fn a_stop_that_waits_never_reaches_another_start_and_says_that_it_failed() {
    let ahead = Clock::real().now_us() + 60_000_000;
    let mut live = driving_live(DriveState::Fsd);
    overhear(&mut live, wire::FSD_STANCE, ahead);
    touch(&mut live.rig, &[BUTTON]);
    assert_eq!(sent(&live), NOTHING);
    go_on(&mut live, 0.26);
    assert_eq!(sent(&live), NOTHING);
    go_on(&mut live, 0.1);
    let cmds = stamped(&live);
    assert_eq!((cmds.len(), cmds[0].0[2].as_str(), cmds[0].1), (1, wire::FSD_CANCEL, Some(ahead)));

    let again: fn(&mut Live) = |live| {
        drive(live, DriveState::Human);
        drive(live, DriveState::Fsd);
    };
    let relinked: fn(&mut Live) = |live| {
        reconnect(live, None);
        drive(live, DriveState::Fsd);
    };
    for meanwhile in [again, relinked] {
        let mut live = driving_live(DriveState::Fsd);
        overhear(&mut live, wire::FSD_STANCE, ahead);
        touch(&mut live.rig, &[BUTTON]);
        meanwhile(&mut live);
        go_on(&mut live, 3.0);
        assert_eq!(sent(&live), NOTHING);
        assert_eq!(button(&mut live.rig).0, Reported::On);
    }

    let mut live = driving_live(DriveState::Fsd);
    overhear(&mut live, wire::FSD_STANCE, ahead);
    touch(&mut live.rig, &[BUTTON]);
    live.rig.change(|d| {
        d.put_drive(DriveState::Human);
        d.put_drive(DriveState::Fsd);
    });
    wait(1050);
    live.rig.ticks(10);
    assert_eq!(says(&mut live.rig), "No answer, use trim wheel");
    assert_eq!(sent(&live), NOTHING);
}

#[std::prelude::v1::test]
fn a_command_heard_on_connect_sends_nothing() {
    let mut live = driving_live(DriveState::Fsd);
    let now = Clock::real().now_us();
    for name in [wire::FSD_CANCEL, wire::FSD_ENGAGE, wire::FSD_ENGAGE] {
        overhear(&mut live, name, now);
    }
    go_on(&mut live, 1.0);
    assert_eq!(sent(&live), NOTHING);
    assert_eq!(button(&mut live.rig).0, Reported::On);
}

#[std::prelude::v1::test]
fn a_robot_that_takes_no_cancel_is_sent_none_and_shows_no_press() {
    let mut live = driving_live(DriveState::Fsd);
    live.rig.change(|d| {
        d.robot.caps = 63;
        d.put(Sample::Hello(d.robot.hello()));
    });
    assert_eq!(says(&mut live.rig), "Self Driving");
    finger(&mut live.rig, TouchPhase::Started, BUTTON, Duration::ZERO);
    assert_eq!(lit(&mut live.rig), 0.0);
    finger(&mut live.rig, TouchPhase::Ended, BUTTON, Duration::ZERO);
    assert_eq!((sent(&live).len(), says(&mut live.rig).as_str()), (0, "Self Driving"));
}

#[std::prelude::v1::test]
fn a_driver_who_takes_it_back_shrinks_the_blue_as_ever() {
    let mut live = driving_live(DriveState::Fsd);
    drive(&mut live, DriveState::Human);
    assert_eq!(button(&mut live.rig), (Reported::Off, 0.0, CENTER));
    assert!(!receding(&mut live.rig));

    let mut live = driving_live(DriveState::Fsd);
    wait(850);
    let nonce = tap(&mut live);
    ack(&mut live, nonce, AckResult::NotAllowed);
    drive(&mut live, DriveState::Human);
    assert!(!receding(&mut live.rig), "the robot refused that tap");
}

#[std::prelude::v1::test]
fn a_double_tap_to_start_does_not_stop_it_but_a_later_tap_does() {
    let mut live = driving_live(DriveState::Human);
    tap(&mut live);
    drive(&mut live, DriveState::Fsd);
    touch(&mut live.rig, &[BUTTON]);
    wait(200);
    touch(&mut live.rig, &[BUTTON]);
    assert_eq!(sent(&live), NOTHING);
    wait(110);
    touch(&mut live.rig, &[BUTTON]);
    assert_eq!(names(&live), ["fsd.cancel"]);
}

#[std::prelude::v1::test]
fn a_start_by_the_trim_wheel_can_be_stopped_at_once() {
    let mut live = driving_live(DriveState::Human);
    let refused = tap(&mut live);
    ack(&mut live, refused, AckResult::NotAllowed);
    drive(&mut live, DriveState::Fsd);
    touch(&mut live.rig, &[BUTTON]);
    assert_eq!(names(&live), ["fsd.cancel"]);
}

#[std::prelude::v1::test]
fn a_double_tap_to_stop_does_not_start_it_again_but_a_later_tap_does() {
    let mut live = driving_live(DriveState::Fsd);
    tap(&mut live);
    drive(&mut live, DriveState::Human);
    touch(&mut live.rig, &[BUTTON]);
    assert_eq!(sent(&live), NOTHING);
    wait(310);
    touch(&mut live.rig, &[BUTTON]);
    assert_eq!(names(&live), ["fsd.engage"]);
}

#[std::prelude::v1::test]
fn a_press_acts_only_on_the_color_it_began_on() {
    use DriveState::{Fsd, Human};
    for (down_in, then) in [
        (Human, &[Fsd][..]),
        (Fsd, &[Human]),
        (Fsd, &[Human, Fsd]),
        (Human, &[Fsd, Human]),
        (Human, &[Fsd, Human, Fsd]),
    ] {
        let mut live = driving_live(down_in);
        finger(&mut live.rig, TouchPhase::Started, BUTTON, Duration::ZERO);
        for state in then {
            drive(&mut live, *state);
        }
        finger(&mut live.rig, TouchPhase::Ended, BUTTON, Duration::ZERO);
        assert_eq!(sent(&live), NOTHING, "{down_in:?} then {then:?}");
    }
    let mut live = driving_live(Human);
    drive(&mut live, Fsd);
    touch_after(&mut live.rig, &[BUTTON], Duration::from_millis(100));
    assert_eq!(sent(&live), NOTHING, "it was gray when the finger went down");
}

fn go_stale(live: &mut Live) {
    live.rig.change(|d| d.clock.advance_s(0.6));
    assert_eq!(button(&mut live.rig).0, Reported::Unknown);
}

fn hear(live: &mut Live) {
    live.rig.change(|d| d.put(Sample::Motion(at(2.0, 3.0))));
}

#[std::prelude::v1::test]
fn a_link_that_goes_stale_during_a_press_does_not_lose_the_stop() {
    let down = |live: &mut Live| finger(&mut live.rig, TouchPhase::Started, BUTTON, Duration::ZERO);
    let up = |live: &mut Live| finger(&mut live.rig, TouchPhase::Ended, BUTTON, Duration::ZERO);

    let mut live = driving_live(DriveState::Fsd);
    down(&mut live);
    for _ in 0..2 {
        go_stale(&mut live);
        hear(&mut live);
    }
    up(&mut live);
    assert_eq!(names(&live), ["fsd.cancel"]);

    let mut live = driving_live(DriveState::Fsd);
    down(&mut live);
    go_stale(&mut live);
    up(&mut live);
    assert_eq!(names(&live), ["fsd.cancel"]);
    wait(600);
    assert_eq!(lit(&mut live.rig), 0.0);
    hear(&mut live);
    wait(450);
    live.rig.ticks(10);
    assert_eq!(says(&mut live.rig), "No answer, use trim wheel");

    let mut live = driving_live(DriveState::Fsd);
    go_stale(&mut live);
    down(&mut live);
    hear(&mut live);
    up(&mut live);
    assert_eq!(sent(&live), NOTHING, "it was gray when the finger went down");

    let mut live = driving_live(DriveState::Fsd);
    down(&mut live);
    go_stale(&mut live);
    drive(&mut live, DriveState::Human);
    drive(&mut live, DriveState::Fsd);
    hear(&mut live);
    up(&mut live);
    assert_eq!(sent(&live), NOTHING, "it drives itself anew");
}

#[std::prelude::v1::test]
fn a_tap_during_a_hang_still_stops_it() {
    let mut live = driving_live(DriveState::Fsd);
    wait(900);
    live.rig.data.update(&mut live.rig.cx, |d, _| d.clock.advance_s(5.0));
    touch_after(&mut live.rig, &[BUTTON], Duration::from_millis(800));
    assert_eq!(names(&live), ["fsd.cancel"], "with every newer value still unread");
}

#[std::prelude::v1::test]
fn nothing_is_sent_without_a_connection_or_on_the_next_one() {
    let mut live = driving_live(DriveState::Fsd);
    live.rig.data.update(&mut live.rig.cx, |d, _| d.dash.set_connected(false));
    touch(&mut live.rig, &[BUTTON]);
    live.rig.change(|_| {});
    touch(&mut live.rig, &[BUTTON]);
    reconnect(&mut live, None);
    drive(&mut live, DriveState::Fsd);
    go_on(&mut live, 1.0);
    assert_eq!(sent(&live), NOTHING);

    tap(&mut live);
    reconnect(&mut live, None);
    drive(&mut live, DriveState::Fsd);
    go_on(&mut live, 1.0);
    assert_eq!(sent(&live), NOTHING, "it may be another stretch of self-driving");
    assert_eq!(says(&mut live.rig), STOP);
}

#[std::prelude::v1::test]
fn a_stop_that_failed_says_so_and_stays_blue() {
    for (code, text) in [(1, NOT_STOPPED), (2, NOT_STOPPED), (3, NOT_STOPPED), (4, "Robot restarted, tap again")] {
        let mut live = driving_live(DriveState::Fsd);
        let nonce = tap(&mut live);
        ack(&mut live, nonce, AckResult::from_wire(code));
        live.rig.ticks(3);
        assert_eq!(says(&mut live.rig), text, "{code}");
        assert_eq!((button(&mut live.rig).0, button(&mut live.rig).1), (Reported::On, 1.0));
        touch(&mut live.rig, &[BUTTON]);
        assert_eq!(names(&live), ["fsd.cancel"], "a reason blocks no tap");
        drive(&mut live, DriveState::Human);
        assert_eq!(says(&mut live.rig), "Start Self Driving");
    }
}

#[std::prelude::v1::test]
fn every_label_of_a_start_and_a_stop_blurs_into_the_next() {
    let mut live = driving_live(DriveState::Human);
    for text in [STOP, NOT_STOPPED, "Start Self Driving", STOP] {
        match text {
            STOP => drive(&mut live, DriveState::Fsd),
            NOT_STOPPED => {
                let nonce = tap(&mut live);
                ack(&mut live, nonce, AckResult::NotAllowed);
                live.rig.ticks(3);
            }
            _ => drive(&mut live, DriveState::Human),
        }
        let changing = |rig: &mut Rig| view(rig).read_with(&rig.cx, |b, _| b.words.running());
        assert_eq!(says(&mut live.rig), text);
        assert!(changing(&mut live.rig), "to {text}");
        draws_in(&mut live.rig, 900);
        assert!(!changing(&mut live.rig), "{text} rests");
    }
}

#[std::prelude::v1::test]
fn a_stop_nobody_answers_or_that_changes_nothing_says_so_after_a_second() {
    for (answer, text) in [(None, "No answer, use trim wheel"), (Some(AckResult::Applied), NOT_STOPPED)] {
        let mut live = driving_live(DriveState::Fsd);
        let nonce = tap(&mut live);
        answer.into_iter().for_each(|result| ack(&mut live, nonce, result));
        live.rig.ticks(10);
        assert_eq!(says(&mut live.rig), STOP);
        assert!(lit(&mut live.rig) > 0.0, "it waits for the robot");
        wait(1050);
        live.rig.ticks(10);
        assert_eq!(says(&mut live.rig), text);
        wait(2250);
        assert_eq!(says(&mut live.rig), STOP);
    }
}

#[std::prelude::v1::test]
fn an_unanswered_stop_is_sent_once_more_and_a_start_never() {
    let mut live = driving_live(DriveState::Fsd);
    let first = tap(&mut live);
    go_on(&mut live, 0.26);
    assert_eq!(sent(&live), NOTHING);
    go_on(&mut live, 3.0);
    let again = sent(&live);
    assert_eq!((again.len(), again[0][2].as_str()), (1, "fsd.cancel"));
    assert_eq!(again[0][1], (first + 1).to_string());

    let mut live = driving_live(DriveState::Human);
    tap(&mut live);
    go_on(&mut live, 3.0);
    assert_eq!(sent(&live), NOTHING);
}

#[std::prelude::v1::test]
fn a_stop_is_not_sent_again_once_it_worked_or_another_start_followed() {
    type Meanwhile = fn(&mut MockData, i64);
    let cases: [Meanwhile; 3] = [
        |d, _| d.put_drive(DriveState::Human),
        |d, _| {
            d.put_drive(DriveState::Human);
            d.put_drive(DriveState::Fsd);
        },
        |d, nonce| d.put(Sample::Ack(Ack { nonce, result: AckResult::Applied })),
    ];
    for happens in cases {
        let mut live = driving_live(DriveState::Fsd);
        let nonce = tap(&mut live);
        live.rig.change(|d| happens(d, nonce));
        go_on(&mut live, 3.0);
        assert_eq!(sent(&live), NOTHING);
    }
}

#[std::prelude::v1::test]
fn a_stop_overtaken_by_another_start_settles_and_says_only_what_failed() {
    for (result, text) in [(AckResult::Applied, STOP), (AckResult::NotAllowed, NOT_STOPPED)] {
        let mut live = driving_live(DriveState::Fsd);
        let nonce = tap(&mut live);
        live.rig.change(|d| {
            d.put(Sample::Ack(Ack { nonce, result }));
            d.put_drive(DriveState::Human);
            d.put_drive(DriveState::Fsd);
        });
        live.rig.ticks(5);
        lit(&mut live.rig);
        wait(600);
        assert_eq!(lit(&mut live.rig), 0.0, "{result:?}");
        wait(500);
        live.rig.ticks(5);
        assert_eq!(says(&mut live.rig), text);
    }
}

#[std::prelude::v1::test]
fn a_press_on_a_color_that_comes_right_back_settles() {
    use DriveState::{Fsd, Human};
    for (from, to) in [(Human, Fsd), (Fsd, Human)] {
        let mut live = driving_live(from);
        tap(&mut live);
        drive(&mut live, to);
        wait(100);
        drive(&mut live, from);
        lit(&mut live.rig);
        wait(600);
        assert_eq!(lit(&mut live.rig), 0.0, "{from:?}");
    }
}

#[std::prelude::v1::test]
fn a_press_overtaken_by_another_start_leaves_it_to_the_robot_and_is_not_sent_again() {
    let mut live = driving_live(DriveState::Fsd);
    wait(400);
    live.rig.change(|d| {
        d.put_drive(DriveState::Human);
        d.put_drive(DriveState::Fsd);
    });
    touch_after(&mut live.rig, &[BUTTON], Duration::from_millis(300));
    assert_eq!(names(&live), ["fsd.cancel"], "as of the press, which the robot compares with the start");
    go_on(&mut live, 3.0);
    assert_eq!(sent(&live), NOTHING);
}

#[std::prelude::v1::test]
fn a_press_on_blue_shows_and_settles() {
    let mut live = driving_live(DriveState::Fsd);
    finger(&mut live.rig, TouchPhase::Started, BUTTON, Duration::ZERO);
    assert!(lit(&mut live.rig) > 1.0);
    finger(&mut live.rig, TouchPhase::Moved, point(140.0, 1500.0), Duration::ZERO);
    finger(&mut live.rig, TouchPhase::Ended, point(140.0, 1500.0), Duration::ZERO);
    wait(600);
    assert_eq!(lit(&mut live.rig), 0.0);
    assert_eq!(sent(&live), NOTHING);

    tap(&mut live);
    drive(&mut live, DriveState::Human);
    assert!(lit(&mut live.rig) > 1.0, "until the gray covers it");
    wait(550);
    assert_eq!(lit(&mut live.rig), 0.0);
}

#[std::prelude::v1::test]
fn the_mock_robot_starts_and_stops_and_refuses_a_stop_from_before_the_start() {
    let mut rig = Rig::new(Scenario::Teleop, None::<TabId>, SettingsPage::Connection);
    let settle = |rig: &mut Rig| {
        wait(320);
        rig.ticks(3);
        button(rig).0
    };
    touch(&mut rig, &[BUTTON]);
    assert_eq!(settle(&mut rig), Reported::On);
    let early = Instant::now().checked_sub(Duration::from_secs(1)).unwrap();
    rig.cx.update(|cx| crate::fsd::try_service(cx).unwrap().update(cx, |s, cx| s.cancel(early, None, cx))).unwrap();
    assert_eq!(settle(&mut rig), Reported::On);
    touch(&mut rig, &[BUTTON]);
    assert_eq!(settle(&mut rig), Reported::Off);
    touch(&mut rig, &[BUTTON]);
    assert_eq!(settle(&mut rig), Reported::On);
}
