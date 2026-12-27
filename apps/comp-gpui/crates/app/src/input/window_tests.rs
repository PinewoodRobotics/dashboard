use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::*;

use super::{Finger, Phase, Source, WINDOWS, capture, close_window, finger_area, install_root};
use crate::hud::HudScreen;
use crate::mock::{MockData, Scenario};
use crate::theme::{HUD_DESIGN, TOUCH_DESIGN};
use crate::touch::{TabId, TouchScreen, TouchStart};
use crate::touch_test;
use crate::widgets::{Button, ButtonStyle};

type Log<T> = Rc<RefCell<Vec<T>>>;

#[derive(Clone, Default)]
struct Seen {
    pad: Log<(Phase, Source)>,
    fingers: Log<Finger>,
    taps: Log<()>,
}

impl Seen {
    fn pad(&self) -> Vec<Phase> {
        self.pad.take().into_iter().map(|(phase, _)| phase).collect()
    }

    fn fingers(&self) -> Vec<(u64, Phase, (f32, f32))> {
        let at = |p: Point<Pixels>| (f32::from(p.x), f32::from(p.y));
        self.fingers.take().into_iter().map(|f| (f.id, f.phase, at(f.pos))).collect()
    }

    fn taps(&self) -> usize {
        self.taps.take().len()
    }
}

/// A press pad at the top left, a button below it, and from x = 200 a finger
/// area with a cover over its bottom half.
struct Panel {
    seen: Seen,
    area: bool,
}

const PAD: (f32, f32) = (50., 50.);
const BUTTON: (f32, f32) = (50., 220.);

impl Render for Panel {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        window.set_rem_size(px(1.));
        let Seen { pad, fingers, taps } = self.seen.clone();
        let root = div()
            .size_full()
            .child(
                div().absolute().size(px(100.)).on_mouse_down(MouseButton::Left, move |_, window, _| {
                    let pad = pad.clone();
                    pad.borrow_mut().push((Phase::Down, super::source(window)));
                    capture(window, move |p, _, _| pad.borrow_mut().push((p.phase, p.source)));
                }),
            )
            .child(
                div().absolute().top(px(200.)).size(px(100.)).child(
                    Button::new("button", "Tap", ButtonStyle::Primary)
                        .on_tap(move |_, _| taps.borrow_mut().push(())),
                ),
            )
            .children(self.area.then(|| {
                div()
                    .absolute()
                    .left(px(200.))
                    .size(px(400.))
                    .child(finger_area("area", move |f, _, _| fingers.borrow_mut().push(*f)))
                    .child(div().absolute().top(px(200.)).size_full().occlude())
            }));
        install_root(root, Rc::new(|_, _, _| {}))
    }
}

fn app() -> TestAppContext {
    let cx = TestAppContext::single();
    cx.update(|cx| {
        gpui_kit::base::init(cx);
        crate::widgets::init_text_input(cx);
        super::init(cx);
    });
    cx
}

fn panel(cx: &mut TestAppContext) -> (WindowHandle<Panel>, Seen) {
    let seen = Seen::default();
    let view = Panel {
        seen: seen.clone(),
        area: true,
    };
    let window = cx.open_window(size(px(600.), px(400.)), |window, cx| {
        super::cancel_on_close(window, cx);
        view
    });
    (window, seen)
}

fn send(cx: &mut TestAppContext, window: impl Into<AnyWindowHandle>, event: impl InputEvent) {
    window
        .into()
        .update(cx, |_, window, cx| window.dispatch_event(event.to_platform_input(), cx))
        .unwrap();
    cx.run_until_parked();
}

fn touch(
    cx: &mut TestAppContext,
    window: impl Into<AnyWindowHandle>,
    id: u64,
    phase: TouchPhase,
    (x, y): (f32, f32),
) {
    let event = TouchEvent {
        id: TouchId(id),
        phase,
        position: point(px(x), px(y)),
        predicted_position: None,
        force: None,
    };
    send(cx, window, event);
}

use TouchPhase::{Cancelled, Ended, Moved, Started};

