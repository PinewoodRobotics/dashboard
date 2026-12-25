use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::fetch::sha256_hex;
use super::layout::tests::fake_app;
use super::unzip::testing::{self, exe, file};
use super::*;
use crate::settings::test_dir::TestDir;

const OLD: &str = "1111111111111111111111111111111111111111";
const NEW: &str = "2222222222222222222222222222222222222222";

struct Server {
    feed: String,
    files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    agents: Arc<Mutex<Vec<String>>>,
}

fn serve() -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let feed = format!(
        "http://{}/feed/manifest.json",
        listener.local_addr().unwrap()
    );
    let files: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::default();
    let agents: Arc<Mutex<Vec<String>>> = Arc::default();
    let (served, seen) = (files.clone(), agents.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let path = line.split_whitespace().nth(1).unwrap_or("").to_owned();
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
                    break;
                }
                if let Some((k, v)) = header.split_once(':')
                    && k.eq_ignore_ascii_case("user-agent")
                {
                    seen.lock().unwrap().push(v.trim().to_owned());
                }
            }
            let body = served.lock().unwrap().get(&path).cloned();
            let (status, body) = match body {
                Some(body) => ("200 OK", body),
                None => ("404 Not Found", b"missing".to_vec()),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(&body);
        }
    });
    Server {
        feed,
        files,
        agents,
    }
}

impl Server {
    fn put(&self, path: &str, body: Vec<u8>) {
        self.files.lock().unwrap().insert(path.to_owned(), body);
    }

    fn publish(
        &self,
        sha: &str,
        platform: &str,
        asset: &str,
        zip: &[u8],
        listed: Option<(u64, String)>,
    ) {
        let (size, hash) = listed.unwrap_or((zip.len() as u64, sha256_hex(zip)));
        let manifest = serde_json::json!({
            "schema": 1,
            "sha": sha,
            "short_sha": &sha[..7],
            "built_at": "2026-12-21T10:00:00Z",
            "platforms": { platform: { "asset": asset, "size": size, "sha256": hash } },
        });
        self.put("/feed/manifest.json", manifest.to_string().into_bytes());
        self.put(&format!("/feed/{asset}"), zip.to_vec());
    }
}

fn config(feed: &str, sha: &str, os: Os, platform: &str, exe: PathBuf, paths: &Paths) -> Config {
    Config {
        build: BuildInfo::new(sha, false, "2026-12-20T10:00:00Z"),
        feed_url: feed.to_owned(),
        platform: Some(platform.to_owned()),
        os,
        exe: Some(exe),
        paths: Some(paths.clone()),
        relaunch_args: vec![OsString::from("--screen=hud")],
        cleanup_after: Duration::from_secs(3600),
    }
}

