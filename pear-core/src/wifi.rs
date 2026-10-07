//! The wifi hardware as the ARM7 sees it at 04800000h-0480FFFFh (GBATEK "DS Wifi I/O Map",
//! "DS Wifi Baseband Chip (BB)", "DS Wifi RF Chip", "DS Wifi Unused Registers"). Nothing is ever
//! sent or received: this is the register file, the 8K wifi RAM, and the BB and RF serial ports,
//! enough for a game's wifi driver to find a working, idle chip. Without it the driver's
//! register checks fail and games report a communication error (Pokémon Diamond's main menu).
//!
//! Region layout, repeated in both 32K halves (WS0 at 4800000h, WS1 at 4808000h): registers at
//! 0000h-0FFFh with mirrors at 1000h, 6000h and 7000h, unused (FFFFh) at 2000h-3FFFh, RAM at
//! 4000h-5FFFh. 8-bit writes are ignored (GBATEK: "cannot be written to by STRB opcodes").
//! Unlisted ports read FFFFh, as on the original DS.
//!
//! Not modelled: transmission and reception, beacons, multiplay, the microsecond compare and
//! beacon-count IRQs, W_RXBUF gap skipping, POWCNT2 gating.

const ARM7_HZ: u64 = crate::nds::ARM7_HZ as u64;

