// Studio models: vertices bound rigidly to bones, lit per vertex the way
// the engine's R_StudioLighting does, then the light gamma table. Chrome
// skins get view-dependent UVs the way R_StudioSetupChrome does.

struct Frame {
    view_projection: mat4x4<f32>,
    view_origin: vec4<f32>,
    view_right: vec4<f32>,
}

struct Instance {
    // The direction the light travels in, xyz.
    light_direction: vec4<f32>,
    // Light color with its brightest channel 1, and the alpha in w.
    light_color: vec4<f32>,
    // x ambient, y shade, z lambert.
    light: vec4<f32>,
    // x: the first bone of this instance in `bones`. y: how far a glow
    // shell stands off the model, as float bits, 0 for none.
    bone_base: vec4<u32>,
}

// Match studio::texture_flags.
const FLAT_SHADE: u32 = 0x0001u;
const CHROME: u32 = 0x0002u;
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
// The skin's size in the texels its coordinates count.
@group(1) @binding(2) var<uniform> skin_size: vec4<f32>;

@group(2) @binding(0) var<uniform> instance: Instance;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) texel: vec2<f32>,
    @location(1) color: vec3<f32>,
}

fn bone_at(bone: u32) -> u32 {
    return (instance.bone_base.x + bone) * 3u;
}

fn bone_transform(bone: u32, point: vec4<f32>) -> vec3<f32> {
    let at = bone_at(bone);
    return vec3<f32>(dot(bones[at], point), dot(bones[at + 1u], point), dot(bones[at + 2u], point));
}

fn bone_origin(bone: u32) -> vec3<f32> {
    let at = bone_at(bone);
    return vec3<f32>(bones[at].w, bones[at + 1u].w, bones[at + 2u].w);
}

// Inverse-rotate a world vector into the bone's local space.
fn bone_irotate(bone: u32, v: vec3<f32>) -> vec3<f32> {
    let at = bone_at(bone);
    return vec3<f32>(
        bones[at].x * v.x + bones[at + 1u].x * v.y + bones[at + 2u].x * v.z,
        bones[at].y * v.x + bones[at + 1u].y * v.y + bones[at + 2u].y * v.z,
        bones[at].z * v.x + bones[at + 1u].z * v.y + bones[at + 2u].z * v.z,
    );
}

fn chrome_texel(normal_bone: u32, normal: vec3<f32>) -> vec2<f32> {
    var tmp = bone_origin(normal_bone) - frame.view_origin.xyz;
    // Do not name locals `length` — naga 31 rejects shadowing the builtin.
    let tmp_len = max(length(tmp), 0.0001);
    tmp = tmp / tmp_len;

    var chromeup = cross(tmp, frame.view_right.xyz);
    let up_len = max(length(chromeup), 0.0001);
    chromeup = chromeup / up_len;

    var chromeright = cross(chromeup, tmp);
    let right_len = max(length(chromeright), 0.0001);
    chromeright = chromeright / right_len;

    let chromeup_bone = bone_irotate(normal_bone, chromeup);
    let chromeright_bone = bone_irotate(normal_bone, chromeright);

    return vec2<f32>(
        (dot(normal, chromeright_bone) + 1.0) * 32.0,
        (dot(normal, chromeup_bone) + 1.0) * 32.0,
    );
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
    var world = bone_transform(bone_of.x, vec4<f32>(position, 1.0));
    let world_normal = bone_transform(bone_of.y, vec4<f32>(normal, 0.0));

    let shell = bitcast<f32>(instance.bone_base.y);
    world += world_normal * shell;

    var out: VertexOut;
    out.position = frame.view_projection * vec4<f32>(world, 1.0);
    if (flags & CHROME) != 0u || shell != 0.0 {
        out.texel = chrome_texel(bone_of.y, normal);
    } else {
        out.texel = texel;
    }
    out.color = instance.light_color.rgb * illumination(world_normal, flags);
    return out;
}

fn sample_skin(texel: vec2<f32>) -> vec4<f32> {
    return textureSample(skin, skin_sampler, texel / skin_size.xy);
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
