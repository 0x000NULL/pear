// SPDX-License-Identifier: MIT
// Pear test ROM "swi": calls the ARM9 BIOS functions through `swi` and checks each result
// against values derived from GBATEK's descriptions ("BIOS Functions"). Results go to the top
// screen and to a result block in main RAM, which pear-test finds by its magic (written last):
//   "PEARSWI1", u32 done, u32 passed, u32 failed, u32 failed_ids[32]
#include <nds.h>
#include <stdio.h>
#include <string.h>

typedef struct { u32 r[4]; } Args;

// Run `swi n` with r0-r3 from/to `a`. Thumb code, so the comment field is 8 bits.
#define SWI(name, n)                                                                       \
    static void name(Args *a)                                                              \
    {                                                                                      \
        register u32 r0 asm("r0") = a->r[0];                                               \
        register u32 r1 asm("r1") = a->r[1];                                               \
        register u32 r2 asm("r2") = a->r[2];                                               \
        register u32 r3 asm("r3") = a->r[3];                                               \
        asm volatile("swi " #n                                                             \
                     : "+r"(r0), "+r"(r1), "+r"(r2), "+r"(r3)                              \
                     :                                                                     \
                     : "r12", "lr", "memory", "cc");                                       \
        a->r[0] = r0;                                                                      \
        a->r[1] = r1;                                                                      \
        a->r[2] = r2;                                                                      \
        a->r[3] = r3;                                                                      \
    }

SWI(swi_wait_by_loop, 0x03)
SWI(swi_div, 0x09)
SWI(swi_cpu_set, 0x0B)
SWI(swi_cpu_fast_set, 0x0C)
SWI(swi_sqrt, 0x0D)
SWI(swi_crc16, 0x0E)
SWI(swi_is_debugger, 0x0F)
SWI(swi_bit_unpack, 0x10)
SWI(swi_lz77_wram, 0x11)
SWI(swi_lz77_callback, 0x12)
SWI(swi_huff_callback, 0x13)
SWI(swi_rl_wram, 0x14)
SWI(swi_rl_callback, 0x15)
SWI(swi_diff8, 0x16)
SWI(swi_diff16, 0x18)

static struct
{
    char magic[8];
    u32 done, passed, failed;
    u32 failed_ids[32];
} result;

static int test_id;

static void check(const char *name, int ok)
{
    test_id++;
    if (ok)
    {
        result.passed++;
    }
    else
    {
        if (result.failed < 32)
            result.failed_ids[result.failed] = test_id;
        result.failed++;
        printf(" FAIL %2d %s\n", test_id, name);
    }
}

static Args args(u32 r0, u32 r1, u32 r2, u32 r3)
{
    Args a = {{r0, r1, r2, r3}};
    return a;
}

// GBATEK "GetCRC16" pseudo code. `crc` must be wider than 16 bits: val[j] shl (7-j) is shifted
// back down by the rest of the byte's steps.
static u16 crc16_ref(u32 crc, const u8 *p, u32 len)
{
    static const u16 val[8] = {0xC0C1, 0xC181, 0xC301, 0xC601, 0xCC01, 0xD801, 0xF001, 0xA001};
    for (u32 i = 0; i < len; i++)
    {
        crc ^= p[i];
        for (int j = 0; j < 8; j++)
        {
            int carry = crc & 1;
            crc >>= 1;
            if (carry)
                crc ^= val[j] << (7 - j);
        }
    }
    return crc;
}

// Decompression callbacks (GBATEK "NDS/DSi Decompression Callbacks"): r0 = current source.
static int open_calls, get_calls, close_calls;

static u32 cb_open(const u32 *src, void *dst, u32 param)
{
    (void)dst;
    (void)param;
    open_calls++;
    return *src;
}

static int cb_close(const u8 *src)
{
    (void)src;
    close_calls++;
    return 0;
}

static u32 cb_get8(const u8 *src)
{
    get_calls++;
    return *src;
}

static u32 cb_get16(const u16 *src)
{
    return *src;
}

static u32 cb_get32(const u32 *src)
{
    get_calls++;
    return *src;
}

static const void *callbacks[5] = {cb_open, cb_close, cb_get8, cb_get16, cb_get32};

