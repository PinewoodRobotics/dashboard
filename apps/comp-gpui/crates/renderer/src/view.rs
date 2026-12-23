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
use crate::pace::{self, PaintLock};
use crate::slot::{self, Slot};
use crate::stage::{RobotPose, Shot, StageKind, ViewCamera};

const RING_SLOTS: u32 = 4;
pub const CLEAR_COLOR: Color = Color::srgb_u8(0x0b, 0x0d, 0x12);
/// A tick this close to the deadline still renders, so timer jitter does not halve the rate of a
/// view running at the display's.
const SLACK: Duration = Duration::from_millis(2);

/// The longest a view goes without a frame while the scene holds still. It bounds how long a
/// change that went unnoticed could stay off the screen.
const HELD_FOR: Duration = Duration::from_millis(500);
/// How long a view that moves again draws as often as it was asked to, however slowly the display
/// refreshes. The GPU has slowed down by then and frames run late, so that a paint may need the
/// one before.
const HURRY: Duration = Duration::from_secs(1);
const WORK_GAIN: f64 = 0.05;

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
    pub begun_us: u64,
    pub work_us: Arc<AtomicU64>,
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
    /// A frame between two that are due, for a scene that moves again.
    woken: Option<Instant>,
    hurried_until: Instant,
    /// The first frame whose place says where the next ones will land. One drawn at a wake is out
    /// of turn, and one of a scene that holds still takes longer, as the GPU slows down.
    in_step_from: u64,
    /// The newest frame of a scene that holds still.
    held: u64,
    drawn: Instant,
    lock: PaintLock,
    refresh: Option<Duration>,
    last_step: Instant,
    input_stamp: u64,
    drawing: Option<u32>,
    /// No frame of this generation has been sent yet.
    fresh: bool,
    encoded_us: Arc<AtomicU64>,
    begun_us: u64,
    /// How long a frame takes from when it begins until it is ready, on average and the last.
    work: Duration,
    work_us: Arc<AtomicU64>,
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
            woken: None,
            hurried_until: now,
            in_step_from: 0,
            held: 0,
            work: Duration::ZERO,
            work_us: Arc::default(),
            drawn: now,
            lock: PaintLock::default(),
            refresh: None,
            last_step: now,
            input_stamp: 0,
            drawing: None,
            fresh: true,
            encoded_us: Arc::default(),
            begun_us: 0,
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

    pub fn ack(
        &mut self,
        now: Instant,
        generation: u32,
        slot: u32,
        seq: u64,
        painted: Option<Painted>,
    ) {
        if generation == self.generation {
            self.ring.ack(slot, seq);
            if let Some(painted) = painted {
                self.refresh = painted
                    .refresh_us
                    .filter(|&us| us > 0)
                    .map(Duration::from_micros);
                if seq >= self.in_step_from {
                    self.lock.painted(painted, self.period(now));
                    let work = Duration::from_micros(self.work_us.load(Ordering::Relaxed));
                    self.work = self.work.mul_f64(1.0 - WORK_GAIN) + work.mul_f64(WORK_GAIN);
                } else if seq == self.held && seq == self.seq {
                    self.align(now);
                }
            }
        }
    }

    /// Keeps a view that holds still in step with the paints, the last of which was at `paint`, so
    /// that it is as soon as it moves again.
    fn align(&mut self, paint: Instant) {
        let period = self.period(paint);
        let ahead = Duration::from_secs_f64(pace::READY_AHEAD_US / 1e6).min(period / 2);
        let before = (ahead + self.work).as_secs_f64();
        let periods = (before / period.as_secs_f64()).ceil();
        self.next_due = paint + period.mul_f64(periods) - ahead - self.work + SLACK;
    }

    /// A frame more often than the display refreshes would never be shown, but it stands in for
    /// one that is late.
    fn period(&self, now: Instant) -> Duration {
        let asked = Duration::from_secs(1) / self.fps.max(1);
        let Some(refresh) = self.refresh.filter(|&refresh| refresh > asked) else {
            return asked;
        };
        if now >= self.hurried_until {
            return refresh;
        }
        let frames = (refresh.as_secs_f64() / asked.as_secs_f64() + 0.1) as u32;
        refresh / frames.max(1)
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
        self.woken.unwrap_or(self.next_due - SLACK)
    }

    pub fn begin_frame(&mut self, now: Instant, still: bool, world: &mut World) -> bool {
        let Some(slot) = self.ring.acquire(self.seq + 1) else {
            return false;
        };
        self.seq += 1;
        self.drawing = Some(slot);
        self.drawn = now;
        self.begun_us = protocol::now_us();
        if still {
            self.held = self.seq;
        }
        if still || self.woken.is_some() {
            self.in_step_from = self.seq + 1;
        }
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

    /// Whether a frame of an unchanged scene can be left out: the host already shows one, and not
    /// for too long.
    pub fn can_hold(&self, now: Instant) -> bool {
        !self.fresh && now < self.drawn + HELD_FOR
    }

    /// Lets a frame that is due go by undrawn.
    pub fn skip(&mut self, now: Instant) {
        self.advance(now);
    }

    /// Draws the next frame at once. Those after it are due when they would have been, so that
    /// they stay in step with the paints.
    pub fn wake(&mut self, now: Instant) {
        self.woken = Some(now);
        self.hurried_until = now + HURRY;
    }

    fn advance(&mut self, now: Instant) {
        let period = self.period(now);
        if self.woken.take().is_some() && self.next_due > now + period / 2 {
            return;
        }
        self.next_due = if now > self.next_due + period {
            now + period
        } else {
            let step = self.lock.next_step_us(period);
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
                begun_us: self.begun_us,
                work_us: self.work_us.clone(),
            },
            &self.slots[slot as usize],
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> (View, Instant) {
        let view = View::new(1, StageKind::HeadsUp, 1, &mut World::new());
        let start = view.next_due;
        (view, start)
    }

    #[test]
    fn a_woken_view_draws_at_once_and_stays_in_step() {
        let (mut view, start) = view();
        let period = view.period(start);
        view.skip(start);
        let due = view.next_due;
        assert_eq!(due, start + period);

        let input = start + Duration::from_millis(4);
        assert!(view.due_at() > input);
        view.wake(input);
        assert!(view.due_at() <= input);
        view.advance(input);
        assert_eq!(view.next_due, due);
    }

    #[test]
    fn a_frame_due_right_after_a_woken_one_is_left_out() {
        let (mut view, start) = view();
        let period = view.period(start);
        view.skip(start);
        let input = start + Duration::from_millis(12);
        view.wake(input);
        view.advance(input);
        assert_eq!(view.next_due, start + period * 2);
    }

    #[test]
    fn a_still_view_is_drawn_again_before_long_and_a_new_one_first_of_all() {
        let (mut view, start) = view();
        assert!(!view.can_hold(start), "the host has no frame yet");
        view.fresh = false;
        view.drawn = start;
        assert!(view.can_hold(start + Duration::from_millis(400)));
        assert!(!view.can_hold(start + Duration::from_secs(1)));
    }

    #[test]
    fn a_view_follows_the_display_except_right_after_it_wakes() {
        let (mut view, start) = view();
        view.fps = 120;
        let mut period_on = |refresh_us, wake: bool| {
            view.refresh = Some(Duration::from_micros(refresh_us));
            view.hurried_until = start;
            if wake {
                view.wake(start);
            }
            let during = view.period(start).as_micros();
            assert_eq!(
                view.period(start + HURRY).as_micros(),
                u128::from(refresh_us).max(8_333)
            );
            during
        };
        assert_eq!(period_on(16_667, false), 16_667);
        assert_eq!(period_on(16_667, true), 8_333);
        assert_eq!(period_on(16_949, true), 8_474, "in step with 59 Hz");
        assert_eq!(period_on(10_000, true), 10_000);
        assert_eq!(period_on(6_944, true), 8_333);
    }

    #[test]
    fn only_frames_in_step_move_the_ones_after_them() {
        let (mut view, start) = view();
        view.in_step_from = 8;
        let moved_by = |view: &mut View, seqs: std::ops::Range<u64>| {
            let painted = Painted {
                waited_us: 10_000,
                refresh_us: Some(16_667),
            };
            for seq in seqs {
                view.ack(start, 0, 0, seq, Some(painted));
            }
            view.next_due = start;
            view.advance(start);
            view.next_due - start - Duration::from_micros(16_667)
        };
        assert_eq!(moved_by(&mut view, 0..8), Duration::ZERO);
        assert!(moved_by(&mut view, 8..12) > Duration::from_micros(100));
    }

    #[test]
    fn a_still_view_is_in_step_when_it_moves_again() {
        let (mut view, start) = view();
        let refresh = Duration::from_micros(16_667);
        view.work = Duration::from_millis(9);
        view.seq = 5;
        view.held = 5;
        view.in_step_from = 6;
        let paint = start + Duration::from_millis(100);
        let painted = Painted {
            waited_us: 1_000,
            refresh_us: Some(16_667),
        };
        view.ack(paint, 0, 0, 5, Some(painted));
        let ready = view.due_at() + view.work;
        assert_eq!(paint + refresh - ready, Duration::from_micros(4_200));
    }
}
