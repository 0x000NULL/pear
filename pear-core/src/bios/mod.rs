//! The high-level-emulated BIOS: every SWI is serviced in Rust (`System::swi`), before the CPU
//! would take the SWI vector. Only the IRQ dispatcher runs as guest code, from our own BIOS
//! images (`image`).
//!
//! Two kinds of SWI need more than one step:
//! - waiting (Halt, IntrWait, VBlankIntrWait, Sleep, CustomHalt): halt the CPU and, for the
//!   IntrWait family, rewind r15 to the SWI so it runs again after the interrupt handler, until
//!   one of the requested BIOS interrupt flags is set;
//! - the "ReadByCallback" decompressors (SWI 12h, 13h, 15h): a session calls the game's callback
//!   functions with lr = the return stub in the BIOS image and resumes when the CPU reaches the
//!   stub (`Bus::hle_vector`).
//!
//! Invalid SWI numbers and Div by zero take the real SWI exception, which spins at the vector
//! (on hardware they jump to garbage or loop forever).
//!
//! Source: GBATEK "BIOS Functions" (function summary, arithmetic, memory copy, halt, reset,
//! misc and decompression functions, "NDS/DSi Decompression Callbacks").

pub mod decomp;
pub mod image;

use crate::crc16::crc16;
use crate::system::{System, Who};
use decomp::{Decoder, Mem, Need, Writer};
use pear_arm::regs::{FLAG_T, MODE_IRQ, MODE_SVC, MODE_SYS};
use pear_arm::Regs;

/// Per-CPU HLE state.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Hle {
    /// An IntrWait is in progress (r15 was rewound to the SWI).
    pub waiting: bool,
    /// A callback decompression in progress.
    pub session: Option<Session>,
}

impl Hle {
    #[inline]
    pub fn active(&self) -> bool {
        self.session.is_some()
    }
}

/// Which callback a session is waiting for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
enum Stage {
    Open,
    Data,
    Close,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Session {
    kind: u32,
    stage: Stage,
    dec: Option<Decoder>,
    /// Current source address (passed to every callback in r0).
    src: u32,
    dst: u32,
    /// Open, Close, Get_8bit, Get_16bit, Get_32bit.
    cb: [u32; 5],
    /// Caller's r0-r14 and CPSR, and the SWI's return address.
    saved: [u32; 15],
    cpsr: u32,
    ret: u32,
    /// Decompressed length (the SWI's return value).
    len: u32,
}

/// The decompressors' view of memory: `who`'s map.
struct SysMem<'a> {
    sys: &'a mut System,
    who: Who,
}

impl Mem for SysMem<'_> {
    fn r8(&mut self, addr: u32) -> u8 {
        self.sys.read(self.who, addr, 1) as u8
    }
    fn w8(&mut self, addr: u32, v: u8) {
        self.sys.write(self.who, addr, v as u32, 1)
    }
    fn w16(&mut self, addr: u32, v: u16) {
        self.sys.write(self.who, addr & !1, v as u32, 2)
    }
}

/// SIN(i * 90/64 degrees) * 8000h, i = 0..3Fh (GBATEK "GetSineTable").
pub fn sine_table(i: u32) -> u32 {
    let a = (i & 0x3F) as f64 * std::f64::consts::PI / 128.0;
    (a.sin() * 32768.0) as u32
}

/// (2^(i/768) - 1) * 10000h, i = 0..2FFh: the fractional pitch multiplier for one 1/768 octave
/// step, 0 .. FF8Ah (GBATEK "GetPitchTable" gives the range; the formula is ours).
pub fn pitch_table(i: u32) -> u32 {
    let i = i.min(0x2FF) as f64;
    ((2f64.powf(i / 768.0) - 1.0) * 65536.0).round() as u32
}

/// i = 0..2D3h to a 7-bit volume 0..7Fh (GBATEK gives the range). i = x + 723 for an
/// attenuation x of -72.3..0 dB in 0.1 dB steps, and the entry already makes up for the
/// SOUNDxCNT divider the caller picks for x: /2 below -6.0 dB, /4 below -12.0, /16 below -24.0.
/// So entry / divider = 127 * 10^(x/200), and each divider's range starts near 7Fh. Derived from
/// how SDK sound drivers use the table (docs/COMPAT.md "GetVolumeTable").
pub fn volume_table(i: u32) -> u32 {
    let x = i.min(0x2D3) as i32 - 723;
    let div = match x {
        -60.. => 1.0,
        -120.. => 2.0,
        -240.. => 4.0,
        _ => 16.0,
    };
    (127.0 * 10f64.powf(x as f64 / 200.0) * div).round().min(127.0) as u32
}

