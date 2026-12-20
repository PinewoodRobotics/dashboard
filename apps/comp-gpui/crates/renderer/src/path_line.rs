//! The planned path: a wide, solid ribbon on the carpet, in its exact color because it is neither
//! lit nor tone mapped. Its mesh is built once per path and stays where it is on the field; only
//! where it starts moves with the robot. A rolling path bends into the next one; a route fades
//! out before another fades in, so there is never more than one path to see.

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

use crate::centerline::{Centerline, Origin, Point, Pose};
use crate::look::{CARPET_Y, PATH_SORT_BIAS};

const SHADER: Handle<Shader> = uuid_handle!("6f3c1f0e-2f5b-4b55-9a44-0d2c6f1f7a31");
const ATTRIBUTE_DRIFT: MeshVertexAttribute =
    MeshVertexAttribute::new("PathDrift", 0x5d1c_0b1a_77e2, VertexFormat::Float32x2);

const WIDTH_M: f64 = 0.7;
/// Enough that it bends over the edges of a bump.
const SPANS_ACROSS: usize = 8;
const LIFT_M: f32 = 0.012;
/// The inner edge of a turn stops this close to its center, where it would begin to fold over.
const INNER_EDGE: f64 = 0.98;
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
/// A rolling path has bent 95% of the way into the next after three times this.
const BEND_S: f64 = 0.05;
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
    drift: f32,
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
    state: PathState,
    layers: [Layer; 2],
}

#[derive(Default)]
struct PathState {
    ribbon: Ribbon,
    /// A path that waits for the one shown to fade out.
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
        let mesh = world
            .resource_mut::<Assets<Mesh>>()
            .add(mesh(&placeholder, None));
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
            let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
            for layer in &self.layers {
                world.entity_mut(layer.entity).insert(Mesh3d(mesh.clone()));
            }
        }
        let ribbon = &self.state.ribbon;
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
            drift: ribbon.drift as f32,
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
        self.wanted = line.is_some();
        self.waiting = line.map(|line| Incoming { line, rolling });
    }

    fn step(&mut self, dt: f64, robot: Option<Pose>) {
        if let Some(incoming) = self.waiting.take() {
            self.waiting = self.ribbon.take(incoming);
        }
        let leaving = !self.wanted || self.waiting.is_some();
        let step = dt / APPEAR_S;
        self.ribbon.appear(if leaving { -step } else { step });
        self.ribbon.follow(robot, dt);
    }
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
    /// Where each point of `line` was drawn before it last changed, of which `drift` is left.
    origins: Vec<Point>,
    drift: f64,
    mesh: Option<Mesh>,
    travelled: f64,
    start: Option<f64>,
    start_fade: f64,
    /// The shares of the width on the right and on the left that are missing at the start.
    cut_off: [f64; 2],
    presence: f64,
    remaining: f64,
}

impl Ribbon {
    fn end(&self) -> f64 {
        self.line.as_ref().map_or(0.0, Centerline::length)
    }

    fn opacity(&self, look: &camera_rig::PathLine) -> f64 {
        look.opacity * self.presence * self.remaining
    }

    /// Shows `incoming` in place of the line, or returns it if the line has to fade out first.
    fn take(&mut self, incoming: Incoming) -> Option<Incoming> {
        let Some(drawn) = self.drawn_line().filter(|_| self.presence > 0.0) else {
            self.presence = 0.0;
            self.remaining = 1.0;
            self.set_line(incoming, None);
            return None;
        };
        if !(self.rolling && incoming.rolling) {
            return Some(incoming);
        }
        let start = self.start.unwrap_or(0.0);
        match drawn.origins_of(&incoming.line, start, self.end()) {
            Some(origins) => {
                self.set_line(incoming, Some(&origins));
                None
            }
            None => Some(incoming),
        }
    }

    fn set_line(&mut self, Incoming { line, rolling }: Incoming, origins: Option<&[Origin]>) {
        self.mesh = Some(mesh(&line, origins));
        self.origins = match origins {
            Some(origins) => origins.iter().map(|origin| origin.point).collect(),
            None => line.points.clone(),
        };
        self.line = Some(line);
        self.rolling = rolling;
        self.drift = 1.0;
        self.travelled = 0.0;
        self.start = None;
    }

    /// Partway from where the line was drawn before to where it is going.
    fn drawn_line(&self) -> Option<Centerline> {
        let line = self.line.as_ref()?;
        if self.drift < 1e-3 {
            return Some(line.clone());
        }
        let points = line
            .points
            .iter()
            .zip(&self.origins)
            .map(|(point, origin)| [0, 1].map(|i| point[i] + (origin[i] - point[i]) * self.drift))
            .collect();
        Some(Centerline::through(points))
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
            let here = line.along.partition_point(|&along| along < self.travelled);
            let here = here.min(line.points.len() - 1);
            let (point, origin) = (line.points[here], self.origins[here]);
            // The same as moving the line to where it is drawn.
            let robot = Pose {
                x: robot.x - (origin[0] - point[0]) * self.drift,
                y: robot.y - (origin[1] - point[1]) * self.drift,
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
        self.drift *= (-dt / BEND_S).exp();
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
}

fn fade(start: f64, end: f64) -> f64 {
    (FADE_SHARE * (end - start)).clamp(1e-3, FADE_M)
}

/// Each vertex drifts to where it was drawn on the line before, if `origins` says where that was.
fn mesh(line: &Centerline, origins: Option<&[Origin]>) -> Mesh {
    let vertices = line.points.len() * (SPANS_ACROSS + 1);
    let mut positions = Vec::with_capacity(vertices);
    let mut uvs = Vec::with_capacity(vertices);
    let mut drifts = Vec::with_capacity(vertices);
    let inside = |curvature: f64, aside: f64| {
        if curvature * aside > INNER_EDGE {
            INNER_EDGE / curvature
        } else {
            aside
        }
    };
    for (i, &[x, y]) in line.points.iter().enumerate() {
        let normal = line.left[i];
        for j in 0..=SPANS_ACROSS {
            let across = j as f64 / SPANS_ACROSS as f64;
            let aside = (across - 0.5) * WIDTH_M;
            let at = |[x, y]: Point, normal: Point, aside: f64| {
                frame::to_world(x + normal[0] * aside, y + normal[1] * aside)
            };
            let vertex = at([x, y], normal, inside(line.curvature[i], aside));
            let was = origins.map_or(vertex, |origins| {
                let origin = origins[i];
                at(origin.point, origin.left, inside(origin.curvature, aside))
            });
            positions.push([vertex.x as f32, 0.0, vertex.z as f32]);
            uvs.push([line.along[i] as f32, across as f32]);
            drifts.push([(was.x - vertex.x) as f32, (was.z - vertex.z) as f32]);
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

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f64 = 1.0 / 120.0;

    fn robot(x: f64, y: f64) -> Option<Pose> {
        Some(Pose { x, y, heading: 0.0 })
    }

    fn drawn(state: &PathState) -> (f64, Point, Point) {
        let line = state.ribbon.drawn_line().unwrap();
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
        run(&mut state, 0.3, robot(1.0, 0.0));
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
}
