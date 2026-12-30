//! Live robot data: feeds the `/dash` topics from NetworkTables into `MockData::dash`, the
//! model fixtures and replays fill too (`--nt-host` / `--nt-port`). Commands go out through [`NtLink`].

use std::cell::{Ref, RefCell, RefMut};
use std::rc::Rc;
use std::time::{Duration, Instant};

use dash_core::dash::{DashModel, RobotView, wire};
use dash_core::nt::{self, Clock, NtService, topics};

use gpui_kit::{App, Entity};

use crate::mock::MockData;
use crate::wake::Signal;

/// A timestamp further from the synced clock than this is not trusted (section 7): the value
/// counts as valid when it arrived.
const AHEAD_US: i64 = 50_000;
const BEHIND_US: i64 = 500_000;

/// When a value is valid for, on the NT clock: its server timestamp through time sync, or its
/// arrival without sync or with a timestamp that cannot be right. A ball map that seems too old is
/// taken as old: the server also sends the last one of a robot that no longer has any.
fn value_time(topic: &str, server_ts: i64, offset_us: Option<i64>, arrived_us: i64) -> i64 {
    let Some(offset) = offset_us else {
        return arrived_us;
    };
    let local = server_ts + offset;
    let age = arrived_us - local;
    if age >= -AHEAD_US && (age <= BEHIND_US || topic == wire::FUEL) {
        local.min(arrived_us)
    } else {
        arrived_us
    }
}

fn is_dash_topic(name: &str) -> bool {
    name.starts_with(wire::PREFIX) || name.starts_with(wire::SCHEMA_PREFIX)
}

/// The robot fields as they are before anything arrives.
fn blank(data: &mut MockData) {
    data.clock = dash_core::dash::Clock::new();
    data.dash = DashModel::new();
    data.drive = RobotView::default();
    data.nt = nt::Diagnostics::default();
}

/// The live connection: the auto selection sends its commands through it
/// (`MockData::nt_link`), [`NtSource`] pumps it.
#[derive(Clone)]
pub struct NtLink(Rc<RefCell<NtService>>);

impl NtLink {
    pub fn new(nt: NtService) -> Self {
        Self(Rc::new(RefCell::new(nt)))
    }

    pub fn borrow(&self) -> Ref<'_, NtService> {
        self.0.borrow()
    }

    pub fn borrow_mut(&self) -> RefMut<'_, NtService> {
        self.0.borrow_mut()
    }
}

impl std::fmt::Debug for NtLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NtLink")
    }
}

/// Longest between two updates while time alone can change what is shown.
const TICK: Duration = Duration::from_millis(16);
/// Shortest between two updates, so that a flood of packets cannot take over the UI thread.
const MIN_GAP: Duration = Duration::from_millis(2);

/// Connects, and updates `data` as soon as the network thread has something new.
pub fn install(data: &Entity<MockData>, host: Option<String>, port: Option<u16>, cx: &mut App) {
    let arrived = Signal::default();
    let notify = arrived.clone();
    let nt = nt::spawn(Clock::real(), move || notify.notify());
    let source = data.update(cx, |d, _| NtSource::start(d, nt, host, port));
    let source = Rc::new(RefCell::new(source));
    let on_settings = source.clone();
    cx.observe(data, move |data, cx| {
        on_settings.borrow_mut().sync_settings(data.read(cx));
    })
    .detach();
    let data = data.clone();
    cx.spawn(async move |cx| {
        loop {
            let ticked = Instant::now();
            let settled = data.update(cx, |d, cx| {
                if source.borrow_mut().tick(d) {
                    cx.notify();
                }
                d.settled()
            });
            arrived.notified_within((!settled).then_some(TICK), cx).await;
            if let Some(early) = MIN_GAP.checked_sub(ticked.elapsed()) {
                cx.background_executor().timer(early).await;
            }
        }
    })
    .detach();
}

