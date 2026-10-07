//! The ARM7's sound hardware (GBATEK "DS Sound": Channels 0..15, Control Registers, Capture,
//! Block Diagrams, Notes): 16 channels of PCM8 / PCM16 / IMA-ADPCM, PSG square waves on 8-13
//! and noise on 14-15, the two mixers, master volume and bias, the two capture units, output at
//! 32768 Hz.
//!
//! Each channel's timer counts at 33513982 Hz / 2 (2 ARM7 cycles a tick) and moves the channel
//! to its next sample on every overflow, after a start delay of 3 samples (PCM), 11 (ADPCM: 3 +
//! 8 for the header) or 1 (PSG/noise). A one-shot sound's Busy bit clears at the begin of its
//! last sample; the last sample then plays to the end of its period (for ever with Hold).
//! PNT+LEN below 4 words hangs the channel: busy for ever, silent. Manual repeat (mode 0) loops
//! like mode 1 (GBATEK does not describe it). The mixer path follows GBATEK's bit-width table
//! step by step (divider 16.4, volume 16.11, panning 16.18, rounded down to 16.8, the 20.8 sum,
//! master volume, bias, clip to 0..3FFh), so the output is the 10-bit DAC value; the host gets
//! it as `(v - 200h) * 64`.
//!
//! The channels are run when an output sample is due (every 33513982 / 32768 ARM7 cycles)
//! and whenever the CPU touches a sound register; captures take the mixer at the overflow of the
//! channel 1 / 3 timer. Memory is read and written through [`SoundBus`] (the ARM7's view, no
//! side effects), so streamed sounds see buffer updates at once.
//!
//! Approximations: the hardware mixer runs at about 1 MHz and is averaged by its PWM output;
//! here each output sample is the mixer at one instant. In ch(a)+ch(b) addition mode ch(b) is
//! not also mixed on its own. The ADPCM header's 8 "dummy samples" are the start delay's.

/// Output samples per second.
pub const OUT_HZ: u64 = 32_768;
const ARM7_HZ: u64 = 33_513_982;
/// Output samples kept while nobody drains them (headless runs): 2 s.
const OUT_CAP: usize = 2 * OUT_HZ as usize;

/// GBATEK "IMA-ADPCM Format".
const ADPCM_TABLE: [u16; 89] = [
    0x0007, 0x0008, 0x0009, 0x000A, 0x000B, 0x000C, 0x000D, 0x000E, 0x0010, 0x0011, 0x0013, 0x0015,
    0x0017, 0x0019, 0x001C, 0x001F, 0x0022, 0x0025, 0x0029, 0x002D, 0x0032, 0x0037, 0x003C, 0x0042,
    0x0049, 0x0050, 0x0058, 0x0061, 0x006B, 0x0076, 0x0082, 0x008F, 0x009D, 0x00AD, 0x00BE, 0x00D1,
    0x00E6, 0x00FD, 0x0117, 0x0133, 0x0151, 0x0173, 0x0198, 0x01C1, 0x01EE, 0x0220, 0x0256, 0x0292,
    0x02D4, 0x031C, 0x036C, 0x03C3, 0x0424, 0x048E, 0x0502, 0x0583, 0x0610, 0x06AB, 0x0756, 0x0812,
    0x08E0, 0x09C3, 0x0ABD, 0x0BD0, 0x0CFF, 0x0E4C, 0x0FBA, 0x114C, 0x1307, 0x14EE, 0x1706, 0x1954,
    0x1BDC, 0x1EA5, 0x21B6, 0x2515, 0x28CA, 0x2CDF, 0x315B, 0x364B, 0x3BB9, 0x41B2, 0x4844, 0x4F7E,
    0x5771, 0x602F, 0x69CE, 0x7462, 0x7FFF,
];
const ADPCM_INDEX: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

/// What the sound hardware sees of the rest of the ARM7.
pub trait SoundBus {
    /// An ARM7 I/O register as stored (offset from 4000000h).
    fn reg(&self, off: u32) -> u16;
    fn set_reg(&mut self, off: u32, v: u16, mask: u16);
    /// Memory as the ARM7 sees it, without side effects (unmapped: 0).
    fn read16(&mut self, addr: u32) -> u16;
    fn write16(&mut self, addr: u32, v: u16);
    fn write8(&mut self, addr: u32, v: u8);
}