// "abcabcabca": flags 00010000b, three literals, then copy 7 from 3 back (disp field 2).
static const u8 lz77_data[] ALIGN(4) = {0x10, 10, 0, 0, 0x10, 0x61, 0x62, 0x63, 0x40, 0x02, 0, 0};
// "xyzzzzz": 2 literal bytes, then 0x7A x5.
static const u8 rl_data[] ALIGN(4) = {0x30, 7, 0, 0, 0x01, 0x78, 0x79, 0x82, 0x7A, 0, 0, 0};
// "Huff" (GBATEK's example): root.0 = "f", root.1 -> {"H", "u"}; bits 10 11 0 0.
static const u8 huff_data[] ALIGN(4) = {0x28, 4, 0, 0, 3, 0x80, 0x66, 0xC0, 0x48, 0x75, 0, 0,
                                        0x00, 0x00, 0x00, 0xB0};
// Diff8: 10 +1 +1 +1 +1; Diff16: 1000 +5 +5 -1.
static const u8 diff8_data[] ALIGN(4) = {0x81, 5, 0, 0, 10, 1, 1, 1, 1, 0, 0, 0};
static const u16 diff16_data[] ALIGN(4) = {0x0882, 0x0000, 1000, 5, 5, 0xFFFF};
static const char crc_text[] ALIGN(4) = "123456789\n";

static u8 out[64] ALIGN(4);
static u32 words[32] ALIGN(4);
static u32 words2[32] ALIGN(4);
static u8 huff_temp[0x200] ALIGN(4);
static u32 unpack_info[2] ALIGN(4);

