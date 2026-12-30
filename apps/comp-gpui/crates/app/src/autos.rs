//! The app's auto stack, one per process like Godot's `/root/Autos`: the auto library and shared
//! preview clock ([`AutosModel`]) and the robot selection through `/dash/cmd` ([`AutoSelect`]),
//! sent to the live NT link (`MockData::nt_link`) or else the mock robot in [`MockData`]. The Auto
//! tab, its preview and the Settings tab's export box read it through [`service`]; the HUD reads
//! `model.hud()` and `model.hud_overlay()` the same way.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dash_core::autos::{AutosModel, ExportSource, Freshness, LivePose, PreviewInputs};
use dash_core::dash::auto_select::{self as sel, AutoSelect, NONE, Status};
use dash_core::dash::command::{Answer, CmdSink, Commander};
use dash_core::dash::wire::{AckResult, DashClock, DashMotion, DashState, Drive, Period};
use dash_core::dash::{DashModel, DriveState, Sample};
use dash_core::playback::StartPoseLevel;
use gpui_kit::*;

use crate::mock::{Answers, MockData, base_autos};
use crate::wake::Signal;

/// A recorded run takes no commands.
struct NoRobot;

impl CmdSink for NoRobot {
    fn send_cmd(&mut self, _: Vec<String>, _: Option<std::time::Instant>) -> bool {
        false
    }
}

const TICK: Duration = Duration::from_millis(20);
/// The preview pauses once the Auto tab has not drawn for this long (Godot
/// pauses it when the panel leaves the tree). A preview started while the
/// tab never drew (a HUD-only fixture) keeps playing, as Godot's does.
const HIDDEN_AFTER: Duration = Duration::from_millis(250);

/// Godot's touch_auto_* and hud_auto_* fixtures (data/fixtures), applied over the pre-match robot.
#[derive(Clone, Debug, Default)]
pub struct Fixture {
    pub name: String,
    /// The robot's selected auto; `None` keeps the mock robot's.
    pub robot_auto: Option<String>,
    pub drive: Option<DriveState>,
    pub options: Option<Vec<String>>,
    pub view_auto: Option<String>,
    pub export_age_s: Option<f64>,
    pub preview_t: Option<f64>,
    pub playing: bool,
    /// Loaded instead of the built-in export.
    pub export: Option<ExportSource>,
    pub answers: bool,
    pub nt_down: bool,
    /// None: the robot is not localized, so there is no start check.
    pub pose: Option<(f32, f32, f32)>,
    pub attempt: Option<(String, Answer)>,
    pub restarted_from: Option<String>,
}

impl Fixture {
    pub fn parse(name: &str) -> Option<Self> {
        let mut f = Fixture {
            name: name.to_owned(),
            pose: Some((2.0, 4.03, 0.0)),
            ..Default::default()
        };
        let s = |v: &str| Some(v.to_owned());
        match name {
            "touch_tab_auto" | "touch_auto_selected" => {}
            "touch_auto_locked" => {
                f.drive = Some(DriveState::Human);
                f.view_auto = s("Ball Shooter Right");
            }
            "touch_auto_restarted" => {
                f.restarted_from = s("Climber Right Left");
            }
            "touch_auto_invalid" => {
                f.options = Some(vec!["Ball Shooter Right".into(), "Stay And Shoot".into()]);
                f.robot_auto = s("");
                f.attempt = Some(("Ball Shooter Left".into(), Answer::Acked(AckResult::BadArguments)));
            }
            "touch_auto_none" => f.robot_auto = s(""),
            "touch_auto_robot_only" => {
                let mut v = base_autos();
                v.push("Two Piece Outpost".into());
                f.options = Some(v);
                f.view_auto = s("Two Piece Outpost");
            }
            "touch_auto_long_names" => {
                f.robot_auto = s("Move Forward And Shoot Center");
                f.view_auto = s("Move Forward And Shoot Center");
            }
            "touch_auto_export_old" => {
                f.view_auto = s("Ball Shooter Left");
                f.export_age_s = Some(432_000.0);
            }
            "touch_auto_start_off" => {
                f.pose = Some((3.1, 4.6, 0.6));
            }
            "touch_auto_playing" => {
                f.preview_t = Some(3.2);
                f.playing = true;
            }
            "touch_auto_scrubbed" => {
                f.view_auto = s("Climber Right Right");
                f.preview_t = Some(6.0);
            }
            "touch_auto_sending" => {
                f.attempt = Some(("Climber Right Right".into(), Answer::Waiting));
            }
            "touch_auto_no_answer" => {
                f.attempt = Some(("Climber Right Right".into(), Answer::NoAnswer));
            }
            "touch_auto_refused" => {
                f.attempt = Some(("Climber Right Right".into(), Answer::Acked(AckResult::NotAllowed)));
            }
            "touch_auto_restarted_before_answer" => {
                f.attempt = Some(("Climber Right Right".into(), Answer::RobotRestarted));
            }
            "touch_auto_many" => {
                let mut v = base_autos();
                v.extend((1..=10).map(|i| format!("Two Piece Outpost Variant {i}")));
                f.options = Some(v);
            }
            "touch_auto_empty" => {
                f.robot_auto = s("");
                f.options = Some(Vec::new());
                f.export = Some(ExportSource::Dir(
                    concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/empty-export").into(),
                ));
            }
            "touch_auto_load_failed" => {
                f.robot_auto = s("");
                f.options = Some(Vec::new());
                f.export = Some(ExportSource::Dir("missing".into()));
            }
            "touch_auto_disconnected" => {
                f.nt_down = true;
            }
            "touch_auto_live" => {
                f.answers = true;
            }
            "hud_auto_path" | "hud_auto_start_off" | "hud_auto_mirror" | "hud_auto_gone" => {
                f.robot_auto = s("Move Forward And Shoot Center");
                f.pose = Some(if name == "hud_auto_start_off" {
                    (1.5, 3.3, 1.8)
                } else {
                    (3.37, 4.03, 2.36)
                });
                if matches!(name, "hud_auto_mirror" | "hud_auto_gone") {
                    f.view_auto = s("Ball Shooter Left");
                    f.preview_t = Some(9.0);
                    f.playing = true;
                }
                if name == "hud_auto_gone" {
                    f.drive = Some(DriveState::Auto);
                }
            }
            _ => return None,
        }
        Some(f)
    }

