// SPDX-License-Identifier: MIT
// Pear test ROM "obj2d": Engine A's OBJs on the top screen, one page per PAGE_FRAMES frames;
// the bottom screen says what a correct picture looks like.
//   0 every shape/size (4bpp, 1D mapping), bordered so sizes show; the four flips
//   1 2D mapping (4bpp and 8bpp) and OBJ extended palettes
//   2 affine OBJs: rotated, double size, scaled
//   3 priorities: OBJs against a BG, and OBJ against OBJ (DS 9-bit rule)
//   4 1D bitmap OBJs with alpha holes, and the OBJ window
//   5 2D bitmap OBJ, OBJ mosaic, and the DS vertical wrap
#include "pear2d.h"

#define A 0

static u8 pix[64 * 64];

// Upload a w x h sprite image (`pix`, palette indices) as tiles starting at `tile`.
static void upload(int tile, int w, int h, int bpp8, int map2d)
{
    volatile u16 *v = OBJ_VRAM(A);
    for (int ty = 0; ty < h / 8; ty++)
        for (int tx = 0; tx < w / 8; tx++)
        {
            int off; // byte offset of this 8x8 tile
            if (map2d)
                off = bpp8 ? ((tile & ~1) + ty * 32 + tx * 2) * 32 : (tile + ty * 32 + tx) * 32;
            else
                off = tile * 32 + (ty * (w / 8) + tx) * (bpp8 ? 64 : 32);
            for (int y = 0; y < 8; y++)
                for (int x = 0; x < 8; x += bpp8 ? 2 : 4)
                {
                    const u8 *p = &pix[(ty * 8 + y) * w + tx * 8 + x];
                    u16 val = bpp8 ? (p[0] | p[1] << 8) : (p[0] | p[1] << 4 | p[2] << 8 | p[3] << 12);
                    v[(off + y * (bpp8 ? 8 : 4) + x / (bpp8 ? 1 : 2)) / 2] = val;
                }
        }
}

static void fill_bordered(int w, int h, int fill, int border)
{
    for (int y = 0; y < h; y++)
        for (int x = 0; x < w; x++)
            pix[y * w + x] = (x == 0 || y == 0 || x == w - 1 || y == h - 1) ? border : fill;
}

// The F glyph scaled up `s` times into a (8s x 8s) image, colour `c` on `bg`.
static void fill_f(int s, int c, int bg)
{
    int w = 8 * s;
    for (int y = 0; y < w; y++)
        for (int x = 0; x < w; x++)
            pix[y * w + x] = (glyph_f[y / s] & (0x80 >> (x / s))) ? c : bg;
}

static void obj(int i, int x, int y, int shape, int size, int tile, int pal, int prio, u16 a0, u16 a1)
{
    volatile u16 *o = OAMP(A) + i * 4;
    o[0] = (y & 0xFF) | shape << 14 | a0;
    o[1] = (x & 0x1FF) | size << 14 | a1;
    o[2] = tile | prio << 10 | pal << 12;
}

static void affine(int g, int pa, int pb, int pc, int pd)
{
    volatile u16 *o = OAMP(A);
    o[g * 16 + 3] = pa;
    o[g * 16 + 7] = pb;
    o[g * 16 + 11] = pc;
    o[g * 16 + 15] = pd;
}

static void reset(void)
{
    DISPCNT(A) = 0;
    for (int n = 0; n < 4; n++)
        BGCNT(A, n) = 0;
    BLDCNT(A) = 0;
    MOSAIC(A) = 0;
    VRAMCNT(BANK_A) = 0x81; // BG
    VRAMCNT(BANK_B) = 0x82; // OBJ
    VRAMCNT(BANK_F) = 0x80; // LCDC (OBJ extended palette on page 1)
    vram_fill(BG_VRAM(A), 0x10000, 0);
    vram_fill(OBJ_VRAM(A), 0x10000, 0);
    for (int i = 0; i < 128; i++)
        OAMP(A)[i * 4] = 0x0200; // disabled
    volatile u16 *bp = BG_PAL(A), *op = OBJ_PAL(A);
    bp[0] = col15(4, 4, 6);
    const u16 c[6] = {col15(31, 0, 0), col15(0, 31, 0), col15(0, 0, 31), col15(31, 31, 0), col15(0, 31, 31), col15(31, 0, 31)};
    for (int p = 0; p < 6; p++)
    {
        op[(p + 1) * 16 + 1] = c[p];
        op[(p + 1) * 16 + 2] = col15(31, 31, 31);
    }
    for (int i = 0; i < 6; i++)
        op[200 + i] = c[i];
}

