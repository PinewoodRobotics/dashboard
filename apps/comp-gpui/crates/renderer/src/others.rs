//! The other robots on the field: low dark pucks at bumper size with bumpers in their alliance
//! colour, each on a soft halo as wide as its position is uncertain. All of them are three draws,
//! the halos on the carpet under the path, then the solid pucks and the outlines over it, from one
//! mesh each that holds every slot; where each robot is and how it looks lives in one uniform.

use std::f64::consts::FRAC_PI_2;

use bevy::asset::{RenderAssetUsages, uuid_handle};
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::mesh::{Indices, MeshVertexAttribute, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, Face, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
    VertexFormat,
};
use bevy::shader::{Shader, ShaderRef};
use dash_core::field::{frame, lerp_angle};
use protocol::{Bumpers, OtherRobot, ROBOTS_VERSION, Robots};

use crate::look::{OTHERS_HALO_SORT_BIAS, OTHERS_OUTLINE_SORT_BIAS, OTHERS_SORT_BIAS};

const SHADER: Handle<Shader> = uuid_handle!("9a4e2c71-58b3-4f0d-b6e1-3c7d0a2f8e95");
const ATTRIBUTE_SQUARE: MeshVertexAttribute =
    MeshVertexAttribute::new("OtherSquare", 0x3e71_c2a9_0b54, VertexFormat::Float32x4);
const ATTRIBUTE_SLOT: MeshVertexAttribute =
    MeshVertexAttribute::new("OtherSlot", 0x3e71_c2a9_0b55, VertexFormat::Float32x2);

/// Up to 8 robots at a time, and as many again that are fading out.
const SLOTS: usize = 16;
/// Half the bumper of a typical robot, and the rounding of its corners. As in `others.wesl`.
pub const HALF_M: f64 = 0.45;
const CORNER_M: f64 = 0.1;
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
const OUTLINE_BELOW: f32 = 0.5;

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
    /// Halo reach in meters, contact.
    extra: Vec4,
}

#[derive(Clone, Copy, Debug, Default, ShaderType)]
struct OthersUniform {
    slots: [SlotUniform; SLOTS],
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
    /// The robots that are sure enough to be solid.
    Body,
    /// Those that are only an outline, which one sees through.
    Outline,
}

impl Pass {
    fn draws(self, slot: &SlotUniform) -> bool {
        let is_solid = slot.look.y >= 1.0;
        slot.look.x > 0.0
            && match self {
                Self::Halo => true,
                Self::Body => is_solid,
                Self::Outline => !is_solid,
            }
    }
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
            Pass::Outline => OTHERS_OUTLINE_SORT_BIAS,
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
        attributes.push(ATTRIBUTE_SLOT.at_shader_location(2));
        descriptor.vertex.buffers = vec![layout.0.get_layout(&attributes)?];
        let (vertex, fragment) = if is_body {
            ("body_vertex", "body_fragment")
        } else {
            ("halo_vertex", "halo_fragment")
        };
        descriptor.vertex.entry_point = Some(vertex.into());
        if let Some(stage) = &mut descriptor.fragment {
            stage.entry_point = Some(fragment.into());
        }
        descriptor.primitive.cull_mode = is_body.then_some(Face::Back);
        // A puck that is drawn first hides the parts of those behind it, even though it blends.
        if pass == Pass::Body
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
            (Pass::Outline, body),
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
        far_to_near(&mut slots, eye);
        let shown = slots.iter().any(|slot| slot.look.x > 0.0);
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
                slots: slots.map(|slot| if pass.draws(&slot) { slot } else { default() }),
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
    fill: f64,
    contact: f64,
    presence: f64,
    leaving: bool,
}

