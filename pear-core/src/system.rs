//! Everything except the two CPUs: memories, I/O, CP15, timers, DMA, IPC, the maths unit, the
//! cartridge and firmware, and the two memory maps (`Arm9Bus`, `Arm7Bus`).
//!
//! Time: `cycles7` counts ARM7 cycles (33.513982 MHz) and `cycles9` ARM9 cycles (twice that).
//! Devices (timers, display, DMA timing) run on the ARM7 clock; `now(Who::Arm9)` is
//! `cycles9 / 2`. Every access still costs one cycle of the accessing CPU's clock (the
//! access-time tables are an open thread).
//!
//! Sources: GBATEK "DS Memory Maps", "DS Memory Control", "DS I/O Maps", "DS DMA Transfers",
//! "DS Timers", "DS Inter Process Communication (IPC)", "DS Maths", "DS Interrupts".

use crate::bios::Hle;
use crate::cart::Cart;
use crate::cart::bus::{CartBus, IRQ_CART_DONE};
use crate::cp15::Cp15;
use crate::dma::{Dma, Timing};
use crate::io::{self, Io, IRQ_IPCSYNC};
use crate::ipc::IpcFifo;
use crate::math::MathUnit;
use crate::mem::{self, Memory};
use crate::rtc::Rtc;
use crate::gpu3d::Gpu3d;
use crate::sound::{Sound, SoundBus};
use crate::spi::Spi;
use crate::timers::Timers;
use crate::video::Video;
use crate::vram::{Region, Vram};
use crate::wifi::Wifi;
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
    Vram(Region, usize),
    Io,
    Bios(usize),
    /// The empty GBA slot (08000000h-0AFFFFFFh), as the CPU that EXMEMCNT.7 selects sees it.
    GbaSlot,
    /// The ARM7's wifi hardware (04800000h-0480FFFFh).
    Wifi,
    Open,
}

/// Which CPU an access comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    Arm9,
    Arm7,
}

impl Who {
    #[inline]
    pub fn index(self) -> usize {
        self as usize
    }
}

/// IPCFIFORECV.
const FIFO_RECV: u32 = 0x0410_0000;
/// Gamecard bus data in.
const CART_DATA: u32 = 0x0410_0010;

/// IF bit of the geometry command FIFO.
pub const IRQ_GXFIFO: u32 = 1 << 21;
/// The ARM7's wifi interrupt (IE/IF bit 24).
pub const IRQ_WIFI: u32 = 1 << 24;

#[cfg_attr(feature = "savestate", derive(serde::Serialize, serde::Deserialize))]
pub struct System {
    pub mem: Memory,
    pub vram: Vram,
    /// Our own BIOS images: built at power-on, not part of a save state.
    #[cfg_attr(feature = "savestate", serde(skip))]
    pub bios9: Vec<u8>,
    #[cfg_attr(feature = "savestate", serde(skip))]
    pub bios7: Vec<u8>,
    pub io9: Io,
    pub io7: Io,
    pub cp15: Cp15,
    pub timers: [Timers; 2],
    pub dma: [Dma; 2],
    pub fifo: IpcFifo,
    pub math: MathUnit,
    pub hle: [Hle; 2],
    /// ARM7 SPI bus: power management, firmware FLASH, touch screen.
    pub spi: Spi,
    pub rtc: Rtc,
    pub sound: Sound,
    pub gpu3d: Gpu3d,
    /// GXFIFO DMA is being fed (writes to the FIFO from it do not feed it again).
    gx_dma_active: bool,
    pub wifi: Wifi,
    /// 2D engine state outside the registers, capture, main memory display FIFO.
    pub video: Video,
    /// Gamecard bus state (ROMCTRL, command, data port, AUXSPI and the backup chip).
    pub cartbus: CartBus,
    /// Program counter of the instruction each CPU is executing ([ARM9, ARM7]).
    pub cur_pc: [u32; 2],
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
    /// Halted until (IE AND IF) != 0 (HALTCNT, CP15 Wait For Interrupt, SWI Halt/IntrWait).
    pub halted7: bool,
    pub halted9: bool,
    /// The CPUs' page translation caches for plain memory (see `Tlb`), [ARM9 read, ARM9 write,
    /// ARM7 read, ARM7 write]. Rebuilt on demand; flushed whenever the memory map changes.
    #[cfg_attr(feature = "savestate", serde(skip))]
    tlb: [Tlb; 4],
    /// Each CPU's code page (see `fetch`): [ARM9, ARM7].
    #[cfg_attr(feature = "savestate", serde(skip))]
    code: [CodePage; 2],
}

/// The 16K page a CPU last fetched an opcode from, when it is plain memory (a `Tlb` read
/// translation, copied): kind 0 = none, so a zeroed one is empty.
#[derive(Clone, Copy, Default)]
struct CodePage {
    page: u32,
    kind: u8,
    base: u32,
}

/// A direct-mapped cache of 16K-page translations for the CPUs' accesses to plain memory (main
/// RAM, shared and ARM7 WRAM, the TCMs), in front of `loc`. A page is cached only when all of it
/// maps linearly onto one of those memories (TCM edges are 4K-aligned, so a page that a TCM
/// covers in part is checked at every 4K boundary and left to `loc`). Everything else (I/O,
/// VRAM, palette, OAM, the BIOS, the GBA slot, open bus) always goes through `loc`. The map
/// depends only on CP15 (TCMs) and WRAMCNT, and every write to those calls `map_changed`.
#[derive(Clone)]
struct Tlb {
    /// The page number (addr >> 14) each slot holds, or u32::MAX.
    tag: [u32; TLB_SLOTS],
    /// 0 = not plain memory (use `loc`), else a `Mem*` kind.
    kind: [u8; TLB_SLOTS],
    /// The page's byte offset in that memory.
    base: [u32; TLB_SLOTS],
}

const TLB_SLOTS: usize = 256;
const MEM_MAIN: u8 = 1;
const MEM_SWRAM: u8 = 2;
const MEM_WRAM7: u8 = 3;
const MEM_ITCM: u8 = 4;
const MEM_DTCM: u8 = 5;

