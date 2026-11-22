//! Keeps keyboard focus on the FRC Driver Station, where Enter disables the robot and space
//! e-stops it: on Windows, touching or clicking a dashboard window never activates it. A
//! window that cannot activate gets no keyboard input, so while one of its text fields has
//! focus it may activate, takes the foreground, and hands it back to the previous window
//! when the field loses focus. `PWRUP_ALLOW_ACTIVATE=1` turns this off.

use std::cell::RefCell;
use std::collections::HashMap;

use gpui_kit::*;

pub fn enabled() -> bool {
    cfg!(windows) && std::env::var_os("PWRUP_ALLOW_ACTIVATE").is_none()
}

pub fn install(window: &mut Window) {
    if enabled() {
        platform::install(window);
    }
}

/// Called from each dashboard window's root render, which reruns on every focus and
/// activation change.
pub fn sync(window: &mut Window, cx: &mut App) {
    if !enabled() {
        return;
    }
    let wants_keys = window.focused(cx).is_some();
    let active = window.is_window_active();
    let id = window.window_handle().window_id();
    let action = GUARDS.with_borrow_mut(|g| g.entry(id).or_default().update(wants_keys, active));
    match action {
        Action::Nothing => {}
        Action::AllowActivation => platform::allow_activation(window),
        Action::Restore => platform::restore(window),
        Action::Blur => window.defer(cx, |window, cx| window.blur(cx)),
    }
}

thread_local! {
    static GUARDS: RefCell<HashMap<WindowId, Guard>> = RefCell::default();
}

#[derive(Default)]
struct Guard {
    editing: bool,
    seen_active: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Nothing,
    AllowActivation,
    Restore,
    Blur,
}

impl Guard {
    /// The window may be inactive for a moment after `AllowActivation` (the foreground switch
    /// is asynchronous), so only losing activation after having had it ends the edit.
    fn update(&mut self, wants_keys: bool, active: bool) -> Action {
        match (self.editing, wants_keys) {
            (false, false) => Action::Nothing,
            (false, true) => {
                self.editing = true;
                self.seen_active = active;
                Action::AllowActivation
            }
            (true, false) => {
                self.editing = false;
                Action::Restore
            }
            (true, true) if active => {
                self.seen_active = true;
                Action::Nothing
            }
            (true, true) if self.seen_active => Action::Blur,
            (true, true) => Action::Nothing,
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use gpui_kit::Window;

    pub fn install(_: &Window) {}
    pub fn allow_activation(_: &Window) {}
    pub fn restore(_: &Window) {}
}

#[cfg(windows)]
mod platform {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use ::windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use ::windows::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, DefWindowProcW, GWL_EXSTYLE, GWLP_WNDPROC, GetForegroundWindow,
        GetWindowLongPtrW, IsWindow, MA_NOACTIVATE, PA_NOACTIVATE, SetForegroundWindow,
        SetWindowLongPtrW, WM_MOUSEACTIVATE, WM_NCDESTROY, WM_POINTERACTIVATE, WNDPROC,
        WS_EX_NOACTIVATE,
    };
    use gpui_kit::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    thread_local! {
        static ORIGINAL_PROC: RefCell<HashMap<isize, isize>> = RefCell::default();
        /// Windows allowed to activate, with the foreground window to hand back afterwards.
        static UNLOCKED: RefCell<HashMap<isize, isize>> = RefCell::default();
    }

    fn hwnd(window: &Window) -> Option<HWND> {
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut _)),
            _ => None,
        }
    }

    fn set_no_activate(hwnd: HWND, on: bool) {
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let flag = WS_EX_NOACTIVATE.0 as isize;
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, if on { ex | flag } else { ex & !flag });
        }
    }

    pub fn install(window: &Window) {
        let Some(hwnd) = hwnd(window) else { return };
        let key = hwnd.0 as isize;
        if ORIGINAL_PROC.with_borrow(|o| o.contains_key(&key)) {
            return;
        }
        set_no_activate(hwnd, true);
        let original = unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, subclass_proc as *const () as isize) };
        ORIGINAL_PROC.with_borrow_mut(|o| o.insert(key, original));
    }

    pub fn allow_activation(window: &Window) {
        let Some(hwnd) = hwnd(window) else { return };
        let previous = unsafe { GetForegroundWindow() };
        UNLOCKED.with_borrow_mut(|u| u.insert(hwnd.0 as isize, previous.0 as isize));
        set_no_activate(hwnd, false);
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
    }

    pub fn restore(window: &Window) {
        let Some(hwnd) = hwnd(window) else { return };
        let previous = UNLOCKED.with_borrow_mut(|u| u.remove(&(hwnd.0 as isize)));
        set_no_activate(hwnd, true);
        let Some(previous) = previous.map(|p| HWND(p as *mut _)) else { return };
        unsafe {
            if GetForegroundWindow() == hwnd && previous != hwnd && IsWindow(Some(previous)).as_bool() {
                let _ = SetForegroundWindow(previous);
            }
        }
    }

    // GPUI answers WM_MOUSEACTIVATE with MA_ACTIVATE itself, which overrides WS_EX_NOACTIVATE.
    unsafe extern "system" fn subclass_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        let key = hwnd.0 as isize;
        if !UNLOCKED.with_borrow(|u| u.contains_key(&key)) {
            match msg {
                WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
                WM_POINTERACTIVATE => return LRESULT(PA_NOACTIVATE as isize),
                _ => {}
            }
        }
        let original = ORIGINAL_PROC.with_borrow(|o| o.get(&key).copied());
        let result = unsafe {
            match original {
                Some(p) => CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(p), hwnd, msg, wparam, lparam),
                None => DefWindowProcW(hwnd, msg, wparam, lparam),
            }
        };
        if msg == WM_NCDESTROY {
            ORIGINAL_PROC.with_borrow_mut(|o| o.remove(&key));
            UNLOCKED.with_borrow_mut(|u| u.remove(&key));
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, Guard};

    #[test]
    fn focusing_a_field_allows_activation_once() {
        let mut g = Guard::default();
        assert_eq!(g.update(false, false), Action::Nothing);
        assert_eq!(g.update(true, false), Action::AllowActivation);
        assert_eq!(g.update(true, false), Action::Nothing);
        assert_eq!(g.update(true, true), Action::Nothing);
    }

    #[test]
    fn losing_field_focus_restores() {
        let mut g = Guard::default();
        g.update(true, false);
        g.update(true, true);
        assert_eq!(g.update(false, true), Action::Restore);
        assert_eq!(g.update(false, false), Action::Nothing);
    }

    #[test]
    fn deactivation_after_activation_blurs_the_field() {
        let mut g = Guard::default();
        g.update(true, false);
        assert_eq!(g.update(true, false), Action::Nothing);
        g.update(true, true);
        assert_eq!(g.update(true, false), Action::Blur);
        assert_eq!(g.update(false, false), Action::Restore);
    }

    #[test]
    fn a_new_edit_waits_for_activation_again() {
        let mut g = Guard::default();
        g.update(true, true);
        g.update(false, true);
        assert_eq!(g.update(true, false), Action::AllowActivation);
        assert_eq!(g.update(true, false), Action::Nothing);
    }
}
