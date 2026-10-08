//! The two 2D engines, a scanline at a time, and what follows them: display modes, display
//! capture (Engine A), master brightness and the POWCNT1 screen swap.
//!
//! Each visible line is drawn when HBlank starts, so register writes made during the line's
//! drawing period apply to it and an HBlank IRQ handler's writes apply to the next line. Colours
//! stay 15-bit through the engines and effects; master brightness works on 6-bit intensities
//! (5-bit values expanded as X*2+1 for X>0, GBATEK's rule for the 3D side, which feeds the same
//! 18-bit LCD), and the framebuffers hold the 6-bit values widened to 8 bits.
//!
//! Not drawn yet: the 3D layer (BG0 in 3D mode is transparent until M7).
//!
//! Sources: GBATEK "DS Video" (Stuff, BG Modes / Control, OBJs, Extended Palettes, Capture and
//! Main Memory Display Mode) and the GBA chapters it builds on ("LCD I/O BG Control / Scrolling /
//! Rotation/Scaling / Window Feature / Mosaic Function / Color Special Effects", "LCD VRAM ...",
//! "LCD OBJ ...", "LCD Color Palettes").

// Per-pixel loops index several parallel line buffers at once.
#![allow(clippy::needless_range_loop)]

use std::collections::VecDeque;

use crate::nds::{SCREEN_H, SCREEN_W};
use crate::system::System;
use crate::vram::{BANKS, Region};

const W: usize = SCREEN_W;

/// A drawn pixel: 15-bit colour plus this flag; 0 = transparent.
const OPAQUE: u32 = 1 << 31;

/// Per-engine state that is not in the I/O registers.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Engine {
    /// Internal affine reference points of BG2 / BG3 (28-bit signed, 8 fractional bits).
    ref_x: [i32; 2],
    ref_y: [i32; 2],
    /// BGxX/BGxY written since the last line: reload the internal register.
    pub ref_dirty: u8,
    /// Reference points at the last vertical mosaic step.
    mosaic_ref: [(i32, i32); 2],
    /// Window 0/1 vertical latches (set at Y1, cleared at Y2, on the 8-bit line counter).
    win_v: [bool; 2],
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Video {
    pub engines: [Engine; 2],
    /// Capture runs this frame (enabled at line 0).
    capturing: bool,
    /// Main memory display FIFO (DISP_MMEM_FIFO), 15-bit pixels.
    pub mmem_fifo: VecDeque<u16>,
}

/// BGR555 to 0x00RRGGBB through the 6-bit LCD intensities.
#[inline]
pub fn bgr555_to_rgb(c: u16) -> u32 {
    rgb666_to_rgb(to666(c))
}

/// 5-bit channels to 6-bit (X*2+1 for X>0), packed 6:6:6 as r | g << 6 | b << 12.
#[inline]
fn to666(c: u16) -> u32 {
    let e = |v: u16| {
        let v = (v & 31) as u32;
        if v == 0 { 0 } else { v * 2 + 1 }
    };
    e(c) | e(c >> 5) << 6 | e(c >> 10) << 12
}

#[inline]
fn rgb666_to_rgb(c: u32) -> u32 {
    let w = |v: u32| {
        let v = v & 63;
        (v << 2) | (v >> 4)
    };
    w(c) << 16 | w(c >> 6) << 8 | w(c >> 12)
}

const WHITE: u32 = 0x00FF_FFFF;

/// The I/O and memory a 2D engine reads.
struct View<'a> {
    sys: &'a System,
    b: bool,
}

impl View<'_> {
    #[inline]
    fn reg(&self, off: u32) -> u16 {
        self.sys.io9.store16(off + if self.b { 0x1000 } else { 0 })
    }
    #[inline]
    fn reg32(&self, off: u32) -> u32 {
        self.reg(off) as u32 | (self.reg(off + 2) as u32) << 16
    }
    fn dispcnt(&self) -> u32 {
        self.reg32(0)
    }
    fn bg_region(&self) -> Region {
        if self.b { Region::BgB } else { Region::BgA }
    }
    fn obj_region(&self) -> Region {
        if self.b { Region::ObjB } else { Region::ObjA }
    }
    #[inline]
    fn bg_pal(&self, i: usize) -> u16 {
        let base = if self.b { 0x400 } else { 0 };
        crate::mem::rd16(&self.sys.mem.palette, base + i * 2)
    }
    #[inline]
    fn obj_pal(&self, i: usize) -> u16 {
        let base = if self.b { 0x600 } else { 0x200 };
        crate::mem::rd16(&self.sys.mem.palette, base + i * 2)
    }
    /// BG extended palette `slot` (0-3), colour `i` (palette * 256 + index).
    fn bg_ext_pal(&self, slot: usize, i: usize) -> u16 {
        let r = if self.b { Region::BgExtPalB } else { Region::BgExtPalA };
        self.sys.vram.read16(r, slot * 0x2000 + i * 2)
    }
    fn obj_ext_pal(&self, i: usize) -> u16 {
        let r = if self.b { Region::ObjExtPalB } else { Region::ObjExtPalA };
        self.sys.vram.read16(r, i * 2)
    }
    fn oam16(&self, off: usize) -> u16 {
        crate::mem::rd16(&self.sys.mem.oam, if self.b { 0x400 } else { 0 } + off)
    }
}

