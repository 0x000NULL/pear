// SPDX-License-Identifier: MIT
// Pear test ROM "fx2d": windows, colour special effects, BG mosaic and master brightness on
// Engine A (top screen), one page per PAGE_FRAMES frames, described on the bottom screen; the
// last page reprograms Engine B itself (bottom screen) and has no label:
//   0 windows: WIN0 over WIN1 over outside, WIN1's X2 = 0 meaning the right edge
//   1 alpha blending (8/16 + 8/16) and semi-transparent OBJs
//   2 brightness increase (EVY 8), with a window that disables effects on the right half
//   3 brightness decrease (EVY 8), same layout
//   4 BG mosaic 4x4 (left) next to the same BG without mosaic (right)
//   5 master brightness up 8: bars black, red, grey 16, white
//   6 master brightness down 8: the same bars
//   7 Engine B on the bottom screen: a 30-degree rotated affine BG3 (magenta Fs / green
//     squares), a blue text BG0 band over its top 64 lines blended 8/16 + 8/16 with it, a red
//     32x32 F OBJ at (180,120), all through master brightness down 4
#include "pear2d.h"

#define A 0
#define B 0x1000

static void solid_bg(int e, int n, int screen_block, int tile, int prio)
{
    volatile u16 *map = BG_VRAM(e) + screen_block * 0x400;
    for (int i = 0; i < 32 * 32; i++)
        map[i] = tile;
    BGCNT(e, n) = prio | 0 << 2 | screen_block << 8;
}

static void reset(void)
{
    DISPCNT(A) = 0;
    for (int n = 0; n < 4; n++)
    {
        BGCNT(A, n) = 0;
        BGHOFS(A, n) = 0;
        BGVOFS(A, n) = 0;
    }
    BLDCNT(A) = 0;
    BLDALPHA(A) = 0;
    BLDY(A) = 0;
    MOSAIC(A) = 0;
    MASTER_BRIGHT(A) = 0;
    WININ(A) = 0;
    WINOUT(A) = 0;
    VRAMCNT(BANK_A) = 0x81;
    VRAMCNT(BANK_B) = 0x82;
    vram_fill(BG_VRAM(A), 0x10000, 0);
    vram_fill(OBJ_VRAM(A), 0x8000, 0);
    for (int i = 0; i < 128; i++)
        OAMP(A)[i * 4] = 0x0200;
    volatile u16 *p = BG_PAL(A);
    p[0] = col15(0, 0, 0);
    p[1] = col15(0, 0, 31);
    p[2] = col15(0, 31, 0);
    p[3] = col15(31, 0, 0);
    p[4] = col15(16, 16, 16);
    p[5] = col15(31, 31, 31);
    volatile u16 *chr = BG_VRAM(A);
    for (int c = 1; c <= 5; c++)
        tile4_solid(chr, c, c);
    OBJ_PAL(A)[1] = col15(31, 31, 0);
}

// A 32x32 4bpp OBJ of solid colour 1 at OBJ tile 0 (1D mapping).
static void obj_square(int i, int x, int y, int mode)
{
    volatile u16 *v = OBJ_VRAM(A);
    for (int k = 0; k < 16 * 16; k++)
        v[k] = 0x1111;
    volatile u16 *o = OAMP(A) + i * 4;
    o[0] = y | mode << 10;
    o[1] = x | 2 << 14;
    o[2] = 0;
}

static void page_windows(void)
{
    reset();
    solid_bg(A, 0, 31, 1, 3);
    solid_bg(A, 1, 30, 2, 2);
    solid_bg(A, 2, 29, 3, 1);
    WIN0H(A) = 32 << 8 | 96;
    WIN0V(A) = 32 << 8 | 96;
    WIN1H(A) = 64 << 8 | 0; // X2 = 0: up to the right edge
    WIN1V(A) = 64 << 8 | 160;
    WININ(A) = 0x02 | 0x04 << 8;
    WINOUT(A) = 0x01;
    DISPCNT(A) = 0x10000 | 0x700 | 0x2000 | 0x4000;
    label("PAGE 0: WINDOWS",
          "Blue outside the windows.\n"
          "Green square x,y 32..95 (WIN0,\n"
          "BG1 only). Red rectangle from\n"
          "x=64 to the right edge, y\n"
          "64..159 (WIN1, BG2 only;\n"
          "X2=0 means the right edge).\n"
          "Where they overlap (64..95)\n"
          "WIN0 wins: green.");
}

