//! SingleStepTests/ARM7TDMI (v1, `.json.bin` format, see the suite's `transcode_json.py`) against
//! pear-arm in ARMv4T mode: the ARM7's instruction set.
//!
//! By default the first 1000 tests of each file run (CI fetches only that much of each file);
//! `PEAR_SST_FULL=1` runs all 50,000 per file. `PEAR_SST_ONLY=<prefix>` limits the files.
//!
//! Gates: every register in every bank, CPSR, SPSRs, the pipeline, and the bus transactions
//! (kind, size, address, data and N/S access type, in order).
//!
//! Exclusions, decided from the encoding and initial mode alone (`unpredictable`): encodings the
//! ARM ARM calls UNPREDICTABLE (R15 as an operand of MUL/SWP/register shifts, Rn = R15 with
//! writeback, SPSR access in User/System mode, MSR to an invalid mode or changing T, ...). The
//! suite records one model's choice for those. Two cases where GBATEK documents behaviour that the
//! suite contradicts are checked against GBATEK instead: misaligned writes to R15 (forcibly
//! aligned) and Thumb B<cond> with cond 1110 (Undefined). docs/COMPAT.md has the counts.
//!
//! Test model: `R` is the User bank, the other banks are listed separately; R15 is the
//! instruction address + 8 (ARM) / + 4 (Thumb). Opcode fetches return their own address (the
//! halfword for Thumb); data reads return the transaction's data.

use pear_core::pear_arm::regs::{MODE_ABT, MODE_FIQ, MODE_IRQ, MODE_SVC, MODE_UND, MODE_USR};
use pear_core::pear_arm::{Access, Arch, Bus, Cpu, Regs};
use std::path::{Path, PathBuf};

const MAGIC: u32 = 0xD33D_BAE0;

/// Full run at the pinned commit (scripts/sst-pin.txt): tests, UNPREDICTABLE exclusions,
/// misaligned-R15 checks, Thumb Bcc-cond-E checks.
const FULL_COUNTS: (usize, usize, usize, usize) = (2_250_000, 134_081, 26_998, 50_000);

