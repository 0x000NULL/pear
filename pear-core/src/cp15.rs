//! The ARM946E-S system control coprocessor (CP15).
//!
//! Modelled: the ID registers, the control register (with its fixed bits), the protection unit
//! registers (stored; access checks are not enforced), the cache commands (no cache is
//! modelled, so they are accepted and do nothing) including Wait For Interrupt, and the TCM
//! region registers with their load modes. The ITCM is always at 0 and the DTCM is movable;
//! both are mirrored over their virtual size.
//!
//! Sources: GBATEK "ARM CP15 System Control Coprocessor" (ID Codes, Control Register,
//! Protection Unit, Cache Control, Tightly Coupled Memory), "DS Memory Control - Cache and TCM",
//! "BIOS Reset Functions" (SoftReset sets the control register to 12078h).

/// Control register bits.
pub const CTRL_PU_ENABLE: u32 = 1 << 0;
pub const CTRL_HIGH_VECTORS: u32 = 1 << 13;
pub const CTRL_PRE_V5: u32 = 1 << 15;
pub const CTRL_DTCM_ENABLE: u32 = 1 << 16;
pub const CTRL_DTCM_LOAD: u32 = 1 << 17;
pub const CTRL_ITCM_ENABLE: u32 = 1 << 18;
pub const CTRL_ITCM_LOAD: u32 = 1 << 19;

/// "On NDS ARM9, bit0,2,7,12..19 are R/W, bit3..6 are always set, all other bits are always
/// zero."
const CTRL_RW: u32 = 0x000F_F085;
const CTRL_FIXED: u32 = 0x0000_0078;

pub const MAIN_ID: u32 = 0x4105_9461;
pub const CACHE_TYPE: u32 = 0x0F0D_2112;
pub const TCM_SIZE: u32 = 0x0014_0180;

#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Debug)]
pub struct Cp15 {
    pub control: u32,
    /// C9,C1,0 and C9,C1,1 as written.
    pub dtcm_reg: u32,
    pub itcm_reg: u32,
    /// DTCM base (4K aligned) and virtual size in bytes.
    pub dtcm_base: u32,
    pub dtcm_size: u32,
    /// ITCM virtual size in bytes (the base is fixed at 0).
    pub itcm_size: u32,
    /// C2,C0,0/1 cachability, C3,C0,0 write-bufferability.
    pub dcache_bits: u32,
    pub icache_bits: u32,
    pub wbuf_bits: u32,
    /// C5,C0,0..3 access permissions (data, instruction, extended data, extended instruction).
    pub perms: [u32; 4],
    /// C6,C0..C7 protection regions (unified: op2 0 and 1 are mirrors on the DS).
    pub regions: [u32; 8],
    /// C9,C0,0/1 cache lockdown.
    pub lockdown: [u32; 2],
    /// C13 process ID.
    pub process_id: u32,
}

impl Default for Cp15 {
    fn default() -> Self {
        Self::new()
    }
}

/// Extended (4 bits per region) to simple (2 bits per region) permissions and back. Values
/// above 3 have no simple form; the simple view keeps the low two bits.
fn ext_to_simple(v: u32) -> u32 {
    (0..8).fold(0, |acc, i| acc | ((v >> (4 * i)) & 3) << (2 * i))
}

fn simple_to_ext(v: u32) -> u32 {
    (0..8).fold(0, |acc, i| acc | ((v >> (2 * i)) & 3) << (4 * i))
}

impl Cp15 {
    /// The state the firmware leaves for a cartridge: DTCM 16K at 27C0000h, ITCM sized 32 MB
    /// (mirrors at 0..1FFFFFFh), both enabled, vectors high (the BIOS at FFFF0000h).
    pub fn new() -> Self {
        let mut c = Cp15 {
            control: 0,
            dtcm_reg: 0,
            itcm_reg: 0,
            dtcm_base: 0,
            dtcm_size: 0,
            itcm_size: 0,
            dcache_bits: 0,
            icache_bits: 0,
            wbuf_bits: 0,
            perms: [0; 4],
            regions: [0; 8],
            lockdown: [0; 2],
            process_id: 0,
        };
        c.write_control(0x0001_2078 | CTRL_ITCM_ENABLE);
        c.write_dtcm(0x027C_0000 | (5 << 1)); // 16K
        c.write_itcm(16 << 1); // 32 MB
        c
    }

    fn write_control(&mut self, v: u32) {
        self.control = (v & CTRL_RW) | CTRL_FIXED;
    }

    /// C9,C1,0: base in bits 12-31, virtual size 512 << N (bits 1-5).
    fn write_dtcm(&mut self, v: u32) {
        self.dtcm_reg = v;
        self.dtcm_base = v & 0xFFFF_F000;
        self.dtcm_size = Self::tcm_size(v);
    }

    /// C9,C1,1: the ITCM base is fixed at 0 on the DS; only the size counts.
    fn write_itcm(&mut self, v: u32) {
        self.itcm_reg = v;
        self.itcm_size = Self::tcm_size(v);
    }

    fn tcm_size(v: u32) -> u32 {
        let n = (v >> 1) & 0x1F;
        if n >= 23 { u32::MAX } else { 512u32 << n }
    }

