#![allow(dead_code)]
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod anim;
mod assets;
mod autos;
mod chime;
mod cover_screen;
mod debug_overlay;
mod dev_script;
mod edge_swipes;
mod fsd;
mod hud;
mod icons;
mod input;
mod log_file;
mod mock;
mod nt_source;
mod replay;
mod robot3d;
mod screen;
mod settings;
mod sticks;
mod theme;
mod touch;
mod touch_mapping;
mod touch_test;
mod updates;
mod widgets;
mod windows;

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::*;

use crate::mock::{MockData, Scenario};
use crate::touch::{SettingsPage, TabId, TouchStart};
use crate::windows::ScreenKind;

gpui_kit::actions!(comp, [Quit]);

struct Args {
    screens: Vec<ScreenKind>,
    scenario: Option<Scenario>,
    touch: TouchStart,
    windowed: bool,
    design_px: bool,
    mouse_as_touch: bool,
    touch_test: bool,
    debug_overlay: bool,
    script: Vec<dev_script::Step>,
    nt_host: Option<String>,
    nt_port: Option<u16>,
    live: bool,
    settings: Option<PathBuf>,
    auto_fixture: Option<autos::Fixture>,
    mute: bool,
    replay: Option<PathBuf>,
    hud_display: Option<String>,
    stick_leds: bool,
    stick_viewer: Option<Option<f64>>,
}

const USAGE: &str = "usage: comp-gpui [--screen=both|hud|touch] [--fixture=NAME] \
[--tab=ID[/PAGE]] [--tray] [--nt-down] [--log-3d=SECONDS] [--nt-host=HOST] [--nt-port=PORT] [--windowed] [--design-size] \
[--mouse-as-touch] [--touch-test] [--debug-overlay] [--script=STEPS] [--settings=PATH] [--mute] \
[--replay FILE.wpilog] [--hud-display=NUMBER|NAME] [--no-stick-leds] [--stick-viewer[=SECONDS]]
Connects to the robot of the saved settings unless --fixture, --nt-down or --replay is given.";

/// `settings/visual` opens Settings on its Visual tab.
fn parse_tab(id: &str) -> Option<(TabId, SettingsPage)> {
    let (app, page) = match id.split_once('/') {
        Some((app, page)) => (app, Some(page)),
        None => (id, None),
    };
    let tab = TabId::parse(app)?;
    match page {
        None => Some((tab, SettingsPage::default())),
        Some(p) if tab == TabId::Settings => Some((tab, SettingsPage::parse(p)?)),
        Some(_) => None,
    }
}

