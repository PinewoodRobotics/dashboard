//! The settings as a GPUI global. A thread reads and writes the files
//! (`dash_core::settings::worker`); this keeps the copy the screens use.
//! Screens keep reading the mirrored values from `MockData` (`connection`,
//! `visual`); writes go through here so they are normalized, persisted and
//! mirrored back in one step.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use dash_core::settings::connection::ENV_PATH;
use dash_core::settings::worker::{self, Changed, Event};
use dash_core::settings::{
    ConnectionSettings, LayoutSettings, SettingsClient, SettingsService,
    SharedSettingsStore, VisualSettings, WindowsSettings, default_app_settings_path,
    legacy_layout_path,
};
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use gpui_kit::*;

use crate::mock::MockData;

/// How long after launch the windows may still wait for the settings before
/// they open on the defaults. GPUI takes about this long to start anyway.
const LOAD_DEADLINE: Duration = Duration::from_millis(100);
/// How long quitting may wait for unsaved changes.
const QUIT_WAIT: Duration = Duration::from_secs(5);

pub struct Options {
    pub path: Option<PathBuf>,
    pub shared_memory_only: bool,
    /// The old standalone layout file to import once; only the default
    /// settings file imports it.
    pub legacy_layout: Option<PathBuf>,
}

impl Options {
    /// `--settings=PATH` uses another app settings file. Fixture runs persist
    /// nothing unless `--settings` is given, and keep the connection settings
    /// in memory unless PWRUP_SHARED_SETTINGS_PATH is set, so a screenshot run
    /// never rewrites the real files.
    pub fn new(settings_path: Option<PathBuf>, fixture: bool) -> Self {
        let env_shared = std::env::var(ENV_PATH).is_ok_and(|v| !v.trim().is_empty());
        let default = settings_path.is_none() && !fixture;
        Self {
            path: settings_path.or_else(|| default.then(default_app_settings_path).flatten()),
            shared_memory_only: fixture && !env_shared,
            legacy_layout: default.then(legacy_layout_path).flatten(),
        }
    }

    fn open(self) -> SettingsService {
        let store = SharedSettingsStore::open_default(self.shared_memory_only);
        let mut service = SettingsService::open(self.path, store);
        if service.migrate_connect_timeout() {
            eprintln!("comp-gpui: settings: connect timeout 10 s -> 2 s (old default)");
        }
        if let Some(legacy) = &self.legacy_layout
            && service.migrate_layout_file(legacy)
        {
            eprintln!("comp-gpui: settings: layout imported from {}", legacy.display());
        }
        let shown = |p: Option<&PathBuf>| p.map_or("(memory)".into(), |p| p.display().to_string());
        let store = &service.connection_store;
        eprintln!(
            "comp-gpui: settings {} | shared {}",
            shown(service.path.as_ref()),
            shown((!store.memory_only).then_some(&store.path)),
        );
        service
    }
}

/// Settings on their way from disk.
pub struct Loading {
    client: SettingsClient,
    events: UnboundedReceiver<Event>,
    started: Instant,
}

/// Starts reading the files. Called before GPUI starts, so that the two take
/// their time together.
pub fn load(opts: Options) -> Loading {
    let (tx, events) = unbounded();
    let client = worker::spawn(
        move || opts.open(),
        move |event| {
            let _ = tx.unbounded_send(event);
        },
    );
    Loading {
        client,
        events,
        started: Instant::now(),
    }
}

type SaveDone = Box<dyn FnOnce(Result<(), String>, &mut App)>;

struct Settings {
    client: SettingsClient,
    data: Entity<MockData>,
    saves: VecDeque<SaveDone>,
}

impl Global for Settings {}

