//! `--script="tap 42,118; wait 300; drag 1500,300 1800,300; key f3; type ab"`:
//! scripted mouse input in design pixels and key presses, dispatched through
//! GPUI's normal event path, for checking interactions without a person at
//! the screen. `key` takes a GPUI keystroke (f3, backspace, shift-left,
//! cmd-a); `type` presses one key per character of the rest of the step,
//! and a key nothing handles inserts its character into the focused text
//! field, as the OS text input would. With both windows open, steps go to the
//! touchscreen until `on hud`, and back after `on touch`.
//!
//! Touch steps dispatch GPUI `TouchEvent`s, the same input a touchscreen
//! produces: `touch-down ID x,y`, `touch-move ID x,y`, `touch-up ID x,y` and
//! `touch-cancel ID x,y` drive one finger; `touch-tap x,y` and
//! `touch-drag a b [ms]` are one-finger gestures; `pinch x,y FROM TO [ms]`
//! spreads two fingers on a horizontal line through x,y from FROM to TO
//! apart, and `pan2 a b [ms]` moves two fingers 80 apart from a to b.
//!
//! `drive human`, `drive fsd` and `drive parked` have a fixture's robot report who drives, and
//! `alliance red` and `alliance blue` its alliance. `link down` and `link up` drop and restore its
//! connection. `answer CODE` has it answer every command with that ack code, `answer none` with
//! nothing and `answer all` as a robot would.

use std::time::Duration;

use dash_core::dash::DriveState;
use dash_core::playback::Alliance;
use gpui_kit::*;

use crate::mock::{Answers, MockData};
use crate::windows::ScreenKind;

#[derive(Clone, Debug)]
pub enum Step {
    Down(Point<f32>),
    Move(Point<f32>),
    Up(Point<f32>),
    Wait(u64),
    On(ScreenKind),
    Key(Keystroke),
    Touch(u64, TouchPhase, Point<f32>),
    Drive(DriveState),
    Alliance(Alliance),
    Link(bool),
    Answer(Answers),
}

fn parse_keystroke(spec: &str) -> anyhow::Result<Keystroke> {
    let mut parts: Vec<&str> = spec.split('-').collect();
    let key = parts.pop().filter(|k| !k.is_empty());
    let key = key.ok_or_else(|| anyhow::anyhow!("bad key {spec}"))?;
    let mut modifiers = Modifiers::default();
    for m in parts {
        match m {
            "cmd" | "platform" => modifiers.platform = true,
            "ctrl" => modifiers.control = true,
            "alt" => modifiers.alt = true,
            "shift" => modifiers.shift = true,
            _ => anyhow::bail!("bad modifier {m} in {spec}"),
        }
    }
    Ok(Keystroke {
        modifiers,
        key: key.to_owned(),
        key_char: None,
    })
}

fn keystroke(key: &str, key_char: Option<String>, shift: bool) -> Keystroke {
    Keystroke {
        modifiers: Modifiers {
            shift,
            ..Modifiers::default()
        },
        key: key.to_owned(),
        key_char,
    }
}

fn parse_point(s: &str) -> anyhow::Result<Point<f32>> {
    let (x, y) = s
        .split_once(',')
        .ok_or_else(|| anyhow::anyhow!("bad point {s}"))?;
    Ok(point(x.trim().parse()?, y.trim().parse()?))
}

const GESTURE_STEPS: u64 = 12;

