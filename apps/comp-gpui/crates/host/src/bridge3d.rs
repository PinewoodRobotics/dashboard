use std::collections::HashMap;

use anyhow::Result;
use gpui_kit::*;
use protocol::{DriveState, Robots, Scene, ToHost, ToProducer};

use crate::renderer::{self, RendererConfig, RendererEvent, RendererSupervisor};
use crate::view3d::View3d;

/// The app's one renderer process and the views it renders, shared by every window.
pub struct Bridge3d {
    supervisor: RendererSupervisor,
    views: HashMap<u32, WeakEntity<View3d>>,
    next_id: u32,
    pid: Option<u32>,
    restarts: u32,
    last_exit: Option<String>,
    /// Exits and failed launches since a frame last arrived.
    failures: u32,
    status: Vec<String>,
    drive: DriveState,
    planned_path: (Vec<[f32; 2]>, bool),
    robots: Robots,
    fuel: Vec<u8>,
}

/// A renderer that is on its way up while there is no GPUI app yet to own its [`Bridge3d`].
pub struct Launched {
    supervisor: RendererSupervisor,
    events: async_channel::Receiver<RendererEvent>,
}

impl Launched {
    pub fn start(config: RendererConfig) -> Result<Self> {
        let (supervisor, events) = RendererSupervisor::start(config)?;
        Ok(Self { supervisor, events })
    }
}

impl Bridge3d {
    pub fn start(config: RendererConfig, cx: &mut App) -> Result<Entity<Self>> {
        Ok(Self::adopt(Launched::start(config)?, cx))
    }

