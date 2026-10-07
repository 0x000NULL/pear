// SPDX-License-Identifier: MIT
// Pear test ROM "bg2d": Engine A's BG modes on the top screen, one page per PAGE_FRAMES frames;
// the bottom screen says what the page shows and what a correct picture looks like.
//   0 text BGs: 4bpp/8bpp, flips, palettes, priorities, scrolling, 512x512 maps
//   1 affine BGs: rotation with wrap, magnification without wrap
//   2 extended BGs: 16-bit map rot/scal with extended palettes, 256-colour bitmap, BG0 slot 2
//   3 direct colour bitmap with alpha holes
//   4 large-screen bitmap (mode 6, 512x1024 over VRAM A-D)
#include "pear2d.h"

#define A 0

static void reset_engine_a(void)
{
    DISPCNT(A) = 0;
    for (int n = 0; n < 4; n++)
    {
        BGCNT(A, n) = 0;
        BGHOFS(A, n) = 0;
        BGVOFS(A, n) = 0;
    }
    for (int n = 2; n < 4; n++)
    {
        BGPA(A, n) = 256;
        BGPB(A, n) = 0;
        BGPC(A, n) = 0;
        BGPD(A, n) = 256;
        BGX(A, n) = 0;
        BGY(A, n) = 0;
    }
    BLDCNT(A) = 0;
    MOSAIC(A) = 0;
    // VRAM A and B as Engine A BG (A at 0, B at 20000h), the rest to LCDC.
    VRAMCNT(BANK_A) = 0x81;
    VRAMCNT(BANK_B) = 0x89;
    VRAMCNT(BANK_D) = 0x80;
    VRAMCNT(BANK_E) = 0x80;
    vram_fill(BG_VRAM(A), 0x20000, 0); // both banks
}

// Palettes 1-4: colour 1 = red, green, yellow, cyan; colour 2 = dark grey. Palette 5: greys.
// Palette 6: the four BG3 quadrant colours. Indices 200-203 for 8bpp tiles.
static void standard_palette(void)
{
    volatile u16 *p = BG_PAL(A);
    p[0] = col15(2, 2, 8); // backdrop
    const u16 fg[4] = {col15(31, 0, 0), col15(0, 31, 0), col15(31, 31, 0), col15(0, 31, 31)};
    for (int i = 0; i < 4; i++)
    {
        p[(i + 1) * 16 + 1] = fg[i];
        p[(i + 1) * 16 + 2] = col15(8, 8, 8);
    }
    p[5 * 16 + 1] = col15(14, 14, 14);
    p[5 * 16 + 2] = col15(22, 22, 22);
    p[6 * 16 + 1] = col15(31, 16, 0);
    p[6 * 16 + 2] = col15(16, 0, 31);
    p[6 * 16 + 3] = col15(0, 16, 31);
    p[6 * 16 + 4] = col15(31, 31, 31);
    p[200] = col15(31, 31, 31);
    p[201] = col15(31, 0, 31);
    p[202] = col15(4, 4, 4);
    p[203] = col15(0, 20, 0);
}

static volatile u16 *map_at(int screen_block)
{
    return BG_VRAM(A) + screen_block * 0x400; // 2K = 400h halfwords
}

