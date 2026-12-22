import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_bindings::mesh,
    mesh_functions::get_tag,
    pbr_bindings,
};
@if(BINDLESS)
import bevy_pbr::render::pbr_bindings::material_indices;
import package::renderer::look::{CARPET_Y, clay, from_srgb, height_under_robot, tone_mapped};

// Parts low on the robot see little sky, the more so on the carpet.
const LOWEST = 0.5;
const LOWEST_PARKED = 0.8;
const FULLY_OPEN_M = 0.35;
// Everything inside the bumper is lit as if it faced up a little more than it does, which keeps
// the light on its many small faces and holes from turning into speckle.
const INNER_PARTS_FLATTENED = 0.3;

// The mesh tag holds the sRGB color, how far the view is from parked to driving (0 to 127) in
// bits 24 to 30, and whether the part is a bumper in bit 31. `light` is how open to the sky the
// robot stands and how much key light reaches it.
fn clay_color(tag: u32, driving: f32, light: vec2<f32>, position: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    var open = light.x;
    var shading = normal;
    if tag >> 31u == 0u {
        let height = position.y - CARPET_Y - height_under_robot(position.xz);
        open *= mix(mix(LOWEST_PARKED, LOWEST, driving), 1.0, smoothstep(0.0, FULLY_OPEN_M, height));
        shading = normalize(mix(normal, vec3(0.0, 1.0, 0.0), INNER_PARTS_FLATTENED));
    }
    return tone_mapped(clay(from_srgb(unpack4x8unorm(tag).rgb), shading, open, light.y));
}

fn base_color(instance_index: u32) -> vec4<f32> {
    let slot = mesh[instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    @if(BINDLESS)
    let color = pbr_bindings::material_array[material_indices[slot].material].base_color;
    @else
    let color = pbr_bindings::material.base_color;
    return color;
}

fn dissolve_threshold(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(floor(pixel), vec2(0.06711056, 0.00583715))));
}

// An opaque part's alpha is how much of the robot shows and its color the light where it stands,
// which `robot_look.rs` sets.
@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    let base = base_color(in.instance_index);
    @if(!GLASS)
    if dissolve_threshold(in.position.xy) >= base.a {
        discard;
    }
    let tag = get_tag(in.instance_index);
    let driving = f32((tag >> 24u) & 127u) / 127.0;
    let normal = normalize(in.world_normal) * select(-1.0, 1.0, is_front);
    var out: FragmentOutput;
    out.color = vec4(clay_color(tag, driving, base.rg, in.world_position.xyz, normal), 1.0);
    @if(GLASS)
    out.color.a = base.a;
    return out;
}
