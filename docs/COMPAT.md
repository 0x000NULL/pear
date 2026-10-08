# Compatibility

Every test ROM and title checked, with its result. Each failure states its cause. Goldens live
in `tests/golden.toml` (test ROMs) and `tests/compat.toml` (titles, with xxh3 frame checkpoints);
a golden is pinned only after a person has looked at the PNG.

**Summary (2026-10-07, M2):** ARM7TDMI SingleStepTests 100% of 2,115,919 checked (full run);
armwrestler all pages OK (ARM, Thumb, ARMv5TE); rockwrestler every test OK (ARMv4, 11 ARMv5,
IPC 3, DS MATH 5, WRAM CNT, VRAM CNT, TCM); Pear's own `swi` ROM 21/21 and `hello` on both
screens (libnds boots on the HLE BIOS). 41 reviewed screenshot goldens (`tests/golden.toml`).
Graphics mode draws text BGs only, a whole frame at VBlank (the 2D engines are M3).

**Summary (2026-10-07, M3 exit):** both 2D engines complete (BG modes 0-6, OBJs, windows,
effects, mosaic, master brightness, capture), checked by Pear's own `bg2d`, `obj2d`, `fx2d`,
`capture` and `cart` ROMs: 63 reviewed screenshot goldens in `tests/golden.toml`. The brief's
titles render correctly in 2D (see Titles): Phoenix Wright: Justice for All (standing in for
the first Phoenix Wright) into Episode 1, Pokémon Diamond's title and new-game menus, NSMB's
menus, Layton's title. 3D is M7: frames that need it are pinned `pending`.

## Boot

| ROM | Result | Notes |
|---|---|---|
| armwrestler (Atem2069/armwrestler-fixed @ de92073) | BOOT | header CRC ok, secure area `DecryptedDestroyed` (ID already E7FFDEFFh); both CPUs at entry with GBATEK's state |
| rockwrestler (RockPolish @ b0067a0) | BOOT | header CRC ok, no secure area; both CPUs at entry |

## CPU

| Test | Result | Notes |
|---|---|---|
| Strawberry's ARM7TDMI unit tests (73, carried over) | PASS | ARMv4T behaviour unchanged by the port |
| SingleStepTests ARM7TDMI (pinned e3097d8) | PASS | 100% of 2,115,919 checked (full run; CI: 1000 per file), see below |
| armwrestler (DS, ARM9) | PASS | every test OK on all pages: ARM ALU 1-2/misc, LDR/STR 1-2, LDM/STM; Thumb ALU, LDR/STR; ARM V5TE (CLZ, LDRD, MRC, QADD, SMLAxy). The Thumb LDM/STM page has no tests (its `_test2` only draws the title). Screen goldens, input `tests/inputs/armwrestler.toml` |
| rockwrestler ARMv4 (condition codes) | PASS | screen "OK" (a failure draws "FAIL nnn") |
| rockwrestler ARMv5 (CLZ, QADD/QSUB, QDADD/QDSUB, SMULxy, SMLAxy, SMULWy, SMLAWy, SMLALxy, BLX, LDR/POP/LDM r15, LDM/STM) | PASS | 11/11 "OK"; menu shots pin the cursor on the intended test |
| rockwrestler MEMORY > TCM | PASS | "OK" |
| pear-arm ARMv5TE unit tests (14) | PASS | `pear-arm/src/cpu/tests/v5.rs`: CLZ, Q*, halfword multiplies, BLX (both forms, ARM and Thumb), LDRD/STRD, PC loads interworking, LDM/STM base rules, empty list, MUL carry, BKPT, cond NV / PLD, MRC/MCR |

## System (M2)

| Test | Result | Notes |
|---|---|---|
| rockwrestler IPC: IPCSYNC, IPCFIFO, IPCFIFO IRQ | PASS | 3/3 "OK" (input `tests/inputs/rockwrestler-system.toml`; menu shots pin the cursor) |
| rockwrestler DS MATH: SQRT 32, SQRT 64, DIV 32/32, 64/32, 64/64 | PASS | 5/5 "OK" (results only; the test does not check timing) |
| rockwrestler MEMORY: WRAM CNT, VRAM CNT | PASS | "OK" (both also need IPCSYNC and the FIFO between the CPUs) |
| Pear `bg2d` (tests/roms/bg2d) | PASS | 5 reviewed pages: text BGs, affine, extended + ext palettes, direct bitmap, large bitmap |
| Pear `obj2d` (tests/roms/obj2d) | PASS | 6 reviewed pages: shapes/sizes/flips, 2D mapping + ext palettes, affine, priorities, bitmap OBJs + OBJ window, 2D bitmap + mosaic + DS wrap |
| Pear `capture` (tests/roms/capture) | PASS | 5/5 read-back checks: source A 256x192, 128x128 @8000h, source B (VRAM D), A+B blend 8/8 per GBATEK's capture formula, DISPCAPCNT.31 clears. Result block `PEARCAP1` + golden |
| Pear `fx2d` (tests/roms/fx2d) | PASS | 8 reviewed pages: windows, alpha + semi-transparent OBJs, brightness up/down, BG mosaic, master brightness up/down, Engine B scene; 12 pixel values match GBATEK's formulas exactly |
| Pear `cart` (tests/roms/cart) | PASS | 8/8: B8 chip ID = boot ID, 200h B7 read, 4K wrap, <8000h redirect, mirroring, card DMA, IF.19, AUXSPI RDSR answers. Result block `PEARCRT1` + golden |
| Pear `swi` (tests/roms/swi) | PASS | 21/21 ARM9 BIOS checks, result block `PEARSWI1` read by `pear-test/tests/own_roms.rs`; golden of the PASS screen |
| Pear `hello` (tests/roms/hello) | PASS | libnds (BlocksDS 1.24.0, default ARM7 core) boots; text consoles on Engine A and Engine B; frame counter advances (VBlankIntrWait); golden of both screens |
| Pear `sysio` (tests/roms/sysio) | PASS | libnds's ARM7 core reads the firmware user settings over SPI (birthday 10/6, name "Pear"); `readFirmware(8)` = "MACP"; time() = the RTC (2026-01-01 00:00:00 + emulated time); touchRead sees a touch at pixel (100, 50) as (101, 51), see below. Result block `PEARSIO1` + golden of both screens |
| pear-core unit tests (22) | PASS | VRAM banking (MST/OFS, overlap OR, ARM7 WRAM + VRAMSTAT), timers (prescaler, cascade, stop), maths unit (DIV0, -MAX/-1), IPC FIFO (errors, IRQ edges), decompressors (LZ77 8/16-bit, RL, Huffman), BIOS tables, CP15 |

