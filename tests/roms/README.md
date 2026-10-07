# Pear test ROMs

Hand-written test ROMs, one directory each with a BlocksDS `Makefile` (a wrapper around
BlocksDS's CC0 `rom_arm9` makefile), built by `scripts/build-test-roms.sh` into
`$PEAR_TESTS_DIR/built/` with BlocksDS v1.24.0:

- locally, `scripts/fetch-tests.ps1` runs it in the image named in `scripts/blocksds-image.txt`;
- CI has no Docker, so `scripts/install-blocksds.sh` unpacks the same toolchain from the pinned,
  checksummed packages in `scripts/blocksds-packages.txt` (cached in the runner's work volume).

Both routes give byte-identical ROMs.

Their sources are MIT (see `LICENSE`): the iOS and Android apps may bundle one as a golden ROM.
A built ROM also contains libnds and BlocksDS's default ARM7 core (zlib licence), whose notices
must ship with any app that bundles it.

| ROM | Checks | How pear-test reads it |
|---|---|---|
| `hello` | libnds boot, text consoles on both screens (Engine A and B BG0), VBlankIntrWait | golden: top and bottom screen hashes |
| `sysio` | libnds's ARM7 core on our SPI and RTC: user settings, `readFirmware`, time(), touchRead | result block `PEARSIO1` (`own_roms.rs`) and a golden of both screens (input `tests/inputs/sysio.toml` touches (100, 50)) |
| `cart` | the gamecard command path through the registers: chip ID, B7 reads (4K wrap, <8000h redirect, mirroring), card DMA, IF.19, AUXSPI; reads its own NitroFS file `nitrofs/pattern.bin` | result block `PEARCRT1` (`own_roms.rs`) and a golden |
| `swi` | 21 ARM9 BIOS calls against GBATEK-derived values: Div, Sqrt, GetCRC16, CpuSet, CpuFastSet, BitUnPack, LZ77/RL (normal and callback), Huffman (callback), Diff8/16 unfilter, IsDebugger, WaitByLoop, VBlankIntrWait | result block `PEARSWI1` in main RAM (`pear-test/tests/own_roms.rs`) and a golden of the PASS screen |
