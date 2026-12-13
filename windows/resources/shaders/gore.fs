#version 330

// Gore (src/gore.rs): the metaball field (every droplet's bump, added) to blood. Over threshold it's blood: a rim on
// its edge pixels (any of the four neighbours outside), the body inside, and a highlight where the field is over
// highlight but the pixel highlightOffset away (towards the light) isn't, so the thick middle of a puddle catches the
// light on one side. The threshold is moved by up to edgeNoise per world pixel (fixed noise, so it doesn't crawl as
// the camera moves), so edges are ragged rather than smooth.

in vec2 fragTexCoord;
in vec4 fragColor;

uniform sampler2D texture0;
// One field pixel in uv.
uniform vec2 texel;
uniform float threshold;
uniform float edgeNoise;
// The world pixel of the field's top left.
uniform vec2 worldOrigin;
uniform float highlight;
// In uv.
uniform vec2 highlightOffset;
uniform vec4 bodyColor;
uniform vec4 rimColor;
uniform vec4 highlightColor;

out vec4 finalColor;

float field(vec2 uv)
{
    return texture(texture0, uv).r;
}

uint hash2(uint x, uint y)
{
    uint h = (x * 0x8da6b343u) ^ (y * 0xd8163841u);
    h ^= h >> 16;
    h *= 0x7feb352du;
    h ^= h >> 15;
    h *= 0x846ca68bu;
    h ^= h >> 16;
    return h;
}

// Whether the field pixel at uv is blood: over the threshold, moved by its world pixel's noise. (v goes up the
// screen, world y down.)
bool inside(vec2 uv)
{
    vec2 pixel = floor(uv / texel);
    ivec2 world = ivec2(worldOrigin) + ivec2(int(pixel.x), int(1.0 / texel.y) - 1 - int(pixel.y));
    float noise = float(hash2(uint(world.x + 4096), uint(world.y + 1048576)) & 0xffffu) / 65535.0 - 0.5;
    return field(uv) >= threshold + noise * edgeNoise;
}

void main()
{
    // The middle of this field pixel, so neighbours are whole pixels away.
    vec2 uv = (floor(fragTexCoord / texel) + 0.5) * texel;
    if (!inside(uv)) {
        discard;
    }
    float f = field(uv);

    vec4 c = bodyColor;
    bool edge = !inside(uv + vec2(texel.x, 0.0))
        || !inside(uv - vec2(texel.x, 0.0))
        || !inside(uv + vec2(0.0, texel.y))
        || !inside(uv - vec2(0.0, texel.y));
    if (edge) {
        c = rimColor;
    }
    else if (f > highlight && field(uv + highlightOffset) <= highlight) {
        c = highlightColor;
    }
    finalColor = c;
}
