//! Memories shared by the two CPUs, and little-endian access helpers over byte slices.

pub const MAIN_RAM_SIZE: usize = 4 << 20;
pub const SHARED_WRAM_SIZE: usize = 32 << 10;
pub const ARM7_WRAM_SIZE: usize = 64 << 10;
pub const ITCM_SIZE: usize = 32 << 10;
pub const DTCM_SIZE: usize = 16 << 10;
pub const PALETTE_SIZE: usize = 2 << 10;
pub const OAM_SIZE: usize = 2 << 10;
/// VRAM banks A-I: 128K x4, 64K, 16K x2, 32K, 16K.
pub const VRAM_SIZE: usize = 656 << 10;

#[inline]
pub fn rd8(m: &[u8], o: usize) -> u8 {
    m[o]
}
#[inline]
pub fn rd16(m: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([m[o], m[o + 1]])
}
#[inline]
pub fn rd32(m: &[u8], o: usize) -> u32 {
    // one bounds check for the four bytes
    u32::from_le_bytes(m[o..o + 4].try_into().unwrap())
}
#[inline]
pub fn wr8(m: &mut [u8], o: usize, v: u8) {
    m[o] = v;
}
#[inline]
pub fn wr16(m: &mut [u8], o: usize, v: u16) {
    m[o..o + 2].copy_from_slice(&v.to_le_bytes());
}
#[inline]
pub fn wr32(m: &mut [u8], o: usize, v: u32) {
    m[o..o + 4].copy_from_slice(&v.to_le_bytes());
}

#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct Memory {
    pub main: Vec<u8>,
    pub shared_wram: Vec<u8>,
    pub arm7_wram: Vec<u8>,
    pub itcm: Vec<u8>,
    pub dtcm: Vec<u8>,
    pub palette: Vec<u8>,
    pub oam: Vec<u8>,
    /// WRAMCNT (4000247h): 0 = 32K to ARM9, 1 = 2nd 16K to ARM9 / 1st to ARM7, 2 = the reverse,
    /// 3 = 32K to ARM7.
    pub wramcnt: u8,
}

impl Default for Memory {
    fn default() -> Self {
        Self::new()
    }
}

impl Memory {
    pub fn new() -> Self {
        Memory {
            main: vec![0; MAIN_RAM_SIZE],
            shared_wram: vec![0; SHARED_WRAM_SIZE],
            arm7_wram: vec![0; ARM7_WRAM_SIZE],
            itcm: vec![0; ITCM_SIZE],
            dtcm: vec![0; DTCM_SIZE],
            palette: vec![0; PALETTE_SIZE],
            oam: vec![0; OAM_SIZE],
            wramcnt: 3,
        }
    }

    /// Offset into `shared_wram` for an ARM9 access at `addr` (3000000h-3FFFFFFh), or None when
    /// the ARM9 has no shared WRAM (GBATEK "DS Memory Control - WRAM").
    #[inline]
    pub fn swram9(&self, addr: u32) -> Option<usize> {
        let a = addr as usize;
        match self.wramcnt & 3 {
            0 => Some(a & 0x7FFF),
            1 => Some(0x4000 | (a & 0x3FFF)),
            2 => Some(a & 0x3FFF),
            _ => None,
        }
    }

    /// Offset into `shared_wram` for an ARM7 access at `addr` (3000000h-37FFFFFh), or None when
    /// the ARM7 has none (the area then mirrors the ARM7's own 64K WRAM).
    #[inline]
    pub fn swram7(&self, addr: u32) -> Option<usize> {
        let a = addr as usize;
        match self.wramcnt & 3 {
            0 => None,
            1 => Some(a & 0x3FFF),
            2 => Some(0x4000 | (a & 0x3FFF)),
            _ => Some(a & 0x7FFF),
        }
    }
}
