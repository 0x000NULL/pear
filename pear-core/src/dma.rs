//! DMA channel state for one CPU (four channels). The transfer itself runs in `System`, which
//! owns the memory maps.
//!
//! Registers per channel at 40000B0h + 12*n: SAD, DAD, CNT (bits 0-20 ARM9 / 0-15 ARM7 word
//! count; 21-22 dest control, 23-24 source control, 25 repeat, 26 32-bit, 27-29 ARM9 start mode
//! / 28-29 ARM7, 30 IRQ, 31 enable). ARM9 DMAxFILL at 40000E0h + 4*n.
//!
//! Source: GBATEK "DS DMA Transfers", "GBA DMA Transfers".

/// Start timings, unified over both CPUs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub enum Timing {
    Immediate,
    VBlank,
    HBlank,
    DisplayStart,
    MainMemoryDisplay,
    DsCart,
    GbaCart,
    GeometryFifo,
    Wifi,
}

#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Copy, Debug, Default)]
pub struct Channel {
    pub sad: u32,
    pub dad: u32,
    pub cnt: u32,
    /// Internal source / destination / count, latched when the channel is enabled.
    pub src: u32,
    pub dst: u32,
    pub count: u32,
}

#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Debug, Default)]
pub struct Dma {
    pub ch: [Channel; 4],
    /// ARM9 DMA fill data.
    pub fill: [u32; 4],
}

impl Channel {
    #[inline]
    pub fn enabled(&self) -> bool {
        self.cnt & 0x8000_0000 != 0
    }

    pub fn timing(&self, arm9: bool) -> Timing {
        if arm9 {
            match (self.cnt >> 27) & 7 {
                0 => Timing::Immediate,
                1 => Timing::VBlank,
                2 => Timing::HBlank,
                3 => Timing::DisplayStart,
                4 => Timing::MainMemoryDisplay,
                5 => Timing::DsCart,
                6 => Timing::GbaCart,
                _ => Timing::GeometryFifo,
            }
        } else {
            match (self.cnt >> 28) & 3 {
                0 => Timing::Immediate,
                1 => Timing::VBlank,
                2 => Timing::DsCart,
                _ => Timing::Wifi,
            }
        }
    }

    /// Word count as latched: 0 means the maximum.
    pub fn units(&self, arm9: bool, n: usize) -> u32 {
        let mask = if arm9 { 0x1F_FFFF } else if n == 3 { 0xFFFF } else { 0x3FFF };
        match self.cnt & mask {
            0 => mask + 1,
            c => c,
        }
    }

    /// Latch the internal registers (on a 0->1 enable write).
    pub fn latch(&mut self, arm9: bool, n: usize) {
        self.src = self.sad & if arm9 { 0x0FFF_FFFE } else { 0x07FF_FFFE };
        self.dst = self.dad & if arm9 { 0x0FFF_FFFE } else { 0x07FF_FFFE };
        self.count = self.units(arm9, n);
    }
}

impl Dma {
    pub fn read(&self, off: u32) -> u32 {
        match off {
            0xB0..=0xDF => {
                let c = &self.ch[((off - 0xB0) / 12) as usize];
                match (off - 0xB0) % 12 {
                    0 => c.sad,
                    4 => c.dad,
                    _ => c.cnt,
                }
            }
            0xE0..=0xEF => self.fill[((off - 0xE0) / 4) as usize],
            _ => 0,
        }
    }
}
