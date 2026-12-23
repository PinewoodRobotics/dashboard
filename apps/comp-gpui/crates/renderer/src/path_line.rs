//! The planned path: a wide, solid ribbon on the carpet, in its exact color because it is neither
//! lit nor tone mapped. Its mesh stays where it is on the field; only where it starts moves with
//! the robot. A rolling path bends into the next one within a few frames near the robot and
//! settles into it farther out, rebuilt while it does, and fades out early where the newest
//! prediction disagrees with the last; a route fades out before another fades in, so there is
//! never more than one path to see. The inside of a sharp turn is the corner of a wide stroke, and around the tip of a U-turn the ribbon
//! narrows, so no triangle is ever drawn inside out.

use std::f64::consts::PI;

use bevy::asset::{RenderAssetUsages, uuid_handle};
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::mesh::{Indices, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, ColorWrites, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
};
use bevy::shader::{Shader, ShaderRef};
use dash_core::field::frame;

use crate::centerline::{Centerline, Point, Pose};
use crate::look::{CARPET_Y, PATH_SORT_BIAS};

const SHADER: Handle<Shader> = uuid_handle!("6f3c1f0e-2f5b-4b55-9a44-0d2c6f1f7a31");

const WIDTH_M: f64 = 0.7;
/// Enough that it bends over the edges of a bump.
const SPANS_ACROSS: usize = 8;
const LIFT_M: f32 = 0.012;
/// Longer than the loop an edge makes on the inside of any turn.
const LOOP_M: f64 = 2.5;
/// How quickly an edge narrows toward where it would fold, in meters across per meter along.
const NARROWING: f64 = 0.6;
const UNFOLD_PASSES: usize = 6;
const FADE_M: f64 = 1.4;
const FADE_SHARE: f64 = 0.35;
/// The share of its width the ribbon has lost where it has faded out.
const TAPER: f64 = 0.5;
/// Where a path starts away from the robot, because it is not driving it, that end fades as well.
const LOOSE_FADE_M: f64 = 0.7;
const LOOSE_AT_M: f64 = 0.3;
/// A robot beside its path covers only part of the width at the start, so the ribbon starts that
/// narrow and gets its full width in this length.
const WIDEN_M: f64 = 0.6;
const STUB_M: f64 = 0.35;
const STUB_FADE_S: f64 = 0.25;
const APPEAR_S: f64 = 0.125;
/// Near the robot, a rolling path has bent all the way into the next after this, and a little
/// later farther along; always before the next prediction comes 0.1 s later, so what is drawn
/// there is never a mix of older ones.
const BEND_S: f64 = 0.06;
const BEND_S_PER_M: f64 = 0.015;
const MOST_BEND_S: f64 = 0.1;
/// Farther out, a prediction swings from the last by more, and more often only for one update, so
/// there the ribbon settles into each with this time constant instead, which follows their recent
/// average: not at all where it is this near the start, all of it from this far on.
const STEADY_S: f64 = 0.12;
const STEADY_FROM_M: f64 = 1.0;
const STEADY_M: f64 = 3.0;
const SETTLED_S: f64 = 7.0 * STEADY_S;
/// Where the newest prediction leaves this far sideways from where the last one had the robot
/// at about the same time, the ribbon fades out before it until predictions agree again, though
/// never nearer the start than `LEAST_TRUSTED_M`. It pulls in quickly and lets out more slowly.
const DISAGREE_M: f64 = 0.3;
const SAME_TIME_S: f64 = 0.5;
const POINT_EVERY_S: f64 = 0.2;
const LEAST_TRUSTED_M: f64 = 1.5;
const DISTRUST_S: f64 = 0.05;
const TRUST_S: f64 = 0.2;
const LET_OUT_PAST_M: f64 = 0.5;
/// A rolling path that starts this far from the one drawn is one the robot has jumped to.
const JUMP_M: f64 = 1.5;
/// Less than a pixel at the robot.
const REBUILD_M: f64 = 0.003;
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
    taper: f32,
    lift: f32,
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
    state: PathState,
    mesh: Handle<Mesh>,
    layers: [Layer; 2],
}

#[derive(Default)]
struct PathState {
    ribbon: Ribbon,
    /// A path that waits for the one shown to fade out.
    waiting: Option<Incoming>,
    wanted: bool,
    /// The last rolling prediction, and the seconds since it came.
    previous: Vec<Point>,
    since_previous: f64,
}

struct Incoming {
    line: Centerline,
    rolling: bool,
    /// How far along `line` it disagrees with the prediction before.
    disagrees_at: Option<f64>,
}

