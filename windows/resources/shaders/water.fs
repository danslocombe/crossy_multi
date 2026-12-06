#version 330

// River surface (src/water.rs): texture0 is the water's height grid, one texel per game pixel. Draws crests where
// the surface faces the light (upper left), troughs where it faces away, foam where it's high. Flat water draws
// nothing, so a still river looks exactly as it does without this pass.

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

out vec4 finalColor;

float heightAt(vec2 uv)
{
    uv.x = clamp(uv.x, 0.5 * texel.x, 1.0 - 0.5 * texel.x);
    uv.y = clamp(uv.y, uvMinY, uvMaxY);
    return texture(texture0, uv).r;
}

void main()
{
    float h = heightAt(fragTexCoord);
    float left = heightAt(fragTexCoord - vec2(texel.x, 0.0));
    float up = heightAt(fragTexCoord - vec2(0.0, texel.y));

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
