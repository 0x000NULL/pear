//! The console: two CPUs over one `System`, run a frame at a time.
//!
//! Clocks: the ARM7 runs at 33.513982 MHz and the ARM9 at twice that. A scanline is 355 dots of
//! 6 ARM7 cycles (2130), a frame 263 lines (192 visible), so 560190 ARM7 cycles, about 59.83 Hz
//! (GBATEK "DS LCD Video Timings"). The CPUs are interleaved a scanline at a time for now.

use crate::boot;
use crate::cart::{Cart, CartError};
use crate::firmware::{self, UserSettings};
use crate::io::IRQ_VBLANK;
use crate::system::{Arm7Bus, Arm9Bus, System};
use pear_arm::{Arch, Cpu};

pub const SCREEN_W: usize = 256;
pub const SCREEN_H: usize = 192;
pub const LINES: u16 = 263;
pub const ARM7_CYCLES_PER_LINE: u64 = 2130;
pub const ARM9_CYCLES_PER_LINE: u64 = 2 * ARM7_CYCLES_PER_LINE;
pub const ARM7_HZ: f64 = 33_513_982.0;

/// Frame rate: ARM7 clock / (2130 * 263).
pub fn frame_rate() -> f64 {
    ARM7_HZ / (ARM7_CYCLES_PER_LINE as f64 * LINES as f64)
}

pub struct Nds {
    pub arm9: Cpu,
    pub arm7: Cpu,
    pub sys: System,
    /// Top and bottom screens, 0x00RRGGBB, 256x192 each.
    pub top: Vec<u32>,
    pub bottom: Vec<u32>,
    pub frame: u64,
}

impl Nds {
    /// Load a cartridge image and direct-boot it with the default firmware settings.
    pub fn new(rom: Vec<u8>) -> Result<Nds, CartError> {
        Self::with_settings(rom, &UserSettings::default())
    }

    pub fn with_settings(rom: Vec<u8>, settings: &UserSettings) -> Result<Nds, CartError> {
        let cart = Cart::load(rom)?;
        let mut nds = Nds {
            arm9: Cpu::with_arch(Arch::V5TE),
            arm7: Cpu::with_arch(Arch::V4T),
            sys: System::new(cart, firmware::build(settings)),
            top: vec![0; SCREEN_W * SCREEN_H],
            bottom: vec![0; SCREEN_W * SCREEN_H],
            frame: 0,
        };
        boot::direct_boot(&mut nds.sys, &mut nds.arm9, &mut nds.arm7);
        Ok(nds)
    }

    /// Execute one ARM9 instruction (or exception entry).
    pub fn step9(&mut self) {
        self.arm9.step(&mut Arm9Bus { sys: &mut self.sys });
    }

    /// Execute one ARM7 instruction (or exception entry).
    pub fn step7(&mut self) {
        self.arm7.step(&mut Arm7Bus { sys: &mut self.sys });
    }

    /// Run until the start of the next frame (line 0).
    pub fn run_frame(&mut self) {
        for line in 0..LINES {
            self.begin_line(line);
            if line == SCREEN_H as u16 {
                crate::video::render(&self.sys, &mut self.top, &mut self.bottom);
            }
            let t9 = self.sys.cycles9 + ARM9_CYCLES_PER_LINE;
            let t7 = self.sys.cycles7 + ARM7_CYCLES_PER_LINE;
            self.run_until(t9, t7);
        }
        self.frame += 1;
    }

    fn run_until(&mut self, t9: u64, t7: u64) {
        let mut bus9 = Arm9Bus { sys: &mut self.sys };
        while bus9.sys.cycles9 < t9 {
            if bus9.sys.halted9 {
                if bus9.sys.io9.ie & bus9.sys.io9.if_ == 0 {
                    bus9.sys.cycles9 = t9;
                    break;
                }
                bus9.sys.halted9 = false;
            }
            self.arm9.step(&mut bus9);
        }
        let mut bus7 = Arm7Bus { sys: &mut self.sys };
        while bus7.sys.cycles7 < t7 {
            if bus7.sys.halted7 {
                if bus7.sys.io7.ie & bus7.sys.io7.if_ == 0 {
                    bus7.sys.cycles7 = t7;
                    break;
                }
                bus7.sys.halted7 = false;
            }
            self.arm7.step(&mut bus7);
        }
    }

    /// VCOUNT and the DISPSTAT flags at the start of `line`, with their interrupts.
    fn begin_line(&mut self, line: u16) {
        let s = &mut self.sys;
        s.vcount = line;
        for io in [&mut s.io9, &mut s.io7] {
            let mut st = io.dispstat & !0x0007;
            if (192..262).contains(&line) {
                st |= 1;
            }
            let target = (io.dispstat >> 8) | (io.dispstat & 0x80) << 1;
            if line == target {
                st |= 4;
                if io.dispstat & 0x20 != 0 {
                    io.if_ |= crate::io::IRQ_VCOUNT;
                }
            }
            if line == 192 && io.dispstat & 0x08 != 0 {
                io.if_ |= IRQ_VBLANK;
            }
            io.dispstat = st;
        }
    }

    /// Set the pressed buttons: the 12-bit Fruit Basket mask (A B Select Start Right Left Up
    /// Down R L X Y, bits 0-11, 1 = pressed).
    pub fn set_buttons(&mut self, mask: u16) {
        self.sys.keyinput = !mask & 0x03FF;
        self.sys.extkeyin = (self.sys.extkeyin & !0x3) | (!(mask >> 10) & 0x3);
    }
}
