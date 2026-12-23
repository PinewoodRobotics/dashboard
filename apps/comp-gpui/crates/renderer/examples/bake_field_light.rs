//! Bakes how much soft light reaches each place on the field, for the heads-up view's clay look.
//!
//! `assets/field-light.png` is a grid over the whole field, `field::LIGHT_CELLS` cells from
//! `field::LIGHT_LOW` to `field::LIGHT_HIGH`, stored as slices of x by z, one per height, in two
//! halves: first how open each cell is toward +x, -x, +y and -y, then toward +z and -z and how
//! much of the key light reaches it. `assets/field-light-floor.png` is the same for the carpet
//! alone, finer: how open it is to the sky and its key light, then both again without the
//! structure that shades it most, whose number (as `field_places` counts them) is in
//! `assets/field-light-floor-caster.png`, 255 for none. The floor sheds that structure's shade
//! while it fades.
//!
//! cargo run --release -p renderer --example bake_field_light -- models/light/field.glb

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use bevy::math::{Mat3, Mat4, UVec3, Vec3};
use gltf::binary::Glb;

#[allow(dead_code)]
#[path = "../src/field_places.rs"]
mod field_places;

const FUEL_PREFIX: &str = "GE-26900";
const CARPET_LAYER_M: f32 = 0.0066;

const LOW: Vec3 = Vec3::new(-9.28, 0.0, -4.44);
const HIGH: Vec3 = Vec3::new(9.28, 3.12, 4.44);
const CELLS: UVec3 = UVec3::new(232, 39, 111);
const FLOOR_CELLS: [u32; 2] = [928, 444];
const FLOOR_HEIGHT_M: f32 = 0.012;

const KEY_DIRECTION: Vec3 = Vec3::new(0.250059, 0.800190, 0.545129);
const KEY_CONE_RAD: f32 = 0.22;
const OPEN_WITHIN_M: f32 = 1.4;
const KEY_WITHIN_M: f32 = 24.0;
const SPHERE_RAYS: usize = 320;
const KEY_RAYS: usize = 160;
const NO_PLACE: u8 = u8::MAX;

fn main() {
    let mut args = std::env::args().skip(1);
    let field = PathBuf::from(args.next().expect("usage: bake_field_light FIELD.glb"));
    let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets");
    let started = std::time::Instant::now();
    let bvh = Bvh::new(read_triangles(&field));
    eprintln!(
        "{} triangles within {:?}",
        bvh.triangles.len(),
        bvh.nodes[0].bounds.low..bvh.nodes[0].bounds.high
    );
    let rays = Rays::new();

    let floor = in_parallel((FLOOR_CELLS[0] * FLOOR_CELLS[1]) as usize, |index| {
        let (x, z) = (index as u32 % FLOOR_CELLS[0], index as u32 / FLOOR_CELLS[0]);
        let share = |i: u32, n: u32| (i as f32 + 0.5) / n as f32;
        let at = Vec3::new(
            LOW.x + (HIGH.x - LOW.x) * share(x, FLOOR_CELLS[0]),
            FLOOR_HEIGHT_M,
            LOW.z + (HIGH.z - LOW.z) * share(z, FLOOR_CELLS[1]),
        );
        bake_floor(&bvh, at, &rays)
    });
    let floor_bytes: Vec<u8> = floor
        .iter()
        .flat_map(|(light, _)| light.map(to_byte))
        .collect();
    let caster_bytes: Vec<u8> = floor.iter().map(|&(_, caster)| caster).collect();
    write_png(
        &assets.join("field-light-floor.png"),
        FLOOR_CELLS[0],
        FLOOR_CELLS[1],
        png::ColorType::Rgba,
        &floor_bytes,
    );
    write_png(
        &assets.join("field-light-floor-caster.png"),
        FLOOR_CELLS[0],
        FLOOR_CELLS[1],
        png::ColorType::Grayscale,
        &caster_bytes,
    );
    eprintln!("floor in {:.1} s", started.elapsed().as_secs_f32());

    let count = (CELLS.x * CELLS.y * CELLS.z) as usize;
    let size = (HIGH - LOW) / CELLS.as_vec3();
    let mut grid = in_parallel(count, |index| {
        let index = index as u32;
        let x = index % CELLS.x;
        let z = index / CELLS.x % CELLS.z;
        let y = index / (CELLS.x * CELLS.z);
        bake_cell(
            &bvh,
            LOW + (UVec3::new(x, y, z).as_vec3() + 0.5) * size,
            &rays,
        )
    });
    fill_inside(&mut grid);
    let mut bytes = Vec::with_capacity(count * 8);
    for cell in &grid {
        bytes.extend(cell.open[..4].iter().map(|&v| to_byte(v)));
    }
    for cell in &grid {
        bytes.extend([cell.open[4], cell.open[5], cell.key, 1.0].map(to_byte));
    }
    write_png(
        &assets.join("field-light.png"),
        CELLS.x,
        CELLS.z * CELLS.y * 2,
        png::ColorType::Rgba,
        &bytes,
    );
    eprintln!("all in {:.1} s", started.elapsed().as_secs_f32());
}

