//! How `pear_core` plugs into the generic frontend traits: [`Console`] (the machine plus the
//! host's inputs and the silence the core makes until M6), the slot and save traits through
//! [`Machine`], and the library's [`DsPlatform`].
//!
//! The frontend's picture (slots, thumbnails, the library) is the top screen, 256x192, as
//! BGR555: the DS's 18-bit colours lose their lowest bit there, the game window never does
//! (it composes both screens from the core's 0RGB output, `layout`).

use crate::library::{Art, Platform, RomInfo};
use crate::saves::SaveRam;
use crate::slots::{SlotFormat, Snapshot};
use anyhow::{Context, Result};
use pear_core::state::StateError;
use pear_core::{Nds, SCREEN_H, SCREEN_W};
use std::path::{Path, PathBuf};

/// Pear's slot files: `PEAR`, the core's state version, the top screen (256x192) in BGR555.
pub const DS_SLOTS: SlotFormat = SlotFormat {
    magic: *b"PEAR",
    core_version: pear_core::state::STATE_VERSION,
    emulator: env!("CARGO_PKG_VERSION"),
    frame_w: SCREEN_W,
    frame_h: SCREEN_H,
};

/// Where a session that quits mid-game keeps its place (`<rom>.s9.state`): past the eight
/// slots, so the slot lists never show it.
pub const RESUME_SLOT: u8 = 9;

/// The library's only system tag.
pub const SYSTEM_DS: &str = "nds";

/// The host's local wall-clock time in Unix seconds (UTC seconds plus the local offset): the
/// console's clock follows the computer's clock as the player reads it.
pub fn local_now() -> i64 {
    let now = chrono::Local::now();
    now.timestamp() + now.offset().local_minus_utc() as i64
}

/// Battery saves are `<stem>.sav` beside the game (for a `.zip`, the zip's stem).
pub fn save_path_for(rom: &Path) -> PathBuf {
    rom.with_extension("sav")
}

/// 0RGB -> BGR555 (the top 5 of each 8 bits).
pub fn bgr555(p: u32) -> u16 {
    (((p >> 19) & 31) | ((p >> 11) & 31) << 5 | ((p >> 3) & 31) << 10) as u16
}

/// A game in the frontend: the machine and the inputs the host holds for it, re-applied after
/// every reset and state load (CORE-ABI v1.2's rule (d), here too).
pub struct Console {
    pub nds: Nds,
    buttons: u16,
    touch: Option<(u8, u8)>,
    lid: bool,
    black: Vec<u32>,
}

impl Console {
    pub fn new(nds: Nds) -> Console {
        Console { nds, buttons: 0, touch: None, lid: false, black: vec![0; SCREEN_W * SCREEN_H] }
    }

    /// Loads a cartridge image (.nds, or a .zip holding one) and powers on.
    pub fn open(rom: &Path) -> Result<Console> {
        Self::open_with_firmware(rom, None)
    }

    /// As [`Console::open`], with a firmware image kept from an earlier session (an unusable
    /// one is replaced by the default; see `Nds::with_firmware`).
    pub fn open_with_firmware(rom: &Path, firmware: Option<Vec<u8>>) -> Result<Console> {
        let data = pear_test::load_rom(rom)?;
        let nds = match firmware {
            Some(fw) => Nds::with_firmware(data, fw),
            None => Nds::new(data),
        };
        let nds = nds.map_err(|e| anyhow::anyhow!("{e:?}")).with_context(|| format!("{}", rom.display()))?;
        Ok(Console::new(nds))
    }

    /// The firmware FLASH changed since the last call (a game saved settings to it).
    pub fn firmware_written(&mut self) -> bool {
        std::mem::take(&mut self.nds.sys.spi.firmware_written)
    }

    pub fn firmware(&self) -> &[u8] {
        &self.nds.sys.firmware
    }

    pub fn run_frame(&mut self) {
        self.nds.run_frame();
    }

    /// Audio made since the last call, stereo frames at `config::AUDIO_RATE` (the DS's own
    /// 32768 Hz) appended to `out`.
    pub fn drain_audio(&mut self, out: &mut Vec<[i16; 2]>) {
        self.nds.drain_audio(out);
    }

