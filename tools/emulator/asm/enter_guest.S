// int64_t hm_emulator_enter_guest(uint64_t entry, uint64_t stack, uint64_t header)
//
// The same contract as hm_enter_guest_stack in native/abi/guest_stack.S: the
// guest owns the stack while it runs and every callee-saved register survives
// the transition. x0 carries the image's mach_header, as the device entry
// contract expects, and the guest result comes back in x0.
    .text
    .p2align 2
    .globl _hm_emulator_enter_guest
_hm_emulator_enter_guest:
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

// uint64_t hm_emulator_enter_guest_regs(uint64_t entry, uint64_t stack, const uint64_t *regs)
// Loads x0..x5 from regs[0..6], switches to stack, calls entry, restores host stack.
    .text
    .p2align 2
    .globl _hm_emulator_enter_guest_regs
_hm_emulator_enter_guest_regs:
    stp x29, x30, [sp, #-32]!
    stp x19, x20, [sp, #16]
    mov x29, sp
    mov x19, sp
    mov x9, x0
    mov x10, x2
    mov sp, x1
    ldp x0, x1, [x10, #0]
    ldp x2, x3, [x10, #16]
    ldp x4, x5, [x10, #32]
    blr x9
    mov sp, x19
    ldp x19, x20, [sp, #16]
    ldp x29, x30, [sp], #32
    ret