    fn apply(&self, d: &mut MockData) {
        d.robot.answers = if self.answers { Answers::Robot } else { Answers::Nothing };
        if let Some(options) = &self.options {
            d.robot.options = options.clone();
        }
        if let Some(auto) = &self.robot_auto {
            d.robot.selected = auto.clone();
        }
        let now = d.now_us();
        d.dash = DashModel::new();
        d.dash.step(now);
        d.dash.set_connected(true);
        d.connect_robot(true);
        let drive = self.drive.unwrap_or(DriveState::Parked);
        d.put(Sample::State(DashState {
            drive: Drive::Known(drive),
            is_red: Some(false),
        }));
        d.put(Sample::Clock(if drive == DriveState::Auto {
            DashClock {
                period: Period::Auto,
                running: true,
                remaining_s: 15,
            }
        } else {
            DashClock::NONE
        }));
        let motion = match self.pose {
            Some((x, y, heading)) => DashMotion {
                x,
                y,
                heading,
                localized: true,
                ..Default::default()
            },
            None => DashMotion::default(),
        };
        d.put(Sample::Motion(motion));
        if self.nt_down {
            d.dash.set_connected(false);
            d.nt = crate::mock::lost_diagnostics(&d.nt);
        }
        d.refresh_drive();
    }

    fn apply_selection(&self, s: &mut AutoSelect, d: &MockData) {
        if let Some((choice, answer)) = &self.attempt {
            s.force_attempt(choice, *answer, d.robot.boot_id, d.now_us());
        }
        if let Some(was) = &self.restarted_from {
            s.force_restart(was);
        }
    }
}

/// What a newly opened Auto tab starts on (fixtures).
#[derive(Clone, Debug, Default)]
pub struct TabStart {
    pub view: Option<String>,
}

/// The robot model as of the last change to what the selection shows of it. The Auto tab reads
/// this copy because GPUI redraws a window for every notify of an entity it read, and `MockData`
/// notifies for every robot value.
struct Shown {
    dash: DashModel,
    now_us: i64,
    status: Status,
    active: String,
    pending: Option<String>,
}

impl Shown {
    fn new(select: &AutoSelect, m: &DashModel, now_us: i64) -> Self {
        Self {
            dash: m.clone(),
            now_us,
            status: select.status(m, now_us),
            active: select.active_name(m),
            pending: select.pending().map(str::to_owned),
        }
    }

    fn is_current(&self, select: &AutoSelect, m: &DashModel, now_us: i64) -> bool {
        let robot = |m: &DashModel| {
            (
                m.connected(),
                m.is_live(),
                m.auto_live(),
                m.auto_selected_live(),
                m.drive_state(),
            )
        };
        robot(&self.dash) == robot(m)
            && self.dash.auto_selected() == m.auto_selected()
            && self.dash.auto_options() == m.auto_options()
            && self.pending.as_deref() == select.pending()
            && self.status == select.status(m, now_us)
            && self.active == select.active_name(m)
    }
}

