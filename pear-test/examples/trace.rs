//! Print the first N instructions one CPU executes after direct boot.
//!   cargo run --release -p pear-test --example trace -- <rom> [arm9|arm7] [N]

use pear_core::pear_arm::cpu::disasm;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let rom = std::path::PathBuf::from(args.get(1).expect("rom"));
    let arm9 = args.get(2).map_or(true, |s| s != "arm7");
    let n: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(50);
    let mut nds = pear_test::open(&rom)?;
    for _ in 0..n {
        let cpu = if arm9 { &nds.arm9 } else { &nds.arm7 };
        let pc = cpu.regs.r[15];
        let thumb = cpu.regs.thumb();
        let who = if arm9 { pear_core::system::Who::Arm9 } else { pear_core::system::Who::Arm7 };
        let op = nds.sys.read(who, pc & !if thumb { 1 } else { 3 }, if thumb { 2 } else { 4 });
        let text = if thumb { disasm::thumb(op as u16, pc) } else { disasm::arm(op, pc) };
        println!("{pc:08x} {op:08x} {text:<32} {}", cpu.trace_line());
        if arm9 { nds.step9() } else { nds.step7() }
    }
    Ok(())
}
