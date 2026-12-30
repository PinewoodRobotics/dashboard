//! The UI thread's view of NetworkTables (services/nt_service.gd): a per-topic cache with live
//! flags, the connection state and diagnostics, fed by `pump` from the client thread's events,
//! and the one way to send: [`NtService::send_event`].

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::time::Instant;

use super::client::{ClientEvent, Diagnostics, State, TopicValue};
use super::clock::Clock;
use super::protocol::{self, NtValue};
use super::runner::{Command, Event};
use super::topics::SubscriptionGroup;
use crate::dash::command::CmdSink;
use crate::dash::wire;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub value: Option<NtValue>,
    pub type_str: Arc<str>,
    pub server_ts: i64,
    pub local_ts: i64,
    /// Delivered a value on the current connection.
    pub fresh: bool,
    pub updates: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unpublished {
    pub topic: String,
    /// How many of the `values` came before it: later ones are from a new publisher.
    pub values_before: usize,
}

/// What one `pump` brought in. Apply `connection` first: the rest, in arrival order, is only
/// from the newest connection.
#[derive(Debug, Default)]
pub struct Pumped {
    pub values: Vec<TopicValue>,
    /// Topics the server unannounced: their publisher went away.
    pub unpublished: Vec<Unpublished>,
    /// Every time READY was entered (true) or left (false).
    pub connection: Vec<bool>,
    /// The synced server time at which the current connection last subscribed.
    pub subscribed_server_us: Option<i64>,
    /// The client thread has exited.
    pub closed: bool,
}

impl Pumped {
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
            && self.unpublished.is_empty()
            && self.connection.is_empty()
            && self.subscribed_server_us.is_none()
    }
}

pub struct NtService {
    tx: Sender<Command>,
    rx: Receiver<Vec<Event>>,
    cache: HashMap<Arc<str>, Entry>,
    state: State,
    ready: bool,
    diagnostics: Diagnostics,
    newest_cmd_us: Option<i64>,
    /// Publishes are refused (a spectator dashboard).
    pub read_only: bool,
}

impl NtService {
    pub fn new(tx: Sender<Command>, rx: Receiver<Vec<Event>>) -> Self {
        Self {
            tx,
            rx,
            cache: HashMap::new(),
            state: State::Idle,
            ready: false,
            diagnostics: Diagnostics { rtt_us: -1, ..Default::default() },
            newest_cmd_us: None,
            read_only: false,
        }
    }

    fn send(&self, cmd: Command) {
        let _ = self.tx.send(cmd);
    }

    /// A host, port or timeout change drops the old socket and opens a new
    /// one at once.
    pub fn configure(&self, host: &str, port: u16, timeout_s: f64) {
        self.send(Command::Configure {
            host: host.into(),
            port,
            timeout_s,
        });
    }

    pub fn start(&self) {
        self.send(Command::Start);
    }

    pub fn stop(&self) {
        self.send(Command::Stop);
    }

    pub fn reconnect(&self) {
        self.send(Command::Reconnect);
    }

    pub fn set_subscriptions(&self, groups: Vec<SubscriptionGroup>) {
        self.send(Command::Subscribe(groups));
    }

