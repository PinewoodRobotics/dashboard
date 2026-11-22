#[cfg(not(windows))]
fn main() {
    eprintln!("touch-oracle is Windows only");
    std::process::exit(1);
}

#[cfg(windows)]
fn main() {
    oracle::run();
}

#[cfg(windows)]
mod oracle {
    use std::fs::File;
    use std::io::{LineWriter, Write};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    use touch_inject::win;
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        BeginPaint, CreateSolidBrush, DeleteObject, Ellipse, EndPaint, FillRect, HBRUSH,
        InvalidateRect, PAINTSTRUCT, ScreenToClient, SelectObject, SetBkMode, TRANSPARENT, TextOutW,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::Pointer::{GetPointerFrameInfo, GetPointerInfo, GetPointerType, POINTER_INFO};
    use windows::Win32::UI::Input::Touch::{
        CloseGestureInfoHandle, GESTURECONFIG, GESTURECONFIG_ID, GESTUREINFO, GetGestureInfo,
        HGESTUREINFO, SetGestureConfig,
    };
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::w;

    const USAGE: &str = "usage: touch-oracle <log-path> [--seconds N] [--monitor N] [--promote | --promote-default]

A topmost window covering one monitor (default: the primary) that logs every WM_POINTER message
with its frame. --promote-default also passes WM_POINTER to DefWindowProc and logs the mouse and
WM_GESTURE messages Windows promotes it to, which is what an app that ignores WM_POINTER gets;
--promote does the same with every WM_GESTURE enabled through SetGestureConfig.";

    struct State {
        log: LineWriter<File>,
        t0: Instant,
        trail: Vec<(u32, i32, i32)>,
    }

    static STATE: Mutex<Option<State>> = Mutex::new(None);
    static PROMOTE: AtomicBool = AtomicBool::new(false);

    const COLORS: [u32; 6] = [0x3030e0, 0x30b030, 0xe06020, 0xc030c0, 0x20b0d0, 0x808080];
    const MOUSE_FROM_TOUCH_MASK: usize = 0xFFFF_FF00;
    const MOUSE_FROM_TOUCH_SIGNATURE: usize = 0xFF51_5700;

    fn log(line: String) {
        if let Some(s) = STATE.lock().unwrap().as_mut() {
            let t = s.t0.elapsed().as_secs_f64() * 1000.0;
            let _ = writeln!(s.log, "{t:9.1} {line}");
        }
    }

    fn fail(msg: &str) -> ! {
        eprintln!("touch-oracle: {msg}\n\n{USAGE}");
        std::process::exit(2);
    }

    pub fn run() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let Some(path) = args.first().filter(|a| !a.starts_with("--")) else { fail("missing log path") };
        let value = |flag: &str| -> Option<u32> {
            let p = args.iter().position(|a| a == flag)?;
            Some(args.get(p + 1).and_then(|v| v.parse().ok()).unwrap_or_else(|| fail(&format!("{flag} N"))))
        };
        let seconds = value("--seconds").unwrap_or(60);
        let monitor = value("--monitor");
        let all_gestures = args.iter().any(|a| a == "--promote");
        let promote = all_gestures || args.iter().any(|a| a == "--promote-default");
        PROMOTE.store(promote, Ordering::Relaxed);
        let log_file = File::create(path).unwrap_or_else(|e| fail(&format!("creating {path}: {e}")));
        *STATE.lock().unwrap() =
            Some(State { log: LineWriter::new(log_file), t0: Instant::now(), trail: Vec::new() });

        win::set_per_monitor_dpi_aware();
        let monitors = win::monitors();
        let target = match monitor {
            Some(i) => monitors.get(i as usize).unwrap_or_else(|| fail(&format!("no monitor {i}"))),
            None => monitors.iter().find(|m| m.primary).unwrap_or_else(|| fail("no primary monitor")),
        };
        let r = target.rect;

