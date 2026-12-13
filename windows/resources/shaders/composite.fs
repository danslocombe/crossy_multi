// Ported from Crunda's client/resources/shaders/composite.fs (itself based on https://www.shadertoy.com/view/4lB3Dc).
// Keep it close to that file so later changes port across; differences are marked "Road Toads:".
//
// Road Toads:
// - No fluid (fluidTexture) input: Road Toads has no fluid sim. Bloom (lightTexture) is the blurred light target
//   from src/bloom.rs.
// - The RGB aperture grille is sized in screen pixels (crtMaskPixelSize). Crunda sizes it per source pixel,
//   which works for its 640x480 framebuffer but would tint whole 160px game pixels red, green or blue here.
//   Scanlines stay per source row (one per game row).
// - The border cut off by the screen curve is a uniform (borderSize).
// - The vignette darkens the edges (Road Toads' original), rather than Crunda's centre brightening.
// - The game is multiplied by a colour grade (colorGrade, ColorGradeConfig in src/screen_shader.rs) as it's sampled,
//   before the bloom and the CRT look.

#version 330

in vec2 fragTexCoord;
in vec4 fragColor;

uniform sampler2D texture0;
uniform sampler2D lightTexture;

uniform vec4 colDiffuse;
uniform int iTime;
uniform float amp;
uniform float bloomBlend;
// Road Toads: the colour grade, multiplied into the game's colour.
uniform vec3 colorGrade;
uniform float jitterEffectMult;
uniform float shaderAmpEffectStart;
uniform float shaderAmpEffectFull;
uniform float crtHorizontalPixelBlurAmp;
uniform float crtBrightnessBleedAmp;
uniform float crtRgbConvergenceAmp;
uniform float crtScanlineAmp;
uniform float crtApertureGrilleAmp;
uniform float crtMaskGain;
uniform float crtToneCurveAmp;
uniform float colorEffectBase;
uniform float colorEffectMult;
uniform float vignetteStrength;

// Road Toads: screen pixels per aperture grille stripe, and the border width in uv.
uniform float crtMaskPixelSize;
uniform float borderSize;

// Output fragment color
out vec4 finalColor;

float rand(vec2 co) {
    return fract(sin(dot(co.xy ,vec2(12.9898,78.233))) * 43758.5453);
}

// From https://www.shadertoy.com/view/MdyyWt

const float PI = 3.14159265;
const float SCREEN_CURVE_RADIUS = 1.8 * PI;

vec2 curveScreen( vec2 uv ) {
    uv -= vec2(0.5);
    uv *= 2.0;

    float r = (PI * 0.5)  / SCREEN_CURVE_RADIUS;
    float dd = cos(uv.x * r) * cos(uv.y * r);
    float s = cos(r);

    vec2 ret = (s/dd) * uv;

    ret *= 0.5;
    ret += vec2(0.5);
    return ret;
}

float luma(vec3 color)
{
    return dot(color, vec3(0.299, 0.587, 0.114));
}

vec4 sampleCrtConverged(sampler2D sourceTexture, vec2 uv)
{
    vec2 pixelStep = vec2(1.0 / float(textureSize(sourceTexture, 0).x), 0.0);
    vec2 convergenceStep = pixelStep * max(crtRgbConvergenceAmp, 0.0);
    vec4 center = texture(sourceTexture, uv);

    center.r = texture(sourceTexture, uv + convergenceStep).r;
    center.b = texture(sourceTexture, uv - convergenceStep).b;
    return center;
}

vec4 sampleCrtSource(sampler2D sourceTexture, vec2 uv)
{
    vec4 center = sampleCrtConverged(sourceTexture, uv);
    float blurAmp = max(crtHorizontalPixelBlurAmp, 0.0);
    float brightnessBleed = max(crtBrightnessBleedAmp, 0.0) * luma(max(center.rgb, vec3(0.0)));
    float effectiveBlur = blurAmp + brightnessBleed;
    if (effectiveBlur <= 0.001) {
        return center;
    }

    vec2 pixelStep = vec2(1.0 / float(textureSize(sourceTexture, 0).x), 0.0);
    float radiusPixels = min(effectiveBlur, 4.0);
    vec4 blurred =
        center * 0.5 +
        (sampleCrtConverged(sourceTexture, uv - pixelStep * radiusPixels) +
         sampleCrtConverged(sourceTexture, uv + pixelStep * radiusPixels)) * 0.2 +
        (sampleCrtConverged(sourceTexture, uv - pixelStep * radiusPixels * 2.0) +
         sampleCrtConverged(sourceTexture, uv + pixelStep * radiusPixels * 2.0)) * 0.05;

    return mix(center, blurred, clamp(effectiveBlur, 0.0, 1.0));
}

