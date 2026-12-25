use std::collections::VecDeque;

use super::backend::{LedBackend, Pacing, Scene, backend_for};
use super::input::{FLAG_LED_OVERRIDE, INPUT_LEN, InputLayout, StatusBoard, page};
use super::report::{ALIASED_BYTE, OutReport, aliases_input_report, led_release, next_token};
use crate::dash::{DriveState, Link};
use crate::stick_led::{
    RobotMotion, StickControls, StickInput, StickLedEngine, StickPhase, StickRole,
};

/// One opened stick. Reads never wait; a write may block briefly on some platforms.
pub trait Transport {
    /// One input report into `buf`, `Ok(0)` when none is queued.
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, String>;
    fn write(&mut self, report: &OutReport) -> Result<(), String>;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RobotFeed {
    pub link: Link,
    pub drive: Option<DriveState>,
    pub is_red: Option<bool>,
    pub motion: Option<RobotMotion>,
    pub enabled: bool,
}

impl Default for RobotFeed {
    fn default() -> Self {
        Self {
            link: Link::NoLink,
            drive: None,
            is_red: None,
            motion: None,
            enabled: false,
        }
    }
}

pub const DETECT_WINDOW_S: f64 = 1.5;
/// Even when every page has arrived, the stick stays unclaimed this long: kernel 5's receiver
/// wants a quiet moment after boot.
pub const DETECT_MIN_S: f64 = 0.5;
pub const STATUS_TIMEOUT_S: f64 = 0.5;
pub const REPORT_GAP_S: f64 = 0.004;
pub const RELEASE_RESEND_S: f64 = 0.15;
pub const RELEASE_GIVE_UP_S: f64 = 0.6;
pub const REDETECT_AFTER_S: f64 = 5.0;
pub const CONFIRM_WITHIN_S: f64 = 1.5;
const REPORTS_PER_POLL: usize = 64;
const DETECT_PAGES: [u8; 4] = [
    page::INTERFACE_VERSION,
    page::KERNEL_VERSION,
    page::FLAGS,
    page::ACK_TOKEN,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Detecting,
    /// Not F2, or not an interface this build drives: never written to.
    Silent,
    Showing,
    Releasing,
    /// F2, watched, with the stock lights.
    Quiet,
    Gone,
}

#[derive(Clone, Copy, Debug)]
struct Confirm {
    accepted_before: Option<u8>,
    sent_at: f64,
    reports: u8,
}

enum State {
    Detecting {
        since: Option<f64>,
    },
    Silent {
        at: f64,
    },
    Showing,
    Releasing {
        token: u8,
        began: f64,
        sent_at: Option<f64>,
    },
    Quiet,
    Gone,
}

pub struct Session<T: Transport> {
    transport: T,
    name: String,
    engine: StickLedEngine,
    layout: InputLayout,
    board: StatusBoard,
    controls: StickControls,
    last_report: Option<[u8; INPUT_LEN]>,
    state: State,
    interface: Option<u8>,
    backend: Option<Box<dyn LedBackend>>,
    queue: VecDeque<OutReport>,
    last_write: Option<f64>,
    wrote_frames: bool,
    confirm: Option<Confirm>,
    confirmed: bool,
    released: bool,
    silent_reason: Option<String>,
    writes: u64,
    refused: u64,
    pace: Option<Pace>,
    notes: Vec<String>,
}

/// Frames sent since the pacing last changed, for the log.
#[derive(Clone, Copy, Debug)]
struct Pace {
    pacing: Pacing,
    since: f64,
    frames: u32,
}

impl<T: Transport> Session<T> {
    pub fn new(transport: T, name: String, role: StickRole, layout: InputLayout) -> Self {
        Self {
            transport,
            name,
            engine: StickLedEngine::new(role),
            layout,
            board: StatusBoard::default(),
            controls: StickControls::default(),
            last_report: None,
            state: State::Detecting { since: None },
            interface: None,
            backend: None,
            queue: VecDeque::new(),
            last_write: None,
            wrote_frames: false,
            confirm: None,
            confirmed: false,
            released: false,
            silent_reason: None,
            writes: 0,
            refused: 0,
            pace: None,
            notes: Vec::new(),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn role(&self) -> StickRole {
        self.engine.role()
    }

    pub fn set_role(&mut self, role: StickRole) {
        if role != self.engine.role() {
            self.engine = StickLedEngine::new(role);
            self.note(format!("now the {role:?} stick"));
        }
    }

    pub fn status(&self) -> Status {
        match self.state {
            State::Detecting { .. } => Status::Detecting,
            State::Silent { .. } => Status::Silent,
            State::Showing => Status::Showing,
            State::Releasing { .. } => Status::Releasing,
            State::Quiet => Status::Quiet,
            State::Gone => Status::Gone,
        }
    }

    pub fn interface_version(&self) -> Option<u8> {
        self.interface
    }

    pub fn board(&self) -> &StatusBoard {
        &self.board
    }

    pub fn controls(&self) -> StickControls {
        self.controls
    }

    pub fn hat(&self) -> Option<u8> {
        self.layout.hat(self.last_report.as_ref()?)
    }

    pub fn writes(&self) -> u64 {
        self.writes
    }

    /// Reports the byte-32 guard kept from the stick. Always 0 unless an encoder is wrong.
    pub fn refused(&self) -> u64 {
        self.refused
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    pub fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notes)
    }

    fn note(&mut self, text: String) {
        self.notes.push(text);
    }

    fn gone(&mut self, why: String) {
        self.note(format!("lost: {why}"));
        self.state = State::Gone;
        self.queue.clear();
    }

    /// Gives the LEDs back for good; `poll` sends LED_RELEASE until the stick acknowledges or
    /// gives up.
    pub fn release(&mut self, now: f64) {
        self.released = true;
        self.give_back(now);
    }

    fn give_back(&mut self, now: f64) {
        match self.state {
            State::Showing if self.wrote_frames => self.begin_release(now),
            State::Showing => self.state = State::Quiet,
            _ => {}
        }
    }

    pub fn settled(&self) -> bool {
        !matches!(self.state, State::Releasing { .. })
    }

    fn begin_release(&mut self, now: f64) {
        if let Some(p) = self.pace.take() {
            let s = now - p.since;
            self.note(format!(
                "releasing; {} frames in the last {s:.1} s ({:.1}/s, {})",
                p.frames,
                f64::from(p.frames) / s.max(1e-3),
                p.pacing.describe()
            ));
        }
        self.queue.clear();
        let token = next_token(self.board.get(page::ACK_TOKEN));
        self.state = State::Releasing {
            token,
            began: now,
            sent_at: None,
        };
    }

    pub fn poll(&mut self, now: f64, robot: &RobotFeed, leds_on: bool) {
        if matches!(self.state, State::Gone) {
            return;
        }
        if let Err(e) = self.drain(now) {
            return self.gone(e);
        }
        match self.state {
            State::Detecting { since } => self.detect(now, since),
            State::Silent { at } => {
                if now - at >= REDETECT_AFTER_S {
                    self.board.clear();
                    self.state = State::Detecting { since: None };
                }
            }
            State::Showing => {
                if self.watch(now) {
                    if leds_on && !self.released {
                        self.show(now, robot);
                    } else {
                        self.give_back(now);
                    }
                }
            }
            State::Releasing {
                token,
                began,
                sent_at,
            } => self.releasing(now, token, began, sent_at),
            State::Quiet => {
                if self.watch(now) && leds_on && !self.released {
                    self.claim_leds();
                }
            }
            State::Gone => {}
        }
        if let Err(e) = self.write_due(now) {
            self.gone(e);
        }
    }

    fn drain(&mut self, now: f64) -> Result<(), String> {
        let discard = matches!(self.state, State::Detecting { since: None });
        let mut buf = [0u8; 64];
        for _ in 0..REPORTS_PER_POLL {
            let n = self.transport.read(&mut buf)?;
            if n == 0 {
                break;
            }
            if discard {
                continue;
            }
            let report = &buf[..n];
            if let Some(c) = self.layout.decode(report) {
                self.controls = c;
                let mut whole = [0u8; INPUT_LEN];
                whole.copy_from_slice(report);
                self.last_report = Some(whole);
            }
            if self.board.feed(now, report)
                && let Some(b) = &mut self.backend
            {
                b.status(&self.board);
            }
        }
        if discard {
            self.board.clear();
            self.state = State::Detecting { since: Some(now) };
        }
        Ok(())
    }

    fn detect(&mut self, now: f64, since: Option<f64>) {
        let Some(since) = since else {
            return;
        };
        let age = now - since;
        let seen = DETECT_PAGES.iter().all(|&p| self.board.get(p).is_some());
        if seen && age >= DETECT_MIN_S {
            let interface = self.board.get(page::INTERFACE_VERSION).unwrap_or(0);
            let kernel = self.board.get(page::KERNEL_VERSION).unwrap_or(0);
            match backend_for(interface) {
                Some(backend) => {
                    self.note(format!(
                        "F2 detected: interface_version {interface}, kernel {kernel}, flags {:#04x}, {:?} stick, {} reports written before",
                        self.board.get(page::FLAGS).unwrap_or(0),
                        self.engine.role(),
                        self.writes
                    ));
                    self.interface = Some(interface);
                    self.backend = Some(backend);
                    self.silent_reason = None;
                    self.claim_leds();
                }
                None => self.silence(now, format!("F2 interface_version {interface} is too old")),
            }
        } else if age >= DETECT_WINDOW_S {
            let pages: Vec<u8> = (1..64).filter(|&p| self.board.get(p).is_some()).collect();
            let why = if pages.is_empty() {
                "no status pages: stock firmware, or not in PC mode".to_owned()
            } else {
                format!("incomplete status pages {pages:?}")
            };
            self.silence(now, why);
        }
    }

    fn silence(&mut self, now: f64, why: String) {
        if self.silent_reason.as_deref() != Some(why.as_str()) {
            self.note(format!("staying silent: {why}"));
            self.silent_reason = Some(why);
        }
        self.state = State::Silent { at: now };
    }

    fn claim_leds(&mut self) {
        if let Some(b) = &mut self.backend {
            b.reset();
        }
        self.confirm = None;
        self.confirmed = false;
        self.state = State::Showing;
    }

    /// False, and detection starts again, when the stick stopped proving it runs F2.
    fn watch(&mut self, now: f64) -> bool {
        let quiet_for = self.board.last_at.map_or(f64::INFINITY, |t| now - t);
        let why = if quiet_for > STATUS_TIMEOUT_S {
            Some(format!(
                "status pages stopped for {:.0} ms",
                quiet_for * 1e3
            ))
        } else if self.board.get(page::INTERFACE_VERSION) != self.interface {
            Some(format!(
                "interface_version changed to {:?}",
                self.board.get(page::INTERFACE_VERSION)
            ))
        } else {
            None
        };
        let Some(why) = why else {
            return true;
        };
        self.note(format!("stopped sending ({why}); detecting again"));
        self.queue.clear();
        self.backend = None;
        self.interface = None;
        self.wrote_frames = false;
        self.board.clear();
        self.state = State::Detecting { since: Some(now) };
        false
    }

    fn show(&mut self, now: f64, robot: &RobotFeed) {
        let animated = self.engine.tick(&StickInput {
            now_s: now,
            link: robot.link,
            drive: robot.drive,
            is_red: robot.is_red,
            motion: robot.motion,
            controls: self.controls,
        });
        let still = self.engine.still();
        let settling = self.engine.settling();
        let enabled = robot.enabled && self.engine.phase() != StickPhase::Waiting;
        let Some(backend) = &mut self.backend else {
            return;
        };
        let reports = backend.tick(&Scene {
            now_s: now,
            enabled,
            drive: robot.drive,
            animated: &animated,
            still: &still,
            settling,
        });
        let pacing = Pacing::of(enabled, robot.drive, settling);
        self.track_pace(now, pacing, robot, enabled, !reports.is_empty());
        if !reports.is_empty() {
            if self.confirm.is_none() && !self.confirmed {
                self.confirm = Some(Confirm {
                    accepted_before: self.board.get(page::FRAMES_ACCEPTED),
                    sent_at: now,
                    reports: reports.len() as u8,
                });
            }
            self.queue = reports.into();
            self.wrote_frames = true;
        }
        self.check_confirm(now);
    }

    fn track_pace(
        &mut self,
        now: f64,
        pacing: Pacing,
        robot: &RobotFeed,
        enabled: bool,
        sent: bool,
    ) {
        match &mut self.pace {
            Some(p) if p.pacing == pacing => p.frames += u32::from(sent),
            last => {
                let before = last.map(|p| {
                    let s = now - p.since;
                    format!(
                        "; {} frames in {s:.1} s before ({:.1}/s)",
                        p.frames,
                        f64::from(p.frames) / s.max(1e-3)
                    )
                });
                *last = Some(Pace {
                    pacing,
                    since: now,
                    frames: u32::from(sent),
                });
                let state = robot.drive.map_or("no state", DriveState::name);
                let enabled = match (robot.enabled, enabled) {
                    (true, true) => "enabled",
                    (true, false) => "enabled but the link is down",
                    (false, _) => "not enabled",
                };
                self.notes.push(format!(
                    "{state}, {enabled}: {}{}",
                    pacing.describe(),
                    before.unwrap_or_default()
                ));
            }
        }
    }

    fn check_confirm(&mut self, now: f64) {
        let Some(c) = self.confirm else {
            return;
        };
        let accepted = self.board.get(page::FRAMES_ACCEPTED);
        let flags = self.board.get(page::FLAGS).unwrap_or(0);
        let rose = match (c.accepted_before, accepted) {
            (Some(a), Some(b)) => b.wrapping_sub(a) & 0x3F >= c.reports,
            _ => false,
        };
        if rose && flags & FLAG_LED_OVERRIDE != 0 {
            self.note(format!(
                "LEDs claimed: frames_accepted {:?} -> {:?}, flags {flags:#04x}",
                c.accepted_before, accepted
            ));
            self.confirm = None;
            self.confirmed = true;
        } else if now - c.sent_at >= CONFIRM_WITHIN_S {
            self.note(format!(
                "first frame not confirmed: frames_accepted {:?} -> {:?}, frames_rejected {:?}, flags {flags:#04x}; still sending",
                c.accepted_before,
                accepted,
                self.board.get(page::FRAMES_REJECTED)
            ));
            self.confirm = None;
            self.confirmed = true;
        }
    }

    fn releasing(&mut self, now: f64, token: u8, began: f64, sent_at: Option<f64>) {
        if sent_at.is_some() && self.board.get(page::ACK_TOKEN) == Some(token) {
            self.note(format!("LEDs released (token {token})"));
            self.finish_release();
        } else if now - began >= RELEASE_GIVE_UP_S {
            self.note(format!(
                "LED_RELEASE token {token} not acknowledged; the stock lights return when the TTL ends"
            ));
            self.finish_release();
        } else if sent_at.is_none_or(|t| now - t >= RELEASE_RESEND_S) && self.queue.is_empty() {
            self.queue.push_back(led_release(token));
            self.state = State::Releasing {
                token,
                began,
                sent_at: Some(now),
            };
        }
    }

    fn finish_release(&mut self) {
        self.wrote_frames = false;
        self.queue.clear();
        self.state = State::Quiet;
    }

    fn write_due(&mut self, now: f64) -> Result<(), String> {
        if !matches!(self.state, State::Showing | State::Releasing { .. }) {
            self.queue.clear();
            return Ok(());
        }
        if self.last_write.is_some_and(|t| now - t < REPORT_GAP_S) {
            return Ok(());
        }
        let Some(report) = self.queue.pop_front() else {
            return Ok(());
        };
        if aliases_input_report(&report) {
            self.queue.clear();
            self.refused += 1;
            if self.refused.is_power_of_two() {
                self.note(format!(
                    "error: refused a report with byte {ALIASED_BYTE} = 01, which stock firmware would hand the Driver Station as joystick input ({} refused so far): {report:02x?}",
                    self.refused
                ));
            }
            return Ok(());
        }
        self.transport.write(&report)?;
        self.last_write = Some(now);
        self.writes += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flightstick::input::report_at_rest;
    use crate::flightstick::report::{LED_RELEASE, LED_SET};

    #[derive(Default)]
    struct FakeStick {
        f2: bool,
        interface: u8,
        page: usize,
        ack: u8,
        accepted: u8,
        override_on: bool,
        unplugged: bool,
        mute: bool,
        acks: bool,
        queued: VecDeque<[u8; INPUT_LEN]>,
        written: Vec<(u8, u8)>,
        reports: Vec<OutReport>,
    }

    impl FakeStick {
        fn f2(interface: u8) -> Self {
            FakeStick {
                f2: true,
                interface,
                acks: true,
                ..Default::default()
            }
        }

        fn stock() -> Self {
            FakeStick::default()
        }

        fn emit(&mut self) {
            if self.mute {
                return;
            }
            let report = if self.f2 {
                let pages = [1u8, 2, 3, 5, 9, 10, 11];
                let p = pages[self.page % pages.len()];
                self.page += 1;
                let flags = 0x08
                    | if self.override_on {
                        FLAG_LED_OVERRIDE
                    } else {
                        0
                    };
                let value = match p {
                    1 => self.interface,
                    2 => 5,
                    3 => flags,
                    5 => self.accepted & 0x3F,
                    10 => self.ack,
                    _ => 0,
                };
                report_at_rest(p, value)
            } else {
                let mut r = report_at_rest(0, 0);
                r[25] = 0;
                r[26] = 0;
                r
            };
            self.queued.push_back(report);
        }
    }

    impl Transport for FakeStick {
        fn read(&mut self, buf: &mut [u8]) -> Result<usize, String> {
            if self.unplugged {
                return Err("device unplugged".into());
            }
            match self.queued.pop_front() {
                Some(r) => {
                    buf[..INPUT_LEN].copy_from_slice(&r);
                    Ok(INPUT_LEN)
                }
                None => Ok(0),
            }
        }

        fn write(&mut self, report: &OutReport) -> Result<(), String> {
            if self.unplugged {
                return Err("device unplugged".into());
            }
            assert_eq!(
                (report[0], report[1]),
                (0x03, 0x5A),
                "only 03 5A is ever sent"
            );
            assert_ne!(report[ALIASED_BYTE], 0x01, "byte 32 never 01");
            self.written.push((report[2], report[3]));
            self.reports.push(*report);
            if report[2] == LED_SET {
                self.accepted = self.accepted.wrapping_add(1);
                if report[3] & 0x20 != 0 {
                    self.override_on = true;
                }
            }
            if report[2] == LED_RELEASE && self.acks {
                self.ack = report[3];
                self.override_on = false;
            }
            Ok(())
        }
    }

    struct Bench {
        s: Session<FakeStick>,
        t: f64,
        robot: RobotFeed,
        leds_on: bool,
        log: Vec<String>,
    }

    impl Bench {
        fn new(stick: FakeStick) -> Self {
            Bench {
                s: Session::new(stick, "test".into(), StickRole::Driving, InputLayout::f2()),
                t: 0.0,
                robot: RobotFeed {
                    link: Link::Live,
                    drive: Some(DriveState::Parked),
                    ..Default::default()
                },
                leds_on: true,
                log: Vec::new(),
            }
        }

        fn step(&mut self) {
            self.s.transport.emit();
            self.s.poll(self.t, &self.robot, self.leds_on);
            self.log.extend(self.s.take_notes());
            self.t += 0.005;
        }

        fn run(&mut self, seconds: f64) {
            let end = self.t + seconds;
            while self.t < end {
                self.step();
            }
        }

        /// Each whole frame written in the next `seconds`, at the time its last report went out.
        fn frames(&mut self, seconds: f64) -> Vec<(f64, Vec<OutReport>)> {
            let end = self.t + seconds;
            let mut out = Vec::new();
            while self.t < end {
                let (at, before) = (self.t, self.s.transport.reports.len());
                self.step();
                let reports = &self.s.transport.reports;
                for n in before..reports.len() {
                    if reports[n][2] == LED_SET && reports[n][3] & 0x20 != 0 {
                        out.push((at, reports[n - 2..=n].to_vec()));
                    }
                }
            }
            out
        }

        fn written(&self) -> &[(u8, u8)] {
            &self.s.transport.written
        }

        fn logged(&self, text: &str) -> bool {
            self.log.iter().any(|l| l.contains(text))
        }
    }

    #[test]
    fn nothing_is_written_before_the_status_pages_prove_f2() {
        let mut b = Bench::new(FakeStick::f2(4));
        b.s.transport.queued.extend([[0xAA; INPUT_LEN]; 10]);
        b.run(DETECT_MIN_S - 0.02);
        assert_eq!(b.s.status(), Status::Detecting);
        assert!(b.written().is_empty());
        b.run(0.1);
        assert_eq!(b.s.status(), Status::Showing);
        assert_eq!(b.s.interface_version(), Some(4));
        assert!(b.logged("interface_version 4, kernel 5"), "{:?}", b.log);
        assert!(!b.written().is_empty());
        assert!(b.written().iter().all(|&(cmd, _)| cmd == LED_SET));
    }

    #[test]
    fn the_send_path_refuses_a_report_with_01_in_byte_32() {
        let mut b = Bench::new(FakeStick::f2(4));
        b.run(1.0);
        assert_eq!(b.s.status(), Status::Showing);
        let mut bad = crate::flightstick::report::led_release(5);
        bad[ALIASED_BYTE] = 0x01;
        let sent = b.written().len();
        b.s.queue.clear();
        b.s.queue.push_back(bad);
        b.s.last_write = None;
        b.s.write_due(b.t).unwrap();
        b.log.extend(b.s.take_notes());
        assert_eq!(b.written().len(), sent);
        assert_eq!(b.s.refused(), 1);
        assert!(
            b.logged("refused a report with byte 32 = 01"),
            "{:?}",
            b.log
        );
        b.run(1.0);
        assert!(b.written().len() > sent, "later frames still go out");
        assert_eq!(b.s.refused(), 1);
    }

    #[test]
    fn every_state_and_role_runs_without_tripping_the_guard() {
        for role in [StickRole::Driving, StickRole::Rotation] {
            let mut b = Bench::new(FakeStick::f2(4));
            b.s.set_role(role);
            b.robot.motion = Some(RobotMotion {
                vx: 1.5,
                vy: -0.5,
                heading: 0.3,
                omega: 1.0,
            });
            for link in [Link::NoLink, Link::Live] {
                b.robot.link = link;
                for drive in DriveState::ALL {
                    b.robot.drive = Some(drive);
                    b.robot.enabled = drive.is_enabled();
                    b.run(1.5);
                }
            }
            assert!(b.written().len() > 100);
            assert_eq!(b.s.refused(), 0);
        }
    }

    #[test]
    fn a_stick_without_status_pages_is_never_written_to() {
        let mut b = Bench::new(FakeStick::stock());
        b.run(DETECT_WINDOW_S + 0.1);
        assert_eq!(b.s.status(), Status::Silent);
        assert!(b.logged("stock firmware"));
        b.run(REDETECT_AFTER_S * 3.0);
        assert!(b.written().is_empty());
        assert_eq!(b.log.len(), 1, "said once: {:?}", b.log);
    }

    #[test]
    fn interfaces_3_and_4_are_driven_and_older_ones_are_not() {
        let mut b = Bench::new(FakeStick::f2(3));
        b.run(1.0);
        assert_eq!(b.s.status(), Status::Showing);
        let mut b = Bench::new(FakeStick::f2(2));
        b.run(2.0);
        assert_eq!(b.s.status(), Status::Silent);
        assert!(b.written().is_empty());
    }

    #[test]
    fn the_first_frame_is_confirmed_by_the_status_pages() {
        let mut b = Bench::new(FakeStick::f2(4));
        b.run(1.5);
        assert!(b.logged("LEDs claimed"), "{:?}", b.log);
    }

    #[test]
    fn reports_are_at_least_4_ms_apart_and_frames_end_with_apply() {
        let mut b = Bench::new(FakeStick::f2(4));
        let mut times = Vec::new();
        let mut last = 0;
        for _ in 0..400 {
            b.run(0.001);
            if b.s.writes() != last {
                last = b.s.writes();
                times.push(b.t);
            }
        }
        for w in times.windows(2) {
            assert!(w[1] - w[0] >= REPORT_GAP_S - 1e-9, "{w:?}");
        }
        let args: Vec<u8> = b.written().iter().map(|&(_, a)| a).collect();
        for frame in args.chunks(3).filter(|c| c.len() == 3) {
            assert_eq!(frame, [0, 11, 22 | 0x20]);
        }
    }

    #[test]
    fn silence_from_the_stick_stops_sending_and_detects_again() {
        let mut b = Bench::new(FakeStick::f2(4));
        b.run(1.0);
        b.s.transport.mute = true;
        b.run(STATUS_TIMEOUT_S + 0.05);
        let sent = b.written().len();
        assert_eq!(b.s.status(), Status::Detecting);
        assert!(b.logged("status pages stopped"));
        b.run(1.0);
        assert_eq!(b.written().len(), sent, "nothing while unproven");
        b.s.transport.mute = false;
        b.run(1.0);
        assert_eq!(b.s.status(), Status::Showing);
        assert!(b.written().len() > sent);
    }

    #[test]
    fn a_changed_interface_version_stops_sending() {
        let mut b = Bench::new(FakeStick::f2(4));
        b.run(1.0);
        b.s.transport.interface = 9;
        b.run(0.1);
        assert!(b.logged("interface_version changed"));
        assert_eq!(b.s.status(), Status::Detecting);
    }

    #[test]
    fn an_unplugged_stick_is_gone_without_retrying() {
        let mut b = Bench::new(FakeStick::f2(4));
        b.run(1.0);
        b.s.transport.unplugged = true;
        b.run(0.5);
        assert_eq!(b.s.status(), Status::Gone);
        assert_eq!(b.log.iter().filter(|l| l.contains("lost")).count(), 1);
    }

    #[test]
    fn release_uses_a_fresh_token_until_acknowledged() {
        let mut b = Bench::new(FakeStick::f2(4));
        b.s.transport.ack = 7;
        b.run(1.0);
        b.s.release(b.t);
        assert!(!b.s.settled());
        b.run(0.3);
        assert!(b.s.settled());
        assert_eq!(b.s.status(), Status::Quiet);
        let releases: Vec<u8> = b
            .written()
            .iter()
            .filter(|&&(c, _)| c == LED_RELEASE)
            .map(|&(_, a)| a)
            .collect();
        assert!(
            !releases.is_empty() && releases.iter().all(|&t| t == 8),
            "{releases:?}"
        );
        assert!(b.logged("released (token 8)"));
        let after = b.written().len();
        b.run(1.0);
        assert_eq!(b.written().len(), after, "quiet after the release");
    }

    #[test]
    fn an_unanswered_release_is_resent_then_given_up() {
        let mut b = Bench::new(FakeStick::f2(4));
        b.s.transport.acks = false;
        b.run(1.0);
        b.s.release(b.t);
        b.run(1.0);
        let n = b
            .written()
            .iter()
            .filter(|&&(c, _)| c == LED_RELEASE)
            .count();
        assert!((3..=5).contains(&n), "{n}");
        assert!(b.logged("not acknowledged"));
        assert!(b.s.settled());
    }

    #[test]
    fn turning_the_leds_off_releases_and_on_claims_again() {
        let mut b = Bench::new(FakeStick::f2(4));
        b.run(1.0);
        b.leds_on = false;
        b.run(0.5);
        assert_eq!(b.s.status(), Status::Quiet);
        assert!(b.written().iter().any(|&(c, _)| c == LED_RELEASE));
        let n = b.written().len();
        b.run(0.5);
        assert_eq!(b.written().len(), n);
        b.leds_on = true;
        b.run(0.1);
        assert_eq!(b.s.status(), Status::Showing);
        assert!(b.written().len() > n);
    }

    #[test]
    fn a_session_with_the_leds_off_is_passive() {
        let mut b = Bench::new(FakeStick::f2(4));
        b.leds_on = false;
        b.run(3.0);
        assert_eq!(b.s.status(), Status::Quiet);
        assert!(b.written().is_empty());
        assert!(b.s.controls().axes[0].abs() < 1e-3);
    }

    #[test]
    fn human_is_still_self_driving_animates_at_20_hz_and_disabled_at_30() {
        let mut b = Bench::new(FakeStick::f2(4));
        b.robot.drive = Some(DriveState::Human);
        b.robot.enabled = true;
        b.run(2.0);
        let frames_in = |b: &mut Bench, s: f64| {
            let before = b.written().len();
            b.run(s);
            (b.written().len() - before) / 3
        };
        let human = frames_in(&mut b, 3.0);
        assert!((5..=8).contains(&human), "{human} frames in 3 s of HUMAN");
        b.robot.drive = Some(DriveState::Fsd);
        b.run(0.5);
        let fsd = frames_in(&mut b, 3.0);
        assert!((55..=61).contains(&fsd), "{fsd} frames in 3 s of FSD");
        b.robot.drive = Some(DriveState::Hold);
        b.robot.enabled = false;
        b.run(0.5);
        let hold = frames_in(&mut b, 3.0);
        assert!((85..=91).contains(&hold), "{hold} frames in 3 s of HOLD");
        assert!(b.logged("FSD, enabled: animating at 20 Hz"), "{:?}", b.log);
        assert!(b.logged("HUMAN, enabled: the still look on change and every 500 ms"));
    }

    #[test]
    fn a_takeover_from_fsd_waves_green_in_from_the_same_tick() {
        let mut b = Bench::new(FakeStick::f2(4));
        b.robot.drive = Some(DriveState::Fsd);
        b.robot.enabled = true;
        b.robot.motion = Some(RobotMotion {
            vx: 2.0,
            vy: 0.0,
            heading: 0.0,
            omega: 1.0,
        });
        b.run(3.0);
        b.s.transport.emit();
        b.s.poll(b.t, &b.robot, true);
        let before = b.s.transport.reports.len();
        let fsd = b.s.transport.reports[before - 3..before].to_vec();
        b.robot.drive = Some(DriveState::Human);
        b.s.transport.emit();
        b.s.poll(b.t, &b.robot, true);
        b.run(1.5);
        let green = crate::stick_led::device_rgb(
            crate::stick_led::tuning::green().at_level(crate::stick_led::tuning::HUMAN_LEVEL),
        );
        let green = crate::flightstick::report::led_frame(
            &[green; crate::stick_led::LED_COUNT],
            crate::flightstick::backend::TTL,
        );
        let after: Vec<_> = b.s.transport.reports[before..].chunks(3).collect();
        assert_ne!(
            after[0], fsd,
            "the first frame after the takeover already moves"
        );
        assert_ne!(after[0], green, "and is not a cut to green");
        let done = after.iter().position(|f| *f == green).unwrap();
        assert!((15..=20).contains(&done), "{done} frames of the wave");
        assert!(after[..done].windows(2).all(|w| w[0] != w[1]));
        assert!(
            after[done..].iter().all(|f| *f == green),
            "then the still green"
        );
        assert!(after.len() - done <= 3, "and only the refresh");
        assert!(b.logged("HUMAN, enabled: the change of state at 30 Hz"));
        assert!(b.logged("HUMAN, enabled: the still look on change and every 500 ms"));
    }

    fn green_frame() -> Vec<OutReport> {
        use crate::stick_led::{LED_COUNT, device_rgb, tuning};
        let green = device_rgb(tuning::green().at_level(tuning::HUMAN_LEVEL));
        crate::flightstick::report::led_frame(&[green; LED_COUNT], crate::flightstick::backend::TTL)
            .to_vec()
    }

    fn assert_within_the_firmware_rates(frames: &[(f64, Vec<OutReport>)]) {
        for (n, &(t, _)) in frames.iter().enumerate() {
            let in_a_second = frames[n..].iter().take_while(|f| f.0 < t + 1.0).count();
            assert!(
                in_a_second <= 31,
                "{in_a_second} frames in the second from {t}"
            );
        }
        for w in frames.windows(3) {
            assert!(
                w[2].0 - w[0].0 >= 1.0 / 50.0,
                "{:?}",
                [w[0].0, w[1].0, w[2].0]
            );
        }
        for w in frames.windows(2) {
            assert!(
                w[0].1 != w[1].1
                    || w[1].0 - w[0].0 >= crate::flightstick::backend::rates::REFRESH_S - 0.01,
                "an unchanged frame resent at {}",
                w[1].0
            );
        }
    }

    fn count_in(frames: &[(f64, Vec<OutReport>)], from: f64, to: f64) -> usize {
        frames.iter().filter(|f| (from..to).contains(&f.0)).count()
    }

    #[test]
    fn a_link_lost_while_enabled_spins_at_30_hz_then_connects_again() {
        for drive in [DriveState::Human, DriveState::Fsd, DriveState::Auto] {
            let name = drive.name();
            let mut b = Bench::new(FakeStick::f2(4));
            b.robot.drive = Some(drive);
            b.robot.enabled = true;
            b.run(4.0);

            let lost_at = b.t;
            b.robot.link = Link::NoLink;
            let lost = b.frames(3.0);
            assert!(lost[0].0 - lost_at < 0.02, "{name}: moves at once");
            let spinning = count_in(&lost, lost_at + 1.0, lost_at + 3.0);
            assert!(
                (58..=61).contains(&spinning),
                "{name}: {spinning} frames in 2 s"
            );
            assert!(
                lost.windows(2).all(|w| w[0].1 != w[1].1),
                "{name}: the spinner, not a still ring"
            );
            assert_within_the_firmware_rates(&lost);
            assert!(
                b.logged(&format!(
                    "{name}, enabled but the link is down: animating at 30 Hz"
                )),
                "{name}: {:?}",
                b.log
            );

            let back_at = b.t;
            b.robot.link = Link::Live;
            let back = b.frames(4.0);
            assert!(back[0].0 - back_at < 0.02, "{name}: connects at once");
            assert_ne!(back[0].1, lost.last().unwrap().1);
            assert_within_the_firmware_rates(&back);
            if drive == DriveState::Human {
                let green = green_frame();
                let done = back.iter().position(|f| f.1 == green).unwrap();
                let took = back[done].0 - back_at;
                assert!(took <= 2.0, "{name}: green after {took} s");
                let white = |frame: &[OutReport]| {
                    frame.iter().any(|r| {
                        r[5..5 + 3 * usize::from(r[4] & 0x0F)]
                            .chunks(3)
                            .any(|c| c.iter().all(|&v| v >= 40))
                    })
                };
                assert!(
                    back[..done].iter().any(|f| white(&f.1)),
                    "{name}: the white grows before the green"
                );
                assert!(
                    done as f64 >= took * 30.0 * 0.85,
                    "{name}: the connect sequence at 30 Hz, {done} frames in {took} s"
                );
                assert!(
                    back[done..].iter().all(|f| f.1 == green),
                    "{name}: stays green"
                );
                assert!(back.len() - done <= 2 + (4.0 - took) as usize * 2);
            } else {
                let self_driving = count_in(&back, back_at + 2.0, back_at + 4.0);
                assert!(
                    (38..=41).contains(&self_driving),
                    "{name}: {self_driving} frames in 2 s"
                );
            }
        }
    }

    #[test]
    fn a_stale_link_while_enabled_holds_green_through_the_grace_then_spins() {
        let mut b = Bench::new(FakeStick::f2(4));
        b.robot.drive = Some(DriveState::Human);
        b.robot.enabled = true;
        b.run(4.0);
        let at = b.t;
        b.robot.link = Link::Stale;
        let frames = b.frames(3.0);
        let grace = crate::stick_led::tuning::STALE_GRACE_S;
        let held: Vec<_> = frames.iter().filter(|f| f.0 < at + grace - 0.01).collect();
        assert!(
            held.len() <= 2 && held.iter().all(|f| f.1 == green_frame()),
            "{held:?}"
        );
        let first_spin = frames.iter().find(|f| f.1 != green_frame()).unwrap().0;
        assert!(
            (0.0..0.03).contains(&(first_spin - at - grace)),
            "spins at {first_spin}"
        );
        assert!((28..=31).contains(&count_in(&frames, at + 2.0, at + 3.0)));
        assert_within_the_firmware_rates(&frames);
    }
}