/// Which kind each BG is in the current mode.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum BgKind {
    Off,
    Text,
    Affine,
    Extended,
    Large,
    ThreeD,
}

fn bg_kind(mode: u32, n: usize, b: bool, dispcnt: u32) -> BgKind {
    use BgKind::*;
    if n == 0 && !b && (dispcnt & 8 != 0 || mode == 6) {
        return ThreeD;
    }
    match (mode, n) {
        (_, 0 | 1) if mode <= 5 => Text,
        (0 | 1 | 3, 2) => Text,
        (0, 3) => Text,
        (1 | 2, 3) | (2 | 4, 2) => Affine,
        (3..=5, 3) | (5, 2) => Extended,
        (6, 2) if !b => Large,
        _ => Off,
    }
}

/// One line of a layer.
type Line = [u32; W];

/// The top-most OBJ pixel per x.
struct ObjLine {
    color: Line,
    prio: [u8; W],
    /// 0 normal, 1 semi-transparent, 2 bitmap (alpha in `alpha`).
    mode: [u8; W],
    alpha: [u8; W],
    window: [bool; W],
}

impl Video {
    /// Line start (every line 0-262): window vertical latches, affine reference reload at
    /// line 0, capture start.
    pub fn line_start(&mut self, sys: &mut System, line: u16) {
        for b in [false, true] {
            let v = View { sys, b };
            let e = &mut self.engines[b as usize];
            for w in 0..2 {
                let reg = v.reg(0x44 + 2 * w as u32);
                let (y1, y2) = ((reg >> 8) as u8, reg as u8);
                let l = line as u8;
                if l == y1 {
                    e.win_v[w] = true;
                }
                if l == y2 {
                    e.win_v[w] = false;
                }
            }
            if line == 0 {
                for n in 0..2 {
                    e.ref_x[n] = sign28(v.reg32(0x28 + 0x10 * n as u32));
                    e.ref_y[n] = sign28(v.reg32(0x2C + 0x10 * n as u32));
                }
                e.ref_dirty = 0;
            }
        }
        if line == 0 {
            self.capturing = sys.io9.store16(0x66) & 0x8000 != 0;
        }
        if line == SCREEN_H as u16 && self.capturing {
            // The enable/busy bit clears at line 192, whatever the capture size.
            let hi = sys.io9.store16(0x66);
            sys.io9.set_store16(0x66, hi & !0x8000, 0xFFFF);
            self.capturing = false;
        }
    }

    /// Draw visible line `line` of both engines into the screens.
    pub fn render_line(&mut self, sys: &mut System, line: usize, top: &mut [u32], bottom: &mut [u32]) {
        let mut out = [[0u32; W]; 2];
        let mut a_graphics = [0u32; W];
        for b in [false, true] {
            let e = &mut self.engines[b as usize];
            let v = View { sys, b };
            let dispcnt = v.dispcnt();
            let mode = if b { (dispcnt >> 16) & 1 } else { (dispcnt >> 16) & 3 };
            // The graphics picture is always made (capture can take it in any display mode).
            let gfx = if dispcnt & 0x80 != 0 { [0x7FFF | OPAQUE; W] } else { graphics_line(&v, e, line) };
            if !b {
                a_graphics = gfx;
            }
            let o = &mut out[b as usize];
            match mode {
                0 => o.fill(u32::MAX), // display off: white
                1 => {
                    for x in 0..W {
                        o[x] = to666(gfx[x] as u16);
                    }
                }
                2 => {
                    let bank = ((dispcnt >> 18) & 3) as usize;
                    let base = BANKS[bank].0;
                    for (x, px) in o.iter_mut().enumerate() {
                        let off = base + ((line * W + x) * 2) % 0x2_0000;
                        *px = to666(u16::from_le_bytes([sys.vram.data[off], sys.vram.data[off + 1]]));
                    }
                }
                _ => {
                    for px in o.iter_mut() {
                        *px = to666(self.mmem_fifo.pop_front().unwrap_or(0));
                    }
                }
            }
            if mode != 0 {
                master_brightness(&v, o);
            }
            // Affine reference points advance after every line, used or not.
            for n in 0..2 {
                e.ref_x[n] = e.ref_x[n].wrapping_add(v.reg(0x22 + 0x10 * n as u32) as i16 as i32);
                e.ref_y[n] = e.ref_y[n].wrapping_add(v.reg(0x26 + 0x10 * n as u32) as i16 as i32);
            }
        }
        if self.capturing {
            capture_line(sys, line, &a_graphics);
        }
        // POWCNT1.15: 1 = Engine A on the upper screen.
        let a_top = sys.io9.store16(0x304) & 0x8000 != 0;
        let (ta, tb) = if a_top { (0, 1) } else { (1, 0) };
        let row = line * W..(line + 1) * W;
        for (dst, src) in [(&mut top[row.clone()], &out[ta]), (&mut bottom[row], &out[tb])] {
            for x in 0..W {
                dst[x] = if src[x] == u32::MAX { WHITE } else { rgb666_to_rgb(src[x]) };
            }
        }
    }

