// A bit per cell of a 32-by-32 grid, set by the original threshold pass.
// The same bytes are a read-only uniform in the subsequent blur passes.
@group(1) @binding(0) var<storage, read_write> lit_cells: array<atomic<u32>, 32>;
@group(1) @binding(1) var<uniform> rows: array<vec4<u32>, 8>;

@fragment
fn fs_extract_cells(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let light = extract_block(p);
    if any(light != vec4<f32>(0.0)) {
        let size = (textureDimensions(source) + vec2<u32>(3)) / 4u;
        let cell = min(vec2<u32>(p.xy * 32.0 / vec2<f32>(size)), vec2<u32>(31));
        atomicOr(&lit_cells[cell.y], 1u << cell.x);
    }
    return light;
}

@vertex
fn vs_lit_rows(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    // One quad per row. Include every texel within the accumulated
    // bilinear support, including clamped samples at the texture edges.
    let y = i / 6u;
    let r = u32(params.w);
    var mask = 0u;
    for (var j = max(y, r) - r; j <= min(y + r, 31u); j++) {
        mask |= rows[j / 4u][j % 4u];
    }
    if mask == 0u {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let lo = max(countTrailingZeros(mask), r) - r;
    let hi = min(32u - countLeadingZeros(mask) + r, 32u);
    let corner = i % 6u;
    let x = select(lo, hi, corner == 1u || corner == 4u || corner == 5u);
    let row = y + u32(corner == 2u || corner == 3u || corner == 5u);
    return vec4<f32>(f32(x) / 16.0 - 1.0, 1.0 - f32(row) / 16.0, 0.0, 1.0);
}
