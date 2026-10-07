//! Pear's C ABI for the Fruit Basket mobile apps: `fb_pear_*`, as specified by fruit-basket-ios
//! `docs/CORE-ABI.md`: all of v1.0 and v1.1, plus the additive v1.2 (`FbScreens`,
//! `fb_pear_screens`, `fb_pear_set_touch`, `fb_pear_set_lid`), whose Pear-side description is
//! `docs/ffi-v1.2.md`. This crate is an rlib; each app's one native library links it.
//! Never add frontend dependencies here: it must build for aarch64-apple-ios(-sim) and
//! aarch64-linux-android.
//!
//! Every function accepts a NULL core and returns an error or zero. No panic crosses the
//! boundary: each body runs under `catch_unwind`, and a panic poisons the core, so every later
//! call returns `FB_ERR_PANIC` or zero until `fb_pear_destroy`.
//!
//! The frame is the two screens stacked, 256 x 384 RGBA8888 (top in rows 0-191), converted here
//! once per frame into a buffer whose pointer never moves. Buttons, touch and lid are host
//! inputs: the core keeps the last values the app set and re-applies them after a reset (and,
//! after a state load), so a loaded state never leaves the pen down or the lid in a
//! position the app doesn't show.
//!
//! Sound: the core mixes at the DS's 32768 Hz; `fb_pear_audio_read` yields it at 48 kHz,
//! linearly interpolated, exactly 48000 frames per emulated second.
//!
//! # Safety
//!
//! The functions are `unsafe` because they take raw pointers. Every pointer must be NULL or valid
//! for the documented length for the duration of the call; a core must come from
//! `fb_pear_create`, not yet destroyed, and be used from one thread at a time. A state buffer
//! goes back through `fb_pear_buffer_free` with the length it was returned with.

#![allow(clippy::missing_safety_doc)] // the shared contract above covers every function

use std::cell::Cell;
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};

#[cfg(test)]
use pear_core::nds::{ARM7_CYCLES_PER_LINE, LINES};
use pear_core::{Nds, SCREEN_H, SCREEN_W};

pub const ABI_VERSION: u32 = 1;
/// The minor CORE-ABI version Pear implements (v1.2).
pub const ABI_MINOR: u32 = 2;
/// The core's version string, for the apps' about screens.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// What `fb_pear_audio_read` produces.
pub const SAMPLE_RATE: u32 = 48_000;
/// The audio ring keeps at most this many stereo frames (200 ms); older ones are dropped.
pub const AUDIO_CAP: usize = SAMPLE_RATE as usize / 5;
/// The stacked frame.
pub const WIDTH: u32 = SCREEN_W as u32;
pub const HEIGHT: u32 = 2 * SCREEN_H as u32;
/// Bytes of one stacked frame: 256x384 RGBA, the top screen in rows 0-191.
pub const FRAME_BYTES: usize = SCREEN_W * SCREEN_H * 2 * 4;
/// The ARM7 clock (33513982 Hz) over 2130 x 263 cycles per frame, reduced by 2.
pub const FPS_NUM: u32 = 16_756_991;
pub const FPS_DEN: u32 = 280_095;
const ARM7_HZ: u64 = 33_513_982;
#[cfg(test)]
const CYCLES_PER_FRAME: u64 = ARM7_CYCLES_PER_LINE * LINES as u64;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FbStatus {
    Ok = 0,
    ErrArg = 1,
    ErrRom = 2,
    ErrBios = 3,
    ErrState = 4,
    ErrSave = 5,
    ErrPanic = 6,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FbInfo {
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub sample_rate: u32,
    pub ports: u32,
}

/// CORE-ABI v1.1 `FbDisplayFlags`. Pear's frame never changes size, so none is set.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FbDisplayFlags {
    DisplayVariableSize = 1 << 0,
}

