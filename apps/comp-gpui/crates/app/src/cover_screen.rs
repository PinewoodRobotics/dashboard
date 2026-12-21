//! Puts a window over the whole of one display, or makes it an ordinary window again.
//!
//! On macOS this replaces native fullscreen, which AppKit refuses for GPUI windows without a
//! title bar. Hiding the menu bar through presentation options is no substitute: it affects
//! every display and only while the app is active.
//!
//! Window calls are spawned because the OS calls GPUI back from inside them, while the caller
//! still borrows the app.

use dash_core::settings::placement::Rect;
use gpui_kit::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Keep,
    Raise,
    Focus,
}

/// Changes only what is out of place, so a window already in place does not flicker.
pub fn cover(window: &Window, display: DisplayId, order: Order, cx: &App) {
    let Some(native) = native::Handle::of(window) else {
        return;
    };
    cx.spawn(async move |_| native.cover(display, order))
        .detach();
}

/// Makes a window an ordinary one with its top left corner and content size from `at`, without
/// giving it focus.
pub fn uncover(window: &Window, at: Rect, title: &'static str, cx: &App) {
    let Some(native) = native::Handle::of(window) else {
        return;
    };
    cx.spawn(async move |_| native.uncover(at, title)).detach();
}

/// The window's frame in desktop coordinates.
pub fn frame(window: &Window) -> Option<Rect> {
    native::Handle::of(window)?.frame()
}

/// A display's whole area and the part free of the menu bar, Dock or taskbar, in desktop
/// coordinates: points on macOS, physical pixels on Windows.
pub fn display_areas(display: DisplayId) -> Option<(Rect, Rect)> {
    native::display_areas(display)
}

pub fn display_name(display: DisplayId) -> Option<String> {
    native::display_name(display)
}

pub fn raise(window: &Window, cx: &App) {
    let Some(native) = native::Handle::of(window) else {
        return;
    };
    cx.spawn(async move |_| native.raise()).detach();
}

/// In macOS' own fullscreen, which the user entered and only re-tile or the user ends.
pub fn is_native_fullscreen(window: &Window) -> bool {
    cfg!(target_os = "macos") && window.is_fullscreen()
}

pub fn is_minimized(window: &Window) -> bool {
    native::Handle::of(window).is_some_and(|native| native.is_minimized())
}

#[cfg(target_os = "macos")]
mod native {
    use super::{DisplayId, Order, Rect};
    use objc2::rc::Retained;
    use objc2::{MainThreadMarker, msg_send};
    use objc2_app_kit::{
        NSMainMenuWindowLevel, NSNormalWindowLevel, NSScreen, NSView, NSWindow,
        NSWindowCollectionBehavior, NSWindowStyleMask, NSWindowTitleVisibility,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString, ns_string};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    pub struct Handle {
        view: Retained<NSView>,
        window: Retained<NSWindow>,
    }

    impl Handle {
        pub fn of(window: &gpui_kit::Window) -> Option<Self> {
            let RawWindowHandle::AppKit(handle) =
                HasWindowHandle::window_handle(window).ok()?.as_raw()
            else {
                return None;
            };
            let view = unsafe { Retained::retain(handle.ns_view.as_ptr().cast::<NSView>()) }?;
            let window = view.window()?;
            Some(Self { view, window })
        }

        pub fn cover(&self, display: DisplayId, order: Order) {
            let window = &self.window;
            // AppKit raises if the style mask is changed during native fullscreen.
            if window.styleMask().contains(NSWindowStyleMask::FullScreen) {
                return;
            }
            if let Some(screen) = screen(display) {
                if window.styleMask() != NSWindowStyleMask::Borderless {
                    window.setStyleMask(NSWindowStyleMask::Borderless);
                    // AppKit drops the first responder with the old style mask.
                    window.makeFirstResponder(Some(&self.view));
                }
                if window.isMovable() {
                    window.setMovable(false);
                }
                // The shadow brings a light 1 px rim, drawn inside the window's edge.
                if window.hasShadow() {
                    window.setHasShadow(false);
                }
                // Without this, Mission Control and Spaces treat a window above the normal level
                // as a floating panel and hide it.
                let behavior = NSWindowCollectionBehavior::Managed
                    | NSWindowCollectionBehavior::ParticipatesInCycle
                    | NSWindowCollectionBehavior::FullScreenNone;
                if window.collectionBehavior() != behavior {
                    window.setCollectionBehavior(behavior);
                }
                // Status items sit one level above the menu bar.
                let level = NSMainMenuWindowLevel + 2;
                if window.level() != level {
                    window.setLevel(level);
                }
                if window.frame() != screen.frame() {
                    window.setFrame_display(screen.frame(), true);
                }
            }
            match order {
                Order::Keep => {}
                Order::Raise => window.orderFront(None),
                Order::Focus => window.makeKeyAndOrderFront(None),
            }
        }

