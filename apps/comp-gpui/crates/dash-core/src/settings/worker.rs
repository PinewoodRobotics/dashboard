//! Runs the [`SettingsService`] on its own thread, so a slow disk holds up
//! neither the first frame nor anything after it. The UI keeps a copy in a
//! [`SettingsClient`], which starts on the defaults: an [`Edit`] changes the
//! copy at once and the file soon after. Edits made before the files were read
//! are kept on top of what they hold.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use super::app::{
    AppSettings, ControlsSettings, LayoutSettings, VisualSettings, WindowsSettings,
};
use super::connection::ConnectionSettings;
use super::service::SettingsService;

const TICK: Duration = Duration::from_millis(250);

/// One change by the user. Visual and windows settings change one value at a
/// time, so that changing one before the files were read keeps the others.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    BackdropBlur(bool),
    RenderScale(f32),
    HudScreen(i32),
    TouchScreen(i32),
    Layout(LayoutSettings),
    Controls(ControlsSettings),
}

impl Edit {
    pub fn apply(&self, d: &mut AppSettings) {
        match self {
            Edit::BackdropBlur(v) => d.visual.backdrop_blur = *v,
            Edit::RenderScale(v) => d.visual.render_scale = *v,
            Edit::HudScreen(v) => d.windows.hud_screen = *v,
            Edit::TouchScreen(v) => d.windows.touch_screen = *v,
            Edit::Layout(v) => d.layout = v.normalized(),
            Edit::Controls(v) => d.controls = v.normalized(),
        }
        d.visual = d.visual.normalized();
        d.windows = d.windows.normalized();
    }
}

#[derive(Debug)]
pub enum Event {
    Loaded {
        app: AppSettings,
        connection: ConnectionSettings,
    },
    /// Another app changed the shared file.
    Connection(ConnectionSettings),
    /// Answers one [`SettingsClient::save_connection`], in order.
    ConnectionSaved {
        connection: ConnectionSettings,
        result: Result<(), String>,
    },
}

enum Command {
    Edit(Edit),
    SaveConnection(ConnectionSettings),
    Flush(Sender<()>),
}

/// Starts the thread. `load` reads the files there; `sink` gets its events,
/// on that thread, the first being [`Event::Loaded`].
pub fn spawn(
    load: impl FnOnce() -> SettingsService + Send + 'static,
    sink: impl FnMut(Event) + Send + 'static,
) -> SettingsClient {
    let (commands, rx) = mpsc::channel();
    let written = Arc::new(AtomicU64::new(0));
    let done = written.clone();
    std::thread::Builder::new()
        .name("settings".into())
        .spawn(move || run(load(), &rx, sink, &done))
        .expect("spawn settings thread");
    SettingsClient {
        app: AppSettings::default(),
        connection: ConnectionSettings::default(),
        loaded: false,
        early: Vec::new(),
        saving: 0,
        commands,
        sent: 0,
        written,
    }
}

fn run(
    mut service: SettingsService,
    commands: &Receiver<Command>,
    mut sink: impl FnMut(Event),
    written: &AtomicU64,
) {
    let epoch = Instant::now();
    let now_ms = || epoch.elapsed().as_millis() as u64;
    sink(Event::Loaded {
        app: service.data.clone(),
        connection: service.connection().clone(),
    });
    let mut taken = 0;
    loop {
        match commands.recv_timeout(TICK) {
            Ok(Command::Edit(edit)) => {
                taken += 1;
                service.edit(&edit, now_ms());
            }
            Ok(Command::SaveConnection(next)) => {
                taken += 1;
                let result = service.set_connection(&next).map(|_| ());
                sink(Event::ConnectionSaved {
                    connection: service.connection().clone(),
                    result,
                });
            }
            Ok(Command::Flush(done)) => {
                service.flush();
                let _ = done.send(());
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                service.flush();
                return;
            }
        }
        if service.tick(now_ms()) {
            sink(Event::Connection(service.connection().clone()));
        }
        if !service.save_pending() {
            written.store(taken, Ordering::Release);
        }
    }
}

/// What an event or edit changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changed {
    pub visual: bool,
    pub layout: bool,
    pub controls: bool,
    pub windows: bool,
    pub connection: bool,
}

#[derive(Debug)]
pub struct SettingsClient {
    pub app: AppSettings,
    pub connection: ConnectionSettings,
    loaded: bool,
    early: Vec<Edit>,
    saving: usize,
    commands: Sender<Command>,
    sent: u64,
    /// How many of the `sent` changes are on disk.
    written: Arc<AtomicU64>,
}

impl SettingsClient {
    pub fn loaded(&self) -> bool {
        self.loaded
    }