### Sound (M6)

`pear-core/src/sound.rs`, from GBATEK "DS Sound" (Channels 0..15, Control Registers, Capture,
Block Diagrams, Notes):
- 16 channels: PCM8, PCM16, IMA-ADPCM (GBATEK's "in practice" decoding with its rounding and
  clipping; the loop start's PCM and index come back at the loop end), PSG square waves on
  channels 8-13 (the eight duty patterns, starting low) and noise on 14-15 (GBATEK's 15-bit
  LFSR from 7FFFh).
- Timers at 33513982 Hz / 2. Start delays of 3 samples (PCM), 11 (ADPCM) and 1 (PSG/noise).
  A one-shot sound's Busy bit clears at the begin of its last sample, which plays to the end of
  its period (for ever with Hold). PNT+LEN below 4 words hangs the channel: busy, silent.
- The mixer follows GBATEK's bit-width table step by step: divider (16.4), volume (16.11),
  panning (16.18), rounded down to 16.8, the 20.8 sum, master volume, bias, clipped to 0..3FFh.
  The host gets (DAC - 200h) * 64 at 32768 Hz. SOUNDCNT's output selection (mixer, ch1, ch3,
  ch1+ch3) and its "not to mixer" bits are modelled.
- Both capture units: the left/right mixer (clipped to 16 bits) or channel 0/2, with GBATEK's two
  capture bugs and the PCM8 rounding rule. PCM16 or PCM8, loop or one-shot (Busy clears), at the
  channel 1/3 timer. SDK titles use them for reverb: NSMB sends only channels 1 and 3, which
  replay the capture buffers, to the speakers (SOUNDCNT B97Fh).
- The desktop player gets the 32768 Hz output as is; pear-ffi resamples it to the CORE-ABI's
  48 kHz (linear, paced by emulated time, one source sample late).

Approximations: the hardware mixer runs at about 1 MHz and its PWM output averages it; here each
output sample is the mixer at one instant (no interpolation, so high-pitched sounds can alias).
In ch(a)+ch(b) addition mode ch(b) is not also mixed on its own. Repeat mode 0 ("Manual") loops
like mode 1. The 8 ADPCM header "dummy samples" are counted in the start delay. POWCNT2's
speaker bit is not modelled (headphone output).