static void page_shapes(void)
{
    reset();
    // (shape, size) -> (w, h)
    static const int dims[3][4][2] = {
        {{8, 8}, {16, 16}, {32, 32}, {64, 64}},
        {{16, 8}, {32, 8}, {32, 16}, {64, 32}},
        {{8, 16}, {8, 32}, {16, 32}, {32, 64}},
    };
    static const int pos[3][4][2] = {
        {{4, 4}, {16, 4}, {36, 4}, {72, 4}},
        {{4, 76}, {24, 76}, {60, 76}, {96, 76}},
        {{4, 116}, {16, 116}, {28, 116}, {48, 116}},
    };
    int tile = 0, i = 0;
    for (int s = 0; s < 3; s++)
        for (int z = 0; z < 4; z++)
        {
            int w = dims[s][z][0], h = dims[s][z][1];
            fill_bordered(w, h, 1, 2);
            upload(tile, w, h, 0, 0);
            obj(i++, pos[s][z][0], pos[s][z][1], s, z, tile, s + 1, 0, 0, 0);
            tile += w * h / 64;
        }
    fill_f(1, 1, 0);
    upload(tile, 8, 8, 0, 0);
    for (int f = 0; f < 4; f++)
        obj(i++, 160 + f * 16, 8, 0, 0, tile, 4, 0, 0, (f & 1) << 12 | (f >> 1) << 13);
    DISPCNT(A) = 0x10000 | 0x1000 | 0x10; // OBJ on, 1D mapping (32-byte boundary)
    label("PAGE 0: OBJ SHAPES AND SIZES",
          "Row 1: red squares 8,16,32,64.\n"
          "Row 2 (y=76): green wide\n"
          "16x8, 32x8, 32x16, 64x32.\n"
          "Row 3 (y=116): blue tall 8x16,\n"
          "8x32, 16x32, 32x64.\n"
          "Every box has a 1-px white\n"
          "border on all four sides.\n"
          "Top right: 4 yellow Fs:\n"
          "normal, H-flip, V-flip, HV.");
}

static void page_mapping(void)
{
    reset();
    // 4bpp 16x16 in 2D mapping at tile 2: its quarter tiles sit at matrix positions 2, 3, 34,
    // 35, filled with colours 3-6 (red, green, blue, yellow in palette 1).
    for (int q = 0; q < 4; q++)
    {
        for (int y = 0; y < 8; y++)
            for (int x = 0; x < 8; x++)
                pix[y * 8 + x] = 3 + q;
        int t = 2 + (q & 1) + (q >> 1) * 32; // 2D matrix position of quarter q
        upload(t, 8, 8, 0, 1);
    }
    volatile u16 *op = OBJ_PAL(A);
    op[1 * 16 + 3] = col15(31, 0, 0);
    op[1 * 16 + 4] = col15(0, 31, 0);
    op[1 * 16 + 5] = col15(0, 0, 31);
    op[1 * 16 + 6] = col15(31, 31, 0);
    obj(0, 16, 16, 0, 1, 2, 1, 0, 0, 0);
    obj(1, 48, 16, 0, 1, 2, 1, 0, 0, 0x1000); // H-flipped copy

    // 8bpp 16x16 in 2D mapping at tile 64: quarters 200..203 (standard palette).
    for (int y = 0; y < 16; y++)
        for (int x = 0; x < 16; x++)
            pix[y * 16 + x] = 200 + (x / 8) + (y / 8) * 2;
    upload(64, 16, 16, 1, 1);
    obj(2, 16, 56, 0, 1, 64, 0, 0, 0x2000, 0);

    // 8bpp Fs at tile 128 with OBJ extended palettes 0-3 (VRAM F): colour 1 = red, green,
    // blue, white.
    fill_f(1, 1, 0);
    upload(128, 8, 8, 1, 1);
    volatile u16 *ext = (volatile u16 *)0x06890000; // VRAM F in LCDC
    vram_fill(ext, 0x1000, 0);
    const u16 ec[4] = {col15(31, 0, 0), col15(0, 31, 0), col15(0, 0, 31), col15(31, 31, 31)};
    for (int p = 0; p < 4; p++)
        ext[p * 256 + 1] = ec[p];
    // With DISPCNT.31 every 8bpp OBJ uses the extended palettes: the quarters OBJ above (palette
    // 0) needs its colours 200-203 there too.
    for (int i = 0; i < 4; i++)
        ext[200 + i] = OBJ_PAL(A)[200 + i];
    VRAMCNT(BANK_F) = 0x85; // OBJ extended palette
    for (int p = 0; p < 4; p++)
        obj(3 + p, 16 + p * 16, 96, 0, 0, 128, p, 0, 0x2000, 0);
    DISPCNT(A) = 0x10000 | 0x1000 | 1u << 31; // OBJ on, 2D mapping, OBJ ext palettes
    label("PAGE 1: 2D MAPPING, EXT PALETTES",
          "Two 16x16 squares at y=16:\n"
          "quarters red TL, green TR,\n"
          "blue BL, yellow BR; the second\n"
          "is H-flipped (green TL, red\n"
          "TR, yellow BL, blue BR).\n"
          "At y=56 the same colours from\n"
          "an 8bpp 2D-mapped OBJ.\n"
          "At y=96: 4 Fs in red, green,\n"
          "blue, white (OBJ ext palettes\n"
          "0-3 from VRAM F).");
}