impl PathLine {
    pub fn new(render_layers: &RenderLayers, world: &mut World) -> Self {
        let placeholder = Centerline::new(&[[0.0, 0.0], [1.0, 0.0]]).expect("two points");
        let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh(&placeholder));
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
                    render_layers.clone(),
                ))
                .id();
            Layer {
                pass,
                entity,
                material,
            }
        });
        Self {
            state: PathState::default(),
            mesh,
            layers,
        }
    }

    pub fn set_points(&mut self, points: &[[f32; 2]], rolling: bool) {
        self.state.set_points(points, rolling);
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
        self.state.step(dt, robot);
        self.show(look, warm_up, world);
    }

    pub fn sight_points(&self) -> Vec<Point> {
        self.state.ribbon.sight_points()
    }

    fn show(&mut self, look: &camera_rig::PathLine, warm_up: bool, world: &mut World) {
        if let Some(mesh) = self.state.ribbon.mesh.take() {
            world
                .resource_mut::<Assets<Mesh>>()
                .insert(&self.mesh, mesh)
                .expect("the path's mesh is never removed");
        }
        let ribbon = &self.state.ribbon;
        let opacity = ribbon.opacity(look);
        let [r, g, b] = look.color.map(|c| c as f32);
        let start = ribbon.start.unwrap_or(0.0);
        let end = ribbon.shown_end();
        let line = PathUniform {
            color: Color::srgba(r, g, b, opacity as f32).into(),
            start: start as f32,
            start_fade: ribbon.start_fade as f32,
            end: end as f32,
            fade: fade(start, end) as f32,
            cut_off: Vec2::from(ribbon.cut_off.map(|share| share as f32)),
            widen: WIDEN_M as f32,
            taper: TAPER as f32,
            lift: LIFT_M,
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
                    sort_bias: PATH_SORT_BIAS + order,
                    pass: layer.pass,
                };
            }
        }
    }
}

impl PathState {
    fn set_points(&mut self, points: &[[f32; 2]], rolling: bool) {
        let line = if rolling {
            Centerline::new_curved(points)
        } else {
            Centerline::new(points)
        };
        let newest: Vec<Point> = points
            .iter()
            .map(|point| point.map(f64::from))
            .filter(|point| point.iter().all(|c| c.is_finite()))
            .collect();
        let disagrees_at = if rolling {
            disagreement(&self.previous, &newest, self.since_previous)
        } else {
            None
        };
        (self.previous, self.since_previous) = (if rolling { newest } else { Vec::new() }, 0.0);
        self.wanted = line.is_some();
        self.waiting = line.map(|line| Incoming {
            line,
            rolling,
            disagrees_at,
        });
    }

    fn step(&mut self, dt: f64, robot: Option<Pose>) {
        self.since_previous += dt;
        if let Some(incoming) = self.waiting.take() {
            self.waiting = self.ribbon.take(incoming);
        }
        self.ribbon.age += dt;
        let leaving = !self.wanted || self.waiting.is_some();
        let step = dt / APPEAR_S;
        self.ribbon.appear(if leaving { -step } else { step });
        if self.ribbon.bend() {
            self.ribbon.follow(robot, dt);
            self.ribbon.trust(dt);
            self.ribbon.rebuild();
        }
    }
}

/// How far along `newest` it first leaves `DISAGREE_M` sideways from where `previous`, which came
/// `apart_s` before, had the robot within `SAME_TIME_S` of the same time.
fn disagreement(previous: &[Point], newest: &[Point], apart_s: f64) -> Option<f64> {
    let last = previous.len().checked_sub(1).filter(|&last| last > 0)?;
    let window = SAME_TIME_S / POINT_EVERY_S;
    let mut along = 0.0;
    let mut before: Option<(Point, f64)> = None;
    for (k, &point) in newest.iter().enumerate() {
        let then = k as f64 + apart_s / POINT_EVERY_S;
        if then > last as f64 {
            return None;
        }
        let from = (then - window).floor().max(0.0) as usize;
        let to = ((then + window).ceil() as usize).min(last);
        let off = (from..to)
            .map(|i| from_piece(point, previous[i], previous[i + 1]))
            .fold(f64::INFINITY, f64::min);
        let step = before.map_or(0.0, |(at, _)| distance(at, point));
        if off > DISAGREE_M {
            let share = before.map_or(0.0, |(_, was)| {
                ((DISAGREE_M - was) / (off - was).max(1e-9)).clamp(0.0, 1.0)
            });
            return Some(along + step * share);
        }
        along += step;
        before = Some((point, off));
    }
    None
}

fn from_piece(point: Point, a: Point, b: Point) -> f64 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let t = (((point[0] - a[0]) * d[0] + (point[1] - a[1]) * d[1])
        / (d[0] * d[0] + d[1] * d[1]).max(1e-12))
    .clamp(0.0, 1.0);
    distance(point, [a[0] + d[0] * t, a[1] + d[1] * t])
}

struct Layer {
    pass: Pass,
    entity: Entity,
    material: Handle<PathMaterial>,
}

#[derive(Default)]
struct Ribbon {
    line: Option<Centerline>,
    rolling: bool,
    /// Where each point of `line` was drawn before it last changed.
    origins: Vec<Point>,
    /// Seconds since `line` changed.
    age: f64,
    drawn: Option<Centerline>,
    /// Whether `drawn` is `line`.
    settled: bool,
    /// The points of `drawn` that the mesh was last built from.
    built: Option<Vec<Point>>,
    mesh: Option<Mesh>,
    travelled: f64,
    start: Option<f64>,
    start_fade: f64,
    /// The shares of the width on the right and on the left that are missing at the start.
    cut_off: [f64; 2],
    presence: f64,
    remaining: f64,
    /// How far along `line` the newest prediction disagrees with the one before.
    disagrees_at: Option<f64>,
    /// How far past the start the ribbon is drawn, while that is short of its end.
    trusted: Option<f64>,
}

impl Ribbon {
    fn end(&self) -> f64 {
        self.line.as_ref().map_or(0.0, Centerline::length)
    }

