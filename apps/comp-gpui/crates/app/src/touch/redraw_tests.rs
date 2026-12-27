use std::time::Duration;

use dash_core::dash::wire::{DashClock, DashMotion, Period};
use dash_core::dash::{DriveState, Sample};
use dash_core::nt;
use gpui_kit::*;

use super::{SettingsPage, TabId, TouchScreen, TouchStart};
use crate::autos::{self, AutoService};
use crate::mock::{MockData, Scenario, lost_diagnostics};
use crate::theme::TOUCH_DESIGN;
use crate::updates::Blocker;

struct Rig {
    cx: TestAppContext,
    data: Entity<MockData>,
    touch: WindowHandle<TouchScreen>,
}

impl Rig {
    fn new(scenario: Scenario, tab: Option<TabId>, page: SettingsPage) -> Self {
        let mut cx = TestAppContext::single();
        let data = cx.update(|cx| {
            gpui_kit::base::init(cx);
            crate::widgets::init_text_input(cx);
            crate::input::init(cx);
            let data = cx.new(|_| MockData::new(scenario));
            autos::init(data.clone(), None, cx);
            data
        });
        let start = TouchStart { tab, settings_page: page, ..Default::default() };
        let touch = cx.open_window(TOUCH_DESIGN.map(px), {
            let data = data.clone();
            |_, cx| TouchScreen::new(data, start, cx)
        });
        let mut rig = Self { cx, data, touch };
        rig.settle();
        rig
    }

    fn all(scenario: Scenario) -> Vec<(&'static str, Self)> {
        vec![
            ("home", Self::new(scenario, None, SettingsPage::Connection)),
            ("auto", Self::new(scenario, Some(TabId::Auto), SettingsPage::Connection)),
            ("connection", Self::new(scenario, Some(TabId::Settings), SettingsPage::Connection)),
            ("visual", Self::new(scenario, Some(TabId::Settings), SettingsPage::Visual)),
            ("updates", Self::new(scenario, Some(TabId::Settings), SettingsPage::Updates)),
        ]
    }

    fn settle(&mut self) {
        for _ in 0..5 {
            self.ticks(1);
        }
    }

    fn ticks(&mut self, n: usize) {
        for _ in 0..n {
            self.cx.executor().advance_clock(Duration::from_millis(20));
            self.cx.run_until_parked();
        }
    }

    fn draws(&mut self) -> usize {
        self.touch.update(&mut self.cx, |t, _, _| t.draws).unwrap()
    }