#define C45 181

static void page_affine(void)
{
    reset();
    fill_f(4, 1, 2);
    upload(0, 32, 32, 0, 0);
    affine(0, 256, 0, 0, 256);       // identity
    affine(1, C45, -C45, C45, C45);  // 45 degrees
    affine(2, 128, 0, 0, 128);       // 2x magnification
    obj(0, 8, 8, 0, 2, 0, 1, 0, 0, 0);                    // plain
    obj(1, 56, 8, 0, 2, 0, 2, 0, 0x100, 1 << 9);           // rotated, normal size
    obj(2, 104, 0, 0, 2, 0, 3, 0, 0x300, 1 << 9);          // rotated, double size
    obj(3, 8, 80, 0, 2, 0, 4, 0, 0x300, 2 << 9);           // 2x, double size
    obj(4, 104, 96, 0, 2, 0, 5, 0, 0x100, 0 << 9);         // identity affine
    DISPCNT(A) = 0x10000 | 0x1000 | 0x10;
    label("PAGE 2: AFFINE OBJS",
          "Top: a 32x32 red F on white;\n"
          "a green F rotated 45 deg with\n"
          "its corners clipped to 32x32;\n"
          "a blue F rotated 45 deg whole\n"
          "in a 64x64 double-size box.\n"
          "Below left: a yellow F shown\n"
          "2x (64x64). Below right: a\n"
          "cyan F, identity affine, same\n"
          "as the plain one.");
}

static void page_priority(void)
{
    reset();
    // BG0: a grey band over map rows 8-15 (y 64-127), priority 1.
    volatile u16 *chr = BG_VRAM(A);
    tile4_solid(chr, 1, 1);
    BG_PAL(A)[1] = col15(16, 16, 16);
    volatile u16 *map = BG_VRAM(A) + 31 * 0x400;
    for (int r = 8; r < 16; r++)
        for (int c = 0; c < 32; c++)
            map[r * 32 + c] = 1;
    BGCNT(A, 0) = 1 | 31 << 8;
    fill_bordered(32, 32, 1, 2);
    upload(0, 32, 32, 0, 0);
    obj(0, 24, 48, 0, 2, 0, 1, 0, 0, 0);   // prio 0: over the band
    obj(1, 72, 48, 0, 2, 0, 2, 2, 0, 0);   // prio 2: behind the band
    obj(10, 140, 40, 0, 2, 0, 3, 1, 0, 0); // index 10 prio 1 (blue)
    obj(11, 156, 56, 0, 2, 0, 4, 1, 0, 0); // index 11 prio 1 (yellow): under blue
    obj(12, 140, 120, 0, 2, 0, 5, 1, 0, 0); // index 12 prio 1 (cyan)
    obj(13, 156, 136, 0, 2, 0, 6, 0, 0, 0); // index 13 prio 0 (magenta): over cyan
    DISPCNT(A) = 0x10000 | 0x1000 | 0x100 | 0x10;
    label("PAGE 3: PRIORITIES",
          "Grey band at y=64..127.\n"
          "Red box (prio 0) overlaps the\n"
          "band and is drawn over it.\n"
          "Green box (prio 2): the band\n"
          "covers its lower part.\n"
          "Right top: blue over yellow\n"
          "(same prio, lower index wins).\n"
          "Right bottom: magenta over\n"
          "cyan (prio 0 beats prio 1\n"
          "despite the higher index).");
}

