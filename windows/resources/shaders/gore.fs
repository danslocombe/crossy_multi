#version 330

// Gore (src/gore.rs): the metaball field (every droplet's bump, added) to blood. Over threshold it's blood: a rim on
// its edge pixels (any of the four neighbours outside), the body inside, and a highlight where the field is over
// highlight but the pixel highlightOffset away (towards the light) isn't, so the thick middle of a puddle catches the
// light on one side.

in vec2 fragTexCoord;
in vec4 fragColor;

uniform sampler2D texture0;
// One field pixel in uv.
uniform vec2 texel;
uniform float threshold;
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

void main()
{
    // The middle of this field pixel, so neighbours are whole pixels away.
    vec2 uv = (floor(fragTexCoord / texel) + 0.5) * texel;
    float f = field(uv);
    if (f < threshold) {
        discard;
    }

    vec4 c = bodyColor;
    bool edge = field(uv + vec2(texel.x, 0.0)) < threshold
        || field(uv - vec2(texel.x, 0.0)) < threshold
        || field(uv + vec2(0.0, texel.y)) < threshold
        || field(uv - vec2(0.0, texel.y)) < threshold;
    if (edge) {
        c = rimColor;
    }
    else if (f > highlight && field(uv + highlightOffset) <= highlight) {
        c = highlightColor;
    }
    finalColor = c;
}