pub struct NtSource {
    nt: NtLink,
    clock: Clock,
    host_override: Option<String>,
    port_override: Option<u16>,
    configured: Option<(String, u16, f64)>,
    subscribed: bool,
}

impl NtSource {
    /// Clears the fixture values and starts connecting. Overrides win over the
    /// saved connection settings, as Godot's `--nt-host` / `--nt-port` do.
    fn start(
        data: &mut MockData,
        nt: NtService,
        host_override: Option<String>,
        port_override: Option<u16>,
    ) -> Self {
        blank(data);
        let nt = NtLink::new(nt);
        data.nt_link = Some(nt.clone());
        let mut src = Self {
            nt,
            clock: Clock::real(),
            host_override,
            port_override,
            configured: None,
            subscribed: false,
        };
        src.sync_settings(data);
        if let Some((host, port, _)) = &src.configured {
            data.nt.host = host.clone();
            data.nt.port = *port;
        }
        src.nt.borrow().start();
        src
    }

    fn sync_settings(&mut self, data: &MockData) {
        let c = &data.connection;
        let host = self
            .host_override
            .clone()
            .unwrap_or_else(|| c.nt.host.trim().to_owned());
        let port = self.port_override.unwrap_or(c.nt.port);
        let want = (host, port, f64::from(c.reconnect_timeout_s));
        let nt = self.nt.borrow();
        if self.configured.as_ref() != Some(&want) {
            nt.configure(&want.0, want.1, want.2);
            self.configured = Some(want);
        }
        if !self.subscribed {
            nt.set_subscriptions(topics::subscription_groups());
            self.subscribed = true;
        }
    }

    /// Applies what arrived since the last call. Returns whether a screen
    /// needs to redraw.
    pub fn tick(&mut self, data: &mut MockData) -> bool {
        self.sync_settings(data);
        let nt_now = self.clock.now_us();
        let pumped = self.nt.borrow_mut().pump(nt_now);
        let model_now = data.now_us();
        data.dash.step(model_now);
        let mut changed = !pumped.is_empty();
        if changed {
            data.stirred = Instant::now();
        }
        for ready in pumped.connection {
            data.dash.set_connected(ready);
        }
        if let Some(t) = pumped.subscribed_server_us {
            data.dash.set_subscribed_at(t);
        }
        let nt = self.nt.borrow();
        let offset = nt.offset_us();
        let mut unpublished = pumped.unpublished.iter().peekable();
        for (i, v) in pumped.values.iter().enumerate() {
            while let Some(gone) = unpublished.next_if(|gone| gone.values_before <= i) {
                data.dash.unpublish(&gone.topic);
            }
            if !is_dash_topic(&v.name) {
                continue;
            }
            let at = model_now - (nt_now - value_time(&v.name, v.server_ts, offset, nt_now));
            data.dash
                .ingest_at(&v.name, &v.type_str, &v.value, at, v.server_ts);
        }
        for gone in unpublished {
            data.dash.unpublish(&gone.topic);
        }
        changed |= data.refresh_drive();
        changed |= write_diagnostics(data, nt.diagnostics());
        changed
    }
}

