#version 330

// The reflection prepass (src/reflection.rs): sprites drawn upside down about where they stand, fading out with
// distance below that line (base, world y), fully transparent at falloff pixels, as a slightly rough surface (ice,
// rippled water) blurs a reflection away from where things touch it.

in vec2 fragTexCoord;
in vec4 fragColor;

uniform sampler2D texture0;
uniform vec4 colDiffuse;

// The prepass target's height, its margin, and the camera's target y: to get each fragment's world y.
uniform float target_height;
uniform float margin;
uniform float camera_y;
uniform float base;
uniform float falloff;

out vec4 finalColor;

void main()
{
    vec4 c = texture(texture0, fragTexCoord) * colDiffuse * fragColor;
    float world_y = (target_height - gl_FragCoord.y) - margin + camera_y;
    float fade = clamp(1.0 - (world_y - base) / max(falloff, 0.001), 0.0, 1.0);
    finalColor = vec4(c.rgb, c.a * fade);
}