fn wait(u: &Updater, what: &str, done: impl Fn(&UpdateState) -> bool) -> UpdateState {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let state = u.state();
        if done(&state) {
            return state;
        }
        assert!(
            Instant::now() < until,
            "waiting for {what}, still {state:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wait_restart(u: &Updater) -> Relaunch {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(r) = u.take_restart() {
            return r;
        }
        let state = u.state();
        assert!(
            Instant::now() < until && !matches!(state, UpdateState::Failed { .. }),
            "no restart: {state:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn mac_zip(tag: &str) -> Vec<u8> {
    let plist = "plist".to_owned();
    let names = [
        "PWRUP Dashboard.app/Contents/MacOS/comp-gpui",
        "PWRUP Dashboard.app/Contents/MacOS/comp-renderer",
    ];
    testing::write(&[
        file("PWRUP Dashboard.app/Contents/Info.plist", plist.as_bytes()),
        exe(names[0], tag.as_bytes()),
        exe(names[1], tag.as_bytes()),
        file(
            "PWRUP Dashboard.app/Contents/Resources/models/field.glb",
            &b"glb".repeat(100_000),
        ),
        file("README.txt", b"readme"),
    ])
}

fn read(p: &Path) -> String {
    fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

#[test]
fn mac_check_download_install_and_roll_back() {
    let dir = TestDir::new("update-e2e-mac");
    let paths = Paths::new(
        dir.path()
            .join("Library/Application Support/PWRUP/CompGpui/updates"),
    );
    let app = dir.path().join("Applications/PWRUP Dashboard.app");
    fake_app(&app, "v1");
    let exe = app.join("Contents/MacOS/comp-gpui");
    let server = serve();
    let asset = "pwrup-dashboard-0.1.0-macos-arm64.zip";
    server.publish(NEW, "macos-arm64", asset, &mac_zip("v2"), None);

    let u = Updater::new(
        config(
            &server.feed,
            OLD,
            Os::MacOs,
            "macos-arm64",
            exe.clone(),
            &paths,
        ),
        || {},
    );
    assert_eq!(u.current_build().sha, OLD);
    assert_eq!(u.install_and_restart(true), Err(Refused::NotDownloaded));
    assert_eq!(u.download(), Err(Refused::NoUpdate));
    assert_eq!(u.rollback(true), Err(Refused::NoPrevious));
    u.check().unwrap();
    let available = wait(&u, "the check", |s| !matches!(s, UpdateState::Checking));
    assert_eq!(
        available,
        UpdateState::Available {
            sha: NEW.into(),
            built_at: "2026-12-21T10:00:00Z".into(),
            size: mac_zip("v2").len() as u64
        }
    );
    u.download().unwrap();
    assert_eq!(u.check(), Err(Refused::Busy));
    let ready = wait(&u, "the download", |s| {
        !matches!(s, UpdateState::Downloading { .. })
    });
    assert_eq!(
        ready,
        UpdateState::Ready {
            sha: NEW.into(),
            built_at: "2026-12-21T10:00:00Z".into()
        }
    );
    assert_eq!(read(&exe), "v1");

    drop(u);
    let u = Updater::new(
        config(
            &server.feed,
            OLD,
            Os::MacOs,
            "macos-arm64",
            exe.clone(),
            &paths,
        ),
        || {},
    );
    u.check().unwrap();
    let again = wait(&u, "the second check", |s| {
        !matches!(s, UpdateState::Checking)
    });
    assert!(matches!(again, UpdateState::Ready { .. }), "{again:?}");
    assert_eq!(u.install_and_restart(false), Err(Refused::RobotActive));
    assert_eq!(read(&exe), "v1");
    u.install_and_restart(true).unwrap();
    let r = wait_restart(&u);
    assert_eq!(r.program, PathBuf::from("/usr/bin/open"));
    assert_eq!(
        r.args[..4],
        [
            "-n".into(),
            app.clone().into_os_string(),
            "--args".into(),
            "--screen=hud".into()
        ]
    );
    assert!(r.args[4].to_string_lossy().starts_with("--finish-update="));
    assert_eq!(read(&exe), "v2");
    assert_eq!(
        read(
            &paths
                .mac_previous()
                .join("PWRUP Dashboard.app/Contents/MacOS/comp-gpui")
        ),
        "v1"
    );
    assert!(u.has_previous());
    assert_eq!(u.previous_build().unwrap().sha, OLD);
    assert_eq!(u.check(), Err(Refused::Busy));

    let notified = Arc::new(Mutex::new(0));
    let count = notified.clone();
    let u = Updater::new(
        config(
            &server.feed,
            NEW,
            Os::MacOs,
            "macos-arm64",
            exe.clone(),
            &paths,
        ),
        move || {
            *count.lock().unwrap() += 1;
        },
    );
    u.check().unwrap();
    assert_eq!(
        wait(&u, "the check", |s| !matches!(s, UpdateState::Checking)),
        UpdateState::UpToDate
    );
    assert!(*notified.lock().unwrap() >= 2);
    assert!(u.has_previous());
    assert_eq!(u.rollback(false), Err(Refused::RobotActive));
    u.rollback(true).unwrap();
    wait_restart(&u);
    assert_eq!(read(&exe), "v1");
    assert_eq!(
        read(
            &paths
                .mac_previous()
                .join("PWRUP Dashboard.app/Contents/MacOS/comp-gpui")
        ),
        "v2"
    );
    assert!(
        server
            .agents
            .lock()
            .unwrap()
            .iter()
            .all(|a| a == USER_AGENT)
    );
    assert!(!server.agents.lock().unwrap().is_empty());
}

#[test]
fn windows_folder_end_to_end() {
    let dir = TestDir::new("update-e2e-win");
    let paths = Paths::new(dir.path().join("AppData/Roaming/PWRUP/CompGpui/updates"));
    let install = dir.path().join("Desktop/PWRUP Dashboard");
    for name in [
        "comp-gpui.exe",
        "comp-renderer.exe",
        "models/field.glb",
        "dxil.dll",
    ] {
        fs::create_dir_all(install.join(name).parent().unwrap()).unwrap();
        fs::write(install.join(name), "v1").unwrap();
    }
    let zip = testing::write(&[
        file("PWRUP Dashboard/comp-gpui.exe", b"v2"),
        file("PWRUP Dashboard/comp-renderer.exe", b"v2"),
        file("PWRUP Dashboard/models/field.glb", b"v2"),
        file("PWRUP Dashboard/dxil.dll", b"v2"),
        file("PWRUP Dashboard/dxcompiler.dll", b"v2"),
        file("PWRUP Dashboard/README.txt", b"v2"),
    ]);
    let server = serve();
    server.publish(
        NEW,
        "windows-arm64",
        "pwrup-dashboard-0.1.0-windows-arm64.zip",
        &zip,
        None,
    );
    let exe = install.join("comp-gpui.exe");
    let u = Updater::new(
        config(&server.feed, OLD, Os::Windows, "windows-arm64", exe, &paths),
        || {},
    );
    u.check().unwrap();
    assert!(matches!(
        wait(&u, "check", |s| !matches!(s, UpdateState::Checking)),
        UpdateState::Available { .. }
    ));
    u.download().unwrap();
    assert!(matches!(
        wait(&u, "download", |s| !matches!(
            s,
            UpdateState::Downloading { .. }
        )),
        UpdateState::Ready { .. }
    ));
    u.install_and_restart(true).unwrap();
    let r = wait_restart(&u);
    assert_eq!(r.program, install.join("comp-gpui.exe"));
    for name in [
        "comp-gpui.exe",
        "comp-renderer.exe",
        "models/field.glb",
        "dxil.dll",
        "dxcompiler.dll",
        "README.txt",
    ] {
        assert_eq!(read(&install.join(name)), "v2", "{name}");
    }
    assert_eq!(read(&install.join("previous-version/comp-gpui.exe")), "v1");
    assert!(!paths.staged().exists());
}

#[test]
fn a_damaged_download_is_refused_and_nothing_changes() {
    let dir = TestDir::new("update-e2e-damaged");
    let paths = Paths::new(dir.path().join("updates"));
    let app = dir.path().join("Applications/PWRUP Dashboard.app");
    fake_app(&app, "v1");
    let exe = app.join("Contents/MacOS/comp-gpui");
    let server = serve();
    let asset = "pwrup-dashboard-0.1.0-macos-arm64.zip";
    let zip = mac_zip("v2");
    let cases = [
        (
            "checksum",
            zip.clone(),
            Some((zip.len() as u64, "0".repeat(64))),
        ),
        (
            "size",
            zip[..zip.len() - 10].to_vec(),
            Some((zip.len() as u64, sha256_hex(&zip))),
        ),
        ("truncated zip", zip[..zip.len() / 2].to_vec(), None),
    ];
    for (what, body, listed) in cases {
        server.publish(NEW, "macos-arm64", asset, &body, listed);
        let u = Updater::new(
            config(
                &server.feed,
                OLD,
                Os::MacOs,
                "macos-arm64",
                exe.clone(),
                &paths,
            ),
            || {},
        );
        u.check().unwrap();
        wait(&u, what, |s| matches!(s, UpdateState::Available { .. }));
        u.download().unwrap();
        let failed = wait(&u, what, |s| !matches!(s, UpdateState::Downloading { .. }));
        let UpdateState::Failed { message } = failed else {
            panic!("{what}: {failed:?}");
        };
        assert!(
            ["damaged", "stopped after", "offers"]
                .iter()
                .any(|w| message.contains(w)),
            "{what}: {message}"
        );
        assert_eq!(
            u.install_and_restart(true),
            Err(Refused::NotDownloaded),
            "{what}"
        );
        assert!(!paths.staged().exists(), "{what}");
        assert!(!paths.download(asset).exists(), "{what}");
        assert_eq!(read(&exe), "v1");
    }
}

#[test]
fn reports_a_missing_feed_and_an_up_to_date_build() {
    let dir = TestDir::new("update-e2e-feed");
    let paths = Paths::new(dir.path().join("updates"));
    let app = dir.path().join("Applications/PWRUP Dashboard.app");
    fake_app(&app, "v1");
    let exe = app.join("Contents/MacOS/comp-gpui");
    let server = serve();
    let u = Updater::new(
        config(
            &server.feed,
            OLD,
            Os::MacOs,
            "macos-arm64",
            exe.clone(),
            &paths,
        ),
        || {},
    );
    u.check().unwrap();
    let failed = wait(&u, "check", |s| !matches!(s, UpdateState::Checking));
    assert!(
        matches!(&failed, UpdateState::Failed { message } if message.contains("HTTP 404")),
        "{failed:?}"
    );

    server.publish(OLD, "macos-arm64", "a.zip", b"zip", None);
    u.check().unwrap();
    assert_eq!(
        wait(&u, "check", |s| !matches!(s, UpdateState::Checking)),
        UpdateState::UpToDate
    );
    assert_eq!(u.download(), Err(Refused::NoUpdate));

    server.publish(NEW, "windows-x64", "a.zip", b"zip", None);
    u.check().unwrap();
    let failed = wait(&u, "check", |s| !matches!(s, UpdateState::Checking));
    assert!(
        matches!(&failed, UpdateState::Failed { message } if message.contains("macos-arm64")),
        "{failed:?}"
    );
}

#[test]
fn a_dev_build_is_unsupported() {
    let dir = TestDir::new("update-e2e-dev");
    fs::write(dir.path().join("Cargo.toml"), "[workspace]").unwrap();
    let exe = dir.path().join("target/debug/comp-gpui");
    let paths = Paths::new(dir.path().join("updates"));
    let u = Updater::new(
        config(
            "http://127.0.0.1:9/manifest.json",
            OLD,
            Os::MacOs,
            "macos-arm64",
            exe,
            &paths,
        ),
        || {},
    );
    let state = wait(&u, "init", |s| !matches!(s, UpdateState::Idle));
    assert_eq!(
        state,
        UpdateState::Unsupported {
            reason: "dev build".into()
        }
    );
    assert_eq!(u.check(), Err(Refused::Unsupported("dev build".into())));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
#[ignore = "reaches GitHub"]
fn reaches_the_real_feed_over_tls() {
    match Http::new().manifest(FEED_URL) {
        Ok(m) => assert!(m.sha.len() >= 7),
        Err(e) => assert!(e.contains("HTTP 404"), "{e}"),
    }
}

#[cfg(target_os = "macos")]
#[test]
fn strips_a_quarantine_flag_from_the_staged_app() {
    use std::process::Command;
    let dir = TestDir::new("update-quarantine");
    let paths = Paths::new(dir.path().join("updates"));
    let app = dir.path().join("tree/PWRUP Dashboard.app");
    fake_app(&app, "v2");
    let exe = app.join("Contents/MacOS/comp-gpui");
    let flagged = |p: &Path| {
        Command::new("/usr/bin/xattr")
            .args(["-p", "com.apple.quarantine"])
            .arg(p)
            .output()
            .unwrap()
            .status
            .success()
    };
    assert!(
        Command::new("/usr/bin/xattr")
            .args(["-w", "com.apple.quarantine", "0081;00000000;Safari;"])
            .arg(&exe)
            .status()
            .unwrap()
            .success()
    );
    assert!(flagged(&exe));
    super::controller::strip_quarantine(&dir.path().join("tree"), &paths);
    assert!(!flagged(&exe));
    assert!(read(&paths.log_file()).contains("quarantine"));
}
