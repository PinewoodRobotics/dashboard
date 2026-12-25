use std::ffi::OsString;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const WINDOWS_PREVIOUS: &str = "previous-version";
const WINDOWS_EXE: &str = "comp-gpui.exe";
const WINDOWS_RENDERER: &str = "comp-renderer.exe";
/// What a Windows install folder holds of ours. Anything else in it is left alone.
const WINDOWS_FILES: [&str; 6] = [
    "models",
    "dxcompiler.dll",
    "dxil.dll",
    "README.txt",
    WINDOWS_RENDERER,
    WINDOWS_EXE,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    MacOs,
    Windows,
    Other,
}

impl Os {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Os::MacOs
        } else if cfg!(windows) {
            Os::Windows
        } else {
            Os::Other
        }
    }
}

/// The updater's own folder, beside the settings: downloads, the staged update, the macOS
/// previous version, the swap journal and `update.log`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paths {
    pub updates: PathBuf,
}

impl Paths {
    pub fn new(updates: impl Into<PathBuf>) -> Self {
        Self {
            updates: updates.into(),
        }
    }

    pub fn default_dir() -> Option<Self> {
        let settings = crate::settings::default_app_settings_path()?;
        Some(Self::new(settings.parent()?.join("updates")))
    }

    pub fn download(&self, asset: &str) -> PathBuf {
        self.updates.join("download").join(format!("{asset}.part"))
    }

    pub fn staged(&self) -> PathBuf {
        self.updates.join("staged")
    }

    pub fn staged_tree(&self) -> PathBuf {
        self.staged().join("tree")
    }

    pub fn staged_info(&self) -> PathBuf {
        self.staged().join("release.json")
    }

    pub fn mac_previous(&self) -> PathBuf {
        self.updates.join("previous")
    }

    pub fn previous_info(&self) -> PathBuf {
        self.updates.join("previous.json")
    }

    pub fn journal(&self) -> PathBuf {
        self.updates.join("journal.json")
    }

    pub fn pending(&self) -> PathBuf {
        self.updates.join("pending.json")
    }

    pub fn log_file(&self) -> PathBuf {
        self.updates.join("update.log")
    }

    pub fn log(&self, line: &str) {
        eprintln!("comp-gpui: update: {line}");
        let _ = fs::create_dir_all(&self.updates);
        if let Ok(mut f) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.log_file())
        {
            let _ = writeln!(f, "{} {line}", utc_now());
        }
    }
}

/// Where this copy of the app lives, in the shape the release zip has for its platform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Layout {
    /// `PWRUP Dashboard.app`, swapped as one folder.
    MacBundle { app: PathBuf },
    /// The `PWRUP Dashboard` folder. A running exe can be renamed but not replaced, and the
    /// folder holding it cannot be renamed, so its files are swapped one by one.
    WindowsFolder { dir: PathBuf },
}

impl Layout {
    pub fn root(&self) -> PathBuf {
        match self {
            Layout::MacBundle { app } => app.parent().map(Path::to_path_buf).unwrap_or_default(),
            Layout::WindowsFolder { dir } => dir.clone(),
        }
    }

    pub fn previous_slot(&self, paths: &Paths) -> PathBuf {
        match self {
            Layout::MacBundle { .. } => paths.mac_previous(),
            Layout::WindowsFolder { dir } => dir.join(WINDOWS_PREVIOUS),
        }
    }

    pub fn has_previous(&self, paths: &Paths) -> bool {
        self.check_tree(&self.previous_slot(paths)).is_ok()
    }

    /// The folder in a fresh unzip that holds what goes into [`Layout::root`].
    pub fn tree_in(&self, unzipped: &Path) -> Result<PathBuf, String> {
        let tree = match self {
            Layout::MacBundle { .. } => unzipped.to_path_buf(),
            Layout::WindowsFolder { .. } if unzipped.join(WINDOWS_EXE).is_file() => {
                unzipped.to_path_buf()
            }
            Layout::WindowsFolder { .. } => children(unzipped)
                .into_iter()
                .find(|d| d.join(WINDOWS_EXE).is_file())
                .ok_or("the update zip has no comp-gpui.exe")?,
        };
        self.check_tree(&tree)?;
        Ok(tree)
    }

    pub fn check_tree(&self, tree: &Path) -> Result<(), String> {
        match self {
            Layout::MacBundle { .. } => check_app(&app_in(tree)?),
            Layout::WindowsFolder { .. } => {
                for name in [WINDOWS_EXE, WINDOWS_RENDERER] {
                    if !tree.join(name).is_file() {
                        return Err(format!("the update has no {name}"));
                    }
                }
                Ok(())
            }
        }
    }