/// CORE-ABI v1.1 `FbDisplay`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FbDisplay {
    pub base_width: u32,
    pub base_height: u32,
    pub max_width: u32,
    pub max_height: u32,
    pub tv_par_num: u32,
    pub tv_par_den: u32,
    pub flags: u32,
}

/// CORE-ABI v1.2: one screen inside the framebuffer, in framebuffer pixels. `touch` is 1 when
/// touches on this rect go to `fb_pear_set_touch`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FbScreenRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub touch: u32,
}

/// CORE-ABI v1.2 `FB_MAX_SCREENS`.
pub const FB_MAX_SCREENS: usize = 4;

/// CORE-ABI v1.2: the screens a frame holds; unused entries are zero. The index order is
/// stable, but apps select the touch screen by the `touch` flag, not by index.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FbScreens {
    pub count: u32,
    pub screen: [FbScreenRect; FB_MAX_SCREENS],
}

/// One emulated DS behind an opaque `FbCore*`.
pub struct FbCore {
    nds: Nds,
    /// The cartridge image, for reset.
    rom: Vec<u8>,
    poisoned: Cell<bool>,
    /// RGBA8888, 256 x 384, allocated once.
    rgba: Vec<u8>,
    audio: VecDeque<[i16; 2]>,
    resampler: Resampler,
    /// The core's output since the last frame, at 32768 Hz.
    raw: Vec<[i16; 2]>,
    /// The save chip was written since the last `sram_read` / `sram_write`.
    sram_dirty: Cell<bool>,
    // Host inputs, re-applied after reset and state load.
    buttons: u16,
    touch: Option<(u8, u8)>,
    lid: bool,
}

/// 32768 Hz to 48000 Hz by linear interpolation, paced by emulated time: after ARM7 cycle c
/// exactly floor(c * 48000 / ARM7_HZ) frames exist, as the CORE-ABI asks. Output m lies at
/// source position m * 512/750, read one source sample late (30 us) so that both samples it
/// needs have always been made.
#[derive(Default)]
struct Resampler {
    src: VecDeque<[i16; 2]>,
    /// The source index of `src[0]`.
    base: u64,
    /// Output frames made since power-on.
    made: u64,
}

impl Resampler {
    /// `new` are the core's latest samples; `total` its sample count since power-on.
    fn feed(&mut self, new: &[[i16; 2]], total: u64) {
        if self.src.is_empty() {
            self.base = total - new.len() as u64;
        }
        self.src.extend(new.iter().copied());
    }

    /// Source sample `i`, held at either end of what is kept.
    fn get(&self, i: u64) -> [i16; 2] {
        let k = i.saturating_sub(self.base).min(self.src.len().saturating_sub(1) as u64) as usize;
        self.src.get(k).copied().unwrap_or([0, 0])
    }

    fn produce(&mut self, cycles: u64, out: &mut VecDeque<[i16; 2]>) {
        let target = (cycles as u128 * SAMPLE_RATE as u128 / ARM7_HZ as u128) as u64;
        while self.made < target {
            let q = (self.made * 512).saturating_sub(750);
            let (i, f) = (q / 750, (q % 750) as i32);
            let (a, b) = (self.get(i), self.get(i + 1));
            let mix = |a: i16, b: i16| (a as i32 + (b as i32 - a as i32) * f / 750) as i16;
            out.push_back([mix(a[0], b[0]), mix(a[1], b[1])]);
            self.made += 1;
        }
        // keep from the sample the next output reads
        let keep = (self.made * 512).saturating_sub(750) / 750;
        while self.base < keep && self.src.len() > 1 {
            self.src.pop_front();
            self.base += 1;
        }
    }
}

impl FbCore {
    fn new(rom: Vec<u8>) -> Option<FbCore> {
        let nds = Nds::new(rom.clone()).ok()?;
        let mut core = FbCore {
            nds,
            rom,
            poisoned: Cell::new(false),
            rgba: vec![0; FRAME_BYTES],
            audio: VecDeque::with_capacity(AUDIO_CAP),
            resampler: Resampler::default(),
            raw: Vec::with_capacity(1024),
            sram_dirty: Cell::new(false),
            buttons: 0,
            touch: None,
            lid: false,
        };
        core.convert_frame();
        Some(core)
    }

