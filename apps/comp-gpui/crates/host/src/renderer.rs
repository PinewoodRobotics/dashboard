use std::ffi::OsString;
use std::io::{self, BufReader, BufWriter};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use protocol::{ToHost, ToProducer};

#[cfg(not(windows))]
const BINARY: &str = "comp-renderer";
#[cfg(windows)]
const BINARY: &str = "comp-renderer.exe";
pub const NAME: &str = "comp-renderer";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

pub struct RendererConfig {
    /// Built or packaged next to the host.
    pub binary: PathBuf,
    pub robot_glb: PathBuf,
    /// A lighter robot for the heads-up scene while its camera is not close.
    pub robot_far_glb: Option<PathBuf>,
    pub field_glb: PathBuf,
    pub extra_args: Vec<String>,
}

impl RendererConfig {
    /// The models of a packaged build's `models` folder first, then `models/light`.
    /// `PWRUP_ROBOT_GLB`, `PWRUP_ROBOT_DRIVE_GLB` and `PWRUP_FIELD_GLB` still win.
    pub fn from_env() -> Self {
        let bin_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
            .unwrap_or_default();
        let models = Models::find(
            |key| std::env::var_os(key),
            &bundled_model_dirs(&bin_dir),
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
        );
        Self {
            binary: bin_dir.join(BINARY),
            robot_glb: models.robot,
            robot_far_glb: models.robot_far,
            field_glb: models.field,
            extra_args: std::env::var("PWRUP_RENDERER_ARGS")
                .map(|args| args.split_whitespace().map(str::to_string).collect())
                .unwrap_or_default(),
        }
    }

    fn command(&self, port: u16) -> Command {
        let mut command = Command::new(&self.binary);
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
struct Models {
    robot: PathBuf,
    robot_far: Option<PathBuf>,
    field: PathBuf,
}

impl Models {
    const LIGHT: [&str; 3] = ["robot-close.glb", "robot-drive.glb", "field.glb"];

    fn find(env: impl Fn(&str) -> Option<OsString>, bundled: &[PathBuf], app: &Path) -> Self {
        let developer = app.join("models/light");
        let set = |dir: &Path| Self::LIGHT.map(|name| dir.join(name));
        let [mut robot, drive, mut field] = bundled
            .iter()
            .map(|dir| set(dir))
            .find(|set| set.iter().all(|path| path.exists()))
            .unwrap_or_else(|| set(&developer));
        let mut robot_far = Some(drive);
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

pub enum RendererEvent {
    Connected { pid: u32 },
    Message(ToHost),
    Exited { pid: u32, status: String },
    Failed(String),
}

/// Write half of the current renderer connection; sends are dropped while it is down.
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

#[cfg(test)]
impl ProducerLink {
    /// What a newly started process would read. Replaces the one before.
    pub fn connect(&self) -> BufReader<TcpStream> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let process = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        self.set(Some(BufWriter::new(listener.accept().unwrap().0)));
        BufReader::new(process)
    }

    pub fn disconnect(&self) {
        self.set(None);
    }
}

/// Keeps one renderer child alive: spawns it, forwards its messages, and respawns it whenever it
/// exits or its connection drops. Dropping the supervisor kills the child.
pub struct RendererSupervisor {
    link: ProducerLink,
    child: Arc<Mutex<Option<Child>>>,
    shutdown: Arc<AtomicBool>,
}

impl RendererSupervisor {
    pub fn start(config: RendererConfig) -> Result<(Self, async_channel::Receiver<RendererEvent>)> {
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
            .name("renderer-supervisor".into())
            .spawn(move || {
                favor_this_thread();
                supervise(config, link, child, shutdown, tx)
            })?;
        Ok((supervisor, rx))
    }

    #[cfg(test)]
    pub fn without_a_process() -> Self {
        Self {
            link: ProducerLink::default(),
            child: Arc::default(),
            shutdown: Arc::default(),
        }
    }

    pub fn link(&self) -> ProducerLink {
        self.link.clone()
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.lock().unwrap().as_ref().map(Child::id)
    }
}

impl Drop for RendererSupervisor {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(mut child) = self.child.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// For the threads a 3D frame passes through on its way to the screen, which a busy CPU, such as
/// the simulator's, would otherwise take turns with. Not on Windows, where they could take the
/// CPU from FRC Driver Station.
fn favor_this_thread() {
    #[cfg(target_os = "macos")]
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0);
    }
}

fn supervise(
    config: RendererConfig,
    link: ProducerLink,
    child_slot: Arc<Mutex<Option<Child>>>,
    shutdown: Arc<AtomicBool>,
    tx: async_channel::Sender<RendererEvent>,
) {
    let mut quick_failures = 0u32;
    while !shutdown.load(Ordering::SeqCst) {
        let started = Instant::now();
        match run_once(&config, &link, &child_slot, &shutdown, &tx) {
            Ok((pid, status)) => {
                let _ = tx.send_blocking(RendererEvent::Exited { pid, status });
            }
            Err(error) => {
                let _ = tx.send_blocking(RendererEvent::Failed(format!("{error:#}")));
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
    config: &RendererConfig,
    link: &ProducerLink,
    child_slot: &Mutex<Option<Child>>,
    shutdown: &AtomicBool,
    tx: &async_channel::Sender<RendererEvent>,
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

    let stream = accept_from_child(&listener, child_slot);
    let stream = match stream {
        Ok(stream) => stream,
        Err(error) => {
            kill(child_slot);
            return Err(error);
        }
    };
    let _ = stream.set_nodelay(true);
    link.set(Some(BufWriter::new(stream.try_clone()?)));
    let _ = tx.send_blocking(RendererEvent::Connected { pid });
    let mut reader = BufReader::new(stream);
    while let Ok(Some(message)) = protocol::read_message::<ToHost>(&mut reader) {
        if tx.send_blocking(RendererEvent::Message(message)).is_err() {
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
            bail!("{NAME} exited before connecting: {status}");
        }
        if Instant::now() > deadline {
            bail!("{NAME} did not connect within {CONNECT_TIMEOUT:?}");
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

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::fs;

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
            self.touch(&Models::LIGHT.map(|name| format!("{dir}/{name}")));
        }

        fn find(&self, env: &[(&str, &str)]) -> Models {
            let env: HashMap<String, OsString> = env
                .iter()
                .map(|(k, v)| (k.to_string(), OsString::from(v)))
                .collect();
            let bundled = bundled_model_dirs(&self.0.join("bundle/MacOS"));
            Models::find(|key| env.get(key).cloned(), &bundled, &self.0.join("app"))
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
        assert_eq!(found.robot, tree.path("app/models/light/robot-close.glb"));
        assert!(!found.robot.exists());
    }
}
