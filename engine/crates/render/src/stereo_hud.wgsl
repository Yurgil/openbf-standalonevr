struct Plane {
    eye_from_plane: mat4x4<f32>,
    uv_bounds: vec4<f32>,
    visor: vec4<f32>,
};

@group(0) @binding(0) var<uniform> planes: array<Plane, 2>;
@group(1) @binding(0) var hud: texture_2d<f32>;
@group(1) @binding(1) var hud_sampler: sampler;

struct PlaneVertex {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) bounds: vec4<f32>,
};

@vertex
fn vs_hud_plane(@builtin(vertex_index) i: u32, @builtin(instance_index) layer: u32) -> PlaneVertex {
    let uvs = array<vec2<f32>, 6>(
        vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0),
        vec2(0.0, 1.0), vec2(1.0, 0.0), vec2(1.0, 1.0),
    );
    var uv = uvs[i % 6u];
    let plane = planes[layer];
    var position: vec3<f32>;
    if layer == 0u {
        const columns = 16u;
        const rows = 12u;
        let cell = i / 6u;
        uv = (uv + vec2<f32>(f32(cell % columns), f32(cell / columns))) /
            vec2<f32>(f32(columns), f32(rows));
        let tangent = vec2(uv.x - 0.5, 0.5 - uv.y) * plane.visor.xy;
        position = normalize(vec3(tangent, -plane.visor.z)) * plane.visor.z;
    } else {
        // The reticle remains a separate planar tile at its aim depth.
        position = vec3(uv.x - 0.5, 0.5 - uv.y, 0.0);
    }
    let bounds = plane.uv_bounds;
    return PlaneVertex(
        plane.eye_from_plane * vec4(position, 1.0),
        mix(bounds.xy, bounds.zw, uv),
        bounds,
    );
}

@fragment
fn fs_hud_plane(v: PlaneVertex) -> @location(0) vec4<f32> {
    let half_texel = 0.5 / vec2<f32>(textureDimensions(hud));
    return textureSample(hud, hud_sampler, clamp(v.uv, v.bounds.xy + half_texel, v.bounds.zw - half_texel));
}