    /// Hands the app's current buttons, pen and lid to the machine.
    fn apply_host_inputs(&mut self) {
        self.nds.set_buttons(self.buttons);
        self.nds.set_touch(self.touch);
        self.nds.set_lid(self.lid);
    }

    /// Power cycle: a fresh machine from the image, keeping the save chip (its contents and its
    /// settled size) and the host inputs.
    fn reset(&mut self) {
        let Ok(mut nds) = Nds::new(self.rom.clone()) else { return };
        nds.sys.cartbus.backup = std::mem::take(&mut self.nds.sys.cartbus.backup);
        nds.sys.cartbus.backup.deselect();
        self.nds = nds;
        self.apply_host_inputs();
        self.convert_frame();
    }

    fn load_state(&mut self, data: &[u8]) -> FbStatus {
        let live = self.nds.sys.cartbus.backup.size();
        let Some(saved) = pear_core::state::backup_size_of(data) else { return FbStatus::ErrState };
        if live != 0 && saved != 0 && saved != live {
            return FbStatus::ErrState;
        }
        let keep = (live != 0 && saved == 0).then(|| self.nds.sys.cartbus.backup.clone());
        if self.nds.load_state(data).is_err() {
            return FbStatus::ErrState;
        }
        if let Some(mut b) = keep {
            b.deselect();
            self.nds.sys.cartbus.backup = b;
        }
        self.nds.sys.cartbus.backup.dirty = false;
        // Audio queued before the load belongs to the old timeline.
        self.audio.clear();
        let cycles = self.nds.sys.cycles7;
        self.resampler = Resampler {
            made: (cycles as u128 * SAMPLE_RATE as u128 / ARM7_HZ as u128) as u64,
            ..Resampler::default()
        };
        self.apply_host_inputs();
        self.convert_frame();
        FbStatus::Ok
    }

    fn convert_frame(&mut self) {
        if self.lid {
            // The screens are off with the lid shut.
            for px in self.rgba.as_chunks_mut::<4>().0 {
                *px = [0, 0, 0, 255];
            }
            return;
        }
        let src = self.nds.top.iter().chain(self.nds.bottom.iter());
        for (dst, &p) in self.rgba.as_chunks_mut::<4>().0.iter_mut().zip(src) {
            *dst = [(p >> 16) as u8, (p >> 8) as u8, p as u8, 255];
        }
    }

    fn run_frame(&mut self) {
        self.nds.run_frame();
        self.nds.drain_audio(&mut self.raw);
        self.resampler.feed(&self.raw, self.nds.audio_samples_made());
        self.raw.clear();
        self.resampler.produce(self.nds.sys.cycles7, &mut self.audio);
        let excess = self.audio.len().saturating_sub(AUDIO_CAP);
        self.audio.drain(..excess);
        let backup = &mut self.nds.sys.cartbus.backup;
        if backup.dirty {
            backup.dirty = false;
            self.sram_dirty.set(true);
        }
        self.convert_frame();
    }

    fn info(&self) -> FbInfo {
        FbInfo { width: WIDTH, height: HEIGHT, fps_num: FPS_NUM, fps_den: FPS_DEN, sample_rate: SAMPLE_RATE, ports: 1 }
    }

    fn display(&self) -> FbDisplay {
        FbDisplay {
            base_width: WIDTH,
            base_height: HEIGHT,
            max_width: WIDTH,
            max_height: HEIGHT,
            tv_par_num: 1,
            tv_par_den: 1,
            flags: 0,
        }
    }
}

/// The machine behind a core, for this crate's tests (not part of the C ABI).
#[doc(hidden)]
pub fn machine(core: &FbCore) -> &Nds {
    &core.nds
}

