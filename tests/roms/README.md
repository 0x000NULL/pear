# Pear test ROMs

Hand-written test ROMs, one directory each with a BlocksDS `Makefile` (a wrapper around
BlocksDS's CC0 `rom_arm9` makefile), built by `scripts/build-test-roms.sh` into
`$PEAR_TESTS_DIR/built/` with BlocksDS v1.24.0:

- locally, `scripts/fetch-tests.ps1` runs it in the image named in `scripts/blocksds-image.txt`;
- CI has no Docker, so `scripts/install-blocksds.sh` unpacks the same toolchain from the pinned,
  checksummed packages in `scripts/blocksds-packages.txt` (cached in the runner's work volume).

Both routes give byte-identical ROMs.

Their sources are MIT (`LICENSE`), so the iOS and Android apps may bundle a built ROM as a golden
ROM. A built ROM also contains third-party code, and **`NOTICE` must ship with any app or release
that carries one.** The build copies `NOTICE` and `LICENSE` beside the ROMs as `NOTICE.txt` and
`LICENSE.txt`, and every tagged release attaches `hello.nds` with `.sha256`, `.NOTICE.txt` and
`.LICENSE.txt`.

What a built ROM contains, following BlocksDS's own licence guide (v1.24.0):

| Component | Licence | Notice required |
|---|---|---|
| libnds, its FatFs, the ARM7 core `arm7_maxmod.elf` | Zlib (FatFs: its own BSD-like terms) | no |
| Maxmod (in that ARM7 core) | ISC | yes |
| crts (crt0, linker scripts) | MPL-2.0 | yes: say where the source is |
| picolibc 1.8.12 | BSD/MIT-like, per file | yes |
| libgcc | GPL-3.0 with the GCC Runtime Library Exception | no |

DSWiFi, lwIP, Mbed TLS and LibXM7 are not in these ROMs. BlocksDS's guide says its "default ARM7
binary" uses DSWiFi, but the `rom_arm9` makefile used here links `arm7_maxmod.elf`. hello.nds is
byte-identical to a build that names that core, and the core has no DSWiFi or Mbed TLS symbols.

BlocksDS's `arm7_minimal.elf` would drop Maxmod as well. That was tried: every golden and result
block stays the same except `cart`'s bottom screen, which prints its NitroFS file's offset. But it
changes hello.nds's bytes, and `hello.nds.sha256` pins those bytes for the apps. Switching is a
coordinated re-pin, not done.

| ROM | Checks | How pear-test reads it |
|---|---|---|
| `hello` | libnds boot, text consoles on both screens (Engine A and B BG0), VBlankIntrWait | golden: top and bottom screen hashes |
| `sysio` | libnds's ARM7 core on our SPI and RTC: user settings, `readFirmware`, time(), touchRead | result block `PEARSIO1` (`own_roms.rs`) and a golden of both screens (input `tests/inputs/sysio.toml` touches (100, 50)) |
| `bg2d` | Engine A BG modes: text, affine, extended + ext palettes, direct bitmap, large bitmap (5 pages, each described on the bottom screen) | goldens |
| `obj2d` | Engine A OBJs: shapes/sizes/flips, 2D mapping + ext palettes, affine, priorities (9-bit rule), bitmap OBJs + OBJ window, 2D bitmap + mosaic + DS vertical wrap (6 pages) | goldens |
| `capture` | Engine A display capture read back by the CPU: source A 256x192, 128x128 at write offset 8000h, source B from VRAM, A+B blend (EVA/EVB 8), DISPCAPCNT.31 clearing; then VRAM display of the capture | result block `PEARCAP1` (`own_roms.rs`) and a golden |
| `fx2d` | windows (incl. X2=0), alpha blending + semi-transparent OBJs, brightness up/down with a window, BG mosaic, master brightness up/down, and a last page driving Engine B (affine BG, blend, OBJ, master brightness) on the bottom screen | goldens; blend/brightness values checked numerically before pinning |
| `gx3d` | the 3D engine's per-frame effects on Engine A through the geometry command ports (identity matrices): edge marking, fog (density table, rear plane), translucency (polygon IDs; depth updates over a transparent rear plane; blending off), toon and highlight shading (untextured and textured), anti-aliasing (with a seam test), polygon size with and without edge marking, and display capture of the 3D picture (13 pages) | goldens; values checked numerically against GBATEK, or pixel for pixel against another page, before pinning |
| `cart` | the gamecard command path through the registers: chip ID, B7 reads (4K wrap, <8000h redirect, mirroring), card DMA, IF.19, AUXSPI; reads its own NitroFS file `nitrofs/pattern.bin` | result block `PEARCRT1` (`own_roms.rs`) and a golden |
| `swi` | 21 ARM9 BIOS calls against GBATEK-derived values: Div, Sqrt, GetCRC16, CpuSet, CpuFastSet, BitUnPack, LZ77/RL (normal and callback), Huffman (callback), Diff8/16 unfilter, IsDebugger, WaitByLoop, VBlankIntrWait | result block `PEARSWI1` in main RAM (`pear-test/tests/own_roms.rs`) and a golden of the PASS screen |
