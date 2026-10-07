// SPDX-License-Identifier: MIT
// Pear test ROM "hello": one text console per screen (Engine A BG0 on the top screen, Engine B
// BG0 on the bottom), then wait for VBlank forever (SWI VBlankIntrWait).
#include <nds.h>
#include <stdio.h>

int main(void)
{
    PrintConsole top, bottom;

    videoSetMode(MODE_0_2D);
    videoSetModeSub(MODE_0_2D);
    vramSetBankA(VRAM_A_MAIN_BG);
    vramSetBankC(VRAM_C_SUB_BG);

    consoleInit(&top, 0, BgType_Text4bpp, BgSize_T_256x256, 31, 0, true, true);
    consoleInit(&bottom, 0, BgType_Text4bpp, BgSize_T_256x256, 31, 0, false, true);

    consoleSelect(&top);
    printf("\n Hello from Pear!\n\n Top screen: Engine A, BG0.\n");
    consoleSelect(&bottom);
    printf("\n Hello from Pear!\n\n Bottom screen: Engine B, BG0.\n");

    unsigned frames = 0;
    while (1)
    {
        swiWaitForVBlank();
        frames++;
        consoleSelect(&top);
        printf("\x1b[10;1HFrames: %u", frames);
    }
}
