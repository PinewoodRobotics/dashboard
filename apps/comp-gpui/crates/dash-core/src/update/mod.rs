//! The in-app updater for the rolling `comp-gpui-latest` release: checked only when asked,
//! downloaded and verified in the background, swapped in whole, with one version kept back.

mod build_info;
mod controller;
mod fetch;
mod layout;
mod manifest;
mod swap;
mod unzip;

pub use build_info::BuildInfo;
pub use controller::{Config, Refused, UpdateState, Updater, current_exe};
pub use fetch::{Http, write_verified};
pub use layout::{Layout, Os, Paths, Relaunch, detect};
pub use manifest::{Asset, Manifest, asset_url};
pub use swap::{Startup, confirm_started, rollback, startup};
pub use unzip::extract;

pub const FEED_URL: &str = "https://github.com/PinewoodRobotics/dashboard/releases/download/comp-gpui-latest/manifest.json";
pub const FEED_ENV: &str = "COMP_GPUI_UPDATE_FEED";
pub const USER_AGENT: &str = "comp-gpui-updater";
pub const FINISH_FLAG: &str = "--finish-update";

pub fn feed_url() -> String {
    std::env::var(FEED_ENV)
        .ok()
        .filter(|url| !url.trim().is_empty())
        .unwrap_or_else(|| FEED_URL.to_owned())
}

/// The manifest's name for this build's zip, as `crates/bundle` names it.
pub fn current_platform() -> Option<&'static str> {
    platform_key(Os::current(), std::env::consts::ARCH)
}

pub fn platform_key(os: Os, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        (Os::MacOs, "aarch64") => Some("macos-arm64"),
        (Os::MacOs, "x86_64") => Some("macos-x86_64"),
        (Os::Windows, "aarch64") => Some("windows-arm64"),
        (Os::Windows, "x86_64") => Some("windows-x64"),
        _ => None,
    }
}

/// The arguments to start the next version with: ours, minus an earlier `--finish-update`.
pub fn relaunch_args(
    args: impl IntoIterator<Item = std::ffi::OsString>,
) -> Vec<std::ffi::OsString> {
    args.into_iter()
        .filter(|a| !a.to_string_lossy().starts_with(FINISH_FLAG))
        .collect()
}

pub fn is_relaunch(args: impl IntoIterator<Item = std::ffi::OsString>) -> bool {
    args.into_iter()
        .any(|a| a.to_string_lossy().starts_with(FINISH_FLAG))
}

#[cfg(test)]
mod tests;
