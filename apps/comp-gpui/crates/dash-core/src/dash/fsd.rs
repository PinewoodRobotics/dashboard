//! The `fsd.*` commands (section 11.4): one tap, one `/dash/cmd` value with a fresh nonce, tracked
//! until the robot's ack, the 1.5 s timeout or a robot restart. Like `auto.select`, nothing is
//! applied on the dashboard, and only `fsd.cancel` ever waits, for a moment, or is resent, once: the
//! pin and the stance are shown from `/dash/fsd` ([`DashModel::fsd`]), and a command's status only
//! says whether the robot took it.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::command::{self, Answer, CmdSink, Commander, NotSent, Sent};
use super::model::DashModel;
use super::wire::{self, AckResult, DriveState, HEADING_MRAD_MAX, OFFENSE_MAX};

/// While dragging, the stance goes out at most at 5 Hz (section 11.4, rule 11).
pub const STANCE_DRAG_INTERVAL_US: i64 = 200_000;
/// A tap to start self-driving that waited longer than this inside the dashboard is not sent. The
/// robot counts its 1.0 s for a late command (section 11.4, rule 14) from the sending, so it cannot
/// see this wait.
pub const ENGAGE_WITHIN: Duration = Duration::from_millis(500);
/// An `fsd.cancel` without an answer for this long is sent once more.
pub const RESEND_CANCEL_US: i64 = 300_000;
/// An `fsd.cancel` waits at most this long for the robot's values to catch up with the newest
/// command.
const CATCH_UP_US: i64 = 300_000;
/// What the robot reports is certain up to this long before its newest value. Values of different
/// topics may overtake each other by a robot loop or two, and a cancel must not reach FSD that was
/// started again without this dashboard having heard of it.
const OVERTAKEN_US: i64 = 50_000;
const KEPT: usize = 16;
const CM_MAX: f64 = 32767.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FsdCommandKind {
    Engage,
    Cancel,
    Goto,
    Clear,
    Stance,
}

/// A command in wire units: centimetres, milliradians and the stance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsdCommand {
    /// Start FSD's own play, as the driver's own engage control does.
    Engage,
    /// Hand the robot back to the driver, as one press of the trim wheel does.
    Cancel,
    /// `heading_mrad: None` lets the robot pick.
    Goto {
        x_cm: i16,
        y_cm: i16,
        heading_mrad: Option<i16>,
    },
    Clear,
    Stance {
        offense: i8,
    },
}

fn round_half_up(v: f64) -> f64 {
    (v + 0.5).floor()
}

impl FsdCommand {
    /// Blue-origin metres and radians. `None` for a non-finite value or a point outside the
    /// int16 centimetre range; the heading is wrapped to plus or minus pi first.
    pub fn goto_m(x_m: f64, y_m: f64, heading_rad: Option<f64>) -> Option<Self> {
        let cm = |m: f64| {
            let v = round_half_up(m * 100.0);
            (v.is_finite() && v.abs() <= CM_MAX).then_some(v as i16)
        };
        let heading_mrad = match heading_rad {
            None => None,
            Some(h) if !h.is_finite() => return None,
            Some(h) => {
                let wrapped = h.sin().atan2(h.cos());
                let max = f64::from(HEADING_MRAD_MAX);
                Some(round_half_up(wrapped * 1000.0).clamp(-max, max) as i16)
            }
        };
        Some(FsdCommand::Goto {
            x_cm: cm(x_m)?,
            y_cm: cm(y_m)?,
            heading_mrad,
        })
    }

    pub fn kind(&self) -> FsdCommandKind {
        match self {
            FsdCommand::Engage => FsdCommandKind::Engage,
            FsdCommand::Cancel => FsdCommandKind::Cancel,
            FsdCommand::Goto { .. } => FsdCommandKind::Goto,
            FsdCommand::Clear => FsdCommandKind::Clear,
            FsdCommand::Stance { .. } => FsdCommandKind::Stance,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            FsdCommand::Engage => wire::FSD_ENGAGE,
            FsdCommand::Cancel => wire::FSD_CANCEL,
            FsdCommand::Goto { .. } => wire::FSD_GOTO,
            FsdCommand::Clear => wire::FSD_CLEAR,
            FsdCommand::Stance { .. } => wire::FSD_STANCE,
        }
    }

    pub fn args(&self) -> Vec<String> {
        match *self {
            FsdCommand::Goto {
                x_cm,
                y_cm,
                heading_mrad,
            } => [Some(x_cm), Some(y_cm), heading_mrad]
                .into_iter()
                .flatten()
                .map(|v| v.to_string())
                .collect(),
            FsdCommand::Engage | FsdCommand::Cancel | FsdCommand::Clear => Vec::new(),
            FsdCommand::Stance { offense } => vec![offense.to_string()],
        }
    }

    /// The tapped point in metres, for a provisional pin until `/dash/fsd` confirms it.
    pub fn target_m(&self) -> Option<[f64; 2]> {
        match *self {
            FsdCommand::Goto { x_cm, y_cm, .. } => {
                Some([f64::from(x_cm) / 100.0, f64::from(y_cm) / 100.0])
            }
            _ => None,
        }
    }
}

/// Whether a command may be sent now, and if not, why.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsdAvailability {
    Available,
    /// The link is not live: show "no link".
    NoLink,
    /// No `/dash/hello` on this connection.
    NoContract,
    /// `FSD_CMD` is clear (a 1.0 robot, or bit 2 without bit 0): hide the FSD controls. For
    /// `fsd.engage`, `FSD_ENGAGE` is, and for `fsd.cancel`, `FSD_CANCEL`.
    NotSupported,
    /// `FSD_CMD` is set but no `/dash/fsd` arrived on this connection: controls stay hidden.
    NoFsdValue,
    /// Not allowed in this drive state, or the drive state is not known yet.
    DriveState(Option<DriveState>),
    /// `fsd.goto` from HUMAN needs a localized pose, or the robot answers 1.
    NotLocalized,
    /// The robot answered an `fsd.*` with 3 (unknown command) this boot.
    RobotRejects,
}