        pub fn uncover(&self, at: Rect, title: &str) {
            let window = &self.window;
            if window.styleMask().contains(NSWindowStyleMask::FullScreen) {
                return;
            }
            let Some(top) = primary_height() else {
                return;
            };
            window.setLevel(NSNormalWindowLevel);
            window.setCollectionBehavior(NSWindowCollectionBehavior::Default);
            let style = NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Miniaturizable
                | NSWindowStyleMask::Resizable;
            if window.styleMask() != style {
                window.setStyleMask(style);
                window.makeFirstResponder(Some(&self.view));
            }
            window.setTitlebarAppearsTransparent(false);
            window.setTitleVisibility(NSWindowTitleVisibility::Visible);
            window.setTitle(&NSString::from_str(title));
            window.setMovable(true);
            window.setHasShadow(true);
            let content = NSRect::new(
                NSPoint::new(0.0, 0.0),
                NSSize::new(f64::from(at.w), f64::from(at.h)),
            );
            let mut frame = window.frameRectForContentRect(content);
            frame.origin = NSPoint::new(f64::from(at.x), top - f64::from(at.y) - frame.size.height);
            window.setFrame_display(frame, true);
            window.orderFront(None);
        }

        pub fn frame(&self) -> Option<Rect> {
            Some(desktop_rect(self.window.frame(), primary_height()?))
        }

        pub fn raise(&self) {
            self.window.orderFront(None);
        }

        pub fn is_minimized(&self) -> bool {
            self.window.isMiniaturized()
        }
    }

    pub fn display_areas(display: DisplayId) -> Option<(Rect, Rect)> {
        let (screen, top) = (screen(display)?, primary_height()?);
        Some((
            desktop_rect(screen.frame(), top),
            desktop_rect(screen.visibleFrame(), top),
        ))
    }

    pub fn display_name(display: DisplayId) -> Option<String> {
        Some(screen(display)?.localizedName().to_string())
    }

    fn primary_height() -> Option<f64> {
        let primary = NSScreen::screens(MainThreadMarker::new()?).firstObject()?;
        Some(primary.frame().size.height)
    }

    fn desktop_rect(r: NSRect, primary_height: f64) -> Rect {
        Rect::new(
            r.origin.x as f32,
            (primary_height - r.origin.y - r.size.height) as f32,
            r.size.width as f32,
            r.size.height as f32,
        )
    }

    fn screen(display: DisplayId) -> Option<Retained<NSScreen>> {
        NSScreen::screens(MainThreadMarker::new()?)
            .iter()
            .find(|screen| {
                screen
                    .deviceDescription()
                    .objectForKey(ns_string!("NSScreenNumber"))
                    .is_some_and(|number| {
                        let id: u32 = unsafe { msg_send![&*number, unsignedIntValue] };
                        u64::from(id) == u64::from(display)
                    })
            })
    }
}

