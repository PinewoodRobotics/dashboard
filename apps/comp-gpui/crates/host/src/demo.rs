//! `--demo-input`: scripted pointer input dispatched through the window like real input, so
//! hit testing, capture and the renderer round trip are all exercised. Each stage is logged as
//! `demo: <stage>` so an outside script can take screenshots in step.

use std::time::{Duration, Instant};

use drive_sim::{DURATION_S, DriveSim, PARTS, SAMPLE_HZ, touches};
use gpui_kit::*;
use host::bridge3d::Bridge3d;
use protocol::PointerPhase;

const STEP: Duration = Duration::from_millis(16);

fn log(stage: &str) {
    eprintln!("demo: {stage} at {}", protocol::now_us());
}

async fn wait(cx: &mut AsyncApp, duration: Duration) {
    cx.background_executor().timer(duration).await;
}

fn send(cx: &mut AsyncApp, window: AnyWindowHandle, input: PlatformInput) {
    cx.update_window(window, |_, window, cx| {
        window.dispatch_event(input, cx);
    })
    .ok();
}

async fn drag(
    cx: &mut AsyncApp,
    window: AnyWindowHandle,
    from: Point<Pixels>,
    step: Point<Pixels>,
    steps: u32,
    hold: Duration,
) {
    send(
        cx,
        window,
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: from,
            click_count: 1,
            ..Default::default()
        }),
    );
    let mut position = from;
    for _ in 0..steps {
        wait(cx, STEP).await;
        position = point(position.x + step.x, position.y + step.y);
        send(
            cx,
            window,
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                pressed_button: Some(MouseButton::Left),
                ..Default::default()
            }),
        );
    }
    log("drag held");
    wait(cx, hold).await;
    send(
        cx,
        window,
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..Default::default()
        }),
    );
}

/// `view_point` is a point over the 3D view, `drawer_point` one over the drawer.
pub fn run(
    window: AnyWindowHandle,
    view_point: Point<Pixels>,
    drawer_point: Point<Pixels>,
    cx: &mut App,
) {
    cx.spawn(async move |cx| {
        wait(cx, Duration::from_secs(12)).await;
        log("start");
        wait(cx, Duration::from_secs(2)).await;

        log("drag on view");
        drag(
            cx,
            window,
            view_point,
            point(px(8.), px(1.5)),
            40,
            Duration::from_millis(2500),
        )
        .await;
        log("drag released");
        wait(cx, Duration::from_secs(3)).await;

        log("wheel on view");
        for _ in 0..12 {
            send(
                cx,
                window,
                PlatformInput::Scroll(ScrollEvent {
                    position: view_point,
                    delta: ScrollDelta::Lines(point(0., 1.)),
                    ..Default::default()
                }),
            );
            wait(cx, Duration::from_millis(30)).await;
        }
        log("wheel done");
        wait(cx, Duration::from_secs(3)).await;

        log("drag on drawer");
        drag(
            cx,
            window,
            drawer_point,
            point(px(-8.), px(0.)),
            30,
            Duration::from_millis(500),
        )
        .await;
        log("drawer drag released");
        wait(cx, Duration::from_secs(3)).await;
        log("done");
    })
    .detach();
}

fn touch(
    cx: &mut AsyncApp,
    window: AnyWindowHandle,
    id: u64,
    phase: TouchPhase,
    at: Point<Pixels>,
) {
    send(
        cx,
        window,
        PlatformInput::Touch(TouchEvent {
            id: TouchId(id),
            phase,
            position: at,
            predicted_position: None,
            force: None,
        }),
    );
}

/// Fingers that start at `from` and each move by `steps` times their `step`, then lift.
async fn fingers(
    cx: &mut AsyncApp,
    window: AnyWindowHandle,
    fingers: &[(u64, Point<Pixels>, Point<Pixels>)],
    steps: u32,
) {
    for &(id, from, _) in fingers {
        touch(cx, window, id, TouchPhase::Started, from);
    }
    for i in 1..=steps {
        wait(cx, STEP).await;
        for &(id, from, step) in fingers {
            let at = point(from.x + step.x * i as f32, from.y + step.y * i as f32);
            touch(cx, window, id, TouchPhase::Moved, at);
        }
    }
    log("fingers held");
    wait(cx, Duration::from_millis(1500)).await;
    for &(id, from, step) in fingers {
        let at = point(
            from.x + step.x * steps as f32,
            from.y + step.y * steps as f32,
        );
        touch(cx, window, id, TouchPhase::Ended, at);
    }
}

