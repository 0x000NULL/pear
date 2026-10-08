//! The ARM7's SPI bus (SPICNT 40001C0h, SPIDATA 40001C2h) and its three devices: the power
//! management chip, the firmware FLASH and the touch screen controller. Transfers complete
//! instantly (the busy flag always reads 0); the optional IRQ fires at once.
//!
//! Sources: GBATEK "DS Serial Peripheral Interface Bus (SPI)", "DS Power Management Device",
//! "DS Firmware Serial Flash Memory", "DS Touch Screen Controller (TSC)".

use crate::firmware::CAL_ADC_PER_PIXEL;

/// IF bit 23: SPI bus ready.
pub const IRQ_SPI: u32 = 1 << 23;

/// The firmware chip's JEDEC ID (ST M45PE20, 256K, as in the original DS).
const FLASH_ID: [u8; 3] = [0x20, 0x40, 0x12];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
enum FlashCmd {
    #[default]
    None,
    /// READ / FAST (with its dummy byte) / PP / PW / PE / SE, collecting the 3 address bytes.
    Address { op: u8, got: u8 },
    /// FAST's dummy byte after the address.
    Dummy,
    Read,
    Program,
    Write,
    Status,
    Id(u8),
    /// A command with nothing more to transfer.
    Done,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
struct Flash {
    cmd: FlashCmd,
    addr: u32,
    /// Write Enable Latch.
    wel: bool,
    /// Deep power-down: everything but RDP is ignored.
    asleep: bool,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
struct PowerMan {
    /// The index byte of the current access (bit 7 = read), once received.
    index: Option<u8>,
    /// Registers 0-3 (the original DS mirrors 4-7Fh onto them).
    regs: [u8; 4],
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
struct Tsc {
    /// Reply bits still to shift out, MSB first (the dummy bit, then the conversion result).
    out: u16,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Spi {
    pub cnt: u16,
    pub data: u8,
    /// A device is selected (chip select held from a previous transfer).
    selected: Option<u16>,
    flash: Flash,
    power: PowerMan,
    tsc: Tsc,
    /// The pen: Some((x, y)) in bottom-screen pixels when the screen is touched.
    pub touch: Option<(u8, u8)>,
    /// The firmware FLASH was programmed or erased since the host last took this flag (a host
    /// keeps the image across sessions). Not part of a save state.
    #[cfg_attr(feature = "savestate", serde(skip))]
    pub firmware_written: bool,
}

impl Default for Spi {
    fn default() -> Self {
        Spi {
            cnt: 0,
            data: 0,
            selected: None,
            flash: Flash::default(),
            // Sound amplifier on, both backlights on.
            power: PowerMan { index: None, regs: [0x0D, 0, 0, 0] },
            tsc: Tsc::default(),
            touch: None,
            firmware_written: false,
        }
    }
}

impl Spi {
    pub fn read_cnt(&self) -> u16 {
        self.cnt & 0xCF03
    }

    pub fn write_cnt(&mut self, v: u16, mask: u16) {
        self.cnt = (self.cnt & !mask) | (v & mask & 0xCF03);
        let device = (self.cnt >> 8) & 3;
        if self.cnt & 0x8000 == 0 || self.selected.is_some_and(|d| d != device) {
            self.deselect();
        }
    }

    /// Write SPIDATA: one 8-bit transfer with the selected device. Returns the IF bits to raise.
    pub fn transfer(&mut self, out: u8, firmware: &mut [u8]) -> u32 {
        if self.cnt & 0x8000 == 0 {
            return 0;
        }
        let device = (self.cnt >> 8) & 3;
        self.selected = Some(device);
        self.data = match device {
            0 => self.power_byte(out),
            1 => self.flash_byte(out, firmware),
            2 => self.tsc_byte(out),
            _ => 0,
        };
        if self.cnt & 0x0800 == 0 {
            self.deselect();
        }
        if self.cnt & 0x4000 != 0 { IRQ_SPI } else { 0 }
    }

    /// Chip select released: every device ends its command.
    fn deselect(&mut self) {
        if self.selected.take().is_some() {
            if matches!(self.flash.cmd, FlashCmd::Program | FlashCmd::Write) {
                self.flash.wel = false;
            }
            self.flash.cmd = FlashCmd::None;
            self.power.index = None;
        }
    }

    // ------------------------------------------------------------------ power management