impl Default for Tlb {
    fn default() -> Self {
        Tlb { tag: [u32::MAX; TLB_SLOTS], kind: [0; TLB_SLOTS], base: [0; TLB_SLOTS] }
    }
}

impl System {
    pub fn new(cart: Cart, firmware: Vec<u8>) -> Self {
        System {
            mem: Memory::new(),
            vram: Vram::new(),
            bios9: crate::bios::image::arm9(),
            bios7: crate::bios::image::arm7(),
            io9: Io::new(),
            io7: Io::new(),
            cp15: Cp15::new(),
            timers: Default::default(),
            dma: Default::default(),
            fifo: IpcFifo::default(),
            math: MathUnit::default(),
            hle: Default::default(),
            spi: Spi::default(),
            rtc: Rtc::default(),
            sound: Sound::default(),
            gpu3d: Gpu3d::default(),
            gx_dma_active: false,
            wifi: Wifi::default(),
            video: Video::default(),
            cartbus: CartBus::default(),
            cur_pc: [0; 2],
            cart,
            firmware,
            keyinput: 0x03FF,
            extkeyin: 0x007F,
            vcount: 0,
            cycles9: 0,
            cycles7: 0,
            halted7: false,
            halted9: false,
            tlb: Default::default(),
            code: Default::default(),
        }
    }

    /// The memory map changed (CP15 TCM settings or WRAMCNT): drop every cached translation.
    pub fn map_changed(&mut self) {
        self.tlb = Default::default();
        self.code = Default::default();
    }

    /// The plain-memory translation of the page holding `addr` for `who` (`write`: the write
    /// view, which differs in the TCMs' load modes): (kind, base offset), or kind 0.
    #[inline(never)]
    fn translate(&self, who: Who, page: u32, write: bool) -> (u8, u32) {
        let start = page << 14;
        let kind_of = |l: Loc| -> Option<(u8, usize)> {
            match l {
                Loc::Main(o) => Some((MEM_MAIN, o)),
                Loc::Swram(o) => Some((MEM_SWRAM, o)),
                Loc::Wram7(o) => Some((MEM_WRAM7, o)),
                Loc::Itcm(o) => Some((MEM_ITCM, o)),
                Loc::Dtcm(o) => Some((MEM_DTCM, o)),
                _ => None,
            }
        };
        let Some((kind, base)) = kind_of(self.loc(who, start, write, true)) else { return (0, 0) };
        // linear over the whole page: every 4K boundary and the last byte
        for off in [0x1000u32, 0x2000, 0x3000, 0x3FFF] {
            match kind_of(self.loc(who, start + off, write, true)) {
                Some((k, o)) if k == kind && o == base + off as usize => {}
                _ => return (0, 0),
            }
        }
        (kind, base as u32)
    }

    #[inline(always)]
    fn plain(&mut self, who: Who, addr: u32, write: bool) -> Option<(u8, usize)> {
        let t = who.index() * 2 + write as usize;
        let page = addr >> 14;
        let i = page as usize % TLB_SLOTS;
        if self.tlb[t].tag[i] != page {
            let (k, b) = self.translate(who, page, write);
            let e = &mut self.tlb[t];
            e.tag[i] = page;
            e.kind[i] = k;
            e.base[i] = b;
        }
        let e = &self.tlb[t];
        let k = e.kind[i];
        if k == 0 {
            return None;
        }
        Some((k, e.base[i] as usize + (addr & 0x3FFF) as usize))
    }

    #[inline(always)]
    fn plain_mem(&mut self, kind: u8) -> &mut [u8] {
        match kind {
            MEM_MAIN => &mut self.mem.main[..],
            MEM_SWRAM => &mut self.mem.shared_wram[..],
            MEM_WRAM7 => &mut self.mem.arm7_wram[..],
            MEM_ITCM => &mut self.mem.itcm[..],
            _ => &mut self.mem.dtcm[..],
        }
    }

    /// Device time (ARM7 cycles) as seen by `who`.
    #[inline]
    pub fn now(&self, who: Who) -> u64 {
        match who {
            Who::Arm9 => self.cycles9 / 2,
            Who::Arm7 => self.cycles7,
        }
    }

    /// Charge `n` cycles of `who`'s own clock.
    #[inline]
    pub fn charge(&mut self, who: Who, n: u64) {
        match who {
            Who::Arm9 => self.cycles9 += n,
            Who::Arm7 => self.cycles7 += n,
        }
    }

    #[inline]
    pub fn io(&mut self, who: Who) -> &mut Io {
        match who {
            Who::Arm9 => &mut self.io9,
            Who::Arm7 => &mut self.io7,
        }
    }

    #[inline]
    pub fn raise(&mut self, who: Who, bits: u32) {
        self.io(who).if_ |= bits;
    }

    /// Exception vector base: the ARM9's comes from CP15, the ARM7's is 0.
    #[inline]
    pub fn vector_base(&self, who: Who) -> u32 {
        match who {
            Who::Arm9 => self.cp15.vector_base(),
            Who::Arm7 => 0,
        }
    }

    /// MRC: only the ARM9 has a coprocessor (CP15); everything else is Undefined.
    #[inline(never)]
    pub fn cp_read(&mut self, who: Who, cp: u32, op1: u32, crn: u32, crm: u32, op2: u32) -> Option<u32> {
        match (who, cp) {
            (Who::Arm9, 15) => self.cp15.read(op1, crn, crm, op2),
            _ => None,
        }
    }

    /// MCR: a Wait For Interrupt command halts the ARM9 until an enabled interrupt is pending.
    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    pub fn cp_write(&mut self, who: Who, cp: u32, op1: u32, crn: u32, crm: u32, op2: u32, v: u32) -> bool {
        match (who, cp) {
            (Who::Arm9, 15) => match self.cp15.write(op1, crn, crm, op2, v) {
                Some(halt) => {
                    self.halted9 |= halt;
                    self.map_changed();
                    true
                }
                None => false,
            },
            _ => false,
        }
    }

    // ------------------------------------------------------------------ memory maps