/// Notifies only when something the Auto tab or the 3D view shows of it changed.
pub struct AutoService {
    pub model: AutosModel,
    pub select: AutoSelect,
    data: Entity<MockData>,
    shown: Shown,
    epoch: Instant,
    tab_seen: Option<Instant>,
    pub tab_start: TabStart,
    previews: HashMap<String, Option<Arc<RenderImage>>>,
}

struct ServiceHandle(Entity<AutoService>);

impl Global for ServiceHandle {}

pub fn service(cx: &App) -> Entity<AutoService> {
    cx.global::<ServiceHandle>().0.clone()
}

pub fn try_service(cx: &App) -> Option<Entity<AutoService>> {
    cx.try_global::<ServiceHandle>().map(|h| h.0.clone())
}

/// Creates the service and starts its update loop. Call once at startup.
pub fn init(data: Entity<MockData>, fixture: Option<Fixture>, cx: &mut App) {
    let svc = cx.new(|cx| AutoService::new(data, fixture, cx));
    cx.set_global(ServiceHandle(svc.clone()));
    let weak = svc.downgrade();
    let stirred = Signal::default();
    let notify = stirred.clone();
    cx.observe(&svc, move |_, _| notify.notify()).detach();
    let notify = stirred.clone();
    cx.observe(&svc.read(cx).data.clone(), move |_, _| notify.notify()).detach();
    cx.spawn(async move |cx| {
        let mut resting = false;
        loop {
            stirred.tick(TICK, resting, cx).await;
            let Some(svc) = weak.upgrade() else { break };
            resting = svc.update(cx, |s, cx| {
                s.tick(cx);
                !s.model.clock.active() && s.data.read(cx).settled()
            });
        }
    })
    .detach();
}

fn now_unix() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

fn library_names(model: &AutosModel) -> Vec<String> {
    model.library.names().into_iter().map(String::from).collect()
}

impl AutoService {
    fn new(data: Entity<MockData>, fixture: Option<Fixture>, cx: &mut Context<Self>) -> Self {
        let mut model = match fixture.as_ref().and_then(|f| f.export.clone()) {
            Some(export) => AutosModel::new(vec![export]),
            None => AutosModel::with_event_dir(None),
        };
        let mut select = AutoSelect::new(Commander::from_time());
        select.set_library(library_names(&model));
        if let Some(f) = &fixture {
            data.update(cx, |d, _| f.apply(d));
            f.apply_selection(&mut select, data.read(cx));
            model.export_age_override_s = Some(f.export_age_s.unwrap_or(3600.0));
        }
        let tab_start = TabStart {
            view: fixture.as_ref().and_then(|f| f.view_auto.clone()),
        };
        cx.observe(&data, |this, data, cx| {
            let d = data.read(cx);
            let now = d.now_us();
            if !this.shown.is_current(&this.select, &d.dash, now) {
                this.shown = Shown::new(&this.select, &d.dash, now);
                cx.notify();
            }
        })
        .detach();
        let shown = {
            let d = data.read(cx);
            Shown::new(&select, &d.dash, d.now_us())
        };
        let mut this = Self {
            shown,
            model,
            select,
            data,
            epoch: Instant::now(),
            tab_seen: None,
            tab_start,
            previews: HashMap::new(),
        };
        this.tick(cx);
        if let Some(f) = &fixture {
            let view = f
                .view_auto
                .clone()
                .unwrap_or_else(|| this.read(|s, m, _| s.active_name(m)));
            if (f.preview_t.is_some() || f.playing) && this.model.library.get_auto(&view).is_some()
            {
                this.model.set_preview(&view);
                this.model.clock.seek(f.preview_t.unwrap_or(0.0));
                if f.playing {
                    let t = this.model.clock.t;
                    this.model.clock.play();
                    this.model.clock.seek(t);
                }
                this.model.refresh();
            }
        }
        this
    }

    pub fn now_us(&self) -> i64 {
        self.epoch.elapsed().as_micros() as i64
    }

    /// The Auto tab drew this frame; the preview keeps playing while it does.
    pub fn note_tab_drawn(&mut self) {
        self.tab_seen = Some(Instant::now());
    }

    /// Reads the selection against the robot model, with the model's time. Only what
    /// [`Shown::is_current`] compares is up to date in that model.
    pub fn read<R>(&self, f: impl FnOnce(&AutoSelect, &DashModel, i64) -> R) -> R {
        f(&self.select, &self.shown.dash, self.shown.now_us)
    }

    fn start_shown(&self) -> Option<(StartPoseLevel, String)> {
        let m = &self.model;
        let check = m.inputs.pre_match.then(|| m.start_check(m.preview_name()));
        check.flatten().map(|c| (c.level, c.text()))
    }

