use gpui_kit::*;

use dash_core::dnd::{Zone, slot_center};

use super::{LayoutState, TabId, TouchScreen, dnd};
use crate::theme::{
    ACCENT, BORDER, DOCK_H, DOCK_TOP, ICON, ORANGE, TOUCH_DESIGN, TRAY_BG, WHITE, ZINC_400, u,
};
use crate::widgets::{label, on_tap, press_state, tappable};

const W: f32 = TOUCH_DESIGN.width;
pub const DOCK_PITCH: f32 = 88.0;
pub const DOCK_MIDDLE: f32 = W * 0.5;
const END_W: f32 = 104.0;

const TRAY_COLS: usize = 4;
const TRAY_CELL: Size<f32> = Size {
    width: W / TRAY_COLS as f32,
    height: 132.0,
};
const TRAY_HEAD: f32 = 68.0;
const TRAY_FOOT: f32 = 16.0;
const TRAY_ICON_TOP: f32 = 12.0;
const TRAY_LABEL_TOP: f32 = TRAY_ICON_TOP + ICON + 10.0;

const HINT: &str = "Hold an app, then drag it to or from the dock";
const DOCK_FULL: &str = "Dock is full, remove an app first";

/// The logo and the apps button: an icon centered in a `END_W` square.
fn end_button(
    id: &'static str,
    left: f32,
    icon: &'static str,
    icon_size: Size<f32>,
    color: Rgba,
    window: &mut Window,
    cx: &mut Context<TouchScreen>,
    f: impl Fn(&mut LayoutState) + Copy + 'static,
) -> Stateful<Div> {
    let state = press_state(id, window, cx);
    let opacity = if state.read(cx).pressed { 0.6 } else { 1.0 };
    let entity = cx.entity();
    let el = div()
        .id(id)
        .absolute()
        .top_0()
        .left(u(left))
        .w(u(END_W))
        .h(u(DOCK_H))
        .flex()
        .items_center()
        .justify_center()
        .opacity(opacity)
        .child(
            svg()
                .path(icon)
                .flex_none()
                .w(u(icon_size.width))
                .h(u(icon_size.height))
                .text_color(color),
        );
    tappable(
        el,
        state,
        false,
        on_tap(move |_, cx| entity.update(cx, |this, cx| this.update_state(cx, f))),
    )
}

/// Always on screen, with nothing behind its icons but the home screen or
/// the open app's black.
pub fn dock(
    ts: &TouchScreen,
    window: &mut Window,
    cx: &mut Context<TouchScreen>,
) -> impl IntoElement {
    let n = ts.state.pinned.len();
    let icons: Vec<_> = ts
        .state
        .pinned
        .iter()
        .enumerate()
        .map(|(i, tab)| {
            let hit = Bounds::new(
                point(
                    slot_center(i, n, DOCK_MIDDLE, DOCK_PITCH) - DOCK_PITCH * 0.5,
                    0.0,
                ),
                size(DOCK_PITCH, DOCK_H),
            );
            dnd::app_icon(ts, Zone::Dock, *tab, hit, (DOCK_H - ICON) * 0.5, cx)
        })
        .collect();
    let apps_color = if ts.tray_visible() { ACCENT } else { WHITE };
    div()
        .id("dock")
        .absolute()
        .left_0()
        .top(u(DOCK_TOP))
        .w(u(W))
        .h(u(DOCK_H))
        .occlude()
        .child(end_button(
            "dock-home",
            0.0,
            "dock/logo.svg",
            size(48.0, 64.0),
            WHITE,
            window,
            cx,
            LayoutState::go_home,
        ))
        .children(icons)
        .child(end_button(
            "dock-apps",
            W - END_W,
            "dock/apps.svg",
            size(48.0, 48.0),
            apps_color,
            window,
            cx,
            LayoutState::toggle_tray,
        ))
}

pub fn tray_height(apps: usize) -> f32 {
    TRAY_HEAD + apps.div_ceil(TRAY_COLS) as f32 * TRAY_CELL.height + TRAY_FOOT
}

fn tray_cell(i: usize) -> Bounds<f32> {
    Bounds::new(
        point(
            (i % TRAY_COLS) as f32 * TRAY_CELL.width,
            TRAY_HEAD + (i / TRAY_COLS) as f32 * TRAY_CELL.height,
        ),
        TRAY_CELL,
    )
}

/// The window position of an app's icon center in the dock or the tray.
pub fn icon_center(zone: Zone, i: usize, n: usize, tray_top: f32) -> Point<f32> {
    match zone {
        Zone::Dock => point(
            slot_center(i, n, DOCK_MIDDLE, DOCK_PITCH),
            DOCK_TOP + DOCK_H * 0.5,
        ),
        Zone::Tray => {
            let cell = tray_cell(i);
            point(
                cell.origin.x + cell.size.width * 0.5,
                tray_top + cell.origin.y + TRAY_ICON_TOP + ICON * 0.5,
            )
        }
    }
}

/// The app tray slides up from behind the dock: every app with its name, to
/// open or to drag onto the dock.
pub fn tray(ts: &TouchScreen, cx: &mut Context<TouchScreen>) -> impl IntoElement {
    let height = tray_height(ts.state.tray.len());
    let top = ts.tray_top();
    let (text, color) = if ts.dock_full_notice {
        (DOCK_FULL, ORANGE)
    } else {
        (HINT, ZINC_400)
    };
    let cells: Vec<_> = ts
        .state
        .tray
        .iter()
        .enumerate()
        .map(|(i, tab)| dnd::app_icon(ts, Zone::Tray, *tab, tray_cell(i), TRAY_ICON_TOP, cx))
        .collect();
    div()
        .absolute()
        .top_0()
        .left_0()
        .w(u(W))
        .h(u(DOCK_TOP))
        .overflow_hidden()
        .child(
            div()
                .id("tray")
                .absolute()
                .left_0()
                .top(u(top))
                .w(u(W))
                .h(u(height))
                .occlude()
                .bg(TRAY_BG)
                .border_t(u(BORDER))
                .border_color(ACCENT)
                .child(
                    div()
                        .absolute()
                        .top(u(-BORDER))
                        .left_0()
                        .w(u(W))
                        .h(u(TRAY_HEAD))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(label(text, 20., 400, color)),
                )
                .child(
                    div()
                        .absolute()
                        .top(u(-BORDER))
                        .left_0()
                        .size_full()
                        .children(cells),
                ),
        )
}

pub fn tray_label(tab: TabId) -> Div {
    div()
        .absolute()
        .top(u(TRAY_LABEL_TOP))
        .left_0()
        .w_full()
        .px(u(16.))
        .text_center()
        .text_size(u(18.))
        .line_height(u(22.))
        .child(tab.info().label)
}

#[cfg(test)]
mod tests {
    use super::{DOCK_PITCH, END_W, icon_center};
    use crate::theme::DOCK_TOP;
    use dash_core::dnd::Zone;

    #[test]
    fn the_dock_matches_the_mockups() {
        let x = |i, n| icon_center(Zone::Dock, i, n, 0.0).x;
        assert_eq!([x(0, 2), x(1, 2)], [316.0, 404.0]);
        assert_eq!([x(0, 5), x(4, 5)], [184.0, 536.0]);
        assert_eq!(icon_center(Zone::Dock, 0, 2, 0.0).y, 1868.0);
        assert_eq!(DOCK_TOP, 1816.0);
        assert!(
            x(0, 5) - DOCK_PITCH * 0.5 >= END_W,
            "five apps clear the logo"
        );
    }
}
