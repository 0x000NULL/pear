//! Direct boot: put the machine in the state the BIOS and firmware leave it in when they start a
//! cartridge, without running either.
//!
//! Source: GBATEK "BIOS RAM Usage" (NDS BIOS RAM Usage: the RAM values at 27FF800h..27FFFFFh,
//! "register settings at cartridge boot time"), "DS Cartridge Header", "DS Cartridge Secure
//! Area", "DS Memory Control - WRAM".

use crate::cart::header::HEADER_RAM_LEN;
use crate::cart::SecureArea;
use crate::firmware::{self, USER_SETTINGS_RAM_LEN};
use crate::system::{System, Who};
use pear_arm::regs::{FLAG_T, MODE_IRQ, MODE_SVC, MODE_SYS};
use pear_arm::Cpu;

/// Stack pointers at cartridge boot (GBATEK): (sys, irq, svc).
pub const ARM9_STACKS: (u32, u32, u32) = (0x0300_2F7C, 0x0300_3F80, 0x0300_3FC0);
pub const ARM7_STACKS: (u32, u32, u32) = (0x0380_FD80, 0x0380_FF80, 0x0380_FFC0);

/// The undefined-instruction word the BIOS writes over a verified secure-area ID.
pub const SECURE_ID_DESTROYED: u32 = 0xE7FF_DEFF;

fn put8(sys: &mut System, addr: u32, v: u8) {
    sys.write(Who::Arm9, addr, v as u32, 1);
}
fn put16(sys: &mut System, addr: u32, v: u16) {
    sys.write(Who::Arm9, addr, v as u32, 2);
}
fn put32(sys: &mut System, addr: u32, v: u32) {
    sys.write(Who::Arm9, addr, v, 4);
}

/// Load both boot binaries, write the RAM values and set both CPUs' registers.
pub fn direct_boot(sys: &mut System, arm9: &mut Cpu, arm7: &mut Cpu) {
    // All 32K of shared WRAM to the ARM7, so 37F8000h..380FFFFh is one 96K block for an ARM7
    // binary loaded there.
    sys.mem.wramcnt = 3;

    let h = sys.cart.header.clone();
    let rom = std::mem::take(&mut sys.cart.rom);

    // ARM9 binary, through the ARM9's map (main RAM; the header limits it to 2000000h..23BFE00h).
    for i in 0..h.arm9.size {
        let b = rom[(h.arm9.rom_offset + i) as usize];
        sys.write(Who::Arm9, h.arm9.ram_addr.wrapping_add(i), b as u32, 1);
    }
    // Secure area: the BIOS destroys a verified ID, or the first 2K when the ID does not match.
    match sys.cart.secure {
        SecureArea::Decrypted => {
            put32(sys, h.arm9.ram_addr, SECURE_ID_DESTROYED);
            put32(sys, h.arm9.ram_addr + 4, SECURE_ID_DESTROYED);
        }
        SecureArea::Blank => {
            let len = 0x800.min(h.arm9.size) & !3;
            for i in (0..len).step_by(4) {
                put32(sys, h.arm9.ram_addr + i, SECURE_ID_DESTROYED);
            }
        }
        SecureArea::None | SecureArea::DecryptedDestroyed | SecureArea::Homebrew | SecureArea::Encrypted => {}
    }
    // ARM7 binary, through the ARM7's map (main RAM or 37F8000h..3807E00h).
    for i in 0..h.arm7.size {
        let b = rom[(h.arm7.rom_offset + i) as usize];
        sys.write(Who::Arm7, h.arm7.ram_addr.wrapping_add(i), b as u32, 1);
    }

    // Cart header copy.
    for i in 0..HEADER_RAM_LEN as u32 {
        put8(sys, 0x027F_FE00 + i, rom[i as usize]);
    }
    sys.cart.rom = rom;

    // Values from the BIOS boot code.
    let chip = sys.cart.chip_id;
    for base in [0x027F_F800u32, 0x027F_FC00] {
        put32(sys, base, chip);
        put32(sys, base + 4, chip);
        put16(sys, base + 8, h.header_crc);
        put16(sys, base + 0xA, h.secure_area_crc);
        put16(sys, base + 0xC, (h.header_crc != h.header_crc_calc) as u16);
        put16(sys, base + 0xE, 0);
        put16(sys, base + 0x10, if base == 0x027F_F800 { 0xFFFF } else { 0x5835 });
    }
    put16(sys, 0x027F_F850, 0x5835); // NDS7 BIOS CRC
    put32(sys, 0x027F_F860, h.arm7.ram_addr);
    put32(sys, 0x027F_F868, (firmware::USER_SETTINGS) as u32);
    put32(sys, 0x027F_F880, 7); // message from NDS9 to NDS7
    put32(sys, 0x027F_F884, 6); // NDS7 boot task
    put32(sys, 0x027F_F890, 0xB000_2A22); // boot flags
    put16(sys, 0x027F_FC40, 1); // boot indicator: normal

    // The newest firmware user settings.
    let newest = firmware::newest_user_settings(&sys.firmware);
    for i in 0..USER_SETTINGS_RAM_LEN {
        let b = sys.firmware[newest + i];
        put8(sys, 0x027F_FC80 + i as u32, b);
    }

    sys.io9.postflg = 1;
    sys.io7.postflg = 1;

    // Sound as the firmware boot leaves it (COMPAT "Sound (M6)"): POWCNT2 with the speakers on
    // (GBATEK "DS Power Control": initial setting 1), SOUNDBIAS at its usual 200h. SDK titles
    // never set the bias themselves (no SoundBias SWI, no write to 4000504h), so with 0 their
    // whole output would sit at the bottom of the DAC range.
    sys.io7.set_store16(0x304, 0x0001, 0xFFFF);
    sys.io7.set_store16(0x504, 0x0200, 0xFFFF);

    set_entry_regs(arm9, h.arm9.entry, ARM9_STACKS);
    set_entry_regs(arm7, h.arm7.entry, ARM7_STACKS);
    sys.cycles9 = 0;
    sys.cycles7 = 0;
}

/// r0-r11 zero, r12 = r14 = r15 = entry, System mode with the given stacks, banked LR/SPSR
/// zero. Bit 0 of the entry selects Thumb, as the firmware enters with BX.
fn set_entry_regs(cpu: &mut Cpu, entry: u32, (sp_sys, sp_irq, sp_svc): (u32, u32, u32)) {
    let arch = cpu.arch;
    *cpu = Cpu::with_arch(arch);
    let r = &mut cpu.regs;
    r.set_cpsr(MODE_SVC);
    r.r[13] = sp_svc;
    r.r[14] = 0;
    r.set_spsr(0);
    r.switch_mode(MODE_IRQ);
    r.r[13] = sp_irq;
    r.r[14] = 0;
    r.set_spsr(0);
    r.set_cpsr(MODE_SYS | if entry & 1 != 0 { FLAG_T } else { 0 });
    r.r[13] = sp_sys;
    r.r[12] = entry;
    r.r[14] = entry;
    r.r[15] = entry & !1;
    cpu.flush_pipeline();
}