    fn loc9(&self, addr: u32, write: bool, tcm: bool) -> Loc {
        if tcm {
            if let Some(o) = self.cp15.itcm_offset(addr, write) {
                return Loc::Itcm(o);
            }
            if let Some(o) = self.cp15.dtcm_offset(addr, write) {
                return Loc::Dtcm(o);
            }
        }
        match addr >> 24 {
            0x02 => Loc::Main(addr as usize & (mem::MAIN_RAM_SIZE - 1)),
            0x03 => self.mem.swram9(addr).map_or(Loc::Open, Loc::Swram),
            0x04 => Loc::Io,
            0x05 => Loc::Palette(addr as usize & (mem::PALETTE_SIZE - 1)),
            0x06 => {
                let (r, off) = Vram::arm9_region(addr);
                if self.vram.mapped(r, off) { Loc::Vram(r, off) } else { Loc::Open }
            }
            0x07 => Loc::Oam(addr as usize & (mem::OAM_SIZE - 1)),
            0xFF if addr >= 0xFFFF_0000 => Loc::Bios(addr as usize & 0x7FFF),
            0x08..=0x0A if self.gba_owner() == Who::Arm9 => Loc::GbaSlot,
            _ => Loc::Open,
        }
    }

    fn loc7(&self, addr: u32) -> Loc {
        match addr >> 24 {
            0x00 if addr < 0x4000 => Loc::Bios(addr as usize),
            0x02 => Loc::Main(addr as usize & (mem::MAIN_RAM_SIZE - 1)),
            0x03 if addr < 0x0380_0000 => match self.mem.swram7(addr) {
                Some(o) => Loc::Swram(o),
                None => Loc::Wram7(addr as usize & (mem::ARM7_WRAM_SIZE - 1)),
            },
            0x03 => Loc::Wram7(addr as usize & (mem::ARM7_WRAM_SIZE - 1)),
            0x04 if addr < 0x0480_0000 => Loc::Io,
            0x04 if addr < 0x0481_0000 => Loc::Wifi,
            0x06 => {
                let off = addr as usize & 0x3_FFFF;
                if self.vram.mapped(Region::Arm7, off) { Loc::Vram(Region::Arm7, off) } else { Loc::Open }
            }
            0x08..=0x0A if self.gba_owner() == Who::Arm7 => Loc::GbaSlot,
            _ => Loc::Open,
        }
    }

