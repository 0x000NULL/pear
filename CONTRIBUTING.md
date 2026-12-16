# Contributing to Pear

Pear is a from-scratch Nintendo DS emulator in Rust, Fruit Basket No. 10. Its siblings are
Strawberry (GBA), Olive (Game Boy), Crabapple (NES), Mulberry (SNES, the closest template),
Pomegranate and Grenadine (PS2). The interpreter is also the mobile engine (iOS forbids a JIT).
There is no DSi support. `docs/COMPAT.md` lists every test ROM and title with its result.
`docs/SOURCES.md` records the sources and exposures.

## Ground rules

- Pear is written from GBATEK, the ARM ARM / TRMs and test ROM sources only.
  melonDS, DeSmuME, NooDS and SkyEmu are off-limits (no source, no diffs). See
  `docs/SOURCES.md`. I can't accept a contribution that's derived from another emulator's
  code. You may keep a GBATEK text copy in `tools/ref/` (gitignored). Fetch it from
  problemkaputt.de/gbatek.htm.
- Cartridge images only (`.nds`, or a `.zip` holding one). No BIOS or firmware dumps. Pear
  uses direct boot (`pear-core/src/boot.rs`), an HLE BIOS and synthesized firmware
  (`firmware.rs`). KEY1-encrypted secure areas are refused.
- Strawberry is never modified. `pear-arm` is Pear's own copy of its CPU.
- A milestone is done only when its gate passes headless via `cargo test`. Don't weaken, skip or
  special-case a test. Goldens are pinned only after reviewing the PNG.
- No per-game hacks without a documented justification in COMPAT.md.
- ROMs are never committed. `PEAR_TESTS_DIR` holds the test ROMs (`scripts/fetch-tests.ps1`).
  `PEAR_ROMS` points at your own cartridge dumps. They're read only, so never write files beside
  them. Tests skip when it is unset. See `.env.example`.
- Read `docs/branding/README.txt` and apply it exactly. Do this before any UI, README, icon,
  window title or about screen. The names and marks are not MIT-licensed (see `NOTICE`).