**After direct boot** SOUNDBIAS is 200h and POWCNT2 01h (speakers on, GBATEK "Initial setting =
1"). GBATEK gives 200h as the usual bias. NSMB and Pokémon Diamond never set it: no SoundBias
SWI and no write to 4000504h in their first 900 frames (traced). So on hardware the value they
run with is the one the firmware boot leaves, and with 0 their whole output sits on the DAC's
bottom rail.

**GetVolumeTable.** GBATEK gives only the shape: index 0..2D3h, entries 00h..7Fh. Its use was
determined by inspecting how a game's ARM7 sound driver uses it at run time. The driver:
1. It clamps an attenuation x to -723..0.
2. It calls GetVolumeTable(x + 723) and writes the result unchanged as the 7-bit volume.
3. It picks the divider by thresholds: x < -60 gives /2, x < -120 gives /4, x < -240 gives /16.

Those thresholds are the dividers' own attenuation in 0.1 dB (-6.02, -12.04, -24.08 dB). So x is
in tenths of a dB, and for the output to follow x the entry has to make up for the divider:
entry(x) = 127 * 10^(x/200) * divider(x), rounded. Each divider's range then starts near 7Fh,
which fits GBATEK's 00h..7Fh. The earlier guess (one curve with no divider make-up) left SDK
music about 15 dB too quiet: index 252h gave 20 where this gives 115. Rounding at the segment
edges is not known. **The listening pass (M6 exit, 2026-10-07): "Sounds perfect"** on NSMB
(title, Minigames, Whack-a-Monty) and Pokémon Diamond (title, intro, Twinleaf Town, the save),
which use ADPCM and, in NSMB, PSG.

### 3D (M7)

`pear-core/src/gpu3d/`, from GBATEK "DS 3D Video" and its sub-chapters.

- **Command FIFO** (`mod.rs`): packed GXFIFO words and the command ports both feed one queue.
  Commands execute at once (no per-command timing yet), except that SWAP_BUFFERS halts the
  engine until line 192. While halted the queue fills, and GXSTAT shows the real FIFO count and
  the busy flag. The GXFIFO IRQ follows the FIFO level. Geometry-FIFO DMA moves bursts of 112
  words while fewer than 128 entries are queued.
- **Geometry engine** (`geometry.rs`):
  - every command: the matrix stacks with their error bit, lighting, the texture-coordinate
    modes, BOX_TEST, POS_TEST and VEC_TEST, and the result registers;
  - polygon assembly for triangles, quads and strips;
  - facing from the determinant, and culling;
  - clipping in clip space (Sutherland-Hodgman, with the far-plane rule from POLYGON_ATTR);
  - the viewport, and z or w depth.
- **Rendering engine** (`render.rs`), at line 214 (48 lines before display):
  - the rear plane clear;
  - opaque polygons first, then translucent ones sorted by Y unless the swap asks for manual
    order;
  - a scanline fill with perspective-correct interpolation, and lines for wireframe and
    degenerate polygons;
  - the depth test (less, or equal within 200h), the shadow-polygon stencil and the alpha test;
  - the translucent blend with the same-polygon-ID rule, and depth updates per attribute bit 11;
  - modulate, decal, toon and highlight shading;
  - all seven texture formats, including 4x4 compressed.
- **The 3D layer in the 2D compositor**: BG0 in 3D mode takes the picture with BG0HOFS. As the
  first blend target, a 3D pixel blends by its own alpha (eva = (a+1)/2) rather than by
  EVA/EVB, so opaque 3D pixels stay opaque.

**Edge marking (M8).** GBATEK "DS 3D Toon, Edge, Fog, Alpha-Blending, Anti-Aliasing":
- While edge marking is on (DISP3DCNT.5), opaque polygons flag their outline pixels in the
  attribute buffer. Wire-frames and lines are all outline.
- After every polygon, opaque and translucent, a flagged pixel takes EDGE_COLOR[id / 8] when
  one of its four neighbours has another polygon ID and the edge's depth is less than that
  neighbour's. At the screen borders the neighbour is the rear plane (its ID and depth).

Two choices GBATEK leaves open, made here:
- The outline is the geometric one: a span's first and last pixel, plus the pixels the row
  above or below does not cover. Shallow edges therefore run several pixels along a row.
- The edge colour replaces the RGB and keeps the pixel's alpha.

Neither shows at the opaque outlines of Diamond's overworld, the only title in the survey that
uses edge marking (1499 frames).

**Fog (M8).** GBATEK's density table:
- 32 boundaries at FOG_OFFSET + FOG_STEP·(n+1), compared with depth >> 9, where FOG_STEP = 400h >> DISP3DCNT.8-11.
- Linear between boundaries; 127 counts as 128.
- The alpha-only mode, and the first region's fog alpha of 31.
- The fog flag comes from the rear plane, is replaced by opaque polygons and is ANDed by translucent ones.

The gx3d test ROM's fog page was checked value by value against GBATEK. No commercial title in the survey sets a fog flag.

**Polygon size (M8).** GBATEK "Polygon Size" draws two classes:
- Small, with lower and right edges excluded: opaque polygons without edge marking and AA, and translucent ones with alpha blending off.
- Full size, everything else.

GBATEK does not say which pixels the extra edges are. The choice below is **Pear's reading,
with no hardware reference.** Every pinned hash of a title that uses AA or translucent polygons
depends on it: NSMB, Diamond, Layton, JFA, and Dialga's title. All of it is in `span`
(`pear-core/src/gpu3d/render.rs`):
- Small is the plain fill: pixel centres inside [left, right), rows whose centre lies between the top and bottom vertex.
- Full adds the bottom vertex's row, sampled on that vertex line itself, so a quad gains its last row and a pointed tip gains its tip pixel.
- Full also adds the pixel that each sloped right edge passes through.
- Vertical right edges stay excluded in both classes, as GBATEK says.

gx3d pages 6 and 7 show the same scene small and full. Full size re-pinned 18 commercial shots
after review. In Diamond's tiled rooms, a tile's new bottom row overlaps the next tile's top row,
and the polygon drawn first keeps it (depth-less): GBATEK's "connected polygons" case.

**Anti-aliasing (M8). Approximation (no hardware reference).** GBATEK says only this much:
- AA (DISP3DCNT.4) makes the edge pixels of opaque polygons translucent.
- Interiors and translucent polygons are untouched.
- It "accidently" makes edge-marked edges translucent too.

The coverage model is Pear's own, derived from each edge's slope, and lives in one function, `aa_coverage` (`pear-core/src/gpu3d/render.rs`); its reach, `aa_reach`, sits beside it:
- For an edge A→B of (dx, dy), take the pixel centre's signed distance inside the polygon, measured along the edge's minor axis: s = cross(B−A, P−A) / (|dx|+|dy|).
- The edge's half-plane then covers about 0.5 + s of the pixel. This is the L1 form: exact for horizontal and vertical edges, an approximation between them.
- A pixel's coverage is the least over the two edges that bound its row and the polygon's bounding box, scaled to 0-31.
  - The bounding edges are the left and right crossings the fill uses. Using every edge would let a concave polygon's reflex corner cut into it: NSMB's world map has such quads.
  - The bounding box's top and bottom are the polygon's flat edges there, which are never row crossings. A full-size polygon's bottom row has pixel centres half a pixel past its flat bottom edge, so they get no coverage, and an axis-aligned AA quad looks as it does at small size. The box also stops pixels round a corner taking coverage from an edge's extended line; gx3d's square had one such stray pixel.
  - An edge on the screen's right or bottom border (x 255, y 191) is where clipping cut the polygon, not one of its edges, so it is not anti-aliased. Without this, Dialga's body lost the screen's last row. The top and left borders cover their pixels anyway.

Swapping the model means changing those two functions only. How the coverage is applied:
- Only outline pixels of opaque, filled polygons get a coverage. Wire-frames and lines are not anti-aliased yet: GBATEK's "dirty lines" and invisible 1-dot polygons are not modelled.
- On an AA polygon a row visits every pixel the model reaches past its two crossings, 0.5·(|dx|+|dy|)/|dy|. Polygons sharing an edge therefore both reach its pixels.
- Those extra pixels extrapolate the polygon's attributes, so a texture runs on as it would and its transparent texels stay undrawn. Clamping to the edge texel instead smeared streaks along NSMB's shallow leaf edges.
- An edge pixel records its coverage and the colour it covers. Its "below" is the nearest opaque pixel behind it: the rear plane, or a polygon drawn later that fails the depth test there (also one whose own coverage there rounds to 0).
- A translucent pixel drawn over an edge pixel blends into its below as well, because it lies in front of both.
- After edge marking and fog, each edge pixel mixes with its below by coverage, colour and alpha alike, as translucency mixes. So shared edges show no seam, and an edge over a transparent rear plane becomes translucent to the 2D layers.
- Edge-marked pixels go through the same mix, at a fixed coverage of 16 (`aa_marked_coverage`). This is GBATEK's literal "alpha=16 or so": uniform, so no outline fades out on a shallow slope. With AA on, every outline pixel of an edge-marked polygon keeps its below for this.
  - Two readings, no hardware reference. The other is the pixel's own coverage, one line away in `aa_marked_coverage`. It made Diamond's room outlines vanish on slopes; the fixed 16 was chosen in review (2026-10-07).
  - A comparison against a real DS or DS Lite would settle it.

gx3d page 5 has three subjects: an opaque triangle, a translucent one (not anti-aliased), and a square of two triangles whose shared diagonal must show no seam. Every pinned hash of a title that enables AA depends on this model: NSMB, Diamond, Layton, Dual Strike and JFA.

**Translucency (M8).** Checked against GBATEK "Alpha-Blending (Polygon vs FrameBuffer)"; no renderer change was needed.
- **Blend:** (poly·(a+1) + fb·(31−a))/32 per channel; the framebuffer alpha becomes max(poly, fb).
- **Bypasses:** the polygon overwrites with its own RGBA when blending is off (DISP3DCNT.3), when the pixel is opaque, or when the framebuffer alpha is 0 (a transparent rear plane).
- **Never drawn:** alpha-0 texels, and pixels already holding a translucent pixel of the same polygon ID.
- **Depth:** a translucent pixel sets depth only when POLYGON_ATTR.11 is set, and its fog flag is ANDed in.
- **Polygon size:** with blending off, translucent polygons are drawn small.

gx3d checks each rule on its own page:
- page 2: the ID rule, with blending on;
- page 8: depth updates over a transparent rear plane. The overlap blend measures (117,134,0) on screen, from 6-bit (29,33,0), as the formula predicts;
- page 9: blending off, overwritten and small.

GBATEK does not give auto-sort's key. Pear sorts translucent polygons by their bottom vertex, then their top one, unless SWAP_BUFFERS.0 asks for manual order. Opaque polygons are always sorted the same way. That key is an assumption, with no hardware reference.

**Toon and highlight (M8).** Checked against GBATEK "Texture Blending"; no renderer change was needed.
- The vertex red (5 bits) indexes TOON_TABLE.
- Toon: ((Tt+1)·(Ts+1)−1)/64.
- Highlight: the same plus Ts, saturating at 63.
- Untextured polygons count as a white texel.
- Alpha: ((At+1)·(Av+1)−1)/64.

gx3d checks every value:
- pages 3-4: untextured, at half and full intensity;
- pages 10-11: a banded direct-colour texture, top quad at toon entry 31 (white 16), bottom quad at entry 16 (yellow 16). The on-screen bands match the formulas exactly: toon 134/93/44/0, highlight 255/223/182/134, blue 0 on the yellow quad.

**Display capture of 3D (M8).** DISPCAPCNT.24 (source A = the 3D picture alone) captures the 3D layer's line, so effects built on it work: motion blur, and 3D on both screens. Until M8 this was a stub that captured nothing.
- The 18-bit picture is stored 15-bit, as GBATEK says.
- A pixel's alpha bit is set unless it is totally transparent.
- gx3d page 12 captures page 0's edge-marked scene and page 10's toon strip into VRAM B and shows them through VRAM display mode. The capture is A+B at EVA 16 / EVB 0, so a pixel without its alpha bit captures black. The scene is pixel-identical to page 0. The strip's 6-bit 33/22/11/0 show 134/93/44/0, which is the truncation to 15-bit (rounding would give 142 and 52). The grey rear plane has alpha 0 and captures black (the alpha-bit rule). The old stub gives a black screen.

### Remaining rasterizer deviations (M8 exit)

Known, and none of them shows in a pinned checkpoint:
- **Edge and fill rules.** Pear samples pixel centres with floating-point edge crossings. The hardware's fixed-point edge stepping is not modelled. Which pixels a full-size polygon's extra edges cover is Pear's reading (Polygon size, above).
- **Interpolation precision.** Depth, colour and texture coordinates are interpolated perspective-correct in f64. The hardware's reduced-precision w (and its linear interpolation of near-constant-w polygons) may differ by a step in colour or a texel at the edge.
- **Anti-aliasing coverage.** An approximation (above). Wire-frames, lines and 1-dot polygons are not anti-aliased: GBATEK's "dirty lines" and invisible 1-dot polygons are not reproduced.
- **Translucent auto-sort key.** An assumption (above).
- **Rear-plane bitmap** (DISP3DCNT.14, the clear image from texture slots 2-3). Implemented, but no test page or title in the survey uses it.
- **Timing.** The picture is drawn whole at line 214 for the next frame. Per-line rendering, the 48-line buffer and its underflow (RDLINES fixed at 46) are not modelled, so a game cannot overload the rasterizer.
- **Mario Kart DS and Metroid Prime Hunters** are not checked: no dumps yet. Their exits stay open.

**Timing-sensitive checkpoints.** Before M7 every command was taken at once and GXSTAT always
read idle. Now that the engine really runs, games see a busy flag, a filling FIFO and a halt
after each swap, so their frame timing changed. NSMB's Whack-a-Monty (nsmb-save) now scores 56
where it scored 55: the same scripted taps meet the moles at different moments. The save path is
still proven, because 56 is read back after the reboot. Input-driven gameplay checkpoints are
timing-sensitive by nature. When a later timing fix moves one, the review question is "is the
new frame still correct?", not "did it match?".

### Wifi hardware (M5)

`pear-core/src/wifi.rs`, from GBATEK "DS Wifi I/O Map", "DS Wifi Baseband Chip (BB)", "DS Wifi
RF Chip" and "DS Wifi Unused Registers": the ARM7's 04800000h-0480FFFFh region with its mirrors,
the register file with each port's writable bits and reset value, W_ID 1440h (original DS), the
8K wifi RAM (with the W_RXBUF_RD_DATA / W_TXBUF_WR_DATA ports), W_RANDOM (GBATEK's 11-bit
generator, latched per read), W_US_COUNT (1 MHz while W_US_COUNTCNT and W_POWER_US allow),
W_IF/W_IE with the ARM7 IRQ 24, the power-state registers, the BB serial port (the MM3155's
69h registers: chip ID 6Dh, its read-only and R/W ranges) and the RF serial port (type 2, 18-bit
registers that read back). 8-bit writes are ignored, unlisted ports read FFFFh. Nothing is ever
sent or received; beacons, multiplay, the compare IRQs and POWCNT2 gating are not modelled.

Before it the region read zero, the SDK's wifi driver failed its register checks and Pokémon
Diamond's main menu, which starts the driver when a save exists, said "A communication error
has occurred". With it the main menu reads the save. The driver's longer start-up moves three
stand-in checkpoints one frame later, bit-identical pictures (Days of Ruin title, Dual Strike
intro: 600 -> 601; Ecclesia intro cutscene: 1800 -> 1801).

### Empty GBA slot (M5)

GBATEK "DS Memory Control - Cartridges and Main RAM": with no cartridge the ROM region
(08000000h-09FFFFFFh) reads increasing halfwords Addr/2, ORed with FE08h at the 10-cycle first
access time and FFFFh at 18 cycles (EXMEMCNT bits 2-3 of the reading CPU), the SRAM region
(0A000000h-0AFFFFFFh) FFh; the CPU that EXMEMCNT.7 does not select reads zeros. It used to read
zeros for both.

### Touch screen calibration

The synthesized firmware stores the calibration points as `adc = scr * 16`. GBATEK's conversion
(`scr = (adc - adc1) * (scr2 - scr1) / (adc2 - adc1) + (scr1 - 1)`) takes the stored screen
points as 1-based, so the TSC model answers `adc = (pixel + 1) * 16` and a program using
GBATEK's formula reads back the exact pixel. libnds's conversion does not subtract the 1, so
libnds programs see pixel + 1 (as they would on hardware with these calibration values).

### HLE BIOS

Every SWI is serviced in Rust (`pear-core/src/bios/mod.rs`) from GBATEK "BIOS Functions"; the
BIOS images hold only exception vectors, the IRQ dispatcher (to the handler at [DTCM+3FFCh] /
[380FFFCh]) and a callback return stub (`bios/image.rs`, our own code). Known differences:
- **Timing**: SWIs take no time beyond their memory accesses, except WaitByLoop (4 ARM7 / 8 ARM9
  cycles per iteration), CpuSet/CpuFastSet/decompression (2 cycles per unit).
- **Invalid SWI numbers** and **Div by zero** take the real SWI exception, which spins at the
  vector (hardware jumps to 0 / loops forever).
- **IntrWait on the ARM9** keeps GBATEK's bug: the first pass always waits for one interrupt.
- **Sleep** and **CustomHalt C0h** halt like Halt (no sleep mode yet). **GetBootProcs** returns 0.
- **GetSineTable** is SIN(i*90/64 deg)*8000h truncated, **GetPitchTable** (2^(i/768)-1)*10000h
  rounded (matches GBATEK's end value FF8Ah). **GetVolumeTable** is derived from how SDK sound
  drivers use it, see "GetVolumeTable" under Sound (M6). A hardware capture of the three tables
  would settle them; the ARM7-only SWIs are not covered by a test ROM yet.
- **ReadByCallback decompressors** run the game's callbacks in the caller's mode and stack
  (hardware: the BIOS's own); registers r1-r14 are restored on return.

### ARM7TDMI SingleStepTests

`pear-test/tests/singlestep.rs`, pear-arm in ARMv4T mode. Checked per test: every register in
every bank, CPSR, the five SPSRs, the pipeline, and every bus transaction in order (kind, size,
address, data, N/S). Full run (`PEAR_SST_FULL=1`): 2,250,000 tests; **2,115,919 checked, 100%**.

Not checked against the suite, by static rules on the encoding and initial mode (the run asserts
the exact counts):
- **134,081 UNPREDICTABLE encodings** (ARM ARM, ARMv4T), which the suite records as its generator
  (NanoBoyAdvance) happens to behave: R15 as an operand of MUL/MLA (10,082), MULL/MLAL (11,445)
  or SWP (8,900), or in a register-shifted ALU operand (15,598); MULL RdHi == RdLo (2,632); Rn =
  R15 with writeback (LDR/STR 4,795, LDRH family 4,797); Rm = R15 (LDR/STR 2,987, LDRH family
  3,024); writeback with Rn == Rd on loads (2,045 + 3,181); LDM/STM with Rn = R15 (3,203), with S
  in User/System mode (8,916), user-bank transfer with writeback (5,532); MRS Rd = R15 (3,157);
  SPSR access in User/System mode (MRS 8,832, MSR 18,996); MSR from R15 (1,980), to an invalid
  mode (7,457) or changing T (987); ALU with S and Rd = R15 in User/System mode (5,535).
- **26,998 misaligned writes to R15**: the suite keeps the written low bits in R15; GBATEK
  ("Mis-aligned PC/R15") says R15 is always forcibly aligned. Pear follows GBATEK, and these tests
  pass on everything else (the harness accepts a difference only in those low bits).
- **50,000 Thumb B<cond> with cond 1110** (`thumb_undefined_bcc`): the suite branches; GBATEK
  ("E: Undefined") and the ARM ARM make it an Undefined instruction. Checked as that: Undefined
  mode, LR_und, SPSR_und, ARM state, I set, refill from 04h.

Either documented behaviour would be settled by a hardware capture; none is known.

## Cartridges

### Secure area

Direct boot cannot decrypt a KEY1-encrypted secure area: the key table comes from the ARM7 BIOS,
which Pear never uses. `pear-core/src/cart/header.rs` classifies the first 2K at the ARM9 ROM
offset (only when that offset is in 4000h..7FFFh; GBATEK "DS Cartridge Secure Area"):

| First 8 bytes / 2K | Class | Boot |
|---|---|---|
| ARM9 offset >= 8000h | None | as is |
| `encryObj` | Decrypted | ID replaced by E7FFDEFFh x2, as the BIOS does |
| E7FFDEFFh x2 | DecryptedDestroyed | as is |
| 2K of zero (devkit) | Blank | 2K replaced by E7FFDEFFh, as the BIOS does on an ID mismatch |
| anything else, homebrew (game code empty or `####`, or maker code 0) | Homebrew | as is (what a flash-cart loader does) |
| anything else | Encrypted | **refused** with a message |

The Homebrew row is a heuristic, not documented hardware behaviour: an unencrypted commercial
cartridge without an ID would be misread as Encrypted (none is known). Commercial dumps whose
secure area is still encrypted are logged in Titles below as they are found.

### DSi

DSi-only cartridges (unit code 03h) are refused. DSi-enhanced cartridges (02h) run in DS mode.

## Titles

Read only from `PEAR_ROMS`; sha1 from `roms/MANIFEST.txt`. Checkpoints (both screens,
sha1-checked) in `tests/compat.toml`, run by `pear-test/tests/compat.rs`, pinned after the
contact sheets of them were reviewed. Every pinned frame is a settled one (no fade or
typewriter mid-way) where the game has one, so a harmless timing change does not move it; the
Mario Kart DS race and Metroid Prime Hunters play shots are moving frames.

### The brief's titles

Four of the planned six arrived on 2026-10-07. The first Phoenix
Wright: Ace Attorney was not in the set, so **Justice for All stands in for it** at the Phoenix
Wright exits (M3, M4 touch, M5 saves): same engine, the next game. The other
three followed on 2026-10-08: Mario Kart DS and Metroid Prime Hunters (the M7/M8 3D exits, checked in
M9) and the first Phoenix Wright (a light checkpoint beside JFA's). All three are decrypted
dumps (`DecryptedDestroyed`, header CRC ok) and boot.

Each title has its own section under "Per game (M9)" below, the stand-ins after the brief's.

### Saves (M5)

Each brief title's save chip is written by the game, the console is switched off, and a fresh
boot gets the chip's contents back the way the frontend restores a `.sav` (`reboot_at` in
tests/compat.toml; frame numbers keep counting across the reboot).

| Title | Chip as Pear sees it | Evidence |
|---|---|---|
| Pokémon Diamond | 3-byte address (FLASH class, a 1M image) | `diamond-save` (`tests/inputs/diamond-save.toml`): the new-game intro, the trainer named "A", SAVE from the start menu in Twinleaf Town ("Saving a lot of data..."); reboot at frame 14036; the main menu shows CONTINUE, PLAYER A, BADGES 0 (frame 15290, all 2D); Continue, the start menu again (15832). The overworld behind the menus is 3D, so the two in-game shots are pending M7 |
| New Super Mario Bros. | 2-byte address (a 64K image) | `nsmb-save` (`tests/inputs/nsmb-save.toml`): Minigames, 1 Player, Whack-a-Monty; its high-score table is all zeros (frame 1016); taps sweep the 20 holes until the round ends with 55 points, which enter the table (3500); Quit; reboot at 4200; the same table reads 55 (5216). All 2D |
| Justice for All | 2-byte address; read at boot (status, then 03h 0000h) | **persists (M7)**: `jfa-save` plays Episode 1 (blind, with M7's visible buttons) to the first save the game offers at "To be continued." (SAVE: Yes; 0xB748 bytes written by frame 79574), powers off at 80000, and after the reboot the title offers Continue, which resumes in Defendant Lobby No. 1. There is no save menu in court or in the office before that (START and SELECT open none) |

Mario Kart DS, Metroid Prime Hunters and the first Phoenix Wright all read with a 3-byte address
(the 128K EEPROM / FLASH class, a 1M image), and each save persists across a reboot (M9:
`mkds-save`, `mph-save`, `pw1-save`; see their sections under "Per game").

Sizes: the address width settles the image at 0.5K, 64K or 1M, so Diamond's 512K FLASH is saved
as a 1M image. Restoring a `.sav` of any standard size (0.5K, 8K, 32K, 64K, 128K, 256K, 512K,
1M, 8M) fixes the chip at that size. Exact sizes within a class are not detected. A save-type table
keyed on the game code would settle them, but no published per-game list under a reusable
licence was found (docs/CLEAN-ROOM.md, "Declined for want of a clean source"), so v0.1.0 ships
the heuristic: a FLASH game's `.sav` is 1M even when its chip is smaller. Pear itself reads such a
file back correctly; another tool or a flash cart may want it trimmed to the chip's real size.

### 3D layer use (survey before M7)

Frames in which each title issues geometry commands while Engine A's BG0 is in 3D mode and
displayed, over the frames its checkpoints run (an upper bound: a frame that only swaps buffers
or loads matrices counts too; M7 gives the exact picture). Every pinned shot inside a span is
`pending = "M7: 3D BG0"` and is re-reviewed at the M7 exit.

| Title | Frames with 3D | What is drawn there, as far as known |
|---|---|---|
| Justice for All | 210-1430, then every frame from 4353 | the title's touch prompt; in play the touch buttons (answers, next-statement arrow, evidence icons) |
| Edgeworth | 17-1500 (every frame) | not identified |
| Pokémon Diamond | 605-843 | the title's bottom screen |
| NSMB | 247-960 | title and menus: not identified; the levels are 3D |
| Layton | 512-900 | the title: not identified |
| Days of Ruin | 624-813, 1223-1450 | the battle map |
| Dual Strike | 612-1120 | not identified |
| Ecclesia | 103-568 | the intro: not identified |

At M7 every pending shot was re-reviewed (contact sheet `contact-m7.png`) and
re-pinned, with one exception: Pokémon Diamond's title stays `pending = "M8: ..."`. Dialga is
recognizable there, but its edges are jagged and speckled blue, which M8 checks against
GBATEK's rules (texture format, alpha, toon/highlight, AA). Edgeworth's two shots did not
change. The game keeps BG0 in 3D mode and sends matrix, light and attribute commands every
frame, but no vertices, so its transparent clear plane shows the 2D picture as before. New at
M7:
- `nsmb-play`: the opening cutscene, the World 1 map, the start of 1-1, and the first Goomba;
- Diamond's overworld (`diamond-save` overworld-room, the player's room in Twinleaf Town).

## Per game (M9)

One section per title: its status (the launcher's word, as `scripts/site-data.py` publishes it),
what has been played, its checkpoints in `tests/compat.toml` (name and frame), its save chip, and
what is known to differ. **No title has a per-game hack**: every one runs on the same core with
no game-code switch. Frame numbers below are the checkpoints'; a run starts from power-on with
Pear's synthesized firmware (nickname "Pear"). The desktop keeps what a game writes to the
firmware FLASH between sessions (`firmware.bin`, M9 step 4); the mobile apps boot the default
firmware each session (a post-v1.0 candidate).

The stand-ins are the interim exit titles (2026-10-07) used before the planned
titles arrived, kept as extra entries; their first checkpoints were reviewed at a74c643, the
deeper ones at 0168823.

### Phoenix Wright: Ace Attorney: Justice for All (USA)

A2GE, sha1 51ee2dde4adbd112e17780b4e5c8637ce5383418. **In-game.** The brief's Phoenix Wright
exits (M3, M4 touch, M5 saves) were met on it while the first game was missing.
- `jfa` (`jfa.toml`): the title (600; it takes a touch only on its lower half, (128,150)), then
  Episode 1's opening dream: dialogue boxes, the translucent text window, sprite and BG art
  (dream-dialogue 2190, dream-judge 3000).
- `jfa-touch` (`jfa-touch.toml`, no buttons, the M4 exit): through the dream, the lobby and into
  court; the judge's first choice answered (trial-choice 19990); Gumshoe's cross-examination with
  Press, "Hold it!" (43000); the Court Record opened (44290) and closed with Back (44690). The run
  takes about 4 minutes.
- `jfa-save` (`jfa-save.toml`): Episode 1 played to the first save the game offers ("To be
  continued.", SAVE: Yes; save-prompt 79097), powered off at 80000; after the reboot the title
  offers Continue (80900), which resumes in Defendant Lobby No. 1 (81498).
- Save chip: 2-byte address (a 64K image), read at boot. Persists (M7).
- 3D: the touch buttons (the title's prompt, a choice's answers, the next-statement arrow, the
  evidence icons) are drawn on 3D BG0; visible since M7.
- Episode 1 was played to its end by mouse for v0.1.0 ("all passed"). Not scripted: presenting
  evidence.

### Phoenix Wright: Ace Attorney (USA)

AGYE, sha1 0631d0cd418ac4f1cbc387a85303c8ad8b104d58. **In-game.** Supplied 2026-10-08; a light
checkpoint beside JFA's (same engine).
- `pw1-touch` (`pw1-touch.toml`, no buttons): the title with New Game (600), Episode 1 "The First
  Turnabout" (900), the judge's "This is your first trial, is it not?" (12020); text taps whose
  point moves so each choice lands on its answer (the defendant, Larry Butz: "Correct."; the
  victim, Cindy Stone; the cause, a blunt object) to "You've answered all my questions" (19520),
  Payne's opening, Butz on the stand (25100) and his first choice (28000).
- `pw1-save` (`pw1-save.toml`, touches only): Episode 1 played to its end. Three
  cross-examinations won by presenting evidence (the Autopsy Report on "It was 1:00 PM", the
  Blackout Record on "probably coming from the television", the Thinker on "the murder weapon"),
  "Try sounding the clock", the Passport for the slow clock, the verdict, the Thinker for Mia;
  "Save cleared stage data up to this point?" Yes (save-prompt 100000); power-off at 101500; the
  title offers Continue (102250); LOAD reads "Turnabout Sisters, Day 1 - Investigation" (103300);
  From chapter start, Episode 2 begins (104300). No penalties on the way.
- Save chip: 3-byte address (the 128K EEPROM / FLASH class, a 1M image). Persists (M9).
- START did nothing in court (tried during the judge's questions), although the save prompt says
  "Press START at anytime during the game to save your data"; not checked outside court. The
  end-of-episode save works.

### Pokémon Diamond Version (USA) (Rev 5)

ADAE, sha1 a46233d8b79a69ea87aa295a0efad5237d02841e. **In-game.**
- `diamond` (`diamond.toml`): the title (720; its bottom screen is 3D BG0), then with no save
  straight into the new-game intro: Professor Rowan's dialogue (1800), his advice menu (2400),
  the Touch Screen page (2745). It hung on its title until GXSTAT read an idle geometry engine
  (System).
- `diamond-save` (`diamond-save.toml`): the trainer named "A", the player's room in Twinleaf Town
  (overworld-room 10650, 3D with edge marking), SAVE from the start menu ("Saving a lot of
  data...", 11000); reboot at 14036; the main menu shows CONTINUE, PLAYER A, BADGES 0 (15290);
  Continue, the start menu again (15832).
- Save chip: 3-byte address (FLASH class; its 512K FLASH is kept as a 1M image). Persists (M5).
- 3D: the title's Dialga and the overworld (edge marking, M8). The overworld room may still be
  compared against a real DS (AA model).

### New Super Mario Bros. (USA, Australia)

A2DE, sha1 a22713711b5cd58dfbafc9688dadea66c59888ce. **In-game.**
- `nsmb` (`nsmb.toml`): "Select a Game" (300), A to the file select (960).
- `nsmb-save` (`nsmb-save.toml`): Minigames, 1 Player, Whack-a-Monty; its high-score table all
  zeros (1016); taps sweep the 20 holes until the round ends with 55 points, which enter the
  table (3500); Quit; reboot at 4200; the table reads 55 (5216). All 2D.
- `nsmb-play` (`nsmb-play.toml`): file 1, the opening cutscene with 3D Mario by the castle
  (2250), the World 1 map in 3D (4100), the start of 1-1 (5040), walking right to the first
  Goomba (5190).
- Save chip: 2-byte address (a 64K image). Persists (M5).
- Speed: NSMB 1-1 is the heaviest bench row on the A18 Pro (PROGRESS).

### Professor Layton and the Curious Village (USA, Australia)

A5FE, sha1 dd2841e98b0301831c617e401d8400f7adc394b0. **In-game.**
- `layton` (no input): the LEVEL-5 logo (300), the title screen (900).
- `layton-play` (`layton-play.toml`): a new game by touch (New Game, a handwritten name, then
  taps) through the opening movie (3000), the drive (6000; drawn partly with 3D, DISP3DCNT
  0019h, AA on), the first dialogue (10000) to Puzzle 001 (11400). The M8 exit for Layton.
- Save chip: not checked.

### Mario Kart DS (USA, Australia) (En,Fr,De,Es,It)

AMCE, sha1 691e00d9a5dd80b04f80cc7559503e8b06848785. **In-game.** The brief's M7/M8 3D exit,
supplied 2026-10-08 and checked in M9.
- `mkds-race` (`mkds-race.toml`): the menu (600; on a first run the firmware nickname "Pear" is
  confirmed and no emblem made), Grand Prix, 50cc, character select with the 3D turntable
  (1600), the B Dasher, the Mushroom Cup; Figure-8 Circuit's intro flyover (2400), the countdown
  (3200), then A held: racing in 5th with the standings and the course map on the bottom screen
  (3600), 7th by the wall and the Bullet Bill banner (3900). The race shots are moving frames,
  so a timing change moves them.
- `mkds-save` (`mkds-save.toml`): the first-run setup (the nickname confirmed twice, no emblem),
  which the game saves (menu-after-setup 1100); power-off at 1200; the menu again (1800), and A
  goes straight to Select Mode (2000), where a fresh chip asks for the nickname.
- Save chip: 3-byte address (the 128K EEPROM / FLASH class, a 1M image). Persists (M9).
- Unverified against hardware, no change made: the empty item box's interior is solid black,
  and during the intro the bottom screen shows a dark close-up of the track.
- On the v1.0 hand-play list: Nintendo WFC settings changed, quit, reopened (the firmware
  file).

### Metroid Prime Hunters (USA, Australia)

AMHE, sha1 90164d1ac127ee5f9815ea4ae7de798c7b5fc629. **In-game.** The brief's M7/M8 3D exit,
supplied 2026-10-08 and checked in M9.
- `mph-play` (`mph-play.toml`): the title (2100), START and taps through the attract video to
  "touch to start" (2500), Adventure Mode, file A created and opened, the briefing skipped, the
  cockpit over Celestial Archives (6100); A lands the ship (a tap or a swipe on LAND SHIP does
  nothing), START skips the landing, Samus in 3D beside the ship (7540); UP walks into the first
  room with the visor HUD (8220), the scan visor tutorial's OK, a stylus drag to look and L
  fires, with its muzzle flash (8404). The play shots are moving frames.
- `mph-save` (`mph-save.toml`): file A created and written to the card at once ("Saving to the
  game card"; file-created 3400); power-off at 3600; the same path again to the file select,
  where file A is listed (6550), and opened into its briefing (7300). Moving frames.
- Save chip: 3-byte address (a 1M image). Persists (M9).

### Ace Attorney Investigations: Miles Edgeworth (USA)

C32E, sha1 740105dd2f9719d88b73053bc1638681e6ae9042. **Menus.** A stand-in (M3, cart bus).
- `edgeworth` (`edgeworth.toml`): the title screen and "New Game" (600), the Episode 1 select
  (1500). It needed the SOUNDxCNT busy bit (System).
- 3D: BG0 stays in 3D mode with matrix, light and attribute commands every frame but no
  vertices, so the transparent clear plane shows the 2D picture.
- Save chip: not checked.

### Advance Wars: Days of Ruin (USA) (En,Fr,Es)

YW2E, sha1 d7ac135e1144729839881dae29a1184c88ed6b2c. **In-game.** A stand-in (M3, cart bus).
- `days-of-ruin` (`start-a-touch.toml`): the logo and "TOUCH TO START" (601), then mode select,
  map list, CO select and rules into a Free Battle (1450). The battle map is Engine A BG0 in 3D
  mode on the bottom screen (since M7).
- A bench row (the DoR map).
- Save chip: not checked.

### Advance Wars: Dual Strike (USA, Australia)

AWRE, sha1 5a8d22d41caa2c0ff41fb4a2b885a6be607e22d9. **Menus.** A stand-in (M3, cart bus).
- `dual-strike` (`start-a-touch.toml`): the intro story panels with SKIP (601), the title, mode
  select and the campaign's story scenes (1450).
- Save chip: not checked.

### Akumajou Dracula: Ubawareta Kokuin (Japan) (Order of Ecclesia)

YR9J, sha1 33af5d6dc9fc2bb1c890d63d2e11cb959055748b. **Boots.** A stand-in (M3, cart bus).
- `ecclesia` (no input): the intro cutscene (900), still playing at 1801 (character art on the
  bottom screen).
- With START at 600 it reaches a static screen that is not yet understood (no input script).
- Save chip: its save-header write sends data from the command's own function, which once fooled
  the address-width detection ("data load failed"); fixed, writes use the width reads showed.