pub fn install(data: &Entity<MockData>, loading: Loading, cx: &mut App) {
    let Loading {
        client,
        mut events,
        started,
    } = loading;
    cx.set_global(Settings {
        client,
        data: data.clone(),
        saves: VecDeque::new(),
    });
    let left = LOAD_DEADLINE.saturating_sub(started.elapsed());
    let first = cx
        .foreground_executor()
        .block_with_timeout(left, events.next())
        .ok()
        .flatten();
    match first {
        Some(event) => receive(event, cx),
        None => eprintln!("comp-gpui: settings are slow to read, starting on the defaults"),
    }
    cx.spawn(async move |cx| {
        while let Some(event) = events.next().await {
            cx.update(|cx| {
                let late = matches!(event, Event::Loaded { .. });
                receive(event, cx);
                if late {
                    eprintln!("comp-gpui: settings read after {:.1?}", started.elapsed());
                    crate::windows::settings_arrived(cx);
                }
            });
        }
    })
    .detach();
    cx.on_app_quit(|cx| {
        if !cx.global::<Settings>().client.flush(QUIT_WAIT) {
            eprintln!("comp-gpui: settings: quitting with unsaved changes");
        }
        async {}
    })
    .detach();
}

fn receive(mut event: Event, cx: &mut App) {
    let result = match &mut event {
        Event::ConnectionSaved { result, .. } => Some(std::mem::replace(result, Ok(()))),
        _ => None,
    };
    update(cx, |c| c.apply(event));
    if let Some(result) = result
        && let Some(done) = cx.global_mut::<Settings>().saves.pop_front()
    {
        done(result, cx);
    }
}

fn update(cx: &mut App, f: impl FnOnce(&mut SettingsClient) -> Changed) {
    let s = cx.global_mut::<Settings>();
    let changed = f(&mut s.client);
    if !changed.connection && !changed.visual {
        return;
    }
    let data = s.data.clone();
    let conn = s.client.connection.clone();
    let visual = s.client.app.visual.clone();
    data.update(cx, |d, cx| {
        if d.nt_link.is_none() {
            d.nt.host = conn.nt.host.clone();
            d.nt.port = conn.nt.port;
        }
        d.connection = conn;
        d.visual = visual;
        cx.notify();
    });
}

/// Writes unsaved changes now. False if that took longer than quitting may wait.
pub fn flush(cx: &App) -> bool {
    cx.try_global::<Settings>().is_none_or(|s| s.client.flush(QUIT_WAIT))
}

/// Calls `f` after every change to the settings.
pub fn observe<T: 'static>(
    cx: &mut Context<T>,
    f: impl FnMut(&mut T, &mut Context<T>) + 'static,
) -> Subscription {
    cx.observe_global::<Settings>(f)
}

/// Calls `f` after every change to the settings, outside any view.
pub fn observe_app(cx: &mut App, mut f: impl FnMut(&mut App) + 'static) -> Subscription {
    cx.observe_global::<Settings>(move |cx| f(cx))
}

pub fn sticks(cx: &App) -> dash_core::settings::app::StickSettings {
    cx.try_global::<Settings>()
        .map(|s| s.client.app.sticks.clone())
        .unwrap_or_default()
}

/// Writes the shared file; `done` gets the reason when the write failed.
pub fn save_connection(
    next: &ConnectionSettings,
    cx: &mut App,
    done: impl FnOnce(Result<(), String>, &mut App) + 'static,
) {
    let s = cx.global_mut::<Settings>();
    s.saves.push_back(Box::new(done));
    s.client.save_connection(next);
}

pub fn set_visual(visual: &VisualSettings, cx: &mut App) {
    update(cx, |c| c.set_visual(visual));
}

pub fn reset_visual(cx: &mut App) {
    update(cx, SettingsClient::reset_visual);
}

pub fn windows(cx: &App) -> WindowsSettings {
    cx.try_global::<Settings>()
        .map(|s| s.client.app.windows)
        .unwrap_or_default()
}

pub fn set_windows(w: &WindowsSettings, cx: &mut App) {
    update(cx, |c| c.set_windows(w));
}

/// The dock and tray lists; the touchscreen reads them when it opens, so a
/// re-tiled window keeps them.
pub fn layout(cx: &App) -> LayoutSettings {
    cx.try_global::<Settings>()
        .map(|s| s.client.app.layout.clone())
        .unwrap_or_default()
}

pub fn set_layout(layout: &LayoutSettings, cx: &mut App) {
    update(cx, |c| c.set_layout(layout));
}
