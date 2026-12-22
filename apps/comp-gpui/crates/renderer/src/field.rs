//! The field of the heads-up scene: the floor and the structures on it, in the light baked for
//! them.
//! It fades out as one solid image when the robot parks, and structures that block the view fade
//! on their own. Plain alpha blending would show every hidden face of the CAD through the ones in
//! front of it, so whatever is translucent has its depth drawn first and then only its front
//! surface blended over what is behind.

use bevy::asset::{RenderAssetUsages, uuid_handle};
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::image::ImageSampler;
use bevy::mesh::{MeshTag, MeshVertexBufferLayoutRef};
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, ColorWrites, Extent3d, RenderPipelineDescriptor, SpecializedMeshPipelineError,
    TextureDimension, TextureFormat,
};
use bevy::shader::{Shader, ShaderRef};

use crate::field_parts::{ATTRIBUTE_NORMAL, ATTRIBUTE_TINT, FieldParts, Kind, Part, Piece};
use crate::look::{
    CARPET_Y, DEPTH_SORT_BIAS, FOOTPRINT_SORT_BIAS, GHOST_DEPTH_SORT_BIAS, GHOST_SURFACE_SORT_BIAS,
    ROBOT_SHADOW_SORT_BIAS, SURFACE_SORT_BIAS,
};
use crate::sight::{Obstacle, Presence, Sight};

const SHADER: Handle<Shader> = uuid_handle!("0b9d4c52-7c1e-4a0c-8d0e-52b7f3a9e6d4");
const LOOK: Handle<Shader> = uuid_handle!("5f0f8f2b-6a0d-4b0e-a3a5-3d1f2c8b7e10");