impl System {
    /// BIOS image address of the HLE callback return stub for `who`.
    fn stub_addr(who: Who) -> u32 {
        match who {
            Who::Arm9 => 0xFFFF_0000 + image::CALLBACK_STUB,
            Who::Arm7 => image::CALLBACK_STUB,
        }
    }

    /// Address of the BIOS interrupt check flags ([DTCM+3FF8h] / [380FFF8h]).
    fn check_flags_addr(&self, who: Who) -> u32 {
        match who {
            Who::Arm9 => self.cp15.dtcm_base.wrapping_add(0x3FF8),
            Who::Arm7 => 0x0380_FFF8,
        }
    }

    /// Service `swi num` from `who` (r15 = the following instruction). False = take the real
    /// SWI exception.
    #[inline(never)]
    pub fn swi(&mut self, who: Who, num: u8, regs: &mut Regs) -> bool {
        let arm9 = who == Who::Arm9;
        let r = &mut regs.r;
        match (num, arm9) {
            (0x00, _) => self.soft_reset(who, regs),
            (0x03, _) => {
                // WaitByLoop: a "SUB r0,1 / BGT" loop in BIOS Thumb code, 4 ARM7 cycles per
                // iteration (GBATEK's 1 ms = 20BAh on the ARM7).
                let n = r[0] as i32;
                if n > 0 {
                    self.charge(who, n as u64 * if arm9 { 8 } else { 4 });
                }
                r[0] = 0;
            }
            (0x04, _) => return self.intr_wait(who, regs, regs.r[0] != 0, regs.r[1]),
            (0x05, _) => {
                regs.r[0] = 1;
                regs.r[1] = 1;
                return self.intr_wait(who, regs, true, 1);
            }
            (0x06, _) => {
                if arm9 {
                    r[0] = 0;
                    self.halted9 = true;
                } else {
                    self.halted7 = true;
                }
            }
            (0x07, false) => self.halted7 = true, // Sleep: no sleep mode yet, halt instead
            (0x08, false) => {
                // SoundBias: SOUNDBIAS (4000504h) level 0 or 200h, immediately.
                let level = if r[0] != 0 { 0x200 } else { 0 };
                let old = self.io7.store16(0x504);
                self.io7.set_store16(0x504, (old & !0x3FF) | level, 0xFFFF);
            }
            (0x09, _) => {
                let (n, d) = (r[0] as i32, r[1] as i32);
                if d == 0 {
                    return false;
                }
                let q = n.wrapping_div(d);
                r[0] = q as u32;
                r[1] = n.wrapping_rem(d) as u32;
                r[3] = q.unsigned_abs();
            }
            (0x0B, _) => self.cpu_set(who, r[0], r[1], r[2]),
            (0x0C, _) => self.cpu_fast_set(who, r[0], r[1], r[2]),
            (0x0D, _) => r[0] = crate::math::isqrt64(r[0] as u64) as u32,
            (0x0E, _) => {
                let (init, start, len) = (r[0] as u16, r[1] & !1, r[2] & !1);
                let data: Vec<u8> = (0..len).map(|i| self.read(who, start.wrapping_add(i), 1) as u8).collect();
                r[0] = crc16(init, &data) as u32;
                if len != 0 {
                    r[3] = self.read(who, start.wrapping_add(len - 2), 2);
                }
            }
            (0x0F, _) => {
                // IsDebugger: 4 MB retail console. The BIOS destroys its scratch halfword.
                self.write(who, if arm9 { 0x027F_FFF8 } else { 0x027F_FFFA }, 0, 2);
                r[0] = 0;
            }
            (0x10, _) => self.bit_unpack(who, r[0], r[1], r[2]),
            (0x11, _) => self.decompress_normal(who, 1, r[0], r[1]),
            (0x14, _) => self.decompress_normal(who, 3, r[0], r[1]),
            (0x12 | 0x13 | 0x15, _) => return self.start_callback(who, num as u32, regs),
            (0x16, true) => self.diff_unfilter(who, r[0], r[1], false),
            (0x18, true) => self.diff_unfilter(who, r[0], r[1], true),
            (0x1A, false) => r[0] = sine_table(r[0]),
            (0x1B, false) => r[0] = pitch_table(r[0]),
            (0x1C, false) => r[0] = volume_table(r[0]),
            (0x1D, false) => {
                // GetBootProcs: firmware-only; no boot procedures in an HLE BIOS.
                r[0] = 0;
                r[1] = 0;
                r[2] = 0;
            }
            (0x1F, false) => {
                // CustomHalt: 80h = Halt, C0h = Sleep (both halt for now).
                if r[2] as u8 & 0xC0 != 0 {
                    self.halted7 = true;
                }
            }
            (0x1F, true) => self.io_write16(Who::Arm9, 0x0400_0300, r[0] as u16, 0x00FF),
            _ => return false,
        }
        true
    }

