// Full architectural context restore from Interpreter back into Native code.
//
// Signature:
//   [[noreturn]] extern "C" void hm_exec_resume_context(
//       const hm::exec::CpuContext *ctx, uint32_t transferKind);
//
// CpuContext ABI offsets (verified by static_assert in cpu_context.h):
//   0x000..0x0f0 : x[0..30]
//   0x0f8        : sp
//   0x100        : pc
//   0x108        : pstate (NZCV in bits [31:28])
//   0x110        : fpcr (uint32_t)
//   0x114        : fpsr (uint32_t)
//   0x120..0x310 : v[0..31] (32 x 16 bytes)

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
.global HM_ASM_SYM(hm_exec_resume_context)
HM_ASM_TYPE_FUNC(hm_exec_resume_context)
HM_ASM_SYM(hm_exec_resume_context):
    .cfi_startproc
    mov     x16, x0                  // x16 = const CpuContext *ctx
    mov     w17, w1                  // w17 = transferKind

    // 1. Restore SIMD/FP registers v0..v31 and FPCR/FPSR.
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

    // 2. Decide whether ArbitraryBranch (w17 == 1) can use x17 == target_pc
    //    for a zero-clobber branch BEFORE restoring NZCV and guest GPRs.
    mov     w4, #0
    cmp     w17, #1
    b.ne    1f
    ldr     x2, [x16, #0x088]        // ctx->x[17]
    ldr     x3, [x16, #0x100]        // ctx->pc
    cmp     x2, x3
    b.ne    1f
    mov     w4, #1                   // zero-clobber path via br x17
1:
    // 3. Restore Guest SP and NZCV flags (no flag-setting instructions below!).
    ldr     x2, [x16, #0x0f8]        // guest sp
    mov     sp, x2
    ldr     x2, [x16, #0x108]        // pstate
    msr     nzcv, x2

    // 4. Restore x0..x15 and x18..x30.
    //    Stow zero-clobber flag in x17 temporarily (cbnz does NOT touch NZCV).
    mov     x17, x4
    ldp     x0,  x1,  [x16, #0x000]
    ldp     x2,  x3,  [x16, #0x010]
    ldp     x4,  x5,  [x16, #0x020]
    ldp     x6,  x7,  [x16, #0x030]
    ldp     x8,  x9,  [x16, #0x040]
    ldp     x10, x11, [x16, #0x050]
    ldp     x12, x13, [x16, #0x060]
    ldp     x14, x15, [x16, #0x070]
#if !defined(__APPLE__)
    // On Linux/HarmonyOS, x18 holds Harmonios VPM guest TSD; preserve/restore it.
    ldr     x18, [x16, #0x090]
#endif
    ldr     x19, [x16, #0x098]
    ldp     x20, x21, [x16, #0x0a0]
    ldp     x22, x23, [x16, #0x0b0]
    ldp     x24, x25, [x16, #0x0c0]
    ldp     x26, x27, [x16, #0x0d0]
    ldp     x28, x29, [x16, #0x0e0]
    ldr     x30, [x16, #0x0f0]

    // 5. Transfer control to ctx->pc without modifying NZCV.
    cbnz    x17, 2f
    ldr     x17, [x16, #0x088]       // restore x17
    ldr     x16, [x16, #0x100]       // x16 = target_pc (AAPCS64 IP0 scratch)
    br      x16
2:
    ldp     x16, x17, [x16, #0x080]  // restore BOTH x16 and x17 (x17 == target_pc)
    br      x17
    .cfi_endproc
HM_ASM_SIZE_FUNC(hm_exec_resume_context)

#endif
