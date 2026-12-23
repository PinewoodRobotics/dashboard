//! The field of the heads-up scene: the floor and the structures on it, in the light baked for
//! them.
//! It fades out as one solid image when the robot parks, and a structure fades on its own as the
//! camera gets close to it, or clears where it stands in front of the robot (`sight.rs`). Where it
//! hides the robot it draws the robot's outline over itself. Plain
//! alpha blending would show every hidden face of the CAD through the ones in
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
    AsBindGroup, ColorWrites, Extent3d, RenderPipelineDescriptor, ShaderType,
    SpecializedMeshPipelineError, TextureDimension, TextureFormat,
};
use bevy::shader::{Shader, ShaderRef};

use crate::field_parts::{ATTRIBUTE_NORMAL, ATTRIBUTE_TINT, FieldParts, Part, Piece};
use crate::field_places::Kind;
use crate::look::{
    CARPET_Y, DEPTH_SORT_BIAS, FOOTPRINT_SORT_BIAS, GHOST_DEPTH_SORT_BIAS, GHOST_SURFACE_SORT_BIAS,
    GLASS_DEPTH_SORT_BIAS, PARKED_GROUND_SORT_BIAS, ROBOT_SHADOW_SORT_BIAS, SURFACE_SORT_BIAS,
};
use crate::sight::{Obstacle, Outline, Presence, RobotBox, Sight};

const SHADER: Handle<Shader> = uuid_handle!("0b9d4c52-7c1e-4a0c-8d0e-52b7f3a9e6d4");
const LOOK: Handle<Shader> = uuid_handle!("5f0f8f2b-6a0d-4b0e-a3a5-3d1f2c8b7e10");