/// The dashboard's own rule for each command, from the robot's state (sections 11.2 and 11.4):
/// a live link, a hello, `FSD_CMD`, a `/dash/fsd` value, and the command's allowed drive states.
/// `fsd.goto` from HUMAN also needs `localized`. The robot has the final word: the Driver
/// Station mode, its takeover input and its engage check are not on the wire. `fsd.engage` needs
/// only the live link and `FSD_ENGAGE`: everything else is the robot's to refuse. `fsd.cancel`
/// needs `FSD_CANCEL` and a link, live or not.
pub fn availability(m: &DashModel, kind: FsdCommandKind) -> FsdAvailability {
    let cancel = kind == FsdCommandKind::Cancel;
    if !(m.is_live() || cancel && m.connected()) {
        return FsdAvailability::NoLink;
    }
    if m.hello().is_none() {
        return FsdAvailability::NoContract;
    }
    if cancel {
        return if m.caps().fsd_cancel {
            FsdAvailability::Available
        } else {
            FsdAvailability::NotSupported
        };
    }
    if kind == FsdCommandKind::Engage {
        return if m.caps().fsd_engage {
            FsdAvailability::Available
        } else {
            FsdAvailability::NotSupported
        };
    }
    if !m.caps().fsd_cmd {
        return FsdAvailability::NotSupported;
    }
    if !m.fsd_fresh() {
        return FsdAvailability::NoFsdValue;
    }
    let drive = m.drive_state();
    let allowed = match kind {
        FsdCommandKind::Goto => matches!(drive, Some(DriveState::Fsd | DriveState::Human)),
        FsdCommandKind::Clear | FsdCommandKind::Engage | FsdCommandKind::Cancel => true,
        FsdCommandKind::Stance => !matches!(
            drive,
            None | Some(DriveState::Test | DriveState::Fault | DriveState::Estop)
        ),
    };
    if !allowed {
        return FsdAvailability::DriveState(drive);
    }
    let localized = m.motion().is_some_and(|s| s.value.localized);
    if kind == FsdCommandKind::Goto && drive == Some(DriveState::Human) && !localized {
        return FsdAvailability::NotLocalized;
    }
    FsdAvailability::Available
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandStatus {
    /// Sent, no ack yet. A `fsd.goto` from HUMAN can take up to 0.25 s for the engage check.
    Pending,
    /// Ack 0: applied, not "reachable". The result shows in `/dash/fsd`.
    Applied,
    /// Any other ack. `EngageRefused` (6): the target was unsafe or unroutable right now.
    Refused(AckResult),
    /// No ack within 1.5 s: "not confirmed".
    NoAnswer,
    /// The robot's `boot_id` changed before the ack: "not confirmed".
    RobotRestarted,
}

impl CommandStatus {
    /// The ack result on the wire, when one came.
    pub fn ack_code(self) -> Option<i64> {
        match self {
            CommandStatus::Applied => Some(0),
            CommandStatus::Refused(r) => Some(r.to_wire()),
            _ => None,
        }
    }

    fn of(answer: Answer) -> Self {
        match answer {
            Answer::Waiting => CommandStatus::Pending,
            Answer::Acked(AckResult::Applied) => CommandStatus::Applied,
            Answer::Acked(r) => CommandStatus::Refused(r),
            Answer::NoAnswer => CommandStatus::NoAnswer,
            Answer::RobotRestarted => CommandStatus::RobotRestarted,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrackedCommand {
    pub command: FsdCommand,
    /// Its nonce, unique in this dashboard run: the id to ask [`FsdCommands::status`] about.
    pub nonce: i64,
    pub boot_id: i64,
    pub sent_at_us: i64,
    pub status: CommandStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsdSendError {
    Unavailable(FsdAvailability),
    /// Not finite, outside int16 centimetres, or a stance outside -100 to 100.
    BadArguments,
    /// A stance drag value within `STANCE_DRAG_INTERVAL_US` of the last one.
    TooSoon,
    /// The tap waited longer than `ENGAGE_WITHIN`.
    TooLate,
    NotSent(NotSent),
}

/// Sends `fsd.*` commands and tracks each one's answer. Build it from a clone of the
/// [`Commander`] that `auto.select` uses, so nonces never repeat, and call
/// [`FsdCommands::update`] once per frame.
#[derive(Clone, Debug)]
pub struct FsdCommands {
    commander: Commander,
    sent: VecDeque<TrackedCommand>,
    rejected_boot: Option<i64>,
    last_stance_us: Option<i64>,
    cancel: Option<Cancel>,
}

/// The newest `fsd.cancel` asked for, if it is known which stretch of FSD it is for.
#[derive(Clone, Copy, Debug)]
struct Cancel {
    asked: Sent,
    pressed_us: i64,
    session: u32,
    /// `None` while it waits to be sent.
    first: Option<Went>,
    resent: Option<i64>,
}

#[derive(Clone, Copy, Debug)]
struct Went {
    at_us: i64,
    heard_us: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CancelSent {
    /// The first one, which waited for the robot's values to catch up with a newer command.
    Late,
    /// Once more, for want of an answer.
    Again,
}

impl FsdCommands {
    pub fn new(commander: Commander) -> Self {
        Self {
            commander,
            sent: VecDeque::new(),
            rejected_boot: None,
            last_stance_us: None,
            cancel: None,
        }
    }

    /// [`availability`] plus this dashboard's own record: a robot that answered 3 to an
    /// `fsd.*` command this boot is not sent more, `fsd.engage` and `fsd.cancel` aside.
    pub fn availability(&self, m: &DashModel, kind: FsdCommandKind) -> FsdAvailability {
        match availability(m, kind) {
            FsdAvailability::Available
                if !matches!(kind, FsdCommandKind::Engage | FsdCommandKind::Cancel)
                    && m.boot_id() == self.rejected_boot =>
            {
                FsdAvailability::RobotRejects
            }
            a => a,
        }
    }

    /// "FSD available now": a tap on the field map may send `fsd.goto`.
    pub fn available(&self, m: &DashModel) -> bool {
        self.availability(m, FsdCommandKind::Goto) == FsdAvailability::Available
    }

    /// Start FSD's own play, asked for at `tapped`. While FSD drives already the robot answers 0
    /// and changes nothing.
    pub fn fsd_engage(
        &mut self,
        sink: &mut dyn CmdSink,
        m: &DashModel,
        tapped: Instant,
        now_us: i64,
    ) -> Result<i64, FsdSendError> {
        let send_by = tapped + ENGAGE_WITHIN;
        if Instant::now() > send_by {
            return Err(FsdSendError::TooLate);
        }
        self.send(sink, m, FsdCommand::Engage, now_us, Some(send_by))
    }

    /// End FSD, asked for by a finger that went down at `pressed_us` on the robot's clock. The
    /// command counts as sent then, so the robot refuses it if FSD has started again since,
    /// whether or not this dashboard has heard of that. `running` is the
    /// [`DashModel::fsd_session`] known to have run at the press.
    ///
    /// NT drops a value older than the topic's newest without a word, so behind a newer command
    /// this one counts as sent with that. If `running` is not certain to have lasted until then it
    /// is not sent yet, but by [`Self::send_due_cancel`].
    pub fn fsd_cancel(
        &mut self,
        sink: &mut dyn CmdSink,
        m: &DashModel,
        pressed_us: i64,
        running: Option<u32>,
        now_us: i64,
    ) -> Result<i64, FsdSendError> {
        self.check(m, FsdCommandKind::Cancel)?;
        let asked = self.commander.prepare(m, now_us).map_err(FsdSendError::NotSent)?;
        let known = running.zip(m.heard_server_us());
        let newest_us = sink.newest_cmd_us().unwrap_or(pressed_us);
        let stamp_us = match known {
            Some((session, heard_us)) if newest_us > pressed_us => {
                let certain = m.fsd_session() == Some(session) && newest_us <= heard_us - OVERTAKEN_US;
                certain.then_some(newest_us)
            }
            _ => Some(pressed_us),
        };
        if let Some(stamp_us) = stamp_us {
            command::send_as_of(sink, &asked, wire::FSD_CANCEL, stamp_us).map_err(FsdSendError::NotSent)?;
        }
        self.cancel = known.map(|(session, heard_us)| Cancel {
            asked,
            pressed_us,
            session,
            first: stamp_us.map(|_| Went { at_us: now_us, heard_us }),
            resent: None,
        });
        Ok(self.track(FsdCommand::Cancel, asked))
    }

    /// Sends the last `fsd.cancel` if it still waits and can go now, or once more if the robot has
    /// gone on for `RESEND_CANCEL_US` without answering it: a command of another dashboard may have
    /// overtaken it. Either only into the stretch of FSD that ran at the press. The second has a
    /// nonce of its own, but [`Self::status`] of the first speaks for both.
    pub fn send_due_cancel(&mut self, sink: &mut dyn CmdSink, m: &DashModel, now_us: i64) -> Option<CancelSent> {
        let stamp_us = self.cancel_due(m, sink.newest_cmd_us(), now_us)?;
        let (cancel, heard_us) = self.cancel.zip(m.heard_server_us())?;
        self.check(m, FsdCommandKind::Cancel).ok()?;
        if cancel.first.is_none() {
            command::send_as_of(sink, &cancel.asked, wire::FSD_CANCEL, stamp_us).ok()?;
            self.cancel.as_mut()?.first = Some(Went { at_us: now_us, heard_us });
            return Some(CancelSent::Late);
        }
        let again = self.commander.prepare(m, now_us).ok()?;
        command::send_as_of(sink, &again, wire::FSD_CANCEL, stamp_us).ok()?;
        self.cancel.as_mut()?.resent = Some(self.track(FsdCommand::Cancel, again));
        Some(CancelSent::Again)
    }

    /// The timestamp with which [`Self::send_due_cancel`] would send now, if it would. `newest_us` is
    /// [`CmdSink::newest_cmd_us`].
    pub fn cancel_due(&self, m: &DashModel, newest_us: Option<i64>, now_us: i64) -> Option<i64> {
        let (cancel, heard_us) = self.cancel.zip(m.heard_server_us())?;
        let open = cancel.resent.is_none()
            && self.get(cancel.asked.nonce)?.status == CommandStatus::Pending
            && m.is_live()
            && m.fsd_session() == Some(cancel.session);
        if !open {
            return None;
        }
        let certain_us = heard_us - OVERTAKEN_US;
        let (from_us, due_us) = match cancel.first {
            None => (cancel.pressed_us, cancel.asked.at_us),
            Some(first) if heard_us - first.heard_us < RESEND_CANCEL_US => return None,
            Some(first) => (certain_us, first.at_us + RESEND_CANCEL_US),
        };
        let stamp_us = newest_us.map_or(from_us, |newest| newest.max(from_us));
        let waited = now_us - due_us;
        (waited >= 0 && (stamp_us <= certain_us.max(from_us) || waited >= CATCH_UP_US)).then_some(stamp_us)
    }

    /// Whether the last `fsd.cancel` still waits to be sent.
    pub fn cancel_waits(&self) -> bool {
        self.cancel.is_some_and(|c| c.first.is_none())
    }

    /// Go to a blue-origin point in metres, with an optional heading in radians. From HUMAN this
    /// engages FSD for a go-to-then-stop trip if the robot's engage check passes; under FSD it
    /// is an errand, or a new target for the current go-to-then-stop trip.
    pub fn fsd_goto(
        &mut self,
        sink: &mut dyn CmdSink,
        m: &DashModel,
        x_m: f64,
        y_m: f64,
        heading_rad: Option<f64>,
        now_us: i64,
    ) -> Result<i64, FsdSendError> {
        let cmd = FsdCommand::goto_m(x_m, y_m, heading_rad).ok_or(FsdSendError::BadArguments)?;
        self.send(sink, m, cmd, now_us, None)
    }

    pub fn fsd_clear(
        &mut self,
        sink: &mut dyn CmdSink,
        m: &DashModel,
        now_us: i64,
    ) -> Result<i64, FsdSendError> {
        self.send(sink, m, FsdCommand::Clear, now_us, None)
    }

    /// A stance value while dragging: refused with `TooSoon` within `STANCE_DRAG_INTERVAL_US`
    /// of the last stance sent. Send the final value with [`Self::fsd_stance_release`].
    pub fn fsd_stance(
        &mut self,
        sink: &mut dyn CmdSink,
        m: &DashModel,
        offense: i8,
        now_us: i64,
    ) -> Result<i64, FsdSendError> {
        if self
            .last_stance_us
            .is_some_and(|t| now_us - t < STANCE_DRAG_INTERVAL_US)
        {
            return Err(FsdSendError::TooSoon);
        }
        self.fsd_stance_release(sink, m, offense, now_us)
    }

    pub fn fsd_stance_release(
        &mut self,
        sink: &mut dyn CmdSink,
        m: &DashModel,
        offense: i8,
        now_us: i64,
    ) -> Result<i64, FsdSendError> {
        if !(-OFFENSE_MAX..=OFFENSE_MAX).contains(&offense) {
            return Err(FsdSendError::BadArguments);
        }
        let nonce = self.send(sink, m, FsdCommand::Stance { offense }, now_us, None)?;
        self.last_stance_us = Some(now_us);
        Ok(nonce)
    }

    fn send(
        &mut self,
        sink: &mut dyn CmdSink,
        m: &DashModel,
        cmd: FsdCommand,
        now_us: i64,
        send_by: Option<Instant>,
    ) -> Result<i64, FsdSendError> {
        self.check(m, cmd.kind())?;
        let sent = self
            .commander
            .send(sink, m, cmd.name(), &cmd.args(), now_us, send_by)
            .map_err(FsdSendError::NotSent)?;
        Ok(self.track(cmd, sent))
    }

    fn check(&self, m: &DashModel, kind: FsdCommandKind) -> Result<(), FsdSendError> {
        match self.availability(m, kind) {
            FsdAvailability::Available => Ok(()),
            a => Err(FsdSendError::Unavailable(a)),
        }
    }

    fn track(&mut self, command: FsdCommand, sent: Sent) -> i64 {
        self.sent.push_back(TrackedCommand {
            command,
            nonce: sent.nonce,
            boot_id: sent.boot_id,
            sent_at_us: sent.at_us,
            status: CommandStatus::Pending,
        });
        if self.sent.len() > KEPT {
            self.sent.pop_front();
        }
        sent.nonce
    }

    /// Settles pending commands from the model's acks, its `boot_id` and the timeout.
    pub fn update(&mut self, m: &DashModel, now_us: i64) {
        for t in self
            .sent
            .iter_mut()
            .filter(|t| t.status == CommandStatus::Pending)
        {
            let sent = Sent {
                nonce: t.nonce,
                boot_id: t.boot_id,
                at_us: t.sent_at_us,
            };
            t.status = CommandStatus::of(command::answer(&sent, m, now_us));
            if t.status == CommandStatus::Refused(AckResult::UnknownCommand)
                && !matches!(t.command, FsdCommand::Engage | FsdCommand::Cancel)
            {
                self.rejected_boot = Some(t.boot_id);
            }
        }
    }

    pub fn get(&self, nonce: i64) -> Option<&TrackedCommand> {
        self.sent.iter().find(|t| t.nonce == nonce)
    }

    pub fn status(&self, nonce: i64) -> Option<CommandStatus> {
        use CommandStatus::{Applied, Pending};
        let first = self.get(nonce)?.status;
        let resent = self.cancel.filter(|c| c.asked.nonce == nonce).and_then(|c| c.resent);
        Some(match (first, resent.and_then(|n| self.get(n)).map(|t| t.status)) {
            (_, None) => first,
            (Applied, _) | (_, Some(Applied)) => Applied,
            (Pending, _) | (_, Some(Pending)) => Pending,
            (_, Some(second)) => second,
        })
    }

    /// The last command of a kind, for the control that sent it.
    pub fn latest(&self, kind: FsdCommandKind) -> Option<&TrackedCommand> {
        self.sent.iter().rev().find(|t| t.command.kind() == kind)
    }

    pub fn pending(&self) -> impl Iterator<Item = &TrackedCommand> {
        self.sent
            .iter()
            .filter(|t| t.status == CommandStatus::Pending)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dash::command::ACK_TIMEOUT_US;
    use crate::dash::model::Sample;
    use crate::dash::wire::{Ack, DashFsd, DashMotion, DashState, Drive, Hello};

    #[derive(Default)]
    struct Wire {
        sent: Vec<Vec<String>>,
        stamps: Vec<i64>,
        newest: Option<i64>,
    }

    impl CmdSink for Wire {
        fn send_cmd(&mut self, value: Vec<String>, _: Option<Instant>) -> bool {
            self.sent.push(value);
            true
        }

        fn send_cmd_as_of(&mut self, value: Vec<String>, stamp_us: i64) -> bool {
            self.stamps.push(stamp_us);
            self.send_cmd(value, None)
        }

        fn newest_cmd_us(&self) -> Option<i64> {
            self.newest
        }
    }

    fn hello(boot_id: i64, caps: i64) -> Sample {
        Sample::Hello(Hello {
            core_major: 1,
            core_minor: 1,
            season: 2027,
            game_rev: 0,
            boot_id,
            caps,
        })
    }

    fn robot(caps: i64, drive: DriveState, localized: bool) -> DashModel {
        let mut m = DashModel::new();
        m.set_connected(true);
        m.apply(hello(731204, caps), 0);
        m.apply(
            Sample::State(DashState {
                drive: Drive::Known(drive),
                is_red: Some(true),
            }),
            0,
        );
        m.apply(
            Sample::Motion(DashMotion {
                localized,
                ..Default::default()
            }),
            0,
        );
        m.apply(Sample::Fsd(DashFsd::START), 0);
        m
    }

    fn ack(m: &mut DashModel, nonce: i64, result: i64) {
        m.apply(
            Sample::Ack(Ack {
                nonce,
                result: AckResult::from_wire(result),
            }),
            0,
        );
    }

    #[test]
    fn commands_encode_as_the_spec_exchanges_show() {
        let goto = FsdCommand::goto_m(14.0, 5.0, None).unwrap();
        assert_eq!(goto.args(), ["1400", "500"]);
        assert_eq!(goto.name(), "fsd.goto");
        let goto = FsdCommand::goto_m(12.40, 3.05, Some(std::f64::consts::FRAC_PI_2)).unwrap();
        assert_eq!(goto.args(), ["1240", "305", "1571"]);
        assert_eq!(
            FsdCommand::goto_m(3.0, 7.5, Some(-std::f64::consts::FRAC_PI_2))
                .unwrap()
                .args(),
            ["300", "750", "-1571"]
        );
        assert_eq!(FsdCommand::Clear.args(), Vec::<String>::new());
        assert_eq!(FsdCommand::Stance { offense: -100 }.args(), ["-100"]);

        let wrapped = FsdCommand::goto_m(1.0, 1.0, Some(4.0)).unwrap();
        assert_eq!(wrapped.args()[2], "-2283", "wrapped to plus or minus pi");
        let edge = FsdCommand::goto_m(0.0, 0.0, Some(std::f64::consts::PI)).unwrap();
        assert_eq!(edge.args()[2], "3142", "never -32768 by accident");
        assert_eq!(
            FsdCommand::goto_m(327.67, -327.67, None).unwrap().args(),
            ["32767", "-32767"]
        );
        assert_eq!(FsdCommand::goto_m(327.68, 0.0, None), None);
        assert_eq!(FsdCommand::goto_m(f64::NAN, 0.0, None), None);
        assert_eq!(FsdCommand::goto_m(0.0, 0.0, Some(f64::INFINITY)), None);
    }

    #[test]
    fn a_goto_is_one_unique_value_with_the_robots_boot_id() {
        let m = robot(15, DriveState::Human, true);
        let mut wire = Wire::default();
        let mut c = FsdCommands::new(Commander::new(87));
        let a = c.fsd_goto(&mut wire, &m, 14.0, 5.0, None, 0).unwrap();
        let b = c.fsd_goto(&mut wire, &m, 14.0, 5.0, None, 0).unwrap();
        assert_eq!((a, b), (88, 89));
        assert_eq!(
            wire.sent,
            [
                ["731204", "88", "fsd.goto", "1400", "500"],
                ["731204", "89", "fsd.goto", "1400", "500"]
            ]
        );
        c.fsd_clear(&mut wire, &m, 0).unwrap();
        assert_eq!(wire.sent[2], ["731204", "90", "fsd.clear"]);
    }

    #[test]
    fn acks_refusals_timeouts_and_restarts_settle_each_command() {
        let mut m = robot(15, DriveState::Human, true);
        let mut wire = Wire::default();
        let mut c = FsdCommands::new(Commander::new(94));
        let applied = c.fsd_goto(&mut wire, &m, 6.0, 4.0, None, 0).unwrap();
        let blocked = c.fsd_goto(&mut wire, &m, 6.0, 4.0, None, 0).unwrap();
        let silent = c.fsd_stance_release(&mut wire, &m, 60, 0).unwrap();
        c.update(&m, 0);
        assert_eq!(c.pending().count(), 3);
        ack(&mut m, applied, 0);
        ack(&mut m, blocked, 6);
        c.update(&m, 100_000);
        assert_eq!(c.status(applied), Some(CommandStatus::Applied));
        assert_eq!(
            c.status(blocked),
            Some(CommandStatus::Refused(AckResult::EngageRefused))
        );
        assert_eq!(c.status(blocked).unwrap().ack_code(), Some(6));
        assert_eq!(c.status(silent), Some(CommandStatus::Pending));
        c.update(&m, ACK_TIMEOUT_US);
        assert_eq!(c.status(silent), Some(CommandStatus::NoAnswer));
        assert_eq!(c.latest(FsdCommandKind::Goto).unwrap().nonce, blocked);
        assert_eq!(
            c.latest(FsdCommandKind::Goto).unwrap().command.target_m(),
            Some([6.0, 4.0])
        );

        ack(&mut m, silent, 0);
        c.update(&m, ACK_TIMEOUT_US + 1);
        assert_eq!(
            c.status(silent),
            Some(CommandStatus::NoAnswer),
            "settled for good"
        );

        let late = c.fsd_clear(&mut wire, &m, 0).unwrap();
        m.set_connected(false);
        m.set_connected(true);
        m.apply(hello(5, 15), 0);
        c.update(&m, 10);
        assert_eq!(c.status(late), Some(CommandStatus::RobotRestarted));
    }

    #[test]
    fn availability_follows_caps_link_and_drive() {
        use FsdAvailability as A;
        use FsdCommandKind as K;
        assert_eq!(
            availability(&robot(15, DriveState::Human, true), K::Goto),
            A::Available
        );
        assert_eq!(
            availability(&robot(15, DriveState::Fsd, false), K::Goto),
            A::Available
        );
        assert_eq!(
            availability(&robot(15, DriveState::Human, false), K::Goto),
            A::NotLocalized
        );
        assert_eq!(
            availability(&robot(15, DriveState::Parked, true), K::Goto),
            A::DriveState(Some(DriveState::Parked))
        );
        assert_eq!(
            availability(&robot(15, DriveState::Parked, true), K::Stance),
            A::Available
        );
        assert_eq!(
            availability(&robot(15, DriveState::Estop, true), K::Clear),
            A::Available
        );
        for d in [DriveState::Test, DriveState::Fault, DriveState::Estop] {
            assert_eq!(
                availability(&robot(15, d, true), K::Stance),
                A::DriveState(Some(d))
            );
        }
        assert_eq!(
            availability(&robot(1, DriveState::Human, true), K::Goto),
            A::NotSupported,
            "FSD, no FSD_CMD"
        );
        assert_eq!(
            availability(&robot(4, DriveState::Human, true), K::Goto),
            A::NotSupported,
            "bit 2 without bit 0"
        );
        assert_eq!(
            availability(&robot(0, DriveState::Human, true), K::Clear),
            A::NotSupported,
            "a 1.0 robot"
        );

        let mut m = robot(15, DriveState::Human, true);
        m.set_connected(false);
        assert_eq!(availability(&m, K::Goto), A::NoLink);
        m.set_connected(true);
        m.apply(hello(731204, 15), 0);
        m.apply(
            Sample::Motion(DashMotion {
                localized: true,
                ..Default::default()
            }),
            0,
        );
        assert_eq!(
            availability(&m, K::Goto),
            A::NoFsdValue,
            "hidden until /dash/fsd arrives"
        );
        m.apply(Sample::Fsd(DashFsd::START), 0);
        assert_eq!(availability(&m, K::Goto), A::Available);
    }

    #[test]
    fn nothing_is_sent_when_unavailable_and_a_robot_answering_3_is_not_sent_more() {
        let mut wire = Wire::default();
        let mut c = FsdCommands::new(Commander::new(0));
        let parked = robot(15, DriveState::Parked, true);
        assert_eq!(
            c.fsd_goto(&mut wire, &parked, 1.0, 1.0, None, 0),
            Err(FsdSendError::Unavailable(FsdAvailability::DriveState(
                Some(DriveState::Parked)
            )))
        );
        assert_eq!(
            c.fsd_goto(&mut wire, &parked, 1e9, 1.0, None, 0),
            Err(FsdSendError::BadArguments)
        );
        assert_eq!(
            c.fsd_stance_release(&mut wire, &parked, 101, 0),
            Err(FsdSendError::BadArguments)
        );
        assert!(wire.sent.is_empty());

        let mut m = robot(15, DriveState::Fsd, true);
        assert!(c.available(&m));
        let n = c.fsd_clear(&mut wire, &m, 0).unwrap();
        ack(&mut m, n, 3);
        c.update(&m, 0);
        assert_eq!(
            c.status(n),
            Some(CommandStatus::Refused(AckResult::UnknownCommand))
        );
        assert!(!c.available(&m));
        assert_eq!(
            c.availability(&m, FsdCommandKind::Stance),
            FsdAvailability::RobotRejects
        );
        m.set_connected(false);
        m.set_connected(true);
        m.apply(hello(8, 15), 0);
        m.apply(Sample::Motion(DashMotion::default()), 0);
        m.apply(Sample::Fsd(DashFsd::START), 0);
        assert!(c.available(&m), "a new boot gets a new chance");
    }

    const ENGAGE: i64 = wire::CAP_FSD | wire::CAP_FSD_CMD | wire::CAP_FSD_ENGAGE;

    #[test]
    fn an_engage_is_one_value_without_arguments() {
        let m = robot(ENGAGE, DriveState::Human, true);
        let mut wire = Wire::default();
        let mut c = FsdCommands::new(Commander::new(87));
        assert_eq!(c.fsd_engage(&mut wire, &m, Instant::now(), 0), Ok(88));
        assert_eq!(c.fsd_engage(&mut wire, &m, Instant::now(), 0), Ok(89));
        assert_eq!(
            wire.sent,
            [
                ["731204", "88", "fsd.engage"],
                ["731204", "89", "fsd.engage"]
            ]
        );
        for now in [0, 1_000_000, ACK_TIMEOUT_US, 60_000_000] {
            c.update(&m, now);
        }
        assert_eq!(wire.sent.len(), 2, "never again by itself");
    }

    #[test]
    fn an_engage_tapped_too_long_ago_is_not_sent() {
        let m = robot(ENGAGE, DriveState::Human, true);
        let mut wire = Wire::default();
        let mut c = FsdCommands::new(Commander::new(0));
        let ago = |ms| Instant::now().checked_sub(Duration::from_millis(ms)).unwrap();
        for ms in [600, 1100, 60_000] {
            assert_eq!(c.fsd_engage(&mut wire, &m, ago(ms), 0), Err(FsdSendError::TooLate));
        }
        assert!(wire.sent.is_empty());
        assert!(c.fsd_engage(&mut wire, &m, ago(200), 0).is_ok());
        assert_eq!(wire.sent.len(), 1);
    }

    #[test]
    fn an_engage_needs_only_a_live_link_and_its_capability() {
        use FsdAvailability as A;
        let engage = |m: &DashModel| availability(m, FsdCommandKind::Engage);
        for d in [
            DriveState::Parked,
            DriveState::Hold,
            DriveState::Human,
            DriveState::Auto,
            DriveState::Fsd,
            DriveState::Test,
            DriveState::Fault,
            DriveState::Estop,
        ] {
            assert_eq!(engage(&robot(ENGAGE, d, false)), A::Available, "{d:?}");
        }
        let mut wire = Wire::default();
        let mut c = FsdCommands::new(Commander::new(0));
        for caps in [0, 1, 31, 32, 33, 36] {
            let m = robot(caps, DriveState::Human, true);
            assert_eq!(
                c.fsd_engage(&mut wire, &m, Instant::now(), 0),
                Err(FsdSendError::Unavailable(A::NotSupported)),
                "caps {caps}"
            );
        }
        let mut m = robot(ENGAGE, DriveState::Human, true);
        m.step(1_000_000);
        assert_eq!(engage(&m), A::NoLink, "stale");
        m.set_connected(false);
        assert_eq!(engage(&m), A::NoLink);
        m.set_connected(true);
        assert_eq!(
            c.fsd_engage(&mut wire, &m, Instant::now(), 0),
            Err(FsdSendError::Unavailable(A::NoLink))
        );
        m.apply(hello(731204, ENGAGE), 1_000_000);
        m.apply(Sample::Motion(DashMotion::default()), 1_000_000);
        assert_eq!(engage(&m), A::Available, "no /dash/fsd value yet");
        assert!(wire.sent.is_empty(), "nothing was kept for later");
    }

    #[test]
    fn a_refused_engage_says_why_and_blocks_nothing() {
        let mut m = robot(63, DriveState::Human, true);
        let mut wire = Wire::default();
        let mut c = FsdCommands::new(Commander::new(0));
        for code in 1..=7 {
            let n = c.fsd_engage(&mut wire, &m, Instant::now(), 0).unwrap();
            ack(&mut m, n, code);
            c.update(&m, 0);
            assert_eq!(c.status(n).unwrap().ack_code(), Some(code));
        }
        assert!(c.available(&m), "a 3 to fsd.engage says nothing of the others");
        let clear = c.fsd_clear(&mut wire, &m, 0).unwrap();
        ack(&mut m, clear, 3);
        c.update(&m, 0);
        assert!(!c.available(&m));
        assert!(c.fsd_engage(&mut wire, &m, Instant::now(), 0).is_ok());
    }

    const CANCEL: i64 = ENGAGE | wire::CAP_FSD_CANCEL;

    /// The robot goes on in `drive` up to `now`, on both clocks.
    fn go_on(m: &mut DashModel, drive: Option<DriveState>, now: i64) {
        m.step(now);
        if let Some(d) = drive {
            m.apply(Sample::State(DashState { drive: Drive::Known(d), is_red: None }), now);
        }
        m.apply(Sample::Motion(DashMotion::default()), now);
    }

    /// A cancel pressed at 1.0 s and sent at 1.1 s.
    fn cancelled() -> (DashModel, Wire, FsdCommands, i64) {
        let mut m = robot(CANCEL, DriveState::Fsd, true);
        go_on(&mut m, None, 1_100_000);
        let (mut wire, mut c) = (Wire::default(), FsdCommands::new(Commander::new(87)));
        let nonce = c.fsd_cancel(&mut wire, &m, 1_000_000, m.fsd_session(), 1_100_000).unwrap();
        (m, wire, c, nonce)
    }

    #[test]
    fn a_cancel_is_one_value_as_of_the_press() {
        let (_, wire, _, nonce) = cancelled();
        assert_eq!(nonce, 88);
        assert_eq!(wire.sent, [["731204", "88", "fsd.cancel"]]);
        assert_eq!(wire.stamps, [1_000_000]);
    }

    #[test]
    fn a_cancel_needs_only_a_link_and_its_capability() {
        use FsdAvailability as A;
        let cancel = |m: &DashModel| availability(m, FsdCommandKind::Cancel);
        for caps in [0, 1, 63, 64, 65, 68] {
            assert_eq!(cancel(&robot(caps, DriveState::Fsd, true)), A::NotSupported, "caps {caps}");
        }
        let mut m = robot(CANCEL, DriveState::Fsd, false);
        assert_eq!(cancel(&m), A::Available);
        m.step(5_000_000);
        assert!(!m.is_live());
        let (mut wire, mut c) = (Wire::default(), FsdCommands::new(Commander::new(0)));
        assert!(c.fsd_cancel(&mut wire, &m, 0, None, 5_000_000).is_ok(), "stale after a hang");
        m.set_connected(false);
        assert_eq!(c.fsd_cancel(&mut wire, &m, 0, None, 5_000_000), Err(FsdSendError::Unavailable(A::NoLink)));
        assert_eq!(wire.sent.len(), 1);
    }

    #[test]
    fn an_unanswered_cancel_is_resent_once_as_of_the_same_stretch_of_fsd() {
        let (mut m, mut wire, mut c, nonce) = cancelled();
        let mut resent = Vec::new();
        for now in (1_120_000..4_000_000).step_by(20_000) {
            go_on(&mut m, None, now);
            c.update(&m, now);
            resent.extend(c.send_due_cancel(&mut wire, &m, now).map(|n| (n, now)));
        }
        assert_eq!(resent, [(CancelSent::Again, 1_400_000)]);
        assert_eq!(wire.sent[1], ["731204", "89", "fsd.cancel"]);
        assert_eq!((wire.sent.len(), wire.stamps[1]), (2, 1_350_000));
        assert_eq!(c.status(nonce), Some(CommandStatus::NoAnswer));
    }

    #[test]
    fn the_first_cancel_speaks_for_both() {
        use CommandStatus::{Applied, Pending, Refused};
        for (first, second, status) in [
            (None, Some(0), Applied),
            (Some(0), None, Applied),
            (None, Some(1), Pending),
            (Some(1), Some(1), Refused(AckResult::NotAllowed)),
        ] {
            let (mut m, mut wire, mut c, nonce) = cancelled();
            go_on(&mut m, None, 1_400_000);
            c.update(&m, 1_400_000);
            assert_eq!(c.send_due_cancel(&mut wire, &m, 1_400_000), Some(CancelSent::Again));
            let again = nonce + 1;
            for (nonce, code) in [(nonce, first), (again, second)] {
                code.into_iter().for_each(|code| ack(&mut m, nonce, code));
            }
            c.update(&m, 1_500_000);
            assert_eq!(c.status(nonce), Some(status), "{first:?} {second:?}");
        }
    }

    #[test]
    fn a_cancel_is_not_resent_into_anything_but_the_same_stretch_of_fsd() {
        use DriveState::{Fsd, Human};
        type Meanwhile = fn(&mut DashModel, i64);
        let meanwhile: [(&str, Meanwhile); 6] = [
            ("ended", |m, _| go_on(m, Some(Human), 1_200_000)),
            ("ended and started again", |m, _| {
                go_on(m, Some(Human), 1_200_000);
                go_on(m, Some(Fsd), 1_250_000);
            }),
            ("reconnected", |m, _| {
                m.set_connected(false);
                m.set_connected(true);
                m.apply(hello(731204, CANCEL), 1_200_000);
                go_on(m, Some(Fsd), 1_250_000);
            }),
            ("answered", |m, nonce| ack(m, nonce, 0)),
            ("refused", |m, nonce| ack(m, nonce, 1)),
            ("disconnected", |m, _| m.set_connected(false)),
        ];
        for (what, happens) in meanwhile {
            let (mut m, mut wire, mut c, nonce) = cancelled();
            happens(&mut m, nonce);
            for now in (1_300_000..3_000_000).step_by(20_000) {
                go_on(&mut m, None, now);
                c.update(&m, now);
                assert_eq!(c.send_due_cancel(&mut wire, &m, now), None, "{what}");
            }
            assert_eq!(wire.sent.len(), 1, "{what}");
        }
    }

    #[test]
    fn a_cancel_pressed_before_this_stretch_of_fsd_is_not_resent() {
        let (mut m, mut wire, mut c, _) = cancelled();
        c.fsd_cancel(&mut wire, &m, 1_000_000, None, 1_100_000).unwrap();
        for now in (1_120_000..3_000_000).step_by(20_000) {
            go_on(&mut m, None, now);
            c.update(&m, now);
            assert_eq!(c.send_due_cancel(&mut wire, &m, now), None);
        }
    }

    #[test]
    fn a_silent_robot_is_not_sent_the_cancel_again_before_it_is_heard() {
        let (mut m, mut wire, mut c, _) = cancelled();
        m.step(1_450_000);
        assert!(m.is_live());
        assert_eq!(c.send_due_cancel(&mut wire, &m, 1_450_000), None);
        go_on(&mut m, None, 1_500_000);
        assert!(c.send_due_cancel(&mut wire, &m, 1_500_000).is_some());
    }

    /// A cancel pressed at 1.0 s and lifted at 1.6 s, after another command stamped `newest`, with
    /// the robot heard last at 1.6 s.
    fn cancelled_behind(newest: i64) -> (DashModel, Wire, FsdCommands, i64) {
        let mut m = robot(CANCEL, DriveState::Fsd, true);
        go_on(&mut m, None, 1_600_000);
        let (mut wire, mut c) = (Wire { newest: Some(newest), ..Wire::default() }, FsdCommands::new(Commander::new(87)));
        let nonce = c.fsd_cancel(&mut wire, &m, 1_000_000, m.fsd_session(), 1_600_000).unwrap();
        (m, wire, c, nonce)
    }

    /// When and as of when a waiting cancel goes out, with the robot going on in FSD.
    fn sent_later(m: &mut DashModel, wire: &mut Wire, c: &mut FsdCommands) -> Vec<(CancelSent, i64, i64)> {
        let mut sent = Vec::new();
        for now in (1_620_000..4_000_000).step_by(20_000) {
            go_on(m, None, now);
            c.update(m, now);
            sent.extend(c.send_due_cancel(wire, m, now).map(|s| (s, now, *wire.stamps.last().unwrap())));
        }
        sent
    }

    #[test]
    fn a_cancel_behind_a_newer_command_counts_as_sent_with_it() {
        for (newest, stamp) in [(900_000, 1_000_000), (1_300_000, 1_300_000), (1_550_000, 1_550_000)] {
            let (_, wire, c, _) = cancelled_behind(newest);
            assert_eq!(wire.stamps, [stamp]);
            assert!(!c.cancel_waits());
        }
    }

    #[test]
    fn a_cancel_waits_until_the_robot_is_heard_past_the_newest_command() {
        let (mut m, mut wire, mut c, nonce) = cancelled_behind(1_590_000);
        assert!(wire.sent.is_empty() && c.cancel_waits());
        assert_eq!(c.status(nonce), Some(CommandStatus::Pending));
        let sent = sent_later(&mut m, &mut wire, &mut c);
        assert_eq!(sent, [(CancelSent::Late, 1_640_000, 1_590_000), (CancelSent::Again, 1_940_000, 1_890_000)]);
        assert_eq!(wire.sent, [["731204", "88", "fsd.cancel"], ["731204", "89", "fsd.cancel"]]);
    }

    #[test]
    fn a_cancel_waits_no_longer_than_that_behind_a_clock_that_runs_ahead() {
        let (mut m, mut wire, mut c, _) = cancelled_behind(60_000_000);
        let sent = sent_later(&mut m, &mut wire, &mut c);
        assert_eq!(sent, [(CancelSent::Late, 1_900_000, 60_000_000), (CancelSent::Again, 2_500_000, 60_000_000)]);
    }

    #[test]
    fn a_resent_cancel_is_no_older_than_the_newest_command() {
        let (mut m, mut wire, mut c, _) = cancelled();
        go_on(&mut m, None, 1_400_000);
        wire.newest = Some(1_390_000);
        assert_eq!(c.send_due_cancel(&mut wire, &m, 1_400_000), None);
        go_on(&mut m, None, 1_440_000);
        assert_eq!(c.send_due_cancel(&mut wire, &m, 1_440_000), Some(CancelSent::Again));
        assert_eq!(wire.stamps, [1_000_000, 1_390_000]);
    }

    #[test]
    fn a_waiting_cancel_never_reaches_another_stretch_of_fsd() {
        use DriveState::{Fsd, Human};
        type Meanwhile = fn(&mut DashModel);
        let meanwhile: [Meanwhile; 3] = [
            |m| go_on(m, Some(Human), 1_610_000),
            |m| {
                go_on(m, Some(Human), 1_605_000);
                go_on(m, Some(Fsd), 1_610_000);
            },
            |m| {
                m.set_connected(false);
                m.set_connected(true);
                m.apply(hello(731204, CANCEL), 1_610_000);
                go_on(m, Some(Fsd), 1_610_000);
            },
        ];
        for happens in meanwhile {
            let (mut m, mut wire, mut c, nonce) = cancelled_behind(1_590_000);
            happens(&mut m);
            assert_eq!(sent_later(&mut m, &mut wire, &mut c), []);
            assert!(wire.sent.is_empty());
            assert_eq!(c.status(nonce), Some(CommandStatus::NoAnswer));
        }
    }

    #[test]
    fn a_cancel_for_an_unknown_or_ended_stretch_of_fsd_is_never_raised() {
        let mut m = robot(CANCEL, DriveState::Fsd, true);
        let before = m.fsd_session();
        go_on(&mut m, Some(DriveState::Human), 1_200_000);
        go_on(&mut m, Some(DriveState::Fsd), 1_300_000);
        go_on(&mut m, None, 1_600_000);
        for (running, stamps) in [(None, &[1_000_000][..]), (before, &[])] {
            let mut wire = Wire { newest: Some(1_250_000), ..Wire::default() };
            let mut c = FsdCommands::new(Commander::new(0));
            c.fsd_cancel(&mut wire, &m, 1_000_000, running, 1_600_000).unwrap();
            assert_eq!(sent_later(&mut m.clone(), &mut wire, &mut c), []);
            assert_eq!(wire.stamps, stamps);
        }
    }

    #[test]
    fn an_engage_is_never_resent() {
        let mut m = robot(CANCEL, DriveState::Human, true);
        let (mut wire, mut c) = (Wire::default(), FsdCommands::new(Commander::new(0)));
        c.fsd_engage(&mut wire, &m, Instant::now(), 0).unwrap();
        for now in (0..3_000_000).step_by(20_000) {
            go_on(&mut m, Some(DriveState::Fsd), now);
            c.update(&m, now);
            assert_eq!(c.send_due_cancel(&mut wire, &m, now), None);
        }
        assert_eq!(wire.sent.len(), 1);
    }

    #[test]
    fn the_last_ack_repeated_after_a_reconnect_answers_only_its_own_command() {
        let mut m = robot(ENGAGE, DriveState::Human, true);
        let mut wire = Wire::default();
        let mut c = FsdCommands::new(Commander::new(0));
        let old = c.fsd_engage(&mut wire, &m, Instant::now(), 0).unwrap();
        ack(&mut m, old, 0);
        c.update(&m, 0);
        m.set_connected(false);
        m.set_connected(true);
        m.apply(hello(731204, ENGAGE), 0);
        m.apply(Sample::Motion(DashMotion::default()), 0);
        let new = c.fsd_engage(&mut wire, &m, Instant::now(), 0).unwrap();
        ack(&mut m, old, 0);
        c.update(&m, 0);
        assert_eq!(c.status(new), Some(CommandStatus::Pending));
        ack(&mut m, new, 1);
        ack(&mut m, old, 0);
        c.update(&m, 0);
        assert_eq!(
            c.status(new),
            Some(CommandStatus::Refused(AckResult::NotAllowed))
        );
        assert_eq!(wire.sent.len(), 2);
    }

    #[test]
    fn the_stance_goes_out_at_most_at_5_hz_while_dragging() {
        let m = robot(15, DriveState::Human, true);
        let mut wire = Wire::default();
        let mut c = FsdCommands::new(Commander::new(0));
        c.fsd_stance(&mut wire, &m, 10, 0).unwrap();
        assert_eq!(
            c.fsd_stance(&mut wire, &m, 20, 199_999),
            Err(FsdSendError::TooSoon)
        );
        c.fsd_stance(&mut wire, &m, 30, 200_000).unwrap();
        c.fsd_stance_release(&mut wire, &m, 40, 250_000).unwrap();
        let values: Vec<&str> = wire.sent.iter().map(|v| v[3].as_str()).collect();
        assert_eq!(values, ["10", "30", "40"]);
    }
}