static void page_text(void)
{
    reset_engine_a();
    standard_palette();
    volatile u16 *chr0 = BG_VRAM(A);           // char base 0
    volatile u16 *chr1 = BG_VRAM(A) + 0x2000; // char base 1 (16K)
    tile4_glyph(chr0, 1, 1, 2);
    tile4_solid(chr0, 3, 1);
    tile4_solid(chr0, 4, 2);
    for (int q = 0; q < 4; q++)
        tile4_solid(chr0, 5 + q, q + 1);
    tile8_solid(chr1, 1, 200);
    tile8_solid(chr1, 2, 201);

    // BG0 (prio 1): 4 rows x 8 Fs, a tile apart; column % 4 = flips (none, H, V, HV), row =
    // palette 1-4.
    volatile u16 *m0 = map_at(31);
    for (int r = 0; r < 4; r++)
        for (int c = 0; c < 8; c++)
            m0[(2 + r * 2) * 32 + 2 + c * 2] = 1 | (c % 4) << 10 | (r + 1) << 12;
    // BG1 (prio 0, 8bpp): a white/magenta checker band over rows 8-9 (covers the 4th F row).
    volatile u16 *m1 = map_at(30);
    for (int r = 8; r < 10; r++)
        for (int c = 0; c < 32; c++)
            m1[r * 32 + c] = 1 + ((r + c) & 1);
    // BG2 (prio 2): grey stripes on map columns 0-15, scrolled 4 px left and 4 px up.
    volatile u16 *m2 = map_at(29);
    for (int r = 0; r < 32; r++)
        for (int c = 0; c < 16; c++)
            m2[r * 32 + c] = (3 + (c & 1)) | 5 << 12;
    // BG3 (prio 3): 512x512, one colour per 256x256 quadrant, scrolled so they meet at
    // screen (128, 96).
    for (int q = 0; q < 4; q++)
    {
        volatile u16 *m3 = map_at(24 + q);
        for (int i = 0; i < 32 * 32; i++)
            m3[i] = (5 + q) | 6 << 12;
    }
    BGCNT(A, 0) = 1 | 0 << 2 | 31 << 8;
    BGCNT(A, 1) = 0 | 1 << 2 | 0x80 | 30 << 8;
    BGCNT(A, 2) = 2 | 0 << 2 | 29 << 8;
    BGCNT(A, 3) = 3 | 0 << 2 | 24 << 8 | 3 << 14;
    BGHOFS(A, 2) = 4;
    BGVOFS(A, 2) = 4;
    BGHOFS(A, 3) = 128;
    BGVOFS(A, 3) = 160;
    DISPCNT(A) = 0x10000 | 0 | 0xF00;
    label("PAGE 0: TEXT BGS",
          "Rows of Fs, one colour per row:\n"
          "red, green, yellow, cyan; each\n"
          "row cycles normal, H-flip,\n"
          "V-flip, HV-flip. A white/mag-\n"
          "enta checker band covers the\n"
          "cyan row. Grey stripes behind\n"
          "the left half (shifted 4 px).\n"
          "Behind everything, 4 quadrants\n"
          "meet at (128,96): orange TL,\n"
          "purple TR, blue BL, white BR.");
}

// 8.8 fixed point cos/sin of 30 degrees.
#define COS30 222
#define SIN30 128

static void page_affine(void)
{
    reset_engine_a();
    standard_palette();
    volatile u16 *chr = BG_VRAM(A) + 0x4000; // char base 2 (32K)
    tile8_glyph(chr, 1, 201, 202);
    tile8_solid(chr, 2, 203);
    // BG2: 256x256 affine, 8-bit map at screen base 24: checker of F / green tiles.
    volatile u8 *m2 = (volatile u8 *)map_at(24);
    for (int r = 0; r < 32; r++)
        for (int c = 0; c < 32; c += 2)
        {
            u16 a = ((r + c) & 1) ? 2 : 1;
            u16 b = ((r + c + 1) & 1) ? 2 : 1;
            ((volatile u16 *)m2)[(r * 32 + c) / 2] = a | b << 8;
        }
    // BG3: 128x128 affine at screen base 26, all Fs, magnified 2x, no wrap, at y 32.
    volatile u16 *m3 = map_at(26);
    for (int i = 0; i < 16 * 16 / 2; i++)
        m3[i] = 1 | 1 << 8;
    BGCNT(A, 2) = 1 | 2 << 2 | 24 << 8 | 0x2000 | 1 << 14;
    BGCNT(A, 3) = 0 | 2 << 2 | 26 << 8 | 0 << 14;
    BGPA(A, 2) = COS30;
    BGPB(A, 2) = -SIN30;
    BGPC(A, 2) = SIN30;
    BGPD(A, 2) = COS30;
    BGPA(A, 3) = 128;
    BGPD(A, 3) = 128;
    BGY(A, 3) = -16 << 8;
    BGX(A, 3) = -32 << 8;
    DISPCNT(A) = 0x10000 | 2 | 0xC00;
    label("PAGE 1: AFFINE BGS",
          "Behind: a checker of magenta\n"
          "Fs and green squares rotated\n"
          "30 degrees, repeating to fill\n"
          "the screen (wrap on).\n"
          "In front: a 2x-magnified\n"
          "16x16-tile block of Fs (each F\n"
          "16 px), left edge x=64, top\n"
          "y=32, 256 px wide and tall,\n"
          "clipped by the screen; no\n"
          "repeat (wrap off).");
}

