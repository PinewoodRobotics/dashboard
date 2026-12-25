//! Packs a release build into `pwrup-dashboard-<version>-<os>-<arch>.zip`: on macOS a signed
//! `PWRUP Dashboard.app`, on Windows a folder with both executables. Run with `--help`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, Result, bail, ensure};

const APP_NAME: &str = "PWRUP Dashboard";
const BUNDLE_ID: &str = "org.pwrup.dashboard";
const MODELS: [&str; 3] = ["robot-close.glb", "robot-drive.glb", "field.glb"];
const DXC: [&str; 2] = ["dxcompiler.dll", "dxil.dll"];

const USAGE: &str = "\
usage: bundle --target TRIPLE --models DIR --out DIR [--bin-dir DIR] [--dxc-dir DIR] [--version X]

  --target   aarch64-apple-darwin, x86_64-apple-darwin, x86_64-pc-windows-msvc or
             aarch64-pc-windows-msvc
  --models   folder with robot-close.glb, robot-drive.glb and field.glb (models/light)
  --out      where the zip goes
  --bin-dir  folder with the release comp-gpui and comp-renderer; default target/TRIPLE/release
  --dxc-dir  Windows: folder with dxcompiler.dll and dxil.dll of the target's architecture
  --version  default: the version in crates/app/Cargo.toml

macOS bundles need a Mac (codesign, ditto). Windows bundles can be made anywhere with bsdtar.";

#[derive(Clone, Copy, PartialEq, Debug)]
enum Os {
    MacOs,
    Windows,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Arch {
    Arm64,
    X86_64,
}

#[derive(Debug)]
struct Args {
    os: Os,
    arch: Arch,
    bin_dir: PathBuf,
    models: PathBuf,
    out: PathBuf,
    dxc_dir: Option<PathBuf>,
    version: String,
}

fn main() -> Result<()> {
    let args = parse_args(std::env::args().skip(1))?;
    let zip = match args.os {
        Os::MacOs => bundle_macos(&args)?,
        Os::Windows => bundle_windows(&args)?,
    };
    let size = fs::metadata(&zip)?.len();
    println!("{} ({:.1} MB)", zip.display(), size as f64 / 1e6);
    Ok(())
}

fn app_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Args> {
    let (mut target, mut bin_dir, mut models, mut out, mut dxc_dir, mut version) =
        (None, None, None, None, None, None);
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "--help" || arg == "-h" {
            println!("{USAGE}");
            std::process::exit(0);
        }
        let (key, inline) = match arg.split_once('=') {
            Some((key, value)) => (key.to_string(), Some(value.to_string())),
            None => (arg.clone(), None),
        };
        let value = match inline {
            Some(value) => value,
            None => args
                .next()
                .with_context(|| format!("{key} needs a value\n{USAGE}"))?,
        };
        let slot = match key.as_str() {
            "--target" => &mut target,
            "--bin-dir" => &mut bin_dir,
            "--models" => &mut models,
            "--out" => &mut out,
            "--dxc-dir" => &mut dxc_dir,
            "--version" => &mut version,
            _ => bail!("unknown argument {arg}\n{USAGE}"),
        };
        *slot = Some(value);
    }
    let target = target.with_context(|| format!("--target is required\n{USAGE}"))?;
    let (os, arch) = match target.as_str() {
        "aarch64-apple-darwin" => (Os::MacOs, Arch::Arm64),
        "x86_64-apple-darwin" => (Os::MacOs, Arch::X86_64),
        "aarch64-pc-windows-msvc" => (Os::Windows, Arch::Arm64),
        "x86_64-pc-windows-msvc" => (Os::Windows, Arch::X86_64),
        other => bail!("unsupported target {other}\n{USAGE}"),
    };
    let version = match version {
        Some(version) => version,
        None => app_version(&fs::read_to_string(
            app_dir().join("crates/app/Cargo.toml"),
        )?)?,
    };
    Ok(Args {
        os,
        arch,
        bin_dir: bin_dir
            .map(PathBuf::from)
            .unwrap_or_else(|| app_dir().join("target").join(&target).join("release")),
        models: PathBuf::from(models.with_context(|| format!("--models is required\n{USAGE}"))?),
        out: PathBuf::from(out.with_context(|| format!("--out is required\n{USAGE}"))?),
        dxc_dir: dxc_dir.map(PathBuf::from),
        version,
    })
}