    fn power_byte(&mut self, out: u8) -> u8 {
        match self.power.index {
            None => {
                self.power.index = Some(out);
                0
            }
            Some(i) => {
                let r = (i & 3) as usize;
                if i & 0x80 != 0 {
                    self.power.regs[r]
                } else {
                    // Writable bits: reg 0 bits 0-6, reg 2 bit 0, reg 3 bits 0-1; reg 1 is read-only.
                    let m = [0x7F, 0x00, 0x01, 0x03][r];
                    self.power.regs[r] = (self.power.regs[r] & !m) | (out & m);
                    0
                }
            }
        }
    }

    // ------------------------------------------------------------------ firmware FLASH

    fn flash_byte(&mut self, out: u8, fw: &mut [u8]) -> u8 {
        let f = &mut self.flash;
        let size = fw.len().max(1) as u32;
        if f.asleep && !(f.cmd == FlashCmd::None && out == 0xAB) {
            return 0xFF;
        }
        match f.cmd {
            FlashCmd::None => {
                f.cmd = match out {
                    0x06 => {
                        f.wel = true;
                        FlashCmd::Done
                    }
                    0x04 => {
                        f.wel = false;
                        FlashCmd::Done
                    }
                    0x9F => FlashCmd::Id(0),
                    0x05 => FlashCmd::Status,
                    0x03 | 0x0B | 0x0A | 0x02 | 0xDB | 0xD8 => {
                        f.addr = 0;
                        FlashCmd::Address { op: out, got: 0 }
                    }
                    0xB9 => {
                        f.asleep = true;
                        FlashCmd::Done
                    }
                    0xAB => {
                        f.asleep = false;
                        FlashCmd::Done
                    }
                    _ => FlashCmd::Done,
                };
                0xFF
            }
            FlashCmd::Address { op, got } => {
                f.addr = (f.addr << 8) | out as u32;
                f.cmd = if got < 2 {
                    FlashCmd::Address { op, got: got + 1 }
                } else {
                    match op {
                        0x03 => FlashCmd::Read,
                        0x0B => FlashCmd::Dummy,
                        0x0A if f.wel => FlashCmd::Write,
                        0x02 if f.wel => FlashCmd::Program,
                        0xDB | 0xD8 if f.wel => {
                            let len = if op == 0xDB { 0x100 } else { 0x1_0000 };
                            let start = (f.addr % size) as usize & !(len - 1);
                            for b in fw.iter_mut().skip(start).take(len) {
                                *b = 0xFF;
                            }
                            self.firmware_written = true;
                            f.wel = false;
                            FlashCmd::Done
                        }
                        _ => FlashCmd::Done,
                    }
                };
                0xFF
            }
            FlashCmd::Dummy => {
                f.cmd = FlashCmd::Read;
                0xFF
            }
            FlashCmd::Read => {
                let v = fw[(f.addr % size) as usize];
                f.addr = f.addr.wrapping_add(1);
                v
            }
            FlashCmd::Write | FlashCmd::Program => {
                // Within the page: the address wraps at the 256-byte boundary.
                let a = (f.addr % size) as usize;
                fw[a] = if f.cmd == FlashCmd::Write { out } else { fw[a] & out };
                self.firmware_written = true;
                f.addr = (f.addr & !0xFF) | (f.addr.wrapping_add(1) & 0xFF);
                0xFF
            }
            FlashCmd::Status => (f.wel as u8) << 1,
            FlashCmd::Id(n) => {
                f.cmd = FlashCmd::Id((n + 1).min(3));
                FLASH_ID.get(n as usize).copied().unwrap_or(0xFF)
            }
            FlashCmd::Done => 0xFF,
        }
    }

    // ------------------------------------------------------------------ touch screen

    /// One byte both ways: the reply bits in flight shift out; a byte with bit 7 set is a new
    /// control byte, whose conversion result follows (a dummy bit, then 12 or 8 bits).
    fn tsc_byte(&mut self, out: u8) -> u8 {
        let reply = (self.tsc.out >> 8) as u8;
        self.tsc.out <<= 8;
        if out & 0x80 != 0 {
            let channel = (out >> 4) & 7;
            let v = self.adc(channel);
            self.tsc.out = if out & 0x08 != 0 { (v >> 4) << 7 } else { v << 3 };
        }
        reply
    }

