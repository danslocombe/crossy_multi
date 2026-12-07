#version 330

// Road air fumes (src/road_air.rs): the fumes grid drawn over a road, under the cars and players, in solid bands:
// density past bands.x draws band_colors[0], past .y [1], past .z [2] (alpha baked in).

in vec2 fragTexCoord;
in vec4 fragColor;

uniform sampler2D fumes;        // R32 per cell, covering size pixels from origin (screen pixels)
uniform sampler2D temperature;  // R32 per cell, the same
uniform vec2 screen_size;
uniform vec2 origin;
uniform vec2 size;
uniform vec3 bands;
uniform vec4 band_colors[3];
uniform int debug_view;

out vec4 finalColor;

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

    vec4 c = vec4(0.0);
    if (d >= bands.x) c = band_colors[0];
    if (d >= bands.y) c = band_colors[1];
    if (d >= bands.z) c = band_colors[2];
    if (c.a <= 0.001) discard;
    finalColor = c;
}
