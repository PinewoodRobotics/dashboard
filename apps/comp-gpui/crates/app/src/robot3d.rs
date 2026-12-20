//! The 3D view's renderer process for this app, and what it is told: who drives, where the robot
//! is and the path ahead. The views themselves are `host::view3d::View3d`s in the HUD.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use dash_core::drive_state::DriveState;
use dash_core::path_ahead::RouteAhead;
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
    let (robot, field) = (config.robot_glb.display(), config.field_glb.display());
    eprintln!("comp-gpui: 3D models {robot} and {field}");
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
    /// The whole route of an auto that is previewed before the match.
    Route(String, Alliance),
    /// The next few seconds of the auto the robot runs.
    AutoAhead(String, Alliance),
    Demo,
}

/// What the path shows. Only software that drives, or would drive if engaged, has a path, and
/// today's topics carry no planner, so a person driving a real robot has none.
fn path_source(
    preview: Option<(&str, Alliance)>,
    demo: bool,
    state: Option<DriveState>,
    is_red: Option<bool>,
    auto: &str,
) -> PathSource {
    if let Some((auto, alliance)) = preview {
        return PathSource::Route(auto.to_owned(), alliance);
    }
    match state {
        Some(DriveState::Human | DriveState::Fsd | DriveState::Auto) if demo => PathSource::Demo,
        Some(DriveState::Auto) => match is_red {
            Some(is_red) => PathSource::AutoAhead(auto.to_owned(), Alliance::from_red(is_red)),
            None => PathSource::Nothing,
        },
        _ => PathSource::Nothing,
    }
}

struct AutoRoute {
    points: Vec<[f32; 2]>,
    dt: f64,
    since: Instant,
    ahead: RouteAhead,
}

pub struct Robot3d {
    bridge: Entity<Bridge3d>,
    has_models: bool,
    data: Entity<MockData>,
    autos: Entity<AutoService>,
    path: PathSource,
    route: Option<AutoRoute>,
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
            route: None,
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
        let state = match preview {
            Some(frame) => protocol::DriveState {
                mode: DriveMode::Ai,
                is_red: Some(frame.alliance.is_red()),
                pose: Some(field_pose(frame.state.pose)),
                pose_trusted: true,
            },
            None => protocol::DriveState {
                mode,
                is_red: drive.is_red,
                pose: drive.pose.map(field_pose),
                pose_trusted: drive.pose_is_live,
            },
        };
        let path = path_source(
            preview.map(|frame| (frame.auto.as_str(), frame.alliance)),
            data.demo,
            drive.state,
            drive.is_red,
            &autos.inputs.confirmed_auto,
        );
        if path != self.path {
            self.route = match &path {
                PathSource::AutoAhead(auto, alliance) => Some(AutoRoute {
                    points: autos.field_path(auto, *alliance),
                    dt: autos.field_path_dt(auto),
                    since: Instant::now(),
                    ahead: RouteAhead::default(),
                }),
                _ => None,
            };
        }
        let points = match &path {
            PathSource::Nothing => Some((Vec::new(), false)),
            PathSource::Route(..) if path == self.path => None,
            PathSource::Route(auto, alliance) => Some((autos.field_path(auto, *alliance), false)),
            PathSource::Demo => Some((data.demo_at.path().to_vec(), true)),
            PathSource::AutoAhead(..) => self.route.as_mut().map(|route| {
                let robot = drive.pose.filter(|_| drive.pose_is_live);
                let window = robot.map_or(&[][..], |pose| {
                    let elapsed = route.since.elapsed().as_secs_f64();
                    route.ahead.window(&route.points, route.dt, [pose.x, pose.y], elapsed)
                });
                (window.to_vec(), true)
            }),
        };
        self.path = path;
        self.bridge.update(cx, |bridge, _| {
            if let Some((points, rolling)) = points {
                bridge.set_planned_path(&points, rolling);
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

    use super::{PathSource, path_source, view_mode};
    use dash_core::playback::Alliance;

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

    #[test]
    fn only_software_that_drives_has_a_path_and_parked_after_a_match_has_none() {
        use DriveState::*;
        let robot = |state| path_source(None, false, Some(state), Some(true), "Left");
        let ahead = PathSource::AutoAhead("Left".into(), Alliance::Red);
        assert_eq!(robot(Auto), ahead);
        for state in [Parked, Hold, Human, Fsd, Test, Fault, Estop] {
            assert_eq!(robot(state), PathSource::Nothing, "{state:?}");
        }
        assert_eq!(path_source(None, false, Some(Auto), None, "Left"), PathSource::Nothing);
        assert_eq!(path_source(None, false, None, Some(true), "Left"), PathSource::Nothing);

        let demo = |state| path_source(None, true, Some(state), Some(false), "Left");
        for state in [Human, Fsd, Auto] {
            assert_eq!(demo(state), PathSource::Demo, "{state:?}");
        }
        for state in [Parked, Hold, Test, Fault, Estop] {
            assert_eq!(demo(state), PathSource::Nothing, "{state:?}");
        }

        let preview = Some(("Right", Alliance::Blue));
        let route = PathSource::Route("Right".into(), Alliance::Blue);
        assert_eq!(path_source(preview, false, Some(Parked), Some(true), "Left"), route);
        assert_eq!(path_source(preview, false, None, None, ""), route);
    }
}
