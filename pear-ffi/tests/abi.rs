//! CORE-ABI conformance for pear-ffi (v1.0 and v1.1 test lists, plus v1.2), through the C entry
//! points the apps call. The ROM tests use Pear's own MIT test ROMs from `PEAR_TESTS_DIR/built`
//! (freely redistributable, so the iOS and Android CIs vendor them) and skip when it is unset.

use pear_ffi::*;
use std::ptr::{null, null_mut};

/// The apps' golden hash: FNV-1a 64 over the RGBA framebuffer bytes (simple in Swift and Kotlin).
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3))
}

struct Core(*mut FbCore);

impl Drop for Core {
    fn drop(&mut self) {
        unsafe { fb_pear_destroy(self.0) };
    }
}

impl Core {
    fn open(rel: &str) -> Option<Core> {
        let dir = pear_test::tests_dir()?;
        let rom = std::fs::read(dir.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
        let mut st = FbStatus::ErrPanic;
        let c = unsafe { fb_pear_create(rom.as_ptr(), rom.len(), null(), 0, &mut st) };
        assert_eq!(st, FbStatus::Ok);
        assert!(!c.is_null());
        Some(Core(c))
    }

    fn frames(&self, n: u32) {
        for _ in 0..n {
            assert_eq!(unsafe { fb_pear_run_frame(self.0) }, FbStatus::Ok);
        }
    }

    fn fb(&self) -> &[u8] {
        let p = unsafe { fb_pear_framebuffer(self.0) };
        unsafe { std::slice::from_raw_parts(p, FRAME_BYTES) }
    }

    fn nds(&self) -> &pear_core::Nds {
        machine(unsafe { &*self.0 })
    }
}

fn skip() {
    eprintln!("PEAR_TESTS_DIR unset: skipping");
}

/// Find `magic` (4-byte aligned) in main RAM and return the u32 words that follow it.
fn result_block(nds: &pear_core::Nds, magic: &[u8; 8], words: usize) -> Option<Vec<u32>> {
    let ram = &nds.sys.mem.main;
    (0..ram.len() - 8 - 4 * words).step_by(4).find(|&o| &ram[o..o + 8] == magic).map(|o| {
        (0..words).map(|i| u32::from_le_bytes(ram[o + 8 + 4 * i..o + 12 + 4 * i].try_into().unwrap())).collect()
    })
}

#[test]
fn versions_and_constants() {
    assert_eq!(FRAME_BYTES, 256 * 384 * 4);
    assert_eq!((fb_pear_abi_version(), fb_pear_abi_minor()), (1, 2));
}

#[test]
fn null_safety() {
    let n = null_mut::<FbCore>();
    unsafe {
        assert_eq!(fb_pear_info(n), FbInfo::default());
        assert_eq!(fb_pear_display(n), FbDisplay::default());
        assert_eq!(fb_pear_screens(n), FbScreens::default());
        let (mut w, mut h) = (7, 7);
        fb_pear_frame_size(n, &mut w, &mut h);
        assert_eq!((w, h), (0, 0));
        assert_eq!(fb_pear_reset(n), FbStatus::ErrArg);
        assert_eq!(fb_pear_run_frame(n), FbStatus::ErrArg);
        assert!(fb_pear_framebuffer(n).is_null());
        let mut buf = [0i16; 8];
        assert_eq!(fb_pear_audio_read(n, buf.as_mut_ptr(), 4), 0);
        fb_pear_set_input(n, 0, 1);
        fb_pear_set_touch(n, true, 1, 1);
        fb_pear_set_lid(n, true);
        assert_eq!(fb_pear_sram_size(n), 0);
        let mut b = [0u8; 4];
        assert_eq!(fb_pear_sram_read(n, b.as_mut_ptr(), 4), 0);
        assert_eq!(fb_pear_sram_write(n, b.as_ptr(), 4), FbStatus::ErrArg);
        assert!(!fb_pear_sram_dirty(n));
        let (mut p, mut l) = (null_mut(), 0usize);
        assert_eq!(fb_pear_state_save(n, &mut p, &mut l), FbStatus::ErrArg);
        assert_eq!(fb_pear_state_load(n, b.as_ptr(), 4), FbStatus::ErrArg);
        fb_pear_buffer_free(null_mut(), 0);
        fb_pear_destroy(n);
        let mut st = FbStatus::Ok;
        assert!(fb_pear_create(null(), 0, null(), 0, &mut st).is_null());
        assert_eq!(st, FbStatus::ErrArg);
    }
}

/// A 32K image with a well-formed header: ARM9 at 200h and ARM7 at 300h, 4 bytes each (`b` at
/// the entry), and the header CRC at 15Eh, correct or not.
fn tiny_rom(good_crc: bool) -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    let put = |rom: &mut Vec<u8>, o: usize, v: u32| rom[o..o + 4].copy_from_slice(&v.to_le_bytes());
    put(&mut rom, 0x20, 0x200);
    put(&mut rom, 0x24, 0x0200_0000);
    put(&mut rom, 0x28, 0x0200_0000);
    put(&mut rom, 0x2C, 4);
    put(&mut rom, 0x30, 0x300);
    put(&mut rom, 0x34, 0x0238_0000);
    put(&mut rom, 0x38, 0x0238_0000);
    put(&mut rom, 0x3C, 4);
    put(&mut rom, 0x200, 0xEAFF_FFFE);
    put(&mut rom, 0x300, 0xEAFF_FFFE);
    let crc = pear_core::crc16::crc16(0xFFFF, &rom[..0x15E]) ^ if good_crc { 0 } else { 1 };
    rom[0x15E..0x160].copy_from_slice(&crc.to_le_bytes());
    rom
}

