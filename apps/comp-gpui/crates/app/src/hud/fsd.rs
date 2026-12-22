//! FSD on the HUD: the top-centre slot (a dim marker while FSD could take over, "FSD" while it
//! drives), a brief stance meter when the stance changes, one short line for what just happened,
//! and the tapped target and the robot's pin on the floor.

use dash_core::dash::fsd::{CommandStatus, FsdAvailability, FsdCommands, FsdSendError};
use dash_core::dash::wire::AckResult;
use dash_core::dash::{
    DashModel, DriveState, EndCue, EndReason, FsdEnd, FsdRefusal, FsdStatus, FsdView,
    RefusalSource, Trip,
};
use gpui_kit::*;

use super::tap::Lens;
use crate::fsd::TapResult;
use crate::icons::lucide;
use crate::theme::{BLACK, HUD_DESIGN, INTER, WHITE, alpha, hex, u, weight};

pub const AI_BLUE: Rgba = hex(0x1a73ff);
const GRAY: Rgba = hex(0xa1a1aa);
const AMBER: Rgba = hex(0xffb224);
const DIM: Rgba = alpha(WHITE, 0.42);
const SLOT_TOP: f32 = 40.0;
const UNIT_H: f32 = 64.0;
const RADIUS: f32 = 6.0;
const PAD_X: f32 = 24.0;

pub const STANCE_SHOW_US: i64 = 1_500_000;
pub const FADE_US: i64 = 300_000;
const NOTE_US: i64 = 2_000_000;
const END_NOTE_US: i64 = 3_000_000;
const SOLID_HOLD_US: i64 = 1_200_000;
const FAILED_HOLD_US: i64 = 2_000_000;

/// 1 while held, then down to 0 over [`FADE_US`].
pub fn fade(elapsed_us: i64, hold_us: i64) -> f32 {
    if elapsed_us < 0 {
        return 0.0;
    }
    let past = (elapsed_us - hold_us) as f32 / FADE_US as f32;
    (1.0 - past.max(0.0)).clamp(0.0, 1.0)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct StanceReadout {
    last: Option<i8>,
    changed_us: Option<i64>,
}

impl StanceReadout {
    /// The first value after none only sets where it starts: a connect is not a change.
    pub fn observe(&mut self, stance: Option<i8>, now_us: i64) {
        if let (Some(before), Some(now)) = (self.last, stance)
            && before != now
        {
            self.changed_us = Some(now_us);
        }
        self.last = stance;
    }

    pub fn opacity(&self, now_us: i64) -> f32 {
        self.changed_us
            .map_or(0.0, |at| fade(now_us - at, STANCE_SHOW_US))
    }

    pub fn value(&self) -> Option<i8> {
        self.last
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Waiting,
    Solid,
    Failed(String),
}

pub fn outcome(status: CommandStatus) -> Outcome {
    match status {
        CommandStatus::Pending => Outcome::Waiting,
        CommandStatus::Applied => Outcome::Solid,
        CommandStatus::Refused(r) => Outcome::Failed(refusal(r)),
        CommandStatus::NoAnswer => Outcome::Failed("No answer from robot".into()),
        CommandStatus::RobotRestarted => Outcome::Failed("Robot restarted, not confirmed".into()),
    }
}

fn refusal(r: AckResult) -> String {
    match r {
        AckResult::EngageRefused => "Blocked: no safe route right now".into(),
        AckResult::NotAllowed => "Robot says not now".into(),
        AckResult::BadArguments => "Robot says outside the field".into(),
        AckResult::UnknownCommand => "This robot has no FSD commands".into(),
        AckResult::WrongBootId => "Robot restarted, not confirmed".into(),
        AckResult::Malformed => "Robot could not read it".into(),
        AckResult::Applied => "Applied".into(),
        AckResult::Other(n) => format!("Robot refused (code {n})"),
    }
}

pub fn unavailable(a: FsdAvailability) -> Option<&'static str> {
    Some(match a {
        FsdAvailability::Available => return None,
        FsdAvailability::NoLink => "No link to the robot",
        FsdAvailability::NoContract | FsdAvailability::NoFsdValue => "Waiting for the robot",
        FsdAvailability::NotSupported | FsdAvailability::RobotRejects => "This robot has no FSD",
        FsdAvailability::DriveState(Some(DriveState::Estop)) => "Robot is e-stopped",
        FsdAvailability::DriveState(Some(DriveState::Fault)) => "Robot is disabled",
        FsdAvailability::DriveState(Some(DriveState::Auto)) => "Not during auto",
        FsdAvailability::DriveState(_) => "FSD needs teleop",
        FsdAvailability::NotLocalized => "Robot is not localized",
    })
}

fn not_sent(e: FsdSendError) -> &'static str {
    match e {
        FsdSendError::Unavailable(a) => unavailable(a).unwrap_or("Not sent"),
        FsdSendError::BadArguments => "Tap inside the field",
        FsdSendError::TooSoon | FsdSendError::NotSent(_) => "Could not send to the robot",
    }
}

