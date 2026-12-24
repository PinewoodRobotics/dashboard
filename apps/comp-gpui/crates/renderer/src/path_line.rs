//! The planned path: a wide, solid ribbon on the carpet, in its exact color because it is neither
//! lit nor tone mapped. Its mesh stays where it is on the field; only where it starts moves with
//! the robot. A rolling path bends into the next one within a few frames near the robot and
//! settles into it farther out, rebuilt while it does. Where that would sweep it over ground that
//! neither path crosses, the next one covers it within a few frames instead, and only then does it
//! go. A route fades out before another fades in. It is a stroke with round joins, at its full width
//! through sharp corners and where a path turns back, and no triangle is ever drawn inside out.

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
const LEAST_STEP_M: f64 = 0.01;
/// How far, in radians, one row may turn from the last before more go in between.
const MOST_TURN: f64 = 0.35;
/// A sharp turn is a point, but its rows count as this far along, so that the shader still finds how
/// quickly that changes across a pixel.
const JOIN_M: f64 = 0.005;
/// Keeps rounding to `f32` from turning a triangle inside out where its piece ends in a point.
const JUST_SHORT: f64 = 0.999;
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
/// How long a rolling path takes to cover one it does not bend into, and that one then to go. Both
/// are over before the next prediction.
const REPLACE_S: f64 = 0.04;
/// Less than a step of an 8-bit color.
const INVISIBLE: f64 = 0.002;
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
/// A rolling path that starts this far from the one drawn is one the robot has jumped to.
const JUMP_M: f64 = 1.5;
/// Puts a path that is being replaced behind all of the one over it, in meters along a path, as
/// the shader orders the parts of one.
const BEHIND_M: f64 = 40.0;
/// Less than a pixel at the robot.
const REBUILD_M: f64 = 0.003;
/// Faster than any robot, yet slow enough to see when the robot cuts a corner.
const RETRACT_M_PER_S: f64 = 10.0;
const SIGHT_POINT_EVERY_M: f64 = 0.25;

#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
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
    behind: f32,
}