fn to_byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn write_png(path: &Path, width: u32, height: u32, color: png::ColorType, data: &[u8]) {
    let file = std::fs::File::create(path).expect("the output file");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(color);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::High);
    encoder.set_filter(png::Filter::Paeth);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(data).unwrap();
    println!("{}", path.display());
}

fn in_parallel<T: Send + Default + Clone>(
    count: usize,
    bake: impl Fn(usize) -> T + Sync,
) -> Vec<T> {
    const CHUNK: usize = 256;
    let threads = std::thread::available_parallelism().map_or(4, usize::from);
    let next = AtomicUsize::new(0);
    let chunks: Vec<(usize, Vec<T>)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let start = next.fetch_add(CHUNK, Ordering::Relaxed);
                        if start >= count {
                            break done;
                        }
                        let end = (start + CHUNK).min(count);
                        done.push((start, (start..end).map(&bake).collect()));
                    }
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap())
            .collect()
    });
    let mut all = vec![T::default(); count];
    for (start, values) in chunks {
        for (offset, value) in values.into_iter().enumerate() {
            all[start + offset] = value;
        }
    }
    all
}

const AXES: [Vec3; 6] = [
    Vec3::X,
    Vec3::NEG_X,
    Vec3::Y,
    Vec3::NEG_Y,
    Vec3::Z,
    Vec3::NEG_Z,
];

struct Rays {
    sphere: Vec<Vec3>,
    key: Vec<Vec3>,
}

impl Rays {
    fn new() -> Self {
        let golden = std::f32::consts::PI * (3.0 - 5f32.sqrt());
        let sphere = (0..SPHERE_RAYS)
            .map(|i| {
                let y = 1.0 - 2.0 * (i as f32 + 0.5) / SPHERE_RAYS as f32;
                let radius = (1.0 - y * y).sqrt();
                let angle = golden * i as f32;
                Vec3::new(radius * angle.cos(), y, radius * angle.sin())
            })
            .collect();
        let axis = KEY_DIRECTION.normalize();
        let side = axis.cross(Vec3::Y).normalize();
        let up = side.cross(axis);
        let key = (0..KEY_RAYS)
            .map(|i| {
                let radius = KEY_CONE_RAD * ((i as f32 + 0.5) / KEY_RAYS as f32).sqrt();
                let angle = golden * i as f32;
                (axis + radius * (angle.cos() * side + angle.sin() * up)).normalize()
            })
            .collect();
        Self { sphere, key }
    }
}

#[derive(Clone, Copy, Default)]
struct Cell {
    /// Toward each of `AXES`, cosine weighted, with near hits counting most.
    open: [f32; 6],
    key: f32,
    inside: bool,
}

fn bake_cell(bvh: &Bvh, at: Vec3, rays: &Rays) -> Cell {
    let mut open = [0.0; 6];
    let mut total = [0.0; 6];
    let mut backs = 0;
    for &direction in &rays.sphere {
        let floor = if direction.y < 0.0 {
            -at.y / direction.y
        } else {
            f32::INFINITY
        };
        let reach = OPEN_WITHIN_M.min(floor);
        let distance = match bvh.closest(at, direction, reach, NO_PLACE) {
            Some(hit) => {
                backs += usize::from(hit.is_back);
                hit.distance
            }
            None if floor < OPEN_WITHIN_M => floor,
            None => OPEN_WITHIN_M,
        };
        let seen = (distance / OPEN_WITHIN_M).clamp(0.0, 1.0);
        for (axis, (open, total)) in AXES.iter().zip(open.iter_mut().zip(&mut total)) {
            let weight = direction.dot(*axis).max(0.0);
            *open += weight * seen;
            *total += weight;
        }
    }
    let lit = rays
        .key
        .iter()
        .filter(|&&direction| bvh.closest(at, direction, KEY_WITHIN_M, NO_PLACE).is_none())
        .count();
    Cell {
        open: std::array::from_fn(|i| open[i] / total[i]),
        key: lit as f32 / rays.key.len() as f32,
        inside: backs * 5 > rays.sphere.len() * 2,
    }
}

