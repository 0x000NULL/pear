//! Pear's ARM core: one interpreter for both DS CPUs, generic over its own [`Bus`] trait, with
//! an [`Arch`] switch (ARMv4T for the ARM7TDMI, ARMv5TE for the ARM946E-S). No dependencies
//! (feature `savestate` = serde derives).

pub mod bus;
pub mod cpu;

pub use bus::{Access, Bus};
pub use cpu::{Arch, Cpu, Regs};
pub use cpu::regs;
