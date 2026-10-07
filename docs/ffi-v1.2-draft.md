# pear-ffi: CORE-ABI v1.2 draft (not frozen)

Pear's proposal for the additive v1.2, to be agreed with fruit-basket-ios (which owns
`docs/CORE-ABI.md`). Nothing here is frozen until that agreement; the
crate implements it from M4, and the apps use it after desktop v0.1.0.

Pear implements all of v1.0 and v1.1 with the prefix `fb_pear_`, plus the v1.2 additions below.
v1.2 is additive in the v1.1 sense: no v1.0/v1.1 signature, layout or meaning changes, and the
other cores stay where they are (`abi_minor` 0 or 1).

## What v1.0 / v1.1 mean for Pear

| Call | Pear |
|---|---|
| `fb_pear_create(rom, len, bios, bios_len, out)` | `bios` is ignored (HLE BIOS, synthesized firmware); pass NULL/0. an image the core refuses (e.g. a KEY1-encrypted secure area) gives `FB_ERR_ROM` |
| `FbInfo` | `width 256, height 384` (the stacked frame), `fps_num 33513982, fps_den 560190` (ARM7 clock / (2130 x 263), about 59.8261 Hz), `sample_rate 48000`, `ports 1` |
| `fb_pear_framebuffer` | 256 x 384 RGBA8888, **top screen in rows 0-191, bottom screen in rows 192-383**, A = 255. Each screen is the DS's 18-bit colour expanded to 8 bits per channel |
| input mask | all 12 bits: A B Select Start Right Left Up Down R L X Y (X and Y are read by the ARM7 through EXTKEYIN; the core handles that) |
| `FbDisplay` (v1.1) | base 256x384, max 256x384, `tv_par` 1/1, flags 0 (fixed size) |
| `fb_pear_frame_size` (v1.1) | always 256 x 384 |
| `audio_read` | 48 kHz stereo, resampled from the DS mixer (M6; silence of the right length until then) |
| `sram_*` | the cartridge's backup chip (EEPROM / FLASH / FRAM), see "Save size" below |
| `state_*` | Pear's own versioned format, magic `PEAR` (M5) |

## v1.2 additions

```c
// v1.2. One screen inside the framebuffer, in framebuffer pixels.
typedef struct FbScreenRect {
    uint32_t x, y, w, h;
    uint32_t touch;          // 1 if touches on this rect go to fb_<x>_set_touch, else 0
} FbScreenRect;

// v1.2. The screens a frame holds: the generic multi-screen form, for Pear and any later
// fruit with more than one screen. Unused entries are zero.
#define FB_MAX_SCREENS 4
typedef struct FbScreens {
    uint32_t count;
    FbScreenRect screen[FB_MAX_SCREENS];
} FbScreens;

uint32_t  fb_pear_abi_minor(void);                     // 2

// v1.2. Constant for the core's lifetime. Pear: count 2,
//   screen[0] = {0,   0, 256, 192, 0}   top
//   screen[1] = {0, 192, 256, 192, 1}   bottom, the touch screen
FbScreens fb_pear_screens(const FbCore* core);

// v1.2. The stylus on the touch screen, in that screen's own pixels (0..255, 0..191; the app
// subtracts the rect origin and divides by its scale). down=false lifts the pen (x, y ignored).
// A down position outside the screen also lifts it, like the zapper's -1,-1. Holds until the
// next call: the app sends a call per change, not per frame.
void      fb_pear_set_touch(FbCore* core, bool down, int32_t x, int32_t y);

// v1.2. The hinge. closed=true is the lid shut: games that support it go to sleep (screens off,
// sound off); opening it wakes them (GBATEK: EXTKEYIN bit 7 and the "screens unfolding" IRQ).
// The app pauses emulation when it is backgrounded, as for every core; the lid is a player
// action, e.g. a menu item, never automatic.
void      fb_pear_set_lid(FbCore* core, bool closed);
```

Shared-type rule as in v1.1: `FbScreenRect` and `FbScreens` are defined in each v1.2 crate under
exactly these Rust names (`#[repr(C)]`, all `u32`, `[FbScreenRect; 4]`), taken by
`gen-header.sh` from the first v1.2 crate, and const-asserted by fbcore.

## Open questions for IOS

1. **Save size.** A DS cartridge header does not say how big its save chip is. Pear sizes the chip
   from the game's own first commands (the address width it sends; GBATEK's emulator note), so
   `fb_pear_sram_size` is 0 until the game has touched the chip, typically within the first
   seconds. Proposal: (a) `sram_write` before the first frame accepts any standard size (512 B,
   8, 32, 64, 128, 256, 512 KiB, 1, 8 MiB) and fixes the chip at that size, so an existing save
   always restores; (b) the app re-reads `sram_size` whenever `sram_dirty` turns true, and writes
   the save file then. Is that workable for the app's save code?
2. **Fixed array of 4** in `FbScreens` (returned by value, like `FbDisplay`) rather than a pointer
   and count: simpler for Swift and Kotlin; four is enough for any plausible fruit.
3. **Layouts stay in the app.** The core always draws the stacked frame; the app draws the two
   rects of `fb_pear_screens` wherever its layout wants (stacked in portrait, side by side or top
   large in landscape), and maps touches back through the bottom rect.
4. **Mic, rumble, Guitar Grip, GBA slot**: not in v1.2. Pear will add them as later v1.x extras
   if a title on the list needs them.

## Tests pear-ffi adds (to the v1.0 and v1.1 lists)

1. `abi_version() == 1`, `abi_minor() == 2`.
2. `screens()` returns the two rects above. `info()` and `display()` match the table.
3. Touch: Pear's `sysio` test ROM reads a pen position set through `set_touch` (its result block),
   and `set_touch(false, ..)` releases it.
4. Lid: `set_lid(true)` sets EXTKEYIN bit 7; `set_lid(false)` clears it and raises the
   unfolding IRQ.
5. The golden: a `tests/roms` homebrew run for N frames gives a fixed framebuffer hash, which the
   iOS and Android CI reuse.
