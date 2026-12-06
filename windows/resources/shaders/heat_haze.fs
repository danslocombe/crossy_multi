#version 330

// Heat haze over roads (src/heat_haze.rs). Draws last frame's world, displaced, over this one at low opacity:
// shifted by how far the camera moved, nudged up a pixel by chance (so on average it rises at `rise` pixels a frame)
// and wobbled sideways. Last frame already had the haze in it, so the ghosts feed back: road edges, markings and
// cars leave faint wavering copies that drift upward and fade.

in vec2 fragTexCoord;
in vec4 fragColor;   // alpha: how much haze here (fades out above the road)

uniform sampler2D history;
uniform vec2 screen_size;
// This frame's camera target minus last frame's: screen position s now was at s + camera_delta last frame.
uniform vec2 camera_delta;
uniform float time;
uniform float rise;
uniform float wobble_px;
uniform float wobble_freq;
uniform float wobble_speed;
uniform float opacity;

out vec4 finalColor;

uint hash3(uint x, uint y, uint z)
{
    uint h = x * 0x8da6b343u ^ y * 0xd8163841u ^ z * 0xcb1ab31fu;
    h ^= h >> 13;
    h *= 0x85ebca6bu;
    h ^= h >> 16;
    return h;
}

float rand01(ivec2 p, int t)
{
    return float(hash3(uint(p.x), uint(p.y), uint(t)) & 0xffffu) / 65535.0;
}

void main()
{
    vec2 s = vec2(gl_FragCoord.x, screen_size.y - gl_FragCoord.y);
    ivec2 ip = ivec2(floor(s));
    int t = int(time);

    // Rising: with chance `rise`, this pixel takes last frame's pixel from one below.
    float up = rand01(ip, t) < rise ? 1.0 : 0.0;
    // Wobbling: a sideways shift by row and time, rounded to whole pixels by a per-pixel dither.
    float w = sin(s.y * wobble_freq + time * wobble_speed) * wobble_px;
    float dx = floor(w + rand01(ip, t + 7919));

    vec2 p = floor(s + camera_delta + vec2(dx, up)) + 0.5;
    // Render textures are stored bottom-up.
    vec4 c = texture(history, vec2(p.x / screen_size.x, 1.0 - p.y / screen_size.y));

    float a = opacity * fragColor.a;
    if (a <= 0.001) discard;
    finalColor = vec4(c.rgb, a);
}
