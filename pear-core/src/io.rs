//! Per-CPU I/O registers at 4000000h. M0 implements what boot and the frame loop need
//! (display status, interrupts, IPCSYNC, keys, POSTFLG, WRAMCNT); every other register reads back
//! what was written, from a plain store, until its owner arrives.
//!
//! Sources: GBATEK "DS I/O Maps", "DS Interrupts", "DS Inter Process Communication (IPC)",
//! "DS Keypad", "DS Memory Control - WRAM".

/// IF/IE bits.
pub const IRQ_VBLANK: u32 = 1 << 0;
pub const IRQ_HBLANK: u32 = 1 << 1;
pub const IRQ_VCOUNT: u32 = 1 << 2;
pub const IRQ_IPCSYNC: u32 = 1 << 16;
/// NDS7 only: screens unfolding (the lid opened).
pub const IRQ_UNFOLD: u32 = 1 << 22;

/// Size of the fallback register store (4000000h-4001FFFh).
const STORE: usize = 0x2000;

/// The I/O state one CPU owns.
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Io {
    pub dispstat: u16,
    pub ime: u32,
    pub ie: u32,
    pub if_: u32,
    /// IPCSYNC bits 8-11 (our output) and 14 (IRQ enable).
    pub ipcsync: u16,
    pub postflg: u8,
    pub keycnt: u16,
    /// Plain store for registers without behaviour yet.
    pub store: Vec<u8>,
}

impl Default for Io {
    fn default() -> Self {
        Self::new()
    }
}

impl Io {
    pub fn new() -> Self {
        Io { dispstat: 0, ime: 0, ie: 0, if_: 0, ipcsync: 0, postflg: 0, keycnt: 0, store: vec![0; STORE] }
    }

    #[inline]
    pub fn irq_line(&self) -> bool {
        self.ime & 1 != 0 && self.ie & self.if_ != 0
    }

    pub fn store16(&self, off: u32) -> u16 {
        let o = (off as usize) & (STORE - 2);
        u16::from_le_bytes([self.store[o], self.store[o + 1]])
    }

    pub fn set_store16(&mut self, off: u32, v: u16, mask: u16) {
        let o = (off as usize) & (STORE - 2);
        let old = u16::from_le_bytes([self.store[o], self.store[o + 1]]);
        let new = (old & !mask) | (v & mask);
        self.store[o..o + 2].copy_from_slice(&new.to_le_bytes());
    }
}

/// Update a 32-bit register's half selected by `off` bit 1 under a 16-bit byte mask.
#[inline]
pub fn merge32(reg: u32, off: u32, v: u16, mask: u16) -> u32 {
    let sh = (off & 2) * 8;
    let m = (mask as u32) << sh;
    (reg & !m) | ((v as u32) << sh & m)
}

/// The half of a 32-bit register selected by `off` bit 1.
#[inline]
pub fn half32(reg: u32, off: u32) -> u16 {
    (reg >> ((off & 2) * 8)) as u16
}
