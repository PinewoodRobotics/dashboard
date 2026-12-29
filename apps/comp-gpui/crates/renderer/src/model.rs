//! CAD models read straight from GLB files. Bevy's own glTF loader copies the whole file three
//! times on the way to the GPU and the merged robot is 418 MB; mapping the file copies it once.

use std::fs::File;
use std::path::Path;
use std::time::Instant;

use anyhow::{Context as _, Result};
use bevy::asset::RenderAssetUsages;
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::RenderLayers;
use bevy::math::Affine3A;
use bevy::mesh::{Indices, PrimitiveTopology};
// Not the whole prelude: its own `context` methods clash with anyhow's.
use bevy::prelude::{
    AlphaMode, Assets, ChildOf, Color, Entity, Handle, Mat4, Material, Mesh, Mesh3d,
    MeshMaterial3d, Name, StandardMaterial, Transform, Vec3, Visibility, World, default,
};
use gltf::binary::Glb;

use crate::field_parts::{Cutter, FieldPart};

/// The staged Fuel game pieces, hidden in the web minimap too.
const FUEL_PREFIX: &str = "GE-26900";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelKey {
    Robot,
    RobotFar,
    Field,
}

impl ModelKey {
    pub fn name(self) -> &'static str {
        match self {
            Self::Robot => "robot",
            Self::RobotFar => "far robot",
            Self::Field => "field",
        }
    }
}

struct Node {
    name: Option<String>,
    transform: Transform,
    parent: Option<usize>,
    mesh: Option<usize>,
}

struct LoadedPart {
    mesh: Mesh,
    aabb: Aabb,
    material: usize,
}

pub struct LoadedModel {
    nodes: Vec<Node>,
    meshes: Vec<Vec<LoadedPart>>,
    materials: Vec<StandardMaterial>,
    material_names: Vec<Option<String>>,
    field_parts: Option<Vec<FieldPart>>,
    started: Instant,
    summary: String,
}

impl LoadedModel {
    pub fn read(key: ModelKey, path: &Path) -> Result<Self> {
        let started = Instant::now();
        let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        // Safety: the models are build products that nothing rewrites in place while we run.
        let bytes = unsafe { memmap2::Mmap::map(&file)? };
        let glb = Glb::from_slice(&bytes).context("not a GLB file")?;
        let document = gltf::Gltf::from_slice(&glb.json)?.document;
        let blob = glb.bin.context("the GLB has no binary chunk")?;

        let matte = key == ModelKey::Field;
        let materials: Vec<_> = document
            .materials()
            .map(|source| material(&source, matte))
            .chain([StandardMaterial::default()])
            .collect();
        let material_names = document
            .materials()
            .map(|source| source.name().map(str::to_string))
            .chain([None])
            .collect();
        let meshes = document
            .meshes()
            .map(|mesh| {
                mesh.primitives()
                    .map(|primitive| part(&primitive, &blob, materials.len() - 1))
                    .collect::<Result<Vec<_>>>()
                    .with_context(|| format!("mesh {}", mesh.index()))
            })
            .collect::<Result<Vec<Vec<LoadedPart>>>>()?;

        let scene = document
            .default_scene()
            .or_else(|| document.scenes().next())
            .context("the GLB has no scene")?;
        let mut nodes = Vec::new();
        let mut pending: Vec<_> = scene.nodes().map(|node| (node, None)).collect();
        while let Some((node, parent)) = pending.pop() {
            if key == ModelKey::Field && node.name().is_some_and(|n| n.starts_with(FUEL_PREFIX)) {
                continue;
            }
            let index = nodes.len();
            nodes.push(Node {
                name: node.name().map(str::to_string),
                transform: Transform::from_matrix(Mat4::from_cols_array_2d(
                    &node.transform().matrix(),
                )),
                parent,
                mesh: node.mesh().map(|mesh| mesh.index()),
            });
            pending.extend(node.children().map(|child| (child, Some(index))));
        }

        let drawn = || nodes.iter().filter_map(|node| node.mesh);
        let surfaces: usize = drawn().map(|mesh| meshes[mesh].len()).sum();
        let triangles: usize = drawn()
            .flat_map(|mesh| &meshes[mesh])
            .map(|part| part.mesh.indices().map_or(0, Indices::len) / 3)
            .sum();
        let summary = format!(
            "{} mesh instances, {surfaces} surfaces, {triangles} triangles",
            drawn().count()
        );
        let field_parts = (key == ModelKey::Field).then(|| cut_field(&nodes, &meshes, &materials));
        Ok(Self {
            nodes,
            meshes,
            materials,
            material_names,
            field_parts,
            started,
            summary,
        })
    }
}

