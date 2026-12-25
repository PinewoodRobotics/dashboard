//! Finder and Explorer start the app with no stderr. Its output, and the renderer's, which
//! inherits the handles, then goes to a per-user log file instead.

use std::fs::{self, File};
use std::path::PathBuf;

const NAME: &str = "comp-gpui.log";
const PREVIOUS: &str = "comp-gpui.previous.log";

/// `force` captures even with a stderr: an updated copy is restarted with stderr on the null
/// device.
pub fn capture_if_detached(force: bool) -> Option<PathBuf> {
    if !force && !sys::stderr_detached() {
        return None;
    }
    let dir = sys::log_dir()?;
    fs::create_dir_all(&dir).ok()?;
    let path = dir.join(NAME);
    let _ = fs::rename(&path, dir.join(PREVIOUS));
    let file = File::options().create(true).append(true).open(&path).ok()?;
    sys::redirect(file);
    Some(path)
}

#[cfg(target_os = "macos")]
mod sys {
    use std::fs::{self, File};
    use std::os::fd::AsRawFd as _;
    use std::os::unix::fs::MetadataExt as _;
    use std::path::PathBuf;

    pub fn stderr_detached() -> bool {
        match (fs::metadata("/dev/fd/2"), fs::metadata("/dev/null")) {
            (Ok(err), Ok(null)) => err.rdev() == null.rdev() && err.ino() == null.ino(),
            (Err(_), _) => true,
            _ => false,
        }
    }

    pub fn log_dir() -> Option<PathBuf> {
        let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
        Some(PathBuf::from(home).join("Library/Logs/PWRUP Dashboard"))
    }

    pub fn redirect(file: File) {
        unsafe {
            libc::dup2(file.as_raw_fd(), libc::STDOUT_FILENO);
            libc::dup2(file.as_raw_fd(), libc::STDERR_FILENO);
        }
    }
}

#[cfg(windows)]
mod sys {
    use std::fs::File;
    use std::os::windows::io::IntoRawHandle as _;
    use std::path::PathBuf;

    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Console::{
        GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
    };

    pub fn stderr_detached() -> bool {
        match unsafe { GetStdHandle(STD_ERROR_HANDLE) } {
            Ok(handle) => handle.is_invalid(),
            Err(_) => true,
        }
    }

    pub fn log_dir() -> Option<PathBuf> {
        let base = std::env::var_os("LOCALAPPDATA").filter(|p| !p.is_empty())?;
        Some(PathBuf::from(base).join("PWRUP Dashboard").join("logs"))
    }

    pub fn redirect(file: File) {
        let handle = HANDLE(file.into_raw_handle());
        unsafe {
            let _ = SetStdHandle(STD_OUTPUT_HANDLE, handle);
            let _ = SetStdHandle(STD_ERROR_HANDLE, handle);
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod sys {
    use std::fs::File;
    use std::path::PathBuf;

    pub fn stderr_detached() -> bool {
        false
    }

    pub fn log_dir() -> Option<PathBuf> {
        None
    }

    pub fn redirect(_: File) {}
}