/// The two screens of the stacked frame: top, then the bottom (touch) screen.
pub fn screens() -> FbScreens {
    let (w, h) = (SCREEN_W as u32, SCREEN_H as u32);
    let mut s = FbScreens { count: 2, ..FbScreens::default() };
    s.screen[0] = FbScreenRect { x: 0, y: 0, w, h, touch: 0 };
    s.screen[1] = FbScreenRect { x: 0, y: h, w, h, touch: 1 };
    s
}

/// A pen position in bottom-screen pixels; off the screen (or `down` false) lifts the pen.
pub fn pen(down: bool, x: i32, y: i32) -> Option<(u8, u8)> {
    (down && (0..SCREEN_W as i32).contains(&x) && (0..SCREEN_H as i32).contains(&y)).then_some((x as u8, y as u8))
}

/// Run `f` on a live core: `dead` for NULL or a poisoned core, and on a panic (which poisons it).
unsafe fn with_ref<T>(core: *const FbCore, dead: T, f: impl FnOnce(&FbCore) -> T) -> T {
    let Some(c) = (unsafe { core.as_ref() }) else { return dead };
    if c.poisoned.get() {
        return dead;
    }
    match catch_unwind(AssertUnwindSafe(|| f(c))) {
        Ok(v) => v,
        Err(_) => {
            c.poisoned.set(true);
            dead
        }
    }
}

unsafe fn with_mut<T>(core: *mut FbCore, dead: T, f: impl FnOnce(&mut FbCore) -> T) -> T {
    let Some(c) = (unsafe { core.as_mut() }) else { return dead };
    if c.poisoned.get() {
        return dead;
    }
    match catch_unwind(AssertUnwindSafe(|| f(&mut *c))) {
        Ok(v) => v,
        Err(_) => {
            c.poisoned.set(true);
            dead
        }
    }
}

/// The status for a call on `core` that cannot run: NULL is a bad argument, poisoned a panic.
unsafe fn dead_status(core: *const FbCore) -> FbStatus {
    if core.is_null() { FbStatus::ErrArg } else { FbStatus::ErrPanic }
}

/// The status for a bad argument: `FB_ERR_ARG`, or `FB_ERR_PANIC` if the core is poisoned.
unsafe fn bad_arg(core: *const FbCore) -> FbStatus {
    match unsafe { core.as_ref() } {
        Some(c) if c.poisoned.get() => FbStatus::ErrPanic,
        _ => FbStatus::ErrArg,
    }
}

unsafe fn bytes<'a>(ptr: *const u8, len: usize) -> Option<&'a [u8]> {
    if ptr.is_null() || len == 0 { None } else { Some(unsafe { std::slice::from_raw_parts(ptr, len) }) }
}

#[unsafe(no_mangle)]
pub extern "C" fn fb_pear_abi_version() -> u32 {
    ABI_VERSION
}

/// v1.1 / v1.2: 2.
#[unsafe(no_mangle)]
pub extern "C" fn fb_pear_abi_minor() -> u32 {
    ABI_MINOR
}

/// Create a core from a .nds image. `bios` is ignored: Pear runs an HLE BIOS and synthesized
/// firmware. An image the core refuses (e.g. a KEY1-encrypted secure area) is `FB_ERR_ROM`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_pear_create(
    rom: *const u8,
    rom_len: usize,
    _bios: *const u8,
    _bios_len: usize,
    out: *mut FbStatus,
) -> *mut FbCore {
    let (core, status) = match unsafe { bytes(rom, rom_len) } {
        None => (std::ptr::null_mut(), FbStatus::ErrArg),
        Some(rom) => match catch_unwind(|| FbCore::new(rom.to_vec())) {
            Ok(Some(core)) => (Box::into_raw(Box::new(core)), FbStatus::Ok),
            Ok(None) => (std::ptr::null_mut(), FbStatus::ErrRom),
            // A malformed image the loader did not reject cleanly is still a bad ROM.
            Err(_) => (std::ptr::null_mut(), FbStatus::ErrRom),
        },
    };
    if let Some(out) = unsafe { out.as_mut() } {
        *out = status;
    }
    core
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_pear_destroy(core: *mut FbCore) {
    if !core.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(core) })));
    }
}

