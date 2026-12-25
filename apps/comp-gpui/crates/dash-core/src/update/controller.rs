use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use super::build_info::BuildInfo;
use super::fetch::Http;
use super::layout::{Layout, Os, Paths, Relaunch, detect};
use super::manifest::{Manifest, asset_url};
use super::swap::{self, Source, read_json, write_json};
use super::unzip;

#[derive(Clone, Debug, PartialEq)]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    Available {
        sha: String,
        built_at: String,
        size: u64,
    },
    Downloading {
        fraction: f32,
    },
    /// Downloaded, verified and unpacked: installing only swaps folders and restarts.
    Ready {
        sha: String,
        built_at: String,
    },
    Installing,
    Failed {
        message: String,
    },
    Unsupported {
        reason: String,
    },
}

/// Why an action did not start. The state is unchanged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    Busy,
    Unsupported(String),
    /// The caller's gate: the robot is enabled or a match is running.
    RobotActive,
    NoUpdate,
    NotDownloaded,
    NoPrevious,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Busy => f.write_str("the updater is busy"),
            Refused::Unsupported(reason) => write!(f, "updates are not available: {reason}"),
            Refused::RobotActive => {
                f.write_str("not while the robot is enabled or a match is running")
            }
            Refused::NoUpdate => f.write_str("there is no newer build; check first"),
            Refused::NotDownloaded => f.write_str("download the update first"),
            Refused::NoPrevious => f.write_str("there is no previous version to go back to"),
        }
    }
}

pub struct Config {
    pub build: BuildInfo,
    pub feed_url: String,
    pub platform: Option<String>,
    pub os: Os,
    /// `None` reads `current_exe` on the updater's thread.
    pub exe: Option<PathBuf>,
    pub paths: Option<Paths>,
    pub relaunch_args: Vec<OsString>,
    pub cleanup_after: Duration,
}

impl Config {
    pub fn from_env(build: BuildInfo) -> Self {
        Self {
            build,
            feed_url: super::feed_url(),
            platform: super::current_platform().map(str::to_owned),
            os: Os::current(),
            exe: None,
            paths: Paths::default_dir(),
            relaunch_args: super::relaunch_args(std::env::args_os().skip(1)),
            cleanup_after: Duration::from_secs(10),
        }
    }
}

struct Shared {
    state: UpdateState,
    busy: bool,
    latest: Option<Manifest>,
    staged: Option<BuildInfo>,
    has_previous: bool,
    previous: Option<BuildInfo>,
    restart: Option<Relaunch>,
}

struct Inner {
    config: Config,
    shared: Mutex<Shared>,
    layout: OnceLock<Result<(Layout, Paths), String>>,
    http: OnceLock<Http>,
    notify: Box<dyn Fn() + Send + Sync>,
}

/// The updater. Every action returns at once and works on its own thread; `notify` is called
/// on that thread after each change of [`Updater::state`].
#[derive(Clone)]
pub struct Updater {
    inner: Arc<Inner>,
}

impl Updater {
    pub fn new(config: Config, notify: impl Fn() + Send + Sync + 'static) -> Self {
        let inner = Arc::new(Inner {
            config,
            shared: Mutex::new(Shared {
                state: UpdateState::Idle,
                busy: false,
                latest: None,
                staged: None,
                has_previous: false,
                previous: None,
                restart: None,
            }),
            layout: OnceLock::new(),
            http: OnceLock::new(),
            notify: Box::new(notify),
        });
        let init = inner.clone();
        let _ = std::thread::Builder::new()
            .name("updates".into())
            .spawn(move || init.init());
        Self { inner }
    }

    pub fn state(&self) -> UpdateState {
        self.inner.lock().state.clone()
    }

    pub fn current_build(&self) -> &BuildInfo {
        &self.inner.config.build
    }

    pub fn has_previous(&self) -> bool {
        self.inner.lock().has_previous
    }

    pub fn previous_build(&self) -> Option<BuildInfo> {
        self.inner.lock().previous.clone()
    }

    /// Fetches the release manifest: UpToDate, Available, or Ready if it is already staged.
    pub fn check(&self) -> Result<(), Refused> {
        self.start(UpdateState::Checking, |_| Ok(()), Inner::check)
    }