    /// The ARM9 wrote BGxX / BGxY (`off` = 28h..3Fh within an engine's block).
    pub fn ref_written(&mut self, engine_b: bool, off: u32) {
        let n = ((off - 0x28) / 0x10) as u8;
        self.engines[engine_b as usize].ref_dirty |= 1 << n;
    }
}

/// 28-bit signed fixed point to i32.
fn sign28(v: u32) -> i32 {
    ((v << 4) as i32) >> 4
}

fn master_brightness(v: &View, line: &mut [u32; W]) {
    let r = v.reg(0x6C);
    let f = (r & 31).min(16) as u32;
    let mode = r >> 14;
    if f == 0 || !(mode == 1 || mode == 2) {
        return;
    }
    for px in line.iter_mut() {
        if *px == u32::MAX {
            continue;
        }
        let ch = |s: u32| {
            let c = (*px >> s) & 63;
            let n = if mode == 1 { c + (63 - c) * f / 16 } else { c - c * f / 16 };
            n << s
        };
        *px = ch(0) | ch(6) | ch(12);
    }
}

/// Engine A's display capture for one line.
fn capture_line(sys: &mut System, line: usize, a: &Line) {
    let cnt = sys.io9.store16(0x64) as u32 | (sys.io9.store16(0x66) as u32) << 16;
    let (w, h) = match (cnt >> 20) & 3 {
        0 => (128, 128),
        1 => (256, 64),
        2 => (256, 128),
        _ => (256, 192),
    };
    if line >= h {
        return;
    }
    let eva = (cnt & 31).min(16);
    let evb = ((cnt >> 8) & 31).min(16);
    let dst_bank = ((cnt >> 16) & 3) as usize;
    let dst_off = ((cnt >> 18) & 3) as usize * 0x8000;
    let src_bank = ((sys.io9.store16(2) >> 2) & 3) as usize; // DISPCNT.18-19
    // VRAM Display mode ignores the read offset.
    let display_mode = (sys.io9.store16(2)) & 3;
    let src_off = if display_mode == 2 { 0 } else { ((cnt >> 26) & 3) as usize * 0x8000 };
    // Source A: the graphics picture, or the 3D picture alone (DISPCAPCNT.24). Capture is 15-bit
    // even from the 18-bit 3D picture (GBATEK), and a 3D pixel's alpha bit is set unless it is
    // totally transparent.
    let three_d: Option<[u32; W]> = (cnt & (1 << 24) != 0).then(|| {
        let src = sys.gpu3d.line(line);
        std::array::from_fn(|x| {
            let p = src[x];
            let c5 = |s: u32| ((p >> s) & 63) >> 1;
            let opaque = if crate::gpu3d::render::alpha(p) != 0 { OPAQUE } else { 0 };
            c5(0) | c5(6) << 5 | c5(12) << 10 | opaque
        })
    });
    let src_a = |x: usize| -> u32 { three_d.as_ref().map_or(a[x], |t| t[x]) };
    for x in 0..w {
        let sa = src_a(x);
        let sb = if cnt & (1 << 25) != 0 {
            0 // main memory FIFO as capture source: not modelled
        } else {
            let o = BANKS[src_bank].0 + (src_off + (line * w + x) * 2) % 0x2_0000;
            let v = u16::from_le_bytes([sys.vram.data[o], sys.vram.data[o + 1]]) as u32;
            v & 0x7FFF | if v & 0x8000 != 0 { OPAQUE } else { 0 }
        };
        let px: u16 = match (cnt >> 29) & 3 {
            0 => (sa as u16 & 0x7FFF) | if sa & OPAQUE != 0 { 0x8000 } else { 0 },
            1 => (sb as u16 & 0x7FFF) | if sb & OPAQUE != 0 { 0x8000 } else { 0 },
            _ => {
                let aa = (sa & OPAQUE != 0) as u32;
                let ab = (sb & OPAQUE != 0) as u32;
                let ch = |s: u32| {
                    let ia = (sa >> s) & 31;
                    let ib = (sb >> s) & 31;
                    ((ia * aa * eva + ib * ab * evb) / 16).min(31) << s
                };
                let alpha = (aa != 0 && eva > 0) || (ab != 0 && evb > 0);
                (ch(0) | ch(5) | ch(10)) as u16 | if alpha { 0x8000 } else { 0 }
            }
        };
        let o = BANKS[dst_bank].0 + (dst_off + (line * w + x) * 2) % 0x2_0000;
        sys.vram.data[o..o + 2].copy_from_slice(&px.to_le_bytes());
    }
}