    /// What to swap, relative to the root and to the incoming tree, in order: on Windows
    /// every file, the exes last, so a crash midway leaves the old exe in place.
    pub fn entries(&self, incoming: &Path) -> Vec<PathBuf> {
        match self {
            Layout::MacBundle { app } => app.file_name().map(PathBuf::from).into_iter().collect(),
            Layout::WindowsFolder { dir } => {
                let mut files = Vec::new();
                walk(incoming, Path::new(""), &mut files);
                for name in WINDOWS_FILES {
                    if dir.join(name).is_dir() {
                        walk(&dir.join(name), Path::new(name), &mut files);
                    } else if dir.join(name).exists() {
                        files.push(PathBuf::from(name));
                    }
                }
                let rank = |p: &PathBuf| match p.to_str() {
                    Some(WINDOWS_EXE) => 2,
                    Some(WINDOWS_RENDERER) => 1,
                    _ => 0,
                };
                files.sort_by(|a, b| rank(a).cmp(&rank(b)).then(a.cmp(b)));
                files.dedup();
                files
            }
        }
    }

    /// The macOS incoming tree may name its app differently from the installed one.
    pub fn name_incoming(&self, incoming: &Path) -> Result<(), String> {
        let Layout::MacBundle { app } = self else {
            return Ok(());
        };
        let found = app_in(incoming)?;
        let want = incoming.join(app.file_name().unwrap_or_default());
        if found != want {
            fs::rename(&found, &want).map_err(|e| format!("cannot rename the new app: {e}"))?;
        }
        Ok(())
    }

    pub fn relaunch(&self, args: &[OsString], pid: u32) -> Relaunch {
        let finish = OsString::from(format!("{}={pid}", super::FINISH_FLAG));
        match self {
            Layout::MacBundle { app } => {
                let mut all: Vec<OsString> = vec!["-n".into(), app.clone().into(), "--args".into()];
                all.extend(args.iter().cloned());
                all.push(finish);
                Relaunch {
                    program: PathBuf::from("/usr/bin/open"),
                    args: all,
                    wait: true,
                }
            }
            Layout::WindowsFolder { dir } => {
                let mut all = args.to_vec();
                all.push(finish);
                Relaunch {
                    program: dir.join(WINDOWS_EXE),
                    args: all,
                    wait: false,
                }
            }
        }
    }
}

/// How to start the version that was just put in place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relaunch {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// `open` returns once the app is launched; its status says whether that worked.
    pub wait: bool,
}

impl Relaunch {
    pub fn spawn(&self) -> Result<(), String> {
        let mut command = Command::new(&self.program);
        command
            .args(&self.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            const DETACHED_PROCESS: u32 = 0x8;
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x200;
            command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
        }
        let mut child = command
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", self.program.display()))?;
        if self.wait {
            let status = child.wait().map_err(|e| e.to_string())?;
            if !status.success() {
                return Err(format!("{} failed: {status}", self.program.display()));
            }
        }
        Ok(())
    }
}

/// Finds this copy's layout from its exe and checks that no part of it is missing.
pub fn detect(os: Os, exe: &Path, paths: &Paths) -> Result<Layout, String> {
    let layout = locate(os, exe, paths)?;
    match &layout {
        Layout::MacBundle { app } => check_app(app)?,
        Layout::WindowsFolder { dir } => {
            if !dir.join(WINDOWS_RENDERER).is_file() {
                return Err(format!(
                    "{WINDOWS_RENDERER} is missing beside comp-gpui.exe"
                ));
            }
        }
    }
    Ok(layout)
}