        unsafe {
            let hinst = GetModuleHandleW(None).unwrap();
            let class = w!("TouchOracle");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: hinst.into(),
                lpszClassName: class,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap(),
                hbrBackground: HBRUSH::default(),
                ..Default::default()
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST,
                class,
                w!("touch oracle"),
                WS_POPUP | WS_VISIBLE,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                None,
                None,
                Some(hinst.into()),
                None,
            )
            .unwrap();
            log(format!(
                "oracle up: {} {}x{} at ({},{}) promote={promote}",
                target.device,
                r.right - r.left,
                r.bottom - r.top,
                r.left,
                r.top
            ));
            if all_gestures {
                let cfg = [GESTURECONFIG { dwID: GESTURECONFIG_ID(0), dwWant: 1, dwBlock: 0 }];
                let res = SetGestureConfig(hwnd, 0, &cfg, size_of::<GESTURECONFIG>() as u32);
                log(format!("SetGestureConfig(GC_ALLGESTURES) -> {res:?}"));
            }
            let _ = SetForegroundWindow(hwnd);
            SetTimer(Some(hwnd), 1, seconds * 1000, None);
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    fn type_name(t: POINTER_INPUT_TYPE) -> &'static str {
        match t {
            PT_POINTER => "PT_POINTER",
            PT_TOUCH => "PT_TOUCH",
            PT_PEN => "PT_PEN",
            PT_MOUSE => "PT_MOUSE",
            PT_TOUCHPAD => "PT_TOUCHPAD",
            _ => "PT_?",
        }
    }

    unsafe fn on_pointer(hwnd: HWND, msg: u32, wparam: WPARAM) {
        let id = (wparam.0 & 0xffff) as u32;
        let kind = match msg {
            WM_POINTERDOWN => "DOWN  ",
            WM_POINTERUP => "UP    ",
            _ => "UPDATE",
        };
        let mut ty = POINTER_INPUT_TYPE::default();
        let mut info = POINTER_INFO::default();
        let mut count = 0u32;
        let mut frame = Vec::new();
        unsafe {
            let _ = GetPointerType(id, &mut ty);
            let _ = GetPointerInfo(id, &mut info);
            let _ = GetPointerFrameInfo(id, &mut count, None);
            frame.resize(count as usize, POINTER_INFO::default());
            let _ = GetPointerFrameInfo(id, &mut count, Some(frame.as_mut_ptr()));
        }
        let ids: Vec<String> = frame
            .iter()
            .take(count as usize)
            .map(|p| format!("{}@{},{}", p.pointerId, p.ptPixelLocation.x, p.ptPixelLocation.y))
            .collect();
        let p = info.ptPixelLocation;
        log(format!(
            "WM_POINTER{kind} id={id} type={} screen=({},{}) frame={} flags={:#x} contacts_in_frame={count} [{}]",
            type_name(ty),
            p.x,
            p.y,
            info.frameId,
            info.pointerFlags.0,
            ids.join(" ")
        ));
        let mut c = POINT { x: p.x, y: p.y };
        unsafe {
            let _ = ScreenToClient(hwnd, &mut c);
        }
        if let Some(s) = STATE.lock().unwrap().as_mut() {
            s.trail.push((id, c.x, c.y));
        }
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }

    unsafe fn on_gesture(lparam: LPARAM) {
        let h = HGESTUREINFO(lparam.0 as _);
        let mut gi = GESTUREINFO { cbSize: size_of::<GESTUREINFO>() as u32, ..Default::default() };
        if unsafe { GetGestureInfo(h, &mut gi) }.is_ok() {
            let name = match gi.dwID {
                1 => "GID_BEGIN",
                2 => "GID_END",
                3 => "GID_ZOOM",
                4 => "GID_PAN",
                5 => "GID_ROTATE",
                6 => "GID_TWOFINGERTAP",
                7 => "GID_PRESSANDTAP",
                _ => "GID_?",
            };
            log(format!(
                "WM_GESTURE {name} flags={:#x} pt=({},{}) args={}",
                gi.dwFlags, gi.ptsLocation.x, gi.ptsLocation.y, gi.ullArguments
            ));
        }
        let _ = unsafe { CloseGestureInfoHandle(h) };
    }

    unsafe fn paint(hwnd: HWND) {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let bg = CreateSolidBrush(COLORREF(0x202020));
            FillRect(hdc, &ps.rcPaint, bg);
            let _ = DeleteObject(bg.into());
            SetBkMode(hdc, TRANSPARENT);
            let text: Vec<u16> = "touch oracle".encode_utf16().collect();
            let _ = TextOutW(hdc, 20, 20, &text);
            if let Some(s) = STATE.lock().unwrap().as_ref() {
                for &(id, x, y) in &s.trail {
                    let b = CreateSolidBrush(COLORREF(COLORS[id as usize % COLORS.len()]));
                    let old = SelectObject(hdc, b.into());
                    let _ = Ellipse(hdc, x - 6, y - 6, x + 6, y + 6);
                    SelectObject(hdc, old);
                    let _ = DeleteObject(b.into());
                }
            }
            let _ = EndPaint(hwnd, &ps);
        }
    }

    fn mouse_name(msg: u32) -> &'static str {
        match msg {
            WM_LBUTTONDOWN => "WM_LBUTTONDOWN",
            WM_LBUTTONUP => "WM_LBUTTONUP",
            WM_MOUSEMOVE => "WM_MOUSEMOVE",
            WM_RBUTTONDOWN => "WM_RBUTTONDOWN",
            WM_RBUTTONUP => "WM_RBUTTONUP",
            WM_MOUSEWHEEL => "WM_MOUSEWHEEL",
            _ => "WM_MOUSEHWHEEL",
        }
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        unsafe {
            match msg {
                WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP => {
                    on_pointer(hwnd, msg, wparam);
                    if PROMOTE.load(Ordering::Relaxed) {
                        return DefWindowProcW(hwnd, msg, wparam, lparam);
                    }
                    LRESULT(0)
                }
                WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE | WM_RBUTTONDOWN | WM_RBUTTONUP
                | WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                    let extra = GetMessageExtraInfo().0 as usize;
                    let from_touch = extra & MOUSE_FROM_TOUCH_MASK == MOUSE_FROM_TOUCH_SIGNATURE;
                    let (x, y) = ((lparam.0 & 0xffff) as i16, ((lparam.0 >> 16) & 0xffff) as i16);
                    log(format!(
                        "{} client=({x},{y}) extra={extra:#x} from_touch={from_touch}",
                        mouse_name(msg)
                    ));
                    LRESULT(0)
                }
                WM_GESTURE => {
                    on_gesture(lparam);
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
                WM_ACTIVATE | WM_SIZE | WM_POINTERCAPTURECHANGED | WM_POINTERLEAVE | WM_POINTERENTER
                | WM_POINTERACTIVATE | WM_KILLFOCUS => {
                    log(format!("msg={msg:#x} wparam={:#x}", wparam.0));
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
                WM_TIMER => {
                    log("timeout".into());
                    PostQuitMessage(0);
                    LRESULT(0)
                }
                WM_PAINT => {
                    paint(hwnd);
                    LRESULT(0)
                }
                WM_DESTROY => {
                    PostQuitMessage(0);
                    LRESULT(0)
                }
                _ => DefWindowProcW(hwnd, msg, wparam, lparam),
            }
        }
    }
}
