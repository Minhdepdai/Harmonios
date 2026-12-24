// ARM64 Objective-C message dispatch thunks for HarmoniosLite (WP3).
// Preserves x0..x8 (argument + indirect struct-return registers) and x30 (LR)
// across `hm_lite_objc_lookup_imp` / `hm_lite_objc_lookup_imp_super`, then
// tail-branches to the resolved IMP via x16 (IP0).
#if defined(__aarch64__)
    .text
    .p2align 2

    .global hm_lite_objc_msgSend
    .global hm_lite_objc_msgSend_stret
    .type hm_lite_objc_msgSend, %function
    .type hm_lite_objc_msgSend_stret, %function
hm_lite_objc_msgSend:
hm_lite_objc_msgSend_stret:
    cbz x0, .Lmsg_nil_fast
    sub sp, sp, #96
    stp x0, x1, [sp, #0]
    stp x2, x3, [sp, #16]
    stp x4, x5, [sp, #32]
    stp x6, x7, [sp, #48]
    stp x8, x30, [sp, #64]

    bl hm_lite_objc_lookup_imp

    cbz x0, .Lmsg_nil_restore
    mov x16, x0
    ldp x0, x1, [sp, #0]
    ldp x2, x3, [sp, #16]
    ldp x4, x5, [sp, #32]
    ldp x6, x7, [sp, #48]
    ldp x8, x30, [sp, #64]
    add sp, sp, #96
    br x16

    .global hm_lite_objc_msgSendSuper
    .global hm_lite_objc_msgSendSuper2
    .type hm_lite_objc_msgSendSuper, %function
    .type hm_lite_objc_msgSendSuper2, %function
hm_lite_objc_msgSendSuper:
hm_lite_objc_msgSendSuper2:
    cbz x0, .Lmsg_nil_fast
    sub sp, sp, #96
    stp x0, x1, [sp, #0]
    stp x2, x3, [sp, #16]
    stp x4, x5, [sp, #32]
    stp x6, x7, [sp, #48]
    stp x8, x30, [sp, #64]

    bl hm_lite_objc_lookup_imp_super

    cbz x0, .Lmsg_nil_restore
    mov x16, x0
    ldp x0, x1, [sp, #0]
    ldp x2, x3, [sp, #16]
    ldp x4, x5, [sp, #32]
    ldp x6, x7, [sp, #48]
    ldp x8, x30, [sp, #64]
    add sp, sp, #96
    ldr x0, [x0]
    br x16

.Lmsg_nil_restore:
    ldp x8, x30, [sp, #64]
    add sp, sp, #96
.Lmsg_nil_fast:
    mov x0, #0
    ret

    .size hm_lite_objc_msgSend, .-hm_lite_objc_msgSend
    .size hm_lite_objc_msgSendSuper, .-hm_lite_objc_msgSendSuper
#endif
    .section .note.GNU-stack,"",@progbits
