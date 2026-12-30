//! A recorded run as the `/dash` values the model was fed: the `NT:` entries of ntcore's
//! NT-to-DataLog logger, in timestamp order. Each recorded timestamp is both the value's server
//! time and its arrival, so the model at any moment is the one a dashboard had then, and the same
//! whether reached by playing or by seeking.

use std::io::{Error, ErrorKind};
use std::sync::Arc;

use super::model::DashModel;
use super::wire::{self, DashState, Drive, DriveState};
use crate::nt::NtValue;
use crate::wpilog::{self, Entry, WpiLog};

const NT_PREFIX: &str = "NT:";
const KEYFRAME_US: i64 = 2_000_000;
const MAX_KEYFRAMES: usize = 2048;
const DAY_US: i64 = 86_400_000_000;
/// Longer than any run, shorter than the distance between two clocks.
const MAX_SPAN_US: i64 = 7 * DAY_US;

/// A value still encoded, in [`Replay::payloads`]: hours of log have about a million.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Recorded {
    at_us: i64,
    start: usize,
    len: u32,
    source: u32,
}

/// A log entry of a topic. Its DataLog type decodes the payloads.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Source {
    topic: usize,
    log_type: String,
    is_raw: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Topic {
    pub name: String,
    pub type_str: String,
    pub records: usize,
}

/// Who drove from one time to the next, for a timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DriveSpan {
    pub from_us: i64,
    pub to_us: i64,
    pub state: DriveState,
}

#[derive(Debug)]
pub struct Replay {
    pub header: String,
    pub truncated: bool,
    pub topics: Vec<Topic>,
    pub start_us: i64,
    pub end_us: i64,
    records: Vec<Recorded>,
    sources: Vec<Source>,
    payloads: Vec<u8>,
    /// The model just after `at_us` with the index of the first record past it.
    keyframes: Vec<(i64, usize, DashModel)>,
    spans: Vec<DriveSpan>,
}

fn is_retained(topic: &str) -> bool {
    topic == wire::HELLO || topic.starts_with(wire::SCHEMA_PREFIX)
}

fn invalid(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidData, message.into())
}

/// Some loggers stamp the hello and the schemas with another clock than the run's. Those far
/// outside the run count as there from its start.
fn move_stray_retained(topics: &[Topic], sources: &[Source], records: &mut [Recorded]) {
    let retained = |r: &Recorded| is_retained(&topics[sources[r.source as usize].topic].name);
    let run = || records.iter().filter(|r| !retained(r)).map(|r| r.at_us);
    let (Some(first), Some(last)) = (run().min(), run().max()) else {
        return;
    };
    let near = first.saturating_sub(MAX_SPAN_US)..=last.saturating_add(MAX_SPAN_US);
    for r in records.iter_mut() {
        if retained(r) && !near.contains(&r.at_us) {
            r.at_us = first;
        }
    }
}

fn is_dash(topic: &str) -> bool {
    topic.starts_with(wire::PREFIX) || topic.starts_with(wire::SCHEMA_PREFIX)
}

#[derive(Default)]
struct Collector {
    topics: Vec<Topic>,
    of_entry: Vec<Option<u32>>,
    records: Vec<Recorded>,
    sources: Vec<Source>,
    payloads: Vec<u8>,
}

impl Collector {
    fn see(&mut self, entries: &[Entry]) {
        for e in &entries[self.of_entry.len()..] {
            let source = e
                .name
                .strip_prefix(NT_PREFIX)
                .filter(|n| is_dash(n))
                .map(|name| self.add_source(name, &e.type_str));
            self.of_entry.push(source);
        }
    }

    fn add_source(&mut self, name: &str, log_type: &str) -> u32 {
        let type_str = wpilog::nt_type(log_type);
        let topic = self
            .topics
            .iter()
            .position(|t| t.name == name && t.type_str == type_str)
            .unwrap_or_else(|| {
                self.topics.push(Topic {
                    name: name.to_owned(),
                    type_str: type_str.to_owned(),
                    records: 0,
                });
                self.topics.len() - 1
            });
        self.sources.push(Source {
            topic,
            log_type: log_type.to_owned(),
            is_raw: matches!(wpilog::decode(log_type, &[]), Some(NtValue::Raw(_))),
        });
        (self.sources.len() - 1) as u32
    }

