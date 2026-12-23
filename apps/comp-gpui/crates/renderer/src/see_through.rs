//! Our robot where the field hides it, as a faint fill and a thin outline in the bumper green: a
//! box around the robot drawn last, only where something already drawn stands in front of it.
//! The box and not the robot itself, whose own parts would show through each other.

use bevy::asset::uuid_handle;
use bevy::camera::visibility::RenderLayers;
use bevy::mesh::{MeshTag, MeshVertexBufferLayoutRef};
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, CompareFunction, Face, RenderPipelineDescriptor, SpecializedMeshPipelineError,
};
use bevy::shader::{Shader, ShaderRef};

use crate::look::SEE_THROUGH_SORT_BIAS;

const SHADER: Handle<Shader> = uuid_handle!("6d3f1b8e-2a47-4c95-9e0d-7b5a1c3f8e26");
/// Keeps the bottom of the box off the carpet, which would otherwise show through along its edge.
const OFF_CARPET_M: f32 = 0.03;

#[derive(Asset, AsBindGroup, TypePath, Clone, Debug, Default)]
struct SeeThroughMaterial {}

impl Material for SeeThroughMaterial {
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
        SEE_THROUGH_SORT_BIAS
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
        let position = Mesh::ATTRIBUTE_POSITION.at_shader_location(0);
        descriptor.vertex.buffers = vec![layout.0.get_layout(&[position])?];
        descriptor.primitive.cull_mode = Some(Face::Back);
        if let Some(depth) = &mut descriptor.depth_stencil {
            depth.depth_write_enabled = Some(false);
            // Depth is reversed: only where what is drawn is nearer than the box.
            depth.depth_compare = Some(CompareFunction::Less);
        }
        Ok(())
    }
}

pub fn plugin(app: &mut App) {
    app.world_mut()
        .resource_mut::<Assets<Shader>>()
        .insert(
            SHADER.id(),
            Shader::from_wesl(
                include_str!("see_through.wesl"),
                "renderer/see_through.wesl",
            ),
        )
        .expect("a fixed shader id is always free");
    app.add_plugins(MaterialPlugin::<SeeThroughMaterial>::default());
}

pub struct SeeThrough {
    entity: Entity,
    opacity: Option<u32>,
}

impl SeeThrough {
    /// `parent` holds the robot model, whose frame `low` and `high` are in.
    pub fn new(parent: Entity, layers: &RenderLayers, world: &mut World) -> Self {
        let mesh = world
            .resource_mut::<Assets<Mesh>>()
            .add(Cuboid::from_length(1.0));
        let material = world
            .resource_mut::<Assets<SeeThroughMaterial>>()
            .add(SeeThroughMaterial {});
        let entity = world
            .spawn((
                Mesh3d(mesh),
                MeshMaterial3d(material),
                MeshTag::new(0),
                Transform::default(),
                Visibility::Hidden,
                layers.clone(),
                ChildOf(parent),
            ))
            .id();
        Self {
            entity,
            opacity: None,
        }
    }

    /// `low` and `high` are the corners of the robot model's box, which has Z up.
    pub fn fit(&self, low: Vec3, high: Vec3, world: &mut World) {
        let low = low.with_z(low.z + OFF_CARPET_M);
        let transform = Transform::from_translation(low.midpoint(high)).with_scale(high - low);
        world.entity_mut(self.entity).insert(transform);
    }

    pub fn show(&mut self, opacity: f32, world: &mut World) {
        let steps = (opacity.clamp(0.0, 1.0) * 255.0).round() as u32;
        if self.opacity == Some(steps) {
            return;
        }
        self.opacity = Some(steps);
        let visibility = if steps > 0 {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        world
            .entity_mut(self.entity)
            .insert((visibility, MeshTag::new(steps)));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_outline_is_in_the_bumper_green() {
        let [r, g, b] = crate::look::BUMPER;
        let line = format!("const GREEN = vec3<f32>({r}.0, {g}.0, {b}.0) / 255.0;");
        assert!(include_str!("see_through.wesl").contains(&line), "{line}");
    }
}
