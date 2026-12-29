//! The `fsd.*` commands of this dashboard, one [`FsdCommands`] for starting self-driving and the
//! stance, sent like `auto.select` to the live link or the mock robot.

use std::time::{Duration, Instant};

use dash_core::dash::command::{CmdSink, Commander, NotSent};
use dash_core::dash::fsd::{
    CancelSent, CommandStatus, FsdAvailability, FsdCommandKind, FsdCommands, FsdSendError,
};
use dash_core::dash::wire::{AckResult, EndReason};
use dash_core::dash::{DashModel, DriveState, Link};
use gpui_kit::*;

use crate::mock::MockData;
use crate::wake::Signal;

const TICK: Duration = Duration::from_millis(20);
/// A robot a person drives does not move this fast by itself: somebody holds the stick.
const DRIVEN_MPS: f32 = 0.3;

fn log(line: impl std::fmt::Display) {
    eprintln!("comp-gpui: {} {line}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"));
}

struct NoRobot;

impl CmdSink for NoRobot {
    fn send_cmd(&mut self, _: Vec<String>, _: Option<Instant>) -> bool {
        false
    }
}

pub struct FsdService {
    pub commands: FsdCommands,
    data: Entity<MockData>,
    link: Link,
    drag: Option<i8>,
    released: Option<(i64, i8)>,
}

struct Handle(Entity<FsdService>);

impl Global for Handle {}

pub fn try_service(cx: &App) -> Option<Entity<FsdService>> {
    cx.try_global::<Handle>().map(|h| h.0.clone())
}

pub fn init(data: Entity<MockData>, commander: Commander, cx: &mut App) {
    let svc = cx.new(|cx| {
        cx.observe(&data, |s: &mut FsdService, _, cx| {
            s.log_link(cx);
            cx.notify();
        })
        .detach();
        FsdService {
            commands: FsdCommands::new(commander),
            link: data.read(cx).dash.link(),
            data,
            drag: None,
            released: None,
        }
    });
    cx.set_global(Handle(svc.clone()));
    let weak = svc.downgrade();
    let stirred = Signal::default();
    let notify = stirred.clone();
    cx.observe(&svc, move |_, _| notify.notify()).detach();
    cx.spawn(async move |cx| {
        let mut resting = false;
        loop {
            stirred.tick(TICK, resting, cx).await;
            let Some(svc) = weak.upgrade() else { break };
            resting = svc.update(cx, |s, cx| {
                s.tick(cx);
                s.data.read(cx).settled()
            });
        }
    })
    .detach();
}

impl FsdService {
    /// Asks the robot once to drive itself, for a tap at `tapped`, with the nonce of the command.
    /// Whether it does is only ever read from its state.
    pub fn engage(&mut self, tapped: Instant, cx: &mut Context<Self>) -> Result<i64, FsdSendError> {
        let asked = self.send(cx, |c, sink, m, now| c.fsd_engage(sink, m, tapped, now));
        if let Err(why) = asked {
            log(format_args!("fsd.engage: not sent, {why:?}"));
        }
        asked
    }

    /// Asks the robot to stop driving itself, for a finger that went down at `pressed` while it
    /// did so in `running`, if that is known, with the nonce of the command.
    pub fn cancel(
        &mut self,
        pressed: Instant,
        running: Option<u32>,
        cx: &mut Context<Self>,
    ) -> Result<i64, FsdSendError> {
        let asked = match self.data.read(cx).robot_us_at(pressed) {
            Some(at) => self.put(cx, |c, sink, m, now| c.fsd_cancel(sink, m, at, running, now)),
            None => Err(FsdSendError::NotSent(NotSent::NoLink)),
        };
        match asked {
            Ok(_) if self.commands.cancel_waits() => log("fsd.cancel: waits, a newer command was sent"),
            Ok(_) => {}
            Err(why) => log(format_args!("fsd.cancel: not sent, {why:?}")),
        }
        asked
    }

    /// Whether the robot took the command or has yet to answer it, as of the values received.
    pub fn not_refused(&mut self, nonce: i64, cx: &mut Context<Self>) -> bool {
        self.tick(cx);
        matches!(
            self.commands.status(nonce),
            Some(CommandStatus::Pending | CommandStatus::Applied)
        )
    }

    fn log_link(&mut self, cx: &App) {
        let link = self.data.read(cx).dash.link();
        let was = std::mem::replace(&mut self.link, link);
        if link != was {
            log(format_args!("robot link: {link:?}, was {was:?}"));
        }
    }

    /// Why a sent `fsd.engage` started nothing, in the robot's words where it gave any.
    pub fn why_not(&self, status: CommandStatus, cx: &App) -> SharedString {
        match status {
            CommandStatus::Refused(result) => refusal(result, &self.data.read(cx).dash),
            CommandStatus::NoAnswer => "No answer from the robot".into(),
            CommandStatus::RobotRestarted => "Robot restarted, tap again".into(),
            CommandStatus::Pending | CommandStatus::Applied => "Robot did not start".into(),
        }
    }

    /// Why the robot still drives itself after an `fsd.cancel`.
    pub fn why_not_stopped(&self, status: CommandStatus) -> SharedString {
        match status {
            CommandStatus::Pending | CommandStatus::NoAnswer => "No answer, use trim wheel",
            CommandStatus::RobotRestarted | CommandStatus::Refused(AckResult::WrongBootId) => {
                "Robot restarted, tap again"
            }
            CommandStatus::Applied | CommandStatus::Refused(_) => "Not stopped, use trim wheel",
        }
        .into()
    }

