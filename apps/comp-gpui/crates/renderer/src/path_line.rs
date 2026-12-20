//! The planned path: a wide, solid ribbon on the carpet, in its exact color because it is neither
//! lit nor tone mapped. Its mesh is built once per path and stays where it is on the field; only
//! where it starts and ends moves with the robot.

use bevy::asset::{RenderAssetUsages, uuid_handle};
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::mesh::{Indices, MeshVertexAttribute, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError, VertexFormat,
};
use bevy::shader::{Shader, ShaderRef};
use dash_core::field::frame;

use crate::centerline::{Centerline, Correction, Point, Pose};
use crate::look::{CARPET_Y, PATH_SORT_BIAS};

const SHADER: Handle<Shader> = uuid_handle!("6f3c1f0e-2f5b-4b55-9a44-0d2c6f1f7a31");
const ATTRIBUTE_DRIFT: MeshVertexAttribute =
    MeshVertexAttribute::new("PathDrift", 0x5d1c_0b1a_77e2, VertexFormat::Float32x2);

const WIDTH_M: f64 = 0.7;
/// Enough that it bends over the edges of a bump.
const SPANS_ACROSS: usize = 8;
const LIFT_M: f32 = 0.012;
/// Keeps a new path above the one it replaces.
const NEWER_LIFT_M: f32 = 0.0005;
/// The inner edge of a turn stops this close to its center, where it would begin to fold over.
const INNER_EDGE: f64 = 0.98;
const FADE_M: f64 = 1.4;
const FADE_SHARE: f64 = 0.35;
/// Where a path starts away from the robot, because it is not driving it, that end fades as well.
const LOOSE_FADE_M: f64 = 0.7;
const LOOSE_AT_M: f64 = 0.3;
/// A shorter rest of a path goes as a whole.
const STUB_M: f64 = 0.35;
const STUB_FADE_S: f64 = 0.25;
/// A new path appears over the old one in this time, and then the old one goes as fast, so that
/// where they share the ground it stays solid.
const APPEAR_S: f64 = 0.125;
/// A correction is 95% done after three times this.
const CORRECTION_S: f64 = 0.05;
/// Faster than any robot, yet slow enough to see when the robot cuts a corner.
const RETRACT_M_PER_S: f64 = 10.0;
const SIGHT_POINT_EVERY_M: f64 = 0.25;

#[derive(Clone, Copy, Debug, Default, ShaderType)]
struct PathUniform {
    color: LinearRgba,
    start: f32,
    end: f32,
    start_fade: f32,
    fade: f32,
    drift: f32,
    lift: f32,
}

#[derive(Asset, AsBindGroup, TypePath, Clone, Debug, Default)]
struct PathMaterial {
    #[uniform(0)]
    line: PathUniform,
    sort_bias: f32,
}

impl Material for PathMaterial {
    fn vertex_shader() -> ShaderRef {
        SHADER.into()
    }

    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }

    /// Depth is tested but not written, so a path that crosses itself stays solid: whatever is
    /// drawn over it there has its color.
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }

    fn depth_bias(&self) -> f32 {
        self.sort_bias
    }

    fn enable_prepass() -> bool {
        false
    }

    fn specialize(
        _: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        _: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.vertex.buffers = vec![layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_UV_0.at_shader_location(1),
            ATTRIBUTE_DRIFT.at_shader_location(2),
        ])?];
        descriptor.vertex.entry_point = Some("vertex".into());
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

pub fn plugin(app: &mut App) {
    app.world_mut()
        .resource_mut::<Assets<Shader>>()
        .insert(
            SHADER.id(),
            Shader::from_wesl(include_str!("path_line.wesl"), "renderer/path_line.wesl"),
        )
        .expect("a fixed shader id is always free");
    app.add_plugins(MaterialPlugin::<PathMaterial>::default());
}

pub struct PathLine {
    ribbons: [Ribbon; 2],
    /// Which ribbon shows the newest path. The other may still be on its way out.
    current: usize,
    /// The newest path, until it is clear how to bring it in.
    arrived: Option<Centerline>,
    /// The newest path is empty.
    cleared: bool,
}

impl PathLine {
    pub fn new(layers: &RenderLayers, world: &mut World) -> Self {
        Self {
            ribbons: [(); 2].map(|_| Ribbon::new(layers, world)),
            current: 0,
            arrived: None,
            cleared: true,
        }
    }

    pub fn set_points(&mut self, points: &[[f32; 2]]) {
        self.arrived = Centerline::new(points);
        self.cleared = self.arrived.is_none();
    }

