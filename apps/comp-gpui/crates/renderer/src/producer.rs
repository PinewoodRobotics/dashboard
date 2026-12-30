use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use anyhow::Result;
use bevy::ecs::component::ComponentId;
use bevy::light::AmbientLight;
use bevy::mesh::MeshTag;
use bevy::prelude::*;
use bevy::render::renderer::RenderQueue;
use protocol::{Scene, ToHost, ToProducer};

use crate::field::FieldMaterial;
use crate::fuel_map::FuelMaterial;
use crate::heads_up::HeadsUp;
use crate::link::HostLink;
use crate::model::{LoadedModel, Model, ModelKey};
use crate::options::Options;
use crate::others::OthersMaterial;
use crate::path_line::PathMaterial;
use crate::robot_look::RobotMaterial;
use crate::stage::{RobotPose, StageKind, Stages};
use crate::view::{Pending, View};
use crate::{engine, slot};

/// Once nothing in the scene has changed for this long, views hold their frame until something
/// does. It outlasts every fade and spring that runs on without a change the scene can see, such
/// as the path's retraction.
const SETTLE: Duration = Duration::from_secs(2);

type Placed = (
    &'static Transform,
    Option<&'static Visibility>,
    Option<&'static MeshTag>,
);
type Lens = (
    &'static Projection,
    &'static Camera,
    Option<&'static AmbientLight>,
);

pub enum Event {
    Host(ToProducer),
    Model(ModelKey, Result<LoadedModel>),
    Drawn,
}

pub struct Producer {
    options: Options,
    app: App,
    link: HostLink,
    sender: Sender<Event>,
    events: Receiver<Event>,
    stages: Stages,
    heads_up: HeadsUp,
    heads_up_stepped: Instant,
    views: BTreeMap<u32, View>,
    settled: Vec<ModelKey>,
    gpu_frames: usize,
    last_ready_us: Arc<AtomicU64>,
    started: Instant,
    stats: Stats,
    stirred: Instant,
    print: u64,
    scene: ScenePrint,
}

impl Producer {
    pub fn start(options: Options) -> Result<Self> {
        let started = Instant::now();
        let (sender, events) = mpsc::channel();
        let link = HostLink::connect(options.port, sender.clone())?;
        load(ModelKey::Robot, options.robot.clone(), sender.clone());
        load(ModelKey::Field, options.field.clone(), sender.clone());
        let mut settled = Vec::new();
        match &options.robot_far {
            Some(path) => load(ModelKey::RobotFar, Some(path.clone()), sender.clone()),
            None => settled.push(ModelKey::RobotFar),
        }
        let mut app = engine::start();
        let scene = ScenePrint::new(app.world_mut());
        let stages = Stages::new(app.world_mut());
        let heads_up = HeadsUp::new(options.log_camera, app.world_mut());
        if options.log_stats {
            eprintln!(
                "renderer: engine up in {} ms",
                started.elapsed().as_millis()
            );
        }
        Ok(Self {
            options,
            app,
            link,
            sender,
            events,
            stages,
            heads_up,
            heads_up_stepped: started,
            views: BTreeMap::new(),
            settled,
            gpu_frames: 0,
            last_ready_us: Arc::default(),
            started,
            stats: Stats::default(),
            stirred: started,
            print: 0,
            scene,
        })
    }

    pub fn run(mut self) -> Result<()> {
        loop {
            while let Ok(event) = self.events.try_recv() {
                self.handle(event)?;
            }
            let event = match self.next_wake() {
                Wake::Now => {
                    self.tick()?;
                    continue;
                }
                Wake::OnEvent => self.events.recv().ok(),
                Wake::At(when) => {
                    match self
                        .events
                        .recv_timeout(when.saturating_duration_since(Instant::now()))
                    {
                        Ok(event) => Some(event),
                        Err(RecvTimeoutError::Timeout) => continue,
                        Err(RecvTimeoutError::Disconnected) => None,
                    }
                }
            };
            match event {
                Some(event) => self.handle(event)?,
                None => return Ok(()),
            }
        }
    }

    fn handle(&mut self, event: Event) -> Result<()> {
        match event {
            Event::Host(message) => self.handle_host(message)?,
            Event::Model(key, loaded) => self.add_model(key, loaded),
            Event::Drawn => self.gpu_frames -= 1,
        }
        Ok(())
    }

