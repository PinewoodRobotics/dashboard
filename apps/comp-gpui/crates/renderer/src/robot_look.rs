//! The robot of the heads-up scene. Driving, it wears the muted look of that view; parked, the
//! plain materials of the robot view. `robot.wesl` blends the two, and dissolves the robot while it
//! is partly shown.

use bevy::asset::uuid_handle;
use bevy::mesh::{MeshTag, MeshVertexBufferLayoutRef};
use bevy::pbr::{
    ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline,
    MeshPipelineKey,
};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, Face, RenderPipelineDescriptor, SpecializedMeshPipelineError,
};
use bevy::shader::{Shader, ShaderRef};

use crate::look;
use crate::model::Model;

const SHADER: Handle<Shader> = uuid_handle!("c2b1a7f0-53f1-4a3e-9d57-1e0f6f7a9b46");
/// What the bumper is made of in every export of the robot.
pub const BUMPER_MATERIAL: &str = "Material.005";
/// The clear sheets of the robot, and how much of what is behind each one it covers.
const POLYCARBONATE_MATERIAL: &str = "PolycarbSheet";
const POLYCARBONATE_ALPHA: f32 = 0.2;
const DRIVING_SHIFT: u32 = 24;
const DRIVING_STEPS: f32 = 127.0;
const IS_BUMPER: u32 = 1 << 31;
const OPACITY_STEPS: f32 = 255.0;
const LIGHT_STEPS: f32 = 63.0;

/// Binds nothing, but has to be bindless for the robot's materials to stay so: otherwise each of
/// them is drawn on its own, at twice the CPU time per frame.
#[derive(Asset, AsBindGroup, TypePath, Clone, Debug, Default)]
#[bind_group_data(RobotLookKey)]
#[bindless(index_table(range(50..51), binding(100)))]
pub struct RobotLook {
    is_dissolving: bool,
}

/// A shader that can discard keeps the GPU from leaving out what a nearer part covers, so the
/// whole robot is drawn with one that cannot.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct RobotLookKey {
    is_dissolving: bool,
}

impl From<&RobotLook> for RobotLookKey {
    fn from(look: &RobotLook) -> Self {
        Self {
            is_dissolving: look.is_dissolving,
        }
    }
}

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
        if let Some(fragment) = &mut descriptor.fragment {
            if key.mesh_key.contains(MeshPipelineKey::BLEND_ALPHA) {
                fragment.shader_defs.push("GLASS".into());
            } else if key.bind_group_data.is_dissolving {
                fragment.shader_defs.push("DISSOLVING".into());
            }
        }
        Ok(())
    }
}

pub type RobotMaterial = ExtendedMaterial<StandardMaterial, RobotLook>;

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
    color: [u8; 3],
    is_bumper: bool,
}

/// The alpha of an opaque material is free, so it carries how much of the robot shows. Its
/// emissive color is unused, and carries the light where the robot stands.
struct Paint {
    material: Handle<RobotMaterial>,
    alpha: f32,
    is_opaque: bool,
}

