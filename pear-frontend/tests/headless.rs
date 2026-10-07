//! The headless runner end to end: `pear --headless --frames N --dump-top a.png --dump-bottom
//! b.png rom.nds` exits 0, prints a 16-digit frame hash and writes two 256x192 PNGs.

use std::process::Command;

/// A minimal cartridge: ARM9 `b .` at 2000000h, ARM7 `b .` at 37F8000h, no secure area.
fn tiny_rom() -> Vec<u8> {
    let mut rom = vec![0u8; 0xA000];
    let put = |rom: &mut Vec<u8>, o: usize, v: u32| rom[o..o + 4].copy_from_slice(&v.to_le_bytes());
    rom[0..4].copy_from_slice(b"TINY");
    put(&mut rom, 0x20, 0x8000);
    put(&mut rom, 0x24, 0x0200_0000);
    put(&mut rom, 0x28, 0x0200_0000);
    put(&mut rom, 0x2C, 4);
    put(&mut rom, 0x30, 0x9000);
    put(&mut rom, 0x34, 0x037F_8000);
    put(&mut rom, 0x38, 0x037F_8000);
    put(&mut rom, 0x3C, 4);
    put(&mut rom, 0x8000, 0xEAFF_FFFE);
    put(&mut rom, 0x9000, 0xEAFF_FFFE);
    let crc = pear_core::crc16::crc16(0xFFFF, &rom[..0x15E]);
    rom[0x15E..0x160].copy_from_slice(&crc.to_le_bytes());
    rom
}

fn scratch(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("pear-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn headless_dumps_both_screens() {
    let dir = scratch("headless");
    let rom = dir.join("tiny.nds");
    std::fs::write(&rom, tiny_rom()).unwrap();
    let (top, bottom) = (dir.join("top.png"), dir.join("bottom.png"));
    let out = Command::new(env!("CARGO_BIN_EXE_pear"))
        .args(["--headless", "--frames", "5", "--dump-top"])
        .arg(&top)
        .arg("--dump-bottom")
        .arg(&bottom)
        .arg(&rom)
        .output()
        .unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.trim().len(), 16, "frame hash line: {stdout:?}");
    for p in [&top, &bottom] {
        let dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(p).unwrap()));
        let info = dec.read_info().unwrap();
        assert_eq!((info.info().width, info.info().height), (256, 192));
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn bad_rom_exits_2() {
    let dir = scratch("badrom");
    let rom = dir.join("short.nds");
    std::fs::write(&rom, [0u8; 16]).unwrap();
    let st = Command::new(env!("CARGO_BIN_EXE_pear")).arg("--headless").arg(&rom).status().unwrap();
    assert_eq!(st.code(), Some(2));
    std::fs::remove_dir_all(&dir).ok();
}