    fn take(&mut self, entries: &[Entry], entry: usize, at_us: i64, payload: &[u8]) {
        self.see(entries);
        let Some(source) = self.of_entry[entry] else {
            return;
        };
        self.records.push(Recorded {
            at_us,
            start: self.payloads.len(),
            len: payload.len() as u32,
            source,
        });
        self.payloads.extend_from_slice(payload);
    }
}

impl Replay {
    pub fn open(path: &std::path::Path) -> std::io::Result<Arc<Self>> {
        let mut c = Collector::default();
        let log = wpilog::scan(std::fs::File::open(path)?, |entries, r| {
            c.take(entries, r.entry, r.timestamp_us, r.payload);
        })?;
        c.see(&log.entries);
        Self::build(c, log.header, log.truncated).map(Arc::new)
    }

    pub fn from_log(log: &WpiLog) -> std::io::Result<Self> {
        let mut c = Collector::default();
        for r in &log.records {
            c.take(&log.entries, r.entry, r.timestamp_us, log.payload(r));
        }
        c.see(&log.entries);
        Self::build(c, log.header.clone(), log.truncated)
    }

    fn build(c: Collector, header: String, truncated: bool) -> std::io::Result<Self> {
        let Collector {
            mut topics,
            mut records,
            sources,
            mut payloads,
            ..
        } = c;
        records.shrink_to_fit();
        payloads.shrink_to_fit();
        move_stray_retained(&topics, &sources, &mut records);
        if !records.is_sorted_by_key(|r| r.at_us) {
            records.sort_by_key(|r| r.at_us);
        }
        for r in &records {
            topics[sources[r.source as usize].topic].records += 1;
        }
        let (Some(first), Some(last)) = (records.first(), records.last()) else {
            return Err(invalid("the log has no /dash values"));
        };
        let (start_us, end_us) = (first.at_us, last.at_us);
        let span_us = end_us.saturating_sub(start_us);
        if span_us > MAX_SPAN_US {
            return Err(invalid(format!(
                "the log mixes clocks: its /dash values are up to {} days apart",
                span_us / DAY_US
            )));
        }
        let mut replay = Self {
            header,
            truncated,
            topics,
            start_us,
            end_us,
            records,
            sources,
            payloads,
            keyframes: Vec::new(),
            spans: Vec::new(),
        };
        replay.spans = replay.drive_spans();
        replay.keyframes = replay.make_keyframes();
        Ok(replay)
    }

    pub fn duration_us(&self) -> i64 {
        self.end_us - self.start_us
    }

    pub fn records(&self) -> usize {
        self.records.len()
    }

    pub fn spans(&self) -> &[DriveSpan] {
        &self.spans
    }

    fn fresh(&self) -> DashModel {
        let mut m = DashModel::new();
        m.step(self.start_us);
        m.set_connected(true);
        m
    }

    fn make_keyframes(&self) -> Vec<(i64, usize, DashModel)> {
        let mut m = self.fresh();
        let mut next = 0;
        let mut out = vec![(self.start_us, next, m.clone())];
        let mut at = self.start_us;
        let every = self.records.len().div_ceil(MAX_KEYFRAMES);
        while let Some(r) = self.records.get(next + every - 1) {
            let to = r.at_us.max(at + KEYFRAME_US);
            next = self.feed(&mut m, next, to);
            out.push((to, next, m.clone()));
            at = to;
        }
        out
    }

    fn topic_of(&self, r: &Recorded) -> usize {
        self.sources[r.source as usize].topic
    }

    fn payload(&self, r: &Recorded) -> &[u8] {
        &self.payloads[r.start..][..r.len as usize]
    }

    fn value(&self, r: &Recorded) -> NtValue {
        let payload = self.payload(r);
        wpilog::decode(&self.sources[r.source as usize].log_type, payload)
            .unwrap_or_else(|| NtValue::Raw(payload.to_vec()))
    }