    /// Applies everything the client thread has sent since the last call.
    pub fn pump(&mut self, now_us: i64) -> Pumped {
        let mut out = Pumped::default();
        loop {
            let batch = match self.rx.try_recv() {
                Ok(b) => b,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    out.closed = true;
                    break;
                }
            };
            for ev in batch {
                match ev {
                    Event::Diagnostics(d) => self.diagnostics = *d,
                    Event::Client(ClientEvent::State { state, .. }) => {
                        self.state = state;
                        if !matches!(state, State::Ready | State::Syncing) {
                            self.cache.values_mut().for_each(|e| e.fresh = false);
                            out.values.clear();
                            out.unpublished.clear();
                            out.subscribed_server_us = None;
                            self.newest_cmd_us = None;
                        }
                        let ready = state == State::Ready;
                        if ready != self.ready {
                            self.ready = ready;
                            out.connection.push(ready);
                        }
                    }
                    Event::Client(ClientEvent::Announced { name, type_str }) => {
                        self.slot(&name).type_str = type_str;
                    }
                    Event::Client(ClientEvent::Values(values)) => {
                        for v in values {
                            self.note_cmd(&v.name, v.server_ts);
                            let e = self.slot(&v.name);
                            e.value = Some(v.value.clone());
                            e.type_str = v.type_str.clone();
                            e.server_ts = v.server_ts;
                            e.local_ts = now_us;
                            e.updates += 1;
                            e.fresh = true;
                            out.values.push(v);
                        }
                    }
                    Event::Client(ClientEvent::Sent { name, server_ts }) => {
                        self.note_cmd(&name, server_ts)
                    }
                    Event::Client(ClientEvent::Subscribed { server_us }) => {
                        out.subscribed_server_us = Some(server_us)
                    }
                    Event::Client(ClientEvent::Unannounced { name, .. }) => {
                        out.unpublished.push(Unpublished {
                            topic: name,
                            values_before: out.values.len(),
                        })
                    }
                    Event::Client(_) => {}
                }
            }
        }
        out
    }

    fn note_cmd(&mut self, topic: &str, server_ts: i64) {
        if topic == wire::CMD {
            self.newest_cmd_us = self.newest_cmd_us.max(Some(server_ts));
        }
    }

    fn slot(&mut self, name: &Arc<str>) -> &mut Entry {
        self.cache.entry(name.clone()).or_insert_with(|| Entry {
            value: None,
            type_str: "".into(),
            server_ts: 0,
            local_ts: 0,
            fresh: false,
            updates: 0,
        })
    }

    pub fn is_ready(&self) -> bool {
        self.ready
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn diagnostics(&self) -> &Diagnostics {
        &self.diagnostics
    }

    /// Latest value, kept (stale) while disconnected.
    pub fn get(&self, topic: &str) -> Option<&NtValue> {
        self.cache.get(topic).and_then(|e| e.value.as_ref())
    }

    pub fn has_value(&self, topic: &str) -> bool {
        self.get(topic).is_some()
    }

    /// Connected and the topic delivered a value on this connection.
    pub fn is_live(&self, topic: &str) -> bool {
        self.ready && self.cache.get(topic).is_some_and(|e| e.fresh)
    }

    pub fn entry(&self, topic: &str) -> Option<&Entry> {
        self.cache.get(topic)
    }

    pub fn topic_names(&self) -> impl Iterator<Item = &str> {
        self.cache.keys().map(|k| &**k)
    }

    /// A value sent once, now, and never again: not after a reconnect either. False when
    /// read-only, not connected, or the value does not fit the type.
    pub fn send_event(
        &mut self,
        topic: &str,
        type_str: &str,
        value: NtValue,
        send_by: Option<Instant>,
        stamp_us: Option<i64>,
    ) -> bool {
        if self.read_only || !self.ready || !protocol::is_publishable(&value, type_str) {
            return false;
        }
        self.send(Command::Send {
            topic: topic.into(),
            type_str: type_str.into(),
            value,
            send_by,
            stamp_us,
        });
        true
    }

    /// The NT clock's offset to the server's, `local - server`, once time sync has a sample.
    pub fn offset_us(&self) -> Option<i64> {
        (self.diagnostics.rtt_us >= 0).then_some(self.diagnostics.offset_us)
    }

    /// The server's clock at `at`, once time sync has a sample.
    pub fn server_us_at(&self, at: Instant) -> Option<i64> {
        self.offset_us().map(|offset| Clock::real().us_at(at) - offset)
    }
}

impl Drop for NtService {
    fn drop(&mut self) {
        self.send(Command::Shutdown);
    }
}

impl CmdSink for NtService {
    fn send_cmd(&mut self, value: Vec<String>, send_by: Option<Instant>) -> bool {
        self.send_event(wire::CMD, wire::CMD_TYPE, NtValue::StringArray(value), send_by, None)
    }

    fn send_cmd_as_of(&mut self, value: Vec<String>, stamp_us: i64) -> bool {
        self.send_event(wire::CMD, wire::CMD_TYPE, NtValue::StringArray(value), None, Some(stamp_us))
    }