fn lerp(a: Point<f32>, b: Point<f32>, t: f32) -> Point<f32> {
    point(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

/// Fingers that start at `from`, move together to `to` over `ms`, and lift.
fn fingers(out: &mut Vec<Step>, ids: &[u64], from: &[Point<f32>], to: &[Point<f32>], ms: u64) {
    for (id, p) in ids.iter().zip(from) {
        out.push(Step::Touch(*id, TouchPhase::Started, *p));
    }
    for i in 1..=GESTURE_STEPS {
        let t = i as f32 / GESTURE_STEPS as f32;
        out.push(Step::Wait(ms / GESTURE_STEPS));
        for ((id, a), b) in ids.iter().zip(from).zip(to) {
            out.push(Step::Touch(*id, TouchPhase::Moved, lerp(*a, *b, t)));
        }
    }
    for (id, p) in ids.iter().zip(to) {
        out.push(Step::Touch(*id, TouchPhase::Ended, *p));
    }
}

fn touch_phase(name: &str) -> Option<TouchPhase> {
    Some(match name {
        "touch-down" => TouchPhase::Started,
        "touch-move" => TouchPhase::Moved,
        "touch-up" => TouchPhase::Ended,
        "touch-cancel" => TouchPhase::Cancelled,
        _ => return None,
    })
}

pub fn parse(script: &str) -> anyhow::Result<Vec<Step>> {
    let mut out = Vec::new();
    let mut next_id = 1000u64;
    let mut fresh = || {
        next_id += 1;
        next_id
    };
    for cmd in script.split(';').map(str::trim).filter(|c| !c.is_empty()) {
        if let Some(text) = cmd.strip_prefix("type ") {
            out.extend(text.chars().map(|c| {
                let lower = if c == ' ' {
                    "space".to_owned()
                } else {
                    c.to_lowercase().to_string()
                };
                Step::Key(keystroke(&lower, Some(c.to_string()), c.is_uppercase()))
            }));
            continue;
        }
        let parts: Vec<&str> = cmd.split_whitespace().collect();
        match parts.as_slice() {
            ["wait", ms] => out.push(Step::Wait(ms.parse()?)),
            ["drive", "human"] => out.push(Step::Drive(DriveState::Human)),
            ["drive", "fsd"] => out.push(Step::Drive(DriveState::Fsd)),
            ["drive", "parked"] => out.push(Step::Drive(DriveState::Parked)),
            ["link", "up"] => out.push(Step::Link(true)),
            ["link", "down"] => out.push(Step::Link(false)),
            ["answer", "all"] => out.push(Step::Answer(Answers::Robot)),
            ["answer", "none"] => out.push(Step::Answer(Answers::Nothing)),
            ["answer", code] => out.push(Step::Answer(Answers::Always(code.parse()?))),
            ["alliance", "red"] => out.push(Step::Alliance(Alliance::Red)),
            ["alliance", "blue"] => out.push(Step::Alliance(Alliance::Blue)),
            ["on", "hud"] => out.push(Step::On(ScreenKind::Hud)),
            ["on", "touch"] => out.push(Step::On(ScreenKind::Touch)),
            ["down", p] => out.push(Step::Down(parse_point(p)?)),
            ["move", p] => out.push(Step::Move(parse_point(p)?)),
            ["up", p] => out.push(Step::Up(parse_point(p)?)),
            ["key", k] => out.push(Step::Key(parse_keystroke(k)?)),
            [name, id, p] if touch_phase(name).is_some() => {
                let phase = touch_phase(name).unwrap();
                out.push(Step::Touch(id.parse()?, phase, parse_point(p)?));
            }
            ["touch-tap", p] => {
                let (id, p) = (fresh(), parse_point(p)?);
                out.extend([
                    Step::Touch(id, TouchPhase::Started, p),
                    Step::Wait(50),
                    Step::Touch(id, TouchPhase::Ended, p),
                ]);
            }
            ["touch-drag", a, b, rest @ ..] => {
                let (a, b) = (parse_point(a)?, parse_point(b)?);
                let ms = rest.first().map(|s| s.parse()).transpose()?.unwrap_or(300);
                fingers(&mut out, &[fresh()], &[a], &[b], ms);
            }
            ["pinch", c, from, to, rest @ ..] => {
                let c = parse_point(c)?;
                let (from, to): (f32, f32) = (from.parse()?, to.parse()?);
                let ms = rest.first().map(|s| s.parse()).transpose()?.unwrap_or(400);
                let pair = |gap: f32| [point(c.x - gap / 2.0, c.y), point(c.x + gap / 2.0, c.y)];
                fingers(&mut out, &[fresh(), fresh()], &pair(from), &pair(to), ms);
            }
            ["pan2", a, b, rest @ ..] => {
                let (a, b) = (parse_point(a)?, parse_point(b)?);
                let ms = rest.first().map(|s| s.parse()).transpose()?.unwrap_or(400);
                let pair = |p: Point<f32>| [point(p.x - 40.0, p.y), point(p.x + 40.0, p.y)];
                fingers(&mut out, &[fresh(), fresh()], &pair(a), &pair(b), ms);
            }
            ["tap", p] => {
                let p = parse_point(p)?;
                out.extend([Step::Down(p), Step::Wait(50), Step::Up(p)]);
            }
            ["drag", a, b, rest @ ..] => {
                let (a, b) = (parse_point(a)?, parse_point(b)?);
                let ms: u64 = rest.first().map(|s| s.parse()).transpose()?.unwrap_or(300);
                let steps = 12u64;
                out.push(Step::Down(a));
                for i in 1..=steps {
                    let t = i as f32 / steps as f32;
                    out.push(Step::Wait(ms / steps));
                    out.push(Step::Move(point(
                        a.x + (b.x - a.x) * t,
                        a.y + (b.y - a.y) * t,
                    )));
                }
                out.push(Step::Up(b));
            }
            _ => anyhow::bail!("unknown script step: {cmd}"),
        }
    }
    Ok(out)
}

pub fn run(
    windows: Vec<(ScreenKind, AnyWindowHandle)>,
    steps: Vec<Step>,
    data: Entity<MockData>,
    cx: &mut App,
) {
    let find = move |kind| windows.iter().find(|(k, _)| *k == kind).map(|(_, h)| *h);
    let Some(mut handle) = find(ScreenKind::Touch).or_else(|| find(ScreenKind::Hud)) else {
        return;
    };
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(800))
            .await;
        for step in steps {
            if let Step::Wait(ms) = step {
                cx.background_executor()
                    .timer(Duration::from_millis(ms))
                    .await;
                continue;
            }
            if let Step::Drive(_) | Step::Alliance(_) | Step::Link(_) | Step::Answer(_) = step {
                data.update(cx, |d, cx| {
                    if d.nt_link.is_none() && d.replay.is_none() {
                        match step {
                            Step::Drive(state) => d.put_drive(state),
                            Step::Alliance(alliance) => d.put_alliance(Some(alliance.is_red())),
                            Step::Answer(answers) => d.robot.answers = answers,
                            Step::Link(up) => d.relink(up),
                            _ => {}
                        }
                        d.refresh_drive();
                        cx.notify();
                    }
                });
                continue;
            }
            if let Step::On(kind) = step {
                match find(kind) {
                    Some(h) => handle = h,
                    None => {
                        eprintln!("comp-gpui: script: the {kind:?} window is not open");
                        return;
                    }
                }
                continue;
            }
            if let Step::Key(keystroke) = step {
                let _ = handle.update(cx, |_, window, cx| {
                    let text = keystroke.key_char.clone();
                    let result = window.dispatch_event(
                        PlatformInput::KeyDown(KeyDownEvent {
                            keystroke,
                            is_held: false,
                            prefer_character_input: false,
                        }),
                        cx,
                    );
                    if let Some(text) = text.filter(|_| result.propagate) {
                        crate::widgets::type_into_focused(&text, window, cx);
                    }
                });
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                continue;
            }
            let _ = handle.update(cx, |_, window, cx| {
                let (rem, origin) = (window.rem_size(), crate::input::layout_origin(window));
                let at = |p: Point<f32>| origin + point(rem * p.x, rem * p.y);
                let event = match step {
                    Step::Down(p) => PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position: at(p),
                        modifiers: Modifiers::default(),
                        click_count: 1,
                        first_mouse: false,
                    }),
                    Step::Move(p) => PlatformInput::MouseMove(MouseMoveEvent {
                        position: at(p),
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::default(),
                    }),
                    Step::Up(p) => PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position: at(p),
                        modifiers: Modifiers::default(),
                        click_count: 1,
                    }),
                    Step::Touch(id, phase, p) => PlatformInput::Touch(TouchEvent {
                        id: TouchId(id),
                        phase,
                        position: at(p),
                        predicted_position: None,
                        force: None,
                    }),
                    Step::Wait(_) | Step::On(_) | Step::Key(_) | Step::Drive(_) | Step::Alliance(_) | Step::Link(_) | Step::Answer(_) => {
                        unreachable!()
                    },
                };
                window.dispatch_event(event, cx);
            });
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
        }
    })
    .detach();
}