    pub fn adopt(launched: Launched, cx: &mut App) -> Entity<Self> {
        let Launched { supervisor, events } = launched;
        cx.new(|cx| {
            cx.spawn(async move |this: WeakEntity<Bridge3d>, cx: &mut AsyncApp| {
                while let Ok(event) = events.recv().await {
                    if this
                        .update(cx, |bridge, cx| bridge.on_event(event, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
            Self {
                supervisor,
                views: HashMap::new(),
                next_id: 1,
                pid: None,
                restarts: 0,
                last_exit: None,
                failures: 0,
                status: Vec::new(),
                drive: DriveState::UNKNOWN,
                planned_path: (Vec::new(), false),
                robots: Robots::none(),
                fuel: Vec::new(),
            }
        })
    }

    /// A view whose owner draws what stands in for it until [`View3d::is_live`], and hands it
    /// its touches with [`View3d::touch`].
    pub fn open_embedded_view(
        &mut self,
        scene: Scene,
        fps: u32,
        cx: &mut Context<Self>,
    ) -> Entity<View3d> {
        let view = self.open_view(scene, fps, cx);
        view.update(cx, |view, _| view.embed());
        view
    }

    /// How often in a row the renderer failed to get as far as a frame.
    pub fn failures(&self) -> u32 {
        self.failures
    }

    pub fn open_view(&mut self, scene: Scene, fps: u32, cx: &mut Context<Self>) -> Entity<View3d> {
        let id = self.next_id;
        self.next_id += 1;
        let view = cx.new(|_| View3d::new(id, scene, fps, self.supervisor.link()));
        self.views.insert(id, view.downgrade());
        view
    }

    pub fn close_view(&mut self, view: &Entity<View3d>, cx: &mut Context<Self>) {
        view.update(cx, |view, _| view.close());
        self.views.remove(&view.read(cx).id());
    }

    /// What the heads-up views show. Kept for the next process, should this one die.
    pub fn set_drive(&mut self, drive: DriveState) {
        if self.drive != drive {
            self.drive = drive;
            self.supervisor.link().send(&ToProducer::Drive(drive));
        }
    }

    /// Blue-origin meters in driving order; empty for no path. See [`ToProducer::PlannedPath`].
    pub fn set_planned_path(&mut self, points: &[[f32; 2]], rolling: bool) {
        if self.planned_path.0 != points || self.planned_path.1 != rolling {
            self.planned_path = (points.to_vec(), rolling);
            self.send_planned_path();
        }
    }

    fn send_planned_path(&self) {
        self.supervisor.link().send(&ToProducer::PlannedPath {
            points: self.planned_path.0.clone(),
            rolling: self.planned_path.1,
        });
    }

    /// The other robots on the field. See [`ToProducer::Robots`].
    pub fn set_robots(&mut self, robots: Robots) {
        if self.robots != robots {
            self.robots = robots;
            self.send_robots();
        }
    }

    fn send_robots(&self) {
        self.supervisor
            .link()
            .send(&ToProducer::Robots(self.robots.clone()));
    }

    /// The map of the balls, empty for none. See [`ToProducer::Fuel`].
    pub fn set_fuel(&mut self, balls_20th: &[u8]) {
        if self.fuel != balls_20th {
            self.fuel = balls_20th.to_vec();
            self.send_fuel();
        }
    }

    pub fn fuel(&self) -> &[u8] {
        &self.fuel
    }

    fn send_fuel(&self) {
        self.supervisor.link().send(&ToProducer::Fuel {
            balls_20th: self.fuel.clone(),
        });
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid.or_else(|| self.supervisor.pid())
    }

    pub fn status_lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "{} pid {} restarts {}{}",
            renderer::NAME,
            self.pid
                .map(|pid| pid.to_string())
                .unwrap_or_else(|| "-".into()),
            self.restarts,
            self.last_exit
                .as_ref()
                .map(|exit| format!(" (last exit: {exit})"))
                .unwrap_or_default()
        )];
        lines.extend(self.status.iter().cloned());
        lines
    }

    fn lost_process(&mut self, error: String, cx: &mut Context<Self>) {
        self.pid = None;
        self.failures += 1;
        self.last_exit = Some(error);
        for view in self.views.values() {
            view.update(cx, |view, cx| view.on_disconnected(cx)).ok();
        }
    }

    fn on_event(&mut self, event: RendererEvent, cx: &mut Context<Self>) {
        let name = renderer::NAME;
        match event {
            RendererEvent::Connected { pid } => {
                eprintln!("bridge: {name} {pid} connected");
                self.pid = Some(pid);
                self.status.clear();
                self.send_planned_path();
                self.send_robots();
                self.send_fuel();
                self.supervisor.link().send(&ToProducer::Drive(self.drive));
                self.views.retain(|_, view| view.upgrade().is_some());
                for view in self.views.values() {
                    view.update(cx, |view, _| view.on_connected(pid)).ok();
                }
            }
            RendererEvent::Message(ToHost::Status { message }) => {
                eprintln!("{name}: {message}");
                self.status.push(message);
                if self.status.len() > 3 {
                    self.status.remove(0);
                }
            }
            RendererEvent::Message(message) => {
                let id = match &message {
                    ToHost::Surfaces { view, .. } | ToHost::Frame { view, .. } => *view,
                    ToHost::Status { .. } => return,
                };
                if matches!(message, ToHost::Frame { .. }) {
                    self.failures = 0;
                }
                if let Some(view) = self.views.get(&id) {
                    view.update(cx, |view, cx| view.on_message(message, cx))
                        .ok();
                }
                return;
            }
            RendererEvent::Exited { pid, status } => {
                eprintln!("bridge: {name} {pid} exited ({status}); respawning");
                self.restarts += 1;
                self.lost_process(status, cx);
            }
            RendererEvent::Failed(error) => {
                if self.last_exit.as_ref() != Some(&error) {
                    eprintln!("bridge: {name} launch failed: {error}");
                }
                self.lost_process(error, cx);
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use std::io::BufRead;

    use gpui::TestAppContext;
    use protocol::ToProducer;

    use super::{Bridge3d, Launched};
    use crate::renderer::{RendererEvent, RendererSupervisor};

    fn newest_map(mut process: impl BufRead) -> Option<Vec<u8>> {
        let mut newest = None;
        while let Some(message) = protocol::read_message(&mut process).unwrap() {
            if let ToProducer::Fuel { balls_20th } = message {
                newest = Some(balls_20th);
            }
        }
        newest
    }

    #[test]
    fn a_renderer_that_starts_again_is_sent_the_ball_map_again() {
        let mut cx = TestAppContext::single();
        let supervisor = RendererSupervisor::without_a_process();
        let link = supervisor.link();
        let (send, events) = async_channel::unbounded();
        let bridge = cx.update(|cx| Bridge3d::adopt(Launched { supervisor, events }, cx));
        let start = |cx: &mut TestAppContext, pid| {
            let process = link.connect();
            send.send_blocking(RendererEvent::Connected { pid })
                .unwrap();
            cx.run_until_parked();
            process
        };

        let first = start(&mut cx, 1);
        let map = vec![7; 2211];
        cx.update(|cx| bridge.update(cx, |bridge, _| bridge.set_fuel(&map)));
        link.disconnect();
        assert_eq!(newest_map(first).as_ref(), Some(&map));

        let status = "killed".to_string();
        send.send_blocking(RendererEvent::Exited { pid: 1, status })
            .unwrap();
        let second = start(&mut cx, 2);
        link.disconnect();
        assert_eq!(newest_map(second), Some(map));
    }
}
