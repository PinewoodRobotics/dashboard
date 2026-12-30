//! The field of the heads-up scene: the floor and the structures on it, in the light baked for
//! them.
//! It fades out as one solid image when the robot parks. A structure other than a trench turns
//! see-through as a whole while it hides the robot, and gives way right before the camera.
//! Whatever hides the robot draws the robot's outline over itself (`sight.rs`). Plain alpha
//! blending would show every hidden face of the CAD through the ones in front of it, so whatever
//! is translucent has its depth drawn first and then only its front surface blended over what is
//! behind.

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

use crate::field_parts::{ATTRIBUTE_NORMAL, ATTRIBUTE_TINT, FieldPart, PLACED_AT, Part, Piece};
use crate::field_places::{Kind, STRUCTURES, kind_of};
use crate::look::{
    CARPET_Y, DEPTH_SORT_BIAS, GHOST_DEPTH_SORT_BIAS, GHOST_SURFACE_SORT_BIAS,
    GLASS_DEPTH_SORT_BIAS, PARKED_GROUND_SORT_BIAS, ROBOT_SHADOW_SORT_BIAS, SURFACE_SORT_BIAS,
};
use crate::sight::{Lookout, Obstacle, Outline, Sight};

const SHADER: Handle<Shader> = uuid_handle!("0b9d4c52-7c1e-4a0c-8d0e-52b7f3a9e6d4");
const LOOK: Handle<Shader> = uuid_handle!("5f0f8f2b-6a0d-4b0e-a3a5-3d1f2c8b7e10");

