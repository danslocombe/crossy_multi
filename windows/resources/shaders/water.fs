#version 330

// River water (src/water.rs). texture0 is the water's height grid, one texel per game pixel. Two passes:
// - underwater (mode 0), over the ground: the underwater layer (the river's checker and the fish, drawn by
//   Client::draw_underwater_prepass) seen through the surface. Each pixel samples it shifted sideways by the
//   reflection band's wobble (same settings and phase, from the bank) plus the water's slope, faded towards a deep
//   colour away from the banks, with the far bank's shadow and the near bank's shallow edge.
// - surface (mode 1), after the reflection band: darker patches drifting with the river's current and pushed by
//   the ripples, then crests where the surface faces the light (upper left), troughs where it faces away, foam
//   where it's high.

in vec2 fragTexCoord;
in vec4 fragColor;

uniform sampler2D texture0;

// One texel, and the block's first and last texel rows, so neighbour samples stay inside the river (its banks
// have no slope).
uniform vec2 texel;
uniform float uvMinY;
uniform float uvMaxY;
// World y of the grid's first row.
uniform float gridTopY;

uniform int mode;
uniform int debugView;

// Underwater.
uniform sampler2D underwater;
uniform vec2 framebufferSize;
// The river block's top (the bank) and height, world pixels.
uniform float blockTopY;
uniform float blockHeight;
// The reflection band's ripple (ReflectionConfig): pixels, per pixel of depth, per tick.
uniform float rippleAmp;
uniform float rippleFreq;
uniform float rippleSpeed;
uniform float time;
// Pixels of sideways shift per unit of slope.
uniform float refraction;
// Depth: towards depthColor by up to depthFade at depthPx from the nearest bank, in depthSteps bands (0 smooth).
uniform vec4 depthColor;
uniform float depthFade;
uniform float depthPx;
uniform int depthSteps;
// The far (top) bank's face: wallPx opaque rows at the top of the river; below it the water (the surface and
// everything under it) sits wallPx lower.
uniform float wallPx;
uniform vec4 wallColor;
// The far (top) bank's shadow, bankShadowPx rows fading out from the bank (alpha is its strength at the bank),
// and the near (bottom) bank's shallow edge, shallowPx rows.
uniform vec4 bankShadowColor;
uniform float bankShadowPx;
uniform vec4 shallowColor;
uniform float shallowPx;

// Surface.
uniform float crestThreshold;
uniform float troughThreshold;
uniform float foamThreshold;
uniform vec4 crestColor;
uniform vec4 troughColor;
uniform vec4 foamColor;
// Patches: how far each grid row's water has drifted (pixels), their size, where they start and turn deep (noise
// 0 to 1), how far ripples push them per unit of slope, how fast their shapes change (pixels per tick).
uniform float rowDrift[24];
uniform float patchScale;
uniform float patchThreshold;
uniform float patchDeepThreshold;
uniform float patchRipple;
uniform float patchMorph;
uniform vec4 patchColor;
uniform vec4 patchDeepColor;

out vec4 finalColor;

float heightAt(vec2 uv)
{
    uv.x = clamp(uv.x, 0.5 * texel.x, 1.0 - 0.5 * texel.x);
    uv.y = clamp(uv.y, uvMinY, uvMaxY);
    return texture(texture0, uv).r;
}

float hash(vec2 p)
{
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

float valueNoise(vec2 p)
{
    vec2 i = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    float a = hash(i);
    float b = hash(i + vec2(1.0, 0.0));
    float c = hash(i + vec2(0.0, 1.0));
    float d = hash(i + vec2(1.0, 1.0));
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

void main()
{
    float h = heightAt(fragTexCoord);
    float left = heightAt(fragTexCoord - vec2(texel.x, 0.0));
    float up = heightAt(fragTexCoord - vec2(0.0, texel.y));
    float right = heightAt(fragTexCoord + vec2(texel.x, 0.0));
    float down = heightAt(fragTexCoord + vec2(0.0, texel.y));
    // The grid pixel and its world position.
    vec2 grid = floor(fragTexCoord / texel);
    vec2 world = grid + vec2(0.0, gridTopY);

    if (debugView != 0) {
        if (mode == 0) discard;
        float a = clamp(abs(h) * 4.0, 0.0, 1.0);
        if (a < 0.01) discard;
        finalColor = h > 0.0 ? vec4(1.0, 0.2, 0.2, a) : vec4(0.2, 0.4, 1.0, a);
        return;
    }

    if (mode == 0) {
        float fromBank = world.y - blockTopY;
        if (fromBank < wallPx) {
            finalColor = vec4(wallColor.rgb, 1.0);
            return;
        }

        // The waterline is wallPx below the bank, and the reflection band starts there too (it's given the
        // lowered river), so depth from it wobbles in step with the band.
        float waterline = blockTopY + wallPx;
        float d = world.y - waterline + 0.5;
        float slopeX = 0.5 * (right - left);
        float shift = rippleAmp * sin(d * rippleFreq - time * rippleSpeed) + slopeX * refraction;

        vec2 s = vec2(gl_FragCoord.x, framebufferSize.y - gl_FragCoord.y);
        float sx = clamp(floor(s.x) + 0.5 + floor(shift + 0.5), 0.5, framebufferSize.x - 0.5);
        // What's under the water shows wallPx lower. Render textures are stored bottom-up.
        float sy = 1.0 - (s.y - wallPx) / framebufferSize.y;
        vec4 seen = texture(underwater, vec2(sx / framebufferSize.x, sy));
        if (seen.a < 0.01) {
            seen = texture(underwater, vec2(s.x / framebufferSize.x, sy));
        }
        if (seen.a < 0.01) discard;

        // Rows from the waterline and the near bank: 0 is the row against it.
        float fromTop = world.y - waterline;
        float fromBottom = blockTopY + blockHeight - 1.0 - world.y;

        float depth = clamp(min(fromTop, fromBottom) / depthPx, 0.0, 1.0);
        if (depthSteps > 0) {
            depth = floor(depth * float(depthSteps) + 0.5) / float(depthSteps);
        }
        vec3 color = mix(seen.rgb, depthColor.rgb, depthFade * depth);

        if (fromTop < bankShadowPx) {
            float shadow = bankShadowColor.a * (1.0 - fromTop / bankShadowPx);
            color = mix(color, bankShadowColor.rgb, shadow);
        }
        if (fromBottom < shallowPx) {
            color = mix(color, shallowColor.rgb, shallowColor.a);
        }

        finalColor = vec4(color, 1.0);
        return;
    }

    // Rising towards the light (upper left) faces it.
    float lit = (h - left) + (h - up);

    if (h > foamThreshold) {
        finalColor = foamColor;
        return;
    }
    if (lit > crestThreshold) {
        finalColor = crestColor;
        return;
    }
    if (lit < -troughThreshold) {
        finalColor = troughColor;
        return;
    }

    int row = clamp(int(grid.y) / 8, 0, 23);
    vec2 slope = 0.5 * vec2(right - left, down - up);
    vec2 p = vec2(world.x - rowDrift[row], world.y) + slope * patchRipple;
    float scale = max(patchScale, 1.0);
    float n = 0.65 * valueNoise(p / scale) + 0.35 * valueNoise((p + vec2(time * patchMorph, 37.0)) / (scale * 0.5));
    if (n > patchDeepThreshold) {
        finalColor = patchDeepColor;
        return;
    }
    if (n > patchThreshold) {
        finalColor = patchColor;
        return;
    }
    discard;
}
