use dash_core::settings::WindowsSettings;
use dash_core::settings::placement::{self, Plan, WindowKey};
use gpui_kit::*;

use crate::cover_screen::{self, Order};
use crate::hud::HudScreen;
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
            Placement::Windowed { reason } => format!("windowed ({reason})"),
        }
    }
}

pub struct DisplayInfo {
    pub id: DisplayId,
    pub bounds: Bounds<Pixels>,
}

pub fn plan(
    displays: &[DisplayInfo],
    windows: &[ScreenKind],
    overrides: &WindowsSettings,
) -> Vec<(ScreenKind, Placement)> {
    let sizes: Vec<(f32, f32)> = displays
        .iter()
        .map(|d| {
            (
                f32::from(d.bounds.size.width),
                f32::from(d.bounds.size.height),
            )
        })
        .collect();
    let keys: Vec<WindowKey> = windows.iter().map(|k| k.key()).collect();
    let planned = placement::plan(&sizes, &keys, overrides);
    windows
        .iter()
        .filter_map(|&kind| {
            let (_, p) = planned.iter().find(|(k, _)| *k == kind.key())?;
            Some((
                kind,
                match p {
                    Plan::Fullscreen { screen, reason } => Placement::Fullscreen {
                        display: displays[*screen].id,
                        bounds: displays[*screen].bounds,
                        index: *screen,
                        reason: reason.clone(),
                    },
                    Plan::Windowed { reason } => Placement::Windowed {
                        reason: reason.clone(),
                    },
                },
            ))
        })
        .collect()
}

pub fn displays(cx: &App) -> Vec<DisplayInfo> {
    cx.displays()
        .iter()
        .map(|d| DisplayInfo {
            id: d.id(),
            bounds: d.bounds(),
        })
        .collect()
}

/// Where this is false, the window stays hidden until `cover_screen` has placed it.
const COVERS_NATIVELY: bool = !cfg!(target_os = "macos");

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
            ..Default::default()
        },
        Placement::Windowed { .. } => {
            let bounds = windowed_bounds(kind, open, cx);
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: (!borderless).then(|| TitlebarOptions {
                    title: Some(kind.title().into()),
                    ..Default::default()
                }),
                app_id: Some("pwrup-comp".into()),
                ..Default::default()
            }
        }
    }
}

fn windowed_bounds(kind: ScreenKind, open: &[ScreenKind], cx: &App) -> Bounds<Pixels> {
    let area = cx
        .primary_display()
        .map(|d| d.visible_bounds().map(f32::from))
        .unwrap_or_else(|| Bounds::new(point(0., 0.), HUD_DESIGN));
    dev_bounds(area, kind, open).map(px)
}

const DEV_SCALE: f32 = 2.0 / 3.0;
const DEV_GAP: f32 = 24.0;
const TITLE_BAR: f32 = 32.0;

