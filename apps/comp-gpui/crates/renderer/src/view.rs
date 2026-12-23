use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use bevy::camera::{CameraOutputMode, ManualTextureViewHandle, RenderTarget};
use bevy::core_pipeline::tonemapping::DebandDither;
use bevy::light::cluster::ClusterConfig;
use bevy::prelude::*;
use bevy::render::render_resource::{
    TextureDescriptor, TextureDimension, TextureFormat, TextureUsages, TextureViewDescriptor,
};
use bevy::render::renderer::RenderDevice;
use bevy::render::texture::{ManualTextureView, ManualTextureViews};
use protocol::ring::RingState;
use protocol::{Painted, ToHost};

use crate::engine::CopyTo;
use crate::model::ModelKey;
use crate::pace::PaintLock;
use crate::slot::{self, Slot};
use crate::stage::{RobotPose, Shot, StageKind, ViewCamera};

const RING_SLOTS: u32 = 4;
pub const CLEAR_COLOR: Color = Color::srgb_u8(0x0b, 0x0d, 0x12);
/// A tick this close to the deadline still renders, so timer jitter does not halve the rate of a
/// view running at the display's.
const SLACK: Duration = Duration::from_millis(2);

/// Bevy only puts a new camera's meshes in its draw lists after the first update that renders it,
/// so that frame is empty. It and one more are drawn but not sent.
pub const WARM_UP_FRAMES: u32 = 2;

pub struct Pending {
    pub view: u32,
    pub generation: u32,
    pub slot: u32,
    pub seq: u64,
    pub input_stamp: u64,
    pub encoded_us: u64,
}

pub struct View {
    id: u32,
    pub kind: StageKind,
    pub fps: u32,
    pub active: bool,
    camera: Entity,
    rig: ViewCamera,
    size: UVec2,
    generation: u32,
    slots: Vec<Slot>,
    ring: RingState,
    seq: u64,
    max_ahead: usize,
    warm_up: u32,
    next_due: Instant,
    skipped: bool,
    lock: PaintLock,
    refresh: Option<Duration>,
    last_step: Instant,
    input_stamp: u64,
    drawing: Option<u32>,
    /// No frame of this generation has been sent yet.
    fresh: bool,
    encoded_us: Arc<AtomicU64>,
}

impl View {
    pub fn new(id: u32, kind: StageKind, max_ahead: usize, world: &mut World) -> Self {
        let rig = ViewCamera::new(kind);
        let camera = world
            .spawn((
                Camera3d::default(),
                Camera {
                    is_active: false,
                    // The finished image is copied from the camera's main texture instead.
                    output_mode: CameraOutputMode::Skip,
                    clear_color: ClearColorConfig::Custom(CLEAR_COLOR),
                    ..default()
                },
                RenderTarget::TextureView(ManualTextureViewHandle(id)),
                Msaa::Sample2,
                DebandDither::Disabled,
                // Not None: Bevy 0.20.1 then creates a zero-sized texture, a validation error.
                ClusterConfig::Single,
                rig.bundle(),
            ))
            .id();
        let now = Instant::now();
        Self {
            id,
            kind,
            fps: 60,
            active: true,
            camera,
            rig,
            size: UVec2::ZERO,
            generation: 0,
            slots: Vec::new(),
            ring: RingState::new(0, 0),
            seq: 0,
            max_ahead,
            warm_up: WARM_UP_FRAMES,
            next_due: now,
            skipped: false,
            lock: PaintLock::default(),
            refresh: None,
            last_step: now,
            input_stamp: 0,
            drawing: None,
            fresh: true,
            encoded_us: Arc::default(),
        }
    }