#[test]
fn garbage_rom_is_err_rom() {
    let junk: [Vec<u8>; 5] = [
        vec![0u8; 16],
        vec![0u8; 4096], // an empty header: binaries of size 0 at offset 0
        vec![0xA5u8; 0x8000],
        (0..0x20000u32).map(|i| (i * 7) as u8).collect(),
        tiny_rom(false),
    ];
    for j in junk {
        let mut st = FbStatus::Ok;
        let c = unsafe { fb_pear_create(j.as_ptr(), j.len(), null(), 0, &mut st) };
        assert!(c.is_null());
        assert_eq!(st, FbStatus::ErrRom);
    }
    // the same image with its header CRC right loads: the CRC alone refused it above
    let rom = tiny_rom(true);
    let mut st = FbStatus::ErrArg;
    let c = Core(unsafe { fb_pear_create(rom.as_ptr(), rom.len(), null(), 0, &mut st) });
    assert_eq!(st, FbStatus::Ok);
    assert!(!c.0.is_null());
}

#[test]
fn info_display_screens() {
    let Some(c) = Core::open("built/hello.nds") else { return skip() };
    let info = unsafe { fb_pear_info(c.0) };
    assert_eq!(info, FbInfo { width: 256, height: 384, fps_num: 16_756_991, fps_den: 280_095, sample_rate: 48_000, ports: 1 });
    let d = unsafe { fb_pear_display(c.0) };
    assert_eq!(
        d,
        FbDisplay { base_width: 256, base_height: 384, max_width: 256, max_height: 384, tv_par_num: 1, tv_par_den: 1, flags: 0 }
    );
    let (mut w, mut h) = (0, 0);
    unsafe { fb_pear_frame_size(c.0, &mut w, &mut h) };
    assert_eq!((w, h), (256, 384));
    let s = unsafe { fb_pear_screens(c.0) };
    assert_eq!(s.count, 2);
    let touch: Vec<_> = s.screen.iter().filter(|r| r.touch == 1).collect();
    assert_eq!(touch, vec![&FbScreenRect { x: 0, y: 192, w: 256, h: 192, touch: 1 }]);
}

/// The golden the app CIs reuse: `hello.nds` (MIT) after 60 frames. Its two halves are the
/// screens of pear-test's reviewed golden (tests/golden.toml "hello"), so this frame was
/// reviewed; the FNV-1a hash is what Swift and Kotlin compare.
#[test]
fn golden_hello_frame() {
    let Some(c) = Core::open("built/hello.nds") else { return skip() };
    c.frames(60);
    let fb = c.fb();
    let px = fb.as_chunks::<4>().0;
    assert!(px.iter().all(|p| p[3] == 255), "A = 255");
    assert!(px.iter().any(|p| *p != px[0]), "not one colour");
    use pear_test::Screen;
    let nds = c.nds();
    assert_eq!(format!("{:016x}", pear_test::screen_hash(nds, Screen::Top)), "8308536a87097731");
    assert_eq!(format!("{:016x}", pear_test::screen_hash(nds, Screen::Bottom)), "e9bc45e233bab413");
    for (i, p) in px.iter().enumerate() {
        let c = if i < 256 * 192 { nds.top[i] } else { nds.bottom[i - 256 * 192] };
        assert_eq!(*p, [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255]);
    }
    assert_eq!(format!("{:016x}", fnv1a(fb)), "c3f6e2006a48abcd");
}

