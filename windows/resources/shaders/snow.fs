#version 330

// Snow on the ice (src/snow.rs): the grid of what each game pixel is (one byte each), drawn in one pass. Swept
// ice and pixels that aren't ice show nothing (the ice and its reflections underneath); snow is one of two tones by
// world tile, like the board's checker, or the rim colour beside swept ice; ridges are their own colour.

in vec2 fragTexCoord;
in vec4 fragColor;

uniform sampler2D cover;    // R8, GRID_W x GRID_H, the byte values below
uniform vec2 grid_size;
uniform vec2 screen_size;
// Screen position of the grid's top left, and the world y of its top.
uniform vec2 origin;
uniform float world_top;
uniform vec4 snow_0;
uniform vec4 snow_1;
uniform vec4 rim_color;
uniform vec4 ridge_color;

out vec4 finalColor;

const int SWEPT = 0;
const int SNOW = 1;
const int RIDGE = 2;

int cover_at(ivec2 g)
{
    if (g.x < 0 || g.y < 0 || g.x >= int(grid_size.x) || g.y >= int(grid_size.y)) return -1;
    return int(texelFetch(cover, g, 0).r * 255.0 + 0.5);
}

void main()
{
    vec2 s = vec2(gl_FragCoord.x, screen_size.y - gl_FragCoord.y);
    ivec2 g = ivec2(floor(s - origin));
    int c = cover_at(g);
    if (c == RIDGE) {
        finalColor = ridge_color;
        return;
    }
    if (c != SNOW) discard;

    if (cover_at(g + ivec2(-1, 0)) == SWEPT || cover_at(g + ivec2(1, 0)) == SWEPT ||
        cover_at(g + ivec2(0, -1)) == SWEPT || cover_at(g + ivec2(0, 1)) == SWEPT) {
        finalColor = rim_color;
        return;
    }

    ivec2 tile = ivec2(floor(vec2(float(g.x), world_top + float(g.y)) / 8.0));
    finalColor = ((tile.x + tile.y) & 1) == 0 ? snow_0 : snow_1;
}