#[std::prelude::v1::test]
fn two_windows_are_pressed_together() {
    let mut cx = app();
    let ((a, seen_a), (b, seen_b)) = (panel(&mut cx), panel(&mut cx));
    // Both platforms count touch ids per window, so the same id is down twice.
    touch(&mut cx, a, 1, Started, PAD);
    touch(&mut cx, b, 1, Started, PAD);
    touch(&mut cx, a, 1, Moved, (60., 50.));
    touch(&mut cx, b, 1, Moved, (60., 50.));
    touch(&mut cx, a, 1, Ended, (60., 50.));
    touch(&mut cx, b, 1, Moved, (70., 50.));
    touch(&mut cx, b, 1, Ended, (70., 50.));
    assert_eq!(seen_a.pad(), [Phase::Down, Phase::Move, Phase::Up]);
    assert_eq!(seen_b.pad(), [Phase::Down, Phase::Move, Phase::Move, Phase::Up]);
}

#[std::prelude::v1::test]
fn a_press_is_held_while_the_other_window_is_tapped() {
    let mut cx = app();
    let ((a, seen_a), (b, seen_b)) = (panel(&mut cx), panel(&mut cx));
    touch(&mut cx, a, 1, Started, PAD);
    for id in 5..8 {
        touch(&mut cx, b, id, Started, BUTTON);
        touch(&mut cx, b, id, Ended, BUTTON);
    }
    touch(&mut cx, a, 1, Moved, (60., 50.));
    touch(&mut cx, a, 1, Ended, (60., 50.));
    assert_eq!(seen_b.taps(), 3);
    assert_eq!(seen_a.pad(), [Phase::Down, Phase::Move, Phase::Up]);
}

#[std::prelude::v1::test]
fn a_mouse_drag_and_a_touch_in_another_window_stay_apart() {
    let mut cx = app();
    let ((a, seen_a), (b, seen_b)) = (panel(&mut cx), panel(&mut cx));
    let position = point(px(PAD.0), px(PAD.1));
    send(&mut cx, a, MouseDownEvent { position, click_count: 1, ..Default::default() });
    touch(&mut cx, b, 1, Started, PAD);
    let pressed_button = Some(MouseButton::Left);
    send(&mut cx, a, MouseMoveEvent { position, pressed_button, ..Default::default() });
    touch(&mut cx, b, 1, Ended, PAD);
    send(&mut cx, a, MouseUpEvent { position, click_count: 1, ..Default::default() });
    let mouse = [Phase::Down, Phase::Move, Phase::Up].map(|p| (p, Source::Mouse));
    assert_eq!(seen_a.pad.take(), mouse);
    assert_eq!(seen_b.pad.take(), [Phase::Down, Phase::Up].map(|p| (p, Source::Touch)));
}

#[std::prelude::v1::test]
fn an_area_gets_all_its_fingers_and_the_rest_keeps_one() {
    let mut cx = app();
    let (w, seen) = panel(&mut cx);
    touch(&mut cx, w, 1, Started, (300., 100.));
    touch(&mut cx, w, 2, Started, (400., 100.));
    touch(&mut cx, w, 2, Started, (400., 100.));
    touch(&mut cx, w, 3, Started, (500., 100.));
    touch(&mut cx, w, 1, Moved, (290., 100.));
    touch(&mut cx, w, 2, Moved, (410., 110.));
    assert_eq!(
        seen.fingers(),
        [
            (1, Phase::Down, (100., 100.)),
            (2, Phase::Down, (200., 100.)),
            (3, Phase::Down, (300., 100.)),
            (1, Phase::Move, (90., 100.)),
            (2, Phase::Move, (210., 110.)),
        ]
    );

    touch(&mut cx, w, 4, Started, BUTTON);
    touch(&mut cx, w, 4, Ended, BUTTON);
    assert_eq!(seen.taps(), 1, "a button works while the area is held");

    touch(&mut cx, w, 5, Started, PAD);
    touch(&mut cx, w, 5, Moved, (300., 100.));
    touch(&mut cx, w, 6, Started, PAD);
    touch(&mut cx, w, 1, Moved, PAD);
    assert_eq!(seen.fingers(), [(1, Phase::Move, (-150., 50.))], "a finger keeps its owner");
    touch(&mut cx, w, 5, Ended, (300., 100.));
    assert_eq!(seen.pad(), [Phase::Down, Phase::Move, Phase::Up]);

    touch(&mut cx, w, 2, Cancelled, (410., 110.));
    touch(&mut cx, w, 1, Ended, PAD);
    touch(&mut cx, w, 3, Ended, (500., 100.));
    assert_eq!(
        seen.fingers(),
        [
            (2, Phase::Cancel, (210., 110.)),
            (1, Phase::Up, (-150., 50.)),
            (3, Phase::Up, (300., 100.)),
        ]
    );
}