fn parse_args(argv: impl IntoIterator<Item = String>) -> anyhow::Result<Args> {
    let mut args = Args {
        screens: vec![ScreenKind::Hud, ScreenKind::Touch],
        scenario: None,
        touch: TouchStart::default(),
        windowed: false,
        design_px: false,
        mouse_as_touch: false,
        touch_test: false,
        debug_overlay: false,
        script: Vec::new(),
        nt_host: None,
        nt_port: None,
        live: false,
        settings: None,
        auto_fixture: None,
        mute: false,
        replay: None,
        stick_leds: true,
        stick_viewer: None,
        hud_display: None,
    };
    let mut nt_down = false;
    let mut argv = argv.into_iter();
    while let Some(a) = argv.next() {
        let (k, v) = a
            .split_once('=')
            .map(|(k, v)| (k, Some(v)))
            .unwrap_or((a.as_str(), None));
        match (k, v) {
            ("--screen", Some("both")) => args.screens = vec![ScreenKind::Hud, ScreenKind::Touch],
            ("--screen", Some("hud")) => args.screens = vec![ScreenKind::Hud],
            ("--screen", Some("touch")) => args.screens = vec![ScreenKind::Touch],
            ("--fixture", Some(name)) => {
                if let Some(fx) = autos::Fixture::parse(name) {
                    args.scenario = Some(Scenario::PreMatch);
                    args.touch.tab.get_or_insert(TabId::Auto);
                    args.auto_fixture = Some(fx);
                } else {
                    args.scenario = Some(
                        Scenario::parse(name)
                            .ok_or_else(|| anyhow::anyhow!("unknown fixture {name}"))?,
                    )
                }
            }
            ("--tab", Some(id)) => {
                let (tab, page) = parse_tab(id).ok_or_else(|| anyhow::anyhow!("unknown tab {id}"))?;
                args.touch.tab = Some(tab);
                args.touch.settings_page = page;
            }
            ("--tray", None) => args.touch.tray = true,
            ("--live", None) => args.live = true,
            ("--log-3d", Some(s)) => robot3d::log_every(Duration::from_secs_f32(s.parse()?)),
            ("--nt-down", None) => nt_down = true,
            ("--windowed", None) => args.windowed = true,
            ("--design-size", None) => args.design_px = true,
            ("--mouse-as-touch", None) => args.mouse_as_touch = true,
            ("--touch-test", None) => args.touch_test = true,
            ("--debug-overlay", None) => args.debug_overlay = true,
            ("--script", Some(s)) => args.script = dev_script::parse(s)?,
            ("--nt-host", Some(h)) => args.nt_host = Some(h.to_owned()),
            ("--nt-port", Some(p)) => {
                args.nt_port = Some(p.parse().map_err(|_| anyhow::anyhow!("bad --nt-port {p}"))?)
            }
            ("--settings", Some(p)) => args.settings = Some(PathBuf::from(p)),
            ("--mute", None) => args.mute = true,
            ("--finish-update", Some(_)) => {}
            ("--hud-display", Some(d)) => args.hud_display = Some(d.to_owned()),
            ("--no-stick-leds", None) => args.stick_leds = false,
            ("--stick-viewer", None) => args.stick_viewer = Some(None),
            ("--stick-viewer", Some(s)) => {
                args.stick_viewer = Some(Some(
                    s.parse().map_err(|_| anyhow::anyhow!("bad --stick-viewer {s}"))?,
                ))
            }
            ("--replay", Some(p)) => args.replay = Some(PathBuf::from(p)),
            ("--replay", None) => {
                let p = argv.next().ok_or_else(|| anyhow::anyhow!("--replay needs a .wpilog file\n{USAGE}"))?;
                args.replay = Some(PathBuf::from(p));
            }
            _ => anyhow::bail!("unknown argument {a}\n{USAGE}"),
        }
    }
    let fixture = args.scenario.is_some();
    if nt_down {
        args.scenario.get_or_insert(Scenario::NtDisconnected);
    }
    args.live |= args.nt_host.is_some() || args.nt_port.is_some() || !(fixture || nt_down);
    if args.replay.is_some() {
        if args.nt_host.is_some() || args.nt_port.is_some() || fixture || nt_down {
            anyhow::bail!("--replay plays a recorded run and takes no robot or fixture\n{USAGE}");
        }
        args.live = false;
    }
    Ok(args)
}

fn main() -> anyhow::Result<()> {
    let log = log_file::capture_if_detached(updates::relaunched());
    #[cfg(windows)]
    host::win_log::install_stderr_logger();
    let result = run();
    if let (Err(error), Some(log)) = (&result, &log) {
        show_fatal(&format!("{error:#}\n\nLog: {}", log.display()));
    }
    result
}

#[cfg(windows)]
fn show_fatal(text: &str) {
    use ::windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use ::windows::core::{HSTRING, w};
    let text = HSTRING::from(text);
    unsafe { MessageBoxW(None, &text, w!("PWRUP Dashboard"), MB_ICONERROR | MB_OK) };
}

#[cfg(not(windows))]
fn show_fatal(_: &str) {}

