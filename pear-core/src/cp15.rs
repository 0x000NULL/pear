//! The ARM946E-S system control coprocessor: the parts the memory map needs (TCM placement and
//! the exception vector base). Register access through MRC/MCR, the protection unit and the
//! caches arrive in M1.
//!
//! Sources: GBATEK "DS Memory Control - Cache and TCM", "ARM CP15 System Control Coprocessor",
//! "BIOS Reset Functions" (SoftReset sets the control register to 12078h).

/// Control register bits.
pub const CTRL_HIGH_VECTORS: u32 = 1 << 13;
pub const CTRL_DTCM_ENABLE: u32 = 1 << 16;
pub const CTRL_ITCM_ENABLE: u32 = 1 << 18;

#[derive(Clone, Debug)]
pub struct Cp15 {
    pub control: u32,
    /// DTCM base (4K aligned) and virtual size in bytes.
    pub dtcm_base: u32,
    pub dtcm_size: u32,
    /// ITCM virtual size in bytes (the base is fixed at 0).
    pub itcm_size: u32,
}

impl Default for Cp15 {
    fn default() -> Self {
        Self::new()
    }
}

impl Cp15 {
    /// The state the firmware leaves for a cartridge: DTCM 16K at 27C0000h, ITCM sized 32 MB
    /// (mirrors at 0..1FFFFFFh), both enabled, vectors high (the BIOS at FFFF0000h).
    pub fn new() -> Self {
        Cp15 {
            control: 0x0001_2078 | CTRL_ITCM_ENABLE,
            dtcm_base: 0x027C_0000,
            dtcm_size: 16 << 10,
            itcm_size: 32 << 20,
        }
    }

    #[inline]
    pub fn vector_base(&self) -> u32 {
        if self.control & CTRL_HIGH_VECTORS != 0 { 0xFFFF_0000 } else { 0 }
    }

    #[inline]
    pub fn itcm_offset(&self, addr: u32) -> Option<usize> {
        if self.control & CTRL_ITCM_ENABLE != 0 && addr < self.itcm_size {
            Some(addr as usize & (crate::mem::ITCM_SIZE - 1))
        } else {
            None
        }
    }

    #[inline]
    pub fn dtcm_offset(&self, addr: u32) -> Option<usize> {
        let rel = addr.wrapping_sub(self.dtcm_base);
        if self.control & CTRL_DTCM_ENABLE != 0 && rel < self.dtcm_size {
            Some(rel as usize & (crate::mem::DTCM_SIZE - 1))
        } else {
            None
        }
    }
}
