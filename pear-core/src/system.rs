//! Everything except the two CPUs: memories, I/O, CP15 state, the cartridge and firmware, and
//! the two memory maps (`Arm9Bus`, `Arm7Bus`) through which the CPUs see them.
//!
//! Timing in M0 is a placeholder: every access costs one cycle of the accessing CPU's clock
//! (the ARM9 clock is twice the ARM7's). The access-time tables arrive in M1/M2.
//!
//! Sources: GBATEK "DS Memory Maps", "DS Memory Control", "DS I/O Maps".

use crate::cart::Cart;
use crate::cp15::Cp15;
use crate::io::{self, Io, IRQ_IPCSYNC};
use crate::mem::{self, Memory};
use pear_arm::{Access, Bus, Regs};

/// Where an address lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Loc {
    Main(usize),
    Swram(usize),
    Wram7(usize),
    Itcm(usize),
    Dtcm(usize),
    Palette(usize),
    Oam(usize),
    Vram(usize),
    Io,
    Bios,
    Open,
}

/// Which CPU an I/O access comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    Arm9,
    Arm7,
}

pub struct System {
    pub mem: Memory,
    pub io9: Io,
    pub io7: Io,
    pub cp15: Cp15,
    pub cart: Cart,
    /// The synthesized SPI FLASH image.
    pub firmware: Vec<u8>,
    /// KEYINPUT, active low: A B Select Start Right Left Up Down R L (bits 0-9).
    pub keyinput: u16,
    /// EXTKEYIN (ARM7), active low: X Y (bits 0-1), bit 6 pen down, bit 7 hinge closed (1).
    pub extkeyin: u16,
    pub vcount: u16,
    /// ARM9 clock (67 MHz cycles) and ARM7 clock (33 MHz cycles) since power-on.
    pub cycles9: u64,
    pub cycles7: u64,
    /// ARM7 HALTCNT state: true while halted waiting for an interrupt.
    pub halted7: bool,
    pub halted9: bool,
}

impl System {
    pub fn new(cart: Cart, firmware: Vec<u8>) -> Self {
        System {
            mem: Memory::new(),
            io9: Io::new(),
            io7: Io::new(),
            cp15: Cp15::new(),
            cart,
            firmware,
            keyinput: 0x03FF,
            extkeyin: 0x007F,
            vcount: 0,
            cycles9: 0,
            cycles7: 0,
            halted7: false,
            halted9: false,
        }
    }

    /// Exception vector base: the ARM9's comes from CP15, the ARM7's is 0.
    #[inline]
    pub fn vector_base(&self, who: Who) -> u32 {
        match who {
            Who::Arm9 => self.cp15.vector_base(),
            Who::Arm7 => 0,
        }
    }

    fn loc9(&self, addr: u32, write: bool) -> Loc {
        if let Some(o) = self.cp15.itcm_offset(addr, write) {
            return Loc::Itcm(o);
        }
        if let Some(o) = self.cp15.dtcm_offset(addr, write) {
            return Loc::Dtcm(o);
        }
        match addr >> 24 {
            0x02 => Loc::Main(addr as usize & (mem::MAIN_RAM_SIZE - 1)),
            0x03 => self.mem.swram9(addr).map_or(Loc::Open, Loc::Swram),
            0x04 => Loc::Io,
            0x05 => Loc::Palette(addr as usize & (mem::PALETTE_SIZE - 1)),
            // VRAM mapping semantics arrive in M2; until then the LCDC window is flat.
            0x06 => match addr.wrapping_sub(0x0680_0000) as usize {
                o if o < mem::VRAM_SIZE => Loc::Vram(o),
                _ => Loc::Open,
            },
            0x07 => Loc::Oam(addr as usize & (mem::OAM_SIZE - 1)),
            0xFF if addr >= 0xFFFF_0000 => Loc::Bios,
            _ => Loc::Open,
        }
    }

