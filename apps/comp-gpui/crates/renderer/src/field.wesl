import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

// How much of the field shows at a point: none of it right at the camera, and nothing
// that stands between the camera and the robot.
fn visibility(position: vec3<f32>) -> f32 {
    let eye = view.world_position;
    let ahead = -normalize(view.world_from_view[2].xyz);
    let offset = position - eye;
    let near = smoothstep(0.8, 2.0, length(offset));

    // The rig always looks at the robot, at about this height, so that is how far away it is.
    let robot_distance = (eye.y - 0.25) / max(-ahead.y, 0.05);
    let along = dot(offset, ahead);
    let from_axis = length(offset - ahead * along);
    let blocking = smoothstep(0.4, 1.2, robot_distance - along)
        * (1.0 - smoothstep(0.7, 1.2, from_axis))
        * smoothstep(0.2, 0.4, position.y);
    return near * (1.0 - blocking);
}

// Solid surfaces dissolve in a fixed pixel pattern, which needs no sorting.
fn dissolve(pixel: vec2<f32>, visibility: f32) {
    let noise = fract(52.9829189 * fract(dot(floor(pixel), vec2(0.06711056, 0.00583715))));
    if visibility <= noise {
        discard;
    }
}

@fragment
fn depth_only(in: VertexOutput) -> @location(0) vec4<f32> {
    dissolve(in.position.xy, visibility(in.world_position.xyz));
    return vec4(0.0);
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    let visible = visibility(in.world_position.xyz);
    @if(!GLASS)
    dissolve(in.position.xy, visible);

    var pbr_input = pbr_input_from_standard_material(in, is_front);
    @if(GLASS)
    pbr_input.material.base_color.a *= visible;

    var out: FragmentOutput;
    out.color = main_pass_post_lighting_processing(pbr_input, apply_pbr_lighting(pbr_input));
    return out;
}
