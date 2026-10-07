//! M0 exit: direct boot leaves both CPUs at their entry points with the register state GBATEK
//! documents ("register settings at cartridge boot time"), with the RAM values the BIOS and
//! firmware leave, and both CPUs then execute from there.
//!
//! The cartridge images are built here, byte by byte, so the test needs no ROM files.

use pear_core::cart::SecureArea;
use pear_core::crc16::crc16;
use pear_core::firmware::{self, UserSettings};
use pear_core::system::Who;
use pear_core::{CartError, Nds};
use pear_core::pear_arm::regs::{FLAG_T, MODE_IRQ, MODE_SVC, MODE_SYS};

const ARM9_ENTRY: u32 = 0x0200_0000;
const ARM7_ENTRY: u32 = 0x037F_8000;

struct RomSpec {
    gamecode: [u8; 4],
    makercode: [u8; 2],
    unitcode: u8,
    arm9_offset: u32,
    arm9: Vec<u8>,
    arm7_thumb: bool,
    arm7: Vec<u8>,
}

fn words(w: &[u32]) -> Vec<u8> {
    w.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn halves(h: &[u16]) -> Vec<u8> {
    h.iter().flat_map(|x| x.to_le_bytes()).collect()
}

impl RomSpec {
    /// ARM9 (ARM state): `mov r0, #0x11; b .`. ARM7 (Thumb, entry | 1): `movs r0, #0x22; b .`.
    fn hello() -> Self {
        RomSpec {
            gamecode: *b"####",
            makercode: *b"00",
            unitcode: 0,
            arm9_offset: 0x8000,
            arm9: words(&[0xE3A0_0011, 0xEAFF_FFFE]),
            arm7_thumb: true,
            arm7: halves(&[0x2022, 0xE7FE]),
        }
    }

    fn build(&self) -> Vec<u8> {
        let arm7_offset = (self.arm9_offset + self.arm9.len() as u32 + 0xFFF) & !0xFFF;
        let arm7_offset = arm7_offset.max(0x8000);
        let len = (arm7_offset as usize + self.arm7.len() + 0xFFF) & !0xFFF;
        let mut rom = vec![0u8; len];
        rom[0..9].copy_from_slice(b"PEAR TEST");
        rom[0x0C..0x10].copy_from_slice(&self.gamecode);
        rom[0x10..0x12].copy_from_slice(&self.makercode);
        rom[0x12] = self.unitcode;
        rom[0x14] = 0; // 128 KB
        let put = |rom: &mut Vec<u8>, o: usize, v: u32| rom[o..o + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut rom, 0x20, self.arm9_offset);
        put(&mut rom, 0x24, ARM9_ENTRY);
        put(&mut rom, 0x28, ARM9_ENTRY);
        put(&mut rom, 0x2C, self.arm9.len() as u32);
        put(&mut rom, 0x30, arm7_offset);
        put(&mut rom, 0x34, ARM7_ENTRY | self.arm7_thumb as u32);
        put(&mut rom, 0x38, ARM7_ENTRY);
        put(&mut rom, 0x3C, self.arm7.len() as u32);
        put(&mut rom, 0x80, len as u32);
        put(&mut rom, 0x84, 0x4000);
        rom[0x15C..0x15E].copy_from_slice(&0xCF56u16.to_le_bytes());
        let a9 = self.arm9_offset as usize;
        rom[a9..a9 + self.arm9.len()].copy_from_slice(&self.arm9);
        rom[arm7_offset as usize..arm7_offset as usize + self.arm7.len()].copy_from_slice(&self.arm7);
        let crc = crc16(0xFFFF, &rom[..0x15E]);
        rom[0x15E..0x160].copy_from_slice(&crc.to_le_bytes());
        rom
    }
}

fn r32(nds: &mut Nds, who: Who, addr: u32) -> u32 {
    nds.sys.read(who, addr, 4)
}

#[test]
fn header_parses_and_crc_checks() {
    let nds = Nds::new(RomSpec::hello().build()).unwrap();
    let h = &nds.sys.cart.header;
    assert_eq!(h.title, "PEAR TEST");
    assert_eq!(h.header_crc, h.header_crc_calc);
    assert_eq!(h.logo_crc, 0xCF56);
    assert_eq!(h.arm9.entry, ARM9_ENTRY);
    assert_eq!(h.arm7.entry, ARM7_ENTRY | 1);
    assert_eq!(nds.sys.cart.secure, SecureArea::None);
}

#[test]
fn both_cpus_at_entry_with_gbatek_register_state() {
    let nds = Nds::new(RomSpec::hello().build()).unwrap();

    let a9 = &nds.arm9.regs;
    assert_eq!(nds.arm9.arch, pear_core::pear_arm::Arch::V5TE);
    assert_eq!(a9.mode(), MODE_SYS);
    assert!(!a9.thumb());
    assert!(a9.r[..12].iter().all(|&r| r == 0), "ARM9 r0-r11 zero");
    assert_eq!((a9.r[12], a9.r[14], a9.r[15]), (ARM9_ENTRY, ARM9_ENTRY, ARM9_ENTRY));
    assert_eq!(a9.r[13], 0x0300_2F7C);
    assert_eq!(a9.sp_of(MODE_IRQ), 0x0300_3F80);
    assert_eq!(a9.sp_of(MODE_SVC), 0x0300_3FC0);
    assert_eq!((a9.lr_of(MODE_IRQ), a9.spsr_of(MODE_IRQ)), (0, 0));
    assert_eq!((a9.lr_of(MODE_SVC), a9.spsr_of(MODE_SVC)), (0, 0));

    let a7 = &nds.arm7.regs;
    assert_eq!(nds.arm7.arch, pear_core::pear_arm::Arch::V4T);
    assert_eq!(a7.mode(), MODE_SYS);
    assert!(a7.thumb(), "entry bit 0 selects Thumb");
    assert_eq!(a7.cpsr & FLAG_T, FLAG_T);
    assert!(a7.r[..12].iter().all(|&r| r == 0), "ARM7 r0-r11 zero");
    assert_eq!((a7.r[12], a7.r[14]), (ARM7_ENTRY | 1, ARM7_ENTRY | 1));
    assert_eq!(a7.r[15], ARM7_ENTRY);
    assert_eq!(a7.r[13], 0x0380_FD80);
    assert_eq!(a7.sp_of(MODE_IRQ), 0x0380_FF80);
    assert_eq!(a7.sp_of(MODE_SVC), 0x0380_FFC0);
    assert_eq!((a7.lr_of(MODE_IRQ), a7.spsr_of(MODE_IRQ)), (0, 0));
}

#[test]
fn both_cpus_execute_from_their_entry_points() {
    let mut nds = Nds::new(RomSpec::hello().build()).unwrap();
    nds.step9();
    assert_eq!(nds.arm9.regs.r[0], 0x11);
    assert_eq!(nds.arm9.regs.r[15], ARM9_ENTRY + 4);
    nds.step7();
    assert_eq!(nds.arm7.regs.r[0], 0x22);
    assert_eq!(nds.arm7.regs.r[15], ARM7_ENTRY + 2);
    // Both then spin on their `b .`.
    for _ in 0..3 {
        nds.run_frame();
    }
    assert_eq!(nds.arm9.regs.r[15], ARM9_ENTRY + 4);
    assert_eq!(nds.arm7.regs.r[15], ARM7_ENTRY + 2);
    assert!(nds.arm9.instr_count > 1000 && nds.arm7.instr_count > 1000);
    // The ARM9 ran twice the ARM7's cycles.
    assert_eq!(nds.sys.cycles9 / 2 / 1000, nds.sys.cycles7 / 1000);
}

#[test]
fn ram_values_left_by_bios_and_firmware() {
    let rom = RomSpec::hello().build();
    let mut nds = Nds::new(rom.clone()).unwrap();
    // Header copy at 27FFE00h (170h bytes), seen identically by both CPUs.
    for i in (0..0x170).step_by(4) {
        let want = u32::from_le_bytes(rom[i..i + 4].try_into().unwrap());
        assert_eq!(r32(&mut nds, Who::Arm9, 0x027F_FE00 + i as u32), want, "header +{i:#x}");
        assert_eq!(r32(&mut nds, Who::Arm7, 0x027F_FE00 + i as u32), want, "header +{i:#x}");
    }
    let chip = nds.sys.cart.chip_id;
    assert_eq!(chip & 0xFF, 0xC2);
    for base in [0x027F_F800, 0x027F_FC00] {
        assert_eq!(r32(&mut nds, Who::Arm9, base), chip);
        assert_eq!(r32(&mut nds, Who::Arm9, base + 4), chip);
        let crcs = r32(&mut nds, Who::Arm9, base + 8);
        assert_eq!(crcs as u16, nds.sys.cart.header.header_crc);
    }
    assert_eq!(nds.sys.read(Who::Arm9, 0x027F_FC40, 2), 1, "boot indicator");
    assert_eq!(nds.sys.read(Who::Arm9, 0x027F_F850, 2), 0x5835);
    // The newest user settings record at 27FFC80h.
    let rec = firmware::user_settings_record(&UserSettings::default());
    for (i, &b) in rec.iter().enumerate() {
        assert_eq!(nds.sys.read(Who::Arm9, 0x027F_FC80 + i as u32, 1), b as u32, "settings +{i:#x}");
    }
    // ARM7 binary in shared WRAM (WRAMCNT 3: all 32K to the ARM7).
    assert_eq!(nds.sys.read(Who::Arm7, ARM7_ENTRY, 2), 0x2022);
    assert_eq!(nds.sys.read(Who::Arm9, 0x0400_0246, 2) >> 8, 3, "WRAMCNT");
    assert_eq!(nds.sys.read(Who::Arm7, 0x0400_0240, 2) >> 8, 3, "WRAMSTAT");
    // POSTFLG = 1 on both.
    assert_eq!(nds.sys.read(Who::Arm9, 0x0400_0300, 1), 1);
    assert_eq!(nds.sys.read(Who::Arm7, 0x0400_0300, 1), 1);
    // Nothing pressed; lid open, pen up.
    assert_eq!(nds.sys.read(Who::Arm9, 0x0400_0130, 2), 0x03FF);
    assert_eq!(nds.sys.read(Who::Arm7, 0x0400_0136, 2), 0x007F);
}

#[test]
fn decrypted_secure_area_id_is_destroyed() {
    let mut spec = RomSpec::hello();
    spec.gamecode = *b"APRE";
    spec.makercode = *b"01";
    spec.arm9_offset = 0x4000;
    let mut code = b"encryObj".to_vec();
    code.extend(words(&[0xE3A0_0011, 0xEAFF_FFFE]));
    spec.arm9 = code;
    let mut nds = Nds::new(spec.build()).unwrap();
    assert_eq!(nds.sys.cart.secure, SecureArea::Decrypted);
    assert_eq!(r32(&mut nds, Who::Arm9, ARM9_ENTRY), 0xE7FF_DEFF);
    assert_eq!(r32(&mut nds, Who::Arm9, ARM9_ENTRY + 4), 0xE7FF_DEFF);
    assert_eq!(r32(&mut nds, Who::Arm9, ARM9_ENTRY + 8), 0xE3A0_0011);
}

#[test]
fn encrypted_secure_area_is_refused() {
    let mut spec = RomSpec::hello();
    spec.gamecode = *b"APRE";
    spec.makercode = *b"01";
    spec.arm9_offset = 0x4000;
    spec.arm9 = (0..0x800u32).map(|i| (i.wrapping_mul(0x9E37_79B9) >> 24) as u8 | 1).collect();
    match Nds::new(spec.build()) {
        Err(CartError::EncryptedSecureArea { gamecode }) => assert_eq!(gamecode, "APRE"),
        Err(e) => panic!("wrong error: {e}"),
        Ok(_) => panic!("an encrypted secure area booted"),
    }
}

#[test]
fn homebrew_code_in_secure_area_range_boots_as_is() {
    let mut spec = RomSpec::hello();
    spec.arm9_offset = 0x4000;
    let mut nds = Nds::new(spec.build()).unwrap();
    assert_eq!(nds.sys.cart.secure, SecureArea::Homebrew);
    nds.step9();
    assert_eq!(nds.arm9.regs.r[0], 0x11);
}

#[test]
fn dsi_only_cart_is_refused() {
    let mut spec = RomSpec::hello();
    spec.unitcode = 3;
    assert!(matches!(Nds::new(spec.build()), Err(CartError::DsiOnly { .. })));
}

#[test]
fn vblank_flag_and_frame_rate() {
    let mut nds = Nds::new(RomSpec::hello().build()).unwrap();
    nds.run_frame();
    // A frame ends at the start of line 0; VCOUNT reads the last line run.
    assert_eq!(nds.sys.vcount, 262);
    assert!((pear_core::nds::frame_rate() - 59.8261).abs() < 0.001);
}

/// The lid (GBATEK "DS Keypad"): EXTKEYIN bit 7 reads 1 while closed; opening raises the ARM7's
/// IF bit 22 ("screens unfolding"), closing does not.
#[test]
fn lid_sets_the_hinge_bit_and_opening_raises_the_unfold_irq() {
    let mut nds = Nds::new(RomSpec::hello().build()).unwrap();
    let ext = |n: &mut Nds| n.sys.io_read16(Who::Arm7, 0x0400_0136);
    assert_eq!(ext(&mut nds) & 0x80, 0, "open at power-on");
    nds.sys.io7.if_ = 0;
    nds.set_lid(true);
    assert_eq!(ext(&mut nds) & 0x80, 0x80);
    assert!(nds.lid_closed());
    assert_eq!(nds.sys.io7.if_ & (1 << 22), 0, "closing raises nothing");
    nds.set_lid(false);
    assert_eq!(ext(&mut nds) & 0x80, 0);
    assert_eq!(nds.sys.io7.if_ & (1 << 22), 1 << 22);
    nds.sys.io7.if_ = 0;
    nds.set_lid(false);
    assert_eq!(nds.sys.io7.if_, 0, "only a closed-to-open edge");
}

/// GXSTAT with no geometry engine yet (GBATEK "DS 3D Status"): commands are taken at once, so
/// the FIFO reads empty and less than half full, the engine idle, the stacks at level 0. Only
/// the IRQ condition (bits 30-31) is writable, and the GXFIFO IRQ (IF bit 21) is level-triggered:
/// requested while its condition holds, again after an acknowledge.
#[test]
fn gxstat_reads_an_idle_engine_and_the_gxfifo_irq_is_level_triggered() {
    let mut nds = Nds::new(RomSpec::hello().build()).unwrap();
    let gx = |n: &mut Nds| r32(n, Who::Arm9, 0x0400_0600);
    assert_eq!(gx(&mut nds), 0x0600_0000, "count 0, less than half full, empty, not busy");
    nds.sys.io9.if_ = 0;
    nds.sys.write(Who::Arm9, 0x0400_0600, 0xFFFF_FFFF, 4);
    assert_eq!(gx(&mut nds), 0xC600_0000, "only the IRQ condition sticks");
    nds.sys.write(Who::Arm9, 0x0400_0600, 0x0000_0000, 4);
    assert_eq!(nds.sys.io9.if_ & (1 << 21), 0, "condition 0: never");
    for cond in [1u32, 2] {
        nds.sys.write(Who::Arm9, 0x0400_0600, cond << 30, 4);
        assert_eq!(nds.sys.io9.if_ & (1 << 21), 1 << 21, "condition {cond} holds at once");
        nds.sys.write(Who::Arm9, 0x0400_0214, 1 << 21, 4);
        assert_eq!(nds.sys.io9.if_ & (1 << 21), 1 << 21, "condition {cond}: requested again after the acknowledge");
    }
    nds.sys.write(Who::Arm9, 0x0400_0600, 0, 4);
    nds.sys.write(Who::Arm9, 0x0400_0214, 1 << 21, 4);
    assert_eq!(nds.sys.io9.if_ & (1 << 21), 0, "condition off: the acknowledge sticks");
}

/// GBATEK "DS Memory Control - Cartridges and Main RAM": with no GBA cartridge the slot's ROM
/// region reads Addr/2 (ORed with FE08h at 10 cycles, FFFFh at 18), its SRAM region FFh; the CPU
/// EXMEMCNT.7 deselects reads zeros. Wifi lives at ARM7 4800000h-480FFFFh, zeros above it.
#[test]
fn an_empty_gba_slot_reads_open_bus_for_its_owner_only() {
    let mut nds = Nds::new(RomSpec::hello().build()).unwrap();
    nds.sys.write(Who::Arm9, 0x0400_0204, 0x0008, 2); // ARM9 owns the slot, ROM 1st access 8 clks
    assert_eq!(r32(&mut nds, Who::Arm9, 0x0812_3454), 0x1A2B_1A2A, "halfwords (addr / 2) & FFFFh");
    assert_eq!(nds.sys.read(Who::Arm9, 0x0800_0002, 2), 1);
    assert_eq!(nds.sys.read(Who::Arm9, 0x0800_0003, 1), 0);
    assert_eq!(nds.sys.read(Who::Arm9, 0x0A00_1234, 1), 0xFF);
    nds.sys.write(Who::Arm9, 0x0400_0204, 0x0000, 2); // 10 clks
    assert_eq!(nds.sys.read(Who::Arm9, 0x0800_0002, 2), 0xFE09);
    nds.sys.write(Who::Arm9, 0x0400_0204, 0x000C, 2); // 18 clks
    assert_eq!(nds.sys.read(Who::Arm9, 0x0800_0002, 2), 0xFFFF);
    assert_eq!(nds.sys.read(Who::Arm7, 0x0800_0002, 2), 0, "the ARM7 is deselected");
    nds.sys.write(Who::Arm9, 0x0400_0204, 0x0080, 2); // the slot to the ARM7
    assert_eq!(nds.sys.read(Who::Arm9, 0x0A00_0000, 1), 0);
    assert_eq!(nds.sys.read(Who::Arm7, 0x0A00_0000, 1), 0xFF);

    assert_eq!(nds.sys.read(Who::Arm7, 0x0480_8000, 2), 0x1440, "W_ID");
    assert_eq!(nds.sys.read(Who::Arm7, 0x0481_0000, 2), 0);
}
