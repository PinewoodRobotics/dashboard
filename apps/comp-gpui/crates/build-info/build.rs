use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn main() {
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    println!("cargo:rerun-if-changed=build.rs");
    for name in ["HEAD", "logs/HEAD", "packed-refs"] {
        if let Some(path) = git(&app, &["rev-parse", "--git-path", name]).map(|p| app.join(p))
            && path.exists()
        {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }

    let ci = std::env::var("GITHUB_SHA")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let git_sha = git(&app, &["rev-parse", "HEAD"]);
    let sha = ci.clone().or(git_sha).unwrap_or_else(|| "dev".to_owned());
    let dirty = sha != "dev"
        && git(&app, &["status", "--porcelain", "--", "."]).is_some_and(|s| !s.is_empty());
    let built_at = utc(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()));

    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("build_info.rs");
    std::fs::write(
        out,
        format!(
            "pub const SHA: &str = {sha:?};\npub const DIRTY: bool = {dirty};\npub const BUILT_AT: &str = {built_at:?};\n"
        ),
    )
    .unwrap();
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn utc(secs: u64) -> String {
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
