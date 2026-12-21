//! The replay controls: a slim progress line on the bottom edge that a touch opens into play and
//! pause, a timeline to drag, the speeds and a jump back. They close again a few seconds after
//! the last touch, and cover only the bottom of the view, so a drag above them still turns it.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use dash_core::dash::DriveState;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::anim::Tween;
use crate::icons::lucide;
use crate::input::{self, Phase};
use crate::mock::MockData;
use crate::replay::{ReplayState, SPEEDS, speed_text, time_text};
use crate::theme::{
    ACCENT, BLACK, BLUE, HUD_DESIGN, INTER, MONO, OUTLINE, RED_500, SELECTED_FILL, WHITE, ZINC_300,
    ZINC_400, alpha, tabular, u, weight,
};
use crate::widgets::{on_tap, press_state, tappable};

const HIDE_AFTER: Duration = Duration::from_secs(4);
const OPEN_S: f32 = 0.18;
const EDGE: f32 = 28.0;
const STRIP_H: f32 = 64.0;
const LINE_H: f32 = 6.0;
const LINE_BOTTOM: f32 = 14.0;
const PANEL_H: f32 = 124.0;
const SLIDE: f32 = 24.0;

/// How far the HUD's own bottom row moves up to stay clear of the controls.
pub const CLOSED_LIFT: f32 = LINE_BOTTOM + LINE_H;
pub const OPEN_LIFT: f32 = PANEL_H + 16.0;

struct BarState {
    open: bool,
    shown: Tween,
    touched: Instant,
    dragging: bool,
    track: Rc<Cell<Bounds<Pixels>>>,
}

impl BarState {
    fn touch(&mut self) {
        self.touched = Instant::now();
        if !self.open {
            self.open = true;
            self.shown.retarget(1.0, OPEN_S);
        }
    }
}

pub struct Bar {
    pub element: AnyElement,
    pub lift: f32,
}

fn track_fraction(x: f32, track: Bounds<Pixels>, window: &Window) -> f32 {
    let rem = f32::from(window.rem_size()).max(0.0001);
    let left = f32::from(track.origin.x) / rem;
    let width = (f32::from(track.size.width) / rem).max(1.0);
    ((x - left) / width).clamp(0.0, 1.0)
}

fn span_color(state: DriveState) -> Option<Rgba> {
    match state {
        DriveState::Auto | DriveState::Fsd => Some(BLUE),
        DriveState::Human => Some(alpha(ZINC_300, 0.7)),
        DriveState::Fault | DriveState::Estop => Some(RED_500),
        DriveState::Parked | DriveState::Hold | DriveState::Test => None,
    }
}

pub fn render(data: &Entity<MockData>, r: &ReplayState, window: &mut Window, cx: &mut App) -> Bar {
    let state = window.use_keyed_state("replay-bar", cx, |_, _| BarState {
        open: false,
        shown: Tween::new(0.0),
        touched: Instant::now(),
        dragging: false,
        track: Rc::new(Cell::new(Bounds::default())),
    });
    let (open, shown, track) = state.update(cx, |s, _| {
        if s.open && !s.dragging && s.touched.elapsed() > HIDE_AFTER {
            s.open = false;
            s.shown.retarget(0.0, OPEN_S);
        }
        (s.open, s.shown.value(), s.track.clone())
    });
    if state.read(cx).shown.running() {
        window.request_animation_frame();
    }

    let line = div()
        .absolute()
        .left(u(EDGE))
        .right(u(EDGE))
        .bottom(u(LINE_BOTTOM))
        .h(u(LINE_H))
        .rounded_full()
        .overflow_hidden()
        .bg(alpha(WHITE, 0.22))
        .opacity(1.0 - shown)
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(relative(r.fraction()))
                .bg(ACCENT),
        );
    let strip = div()
        .id("replay-strip")
        .absolute()
        .left_0()
        .bottom_0()
        .w(u(HUD_DESIGN.width))
        .h(u(STRIP_H))
        .occlude()
        .on_mouse_down(MouseButton::Left, {
            let state = state.clone();
            move |_, _, cx| {
                state.update(cx, |s, cx| {
                    s.touch();
                    cx.notify();
                })
            }
        })
        .child(line);

    let panel = (shown > 0.0).then(|| {
        panel(data, r, &state, track, open, window, cx)
            .opacity(shown)
            .bottom(u(EDGE - SLIDE * (1.0 - shown)))
    });
    let element = div()
        .absolute()
        .inset_0()
        .when(!open, |d| d.child(strip))
        .children(panel)
        .into_any_element();
    Bar {
        element,
        lift: CLOSED_LIFT + (OPEN_LIFT - CLOSED_LIFT) * shown,
    }
}

fn round_button(
    id: &'static str,
    size: f32,
    fill: Rgba,
    child: impl IntoElement,
    window: &mut Window,
    cx: &mut App,
    tap: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let press = press_state(id, window, cx);
    let pressed = press.read(cx).pressed;
    let el = div()
        .id(id)
        .flex_none()
        .size(u(size))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(fill)
        .opacity(if pressed { 0.7 } else { 1.0 })
        .child(child);
    tappable(el, press, false, on_tap(tap))
}

