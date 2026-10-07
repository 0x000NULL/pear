//! Pear's Nintendo DS emulator core. No I/O dependencies (feature `savestate` = serde + bincode).
//!
//! Cartridge images only: the machine is direct-booted (`boot`), the BIOS is high-level emulated
//! and the firmware is synthesized (`firmware`). Sources are GBATEK, the ARM ARM and test ROM
//! sources; see docs/CLEAN-ROOM.md.

pub mod boot;
pub mod cart;
pub mod cp15;
pub mod crc16;
pub mod firmware;
pub mod io;
pub mod mem;
pub mod nds;
pub mod system;
pub mod video;

pub use cart::{Cart, CartError, Header, SecureArea};
pub use nds::{Nds, SCREEN_H, SCREEN_W};
pub use pear_arm;
