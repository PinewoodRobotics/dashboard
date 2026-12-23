use std::ffi::OsString;
use std::fs;
use std::io::{self, BufReader, BufWriter};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context as _, Result, bail};
use protocol::{ToHost, ToProducer};

#[cfg(not(windows))]
const DEFAULT_GODOT_BIN: &str = "/opt/homebrew/bin/godot";
#[cfg(windows)]
const DEFAULT_GODOT_BIN: &str = "godot";
#[cfg(not(windows))]
const BRIDGE_LIB: &str = "libgodot_bridge.dylib";
#[cfg(windows)]
const BRIDGE_LIB: &str = "godot_bridge.dll";
#[cfg(target_os = "macos")]
const LAUNCH_HOOK_LIB: Option<&str> = Some("libgodot_launch_hook.dylib");
#[cfg(not(target_os = "macos"))]
const LAUNCH_HOOK_LIB: Option<&str> = None;
#[cfg(not(windows))]
const BEVY_BIN: &str = "comp-renderer";
#[cfg(windows)]
const BEVY_BIN: &str = "comp-renderer.exe";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// The child process that renders the views. Both speak the same protocol.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Renderer {
    Godot,
    /// `crates/renderer`, built next to the host.
    Bevy,
}

impl Renderer {
    pub fn parse(name: &str) -> Result<Self> {
        match name {
            "godot" => Ok(Self::Godot),
            "bevy" => Ok(Self::Bevy),
            other => bail!("unknown renderer {other}; use godot or bevy"),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Godot => "Godot",
            Self::Bevy => "comp-renderer",
        }
    }
}

pub struct GodotConfig {
    pub renderer: Renderer,
    pub binary: PathBuf,
    pub project: PathBuf,
    /// Where the bridge and launch hook dylibs were built: the host's own target profile dir.
    pub lib_dir: PathBuf,
    pub robot_glb: PathBuf,
    /// A lighter robot for Bevy's heads-up scene while its camera is not close.
    pub robot_far_glb: Option<PathBuf>,
    pub field_glb: PathBuf,
    pub extra_args: Vec<String>,
}

impl GodotConfig {
    pub fn from_env() -> Self {
        let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let lib_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
            .unwrap_or_default();
        let env_path = |key: &str, fallback: PathBuf| {
            std::env::var_os(key).map(PathBuf::from).unwrap_or(fallback)
        };
        Self {
            renderer: Renderer::Godot,
            binary: env_path("GODOT_BIN", PathBuf::from(DEFAULT_GODOT_BIN)),
            project: app.join("godot"),
            lib_dir,
            robot_glb: env_path("PWRUP_ROBOT_GLB", app.join("models/Robot-Full.glb")),
            robot_far_glb: None,
            field_glb: env_path(
                "PWRUP_FIELD_GLB",
                app.join("../comp/cad-assets/field-2026.glb"),
            ),
            extra_args: std::env::var("PWRUP_GODOT_ARGS")
                .map(|args| args.split_whitespace().map(str::to_string).collect())
                .unwrap_or_default(),
        }
    }

    /// comp-renderer with the lighter models: a packaged build's `models` folder first, then
    /// `models/light`, or comp-godot's originals if neither is there or `PWRUP_MODELS=original`.
    /// `PWRUP_ROBOT_GLB`, `PWRUP_ROBOT_DRIVE_GLB` and `PWRUP_FIELD_GLB` still win.
    pub fn heads_up_from_env() -> Self {
        let config = Self::from_env();
        let models = HeadsUpModels::find(
            |key| std::env::var_os(key),
            &bundled_model_dirs(&config.lib_dir),
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
        );
        Self {
            renderer: Renderer::Bevy,
            robot_glb: models.robot,
            robot_far_glb: models.robot_far,
            field_glb: models.field,
            ..config
        }
    }