    fn loc(&self, who: Who, addr: u32, write: bool, tcm: bool) -> Loc {
        match who {
            Who::Arm9 => self.loc9(addr, write, tcm),
            Who::Arm7 => self.loc7(addr),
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
            _ => return None,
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
            _ => return None,
        })
    }

    /// Read `size` (1, 2, 4) bytes at an aligned `addr` as `who`'s CPU sees it.
    #[inline(always)]
    pub fn read(&mut self, who: Who, addr: u32, size: u32) -> u32 {
        if let Some((k, o)) = self.plain(who, addr, false) {
            let m = self.plain_mem(k);
            return match size {
                4 => mem::rd32(m, o & !3),
                2 => mem::rd16(m, o & !1) as u32,
                _ => mem::rd8(m, o) as u32,
            };
        }
        self.read_ex(who, addr, size, true)
    }

    /// An opcode fetch of `size` (2, 4) bytes at an aligned `addr`: `read`, with the CPU's
    /// current code page kept aside so that the next fetches from it skip the translation
    /// cache's lookup. The page holds the same translation `read` would use, and is dropped
    /// with it (`map_changed`); its bytes are read at fetch time, so writes need no check.
    #[inline(always)]
    pub fn fetch(&mut self, who: Who, addr: u32, size: u32) -> u32 {
        let c = self.code[who.index()];
        if c.page == addr >> 14 && c.kind != 0 {
            let m = self.plain_mem(c.kind);
            let o = c.base as usize + (addr & 0x3FFF) as usize;
            return if size == 4 { mem::rd32(m, o) } else { mem::rd16(m, o) as u32 };
        }
        self.fetch_miss(who, addr, size)
    }

    #[inline(never)]
    fn fetch_miss(&mut self, who: Who, addr: u32, size: u32) -> u32 {
        self.code[who.index()] = match self.plain(who, addr, false) {
            Some((kind, o)) => CodePage { page: addr >> 14, kind, base: (o - (addr & 0x3FFF) as usize) as u32 },
            None => CodePage::default(),
        };
        self.read(who, addr, size)
    }

    /// Write `size` bytes of `v` at an aligned `addr` as `who`'s CPU sees it.
    #[inline(always)]
    pub fn write(&mut self, who: Who, addr: u32, v: u32, size: u32) {
        if let Some((k, o)) = self.plain(who, addr, true) {
            let m = self.plain_mem(k);
            match size {
                4 => mem::wr32(m, o & !3, v),
                2 => mem::wr16(m, o & !1, v as u16),
                _ => mem::wr8(m, o, v as u8),
            }
            return;
        }
        self.write_ex(who, addr, v, size, true)
    }

    /// `tcm = false`: the system bus view (DMA cannot reach the TCMs).
    #[inline(never)]
    fn read_ex(&mut self, who: Who, addr: u32, size: u32, tcm: bool) -> u32 {
        let l = self.loc(who, addr, false, tcm);
        match l {
            Loc::Io => {
                if addr & !3 == FIFO_RECV {
                    let before = self.fifo.snapshot();
                    let v = self.fifo.receive(who.index());
                    self.fifo_edges(before);
                    return v;
                }
                if addr & !3 == CART_DATA {
                    let (v, done) = self.cartbus.read_data();
                    if done && self.cartbus.auxspicnt & 0x4000 != 0 {
                        let owner = self.cart_owner();
                        self.raise(owner, IRQ_CART_DONE);
                    }
                    return v >> ((addr & 3) * 8);
                }
                match size {
                    4 => self.io_read16(who, addr) as u32 | (self.io_read16(who, addr + 2) as u32) << 16,
                    2 => self.io_read16(who, addr) as u32,
                    _ => (self.io_read16(who, addr & !1) >> ((addr & 1) * 8)) as u32 & 0xFF,
                }
            }
            Loc::Vram(r, o) => match size {
                4 => self.vram.read32(r, o),
                2 => self.vram.read16(r, o) as u32,
                _ => self.vram.read8(r, o) as u32,
            },
            Loc::GbaSlot => self.gba_slot_read(who, addr, size),
            Loc::Wifi => {
                let now = self.cycles7;
                match size {
                    4 => self.wifi.read16(addr, now) as u32 | (self.wifi.read16(addr + 2, now) as u32) << 16,
                    2 => self.wifi.read16(addr, now) as u32,
                    _ => (self.wifi.read16(addr & !1, now) >> ((addr & 1) * 8)) as u32 & 0xFF,
                }
            }
            Loc::Bios(o) => {
                let img = if who == Who::Arm9 { &self.bios9 } else { &self.bios7 };
                let o = o & !(size as usize - 1);
                if o + size as usize <= img.len() {
                    match size {
                        4 => mem::rd32(img, o),
                        2 => mem::rd16(img, o) as u32,
                        _ => img[o] as u32,
                    }
                } else {
                    0
                }
            }
            _ => match self.slice(l) {
                Some((m, o)) => match size {
                    4 => mem::rd32(m, o & !3),
                    2 => mem::rd16(m, o & !1) as u32,
                    _ => mem::rd8(m, o) as u32,
                },
                None => 0,
            },
        }
    }

    #[inline(never)]
    fn write_ex(&mut self, who: Who, addr: u32, v: u32, size: u32, tcm: bool) {
        let l = self.loc(who, addr, true, tcm);
        match l {
            Loc::Io => {
                if who == Who::Arm9 && (0x400..0x600).contains(&(addr & 0x00FF_FFFF)) {
                    // the geometry engine's FIFO and command ports
                    let off = addr & 0x00FF_FFFF;
                    match size {
                        4 => self.gpu3d.write(off & !3, v),
                        2 => self.gpu3d.write16(off & !1, v as u16),
                        _ => {}
                    }
                    self.gx_after();
                    return;
                }
                if (addr & 0x00FF_FFFC) == 0x188 && size == 4 {
                    let before = self.fifo.snapshot();
                    self.fifo.send(who.index(), v);
                    self.fifo_edges(before);
                    return;
                }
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
            }
            Loc::Vram(r, o) => match size {
                4 => self.vram.write32(r, o, v),
                2 => self.vram.write16(r, o, v as u16),
                // 8-bit writes to VRAM are ignored, except the ARM7's WRAM mode.
                _ if r == Region::Arm7 => self.vram.write8(r, o, v as u8),
                _ => {}
            },
            // 8-bit writes to wifi are ignored.
            Loc::Wifi => {
                let now = self.cycles7;
                match size {
                    4 => {
                        self.wifi.write16(addr, v as u16, now);
                        self.wifi.write16(addr + 2, (v >> 16) as u16, now);
                    }
                    2 => self.wifi.write16(addr, v as u16, now),
                    _ => {}
                }
                if self.wifi.irq() {
                    self.raise(Who::Arm7, IRQ_WIFI);
                }
            }
            // 8-bit writes to palette and OAM are ignored.
            Loc::Palette(_) | Loc::Oam(_) if size == 1 => {}
            _ => {
                if let Some((m, o)) = self.slice_mut(l) {
                    match size {
                        4 => mem::wr32(m, o & !3, v),
                        2 => mem::wr16(m, o & !1, v as u16),
                        _ => mem::wr8(m, o, v as u8),
                    }
                }
            }
        }
    }

    fn fifo_edges(&mut self, before: [u32; 2]) {
        let [e9, e7] = self.fifo.edges(before);
        self.io9.if_ |= e9;
        self.io7.if_ |= e7;
    }

    // ------------------------------------------------------------------ I/O

    /// 16-bit I/O read at an even address.
    pub fn io_read16(&mut self, who: Who, addr: u32) -> u16 {
        let off = addr & 0x00FF_FFFE;
        let vcount = self.vcount;
        let w = who.index();
        match (off, who) {
            (0x004, _) => self.io(who).dispstat,
            (0x006, _) => vcount,
            (0x0B0..=0x0EF, _) => io::half32(self.dma[w].read(off & !3), off),
            (0x100..=0x10F, _) => {
                let n = ((off - 0x100) / 4) as usize;
                if off & 2 == 0 {
                    self.run_timers(who);
                    let now = self.now(who);
                    self.timers[w].counter(n, now)
                } else {
                    self.timers[w].t[n].control
                }
            }
            (0x130, _) => self.keyinput,
            (0x132, _) => self.io(who).keycnt,
            (0x136, Who::Arm7) => (self.extkeyin & !0x40) | if self.spi.pen_down() { 0 } else { 0x40 },
            (0x138, Who::Arm7) => self.rtc.read(),
            (0x1C0, Who::Arm7) => self.spi.read_cnt(),
            (0x1C2, Who::Arm7) => self.spi.data as u16,
            (0x180, _) => {
                let other_out = match who {
                    Who::Arm9 => self.io7.ipcsync,
                    Who::Arm7 => self.io9.ipcsync,
                };
                (self.io(who).ipcsync & 0x4F00) | ((other_out >> 8) & 0xF)
            }
            (0x184, _) => self.fifo.read_cnt(w),
            (0x1A0, _) => self.cartbus.auxspicnt & !0x80,
            (0x1A2, _) => self.cartbus.io_store_aux as u16,
            (0x1A4 | 0x1A6, _) => io::half32(self.cartbus.read_romctrl(), off),
            (0x1A8..=0x1AF, _) => {
                let i = (off - 0x1A8) as usize;
                self.cartbus.cmd[i] as u16 | (self.cartbus.cmd[i + 1] as u16) << 8
            }
            (0x208 | 0x20A, _) => io::half32(self.io(who).ime, off),
            (0x210 | 0x212, _) => io::half32(self.io(who).ie, off),
            (0x214 | 0x216, _) => io::half32(self.io(who).if_, off),
            // VRAMCNT A-D / E-G + WRAMCNT / H-I (ARM9); VRAMSTAT + WRAMSTAT (ARM7).
            (0x240 | 0x242 | 0x244 | 0x246 | 0x248, Who::Arm9) => {
                let b = (off - 0x240) as usize;
                let lo = self.vram.cnt.get(if b >= 8 { b - 1 } else { b }).copied().unwrap_or(0);
                let hi = match b + 1 {
                    7 => self.mem.wramcnt,
                    i if i < 7 => self.vram.cnt[i],
                    i => self.vram.cnt[i - 1],
                };
                lo as u16 | (hi as u16) << 8
            }
            (0x240, Who::Arm7) => self.vram.stat() as u16 | (self.mem.wramcnt as u16) << 8,
            (0x280, Who::Arm9) => self.math.divcnt,
            (0x290..=0x2AF, Who::Arm9) => {
                let v = match off & !7 {
                    0x290 => self.math.numer,
                    0x298 => self.math.denom,
                    0x2A0 => self.math.result,
                    _ => self.math.remainder,
                };
                (v >> ((off & 6) * 8)) as u16
            }
            (0x2B0, Who::Arm9) => self.math.sqrtcnt,
            (0x2B4 | 0x2B6, Who::Arm9) => io::half32(self.math.sqrt_result, off),
            (0x2B8..=0x2BF, Who::Arm9) => (self.math.sqrt_param >> ((off & 6) * 8)) as u16,
            (0x300, _) => {
                let io = self.io(who);
                io.postflg as u16 | (io.store16(0x300) & 0xFF00)
            }
            // GXSTAT from the geometry engine; the IRQ condition bits read as written.
            (0x600, Who::Arm9) => self.gpu3d.gxstat() as u16,
            (0x602, Who::Arm9) => (self.gpu3d.gxstat() >> 16) as u16 | (self.io9.store16(0x602) & 0xC000),
            // DISP3DCNT: bit 13 = polygon / vertex RAM overflow.
            (0x60, Who::Arm9) => (self.io9.store16(0x60) & 0x4FFF) | (self.gpu3d.geo.overflow as u16) << 13,
            // RDLINES_COUNT: the renderer is never late.
            (0x320, Who::Arm9) => 46,
            (0x604..=0x6A3, Who::Arm9) => (self.gpu3d.read_result(off & !3) >> ((off & 2) * 8)) as u16,
            // SOUNDxCNT and SNDCAPxCNT: the Busy bits clear as the hardware plays.
            (0x400..=0x51E, Who::Arm7) => {
                self.sound_sync();
                self.io7.store16(off)
            }
            _ => self.io(who).store16(off),
        }
    }

    /// 16-bit I/O write at an even address; `mask` selects the bytes written.
    pub fn io_write16(&mut self, who: Who, addr: u32, v: u16, mask: u16) {
        let off = addr & 0x00FF_FFFE;
        let w = who.index();
        match (off, who) {
            (0x004, _) => {
                let io = self.io(who);
                let wm = 0xFFB8 & mask; // status bits 0-2 are read-only
                io.dispstat = (io.dispstat & !wm) | (v & wm);
            }
            (0x006, _) => {}
            (0x0B0..=0x0EF, _) => self.dma_write(who, off, v, mask),
            (0x1A0, _) => {
                let c = &mut self.cartbus;
                c.auxspicnt = (c.auxspicnt & !mask) | (v & mask & 0xE043);
                if c.auxspicnt & 0x8000 == 0 {
                    c.backup.deselect();
                }
            }
            (0x1A2, _) => {
                let c = &mut self.cartbus;
                if mask & 0xFF != 0 && c.auxspicnt & 0xA000 == 0xA000 {
                    let pc = self.cur_pc[who.index()];
                    let r = c.backup.transfer(v as u8, pc);
                    c.io_store_aux = r;
                    if let Some(log) = &mut c.log {
                        log.push(format!("aux {:02x} -> {r:02x} pc {pc:08x} cnt {:04x}", v as u8, c.auxspicnt));
                    }
                    if c.auxspicnt & 0x40 == 0 {
                        c.backup.deselect();
                    }
                }
            }
            (0x1A4 | 0x1A6, _) => {
                let romctrl = io::merge32(self.cartbus.romctrl, off, v, mask);
                if off == 0x1A6 && mask & 0x8000 != 0 {
                    let started = self.cartbus.write_romctrl(romctrl, &self.cart.rom, self.cart.chip_id);
                    if started {
                        self.cart_started();
                    }
                } else {
                    self.cartbus.romctrl = (romctrl & !(1 << 31)) | (self.cartbus.romctrl & (1 << 31));
                }
            }
            (0x1A8..=0x1AF, _) => {
                let i = (off - 0x1A8) as usize;
                if mask & 0xFF != 0 {
                    self.cartbus.cmd[i] = v as u8;
                }
                if mask & 0xFF00 != 0 {
                    self.cartbus.cmd[i + 1] = (v >> 8) as u8;
                }
            }
            (0x100..=0x10F, _) => {
                let n = ((off - 0x100) / 4) as usize;
                self.run_timers(who);
                let now = self.now(who);
                let t = &mut self.timers[w];
                if off & 2 == 0 {
                    let r = (t.t[n].reload & !mask) | (v & mask);
                    t.write_reload(n, r);
                } else {
                    let c = (t.t[n].control & !mask) | (v & mask);
                    t.write_control(n, c, now);
                }
            }
            (0x130, _) => {}
            (0x138, Who::Arm7) => {
                let v = (self.rtc.read() & !mask) | (v & mask);
                let secs = self.cycles7 / crate::nds::ARM7_HZ as u64;
                self.rtc.write(v, secs);
            }
            (0x1C0, Who::Arm7) => self.spi.write_cnt(v, mask),
            (0x1C2, Who::Arm7) => {
                if mask & 0xFF != 0 {
                    let irq = self.spi.transfer(v as u8, &mut self.firmware);
                    self.io7.if_ |= irq;
                }
            }
            (0x132, _) => {
                let io = self.io(who);
                io.keycnt = (io.keycnt & !mask) | (v & mask);
            }
            (0x180, _) => {
                let wm = 0x4F00 & mask;
                let io = self.io(who);
                io.ipcsync = (io.ipcsync & !wm) | (v & wm);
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
            (0x184, _) => {
                let before = self.fifo.snapshot();
                self.fifo.write_cnt(w, v, mask);
                self.fifo_edges(before);
            }
            (0x188, _) => {
                // A 16-bit write to IPCFIFOSEND sends the (zero-extended) halfword.
                if mask == 0xFFFF {
                    let before = self.fifo.snapshot();
                    self.fifo.send(w, v as u32);
                    self.fifo_edges(before);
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
                let io = self.io(who);
                let ack = io::merge32(0, off, v, mask);
                io.if_ &= !ack;
                // the GXFIFO IRQ is level-triggered: acknowledged while its condition holds,
                // it is requested again
                if who == Who::Arm9 {
                    self.gxfifo_irq();
                }
            }
            (0x240 | 0x242 | 0x244 | 0x246 | 0x248, Who::Arm9) => {
                for byte in 0..2u32 {
                    if mask & (0xFF << (8 * byte)) == 0 {
                        continue;
                    }
                    let b = (v >> (8 * byte)) as u8;
                    match off - 0x240 + byte {
                        r @ 0..=6 => self.vram.set_cnt(r as usize, b),
                        7 => {
                            self.mem.wramcnt = b & 3;
                            self.map_changed();
                        }
                        r => self.vram.set_cnt(r as usize - 1, b),
                    }
                }
            }
            (0x280, Who::Arm9) => {
                self.math.divcnt = (self.math.divcnt & !(mask & 3)) | (v & mask & 3);
                self.math.divide();
            }
            (0x290..=0x29F, Who::Arm9) => {
                let sh = (off & 6) * 8;
                let field = if off < 0x298 { &mut self.math.numer } else { &mut self.math.denom };
                let m = (mask as u64) << sh;
                *field = (*field & !m) | ((v as u64) << sh & m);
                self.math.divide();
            }
            (0x2B0, Who::Arm9) => {
                self.math.sqrtcnt = (self.math.sqrtcnt & !(mask & 1)) | (v & mask & 1);
                self.math.sqrt();
            }
            (0x2B8..=0x2BF, Who::Arm9) => {
                let sh = (off & 6) * 8;
                let m = (mask as u64) << sh;
                self.math.sqrt_param = (self.math.sqrt_param & !m) | ((v as u64) << sh & m);
                self.math.sqrt();
            }
            (0x28..=0x2F | 0x38..=0x3F | 0x1028..=0x102F | 0x1038..=0x103F, Who::Arm9) => {
                self.io9.set_store16(off, v, mask);
                self.video.ref_written(off >= 0x1000, off & 0xFFF);
            }
            (0x68 | 0x6A, Who::Arm9) => {
                // DISP_MMEM_FIFO: two pixels per word, one per halfword written.
                if mask == 0xFFFF && self.video.mmem_fifo.len() < 0x2000 {
                    self.video.mmem_fifo.push_back(v);
                }
            }
            (0x300, _) => {
                let io = self.io(who);
                if mask & 0x00FF != 0 {
                    // POSTFLG bit 0 can only be set; the ARM9's bit 1 is plain R/W.
                    let keep = io.postflg & 1;
                    io.postflg = keep | (v as u8 & if who == Who::Arm9 { 3 } else { 1 });
                }
                if who == Who::Arm7 && mask & 0xFF00 != 0 {
                    // HALTCNT: mode 2 = halt, mode 3 = sleep; both wait for an enabled interrupt
                    // (sleep's wake-up sources, the lid among them, are IRQs too). GBA mode: never.
                    if (v >> 14) & 3 >= 2 {
                        self.halted7 = true;
                    }
                }
                self.io(who).set_store16(off, v, mask & 0xFF00);
            }
            (0x400..=0x51E, Who::Arm7) => {
                // Run the sound hardware up to now, then apply the write from here on.
                self.sound_sync();
                let was = self.io7.store16(off);
                self.io7.set_store16(off, v, mask);
                let new = self.io7.store16(off);
                if off < 0x500 && off & 0xF == 2 {
                    let n = ((off - 0x400) >> 4) as usize;
                    if new & 0x8000 == 0 {
                        self.sound.stop(n);
                    } else if was & 0x8000 == 0 {
                        let mut view = SoundView { mem: &mut self.mem, vram: &mut self.vram, io7: &mut self.io7 };
                        self.sound.start(n, &mut view);
                    }
                }
                if off == 0x508 {
                    for x in 0..2 {
                        let bit = 0x80 << (8 * x);
                        if new & bit == 0 {
                            self.sound.stop_capture(x);
                        } else if was & bit == 0 {
                            self.sound.start_capture(x);
                        }
                    }
                }
            }
            (0x600 | 0x602, Who::Arm9) => {
                // only the IRQ condition (bits 30-31) is writable; bit 15 acknowledges a
                // matrix stack error
                if off == 0x600 && v & mask & 0x8000 != 0 {
                    self.gpu3d.ack_stack_error();
                }
                if off == 0x602 {
                    self.io9.set_store16(off, v, mask & 0xC000);
                    self.gxfifo_irq();
                }
            }
            (0x610, Who::Arm9) => {
                self.io9.set_store16(off, v, mask);
                self.gpu3d.geo.disp_1dot = (self.io9.store16(0x610) & 0x7FFF) as u32;
            }
            (0x60, Who::Arm9) => {
                // DISP3DCNT: writing 1 to bit 13 acknowledges a polygon / vertex RAM overflow
                if v & mask & 0x2000 != 0 {
                    self.gpu3d.geo.overflow = false;
                }
                self.io9.set_store16(off, v, mask & !0x3000);
            }
            _ => self.io(who).set_store16(off, v, mask),
        }
    }

    /// GXFIFO IRQ (21): requested for as long as its GXSTAT condition holds (1: less than half
    /// full, 2: empty).
    pub fn gxfifo_irq(&mut self) {
        let n = self.gpu3d.fifo_len();
        let hold = match self.io9.store16(0x602) >> 14 {
            1 => n < 128,
            2 => n == 0,
            _ => false,
        };
        if hold {
            self.raise(Who::Arm9, IRQ_GXFIFO);
        }
    }

    /// After anything that moves the geometry FIFO: feed GXFIFO DMA while the FIFO is less than
    /// half full (112 words a burst, GBATEK "GXFIFO Access via DMA"), then the IRQ.
    pub fn gx_after(&mut self) {
        if !self.gx_dma_active {
            self.gx_dma_active = true;
            for n in 0..4 {
                loop {
                    let c = &self.dma[0].ch[n];
                    if !c.enabled() || c.timing(true) != Timing::GeometryFifo || self.gpu3d.fifo_len() >= 128 {
                        break;
                    }
                    self.run_dma_units(Who::Arm9, n, 112);
                }
            }
            self.gx_dma_active = false;
        }
        self.gxfifo_irq();
    }

    /// Line 192: a pending SWAP_BUFFERS takes effect and the geometry engine resumes.
    pub fn gx_vblank(&mut self) {
        self.gpu3d.vblank();
        self.gx_after();
    }

    /// Line 214: the rendering engine draws the swapped polygons.
    pub fn gx_render(&mut self) {
        self.gpu3d.render(&self.vram, &self.io9);
    }

    // ------------------------------------------------------------------ timers

    /// Process `who`'s timer overflows up to its current time.
    pub fn run_timers(&mut self, who: Who) {
        let now = self.now(who);
        let irq = self.timers[who.index()].run_until(now);
        if irq != 0 {
            self.raise(who, irq);
        }
    }

    // ------------------------------------------------------------------ DMA

    fn dma_write(&mut self, who: Who, off: u32, v: u16, mask: u16) {
        let arm9 = who == Who::Arm9;
        let d = &mut self.dma[who.index()];
        if off >= 0xE0 {
            if arm9 {
                let i = ((off - 0xE0) / 4) as usize;
                d.fill[i] = io::merge32(d.fill[i], off, v, mask);
            }
            return;
        }
        let n = ((off - 0xB0) / 12) as usize;
        let c = &mut d.ch[n];
        match ((off - 0xB0) % 12) & !2 {
            0 => c.sad = io::merge32(c.sad, off, v, mask),
            4 => c.dad = io::merge32(c.dad, off, v, mask),
            _ => {
                let was = c.enabled();
                c.cnt = io::merge32(c.cnt, off, v, mask);
                if !was && c.enabled() {
                    c.latch(arm9, n);
                    match c.timing(arm9) {
                        Timing::Immediate => self.run_dma(who, n),
                        Timing::GeometryFifo => self.gx_after(),
                        Timing::DsCart if self.cartbus.pending() && who == self.cart_owner() => self.cart_dma(),
                        _ => {}
                    }
                }
            }
        }
    }

    /// Run the sound hardware up to the ARM7's current cycle.
    pub fn sound_sync(&mut self) {
        let mut view = SoundView { mem: &mut self.mem, vram: &mut self.vram, io7: &mut self.io7 };
        self.sound.run(self.cycles7, &mut view);
    }

    /// The CPU that owns the GBA slot (EXMEMCNT.7: 0 = ARM9, 1 = ARM7); for the other one the
    /// whole slot reads zero.
    pub fn gba_owner(&self) -> Who {
        if self.io9.store16(0x204) & 0x0080 != 0 { Who::Arm7 } else { Who::Arm9 }
    }

    /// No cartridge in the GBA slot (GBATEK, DS Memory Control): the SRAM region is FFh-filled
    /// (High-Z); the ROM region holds increasing halfwords Addr/2, ORed with FE08h at the
    /// 10-cycle first access time and FFFFh (High-Z) at 18 cycles. The access time is the
    /// reading CPU's own EXMEMCNT bits 2-3.
    fn gba_slot_read(&self, who: Who, addr: u32, size: u32) -> u32 {
        if addr >= 0x0A00_0000 {
            return if size == 4 { 0xFFFF_FFFF } else if size == 2 { 0xFFFF } else { 0xFF };
        }
        let cnt = if who == Who::Arm9 { self.io9.store16(0x204) } else { self.io7.store16(0x204) };
        let half = |a: u32| -> u32 {
            let v = (a >> 1) & 0xFFFF;
            match (cnt >> 2) & 3 {
                0 => v | 0xFE08,
                3 => 0xFFFF,
                _ => v,
            }
        };
        match size {
            4 => half(addr & !3) | half((addr & !3) + 2) << 16,
            2 => half(addr & !1),
            _ => (half(addr & !1) >> ((addr & 1) * 8)) & 0xFF,
        }
    }

    /// The CPU that owns the gamecard bus (EXMEMCNT.11: 0 = ARM9, 1 = ARM7).
    pub fn cart_owner(&self) -> Who {
        if self.io9.store16(0x204) & 0x0800 != 0 { Who::Arm7 } else { Who::Arm9 }
    }

    /// A gamecard block started: an empty one completes at once; otherwise feed card DMA.
    fn cart_started(&mut self) {
        if !self.cartbus.pending() {
            if self.cartbus.auxspicnt & 0x4000 != 0 {
                let owner = self.cart_owner();
                self.raise(owner, IRQ_CART_DONE);
            }
            return;
        }
        self.cart_dma();
    }

    /// Card DMA: a channel in "DS cartridge" mode moves one word per data-ready, so run it until
    /// the block is drained (or no channel takes it).
    fn cart_dma(&mut self) {
        let owner = self.cart_owner();
        for _ in 0..0x1000 {
            if !self.cartbus.pending() {
                break;
            }
            let before = self.cartbus.remaining();
            self.dma_trigger(owner, Timing::DsCart);
            if self.cartbus.remaining() == before {
                break;
            }
        }
    }

    /// Start every enabled channel of `who` waiting for `timing`.
    pub fn dma_trigger(&mut self, who: Who, timing: Timing) {
        let arm9 = who == Who::Arm9;
        for n in 0..4 {
            let c = &self.dma[who.index()].ch[n];
            if c.enabled() && c.timing(arm9) == timing {
                self.run_dma(who, n);
            }
        }
    }

    /// Run channel `n` of `who` to completion (the CPU waits; 2 cycles per unit for now).
    fn run_dma(&mut self, who: Who, n: usize) {
        self.run_dma_units(who, n, u32::MAX);
    }

    /// Run at most `max` units of channel `n`; the channel stays enabled while units remain.
    fn run_dma_units(&mut self, who: Who, n: usize, max: u32) {
        let arm9 = who == Who::Arm9;
        let mut c = self.dma[who.index()].ch[n];
        let rest = c.count.saturating_sub(max);
        c.count = c.count.min(max);
        let word = c.cnt & (1 << 26) != 0;
        let unit = if word { 4 } else { 2 };
        let step = |ctl: u32| -> u32 {
            match ctl {
                0 | 3 => unit,
                1 => unit.wrapping_neg(),
                _ => 0,
            }
        };
        let dctl = (c.cnt >> 21) & 3;
        let sctl = (c.cnt >> 23) & 3;
        let (mut src, mut dst) = (c.src, c.dst);
        for _ in 0..c.count {
            if word {
                let v = self.read_ex(who, src & !3, 4, false);
                self.write_ex(who, dst & !3, v, 4, false);
            } else {
                let v = self.read_ex(who, src & !1, 2, false);
                self.write_ex(who, dst & !1, v, 2, false);
            }
            src = src.wrapping_add(step(sctl));
            dst = dst.wrapping_add(step(dctl));
        }
        self.charge(who, 2 * c.count as u64 * if arm9 { 2 } else { 1 });
        let timing = c.timing(arm9);
        let ch = &mut self.dma[who.index()].ch[n];
        ch.src = src;
        ch.dst = dst;
        if rest > 0 {
            // a burst: the rest waits for the next trigger
            ch.count = rest;
            return;
        }
        if c.cnt & (1 << 25) != 0 && timing != Timing::Immediate {
            ch.count = ch.units(arm9, n);
            if dctl == 3 {
                ch.dst = ch.dad & if arm9 { 0x0FFF_FFFE } else { 0x07FF_FFFE };
            }
        } else {
            ch.cnt &= !0x8000_0000;
        }
        if c.cnt & (1 << 30) != 0 {
            self.raise(who, 1 << (8 + n));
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
                self.sys.fetch($who, addr & !1, 2) as u16
            }
            #[inline]
            fn fetch32(&mut self, addr: u32, _a: Access) -> u32 {
                self.sys.$clock += 1;
                self.sys.fetch($who, addr & !3, 4)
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
            fn swi_hle(&mut self, num: u8, regs: &mut Regs) -> bool {
                self.sys.swi($who, num, regs)
            }
            #[inline]
            fn hle_vector(&mut self, regs: &mut Regs) -> bool {
                self.sys.hle[$who.index()].active() && self.sys.hle_resume($who, regs)
            }
        }
    };
}

impl_bus!(Arm9Bus, Who::Arm9, cycles9, io9);
impl_bus!(Arm7Bus, Who::Arm7, cycles7, io7);

/// The sound hardware's view: the ARM7's I/O registers and the memory it can reach (main RAM,
/// shared and ARM7 WRAM, ARM7 VRAM), without side effects. Borrows only those fields, so the
/// sound state is used in place.
struct SoundView<'a> {
    mem: &'a mut Memory,
    vram: &'a mut Vram,
    io7: &'a mut Io,
}