/// [`detect`] for an install that a crash may have left incomplete. A cargo build, anything
/// under a folder with a `Cargo.toml`, is never touched.
pub(crate) fn locate(os: Os, exe: &Path, paths: &Paths) -> Result<Layout, String> {
    if exe
        .ancestors()
        .skip(1)
        .any(|d| d.join("Cargo.toml").is_file())
    {
        return Err("dev build".into());
    }
    match os {
        Os::MacOs => {
            if exe.to_string_lossy().contains("/AppTranslocation/") {
                return Err(
                    "macOS runs this copy from a read-only place. Move PWRUP Dashboard.app \
                     to Applications and open it from there."
                        .into(),
                );
            }
            let app = exe
                .parent()
                .filter(|d| d.ends_with("Contents/MacOS"))
                .and_then(|d| d.parent()?.parent())
                .filter(|app| app.extension().is_some_and(|x| x == "app"))
                .ok_or("dev build")?;
            if app.starts_with(&paths.updates) {
                return Err(kept_previous());
            }
            Ok(Layout::MacBundle {
                app: app.to_path_buf(),
            })
        }
        Os::Windows => {
            let dir = exe.parent().ok_or("dev build")?;
            if dir.file_name().is_some_and(|n| n == WINDOWS_PREVIOUS)
                && dir.parent().is_some_and(|p| p.join(WINDOWS_EXE).is_file())
            {
                return Err(kept_previous());
            }
            Ok(Layout::WindowsFolder {
                dir: dir.to_path_buf(),
            })
        }
        Os::Other => Err("there are no builds for this platform".into()),
    }
}

fn kept_previous() -> String {
    "this is the kept previous version: open the installed app to update or roll back".into()
}

fn check_app(app: &Path) -> Result<(), String> {
    for part in ["Info.plist", "MacOS/comp-gpui", "MacOS/comp-renderer"] {
        if !app.join("Contents").join(part).is_file() {
            return Err(format!("the app has no Contents/{part}"));
        }
    }
    Ok(())
}

fn app_in(dir: &Path) -> Result<PathBuf, String> {
    let mut apps: Vec<PathBuf> = children(dir)
        .into_iter()
        .filter(|p| p.extension().is_some_and(|x| x == "app"))
        .collect();
    match apps.len() {
        1 => Ok(apps.remove(0)),
        0 => Err("the update has no .app".into()),
        _ => Err("the update has more than one .app".into()),
    }
}

fn children(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    found.sort();
    found
}

fn walk(dir: &Path, rel: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for e in rd.filter_map(|e| e.ok()) {
        let rel = rel.join(e.file_name());
        match e.file_type() {
            Ok(t) if t.is_dir() => walk(&e.path(), &rel, out),
            Ok(_) => out.push(rel),
            Err(_) => {}
        }
    }
}

pub(crate) fn utc_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    utc(secs)
}