    fn handle_host(&mut self, message: ToProducer) -> Result<()> {
        if !matches!(message, ToProducer::Ack { .. }) {
            let now = Instant::now();
            if now - self.stirred >= SETTLE {
                for view in self.views.values_mut() {
                    view.wake(now);
                }
            }
            self.stirred = now;
        }
        match message {
            ToProducer::OpenView {
                view: id,
                scene,
                width,
                height,
                fps,
                active,
                ..
            } => {
                let kind = match scene {
                    Scene::Robot if !self.options.color_bars => StageKind::Robot,
                    Scene::Minimap => StageKind::Minimap,
                    Scene::HeadsUp => StageKind::HeadsUp,
                    Scene::Robot | Scene::Cube => StageKind::ColorBars,
                };
                let world = self.app.world_mut();
                if let Some(old) = self.views.remove(&id) {
                    old.close(world);
                    self.heads_up.close_view(id);
                }
                let mut view = View::new(id, kind, self.options.max_ahead, world);
                view.fps = fps;
                view.active = active;
                self.views.insert(id, view);
                self.resize(id, width, height)?;
            }
            ToProducer::Resize {
                view,
                width,
                height,
                ..
            } => self.resize(view, width, height)?,
            ToProducer::SetActive { view, active } => {
                if let Some(view) = self.views.get_mut(&view) {
                    view.active = active;
                }
            }
            ToProducer::CloseView { view: id } => {
                if let Some(view) = self.views.remove(&id) {
                    view.close(self.app.world_mut());
                    self.heads_up.close_view(id);
                }
            }
            ToProducer::Pointer(pointer) => {
                if let Some(view) = self.views.get_mut(&pointer.view) {
                    view.pointer_stamp(pointer.stamp);
                    if view.kind == StageKind::HeadsUp {
                        self.heads_up.pointer(&pointer);
                    }
                }
            }
            ToProducer::Drive(state) => self.heads_up.set_drive(state),
            ToProducer::PlannedPath { points, rolling } => {
                self.heads_up.set_path(&points, rolling);
            }
            ToProducer::Robots(robots) => self.heads_up.set_robots(&robots),
            ToProducer::Fuel { balls_20th } => self.heads_up.set_fuel(&balls_20th),
            ToProducer::Ack {
                view,
                generation,
                slot,
                seq,
                painted,
            } => {
                if let Some(view) = self.views.get_mut(&view) {
                    view.ack(Instant::now(), generation, slot, seq, painted);
                }
            }
        }
        Ok(())
    }

    fn resize(&mut self, id: u32, width: u32, height: u32) -> Result<()> {
        if let Some(view) = self.views.get_mut(&id)
            && let Some(surfaces) = view.resize(UVec2::new(width, height), self.app.world_mut())?
        {
            self.link.send(&surfaces);
        }
        Ok(())
    }

    fn add_model(&mut self, key: ModelKey, loaded: Result<LoadedModel>) {
        match loaded {
            Ok(loaded) => {
                let world = self.app.world_mut();
                let mut model = Model::new(loaded, world);
                self.stages.add_model(key, &model, world);
                self.heads_up.add_model(key, &mut model, world);
                // With no camera on, this update only uploads the new assets.
                self.app.update();
                self.link.status(model.report(key));
                self.stirred = Instant::now();
            }
            Err(error) => self
                .link
                .status(format!("{} failed to load: {error:#}", key.name())),
        }
        self.settled.push(key);
    }

    fn next_wake(&self) -> Wake {
        if self.gpu_frames >= self.options.gpu_frames {
            return Wake::OnEvent;
        }
        let next = self
            .views
            .values()
            .filter(|view| view.can_draw(&self.settled))
            .map(View::due_at)
            .min();
        match next {
            None => Wake::OnEvent,
            Some(due) if due <= Instant::now() => Wake::Now,
            Some(due) => Wake::At(due),
        }
    }