#[derive(Clone, Debug, Default)]
struct State {
    r: [u32; 16],
    fiq: [u32; 7],
    svc: [u32; 2],
    abt: [u32; 2],
    irq: [u32; 2],
    und: [u32; 2],
    cpsr: u32,
    /// fiq, svc, abt, irq, und
    spsr: [u32; 5],
    pipeline: [u32; 2],
    /// Bus access type the next opcode fetch uses (bit 0: sequential).
    access: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Tr {
    kind: u32,
    size: u32,
    addr: u32,
    data: u32,
    access: u32,
}

struct Test {
    initial: State,
    fin: State,
    trs: Vec<Tr>,
    opcode: u32,
    base: u32,
}

fn u32_at(b: &[u8], p: usize) -> Option<u32> {
    b.get(p..p + 4).map(|s| u32::from_le_bytes(s.try_into().unwrap()))
}

fn parse_state(b: &[u8], p: usize) -> Option<(usize, State)> {
    let full = u32_at(b, p)? as usize;
    let v = |i: usize| u32_at(b, p + 8 + 4 * i);
    let mut s = State::default();
    for i in 0..16 {
        s.r[i] = v(i)?;
    }
    for i in 0..7 {
        s.fiq[i] = v(16 + i)?;
    }
    s.svc = [v(23)?, v(24)?];
    s.abt = [v(25)?, v(26)?];
    s.irq = [v(27)?, v(28)?];
    s.und = [v(29)?, v(30)?];
    s.cpsr = v(31)?;
    for i in 0..5 {
        s.spsr[i] = v(32 + i)?;
    }
    s.pipeline = [v(37)?, v(38)?];
    s.access = v(39)?;
    Some((full, s))
}

/// Parse one test at `p`; None when the bytes run out (a range-fetched head of a file).
fn parse_test(b: &[u8], p: usize) -> Option<(usize, Test)> {
    let full = u32_at(b, p)? as usize;
    if b.len() < p + full {
        return None;
    }
    let mut q = p + 4;
    let (sz, initial) = parse_state(b, q)?;
    q += sz;
    let (sz, fin) = parse_state(b, q)?;
    q += sz;
    let tsz = u32_at(b, q)? as usize;
    let n = u32_at(b, q + 8)? as usize;
    let mut trs = Vec::with_capacity(n);
    for i in 0..n {
        let o = q + 12 + 24 * i;
        trs.push(Tr { kind: u32_at(b, o)?, size: u32_at(b, o + 4)?, addr: u32_at(b, o + 8)?, data: u32_at(b, o + 12)?, access: u32_at(b, o + 20)? });
    }
    q += tsz;
    let opcode = u32_at(b, q + 8)?;
    let base = u32_at(b, q + 12)?;
    Some((full, Test { initial, fin, trs, opcode, base }))
}

fn load_regs(s: &State) -> Regs {
    let mut r = Regs::new();
    for (mode, sp_lr, spsr) in [
        (MODE_SVC, s.svc, s.spsr[1]),
        (MODE_ABT, s.abt, s.spsr[2]),
        (MODE_IRQ, s.irq, s.spsr[3]),
        (MODE_UND, s.und, s.spsr[4]),
    ] {
        r.set_cpsr(mode);
        r.r[13] = sp_lr[0];
        r.r[14] = sp_lr[1];
        r.set_spsr(spsr);
    }
    r.set_cpsr(MODE_FIQ);
    r.r[8..15].copy_from_slice(&s.fiq);
    r.set_spsr(s.spsr[0]);
    r.set_cpsr(MODE_USR);
    r.r[..15].copy_from_slice(&s.r[..15]);
    r.set_cpsr(s.cpsr);
    r
}

/// The suite's view of a register file (User bank in `r`).
fn dump_regs(regs: &Regs, r15: u32) -> State {
    let mut r = regs.clone();
    let cpsr = r.cpsr;
    let mut s = State { cpsr, ..Default::default() };
    for (mode, i) in [(MODE_SVC, 1), (MODE_ABT, 2), (MODE_IRQ, 3), (MODE_UND, 4)] {
        r.set_cpsr(mode);
        let pair = [r.r[13], r.r[14]];
        match mode {
            MODE_SVC => s.svc = pair,
            MODE_ABT => s.abt = pair,
            MODE_IRQ => s.irq = pair,
            _ => s.und = pair,
        }
        s.spsr[i] = r.spsr();
    }
    r.set_cpsr(MODE_FIQ);
    s.fiq.copy_from_slice(&r.r[8..15]);
    s.spsr[0] = r.spsr();
    r.set_cpsr(MODE_USR);
    s.r[..15].copy_from_slice(&r.r[..15]);
    s.r[15] = r15;
    s
}

/// Valid ARMv4T modes.
fn valid_mode(m: u32) -> bool {
    matches!(m & 0x1F, 0x10 | 0x11 | 0x12 | 0x13 | 0x17 | 0x1B | 0x1F)
}

/// The rule (from the ARM ARM, ARMv4T) that makes this test's encoding UNPREDICTABLE, if any.
/// Decided from the opcode and the initial mode alone, never from the outcome. The suite records
/// one particular model's choice for these; Pear does not try to reproduce it.
fn unpredictable(t: &Test) -> Option<&'static str> {
    let op = t.opcode;
    let cpsr = t.initial.cpsr;
    let user_or_sys = matches!(cpsr & 0x1F, 0x10 | 0x1F);
    if cpsr & 0x20 != 0 {
        return None; // Thumb: see `documented_thumb`
    }
    if !valid_mode(cpsr) {
        return Some("initial mode invalid");
    }
    let f = |hi: u32, lo: u32| (op >> lo) & ((1 << (hi - lo + 1)) - 1);
    let (rn, rd, rs, rm) = (f(19, 16), f(15, 12), f(11, 8), f(3, 0));
    let cond = op >> 28;
    if cond == 0xF {
        return Some("cond NV");
    }
    let class = f(27, 25);
    match class {
        0b000 if f(7, 4) == 0b1001 => {
            if f(24, 23) == 0 {
                // MUL/MLA: Rd = bits 19-16, Rn = 15-12
                if rn == 15 || rs == 15 || rm == 15 || (op & (1 << 21) != 0 && rd == 15) {
                    return Some("MUL/MLA with R15");
                }
            } else if f(24, 23) == 1 {
                if rn == 15 || rd == 15 || rs == 15 || rm == 15 {
                    return Some("MULL/MLAL with R15");
                }
                if rn == rd {
                    return Some("MULL/MLAL RdHi == RdLo");
                }
            } else if rn == 15 || rd == 15 || rm == 15 {
                return Some("SWP with R15");
            }
        }
        0b000 if f(7, 4) & 0b1001 == 0b1001 => {
            // halfword / signed transfers
            let writeback = op & (1 << 24) == 0 || op & (1 << 21) != 0;
            if writeback && rn == 15 {
                return Some("LDRH/STRH family: Rn = R15 with writeback");
            }
            if op & (1 << 22) == 0 && rm == 15 {
                return Some("LDRH/STRH family: Rm = R15");
            }
            if writeback && rn == rd && op & (1 << 20) != 0 {
                return Some("LDRH family: writeback with Rn == Rd");
            }
        }
        0b000 | 0b001 => {
            let opcode = f(24, 21);
            let s = op & (1 << 20) != 0;
            let psr = (8..=11).contains(&opcode) && !s;
            if psr {
                if class == 0 && f(7, 4) == 1 && opcode == 9 {
                    return None; // BX
                }
                let to_spsr = op & (1 << 22) != 0;
                if opcode & 1 == 0 {
                    // MRS
                    if rd == 15 {
                        return Some("MRS Rd = R15");
                    }
                    if to_spsr && user_or_sys {
                        return Some("MRS SPSR in User/System mode");
                    }
                } else {
                    // MSR
                    if to_spsr && user_or_sys {
                        return Some("MSR SPSR in User/System mode");
                    }
                    let value = if class == 1 { f(7, 0).rotate_right(2 * f(11, 8)) } else { load_regs(&t.initial).r[rm as usize] };
                    // Privileged CPSR control-field write of a mode the ARM7TDMI lacks.
                    if !to_spsr && op & (1 << 16) != 0 && cpsr & 0x1F != 0x10 && !valid_mode(value) {
                        return Some("MSR to an invalid mode");
                    }
                    if !to_spsr && op & (1 << 16) != 0 && cpsr & 0x1F != 0x10 && (value ^ cpsr) & 0x20 != 0 {
                        return Some("MSR changing the T bit");
                    }
                    if class == 0 && rm == 15 {
                        return Some("MSR from R15");
                    }
                }
                return None;
            }
            if class == 0 && op & (1 << 4) != 0 && (rd == 15 || rn == 15 || rs == 15 || rm == 15) {
                return Some("register-shifted operand with R15");
            }
            if s && rd == 15 && user_or_sys {
                return Some("ALU S with Rd = R15 in User/System mode");
            }
        }
        0b010 | 0b011 => {
            let writeback = op & (1 << 24) == 0 || op & (1 << 21) != 0;
            if writeback && rn == 15 {
                return Some("LDR/STR: Rn = R15 with writeback");
            }
            if class == 0b011 && rm == 15 {
                return Some("LDR/STR: Rm = R15");
            }
            if writeback && rn == rd && op & (1 << 20) != 0 {
                return Some("LDR: writeback with Rn == Rd");
            }
        }
        0b100 => {
            if rn == 15 {
                return Some("LDM/STM: Rn = R15");
            }
            let s = op & (1 << 22) != 0;
            let load = op & (1 << 20) != 0;
            let pc = op & (1 << 15) != 0;
            if s && user_or_sys {
                return Some("LDM/STM with S in User/System mode");
            }
            if s && op & (1 << 21) != 0 && !(load && pc) {
                return Some("LDM/STM user-bank transfer with writeback");
            }
        }
        _ => {}
    }
    None
}