    /// IntrWait: wait until one of `mask` is set in the BIOS check flags, then clear it.
    fn intr_wait(&mut self, who: Who, regs: &mut Regs, discard: bool, mask: u32) -> bool {
        self.io(who).ime = 1;
        let addr = self.check_flags_addr(who);
        let w = who.index();
        let first = !self.hle[w].waiting;
        if first && discard {
            let f = self.read(who, addr, 4);
            self.write(who, addr, f & !mask, 4);
        }
        // NDS9 bug: the first pass always waits for one interrupt, even if a flag is already set.
        let check = !(first && who == Who::Arm9);
        if check {
            let f = self.read(who, addr, 4);
            if f & mask != 0 {
                self.write(who, addr, f & !mask, 4);
                self.hle[w].waiting = false;
                return true;
            }
        }
        self.hle[w].waiting = true;
        match who {
            Who::Arm9 => self.halted9 = true,
            Who::Arm7 => self.halted7 = true,
        }
        // Run the SWI again once the interrupt handler has returned to it.
        let size = if regs.thumb() { 2 } else { 4 };
        regs.r[15] = regs.r[15].wrapping_sub(size);
        true
    }

    /// SoftReset: reset stacks and registers and jump to the entry point stored by the boot.
    fn soft_reset(&mut self, who: Who, regs: &mut Regs) {
        let (svc, irq, sys, clear, entry) = match who {
            Who::Arm9 => {
                let _ = self.cp15.write(0, 1, 0, 0, 0x0001_2078);
                self.map_changed();
                let d = self.cp15.dtcm_base;
                (0x0080_3FC0, 0x0080_3FA0, 0x0080_3EC0, d.wrapping_add(0x3E00), 0x027F_FE24)
            }
            Who::Arm7 => (0x0380_FFDC, 0x0380_FFB0, 0x0380_FF00, 0x0380_FE00, 0x027F_FE34),
        };
        for a in (0..0x200).step_by(4) {
            self.write(who, clear + a, 0, 4);
        }
        regs.switch_mode(MODE_SVC);
        regs.r[13] = svc;
        regs.r[14] = 0;
        regs.set_spsr(0);
        regs.switch_mode(MODE_IRQ);
        regs.r[13] = irq;
        regs.r[14] = 0;
        regs.set_spsr(0);
        regs.switch_mode(MODE_SYS);
        regs.r[13] = sys;
        for i in 0..13 {
            regs.r[i] = 0;
        }
        let target = self.read(who, entry, 4);
        regs.r[14] = target;
        regs.cpsr = (regs.cpsr & !FLAG_T) | if target & 1 != 0 { FLAG_T } else { 0 };
        regs.r[15] = target & !1;
        self.hle[who.index()] = Hle::default();
    }

    /// CpuSet: copy or fill in 16- or 32-bit units.
    fn cpu_set(&mut self, who: Who, src: u32, dst: u32, ctl: u32) {
        let count = ctl & 0x1F_FFFF;
        let fill = ctl & (1 << 24) != 0;
        let word = ctl & (1 << 26) != 0;
        let unit = if word { 4 } else { 2 };
        let (src, dst) = (src & !(unit - 1), dst & !(unit - 1));
        if who == Who::Arm7 && Self::touches_bios7(src, if fill { unit } else { count * unit }) {
            return;
        }
        let fixed = self.read(who, src, unit);
        for i in 0..count {
            let v = if fill { fixed } else { self.read(who, src.wrapping_add(i * unit), unit) };
            self.write(who, dst.wrapping_add(i * unit), v, unit);
        }
        self.charge(who, 2 * count as u64);
    }