/// 0..126, 127 mean N = 0..126, 128 (GBATEK "7bit Volume and Panning Values").
fn n7(v: u32) -> i64 {
    let v = (v & 0x7F) as i64;
    if v == 127 { 128 } else { v }
}

#[derive(Clone, Default)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
struct Channel {
    on: bool,
    /// Busy for ever without output (PNT+LEN below 4 words).
    hung: bool,
    /// The one-shot sound has played its last sample.
    ended: bool,
    /// Timer overflows still to wait before the first sample.
    delay: u32,
    /// ARM7 cycles toward the next overflow.
    acc: u64,
    format: u8,
    sad: u32,
    /// Sample index (PCM, ADPCM), duty step (PSG).
    pos: u32,
    total: u32,
    loop_start: u32,
    one_shot: bool,
    /// The sample being output (PCM16 scale).
    sample: i32,
    pcm: i32,
    index: i32,
    loop_pcm: i32,
    loop_index: i32,
    lfsr: u16,
}

#[derive(Clone, Default)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
struct Capture {
    on: bool,
    acc: u64,
    /// Bytes written since DAD.
    pos: u32,
}

/// Left / right mixers, channels 1 and 3 panned, the capture inputs of units 0 and 1.
type Mix = ([i64; 2], [(i64, i64); 2], [Option<i64>; 2]);

#[derive(Default)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Sound {
    ch: [Channel; 16],
    cap: [Capture; 2],
    /// The ARM7 cycle the channels have been run to.
    at: u64,
    /// Output samples emitted since power-on (the next one is due at `due(out_n)`).
    out_n: u64,
    #[cfg_attr(feature = "savestate", serde(skip))]
    out: Vec<[i16; 2]>,
}

fn due(n: u64) -> u64 {
    ((n as u128 * ARM7_HZ as u128).div_ceil(OUT_HZ as u128)) as u64
}

impl Channel {
    fn period(bus: &dyn SoundBus, n: usize) -> u64 {
        2 * (0x1_0000 - bus.reg(0x408 + n as u32 * 0x10) as u64)
    }

    fn psg_level(&self, duty: u32) -> i32 {
        if duty != 7 && self.pos % 8 >= 7 - duty { 0x7FFF } else { -0x7FFF }
    }

    /// Read sample `pos` (PCM) and make it the output.
    fn load_pcm(&mut self, bus: &mut dyn SoundBus) {
        self.sample = match self.format {
            0 => {
                let a = self.sad + self.pos;
                let h = bus.read16(a & !1);
                ((h >> ((a & 1) * 8)) as u8 as i8 as i32) << 8
            }
            _ => bus.read16(self.sad + 2 * self.pos) as i16 as i32,
        };
    }

    fn adpcm_step(&mut self, bus: &mut dyn SoundBus) {
        if self.pos == self.loop_start {
            (self.loop_pcm, self.loop_index) = (self.pcm, self.index);
        }
        let a = self.sad + 4 + self.pos / 2;
        let byte = (bus.read16(a & !1) >> ((a & 1) * 8)) as u8;
        let d = if self.pos & 1 == 0 { byte & 0xF } else { byte >> 4 } as i32;
        let t = ADPCM_TABLE[self.index as usize] as i32;
        // GBATEK's "in practice" form, with its rounding and clipping.
        let mut diff = t / 8;
        if d & 1 != 0 {
            diff += t / 4;
        }
        if d & 2 != 0 {
            diff += t / 2;
        }
        if d & 4 != 0 {
            diff += t;
        }
        self.pcm = if d & 8 == 0 { (self.pcm + diff).min(0x7FFF) } else { (self.pcm - diff).max(-0x7FFF) };
        self.index = (self.index + ADPCM_INDEX[(d & 7) as usize]).clamp(0, 88);
        self.sample = self.pcm;
    }