/// The carpet's sky and key light, then both without the structure that takes most of them, and
/// that structure.
fn bake_floor(bvh: &Bvh, at: Vec3, rays: &Rays) -> ([f32; 4], u8) {
    let up: Vec<(Vec3, f32)> = rays
        .sphere
        .iter()
        .filter(|direction| direction.y > 0.0)
        .map(|&direction| (direction, direction.y))
        .collect();
    let total: f32 = up.iter().map(|&(_, weight)| weight).sum();
    let light = |skip: u8, losses: &mut [f32; field_places::STRUCTURES]| {
        let mut open = 0.0;
        for &(direction, weight) in &up {
            let (seen, place) = match bvh.closest(at, direction, OPEN_WITHIN_M, skip) {
                Some(hit) => (hit.distance / OPEN_WITHIN_M, hit.place),
                None => (1.0, NO_PLACE),
            };
            open += weight * seen;
            if let Some(loss) = losses.get_mut(usize::from(place)) {
                *loss += weight * (1.0 - seen) / total;
            }
        }
        let mut lit = 0;
        for &direction in &rays.key {
            match bvh.closest(at, direction, KEY_WITHIN_M, skip) {
                None => lit += 1,
                Some(hit) => {
                    if let Some(loss) = losses.get_mut(usize::from(hit.place)) {
                        *loss += 1.0 / rays.key.len() as f32;
                    }
                }
            }
        }
        [open / total, lit as f32 / rays.key.len() as f32]
    };
    let mut losses = [0.0; field_places::STRUCTURES];
    let [open, key] = light(NO_PLACE, &mut losses);
    let (caster, loss) = losses
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .expect("there are structures");
    if *loss <= 0.0 {
        return ([open, key, open, key], NO_PLACE);
    }
    let caster = caster as u8;
    let [open_without, key_without] = light(caster, &mut [0.0; field_places::STRUCTURES]);
    ([open, key, open_without, key_without], caster)
}

/// A cell inside a solid would darken the surfaces around it, so it takes the light of the cells
/// beside it that are outside.
fn fill_inside(grid: &mut [Cell]) {
    let index = |x: u32, y: u32, z: u32| ((y * CELLS.z + z) * CELLS.x + x) as usize;
    for _ in 0..6 {
        let before = grid.to_vec();
        for y in 0..CELLS.y {
            for z in 0..CELLS.z {
                for x in 0..CELLS.x {
                    if !before[index(x, y, z)].inside {
                        continue;
                    }
                    let mut sum = Cell::default();
                    let mut weight = 0.0;
                    for (dx, dy, dz) in NEIGHBOURS {
                        let n = [x as i32 + dx, y as i32 + dy, z as i32 + dz];
                        let inside_grid = n
                            .iter()
                            .zip(CELLS.to_array())
                            .all(|(&n, c)| n >= 0 && n < c as i32);
                        if !inside_grid {
                            continue;
                        }
                        let other = before[index(n[0] as u32, n[1] as u32, n[2] as u32)];
                        if !other.inside {
                            for i in 0..6 {
                                sum.open[i] += other.open[i];
                            }
                            sum.key += other.key;
                            weight += 1.0;
                        }
                    }
                    if weight > 0.0 {
                        grid[index(x, y, z)] = Cell {
                            open: sum.open.map(|v| v / weight),
                            key: sum.key / weight,
                            inside: false,
                        };
                    }
                }
            }
        }
    }
}

const NEIGHBOURS: [(i32, i32, i32); 6] = [
    (1, 0, 0),
    (-1, 0, 0),
    (0, 1, 0),
    (0, -1, 0),
    (0, 0, 1),
    (0, 0, -1),
];

struct Triangle {
    corners: [Vec3; 3],
    normal: Vec3,
    place: u8,
}

