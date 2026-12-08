struct Frame {
    view_projection: mat4x4<f32>,
    camera: vec4<f32>,
    // Seconds in x, dlight count in y, fog density in z.
    clock: vec4<f32>,
    fog_color: vec4<f32>,
}

// How the current entity draws, matching EntityUniform in renderer.rs.
struct Entity {
    transform: mat4x4<f32>,
    // Multiplies the texture; alpha is the opacity.
    color: vec4<f32>,
    // x: wave height, y: conveyor speed in texels a second,
    // z: 1 to apply lightmaps, w: alpha test threshold.
    params: vec4<f32>,
}

// Match `kind` in mesh.rs.
const KIND_WATER: u32 = 1u;
const KIND_CONVEYOR: u32 = 2u;

// The engine's turbulence table: 256 steps of a sine 8 texels high, indexed
// by a truncated angle in 256ths of a turn.
const TURB_SCALE: f32 = 40.743664; // 256 / (2 * pi)
const TURB_STEP: f32 = 0.024543693; // 2 * pi / 256
// Liquids repeat every 64 texels whatever the texture's size.
const WARP_REPEAT: f32 = 64.0;

@group(0) @binding(0) var<uniform> frame: Frame;
// Built from the style slots by lightmap.wgsl.
@group(0) @binding(1) var lightmap_texture: texture_2d<f32>;
@group(0) @binding(2) var lightmap_sampler: sampler;

@group(1) @binding(0) var surface_texture: texture_2d<f32>;
@group(1) @binding(1) var surface_sampler: sampler;

@group(2) @binding(0) var<uniform> entity: Entity;

struct DLight {
    origin: vec3<f32>,
    radius: f32,
    color: vec3<f32>,
    _pad: f32,
}

// Matches `MAX_WORLD_DLIGHTS` / `MAX_DLIGHTS` in renderer.rs / dlights.rs.
@group(0) @binding(3) var<storage, read> dlights: array<DLight, 64>;

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) light_uv: vec2<f32>,
    @location(2) world: vec3<f32>,
}

fn turbsin(angle: f32) -> f32 {
    let step = i32(angle) & 255;
    return 8.0 * sin(f32(step) * TURB_STEP);
}

@vertex
fn vs_main(
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) light_uv: vec2<f32>,
    @location(3) kind: u32,
    @location(4) texel_width: f32,
) -> VertexOut {
    let time = frame.clock.x;
    var local = position;
    var texture_uv = uv;

    if kind == KIND_WATER {
        // EmitWaterPolys: waves bend away from the eye, so the surface
        // flips their sign when the eye is below it.
        var wave_height = entity.params.x;
        if position.z >= frame.camera.z {
            wave_height = -wave_height;
        }
        if wave_height != 0.0 {
            var height = turbsin(time * 160.0 + position.y + position.x) + 8.0;
            height += (turbsin(position.x * 5.0 + time * 171.0 - position.y) + 8.0) * 0.8;
            local.z = height * wave_height + position.z;
        }

        let s = uv.x + turbsin((uv.y * 0.125 + time) * TURB_SCALE);
        let t = uv.y + turbsin((uv.x * 0.125 + time) * TURB_SCALE);
        texture_uv = vec2<f32>(s, t) / WARP_REPEAT;
    } else if kind == KIND_CONVEYOR {
        // Moves against positive speeds, along negative ones.
        let speed = entity.params.y;
        let direction = select(1.0, -1.0, speed >= 0.0);
        texture_uv.x += fract(time * direction * abs(speed) * texel_width);
    }

    let world = entity.transform * vec4<f32>(local, 1.0);
    var out: VertexOut;
    out.clip = frame.view_projection * world;
    out.uv = texture_uv;
    out.light_uv = light_uv;
    out.world = world.xyz;
    return out;
}

