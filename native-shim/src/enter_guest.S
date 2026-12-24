// int64_t hm_lite_enter_guest(uint64_t entry, uint64_t stack, uint64_t header)
//
// Ported from upstream Harmonios tools/emulator/asm/enter_guest.S for ELF/OHOS:
// switches SP to the guest stack, passes `header` in x0, invokes `entry` via blr,
// and restores callee-saved registers & host SP on return.
#if defined(__aarch64__)
    .text
    .p2align 2
    .global hm_lite_enter_guest
    .type hm_lite_enter_guest, %function
hm_lite_enter_guest:
    stp x29, x30, [sp, #-32]!
    stp x19, x20, [sp, #16]
    mov x29, sp
    mov x19, sp
    mov x9, x0
    mov x0, x2
    mov sp, x1
    blr x9
    mov sp, x19
    ldp x19, x20, [sp, #16]
    ldp x29, x30, [sp], #32
    ret
    .size hm_lite_enter_guest, .-hm_lite_enter_guest
#endif
    .section .note.GNU-stack,"",@progbits