    pub fn set_visual(&mut self, v: &VisualSettings) -> Changed {
        let old = &self.app.visual;
        let edits = [
            (v.backdrop_blur != old.backdrop_blur, Edit::BackdropBlur(v.backdrop_blur)),
            (v.render_scale != old.render_scale, Edit::RenderScale(v.render_scale)),
        ];
        self.edit_changed(edits)
    }

    pub fn set_windows(&mut self, v: &WindowsSettings) -> Changed {
        let old = self.app.windows;
        let edits = [
            (v.hud_screen != old.hud_screen, Edit::HudScreen(v.hud_screen)),
            (v.touch_screen != old.touch_screen, Edit::TouchScreen(v.touch_screen)),
        ];
        self.edit_changed(edits)
    }

    fn edit_changed(&mut self, edits: [(bool, Edit); 2]) -> Changed {
        let edits = edits.into_iter().filter(|(changed, _)| *changed);
        self.edit(edits.map(|(_, e)| e).collect())
    }

    /// Unlike saving the defaults, this also overrules what is still being read.
    pub fn reset_visual(&mut self) -> Changed {
        let d = VisualSettings::default();
        self.edit(vec![
            Edit::BackdropBlur(d.backdrop_blur),
            Edit::RenderScale(d.render_scale),
        ])
    }

    pub fn set_layout(&mut self, v: &LayoutSettings) -> Changed {
        self.edit(vec![Edit::Layout(v.clone())])
    }

    pub fn set_controls(&mut self, v: &ControlsSettings) -> Changed {
        self.edit(vec![Edit::Controls(v.clone())])
    }

    fn edit(&mut self, edits: Vec<Edit>) -> Changed {
        let before = self.app.clone();
        for edit in edits {
            let old = self.app.clone();
            edit.apply(&mut self.app);
            if self.loaded && self.app == old {
                continue;
            }
            if !self.loaded {
                self.early.push(edit.clone());
            }
            self.send(Command::Edit(edit));
        }
        self.changed_since(&before)
    }

    /// Writes the shared file. [`Event::ConnectionSaved`] brings the outcome;
    /// until then the old settings stay in force.
    pub fn save_connection(&mut self, next: &ConnectionSettings) {
        self.saving += 1;
        self.send(Command::SaveConnection(next.clone()));
    }

    fn send(&mut self, c: Command) {
        self.sent += 1;
        let _ = self.commands.send(c);
    }

    pub fn apply(&mut self, event: Event) -> Changed {
        let before = self.app.clone();
        let connection = match event {
            Event::Loaded { app, connection } => {
                self.loaded = true;
                self.app = app;
                for edit in std::mem::take(&mut self.early) {
                    edit.apply(&mut self.app);
                }
                connection
            }
            Event::Connection(connection) => connection,
            Event::ConnectionSaved { connection, .. } => {
                self.saving = self.saving.saturating_sub(1);
                connection
            }
        };
        let mut changed = self.changed_since(&before);
        // A save still under way would replace these a moment later.
        if self.saving == 0 && connection != self.connection {
            self.connection = connection;
            changed.connection = true;
        }
        changed
    }

    fn changed_since(&self, old: &AppSettings) -> Changed {
        Changed {
            visual: self.app.visual != old.visual,
            layout: self.app.layout != old.layout,
            controls: self.app.controls != old.controls,
            windows: self.app.windows != old.windows,
            connection: false,
        }
    }