    pub fn select(&mut self, choice: &str, cx: &mut Context<Self>) -> bool {
        let (select, shown) = (&mut self.select, &mut self.shown);
        let sent = self.data.update(cx, |d, cx| {
            let now = d.now_us();
            d.stirred = Instant::now();
            d.dash.step(now);
            let sent = match d.nt_link.clone() {
                Some(nt) => select.select(&mut *nt.borrow_mut(), &d.dash, choice, now),
                None if d.replay.is_some() => select.select(&mut NoRobot, &d.dash, choice, now),
                None => select.select(&mut d.robot, &d.dash, choice, now),
            };
            *shown = Shown::new(select, &d.dash, now);
            cx.notify();
            sent
        });
        cx.notify();
        sent
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.model.reload();
        self.select.set_library(library_names(&self.model));
        cx.notify();
    }

    pub fn freshness(&self, _cx: &App) -> Option<Freshness> {
        self.model.freshness(None, now_unix())
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        let now = self.now_us();
        let mut changed = false;
        let (select, shown) = (&mut self.select, &mut self.shown);
        let inputs = self.data.update(cx, |d, cx| {
            let auto_before = d.dash.auto_selected().map(str::to_owned);
            let acks_before = d.dash.acks().count();
            let drive_before = d.dash.drive_state();
            let new_fuel = d.run_mock_robot();
            if new_fuel
                || d.dash.auto_selected().map(str::to_owned) != auto_before
                || d.dash.acks().count() != acks_before
                || d.dash.drive_state() != drive_before
            {
                cx.notify();
            }
            let t = d.now_us();
            d.dash.step(t);
            select.update(&d.dash, t);
            if !shown.is_current(select, &d.dash, t) {
                *shown = Shown::new(select, &d.dash, t);
                changed = true;
            }
            let robot = d.dash.robot();
            let live = d.dash.is_live();
            let confirmed = select
                .robot_auto(&d.dash)
                .filter(|r| r != NONE)
                .and_then(|r| {
                    sel::find_match(&r, &select.names)
                        .map(str::to_owned)
                        .or_else(|| sel::find_match(&r, &select.robot_only_names(&d.dash)).map(str::to_owned))
                })
                .unwrap_or_default();
            PreviewInputs {
                alliance_red: if live { robot.is_red } else { None },
                pre_match: robot.state.is_none_or(|s| s == DriveState::Parked),
                confirmed_auto: confirmed,
                robot_pose: robot.pose.filter(|_| live).map(|pose| LivePose {
                    pose,
                    valid: robot.pose_is_live,
                }),
            }
        });
        if self.model.inputs != inputs {
            let start = self.start_shown();
            let valid = |i: &PreviewInputs| i.robot_pose.map(|p| p.valid);
            let pose_only = valid(&self.model.inputs) == valid(&inputs)
                && self.model.inputs
                    == PreviewInputs {
                        robot_pose: self.model.inputs.robot_pose,
                        ..inputs.clone()
                    };
            self.model.inputs = inputs;
            self.model.refresh();
            changed |= !pose_only || self.start_shown() != start;
        }

        let unseen = self.tab_seen.map_or(Duration::ZERO, |t| t.elapsed());
        if self.model.clock.active() && unseen > 2 * TICK {
            // A finger resting on the scrub bar changes nothing, so ask the tab whether it is there.
            changed = true;
        }
        if unseen > HIDDEN_AFTER && self.model.clock.active() {
            self.model.clock.pause();
            self.model.clock.end_scrub();
            self.model.refresh();
            changed = true;
        }
        if self.model.clock.playing {
            self.model.step(now);
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    /// The first frame of the web's path-overview GIF for `auto`, which
    /// stands where the realtime 3D preview will go.
    pub fn preview_image(&mut self, auto: &str) -> Option<Arc<RenderImage>> {
        if let Some(img) = self.previews.get(auto) {
            return img.clone();
        }
        let img = crate::assets::path_overview_png(auto).and_then(decode_png);
        self.previews.insert(auto.to_owned(), img.clone());
        img
    }
}

fn decode_png(png: &[u8]) -> Option<Arc<RenderImage>> {
    let mut buf = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .ok()?
        .into_rgba8();
    for px in buf.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
}

#[cfg(test)]
mod tests {
    use super::decode_png;
    use crate::assets::path_overview_png;

    #[test]
    fn path_overview_frames_are_embedded() {
        for auto in [
            "Ball Shooter Left",
            "Climber Right Middle",
            "Move Forward And Shoot Center",
        ] {
            let png = path_overview_png(auto).unwrap_or_else(|| panic!("{auto} embedded"));
            let img = decode_png(png).unwrap_or_else(|| panic!("{auto} decodes"));
            let size = img.size(0);
            assert_eq!((size.width.0, size.height.0), (877, 454), "{auto}");
        }
        assert!(path_overview_png("Stay And Shoot").is_none());
    }
}
