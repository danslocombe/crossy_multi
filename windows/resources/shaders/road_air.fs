#version 330

// Road air fumes (src/road_air.rs): the fumes grid drawn over everything on a road, in one of three styles:
// 0 dithered: below threshold nothing; up to full, `levels` steps of opacity, each dithered in (Bayer, pinned to the
//   screen) so the edges stay pixel art.
// 1 transparent: the same range, opacity rising smoothly.
// 2 threshold: solid bands; density past bands.x draws band_colors[0], past .y [1], past .z [2] (alpha baked in).

in vec2 fragTexCoord;
in vec4 fragColor;

uniform sampler2D fumes;        // R32 per cell, covering size pixels from origin (screen pixels)
uniform sampler2D temperature;  // R32 per cell, the same
uniform vec2 screen_size;
uniform vec2 origin;
uniform vec2 size;
uniform vec4 color;
uniform float threshold;
uniform float full;
uniform int levels;
uniform float opacity;
uniform int style;
uniform vec3 bands;
uniform vec4 band_colors[3];
uniform int debug_view;

out vec4 finalColor;

float bayer4(ivec2 p)
{
    int m[16] = int[16](0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5);
    return (float(m[(p.y & 3) * 4 + (p.x & 3)]) + 0.5) / 16.0;
}

void main()
{
    vec2 s = vec2(gl_FragCoord.x, screen_size.y - gl_FragCoord.y);
    vec2 g = (s - origin) / size;
    if (g.x < 0.0 || g.y < 0.0 || g.x >= 1.0 || g.y >= 1.0) discard;
    float d = texture(fumes, g).r;

    if (debug_view != 0) {
        float t = texture(temperature, g).r;
        float a = clamp(max(t, d), 0.0, 1.0) * 0.8;
        if (a <= 0.01) discard;
        finalColor = vec4(clamp(t, 0.0, 1.0), 0.0, clamp(d, 0.0, 1.0), a);
        return;
    }

    if (style == 2) {
        vec4 c = vec4(0.0);
        if (d >= bands.x) c = band_colors[0];
        if (d >= bands.y) c = band_colors[1];
        if (d >= bands.z) c = band_colors[2];
        if (c.a <= 0.001) discard;
        finalColor = c;
        return;
    }

    float t = clamp((d - threshold) / (full - threshold), 0.0, 1.0);
    if (style == 1) {
        float a = t * opacity * color.a;
        if (a <= 0.001) discard;
        finalColor = vec4(color.rgb, a);
        return;
    }

    // Dithered into levels steps.
    float n = float(levels);
    float step_level = floor(t * n + bayer4(ivec2(floor(s))));
    float a = clamp(step_level / n, 0.0, 1.0) * opacity * color.a;
    if (a <= 0.001) discard;
    finalColor = vec4(color.rgb, a);
}
