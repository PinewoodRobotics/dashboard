//! Auto selector (AutoSelector.tsx, Godot's auto_tab.gd), laid out for a
//! portrait touchscreen. From the top: the current choice and whether the
//! robot has it ([`choice`]); the viewed auto's title, description, preview
//! and Select button; and the list, nearest the hand: "No Auto", then every
//! exported auto, then the autos the robot lists that the export lacks
//! (selectable, no preview). A tap on the list views an auto, Select chooses
//! it, sending one `/dash/cmd` the robot must acknowledge. Everything above
//! the list has a fixed height, so rows never move under a finger. Selection
//! logic lives in `dash_core::dash::auto_select`; the export summary and
//! Reload Autos are on the Settings tab ([`export_box`]).

mod choice;
mod export_box;
mod kit;
mod preview;
mod scrub;
mod stance;

use std::cell::Cell;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use dash_core::autos::FreshnessLevel;
use dash_core::dash::auto_select::{NONE, find_match};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use choice::{Choice, Tone, current_choice, title_of};
pub(super) use export_box::export_box;
use kit::{AMBER, Btn, Look, ROSE_TEXT, text};
use preview::{Notes, PreviewState};

use super::TouchScreen;
use crate::autos::service;
use crate::icons::lucide;
use crate::theme::{
    ACCENT, BLACK, CARD, PANEL, SELECTED_FILL, TRANSPARENT, WHITE, ZINC_300, ZINC_400, ZINC_600,
    hex, u,
};
use crate::widgets::{Axis2, OnTap, Scroll, press_state, reveal_in_scroll, tappable};

const NO_AUTO_DESC: &str = "Do not run an autonomous routine";
const NO_AUTO_DETAIL: &str =
    "Do not run an autonomous routine. The robot will stay still during autonomous.";
const ROBOT_ONLY_DESC: &str = "On the robot: no preview, not exported";
const ROBOT_ONLY_DETAIL: &str =
    "The robot has this auto, but the dashboard's export does not, so there is no preview.";
const LOCK_TEXT: &str = "Locked: autos change only while the robot is parked";
const AMBER_BG: Rgba = Rgba {
    r: 0.961,
    g: 0.62,
    b: 0.043,
    a: 0.15,
};
const AMBER_LINE: Rgba = Rgba {
    r: 0.984,
    g: 0.749,
    b: 0.141,
    a: 0.6,
};
const AMBER_TEXT: Rgba = hex(0xfef3c7);
const PAD: f32 = 16.0;
const GAP: f32 = 12.0;
const CHOICE_H: f32 = 160.0;
const DETAIL_H: f32 = 90.0;
const SELECT_H: f32 = 84.0;
const ROW_MIN: f32 = 68.0;
const ROW_MAX: f32 = 104.0;
const ROW_GAP: f32 = 6.0;
const EMPTY_H: f32 = 160.0;

fn export_old(age: &str) -> String {
    format!("This export is {age} old: re-export the autos if a path changed")
}

/// How the list's rows are laid out in the height it has: two columns come
/// before scrolling, so every auto stays in view.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Grid {
    cols: usize,
    rows: usize,
    row_h: f32,
}

impl Grid {
    fn fit(height: f32, count: usize) -> Self {
        let row_h = |rows: usize| (height + ROW_GAP) / rows.max(1) as f32 - ROW_GAP;
        let cols = if row_h(count) >= ROW_MIN { 1 } else { 2 };
        let rows = count.div_ceil(cols);
        Self {
            cols,
            rows,
            row_h: row_h(rows).floor().clamp(ROW_MIN, ROW_MAX),
        }
    }

    /// Top and bottom of item `i`; items run down each column in turn.
    fn span(&self, i: usize) -> (f32, f32) {
        let top = (i % self.rows.max(1)) as f32 * (self.row_h + ROW_GAP);
        (top, top + self.row_h)
    }
}

struct TabState {
    viewing: String,
    no_preview_key: Option<String>,
    howard_pick: usize,
    reveal: Option<String>,
    list_h: Rc<Cell<f32>>,
    preview: Entity<PreviewState>,
    _observe: Subscription,
}