/// Read/write masks and reset values of the plain storage registers (offset, mask, init).
const REGS: &[(u16, u16, u16)] = &[
    (0x004, 0x9FFF, 0), (0x006, 0x007F, 0), (0x008, 0xFFFF, 0), (0x00A, 0xFFFF, 0),
    (0x012, 0xFFFF, 0), (0x018, 0xFFFF, 0), (0x01A, 0xFFFF, 0), (0x01C, 0xFFFF, 0),
    (0x020, 0xFFFF, 0), (0x022, 0xFFFF, 0), (0x024, 0xFFFF, 0), (0x028, 0x000F, 0),
    (0x02A, 0x07FF, 0), (0x02C, 0xFFFF, 0x0707), (0x02E, 0x0001, 0), (0x030, 0xFF0E, 0),
    (0x032, 0xFFFF, 0), (0x036, 0x0003, 0x0001), (0x038, 0x0007, 0x0003), (0x048, 0x0003, 0),
    (0x050, 0xFFFF, 0x4000), (0x052, 0xFFFF, 0x4800), (0x056, 0x0FFF, 0), (0x058, 0x1FFE, 0),
    (0x05A, 0x0FFF, 0), (0x05C, 0x0FFF, 0), (0x062, 0x1FFE, 0), (0x064, 0x0FFF, 0),
    (0x068, 0x1FFE, 0), (0x06C, 0x0FFF, 0), (0x074, 0x1FFE, 0), (0x076, 0x0FFF, 0),
    (0x080, 0xFFFF, 0), (0x084, 0x00FF, 0), (0x088, 0x00FF, 0), (0x08C, 0x03FF, 0x0064),
    (0x08E, 0x00FF, 0), (0x090, 0xFFFF, 0), (0x094, 0xFFFF, 0), (0x09C, 0xFFFF, 0x0050),
    (0x0A0, 0xFFFF, 0), (0x0A4, 0xFFFF, 0), (0x0A8, 0xFFFF, 0), (0x0BC, 0x0003, 0x0001),
    (0x0C0, 0xFFFF, 0), (0x0C4, 0xFFFF, 0), (0x0D0, 0x1FFF, 0x0401), (0x0D4, 0x0003, 0x0001),
    (0x0D8, 0x0FFF, 0x0004), (0x0DA, 0xFFFF, 0x0602), (0x0E0, 0x000F, 0x0008),
    (0x0E8, 0x0001, 0), (0x0EA, 0x0001, 0), (0x0EC, 0x3F1F, 0x3F03), (0x0EE, 0x0001, 0x0001),
    (0x0F0, 0xFC00, 0xFC00), (0x0F2, 0xFFFF, 0xFFFF), (0x0F4, 0xFFFF, 0xFFFF),
    (0x0F6, 0xFFFF, 0xFFFF), (0x10C, 0xFFFF, 0), (0x110, 0xFFFF, 0), (0x118, 0xFFFF, 0),
    (0x11C, 0xFFFF, 0), (0x120, 0x81FF, 0x0048), (0x122, 0xFFFF, 0x4840), (0x124, 0xFFFF, 0),
    (0x128, 0xFFFF, 0), (0x130, 0x0FFF, 0x0142), (0x132, 0x8FFF, 0x8064),
    (0x134, 0xFFFF, 0xFFFF), (0x140, 0xFFFF, 0), (0x142, 0xFFFF, 0x2443),
    (0x144, 0x00FF, 0x0042), (0x146, 0x00FF, 0x0016), (0x148, 0x00FF, 0x0016),
    (0x14A, 0x00FF, 0x0016), (0x14C, 0xFFFF, 0x162C), (0x150, 0xFF3F, 0x0204),
    (0x154, 0x7A7F, 0x0058), (0x160, 0x4100, 0x0100), (0x168, 0x800F, 0x800D),
    (0x17C, 0xFFFF, 0x0800), (0x17E, 0xFFFF, 0xC008), (0x184, 0x413F, 0x0018),
    (0x190, 0xFFFF, 0), (0x194, 0x0007, 0), (0x198, 0x000F, 0), (0x1A0, 0x0933, 0),
    (0x1A2, 0x0003, 0x0001), (0x1A4, 0xFFFF, 0), (0x1AA, 0xFFFF, 0), (0x1AE, 0xFFFF, 0),
    (0x1B0, 0x00FF, 0), (0x1B2, 0xFFFF, 0), (0x1B4, 0x00FF, 0), (0x1B6, 0xFFFF, 0),
    (0x1B8, 0x00FF, 0), (0x1BA, 0x00FF, 0), (0x1BC, 0xFFFF, 0), (0x1BE, 0xFFFF, 0),
    (0x1C0, 0x00FF, 0), (0x1D0, 0xFF00, 0), (0x1D2, 0xFFFF, 0), (0x1D4, 0xFFFF, 0),
    (0x1D6, 0xFFFF, 0), (0x1D8, 0xFFFF, 0), (0x1DA, 0xFFFF, 0), (0x1DC, 0xFFFF, 0),
    (0x1DE, 0xFFFF, 0), (0x1F0, 0x0003, 0), (0x220, 0xFFFF, 0), (0x224, 0x0003, 0x0003),
    (0x230, 0x00FF, 0x0047), (0x234, 0x0EFF, 0x0EFF), (0x238, 0xFFFF, 0), (0x244, 0xFFFF, 0),
    (0x248, 0xFFFF, 0), (0x278, 0xFFFF, 0x000F), (0x2A0, 0xFFFF, 0), (0x2B4, 0x0103, 0),
    (0x2C0, 0x0001, 0), (0x2F0, 0xFFFF, 0), (0x2F2, 0xFFFF, 0), (0x2F4, 0xFFFF, 0),
    (0x2F6, 0xFFFF, 0),
];

/// Read-only ports with a fixed value (offset, value).
const FIXED: &[(u16, u16)] = &[
    (0x000, 0x1440), // W_ID: original DS
    (0x034, 0), (0x054, 0), (0x098, 0), (0x0B6, 0), (0x0B8, 0), (0x0BA, 0), (0x0C8, 0),
    (0x100, 0), (0x102, 0), (0x104, 0), (0x106, 0), (0x126, 0x0080), (0x12A, 0x1000),
    (0x15E, 0), // W_BB_BUSY: transfers finish at once
    (0x16A, 0x0001), (0x170, 0), (0x172, 0), (0x174, 0), (0x176, 0),
    (0x180, 0), // W_RF_BUSY
    (0x19C, 0x0004), (0x1A8, 0), (0x1AC, 0), (0x1C4, 0), (0x204, 0), (0x208, 0), (0x210, 0),
    (0x214, 0x0009), (0x23C, 0), (0x24C, 0), (0x24E, 0), (0x250, 0),
    (0x254, 0xFFFF), // W_CONFIG_254h reads FFFFh on the original DS
    (0x258, 0), (0x25C, 0), (0x260, 0x0FEF), (0x264, 0), (0x268, 0x0005), (0x270, 0),
    (0x274, 0x0001), (0x27C, 0x000A), (0x290, 0xFFFF), (0x2A2, 0x7FFF), (0x2A4, 0),
    (0x2AC, 0x0038), (0x2B8, 0), (0x2C4, 0x000A), (0x2C8, 0), (0x2CC, 0),
];

