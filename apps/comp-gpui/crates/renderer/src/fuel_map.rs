//! Where the robot thinks the balls are: a soft yellow glow on the carpet, stronger where there are
//! more. It is an estimate, so it runs smoothly from cell to cell and from one value to the next,
//! and never shows single balls.

use bevy::asset::{RenderAssetUsages, uuid_handle};
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::image::ImageSampler;
use bevy::mesh::{Indices, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
    TextureDimension, TextureFormat,
};
use bevy::shader::{Shader, ShaderRef};
use dash_core::dash::wire::{FUEL_CELLS, FUEL_COLS, FUEL_ROWS};
use dash_core::field::frame;

use crate::ground::{EDGE_M, FOOT_M, RIDGE_X_M};
use crate::look::FUEL_MAP_SORT_BIAS;

const SHADER: Handle<Shader> = uuid_handle!("c41d8a5e-7b26-4e93-8f0a-52e7d9b3a614");

/// As long as from one value to the next.
const BLEND_S: f64 = 0.2;
const FADE_S: f64 = 0.3;
/// The bumps lie between these on either side of the middle, as in `look.wesl`.
const BUMP_FROM_Z_M: f64 = 0.55;
const BUMP_TO_Z_M: f64 = 2.47;
/// Keeps the vertices on their own side of a bump's sheer ends.
const ASIDE_M: f64 = 1e-4;

#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
struct FuelUniform {
    opacity: f32,
    share: f32,
}

#[derive(Asset, AsBindGroup, TypePath, Clone, Debug, Default)]
pub struct FuelMaterial {
    #[uniform(0)]
    map: FuelUniform,
    #[texture(1)]
    #[sampler(2)]
    balls: Handle<Image>,
}

impl Material for FuelMaterial {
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
        FUEL_MAP_SORT_BIAS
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
        _: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.vertex.buffers = vec![
            layout
                .0
                .get_layout(&[Mesh::ATTRIBUTE_POSITION.at_shader_location(0)])?,
        ];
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
            Shader::from_wesl(include_str!("fuel_map.wesl"), "renderer/fuel_map.wesl"),
        )
        .expect("a fixed shader id is always free");
    app.add_plugins(MaterialPlugin::<FuelMaterial>::default());
}

pub struct FuelMap {
    estimate: Estimate,
    entity: Entity,
    material: Handle<FuelMaterial>,
    /// Shown from the next frame on: a material whose texture is not on the GPU yet is not drawn.
    uploaded: Option<Handle<Image>>,
}

impl FuelMap {
    pub fn new(render_layers: &RenderLayers, world: &mut World) -> Self {
        let mesh = world.resource_mut::<Assets<Mesh>>().add(carpet());
        let empty = Estimate::default().texture();
        let balls = world.resource_mut::<Assets<Image>>().add(empty);
        let material = world
            .resource_mut::<Assets<FuelMaterial>>()
            .add(FuelMaterial { balls, ..default() });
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
        Self {
            estimate: Estimate::default(),
            entity,
            material,
            uploaded: None,
        }
    }

    pub fn set(&mut self, balls_20th: &[u8]) {
        self.estimate.set(balls_20th);
    }