static void page_alpha(void)
{
    reset();
    solid_bg(A, 0, 31, 1, 1);
    // BG1: red 16x16 checker cells over transparent ones.
    volatile u16 *m1 = BG_VRAM(A) + 30 * 0x400;
    for (int r = 0; r < 32; r++)
        for (int c = 0; c < 32; c++)
            m1[r * 32 + c] = (((r / 2) + (c / 2)) & 1) ? 0 : 3;
    BGCNT(A, 1) = 0 | 30 << 8;
    BLDCNT(A) = 0x02 | 1 << 6 | 0x100; // BG1 1st, alpha, BG0 2nd
    BLDALPHA(A) = 8 | 8 << 8;
    obj_square(0, 40, 120, 1);  // semi-transparent yellow
    obj_square(1, 136, 120, 0); // normal yellow
    DISPCNT(A) = 0x10000 | 0x1000 | 0x300 | 0x10;
    label("PAGE 1: ALPHA BLENDING",
          "16x16 checker: purple (red BG1\n"
          "blended 8/16+8/16 with blue\n"
          "BG0 = 15,0,15) and blue cells\n"
          "(top-left purple).\n"
          "Left square (40,120), semi-\n"
          "transparent yellow: grey\n"
          "(15,15,15) over blue cells,\n"
          "plain yellow over purple ones\n"
          "(BG1 is not a 2nd target).\n"
          "Right square: plain yellow.");
}

static void page_brightness(int darken)
{
    reset();
    solid_bg(A, 0, 31, 4, 0);
    BLDCNT(A) = 0x01 | (darken ? 3 : 2) << 6;
    BLDY(A) = 8;
    WIN0H(A) = 128 << 8 | 0;
    WIN0V(A) = 0 << 8 | 192;
    WININ(A) = 0x01;         // right half: BG0, effects off
    WINOUT(A) = 0x01 | 0x20; // left half: BG0, effects on
    DISPCNT(A) = 0x10000 | 0x100 | 0x2000;
    if (darken)
        label("PAGE 3: BRIGHTNESS DECREASE",
              "Left half 8,8,8 (grey 16\n"
              "darkened by 8/16); right half\n"
              "16,16,16 (WIN0 turns effects\n"
              "off there).");
    else
        label("PAGE 2: BRIGHTNESS INCREASE",
              "Left half 23,23,23 (grey 16\n"
              "brightened by 8/16); right\n"
              "half 16,16,16 (WIN0 turns\n"
              "effects off there).");
}

static void page_mosaic(void)
{
    reset();
    volatile u16 *chr = BG_VRAM(A);
    tile4_glyph(chr, 6, 5, 1); // white F on blue
    volatile u16 *m0 = BG_VRAM(A) + 31 * 0x400, *m1 = BG_VRAM(A) + 30 * 0x400;
    for (int r = 0; r < 32; r++)
        for (int c = 0; c < 32; c++)
        {
            m0[r * 32 + c] = c < 16 ? 6 : 0;
            m1[r * 32 + c] = c >= 16 ? 6 : 0;
        }
    BGCNT(A, 0) = 0 | 31 << 8 | 0x40; // mosaic
    BGCNT(A, 1) = 0 | 30 << 8;
    MOSAIC(A) = 3 | 3 << 4;
    DISPCNT(A) = 0x10000 | 0x300;
    label("PAGE 4: BG MOSAIC",
          "Left half: white Fs on blue\n"
          "with 4x4 mosaic (blocky).\n"
          "Right half: the same Fs\n"
          "without mosaic.");
}

static void page_master(int down)
{
    reset();
    // Four 64-px bars: black, red, grey 16, white (palette 0, 3, 4, 5).
    volatile u16 *m0 = BG_VRAM(A) + 31 * 0x400;
    static const int bar[4] = {0, 3, 4, 5};
    for (int r = 0; r < 32; r++)
        for (int c = 0; c < 32; c++)
            m0[r * 32 + c] = bar[c / 8];
    BGCNT(A, 0) = 0 | 31 << 8;
    tile4_solid(BG_VRAM(A), 0, 0);
    MASTER_BRIGHT(A) = 8 | (down ? 2 : 1) << 14;
    DISPCNT(A) = 0x10000 | 0x100;
    if (down)
        label("PAGE 6: MASTER BRIGHTNESS DOWN 8",
              "Bars (6-bit LCD values):\n"
              "black 0,0,0; red 32,0,0;\n"
              "grey 17,17,17; white 32,32,32.");
    else
        label("PAGE 5: MASTER BRIGHTNESS UP 8",
              "Bars (6-bit LCD values):\n"
              "black 31,31,31; red 63,31,31;\n"
              "grey 48,48,48; white 63,63,63.");
}

