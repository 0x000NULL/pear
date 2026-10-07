//! Save states: a state taken mid-run and loaded back (into the same machine, or a freshly
//! booted one) continues exactly as the original run did, frame hash for frame hash. Run over
//! Pear's own ROMs (PEAR_TESTS_DIR) and, when PEAR_ROMS is set, the commercial stand-ins of
//! tests/compat.toml (save chip and cart DMA included).

use pear_core::state::StateError;

/// Save at `at`, run `more` frames and record every frame hash; load the state into the same
/// machine and into a fresh one, and both must replay the same hashes.
fn round_trip(path: &std::path::Path, at: u32, more: u32) {
    let mut a = pear_test::open(path).unwrap();
    for _ in 0..at {
        a.run_frame();
    }
    let state = a.save_state();
    let mut want = Vec::new();
    for _ in 0..more {
        a.run_frame();
        want.push(pear_test::frame_hash(&a));
    }
    a.load_state(&state).unwrap();
    let mut fresh = pear_test::open(path).unwrap();
    fresh.load_state(&state).unwrap();
    for (i, w) in want.iter().enumerate() {
        a.run_frame();
        fresh.run_frame();
        assert_eq!(pear_test::frame_hash(&a), *w, "{}: same machine, frame {}", path.display(), at + 1 + i as u32);
        assert_eq!(pear_test::frame_hash(&fresh), *w, "{}: fresh machine, frame {}", path.display(), at + 1 + i as u32);
    }
    assert_eq!(a.frame_count(), (at + more) as u64);
}

#[test]
fn own_roms_round_trip() {
    let Some(dir) = pear_test::tests_dir() else {
        eprintln!("PEAR_TESTS_DIR unset: skipping");
        return;
    };
    for rom in ["hello", "swi", "sysio", "bg2d", "obj2d", "fx2d", "cart", "capture"] {
        round_trip(&dir.join(format!("built/{rom}.nds")), 25, 30);
    }
}

#[test]
fn stand_ins_round_trip() {
    let Some(dir) = pear_test::roms_dir() else {
        eprintln!("PEAR_ROMS unset: skipping");
        return;
    };
    for file in [
        "Ace Attorney Investigations - Miles Edgeworth (USA).nds",
        "Advance Wars - Days of Ruin (USA) (En,Fr,Es).nds",
        "Akumajou Dracula - Ubawareta Kokuin (Japan).nds",
    ] {
        let p = dir.join(file);
        if p.exists() {
            round_trip(&p, 400, 60);
        }
    }
}

#[test]
fn foreign_and_broken_states_are_refused_untouched() {
    let Some(dir) = pear_test::tests_dir() else {
        eprintln!("PEAR_TESTS_DIR unset: skipping");
        return;
    };
    let mut hello = pear_test::open(&dir.join("built/hello.nds")).unwrap();
    let mut swi = pear_test::open(&dir.join("built/swi.nds")).unwrap();
    for _ in 0..10 {
        hello.run_frame();
        swi.run_frame();
    }
    let before = pear_test::frame_hash(&hello);
    assert_eq!(hello.load_state(&swi.save_state()), Err(StateError::OtherGame));
    assert_eq!(hello.load_state(b"nonsense"), Err(StateError::NotAState));
    let mut s = hello.save_state();
    s[4] = 99;
    assert!(matches!(hello.load_state(&s), Err(StateError::Version { found: 99, .. })));
    let mut s = hello.save_state();
    s.truncate(s.len() / 2);
    assert!(matches!(hello.load_state(&s), Err(StateError::Corrupt(_))));
    assert_eq!(hello.frame_count(), 10, "a refused load changes nothing");
    hello.run_frame();
    let mut again = pear_test::open(&dir.join("built/hello.nds")).unwrap();
    for _ in 0..11 {
        again.run_frame();
    }
    assert_eq!(pear_test::frame_hash(&hello), pear_test::frame_hash(&again));
    assert_ne!(before, 0);
}
