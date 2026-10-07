//! Log the gamecard bus traffic (ROM commands, AUXSPI bytes) of a ROM for F frames.
//!   cargo run --release -p pear-test --example cartlog -- <rom> [frames] [max lines]
fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let mut nds = pear_test::open(std::path::Path::new(&args[1]))?;
    let frames: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(300);
    let max: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(400);
    nds.sys.cartbus.log = Some(Vec::new());
    for f in 0..frames {
        let before = nds.sys.cartbus.log.as_ref().map_or(0, |l| l.len());
        nds.run_frame();
        let log = nds.sys.cartbus.log.as_ref().unwrap();
        for line in log[before..].iter().take(max) {
            println!("f{f:4} {line}");
        }
    }
    let b = &nds.sys.cartbus.backup;
    println!("backup: addr_bytes {} size {:#x}", b.addr_bytes, b.data.len());
    Ok(())
}
