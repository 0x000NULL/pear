# pear-ffi: CORE-ABI v1.2 (frozen 2026-10-07)

Pear's side of the additive CORE-ABI v1.2, agreed with fruit-basket-ios (which owns
`docs/CORE-ABI.md`) on 2026-10-07, with IOS's changes (a)-(f) below.
The Android twin links pear-ffi directly (fbandroid's macro, a `v1_2` arm that flattens
`FbScreens` to `[u32; 21]`), so the Rust names and `repr(C)` layouts of `FbScreenRect` and
`FbScreens` are binding. Any change from here is a new CORE-ABI revision, agreed the same way.

Pear implements all of v1.0 and v1.1 with the prefix `fb_pear_`, plus the v1.2 additions below.
v1.2 is additive in the v1.1 sense: no v1.0/v1.1 signature, layout or meaning changes, and the
other cores stay where they are (`abi_minor` 0 or 1).

## What v1.0 / v1.1 mean for Pear

| Call | Pear |
|---|---|
| `fb_pear_create(rom, len, bios, bios_len, out)` | `bios` is ignored (HLE BIOS, synthesized firmware); pass NULL/0. An image the core refuses (e.g. a KEY1-encrypted secure area, or not a DS image) gives `FB_ERR_ROM` |
| `FbInfo` | `width 256, height 384` (the stacked frame), `fps_num 16756991, fps_den 280095` (the ARM7 clock 33513982 Hz over 2130 x 263 cycles, reduced; about 59.8261 Hz), `sample_rate 48000`, `ports 1` |
| `fb_pear_framebuffer` | 256 x 384 RGBA8888, **top screen in rows 0-191, bottom screen in rows 192-383**, A = 255. Each screen is the DS's 18-bit colour expanded to 8 bits per channel |
| input mask | port 0, all 12 bits: A B Select Start Right Left Up Down R L X Y |
| `FbDisplay` (v1.1) | base 256x384, max 256x384, `tv_par` 1/1, flags 0 (fixed size) |
| `fb_pear_frame_size` (v1.1) | always 256 x 384 |
| `audio_read` | 48 kHz stereo, resampled from the DS mixer (M6). Until then silence of the exact length: 48000 frames per emulated second |
| `sram_*` | the cartridge's backup chip (EEPROM / FLASH / FRAM), see "Saves" |
| `state_*` | Pear's own versioned format (`pear-core/src/state.rs`): `PEAR`, version, the cartridge's header CRC, the save chip's size, then the machine; about 5.3 MB. Another game's state, another version's or garbage is `FB_ERR_STATE` and changes nothing |

## v1.2 additions

```c
// v1.2. One screen inside the framebuffer, in framebuffer pixels.
typedef struct FbScreenRect {
    uint32_t x, y, w, h;
    uint32_t touch;          // 1 if touches on this rect go to fb_<x>_set_touch, else 0
} FbScreenRect;

// v1.2. The screens a frame holds: the generic multi-screen form, for Pear and any later
// fruit with more than one screen. Unused entries are zero. 84 bytes: 21 x uint32_t.
#define FB_MAX_SCREENS 4
typedef struct FbScreens {
    uint32_t count;
    FbScreenRect screen[FB_MAX_SCREENS];
} FbScreens;

uint32_t  fb_pear_abi_minor(void);                     // 2

// v1.2. Constant for the core's lifetime. Pear: count 2,
//   screen[0] = {0,   0, 256, 192, 0}   top
//   screen[1] = {0, 192, 256, 192, 1}   bottom, the touch screen
// Screen index order is stable, but apps select the touch screen by the touch flag, not by
// index.
FbScreens fb_pear_screens(const FbCore* core);

// v1.2. The stylus on the touch screen, in that screen's own pixels (0..255, 0..191; the app
// subtracts the rect origin and divides by its scale). down=false lifts the pen (x, y ignored).
// A down position outside the screen also lifts it, like the zapper's -1,-1. Holds until the
// next call: the app sends a call per change, not per frame.
void      fb_pear_set_touch(FbCore* core, bool down, int32_t x, int32_t y);

// v1.2. The hinge. closed=true is the lid shut: EXTKEYIN bit 7 reads 1, and games that support
// it go to sleep; opening raises the ARM7's "screens unfolding" IRQ, which wakes them (GBATEK
// "DS Keypad"). The app pauses emulation when it is backgrounded, as for every core; the lid is
// a player action, e.g. a menu item, never automatic.
void      fb_pear_set_lid(FbCore* core, bool closed);
```

Shared-type rule as in v1.1: `FbScreenRect` and `FbScreens` are defined in each v1.2 crate under
exactly these Rust names (`#[repr(C)]`, all `u32`, `screen: [FbScreenRect; 4]`), taken by
`gen-header.sh` from the first v1.2 crate, and const-asserted by fbcore.

