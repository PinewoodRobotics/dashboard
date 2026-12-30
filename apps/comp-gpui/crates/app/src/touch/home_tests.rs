use std::time::Duration;

use dash_core::dash::wire::DashMotion;
use dash_core::dash::{DriveState, Link, Sample};
use dash_core::nt::runner::Command;
use dash_core::playback::Alliance;
use gpui_kit::*;

use super::home::button::Reported;
use super::home::field::{assert_picture, on_panel};
use super::press_tests::wait;
use super::redraw_tests::{Live, Rig, at};
use super::{SettingsPage, TabId};
use crate::mock::{MockData, Scenario};

pub(super) const BUTTON: Point<f32> = Point { x: 140.0, y: 1348.0 };

fn home(scenario: Scenario) -> Rig {
    let mut rig = Rig::new(scenario, None, SettingsPage::Connection);
    rig.hold_time();
    rig
}

pub(super) fn finger(rig: &mut Rig, phase: TouchPhase, p: Point<f32>, waited: Duration) {
    let event = PlatformInput::Touch(TouchEvent {
        id: TouchId(1),
        phase,
        position: p.map(px),
        predicted_position: None,
        force: None,
    });
    let window = AnyWindowHandle::from(rig.touch);
    with_input_age(Some(waited), || {
        window.update(&mut rig.cx, |_, window, cx| window.dispatch_event(event, cx)).unwrap();
    });
    rig.cx.run_until_parked();
}

pub(super) fn touch(rig: &mut Rig, points: &[Point<f32>]) {
    touch_after(rig, points, Duration::ZERO);
}

/// [`touch`] with every event reaching the app this long after it happened.
pub(super) fn touch_after(rig: &mut Rig, points: &[Point<f32>], waited: Duration) {
    let last = points.len();
    for (i, p) in points.iter().chain(points.last()).enumerate() {
        let phase = match i {
            0 => TouchPhase::Started,
            i if i == last => TouchPhase::Ended,
            _ => TouchPhase::Moved,
        };
        finger(rig, phase, *p, waited);
    }
}

/// What the button has been told, how blue it is to be, and from where that grows.
pub(super) fn button(rig: &mut Rig) -> (Reported, f32, Point<f32>) {
    let button = rig.touch.update(&mut rig.cx, |t, _, _| t.home.button().clone()).unwrap();
    button.read_with(&rig.cx, |b, _| {
        let last = b.fill.fronts().last().copied();
        let blue = last.map_or(b.fill.blue(), |front| front.blue);
        (b.reported, f32::from(u8::from(blue)), last.map_or(Point::default(), |front| front.from))
    })
}

fn sent(live: &Live) -> usize {
    live.cmds.try_iter().filter(|c| matches!(c, Command::Send { .. })).count()
}

pub(super) fn driving_live(state: DriveState) -> Live {
    let mut live = Live::new(None, SettingsPage::Connection);
    live.rig.hold_time();
    live.rig.change(|d| {
        d.put_drive(state);
        d.put(Sample::Motion(at(2.0, 3.0)));
    });
    live
}

#[std::prelude::v1::test]
fn touching_the_field_sends_the_robot_nothing() {
    for (state, is_red) in [(DriveState::Human, true), (DriveState::Fsd, false)] {
        let mut live = driving_live(state);
        live.rig.change(|d| d.put_alliance(Some(is_red)));
        for p in [point(360.0, 680.0), point(259.0, 393.0), point(60.0, 60.0), point(660.0, 1260.0)] {
            touch(&mut live.rig, &[p]);
        }
        touch(&mut live.rig, &[point(200.0, 300.0), point(300.0, 600.0), point(400.0, 900.0)]);
        live.rig.ticks(5);
        assert_eq!(sent(&live), 0, "{state:?}");
    }
}

#[std::prelude::v1::test]
fn a_finger_that_slides_off_asks_nothing() {
    let mut rig = home(Scenario::Teleop);
    touch(&mut rig, &[BUTTON, point(140.0, 1400.0), point(140.0, 1600.0)]);
    touch(&mut rig, &[point(140.0, 1200.0), BUTTON]);
    assert_eq!(rig.data.read_with(&rig.cx, |d, _| d.robot.last_cmd.clone()), None);
}