const W_IF: usize = 0x010;
const W_IE: usize = 0x012;
const W_POWERSTATE: usize = 0x03C;
const W_POWERFORCE: usize = 0x040;
const W_TXREQ_READ: usize = 0x0B0;
const W_US_COUNTCNT: usize = 0x0E8;
const W_POWER_US: usize = 0x036;

/// The BB chip (Mitsumi MM3155): which of its 69h registers are R/W, and the fixed values of
/// the read-only ones.
fn bb_writable(i: u8) -> bool {
    matches!(i, 0x01..=0x0C | 0x13..=0x15 | 0x1B..=0x26 | 0x28..=0x4C | 0x4E..=0x5C | 0x62 | 0x63
        | 0x65 | 0x67 | 0x68)
}

#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Wifi {
    regs: Vec<u16>,
    ram: Vec<u8>,
    bb: Vec<u8>,
    rf: Vec<u32>,
    bb_read: u16,
    /// W_RANDOM: the latched value, the generator's state and the ARM7 cycle it was taken at.
    rand_latch: u16,
    rand: u16,
    rand_at: u64,
    /// W_US_COUNT: the count at ARM7 cycle `us_at`, while it runs.
    us: u64,
    us_at: u64,
}

impl Default for Wifi {
    fn default() -> Self {
        let mut regs = vec![0xFFFFu16; 0x800];
        for &(o, _, init) in REGS {
            regs[o as usize / 2] = init;
        }
        for &(o, v) in FIXED {
            regs[o as usize / 2] = v;
        }
        regs[W_IF / 2] = 0;
        regs[W_POWERSTATE / 2] = 0x0200;
        regs[W_POWERFORCE / 2] = 0;
        regs[W_TXREQ_READ / 2] = 0x0010;
        for o in [0x0F8, 0x0FA, 0x0FC, 0x0FE] {
            regs[o / 2] = 0;
        }
        Wifi {
            regs,
            ram: vec![0; 0x2000],
            bb: vec![0; 0x100],
            rf: vec![0; 0x20],
            bb_read: 0,
            rand_latch: 0,
            rand: 0x7FF,
            rand_at: 0,
            us: 0,
            us_at: 0,
        }
    }
}

fn mask_of(o: usize) -> Option<u16> {
    REGS.iter().find(|r| r.0 as usize == o).map(|r| r.1)
}

impl Wifi {
    fn reg(&self, o: usize) -> u16 {
        self.regs[o / 2]
    }

    fn us_running(&self) -> bool {
        self.reg(W_US_COUNTCNT) & 1 != 0 && self.reg(W_POWER_US) & 1 == 0
    }

    fn us_now(&self, now: u64) -> u64 {
        if self.us_running() {
            self.us + (now - self.us_at) * 1_000_000 / ARM7_HZ
        } else {
            self.us
        }
    }

    /// Bring W_US_COUNT up to `now` (before anything that starts, stops or sets it).
    fn us_sync(&mut self, now: u64) {
        let v = self.us_now(now);
        // Keep the remainder: advance the base by whole microseconds only.
        if self.us_running() {
            let whole = (v - self.us) * ARM7_HZ / 1_000_000;
            self.us_at += whole;
        } else {
            self.us_at = now;
        }
        self.us = v;
    }

    fn rand_step(&mut self, now: u64) {
        // X = (X AND 1) XOR (X ROL 1) within 11 bits, once per 33.51MHz cycle; the sequence
        // repeats after 5FDh steps.
        let steps = (now - self.rand_at) % 0x5FD;
        for _ in 0..steps {
            let x = self.rand;
            self.rand = ((x & 1) ^ ((x << 1 | x >> 10) & 0x7FF)) & 0x7FF;
        }
        self.rand_at = now;
    }

