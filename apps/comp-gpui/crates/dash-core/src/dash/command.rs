//! Dashboard to robot (section 11): every command is one `/dash/cmd` value with a nonce never used
//! before in this run, published only while the link is live, never queued and never resent, but
//! for one `fsd.cancel` ([`super::fsd`]). A retry is a new command. ntcore drops a value equal to its topic's last one, so an identical
//! resend would never reach the robot.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use super::model::DashModel;
use super::wire::{self, AckResult};

pub const ACK_TIMEOUT_US: i64 = 1_500_000;
const NONCE_MAX: i64 = i32::MAX as i64;

/// Where command values go: the NT client's `/dash/cmd` publisher, or the fixtures' mock robot. Returns
/// false when the value was not sent. A value still waiting inside the dashboard after `send_by` is
/// dropped.
pub trait CmdSink {
    fn send_cmd(&mut self, value: Vec<String>, send_by: Option<Instant>) -> bool;

    /// Sends the value with this NT server timestamp instead of the time it is sent.
    fn send_cmd_as_of(&mut self, _value: Vec<String>, _stamp_us: i64) -> bool {
        false
    }

    /// The NT server timestamp of the newest `/dash/cmd` value known, whoever sent it. NT drops
    /// one stamped earlier without a word.
    fn newest_cmd_us(&self) -> Option<i64> {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotSent {
    NoLink,
    NoContract,
    Refused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sent {
    pub nonce: i64,
    pub boot_id: i64,
    pub at_us: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Waiting,
    Acked(AckResult),
    NoAnswer,
    RobotRestarted,
}

/// The dashboard's one nonce sequence. Clones share it, so `auto.select` and `fsd.*` built from
/// clones of one `Commander` never reuse a nonce in this run.
#[derive(Clone, Debug)]
pub struct Commander {
    next: Arc<AtomicI64>,
}

impl Commander {
    pub fn new(seed: u64) -> Self {
        Self {
            next: Arc::new(AtomicI64::new(1 + (seed % NONCE_MAX as u64) as i64)),
        }
    }

    pub fn from_time() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        Self::new(nanos.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 11)
    }

    fn take_nonce(&mut self) -> i64 {
        let mut n = self.next.load(Ordering::Relaxed);
        loop {
            let next = if n >= NONCE_MAX { 1 } else { n + 1 };
            match self
                .next
                .compare_exchange_weak(n, next, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => return n,
                Err(current) => n = current,
            }
        }
    }

    pub fn send(
        &mut self,
        sink: &mut dyn CmdSink,
        model: &DashModel,
        name: &str,
        args: &[String],
        now_us: i64,
        send_by: Option<Instant>,
    ) -> Result<Sent, NotSent> {
        if !model.is_live() {
            return Err(NotSent::NoLink);
        }
        let sent = self.number(model, now_us)?;
        if !sink.send_cmd(wire::encode_cmd(sent.boot_id, sent.nonce, name, args), send_by) {
            return Err(NotSent::Refused);
        }
        Ok(sent)
    }

    /// A command for [`send_as_of`]. The link need not be live, only connected: after a hang the
    /// robot's values may still wait inside the dashboard.
    pub fn prepare(&mut self, model: &DashModel, now_us: i64) -> Result<Sent, NotSent> {
        if !model.connected() {
            return Err(NotSent::NoLink);
        }
        self.number(model, now_us)
    }

    fn number(&mut self, model: &DashModel, now_us: i64) -> Result<Sent, NotSent> {
        let boot_id = model.hello().ok_or(NotSent::NoContract)?.boot_id;
        Ok(Sent { nonce: self.take_nonce(), boot_id, at_us: now_us })
    }
}

/// Sends a [`Commander::prepare`]d command so that it counts as sent at `stamp_us` on the robot's
/// clock.
pub fn send_as_of(sink: &mut dyn CmdSink, sent: &Sent, name: &str, stamp_us: i64) -> Result<(), NotSent> {
    let value = wire::encode_cmd(sent.boot_id, sent.nonce, name, &[]);
    sink.send_cmd_as_of(value, stamp_us).then_some(()).ok_or(NotSent::Refused)
}

/// An ack with the command's nonce wins; then a changed `boot_id`; then the timeout.
pub fn answer(sent: &Sent, model: &DashModel, now_us: i64) -> Answer {
    if let Some(ack) = model.acks().filter(|a| a.nonce == sent.nonce).last() {
        return Answer::Acked(ack.result);
    }
    if model.boot_id().is_some_and(|b| b != sent.boot_id) {
        return Answer::RobotRestarted;
    }
    if now_us - sent.at_us >= ACK_TIMEOUT_US {
        return Answer::NoAnswer;
    }
    Answer::Waiting
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dash::model::Sample;
    use crate::dash::wire::{Ack, DashMotion, Hello};

    #[derive(Default)]
    struct Wire {
        sent: Vec<Vec<String>>,
        up: bool,
    }

    impl CmdSink for Wire {
        fn send_cmd(&mut self, value: Vec<String>, _: Option<Instant>) -> bool {
            if self.up {
                self.sent.push(value);
            }
            self.up
        }
    }

    fn live(boot_id: i64) -> DashModel {
        let mut m = DashModel::new();
        m.set_connected(true);
        m.apply(
            Sample::Hello(Hello {
                core_major: 1,
                core_minor: 0,
                season: 2027,
                game_rev: 0,
                boot_id,
                caps: 0,
            }),
            0,
        );
        m.apply(Sample::Motion(DashMotion::default()), 0);
        m
    }

    #[test]
    fn every_value_is_unique_even_for_an_identical_retry() {
        let model = live(77);
        let mut wire = Wire {
            up: true,
            ..Default::default()
        };
        let mut c = Commander::new(41);
        let args = ["Left".to_string()];
        let a = c
            .send(&mut wire, &model, wire::AUTO_SELECT, &args, 0, None)
            .unwrap();
        let b = c
            .send(&mut wire, &model, wire::AUTO_SELECT, &args, 10, None)
            .unwrap();
        assert_eq!((a.nonce, b.nonce), (42, 43));
        assert_eq!(wire.sent[0], ["77", "42", "auto.select", "Left"]);
        assert_eq!(wire.sent[1], ["77", "43", "auto.select", "Left"]);
        assert_ne!(wire.sent[0], wire.sent[1]);
    }

    #[test]
    fn nonces_stay_positive_31_bit_and_wrap_to_one() {
        let mut c = Commander::new(NONCE_MAX as u64 - 2);
        assert_eq!(
            [c.take_nonce(), c.take_nonce(), c.take_nonce()],
            [NONCE_MAX - 1, NONCE_MAX, 1]
        );
        for _ in 0..50 {
            let n = Commander::from_time().take_nonce();
            assert!((1..=NONCE_MAX).contains(&n));
        }
    }

    #[test]
    fn clones_share_one_nonce_sequence() {
        let mut a = Commander::new(9);
        let mut b = a.clone();
        assert_eq!(
            [a.take_nonce(), b.take_nonce(), a.take_nonce()],
            [10, 11, 12]
        );
    }

    #[test]
    fn nothing_is_sent_without_a_live_link_or_a_contract() {
        let mut wire = Wire {
            up: true,
            ..Default::default()
        };
        let mut c = Commander::new(0);
        let mut m = live(1);
        m.set_connected(false);
        assert_eq!(c.send(&mut wire, &m, "x", &[], 0, None), Err(NotSent::NoLink));
        let mut m = DashModel::new();
        m.set_connected(true);
        m.apply(Sample::Motion(DashMotion::default()), 0);
        assert_eq!(c.send(&mut wire, &m, "x", &[], 0, None), Err(NotSent::NoLink));
        assert!(wire.sent.is_empty(), "nothing queued");
        wire.up = false;
        assert_eq!(
            c.send(&mut wire, &live(1), "x", &[], 0, None),
            Err(NotSent::Refused)
        );
    }

    #[test]
    fn an_ack_a_restart_or_the_timeout_answers() {
        let mut model = live(5);
        let mut wire = Wire {
            up: true,
            ..Default::default()
        };
        let mut c = Commander::new(9);
        let sent = c
            .send(&mut wire, &model, wire::AUTO_SELECT, &[], 0, None)
            .unwrap();
        assert_eq!(answer(&sent, &model, ACK_TIMEOUT_US - 1), Answer::Waiting);
        assert_eq!(answer(&sent, &model, ACK_TIMEOUT_US), Answer::NoAnswer);
        model.apply(
            Sample::Ack(Ack {
                nonce: sent.nonce + 1000,
                result: AckResult::Applied,
            }),
            0,
        );
        assert_eq!(
            answer(&sent, &model, 0),
            Answer::Waiting,
            "another command's ack"
        );
        model.apply(
            Sample::Ack(Ack {
                nonce: sent.nonce,
                result: AckResult::NotAllowed,
            }),
            0,
        );
        assert_eq!(
            answer(&sent, &model, 0),
            Answer::Acked(AckResult::NotAllowed)
        );

        let late = c
            .send(&mut wire, &model, wire::AUTO_SELECT, &[], 0, None)
            .unwrap();
        model.set_connected(false);
        model.set_connected(true);
        model.apply(
            Sample::Hello(Hello {
                core_major: 1,
                core_minor: 0,
                season: 2027,
                game_rev: 0,
                boot_id: 6,
                caps: 0,
            }),
            0,
        );
        assert_eq!(answer(&late, &model, 0), Answer::RobotRestarted);
    }
}
