//! The 3D view's renderer process for this app, and what it is told: who drives, where the robot
//! is, the path ahead, the other robots and the balls. The views themselves are `host::view3d::View3d`s in
//! the HUD.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use dash_core::dash::model::ROBOTS_EXTRAPOLATE_MAX_US;
use dash_core::dash::{ContactKind, DriveState, PathShown, RobotsView};
use dash_core::path_ahead::RouteAhead;
use dash_core::playback::Alliance;
use gpui_kit::*;
use host::bridge3d::{Bridge3d, Launched};
use host::renderer::RendererConfig;
use host::view3d::View3d;
use protocol::{
    Bumpers, DriveMode, FieldPose, OtherRobot, ROBOTS_VERSION, RobotContact, Robots, Scene,
};

use crate::autos::AutoService;
use crate::mock::MockData;
use crate::wake::Signal;

const FPS: u32 = 120;
/// The model fades the other robots out by its clock, which runs whether or not data arrives.
const ROBOTS_EVERY: Duration = Duration::from_millis(16);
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
    let config = RendererConfig::from_env();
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
    Some(Renderer {
        launched,
        has_models,
    })
}

#[cfg(test)]
impl Renderer {
    pub fn that_never_starts() -> Self {
        let config = RendererConfig {
            binary: "no-such-renderer".into(),
            robot_glb: Default::default(),
            robot_far_glb: None,
            field_glb: Default::default(),
            extra_args: Vec::new(),
        };
        Self {
            launched: Launched::start(config).unwrap(),
            has_models: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
enum PathSource {
    #[default]
    Nothing,
    /// The whole route of an auto that is previewed before the match.
    Route(String, Alliance),
    /// The next few seconds of the auto the robot runs, cut from its route while the robot
    /// publishes no `/dash/path`.
    AutoAhead(String, Alliance),
    /// The robot's own `/dash/path`.
    Rolling(Vec<[f32; 2]>),
}

/// What the path shows: the touchscreen's preview before the match, else what the `/dash` model
/// says to draw. Its colour follows the drive mode sent with it.
fn path_source(
    preview: Option<(&str, Alliance)>,
    shown: PathShown,
    is_red: Option<bool>,
    auto: &str,
) -> PathSource {
    if let Some((auto, alliance)) = preview {
        return PathSource::Route(auto.to_owned(), alliance);
    }
    match shown {
        PathShown::Rolling(points) => PathSource::Rolling(points),
        PathShown::AutoAhead if !auto.is_empty() => match is_red {
            Some(is_red) => PathSource::AutoAhead(auto.to_owned(), Alliance::from_red(is_red)),
            None => PathSource::Nothing,
        },
        PathShown::AutoAhead | PathShown::Nothing => PathSource::Nothing,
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
    /// The server time of the `/dash/robots` value last sent, and its wall-clock time.
    robots_value: Option<(i64, u64)>,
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
        let stirred = Signal::default();
        let notify = stirred.clone();
        cx.observe(&data, move |this: &mut Robot3d, _, cx| {
            this.send(cx);
            notify.notify();
        })
        .detach();
        cx.observe(&autos, |this: &mut Robot3d, _, cx| this.send(cx))
            .detach();
        cx.spawn(async move |this: WeakEntity<Robot3d>, cx: &mut AsyncApp| {
            let mut resting = false;
            loop {
                stirred.tick(ROBOTS_EVERY, resting, cx).await;
                let sent = this.update(cx, |this, cx| {
                    this.send_robots(cx);
                    this.send_fuel(cx);
                    this.data.read(cx).settled()
                });
                match sent {
                    Ok(settled) => resting = settled,
                    Err(_) => break,
                }
            }
        })
        .detach();
        let mut this = Robot3d {
            bridge,
            has_models: renderer.has_models,
            data,
            autos,
            path: PathSource::Nothing,
            route: None,
            mode: None,
            robots_value: None,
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

    pub fn has_models(&self) -> bool {
        self.has_models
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
            .and_then(|overlay| overlay.mirror.as_ref());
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
            data.dash.path_shown(),
            drive.is_red,
            &autos.inputs.confirmed_auto,
        );
        let changed = path != self.path;
        if changed {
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
        let preview_points;
        let points: Option<(&[[f32; 2]], bool)> = match &path {
            PathSource::AutoAhead(..) => self.route.as_mut().map(|route| {
                let robot = drive.pose.filter(|_| drive.pose_is_live);
                let window = robot.map_or(&[][..], |pose| {
                    let elapsed = route.since.elapsed().as_secs_f64();
                    route
                        .ahead
                        .window(&route.points, route.dt, [pose.x, pose.y], elapsed)
                });
                (window, true)
            }),
            _ if !changed => None,
            PathSource::Nothing => Some((&[], false)),
            PathSource::Route(auto, alliance) => {
                preview_points = autos.field_path(auto, *alliance);
                Some((&preview_points, false))
            }
            PathSource::Rolling(points) => Some((points, true)),
        };
        self.bridge.update(cx, |bridge, _| {
            // Before the path, which would otherwise appear in the color of the last mode.
            bridge.set_drive(state);
            if let Some((points, rolling)) = points {
                bridge.set_planned_path(points, rolling);
            }
        });
        self.path = path;
        self.send_robots(cx);
        self.send_fuel(cx);
    }

    fn send_fuel(&mut self, cx: &mut Context<Self>) {
        let map = self.data.read(cx).dash.fuel().cloned();
        let balls = map.as_ref().map_or(&[][..], |map| &map.balls_20th);
        self.bridge.update(cx, |bridge, _| bridge.set_fuel(balls));
    }

    fn send_robots(&mut self, cx: &mut Context<Self>) {
        let data = self.data.read(cx);
        let dash = &data.dash;
        let view = dash.robots();
        let value = dash.robots_value().map(|r| (r.server_us, r.at_us));
        let at_us = match (value, self.robots_value) {
            (Some((server_us, _)), Some((sent, wall))) if server_us == sent => wall,
            (Some((server_us, at_us)), _) => {
                let age_us = (dash.now_us() - at_us).max(0) as u64;
                let wall = protocol::now_us().saturating_sub(age_us);
                self.robots_value = Some((server_us, wall));
                wall
            }
            (None, _) => 0,
        };
        let robots = robots_message(&view, at_us, data.drive.state);
        self.bridge
            .update(cx, |bridge, _| bridge.set_robots(robots));
    }
}

/// The other robots as the `/dash` model says to draw them, at the positions of their value
/// (`at_us`, wall clock), for the renderer to carry forward. Contact is cued only while software
/// drives (section 9.3).
fn robots_message(view: &RobotsView, at_us: u64, state: Option<DriveState>) -> Robots {
    if view.robots.is_empty() || view.opacity <= 0.0 {
        return Robots::none();
    }
    let software_drives = matches!(state, Some(DriveState::Auto | DriveState::Fsd));
    let robots = view
        .robots
        .iter()
        .map(|robot| OtherRobot {
            id: robot.id,
            bumpers: match robot.alliance {
                dash_core::dash::Alliance::Red => Bumpers::Red,
                dash_core::dash::Alliance::Blue => Bumpers::Blue,
                dash_core::dash::Alliance::Unknown | dash_core::dash::Alliance::Other(_) => {
                    Bumpers::Unknown
                }
            },
            position: robot.wire.position_m(),
            velocity: robot.velocity_mps,
            heading: robot.heading_rad,
            sigma_m: robot.sigma_m as f32,
            confidence: robot.confidence.map(|c| c as f32),
            coasting: robot.coasting,
            contact: match robot.contact.filter(|_| software_drives) {
                Some(ContactKind::Robot) => Some(RobotContact::Robot),
                Some(ContactKind::Partner) => Some(RobotContact::Partner),
                _ => None,
            },
        })
        .collect();
    Robots {
        version: ROBOTS_VERSION,
        at_us,
        extrapolate_s: ROBOTS_EXTRAPOLATE_MAX_US as f32 / 1e6,
        opacity: view.opacity,
        robots,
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
    use std::sync::Arc;

    use dash_core::dash::model::Sample;
    use dash_core::dash::{DriveState, PathShown};
    use gpui::TestAppContext;
    use gpui_kit::AppContext as _;
    use protocol::DriveMode;

    use super::{PathSource, Renderer, path_source, robots_message, view_mode};
    use crate::mock::{MockData, Scenario};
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
    fn the_model_decides_the_path_and_a_preview_overrides_it() {
        let ahead = PathSource::AutoAhead("Left".into(), Alliance::Red);
        assert_eq!(
            path_source(None, PathShown::AutoAhead, Some(true), "Left"),
            ahead
        );
        assert_eq!(
            path_source(None, PathShown::AutoAhead, None, "Left"),
            PathSource::Nothing
        );
        assert_eq!(
            path_source(None, PathShown::AutoAhead, Some(true), ""),
            PathSource::Nothing
        );
        assert_eq!(
            path_source(None, PathShown::Nothing, Some(true), "Left"),
            PathSource::Nothing
        );
        let points = vec![[1.0, 2.0], [1.5, 2.0]];
        assert_eq!(
            path_source(None, PathShown::Rolling(points.clone()), Some(true), "Left"),
            PathSource::Rolling(points.clone())
        );

        let preview = Some(("Right", Alliance::Blue));
        let route = PathSource::Route("Right".into(), Alliance::Blue);
        assert_eq!(
            path_source(preview, PathShown::Rolling(points), Some(true), "Left"),
            route
        );
        assert_eq!(path_source(preview, PathShown::Nothing, None, ""), route);
    }

    #[test]
    fn the_renderer_gets_the_ball_map_the_model_shows() {
        let mut cx = TestAppContext::single();
        let data = cx.update(|cx| {
            let data = cx.new(|_| MockData::new(Scenario::Teleop));
            crate::autos::init(data.clone(), None, cx);
            let autos = crate::autos::service(cx);
            super::install(Renderer::that_never_starts(), data.clone(), autos, cx);
            data
        });
        let sent = |cx: &mut TestAppContext| {
            cx.run_until_parked();
            cx.update(|cx| {
                let robot = super::try_get(cx).unwrap();
                robot.read(cx).bridge().read(cx).fuel().to_vec()
            })
        };
        let first = cx.update(|cx| data.read(cx).dash.fuel().unwrap().clone());
        assert_eq!(sent(&mut cx), first.balls_20th);

        let mut next = (*first).clone();
        next.balls_20th[70] = first.balls_20th[70].wrapping_add(9);
        cx.update(|cx| {
            data.update(cx, |data, cx| {
                data.put(Sample::Fuel(Arc::new(next.clone())));
                cx.notify();
            })
        });
        assert_eq!(sent(&mut cx), next.balls_20th);

        cx.update(|cx| {
            data.update(cx, |data, cx| {
                data.connect_robot(false);
                cx.notify();
            })
        });
        assert!(sent(&mut cx).is_empty());
    }

    fn tracked(
        wire: dash_core::dash::wire::DashRobot,
        contact: Option<dash_core::dash::ContactKind>,
    ) -> dash_core::dash::TrackedRobot {
        let [x, y] = wire.position_m();
        dash_core::dash::TrackedRobot {
            id: wire.id,
            alliance: wire.alliance,
            position_m: [x + 0.1, y],
            velocity_mps: wire.velocity_mps(),
            heading_rad: wire.heading_rad(),
            sigma_m: wire.sigma_m(),
            confidence: wire.confidence(),
            age_s: wire.age_s(),
            coasting: wire.age_s() > 0.5,
            contact,
            wire,
        }
    }

    #[test]
    fn robots_go_to_the_renderer_as_their_value_says() {
        use dash_core::dash::wire::DashRobot;
        use dash_core::dash::{Alliance as Bumper, ContactKind, RobotsView};
        use protocol::{Bumpers, ROBOTS_VERSION, RobotContact, Robots};

        let wire = |id, alliance, heading_2deg| DashRobot {
            id,
            alliance,
            x_cm: 512,
            y_cm: -30,
            vx_dmps: 10,
            vy_dmps: -128,
            heading_2deg,
            sigma_5cm: 3,
            conf_pct: 40,
            age_ds: 7,
        };
        let view = RobotsView {
            robots: vec![
                tracked(wire(3, Bumper::Red, -128), Some(ContactKind::Robot)),
                tracked(wire(4, Bumper::Other(7), 45), None),
            ],
            opacity: 0.75,
        };
        let sent = robots_message(&view, 1_000_000, Some(DriveState::Fsd));
        assert_eq!(sent.version, ROBOTS_VERSION);
        assert_eq!((sent.at_us, sent.opacity), (1_000_000, 0.75));
        assert!((sent.extrapolate_s - 0.3).abs() < 1e-6);
        let [a, b] = [sent.robots[0], sent.robots[1]];
        assert_eq!(a.position, [5.12, -0.3], "the value's, not carried forward");
        assert_eq!(a.velocity, None, "-128 on one component");
        assert_eq!((a.bumpers, b.bumpers), (Bumpers::Red, Bumpers::Unknown));
        assert_eq!(a.heading, None);
        assert!((b.heading.unwrap() - 90f64.to_radians()).abs() < 1e-9);
        assert!((a.sigma_m - 0.15).abs() < 1e-6 && (a.confidence.unwrap() - 0.4).abs() < 1e-6);
        assert!(a.coasting);
        assert_eq!((a.contact, b.contact), (Some(RobotContact::Robot), None));

        for state in [Some(DriveState::Human), Some(DriveState::Hold), None] {
            let sent = robots_message(&view, 1_000_000, state);
            assert_eq!(sent.robots[0].contact, None, "{state:?}");
        }
        let auto = robots_message(&view, 1_000_000, Some(DriveState::Auto));
        assert_eq!(auto.robots[0].contact, Some(RobotContact::Robot));

        let gone = RobotsView {
            robots: Vec::new(),
            opacity: 1.0,
        };
        assert_eq!(
            robots_message(&gone, 5, Some(DriveState::Fsd)),
            Robots::none()
        );
    }
}