static void page_extended(void)
{
    reset_engine_a();
    standard_palette();
    volatile u16 *chr = BG_VRAM(A) + 0x4000; // char base 2
    tile8_glyph(chr, 1, 201, 202);
    // Extended palette slot 2, palettes 0-3: colour 201 = red, green, blue, white. VRAM E is
    // written through LCDC (880000h), then handed to the BG extended palettes.
    VRAMCNT(BANK_E) = 0x80;
    volatile u16 *e = (volatile u16 *)0x06880000;
    vram_fill(e, 0x4000, 0);
    const u16 col[4] = {col15(31, 0, 0), col15(0, 31, 0), col15(0, 0, 31), col15(31, 31, 31)};
    for (int p = 0; p < 4; p++)
    {
        e[2 * 0x1000 + p * 256 + 201] = col[p];
        e[2 * 0x1000 + p * 256 + 202] = col15(6, 6, 6);
    }
    VRAMCNT(BANK_E) = 0x84;

    // BG2: extended rot/scal with 16-bit entries, 256x256, map at screen base 20: rows of Fs
    // with flips (column % 4) and palettes (row % 4) from slot 2.
    volatile u16 *m2 = map_at(20);
    for (int r = 0; r < 32; r++)
        for (int c = 0; c < 32; c++)
            m2[r * 32 + c] = (r >= 4 && r < 12 && c < 16 && c % 2 == 0) ? (1 | (c / 2 % 4) << 10 | (r % 4) << 12) : 0;
    // BG3: 256-colour bitmap 128x128 at 10000h (base field 4): 8x8 blocks, index 128 + block.
    volatile u16 *bmp = BG_VRAM(A) + 0x8000;
    for (int y = 0; y < 128; y++)
        for (int x = 0; x < 128; x += 2)
        {
            int i = 128 + (y / 16) * 8 + x / 16;
            bmp[(y * 128 + x) / 2] = i | i << 8;
        }
    for (int i = 0; i < 64; i++)
        BG_PAL(A)[128 + i] = col15((i & 7) * 4, (i >> 3) * 4, 16);
    // BG0: text 8bpp using extended palette slot 2 (BG0CNT.13): Fs in palettes 0-3, top-left.
    volatile u16 *m0 = map_at(22);
    for (int c = 0; c < 4; c++)
        m0[1 * 32 + 1 + c] = 1 | c << 12;
    BGCNT(A, 0) = 0 | 2 << 2 | 0x80 | 22 << 8 | 0x2000;
    BGCNT(A, 2) = 1 | 2 << 2 | 20 << 8 | 1 << 14;
    BGCNT(A, 3) = 2 | 0x80 | 4 << 8 | 0 << 14;
    BGX(A, 3) = -120 << 8;
    BGY(A, 3) = -40 << 8;
    DISPCNT(A) = 0x10000 | 5 | 0xD00 | 1u << 30;
    label("PAGE 2: EXTENDED BGS",
          "Top-left: 4 Fs in red, green,\n"
          "blue, white (BG0, ext palette\n"
          "slot 2 via BG0CNT.13).\n"
          "Left: 8 rows of 8 Fs; row\n"
          "colours cycle red, green,\n"
          "blue, white; columns cycle the\n"
          "4 flips (16-bit map, slot 2).\n"
          "Right: a 128x128 bitmap of\n"
          "16x16 blocks, red rising to\n"
          "the right, green rising down,\n"
          "at x=120..247, y=40..167.");
}