- Built test ROMs carry third-party code (BlocksDS's libraries). So `tests/roms/NOTICE` ships
  with any built ROM (`tests/roms/README.md`).
- Commits are signed. A change that causes a regression doesn't go in.

## Layout

```
pear-arm/      the ARM interpreter for both CPUs, generic over its own Bus trait (bus.rs),
               Arch::{V4T, V5TE}; cpu/ = Strawberry's core (arm, thumb, alu, decode, disasm,
               regs) + its unit tests. No deps (feature savestate = serde derives)
pear-core/     no deps by default (feature `savestate`)
  cart/        header.rs (header, CRC, secure-area classes), mod.rs (Cart::load, chip ID),
               bus.rs (ROMCTRL, B7/B8, data port, card DMA), backup.rs (AUXSPI save chip)
  boot.rs      direct boot: binaries, RAM values, header copy, user settings, entry registers
  firmware.rs  the synthesized 256K SPI FLASH (header, wifi block, APs, user settings, CRCs)
  system.rs    System (memories, VRAM, I/O, CP15, timers, DMA, IPC FIFO, maths, HLE state, cart,
               firmware, clocks), the I/O register handlers, Arm9Bus / Arm7Bus maps
  bios/        HLE BIOS: mod.rs (every SWI; IntrWait halts and rewinds r15 to the SWI; callback
               decompression sessions resumed at the stub via Bus::hle_vector), image.rs (Pear's
               own vectors + IRQ dispatcher), decomp.rs (LZ77 / RL / Huffman push decoders)
  vram.rs      banks A-I, VRAMCNT MST/OFS mapping in 16K pages, overlap OR, VRAMSTAT
  timers.rs dma.rs ipc.rs math.rs   lazy timers + cascade; DMA channels; IPC FIFOs; DIV/SQRT
  cp15.rs      ARM946E-S CP15: IDs, control, PU regs (not enforced), cache cmds, WFI, TCM regions
  video.rs     both 2D engines per scanline: BG modes 0-6, OBJs, windows, blending, mosaic,
               master brightness, display capture, VRAM / main-memory display, POWCNT1 swap,
               BG0 in 3D mode (the 3D layer blends by its own alpha)
  gpu3d/       mod.rs (GX FIFO, packed commands, SWAP_BUFFERS halt to line 192, render at
               line 214, GXSTAT, results), geometry.rs (matrices, lighting, texcoords, polygon
               assembly, clipping, viewport), render.rs (scanline raster, depth/alpha/stencil,
               shading, all texture formats, edge marking, fog, AA)
  spi.rs       ARM7 SPI: power management, firmware FLASH commands, touch screen controller
  rtc.rs       the bit-banged RTC (default clock 2026-01-01 + emulated time; `Rtc::base`)
  wifi.rs      ARM7 wifi registers, RAM, BB/RF serial ports: an idle chip, nothing sent
  sound.rs     16 channels (PCM8/16, ADPCM, PSG, noise), GBATEK's mixer path, capture; 32768 Hz
               out, run from the scheduler and on every sound register access (SoundBus)
  io.rs        per-CPU I/O state; mem.rs; crc16.rs
  nds.rs       Nds: run_frame (lines: HBlank at 1536, VBlank at 192), run_to (CPU slices of
               <= 64 ARM7 cycles cut at timer events; ARM9 = 2x ARM7 clock), set_buttons
pear-test/     lib: tests_dir, roms_dir, load_rom (.nds/.zip), run_rom, frame_hash (xxh3 of both
               screens), screen_hash, write_png, InputScript (steps may repeat: every/until),
               run_with_input; bin pear-test
               (--input --shots --png-top/--png-bottom --expect; exit 0 pass / 1 check failed /
               2 error); examples/trace.rs (rom cpu N [frames] [input]); tests: boot_roms.rs,
               singlestep.rs (ARM7TDMI SST; UNPREDICTABLE classifier, exact full-run counts),
               golden.rs (tests/golden.toml), own_roms.rs (result blocks of tests/roms ROMs),
               compat.rs (tests/compat.toml: commercial checkpoints from PEAR_ROMS, sha1-checked;
               `reboot_at` = power-cycle keeping the save chip; PEAR_COMPAT_ONLY=name);
               examples/cartlog.rs (gamecard bus traffic)
pear-frontend/ bin `pear` on basket v0.5.0 (Olive's frontend, single player): app.rs (Session over
               glue::Console: host buttons/touch/lid), layout.rs (the two screens composed, touch
               mapped back), screens/ (library, game, states, settings), brand.rs
               + docs/gui/drawings/ (DS line art); --headless (--input, --dump-wav) / --bench
               (one line: title, frames, fps, speed, worst frame); review renders with
               `cargo test -p pear-frontend -- render` (target/ui-renders/)
pear-ffi/      rlib for the iOS and Android apps: CORE-ABI v1.0 + v1.1 + v1.2 (fb_pear_*;
               docs/ffi-v1.2.md)
tests/roms/    Pear's own test ROMs (MIT, BlocksDS): hello (both screens), swi (self-checking),
               sysio (RTC, firmware over SPI, touch), bg2d (BG modes), obj2d (OBJs),
               fx2d (windows/effects/mosaic/brightness, Engine B), cart (gamecard bus),
               capture (display capture, self-checking), gx3d (3D effects);
               common/pear2d.h shared by the 2D ROMs
tests/compat.toml  commercial-title checkpoints (PNGs never committed); `pending = "..."`
                   marks a shot known to be incomplete, re-reviewed at that milestone's exit
tests/golden.toml  test-ROM screen goldens (reviewed; PNGs in docs/screenshots/golden/)
tests/inputs/      input scripts for the goldens and compat checkpoints
scripts/       fetch-tests.ps1 (pinned sources + own ROMs via Docker), fetch-sst-head.sh (CI: SST
               file heads at sst-pin.txt), build-test-roms.sh, blocksds-image.txt (Docker),
               install-blocksds.sh + blocksds-packages.txt (CI: the same toolchain, no Docker),
               site-data.py (the site's compat.txt and a Windows nightly zip; serials from
               PEAR_ROMS headers, statuses from its STATUS table, one per compat.toml entry)
```

## Commands

```powershell
scripts/fetch-tests.ps1                  # armwrestler-fixed, rockwrestler, builds tests/roms (+ -SingleStep)
$env:PEAR_TESTS_DIR = "$PWD\tools\tests"
cargo test --workspace
cargo run --release -p pear-test -- <rom.nds> --frames 60 --png-top t.png --png-bottom b.png
cargo run --release -p pear-frontend -- --headless --frames 60 --dump-top t.png --dump-bottom b.png <rom.nds>
cargo run --release -p pear-test --example trace -- <rom.nds> arm9 200 [frames] [input.toml]
scripts/fetch-tests.ps1 -SingleStep; $env:PEAR_SST_FULL = "1"
cargo test --release -p pear-test --test singlestep -- --nocapture     # all 2,250,000
$env:PEAR_GOLDEN_RECORD = "1"; cargo test --release -p pear-test --test golden -- --nocapture
$env:PEAR_ROMS = "C:\path\to\your\nds\carts"; cargo test --release -p pear-test --test compat
$env:PEAR_COMPAT_RECORD = "1"   # with the line above: shots to target/compat/ for review
```

`PEAR_TESTS_REQUIRED=1` turns the "PEAR_TESTS_DIR unset" skip into a failure (CI sets it). Linux
builds need the ALSA and udev headers (`libasound2-dev libudev-dev`). On Linux without Docker,
run `sudo sh scripts/install-blocksds.sh <dir>`, then `sh scripts/build-test-roms.sh tools/tests`.
That builds the test ROMs the way CI does.

## Shared docs

Read the fruit-basket repository's `docs/` before a re-pin, a release or a new launcher flag.
Those are ECOSYSTEM, LAUNCHER-CONTRACT, RELEASING and DEPS. The frontend uses basket-ui/basket-app/
basket-build at tag v0.5.0. They're never edited from here. CORE-ABI is in the fruit-basket-ios
repository's `docs/CORE-ABI.md`. Pear's v1.2 additions are in `docs/ffi-v1.2.md`: the stacked
256x384 RGBA framebuffer, `fb_pear_screens`, `fb_pear_set_touch`, `fb_pear_set_lid` and
abi_minor 2. Any change to them is a new CORE-ABI revision agreed with the apps.

## CI

`.github/workflows/ci.yml` runs on GitHub-hosted runners on every push to main and every pull
request. It:

- fetches the test ROMs at pinned commits and the ARM7TDMI SingleStepTests file heads
- installs BlocksDS v1.24.0 from the pinned packages (both cached between runs) and builds
  tests/roms
- runs `cargo test --workspace` with `PEAR_TESTS_REQUIRED=1`
- builds pear-ffi for aarch64-apple-ios(-sim) and checks it for aarch64-linux-android

`.github/workflows/release.yml` runs on `v*` tags and on workflow_dispatch. It runs the unit tests,
then builds `--profile dist` packages for windows-x64 (zip), linux-x64, macos-x64 and macos-arm64
(tar.gz). Each has README, LICENSE, NOTICE, QUICKSTART and CHANGELOG. Only a tag publishes the
GitHub release. The release has a `.sha256` per package, the golden `hello.nds` with its NOTICE
and LICENSE, and the tag's CHANGELOG section. A manual run leaves the packages as workflow
artifacts.
