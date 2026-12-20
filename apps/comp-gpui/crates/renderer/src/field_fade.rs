//! The field of the heads-up scene, which fades as one solid image and makes way for the camera
//! (see `field.wesl`). Plain alpha blending would show every hidden face of the
//! CAD through the ones in front of it, so while the field is translucent its depth is drawn
//! first and then only its front surface is blended over what is behind.

use bevy::asset::uuid_handle;
use bevy::camera::visibility::RenderLayers;
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{
    ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline,
    MaterialPipeline, MaterialPipelineKey,
};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, ColorWrites, RenderPipelineDescriptor, SpecializedMeshPipelineError,
};
use bevy::shader::{Shader, ShaderRef};

use crate::heads_up::CARPET_Y;
use crate::model::Model;

/// Added to the view distance that sorts translucent meshes; lower is drawn earlier. The field
/// and the line on its carpet come before any glass, which sorts by its real distance.
const DEPTH_SORT_BIAS: f32 = -3.0e4;
const SURFACE_SORT_BIAS: f32 = -2.0e4;
pub const PATH_SORT_BIAS: f32 = -1.0e4;

const SHADER: Handle<Shader> = uuid_handle!("0b9d4c52-7c1e-4a0c-8d0e-52b7f3a9e6d4");

#[derive(Asset, AsBindGroup, TypePath, Clone, Debug, Default)]
struct DepthOnly {}

impl Material for DepthOnly {
    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }

    fn depth_bias(&self) -> f32 {
        DEPTH_SORT_BIAS
    }

    fn enable_prepass() -> bool {
        false
    }

    fn specialize(
        _: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        _: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(fragment) = &mut descriptor.fragment {
            fragment.entry_point = Some("depth_only".into());
            for target in fragment.targets.iter_mut().flatten() {
                target.write_mask = ColorWrites::empty();
            }
        }
        if let Some(depth) = &mut descriptor.depth_stencil {
            depth.depth_write_enabled = Some(true);
            // A hair behind the true surface, so that it passes the depth test when its color
            // is drawn even if the two pipelines round differently.
            depth.bias.constant = -8;
        }
        Ok(())
    }
}

#[derive(Asset, AsBindGroup, TypePath, Clone, Debug, Default)]
#[bind_group_data(SurfaceKey)]
struct Surface {
    glass: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct SurfaceKey {
    glass: bool,
}

impl From<&Surface> for SurfaceKey {
    fn from(surface: &Surface) -> Self {
        Self {
            glass: surface.glass,
        }
    }
}

impl MaterialExtension for Surface {
    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }

    fn enable_prepass() -> bool {
        false
    }

    fn specialize(
        _: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(fragment) = &mut descriptor.fragment {
            fragment.entry_point = Some("fragment".into());
            if key.bind_group_data.glass {
                fragment.shader_defs.push("GLASS".into());
            }
        }
        // StandardMaterial turns its sort bias into a depth offset as well.
        if let Some(depth) = &mut descriptor.depth_stencil {
            depth.bias.constant = 0;
        }
        Ok(())
    }
}

type FieldMaterial = ExtendedMaterial<StandardMaterial, Surface>;

pub fn plugin(app: &mut App) {
    app.world_mut()
        .resource_mut::<Assets<Shader>>()
        .insert(
            SHADER.id(),
            Shader::from_wesl(include_str!("field.wesl"), "renderer/field.wesl"),
        )
        .expect("a fixed shader id is always free");
    app.add_plugins((
        MaterialPlugin::<DepthOnly>::default(),
        MaterialPlugin::<FieldMaterial>::default(),
    ));
}

pub struct FadingField {
    solid: Entity,
    /// The solid surfaces again, for when they are translucent.
    fading: Entity,
    glass: Entity,
    /// What `fading` and `glass` are drawn with, each with its opacity in the model.
    materials: Vec<(Handle<FieldMaterial>, f32)>,
    opacity: f32,
}

impl FadingField {
    pub fn new(world: &mut World) -> Self {
        let mut root = || {
            world
                .spawn((Transform::from_xyz(0.0, CARPET_Y, 0.0), Visibility::Hidden))
                .id()
        };
        Self {
            solid: root(),
            fading: root(),
            glass: root(),
            materials: Vec::new(),
            opacity: 0.0,
        }
    }

    pub fn add_model(&mut self, model: &Model, layers: &RenderLayers, world: &mut World) {
        let sources: Vec<_> = {
            let assets = world.resource::<Assets<StandardMaterial>>();
            model
                .materials()
                .iter()
                .map(|handle| assets.get(handle).cloned().unwrap_or_default())
                .collect()
        };
        let is_glass: Vec<bool> = sources
            .iter()
            .map(|source| source.alpha_mode == AlphaMode::Blend)
            .collect();

        let depth = world.resource_mut::<Assets<DepthOnly>>().add(DepthOnly {});
        let mut assets = world.resource_mut::<Assets<FieldMaterial>>();
        let mut add = |base: StandardMaterial, glass: bool| {
            assets.add(FieldMaterial {
                base,
                extension: Surface { glass },
            })
        };
        let solid: Vec<_> = sources
            .iter()
            .map(|source| add(source.clone(), false))
            .collect();
        self.materials = sources
            .into_iter()
            .zip(&is_glass)
            .map(|(mut source, &glass)| {
                if !glass {
                    source.alpha_mode = AlphaMode::Blend;
                    source.depth_bias = SURFACE_SORT_BIAS;
                }
                let opacity = source.base_color.alpha();
                (add(source, glass), opacity)
            })
            .collect();

        model.spawn_with(world, self.solid, layers, |material| {
            (!is_glass[material]).then(|| MeshMaterial3d(solid[material].clone()))
        });
        model.spawn_with(world, self.fading, layers, |material| {
            (!is_glass[material]).then(|| MeshMaterial3d(depth.clone()))
        });
        for (root, glass) in [(self.fading, false), (self.glass, true)] {
            model.spawn_with(world, root, layers, |material| {
                (is_glass[material] == glass)
                    .then(|| MeshMaterial3d(self.materials[material].0.clone()))
            });
        }
    }

    /// `warm_up` draws everything, so that no pipeline is compiled in the middle of a fade.
    pub fn set_opacity(&mut self, opacity: f32, warm_up: bool, world: &mut World) {
        let before = std::mem::replace(&mut self.opacity, opacity);
        let translucent = |opacity: f32| opacity > 0.0 && opacity < 1.0;
        // A mesh may miss the first frame it is made visible in, so the two versions of the solid
        // surfaces overlap for one frame whenever one takes over from the other.
        let solid = opacity == 1.0 || (before == 1.0 && opacity > 0.0);
        let fading = translucent(opacity) || (translucent(before) && opacity > 0.0);
        for (root, visible) in [
            (self.solid, solid),
            (self.fading, fading),
            (self.glass, opacity > 0.0),
        ] {
            let visibility = if visible || warm_up {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
            if world.get(root) != Some(&visibility) {
                world.entity_mut(root).insert(visibility);
            }
        }
        if opacity == before && !warm_up {
            return;
        }
        let mut assets = world.resource_mut::<Assets<FieldMaterial>>();
        for (handle, own) in &self.materials {
            if let Some(mut material) = assets.get_mut(handle) {
                material.base.base_color.set_alpha(own * opacity);
            }
        }
    }
}