    pub fn download(&self) -> Result<(), Refused> {
        let ours = self.inner.config.build.sha.clone();
        self.start(
            UpdateState::Downloading { fraction: 0.0 },
            |s| match &s.latest {
                Some(m) if m.sha != ours => Ok(()),
                _ => Err(Refused::NoUpdate),
            },
            Inner::download,
        )
    }

    /// Swaps in the staged update. On success [`Updater::take_restart`] has the new version
    /// to start before quitting.
    pub fn install_and_restart(&self, can_install: bool) -> Result<(), Refused> {
        self.start(
            UpdateState::Installing,
            |s| match (can_install, &s.staged) {
                (false, _) => Err(Refused::RobotActive),
                (true, None) => Err(Refused::NotDownloaded),
                (true, Some(_)) => Ok(()),
            },
            Inner::install,
        )
    }

    pub fn rollback(&self, can_install: bool) -> Result<(), Refused> {
        self.start(
            UpdateState::Installing,
            |s| match (can_install, s.has_previous) {
                (false, _) => Err(Refused::RobotActive),
                (true, false) => Err(Refused::NoPrevious),
                (true, true) => Ok(()),
            },
            Inner::rollback,
        )
    }

    pub fn take_restart(&self) -> Option<Relaunch> {
        self.inner.lock().restart.take()
    }

    /// The new version is in place but could not be started; quitting and opening the app
    /// starts it.
    pub fn restart_failed(&self, message: String) {
        self.inner.finish(UpdateState::Failed { message }, |_| {});
    }

    /// The app has run long enough after an update to count it as working.
    pub fn confirm_started(&self) {
        let inner = self.inner.clone();
        let _ = std::thread::Builder::new()
            .name("updates".into())
            .spawn(move || {
                if let Some(paths) = &inner.config.paths {
                    swap::confirm_started(paths, &inner.config.build);
                }
            });
    }

