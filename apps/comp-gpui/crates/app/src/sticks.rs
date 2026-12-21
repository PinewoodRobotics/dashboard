//! The flightstick LEDs on real sticks. One thread owns every stick: it finds them, proves each
//! runs the F2 firmware before writing anything, reads their input, runs one LED engine per stick
//! and sends the frames, so the UI never waits on USB. All LED traffic leaves from here.

use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dash_core::dash::DriveState;
use dash_core::flightstick::input::{DescriptorVerdict, InputLayout, check_descriptor, page};
use dash_core::flightstick::report::OutReport;
use dash_core::flightstick::session::{RobotFeed, Session, Status, Transport};
use dash_core::flightstick::{PID, USAGE_JOYSTICK, USAGE_PAGE, VID};
use dash_core::settings::app::StickSettings;
use dash_core::stick_led::{RobotMotion, StickRole};
use gpui_kit::*;
use hidapi::{HidApi, HidDevice};

use crate::mock::MockData;
use crate::settings;

const SCAN_EVERY: Duration = Duration::from_secs(1);
const LOOP_SLEEP: Duration = Duration::from_millis(2);
const RELEASE_WAIT: Duration = Duration::from_millis(800);
const QUIT_WAIT: Duration = Duration::from_millis(1200);

fn log(msg: impl AsRef<str>) {
    eprintln!("comp-gpui: sticks: {}", msg.as_ref());
}

struct HidStick {
    device: HidDevice,
    read_only: bool,
}

impl Transport for HidStick {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, String> {
        self.device.read_timeout(buf, 0).map_err(|e| e.to_string())
    }