fn dlight_add(world: vec3<f32>) -> vec3<f32> {
    // Approximate `R_AddDynamicLights`: inverse-square within the radius,
    // scaled like lightmap luxels rather than a soft additive blob.
    var add = vec3<f32>(0.0);
    let count = u32(frame.clock.y);
    for (var i = 0u; i < count; i++) {
        let light = dlights[i];
        let dist = distance(world, light.origin);
        if dist < light.radius && light.radius > 0.0 {
            let atten = 1.0 / (1.0 + dist * dist * (1.0 / (light.radius * light.radius)));
            let edge = 1.0 - dist / light.radius;
            add += light.color * (atten * edge);
        }
    }
    return add;
}

fn apply_fog(color: vec3<f32>, world: vec3<f32>) -> vec3<f32> {
    let density = frame.clock.z;
    if density <= 0.0 {
        return color;
    }
    let dist = distance(world, frame.camera.xyz);
    let factor = clamp(exp(-density * dist * 0.001), 0.0, 1.0);
    return mix(frame.fog_color.xyz, color, factor);
}

fn light(in: VertexOut) -> vec3<f32> {
    if entity.params.z < 0.5 {
        return vec3<f32>(1.0) + dlight_add(in.world);
    }
    return textureSample(lightmap_texture, lightmap_sampler, in.light_uv).rgb
        + dlight_add(in.world);
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let color = textureSample(surface_texture, surface_sampler, in.uv);
    let lit = apply_fog(color.rgb * light(in) * entity.color.rgb, in.world);
    return vec4<f32>(lit, color.a * entity.color.a);
}

@fragment
fn fs_masked(in: VertexOut) -> @location(0) vec4<f32> {
    let color = textureSample(surface_texture, surface_sampler, in.uv);
    if color.a <= entity.params.w {
        discard;
    }
    let lit = apply_fog(color.rgb * light(in) * entity.color.rgb, in.world);
    return vec4<f32>(lit, 1.0);
}

// kRenderTransColor: the brush in one flat color, no texture or light.
@fragment
fn fs_color(in: VertexOut) -> @location(0) vec4<f32> {
    return entity.color;
}

@group(1) @binding(0) var sky_texture: texture_2d_array<f32>;
@group(1) @binding(1) var sky_sampler: sampler;

struct SkyOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) direction: vec3<f32>,
}

@vertex
fn vs_sky(
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) light_uv: vec2<f32>,
) -> SkyOut {
    var out: SkyOut;
    out.clip = frame.view_projection * vec4<f32>(position, 1.0);
    out.direction = position - frame.camera.xyz;
    return out;
}

// Picks the sky side the view direction points at and the spot on it.
// `s` and `t` run from -1 to 1 across a side; `t` grows upwards on the four
// walls. Layers are rt, lf, bk, ft, up, dn: +X, -X, +Y, -Y, +Z, -Z.
@fragment
fn fs_sky(in: SkyOut) -> @location(0) vec4<f32> {
    let d = in.direction;
    let a = abs(d);

    var layer: i32;
    var st: vec2<f32>;
    if a.x >= a.y && a.x >= a.z {
        if d.x > 0.0 {
            layer = 0;
            st = vec2<f32>(-d.y, d.z) / a.x;
        } else {
            layer = 1;
            st = vec2<f32>(d.y, d.z) / a.x;
        }
    } else if a.y >= a.z {
        if d.y > 0.0 {
            layer = 2;
            st = vec2<f32>(d.x, d.z) / a.y;
        } else {
            layer = 3;
            st = vec2<f32>(-d.x, d.z) / a.y;
        }
    } else if d.z > 0.0 {
        layer = 4;
        st = vec2<f32>(-d.y, -d.x) / a.z;
    } else {
        layer = 5;
        st = vec2<f32>(-d.y, d.x) / a.z;
    }

    let uv = vec2<f32>(st.x + 1.0, 1.0 - st.y) * 0.5;
    return vec4<f32>(textureSampleLevel(sky_texture, sky_sampler, uv, layer, 0.0).rgb, 1.0);
}