    fn change(&mut self, f: impl FnOnce(&mut MockData)) {
        self.data.update(&mut self.cx, |d, cx| {
            f(d);
            d.refresh_drive();
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    fn drive_around(&mut self, steps: usize) {
        for i in 0..steps {
            self.change(|d| {
                d.clock.advance_s(0.016);
                let x = 2.0 + 0.05 * i as f32;
                d.put(Sample::Motion(at(x, 3.0)));
                d.put(Sample::Path(vec![[x, 3.0], [x + 1.0, 3.0]]));
            });
            self.ticks(1);
        }
    }

    #[track_caller]
    fn redraws(&mut self, what: &str, f: impl FnOnce(&mut MockData)) {
        let before = self.draws();
        self.change(f);
        self.ticks(2);
        assert!(self.draws() > before, "{what} is not drawn");
        let settled = self.draws();
        self.drive_around(5);
        assert_eq!(self.draws(), settled, "still drawing after {what}");
    }

    fn service<R>(&mut self, f: impl FnOnce(&mut AutoService, &mut Context<AutoService>) -> R) -> R {
        let r = self.cx.update(|cx| autos::service(cx).update(cx, f));
        self.cx.run_until_parked();
        r
    }
}

fn at(x: f32, y: f32) -> DashMotion {
    DashMotion { x, y, localized: true, ..Default::default() }
}

#[std::prelude::v1::test]
fn motion_alone_draws_nothing() {
    for (tab, mut rig) in Rig::all(Scenario::Teleop) {
        let before = rig.draws();
        assert!(before > 0);
        rig.drive_around(60);
        assert_eq!(rig.draws(), before, "{tab}");
    }
}

#[std::prelude::v1::test]
fn a_lost_link_and_a_reconnect_are_drawn_on_every_tab() {
    for (tab, mut rig) in Rig::all(Scenario::Teleop) {
        let ready = rig.data.update(&mut rig.cx, |d, _| d.nt.clone());
        rig.redraws(&format!("{tab}: disconnect"), |d| {
            d.dash.set_connected(false);
            d.nt = lost_diagnostics(&d.nt);
        });
        rig.redraws(&format!("{tab}: reconnect"), |d| {
            d.connect_robot(true);
            d.put_drive(DriveState::Human);
            d.put(Sample::Motion(at(2.0, 3.0)));
            d.nt = ready;
        });
    }
}

#[std::prelude::v1::test]
fn the_settings_pages_draw_each_shown_field() {
    let mut home = Rig::new(Scenario::PreMatch, None, SettingsPage::Connection);
    let settings = |page| Rig::new(Scenario::PreMatch, Some(TabId::Settings), page);
    let mut connection = settings(SettingsPage::Connection);
    let mut visual = settings(SettingsPage::Visual);
    let mut updates = settings(SettingsPage::Updates);

    connection.redraws("the saved host", |d| d.connection.nt.host = "10.0.0.9".into());
    connection.redraws("the round trip", |d| d.nt.rtt_us = 9_900);
    connection.redraws("the client state", |d| d.nt.state = nt::State::Syncing);
    connection.redraws("the reconnects", |d| d.nt.manual_reconnects += 1);
    connection.redraws("the last close", |d| d.nt.last_close = "server closed".into());
    visual.redraws("the render scale", |d| d.visual.render_scale = 0.5);
    visual.redraws("the round trip", |d| d.nt.rtt_us = 9_900);
    updates.redraws("enabling", |d| d.put_drive(DriveState::Human));
    updates.redraws("disabling", |d| d.put_drive(DriveState::Parked));
    updates.redraws("the match clock", |d| {
        d.put(Sample::Clock(DashClock { period: Period::Teleop, running: false, remaining_s: 9 }))
    });
    let blocker = updates.touch.update(&mut updates.cx, |t, _, _| t.shown.blocker).unwrap();
    assert_eq!(blocker, Some(Blocker::MatchInProgress));

    let before = home.draws();
    home.change(|d| d.nt.rtt_us = 9_900);
    assert_eq!(home.draws(), before, "the home screen shows no round trip");
    home.touch
        .update(&mut home.cx, |t, _, cx| {
            assert!(t.shown.link.contains("9.9 ms"));
            t.update_state(cx, |s| s.switch_tab(TabId::Settings));
        })
        .unwrap();
}

#[std::prelude::v1::test]
fn the_auto_tab_draws_each_shown_field() {
    let mut rig = Rig::new(Scenario::PreMatch, Some(TabId::Auto), SettingsPage::Connection);
    rig.change(|d| d.put(Sample::Motion(at(2.0, 3.0))));
    let parked = |d: &mut MockData| d.put_drive(DriveState::Parked);
    let red = |d: &mut MockData| {
        d.put(Sample::State(dash_core::dash::wire::DashState {
            drive: dash_core::dash::wire::Drive::Known(DriveState::Human),
            is_red: Some(true),
        }))
    };
    rig.redraws("enabling", |d| d.put_drive(DriveState::Human));
    rig.redraws("the alliance", red);
    rig.redraws("the robot's auto", |d| d.put(Sample::AutoSelected("Stay And Shoot".into())));
    let many: Vec<String> = (0..200).map(|i| format!("Robot Only {i}")).collect();
    rig.redraws("the robot's list", |d| d.put(Sample::AutoOptions(many.clone())));
    let listed = rig.service(|s, _| s.read(|sel, m, _| sel.robot_only_names(m)));
    assert_eq!(listed, many);
    let live = rig.draws();
    rig.change(|d| d.clock.advance_s(2.0));
    let stale = rig.draws();
    assert!(stale > live, "stale data is not drawn");
    rig.redraws("live data", |d| d.put(Sample::Motion(at(2.0, 3.0))));
    rig.redraws("a robot reboot", |d| {
        d.robot.boot_id += 1;
        d.robot.selected = "Ball Shooter Right".into();
        d.connect_robot(true);
        d.put(Sample::Motion(at(2.0, 3.0)));
    });
    let active = rig.service(|s, _| s.read(|sel, m, _| sel.active_name(m)));
    assert_eq!(active, "Ball Shooter Right");

    let before = rig.draws();
    rig.change(parked);
    rig.ticks(2);
    assert!(rig.draws() > before, "disabling is not drawn");
}

#[std::prelude::v1::test]
fn a_selection_is_drawn_from_tap_to_answer() {
    let mut rig = Rig::new(Scenario::PreMatch, Some(TabId::Auto), SettingsPage::Connection);
    let before = rig.draws();
    assert!(rig.service(|s, cx| s.select("Stay And Shoot", cx)));
    let sending = rig.draws();
    assert!(sending > before);
    std::thread::sleep(Duration::from_millis(270));
    rig.ticks(3);
    assert!(rig.draws() > sending);
    let confirmed = rig.service(|s, _| s.read(|sel, m, t| sel.status(m, t)));
    assert_eq!(
        confirmed,
        dash_core::dash::auto_select::Status::Confirmed("Stay And Shoot".into())
    );
}

#[std::prelude::v1::test]
fn the_start_check_follows_the_pose_before_the_match() {
    let mut rig = Rig::new(Scenario::PreMatch, Some(TabId::Auto), SettingsPage::Connection);
    let shown = |rig: &mut Rig| rig.service(|s, _| s.model.start_check(s.model.preview_name()).map(|c| c.text()));
    for x in [2.0, 2.5, 3.0] {
        let (before, was) = (rig.draws(), shown(&mut rig));
        rig.change(|d| d.put(Sample::Motion(at(x, 3.0))));
        rig.ticks(2);
        assert_ne!(shown(&mut rig), was);
        assert!(rig.draws() > before, "x = {x}");
    }
    let before = rig.draws();
    rig.change(|d| d.put(Sample::Motion(at(3.0001, 3.0))));
    rig.ticks(2);
    assert_eq!(rig.draws(), before, "the same text");
}

#[std::prelude::v1::test]
fn the_debug_overlay_draws_every_value_while_it_is_open() {
    let mut rig = Rig::new(Scenario::Teleop, None, SettingsPage::Connection);
    let id = rig.touch.window_id();
    let toggle = |rig: &mut Rig| {
        rig.cx.update(|cx| crate::debug_overlay::toggle(id, cx));
        rig.cx.run_until_parked();
    };
    let before = rig.draws();
    toggle(&mut rig);
    let open = rig.draws();
    assert!(open > before);
    rig.drive_around(10);
    assert!(rig.draws() >= open + 10);
    toggle(&mut rig);
    let closed = rig.draws();
    rig.drive_around(10);
    assert_eq!(rig.draws(), closed);
}

#[std::prelude::v1::test]
fn a_finger_resting_on_the_scrub_bar_keeps_the_preview() {
    let mut rig = Rig::new(Scenario::PreMatch, Some(TabId::Auto), SettingsPage::Connection);
    rig.service(|s, cx| {
        s.model.clock.begin_scrub();
        cx.notify();
    });
    for _ in 0..25 {
        std::thread::sleep(Duration::from_millis(20));
        rig.ticks(1);
    }
    assert!(rig.service(|s, _| s.model.clock.scrubbing));

    rig.touch
        .update(&mut rig.cx, |t, _, cx| t.update_state(cx, |s| s.go_home_immediate()))
        .unwrap();
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(20));
        rig.ticks(1);
    }
    assert!(!rig.service(|s, _| s.model.clock.scrubbing), "ends once the tab is gone");
}

#[std::prelude::v1::test]
fn ages_are_drawn_again_while_an_app_shows_them() {
    let mut rig = Rig::new(Scenario::Teleop, Some(TabId::Settings), SettingsPage::Updates);
    let before = rig.draws();
    rig.cx.executor().advance_clock(super::AGES_EVERY);
    rig.cx.run_until_parked();
    assert_eq!(rig.draws(), before + 1);
}
