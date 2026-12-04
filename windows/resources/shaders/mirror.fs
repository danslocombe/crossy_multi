#version 330

// Ported from Crunda's client/resources/shaders/mirror.fs; keep it close so changes port across. Differences
// are marked "Road Toads:". Road Toads draws it as a band under the top edge of each river (src/reflection.rs).

// Mirror world surfaces: a point d pixels below the surface shows what is d pixels above it along the normal.

in vec2 fragTexCoord;   // Surface normal, away from the solid side.
in vec4 fragColor;      // r: depth as a fraction of band_depth.

// Sample through sample_reflection.
uniform sampler2D reflection_scene;
uniform int reflection_valid;
uniform float reflection_margin;
// The main pass's screen.
uniform vec2 screen_size;

uniform float band_depth;
uniform float inset;
uniform float strength;
uniform float fade_power;
uniform vec3 tint;
uniform float ripple_px;
uniform float ripple_freq;
uniform float ripple_speed;
uniform float time;
uniform int dither;

out vec4 finalColor;

const float bayer[16] = float[16](
     0.0,  8.0,  2.0, 10.0,
    12.0,  4.0, 14.0,  6.0,
     3.0, 11.0,  1.0,  9.0,
    15.0,  7.0, 13.0,  5.0
);

float bayer_threshold()
{
    int ix = int(gl_FragCoord.x) % 4;
    int iy = int(gl_FragCoord.y) % 4;
    return (bayer[iy * 4 + ix] + 0.5) / 16.0;
}

// a fades out at the edges of the target.
// Road Toads: and is the scene's alpha, since Road Toads' prepass draws only sprites onto a transparent
// target (Crunda's prepass is opaque, so this changes nothing there).
vec4 sample_reflection(vec2 s)
{
    if (reflection_valid == 0) return vec4(0.0);
    vec2 size = screen_size + 2.0 * reflection_margin;
    vec2 p = s + reflection_margin;
    vec2 edge = min(p, size - p);
    float fade = clamp(min(edge.x, edge.y) / 12.0, 0.0, 1.0);
    // Render textures are stored bottom-up.
    vec2 uv = vec2(p.x / size.x, 1.0 - p.y / size.y);
    vec4 scene = texture(reflection_scene, uv);
    return vec4(scene.rgb, scene.a * fade);
}

void main()
{
    vec2 s = vec2(gl_FragCoord.x, screen_size.y - gl_FragCoord.y);
    vec2 n = normalize(fragTexCoord);
    vec2 tangent = vec2(-n.y, n.x);
    float t = clamp(fragColor.r, 0.0, 1.0);
    float d = inset + t * band_depth;

    vec2 source = s + n * (2.0 * d);
    source += tangent * ripple_px * sin(d * ripple_freq - time * ripple_speed);
    vec4 reflected = sample_reflection(source);

    float amount = strength * pow(1.0 - t, max(fade_power, 0.01)) * reflected.a;
    amount = clamp(amount, 0.0, 1.0);
    if (dither != 0) {
        if (amount <= bayer_threshold()) discard;
        amount = 1.0;
    }
    if (amount <= 0.001) discard;
    finalColor = vec4(reflected.rgb * tint, amount);
}
