//! Every pointer interaction goes through this module: widgets start a
//! capture on press, and each window's root forwards moves and releases to
//! it, the way the web's `setPointerCapture` works. Input arrives as GPUI
//! mouse events. Real touches arrive as GPUI `TouchEvent`s, from whichever
//! platform reports them; the root claims every touch from GPUI's own gesture
//! recognizer and replays the primary one as left-button mouse events tagged
//! `Source::Touch`, like a browser's compatibility mouse events, so widgets
//! see one kind of press. `--mouse-as-touch` tags mouse input as touch to
//! exercise the touch-only paths (swipe dismissal, drag scrolling) on
//! machines without a touchscreen.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::Instant;

use gpui_kit::*;

pub const TAP_SLOP: f32 = 16.0;
pub const INTENT_PX: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Mouse,
    Touch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Down,
    Move,
    Up,
    /// Another gesture (a swipe dismissal) claimed the press.
    Cancel,
}

/// Positions are in design pixels of the window.
#[derive(Clone, Copy, Debug)]
pub struct Pointer {
    pub phase: Phase,
    pub pos: Point<f32>,
    pub source: Source,
    pub at: Instant,
}

impl Pointer {
    pub fn is_touch(&self) -> bool {
        self.source == Source::Touch
    }
}

pub type Handler = Box<dyn FnMut(&Pointer, &mut Window, &mut App)>;

thread_local! {
    static MOUSE_AS_TOUCH: Cell<bool> = const { Cell::new(false) };
    static REPLAYING_TOUCH: Cell<bool> = const { Cell::new(false) };
    static CAPTURE: RefCell<Option<(WindowId, Handler)>> = const { RefCell::new(None) };
    static PRESS: Cell<PressContext> = const { Cell::new(PressContext::NONE) };
    static TOUCHES: RefCell<HashMap<WindowId, TouchRouter>> = RefCell::new(HashMap::new());
}

pub fn set_mouse_as_touch(on: bool) {
    MOUSE_AS_TOUCH.with(|c| c.set(on));
}

/// True while a touch's stand-in mouse event is being dispatched, for
/// listeners that take the touch itself and must not count it twice.
pub fn replaying_touch() -> bool {
    REPLAYING_TOUCH.with(|c| c.get())
}

fn source() -> Source {
    if MOUSE_AS_TOUCH.with(|c| c.get()) || REPLAYING_TOUCH.with(|c| c.get()) {
        Source::Touch
    } else {
        Source::Mouse
    }
}

pub fn to_design(pos: Point<Pixels>, window: &Window) -> Point<f32> {
    let rem = f32::from(window.rem_size()).max(0.0001);
    point(f32::from(pos.x) / rem, f32::from(pos.y) / rem)
}

pub fn pointer(phase: Phase, pos: Point<Pixels>, window: &Window) -> Pointer {
    Pointer {
        phase,
        pos: to_design(pos, window),
        source: source(),
        at: Instant::now(),
    }
}

pub fn capture(window: &Window, handler: impl FnMut(&Pointer, &mut Window, &mut App) + 'static) {
    let id = window.window_handle().window_id();
    CAPTURE.with(|c| *c.borrow_mut() = Some((id, Box::new(handler))));
}

/// Takes this window's capture, so an outer widget can take over a press an
/// inner one started and still hand it the events (or a Cancel).
pub fn take_capture(window: &Window) -> Option<Handler> {
    let id = window.window_handle().window_id();
    CAPTURE.with(|c| {
        let mut slot = c.borrow_mut();
        match slot.as_ref() {
            Some((owner, _)) if *owner == id => slot.take().map(|(_, h)| h),
            _ => None,
        }
    })
}

pub fn release_capture() {
    CAPTURE.with(|c| *c.borrow_mut() = None);
}

pub fn cancel_capture(at: Point<f32>, window: &mut Window, cx: &mut App) {
    let taken = CAPTURE.with(|c| c.borrow_mut().take());
    if let Some((_, mut handler)) = taken {
        let p = Pointer {
            phase: Phase::Cancel,
            pos: at,
            source: source(),
            at: Instant::now(),
        };
        handler(&p, window, cx);
    }
}