    fn shown_end(&self) -> f64 {
        let start = self.start.unwrap_or(0.0);
        self.trusted
            .map_or(self.end(), |trusted| (start + trusted).min(self.end()))
    }

    fn opacity(&self, look: &camera_rig::PathLine) -> f64 {
        look.opacity * self.presence * self.remaining
    }

    /// Shows `incoming` in place of the line, or returns it if the line has to fade out first.
    fn take(&mut self, incoming: Incoming) -> Option<Incoming> {
        let Some(drawn) = self.drawn.as_ref().filter(|_| self.presence > 0.0) else {
            self.presence = 0.0;
            self.remaining = 1.0;
            self.set_line(incoming, None);
            return None;
        };
        if !(self.rolling && incoming.rolling) {
            return Some(incoming);
        }
        let (start, travelled) = (self.start, self.travelled);
        let shown = self.shown_end();
        let Some(bend) = drawn.bend_into(&incoming.line, start.unwrap_or(0.0), shown, JUMP_M)
        else {
            return Some(incoming);
        };
        let start = start.map(|start| bend.along_new(start));
        let travelled = bend.along_new(travelled);
        let disagrees_at = incoming.disagrees_at;
        let trusted = self.trusted.or_else(|| {
            let start = start?;
            let wanted = (disagrees_at? - start).max(LEAST_TRUSTED_M);
            Some((bend.along_new(shown) - start).max(wanted))
        });
        self.set_line(incoming, Some(bend.origins));
        if start.is_some() {
            (self.start, self.travelled) = (start, travelled);
        }
        (self.disagrees_at, self.trusted) = (disagrees_at, trusted);
        None
    }

    fn set_line(&mut self, Incoming { line, rolling, .. }: Incoming, origins: Option<Vec<Point>>) {
        self.origins = origins.unwrap_or_else(|| line.points.clone());
        self.line = Some(line);
        self.rolling = rolling;
        self.age = 0.0;
        self.settled = false;
        self.travelled = 0.0;
        self.start = None;
        self.disagrees_at = None;
        self.trusted = None;
    }

    /// Moves `drawn` on from where `line` was drawn before toward where it is going, measured
    /// along as the line is. False without a line.
    fn bend(&mut self) -> bool {
        let Some(line) = &self.line else {
            self.drawn = None;
            return false;
        };
        if self.age >= SETTLED_S {
            if !self.settled {
                self.drawn = Some(line.clone());
                self.settled = true;
            }
            return true;
        }
        let start = self.start.unwrap_or(0.0);
        let steady_left = (-self.age / STEADY_S).exp();
        let points = line
            .points
            .iter()
            .zip(&self.origins)
            .zip(&line.along)
            .map(|((point, origin), &along)| {
                let steady =
                    ((along - start - STEADY_FROM_M) / (STEADY_M - STEADY_FROM_M)).clamp(0.0, 1.0);
                let left = drift(along, self.age) * (1.0 - steady) + steady_left * steady;
                [0, 1].map(|i| point[i] + (origin[i] - point[i]) * left)
            })
            .collect();
        self.drawn = Some(Centerline::measured(points, line.along.clone()));
        true
    }

    fn appear(&mut self, change: f64) {
        self.presence = (self.presence + change).clamp(0.0, 1.0);
    }

