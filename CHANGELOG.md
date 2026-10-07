# Changelog

## v0.1.1 — 2026-10-07

Speed. Every picture and sound is unchanged from v0.1.0 (the same frame hashes everywhere); the
same games simply need less time per frame, which is what the iPhone and Android apps need.

- The 3D picture is drawn on other threads while the two CPUs keep running, split into row
  chunks; on a quad-core desktop that takes it off the frame's critical path.
- Faster memory access for both CPUs, and a leaner 3D rasterizer.
- New Super Mario Bros.' worst frames (World 1-1, p99) went from 15.6 ms to 9.9 ms on the
  desktop it is tested on, and from 16.7 ms to 13.1 ms on an Apple A18 Pro.

## v0.1.0 — 2026-10-07

The first release of Pear, a Nintendo DS emulator written from scratch in Rust from public
documentation (GBATEK and the ARM manuals). It needs only a cartridge image: it boots the game
directly, with its own BIOS routines and firmware settings, so no BIOS or firmware files are
involved.

- Both CPUs (the ARM9 and the ARM7), checked against the ARM7TDMI single-step tests, with the
  ARM9's coprocessor, tightly-coupled memory, timers, DMA, the IPC FIFOs and the maths unit.
- Both 2D engines: every background mode, sprites, windows, blending, mosaic, master
  brightness, display capture and the bitmap display modes, checked against reviewed test-ROM
  pictures.
- 3D that renders recognizably: the geometry engine (matrices, lighting, texture coordinates,
  clipping), every texture format, translucency and the depth buffer, shown as the 3D layer.
  New Super Mario Bros.' levels and Pokémon Diamond's overworld play.
- Sound: all 16 channels (PCM, ADPCM, square waves and noise), mixed as the hardware does.
- Saves: the cartridge's save chip (EEPROM and FLASH), written as `<game>.sav` beside the game.
  Pokémon Diamond and New Super Mario Bros. save and continue.
- Touch screen, the real-time clock, the lid, and the firmware's user settings.
- The Fruit Basket player: library, pause panel, save-state slots (resume where you left off),
  rewind, fast-forward, four screen layouts (vertical, horizontal, hybrid, one screen) that can
  be swapped and turned, and rebindable keys and gamepad buttons. The launcher flags
  `--slot`, `--no-resume`, `--fullscreen` and `--exit-on-quit` are supported.
- Checked titles: Phoenix Wright: Justice for All (Episode 1's trial, played by touch),
  Pokémon Diamond, New Super Mario Bros., Professor Layton and the Curious Village, Advance
  Wars: Days of Ruin and Dual Strike, Ace Attorney Investigations: Miles Edgeworth, and
  Castlevania: Order of Ecclesia's intro. `docs/COMPAT.md` has the details.

Known gaps:
- 3D has no edge marking, fog or anti-aliasing yet, and its polygon edge rules are not exact,
  so 3D edges look jagged (planned for v0.2).
- Mario Kart DS and Metroid Prime Hunters have not been tested yet.
- No DSi mode, no Wi-Fi (the chip answers as idle), no GBA-slot accessories.
- Cartridges with a still-encrypted secure area are refused.
- 3D-heavy scenes take far more CPU than 2D ones; full speed needs a recent desktop CPU.