    /// The buttons held (the Fruit Basket mask, `input::DS_BUTTONS`).
    pub fn set_buttons(&mut self, mask: u16) {
        self.buttons = mask & crate::input::ALL;
        self.nds.set_buttons(self.buttons);
    }

    /// The stylus on the touch screen (pixels), or lifted.
    pub fn set_touch(&mut self, at: Option<(u8, u8)>) {
        self.touch = at;
        self.nds.set_touch(at);
    }

    pub fn touch(&self) -> Option<(u8, u8)> {
        self.touch
    }

    /// Close or open the lid.
    pub fn set_lid(&mut self, closed: bool) {
        self.lid = closed;
        self.nds.set_lid(closed);
    }

    pub fn lid_closed(&self) -> bool {
        self.lid
    }

    fn apply_host_inputs(&mut self) {
        self.nds.set_buttons(self.buttons);
        self.nds.set_touch(self.touch);
        self.nds.set_lid(self.lid);
    }

    /// The DS clock reads the host's local time from now on.
    pub fn set_host_time(&mut self, local_unix: i64) {
        let secs = (self.nds.sys.cycles7 / 33_513_982) as i64;
        self.nds.sys.rtc.base = local_unix - secs;
    }

    /// Power cycle: a fresh machine from the same image; the save chip (contents and size), the
    /// firmware FLASH and the host inputs stay.
    pub fn reset(&mut self) {
        let Ok(mut nds) = Nds::with_firmware(self.nds.sys.cart.rom.clone(), self.nds.sys.firmware.clone()) else { return };
        let mut backup = std::mem::take(&mut self.nds.sys.cartbus.backup);
        backup.deselect();
        nds.sys.cartbus.backup = backup;
        self.nds = nds;
        self.apply_host_inputs();
    }

    pub fn frame_count(&self) -> u64 {
        self.nds.frame_count()
    }

    pub fn save_state(&self) -> Vec<u8> {
        self.nds.save_state()
    }

    /// Load a state (the machine is untouched on failure); the host inputs are re-applied.
    pub fn load_state(&mut self, data: &[u8]) -> Result<(), StateError> {
        self.nds.load_state(data)?;
        self.apply_host_inputs();
        Ok(())
    }

    /// The top screen as shown: black with the lid shut.
    pub fn top(&self) -> &[u32] {
        if self.lid { &self.black } else { &self.nds.top }
    }

    pub fn bottom(&self) -> &[u32] {
        if self.lid { &self.black } else { &self.nds.bottom }
    }

    /// The frontend's picture: the top screen as BGR555.
    pub fn picture(&self) -> Vec<u16> {
        self.top().iter().map(|&p| bgr555(p)).collect()
    }

    /// The top screen as packed RGB8 (the launcher's slot `.png`, title captures).
    pub fn picture_rgb(&self) -> Vec<u8> {
        self.top().iter().flat_map(|&p| [(p >> 16) as u8, (p >> 8) as u8, p as u8]).collect()
    }

    /// The four-letter game code, else the header CRC.
    pub fn code(&self) -> String {
        code_of(&self.nds.sys.cart.header)
    }

    /// The save chip changed since the last call.
    pub fn save_dirty(&mut self) -> bool {
        std::mem::take(&mut self.nds.sys.cartbus.backup.dirty)
    }

    /// The save chip's contents once its size is settled.
    pub fn save_data(&self) -> Option<Vec<u8>> {
        let b = &self.nds.sys.cartbus.backup;
        (b.size() > 0).then(|| b.data.clone())
    }

    /// Restore a `.sav` (a standard size fixes the chip at it; another size is left out).
    pub fn load_save(&mut self, data: &[u8]) {
        let b = &mut self.nds.sys.cartbus.backup;
        if b.sized() {
            if b.size() == data.len() {
                b.data.copy_from_slice(data);
            }
        } else if !b.fix(data) {
            eprintln!("warning: a {}-byte save is not a DS save size; the game starts without it", data.len());
        }
    }
}

