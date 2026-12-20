import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_functions::get_tag,
    mesh_view_bindings::view,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};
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

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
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