#[std::prelude::v1::test]
fn blue_waits_for_the_robot_and_then_grows_from_the_tap() {
    let mut rig = home(Scenario::Teleop);
    touch(&mut rig, &[BUTTON]);
    assert_eq!(button(&mut rig).0, Reported::Off);
    assert_eq!(button(&mut rig).1, 0.0, "a tap alone is never blue");
    wait(270);
    rig.ticks(3);
    assert_eq!(button(&mut rig), (Reported::On, 1.0, point(100.0, 30.0)));
    rig.change(|d| d.put_drive(DriveState::Human));
    assert_eq!(button(&mut rig).1, 0.0);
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
    wait(13);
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
    wait(160);
    display_frame(&mut rig);
    assert_eq!(display_frame(&mut rig), 0, "a resting robot asks for no frames");
    let before = rig.draws();
    drive(&mut rig);
    assert_eq!(rig.draws(), before + 1, "the first move after a rest is drawn at once");
}

#[std::prelude::v1::test]
fn a_resting_robot_that_goes_stale_asks_for_the_frames_of_the_fade() {
    let mut rig = home(Scenario::Teleop);
    rig.change(|d| {
        d.connect_robot(false);
        d.connect_robot(true);
        d.put_drive(DriveState::Human);
        d.put(Sample::Motion(DashMotion { localized: false, ..at(2.0, 3.0) }));
    });
    rest(&mut rig);
    rig.change(|d| d.clock.advance_s(0.5));
    let before = rig.draws();
    assert_eq!(display_frame(&mut rig), 2, "the field's and the button's");
    assert_eq!(rig.draws(), before + 1);
}

/// Whose wall is at the bottom, once the picture and our robot are found to agree on it.
#[track_caller]
fn bottom(rig: &mut Rig) -> Alliance {
    let field = rig.touch.update(&mut rig.cx, |t, _, _| t.home.field().clone()).unwrap();
    let pose = rig.data.read_with(&rig.cx, |d, _| d.dash.robot().pose);
    field.read_with(&rig.cx, |f, _| {
        let bottom = f.shown.bottom;
        assert_picture(f.picture.as_ref().unwrap(), bottom);
        if let (Some(us), Some(pose)) = (f.shown.us, pose) {
            let at = on_panel(bottom, pose.x, pose.y);
            assert!((us.at.x - at.x).hypot(us.at.y - at.y) < 0.5, "{:?}, not {at:?}", us.at);
        }
        bottom
    })
}

/// Lets the field come to rest, where it follows each value at once instead of at the next frame.
fn rest(rig: &mut Rig) {
    wait(300);
    while display_frame(rig) > 0 {
        wait(160);
    }
}

fn change_at_rest(rig: &mut Rig, f: impl FnOnce(&mut MockData)) {
    rest(rig);
    rig.change(f);
}

/// [`Rig::change`] without waiting for what it starts in the background.
fn change_only(rig: &mut Rig, f: impl FnOnce(&mut MockData)) {
    rig.data.update(&mut rig.cx, |d, cx| {
        f(d);
        d.refresh_drive();
        cx.notify();
    });
}

#[std::prelude::v1::test]
fn our_wall_is_at_the_bottom() {
    let mut rig = home(Scenario::Teleop);
    assert_eq!(bottom(&mut rig), Alliance::Blue);
    change_at_rest(&mut rig, |d| d.put_alliance(Some(true)));
    assert_eq!(bottom(&mut rig), Alliance::Red);
}

#[std::prelude::v1::test]
fn red_is_at_the_bottom_until_an_alliance_is_known() {
    let mut rig = home(Scenario::NoData);
    assert_eq!(bottom(&mut rig), Alliance::Red);
    change_at_rest(&mut rig, |d| {
        d.connect_robot(true);
        d.put(Sample::Motion(at(2.0, 3.0)));
        d.put_alliance(None);
    });
    assert_eq!(bottom(&mut rig), Alliance::Red);
    change_at_rest(&mut rig, |d| d.put_alliance(Some(false)));
    assert_eq!(bottom(&mut rig), Alliance::Blue);
}