/// `--demo-touch`: GPUI touch events over the 3D view, as a touchscreen sends them: one finger
/// rotates, two spreading fingers zoom in, two moving together pan.
pub fn run_touch(window: AnyWindowHandle, view_point: Point<Pixels>, cx: &mut App) {
    cx.spawn(async move |cx| {
        wait(cx, Duration::from_secs(12)).await;
        log("touch start");
        wait(cx, Duration::from_secs(2)).await;

        log("one finger");
        fingers(cx, window, &[(1, view_point, point(px(6.), px(0.)))], 30).await;
        log("one finger released");
        wait(cx, Duration::from_secs(3)).await;

        log("pinch");
        let gap = point(px(60.), px(0.));
        fingers(
            cx,
            window,
            &[
                (2, view_point - gap, point(px(-4.), px(0.))),
                (3, view_point + gap, point(px(4.), px(0.))),
            ],
            30,
        )
        .await;
        log("pinch released");
        wait(cx, Duration::from_secs(3)).await;

        log("pan2");
        fingers(
            cx,
            window,
            &[
                (4, view_point - gap, point(px(0.), px(4.))),
                (5, view_point + gap, point(px(0.), px(4.))),
            ],
            30,
        )
        .await;
        log("pan2 released");
        wait(cx, Duration::from_secs(3)).await;
        log("done");
    })
    .detach();
}

/// Grows the window in small steps like a live resize drag, then holds still.
pub fn resize(window: AnyWindowHandle, cx: &mut App) {
    cx.spawn(async move |cx| {
        wait(cx, Duration::from_secs(12)).await;
        log("resize start");
        for step in 0..=20 {
            let grow = step as f32 * 12.0;
            cx.update_window(window, |_, window, _| {
                window.resize(size(px(1100. + grow), px(700. + grow * 0.4)));
            })
            .ok();
            wait(cx, Duration::from_millis(25)).await;
        }
        log("resize dragging stopped");
        wait(cx, Duration::from_secs(2)).await;
        log("resize settled");
        wait(cx, Duration::from_secs(1)).await;
        log("done");
    })
    .detach();
}

/// `--demo-drive`: plays the simulated run in place of robot data.
pub fn drive(bridge: WeakEntity<Bridge3d>, started: Instant, cx: &mut App) {
    cx.spawn(async move |cx| {
        let sim = DriveSim::new(false);
        let mut part = "";
        loop {
            let t = started.elapsed().as_secs_f64() % DURATION_S;
            let now = PARTS.iter().rfind(|(start, _)| *start <= t);
            if let Some((_, name)) = now.filter(|(_, name)| *name != part) {
                part = name;
                log(part);
            }
            let sent = bridge.update(cx, |bridge, _| {
                bridge.set_planned_path(sim.planned_path(t), true);
                bridge.set_drive(sim.state(t));
            });
            if sent.is_err() {
                break;
            }
            wait(cx, Duration::from_secs_f64(1.0 / SAMPLE_HZ)).await;
        }
    })
    .detach();
}

/// `--demo-peek`: touches on the heads-up view, in step with the run that started at `started`.
pub fn peek(window: AnyWindowHandle, started: Instant, cx: &mut App) {
    cx.spawn(async move |cx| {
        let mut since = started.elapsed().as_secs_f64() % DURATION_S;
        loop {
            wait(cx, STEP).await;
            let t = started.elapsed().as_secs_f64() % DURATION_S;
            for at in touches::touches(since, t) {
                let phase = match at.phase {
                    PointerPhase::Down => TouchPhase::Started,
                    PointerPhase::Up => TouchPhase::Ended,
                    _ => TouchPhase::Moved,
                };
                if phase != TouchPhase::Moved {
                    log(&format!("finger {} {:?}", at.id, at.phase));
                }
                touch(cx, window, at.id, phase, point(px(at.x), px(at.y)));
            }
            since = t;
        }
    })
    .detach();
}