#[derive(Clone)]
struct RowInfo {
    name: String,
    title: String,
    desc: String,
}

/// The auto the robot will run, as far as this dashboard knows.
fn choice_panel(c: &Choice, title: String, locked: bool) -> Div {
    let color = c.tone.color();
    let (bg, border) = match c.tone {
        Tone::Good => (SELECTED_FILL, ACCENT),
        Tone::Idle => (PANEL, ZINC_600),
        _ => (PANEL, color),
    };
    let name_px = if title.chars().count() > 24 { 36. } else { 46. };
    let top = div()
        .flex_none()
        .h(u(40.))
        .px(u(16.))
        .flex()
        .flex_row()
        .items_center()
        .gap(u(10.));
    let top = if locked {
        top.bg(AMBER_BG)
            .border_b(px(1.))
            .border_color(AMBER_LINE)
            .child(lucide("lock", 20., AMBER_TEXT))
            .child(text(LOCK_TEXT, 18., 600, AMBER_TEXT, 24.))
    } else {
        top.child(text(c.label, 18., 400, ZINC_300, 24.))
    };
    div()
        .flex_none()
        .w_full()
        .h(u(CHOICE_H))
        .flex()
        .flex_col()
        .bg(bg)
        .border(u(4.))
        .border_color(border)
        .child(top)
        .child(
            div()
                .flex_1()
                .min_h_0()
                .px(u(16.))
                .flex()
                .flex_col()
                .justify_center()
                .gap(u(2.))
                .child(
                    text(
                        title,
                        name_px,
                        600,
                        if c.name.is_empty() { ZINC_400 } else { WHITE },
                        58.,
                    )
                    .truncate(),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(u(10.))
                        .child(lucide(c.icon, 24., color))
                        .child(
                            text(c.status.clone(), 20., 600, color, 26.)
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        ),
                ),
        )
}

#[derive(Clone, Copy)]
struct RowState {
    active: bool,
    viewing: bool,
    /// The robot has the active auto.
    confirmed: bool,
    locked: bool,
    narrow: bool,
    height: f32,
}

/// One auto of the list (PathCard.tsx): a 4 px border and a mark on the
/// right for the selected auto, green once the robot has it and amber until
/// then, or a white border for the one being viewed.
fn row(
    id: SharedString,
    info: &RowInfo,
    s: RowState,
    on_tap: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let press = press_state(id.clone(), window, cx);
    let down = press.read(cx).pressed;
    let title_px = if s.narrow { 22. } else { 26. };
    let title = text(info.title.clone(), title_px, 600, WHITE, title_px + 4.);
    let (icon, color, fill) = if s.confirmed {
        ("circle-check", ACCENT, SELECTED_FILL)
    } else {
        ("clock-alert", AMBER, PANEL)
    };
    let mark = s.active.then(|| {
        div()
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap(u(8.))
            .when(!s.narrow, |d| {
                d.child(text("Selected", 20., 600, color, 24.))
            })
            .child(lucide(icon, 30., color))
    });
    let el = div()
        .id(id)
        .flex_none()
        .w_full()
        .h(u(s.height))
        .overflow_hidden()
        .flex()
        .flex_row()
        .items_center()
        .gap(u(12.))
        .px(u(14.))
        .bg(if down {
            CARD
        } else if s.active {
            fill
        } else {
            PANEL
        })
        .border(u(4.))
        .border_color(if s.active {
            color
        } else if s.viewing {
            WHITE
        } else {
            TRANSPARENT
        })
        .when(s.locked && !s.active, |d| d.opacity(0.5))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(if s.narrow {
                    title.line_clamp(2)
                } else {
                    title.truncate()
                })
                .when(!s.narrow && !info.desc.is_empty(), |d| {
                    d.child(text(info.desc.clone(), 16., 400, ZINC_400, 22.).truncate())
                }),
        )
        .children(mark);
    tappable(el, press, false, Some(Rc::new(on_tap)))
}