#[derive(Asset, AsBindGroup, TypePath, Clone, Debug, Default)]
#[bind_group_data(Pass)]
pub struct PathMaterial {
    #[uniform(0)]
    line: PathUniform,
    sort_bias: f32,
    pass: Pass,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Pass {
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
    sheets: [Sheet; 2],
}

#[derive(Default)]
struct PathState {
    ribbon: Ribbon,
    /// What `ribbon` replaces, until it is gone.
    replaced: Ribbon,
    /// Which sheet shows `ribbon`; the other one shows `replaced`.
    sheet: usize,
    /// A path that waits for the one shown to fade out, or for the one replaced to be gone.
    waiting: Option<Incoming>,
    wanted: bool,
}

struct Incoming {
    line: Centerline,
    rolling: bool,
}

impl PathLine {
    pub fn new(render_layers: &RenderLayers, world: &mut World) -> Self {
        let placeholder = Centerline::new(&[[0.0, 0.0], [1.0, 0.0]]).expect("two points");
        let sheets = [(); 2].map(|()| {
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
            Sheet { mesh, layers }
        });
        Self {
            state: PathState::default(),
            sheets,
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
        let PathState {
            ribbon,
            replaced,
            sheet,
            ..
        } = &mut self.state;
        self.sheets[1 - *sheet].show(replaced, true, look, warm_up, world);
        self.sheets[*sheet].show(ribbon, false, look, warm_up, world);
    }

    pub fn is_shown(&self) -> bool {
        self.state.ribbon.is_shown() || self.state.replaced.is_shown()
    }

    pub fn sight_points(&self) -> Vec<Point> {
        self.state.ribbon.sight_points()
    }
}

struct Sheet {
    mesh: Handle<Mesh>,
    layers: [Layer; 2],
}

struct Layer {
    pass: Pass,
    entity: Entity,
    material: Handle<PathMaterial>,
}

impl Sheet {
    fn show(
        &self,
        ribbon: &mut Ribbon,
        is_behind: bool,
        look: &camera_rig::PathLine,
        warm_up: bool,
        world: &mut World,
    ) {
        if let Some(mesh) = ribbon.mesh.take() {
            world
                .resource_mut::<Assets<Mesh>>()
                .insert(&self.mesh, mesh)
                .expect("the path's mesh is never removed");
        }
        let opacity = ribbon.opacity(look);
        let [r, g, b] = look.color.map(|c| c as f32);
        let start = ribbon.start.unwrap_or(0.0);
        let end = ribbon.end();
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
            behind: if is_behind { BEHIND_M as f32 } else { 0.0 },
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
            let order = match (is_behind, layer.pass) {
                (true, Pass::Depth) => -1.0e3,
                (true, Pass::Surface) => -0.5e3,
                (false, Pass::Depth) => 0.0,
                (false, Pass::Surface) => 0.5e3,
            };
            let mut materials = world.resource_mut::<Assets<PathMaterial>>();
            let before = materials.get(&layer.material).map(|material| material.line);
            if before == Some(line) {
                continue;
            }
            if let Some(mut material) = materials.get_mut(&layer.material) {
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
        self.wanted = line.is_some();
        self.waiting = line.map(|line| Incoming { line, rolling });
    }

    fn step(&mut self, dt: f64, robot: Option<Pose>) {
        if let Some(incoming) = self.waiting.take() {
            self.waiting = self.take(incoming);
        }
        self.ribbon.age += dt;
        let is_leaving = !self.wanted
            || (self.waiting.as_ref()).is_some_and(|next| !self.ribbon.can_be_replaced(next));
        self.ribbon.appear(if is_leaving {
            -dt / APPEAR_S
        } else {
            dt / self.ribbon.appear_s
        });
        if self.ribbon.bend() {
            self.ribbon.follow(robot, dt);
            self.ribbon.rebuild();
        }
        if self.replaced.presence > 0.0 {
            // Only once it is covered, so that the ground both cross never shows through.
            if is_leaving || self.ribbon.presence >= 1.0 {
                self.replaced.appear(-dt / REPLACE_S);
            }
        }
    }

    /// Shows `incoming`, or returns it if it has to wait.
    fn take(&mut self, incoming: Incoming) -> Option<Incoming> {
        let incoming = self.ribbon.take(incoming)?;
        if !self.ribbon.can_be_replaced(&incoming) || self.replaced.presence > 0.0 {
            return Some(incoming);
        }
        let remaining = self.ribbon.remaining;
        self.replaced = std::mem::take(&mut self.ribbon);
        self.sheet = 1 - self.sheet;
        self.ribbon.set_line(incoming, None);
        self.ribbon.appear_s = REPLACE_S;
        self.ribbon.remaining = remaining;
        None
    }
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
    /// Seconds in which it fades in.
    appear_s: f64,
    remaining: f64,
}

impl Ribbon {
    fn end(&self) -> f64 {
        self.line.as_ref().map_or(0.0, Centerline::length)
    }

    fn opacity(&self, look: &camera_rig::PathLine) -> f64 {
        look.opacity * self.share()
    }

    fn share(&self) -> f64 {
        self.presence * self.remaining
    }

    fn is_shown(&self) -> bool {
        self.share() > INVISIBLE
    }

    fn can_be_replaced(&self, next: &Incoming) -> bool {
        self.rolling && next.rolling
    }

