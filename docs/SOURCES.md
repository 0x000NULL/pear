# Sources

Pear is written from documentation and test-ROM sources only. It never copies emulator source,
and it embeds no BIOS or firmware: the machine is direct-booted, the BIOS is high-level emulated,
and the firmware image is synthesized (`pear-core/src/firmware.rs`).

Most of the code is written by an AI coding agent. The lists below are the rules it worked
under: what it could open and what it could not. They cover what was read while the code was
written. What a model saw in training can't be checked the same way.

This file records every source Pear uses, every known exposure to emulator source, and who may
then touch the affected code.

## Off-limits

The DS emulators **melonDS, DeSmuME, NooDS, SkyEmu** and their forks, ports and wrappers: no source,
no commit diffs, no issue threads that quote code. The same goes for no$gba's internals; GBATEK, its
author's public documentation, is the main reference and is allowed. When a search result lands
inside one of those repositories (for example a test ROM vendored under `desmume/tools/`), the
file is not opened: the test ROM is fetched from its own repository instead.

## Allowed sources

| Source | Used for |
|---|---|
| GBATEK (problemkaputt.de/gbatek.htm; a text copy in `tools/ref/`, gitignored) | everything DS: memory map, I/O, boot state, cartridge, firmware, BIOS functions, video, sound |
| ARM Architecture Reference Manual (ARMv4T, ARMv5TE), ARM946E-S and ARM7TDMI technical reference manuals | the CPUs and CP15 |
| Test ROM sources and READMEs: armwrestler (mic-, and Atem2069's hardware-fixed fork), rockwrestler (RockPolish), arm7wrestler (Arisotura's test ROM repository only) | expected results, what a failing test checks |
| SingleStepTests/ARM7TDMI | expected register/memory results per instruction. Generated data (from NanoBoyAdvance, per its README); Pear reads the JSON, never that emulator's code |
| BlocksDS (`skylyrac/blocksds` image) | building Pear's own MIT test ROMs. A toolchain and SDK, not an emulator |
| BlocksDS packages (blocksds.skylyrac.net, wonderful.asie.pl), pinned in `scripts/blocksds-packages.txt` | the same toolchain in CI, unpacked without Docker |
| libnds as linked into the test ROMs | only as a guest program to run; where Pear stopped inside it, the symbol name (`addr2line`) was looked up, not its source |

## Inherited code: the ARM core from Strawberry

`pear-arm/src/cpu/` is adapted from Strawberry's ARM7TDMI core (the strawberry repository,
`gba-core/src/cpu`, copied 2026-10-06; Strawberry itself is unchanged). What came with it:

- Written from GBATEK's ARM chapters; its timing tests cite the mGBA test suite, a test ROM
  suite whose results are hardware-recorded (test ROM, not emulator code).
- `alu.rs`'s multiply carry flag follows zaydlang's published reconstruction of the ARM7TDMI
  multiplier ("ARM7TDMI multiplication algorithm", bmchtech.github.io/post/multiply), a research
  write-up, not an emulator.
- Strawberry's GBA-only skip-BIOS register state (which cited mGBA) was **removed** in the copy,
  not adapted: Pear's boot state comes from GBATEK "BIOS RAM Usage" (`pear-core/src/boot.rs`).
- Strawberry's GBA hooks became Pear's own: `is_hle_bios` / `bios_hle_vector` are now
  `Bus::hle_vector`, the 128K game-pak burst rule is `Bus::seq_break`, and the exception vector
  base comes from `Bus::vector_base` (CP15 on the ARM9).

## Determined by testing

- **GetVolumeTable (M6).** GBATEK gives only its range. The curve was determined by inspecting,
  at run time, how a game's sound driver uses the table (index in, SOUNDxCNT volume and divider
  out); no BIOS and no emulator code was read. The derivation is in COMPAT "Sound (M6)".
- **SOUNDBIAS after boot (M6).** Traced: the games tested never write it, so the value must be
  the firmware boot's; 200h is GBATEK's "usually 200h".

## Declined for want of a clean source

- **DeSmuME `.dsv` save import** (asked by fruit-basket-ios, 2026-10-07). Only a documented
  description of the file format would do. fileinfo.com and docs.fileformat.com ("What is a DSV
  file?") say a `.dsv` is a raw save plus a DeSmuME-specific footer, but give no layout or
  length; nothing else documented was found, and DeSmuME's source is off-limits. Not
  implemented: a `.dsv` is refused like any non-standard save size (docs/ffi-v1.2.md).
- **A save-type table keyed on the game code** (2026-10-07, before v0.1.0). Looked for
  (2026-10-07) a published per-game list of DS save chips under a licence that allows reuse:
  - GameTDB (gametdb.com/DS) has no save-type field (its DS pages give players, accessories,
    size and checksums), and its Legal page grants no licence for its data.
  - ADVANsCEne's DS list has a save-type column, but states no licence.
  - No-Intro's DS DAT has no save type.
  None qualifies, so there is no table. The address-width heuristic stays (COMPAT "Saves").

## Exposures

None known (2026-10-06, M0).