    /// CpuFastSet: copy or fill in words (any count on the NDS).
    fn cpu_fast_set(&mut self, who: Who, src: u32, dst: u32, ctl: u32) {
        let count = ctl & 0x1F_FFFF;
        let fill = ctl & (1 << 24) != 0;
        let (src, dst) = (src & !3, dst & !3);
        if who == Who::Arm7 && Self::touches_bios7(src, if fill { 4 } else { count * 4 }) {
            return;
        }
        let fixed = self.read(who, src, 4);
        for i in 0..count {
            let v = if fill { fixed } else { self.read(who, src.wrapping_add(i * 4), 4) };
            self.write(who, dst.wrapping_add(i * 4), v, 4);
        }
        self.charge(who, 2 * count as u64);
    }

    /// The ARM7 BIOS refuses sources that start or end inside the BIOS (0-3FFFh).
    fn touches_bios7(src: u32, len: u32) -> bool {
        src < 0x4000 || src.wrapping_add(len) < 0x4000
    }

    /// BitUnPack.
    fn bit_unpack(&mut self, who: Who, src: u32, dst: u32, info: u32) {
        let len = self.read(who, info, 2);
        let sw = self.read(who, info + 2, 1);
        let dw = self.read(who, info + 3, 1);
        let off = self.read(who, info + 4, 4);
        if !matches!(sw, 1 | 2 | 4 | 8) || !matches!(dw, 1 | 2 | 4 | 8 | 16 | 32) {
            return;
        }
        let (zero_flag, off) = (off & 0x8000_0000 != 0, off & 0x7FFF_FFFF);
        let dmask = if dw == 32 { u32::MAX } else { (1 << dw) - 1 };
        let (mut acc, mut bits, mut out) = (0u32, 0u32, dst & !3);
        for i in 0..len {
            let b = self.read(who, src.wrapping_add(i), 1);
            for k in (0..8).step_by(sw as usize) {
                let mut v = (b >> k) & ((1 << sw) - 1);
                if v != 0 || zero_flag {
                    v = v.wrapping_add(off);
                }
                acc |= (v & dmask) << bits;
                bits += dw;
                if bits == 32 {
                    self.write(who, out, acc, 4);
                    out = out.wrapping_add(4);
                    acc = 0;
                    bits = 0;
                }
            }
        }
    }

    /// Diff8bitUnFilterWrite8bit / Diff16bitUnFilter.
    fn diff_unfilter(&mut self, who: Who, src: u32, dst: u32, wide: bool) {
        let header = self.read(who, src & !3, 4);
        let size = header >> 8;
        let unit = if wide { 2 } else { 1 };
        let mask = if wide { 0xFFFF } else { 0xFF };
        let mut acc = 0u32;
        let mut i = 0;
        while i < size {
            let d = self.read(who, (src & !3) + 4 + i, unit);
            acc = if i == 0 { d } else { acc.wrapping_add(d) & mask };
            self.write(who, dst.wrapping_add(i), acc, unit);
            i += unit;
        }
    }

    /// LZ77 / RL "ReadNormalWrite8bit": source straight from memory.
    fn decompress_normal(&mut self, who: Who, kind: u32, src: u32, dst: u32) {
        let header = self.read(who, src & !3, 4);
        let Some(mut dec) = Decoder::for_header(header, kind, Writer::new(dst, false)) else { return };
        let mut p = (src & !3) + 4;
        let mut m = SysMem { sys: self, who };
        while dec.need() == Need::Byte {
            let b = m.r8(p);
            p = p.wrapping_add(1);
            dec.feed(&mut m, b as u32);
        }
        dec.writer().finish(&mut m);
        let n = dec.writer().written as u64;
        self.charge(who, 2 * n);
    }

    // ------------------------------------------------------------------ callback sessions

    /// Start a ReadByCallback decompression: SWI 12h (LZ77), 13h (Huffman), 15h (RL).
    fn start_callback(&mut self, who: Who, num: u32, regs: &mut Regs) -> bool {
        let r = regs.r;
        let cb = std::array::from_fn(|i| self.read(who, r[3].wrapping_add(4 * i as u32), 4));
        let mut saved = [0; 15];
        saved.copy_from_slice(&r[..15]);
        let s = Session {
            kind: match num {
                0x12 => 1,
                0x13 => 2,
                _ => 3,
            },
            stage: Stage::Open,
            dec: None,
            src: r[0],
            dst: r[1],
            cb,
            saved,
            cpsr: regs.cpsr,
            ret: r[15],
            len: 0,
        };
        let open = s.cb[0];
        self.hle[who.index()].session = Some(s);
        Self::call(who, regs, open, [r[0], r[1], r[2]]);
        true
    }