fn read_triangles(path: &Path) -> Vec<Triangle> {
    let bytes = std::fs::read(path).expect("the field model");
    let glb = Glb::from_slice(&bytes).expect("a GLB file");
    let document = gltf::Gltf::from_slice(&glb.json).unwrap().document;
    let blob = glb.bin.expect("a binary chunk");
    let scene = document
        .default_scene()
        .or_else(|| document.scenes().next())
        .unwrap();
    let mut triangles = Vec::new();
    let mut pending: Vec<_> = scene.nodes().map(|node| (node, Mat4::IDENTITY)).collect();
    while let Some((node, parent)) = pending.pop() {
        if node.name().is_some_and(|n| n.starts_with(FUEL_PREFIX)) {
            continue;
        }
        let to_field = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
        let normal_to_field = Mat3::from_mat4(to_field).inverse().transpose();
        for primitive in node.mesh().iter().flat_map(|mesh| mesh.primitives()) {
            if primitive.material().alpha_mode() == gltf::material::AlphaMode::Blend {
                continue;
            }
            let reader = primitive.reader(|_| Some(&blob));
            let positions: Vec<Vec3> = reader
                .read_positions()
                .unwrap()
                .map(|p| to_field.transform_point3(p.into()))
                .collect();
            let normals: Option<Vec<Vec3>> = reader
                .read_normals()
                .map(|n| n.map(|n| normal_to_field * Vec3::from(n)).collect());
            let indices: Vec<u32> = match reader.read_indices() {
                Some(indices) => indices.into_u32().collect(),
                None => (0..positions.len() as u32).collect(),
            };
            for corner in indices.as_chunks::<3>().0 {
                let corners = [0, 1, 2].map(|i| positions[corner[i] as usize]);
                if corners.iter().all(|c| c.y < CARPET_LAYER_M) {
                    continue;
                }
                let geometric = (corners[1] - corners[0]).cross(corners[2] - corners[0]);
                let normal = normals
                    .as_ref()
                    .map(|n| corner.iter().map(|&i| n[i as usize]).sum::<Vec3>())
                    .unwrap_or(geometric);
                let place = field_places::place_of(corners);
                let place = if place < field_places::STRUCTURES {
                    place as u8
                } else {
                    NO_PLACE
                };
                if geometric.length_squared() > 0.0 {
                    triangles.push(Triangle {
                        corners,
                        normal: normal.normalize_or_zero(),
                        place,
                    });
                }
            }
        }
        pending.extend(node.children().map(|child| (child, to_field)));
    }
    triangles
}

#[derive(Clone, Copy)]
struct Bounds {
    low: Vec3,
    high: Vec3,
}

impl Bounds {
    const EMPTY: Self = Self {
        low: Vec3::splat(f32::INFINITY),
        high: Vec3::splat(f32::NEG_INFINITY),
    };

    fn grow(self, point: Vec3) -> Self {
        Self {
            low: self.low.min(point),
            high: self.high.max(point),
        }
    }

    fn join(self, other: Self) -> Self {
        Self {
            low: self.low.min(other.low),
            high: self.high.max(other.high),
        }
    }

    fn area(self) -> f32 {
        let d = (self.high - self.low).max(Vec3::ZERO);
        d.x * d.y + d.y * d.z + d.z * d.x
    }

    fn entry(self, origin: Vec3, inverse: Vec3, far: f32) -> Option<f32> {
        let a = (self.low - origin) * inverse;
        let b = (self.high - origin) * inverse;
        let near = a.min(b).max_element().max(0.0);
        let exit = a.max(b).min_element().min(far);
        (near <= exit).then_some(near)
    }
}

struct Node {
    bounds: Bounds,
    /// Leaves: the first triangle and how many. Inner nodes: the second child, and 0.
    start: u32,
    count: u32,
}

struct Bvh {
    nodes: Vec<Node>,
    triangles: Vec<Triangle>,
}

impl Bvh {
    fn new(mut triangles: Vec<Triangle>) -> Self {
        let mut nodes = Vec::with_capacity(triangles.len() / 2);
        let len = triangles.len();
        build(&mut nodes, &mut triangles, 0, len);
        Self { nodes, triangles }
    }

