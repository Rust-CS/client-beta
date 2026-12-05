struct Frame {
    view_projection: mat4x4<f32>,
}

@group(0) @binding(0) var<uniform> frame: Frame;

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
}

@vertex
fn vs_main(@location(0) position: vec3<f32>, @location(1) normal: vec3<f32>) -> VertexOut {
    var out: VertexOut;
    out.clip = frame.view_projection * vec4<f32>(position, 1.0);
    out.normal = normal;
    return out;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    // The winding of BSP faces is not settled yet, so light both sides.
    let light = normalize(vec3<f32>(0.4, 0.25, 0.9));
    let shade = 0.35 + 0.65 * abs(dot(in.normal, light));

    // Floors and ceilings warmer than walls, to read the layout at a glance.
    let flatness = abs(in.normal.z);
    let tint = mix(vec3<f32>(0.78, 0.74, 0.68), vec3<f32>(0.86, 0.72, 0.52), flatness);

    return vec4<f32>(tint * shade, 1.0);
}