fn app_version(manifest: &str) -> Result<String> {
    manifest
        .lines()
        .skip_while(|line| line.trim() != "[package]")
        .skip(1)
        .take_while(|line| !line.trim_start().starts_with('['))
        .find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == "version").then(|| value.trim().trim_matches('"').to_string())
        })
        .context("no version in crates/app/Cargo.toml")
}

fn archive_name(args: &Args) -> String {
    let (os, arch) = match (args.os, args.arch) {
        (Os::MacOs, Arch::Arm64) => ("macos", "arm64"),
        (Os::MacOs, Arch::X86_64) => ("macos", "x86_64"),
        (Os::Windows, Arch::Arm64) => ("windows", "arm64"),
        (Os::Windows, Arch::X86_64) => ("windows", "x64"),
    };
    format!("pwrup-dashboard-{}-{os}-{arch}.zip", args.version)
}

fn readme(args: &Args) -> Result<String> {
    let name = match args.os {
        Os::MacOs => "macos",
        Os::Windows => "windows",
    };
    let text = fs::read_to_string(app_dir().join("packaging").join(name).join("README.txt"))?
        .replace("{version}", &args.version);
    Ok(match args.os {
        Os::MacOs => text,
        Os::Windows => text.replace('\n', "\r\n"),
    })
}

struct Stage(PathBuf);

impl Stage {
    fn new(args: &Args) -> Result<Self> {
        fs::create_dir_all(&args.out)?;
        let out = fs::canonicalize(&args.out)?;
        let stage = out.join(archive_name(args).replace(".zip", ".staging"));
        if stage.exists() {
            fs::remove_dir_all(&stage).with_context(|| format!("clearing {}", stage.display()))?;
        }
        fs::create_dir_all(&stage)?;
        Ok(Self(stage))
    }
}

impl std::ops::Deref for Stage {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy_models(args: &Args, dest: &Path) -> Result<()> {
    fs::create_dir_all(dest)?;
    for name in MODELS {
        let source = args.models.join(name);
        ensure!(source.is_file(), "{} is missing", source.display());
        fs::copy(&source, dest.join(name))
            .with_context(|| format!("copying {}", source.display()))?;
    }
    Ok(())
}

fn copy_binary(args: &Args, name: &str, dest: &Path) -> Result<()> {
    let source = args.bin_dir.join(name);
    let bytes = fs::read(&source).with_context(|| format!("reading {}", source.display()))?;
    let found = match args.os {
        Os::MacOs => macho_archs(&bytes),
        Os::Windows => pe_arch(&bytes).into_iter().collect(),
    };
    ensure!(
        found.contains(&args.arch),
        "{} is built for {found:?}, not {:?}",
        source.display(),
        args.arch
    );
    fs::copy(&source, dest.join(name)).with_context(|| format!("copying {}", source.display()))?;
    Ok(())
}

fn run(command: &mut Command) -> Result<()> {
    let status = command
        .status()
        .with_context(|| format!("running {}", command.get_program().display()))?;
    ensure!(status.success(), "{:?} failed: {status}", command);
    Ok(())
}

fn bundle_macos(args: &Args) -> Result<PathBuf> {
    ensure!(
        cfg!(target_os = "macos"),
        "macOS bundles need codesign and ditto: run this on a Mac"
    );
    let stage = Stage::new(args)?;
    let app = stage.join(format!("{APP_NAME}.app"));
    let contents = app.join("Contents");
    let macos = contents.join("MacOS");
    let resources = contents.join("Resources");
    fs::create_dir_all(&macos)?;
    fs::create_dir_all(&resources)?;

    copy_binary(args, "comp-gpui", &macos)?;
    copy_binary(args, "comp-renderer", &macos)?;
    copy_models(args, &resources.join("models"))?;
    fs::copy(
        app_dir().join("packaging/macos/AppIcon.icns"),
        resources.join("AppIcon.icns"),
    )?;
    fs::write(contents.join("Info.plist"), info_plist(&args.version))?;
    fs::write(contents.join("PkgInfo"), "APPL????")?;

    for name in ["comp-gpui", "comp-renderer"] {
        run(Command::new("strip").arg("-x").arg(macos.join(name)))?;
    }
    let sign = |path: &Path| {
        run(Command::new("codesign")
            .args(["--force", "--sign", "-", "--timestamp=none"])
            .arg(path))
    };
    sign(&macos.join("comp-renderer"))?;
    sign(&app)?;
    run(Command::new("codesign")
        .args(["--verify", "--strict"])
        .arg(&app))?;

    fs::write(stage.join("README.txt"), readme(args)?)?;
    let zip = stage.with_extension("zip");
    let _ = fs::remove_file(&zip);
    run(Command::new("ditto")
        .args(["-c", "-k", "--sequesterRsrc"])
        .arg(&*stage)
        .arg(&zip))?;
    Ok(zip)
}

fn info_plist(version: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>en</string>
	<key>CFBundleDisplayName</key>
	<string>{APP_NAME}</string>
	<key>CFBundleExecutable</key>
	<string>comp-gpui</string>
	<key>CFBundleIconFile</key>
	<string>AppIcon</string>
	<key>CFBundleIdentifier</key>
	<string>{BUNDLE_ID}</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>{APP_NAME}</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>{version}</string>
	<key>CFBundleVersion</key>
	<string>{version}</string>
	<key>LSApplicationCategoryType</key>
	<string>public.app-category.utilities</string>
	<key>LSMinimumSystemVersion</key>
	<string>11.0</string>
	<key>NSHighResolutionCapable</key>
	<true/>
	<key>NSLocalNetworkUsageDescription</key>
	<string>{APP_NAME} reads the robot's NetworkTables on the local network.</string>
</dict>
</plist>
"#
    )
}

