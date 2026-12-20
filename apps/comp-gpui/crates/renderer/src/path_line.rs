//! The planned path: a flat line on the carpet, in its exact color because it is neither lit nor
//! tone mapped.

use bevy::asset::{RenderAssetUsages, uuid_handle};
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::mesh::{Indices, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
};
use bevy::shader::{Shader, ShaderRef};
use dash_core::autos::ribbon::{self, Centerline};
use dash_core::field::frame;

use crate::field_fade::PATH_SORT_BIAS;
use crate::heads_up::CARPET_Y;

const SHADER: Handle<Shader> = uuid_handle!("6f3c1f0e-2f5b-4b55-9a44-0d2c6f1f7a31");
/// A robot farther than this from the path is not driving it.
const ON_PATH_M: f64 = 0.5;
/// How long a path takes to appear or go when nothing else is changing.
const PRESENCE_FADE_S: f64 = 0.25;
/// Faster than any robot, yet slow enough to see when the robot cuts a corner.
const RETRACT_M_PER_S: f64 = 10.0;

#[derive(Clone, Copy, Debug, Default, ShaderType)]
struct PathUniform {
    color: LinearRgba,
    start: f32,
}

#[derive(Asset, AsBindGroup, TypePath, Clone, Debug, Default)]
struct PathMaterial {
    #[uniform(0)]
    line: PathUniform,
}

