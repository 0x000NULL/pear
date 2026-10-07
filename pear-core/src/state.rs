//! Save states (feature `savestate`): the whole machine without the cartridge image, our BIOS
//! images and the two screen buffers (the picture is redrawn by the next frame).
//!
//! Format: `PEAR`, the state version (u32 LE), the header CRC16 of the cartridge it was saved
//! from (u16 LE), the save chip's settled size (u32 LE, 0 = not yet settled; readable without
//! decoding, see [`backup_size_of`]), then the bincode body. A state from another cartridge or
//! another version is refused, never half-loaded: the machine is replaced only when the whole
//! state decodes.
//!
//! The save chip (its settled size and contents) travels in the state, so loading an older
//! state also puts the save back as it was then.

use crate::nds::Nds;
use crate::system::System;
use pear_arm::Cpu;
use std::fmt;

pub const MAGIC: [u8; 4] = *b"PEAR";
/// Bump on any change to what a state holds or how it is laid out.
pub const STATE_VERSION: u32 = 1;
const HEADER_LEN: usize = 14;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateError {
    /// Not a Pear state (too short or the wrong magic).
    NotAState,
    /// Written by another state version.
    Version { found: u32, want: u32 },
    /// Saved from a different cartridge (its header CRC).
    OtherGame,
    /// The body does not decode.
    Corrupt(String),
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StateError::NotAState => write!(f, "not a Pear save state"),
            StateError::Version { found, want } => write!(f, "save state version {found}; this build reads version {want}"),
            StateError::OtherGame => write!(f, "save state from another game"),
            StateError::Corrupt(e) => write!(f, "corrupt save state: {e}"),
        }
    }
}

impl std::error::Error for StateError {}

#[derive(serde::Serialize)]
struct Saved<'a> {
    arm9: &'a Cpu,
    arm7: &'a Cpu,
    sys: &'a System,
    frame: u64,
    time: u64,
}

#[derive(serde::Deserialize)]
struct Loaded {
    arm9: Cpu,
    arm7: Cpu,
    sys: System,
    frame: u64,
    time: u64,
}

/// The save chip's settled size recorded in a state's header (0 = not settled when saved), or
/// None if `data` is not a Pear state of this version.
pub fn backup_size_of(data: &[u8]) -> Option<usize> {
    if data.len() < HEADER_LEN || data[..4] != MAGIC || data[4..8] != STATE_VERSION.to_le_bytes() {
        return None;
    }
    Some(u32::from_le_bytes(data[10..14].try_into().unwrap()) as usize)
}

impl Nds {
    pub fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(6 << 20);
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&STATE_VERSION.to_le_bytes());
        out.extend_from_slice(&self.sys.cart.header.header_crc.to_le_bytes());
        out.extend_from_slice(&(self.sys.cartbus.backup.size() as u32).to_le_bytes());
        let saved = Saved { arm9: &self.arm9, arm7: &self.arm7, sys: &self.sys, frame: self.frame, time: self.time };
        bincode::serialize_into(&mut out, &saved).expect("serializing to memory cannot fail");
        out
    }

    pub fn load_state(&mut self, data: &[u8]) -> Result<(), StateError> {
        if data.len() < HEADER_LEN || data[..4] != MAGIC {
            return Err(StateError::NotAState);
        }
        let found = u32::from_le_bytes(data[4..8].try_into().unwrap());
        if found != STATE_VERSION {
            return Err(StateError::Version { found, want: STATE_VERSION });
        }
        if u16::from_le_bytes([data[8], data[9]]) != self.sys.cart.header.header_crc {
            return Err(StateError::OtherGame);
        }
        let mut l: Loaded = bincode::deserialize(&data[HEADER_LEN..]).map_err(|e| StateError::Corrupt(e.to_string()))?;
        // What a state leaves out comes from the live machine.
        l.sys.cart.rom = std::mem::take(&mut self.sys.cart.rom);
        l.sys.bios9 = std::mem::take(&mut self.sys.bios9);
        l.sys.bios7 = std::mem::take(&mut self.sys.bios7);
        l.sys.cartbus.log = self.sys.cartbus.log.take();
        self.arm9 = l.arm9;
        self.arm7 = l.arm7;
        self.sys = l.sys;
        self.frame = l.frame;
        self.time = l.time;
        Ok(())
    }

    /// Frames run since power-on (kept in save states).
    pub fn frame_count(&self) -> u64 {
        self.frame
    }
}