    /// `n` timer overflows on channel `num`.
    fn step(&mut self, num: usize, mut n: u64, bus: &mut dyn SoundBus) {
        if self.hung || n == 0 {
            return;
        }
        let first = n.min(self.delay as u64);
        self.delay -= first as u32;
        n -= first;
        let starting = first > 0 && self.delay == 0;
        if starting {
            n += 1; // the overflow that ends the delay plays sample 0 ...
            self.pos = 0;
            if self.format == 2 {
                let h = bus.read16(self.sad) as u32 | (bus.read16(self.sad + 2) as u32) << 16;
                self.pcm = h as u16 as i16 as i32;
                self.index = ((h >> 16) & 0x7F).min(88) as i32;
            }
        }
        if n == 0 || self.ended {
            return;
        }
        let cnt_hi = bus.reg(0x402 + num as u32 * 0x10) as u32;
        match self.format {
            3 => {
                if num >= 14 {
                    for _ in 0..n {
                        let carry = self.lfsr & 1;
                        self.lfsr >>= 1;
                        if carry != 0 {
                            self.lfsr ^= 0x6000;
                        }
                        self.sample = if carry != 0 { -0x7FFF } else { 0x7FFF };
                    }
                } else if num >= 8 {
                    if starting {
                        n -= 1; // ... a square wave starts at the begin of its low period
                    }
                    self.pos = ((self.pos as u64 + n) % 8) as u32;
                    self.sample = self.psg_level((cnt_hi >> 8) & 7);
                }
            }
            f => {
                // `n` samples forward, sample 0 counted as the first when starting.
                let mut target = if starting { n - 1 } else { self.pos as u64 + n };
                if target >= self.total as u64 {
                    if self.one_shot {
                        self.end(num, bus);
                        return;
                    }
                    let span = (self.total - self.loop_start).max(1) as u64;
                    target = self.loop_start as u64 + (target - self.total as u64) % span;
                    if f == 2 {
                        // GBATEK: at the loop end the index and PCM values that appeared at the
                        // loop start come back. Decode from there.
                        if !starting && self.pos < self.loop_start {
                            // never passed the loop start: decode up to it first
                            self.adpcm_to(self.loop_start, bus);
                        }
                        self.pos = self.loop_start;
                        (self.pcm, self.index) = (self.loop_pcm, self.loop_index);
                        self.adpcm_step(bus);
                        self.adpcm_to(target as u32, bus);
                        self.pcm_busy(num, bus);
                        return;
                    }
                }
                if f == 2 {
                    if starting {
                        self.adpcm_step(bus);
                    }
                    self.adpcm_to(target as u32, bus);
                } else {
                    self.pos = target as u32;
                    self.load_pcm(bus);
                }
                self.pcm_busy(num, bus);
            }
        }
    }

    /// Decode ADPCM forward until `pos` = `to` (`to` >= `pos`).
    fn adpcm_to(&mut self, to: u32, bus: &mut dyn SoundBus) {
        while self.pos < to {
            self.pos += 1;
            self.adpcm_step(bus);
        }
    }

    /// A one-shot sound's Busy bit clears at the begin of its last sample.
    fn pcm_busy(&mut self, num: usize, bus: &mut dyn SoundBus) {
        if self.one_shot && self.pos + 1 >= self.total {
            bus.set_reg(0x402 + num as u32 * 0x10, 0, 0x8000);
        }
    }

    fn end(&mut self, num: usize, bus: &mut dyn SoundBus) {
        self.ended = true;
        self.pos = self.total;
        bus.set_reg(0x402 + num as u32 * 0x10, 0, 0x8000);
        if bus.reg(0x400 + num as u32 * 0x10) & 0x8000 == 0 {
            self.sample = 0; // no Hold
        }
    }
}

impl Sound {
    /// Channel `n`'s Start bit went 0 -> 1 (its registers are already stored).
    pub fn start(&mut self, n: usize, bus: &mut dyn SoundBus) {
        let base = 0x400 + n as u32 * 0x10;
        let cnt = bus.reg(base) as u32 | (bus.reg(base + 2) as u32) << 16;
        let sad = (bus.reg(base + 4) as u32 | (bus.reg(base + 6) as u32) << 16) & 0x07FF_FFFC;
        let pnt = bus.reg(base + 0xA) as u32;
        let len = (bus.reg(base + 0xC) as u32 | (bus.reg(base + 0xE) as u32) << 16) & 0x3F_FFFF;
        let format = ((cnt >> 29) & 3) as u8;
        let repeat = (cnt >> 27) & 3;
        let (total, loop_start) = match format {
            0 => (4 * (pnt + len), 4 * pnt),
            1 => (2 * (pnt + len), 2 * pnt),
            2 => (8 * (pnt + len).saturating_sub(1), 8 * pnt.saturating_sub(1)),
            _ => (0, 0),
        };
        self.ch[n] = Channel {
            on: true,
            hung: format != 3 && pnt + len < 4,
            delay: match format {
                3 => 1,
                2 => 11,
                _ => 3,
            },
            format,
            sad,
            total,
            loop_start,
            one_shot: format != 3 && repeat == 2,
            lfsr: 0x7FFF,
            ..Channel::default()
        };
    }

