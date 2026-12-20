import bevy_pbr::render::{
    mesh_functions::{get_tag, get_world_from_local, mesh_position_local_to_world},
    mesh_view_bindings::view,
    view_transformations::position_world_to_clip,
};
import package::renderer::look::{CARPET_Y, bump_height, dithered, fogged, from_srgb, light};

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var contact_shadow: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var contact_shadow_sampler: sampler;

const AMBIENT = 0.42;
const GLASS_ALPHA = 0.1;
// While the field fades, the camera may pass right through it.
const GONE_AT_M = 0.5;
const WHOLE_AT_M = 1.5;

const CARPET = vec3<f32>(38.0, 41.0, 45.0) / 255.0;
const OUTSIDE_RAILS = vec3<f32>(20.0, 22.0, 24.0) / 255.0;
const HALF_FIELD = vec2<f32>(8.27, 4.035);
const CONTACT_SHADOW_SIZE = vec2<f32>(18.0, 9.0);
const CONTACT_SHADOW_STRENGTH = 0.75;

const FOOTPRINT = vec3<f32>(52.0, 56.0, 61.0) / 255.0;

const ROBOT_HALF = 0.438;
const ROBOT_CORNER = 0.06;
const ROBOT_SHADOW_ALPHA = 0.85;
const ROBOT_SHADOW_LIFT = 0.006;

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
    let normal = normalize(in.normal) * select(-1.0, 1.0, is_front);
    let color = in.tint.rgb * mix(1.0, light(normal, AMBIENT), in.tint.a);
    var opacity = in.opacity;
    @if(GLASS)
    opacity *= GLASS_ALPHA;
    @if(FADING)
    opacity *= smoothstep(GONE_AT_M, WHOLE_AT_M, distance(in.world, view.world_position));
    return vec4(dithered(fogged(color, in.world), in.clip.xy), opacity);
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
    world.y = CARPET_Y + ROBOT_SHADOW_LIFT + bump_height(world_from_local[3].xz);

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
    let shadow = textureSampleLevel(
        contact_shadow, contact_shadow_sampler, field / CONTACT_SHADOW_SIZE + 0.5, 0.0
    ).r * CONTACT_SHADOW_STRENGTH;
    return vec4(dithered(fogged(carpet * (1.0 - shadow), in.world), in.clip.xy), in.opacity);
}

@fragment
fn footprint_fragment(in: FlatFragment) -> @location(0) vec4<f32> {
    return vec4(fogged(in.color, in.world), in.opacity);
}

@fragment
fn robot_shadow_fragment(in: FlatFragment) -> @location(0) vec4<f32> {
    let corner = abs(in.local) - (ROBOT_HALF - ROBOT_CORNER);
    let from_edge = length(max(corner, vec2<f32>(0.0))) + min(max(corner.x, corner.y), 0.0) - ROBOT_CORNER;
    let shade = 1.0 - smoothstep(-0.1, 0.34, from_edge);
    return vec4(vec3<f32>(0.0), shade * shade * ROBOT_SHADOW_ALPHA * in.opacity);
}

@fragment
fn depth_only(@location(0) world: vec3<f32>) -> @location(0) vec4<f32> {
    if distance(world, view.world_position) < GONE_AT_M {
        discard;
    }
    return vec4<f32>(0.0);
}
