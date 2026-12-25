//! Puts a version in place with renames only, writing a journal first, so a failure or a crash
//! at any point can be undone to the version that ran before.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::build_info::BuildInfo;
use super::layout::{Layout, Os, Paths, Relaunch, detect, locate};

const INCOMING: &str = ".pwrup-update-incoming";
const DISPLACED: &str = ".pwrup-update-displaced";
const TRASH: &str = ".pwrup-trash-";
/// Starts of a fresh update that never ran long enough to confirm it; the next start rolls back.
const UNCONFIRMED_STARTS: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Phase {
    Preparing,
    Swapping,
    Swapped,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Entry {
    path: PathBuf,
    had_old: bool,
    has_new: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Journal {
    phase: Phase,
    root: PathBuf,
    incoming: PathBuf,
    incoming_from: Option<PathBuf>,
    displaced: PathBuf,
    previous_slot: PathBuf,
    trashed: Option<(PathBuf, PathBuf)>,
    entries: Vec<Entry>,
    displaced_build: BuildInfo,
    installed_sha: Option<String>,
    cleanup: Vec<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Staged,
    Previous,
}

/// Swaps the staged update or the kept previous version in for the running one, which becomes
/// the kept previous version. `installed_sha` arms the start check for a fresh update.
pub(crate) fn install(
    layout: &Layout,
    paths: &Paths,
    source: Source,
    current: &BuildInfo,
    installed_sha: Option<&str>,
) -> Result<(), String> {
    if paths.journal().exists() {
        recover(paths)?;
    }
    let root = layout.root();
    let slot = layout.previous_slot(paths);
    let from = match source {
        Source::Staged => paths.staged_tree(),
        Source::Previous => slot.clone(),
    };
    layout.check_tree(&from)?;
    let incoming = root.join(INCOMING);
    let displaced = match layout {
        Layout::WindowsFolder { .. } => slot.clone(),
        Layout::MacBundle { .. } => root.join(DISPLACED),
    };
    for leftover in [&incoming, &root.join(DISPLACED)] {
        if leftover.exists() {
            fs::remove_dir_all(leftover).map_err(|e| io_err("cannot clear", leftover, e))?;
        }
    }
    fs::create_dir_all(&paths.updates).map_err(|e| io_err("cannot create", &paths.updates, e))?;
    let mut j = Journal {
        phase: Phase::Preparing,
        root: root.clone(),
        incoming: incoming.clone(),
        incoming_from: None,
        displaced: displaced.clone(),
        previous_slot: slot.clone(),
        trashed: None,
        entries: Vec::new(),
        displaced_build: current.clone(),
        installed_sha: installed_sha.map(str::to_owned),
        cleanup: match source {
            Source::Staged => vec![paths.staged()],
            Source::Previous => Vec::new(),
        },
    };
    write_journal(paths, &j)?;
    let result = prepare_and_swap(layout, paths, &mut j, &from);
    match result {
        Ok(()) => {
            if let Err(e) = finalize(&mut j, paths) {
                paths.log(&format!("the next start finishes the update: {e}"));
            }
            Ok(())
        }
        Err(e) => {
            if undo(&j) {
                let _ = fs::remove_file(paths.journal());
            } else {
                paths.log("could not undo every step; the next start tries again");
            }
            Err(e)
        }
    }
}

fn prepare_and_swap(
    layout: &Layout,
    paths: &Paths,
    j: &mut Journal,
    from: &Path,
) -> Result<(), String> {
    match rename(from, &j.incoming) {
        Ok(()) => j.incoming_from = Some(from.to_path_buf()),
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            copy_tree(from, &j.incoming).map_err(|e| io_err("cannot copy", from, e))?
        }
        Err(e) => return Err(io_err("cannot move the new version to", &j.root, e)),
    }
    write_journal(paths, j)?;
    layout.name_incoming(&j.incoming)?;
    if j.displaced == j.previous_slot && j.previous_slot.exists() {
        let trash = trash_path(&j.root);
        rename(&j.previous_slot, &trash)
            .map_err(|e| io_err("cannot set aside", &j.previous_slot, e))?;
        j.trashed = Some((trash, j.previous_slot.clone()));
        write_journal(paths, j)?;
    }
    fs::create_dir_all(&j.displaced).map_err(|e| io_err("cannot create", &j.displaced, e))?;
    j.entries = layout
        .entries(&j.incoming)
        .into_iter()
        .map(|path| Entry {
            had_old: j.root.join(&path).exists(),
            has_new: j.incoming.join(&path).exists(),
            path,
        })
        .collect();
    j.phase = Phase::Swapping;
    write_journal(paths, j)?;
    for e in &j.entries {
        if e.had_old {
            move_into(&j.root.join(&e.path), &j.displaced.join(&e.path))?;
        }
        if e.has_new {
            move_into(&j.incoming.join(&e.path), &j.root.join(&e.path))?;
        }
    }
    Ok(())
}

/// Puts every entry back. True when nothing is left to undo.
fn undo(j: &Journal) -> bool {
    let mut clean = true;
    let mut put = |from: &Path, to: &Path| {
        if let Err(e) = move_into(from, to) {
            eprintln!("comp-gpui: update: undo: {e}");
            clean = false;
        }
    };
    for e in j.entries.iter().rev() {
        let (root, incoming, displaced) = (
            j.root.join(&e.path),
            j.incoming.join(&e.path),
            j.displaced.join(&e.path),
        );
        if e.has_new && root.exists() && !incoming.exists() {
            put(&root, &incoming);
        }
        if e.had_old && displaced.exists() && !root.exists() {
            put(&displaced, &root);
        }
    }
    if !clean {
        return false;
    }
    if j.displaced.exists() && !prune(&j.displaced) {
        return false;
    }
    if let Some((trash, original)) = &j.trashed
        && trash.exists()
        && !original.exists()
        && rename(trash, original).is_err()
    {
        return false;
    }
    match &j.incoming_from {
        Some(from) if j.incoming.exists() && !from.exists() => rename(&j.incoming, from).is_ok(),
        Some(_) => true,
        None => !j.incoming.exists() || fs::remove_dir_all(&j.incoming).is_ok(),
    }
}

fn fully_swapped(j: &Journal) -> bool {
    j.phase == Phase::Swapped
        || (j.phase == Phase::Swapping
            && !j.entries.is_empty()
            && j.entries.iter().all(|e| {
                (!e.has_new
                    || (j.root.join(&e.path).exists() && !j.incoming.join(&e.path).exists()))
                    && (!e.had_old || j.displaced.join(&e.path).exists())
            }))
}

fn finalize(j: &mut Journal, paths: &Paths) -> Result<(), String> {
    // Once `displaced` is gone, a journal still at `Swapping` would undo the new version away.
    j.phase = Phase::Swapped;
    write_journal(paths, j)?;
    if j.displaced != j.previous_slot && j.displaced.exists() {
        if j.previous_slot.exists() && fs::remove_dir_all(&j.previous_slot).is_err() {
            let _ = rename(&j.previous_slot, &trash_path(&paths.updates));
        }
        if let Err(e) = move_dir(&j.displaced, &j.previous_slot) {
            paths.log(&format!("could not keep the previous version: {e}"));
        }
    }
    if let Some((trash, _)) = &j.trashed {
        let _ = fs::remove_dir_all(trash);
    }
    let _ = fs::remove_dir_all(&j.incoming);
    for path in &j.cleanup {
        let _ = fs::remove_dir_all(path);
    }
    let _ = write_json(&paths.previous_info(), &j.displaced_build);
    match &j.installed_sha {
        Some(sha) => {
            let _ = write_json(
                &paths.pending(),
                &Pending {
                    sha: sha.clone(),
                    starts: 0,
                },
            );
        }
        None => {
            let _ = fs::remove_file(paths.pending());
        }
    }
    let _ = fs::remove_file(paths.journal());
    Ok(())
}

/// Finishes or undoes a swap that a crash cut short.
pub(crate) fn recover(paths: &Paths) -> Result<(), String> {
    let text = fs::read_to_string(paths.journal())
        .map_err(|e| io_err("cannot read", &paths.journal(), e))?;
    let Ok(mut j) = serde_json::from_str::<Journal>(&text) else {
        paths.log("dropping an unreadable swap journal");
        let _ = fs::remove_file(paths.journal());
        return Ok(());
    };
    if fully_swapped(&j) {
        paths.log("finishing an update that was cut short");
        finalize(&mut j, paths)
    } else if undo(&j) {
        paths.log("undid an update that was cut short");
        let _ = fs::remove_file(paths.journal());
        Ok(())
    } else {
        Err("an earlier update was cut short and could not be undone; see update.log".into())
    }
}

pub fn rollback(layout: &Layout, paths: &Paths, current: &BuildInfo) -> Result<(), String> {
    install(layout, paths, Source::Previous, current, None)
}

#[derive(Debug, Serialize, Deserialize)]
struct Pending {
    sha: String,
    starts: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Startup {
    Continue,
    /// The update kept failing to start, so the previous version is back: start it and exit.
    Relaunch(Relaunch),
}

/// Runs first thing in `main`. Without a journal or a fresh update it only checks that two
/// files are missing.
pub fn startup(
    os: Os,
    exe: impl FnOnce() -> Option<PathBuf>,
    paths: &Paths,
    build: &BuildInfo,
    args: &[OsString],
) -> Startup {
    let (journal, pending) = (paths.journal(), paths.pending());
    if !journal.exists() && !pending.exists() {
        return Startup::Continue;
    }
    let Some(exe) = exe() else {
        return Startup::Continue;
    };
    let Ok(layout) = locate(os, &exe, paths) else {
        return Startup::Continue;
    };
    if journal.exists() {
        let ours = fs::read_to_string(&journal)
            .ok()
            .and_then(|t| serde_json::from_str::<Journal>(&t).ok())
            .is_none_or(|j| j.root == layout.root());
        if ours && let Err(e) = recover(paths) {
            paths.log(&e);
        }
    }
    if detect(os, &exe, paths).is_err() {
        return Startup::Continue;
    }
    let Some(mut p) = fs::read_to_string(&pending)
        .ok()
        .and_then(|t| serde_json::from_str::<Pending>(&t).ok())
    else {
        let _ = fs::remove_file(&pending);
        return Startup::Continue;
    };
    if p.sha != build.sha {
        let _ = fs::remove_file(&pending);
        return Startup::Continue;
    }
    p.starts += 1;
    if p.starts < UNCONFIRMED_STARTS || !layout.has_previous(paths) {
        let _ = write_json(&pending, &p);
        return Startup::Continue;
    }
    let _ = fs::remove_file(&pending);
    paths.log(&format!(
        "{} did not stay up on its last {} starts; going back to the previous version",
        build.short_sha(),
        p.starts - 1
    ));
    match rollback(&layout, paths, build) {
        Ok(()) => Startup::Relaunch(layout.relaunch(args, std::process::id())),
        Err(e) => {
            paths.log(&format!("could not go back: {e}"));
            Startup::Continue
        }
    }
}

/// The fresh update has run long enough to count as working.
pub fn confirm_started(paths: &Paths, build: &BuildInfo) {
    let pending = paths.pending();
    let ours = fs::read_to_string(&pending)
        .ok()
        .and_then(|t| serde_json::from_str::<Pending>(&t).ok())
        .is_some_and(|p| p.sha == build.sha);
    if ours && fs::remove_file(&pending).is_ok() {
        paths.log(&format!("{} started fine", build.short_sha()));
    }
}

/// Removes what interrupted or replaced updates left behind. Never touches a live swap.
pub(crate) fn clean_leftovers(layout: &Layout, paths: &Paths) {
    if paths.journal().exists() {
        return;
    }
    let root = layout.root();
    for dir in [&root, &paths.updates] {
        let Ok(rd) = fs::read_dir(dir) else { continue };
        for e in rd.filter_map(|e| e.ok()) {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with(TRASH) || name == INCOMING || name == DISPLACED {
                let _ = fs::remove_dir_all(e.path());
            }
        }
    }
    let _ = fs::remove_dir_all(paths.updates.join("download"));
}

fn trash_path(dir: &Path) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    dir.join(format!("{TRASH}{nanos}"))
}

fn write_journal(paths: &Paths, j: &Journal) -> Result<(), String> {
    write_json(&paths.journal(), j)
}

pub(crate) fn write_json(path: &Path, value: &impl Serialize) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text)
        .and_then(|()| fs::rename(&tmp, path))
        .map_err(|e| io_err("cannot write", path, e))
}

