//! The other robots on the field: low dark pucks at bumper size with bumpers in their alliance
//! colour, each on a soft halo as wide as its position is uncertain. All of them are three draws,
//! the halos on the carpet under the path, then the pucks over it, then the depth of the solid
//! ones; where each robot is and how it looks lives in one uniform.
//!
//! Two tracks can stand in one another, with their tops in the same plane, so the pucks are not
//! depth tested against each other: they are painted part by part in the order of `painted`.

use std::f64::consts::{FRAC_PI_2, SQRT_2};

use bevy::asset::{RenderAssetUsages, uuid_handle};
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::mesh::{Indices, MeshVertexAttribute, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, ColorWrites, Face, RenderPipelineDescriptor, ShaderType,
    SpecializedMeshPipelineError, VertexFormat,
};
use bevy::shader::{Shader, ShaderRef};
use dash_core::field::{frame, lerp_angle};
use protocol::{Bumpers, OtherRobot, ROBOTS_VERSION, Robots};

use crate::look::{OTHERS_DEPTH_SORT_BIAS, OTHERS_HALO_SORT_BIAS, OTHERS_SORT_BIAS};

const SHADER: Handle<Shader> = uuid_handle!("9a4e2c71-58b3-4f0d-b6e1-3c7d0a2f8e95");
const ATTRIBUTE_SQUARE: MeshVertexAttribute =
    MeshVertexAttribute::new("OtherSquare", 0x3e71_c2a9_0b54, VertexFormat::Float32x4);
/// The slot of a halo, and the place of a body's part in the order they are painted.
const ATTRIBUTE_INDEX: MeshVertexAttribute =
    MeshVertexAttribute::new("OtherIndex", 0x3e71_c2a9_0b55, VertexFormat::Float32);

/// Up to 8 robots at a time, and as many again that are fading out.
const SLOTS: usize = 16;
const PARTS: usize = 3 * SLOTS;
/// Half the bumper of a typical robot, and the rounding of its corners. As in `others.wesl`.
pub const HALF_M: f64 = 0.45;
const CORNER_M: f64 = 0.1;
/// From the middle of a robot to its corners.
const REACH_M: f64 = (HALF_M - CORNER_M) * SQRT_2 + CORNER_M;
const AROUND: usize = 72;
const HALO_CUTS: u32 = 8;
const HALO_MIN_M: f64 = 0.12;
/// A track that has all but lost its robot would cover half the field.
const HALO_MAX_M: f64 = 1.0;
const HALO_PER_SIGMA: f64 = 1.5;

const APPEAR_S: f64 = 0.2;
const MORPH_S: f64 = 0.15;
/// A new value moves a robot from where it was drawn in about this long.
const SETTLE_S: f64 = 0.08;
/// Further than this, a robot jumps to its new place instead.
const SNAP_M: f64 = 1.5;
const APPEAR_SCALE: f64 = 0.85;
const COASTING_DIM: f64 = 0.6;
const OPACITY_AT_NONE: f64 = 0.4;
const OPACITY_UNKNOWN: f64 = 0.7;
/// The confidence from which a track looks sure: a new one, one that did and one that did not.
const SURE_WHEN_NEW: f32 = 0.5;
const STAYS_SURE: f32 = 0.4;
const TURNS_SURE: f32 = 0.6;
/// As in `others.wesl`.
const UNSEEN: f32 = 0.01;

/// The bumpers, a little stronger than the field's own red and blue parts.
const RED: [u8; 3] = [0xc0, 0x30, 0x2b];
const BLUE: [u8; 3] = [0x34, 0x62, 0xc8];
const GREY: [u8; 3] = [0x8e, 0x93, 0x9a];

#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
struct SlotUniform {
    /// World x and z, yaw, scale.
    place: Vec4,
    /// Opacity, fill (0 is an outline on a faint body), roundness, heading wedge.
    look: Vec4,
    /// Linear alliance colour, coasting.
    tint: Vec4,
    /// Halo reach in meters, contact, a bit for each slot it may stand in.
    extra: Vec4,
}

impl SlotUniform {
    fn is_drawn(&self) -> bool {
        self.look.x > 0.0
    }

    fn is_solid(&self) -> bool {
        self.look.y >= 1.0
    }

    fn touches(&self, other: usize) -> bool {
        self.extra.z as u32 & (1 << other) != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// The side where it is inside another robot.
    Inner,
    Side,
    Top,
}

#[derive(Clone, Copy, Debug, Default, ShaderType)]
struct OthersUniform {
    slots: [SlotUniform; SLOTS],
    /// One more than slot * 3 + part, in the order they are painted. 0 is none.
    parts: [UVec4; PARTS / 4],
    /// Seconds, for the contact pulse.
    time: Vec4,
}

#[derive(Asset, AsBindGroup, TypePath, Clone, Debug, Default)]
#[bind_group_data(Pass)]
pub struct OthersMaterial {
    #[uniform(0)]
    others: OthersUniform,
    pass: Pass,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Pass {
    #[default]
    Halo,
    Body,
    /// Of the solid robots only, for what is drawn after them.
    Depth,
}

impl From<&OthersMaterial> for Pass {
    fn from(material: &OthersMaterial) -> Self {
        material.pass
    }
}

impl Material for OthersMaterial {
    fn vertex_shader() -> ShaderRef {
        SHADER.into()
    }

    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }

