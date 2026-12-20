struct PathLine {
    // sRGB-encoded color times alpha is what the eye should see; see `fragment`.
    color: vec4<f32>,
    // Meters along the path; nothing is drawn before it.
    start: f32,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> line: PathLine;

// uv is (meters along the path, 0 at the left edge to 1 at the right).
@fragment
fn fragment(@location(2) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let along = clamp((uv.x - line.start) / fwidth(uv.x) + 0.5, 0.0, 1.0);
    let edge = min(uv.y, 1.0 - uv.y);
    let across = clamp(edge / fwidth(uv.y) + 0.5, 0.0, 1.0);
    return vec4(line.color.rgb, line.color.a * along * across);
}
