# Compatibility

Every test ROM and title checked, with its result. Each failure states its cause. Goldens live
in `tests/golden.toml` (test ROMs) and `tests/compat.toml` (titles, with xxh3 frame checkpoints);
a golden is pinned only after a person has looked at the PNG.

**Summary (2026-10-07, M1):** ARM7TDMI SingleStepTests 100% of 2,115,919 checked (full run);
armwrestler all pages OK (ARM, Thumb, ARMv5TE); rockwrestler ARMv4, all 11 ARMv5 tests and TCM
OK; 26 reviewed screenshot goldens (`tests/golden.toml`). IPC FIFO, DS maths, WRAM/VRAM CNT are
M2; nothing but Engine A's VRAM display renders yet (2D engines in M3).

## Boot

| ROM | Result | Notes |
|---|---|---|
| armwrestler (Atem2069/armwrestler-fixed @ de92073) | BOOT | header CRC ok, secure area `DecryptedDestroyed` (ID already E7FFDEFFh); both CPUs at entry with GBATEK's state |
| rockwrestler (RockPolish @ b0067a0) | BOOT | header CRC ok, no secure area; both CPUs at entry |

## CPU

| Test | Result | Notes |
|---|---|---|
| Strawberry's ARM7TDMI unit tests (73, carried over) | PASS | ARMv4T behaviour unchanged by the port |
| SingleStepTests ARM7TDMI (pinned e3097d8) | PASS | 100% of 2,115,919 checked (full run; CI: 1000 per file), see below |
| armwrestler (DS, ARM9) | PASS | every test OK on all pages: ARM ALU 1-2/misc, LDR/STR 1-2, LDM/STM; Thumb ALU, LDR/STR; ARM V5TE (CLZ, LDRD, MRC, QADD, SMLAxy). The Thumb LDM/STM page has no tests (its `_test2` only draws the title). Screen goldens, input `tests/inputs/armwrestler.toml` |
| rockwrestler ARMv4 (condition codes) | PASS | screen "OK" (a failure draws "FAIL nnn") |
| rockwrestler ARMv5 (CLZ, QADD/QSUB, QDADD/QDSUB, SMULxy, SMLAxy, SMULWy, SMLAWy, SMLALxy, BLX, LDR/POP/LDM r15, LDM/STM) | PASS | 11/11 "OK"; menu shots pin the cursor on the intended test |
| rockwrestler MEMORY > TCM | PASS | "OK" |
| rockwrestler IPC, DS MATH, WRAM CNT, VRAM CNT | not run | M2 (IPC FIFO, DIV/SQRT, WRAM/VRAM banking) |
| pear-arm ARMv5TE unit tests (14) | PASS | `pear-arm/src/cpu/tests/v5.rs`: CLZ, Q*, halfword multiplies, BLX (both forms, ARM and Thumb), LDRD/STRD, PC loads interworking, LDM/STM base rules, empty list, MUL carry, BKPT, cond NV / PLD, MRC/MCR |

### ARM7TDMI SingleStepTests

`pear-test/tests/singlestep.rs`, pear-arm in ARMv4T mode. Checked per test: every register in
every bank, CPSR, the five SPSRs, the pipeline, and every bus transaction in order (kind, size,
address, data, N/S). Full run (`PEAR_SST_FULL=1`): 2,250,000 tests; **2,115,919 checked, 100%**.

Not checked against the suite, by static rules on the encoding and initial mode (the run asserts
the exact counts):
- **134,081 UNPREDICTABLE encodings** (ARM ARM, ARMv4T), which the suite records as its generator
  (NanoBoyAdvance) happens to behave: R15 as an operand of MUL/MLA (10,082), MULL/MLAL (11,445)
  or SWP (8,900), or in a register-shifted ALU operand (15,598); MULL RdHi == RdLo (2,632); Rn =
  R15 with writeback (LDR/STR 4,795, LDRH family 4,797); Rm = R15 (LDR/STR 2,987, LDRH family
  3,024); writeback with Rn == Rd on loads (2,045 + 3,181); LDM/STM with Rn = R15 (3,203), with S
  in User/System mode (8,916), user-bank transfer with writeback (5,532); MRS Rd = R15 (3,157);
  SPSR access in User/System mode (MRS 8,832, MSR 18,996); MSR from R15 (1,980), to an invalid
  mode (7,457) or changing T (987); ALU with S and Rd = R15 in User/System mode (5,535).
- **26,998 misaligned writes to R15**: the suite keeps the written low bits in R15; GBATEK
  ("Mis-aligned PC/R15") says R15 is always forcibly aligned. Pear follows GBATEK, and these tests
  pass on everything else (the harness accepts a difference only in those low bits).
- **50,000 Thumb B<cond> with cond 1110** (`thumb_undefined_bcc`): the suite branches; GBATEK
  ("E: Undefined") and the ARM ARM make it an Undefined instruction. Checked as that: Undefined
  mode, LR_und, SPSR_und, ARM state, I set, refill from 04h.

Either documented behaviour would be settled by a hardware capture; none is known.

## Cartridges

### Secure area

Direct boot cannot decrypt a KEY1-encrypted secure area: the key table comes from the ARM7 BIOS,
which Pear never uses. `pear-core/src/cart/header.rs` classifies the first 2K at the ARM9 ROM
offset (only when that offset is in 4000h..7FFFh; GBATEK "DS Cartridge Secure Area"):

| First 8 bytes / 2K | Class | Boot |
|---|---|---|
| ARM9 offset >= 8000h | None | as is |
| `encryObj` | Decrypted | ID replaced by E7FFDEFFh x2, as the BIOS does |
| E7FFDEFFh x2 | DecryptedDestroyed | as is |
| 2K of zero (devkit) | Blank | 2K replaced by E7FFDEFFh, as the BIOS does on an ID mismatch |
| anything else, homebrew (game code empty or `####`, or maker code 0) | Homebrew | as is (what a flash-cart loader does) |
| anything else | Encrypted | **refused** with a message |

The Homebrew row is a heuristic, not documented hardware behaviour: an unencrypted commercial
cartridge without an ID would be misread as Encrypted (none is known). Commercial dumps whose
secure area is still encrypted are logged in Titles below as they are found.

### DSi

DSi-only cartridges (unit code 03h) are refused. DSi-enhanced cartridges (02h) run in DS mode.

## Titles

None checked yet (`PEAR_ROMS` titles arrive for M3).