    fn closest(&self, origin: Vec3, direction: Vec3, far: f32, skip: u8) -> Option<Hit> {
        let inverse = direction.recip();
        let mut best = far;
        let mut found = None;
        let mut stack = [0u32; 64];
        let mut depth = 1;
        while depth > 0 {
            depth -= 1;
            let node = &self.nodes[stack[depth] as usize];
            if node.bounds.entry(origin, inverse, best).is_none() {
                continue;
            }
            if node.count > 0 {
                let range = node.start as usize..(node.start + node.count) as usize;
                for triangle in &self.triangles[range] {
                    if triangle.place == skip && skip != NO_PLACE {
                        continue;
                    }
                    if let Some(t) = intersect(triangle, origin, direction)
                        && t < best
                    {
                        best = t;
                        found = Some((triangle.normal.dot(direction) > 0.0, triangle.place));
                    }
                }
            } else {
                let first = stack[depth] + 1;
                stack[depth] = first;
                stack[depth + 1] = node.start;
                depth += 2;
            }
        }
        found.map(|(is_back, place)| Hit {
            distance: best,
            is_back,
            place,
        })
    }
}

struct Hit {
    distance: f32,
    is_back: bool,
    place: u8,
}

fn centroid(triangle: &Triangle) -> Vec3 {
    (triangle.corners[0] + triangle.corners[1] + triangle.corners[2]) / 3.0
}

fn build(nodes: &mut Vec<Node>, triangles: &mut [Triangle], start: usize, end: usize) -> usize {
    const BINS: usize = 12;
    let index = nodes.len();
    let bounds = triangles[start..end]
        .iter()
        .flat_map(|t| t.corners)
        .fold(Bounds::EMPTY, Bounds::grow);
    nodes.push(Node {
        bounds,
        start: start as u32,
        count: (end - start) as u32,
    });
    if end - start <= 4 {
        return index;
    }
    let centers = triangles[start..end]
        .iter()
        .map(centroid)
        .fold(Bounds::EMPTY, Bounds::grow);
    let extent = centers.high - centers.low;
    let axis = if extent.x >= extent.y && extent.x >= extent.z {
        0
    } else if extent.y >= extent.z {
        1
    } else {
        2
    };
    if extent[axis] <= 0.0 {
        return index;
    }
    let bin_of = |t: &Triangle| {
        let share = (centroid(t)[axis] - centers.low[axis]) / extent[axis];
        ((share * BINS as f32) as usize).min(BINS - 1)
    };
    let mut bins = [(Bounds::EMPTY, 0usize); BINS];
    for t in &triangles[start..end] {
        let bin = &mut bins[bin_of(t)];
        bin.0 = t.corners.iter().fold(bin.0, |b, &c| b.grow(c));
        bin.1 += 1;
    }
    let mut best = (f32::INFINITY, 0);
    for split in 1..BINS {
        let (left, right) = bins.split_at(split);
        let sum = |side: &[(Bounds, usize)]| {
            side.iter()
                .fold((Bounds::EMPTY, 0), |(b, n), &(bb, nn)| (b.join(bb), n + nn))
        };
        let ((lb, ln), (rb, rn)) = (sum(left), sum(right));
        if ln == 0 || rn == 0 {
            continue;
        }
        let cost = lb.area() * ln as f32 + rb.area() * rn as f32;
        if cost < best.0 {
            best = (cost, split);
        }
    }
    if best.0.is_infinite() {
        return index;
    }
    let slice = &mut triangles[start..end];
    let mut middle = 0;
    for i in 0..slice.len() {
        if bin_of(&slice[i]) < best.1 {
            slice.swap(i, middle);
            middle += 1;
        }
    }
    let middle = start + middle;
    nodes[index].count = 0;
    build(nodes, triangles, start, middle);
    let second = build(nodes, triangles, middle, end);
    nodes[index].start = second as u32;
    index
}

fn intersect(triangle: &Triangle, origin: Vec3, direction: Vec3) -> Option<f32> {
    let [a, b, c] = triangle.corners;
    let (ab, ac) = (b - a, c - a);
    let p = direction.cross(ac);
    let det = ab.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inverse = 1.0 / det;
    let to_origin = origin - a;
    let u = to_origin.dot(p) * inverse;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = to_origin.cross(ab);
    let v = direction.dot(q) * inverse;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = ac.dot(q) * inverse;
    (t > 1e-4).then_some(t)
}