    /// MRC p15. `None` = not a CP15 register (`op1` must be 0).
    pub fn read(&self, op1: u32, crn: u32, crm: u32, op2: u32) -> Option<u32> {
        if op1 != 0 {
            return None;
        }
        Some(match (crn, crm, op2) {
            (0, 0, 1) => CACHE_TYPE,
            (0, 0, 2) => TCM_SIZE,
            (0, 0, _) => MAIN_ID,
            (1, 0, 0) => self.control,
            (2, 0, 0) => self.dcache_bits,
            (2, 0, 1) => self.icache_bits,
            (3, 0, 0) => self.wbuf_bits,
            (5, 0, 0) => ext_to_simple(self.perms[2]),
            (5, 0, 1) => ext_to_simple(self.perms[3]),
            (5, 0, 2) => self.perms[2],
            (5, 0, 3) => self.perms[3],
            (6, r, 0 | 1) if r < 8 => self.regions[r as usize],
            (9, 0, 0) => self.lockdown[0],
            (9, 0, 1) => self.lockdown[1],
            (9, 1, 0) => self.dtcm_reg,
            (9, 1, 1) => self.itcm_reg,
            (13, _, _) => self.process_id,
            _ => 0,
        })
    }

    /// MCR p15. Returns (handled, halt): `halt` is a Wait For Interrupt command.
    pub fn write(&mut self, op1: u32, crn: u32, crm: u32, op2: u32, v: u32) -> Option<bool> {
        if op1 != 0 {
            return None;
        }
        let mut halt = false;
        match (crn, crm, op2) {
            (1, 0, 0) => self.write_control(v),
            (2, 0, 0) => self.dcache_bits = v & 0xFF,
            (2, 0, 1) => self.icache_bits = v & 0xFF,
            (3, 0, 0) => self.wbuf_bits = v & 0xFF,
            (5, 0, 0) => self.perms[2] = simple_to_ext(v),
            (5, 0, 1) => self.perms[3] = simple_to_ext(v),
            (5, 0, 2) => self.perms[2] = v,
            (5, 0, 3) => self.perms[3] = v,
            (6, r, 0 | 1) if r < 8 => self.regions[r as usize] = v,
            // Cache commands: no cache is modelled. C7,C0,4 and C7,C8,2: Wait For Interrupt.
            (7, 0, 4) | (7, 8, 2) => halt = true,
            (7, _, _) => {}
            (9, 0, 0) => self.lockdown[0] = v,
            (9, 0, 1) => self.lockdown[1] = v,
            (9, 1, 0) => self.write_dtcm(v),
            (9, 1, 1) => self.write_itcm(v),
            (13, _, _) => self.process_id = v,
            _ => {}
        }
        Some(halt)
    }

    #[inline]
    pub fn vector_base(&self) -> u32 {
        if self.control & CTRL_HIGH_VECTORS != 0 { 0xFFFF_0000 } else { 0 }
    }

    /// ITCM offset for an access at `addr`, or None. In load mode the ITCM only takes writes.
    #[inline]
    pub fn itcm_offset(&self, addr: u32, write: bool) -> Option<usize> {
        let on = self.control & CTRL_ITCM_ENABLE != 0 && (write || self.control & CTRL_ITCM_LOAD == 0);
        if on && addr < self.itcm_size {
            Some(addr as usize & (crate::mem::ITCM_SIZE - 1))
        } else {
            None
        }
    }

    /// DTCM offset for a data access at `addr`, or None. In load mode the DTCM only takes writes.
    #[inline]
    pub fn dtcm_offset(&self, addr: u32, write: bool) -> Option<usize> {
        let rel = addr.wrapping_sub(self.dtcm_base);
        let on = self.control & CTRL_DTCM_ENABLE != 0 && (write || self.control & CTRL_DTCM_LOAD == 0);
        if on && rel < self.dtcm_size {
            Some(rel as usize & (crate::mem::DTCM_SIZE - 1))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_fixed_control_bits() {
        let mut c = Cp15::new();
        assert_eq!(c.read(0, 0, 0, 0), Some(MAIN_ID));
        assert_eq!(c.read(0, 0, 0, 1), Some(CACHE_TYPE));
        assert_eq!(c.read(0, 0, 0, 2), Some(TCM_SIZE));
        assert_eq!(c.read(1, 0, 0, 0), None);
        c.write(0, 1, 0, 0, 0xFFFF_FFFF);
        assert_eq!(c.control, CTRL_RW | CTRL_FIXED);
        c.write(0, 1, 0, 0, 0);
        assert_eq!(c.control, CTRL_FIXED);
    }

    #[test]
    fn tcm_regions_and_load_mode() {
        let mut c = Cp15::new();
        assert_eq!(c.dtcm_offset(0x027C_0010, false), Some(0x10));
        assert_eq!(c.itcm_offset(0x01FF_8004, false), Some(4), "ITCM mirrored over 32 MB");
        // DTCM to 0B000000h, 16K virtual
        c.write(0, 9, 1, 0, 0x0B00_0000 | (5 << 1));
        assert_eq!(c.dtcm_offset(0x0B00_3FFC, false), Some(0x3FFC));
        assert_eq!(c.dtcm_offset(0x0B00_4000, false), None);
        // load mode: writes only
        c.write(0, 1, 0, 0, c.control | CTRL_DTCM_LOAD);
        assert_eq!(c.dtcm_offset(0x0B00_0000, false), None);
        assert_eq!(c.dtcm_offset(0x0B00_0000, true), Some(0));
    }

    #[test]
    fn wait_for_interrupt_and_pu_mirrors() {
        let mut c = Cp15::new();
        assert_eq!(c.write(0, 7, 0, 4, 0), Some(true));
        assert_eq!(c.write(0, 7, 8, 2, 0), Some(true));
        assert_eq!(c.write(0, 7, 5, 0, 0), Some(false));
        c.write(0, 6, 3, 1, 0x0800_0035);
        assert_eq!(c.read(0, 6, 3, 0), Some(0x0800_0035));
        c.write(0, 5, 0, 0, 0b11_01);
        assert_eq!(c.read(0, 5, 0, 2), Some(0x31));
    }
}