    /// Shows what is left of the path ahead of `robot`. `warm_up` draws it even if there is none,
    /// so that its pipeline is not compiled when the first path arrives.
    pub fn update(
        &mut self,
        dt: f64,
        robot: Option<Pose>,
        look: &camera_rig::PathLine,
        warm_up: bool,
        world: &mut World,
    ) {
        if let Some(line) = self.arrived.take() {
            self.arrived = self.bring_in(line, world);
        }
        let step = dt / APPEAR_S;
        let (current, other) = (self.current, 1 - self.current);
        let settled = self.ribbons[current].presence >= 1.0;
        let change = if self.cleared { -step } else { step };
        self.ribbons[current].appear(change);
        if settled || self.cleared {
            self.ribbons[other].appear(-step);
        }
        for (index, ribbon) in self.ribbons.iter_mut().enumerate() {
            ribbon.follow(robot, dt);
            ribbon.show(look, index == current, warm_up, world);
        }
    }

    /// Returns the line if it has to wait for an earlier change of path to finish.
    fn bring_in(&mut self, line: Centerline, world: &mut World) -> Option<Centerline> {
        let shown = &mut self.ribbons[self.current];
        if shown.presence > 0.0 {
            if let Some(correction) = line.correction_of(&shown.drawn_points(), shown.end()) {
                shown.correct(line, correction, world);
                return None;
            }
            if self.ribbons[1 - self.current].presence > 0.0 {
                return Some(line);
            }
            self.current = 1 - self.current;
        }
        self.ribbons[self.current].replace(line, world);
        None
    }

    /// Points along the path that the driver should be able to see.
    pub fn sight_points(&self) -> Vec<Point> {
        self.ribbons[self.current].sight_points()
    }
}

struct Ribbon {
    entity: Entity,
    material: Handle<PathMaterial>,
    line: Option<Centerline>,
    /// Meters to the left of each point where the path ran before its last correction, of which
    /// `drift` is still to be made up.
    left: Vec<f64>,
    drift: f64,
    /// Meters of a longer path that are still to be shown.
    unshown: f64,
    travelled: f64,
    start: Option<f64>,
    start_fade: f64,
    presence: f64,
    /// Goes to 0 when hardly anything is left of the path.
    remaining: f64,
}

impl Ribbon {
    fn new(layers: &RenderLayers, world: &mut World) -> Self {
        let material = world
            .resource_mut::<Assets<PathMaterial>>()
            .add(PathMaterial::default());
        let placeholder = Centerline::new(&[[0.0, 0.0], [1.0, 0.0]]).expect("two points");
        let left = vec![0.0; placeholder.points.len()];
        let mesh = world
            .resource_mut::<Assets<Mesh>>()
            .add(mesh(&placeholder, &left));
        let entity = world
            .spawn((
                Mesh3d(mesh),
                MeshMaterial3d(material.clone()),
                Transform::from_xyz(0.0, CARPET_Y, 0.0),
                Visibility::Hidden,
                NoFrustumCulling,
                layers.clone(),
            ))
            .id();
        Self {
            entity,
            material,
            line: None,
            left: Vec::new(),
            drift: 0.0,
            unshown: 0.0,
            travelled: 0.0,
            start: None,
            start_fade: 0.0,
            presence: 0.0,
            remaining: 1.0,
        }
    }

    fn end(&self) -> f64 {
        self.line.as_ref().map_or(0.0, Centerline::length) - self.unshown
    }

    fn drawn_points(&self) -> Vec<Point> {
        let Some(line) = &self.line else {
            return Vec::new();
        };
        line.points
            .iter()
            .zip(&line.left)
            .zip(&self.left)
            .map(|((point, normal), left)| {
                [0, 1].map(|axis| point[axis] + normal[axis] * left * self.drift)
            })
            .collect()
    }

    fn replace(&mut self, line: Centerline, world: &mut World) {
        self.left = vec![0.0; line.points.len()];
        self.unshown = 0.0;
        self.presence = 0.0;
        self.remaining = 1.0;
        self.set_line(line, world);
    }

    fn correct(&mut self, line: Centerline, correction: Correction, world: &mut World) {
        self.left = correction.left;
        self.unshown = correction.longer_by;
        self.set_line(line, world);
    }

    fn set_line(&mut self, line: Centerline, world: &mut World) {
        let mesh = world
            .resource_mut::<Assets<Mesh>>()
            .add(mesh(&line, &self.left));
        world.entity_mut(self.entity).insert(Mesh3d(mesh));
        self.line = Some(line);
        self.drift = 1.0;
        self.travelled = 0.0;
        self.start = None;
    }

    fn appear(&mut self, change: f64) {
        self.presence = (self.presence + change).clamp(0.0, 1.0);
    }