## Rules agreed with IOS

- **(a) The save size settles once.** A DS cartridge header does not say how big its save chip
  is; Pear settles it from the game's first read command (the address width it sends, GBATEK's
  emulator note) or from a restored save. `fb_pear_sram_size` is 0 until then. **Once nonzero it
  never changes for the core's lifetime, including across reset and state_load.** The app
  re-reads `sram_size` whenever `sram_dirty` turns true, and writes the save file then.
- **(b) Restoring a save.** `fb_pear_sram_write` after create, before the first frame, accepts
  any standard size (512 B; 8, 32, 64, 128, 256, 512 KiB; 1, 8 MiB) and fixes the chip at that
  size. **Any other length returns `FB_ERR_ARG` and leaves the chip unsized**: the app boots
  without the save. Once the chip is sized, only a save of exactly that size is accepted
  (`FB_ERR_SAVE` otherwise). DeSmuME `.dsv` files are not handled (see below).
- **(c) States carry the save.** `state_save` carries the save chip's size and contents, so
  Continue from `auto.state` is safe. With (a): loading a state saved before the chip was sized
  keeps the live chip (size and contents); a state whose chip has a different settled size is
  refused with `FB_ERR_STATE`.
- **(d) Touch and lid are host inputs**, like the `set_input` mask: `state_load` and `reset`
  keep the last value the app set, and the core re-applies it after loading. A loaded state never
  leaves the pen stuck down or the lid in a position the app doesn't show (the app's rewind loads
  states every few frames). There is no getter.
- **(e) Lid shut, same contracts.** With the lid shut, `run_frame`, `framebuffer` and
  `audio_read` keep their contracts: a black frame (A = 255) and audio of the right length, so
  the apps need no special pacing.
- **(f)** Screen index order is stable, but apps select the touch screen by the touch flag, not
  by index.

**Threads (from v0.1.1).** `fb_pear_run_frame` stays synchronous: everything a frame does
is finished when it returns. Inside it, the 3D rendering engine's picture (drawn at line 214)
runs on a worker thread while the CPUs continue, split into row chunks over up to 4 threads,
and the frame waits for it before returning. The core is still driven from one thread only.
On Apple platforms the core asks for QoS user-interactive on those render threads itself
(`pthread_set_qos_class_self_np`); **the app's emulation thread must do the same** (as the
desktop frontend does), or the frame can stall on an efficiency core. On the A18 Pro this
threaded 3D brings NSMB 1-1's p99 frame from 16.65 ms to 13.13 ms (PROGRESS, P1).

**DeSmuME `.dsv` import: not done.** IOS asked for `.dsv` saves to restore by stripping the
emulator's footer. The only acceptable source is a documented description of the file format;
the descriptions found (fileinfo.com, docs.fileformat.com) say only that a `.dsv` is a raw save
plus a DeSmuME-specific footer, with no layout or length. Without a clean source, Pear does not
parse it (CLEAN-ROOM.md). A `.dsv` restores as `FB_ERR_ARG` (not a standard size), and the game
boots without it.

Later extras: mic, Guitar Grip and the GBA slot are not in v1.2. Rumble, if Pear ever adds it,
is shaped as a generic `fb_<x>_` call that other cores could export, not a DS-only one.

## The golden

`hello.nds` (Pear's own `tests/roms/hello`, MIT, so both app CIs may vendor it) after 60
`run_frame` calls with no input: the FNV-1a 64 hash (offset basis cbf29ce484222325, prime
100000001b3) of the 256 x 384 x 4 framebuffer bytes is **`c3f6e2006a48abcd`**. Its two halves are
the screens of the reviewed golden in `tests/golden.toml` ("hello"), checked pixel for pixel by
`pear-ffi/tests/abi.rs`.

## Tests pear-ffi ships (`pear-ffi/tests/abi.rs`, `src/lib.rs`)

v1.0 / v1.1: NULL safety on every function, garbage images give `FB_ERR_ROM`, 60 frames give
48000 frames of audio per emulated second (within one), the framebuffer is 256x384, A = 255 and
not one colour, `info` / `display` / `frame_size` as in the table, struct layouts and the fps
rational. v1.2: `abi_minor() == 2`; `screens()` as above (selected by the touch flag);
`FbScreenRect` / `FbScreens` sizes and offsets (20 and 84 bytes); touch reaches the `sysio` test
ROM through `set_touch` and lifts (including off-screen); the lid blackens the frame, keeps the
audio pace, sets the hinge, and opening restores the picture; reset keeps buttons, pen, lid and
the save; save sizes per (a) and (b); the state round trip (fx2d: save at 60, run 60, load, run 60,
same hash), foreign and garbage states, host inputs after a load, and states with the save size.
