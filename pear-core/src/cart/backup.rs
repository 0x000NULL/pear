//! The cartridge's SPI backup chip (EEPROM / FLASH / FRAM) behind AUXSPIDATA.
//!
//! The chip type is not in the cartridge image. Following GBATEK's note for emulators, the
//! address width is detected on every read: Nintendo's library sends command + address from
//! one function and reads the data from another, so the bytes written from the same program
//! counter after chip select are the command and its address bytes. Writes can't be measured
//! that way (some titles send small writes' data from the command's function, e.g. Order of
//! Ecclesia's save header), so they use the width the last read showed (the PC rule only
//! before any read). 1 address byte = 0.5K
//! EEPROM (command bit 3 = A8), 2 = 8K/64K EEPROM or FRAM, 3 = 128K EEPROM or FLASH. Writes:
//! 02h replaces bytes (EEPROM write; on erased FLASH the same as program), 0Ah replaces (FLASH
//! page write), DBh/D8h erase a FLASH page/sector to FFh.
//!
//! Source: GBATEK "DS Cartridge Backup" (commands, status register, detection in emulators).
//!
//! The size is settled once: by the first read command (reads measure the width reliably) or by
//! the host restoring a save of a standard size ([`Backup::fix`]). After that the memory never
//! grows or shrinks, so a host can size its save file once ([`Backup::size`]).

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
enum State {
    #[default]
    Idle,
    /// Command byte received; collecting address bytes (from the command's program counter).
    Command { cmd: u8, pc: u32, addr: u32, n: u8 },
    /// Reading or writing data at `addr`.
    Data { cmd: u8, addr: u32 },
    Status,
    Id(u8),
    /// Nothing more for this chip select.
    Done,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Backup {
    /// The memory, grown to the largest size the detected address width implies.
    pub data: Vec<u8>,
    /// Address bytes of the last command (0 = not seen yet).
    pub addr_bytes: u8,
    /// Address bytes measured on the last read command (0 = no read yet).
    read_width: u8,
    /// Written since the last `take_dirty`.
    pub dirty: bool,
    state: State,
    wel: bool,
    status_wp: u8,
    /// Sized by the host from a save file ([`Backup::fix`]).
    fixed: bool,
}

impl Default for Backup {
    fn default() -> Self {
        Backup {
            data: Vec::new(),
            addr_bytes: 0,
            read_width: 0,
            dirty: false,
            state: State::Idle,
            wel: false,
            status_wp: 0,
            fixed: false,
        }
    }
}

/// Memory size for an address width: 0.5K, 64K (covers 8K), 1M (covers 128K EEPROM and the
/// 256K-1M FLASH chips).
fn size_for(addr_bytes: u8) -> usize {
    match addr_bytes {
        1 => 0x200,
        2 => 0x1_0000,
        _ => 0x10_0000,
    }
}

/// The save sizes a host may restore: 0.5K EEPROM; 8K, 64K EEPROM and 32K FRAM; 128K EEPROM;
/// 256K-1M and 8M FLASH.
pub const STANDARD_SIZES: [usize; 9] = [0x200, 0x2000, 0x8000, 0x1_0000, 0x2_0000, 0x4_0000, 0x8_0000, 0x10_0000, 0x80_0000];

impl Backup {
    /// Restore a save file: a [`STANDARD_SIZES`] image fixes the chip at that size (and its
    /// address width: 1 byte for 0.5K, 2 up to 64K, 3 above). Any other length is refused and
    /// the chip stays unsized.
    pub fn fix(&mut self, data: &[u8]) -> bool {
        if !STANDARD_SIZES.contains(&data.len()) {
            return false;
        }
        let width = match data.len() {
            0x200 => 1,
            n if n <= 0x1_0000 => 2,
            _ => 3,
        };
        self.data = data.to_vec();
        self.addr_bytes = width;
        self.read_width = width;
        self.fixed = true;
        self.dirty = false;
        true
    }

    /// Whether the size is settled (see the module docs).
    pub fn sized(&self) -> bool {
        self.fixed || self.read_width != 0
    }

    /// The save's size once settled, else 0. Never changes after it is first nonzero.
    pub fn size(&self) -> usize {
        if self.sized() { self.data.len() } else { 0 }
    }