struct SstBus<'a> {
    trs: &'a [Tr],
    log: Vec<Tr>,
    cycles: u64,
}

impl SstBus<'_> {
    /// Data for a read: the first matching data-read transaction not yet used.
    fn read(&mut self, kind: u32, size: u32, addr: u32, a: Access) -> u32 {
        self.cycles += 1;
        // The suite's transaction for this access (same kind and address, in order) supplies
        // the data; an opcode fetch with none returns its own address.
        let used = self.log.iter().filter(|t| t.kind == kind && t.addr == addr).count();
        let listed = self.trs.iter().filter(|t| t.kind == kind && t.addr == addr).nth(used).map(|t| t.data);
        let data = match (listed, kind) {
            (Some(d), _) => d,
            (None, 0) => {
                if size == 2 { addr & 0xFFFF } else { addr }
            }
            (None, _) => 0,
        };
        self.log.push(Tr { kind, size, addr, data, access: acc(kind, a) });
        data
    }
    fn write(&mut self, size: u32, addr: u32, data: u32, a: Access) {
        self.cycles += 1;
        self.log.push(Tr { kind: 2, size, addr, data, access: acc(2, a) });
    }
}

fn acc(kind: u32, a: Access) -> u32 {
    (a == Access::S) as u32 | if kind == 0 { 2 } else { 0 }
}