    /// Channel `n`'s Start bit was cleared.
    pub fn stop(&mut self, n: usize) {
        self.ch[n] = Channel::default();
    }

    /// Capture unit `x`'s Start bit went 0 -> 1.
    pub fn start_capture(&mut self, x: usize) {
        self.cap[x] = Capture { on: true, acc: 0, pos: 0 };
    }

    pub fn stop_capture(&mut self, x: usize) {
        self.cap[x].on = false;
    }

    /// The ARM7 cycle the next output sample is due at.
    pub fn next_due(&self) -> u64 {
        due(self.out_n)
    }

    /// Output samples made since power-on.
    pub fn made(&self) -> u64 {
        self.out_n
    }

    /// The samples output since the last call, at [`OUT_HZ`].
    pub fn drain(&mut self, into: &mut Vec<[i16; 2]>) {
        into.append(&mut self.out);
    }

    /// Run the hardware to ARM7 cycle `now`, emitting the output samples due by then.
    pub fn run(&mut self, now: u64, bus: &mut dyn SoundBus) {
        while self.at < now {
            let next = due(self.out_n);
            let t = next.min(now);
            if t > self.at {
                self.advance(t - self.at, bus);
                self.at = t;
            }
            if self.at >= next {
                let s = self.output(bus);
                self.out.push(s);
                self.out_n += 1;
                if self.out.len() > OUT_CAP {
                    self.out.drain(..OUT_HZ as usize);
                }
            }
        }
    }

    fn advance(&mut self, cycles: u64, bus: &mut dyn SoundBus) {
        for n in 0..16 {
            let c = &mut self.ch[n];
            if !c.on {
                continue;
            }
            let p = Channel::period(bus, n);
            c.acc += cycles;
            let k = c.acc / p;
            c.acc %= p;
            c.step(n, k, bus);
        }
        for x in 0..2 {
            if !self.cap[x].on {
                continue;
            }
            let p = Channel::period(bus, 1 + 2 * x);
            self.cap[x].acc += cycles;
            let k = self.cap[x].acc / p;
            self.cap[x].acc %= p;
            for _ in 0..k {
                if !self.capture(x, bus) {
                    break;
                }
            }
        }
    }

    /// Channel `n` after its volume (16.11), or None when it outputs nothing.
    fn volume(&self, n: usize, bus: &dyn SoundBus) -> Option<i64> {
        let c = &self.ch[n];
        if !c.on || c.hung || c.delay > 0 {
            return None;
        }
        let cnt = bus.reg(0x400 + n as u32 * 0x10) as u32;
        let div = [0, 1, 2, 4][((cnt >> 8) & 3) as usize];
        Some(((c.sample as i64) << 4 >> div) * n7(cnt))
    }

    /// Panned to (left, right), rounded down to 16.8.
    fn pan(v: i64, n: usize, bus: &dyn SoundBus) -> (i64, i64) {
        let p = n7((bus.reg(0x402 + n as u32 * 0x10) as u32) & 0x7F);
        ((v * (128 - p)) >> 10, (v * p) >> 10)
    }

