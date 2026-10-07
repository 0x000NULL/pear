// SPDX-License-Identifier: MIT
// Pear test ROM "cart": the gamecard command path a game uses after boot, driven through the
// registers directly (GBATEK "DS Cartridge I/O Ports", "DS Cartridge Protocol"). It finds its own
// NitroFS file pattern.bin (byte i = (i*7 + (i>>8)*13) AND FFh, 8K) through the FNT/FAT in the
// header copy at 27FFE00h and checks:
//   1 B8 chip ID equals the boot-recorded ID at 27FF800h
//   2 a 200h-byte B7 read (polling ROMCTRL.23) returns the file
//   3 a read crossing a 4K boundary wraps to the start of that 4K block
//   4 addresses below 8000h read as 8000h + (addr AND 1FFh)
//   5 addresses past the chip capacity mirror
//   6 card DMA (mode "DS cartridge", 1 word per request, repeat) returns the file
//   7 the transfer-complete IRQ flag (IF.19) is raised when AUXSPICNT.14 is set
//   8 AUXSPI answers RDSR (the value is recorded, not checked)
// Result block "PEARCRT1" (written last): u32 done, passed, failed, failed_ids[8], rdsr.
#include "pear2d.h"

#define AUXSPICNT R16(0x040001A0)
#define AUXSPIDATA R16(0x040001A2)
#define ROMCTRL R32(0x040001A4)
#define CARDCMD ((volatile u8 *)0x040001A8)
#define CARDDATA R32(0x04100010)
#define EXMEMCNT R16(0x04000204)
#define IF_REG R32(0x04000214)
#define HEADER ((const volatile u8 *)0x027FFE00)

