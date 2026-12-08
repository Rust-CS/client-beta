// Builds the lightmap the world is drawn with from the raw samples of every
// style slot, one atlas texel per fragment, with the integer steps of the
// engine's R_BuildLightMap: sum the samples scaled by their styles, scale
// by the light gamma scale, drop 14 bits, clamp to 10 bits, then look the
// result up in the light gamma table and keep its top 8 bits.

struct Bake {
    // STYLE_COUNT style values in 256ths, four to an element.
    values: array<vec4<u32>, 32>,
    // x: the light gamma scale.
    scale: vec4<u32>,
    // The 1024-entry light gamma table, four to an element.
    table: array<vec4<u32>, 256>,
}

// Match NO_STYLE and FULL_BRIGHT_STYLE in lightmaps.rs.
const NO_STYLE: u32 = 255u;
const FULL_BRIGHT_STYLE: u32 = 254u;
const STYLE_SLOTS: u32 = 4u;
const MAX_LIGHT: u32 = 1023u;

@group(0) @binding(0) var samples: texture_2d_array<f32>;
@group(0) @binding(1) var styles: texture_2d<u32>;
@group(0) @binding(2) var<uniform> bake: Bake;

@vertex
fn vs_bake(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    // One triangle that covers the whole target.
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_bake(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let texel = vec2<i32>(position.xy);
    let texel_styles = textureLoad(styles, texel, 0);

    if texel_styles[0] == FULL_BRIGHT_STYLE {
        return vec4<f32>(1.0);
    }

    var total = vec3<u32>(0u);
    for (var slot = 0u; slot < STYLE_SLOTS; slot++) {
        let style = texel_styles[slot];
        if style == NO_STYLE {
            break;
        }

        let sample = vec3<u32>(round(textureLoad(samples, texel, slot, 0).rgb * 255.0));
        total += sample * bake.values[style / 4u][style % 4u];
    }

    let light = min((total * bake.scale.x) >> vec3<u32>(14u), vec3<u32>(MAX_LIGHT));
    var out = vec3<f32>(0.0);
    for (var channel = 0u; channel < 3u; channel++) {
        let entry = light[channel];
        out[channel] = f32(bake.table[entry / 4u][entry % 4u] >> 2u) / 255.0;
    }

    return vec4<f32>(out, 1.0);
}