pub(crate) fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

fn io_err(what: &str, path: &Path, e: io::Error) -> String {
    format!("{what} {}: {e}", path.display())
}

fn move_into(from: &Path, to: &Path) -> Result<(), String> {
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir).map_err(|e| io_err("cannot create", dir, e))?;
    }
    rename(from, to).map_err(|e| format!("cannot move {} to {}: {e}", from.display(), to.display()))
}

/// Antivirus scanners hold new files on Windows for a moment, so a refused rename is retried.
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let mut tries = 0;
    loop {
        match fs::rename(from, to) {
            Err(e)
                if cfg!(windows) && e.kind() == io::ErrorKind::PermissionDenied && tries < 10 =>
            {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            result => return result,
        }
    }
}

fn move_dir(from: &Path, to: &Path) -> io::Result<()> {
    match rename(from, to) {
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => copy_dir_over(from, to),
        result => result,
    }
}

/// `from` goes away in one rename, so while it exists it is whole.
fn copy_dir_over(from: &Path, to: &Path) -> io::Result<()> {
    copy_tree(from, to)?;
    let trash = trash_path(from.parent().unwrap_or(from));
    rename(from, &trash)?;
    let _ = fs::remove_dir_all(trash);
    Ok(())
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let target = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_tree(&e.path(), &target)?;
        } else {
            fs::copy(e.path(), target)?;
        }
    }
    Ok(())
}