    /// [`Self::value`] into `out`, whose buffer is reused.
    fn read(&self, r: &Recorded, out: &mut NtValue) {
        match out {
            NtValue::Raw(b) if self.sources[r.source as usize].is_raw => {
                b.clear();
                b.extend_from_slice(self.payload(r));
            }
            _ => *out = self.value(r),
        }
    }

    fn after(&self, at_us: i64) -> usize {
        self.records.partition_point(|r| r.at_us <= at_us)
    }

    /// Feeds records from index `next` up to and including `to_us`, then steps the model to
    /// `to_us`. Returns the index of the first record left.
    fn feed(&self, m: &mut DashModel, mut next: usize, to_us: i64) -> usize {
        let mut value = NtValue::Raw(Vec::new());
        while let Some(r) = self.records.get(next).filter(|r| r.at_us <= to_us) {
            self.read(r, &mut value);
            let topic = &self.topics[self.topic_of(r)];
            m.step(r.at_us);
            m.ingest(&topic.name, &topic.type_str, &value, r.at_us);
            next += 1;
        }
        m.step(to_us);
        next
    }

    /// The model as it was at `at_us`.
    pub fn model_at(&self, at_us: i64) -> DashModel {
        let k = self
            .keyframes
            .partition_point(|(t, _, _)| *t <= at_us)
            .saturating_sub(1);
        let (_, next, model) = &self.keyframes[k];
        let mut m = model.clone();
        self.feed(&mut m, *next, at_us);
        m
    }

    /// Moves a model that is at `from_us` on to `to_us`, as if the records between arrived.
    pub fn advance(&self, m: &mut DashModel, from_us: i64, to_us: i64) -> usize {
        let first = self.after(from_us);
        self.feed(m, first, to_us) - first
    }