fn bundle_windows(args: &Args) -> Result<PathBuf> {
    let stage = Stage::new(args)?;
    let folder = stage.join(APP_NAME);
    fs::create_dir_all(&folder)?;
    copy_binary(args, "comp-gpui.exe", &folder)?;
    copy_binary(args, "comp-renderer.exe", &folder)?;
    let exe = fs::read(folder.join("comp-gpui.exe"))?;
    ensure!(
        pe_subsystem(&exe) == Some(WINDOWS_GUI),
        "comp-gpui.exe is a console program: pass a release build"
    );
    if let Some(dir) = &args.dxc_dir {
        for name in DXC {
            let source = dir.join(name);
            let bytes =
                fs::read(&source).with_context(|| format!("reading {}", source.display()))?;
            ensure!(
                pe_arch(&bytes) == Some(args.arch),
                "{} is not the {:?} build",
                source.display(),
                args.arch
            );
            fs::write(folder.join(name), bytes)?;
        }
    } else {
        eprintln!("bundle: no --dxc-dir, so the renderer will compile shaders with FXC");
    }
    copy_models(args, &folder.join("models"))?;
    fs::write(folder.join("README.txt"), readme(args)?)?;

    let zip = stage.with_extension("zip");
    let _ = fs::remove_file(&zip);
    run(Command::new(bsdtar())
        .args(["--format", "zip", "-c", "-f"])
        .arg(&zip)
        .arg("-C")
        .arg(&*stage)
        .arg(APP_NAME))?;
    Ok(zip)
}

/// Git for Windows puts GNU tar, which cannot write zips, ahead of Windows' own bsdtar on some
/// PATHs.
fn bsdtar() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(|root| Path::new(&root).join("System32/tar.exe"))
        .filter(|tar| tar.is_file())
        .unwrap_or_else(|| "tar".into())
}

fn read_u16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn read_u32(bytes: &[u8], at: usize, big_endian: bool) -> Option<u32> {
    let word = bytes.get(at..at + 4)?.try_into().ok()?;
    Some(if big_endian {
        u32::from_be_bytes(word)
    } else {
        u32::from_le_bytes(word)
    })
}

fn macho_arch(cpu_type: u32) -> Option<Arch> {
    match cpu_type {
        0x0100_000c => Some(Arch::Arm64),
        0x0100_0007 => Some(Arch::X86_64),
        _ => None,
    }
}

