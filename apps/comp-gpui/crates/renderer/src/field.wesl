import bevy_pbr::render::{
    mesh_functions::{get_tag, get_world_from_local, mesh_position_local_to_world},
    mesh_view_bindings::view,
    view_transformations::position_world_to_clip,
};
import package::renderer::look::{CARPET_Y, bump_height, clay, dithered, fogged, from_srgb, tone_mapped};

// Baked by `examples/bake_field_light.rs`: how open each cell of the field is toward +x, -x, +y
// and -y, then toward +z and -z and how much key light reaches it; and for the carpet alone how
// open it is to the sky and its key light.
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var light_open: texture_3d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var light_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var light_rest: texture_3d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var light_floor: texture_2d<f32>;

const LIGHT_LOW = vec3<f32>(-9.28, 0.0, -4.44);
const LIGHT_HIGH = vec3<f32>(9.28, 3.12, 4.44);
// About a cell, so that a surface does not shade itself.
const LIGHT_LIFT_M = 0.07;
// Deepens the baked shade, which counts far hits as only a little shade.
const OPEN_POWER = 1.6;
// The carpet stays this light at least, even under a structure that has faded away. The robot
// keeps the same, in `field.rs`.
const FLOOR_OPEN_POWER = 2.0;
const FLOOR_OPEN_LEAST = 0.5;
const FLOOR_KEY_LEAST = 0.3;

const GLASS_ALPHA = 0.1;
// While the field fades, the camera may pass right through it.
const GONE_AT_M = 0.5;
const WHOLE_AT_M = 1.5;

const CARPET = vec3<f32>(74.0, 77.0, 82.0) / 255.0;
const OUTSIDE_RAILS = vec3<f32>(40.0, 42.0, 45.0) / 255.0;
const HALF_FIELD = vec2<f32>(8.27, 4.035);
// The arena's lamps hang over the field, so the carpet is lightest in its middle.
const LAMPS_FALL_OFF = 0.22;

const FOOTPRINT = vec3<f32>(88.0, 91.0, 96.0) / 255.0;

const ROBOT_HALF = 0.438;
const ROBOT_CORNER = 0.06;
const ROBOT_SHADOW_ALPHA = 0.7;
const ROBOT_SHADOW_LIFT = 0.006;

fn field_light(world: vec3<f32>, normal: vec3<f32>) -> vec2<f32> {
    let at = world - vec3(0.0, CARPET_Y, 0.0) + normal * LIGHT_LIFT_M;
    let cell = (at - LIGHT_LOW) / (LIGHT_HIGH - LIGHT_LOW);
    let uvw = cell.xzy;
    let a = textureSampleLevel(light_open, light_sampler, uvw, 0.0);
    let b = textureSampleLevel(light_rest, light_sampler, uvw, 0.0);
    let n2 = normal * normal;
    let open = n2.x * select(a.g, a.r, normal.x > 0.0)
        + n2.y * select(a.a, a.b, normal.y > 0.0)
        + n2.z * select(b.g, b.r, normal.z > 0.0);
    return vec2(pow(open, OPEN_POWER), b.b);
}

fn floor_light(field: vec2<f32>) -> vec2<f32> {
    let uv = (field - LIGHT_LOW.xz) / (LIGHT_HIGH.xz - LIGHT_LOW.xz);
    let baked = textureSampleLevel(light_floor, light_sampler, uv, 0.0).rg;
    let beyond = max(max(-uv.x, uv.x - 1.0), max(-uv.y, uv.y - 1.0));
    let inside = 1.0 - smoothstep(-0.004, 0.0, beyond);
    let open = mix(FLOOR_OPEN_LEAST, 1.0, pow(baked.r, FLOOR_OPEN_POWER));
    let key = mix(FLOOR_KEY_LEAST, 1.0, baked.g);
    return mix(vec2(1.0), vec2(open, key), inside);
}

fn to_screen(color: vec3<f32>, world: vec3<f32>, pixel: vec2<f32>) -> vec3<f32> {
    return dithered(fogged(tone_mapped(color), world), pixel);
}

// Whole parts fade through their mesh tag, which holds an opacity.
fn opacity_of(instance: u32) -> f32 {
    return bitcast<f32>(get_tag(instance));
}

struct StructureVertex {
    @builtin(instance_index) instance: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec4<f32>,
    // sRGB; alpha is 0 for paint that is drawn as it is, without light.
    @location(2) tint: vec4<f32>,
}