    /// Waits until every change is on disk, at most `wait`; false when some
    /// are not. Returns at once when nothing is unsaved, however slow the disk.
    pub fn flush(&self, wait: Duration) -> bool {
        if self.written.load(Ordering::Acquire) >= self.sent {
            return true;
        }
        let (done, flushed) = mpsc::channel();
        let _ = self.commands.send(Command::Flush(done));
        flushed.recv_timeout(wait).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::shared_store::SharedSettingsStore;
    use crate::settings::test_dir::TestDir;
    use serde_json::{Value, json};
    use std::fs;

    const SOON: Duration = Duration::from_secs(10);

    struct World {
        dir: TestDir,
        client: SettingsClient,
        events: Receiver<Event>,
        open: Sender<()>,
    }

    impl World {
        /// A settings file that cannot be read before `finish_loading`.
        fn new(name: &str) -> Self {
            let dir = TestDir::new(name);
            let app = dir.path().join("settings.json");
            let saved = json!({
                "visual": {"render_scale": 0.5, "backdrop_blur": false},
                "layout": {"pinned": ["howard"]},
                "controls": {"selected_auto": "Saved"},
                "windows": {"hud_screen": 2, "touch_screen": 1},
            });
            fs::write(&app, saved.to_string()).unwrap();
            let shared = json!({"version": 3, "settings": {"networkTables": {"host": "10.0.0.9"}}});
            fs::write(dir.file(), shared.to_string()).unwrap();
            let (open, opened) = mpsc::channel();
            let store = SharedSettingsStore::new(dir.file(), false);
            let (tx, events) = mpsc::channel();
            let client = spawn(
                move || {
                    let _ = opened.recv();
                    SettingsService::open(Some(app), store)
                },
                move |e| drop(tx.send(e)),
            );
            Self { dir, client, events, open }
        }

        fn next(&mut self) -> Changed {
            let e = self.events.recv_timeout(SOON).unwrap();
            self.client.apply(e)
        }

        fn finish_loading(&mut self) -> Changed {
            self.open.send(()).unwrap();
            self.next()
        }

        fn file(&self) -> Value {
            let text = fs::read_to_string(self.dir.path().join("settings.json")).unwrap();
            serde_json::from_str(&text).unwrap()
        }
    }

    #[test]
    fn starts_on_the_defaults_and_takes_the_files_when_they_arrive() {
        let mut w = World::new("worker-late");
        assert_eq!(w.client.app, AppSettings::default());
        assert!(!w.client.loaded());
        let changed = w.finish_loading();
        assert!(w.client.loaded());
        assert!(changed.visual && changed.layout && changed.controls);
        assert!(changed.windows && changed.connection);
        assert_eq!(w.client.app.layout.pinned, ["howard"]);
        assert_eq!(w.client.connection.nt.host, "10.0.0.9");
    }

    #[test]
    fn edits_made_while_loading_win_and_the_rest_of_the_file_survives() {
        let mut w = World::new("worker-early");
        let auto = ControlsSettings { selected_auto: "Picked".into() };
        assert!(w.client.set_controls(&auto).controls);
        let windows = WindowsSettings { hud_screen: 0, ..WindowsSettings::default() };
        assert!(w.client.set_windows(&windows).windows);
        let changed = w.finish_loading();
        assert!(!changed.controls, "what is on screen stays");
        assert_eq!(w.client.app.controls, auto);
        assert_eq!(w.client.app.windows, WindowsSettings { hud_screen: 0, touch_screen: 1 });
        assert!(w.client.flush(SOON));
        let file = w.file();
        assert_eq!(file["controls"]["selected_auto"], "Picked");
        assert_eq!(file["windows"], json!({"hud_screen": 0, "touch_screen": 1}));
        assert_eq!(file["layout"]["pinned"], json!(["howard"]));
        assert_eq!(file["visual"]["render_scale"], 0.5);
    }

    #[test]
    fn a_reset_while_loading_overrules_the_file() {
        let mut w = World::new("worker-reset");
        assert_eq!(w.client.reset_visual(), Changed::default(), "already the defaults");
        w.finish_loading();
        assert_eq!(w.client.app.visual, VisualSettings::default());
        assert!(w.client.flush(SOON));
        assert_eq!(w.file()["visual"]["render_scale"], 1.0);
    }

    #[test]
    fn quitting_waits_for_unsaved_edits_only() {
        let mut w = World::new("worker-quit");
        assert!(w.client.flush(Duration::ZERO), "nothing to save, nothing to wait for");
        w.client.set_controls(&ControlsSettings { selected_auto: "A".into() });
        assert!(!w.client.flush(Duration::ZERO), "the file is still being read");
        w.finish_loading();
        assert!(w.client.flush(SOON));
        assert_eq!(w.file()["controls"]["selected_auto"], "A");
    }

    #[test]
    fn a_connection_saved_while_loading_replaces_the_loaded_one_once() {
        let mut w = World::new("worker-connection");
        let mut next = ConnectionSettings::default();
        next.nt.host = "127.0.0.1".into();
        w.client.save_connection(&next);
        assert_eq!(w.client.connection, ConnectionSettings::default());
        assert!(!w.finish_loading().connection, "no detour over the file's host");
        assert!(w.next().connection);
        assert_eq!(w.client.connection, next);
        let raw: Value = serde_json::from_str(&fs::read_to_string(w.dir.file()).unwrap()).unwrap();
        assert_eq!(raw["version"], 4);
        assert_eq!(raw["settings"]["networkTables"]["host"], "127.0.0.1");
    }

    #[test]
    fn edits_by_other_apps_arrive_by_themselves() {
        let mut w = World::new("worker-poll");
        w.finish_loading();
        let shared = json!({"version": 4, "settings": {"networkTables": {"host": "10.0.0.10"}}});
        fs::write(w.dir.file(), shared.to_string()).unwrap();
        assert!(w.next().connection);
        assert_eq!(w.client.connection.nt.host, "10.0.0.10");
    }
}