    fn depth_bias(&self) -> f32 {
        match self.pass {
            Pass::Halo => OTHERS_HALO_SORT_BIAS,
            Pass::Body => OTHERS_SORT_BIAS,
            Pass::Depth => OTHERS_DEPTH_SORT_BIAS,
        }
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        let pass = key.bind_group_data;
        let is_body = pass != Pass::Halo;
        let mut attributes = vec![Mesh::ATTRIBUTE_POSITION.at_shader_location(0)];
        if is_body {
            attributes.push(ATTRIBUTE_SQUARE.at_shader_location(1));
        }
        attributes.push(ATTRIBUTE_INDEX.at_shader_location(2));
        descriptor.vertex.buffers = vec![layout.0.get_layout(&attributes)?];
        let (vertex, fragment) = match pass {
            Pass::Halo => ("halo_vertex", "halo_fragment"),
            Pass::Body => ("body_vertex", "body_fragment"),
            Pass::Depth => ("body_vertex", "depth_fragment"),
        };
        descriptor.vertex.entry_point = Some(vertex.into());
        if let Some(stage) = &mut descriptor.fragment {
            stage.entry_point = Some(fragment.into());
            if pass == Pass::Depth {
                for target in stage.targets.iter_mut().flatten() {
                    target.write_mask = ColorWrites::empty();
                }
            }
        }
        descriptor.primitive.cull_mode = is_body.then_some(Face::Back);
        if pass == Pass::Depth
            && let Some(depth) = &mut descriptor.depth_stencil
        {
            depth.depth_write_enabled = Some(true);
        }
        Ok(())
    }
}

pub fn plugin(app: &mut App) {
    app.world_mut()
        .resource_mut::<Assets<Shader>>()
        .insert(
            SHADER.id(),
            Shader::from_wesl(include_str!("others.wesl"), "renderer/others.wesl"),
        )
        .expect("a fixed shader id is always free");
    app.add_plugins(MaterialPlugin::<OthersMaterial>::default());
}

pub struct OtherRobots {
    tracks: Tracks,
    layers: [(Pass, Entity, Handle<OthersMaterial>); 3],
    time: f64,
}

impl OtherRobots {
    pub fn new(render_layers: &RenderLayers, world: &mut World) -> Self {
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        let (halo, body) = (meshes.add(halo_mesh()), meshes.add(body_mesh()));
        let layers = [
            (Pass::Halo, halo),
            (Pass::Body, body.clone()),
            (Pass::Depth, body),
        ]
        .map(|(pass, mesh)| {
            let material = world
                .resource_mut::<Assets<OthersMaterial>>()
                .add(OthersMaterial { pass, ..default() });
            let entity = world
                .spawn((
                    Mesh3d(mesh),
                    MeshMaterial3d(material.clone()),
                    Transform::default(),
                    Visibility::Hidden,
                    NoFrustumCulling,
                    render_layers.clone(),
                ))
                .id();
            (pass, entity, material)
        });
        Self {
            tracks: Tracks::default(),
            layers,
            time: 0.0,
        }
    }

    pub fn set(&mut self, robots: &Robots) {
        self.tracks.set(robots);
    }