    fn follow(&mut self, robot: Option<Pose>, dt: f64) {
        let Some(line) = &self.drawn else {
            return;
        };
        if let Some(robot) = robot {
            self.travelled = match self.start {
                Some(_) => line.follow(self.travelled, robot),
                None => line.find(robot),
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
        let is_stub = self.end() - self.start.unwrap_or(0.0) < STUB_M;
        let change = if is_stub { -dt } else { dt } / STUB_FADE_S;
        self.remaining = (self.remaining + change).clamp(0.0, 1.0);
    }

    fn trust(&mut self, dt: f64) {
        let start = self.start.unwrap_or(0.0);
        let left = self.end() - start;
        let distrusted = self
            .disagrees_at
            .map(|at| (at - start).max(LEAST_TRUSTED_M))
            .filter(|&trusted| trusted < left);
        let (wanted, rate) = match (distrusted, self.trusted) {
            (None, None) => return,
            (Some(wanted), Some(now)) if wanted > now => (wanted, TRUST_S),
            (Some(wanted), _) => (wanted, DISTRUST_S),
            (None, Some(_)) => (left + LET_OUT_PAST_M, TRUST_S),
        };
        let now = self.trusted.unwrap_or(left);
        let next = wanted + (now - wanted) * (-dt / rate).exp();
        self.trusted = (next < left).then_some(next);
    }

    fn rebuild(&mut self) {
        let Some(drawn) = &self.drawn else {
            return;
        };
        let moved = self.built.as_ref().is_none_or(|built| {
            built.len() != drawn.points.len()
                || built
                    .iter()
                    .zip(&drawn.points)
                    .any(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()) > REBUILD_M)
        });
        if moved {
            self.mesh = Some(mesh(drawn));
            self.built = Some(drawn.points.clone());
        }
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
}

/// How much of the way from where a point `along` the line was drawn before it has yet to go.
fn drift(along: f64, age: f64) -> f64 {
    1.0 - (age / (BEND_S + BEND_S_PER_M * along).min(MOST_BEND_S)).min(1.0)
}

fn fade(start: f64, end: f64) -> f64 {
    (FADE_SHARE * (end - start)).clamp(1e-3, FADE_M)
}

fn mesh(line: &Centerline) -> Mesh {
    let drawn = &every_other_point(line);
    let edges = edges(drawn);
    let vertices = drawn.points.len() * (SPANS_ACROSS + 1);
    let mut positions = Vec::with_capacity(vertices);
    let mut uvs = Vec::with_capacity(vertices);
    for (i, &point) in drawn.points.iter().enumerate() {
        for j in 0..=SPANS_ACROSS {
            let across = j as f64 / SPANS_ACROSS as f64;
            let [x, y] = toward(point, edges[i], across);
            let vertex = frame::to_world(x, y);
            positions.push([vertex.x as f32, 0.0, vertex.z as f32]);
            uvs.push([drawn.along[i] as f32, across as f32]);
        }
    }
    let row = SPANS_ACROSS as u32 + 1;
    let rows = drawn.points.len() as u32;
    let mut indices = Vec::with_capacity((rows as usize - 1) * SPANS_ACROSS * 6);
    for a in (0..rows - 1).flat_map(|i| i * row..i * row + SPANS_ACROSS as u32) {
        indices.extend_from_slice(&[a, a + 1, a + row + 1, a, a + row + 1, a + row]);
    }
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_indices(Indices::U32(indices))
}

/// Rows 4 cm apart still bend smoothly through the tightest turn and over a bump, at half the cost
/// of one for every point of the line.
fn every_other_point(line: &Centerline) -> Centerline {
    let last = line.points.len() - 1;
    let kept = (0..last).step_by(2).chain([last]);
    Centerline::measured(
        kept.clone().map(|i| line.points[i]).collect(),
        kept.map(|i| line.along[i]).collect(),
    )
}

/// The point `across` the ribbon, from 0 at its right edge through `middle` to 1 at its left.
fn toward(middle: Point, [right, left]: [Point; 2], across: f64) -> Point {
    let share = 2.0 * across - 1.0;
    let (edge, share) = if share < 0.0 {
        (right, -share)
    } else {
        (left, share)
    };
    [0, 1].map(|axis| middle[axis] + (edge[axis] - middle[axis]) * share)
}

/// The right and the left edge of the ribbon at each point. On the inside of a turn tighter than
/// half the ribbon is wide, an edge at full width runs a loop backwards; the loop is cut where it
/// crosses itself, which leaves the sharp inner corner of a wide stroke. Where an edge still turns
/// triangles inside out, as around the tip of a U-turn, it comes in toward the middle until none
/// is, narrowing into that and out again gradually.
fn edges(line: &Centerline) -> Vec<[Point; 2]> {
    let points = &line.points;
    let last = points.len() - 1;
    let mut edges: Vec<[Point; 2]> = points
        .iter()
        .zip(&line.left)
        .map(|(&point, &left)| {
            [-1.0, 1.0]
                .map(|side| [0, 1].map(|axis| point[axis] + left[axis] * side * WIDTH_M / 2.0))
        })
        .collect();
    let gaps: Vec<f64> = points
        .windows(2)
        .map(|pair| distance(pair[0], pair[1]))
        .collect();
    for side in 0..2 {
        cut_loops(&mut edges, side, &line.along);
        let full: Vec<f64> = (0..=last)
            .map(|i| distance(edges[i][side], points[i]))
            .collect();
        let mut most = vec![f64::INFINITY; last + 1];
        let mut aside = full.clone();
        let mut folded: Vec<bool> = (0..last)
            .map(|i| folds(points, &edges, &full, &aside, i, side))
            .collect();
        for pass in 0..=UNFOLD_PASSES {
            if !folded.contains(&true) {
                break;
            }
            let keep = if pass < UNFOLD_PASSES { 0.5 } else { 0.0 };
            for i in (0..last).filter(|&i| folded[i]) {
                most[i] = aside[i] * keep;
                most[i + 1] = aside[i + 1] * keep;
            }
            for i in 1..=last {
                most[i] = most[i].min(most[i - 1] + NARROWING * gaps[i - 1]);
            }
            for i in (0..last).rev() {
                most[i] = most[i].min(most[i + 1] + NARROWING * gaps[i]);
            }
            let mut changed = vec![false; last + 1];
            for i in 0..=last {
                let narrowed = full[i].min(most[i]);
                changed[i] = narrowed != aside[i];
                aside[i] = narrowed;
            }
            for i in (0..last).filter(|&i| changed[i] || changed[i + 1]) {
                folded[i] = folds(points, &edges, &full, &aside, i, side);
            }
        }
        for i in 0..=last {
            let share = aside[i] / full[i].max(1e-12);
            edges[i][side] = [0, 1]
                .map(|axis| points[i][axis] + (edges[i][side][axis] - points[i][axis]) * share);
        }
    }
    edges
}

/// Whether a triangle on one side of the piece from point `i` to the next is drawn inside out,
/// with that side's edge `aside` of the way out of the `full` way to `edges`.
fn folds(
    points: &[Point],
    edges: &[[Point; 2]],
    full: &[f64],
    aside: &[f64],
    i: usize,
    side: usize,
) -> bool {
    const HALF: f64 = (SPANS_ACROSS / 2) as f64;
    // Across a row, from the middle to the edge or back, its vertices are the first and on by the
    // second at a time.
    let row = |i: usize| -> [Point; 2] {
        let out = aside[i] / full[i].max(1e-12) / HALF;
        let step = [0, 1].map(|axis| (edges[i][side][axis] - points[i][axis]) * out);
        match side {
            0 => [
                [0, 1].map(|axis| points[i][axis] + step[axis] * HALF),
                step.map(|c| -c),
            ],
            _ => [points[i], step],
        }
    };
    let cross = |a: Point, b: Point| a[0] * b[1] - a[1] * b[0];
    let ([here, u], [next, v]) = (row(i), row(i + 1));
    let apart = [next[0] - here[0], next[1] - here[1]];
    let (turn_u, turn_v, turn_uv) = (cross(u, apart), cross(v, apart), cross(u, v));
    // The two triangles of the k-th quad across turn by these, which change linearly with k, so
    // the first and the last quad tell for all.
    [0.0, HALF - 1.0]
        .into_iter()
        .any(|k| turn_u + (k + 1.0) * turn_uv > 1e-12 || turn_v + k * turn_uv > 1e-12)
}

/// Cuts each loop that one edge makes within `LOOP_M` along the path down to the point where it
/// crosses itself.
fn cut_loops(edges: &mut [[Point; 2]], side: usize, along: &[f64]) {
    const BLOCK: usize = 16;
    let last = edges.len() - 1;
    let turned = turning(edges, side);
    // Around the pieces from each multiple of `BLOCK` on. A cut moves points only to where the
    // edge crosses itself, behind where it looks next.
    let around: Vec<[Point; 2]> = (0..last)
        .step_by(BLOCK)
        .map(|from| {
            bounds(
                edges[from..=(from + BLOCK).min(last)]
                    .iter()
                    .map(|e| e[side]),
            )
        })
        .collect();
    let mut a = 0;
    while a + 2 < last {
        let reach = along
            .partition_point(|&at| at <= along[a] + LOOP_M)
            .min(last)
            - 1;
        // A loop turns by more than half a turn, so a piece that the edge has not turned that far
        // by cannot close one.
        let first = turned.partition_point(|&t| t <= turned[a] + PI).max(a + 2);
        let piece = |i: usize| (edges[i][side], edges[i + 1][side]);
        let near = bounds([edges[a][side], edges[a + 1][side]].into_iter());
        let mut found = None;
        let mut b = reach;
        while b >= first && found.is_none() {
            let from = (b / BLOCK * BLOCK).max(first);
            if overlap(around[b / BLOCK], near) {
                found = (from..=b)
                    .rev()
                    .find_map(|c| crossing(piece(a), piece(c)).map(|point| (c, point)));
            }
            b = from - 1;
        }
        match found {
            Some((b, point)) => {
                for edge in &mut edges[a + 1..=b] {
                    edge[side] = point;
                }
                a = b;
            }
            None => a += 1,
        }
    }
}

/// At least how far one edge has turned, in radians either way, by each point.
fn turning(edges: &[[Point; 2]], side: usize) -> Vec<f64> {
    let mut total = 0.0;
    let mut turned = Vec::with_capacity(edges.len());
    turned.push(0.0);
    for three in edges.windows(3) {
        let [a, b, c] = [0, 1, 2].map(|k| three[k][side]);
        let (u, v) = ([b[0] - a[0], b[1] - a[1]], [c[0] - b[0], c[1] - b[1]]);
        let (cross, dot) = (u[0] * v[1] - u[1] * v[0], u[0] * v[0] + u[1] * v[1]);
        // The tangent of an angle is more than the angle.
        total += if dot > 0.0 {
            (cross.abs() / dot).min(PI)
        } else {
            PI
        };
        turned.push(total);
    }
    turned.push(total);
    turned
}

fn bounds(points: impl Iterator<Item = Point>) -> [Point; 2] {
    points.fold(
        [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]],
        |[low, high], p| {
            [
                [low[0].min(p[0]), low[1].min(p[1])],
                [high[0].max(p[0]), high[1].max(p[1])],
            ]
        },
    )
}

fn overlap([low, high]: [Point; 2], [other_low, other_high]: [Point; 2]) -> bool {
    (0..2).all(|axis| low[axis] <= other_high[axis] && other_low[axis] <= high[axis])
}

fn distance(a: Point, b: Point) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

fn crossing((a, b): (Point, Point), (c, d): (Point, Point)) -> Option<Point> {
    let (ab, cd, ac) = (
        [b[0] - a[0], b[1] - a[1]],
        [d[0] - c[0], d[1] - c[1]],
        [c[0] - a[0], c[1] - a[1]],
    );
    let denominator = ab[0] * cd[1] - ab[1] * cd[0];
    if denominator.abs() < 1e-18 {
        return None;
    }
    let t = (ac[0] * cd[1] - ac[1] * cd[0]) / denominator;
    let u = (ac[0] * ab[1] - ac[1] * ab[0]) / denominator;
    ((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u))
        .then(|| [a[0] + ab[0] * t, a[1] + ab[1] * t])
}

#[cfg(all(test, unix))]
mod replay;

#[cfg(test)]
mod tests {
    use super::*;

