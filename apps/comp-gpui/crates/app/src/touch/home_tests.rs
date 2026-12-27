use dash_core::dash::wire::{CAP_FSD, CAP_FSD_CMD, DashFsd};
use dash_core::dash::{DriveState, Sample};
use dash_core::nt::runner::Command;
use gpui_kit::*;

use super::home::button::Reported;
use super::redraw_tests::{Live, Rig, at};
use super::{SettingsPage, TabId};
use crate::mock::Scenario;

const BUTTON: Point<f32> = Point { x: 140.0, y: 1348.0 };

fn home(scenario: Scenario) -> Rig {
    Rig::new(scenario, None, SettingsPage::Connection)
}

fn touch(rig: &mut Rig, points: &[Point<f32>]) {
    let last = points.len();
    for (i, p) in points.iter().chain(points.last()).enumerate() {
        let phase = match i {
            0 => TouchPhase::Started,
            i if i == last => TouchPhase::Ended,
            _ => TouchPhase::Moved,
        };
        let event = PlatformInput::Touch(TouchEvent {
            id: TouchId(1),
            phase,
            position: p.map(px),
            predicted_position: None,
            force: None,
        });
        let window = AnyWindowHandle::from(rig.touch);
        window.update(&mut rig.cx, |_, window, cx| window.dispatch_event(event, cx)).unwrap();
        rig.cx.run_until_parked();
    }
}

fn requests(rig: &mut Rig) -> usize {
    rig.cx.update(|cx| crate::fsd::try_service(cx).unwrap().read(cx).engage_requests)
}

/// What the button has been told, where its blue is headed and where from.
fn button(rig: &mut Rig) -> (Reported, f32, Point<f32>) {
    let button = rig.touch.update(&mut rig.cx, |t, _, _| t.home.button().clone()).unwrap();
    button.read_with(&rig.cx, |b, _| (b.reported, b.grown.target(), b.from))
}

fn sent(live: &Live) -> usize {
    live.cmds.try_iter().filter(|c| matches!(c, Command::Send { .. })).count()
}

fn driving_live(state: DriveState) -> Live {
    let mut live = Live::new(None, SettingsPage::Connection);
    live.rig.change(|d| {
        d.robot.caps = CAP_FSD | CAP_FSD_CMD;
        d.put(Sample::Hello(d.robot.hello()));
        d.put_drive(state);
        d.put(Sample::Fsd(DashFsd::START));
        d.put(Sample::Motion(at(2.0, 3.0)));
    });
    live
}

#[std::prelude::v1::test]
fn touching_the_field_sends_the_robot_nothing() {
    for state in [DriveState::Human, DriveState::Fsd] {
        let mut live = driving_live(state);
        for p in [point(360.0, 680.0), point(259.0, 393.0), point(60.0, 60.0), point(660.0, 1260.0)] {
            touch(&mut live.rig, &[p]);
        }
        touch(&mut live.rig, &[point(200.0, 300.0), point(300.0, 600.0), point(400.0, 900.0)]);
        live.rig.ticks(5);
        assert_eq!((requests(&mut live.rig), sent(&live)), (0, 0), "{state:?}");
    }
}

/// The contract has no command to engage without a target, so the one request ends at the
/// service: nothing goes out in its place.
#[std::prelude::v1::test]
fn a_tap_on_the_button_asks_once() {
    let mut live = driving_live(DriveState::Human);
    touch(&mut live.rig, &[BUTTON]);
    live.rig.ticks(20);
    assert_eq!(requests(&mut live.rig), 1);
    live.rig.change(|d| d.dash.set_connected(false));
    live.rig.change(|d| {
        d.connect_robot(true);
        d.put_drive(DriveState::Human);
        d.put(Sample::Motion(at(2.0, 3.0)));
    });
    live.rig.ticks(20);
    assert_eq!(requests(&mut live.rig), 1, "never again by itself, a reconnect included");
    touch(&mut live.rig, &[BUTTON]);
    assert_eq!(requests(&mut live.rig), 2, "every tap is one request");
    assert_eq!(sent(&live), 0);
}

#[std::prelude::v1::test]
fn a_tap_asks_in_every_state_but_while_it_drives_itself() {
    for state in [DriveState::Parked, DriveState::Hold, DriveState::Auto, DriveState::Fault] {
        let mut live = driving_live(state);
        touch(&mut live.rig, &[BUTTON]);
        assert_eq!(requests(&mut live.rig), 1, "{state:?}");
    }
    let mut live = driving_live(DriveState::Fsd);
    touch(&mut live.rig, &[BUTTON]);
    assert_eq!(requests(&mut live.rig), 0);
}

#[std::prelude::v1::test]
fn a_finger_that_slides_off_asks_nothing() {
    let mut rig = home(Scenario::Teleop);
    touch(&mut rig, &[BUTTON, point(140.0, 1400.0), point(140.0, 1600.0)]);
    touch(&mut rig, &[point(140.0, 1200.0), BUTTON]);
    assert_eq!(requests(&mut rig), 0);
}