/// What to say when FSD ends, and whether it is urgent: the driver did not start it.
pub fn end_note(end: &FsdEnd) -> Option<(String, bool)> {
    let cue = end.cue();
    if cue == EndCue::Nothing {
        return None;
    }
    let text = match end.reason {
        Some(EndReason::DriverTakeover) => "You took over".into(),
        Some(EndReason::Reached) => "FSD: reached".into(),
        Some(EndReason::Cleared) => "FSD: cleared".into(),
        Some(EndReason::NoRoute) => "FSD: no route".into(),
        Some(EndReason::GaveUp) => "FSD gave up".into(),
        Some(EndReason::InputLost) => "FSD lost its inputs".into(),
        Some(EndReason::SafetyGaveUp) => "FSD: safety stop".into(),
        Some(EndReason::Unknown(n)) => format!("FSD ended: unknown reason {n}"),
        Some(EndReason::None | EndReason::Disabled) | None => "FSD ended".into(),
    };
    Some((text, cue == EndCue::FallingChimeUrgent))
}

/// What to say when the robot refuses an engage. Never for a tap: its ack already said it.
pub fn refusal_note(r: &FsdRefusal) -> Option<String> {
    if r.source == RefusalSource::Command {
        return None;
    }
    Some(match r.reason {
        AckResult::EngageRefused => "FSD refused: unsafe to engage".into(),
        AckResult::NotAllowed => "FSD not available now".into(),
        other => format!("FSD refused (code {})", other.to_wire()),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Empty,
    Available,
    Engaged,
}

pub fn slot(drive: Option<DriveState>, available: bool) -> Slot {
    if drive == Some(DriveState::Fsd) {
        Slot::Engaged
    } else if available {
        Slot::Available
    } else {
        Slot::Empty
    }
}

#[derive(Clone, Debug)]
struct Note {
    text: SharedString,
    urgent: bool,
    at_us: i64,
    hold_us: i64,
}

impl Note {
    fn opacity(&self, now_us: i64) -> f32 {
        fade(now_us - self.at_us, self.hold_us)
    }
}

#[derive(Clone, Debug)]
struct TapMark {
    at: [f64; 2],
    nonce: i64,
    outcome: Outcome,
    settled_us: Option<i64>,
}

impl TapMark {
    fn opacity(&self, now_us: i64) -> f32 {
        let hold = match self.outcome {
            Outcome::Waiting => return 1.0,
            Outcome::Solid => SOLID_HOLD_US,
            Outcome::Failed(_) => FAILED_HOLD_US,
        };
        self.settled_us.map_or(1.0, |at| fade(now_us - at, hold))
    }
}

/// What the HUD shows of FSD, from the model and the commands this dashboard sent.
#[derive(Default)]
pub struct FsdHud {
    stance: StanceReadout,
    tap: Option<TapMark>,
    note: Option<Note>,
    end_seen: Option<Option<u32>>,
    refusal_seen: Option<Option<u32>>,
}

/// The robot's state the slot and the pin are drawn from.
#[derive(Clone, Copy, Debug)]
pub struct Shown {
    pub drive: Option<DriveState>,
    pub available: bool,
    pub fsd: Option<FsdView>,
}

impl FsdHud {
    pub fn update(&mut self, dash: &DashModel, commands: Option<&FsdCommands>, now_us: i64) {
        self.stance.observe(dash.fsd().map(|f| f.stance), now_us);
        let end = dash.fsd_end();
        let seq = end.map(|e| e.seq);
        match self.end_seen {
            None => self.end_seen = Some(seq),
            Some(seen) if seen != seq => {
                self.end_seen = Some(seq);
                if let Some((text, urgent)) = end.as_ref().and_then(end_note) {
                    self.note = Some(Note {
                        text: text.into(),
                        urgent,
                        at_us: now_us,
                        hold_us: END_NOTE_US,
                    });
                }
            }
            Some(_) => {}
        }
        let refusal = dash.fsd_refusal();
        let seq = refusal.map(|r| r.seq);
        if self.refusal_seen.is_some_and(|seen| seen != seq)
            && dash.is_live()
            && let Some(text) = refusal.as_ref().and_then(refusal_note)
        {
            self.note = Some(Note {
                text: text.into(),
                urgent: false,
                at_us: now_us,
                hold_us: NOTE_US,
            });
        }
        self.refusal_seen = Some(seq);
        if let Some(tap) = &mut self.tap
            && tap.outcome == Outcome::Waiting
        {
            let status = commands.and_then(|c| c.status(tap.nonce));
            let now = status.map_or(Outcome::Failed("Not confirmed".into()), outcome);
            if now != Outcome::Waiting {
                if let Outcome::Failed(text) = &now {
                    self.note = Some(Note {
                        text: text.clone().into(),
                        urgent: false,
                        at_us: now_us,
                        hold_us: NOTE_US,
                    });
                }
                tap.outcome = now;
                tap.settled_us = Some(now_us);
            }
        }
        if self.tap.as_ref().is_some_and(|t| t.opacity(now_us) <= 0.0) {
            self.tap = None;
        }
        if self.note.as_ref().is_some_and(|n| n.opacity(now_us) <= 0.0) {
            self.note = None;
        }
    }

    pub fn on_tap(&mut self, result: TapResult, now_us: i64) {
        let say = |text: &'static str| Note {
            text: text.into(),
            urgent: false,
            at_us: now_us,
            hold_us: NOTE_US,
        };
        match result {
            TapResult::Ignored => {}
            TapResult::Unavailable(a) => self.note = unavailable(a).map(say),
            TapResult::OutsideField => self.note = Some(say("Tap inside the field")),
            TapResult::NotSent(e) => self.note = Some(say(not_sent(e))),
            TapResult::Sent { nonce, at } => {
                self.note = None;
                self.tap = Some(TapMark {
                    at,
                    nonce,
                    outcome: Outcome::Waiting,
                    settled_us: None,
                });
            }
        }
    }

    pub fn animating(&self, now_us: i64) -> bool {
        self.tap.is_some() || self.note.is_some() || self.stance.opacity(now_us) > 0.0
    }

    pub fn top(&self, shown: Shown, now_us: i64) -> Option<Div> {
        let slot = slot(shown.drive, shown.available);
        let stance = self.stance.value().filter(|_| shown.fsd.is_some());
        let stance_opacity = self.stance.opacity(now_us);
        let meter = stance
            .filter(|_| stance_opacity > 0.0)
            .map(|s| stance_meter(s).opacity(stance_opacity));
        let note = self
            .note
            .as_ref()
            .map(|n| note_line(n).opacity(n.opacity(now_us)));
        if slot == Slot::Empty && meter.is_none() && note.is_none() {
            return None;
        }
        let slot = div()
            .h(u(UNIT_H))
            .flex()
            .items_center()
            .children(match slot {
                Slot::Empty => None,
                Slot::Available => Some(available_marker()),
                Slot::Engaged => Some(engaged_label()),
            });
        Some(
            div()
                .absolute()
                .left_0()
                .top(u(SLOT_TOP))
                .w(u(HUD_DESIGN.width))
                .flex()
                .flex_col()
                .items_center()
                .gap(u(8.))
                .font_family(INTER)
                .child(slot)
                .children(meter)
                .children(note),
        )
    }

    pub fn floor(&self, shown: Shown, lens: Option<Lens>, now_us: i64) -> Vec<AnyElement> {
        let Some(lens) = lens else {
            return Vec::new();
        };
        let pin = shown.fsd.and_then(|f| {
            let target = f.target?;
            let look = match (f.trip, f.status) {
                (Trip::None, _) => return None,
                (_, FsdStatus::Driving) => PinLook::Driving,
                (_, FsdStatus::Unreachable) => PinLook::Unreachable,
                (_, FsdStatus::Arrived) => PinLook::Arrived,
                _ => return None,
            };
            Some((
                [target.x_m, target.y_m],
                look,
                if f.live { 1.0 } else { 0.42 },
            ))
        });
        let tap = self.tap.as_ref().and_then(|t| {
            let look = match &t.outcome {
                Outcome::Waiting => PinLook::Tapped,
                Outcome::Solid if pin.is_some() => return None,
                Outcome::Solid => PinLook::Driving,
                Outcome::Failed(_) => PinLook::Failed,
            };
            Some((t.at, look, t.opacity(now_us)))
        });
        [pin, tap]
            .into_iter()
            .flatten()
            .filter_map(|(at, look, opacity)| {
                let [x, y] = lens.screen_of(at)?;
                let inside =
                    (0.0..=HUD_DESIGN.width).contains(&x) && (0.0..=HUD_DESIGN.height).contains(&y);
                inside.then(|| marker(look, x, y).opacity(opacity).into_any_element())
            })
            .collect()
    }
}

fn tracked(text: &str, size: f32, w: u16, tracking_em: f32, color: Rgba) -> Div {
    div()
        .flex()
        .flex_row()
        .font_weight(weight(w))
        .text_size(u(size))
        .line_height(u(size * 1.2))
        .text_color(color)
        .whitespace_nowrap()
        .children(text.chars().map(move |c| {
            div()
                .flex_none()
                .mr(u(size * tracking_em))
                .child(c.to_string())
        }))
}

fn engaged_label() -> Div {
    div()
        .h(u(UNIT_H))
        .pl(u(PAD_X + 5.))
        .pr(u(PAD_X))
        .flex()
        .items_center()
        .rounded(u(RADIUS))
        .bg(alpha(BLACK, 0.86))
        .border(u(1.))
        .border_color(alpha(AI_BLUE, 0.7))
        .child(tracked("FSD", 40., 700, 0.12, AI_BLUE))
}

fn available_marker() -> Div {
    div()
        .h(u(40.))
        .pl(u(16. + 2.6))
        .pr(u(16.))
        .flex()
        .items_center()
        .rounded(u(RADIUS))
        .bg(alpha(BLACK, 0.6))
        .border(u(1.))
        .border_color(alpha(WHITE, 0.2))
        .child(tracked("FSD", 22., 700, 0.12, DIM))
}

const METER_W: f32 = 224.0;

fn stance_meter(stance: i8) -> Div {
    let t = (f32::from(stance) + 100.0) / 200.0;
    let side =
        |text: &str, lit: bool| tracked(text, 18., 600, 0.12, if lit { WHITE } else { GRAY });
    let track = div()
        .relative()
        .w(u(METER_W))
        .h(u(24.))
        .child(
            div()
                .absolute()
                .left_0()
                .top(u(11.5))
                .w(u(METER_W))
                .h(u(1.))
                .bg(alpha(WHITE, 0.35)),
        )
        .child(
            div()
                .absolute()
                .left(u(METER_W / 2. - 0.5))
                .top(u(6.))
                .w(u(1.))
                .h(u(12.))
                .bg(alpha(WHITE, 0.35)),
        )
        .child(
            div()
                .absolute()
                .left(u(t * METER_W - 3.))
                .top_0()
                .w(u(6.))
                .h(u(24.))
                .rounded(u(3.))
                .bg(WHITE),
        );
    div()
        .h(u(48.))
        .px(u(16.))
        .flex()
        .items_center()
        .gap(u(16.))
        .rounded(u(RADIUS))
        .bg(alpha(BLACK, 0.86))
        .border(u(1.))
        .border_color(alpha(WHITE, 0.2))
        .child(side("DEF", stance < 0))
        .child(track)
        .child(side("OFF", stance > 0))
}

fn note_line(n: &Note) -> Div {
    let (icon, ink, edge) = if n.urgent {
        ("triangle-alert", AMBER, alpha(AMBER, 0.7))
    } else {
        ("route", GRAY, alpha(WHITE, 0.2))
    };
    div()
        .h(u(48.))
        .pl(u(16.))
        .pr(u(20.))
        .flex()
        .items_center()
        .gap(u(12.))
        .rounded(u(RADIUS))
        .bg(alpha(BLACK, 0.86))
        .border(u(1.))
        .border_color(edge)
        .child(lucide(icon, 24., ink))
        .child(
            div()
                .font_weight(weight(600))
                .text_size(u(24.))
                .line_height(u(32.))
                .text_color(WHITE)
                .whitespace_nowrap()
                .child(n.text.clone()),
        )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PinLook {
    Tapped,
    Driving,
    Unreachable,
    Arrived,
    Failed,
}

fn marker(look: PinLook, x: f32, y: f32) -> Div {
    const R: f32 = 20.0;
    let ring = |color: Rgba| {
        div()
            .absolute()
            .left(u(x - R))
            .top(u(y - R))
            .size(u(2. * R))
            .rounded_full()
            .border(u(3.))
            .border_color(color)
            .flex()
            .items_center()
            .justify_center()
    };
    let dot = |color: Rgba, size: f32| div().size(u(size)).rounded_full().bg(color);
    match look {
        PinLook::Tapped => ring(AI_BLUE).bg(alpha(BLACK, 0.35)),
        PinLook::Driving => ring(WHITE).bg(AI_BLUE),
        PinLook::Unreachable => ring(AMBER).bg(alpha(BLACK, 0.5)).child(dot(AMBER, 10.)),
        PinLook::Arrived => ring(WHITE).bg(AI_BLUE).child(lucide("check", 22., WHITE)),
        PinLook::Failed => ring(GRAY)
            .bg(alpha(BLACK, 0.5))
            .child(lucide("x", 22., GRAY)),
    }
}

#[cfg(test)]
mod tests {
    use dash_core::dash::fsd::{CommandStatus, FsdAvailability};
    use dash_core::dash::wire::AckResult;
    use dash_core::dash::wire::{self, DashMotion};
    use dash_core::dash::{DriveState, EndReason, FsdEnd, FsdRefusal, RefusalSource};
    use dash_core::nt::NtValue;

    use super::{
        FADE_US, FAILED_HOLD_US, FsdHud, NOTE_US, Outcome, STANCE_SHOW_US, Slot, StanceReadout,
        end_note, not_sent, outcome, refusal_note, slot, unavailable,
    };
    use crate::fsd::TapResult;
    use dash_core::dash::DashModel;
    use dash_core::dash::fsd::FsdSendError;

    #[test]
    fn command_status_becomes_what_the_marker_does() {
        assert_eq!(outcome(CommandStatus::Pending), Outcome::Waiting);
        assert_eq!(outcome(CommandStatus::Applied), Outcome::Solid);
        assert_eq!(
            outcome(CommandStatus::Refused(AckResult::EngageRefused)),
            Outcome::Failed("Blocked: no safe route right now".into())
        );
        assert_eq!(
            outcome(CommandStatus::Refused(AckResult::NotAllowed)),
            Outcome::Failed("Robot says not now".into())
        );
        assert_eq!(
            outcome(CommandStatus::Refused(AckResult::Other(42))),
            Outcome::Failed("Robot refused (code 42)".into())
        );
        assert_eq!(
            outcome(CommandStatus::NoAnswer),
            Outcome::Failed("No answer from robot".into())
        );
        assert!(matches!(
            outcome(CommandStatus::RobotRestarted),
            Outcome::Failed(_)
        ));
    }

    #[test]
    fn the_stance_shows_for_a_moment_after_it_changes() {
        let mut r = StanceReadout::default();
        r.observe(Some(20), 0);
        assert_eq!(r.opacity(0), 0.0, "the first value is not a change");
        r.observe(Some(20), 100_000);
        assert_eq!(r.opacity(100_000), 0.0);
        r.observe(Some(60), 1_000_000);
        assert_eq!(r.opacity(1_000_000), 1.0);
        assert_eq!(r.opacity(1_000_000 + STANCE_SHOW_US), 1.0);
        let half = r.opacity(1_000_000 + STANCE_SHOW_US + FADE_US / 2);
        assert!((half - 0.5).abs() < 1e-3, "{half}");
        assert_eq!(r.opacity(1_000_000 + STANCE_SHOW_US + FADE_US), 0.0);

        r.observe(Some(-40), 2_000_000);
        r.observe(Some(-30), 3_000_000);
        assert_eq!(
            r.opacity(3_000_000 + STANCE_SHOW_US),
            1.0,
            "each change restarts it"
        );

        r.observe(None, 4_000_000);
        r.observe(Some(90), 5_000_000);
        assert_eq!(r.opacity(5_000_000), 0.0, "a reconnect is not a change");
    }

    #[test]
    fn availability_says_why_not_in_plain_words() {
        use FsdAvailability as A;
        assert_eq!(unavailable(A::Available), None);
        assert_eq!(unavailable(A::NoLink), Some("No link to the robot"));
        assert_eq!(unavailable(A::NotLocalized), Some("Robot is not localized"));
        assert_eq!(
            unavailable(A::DriveState(Some(DriveState::Parked))),
            Some("FSD needs teleop")
        );
        assert_eq!(unavailable(A::DriveState(None)), Some("FSD needs teleop"));
        assert_eq!(
            unavailable(A::DriveState(Some(DriveState::Auto))),
            Some("Not during auto")
        );
        assert_eq!(
            unavailable(A::DriveState(Some(DriveState::Estop))),
            Some("Robot is e-stopped")
        );
        assert_eq!(unavailable(A::RobotRejects), Some("This robot has no FSD"));
        assert_eq!(
            not_sent(FsdSendError::Unavailable(A::NoLink)),
            "No link to the robot"
        );
    }

    #[test]
    fn the_slot_says_fsd_while_it_drives_and_offers_it_while_it_could() {
        assert_eq!(slot(Some(DriveState::Fsd), true), Slot::Engaged);
        assert_eq!(slot(Some(DriveState::Fsd), false), Slot::Engaged);
        assert_eq!(slot(Some(DriveState::Human), true), Slot::Available);
        assert_eq!(slot(Some(DriveState::Human), false), Slot::Empty);
        assert_eq!(slot(None, false), Slot::Empty);
    }

    #[test]
    fn ends_are_said_plainly_and_the_ones_nobody_asked_for_urgently() {
        let end = |reason, to| FsdEnd {
            seq: 1,
            at_us: 0,
            to,
            reason,
        };
        let says = |reason| end_note(&end(Some(reason), DriveState::Human));
        assert_eq!(
            says(EndReason::DriverTakeover),
            Some(("You took over".into(), false))
        );
        assert_eq!(
            says(EndReason::Reached),
            Some(("FSD: reached".into(), false))
        );
        assert_eq!(
            says(EndReason::NoRoute),
            Some(("FSD: no route".into(), true))
        );
        assert_eq!(
            says(EndReason::SafetyGaveUp),
            Some(("FSD: safety stop".into(), true))
        );
        assert_eq!(
            end_note(&end(Some(EndReason::Disabled), DriveState::Hold)),
            None
        );
        assert_eq!(
            end_note(&end(None, DriveState::Human)),
            Some(("FSD ended".into(), false))
        );
    }

    #[test]
    fn a_tap_marker_settles_and_goes() {
        let mut hud = FsdHud::default();
        let dash = DashModel::new();
        hud.update(&dash, None, 0);
        hud.on_tap(
            TapResult::Sent {
                nonce: 5,
                at: [3.0, 2.0],
            },
            0,
        );
        assert!(hud.animating(0));
        hud.update(&dash, None, 10_000);
        let tap = hud.tap.as_ref().unwrap();
        assert!(matches!(tap.outcome, Outcome::Failed(_)), "untracked nonce");
        assert_eq!(hud.note.as_ref().unwrap().text.as_ref(), "Not confirmed");
        hud.update(&dash, None, 10_000 + FAILED_HOLD_US + FADE_US);
        assert!(hud.tap.is_none() && hud.note.is_none() && !hud.animating(4_000_000));

        hud.on_tap(
            TapResult::Unavailable(FsdAvailability::NotLocalized),
            5_000_000,
        );
        assert_eq!(
            hud.note.as_ref().unwrap().text.as_ref(),
            "Robot is not localized"
        );
        hud.on_tap(TapResult::Ignored, 5_100_000);
        assert!(hud.tap.is_none());
    }

    #[test]
    fn stick_refusals_are_said_plainly_and_taps_never() {
        let says = |reason, source| {
            refusal_note(&FsdRefusal {
                seq: 1,
                at_us: 0,
                reason,
                source,
            })
        };
        let stick = RefusalSource::Driver;
        assert_eq!(
            says(AckResult::EngageRefused, stick).as_deref(),
            Some("FSD refused: unsafe to engage")
        );
        assert_eq!(
            says(AckResult::NotAllowed, stick).as_deref(),
            Some("FSD not available now")
        );
        assert_eq!(
            says(AckResult::Other(9), stick).as_deref(),
            Some("FSD refused (code 9)")
        );
        assert_eq!(
            says(AckResult::BadArguments, stick).as_deref(),
            Some("FSD refused (code 2)")
        );
        assert_eq!(
            says(AckResult::EngageRefused, RefusalSource::Unknown(7)).as_deref(),
            Some("FSD refused: unsafe to engage")
        );
        assert_eq!(says(AckResult::EngageRefused, RefusalSource::Command), None);
    }

    struct Refusing {
        dash: DashModel,
        now: i64,
    }

    impl Refusing {
        fn new() -> Self {
            let mut dash = DashModel::new();
            let now = 1_000_000;
            dash.step(now);
            dash.set_connected(true);
            dash.set_subscribed_at(0);
            dash.ingest(
                wire::HELLO,
                "int[]",
                &NtValue::IntArray(vec![1, 2, 2027, 0, 7, 17]),
                now,
            );
            let mut r = Self { dash, now };
            r.motion();
            r
        }

        fn motion(&mut self) {
            let m = NtValue::Raw(DashMotion::default().encode());
            self.dash
                .ingest(wire::MOTION, "struct:DashMotion", &m, self.now);
        }

        fn refused(&mut self, seq: u8, reason: u8, source: u8) {
            let v = NtValue::Raw(vec![seq, reason, source]);
            self.dash.ingest_at(
                wire::FSD_REFUSAL,
                "struct:DashFsdRefusal",
                &v,
                self.now,
                self.now,
            );
        }
    }

    #[test]
    fn a_stick_refusal_shows_for_about_two_seconds_and_a_tap_refusal_not_at_all() {
        let mut r = Refusing::new();
        let mut hud = FsdHud::default();
        let text = |hud: &FsdHud| hud.note.as_ref().map(|n| (n.text.to_string(), n.urgent));
        hud.update(&r.dash, None, r.now);
        r.refused(1, 6, 1);
        hud.update(&r.dash, None, r.now);
        assert_eq!(text(&hud), None, "source 1 is its ack's to show");
        r.refused(2, 6, 0);
        hud.update(&r.dash, None, r.now);
        assert_eq!(
            text(&hud),
            Some(("FSD refused: unsafe to engage".into(), false))
        );
        r.now += 500_000;
        r.motion();
        r.refused(3, 1, 0);
        hud.update(&r.dash, None, r.now);
        assert_eq!(text(&hud), Some(("FSD not available now".into(), false)));
        let shown_at = r.now;
        hud.update(&r.dash, None, shown_at + NOTE_US);
        assert!(hud.note.is_some());
        hud.update(&r.dash, None, shown_at + NOTE_US + FADE_US);
        assert_eq!(text(&hud), None);
        r.now = shown_at + NOTE_US + FADE_US;
        r.motion();
        r.refused(4, 9, 0);
        hud.update(&r.dash, None, r.now);
        assert_eq!(text(&hud), Some(("FSD refused (code 9)".into(), false)));
    }

    #[test]
    fn a_refusal_already_there_when_the_hud_starts_is_not_shown() {
        let mut r = Refusing::new();
        r.refused(1, 6, 0);
        let mut hud = FsdHud::default();
        hud.update(&r.dash, None, r.now);
        assert!(hud.note.is_none());
    }

    #[test]
    fn nothing_is_shown_while_the_link_is_stale() {
        let mut r = Refusing::new();
        let mut hud = FsdHud::default();
        hud.update(&r.dash, None, r.now);
        r.now += 600_000;
        r.dash.step(r.now);
        r.refused(1, 6, 0);
        hud.update(&r.dash, None, r.now);
        assert!(hud.note.is_none());
    }
}