    /// MRC: only the ARM9 has a coprocessor (CP15); everything else is Undefined.
    pub fn cp_read(&mut self, who: Who, cp: u32, op1: u32, crn: u32, crm: u32, op2: u32) -> Option<u32> {
        match (who, cp) {
            (Who::Arm9, 15) => self.cp15.read(op1, crn, crm, op2),
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    /// MCR: a Wait For Interrupt command halts the ARM9 until an enabled interrupt is pending.
    pub fn cp_write(&mut self, who: Who, cp: u32, op1: u32, crn: u32, crm: u32, op2: u32, v: u32) -> bool {
        match (who, cp) {
            (Who::Arm9, 15) => match self.cp15.write(op1, crn, crm, op2, v) {
                Some(halt) => {
                    self.halted9 |= halt;
                    true
                }
                None => false,
            },
            _ => false,
        }
    }

    fn loc7(&self, addr: u32) -> Loc {
        match addr >> 24 {
            0x00 if addr < 0x4000 => Loc::Bios,
            0x02 => Loc::Main(addr as usize & (mem::MAIN_RAM_SIZE - 1)),
            0x03 if addr < 0x0380_0000 => match self.mem.swram7(addr) {
                Some(o) => Loc::Swram(o),
                None => Loc::Wram7(addr as usize & (mem::ARM7_WRAM_SIZE - 1)),
            },
            0x03 => Loc::Wram7(addr as usize & (mem::ARM7_WRAM_SIZE - 1)),
            0x04 if addr < 0x0480_0000 => Loc::Io,
            _ => Loc::Open,
        }
    }

    fn slice(&self, l: Loc) -> Option<(&[u8], usize)> {
        Some(match l {
            Loc::Main(o) => (&self.mem.main[..], o),
            Loc::Swram(o) => (&self.mem.shared_wram[..], o),
            Loc::Wram7(o) => (&self.mem.arm7_wram[..], o),
            Loc::Itcm(o) => (&self.mem.itcm[..], o),
            Loc::Dtcm(o) => (&self.mem.dtcm[..], o),
            Loc::Palette(o) => (&self.mem.palette[..], o),
            Loc::Oam(o) => (&self.mem.oam[..], o),
            Loc::Vram(o) => (&self.mem.vram[..], o),
            Loc::Io | Loc::Bios | Loc::Open => return None,
        })
    }

    fn slice_mut(&mut self, l: Loc) -> Option<(&mut [u8], usize)> {
        Some(match l {
            Loc::Main(o) => (&mut self.mem.main[..], o),
            Loc::Swram(o) => (&mut self.mem.shared_wram[..], o),
            Loc::Wram7(o) => (&mut self.mem.arm7_wram[..], o),
            Loc::Itcm(o) => (&mut self.mem.itcm[..], o),
            Loc::Dtcm(o) => (&mut self.mem.dtcm[..], o),
            Loc::Palette(o) => (&mut self.mem.palette[..], o),
            Loc::Oam(o) => (&mut self.mem.oam[..], o),
            Loc::Vram(o) => (&mut self.mem.vram[..], o),
            Loc::Io | Loc::Bios | Loc::Open => return None,
        })
    }

    /// Read `size` (1, 2, 4) bytes at an aligned `addr` as `who` sees it.
    pub fn read(&mut self, who: Who, addr: u32, size: u32) -> u32 {
        let l = match who {
            Who::Arm9 => self.loc9(addr, false),
            Who::Arm7 => self.loc7(addr),
        };
        if l == Loc::Io {
            return match size {
                4 => self.io_read16(who, addr) as u32 | (self.io_read16(who, addr + 2) as u32) << 16,
                2 => self.io_read16(who, addr) as u32,
                _ => (self.io_read16(who, addr & !1) >> ((addr & 1) * 8)) as u32 & 0xFF,
            };
        }
        match self.slice(l) {
            Some((m, o)) => match size {
                4 => mem::rd32(m, o & !3),
                2 => mem::rd16(m, o & !1) as u32,
                _ => mem::rd8(m, o) as u32,
            },
            // HLE BIOS: the BIOS region reads as zero; open bus reads as zero for now.
            None => 0,
        }
    }

    /// Write `size` bytes of `v` at an aligned `addr` as `who` sees it.
    pub fn write(&mut self, who: Who, addr: u32, v: u32, size: u32) {
        let l = match who {
            Who::Arm9 => self.loc9(addr, true),
            Who::Arm7 => self.loc7(addr),
        };
        if l == Loc::Io {
            match size {
                4 => {
                    self.io_write16(who, addr, v as u16, 0xFFFF);
                    self.io_write16(who, addr + 2, (v >> 16) as u16, 0xFFFF);
                }
                2 => self.io_write16(who, addr, v as u16, 0xFFFF),
                _ => {
                    let sh = (addr & 1) * 8;
                    self.io_write16(who, addr & !1, ((v & 0xFF) << sh) as u16, (0xFF << sh) as u16)
                }
            }
            return;
        }
        if let Some((m, o)) = self.slice_mut(l) {
            match size {
                4 => mem::wr32(m, o & !3, v),
                2 => mem::wr16(m, o & !1, v as u16),
                _ => mem::wr8(m, o, v as u8),
            }
        }
    }

    fn io(&mut self, who: Who) -> &mut Io {
        match who {
            Who::Arm9 => &mut self.io9,
            Who::Arm7 => &mut self.io7,
        }
    }

    /// 16-bit I/O read at an even address.
    pub fn io_read16(&mut self, who: Who, addr: u32) -> u16 {
        let off = addr & 0x00FF_FFFE;
        let vcount = self.vcount;
        match (off, who) {
            (0x004, _) => self.io(who).dispstat,
            (0x006, _) => vcount,
            (0x130, _) => self.keyinput,
            (0x132, _) => self.io(who).keycnt,
            (0x136, Who::Arm7) => self.extkeyin,
            (0x180, _) => {
                let other_out = match who {
                    Who::Arm9 => self.io7.ipcsync,
                    Who::Arm7 => self.io9.ipcsync,
                };
                (self.io(who).ipcsync & 0x4F00) | ((other_out >> 8) & 0xF)
            }
            // IPCFIFOCNT until M2: both FIFOs empty.
            (0x184, _) => 0x0101 | (self.io(who).store16(0x184) & 0x8404),
            (0x208 | 0x20A, _) => io::half32(self.io(who).ime, off),
            (0x210 | 0x212, _) => io::half32(self.io(who).ie, off),
            (0x214 | 0x216, _) => io::half32(self.io(who).if_, off),
            // WRAMCNT (ARM9, byte at 247h) / WRAMSTAT (ARM7, byte at 241h).
            (0x246, Who::Arm9) => (self.mem.wramcnt as u16) << 8 | (self.io9.store16(0x246) & 0xFF),
            (0x240, Who::Arm7) => (self.mem.wramcnt as u16) << 8,
            (0x300, _) => {
                let io = self.io(who);
                io.postflg as u16 | (io.store16(0x300) & 0xFF00)
            }
            _ => self.io(who).store16(off),
        }
    }

    /// 16-bit I/O write at an even address; `mask` selects the bytes written.
    pub fn io_write16(&mut self, who: Who, addr: u32, v: u16, mask: u16) {
        let off = addr & 0x00FF_FFFE;
        match (off, who) {
            (0x004, _) => {
                let io = self.io(who);
                let w = 0xFFB8 & mask; // status bits 0-2 are read-only
                io.dispstat = (io.dispstat & !w) | (v & w);
            }
            (0x006, _) => {}
            (0x130, _) => {}
            (0x132, _) => {
                let io = self.io(who);
                io.keycnt = (io.keycnt & !mask) | (v & mask);
            }
            (0x180, _) => {
                let w = 0x4F00 & mask;
                let io = self.io(who);
                io.ipcsync = (io.ipcsync & !w) | (v & w);
                if mask & 0xFF00 != 0 && v & 0x2000 != 0 {
                    let other = match who {
                        Who::Arm9 => &mut self.io7,
                        Who::Arm7 => &mut self.io9,
                    };
                    if other.ipcsync & 0x4000 != 0 {
                        other.if_ |= IRQ_IPCSYNC;
                    }
                }
            }
            (0x208 | 0x20A, _) => {
                let io = self.io(who);
                io.ime = io::merge32(io.ime, off, v, mask) & 1;
            }
            (0x210 | 0x212, _) => {
                let io = self.io(who);
                io.ie = io::merge32(io.ie, off, v, mask);
            }
            (0x214 | 0x216, _) => {
                // Write 1 to acknowledge.
                let io = self.io(who);
                let ack = io::merge32(0, off, v, mask);
                io.if_ &= !ack;
            }
            (0x246, Who::Arm9) => {
                if mask & 0xFF00 != 0 {
                    self.mem.wramcnt = (v >> 8) as u8 & 3;
                }
                self.io9.set_store16(off, v, mask & 0x00FF);
            }
            (0x300, _) => {
                let io = self.io(who);
                if mask & 0x00FF != 0 {
                    // POSTFLG bit 0 can only be set; the ARM9's bit 1 is plain R/W.
                    let keep = io.postflg & 1;
                    io.postflg = keep | (v as u8 & if who == Who::Arm9 { 3 } else { 1 });
                }
                if who == Who::Arm7 && mask & 0xFF00 != 0 {
                    // HALTCNT: mode 2 = halt until an interrupt (sleep and GBA mode later).
                    if (v >> 14) & 3 == 2 {
                        self.halted7 = true;
                    }
                }
                self.io(who).set_store16(off, v, mask & 0xFF00);
            }
            _ => self.io(who).set_store16(off, v, mask),
        }
    }
}

/// The ARM9's view of the system.
pub struct Arm9Bus<'a> {
    pub sys: &'a mut System,
}

/// The ARM7's view of the system.
pub struct Arm7Bus<'a> {
    pub sys: &'a mut System,
}