#[derive(Default)]
pub struct RobotLooks {
    root: Option<Entity>,
    parts: Vec<Part>,
    paints: Vec<Paint>,
    shown: Option<u32>,
    faded: Option<(u32, bool)>,
    light: Option<[u32; 2]>,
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
        let materials: Vec<(Handle<RobotMaterial>, [u8; 3], bool)> = model
            .materials()
            .iter()
            .zip(model.material_names())
            .map(|(handle, name)| {
                let mut base = world
                    .resource::<Assets<StandardMaterial>>()
                    .get(handle)
                    .cloned()
                    .unwrap_or_default();
                if base.alpha_mode == AlphaMode::Opaque {
                    base.base_color.set_alpha(1.0);
                }
                if name.as_deref() == Some(POLYCARBONATE_MATERIAL) {
                    base.base_color.set_alpha(POLYCARBONATE_ALPHA);
                    // Only its near side, so that each sheet counts once in whichever order its
                    // triangles come.
                    base.cull_mode = Some(Face::Back);
                }
                let is_bumper = name.as_deref() == Some(BUMPER_MATERIAL);
                let color = if is_bumper {
                    let [r, g, b] = look::BUMPER;
                    base.base_color = Color::srgb_u8(r, g, b);
                    look::BUMPER
                } else {
                    look::robot_color(base.base_color)
                };
                let handle = world
                    .resource_mut::<Assets<RobotMaterial>>()
                    .add(RobotMaterial {
                        base,
                        extension: RobotLook::default(),
                    });
                (handle, color, is_bumper)
            })
            .collect();
        let parts = model.spawn_with(world, parent, layers, |material| {
            Some(MeshMaterial3d(materials[material].0.clone()))
        });
        let all = world.resource::<Assets<RobotMaterial>>();
        self.paints = materials
            .iter()
            .filter_map(|(material, _, _)| {
                let base = &all.get(material)?.base;
                Some(Paint {
                    material: material.clone(),
                    alpha: base.base_color.alpha(),
                    is_opaque: base.alpha_mode == AlphaMode::Opaque,
                })
            })
            .collect();
        self.parts = parts
            .into_iter()
            .map(|(entity, material)| Part {
                entity,
                color: materials[material].1,
                is_bumper: materials[material].2,
            })
            .collect();
        self.root = Some(parent);
        self.shown = None;
        self.faded = None;
        self.light = None;
    }

    pub fn is_loaded(&self) -> bool {
        self.root.is_some()
    }

    /// How far the look is from parked to driving, or `None` to hide the robot, how much of it
    /// shows, and how open to the sky it stands and how much key light reaches it. `warm_up` draws
    /// one part as if it dissolved, so that no pipeline is compiled when the robot first does.
    pub fn show(
        &mut self,
        driving: Option<f32>,
        opacity: f32,
        light: [f32; 2],
        warm_up: bool,
        world: &mut World,
    ) {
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
        self.fade(opacity, warm_up, world);
        self.light(light, world);
        let steps = (driving * DRIVING_STEPS).round() as u32;
        if self.shown == Some(steps) {
            return;
        }
        self.shown = Some(steps);
        for part in &self.parts {
            let [r, g, b] = part.color;
            let bumper_bit = if part.is_bumper { IS_BUMPER } else { 0 };
            let tag = u32::from_le_bytes([r, g, b, 0]) | steps << DRIVING_SHIFT | bumper_bit;
            world.entity_mut(part.entity).insert(MeshTag::new(tag));
        }
    }

    fn light(&mut self, light: [f32; 2], world: &mut World) {
        let steps = light.map(|lit| (lit.clamp(0.0, 1.0) * LIGHT_STEPS).round() as u32);
        if self.light == Some(steps) {
            return;
        }
        self.light = Some(steps);
        let [open, key] = steps.map(|step| step as f32 / LIGHT_STEPS);
        let mut materials = world.resource_mut::<Assets<RobotMaterial>>();
        for paint in &self.paints {
            if let Some(mut material) = materials.get_mut(&paint.material) {
                material.base.emissive = LinearRgba::rgb(open, key, 0.0);
            }
        }
    }

    fn fade(&mut self, opacity: f32, warm_up: bool, world: &mut World) {
        let steps = (opacity.clamp(0.0, 1.0) * OPACITY_STEPS).round() as u32;
        if self.faded == Some((steps, warm_up)) {
            return;
        }
        self.faded = Some((steps, warm_up));
        let warmed = self
            .paints
            .iter()
            .position(|paint| paint.is_opaque)
            .filter(|_| warm_up);
        let opacity = steps as f32 / OPACITY_STEPS;
        let mut materials = world.resource_mut::<Assets<RobotMaterial>>();
        for (index, paint) in self.paints.iter().enumerate() {
            if let Some(mut material) = materials.get_mut(&paint.material) {
                let alpha = if paint.is_opaque {
                    opacity
                } else {
                    paint.alpha * opacity
                };
                material.base.base_color.set_alpha(alpha);
                material.extension.is_dissolving =
                    paint.is_opaque && opacity < 1.0 || warmed == Some(index);
            }
        }
    }
}
