use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dash_core::dash::DriveState;
use dash_core::dash::command::ACK_TIMEOUT_US;
use dash_core::dash::fsd::CommandStatus;
use gpui_kit::*;

use super::dither::{self, Grid, Look, Press};
use super::field::FieldView;
use super::words::{Text, Words};
use super::{BUTTON, BUTTON_AT};
use crate::anim::Tween;
use crate::fsd;
use crate::mock::MockData;
use crate::theme::{ease_css, ease_out_css};
use crate::widgets::{PressState, dpx, on_tap, press_state, tappable};

const GROW_S: f32 = 0.8;
const SHRINK_S: f32 = 0.5;
const DIM_S: f32 = 0.5;
const GRAY_FRAME: Duration = Duration::from_millis(100);
const BLUE_FRAME: Duration = Duration::from_millis(50);
const ANSWERED: Duration = Duration::from_micros(ACK_TIMEOUT_US as u64);
/// A robot that still drives itself this long after a tap to stop it did not stop.
const STOPPED: Duration = Duration::from_secs(1);
/// After a tap that started or stopped the robot, a press this soon is the rest of a double tap.
const DOUBLE_TAP: Duration = Duration::from_millis(300);
const REASON_SHOWN: Duration = Duration::from_millis(2200);
const CENTER: Point<f32> = Point { x: BUTTON.width * 0.5, y: BUTTON.height * 0.5 };

const PRESS_BLOCKS: f32 = 44.0;
const PRESS_S: f32 = 0.45;
const RING_S: f32 = 0.6;
const SETTLE_BLOCKS: f32 = 16.0;
const SETTLE_S: f32 = 0.55;
const PRESS_LIFT: f32 = 1.5;
const PRESS_RING: f32 = 1.0;
/// How many stretches of blue a press is looked up in.
const BLUE_KEPT: usize = 16;
/// A press whose release never arrives settles by itself after this long.
const PRESS_HELD: Duration = Duration::from_millis(1500);

/// What the robot says about driving itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reported {
    Unknown,
    Off,
    On,
}