impl Bus for SstBus<'_> {
    fn read8(&mut self, addr: u32, a: Access) -> u8 {
        self.read(1, 1, addr, a) as u8
    }
    fn read16(&mut self, addr: u32, a: Access) -> u16 {
        self.read(1, 2, addr, a) as u16
    }
    fn read32(&mut self, addr: u32, a: Access) -> u32 {
        self.read(1, 4, addr, a)
    }
    fn write8(&mut self, addr: u32, v: u8, a: Access) {
        self.write(1, addr, v as u32, a)
    }
    fn write16(&mut self, addr: u32, v: u16, a: Access) {
        self.write(2, addr, v as u32, a)
    }
    fn write32(&mut self, addr: u32, v: u32, a: Access) {
        self.write(4, addr, v, a)
    }
    fn fetch16(&mut self, addr: u32, a: Access) -> u16 {
        self.read(0, 2, addr, a) as u16
    }
    fn fetch32(&mut self, addr: u32, a: Access) -> u32 {
        self.read(0, 4, addr, a)
    }
    fn idle(&mut self, cycles: u32) {
        self.cycles += cycles as u64;
    }
    fn irq_pending(&self) -> bool {
        false
    }
    fn now(&self) -> u64 {
        self.cycles
    }
}

#[derive(Default)]
struct FileResult {
    ran: usize,
    state_fail: usize,
    bus_fail: usize,
    access_fail: usize,
    /// UNPREDICTABLE encodings (not checked), per rule.
    unpredictable: std::collections::BTreeMap<&'static str, usize>,
    /// Misaligned R15 writes: checked against GBATEK's forced alignment instead.
    misaligned_pc: usize,
    /// Thumb Bcc with cond 1110: checked as the Undefined instruction GBATEK and the ARM ARM name.
    thumb_bcc_undefined: usize,
    first_failure: Option<String>,
    first_access: Option<String>,
    first_bus: Option<String>,
}

enum Outcome {
    /// (state diffs, bus diff, N/S flags equal)
    Checked(Vec<String>, Option<String>, bool),
    /// Only R15 differs, by the low bits the suite keeps; ours is the forcibly aligned value.
    MisalignedPc(Option<String>, bool),
}