#[std::prelude::v1::test]
fn a_lost_link_or_alliance_does_not_turn_the_field() {
    for is_red in [true, false] {
        let mut rig = home(Scenario::Teleop);
        let ours = Alliance::from_red(is_red);
        change_at_rest(&mut rig, |d| d.put_alliance(Some(is_red)));
        assert_eq!(bottom(&mut rig), ours);
        change_at_rest(&mut rig, |d| d.dash.set_connected(false));
        rig.ticks(5);
        assert_eq!(bottom(&mut rig), ours);
        change_at_rest(&mut rig, |d| d.connect_robot(true));
        assert_eq!(bottom(&mut rig), ours);
        change_at_rest(&mut rig, |d| d.put_alliance(None));
        assert_eq!(bottom(&mut rig), ours);
        change_at_rest(&mut rig, |d| d.put_alliance(Some(!is_red)));
        assert_eq!(bottom(&mut rig), Alliance::from_red(!is_red));
    }
}

#[std::prelude::v1::test]
fn the_robots_turn_only_with_the_picture() {
    let mut rig = home(Scenario::Teleop);
    rest(&mut rig);
    change_only(&mut rig, |d| d.put_alliance(Some(true)));
    assert_eq!(bottom(&mut rig), Alliance::Blue, "its picture is not ready yet");
    change_only(&mut rig, |d| d.put(Sample::Motion(at(6.0, 1.0))));
    assert_eq!(bottom(&mut rig), Alliance::Blue);
    let before = rig.draws();
    rig.cx.run_until_parked();
    assert_eq!(bottom(&mut rig), Alliance::Red);
    assert!(rig.draws() > before);

    rest(&mut rig);
    change_only(&mut rig, |d| d.put_alliance(Some(false)));
    change_only(&mut rig, |d| d.put_alliance(Some(true)));
    rig.cx.run_until_parked();
    assert_eq!(bottom(&mut rig), Alliance::Red);
    rest(&mut rig);
    change_only(&mut rig, |d| d.put_alliance(Some(false)));
    change_only(&mut rig, |d| d.put_alliance(Some(true)));
    change_only(&mut rig, |d| d.put_alliance(Some(false)));
    rig.cx.run_until_parked();
    assert_eq!(bottom(&mut rig), Alliance::Blue);
}

#[std::prelude::v1::test]
fn a_moving_field_turns_between_two_frames() {
    let mut rig = home(Scenario::Teleop);
    let mut turned = 0;
    let mut was = Alliance::Blue;
    for i in 0..40 {
        change_only(&mut rig, |d| {
            d.put(Sample::Motion(at(2.0 + 0.02 * i as f32, 3.0)));
            d.put_alliance(Some(i >= 20));
        });
        display_frame(&mut rig);
        let now = bottom(&mut rig);
        turned += usize::from(now != was);
        was = now;
    }
    assert_eq!((turned, was), (1, Alliance::Red));
}

#[std::prelude::v1::test]
fn an_alliance_change_under_an_app_draws_nothing_and_is_there_on_the_way_home() {
    let mut rig = home(Scenario::Teleop);
    let go = |rig: &mut Rig, tab: Option<TabId>| {
        rig.touch
            .update(&mut rig.cx, |t, _, cx| {
                t.update_state(cx, |s| match tab {
                    Some(tab) => s.switch_tab(tab),
                    None => s.go_home_immediate(),
                })
            })
            .unwrap();
        wait(700);
        for _ in 0..5 {
            rig.touch.update(&mut rig.cx, |_, window, _| window.refresh()).unwrap();
            rig.ticks(1);
        }
    };
    go(&mut rig, Some(TabId::Howard));
    let before = rig.draws();
    rig.change(|d| d.put_alliance(Some(true)));
    rig.ticks(2);
    assert_eq!(rig.draws(), before);
    go(&mut rig, None);
    assert_eq!(bottom(&mut rig), Alliance::Red);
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
        wait(300);
        rig.touch.update(&mut rig.cx, |_, window, _| window.refresh()).unwrap();
        rig.ticks(3);
        assert_eq!(pins(&mut rig), 1.0);
        touch(&mut rig, &[point(90.0 + 180.0 * i as f32, 1704.0)]);
        let open = rig.touch.update(&mut rig.cx, |t, _, _| t.state.active_tab).unwrap();
        assert_eq!(open, Some(app));
    }
}

fn ball_map(rig: &mut Rig) -> Option<std::sync::Arc<RenderImage>> {
    let field = rig.touch.update(&mut rig.cx, |t, _, _| t.home.field().clone()).unwrap();
    field.read_with(&rig.cx, |f, _| f.shown.fuel.clone())
}

fn frames(rig: &mut Rig, n: usize) {
    for _ in 0..n {
        display_frame(rig);
    }
}

