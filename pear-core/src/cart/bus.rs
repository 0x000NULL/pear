//! The gamecard bus as programs see it after boot: ROMCTRL (40001A4h), the 8-byte command
//! (40001A8h), the data port (4100010h) and AUXSPICNT / AUXSPIDATA (40001A0h / 40001A2h) for the
//! backup chip. The cart is in main data mode (KEY2), whose encryption is transparent at this
//! level, so commands and data are handled in the clear. Transfers are instant: a started block
//! is ready word by word at once (DRQ always set while words remain).
//!
//! Source: GBATEK "DS Cartridge I/O Ports", "DS Cartridge Protocol" (B7h data read: no
//! alignment, wrap inside the 4K block, 0-7FFFh redirected to 8000h + (addr AND 1FFh), mirroring
//! past the ROM size; B8h chip ID; other commands return 00h in KEY2 mode).

use super::backup::Backup;

/// IF bit 19: gamecard transfer complete.
pub const IRQ_CART_DONE: u32 = 1 << 19;

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct CartBus {
    pub romctrl: u32,
    pub cmd: [u8; 8],
    pub auxspicnt: u16,
    /// The block being read: bytes left to deliver through 4100010h.
    data: Vec<u8>,
    pos: usize,
    pub backup: Backup,
    /// AUXSPIDATA: the byte received by the last backup transfer.
    pub io_store_aux: u8,
    /// Debugging aid: when Some, every started command is appended (see examples/cartlog.rs).
    #[cfg_attr(feature = "savestate", serde(skip))]
    pub log: Option<Vec<String>>,
}

impl CartBus {
    /// Bytes left in the current block.
    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    /// Words remain in the current block.
    pub fn pending(&self) -> bool {
        self.pos < self.data.len()
    }

    pub fn read_romctrl(&self) -> u32 {
        // Bit 23 (data ready) whenever words remain; bit 31 busy until the block is consumed.
        let mut v = self.romctrl & !(1 << 23) & !(1 << 15);
        if self.pending() {
            v |= 1 << 23;
        }
        v
    }

    /// Write ROMCTRL (merged 32-bit value). Returns true when a transfer started.
    pub fn write_romctrl(&mut self, v: u32, rom: &[u8], chip_id: u32) -> bool {
        // RESB (bit 29) cannot be cleared once set.
        let resb = (self.romctrl | v) & (1 << 29);
        self.romctrl = (v & !(1 << 23)) | resb;
        if v & (1 << 31) == 0 {
            return false;
        }
        let len = match (v >> 24) & 7 {
            0 => 0,
            7 => 4,
            n => 0x100 << n,
        };
        self.data = self.command(len, rom, chip_id);
        if let Some(log) = &mut self.log {
            log.push(format!("cmd {:02x?} romctrl {v:08x} len {len:#x}", self.cmd));
        }
        self.pos = 0;
        if len == 0 {
            self.romctrl &= !(1 << 31);
        }
        true
    }

    fn command(&self, len: usize, rom: &[u8], chip_id: u32) -> Vec<u8> {
        let c = &self.cmd;
        match c[0] {
            0xB7 => {
                let addr = u32::from_be_bytes([c[1], c[2], c[3], c[4]]) as usize;
                let size = rom.len().next_power_of_two().max(1);
                (0..len)
                    .map(|i| {
                        // Wrap inside the 4K block.
                        let a = (addr & !0xFFF) | ((addr + i) & 0xFFF);
                        let mut a = a & (size - 1);
                        if a < 0x8000 {
                            a = 0x8000 + (a & 0x1FF);
                        }
                        rom.get(a).copied().unwrap_or(0xFF)
                    })
                    .collect()
            }
            0xB8 | 0x90 => (0..len).map(|i| chip_id.to_le_bytes()[i % 4]).collect(),
            _ => vec![0; len],
        }
    }

    /// Read the data port (4100010h): the next word of the block. Returns (value, block done).
    pub fn read_data(&mut self) -> (u32, bool) {
        if !self.pending() {
            return (0, false);
        }
        let b = |i: usize| self.data.get(self.pos + i).copied().unwrap_or(0);
        let v = u32::from_le_bytes([b(0), b(1), b(2), b(3)]);
        self.pos += 4;
        let done = !self.pending();
        if done {
            self.romctrl &= !(1 << 31);
        }
        (v, done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rom() -> Vec<u8> {
        (0..0x20000u32).map(|i| (i ^ (i >> 8)) as u8).collect()
    }

    fn read(bus: &mut CartBus, rom: &[u8], addr: u32, n: usize) -> Vec<u8> {
        bus.cmd = [0xB7, (addr >> 24) as u8, (addr >> 16) as u8, (addr >> 8) as u8, addr as u8, 0, 0, 0];
        bus.write_romctrl(0xA100_0000 | 1 << 29, rom, 0x0000_0FC2); // 200h bytes
        let mut out = Vec::new();
        while bus.pending() {
            out.extend_from_slice(&bus.read_data().0.to_le_bytes());
        }
        out.truncate(n);
        out
    }

    #[test]
    fn b7_reads_wrap_and_redirect() {
        let r = rom();
        let mut bus = CartBus::default();
        assert_eq!(read(&mut bus, &r, 0x9000, 0x200), r[0x9000..0x9200]);
        // Crossing a 4K boundary wraps to the start of the block.
        let got = read(&mut bus, &r, 0x9F00, 0x200);
        assert_eq!(got[..0x100], r[0x9F00..0xA000]);
        assert_eq!(got[0x100..], r[0x9000..0x9100]);
        // The secure area and header are not readable: 8000h + (addr AND 1FFh).
        assert_eq!(read(&mut bus, &r, 0x0010, 4), r[0x8010..0x8014]);
        // Past the end: mirrored.
        assert_eq!(read(&mut bus, &r, 0x2_9000, 4), r[0x9000..0x9004]);
        assert_eq!(bus.read_romctrl() & (1 << 31), 0, "busy clears after the last word");
    }

    #[test]
    fn chip_id_repeats() {
        let r = rom();
        let mut bus = CartBus { cmd: [0xB8, 0, 0, 0, 0, 0, 0, 0], ..Default::default() };
        bus.write_romctrl(0xA700_0000, &r, 0x1234_56C2);
        assert_eq!(bus.read_data(), (0x1234_56C2, true));
    }
}