macro_rules! impl_bus {
    ($t:ident, $who:expr, $clock:ident, $io:ident) => {
        impl Bus for $t<'_> {
            #[inline]
            fn read8(&mut self, addr: u32, _a: Access) -> u8 {
                self.sys.$clock += 1;
                self.sys.read($who, addr, 1) as u8
            }
            #[inline]
            fn read16(&mut self, addr: u32, _a: Access) -> u16 {
                self.sys.$clock += 1;
                self.sys.read($who, addr & !1, 2) as u16
            }
            #[inline]
            fn read32(&mut self, addr: u32, _a: Access) -> u32 {
                self.sys.$clock += 1;
                self.sys.read($who, addr & !3, 4)
            }
            #[inline]
            fn write8(&mut self, addr: u32, v: u8, _a: Access) {
                self.sys.$clock += 1;
                self.sys.write($who, addr, v as u32, 1)
            }
            #[inline]
            fn write16(&mut self, addr: u32, v: u16, _a: Access) {
                self.sys.$clock += 1;
                self.sys.write($who, addr & !1, v as u32, 2)
            }
            #[inline]
            fn write32(&mut self, addr: u32, v: u32, _a: Access) {
                self.sys.$clock += 1;
                self.sys.write($who, addr & !3, v, 4)
            }
            #[inline]
            fn fetch16(&mut self, addr: u32, _a: Access) -> u16 {
                self.sys.$clock += 1;
                self.sys.read($who, addr & !1, 2) as u16
            }
            #[inline]
            fn fetch32(&mut self, addr: u32, _a: Access) -> u32 {
                self.sys.$clock += 1;
                self.sys.read($who, addr & !3, 4)
            }
            #[inline]
            fn idle(&mut self, cycles: u32) {
                self.sys.$clock += cycles as u64;
            }
            #[inline]
            fn now(&self) -> u64 {
                self.sys.$clock
            }
            #[inline]
            fn irq_pending(&self) -> bool {
                self.sys.$io.irq_line()
            }
            #[inline]
            fn vector_base(&self) -> u32 {
                self.sys.vector_base($who)
            }
            fn cp_read(&mut self, cp: u32, op1: u32, crn: u32, crm: u32, op2: u32) -> Option<u32> {
                self.sys.cp_read($who, cp, op1, crn, crm, op2)
            }
            fn cp_write(&mut self, cp: u32, op1: u32, crn: u32, crm: u32, op2: u32, v: u32) -> bool {
                self.sys.cp_write($who, cp, op1, crn, crm, op2, v)
            }
            fn swi_hle(&mut self, _num: u8, _regs: &mut Regs) -> bool {
                // HLE BIOS arrives in M2.
                false
            }
        }
    };
}

impl_bus!(Arm9Bus, Who::Arm9, cycles9, io9);
impl_bus!(Arm7Bus, Who::Arm7, cycles7, io7);