#[test]
fn audio_is_48k_per_emulated_second_and_hello_is_silent() {
    let Some(c) = Core::open("built/hello.nds") else { return skip() };
    let mut total = 0usize;
    let mut buf = vec![0i16; 2 * 4096];
    for _ in 0..60 {
        c.frames(1);
        let n = unsafe { fb_pear_audio_read(c.0, buf.as_mut_ptr(), 4096) };
        assert!(buf[..2 * n].iter().all(|&s| s == 0));
        total += n;
    }
    let want = 48_000.0 * 60.0 * 280_095.0 / 16_756_991.0;
    assert!((total as f64 - want).abs() <= 1.0, "{total} vs {want:.1}");
}

/// Touch through the ABI: sysio counts the frames libnds saw the pen down and keeps the last
/// position (libnds reads pixel + 1, see COMPAT "Touch screen calibration").
#[test]
fn touch_reaches_the_game_and_lifts() {
    let Some(c) = Core::open("built/sysio.nds") else { return skip() };
    c.frames(100);
    unsafe { fb_pear_set_touch(c.0, true, 100, 50) };
    c.frames(10);
    unsafe { fb_pear_set_touch(c.0, false, 0, 0) };
    c.frames(40);
    let r = result_block(c.nds(), b"PEARSIO1", 24).expect("PEARSIO1");
    assert_eq!(r[21], 10, "pen-down frames");
    assert_eq!((r[22], r[23]), (101, 51));
    // Off the screen while down lifts the pen.
    unsafe { fb_pear_set_touch(c.0, true, 300, 50) };
    c.frames(5);
    assert_eq!(result_block(c.nds(), b"PEARSIO1", 24).unwrap()[21], 10);
}

#[test]
fn lid_blacks_the_frame_and_sets_the_hinge() {
    let Some(c) = Core::open("built/hello.nds") else { return skip() };
    c.frames(30);
    unsafe { fb_pear_set_lid(c.0, true) };
    c.frames(2);
    assert!(c.fb().as_chunks::<4>().0.iter().all(|p| *p == [0, 0, 0, 255]), "black with the lid shut");
    assert!(c.nds().lid_closed());
    let mut buf = vec![0i16; 2 * 4096];
    assert!(unsafe { fb_pear_audio_read(c.0, buf.as_mut_ptr(), 4096) } > 0, "audio keeps its pace");
    unsafe { fb_pear_set_lid(c.0, false) };
    c.frames(2);
    assert!(!c.nds().lid_closed());
    assert!(c.fb().as_chunks::<4>().0.iter().any(|p| *p != [0, 0, 0, 255]));
}

/// Host inputs survive a reset; so do the save chip's contents and size.
#[test]
fn reset_keeps_host_inputs_and_the_save() {
    let Some(c) = Core::open("built/hello.nds") else { return skip() };
    let save: Vec<u8> = (0..0x2000).map(|i| i as u8).collect();
    assert_eq!(unsafe { fb_pear_sram_write(c.0, save.as_ptr(), save.len()) }, FbStatus::Ok);
    unsafe {
        fb_pear_set_input(c.0, 0, 1 << 10); // X
        fb_pear_set_touch(c.0, true, 12, 34);
        fb_pear_set_lid(c.0, true);
    }
    c.frames(5);
    assert_eq!(unsafe { fb_pear_reset(c.0) }, FbStatus::Ok);
    let nds = c.nds();
    assert_eq!(nds.sys.spi.touch, Some((12, 34)));
    assert!(nds.lid_closed());
    assert_eq!(nds.sys.extkeyin & 1, 0, "X held");
    assert_eq!(unsafe { fb_pear_sram_size(c.0) }, 0x2000);
    let mut back = vec![0u8; 0x2000];
    assert_eq!(unsafe { fb_pear_sram_read(c.0, back.as_mut_ptr(), back.len()) }, 0x2000);
    assert_eq!(back, save);
}

#[test]
fn sram_sizes() {
    let Some(c) = Core::open("built/hello.nds") else { return skip() };
    assert_eq!(unsafe { fb_pear_sram_size(c.0) }, 0, "unsized until the game reads the chip");
    let odd = vec![0u8; 1000];
    assert_eq!(unsafe { fb_pear_sram_write(c.0, odd.as_ptr(), odd.len()) }, FbStatus::ErrArg);
    assert_eq!(unsafe { fb_pear_sram_size(c.0) }, 0, "a refused save leaves it unsized");
    let save = vec![0x42u8; 0x200];
    assert_eq!(unsafe { fb_pear_sram_write(c.0, save.as_ptr(), save.len()) }, FbStatus::Ok);
    assert_eq!(unsafe { fb_pear_sram_size(c.0) }, 0x200);
    let other = vec![0u8; 0x2000];
    assert_eq!(unsafe { fb_pear_sram_write(c.0, other.as_ptr(), other.len()) }, FbStatus::ErrSave);
    assert!(!unsafe { fb_pear_sram_dirty(c.0) });
}

