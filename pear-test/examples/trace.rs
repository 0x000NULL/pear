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
    let s = &nds.sys;
    println!("halted9={} ime9={} ie9={:08x} if9={:08x}", s.halted9, s.io9.ime, s.io9.ie, s.io9.if_);
    println!("halted7={} ime7={} ie7={:08x} if7={:08x}", s.halted7, s.io7.ime, s.io7.ie, s.io7.if_);
    println!("dispstat9={:04x} dispstat7={:04x} vcount={}", s.io9.dispstat, s.io7.dispstat, s.vcount);
    println!("fifo to7={:x?} to9={:x?} cnt={:04x?} read9={:04x} read7={:04x}", s.fifo.to7, s.fifo.to9, s.fifo.cnt, s.fifo.read_cnt(0), s.fifo.read_cnt(1));
    for (w, t) in s.timers.iter().enumerate() {
        let now = if w == 0 { s.cycles9 / 2 } else { s.cycles7 };
        let c: Vec<String> = (0..4).map(|n| format!("{:04x}/{:04x}={:04x}", t.t[n].reload, t.t[n].control, t.counter(n, now))).collect();
        println!("timers{}: {}", if w == 0 { 9 } else { 7 }, c.join(" "));
    }
    let mut traced = 0;
    while traced < n {
        let (halted, io) = if arm9 { (nds.sys.halted9, &nds.sys.io9) } else { (nds.sys.halted7, &nds.sys.io7) };
        if halted {
            if io.ie & io.if_ == 0 {
                // Halted: run the scheduler (untraced; no line events) until an interrupt is pending.
                let t = nds.time;
                nds.run_to(t + 64);
                continue;
            }
            if arm9 { nds.sys.halted9 = false } else { nds.sys.halted7 = false }
        }
        let cpu = if arm9 { &nds.arm9 } else { &nds.arm7 };
        let pc = cpu.regs.r[15];
        let thumb = cpu.regs.thumb();
        let who = if arm9 { pear_core::system::Who::Arm9 } else { pear_core::system::Who::Arm7 };
        let op = nds.sys.read(who, pc & !if thumb { 1 } else { 3 }, if thumb { 2 } else { 4 });
        let text = if thumb { disasm::thumb(op as u16, pc) } else { disasm::arm(op, pc) };
        println!("{pc:08x} {op:08x} {text:<32} {}", cpu.trace_line());
        if arm9 { nds.step9() } else { nds.step7() }
        traced += 1;
    }
    Ok(())
}
