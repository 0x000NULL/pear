// SPDX-License-Identifier: MIT
// Pear test ROM "gx3d": the 3D rendering engine's per-frame effects on Engine A (top screen, BG0
// in 3D mode), one page per PAGE_FRAMES frames, described on the bottom screen. Every page draws
// flat-coloured quads and triangles through the geometry command ports with identity matrices,
// so a vertex is placed straight in clip space: x = px * 32 - 4096 puts it on pixel column px,
// y likewise for rows (4096 at the top, -4096 at the bottom), and w is 1.0, so the z-buffer
// depth is z * 4 + 3FFFh in 15-bit units (GBATEK "DS 3D Polygon Definitions by Vertices").
//   0 edge marking: three opaque quads, two sharing a polygon ID
//   1 fog: four bands at four depths with the fog bit, one band without it, a fogged rear plane
//   2 translucency: overlapping translucent quads with different and equal polygon IDs
//   3 toon shading: the vertex colour's red picks the toon table entry
//   4 highlight shading: the same quads, toon colour added
//   5 anti-aliasing: an opaque and a translucent triangle with sloped edges
//   6 polygon size: small opaque squares, neither edge marking nor anti-aliasing
//   7 polygon size with edge marking on (rear plane and polygons the same ID: no edge colour)
//   8 translucent depth updates (POLYGON_ATTR.11) over a transparent rear plane
//   9 alpha blending off: translucent polygons overwrite, drawn small
//  10 toon shading on a textured polygon (texture times the toon colour)
//  11 highlight shading on the same (plus the toon colour)
//  12 display capture of the 3D picture alone, shown through VRAM display mode
#include "pear2d.h"

#define DISP3DCNT R16(0x04000060)
#define EDGE_COLOR(n) R16(0x04000330 + 2 * (n))
#define CLEAR_COLOR R32(0x04000350)
#define CLEAR_DEPTH R16(0x04000354)
#define FOG_COLOR R32(0x04000358)
#define FOG_OFFSET R16(0x0400035C)
#define FOG_TABLE(n) R32(0x04000360 + 4 * (n))
#define TOON(n) R16(0x04000380 + 2 * (n))
#define MTX_MODE R32(0x04000440)
#define MTX_IDENTITY R32(0x04000454)
#define COLOR R32(0x04000480)
#define VTX_16 R32(0x0400048C)
#define POLYGON_ATTR R32(0x040004A4)
#define TEXIMAGE_PARAM R32(0x040004A8)
#define BEGIN_VTXS R32(0x04000500)
#define END_VTXS R32(0x04000504)
#define SWAP_BUFFERS R32(0x04000540)
#define VIEWPORT R32(0x04000580)
#define TEXCOORD R32(0x04000488)

#define QUADS 1
#define TRIANGLES 0
// POLYGON_ATTR: both faces shown, alpha, polygon ID, mode (0 modulation, 2 toon/highlight)
#define ATTR(alpha, id, mode) (0xC0 | (mode) << 4 | (alpha) << 16 | (id) << 24)
#define ATTR_FOG (1 << 15)
#define ATTR_DEPTH (1 << 11) // translucent pixels set the depth buffer

static void vtx(int px, int py, int z)
{
    int x = px * 32 - 4096;
    int y = 4096 - py * 8192 / 192;
    VTX_16 = (x & 0xFFFF) | (u32)(y & 0xFFFF) << 16;
    VTX_16 = z & 0xFFFF;
}

static void quad(int x0, int y0, int x1, int y1, int z, u16 color, u32 attr)
{
    POLYGON_ATTR = attr;
    TEXIMAGE_PARAM = 0;
    BEGIN_VTXS = QUADS;
    COLOR = color;
    vtx(x0, y0, z);
    vtx(x0, y1, z);
    vtx(x1, y1, z);
    vtx(x1, y0, z);
    END_VTXS = 0;
}

// A quad whose left and right edges get their own vertex colours (toon pages).
static void quad2(int x0, int y0, int x1, int y1, u16 left, u16 right, u32 attr)
{
    POLYGON_ATTR = attr;
    TEXIMAGE_PARAM = 0;
    BEGIN_VTXS = QUADS;
    COLOR = left;
    vtx(x0, y0, 0);
    vtx(x0, y1, 0);
    COLOR = right;
    vtx(x1, y1, 0);
    vtx(x1, y0, 0);
    END_VTXS = 0;
}