// ---------------------------------------------------------------------- composition

/// One line of an engine in graphics mode: 15-bit colours with OPAQUE set.
fn graphics_line(v: &View, e: &mut Engine, line: usize) -> Line {
    let dispcnt = v.dispcnt();
    let mode = dispcnt & 7;
    // Reload affine reference points written outside VBlank.
    for n in 0..2 {
        if e.ref_dirty & (1 << n) != 0 {
            e.ref_x[n] = sign28(v.reg32(0x28 + 0x10 * n as u32));
            e.ref_y[n] = sign28(v.reg32(0x2C + 0x10 * n as u32));
        }
    }
    e.ref_dirty = 0;
    let mosaic = v.reg(0x4C);
    let (bg_mh, bg_mv) = ((mosaic & 15) as usize + 1, ((mosaic >> 4) & 15) as usize + 1);
    if line.is_multiple_of(bg_mv) {
        for n in 0..2 {
            e.mosaic_ref[n] = (e.ref_x[n], e.ref_y[n]);
        }
    }

    // BG layers.
    let mut bgs: [Option<Line>; 4] = [None, None, None, None];
    // BG0 in 3D mode: the rendered picture's alpha per pixel (31 = opaque).
    let mut alpha3d: Option<[u8; W]> = None;
    for n in 0..4 {
        if dispcnt & (0x100 << n) == 0 {
            continue;
        }
        let cnt = v.reg(8 + 2 * n as u32);
        let mos = cnt & 0x40 != 0;
        let src_line = if mos { line - line % bg_mv } else { line };
        let mut l = match bg_kind(mode, n, v.b, dispcnt) {
            BgKind::Text => text_bg(v, n, src_line, dispcnt),
            BgKind::Affine | BgKind::Extended | BgKind::Large => {
                let i = n - 2;
                let (rx, ry) = if mos { e.mosaic_ref[i] } else { (e.ref_x[i], e.ref_y[i]) };
                affine_bg(v, n, bg_kind(mode, n, v.b, dispcnt), rx, ry, dispcnt)
            }
            BgKind::ThreeD => {
                // GBATEK "DS 3D Final 2D Output": BG0HOFS scrolls over 512 pixels, the 3D
                // picture then 256 transparent ones; no vertical scroll, no mosaic.
                let hofs = (v.reg(0x10) & 0x1FF) as usize;
                let src = v.sys.gpu3d.line(line);
                let mut l = [0u32; W];
                let mut a = [0u8; W];
                for x in 0..W {
                    let sx = (x + hofs) & 511;
                    if sx < W {
                        let p = src[sx];
                        let al = crate::gpu3d::render::alpha(p);
                        if al != 0 {
                            let c5 = |s: u32| ((p >> s) & 63) >> 1;
                            l[x] = c5(0) | c5(6) << 5 | c5(12) << 10 | OPAQUE;
                            a[x] = al as u8;
                        }
                    }
                }
                alpha3d = Some(a);
                bgs[n] = Some(l);
                continue;
            }
            BgKind::Off => continue,
        };
        if mos && bg_mh > 1 {
            for x in 0..W {
                l[x] = l[x - x % bg_mh];
            }
        }
        bgs[n] = Some(l);
    }

    let objs = if dispcnt & 0x1000 != 0 { obj_line(v, line, dispcnt) } else { empty_obj_line() };

    // Windows.
    let win_any = dispcnt & 0xE000 != 0;
    let winin = v.reg(0x48);
    let winout = v.reg(0x4A);
    let mut win_ranges = [(0usize, 0usize); 2];
    for w in 0..2 {
        let reg = v.reg(0x40 + 2 * w as u32);
        let (x1, x2) = ((reg >> 8) as usize, reg as usize & 0xFF);
        let x2 = if x2 == 0 || x1 > x2 { 256 } else { x2 };
        win_ranges[w] = if (reg >> 8) as u8 == 0 && reg as u8 == 0 { (0, 0) } else { (x1, x2) };
    }

    let bldcnt = v.reg(0x50);
    let bldalpha = v.reg(0x52);
    let eva = (bldalpha & 31).min(16) as u32;
    let evb = ((bldalpha >> 8) & 31).min(16) as u32;
    let evy = (v.reg(0x54) & 31).min(16) as u32;
    let effect = (bldcnt >> 6) & 3;
    let backdrop = v.bg_pal(0) as u32 | OPAQUE;

    // The BGs on this line in drawing order: by priority, then by number.
    let mut by_prio = [[0usize; 4]; 4];
    let mut count = [0usize; 4];
    for n in 0..4 {
        if bgs[n].is_some() {
            let p = (v.reg(8 + 2 * n as u32) & 3) as usize;
            by_prio[p][count[p]] = n;
            count[p] += 1;
        }
    }

    let mut out = [0u32; W];
    for x in 0..W {
        // Window control bits for this pixel: BG0-3, OBJ, effects.
        let ctl = if !win_any {
            0x3F
        } else if dispcnt & 0x2000 != 0 && e.win_v[0] && (win_ranges[0].0..win_ranges[0].1).contains(&x) {
            winin & 0x3F
        } else if dispcnt & 0x4000 != 0 && e.win_v[1] && (win_ranges[1].0..win_ranges[1].1).contains(&x) {
            (winin >> 8) & 0x3F
        } else if dispcnt & 0x8000 != 0 && objs.window[x] {
            (winout >> 8) & 0x3F
        } else {
            winout & 0x3F
        };

        // The two top-most layers: (colour, layer id 0-3 BG / 4 OBJ / 5 backdrop).
        let mut first: Option<(u32, u8)> = None;
        let mut second: Option<(u32, u8)> = None;
        // true once both are found
        let mut push = |c: u32, id: u8| {
            if first.is_none() {
                first = Some((c, id));
                false
            } else {
                if second.is_none() {
                    second = Some((c, id));
                }
                true
            }
        };
        let mut both = false;
        for p in 0..4usize {
            if ctl & 0x10 != 0 && objs.color[x] & OPAQUE != 0 && objs.prio[x] as usize == p {
                both |= push(objs.color[x], 4);
            }
            for &n in &by_prio[p][..count[p]] {
                if ctl & (1 << n) == 0 {
                    continue;
                }
                if let Some(l) = &bgs[n]
                    && l[x] & OPAQUE != 0
                {
                    both |= push(l[x], n as u8);
                }
            }
            if both {
                break;
            }
        }
        push(backdrop, 5);
        let (c1, id1) = first.unwrap();
        let target1 = bldcnt & (1 << id1) != 0;
        let second_target = second.is_some_and(|(_, id2)| bldcnt & (0x100 << id2) != 0);
        let effects_on = ctl & 0x20 != 0;

        let obj_special = id1 == 4 && objs.mode[x] != 0;
        // GBATEK "DS 3D Final 2D Output": the 3D layer as 1st target blends by its own per-pixel
        // alpha, not EVA/EVB; a translucent 3D pixel does so whatever BLDCNT's effect. So an
        // opaque 3D pixel stays opaque under alpha blending; brightness effects use EVY as in 2D.
        let top_3d = id1 == 0 && alpha3d.is_some();
        let alpha_3d = top_3d && second_target && (alpha3d.unwrap()[x] < 31 || effects_on && target1 && effect == 1);
        out[x] = if alpha_3d {
            let (c2, _) = second.unwrap();
            let a = alpha3d.unwrap()[x] as u32;
            let eva = (a + 1) / 2;
            blend(c1, c2, eva, 16 - eva)
        } else if obj_special && second_target {
            // Semi-transparent and bitmap OBJs blend with a 2nd target, whatever BLDCNT's effect.
            let (c2, _) = second.unwrap();
            let (a, b) = if objs.mode[x] == 2 && objs.alpha[x] < 15 {
                let a = objs.alpha[x] as u32 + 1;
                (a, 16 - a)
            } else {
                (eva, evb)
            };
            blend(c1, c2, a, b)
        } else if effects_on && target1 {
            match effect {
                1 if second_target => blend(c1, second.unwrap().0, eva, evb),
                2 => brighten(c1, evy),
                3 => darken(c1, evy),
                _ => c1,
            }
        } else {
            c1
        };
    }
    out
}