fn run() -> anyhow::Result<()> {
    if updates::startup() {
        return Ok(());
    }
    #[cfg(windows)]
    host::godot::favor_this_thread();
    let args = parse_args(std::env::args().skip(1))?;
    if let Some(seconds) = args.stick_viewer {
        return sticks::run_input_viewer(seconds);
    }
    input::set_mouse_as_touch(args.mouse_as_touch);
    let recorded = args.replay.as_deref().map(open_replay).transpose()?;
    let renderer = args
        .screens
        .contains(&ScreenKind::Hud)
        .then(|| {
            hud::scene::prepare();
            robot3d::launch()
        })
        .flatten();
    let loading = settings::load(settings::Options::new(
        args.settings.clone(),
        args.scenario.is_some(),
    ));

    gpui_kit::application()
        .with_assets(assets::Assets)
        .run(move |cx| {
            // Not gpui_kit::init: it also sets up gpui-component, which nothing
            // here uses and which reads every installed font.
            gpui_kit::base::init(cx);
            widgets::init_text_input(cx);
            if let Err(e) = assets::register_fonts(cx) {
                eprintln!("comp-gpui: font registration failed: {e:#}");
            }
            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.bind_keys([
                KeyBinding::new("cmd-q", Quit, None),
                KeyBinding::new("ctrl-q", Quit, None),
            ]);
            cx.on_window_closed(|cx, id| {
                if !windows::closing_for_retile(id) {
                    cx.quit();
                }
            })
            .detach();
            input::init(cx);
            debug_overlay::init(cx);
            touch_mapping::register_hotkey();
            if args.touch_test {
                touch_test::open_all(cx);
            }

            let data = cx.new(|_| match &recorded {
                Some((log, name)) => MockData::replay(log.clone(), name.clone()),
                None => MockData::new(args.scenario.unwrap_or(Scenario::NoData)),
            });
            settings::install(&data, loading, cx);
            updates::install(cx);
            if args.live {
                let (host, port) = (args.nt_host.clone(), args.nt_port);
                let mut source = data.update(cx, |d, _| nt_source::NtSource::start(d, host, port));
                let data = data.clone();
                cx.spawn(async move |cx| {
                    loop {
                        cx.background_executor()
                            .timer(Duration::from_millis(16))
                            .await;
                        data.update(cx, |d, cx| {
                            if source.tick(d) {
                                cx.notify();
                            }
                        });
                    }
                })
                .detach();
            } else if recorded.is_some() {
                let data = data.clone();
                cx.spawn(async move |cx| {
                    loop {
                        cx.background_executor()
                            .timer(Duration::from_millis(16))
                            .await;
                        data.update(cx, |d, cx| {
                            if d.replay_tick() {
                                cx.notify();
                            }
                        });
                    }
                })
                .detach();
            }

            if !args.mute {
                chime::install(&data, cx);
            }
            if args.stick_leds {
                sticks::install(&data, cx);
            } else {
                eprintln!("comp-gpui: sticks: LEDs off (--no-stick-leds)");
            }
            autos::init(data.clone(), args.auto_fixture.clone(), cx);
            let commander = autos::service(cx).read(cx).select.commander().clone();
            fsd::init(data.clone(), commander, cx);
            if let Some(renderer) = renderer {
                robot3d::install(renderer, data.clone(), autos::service(cx), cx);
            }
            let opened = windows::open_all(
                &data,
                windows::OpenOptions {
                    screens: args.screens.clone(),
                    force_windowed: args.windowed,
                    design_px: args.design_px,
                    hud_display: args.hud_display.clone(),
                    touch: args.touch.clone(),
                },
                cx,
            );
            if args.debug_overlay
                && let Some((_, first)) = opened.first()
            {
                debug_overlay::open(first.window_id(), cx);
            }
            if !args.script.is_empty() {
                dev_script::run(opened, args.script.clone(), cx);
            }
            cx.activate(true);
        });
    Ok(())
}

fn open_replay(path: &std::path::Path) -> anyhow::Result<(std::sync::Arc<dash_core::dash::replay::Replay>, String)> {
    use anyhow::Context as _;
    let log = dash_core::dash::replay::Replay::open(path)
        .with_context(|| format!("cannot replay {}", path.display()))?;
    let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
    eprintln!(
        "comp-gpui: replaying {name}: {:.1} s, {} /dash values{}",
        log.duration_us() as f64 / 1e6,
        log.records(),
        if log.truncated { ", cut off at the end" } else { "" }
    );
    Ok((log, name))
}