#[std::prelude::v1::test]
fn an_area_leaves_covered_touches_and_the_mouse_alone() {
    let mut cx = app();
    let (w, seen) = panel(&mut cx);
    touch(&mut cx, w, 1, Started, (300., 300.));
    touch(&mut cx, w, 1, Moved, (300., 100.));
    touch(&mut cx, w, 1, Ended, (300., 100.));
    let position = point(px(300.), px(100.));
    send(&mut cx, w, MouseDownEvent { position, click_count: 1, ..Default::default() });
    send(&mut cx, w, MouseUpEvent { position, click_count: 1, ..Default::default() });
    assert_eq!(seen.fingers(), []);
}

#[std::prelude::v1::test]
fn a_finger_outlives_its_area() {
    let mut cx = app();
    let (w, seen) = panel(&mut cx);
    touch(&mut cx, w, 1, Started, (300., 100.));
    w.update(&mut cx, |panel, _, cx| {
        panel.area = false;
        cx.notify();
    })
    .unwrap();
    cx.run_until_parked();
    touch(&mut cx, w, 1, Ended, (300., 100.));
    touch(&mut cx, w, 2, Started, (300., 100.));
    let phases: Vec<_> = seen.fingers().into_iter().map(|f| (f.0, f.1)).collect();
    assert_eq!(phases, [(1, Phase::Down), (1, Phase::Up)]);
}

#[std::prelude::v1::test]
fn a_cancelled_press_cancels_only_its_window() {
    let mut cx = app();
    let ((a, seen_a), (b, seen_b)) = (panel(&mut cx), panel(&mut cx));
    touch(&mut cx, a, 1, Started, BUTTON);
    touch(&mut cx, b, 1, Started, PAD);
    touch(&mut cx, a, 1, Cancelled, BUTTON);
    touch(&mut cx, b, 1, Ended, PAD);
    assert_eq!(seen_a.taps(), 0);
    assert_eq!(seen_b.pad(), [Phase::Down, Phase::Up]);
    touch(&mut cx, a, 2, Started, BUTTON);
    touch(&mut cx, a, 2, Ended, BUTTON);
    assert_eq!(seen_a.taps(), 1, "the next touch works");
}

#[std::prelude::v1::test]
fn closing_a_window_cancels_its_touches_only() {
    for by_user in [true, false] {
        let mut cx = app();
        let ((a, seen_a), (b, seen_b)) = (panel(&mut cx), panel(&mut cx));
        touch(&mut cx, a, 1, Started, PAD);
        touch(&mut cx, a, 2, Started, (300., 100.));
        touch(&mut cx, b, 1, Started, PAD);
        touch(&mut cx, b, 2, Started, (300., 100.));
        if by_user {
            assert!(VisualTestContext::from_window(a.into(), &cx).simulate_close());
            a.update(&mut cx, |_, window, _| window.remove_window()).unwrap();
        } else {
            a.update(&mut cx, |_, window, cx| close_window(window, cx)).unwrap();
        }
        cx.run_until_parked();
        assert_eq!(seen_a.pad(), [Phase::Down, Phase::Cancel]);
        assert_eq!(seen_a.fingers().last().unwrap().1, Phase::Cancel);
        WINDOWS.with_borrow(|all| {
            assert!(!all.contains_key(&a.window_id()));
            assert!(all.contains_key(&b.window_id()));
        });
        touch(&mut cx, b, 1, Ended, PAD);
        touch(&mut cx, b, 2, Ended, (300., 100.));
        assert_eq!(seen_b.pad(), [Phase::Down, Phase::Up]);
        assert_eq!(seen_b.fingers().last().unwrap().1, Phase::Up);
    }
}

struct Screens {
    hud: WindowHandle<HudScreen>,
    touch: WindowHandle<TouchScreen>,
}

fn screens(cx: &mut TestAppContext, tab: Option<TabId>) -> Screens {
    let data = cx.update(|cx| cx.new(|_| MockData::new(Scenario::PreMatch)));
    cx.update(|cx| crate::autos::init(data.clone(), None, cx));
    let start = TouchStart {
        tab,
        ..Default::default()
    };
    let hud = cx.open_window(HUD_DESIGN.map(px), {
        let data = data.clone();
        |_, cx| HudScreen::new(data, cx)
    });
    let touch = cx.open_window(TOUCH_DESIGN.map(px), |_, cx| TouchScreen::new(data, start, cx));
    Screens { hud, touch }
}