#define COS30 222
#define SIN30 128

static void page_engine_b(void)
{
    // Engine B takes over the bottom screen (the label console is gone).
    DISPCNT(B) = 0;
    VRAMCNT(BANK_C) = 0x84; // Engine B BG
    VRAMCNT(BANK_D) = 0x84; // Engine B OBJ
    vram_fill(BG_VRAM(1), 0x10000, 0);
    vram_fill(OBJ_VRAM(1), 0x4000, 0);
    for (int i = 0; i < 128; i++)
        OAMP(1)[i * 4] = 0x0200;
    volatile u16 *p = BG_PAL(1);
    p[0] = col15(0, 0, 0);
    p[1] = col15(0, 0, 31);
    p[201] = col15(31, 0, 31);
    p[202] = col15(4, 4, 4);
    p[203] = col15(0, 20, 0);
    OBJ_PAL(1)[1] = col15(31, 0, 0);
    OBJ_PAL(1)[2] = col15(31, 31, 31);
    // BG0: text 4bpp blue band over map rows 0-7, char base 0, screen 31.
    tile4_solid(BG_VRAM(1), 1, 1);
    volatile u16 *m0 = BG_VRAM(1) + 31 * 0x400;
    for (int i = 0; i < 32 * 32; i++)
        m0[i] = i < 8 * 32 ? 1 : 0;
    BGCNT(B, 0) = 0 | 31 << 8;
    // BG3: affine 256x256, char base 1 (16K), 8-bit map at screen 20, checker of F / green.
    volatile u16 *chr = BG_VRAM(1) + 0x2000;
    tile8_glyph(chr, 1, 201, 202);
    tile8_solid(chr, 2, 203);
    volatile u16 *m3 = BG_VRAM(1) + 20 * 0x400;
    for (int r = 0; r < 32; r++)
        for (int c = 0; c < 32; c += 2)
            m3[(r * 32 + c) / 2] = (((r + c) & 1) ? 2 : 1) | (((r + c + 1) & 1) ? 2 : 1) << 8;
    BGCNT(B, 3) = 1 | 1 << 2 | 20 << 8 | 0x2000 | 1 << 14;
    BGPA(B, 3) = COS30;
    BGPB(B, 3) = -SIN30;
    BGPC(B, 3) = SIN30;
    BGPD(B, 3) = COS30;
    BGX(B, 3) = 0;
    BGY(B, 3) = 0;
    // OBJ: 32x32 red F on white, 4bpp 1D.
    volatile u16 *ov = OBJ_VRAM(1);
    for (int ty = 0; ty < 4; ty++)
        for (int tx = 0; tx < 4; tx++)
            for (int y = 0; y < 8; y++)
            {
                u32 row = 0;
                for (int x = 0; x < 8; x++)
                {
                    int gx = (tx * 8 + x) / 4, gy = (ty * 8 + y) / 4;
                    row |= (u32)((glyph_f[gy] & (0x80 >> gx)) ? 1 : 2) << (4 * x);
                }
                int t = ty * 4 + tx;
                ov[t * 16 + y * 2] = row & 0xFFFF;
                ov[t * 16 + y * 2 + 1] = row >> 16;
            }
    volatile u16 *o = OAMP(1);
    o[0] = 120;
    o[1] = 180 | 2 << 14;
    o[2] = 0;
    BLDCNT(B) = 0x01 | 1 << 6 | 0x800;
    BLDALPHA(B) = 8 | 8 << 8;
    MASTER_BRIGHT(B) = 4 | 2 << 14;
    DISPCNT(B) = 0x10000 | 1 | 0x900 | 0x1000 | 0x10;
}

int main(void)
{
    label_init();
    POWCNT1 = 0x820F;
    page_windows();
    wait_frames(PAGE_FRAMES);
    page_alpha();
    wait_frames(PAGE_FRAMES);
    page_brightness(0);
    wait_frames(PAGE_FRAMES);
    page_brightness(1);
    wait_frames(PAGE_FRAMES);
    page_mosaic();
    wait_frames(PAGE_FRAMES);
    page_master(0);
    wait_frames(PAGE_FRAMES);
    page_master(1);
    wait_frames(PAGE_FRAMES);
    page_engine_b();
    while (1)
        swiWaitForVBlank();
}
