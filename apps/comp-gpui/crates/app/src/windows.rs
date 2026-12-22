use std::cell::Cell;
use std::time::Duration;

use dash_core::settings::WindowsSettings;
use dash_core::settings::placement::{self, Arranged, Home, Plan, Rect, Screen, WindowKey};
use gpui_kit::*;

use crate::cover_screen::{self, Order};
use crate::hud::HudScreen;
use crate::input;
use crate::mock::MockData;
use crate::settings;
use crate::theme::{HUD_DESIGN, TOUCH_DESIGN};
use crate::touch::{TouchScreen, TouchStart};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenKind {
    Hud,
    Touch,
}

impl ScreenKind {
    pub fn design(self) -> Size<f32> {
        match self {
            ScreenKind::Hud => HUD_DESIGN,
            ScreenKind::Touch => TOUCH_DESIGN,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            ScreenKind::Hud => "PWRUP Comp - HUD",
            ScreenKind::Touch => "PWRUP Comp - Touchscreen",
        }
    }

    fn key(self) -> WindowKey {
        match self {
            ScreenKind::Hud => WindowKey::Hud,
            ScreenKind::Touch => WindowKey::Touch,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Placement {
    Fullscreen {
        display: DisplayId,
        bounds: Bounds<Pixels>,
        index: usize,
        reason: String,
    },
    Windowed {
        display: Option<DisplayId>,
        reason: String,
    },
}

impl Placement {
    /// "display 2 (exact size)", "windowed (single screen)".
    pub fn describe(&self) -> String {
        match self {
            Placement::Fullscreen { index, reason, .. } => {
                format!("display {} ({reason})", index + 1)
            }
            Placement::Windowed { reason, .. } => format!("windowed ({reason})"),
        }
    }
}

struct Display {
    id: DisplayId,
    name: Option<String>,
    bounds: Bounds<Pixels>,
    screen: Screen,
}

fn displays(cx: &App) -> Vec<Display> {
    cx.displays()
        .iter()
        .filter_map(|d| {
            let (id, bounds) = (d.id(), d.bounds());
            let (frame, work) = cover_screen::display_areas(id)?;
            Some(Display {
                id,
                name: cover_screen::display_name(id),
                bounds,
                screen: Screen {
                    id: d.uuid().map_or(u64::from(id).into(), |u| u.as_u128()),
                    size: (f32::from(bounds.size.width), f32::from(bounds.size.height)),
                    frame,
                    work,
                },
            })
        })
        .collect()
}

fn placement(arranged: &Arranged, displays: &[Display]) -> Placement {
    match &arranged.plan {
        Plan::Fullscreen { screen, reason } => Placement::Fullscreen {
            display: displays[*screen].id,
            bounds: displays[*screen].bounds,
            index: *screen,
            reason: reason.clone(),
        },
        Plan::Windowed { reason } => Placement::Windowed {
            display: arranged.screen.map(|i| displays[i].id),
            reason: reason.clone(),
        },
    }
}

/// Where this is false, the window stays hidden until `cover_screen` has placed it.
const COVERS_NATIVELY: bool = !cfg!(target_os = "macos");

/// Only one of the two windows is ever active, and neither may lag: they ask for
/// no `inactive_frame_interval`, which would hold the other one to 30 fps.
pub fn options(
    kind: ScreenKind,
    placement: &Placement,
    open: &[ScreenKind],
    borderless: bool,
    cx: &App,
) -> WindowOptions {
    match placement {
        Placement::Fullscreen {
            display, bounds, ..
        } => WindowOptions {
            window_bounds: Some(if COVERS_NATIVELY {
                WindowBounds::Fullscreen(*bounds)
            } else {
                WindowBounds::Windowed(*bounds)
            }),
            show: COVERS_NATIVELY,
            titlebar: None,
            display_id: Some(*display),
            is_movable: false,
            is_resizable: false,
            app_id: Some("pwrup-comp".into()),
            inactive_frame_interval: None,
            ..Default::default()
        },
        Placement::Windowed { display, .. } => {
            let bounds = windowed_bounds(kind, *display, open, cx);
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                display_id: *display,
                titlebar: (!borderless).then(|| TitlebarOptions {
                    title: Some(kind.title().into()),
                    ..Default::default()
                }),
                app_id: Some("pwrup-comp".into()),
                inactive_frame_interval: None,
                ..Default::default()
            }
        }
    }
}

fn windowed_bounds(
    kind: ScreenKind,
    display: Option<DisplayId>,
    open: &[ScreenKind],
    cx: &App,
) -> Bounds<Pixels> {
    let area = display
        .and_then(|id| cx.find_display(id))
        .map(|d| d.visible_bounds().map(f32::from))
        .unwrap_or_else(|| Bounds::new(point(0., 0.), HUD_DESIGN));
    dev_bounds(area, kind, open).map(px)
}

const DEV_SCALE: f32 = 2.0 / 3.0;
const DEV_GAP: f32 = 24.0;
const TITLE_BAR: f32 = 32.0;

/// Where a dev window opens: the HUD with the portrait touchscreen on its
/// right, or below it on a portrait display, each as large as fits the
/// display, up to two thirds of its size.
pub fn dev_bounds(area: Bounds<f32>, kind: ScreenKind, open: &[ScreenKind]) -> Bounds<f32> {
    let stacked = area.size.height > area.size.width;
    let title_bars = if stacked { 2.0 } else { 1.0 };
    let room = size(
        area.size.width - 2.0 * DEV_GAP,
        area.size.height - 2.0 * DEV_GAP - title_bars * TITLE_BAR,
    );
    let fit = |k: ScreenKind, room: Size<f32>| {
        let d = k.design();
        let scale = DEV_SCALE
            .min(room.width / d.width)
            .min(room.height / d.height);
        size((d.width * scale).floor(), (d.height * scale).floor())
    };
    let at = point(area.origin.x + DEV_GAP, area.origin.y + DEV_GAP);
    let both = open.contains(&ScreenKind::Hud) && open.contains(&ScreenKind::Touch);
    if !both {
        return Bounds::new(at, fit(kind, room));
    }
    let (hud, touch, touch_at) = if stacked {
        let hud = fit(ScreenKind::Hud, room);
        let left = size(room.width, room.height - hud.height - DEV_GAP);
        let below = point(at.x, at.y + hud.height + TITLE_BAR + DEV_GAP);
        (hud, fit(ScreenKind::Touch, left), below)
    } else {
        let touch = fit(ScreenKind::Touch, room);
        let left = size(room.width - touch.width - DEV_GAP, room.height);
        let hud = fit(ScreenKind::Hud, left);
        (hud, touch, point(at.x + hud.width + DEV_GAP, at.y))
    };
    match kind {
        ScreenKind::Hud => Bounds::new(at, hud),
        ScreenKind::Touch => Bounds::new(touch_at, touch),
    }
}

/// [`dev_bounds`] on one display, in desktop coordinates.
fn parked_at(kind: ScreenKind, display: &Display, open: &[ScreenKind]) -> Rect {
    let Screen {
        size: (logical_w, _),
        frame,
        work,
        ..
    } = display.screen;
    let k = frame.w / logical_w;
    let area = Bounds::new(point(work.x / k, work.y / k), size(work.w / k, work.h / k));
    let b = dev_bounds(area, kind, open);
    Rect::new(
        b.origin.x * k,
        b.origin.y * k,
        b.size.width * k,
        b.size.height * k,
    )
}

/// Resizes a dev window to the design size in physical pixels, so its
/// screenshots compare 1:1 with the reference images.
pub fn resize_to_design_pixels(kind: ScreenKind, window: &mut Window) {
    let sf = window.scale_factor().max(0.1);
    let d = kind.design();
    window.resize(size(px(d.width / sf), px(d.height / sf)));
}

// Windows names a window only from TitlebarOptions, so a borderless window would show up
// unnamed in the taskbar and Alt+Tab.
fn prepare_window(kind: ScreenKind, design_px: bool, window: &mut Window, cx: &App) {
    window.set_window_title(kind.title());
    crate::edge_swipes::disable(window);
    input::cancel_on_close(window, cx);
    if design_px {
        resize_to_design_pixels(kind, window);
    }
}

fn keep_placed<V: 'static>(
    placement: &Placement,
    view: &Entity<V>,
    window: &mut Window,
    cx: &mut App,
) {
    if let Placement::Fullscreen { display, .. } = placement
        && !COVERS_NATIVELY
    {
        cover_screen::cover(window, *display, Order::Focus, cx);
    }
    view.update(cx, |_, cx| {
        cx.observe_window_bounds(window, |_, window, cx| {
            let handle = window.window_handle();
            let covers = cx.try_global::<Tiler>().is_some_and(|t| {
                t.open.iter().any(|o| {
                    o.handle == handle && matches!(o.placement, Placement::Fullscreen { .. })
                })
            });
            if covers {
                follow_displays_soon(cx);
            }
        })
        .detach();
    });
}

gpui_kit::actions!(comp, [Retile]);

const RETIRE_DELAY: std::time::Duration = std::time::Duration::from_millis(300);

thread_local! {
    static RETIRED: std::cell::RefCell<Vec<WindowId>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// True for a window Re-tile replaced, so closing it does not quit the app
/// as closing a window by hand does.
pub fn closing_for_retile(id: WindowId) -> bool {
    RETIRED.with_borrow_mut(|r| {
        let found = r.contains(&id);
        r.retain(|w| *w != id);
        found
    })
}

/// The open windows and where they went, so Re-tile (Settings > Visual,
/// Ctrl/Cmd+Shift+F) can put them back. GPUI cannot move a window to another
/// display, so a window whose display changed is replaced by a new one.
pub struct Tiler {
    data: Entity<MockData>,
    force_windowed: bool,
    design_px: bool,
    hud_display: Option<String>,
    open: Vec<OpenWindow>,
    display_count: usize,
}

struct OpenWindow {
    kind: ScreenKind,
    handle: AnyWindowHandle,
    placement: Placement,
    home: Option<Home>,
}

impl Global for Tiler {}

pub struct OpenOptions {
    pub screens: Vec<ScreenKind>,
    pub force_windowed: bool,
    pub design_px: bool,
    /// `--hud-display`: a display number from 1, or part of a display's name.
    pub hud_display: Option<String>,
    pub touch: TouchStart,
}

/// Opens the start-up windows; returns the touchscreen window, if any.
pub fn open_all(
    data: &Entity<MockData>,
    opts: OpenOptions,
    cx: &mut App,
) -> Vec<(ScreenKind, AnyWindowHandle)> {
    let displays = displays(cx);
    let mut tiler = Tiler {
        data: data.clone(),
        force_windowed: opts.force_windowed,
        design_px: opts.design_px,
        hud_display: opts.hud_display,
        open: Vec::new(),
        display_count: displays.len(),
    };
    let windows: Vec<_> = opts
        .screens
        .iter()
        .map(|kind| placement::Window {
            key: kind.key(),
            home: None,
            windowed_at: None,
        })
        .collect();
    let arranged = tiler.arrange(&displays, &windows, cx);
    let mut opened = Vec::new();
    for &kind in &opts.screens {
        let Some(a) = arranged.iter().find(|a| a.key == kind.key()) else {
            continue;
        };
        let placement = placement(a, &displays);
        eprintln!("comp-gpui: {} {:?}", kind.title(), placement);
        match tiler.open_screen(kind, &placement, &opts.screens, opts.touch.clone(), cx) {
            Ok(handle) => {
                opened.push((kind, handle));
                tiler.open.push(OpenWindow {
                    kind,
                    handle,
                    placement,
                    home: a.home,
                });
            }
            Err(e) => eprintln!("comp-gpui: cannot open {}: {e:#}", kind.title()),
        }
    }
    cx.set_global(tiler);
    cx.on_action(|_: &Retile, cx| retile(TouchStart::default(), cx));
    cx.bind_keys([
        KeyBinding::new("cmd-shift-f", Retile, None),
        KeyBinding::new("ctrl-shift-f", Retile, None),
    ]);
    cx.observe_displays(|_, cx| follow_displays_soon(cx))
        .detach();
    opened
}

/// The OS is still rearranging displays and windows when it reports a change, and macOS can move
/// windows again a while later.
const SETTLE: [Duration; 2] = [Duration::from_millis(250), Duration::from_secs(2)];

/// Waiting also keeps a tool that insists on another place for a window from causing a busy loop.
fn follow_displays_soon(cx: &mut App) {
    thread_local! {
        static LATEST: Cell<u64> = const { Cell::new(0) };
    }
    let this = LATEST.get() + 1;
    LATEST.set(this);
    cx.spawn(async move |cx| {
        let mut waited = Duration::ZERO;
        for at in SETTLE {
            cx.background_executor().timer(at - waited).await;
            waited = at;
            if LATEST.get() != this {
                return;
            }
            cx.update(follow_displays);
        }
    })
    .detach();
}

/// Settings read after the windows opened may put one on another display.
pub fn settings_arrived(cx: &mut App) {
    if settings::windows(cx) != WindowsSettings::default() {
        follow_displays(cx);
    }
}

/// Moves the windows whose display came, went or changed, in place, so the touchscreen keeps
/// its open app.
fn follow_displays(cx: &mut App) {
    let displays = displays(cx);
    if displays.is_empty() || !cx.has_global::<Tiler>() {
        return;
    }
    let mut tiler = cx.remove_global::<Tiler>();
    tiler.display_count = displays.len();
    let kinds: Vec<ScreenKind> = tiler.open.iter().map(|o| o.kind).collect();
    let windows = tiler.windows(cx);
    let arranged = tiler.arrange(&displays, &windows, cx);
    for o in &mut tiler.open {
        let Some(a) = arranged.iter().find(|a| a.key == o.kind.key()) else {
            continue;
        };
        let new = placement(a, &displays);
        let was_windowed = matches!(o.placement, Placement::Windowed { .. });
        let moved = o.handle.update(cx, |_, window, cx| {
            if was_windowed && cover_screen::is_native_fullscreen(window) {
                return false;
            }
            match &new {
                Placement::Fullscreen { display, .. } => {
                    let order = if was_windowed {
                        Order::Raise
                    } else {
                        Order::Keep
                    };
                    cover_screen::cover(window, *display, order, cx);
                }
                Placement::Windowed { .. } => {
                    let sized_by_hand = tiler.design_px && was_windowed;
                    if let Some(screen) = a.screen
                        && !a.stay
                        && !sized_by_hand
                    {
                        let at = parked_at(o.kind, &displays[screen], &kinds);
                        cover_screen::uncover(window, at, o.kind.title(), cx);
                    }
                }
            }
            true
        });
        if moved.unwrap_or(false) {
            if o.placement != new {
                eprintln!("comp-gpui: displays changed, {} {new:?}", o.kind.title());
            }
            o.placement = new;
            o.home = a.home;
        }
    }
    cx.set_global(tiler);
    cx.refresh_windows();
}

/// Puts a window back without replacing it, if it can.
fn put_back(
    kind: ScreenKind,
    old: &Placement,
    new: &Placement,
    open: &[ScreenKind],
    design_px: bool,
    window: &Window,
    cx: &App,
) -> bool {
    match (old, new) {
        (
            Placement::Fullscreen { display: from, .. },
            Placement::Fullscreen { display: to, .. },
        ) if from == to => {
            cover_screen::cover(window, *to, Order::Raise, cx);
            true
        }
        (Placement::Windowed { .. }, Placement::Windowed { display, .. }) => {
            let home = windowed_bounds(kind, *display, open, cx);
            let near = |a: Pixels, b: Pixels| (a - b).abs() < px(2.);
            let (at, size) = (window.bounds().origin, window.viewport_size());
            let in_place = !window.is_fullscreen()
                && !cover_screen::is_minimized(window)
                && (design_px
                    || near(at.x, home.origin.x)
                        && near(at.y, home.origin.y)
                        && near(size.width, home.size.width)
                        && near(size.height, home.size.height)
                        && window.display(cx).map(|d| d.id()) == *display);
            if in_place {
                cover_screen::raise(window, cx);
            }
            in_place
        }
        _ => false,
    }
}

impl Tiler {
    fn windows(&self, cx: &mut App) -> Vec<placement::Window> {
        self.open
            .iter()
            .map(|o| placement::Window {
                key: o.kind.key(),
                home: o.home,
                windowed_at: matches!(o.placement, Placement::Windowed { .. })
                    .then(|| {
                        o.handle
                            .update(cx, |_, window, _| cover_screen::frame(window))
                    })
                    .and_then(|frame| frame.ok().flatten()),
            })
            .collect()
    }

    fn arrange(
        &self,
        displays: &[Display],
        windows: &[placement::Window],
        cx: &App,
    ) -> Vec<Arranged> {
        let screens: Vec<Screen> = displays.iter().map(|d| d.screen).collect();
        let mut overrides = settings::windows(cx);
        if let Some(choice) = &self.hud_display {
            let names: Vec<Option<&str>> = displays.iter().map(|d| d.name.as_deref()).collect();
            match pick_display(choice, &names) {
                Some(i) => overrides.hud_screen = i as i32,
                None => {
                    eprintln!("comp-gpui: --hud-display={choice}: no such display in {names:?}")
                }
            }
        }
        placement::arrange(&screens, windows, &overrides, self.force_windowed)
    }

    fn open_screen(
        &self,
        kind: ScreenKind,
        placement: &Placement,
        open: &[ScreenKind],
        touch: TouchStart,
        cx: &mut App,
    ) -> anyhow::Result<AnyWindowHandle> {
        let design_px = self.design_px && matches!(placement, Placement::Windowed { .. });
        let options = options(kind, placement, open, design_px, cx);
        let data = self.data.clone();
        let placement = placement.clone();
        let opened = match kind {
            ScreenKind::Hud => {
                gpui_kit::open_window(options, cx, move |window, cx| {
                    prepare_window(kind, design_px, window, cx);
                    let view = cx.new(|cx| HudScreen::new(data, cx));
                    keep_placed(&placement, &view, window, cx);
                    view
                })?
                .0
            }
            ScreenKind::Touch => {
                gpui_kit::open_window(options, cx, move |window, cx| {
                    prepare_window(kind, design_px, window, cx);
                    let view = cx.new(|cx| TouchScreen::new(data, touch, cx));
                    keep_placed(&placement, &view, window, cx);
                    view
                })?
                .0
            }
        };
        Ok(opened)
    }
}

fn pick_display(choice: &str, names: &[Option<&str>]) -> Option<usize> {
    if let Ok(n) = choice.parse::<usize>() {
        return (1..=names.len()).contains(&n).then(|| n - 1);
    }
    let choice = choice.to_lowercase();
    names
        .iter()
        .position(|name| name.is_some_and(|n| n.to_lowercase().contains(&choice)))
}

pub fn tiling_text(cx: &App) -> String {
    let Some(t) = cx.try_global::<Tiler>() else {
        return "Not tiled yet: windows stay where they opened".into();
    };
    let mut lines = vec![format!("{} display(s)", t.display_count)];
    for o in &t.open {
        let name = match o.kind {
            ScreenKind::Hud => "HUD",
            ScreenKind::Touch => "Touch",
        };
        lines.push(format!("{name}: {}", o.placement.describe()));
    }
    lines.join("\n")
}

/// Re-plans every open window, puts each back in its place, and replaces the
/// ones that cannot be moved there; a replaced touchscreen window starts at
/// `touch`. Deferred, so the window whose button asked for it is not removed
/// in the middle of its own event.
pub fn retile(touch: TouchStart, cx: &mut App) {
    cx.defer(move |cx| {
        if !cx.has_global::<Tiler>() {
            return;
        }
        let displays = displays(cx);
        if displays.is_empty() {
            return;
        }
        let mut tiler = cx.remove_global::<Tiler>();
        tiler.display_count = displays.len();
        let kinds: Vec<ScreenKind> = tiler.open.iter().map(|o| o.kind).collect();
        let windows: Vec<_> = tiler
            .windows(cx)
            .into_iter()
            .map(|w| placement::Window {
                windowed_at: None,
                ..w
            })
            .collect();
        let arranged = tiler.arrange(&displays, &windows, cx);
        let mut open = Vec::new();
        let mut retired = Vec::new();
        for o in std::mem::take(&mut tiler.open) {
            let (kind, handle) = (o.kind, o.handle);
            let Some(a) = arranged.iter().find(|a| a.key == kind.key()) else {
                open.push(o);
                continue;
            };
            let new = placement(a, &displays);
            let old = &o.placement;
            let design_px = tiler.design_px;
            let done = handle.update(cx, |_, window, cx| {
                put_back(kind, old, &new, &kinds, design_px, window, cx)
            });
            if done.unwrap_or(false) {
                open.push(OpenWindow {
                    placement: new,
                    home: a.home,
                    ..o
                });
                continue;
            }
            eprintln!("comp-gpui: re-tile {} {:?}", kind.title(), new);
            match tiler.open_screen(kind, &new, &kinds, touch.clone(), cx) {
                Ok(replacement) => {
                    RETIRED.with_borrow_mut(|r| r.push(handle.window_id()));
                    retired.push(handle);
                    open.push(OpenWindow {
                        kind,
                        handle: replacement,
                        placement: new,
                        home: a.home,
                    });
                }
                Err(e) => {
                    eprintln!("comp-gpui: cannot re-tile {}: {e:#}", kind.title());
                    open.push(o);
                }
            }
        }
        tiler.open = open;
        cx.set_global(tiler);
        cx.refresh_windows();
        if retired.is_empty() {
            return;
        }
        // Closing a window in the run-loop turn that opened its replacement
        // makes AppKit throw from its touch bar observer; close it later.
        cx.spawn(async move |cx| {
            cx.background_executor().timer(RETIRE_DELAY).await;
            for handle in retired {
                let _ = handle.update(cx, |_, window, cx| input::close_window(window, cx));
            }
        })
        .detach();
    });
}

#[cfg(test)]
mod tests {
    use super::{ScreenKind, dev_bounds, pick_display};
    use ScreenKind::{Hud, Touch};
    use gpui_kit::{Bounds, point, size};

    #[test]
    fn dev_windows_fit_a_laptop_side_by_side() {
        for (w, h) in [
            (1366.0, 728.0),
            (1440.0, 875.0),
            (1512.0, 949.0),
            (1920.0, 1040.0),
        ] {
            let area = Bounds::new(point(0.0, 33.0), size(w, h));
            let (hud, touch) = (
                dev_bounds(area, Hud, &[Hud, Touch]),
                dev_bounds(area, Touch, &[Hud, Touch]),
            );
            for b in [hud, touch] {
                assert!(
                    b.right() <= w && b.bottom() + 32.0 <= area.bottom(),
                    "{b:?} on {w}x{h}"
                );
            }
            assert!(hud.right() < touch.left());
            for (b, kind) in [(hud, Hud), (touch, Touch)] {
                let d = kind.design();
                let ratio = b.size.width / b.size.height / (d.width / d.height);
                assert!((ratio - 1.0).abs() < 0.01, "{kind:?} keeps its shape");
            }
            assert_eq!(
                dev_bounds(area, Touch, &[Touch]).left(),
                hud.left(),
                "alone it starts at the edge"
            );
        }
    }

    #[test]
    fn the_hud_display_is_picked_by_number_or_name() {
        let names = [
            Some("Built-in Retina Display"),
            Some("WSD-123"),
            None,
            Some("Sidecar Display (AirPlay)"),
        ];
        assert_eq!(pick_display("1", &names), Some(0));
        assert_eq!(pick_display("4", &names), Some(3));
        assert_eq!(pick_display("0", &names), None);
        assert_eq!(pick_display("5", &names), None);
        assert_eq!(pick_display("sidecar", &names), Some(3));
        assert_eq!(
            pick_display("Display", &names),
            Some(0),
            "the first match wins"
        );
        assert_eq!(pick_display("ipad", &names), None);
    }

    #[test]
    fn both_windows_stack_on_a_portrait_display() {
        let area = Bounds::new(point(0.0, 33.0), size(720.0, 1887.0));
        let hud = dev_bounds(area, Hud, &[Hud, Touch]);
        let touch = dev_bounds(area, Touch, &[Hud, Touch]);
        assert!(hud.size.width > 600.0 && hud.bottom() + 32.0 <= touch.top());
        assert!(touch.right() <= area.right() && touch.bottom() + 32.0 <= area.bottom());
    }
}
