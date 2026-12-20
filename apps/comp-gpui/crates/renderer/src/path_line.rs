//! The planned path: a wide, solid ribbon on the carpet, in its exact color because it is neither
//! lit nor tone mapped. Its mesh is built once per path and stays where it is on the field; only
//! where it starts and ends moves with the robot.

use bevy::asset::{RenderAssetUsages, uuid_handle};
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::mesh::{Indices, MeshVertexAttribute, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, ColorWrites, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
    VertexFormat,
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
/// Keeps a new path in front of the one it replaces, as a share of the distance to the camera. It
/// is more than `path_line.wesl` sets the parts of one path apart by.
const NEWER_IS_NEARER: f32 = 4.0e-4;
/// The inner edge of a turn stops this close to its center, where it would begin to fold over.
const INNER_EDGE: f64 = 0.98;
const FADE_M: f64 = 1.4;
const FADE_SHARE: f64 = 0.35;
/// Where a path starts away from the robot, because it is not driving it, that end fades as well.
const LOOSE_FADE_M: f64 = 0.7;
const LOOSE_AT_M: f64 = 0.3;
/// A robot beside its path covers only part of the width at the start, so the ribbon starts that
/// narrow and gets its full width in this length.
const WIDEN_M: f64 = 0.6;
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
    cut_off: Vec2,
    widen: f32,
    drift: f32,
    lift: f32,
    nearer: f32,
}

#[derive(Asset, AsBindGroup, TypePath, Clone, Debug, Default)]
#[bind_group_data(Pass)]
struct PathMaterial {
    #[uniform(0)]
    line: PathUniform,
    sort_bias: f32,
    pass: Pass,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum Pass {
    /// Keeps a translucent path that crosses itself from showing twice at the crossing.
    Depth,
    #[default]
    Surface,
}

impl From<&PathMaterial> for Pass {
    fn from(material: &PathMaterial) -> Self {
        material.pass
    }
}

impl Material for PathMaterial {
    fn vertex_shader() -> ShaderRef {
        SHADER.into()
    }

    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }

    /// The surface does not write depth, so that the soft edges of a path that crosses itself lie
    /// on the part below and not on the carpet.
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
        key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.vertex.buffers = vec![layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_UV_0.at_shader_location(1),
            ATTRIBUTE_DRIFT.at_shader_location(2),
        ])?];
        descriptor.vertex.entry_point = Some("vertex".into());
        descriptor.primitive.cull_mode = None;
        let is_depth = key.bind_group_data == Pass::Depth;
        if let Some(fragment) = &mut descriptor.fragment {
            fragment.entry_point = Some(if is_depth { "depth_only" } else { "fragment" }.into());
            if is_depth {
                for target in fragment.targets.iter_mut().flatten() {
                    target.write_mask = ColorWrites::empty();
                }
            }
        }
        if is_depth && let Some(depth) = &mut descriptor.depth_stencil {
            depth.depth_write_enabled = Some(true);
            // As for the field: a hair behind the surface that is drawn after it.
            depth.bias.constant = -8;
        }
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

    pub fn sight_points(&self) -> Vec<Point> {
        self.ribbons[self.current].sight_points()
    }
}

struct Layer {
    pass: Pass,
    entity: Entity,
    material: Handle<PathMaterial>,
}

struct Ribbon {
    layers: [Layer; 2],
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
    /// The shares of the width on the right and on the left that are missing at the start.
    cut_off: [f64; 2],
    presence: f64,
    remaining: f64,
}

impl Ribbon {
    fn new(layers: &RenderLayers, world: &mut World) -> Self {
        let placeholder = Centerline::new(&[[0.0, 0.0], [1.0, 0.0]]).expect("two points");
        let left = vec![0.0; placeholder.points.len()];
        let mesh = world
            .resource_mut::<Assets<Mesh>>()
            .add(mesh(&placeholder, &left));
        let layers = [Pass::Depth, Pass::Surface].map(|pass| {
            let material = world
                .resource_mut::<Assets<PathMaterial>>()
                .add(PathMaterial { pass, ..default() });
            let entity = world
                .spawn((
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(material.clone()),
                    Transform::from_xyz(0.0, CARPET_Y, 0.0),
                    Visibility::Hidden,
                    NoFrustumCulling,
                    layers.clone(),
                ))
                .id();
            Layer {
                pass,
                entity,
                material,
            }
        });
        Self {
            layers,
            line: None,
            left: Vec::new(),
            drift: 0.0,
            unshown: 0.0,
            travelled: 0.0,
            start: None,
            start_fade: 0.0,
            cut_off: [0.0; 2],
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
        for layer in &self.layers {
            world.entity_mut(layer.entity).insert(Mesh3d(mesh.clone()));
        }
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
            let aside = line.left_at(self.travelled);
            let here = line.along.partition_point(|&along| along < self.travelled);
            let drift = self.left[here.min(self.left.len() - 1)] * self.drift;
            // The same as moving the line to where it is drawn.
            let robot = Pose {
                x: robot.x - aside[0] * drift,
                y: robot.y - aside[1] * drift,
                ..robot
            };
            let half_width = WIDTH_M / 2.0;
            let wanted = line.starts_at(self.travelled, robot, half_width);
            let most = RETRACT_M_PER_S * dt;
            let start = match self.start {
                Some(start) => start + (wanted - start).clamp(-most, most),
                None => wanted,
            };
            let middle = line.at(start);
            let loose = (robot.distance_to(middle) / LOOSE_AT_M).clamp(0.0, 1.0);
            self.start_fade = LOOSE_FADE_M * loose;
            let [right, left] =
                robot.covers(middle, line.left_at(start), [-half_width, half_width]);
            self.cut_off =
                [half_width + right, half_width - left].map(|m| m / WIDTH_M * (1.0 - loose));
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
        let [r, g, b] = look.color.map(|c| c as f32);
        let start = self.start.unwrap_or(0.0);
        let above = if is_newest { 1.0 } else { 0.0 };
        let line = PathUniform {
            color: Color::srgba(r, g, b, opacity as f32).into(),
            start: start as f32,
            start_fade: self.start_fade as f32,
            end: self.end() as f32,
            fade: fade(start, self.end()) as f32,
            cut_off: Vec2::from(self.cut_off.map(|share| share as f32)),
            widen: WIDEN_M as f32,
            drift: self.drift as f32,
            lift: LIFT_M,
            nearer: above * NEWER_IS_NEARER,
        };
        for layer in &self.layers {
            let needed = match layer.pass {
                Pass::Depth => opacity > 0.0 && opacity < 1.0,
                Pass::Surface => opacity > 0.0,
            };
            let visible = needed || warm_up;
            let visibility = if visible {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
            if world.get(layer.entity) != Some(&visibility) {
                world.entity_mut(layer.entity).insert(visibility);
            }
            if !visible {
                continue;
            }
            let order = match layer.pass {
                Pass::Depth => 0.0,
                Pass::Surface => 0.5e3,
            };
            if let Some(mut material) = world
                .resource_mut::<Assets<PathMaterial>>()
                .get_mut(&layer.material)
            {
                *material = PathMaterial {
                    line,
                    sort_bias: PATH_SORT_BIAS + above * 1.0e3 + order,
                    pass: layer.pass,
                };
            }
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