fn run_test(t: &Test) -> Outcome {
    let mut cpu = Cpu::with_arch(Arch::V4T);
    cpu.regs = load_regs(&t.initial);
    cpu.regs.r[15] = t.base;
    cpu.pipeline = t.initial.pipeline;
    cpu.next_fetch_seq = true;
    cpu.next_fetch_n = t.initial.access & 1 == 0;
    let mut bus = SstBus { trs: &t.trs, log: Vec::new(), cycles: 0 };
    cpu.step(&mut bus);

    let r15 = cpu.regs.r[15].wrapping_add(if cpu.regs.thumb() { 4 } else { 8 });
    let got = dump_regs(&cpu.regs, r15);
    let want = &t.fin;
    let mut diffs = Vec::new();
    for i in 0..16 {
        if got.r[i] != want.r[i] {
            diffs.push(format!("r{i}={:08X} want {:08X}", got.r[i], want.r[i]));
        }
    }
    let banks = [("fiq", &got.fiq[..], &want.fiq[..]), ("svc", &got.svc[..], &want.svc[..]), ("abt", &got.abt[..], &want.abt[..]), ("irq", &got.irq[..], &want.irq[..]), ("und", &got.und[..], &want.und[..])];
    for (name, g, w) in banks {
        if g != w {
            diffs.push(format!("{name}={g:08X?} want {w:08X?}"));
        }
    }
    if got.cpsr != want.cpsr {
        diffs.push(format!("cpsr={:08X} want {:08X}", got.cpsr, want.cpsr));
    }
    if got.spsr != want.spsr {
        diffs.push(format!("spsr={:08X?} want {:08X?}", got.spsr, want.spsr));
    }
    if cpu.pipeline != want.pipeline {
        diffs.push(format!("pipeline={:08X?} want {:08X?}", cpu.pipeline, want.pipeline));
    }
    let strip = |v: &[Tr]| v.iter().map(|t| (t.kind, t.size, t.addr, t.data)).collect::<Vec<_>>();
    let bus_diff = if strip(&bus.log) != strip(&t.trs) {
        Some(format!("bus {:X?} want {:X?}", strip(&bus.log), strip(&t.trs)))
    } else {
        None
    };
    let access_ok = bus.log.iter().map(|t| t.access).eq(t.trs.iter().map(|t| t.access & 3));
    // GBATEK "Mis-aligned PC/R15": R15 is always forcibly aligned (bit 1-0 in ARM state, bit 0
    // in Thumb state). The suite keeps the written low bits.
    let mask = if cpu.regs.thumb() { !1 } else { !3 };
    if diffs.len() == 1 && got.r[15] != want.r[15] && got.r[15] == want.r[15] & mask {
        return Outcome::MisalignedPc(bus_diff, access_ok);
    }
    Outcome::Checked(diffs, bus_diff, access_ok)
}

/// Thumb B<cond> with cond 1110: GBATEK ("E: Undefined") and the ARM ARM make it an Undefined
/// instruction; the suite branches. Check the documented behaviour: Undefined mode, LR_und = the
/// next instruction, SPSR_und = the old CPSR, ARM state, I set, the refill from vector 04h.
fn check_thumb_bcc_undefined(t: &Test) -> Vec<String> {
    let mut cpu = Cpu::with_arch(Arch::V4T);
    cpu.regs = load_regs(&t.initial);
    cpu.regs.r[15] = t.base;
    cpu.pipeline = t.initial.pipeline;
    cpu.next_fetch_seq = true;
    cpu.next_fetch_n = t.initial.access & 1 == 0;
    let mut bus = SstBus { trs: &[], log: Vec::new(), cycles: 0 };
    cpu.step(&mut bus);
    let r = &cpu.regs;
    let mut d = Vec::new();
    if r.mode() != MODE_UND {
        d.push(format!("mode {:02X}", r.mode()));
    }
    if r.r[14] != t.base.wrapping_add(2) {
        d.push(format!("lr_und {:08X}", r.r[14]));
    }
    if r.spsr() != t.initial.cpsr {
        d.push(format!("spsr_und {:08X}", r.spsr()));
    }
    if r.thumb() || !r.irq_disabled() || r.r[15] != 4 {
        d.push(format!("cpsr {:08X} pc {:08X}", r.cpsr, r.r[15]));
    }
    let fetches: Vec<u32> = bus.log.iter().filter(|x| x.kind == 0).map(|x| x.addr).collect();
    if fetches[1..] != [4, 8] {
        d.push(format!("fetches {fetches:X?}"));
    }
    d
}