#[std::prelude::v1::test]
fn an_unchanged_ball_map_is_not_drawn_again() {
    let mut rig = home(Scenario::Teleop);
    frames(&mut rig, 60);
    let (before, map) = (rig.draws(), ball_map(&mut rig).expect("a map"));
    for _ in 0..10 {
        let same = rig.data.read_with(&rig.cx, |d, _| d.dash.fuel().unwrap().clone());
        rig.change(|d| d.put(Sample::Fuel(std::sync::Arc::new((*same).clone()))));
        assert_eq!(display_frame(&mut rig), 0, "a map at rest asks for no frames");
    }
    assert_eq!(rig.draws(), before);
    assert_eq!(ball_map(&mut rig).unwrap(), map);

    let mut other = rig.data.read_with(&rig.cx, |d, _| (**d.dash.fuel().unwrap()).clone());
    other.balls_20th.rotate_right(1);
    rig.change(|d| d.put(Sample::Fuel(std::sync::Arc::new(other))));
    assert!(rig.draws() > before);
    assert_ne!(ball_map(&mut rig).unwrap(), map);
    frames(&mut rig, 60);
    assert_eq!(display_frame(&mut rig), 0);
}

#[std::prelude::v1::test]
fn an_old_or_unsupported_ball_map_fades_out() {
    let old = |d: &mut MockData| {
        d.clock.advance_s(0.6);
        d.put(Sample::Motion(at(2.0, 3.0)));
    };
    let unsupported = |d: &mut MockData| {
        d.robot.caps &= !dash_core::dash::wire::CAP_FUEL;
        d.connect_robot(true);
    };
    let lost = |d: &mut MockData| d.dash.set_connected(false);
    type Go = fn(&mut MockData);
    for (why, go) in [("old", old as Go), ("unsupported", unsupported), ("lost", lost)] {
        let mut rig = home(Scenario::Teleop);
        frames(&mut rig, 60);
        assert!(ball_map(&mut rig).is_some());
        rig.change(go);
        assert!(ball_map(&mut rig).is_some(), "{why}: not at once");
        frames(&mut rig, 30);
        assert!(ball_map(&mut rig).is_none(), "{why}");
        frames(&mut rig, 30);
        assert_eq!(display_frame(&mut rig), 0, "{why}");
    }
}

#[std::prelude::v1::test]
fn a_ball_map_that_runs_out_beside_a_silent_robot_fades_and_the_screen_rests() {
    let mut rig = home(Scenario::Teleop);
    rig.change(|d| {
        let map = d.dash.fuel().unwrap().clone();
        d.clock.advance_s(0.6);
        d.put(Sample::Fuel(map));
        assert_eq!(d.dash.link(), Link::Stale);
    });
    rest(&mut rig);
    assert!(ball_map(&mut rig).is_some());
    let pass = |rig: &mut Rig, s: f64| {
        rig.data.update(&mut rig.cx, |d, cx| {
            d.clock.advance_s(s);
            if d.refresh_drive() {
                cx.notify();
            }
        });
        rig.cx.run_until_parked();
    };
    let before = rig.draws();
    pass(&mut rig, 0.49);
    assert_eq!((display_frame(&mut rig), rig.draws()), (0, before));
    pass(&mut rig, 0.02);
    assert!(ball_map(&mut rig).is_some(), "not at once");
    frames(&mut rig, 60);
    assert!(ball_map(&mut rig).is_none());
    let faded = rig.draws();
    assert!(faded > before);
    for _ in 0..10 {
        pass(&mut rig, 0.016);
        assert_eq!(display_frame(&mut rig), 0);
    }
    assert_eq!(rig.draws(), faded);
}

#[std::prelude::v1::test]
fn the_ball_map_turns_with_the_field() {
    let mut rig = home(Scenario::Teleop);
    frames(&mut rig, 60);
    let blue = ball_map(&mut rig).unwrap();
    change_at_rest(&mut rig, |d| d.put_alliance(Some(true)));
    assert_eq!(bottom(&mut rig), Alliance::Red);
    let red = ball_map(&mut rig).unwrap();
    let pixels = |p: &RenderImage| p.as_bytes(0).unwrap().as_chunks::<4>().0.to_vec();
    let mut turned = pixels(&blue);
    turned.reverse();
    assert!(pixels(&red) == turned);
}