    /// Shows `incoming` in place of the line, or returns it if the line cannot bend into it.
    fn take(&mut self, incoming: Incoming) -> Option<Incoming> {
        let Some(drawn) = self.drawn.as_ref().filter(|_| self.presence > 0.0) else {
            self.presence = 0.0;
            self.appear_s = APPEAR_S;
            self.remaining = 1.0;
            self.set_line(incoming, None);
            return None;
        };
        if !self.can_be_replaced(&incoming) {
            return Some(incoming);
        }
        let (start, travelled) = (self.start, self.travelled);
        let Some(bend) = drawn.bend_into(&incoming.line, start.unwrap_or(0.0), self.end(), JUMP_M)
        else {
            return Some(incoming);
        };
        let start = start.map(|start| bend.along_new(start));
        let travelled = bend.along_new(travelled);
        self.set_line(incoming, Some(bend.origins));
        if start.is_some() {
            (self.start, self.travelled) = (start, travelled);
        }
        None
    }

    fn set_line(&mut self, Incoming { line, rolling }: Incoming, origins: Option<Vec<Point>>) {
        self.origins = origins.unwrap_or_else(|| line.points.clone());
        self.line = Some(line);
        self.rolling = rolling;
        self.age = 0.0;
        self.settled = false;
        self.travelled = 0.0;
        self.start = None;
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
    let rows = rows(line);
    let vertices = rows.len() * (SPANS_ACROSS + 1);
    let mut positions = Vec::with_capacity(vertices);
    let mut uvs = Vec::with_capacity(vertices);
    for row in &rows {
        for j in 0..=SPANS_ACROSS {
            let aside = 2.0 * j as f64 / SPANS_ACROSS as f64 - 1.0;
            let aside = aside * row.reach[usize::from(aside > 0.0)];
            let [x, y] =
                [0, 1].map(|axis| row.middle[axis] + row.left[axis] * aside * WIDTH_M / 2.0);
            let vertex = frame::to_world(x, y);
            positions.push([vertex.x as f32, 0.0, vertex.z as f32]);
            uvs.push([row.along as f32, (0.5 + 0.5 * aside) as f32]);
        }
    }
    let row = SPANS_ACROSS as u32 + 1;
    let mut indices = Vec::with_capacity(rows.len() * SPANS_ACROSS * 6);
    for (i, _) in rows.iter().enumerate().filter(|(_, row)| row.joined) {
        let from = i as u32 * row;
        for a in from..from + SPANS_ACROSS as u32 {
            indices.extend_from_slice(&[a, a + 1, a + row + 1, a, a + row + 1, a + row]);
        }
    }
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_indices(Indices::U32(indices))
}

struct Row {
    middle: Point,
    along: f64,
    left: Point,
    /// The shares of half the width it goes out to the right and to the left.
    reach: [f64; 2],
    /// Whether the ribbon goes on from here to the next row.
    joined: bool,
}

/// The ribbon as a stroke with round joins: at its full width along every piece of the line, and
/// swung around the point where it turns sharply or back. On the inside of a turn tighter than half
/// the width, where that would turn triangles inside out, a piece reaches out only as far as it can;
/// what is missing there lies under the pieces before and after the turn, which overlap.
fn rows(line: &Centerline) -> Vec<Row> {
    let kept = spread_out(line);
    let point = |k: usize| line.points[kept[k]];
    let last = kept.len() - 1;
    let lefts: Vec<Point> = (0..last)
        .map(|k| {
            let (a, b) = (point(k), point(k + 1));
            let length = distance(a, b).max(1e-12);
            [-(b[1] - a[1]) / length, (b[0] - a[0]) / length]
        })
        .collect();
    let mut across: Vec<(Point, f64, Point)> = Vec::with_capacity(kept.len());
    for k in 0..=last {
        let (before, after) = (lefts[k.saturating_sub(1)], lefts[k.min(last - 1)]);
        let turn = cross(before, after).atan2(before[0] * after[0] + before[1] * after[1]);
        let steps = (turn.abs() / MOST_TURN).ceil() as usize;
        let along = line.along[kept[k]];
        if steps < 2 {
            across.push((point(k), along, turned(before, turn / 2.0)));
            continue;
        }
        for step in 0..=steps {
            let share = step as f64 / steps as f64;
            across.push((
                point(k),
                along + JOIN_M * share,
                turned(before, turn * share),
            ));
        }
    }
    let reaches: Vec<[f64; 2]> = across
        .windows(2)
        .map(|pair| {
            let ((a, _, u), (b, _, v)) = (pair[0], pair[1]);
            most_reach([b[0] - a[0], b[1] - a[1]], u, v)
        })
        .collect();
    let mut rows = Vec::with_capacity(across.len());
    for (i, &(middle, along, left)) in across.iter().enumerate() {
        let before = i.checked_sub(1).map(|i| reaches[i]);
        let after = reaches.get(i).copied();
        let mut row = |reach, joined| {
            rows.push(Row {
                middle,
                along,
                left,
                reach,
                joined,
            });
        };
        if let Some(before) = before.filter(|_| before != after) {
            row(before, false);
        }
        if let Some(after) = after {
            row(after, true);
        }
    }
    rows
}

/// Rows 4 cm apart still bend smoothly through the tightest turn and over a bump, at half the cost
/// of one for every point of the line. Points nearer than `LEAST_STEP_M`, as where a path bends into
/// a longer one, have no direction worth following.
fn spread_out(line: &Centerline) -> Vec<usize> {
    let last = line.points.len() - 1;
    let mut kept = vec![0];
    for i in (2..last).step_by(2) {
        if distance(line.points[i], line.points[kept[kept.len() - 1]]) >= LEAST_STEP_M {
            kept.push(i);
        }
    }
    if kept.len() > 1
        && distance(line.points[last], line.points[kept[kept.len() - 1]]) < LEAST_STEP_M
    {
        kept.pop();
    }
    kept.push(last);
    kept
}

/// The shares of half the width that the piece `ahead` between two rows, whose sides point to the
/// left along `u` and `v`, can go out to the right and to the left without turning inside out.
fn most_reach(ahead: Point, u: Point, v: Point) -> [f64; 2] {
    let half = WIDTH_M / 2.0;
    let length = cross(ahead, u).min(cross(ahead, v)).max(0.0);
    [-1.0, 1.0].map(|side| {
        let shorter = side * cross(u, v) * half;
        if shorter > 1e-9 {
            (JUST_SHORT * length / shorter).min(1.0)
        } else {
            1.0
        }
    })
}

fn turned([x, y]: Point, by: f64) -> Point {
    let (sin, cos) = by.sin_cos();
    [x * cos - y * sin, x * sin + y * cos]
}

fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn distance(a: Point, b: Point) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

#[cfg(test)]
mod color;
#[cfg(test)]
mod cover;
#[cfg(all(test, unix))]
mod replay;

#[cfg(test)]
mod tests {
    use super::cover::{Cover, field_points};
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
        state.set_points(&[[1.0, 0.0], [3.6, 0.7]], true);
        let mut ends = Vec::new();
        for _ in 0..30 {
            state.step(DT, robot(1.0, 0.0));
            let (shown, _, end) = drawn(&state);
            assert_eq!(shown, 1.0);
            ends.push(end);
        }
        for pair in ends.windows(2) {
            let moved = (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]);
            assert!(moved < 0.2, "the end jumped {moved} m");
        }
        run(&mut state, 7.0 * MOST_BEND_S, robot(1.0, 0.0));
        ends.push(drawn(&state).2);
        let [x, y] = ends[ends.len() - 1];
        assert!((x - 3.6).hypot(y - 0.7) < 0.02, "{x} {y}");
        assert!((ends[0][0] - 4.0).hypot(ends[0][1]) < 0.2, "{:?}", ends[0]);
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
    fn a_rolling_path_after_a_route_fades_through() {
        let mut state = PathState::default();
        state.set_points(&[[1.0, 0.0], [4.0, 0.0]], false);
        run(&mut state, 0.3, robot(1.0, 0.0));
        state.set_points(&[[1.0, 0.0], [1.0, 3.0]], true);
        state.step(DT, robot(1.0, 0.0));
        assert!(state.waiting.is_some());
        run(&mut state, 2.0 * APPEAR_S + 2.0 * DT, robot(1.0, 0.0));
        let (shown, _, end) = drawn(&state);
        assert_eq!(shown, 1.0);
        assert!((end[0] - 1.0).abs() < 0.02, "{end:?}");
    }