    /// `opacity` is that of the field they stand on. `warm_up` draws them even with none, so
    /// that the first robot does not wait for its pipelines.
    pub fn update(&mut self, dt: f64, eye: Vec3, opacity: f32, warm_up: bool, world: &mut World) {
        self.tracks.step(dt);
        self.time = (self.time + dt) % 1e3;
        let mut slots = self.tracks.slots(opacity);
        find_touching(&mut slots);
        let painted = painted(&slots, eye);
        let shown = slots.iter().any(SlotUniform::is_drawn);
        // The same for every pass: a mesh may miss the first frame it is made visible in, and a
        // robot would blink as it goes from one to another.
        let visibility = if shown || warm_up {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        for (pass, entity, material) in &self.layers {
            if world.get(*entity) != Some(&visibility) {
                world.entity_mut(*entity).insert(visibility);
            }
            if visibility == Visibility::Hidden {
                continue;
            }
            let others = OthersUniform {
                slots,
                parts: match pass {
                    Pass::Halo => default(),
                    Pass::Body => packed(painted.iter().copied()),
                    Pass::Depth => packed(painted.iter().copied().filter(|&(slot, _)| {
                        slots[slot].is_solid() && slots[slot].look.x >= UNSEEN
                    })),
                },
                time: Vec4::new(self.time as f32, 0.0, 0.0, 0.0),
            };
            let mut materials = world.resource_mut::<Assets<OthersMaterial>>();
            if let Some(mut material) = materials.get_mut(material) {
                *material = OthersMaterial {
                    others,
                    pass: *pass,
                };
            }
        }
    }
}

#[derive(Default)]
struct Tracks {
    /// From the bottom up where they stand in one another.
    tracks: Vec<Track>,
    opacity: f64,
}

#[derive(Clone, Debug)]
struct Track {
    robot: OtherRobot,
    /// Since the value the robot's position is for.
    age_s: f64,
    extrapolate_s: f64,
    /// How far from where its value puts it the robot is drawn, and in which direction it faces.
    offset: [f64; 2],
    heading: f64,
    round: f64,
    is_sure: bool,
    fill: f64,
    contact: f64,
    presence: f64,
    leaving: bool,
}

impl Track {
    fn new(robot: OtherRobot, age_s: f64, extrapolate_s: f64) -> Self {
        let is_sure = is_confident(&robot, SURE_WHEN_NEW);
        Self {
            robot,
            age_s,
            extrapolate_s,
            offset: [0.0; 2],
            heading: robot.heading.unwrap_or(0.0),
            round: round_target(&robot),
            is_sure,
            fill: fill_target(is_sure),
            contact: 0.0,
            presence: 0.0,
            leaving: false,
        }
    }

    /// Where the newest value puts it now.
    fn target(&self) -> [f64; 2] {
        let [x, y] = self.robot.position;
        let ahead = self.age_s.clamp(0.0, self.extrapolate_s);
        let [vx, vy] = self.robot.velocity.unwrap_or_default();
        [x + vx * ahead, y + vy * ahead]
    }

    fn drawn(&self) -> [f64; 2] {
        let [x, y] = self.target();
        [x + self.offset[0], y + self.offset[1]]
    }

    fn touches(&self, other: &Self) -> bool {
        let ([ax, ay], [bx, by]) = (self.drawn(), other.drawn());
        self.presence.min(other.presence) > 0.0 && (ax - bx).hypot(ay - by) < 2.0 * REACH_M
    }

    fn update(&mut self, robot: OtherRobot, age_s: f64, extrapolate_s: f64) {
        let was = self.drawn();
        self.robot = robot;
        self.age_s = age_s;
        self.extrapolate_s = extrapolate_s;
        let [x, y] = self.target();
        self.offset = [was[0] - x, was[1] - y];
        let snaps = self.offset[0].hypot(self.offset[1]) > SNAP_M;
        if snaps {
            self.offset = [0.0; 2];
        }
        let sure_from = if snaps || self.leaving {
            SURE_WHEN_NEW
        } else if self.is_sure {
            STAYS_SURE
        } else {
            TURNS_SURE
        };
        self.is_sure = is_confident(&robot, sure_from);
        if let Some(heading) = robot.heading
            && self.round >= 1.0
        {
            self.heading = heading;
        }
        self.leaving = false;
    }

    fn step(&mut self, dt: f64) {
        self.age_s += dt;
        let settle = (-dt / SETTLE_S).exp();
        self.offset = self.offset.map(|o| o * settle);
        if let Some(heading) = self.robot.heading {
            self.heading = lerp_angle(self.heading, heading, 1.0 - settle);
        }
        let toward = |value: f64, target: f64, seconds: f64| {
            let most = dt / seconds;
            value + (target - value).clamp(-most, most)
        };
        self.round = toward(self.round, round_target(&self.robot), MORPH_S);
        self.fill = toward(self.fill, fill_target(self.is_sure), MORPH_S);
        let contact = f64::from(u8::from(self.robot.contact.is_some()));
        self.contact = toward(self.contact, contact, MORPH_S);
        let presence = if self.leaving { 0.0 } else { 1.0 };
        self.presence = toward(self.presence, presence, APPEAR_S);
    }

