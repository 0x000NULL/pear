//! Print N instructions one CPU executes, after direct boot or after F frames of an input
//! script.
//!   cargo run --release -p pear-test --example trace -- <rom> [arm9|arm7] [N] [F] [input.toml]

use pear_core::pear_arm::cpu::disasm;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let rom = std::path::PathBuf::from(args.get(1).expect("rom"));
    let arm9 = args.get(2).is_none_or(|s| s != "arm7");
    let n: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(50);
    let skip: u32 = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(0);
    let script = match args.get(5) {
        Some(p) => pear_test::InputScript::load(std::path::Path::new(p))?,
        None => pear_test::InputScript::default(),
    };
    let mut nds = pear_test::open(&rom)?;
    pear_test::run_with_input(&mut nds, &script, skip, |_, _| {})?;
    nds.set_buttons(script.buttons(skip)?);
    println!("halted9={} halted7={} ime9={} ie9={:08x} if9={:08x}", nds.sys.halted9, nds.sys.halted7, nds.sys.io9.ime, nds.sys.io9.ie, nds.sys.io9.if_);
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
