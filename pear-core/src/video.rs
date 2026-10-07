//! Display output, minimal until the 2D engines arrive (M3): display off and forced blank (white),
//! Engine A's VRAM display mode (a 256x192 direct-colour bitmap from VRAM bank A-D in its LCDC
//! position), the POWCNT1 display swap, and in graphics mode the text BGs only (regular tiled
//! BGs, 16- or 256-colour, scrolled, by priority over the backdrop; no OBJs, windows, effects,
//! extended palettes or affine / bitmap BGs). The whole frame is drawn at once at VBlank.
//!
//! Sources: GBATEK "DS Video BG Modes / Control" (DISPCNT, BGxCNT), "LCD VRAM BG Screen Data
//! Format (BG Map)", "LCD VRAM Character Data", "DS Power Control" (POWCNT1).

use crate::mem::rd16;
use crate::nds::{SCREEN_H, SCREEN_W};
use crate::system::System;
use crate::vram::Region;

/// BGR555 to 0x00RRGGBB, each 5-bit channel widened as (c << 3) | (c >> 2).
#[inline]
pub fn bgr555_to_rgb(c: u16) -> u32 {
    let w = |v: u16| {
        let v = (v & 31) as u32;
        (v << 3) | (v >> 2)
    };
    w(c) << 16 | w(c >> 5) << 8 | w(c >> 10)
}

const WHITE: u32 = 0x00FF_FFFF;

/// One engine's picture into `out` (256x192).
fn engine(sys: &System, engine_b: bool, out: &mut [u32]) {
    let base = if engine_b { 0x1000 } else { 0 };
    let dispcnt = sys.io9.store16(base) as u32 | (sys.io9.store16(base + 2) as u32) << 16;
    let mode = (dispcnt >> 16) & 3;
    if dispcnt & 0x80 != 0 {
        out.fill(WHITE); // forced blank
        return;
    }
    match (mode, engine_b) {
        (0, _) => out.fill(WHITE),
        (1, _) => graphics(sys, engine_b, dispcnt, out),
        (2, false) => {
            let bank = ((dispcnt >> 18) & 3) as usize;
            let vram = &sys.vram.data[crate::vram::BANKS[bank].0..];
            for (i, px) in out.iter_mut().enumerate() {
                *px = bgr555_to_rgb(rd16(vram, i * 2));
            }
        }
        // Graphics display (M3) and main memory display (M2/M3).
        _ => out.fill(0),
    }
}

/// Graphics display: the backdrop, then the enabled text BGs from lowest to highest priority.
fn graphics(sys: &System, engine_b: bool, dispcnt: u32, out: &mut [u32]) {
    let io = if engine_b { 0x1000 } else { 0 };
    let pal = if engine_b { 0x400 } else { 0 };
    let backdrop = bgr555_to_rgb(rd16(&sys.mem.palette, pal));
    out.fill(backdrop);
    let bg_mode = dispcnt & 7;
    let mut layers: Vec<(u16, usize)> = (0..4)
        .filter(|&n| dispcnt & (0x100 << n) != 0)
        // Text BGs: BG0-1 always (BG0 is 3D on Engine A when DISPCNT.3), BG2 in modes 0-1, BG3 in mode 0.
        .filter(|&n| match n {
            0 => engine_b || dispcnt & 8 == 0,
            1 => true,
            2 => bg_mode <= 1,
            _ => bg_mode == 0,
        })
        .map(|n| (sys.io9.store16(io + 8 + 2 * n as u32) & 3, n))
        .collect();
    // Draw back to front: higher priority value first, then higher BG number first.
    layers.sort_by(|a, b| b.cmp(a));
    for (_, n) in layers {
        text_bg(sys, engine_b, dispcnt, n, out);
    }
}

/// One regular (text) BG over `out`; colour 0 is transparent.
fn text_bg(sys: &System, engine_b: bool, dispcnt: u32, n: usize, out: &mut [u32]) {
    let io = if engine_b { 0x1000 } else { 0 };
    let region = if engine_b { Region::BgB } else { Region::BgA };
    let pal = if engine_b { 0x400 } else { 0 };
    let cnt = sys.io9.store16(io + 8 + 2 * n as u32) as usize;
    let hofs = (sys.io9.store16(io + 0x10 + 4 * n as u32) & 0x1FF) as usize;
    let vofs = (sys.io9.store16(io + 0x12 + 4 * n as u32) & 0x1FF) as usize;
    // Engine A adds DISPCNT's 64K character / screen base steps.
    let (char_extra, screen_extra) =
        if engine_b { (0, 0) } else { ((((dispcnt >> 24) & 7) as usize) << 16, (((dispcnt >> 27) & 7) as usize) << 16) };
    let char_base = ((cnt >> 2) & 0xF) * 0x4000 + char_extra;
    let screen_base = ((cnt >> 8) & 0x1F) * 0x800 + screen_extra;
    let colors256 = cnt & 0x80 != 0;
    let (w, h) = match cnt >> 14 {
        0 => (256, 256),
        1 => (512, 256),
        2 => (256, 512),
        _ => (512, 512),
    };
    for y in 0..SCREEN_H {
        let by = (y + vofs) % h;
        for x in 0..SCREEN_W {
            let bx = (x + hofs) % w;
            // 32x32-tile screen blocks, laid out left-right then top-bottom.
            let block = (bx / 256) + (by / 256) * (w / 256);
            let entry_off = screen_base + block * 0x800 + ((by % 256) / 8 * 32 + (bx % 256) / 8) * 2;
            let e = sys.vram.read16(region, entry_off) as usize;
            let tile = e & 0x3FF;
            let mut px = bx % 8;
            let mut py = by % 8;
            if e & 0x400 != 0 {
                px = 7 - px;
            }
            if e & 0x800 != 0 {
                py = 7 - py;
            }
            let index = if colors256 {
                sys.vram.read8(region, char_base + tile * 64 + py * 8 + px) as usize
            } else {
                let b = sys.vram.read8(region, char_base + tile * 32 + py * 4 + px / 2);
                let c = if px & 1 != 0 { b >> 4 } else { b & 0xF } as usize;
                if c == 0 { 0 } else { (e >> 12) * 16 + c }
            };
            if index != 0 {
                out[y * SCREEN_W + x] = bgr555_to_rgb(rd16(&sys.mem.palette, pal + index * 2));
            }
        }
    }
}

/// Compose both screens for the frame that just finished.
pub fn render(sys: &System, top: &mut [u32], bottom: &mut [u32]) {
    debug_assert_eq!(top.len(), SCREEN_W * SCREEN_H);
    // POWCNT1.15: 1 = Engine A on the upper screen.
    let a_top = sys.io9.store16(0x304) & 0x8000 != 0;
    let (a_out, b_out) = if a_top { (top, bottom) } else { (bottom, top) };
    engine(sys, false, a_out);
    engine(sys, true, b_out);
}
