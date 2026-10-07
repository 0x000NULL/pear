# Compatibility

Every test ROM and title checked, with its result. Each failure states its cause. Goldens live
in `tests/golden.toml` (test ROMs) and `tests/compat.toml` (titles, with xxh3 frame checkpoints);
a golden is pinned only after a person has looked at the PNG.

**Summary (2026-10-06, M0):** direct boot verified on the two test ROMs below and on synthesized
cartridges (`pear-core/tests/boot.rs`); nothing renders yet (no 2D engine until M3).

## Boot

| ROM | Result | Notes |
|---|---|---|
| armwrestler (Atem2069/armwrestler-fixed) | BOOT | header CRC ok, secure area `DecryptedDestroyed` (ID already E7FFDEFFh); both CPUs at entry with GBATEK's state. The ARM9's 2nd instruction is `mcr p15,0,r0,c1,c0,0`, undefined until CP15 lands (M1) |
| rockwrestler (RockPolish) | BOOT | header CRC ok, no secure area; both CPUs at entry. The ARM7 runs its init; the ARM9 traps at its first `mrc p15,0,r0,c1,c0,0` (M1) |

## CPU

| Test | Result | Notes |
|---|---|---|
| Strawberry's ARM7TDMI unit tests (73, carried over) | PASS | ARMv4T behaviour unchanged by the port |
| SingleStepTests ARM7TDMI | not run | harness arrives in M1 |
| armwrestler / rockwrestler goldens | not run | M1 |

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
