use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dash_core::dash::DriveState;
use dash_core::dash::command::ACK_TIMEOUT_US;
use gpui_kit::*;

use super::dither::{self, CELL, COLS, Look, ROWS};
use super::field::FieldView;
use super::{BUTTON, BUTTON_AT};
use crate::anim::Tween;
use crate::mock::MockData;
use crate::theme::{WHITE, ZINC_500, alpha, ease_css, weight};
use crate::widgets::{PressState, dpx, label, on_tap, press_state, tappable};

const GROW_S: f32 = 0.8;
const SHRINK_S: f32 = 0.5;
const GRAY_FRAME: Duration = Duration::from_millis(100);
const BLUE_FRAME: Duration = Duration::from_millis(50);
const ANSWERED: Duration = Duration::from_micros(ACK_TIMEOUT_US as u64);
const TEXT: f32 = 40.0;
const START: &str = "Start Self Driving";
const DRIVING: &str = "Self Driving";
const CENTER: Point<f32> = Point { x: BUTTON.width * 0.5, y: BUTTON.height * 0.5 };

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

pub struct EngageButton {
    pub reported: Reported,
    pub grown: Tween,
    pub from: Point<f32>,
    /// When the robot was last known to drive itself, before it stopped.
    drove_until: Option<Instant>,
    /// The taps sent to the robot since it last drove itself, with their nonces.
    asked: Vec<(i64, Point<f32>, Instant)>,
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
        cx.observe(data, |this, data, cx| {
            let reported = Reported::of(data.read(cx));
            this.report(reported, cx);
        })
        .detach();
        let reported = Reported::of(data.read(cx));
        let mut this = Self {
            reported,
            grown: Tween::new(if reported == Reported::On { 1.0 } else { 0.0 }).with_easing(ease_css),
            from: CENTER,
            drove_until: None,
            asked: Vec::new(),
            drifted: 0.0,
            drawn_at: None,
            visible: true,
            frames: None,
            field,
            waiting: false,
            pictures: Pictures::default(),
        };
        this.schedule(cx);
        this
    }

    fn report(&mut self, reported: Reported, cx: &mut Context<Self>) {
        if reported == self.reported {
            return;
        }
        if self.reported == Reported::On {
            self.drove_until = Some(Instant::now());
        }
        self.reported = reported;
        let on = reported == Reported::On;
        if on {
            let tapped = self.engaging_tap(cx);
            if self.grown.value() <= 0.0 {
                self.from = tapped.unwrap_or(CENTER);
            }
        }
        let to = if on { 1.0 } else { 0.0 };
        if !self.visible {
            self.grown.jump(to);
        } else if self.grown.target() != to {
            self.grown.retarget(to, if on { GROW_S } else { SHRINK_S });
        }
        self.schedule(cx);
        cx.notify();
    }

    /// The first recent tap the robot has not refused, forgetting them all.
    fn engaging_tap(&mut self, cx: &mut Context<Self>) -> Option<Point<f32>> {
        let asked = std::mem::take(&mut self.asked);
        let fsd = crate::fsd::try_service(cx)?;
        fsd.update(cx, |fsd, cx| {
            asked
                .into_iter()
                .filter(|(_, _, at)| at.elapsed() < ANSWERED)
                .find(|(nonce, ..)| fsd.not_refused(*nonce, cx))
                .map(|(_, at, _)| at)
        })
    }

    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        self.drawn_at = None;
        self.schedule(cx);
        cx.notify();
    }

    fn schedule(&mut self, cx: &mut Context<Self>) {
        let every = match self.reported {
            Reported::On => BLUE_FRAME,
            Reported::Off => GRAY_FRAME,
            Reported::Unknown => {
                self.frames = None;
                self.drawn_at = None;
                return;
            }
        };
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
        self.waiting = !self.waiting && self.field.read(cx).moving();
        if !self.waiting {
            cx.notify();
        }
    }

    /// Does nothing if the robot drove itself at any time from the press to the release.
    fn tapped(&mut self, at: Point<f32>, began: Option<Instant>, when: Instant, cx: &mut Context<Self>) {
        if self.reported == Reported::On || self.drove_until.is_some_and(|until| Some(until) >= began) {
            return;
        }
        let Some(fsd) = crate::fsd::try_service(cx) else {
            return;
        };
        if let Ok(nonce) = fsd.update(cx, |fsd, cx| fsd.engage(when, cx)) {
            self.asked.retain(|(_, _, sent)| sent.elapsed() < ANSWERED);
            self.asked.push((nonce, at, Instant::now()));
        }
    }

    fn look(&mut self) -> Look {
        let now = Instant::now();
        if self.reported != Reported::Unknown {
            let since = self.drawn_at.replace(now).map_or(0.0, |t| (now - t).as_secs_f32());
            self.drifted += since.min(0.25);
        }
        Look {
            gray_at: self.drifted * 0.7,
            blue_at: self.drifted * 1.6,
            grown: self.grown.value(),
            from: self.from,
        }
    }
}