    fn write(&mut self, report: &OutReport) -> Result<(), String> {
        if self.read_only {
            return Err("opened read-only".into());
        }
        match self.device.write(report) {
            Ok(n) if n == report.len() => Ok(()),
            Ok(n) => Err(format!("short write: {n} of {} bytes", report.len())),
            Err(e) => Err(e.to_string()),
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Feed {
    robot: RobotFeed,
    leds_on: bool,
    map: StickSettings,
}

struct Shared {
    feed: Mutex<Feed>,
    stop: AtomicBool,
}

fn robot_feed(data: &MockData) -> RobotFeed {
    let drive = data.drive.state;
    RobotFeed {
        link: data.dash.link(),
        drive,
        is_red: data.drive.is_red,
        motion: data.dash.motion().map(|m| RobotMotion::from(&m.value)),
        enabled: drive.is_some_and(DriveState::is_enabled),
    }
}

pub fn install(data: &Entity<MockData>, cx: &mut App) {
    let shared = Arc::new(Shared {
        feed: Mutex::new(Feed {
            robot: robot_feed(data.read(cx)),
            leds_on: data.read(cx).visual.stick_leds,
            map: settings::sticks(cx),
        }),
        stop: AtomicBool::new(false),
    });
    let (done_tx, done) = mpsc::channel();
    let thread_shared = shared.clone();
    let spawned = std::thread::Builder::new()
        .name("stick-leds".into())
        .spawn(move || {
            run(&thread_shared);
            let _ = done_tx.send(());
        });
    if let Err(e) = spawned {
        log(format!("cannot start the stick thread: {e}"));
        return;
    }
    {
        let shared = shared.clone();
        cx.observe(data, move |data, cx| {
            let d = data.read(cx);
            let mut feed = shared.feed.lock().unwrap();
            feed.robot = robot_feed(d);
            feed.leds_on = d.visual.stick_leds;
        })
        .detach();
    }
    {
        let shared = shared.clone();
        settings::observe_app(cx, move |cx| {
            shared.feed.lock().unwrap().map = settings::sticks(cx);
        })
        .detach();
    }
    cx.on_app_quit(move |_| {
        shared.stop.store(true, Ordering::Release);
        if done.recv_timeout(QUIT_WAIT).is_err() {
            log("quitting before every stick was released");
        }
        async {}
    })
    .detach();
}

struct Open {
    path: CString,
    serial: String,
    session: Session<HidStick>,
}

#[derive(Default)]
struct Finder {
    refused: HashSet<CString>,
    found: Option<usize>,
    last_error: Option<String>,
}

struct Candidate {
    path: CString,
    serial: String,
}

fn role_for(map: &StickSettings, serial: &str) -> StickRole {
    if map.is_rotation(serial) {
        StickRole::Rotation
    } else {
        StickRole::Driving
    }
}

impl Finder {
    fn candidates(&mut self, api: &mut HidApi) -> Vec<Candidate> {
        let listed = api.reset_devices().and_then(|_| api.add_devices(VID, PID));
        match listed {
            Err(e) => {
                let e = e.to_string();
                if self.last_error.as_ref() != Some(&e) {
                    log(format!("cannot list HID devices: {e}"));
                    self.last_error = Some(e);
                }
                return Vec::new();
            }
            Ok(()) => self.last_error = None,
        }
        let mut seen = HashSet::new();
        let out: Vec<Candidate> = api
            .device_list()
            .filter(|d| d.usage_page() == USAGE_PAGE && d.usage() == USAGE_JOYSTICK)
            .filter(|d| matches!(d.interface_number(), 0 | -1))
            .filter(|d| seen.insert(d.path().to_owned()))
            .map(|d| Candidate {
                path: d.path().to_owned(),
                serial: d.serial_number().unwrap_or_default().to_owned(),
            })
            .collect();
        self.refused.retain(|p| out.iter().any(|c| &c.path == p));
        if self.found != Some(out.len()) {
            match out.len() {
                0 => log("no flightstick found (10f5:7055 in PC mode)"),
                n => log(format!(
                    "{n} flightstick{} attached",
                    if n == 1 { "" } else { "s" }
                )),
            }
            self.found = Some(out.len());
        }
        out
    }

    fn open(&mut self, api: &HidApi, c: &Candidate, role: StickRole, leds: bool) -> Option<Open> {
        self.open_as(api, c, role, leds, false)
    }

    fn open_as(
        &mut self,
        api: &HidApi,
        c: &Candidate,
        role: StickRole,
        leds: bool,
        read_only: bool,
    ) -> Option<Open> {
        if self.refused.contains(&c.path) {
            return None;
        }
        let name = if c.serial.is_empty() {
            c.path.to_string_lossy().into_owned()
        } else {
            c.serial.clone()
        };
        let device = match api.open_path(&c.path) {
            Ok(d) => d,
            Err(e) => {
                log(format!("{name}: cannot open: {e}"));
                self.refused.insert(c.path.clone());
                return None;
            }
        };
        if let Err(e) = device.set_blocking_mode(false) {
            log(format!("{name}: cannot read without waiting: {e}"));
            self.refused.insert(c.path.clone());
            return None;
        }
        let mut buf = [0u8; 4096];
        let descriptor = device
            .get_report_descriptor(&mut buf)
            .ok()
            .map(|n| &buf[..n]);
        let layout = match check_descriptor(descriptor) {
            DescriptorVerdict::Stock => {
                log(format!(
                    "{name}: stock firmware (24 buttons); never writing to it"
                ));
                self.refused.insert(c.path.clone());
                return None;
            }
            DescriptorVerdict::Candidate(layout) => *layout,
            DescriptorVerdict::Unknown(why) => {
                log(format!(
                    "{name}: descriptor not checked ({why}); the status pages decide"
                ));
                InputLayout::f2()
            }
        };
        log(format!(
            "{name}: opened as the {role:?} stick, {} buttons; detecting{}",
            layout.button_count(),
            if leds { "" } else { " (LEDs off)" }
        ));
        Some(Open {
            path: c.path.clone(),
            serial: c.serial.clone(),
            session: Session::new(HidStick { device, read_only }, name, role, layout),
        })
    }
}

fn hid_api() -> Option<HidApi> {
    match HidApi::new() {
        Ok(api) => {
            #[cfg(target_os = "macos")]
            api.set_open_exclusive(false);
            Some(api)
        }
        Err(e) => {
            log(format!("HID is unavailable, no stick LEDs: {e}"));
            None
        }
    }
}

fn run(shared: &Shared) {
    let Some(mut api) = hid_api() else {
        return;
    };
    let epoch = Instant::now();
    let mut finder = Finder::default();
    let mut sticks: Vec<Open> = Vec::new();
    let mut last_scan: Option<Instant> = None;
    while !shared.stop.load(Ordering::Acquire) {
        let feed = shared.feed.lock().unwrap().clone();
        if last_scan.is_none_or(|t| t.elapsed() >= SCAN_EVERY) {
            last_scan = Some(Instant::now());
            let found = finder.candidates(&mut api);
            for c in &found {
                if sticks.iter().any(|s| s.path == c.path) {
                    continue;
                }
                let role = role_for(&feed.map, &c.serial);
                sticks.extend(finder.open(&api, c, role, feed.leds_on));
            }
        }
        let now = epoch.elapsed().as_secs_f64();
        for s in &mut sticks {
            s.session.set_role(role_for(&feed.map, &s.serial));
            s.session.poll(now, &feed.robot, feed.leds_on);
            for note in s.session.take_notes() {
                log(format!("{}: {note}", s.session.name()));
            }
        }
        sticks.retain(|s| s.session.status() != Status::Gone);
        std::thread::sleep(LOOP_SLEEP);
    }
    release_all(&mut sticks, epoch);
    for s in &sticks {
        log(format!(
            "{}: {} reports written, {} refused by the byte-32 guard",
            s.session.name(),
            s.session.writes(),
            s.session.refused()
        ));
    }
}

fn release_all(sticks: &mut [Open], epoch: Instant) {
    let feed = RobotFeed::default();
    let now = epoch.elapsed().as_secs_f64();
    for s in sticks.iter_mut() {
        s.session.release(now);
    }
    let until = Instant::now() + RELEASE_WAIT;
    while Instant::now() < until && sticks.iter().any(|s| !s.session.settled()) {
        let now = epoch.elapsed().as_secs_f64();
        for s in sticks.iter_mut() {
            s.session.poll(now, &feed, false);
            for note in s.session.take_notes() {
                log(format!("{}: {note}", s.session.name()));
            }
        }
        std::thread::sleep(LOOP_SLEEP);
    }
}

/// `--stick-viewer`: finds the sticks and prints what they send, never writing to them.
pub fn run_input_viewer(seconds: Option<f64>) -> anyhow::Result<()> {
    let mut api = hid_api().ok_or_else(|| anyhow::anyhow!("HID is unavailable"))?;
    let epoch = Instant::now();
    let mut finder = Finder::default();
    let mut sticks: Vec<Open> = Vec::new();
    for c in finder.candidates(&mut api) {
        sticks.extend(finder.open_as(&api, &c, StickRole::Driving, false, true));
    }
    if sticks.is_empty() {
        anyhow::bail!("no flightstick to read");
    }
    let quit = enter_pressed();
    let mut shown: HashMap<String, String> = HashMap::new();
    let mut last_print = Instant::now();
    let feed = RobotFeed::default();
    while seconds.is_none_or(|s| epoch.elapsed().as_secs_f64() < s) && quit.try_recv().is_err() {
        let now = epoch.elapsed().as_secs_f64();
        for s in &mut sticks {
            s.session.poll(now, &feed, false);
            for note in s.session.take_notes() {
                log(format!("{}: {note}", s.session.name()));
            }
        }
        sticks.retain(|s| s.session.status() != Status::Gone);
        if last_print.elapsed() >= Duration::from_millis(100) {
            last_print = Instant::now();
            for s in &sticks {
                let line = controls_line(&s.session);
                if shown.get(s.session.name()) != Some(&line) {
                    println!("{} {line}", s.session.name());
                    shown.insert(s.session.name().to_owned(), line);
                }
            }
        }
        if sticks.is_empty() {
            anyhow::bail!("the stick went away");
        }
        std::thread::sleep(LOOP_SLEEP);
    }
    for s in &sticks {
        let b = s.session.board();
        println!(
            "{}: {} reports written (must be 0); interface_version {:?}, kernel {:?}, flags {:?}",
            s.session.name(),
            s.session.writes(),
            b.get(page::INTERFACE_VERSION),
            b.get(page::KERNEL_VERSION),
            b.get(page::FLAGS),
        );
    }
    Ok(())
}

fn controls_line(s: &Session<HidStick>) -> String {
    let c = s.controls();
    let axes: Vec<String> = c.axes.iter().map(|a| format!("{a:+.2}")).collect();
    let buttons: Vec<String> = (1..=32u8)
        .filter(|&b| c.pressed(b))
        .map(|b| b.to_string())
        .collect();
    format!(
        "axes x {} y {} twist {} | {} {} {} {} {} | buttons [{}] hat {}",
        axes[0],
        axes[1],
        axes[2],
        axes[3],
        axes[4],
        axes[5],
        axes[6],
        axes[7],
        buttons.join(" "),
        s.hat().map_or("-".to_owned(), |h| h.to_string()),
    )
}

fn enter_pressed() -> Receiver<()> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).is_ok_and(|n| n > 0) {
            let _ = tx.send(());
        }
    });
    rx
}