    fn bb_value(&self, i: u8) -> u8 {
        match i {
            0x00 => 0x6D,
            0x5D => 0x01,
            0x64 => 0xFF,
            _ if bb_writable(i) => self.bb[i as usize],
            _ => 0,
        }
    }

    fn reg_read(&mut self, o: usize, now: u64) -> u16 {
        match o {
            0x044 => {
                self.rand_step(now);
                std::mem::replace(&mut self.rand_latch, self.rand)
            }
            0x060 => {
                let a = self.reg(0x058) as usize & 0x1FFE;
                let v = u16::from_le_bytes([self.ram[a], self.ram[a + 1]]);
                let (begin, end) = (self.reg(0x050) as usize & 0x1FFE, self.reg(0x052) as usize & 0x1FFE);
                let mut next = a + 2;
                if next == end {
                    next = begin;
                }
                self.regs[0x058 / 2] = (next & 0x1FFE) as u16;
                if self.reg(0x05C) != 0 {
                    self.regs[0x05C / 2] -= 1;
                }
                v
            }
            0x078 => self.reg(0x068),
            0x0F8 | 0x0FA | 0x0FC | 0x0FE => (self.us_now(now) >> ((o - 0x0F8) * 8)) as u16,
            0x15C => self.bb_read,
            0x178 => self.reg(0x17C),
            _ => self.reg(o),
        }
    }

    fn reg_write(&mut self, o: usize, v: u16, now: u64) {
        match o {
            W_IF => self.regs[o / 2] &= !v,
            0x21C => self.regs[W_IF / 2] |= v & 0xFBFF,
            W_POWERSTATE => {
                let s = &mut self.regs[o / 2];
                *s = (*s & !0x0003) | (v & 0x0003);
                if v & 2 != 0 {
                    // A queued power-up completes at once, with the wakeup interrupt.
                    *s &= !0x0202;
                    self.regs[W_IF / 2] |= 1 << 11;
                }
            }
            W_POWERFORCE => {
                self.regs[o / 2] = v & 0x8001;
                if v & 0x8000 != 0 {
                    let s = &mut self.regs[W_POWERSTATE / 2];
                    *s = (*s & !0x0200) | (v & 1) << 9;
                }
            }
            0x070 => {
                let a = self.reg(0x068) as usize & 0x1FFE;
                self.ram[a..a + 2].copy_from_slice(&v.to_le_bytes());
                self.regs[0x068 / 2] = ((a + 2) & 0x1FFE) as u16;
                if self.reg(0x06C) != 0 {
                    self.regs[0x06C / 2] -= 1;
                }
            }
            0x0AC => self.regs[W_TXREQ_READ / 2] &= !v & 0x1F,
            0x0AE => self.regs[W_TXREQ_READ / 2] |= v & 0x1F,
            0x0F8 | 0x0FA | 0x0FC | 0x0FE => {
                self.us_sync(now);
                let sh = (o - 0x0F8) * 8;
                self.us = (self.us & !(0xFFFF << sh)) | (v as u64) << sh;
            }
            0x158 => {
                let i = v as u8;
                match v >> 12 {
                    5 if bb_writable(i) => self.bb[i as usize] = self.reg(0x15A) as u8,
                    6 => self.bb_read = self.bb_value(i) as u16,
                    _ => {}
                }
            }
            0x15A => self.regs[o / 2] = v,
            0x17C => {
                self.regs[o / 2] = v;
                // Type 2 (firmware[040h] = 2): 2+16 data bits, a 5-bit index, read/write.
                let i = (v as usize >> 2) & 0x1F;
                if v & 0x80 != 0 {
                    let d = self.rf[i];
                    self.regs[0x17E / 2] = d as u16;
                    self.regs[0x17C / 2] = (v & !3) | (d >> 16) as u16 & 3;
                } else {
                    self.rf[i] = ((v as u32 & 3) << 16) | self.reg(0x17E) as u32;
                }
            }
            W_US_COUNTCNT | W_POWER_US => {
                self.us_sync(now);
                self.regs[o / 2] = v & mask_of(o).unwrap();
                self.us_at = now;
            }
            _ => {
                if let Some(m) = mask_of(o) {
                    let r = &mut self.regs[o / 2];
                    *r = (*r & !m) | (v & m);
                }
            }
        }
    }