const FLOOR_M: f32 = 120.0;
const SKY_M: f32 = 150.0;
const ROBOT_SHADOW_M: f32 = 2.6;
const PARKED_GROUND_M: f32 = 4.0;
/// Enough that it bends over the ridge of a bump.
const ROBOT_SHADOW_CUTS: u32 = 79;
const FOOTPRINT_X_M: (f32, f32) = (3.05, 4.24);
const FOOTPRINT_Z_M: f32 = 1.17;
const FOOTPRINT_LIFT_M: f32 = 0.003;
/// Parked, the robot keeps its shadow without the field, which grounds it on the background.
const PARKED_SHADOW: f32 = 0.8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Shape {
    Sky,
    Floor,
    Structure,
    Footprint,
    RobotShadow,
    ParkedGround,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Pass {
    Solid,
    /// Under the path, for when all of the field fades.
    Depth,
    Surface,
    /// Over the path, for a structure that fades on its own or clears in places.
    GhostDepth,
    GhostSurface,
    GlassDepth,
    Glass,
}

impl Pass {
    const ALL: [Self; 7] = [
        Self::Solid,
        Self::Depth,
        Self::Surface,
        Self::GhostDepth,
        Self::GhostSurface,
        Self::GlassDepth,
        Self::Glass,
    ];

    fn is_glass(self) -> bool {
        matches!(self, Self::GlassDepth | Self::Glass)
    }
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
    #[texture(4)]
    light_caster: Handle<Image>,
    #[uniform(5)]
    state: FieldState,
    key: FieldKey,
}

#[derive(Clone, Copy, Debug, PartialEq, ShaderType)]
struct FieldState {
    /// World x and z, and how much the carpet around the robot is lit by it.
    robot: Vec4,
    shown: [Vec4; 3],
    /// The middle of the robot's box and its yaw, then half its size.
    robot_box: [Vec4; 2],
    /// The middle of the robot's outline and how much it shows, the rotation from its frame to the
    /// world, and half its size.
    outline: [Vec4; 3],
}

impl Default for FieldState {
    fn default() -> Self {
        Self {
            robot: Vec4::ZERO,
            shown: [Vec4::ONE; 3],
            robot_box: [Vec4::ZERO; 2],
            outline: [Vec4::ZERO; 3],
        }
    }
}

fn robot_box_uniform(robot: &RobotBox) -> [Vec4; 2] {
    let step = |v: f32| (v * 200.0).round() / 200.0;
    [
        robot.middle.map(step).extend(step(robot.yaw)),
        robot.half.extend(0.0),
    ]
}

fn outline_uniform(outline: Option<&Outline>) -> [Vec4; 3] {
    let Some(outline) = outline.filter(|outline| outline.opacity > 0.0) else {
        return [Vec4::ZERO; 3];
    };
    let step = |v: f32| (v * 400.0).round() / 400.0;
    let rotation = Vec4::from(outline.rotation).map(|c| (c * 4096.0).round() / 4096.0);
    let opacity = (outline.opacity.clamp(0.0, 1.0) * 64.0).round() / 64.0;
    [
        outline.middle.map(step).extend(opacity),
        rotation,
        outline.half.extend(0.0).extend(0.0),
    ]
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
            (Shape::ParkedGround, _) => PARKED_GROUND_SORT_BIAS,
            (_, Pass::Depth) => DEPTH_SORT_BIAS,
            (_, Pass::Surface) => SURFACE_SORT_BIAS,
            (_, Pass::GhostDepth) => GHOST_DEPTH_SORT_BIAS,
            (_, Pass::GhostSurface) => GHOST_SURFACE_SORT_BIAS,
            (_, Pass::GlassDepth) => GLASS_DEPTH_SORT_BIAS,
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
            Shape::RobotShadow | Shape::ParkedGround => {
                vertex.shader_defs.push("ROBOT_SHADOW".into());
            }
            Shape::Sky | Shape::Floor | Shape::Structure => {}
        }
        descriptor.primitive.cull_mode = None;

        let is_depth = matches!(pass, Pass::Depth | Pass::GhostDepth | Pass::GlassDepth);
        if let Some(fragment) = &mut descriptor.fragment {
            fragment.entry_point = Some(match shape {
                _ if is_depth => "depth_only".into(),
                Shape::Sky => "sky_fragment".into(),
                Shape::Floor => "floor_fragment".into(),
                Shape::Structure => "structure_fragment".into(),
                Shape::Footprint => "footprint_fragment".into(),
                Shape::RobotShadow => "robot_shadow_fragment".into(),
                Shape::ParkedGround => "parked_ground_fragment".into(),
            });
            if pass != Pass::Solid {
                fragment.shader_defs.push("FADING".into());
            }
            if pass == Pass::Glass {
                fragment.shader_defs.push("GLASS".into());
            }
            if pass == Pass::GhostSurface {
                fragment.shader_defs.push("GHOST".into());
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
const FLOOR_OPEN_POWER: f32 = 1.6;
const FLOOR_OPEN_LEAST: f32 = 0.35;
const FLOOR_KEY_LEAST: f32 = 0.2;

struct Light {
    open: Handle<Image>,
    rest: Handle<Image>,
    floor: Handle<Image>,
    caster: Handle<Image>,
    floor_size: UVec2,
    floor_light: Vec<u8>,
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
        let (width, height, floor_light) =
            read_png(include_bytes!("../assets/field-light-floor.png"));
        let (_, _, floor_caster) =
            read_png(include_bytes!("../assets/field-light-floor-caster.png"));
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
                floor_light.clone(),
                TextureFormat::Rgba8Unorm,
            ),
            caster: add(
                floor_extent,
                TextureDimension::D2,
                floor_caster,
                TextureFormat::R8Unorm,
            ),
            floor_size: UVec2::new(width, height),
            floor_light,
        }
    }

    /// With every structure in place, whether it shows or not: the robot stays in the shade of a
    /// trench that has faded for the camera.
    fn at(&self, place: Vec3) -> [f32; 2] {
        let low = Vec2::new(LIGHT_LOW.x, LIGHT_LOW.z);
        let high = Vec2::new(LIGHT_HIGH.x, LIGHT_HIGH.z);
        let size = self.floor_size.as_vec2();
        let texel = (Vec2::new(place.x, place.z) - low) / (high - low) * size;
        let at = texel.clamp(Vec2::ZERO, size - 1.0).as_uvec2();
        let index = (at.y * self.floor_size.x + at.x) as usize;
        let [open, key] = [0, 1].map(|i| f32::from(self.floor_light[4 * index + i]) / 255.0);
        let open = FLOOR_OPEN_LEAST + (1.0 - FLOOR_OPEN_LEAST) * open.powf(FLOOR_OPEN_POWER);
        let key = FLOOR_KEY_LEAST + (1.0 - FLOOR_KEY_LEAST) * key;
        [open, key]
    }

    fn material(&self, shape: Shape, pass: Pass) -> FieldMaterial {
        FieldMaterial {
            light_open: self.open.clone(),
            light_rest: self.rest.clone(),
            light_floor: self.floor.clone(),
            light_caster: self.caster.clone(),
            state: FieldState::default(),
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

#[derive(Default)]
struct Layers {
    passes: Vec<(Pass, Entity)>,
    shown: Vec<Pass>,
    opacity: f32,
    clear: f32,
}

impl Layers {
    /// `opacity` is that of the whole field, `own` of this part alone, and `clear` how much it
    /// clears where it covers the robot, if it may.
    fn show(
        &mut self,
        opacity: f32,
        own: f32,
        clear: Option<f32>,
        warm_up: bool,
        world: &mut World,
    ) {
        let total = opacity * own;
        let wanted: &[Pass] = if total <= 0.0 {
            &[]
        } else if own < 1.0 || clear.is_some() {
            &[
                Pass::GhostDepth,
                Pass::GhostSurface,
                Pass::GlassDepth,
                Pass::Glass,
            ]
        } else if opacity < 1.0 {
            &[Pass::Depth, Pass::Surface, Pass::GlassDepth, Pass::Glass]
        } else {
            &[Pass::Solid, Pass::GlassDepth, Pass::Glass]
        };
        // A mesh may miss the first frame it is made visible in, so two ways of drawing the same
        // thing overlap for one frame whenever one takes over from the other.
        let before = std::mem::replace(&mut self.shown, wanted.to_vec());
        for &(pass, entity) in &self.passes {
            let visible = wanted.contains(&pass) || (total > 0.0 && before.contains(&pass));
            set_visible(entity, visible || warm_up, world);
        }
        let clear = clear.unwrap_or(0.0);
        if (self.opacity, self.clear) != (total, clear) {
            (self.opacity, self.clear) = (total, clear);
            for &(_, entity) in &self.passes {
                set_tag(entity, total, clear, world);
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
    set_tag(entity, opacity, 0.0, world);
}

/// As `field.wesl` reads it: the opacity in the low 16 bits, how much it clears in the high.
fn set_tag(entity: Entity, opacity: f32, clear: f32, world: &mut World) {
    let [opacity, clear] = [opacity, clear].map(|v| (v.clamp(0.0, 1.0) * 65535.0).round() as u32);
    let tag = MeshTag::new(opacity | clear << 16);
    if world.get(entity) != Some(&tag) {
        world.entity_mut(entity).insert(tag);
    }
}

struct Standing {
    place: usize,
    obstacle: Obstacle,
    presence: Presence,
    layers: Layers,
    footprint: Option<Entity>,
}

pub struct Field {
    render_layers: RenderLayers,
    light: Light,
    state: FieldState,
    structure_state: FieldState,
    floors: Vec<Handle<FieldMaterial>>,
    /// Their tape does not take the robot's light, so they change only as structures fade and as
    /// the robot moves.
    structure_materials: Vec<Handle<FieldMaterial>>,
    floor: Layers,
    robot_shadow: Entity,
    parked_ground: Entity,
    rest: Vec<Layers>,
    structures: Vec<Standing>,
}

impl Field {
    pub fn new(robot: Entity, render_layers: &RenderLayers, world: &mut World) -> Self {
        let light = Light::new(world);
        let mut field = Self {
            render_layers: render_layers.clone(),
            light,
            state: FieldState::default(),
            structure_state: FieldState::default(),
            floors: Vec::new(),
            structure_materials: Vec::new(),
            floor: Layers::default(),
            robot_shadow: Entity::PLACEHOLDER,
            parked_ground: Entity::PLACEHOLDER,
            rest: Vec::new(),
            structures: Vec::new(),
        };
        let sky = Sphere::new(SKY_M).mesh().uv(32, 16);
        let sky = world.resource_mut::<Assets<Mesh>>().add(sky);
        let sky = field.spawn(&sky, Shape::Sky, Pass::Solid, Transform::default(), world);
        world.entity_mut(sky).insert(Visibility::Inherited);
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
        let ground = square(Vec2::splat(PARKED_GROUND_M), 0, world);
        field.parked_ground = field.spawn(
            &ground,
            Shape::ParkedGround,
            Pass::Surface,
            Transform::default(),
            world,
        );
        world.entity_mut(field.parked_ground).insert(ChildOf(robot));
        field
    }

    fn spawn(
        &mut self,
        mesh: &Handle<Mesh>,
        shape: Shape,
        pass: Pass,
        transform: Transform,
        world: &mut World,
    ) -> Entity {
        let material = self.light.material(shape, pass);
        let material = world.resource_mut::<Assets<FieldMaterial>>().add(material);
        if shape == Shape::Floor {
            self.floors.push(material.clone());
        }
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
        self.structure_materials
            .extend(materials.iter().map(|(_, handle)| handle.clone()));
        let layers = |part: Part, world: &mut World| {
            let mut passes = Vec::new();
            let mut add = |piece: Option<Piece>, is_glass: bool, world: &mut World| {
                let Some(Piece { mesh, aabb }) = piece else {
                    return;
                };
                let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
                for (pass, material) in &materials {
                    if pass.is_glass() == is_glass {
                        let entity = self.spawn_piece(&mesh, aabb, material, world);
                        passes.push((*pass, entity));
                    }
                }
            };
            add(part.solid, false, world);
            add(part.glass, true, world);
            Layers {
                passes,
                ..Layers::default()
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
                let (place, kind) = (structure.place, structure.kind);
                (place, kind, structure.low, structure.high, layers)
            })
            .collect();
        self.rest = rest;
        self.structures = structures
            .into_iter()
            .map(|(place, kind, low, high, layers)| {
                let footprint = (kind == Kind::Hub).then(|| {
                    let (near, far) = FOOTPRINT_X_M;
                    let mesh = square(Vec2::new(far - near, FOOTPRINT_Z_M), 0, world);
                    let middle = low.midpoint(high).x.signum() * (near + far) / 2.0;
                    let place = Transform::from_xyz(middle, CARPET_Y + FOOTPRINT_LIFT_M, 0.0);
                    self.spawn(&mesh, Shape::Footprint, Pass::Surface, place, world)
                });
                let carpet = Vec3::Y * CARPET_Y;
                Standing {
                    place,
                    obstacle: Obstacle {
                        low: low + carpet,
                        high: high + carpet,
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

    /// How open to the sky the carpet under `place` is, and how much key light reaches it.
    pub fn light_at(&self, place: Vec3) -> [f32; 2] {
        self.light.at(place)
    }

    /// `robot` is where the robot stands on the field, if it does. `sight` is what the driver has
    /// to see, if anything, and `outline` the robot's outline to draw where the field hides it.
    /// `warm_up` draws everything, so that no pipeline is compiled in the middle of a fade. The
    /// robot's shadow also fades with the robot, but not all the way with the field.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        opacity: f32,
        robot: Option<Vec3>,
        robot_opacity: f32,
        sight: Option<&Sight>,
        outline: Option<&Outline>,
        warm_up: bool,
        world: &mut World,
    ) {
        let mut state = FieldState {
            robot_box: sight.map_or(self.state.robot_box, |sight| {
                robot_box_uniform(&sight.robot)
            }),
            outline: outline_uniform(outline),
            ..FieldState::default()
        };
        self.floor.show(opacity, 1.0, None, warm_up, world);
        for layers in &mut self.rest {
            layers.show(opacity, 1.0, None, warm_up, world);
        }
        for standing in &mut self.structures {
            let presence = &mut standing.presence;
            presence.step(&standing.obstacle, sight);
            let clear = presence.may_clear().then_some(presence.clear);
            standing
                .layers
                .show(opacity, presence.opacity, clear, warm_up, world);
            state.shown[standing.place / 4][standing.place % 4] = presence.opacity;
            if let Some(footprint) = standing.footprint {
                let footprint_opacity = opacity * presence.footprint;
                set_visible(footprint, footprint_opacity > 0.0 || warm_up, world);
                set_opacity(footprint, footprint_opacity, world);
            }
        }
        let shadow = opacity.max(PARKED_SHADOW) * robot_opacity;
        set_visible(self.robot_shadow, shadow > 0.0 || warm_up, world);
        set_opacity(self.robot_shadow, shadow, world);
        let ground = (1.0 - opacity) * robot_opacity;
        set_visible(self.parked_ground, ground > 0.0 || warm_up, world);
        set_opacity(self.parked_ground, ground, world);

        if let Some(robot) = robot {
            let step = |v: f32| (v * 100.0).round() / 100.0;
            let lit = (robot_opacity * 64.0).round() / 64.0;
            state.robot = Vec4::new(step(robot.x), step(robot.z), lit, 0.0);
        }
        let mut materials = world.resource_mut::<Assets<FieldMaterial>>();
        if state != self.state {
            self.state = state;
            for handle in &self.floors {
                if let Some(mut material) = materials.get_mut(handle) {
                    material.state = state;
                }
            }
        }
        let without_robot = FieldState {
            robot: Vec4::ZERO,
            ..state
        };
        if without_robot != self.structure_state {
            self.structure_state = without_robot;
            for handle in &self.structure_materials {
                if let Some(mut material) = materials.get_mut(handle) {
                    material.state = without_robot;
                }
            }
        }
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
    fn a_structure_clears_at_the_robot_where_it_stopped() {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<FieldMaterial>>();
        let world = app.world_mut();
        let robot = world.spawn_empty().id();
        let mut field = Field::new(robot, &RenderLayers::default(), world);
        let material = field.light.material(Shape::Structure, Pass::GhostSurface);
        let material = world.resource_mut::<Assets<FieldMaterial>>().add(material);
        field.structure_materials.push(material.clone());
        field.structures.push(Standing {
            place: 0,
            obstacle: Obstacle {
                low: Vec3::new(-0.6, 0.0, -0.6),
                high: Vec3::new(0.6, 1.8, 0.6),
            },
            presence: Presence::default(),
            layers: Layers::default(),
            footprint: None,
        });
        let robot_at = |x: f32| RobotBox {
            middle: Vec3::new(x, 0.27, 0.0),
            half: Vec3::new(0.44, 0.27, 0.44),
            yaw: 0.0,
        };
        let mut show = |robot: RobotBox, eye: Vec3, world: &mut World| {
            let sight = Sight { eye, robot };
            field.show(1.0, None, 1.0, Some(&sight), None, false, world);
            let presence = &field.structures[0].presence;
            (presence.opacity, presence.may_clear())
        };
        for step in 0..=40 {
            let robot = robot_at(5.0 - 0.05 * step as f32);
            let eye = robot.middle + Vec3::new(6.0, 3.5, 0.0);
            assert_eq!(show(robot, eye, world), (1.0, false));
        }
        let stopped = robot_at(3.0);
        for step in 0..=180 {
            let (sin, cos) = (step as f32).to_radians().sin_cos();
            let eye = stopped.middle + Vec3::new(6.0 * cos, 3.5, 6.0 * sin);
            let (opacity, _) = show(stopped, eye, world);
            assert_eq!(opacity, 1.0, "{step}");
        }
        let eye = stopped.middle + Vec3::new(-6.0, 3.5, 0.0);
        assert_eq!(show(stopped, eye, world), (1.0, true));
        let materials = world.resource::<Assets<FieldMaterial>>();
        let state = materials.get(&material).expect("added above").state;
        assert_eq!(state.robot_box, robot_box_uniform(&stopped));
    }

    #[test]
    fn the_robot_light_is_read_where_it_lies_in_the_shade_of_every_structure() {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>();
        let light = Light::new(app.world_mut());
        let in_trenches =
            [1.0, -1.0].map(|side| Vec3::new(3.645 * side, CARPET_Y + 0.1, 2.6 * side));
        for place in in_trenches {
            let [open, key] = light.at(place);
            assert!(open < 0.7 && key < 0.5, "{open} {key}");
        }
        let [open, key] = light.at(Vec3::new(0.0, CARPET_Y + 0.3, 1.5));
        assert!(open > 0.95 && key > 0.95, "{open} {key}");
    }
}
