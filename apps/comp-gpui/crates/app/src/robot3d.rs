//! The 3D view's renderer process for this app, and what it is told: who drives, where the robot
//! is and the path ahead. The views themselves are `host::view3d::View3d`s in the HUD.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use dash_core::drive_state::DriveState;
use dash_core::playback::Alliance;
use gpui_kit::*;
use host::bridge3d::{Bridge3d, Launched};
use host::godot::GodotConfig;
use host::view3d::View3d;
use protocol::{DriveMode, FieldPose, Scene};

use crate::autos::AutoService;
use crate::mock::MockData;

const FPS: u32 = 120;
/// Loading takes about a second. After this long there is something to say about it.
const SLOW: Duration = Duration::from_secs(10);
/// The supervisor tries again by itself; a view that comes back at the first try is not worth a
/// word.
const GIVE_UP_AFTER: u32 = 3;

static LOG_EVERY: OnceLock<Duration> = OnceLock::new();

pub struct Renderer {
    launched: Launched,
    has_models: bool,
}

/// Starts the renderer. It needs no GPUI, so it can load while the app does.
pub fn launch() -> Option<Renderer> {
    let config = GodotConfig::heads_up_from_env();
    let mut has_models = true;
    for path in [&config.robot_glb, &config.field_glb] {
        if !path.exists() {
            eprintln!("comp-gpui: no 3D model at {}", path.display());
            has_models = false;
        }
    }
    let launched = Launched::start(config)
        .inspect_err(|e| eprintln!("comp-gpui: no 3D view: {e:#}"))
        .ok()?;
    Some(Renderer { launched, has_models })
}

#[derive(Clone, Debug, Default, PartialEq)]
enum PathSource {
    #[default]
    Nothing,
    Auto(String, Alliance),
    /// The address of its points.
    Demo(usize),
}

pub struct Robot3d {
    bridge: Entity<Bridge3d>,
    has_models: bool,
    data: Entity<MockData>,
    autos: Entity<AutoService>,
    path: PathSource,
    /// The view of the last drive state, once there was one.
    mode: Option<DriveMode>,
    started: Instant,
}

struct Handle(Entity<Robot3d>);

impl Global for Handle {}

pub fn install(
    renderer: Renderer,
    data: Entity<MockData>,
    autos: Entity<AutoService>,
    cx: &mut App,
) {
    let bridge = Bridge3d::adopt(renderer.launched, cx);
    let robot = cx.new(|cx| {
        cx.observe(&data, |this: &mut Robot3d, _, cx| this.send(cx)).detach();
        cx.observe(&autos, |this: &mut Robot3d, _, cx| this.send(cx)).detach();
        let mut this = Robot3d {
            bridge,
            has_models: renderer.has_models,
            data,
            autos,
            path: PathSource::Nothing,
            mode: None,
            started: Instant::now(),
        };
        this.send(cx);
        this
    });
    cx.set_global(Handle(robot));
}

pub fn try_get(cx: &App) -> Option<Entity<Robot3d>> {
    cx.try_global::<Handle>().map(|h| h.0.clone())
}

pub fn open_view(robot: &Entity<Robot3d>, cx: &mut App) -> Entity<View3d> {
    let bridge = robot.read(cx).bridge.clone();
    let view = bridge.update(cx, |bridge, cx| {
        bridge.open_embedded_view(Scene::HeadsUp, FPS, cx)
    });
    log_stats(&view, cx);
    view
}

/// The view for a drive state after the view `before`. It is sent in full, so that a renderer that
/// starts in the middle of a match gets it right.
fn view_mode(state: Option<DriveState>, before: Option<DriveMode>) -> DriveMode {
    match state {
        None | Some(DriveState::Parked | DriveState::Test) => DriveMode::Parked,
        Some(DriveState::Human) => DriveMode::Human,
        Some(DriveState::Auto | DriveState::Fsd) => DriveMode::Ai,
        Some(DriveState::Hold) => before.unwrap_or(DriveMode::Ai),
        Some(DriveState::Fault) => before.unwrap_or(DriveMode::Human),
        Some(DriveState::Estop) => before.unwrap_or(DriveMode::Parked),
    }
}

impl Robot3d {
    pub fn bridge(&self) -> &Entity<Bridge3d> {
        &self.bridge
    }