impl Reported {
    fn of(d: &MockData) -> Self {
        match d.dash.reported_state() {
            Some(state) if d.dash.is_live() => {
                if state == DriveState::Fsd { Self::On } else { Self::Off }
            }
            _ => Self::Unknown,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Held {
    Finger(Instant),
    /// By the tap with this nonce, until the robot answers it.
    Tap(i64),
    No,
}

struct Ripple {
    from: Point<f32>,
    front: Tween,
    ring: Tween,
    strength: Tween,
    held: Held,
    on_blue: bool,
}

impl Ripple {
    fn new(from: Point<f32>, held: Held, on_blue: bool) -> Self {
        let mut front = Tween::new(0.0).with_easing(ease_out_css);
        front.play(0.0, PRESS_BLOCKS, PRESS_S);
        let mut ring = Tween::new(0.0);
        ring.play(1.0, 0.0, RING_S);
        Self { from, front, ring, strength: Tween::new(1.0), held, on_blue }
    }

    fn settle(&mut self) {
        if self.held != Held::No {
            self.held = Held::No;
            self.front.retarget(PRESS_BLOCKS + SETTLE_BLOCKS, SETTLE_S);
            self.strength.retarget(0.0, SETTLE_S);
        }
    }

    fn press(&self) -> Press {
        let strength = self.strength.value();
        Press {
            from: self.from,
            front: self.front.value(),
            lift: PRESS_LIFT * strength,
            ring: PRESS_RING * strength * self.ring.value(),
            on_blue: self.on_blue,
        }
    }
}

struct Ask {
    nonce: i64,
    at: Point<f32>,
    lifted: Instant,
    sent: Instant,
    /// Its answer has been shown, or can no longer be.
    settled: bool,
    /// The self-driving it was to stop has ended, and the robot drives itself again.
    over: bool,
}

struct Reason {
    text: SharedString,
    at: Instant,
}

pub struct EngageButton {
    /// Over a live link. Without one a tap cannot reach the robot.
    live: bool,
    drive: Option<DriveState>,
    pub reported: Reported,
    /// Whether the robot takes `fsd.cancel`.
    can_stop: bool,
    /// The stretch of self-driving that `stops` are for, and since when it is known.
    session: Option<u32>,
    session_since: Instant,
    pub grown: Tween,
    pub from: Point<f32>,
    /// The gray spreads from `from`, instead of the blue shrinking back to it.
    pub receding: bool,
    /// From when until when the robot was known to drive itself, the newest last.
    blue: Vec<(Instant, Option<Instant>)>,
    /// The taps to start sent to the robot since it last drove itself.
    asked: Vec<Ask>,
    /// The taps to stop sent to the robot since it drives itself.
    stops: Vec<Ask>,
    /// When the finger lifted from the tap that last started or stopped the robot.
    switched: Option<Instant>,
    /// Why the last tap started or stopped nothing.
    reason: Option<Reason>,
    ripples: Vec<Ripple>,
    /// The press that made the last ripple, by when it began.
    pressed: Option<Instant>,
    dim: Tween,
    pub words: Words,
    /// Seconds the drifting gradients have run. They stand still while hidden or unknown.
    drifted: f32,
    drawn_at: Option<Instant>,
    visible: bool,
    frames: Option<Task<()>>,
    /// Drawing alone would cost a frame of the whole window, so the button waits for the moving
    /// field's next one.
    field: Entity<FieldView>,
    waiting: bool,
    pictures: Pictures,
}

impl EngageButton {
    pub fn new(data: &Entity<MockData>, field: Entity<FieldView>, cx: &mut Context<Self>) -> Self {
        cx.observe(&field, |this, _, cx| {
            if std::mem::take(&mut this.waiting) {
                cx.notify();
            }
        })
        .detach();
        cx.observe(data, |this, data, cx| this.follow(&data, cx)).detach();
        if let Some(fsd) = fsd::try_service(cx) {
            cx.observe(&fsd, |this, _, cx| this.hear_answers(cx)).detach();
        }
        let d = data.read(cx);
        let (live, reported, drive) = (d.dash.is_live(), Reported::of(d), d.dash.reported_state());
        let mut this = Self {
            live,
            drive,
            reported,
            can_stop: d.dash.caps().fsd_cancel,
            session: d.dash.fsd_session(),
            session_since: Instant::now(),
            grown: Tween::new(if reported == Reported::On { 1.0 } else { 0.0 }).with_easing(ease_css),
            from: CENTER,
            receding: false,
            blue: (reported == Reported::On).then(|| (Instant::now(), None)).into_iter().collect(),
            asked: Vec::new(),
            stops: Vec::new(),
            switched: None,
            reason: None,
            ripples: Vec::new(),
            pressed: None,
            dim: Tween::new(if live { 0.0 } else { 1.0 }),
            words: Words::new(Text::NotConnected),
            drifted: 0.0,
            drawn_at: None,
            visible: true,
            frames: None,
            field,
            waiting: false,
            pictures: Pictures::default(),
        };
        this.words.jump(this.text());
        this.schedule(cx);
        this
    }

    fn text(&self) -> Text {
        match &self.reason {
            _ if !self.live => Text::NotConnected,
            Some(reason) => Text::Reason(reason.text.clone()),
            None if self.reported == Reported::On && self.can_stop => Text::Stop,
            None if self.reported == Reported::On => Text::Driving,
            None => Text::Start,
        }
    }

    fn follow(&mut self, data: &Entity<MockData>, cx: &mut Context<Self>) {
        let d = data.read(cx);
        let (live, reported, drive) = (d.dash.is_live(), Reported::of(d), d.dash.reported_state());
        let (can_stop, session) = (d.dash.caps().fsd_cancel, d.dash.fsd_session());
        if (live, reported, drive, can_stop, session)
            == (self.live, self.reported, self.drive, self.can_stop, self.session)
        {
            return;
        }
        self.can_stop = can_stop;
        let was = std::mem::replace(&mut self.session, session);
        let other = was != session;
        if std::mem::replace(&mut self.drive, drive) != drive || other {
            self.reason = None;
        }
        if other {
            self.session_since = Instant::now();
            match (was, session) {
                (Some(_), Some(_)) => self.stops.iter_mut().for_each(|ask| ask.over = true),
                (None, Some(_)) => self.stops.clear(),
                _ => {}
            }
        }
        if std::mem::replace(&mut self.live, live) != live {
            let to = if live { 0.0 } else { 1.0 };
            if self.visible {
                self.dim.retarget(to, DIM_S);
            } else {
                self.dim.jump(to);
            }
        }
        if !live {
            self.asked.iter_mut().for_each(|ask| ask.settled = true);
            self.ripples.iter_mut().for_each(Ripple::settle);
        }
        self.report(reported, cx);
        self.schedule(cx);
        cx.notify();
    }

    fn report(&mut self, reported: Reported, cx: &mut Context<Self>) {
        if reported == self.reported {
            return;
        }
        if self.reported == Reported::On
            && let Some((_, until)) = self.blue.last_mut()
        {
            *until = Some(Instant::now());
        }
        self.reported = reported;
        let on = reported == Reported::On;
        if on {
            self.blue.push((Instant::now(), None));
            if self.blue.len() > BLUE_KEPT {
                self.blue.remove(0);
            }
        }
        let tapped = match reported {
            Reported::On => self.switching_tap(|this| &mut this.asked, cx),
            Reported::Off => {
                self.stops.retain(|ask| !ask.over);
                self.switching_tap(|this| &mut this.stops, cx)
            }
            Reported::Unknown => None,
        };
        if on && self.grown.value() <= 0.0 {
            self.from = tapped.unwrap_or(CENTER);
            self.receding = false;
        } else if let Some(at) = tapped.filter(|_| !on && self.grown.value() >= 1.0) {
            self.from = at;
            self.receding = true;
        }
        let to = if on { 1.0 } else { 0.0 };
        if !self.visible {
            self.grown.jump(to);
        } else if self.grown.target() != to {
            self.grown.retarget(to, if on { GROW_S } else { SHRINK_S });
        }
    }

    /// The first recent tap the robot has not refused, forgetting them all.
    fn switching_tap(
        &mut self,
        taps: impl FnOnce(&mut Self) -> &mut Vec<Ask>,
        cx: &mut Context<Self>,
    ) -> Option<Point<f32>> {
        let asked = std::mem::take(taps(self));
        let last = asked.last().map(|ask| ask.lifted);
        let tap = fsd::try_service(cx)?.update(cx, |fsd, cx| {
            asked
                .into_iter()
                .filter(|ask| ask.sent.elapsed() < ANSWERED)
                .find(|ask| fsd.not_refused(ask.nonce, cx))
        });
        self.switched = last.filter(|_| tap.is_some());
        tap.map(|ask| ask.at)
    }

    /// Shows why a tap started or stopped nothing, once that is known.
    fn hear_answers(&mut self, cx: &mut Context<Self>) {
        let on = self.reported == Reported::On;
        let (asked, patience) = if on { (&mut self.stops, STOPPED) } else { (&mut self.asked, ANSWERED) };
        if asked.iter().all(|ask| ask.settled) {
            return;
        }
        let Some(fsd) = fsd::try_service(cx) else {
            return;
        };
        let mut why = None;
        for ask in asked.iter_mut().filter(|ask| !ask.settled) {
            let status = fsd.read(cx).commands.status(ask.nonce);
            let waits = match status {
                Some(CommandStatus::Pending) if !on => true,
                Some(CommandStatus::Applied) if ask.over => false,
                Some(CommandStatus::Pending | CommandStatus::Applied) => ask.sent.elapsed() < patience,
                _ => false,
            };
            if !waits {
                ask.settled = true;
                let worked = ask.over && status == Some(CommandStatus::Applied);
                why = status.filter(|_| !worked).map(|status| match fsd.read(cx) {
                    fsd if on => fsd.why_not_stopped(status),
                    fsd => fsd.why_not(status, cx),
                });
            }
        }
        if let Some(text) = why {
            self.explain(text, cx);
        }
    }

    fn explain(&mut self, text: SharedString, cx: &mut Context<Self>) {
        self.reason = Some(Reason { text, at: Instant::now() });
        cx.notify();
    }

    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        self.drawn_at = None;
        self.ripples.clear();
        self.reason = None;
        self.words.jump(self.text());
        self.schedule(cx);
        cx.notify();
    }

    fn schedule(&mut self, cx: &mut Context<Self>) {
        if !self.live {
            self.frames = None;
            self.drawn_at = None;
            return;
        }
        let every = if self.reported == Reported::On { BLUE_FRAME } else { GRAY_FRAME };
        self.frames = self.visible.then(|| {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(every).await;
                    if this.update(cx, |this, cx| this.next_picture(cx)).is_err() {
                        break;
                    }
                }
            })
        });
    }

    fn next_picture(&mut self, cx: &mut Context<Self>) {
        self.hear_answers(cx);
        self.waiting = !self.waiting && self.field.read(cx).moving();
        if !self.waiting {
            cx.notify();
        }
    }

    /// Starts or stops the robot, or does nothing if the button changed color from the press to
    /// the release. A stop outlasts a link that went stale meanwhile, while the robot stays in the
    /// stretch of self-driving that ran at the press.
    fn tapped(&mut self, at: Point<f32>, began: Option<Instant>, when: Instant, cx: &mut Context<Self>) {
        let Some(began) = began else {
            return;
        };
        let running = self.session.filter(|_| self.session_since < began);
        let met = self.blue.iter().rev().find(|(from, _)| *from < began);
        let stop = met.is_some_and(|(_, until)| match until {
            None => true,
            Some(until) => *until >= began && running.is_some(),
        });
        let start = self.blue.last().is_none_or(|(_, until)| until.is_some_and(|until| until < began));
        let double = self.switched.is_some_and(|lifted| began < lifted + DOUBLE_TAP);
        if !(start || stop) || double || (stop && !self.can_stop) {
            return;
        }
        let Some(fsd) = fsd::try_service(cx) else {
            return;
        };
        let sent = fsd.update(cx, |fsd, cx| match stop {
            true => fsd.cancel(began, running, cx),
            false => fsd.engage(when, cx),
        });
        match sent {
            Ok(nonce) => {
                let asked = if stop { &mut self.stops } else { &mut self.asked };
                asked.retain(|ask| ask.sent.elapsed() < ANSWERED);
                asked.push(Ask { nonce, at, lifted: when, sent: Instant::now(), settled: false, over: false });
                match self.ripples.iter_mut().find(|r| matches!(r.held, Held::Finger(_))) {
                    Some(ripple) => ripple.held = Held::Tap(nonce),
                    None if self.live => self.ripple(at, Held::Tap(nonce)),
                    None => {}
                }
            }
            Err(error) if self.live => {
                let text = fsd.read(cx).why_not_sent(error, cx);
                self.explain(text, cx);
            }
            Err(_) => {}
        }
    }

    fn ripple(&mut self, from: Point<f32>, held: Held) {
        self.ripples.iter_mut().for_each(Ripple::settle);
        self.ripples.push(Ripple::new(from, held, self.reported == Reported::On));
    }

    /// Follows the finger and the clock up to the frame about to be drawn, and says whether the
    /// display's next frame will differ from it.
    fn advance(&mut self, press: &PressState) -> bool {
        if press.pressed && press.began != self.pressed {
            self.pressed = press.began;
            if self.live && (self.reported != Reported::On || self.can_stop) {
                self.ripple(on_button(press.start), Held::Finger(Instant::now()));
            }
        }
        let blue = self.grown.target() >= 1.0;
        let waits = |nonce| self.asked.iter().chain(&self.stops).any(|ask| ask.nonce == nonce && !ask.settled);
        for ripple in &mut self.ripples {
            let done = match ripple.held {
                Held::Finger(since) => !press.pressed || since.elapsed() >= PRESS_HELD,
                Held::Tap(nonce) => ripple.on_blue == blue && !waits(nonce),
                Held::No => false,
            };
            if done {
                ripple.settle();
            }
        }
        let covered = |r: &Ripple| !self.grown.running() && r.on_blue != blue;
        self.ripples.retain(|r| !covered(r) && (r.held != Held::No || r.strength.running()));
        self.reason.take_if(|reason| reason.at.elapsed() >= REASON_SHOWN);
        self.words.say(self.text());
        self.grown.running()
            || self.dim.running()
            || self.words.running()
            || self.ripples.iter().any(|r| [r.front, r.ring, r.strength].iter().any(Tween::running))
    }

    #[cfg(test)]
    pub fn marks(&self) -> Vec<Press> {
        self.ripples.iter().map(Ripple::press).collect()
    }

    fn look(&mut self) -> Look {
        let now = Instant::now();
        if self.live {
            let since = self.drawn_at.replace(now).map_or(0.0, |t| (now - t).as_secs_f32());
            self.drifted += since.min(0.25);
        }
        Look {
            gray_at: self.drifted * 0.7,
            blue_at: self.drifted * 1.6,
            grown: self.grown.value(),
            from: self.from,
            receding: self.receding,
            presses: self.ripples.iter().map(Ripple::press).collect(),
            dim: self.dim.value(),
        }
    }
}