/// Where a dev window opens: the HUD with the portrait touchscreen on its
/// right, each as large as fits the display, up to two thirds of its size.
pub fn dev_bounds(area: Bounds<f32>, kind: ScreenKind, open: &[ScreenKind]) -> Bounds<f32> {
    let room = size(
        area.size.width - 2.0 * DEV_GAP,
        area.size.height - 2.0 * DEV_GAP - TITLE_BAR,
    );
    let fit = |k: ScreenKind, width: f32| {
        let d = k.design();
        let scale = DEV_SCALE.min(width / d.width).min(room.height / d.height);
        size((d.width * scale).floor(), (d.height * scale).floor())
    };
    let touch = fit(ScreenKind::Touch, room.width);
    let hud = if open.contains(&ScreenKind::Touch) {
        fit(ScreenKind::Hud, room.width - touch.width - DEV_GAP)
    } else {
        fit(ScreenKind::Hud, room.width)
    };
    let at = point(area.origin.x + DEV_GAP, area.origin.y + DEV_GAP);
    match kind {
        ScreenKind::Hud => Bounds::new(at, hud),
        ScreenKind::Touch if open.contains(&ScreenKind::Hud) => {
            Bounds::new(point(at.x + hud.width + DEV_GAP, at.y), touch)
        }
        ScreenKind::Touch => Bounds::new(at, touch),
    }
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
fn prepare_window(kind: ScreenKind, design_px: bool, window: &mut Window) {
    window.set_window_title(kind.title());
    crate::edge_swipes::disable(window);
    if design_px {
        resize_to_design_pixels(kind, window);
    }
}

fn cover_if_fullscreen<V: 'static>(
    placement: &Placement,
    view: &Entity<V>,
    window: &mut Window,
    cx: &mut App,
) {
    if let Placement::Fullscreen { display, .. } = placement {
        if !COVERS_NATIVELY {
            cover_screen::cover(window, *display, Order::Focus, cx);
        }
        cover_screen::hold(view, *display, window, cx);
    }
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

/// The open windows and where they went, so Re-tile (the Visual tab,
/// Ctrl/Cmd+Shift+F) can put them back. GPUI cannot move a window to another
/// display, so a window whose display changed is replaced by a new one.
pub struct Tiler {
    data: Entity<MockData>,
    force_windowed: bool,
    design_px: bool,
    open: Vec<(ScreenKind, AnyWindowHandle, Placement)>,
    display_count: usize,
}

impl Global for Tiler {}

pub struct OpenOptions {
    pub screens: Vec<ScreenKind>,
    pub force_windowed: bool,
    pub design_px: bool,
    pub touch: TouchStart,
}

/// Opens the start-up windows; returns the touchscreen window, if any.
pub fn open_all(
    data: &Entity<MockData>,
    opts: OpenOptions,
    cx: &mut App,
) -> Vec<(ScreenKind, AnyWindowHandle)> {
    let displays = displays(cx);
    let planned = plan(&displays, &opts.screens, &settings::windows(cx));
    let mut tiler = Tiler {
        data: data.clone(),
        force_windowed: opts.force_windowed,
        design_px: opts.design_px,
        open: Vec::new(),
        display_count: displays.len(),
    };
    let mut opened = Vec::new();
    for (kind, placement) in planned {
        let placement = tiler.adjust(placement);
        eprintln!("comp-gpui: {} {:?}", kind.title(), placement);
        match tiler.open_screen(kind, &placement, &opts.screens, opts.touch.clone(), cx) {
            Ok(handle) => {
                opened.push((kind, handle));
                tiler.open.push((kind, handle, placement));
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
    cx.observe_displays(|_, cx| {
        for (_, handle, placement) in &cx.global::<Tiler>().open {
            if let Placement::Fullscreen { display, .. } = placement {
                cover_screen::restore_soon(*handle, *display, cx);
            }
        }
    })
    .detach();
    opened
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
        (Placement::Windowed { .. }, Placement::Windowed { .. }) => {
            let home = windowed_bounds(kind, open, cx);
            let near = |a: Pixels, b: Pixels| (a - b).abs() < px(2.);
            let (at, size) = (window.bounds().origin, window.viewport_size());
            let in_place = !window.is_fullscreen()
                && !cover_screen::is_minimized(window)
                && (design_px
                    || near(at.x, home.origin.x)
                        && near(at.y, home.origin.y)
                        && near(size.width, home.size.width)
                        && near(size.height, home.size.height)
                        && window.display(cx).map(|d| d.id())
                            == cx.primary_display().map(|d| d.id()));
            if in_place {
                cover_screen::raise(window, cx);
            }
            in_place
        }
        _ => false,
    }
}

impl Tiler {
    fn adjust(&self, p: Placement) -> Placement {
        if self.force_windowed {
            Placement::Windowed {
                reason: "--windowed".into(),
            }
        } else {
            p
        }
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
                    prepare_window(kind, design_px, window);
                    let view = cx.new(|cx| HudScreen::new(data, cx));
                    cover_if_fullscreen(&placement, &view, window, cx);
                    view
                })?
                .0
            }
            ScreenKind::Touch => {
                gpui_kit::open_window(options, cx, move |window, cx| {
                    prepare_window(kind, design_px, window);
                    let view = cx.new(|cx| TouchScreen::new(data, touch, cx));
                    cover_if_fullscreen(&placement, &view, window, cx);
                    view
                })?
                .0
            }
        };
        Ok(opened)
    }
}

pub fn tiling_text(cx: &App) -> String {
    let Some(t) = cx.try_global::<Tiler>() else {
        return "Not tiled yet: windows stay where they opened".into();
    };
    let mut lines = vec![format!("{} display(s)", t.display_count)];
    for (kind, _, p) in &t.open {
        let name = match kind {
            ScreenKind::Hud => "HUD",
            ScreenKind::Touch => "Touch",
        };
        lines.push(format!("{name}: {}", p.describe()));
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
        let overrides = settings::windows(cx);
        let mut tiler = cx.remove_global::<Tiler>();
        tiler.display_count = displays.len();
        let kinds: Vec<ScreenKind> = tiler.open.iter().map(|(k, _, _)| *k).collect();
        let planned = plan(&displays, &kinds, &overrides);
        let mut open = Vec::new();
        let mut retired = Vec::new();
        for (kind, handle, old) in std::mem::take(&mut tiler.open) {
            let new = planned
                .iter()
                .find(|(k, _)| *k == kind)
                .map(|(_, p)| tiler.adjust(p.clone()))
                .unwrap_or_else(|| old.clone());
            let design_px = tiler.design_px;
            let done = handle.update(cx, |_, window, cx| {
                put_back(kind, &old, &new, &kinds, design_px, window, cx)
            });
            if done.unwrap_or(false) {
                open.push((kind, handle, new));
                continue;
            }
            eprintln!("comp-gpui: re-tile {} {:?}", kind.title(), new);
            match tiler.open_screen(kind, &new, &kinds, touch.clone(), cx) {
                Ok(replacement) => {
                    RETIRED.with_borrow_mut(|r| r.push(handle.window_id()));
                    retired.push(handle);
                    open.push((kind, replacement, new));
                }
                Err(e) => {
                    eprintln!("comp-gpui: cannot re-tile {}: {e:#}", kind.title());
                    open.push((kind, handle, old));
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
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
        })
        .detach();
    });
}

#[cfg(test)]
mod tests {
    use super::{ScreenKind, dev_bounds};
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
}
