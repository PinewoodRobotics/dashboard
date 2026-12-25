//! The `fsd.*` commands of this dashboard, one [`FsdCommands`] for the HUD's tap-to-go and the
//! stance, sent like `auto.select` to the live link or the mock robot.

use std::time::{Duration, Instant};

use dash_core::dash::DashModel;
use dash_core::dash::command::{CmdSink, Commander};
use dash_core::dash::fsd::{
    CommandStatus, FsdAvailability, FsdCommandKind, FsdCommands, FsdSendError,
};
use dash_core::field::frame;
use gpui_kit::*;

use crate::mock::MockData;
use crate::wake::Signal;

const TICK: Duration = Duration::from_millis(20);

struct NoRobot;

impl CmdSink for NoRobot {
    fn send_cmd(&mut self, _: Vec<String>) -> bool {
        false
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TapResult {
    /// The robot has no FSD to send to, or this is a replay.
    Ignored,
    Unavailable(FsdAvailability),
    OutsideField,
    NotSent(FsdSendError),
    Sent {
        nonce: i64,
        at: [f64; 2],
    },
}

pub fn on_field([x, y]: [f64; 2]) -> bool {
    (0.0..=frame::FIELD_LENGTH_M).contains(&x) && (0.0..=frame::FIELD_WIDTH_M).contains(&y)
}

pub struct FsdService {
    pub commands: FsdCommands,
    data: Entity<MockData>,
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
        cx.observe(&data, |_, _, cx| cx.notify()).detach();
        FsdService {
            commands: FsdCommands::new(commander),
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
    fn tick(&mut self, cx: &mut Context<Self>) {
        let before: Vec<i64> = self.commands.pending().map(|t| t.nonce).collect();
        let d = self.data.read(cx);
        self.commands.update(&d.dash, d.now_us());
        let mut settled = false;
        for t in before.iter().filter_map(|&n| self.commands.get(n)) {
            if t.status != CommandStatus::Pending {
                settled = true;
                let (name, args) = (t.command.name(), t.command.args().join(" "));
                eprintln!("comp-gpui: {name} {args}: {:?}", t.status);
            }
        }
        if settled {
            cx.notify();
        }
    }

    fn send<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut FsdCommands, &mut dyn CmdSink, &DashModel, i64) -> R,
    ) -> R {
        let commands = &mut self.commands;
        let out = self.data.update(cx, |d, cx| {
            let now = d.now_us();
            d.stirred = Instant::now();
            d.dash.step(now);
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

    /// A tap on the field at `field` (blue-origin metres), `None` when it missed the floor.
    pub fn tap(&mut self, field: Option<[f64; 2]>, cx: &mut Context<Self>) -> TapResult {
        let d = self.data.read(cx);
        if d.dash.fsd().is_none() || d.replay.is_some() {
            return TapResult::Ignored;
        }
        match self.commands.availability(&d.dash, FsdCommandKind::Goto) {
            FsdAvailability::Available => {}
            a => return TapResult::Unavailable(a),
        }
        let Some(at) = field.filter(|&p| on_field(p)) else {
            return TapResult::OutsideField;
        };
        match self.send(cx, |c, sink, m, now| {
            c.fsd_goto(sink, m, at[0], at[1], None, now)
        }) {
            Ok(nonce) => TapResult::Sent { nonce, at },
            Err(e) => TapResult::NotSent(e),
        }
    }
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

#[cfg(test)]
mod tests {
    use super::on_field;

    #[test]
    fn the_field_is_the_blue_origin_rectangle() {
        assert!(on_field([0.0, 0.0]));
        assert!(on_field([16.5, 8.0]));
        assert!(!on_field([-0.01, 4.0]));
        assert!(!on_field([8.0, 8.1]));
        assert!(!on_field([16.6, 4.0]));
    }
}