    pub fn resize(&mut self, size: UVec2, world: &mut World) -> Result<Option<ToHost>> {
        let size = size.clamp(UVec2::splat(16), UVec2::splat(8192));
        if size == self.size {
            return Ok(None);
        }
        let device = world.resource::<RenderDevice>().clone();
        let generation = self.generation + 1;
        self.slots = (0..RING_SLOTS)
            .map(|_| slot::create(&device, self.id, generation, size.x, size.y))
            .collect::<Result<_>>()?;
        self.ring = RingState::new(self.slots.len(), self.max_ahead);
        self.size = size;
        self.generation = generation;
        self.fresh = true;

        // Only the size and format of a camera's target matter when its output is skipped.
        let placeholder = device.create_texture(&TextureDescriptor {
            label: Some("view_target_placeholder"),
            size: default(),
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba8UnormSrgb,
            usage: TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        world.resource_mut::<ManualTextureViews>().insert(
            ManualTextureViewHandle(self.id),
            ManualTextureView::with_default_format(
                placeholder.create_view(&TextureViewDescriptor::default()),
                size,
            ),
        );
        Ok(Some(ToHost::Surfaces {
            view: self.id,
            generation: self.generation,
            width: size.x,
            height: size.y,
            ids: self.slots.iter().map(|slot| slot.id).collect(),
        }))
    }

    pub fn close(self, world: &mut World) {
        world.despawn(self.camera);
        world
            .resource_mut::<ManualTextureViews>()
            .remove(&ManualTextureViewHandle(self.id));
    }

    pub fn ack(&mut self, generation: u32, slot: u32, seq: u64, painted: Option<Painted>) {
        if generation == self.generation {
            self.ring.ack(slot, seq);
            if let Some(painted) = painted {
                self.refresh = painted
                    .refresh_us
                    .filter(|&us| us > 0)
                    .map(Duration::from_micros);
                self.lock.painted(painted, self.period());
            }
        }
    }

    /// A frame more often than the display refreshes would never be shown.
    fn period(&self) -> Duration {
        let asked = Duration::from_secs(1) / self.fps.max(1);
        self.refresh.map_or(asked, |refresh| asked.max(refresh))
    }

    pub fn pointer_stamp(&mut self, stamp: u64) {
        self.input_stamp = self.input_stamp.max(stamp);
    }

    /// `settled` lists the models that have loaded or failed to. A view whose host has stopped
    /// acking, as GPUI does for a covered window, cannot draw until the next ack.
    pub fn can_draw(&self, settled: &[ModelKey]) -> bool {
        self.active
            && self.ring.has_free_slot()
            && self.kind.needs().iter().all(|key| settled.contains(key))
    }

    pub fn due_at(&self) -> Instant {
        self.next_due - SLACK
    }

    pub fn begin_frame(&mut self, now: Instant, world: &mut World) -> bool {
        let Some(slot) = self.ring.acquire(self.seq + 1) else {
            return false;
        };
        self.seq += 1;
        self.drawing = Some(slot);
        self.skipped = false;
        self.advance(now);
        self.encoded_us.store(0, Ordering::Relaxed);
        let mut camera = world.entity_mut(self.camera);
        camera.insert(CopyTo {
            slot: self.slots[slot as usize].texture.clone(),
            encoded_us: self.encoded_us.clone(),
        });
        if let Some(mut camera) = camera.get_mut::<Camera>() {
            camera.is_active = true;
        }
        true
    }

    /// Whether the host already shows a frame of this view, so that one of an unchanged scene can
    /// be left out.
    pub fn has_sent(&self) -> bool {
        !self.fresh
    }

    /// Lets a frame that is due go by undrawn.
    pub fn skip(&mut self, now: Instant) {
        self.skipped = true;
        self.advance(now);
    }

    pub fn wake(&mut self, now: Instant) {
        if self.skipped {
            self.next_due = now + SLACK;
        }
    }

    fn advance(&mut self, now: Instant) {
        let period = self.period();
        self.next_due = if now > self.next_due + period {
            now + period
        } else {
            let step = self.lock.next_step_us();
            let shift = Duration::from_secs_f64(step.abs() / 1e6);
            if step >= 0.0 {
                self.next_due + period + shift
            } else {
                self.next_due + period - shift
            }
        };
    }

    /// Points the camera of a frame that has begun. `heads_up` is that scene's shot, if any of
    /// its views is drawing.
    pub fn aim(
        &mut self,
        now: Instant,
        robot: RobotPose,
        heads_up: Option<Shot>,
        world: &mut World,
    ) {
        let dt = (now - self.last_step).as_secs_f64();
        self.last_step = now;
        let mut camera = world.entity_mut(self.camera);
        match (self.kind, heads_up) {
            (StageKind::HeadsUp, Some(shot)) => shot.apply(&mut camera),
            _ => {
                camera.insert(self.rig.step(dt, robot));
            }
        }
    }

    pub fn end_frame(&mut self, world: &mut World) -> Option<(Pending, &Slot)> {
        let slot = self.drawing.take()?;
        if let Some(mut camera) = world.get_mut::<Camera>(self.camera) {
            camera.is_active = false;
        }
        let encoded_us = self.encoded_us.load(Ordering::Relaxed);
        if encoded_us == 0 || self.warm_up > 0 {
            self.warm_up -= u32::from(encoded_us != 0);
            self.ring.cancel(slot);
            return None;
        }
        self.fresh = false;
        Some((
            Pending {
                view: self.id,
                generation: self.generation,
                slot,
                seq: self.seq,
                input_stamp: self.input_stamp,
                encoded_us,
            },
            &self.slots[slot as usize],
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_skipped_frame_can_be_replaced_immediately() {
        let mut view = View::new(1, StageKind::HeadsUp, 1, &mut World::new());
        let start = view.due_at();
        view.advance(start);
        let input = start + Duration::from_millis(4);
        view.wake(input);
        assert_eq!(view.due_at(), start + view.period());
        view.skip(view.due_at());
        let input = input + view.period();
        view.wake(input);
        assert_eq!(view.due_at(), input);
        view.advance(input);
        assert_eq!(view.due_at(), input + view.period());
    }
}