    /// How opaque the ribbon is where the line shown and the one it replaces both lie.
    fn together(state: &PathState) -> f64 {
        1.0 - (1.0 - state.ribbon.share()) * (1.0 - state.replaced.share())
    }

    fn visible_points(state: &PathState) -> Vec<Point> {
        [&state.ribbon, &state.replaced]
            .into_iter()
            .filter(|ribbon| ribbon.is_shown())
            .flat_map(|ribbon| ribbon.drawn.as_ref().unwrap().points.clone())
            .collect()
    }

    const AROUND_A_HUB: [&[[f32; 2]]; 2] = [
        &[[4.6, 2.6], [5.8, 2.8], [6.0, 4.0], [6.0, 5.5]],
        &[[4.6, 2.6], [3.4, 2.8], [3.2, 4.0], [3.2, 5.5]],
    ];

    #[test]
    fn a_path_that_leads_elsewhere_is_never_drawn_between_the_two() {
        let from_the_robot = &[[4.6, 2.6], [4.6, 1.5], [4.6, 0.6]];
        let elsewhere = &[[8.0, 6.0], [10.0, 6.0]];
        for (first, second) in [
            (AROUND_A_HUB[0], AROUND_A_HUB[1]),
            (AROUND_A_HUB[1], AROUND_A_HUB[0]),
            (AROUND_A_HUB[0], from_the_robot),
            (AROUND_A_HUB[0], elsewhere),
        ] {
            let mut state = PathState::default();
            state.set_points(first, true);
            run(&mut state, 1.0, robot(4.6, 2.6));
            state.set_points(second, true);
            let [old, new] = [first, second].map(|points| Centerline::new_curved(points).unwrap());
            for frame in 1..=12 {
                state.step(1.0 / 60.0, robot(4.6, 2.6));
                assert_eq!(together(&state), 1.0, "frame {frame}");
                for point in visible_points(&state) {
                    let on = |line: &Centerline| {
                        line.points
                            .iter()
                            .any(|&other| distance(other, point) < 1e-6)
                    };
                    assert!(on(&new) || (frame < 6 && on(&old)), "{frame}: {point:?}");
                }
                assert!(state.ribbon.share() == 1.0 || frame < 3, "frame {frame}");
            }
        }
    }

