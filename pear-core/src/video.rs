//! Display output, minimal until the 2D engines arrive (M3): display off (white), Engine A's VRAM
//! display mode (a 256x192 direct-colour bitmap from VRAM bank A-D in its LCDC position), and the
//! POWCNT1 display swap. Graphics display mode renders black until M3.
//!
//! Sources: GBATEK "DS Video BG Modes / Control" (DISPCNT.16-19), "DS Power Control" (POWCNT1).

use crate::mem::rd16;
use crate::nds::{SCREEN_H, SCREEN_W};
use crate::system::System;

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
    match (mode, engine_b) {
        (0, _) => out.fill(WHITE),
        (2, false) => {
            let bank = ((dispcnt >> 18) & 3) as usize;
            let vram = &sys.mem.vram[bank * 0x2_0000..];
            for (i, px) in out.iter_mut().enumerate() {
                *px = bgr555_to_rgb(rd16(vram, i * 2));
            }
        }
        // Graphics display (M3) and main memory display (M2/M3).
        _ => out.fill(0),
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
