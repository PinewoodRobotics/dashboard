//! The updater as a GPUI global for Settings > Updates: read [`state`], call the actions, and
//! [`observe`] to re-render on every change. Nothing here touches the network until an action
//! is called.

use std::time::Duration;

use dash_core::dash::wire::Period;
use dash_core::dash::{ClockView, DriveState};
use dash_core::update::{
    self, BuildInfo, Config, Refused, Relaunch, Startup, UpdateState, Updater,
};
use futures::StreamExt;
use futures::channel::mpsc::unbounded;
use gpui_kit::*;

use crate::mock::MockData;

/// How long a fresh update has to stay up to count as working.
const CONFIRM_AFTER: Duration = Duration::from_secs(15);

struct Updates {
    updater: Updater,
}

impl Global for Updates {}

pub fn current_build() -> BuildInfo {
    BuildInfo::new(build_info::SHA, build_info::DIRTY, build_info::BUILT_AT)
}

/// This start is the restart after an update.
pub fn relaunched() -> bool {
    update::is_relaunch(std::env::args_os().skip(1))
}

/// Runs before anything else. True when this process should exit: a fresh update kept failing
/// to start, so the previous version is back and was started instead.
pub fn startup() -> bool {
    let Some(paths) = update::Paths::default_dir() else {
        return false;
    };
    let args = update::relaunch_args(std::env::args_os().skip(1));
    match update::startup(
        update::Os::current(),
        update::current_exe,
        &paths,
        &current_build(),
        &args,
    ) {
        Startup::Continue => false,
        Startup::Relaunch(previous) => match previous.spawn() {
            Ok(()) => true,
            Err(e) => {
                eprintln!("comp-gpui: update: {e}");
                false
            }
        },
    }
}

pub fn install(cx: &mut App) {
    let (tx, mut rx) = unbounded::<()>();
    let updater = Updater::new(Config::from_env(current_build()), move || {
        let _ = tx.unbounded_send(());
    });
    cx.set_global(Updates { updater });
    cx.spawn(async move |cx| {
        while rx.next().await.is_some() {
            while rx.try_recv().is_ok() {}
            cx.update(|cx| {
                cx.update_global::<Updates, _>(|_, _| {});
                if let Some(next) = cx.global::<Updates>().updater.take_restart() {
                    restart_into(next, cx);
                }
            });
        }
    })
    .detach();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(CONFIRM_AFTER).await;
        cx.update(|cx| cx.global::<Updates>().updater.confirm_started());
    })
    .detach();
}

fn restart_into(next: Relaunch, cx: &mut App) {
    if !crate::settings::flush(cx) {
        eprintln!("comp-gpui: update: restarting with unsaved settings");
    }
    match next.spawn() {
        Ok(()) => cx.quit(),
        Err(e) => cx.global::<Updates>().updater.restart_failed(format!(
            "the new version is installed but did not start ({e}); quit and open the app again"
        )),
    }
}

fn updater(cx: &App) -> Result<&Updater, Refused> {
    cx.try_global::<Updates>()
        .map(|u| &u.updater)
        .ok_or_else(|| Refused::Unsupported("the updater is not running".into()))
}

pub fn state(cx: &App) -> UpdateState {
    match updater(cx) {
        Ok(u) => u.state(),
        Err(_) => UpdateState::Unsupported {
            reason: "the updater is not running".into(),
        },
    }
}

/// Fetches the release manifest. Only ever called from a tap on Check now.
pub fn check(cx: &App) -> Result<(), Refused> {
    updater(cx)?.check()
}

pub fn download(cx: &App) -> Result<(), Refused> {
    updater(cx)?.download()
}

/// `can_install` is false while the robot is enabled or a match is running. On success the
/// app restarts into the new version by itself.
pub fn install_and_restart(can_install: bool, cx: &App) -> Result<(), Refused> {
    updater(cx)?.install_and_restart(can_install)
}

pub fn has_previous(cx: &App) -> bool {
    updater(cx).is_ok_and(Updater::has_previous)
}

pub fn previous_build(cx: &App) -> Option<BuildInfo> {
    updater(cx).ok()?.previous_build()
}

pub fn rollback(can_install: bool, cx: &App) -> Result<(), Refused> {
    updater(cx)?.rollback(can_install)
}

/// Why installing or rolling back has to wait.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blocker {
    RobotEnabled,
    MatchInProgress,
}

impl Blocker {
    pub fn text(self) -> &'static str {
        match self {
            Blocker::RobotEnabled => "Robot is enabled",
            Blocker::MatchInProgress => "Match in progress",
        }
    }
}

pub fn blocker(drive: Option<DriveState>, clock: Option<ClockView>) -> Option<Blocker> {
    if drive.is_some_and(DriveState::is_enabled) {
        return Some(Blocker::RobotEnabled);
    }
    clock
        .filter(|c| matches!(c.period, Period::Auto | Period::Teleop) && c.left_s > 0.0)
        .map(|_| Blocker::MatchInProgress)
}

/// `None` is the `can_install` of [`install_and_restart`] and [`rollback`].
pub fn install_blocker(data: &MockData) -> Option<Blocker> {
    blocker(data.drive.state, data.dash.clock_view())
}

/// Calls `f` after every change of [`state`], [`has_previous`] or [`previous_build`].
pub fn observe<T: 'static>(
    cx: &mut Context<T>,
    f: impl FnMut(&mut T, &mut Context<T>) + 'static,
) -> Subscription {
    cx.observe_global::<Updates>(f)
}

#[cfg(test)]
mod tests {
    use dash_core::dash::wire::Period;
    use dash_core::dash::{ClockView, DriveState};

    use super::{Blocker, blocker};

    fn clock(period: Period, left_s: f64, running: bool) -> Option<ClockView> {
        Some(ClockView {
            period,
            left_s,
            running,
            estimated: false,
        })
    }

    #[test]
    fn installs_wait_for_a_disabled_robot_outside_a_match() {
        assert_eq!(blocker(None, None), None);
        assert_eq!(blocker(Some(DriveState::Parked), None), None);
        assert_eq!(blocker(Some(DriveState::Estop), None), None);
        for on in [
            DriveState::Human,
            DriveState::Auto,
            DriveState::Fsd,
            DriveState::Test,
        ] {
            assert_eq!(blocker(Some(on), None), Some(Blocker::RobotEnabled));
        }
        assert_eq!(
            blocker(Some(DriveState::Hold), clock(Period::Teleop, 4.0, false)),
            Some(Blocker::MatchInProgress)
        );
        assert_eq!(
            blocker(None, clock(Period::Auto, 12.0, true)),
            Some(Blocker::MatchInProgress)
        );
        assert_eq!(
            blocker(Some(DriveState::Parked), clock(Period::Teleop, 0.0, false)),
            None
        );
        assert_eq!(blocker(None, clock(Period::None, 30.0, false)), None);
    }
}