static void tri(int xa, int ya, int xb, int yb, int xc, int yc, u16 color, u32 attr)
{
    POLYGON_ATTR = attr;
    TEXIMAGE_PARAM = 0;
    BEGIN_VTXS = TRIANGLES;
    COLOR = color;
    vtx(xa, ya, 0);
    vtx(xb, yb, 0);
    vtx(xc, yc, 0);
    END_VTXS = 0;
}

static void begin_scene(void)
{
    MTX_MODE = 0; // projection
    MTX_IDENTITY = 0;
    MTX_MODE = 2; // position and vector
    MTX_IDENTITY = 0;
    VIEWPORT = 0 | 0 << 8 | 255 << 16 | 191 << 24;
}

static void scene_edge(void)
{
    quad(24, 40, 120, 150, 0, col15(31, 0, 0), ATTR(31, 8, 0));     // red, ID 8
    quad(120, 40, 200, 150, 0, col15(0, 0, 31), ATTR(31, 8, 0));    // blue, ID 8, touching red
    quad(80, 90, 160, 180, -2048, col15(0, 31, 0), ATTR(31, 16, 0)); // green, ID 16, nearer
}

static void scene_fog(void)
{
    // bands at z = -3072, -1024, 1024, 3072 (depths 0FFFh, 2FFFh, 4FFFh, 6FFFh)
    static const int z[4] = {-3072, -1024, 1024, 3072};
    for (int i = 0; i < 4; i++)
        quad(16, 16 + i * 40, 176, 48 + i * 40, z[i], col15(0, 0, 31), ATTR(31, 1, 0) | ATTR_FOG);
    quad(192, 96, 240, 128, 1024, col15(0, 0, 31), ATTR(31, 2, 0)); // no fog bit, depth 4FFFh
}

static void scene_translucent(void)
{
    quad(16, 16, 112, 112, 0, col15(31, 0, 0), ATTR(16, 1, 0));    // red, ID 1
    quad(64, 64, 160, 160, 0, col15(0, 31, 0), ATTR(16, 2, 0));    // green, ID 2: blends twice
    quad(168, 16, 232, 96, 0, col15(31, 31, 0), ATTR(16, 3, 0));   // yellow, ID 3
    quad(200, 56, 248, 176, 0, col15(31, 31, 0), ATTR(16, 3, 0));  // yellow, ID 3: once
}

// An 8x8 direct-colour texture in texture slot 0 (VRAM bank A): four 2-texel grey bands across
// s, at 31, 20, 10 and 0, all opaque.
static void upload_bands(void)
{
    static const int grey[4] = {31, 20, 10, 0};
    VRAMCNT(BANK_A) = 0x80; // LCDC, for the CPU
    for (int t = 0; t < 8; t++)
        for (int s = 0; s < 8; s++)
            LCDC_BANK(BANK_A)[t * 8 + s] = col15(grey[s / 2], grey[s / 2], grey[s / 2]) | 0x8000;
    VRAMCNT(BANK_A) = 0x83; // texture image slot 0
}

// A quad textured with the bands, its vertex red (the toon index) `red`.
static void quad_bands(int x0, int y0, int x1, int y1, int red, int id)
{
    POLYGON_ATTR = ATTR(31, id, 2);
    TEXIMAGE_PARAM = 7u << 26; // direct colour, 8x8, offset 0, no repeat
    BEGIN_VTXS = QUADS;
    COLOR = col15(red, 0, 0);
    TEXCOORD = 0;
    vtx(x0, y0, 0);
    TEXCOORD = (u32)(8 * 16) << 16;
    vtx(x0, y1, 0);
    TEXCOORD = (8 * 16) | (u32)(8 * 16) << 16;
    vtx(x1, y1, 0);
    TEXCOORD = 8 * 16;
    vtx(x1, y0, 0);
    END_VTXS = 0;
}

static void scene_toon_tex(void)
{
    quad_bands(16, 24, 240, 88, 31, 1);   // toon entry 31: white (16,16,16)
    quad_bands(16, 104, 240, 168, 16, 1); // toon entry 16: yellow (16,16,0)
}