const FLOOR_M: f32 = 120.0;
const SKY_M: f32 = 150.0;
const ROBOT_SHADOW_M: f32 = 2.6;
const PARKED_GROUND_M: f32 = 4.0;
const PARKED_GROUND_LIFT_M: f32 = 0.006;
/// Enough that it bends over the ridge of a bump.
const ROBOT_SHADOW_CUTS: u32 = 79;
/// Parked, the robot keeps its shadow without the field, which grounds it on the background.
const PARKED_SHADOW: f32 = 0.8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Shape {
    Sky,
    Floor,
    Structure,
    RobotShadow,
    ParkedGround,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Pass {
    Solid,
    /// Solid, with the robot's outline over it.
    Marked,
    /// Under the path, for when all of the field fades.
    Depth,
    Surface,
    /// Over the path, for a structure that fades on its own or gives way to the camera.
    GhostDepth,
    GhostSurface,
    GlassDepth,
    Glass,
}

impl Pass {
    const ALL: [Self; 8] = [
        Self::Solid,
        Self::Marked,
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

    fn is_ghost(self) -> bool {
        matches!(self, Self::GhostDepth | Self::GhostSurface)
    }

    fn is_opaque(self) -> bool {
        matches!(self, Self::Solid | Self::Marked)
    }

    fn is_outlined(self) -> bool {
        matches!(self, Self::Marked | Self::Surface | Self::GhostSurface)
    }

    fn is_depth(self) -> bool {
        matches!(self, Self::Depth | Self::GhostDepth | Self::GlassDepth)
    }
}

#[derive(Asset, AsBindGroup, TypePath, Clone, Debug)]
#[bind_group_data(FieldKey)]
pub struct FieldMaterial {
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
    /// The middle of the robot's outline and how much it shows, the rotation from its frame to the
    /// world, and half its size.
    outline: [Vec4; 3],
}

impl Default for FieldState {
    fn default() -> Self {
        Self {
            robot: Vec4::ZERO,
            shown: [Vec4::ONE; 3],
            outline: [Vec4::ZERO; 3],
        }
    }
}

fn outline_uniform(outline: Option<&Outline>, share: f32) -> [Vec4; 3] {
    let opacity = outline.map_or(0.0, |outline| outline.opacity * share);
    let opacity = (opacity.clamp(0.0, 1.0) * 64.0).round() / 64.0;
    let Some(outline) = outline.filter(|_| opacity > 0.0) else {
        return [Vec4::ZERO; 3];
    };
    let step = |v: f32| (v * 400.0).round() / 400.0;
    let rotation = Vec4::from(outline.rotation).map(|c| (c * 4096.0).round() / 4096.0);
    [
        outline.middle.map(step).extend(opacity),
        rotation,
        outline.half.extend(0.0).extend(0.0),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FieldKey {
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
        if self.key.pass.is_opaque() {
            AlphaMode::Opaque
        } else {
            AlphaMode::Blend
        }
    }

    fn depth_bias(&self) -> f32 {
        match (self.key.shape, self.key.pass) {
            (Shape::RobotShadow, _) => ROBOT_SHADOW_SORT_BIAS,
            (Shape::ParkedGround, _) => PARKED_GROUND_SORT_BIAS,
            (_, Pass::Depth) => DEPTH_SORT_BIAS,
            (_, Pass::Surface) => SURFACE_SORT_BIAS,
            (_, Pass::GhostDepth) => GHOST_DEPTH_SORT_BIAS,
            (_, Pass::GhostSurface) => GHOST_SURFACE_SORT_BIAS,
            (_, Pass::GlassDepth) => GLASS_DEPTH_SORT_BIAS,
            (_, Pass::Solid | Pass::Marked | Pass::Glass) => 0.0,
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
        if shape == Shape::RobotShadow {
            vertex.shader_defs.push("ROBOT_SHADOW".into());
        }
        descriptor.primitive.cull_mode = None;

        let is_depth = pass.is_depth();
        if let Some(fragment) = &mut descriptor.fragment {
            fragment.entry_point = Some(match shape {
                _ if is_depth => "depth_only".into(),
                Shape::Sky => "sky_fragment".into(),
                Shape::Floor => "floor_fragment".into(),
                Shape::Structure => "structure_fragment".into(),
                Shape::RobotShadow => "robot_shadow_fragment".into(),
                Shape::ParkedGround => "parked_ground_fragment".into(),
            });
            if !pass.is_opaque() {
                fragment.shader_defs.push("FADING".into());
            }
            if pass == Pass::Glass {
                fragment.shader_defs.push("GLASS".into());
            }
            if pass.is_ghost() {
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
    /// structure that has faded for the camera.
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

struct Layer {
    pass: Pass,
    entity: Entity,
    visible: bool,
}

struct Shown {
    /// The opacity of this part alone.
    own: f32,
    /// Whether some of it may give way to the camera.
    is_close: bool,
    /// Whether it may show the robot's outline.
    marked: bool,
}

impl Shown {
    const WHOLE: Self = Self {
        own: 1.0,
        is_close: false,
        marked: false,
    };
}

#[derive(Default)]
struct Layers {
    passes: Vec<Layer>,
    shown: Vec<Pass>,
    opacity: f32,
}

impl Layers {
    fn is_visible(&self, pass: Pass) -> bool {
        self.passes
            .iter()
            .any(|layer| layer.pass == pass && layer.visible)
    }

    /// `opacity` is that of the whole field.
    fn show(&mut self, opacity: f32, how: Shown, warm_up: bool, world: &mut World) {
        let Shown {
            own,
            is_close,
            marked,
        } = how;
        let total = opacity * own;
        let wanted: &[Pass] = if total <= 0.0 {
            &[]
        } else if own < 1.0 || is_close {
            &[
                Pass::GhostDepth,
                Pass::GhostSurface,
                Pass::GlassDepth,
                Pass::Glass,
            ]
        } else if opacity < 1.0 {
            &[Pass::Depth, Pass::Surface, Pass::GlassDepth, Pass::Glass]
        } else if marked {
            &[Pass::Marked, Pass::GlassDepth, Pass::Glass]
        } else {
            &[Pass::Solid, Pass::GlassDepth, Pass::Glass]
        };
        // A mesh may miss the first frame it is made visible in, so two ways of drawing the same
        // thing overlap for one frame whenever one takes over from the other.
        let before = std::mem::replace(&mut self.shown, wanted.to_vec());
        for layer in &mut self.passes {
            let Layer { pass, entity, .. } = *layer;
            let is_shown = wanted.contains(&pass) || (total > 0.0 && before.contains(&pass));
            layer.visible = is_shown || warm_up;
            set_visible(entity, layer.visible, world);
        }
        if self.opacity != total {
            self.opacity = total;
            for layer in &self.passes {
                set_opacity(layer.entity, total, world);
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

/// As `field.wesl` reads it: the opacity in the low 16 bits, and in the high how far the robot's
/// shadow follows the bumps up.
fn set_tag(entity: Entity, opacity: f32, other: f32, world: &mut World) {
    let [opacity, other] = [opacity, other].map(|v| (v.clamp(0.0, 1.0) * 65535.0).round() as u32);
    let tag = MeshTag::new(opacity | other << 16);
    if world.get(entity) != Some(&tag) {
        world.entity_mut(entity).insert(tag);
    }
}

struct Paint {
    pass: Pass,
    handle: Handle<FieldMaterial>,
    state: FieldState,
}

impl Paint {
    fn takes_state(&self) -> bool {
        !self.pass.is_depth() && !self.pass.is_glass()
    }

    /// Every write has the renderer prepare the material again, so this keeps to what changed.
    fn set(&mut self, state: FieldState, materials: &mut Mut<Assets<FieldMaterial>>) {
        if self.state != state
            && let Some(mut material) = materials.get_mut(&self.handle)
        {
            self.state = state;
            material.state = state;
        }
    }
}

struct Standing {
    place: usize,
    layers: Layers,
}

pub struct Field {
    render_layers: RenderLayers,
    light: Light,
    floors: Vec<Paint>,
    /// Of all that stands on the field. The tape in there does not take the robot's light.
    paints: Vec<Paint>,
    floor: Layers,
    robot_shadow: Entity,
    parked_ground: Entity,
    standing: Vec<Standing>,
    /// Watches `standing`, in the same order.
    lookout: Lookout,
}

impl Field {
    pub fn new(robot: Entity, render_layers: &RenderLayers, world: &mut World) -> Self {
        let light = Light::new(world);
        let mut field = Self {
            render_layers: render_layers.clone(),
            light,
            floors: Vec::new(),
            paints: Vec::new(),
            floor: Layers::default(),
            robot_shadow: Entity::PLACEHOLDER,
            parked_ground: Entity::PLACEHOLDER,
            standing: Vec::new(),
            lookout: Lookout::default(),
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
                Layer {
                    pass,
                    entity: field.spawn(&floor, shape, pass, carpet, world),
                    visible: false,
                }
            })
            .into();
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
            Transform::from_xyz(0.0, CARPET_Y + PARKED_GROUND_LIFT_M, 0.0),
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
            self.floors.push(Paint {
                pass,
                handle: material.clone(),
                state: FieldState::default(),
            });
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

    pub fn add_model(&mut self, parts: Vec<FieldPart>, world: &mut World) {
        self.paints = Pass::ALL
            .into_iter()
            .map(|pass| Paint {
                pass,
                handle: world
                    .resource_mut::<Assets<FieldMaterial>>()
                    .add(self.light.material(Shape::Structure, pass)),
                state: FieldState::default(),
            })
            .collect();
        let mut obstacles = Vec::new();
        self.standing.clear();
        for FieldPart { place, part, cover } in parts {
            let kind = (place < STRUCTURES).then(|| kind_of(place));
            let stays_whole = matches!(kind, None | Some(Kind::Trench));
            self.standing.push(Standing {
                place,
                layers: self.layers(part, stays_whole, world),
            });
            obstacles.push(Obstacle { cover, stays_whole });
        }
        self.lookout = Lookout::new(obstacles);
    }

    fn layers(&self, part: Part, stays_whole: bool, world: &mut World) -> Layers {
        let mut passes = Vec::new();
        for (piece, is_glass) in [(part.solid, false), (part.glass, true)] {
            let Some(Piece { mesh, aabb }) = piece else {
                continue;
            };
            let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
            for &Paint {
                pass, ref handle, ..
            } in &self.paints
            {
                if pass.is_glass() == is_glass && !(stays_whole && pass.is_ghost()) {
                    passes.push(Layer {
                        pass,
                        entity: self.spawn_piece(&mesh, aabb, handle, world),
                        visible: false,
                    });
                }
            }
        }
        Layers {
            passes,
            ..Layers::default()
        }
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
                Transform::from_translation(PLACED_AT),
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
        dt: f64,
        opacity: f32,
        robot: Option<Vec3>,
        robot_opacity: f32,
        sight: Option<&Sight>,
        outline: Option<&Outline>,
        warm_up: bool,
        world: &mut World,
    ) {
        let mut state = FieldState::default();
        self.floor.show(opacity, Shown::WHOLE, warm_up, world);
        self.lookout.step(dt, sight);
        let outline = outline_uniform(outline, self.lookout.outlined());
        let is_outlined = outline[0].w > 0.0;
        for (index, standing) in self.standing.iter_mut().enumerate() {
            let how = Shown {
                own: self.lookout.opacity(index),
                is_close: self.lookout.is_close(index),
                marked: is_outlined && self.lookout.is_before_robot(index),
            };
            if standing.place < STRUCTURES {
                state.shown[standing.place / 4][standing.place % 4] = how.own;
            }
            standing.layers.show(opacity, how, warm_up, world);
        }
        let shadow = opacity.max(PARKED_SHADOW) * robot_opacity;
        set_visible(self.robot_shadow, shadow > 0.0 || warm_up, world);
        // As much as the robot's own stance: parked it stands level, wherever it is.
        set_tag(self.robot_shadow, shadow, opacity, world);
        let ground = (1.0 - opacity) * robot_opacity;
        set_visible(self.parked_ground, ground > 0.0 || warm_up, world);
        set_opacity(self.parked_ground, ground, world);

        let mut materials = world.resource_mut::<Assets<FieldMaterial>>();
        for paint in &mut self.paints {
            if paint.takes_state() {
                let is_outlined = paint.pass.is_outlined();
                let outline = if is_outlined { outline } else { state.outline };
                paint.set(FieldState { outline, ..state }, &mut materials);
            }
        }
        if let Some(robot) = robot {
            let step = |v: f32| (v * 100.0).round() / 100.0;
            let lit = (robot_opacity * 64.0).round() / 64.0;
            state.robot = Vec4::new(step(robot.x), step(robot.z), lit, 0.0);
        }
        for paint in &mut self.floors {
            if paint.takes_state() && self.floor.is_visible(paint.pass) {
                paint.set(state, &mut materials);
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
    use crate::cover::{Cover, tests::solid};
    use crate::sight::{FADED_OPACITY, RobotBox};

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

    fn app() -> App {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<FieldMaterial>>();
        app
    }

    fn field_with_a_hub(world: &mut World) -> Field {
        let robot = world.spawn_empty().id();
        let mut field = Field::new(robot, &RenderLayers::default(), world);
        let (low, high) = (Vec3::new(-0.6, 0.0, -0.6), Vec3::new(0.6, 1.8, 0.6));
        let mesh = Mesh::from(Cuboid::from_corners(low, high));
        let piece = Piece {
            mesh,
            aabb: Aabb::from_min_max(low, high),
        };
        let part = FieldPart {
            place: 0,
            part: Part {
                solid: Some(piece),
                glass: None,
            },
            cover: Cover::new(solid(low, high)),
        };
        field.add_model(vec![part], world);
        field
    }

    /// From `away`, a robot at `x` with the hub in the middle of the field.
    fn show(field: &mut Field, x: f32, away: Vec3, world: &mut World) {
        let robot = RobotBox {
            middle: Vec3::new(x, 0.27, 0.0),
            half: Vec3::new(0.44, 0.27, 0.44),
            yaw: 0.0,
        };
        let outline = Outline {
            middle: robot.middle.with_y(0.14),
            rotation: Quat::IDENTITY,
            half: Vec2::splat(0.42),
            opacity: 1.0,
        };
        let sight = Sight {
            eye: robot.middle + away,
            robot: [robot; 2],
        };
        let (dt, middle) = (1.0 / 60.0, Some(robot.middle));
        field.show(
            dt,
            1.0,
            middle,
            1.0,
            Some(&sight),
            Some(&outline),
            false,
            world,
        );
    }

    fn visible(field: &Field) -> Vec<Pass> {
        let layers = field.standing[0].layers.passes.iter();
        let visible = layers.filter(|layer| layer.visible);
        visible.map(|layer| layer.pass).collect()
    }

    const FROM_BEHIND: Vec3 = Vec3::new(-4.0, 2.4, 0.0);
    const FROM_BEYOND: Vec3 = Vec3::new(4.0, 2.8, 0.0);

    #[test]
    fn a_structure_turns_see_through_while_it_hides_the_robot_and_solid_again() {
        let mut app = app();
        let world = app.world_mut();
        let mut field = field_with_a_hub(world);
        show(&mut field, 1.3, FROM_BEYOND, world);
        show(&mut field, 1.3, FROM_BEYOND, world);
        assert_eq!(visible(&field), [Pass::Solid]);
        for _ in 0..60 {
            show(&mut field, 1.3, FROM_BEHIND, world);
        }
        assert_eq!(visible(&field), [Pass::GhostDepth, Pass::GhostSurface]);
        assert_eq!(field.standing[0].layers.opacity, FADED_OPACITY);
        for _ in 0..60 {
            show(&mut field, 1.3, FROM_BEYOND, world);
        }
        assert_eq!(visible(&field), [Pass::Solid]);
        assert_eq!(field.standing[0].layers.opacity, 1.0);
    }

    #[test]
    fn only_what_is_drawn_over_the_robot_learns_where_it_is() {
        let mut app = app();
        let world = app.world_mut();
        let mut field = field_with_a_hub(world);
        let outlined = |field: &Field, world: &World| {
            let materials = world.resource::<Assets<FieldMaterial>>();
            let paints = field.paints.iter().filter(|paint| {
                let state = materials.get(&paint.handle).expect("added above").state;
                state.outline != [Vec4::ZERO; 3]
            });
            paints.map(|paint| paint.pass).collect::<Vec<_>>()
        };
        for step in 0..=40 {
            show(&mut field, 5.0 - 0.05 * step as f32, FROM_BEYOND, world);
            assert_eq!(outlined(&field, world), [], "{step}");
        }
        for _ in 0..60 {
            show(&mut field, 1.3, FROM_BEHIND, world);
        }
        let with_outline = [Pass::Marked, Pass::Surface, Pass::GhostSurface];
        assert_eq!(outlined(&field, world), with_outline);
    }

    #[test]
    fn a_field_that_stays_the_same_leaves_its_materials_unchanged() {
        let mut app = app();
        let world = app.world_mut();
        let mut field = field_with_a_hub(world);
        let mut changes = |away: Vec3, world: &mut World| {
            let before = world.change_tick();
            world.increment_change_tick();
            show(&mut field, 1.3, away, world);
            let materials = world.resource_ref::<Assets<FieldMaterial>>();
            materials
                .last_changed()
                .is_newer_than(before, world.change_tick())
        };
        for away in [FROM_BEHIND, FROM_BEYOND] {
            let count = (0..60).filter(|_| changes(away, world)).count();
            assert!((1..40).contains(&count), "{count}");
            assert!(!changes(away, world), "{away}");
        }
    }

    #[test]
    fn the_shadow_follows_the_bumps_only_as_far_as_the_robot_does() {
        let mut app = app();
        let world = app.world_mut();
        let robot = world.spawn_empty().id();
        let mut field = Field::new(robot, &RenderLayers::default(), world);
        for (driving, raised) in [(0.0, 0), (0.5, 32768), (1.0, 65535)] {
            field.show(0.0, driving, None, 1.0, None, None, false, world);
            let tag = world.get::<MeshTag>(field.robot_shadow).expect("a tag");
            assert_eq!(tag.value >> 16, raised, "{driving}");
        }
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
