//! M0 exit on real test ROMs (PEAR_TESTS_DIR): the header parses with a good CRC, the secure
//! area is classified, and direct boot leaves both CPUs at the header's entry points in System
//! mode with GBATEK's boot stacks.

use pear_core::SecureArea;
use pear_core::pear_arm::regs::{MODE_IRQ, MODE_SVC, MODE_SYS};

fn check(rel: &str, secure: SecureArea) {
    let Some(dir) = pear_test::tests_dir() else {
        eprintln!("PEAR_TESTS_DIR unset: skipping {rel}");
        return;
    };
    let path = dir.join(rel);
    let nds = pear_test::open(&path).unwrap_or_else(|e| panic!("{e:#} (run scripts/fetch-tests.ps1)"));
    let h = nds.sys.cart.header.clone();
    assert_eq!(h.header_crc, h.header_crc_calc, "{rel}: header CRC");
    assert_eq!(nds.sys.cart.secure, secure, "{rel}: secure area");
    for (cpu, entry, stacks) in [
        (&nds.arm9, h.arm9.entry, (0x0300_2F7C, 0x0300_3F80, 0x0300_3FC0)),
        (&nds.arm7, h.arm7.entry, (0x0380_FD80, 0x0380_FF80, 0x0380_FFC0)),
    ] {
        let r = &cpu.regs;
        assert_eq!(r.mode(), MODE_SYS, "{rel}");
        assert_eq!(r.r[15], entry & !1, "{rel}: PC at entry");
        assert_eq!(r.thumb(), entry & 1 != 0, "{rel}: state from entry bit 0");
        assert_eq!((r.r[12], r.r[14]), (entry, entry), "{rel}: r12/r14 = entry");
        assert!(r.r[..12].iter().all(|&v| v == 0), "{rel}: r0-r11 zero");
        assert_eq!((r.r[13], r.sp_of(MODE_IRQ), r.sp_of(MODE_SVC)), stacks, "{rel}: stacks");
    }
}

#[test]
fn armwrestler_boots_to_entry() {
    check("armwrestler/armwrestler.nds", SecureArea::DecryptedDestroyed);
}

#[test]
fn rockwrestler_boots_to_entry() {
    check("rockwrestler/rockwrestler.nds", SecureArea::None);
}
