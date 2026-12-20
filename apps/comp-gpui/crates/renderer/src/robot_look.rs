//! The robot of the heads-up scene. Driving, it wears the muted look of that view; parked, the
//! plain materials of the robot view. `robot.wesl` blends the two.

use bevy::asset::uuid_handle;
use bevy::mesh::{MeshTag, MeshVertexBufferLayoutRef};
use bevy::pbr::{
    ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline,
    MeshPipelineKey,
};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError,
};
use bevy::shader::{Shader, ShaderRef};

use crate::look;
use crate::model::Model;

const SHADER: Handle<Shader> = uuid_handle!("c2b1a7f0-53f1-4a3e-9d57-1e0f6f7a9b46");
/// What the bumper is made of in every export of the robot.
const BUMPER_MATERIAL: &str = "Material.005";
const DRIVING_SHIFT: u32 = 24;
const DRIVING_STEPS: f32 = 127.0;
const IS_BUMPER: u32 = 1 << 31;

/// Binds nothing, but has to be bindless for the robot's materials to stay so: otherwise each of
/// them is drawn on its own, at twice the CPU time per frame.
#[derive(Asset, AsBindGroup, TypePath, Clone, Debug, Default)]
#[bindless(index_table(range(50..51), binding(100)))]
pub struct RobotLook {}

impl MaterialExtension for RobotLook {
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
        if let Some(fragment) = &mut descriptor.fragment
            && key.mesh_key.contains(MeshPipelineKey::BLEND_ALPHA)
        {
            fragment.shader_defs.push("GLASS".into());
        }
        Ok(())
    }
}

type RobotMaterial = ExtendedMaterial<StandardMaterial, RobotLook>;

pub fn plugin(app: &mut App) {
    app.world_mut()
        .resource_mut::<Assets<Shader>>()
        .insert(
            SHADER.id(),
            Shader::from_wesl(include_str!("robot.wesl"), "renderer/robot.wesl"),
        )
        .expect("a fixed shader id is always free");
    app.add_plugins(MaterialPlugin::<RobotMaterial>::default());
}

struct Part {
    entity: Entity,
    /// `None` for the bumper, which has the color of the alliance.
    color: Option<[u8; 3]>,
}

#[derive(Default)]
pub struct RobotLooks {
    root: Option<Entity>,
    parts: Vec<Part>,
    bumper: Option<(Handle<RobotMaterial>, Color)>,
    shown: Option<(u32, Option<bool>)>,
    hidden: bool,
}

impl RobotLooks {
    pub fn add_model(
        &mut self,
        model: &Model,
        parent: Entity,
        layers: &bevy::camera::visibility::RenderLayers,
        world: &mut World,
    ) {
        let materials: Vec<(Handle<RobotMaterial>, Option<[u8; 3]>)> = model
            .materials()
            .iter()
            .zip(model.material_names())
            .map(|(handle, name)| {
                let base = world
                    .resource::<Assets<StandardMaterial>>()
                    .get(handle)
                    .cloned()
                    .unwrap_or_default();
                let cad = base.base_color;
                let handle = world
                    .resource_mut::<Assets<RobotMaterial>>()
                    .add(RobotMaterial {
                        base,
                        extension: RobotLook {},
                    });
                if name.as_deref() == Some(BUMPER_MATERIAL) {
                    self.bumper = Some((handle.clone(), cad));
                    (handle, None)
                } else {
                    (handle, Some(look::robot_color(cad)))
                }
            })
            .collect();
        let parts = model.spawn_with(world, parent, layers, |material| {
            Some(MeshMaterial3d(materials[material].0.clone()))
        });
        self.parts = parts
            .into_iter()
            .map(|(entity, material)| Part {
                entity,
                color: materials[material].1,
            })
            .collect();
        self.root = Some(parent);
        self.shown = None;
    }

    pub fn is_loaded(&self) -> bool {
        self.root.is_some()
    }

    /// How far the look is from parked to driving, or `None` to hide the robot.
    pub fn show(&mut self, driving: Option<f32>, is_red: Option<bool>, world: &mut World) {
        let Some(root) = self.root else {
            return;
        };
        if self.hidden != driving.is_none() {
            self.hidden = driving.is_none();
            world.entity_mut(root).insert(if self.hidden {
                Visibility::Hidden
            } else {
                Visibility::Inherited
            });
        }
        let Some(driving) = driving else {
            return;
        };
        let steps = (driving * DRIVING_STEPS).round() as u32;
        if self.shown == Some((steps, is_red)) {
            return;
        }
        let alliance_changed = self.shown.is_none_or(|(_, before)| before != is_red);
        self.shown = Some((steps, is_red));
        for part in &self.parts {
            let [r, g, b] = part.color.unwrap_or_else(|| look::bumper_color(is_red));
            let bumper = if part.color.is_none() { IS_BUMPER } else { 0 };
            let tag = u32::from_le_bytes([r, g, b, 0]) | steps << DRIVING_SHIFT | bumper;
            world.entity_mut(part.entity).insert(MeshTag::new(tag));
        }
        if alliance_changed
            && let Some((handle, cad)) = &self.bumper
            && let Some(mut material) = world
                .resource_mut::<Assets<RobotMaterial>>()
                .get_mut(handle)
        {
            let [r, g, b] = look::bumper_color(is_red);
            material.base.base_color = match is_red {
                Some(_) => Color::srgb_u8(r, g, b),
                None => *cad,
            };
        }
    }
}
