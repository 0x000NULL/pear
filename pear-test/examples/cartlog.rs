//! Log the gamecard bus traffic (ROM commands, AUXSPI bytes) of a ROM for F frames.
//!   cargo run --release -p pear-test --example cartlog -- <rom> [frames] [max lines] [input.toml]
fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let mut nds = pear_test::open(std::path::Path::new(&args[1]))?;
    let frames: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(300);
    let max: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(400);
    let script = match args.get(4) {
        Some(p) => pear_test::InputScript::load(std::path::Path::new(p))?,
        None => pear_test::InputScript::default(),
    };
    nds.sys.cartbus.log = Some(Vec::new());
    let mut before = 0;
    pear_test::run_with_input(&mut nds, &script, frames, |f, nds| {
        let log = nds.sys.cartbus.log.as_ref().unwrap();
        for line in log[before..].iter().take(max) {
            println!("f{f:4} {line}");
        }
        before = log.len();
    })?;
    let b = &nds.sys.cartbus.backup;
    println!("backup: addr_bytes {} size {:#x}", b.addr_bytes, b.data.len());
    Ok(())
}