#[std::prelude::v1::test]
fn blue_waits_for_the_robot_and_then_grows_from_the_tap() {
    let mut rig = home(Scenario::Teleop);
    touch(&mut rig, &[BUTTON]);
    assert_eq!(button(&mut rig).0, Reported::Off);
    assert_eq!(button(&mut rig).1, 0.0, "a tap alone is never blue");
    std::thread::sleep(std::time::Duration::from_millis(270));
    rig.ticks(3);
    assert_eq!(button(&mut rig), (Reported::On, 1.0, point(100.0, 30.0)));
    rig.change(|d| d.put_drive(DriveState::Human));
    assert_eq!(button(&mut rig).1, 0.0);
}

#[std::prelude::v1::test]
fn engaged_by_other_means_grows_from_the_center() {
    let mut live = driving_live(DriveState::Human);
    touch(&mut live.rig, &[BUTTON]);
    live.rig.change(|d| d.put_drive(DriveState::Fsd));
    assert_eq!(button(&mut live.rig), (Reported::On, 1.0, point(320.0, 52.0)), "the tap was not sent");
}

#[std::prelude::v1::test]
fn a_lost_or_stale_robot_is_never_blue() {
    let mut rig = home(Scenario::Fsd);
    assert_eq!(button(&mut rig).0, Reported::On);
    rig.change(|d| d.clock.advance_s(1.5));
    assert_eq!(button(&mut rig).0, Reported::Unknown);
    assert_eq!(button(&mut rig).1, 0.0);
    rig.change(|d| d.put(Sample::Motion(at(2.0, 3.0))));
    assert_eq!(button(&mut rig).0, Reported::On);
    rig.change(|d| d.dash.set_connected(false));
    assert_eq!(button(&mut rig).0, Reported::Unknown);
}

#[std::prelude::v1::test]
fn the_home_screen_follows_the_robot_and_rests_under_an_app() {
    let mut rig = home(Scenario::Teleop);
    let before = rig.draws();
    for i in 0..10 {
        rig.change(|d| d.put(Sample::Motion(at(2.0 + 0.05 * i as f32, 3.0))));
        display_frame(&mut rig);
    }
    assert!(rig.draws() >= before + 9);

    let mut rig = Rig::new(Scenario::Fsd, Some(TabId::Howard), SettingsPage::Connection);
    let before = rig.draws();
    rig.drive_around(60);
    assert_eq!(rig.draws(), before, "neither the field nor the button moves under an app");
}

/// Runs what waits for the display's next frame, 1/60 s after the last, and counts it.
fn display_frame(rig: &mut Rig) -> usize {
    std::thread::sleep(std::time::Duration::from_millis(13));
    let ran = rig.touch.update(&mut rig.cx, |_, window, cx| window.simulate_next_frame(cx)).unwrap();
    rig.cx.run_until_parked();
    ran
}

#[std::prelude::v1::test]
fn while_the_robot_moves_only_the_display_draws_it_and_once_a_frame() {
    let mut rig = home(Scenario::Teleop);
    let mut x = 2.0;
    let mut drive = |rig: &mut Rig| {
        x += 0.02;
        rig.change(|d| d.put(Sample::Motion(at(x, 3.0))));
    };
    drive(&mut rig);
    for _ in 0..30 {
        let before = rig.draws();
        drive(&mut rig);
        drive(&mut rig);
        assert_eq!(rig.draws(), before, "robot values alone");
        assert_eq!(display_frame(&mut rig), 1, "frames asked for add up");
        assert_eq!(rig.draws(), before + 1);
    }
    std::thread::sleep(std::time::Duration::from_millis(160));
    display_frame(&mut rig);
    assert_eq!(display_frame(&mut rig), 0, "a resting robot asks for no frames");
    let before = rig.draws();
    drive(&mut rig);
    assert_eq!(rig.draws(), before + 1, "the first move after a rest is drawn at once");
}

#[std::prelude::v1::test]
fn a_disconnected_home_screen_stands_still() {
    let mut rig = home(Scenario::NtDisconnected);
    let before = rig.draws();
    rig.ticks(100);
    assert_eq!(rig.draws(), before);
}

#[std::prelude::v1::test]
fn every_app_opens_from_the_apps_button_and_only_then_the_dock_has_icons() {
    let pins = |rig: &mut Rig| rig.touch.update(&mut rig.cx, |t, _, _| t.pins_shown()).unwrap();
    for (i, app) in [TabId::Auto, TabId::Settings, TabId::Howard].into_iter().enumerate() {
        let mut rig = home(Scenario::Teleop);
        assert_eq!(pins(&mut rig), 0.0);
        touch(&mut rig, &[point(668.0, 1868.0)]);
        std::thread::sleep(std::time::Duration::from_millis(300));
        rig.touch.update(&mut rig.cx, |_, window, _| window.refresh()).unwrap();
        rig.ticks(3);
        assert_eq!(pins(&mut rig), 1.0);
        touch(&mut rig, &[point(90.0 + 180.0 * i as f32, 1704.0)]);
        let open = rig.touch.update(&mut rig.cx, |t, _, _| t.state.active_tab).unwrap();
        assert_eq!(open, Some(app));
    }
}