fn blend(a: u32, b: u32, eva: u32, evb: u32) -> u32 {
    let ch = |s: u32| (((a >> s) & 31) * eva + ((b >> s) & 31) * evb) / 16;
    ch(0).min(31) | ch(5).min(31) << 5 | ch(10).min(31) << 10 | OPAQUE
}

fn brighten(a: u32, evy: u32) -> u32 {
    let ch = |s: u32| {
        let i = (a >> s) & 31;
        i + (31 - i) * evy / 16
    };
    ch(0) | ch(5) << 5 | ch(10) << 10 | OPAQUE
}

fn darken(a: u32, evy: u32) -> u32 {
    let ch = |s: u32| {
        let i = (a >> s) & 31;
        i - i * evy / 16
    };
    ch(0) | ch(5) << 5 | ch(10) << 10 | OPAQUE
}

// ---------------------------------------------------------------------- BGs

fn char_screen_base(v: &View, cnt: u16, dispcnt: u32) -> (usize, usize) {
    let (ce, se) =
        if v.b { (0, 0) } else { ((((dispcnt >> 24) & 7) as usize) << 16, (((dispcnt >> 27) & 7) as usize) << 16) };
    (((cnt as usize >> 2) & 0xF) * 0x4000 + ce, ((cnt as usize >> 8) & 0x1F) * 0x800 + se)
}