static void scene_edge_captured(void)
{
    scene_edge();
    // page 10's toon strip (6-bit 33/22/11/0: the odd ones show the 15-bit truncation), ID 0 like
    // the rear plane so that edge marking leaves it alone
    quad_bands(16, 6, 240, 32, 31, 0);
    // capture enable, sources A+B blended with EVA 16 and EVB 0 (A alone, times its alpha bit:
    // the transparent rear plane captures black), A = 3D only, 256x192, into VRAM B at offset 0
    DISPCAP = 1u << 31 | 2u << 29 | 1u << 24 | 3u << 20 | 1u << 16 | 16;
}

static void scene_trans_depth(void)
{
    // the near red quad first in Y order (bottom 80 < 100), the far green one after
    quad(20, 20, 110, 80, -2048, col15(31, 0, 0), ATTR(16, 5, 0) | ATTR_DEPTH);
    quad(60, 40, 150, 100, 0, col15(0, 31, 0), ATTR(16, 6, 0));
    quad(20, 110, 110, 170, -2048, col15(31, 0, 0), ATTR(16, 5, 0));
    quad(60, 130, 150, 190, 0, col15(0, 31, 0), ATTR(16, 6, 0));
}

static void scene_toon(void)
{
    // red channel 0..31 across each quad: toon entries 0..31 left to right
    quad2(16, 24, 240, 88, col15(0, 31, 31), col15(31, 31, 31), ATTR(31, 1, 2));
    quad2(16, 104, 240, 168, col15(0, 0, 0), col15(31, 0, 0), ATTR(31, 2, 2));
}

static void scene_aa(void)
{
    tri(40, 20, 120, 60, 60, 170, col15(31, 31, 31), ATTR(31, 1, 0)); // opaque
    tri(150, 30, 240, 50, 180, 160, col15(31, 31, 31), ATTR(20, 2, 0)); // translucent
    // an orange square of two opaque triangles: no seam on their shared diagonal
    tri(130, 150, 170, 150, 130, 186, col15(31, 16, 0), ATTR(31, 3, 0));
    tri(170, 150, 170, 186, 130, 186, col15(31, 16, 0), ATTR(31, 3, 0));
}

static void scene_size(void)
{
    // a row of four 8x8 squares sharing edges, and two apart
    for (int i = 0; i < 4; i++)
        quad(40 + i * 8, 40, 48 + i * 8, 48, 0, col15(31, 31, 31), ATTR(31, 1, 0));
    quad(120, 40, 128, 48, 0, col15(31, 31, 31), ATTR(31, 1, 0));
    quad(160, 40, 176, 72, 0, col15(31, 31, 31), ATTR(31, 1, 0));
    // a 2-pixel-wide sliver and a 1-pixel one
    quad(40, 100, 42, 160, 0, col15(31, 31, 0), ATTR(31, 1, 0));
    quad(60, 100, 61, 160, 0, col15(31, 31, 0), ATTR(31, 1, 0));
    // a diamond: sloped lower/right edges
    POLYGON_ATTR = ATTR(31, 1, 0);
    TEXIMAGE_PARAM = 0;
    BEGIN_VTXS = QUADS;
    COLOR = col15(0, 31, 31);
    vtx(160, 100, 0);
    vtx(130, 130, 0);
    vtx(160, 160, 0);
    vtx(190, 130, 0);
    END_VTXS = 0;
}

static void run_page(void (*scene)(void), int frames)
{
    while (frames--)
    {
        begin_scene();
        scene();
        SWAP_BUFFERS = 0; // auto-sort translucent polygons, z-buffering
        swiWaitForVBlank();
    }
}

static void rear(u16 color, int fog, int id)
{
    CLEAR_COLOR = color | (fog ? 0x8000 : 0) | 31 << 16 | (u32)id << 24; // opaque
    CLEAR_DEPTH = 0x7FFF;
}

