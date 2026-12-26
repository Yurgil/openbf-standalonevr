// ── Laser bolts (`bolt.rs`, card FXB) ───────────────────────────────────────
// Appended after `grass.wgsl`: the bolts ride `vs_grass` with world-space
// vertices and one identity instance. GS MODULATE with TCC: colour =
// texel × the vertex colour (1.0 = 0x80), alpha = texel alpha × the vertex
// alpha; unlit and NEVER fogged (PRIM without FGE, re-bolt §3.3). The core
// composites source-over (ALPHA 0x44); the glow adds Cs·As (0x48), written
// premultiplied for the (One, One) blend.

fn bolt_texel(in: GrassOut) -> vec4<f32> {
    let texel = textureSample(t_color, s_color, in.uv);
    let rgb = min(texel.rgb * srgb_to_linear(in.color.rgb), vec3<f32>(1.0));
    return vec4<f32>(rgb, texel.a * in.color.a);
}

@fragment
fn fs_bolt_core(in: GrassOut) -> @location(0) vec4<f32> {
    let c = bolt_texel(in);
    if c.a <= 0.0 {
        discard;
    }
    return stored(c);
}

@fragment
fn fs_atmosphere(in: GrassOut) -> @location(0) vec4<f32> {
    let texel = textureSample(t_color, s_color, in.uv);
    let rgb = srgb_to_linear(linear_to_srgb(texel.rgb) * in.color.rgb);
    let alpha = texel.a * in.color.a;
    return stored(vec4(rgb * alpha, alpha));
}

@fragment
fn fs_bolt_glow(in: GrassOut) -> @location(0) vec4<f32> {
    let c = bolt_texel(in);
    if c.a <= 0.0 {
        discard;
    }
    if HDR {
        return stored(c);
    }
    return vec4<f32>(c.rgb * c.a, c.a);
}

@fragment
fn fs_bloom_particle(in: GrassOut) -> @location(0) vec4<f32> {
    let texel = textureSample(t_color, s_color, in.uv);
    let alpha = texel.a * in.color.a;
    if alpha == 0.0 || all(texel.rgb == vec3<f32>(0.0)) {
        discard;
    }
    let rgb = min(texel.rgb * srgb_to_linear(in.color.rgb), vec3<f32>(1.0));
    return vec4<f32>(linear_to_srgb(rgb) * alpha * 0.5, 1.0);
}

@fragment
fn fs_leaf_particle(in: GrassOut) -> @location(0) vec4<f32> {
    let c = bolt_texel(in);
    if c.a <= 0.25 {
        discard;
    }
    return stored(c);
}

@fragment
fn fs_bolt_solid(in: GrassOut) -> @location(0) vec4<f32> {
    return stored(vec4<f32>(bolt_texel(in).rgb, 1.0));
}

fn display_texel(in: GrassOut) -> vec4<f32> {
    let texel = textureSample(t_color, s_color, in.uv);
    let rgb = linear_to_srgb(texel.rgb) * in.color.rgb;
    return vec4<f32>(rgb, texel.a * in.color.a);
}

@fragment
fn fs_bolt_core_display(in: GrassOut) -> @location(0) vec4<f32> {
    let c = display_texel(in);
    if c.a <= 0.0 {
        discard;
    }
    return c;
}

@fragment
fn fs_bolt_glow_display(in: GrassOut) -> @location(0) vec4<f32> {
    let c = display_texel(in);
    if c.a <= 0.0 {
        discard;
    }
    return vec4<f32>(c.rgb * c.a, c.a);
}

@fragment
fn fs_leaf_particle_display(in: GrassOut) -> @location(0) vec4<f32> {
    let c = display_texel(in);
    if c.a <= 0.25 {
        discard;
    }
    return c;
}

@fragment
fn fs_bolt_solid_display(in: GrassOut) -> @location(0) vec4<f32> {
    return vec4<f32>(display_texel(in).rgb, 1.0);
}

// In stereo the same additive sprite contributes both display colour and
// unclipped light. Keep the two different transfer functions and blends.
struct LightAndColor {
    @location(0) light: vec4<f32>,
    @location(1) color: vec4<f32>,
}

@group(2) @binding(3) var bloom_depth: texture_depth_2d;

fn glow_both(in: GrassOut, linear_tint: vec3<f32>) -> LightAndColor {
    let t = textureSample(t_color, s_color, in.uv);
    let a = t.a * in.color.a;
    if a == 0.0 || all(t.rgb == vec3<f32>(0.0)) {
        discard;
    }
    let lit = min(t.rgb * linear_tint, vec3<f32>(1.0));
    // Hardware tests GreaterEqual for light. The original display
    // uses Greater, so zero just that additive output on a depth tie.
    let depth = textureLoad(bloom_depth, vec2<i32>(in.clip_pos.xy), 0);
    let visible = in.clip_pos.z > depth;
    let display = linear_to_srgb(t.rgb) * in.color.rgb;
    return LightAndColor(
        vec4<f32>(linear_to_srgb(lit) * a * 0.5, 1.0),
        vec4<f32>(select(vec3<f32>(0.0), display * a, visible), a));
}

@fragment
fn fs_glow_both(in: GrassOut) -> LightAndColor {
    return glow_both(in, srgb_to_linear(in.color.rgb));
}

@fragment
fn fs_core_second(in: GrassOut) -> @location(1) vec4<f32> {
    let c = display_texel(in);
    if c.a <= 0.0 { discard; }
    return c;
}

@fragment
fn fs_cutout_second(in: GrassOut) -> @location(1) vec4<f32> {
    let c = display_texel(in);
    if c.a <= 0.25 { discard; }
    return c;
}

@fragment
fn fs_atmosphere_second(in: GrassOut) -> @location(1) vec4<f32> {
    let c = display_texel(in);
    if c.a <= 0.0 { discard; }
    return vec4<f32>(c.rgb * c.a, c.a);
}

@vertex
fn vs_glow_tint(in: GrassIn) -> GrassOut {
    var out: GrassOut;
    out.clip_pos = globals.view_proj * vec4<f32>(in.position, 1.0);
    out.color = in.color;
    out.uv = in.uv;
    out.params = vec4<f32>(srgb_to_linear(in.color.rgb), 0.0);
    return out;
}

@fragment
fn fs_glow_both_tint(in: GrassOut) -> LightAndColor {
    return glow_both(in, in.params.rgb);
}