static struct
{
    char magic[8];
    u32 done, passed, failed;
    u32 failed_ids[8];
    u32 rdsr;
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

static u32 hdr32(int off)
{
    return HEADER[off] | HEADER[off + 1] << 8 | HEADER[off + 2] << 16 | (u32)HEADER[off + 3] << 24;
}

static u8 pattern(u32 i)
{
    return (u8)(i * 7 + (i >> 8) * 13);
}

static u32 romctrl_base;

// Start command `c0` with a big-endian address; block size code `blk` (1 = 200h, 7 = 4 bytes).
static void card_start(u8 c0, u32 addr, u32 blk)
{
    while (ROMCTRL & 0x80000000)
        ;
    CARDCMD[0] = c0;
    CARDCMD[1] = addr >> 24;
    CARDCMD[2] = addr >> 16;
    CARDCMD[3] = addr >> 8;
    CARDCMD[4] = addr;
    CARDCMD[5] = 0;
    CARDCMD[6] = 0;
    CARDCMD[7] = 0;
    ROMCTRL = romctrl_base | 0xA0000000 | blk << 24;
}

static void card_read(u32 addr, u32 *buf, int words, u32 blk)
{
    card_start(0xB7, addr, blk);
    int i = 0;
    while (ROMCTRL & 0x80000000)
        if (ROMCTRL & 0x00800000)
        {
            u32 w = CARDDATA;
            if (i < words)
                buf[i] = w;
            i++;
        }
}

static u32 card_word(u8 c0, u32 addr)
{
    u32 w = 0;
    if (c0 == 0xB7)
        card_read(addr, &w, 1, 7);
    else
    {
        card_start(c0, addr, 7);
        while (ROMCTRL & 0x80000000)
            if (ROMCTRL & 0x00800000)
                w = CARDDATA;
    }
    return w;
}

// Read `n` bytes at any address through 4-byte B7 reads.
static void read_bytes(u32 addr, u8 *out, int n)
{
    for (int i = 0; i < n; i += 4)
    {
        u32 w = card_word(0xB7, addr + i);
        for (int k = 0; k < 4 && i + k < n; k++)
            out[i + k] = w >> (8 * k);
    }
}

static u32 buf[0x80];

static int matches(const u32 *b, u32 file_off, int len)
{
    const u8 *p = (const u8 *)b;
    for (int i = 0; i < len; i++)
        if (p[i] != pattern(file_off + i))
            return 0;
    return 1;
}

int main(void)
{
    label_init();
    printf("\n Pear cart test\n\n");

    EXMEMCNT &= ~0x0800; // gamecard bus to the ARM9
    AUXSPICNT = 0x8000;  // slot enabled, ROM mode
    romctrl_base = hdr32(0x60) & ~0x07000000 & 0x7FFFFFFF;

    // The file: FNT root -> first file ID; FAT entry -> start/end.
    u32 fnt = hdr32(0x40), fat = hdr32(0x48);
    u8 tmp[8];
    read_bytes(fnt, tmp, 8);
    u32 first_id = tmp[4] | tmp[5] << 8;
    read_bytes(fat + first_id * 8, tmp, 8);
    u32 start = tmp[0] | tmp[1] << 8 | tmp[2] << 16 | (u32)tmp[3] << 24;
    u32 end = tmp[4] | tmp[5] << 8 | tmp[6] << 16 | (u32)tmp[7] << 24;
    printf(" file %08lX-%08lX\n\n", (unsigned long)start, (unsigned long)end);

    // 1 chip ID
    check("B8 chip ID", card_word(0xB8, 0) == *(volatile u32 *)0x027FF800);

    // 2 200h-byte read
    card_read(start, buf, 0x80, 1);
    check("B7 200h read", end - start == 8192 && matches(buf, 0, 0x200));

    // 3 4K wrap
    u32 blk = (start + 0xFFF) & ~0xFFF;
    card_read(blk + 0xF00, buf, 0x80, 1);
    check("4K wrap", matches(buf, blk + 0xF00 - start, 0x100) && matches(buf + 0x40, blk - start, 0x100));

    // 4 below 8000h
    check("<8000h redirect", card_word(0xB7, 0x10) == card_word(0xB7, 0x8010) &&
                                 card_word(0xB7, 0x7F04) == card_word(0xB7, 0x8104));

    // 5 mirroring past the capacity
    u32 capacity = 0x20000u << HEADER[0x14];
    check("mirroring", card_word(0xB7, capacity + start + 0x40) == card_word(0xB7, start + 0x40));

    // 6 card DMA (DMA3)
    memset(buf, 0, sizeof(buf));
    R32(0x040000D4) = 0x04100010;
    R32(0x040000D8) = (u32)buf;
    R32(0x040000DC) = 1 | 2 << 23 | 1 << 25 | 1 << 26 | 5u << 27 | 1u << 31;
    card_start(0xB7, start + 0x200, 1);
    while (ROMCTRL & 0x80000000)
        ;
    R32(0x040000DC) = 0;
    DC_InvalidateRange(buf, sizeof(buf));
    check("card DMA", matches(buf, 0x200, 0x200));

    // 7 transfer-complete IRQ flag
    AUXSPICNT = 0xC000;
    IF_REG = 1 << 19;
    card_read(start, buf, 0x80, 1);
    check("IF.19", (IF_REG & (1 << 19)) != 0);
    IF_REG = 1 << 19;
    AUXSPICNT = 0x8000;

    // 8 AUXSPI RDSR
    AUXSPICNT = 0xA040;
    AUXSPIDATA = 0x05;
    while (AUXSPICNT & 0x80)
        ;
    AUXSPICNT = 0xA000;
    AUXSPIDATA = 0;
    while (AUXSPICNT & 0x80)
        ;
    result.rdsr = AUXSPIDATA & 0xFF;
    AUXSPICNT = 0x8000;
    check("AUXSPI RDSR", 1);

    printf("\n %lu passed, %lu failed\n", (unsigned long)result.passed, (unsigned long)result.failed);
    printf(result.failed ? "\n FAIL\n" : "\n PASS\n");
    printf(" RDSR = %02lX\n", (unsigned long)result.rdsr);

    static const volatile char shifted[] = "QFBSDSU2";
    result.done = 1;
    for (int i = 0; i < 8; i++)
        result.magic[i] = shifted[i] - 1;
    while (1)
        swiWaitForVBlank();
}
