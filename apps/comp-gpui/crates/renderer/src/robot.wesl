import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_bindings::mesh,
    mesh_functions::get_tag,
    mesh_view_bindings::view,
    pbr_bindings,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};
@if(BINDLESS)
import bevy_pbr::render::pbr_bindings::material_indices;
import package::renderer::look::{CARPET_Y, KEY_DIRECTION, from_srgb, height_under_robot, light};

const AMBIENT = 0.45;
const SHINE = 0.08;
const SHINE_POWER = 24.0;
// Parts low in the frame get little light.
const LOWEST = 0.45;
const FULLY_LIT_M = 0.35;

// The mesh tag holds the sRGB color to drive in, how much of the driving look shows (0 to 127)
// in bits 24 to 30, and whether the part is a bumper in bit 31.
fn driving_color(tag: u32, position: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    var color = from_srgb(unpack4x8unorm(tag).rgb) * light(normal, AMBIENT);
    if tag >> 31u == 0u {
        let height = position.y - CARPET_Y - height_under_robot(position.xz);
        color *= mix(LOWEST, 1.0, smoothstep(0.0, FULLY_LIT_M, height));
    }
    let halfway = normalize(normalize(view.world_position - position) + KEY_DIRECTION);
    return color + SHINE * pow(max(dot(normal, halfway), 0.0), SHINE_POWER);
}

// An opaque part's alpha is how much of the robot shows, which `robot_look.rs` sets.
fn shown(instance_index: u32) -> f32 {
    let slot = mesh[instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    @if(BINDLESS)
    let color = pbr_bindings::material_array[material_indices[slot].material].base_color;
    @else
    let color = pbr_bindings::material.base_color;
    return color.a;
}

fn dissolve_threshold(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(floor(pixel), vec2(0.06711056, 0.00583715))));
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    @if(!GLASS)
    if dissolve_threshold(in.position.xy) >= shown(in.instance_index) {
        discard;
    }
    let tag = get_tag(in.instance_index);
    let driving = f32((tag >> 24u) & 127u) / 127.0;
    var color = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    @if(GLASS)
    color.a = pbr_input_from_standard_material(in, is_front).material.base_color.a;

    if driving < 1.0 {
        let parked = pbr_input_from_standard_material(in, is_front);
        color = main_pass_post_lighting_processing(parked, apply_pbr_lighting(parked));
    }
    if driving > 0.0 {
        let normal = normalize(in.world_normal) * select(-1.0, 1.0, is_front);
        color = vec4(mix(color.rgb, driving_color(tag, in.world_position.xyz, normal), driving), color.a);
    }
    var out: FragmentOutput;
    out.color = color;
    return out;
}