    /// The two mixers (20.8) plus the panned channels 1 and 3, and channels 0 and 2 after their
    /// volume and any addition (for capture).
    fn mix(&self, bus: &dyn SoundBus) -> Mix {
        let sc = bus.reg(0x500) as u32;
        let capcnt = bus.reg(0x508) as u32;
        let add = [capcnt & 0x81 == 0x81, (capcnt >> 8) & 0x81 == 0x81];
        let excluded = [sc & 0x1000 != 0, sc & 0x2000 != 0]; // ch1, ch3 not to the mixer
        let mut mixer = [0i64; 2];
        let mut bypass = [(0, 0); 2];
        let mut cap_src = [None; 2];
        for n in 0..16 {
            let mut v = self.volume(n, bus);
            if n == 0 || n == 2 {
                let x = n / 2;
                let b = self.volume(n + 1, bus);
                if add[x] {
                    // capture side: plain ch(b) when ch(a) is off
                    cap_src[x] = match (v, b) {
                        (Some(a), Some(b)) => Some(a + b),
                        (a, b) => a.or(b),
                    };
                    if let (Some(a), Some(b)) = (v, b)
                        && !excluded[x]
                    {
                        v = Some(a + b);
                    }
                } else {
                    cap_src[x] = v;
                }
            }
            let Some(v) = v else { continue };
            let (l, r) = Self::pan(v, n, bus);
            if n == 1 || n == 3 {
                bypass[n / 2] = (l, r);
                if excluded[n / 2] || add[n / 2] {
                    continue;
                }
            }
            mixer[0] += l;
            mixer[1] += r;
        }
        (mixer, bypass, cap_src)
    }

    fn output(&self, bus: &dyn SoundBus) -> [i16; 2] {
        let sc = bus.reg(0x500) as u32;
        let bias = (bus.reg(0x504) & 0x3FF) as i64;
        let (mixer, bypass, _) = self.mix(bus);
        let master = if sc & 0x8000 != 0 { n7(sc) } else { 0 };
        let side = |s: usize, sel: u32| -> i16 {
            let pick = |(l, r): (i64, i64)| if s == 0 { l } else { r };
            let v = match sel {
                0 => mixer[s],
                1 => pick(bypass[0]),
                2 => pick(bypass[1]),
                _ => pick(bypass[0]) + pick(bypass[1]),
            };
            let dac = ((v * master) >> 21) + bias;
            ((dac.clamp(0, 0x3FF) - 0x200) * 64) as i16
        };
        [side(0, (sc >> 8) & 3), side(1, (sc >> 10) & 3)]
    }