/// 256 x 384 (the stacked screens), 16756991/280095 fps (about 59.83), 48 kHz, one port.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_pear_info(core: *const FbCore) -> FbInfo {
    unsafe { with_ref(core, FbInfo::default(), FbCore::info) }
}

/// v1.1. Constant: base = max = 256 x 384, pixel aspect 1/1, fixed size.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_pear_display(core: *const FbCore) -> FbDisplay {
    unsafe { with_ref(core, FbDisplay::default(), FbCore::display) }
}

/// v1.1. Always 256 x 384; a NULL or poisoned core writes 0 x 0. NULL pointers are skipped.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_pear_frame_size(core: *const FbCore, width: *mut u32, height: *mut u32) {
    let (w, h) = unsafe { with_ref(core, (0, 0), |_| (WIDTH, HEIGHT)) };
    if let Some(p) = unsafe { width.as_mut() } {
        *p = w;
    }
    if let Some(p) = unsafe { height.as_mut() } {
        *p = h;
    }
}

/// v1.2. Constant: count 2, the top screen {0, 0, 256, 192, touch 0} and the bottom screen
/// {0, 192, 256, 192, touch 1}. The index order is stable, but apps select the touch screen by
/// the `touch` flag, not by index. A NULL or poisoned core gives count 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_pear_screens(core: *const FbCore) -> FbScreens {
    unsafe { with_ref(core, FbScreens::default(), |_| screens()) }
}

/// Power cycle. The save chip keeps its contents and size; buttons, pen and lid stay as the app
/// last set them.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_pear_reset(core: *mut FbCore) -> FbStatus {
    let dead = unsafe { dead_status(core) };
    unsafe {
        with_mut(core, dead, |c| {
            c.reset();
            FbStatus::Ok
        })
    }
}

/// Runs one frame. With the lid shut the frame is black and the audio silent, at the same pace.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_pear_run_frame(core: *mut FbCore) -> FbStatus {
    let dead = unsafe { dead_status(core) };
    unsafe {
        with_mut(core, dead, |c| {
            c.run_frame();
            FbStatus::Ok
        })
    }
}

/// The stacked frame, RGBA8888, 256 x 384, row stride 1024. The pointer is the same for the
/// core's lifetime.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_pear_framebuffer(core: *const FbCore) -> *const u8 {
    unsafe { with_ref(core, std::ptr::null(), |c| c.rgba.as_ptr()) }
}

/// Stereo frames at 48 kHz, interleaved L, R.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_pear_audio_read(core: *mut FbCore, out: *mut i16, max_frames: usize) -> usize {
    if out.is_null() || max_frames == 0 {
        return 0;
    }
    unsafe {
        with_mut(core, 0, |c| {
            let n = max_frames.min(c.audio.len());
            let dst = std::slice::from_raw_parts_mut(out.cast::<[i16; 2]>(), n);
            for (d, s) in dst.iter_mut().zip(c.audio.drain(..n)) {
                *d = s;
            }
            n
        })
    }
}

/// Port 0 only; all twelve bits (A B Select Start Right Left Up Down R L X Y). A host input:
/// kept across reset and state load.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_pear_set_input(core: *mut FbCore, port: u32, mask: u32) {
    if port != 0 {
        return;
    }
    unsafe {
        with_mut(core, (), |c| {
            c.buttons = (mask & 0xFFF) as u16;
            c.nds.set_buttons(c.buttons);
        })
    }
}

/// v1.2. The stylus, in bottom-screen pixels (0..255, 0..191). `down` false lifts it; a down
/// position off the screen lifts it too. Holds until the next call. A host input: kept across
/// reset and state load.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_pear_set_touch(core: *mut FbCore, down: bool, x: i32, y: i32) {
    unsafe {
        with_mut(core, (), |c| {
            c.touch = pen(down, x, y);
            c.nds.set_touch(c.touch);
        })
    }
}

