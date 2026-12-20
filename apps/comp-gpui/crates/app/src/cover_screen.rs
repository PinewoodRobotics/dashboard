//! Puts a window over the whole of one display and keeps it there.
//!
//! On macOS this replaces native fullscreen, which AppKit refuses for GPUI windows without a
//! title bar. Hiding the menu bar through presentation options is no substitute: it affects
//! every display and only while the app is active.
//!
//! Window calls are spawned because the OS calls GPUI back from inside them, while the caller
//! still borrows the app.

use std::time::Duration;

use gpui_kit::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Keep,
    Raise,
    Focus,
}

const SETTLE: Duration = Duration::from_millis(250);

/// Moves the window back after something else moves or resizes it.
pub fn hold<V: 'static>(view: &Entity<V>, display: DisplayId, window: &mut Window, cx: &mut App) {
    view.update(cx, |_, cx| {
        cx.observe_window_bounds(window, move |_, window, cx| {
            restore_soon(window.window_handle(), display, cx);
        })
        .detach();
    });
}

/// Waits for the OS to finish rearranging displays, and keeps a tool that insists on another
/// place from causing a busy loop.
pub fn restore_soon(handle: AnyWindowHandle, display: DisplayId, cx: &App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(SETTLE).await;
        let _ = handle.update(cx, |_, window, cx| cover(window, display, Order::Keep, cx));
    })
    .detach();
}

/// Changes only what is out of place, so a window already in place does not flicker.
pub fn cover(window: &Window, display: DisplayId, order: Order, cx: &App) {
    let Some(native) = native::Handle::of(window) else {
        return;
    };
    cx.spawn(async move |_| native.cover(display, order))
        .detach();
}

pub fn raise(window: &Window, cx: &App) {
    let Some(native) = native::Handle::of(window) else {
        return;
    };
    cx.spawn(async move |_| native.raise()).detach();
}

pub fn is_minimized(window: &Window) -> bool {
    native::Handle::of(window).is_some_and(|native| native.is_minimized())
}

#[cfg(target_os = "macos")]
mod native {
    use super::{DisplayId, Order};
    use objc2::rc::Retained;
    use objc2::{MainThreadMarker, msg_send};
    use objc2_app_kit::{
        NSMainMenuWindowLevel, NSNormalWindowLevel, NSScreen, NSView, NSWindow,
        NSWindowCollectionBehavior, NSWindowStyleMask,
    };
    use objc2_foundation::ns_string;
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
            if let Some(screen) = screen(display) {
                if window.styleMask() != NSWindowStyleMask::Borderless {
                    window.setStyleMask(NSWindowStyleMask::Borderless);
                    // AppKit drops the first responder with the old style mask.
                    window.makeFirstResponder(Some(&self.view));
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
            } else {
                // AppKit has moved the window to a display whose menu bar it must not cover.
                window.setLevel(NSNormalWindowLevel);
            }
            match order {
                Order::Keep => {}
                Order::Raise => window.orderFront(None),
                Order::Focus => window.makeKeyAndOrderFront(None),
            }
        }

        pub fn raise(&self) {
            self.window.orderFront(None);
        }

        pub fn is_minimized(&self) -> bool {
            self.window.isMiniaturized()
        }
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
    use super::{DisplayId, Order};
    use ::windows::Win32::Foundation::{HWND, RECT};
    use ::windows::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFO};
    use ::windows::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, HWND_TOP, IsIconic, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, ShowWindow,
    };
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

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
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let monitor = HMONITOR(u64::from(display) as _);
            let mut now = RECT::default();
            unsafe {
                if GetMonitorInfoW(monitor, &mut info).as_bool()
                    && GetWindowRect(self.0, &mut now).is_ok()
                    && now != info.rcMonitor
                {
                    let r = info.rcMonitor;
                    let _ = SetWindowPos(
                        self.0,
                        None,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOACTIVATE | SWP_NOZORDER,
                    );
                }
            }
            if order != Order::Keep {
                self.raise();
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
}
