use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::{SettingsPage, TouchScreen, connection_tab, updates_tab, visual_tab};
use crate::theme::{
    ACCENT, BLACK, CARD, ERROR, HAIRLINE, MONO, PANEL, SELECTED_FILL, TOUCH_DESIGN, WHITE,
    ZINC_100, ZINC_500, touch_weight, u,
};
use crate::widgets::{Axis2, PILL_SPACE, Scroll, label, on_tap, press_state, tappable, tracked};

const TAB_H: f32 = 80.0;
const TAB_BORDER: f32 = 4.0;
const TAB_INSET: f32 = 32.0;
const TAB_STRIP_W: f32 = TOUCH_DESIGN.width - 2.0 * TAB_INSET;
const TAB_STRIDE: f32 = (TAB_STRIP_W - TAB_BORDER) / SettingsPage::ALL.len() as f32;

/// CSS `word-break: break-all`: any character may end a line.
fn break_all(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 4);
    for (i, c) in s.chars().enumerate() {
        if i > 0 {
            out.push('\u{200B}');
        }
        out.push(c);
    }
    out
}

/// NetworkTablesPreview.tsx.
pub(super) fn info_box(caption: &str, rows: Vec<(&'static str, String)>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(u(8.))
        .child(tracked(caption, 12., 600, 0.2, 16., WHITE))
        .child(
            div()
                .flex()
                .flex_col()
                .border(u(2.))
                .border_color(HAIRLINE)
                .children(rows.into_iter().enumerate().map(|(i, (k, v))| {
                    div()
                        .flex()
                        .flex_col()
                        .gap(u(4.))
                        .px(u(20.))
                        .py(u(16.))
                        .when(i > 0, |d| d.border_t(u(2.)).border_color(HAIRLINE))
                        .child(
                            div()
                                .text_size(u(12.))
                                .line_height(u(16.))
                                .text_color(ZINC_500)
                                .child(k),
                        )
                        .child(
                            div()
                                .font_family(MONO)
                                .text_size(u(16.))
                                .line_height(u(24.))
                                .text_color(ZINC_100)
                                .child(break_all(&v)),
                        )
                })),
        )
}

/// What a page leaves free at the bottom, for the Disconnected pill.
fn page_inset(connected: bool) -> f32 {
    if connected { 0.0 } else { PILL_SPACE }
}

/// A settings app: its header over full-width sections in one scroller.
pub(super) fn page(
    id: impl Into<ElementId>,
    connected: bool,
    header: Div,
    sections: Vec<(&'static str, Vec<AnyElement>)>,
) -> Div {
    let sections = sections
        .into_iter()
        .enumerate()
        .map(|(i, (title, children))| {
            div()
                .flex()
                .flex_col()
                .gap(u(28.))
                .p(u(32.))
                .when(i > 0, |d| d.border_t(u(2.)).border_color(HAIRLINE))
                .child(label(title, 24., 600, WHITE))
                .children(children)
        });
    div()
        .size_full()
        .flex()
        .flex_col()
        .pb(u(page_inset(connected)))
        .bg(BLACK)
        .child(header)
        .child(
            div().flex_1().min_h_0().child(
                Scroll::new(id, Axis2::Vertical)
                    .content(div().flex().flex_col())
                    .children(sections),
            ),
        )
}

/// SettingsHeader.tsx.
pub fn header(title: &str, status: Option<(bool, SharedString)>, buttons: Vec<AnyElement>) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .gap(u(24.))
        .px(u(32.))
        .py(u(20.))
        .border_b(u(2.))
        .border_color(HAIRLINE)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(u(10.))
                .child(
                    div()
                        .font_weight(touch_weight(600))
                        .text_size(u(28.))
                        .line_height(u(28.))
                        .text_color(WHITE)
                        .whitespace_nowrap()
                        .child(title.to_owned()),
                )
                .when_some(status, |d, (ok, text)| {
                    let color = if ok { ACCENT } else { ERROR };
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(8.))
                            .child(div().flex_none().size(u(10.)).rounded_full().bg(color))
                            .child(label(text, 14., 600, color).line_height(u(20.))),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(u(12.))
                .h(u(48.))
                .children(buttons),
        )
}

fn tab_cell(i: usize) -> Div {
    div()
        .absolute()
        .top_0()
        .left(u(i as f32 * TAB_STRIDE))
        .w(u(TAB_STRIDE + TAB_BORDER))
        .h(u(TAB_H))
        .flex()
        .items_center()
        .justify_center()
        .border(u(TAB_BORDER))
}

/// The selector's look across the width of the screen: neighbours share a
/// border and the open tab is drawn last, so its green border is whole.
fn tab_bar(
    key: u64,
    current: SettingsPage,
    window: &mut Window,
    cx: &mut Context<TouchScreen>,
) -> Div {
    let entity = cx.entity();
    let mut strip = div().relative().w(u(TAB_STRIP_W)).h(u(TAB_H));
    for (i, page) in SettingsPage::ALL.into_iter().enumerate() {
        let id = ElementId::from((
            SharedString::from(format!("settings-tab-{i}")),
            key as usize,
        ));
        let state = press_state(id.clone(), window, cx);
        let bg = if state.read(cx).pressed { CARD } else { PANEL };
        let entity = entity.clone();
        let cell = tab_cell(i).id(id).bg(bg).border_color(WHITE).child(label(
            page.label(),
            24.,
            600,
            WHITE,
        ));
        strip = strip.child(tappable(
            cell,
            state,
            false,
            on_tap(move |_, cx| {
                entity.update(cx, |ts, cx| ts.update_state(cx, |s| s.settings_page = page))
            }),
        ));
    }
    let open = SettingsPage::ALL
        .iter()
        .position(|p| *p == current)
        .unwrap_or(0);
    strip = strip.child(
        tab_cell(open)
            .bg(SELECTED_FILL)
            .border_color(ACCENT)
            .child(label(current.label(), 24., 600, ACCENT)),
    );
    div()
        .flex_none()
        .px(u(TAB_INSET))
        .pt(u(24.))
        .pb(u(24.))
        .border_b(u(2.))
        .border_color(HAIRLINE)
        .child(strip)
}

/// One app for Connection, Visual and Updates. Keyed state lives only while it
/// is used every frame, so both drafts are taken here whichever tab shows, or
/// switching tabs would drop an edit.
pub fn render(
    ts: &TouchScreen,
    key: u64,
    window: &mut Window,
    cx: &mut Context<TouchScreen>,
) -> impl IntoElement {
    let form = connection_tab::form_state(ts, key, window, cx);
    let draft = visual_tab::draft_state(ts, key, window, cx);
    let current = ts.state.settings_page;
    let content = match current {
        SettingsPage::Connection => connection_tab::render(ts, key, form, cx),
        SettingsPage::Visual => visual_tab::render(ts, key, draft, window, cx),
        SettingsPage::Updates => updates_tab::render(ts, key, cx),
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(BLACK)
        .child(tab_bar(key, current, window, cx))
        .child(div().flex_1().min_h_0().child(content))
}

#[cfg(test)]
mod tests {
    use super::{PILL_SPACE, page_inset};

    #[test]
    fn pages_end_above_the_disconnected_pill() {
        assert_eq!(page_inset(false), PILL_SPACE);
        assert_eq!(page_inset(true), 0.0);
    }
}
