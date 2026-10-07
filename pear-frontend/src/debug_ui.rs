//! Hotkeys and the debug actions behind them (register dump, screenshot, title bar text).

use crate::glue::Console;
use crate::layout::View;
use anyhow::Result;
use minifb::Key;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hotkey {
    /// Esc (or Pause): open/close the pause panel (pauses the game)
    Pause,
    /// N (while paused)
    FrameStep,
    /// F10
    DumpIo,
    /// F12
    Screenshot,
    /// F6: write the battery save now
    SaveNow,
    /// F5: save the current slot
    SaveState,
    /// F7: load the current slot
    LoadState,
    /// F2: the save states screen
    SaveStates,
    /// F4: power-cycle (the battery save stays)
    Reset,
    /// Backspace, held: play backwards through the last seconds (Settings › Rewind)
    Rewind,
    /// P: the next screen layout (vertical, horizontal, hybrid, single)
    NextLayout,
    /// F8: swap the two screens
    SwapScreens,
    /// F9: turn the screens a quarter turn clockwise
    Rotate,
    /// F3: close or open the lid
    Lid,
    /// F11: full screen on and off
    FullScreen,
}

/// Default hotkeys; `HotkeyMap` carries the live (rebindable) copy.
pub const HOTKEYS: &[(Key, Hotkey)] = &[
    (Key::Escape, Hotkey::Pause),
    (Key::Pause, Hotkey::Pause),
    (Key::N, Hotkey::FrameStep),
    (Key::F10, Hotkey::DumpIo),
    (Key::F12, Hotkey::Screenshot),
    (Key::F6, Hotkey::SaveNow),
    (Key::F5, Hotkey::SaveState),
    (Key::F7, Hotkey::LoadState),
    (Key::F2, Hotkey::SaveStates),
    (Key::F4, Hotkey::Reset),
    (Key::Backspace, Hotkey::Rewind),
    (Key::P, Hotkey::NextLayout),
    (Key::F8, Hotkey::SwapScreens),
    (Key::F9, Hotkey::Rotate),
    (Key::F3, Hotkey::Lid),
    (Key::F11, Hotkey::FullScreen),
];

/// Live hotkey bindings (Settings can change them).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeyMap {
    pub keys: Vec<(Key, Hotkey)>,
    /// Fast-forward on and off (a toggle).
    pub fast_forward: Key,
}

impl Default for HotkeyMap {
    fn default() -> Self {
        HotkeyMap { keys: HOTKEYS.to_vec(), fast_forward: Key::Tab }
    }
}

impl HotkeyMap {
    /// Hotkeys among this frame's edge-triggered key presses.
    pub fn pressed(&self, input: &crate::ui::input::UiInput) -> Vec<Hotkey> {
        let mut out: Vec<Hotkey> = Vec::new();
        for (k, h) in &self.keys {
            if input.pressed(*k) && !out.contains(h) {
                out.push(*h);
            }
        }
        out
    }

    /// The first key bound to `h` (for keycaps).
    pub fn key_for(&self, h: Hotkey) -> Option<Key> {
        self.keys.iter().find(|(_, x)| *x == h).map(|(k, _)| *k)
    }
}

/// F10: print both CPUs' program counters and the display and interrupt registers.
pub fn dump_io(c: &Console) {
    let n = &c.nds;
    println!("--- frame {} ---", n.frame_count());
    println!("ARM9 pc {:08X} cpsr {:08X} | ARM7 pc {:08X} cpsr {:08X}", n.arm9.pc(), n.arm9.regs.cpsr, n.arm7.pc(), n.arm7.regs.cpsr);
    let (io9, io7) = (&n.sys.io9, &n.sys.io7);
    let r32 = |io: &pear_core::io::Io, o: u32| io.store16(o) as u32 | (io.store16(o + 2) as u32) << 16;
    println!(
        "DISPCNT A {:08X} B {:08X} POWCNT1 {:04X} VCOUNT {} | IE9 {:08X} IF9 {:08X} IE7 {:08X} IF7 {:08X}",
        r32(io9, 0),
        r32(io9, 0x1000),
        io9.store16(0x304),
        n.sys.vcount,
        io9.ie,
        io9.if_,
        io7.ie,
        io7.if_
    );
}

/// `<rom stem>-<frame>.png` beside the ROM.
pub fn screenshot_path(rom: &Path, frame: u64) -> PathBuf {
    let stem = rom.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "nds".into());
    rom.with_file_name(format!("{stem}-{frame}.png"))
}

/// F12: write the screens as the window shows them (in `view`'s layout, at 1x) as PNG. Returns
/// the path written.
pub fn screenshot(c: &Console, rom: &Path, view: &View) -> Result<PathBuf> {
    let path = screenshot_path(rom, c.frame_count());
    let (mut out, mut scratch) = (Vec::new(), Vec::new());
    view.compose(c.top(), c.bottom(), 0, &mut out, &mut scratch);
    let (w, h) = view.size();
    let rgb: Vec<u8> = out.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
    std::fs::write(&path, crate::slots::encode_png(w, h, &rgb)?)?;
    Ok(path)
}

/// Everything the title bar shows.
pub struct TitleInfo<'a> {
    pub game: &'a str,
    pub fps: f64,
    pub paused: bool,
    pub fast_forward: bool,
}

/// `Pear · <game>` with the state while it is not plain play.
pub fn format_title(t: &TitleInfo) -> String {
    let mut s = format!("{} · {}", crate::config::APP_NAME, t.game);
    if t.paused {
        s.push_str(" · paused");
    } else if t.fast_forward {
        s.push_str(&format!(" · fast forward {:.0} fps", t.fps));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screenshot_path_beside_rom() {
        let p = screenshot_path(Path::new("C:/Games/Mario Kart DS (USA).zip"), 1234);
        assert_eq!(p, PathBuf::from("C:/Games/Mario Kart DS (USA)-1234.png"));
        let p = screenshot_path(Path::new("rom.nds"), 0);
        assert_eq!(p, PathBuf::from("rom-0.png"));
    }

    #[test]
    fn title_text() {
        let t = TitleInfo { game: "Hello", fps: 59.8, paused: false, fast_forward: false };
        assert_eq!(format_title(&t), "Pear · Hello");
        let t = TitleInfo { game: "X", fps: 119.6, paused: false, fast_forward: true };
        assert_eq!(format_title(&t), "Pear · X · fast forward 120 fps");
        let t = TitleInfo { game: "X", fps: 0.0, paused: true, fast_forward: true };
        assert_eq!(format_title(&t), "Pear · X · paused");
    }

    #[test]
    fn every_hotkey_has_a_default_key() {
        let hk = HotkeyMap::default();
        for h in crate::settings::ALL_HOTKEYS {
            assert!(hk.key_for(h).is_some(), "{h:?}");
        }
        assert_eq!(hk.key_for(Hotkey::Pause), Some(Key::Escape));
        assert_eq!(hk.key_for(Hotkey::SaveState), Some(Key::F5));
        assert_eq!(hk.key_for(Hotkey::LoadState), Some(Key::F7));
        assert_eq!(hk.key_for(Hotkey::NextLayout), Some(Key::P));
        assert_eq!(hk.key_for(Hotkey::Lid), Some(Key::F3));
        assert_eq!(hk.key_for(Hotkey::FullScreen), Some(Key::F11));
        assert_eq!(hk.fast_forward, Key::Tab);
    }
}
