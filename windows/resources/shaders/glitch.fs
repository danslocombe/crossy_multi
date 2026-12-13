// Ported from Crunda's client/resources/shaders/glitch.fs. Keep it close to that file so later changes port
// across; differences are marked "Road Toads:".
//
// Glitch pass, run on the game framebuffer before the screen shader.
// Ideas from the PICO-8 demo "Puroresu no Seishin":
// - Torn bands: rows are grouped into bands of a few rows, and whole bands shift sideways by a random
//   amount (like drawing the screen back one sspr strip at a time with a random x).
// - Row dropout: random single rows go black. (Road Toads: see below.)
// - Palette scramble: pixels matching a palette colour are remapped to another colour, like
//   pal(c, grey, 1) on the PICO-8 screen palette. The remap table is rolled on the CPU each frame.
// Keep the uniforms in sync with GlitchShader in src/screen_shader.rs.
//
// Road Toads:
// - Most of the screen isn't exactly a palette colour (config colours are lerps of the palette, the water is
//   shaded), so a pixel takes the remap of its nearest palette entry within paletteMatchDist, not only an exact
//   match. The whole palette is passed (palette), with each entry's remap in paletteTo (alpha 1 if remapped).
// - Nothing goes black: a shifted band wraps round the screen, and instead of dropping out, a glitched row has
//   a segment (tearSegmentMinPx up to the whole row, wrapping) that either smears one pixel's colour from the
//   same row across it (tearSmearChance) or copies the row up to tearCopyRows away.

#version 330

// Road Toads: NAMED_COLORS in src/config_types.rs.
const int MAX_PALETTE = 32;

in vec2 fragTexCoord;
in vec4 fragColor;

uniform sampler2D texture0;
uniform int iTime;

// 0..1 strength of the tear.
uniform float tear;
// Rows are grouped into cells of this many rows, and each cell is split into two bands at a random row,
// so bands are 1..tearBandRows-1 rows tall.
uniform int tearBandRows;
// Chance a band shifts at full strength.
uniform float tearBandChance;
// Max shift of a band in pixels at full strength.
uniform float tearShiftPx;
// Road Toads: chance a row glitches at full strength (a smeared or copied segment, rather than black).
uniform float tearRowGlitch;
// Of the glitched rows, the fraction smeared with one pixel's colour; the rest copy a nearby row.
uniform float tearSmearChance;
// A copied segment comes from 1..tearCopyRows rows away, up or down.
uniform int tearCopyRows;
// A glitched row's segment is at least this wide, up to the whole row.
uniform float tearSegmentMinPx;

uniform int paletteCount;
uniform vec3 palette[MAX_PALETTE];
uniform vec4 paletteTo[MAX_PALETTE];
// Max distance (rgb in 0..1) for a pixel to count as its nearest palette colour.
uniform float paletteMatchDist;

out vec4 finalColor;

uint hash3(uint x, uint y, uint z)
{
    uint h = (x * 0x8da6b343u) ^ (y * 0xd8163841u) ^ (z * 0xcb1ab31fu);
    h ^= h >> 16;
    h *= 0x7feb352du;
    h ^= h >> 15;
    h *= 0x846ca68bu;
    h ^= h >> 16;
    return h;
}

// Uniform in [0, 1).
float hash01(int x, int y, int z)
{
    return float(hash3(uint(x), uint(y), uint(z))) / 4294967296.0;
}

void main()
{
    vec2 size = vec2(textureSize(texture0, 0));
    vec2 uv = fragTexCoord;

    float amount = clamp(tear, 0.0, 1.0);
    if (amount > 0.0) {
        int row = int(floor(uv.y * size.y));

        // Road Toads: a glitched row's segment smears or copies rather than going black.
        if (hash01(row, iTime, 3) < tearRowGlitch * amount) {
            float segmentMin = clamp(tearSegmentMinPx, 1.0, size.x);
            float segmentLength = mix(segmentMin, size.x, hash01(row, iTime, 4));
            float segmentStart = floor(hash01(row, iTime, 5) * size.x);
            float col = floor(uv.x * size.x);
            if (mod(col - segmentStart + size.x, size.x) < segmentLength) {
                if (hash01(row, iTime, 6) < tearSmearChance) {
                    uv.x = (floor(hash01(row, iTime, 7) * size.x) + 0.5) / size.x;
                }
                else {
                    int copyRows = max(tearCopyRows, 1);
                    int dy = 1 + int(hash01(row, iTime, 8) * float(copyRows));
                    if (hash01(row, iTime, 9) < 0.5) {
                        dy = -dy;
                    }
                    float fromRow = clamp(float(row + dy), 0.0, size.y - 1.0);
                    uv.y = (fromRow + 0.5) / size.y;
                }
            }
        }

        int cellRows = max(tearBandRows, 2);
        int cell = row / cellRows;
        int inCell = row - cell * cellRows;
        int split = 1 + int(hash01(cell, iTime, 0) * float(cellRows - 1));
        int band = cell * 2;
        if (inCell >= split) {
            band += 1;
        }

        if (hash01(band, iTime, 1) < tearBandChance * amount) {
            float shift = (hash01(band, iTime, 2) * 2.0 - 1.0) * tearShiftPx * amount;
            uv.x += floor(shift + 0.5) / size.x;
        }

        // Road Toads: wrap round rather than black.
        uv.x = fract(uv.x);
    }

    vec4 c = texture(texture0, uv);

    // Road Toads: the nearest palette entry, then its remap if it has one.
    float bestDist2 = paletteMatchDist * paletteMatchDist;
    int best = -1;
    for (int i = 0; i < paletteCount; i++) {
        vec3 d = c.rgb - palette[i];
        float dist2 = dot(d, d);
        if (dist2 <= bestDist2) {
            bestDist2 = dist2;
            best = i;
        }
    }
    if (best >= 0 && paletteTo[best].a > 0.5) {
        c.rgb = paletteTo[best].rgb;
    }

    finalColor = c;
}