#[cfg(windows)]
mod native {
    use super::{DisplayId, Order, Rect};
    use ::windows::Win32::Foundation::{HANDLE, HWND, RECT};
    use ::windows::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFO};
    use ::windows::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, GetClientRect, GetWindowLongPtrW, GetWindowRect, HWND_TOP, IsIconic, IsZoomed,
        RemovePropW, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_NOZORDER, SetPropW, SetWindowLongPtrW, SetWindowPos, ShowWindow, WINDOW_STYLE,
        WS_CAPTION, WS_MAXIMIZE, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU, WS_THICKFRAME,
    };
    use ::windows::core::w;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    const FRAMED: WINDOW_STYLE = WINDOW_STYLE(
        WS_CAPTION.0 | WS_SYSMENU.0 | WS_THICKFRAME.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0,
    );

    pub struct Handle(HWND);

    impl Handle {
        pub fn of(window: &gpui_kit::Window) -> Option<Self> {
            let RawWindowHandle::Win32(handle) =
                HasWindowHandle::window_handle(window).ok()?.as_raw()
            else {
                return None;
            };
            Some(Self(HWND(handle.hwnd.get() as *mut _)))
        }

        pub fn cover(&self, display: DisplayId, order: Order) {
            if self.is_minimized() {
                if order == Order::Keep {
                    return;
                }
                let _ = unsafe { ShowWindow(self.0, SW_SHOWNOACTIVATE) };
            }
            if let Some(info) = monitor_info(display) {
                self.set_framed(false);
                // A move to a display with another scale makes Windows resize the window.
                for _ in 0..2 {
                    if self.rect() != Some(info.rcMonitor) {
                        self.set_rect(info.rcMonitor);
                    }
                }
            }
            if order != Order::Keep {
                self.raise();
            }
        }

        pub fn uncover(&self, at: Rect, _title: &str) {
            if self.is_minimized() || unsafe { IsZoomed(self.0) }.as_bool() {
                let _ = unsafe { ShowWindow(self.0, SW_SHOWNOACTIVATE) };
            }
            self.set_framed(true);
            let (left, top) = (at.x as i32, at.y as i32);
            let (w, h) = (at.w as i32, at.h as i32);
            self.set_rect(RECT {
                left,
                top,
                right: left + w,
                bottom: top + h,
            });
            // The border's size depends on the display the window is now on.
            let mut client = RECT::default();
            if let Some(outer) = self.rect()
                && unsafe { GetClientRect(self.0, &mut client) }.is_ok()
            {
                let border_w = outer.right - outer.left - client.right;
                let border_h = outer.bottom - outer.top - client.bottom;
                self.set_rect(RECT {
                    left,
                    top,
                    right: left + w + border_w,
                    bottom: top + h + border_h,
                });
            }
            self.raise();
        }

        pub fn frame(&self) -> Option<Rect> {
            self.rect().map(desktop_rect)
        }

        fn rect(&self) -> Option<RECT> {
            let mut rect = RECT::default();
            unsafe { GetWindowRect(self.0, &mut rect) }.ok()?;
            Some(rect)
        }

        fn set_rect(&self, r: RECT) {
            let _ = unsafe {
                SetWindowPos(
                    self.0,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                )
            };
        }

        /// GPUI keeps treating a window it opened fullscreen as such, which leaves the frame
        /// and its title bar to Windows.
        fn set_framed(&self, framed: bool) {
            let old = WINDOW_STYLE(unsafe { GetWindowLongPtrW(self.0, GWL_STYLE) } as u32);
            let new = if framed {
                old | FRAMED
            } else {
                old & !(FRAMED | WS_MAXIMIZE)
            };
            if new == old {
                return;
            }
            let flags = SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER;
            unsafe {
                // Without this property the taskbar hides for a window that covers the display.
                let _ = if framed {
                    SetPropW(self.0, w!("NonRudeHWND"), Some(HANDLE(1 as _))).is_ok()
                } else {
                    RemovePropW(self.0, w!("NonRudeHWND")).is_ok()
                };
                SetWindowLongPtrW(self.0, GWL_STYLE, new.0 as isize);
                let _ = SetWindowPos(self.0, None, 0, 0, 0, 0, flags);
            }
        }

        pub fn raise(&self) {
            let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
            let _ = unsafe { SetWindowPos(self.0, Some(HWND_TOP), 0, 0, 0, 0, flags) };
        }

        pub fn is_minimized(&self) -> bool {
            unsafe { IsIconic(self.0) }.as_bool()
        }
    }

    pub fn display_areas(display: DisplayId) -> Option<(Rect, Rect)> {
        let info = monitor_info(display)?;
        Some((desktop_rect(info.rcMonitor), desktop_rect(info.rcWork)))
    }

    pub fn display_name(_: DisplayId) -> Option<String> {
        None
    }

    fn monitor_info(display: DisplayId) -> Option<MONITORINFO> {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let monitor = HMONITOR(u64::from(display) as _);
        unsafe { GetMonitorInfoW(monitor, &mut info) }
            .as_bool()
            .then_some(info)
    }

    fn desktop_rect(r: RECT) -> Rect {
        Rect::new(
            r.left as f32,
            r.top as f32,
            (r.right - r.left) as f32,
            (r.bottom - r.top) as f32,
        )
    }
}
