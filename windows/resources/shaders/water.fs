#version 330

// River water (src/water.rs): texture0 is the water's height grid, one texel per game pixel. Two passes:
// - bed (mode 0), before the reflection band: the river's checker as seen through the surface, shifted by its
//   slope, drawn only where that lands on the other checker colour.
// - surface (mode 1), after it: crests where the surface faces the light (upper left), troughs where it faces
//   away, foam where it's high.
// Flat water draws nothing in either, so a still river looks exactly as it does without them.

in vec2 fragTexCoord;
in vec4 fragColor;

uniform sampler2D texture0;

// One texel, and the block's first and last texel rows, so neighbour samples stay inside the river (its banks
// have no slope).
uniform vec2 texel;
uniform float uvMinY;
uniform float uvMaxY;

uniform float crestThreshold;
uniform float troughThreshold;
uniform float foamThreshold;
uniform vec4 crestColor;
uniform vec4 troughColor;
uniform vec4 foamColor;
uniform int debugView;

uniform int mode;
// Bed: pixels of shift per unit of slope, the checker colours, and the world y of the grid's top row.
uniform float refraction;
uniform vec4 riverColor0;
uniform vec4 riverColor1;
uniform float gridTopY;

out vec4 finalColor;

float heightAt(vec2 uv)
{
    uv.x = clamp(uv.x, 0.5 * texel.x, 1.0 - 0.5 * texel.x);
    uv.y = clamp(uv.y, uvMinY, uvMaxY);
    return texture(texture0, uv).r;
}

// The checker tile's parity at world pixel p, as Client::draw_background colours it ((x + y) % 2 == 0 is
// river_0, negative odd sums included).
int checkerParity(vec2 p)
{
    ivec2 tile = ivec2(floor(p / 8.0));
    return abs(tile.x + tile.y) % 2;
}

void main()
{
    float h = heightAt(fragTexCoord);
    float left = heightAt(fragTexCoord - vec2(texel.x, 0.0));
    float up = heightAt(fragTexCoord - vec2(0.0, texel.y));

    if (mode == 0) {
        if (debugView != 0) discard;
        float right = heightAt(fragTexCoord + vec2(texel.x, 0.0));
        float down = heightAt(fragTexCoord + vec2(0.0, texel.y));
        vec2 slope = 0.5 * vec2(right - left, down - up);
        vec2 world = fragTexCoord / texel + vec2(0.0, gridTopY);
        vec2 seen = world + slope * refraction;
        int here = checkerParity(world);
        int there = checkerParity(seen);
        if (here == there) discard;
        finalColor = there == 0 ? riverColor0 : riverColor1;
        return;
    }

    if (debugView != 0) {
        float a = clamp(abs(h) * 4.0, 0.0, 1.0);
        if (a < 0.01) discard;
        finalColor = h > 0.0 ? vec4(1.0, 0.2, 0.2, a) : vec4(0.2, 0.4, 1.0, a);
        return;
    }

    // Rising towards the light (upper left) faces it.
    float slope = (h - left) + (h - up);

    if (h > foamThreshold) {
        finalColor = foamColor;
    }
    else if (slope > crestThreshold) {
        finalColor = crestColor;
    }
    else if (slope < -troughThreshold) {
        finalColor = troughColor;
    }
    else {
        discard;
    }
}