/// Extended palette slot of BG `n` (BG0/BG1 may use slots 2/3).
fn ext_slot(n: usize, cnt: u16) -> usize {
    if n < 2 && cnt & 0x2000 != 0 { n + 2 } else { n }
}

fn text_bg(v: &View, n: usize, line: usize, dispcnt: u32) -> Line {
    let cnt = v.reg(8 + 2 * n as u32);
    let hofs = (v.reg(0x10 + 4 * n as u32) & 0x1FF) as usize;
    let vofs = (v.reg(0x12 + 4 * n as u32) & 0x1FF) as usize;
    let (char_base, screen_base) = char_screen_base(v, cnt, dispcnt);
    let c256 = cnt & 0x80 != 0;
    let ext = c256 && dispcnt & (1 << 30) != 0;
    let (w, h) = match cnt >> 14 {
        0 => (256, 256),
        1 => (512, 256),
        2 => (256, 512),
        _ => (512, 512),
    };
    let region = v.bg_region();
    let mem = &v.sys.vram;
    let by = (line + vofs) % h;
    let mut out = [0u32; W];
    // The map entry and the tile's pixel row, fetched once per tile: 8 pixels at 8 bits
    // (256 colours) or 4 bits, pixel 0 in the low bits.
    let (mut cached, mut e, mut row) = (usize::MAX, 0usize, 0u64);
    for (x, px) in out.iter_mut().enumerate() {
        let bx = (x + hofs) % w;
        if bx / 8 != cached {
            cached = bx / 8;
            let block = (bx / 256) + (by / 256) * (w / 256);
            e = mem.read16(region, screen_base + block * 0x800 + ((by % 256) / 8 * 32 + (bx % 256) / 8) * 2) as usize;
            let tile = e & 0x3FF;
            let px_y = if e & 0x800 != 0 { 7 - by % 8 } else { by % 8 };
            let (base, halfwords) = if c256 { (char_base + tile * 64 + px_y * 8, 4) } else { (char_base + tile * 32 + px_y * 4, 2) };
            row = 0;
            for k in 0..halfwords {
                row |= (mem.read16(region, base + 2 * k) as u64) << (16 * k);
            }
        }
        let px_x = if e & 0x400 != 0 { 7 - bx % 8 } else { bx % 8 };
        let pal = e >> 12;
        *px = if c256 {
            let i = ((row >> (8 * px_x)) & 0xFF) as usize;
            match i {
                0 => 0,
                _ if ext => v.bg_ext_pal(ext_slot(n, cnt), pal * 256 + i) as u32 | OPAQUE,
                _ => v.bg_pal(i) as u32 | OPAQUE,
            }
        } else {
            let i = ((row >> (4 * px_x)) & 0xF) as usize;
            if i == 0 { 0 } else { v.bg_pal(pal * 16 + i) as u32 | OPAQUE }
        };
    }
    out
}

/// Affine-family BGs (BG2/BG3): affine (8-bit map), extended (16-bit map, 256-colour or direct
/// colour bitmap) and the large bitmap.
fn affine_bg(v: &View, n: usize, kind: BgKind, rx: i32, ry: i32, dispcnt: u32) -> Line {
    let cnt = v.reg(8 + 2 * n as u32);
    let base = 0x20 + 0x10 * (n as u32 - 2);
    let pa = v.reg(base) as i16 as i32;
    let pc = v.reg(base + 4) as i16 as i32;
    let wrap = cnt & 0x2000 != 0;
    let size = (cnt >> 14) as usize;
    let region = v.bg_region();
    let mem = &v.sys.vram;
    let (char_base, screen_base) = char_screen_base(v, cnt, dispcnt);
    let ext_pal = dispcnt & (1 << 30) != 0;

    // (width, height) and how one texel is fetched.
    #[derive(Clone, Copy)]
    enum Src {
        Map8,
        Map16,
        Bitmap8(usize),
        Direct(usize),
        Large,
    }
    let (w, h, src): (usize, usize, Src) = match kind {
        BgKind::Affine => (128 << size, 128 << size, Src::Map8),
        BgKind::Large => {
            let (w, h) = if size & 1 == 0 { (512, 1024) } else { (1024, 512) };
            (w, h, Src::Large)
        }
        _ => {
            let bitmap_base = ((cnt as usize >> 8) & 0x1F) * 0x4000;
            match (cnt & 0x80 != 0, cnt & 4 != 0) {
                (false, _) => (128 << size, 128 << size, Src::Map16),
                (true, b) => {
                    let (w, h) = [(128, 128), (256, 256), (512, 256), (512, 512)][size];
                    (w, h, if b { Src::Direct(bitmap_base) } else { Src::Bitmap8(bitmap_base) })
                }
            }
        }
    };

    let mut out = [0u32; W];
    let (mut tx, mut ty) = (rx, ry);
    for px in out.iter_mut() {
        let (mut sx, mut sy) = (tx >> 8, ty >> 8);
        tx = tx.wrapping_add(pa);
        ty = ty.wrapping_add(pc);
        if wrap {
            sx = sx.rem_euclid(w as i32);
            sy = sy.rem_euclid(h as i32);
        } else if sx < 0 || sy < 0 || sx >= w as i32 || sy >= h as i32 {
            continue;
        }
        let (sx, sy) = (sx as usize, sy as usize);
        *px = match src {
            Src::Map8 => {
                let tile = mem.read8(region, screen_base + (sy / 8) * (w / 8) + sx / 8) as usize;
                let i = mem.read8(region, char_base + tile * 64 + (sy % 8) * 8 + sx % 8) as usize;
                if i == 0 { 0 } else { v.bg_pal(i) as u32 | OPAQUE }
            }
            Src::Map16 => {
                let e = mem.read16(region, screen_base + ((sy / 8) * (w / 8) + sx / 8) * 2) as usize;
                let x = if e & 0x400 != 0 { 7 - sx % 8 } else { sx % 8 };
                let y = if e & 0x800 != 0 { 7 - sy % 8 } else { sy % 8 };
                let i = mem.read8(region, char_base + (e & 0x3FF) * 64 + y * 8 + x) as usize;
                match i {
                    0 => 0,
                    _ if ext_pal => v.bg_ext_pal(n, (e >> 12) * 256 + i) as u32 | OPAQUE,
                    _ => v.bg_pal(i) as u32 | OPAQUE,
                }
            }
            Src::Bitmap8(b) => {
                let i = mem.read8(region, b + sy * w + sx) as usize;
                if i == 0 { 0 } else { v.bg_pal(i) as u32 | OPAQUE }
            }
            Src::Direct(b) => {
                let c = mem.read16(region, b + (sy * w + sx) * 2);
                if c & 0x8000 == 0 { 0 } else { (c & 0x7FFF) as u32 | OPAQUE }
            }
            Src::Large => {
                let i = mem.read8(region, sy * w + sx) as usize;
                if i == 0 { 0 } else { v.bg_pal(i) as u32 | OPAQUE }
            }
        };
    }
    out
}

