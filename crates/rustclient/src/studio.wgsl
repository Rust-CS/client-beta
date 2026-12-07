// Studio models: vertices bound rigidly to bones, lit per vertex the way
// the engine's R_StudioLighting does, then the light gamma table.

struct Frame {
    view_projection: mat4x4<f32>,
}

struct Instance {
    // The direction the light travels in, xyz.
    light_direction: vec4<f32>,
    // Light color with its brightest channel 1, and the alpha in w.
    light_color: vec4<f32>,
    // x ambient, y shade, z lambert.
    light: vec4<f32>,
    // x: the first bone of this instance in `bones`.
    bone_base: vec4<u32>,
}

// Match studio::texture_flags.
const FLAT_SHADE: u32 = 0x0001u;
const FULL_BRIGHT: u32 = 0x0004u;
const MAX_ILLUMINATION: f32 = 255.0;
const MASK_THRESHOLD: f32 = 0.5;

@group(0) @binding(0) var<uniform> frame: Frame;
// The 1024-entry light gamma table.
@group(0) @binding(1) var<storage, read> light_gamma: array<u32>;
// Three rows of a 3x4 matrix per bone.
@group(0) @binding(2) var<storage, read> bones: array<vec4<f32>>;

@group(1) @binding(0) var skin: texture_2d<f32>;
@group(1) @binding(1) var skin_sampler: sampler;

@group(2) @binding(0) var<uniform> instance: Instance;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) texel: vec2<f32>,
    @location(1) color: vec3<f32>,
}

fn bone_transform(bone: u32, point: vec4<f32>) -> vec3<f32> {
    let at = (instance.bone_base.x + bone) * 3u;
    return vec3<f32>(dot(bones[at], point), dot(bones[at + 1u], point), dot(bones[at + 2u], point));
}

fn illumination(normal: vec3<f32>, flags: u32) -> f32 {
    if (flags & FULL_BRIGHT) != 0u {
        return 1.0;
    }

    let ambient = instance.light.x;
    let shade = instance.light.y;
    var illum = ambient;
    if (flags & FLAT_SHADE) != 0u {
        illum += shade * 0.8;
    } else {
        // -1 when the normal faces the light, 1 when it faces away.
        var light_cos = min(dot(normal, instance.light_direction.xyz), 1.0);
        illum += shade;

        let lambert = instance.light.z;
        light_cos = (light_cos + (lambert - 1.0)) / lambert;
        if light_cos > 0.0 {
            illum -= shade * light_cos;
        }
        illum = max(illum, 0.0);
    }

    illum = min(illum, MAX_ILLUMINATION);
    return f32(light_gamma[u32(illum * 4.0)]) / 1023.0;
}

@vertex
fn vs_main(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) texel: vec2<f32>,
    @location(3) bone_of: vec2<u32>,
    @location(4) flags: u32,
) -> VertexOut {
    let world = bone_transform(bone_of.x, vec4<f32>(position, 1.0));
    let world_normal = bone_transform(bone_of.y, vec4<f32>(normal, 0.0));

    var out: VertexOut;
    out.position = frame.view_projection * vec4<f32>(world, 1.0);
    out.texel = texel;
    out.color = instance.light_color.rgb * illumination(world_normal, flags);
    return out;
}

fn sample_skin(texel: vec2<f32>) -> vec4<f32> {
    return textureSample(skin, skin_sampler, texel / vec2<f32>(textureDimensions(skin, 0)));
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let texel = sample_skin(in.texel);
    return vec4<f32>(texel.rgb * in.color, instance.light_color.a);
}

@fragment
fn fs_masked(in: VertexOut) -> @location(0) vec4<f32> {
    let texel = sample_skin(in.texel);
    if texel.a < MASK_THRESHOLD {
        discard;
    }
    return vec4<f32>(texel.rgb * in.color, instance.light_color.a);
}
