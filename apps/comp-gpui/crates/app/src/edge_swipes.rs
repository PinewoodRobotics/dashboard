//! Stops Windows' edge swipes from taking touches away from a dashboard window while it is
//! fullscreen and active.

use gpui_kit::Window;

#[cfg(not(windows))]
pub fn disable(_: &Window) {}

#[cfg(windows)]
pub fn disable(window: &Window) {
    use ::windows::Win32::Foundation::HWND;
    use ::windows::Win32::Storage::EnhancedStorage::PKEY_EdgeGesture_DisableTouchWhenFullscreen;
    use ::windows::Win32::UI::Shell::PropertiesSystem::{
        IPropertyStore, SHGetPropertyStoreForWindow,
    };
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(RawWindowHandle::Win32(handle)) =
        HasWindowHandle::window_handle(window).map(|h| h.as_raw())
    else {
        return;
    };
    let hwnd = HWND(handle.hwnd.get() as *mut _);
    let result = unsafe {
        SHGetPropertyStoreForWindow::<IPropertyStore>(hwnd).and_then(|store| {
            store.SetValue(&PKEY_EdgeGesture_DisableTouchWhenFullscreen, &true.into())
        })
    };
    if let Err(e) = result {
        eprintln!("comp-gpui: cannot turn off edge swipes: {e}");
    }
}