    #[test]
    fn paths_that_flip_with_every_update_show_the_newest_without_blinking() {
        for frames_apart in [1, 3, 6, 12] {
            let mut state = PathState::default();
            state.set_points(AROUND_A_HUB[0], true);
            run(&mut state, 1.0, robot(4.6, 2.6));
            for update in 1..30 {
                let points = AROUND_A_HUB[update % 2];
                state.set_points(points, true);
                for _ in 0..frames_apart {
                    state.step(1.0 / 60.0, robot(4.6, 2.6));
                    assert_eq!(together(&state), 1.0, "{frames_apart}: {update}");
                }
                if frames_apart >= 6 {
                    let (shown, _, [x, _]) = drawn(&state);
                    assert_eq!(shown, 1.0);
                    assert!((x - f64::from(points[3][0])).abs() < 1e-3, "{update}: {x}");
                    assert!(!state.replaced.is_shown());
                }
            }
        }
    }

    #[test]
    fn a_path_that_ends_while_it_replaces_another_takes_it_along() {
        let mut state = PathState::default();
        state.set_points(AROUND_A_HUB[0], true);
        run(&mut state, 1.0, robot(4.6, 2.6));
        state.set_points(AROUND_A_HUB[1], true);
        run(&mut state, 2.0 * DT, robot(4.6, 2.6));
        assert!(state.ribbon.is_shown() && state.replaced.is_shown());
        state.set_points(&[], true);
        run(&mut state, APPEAR_S, robot(4.6, 2.6));
        assert_eq!(together(&state), 0.0);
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

    /// The least width of the mesh through its middle where it has gone on for half a width.
    fn least_width(mesh: &Mesh) -> f64 {
        let positions = field_points(mesh);
        let cover = Cover::new(&positions, |_| true);
        let middles: Vec<Point> = positions
            .chunks(SPANS_ACROSS + 1)
            .map(|row| row[SPANS_ACROSS / 2])
            .collect();
        let ends = [middles[0], middles[middles.len() - 1]];
        middles
            .iter()
            .filter(|&&middle| {
                ends.iter()
                    .all(|&end| distance(middle, end) > WIDTH_M / 2.0)
            })
            .map(|&middle| cover.width_at(middle))
            .fold(f64::INFINITY, f64::min)
    }

    #[test]
    fn a_path_that_turns_back_or_sharply_keeps_its_width() {
        let straight_back = vec![[3.0, 2.0], [4.5, 2.0], [3.0, 2.0], [1.5, 2.0]];
        let hairpin = vec![[3.0, 2.0], [4.5, 2.0], [4.6, 2.2], [4.5, 2.4], [3.0, 2.4]];
        let corner = vec![[3.0, 2.0], [4.5, 2.0], [4.5, 3.5]];
        for (what, points) in [
            ("reversal", reversal()),
            ("straight back", straight_back),
            ("hairpin", hairpin),
            ("corner", corner),
            ("zig-zag", zig_zag()),
        ] {
            for curved in [false, true] {
                let line = if curved {
                    Centerline::new_curved(&points)
                } else {
                    Centerline::new(&points)
                };
                let width = least_width(&mesh(&line.unwrap()));
                assert!(width > 0.95 * WIDTH_M, "{what}, {curved}: {width}");
            }
        }
    }

    #[test]
    fn a_ribbon_that_bends_into_a_path_that_turns_back_keeps_its_width() {
        let out: &[[f32; 2]] = &[[3.0, 2.0], [4.0, 2.0], [5.0, 2.0], [5.5, 2.0]];
        let back: &[[f32; 2]] = &[[3.0, 2.0], [4.0, 2.0], [5.0, 2.0], [5.2, 2.05], [4.9, 2.1]];
        for (from, to) in [(out, back), (back, out)] {
            let mut state = PathState::default();
            state.set_points(from, true);
            run(&mut state, 1.0, robot(3.0, 2.0));
            state.set_points(to, true);
            for frame in 0..60 {
                state.step(1.0 / 60.0, robot(3.0, 2.0));
                assert!(!state.replaced.is_shown());
                if let Some(mesh) = state.ribbon.mesh.take() {
                    assert_unfolded(&mesh, &format!("frame {frame}"));
                    let width = least_width(&mesh);
                    assert!(width > 0.95 * WIDTH_M, "frame {frame}: {width}");
                }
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
        let ends = [[4.0, 0.4], [4.0, -0.4]];
        let mut before: Option<Point> = None;
        for update in 0..30 {
            let wanted = ends[update % 2];
            state.set_points(&[[1.0, 0.0], [2.0, 0.0], wanted], true);
            for _ in 0..6 {
                state.step(1.0 / 60.0, robot(1.0, 0.0));
                let (_, _, end) = drawn(&state);
                if let Some(before) = before.filter(|_| update > 0) {
                    let moved = (end[0] - before[0]).hypot(end[1] - before[1]);
                    assert!(moved < 0.14, "the end moved {moved} m in a frame");
                }
                before = Some(end);
            }
            if update > 5 {
                assert!(before.unwrap()[1].abs() < 0.22, "{update}: {before:?}");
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