    fn drive_spans(&self) -> Vec<DriveSpan> {
        let Some(state_topic) = self.topics.iter().position(|t| t.name == wire::STATE) else {
            return Vec::new();
        };
        let mut spans: Vec<DriveSpan> = Vec::new();
        for r in self
            .records
            .iter()
            .filter(|r| self.topic_of(r) == state_topic)
        {
            let NtValue::Raw(b) = self.value(r) else {
                continue;
            };
            let Some(DashState {
                drive: Drive::Known(state),
                ..
            }) = DashState::decode(&b)
            else {
                continue;
            };
            if let Some(last) = spans.last_mut() {
                if last.state == state {
                    continue;
                }
                last.to_us = r.at_us;
            }
            spans.push(DriveSpan {
                from_us: r.at_us,
                to_us: self.end_us,
                state,
            });
        }
        spans
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::dash::wire::{DashClock, DashFuel, DashMotion, FuelSource, Period, encode_path};
    use crate::dash::{Link, PathShown};
    use crate::wpilog::{Writer, encode_int_array, encode_string_array};

    const T0: i64 = 1_797_824_784_000_000;

    /// A run as the simulator's logger writes it: schemas and hello first, the drive state on
    /// change, the clock at 1 Hz, motion at 50 Hz with a 1.2 s gap, the path at 10 Hz.
    fn run_log(seconds: i64) -> Vec<u8> {
        let mut w = Writer::new("test seed=0");
        let meta = r#"{"properties":{},"source":"NT"}"#;
        let conn = w.start(
            "NTConnection",
            "json",
            r#"{"schema":"NTConnectionInfo","source":"NT"}"#,
            T0,
        );
        let mut schema_ids = Vec::new();
        for s in &wire::STRUCTS {
            let id = w.start(
                &format!("NT:/.schema/struct:{}", s.name),
                "structschema",
                meta,
                T0,
            );
            schema_ids.push((id, s.schema));
        }
        let hello = w.start("NT:/dash/hello", "int64[]", meta, T0);
        let state = w.start("NT:/dash/state", "struct:DashState", meta, T0);
        let clock = w.start("NT:/dash/clock", "struct:DashClock", meta, T0);
        let motion = w.start("NT:/dash/motion", "struct:DashMotion", meta, T0);
        let path = w.start("NT:/dash/path", "struct:DashPathPoint[]", meta, T0);
        let options = w.start("NT:/dash/auto/options", "string[]", meta, T0);
        let raw = w.start("debug/path_raw", "struct:DashPathPoint[]", "", T0);
        let boot = w.start("dash_sim/boot_id", "int64", "", T0);
        for (id, schema) in schema_ids {
            w.record(id, T0 + 10, schema.as_bytes());
        }
        w.record(conn, T0 + 15, br#"{"connected":true}"#);
        w.record(
            hello,
            T0 + 20,
            &encode_int_array(&[1, 0, 2026, 0, 545_817_614, 1]),
        );
        w.record(boot, T0 + 20, &545_817_614i64.to_le_bytes());
        w.record(options, T0 + 30, &encode_string_array(&["Left", "Right"]));
        let drive_at = |t: i64| match t / 1_000_000 % 30 {
            0..8 => DriveState::Parked,
            8..18 => DriveState::Human,
            _ => DriveState::Fsd,
        };
        let mut last_drive = None;
        for k in 0..seconds * 50 {
            let t = k * 20_000;
            let at = T0 + 200_000 + t;
            let drive = drive_at(t);
            if last_drive != Some(drive) {
                w.record(
                    state,
                    at,
                    &DashState {
                        drive: Drive::Known(drive),
                        is_red: Some(false),
                    }
                    .encode(),
                );
                last_drive = Some(drive);
            }
            if k % 50 == 0 {
                let c = DashClock {
                    period: Period::Teleop,
                    running: true,
                    remaining_s: (300 - t / 1_000_000) as u16,
                };
                w.record(clock, at, &c.encode());
            }
            let gap = (40_000_000..41_200_000).contains(&t);
            if !gap {
                let x = t as f32 / 1e6 * 0.1;
                let m = DashMotion {
                    x,
                    y: 2.0,
                    vx: 0.1,
                    localized: true,
                    ..Default::default()
                };
                w.record(motion, at, &m.encode());
            }
            if k % 5 == 0 && drive != DriveState::Parked {
                let points: Vec<[f32; 2]> = (0..16)
                    .map(|i| [t as f32 / 1e6 + i as f32 * 0.1, 2.0])
                    .collect();
                w.record(path, at, &encode_path(&points));
                w.record(raw, at, &encode_path(&points));
            }
        }
        w.into_bytes()
    }

    fn replay(seconds: i64) -> Replay {
        Replay::from_log(&WpiLog::parse(run_log(seconds)).unwrap()).unwrap()
    }

    fn same(a: &DashModel, b: &DashModel) -> bool {
        format!("{a:?}") == format!("{b:?}")
    }

    #[test]
    fn only_dash_topics_are_kept_with_nt_types() {
        let r = replay(60);
        let topics: Vec<(&str, &str)> = r
            .topics
            .iter()
            .map(|t| (t.name.as_str(), t.type_str.as_str()))
            .collect();
        assert!(topics.contains(&("/dash/hello", "int[]")));
        assert!(topics.contains(&("/.schema/struct:DashMotion", "structschema")));
        assert!(!topics.iter().any(|(n, _)| n.contains("path_raw")
            || n.contains("boot_id")
            || n.contains("NTConnection")));
        let m = r.model_at(r.start_us + 10_000_000);
        assert_eq!(m.hello().map(|h| h.boot_id), Some(545_817_614));
        assert_eq!(m.drive_state(), Some(DriveState::Human));
        assert_eq!(m.auto_options().unwrap(), ["Left", "Right"]);
        assert_eq!(m.faults().count(), 0, "the schemas match");
        assert!(m.is_live());
    }

    #[test]
    fn seeking_gives_the_model_of_that_moment() {
        let r = replay(90);
        let mut at = r.start_us;
        let mut played = r.model_at(at);
        let mut checked = 0;
        while at < r.end_us {
            let to = at + 16_667;
            r.advance(&mut played, at, to);
            at = to;
            if (at - r.start_us) % 1_000_000 < 16_667 {
                assert!(same(&played, &r.model_at(at)), "at {}", at - r.start_us);
                checked += 1;
            }
        }
        assert!(checked >= 85);

        let early = r.model_at(r.start_us + 41_000_000);
        assert_eq!(early.link(), Link::Stale, "inside the gap in motion");
        assert_eq!(early.path_shown(), PathShown::Nothing);
        let after_gap = r.model_at(r.start_us + 41_500_000);
        assert!(after_gap.is_live());
        let back = r.model_at(r.start_us + 5_000_000);
        assert_eq!(
            back.drive_state(),
            Some(DriveState::Parked),
            "nothing from later leaks back"
        );
        assert!(back.path().is_none());
        assert!((back.motion().unwrap().value.x - 0.48).abs() < 0.01);
    }

    #[test]
    fn a_three_minute_log_seeks_fast() {
        let r = replay(180);
        assert!(r.records() > 10_000);
        let started = Instant::now();
        let n = 200;
        for i in 0..n {
            let at = r.start_us + (i * 7_919_000) % r.duration_us();
            std::hint::black_box(r.model_at(at));
        }
        let each = started.elapsed() / n as u32;
        assert!(each.as_millis() < 20, "{each:?} per seek");
    }

    #[test]
    fn drive_spans_cover_the_run() {
        let r = replay(60);
        let states: Vec<DriveState> = r.spans().iter().map(|s| s.state).collect();
        use DriveState::*;
        assert_eq!(states, [Parked, Human, Fsd, Parked, Human, Fsd]);
        assert_eq!(r.spans()[0].from_us, T0 + 200_000);
        assert_eq!(r.spans().last().unwrap().to_us, r.end_us);
        for pair in r.spans().windows(2) {
            assert_eq!(pair[0].to_us, pair[1].from_us);
        }
    }

    #[test]
    fn a_truncated_log_replays_what_it_has() {
        let bytes = run_log(30);
        let whole = Replay::from_log(&WpiLog::parse(bytes.clone()).unwrap()).unwrap();
        let cut =
            Replay::from_log(&WpiLog::parse(bytes[..bytes.len() * 2 / 3 + 3].to_vec()).unwrap())
                .unwrap();
        assert!(cut.truncated && !whole.truncated);
        assert!(cut.end_us < whole.end_us && cut.records() < whole.records());
        assert!(same(
            &cut.model_at(cut.end_us - 1),
            &whole.model_at(cut.end_us - 1)
        ));
    }

    fn assert_same_replay(a: &Replay, b: &Replay) {
        assert_eq!((&a.header, a.truncated), (&b.header, b.truncated));
        assert_eq!((&a.topics, &a.sources), (&b.topics, &b.sources));
        assert_eq!((&a.records, &a.payloads), (&b.records, &b.payloads));
        assert_eq!((a.start_us, a.end_us), (b.start_us, b.end_us));
        assert_eq!(a.spans, b.spans);
        assert_eq!(format!("{:?}", a.keyframes), format!("{:?}", b.keyframes));
    }

    #[test]
    fn a_file_replays_the_values_of_the_whole_log_whole_or_cut() {
        let path = std::env::temp_dir().join(format!("dash-replay-{}.wpilog", std::process::id()));
        let bytes = run_log(180);
        assert!(bytes.len() > 512 * 1024, "spans several reads");
        for cut in [
            0,
            5,
            11,
            40,
            bytes.len() / 2 + 7,
            bytes.len() - 1,
            bytes.len(),
        ] {
            std::fs::write(&path, &bytes[..cut]).unwrap();
            let opened = Replay::open(&path);
            let parsed = WpiLog::parse(bytes[..cut].to_vec())
                .map_err(|e| invalid(e.to_string()))
                .and_then(|log| Replay::from_log(&log).map(|r| (log, r)));
            let (opened, (log, parsed)) = match (opened, parsed) {
                (Ok(a), Ok(b)) => (a, b),
                (Err(a), Err(b)) => {
                    assert_eq!(a.to_string(), b.to_string(), "cut at {cut}");
                    continue;
                }
                (a, b) => panic!("cut at {cut}: {:?} but {:?}", a.err(), b.err()),
            };
            assert_same_replay(&opened, &parsed);
            let mut expected: Vec<(i64, &str, NtValue)> = log
                .records
                .iter()
                .filter_map(|r| {
                    let name = log.entry(r).name.strip_prefix(NT_PREFIX)?;
                    is_dash(name).then(|| (r.timestamp_us, name, log.value(r).unwrap()))
                })
                .collect();
            expected.sort_by_key(|(at, _, _)| *at);
            let values: Vec<(i64, &str, NtValue)> = opened
                .records
                .iter()
                .map(|r| {
                    let topic = &opened.topics[opened.topic_of(r)];
                    (r.at_us, topic.name.as_str(), opened.value(r))
                })
                .collect();
            assert_eq!(values, expected, "cut at {cut}");
        }
        std::fs::remove_file(&path).unwrap();
    }

    struct Small {
        w: Writer,
        ids: [u32; 4],
    }

    impl Small {
        fn new() -> Self {
            let mut w = Writer::new("");
            let ids = [
                ("NT:/.schema/struct:DashMotion", "structschema"),
                ("NT:/dash/hello", "int64[]"),
                ("NT:/dash/state", "struct:DashState"),
                ("NT:/dash/motion", "struct:DashMotion"),
            ]
            .map(|(name, t)| w.start(name, t, "", 0));
            Self { w, ids }
        }

        fn retained(&mut self, at: i64) {
            let schema = wire::STRUCTS
                .iter()
                .find(|s| s.name == "DashMotion")
                .unwrap()
                .schema;
            self.w.record(self.ids[0], at, schema.as_bytes());
            self.w.record(
                self.ids[1],
                at + 1,
                &encode_int_array(&[1, 0, 2026, 0, 7, 1]),
            );
        }

        fn state(&mut self, at: i64, drive: DriveState) {
            let state = DashState {
                drive: Drive::Known(drive),
                is_red: Some(false),
            };
            self.w.record(self.ids[2], at, &state.encode());
        }

        fn motion(&mut self, at: i64) {
            let motion = DashMotion {
                localized: true,
                ..Default::default()
            };
            self.w.record(self.ids[3], at, &motion.encode());
        }

        fn replay(self) -> std::io::Result<Replay> {
            Replay::from_log(&WpiLog::parse(self.w.into_bytes()).unwrap())
        }
    }

    const SIM0: i64 = 1_000_000_000;

    #[test]
    fn the_ball_map_replays_and_snapshots_share_it() {
        let mut log = Small::new();
        let schema = wire::struct_topic(wire::FUEL).unwrap().schema;
        let schema_id = log
            .w
            .start("NT:/.schema/struct:DashFuel", "structschema", "", 0);
        let fuel_id = log.w.start("NT:/dash/game/fuel", "struct:DashFuel", "", 0);
        log.w.record(schema_id, SIM0, schema.as_bytes());
        log.w.record(
            log.ids[1],
            SIM0,
            &encode_int_array(&[1, 3, 2027, 0, 7, wire::CAP_FUEL]),
        );
        let mut fuel = DashFuel::unseen(FuelSource::SimulatedCameras);
        for k in 0..500 {
            let at = SIM0 + k * 20_000;
            log.motion(at);
            if k % 10 == 0 && k < 400 {
                fuel.balls_20th[5] = (k / 10) as u8;
                log.w.record(fuel_id, at, &fuel.encode());
            }
        }
        let r = log.replay().unwrap();
        let shown = |ms: i64| {
            let m = r.model_at(SIM0 + ms * 1000);
            assert_eq!(m.faults().count(), 0);
            m.fuel().map(|f| f.balls_20th[5])
        };
        assert_eq!(
            (shown(0), shown(1_100), shown(4_199)),
            (Some(0), Some(5), Some(20))
        );
        assert_eq!((shown(8_300), shown(8_301)), (Some(39), None));
        let mut played = r.model_at(SIM0);
        for k in 0..100 {
            let (from, to) = (SIM0 + k * 100_000, SIM0 + (k + 1) * 100_000);
            r.advance(&mut played, from, to);
            assert!(same(&played, &r.model_at(to)));
        }
        let (at, _, snapshot) = &r.keyframes[2];
        assert!(Arc::ptr_eq(
            snapshot.fuel().unwrap(),
            r.model_at(*at).fuel().unwrap()
        ));
    }

    #[test]
    fn retained_values_on_another_clock_are_there_from_the_start() {
        for (stamp, run) in [(T0, SIM0), (5, T0), (i64::MAX - 1, SIM0), (-2, T0)] {
            let mut log = Small::new();
            log.retained(stamp);
            log.state(run, DriveState::Fsd);
            for k in 0..500 {
                log.motion(run + k * 20_000);
            }
            let r = log.replay().unwrap();
            assert_eq!((r.start_us, r.end_us), (run, run + 9_980_000));
            assert!(r.keyframes.len() <= 6);
            let m = r.model_at(run);
            assert_eq!(m.boot_id(), Some(7));
            assert_eq!(m.drive_state(), Some(DriveState::Fsd));
            assert!(m.is_live());
            assert_eq!(m.faults().count(), 0);
        }
    }

    #[test]
    fn a_hello_minutes_before_the_run_keeps_its_time() {
        let mut log = Small::new();
        log.retained(SIM0);
        log.motion(SIM0 + 600_000_000);
        let r = log.replay().unwrap();
        assert_eq!(r.start_us, SIM0);
        assert_eq!(r.duration_us(), 600_000_000);
    }

    #[test]
    fn live_values_on_two_clocks_are_an_error() {
        for (a, b) in [(SIM0, T0), (i64::MIN, i64::MAX)] {
            let mut log = Small::new();
            log.retained(SIM0);
            log.motion(a);
            log.motion(b);
            let error = log.replay().unwrap_err().to_string();
            assert!(error.starts_with("the log mixes clocks"), "{error}");
        }
    }

    #[test]
    fn an_hours_long_gap_plays_without_snapshots_in_it() {
        let gap = 10 * 3_600_000_000;
        let mut log = Small::new();
        log.retained(SIM0);
        log.state(SIM0, DriveState::Human);
        log.motion(SIM0 + 1_000_000);
        log.state(SIM0 + gap, DriveState::Parked);
        log.motion(SIM0 + gap);
        let r = log.replay().unwrap();
        assert_eq!(r.duration_us(), gap);
        assert!(r.keyframes.len() <= 4, "{}", r.keyframes.len());
        let middle = r.model_at(SIM0 + gap / 2);
        assert_eq!(middle.drive_state(), Some(DriveState::Human));
        assert_eq!(middle.link(), Link::Stale);
        let after = r.model_at(SIM0 + gap);
        assert_eq!(after.drive_state(), Some(DriveState::Parked));
        assert!(after.is_live());
    }

    #[test]
    fn snapshots_are_bounded_however_long_the_log() {
        let mut log = Small::new();
        log.retained(SIM0);
        let n = 3 * MAX_KEYFRAMES as i64 + 5;
        for k in 0..n {
            log.motion(SIM0 + k * 60_000_000);
        }
        let r = log.replay().unwrap();
        assert!(r.keyframes.len() <= MAX_KEYFRAMES + 1);
        assert!(r.keyframes.len() > MAX_KEYFRAMES / 2);
        let mut played = r.model_at(r.start_us);
        r.advance(&mut played, r.start_us, r.end_us);
        assert!(same(&played, &r.model_at(r.end_us)));
    }

    fn sample_path() -> Option<std::path::PathBuf> {
        let path = std::env::var_os("PWRUP_SAMPLE_WPILOG")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../../.specs/pwrdrive/sample_seed1.wpilog")
            });
        if path.exists() {
            Some(path)
        } else {
            eprintln!(
                "skipped: no sample log at {} (set PWRUP_SAMPLE_WPILOG)",
                path.display()
            );
            None
        }
    }

