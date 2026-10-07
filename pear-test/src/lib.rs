//! Pear's test harness library: ROM loading, running, and hashing / dumping both screens, for
//! the headless runner, the `pear-test` CLI and the integration tests.

use pear_core::{Nds, SCREEN_H, SCREEN_W};
use std::path::{Path, PathBuf};

/// A directory from env var `var`, relative paths taken from the workspace root. `None` when
/// unset (tests skip), unless `PEAR_TESTS_REQUIRED=1`, which makes a missing test directory a
/// failure (CI sets it). `PEAR_ROMS` (commercial dumps) is never required.
fn env_dir(var: &str, required: bool) -> Option<PathBuf> {
    match std::env::var_os(var) {
        Some(d) => {
            let p = PathBuf::from(d);
            Some(if p.is_relative() { Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(p) } else { p })
        }
        None => {
            if required && std::env::var("PEAR_TESTS_REQUIRED").as_deref() == Ok("1") {
                panic!("{var} is unset and PEAR_TESTS_REQUIRED=1");
            }
            None
        }
    }
}

/// The test-ROM directory (`PEAR_TESTS_DIR`, filled by `scripts/fetch-tests.ps1`).
pub fn tests_dir() -> Option<PathBuf> {
    env_dir("PEAR_TESTS_DIR", true)
}

/// The commercial dump directory (`PEAR_ROMS`). Read only: never write files beside the dumps.
pub fn roms_dir() -> Option<PathBuf> {
    env_dir("PEAR_ROMS", false)
}

/// Reads a ROM file; a `.zip` yields its first `.nds` member.
pub fn load_rom(path: &Path) -> anyhow::Result<Vec<u8>> {
    let data = std::fs::read(path)?;
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data))?;
        for i in 0..zip.len() {
            let mut f = zip.by_index(i)?;
            if f.name().to_ascii_lowercase().ends_with(".nds") {
                let mut out = Vec::new();
                std::io::Read::read_to_end(&mut f, &mut out)?;
                return Ok(out);
            }
        }
        anyhow::bail!("{}: no .nds inside the zip", path.display());
    }
    Ok(data)
}

/// Loads and direct-boots a ROM.
pub fn open(path: &Path) -> anyhow::Result<Nds> {
    let data = load_rom(path)?;
    Nds::new(data).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))
}

/// Loads a ROM and runs it for `frames` frames with no input.
pub fn run_rom(path: &Path, frames: u32) -> anyhow::Result<Nds> {
    let mut nds = open(path)?;
    for _ in 0..frames {
        nds.run_frame();
    }
    Ok(nds)
}

/// Which screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Top,
    Bottom,
}

fn pixels(nds: &Nds, s: Screen) -> &[u32] {
    match s {
        Screen::Top => &nds.top,
        Screen::Bottom => &nds.bottom,
    }
}

/// xxh3-64 of both screens (top then bottom, 0x00RRGGBB little-endian), the golden-file hash.
pub fn frame_hash(nds: &Nds) -> u64 {
    let mut bytes = Vec::with_capacity(SCREEN_W * SCREEN_H * 8);
    for s in [Screen::Top, Screen::Bottom] {
        for &p in pixels(nds, s) {
            bytes.extend_from_slice(&p.to_le_bytes());
        }
    }
    xxhash_rust::xxh3::xxh3_64(&bytes)
}

/// xxh3-64 of one screen.
pub fn screen_hash(nds: &Nds, s: Screen) -> u64 {
    let bytes: Vec<u8> = pixels(nds, s).iter().flat_map(|p| p.to_le_bytes()).collect();
    xxhash_rust::xxh3::xxh3_64(&bytes)
}

/// Writes one screen as a 256x192 RGB PNG.
pub fn write_png(nds: &Nds, s: Screen, path: &Path) -> anyhow::Result<()> {
    let rgb: Vec<u8> = pixels(nds, s).iter().flat_map(|&p| [(p >> 16) as u8, (p >> 8) as u8, p as u8]).collect();
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut enc = png::Encoder::new(file, SCREEN_W as u32, SCREEN_H as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&rgb)?;
    Ok(())
}

/// The header line `pear-test` prints.
pub fn header_line(path: &Path, nds: &Nds) -> String {
    let h = &nds.sys.cart.header;
    format!(
        "{}\t{:?}\t{}\tunit={:02x}\tarm9={:08x}@{:08x}+{:x}\tarm7={:08x}@{:08x}+{:x}\tsecure={:?}\thdrcrc={}",
        path.display(),
        h.title,
        h.gamecode_str(),
        h.unitcode,
        h.arm9.entry,
        h.arm9.ram_addr,
        h.arm9.size,
        h.arm7.entry,
        h.arm7.ram_addr,
        h.arm7.size,
        nds.sys.cart.secure,
        if h.header_crc == h.header_crc_calc { "ok" } else { "BAD" },
    )
}

/// An input script: buttons held from frame `at` (0-based, the frame they are held during) for
/// `frames` frames.
///
/// ```toml
/// [[step]]
/// at = 30
/// buttons = ["START"]
/// frames = 2
/// ```
#[derive(serde::Deserialize, Default, Clone)]
pub struct InputScript {
    #[serde(default)]
    pub step: Vec<Step>,
}

#[derive(serde::Deserialize, Clone)]
pub struct Step {
    pub at: u32,
    #[serde(default)]
    pub buttons: Vec<String>,
    /// Touch the bottom screen at [x, y] (pixels) during this step.
    pub touch: Option<[u8; 2]>,
    #[serde(default = "one")]
    pub frames: u32,
}

fn one() -> u32 {
    1
}

impl InputScript {
    pub fn load(path: &Path) -> anyhow::Result<InputScript> {
        let text = std::fs::read_to_string(path).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
        Ok(toml::from_str(&text)?)
    }

    /// The Fruit Basket button mask held during frame `frame`.
    pub fn buttons(&self, frame: u32) -> anyhow::Result<u16> {
        let mut held = 0;
        for s in &self.step {
            if frame >= s.at && frame < s.at + s.frames {
                for b in &s.buttons {
                    held |= button_bit(b).ok_or_else(|| anyhow::anyhow!("unknown button {b}"))?;
                }
            }
        }
        Ok(held)
    }

    /// The touch position held at `frame` (the last step that covers it wins).
    pub fn touch(&self, frame: u32) -> Option<(u8, u8)> {
        self.step.iter().rev().filter(|s| frame >= s.at && frame < s.at + s.frames).find_map(|s| s.touch).map(|[x, y]| (x, y))
    }
}

/// The 12-bit Fruit Basket mask: A B Select Start Right Left Up Down R L X Y (bits 0-11).
pub fn button_bit(name: &str) -> Option<u16> {
    let i = ["A", "B", "SELECT", "START", "RIGHT", "LEFT", "UP", "DOWN", "R", "L", "X", "Y"]
        .iter()
        .position(|&n| n.eq_ignore_ascii_case(name))?;
    Some(1 << i)
}

/// Runs `frames` frames with an input script, calling `each(frame_number, nds)` after each one
/// (frame numbers start at 1).
pub fn run_with_input(nds: &mut Nds, script: &InputScript, frames: u32, mut each: impl FnMut(u32, &mut Nds)) -> anyhow::Result<()> {
    for f in 0..frames {
        nds.set_buttons(script.buttons(f)?);
        nds.set_touch(script.touch(f));
        nds.run_frame();
        each(f + 1, nds);
    }
    Ok(())
}
