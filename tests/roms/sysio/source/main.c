// SPDX-License-Identifier: MIT
// Pear test ROM "sysio": the ARM7 devices libnds reaches through its own ARM7 core: the RTC
// (time()), the firmware FLASH over SPI (readFirmware, and the user settings libnds reads at
// boot) and the touch screen controller (touchRead). Values go to the top screen, a "+" is
// printed on the bottom screen where it is touched, and a result block in main RAM (magic "PEARSIO1",
// written last) holds:
//   u32 frames, year, month, day, hour, minute, second,
//   u32 firmware_id ("MACP" from firmware offset 8), birth_month, birth_day, name_len,
//   u32 name[10] (UTF-16 units), u32 touches, last_px, last_py
#include <nds.h>
#include <stdio.h>
#include <time.h>

static struct
{
    char magic[8];
    u32 frames, year, month, day, hour, minute, second;
    u32 firmware_id, birth_month, birth_day, name_len;
    u32 name[10];
    u32 touches, last_px, last_py;
} result;

int main(void)
{
    PrintConsole top;

    videoSetMode(MODE_0_2D);
    vramSetBankA(VRAM_A_MAIN_BG);
    consoleInit(&top, 0, BgType_Text4bpp, BgSize_T_256x256, 31, 0, true, true);
    consoleSelect(&top);

    PrintConsole bottom;
    videoSetModeSub(MODE_0_2D);
    vramSetBankC(VRAM_C_SUB_BG);
    consoleInit(&bottom, 0, BgType_Text4bpp, BgSize_T_256x256, 31, 0, false, true);

    u8 fw[4] = {0};
    readFirmware(8, fw, 4);
    result.firmware_id = fw[0] | fw[1] << 8 | fw[2] << 16 | (u32)fw[3] << 24;
    result.birth_month = PersonalData->birthMonth;
    result.birth_day = PersonalData->birthDay;
    result.name_len = PersonalData->nameLen;
    for (int i = 0; i < 10; i++)
        result.name[i] = (u16)PersonalData->name[i];

    consoleSelect(&top);
    printf("\n Pear sysio test\n\n");
    printf(" firmware[8]: %c%c%c%c\n", fw[0], fw[1], fw[2], fw[3]);
    printf(" birthday:    %u/%u\n", PersonalData->birthMonth, PersonalData->birthDay);
    printf(" name:        ");
    for (int i = 0; i < PersonalData->nameLen && i < 10; i++)
        printf("%c", (char)PersonalData->name[i]);
    printf("\n");

    static const volatile char shifted[] = "QFBSTJP2";
    for (int i = 0; i < 8; i++)
        result.magic[i] = shifted[i] - 1;

    while (1)
    {
        swiWaitForVBlank();
        scanKeys();
        result.frames++;

        time_t now = time(NULL);
        struct tm *t = gmtime(&now);
        result.year = t->tm_year + 1900;
        result.month = t->tm_mon + 1;
        result.day = t->tm_mday;
        result.hour = t->tm_hour;
        result.minute = t->tm_min;
        result.second = t->tm_sec;

        consoleSelect(&top);
        printf("\x1b[8;1Htime: %04d-%02d-%02d %02d:%02d:%02d", t->tm_year + 1900, t->tm_mon + 1,
               t->tm_mday, t->tm_hour, t->tm_min, t->tm_sec);

        if (keysHeld() & KEY_TOUCH)
        {
            touchPosition tp;
            touchRead(&tp);
            result.touches++;
            result.last_px = tp.px;
            result.last_py = tp.py;
            consoleSelect(&bottom);
            printf("\x1b[%d;%dH+", tp.py / 8, tp.px / 8);
        }
        consoleSelect(&top);
        printf("\x1b[10;1Htouch: %3lu,%3lu (%lu)  ", (unsigned long)result.last_px,
               (unsigned long)result.last_py, (unsigned long)result.touches);
    }
}