    fn slot(&self, opacity: f64) -> SlotUniform {
        let place = frame::to_world(self.drawn()[0], self.drawn()[1]);
        let appear = smooth(self.presence);
        let scale = APPEAR_SCALE + (1.0 - APPEAR_SCALE) * appear;
        let coasting = f64::from(u8::from(self.robot.coasting));
        let opacity = opacity
            * appear
            * confidence_opacity(&self.robot)
            * (1.0 - (1.0 - COASTING_DIM) * coasting);
        let color = match self.robot.bumpers {
            Bumpers::Red => RED,
            Bumpers::Blue => BLUE,
            Bumpers::Unknown => GREY,
        };
        let color = Color::srgb_u8(color[0], color[1], color[2]).to_linear();
        let wedge = f64::from(u8::from(self.robot.heading.is_some())) * (1.0 - self.round);
        SlotUniform {
            place: Vec4::new(
                place.x as f32,
                place.z as f32,
                frame::yaw(self.heading) as f32,
                scale as f32,
            ),
            look: Vec4::new(
                opacity as f32,
                self.fill as f32,
                self.round as f32,
                wedge as f32,
            ),
            tint: Vec4::new(color.red, color.green, color.blue, coasting as f32),
            extra: Vec4::new(
                halo_m(self.robot.sigma_m) as f32,
                self.contact as f32,
                0.0,
                0.0,
            ),
        }
    }
}

impl Tracks {
    fn set(&mut self, robots: &Robots) {
        let fresh = robots.version == ROBOTS_VERSION;
        let list = if fresh { &robots.robots[..] } else { &[] };
        self.opacity = if fresh {
            f64::from(robots.opacity.clamp(0.0, 1.0))
        } else {
            0.0
        };
        let age_s = (protocol::now_us().saturating_sub(robots.at_us)) as f64 / 1e6;
        let extrapolate_s = f64::from(robots.extrapolate_s.max(0.0));
        for track in &mut self.tracks {
            track.leaving |= !list.iter().any(|robot| robot.id == track.robot.id);
        }
        for robot in list {
            match self.tracks.iter_mut().find(|t| t.robot.id == robot.id) {
                Some(track) => track.update(*robot, age_s, extrapolate_s),
                None => self.tracks.push(Track::new(*robot, age_s, extrapolate_s)),
            }
        }
        while self.tracks.len() > SLOTS {
            let gone = self
                .tracks
                .iter()
                .enumerate()
                .filter(|(_, t)| t.leaving)
                .min_by(|(_, a), (_, b)| a.presence.total_cmp(&b.presence))
                .map_or(0, |(i, _)| i);
            self.tracks.remove(gone);
        }
    }

    fn step(&mut self, dt: f64) {
        self.restack();
        for track in &mut self.tracks {
            track.step(dt);
        }
        self.tracks.retain(|t| !(t.leaving && t.presence <= 0.0));
    }

    /// Unsure robots go over the solid ones, which would hide them. Two that touch keep their
    /// order, since one would be seen to jump over the other.
    fn restack(&mut self) {
        for end in (1..self.tracks.len()).rev() {
            for i in 0..end {
                let (below, above) = (&self.tracks[i], &self.tracks[i + 1]);
                if !below.is_sure && above.is_sure && !below.touches(above) {
                    self.tracks.swap(i, i + 1);
                }
            }
        }
    }