    /// 12-bit conversion result of `channel`.
    fn adc(&self, channel: u8) -> u16 {
        // The firmware's calibration maps adc = (pixel + 1) * 16 (GBATEK's formula takes the
        // calibration's screen points as 1-based).
        let pos = |p: u8| (p as u16 + 1) * CAL_ADC_PER_PIXEL;
        match (channel, self.touch) {
            (1, Some((_, y))) => pos(y),
            (1, None) => 0xFFF,
            (5, Some((x, _))) => pos(x),
            (5, None) => 0,
            // Z1/Z2 pressure: a firm press (Z2/Z1 close to 1); nothing when released.
            (3, Some(_)) => 0x400,
            (4, Some(_)) => 0x500,
            (3 | 4, None) => 0,
            (2, _) => 0, // battery: grounded on the DS
            (6, _) => 0x800, // microphone: silence, mid-scale
            // Temperatures: about 25 degrees C at the nominal VREF.
            (0, _) => 0x370,
            _ => 0x3A0,
        }
    }

    /// EXTKEYIN bit 6 (pen down, active low) follows /PENIRQ.
    pub fn pen_down(&self) -> bool {
        self.touch.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cnt(spi: &mut Spi, device: u16, hold: bool) {
        spi.write_cnt(0x8000 | device << 8 | (hold as u16) << 11, 0xFFFF);
    }

    #[test]
    fn firmware_read_and_id() {
        let mut fw: Vec<u8> = (0..0x400).map(|i| i as u8).collect();
        let mut s = Spi::default();
        cnt(&mut s, 1, true);
        for b in [0x03, 0x00, 0x01, 0x23] {
            s.transfer(b, &mut fw);
        }
        s.transfer(0, &mut fw);
        assert_eq!(s.data, 0x23);
        cnt(&mut s, 1, false);
        s.transfer(0, &mut fw);
        assert_eq!(s.data, 0x24);
        // deselected: a new command
        cnt(&mut s, 1, true);
        s.transfer(0x9F, &mut fw);
        let id: Vec<u8> = (0..3).map(|_| (s.transfer(0, &mut fw), s.data).1).collect();
        assert_eq!(id, FLASH_ID);
    }

    #[test]
    fn firmware_write_needs_wren() {
        let mut fw = vec![0xFFu8; 0x400];
        let mut s = Spi::default();
        let cmd = |s: &mut Spi, fw: &mut Vec<u8>, bytes: &[u8]| {
            cnt(s, 1, true);
            for (i, &b) in bytes.iter().enumerate() {
                if i + 1 == bytes.len() {
                    cnt(s, 1, false);
                }
                s.transfer(b, fw);
            }
        };
        cmd(&mut s, &mut fw, &[0x0A, 0, 0, 0x10, 0x55]);
        assert_eq!(fw[0x10], 0xFF);
        assert!(!s.firmware_written, "a refused write leaves the FLASH as it was");
        cmd(&mut s, &mut fw, &[0x06]);
        cmd(&mut s, &mut fw, &[0x05, 0]);
        assert_eq!(s.data, 2);
        cmd(&mut s, &mut fw, &[0x0A, 0, 0, 0x10, 0x55]);
        assert_eq!(fw[0x10], 0x55);
        assert!(s.firmware_written, "the host sees the FLASH changed");
        cmd(&mut s, &mut fw, &[0x05, 0]);
        assert_eq!(s.data, 0, "WEL clears after a write");
    }

    #[test]
    fn touch_reads_back_through_the_calibration() {
        let mut fw = vec![];
        let mut s = Spi { touch: Some((100, 50)), ..Spi::default() };
        cnt(&mut s, 2, true);
        s.transfer(0xD0, &mut fw); // X, 12-bit, differential
        s.transfer(0, &mut fw);
        let hi = s.data as u16;
        cnt(&mut s, 2, false);
        s.transfer(0, &mut fw);
        let x = ((hi << 8) | s.data as u16) >> 3;
        assert_eq!(x, 101 * 16);
        s.touch = None;
        cnt(&mut s, 2, true);
        s.transfer(0x90, &mut fw); // Y
        s.transfer(0, &mut fw);
        let hi = s.data as u16;
        s.transfer(0, &mut fw);
        assert_eq!(((hi << 8) | s.data as u16) >> 3, 0xFFF);
    }

    #[test]
    fn power_registers() {
        let mut fw = vec![];
        let mut s = Spi::default();
        cnt(&mut s, 0, true);
        s.transfer(0x80, &mut fw);
        cnt(&mut s, 0, false);
        s.transfer(0, &mut fw);
        assert_eq!(s.data, 0x0D);
        cnt(&mut s, 0, true);
        s.transfer(0x00, &mut fw);
        cnt(&mut s, 0, false);
        s.transfer(0x01, &mut fw);
        cnt(&mut s, 0, true);
        s.transfer(0x84, &mut fw); // register 4 mirrors 0 on the original DS
        cnt(&mut s, 0, false);
        s.transfer(0, &mut fw);
        assert_eq!(s.data, 0x01);
    }
}
