//! Pear's Nintendo DS emulator core. No I/O dependencies (feature `savestate` = serde + bincode).
//!
//! Cartridge images only: the machine is direct-booted (`boot`), the BIOS is high-level emulated
//! and the firmware is synthesized (`firmware`). Sources are GBATEK, the ARM ARM and test ROM
//! sources; see docs/CLEAN-ROOM.md.

pub mod bios;
pub mod boot;
pub mod cart;
pub mod cp15;
pub mod crc16;
pub mod dma;
pub mod firmware;
pub mod gpu3d;
pub mod io;
pub mod ipc;
pub mod math;
pub mod mem;
pub mod nds;
pub mod rtc;
pub mod sound;
pub mod spi;
#[cfg(feature = "savestate")]
pub mod state;
pub mod system;
pub mod timers;
pub mod video;
pub mod vram;
pub mod wifi;

pub use cart::{Cart, CartError, Header, SecureArea};
pub use nds::{Nds, SCREEN_H, SCREEN_W};
pub use pear_arm;
