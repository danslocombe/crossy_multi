#version 330

// Heat haze over roads (src/heat_haze.rs): the ground (from Client::draw_heat_prepass) drawn back over the road and
// the rows above it, each pixel shifted sideways by a wave scaled by the heat there. Where the air is cold the
// shift is zero and the ground is unchanged.

in vec2 fragTexCoord;
in vec4 fragColor;

uniform sampler2D heat;      // R32: heat per game pixel, its top left at heat_origin in screen pixels
uniform sampler2D ground;    // the framebuffer-sized ground target
uniform vec2 screen_size;
uniform vec2 heat_origin;
uniform vec2 heat_size;
uniform float time;
uniform float shift_px;
uniform float wave_freq;
uniform float wave_speed;
// World y of the heat grid's top, so the wave is anchored to the world, not the screen.
uniform float world_top;
uniform int debug_view;

out vec4 finalColor;

uint hash3(uint x, uint y, uint z)
{
    uint h = x * 0x8da6b343u ^ y * 0xd8163841u ^ z * 0xcb1ab31fu;
    h ^= h >> 13;
    h *= 0x85ebca6bu;
    h ^= h >> 16;
    return h;
}

float heat_at(vec2 s)
{
    vec2 g = s - heat_origin;
    if (g.x < 0.0 || g.y < 0.0 || g.x >= heat_size.x || g.y >= heat_size.y) return 0.0;
    // Smooth between grid pixels.
    return texture(heat, g / heat_size).r;
}

void main()
{
    vec2 s = vec2(gl_FragCoord.x, screen_size.y - gl_FragCoord.y);
    float h = heat_at(s);

    if (debug_view != 0) {
        vec4 g = texture(ground, vec2(s.x / screen_size.x, 1.0 - s.y / screen_size.y));
        finalColor = vec4(mix(g.rgb, vec3(1.0, 0.0, 0.0), clamp(h, 0.0, 1.0)), 1.0);
        return;
    }

    // A wave down the world, moving upward with time, scaled by the heat; rounded to whole pixels with a per-pixel
    // dither so its edges flicker rather than blur.
    float world_y = world_top + (s.y - heat_origin.y);
    float w = sin(world_y * wave_freq + time * wave_speed) * shift_px * h;
    ivec2 ip = ivec2(floor(s));
    float dither = float(hash3(uint(ip.x), uint(floor(world_y)), uint(int(time))) & 0xffffu) / 65535.0;
    float dx = floor(w + dither);

    vec2 p = floor(s) + vec2(dx, 0.0) + 0.5;
    // Render textures are stored bottom-up.
    finalColor = texture(ground, vec2(p.x / screen_size.x, 1.0 - p.y / screen_size.y));
}