vec4 applyCrtMask(vec4 pixel, vec2 uv)
{
    vec2 sourceSize = vec2(
        float(textureSize(texture0, 0).x),
        float(textureSize(texture0, 0).y));
    vec2 pixelCoord = uv * sourceSize;
    float scanAmp = clamp(crtScanlineAmp, 0.0, 1.0);
    float grilleAmp = clamp(crtApertureGrilleAmp, 0.0, 1.0);

    float brightness = clamp(luma(max(pixel.rgb, vec3(0.0))), 0.0, 1.0);
    float scanStrength = scanAmp * mix(1.0, 0.35, brightness);
    float scanline = 1.0 - scanStrength * (0.5 + 0.5 * cos(pixelCoord.y * PI * 2.0));

    // Road Toads: the grille follows screen pixels, not source pixels.
    float grillePhase = mod(floor(gl_FragCoord.x / max(crtMaskPixelSize, 1.0)), 3.0);
    vec3 grille = vec3(0.875);
    if (grillePhase < 1.0) {
        grille.r = 1.25;
    } else if (grillePhase < 2.0) {
        grille.g = 1.25;
    } else {
        grille.b = 1.25;
    }

    pixel.rgb *= scanline;
    pixel.rgb *= mix(vec3(1.0), grille, grilleAmp);
    pixel.rgb *= 1.0 + max(crtMaskGain, 0.0);
    return pixel;
}

vec4 applyCrtToneCurve(vec4 pixel)
{
     float toneAmp = clamp(crtToneCurveAmp, 0.0, 1.0);
    vec3 base = max(pixel.rgb, vec3(0.0));
    vec3 curved = pow(base, vec3(1.0 - 0.12 * toneAmp));
    curved = max((curved - 0.5) * (1.0 + 0.25 * toneAmp) + 0.5, vec3(0.0));
    pixel.rgb = mix(base, curved, toneAmp);
    return pixel;
}

const float SCREEN_CORNER_RADIUS = 0.1;

// From https://www.shadertoy.com/view/sltBWM
vec4 Televisionfy(in vec4 pixel, const in vec2 uv)
{
    float vignette = pow(uv.x * (1.0 - uv.x) * uv.y * (1.0 - uv.y), 0.25) * 2.2;
    // Road Toads: darken the edges, (1 + v) / 2 rather than Crunda's (2 + v) / 2.
    vignette = (1.0 + vignette) * 0.5;
    // Apply vignette strength control - interpolate between no vignette (1.0) and full vignette
    float vignetteEffect = mix(1.0, vignette, vignetteStrength);
    return pixel * vignetteEffect;
}

void main()
{
    float ampEffectStart = max(shaderAmpEffectStart, 0.0);
    float ampEffectFull = max(shaderAmpEffectFull, ampEffectStart + 0.001);
    float ampEffect = smoothstep(ampEffectStart, ampEffectFull, amp);
    float disturbanceAmp = amp * ampEffect;

    float jitter_amplitude = jitterEffectMult * disturbanceAmp;
    float color_amplitude = (colorEffectBase + colorEffectMult * disturbanceAmp) * ampEffect;

    vec4 texColor = vec4(0);

    vec2 pos = fragTexCoord;
    pos = curveScreen(pos);

    // Road Toads: border width from a uniform.
    if (pos.x < borderSize || pos.x > 1.0 - borderSize || pos.y < borderSize || pos.y > 1.0 - borderSize) {
        finalColor = vec4(vec3(0.0), 1.0);
        return;
    }

    vec2 sampleCoord = pos;

    // Jitter each line left and right
    sampleCoord.x += rand(vec2(iTime, pos.y) - 0.5) * (jitter_amplitude / 64.0);

    // Jitter the whole picture up and down
    sampleCoord.y += (rand(vec2(iTime))-0.5) * (jitter_amplitude/32.0);

    // Slightly add color noise to each line
    texColor += color_amplitude * (vec4(-0.5)+vec4(rand(vec2(pos.y,iTime)),rand(vec2(pos.y,iTime+1.0)),rand(vec2(pos.y,iTime+2.0)),0))*0.1;

    float bar_center = 0.14;
    float bar_width_base = 0.04 * disturbanceAmp * 0.01;
    float bar_dropoff_top  = 0.03;
    float bar_dropoff_bot  = 0.01;

    // Either sample the texture, or just make the pixel white (to get the staticy-bit at the bottom)
    float whiteNoise = rand(vec2(floor(sampleCoord.y*80.0),floor(sampleCoord.x*50.0))+vec2(iTime,0));
    if (
            ((sampleCoord.y < bar_center +  bar_width_base - bar_dropoff_top * whiteNoise)
            &&
            (sampleCoord.y > bar_center  - bar_width_base -bar_dropoff_bot * whiteNoise))
        ||
            ((sampleCoord.y < (1.0-bar_center) +  bar_width_base - bar_dropoff_top * whiteNoise)
            &&
            (sampleCoord.y > (1.0-bar_center)  - bar_width_base -bar_dropoff_bot * whiteNoise))
    )
    {
        texColor += vec4(1);
    } else {
        // Road Toads: the colour grade.
        texColor += sampleCrtSource(texture0, sampleCoord) * vec4(colorGrade, 1.0);
    }

    vec4 fromLightingTexture = texture(lightTexture, sampleCoord);
    texColor += bloomBlend * fromLightingTexture;

    // Road Toads: no fluid layer.

    texColor = applyCrtMask(texColor, pos);
    texColor = applyCrtToneCurve(texColor);

    finalColor = Televisionfy(texColor, pos);
}