int main(void)
{
    label_init();
    POWCNT1 = 0x820F;
    VRAMCNT(BANK_A) = 0x81; // Engine A BG VRAM (unused: no textures)
    DISPCNT(0) = 0x10000 | 0x100 | 0x08; // graphics mode, BG0 on, BG0 is 3D
    BGCNT(0, 0) = 0;
    for (int i = 0; i < 8; i++)
        EDGE_COLOR(i) = col15(31, 0, 31);
    EDGE_COLOR(1) = col15(31, 31, 0); // IDs 08h-0Fh: yellow
    EDGE_COLOR(2) = col15(31, 31, 31); // IDs 10h-17h: white

    rear(col15(6, 6, 6), 0, 0);
    DISP3DCNT = 0x0020 | 0x0008; // edge marking, alpha blending
    label("PAGE 0: EDGE MARKING",
          "Grey rear plane (ID 0).\n"
          "Red (ID 8) and blue (ID 8)\n"
          "quads touch at x=120: no edge\n"
          "between them. Green (ID 16)\n"
          "is nearer. Yellow outlines on\n"
          "red/blue where they meet the\n"
          "rear or green is farther: none\n"
          "on red/blue next to green\n"
          "(green is nearer). White\n"
          "outline round green.");
    run_page(scene_edge, PAGE_FRAMES);

    // fog: white, density 4n at boundary n (n * 400h, FOG_SHIFT 0), the rear plane fogged
    FOG_COLOR = col15(31, 31, 31) | 31 << 16;
    FOG_OFFSET = 0;
    for (int i = 0; i < 8; i++)
        FOG_TABLE(i) = (u32)(16 * i) | (u32)(16 * i + 4) << 8 | (u32)(16 * i + 8) << 16 | (u32)(16 * i + 12) << 24;
    rear(col15(0, 0, 0), 1, 0);
    DISP3DCNT = 0x0080 | 0x0008; // fog, alpha blending; FOG_SHIFT 0
    label("PAGE 1: FOG",
          "White fog, density 4n at depth\n"
          "(n+1)*400h. Four blue bands,\n"
          "depths 0FFFh/2FFFh/4FFFh/6FFFh,\n"
          "lighter downwards. Right: a\n"
          "band at 4FFFh WITHOUT the fog\n"
          "bit: pure blue. The black rear\n"
          "plane (depth 7FFFh) is fogged\n"
          "to density 123 (near white).");
    run_page(scene_fog, PAGE_FRAMES);

    rear(col15(0, 0, 16), 0, 0);
    DISP3DCNT = 0x0008;
    label("PAGE 2: TRANSLUCENCY",
          "Alpha 16 over dark blue.\n"
          "Red (ID 1) under green (ID 2):\n"
          "their overlap blends both.\n"
          "Two yellow quads, both ID 3:\n"
          "their overlap is blended once\n"
          "(the second is not drawn\n"
          "there).");
    run_page(scene_translucent, PAGE_FRAMES);

    for (int i = 0; i < 32; i++)
        TOON(i) = i < 8 ? col15(0, 0, 16) : i < 16 ? col15(0, 16, 0) : i < 24 ? col15(16, 16, 0) : col15(16, 16, 16);
    rear(col15(8, 0, 0), 0, 0);
    DISP3DCNT = 0x0008; // toon
    label("PAGE 3: TOON",
          "Toon table, half intensity:\n"
          "entries 0-7 blue, 8-15 green,\n"
          "16-23 yellow, 24-31 white.\n"
          "Both quads: four equal dim\n"
          "bands, left to right (the\n"
          "vertex red indexes the table;\n"
          "green/blue unused).");
    run_page(scene_toon, PAGE_FRAMES);

    DISP3DCNT = 0x0008 | 0x0002; // highlight
    label("PAGE 4: HIGHLIGHT",
          "Same quads, highlight mode.\n"
          "Untextured, the toon colour\n"
          "is added to itself (GBATEK:\n"
          "((63+1)*(Rs+1)-1)/64 + Rs):\n"
          "the same four bands at full\n"
          "intensity.");
    run_page(scene_toon, PAGE_FRAMES);

    rear(col15(8, 8, 8), 0, 0);
    DISP3DCNT = 0x0010 | 0x0008; // anti-aliasing
    label("PAGE 5: ANTI-ALIASING",
          "Grey rear plane. Left: an\n"
          "opaque white triangle, its\n"
          "sloped edges anti-aliased.\n"
          "Right: a translucent one\n"
          "(alpha 20), not anti-aliased.\n"
          "Bottom: an orange square of\n"
          "two opaque triangles: outer\n"
          "edges smooth, no seam on the\n"
          "shared diagonal.");
    run_page(scene_aa, PAGE_FRAMES);

    rear(col15(0, 0, 0), 0, 1);
    DISP3DCNT = 0;
    label("PAGE 6: POLYGON SIZE",
          "Opaque, no edge marking, no\n"
          "AA: polygons lose their lower\n"
          "and right edges. Four 8x8\n"
          "squares in a row, one apart,\n"
          "a 16x32; yellow slivers 2 and\n"
          "1 pixels wide; a cyan diamond.");
    run_page(scene_size, PAGE_FRAMES);

    DISP3DCNT = 0x0020;
    label("PAGE 7: SIZE, EDGE MARKING",
          "The same with edge marking on.\n"
          "Rear plane and polygons are\n"
          "all ID 1, so no edge colour,\n"
          "but the lower and sloped right\n"
          "edges come back (vertical\n"
          "right edges stay excluded).");
    run_page(scene_size, PAGE_FRAMES);

    rear(col15(0, 0, 0), 0, 0);
    CLEAR_COLOR = 0; // transparent rear plane (alpha 0): the 2D backdrop shows through
    DISP3DCNT = 0x0008;
    label("PAGE 8: TRANSLUCENT DEPTH",
          "Transparent rear plane, alpha\n"
          "16 quads. Red is nearer and\n"
          "drawn first, so over the rear\n"
          "it is written unblended (old\n"
          "alpha 0). Green lies behind.\n"
          "Top: red sets depth (attr\n"
          "bit 11), so green is hidden\n"
          "where they overlap. Bottom:\n"
          "red keeps the old depth, so\n"
          "green blends over red there.");
    run_page(scene_trans_depth, PAGE_FRAMES);

    rear(col15(8, 8, 8), 0, 0);
    DISP3DCNT = 0;
    label("PAGE 9: BLENDING OFF",
          "Alpha blending off (DISP3DCNT\n"
          "bit 3): translucent quads\n"
          "overwrite, unblended, and are\n"
          "drawn small. Red (ID 1) then\n"
          "green (ID 2): green replaces\n"
          "red in the overlap. Yellow\n"
          "pair: flat yellow. Red spans\n"
          "rows 15-110: small (full size\n"
          "would add row 111).");
    run_page(scene_translucent, PAGE_FRAMES);

    // textured toon / highlight: the page-3 toon table (half intensity), a banded texture
    upload_bands();
    rear(col15(8, 0, 0), 0, 0);
    DISP3DCNT = 0x0008 | 0x0001; // textures, toon
    label("PAGE 10: TOON, TEXTURED",
          "Grey bands 31/20/10/0 (texture)\n"
          "times the toon colour. Top:\n"
          "entry 31, white 16: greys of\n"
          "6-bit 33/22/11/0. Bottom:\n"
          "entry 16, yellow 16: yellows\n"
          "33/22/11/0, no blue.\n"
          "GBATEK: ((Tt+1)*(Ts+1)-1)/64.");
    run_page(scene_toon_tex, PAGE_FRAMES);

    DISP3DCNT = 0x0008 | 0x0002 | 0x0001; // textures, highlight
    label("PAGE 11: HIGHLIGHT, TEXTURED",
          "Same quads, highlight: toon\n"
          "product + toon colour, max\n"
          "63. Top: greys 63/55/44/33.\n"
          "Bottom: yellows 63/55/44/33,\n"
          "blue 0.");
    run_page(scene_toon_tex, PAGE_FRAMES);

    // page 0's scene again, captured 3D-only into VRAM B and shown from there (VRAM display)
    VRAMCNT(BANK_B) = 0x80; // LCDC
    rear(col15(6, 6, 6), 0, 0);
    CLEAR_COLOR = col15(6, 6, 6); // the same grey, but alpha 0: totally transparent
    DISP3DCNT = 0x0020 | 0x0008 | 0x0001; // edge marking, alpha blending, textures
    DISPCNT(0) = 0x20000 | 1 << 18 | 0x100 | 0x08; // VRAM display, bank B
    label("PAGE 12: 3D CAPTURE",
          "Page 0's scene and page 10's\n"
          "toon strip, captured 3D only\n"
          "(DISPCAPCNT.24, A+B with EVA\n"
          "16, EVB 0) into VRAM B, shown\n"
          "by VRAM display. The rear\n"
          "plane is grey with alpha 0:\n"
          "its alpha bit is clear, so it\n"
          "captures black. The strip's\n"
          "6-bit 33/22/11 are truncated\n"
          "to 15-bit 16/11/5.");
    run_page(scene_edge_captured, PAGE_FRAMES);

    while (1)
    {
        begin_scene();
        scene_edge_captured();
        SWAP_BUFFERS = 0;
        swiWaitForVBlank();
    }
}