fn run_file(path: &Path, limit: usize, full: bool) -> FileResult {
    let b = std::fs::read(path).unwrap();
    assert_eq!(u32_at(&b, 0), Some(MAGIC), "{}: bad magic", path.display());
    let count = u32_at(&b, 4).unwrap() as usize;
    let want = count.min(limit);
    let mut r = FileResult::default();
    let mut p = 8;
    while r.ran < want {
        let Some((sz, t)) = parse_test(&b, p) else { break };
        p += sz;
        r.ran += 1;
        if let Some(rule) = unpredictable(&t) {
            *r.unpredictable.entry(rule).or_default() += 1;
            continue;
        }
        if t.initial.cpsr & 0x20 != 0 && t.opcode & 0xFF00 == 0xDE00 {
            r.thumb_bcc_undefined += 1;
            let d = check_thumb_bcc_undefined(&t);
            if !d.is_empty() {
                r.state_fail += 1;
                r.first_failure.get_or_insert_with(|| format!("#{} op {:04X} (Bcc cond E, documented): {}", r.ran - 1, t.opcode, d.join(", ")));
            }
            continue;
        }
        let (diffs, bus_diff, access_ok) = match run_test(&t) {
            Outcome::Checked(d, b, a) => (d, b, a),
            Outcome::MisalignedPc(b, a) => {
                r.misaligned_pc += 1;
                (Vec::new(), b, a)
            }
        };
        if !diffs.is_empty() {
            r.state_fail += 1;
            if r.first_failure.is_none() {
                r.first_failure = Some(format!("#{} op {:08X} @{:08X}: {}", r.ran - 1, t.opcode, t.base, diffs.join(", ")));
            }
        }
        if let Some(d) = bus_diff {
            r.bus_fail += 1;
            if r.first_bus.is_none() {
                r.first_bus = Some(format!("#{} op {:08X}: {d}", r.ran - 1, t.opcode));
            }
        }
        if !access_ok {
            r.access_fail += 1;
            if r.first_access.is_none() {
                let mut c = Cpu::with_arch(Arch::V4T);
                c.regs = load_regs(&t.initial);
                c.regs.r[15] = t.base;
                c.pipeline = t.initial.pipeline;
                c.next_fetch_seq = true;
                c.next_fetch_n = t.initial.access & 1 == 0;
                let mut bus = SstBus { trs: &t.trs, log: Vec::new(), cycles: 0 };
                c.step(&mut bus);
                r.first_access = Some(format!("op {:08X}: ours {:?} want {:?}", t.opcode,
                    bus.log.iter().map(|x| (x.kind, x.access)).collect::<Vec<_>>(),
                    t.trs.iter().map(|x| (x.kind, x.access)).collect::<Vec<_>>()));
            }
        }
    }
    // A short read (truncated range fetch, damaged file) must not pass silently.
    assert_eq!(
        r.ran,
        want,
        "{}: only {} complete tests (expected {want}{})",
        path.display(),
        r.ran,
        if full { "" } else { "; is the range fetch short?" }
    );
    r
}

/// The full clone (tools/tests/ARM7TDMI/v1) if present, else CI's range-fetched heads
/// (tools/tests/ARM7TDMI-head/v1, scripts/fetch-sst-head.sh).
fn sst_dir(base: &Path, full: bool) -> Option<PathBuf> {
    let clone = base.join("ARM7TDMI").join("v1");
    if clone.is_dir() {
        return Some(clone);
    }
    let head = base.join("ARM7TDMI-head").join("v1");
    if !full && head.is_dir() {
        return Some(head);
    }
    None
}

