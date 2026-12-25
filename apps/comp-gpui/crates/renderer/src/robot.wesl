import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_bindings::mesh,
    mesh_functions::get_tag,
    mesh_view_bindings::view,
    pbr_bindings,
};
@if(BINDLESS)
import bevy_pbr::render::pbr_bindings::material_indices;
import package::renderer::look::{CARPET_Y, KEY_DIRECTION, clay, from_srgb, height_under_robot, tone_mapped};

// Parts low on the robot see little sky, the more so on the carpet.
const LOWEST = 0.5;
const LOWEST_PARKED = 0.8;
const FULLY_OPEN_M = 0.35;
// Everything inside the bumper is lit as if it faced up a little more than it does, which keeps
// the light on its many small faces and holes from turning into speckle.
const INNER_PARTS_FLATTENED = 0.1;
const SHINE = 0.08;
const SHINE_POWER = 24.0;

// `light` is how open to the sky the robot stands and how much key light reaches it. The
// bumper's top shows its own color in full light.
fn clay_color(albedo: vec3<f32>, is_bumper: bool, driving: f32, light: vec2<f32>, position: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    if is_bumper {
        let top = clay(vec3(1.0), vec3(0.0, 1.0, 0.0), 1.0, 1.0);
        return tone_mapped(clay(albedo / top, normal, light.x, light.y));
    }
    let height = position.y - CARPET_Y - driving * height_under_robot(position.xz);
    let open = light.x * mix(mix(LOWEST_PARKED, LOWEST, driving), 1.0, smoothstep(0.0, FULLY_OPEN_M, height));
    let shading = normalize(mix(normal, vec3(0.0, 1.0, 0.0), INNER_PARTS_FLATTENED));
    let halfway = normalize(normalize(view.world_position - position) + KEY_DIRECTION);
    let shine = SHINE * light.y * pow(max(dot(shading, halfway), 0.0), SHINE_POWER);
    return tone_mapped(clay(albedo, shading, open, light.y) + shine);
}

struct Paint {
    base: vec4<f32>,
    light: vec2<f32>,
}

fn paint(instance_index: u32) -> Paint {
    let slot = mesh[instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    @if(BINDLESS)
    let material = pbr_bindings::material_array[material_indices[slot].material];
    @else
    let material = pbr_bindings::material;
    return Paint(material.base_color, material.emissive.rg);
}

fn dissolve_threshold(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(floor(pixel), vec2(0.06711056, 0.00583715))));
}

// The mesh tag holds the sRGB color to drive in, how far the view is from parked to driving (0 to
// 127) in bits 24 to 30, and whether the part is a bumper in bit 31. An opaque part's alpha is how
// much of the robot shows and its emissive color the light where it stands, which
// `robot_look.rs` sets.
@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    let paint = paint(in.instance_index);
    @if(DISSOLVING)
    if dissolve_threshold(in.position.xy) >= paint.base.a {
        discard;
    }
    let tag = get_tag(in.instance_index);
    let driving = f32((tag >> 24u) & 127u) / 127.0;
    let albedo = mix(paint.base.rgb, from_srgb(unpack4x8unorm(tag).rgb), driving);
    let normal = normalize(in.world_normal) * select(-1.0, 1.0, is_front);
    var out: FragmentOutput;
    out.color = vec4(clay_color(albedo, tag >> 31u != 0u, driving, paint.light, in.world_position.xyz, normal), 1.0);
    @if(GLASS)
    out.color.a = paint.base.a;
    return out;
}
