use std::time::{Duration, Instant};

use dash_core::dash::DriveState;
use dash_core::dash::command::ACK_TIMEOUT_US;
use gpui_kit::*;

use super::dither::{self, CELL, COLORS, Look};
use super::{BUTTON, BUTTON_AT};
use crate::anim::Tween;
use crate::mock::MockData;
use crate::theme::{WHITE, ZINC_500, alpha, ease_css, weight};
use crate::widgets::{dpx, label, on_tap, press_state, tappable};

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
        match d.dash.drive_state() {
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
    /// The taps sent to the robot since it last drove itself, with their nonces.
    asked: Vec<(i64, Point<f32>, Instant)>,
    /// Seconds the drifting gradients have run. They stand still while hidden or unknown.
    drifted: f32,
    drawn_at: Option<Instant>,
    visible: bool,
    frames: Option<Task<()>>,
}

impl EngageButton {
    pub fn new(data: &Entity<MockData>, cx: &mut Context<Self>) -> Self {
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
            asked: Vec::new(),
            drifted: 0.0,
            drawn_at: None,
            visible: true,
            frames: None,
        };
        this.schedule(cx);
        this
    }

    fn report(&mut self, reported: Reported, cx: &mut Context<Self>) {
        if reported == self.reported {
            return;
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
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            })
        });
    }

    /// Tapping does nothing while the robot already drives itself.
    fn tapped(&mut self, at: Point<f32>, cx: &mut Context<Self>) {
        if self.reported == Reported::On {
            return;
        }
        let Some(fsd) = crate::fsd::try_service(cx) else {
            return;
        };
        if let Ok(nonce) = fsd.update(cx, |fsd, cx| fsd.engage(cx)) {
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

fn paint(look: &Look, at: Bounds<Pixels>, window: &mut Window) {
    let picture = dither::picture(look);
    let cell = dpx(window, CELL);
    let colors = COLORS.map(Background::from);
    window.paint_layer(at, |window| {
        window.paint_quad(fill(at, colors[picture.background]));
        for run in &picture.runs {
            let corner = |col: usize, row: usize| at.origin + point(cell * col as f32, cell * row as f32);
            let blocks = Bounds::from_corners(corner(run.from, run.row), corner(run.to, run.row + 1));
            window.paint_quad(fill(blocks, colors[run.color]));
        }
    });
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
        let press = press_state("start-self-driving", window, cx);
        let pressed = press.read(cx).pressed && self.reported != Reported::On;
        let color = if self.reported == Reported::Unknown { ZINC_500 } else { WHITE };
        let entity = cx.entity();
        let start = press.clone();
        let tap = on_tap(move |_, cx| {
            let p = start.read(cx).start;
            entity.update(cx, |this, cx| this.tapped(point(p.x - BUTTON_AT.x, p.y - BUTTON_AT.y), cx));
        });
        let el = div()
            .id("start-self-driving")
            .relative()
            .size_full()
            .child(canvas(|_, _, _| {}, move |at, _, window, _| paint(&look, at, window)).absolute().size_full())
            .child(div().absolute().inset_0().bg(alpha(WHITE, if pressed { 0.14 } else { 0.0 })))
            .child(words(START, color, 1.0 - (look.grown / 0.4).min(1.0)))
            .child(words(DRIVING, WHITE, ((look.grown - 0.5) / 0.4).clamp(0.0, 1.0)));
        tappable(el, press, false, tap)
    }
}