    fn tick(&mut self) -> Result<()> {
        let now = Instant::now();
        let robot = RobotPose::demo((now - self.started).as_secs_f64());
        let world = self.app.world_mut();
        let mut due: Vec<&mut View> = self
            .views
            .values_mut()
            .filter(|view| view.can_draw(&self.settled) && view.due_at() <= now)
            .collect();
        if due.iter().any(|view| view.kind != StageKind::HeadsUp) {
            self.stages.place_robot(robot, world);
        }
        let heads_up = due
            .iter()
            .any(|view| view.kind == StageKind::HeadsUp)
            .then(|| {
                let dt = match self.options.step_hz {
                    Some(hz) => 1.0 / hz,
                    None => (now - self.heads_up_stepped).as_secs_f64(),
                };
                self.heads_up_stepped = now;
                self.heads_up.step(dt, world)
            });
        for view in &mut due {
            view.aim(now, robot, heads_up, world);
        }
        let print = self.scene.take(world);
        if print != self.print {
            self.print = print;
            self.stirred = now;
        }
        let still = self.options.step_hz.is_none() && now - self.stirred >= SETTLE;
        let mut began = false;
        for view in due {
            if still && view.can_hold(now) {
                view.skip(now);
            } else {
                began |= view.begin_frame(now, still, world);
            }
        }
        if !began {
            return Ok(());
        }

        let cpu_start = thread_cpu_ms();
        self.app.update();
        let cpu_ms = thread_cpu_ms() - cpu_start;
        let tick_ms = now.elapsed().as_secs_f32() * 1000.0;

        let mut drawn = Vec::new();
        let mut slots = Vec::new();
        for view in self.views.values_mut() {
            if let Some((frame, slot)) = view.end_frame(self.app.world_mut()) {
                drawn.push(frame);
                slots.push(slot);
            }
        }
        if drawn.is_empty() {
            return Ok(());
        }
        let encoded_us = drawn.iter().map(|frame: &Pending| frame.encoded_us).min();
        let encoded_us = encoded_us.unwrap_or(0);
        self.stats.tick(self.options.log_stats, tick_ms, cpu_ms);
        self.gpu_frames += 1;
        let link = self.link.clone();
        let sender = self.sender.clone();
        let last_ready_us = self.last_ready_us.clone();
        let queue = self.app.world().resource::<RenderQueue>();
        slot::notify_when_drawn(queue, &slots, move || {
            let ready_us = protocol::now_us();
            // A frame submitted while the one before it was still drawing only starts after it.
            let started_us = encoded_us.max(last_ready_us.swap(ready_us, Ordering::Relaxed));
            let gpu_ms = ready_us.saturating_sub(started_us) as f32 / 1000.0;
            for Pending {
                view,
                generation,
                slot,
                seq,
                input_stamp,
                begun_us,
                work_us,
                ..
            } in &drawn
            {
                work_us.store(ready_us.saturating_sub(*begun_us), Ordering::Relaxed);
                link.send(&ToHost::Frame {
                    view: *view,
                    generation: *generation,
                    slot: *slot,
                    seq: *seq,
                    tick_ms,
                    cpu_ms,
                    gpu_ms,
                    ready_us,
                    input_stamp: *input_stamp,
                });
            }
            let _ = sender.send(Event::Drawn);
        })?;
        Ok(())
    }
}

/// Tells whether anything changed in what the cameras see: where everything is, what is hidden, the
/// values the shaders read from mesh tags, each camera's lens and light, and whether anything was
/// written to the meshes and materials.
struct ScenePrint {
    placed: QueryState<Placed>,
    lenses: QueryState<Lens>,
    assets: Vec<ComponentId>,
}

impl ScenePrint {
    fn new(world: &mut World) -> Self {
        let assets = [
            world.component_id::<Assets<Mesh>>(),
            world.component_id::<Assets<StandardMaterial>>(),
            world.component_id::<Assets<FieldMaterial>>(),
            world.component_id::<Assets<RobotMaterial>>(),
            world.component_id::<Assets<PathMaterial>>(),
            world.component_id::<Assets<OthersMaterial>>(),
            world.component_id::<Assets<FuelMaterial>>(),
        ];
        Self {
            placed: world.query(),
            lenses: world.query(),
            assets: assets.into_iter().flatten().collect(),
        }
    }