static void page_bitmap_window(void)
{
    reset();
    // 1D bitmap OBJ, 128-byte boundary: 32x32 gradient with a 8x8-checker of alpha holes.
    volatile u16 *v = OBJ_VRAM(A);
    for (int y = 0; y < 32; y++)
        for (int x = 0; x < 32; x++)
            v[y * 32 + x] = col15(x, y, 20) | ((((x / 8) + (y / 8)) & 1) ? 0 : 0x8000);
    obj(0, 16, 16, 0, 2, 0, 15, 0, 3 << 10, 0); // bitmap OBJ, tile 0, alpha 15

    // OBJ window: a 64x64 sprite (tile at 16K) with a filled diamond; inside shows BG1 (green),
    // outside BG0 (purple).
    for (int y = 0; y < 64; y++)
        for (int x = 0; x < 64; x++)
        {
            int dx = x < 32 ? 31 - x : x - 32, dy = y < 32 ? 31 - y : y - 32;
            pix[y * 64 + x] = (dx + dy < 32) ? 1 : 0;
        }
    upload(512, 64, 64, 0, 0); // 4bpp 1D, tile 512 = 16K with the 32-byte boundary
    obj(1, 120, 80, 0, 3, 512, 1, 0, 2 << 10, 0);
    volatile u16 *chr = BG_VRAM(A);
    tile4_solid(chr, 1, 1);
    tile4_solid(chr, 2, 2);
    BG_PAL(A)[1] = col15(16, 0, 20);
    BG_PAL(A)[2] = col15(0, 24, 0);
    volatile u16 *m0 = BG_VRAM(A) + 31 * 0x400, *m1 = BG_VRAM(A) + 30 * 0x400;
    for (int i = 0; i < 32 * 32; i++)
    {
        m0[i] = 1;
        m1[i] = 2;
    }
    BGCNT(A, 0) = 1 | 31 << 8;
    BGCNT(A, 1) = 1 | 30 << 8;
    WINOUT(A) = 0x0001 | 0x0010 | (0x0002 | 0x0010) << 8; // outside: BG0+OBJ, OBJ win: BG1+OBJ
    DISPCNT(A) = 0x10000 | 0x1000 | 0x300 | 0x10 | 0x40 | 0x8000; // 1D bitmap OBJs, OBJ window
    label("PAGE 4: BITMAP OBJ, OBJ WINDOW",
          "Top left (16,16): a 32x32\n"
          "gradient, 8x8 checker of\n"
          "holes showing the purple BG\n"
          "(top-left cell solid).\n"
          "Centre: a green diamond\n"
          "64x64 at (120,80): the OBJ\n"
          "window shows BG1 (green)\n"
          "inside, BG0 (purple) outside;\n"
          "the sprite itself is unseen.");
}

static void page_mosaic_wrap(void)
{
    reset();
    // 2D bitmap OBJ (128-dot wide source): tile 200h = (200h AND 0Fh)*10h + (200h AND NOT 0Fh)*80h
    // = 64K into OBJ VRAM. 32x32, red falling and green rising left to right.
    volatile u16 *v = OBJ_VRAM(A) + 0x8000;
    for (int y = 0; y < 32; y++)
        for (int x = 0; x < 32; x++)
            v[y * 128 + x] = col15(31 - x, x, y) | 0x8000;
    obj(0, 16, 16, 0, 2, 0x200, 15, 0, 3 << 10, 0);

    // OBJ mosaic 8x8: a 32x32 F (2D-mapped 4bpp at tile 256) plain and with mosaic.
    fill_f(4, 1, 2);
    upload(256, 32, 32, 0, 1);
    obj(1, 64, 16, 0, 2, 256, 1, 0, 0, 0);
    obj(2, 104, 16, 0, 2, 256, 1, 0, 0x1000, 0);

    // DS vertical wrap: a 64x64 box (tile 8) in a double-size affine area (128 lines) at
    // y=170, X centred at 160: its area covers lines 170-191 and, wrapped, 0-41. The 64x64 box
    // sits in the middle of the area (rows 32-95): lines 202-255 (off screen) and 0-9 (wrapped).
    fill_bordered(64, 64, 1, 2);
    upload(8, 64, 64, 0, 1);
    affine(0, 128, 0, 0, 128); // 2x: the box fills the whole 128x128 area
    obj(3, 128, 170, 0, 3, 8, 3, 0, 0x300, 0);
    MOSAIC(A) = 7 << 8 | 7 << 12;
    DISPCNT(A) = 0x10000 | 0x1000; // 2D tile mapping, 2D bitmap mapping 128 dots wide
    label("PAGE 5: 2D BITMAP, MOSAIC, WRAP",
          "Top left: a 32x32 bitmap OBJ,\n"
          "red to green left to right.\n"
          "Then two 32x32 red Fs: plain,\n"
          "and blocky (8x8 OBJ mosaic).\n"
          "Bottom: a blue box magnified\n"
          "2x to 128x128 at y=170, x=128:\n"
          "its top 22 lines at the bottom\n"
          "of the screen and its lower\n"
          "part wrapped to lines 0-41\n"
          "(the DS shows both parts).");
}

int main(void)
{
    label_init();
    POWCNT1 = 0x820F;
    void (*pages[])(void) = {page_shapes, page_mapping, page_affine, page_priority, page_bitmap_window, page_mosaic_wrap};
    for (unsigned i = 0; i < sizeof(pages) / sizeof(pages[0]); i++)
    {
        pages[i]();
        wait_frames(PAGE_FRAMES);
    }
    while (1)
        swiWaitForVBlank();
}