    #[test]
    fn the_simulators_sample_log() {
        let Some(path) = sample_path() else { return };
        let log = WpiLog::read(&path).unwrap();
        assert!(!log.truncated);
        assert_eq!(log.skipped, 0);
        let count = |name: &str| log.find(name).map_or(0, |e| log.records_of(e).count());
        for (name, n) in [
            ("NT:/dash/hello", 1),
            ("NT:/dash/state", 4),
            ("NT:/dash/clock", 87),
            ("NT:/dash/motion", 4416),
            ("NT:/dash/path", 860),
            ("NT:/dash/auto/options", 1),
            ("NT:/dash/auto/selected", 1),
            ("NT:/dash/ack", 0),
            ("NT:/.schema/struct:DashMotion", 1),
        ] {
            assert_eq!(count(name), n, "{name}");
        }
        for e in 0..log.entries.len() {
            let ts: Vec<i64> = log.records_of(e).map(|r| r.timestamp_us).collect();
            assert!(
                ts.windows(2).all(|w| w[0] <= w[1]),
                "{} goes back in time",
                log.entries[e].name
            );
        }
        let first = |name: &str| {
            log.value(log.records_of(log.find(name).unwrap()).next().unwrap())
                .unwrap()
        };
        let NtValue::Raw(b) = first("NT:/dash/motion") else {
            panic!()
        };
        let m = DashMotion::decode(&b).unwrap();
        assert!(m.localized && (0.0..17.6).contains(&m.x) && (0.0..8.1).contains(&m.y));
        let NtValue::Raw(b) = first("NT:/dash/path") else {
            panic!()
        };
        assert_eq!(wire::decode_path(&b).unwrap().len(), 16);
        let NtValue::Raw(b) = first("NT:/dash/state") else {
            panic!()
        };
        assert_eq!(
            DashState::decode(&b).unwrap().drive,
            Drive::Known(DriveState::Parked)
        );
        let added_after_1_0 = [
            wire::PATH_META,
            wire::ROBOTS,
            wire::FUEL,
            wire::FSD,
            wire::FSD_REFUSAL,
        ];
        for s in wire::STRUCTS
            .iter()
            .filter(|s| !added_after_1_0.contains(&s.topic))
        {
            let NtValue::Raw(b) = first(&format!("NT:/.schema/struct:{}", s.name)) else {
                panic!()
            };
            assert!(
                wire::same_schema(std::str::from_utf8(&b).unwrap(), s.schema),
                "{}",
                s.name
            );
        }

        let r = Replay::from_log(&log).unwrap();
        assert!(
            (r.duration_us() as f64 / 1e6 - 94.0).abs() < 0.5,
            "{}",
            r.duration_us()
        );
        use DriveState::*;
        let states: Vec<DriveState> = r.spans().iter().map(|s| s.state).collect();
        assert_eq!(states, [Parked, Human, Fsd, Human]);
        let mid_fsd = r.spans()[2].from_us + 20_000_000;
        let m = r.model_at(mid_fsd);
        assert_eq!(m.drive_state(), Some(Fsd));
        assert!(m.is_live() && m.has_fsd());
        assert!(matches!(m.path_shown(), PathShown::Rolling(p) if p.len() == 16));
        assert_eq!(m.faults().count(), 0);
        let started = Instant::now();
        for i in 0..50 {
            std::hint::black_box(r.model_at(r.start_us + i * 1_877_000));
        }
        assert!(
            started.elapsed().as_millis() < 500,
            "{:?} for 50 seeks",
            started.elapsed()
        );

        let bytes = std::fs::read(&path).unwrap();
        for cut in [bytes.len() / 3, bytes.len() / 2 + 7, bytes.len() - 1] {
            let log = WpiLog::parse(bytes[..cut].to_vec()).unwrap();
            assert!(log.truncated, "cut at {cut}");
            let short = Replay::from_log(&log).unwrap();
            assert!(short.end_us <= r.end_us);
            let at = short.end_us - 1;
            assert!(same(&short.model_at(at), &r.model_at(at)), "cut at {cut}");
        }
    }
}
