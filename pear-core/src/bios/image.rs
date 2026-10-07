//! The two BIOS ROM images Pear maps at FFFF0000h (ARM9) and 00000000h (ARM7). They are not
//! dumps: a few dozen words of our own code, written from GBATEK's description of what the BIOS
//! does on each exception ("BIOS RAM Usage", "DS Interrupts", "BIOS Halt Functions"). SWIs are
//! serviced in HLE before the CPU would take the SWI vector, so the images hold only:
//! - the exception vectors (Undefined, aborts and FIQ spin with `b .`);
//! - the IRQ dispatcher, which saves r0-r3, r12, lr, calls the user handler from
//!   [DTCM+3FFCh] (ARM9) or [380FFFCh] (ARM7, through its 3FFFFFCh mirror), restores and returns
//!   with `subs pc, lr, #4`;
//! - a return stub for HLE SWIs that call back into the game (decompression callbacks).

/// Offset of the HLE callback return stub in both images.
pub const CALLBACK_STUB: u32 = 0x100;

const B_SELF: u32 = 0xEAFF_FFFE; // b .

/// ARM9 image (mapped at FFFF0000h, 32K window).
pub fn arm9() -> Vec<u8> {
    let mut w = vec![0u32; 0x400];
    w[0] = B_SELF; // 00 reset (unused: direct boot)
    w[1] = B_SELF; // 04 undefined
    w[2] = B_SELF; // 08 SWI (HLE handles every SWI before the vector)
    w[3] = B_SELF; // 0C prefetch abort
    w[4] = B_SELF; // 10 data abort
    w[5] = B_SELF; // 14 reserved
    w[6] = 0xEA00_0001; // 18 IRQ: b 24h
    w[7] = B_SELF; // 1C FIQ
    let irq = [
        0xE92D_500F, // 24: stmfd sp!, {r0-r3, r12, lr}
        0xEE19_0F11, //     mrc p15, 0, r0, c9, c1, 0   ; DTCM region register
        0xE1A0_0620, //     mov r0, r0, lsr #12
        0xE1A0_0600, //     mov r0, r0, lsl #12         ; DTCM base
        0xE280_0901, //     add r0, r0, #4000h          ; DTCM end
        0xE28F_E000, //     add lr, pc, #0              ; return to the ldmfd below
        0xE510_F004, //     ldr pc, [r0, #-4]           ; [DTCM+3FFCh], ARM or Thumb (v5)
        0xE8BD_500F, //     ldmfd sp!, {r0-r3, r12, lr}
        0xE25E_F004, //     subs pc, lr, #4
    ];
    w[9..9 + irq.len()].copy_from_slice(&irq);
    w[(CALLBACK_STUB / 4) as usize] = B_SELF;
    w.into_iter().flat_map(u32::to_le_bytes).collect()
}

/// ARM7 image (mapped at 00000000h, 16K).
pub fn arm7() -> Vec<u8> {
    let mut w = vec![0u32; 0x1000];
    for v in w.iter_mut().take(8) {
        *v = B_SELF;
    }
    w[6] = 0xEA00_0001; // 18 IRQ: b 24h
    let irq = [
        0xE92D_500F, // 24: stmfd sp!, {r0-r3, r12, lr}
        0xE3A0_0301, //     mov r0, #4000000h
        0xE28F_E000, //     add lr, pc, #0
        0xE510_F004, //     ldr pc, [r0, #-4]           ; [3FFFFFCh] = [380FFFCh] (WRAM mirror)
        0xE8BD_500F, //     ldmfd sp!, {r0-r3, r12, lr}
        0xE25E_F004, //     subs pc, lr, #4
    ];
    w[9..9 + irq.len()].copy_from_slice(&irq);
    w[(CALLBACK_STUB / 4) as usize] = B_SELF;
    w.into_iter().flat_map(u32::to_le_bytes).collect()
}