/// A running machine as the generic save and slot code sees it (the traits are foreign, so a
/// local wrapper carries the impls).
pub struct Machine<'a> {
    pub c: &'a mut Console,
    /// The top screen as BGR555, made when `Snapshot::picture` first asks for it.
    picture: std::cell::OnceCell<Vec<u16>>,
}

impl<'a> Machine<'a> {
    pub fn new(c: &'a mut Console) -> Self {
        Machine { c, picture: std::cell::OnceCell::new() }
    }
}

impl Snapshot for Machine<'_> {
    fn save_state(&self) -> Vec<u8> {
        self.c.save_state()
    }
    fn load_state(&mut self, body: &[u8]) -> Result<(), String> {
        self.c.load_state(body).map_err(|e| e.to_string())
    }
    fn frame_count(&self) -> u64 {
        self.c.frame_count()
    }
    fn picture(&self) -> &[u16] {
        self.picture.get_or_init(|| self.c.picture())
    }
    /// The slot's `.png` for the Fruit Basket launcher: the top screen as the window shows it.
    fn picture_rgb(&self) -> Option<Vec<u8>> {
        Some(self.c.picture_rgb())
    }
}

impl SaveRam for Machine<'_> {
    fn save_dirty(&mut self) -> bool {
        self.c.save_dirty()
    }
    fn save_data(&self) -> Option<Vec<u8>> {
        self.c.save_data()
    }
    fn load_save(&mut self, data: &[u8]) {
        self.c.load_save(data);
    }
}

/// The slots of `rom`.
pub fn scan_slots(rom: &Path) -> crate::slots::SlotSet {
    DS_SLOTS.scan(rom)
}

/// The game code the library and the title bar show: the header's four-letter code (`ADME`),
/// else (homebrew without one) the header CRC16 as `CRC 1A2B`.
pub fn code_of(h: &pear_core::Header) -> String {
    if h.gamecode.iter().all(|c| c.is_ascii_alphanumeric()) {
        String::from_utf8_lossy(&h.gamecode).into_owned()
    } else {
        format!("CRC {:04X}", h.header_crc)
    }
}

/// The library's save id. A DS cartridge does not say what save chip it has; the game sizes it
/// as it plays, so every readable cartridge may save.
pub fn save_kind() -> String {
    "chip".to_string()
}

/// Longer save name for the library details row.
pub fn save_name(save: &str) -> &'static str {
    match save {
        "chip" => "save chip",
        _ => "no save",
    }
}

/// The system on a cartridge label.
pub fn system_tag() -> &'static str {
    "DS"
}

/// Frames a title capture runs (10 s of game time: past the logos, before most attract modes).
pub const CAPTURE_FRAMES: u32 = 600;

/// The library's view of the DS: `.nds` / `.zip` files, cartridge headers, slot pictures, and
/// title captures run headless (the top screen).
pub struct DsPlatform;

/// A 256x192 BGR555 picture as art.
pub fn art_from_frame(fb: &[u16]) -> Art {
    Art::new(SCREEN_W, SCREEN_H, crate::pixels::bgr555_frame_rgb(&fb[..SCREEN_W * SCREEN_H]))
}