    fn take(&mut self, world: &World) -> u64 {
        let mut hasher = DefaultHasher::new();
        for (transform, visibility, tag) in self.placed.iter(world) {
            let Transform {
                translation,
                rotation,
                scale,
            } = transform;
            let values = translation
                .to_array()
                .into_iter()
                .chain(rotation.to_array())
                .chain(scale.to_array());
            for value in values {
                value.to_bits().hash(&mut hasher);
            }
            visibility
                .map(|visibility| *visibility as u8)
                .hash(&mut hasher);
            tag.map(|tag| tag.value).hash(&mut hasher);
        }
        for (projection, camera, ambient) in self.lenses.iter(world) {
            if let Projection::Perspective(perspective) = projection {
                perspective.fov.to_bits().hash(&mut hasher);
            }
            if let ClearColorConfig::Custom(color) = camera.clear_color {
                color.to_srgba().to_u8_array().hash(&mut hasher);
            }
            ambient
                .map(|light| light.brightness.to_bits())
                .hash(&mut hasher);
        }
        for &assets in &self.assets {
            world
                .get_resource_change_ticks_by_id(assets)
                .map(|ticks| ticks.changed.get())
                .hash(&mut hasher);
        }
        hasher.finish()
    }
}

enum Wake {
    Now,
    At(Instant),
    OnEvent,
}

fn load(key: ModelKey, path: Option<PathBuf>, events: Sender<Event>) {
    std::thread::spawn(move || {
        let loaded = path
            .ok_or_else(|| anyhow::anyhow!("no path given"))
            .and_then(|path| LoadedModel::read(key, &path));
        let _ = events.send(Event::Model(key, loaded));
    });
}

#[derive(Default)]
struct Stats {
    since: Option<Instant>,
    ticks: u32,
    tick_ms: f32,
    cpu_ms: f32,
}

impl Stats {
    fn tick(&mut self, log: bool, tick_ms: f32, cpu_ms: f32) {
        if !log {
            return;
        }
        let since = *self.since.get_or_insert_with(Instant::now);
        self.ticks += 1;
        self.tick_ms += tick_ms;
        self.cpu_ms += cpu_ms;
        let elapsed = since.elapsed();
        if elapsed >= Duration::from_secs(2) {
            let ticks = self.ticks as f32;
            eprintln!(
                "renderer: {:.1} ticks/s, update wall {:.2} ms, main thread cpu {:.2} ms",
                ticks / elapsed.as_secs_f32(),
                self.tick_ms / ticks,
                self.cpu_ms / ticks
            );
            *self = Self::default();
        }
    }
}

fn thread_cpu_ms() -> f32 {
    #[cfg(unix)]
    {
        let mut time = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
        (time.tv_sec as f64 * 1e3 + time.tv_nsec as f64 / 1e6) as f32
    }
    #[cfg(not(unix))]
    0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_print_changes_with_anything_a_camera_sees_and_with_nothing_else() {
        let mut world = World::new();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<PathMaterial>>();
        let material = world
            .resource_mut::<Assets<PathMaterial>>()
            .add(PathMaterial::default());
        let thing = world
            .spawn((Transform::default(), Visibility::Hidden, MeshTag::new(0)))
            .id();
        let camera = world.spawn((Projection::default(), Camera::default())).id();
        let mut scene = ScenePrint::new(&mut world);
        let mut before = scene.take(&world);
        let mut changes = |world: &mut World| {
            world.increment_change_tick();
            let after = scene.take(world);
            std::mem::replace(&mut before, after) != after
        };
        assert!(!changes(&mut world));

        world.get_mut::<Transform>(thing).unwrap().translation.x = 1e-3;
        assert!(changes(&mut world));
        world.entity_mut(thing).insert(Visibility::Inherited);
        assert!(changes(&mut world));
        world.entity_mut(thing).insert(MeshTag::new(1));
        assert!(changes(&mut world));
        *world.get_mut::<Projection>(camera).unwrap() =
            Projection::Perspective(PerspectiveProjection {
                fov: 1.0,
                ..default()
            });
        assert!(changes(&mut world));

        world.entity_mut(thing).insert(MeshTag::new(1));
        world.resource::<Assets<PathMaterial>>().get(&material);
        assert!(!changes(&mut world));
        let mut materials = world.resource_mut::<Assets<PathMaterial>>();
        *materials.get_mut(&material).unwrap() = PathMaterial::default();
        assert!(changes(&mut world));
        assert!(!changes(&mut world));
    }
}
