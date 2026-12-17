import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

struct PostSettings {
    time: f32,
    damage: f32,
    dead: f32,
    low_health: f32,
    hit_dir: vec2<f32>,
    smoke: f32,
    whiteout: f32,
    cinematic: f32,
    sun: vec2<f32>,
    aspect: f32,
    rain: f32,
    heat: array<vec4<f32>, 4>,
}

@group(0) @binding(0) var screen: texture_2d<f32>;
@group(0) @binding(1) var screen_sampler: sampler;
@group(0) @binding(2) var<uniform> settings: PostSettings;

const SHADOW_TINT: vec3<f32> = vec3(-0.034, 0.002, 0.044);
const HIGHLIGHT_TINT: vec3<f32> = vec3(0.045, 0.014, -0.036);

fn hash(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2(0.1031, 0.1030));
    q += dot(q, q.yx + 33.33);
    return fract((q.x + q.y) * q.x);
}

fn noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(i), hash(i + vec2(1.0, 0.0)), u.x), mix(hash(i + vec2(0.0, 1.0)), hash(i + vec2(1.0, 1.0)), u.x), u.y);
}

// Rain drops on the lens: each cell may hold a drop that sits, then slides down and is gone.
// Returns the uv shift of the bent picture under the drops and how much of a drop rim is here.
fn lens_drops(uv: vec2<f32>) -> vec3<f32> {
    var shift = vec2(0.0);
    var rim = 0.0;
    for (var layer = 0; layer < 2; layer++) {
        let scale = 7.0 + f32(layer) * 6.0;
        let p = uv * vec2(settings.aspect, 1.0) * scale;
        let cell = floor(p);
        let h = hash(cell + f32(layer) * 17.3);
        if h > settings.rain * 0.3 {
            continue;
        }
        let life = fract(settings.time * (0.08 + 0.1 * hash(cell + 5.1)) + h * 13.0);
        var center = vec2(hash(cell + 2.7), hash(cell + 9.4)) * 0.6 - 0.3;
        center.y += smoothstep(0.6, 1.0, life) * 0.9;
        let r = (0.1 + 0.14 * hash(cell + 4.4)) * (1.0 - smoothstep(0.85, 1.0, life));
        let d = (fract(p) - 0.5 - center) * vec2(1.0, 0.8);
        let k = length(d) / max(r, 1e-3);
        if k < 1.0 {
            shift += d / max(r, 1e-3) * sqrt(1.0 - k * k) * -0.012 / scale * 7.0;
            rim += smoothstep(0.75, 1.0, k) * 0.5;
        }
    }
    return vec3(shift, rim);
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3(0.2126, 0.7152, 0.0722));
}