fn macho_archs(bytes: &[u8]) -> Vec<Arch> {
    match read_u32(bytes, 0, true) {
        Some(0xcafe_babe) => {
            let count = read_u32(bytes, 4, true).unwrap_or(0) as usize;
            (0..count.min(16))
                .filter_map(|i| read_u32(bytes, 8 + 20 * i, true).and_then(macho_arch))
                .collect()
        }
        Some(0xcffa_edfe) => read_u32(bytes, 4, false)
            .and_then(macho_arch)
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}

fn pe_header(bytes: &[u8]) -> Option<usize> {
    let at = read_u32(bytes, 0x3c, false)? as usize;
    (bytes.get(at..at + 4)? == b"PE\0\0").then_some(at)
}

fn pe_arch(bytes: &[u8]) -> Option<Arch> {
    match read_u16(bytes, pe_header(bytes)? + 4)? {
        0xaa64 => Some(Arch::Arm64),
        0x8664 => Some(Arch::X86_64),
        _ => None,
    }
}

const WINDOWS_GUI: u16 = 2;

fn pe_subsystem(bytes: &[u8]) -> Option<u16> {
    read_u16(bytes, pe_header(bytes)? + 24 + 68)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Args> {
        parse_args(args.iter().map(|arg| arg.to_string()))
    }

    #[test]
    fn names_follow_the_target() {
        let args = parse(&[
            "--target=x86_64-pc-windows-msvc",
            "--models",
            "m",
            "--out",
            "o",
            "--version",
            "1.2.3",
        ])
        .unwrap();
        assert_eq!(archive_name(&args), "pwrup-dashboard-1.2.3-windows-x64.zip");
        assert_eq!(
            args.bin_dir,
            app_dir().join("target/x86_64-pc-windows-msvc/release")
        );
        let args = parse(&["--target", "aarch64-apple-darwin", "--models=m", "--out=o"]).unwrap();
        assert!(archive_name(&args).ends_with("-macos-arm64.zip"));
        assert!(
            parse(&[
                "--target",
                "x86_64-unknown-linux-gnu",
                "--models=m",
                "--out=o"
            ])
            .is_err()
        );
        assert!(parse(&["--target", "aarch64-apple-darwin", "--out=o"]).is_err());
    }

    #[test]
    fn reads_the_package_version() {
        let manifest =
            "[package]\nname = \"app\"\nversion = \"0.4.1\"\n\n[dependencies]\nversion = \"9\"\n";
        assert_eq!(app_version(manifest).unwrap(), "0.4.1");
        assert!(app_version("[dependencies]\nversion = \"9\"\n").is_err());
    }

    #[test]
    fn reads_executable_headers() {
        let mut macho = vec![0xcf, 0xfa, 0xed, 0xfe, 0x0c, 0x00, 0x00, 0x01];
        assert_eq!(macho_archs(&macho), [Arch::Arm64]);
        macho[4] = 0x07;
        assert_eq!(macho_archs(&macho), [Arch::X86_64]);

        let mut fat = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 2];
        for cpu in [[1, 0, 0, 7], [1, 0, 0, 0x0c]] {
            fat.extend(cpu);
            fat.extend([0; 16]);
        }
        assert_eq!(macho_archs(&fat), [Arch::X86_64, Arch::Arm64]);

        let mut pe = vec![0u8; 0x80 + 24 + 70];
        pe[0x3c] = 0x80;
        pe[0x80..0x84].copy_from_slice(b"PE\0\0");
        pe[0x84..0x86].copy_from_slice(&0xaa64u16.to_le_bytes());
        pe[0x80 + 24 + 68] = 2;
        assert_eq!(pe_arch(&pe), Some(Arch::Arm64));
        assert_eq!(pe_subsystem(&pe), Some(WINDOWS_GUI));
        assert_eq!(pe_arch(b"not an exe"), None);
    }

    #[test]
    fn staging_drops_only_what_a_killed_run_left() {
        let out = std::env::temp_dir().join(format!("bundle-stage-{}", std::process::id()));
        let args = parse(&[
            "--target=x86_64-pc-windows-msvc",
            "--models=m",
            "--version=1.2.3",
            "--out",
            out.to_str().unwrap(),
        ])
        .unwrap();
        let killed = Stage::new(&args).unwrap();
        let folder = killed.join(APP_NAME);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(DXC[0]), "stale").unwrap();
        std::mem::forget(killed);
        let other_zip = out.join("pwrup-dashboard-1.2.2-windows-x64.zip");
        fs::write(&other_zip, "keep").unwrap();

        let stage = Stage::new(&args).unwrap();
        let leftovers = fs::read_dir(&*stage).unwrap().count();
        let kept = other_zip.is_file();
        drop(stage);
        fs::remove_dir_all(&out).unwrap();
        assert_eq!(leftovers, 0);
        assert!(kept);
    }

    #[test]
    fn readmes_have_no_em_dashes() {
        for os in [Os::MacOs, Os::Windows] {
            let args = Args {
                os,
                arch: Arch::Arm64,
                bin_dir: PathBuf::new(),
                models: PathBuf::new(),
                out: PathBuf::new(),
                dxc_dir: None,
                version: "9.9.9".into(),
            };
            let text = readme(&args).unwrap();
            assert!(text.contains("9.9.9") && !text.contains('\u{2014}'));
        }
    }
}