/// Under the list when the dashboard has no exported autos. With `on_tap`
/// the export failed to load and a tap retries.
fn empty_card(
    id: SharedString,
    robot_has_some: bool,
    on_tap: Option<OnTap>,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let press = press_state(id.clone(), window, cx);
    let failed = on_tap.is_some();
    let title = if failed {
        "Autos failed to load"
    } else if robot_has_some {
        "No exported autos"
    } else {
        "No autos available"
    };
    let sub = match (failed, robot_has_some) {
        (true, _) => "Tap to retry",
        (false, true) => "Only the autos the robot lists can be selected",
        (false, false) => "The export is empty and the robot lists none",
    };
    let (icon, color) = if failed {
        ("refresh-cw", ROSE_TEXT)
    } else {
        ("file-x", ZINC_300)
    };
    let el = div()
        .id(id)
        .flex_none()
        .w_full()
        .h(u(EMPTY_H))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(u(6.))
        .bg(if press.read(cx).pressed { CARD } else { PANEL })
        .child(lucide(icon, 36., color))
        .child(text(title, 26., 600, color, 32.).mt(u(4.)))
        .child(text(sub, 18., 400, ZINC_400, 24.));
    tappable(el, press, !failed, on_tap)
}

/// What fills the preview box for No Auto.
fn no_auto_box() -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(u(16.))
        .rounded(u(kit::RADIUS))
        .bg(kit::ZINC_950)
        .child(lucide("circle-minus", 72., ZINC_600))
        .child(text(
            "The robot stays still during autonomous",
            22.,
            400,
            ZINC_400,
            28.,
        ))
}

fn random_pick() -> usize {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos() as usize / 7919)
}