/// Removes a tree that holds only folders. False if a file is still in it.
fn prune(dir: &Path) -> bool {
    let Ok(rd) = fs::read_dir(dir) else {
        return !dir.exists();
    };
    let mut empty = true;
    for e in rd.filter_map(|e| e.ok()) {
        let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
        empty &= is_dir && prune(&e.path());
    }
    empty && fs::remove_dir(dir).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::test_dir::TestDir;
    use crate::update::layout::tests::fake_app;

    fn build(sha: &str) -> BuildInfo {
        BuildInfo::new(sha, false, "2026-12-21T10:00:00Z")
    }

    fn read(p: &Path) -> String {
        fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }

    struct Mac {
        _dir: TestDir,
        paths: Paths,
        app: PathBuf,
        layout: Layout,
    }

    fn mac(name: &str) -> Mac {
        let dir = TestDir::new(name);
        let paths = Paths::new(dir.path().join("data/updates"));
        let app = dir.path().join("Applications/PWRUP Dashboard.app");
        fake_app(&app, "v1");
        fs::write(dir.path().join("Applications/Other.app"), "someone else").unwrap();
        let layout = Layout::MacBundle { app: app.clone() };
        Mac {
            _dir: dir,
            paths,
            app,
            layout,
        }
    }

    fn stage_mac(paths: &Paths, tag: &str) {
        let tree = paths.staged_tree();
        fake_app(&tree.join("PWRUP Dashboard.app"), tag);
        fs::write(tree.join("README.txt"), "readme").unwrap();
    }

    fn exe_of(app: &Path) -> String {
        read(&app.join("Contents/MacOS/comp-gpui"))
    }

    #[test]
    fn mac_installs_keeps_the_previous_and_rolls_back() {
        let m = mac("swap-mac");
        stage_mac(&m.paths, "v2");
        install(
            &m.layout,
            &m.paths,
            Source::Staged,
            &build("1111111"),
            Some("2222222"),
        )
        .unwrap();
        assert_eq!(exe_of(&m.app), "v2");
        let kept = m.paths.mac_previous().join("PWRUP Dashboard.app");
        assert_eq!(exe_of(&kept), "v1");
        assert!(m.layout.has_previous(&m.paths));
        assert_eq!(
            read_json::<BuildInfo>(&m.paths.previous_info())
                .unwrap()
                .sha,
            "1111111"
        );
        assert_eq!(
            read_json::<Pending>(&m.paths.pending()).unwrap().sha,
            "2222222"
        );
        assert!(!m.paths.staged().exists() && !m.paths.journal().exists());
        let root = m.layout.root();
        assert!(!root.join(INCOMING).exists() && !root.join(DISPLACED).exists());
        assert_eq!(read(&root.join("Other.app")), "someone else");

        rollback(&m.layout, &m.paths, &build("2222222")).unwrap();
        assert_eq!(exe_of(&m.app), "v1");
        assert_eq!(exe_of(&kept), "v2");
        assert_eq!(
            read_json::<BuildInfo>(&m.paths.previous_info())
                .unwrap()
                .sha,
            "2222222"
        );
        assert!(!m.paths.pending().exists());

        stage_mac(&m.paths, "v3");
        install(
            &m.layout,
            &m.paths,
            Source::Staged,
            &build("1111111"),
            Some("3333333"),
        )
        .unwrap();
        assert_eq!(exe_of(&m.app), "v3");
        assert_eq!(exe_of(&kept), "v1");
        assert_eq!(fs::read_dir(m.paths.mac_previous()).unwrap().count(), 1);
    }

    #[test]
    fn mac_renames_the_incoming_app_to_the_installed_name() {
        let m = mac("swap-mac-name");
        let renamed = m.app.with_file_name("Dash.app");
        fs::rename(&m.app, &renamed).unwrap();
        let layout = Layout::MacBundle {
            app: renamed.clone(),
        };
        stage_mac(&m.paths, "v2");
        install(&layout, &m.paths, Source::Staged, &build("1111111"), None).unwrap();
        assert_eq!(exe_of(&renamed), "v2");
        assert!(!m.app.exists());
    }

    #[test]
    fn a_bad_staged_tree_changes_nothing() {
        let m = mac("swap-mac-bad");
        stage_mac(&m.paths, "v2");
        fs::remove_file(
            m.paths
                .staged_tree()
                .join("PWRUP Dashboard.app/Contents/MacOS/comp-renderer"),
        )
        .unwrap();
        let err = install(&m.layout, &m.paths, Source::Staged, &build("1"), None).unwrap_err();
        assert!(err.contains("comp-renderer"), "{err}");
        assert_eq!(exe_of(&m.app), "v1");
        assert!(rollback(&m.layout, &m.paths, &build("1")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn mac_failure_midway_puts_everything_back() {
        use std::os::unix::fs::PermissionsExt as _;
        let m = mac("swap-mac-fail");
        stage_mac(&m.paths, "v2");
        let root = m.layout.root();
        fs::create_dir_all(root.join(DISPLACED)).unwrap();
        let blocker = root.join("blocker");
        fs::create_dir_all(&blocker).unwrap();
        let mut j = Journal {
            phase: Phase::Preparing,
            root: root.clone(),
            incoming: root.join(INCOMING),
            incoming_from: None,
            displaced: blocker.join("displaced"),
            previous_slot: m.paths.mac_previous(),
            trashed: None,
            entries: Vec::new(),
            displaced_build: build("1"),
            installed_sha: None,
            cleanup: Vec::new(),
        };
        fs::create_dir_all(&m.paths.updates).unwrap();
        fs::create_dir_all(&j.displaced).unwrap();
        fs::set_permissions(&j.displaced, fs::Permissions::from_mode(0o500)).unwrap();
        let err = prepare_and_swap(&m.layout, &m.paths, &mut j, &m.paths.staged_tree());
        fs::set_permissions(&j.displaced, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(err.is_err());
        assert!(undo(&j));
        assert_eq!(exe_of(&m.app), "v1");
        assert_eq!(
            exe_of(&m.paths.staged_tree().join("PWRUP Dashboard.app")),
            "v2"
        );
        assert!(!root.join(INCOMING).exists());
    }

    struct Win {
        _dir: TestDir,
        paths: Paths,
        dir: PathBuf,
        layout: Layout,
    }

    const WIN_FILES: [&str; 5] = [
        "comp-gpui.exe",
        "comp-renderer.exe",
        "models/field.glb",
        "dxil.dll",
        "dxcompiler.dll",
    ];

    fn fill(dir: &Path, names: &[&str], tag: &str) {
        for name in names {
            let p = dir.join(name);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, tag).unwrap();
        }
    }

    fn win(name: &str) -> Win {
        let dir = TestDir::new(name);
        let paths = Paths::new(dir.path().join("AppData/PWRUP/CompGpui/updates"));
        let install = dir.path().join("PWRUP Dashboard");
        fill(&install, &WIN_FILES, "v1");
        fill(&install, &["my-notes.txt"], "mine");
        let layout = Layout::WindowsFolder {
            dir: install.clone(),
        };
        Win {
            _dir: dir,
            paths,
            dir: install,
            layout,
        }
    }

    fn stage_win(paths: &Paths, tag: &str, names: &[&str]) {
        fill(&paths.staged_tree(), names, tag);
    }

    #[test]
    fn windows_installs_file_by_file_and_rolls_back() {
        let w = win("swap-win");
        stage_win(
            &w.paths,
            "v2",
            &[
                "comp-gpui.exe",
                "comp-renderer.exe",
                "models/field.glb",
                "models/new.glb",
                "dxil.dll",
                "README.txt",
            ],
        );
        install(
            &w.layout,
            &w.paths,
            Source::Staged,
            &build("1111111"),
            Some("2222222"),
        )
        .unwrap();
        for name in [
            "comp-gpui.exe",
            "comp-renderer.exe",
            "models/field.glb",
            "models/new.glb",
            "dxil.dll",
            "README.txt",
        ] {
            assert_eq!(read(&w.dir.join(name)), "v2", "{name}");
        }
        assert!(!w.dir.join("dxcompiler.dll").exists());
        assert_eq!(read(&w.dir.join("my-notes.txt")), "mine");
        let kept = w.dir.join(super::super::layout::WINDOWS_PREVIOUS);
        for name in WIN_FILES {
            assert_eq!(read(&kept.join(name)), "v1", "{name}");
        }
        assert!(w.layout.has_previous(&w.paths));
        assert!(!w.dir.join(INCOMING).exists() && !w.paths.journal().exists());

        rollback(&w.layout, &w.paths, &build("2222222")).unwrap();
        for name in WIN_FILES {
            assert_eq!(read(&w.dir.join(name)), "v1", "{name}");
        }
        assert!(!w.dir.join("models/new.glb").exists() && !w.dir.join("README.txt").exists());
        assert_eq!(read(&kept.join("models/new.glb")), "v2");
        assert_eq!(read(&w.dir.join("my-notes.txt")), "mine");

        stage_win(&w.paths, "v3", &["comp-gpui.exe", "comp-renderer.exe"]);
        install(&w.layout, &w.paths, Source::Staged, &build("1111111"), None).unwrap();
        assert_eq!(read(&w.dir.join("comp-gpui.exe")), "v3");
        assert_eq!(read(&kept.join("comp-gpui.exe")), "v1");
        assert!(!kept.join("models/new.glb").exists());
        let leftovers: Vec<_> = fs::read_dir(&w.dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(".pwrup"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    fn win_mid_swap(name: &str) -> (Win, Journal) {
        let w = win(name);
        stage_win(&w.paths, "v2", &WIN_FILES);
        fill(
            &w.dir.join(super::super::layout::WINDOWS_PREVIOUS),
            &WIN_FILES,
            "v0",
        );
        let mut j = Journal {
            phase: Phase::Preparing,
            root: w.dir.clone(),
            incoming: w.dir.join(INCOMING),
            incoming_from: None,
            displaced: w.layout.previous_slot(&w.paths),
            previous_slot: w.layout.previous_slot(&w.paths),
            trashed: None,
            entries: Vec::new(),
            displaced_build: build("1111111"),
            installed_sha: Some("2222222".into()),
            cleanup: vec![w.paths.staged()],
        };
        fs::create_dir_all(&w.paths.updates).unwrap();
        prepare_and_swap(&w.layout, &w.paths, &mut j, &w.paths.staged_tree()).unwrap();
        (w, j)
    }

    fn assert_undone_at_the_next_start(w: &Win, j: &Journal) {
        let exe = w.dir.join("comp-gpui.exe");
        assert_eq!(
            startup(
                Os::Windows,
                || Some(exe.clone()),
                &w.paths,
                &build("1111111"),
                &[]
            ),
            Startup::Continue
        );
        for name in WIN_FILES {
            assert_eq!(read(&w.dir.join(name)), "v1", "{name}");
            assert_eq!(read(&j.previous_slot.join(name)), "v0", "{name}");
            assert_eq!(read(&w.paths.staged_tree().join(name)), "v2", "{name}");
        }
        assert!(!w.paths.journal().exists() && !j.incoming.exists());
        assert!(!w.paths.pending().exists());
    }

    #[test]
    fn a_crash_midway_is_undone_at_the_next_start() {
        let (w, j) = win_mid_swap("swap-win-crash");
        let first = &j.entries[0];
        move_into(&w.dir.join(&first.path), &j.incoming.join(&first.path)).unwrap();
        move_into(&j.displaced.join(&first.path), &w.dir.join(&first.path)).unwrap();
        let last = j.entries.last().unwrap();
        move_into(&w.dir.join(&last.path), &j.incoming.join(&last.path)).unwrap();
        write_journal(&w.paths, &j).unwrap();
        assert_undone_at_the_next_start(&w, &j);
    }

    #[test]
    fn a_crash_with_no_renderer_in_place_is_undone_at_the_next_start() {
        let (w, j) = win_mid_swap("swap-win-crash-renderer");
        for name in ["comp-gpui.exe", "comp-renderer.exe"] {
            move_into(&w.dir.join(name), &j.incoming.join(name)).unwrap();
        }
        move_into(
            &j.displaced.join("comp-gpui.exe"),
            &w.dir.join("comp-gpui.exe"),
        )
        .unwrap();
        assert_undone_at_the_next_start(&w, &j);
    }

    fn mac_mid_swap(name: &str) -> (Mac, Journal) {
        let m = mac(name);
        stage_mac(&m.paths, "v2");
        fake_app(&m.paths.mac_previous().join("PWRUP Dashboard.app"), "v0");
        let root = m.layout.root();
        let mut j = Journal {
            phase: Phase::Preparing,
            root: root.clone(),
            incoming: root.join(INCOMING),
            incoming_from: None,
            displaced: root.join(DISPLACED),
            previous_slot: m.paths.mac_previous(),
            trashed: None,
            entries: Vec::new(),
            displaced_build: build("1111111"),
            installed_sha: Some("2222222".into()),
            cleanup: vec![m.paths.staged()],
        };
        prepare_and_swap(&m.layout, &m.paths, &mut j, &m.paths.staged_tree()).unwrap();
        (m, j)
    }

    fn assert_finished(m: &Mac, j: &Journal) {
        assert_eq!(exe_of(&m.app), "v2");
        assert_eq!(exe_of(&j.previous_slot.join("PWRUP Dashboard.app")), "v1");
        assert!(!m.paths.journal().exists() && !j.displaced.exists());
        assert!(m.paths.pending().exists());
    }

    #[test]
    fn a_crash_after_the_last_rename_is_finished() {
        let (m, j) = mac_mid_swap("swap-mac-crash-late");
        recover(&m.paths).unwrap();
        assert_finished(&m, &j);
    }

    #[test]
    fn a_crash_after_the_old_version_is_kept_does_not_delete_it() {
        let (m, mut j) = mac_mid_swap("swap-mac-crash-kept");
        j.phase = Phase::Swapped;
        write_journal(&m.paths, &j).unwrap();
        fs::remove_dir_all(&j.previous_slot).unwrap();
        rename(&j.displaced, &j.previous_slot).unwrap();
        recover(&m.paths).unwrap();
        assert_finished(&m, &j);
    }

    #[test]
    fn the_old_version_stays_put_until_the_journal_says_swapped() {
        let (m, j) = mac_mid_swap("swap-mac-journal-stuck");
        let blocker = m.paths.journal().with_extension("tmp");
        fs::create_dir(&blocker).unwrap();
        recover(&m.paths).unwrap_err();
        assert_eq!(exe_of(&m.app), "v2");
        assert_eq!(exe_of(&j.displaced.join("PWRUP Dashboard.app")), "v1");
        fs::remove_dir(&blocker).unwrap();
        recover(&m.paths).unwrap();
        assert_finished(&m, &j);
    }

    #[cfg(unix)]
    #[test]
    fn a_copy_to_another_disk_never_leaves_half_of_the_source() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = TestDir::new("swap-copy-over");
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        fill(&from, &["a", "locked/b"], "v1");
        fs::set_permissions(from.join("locked"), fs::Permissions::from_mode(0o500)).unwrap();
        copy_dir_over(&from, &to).unwrap();
        assert!(!from.exists());
        assert_eq!(read(&to.join("a")), "v1");
        assert_eq!(read(&to.join("locked/b")), "v1");
        for e in fs::read_dir(dir.path()).unwrap().filter_map(|e| e.ok()) {
            let locked = e.path().join("locked");
            if locked.exists() {
                fs::set_permissions(locked, fs::Permissions::from_mode(0o700)).unwrap();
            }
        }
    }

    #[test]
    fn an_update_that_keeps_failing_to_start_goes_back() {
        let m = mac("swap-guard");
        stage_mac(&m.paths, "v2");
        install(
            &m.layout,
            &m.paths,
            Source::Staged,
            &build("1111111"),
            Some("2222222"),
        )
        .unwrap();
        let exe = m.app.join("Contents/MacOS/comp-gpui");
        let new = build("2222222");
        let args = [OsString::from("--screen=hud")];
        assert_eq!(
            startup(Os::MacOs, || Some(exe.clone()), &m.paths, &new, &args),
            Startup::Continue
        );
        assert_eq!(
            startup(Os::MacOs, || Some(exe.clone()), &m.paths, &new, &args),
            Startup::Continue
        );
        assert_eq!(exe_of(&m.app), "v2");
        let Startup::Relaunch(r) = startup(Os::MacOs, || Some(exe.clone()), &m.paths, &new, &args)
        else {
            panic!("expected a relaunch");
        };
        assert_eq!(r.args[1], OsString::from(&m.app));
        assert_eq!(exe_of(&m.app), "v1");
        assert!(!m.paths.pending().exists());
        assert_eq!(
            startup(
                Os::MacOs,
                || Some(exe.clone()),
                &m.paths,
                &build("1111111"),
                &args
            ),
            Startup::Continue
        );
    }

    #[test]
    fn a_confirmed_start_disarms_the_check() {
        let m = mac("swap-confirm");
        stage_mac(&m.paths, "v2");
        install(
            &m.layout,
            &m.paths,
            Source::Staged,
            &build("1111111"),
            Some("2222222"),
        )
        .unwrap();
        let exe = m.app.join("Contents/MacOS/comp-gpui");
        let new = build("2222222");
        assert_eq!(
            startup(Os::MacOs, || Some(exe.clone()), &m.paths, &new, &[]),
            Startup::Continue
        );
        confirm_started(&m.paths, &build("9999999"));
        assert!(m.paths.pending().exists());
        confirm_started(&m.paths, &new);
        assert!(!m.paths.pending().exists());
        for _ in 0..5 {
            assert_eq!(
                startup(Os::MacOs, || Some(exe.clone()), &m.paths, &new, &[]),
                Startup::Continue
            );
        }
        assert_eq!(exe_of(&m.app), "v2");
    }

    #[test]
    fn a_dev_build_never_touches_the_install_state() {
        let m = mac("swap-dev");
        stage_mac(&m.paths, "v2");
        install(
            &m.layout,
            &m.paths,
            Source::Staged,
            &build("1111111"),
            Some("2222222"),
        )
        .unwrap();
        let dev_exe = m.layout.root().join("target/debug/comp-gpui");
        for _ in 0..5 {
            assert_eq!(
                startup(
                    Os::MacOs,
                    || Some(dev_exe.clone()),
                    &m.paths,
                    &build("2222222"),
                    &[]
                ),
                Startup::Continue
            );
        }
        assert_eq!(read_json::<Pending>(&m.paths.pending()).unwrap().starts, 0);
    }

    #[test]
    fn leftovers_are_cleaned_but_not_during_a_swap() {
        let w = win("swap-clean");
        for p in [
            w.dir.join(".pwrup-trash-1/x"),
            w.dir.join(INCOMING).join("x"),
            w.paths.updates.join("download/a.part"),
        ] {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, "x").unwrap();
        }
        fs::write(w.paths.journal(), "{}").unwrap();
        clean_leftovers(&w.layout, &w.paths);
        assert!(w.dir.join(".pwrup-trash-1").exists());
        fs::remove_file(w.paths.journal()).unwrap();
        clean_leftovers(&w.layout, &w.paths);
        assert!(!w.dir.join(".pwrup-trash-1").exists() && !w.dir.join(INCOMING).exists());
        assert!(!w.paths.updates.join("download").exists());
        assert_eq!(read(&w.dir.join("my-notes.txt")), "mine");
    }

    #[cfg(windows)]
    #[test]
    fn windows_swaps_a_running_exe() {
        use std::process::Command;
        let w = win("swap-win-running");
        let root = std::env::var_os("SystemRoot").unwrap();
        let ping = Path::new(&root).join("System32/PING.EXE");
        for name in ["comp-gpui.exe", "comp-renderer.exe"] {
            fs::copy(&ping, w.dir.join(name)).unwrap();
        }
        let mut running: Vec<_> = ["comp-gpui.exe", "comp-renderer.exe"]
            .iter()
            .map(|name| {
                Command::new(w.dir.join(name))
                    .args(["-n", "30", "127.0.0.1"])
                    .spawn()
                    .unwrap()
            })
            .collect();
        std::thread::sleep(std::time::Duration::from_millis(500));
        stage_win(&w.paths, "v2", &WIN_FILES);
        let result = install(&w.layout, &w.paths, Source::Staged, &build("1111111"), None);
        let kept = w.layout.previous_slot(&w.paths);
        let after = result.as_ref().map(|()| {
            (
                read(&w.dir.join("comp-gpui.exe")),
                kept.join("comp-gpui.exe").is_file(),
            )
        });
        for child in &mut running {
            let _ = child.kill();
            let _ = child.wait();
        }
        result.as_ref().unwrap();
        assert_eq!(after.unwrap(), ("v2".to_owned(), true));
        stage_win(&w.paths, "v3", &WIN_FILES);
        install(&w.layout, &w.paths, Source::Staged, &build("2222222"), None).unwrap();
        assert_eq!(read(&kept.join("comp-gpui.exe")), "v2");
    }
}