struct StructureFragment {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) tint: vec4<f32>,
    @location(3) @interpolate(flat) opacity: f32,
}

@vertex
fn structure_vertex(in: StructureVertex) -> StructureFragment {
    let world = mesh_position_local_to_world(get_world_from_local(in.instance), vec4(in.position, 1.0));
    var out: StructureFragment;
    out.clip = position_world_to_clip(world.xyz);
    out.world = world.xyz;
    out.normal = in.normal.xyz;
    out.tint = vec4(from_srgb(in.tint.rgb), in.tint.a);
    out.opacity = opacity_of(in.instance);
    return out;
}

@fragment
fn structure_fragment(in: StructureFragment, @builtin(front_facing) is_front: bool) -> @location(0) vec4<f32> {
    var color: vec3<f32>;
    if in.tint.a > 0.5 {
        let normal = normalize(in.normal) * select(-1.0, 1.0, is_front);
        let light = field_light(in.world, normal);
        color = clay(in.tint.rgb, normal, light.x, light.y);
    } else {
        let light = floor_light(in.world.xz);
        color = clay(in.tint.rgb, vec3(0.0, 1.0, 0.0), light.x, light.y);
    }
    var opacity = in.opacity;
    @if(GLASS)
    opacity *= GLASS_ALPHA;
    @if(FADING)
    opacity *= smoothstep(GONE_AT_M, WHOLE_AT_M, distance(in.world, view.world_position));
    return vec4(to_screen(color, in.world, in.clip.xy), opacity);
}

struct FlatFragment {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) local: vec2<f32>,
    @location(2) @interpolate(flat) opacity: f32,
    @location(3) @interpolate(flat) color: vec3<f32>,
    @location(4) @interpolate(flat) outside: vec3<f32>,
}

@vertex
fn flat_vertex(@builtin(instance_index) instance: u32, @location(0) position: vec3<f32>) -> FlatFragment {
    let world_from_local = get_world_from_local(instance);
    var world = mesh_position_local_to_world(world_from_local, vec4(position, 1.0));
    @if(ROBOT_SHADOW)
    world.y = CARPET_Y + ROBOT_SHADOW_LIFT + bump_height(world.xz);

    var out: FlatFragment;
    out.clip = position_world_to_clip(world.xyz);
    out.world = world.xyz;
    out.local = position.xz;
    out.opacity = opacity_of(instance);
    out.color = from_srgb(CARPET);
    @if(FOOTPRINT)
    out.color = from_srgb(FOOTPRINT);
    out.outside = from_srgb(OUTSIDE_RAILS);
    return out;
}

@fragment
fn floor_fragment(in: FlatFragment) -> @location(0) vec4<f32> {
    let field = in.world.xz;
    let beyond = abs(field) - HALF_FIELD;
    let carpet = mix(in.color, in.outside, smoothstep(0.0, 0.02, max(beyond.x, beyond.y)));
    let light = floor_light(field);
    let lamps = 1.0 - LAMPS_FALL_OFF * smoothstep(0.35, 1.25, length(field / HALF_FIELD));
    let color = clay(carpet, vec3(0.0, 1.0, 0.0), light.x * lamps, light.y * lamps);
    return vec4(to_screen(color, in.world, in.clip.xy), in.opacity);
}

@fragment
fn footprint_fragment(in: FlatFragment) -> @location(0) vec4<f32> {
    let color = clay(in.color, vec3(0.0, 1.0, 0.0), 1.0, 1.0);
    return vec4(fogged(tone_mapped(color), in.world), in.opacity);
}

@fragment
fn robot_shadow_fragment(in: FlatFragment) -> @location(0) vec4<f32> {
    let corner = abs(in.local) - (ROBOT_HALF - ROBOT_CORNER);
    let from_edge = length(max(corner, vec2<f32>(0.0))) + min(max(corner.x, corner.y), 0.0) - ROBOT_CORNER;
    let shade = 1.0 - smoothstep(-0.14, 0.42, from_edge);
    return vec4(vec3<f32>(0.0), shade * shade * ROBOT_SHADOW_ALPHA * in.opacity);
}

@fragment
fn depth_only(@location(0) world: vec3<f32>) -> @location(0) vec4<f32> {
    if distance(world, view.world_position) < GONE_AT_M {
        discard;
    }
    return vec4<f32>(0.0);
}
