// What the world and the things on its surfaces are lit with. Goes before
// the shaders that draw them.

struct Frame {
    view_projection: mat4x4<f32>,
    camera: vec4<f32>,
    // Seconds in x, dlight count in y, fog density in z.
    clock: vec4<f32>,
    fog_color: vec4<f32>,
}

@group(0) @binding(0) var<uniform> frame: Frame;
// Built from the style slots by lightmap.wgsl.
@group(0) @binding(1) var lightmap_texture: texture_2d<f32>;
@group(0) @binding(2) var lightmap_sampler: sampler;

struct DLight {
    origin: vec3<f32>,
    radius: f32,
    color: vec3<f32>,
    _pad: f32,
}

// Matches `MAX_WORLD_DLIGHTS` / `MAX_DLIGHTS` in renderer.rs / dlights.rs.
@group(0) @binding(3) var<storage, read> dlights: array<DLight, 64>;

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

fn surface_light(light_uv: vec2<f32>, world: vec3<f32>) -> vec3<f32> {
    return textureSampleLevel(lightmap_texture, lightmap_sampler, light_uv, 0.0).rgb
        + dlight_add(world);
}
