#version 330

// Road air fumes (src/road_air.rs): the fumes grid drawn as dithered wisps, faint, over everything on a road.
// Below threshold nothing; up to full, fumes_levels steps of opacity, each step dithered in (Bayer, pinned to the
// screen) so the edges stay pixel art.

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

    float t = clamp((d - threshold) / (full - threshold), 0.0, 1.0);
    // Dithered into levels steps.
    float n = float(levels);
    float step_level = floor(t * n + bayer4(ivec2(floor(s))));
    float a = clamp(step_level / n, 0.0, 1.0) * opacity * color.a;
    if (a <= 0.001) discard;
    finalColor = vec4(color.rgb, a);
}