/// The pictures the last frames show, newest last. The GPU may still be reading them.
type Pictures = Rc<RefCell<VecDeque<Arc<RenderImage>>>>;

const PICTURES_KEPT: usize = 4;

fn paint(look: &Look, pictures: &Pictures, at: Bounds<Pixels>, window: &mut Window) {
    let scale = window.scale_factor();
    let cell = f32::from(dpx(window, CELL));
    let pixel = |v: f32| (v * scale - 0.5).ceil().max(0.0);
    let (left, top) = (f32::from(at.left()), f32::from(at.top()));
    let edge = |from: f32, i: usize| (pixel(from + cell * i as f32) - pixel(from)) as u32;
    let cols: [u32; COLS + 1] = std::array::from_fn(|i| edge(left, i));
    let rows: [u32; ROWS + 1] = std::array::from_fn(|i| edge(top, i));
    let pixels = dither::pixels(&dither::picture(look), &cols, &rows);
    let Some(image) = image::RgbaImage::from_raw(cols[COLS], rows[ROWS], pixels).filter(|i| !i.is_empty()) else {
        return;
    };
    let picture = Arc::new(RenderImage::new(vec![image::Frame::new(image)]));
    let on = Bounds::new(at.origin, size(cell * COLS as f32, cell * ROWS as f32).map(px));
    let _ = window.paint_image(on, on, Corners::default(), picture.clone(), 0, false);
    let mut pictures = pictures.borrow_mut();
    pictures.push_back(picture);
    if pictures.len() > PICTURES_KEPT
        && let Some(old) = pictures.pop_front()
    {
        let _ = window.drop_image(old);
    }
}

fn words(text: &'static str, color: Rgba, opacity: f32) -> Div {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .opacity(opacity)
        .child(label(text, TEXT, 400, color).font_weight(weight(500)))
}

impl Render for EngageButton {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.grown.running() {
            window.request_animation_frame();
        }
        let look = self.look();
        let pictures = self.pictures.clone();
        let press = press_state("start-self-driving", window, cx);
        let pressed = press.read(cx).pressed && self.reported != Reported::On;
        let color = if self.reported == Reported::Unknown { ZINC_500 } else { WHITE };
        let entity = cx.entity();
        let start = press.clone();
        let tap = on_tap(move |_, cx| {
            let PressState { start: p, began, .. } = *start.read(cx);
            let when = input_time().unwrap_or_else(Instant::now);
            entity.update(cx, |this, cx| this.tapped(point(p.x - BUTTON_AT.x, p.y - BUTTON_AT.y), began, when, cx));
        });
        let el = div()
            .id("start-self-driving")
            .relative()
            .size_full()
            .child(canvas(|_, _, _| {}, move |at, _, window, _| paint(&look, &pictures, at, window)).absolute().size_full())
            .child(div().absolute().inset_0().bg(alpha(WHITE, if pressed { 0.14 } else { 0.0 })))
            .child(words(START, color, 1.0 - (look.grown / 0.4).min(1.0)))
            .child(words(DRIVING, WHITE, ((look.grown - 0.5) / 0.4).clamp(0.0, 1.0)));
        tappable(el, press, false, tap)
    }
}
