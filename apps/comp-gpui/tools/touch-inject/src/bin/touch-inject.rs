#[cfg(not(windows))]
fn main() {
    eprintln!("touch-inject is Windows only");
    std::process::exit(1);
}

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let opts = match touch_inject::parse_args(&args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("touch-inject: {e}\n\n{}", touch_inject::USAGE);
            std::process::exit(2);
        }
    };
    std::process::exit(match inject::run(opts) {
        Ok(()) => 0,
        Err(e) => {
            println!("touch-inject: FAILED: {e}");
            1
        }
    });
}

#[cfg(windows)]
mod inject {
    use std::thread::sleep;
    use std::time::{Duration, Instant};

    use touch_inject::{Contact, Options, Phase, Step, win};
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::UI::Controls::{
        CreateSyntheticPointerDevice, DestroySyntheticPointerDevice, HSYNTHETICPOINTERDEVICE,
        POINTER_FEEDBACK_DEFAULT, POINTER_TYPE_INFO, POINTER_TYPE_INFO_0,
    };
    use windows::Win32::UI::Input::Pointer::{
        InjectSyntheticPointerInput, POINTER_FLAG_DOWN, POINTER_FLAG_INCONTACT, POINTER_FLAG_INRANGE,
        POINTER_FLAG_UP, POINTER_FLAG_UPDATE, POINTER_INFO, POINTER_TOUCH_INFO,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, PT_TOUCH, SM_DIGITIZER, SM_MAXIMUMTOUCHES, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN, TOUCH_MASK_CONTACTAREA, TOUCH_MASK_ORIENTATION, TOUCH_MASK_PRESSURE,
    };

    struct Device(HSYNTHETICPOINTERDEVICE);

    impl Drop for Device {
        fn drop(&mut self) {
            unsafe { DestroySyntheticPointerDevice(self.0) };
        }
    }

    pub fn run(opts: Options) -> Result<(), String> {
        if opts.dpi_aware {
            win::set_per_monitor_dpi_aware();
        }
        if opts.list_monitors {
            win::print_monitors();
            return Ok(());
        }
        let (dx, dy) = match opts.monitor {
            None => (0.0, 0.0),
            Some(i) => {
                let monitors = win::monitors();
                let m = monitors
                    .get(i)
                    .ok_or_else(|| format!("no monitor {i}; there are {}", monitors.len()))?;
                (m.rect.left as f64, m.rect.top as f64)
            }
        };
        let max_contacts = opts.max_contacts() as u32;
        let device = unsafe {
            CreateSyntheticPointerDevice(PT_TOUCH, max_contacts, POINTER_FEEDBACK_DEFAULT)
        }
        .map(Device)
        .map_err(|e| format!("CreateSyntheticPointerDevice({max_contacts}): {e}"))?;
        unsafe {
            println!(
                "touch-inject: max_contacts={max_contacts} frame_ms={} stagger_ms={} origin=({dx},{dy}) \
                 SM_DIGITIZER={:#x} SM_MAXIMUMTOUCHES={}",
                opts.frame_ms,
                opts.stagger_ms,
                GetSystemMetrics(SM_DIGITIZER),
                GetSystemMetrics(SM_MAXIMUMTOUCHES)
            );
        }
        if opts.report_foreground {
            println!("touch-inject: foreground before: {}", win::foreground_window());
        }
        for step in &opts.steps {
            match step {
                Step::Wait(ms) => sleep(Duration::from_millis(*ms)),
                Step::Gesture(g) => {
                    let start = Instant::now();
                    let frames = g.frames(opts.frame_ms, opts.stagger_ms);
                    for frame in &frames {
                        let due = start + Duration::from_millis(frame.at_ms);
                        if let Some(d) = due.checked_duration_since(Instant::now()) {
                            sleep(d);
                        }
                        let frame = frame.clone().offset(dx, dy);
                        inject(&device, &frame.contacts).map_err(|e| format!("{}: {e}", g.name))?;
                    }
                    println!("touch-inject: {} ok ({} fingers, {} frames)", g.name, g.fingers(), frames.len());
                }
            }
            if opts.report_foreground {
                sleep(Duration::from_millis(100));
                println!("touch-inject: foreground after: {}", win::foreground_window());
            }
        }
        Ok(())
    }

    fn inject(device: &Device, contacts: &[Contact]) -> windows::core::Result<()> {
        let infos: Vec<POINTER_TYPE_INFO> = contacts
            .iter()
            .map(|c| POINTER_TYPE_INFO {
                r#type: PT_TOUCH,
                Anonymous: POINTER_TYPE_INFO_0 { touchInfo: touch_info(c) },
            })
            .collect();
        unsafe { InjectSyntheticPointerInput(device.0, &infos) }
    }

    fn touch_info(c: &Contact) -> POINTER_TOUCH_INFO {
        let flags = match c.phase {
            Phase::Down => POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT,
            Phase::Move => POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT,
            Phase::Up => POINTER_FLAG_UP,
        };
        // Injection counts from the virtual screen's top-left corner, which is negative when a
        // display sits left of or above the primary one.
        let (left, top) =
            unsafe { (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN)) };
        let (x, y) = (c.x.round() as i32 - left, c.y.round() as i32 - top);
        POINTER_TOUCH_INFO {
            pointerInfo: POINTER_INFO {
                pointerType: PT_TOUCH,
                pointerId: c.id,
                pointerFlags: flags,
                ptPixelLocation: POINT { x, y },
                ..Default::default()
            },
            touchMask: TOUCH_MASK_CONTACTAREA | TOUCH_MASK_ORIENTATION | TOUCH_MASK_PRESSURE,
            rcContact: RECT { left: x - 4, top: y - 4, right: x + 4, bottom: y + 4 },
            orientation: 90,
            pressure: 32000,
            ..Default::default()
        }
    }
}
