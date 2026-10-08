//! The console: two CPUs over one `System`, run a frame at a time.
//!
//! Clocks: the ARM7 runs at 33.513982 MHz and the ARM9 at twice that. A scanline is 355 dots of
//! 6 ARM7 cycles (2130), a frame 263 lines (192 visible), so 560190 ARM7 cycles, about 59.83 Hz
//! (GBATEK "DS LCD Video Timings"); HBlank starts at dot 256 (ARM7 cycle 1536 of the line).
//!
//! Scheduling: `time` is the scheduler clock in ARM7 cycles. The CPUs run in slices of at most
//! `SLICE` ARM7 cycles, cut short at the next line event or timer overflow, each CPU catching up
//! to the slice end (the ARM9 to twice it); timers and line events are processed between
//! slices.

use crate::boot;
use crate::cart::{Cart, CartError};
use crate::firmware::{self, UserSettings};
use crate::dma::Timing;
use crate::io::{IRQ_HBLANK, IRQ_VBLANK};
use crate::system::{Arm7Bus, Arm9Bus, System, Who};
use pear_arm::{Arch, Cpu};

pub const SCREEN_W: usize = 256;
pub const SCREEN_H: usize = 192;
pub const LINES: u16 = 263;
pub const ARM7_CYCLES_PER_LINE: u64 = 2130;
pub const ARM9_CYCLES_PER_LINE: u64 = 2 * ARM7_CYCLES_PER_LINE;
/// The rendering engine starts drawing the next frame here (GBATEK "RDLINES_COUNT").
const RENDER_3D_LINE: u16 = 214;
pub const ARM7_HZ: f64 = 33_513_982.0;
/// ARM7 cycle of a line at which HBlank starts.
pub const HBLANK_START: u64 = 1536;
/// Longest CPU slice, in ARM7 cycles.
const SLICE: u64 = 64;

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
    /// Scheduler clock (ARM7 cycles): the start of the current slice.
    pub time: u64,
}

impl Nds {
    /// Load a cartridge image and direct-boot it with the default firmware settings.
    pub fn new(rom: Vec<u8>) -> Result<Nds, CartError> {
        Self::with_settings(rom, &UserSettings::default())
    }

    pub fn with_settings(rom: Vec<u8>, settings: &UserSettings) -> Result<Nds, CartError> {
        Self::with_image(rom, firmware::build(settings))
    }

    /// Boot with a firmware image a host kept from an earlier session (what the games wrote to
    /// the FLASH, such as Wi-Fi Connection settings). An image that is not
    /// [`firmware::usable`] is replaced by the default one.
    pub fn with_firmware(rom: Vec<u8>, image: Vec<u8>) -> Result<Nds, CartError> {
        let image = if firmware::usable(&image) { image } else { firmware::build(&UserSettings::default()) };
        Self::with_image(rom, image)
    }

