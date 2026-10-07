//! Commercial-title checkpoints (tests/compat.toml): each dump under `PEAR_ROMS` (sha1-checked,
//! read only) runs headless with its input script, and both screens' hashes must match at
//! every shot. Skipped when `PEAR_ROMS` is unset (CI has no dumps). `PEAR_COMPAT_RECORD=1`
//! writes the shots to target/compat/ (never beside the dumps, never committed: game art) and
//! prints their hashes; pin them by hand after review. A shot with `pending` pins a frame known
//! to be incomplete (e.g. "M7: 3D BG0"): it must still match, and a mismatch names the milestone
//! whose exit has to re-review that PNG and re-pin it.
//!
//! `reboot_at = N` powers the console off after frame N and boots it again with the save chip's
//! contents, as the frontend does with a `.sav`: the save-persistence checkpoints (M5). Frame
//! numbers, and the input script's, keep counting across the reboot.
//!
//! `PEAR_COMPAT_ONLY=name` runs that title alone.

use pear_test::{InputScript, Screen};
use std::path::Path;

#[derive(serde::Deserialize)]
struct Compat {
    title: Vec<Title>,
}

#[derive(serde::Deserialize)]
struct Title {
    name: String,
    file: String,
    sha1: String,
    input: Option<String>,
    frames: u32,
    reboot_at: Option<u32>,
    shot: Vec<Shot>,
}

#[derive(serde::Deserialize)]
struct Shot {
    frame: u32,
    name: String,
    top: String,
    bottom: String,
    pending: Option<String>,
}

#[test]
fn compat_titles() {
    let Some(dir) = pear_test::roms_dir() else {
        eprintln!("PEAR_ROMS unset: skipping");
        return;
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let compat: Compat = toml::from_str(&std::fs::read_to_string(root.join("tests/compat.toml")).unwrap()).unwrap();
    let record = std::env::var("PEAR_COMPAT_RECORD").as_deref() == Ok("1");
    let out = root.join("target/compat");
    if record {
        std::fs::create_dir_all(&out).unwrap();
    }
    let mut failures = Vec::new();
    let only = std::env::var("PEAR_COMPAT_ONLY").ok();
    for t in compat.title.iter().filter(|t| only.as_ref().is_none_or(|o| *o == t.name)) {
        let path = dir.join(&t.file);
        if !path.exists() {
            eprintln!("{}: not in PEAR_ROMS, skipping", t.name);
            continue;
        }
        let data = std::fs::read(&path).unwrap();
        let sha1 = sha1_smol::Sha1::from(&data).digest().to_string();
        assert_eq!(sha1, t.sha1, "{}: a different dump ({})", t.name, path.display());
        let script = match &t.input {
            Some(i) => InputScript::load(&root.join("tests/inputs").join(i)).unwrap(),
            None => InputScript::default(),
        };
        let mut nds = pear_test::open(&path).unwrap_or_else(|e| panic!("{e:#}"));
        let mut check = |f: u32, n: &mut pear_core::Nds| {
            for s in t.shot.iter().filter(|s| s.frame == f) {
                for (screen, want, tag) in [(Screen::Top, &s.top, "top"), (Screen::Bottom, &s.bottom, "bottom")] {
                    let got = format!("{:016x}", pear_test::screen_hash(n, screen));
                    if record {
                        pear_test::write_png(n, screen, &out.join(format!("{}-{}-{tag}.png", t.name, s.name))).unwrap();
                        println!("{} {} frame {} {tag}: {got}", t.name, s.name, s.frame);
                    }
                    if &got != want {
                        let note = match &s.pending {
                            Some(p) => format!(" [pending {p}: expected to change; re-review the PNG, then re-pin]"),
                            None => String::new(),
                        };
                        failures.push(format!("{} {} {tag} (frame {}): {got}, want {want}{note}", t.name, s.name, s.frame));
                    }
                }
            }
        };
        let reboot = t.reboot_at.unwrap_or(t.frames).min(t.frames);
        pear_test::run_with_input(&mut nds, &script, reboot, &mut check).unwrap();
        if reboot < t.frames {
            let b = &nds.sys.cartbus.backup;
            assert!(b.size() > 0, "{}: no save chip to keep at the reboot (frame {reboot})", t.name);
            let chip = b.data.clone();
            nds = pear_test::open(&path).unwrap_or_else(|e| panic!("{e:#}"));
            assert!(nds.sys.cartbus.backup.fix(&chip), "{}: a {}-byte chip", t.name, chip.len());
            pear_test::run_with_input_from(&mut nds, &script, reboot, t.frames, &mut check).unwrap();
        }
    }
    assert!(failures.is_empty(), "compat mismatches:\n  {}", failures.join("\n  "));
}