/// v1.2. The hinge: `closed` true shuts the lid (EXTKEYIN bit 7); opening raises the ARM7's
/// "screens unfolding" IRQ. While shut, frames are black and audio silent. A host input: kept
/// across reset and state load. A player action, never automatic.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_pear_set_lid(core: *mut FbCore, closed: bool) {
    unsafe {
        with_mut(core, (), |c| {
            c.lid = closed;
            c.nds.set_lid(closed);
            c.convert_frame();
        })
    }
}

/// The save chip's size: 0 until the game's first read has settled it (or `sram_write` did),
/// then fixed for the core's lifetime, across reset and state load.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_pear_sram_size(core: *const FbCore) -> usize {
    unsafe { with_ref(core, 0, |c| c.nds.sys.cartbus.backup.size()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_pear_sram_read(core: *const FbCore, out: *mut u8, cap: usize) -> usize {
    if out.is_null() || cap == 0 {
        return 0;
    }
    unsafe {
        with_ref(core, 0, |c| {
            let b = &c.nds.sys.cartbus.backup;
            let n = cap.min(b.size());
            std::slice::from_raw_parts_mut(out, n).copy_from_slice(&b.data[..n]);
            c.sram_dirty.set(false);
            n
        })
    }
}

/// Restores a save: call after create, before the first frame. A standard size (512 B, 8, 32,
/// 64, 128, 256, 512 KiB, 1, 8 MiB) fixes the chip at that size; any other length is
/// `FB_ERR_ARG` and the chip stays unsized (boot without the save). Once the chip is sized,
/// only a save of exactly that size is accepted (`FB_ERR_SAVE` otherwise).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_pear_sram_write(core: *mut FbCore, data: *const u8, len: usize) -> FbStatus {
    let dead = unsafe { dead_status(core) };
    let Some(data) = (unsafe { bytes(data, len) }) else {
        return unsafe { bad_arg(core) };
    };
    unsafe {
        with_mut(core, dead, |c| {
            let b = &mut c.nds.sys.cartbus.backup;
            let status = if b.sized() {
                if b.size() == data.len() {
                    b.data.copy_from_slice(data);
                    FbStatus::Ok
                } else {
                    FbStatus::ErrSave
                }
            } else if b.fix(data) {
                FbStatus::Ok
            } else {
                FbStatus::ErrArg
            };
            if status == FbStatus::Ok {
                c.sram_dirty.set(false);
            }
            status
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_pear_sram_dirty(core: *const FbCore) -> bool {
    unsafe { with_ref(core, false, |c| c.sram_dirty.get()) }
}

/// Pear's own versioned state (magic `PEAR`), carrying the save chip's size and contents, so
/// Continue from an auto state is safe. Free it with `fb_pear_buffer_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_pear_state_save(core: *mut FbCore, out: *mut *mut u8, out_len: *mut usize) -> FbStatus {
    let dead = unsafe { dead_status(core) };
    if out.is_null() || out_len.is_null() {
        return unsafe { bad_arg(core) };
    }
    unsafe {
        with_mut(core, dead, |c| {
            let buf = c.nds.save_state().into_boxed_slice();
            *out_len = buf.len();
            *out = Box::into_raw(buf).cast::<u8>();
            FbStatus::Ok
        })
    }
}

/// See `fb_pear_state_save`. A state from another game or version, or garbage, is
/// `FB_ERR_STATE` and changes nothing. After a load the core re-applies the host inputs
/// (buttons, pen, lid). The save size never changes once settled (rule a): a state saved before
/// the chip was sized keeps the live chip, and one whose chip has another size is refused.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_pear_state_load(core: *mut FbCore, data: *const u8, len: usize) -> FbStatus {
    let dead = unsafe { dead_status(core) };
    let Some(data) = (unsafe { bytes(data, len) }) else {
        return unsafe { bad_arg(core) };
    };
    unsafe { with_mut(core, dead, |c| c.load_state(data)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_pear_buffer_free(ptr: *mut u8, len: usize) {
    if !ptr.is_null() {
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 1 kHz tone at 32768 Hz stays 1 kHz at 48 kHz: 48 samples a period, and the count
    /// follows emulated time.
    #[test]
    fn the_resampler_keeps_pitch_and_pace() {
        let mut r = Resampler::default();
        let mut out = VecDeque::new();
        let src: Vec<[i16; 2]> = (0..32768u32)
            .map(|n| {
                let v = (10000.0 * (n as f64 * 2.0 * std::f64::consts::PI * 1000.0 / 32768.0).sin()) as i16;
                [v, -v]
            })
            .collect();
        for (k, chunk) in src.chunks(547).enumerate() {
            r.feed(chunk, (k * 547 + chunk.len()) as u64);
            let made = (k * 547 + chunk.len()) as u64;
            r.produce(made * ARM7_HZ / 32768, &mut out);
        }
        assert!((out.len() as i64 - 48000).abs() <= 1, "{}", out.len());
        // upward zero crossings, one per period
        let v: Vec<i16> = out.iter().map(|s| s[0]).collect();
        let ups: Vec<usize> = (1..v.len()).filter(|&i| v[i - 1] < 0 && v[i] >= 0).collect();
        let period = (ups[ups.len() - 1] - ups[1]) as f64 / (ups.len() - 2) as f64;
        assert!((period - 48.0).abs() < 0.01, "{period}");
        assert!(out.iter().all(|s| s[0] == -s[1]));
    }

    #[test]
    fn layouts_match_core_abi() {
        use std::mem::{align_of, offset_of, size_of};
        assert_eq!((size_of::<FbInfo>(), align_of::<FbInfo>()), (24, 4));
        assert_eq!((size_of::<FbDisplay>(), align_of::<FbDisplay>()), (28, 4));
        assert_eq!((size_of::<FbScreenRect>(), align_of::<FbScreenRect>()), (20, 4));
        // count + 4 rects = 21 u32 (the Android twin flattens it to [u32; 21])
        assert_eq!((size_of::<FbScreens>(), align_of::<FbScreens>()), (84, 4));
        assert_eq!(
            [
                offset_of!(FbScreenRect, x),
                offset_of!(FbScreenRect, y),
                offset_of!(FbScreenRect, w),
                offset_of!(FbScreenRect, h),
                offset_of!(FbScreenRect, touch),
            ],
            [0, 4, 8, 12, 16]
        );
        assert_eq!((offset_of!(FbScreens, count), offset_of!(FbScreens, screen)), (0, 4));
        assert_eq!(size_of::<FbStatus>(), 4);
        assert_eq!(FbDisplayFlags::DisplayVariableSize as u32, 1);
    }

    #[test]
    fn fps_is_the_reduced_clock_over_cycles() {
        assert_eq!(FPS_NUM as u64 * CYCLES_PER_FRAME, FPS_DEN as u64 * ARM7_HZ);
    }

    #[test]
    fn pen_positions() {
        assert_eq!(pen(true, 0, 0), Some((0, 0)));
        assert_eq!(pen(true, 255, 191), Some((255, 191)));
        assert_eq!(pen(true, 256, 10), None);
        assert_eq!(pen(true, -1, -1), None);
        assert_eq!(pen(false, 10, 10), None);
    }

    #[test]
    fn screens_are_stacked_with_the_touch_flag_on_the_bottom() {
        let s = screens();
        assert_eq!(s.count, 2);
        assert_eq!(s.screen[0], FbScreenRect { x: 0, y: 0, w: 256, h: 192, touch: 0 });
        assert_eq!(s.screen[1], FbScreenRect { x: 0, y: 192, w: 256, h: 192, touch: 1 });
        assert_eq!(s.screen[2], FbScreenRect::default());
    }
}