    fn command(&self, port: u16) -> Command {
        let mut command = match self.renderer {
            Renderer::Godot => self.godot_command(),
            Renderer::Bevy => Command::new(self.lib_dir.join(BEVY_BIN)),
        };
        command
            .args(["--port", &port.to_string()])
            .arg("--robot")
            .arg(&self.robot_glb)
            .arg("--field")
            .arg(&self.field_glb);
        if let Some(far) = &self.robot_far_glb {
            command.arg("--robot-far").arg(far);
        }
        command.args(&self.extra_args);
        #[cfg(windows)]
        hide_console(&mut command);
        command
    }

    fn godot_command(&self) -> Command {
        let mut command = Command::new(&self.binary);
        command
            .args(
                std::env::var("GODOT_ARGS")
                    .unwrap_or_default()
                    .split_whitespace(),
            )
            .arg("--path")
            .arg(&self.project)
            .arg("--");
        if let Some(hook) = LAUNCH_HOOK_LIB.map(|name| self.project.join("bin").join(name))
            && hook.exists()
        {
            command.env("DYLD_INSERT_LIBRARIES", hook);
        }
        command
    }
}

/// A console child of a host without a console would open a console window of its own.
#[cfg(windows)]
fn hide_console(command: &mut Command) {
    use std::os::windows::process::CommandExt as _;
    use windows::Win32::System::{Console::GetConsoleWindow, Threading::CREATE_NO_WINDOW};
    if unsafe { GetConsoleWindow() }.0.is_null() {
        command.creation_flags(CREATE_NO_WINDOW.0);
    }
}

/// Where a packaged build keeps the light set: beside the executable, or in the app bundle's
/// `Contents/Resources`.
fn bundled_model_dirs(exe_dir: &Path) -> [PathBuf; 2] {
    [exe_dir.join("models"), exe_dir.join("../Resources/models")]
}

#[derive(Debug, PartialEq)]
struct HeadsUpModels {
    robot: PathBuf,
    robot_far: Option<PathBuf>,
    field: PathBuf,
}

impl HeadsUpModels {
    const LIGHT: [&str; 3] = ["robot-close.glb", "robot-drive.glb", "field.glb"];

    fn find(env: impl Fn(&str) -> Option<OsString>, bundled: &[PathBuf], app: &Path) -> Self {
        let wants_original = env("PWRUP_MODELS").is_some_and(|v| v == "original");
        let light_dirs = bundled.iter().cloned().chain([app.join("models/light")]);
        let light = light_dirs
            .filter(|_| !wants_original)
            .map(|dir| Self::LIGHT.map(|name| dir.join(name)))
            .find(|set| set.iter().all(|path| path.exists()))
            .map(|[close, drive, field]| (close, Some(drive), field));
        let merged = || {
            let set = ["robot.glb", "field.glb"]
                .map(|name| app.join("../comp-godot/assets/models").join(name));
            set.iter().all(|path| path.exists()).then(|| {
                let [robot, field] = set;
                (robot, None, field)
            })
        };
        let (mut robot, mut robot_far, mut field) = light.or_else(merged).unwrap_or_else(|| {
            (
                app.join("models/Robot-Full.glb"),
                None,
                app.join("../comp/cad-assets/field-2026.glb"),
            )
        });
        if let Some(path) = env("PWRUP_ROBOT_GLB") {
            robot = path.into();
            robot_far = None;
        }
        if let Some(path) = env("PWRUP_ROBOT_DRIVE_GLB") {
            robot_far = Some(path.into());
        }
        if let Some(path) = env("PWRUP_FIELD_GLB") {
            field = path.into();
        }
        Self {
            robot,
            robot_far,
            field,
        }
    }
}

pub enum GodotEvent {
    Connected { pid: u32 },
    Message(ToHost),
    Exited { pid: u32, status: String },
    Failed(String),
}

/// Write half of the current Godot connection; sends are dropped while Godot is down.
#[derive(Clone, Default)]
pub struct ProducerLink(Arc<Mutex<Option<BufWriter<TcpStream>>>>);

impl ProducerLink {
    pub fn send(&self, message: &ToProducer) {
        let mut writer = self.0.lock().unwrap();
        if let Some(w) = writer.as_mut()
            && protocol::write_message(w, message).is_err()
        {
            *writer = None;
        }
    }

