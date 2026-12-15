// Userspace fast-path syscall entry for AOT-rewritten `svc #0x80` sites in
// libhm_ioscache.so (eliminates kernel SIGTRAP + rt_sigreturn round-trips).
//
// Entry contract from cache_pack.rs common_trampoline:
//   [sp, #0] = original guest x16 (Darwin syscall / Mach trap number)
//   [sp, #8] = site + 4 (return PC immediately after the rewritten svc #0x80)
//   sp + 16  = original guest sp
//   All other guest registers (x0..x15, x18..x30, nzcv, q0..q31, fpcr, fpsr)
//   are untouched.
.text
.p2align 2
.global hm_fast_svc_entry
.hidden hm_fast_svc_entry
.type hm_fast_svc_entry,%function
hm_fast_svc_entry:
    // Frame layout (816 bytes; common_trampoline already pushed 16 bytes {x16, site+4}):
    //   0..247   : HmFastSvcFrame::regs[0..30]
    //   248      : HmFastSvcFrame::sp     (= current_sp + 832)
    //   256      : HmFastSvcFrame::pc     (in: site_pc; out: resume_pc)
    //   264      : HmFastSvcFrame::pstate (nzcv)
    //   272..783 : q0..q31
    //   784      : fpcr
    //   792      : fpsr
    //   816      : saved guest x16 (from common_trampoline)
    //   824      : saved site + 4  (from common_trampoline)
    sub sp, sp, #816
    stp x0, x1, [sp, #0]
    stp x2, x3, [sp, #16]
    stp x4, x5, [sp, #32]
    stp x6, x7, [sp, #48]
    stp x8, x9, [sp, #64]
    stp x10, x11, [sp, #80]
    stp x12, x13, [sp, #96]
    stp x14, x15, [sp, #112]
    ldr x9, [sp, #816]
    ldr x10, [sp, #824]
    stp x9, x10, [sp, #128]
    stp x18, x19, [sp, #144]
    stp x20, x21, [sp, #160]
    stp x22, x23, [sp, #176]
    stp x24, x25, [sp, #192]
    stp x26, x27, [sp, #208]
    stp x28, x29, [sp, #224]
    str x30, [sp, #240]
    add x9, sp, #832
    str x9, [sp, #248]
    sub x9, x10, #4
    str x9, [sp, #256]
    mrs x9, nzcv
    str x9, [sp, #264]
    stp q0, q1, [sp, #272]
    stp q2, q3, [sp, #304]
    stp q4, q5, [sp, #336]
    stp q6, q7, [sp, #368]
    stp q8, q9, [sp, #400]
    stp q10, q11, [sp, #432]
    stp q12, q13, [sp, #464]
    stp q14, q15, [sp, #496]
    stp q16, q17, [sp, #528]
    stp q18, q19, [sp, #560]
    stp q20, q21, [sp, #592]
    stp q22, q23, [sp, #624]
    stp q24, q25, [sp, #656]
    stp q26, q27, [sp, #688]
    stp q28, q29, [sp, #720]
    stp q30, q31, [sp, #752]
    mrs x9, fpcr
    str x9, [sp, #784]
    mrs x9, fpsr
    str x9, [sp, #792]

    mov x0, sp
    bl hm_fast_svc_dispatch

    ldr x9, [sp, #784]
    msr fpcr, x9
    ldr x9, [sp, #792]
    msr fpsr, x9
    ldp q0, q1, [sp, #272]
    ldp q2, q3, [sp, #304]
    ldp q4, q5, [sp, #336]
    ldp q6, q7, [sp, #368]
    ldp q8, q9, [sp, #400]
    ldp q10, q11, [sp, #432]
    ldp q12, q13, [sp, #464]
    ldp q14, q15, [sp, #496]
    ldp q16, q17, [sp, #528]
    ldp q18, q19, [sp, #560]
    ldp q20, q21, [sp, #592]
    ldp q22, q23, [sp, #624]
    ldp q24, q25, [sp, #656]
    ldp q26, q27, [sp, #688]
    ldp q28, q29, [sp, #720]
    ldp q30, q31, [sp, #752]
    ldr x9, [sp, #264]
    msr nzcv, x9
    ldp x0, x1, [sp, #0]
    ldp x2, x3, [sp, #16]
    ldp x4, x5, [sp, #32]
    ldp x6, x7, [sp, #48]
    ldp x8, x9, [sp, #64]
    ldp x10, x11, [sp, #80]
    ldp x12, x13, [sp, #96]
    ldp x14, x15, [sp, #112]
    ldp x18, x19, [sp, #144]
    ldp x20, x21, [sp, #160]
    ldp x22, x23, [sp, #176]
    ldp x24, x25, [sp, #192]
    ldp x26, x27, [sp, #208]
    ldp x28, x29, [sp, #224]
    ldr x30, [sp, #240]
    ldr x16, [sp, #128]
    ldr x17, [sp, #256]
    add sp, sp, #832
    br x17
.size hm_fast_svc_entry, .-hm_fast_svc_entry
.section .note.GNU-stack,"",%progbits