    /// Twice the area of the triangle, positive if it runs counterclockwise.
    fn turn(a: Point, b: Point, c: Point) -> f64 {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    }

    const DT: f64 = 1.0 / 120.0;

    fn robot(x: f64, y: f64) -> Option<Pose> {
        Some(Pose { x, y, heading: 0.0 })
    }

    fn drawn(state: &PathState) -> (f64, Point, Point) {
        let line = state.ribbon.drawn.clone().unwrap();
        let start = line.at(state.ribbon.start.unwrap_or(0.0));
        let end = line.points[line.points.len() - 1];
        (state.ribbon.presence * state.ribbon.remaining, start, end)
    }

    fn run(state: &mut PathState, seconds: f64, robot: Option<Pose>) {
        for _ in 0..(seconds / DT).round() as usize {
            state.step(DT, robot);
        }
    }

    #[test]
    fn a_rolling_path_bends_into_the_next_without_fading() {
        let mut state = PathState::default();
        state.set_points(&[[1.0, 0.0], [4.0, 0.0]], true);
        run(&mut state, 0.3, robot(1.0, 0.0));
        assert_eq!(drawn(&state).0, 1.0);
        state.set_points(&[[1.0, 0.0], [3.0, 2.0]], true);
        let mut ends = Vec::new();
        for _ in 0..30 {
            state.step(DT, robot(1.0, 0.0));
            let (shown, _, end) = drawn(&state);
            assert_eq!(shown, 1.0);
            ends.push(end);
        }
        for pair in ends.windows(2) {
            let moved = (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]);
            assert!(moved < 0.6, "the end jumped {moved} m");
        }
        run(&mut state, 7.0 * MOST_BEND_S, robot(1.0, 0.0));
        ends.push(drawn(&state).2);
        let [x, y] = ends[ends.len() - 1];
        assert!((x - 3.0).hypot(y - 2.0) < 0.02, "{x} {y}");
        assert!((ends[0][0] - 4.0).hypot(ends[0][1]) < 0.5, "{:?}", ends[0]);
    }