    pub fn is_connected(&self) -> bool {
        self.0.lock().unwrap().is_some()
    }

    fn set(&self, writer: Option<BufWriter<TcpStream>>) {
        *self.0.lock().unwrap() = writer;
    }
}

/// Keeps one Godot child alive: spawns it, forwards its messages, and respawns it whenever it
/// exits or its connection drops. Dropping the supervisor kills the child.
pub struct GodotSupervisor {
    link: ProducerLink,
    child: Arc<Mutex<Option<Child>>>,
    shutdown: Arc<AtomicBool>,
}

impl GodotSupervisor {
    pub fn start(config: GodotConfig) -> Result<(Self, async_channel::Receiver<GodotEvent>)> {
        if config.renderer == Renderer::Godot {
            prepare_project(&config)?;
        }
        let (tx, rx) = async_channel::unbounded();
        let supervisor = Self {
            link: ProducerLink::default(),
            child: Arc::new(Mutex::new(None)),
            shutdown: Arc::new(AtomicBool::new(false)),
        };
        let link = supervisor.link.clone();
        let child = supervisor.child.clone();
        let shutdown = supervisor.shutdown.clone();
        std::thread::Builder::new()
            .name("godot-supervisor".into())
            .spawn(move || {
                favor_this_thread();
                supervise(config, link, child, shutdown, tx)
            })?;
        Ok((supervisor, rx))
    }

    pub fn link(&self) -> ProducerLink {
        self.link.clone()
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.lock().unwrap().as_ref().map(Child::id)
    }
}

impl Drop for GodotSupervisor {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(mut child) = self.child.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// For the threads a 3D frame passes through on its way to the screen, which a busy CPU, such as
/// the simulator's, would otherwise take turns with.
pub fn favor_this_thread() {
    #[cfg(target_os = "macos")]
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0);
    }
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
        };
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }
}

fn supervise(
    config: GodotConfig,
    link: ProducerLink,
    child_slot: Arc<Mutex<Option<Child>>>,
    shutdown: Arc<AtomicBool>,
    tx: async_channel::Sender<GodotEvent>,
) {
    let mut quick_failures = 0u32;
    while !shutdown.load(Ordering::SeqCst) {
        let started = Instant::now();
        match run_once(&config, &link, &child_slot, &shutdown, &tx) {
            Ok((pid, status)) => {
                let _ = tx.send_blocking(GodotEvent::Exited { pid, status });
            }
            Err(error) => {
                let _ = tx.send_blocking(GodotEvent::Failed(format!("{error:#}")));
            }
        }
        link.set(None);
        if tx.is_closed() {
            break;
        }
        quick_failures = if started.elapsed() < Duration::from_secs(5) {
            quick_failures + 1
        } else {
            0
        };
        std::thread::sleep(Duration::from_millis(
            250 * u64::from(quick_failures.min(20)),
        ));
    }
}

fn run_once(
    config: &GodotConfig,
    link: &ProducerLink,
    child_slot: &Mutex<Option<Child>>,
    shutdown: &AtomicBool,
    tx: &async_channel::Sender<GodotEvent>,
) -> Result<(u32, String)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let mut command = config.command(port);
    let child = command
        .spawn()
        .with_context(|| format!("spawning {}", command.get_program().display()))?;
    let pid = child.id();
    *child_slot.lock().unwrap() = Some(child);
    if shutdown.load(Ordering::SeqCst) {
        kill(child_slot);
    }

    let stream = accept_from_child(&listener, child_slot, config.renderer.name());
    let stream = match stream {
        Ok(stream) => stream,
        Err(error) => {
            kill(child_slot);
            return Err(error);
        }
    };
    let _ = stream.set_nodelay(true);
    link.set(Some(BufWriter::new(stream.try_clone()?)));
    let _ = tx.send_blocking(GodotEvent::Connected { pid });
    let mut reader = BufReader::new(stream);
    while let Ok(Some(message)) = protocol::read_message::<ToHost>(&mut reader) {
        if tx.send_blocking(GodotEvent::Message(message)).is_err() {
            break;
        }
    }
    link.set(None);
    let status = kill(child_slot);
    Ok((pid, status))
}