    /// One capture sample for unit `x`; false when a one-shot capture has ended.
    fn capture(&mut self, x: usize, bus: &mut dyn SoundBus) -> bool {
        let cnt = (bus.reg(0x508) >> (8 * x)) as u32 & 0xFF;
        let (mixer, _, cap_src) = self.mix(bus);
        // 16.8
        let v = if cnt & 2 == 0 {
            mixer[x].clamp(-0x80_0000, 0x7F_FFFF)
        } else {
            let a = cap_src[x].unwrap_or(0) >> 3; // 16.11 -> 16.8, not clipped
            if cnt & 1 != 0 {
                // Overflow bug: ANDed with FFFFh (sign lost)
                ((a >> 8) as u16 as i16 as i64) << 8 | (a & 0xFF)
            } else {
                let b = self.volume(1 + 2 * x, bus).unwrap_or(0);
                if a < 0 && b < 0 { -0x8000 << 8 } else { a.clamp(-0x80_0000, 0x7F_FFFF) }
            }
        };
        let pcm8 = cnt & 8 != 0;
        let (v, frac_bits) = if pcm8 { (v, 16) } else { (v, 8) };
        // The fraction's MSB set: round towards zero; then the fraction is discarded.
        let msb = (v >> (frac_bits - 1)) & 1 != 0;
        let int = if msb && v < 0 { -((-v) >> frac_bits) } else { v >> frac_bits };
        let base = 0x510 + 8 * x as u32;
        let dad = (bus.reg(base) as u32 | (bus.reg(base + 2) as u32) << 16) & 0x07FF_FFFC;
        let len = (bus.reg(base + 4) as u32).max(1) * 4;
        let c = &mut self.cap[x];
        if pcm8 {
            bus.write8(dad + c.pos, int as i8 as u8);
            c.pos += 1;
        } else {
            bus.write16(dad + c.pos, int as i16 as u16);
            c.pos += 2;
        }
        if c.pos >= len {
            c.pos = 0;
            if cnt & 4 != 0 {
                c.on = false;
                bus.set_reg(0x508, 0, 0x80 << (8 * x));
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 64K of memory at 2000000h and the sound registers.
    struct Bus {
        regs: Vec<u16>,
        mem: Vec<u8>,
    }

    impl Bus {
        fn new() -> Self {
            Bus { regs: vec![0; 0x90], mem: vec![0; 0x1_0000] }
        }
        fn set32(&mut self, off: u32, v: u32) {
            self.regs[(off as usize - 0x400) / 2] = v as u16;
            self.regs[(off as usize - 0x400) / 2 + 1] = (v >> 16) as u16;
        }
    }

    impl SoundBus for Bus {
        fn reg(&self, off: u32) -> u16 {
            self.regs[(off as usize - 0x400) / 2]
        }
        fn set_reg(&mut self, off: u32, v: u16, mask: u16) {
            let r = &mut self.regs[(off as usize - 0x400) / 2];
            *r = (*r & !mask) | (v & mask);
        }
        fn read16(&mut self, addr: u32) -> u16 {
            let a = (addr & 0xFFFE) as usize;
            u16::from_le_bytes([self.mem[a], self.mem[a + 1]])
        }
        fn write16(&mut self, addr: u32, v: u16) {
            let a = (addr & 0xFFFE) as usize;
            self.mem[a..a + 2].copy_from_slice(&v.to_le_bytes());
        }
        fn write8(&mut self, addr: u32, v: u8) {
            self.mem[(addr & 0xFFFF) as usize] = v;
        }
    }

    const ONE_SHOT: u32 = 2 << 27;
    const LOOP: u32 = 1 << 27;
    const START: u32 = 1 << 31;

    /// Channel `n`: control, source 2000000h + `src`, timer, PNT, LEN; started.
    #[allow(clippy::too_many_arguments)]
    fn play(s: &mut Sound, b: &mut Bus, n: usize, cnt: u32, src: u32, tmr: u16, pnt: u16, len: u32) {
        let base = 0x400 + n as u32 * 0x10;
        b.set32(base, cnt | START);
        b.set32(base + 4, 0x0200_0000 + src);
        b.set32(base + 8, tmr as u32 | (pnt as u32) << 16);
        b.set32(base + 0xC, len);
        s.start(n, b);
    }

    fn busy(b: &Bus, n: usize) -> bool {
        b.reg(0x402 + n as u32 * 0x10) & 0x8000 != 0
    }

    #[test]
    fn one_shot_pcm8_clears_busy_at_the_begin_of_its_last_sample() {
        let (mut s, mut b) = (Sound::default(), Bus::new());
        // 4+4 words of PCM8 = 32 samples at timer -100h (200h cycles a sample); 3 samples of
        // delay, so the last sample starts at overflow 3 + 31.
        play(&mut s, &mut b, 0, ONE_SHOT, 0, 0xFF00, 4, 4);
        s.run((3 + 31) * 0x200 - 1, &mut b);
        assert!(busy(&b, 0));
        s.run((3 + 31) * 0x200, &mut b);
        assert!(!busy(&b, 0));
    }

    #[test]
    fn formats_count_samples_per_word_and_short_or_looped_sounds_stay_busy() {
        let (mut s, mut b) = (Sound::default(), Bus::new());
        play(&mut s, &mut b, 1, ONE_SHOT | 1 << 29, 0, 0xFFFF, 0, 8); // PCM16: 16 samples
        play(&mut s, &mut b, 2, ONE_SHOT | 2 << 29, 0, 0xFFFF, 0, 8); // ADPCM: 8*7, 11 delay
        play(&mut s, &mut b, 3, ONE_SHOT, 0, 0xFFFF, 1, 2); // 3 words: hangs
        play(&mut s, &mut b, 4, LOOP, 0, 0xFFFF, 4, 4);
        play(&mut s, &mut b, 8, ONE_SHOT | 3 << 29, 0, 0xFFFF, 0, 0); // PSG: for ever
        s.run(2 * (3 + 15) - 1, &mut b);
        assert!(busy(&b, 1));
        s.run(2 * (3 + 15), &mut b);
        assert!(!busy(&b, 1));
        s.run(2 * (11 + 55) - 1, &mut b);
        assert!(busy(&b, 2));
        s.run(2 * (11 + 55), &mut b);
        assert!(!busy(&b, 2));
        s.run(1_000_000, &mut b);
        assert!(busy(&b, 3) && busy(&b, 4) && busy(&b, 8));
    }

    #[test]
    fn adpcm_decodes_as_gbatek_says_and_reloads_its_loop_state() {
        let (mut s, mut b) = (Sound::default(), Bus::new());
        // Header: PCM 0, index 0. Nibbles 7 (+7/8+7/4+7/2+7 = 0+1+3+7 = 11, index 0+8 = 8) then
        // 0x8 (minus 16/8 = 2).
        b.write16(0, 0);
        b.write16(2, 0);
        b.mem[4] = 0x87;
        play(&mut s, &mut b, 0, LOOP | 2 << 29, 0, 0xFFFF, 1, 3); // loop at sample 0
        s.run(2 * 11, &mut b);
        assert_eq!(s.ch[0].sample, 11, "t=7: 7/8=0 + 7/4=1 + 7/2=3 + 7");
        assert_eq!(s.ch[0].index, 8);
        s.run(2 * 12, &mut b);
        assert_eq!(s.ch[0].sample, 11 - 2);
        // After 24 samples (3 data words) the loop returns to sample 0 with PCM 0 / index 0.
        s.run(2 * (11 + 24), &mut b);
        assert_eq!((s.ch[0].pos, s.ch[0].sample, s.ch[0].index), (0, 11, 8));
    }

    #[test]
    fn psg_duty_and_noise_follow_gbatek() {
        let (mut s, mut b) = (Sound::default(), Bus::new());
        play(&mut s, &mut b, 8, 3 << 29 | 1 << 24, 0, 0xFFFF, 0, 0); // 25%: "______--"
        let mut levels = Vec::new();
        for t in 1..=9u64 {
            s.run(2 * t, &mut b);
            levels.push(s.ch[8].sample > 0);
        }
        assert_eq!(levels, [false, false, false, false, false, false, true, true, false]);
        play(&mut s, &mut b, 14, 3 << 29, 0, 0xFFFF, 0, 0);
        let mut x = 0x7FFFu16;
        let start = s.at;
        for t in 1..=40u64 {
            s.run(start + 2 * t, &mut b);
            let carry = x & 1;
            x >>= 1;
            if carry != 0 {
                x ^= 0x6000;
            }
            assert_eq!(s.ch[14].sample < 0, carry != 0, "step {t}");
        }
    }

    #[test]
    fn the_mixer_follows_the_bit_width_table() {
        let (mut s, mut b) = (Sound::default(), Bus::new());
        for a in (0..16).step_by(2) {
            b.write16(a, 0x7FFF);
        }
        b.set32(0x500, 0x807F); // master 127 (N=128), enabled
        b.set32(0x504, 0x200);
        // Volume 127, div 1, pan 127 (all right): +7FFFh on the right = 1FFh above the bias.
        play(&mut s, &mut b, 0, LOOP | 1 << 29 | 127 | 127 << 16, 0, 0xFFFF, 0, 4);
        s.run(due(1) + 10, &mut b);
        s.out.clear();
        s.run(due(3), &mut b);
        let [l, r] = s.out[0];
        assert_eq!(l, 0);
        assert_eq!(r, 0x1FF * 64);
        // Master volume 64 halves it: 7FFFh*128/128/64*64/128 = FFh.
        b.set32(0x500, 0x8040);
        s.out.clear();
        s.run(due(5), &mut b);
        assert_eq!(s.out[0][1], 0xFF * 64);
        // Master disabled: the bias alone.
        b.set32(0x500, 0x007F);
        s.out.clear();
        s.run(due(7), &mut b);
        assert_eq!(s.out[0], [0, 0]);
    }

    #[test]
    fn capture_writes_the_mixer_and_stops_after_a_one_shot_buffer() {
        let (mut s, mut b) = (Sound::default(), Bus::new());
        for a in (0..16).step_by(2) {
            b.write16(a, 0x4000);
        }
        b.set32(0x500, 0x807F);
        play(&mut s, &mut b, 0, LOOP | 1 << 29 | 127 | 64 << 16, 0, 0xFFFF, 0, 4);
        // Capture 0: left mixer, one-shot, PCM16, 2 words at 2001000h, timer of channel 1.
        b.set32(0x510, 0x0200_1000);
        b.set32(0x514, 2);
        b.set32(0x418, 0xFFF0);
        b.set_reg(0x508, 0x84, 0xFF);
        s.start_capture(0);
        s.run(2 * 16 * 10, &mut b);
        assert_eq!(b.reg(0x508) & 0x80, 0, "one-shot capture ended");
        // 4000h * 128/128 * (128-64)/128 = 2000h on the left.
        assert_eq!(b.read16(0x0200_1006), 0x2000);
    }
}
