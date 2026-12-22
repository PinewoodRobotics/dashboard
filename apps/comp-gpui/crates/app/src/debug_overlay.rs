//! F3 overlay (comp-godot ui/debug/debug_overlay.gd): the NT client's
//! diagnostics and a table of every `/dash` topic the dashboard reads, with
//! the value the model holds. F3 toggles it on the focused window;
//! `--debug-overlay` opens it at start.

use std::collections::HashSet;

use dash_core::dash::wire;
use gpui_kit::*;

use crate::mock::MockData;
use crate::theme::{ACCENT, BLACK, MONO, WHITE, ZINC_400, alpha, hex, u};
use crate::widgets::{Axis2, Scroll};

const TYPE_W: f32 = 120.0;

pub struct TopicRow {
    pub name: &'static str,
    pub kind: &'static str,
    pub value: Option<String>,
    pub age_ms: Option<i64>,
}

fn quoted_list(items: &[String]) -> String {
    let s = format!(
        "[{}]",
        items
            .iter()
            .map(|x| format!("\"{x}\""))
            .collect::<Vec<_>>()
            .join(", ")
    );
    if s.chars().count() <= 80 {
        s
    } else {
        s.chars().take(77).collect::<String>() + "..."
    }
}

pub fn topics(d: &MockData) -> Vec<TopicRow> {
    let m = &d.dash;
    let now = d.now_us();
    let age = |at: i64| Some((now - at).max(0) / 1000);
    let robot = m.robot();
    let row = |name, kind, value: Option<String>, age_ms: Option<i64>| TopicRow {
        name,
        kind,
        value,
        age_ms,
    };
    let motion = m.motion();
    let clock = m.clock();
    let path = m.path();
    let mut out = vec![
        row(
            wire::HELLO,
            "int[]",
            m.hello().map(|h| {
                format!(
                    "[{}, {}, {}, {}, {}, {}]",
                    h.core_major, h.core_minor, h.season, h.game_rev, h.boot_id, h.caps
                )
            }),
            None,
        ),
        row(
            wire::STATE,
            "struct:DashState",
            robot.state.map(|s| {
                let alliance = match robot.is_red {
                    Some(true) => "red",
                    Some(false) => "blue",
                    None => "unknown",
                };
                format!("{} {alliance}", s.name())
            }),
            None,
        ),
        row(
            wire::CLOCK,
            "struct:DashClock",
            clock.map(|c| {
                format!(
                    "{:?} {} s{}",
                    c.value.period,
                    c.value.remaining_s,
                    if c.value.running { "" } else { " stopped" }
                )
            }),
            clock.and_then(|c| age(c.at_us)),
        ),
        row(
            wire::MOTION,
            "struct:DashMotion",
            motion.map(|t| {
                let v = &t.value;
                format!(
                    "{:.4} {:.4} {:.4}  v {:.2} {:.2} {:.2}{}",
                    v.x,
                    v.y,
                    v.heading,
                    v.vx,
                    v.vy,
                    v.omega,
                    if v.localized { "" } else { " not localized" }
                )
            }),
            motion.and_then(|t| age(t.at_us)),
        ),
        row(
            wire::PATH,
            "struct:DashPathPoint[]",
            path.map(|p| format!("{} points", p.value.len())),
            path.and_then(|p| age(p.at_us)),
        ),
        row(
            wire::AUTO_OPTIONS,
            "string[]",
            m.auto_options().map(quoted_list),
            None,
        ),
        row(
            wire::AUTO_SELECTED,
            "string",
            m.auto_selected().map(|s| format!("\"{s}\"")),
            None,
        ),
        row(
            wire::ACK,
            "int[]",
            m.acks()
                .last()
                .map(|a| format!("[{}, {}]", a.nonce, a.result.to_wire())),
            None,
        ),
    ];
    out.sort_by(|a, b| a.name.cmp(b.name));
    out
}

pub fn header_lines(d: &MockData, topic_count: usize) -> [String; 4] {
    let nt = &d.nt;
    let dash = |s: &str| {
        if s.is_empty() {
            "-".to_owned()
        } else {
            s.to_owned()
        }
    };
    let rtt = if nt.rtt_us >= 0 {
        format!("{:.2} ms", nt.rtt_us as f64 / 1000.0)
    } else {
        "-".into()
    };
    let url = if nt.url.is_empty() {
        format!("{}:{}", nt.host, nt.port)
    } else {
        nt.url.clone()
    };
    let source = match (&d.nt_link, &d.replay) {
        (Some(_), _) => "",
        (None, Some(_)) => "  (replay)",
        (None, None) => "  (mock data)",
    };
    [
        "NT4  F3 to close".into(),
        format!(
            "{url}  [{}]  protocol {}",
            nt.state.name(),
            dash(&nt.protocol)
        ),
        format!(
            "rtt {rtt}  offset {} us  server time {} us",
            nt.offset_us, nt.server_time_us
        ),
        format!(
            "topics {topic_count}  values {:.0}/s ({} total)  connects {}  reconnects {}  \
             watchdog {}/{}  last close: {}{source}",
            nt.values_per_s,
            nt.values_total,
            nt.connects,
            nt.reconnects,
            nt.connect_watchdog_fires,
            nt.liveness_fires,
            dash(&nt.last_close)
        ),
    ]
}