    fn follow(&mut self, robot: Option<Pose>, dt: f64) {
        let Some(line) = &self.line else {
            return;
        };
        if let Some(robot) = robot {
            self.travelled = match self.start {
                Some(_) => line.follow(self.travelled, robot),
                None => line.find(robot),
            };
            let wanted = line.leaves_robot_at(self.travelled, robot);
            let most = RETRACT_M_PER_S * dt;
            let start = match self.start {
                Some(start) => start + (wanted - start).clamp(-most, most),
                None => wanted,
            };
            let outside = robot.distance_to(line.at(start));
            self.start_fade = LOOSE_FADE_M * (outside / LOOSE_AT_M).clamp(0.0, 1.0);
            self.start = Some(start);
        }
        let left = (-dt / CORRECTION_S).exp();
        self.drift *= left;
        self.unshown *= left;
        let is_stub = self.end() - self.start.unwrap_or(0.0) < STUB_M;
        let change = if is_stub { -dt } else { dt } / STUB_FADE_S;
        self.remaining = (self.remaining + change).clamp(0.0, 1.0);
    }

    fn sight_points(&self) -> Vec<Point> {
        let Some(line) = &self.line else {
            return Vec::new();
        };
        let start = self.start.unwrap_or(0.0);
        let count = ((self.end() - start) / SIGHT_POINT_EVERY_M).max(0.0) as usize;
        (0..=count)
            .map(|i| start + i as f64 * SIGHT_POINT_EVERY_M)
            .filter(|&along| along < self.end() - fade(start, self.end()) * 0.35)
            .map(|along| line.at(along))
            .collect()
    }

    fn show(&self, look: &camera_rig::PathLine, is_newest: bool, warm_up: bool, world: &mut World) {
        let opacity = look.opacity * self.presence * self.remaining;
        let visible = opacity > 0.0 || warm_up;
        let visibility = if visible {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if world.get(self.entity) != Some(&visibility) {
            world.entity_mut(self.entity).insert(visibility);
        }
        if !visible {
            return;
        }
        let [r, g, b] = look.color.map(|c| c as f32);
        let start = self.start.unwrap_or(0.0);
        let above = if is_newest { 1.0 } else { 0.0 };
        if let Some(mut material) = world
            .resource_mut::<Assets<PathMaterial>>()
            .get_mut(&self.material)
        {
            *material = PathMaterial {
                line: PathUniform {
                    color: Color::srgba(r, g, b, opacity as f32).into(),
                    start: start as f32,
                    start_fade: self.start_fade as f32,
                    end: self.end() as f32,
                    fade: fade(start, self.end()) as f32,
                    drift: self.drift as f32,
                    lift: LIFT_M + above * NEWER_LIFT_M,
                },
                sort_bias: PATH_SORT_BIAS + above * 1.0e3,
            };
        }
    }
}

fn fade(start: f64, end: f64) -> f64 {
    (FADE_SHARE * (end - start)).clamp(1e-3, FADE_M)
}

fn mesh(line: &Centerline, left: &[f64]) -> Mesh {
    let vertices = line.points.len() * (SPANS_ACROSS + 1);
    let mut positions = Vec::with_capacity(vertices);
    let mut uvs = Vec::with_capacity(vertices);
    let mut drifts = Vec::with_capacity(vertices);
    for (i, &[x, y]) in line.points.iter().enumerate() {
        let normal = line.left[i];
        let here = frame::to_world(x, y);
        let there = frame::to_world(x + normal[0] * left[i], y + normal[1] * left[i]);
        for j in 0..=SPANS_ACROSS {
            let across = j as f64 / SPANS_ACROSS as f64;
            let mut aside = (across - 0.5) * WIDTH_M;
            if line.curvature[i] * aside > INNER_EDGE {
                aside = INNER_EDGE / line.curvature[i];
            }
            let vertex = frame::to_world(x + normal[0] * aside, y + normal[1] * aside);
            positions.push([vertex.x as f32, 0.0, vertex.z as f32]);
            uvs.push([line.along[i] as f32, across as f32]);
            drifts.push([(there.x - here.x) as f32, (there.z - here.z) as f32]);
        }
    }
    let row = SPANS_ACROSS as u32 + 1;
    let indices = (0..line.points.len() as u32 - 1)
        .flat_map(|i| (0..SPANS_ACROSS as u32).map(move |j| i * row + j))
        .flat_map(|a| [a, a + 1, a + row + 1, a, a + row + 1, a + row])
        .collect();
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_attribute(ATTRIBUTE_DRIFT, drifts)
    .with_inserted_indices(Indices::U32(indices))
}