#[cfg(test)]
mod tests {
    use super::{Args, Scenario, parse_args};

    fn parse(argv: &str) -> Args {
        parse_args(argv.split_whitespace().map(str::to_owned)).unwrap()
    }

    #[test]
    fn no_flags_connects_to_the_robot() {
        let args = parse("");
        assert!(args.live);
        assert_eq!(args.nt_host, None);
    }

    #[test]
    fn demo_is_an_unknown_flag() {
        let error = parse_args(["--demo".to_owned()]).err().unwrap().to_string();
        assert!(error.starts_with("unknown argument --demo\n"), "{error}");
    }

    #[test]
    fn a_fixture_needs_no_other_flag() {
        let args = parse("--fixture=teleop");
        assert!(!args.live);
        assert_eq!(args.scenario, Some(Scenario::Teleop));
        let args = parse("--nt-down");
        assert!(!args.live);
        assert_eq!(args.scenario, Some(Scenario::NtDisconnected));
        assert_eq!(
            parse("--fixture=fsd --nt-down").scenario,
            Some(Scenario::Fsd)
        );
        assert_eq!(parse("").scenario, None);
        assert!(parse_args(["--fixture=demo".to_owned()]).is_err());
    }

    #[test]
    fn live_is_still_accepted() {
        assert!(parse("--live").live);
        assert!(parse("--live --screen=hud").live);
    }

    #[test]
    fn frozen_states_stay_offline() {
        assert!(!parse("--fixture=disabled").live);
        assert!(!parse("--nt-down").live);
        assert!(!parse("--fixture=teleop --screen=touch --windowed --tab=auto").live);
    }

    #[test]
    fn mute_does_not_change_the_source() {
        let args = parse("--mute");
        assert!(args.mute);
        assert!(args.live);
        let args = parse("--fixture=teleop --mute");
        assert!(args.mute);
        assert!(!args.live);
        assert_eq!(args.scenario, Some(Scenario::Teleop));
        assert!(!parse("").mute);
        assert!(!parse("--fixture=teleop").mute);
    }

    #[test]
    fn a_replay_never_connects() {
        let args = parse("--replay run.wpilog --mute");
        assert!(!args.live && args.mute);
        assert_eq!(args.replay.as_deref(), Some(std::path::Path::new("run.wpilog")));
        assert!(!parse("--replay=run.wpilog --live").live);
        for bad in ["--replay", "--replay run.wpilog --nt-host=127.0.0.1", "--replay=a --nt-down", "--replay=a --fixture=teleop"] {
            assert!(parse_args(bad.split_whitespace().map(str::to_owned)).is_err(), "{bad}");
        }
    }

    #[test]
    fn stick_flags() {
        assert!(parse("").stick_leds);
        assert!(!parse("--fixture=teleop --no-stick-leds").stick_leds);
        assert_eq!(parse("").stick_viewer, None);
        assert_eq!(parse("--stick-viewer").stick_viewer, Some(None));
        assert_eq!(parse("--stick-viewer=5").stick_viewer, Some(Some(5.0)));
        assert!(parse_args(["--stick-viewer=x".to_owned()]).is_err());
    }

    #[test]
    fn settings_opens_on_a_tab() {
        use crate::touch::{SettingsPage, TabId};
        let args = parse("--fixture=teleop --tab=settings/visual");
        assert_eq!(args.touch.tab, Some(TabId::Settings));
        assert_eq!(args.touch.settings_page, SettingsPage::Visual);
        assert_eq!(parse("--fixture=teleop --tab=settings").touch.settings_page, SettingsPage::Connection);
        for bad in ["--tab=visual", "--tab=auto/visual", "--tab=settings/nope"] {
            assert!(parse_args([bad.to_owned()]).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_host_or_port_connects() {
        assert!(parse("--fixture=teleop --nt-host=10.0.0.2").live);
        assert!(parse("--fixture=disabled --nt-port=5811").live);
    }

    #[test]
    fn an_updated_restart_keeps_its_flags() {
        let args = parse("--fixture=teleop --mute --finish-update=4242");
        assert!(!args.live && args.mute);
    }
}