static void page_direct(void)
{
    reset_engine_a();
    standard_palette();
    BG_PAL(A)[0] = col15(31, 0, 31); // magenta backdrop shows through alpha-0 pixels
    volatile u16 *bmp = BG_VRAM(A);
    for (int y = 0; y < 256; y++)
        for (int x = 0; x < 256; x++)
        {
            int hole = ((x / 32) + (y / 32)) & 1;
            bmp[y * 256 + x] = col15(x / 8, y / 8, 12) | (hole ? 0 : 0x8000);
        }
    BGCNT(A, 3) = 0 | 0x80 | 0x04 | 0 << 8 | 1 << 14;
    DISPCNT(A) = 0x10000 | 5 | 0x800;
    label("PAGE 3: DIRECT COLOUR BITMAP",
          "A 32x32 checker: gradient\n"
          "squares (red rising right,\n"
          "green rising down) alternate\n"
          "with magenta backdrop squares\n"
          "(alpha bit 0 = transparent).\n"
          "Top-left square is gradient.");
}

static void page_large(void)
{
    reset_engine_a();
    standard_palette();
    // All 512K of VRAM A-D as Engine A BG.
    VRAMCNT(BANK_C) = 0x91;
    VRAMCNT(BANK_D) = 0x99;
    volatile u16 *bmp = BG_VRAM(A);
    // 512x1024 8bpp: 64x64 blocks; block (bx, by) has index 128 + (bx + by * 8) % 64,
    // with a 1-pixel black (index 1) border.
    BG_PAL(A)[1] = 0;
    for (int i = 0; i < 64; i++)
        BG_PAL(A)[128 + i] = col15((i & 7) * 4 + 3, (i >> 3) * 4 + 3, 31 - (i & 7) * 3);
    for (int y = 0; y < 1024; y++)
        for (int x = 0; x < 512; x += 2)
        {
            int idx = 128 + ((x / 64) + (y / 64) * 8) % 64;
            int lo = (x % 64 == 0 || y % 64 == 0) ? 1 : idx;
            int hi = (y % 64 == 0) ? 1 : idx;
            bmp[(y * 512 + x) / 2] = lo | hi << 8;
        }
    BGCNT(A, 2) = 0 | 0 << 14;
    // Show source (192, 576) at the top-left: blocks bx 3-6, by 9-11 straddle 128K boundaries.
    BGX(A, 2) = 192 << 8;
    BGY(A, 2) = 576 << 8;
    DISPCNT(A) = 0x10000 | 6 | 0x400;
    label("PAGE 4: LARGE BITMAP (MODE 6)",
          "64x64 blocks with black 1-px\n"
          "lines on their top and left\n"
          "edges, from source (192,576):\n"
          "block lines at x=0,64,128,192\n"
          "and y=0,64,128. Colours: red\n"
          "rises to the right (one step\n"
          "per block), green rises down,\n"
          "blue falls to the right.");
}

int main(void)
{
    label_init();
    POWCNT1 = 0x820F; // both engines on, Engine A on the top screen
    void (*pages[])(void) = {page_text, page_affine, page_extended, page_direct, page_large};
    for (unsigned i = 0; i < sizeof(pages) / sizeof(pages[0]); i++)
    {
        pages[i]();
        wait_frames(PAGE_FRAMES);
    }
    while (1)
        swiWaitForVBlank();
}