fn on_button(p: Point<f32>) -> Point<f32> {
    point(p.x - BUTTON_AT.x, p.y - BUTTON_AT.y)
}

/// The pictures the last frames show, newest last. The GPU may still be reading them.
type Pictures = Rc<RefCell<VecDeque<Arc<RenderImage>>>>;

const PICTURES_KEPT: usize = 4;

fn paint(look: &Look, pictures: &Pictures, at: Bounds<Pixels>, window: &mut Window) {
    let scale = window.scale_factor();
    let pixel = |v: Pixels| (f32::from(v) * scale - 0.5).ceil().max(0.0) as usize;
    let on = Bounds::new(at.origin, size(dpx(window, BUTTON.width), dpx(window, BUTTON.height)));
    let (width, height) = (pixel(on.right()) - pixel(on.left()), pixel(on.bottom()) - pixel(on.top()));
    let grid = Grid::new(width, height, f32::from(dpx(window, 1.0)) * scale);
    let pixels = dither::pixels(&dither::picture(look, &grid), &grid);
    let Some(image) = image::RgbaImage::from_raw(width as u32, height as u32, pixels).filter(|i| !i.is_empty()) else {
        return;
    };
    let picture = Arc::new(RenderImage::new(vec![image::Frame::new(image)]));
    let _ = window.paint_image(on, on, Corners::default(), picture.clone(), 0, false);
    let mut pictures = pictures.borrow_mut();
    pictures.push_back(picture);
    if pictures.len() > PICTURES_KEPT
        && let Some(old) = pictures.pop_front()
    {
        let _ = window.drop_image(old);
    }
}

impl Render for EngageButton {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let press = press_state("start-self-driving", window, cx);
        if self.advance(press.read(cx)) {
            window.request_animation_frame();
        }
        let look = self.look();
        let pictures = self.pictures.clone();
        let (entity, words) = (cx.entity(), cx.entity());
        let start = press.clone();
        let tap = on_tap(move |_, cx| {
            let PressState { start: p, began, .. } = *start.read(cx);
            let when = input_time().unwrap_or_else(Instant::now);
            entity.update(cx, |this, cx| this.tapped(on_button(p), began, when, cx));
        });
        let el = div().id("start-self-driving").relative().size_full().child(
            canvas(
                |_, _, _| {},
                move |at, _, window, cx| {
                    paint(&look, &pictures, at, window);
                    words.update(cx, |this, cx| this.words.paint(at, window, cx));
                },
            )
            .absolute()
            .size_full(),
        );
        tappable(el, press, false, tap)
    }
}