pub fn render(
    _ts: &TouchScreen,
    key: u64,
    window: &mut Window,
    cx: &mut Context<TouchScreen>,
) -> impl IntoElement {
    let svc = service(cx);
    svc.update(cx, |s, _| s.note_tab_drawn());
    let state = window.use_keyed_state(("auto-tab", key), cx, {
        let svc = svc.clone();
        move |_, cx| {
            let start = svc.update(cx, |s, _| std::mem::take(&mut s.tab_start));
            TabState {
                viewing: start.view.clone().unwrap_or_default(),
                no_preview_key: None,
                howard_pick: random_pick(),
                reveal: start.view,
                list_h: Rc::new(Cell::new(f32::INFINITY)),
                preview: cx.new(|_| PreviewState::default()),
                _observe: cx.observe(&svc, |_, _, cx| cx.notify()),
            }
        }
    });

    let s = svc.read(cx);
    let lib = &s.model.library;
    let names: Vec<String> = lib.names().into_iter().map(String::from).collect();
    let title = |n: &str| {
        title_of(n, |n| {
            let n = find_match(n, &names).unwrap_or(n);
            lib.display_name(n).to_owned()
        })
    };
    let (robot_only, active, robot_has, locked, choice) = s.read(cx, |sel, m, now| {
        let active = sel.active_name(m);
        (
            sel.robot_only_names(m),
            active.clone(),
            sel.robot_has(m, &active),
            sel.locked(m),
            current_choice(&sel.status(m, now), title),
        )
    });
    let confirmed = robot_has && matches!(choice.tone, Tone::Good | Tone::Idle);
    let choice_title = if choice.name.is_empty() {
        "None chosen".to_owned()
    } else {
        title(&choice.name)
    };
    let extra: Vec<String> = robot_only.clone();

    let viewing = state.update(cx, |st, _| {
        let known = |n: &String| n == NONE || names.contains(n) || extra.contains(n);
        if !known(&st.viewing) {
            st.viewing = if !active.is_empty() {
                active.clone()
            } else {
                names.first().cloned().unwrap_or_else(|| NONE.to_owned())
            };
            st.reveal = Some(st.viewing.clone());
        }
        st.viewing.clone()
    });

    let s = svc.read(cx);
    let lib = &s.model.library;
    let lib_loaded = lib.is_loaded();
    let mut items = vec![RowInfo {
        name: NONE.into(),
        title: "No Auto".into(),
        desc: NO_AUTO_DESC.into(),
    }];
    items.extend(names.iter().map(|n| RowInfo {
        name: n.clone(),
        title: lib.display_name(n).to_owned(),
        desc: lib.description(n).to_owned(),
    }));
    items.extend(extra.iter().map(|n| RowInfo {
        name: n.clone(),
        title: n.clone(),
        desc: ROBOT_ONLY_DESC.into(),
    }));

    let is_extra = viewing != NONE && !names.contains(&viewing);
    let failed = viewing != NONE && !is_extra && !lib.auto_error(&viewing).is_empty();
    let has_preview = viewing != NONE && !is_extra && !failed;
    let no_preview_key = if viewing == NONE || has_preview {
        None
    } else if is_extra {
        Some(format!("robot:{viewing}"))
    } else {
        Some(format!("failed:{viewing}"))
    };

    let validity = s.read(cx, |sel, m, _| sel.validity(m, &viewing));
    let mut warning = validity.text().to_owned();
    if warning.is_empty() && has_preview && !lib.auto_note(&viewing).is_empty() {
        warning = "Event copy broken: older preview".into();
    }
    let fresh = s.freshness(cx);
    if warning.is_empty() {
        match fresh.as_ref().map(|f| f.level) {
            Some(FreshnessLevel::Old) => warning = export_old(&fresh.as_ref().unwrap().age),
            _ => {}
        }
    }
    let start = (s.model.inputs.pre_match && !locked)
        .then(|| s.model.start_check(&viewing))
        .flatten();
    let button = s.read(cx, |sel, m, now| sel.button_for(m, &viewing, now));
    let detail_title = if viewing == NONE {
        "No Auto".to_owned()
    } else {
        lib.display_name(&viewing).to_owned()
    };
    let file =
        (names.contains(&viewing) && detail_title != viewing).then(|| format!("{viewing}.auto"));
    let detail_desc = if viewing == NONE {
        NO_AUTO_DETAIL.to_owned()
    } else if is_extra {
        ROBOT_ONLY_DETAIL.to_owned()
    } else {
        lib.description(&viewing).to_owned()
    };
    let (howard_pick, preview_state, list_h, reveal) = state.update(cx, |st, _| {
        if st.no_preview_key != no_preview_key {
            if no_preview_key.is_some() {
                st.howard_pick = random_pick();
            }
            st.no_preview_key = no_preview_key.clone();
        }
        (
            st.howard_pick,
            st.preview.clone(),
            st.list_h.clone(),
            st.reveal.clone(),
        )
    });

    let detail = div()
        .flex_none()
        .w_full()
        .h(u(DETAIL_H))
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap(u(4.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_end()
                .gap(u(12.))
                .child(
                    text(detail_title, 30., 600, WHITE, 36.)
                        .min_w_0()
                        .truncate(),
                )
                .when_some(file, |d, f| {
                    d.child(
                        text(f, 16., 400, ZINC_400, 28.)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                }),
        )
        .child(text(detail_desc, 18., 400, ZINC_300, 24.).line_clamp(2));

    let preview = preview::frame(if has_preview {
        preview::render(
            key,
            svc.clone(),
            preview_state,
            &viewing,
            Notes { warning, start },
            window,
            cx,
        )
        .into_any_element()
    } else if viewing == NONE {
        no_auto_box().into_any_element()
    } else {
        super::howard_tab::howard_error(howard_pick as u64).into_any_element()
    });

    let select_svc = svc.clone();
    let select_view = viewing.clone();
    let (look, icon) = if locked {
        (Look::Solid(CARD), Some("lock"))
    } else if !button.enabled {
        (Look::Solid(CARD), None)
    } else if button.retry {
        (Look::Primary, Some("refresh-cw"))
    } else if button.selected && confirmed {
        (Look::Accent, Some("check"))
    } else if button.selected {
        (Look::Waiting, None)
    } else {
        (Look::Primary, None)
    };
    let mut select = Btn::new(("auto-select", key), look)
        .text(button.text)
        .font(30.)
        .size(0., SELECT_H)
        .full_width()
        .disabled(!button.enabled)
        .on_tap(move |_, cx| {
            let v = select_view.clone();
            select_svc.update(cx, |s, cx| {
                s.select(&v, cx);
            })
        });
    if let Some(icon) = icon {
        select = select.icon(icon);
    }

    let empty = names.is_empty().then(|| {
        let svc = svc.clone();
        let retry: Option<OnTap> = (!lib_loaded).then(|| {
            Rc::new(move |_: &mut Window, cx: &mut App| svc.update(cx, |s, cx| s.reload(cx)))
                as OnTap
        });
        empty_card(
            SharedString::from(format!("auto-empty-{key}")),
            !extra.is_empty(),
            retry,
            window,
            cx,
        )
        .into_any_element()
    });
    let rows_h = list_h.get()
        - if empty.is_some() {
            EMPTY_H + ROW_GAP
        } else {
            0.0
        };
    let grid = Grid::fit(rows_h, items.len());
    let mut columns: Vec<Div> = Vec::new();
    for (i, info) in items.iter().enumerate() {
        let st = state.clone();
        let name = info.name.clone();
        let el = row(
            SharedString::from(format!("auto-row-{key}-{i}")),
            info,
            RowState {
                active: info.name == active,
                viewing: info.name == viewing,
                confirmed,
                locked,
                narrow: grid.cols > 1,
                height: grid.row_h,
            },
            move |_, cx| {
                st.update(cx, |s, cx| {
                    s.viewing = name.clone();
                    cx.notify();
                })
            },
            window,
            cx,
        );
        if i % grid.rows == 0 {
            columns.push(div().flex_1().min_w_0().flex().flex_col().gap(u(ROW_GAP)));
        }
        let column = columns.pop().unwrap_or_else(div);
        columns.push(column.child(el));
    }
    let list_id: ElementId = ("auto-list", key).into();
    let list = Scroll::new(list_id.clone(), Axis2::Vertical)
        .auto()
        .content(div().flex().flex_col().gap(u(ROW_GAP)))
        .child(
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(u(ROW_GAP))
                .children(columns),
        )
        .children(empty);
    let reveal_range =
        reveal.and_then(|n| Some(grid.span(items.iter().position(|r| r.name == n)?)));
    let reveal_state = state.clone();
    let list_probe = canvas(
        move |b, window, cx| {
            let rem = f32::from(window.rem_size()).max(0.0001);
            let h = f32::from(b.size.height) / rem;
            if (list_h.get() - h).abs() > 0.5 {
                list_h.set(h);
                window.request_animation_frame();
            } else if let Some((a, b)) = reveal_range
                && reveal_in_scroll(list_id.clone(), Axis2::Vertical, a, b, window, cx)
            {
                reveal_state.update(cx, |s, _| s.reveal = None);
                window.request_animation_frame();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full();
    let stance = stance::render(key, cx);
    let list_pane = div()
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(list_probe)
        .child(list);

    div()
        .relative()
        .size_full()
        .bg(BLACK)
        .p(u(PAD))
        .flex()
        .flex_col()
        .gap(u(GAP))
        .child(choice_panel(&choice, choice_title, locked))
        .child(detail)
        .child(preview)
        .child(select)
        .children(stance)
        .child(list_pane)
}

#[cfg(test)]
mod tests {
    use super::{Grid, ROW_GAP, ROW_MAX, ROW_MIN};

    fn used(g: Grid) -> f32 {
        g.span(g.rows - 1).1
    }

    #[test]
    fn rows_fill_one_column_while_they_stay_tappable() {
        let g = Grid::fit(810.0, 10);
        assert_eq!((g.cols, g.rows), (1, 10));
        assert!(g.row_h >= ROW_MIN && used(g) <= 810.0);
        assert_eq!(Grid::fit(810.0, 2).row_h, ROW_MAX);
    }

    #[test]
    fn two_columns_come_before_scrolling() {
        let g = Grid::fit(810.0, 21);
        assert_eq!((g.cols, g.rows), (2, 11));
        assert!(g.row_h >= ROW_MIN && used(g) <= 810.0);
        assert_eq!(g.span(11), g.span(0), "the second column starts at the top");

        let g = Grid::fit(810.0, 40);
        assert_eq!((g.cols, g.row_h), (2, ROW_MIN));
        assert!(used(g) > 810.0);
    }

    #[test]
    fn spans_step_down_the_column() {
        let g = Grid::fit(810.0, 10);
        assert_eq!(g.span(0).0, 0.0);
        assert_eq!(g.span(3).0, 3.0 * (g.row_h + ROW_GAP));
    }
}
