// Direct Native Call Bridge for high-frequency TransferKind::AbiFunctionCall.
//
// Signature:
//   extern "C" void hm_exec_call_native(hm::exec::CpuContext *ctx, uint64_t target);
//
// Executes `target` directly on the authentic Guest SP (zero guest-stack
// tampering, full support for Apple varargs, stack arguments, x8 indirect
// struct returns, Swift x20/x21/x22, and full v0..v31 + FPCR/FPSR/NZCV).
//
// Host Interpreter Stack frame pointer is held in AAPCS64 callee-saved x28
// across `blr x16`; ctx->x[28] remains untouched in CpuContext.

#if defined(__aarch64__) || defined(_M_ARM64)

#if defined(__APPLE__)
#define HM_ASM_SYM(name) _##name
#define HM_ASM_TYPE_FUNC(name)
#define HM_ASM_SIZE_FUNC(name)
#else
#define HM_ASM_SYM(name) name
#define HM_ASM_TYPE_FUNC(name) .type name, %function
#define HM_ASM_SIZE_FUNC(name) .size name, .-name
#endif

.text
.p2align 4
.global HM_ASM_SYM(hm_exec_call_native)
HM_ASM_TYPE_FUNC(hm_exec_call_native)
HM_ASM_SYM(hm_exec_call_native):
    .cfi_startproc
    // Allocate 192-byte frame on the Interpreter Stack for host callee-saved
    // registers (x19..x30, d8..d15) + ctx pointer.
    sub     sp, sp, #192
    .cfi_def_cfa_offset 192
    stp     x29, x30, [sp, #0]
    .cfi_offset x29, -192
    .cfi_offset x30, -184
    stp     x19, x20, [sp, #16]
    stp     x21, x22, [sp, #32]
    stp     x23, x24, [sp, #48]
    stp     x25, x26, [sp, #64]
    stp     x27, x28, [sp, #80]
    stp     d8,  d9,  [sp, #96]
    stp     d10, d11, [sp, #112]
    stp     d12, d13, [sp, #128]
    stp     d14, d15, [sp, #144]
    str     x0,       [sp, #160]     // save CpuContext *ctx
#if !defined(__APPLE__)
    str     x18,      [sp, #168]     // save host x18
#endif

    // Anchor Interpreter Stack pointer in AAPCS64 callee-saved x28.
    mov     x28, sp
    mov     x16, x0                  // x16 = ctx
    mov     x17, x1                  // x17 = target_pc

    // Load full guest SIMD/FP state.
    ldp     q0,  q1,  [x16, #0x120]
    ldp     q2,  q3,  [x16, #0x140]
    ldp     q4,  q5,  [x16, #0x160]
    ldp     q6,  q7,  [x16, #0x180]
    ldp     q8,  q9,  [x16, #0x1a0]
    ldp     q10, q11, [x16, #0x1c0]
    ldp     q12, q13, [x16, #0x1e0]
    ldp     q14, q15, [x16, #0x200]
    ldp     q16, q17, [x16, #0x220]
    ldp     q18, q19, [x16, #0x240]
    ldp     q20, q21, [x16, #0x260]
    ldp     q22, q23, [x16, #0x280]
    ldp     q24, q25, [x16, #0x2a0]
    ldp     q26, q27, [x16, #0x2c0]
    ldp     q28, q29, [x16, #0x2e0]
    ldp     q30, q31, [x16, #0x300]

    ldr     w2, [x16, #0x110]        // fpcr
    msr     fpcr, x2
    ldr     w2, [x16, #0x114]        // fpsr
    msr     fpsr, x2

    // Switch to authentic Guest SP and load NZCV.
    ldr     x2, [x16, #0x0f8]
    mov     sp, x2
    ldr     x2, [x16, #0x108]
    msr     nzcv, x2

    // Load guest GPRs (x0..x15, x18..x27, x29). x28 stays host_sp.
    ldp     x0,  x1,  [x16, #0x000]
    ldp     x2,  x3,  [x16, #0x010]
    ldp     x4,  x5,  [x16, #0x020]
    ldp     x6,  x7,  [x16, #0x030]
    ldp     x8,  x9,  [x16, #0x040]
    ldp     x10, x11, [x16, #0x050]
    ldp     x12, x13, [x16, #0x060]
    ldp     x14, x15, [x16, #0x070]
#if !defined(__APPLE__)
    ldr     x18, [x16, #0x090]
#endif
    ldr     x19, [x16, #0x098]
    ldp     x20, x21, [x16, #0x0a0]
    ldp     x22, x23, [x16, #0x0b0]
    ldp     x24, x25, [x16, #0x0c0]
    ldp     x26, x27, [x16, #0x0d0]
    ldr     x29, [x16, #0x0e8]

    // Call native target on Guest SP.
    blr     x17

    // Native function returned; x28 still holds Interpreter Stack pointer.
    ldr     x16, [x28, #160]         // reload CpuContext *ctx

    // Save guest return & modified architectural state back to ctx.
    stp     x0,  x1,  [x16, #0x000]
    stp     x2,  x3,  [x16, #0x010]
    stp     x4,  x5,  [x16, #0x020]
    stp     x6,  x7,  [x16, #0x030]
    stp     x8,  x9,  [x16, #0x040]
    stp     x10, x11, [x16, #0x050]
    stp     x12, x13, [x16, #0x060]
    stp     x14, x15, [x16, #0x070]
#if !defined(__APPLE__)
    str     x18, [x16, #0x090]
#endif
    str     x19, [x16, #0x098]
    stp     x20, x21, [x16, #0x0a0]
    stp     x22, x23, [x16, #0x0b0]
    stp     x24, x25, [x16, #0x0c0]
    stp     x26, x27, [x16, #0x0d0]
    str     x29, [x16, #0x0e8]

    mov     x2, sp
    str     x2, [x16, #0x0f8]        // updated guest sp
    mrs     x2, nzcv
    str     x2, [x16, #0x108]        // updated nzcv
    mrs     x2, fpcr
    str     w2, [x16, #0x110]
    mrs     x2, fpsr
    str     w2, [x16, #0x114]

    stp     q0,  q1,  [x16, #0x120]
    stp     q2,  q3,  [x16, #0x140]
    stp     q4,  q5,  [x16, #0x160]
    stp     q6,  q7,  [x16, #0x180]
    stp     q8,  q9,  [x16, #0x1a0]
    stp     q10, q11, [x16, #0x1c0]
    stp     q12, q13, [x16, #0x1e0]
    stp     q14, q15, [x16, #0x200]
    stp     q16, q17, [x16, #0x220]
    stp     q18, q19, [x16, #0x240]
    stp     q20, q21, [x16, #0x260]
    stp     q22, q23, [x16, #0x280]
    stp     q24, q25, [x16, #0x2a0]
    stp     q26, q27, [x16, #0x2c0]
    stp     q28, q29, [x16, #0x2e0]
    stp     q30, q31, [x16, #0x300]

    // Switch back to Interpreter Stack and restore host callee-saved state.
    mov     sp, x28
#if !defined(__APPLE__)
    ldr     x18,      [sp, #168]
#endif
    ldp     d14, d15, [sp, #144]
    ldp     d12, d13, [sp, #128]
    ldp     d10, d11, [sp, #112]
    ldp     d8,  d9,  [sp, #96]
    ldp     x27, x28, [sp, #80]
    ldp     x25, x26, [sp, #64]
    ldp     x23, x24, [sp, #48]
    ldp     x21, x22, [sp, #32]
    ldp     x19, x20, [sp, #16]
    ldp     x29, x30, [sp, #0]
    add     sp, sp, #192
    .cfi_def_cfa_offset 0
    ret
    .cfi_endproc
HM_ASM_SIZE_FUNC(hm_exec_call_native)

#endif