impl Platform for DsPlatform {
    fn extensions(&self) -> &'static [&'static str] {
        &["nds", "zip"]
    }

    fn probe(&self, path: &Path) -> RomInfo {
        self.probe_system(path).0
    }

    /// The cartridge header, tagged [`SYSTEM_DS`]; an unreadable file has no tag.
    fn probe_system(&self, path: &Path) -> (RomInfo, String) {
        let rom = match pear_test::load_rom(path) {
            Ok(rom) => rom,
            Err(e) => return (RomInfo { unreadable: Some(format!("{e:#}")), ..RomInfo::default() }, String::new()),
        };
        let rom_len = rom.len() as u64;
        let cart = match pear_core::Cart::load(rom) {
            Ok(c) => c,
            Err(e) => return (RomInfo { rom_len, unreadable: Some(format!("{e:?}")), ..RomInfo::default() }, String::new()),
        };
        let h = &cart.header;
        let info = RomInfo { rom_len, code: code_of(h), version: h.version, save: save_kind(), header_title: h.title.clone(), unreadable: None };
        (info, SYSTEM_DS.to_string())
    }

    fn slot_art(&self, rom: &Path) -> Option<Art> {
        DS_SLOTS.scan(rom).latest().map(|m| art_from_frame(&m.frame_full[..]))
    }

    /// Run `rom` for [`CAPTURE_FRAMES`] and write the top screen to `out` (temp file + rename).
    fn capture_title(&self, rom: &Path, out: &Path) -> Result<Art> {
        let mut c = Console::open(rom)?;
        for _ in 0..CAPTURE_FRAMES {
            c.run_frame();
        }
        let rgb = c.picture_rgb();
        if let Some(dir) = out.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let tmp = out.with_extension("png.tmp");
        std::fs::write(&tmp, crate::slots::encode_png(SCREEN_W, SCREEN_H, &rgb)?).with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, out).with_context(|| format!("renaming {}", tmp.display()))?;
        Ok(Art::new(SCREEN_W, SCREEN_H, rgb))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::library::capture::read_png;
    use crate::library::scan::scan_collect;
    use crate::saves::SaveManager;
    use crate::slots::slot_path;
    use std::fs;

    /// A minimal cartridge (header CRC valid, no secure area): the ARM9 turns the engines on with
    /// Engine A on top, counts in a loop and writes the count to the backdrop colour (5000000h),
    /// so the top screen changes every frame; the ARM7 spins.
    pub fn test_rom() -> Vec<u8> {
        let mut rom = vec![0u8; 0xA000];
        let put = |rom: &mut Vec<u8>, o: usize, v: u32| rom[o..o + 4].copy_from_slice(&v.to_le_bytes());
        rom[0..9].copy_from_slice(b"PEAR TEST");
        rom[0x0C..0x10].copy_from_slice(b"PTST");
        rom[0x10..0x12].copy_from_slice(b"01");
        put(&mut rom, 0x20, 0x8000);
        put(&mut rom, 0x24, 0x0200_0000);
        put(&mut rom, 0x28, 0x0200_0000);
        #[rustfmt::skip]
        let arm9: [u32; 13] = [
            0xE3A0_0405, // mov r0, #0x05000000
            0xE3A0_1000, // mov r1, #0
            0xE3A0_2301, // mov r2, #0x04000000
            0xE3A0_3801, // mov r3, #0x10000 (DISPCNT: mode 1, graphics)
            0xE582_3000, // str r3, [r2]
            0xE3A0_4C82, // mov r4, #0x8200
            0xE384_400F, // orr r4, r4, #0xF (POWCNT1: both engines on, Engine A on top)
            0xE282_5C03, // add r5, r2, #0x300
            0xE1C5_40B4, // strh r4, [r5, #4]
            0xE2811001, // loop: add r1, r1, #1
            0xE1A0_3421, // mov r3, r1, lsr #8
            0xE1C0_30B0, // strh r3, [r0]
            0xEAFF_FFFB, // b loop
        ];
        for (i, w) in arm9.iter().enumerate() {
            put(&mut rom, 0x8000 + 4 * i, *w);
        }
        put(&mut rom, 0x2C, 4 * arm9.len() as u32);
        put(&mut rom, 0x30, 0x9000);
        put(&mut rom, 0x34, 0x037F_8000);
        put(&mut rom, 0x38, 0x037F_8000);
        put(&mut rom, 0x3C, 4);
        put(&mut rom, 0x9000, 0xEAFF_FFFE);
        let crc = pear_core::crc16::crc16(0xFFFF, &rom[..0x15E]);
        rom[0x15E..0x160].copy_from_slice(&crc.to_le_bytes());
        rom
    }

    pub fn console() -> Console {
        Console::new(Nds::new(test_rom()).unwrap())
    }

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pear-glue-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_test_rom_draws_something_that_changes() {
        let mut c = console();
        c.run_frame();
        let a = c.top().to_vec();
        for _ in 0..3 {
            c.run_frame();
        }
        assert_ne!(a, c.top(), "the backdrop changes");
    }

    #[test]
    fn slot_format_is_pear_and_resume_is_slot_9() {
        assert_eq!(&DS_SLOTS.magic, b"PEAR");
        assert_eq!(DS_SLOTS.core_version, pear_core::state::STATE_VERSION);
        assert_eq!((DS_SLOTS.frame_w, DS_SLOTS.frame_h), (256, 192));
        assert!(RESUME_SLOT as usize > crate::slots::SLOTS, "outside the eight slots");
        let p = slot_path(Path::new("C:/Games/Mario Kart DS (USA).nds"), RESUME_SLOT);
        assert_eq!(p, PathBuf::from("C:/Games/Mario Kart DS (USA).s9.state"));
    }

    #[test]
    fn probes_good_tiny_and_broken_roms() {
        let dir = temp_dir("probe");
        fs::write(dir.join("Loop Test (World).nds"), test_rom()).unwrap();
        fs::write(dir.join("Tiny.nds"), [0u8; 16]).unwrap();
        fs::write(dir.join("Broken (USA).zip"), b"PK\x03\x04 not really a zip").unwrap();
        fs::write(dir.join("ZZZZ.zip.txt"), b"ignored").unwrap();
        let got = scan_collect(std::slice::from_ref(&dir), &[], &DsPlatform);
        assert_eq!(got.len(), 3, "{got:?}");
        let good = got.iter().find(|e| e.title == "Loop Test").expect("the good ROM");
        assert_eq!((good.subtitle.as_str(), good.rom_len, good.code.as_str(), good.save.as_str()), ("World", 0xA000, "PTST", "chip"));
        assert_eq!(DsPlatform.probe_system(&dir.join("Loop Test (World).nds")).1, SYSTEM_DS);
        assert_eq!(DsPlatform.probe_system(&dir.join("Tiny.nds")).1, "", "an unreadable file has no tag");
        assert!(got.iter().find(|e| e.title == "Tiny.nds").unwrap().unreadable.is_some());
        assert!(got.iter().find(|e| e.title == "Broken (USA).zip").unwrap().unreadable.is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_round_trip_through_the_chip() {
        let d = temp_dir("sav");
        let sav = d.join("test.sav");
        let mut c = console();
        let mut mgr = SaveManager::new(sav.clone());
        assert!(!mgr.load(&mut Machine::new(&mut c)).unwrap(), "no save yet");
        assert!(c.save_data().is_none(), "the chip is not sized yet");
        // what a game's first read and write would leave: a sized, written chip
        assert!(c.nds.sys.cartbus.backup.fix(&vec![0xFF; 0x2000]));
        c.nds.sys.cartbus.backup.data[0] = 0x42;
        c.nds.sys.cartbus.backup.dirty = true;
        mgr.poll(&mut Machine::new(&mut c));
        assert!(mgr.is_pending());
        assert!(mgr.flush(&mut Machine::new(&mut c)).unwrap());
        let on_disk = fs::read(&sav).unwrap();
        assert_eq!((on_disk.len(), on_disk[0]), (0x2000, 0x42));
        let mut fresh = console();
        assert!(SaveManager::new(sav.clone()).load(&mut Machine::new(&mut fresh)).unwrap());
        assert!(!fresh.save_dirty(), "loading does not dirty the chip");
        assert_eq!(fresh.save_data().unwrap()[0], 0x42);
        assert_eq!(fresh.nds.sys.cartbus.backup.size(), 0x2000, "the file's size fixes the chip");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn slots_round_trip_a_real_machine() {
        use crate::slots::SlotError;
        let rom = temp_dir("slots-rt").join("game.nds");
        let mut c = console();
        for _ in 0..3 {
            c.run_frame();
        }
        let frame = c.frame_count();
        let meta = DS_SLOTS.save(&Machine::new(&mut c), &rom, 2, 458).unwrap();
        assert_eq!((meta.slot, meta.frame, meta.play_secs), (2, frame, 458));
        assert!(meta.broken.is_none());
        assert_eq!(meta.frame_full, c.picture(), "the picture is the top screen in BGR555");
        let pic = read_png(&rom.with_file_name("game.s2.png")).expect("slot picture");
        assert_eq!((pic.w, pic.h), (SCREEN_W, SCREEN_H));
        assert_eq!(pic.rgb, c.picture_rgb());
        for _ in 0..5 {
            c.run_frame();
        }
        let m2 = DS_SLOTS.load(&mut Machine::new(&mut c), &rom, 2).unwrap();
        assert_eq!((c.frame_count(), m2.frame), (frame, frame));
        // a future core version is listed, not loaded
        let mut bytes = DS_SLOTS.encode(10, 0, 1, &vec![0u16; SCREEN_W * SCREEN_H], &c.save_state());
        bytes[32..36].copy_from_slice(&(pear_core::state::STATE_VERSION + 1).to_le_bytes());
        fs::write(slot_path(&rom, 3), &bytes).unwrap();
        assert!(DS_SLOTS.read_meta(&rom, 3).unwrap().broken.unwrap().contains("state format"));
        fs::write(slot_path(&rom, 4), b"nonsense").unwrap();
        assert!(matches!(DS_SLOTS.load(&mut Machine::new(&mut c), &rom, 4), Err(SlotError::Corrupt(_))));
    }

    #[test]
    fn host_inputs_survive_reset_and_load() {
        let mut c = console();
        c.set_buttons(crate::input::X);
        c.set_touch(Some((10, 20)));
        c.run_frame();
        let s = c.save_state();
        c.set_touch(None);
        c.set_lid(true);
        c.load_state(&s).unwrap();
        assert_eq!(c.nds.sys.spi.touch, None, "the pen as the host holds it");
        assert!(c.nds.lid_closed());
        c.reset();
        assert!(c.nds.lid_closed() && c.nds.sys.extkeyin & 1 == 0, "lid and X after reset");
        assert!(c.top().iter().all(|&p| p == 0), "black with the lid shut");
    }

    #[test]
    fn silence_has_the_emulated_length() {
        let mut c = console();
        let mut out = Vec::new();
        for _ in 0..60 {
            c.run_frame();
            c.drain_audio(&mut out);
        }
        let want = 60.0 * crate::config::AUDIO_RATE as f64 / crate::config::fps();
        assert!((out.len() as f64 - want).abs() <= 2.0, "{} vs {want}", out.len());
        assert!(out.iter().all(|s| *s == [0, 0]));
    }

    #[test]
    fn codes_and_colours() {
        let c = console();
        assert_eq!(c.code(), "PTST");
        let mut h = c.nds.sys.cart.header.clone();
        h.gamecode = *b"####";
        assert!(code_of(&h).starts_with("CRC "));
        assert_eq!(bgr555(0xFF0000), 0x001F);
        assert_eq!(bgr555(0x0000FF), 0x7C00);
        assert_eq!((save_name("chip"), save_name("none")), ("save chip", "no save"));
    }

    /// A No-Intro style `.zip` launched as `{rom}`: it loads, and the save, the slot files, the
    /// launcher's slot picture and its cover are all named by the zip's stem.
    #[test]
    fn a_zipped_rom_names_everything_by_its_stem() {
        use std::io::Write;
        let dir = temp_dir("zip-stem");
        let rom = dir.join("Loop Test (World).zip");
        let mut zw = zip::ZipWriter::new(fs::File::create(&rom).unwrap());
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zw.start_file("Loop Test (World).nds", opts).unwrap();
        zw.write_all(&test_rom()).unwrap();
        zw.finish().unwrap();
        let mut c = Console::open(&rom).expect("the .nds inside the zip");
        c.run_frame();
        DS_SLOTS.save(&Machine::new(&mut c), &rom, 2, 1).unwrap();
        let name = |p: PathBuf| p.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(name(slot_path(&rom, 2)), "Loop Test (World).s2.state");
        assert!(dir.join("Loop Test (World).s2.png").is_file(), "the slot picture");
        assert_eq!(name(save_path_for(&rom)), "Loop Test (World).sav");
        let captures = dir.join("cache").join("captures");
        let capture = captures.join("title.png");
        DsPlatform.capture_title(&rom, &capture).expect("title capture of the zip");
        crate::library::capture::write_cover(&captures, &rom, &capture);
        assert!(crate::library::capture::cover_path(&captures, &rom).is_file(), "the cover");
        let _ = fs::remove_dir_all(&dir);
    }
}