@fragment
fn fragment(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(screen));
    let c = in.uv - 0.5;
    let edge = length(c * vec2(size.x / size.y, 1.0));

    let texel = 1.0 / size;
    var uv = in.uv;
    // Ultra: the air over a fresh blast shimmers.
    if settings.cinematic > 0.5 {
        var shove = vec2(0.0);
        for (var i = 0; i < 4; i++) {
            let h = settings.heat[i];
            if h.w > 0.0 {
                let d = length((in.uv - h.xy) * vec2(settings.aspect, 1.0));
                let w = h.w * h.w * (1.0 - smoothstep(0.0, h.z, d));
                let q = in.uv * vec2(settings.aspect, 1.0) * 38.0 + vec2(0.0, settings.time * 2.6);
                shove += w * (vec2(noise(q), noise(q + 17.0)) - 0.5);
            }
        }
        uv += shove * 0.012;
    }
    // A blast's shock wave: a ring that bends the picture as it races out. Must match HEAT_SECONDS in post.rs.
    for (var i = 0; i < 4; i++) {
        let h = settings.heat[i];
        let secs = (1.0 - h.w) * 3.0;
        if h.w > 0.0 && secs < 0.7 {
            let off = (in.uv - h.xy) * vec2(settings.aspect, 1.0);
            let d = length(off);
            let ring = h.z * 3.5 * sqrt(secs / 0.7);
            let width = h.z * 0.35;
            let band = exp(-pow((d - ring) / width, 2.0)) * (1.0 - secs / 0.7);
            uv -= off / max(d, 1e-4) * band * 0.022 * vec2(1.0 / settings.aspect, 1.0);
        }
    }

    var drop_rim = 0.0;
    if settings.rain > 0.0 {
        let drops = lens_drops(in.uv);
        uv += drops.xy;
        drop_rim = drops.z;
    }

    // Three taps: red and blue pulled apart toward the edges, more on a hit.
    let ca = c * dot(c, c) * (0.007 + settings.damage * 0.03 + settings.cinematic * 0.004);
    var lin = vec3(
        textureSample(screen, screen_sampler, uv - ca).r,
        textureSample(screen, screen_sampler, uv).g,
        textureSample(screen, screen_sampler, uv + ca).b,
    );

    if settings.cinematic > 0.5 {
        // Sharpen: push away from the four neighbours, so a 4K frame reads crisp.
        let n = textureSample(screen, screen_sampler, uv + vec2(texel.x, 0.0)).rgb + textureSample(screen, screen_sampler, uv - vec2(texel.x, 0.0)).rgb
            + textureSample(screen, screen_sampler, uv + vec2(0.0, texel.y)).rgb + textureSample(screen, screen_sampler, uv - vec2(0.0, texel.y)).rgb;
        lin = max(lin + (lin - n * 0.25) * 0.45, vec3(0.0));

        // God rays: march toward the sun and gather the bright sky. Walls, soldiers and smoke block it,
        // so shafts fall between houses, through windows and round the smoke.
        let to_sun = settings.sun - in.uv;
        let steps = 48;
        let step = to_sun / f32(steps) * 0.95;
        let jitter = hash(in.position.xy + settings.time) ;
        var p = in.uv + step * jitter;
        var weight = 1.0;
        var rays = vec3(0.0);
        for (var i = 0; i < steps; i++) {
            p += step;
            let s = textureSampleLevel(screen, screen_sampler, clamp(p, vec2(0.0), vec2(1.0)), 0.0).rgb;
            rays += s * smoothstep(0.18, 0.7, luma(s)) * weight;
            weight *= 0.965;
        }
        rays /= f32(steps);
        let toward = 1.0 - smoothstep(0.0, 1.3, length(to_sun * vec2(settings.aspect, 1.0)));
        let shafts = rays * vec3(1.15, 0.72, 0.42) * (0.55 + 1.1 * toward);
        lin += shafts;

        // Anamorphic streaks: bright points smear sideways in a thin blue line, like a cinema lens.
        var streak = vec3(0.0);
        for (var i = 1; i <= 14; i++) {
            let o = vec2(f32(i) * 0.0045, 0.0);
            let a = textureSampleLevel(screen, screen_sampler, uv + o, 0.0).rgb;
            let b = textureSampleLevel(screen, screen_sampler, uv - o, 0.0).rgb;
            let fall = pow(1.0 - f32(i) / 15.0, 2.0);
            streak += (max(a - 0.72, vec3(0.0)) + max(b - 0.72, vec3(0.0))) * fall;
        }
        lin += luma(streak) * vec3(0.35, 0.55, 1.2) * 0.32;

        // Lens dirt lights up where the light is strongest.
        let dp = in.uv * vec2(settings.aspect, 1.0);
        let dirt = smoothstep(0.55, 0.85, noise(dp * 7.0)) * 0.6 + smoothstep(0.62, 0.9, noise(dp * 19.0 + 4.0)) * 0.4;
        lin += dirt * (shafts * 1.6 + luma(streak) * vec3(0.6, 0.5, 0.4) * 0.5);
    }

    // Inside smoke: the view smears in a slow swirl and drowns in drifting grey.
    if settings.smoke > 0.01 {
        let r = settings.smoke * 0.012;
        var sum = lin;
        for (var i = 0; i < 8; i++) {
            let a = f32(i) * 0.785 + settings.time * 0.7;
            sum += textureSample(screen, screen_sampler, in.uv + vec2(cos(a), sin(a)) * r * vec2(size.y / size.x, 1.0)).rgb;
        }
        lin = sum / 9.0;
        let p = in.uv * vec2(size.x / size.y, 1.0) * 3.5;
        let drift = noise(p + vec2(settings.time * 0.18, settings.time * 0.05)) * 0.6 + noise(p * 2.3 - vec2(settings.time * 0.11, 0.0)) * 0.4;
        let clear = mix(0.6, 1.0, smoothstep(0.04, 0.3, edge));
        let thick = clamp(settings.smoke * clear * (0.62 + 0.38 * drift), 0.0, 0.94);
        lin = mix(lin, vec3(0.2, 0.2, 0.19) * (0.8 + 0.4 * drift), thick);
    }

    // An artillery strike burns the picture out white, then the colour bleeds back in.
    let burn = settings.whiteout * settings.whiteout;
    lin = mix(lin, vec3(1.0, 0.95, 0.85) * 1.2, burn * 0.85) + lin * burn * 2.0;

    // Grade in gamma space: teal shadows, warm highlights, a soft S-curve.
    var col = pow(max(lin, vec3(0.0)), vec3(1.0 / 2.2));
    let tone = luma(col);
    col += SHADOW_TINT * smoothstep(0.0, 0.1, tone) * (1.0 - smoothstep(0.1, 0.5, tone)) + HIGHLIGHT_TINT * smoothstep(0.4, 0.9, tone);
    col = mix(col, col * col * (3.0 - 2.0 * col), 0.2);
    col = mix(vec3(luma(col)), col, 1.12 - settings.dead * 0.92 - settings.low_health * 0.5);
    col *= 1.0 - settings.dead * 0.18;

    let vignette = smoothstep(0.42, 1.05, edge);
    col *= 1.0 - vignette * (0.38 + settings.dead * 0.25);
    // The red is strongest on the side the shot came from.
    let toward = c * vec2(size.x / size.y, -1.0);
    let side = pow(max(dot(normalize(toward + vec2(1e-4)), settings.hit_dir), 0.0), 2.0);
    let blood = smoothstep(0.6, 1.1, edge) * settings.damage * 0.45 + smoothstep(0.35, 0.95, edge) * settings.damage * side * 0.6;
    // Near death the edges throb with the heartbeat.
    let beat = pow(0.5 + 0.5 * sin(settings.time * 7.5), 6.0);
    col = mix(col, vec3(0.45, 0.02, 0.03), min(blood + smoothstep(0.5, 1.1, edge) * settings.low_health * (0.25 + 0.35 * beat), 0.9));

    // Grain is stronger in the mid tones, like film.
    let frame = floor(settings.time * 24.0);
    let grain = hash(in.position.xy + frame * vec2(37.0, 17.0)) - 0.5;
    let l = luma(col);
    col += grain * 0.028 * (1.0 - abs(l - 0.45) * 1.4);

    col *= 1.0 - 0.15 * drop_rim;
    return vec4(pow(clamp(col, vec3(0.0), vec3(1.0)), vec3(2.2)), 1.0);
}