const FLOOR_M: f32 = 120.0;
const ROBOT_SHADOW_M: f32 = 2.6;
/// Enough that it bends over the ridge of a bump.
const ROBOT_SHADOW_CUTS: u32 = 79;
const FOOTPRINT_X_M: (f32, f32) = (3.05, 4.24);
const FOOTPRINT_Z_M: f32 = 1.17;
const FOOTPRINT_LIFT_M: f32 = 0.003;
const HUB_MARGIN_M: f32 = 3.4;
/// Parked, the robot keeps its shadow without the field, which grounds it on the background.
const PARKED_SHADOW: f32 = 0.8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Shape {
    Floor,
    Structure,
    Footprint,
    RobotShadow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Pass {
    Solid,
    /// Under the path, for when all of the field fades.
    Depth,
    Surface,
    /// Over the path, for a structure that fades on its own.
    GhostDepth,
    GhostSurface,
    Glass,
}

impl Pass {
    const ALL: [Self; 6] = [
        Self::Solid,
        Self::Depth,
        Self::Surface,
        Self::GhostDepth,
        Self::GhostSurface,
        Self::Glass,
    ];
}

#[derive(Asset, AsBindGroup, TypePath, Clone, Debug)]
#[bind_group_data(FieldKey)]
struct FieldMaterial {
    #[texture(0, dimension = "3d")]
    #[sampler(1)]
    light_open: Handle<Image>,
    #[texture(2, dimension = "3d")]
    light_rest: Handle<Image>,
    #[texture(3)]
    light_floor: Handle<Image>,
    key: FieldKey,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct FieldKey {
    shape: Shape,
    pass: Pass,
}

impl From<&FieldMaterial> for FieldKey {
    fn from(material: &FieldMaterial) -> Self {
        material.key
    }
}

impl Material for FieldMaterial {
    fn vertex_shader() -> ShaderRef {
        SHADER.into()
    }

    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        match self.key.pass {
            Pass::Solid => AlphaMode::Opaque,
            _ => AlphaMode::Blend,
        }
    }

    fn depth_bias(&self) -> f32 {
        match (self.key.shape, self.key.pass) {
            (Shape::Footprint, _) => FOOTPRINT_SORT_BIAS,
            (Shape::RobotShadow, _) => ROBOT_SHADOW_SORT_BIAS,
            (_, Pass::Depth) => DEPTH_SORT_BIAS,
            (_, Pass::Surface) => SURFACE_SORT_BIAS,
            (_, Pass::GhostDepth) => GHOST_DEPTH_SORT_BIAS,
            (_, Pass::GhostSurface) => GHOST_SURFACE_SORT_BIAS,
            (_, Pass::Solid | Pass::Glass) => 0.0,
        }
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
        let FieldKey { shape, pass } = key.bind_group_data;
        let mut attributes = vec![Mesh::ATTRIBUTE_POSITION.at_shader_location(0)];
        if shape == Shape::Structure {
            attributes.push(ATTRIBUTE_NORMAL.at_shader_location(1));
            attributes.push(ATTRIBUTE_TINT.at_shader_location(2));
        }
        let vertex = &mut descriptor.vertex;
        vertex.buffers = vec![layout.0.get_layout(&attributes)?];
        vertex.entry_point = Some(match shape {
            Shape::Structure => "structure_vertex".into(),
            _ => "flat_vertex".into(),
        });
        match shape {
            Shape::Footprint => vertex.shader_defs.push("FOOTPRINT".into()),
            Shape::RobotShadow => vertex.shader_defs.push("ROBOT_SHADOW".into()),
            Shape::Floor | Shape::Structure => {}
        }
        descriptor.primitive.cull_mode = None;

        let is_depth = matches!(pass, Pass::Depth | Pass::GhostDepth);
        if let Some(fragment) = &mut descriptor.fragment {
            fragment.entry_point = Some(match shape {
                _ if is_depth => "depth_only".into(),
                Shape::Floor => "floor_fragment".into(),
                Shape::Structure => "structure_fragment".into(),
                Shape::Footprint => "footprint_fragment".into(),
                Shape::RobotShadow => "robot_shadow_fragment".into(),
            });
            if pass != Pass::Solid {
                fragment.shader_defs.push("FADING".into());
            }
            if pass == Pass::Glass {
                fragment.shader_defs.push("GLASS".into());
            }
            if is_depth {
                for target in fragment.targets.iter_mut().flatten() {
                    target.write_mask = ColorWrites::empty();
                }
            }
        }
        if is_depth && let Some(depth) = &mut descriptor.depth_stencil {
            depth.depth_write_enabled = Some(true);
            // A hair behind the true surface, so that it passes the depth test when its color
            // is drawn even if the two pipelines round differently.
            depth.bias.constant = -8;
        }
        Ok(())
    }
}

pub fn plugin(app: &mut App) {
    let mut shaders = app.world_mut().resource_mut::<Assets<Shader>>();
    for (handle, shader) in [
        (
            LOOK,
            Shader::from_wesl(include_str!("look.wesl"), "renderer/look.wesl"),
        ),
        (
            SHADER,
            Shader::from_wesl(include_str!("field.wesl"), "renderer/field.wesl"),
        ),
    ] {
        shaders
            .insert(handle.id(), shader)
            .expect("a fixed shader id is always free");
    }
    app.add_plugins(MaterialPlugin::<FieldMaterial>::default());
}

/// The grid of `field-light.png`, as in the bake that writes it, `examples/bake_field_light.rs`,
/// and in `field.wesl`.
const LIGHT_CELLS: UVec3 = UVec3::new(232, 39, 111);
const LIGHT_LOW: Vec3 = Vec3::new(-9.28, 0.0, -4.44);
const LIGHT_HIGH: Vec3 = Vec3::new(9.28, 3.12, 4.44);
/// The least light on the carpet, as in `field.wesl`, which the robot keeps too.
const FLOOR_OPEN_POWER: f32 = 2.0;
const FLOOR_OPEN_LEAST: f32 = 0.5;
const FLOOR_KEY_LEAST: f32 = 0.3;

struct Light {
    open: Handle<Image>,
    rest: Handle<Image>,
    floor: Handle<Image>,
    volume: Vec<u8>,
}

impl Light {
    fn new(world: &mut World) -> Self {
        let (_, _, volume) = read_png(include_bytes!("../assets/field-light.png"));
        let (half, cells) = (volume.len() / 2, LIGHT_CELLS);
        let extent = Extent3d {
            width: cells.x,
            height: cells.z,
            depth_or_array_layers: cells.y,
        };
        let (width, height, floor) = read_png(include_bytes!("../assets/field-light-floor.png"));
        let floor_extent = Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let mut images = world.resource_mut::<Assets<Image>>();
        let mut add = |extent, dimension, data: Vec<u8>, format| {
            let mut image = Image::new(
                extent,
                dimension,
                data,
                format,
                RenderAssetUsages::RENDER_WORLD,
            );
            image.sampler = ImageSampler::linear();
            images.add(image)
        };
        Self {
            open: add(
                extent,
                TextureDimension::D3,
                volume[..half].to_vec(),
                TextureFormat::Rgba8Unorm,
            ),
            rest: add(
                extent,
                TextureDimension::D3,
                volume[half..].to_vec(),
                TextureFormat::Rgba8Unorm,
            ),
            floor: add(
                floor_extent,
                TextureDimension::D2,
                floor,
                TextureFormat::Rg8Unorm,
            ),
            volume,
        }
    }

    /// How open to the sky a place in the scene's world is, and how much key light reaches it,
    /// with the carpet's least light.
    fn at(&self, place: Vec3) -> [f32; 2] {
        let cell = (place - Vec3::Y * CARPET_Y - LIGHT_LOW) / (LIGHT_HIGH - LIGHT_LOW)
            * LIGHT_CELLS.as_vec3()
            - 0.5;
        let low = cell.floor();
        let share = cell - low;
        let half = self.volume.len() / 2;
        let mut sum = [0.0; 2];
        for corner in 0..8u32 {
            let step = UVec3::new(corner & 1, corner >> 1 & 1, corner >> 2 & 1);
            let at = (low + step.as_vec3()).clamp(Vec3::ZERO, (LIGHT_CELLS - 1).as_vec3());
            let weight =
                Vec3::select(step.cmpeq(UVec3::ZERO), 1.0 - share, share).element_product();
            let at = at.as_uvec3();
            let index = 4 * ((at.y * LIGHT_CELLS.z + at.z) * LIGHT_CELLS.x + at.x) as usize;
            sum[0] += weight * f32::from(self.volume[index + 2]) / 255.0;
            sum[1] += weight * f32::from(self.volume[half + index + 2]) / 255.0;
        }
        let open = FLOOR_OPEN_LEAST + (1.0 - FLOOR_OPEN_LEAST) * sum[0].powf(FLOOR_OPEN_POWER);
        let key = FLOOR_KEY_LEAST + (1.0 - FLOOR_KEY_LEAST) * sum[1];
        [open, key]
    }

    fn material(&self, shape: Shape, pass: Pass) -> FieldMaterial {
        FieldMaterial {
            light_open: self.open.clone(),
            light_rest: self.rest.clone(),
            light_floor: self.floor.clone(),
            key: FieldKey { shape, pass },
        }
    }
}

fn read_png(png: &[u8]) -> (u32, u32, Vec<u8>) {
    let mut reader = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .expect("the built-in image is valid");
    let mut data = vec![0; reader.output_buffer_size().expect("a small image")];
    let info = reader
        .next_frame(&mut data)
        .expect("the built-in image is valid");
    data.truncate(info.buffer_size());
    (info.width, info.height, data)
}

struct Layers {
    passes: Vec<(Pass, Entity)>,
    shown: Vec<Pass>,
    opacity: f32,
}

impl Layers {
    /// `opacity` is that of the whole field, `own` of this part alone.
    fn show(&mut self, opacity: f32, own: f32, warm_up: bool, world: &mut World) {
        let total = opacity * own;
        let wanted: &[Pass] = if total <= 0.0 {
            &[]
        } else if own < 1.0 {
            &[Pass::GhostDepth, Pass::GhostSurface, Pass::Glass]
        } else if opacity < 1.0 {
            &[Pass::Depth, Pass::Surface, Pass::Glass]
        } else {
            &[Pass::Solid, Pass::Glass]
        };
        // A mesh may miss the first frame it is made visible in, so two ways of drawing the same
        // thing overlap for one frame whenever one takes over from the other.
        let before = std::mem::replace(&mut self.shown, wanted.to_vec());
        for &(pass, entity) in &self.passes {
            let visible = wanted.contains(&pass) || (total > 0.0 && before.contains(&pass));
            set_visible(entity, visible || warm_up, world);
        }
        if self.opacity != total {
            self.opacity = total;
            for &(_, entity) in &self.passes {
                set_opacity(entity, total, world);
            }
        }
    }
}

fn set_visible(entity: Entity, visible: bool, world: &mut World) {
    let visibility = if visible {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };
    if world.get(entity) != Some(&visibility) {
        world.entity_mut(entity).insert(visibility);
    }
}

fn set_opacity(entity: Entity, opacity: f32, world: &mut World) {
    let tag = MeshTag::new(opacity.to_bits());
    if world.get(entity) != Some(&tag) {
        world.entity_mut(entity).insert(tag);
    }
}

struct Standing {
    obstacle: Obstacle,
    presence: Presence,
    layers: Layers,
    footprint: Option<Entity>,
}

pub struct Field {
    render_layers: RenderLayers,
    light: Light,
    floor: Layers,
    robot_shadow: Entity,
    rest: Vec<Layers>,
    structures: Vec<Standing>,
}

impl Field {
    pub fn new(robot: Entity, render_layers: &RenderLayers, world: &mut World) -> Self {
        let light = Light::new(world);
        let mut field = Self {
            render_layers: render_layers.clone(),
            light,
            floor: Layers {
                passes: Vec::new(),
                shown: Vec::new(),
                opacity: 0.0,
            },
            robot_shadow: Entity::PLACEHOLDER,
            rest: Vec::new(),
            structures: Vec::new(),
        };
        let floor = square(Vec2::splat(FLOOR_M), 0, world);
        let carpet = Transform::from_xyz(0.0, CARPET_Y, 0.0);
        field.floor.passes = [Pass::Solid, Pass::Depth, Pass::Surface]
            .map(|pass| {
                let shape = Shape::Floor;
                (pass, field.spawn(&floor, shape, pass, carpet, world))
            })
            .to_vec();
        let shadow = square(Vec2::splat(ROBOT_SHADOW_M), ROBOT_SHADOW_CUTS, world);
        field.robot_shadow = field.spawn(
            &shadow,
            Shape::RobotShadow,
            Pass::Surface,
            Transform::default(),
            world,
        );
        world.entity_mut(field.robot_shadow).insert(ChildOf(robot));
        field
    }

    fn spawn(
        &self,
        mesh: &Handle<Mesh>,
        shape: Shape,
        pass: Pass,
        transform: Transform,
        world: &mut World,
    ) -> Entity {
        let material = self.light.material(shape, pass);
        let material = world.resource_mut::<Assets<FieldMaterial>>().add(material);
        world
            .spawn((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(material),
                MeshTag::new(0),
                transform,
                Visibility::Hidden,
                NoFrustumCulling,
                self.render_layers.clone(),
            ))
            .id()
    }

    pub fn add_model(&mut self, parts: FieldParts, world: &mut World) {
        let materials = Pass::ALL.map(|pass| {
            let material = self.light.material(Shape::Structure, pass);
            let handle = world.resource_mut::<Assets<FieldMaterial>>().add(material);
            (pass, handle)
        });
        let layers = |part: Part, world: &mut World| {
            let mut passes = Vec::new();
            let mut add = |piece: Option<Piece>, is_glass: bool, world: &mut World| {
                let Some(Piece { mesh, aabb }) = piece else {
                    return;
                };
                let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
                for (pass, material) in &materials {
                    if (*pass == Pass::Glass) == is_glass {
                        let entity = self.spawn_piece(&mesh, aabb, material, world);
                        passes.push((*pass, entity));
                    }
                }
            };
            add(part.solid, false, world);
            add(part.glass, true, world);
            Layers {
                passes,
                shown: Vec::new(),
                opacity: 0.0,
            }
        };
        let rest = parts
            .rest
            .into_iter()
            .map(|part| layers(part, world))
            .collect();
        let structures: Vec<_> = parts
            .structures
            .into_iter()
            .map(|structure| {
                let layers = layers(structure.part, world);
                (structure.kind, structure.low, structure.high, layers)
            })
            .collect();
        self.rest = rest;
        self.structures = structures
            .into_iter()
            .map(|(kind, low, high, layers)| {
                let footprint = (kind == Kind::Hub).then(|| {
                    let (near, far) = FOOTPRINT_X_M;
                    let mesh = square(Vec2::new(far - near, FOOTPRINT_Z_M), 0, world);
                    let middle = low.midpoint(high).x.signum() * (near + far) / 2.0;
                    let place = Transform::from_xyz(middle, CARPET_Y + FOOTPRINT_LIFT_M, 0.0);
                    self.spawn(&mesh, Shape::Footprint, Pass::Surface, place, world)
                });
                let carpet = Vec3::Y * CARPET_Y;
                Standing {
                    obstacle: Obstacle {
                        low: low + carpet,
                        high: high + carpet,
                        margin_when_near: match kind {
                            Kind::Hub => HUB_MARGIN_M,
                            _ => 0.0,
                        },
                    },
                    presence: Presence::default(),
                    layers,
                    footprint,
                }
            })
            .collect();
    }

    fn spawn_piece(
        &self,
        mesh: &Handle<Mesh>,
        aabb: Aabb,
        material: &Handle<FieldMaterial>,
        world: &mut World,
    ) -> Entity {
        world
            .spawn((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(material.clone()),
                MeshTag::new(0),
                Transform::from_xyz(0.0, CARPET_Y, 0.0),
                Visibility::Hidden,
                aabb,
                self.render_layers.clone(),
            ))
            .id()
    }

    /// `sight` is what the driver has to see, if anything. `warm_up` draws everything, so that
    /// no pipeline is compiled in the middle of a fade. The robot's shadow also fades with the
    /// robot, but not all the way with the field.
    /// How open to the sky `place` is, and how much key light reaches it.
    pub fn light_at(&self, place: Vec3) -> [f32; 2] {
        self.light.at(place)
    }

    pub fn show(
        &mut self,
        dt: f64,
        opacity: f32,
        robot_opacity: f32,
        sight: Option<&Sight>,
        warm_up: bool,
        world: &mut World,
    ) {
        self.floor.show(opacity, 1.0, warm_up, world);
        for layers in &mut self.rest {
            layers.show(opacity, 1.0, warm_up, world);
        }
        for standing in &mut self.structures {
            let presence = &mut standing.presence;
            presence.step(dt, &standing.obstacle, sight);
            standing
                .layers
                .show(opacity, presence.opacity, warm_up, world);
            if let Some(footprint) = standing.footprint {
                let footprint_opacity = opacity * presence.footprint;
                set_visible(footprint, footprint_opacity > 0.0 || warm_up, world);
                set_opacity(footprint, footprint_opacity, world);
            }
        }
        let shadow = opacity.max(PARKED_SHADOW) * robot_opacity;
        set_visible(self.robot_shadow, shadow > 0.0 || warm_up, world);
        set_opacity(self.robot_shadow, shadow, world);
    }
}

fn square(size: Vec2, cuts: u32, world: &mut World) -> Handle<Mesh> {
    let mesh = Plane3d::new(Vec3::Y, size / 2.0).mesh().subdivisions(cuts);
    let mesh = Mesh::from(mesh);
    world.resource_mut::<Assets<Mesh>>().add(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bake_the_shader_and_the_robot_read_the_same_light() {
        let bake = include_str!("../examples/bake_field_light.rs");
        let shader = include_str!("field.wesl");
        let vec = |v: Vec3| format!("({:?}, {:?}, {:?})", v.x, v.y, v.z);
        let cells = LIGHT_CELLS;
        for line in [
            format!("const LOW: Vec3 = Vec3::new{};", vec(LIGHT_LOW)),
            format!("const HIGH: Vec3 = Vec3::new{};", vec(LIGHT_HIGH)),
            format!(
                "const CELLS: UVec3 = UVec3::new({}, {}, {});",
                cells.x, cells.y, cells.z
            ),
        ] {
            assert!(bake.contains(&line), "{line}");
        }
        for line in [
            format!("const LIGHT_LOW = vec3<f32>{};", vec(LIGHT_LOW)),
            format!("const LIGHT_HIGH = vec3<f32>{};", vec(LIGHT_HIGH)),
            format!("const FLOOR_OPEN_POWER = {FLOOR_OPEN_POWER:?};"),
            format!("const FLOOR_OPEN_LEAST = {FLOOR_OPEN_LEAST:?};"),
            format!("const FLOOR_KEY_LEAST = {FLOOR_KEY_LEAST:?};"),
        ] {
            assert!(shader.contains(&line), "{line}");
        }
    }

    #[test]
    fn the_light_is_read_with_its_axes_in_order() {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>();
        let light = Light::new(app.world_mut());
        for side in [1.0, -1.0] {
            let in_a_trench = light.at(Vec3::new(3.645 * side, CARPET_Y + 0.1, 2.6 * side));
            assert!(
                in_a_trench[0] < 0.7 && in_a_trench[1] < 0.5,
                "{in_a_trench:?}"
            );
        }
        let in_the_open = light.at(Vec3::new(0.0, CARPET_Y + 0.3, 1.5));
        assert!(
            in_the_open[0] > 0.95 && in_the_open[1] > 0.95,
            "{in_the_open:?}"
        );
    }
}