#[derive(Default)]
struct OpenWindows(HashSet<WindowId>);

struct Shared(Entity<OpenWindows>);

impl Global for Shared {}

fn state(cx: &mut App) -> Entity<OpenWindows> {
    if let Some(s) = cx.try_global::<Shared>() {
        return s.0.clone();
    }
    let s = cx.new(|_| OpenWindows::default());
    cx.set_global(Shared(s.clone()));
    s
}

pub fn init(cx: &mut App) {
    cx.observe_keystrokes(|e, window, cx| {
        let ks = &e.keystroke;
        if ks.key == "f3" && !ks.modifiers.modified() {
            toggle(window.window_handle().window_id(), cx);
        }
    })
    .detach();
}

pub fn toggle(id: WindowId, cx: &mut App) {
    state(cx).update(cx, |s, cx| {
        if !s.0.remove(&id) {
            s.0.insert(id);
        }
        cx.notify();
    });
}

pub fn open(id: WindowId, cx: &mut App) {
    state(cx).update(cx, |s, cx| {
        if s.0.insert(id) {
            cx.notify();
        }
    });
}

fn cell(text: impl Into<SharedString>) -> Div {
    div()
        .overflow_hidden()
        .whitespace_nowrap()
        .pr(u(12.))
        .child(text.into())
}

fn table_row(cols: [String; 5], color: Rgba) -> Div {
    let [name, kind, value, age, updates] = cols;
    div()
        .flex()
        .w_full()
        .h(u(24.))
        .items_center()
        .text_color(color)
        .child(cell(name).flex_grow(3.0).flex_basis(relative(0.)).min_w_0())
        .child(cell(kind).flex_none().w(u(TYPE_W)))
        .child(
            cell(value)
                .flex_grow(2.0)
                .flex_basis(relative(0.))
                .min_w_0(),
        )
        .child(cell(age).flex_none().w(u(TYPE_W)))
        .child(cell(updates).flex_none().w(u(TYPE_W)))
}

pub fn layer(data: &Entity<MockData>, window: &mut Window, cx: &mut App) -> AnyElement {
    let id = window.window_handle().window_id();
    if !state(cx).read(cx).0.contains(&id) {
        return div().into_any_element();
    }
    let d = data.read(cx);
    let rows = topics(d);
    let header = header_lines(d, rows.len());

    let mut table = Scroll::new("debug-topics", Axis2::Vertical).auto();
    table = table.child(table_row(
        [
            "Topic".into(),
            "Type".into(),
            "Value".into(),
            "Age ms".into(),
            "Updates".into(),
        ],
        ZINC_400,
    ));
    for r in rows {
        let live = r.value.is_some();
        table = table.child(table_row(
            [
                r.name.into(),
                r.kind.into(),
                r.value.unwrap_or_else(|| "-".into()),
                r.age_ms
                    .map(|a| a.to_string())
                    .unwrap_or_else(|| "-".into()),
                "-".into(),
            ],
            if live { WHITE } else { alpha(WHITE, 0.45) },
        ));
    }

    div()
        .id("debug-overlay")
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, window, _| {
            crate::input::veto_swipe(window)
        })
        .p(u(24.))
        .child(
            div()
                .size_full()
                .flex()
                .flex_col()
                .gap(u(12.))
                .p(u(16.))
                .bg(hex(0x0a0a0a))
                .border(u(2.))
                .border_color(ACCENT)
                .font_family(MONO)
                .text_color(WHITE)
                .child(
                    div()
                        .flex_none()
                        .text_size(u(20.))
                        .line_height(u(26.))
                        .children(header.into_iter().map(|l| div().child(l))),
                )
                .child(
                    div()
                        .flex_grow(1.0)
                        .min_h_0()
                        .bg(BLACK)
                        .text_size(u(16.))
                        .child(table),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::Scenario;

    #[std::prelude::v1::test]
    fn every_dash_topic_listed_once_and_sorted() {
        let d = MockData::new(Scenario::Teleop);
        let rows = topics(&d);
        assert_eq!(rows.len(), 8);
        assert!(rows.windows(2).all(|w| w[0].name < w[1].name));
        assert!(rows.iter().all(|r| r.name.starts_with("/dash/")));
        let hello = rows.iter().find(|r| r.name == wire::HELLO).unwrap();
        assert_eq!(
            hello.value.as_deref(),
            Some("[1, 1, 2027, 0, 123456789, 1]")
        );
        let state = rows.iter().find(|r| r.name == wire::STATE).unwrap();
        assert_eq!(state.value.as_deref(), Some("HUMAN blue"));
        assert_eq!(quoted_list(&["a".into(), "b".into()]), "[\"a\", \"b\"]");
        let long: Vec<String> = (0..30).map(|i| format!("auto {i}")).collect();
        assert!(quoted_list(&long).ends_with("...") && quoted_list(&long).chars().count() == 80);
    }
}