/// Copies the client's diagnostics; true when what the Settings tab shows
/// changed. Until the client thread first reports, the configured server
/// set by [`NtSource::start`] stays.
fn write_diagnostics(data: &mut MockData, d: &nt::Diagnostics) -> bool {
    if d.host.is_empty() {
        return false;
    }
    let changed = data.nt.rows() != d.rows();
    data.nt = d.clone();
    changed
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::mpsc::{self, Receiver, Sender};

    use dash_core::dash::wire::DashRobot;
    use dash_core::dash::{DashFuel, DriveState, FuelSource, PathShown};
    use dash_core::nt::client::{ClientEvent, TopicValue};
    use dash_core::nt::runner::{Command, Event};
    use dash_core::nt::{Diagnostics, NtValue, State};

    use super::*;

    struct Live {
        data: MockData,
        src: NtSource,
        cmds: Receiver<Command>,
        events: Sender<Vec<Event>>,
    }

    impl Live {
        fn new() -> Self {
            let (tx, cmds) = mpsc::channel();
            let (events, ev_rx) = mpsc::channel();
            let mut data = MockData::new(crate::mock::Scenario::PreMatch);
            let src = NtSource::start(&mut data, NtService::new(tx, ev_rx), None, None);
            Self {
                data,
                src,
                cmds,
                events,
            }
        }

        fn sent(&self) -> Vec<Command> {
            self.cmds.try_iter().collect()
        }

        fn deliver(&mut self, events: Vec<Event>) -> bool {
            self.events.send(events).unwrap();
            self.src.tick(&mut self.data)
        }

        fn set_state(&mut self, state: State) {
            let previous = self.src.nt.borrow().state();
            self.deliver(vec![Event::Client(ClientEvent::State { state, previous })]);
        }

        fn values(&mut self, sent: &[(&str, &str, NtValue)]) {
            self.deliver(vec![values(sent)]);
        }
    }

    fn values(values: &[(&str, &str, NtValue)]) -> Event {
        let values = values
            .iter()
            .map(|(name, type_str, value)| TopicValue {
                name: Arc::from(*name),
                type_str: Arc::from(*type_str),
                value: value.clone(),
                server_ts: 1,
            })
            .collect();
        Event::Client(ClientEvent::Values(values))
    }

    #[test]
    fn connecting_publishes_nothing_to_the_robot() {
        let mut l = Live::new();
        for state in [State::Ready, State::Backoff, State::Ready] {
            l.set_state(state);
        }
        assert!(
            !l.sent().iter().any(|c| matches!(c, Command::Send { .. })),
            "nothing is sent on a connect"
        );
    }

    #[test]
    fn the_loops_rest_only_after_a_quiet_live_robot() {
        let ago = Instant::now().checked_sub(Duration::from_secs(4)).unwrap();
        let mut l = Live::new();
        assert!(!l.data.settled());
        l.data.stirred = ago;
        assert!(l.data.settled());
        l.set_state(State::Ready);
        assert!(!l.data.settled(), "a connection stirs it");
        l.data.stirred = ago;
        l.values(&[(wire::STATE, "struct:DashState", NtValue::Raw(vec![5, 2]))]);
        assert!(!l.data.settled(), "a value stirs it");
        l.values(&[
            (wire::HELLO, "int[]", NtValue::IntArray(vec![1, 0, 2027, 0, 9, 1])),
            (wire::CLOCK, "struct:DashClock", NtValue::Raw(vec![2, 1, 0x87, 0])),
        ]);
        l.set_state(State::Backoff);
        l.data.stirred = ago;
        let now = l.data.now_us();
        l.data.dash.step(now + 5_000_000);
        assert!(!l.data.settled(), "the clock runs down through a link loss");
        l.data.dash.step(now + 200_000_000);
        assert!(l.data.settled());
        let mut mock = MockData::new(crate::mock::Scenario::Teleop);
        mock.stirred = ago;
        assert!(!mock.settled(), "the mock robot needs its ticks");
    }

    #[test]
    fn going_live_drops_the_fixture_robot() {
        let l = Live::new();
        assert_eq!(l.data.dash.drive_state(), None);
        assert_eq!(l.data.dash.auto_selected(), None);
    }

    #[test]
    fn a_real_connection_never_shows_the_fixtures_ball_map() {
        let (tx, _cmds) = mpsc::channel();
        let (_events, ev_rx) = mpsc::channel();
        let mut data = MockData::new(crate::mock::Scenario::Teleop);
        assert!(data.dash.fuel().is_some());
        let _src = NtSource::start(&mut data, NtService::new(tx, ev_rx), None, None);
        data.dash.set_connected(true);
        let hello = NtValue::IntArray(vec![1, 3, 2027, 0, 9, wire::CAP_FUEL]);
        let now = data.now_us();
        data.dash.ingest(wire::HELLO, "int[]", &hello, now);
        std::thread::sleep(Duration::from_millis(250));
        assert!(!data.run_mock_robot());
        assert!(data.dash.fuel().is_none());
    }

    #[test]
    fn subscribes_to_the_dash_topics_only() {
        let l = Live::new();
        let subscribed: Vec<String> = l
            .sent()
            .into_iter()
            .filter_map(|c| match c {
                Command::Subscribe(groups) => Some(groups),
                _ => None,
            })
            .flatten()
            .flat_map(|g| g.topics)
            .collect();
        assert!(subscribed.contains(&wire::STATE.to_string()));
        assert!(
            subscribed.iter().all(|t| is_dash_topic(t)),
            "{subscribed:?}"
        );
    }

    #[test]
    fn dash_values_reach_the_model_and_others_are_ignored() {
        let mut l = Live::new();
        l.set_state(State::Ready);
        l.values(&[
            (
                wire::HELLO,
                "int[]",
                NtValue::IntArray(vec![1, 0, 2027, 0, 9, 1]),
            ),
            (wire::STATE, "struct:DashState", NtValue::Raw(vec![5, 2])),
            ("/FMSInfo/FMSControlData", "int", NtValue::Int(0x38)),
        ]);
        assert_eq!(l.data.drive.state, Some(DriveState::Fsd));
        assert_eq!(l.data.drive.is_red, Some(false));
        assert!(l.data.dash.has_fsd());
        l.set_state(State::Backoff);
        assert!(!l.data.nt_connected());
        assert_eq!(
            l.data.drive.state,
            Some(DriveState::Fsd),
            "held through link loss"
        );
    }

    #[test]
    fn going_stale_is_a_change_whether_or_not_the_robot_knows_where_it_is() {
        for localized in [0, 1] {
            let mut l = Live::new();
            l.data.clock = dash_core::dash::Clock::frozen(10_000_000);
            l.set_state(State::Ready);
            let mut motion = vec![0; 25];
            motion[24] = localized;
            l.values(&[
                (wire::HELLO, "int[]", NtValue::IntArray(vec![1, 0, 2027, 0, 9, 1])),
                (wire::STATE, "struct:DashState", NtValue::Raw(vec![5, 2])),
                (wire::MOTION, "struct:DashMotion", NtValue::Raw(motion)),
            ]);
            assert!(l.data.dash.is_live());
            l.data.clock.advance_s(0.4);
            assert!(!l.src.tick(&mut l.data));
            l.data.clock.advance_s(0.1);
            assert!(l.src.tick(&mut l.data), "localized {localized}");
            assert!(!l.src.tick(&mut l.data));
        }
    }

    #[test]
    fn a_reconnect_between_two_ticks_drops_the_old_connections_autos() {
        let mut l = Live::new();
        let hello = |boot_id| {
            (
                wire::HELLO,
                "int[]",
                NtValue::IntArray(vec![1, 0, 2027, 0, boot_id, 1]),
            )
        };
        l.set_state(State::Ready);
        l.values(&[
            hello(9),
            (
                wire::AUTO_OPTIONS,
                "string[]",
                NtValue::StringArray(vec!["Old".into()]),
            ),
            (wire::AUTO_SELECTED, "string", NtValue::String("Old".into())),
        ]);
        assert!(l.data.dash.auto_live() && l.data.dash.auto_selected_live());

        for (state, previous) in [
            (State::Connecting, State::Ready),
            (State::Syncing, State::Connecting),
            (State::Ready, State::Syncing),
        ] {
            l.events
                .send(vec![Event::Client(ClientEvent::State { state, previous })])
                .unwrap();
        }
        l.values(&[hello(10)]);
        assert!(l.data.dash.hello().is_some());
        assert!(!l.data.dash.auto_live());
        assert!(!l.data.dash.auto_selected_live());
    }

    #[test]
    fn an_old_ball_map_the_server_kept_is_not_shown() {
        for (age_us, shown) in [(100_000, true), (499_000, true), (700_000, false), (60_000_000, false)] {
            let mut l = Live::new();
            l.set_state(State::Ready);
            let now = l.src.clock.now_us();
            let synced = Diagnostics { rtt_us: 100, offset_us: now - age_us - 1, ..Default::default() };
            l.deliver(vec![Event::Diagnostics(Box::new(synced))]);
            l.data.clock = dash_core::dash::Clock::frozen(100_000_000);
            l.src.clock = Clock::manual(now);
            l.values(&[
                (wire::HELLO, "int[]", NtValue::IntArray(vec![1, 3, 2027, 0, 9, wire::CAP_FUEL])),
                ball_map(7),
            ]);
            assert_eq!(l.data.dash.fuel().is_some(), shown, "{age_us} us old");
        }
        let long_ago = value_time(wire::ROBOTS, 5_000_000, Some(0), 9_000_000);
        assert_eq!(long_ago, 9_000_000, "other topics count from their arrival");
    }

    fn ball_map(balls_20th: u8) -> (&'static str, &'static str, NtValue) {
        let mut map = DashFuel::unseen(FuelSource::SimulatedCameras);
        map.balls_20th[0] = balls_20th;
        (wire::FUEL, "struct:DashFuel", NtValue::Raw(map.encode()))
    }

    #[test]
    fn a_topic_that_goes_and_comes_back_between_two_ticks_is_there() {
        let gone = |topic: &str| Event::Client(ClientEvent::Unannounced { name: topic.into(), id: 1 });
        let path = |x| (wire::PATH, "struct:DashPathPoint[]", NtValue::Raw(wire::encode_path(&[[x, 1.0]])));
        let mut l = Live::new();
        l.src.clock = Clock::manual(60_000_000);
        l.set_state(State::Ready);
        l.values(&[(wire::HELLO, "int[]", NtValue::IntArray(vec![1, 3, 2027, 0, 9, wire::CAP_FUEL]))]);
        l.events.send(vec![values(&[ball_map(7), path(1.0)]), gone(wire::FUEL), gone(wire::PATH)]).unwrap();
        l.deliver(vec![values(&[ball_map(9), path(3.0)])]);
        assert_eq!(l.data.dash.fuel().unwrap().balls_20th[0], 9);
        assert_eq!(l.data.dash.path().unwrap().value, [[3.0, 1.0]]);
        l.deliver(vec![values(&[ball_map(11)]), gone(wire::FUEL)]);
        assert!(l.data.dash.fuel().is_none());
    }

    #[test]
    fn a_value_whose_topic_went_before_the_hello_is_not_shown() {
        for gone in [false, true] {
            let mut l = Live::new();
            l.data.clock = dash_core::dash::Clock::frozen(10_000_000);
            l.set_state(State::Ready);
            let seen = DashRobot { id: 1, x_cm: 500, y_cm: 300, ..Default::default() };
            l.events
                .send(vec![values(&[
                    (wire::PATH, "struct:DashPathPoint[]", NtValue::Raw(wire::encode_path(&[[1.0, 1.0], [2.0, 1.0]]))),
                    (wire::ROBOTS, "struct:DashRobot[]", NtValue::Raw(wire::encode_robots(&[seen]))),
                    ball_map(7),
                ])])
                .unwrap();
            if gone {
                let left = [wire::PATH, wire::ROBOTS, wire::FUEL];
                let left = left.map(|topic| Event::Client(ClientEvent::Unannounced { name: topic.into(), id: 1 }));
                l.events.send(left.into()).unwrap();
            }
            let caps = wire::CAP_FSD | wire::CAP_ROBOTS | wire::CAP_FUEL;
            l.values(&[
                (wire::HELLO, "int[]", NtValue::IntArray(vec![1, 3, 2027, 0, 9, caps])),
                (wire::STATE, "struct:DashState", NtValue::Raw(vec![5, 2])),
                (wire::MOTION, "struct:DashMotion", NtValue::Raw(vec![0; 25])),
            ]);
            assert_eq!(l.data.drive.state, Some(DriveState::Fsd));
            let dash = &l.data.dash;
            let shown = (dash.path_shown() != PathShown::Nothing, dash.robots().robots.len(), dash.fuel().is_some());
            assert_eq!(shown, if gone { (false, 0, false) } else { (true, 1, true) });
        }
    }

    #[test]
    fn a_ball_map_that_runs_out_is_one_change() {
        let mut l = Live::new();
        l.data.clock = dash_core::dash::Clock::frozen(10_000_000);
        l.set_state(State::Ready);
        l.values(&[
            (wire::HELLO, "int[]", NtValue::IntArray(vec![1, 3, 2027, 0, 9, wire::CAP_FUEL])),
            ball_map(7),
        ]);
        l.data.clock.advance_s(0.49);
        assert!(!l.src.tick(&mut l.data));
        l.data.clock.advance_s(0.02);
        assert!(l.src.tick(&mut l.data));
        assert!(l.data.dash.fuel().is_none() && !l.data.settled());
        for _ in 0..10 {
            l.data.clock.advance_s(0.016);
            assert!(!l.src.tick(&mut l.data));
        }
    }

    #[test]
    fn timestamps_go_through_time_sync_unless_they_cannot_be_right() {
        assert_eq!(value_time(wire::MOTION, 5_000_000, None, 9_000_000), 9_000_000);
        assert_eq!(value_time(wire::MOTION, 5_000_000, Some(3_980_000), 9_000_000), 8_980_000);
        assert_eq!(
            value_time(wire::MOTION, 5_000_000, Some(4_010_000), 9_000_000),
            9_000_000,
            "ahead, within 50 ms"
        );
        assert_eq!(
            value_time(wire::MOTION, 5_000_000, Some(4_100_000), 9_000_000),
            9_000_000,
            "too far ahead"
        );
        assert_eq!(
            value_time(wire::MOTION, 5_000, Some(0), 9_000_000),
            9_000_000,
            "microseconds read as nanoseconds"
        );
    }

    #[test]
    fn reconnect_is_an_explicit_request() {
        let mut l = Live::new();
        l.sent();
        l.data.request_reconnect();
        assert_eq!(l.sent(), [Command::Reconnect]);
        l.src.tick(&mut l.data);
        assert!(
            !l.sent().contains(&Command::Reconnect),
            "sent once, not on later ticks"
        );
    }

    #[test]
    fn diagnostics_follow_the_client() {
        let mut l = Live::new();
        assert_eq!(
            l.data.nt.rows()[2],
            ("Server", "10.47.65.2:5810".to_string()),
            "configured server before any report"
        );
        let d = Diagnostics {
            state: State::Backoff,
            host: "127.0.0.1".into(),
            port: 5821,
            attempt: 2,
            backoff_left_s: 0.3,
            rtt_us: -1,
            reconnects: 1,
            manual_reconnects: 1,
            last_close: "server closed".into(),
            ..Default::default()
        };
        assert!(l.deliver(vec![Event::Diagnostics(Box::new(d.clone()))]));
        assert_eq!(
            l.data
                .nt
                .rows()
                .into_iter()
                .map(|(_, v)| v)
                .collect::<Vec<_>>(),
            [
                "BACKOFF",
                "Attempt 2 failed, retrying in 0.3 s",
                "127.0.0.1:5821",
                "--",
                "1 (manual 1)",
                "server closed"
            ]
        );
        let busier = Diagnostics {
            values_total: 99,
            ..d
        };
        assert!(
            !l.deliver(vec![Event::Diagnostics(Box::new(busier))]),
            "no redraw for unshown fields"
        );
    }
}