    /// `opacity` is that of the field it lies on. `warm_up` draws it even without a map, so that
    /// the first one does not wait for its pipeline.
    pub fn update(&mut self, dt: f64, opacity: f32, warm_up: bool, world: &mut World) {
        self.estimate.step(dt);
        let arrived = self.uploaded.take();
        if arrived.is_some() {
            self.estimate.age = 0.0;
        }
        if self.estimate.take(dt) {
            let texture = self.estimate.texture();
            self.uploaded = Some(world.resource_mut::<Assets<Image>>().add(texture));
        }

        let opacity = opacity * smooth(self.estimate.presence) as f32;
        let visibility = if opacity > 0.0 || warm_up {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if world.get(self.entity) != Some(&visibility) {
            world.entity_mut(self.entity).insert(visibility);
        }
        let map = FuelUniform {
            opacity,
            share: self.estimate.share() as f32,
        };
        let mut materials = world.resource_mut::<Assets<FuelMaterial>>();
        let before = materials.get(&self.material).map(|material| material.map);
        if (arrived.is_some() || before != Some(map))
            && let Some(mut material) = materials.get_mut(&self.material)
        {
            material.map = map;
            if let Some(balls) = arrived {
                material.balls = balls;
            }
        }
    }
}

/// The balls in each cell, in twentieths, on their way from one value to the next.
struct Estimate {
    from: Vec<u8>,
    to: Vec<u8>,
    /// Seconds since `from` was shown.
    age: f64,
    next: Option<Vec<u8>>,
    wanted: bool,
    presence: f64,
}

impl Default for Estimate {
    fn default() -> Self {
        Self {
            from: vec![0; FUEL_CELLS],
            to: vec![0; FUEL_CELLS],
            age: BLEND_S,
            next: None,
            wanted: false,
            presence: 0.0,
        }
    }
}

impl Estimate {
    fn set(&mut self, balls_20th: &[u8]) {
        self.wanted = balls_20th.len() == FUEL_CELLS;
        if self.wanted {
            self.next = Some(balls_20th.to_vec());
        }
    }

    fn step(&mut self, dt: f64) {
        self.age += dt;
        let step = if self.wanted { dt } else { -dt };
        self.presence = (self.presence + step / FADE_S).clamp(0.0, 1.0);
    }

    fn share(&self) -> f64 {
        (self.age / BLEND_S).min(1.0)
    }

    /// Starts toward the newest value from what the next frame, `dt` from now, would have shown.
    fn take(&mut self, dt: f64) -> bool {
        let Some(next) = self.next.take() else {
            return false;
        };
        if self.presence <= dt / FADE_S {
            self.from.clone_from(&next);
        } else {
            let share = ((self.age + dt) / BLEND_S).min(1.0);
            for (from, &to) in self.from.iter_mut().zip(&self.to) {
                let (a, b) = (f64::from(*from), f64::from(to));
                *from = (a + (b - a) * share).round() as u8;
            }
        }
        self.to = next;
        true
    }

    fn texture(&self) -> Image {
        let extent = Extent3d {
            width: FUEL_COLS as u32,
            height: FUEL_ROWS as u32,
            depth_or_array_layers: 1,
        };
        let data = self.from.iter().zip(&self.to);
        let mut image = Image::new(
            extent,
            TextureDimension::D2,
            data.flat_map(|(&from, &to)| [from, to]).collect(),
            TextureFormat::Rg8Unorm,
            RenderAssetUsages::RENDER_WORLD,
        );
        image.sampler = ImageSampler::linear();
        image
    }
}

fn smooth(t: f64) -> f64 {
    t * t * (3.0 - 2.0 * t)
}

/// The carpet, from wall to wall, with vertices along every edge of the bumps.
fn carpet() -> Mesh {
    let (end_x, end_z) = (frame::HALF_LENGTH_M, frame::HALF_WIDTH_M);
    let bump = [-FOOT_M, -EDGE_M, 0.0, EDGE_M, FOOT_M];
    let mut columns = vec![-end_x, end_x];
    for ridge in [-RIDGE_X_M, RIDGE_X_M] {
        columns.extend(bump.map(|across| ridge + across));
    }
    columns.sort_by(f64::total_cmp);
    let mut rows = vec![-end_z, end_z];
    for end in [-BUMP_TO_Z_M, -BUMP_FROM_Z_M, BUMP_FROM_Z_M, BUMP_TO_Z_M] {
        rows.extend([end - ASIDE_M, end + ASIDE_M]);
    }
    rows.sort_by(f64::total_cmp);
    let positions: Vec<[f32; 3]> = rows
        .iter()
        .flat_map(|&z| columns.iter().map(move |&x| [x as f32, 0.0, z as f32]))
        .collect();
    let mut indices = Vec::new();
    for row in 1..rows.len() {
        for column in 1..columns.len() {
            let middle = columns[column - 1].midpoint(columns[column]);
            let is_bump = (middle.abs() - RIDGE_X_M).abs() < FOOT_M;
            let is_sheer = rows[row] - rows[row - 1] < 3.0 * ASIDE_M;
            if is_bump && is_sheer {
                continue;
            }
            let at = (row * columns.len() + column) as u32;
            let below = at - columns.len() as u32;
            indices.extend([below - 1, at - 1, below, below, at - 1, at]);
        }
    }
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_indices(Indices::U32(indices))
}

#[cfg(test)]
mod tests {
    use bevy::mesh::VertexAttributeValues;
    use dash_core::dash::wire::{FUEL_CELL_M, FUEL_PER_BALL};