impl Material for PathMaterial {
    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }

    fn depth_bias(&self) -> f32 {
        PATH_SORT_BIAS
    }

    fn enable_prepass() -> bool {
        false
    }

    /// The ribbon is wound for Godot, whose front faces are clockwise.
    fn specialize(
        _: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        _: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

pub fn plugin(app: &mut App) {
    app.world_mut()
        .resource_mut::<Assets<Shader>>()
        .insert(
            SHADER.id(),
            Shader::from_wesl(include_str!("path_line.wesl"), file!()),
        )
        .expect("a fixed shader id is always free");
    app.add_plugins(MaterialPlugin::<PathMaterial>::default());
}

pub struct PathLine {
    entity: Entity,
    material: Handle<PathMaterial>,
    route: Route,
    /// Meters along the route where the line starts, which catches up with the robot.
    drawn_from: f64,
    /// The newest path is empty. The old one stays on the carpet until it has faded out.
    cleared: bool,
    presence: f64,
}

impl PathLine {
    pub fn new(layers: &RenderLayers, world: &mut World) -> Self {
        let material = world
            .resource_mut::<Assets<PathMaterial>>()
            .add(PathMaterial::default());
        let entity = world
            .spawn((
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
            route: Route::default(),
            drawn_from: 0.0,
            cleared: true,
            presence: 0.0,
        }
    }

    pub fn set_points(&mut self, points: &[[f32; 2]], world: &mut World) {
        let route = Route::new(points);
        let mesh = route.mesh();
        self.cleared = mesh.is_none();
        if let Some(mesh) = mesh {
            self.route = route;
            self.drawn_from = 0.0;
            let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
            world.entity_mut(self.entity).insert(Mesh3d(mesh));
        }
    }

    /// Shows what is left of the path ahead of `robot`.
    pub fn update(
        &mut self,
        dt: f64,
        robot: Option<(f64, f64)>,
        look: &camera_rig::PathLine,
        world: &mut World,
    ) {
        if let Some((x, y)) = robot {
            self.route.follow(x, y);
        }
        let behind = self.route.travelled - self.drawn_from;
        self.drawn_from += behind.min(RETRACT_M_PER_S * dt);
        let change = if self.cleared { -dt } else { dt } / PRESENCE_FADE_S;
        self.presence = (self.presence + change).clamp(0.0, 1.0);
        let opacity = look.opacity * self.presence;
        let visible = opacity > 0.0;
        world.entity_mut(self.entity).insert(if visible {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
        if !visible {
            return;
        }
        let [r, g, b] = look.color.map(|c| c as f32);
        if let Some(mut material) = world
            .resource_mut::<Assets<PathMaterial>>()
            .get_mut(&self.material)
        {
            material.line = PathUniform {
                color: Color::srgba(r, g, b, opacity as f32).into(),
                start: self.drawn_from as f32,
            };
        }
    }
}

#[derive(Default)]
struct Route {
    points: Vec<[f64; 2]>,
    /// Meters from the start to each point.
    along: Vec<f64>,
    travelled: f64,
}

impl Route {
    fn new(points: &[[f32; 2]]) -> Self {
        let mut route = Self::default();
        for &[x, y] in points {
            let (x, y) = (f64::from(x), f64::from(y));
            if !(x.is_finite() && y.is_finite()) {
                continue;
            }
            let along = match (route.points.last(), route.along.last()) {
                (Some(&[px, py]), Some(along)) => {
                    let step = (x - px).hypot(y - py);
                    if step < ribbon::MIN_STEP {
                        continue;
                    }
                    along + step
                }
                _ => 0.0,
            };
            route.points.push([x, y]);
            route.along.push(along);
        }
        route
    }

    /// Moves `travelled` forward to the robot. Points far ahead count as farther away, so a path
    /// that crosses itself is not cut short at the crossing.
    fn follow(&mut self, x: f64, y: f64) {
        const SKIP_COST: f64 = 0.25;
        let mut best: Option<(f64, f64, f64)> = None;
        for (ends, along) in self.points.windows(2).zip(self.along.windows(2)) {
            if along[1] < self.travelled {
                continue;
            }
            let ([ax, ay], [bx, by]) = (ends[0], ends[1]);
            let length = along[1] - along[0];
            let (ux, uy) = ((bx - ax) / length, (by - ay) / length);
            let from = (self.travelled - along[0]).max(0.0);
            let reach = ((x - ax) * ux + (y - ay) * uy).clamp(from, length);
            let distance = (x - ax - ux * reach).hypot(y - ay - uy * reach);
            let at = along[0] + reach;
            let cost = distance + SKIP_COST * (at - self.travelled);
            if best.is_none_or(|(least, ..)| cost < least) {
                best = Some((cost, distance, at));
            }
        }
        if let Some((_, distance, at)) = best
            && distance < ON_PATH_M
        {
            self.travelled = at;
        }
    }

    fn mesh(&self) -> Option<Mesh> {
        let line = Centerline {
            points: self
                .points
                .iter()
                .map(|&[x, y]| {
                    let world = frame::to_world(x, y);
                    dash_core::autos::WorldPoint {
                        x: world.x,
                        y: ribbon::LIFT,
                        z: world.z,
                    }
                })
                .collect(),
            times: self.along.clone(),
        };
        let strip = ribbon::strip(&line, ribbon::WIDTH)?;
        let vertices = strip.vertices.len();
        Some(
            Mesh::new(
                PrimitiveTopology::TriangleList,
                RenderAssetUsages::RENDER_WORLD,
            )
            .with_inserted_attribute(
                Mesh::ATTRIBUTE_POSITION,
                strip
                    .vertices
                    .iter()
                    .map(|v| [v.x as f32, v.y as f32, v.z as f32])
                    .collect::<Vec<_>>(),
            )
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 1.0, 0.0]; vertices])
            .with_inserted_attribute(
                Mesh::ATTRIBUTE_UV_0,
                strip
                    .uvs
                    .iter()
                    .map(|uv| uv.map(|c| c as f32))
                    .collect::<Vec<_>>(),
            )
            .with_inserted_indices(Indices::U32(strip.indices)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn travelled_follows_the_robot_forward_only() {
        let mut route = Route::new(&[[0.0, 0.0], [4.0, 0.0], [4.0, 3.0]]);
        route.follow(1.5, 0.2);
        assert!((route.travelled - 1.5).abs() < 1e-9);
        route.follow(0.5, 0.0);
        assert!((route.travelled - 1.5).abs() < 1e-9);
        route.follow(4.1, 1.0);
        assert!((route.travelled - 5.0).abs() < 1e-9);
    }

    #[test]
    fn a_robot_away_from_the_path_leaves_it_alone() {
        let mut route = Route::new(&[[0.0, 0.0], [4.0, 0.0]]);
        route.follow(1.0, 0.0);
        route.follow(3.0, 2.0);
        assert!((route.travelled - 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_crossing_ahead_is_not_a_shortcut() {
        let mut route = Route::new(&[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [2.0, 4.0], [2.0, -2.0]]);
        route.follow(1.8, 0.0);
        route.follow(2.0, 0.1);
        assert!((route.travelled - 2.0).abs() < 1e-9);
    }

    #[test]
    fn degenerate_paths_draw_nothing() {
        assert!(Route::new(&[]).mesh().is_none());
        assert!(Route::new(&[[1.0, 1.0], [1.0, 1.0]]).mesh().is_none());
        assert!(Route::new(&[[1.0, 1.0], [f32::NAN, 1.0]]).mesh().is_none());
    }
}