    fn newest_cmd_us(&self) -> Option<i64> {
        self.newest_cmd_us
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::mpsc;
    use std::time::Duration;

    use serde_json::json;

    use super::super::client::Nt4Client;
    use super::super::clock::Clock;
    use super::super::msgpack::MsgValue as M;
    use super::super::runner::Driver;
    use super::super::transport::FakeTransport;
    use super::*;

    fn f(id: i64, ts: i64, t: i64, v: M) -> M {
        M::Array(vec![M::Int(id), M::Int(ts), M::Int(t), v])
    }

    struct H {
        clock: Clock,
        driver: Driver,
        cmd_rx: mpsc::Receiver<Command>,
        ev_tx: mpsc::Sender<Vec<Event>>,
        nt: NtService,
        transports: Rc<RefCell<Vec<FakeTransport>>>,
        seen: Vec<TopicValue>,
        unpublished: Vec<String>,
        connection: Vec<bool>,
    }

    impl H {
        fn new() -> Self {
            let clock = Clock::manual(1_000_000);
            let transports: Rc<RefCell<Vec<FakeTransport>>> = Rc::default();
            let made = transports.clone();
            let client = Nt4Client::new(
                clock.clone(),
                Box::new(move |_| {
                    let t = FakeTransport::default();
                    made.borrow_mut().push(t.clone());
                    Box::new(t)
                }),
            );
            let (cmd_tx, cmd_rx) = mpsc::channel();
            let (ev_tx, ev_rx) = mpsc::channel();
            let nt = NtService::new(cmd_tx, ev_rx);
            nt.configure("127.0.0.1", 5810, 10.0);
            Self {
                clock,
                driver: Driver::new(client),
                cmd_rx,
                ev_tx,
                nt,
                transports,
                seen: Vec::new(),
                unpublished: Vec::new(),
                connection: Vec::new(),
            }
        }

        fn t(&self) -> FakeTransport {
            self.transports.borrow().last().unwrap().clone()
        }

        fn poll(&mut self) {
            while let Ok(cmd) = self.cmd_rx.try_recv() {
                self.driver.apply(cmd);
            }
            self.ev_tx.send(self.driver.step()).unwrap();
            let p = self.nt.pump(self.clock.now_us());
            self.seen.extend(p.values);
            self.unpublished
                .extend(p.unpublished.into_iter().map(|u| u.topic));
            self.connection.extend(p.connection);
        }

        fn connect(&mut self) {
            self.nt.start();
            self.poll();
            self.t().server_accept();
            self.poll();
            let probe = self.t().sent_frames()[0].clone();
            self.clock.advance_us(1000);
            self.t()
                .push_values(&[f(-1, 9_000_000, 2, probe[3].clone())]);
            self.t().push_messages(json!([
                {"method": "announce", "params": {"name": "/m/seq", "id": 1, "type": "int", "properties": {}}},
                {"method": "announce", "params": {"name": "/m/x", "id": 2, "type": "double", "properties": {}}},
            ]));
            self.poll();
        }
    }

    #[test]
    fn cache_and_live_flags() {
        let mut h = H::new();
        assert!(!h.nt.has_value("/m/x"));
        assert_eq!(h.nt.get("/m/x"), None, "nothing before any value");
        h.connect();
        assert!(h.nt.is_ready());
        h.t().push_values(&[
            f(1, 100, 2, M::Int(5)),
            f(2, 101, 1, M::Float(2.5)),
            f(2, 102, 2, M::Int(3)),
        ]);
        h.poll();
        assert_eq!(h.nt.get("/m/seq"), Some(&NtValue::Int(5)));
        assert_eq!(
            h.nt.get("/m/x"),
            Some(&NtValue::Double(3.0)),
            "latest value, coerced to double"
        );
        assert!(h.nt.is_live("/m/x"));
        let xs: Vec<_> = h
            .seen
            .iter()
            .filter(|v| &*v.name == "/m/x")
            .map(|v| v.value.clone())
            .collect();
        assert_eq!(
            xs,
            vec![NtValue::Double(2.5), NtValue::Double(3.0)],
            "one update per value"
        );
        let e = h.nt.entry("/m/x").unwrap();
        assert_eq!(e.server_ts, 102);
        assert_eq!(e.updates, 2);
        assert_eq!(&*e.type_str, "double");
        h.t().server_close();
        h.poll();
        assert!(!h.nt.is_ready());
        assert!(!h.nt.is_live("/m/x"), "stale after disconnect");
        assert_eq!(
            h.nt.get("/m/x"),
            Some(&NtValue::Double(3.0)),
            "last value kept while disconnected"
        );
    }

    #[test]
    fn an_instant_converts_to_the_servers_clock() {
        let mut h = H::new();
        let at = Instant::now();
        h.connect();
        let ahead = 9_000_000 - 1_000_500;
        let off = h.nt.server_us_at(at).unwrap() - (Clock::real().us_at(at) + ahead);
        assert!(off.abs() <= 5, "{off} us off");
    }

    #[test]
    fn no_time_sync_is_claimed_before_the_client_reports_one() {
        let mut h = H::new();
        assert_eq!((h.nt.offset_us(), h.nt.server_us_at(Instant::now())), (None, None));
        h.connect();
        assert!(h.nt.offset_us().is_some());
    }

    #[test]
    fn an_unannounced_topic_is_reported() {
        let mut h = H::new();
        h.connect();
        h.t()
            .push_messages(json!([{"method": "unannounce", "params": {"name": "/m/x", "id": 2}}]));
        h.poll();
        assert_eq!(h.unpublished, ["/m/x"]);
    }

    #[test]
    fn connection_signal() {
        let mut h = H::new();
        h.connect();
        h.t().server_close();
        h.poll();
        assert_eq!(h.connection, vec![true, false]);
    }

    #[test]
    fn a_reconnect_between_two_pumps_keeps_only_the_new_connections_values() {
        let (cmd_tx, _cmd_rx) = mpsc::channel();
        let (ev_tx, ev_rx) = mpsc::channel();
        let mut nt = NtService::new(cmd_tx, ev_rx);
        let state = |state, previous| Event::Client(ClientEvent::State { state, previous });
        let unannounced = || {
            Event::Client(ClientEvent::Unannounced {
                name: "/m/x".into(),
                id: 1,
            })
        };
        let value = |name: &str| {
            Event::Client(ClientEvent::Values(vec![TopicValue {
                name: name.into(),
                type_str: "int".into(),
                value: NtValue::Int(1),
                server_ts: 1,
            }]))
        };
        ev_tx
            .send(vec![state(State::Ready, State::Syncing)])
            .unwrap();
        assert_eq!(nt.pump(0).connection, [true]);

        ev_tx
            .send(vec![
                value("/m/old"),
                unannounced(),
                state(State::Connecting, State::Ready),
            ])
            .unwrap();
        ev_tx
            .send(vec![
                state(State::Syncing, State::Connecting),
                value("/m/never_ready"),
                unannounced(),
                state(State::Connecting, State::Syncing),
            ])
            .unwrap();
        ev_tx
            .send(vec![
                state(State::Syncing, State::Connecting),
                state(State::Ready, State::Syncing),
                Event::Client(ClientEvent::Subscribed { server_us: 7 }),
                value("/m/x"),
            ])
            .unwrap();
        let p = nt.pump(0);
        assert_eq!(p.connection, [false, true]);
        assert_eq!(
            p.values.iter().map(|v| &*v.name).collect::<Vec<_>>(),
            ["/m/x"]
        );
        assert!(p.unpublished.is_empty());
        assert_eq!(p.subscribed_server_us, Some(7));
        assert!(!nt.is_live("/m/old"));
        assert!(nt.is_live("/m/x"));
    }

    #[test]
    fn a_command_is_sent_once_and_never_after_a_reconnect() {
        let mut h = H::new();
        assert!(
            !h.nt.send_cmd(vec![
                "1".into(),
                "2".into(),
                "auto.select".into(),
                "A".into()
            ], None),
            "not connected"
        );
        h.connect();
        assert!(h.nt.send_cmd(vec![
            "1".into(),
            "3".into(),
            "auto.select".into(),
            "A".into()
        ], None));
        h.poll();
        let publishes: Vec<_> = h
            .t()
            .sent_messages()
            .into_iter()
            .filter(|m| m.method == "publish")
            .collect();
        assert_eq!(publishes.len(), 1);
        assert_eq!(publishes[0].str("name"), Some("/dash/cmd"));
        assert_eq!(publishes[0].str("type"), Some("string[]"));
        let values = |h: &H| -> Vec<Vec<M>> {
            h.t()
                .sent_frames()
                .into_iter()
                .filter(|fr| fr[0] != M::Int(-1))
                .collect()
        };
        let sent = values(&h);
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0][3],
            M::Array(vec![
                M::Str("1".into()),
                M::Str("3".into()),
                M::Str("auto.select".into()),
                M::Str("A".into())
            ])
        );
        h.t().server_close();
        h.poll();
        h.clock.advance_us(1_000_000);
        h.poll();
        h.t().server_accept();
        h.poll();
        let probe = h.t().sent_frames()[0].clone();
        h.t().push_values(&[f(-1, 9_000_000, 2, probe[3].clone())]);
        h.poll();
        assert!(h.nt.is_ready());
        assert!(
            values(&h).is_empty(),
            "the reconnect re-announces the publisher but sends no value"
        );
    }

    #[test]
    fn a_command_is_stamped_when_sent_in_the_servers_clock() {
        let mut h = H::new();
        h.connect();
        let mut stamp = |after_us: i64, nonce: &str| {
            h.clock.advance_us(after_us);
            assert!(h.nt.send_cmd(vec!["1".into(), nonce.into(), "fsd.engage".into()], None));
            h.poll();
            let frames = h.t().sent_frames();
            let last = frames.iter().rfind(|fr| fr[0] != M::Int(-1)).unwrap();
            last[1].clone()
        };
        let synced = 9_000_000 + 500;
        assert_eq!(stamp(0, "2"), M::Int(synced));
        assert_eq!(stamp(700_000, "3"), M::Int(synced + 700_000));

        h.t().server_close();
        h.poll();
        h.clock.advance_us(1_000_000);
        h.poll();
        h.t().server_accept();
        h.poll();
        let probe = h.t().sent_frames()[0].clone();
        h.clock.advance_us(2000);
        h.t().push_values(&[f(-1, 40_000, 2, probe[3].clone())]);
        h.poll();
        h.clock.advance_us(300_000);
        assert!(h.nt.send_cmd(vec!["1".into(), "4".into(), "fsd.engage".into()], None));
        h.poll();
        let sent: Vec<_> = h.t().sent_frames().into_iter().filter(|fr| fr[0] != M::Int(-1)).collect();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0][1], M::Int(40_000 + 1000 + 300_000), "a restarted robot's clock");
    }

    #[test]
    fn a_command_past_its_time_is_dropped_before_it_is_stamped() {
        let mut h = H::new();
        h.connect();
        let mut engage = |nonce: &str, send_by| {
            assert!(h.nt.send_cmd(vec!["1".into(), nonce.into(), "fsd.engage".into()], Some(send_by)));
            std::thread::sleep(Duration::from_millis(5));
            h.poll();
            h.t().sent_frames().iter().filter(|fr| fr[0] != M::Int(-1)).count()
        };
        assert_eq!(engage("2", Instant::now()), 0);
        assert_eq!(engage("3", Instant::now() + Duration::from_secs(60)), 1);
    }

    #[test]
    fn a_command_as_of_an_earlier_time_keeps_that_stamp_or_is_not_sent() {
        let mut h = H::new();
        h.connect();
        let synced = 9_000_000 + 500;
        let mut stamps = |cmd: &str, as_of: Option<i64>| {
            let value = vec!["1".into(), cmd.into(), "x".into()];
            assert!(match as_of {
                Some(at) => h.nt.send_cmd_as_of(value, at),
                None => h.nt.send_cmd(value, None),
            });
            h.poll();
            let frames = h.t().sent_frames();
            frames.iter().filter(|fr| fr[0] != M::Int(-1)).map(|fr| fr[1].clone()).collect::<Vec<_>>()
        };
        let pressed = M::Int(synced - 400_000);
        assert_eq!(stamps("2", Some(synced - 400_000)), std::slice::from_ref(&pressed));
        assert_eq!(stamps("3", None), [pressed.clone(), M::Int(synced)]);
        assert_eq!(stamps("4", Some(synced - 1)).len(), 2, "the server would drop it");
        assert_eq!(stamps("5", Some(synced)), [pressed, M::Int(synced), M::Int(synced)]);
    }

    #[test]
    fn the_newest_command_of_any_dashboard_is_known_until_the_link_is_lost() {
        let mut h = H::new();
        h.connect();
        assert_eq!(h.nt.newest_cmd_us(), None);
        let announce = json!([{"method": "announce", "params":
            {"name": "/dash/cmd", "id": 3, "type": "string[]", "properties": {}}}]);
        h.t().push_messages(announce);
        let cmd = |ts| f(3, ts, 20, M::Array(vec![M::Str("1".into()), M::Str("2".into()), M::Str("x".into())]));
        h.t().push_values(&[cmd(9_000_100), cmd(9_000_200)]);
        h.poll();
        assert_eq!(h.nt.newest_cmd_us(), Some(9_000_200));

        assert!(h.nt.send_cmd(vec!["1".into(), "3".into(), "x".into()], None));
        h.poll();
        h.poll();
        assert_eq!(h.nt.newest_cmd_us(), Some(9_000_500), "our own");

        h.t().server_close();
        h.poll();
        assert_eq!(h.nt.newest_cmd_us(), None, "a restarted robot's clock may be behind");
    }

    #[test]
    fn read_only_refuses_commands() {
        let mut h = H::new();
        h.connect();
        h.nt.read_only = true;
        assert!(!h.nt.send_cmd(vec!["1".into()], None));
    }
}