/// What lies under the current press, reported by the widgets it landed on:
/// the web's touchmove stopPropagation on sliders and selectors, and
/// scrollers away from their top, which the swipe recognizer must respect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PressContext {
    pub widget: PressWidget,
    pub scroll_not_at_top: bool,
    pub vetoed: bool,
}

impl PressContext {
    pub const NONE: Self = Self {
        widget: PressWidget::None,
        scroll_not_at_top: false,
        vetoed: false,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PressWidget {
    None,
    Slider,
    Selector,
}

pub fn press_context() -> PressContext {
    PRESS.with(|p| p.get())
}

pub fn note_press_widget(widget: PressWidget) {
    PRESS.with(|p| {
        let mut c = p.get();
        if c.widget == PressWidget::None {
            c.widget = widget;
        }
        p.set(c);
    });
}

pub fn note_scroll_not_at_top() {
    PRESS.with(|p| {
        let mut c = p.get();
        c.scroll_not_at_top = true;
        p.set(c);
    });
}

pub fn veto_swipe() {
    PRESS.with(|p| {
        let mut c = p.get();
        c.vetoed = true;
        p.set(c);
    });
}

pub type Observer = std::rc::Rc<dyn Fn(&Pointer, &mut Window, &mut App)>;

/// `observer` sees every event: a press before any widget, a move or release
/// after the captured widget.
pub fn install_root(root: Div, observer: Observer) -> Div {
    root.child(hub_listener(observer))
}

fn dispatch(p: &Pointer, window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let taken = CAPTURE.with(|c| {
        let mut slot = c.borrow_mut();
        match slot.as_ref() {
            Some((owner, _)) if *owner == id => slot.take(),
            _ => None,
        }
    });
    if let Some((owner, mut handler)) = taken {
        handler(p, window, cx);
        if p.phase == Phase::Move {
            CAPTURE.with(|c| {
                let mut slot = c.borrow_mut();
                if slot.is_none() {
                    *slot = Some((owner, handler));
                }
            });
        }
    }
}

/// What the primary touch of a window does next, as the mouse event that
/// stands in for it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Routed {
    Down(Point<Pixels>),
    Move(Point<Pixels>),
    Up(Point<Pixels>),
    Cancel(Point<Pixels>),
    Ignore,
}

/// Picks one touch per window to drive the UI, as the web's `isPrimary`
/// does: the first finger down while none are, until it lifts. Other fingers
/// do nothing, and none becomes primary until every finger is up.
#[derive(Default, Debug)]
pub struct TouchRouter {
    down: Vec<TouchId>,
    primary: Option<TouchId>,
}

impl TouchRouter {
    pub fn route(&mut self, e: &TouchEvent) -> Routed {
        let is_primary = self.primary == Some(e.id);
        match e.phase {
            TouchPhase::Started => {
                if self.down.contains(&e.id) {
                    return Routed::Ignore;
                }
                let first = self.down.is_empty();
                self.down.push(e.id);
                if first {
                    self.primary = Some(e.id);
                    Routed::Down(e.position)
                } else {
                    Routed::Ignore
                }
            }
            TouchPhase::Moved if is_primary => Routed::Move(e.position),
            TouchPhase::Moved => Routed::Ignore,
            TouchPhase::Ended | TouchPhase::Cancelled => {
                self.down.retain(|id| *id != e.id);
                if !is_primary {
                    return Routed::Ignore;
                }
                self.primary = None;
                if e.phase == TouchPhase::Ended {
                    Routed::Up(e.position)
                } else {
                    Routed::Cancel(e.position)
                }
            }
        }
    }
}

/// GPUI hands raw touches to listeners while it is dispatching, when no
/// other event can be dispatched, so the stand-in mouse event goes out right
/// after, still ahead of the next platform event.
fn replay_touch(routed: Routed, observer: Observer, window: &mut Window, cx: &mut App) {
    REPLAYING_TOUCH.with(|c| c.set(true));
    let left = MouseButton::Left;
    match routed {
        Routed::Down(position) => {
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: left,
                    position,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
        }
        Routed::Move(position) => {
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    pressed_button: Some(left),
                    modifiers: Modifiers::default(),
                }),
                cx,
            );
        }
        Routed::Up(position) => {
            window.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button: left,
                    position,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                }),
                cx,
            );
        }
        Routed::Cancel(position) => {
            let p = pointer(Phase::Cancel, position, window);
            dispatch(&p, window, cx);
            observer(&p, window, cx);
        }
        Routed::Ignore => {}
    }
    REPLAYING_TOUCH.with(|c| c.set(false));
}

