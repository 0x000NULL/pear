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