fn open_app(cx: &mut TestAppContext, w: WindowHandle<TouchScreen>) -> Option<TabId> {
    w.update(cx, |screen, _, cx| {
        cx.notify();
        screen.state.active_tab
    })
    .unwrap()
}

#[std::prelude::v1::test]
fn the_touchscreen_works_while_the_hud_is_held() {
    let mut cx = app();
    let s = screens(&mut cx, Some(TabId::Settings));
    touch(&mut cx, s.hud, 1, Started, (900., 800.));
    touch(&mut cx, s.touch, 1, Started, (360., 300.));
    for i in 1..=10 {
        touch(&mut cx, s.hud, 1, Moved, (900. + i as f32, 800.));
        touch(&mut cx, s.touch, 1, Moved, (360., 300. + 60. * i as f32));
    }
    touch(&mut cx, s.touch, 1, Ended, (360., 900.));
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(250));
        open_app(&mut cx, s.touch);
        cx.run_until_parked();
    }
    assert_eq!(open_app(&mut cx, s.touch), None, "swiping down closes the app");
    touch(&mut cx, s.touch, 2, Started, (668., 1868.));
    touch(&mut cx, s.hud, 1, Moved, (950., 800.));
    touch(&mut cx, s.touch, 2, Ended, (668., 1868.));
    let tray = s.touch.update(&mut cx, |screen, _, _| screen.state.tray_open).unwrap();
    assert!(tray, "the apps button opens the tray");
    touch(&mut cx, s.hud, 1, Ended, (950., 800.));
}

#[std::prelude::v1::test]
fn the_touch_test_takes_fingers_on_both_displays() {
    let mut cx = app();
    let s = screens(&mut cx, None);
    cx.update(touch_test::open_all);
    cx.run_until_parked();
    touch(&mut cx, s.touch, 1, Started, (100., 400.));
    touch(&mut cx, s.hud, 1, Started, (500., 400.));
    touch(&mut cx, s.hud, 2, Started, (900., 400.));
    let test = cx.update(touch_test::state);
    cx.update(|cx| {
        let t = test.read(cx);
        assert_eq!((t.touch.touches.len(), t.hud.touches.len()), (1, 2));
    });
    let close = touch_test::close_rect(HUD_DESIGN).center();
    touch(&mut cx, s.hud, 3, Started, (close.x, close.y));
    touch(&mut cx, s.hud, 3, Ended, (close.x, close.y));
    assert!(!cx.update(|cx| test.read(cx).open));
}

#[std::prelude::v1::test]
fn a_letterboxed_hud_maps_touches_into_its_layout() {
    let mut cx = app();
    let data = cx.update(|cx| cx.new(|_| MockData::new(Scenario::PreMatch)));
    let hud = cx.open_window(size(px(1324.), px(993.)), |_, cx| HudScreen::new(data, cx));
    cx.update(touch_test::open_all);
    cx.run_until_parked();
    let (rem, origin) = hud
        .update(&mut cx, |_, window, _| {
            (f32::from(window.rem_size()), super::layout_origin(window))
        })
        .unwrap();
    assert_eq!(
        (f32::from(origin.x), f32::from(origin.y)),
        (0., 124.),
        "bars above and below"
    );
    assert!((rem * HUD_DESIGN.width - 1324.).abs() < 0.01);
    let at = |p: Point<f32>| {
        (
            f32::from(origin.x) + rem * p.x,
            f32::from(origin.y) + rem * p.y,
        )
    };
    let test = cx.update(touch_test::state);

    touch(&mut cx, hud, 1, Started, at(point(960., 540.)));
    let seen = cx.update(|cx| {
        test.read(cx)
            .hud
            .touches
            .values()
            .copied()
            .collect::<Vec<_>>()
    });
    let p = seen[0];
    assert!(
        (p.x - 960.).abs() < 0.5 && (p.y - 540.).abs() < 0.5,
        "{p:?}"
    );
    touch(&mut cx, hud, 1, Ended, at(point(960., 540.)));

    let close = touch_test::close_rect(HUD_DESIGN).center();
    let unmapped = (rem * close.x, rem * close.y);
    touch(&mut cx, hud, 2, Started, unmapped);
    touch(&mut cx, hud, 2, Ended, unmapped);
    assert!(
        cx.update(|cx| test.read(cx).open),
        "a tap above the button misses it"
    );
    touch(&mut cx, hud, 3, Started, at(close));
    touch(&mut cx, hud, 3, Ended, at(close));
    assert!(!cx.update(|cx| test.read(cx).open));
}