    /// Call guest function `f` (bit 0 = Thumb) with r0-r2 = `args`, returning to the stub.
    fn call(who: Who, regs: &mut Regs, f: u32, args: [u32; 3]) {
        regs.r[..3].copy_from_slice(&args);
        regs.r[14] = Self::stub_addr(who);
        regs.cpsr = (regs.cpsr & !FLAG_T) | if f & 1 != 0 { FLAG_T } else { 0 };
        regs.r[15] = f & !1;
    }

    /// The CPU reached `regs.r[15]`; if it is the callback stub, continue the session.
    #[inline(never)]
    pub fn hle_resume(&mut self, who: Who, regs: &mut Regs) -> bool {
        if regs.r[15] & !1 != Self::stub_addr(who) {
            return false;
        }
        let w = who.index();
        let Some(mut s) = self.hle[w].session.take() else { return false };
        let ret = regs.r[0];
        match s.stage {
            Stage::Open => {
                if (ret as i32) < 0 {
                    return self.finish(who, regs, &s, ret);
                }
                let wide = s.kind != 2;
                match Decoder::for_header(ret, s.kind, Writer::new(s.dst, wide)) {
                    Some(d) => s.dec = Some(d),
                    None => return self.finish(who, regs, &s, 0),
                }
                s.src = s.src.wrapping_add(4);
                s.stage = Stage::Data;
            }
            Stage::Data => {
                let dec = s.dec.as_mut().expect("data stage has a decoder");
                let step = if dec.need() == Need::Word { 4 } else { 1 };
                let mut m = SysMem { sys: self, who };
                dec.feed(&mut m, if step == 4 { ret } else { ret & 0xFF });
                s.src = s.src.wrapping_add(step);
            }
            Stage::Close => {
                let v = if (ret as i32) < 0 { ret } else { s.len };
                return self.finish(who, regs, &s, v);
            }
        }
        // Next callback.
        let dec = s.dec.as_mut().expect("decoder after open");
        let next = match dec.need() {
            Need::Byte => Some(s.cb[2]),
            Need::Word => Some(s.cb[4]),
            Need::Done => None,
        };
        match next {
            Some(f) => {
                Self::call(who, regs, f, [s.src, 0, 0]);
                self.hle[w].session = Some(s);
            }
            None => {
                let mut m = SysMem { sys: self, who };
                dec.writer().finish(&mut m);
                s.len = dec.writer().written;
                if s.cb[1] != 0 {
                    s.stage = Stage::Close;
                    Self::call(who, regs, s.cb[1], [s.src, 0, 0]);
                    self.hle[w].session = Some(s);
                } else {
                    let len = s.len;
                    return self.finish(who, regs, &s, len);
                }
            }
        }
        true
    }

    /// End a session: restore the caller and return from the SWI with r0 = `result`.
    fn finish(&mut self, _who: Who, regs: &mut Regs, s: &Session, result: u32) -> bool {
        regs.set_cpsr(s.cpsr);
        regs.r[..15].copy_from_slice(&s.saved);
        regs.r[0] = result;
        regs.r[15] = s.ret;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_hit_gbatek_ranges() {
        assert_eq!(sine_table(0), 0);
        assert!((0x7FF0..=0x7FF6).contains(&sine_table(0x3F)));
        assert_eq!(pitch_table(0), 0);
        assert_eq!(pitch_table(0x2FF), 0xFF8A);
        assert_eq!(volume_table(0x2D3), 0x7F);
        assert_eq!(volume_table(0), 0);
    }

    /// Each divider's range starts near full scale, and entry / divider follows 0.1 dB steps.
    #[test]
    fn the_volume_table_makes_up_for_the_divider() {
        let gain = |x: i32| {
            let d = if x >= -60 { 1.0 } else if x >= -120 { 2.0 } else if x >= -240 { 4.0 } else { 16.0 };
            volume_table((x + 723) as u32) as f64 / d
        };
        assert_eq!(volume_table((723 - 61) as u32), 126);
        assert_eq!(volume_table((723 - 121) as u32), 126);
        assert_eq!(volume_table((723 - 241) as u32), 127);
        for x in [-30, -90, -129, -200, -300, -400] {
            let want = 127.0 * 10f64.powf(x as f64 / 200.0);
            assert!((gain(x) - want).abs() <= 0.5 + want * 0.01, "x {x}: {} vs {want}", gain(x));
        }
    }
}