    #[test]
    fn a_route_fades_out_before_the_next_fades_in() {
        let mut state = PathState::default();
        state.set_points(&[[1.0, 0.0], [6.0, 0.0]], false);
        run(&mut state, 0.3, robot(1.0, 0.0));
        state.set_points(&[[1.0, 0.0], [1.0, 5.0]], false);
        let mut faded_out = false;
        for _ in 0..60 {
            state.step(DT, robot(1.0, 0.0));
            let (shown, _, end) = drawn(&state);
            let is_new = end[1] > 4.0;
            assert!(!is_new || faded_out, "{shown} {end:?}");
            assert!(is_new || end[0] > 5.9, "{end:?}");
            faded_out |= shown == 0.0;
        }
        assert!(faded_out && drawn(&state).0 == 1.0);
    }

    #[test]
    fn a_path_that_ends_fades_out_and_one_that_comes_back_takes_its_place() {
        let mut state = PathState::default();
        state.set_points(&[[1.0, 0.0], [4.0, 0.0]], true);
        run(&mut state, 0.3, robot(1.0, 0.0));
        state.set_points(&[], true);
        run(&mut state, 0.06, robot(1.0, 0.0));
        let (shown, ..) = drawn(&state);
        assert!(shown > 0.0 && shown < 1.0);
        state.set_points(&[[1.0, 0.0], [1.0, 3.0]], true);
        run(&mut state, 0.3 + 7.0 * MOST_BEND_S, robot(1.0, 0.0));
        let (shown, _, end) = drawn(&state);
        assert_eq!(shown, 1.0);
        assert!((end[0] - 1.0).hypot(end[1] - 3.0) < 0.02, "{end:?}");
        state.set_points(&[], true);
        run(&mut state, APPEAR_S + DT, robot(1.0, 0.0));
        assert_eq!(drawn(&state).0, 0.0);
    }

    #[test]
    fn a_rolling_path_that_starts_elsewhere_or_after_a_route_fades_through() {
        for (first_rolling, second) in [
            (true, [[5.0, 3.0], [8.0, 3.0]]),
            (false, [[1.0, 0.0], [1.0, 3.0]]),
        ] {
            let mut state = PathState::default();
            state.set_points(&[[1.0, 0.0], [4.0, 0.0]], first_rolling);
            run(&mut state, 0.3, robot(1.0, 0.0));
            state.set_points(&second, true);
            state.step(DT, robot(1.0, 0.0));
            assert!(state.waiting.is_some());
            run(&mut state, 2.0 * APPEAR_S + 2.0 * DT, robot(1.0, 0.0));
            let (shown, _, end) = drawn(&state);
            assert_eq!(shown, 1.0);
            assert!((end[0] - second[1][0] as f64).abs() < 0.02, "{end:?}");
        }
    }

    #[test]
    fn the_start_stays_under_the_robot_while_it_bends() {
        let mut state = PathState::default();
        state.set_points(&[[2.0, 0.0], [5.0, 0.0]], true);
        run(&mut state, 0.3, robot(2.0, 0.0));
        state.set_points(&[[2.0, 0.0], [4.0, 2.5]], true);
        for _ in 0..30 {
            state.step(DT, robot(2.0, 0.0));
            let start = drawn(&state).1;
            let under = robot(2.0, 0.0).unwrap().distance_to(start);
            assert!(under < -0.05, "{start:?} {under}");
        }
    }

    fn zig_zag() -> Vec<[f32; 2]> {
        (0..12)
            .map(|i| [1.0 + i as f32 * 0.4, if i % 2 == 0 { 2.0 } else { 2.35 }])
            .collect()
    }