enum SoundLoc {
    Main(usize),
    Swram(usize),
    Wram7(usize),
    Vram(usize),
    None,
}

impl SoundView<'_> {
    fn loc(&self, addr: u32) -> SoundLoc {
        match addr >> 24 {
            0x02 => SoundLoc::Main(addr as usize & (mem::MAIN_RAM_SIZE - 1)),
            0x03 if addr < 0x0380_0000 => match self.mem.swram7(addr) {
                Some(o) => SoundLoc::Swram(o),
                None => SoundLoc::Wram7(addr as usize & (mem::ARM7_WRAM_SIZE - 1)),
            },
            0x03 => SoundLoc::Wram7(addr as usize & (mem::ARM7_WRAM_SIZE - 1)),
            0x06 => {
                let off = addr as usize & 0x3_FFFF;
                if self.vram.mapped(Region::Arm7, off) { SoundLoc::Vram(off) } else { SoundLoc::None }
            }
            _ => SoundLoc::None,
        }
    }

    fn slice(&mut self, l: &SoundLoc) -> Option<(&mut [u8], usize)> {
        Some(match *l {
            SoundLoc::Main(o) => (&mut self.mem.main[..], o),
            SoundLoc::Swram(o) => (&mut self.mem.shared_wram[..], o),
            SoundLoc::Wram7(o) => (&mut self.mem.arm7_wram[..], o),
            _ => return None,
        })
    }
}

impl SoundBus for SoundView<'_> {
    fn reg(&self, off: u32) -> u16 {
        self.io7.store16(off)
    }

    fn set_reg(&mut self, off: u32, v: u16, mask: u16) {
        self.io7.set_store16(off, v, mask)
    }

    fn read16(&mut self, addr: u32) -> u16 {
        let l = self.loc(addr & !1);
        match l {
            SoundLoc::Vram(o) => self.vram.read16(Region::Arm7, o),
            _ => self.slice(&l).map_or(0, |(m, o)| mem::rd16(m, o & !1)),
        }
    }

    fn write16(&mut self, addr: u32, v: u16) {
        let l = self.loc(addr & !1);
        match l {
            SoundLoc::Vram(o) => self.vram.write16(Region::Arm7, o, v),
            _ => {
                if let Some((m, o)) = self.slice(&l) {
                    mem::wr16(m, o & !1, v)
                }
            }
        }
    }

    fn write8(&mut self, addr: u32, v: u8) {
        let l = self.loc(addr);
        match l {
            SoundLoc::Vram(o) => self.vram.write8(Region::Arm7, o, v),
            _ => {
                if let Some((m, o)) = self.slice(&l) {
                    mem::wr8(m, o, v)
                }
            }
        }
    }
}