/// The cart test ROM's AUXSPI reads settle a size; it then stays put.
#[test]
fn a_game_settles_the_size_once() {
    let Some(c) = Core::open("built/cart.nds") else { return skip() };
    c.frames(30);
    let size = unsafe { fb_pear_sram_size(c.0) };
    c.frames(30);
    assert_eq!(unsafe { fb_pear_sram_size(c.0) }, size);
}

fn save(c: &Core) -> Vec<u8> {
    let (mut p, mut l) = (null_mut(), 0usize);
    assert_eq!(unsafe { fb_pear_state_save(c.0, &mut p, &mut l) }, FbStatus::Ok);
    let v = unsafe { std::slice::from_raw_parts(p, l) }.to_vec();
    unsafe { fb_pear_buffer_free(p, l) };
    v
}

fn load(c: &Core, s: &[u8]) -> FbStatus {
    unsafe { fb_pear_state_load(c.0, s.as_ptr(), s.len()) }
}

/// CORE-ABI v1.0 test 4: save at frame 60, run 60 and hash, load, run 60, same hash.
#[test]
fn state_round_trip() {
    let Some(c) = Core::open("built/fx2d.nds") else { return skip() };
    c.frames(60);
    let s = save(&c);
    c.frames(60);
    let want = fnv1a(c.fb());
    assert_eq!(load(&c, &s), FbStatus::Ok);
    c.frames(60);
    assert_eq!(fnv1a(c.fb()), want);
}

#[test]
fn foreign_and_garbage_states_are_err_state() {
    let (Some(a), Some(b)) = (Core::open("built/hello.nds"), Core::open("built/swi.nds")) else { return skip() };
    a.frames(5);
    b.frames(5);
    let sb = save(&b);
    assert_eq!(load(&a, &sb), FbStatus::ErrState, "another game");
    assert_eq!(load(&a, &[7u8; 100]), FbStatus::ErrState, "random bytes");
    let mut sa = save(&a);
    sa.truncate(sa.len() - 1000);
    assert_eq!(load(&a, &sa), FbStatus::ErrState, "truncated");
}

/// Rule (d): a loaded state takes the app's current pen and lid, not the ones it was saved with.
#[test]
fn a_loaded_state_takes_the_live_host_inputs() {
    let Some(c) = Core::open("built/hello.nds") else { return skip() };
    unsafe {
        fb_pear_set_touch(c.0, true, 40, 50);
        fb_pear_set_lid(c.0, true);
    }
    c.frames(3);
    let s = save(&c);
    unsafe {
        fb_pear_set_touch(c.0, false, 0, 0);
        fb_pear_set_lid(c.0, false);
    }
    assert_eq!(load(&c, &s), FbStatus::Ok);
    assert_eq!(c.nds().sys.spi.touch, None, "the pen stays up");
    assert!(!c.nds().lid_closed(), "the lid stays open");
}

/// Rules (a) and (c): the state carries the chip; a state from before the chip was sized keeps
/// the live chip, so the size never changes once settled.
#[test]
fn states_and_the_save_size() {
    let Some(c) = Core::open("built/hello.nds") else { return skip() };
    let early = save(&c); // chip unsized
    let save8k: Vec<u8> = (0..0x2000).map(|i| (i * 3) as u8).collect();
    let c2 = Core::open("built/hello.nds").unwrap();
    assert_eq!(unsafe { fb_pear_sram_write(c2.0, save8k.as_ptr(), save8k.len()) }, FbStatus::Ok);
    c2.frames(2);
    let sized = save(&c2);
    assert_eq!(load(&c2, &early), FbStatus::Ok);
    assert_eq!(unsafe { fb_pear_sram_size(c2.0) }, 0x2000, "size kept");
    let mut back = vec![0u8; 0x2000];
    unsafe { fb_pear_sram_read(c2.0, back.as_mut_ptr(), back.len()) };
    assert_eq!(back, save8k, "and the live contents");
    // the state carries the chip: an unsized machine takes the state's 8K chip
    assert_eq!(load(&c, &sized), FbStatus::Ok);
    assert_eq!(unsafe { fb_pear_sram_size(c.0) }, 0x2000);
    // another size is refused
    let c3 = Core::open("built/hello.nds").unwrap();
    let small = vec![0u8; 0x200];
    assert_eq!(unsafe { fb_pear_sram_write(c3.0, small.as_ptr(), small.len()) }, FbStatus::Ok);
    assert_eq!(load(&c3, &sized), FbStatus::ErrState);
    assert_eq!(unsafe { fb_pear_sram_size(c3.0) }, 0x200);
}
