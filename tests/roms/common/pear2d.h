// SPDX-License-Identifier: MIT
// Shared helpers for Pear's 2D test ROMs: register addresses straight from GBATEK ("DS I/O
// Maps", "DS Memory Control - VRAM", "DS Video"), test patterns, and the page loop. The bottom
// screen (Engine B) is used through libnds's console only on pages that test Engine A.
#pragma once
#include <nds.h>
#include <stdio.h>
#include <string.h>

#define R16(a) (*(volatile u16 *)(a))
#define R32(a) (*(volatile u32 *)(a))
#define R8(a) (*(volatile u8 *)(a))

// Engine A at 4000000h, Engine B at 4001000h: pass E = 0 or 0x1000.
#define DISPCNT(E) R32(0x04000000 + (E))
#define BGCNT(E, n) R16(0x04000008 + (E) + 2 * (n))
#define BGHOFS(E, n) R16(0x04000010 + (E) + 4 * (n))
#define BGVOFS(E, n) R16(0x04000012 + (E) + 4 * (n))
#define BGPA(E, n) R16(0x04000020 + (E) + 0x10 * ((n) - 2))
#define BGPB(E, n) R16(0x04000022 + (E) + 0x10 * ((n) - 2))
#define BGPC(E, n) R16(0x04000024 + (E) + 0x10 * ((n) - 2))
#define BGPD(E, n) R16(0x04000026 + (E) + 0x10 * ((n) - 2))
#define BGX(E, n) R32(0x04000028 + (E) + 0x10 * ((n) - 2))
#define BGY(E, n) R32(0x0400002C + (E) + 0x10 * ((n) - 2))
#define WIN0H(E) R16(0x04000040 + (E))
#define WIN1H(E) R16(0x04000042 + (E))
#define WIN0V(E) R16(0x04000044 + (E))
#define WIN1V(E) R16(0x04000046 + (E))
#define WININ(E) R16(0x04000048 + (E))
#define WINOUT(E) R16(0x0400004A + (E))
#define MOSAIC(E) R16(0x0400004C + (E))
#define BLDCNT(E) R16(0x04000050 + (E))
#define BLDALPHA(E) R16(0x04000052 + (E))
#define BLDY(E) R16(0x04000054 + (E))
#define MASTER_BRIGHT(E) R16(0x0400006C + (E))
#define DISPCAP R32(0x04000064)
#define POWCNT1 R16(0x04000304)
#define VRAMCNT(bank) R8(0x04000240 + (bank) + ((bank) >= 7 ? 1 : 0)) // A-G, then H, I

#define BG_PAL(E) ((volatile u16 *)(0x05000000 + ((E) ? 0x400 : 0)))
#define OBJ_PAL(E) ((volatile u16 *)(0x05000200 + ((E) ? 0x400 : 0)))
#define OAMP(E) ((volatile u16 *)(0x07000000 + ((E) ? 0x400 : 0)))
#define BG_VRAM(E) ((volatile u16 *)((E) ? 0x06200000 : 0x06000000))
#define OBJ_VRAM(E) ((volatile u16 *)((E) ? 0x06600000 : 0x06400000))
#define LCDC_BANK(bank) ((volatile u16 *)(0x06800000 + (bank) * 0x20000))

enum { BANK_A, BANK_B, BANK_C, BANK_D, BANK_E, BANK_F, BANK_G, BANK_H, BANK_I };

static inline u16 col15(int r, int g, int b)
{
    return (u16)((r & 31) | (g & 31) << 5 | (b & 31) << 10);
}

// An 8x8 "F": asymmetric in both axes, so flips show.
static const u8 glyph_f[8] = {0xFC, 0xC0, 0xC0, 0xF8, 0xC0, 0xC0, 0xC0, 0x00};

// 4bpp tile `t` at `base` (halfword pointer into VRAM): the F in colour `fg` on `bg`.
static inline void tile4_glyph(volatile u16 *base, int t, int fg, int bg)
{
    volatile u16 *p = base + t * 16;
    for (int y = 0; y < 8; y++)
    {
        u32 row = 0;
        for (int x = 0; x < 8; x++)
            row |= (u32)((glyph_f[y] & (0x80 >> x)) ? fg : bg) << (4 * x);
        p[y * 2] = row & 0xFFFF;
        p[y * 2 + 1] = row >> 16;
    }
}

// 4bpp tile filled with colour `c`.
static inline void tile4_solid(volatile u16 *base, int t, int c)
{
    u16 v = c | c << 4 | c << 8 | c << 12;
    for (int i = 0; i < 16; i++)
        base[t * 16 + i] = v;
}

// 8bpp tile `t`: the F in `fg` on `bg`.
static inline void tile8_glyph(volatile u16 *base, int t, int fg, int bg)
{
    volatile u16 *p = base + t * 32;
    for (int y = 0; y < 8; y++)
        for (int x = 0; x < 8; x += 2)
        {
            int a = (glyph_f[y] & (0x80 >> x)) ? fg : bg;
            int b = (glyph_f[y] & (0x80 >> (x + 1))) ? fg : bg;
            p[y * 4 + x / 2] = a | b << 8;
        }
}

static inline void tile8_solid(volatile u16 *base, int t, int c)
{
    for (int i = 0; i < 32; i++)
        base[t * 32 + i] = c | c << 8;
}

static inline void vram_fill(volatile u16 *p, int halfwords, u16 v)
{
    for (int i = 0; i < halfwords; i++)
        p[i] = v;
}

// Bottom-screen label console (libnds, Engine B BG0 in VRAM C).
static inline void label_init(void)
{
    consoleDemoInit();
}

static inline void label(const char *page, const char *expect)
{
    consoleClear();
    printf("%s\n\n%s\n", page, expect);
}

static inline void wait_frames(int n)
{
    while (n--)
        swiWaitForVBlank();
}

// Pages change every PAGE_FRAMES frames from the first VBlank after main() starts.
#define PAGE_FRAMES 40
