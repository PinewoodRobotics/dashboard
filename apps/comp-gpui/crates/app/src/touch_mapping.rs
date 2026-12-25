//! Opens Windows' touchscreen-to-display mapping wizard (Tablet PC Settings > Setup), from a
//! Settings > Visual button or a system-wide hotkey that works whichever app has focus.

/// Clear of the Driver Station's keys (Enter, space, [ ] \ and the F-keys) and of Windows'
/// own shortcuts.
pub const HOTKEY: &str = "Ctrl+Alt+Shift+T";

pub fn available() -> bool {
    cfg!(windows)
}

pub fn open_wizard() {
    #[cfg(windows)]
    match platform::open_wizard() {
        Ok(()) => eprintln!("comp-gpui: opened the touch mapping wizard"),
        Err(e) => eprintln!("comp-gpui: cannot open the touch mapping wizard: {e}"),
    }
}

pub fn register_hotkey() {
    #[cfg(windows)]
    platform::register_hotkey();
}

#[cfg(windows)]
mod platform {
    use ::windows::Win32::UI::Input::KeyboardAndMouse::{
        MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey,
    };
    use ::windows::Win32::UI::Shell::ShellExecuteW;
    use ::windows::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, SW_SHOWNORMAL, WM_HOTKEY};
    use ::windows::core::w;

    pub fn open_wizard() -> Result<(), String> {
        // ShellExecute rather than CreateProcess: MultiDigiMon's manifest requires
        // administrator, and only ShellExecute elevates (CreateProcess fails).
        let r = unsafe {
            ShellExecuteW(None, w!("open"), w!("MultiDigiMon.exe"), w!("-touch"), None, SW_SHOWNORMAL)
        };
        if r.0 as isize > 32 { Ok(()) } else { Err(format!("ShellExecuteW returned {}", r.0 as isize)) }
    }

    pub fn register_hotkey() {
        std::thread::Builder::new()
            .name("touch-mapping-hotkey".into())
            .spawn(|| unsafe {
                let mods = MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT;
                if let Err(e) = RegisterHotKey(None, 1, mods, u32::from(b'T')) {
                    eprintln!("comp-gpui: cannot register {}: {e}", super::HOTKEY);
                    return;
                }
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    if msg.message == WM_HOTKEY {
                        super::open_wizard();
                    }
                }
            })
            .map(drop)
            .unwrap_or_else(|e| eprintln!("comp-gpui: hotkey thread: {e}"));
    }
}
