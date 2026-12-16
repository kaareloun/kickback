import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

struct PostSettings {
    time: f32,
    damage: f32,
    dead: f32,
    _pad: f32,
}

@group(0) @binding(0) var screen: texture_2d<f32>;
@group(0) @binding(1) var screen_sampler: sampler;
@group(0) @binding(2) var<uniform> settings: PostSettings;

const SHADOW_TINT: vec3<f32> = vec3(-0.028, 0.006, 0.032);
const HIGHLIGHT_TINT: vec3<f32> = vec3(0.035, 0.012, -0.03);

fn hash(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2(0.1031, 0.1030));
    q += dot(q, q.yx + 33.33);
    return fract((q.x + q.y) * q.x);
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3(0.2126, 0.7152, 0.0722));
}

@fragment
fn fragment(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(screen));
    let c = in.uv - 0.5;
    let edge = length(c * vec2(size.x / size.y, 1.0));

    // Three taps: red and blue pulled apart toward the edges, more on a hit.
    let ca = c * dot(c, c) * (0.007 + settings.damage * 0.03);
    let lin = vec3(
        textureSample(screen, screen_sampler, in.uv - ca).r,
        textureSample(screen, screen_sampler, in.uv).g,
        textureSample(screen, screen_sampler, in.uv + ca).b,
    );

    // Grade in gamma space: teal shadows, warm highlights, a soft S-curve.
    var col = pow(max(lin, vec3(0.0)), vec3(1.0 / 2.2));
    let tone = luma(col);
    col += SHADOW_TINT * smoothstep(0.0, 0.1, tone) * (1.0 - smoothstep(0.1, 0.5, tone)) + HIGHLIGHT_TINT * smoothstep(0.4, 0.9, tone);
    col = mix(col, col * col * (3.0 - 2.0 * col), 0.2);
    col = mix(vec3(luma(col)), col, 1.06 - settings.dead * 0.92);
    col *= 1.0 - settings.dead * 0.18;

    let vignette = smoothstep(0.42, 1.05, edge);
    col *= 1.0 - vignette * (0.38 + settings.dead * 0.25);
    col = mix(col, vec3(0.45, 0.02, 0.03), smoothstep(0.6, 1.1, edge) * settings.damage * 0.6);

    // Grain is stronger in the mid tones, like film.
    let frame = floor(settings.time * 24.0);
    let grain = hash(in.position.xy + frame * vec2(37.0, 17.0)) - 0.5;
    let l = luma(col);
    col += grain * 0.028 * (1.0 - abs(l - 0.45) * 1.4);

    return vec4(pow(clamp(col, vec3(0.0), vec3(1.0)), vec3(2.2)), 1.0);
}
