// SPDX-License-Identifier: MIT
// Pear test ROM "capture": Engine A's display capture (GBATEK "DS Video Capture and Main Memory
// Display Mode"), self-checking. The scene is eight vertical 32-px bars of known colours (BG0)
// over a backdrop; the CPU reads the captured VRAM back and compares it with the expected
// 15-bit values (alpha bit 15 set for the opaque graphics picture). Checks:
//   1 source A (graphics), 256x192, into VRAM B at offset 0
//   2 source A, 128x128, into VRAM B at write offset 1 (8000h): 128-pixel rows
//   3 source B (VRAM D via DISPCNT.18-19 block, read offset 0) into VRAM B
//   4 A+B blended with EVA 8, EVB 8: (8*A + 8*B) / 16 per channel
//   5 the enable/busy bit (DISPCAPCNT.31) is clear after the capture frame
// (VRAM C stays Engine B's BG for the label console.) Then the top screen shows VRAM B in VRAM display mode (the capture of check 1) and the bottom
// screen the results. Result block "PEARCAP1" (written last): u32 done, passed, failed,
// failed_ids[8].
#include "pear2d.h"

#define A 0

static struct
{
    char magic[8];
    u32 done, passed, failed;
    u32 failed_ids[8];
} result;

static int test_id;

static void check(const char *name, int ok)
{
    test_id++;
    if (ok)
        result.passed++;
    else
    {
        if (result.failed < 8)
            result.failed_ids[result.failed] = test_id;
        result.failed++;
        printf(" FAIL %d %s\n", test_id, name);
    }
}

static const u16 bars[8] = {
    0, // index 0: backdrop shows through
    0x001F, 0x03E0, 0x7C00, 0x7FFF, 0x4210, 0x7C1F, 0x03FF,
};
#define BACKDROP 0x2108 // 8,8,8

static u16 scene(int x)
{
    int b = x / 32;
    return b == 0 ? BACKDROP : bars[b];
}

static void capture(u32 cnt)
{
    swiWaitForVBlank(); // in VBlank: the capture starts at the next line 0
    DISPCAP = cnt | 1u << 31;
    swiWaitForVBlank(); // the frame is captured
    swiWaitForVBlank();
}

int main(void)
{
    label_init();
    POWCNT1 = 0x820F;
    printf("\n Pear capture test\n\n");

    VRAMCNT(BANK_A) = 0x81; // Engine A BG
    VRAMCNT(BANK_B) = 0x80; // LCDC: capture destination
    VRAMCNT(BANK_D) = 0x80; // LCDC: source B pattern
    volatile u16 *chr = BG_VRAM(A), *map = BG_VRAM(A) + 31 * 0x400;
    vram_fill(chr, 0x8000, 0);
    for (int b = 1; b < 8; b++)
    {
        tile4_solid(chr, b, b);
        BG_PAL(A)[b] = bars[b];
    }
    BG_PAL(A)[0] = BACKDROP;
    for (int r = 0; r < 32; r++)
        for (int c = 0; c < 32; c++)
            map[r * 32 + c] = c / 4; // 32-px bars: tile = bar index
    BGCNT(A, 0) = 0 | 31 << 8;
    DISPCNT(A) = 0x10000 | 0x100;

    volatile u16 *vb = LCDC_BANK(BANK_B), *vd = LCDC_BANK(BANK_D);
    vram_fill(vb, 0x10000, 0);

    // 1 source A, 256x192 -> B offset 0
    capture(1 << 16 | 0 << 18 | 3 << 20 | 0 << 29);
    int ok = 1;
    for (int y = 0; y < 192 && ok; y += 7)
        for (int x = 0; x < 256; x++)
            if (vb[y * 256 + x] != (scene(x) | 0x8000))
                ok = 0;
    check("source A 256x192", ok);

    // 2 source A, 128x128 -> B write offset 1 (8000h)
    vram_fill(vb, 0x10000, 0);
    capture(1 << 16 | 1 << 18 | 0 << 20 | 0 << 29);
    ok = vb[0] == 0; // nothing written below the offset
    for (int y = 0; y < 128 && ok; y += 5)
        for (int x = 0; x < 128; x++)
            if (vb[0x4000 + y * 128 + x] != (scene(x) | 0x8000))
                ok = 0;
    check("source A 128x128 @8000h", ok);

    // 3 source B: VRAM D (read through DISPCNT.18-19 = 3) -> B
    for (int i = 0; i < 256 * 192; i++)
        vd[i] = (u16)(i * 37) | 0x8000;
    vram_fill(vb, 0x10000, 0);
    DISPCNT(A) = 0x10000 | 0x100 | 3 << 18;
    capture(1 << 16 | 3 << 20 | 1 << 29);
    ok = 1;
    for (int i = 0; i < 256 * 192 && ok; i += 13)
        if (vb[i] != vd[i])
            ok = 0;
    check("source B (VRAM C)", ok);

    // 4 A+B blended, EVA 8, EVB 8 -> B
    vram_fill(vb, 0x10000, 0);
    capture(8 | 8 << 8 | 1 << 16 | 3 << 20 | 2 << 29);
    ok = 1;
    for (int y = 0; y < 192 && ok; y += 11)
        for (int x = 0; x < 256; x++)
        {
            u16 a = scene(x), b = vd[y * 256 + x] & 0x7FFF;
            u16 e = 0x8000;
            for (int s = 0; s < 15; s += 5)
                e |= ((((a >> s) & 31) * 8 + ((b >> s) & 31) * 8) / 16) << s;
            if (vb[y * 256 + x] != e)
            {
                ok = 0;
                break;
            }
        }
    check("A+B blend 8/8", ok);

    // 5 busy bit cleared
    check("DISPCAPCNT.31 clears", (DISPCAP & 0x80000000) == 0);

    // Show the first capture: capture again into B and display B (VRAM display mode).
    DISPCNT(A) = 0x10000 | 0x100;
    capture(1 << 16 | 3 << 20);
    DISPCNT(A) = 0x20000 | 1 << 18; // VRAM display, block B

    printf("\n %lu passed, %lu failed\n", (unsigned long)result.passed, (unsigned long)result.failed);
    printf(result.failed ? "\n FAIL\n" : "\n PASS\n");
    printf("\n Top: VRAM B (captured bars,\n backdrop 8,8,8 left), shown\n in VRAM display mode.\n");

    static const volatile char shifted[] = "QFBSDBQ2";
    result.done = 1;
    for (int i = 0; i < 8; i++)
        result.magic[i] = shifted[i] - 1;
    while (1)
        swiWaitForVBlank();
}