    pub fn why_not_sent(&self, error: FsdSendError, cx: &App) -> SharedString {
        match error {
            _ if self.data.read(cx).replay.is_some() => "This is a replay",
            FsdSendError::TooLate => "Too late, tap again",
            FsdSendError::Unavailable(FsdAvailability::NotSupported) => NOT_SUPPORTED,
            _ => "Not sent, tap again",
        }
        .into()
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        let before: Vec<i64> = self.commands.pending().map(|t| t.nonce).collect();
        let d = self.data.read(cx);
        self.commands.update(&d.dash, d.now_us());
        let mut settled = false;
        for t in before.iter().filter_map(|&n| self.commands.get(n)) {
            if t.status != CommandStatus::Pending {
                settled = true;
                let sent = [vec![t.command.name().to_owned()], t.command.args()].concat();
                log(format_args!("{}: {:?}", sent.join(" "), t.status));
            }
        }
        if settled {
            cx.notify();
        }
        let d = self.data.read(cx);
        let newest = d.nt_link.as_ref().and_then(|nt| nt.borrow().newest_cmd_us());
        if self.commands.cancel_due(&d.dash, newest, d.now_us()).is_some() {
            match self.put(cx, |c, sink, m, now| c.send_due_cancel(sink, m, now)) {
                Some(CancelSent::Late) => log("fsd.cancel: sent after the wait"),
                Some(CancelSent::Again) => log("fsd.cancel: no answer yet, sent again"),
                None => log("fsd.cancel: not sent"),
            }
        }
    }

    fn send<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut FsdCommands, &mut dyn CmdSink, &DashModel, i64) -> R,
    ) -> R {
        self.data.update(cx, |d, _| d.dash.step(d.now_us()));
        self.put(cx, f)
    }

    /// [`Self::send`] by what the last values received said, however old they are by now: the
    /// newer ones may still wait behind the tap that asks for this.
    fn put<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut FsdCommands, &mut dyn CmdSink, &DashModel, i64) -> R,
    ) -> R {
        let commands = &mut self.commands;
        let out = self.data.update(cx, |d, cx| {
            let now = d.now_us();
            d.stirred = Instant::now();
            let out = match d.nt_link.clone() {
                Some(nt) => f(commands, &mut *nt.borrow_mut(), &d.dash, now),
                None if d.replay.is_some() => f(commands, &mut NoRobot, &d.dash, now),
                None => f(commands, &mut d.robot, &d.dash, now),
            };
            cx.notify();
            out
        });
        cx.notify();
        out
    }
}

const NOT_SUPPORTED: &str = "Not supported on this robot";

fn refusal(result: AckResult, m: &DashModel) -> SharedString {
    let text = match result {
        AckResult::NotAllowed => match m.reported_state() {
            Some(DriveState::Parked | DriveState::Hold | DriveState::Fault) => "Robot is disabled",
            Some(DriveState::Estop) => "Robot is e-stopped",
            Some(DriveState::Auto) => "Auto is running",
            Some(DriveState::Test) => "Robot is in test mode",
            Some(DriveState::Human) if stick_in_use(m) => "Center the stick",
            _ => "Robot is not ready",
        },
        AckResult::EngageRefused => "No safe path right now",
        AckResult::UnknownCommand => NOT_SUPPORTED,
        AckResult::WrongBootId => "Robot restarted, tap again",
        other => return format!("Robot refused (code {})", other.to_wire()).into(),
    };
    text.into()
}

/// The robot does not say that the stick keeps it from driving itself. After a takeover it stays
/// so until the stick is centered, and a robot that moves under a person has its stick held.
fn stick_in_use(m: &DashModel) -> bool {
    m.fsd().is_some_and(|f| f.live && f.ended == EndReason::DriverTakeover)
        || m.motion().is_some_and(|s| s.value.vx.hypot(s.value.vy) > DRIVEN_MPS)
}

#[expect(
    dead_code,
    reason = "the stance plumbing stays, nothing on the dashboard sets it"
)]
impl FsdService {
    pub fn stance_enabled(&self, cx: &App) -> bool {
        let d = self.data.read(cx);
        d.dash.fsd().is_some_and(|f| f.live)
            && self.commands.availability(&d.dash, FsdCommandKind::Stance)
                == FsdAvailability::Available
    }

    pub fn drag_stance(&mut self, offense: i8, cx: &mut Context<Self>) {
        self.drag = Some(offense);
        let _ = self.send(cx, |c, sink, m, now| c.fsd_stance(sink, m, offense, now));
    }

    pub fn release_stance(&mut self, offense: i8, cx: &mut Context<Self>) {
        self.drag = None;
        let sent = self.send(cx, |c, sink, m, now| {
            c.fsd_stance_release(sink, m, offense, now)
        });
        self.released = sent.ok().map(|nonce| (nonce, offense));
    }

    /// The finger's value while dragging, the released value until the robot answers it, else
    /// the robot's echo.
    pub fn shown_stance(&self, echo: i8) -> i8 {
        if let Some(v) = self.drag {
            return v;
        }
        self.released
            .filter(|(nonce, _)| self.commands.status(*nonce) == Some(CommandStatus::Pending))
            .map_or(echo, |(_, v)| v)
    }
}