impl Track {
    fn new(robot: OtherRobot, age_s: f64, extrapolate_s: f64) -> Self {
        Self {
            robot,
            age_s,
            extrapolate_s,
            offset: [0.0; 2],
            heading: robot.heading.unwrap_or(0.0),
            round: round_target(&robot),
            fill: fill_target(&robot),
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

    fn update(&mut self, robot: OtherRobot, age_s: f64, extrapolate_s: f64) {
        let was = self.drawn();
        self.robot = robot;
        self.age_s = age_s;
        self.extrapolate_s = extrapolate_s;
        let [x, y] = self.target();
        self.offset = [was[0] - x, was[1] - y];
        if self.offset[0].hypot(self.offset[1]) > SNAP_M {
            self.offset = [0.0; 2];
        }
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
        self.fill = toward(self.fill, fill_target(&self.robot), MORPH_S);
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
            track.leaving = !list.iter().any(|robot| robot.id == track.robot.id);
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
        for track in &mut self.tracks {
            track.step(dt);
        }
        self.tracks.retain(|t| !(t.leaving && t.presence <= 0.0));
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

/// One draw blends its robots in the order of their slots.
fn far_to_near(slots: &mut [SlotUniform], eye: Vec3) {
    let distance = |slot: &SlotUniform| slot.place.xy().distance_squared(eye.xz());
    slots.sort_by(|a, b| distance(b).total_cmp(&distance(a)));
}

fn round_target(robot: &OtherRobot) -> f64 {
    f64::from(u8::from(robot.heading.is_none()))
}

fn fill_target(robot: &OtherRobot) -> f64 {
    f64::from(u8::from(
        robot.confidence.is_some_and(|c| c >= OUTLINE_BELOW),
    ))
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

/// For each slot: the top as a fan, then the side. Positions are on the round puck, with the top
/// at y 1; the square attribute holds the same point on the square one and its normal.
fn body_mesh() -> Mesh {
    let edge = rounded_square(AROUND);
    let mut positions = Vec::new();
    let mut squares = Vec::new();
    let mut slots = Vec::new();
    let mut indices = Vec::new();
    for slot in 0..SLOTS {
        let first = positions.len() as u32;
        let mut push = |round: [f64; 2], y: f32, square: [f64; 2], normal: [f64; 2], side: f32| {
            positions.push([round[0] as f32, y, round[1] as f32]);
            squares.push([square[0], square[1], normal[0], normal[1]].map(|v| v as f32));
            slots.push([slot as f32, side]);
        };
        push([0.0; 2], 1.0, [0.0; 2], [0.0; 2], 0.0);
        let rounded = |p: [f64; 2]| {
            let length = p[0].hypot(p[1]);
            [p[0] / length * HALF_M, p[1] / length * HALF_M]
        };
        for side in [0.0, 1.0] {
            for y in if side == 0.0 {
                &[1.0][..]
            } else {
                &[1.0, 0.0][..]
            } {
                for &(point, normal) in &edge {
                    push(rounded(point), *y, point, normal, side);
                }
            }
        }
        let n = AROUND as u32;
        let ring = |k: u32| first + 1 + k % n;
        let side_top = |k: u32| first + 1 + n + k % n;
        let side_bottom = |k: u32| first + 1 + 2 * n + k % n;
        for k in 0..n {
            indices.extend([first, ring(k), ring(k + 1)]);
            let (a, b) = (side_top(k), side_top(k + 1));
            let (c, d) = (side_bottom(k), side_bottom(k + 1));
            indices.extend([a, c, b, b, c, d]);
        }
    }
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(ATTRIBUTE_SQUARE, squares)
    .with_inserted_attribute(ATTRIBUTE_SLOT, slots)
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
                slots.push([slot as f32, 0.0]);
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
    .with_inserted_attribute(ATTRIBUTE_SLOT, slots)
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
        let [round, unsure, unknown, coasting] = [0, 1, 2, 3].map(|i| tracks.slots(0.5)[i]);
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

    #[test]
    fn an_unsure_robot_is_drawn_after_the_solid_ones_and_each_from_far_to_near() {
        let at = |id: u8, x: f64, confidence: f32| OtherRobot {
            position: [x, 4.0],
            confidence: Some(confidence),
            ..robot(id)
        };
        let tracks = settled(vec![at(1, 3.0, 1.0), at(2, 5.0, 0.3), at(3, 7.0, 0.8)]);
        let mut slots = tracks.slots(1.0);
        let eye = frame::to_world(1.0, 4.0);
        far_to_near(&mut slots, Vec3::new(eye.x as f32, 2.0, eye.z as f32));
        let drawn = |pass: Pass| {
            let seen = slots.iter().filter(|slot| pass.draws(slot));
            seen.map(|slot| (8.2705 - f64::from(slot.place.x)).round() as i32)
                .collect::<Vec<_>>()
        };
        assert_eq!(drawn(Pass::Halo), [7, 5, 3]);
        assert_eq!(drawn(Pass::Body), [7, 3]);
        assert_eq!(drawn(Pass::Outline), [5]);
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
        assert_eq!(body.count_vertices(), SLOTS * (1 + 3 * AROUND));
        assert_eq!(halo_mesh().count_vertices(), SLOTS * 81);
    }
}