    /// Chip select released. FLASH erase commands end here: they have no data phase.
    pub fn deselect(&mut self) {
        match self.state {
            State::Data { cmd: 0x02 | 0x0A, .. } => self.wel = false,
            State::Command { cmd: cmd @ (0xDB | 0xD8), addr, n, .. } if n >= 2 => {
                self.ensure(n);
                self.erase(cmd, addr);
            }
            _ => {}
        }
        self.state = State::Idle;
    }

    fn erase(&mut self, cmd: u8, addr: u32) {
        if !self.wel {
            return;
        }
        let len = if cmd == 0xDB { 0x100 } else { 0x1_0000 };
        let start = self.index(addr) & !(len - 1);
        let end = (start + len).min(self.data.len());
        self.data[start..end].fill(0xFF);
        self.dirty = true;
        self.wel = false;
    }

    fn ensure(&mut self, addr_bytes: u8) {
        self.addr_bytes = addr_bytes;
        if self.sized() && !self.data.is_empty() {
            return;
        }
        let want = size_for(addr_bytes);
        if self.data.len() < want {
            self.data.resize(want, 0xFF);
        }
    }

    fn index(&self, addr: u32) -> usize {
        addr as usize % self.data.len().max(1)
    }

    /// One byte both ways; `pc` is the program counter of the instruction writing AUXSPIDATA.
    pub fn transfer(&mut self, out: u8, pc: u32) -> u8 {
        // Address phase: bytes from the command's PC are address bytes; the first byte from
        // another PC starts the data phase.
        if let State::Command { cmd, pc: cpc, addr, n } = self.state {
            let is_read = matches!(cmd, 0x03 | 0x0B);
            let more = if !is_read && self.read_width != 0 { n < self.read_width } else { pc == cpc && n < 3 };
            if more {
                self.state = State::Command { cmd, pc: cpc, addr: addr << 8 | out as u32, n: n + 1 };
                return 0xFF;
            }
            let n = n.max(1);
            self.ensure(n);
            if is_read {
                self.read_width = n;
            }
            // 0.5K EEPROM: bit 3 of the command is address bit 8.
            let addr = if n == 1 { addr | ((cmd as u32 & 8) << 5) } else { addr };
            if matches!(cmd, 0xDB | 0xD8) {
                self.erase(cmd, addr);
                self.state = State::Done;
            } else {
                self.state = State::Data { cmd, addr };
            }
        }
        match self.state {
            State::Idle => {
                self.state = match out {
                    0x06 => {
                        self.wel = true;
                        State::Done
                    }
                    0x04 => {
                        self.wel = false;
                        State::Done
                    }
                    0x05 => State::Status,
                    0x01 => State::Data { cmd: 0x01, addr: 0 },
                    0x9F => State::Id(0),
                    0x03 | 0x0B | 0x02 | 0x0A | 0xDB | 0xD8 => State::Command { cmd: out, pc, addr: 0, n: 0 },
                    _ => State::Done,
                };
                0xFF
            }
            State::Status => {
                let base = if self.addr_bytes == 1 { 0xF0 } else { 0 };
                base | self.status_wp << 2 | (self.wel as u8) << 1
            }
            State::Id(_) => 0xFF,
            State::Data { cmd: 0x01, .. } => {
                self.status_wp = (out >> 2) & 3;
                self.wel = false;
                self.state = State::Done;
                0xFF
            }
            State::Data { cmd, addr } => {
                let n = self.addr_bytes;
                let base = cmd & if n == 1 { !8 } else { 0xFF };
                let i = self.index(addr);
                // 0.5K EEPROM and the 16-bit EEPROMs wrap inside the memory; reads stream on.
                let next = addr.wrapping_add(1);
                let v = match base {
                    0x03 | 0x0B => self.data.get(i).copied().unwrap_or(0xFF),
                    0x02 | 0x0A if self.wel => {
                        if let Some(b) = self.data.get_mut(i) {
                            *b = out;
                            self.dirty = true;
                        }
                        0xFF
                    }
                    _ => 0xFF,
                };
                self.state = State::Data { cmd, addr: next };
                v
            }
            State::Command { .. } | State::Done => 0xFF,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A session the way the SDK does it: cmd + address from one PC, data from another.
    fn session(b: &mut Backup, head: &[u8], data: &[u8]) -> Vec<u8> {
        for &x in head {
            b.transfer(x, 0x100);
        }
        let out = data.iter().map(|&x| b.transfer(x, 0x200)).collect();
        b.deselect();
        out
    }

    #[test]
    fn eeprom_16bit_write_then_read() {
        let mut b = Backup::default();
        session(&mut b, &[0x06], &[]);
        session(&mut b, &[0x02, 0x01, 0x23], &[0xAA, 0xBB]);
        assert_eq!(b.addr_bytes, 2);
        assert_eq!(b.data.len(), 0x1_0000);
        assert_eq!(session(&mut b, &[0x03, 0x01, 0x23], &[0, 0, 0]), vec![0xAA, 0xBB, 0xFF]);
        // Without WREN the write is ignored.
        session(&mut b, &[0x02, 0x01, 0x23], &[0x11]);
        assert_eq!(b.data[0x123], 0xAA);
    }

    #[test]
    fn writes_use_the_width_reads_showed() {
        let mut b = Backup::default();
        session(&mut b, &[0x03, 0x00, 0x00], &[0]); // a read shows 2 address bytes
        session(&mut b, &[0x06], &[]);
        // The write's data comes from the command's PC too.
        session(&mut b, &[0x02, 0x00, 0x00, 0x0D, 0x00, 0x4A], &[]);
        assert_eq!(b.addr_bytes, 2);
        assert_eq!(&b.data[..3], &[0x0D, 0x00, 0x4A]);
        assert_eq!(b.data.len(), 0x1_0000);
    }

    #[test]
    fn eeprom_512_uses_bit3_as_a8() {
        let mut b = Backup::default();
        session(&mut b, &[0x06], &[]);
        session(&mut b, &[0x0A, 0x10], &[0x5A]);
        assert_eq!(b.addr_bytes, 1);
        assert_eq!(b.data[0x110], 0x5A);
        assert_eq!(session(&mut b, &[0x0B, 0x10], &[0]), vec![0x5A]);
        assert_eq!(session(&mut b, &[0x05], &[0]), vec![0xF0]);
    }

    #[test]
    fn flash_page_write_and_erase() {
        let mut b = Backup::default();
        session(&mut b, &[0x06], &[]);
        session(&mut b, &[0x0A, 0x01, 0x02, 0x03], &[1, 2, 3]);
        assert_eq!(b.addr_bytes, 3);
        assert_eq!(&b.data[0x10203..0x10206], &[1, 2, 3]);
        session(&mut b, &[0x06], &[]);
        // DB has no data phase: the address comes from the same PC, then chip select drops.
        session(&mut b, &[0xDB, 0x01, 0x02, 0x00], &[]);
        assert_eq!(b.data[0x10203], 0xFF);
    }

    #[test]
    fn the_size_settles_once() {
        let mut b = Backup::default();
        session(&mut b, &[0x06], &[]);
        session(&mut b, &[0x02, 0x00, 0x10], &[1]); // a write alone does not settle it
        assert_eq!(b.size(), 0);
        session(&mut b, &[0x03, 0x00, 0x10], &[0]);
        assert_eq!(b.size(), 0x1_0000);
        session(&mut b, &[0x03, 0x00, 0x00, 0x10], &[0]); // a later 3-byte read: no growth
        assert_eq!(b.size(), 0x1_0000);
    }

    #[test]
    fn a_restored_save_fixes_size_and_width() {
        let mut b = Backup::default();
        assert!(!b.fix(&[0; 1000]), "non-standard");
        assert_eq!(b.size(), 0);
        let mut img = vec![0xFF; 0x8_0000];
        img[0x12345] = 0x77;
        assert!(b.fix(&img));
        assert_eq!(b.size(), 0x8_0000);
        assert_eq!(session(&mut b, &[0x03, 0x01, 0x23, 0x45], &[0]), vec![0x77]);
        session(&mut b, &[0x03, 0x00, 0x00], &[0]); // a misread width changes nothing
        assert_eq!(b.size(), 0x8_0000);
        let mut e = Backup::default();
        assert!(e.fix(&[0x5A; 0x200]));
        assert_eq!(session(&mut e, &[0x0B, 0x10], &[0]), vec![0x5A]);
    }
}