/// Window-wide listeners, so overlays that occlude the root cannot hide a
/// press from the swipe recognizer.
fn hub_listener(observer: Observer) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let touch = observer.clone();
            window.on_mouse_event(move |e: &TouchEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                window.prevent_default();
                let id = window.window_handle().window_id();
                let routed = TOUCHES.with(|t| t.borrow_mut().entry(id).or_default().route(e));
                if routed != Routed::Ignore {
                    let observer = touch.clone();
                    window.defer(cx, move |window, cx| replay_touch(routed, observer, window, cx));
                }
            });
            let down = observer.clone();
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || e.button != MouseButton::Left {
                    return;
                }
                release_capture();
                PRESS.with(|p| p.set(PressContext::NONE));
                let p = pointer(Phase::Down, e.position, window);
                down(&p, window, cx);
            });
            let mv = observer.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || e.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                let p = pointer(Phase::Move, e.position, window);
                dispatch(&p, window, cx);
                mv(&p, window, cx);
            });
            let up = observer.clone();
            window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || e.button != MouseButton::Left {
                    return;
                }
                let p = pointer(Phase::Up, e.position, window);
                dispatch(&p, window, cx);
                up(&p, window, cx);
            });
        },
    )
    .absolute()
    .size_0()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SwipeState {
    Idle,
    Pending,
    Tracking,
    Rejected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwipeOutcome {
    None,
    Commit,
    SnapBack,
}

/// The downward dismiss swipe (useSwipeGesture.ts). Once either axis has
/// moved 8 px the gesture is decided once: it tracks only if it goes mostly
/// down. The web commits at 35% of the screen or on any 0.5 px/ms flick; on a
/// tall screen that is either too far to drag or too easy to do by accident
/// while scrolling, so release commits after a fixed distance, or on a flick
/// that has already covered some ground and was still moving. A slider stops every move once
/// one has gone sideways; a selector lets only its first decided move
/// through, and only if it is vertical.
pub struct SwipeRecognizer {
    pub dimension: f32,
    state: SwipeState,
    pub delta: f32,
    start: Point<f32>,
    began: Instant,
    samples: Vec<(f32, f32)>,
    ctx: PressContext,
    widget_decided: bool,
    widget_horizontal: bool,
}

impl SwipeRecognizer {
    const COMMIT_PX: f32 = 320.0;
    const FLICK_PX: f32 = 120.0;
    const FLICK_VELOCITY: f32 = 0.8;
    const FLICK_PAUSE_MS: f32 = 100.0;
    const SAMPLES: usize = 5;

    pub fn new(dimension: f32) -> Self {
        Self {
            dimension,
            state: SwipeState::Idle,
            delta: 0.0,
            start: point(0.0, 0.0),
            began: Instant::now(),
            samples: Vec::new(),
            ctx: PressContext::NONE,
            widget_decided: false,
            widget_horizontal: false,
        }
    }

    pub fn begin(&mut self, pos: Point<f32>) {
        self.start = pos;
        self.began = Instant::now();
        self.delta = 0.0;
        self.samples.clear();
        self.widget_decided = false;
        self.widget_horizontal = false;
        self.ctx = PressContext::NONE;
        self.state = SwipeState::Pending;
    }

    fn widget_stops(&mut self, d: Point<f32>) -> bool {
        match self.ctx.widget {
            PressWidget::Selector => {
                if self.widget_decided {
                    return true;
                }
                if d.x.abs() < INTENT_PX && d.y.abs() < INTENT_PX {
                    return false;
                }
                self.widget_decided = true;
                d.x.abs() > d.y.abs()
            }
            PressWidget::Slider => {
                if !self.widget_horizontal && (d.x.abs() >= INTENT_PX || d.y.abs() >= INTENT_PX) {
                    self.widget_horizontal = d.x.abs() > d.y.abs();
                }
                self.widget_horizontal
            }
            PressWidget::None => false,
        }
    }

    pub fn update(&mut self, pos: Point<f32>, at: Instant) -> bool {
        if self.state == SwipeState::Pending {
            self.ctx = press_context();
            if self.ctx.vetoed || self.ctx.scroll_not_at_top {
                self.state = SwipeState::Rejected;
            }
        }
        if matches!(self.state, SwipeState::Idle | SwipeState::Rejected) {
            return false;
        }
        let d = point(pos.x - self.start.x, pos.y - self.start.y);
        if self.widget_stops(d) {
            return false;
        }
        let mut started = false;
        if self.state == SwipeState::Pending {
            if d.x.abs() < INTENT_PX && d.y.abs() < INTENT_PX {
                return false;
            }
            if d.x.abs() > d.y.abs() || d.y < 0.0 {
                self.state = SwipeState::Rejected;
                return false;
            }
            self.state = SwipeState::Tracking;
            started = true;
        }
        self.delta = d.y.clamp(0.0, self.dimension);
        let ms = at.duration_since(self.began).as_secs_f32() * 1000.0;
        self.samples.push((ms, self.delta));
        if self.samples.len() > Self::SAMPLES {
            self.samples.remove(0);
        }
        started
    }

    fn velocity(&self, at: Instant) -> f32 {
        let now = at.duration_since(self.began).as_secs_f32() * 1000.0;
        if self.samples.len() < 2
            || now - self.samples[self.samples.len() - 1].0 > Self::FLICK_PAUSE_MS
        {
            return 0.0;
        }
        let (t0, d0) = self.samples[0];
        let (t1, d1) = self.samples[self.samples.len() - 1];
        if t1 > t0 { (d1 - d0) / (t1 - t0) } else { 0.0 }
    }

    pub fn end(&mut self, at: Instant) -> SwipeOutcome {
        let was = self.state;
        self.state = SwipeState::Idle;
        if was != SwipeState::Tracking {
            return SwipeOutcome::None;
        }
        if self.delta >= Self::COMMIT_PX
            || (self.delta >= Self::FLICK_PX && self.velocity(at) >= Self::FLICK_VELOCITY)
        {
            SwipeOutcome::Commit
        } else {
            SwipeOutcome::SnapBack
        }
    }

    pub fn is_tracking(&self) -> bool {
        self.state == SwipeState::Tracking
    }

    pub fn is_active(&self) -> bool {
        matches!(self.state, SwipeState::Pending | SwipeState::Tracking)
    }
}

#[cfg(test)]
mod tests {
    use super::{Routed, SwipeOutcome, SwipeRecognizer, TouchRouter};
    use std::time::{Duration, Instant};

    use gpui_kit::{Pixels, Point, TouchEvent, TouchId, TouchPhase, point, px};

    fn touch(id: u64, phase: TouchPhase, x: f32) -> TouchEvent {
        TouchEvent {
            id: TouchId(id),
            phase,
            position: point(px(x), px(10.)),
            predicted_position: None,
            force: None,
        }
    }

    fn at(x: f32) -> Point<Pixels> {
        point(px(x), px(10.))
    }

    #[test]
    fn one_finger_becomes_down_move_up() {
        let mut r = TouchRouter::default();
        assert_eq!(r.route(&touch(1, TouchPhase::Started, 1.)), Routed::Down(at(1.)));
        assert_eq!(r.route(&touch(1, TouchPhase::Moved, 2.)), Routed::Move(at(2.)));
        assert_eq!(r.route(&touch(1, TouchPhase::Ended, 3.)), Routed::Up(at(3.)));
        assert_eq!(r.route(&touch(1, TouchPhase::Moved, 4.)), Routed::Ignore);
    }

    #[test]
    fn a_cancelled_primary_cancels() {
        let mut r = TouchRouter::default();
        r.route(&touch(1, TouchPhase::Started, 1.));
        assert_eq!(r.route(&touch(1, TouchPhase::Cancelled, 2.)), Routed::Cancel(at(2.)));
        assert_eq!(r.route(&touch(2, TouchPhase::Started, 5.)), Routed::Down(at(5.)));
    }

    #[test]
    fn extra_fingers_are_ignored_and_none_takes_over_until_all_lift() {
        let mut r = TouchRouter::default();
        r.route(&touch(1, TouchPhase::Started, 1.));
        assert_eq!(r.route(&touch(2, TouchPhase::Started, 50.)), Routed::Ignore);
        assert_eq!(r.route(&touch(2, TouchPhase::Moved, 60.)), Routed::Ignore);
        assert_eq!(r.route(&touch(1, TouchPhase::Moved, 2.)), Routed::Move(at(2.)));
        assert_eq!(r.route(&touch(1, TouchPhase::Ended, 2.)), Routed::Up(at(2.)));
        assert_eq!(r.route(&touch(2, TouchPhase::Moved, 70.)), Routed::Ignore);
        assert_eq!(r.route(&touch(3, TouchPhase::Started, 9.)), Routed::Ignore);
        assert_eq!(r.route(&touch(3, TouchPhase::Ended, 9.)), Routed::Ignore);
        assert_eq!(r.route(&touch(2, TouchPhase::Ended, 70.)), Routed::Ignore);
        assert_eq!(r.route(&touch(4, TouchPhase::Started, 8.)), Routed::Down(at(8.)));
    }

    #[test]
    fn a_repeated_start_for_a_down_finger_is_ignored() {
        let mut r = TouchRouter::default();
        r.route(&touch(1, TouchPhase::Started, 1.));
        assert_eq!(r.route(&touch(1, TouchPhase::Started, 1.)), Routed::Ignore);
        assert_eq!(r.route(&touch(1, TouchPhase::Ended, 1.)), Routed::Up(at(1.)));
    }

    /// A straight drag by (dx, dy) over `ms`, held still for `hold` at the end.
    fn swipe(dx: f32, dy: f32, ms: u64, hold: u64) -> SwipeOutcome {
        let mut r = SwipeRecognizer::new(1920.0);
        r.begin(point(300.0, 200.0));
        let t0 = Instant::now();
        for i in 1..=10u64 {
            let k = i as f32 / 10.0;
            r.update(point(300.0 + dx * k, 200.0 + dy * k), t0 + Duration::from_millis(ms * i / 10));
        }
        r.end(t0 + Duration::from_millis(ms + hold))
    }

    #[test]
    fn swipes_dismiss_by_distance_or_flick() {
        assert_eq!(swipe(0.0, 340.0, 1500, 0), SwipeOutcome::Commit, "a slow drag far enough");
        assert_eq!(swipe(0.0, 300.0, 1500, 0), SwipeOutcome::SnapBack, "not quite far enough");
        assert_eq!(swipe(0.0, 200.0, 150, 0), SwipeOutcome::Commit, "a flick");
        assert_eq!(swipe(0.0, 80.0, 40, 0), SwipeOutcome::SnapBack, "a twitch is not a flick");
        assert_eq!(swipe(0.0, 200.0, 150, 300), SwipeOutcome::SnapBack, "stopping cancels the flick");
        assert_eq!(swipe(300.0, 200.0, 150, 0), SwipeOutcome::None, "sideways");
        assert_eq!(swipe(0.0, -400.0, 150, 0), SwipeOutcome::None, "up");
    }
}