    use super::*;

    const DT: f64 = 1.0 / 60.0;

    fn shown(estimate: &Estimate) -> f64 {
        let (from, to) = (f64::from(estimate.from[0]), f64::from(estimate.to[0]));
        from + (to - from) * estimate.share()
    }

    fn frame(estimate: &mut Estimate) {
        estimate.step(DT);
        if estimate.take(DT) {
            estimate.age = -DT;
        }
        estimate.age = estimate.age.max(0.0);
    }

    #[test]
    fn the_shader_has_the_same_field_cells_and_bumps() {
        let shader = include_str!("fuel_map.wesl");
        let most = 255.0 / FUEL_PER_BALL;
        for line in [
            format!(
                "const HALF_FIELD_M = vec2<f32>({:?}, {:?});",
                frame::HALF_LENGTH_M,
                frame::HALF_WIDTH_M
            ),
            format!("const CELL_M = {FUEL_CELL_M:?};"),
            format!("const MOST_BALLS = {most:?};"),
        ] {
            assert!(shader.contains(&line), "{line}");
        }
        let ends = format!("across < {BUMP_FROM_Z_M:?} || across > {BUMP_TO_Z_M:?}");
        assert!(include_str!("look.wesl").contains(&ends), "{ends}");
    }

    #[test]
    fn it_ends_where_the_carpet_does() {
        let mesh = carpet();
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("positions");
        };
        let at: Vec<usize> = mesh.indices().unwrap().iter().collect();
        let area: f32 = at
            .chunks(3)
            .map(|t| {
                let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(positions[t[i]]));
                (b - a).cross(c - a).length() / 2.0
            })
            .sum();
        let whole = (frame::FIELD_LENGTH_M * frame::FIELD_WIDTH_M) as f32;
        assert!((whole - area).abs() < 0.02, "{area} of {whole}");
        for [x, _, z] in positions {
            assert!(
                x.abs() <= frame::HALF_LENGTH_M as f32 && z.abs() <= frame::HALF_WIDTH_M as f32
            );
        }
    }

    #[test]
    fn values_run_into_each_other_without_a_jump() {
        let mut estimate = Estimate::default();
        let mut before = 0.0;
        for i in 0..120 {
            if i % 12 == 0 {
                let balls = if i % 24 == 0 { 200 } else { 20 };
                estimate.set(&[balls; FUEL_CELLS]);
            }
            frame(&mut estimate);
            let now = shown(&estimate) * smooth(estimate.presence);
            assert!((now - before).abs() < 40.0, "frame {i}: {before} to {now}");
            before = now;
        }
    }

    #[test]
    fn it_fades_out_with_its_last_value_and_any_other_grid_hides_it() {
        let mut estimate = Estimate::default();
        estimate.set(&[100; FUEL_CELLS]);
        for _ in 0..30 {
            frame(&mut estimate);
        }
        assert_eq!((shown(&estimate), estimate.presence), (100.0, 1.0));
        for hides in [&[][..], &[9; FUEL_CELLS - 1]] {
            estimate.set(hides);
            frame(&mut estimate);
            assert_eq!(shown(&estimate), 100.0);
            assert!(estimate.presence < 1.0);
        }
        for _ in 0..30 {
            frame(&mut estimate);
        }
        assert_eq!(estimate.presence, 0.0);
    }
}