// ---------------------------------------------------------------------- OBJs

fn empty_obj_line() -> ObjLine {
    ObjLine { color: [0; W], prio: [4; W], mode: [0; W], alpha: [0; W], window: [false; W] }
}

const OBJ_SIZES: [[(usize, usize); 4]; 3] = [
    [(8, 8), (16, 16), (32, 32), (64, 64)],
    [(16, 8), (32, 8), (32, 16), (64, 32)],
    [(8, 16), (8, 32), (16, 32), (32, 64)],
];

fn obj_line(v: &View, line: usize, dispcnt: u32) -> ObjLine {
    let mut o = empty_obj_line();
    let region = v.obj_region();
    let mem = &v.sys.vram;
    let mosaic = v.reg(0x4C);
    let (mh, mv) = (((mosaic >> 8) & 15) as usize + 1, ((mosaic >> 12) & 15) as usize + 1);
    let ext_pal = dispcnt & (1 << 31) != 0;
    for i in 0..128 {
        let a0 = v.oam16(i * 8);
        let a1 = v.oam16(i * 8 + 2);
        let a2 = v.oam16(i * 8 + 4);
        let affine = a0 & 0x100 != 0;
        if !affine && a0 & 0x200 != 0 {
            continue; // disabled
        }
        let shape = (a0 >> 14) as usize;
        if shape == 3 {
            continue;
        }
        let (w, h) = OBJ_SIZES[shape][(a1 >> 14) as usize];
        let double = affine && a0 & 0x200 != 0;
        let (bw, bh) = if double { (w * 2, h * 2) } else { (w, h) };
        let y = (a0 & 0xFF) as usize;
        let mos = a0 & 0x1000 != 0;
        let l = if mos { line - line % mv } else { line };
        let row = (l + 256 - y) % 256;
        if row >= bh {
            continue;
        }
        let objmode = (a0 >> 10) & 3;
        let x0 = (a1 & 0x1FF) as i32;
        let x0 = if x0 >= 256 { x0 - 512 } else { x0 };
        let prio = ((a2 >> 10) & 3) as u8;
        let tile = (a2 & 0x3FF) as usize;
        let palnum = (a2 >> 12) as usize;
        let c256 = a0 & 0x2000 != 0;

        // Affine parameters (8.8), or the identity with flips.
        let (pa, pb, pc, pd) = if affine {
            let g = ((a1 >> 9) & 31) as usize * 32;
            (v.oam16(g + 6) as i16 as i32, v.oam16(g + 14) as i16 as i32, v.oam16(g + 22) as i16 as i32, v.oam16(g + 30) as i16 as i32)
        } else {
            (256, 0, 0, 256)
        };
        let hflip = !affine && a1 & 0x1000 != 0;
        let vflip = !affine && a1 & 0x2000 != 0;

        for bx in 0..bw {
            let sxs = x0 + bx as i32;
            if !(0..W as i32).contains(&sxs) {
                continue;
            }
            let sx = sxs as usize;
            // Horizontal mosaic: the box column under the screen's mosaic grid point.
            let bx = if mos {
                let grid = (sx - sx % mh) as i32 - x0;
                if grid < 0 {
                    continue;
                }
                grid as usize
            } else {
                bx
            };
            // Texel in the OBJ.
            let (tx, ty) = if affine {
                let dx = bx as i32 - bw as i32 / 2;
                let dy = row as i32 - bh as i32 / 2;
                let tx = (pa * dx + pb * dy) >> 8;
                let ty = (pc * dx + pd * dy) >> 8;
                (tx + w as i32 / 2, ty + h as i32 / 2)
            } else {
                let tx = if hflip { w - 1 - bx } else { bx } as i32;
                let ty = if vflip { h - 1 - row } else { row } as i32;
                (tx, ty)
            };
            if tx < 0 || ty < 0 || tx >= w as i32 || ty >= h as i32 {
                continue;
            }
            let (tx, ty) = (tx as usize, ty as usize);

            let color: u32 = if objmode == 3 {
                // Bitmap OBJ: 15-bit colour + alpha flag.
                let addr = if dispcnt & (1 << 6) != 0 {
                    let boundary = if dispcnt & (1 << 22) != 0 && !v.b { 256 } else { 128 };
                    tile * boundary + (ty * w + tx) * 2
                } else {
                    let (mask, width) = if dispcnt & (1 << 5) != 0 { (0x1F, 256) } else { (0x0F, 128) };
                    (tile & mask) * 0x10 + (tile & !mask) * 0x80 + (ty * width + tx) * 2
                };
                let c = mem.read16(region, addr);
                if c & 0x8000 == 0 { 0 } else { (c & 0x7FFF) as u32 | OPAQUE }
            } else {
                let tile_bytes = if c256 { 64 } else { 32 };
                let addr = if dispcnt & (1 << 4) != 0 {
                    let boundary = 32 << ((dispcnt >> 20) & 3);
                    tile * boundary + ((ty / 8) * (w / 8) + tx / 8) * tile_bytes
                } else {
                    let t = if c256 { tile & !1 } else { tile };
                    let step = if c256 { 2 } else { 1 };
                    (t + (ty / 8) * 32 + (tx / 8) * step) * 32
                };
                let i = if c256 {
                    mem.read8(region, addr + (ty % 8) * 8 + tx % 8) as usize
                } else {
                    let b = mem.read8(region, addr + (ty % 8) * 4 + (tx % 8) / 2);
                    (if tx & 1 != 0 { b >> 4 } else { b & 0xF }) as usize
                };
                match i {
                    0 => 0,
                    _ if c256 && ext_pal => v.obj_ext_pal(palnum * 256 + i) as u32 | OPAQUE,
                    _ if c256 => v.obj_pal(i) as u32 | OPAQUE,
                    _ => v.obj_pal(palnum * 16 + i) as u32 | OPAQUE,
                }
            };
            if color == 0 {
                continue;
            }
            if objmode == 2 {
                o.window[sx] = true;
                continue;
            }
            // Lower OAM index already wins at equal priority (combined 9-bit priority).
            if o.color[sx] & OPAQUE == 0 || prio < o.prio[sx] {
                o.color[sx] = color;
                o.prio[sx] = prio;
                o.mode[sx] = match objmode {
                    1 => 1,
                    3 => 2,
                    _ => 0,
                };
                o.alpha[sx] = palnum as u8;
            }
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_expansion() {
        assert_eq!(bgr555_to_rgb(0), 0);
        assert_eq!(bgr555_to_rgb(0x7FFF), 0x00FF_FFFF);
        assert_eq!(bgr555_to_rgb(0x001F), 0x00FF_0000);
        // 1 -> 6-bit 3 -> 8-bit 12
        assert_eq!(bgr555_to_rgb(1), 0x000C_0000);
    }

    #[test]
    fn effects() {
        let white = 0x7FFF | OPAQUE;
        let black = OPAQUE;
        assert_eq!(blend(white, black, 8, 8), 15 | 15 << 5 | 15 << 10 | OPAQUE);
        assert_eq!(brighten(black, 16), white);
        assert_eq!(darken(white, 16), black);
    }

    #[test]
    fn bg_kinds() {
        assert_eq!(bg_kind(0, 3, false, 0), BgKind::Text);
        assert_eq!(bg_kind(2, 2, false, 0), BgKind::Affine);
        assert_eq!(bg_kind(5, 2, true, 0), BgKind::Extended);
        assert_eq!(bg_kind(6, 2, false, 6), BgKind::Large);
        assert_eq!(bg_kind(6, 2, true, 6), BgKind::Off);
        assert_eq!(bg_kind(0, 0, false, 8), BgKind::ThreeD);
        assert_eq!(bg_kind(0, 0, true, 8), BgKind::Text);
    }
}