    /// What to say about a view, if anything is wrong with it.
    pub fn trouble(&self, view: &View3d, cx: &App) -> Option<&'static str> {
        if view.is_live() {
            (!self.has_models).then_some("3D models missing")
        } else if self.bridge.read(cx).failures() >= GIVE_UP_AFTER {
            Some("3D view unavailable")
        } else if view.has_frame() {
            Some("3D view is restarting")
        } else if self.started.elapsed() > SLOW {
            Some("3D view is still loading")
        } else {
            None
        }
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        let data = self.data.read(cx);
        let autos = &self.autos.read(cx).model;
        // Before the match the touchscreen can play an auto on this view.
        let preview = autos
            .hud_overlay()
            .and_then(|overlay| overlay.mirror.as_ref())
            .filter(|_| !data.demo);
        let drive = &data.drive;
        let mode = view_mode(drive.state, self.mode);
        self.mode = drive.state.map(|_| mode);
        let (state, path) = match preview {
            Some(frame) => (
                protocol::DriveState {
                    mode: DriveMode::Ai,
                    is_red: Some(frame.alliance.is_red()),
                    pose: Some(field_pose(frame.state.pose)),
                    pose_trusted: true,
                },
                PathSource::Auto(frame.auto.clone(), frame.alliance),
            ),
            None => (
                protocol::DriveState {
                    mode,
                    is_red: drive.is_red,
                    pose: drive.pose.map(field_pose),
                    pose_trusted: drive.pose_is_live,
                },
                match (drive.state, drive.is_red) {
                    _ if data.demo => PathSource::Demo(data.demo_at.path().as_ptr() as usize),
                    (Some(DriveState::Parked | DriveState::Auto), Some(is_red)) => {
                        PathSource::Auto(
                            autos.inputs.confirmed_auto.clone(),
                            Alliance::from_red(is_red),
                        )
                    }
                    // A gap after autonomous: the path goes with the first teleop frame.
                    (Some(DriveState::Hold), _) => self.path.clone(),
                    _ => PathSource::Nothing,
                },
            ),
        };
        let points = match &path {
            _ if path == self.path => None,
            PathSource::Demo(_) => Some(data.demo_at.path().to_vec()),
            PathSource::Auto(auto, alliance) => Some(autos.field_path(auto, *alliance)),
            PathSource::Nothing => Some(Vec::new()),
        };
        self.path = path;
        self.bridge.update(cx, |bridge, _| {
            if let Some(points) = points {
                bridge.set_planned_path(&points);
            }
            bridge.set_drive(state);
        });
    }
}

fn field_pose(pose: dash_core::autos::Pose) -> FieldPose {
    FieldPose {
        x: pose.x,
        y: pose.y,
        heading: pose.heading,
    }
}

/// `--log-3d=SECONDS`: prints the numbers of every view this often.
pub fn log_every(period: Duration) {
    if LOG_EVERY.set(period).is_ok() {
        host::present::install();
    }
}

fn log_stats(view: &Entity<View3d>, cx: &mut App) {
    let Some(&period) = LOG_EVERY.get() else {
        return;
    };
    let view = view.downgrade();
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(period).await;
            let Ok(lines) = view.read_with(cx, |view, _| view.stats_lines()) else {
                return;
            };
            eprintln!("3d: {}", lines.join(" | "));
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use dash_core::drive_state::DriveState;
    use protocol::DriveMode;

    use super::view_mode;

    #[test]
    fn a_stop_keeps_the_view_and_a_start_in_one_picks_it() {
        use DriveState::*;
        let views = |states: &[DriveState]| {
            let mut before = None;
            for &state in states {
                before = Some(view_mode(Some(state), before));
            }
            before.unwrap()
        };
        assert_eq!(views(&[Parked, Auto, Hold]), DriveMode::Ai);
        assert_eq!(views(&[Parked, Auto, Hold, Human, Fault]), DriveMode::Human);
        assert_eq!(views(&[Human, Fsd, Fault]), DriveMode::Ai);
        assert_eq!(views(&[Human, Estop]), DriveMode::Human);
        assert_eq!(views(&[Parked, Estop]), DriveMode::Parked);
        assert_eq!(views(&[Hold]), DriveMode::Ai);
        assert_eq!(views(&[Fault]), DriveMode::Human);
        assert_eq!(view_mode(None, None), DriveMode::Parked);
    }
}