    fn slots(&self, opacity: f32) -> [SlotUniform; SLOTS] {
        let mut slots = [SlotUniform::default(); SLOTS];
        let opacity = f64::from(opacity) * self.opacity;
        for (slot, track) in slots.iter_mut().zip(&self.tracks) {
            *slot = track.slot(opacity);
        }
        slots
    }
}

fn find_touching(slots: &mut [SlotUniform; SLOTS]) {
    let seen = *slots;
    for (i, slot) in slots.iter_mut().enumerate() {
        let touching = seen.iter().enumerate().filter(|&(j, other)| {
            let reach = REACH_M as f32 * (slot.place.w + other.place.w);
            j != i
                && slot.is_drawn()
                && other.is_drawn()
                && slot.place.xy().distance(other.place.xy()) < reach
        });
        slot.extra.z = touching.map(|(j, _)| 1 << j).sum::<u32>() as f32;
    }
}

/// Robots apart from each other are painted from far to near. Of robots that touch, what is
/// inside another comes first, then the sides, then the tops in the order of their slots: which
/// top is over the other does not depend on `eye`.
fn painted(slots: &[SlotUniform; SLOTS], eye: Vec3) -> Vec<(usize, Part)> {
    let distance = |slot: usize| slots[slot].place.xy().distance_squared(eye.xz());
    let mut far_first: Vec<_> = (0..SLOTS).filter(|&slot| slots[slot].is_drawn()).collect();
    far_first.sort_by(|&a, &b| distance(b).total_cmp(&distance(a)));
    let mut parts = Vec::with_capacity(PARTS);
    for &slot in &far_first {
        for &other in &far_first {
            let inner = (other, Part::Inner);
            let touches = slots[slot].touches(other) || other == slot && slots[slot].extra.z > 0.0;
            if touches && !parts.contains(&inner) {
                parts.push(inner);
            }
        }
        parts.push((slot, Part::Side));
        for top in 0..SLOTS {
            let is_ready = parts.contains(&(top, Part::Side))
                && !parts.contains(&(top, Part::Top))
                && (0..SLOTS)
                    .filter(|&other| slots[top].touches(other))
                    .all(|other| {
                        parts.contains(&(other, Part::Side))
                            && (other > top || parts.contains(&(other, Part::Top)))
                    });
            if is_ready {
                parts.push((top, Part::Top));
            }
        }
    }
    parts
}

fn packed(parts: impl Iterator<Item = (usize, Part)>) -> [UVec4; PARTS / 4] {
    let mut packed = [UVec4::ZERO; PARTS / 4];
    for (i, (slot, part)) in parts.enumerate() {
        packed[i / 4][i % 4] = 1 + slot as u32 * 3 + part as u32;
    }
    packed
}

fn round_target(robot: &OtherRobot) -> f64 {
    f64::from(u8::from(robot.heading.is_none()))
}

fn is_confident(robot: &OtherRobot, least: f32) -> bool {
    robot.confidence.is_some_and(|c| c >= least)
}

fn fill_target(is_sure: bool) -> f64 {
    f64::from(u8::from(is_sure))
}

fn confidence_opacity(robot: &OtherRobot) -> f64 {
    robot.confidence.map_or(OPACITY_UNKNOWN, |c| {
        OPACITY_AT_NONE + (1.0 - OPACITY_AT_NONE) * f64::from(c.clamp(0.0, 1.0))
    })
}

fn halo_m(sigma_m: f32) -> f64 {
    (HALO_PER_SIGMA * f64::from(sigma_m.max(0.0))).clamp(HALO_MIN_M, HALO_MAX_M)
}

fn smooth(t: f64) -> f64 {
    t * t * (3.0 - 2.0 * t)
}

/// The edge of the bumper, counterclockwise seen from above from the middle of its front: a point
/// and its outward normal for each of `count` even steps along it.
fn rounded_square(count: usize) -> Vec<([f64; 2], [f64; 2])> {
    let straight = 2.0 * (HALF_M - CORNER_M);
    let arc = FRAC_PI_2 * CORNER_M;
    let side = straight + arc;
    (0..count)
        .map(|i| {
            let along = i as f64 / count as f64 * 4.0 * side + straight / 2.0;
            let quarter = (along / side).floor();
            let rest = along - quarter * side;
            let (point, normal) = if rest < straight {
                ([rest - straight / 2.0, HALF_M], [0.0, 1.0])
            } else {
                let angle = (rest - straight) / CORNER_M;
                let normal = [angle.sin(), angle.cos()];
                let middle = HALF_M - CORNER_M;
                (
                    [middle + CORNER_M * normal[0], middle + CORNER_M * normal[1]],
                    normal,
                )
            };
            let turn = |[x, z]: [f64; 2]| {
                let (sin, cos) = (-quarter * FRAC_PI_2).sin_cos();
                [x * cos - z * sin, x * sin + z * cos]
            };
            (turn(point), turn(normal))
        })
        .collect()
}

/// For each part a band around the round puck, with its upper edge at y 1; the square attribute
/// holds the same point on the square one and its normal. The shader makes a top of it by pulling
/// the upper edge in to the middle and the lower one up.
fn body_mesh() -> Mesh {
    let edge = rounded_square(AROUND);
    let mut positions = Vec::new();
    let mut squares = Vec::new();
    let mut parts = Vec::new();
    let mut indices = Vec::new();
    for part in 0..PARTS {
        let first = positions.len() as u32;
        for y in [1.0, 0.0] {
            for &([x, z], normal) in &edge {
                let to_round = HALF_M / x.hypot(z);
                positions.push([(x * to_round) as f32, y, (z * to_round) as f32]);
                squares.push([x, z, normal[0], normal[1]].map(|v| v as f32));
                parts.push(part as f32);
            }
        }
        let n = AROUND as u32;
        for k in 0..n {
            let next = (k + 1) % n;
            let (a, b) = (first + k, first + next);
            let (c, d) = (a + n, b + n);
            indices.extend([a, c, b, b, c, d]);
        }
    }
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(ATTRIBUTE_SQUARE, squares)
    .with_inserted_attribute(ATTRIBUTE_INDEX, parts)
    .with_inserted_indices(Indices::U32(indices))
}

/// For each slot a square from -1 to 1, cut so that it bends over a bump.
fn halo_mesh() -> Mesh {
    let row = HALO_CUTS + 1;
    let mut positions = Vec::new();
    let mut slots = Vec::new();
    let mut indices = Vec::new();
    for slot in 0..SLOTS {
        let first = positions.len() as u32;
        for i in 0..row {
            for j in 0..row {
                let at = |k: u32| k as f32 / HALO_CUTS as f32 * 2.0 - 1.0;
                positions.push([at(j), 0.0, at(i)]);
                slots.push(slot as f32);
            }
        }
        for i in 0..HALO_CUTS {
            for j in 0..HALO_CUTS {
                let a = first + i * row + j;
                indices.extend([a, a + row, a + 1, a + 1, a + row, a + row + 1]);
            }
        }
    }
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(ATTRIBUTE_INDEX, slots)
    .with_inserted_indices(Indices::U32(indices))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn robot(id: u8) -> OtherRobot {
        OtherRobot {
            id,
            bumpers: Bumpers::Red,
            position: [5.0, 3.0],
            velocity: None,
            heading: Some(0.6),
            sigma_m: 0.1,
            confidence: Some(1.0),
            coasting: false,
            contact: None,
        }
    }

    fn robots(list: Vec<OtherRobot>) -> Robots {
        Robots {
            version: ROBOTS_VERSION,
            at_us: protocol::now_us(),
            extrapolate_s: 0.3,
            opacity: 1.0,
            robots: list,
        }
    }

    fn forward_on_field(slot: &SlotUniform) -> [f64; 2] {
        let yaw = f64::from(slot.place.z);
        let world = [yaw.sin(), yaw.cos()];
        [-world[0], world[1]]
    }

    fn settled(list: Vec<OtherRobot>) -> Tracks {
        let mut tracks = Tracks::default();
        tracks.set(&robots(list));
        tracks.step(1.0);
        tracks
    }

    #[test]
    fn a_robot_stands_where_the_field_frame_puts_it_and_faces_its_heading() {
        let tracks = settled(vec![OtherRobot {
            position: [1.0, 2.0],
            ..robot(1)
        }]);
        let slot = tracks.slots(1.0)[0];
        assert!(
            (slot.place.x - 7.2705).abs() < 1e-4,
            "X = 8.2705 - x: {slot:?}"
        );
        assert!(
            (slot.place.y + 2.0345).abs() < 1e-4,
            "Z = y - 4.0345: {slot:?}"
        );
        assert!((f64::from(slot.place.z) - (0.6 - FRAC_PI_2)).abs() < 1e-5);
        let [x, y] = forward_on_field(&slot);
        assert!((x - 0.6f64.cos()).abs() < 1e-5 && (y - 0.6f64.sin()).abs() < 1e-5);
        assert_eq!(slot.look.x, 1.0);
        assert_eq!((slot.look.y, slot.look.z, slot.look.w), (1.0, 0.0, 1.0));
    }

    #[test]
    fn it_is_carried_forward_by_its_velocity_for_a_while_only() {
        let mut tracks = Tracks::default();
        tracks.set(&robots(vec![OtherRobot {
            velocity: Some([2.0, 0.0]),
            ..robot(1)
        }]));
        tracks.step(0.1);
        assert!((tracks.tracks[0].drawn()[0] - 5.2).abs() < 1e-3);
        tracks.step(1.0);
        assert!(
            (tracks.tracks[0].drawn()[0] - 5.6).abs() < 1e-3,
            "0.3 s at most"
        );
    }

    #[test]
    fn a_new_value_moves_it_smoothly_and_a_far_one_snaps() {
        let mut tracks = settled(vec![robot(1)]);
        tracks.set(&robots(vec![OtherRobot {
            position: [5.2, 3.0],
            ..robot(1)
        }]));
        assert!((tracks.tracks[0].drawn()[0] - 5.0).abs() < 1e-6, "no jump");
        tracks.step(SETTLE_S);
        let x = tracks.tracks[0].drawn()[0];
        assert!(x > 5.1 && x < 5.2, "{x}");
        tracks.set(&robots(vec![OtherRobot {
            position: [9.0, 3.0],
            ..robot(1)
        }]));
        assert_eq!(tracks.tracks[0].drawn()[0], 9.0);
    }

    #[test]
    fn a_new_id_fades_in_where_it_is_and_a_dropped_one_fades_out() {
        let mut tracks = settled(vec![robot(1)]);
        tracks.set(&robots(vec![OtherRobot {
            position: [5.3, 3.0],
            ..robot(2)
        }]));
        let slots = tracks.slots(1.0);
        assert_eq!(slots[0].look.x, 1.0, "1 is leaving");
        assert_eq!(slots[1].look.x, 0.0, "2 starts unseen");
        assert!(
            (slots[1].place.x - (8.2705 - 5.3)).abs() < 1e-4,
            "never from 1"
        );
        tracks.step(APPEAR_S / 2.0);
        let slots = tracks.slots(1.0);
        assert!(slots[0].look.x > 0.0 && slots[0].look.x < 1.0);
        assert!(slots[1].look.x > 0.0 && slots[1].look.x < 1.0);
        tracks.step(APPEAR_S);
        assert_eq!(tracks.tracks.len(), 1);
        assert_eq!(tracks.tracks[0].robot.id, 2);
    }

    #[test]
    fn the_look_follows_heading_confidence_sigma_and_contact() {
        let tracks = settled(vec![
            OtherRobot {
                heading: None,
                ..robot(1)
            },
            OtherRobot {
                confidence: Some(0.3),
                ..robot(2)
            },
            OtherRobot {
                confidence: None,
                sigma_m: 12.75,
                ..robot(3)
            },
            OtherRobot {
                coasting: true,
                contact: Some(protocol::RobotContact::Partner),
                bumpers: Bumpers::Unknown,
                ..robot(4)
            },
        ]);
        let [round, unsure, unknown, coasting] = [1, 2, 3, 4].map(|id| {
            let at = tracks.tracks.iter().position(|t| t.robot.id == id);
            tracks.slots(0.5)[at.unwrap()]
        });
        assert_eq!(
            (round.look.z, round.look.w),
            (1.0, 0.0),
            "a puck without a wedge"
        );
        assert_eq!(unsure.look.y, 0.0, "an outline below 50");
        assert!((unsure.look.x - 0.5 * (0.4 + 0.6 * 0.3)).abs() < 1e-6);
        assert_eq!(unknown.look.y, 0.0);
        assert_eq!(unknown.extra.x as f64, HALO_MAX_M);
        assert!((round.extra.x as f64 - 0.15).abs() < 1e-6);
        assert_eq!((coasting.tint.w, coasting.extra.y), (1.0, 1.0));
        assert!((coasting.look.x - 0.5 * COASTING_DIM as f32).abs() < 1e-6);
        let grey = Color::srgb_u8(GREY[0], GREY[1], GREY[2]).to_linear();
        assert_eq!(coasting.tint.x, grey.red);
    }

    fn at(id: u8, position: [f64; 2], confidence: f32) -> OtherRobot {
        OtherRobot {
            position,
            confidence: Some(confidence),
            ..robot(id)
        }
    }

    fn looks_sure(tracks: &mut Tracks, confidences: &[f32]) -> Vec<bool> {
        let look = |&confidence: &f32| {
            tracks.set(&robots(vec![at(1, [5.0, 3.0], confidence)]));
            tracks.step(0.1);
            tracks.tracks[0].is_sure
        };
        confidences.iter().map(look).collect()
    }

    #[test]
    fn confidence_that_hovers_around_half_does_not_change_the_look() {
        let hovering = [0.45, 0.55, 0.41, 0.59, 0.4, 0.5];
        for first in [0.52, 0.48] {
            let mut tracks = settled(vec![at(1, [5.0, 3.0], first)]);
            let looks = looks_sure(&mut tracks, &hovering);
            assert_eq!(looks, [first >= 0.5; 6]);
            assert_eq!(tracks.slots(1.0)[0].is_solid(), first >= 0.5);
        }
    }

    #[test]
    fn a_clear_change_of_confidence_shows_with_the_value_that_brings_it() {
        let mut tracks = settled(vec![at(1, [5.0, 3.0], 0.9)]);
        let looks = looks_sure(&mut tracks, &[0.4, 0.39, 0.59, 0.6, 0.1]);
        assert_eq!(looks, [true, false, false, true, false]);
        tracks.step(MORPH_S);
        assert_eq!(tracks.slots(1.0)[0].look.y, 0.0);
        looks_sure(&mut tracks, &[0.9]);
        tracks.set(&robots(vec![OtherRobot {
            confidence: None,
            ..robot(1)
        }]));
        assert!(!tracks.tracks[0].is_sure, "unknown is never sure");
    }

    #[test]
    fn a_new_track_or_a_reused_id_does_not_take_the_look_of_the_old_one() {
        for (old, new) in [(0.9, 0.45), (0.1, 0.55)] {
            let is_sure = |tracks: &Tracks, id| {
                let track = tracks.tracks.iter().find(|t| t.robot.id == id);
                track.unwrap().is_sure
            };
            let mut tracks = settled(vec![at(1, [5.0, 3.0], old)]);
            tracks.set(&robots(vec![at(2, [5.0, 3.0], new)]));
            assert_eq!(is_sure(&tracks, 2), new >= 0.5, "another id");

            let mut tracks = settled(vec![at(1, [5.0, 3.0], old)]);
            tracks.set(&robots(vec![]));
            tracks.step(APPEAR_S / 2.0);
            tracks.set(&robots(vec![at(1, [5.0, 3.0], new)]));
            assert_eq!(is_sure(&tracks, 1), new >= 0.5, "back while it fades out");
            assert!(!tracks.tracks[0].leaving);

            let mut tracks = settled(vec![at(1, [5.0, 3.0], old)]);
            tracks.set(&robots(vec![at(1, [9.0, 3.0], new)]));
            assert_eq!(is_sure(&tracks, 1), new >= 0.5, "far from the old one");
        }
    }

    fn painted_from(tracks: &Tracks, eye: [f64; 2]) -> Vec<(u8, Part)> {
        let mut slots = tracks.slots(1.0);
        find_touching(&mut slots);
        let eye = frame::to_world(eye[0], eye[1]);
        painted(&slots, Vec3::new(eye.x as f32, 2.0, eye.z as f32))
            .into_iter()
            .map(|(slot, part)| (tracks.tracks[slot].robot.id, part))
            .collect()
    }

    fn tops(tracks: &Tracks, eye: [f64; 2]) -> Vec<u8> {
        let parts = painted_from(tracks, eye).into_iter();
        parts
            .filter(|(_, part)| *part == Part::Top)
            .map(|(id, _)| id)
            .collect()
    }

    #[test]
    fn robots_apart_are_painted_whole_from_far_to_near() {
        let tracks = settled(vec![
            at(1, [3.0, 4.0], 1.0),
            at(2, [5.0, 4.0], 0.3),
            at(3, [7.0, 4.0], 0.8),
        ]);
        let whole = |ids: [u8; 3]| ids.map(|id| [(id, Part::Side), (id, Part::Top)]).concat();
        assert_eq!(painted_from(&tracks, [1.0, 4.0]), whole([3, 2, 1]));
        assert_eq!(painted_from(&tracks, [9.0, 4.0]), whole([1, 2, 3]));
    }

    #[test]
    fn which_of_two_touching_robots_is_on_top_does_not_depend_on_the_camera() {
        for confidences in [[1.0, 1.0], [1.0, 0.3], [0.3, 1.0], [0.3, 0.3]] {
            let tracks = settled(vec![
                at(1, [5.0, 4.0], confidences[0]),
                at(2, [5.2, 4.1], confidences[1]),
            ]);
            let first = tops(&tracks, [1.0, 4.0]);
            for step in 0..64 {
                let angle = f64::from(step) / 64.0 * 4.0 * FRAC_PI_2;
                let eye = [5.1 + 3.0 * angle.cos(), 4.05 + 3.0 * angle.sin()];
                assert_eq!(tops(&tracks, eye), first);
                let parts = painted_from(&tracks, eye).into_iter().map(|(_, part)| part);
                assert_eq!(
                    parts.collect::<Vec<_>>(),
                    [Part::Inner, Part::Side, Part::Top]
                        .map(|p| [p; 2])
                        .concat()
                );
            }
        }
    }

    #[test]
    fn a_crowd_of_robots_is_painted_once_each_with_every_side_before_the_tops_it_touches() {
        let crowd = (0..SLOTS as u8).map(|i| {
            let (x, y) = (f64::from(i % 4), f64::from(i / 4));
            at(i, [4.0 + 0.7 * x, 2.0 + 0.9 * y], f32::from(i % 3) / 2.0)
        });
        let tracks = settled(crowd.collect());
        let mut slots = tracks.slots(1.0);
        find_touching(&mut slots);
        let parts = painted(&slots, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(parts.len(), PARTS);
        let place = |part| parts.iter().position(|p| *p == part).unwrap();
        for a in 0..SLOTS {
            for b in (0..SLOTS).filter(|&b| slots[a].touches(b)) {
                assert!(slots[b].touches(a));
                assert!(place((a, Part::Inner)) < place((b, Part::Side)));
                assert!(place((a, Part::Side)) < place((b, Part::Top)));
                assert_eq!(a < b, place((a, Part::Top)) < place((b, Part::Top)));
            }
        }
    }

    #[test]
    fn an_unsure_robot_is_over_a_solid_one_and_none_changes_places_while_they_touch() {
        let eye = [1.0, 4.0];
        let pair = |near: f32, far: f32, x: f64| {
            robots(vec![at(1, [5.0, 4.0], near), at(2, [x, 4.0], far)])
        };
        let mut tracks = settled(pair(0.3, 1.0, 5.2).robots);
        assert_eq!(tops(&tracks, eye), [2, 1]);
        tracks.set(&pair(1.0, 0.3, 5.2));
        for _ in 0..30 {
            tracks.step(0.02);
            assert_eq!(tops(&tracks, eye), [2, 1]);
        }
        tracks.set(&pair(1.0, 0.3, 8.0));
        tracks.step(1.0);
        tracks.set(&pair(1.0, 0.3, 5.2));
        tracks.step(1.0);
        assert_eq!(tops(&tracks, eye), [1, 2]);
    }

    #[test]
    fn a_version_it_does_not_know_draws_nothing() {
        let mut tracks = settled(vec![robot(1)]);
        tracks.set(&Robots {
            version: ROBOTS_VERSION + 1,
            ..robots(vec![robot(1)])
        });
        tracks.step(1.0);
        assert!(tracks.slots(1.0).iter().all(|slot| slot.look.x == 0.0));
    }

    #[test]
    fn the_meshes_hold_every_slot_and_face_outward() {
        let edge = rounded_square(AROUND);
        for pair in edge.windows(2) {
            let ([a, b], [c, d]) = (pair[0].0, pair[1].0);
            assert!(
                a * d - b * c < 0.0,
                "clockwise in x, z is counterclockwise from above"
            );
        }
        for (point, normal) in &edge {
            let along = point[0] * normal[0] + point[1] * normal[1];
            assert!(along > 0.0 && point[0].abs().max(point[1].abs()) <= HALF_M + 1e-9);
        }
        let body = body_mesh();
        assert_eq!(body.count_vertices(), PARTS * 2 * AROUND);
        assert_eq!(halo_mesh().count_vertices(), SLOTS * 81);
    }
}