    fn start(
        &self,
        state: UpdateState,
        allowed: impl FnOnce(&Shared) -> Result<(), Refused>,
        work: fn(&Inner),
    ) -> Result<(), Refused> {
        {
            let mut s = self.inner.lock();
            if s.busy {
                return Err(Refused::Busy);
            }
            if let UpdateState::Unsupported { reason } = &s.state {
                return Err(Refused::Unsupported(reason.clone()));
            }
            allowed(&s)?;
            s.busy = true;
            s.state = state;
        }
        (self.inner.notify)();
        let inner = self.inner.clone();
        let spawned = std::thread::Builder::new()
            .name("updates".into())
            .spawn(move || work(&inner));
        if spawned.is_err() {
            self.inner.finish(
                UpdateState::Failed {
                    message: "could not start the updater thread".into(),
                },
                |_| {},
            );
        }
        Ok(())
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn finish(&self, state: UpdateState, f: impl FnOnce(&mut Shared)) {
        {
            let mut s = self.lock();
            s.state = state;
            s.busy = false;
            f(&mut s);
        }
        (self.notify)();
    }

    fn http(&self) -> &Http {
        self.http.get_or_init(Http::new)
    }

    fn located(&self) -> Result<&(Layout, Paths), String> {
        self.layout
            .get_or_init(|| {
                let c = &self.config;
                if c.platform.is_none() {
                    return Err("there are no builds for this platform".into());
                }
                let paths = c
                    .paths
                    .clone()
                    .ok_or("there is no folder to keep updates in")?;
                let exe = match &c.exe {
                    Some(exe) => exe.clone(),
                    None => current_exe().ok_or("cannot tell where the app is")?,
                };
                Ok((detect(c.os, &exe, &paths)?, paths))
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    fn init(&self) {
        match self.located() {
            Err(reason) => {
                {
                    let mut s = self.lock();
                    if !s.busy {
                        s.state = UpdateState::Unsupported { reason };
                    }
                }
                (self.notify)();
            }
            Ok((layout, paths)) => {
                let staged = read_json::<BuildInfo>(&paths.staged_info())
                    .filter(|_| layout.check_tree(&paths.staged_tree()).is_ok());
                {
                    let mut s = self.lock();
                    s.staged = staged;
                    refresh_previous(&mut s, layout, paths);
                }
                (self.notify)();
                std::thread::sleep(self.config.cleanup_after);
                let claimed = {
                    let mut s = self.lock();
                    !std::mem::replace(&mut s.busy, true)
                };
                if claimed {
                    swap::clean_leftovers(layout, paths);
                    self.lock().busy = false;
                }
            }
        }
    }

    fn unsupported(&self, reason: String) {
        self.finish(UpdateState::Unsupported { reason }, |_| {});
    }

    fn check(&self) {
        let manifest = self.http().manifest(&self.config.feed_url);
        let (layout, paths) = match self.located() {
            Ok(found) => found,
            Err(reason) => return self.unsupported(reason),
        };
        let m = match manifest {
            Ok(m) => m,
            Err(message) => return self.finish(UpdateState::Failed { message }, |_| {}),
        };
        let platform = self.config.platform.as_deref().unwrap_or_default();
        let staged = read_json::<BuildInfo>(&paths.staged_info())
            .filter(|_| layout.check_tree(&paths.staged_tree()).is_ok());
        let state = if m.sha == self.config.build.sha {
            UpdateState::UpToDate
        } else if let Some(asset) = m.asset_for(platform) {
            if staged.as_ref().is_some_and(|s| s.sha == m.sha) {
                UpdateState::Ready {
                    sha: m.sha.clone(),
                    built_at: m.built_at.clone(),
                }
            } else {
                UpdateState::Available {
                    sha: m.sha.clone(),
                    built_at: m.built_at.clone(),
                    size: asset.size,
                }
            }
        } else {
            UpdateState::Failed {
                message: format!(
                    "the latest build ({}) has no download for {platform}",
                    m.short()
                ),
            }
        };
        paths.log(&format!(
            "checked: running {}, latest {} from {}",
            self.config.build.label(),
            m.short(),
            m.built_at
        ));
        self.finish(state, |s| {
            s.latest = Some(m);
            s.staged = staged;
            refresh_previous(s, layout, paths);
        });
    }

    fn download(&self) {
        let (layout, paths) = match self.located() {
            Ok(found) => found,
            Err(reason) => return self.unsupported(reason),
        };
        let Some(m) = self.lock().latest.clone() else {
            return self.finish(
                UpdateState::Failed {
                    message: "check for updates first".into(),
                },
                |_| {},
            );
        };
        match self.fetch_and_stage(&m, layout, paths) {
            Ok(staged) => {
                paths.log(&format!("downloaded {}", m.short()));
                self.finish(
                    UpdateState::Ready {
                        sha: m.sha.clone(),
                        built_at: m.built_at.clone(),
                    },
                    |s| s.staged = Some(staged),
                );
            }
            Err(message) => {
                let _ = fs::remove_dir_all(paths.staged());
                paths.log(&format!("download failed: {message}"));
                self.finish(UpdateState::Failed { message }, |s| s.staged = None);
            }
        }
    }

    fn fetch_and_stage(
        &self,
        m: &Manifest,
        layout: &Layout,
        paths: &Paths,
    ) -> Result<BuildInfo, String> {
        let platform = self.config.platform.as_deref().unwrap_or_default();
        let asset = m
            .asset_for(platform)
            .ok_or_else(|| format!("the latest build has no download for {platform}"))?
            .clone();
        self.lock().staged = None;
        let staged = paths.staged();
        if staged.exists() {
            fs::remove_dir_all(&staged)
                .map_err(|e| format!("cannot clear {}: {e}", staged.display()))?;
        }
        let part = paths.download(&asset.asset);
        let mut last = (0.0f32, Instant::now());
        let mut progress = |got: u64, of: u64| {
            let fraction = if of == 0 {
                1.0
            } else {
                (got as f64 / of as f64) as f32
            };
            if fraction - last.0 >= 0.01
                || (fraction < 1.0 && last.1.elapsed() > Duration::from_millis(250))
            {
                last = (fraction, Instant::now());
                self.lock().state = UpdateState::Downloading { fraction };
                (self.notify)();
            }
        };
        let url = asset_url(&self.config.feed_url, &asset.asset);
        let result = self
            .http()
            .download(&url, &asset, &part, &mut progress)
            .and_then(|()| {
                let unzipped = staged.join("unzipped");
                unzip::extract(&part, &unzipped)?;
                let tree = layout.tree_in(&unzipped)?;
                fs::rename(&tree, paths.staged_tree())
                    .map_err(|e| format!("cannot stage the update: {e}"))?;
                let _ = fs::remove_dir_all(&unzipped);
                if let Layout::MacBundle { .. } = layout {
                    strip_quarantine(&paths.staged_tree(), paths);
                }
                let info = BuildInfo::new(&m.sha, false, &m.built_at);
                write_json(&paths.staged_info(), &info)?;
                Ok(info)
            });
        let _ = fs::remove_file(&part);
        result
    }

    fn install(&self) {
        let (layout, paths) = match self.located() {
            Ok(found) => found,
            Err(reason) => return self.unsupported(reason),
        };
        let Some(staged) = self.lock().staged.clone() else {
            return self.finish(
                UpdateState::Failed {
                    message: "download the update first".into(),
                },
                |_| {},
            );
        };
        let build = &self.config.build;
        paths.log(&format!(
            "installing {} over {}",
            staged.short_sha(),
            build.label()
        ));
        match swap::install(layout, paths, Source::Staged, build, Some(&staged.sha)) {
            Ok(()) => self.restart(layout, paths),
            Err(e) => {
                paths.log(&format!("install failed: {e}"));
                let still = layout.check_tree(&paths.staged_tree()).is_ok();
                self.finish(
                    UpdateState::Failed {
                        message: format!("the update was not installed: {e}"),
                    },
                    |s| {
                        if !still {
                            s.staged = None;
                        }
                        refresh_previous(s, layout, paths);
                    },
                );
            }
        }
    }

    fn rollback(&self) {
        let (layout, paths) = match self.located() {
            Ok(found) => found,
            Err(reason) => return self.unsupported(reason),
        };
        let build = &self.config.build;
        paths.log(&format!("going back from {}", build.label()));
        match swap::rollback(layout, paths, build) {
            Ok(()) => self.restart(layout, paths),
            Err(e) => {
                paths.log(&format!("rollback failed: {e}"));
                self.finish(
                    UpdateState::Failed {
                        message: format!("could not go back: {e}"),
                    },
                    |s| refresh_previous(s, layout, paths),
                );
            }
        }
    }

    /// Stays busy: the app is about to quit.
    fn restart(&self, layout: &Layout, paths: &Paths) {
        let relaunch = layout.relaunch(&self.config.relaunch_args, std::process::id());
        {
            let mut s = self.lock();
            s.staged = None;
            s.restart = Some(relaunch);
            refresh_previous(&mut s, layout, paths);
        }
        (self.notify)();
    }
}

fn refresh_previous(s: &mut Shared, layout: &Layout, paths: &Paths) {
    s.has_previous = layout.has_previous(paths);
    s.previous = s
        .has_previous
        .then(|| read_json::<BuildInfo>(&paths.previous_info()))
        .flatten();
}

pub fn current_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    if cfg!(target_os = "macos") {
        Some(exe.canonicalize().unwrap_or(exe))
    } else {
        Some(exe)
    }
}

/// Our own downloads get no quarantine flag, but a copy that has one would be blocked at its
/// first start.
#[cfg(target_os = "macos")]
pub(crate) fn strip_quarantine(tree: &std::path::Path, paths: &Paths) {
    use std::process::Command;
    const XATTR: &str = "/usr/bin/xattr";
    const NAME: &str = "com.apple.quarantine";
    let found = Command::new(XATTR)
        .args(["-r", "-p", NAME])
        .arg(tree)
        .output()
        .is_ok_and(|o| !o.stdout.is_empty());
    if found {
        paths.log("removing the quarantine flag from the staged update");
        let _ = Command::new(XATTR)
            .args(["-r", "-d", NAME])
            .arg(tree)
            .status();
    }
}

#[cfg(not(target_os = "macos"))]
fn strip_quarantine(_: &std::path::Path, _: &Paths) {}