    fn with_image(rom: Vec<u8>, image: Vec<u8>) -> Result<Nds, CartError> {
        let cart = Cart::load(rom)?;
        let mut nds = Nds {
            arm9: Cpu::with_arch(Arch::V5TE),
            arm7: Cpu::with_arch(Arch::V4T),
            sys: System::new(cart, image),
            top: vec![0; SCREEN_W * SCREEN_H],
            bottom: vec![0; SCREEN_W * SCREEN_H],
            frame: 0,
            time: 0,
        };
        boot::direct_boot(&mut nds.sys, &mut nds.arm9, &mut nds.arm7);
        nds.sys.map_changed();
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
            let base = self.time;
            self.begin_line(line);
            let mut video = std::mem::take(&mut self.sys.video);
            video.line_start(&mut self.sys, line);
            self.sys.video = video;
            if line == SCREEN_H as u16 {
                self.sys.gx_vblank();
                self.sys.dma_trigger(Who::Arm9, Timing::VBlank);
                self.sys.dma_trigger(Who::Arm7, Timing::VBlank);
            }
            if line == RENDER_3D_LINE {
                self.sys.gx_render();
            }
            self.run_to(base + HBLANK_START);
            if line < SCREEN_H as u16 {
                self.draw_line(line as usize);
            }
            self.hblank(line);
            self.run_to(base + ARM7_CYCLES_PER_LINE);
        }
        // the 3D picture drawn since line 214 (on another thread) is complete between frames
        self.sys.gpu3d.sync();
        self.frame += 1;
    }

    /// Run both CPUs and the timers up to scheduler time `target`.
    pub fn run_to(&mut self, target: u64) {
        while self.time < target {
            let mut next = target.min(self.time + SLICE);
            for t in &self.sys.timers {
                if let Some(at) = t.next_event() {
                    next = next.min(at.max(self.time + 1));
                }
            }
            self.run_until(2 * next, next);
            self.time = next;
            self.sys.run_timers(Who::Arm9);
            self.sys.run_timers(Who::Arm7);
            // the sound hardware catches up when a sample is due (and on every register access)
            if self.sys.cycles7 >= self.sys.sound.next_due() {
                self.sys.sound_sync();
            }
        }
    }

    /// Move the sound output produced so far (stereo, [`crate::sound::OUT_HZ`]) into `out`.
    pub fn drain_audio(&mut self, out: &mut Vec<[i16; 2]>) {
        self.sys.sound.drain(out);
    }

    /// Output samples the sound hardware has made since power-on.
    pub fn audio_samples_made(&self) -> u64 {
        self.sys.sound.made()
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
            bus9.sys.cur_pc[0] = self.arm9.regs.r[15];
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
            bus7.sys.cur_pc[1] = self.arm7.regs.r[15];
            self.arm7.step(&mut bus7);
        }
    }

    /// Draw one visible line (at the start of its HBlank).
    fn draw_line(&mut self, line: usize) {
        // Main memory display: the FIFO is fed by DMA (start mode 4), 8 pixels per transfer.
        if (self.sys.io9.store16(2) & 3) == 3 {
            for _ in 0..64 {
                if self.sys.video.mmem_fifo.len() >= SCREEN_W {
                    break;
                }
                self.sys.dma_trigger(Who::Arm9, Timing::MainMemoryDisplay);
            }
        }
        let mut video = std::mem::take(&mut self.sys.video);
        video.render_line(&mut self.sys, line, &mut self.top, &mut self.bottom);
        self.sys.video = video;
    }

    /// HBlank: DISPSTAT.1, its interrupt, and (visible lines only) ARM9 HBlank DMA.
    fn hblank(&mut self, line: u16) {
        let s = &mut self.sys;
        for io in [&mut s.io9, &mut s.io7] {
            io.dispstat |= 2;
            if io.dispstat & 0x10 != 0 {
                io.if_ |= IRQ_HBLANK;
            }
        }
        if line < SCREEN_H as u16 {
            s.dma_trigger(Who::Arm9, Timing::HBlank);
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

    /// Touch the bottom screen at pixel (x, y), or release it (None).
    pub fn set_touch(&mut self, at: Option<(u8, u8)>) {
        self.sys.spi.touch = at.map(|(x, y)| (x, y.min(191)));
    }

    /// Close or open the lid (GBATEK "DS Keypad": EXTKEYIN bit 7, 1 = closed). Opening it raises
    /// the ARM7's "screens unfolding" IRQ (IF bit 22), which wakes a game that slept on closing.
    pub fn set_lid(&mut self, closed: bool) {
        let was = self.sys.extkeyin & 0x80 != 0;
        if closed {
            self.sys.extkeyin |= 0x80;
        } else {
            self.sys.extkeyin &= !0x80;
            if was {
                self.sys.io7.if_ |= crate::io::IRQ_UNFOLD;
            }
        }
    }

    pub fn lid_closed(&self) -> bool {
        self.sys.extkeyin & 0x80 != 0
    }

    /// Set the pressed buttons: the 12-bit Fruit Basket mask (A B Select Start Right Left Up
    /// Down R L X Y, bits 0-11, 1 = pressed).
    pub fn set_buttons(&mut self, mask: u16) {
        self.sys.keyinput = !mask & 0x03FF;
        self.sys.extkeyin = (self.sys.extkeyin & !0x3) | (!(mask >> 10) & 0x3);
    }
}