fn cut_field(
    nodes: &[Node],
    meshes: &[Vec<LoadedPart>],
    materials: &[StandardMaterial],
) -> Vec<FieldPart> {
    let mut cutter = Cutter::default();
    let mut to_field: Vec<Mat4> = Vec::with_capacity(nodes.len());
    for node in nodes {
        let parent = node.parent.map_or(Mat4::IDENTITY, |index| to_field[index]);
        to_field.push(parent * node.transform.to_matrix());
        for part in node.mesh.iter().flat_map(|&mesh| &meshes[mesh]) {
            let placed = to_field[to_field.len() - 1];
            cutter.add(&part.mesh, &materials[part.material], placed);
        }
    }
    cutter.finish()
}

fn material(source: &gltf::Material, matte: bool) -> StandardMaterial {
    let pbr = source.pbr_metallic_roughness();
    let [r, g, b, a] = pbr.base_color_factor();
    // The field export marks every opaque material metallic 1, roughness 0.21 (an exporter
    // default, carpet included), which renders the floor as a mirror.
    let (metallic, roughness) = if matte {
        (0.0, 1.0)
    } else {
        (pbr.metallic_factor(), pbr.roughness_factor())
    };
    StandardMaterial {
        base_color: Color::linear_rgba(r, g, b, a),
        metallic,
        perceptual_roughness: roughness,
        alpha_mode: match source.alpha_mode() {
            gltf::material::AlphaMode::Opaque => AlphaMode::Opaque,
            gltf::material::AlphaMode::Mask => {
                AlphaMode::Mask(source.alpha_cutoff().unwrap_or(0.5))
            }
            gltf::material::AlphaMode::Blend => AlphaMode::Blend,
        },
        double_sided: true,
        cull_mode: None,
        ..default()
    }
}

fn part(primitive: &gltf::Primitive, blob: &[u8], fallback: usize) -> Result<LoadedPart> {
    let reader = primitive.reader(|_| Some(blob));
    let positions: Vec<[f32; 3]> = reader.read_positions().context("no positions")?.collect();
    let indices: Vec<u32> = match reader.read_indices() {
        Some(indices) => indices.into_u32().collect(),
        None => (0..positions.len() as u32).collect(),
    };
    let normals: Option<Vec<[f32; 3]>> = reader.read_normals().map(Iterator::collect);
    let bounds = primitive.bounding_box();

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_indices(Indices::U32(indices));
    match normals {
        Some(normals) => mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals),
        None => mesh.compute_normals(),
    }
    Ok(LoadedPart {
        mesh,
        aabb: Aabb::from_min_max(bounds.min.into(), bounds.max.into()),
        material: primitive.material().index().unwrap_or(fallback),
    })
}

struct Part {
    mesh: Handle<Mesh>,
    material: usize,
    aabb: Aabb,
}

pub struct Model {
    nodes: Vec<Node>,
    materials: Vec<Handle<StandardMaterial>>,
    material_names: Vec<Option<String>>,
    field_parts: Option<Vec<FieldPart>>,
    meshes: Vec<Vec<Part>>,
    started: Instant,
    summary: String,
}

impl Model {
    pub fn new(loaded: LoadedModel, world: &mut World) -> Self {
        let materials: Vec<_> = {
            let mut assets = world.resource_mut::<Assets<StandardMaterial>>();
            loaded
                .materials
                .into_iter()
                .map(|material| assets.add(material))
                .collect()
        };
        let mut assets = world.resource_mut::<Assets<Mesh>>();
        let meshes = loaded
            .meshes
            .into_iter()
            .map(|parts| {
                parts
                    .into_iter()
                    .map(|part| Part {
                        mesh: assets.add(part.mesh),
                        material: part.material,
                        aabb: part.aabb,
                    })
                    .collect()
            })
            .collect();
        Self {
            nodes: loaded.nodes,
            materials,
            material_names: loaded.material_names,
            field_parts: loaded.field_parts,
            meshes,
            started: loaded.started,
            summary: loaded.summary,
        }
    }