fn panel(
    data: &Entity<MockData>,
    r: &ReplayState,
    state: &Entity<BarState>,
    track: Rc<Cell<Bounds<Pixels>>>,
    open: bool,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let act = |f: fn(&mut MockData)| {
        let data = data.clone();
        move |_: &mut Window, cx: &mut App| {
            data.update(cx, |d, cx| {
                f(d);
                cx.notify();
            })
        }
    };
    let back = round_button(
        "replay-back",
        84.,
        alpha(WHITE, 0.1),
        div()
            .relative()
            .size(u(44.))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(lucide("rotate-ccw", 44., WHITE)),
            )
            .child(
                div()
                    .mt(u(3.))
                    .font_weight(weight(700))
                    .text_size(u(15.))
                    .text_color(WHITE)
                    .child("5"),
            ),
        window,
        cx,
        act(MockData::replay_back),
    );
    let play = round_button(
        "replay-play",
        92.,
        ACCENT,
        lucide(if r.playing { "pause" } else { "play" }, 44., BLACK),
        window,
        cx,
        act(MockData::replay_toggle),
    );

    let clock = |text: String, color: Rgba| {
        div()
            .flex_none()
            .w(u(150.))
            .font_family(MONO)
            .text_size(u(30.))
            .text_color(color)
            .font_features(tabular())
            .whitespace_nowrap()
            .child(text)
    };

    let start = r.log.start_us;
    let duration = r.log.duration_us().max(1) as f32;
    let spans = r.log.spans().iter().filter_map(|s| {
        let color = span_color(s.state)?;
        let from = (s.from_us - start) as f32 / duration;
        let to = (s.to_us - start) as f32 / duration;
        Some(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(from))
                .w(relative((to - from).max(0.002)))
                .bg(color),
        )
    });
    let f = r.fraction();
    let dragging = state.read(cx).dragging;
    let probe = track.clone();
    let timeline = div()
        .id("replay-timeline")
        .relative()
        .flex_1()
        .h(u(96.))
        .child(
            canvas(move |b, _, _| probe.set(b), |_, _, _, _| {})
                .absolute()
                .inset_0(),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(u(38.))
                .h(u(12.))
                .rounded_full()
                .overflow_hidden()
                .bg(alpha(WHITE, 0.18))
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(relative(f))
                        .bg(ACCENT),
                ),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(u(60.))
                .h(u(6.))
                .rounded_full()
                .overflow_hidden()
                .children(spans),
        )
        .child(
            div()
                .absolute()
                .top(u(44. - 18.))
                .left(relative(f))
                .ml(u(-18.))
                .size(u(36.))
                .rounded_full()
                .bg(WHITE)
                .border(u(if dragging { 6. } else { 4. }))
                .border_color(ACCENT),
        )
        .on_mouse_down(MouseButton::Left, {
            let data = data.clone();
            let state = state.clone();
            move |e, window, cx| {
                let x = input::pointer(Phase::Down, e.position, window).pos.x;
                let f = track_fraction(x, track.get(), window);
                state.update(cx, |s, _| {
                    s.touch();
                    s.dragging = true;
                });
                data.update(cx, |d, cx| {
                    d.replay_scrub(true);
                    d.replay_seek_fraction(f);
                    cx.notify();
                });
                let (data, state, track) = (data.clone(), state.clone(), track.clone());
                input::capture(window, move |p, window, cx| match p.phase {
                    Phase::Move => {
                        let f = track_fraction(p.pos.x, track.get(), window);
                        state.update(cx, |s, _| s.touched = Instant::now());
                        data.update(cx, |d, cx| {
                            d.replay_seek_fraction(f);
                            cx.notify();
                        });
                    }
                    Phase::Up | Phase::Cancel => {
                        state.update(cx, |s, cx| {
                            s.dragging = false;
                            s.touched = Instant::now();
                            cx.notify();
                        });
                        data.update(cx, |d, cx| {
                            d.replay_scrub(false);
                            cx.notify();
                        });
                    }
                    Phase::Down => {}
                });
            }
        });

    let speeds = div()
        .flex()
        .flex_none()
        .gap(u(8.))
        .children(SPEEDS.map(|speed| {
            let id = SharedString::from(format!("replay-speed-{speed}"));
            let press = press_state(id.clone(), window, cx);
            let pressed = press.read(cx).pressed;
            let selected = r.speed == speed;
            let data = data.clone();
            let el = div()
                .id(id)
                .flex_none()
                .w(u(92.))
                .h(u(68.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(u(18.))
                .border(u(2.))
                .border_color(if selected { ACCENT } else { OUTLINE })
                .bg(if selected {
                    SELECTED_FILL
                } else {
                    alpha(WHITE, if pressed { 0.12 } else { 0.0 })
                })
                .font_weight(weight(600))
                .text_size(u(26.))
                .text_color(if selected { ACCENT } else { ZINC_300 })
                .font_features(tabular())
                .child(speed_text(speed));
            tappable(
                el,
                press,
                false,
                on_tap(move |_, cx| {
                    data.update(cx, |d, cx| {
                        d.replay_speed(speed);
                        cx.notify();
                    })
                }),
            )
        }));

    let bump = state.clone();
    div()
        .id("replay-panel")
        .absolute()
        .left(u(EDGE))
        .w(u(HUD_DESIGN.width - 2. * EDGE))
        .h(u(PANEL_H))
        .px(u(18.))
        .flex()
        .flex_row()
        .items_center()
        .gap(u(18.))
        .rounded(u(32.))
        .border(u(2.))
        .border_color(OUTLINE)
        .bg(alpha(BLACK, 0.8))
        .font_family(INTER)
        .when(open, |d| d.occlude())
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            bump.update(cx, |s, _| s.touch())
        })
        .child(back)
        .child(play)
        .child(clock(time_text(r.elapsed_s()), WHITE).text_right())
        .child(timeline)
        .child(clock(time_text(r.duration_s()), ZINC_400))
        .child(speeds)
}
