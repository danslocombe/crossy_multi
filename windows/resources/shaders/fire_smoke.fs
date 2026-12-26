#version 330

// Fire biome smoke (src/fire_air.rs): the smoke grid drawn over a fire stage, before entities. Unlike road air's
// solid fume bands, density fades in smoothly through the three band thresholds, giving a soft-edged plume.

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

    vec4 c;
    if (d < bands.x) {
        float k = clamp(d / max(bands.x, 0.0001), 0.0, 1.0);
        c = vec4(band_colors[0].rgb, band_colors[0].a * k);
    }
    else if (d < bands.y) {
        float k = (d - bands.x) / max(bands.y - bands.x, 0.0001);
        c.rgb = mix(band_colors[0].rgb, band_colors[1].rgb, k);
        c.a = mix(band_colors[0].a, band_colors[1].a, k);
    }
    else if (d < bands.z) {
        float k = (d - bands.y) / max(bands.z - bands.y, 0.0001);
        c.rgb = mix(band_colors[1].rgb, band_colors[2].rgb, k);
        c.a = mix(band_colors[1].a, band_colors[2].a, k);
    }
    else {
        c = band_colors[2];
    }

    // A little warm tint near hot air so smoke above the trench isn't flat grey.
    float warm = clamp(texture(temperature, g).r * 2.0, 0.0, 1.0);
    c.rgb = mix(c.rgb, vec3(1.0, 0.78, 0.42), warm * 0.10);

    if (c.a <= 0.001) discard;
    finalColor = c;
}