pub(crate) fn utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::settings::test_dir::TestDir;

    pub(crate) fn fake_app(app: &Path, tag: &str) {
        fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        fs::create_dir_all(app.join("Contents/Resources/models")).unwrap();
        fs::write(app.join("Contents/Info.plist"), "plist").unwrap();
        fs::write(app.join("Contents/MacOS/comp-gpui"), tag).unwrap();
        fs::write(app.join("Contents/MacOS/comp-renderer"), tag).unwrap();
        fs::write(app.join("Contents/Resources/models/field.glb"), tag).unwrap();
    }

    #[test]
    fn formats_utc() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(1_766_311_200), "2025-12-21T10:00:00Z");
        assert_eq!(utc(951_782_400), "2000-02-29T00:00:00Z");
    }

    #[test]
    fn finds_a_mac_bundle() {
        let dir = TestDir::new("layout-mac");
        let paths = Paths::new(dir.path().join("data/updates"));
        let app = dir.path().join("Applications/PWRUP Dashboard.app");
        fake_app(&app, "v1");
        let exe = app.join("Contents/MacOS/comp-gpui");
        assert_eq!(
            detect(Os::MacOs, &exe, &paths),
            Ok(Layout::MacBundle { app: app.clone() })
        );
        fs::remove_file(app.join("Contents/MacOS/comp-renderer")).unwrap();
        assert!(
            detect(Os::MacOs, &exe, &paths)
                .unwrap_err()
                .contains("comp-renderer")
        );

        let loose = dir.path().join("target/release/comp-gpui");
        assert_eq!(detect(Os::MacOs, &loose, &paths), Err("dev build".into()));
        let moved = dir
            .path()
            .join("x/AppTranslocation/y/PWRUP Dashboard.app/Contents/MacOS/comp-gpui");
        assert!(
            detect(Os::MacOs, &moved, &paths)
                .unwrap_err()
                .contains("read-only")
        );
        let kept = paths.mac_previous().join("PWRUP Dashboard.app");
        fake_app(&kept, "v0");
        assert!(
            detect(Os::MacOs, &kept.join("Contents/MacOS/comp-gpui"), &paths)
                .unwrap_err()
                .contains("previous")
        );
    }

    #[test]
    fn finds_a_windows_folder() {
        let dir = TestDir::new("layout-win");
        let paths = Paths::new(dir.path().join("data/updates"));
        let install = dir.path().join("PWRUP Dashboard");
        fs::create_dir_all(&install).unwrap();
        fs::write(install.join("comp-gpui.exe"), "").unwrap();
        let exe = install.join("comp-gpui.exe");
        assert!(
            detect(Os::Windows, &exe, &paths)
                .unwrap_err()
                .contains("comp-renderer.exe")
        );
        fs::write(install.join("comp-renderer.exe"), "").unwrap();
        assert_eq!(
            detect(Os::Windows, &exe, &paths),
            Ok(Layout::WindowsFolder {
                dir: install.clone()
            })
        );
        let kept = install.join(WINDOWS_PREVIOUS);
        fs::create_dir_all(&kept).unwrap();
        assert!(
            detect(Os::Windows, &kept.join("comp-gpui.exe"), &paths)
                .unwrap_err()
                .contains("previous")
        );
        assert!(detect(Os::Other, &exe, &paths).is_err());
    }

    #[test]
    fn never_touches_a_cargo_tree() {
        let dir = TestDir::new("layout-dev");
        let paths = Paths::new(dir.path().join("updates"));
        fs::write(dir.path().join("Cargo.toml"), "[workspace]").unwrap();
        let release = dir.path().join("target/x86_64-pc-windows-msvc/release");
        fs::create_dir_all(&release).unwrap();
        fs::write(release.join("comp-renderer.exe"), "").unwrap();
        assert_eq!(
            detect(Os::Windows, &release.join("comp-gpui.exe"), &paths),
            Err("dev build".into())
        );
        let app = dir.path().join("dist/PWRUP Dashboard.app");
        fake_app(&app, "dev");
        assert_eq!(
            detect(Os::MacOs, &app.join("Contents/MacOS/comp-gpui"), &paths),
            Err("dev build".into())
        );
    }

    #[test]
    fn windows_swaps_files_with_the_exes_last() {
        let dir = TestDir::new("layout-entries");
        let install = dir.path().join("install");
        let incoming = dir.path().join("incoming");
        for (root, names) in [
            (
                &install,
                &[
                    "comp-gpui.exe",
                    "comp-renderer.exe",
                    "models/old.glb",
                    "dxil.dll",
                    "notes.txt",
                ][..],
            ),
            (
                &incoming,
                &[
                    "comp-gpui.exe",
                    "comp-renderer.exe",
                    "models/field.glb",
                    "new.dll",
                ][..],
            ),
        ] {
            for name in names {
                let p = root.join(name);
                fs::create_dir_all(p.parent().unwrap()).unwrap();
                fs::write(p, name).unwrap();
            }
        }
        fs::create_dir_all(install.join(WINDOWS_PREVIOUS)).unwrap();
        fs::write(install.join(WINDOWS_PREVIOUS).join("comp-gpui.exe"), "").unwrap();
        let layout = Layout::WindowsFolder { dir: install };
        let names: Vec<String> = layout
            .entries(&incoming)
            .iter()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .collect();
        assert_eq!(
            names,
            [
                "dxil.dll",
                "models/field.glb",
                "models/old.glb",
                "new.dll",
                "comp-renderer.exe",
                "comp-gpui.exe"
            ]
        );
    }

    #[test]
    fn relaunches_with_the_finish_flag() {
        let args: Vec<OsString> = vec!["--screen=hud".into()];
        let mac = Layout::MacBundle {
            app: PathBuf::from("/Applications/P.app"),
        };
        let r = mac.relaunch(&args, 42);
        assert_eq!(r.program, PathBuf::from("/usr/bin/open"));
        assert_eq!(
            r.args,
            [
                "-n",
                "/Applications/P.app",
                "--args",
                "--screen=hud",
                "--finish-update=42"
            ]
            .map(OsString::from)
        );
        let win = Layout::WindowsFolder {
            dir: PathBuf::from("C:/P"),
        };
        let r = win.relaunch(&args, 7);
        assert_eq!(r.program, PathBuf::from("C:/P").join("comp-gpui.exe"));
        assert_eq!(
            r.args,
            ["--screen=hud", "--finish-update=7"].map(OsString::from)
        );
        assert_eq!(
            super::super::relaunch_args(
                ["--screen=hud", "--finish-update=3", "--mute"].map(OsString::from)
            ),
            ["--screen=hud", "--mute"].map(OsString::from)
        );
    }
}