static void run_tests(void)
{
    Args a;

    // Div: GBATEK's example -1234, 10 -> -123, -4, +123.
    a = args((u32)-1234, 10, 0, 0);
    swi_div(&a);
    check("Div -1234/10", (s32)a.r[0] == -123 && (s32)a.r[1] == -4 && a.r[3] == 123);
    a = args(7, (u32)-2, 0, 0);
    swi_div(&a);
    check("Div 7/-2", (s32)a.r[0] == -3 && (s32)a.r[1] == 1 && a.r[3] == 3);

    // Sqrt: integer result; Sqrt(2 shl 30) = 1.41421 shl 15.
    a = args(2u << 30, 0, 0, 0);
    swi_sqrt(&a);
    check("Sqrt 2<<30", a.r[0] == 46340);
    a = args(0xFFFFFFFF, 0, 0, 0);
    swi_sqrt(&a);
    check("Sqrt FFFFFFFF", a.r[0] == 0xFFFF);

    // GetCRC16: r0 = CRC, r3 = the last halfword processed.
    a = args(0xFFFF, (u32)crc_text, 10, 0);
    swi_crc16(&a);
    check("GetCRC16", a.r[0] == crc16_ref(0xFFFF, (const u8 *)crc_text, 10) && a.r[3] == 0x0A39);

    // CpuSet: 16-bit copy, 32-bit fill.
    for (int i = 0; i < 32; i++)
        words[i] = 0x01010101 * (i + 1);
    memset(words2, 0, sizeof(words2));
    a = args((u32)words, (u32)words2, 5, 0);
    swi_cpu_set(&a);
    check("CpuSet copy16", memcmp(words, words2, 10) == 0 && ((u16 *)words2)[5] == 0);
    memset(words2, 0, sizeof(words2));
    a = args((u32)&words[3], (u32)words2, (1 << 26) | (1 << 24) | 7, 0);
    swi_cpu_set(&a);
    check("CpuSet fill32", words2[0] == words[3] && words2[6] == words[3] && words2[7] == 0);

    // CpuFastSet: any word count on the NDS.
    memset(words2, 0, sizeof(words2));
    a = args((u32)words, (u32)words2, 13, 0);
    swi_cpu_fast_set(&a);
    check("CpuFastSet copy 13", memcmp(words, words2, 13 * 4) == 0 && words2[13] == 0);
    memset(words2, 0, sizeof(words2));
    a = args((u32)&words[9], (u32)words2, (1 << 24) | 20, 0);
    swi_cpu_fast_set(&a);
    check("CpuFastSet fill 20", words2[0] == words[9] && words2[19] == words[9] && words2[20] == 0);

    // BitUnPack 1 bit -> 4 bits, offset 1, without and with the zero data flag.
    static const u8 bits[4] ALIGN(4) = {0xB1}; // units LSB first: 1 0 0 0 1 1 0 1
    unpack_info[0] = 1 | (1 << 16) | (4 << 24);
    unpack_info[1] = 1;
    words2[0] = 0;
    a = args((u32)bits, (u32)words2, (u32)unpack_info, 0);
    swi_bit_unpack(&a);
    check("BitUnPack", words2[0] == 0x20220002);
    unpack_info[1] = 0x80000001;
    a = args((u32)bits, (u32)words2, (u32)unpack_info, 0);
    swi_bit_unpack(&a);
    check("BitUnPack zero flag", words2[0] == 0x21221112);

    // ReadNormalWrite8bit decompressors.
    memset(out, 0, sizeof(out));
    a = args((u32)lz77_data, (u32)out, 0, 0);
    swi_lz77_wram(&a);
    check("LZ77 Wram", memcmp(out, "abcabcabca", 11) == 0);
    memset(out, 0, sizeof(out));
    a = args((u32)rl_data, (u32)out, 0, 0);
    swi_rl_wram(&a);
    check("RL Wram", memcmp(out, "xyzzzzz", 8) == 0);

    // ReadByCallback decompressors: r0 returns the decompressed length.
    memset(out, 0, sizeof(out));
    open_calls = get_calls = close_calls = 0;
    a = args((u32)lz77_data, (u32)out, 0x1234, (u32)callbacks);
    swi_lz77_callback(&a);
    check("LZ77 callback", memcmp(out, "abcabcabca", 11) == 0 && a.r[0] == 10 &&
                               open_calls == 1 && get_calls == 6 && close_calls == 1);
    memset(out, 0, sizeof(out));
    a = args((u32)rl_data, (u32)out, 0, (u32)callbacks);
    swi_rl_callback(&a);
    check("RL callback", memcmp(out, "xyzzzzz", 8) == 0 && a.r[0] == 7);
    memset(out, 0, sizeof(out));
    a = args((u32)huff_data, (u32)out, (u32)huff_temp, (u32)callbacks);
    swi_huff_callback(&a);
    check("Huff callback", memcmp(out, "Huff", 5) == 0 && a.r[0] == 4);

    // Diff unfilters.
    memset(out, 0, sizeof(out));
    a = args((u32)diff8_data, (u32)out, 0, 0);
    swi_diff8(&a);
    check("Diff8bitUnFilter", memcmp(out, "\x0a\x0b\x0c\x0d\x0e", 6) == 0);
    memset(out, 0, sizeof(out));
    a = args((u32)diff16_data, (u32)out, 0, 0);
    swi_diff16(&a);
    u16 *o16 = (u16 *)out;
    check("Diff16bitUnFilter",
          o16[0] == 1000 && o16[1] == 1005 && o16[2] == 1010 && o16[3] == 1009 && o16[4] == 0);

    // IsDebugger: a retail console (4 MB).
    a = args(0, 0, 0, 0);
    swi_is_debugger(&a);
    check("IsDebugger", a.r[0] == 0);

    // WaitByLoop returns.
    a = args(100, 0, 0, 0);
    swi_wait_by_loop(&a);
    check("WaitByLoop", 1);

    // VBlankIntrWait (through libnds) returns inside VBlank.
    swiWaitForVBlank();
    u16 vc = REG_VCOUNT;
    check("VBlankIntrWait", vc >= 192 && vc < 263);
}

int main(void)
{
    PrintConsole top;

    consoleDemoInit(); // bottom screen, unused
    videoSetMode(MODE_0_2D);
    vramSetBankA(VRAM_A_MAIN_BG);
    consoleInit(&top, 0, BgType_Text4bpp, BgSize_T_256x256, 31, 0, true, true);
    consoleSelect(&top);

    printf("\n Pear SWI test (ARM9)\n\n");
    run_tests();
    printf("\n %lu passed, %lu failed\n", (unsigned long)result.passed, (unsigned long)result.failed);
    printf(result.failed ? "\n FAIL\n" : "\n PASS\n");

    // The magic is derived at runtime so the literal pool holds no copy for a scan to find.
    static const volatile char shifted[] = "QFBSTXJ2";
    result.done = 1;
    for (int i = 0; i < 8; i++)
        result.magic[i] = shifted[i] - 1;

    while (1)
        swiWaitForVBlank();
}