    /// Counts from the start of the read, so call it once the model is on the GPU.
    pub fn report(&self, key: ModelKey) -> String {
        format!(
            "{} loaded in {} ms: {}",
            key.name(),
            self.started.elapsed().as_millis(),
            self.summary
        )
    }

    pub fn materials(&self) -> &[Handle<StandardMaterial>] {
        &self.materials
    }

    /// One for each of `materials`.
    pub fn material_names(&self) -> &[Option<String>] {
        &self.material_names
    }

    /// The smallest box around every part, in the model's own frame.
    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        self.bounds_where(|_| true)
    }

    /// The same around what is made of the material of this name.
    pub fn bounds_of(&self, material: &str) -> Option<(Vec3, Vec3)> {
        self.bounds_where(|index| {
            let name = self.material_names.get(index).and_then(Option::as_deref);
            name == Some(material)
        })
    }

    fn bounds_where(&self, counts: impl Fn(usize) -> bool) -> Option<(Vec3, Vec3)> {
        let mut placed: Vec<Affine3A> = Vec::with_capacity(self.nodes.len());
        let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for node in &self.nodes {
            let local = node.transform.compute_affine();
            let at = node.parent.map_or(local, |parent| placed[parent] * local);
            placed.push(at);
            let parts = node.mesh.iter().flat_map(|&mesh| &self.meshes[mesh]);
            for part in parts.filter(|part| counts(part.material)) {
                let (middle, half) = (
                    Vec3::from(part.aabb.center),
                    Vec3::from(part.aabb.half_extents),
                );
                for corner in 0..8 {
                    let sign = Vec3::new(
                        if corner & 1 == 0 { -1.0 } else { 1.0 },
                        if corner & 2 == 0 { -1.0 } else { 1.0 },
                        if corner & 4 == 0 { -1.0 } else { 1.0 },
                    );
                    let point = at.transform_point3(middle + sign * half);
                    low = low.min(point);
                    high = high.max(point);
                }
            }
        }
        low.cmple(high).all().then_some((low, high))
    }

    /// The field cut up for the heads-up scene, once.
    pub fn take_field_parts(&mut self) -> Option<Vec<FieldPart>> {
        self.field_parts.take()
    }

    pub fn spawn(&self, world: &mut World, parent: Entity, layers: &RenderLayers) {
        self.spawn_with(world, parent, layers, |material| {
            Some(MeshMaterial3d(self.materials[material].clone()))
        });
    }

    /// `dress` gives a part with that index into `materials` what to draw it with, or leaves it out.
    /// Returns the parts, each with that index.
    pub fn spawn_with<M: Material>(
        &self,
        world: &mut World,
        parent: Entity,
        layers: &RenderLayers,
        dress: impl Fn(usize) -> Option<MeshMaterial3d<M>>,
    ) -> Vec<(Entity, usize)> {
        let mut parts = Vec::new();
        let mut entities: Vec<Entity> = Vec::with_capacity(self.nodes.len());
        for node in &self.nodes {
            let parent = node.parent.map_or(parent, |index| entities[index]);
            let mut entity = world.spawn((node.transform, Visibility::default(), ChildOf(parent)));
            if let Some(name) = &node.name {
                entity.insert(Name::new(name.clone()));
            }
            entity.with_children(|children| {
                for part in node.mesh.iter().flat_map(|&mesh| &self.meshes[mesh]) {
                    if let Some(material) = dress(part.material) {
                        let entity = children.spawn((
                            Mesh3d(part.mesh.clone()),
                            material,
                            part.aabb,
                            layers.clone(),
                        ));
                        parts.push((entity.id(), part.material));
                    }
                }
            });
            entities.push(entity.id());
        }
        parts
    }
}