    /// Read a halfword at `addr` (in 04800000h-0480FFFFh) at ARM7 cycle `now`.
    pub fn read16(&mut self, addr: u32, now: u64) -> u16 {
        let o = addr as usize & 0x7FFE;
        match o {
            0x2000..=0x3FFF => 0xFFFF,
            0x4000..=0x5FFF => u16::from_le_bytes([self.ram[o - 0x4000], self.ram[o - 0x4000 + 1]]),
            _ => self.reg_read(o & 0xFFF, now),
        }
    }

    /// Write a halfword at `addr` at ARM7 cycle `now`.
    pub fn write16(&mut self, addr: u32, v: u16, now: u64) {
        let o = addr as usize & 0x7FFE;
        match o {
            0x2000..=0x3FFF => {}
            0x4000..=0x5FFF => self.ram[o - 0x4000..o - 0x4000 + 2].copy_from_slice(&v.to_le_bytes()),
            _ => self.reg_write(o & 0xFFF, v, now),
        }
    }

    /// Whether the wifi IRQ line (ARM7 IE/IF bit 24) is up: W_IE AND W_IF.
    pub fn irq(&self) -> bool {
        self.reg(W_IF) & self.reg(W_IE) != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: u32 = 0x0480_8000;

    #[test]
    fn registers_keep_only_their_writable_bits() {
        let mut w = Wifi::default();
        assert_eq!(w.read16(BASE, 0), 0x1440);
        w.write16(BASE + 0x006, 0xFFFF, 0);
        assert_eq!(w.read16(BASE + 0x006, 0), 0x007F);
        w.write16(BASE + 0x058, 0xFFFF, 0);
        assert_eq!(w.read16(BASE + 0x058, 0), 0x1FFE);
        // Mirrors in WS0, and an unlisted port.
        assert_eq!(w.read16(0x0480_1006, 0), 0x007F);
        assert_eq!(w.read16(BASE + 0x300, 0), 0xFFFF);
    }

    #[test]
    fn the_baseband_chip_answers_over_its_serial_port() {
        let mut w = Wifi::default();
        w.write16(BASE + 0x158, 0x6000, 0);
        assert_eq!(w.read16(BASE + 0x15C, 0), 0x6D);
        w.write16(BASE + 0x15A, 0x9E, 0);
        w.write16(BASE + 0x158, 0x5001, 0);
        w.write16(BASE + 0x158, 0x6001, 0);
        assert_eq!(w.read16(BASE + 0x15C, 0), 0x9E);
        // 0Dh is not writable.
        w.write16(BASE + 0x158, 0x500D, 0);
        w.write16(BASE + 0x158, 0x600D, 0);
        assert_eq!(w.read16(BASE + 0x15C, 0), 0);
        assert_eq!(w.read16(BASE + 0x15E, 0), 0);
    }

    #[test]
    fn rf_registers_read_back_and_the_counter_counts_microseconds() {
        let mut w = Wifi::default();
        w.write16(BASE + 0x17E, 0x1234, 0);
        w.write16(BASE + 0x17C, 3 << 2 | 2, 0);
        w.write16(BASE + 0x17E, 0, 0);
        w.write16(BASE + 0x17C, 3 << 2 | 0x80, 0);
        assert_eq!(w.read16(BASE + 0x17E, 0), 0x1234);
        assert_eq!(w.read16(BASE + 0x17C, 0) & 3, 2);

        w.write16(BASE + 0x036, 0, 0);
        w.write16(BASE + 0x0E8, 1, 0);
        let one_second = ARM7_HZ;
        assert_eq!(w.read16(BASE + 0x0F8, one_second) as u32 | (w.read16(BASE + 0x0FA, one_second) as u32) << 16, 1_000_000);
    }

    #[test]
    fn random_values_change_and_stay_in_11_bits() {
        let mut w = Wifi::default();
        let a = w.read16(BASE + 0x044, 100);
        let b = w.read16(BASE + 0x044, 257);
        let c = w.read16(BASE + 0x044, 999);
        assert!(b != c && a | b | c < 0x800);
    }
}
