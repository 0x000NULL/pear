//! Test-ROM screenshot goldens (tests/golden.toml): each ROM runs headless with its input
//! script (if any) and the top screen's hash, and the bottom one's where given, must match at
//! every shot. `PEAR_GOLDEN_RECORD=1` writes each shot to target/golden/<rom>-<name>.png and
//! prints the hashes for review; it never edits the file (pin by hand, after looking at the PNG).

use pear_test::{InputScript, Screen};
use std::path::Path;

#[derive(serde::Deserialize)]
struct Golden {
    rom: Vec<Rom>,
}

#[derive(serde::Deserialize)]
struct Rom {
    name: String,
    path: String,
    input: Option<String>,
    frames: u32,
    shot: Vec<Shot>,
}

#[derive(serde::Deserialize)]
struct Shot {
    frame: u32,
    name: String,
    top: String,
    /// Optional: the bottom screen's hash too.
    bottom: Option<String>,
}

#[test]
fn golden_test_roms() {
    let Some(dir) = pear_test::tests_dir() else {
        eprintln!("PEAR_TESTS_DIR unset: skipping");
        return;
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let golden: Golden = toml::from_str(&std::fs::read_to_string(root.join("tests/golden.toml")).unwrap()).unwrap();
    let record = std::env::var("PEAR_GOLDEN_RECORD").as_deref() == Ok("1");
    let out = root.join("target/golden");
    if record {
        std::fs::create_dir_all(&out).unwrap();
    }
    let mut failures = Vec::new();
    let mut checked = 0;
    for rom in &golden.rom {
        let script = match &rom.input {
            Some(i) => InputScript::load(&root.join("tests/inputs").join(i)).unwrap(),
            None => InputScript::default(),
        };
        let mut nds = pear_test::open(&dir.join(&rom.path)).unwrap_or_else(|e| panic!("{e:#}"));
        pear_test::run_with_input(&mut nds, &script, rom.frames, |f, n| {
            for s in rom.shot.iter().filter(|s| s.frame == f) {
                let got = format!("{:016x}", pear_test::screen_hash(n, Screen::Top));
                checked += 1;
                if record {
                    let p = out.join(format!("{}-{}.png", rom.name, s.name));
                    pear_test::write_png(n, Screen::Top, &p).unwrap();
                    println!("{} {} frame {}: {got}", rom.name, s.name, s.frame);
                }
                if got != s.top {
                    failures.push(format!("{} {} (frame {}): {got}, want {}", rom.name, s.name, s.frame, s.top));
                }
                if let Some(want) = &s.bottom {
                    let got = format!("{:016x}", pear_test::screen_hash(n, Screen::Bottom));
                    if record {
                        let p = out.join(format!("{}-{}-bottom.png", rom.name, s.name));
                        pear_test::write_png(n, Screen::Bottom, &p).unwrap();
                        println!("{} {} frame {} bottom: {got}", rom.name, s.name, s.frame);
                    }
                    if &got != want {
                        failures.push(format!("{} {} bottom (frame {}): {got}, want {want}", rom.name, s.name, s.frame));
                    }
                }
            }
        })
        .unwrap();
    }
    println!("goldens: {checked} shots, {} failing", failures.len());
    assert!(failures.is_empty(), "golden mismatches:\n  {}", failures.join("\n  "));
}