fn accept_from_child(
    listener: &TcpListener,
    child_slot: &Mutex<Option<Child>>,
    name: &str,
) -> Result<TcpStream> {
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false)?;
                return Ok(stream);
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            Err(error) => return Err(error.into()),
        }
        if let Some(child) = child_slot.lock().unwrap().as_mut()
            && let Some(status) = child.try_wait()?
        {
            bail!("{name} exited before connecting: {status}");
        }
        if Instant::now() > deadline {
            bail!("{name} did not connect within {CONNECT_TIMEOUT:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn kill(child_slot: &Mutex<Option<Child>>) -> String {
    let Some(mut child) = child_slot.lock().unwrap().take() else {
        return "already reaped".into();
    };
    let status = match child.try_wait() {
        Ok(Some(status)) => status,
        _ => {
            let _ = child.kill();
            match child.wait() {
                Ok(status) => status,
                Err(error) => return error.to_string(),
            }
        }
    };
    status.to_string()
}

/// Copies the bridge and launch hook built alongside this host into the Godot project, so a
/// debug host runs the debug bridge and a release host the release one, and runs Godot's import
/// pass when the project's scripts are newer than its class cache.
fn prepare_project(config: &GodotConfig) -> Result<()> {
    let bin = config.project.join("bin");
    fs::create_dir_all(&bin)?;
    for name in std::iter::once(BRIDGE_LIB).chain(LAUNCH_HOOK_LIB) {
        let source = config.lib_dir.join(name);
        if !source.exists() {
            bail!(
                "{} is missing; build it with the host's profile, e.g. \
                 `cargo build --release -p godot-bridge -p godot-launch-hook`",
                source.display()
            );
        }
        copy_if_changed(&source, &bin.join(name))?;
    }

    let cache = config.project.join(".godot/global_script_class_cache.cfg");
    let needs_import = !config.project.join(".godot/extension_list.cfg").exists()
        || newest_source_mtime(&config.project)? > mtime(&cache).unwrap_or(SystemTime::UNIX_EPOCH);
    if needs_import {
        let import = || {
            Command::new(&config.binary)
                .args(["--headless", "--import", "--path"])
                .arg(&config.project)
                .status()
                .context("running the Godot import pass")
        };
        // Godot 4.7.2 crashes (SIGSEGV while loading the editor layout) on the first import of a
        // project without a .godot directory; the second pass completes.
        let mut status = import()?;
        if !status.success() {
            eprintln!("host: Godot import pass failed ({status}); retrying once");
            status = import()?;
        }
        if !status.success() {
            bail!("Godot import pass failed: {status}");
        }
        // Godot leaves an unchanged cache untouched, which would rerun the import every launch.
        if let Ok(file) = fs::File::options().append(true).open(&cache) {
            let _ = file.set_modified(SystemTime::now());
        }
    }
    Ok(())
}

fn copy_if_changed(source: &Path, dest: &Path) -> Result<()> {
    let same = match (fs::metadata(source), fs::metadata(dest)) {
        (Ok(a), Ok(b)) => a.len() == b.len() && a.modified().ok() <= b.modified().ok(),
        _ => false,
    };
    if same {
        return Ok(());
    }
    // A running Godot may have the old copy mapped; replacing the directory entry leaves its
    // inode intact where overwriting in place would not.
    let mut temp = OsString::from(dest.as_os_str());
    temp.push(".tmp");
    let temp = PathBuf::from(temp);
    fs::copy(source, &temp).with_context(|| format!("copying {}", source.display()))?;
    fs::rename(&temp, dest)?;
    Ok(())
}

fn mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn newest_source_mtime(dir: &Path) -> Result<SystemTime> {
    let mut newest = SystemTime::UNIX_EPOCH;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') || name == "bin" {
            continue;
        }
        if entry.file_type()?.is_dir() {
            newest = newest.max(newest_source_mtime(&path)?);
        } else if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("gd" | "gdshader" | "gdshaderinc" | "tscn" | "godot" | "gdextension")
        ) {
            newest = newest.max(mtime(&path).unwrap_or(SystemTime::UNIX_EPOCH));
        }
    }
    Ok(newest)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    struct Tree(PathBuf);

    impl Tree {
        fn new(name: &str) -> Self {
            let root =
                std::env::temp_dir().join(format!("host-models-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(root.join("app")).unwrap();
            fs::create_dir_all(root.join("bundle/MacOS")).unwrap();
            Self(root)
        }

        fn touch(&self, files: &[impl AsRef<Path>]) {
            for file in files {
                let path = self.0.join(file);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, b"").unwrap();
            }
        }

        fn light(&self, dir: &str) {
            self.touch(&HeadsUpModels::LIGHT.map(|name| format!("{dir}/{name}")));
        }

        fn find(&self, env: &[(&str, &str)]) -> HeadsUpModels {
            let env: HashMap<String, OsString> = env
                .iter()
                .map(|(k, v)| (k.to_string(), OsString::from(v)))
                .collect();
            let bundled = bundled_model_dirs(&self.0.join("bundle/MacOS"));
            HeadsUpModels::find(|key| env.get(key).cloned(), &bundled, &self.0.join("app"))
        }

        fn path(&self, path: &str) -> PathBuf {
            self.0.join(path)
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_bundle_beats_the_developer_models() {
        let tree = Tree::new("bundle");
        tree.light("bundle/Resources/models");
        tree.light("app/models/light");
        let found = tree.find(&[]);
        assert_eq!(
            found.robot,
            tree.path("bundle/MacOS/../Resources/models/robot-close.glb")
        );
        assert_eq!(
            found.robot_far,
            Some(tree.path("bundle/MacOS/../Resources/models/robot-drive.glb"))
        );
        assert_eq!(
            found.field,
            tree.path("bundle/MacOS/../Resources/models/field.glb")
        );

        tree.light("bundle/MacOS/models");
        assert_eq!(
            tree.find(&[]).field,
            tree.path("bundle/MacOS/models/field.glb")
        );
    }

    #[test]
    fn an_incomplete_bundle_falls_back_to_the_developer_models() {
        let tree = Tree::new("incomplete");
        tree.touch(&["bundle/MacOS/models/field.glb"]);
        tree.light("app/models/light");
        assert_eq!(
            tree.find(&[]).field,
            tree.path("app/models/light/field.glb")
        );
    }

    #[test]
    fn original_skips_every_light_set() {
        let tree = Tree::new("original");
        tree.light("bundle/MacOS/models");
        tree.touch(&[
            "comp-godot/assets/models/robot.glb",
            "comp-godot/assets/models/field.glb",
        ]);
        let found = tree.find(&[("PWRUP_MODELS", "original")]);
        assert_eq!(
            found.robot,
            tree.path("app/../comp-godot/assets/models/robot.glb")
        );
        assert_eq!(found.robot_far, None);
    }

    #[test]
    fn variables_win_per_file() {
        let tree = Tree::new("variables");
        tree.light("bundle/MacOS/models");
        let found = tree.find(&[("PWRUP_ROBOT_GLB", "/r.glb")]);
        assert_eq!(found.robot, PathBuf::from("/r.glb"));
        assert_eq!(found.robot_far, None);
        assert_eq!(found.field, tree.path("bundle/MacOS/models/field.glb"));

        let found = tree.find(&[
            ("PWRUP_ROBOT_DRIVE_GLB", "/d.glb"),
            ("PWRUP_FIELD_GLB", "/f.glb"),
        ]);
        assert_eq!(
            found.robot,
            tree.path("bundle/MacOS/models/robot-close.glb")
        );
        assert_eq!(found.robot_far, Some(PathBuf::from("/d.glb")));
        assert_eq!(found.field, PathBuf::from("/f.glb"));
    }

    #[test]
    fn nothing_found_names_the_missing_defaults() {
        let tree = Tree::new("nothing");
        let found = tree.find(&[]);
        assert_eq!(found.robot, tree.path("app/models/Robot-Full.glb"));
        assert!(!found.robot.exists());
    }
}
