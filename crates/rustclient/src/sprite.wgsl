// Sprites: textured quads modulated by the render color and blend, with
// the engine's alpha test that drops texels whose alpha ends at 0. Goes
// after light.wgsl.

@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var image_sampler: sampler;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) light_uv: vec2<f32>,
    @location(3) world: vec3<f32>,
}

@vertex
fn vs_main(
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    // Where the surface below has its light, negative for what glows.
    @location(3) light_uv: vec2<f32>,
) -> VertexOut {
    var out: VertexOut;
    out.position = frame.view_projection * vec4<f32>(position, 1.0);
    out.uv = uv;
    out.color = color;
    out.light_uv = light_uv;
    out.world = position;
    return out;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let color = textureSample(image, image_sampler, in.uv) * in.color;
    if color.a <= 0.0 {
        discard;
    }
    if in.light_uv.x < 0.0 {
        return color;
    }
    return vec4<f32>(color.rgb * surface_light(in.light_uv, in.world), color.a);
}
