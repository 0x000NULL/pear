//! Pear's own self-checking test ROMs (tests/roms, built into PEAR_TESTS_DIR/built): each
//! writes a result block to main RAM, found by its magic.

/// Find `magic` (4-byte aligned) in main RAM and return the u32 words that follow it.
fn result_block(nds: &pear_core::Nds, magic: &[u8; 8], words: usize) -> Option<Vec<u32>> {
    let ram = &nds.sys.mem.main;
    (0..ram.len() - 8 - 4 * words).step_by(4).find(|&o| &ram[o..o + 8] == magic).map(|o| {
        (0..words).map(|i| u32::from_le_bytes(ram[o + 8 + 4 * i..o + 12 + 4 * i].try_into().unwrap())).collect()
    })
}

#[test]
fn swi_rom_passes() {
    let Some(dir) = pear_test::tests_dir() else {
        eprintln!("PEAR_TESTS_DIR unset: skipping");
        return;
    };
    let mut nds = pear_test::open(&dir.join("built/swi.nds")).unwrap_or_else(|e| panic!("{e:#}"));
    for _ in 0..30 {
        nds.run_frame();
    }
    // done, passed, failed, failed_ids[32]
    let r = result_block(&nds, b"PEARSWI1", 35).expect("no PEARSWI1 result block in main RAM");
    let (done, passed, failed) = (r[0], r[1], r[2]);
    let ids: Vec<u32> = r[3..3 + (failed.min(32) as usize)].to_vec();
    assert_eq!(done, 1, "swi.nds did not finish: {r:x?}");
    assert_eq!(failed, 0, "swi.nds: failed test ids {ids:?}");
    assert_eq!(passed, 21);
}

#[test]
fn sysio_rom_sees_rtc_firmware_and_touch() {
    let Some(dir) = pear_test::tests_dir() else {
        eprintln!("PEAR_TESTS_DIR unset: skipping");
        return;
    };
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let script = pear_test::InputScript::load(&root.join("tests/inputs/sysio.toml")).unwrap();
    let mut nds = pear_test::open(&dir.join("built/sysio.nds")).unwrap_or_else(|e| panic!("{e:#}"));
    pear_test::run_with_input(&mut nds, &script, 150, |_, _| {}).unwrap();
    // frames, year, month, day, hour, minute, second, firmware_id, birth_month, birth_day,
    // name_len, name[10], touches, last_px, last_py
    let r = result_block(&nds, b"PEARSIO1", 24).expect("no PEARSIO1 result block in main RAM");
    // RTC: the default clock (2026-01-01 00:00:00) plus the emulated time.
    assert_eq!(&r[1..6], &[2026, 1, 1, 0, 0], "date/hour/minute: {r:?}");
    let secs = 150.0 / pear_core::nds::frame_rate();
    assert!((r[6] as f64 - secs).abs() <= 1.0, "second {} after {secs:.2} s", r[6]);
    // Firmware over SPI: the header ID, and the user settings libnds's ARM7 read at boot.
    assert_eq!(&r[7].to_le_bytes(), b"MACP");
    assert_eq!((r[8], r[9]), (10, 6));
    let name: String = r[11..11 + r[10] as usize].iter().map(|&c| char::from_u32(c).unwrap()).collect();
    assert_eq!(name, "Pear");
    // Touch at pixel (100, 50) for 10 frames. libnds reads it as (101, 51): GBATEK's calibration
    // formula takes the stored screen points as 1-based (and subtracts 1), libnds does not.
    assert_eq!(r[21], 10, "touched frames");
    assert_eq!((r[22], r[23]), (101, 51));
}

#[test]
fn cart_rom_passes() {
    let Some(dir) = pear_test::tests_dir() else {
        eprintln!("PEAR_TESTS_DIR unset: skipping");
        return;
    };
    let mut nds = pear_test::open(&dir.join("built/cart.nds")).unwrap_or_else(|e| panic!("{e:#}"));
    for _ in 0..30 {
        nds.run_frame();
    }
    // done, passed, failed, failed_ids[8], rdsr
    let r = result_block(&nds, b"PEARCRT1", 12).expect("no PEARCRT1 result block in main RAM");
    assert_eq!(r[0], 1, "cart.nds did not finish: {r:x?}");
    assert_eq!(r[2], 0, "cart.nds: failed test ids {:?}", &r[3..3 + r[2].min(8) as usize]);
    assert_eq!(r[1], 8);
}

#[test]
fn capture_rom_passes() {
    let Some(dir) = pear_test::tests_dir() else {
        eprintln!("PEAR_TESTS_DIR unset: skipping");
        return;
    };
    let mut nds = pear_test::open(&dir.join("built/capture.nds")).unwrap_or_else(|e| panic!("{e:#}"));
    for _ in 0..40 {
        nds.run_frame();
    }
    // done, passed, failed, failed_ids[8]
    let r = result_block(&nds, b"PEARCAP1", 11).expect("no PEARCAP1 result block in main RAM");
    assert_eq!(r[0], 1, "capture.nds did not finish: {r:x?}");
    assert_eq!(r[2], 0, "capture.nds: failed test ids {:?}", &r[3..3 + r[2].min(8) as usize]);
    assert_eq!(r[1], 5);
}