#[test]
fn singlestep_arm7tdmi() {
    let Some(base) = pear_test::tests_dir() else {
        eprintln!("PEAR_TESTS_DIR unset: skipping");
        return;
    };
    let full = std::env::var("PEAR_SST_FULL").as_deref() == Ok("1");
    let Some(dir) = sst_dir(&base, full) else {
        if std::env::var("PEAR_TESTS_REQUIRED").as_deref() == Ok("1") {
            panic!("ARM7TDMI SingleStepTests missing under {} (scripts/fetch-sst-head.sh or fetch-tests.ps1 -SingleStep)", base.display());
        }
        eprintln!("ARM7TDMI SingleStepTests missing: skipping");
        return;
    };
    let limit = if full { usize::MAX } else { 1000 };
    let only = std::env::var("PEAR_SST_ONLY").ok();
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.to_string_lossy().ends_with(".json.bin"))
        .filter(|p| only.as_ref().is_none_or(|o| p.file_name().unwrap().to_string_lossy().starts_with(o.as_str())))
        .collect();
    files.sort();
    assert!(only.is_some() || files.len() == 45, "expected 45 test files in {}, found {}", dir.display(), files.len());

    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let chunks: Vec<_> = files.chunks(files.len().div_ceil(threads).max(1)).collect();
    let results: Vec<(String, FileResult)> = std::thread::scope(|s| {
        let hs: Vec<_> = chunks
            .iter()
            .map(|chunk| {
                s.spawn(move || {
                    chunk
                        .iter()
                        .map(|p| (p.file_name().unwrap().to_string_lossy().replace(".json.bin", ""), run_file(p, limit, full)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });

    let (mut ran, mut sf, mut bf, mut af, mut mis, mut bcc) = (0, 0, 0, 0, 0, 0);
    let mut unpred: std::collections::BTreeMap<&str, usize> = Default::default();
    let mut failing = Vec::new();
    let mut access_failing = Vec::new();
    for (name, r) in &results {
        ran += r.ran;
        sf += r.state_fail;
        bf += r.bus_fail;
        af += r.access_fail;
        mis += r.misaligned_pc;
        bcc += r.thumb_bcc_undefined;
        for (k, v) in &r.unpredictable {
            *unpred.entry(k).or_default() += v;
        }
        if r.state_fail > 0 || r.bus_fail > 0 || r.access_fail > 0 {
            failing.push(format!(
                "  {name}: state {}/{} bus {}/{}
    {}
    {}",
                r.state_fail,
                r.ran,
                r.bus_fail,
                r.ran,
                r.first_failure.as_deref().unwrap_or("-"),
                r.first_bus.as_deref().unwrap_or("-")
            ));
        }
        if r.access_fail > 0 {
            access_failing.push(format!("{name}({}) {}", r.access_fail, r.first_access.as_deref().unwrap_or("")));
        }
    }
    let excluded: usize = unpred.values().sum();
    let checked = ran - excluded;
    println!(
        "ARM7TDMI SST: {} files, {ran} tests, {excluded} UNPREDICTABLE encodings excluded; of {checked} checked: state {:.3}% ({sf} fail), bus {:.3}% ({bf} fail), N/S flags {:.3}% ({af} differ); {mis} misaligned-R15 and {bcc} Thumb Bcc-cond-E tests checked against GBATEK instead of the suite",
        results.len(),
        100.0 * (checked - sf) as f64 / checked as f64,
        100.0 * (checked - bf) as f64 / checked as f64,
        100.0 * (checked - af) as f64 / checked as f64,
    );
    for (k, v) in &unpred {
        println!("  UNPREDICTABLE {k}: {v}");
    }
    if !access_failing.is_empty() {
        println!("N/S flag differences:
  {}", access_failing.join("
  "));
    }
    assert!(failing.is_empty(), "failures:\n{}", failing.join("\n"));
    if full && only.is_none() {
        // The classifier is static; a change in these counts means it changed.
        assert_eq!((ran, excluded, mis, bcc), FULL_COUNTS, "the exclusion / documented-check counts changed");
    }
}