    fn reversal() -> Vec<[f32; 2]> {
        [0.0, 0.5, 1.0, 1.5, 1.6, 1.5, 1.0, 0.5, 0.0, -0.5]
            .iter()
            .enumerate()
            .map(|(i, &x)| [3.0 + x, 2.0 + if i > 4 { 0.05 } else { 0.0 }])
            .collect()
    }

    fn jitter() -> Vec<[f32; 2]> {
        let mut seed = 7u32;
        let mut next = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5
        };
        (0..16)
            .scan([4.0f32, 3.0], |at, _| {
                *at = [at[0] + next() * 0.9, at[1] + next() * 0.9];
                Some(*at)
            })
            .collect()
    }

    fn spin_in_place() -> Vec<[f32; 2]> {
        (0..16)
            .map(|i| {
                let angle = i as f32;
                [5.0 + 0.04 * angle.cos(), 4.0 + 0.04 * angle.sin()]
            })
            .collect()
    }

    /// Every triangle of the mesh turns the same way, and no edge is farther out from the middle
    /// than half the width.
    fn assert_unfolded(mesh: &Mesh, what: &str) {
        use bevy::mesh::VertexAttributeValues;
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("positions");
        };
        let Some(Indices::U32(indices)) = mesh.indices() else {
            panic!("indices");
        };
        let at = |i: u32| {
            let [x, _, z] = positions[i as usize];
            [f64::from(x), f64::from(z)]
        };
        let (mut one_way, mut other_way) = (0, 0);
        for triangle in indices.chunks(3) {
            let area = turn(at(triangle[0]), at(triangle[1]), at(triangle[2]));
            one_way += usize::from(area > 1e-7);
            other_way += usize::from(area < -1e-7);
        }
        assert!(
            one_way == 0 || other_way == 0,
            "{what}: {one_way} against {other_way}"
        );
        let rows: Vec<&[[f32; 3]]> = positions.chunks(SPANS_ACROSS + 1).collect();
        for vertices in &rows {
            for edge in [vertices[0], vertices[SPANS_ACROSS]] {
                let aside = rows
                    .iter()
                    .map(|row| row[SPANS_ACROSS / 2])
                    .map(|middle| {
                        f64::from(edge[0] - middle[0]).hypot(f64::from(edge[2] - middle[2]))
                    })
                    .fold(f64::INFINITY, f64::min);
                assert!(aside <= WIDTH_M / 2.0 + 1e-3, "{what}: {aside}");
            }
        }
    }

    fn widths(mesh: &Mesh) -> Vec<f64> {
        use bevy::mesh::VertexAttributeValues;
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("positions");
        };
        positions
            .chunks(SPANS_ACROSS + 1)
            .map(|row| {
                let (a, b) = (row[0], row[SPANS_ACROSS]);
                f64::from(a[0] - b[0]).hypot(f64::from(a[2] - b[2]))
            })
            .collect()
    }

    #[test]
    fn messy_paths_never_turn_a_triangle_inside_out_or_grow_wider() {
        for (what, points) in [
            ("zig-zag", zig_zag()),
            ("reversal", reversal()),
            ("jitter", jitter()),
            ("spin", spin_in_place()),
        ] {
            if let Some(line) = Centerline::new_curved(&points) {
                assert_unfolded(&mesh(&line), what);
            }
        }
        let widths = widths(&mesh(&Centerline::new_curved(&zig_zag()).unwrap()));
        let mean = widths.iter().sum::<f64>() / widths.len() as f64;
        assert!(mean > 0.85 * WIDTH_M, "{mean}");
    }

    #[test]
    fn nor_while_it_bends_from_one_messy_path_into_the_next() {
        let paths = [zig_zag(), reversal(), jitter(), spin_in_place()];
        let mut state = PathState::default();
        for update in 0..40 {
            let points = &paths[update % paths.len()];
            state.set_points(points, true);
            for _ in 0..6 {
                state.step(
                    1.0 / 60.0,
                    robot(f64::from(points[0][0]), f64::from(points[0][1])),
                );
                if let Some(mesh) = state.ribbon.mesh.take() {
                    assert_unfolded(&mesh, &format!("update {update}"));
                }
            }
        }
    }

    #[test]
    fn a_far_end_that_swings_with_every_replan_follows_them_steadily() {
        let mut state = PathState::default();
        let ends = [[4.0, 0.75], [4.0, -0.75]];
        let mut before: Option<Point> = None;
        for update in 0..30 {
            let wanted = ends[update % 2];
            state.set_points(&[[1.0, 0.0], [2.0, 0.0], wanted], true);
            for _ in 0..6 {
                state.step(1.0 / 60.0, robot(1.0, 0.0));
                let (_, _, end) = drawn(&state);
                if let Some(before) = before.filter(|_| update > 0) {
                    let moved = (end[0] - before[0]).hypot(end[1] - before[1]);
                    assert!(moved < 0.25, "the end moved {moved} m in a frame");
                }
                before = Some(end);
            }
            if update > 5 {
                assert!(before.unwrap()[1].abs() < 0.4, "{update}: {before:?}");
            }
            let ribbon = &state.ribbon;
            let (drawn, line) = (
                ribbon.drawn.as_ref().unwrap(),
                ribbon.line.as_ref().unwrap(),
            );
            let near = ribbon.start.unwrap() + STEADY_FROM_M;
            let off = distance(drawn.at(near), line.at(near));
            assert!(
                off < 1e-3,
                "{update}: {off} m off the newest near the robot"
            );
        }
    }

    #[test]
    fn a_reversal_swings_straight_over_to_the_new_path() {
        let mut state = PathState::default();
        state.set_points(&[[3.0, 2.0], [4.0, 2.0], [5.0, 2.0], [6.0, 2.0]], true);
        run(&mut state, 0.3, robot(3.0, 2.0));
        state.set_points(&[[3.0, 2.0], [2.6, 2.0], [2.0, 2.05], [1.0, 2.1]], true);
        for _ in 0..6 {
            state.step(1.0 / 60.0, robot(3.0, 2.0));
            assert_eq!(drawn(&state).0, 1.0);
        }
        let ribbon = &state.ribbon;
        let start = ribbon.start.unwrap();
        let near = ribbon.drawn.as_ref().unwrap().at(start + STEADY_FROM_M);
        assert!(near[0] < 3.0 - STEADY_FROM_M + 0.6, "{near:?}");
        run(&mut state, SETTLED_S, robot(3.0, 2.0));
        let (_, start, end) = drawn(&state);
        assert!((end[0] - 1.0).hypot(end[1] - 2.1) < 1e-3, "{end:?}");
        assert!(start[0] < 3.0, "{start:?}");
    }

    fn ahead(x: f64, aside: f32) -> Vec<[f32; 2]> {
        (0..16)
            .map(|k| {
                [
                    (x + 0.2 * k as f64) as f32,
                    if k >= 8 { aside } else { 0.0 },
                ]
            })
            .collect()
    }

    #[test]
    fn a_prediction_that_disagrees_fades_out_past_there_until_they_agree_again() {
        let mut state = PathState::default();
        let mut x = 1.0;
        let mut update = |state: &mut PathState, aside: f32| -> Vec<f64> {
            state.set_points(&ahead(x, aside), true);
            (0..6)
                .map(|_| {
                    x += 1.0 / 60.0;
                    state.step(1.0 / 60.0, robot(x, 0.0));
                    let ribbon = &state.ribbon;
                    assert!(x < 1.2 || ribbon.presence * ribbon.remaining == 1.0);
                    ribbon.shown_end() - ribbon.start.unwrap()
                })
                .collect()
        };
        for _ in 0..5 {
            update(&mut state, 0.0);
        }
        let whole = state.ribbon.end() - state.ribbon.start.unwrap();
        assert!(state.ribbon.trusted.is_none());
        let mut shown = update(&mut state, 1.0);
        shown.extend(update(&mut state, 0.0));
        let released = update(&mut state, 0.0);
        shown.extend(&released);
        for _ in 0..4 {
            shown.extend(update(&mut state, 0.0));
        }
        assert!(state.ribbon.trusted.is_none(), "{shown:?}");
        let least = shown.iter().copied().fold(f64::INFINITY, f64::min);
        assert!(least >= LEAST_TRUSTED_M - 1e-9 && least < 1.6, "{shown:?}");
        assert!(released[0] < whole - 0.5, "{released:?}");
        for pair in shown.windows(2) {
            assert!((pair[1] - pair[0]).abs() < 0.45, "{shown:?}");
        }
    }

    #[test]
    fn a_path_that_starts_beside_the_one_drawn_bends_into_it() {
        let mut state = PathState::default();
        state.set_points(&[[1.0, 1.0], [2.0, 1.0], [3.0, 1.0], [4.0, 1.0]], true);
        run(&mut state, 0.3, robot(1.0, 1.0));
        state.set_points(&[[1.6, 1.9], [2.6, 1.9], [3.6, 1.9], [4.6, 1.9]], true);
        for _ in 0..6 {
            state.step(1.0 / 60.0, robot(1.6, 1.9));
            assert_eq!(drawn(&state).0, 1.0);
        }
        assert!(state.waiting.is_none());
    }

    #[test]
    fn a_path_that_grows_out_of_a_standing_robot_starts_under_it() {
        let mut state = PathState::default();
        state.set_points(&[[2.0, 2.0], [2.2, 2.0]], true);
        run(&mut state, 0.5, robot(2.0, 2.0));
        state.set_points(&[[2.0, 2.0], [2.5, 2.0], [3.2, 2.1], [4.0, 2.4]], true);
        for _ in 0..12 {
            state.step(1.0 / 60.0, robot(2.0, 2.0));
            let start = drawn(&state).1;
            assert!(
                robot(2.0, 2.0).unwrap().distance_to(start) < 0.0,
                "{start:?}"
            );
        }
    }

    #[test]
    fn a_path_that_only_jitters_is_built_once() {
        let mut state = PathState::default();
        let mut builds = 0;
        for frame in 0..60 {
            if frame % 6 == 0 {
                let jitter = if frame % 12 == 0 { 0.0 } else { 0.001 };
                state.set_points(&[[2.0, 2.0], [3.0, 2.0 + jitter], [4.0, 2.5]], true);
            }
            state.step(1.0 / 60.0, robot(2.0, 2.0));
            builds += usize::from(state.ribbon.mesh.take().is_some());
        }
        assert_eq!(builds, 1);
    }
}
