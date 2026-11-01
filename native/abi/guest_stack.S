.text
.p2align 2
.global hm_enter_guest_stack
.hidden hm_enter_guest_stack
.type hm_enter_guest_stack,%function
// int hm_enter_guest_stack(entry, stackPointer, expectedMachHeader)
// A conforming guest callee preserves x19; faults leave through the C++ signal guard.
hm_enter_guest_stack:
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
.size hm_enter_guest_stack, .-hm_enter_guest_stack

.p2align 2
.global hm_enter_apple_dyld
.hidden hm_enter_apple_dyld
.type hm_enter_apple_dyld,%function
// Enter the standalone __dyld_start like a kernel launch. Apple dyld owns
// the later transition and register ABI for its matching cached image.
hm_enter_apple_dyld:
    stp x29, x30, [sp, #-32]!
    stp x19, x20, [sp, #16]
    mov x19, sp
    mov x9, x0
    mov sp, x1
    mov x1, #0
    mov x2, #0
    mov x3, #0
    mov x4, #0
    mov x5, #0
    mov x6, #0
    mov x7, #0
    mov x8, #0
    blr x9
    mov sp, x19
    ldp x19, x20, [sp, #16]
    ldp x29, x30, [sp], #32
    ret
.size hm_enter_apple_dyld, .-hm_enter_apple_dyld

.p2align 2
.global hm_boot_stack_probe_entry
.hidden hm_boot_stack_probe_entry
.type hm_boot_stack_probe_entry,%function
hm_boot_stack_probe_entry:
    ldr x8, [sp]
    cmp x8, x0
    b.ne .Lfail
    ldr x8, [sp, #8]
    cmp x8, #1
    b.ne .Lfail
    ldr x8, [sp, #16]
    ldrb w8, [x8]
    cmp w8, #47
    b.ne .Lfail
    ldr x8, [sp, #24]
    cbnz x8, .Lfail
    ldr x8, [sp, #32]
    ldrb w8, [x8]
    cmp w8, #77
    b.ne .Lfail
    ldr x8, [sp, #40]
    ldrb w8, [x8]
    cmp w8, #77
    b.ne .Lfail
    ldr x8, [sp, #48]
    ldrb w8, [x8]
    cmp w8, #77
    b.ne .Lfail
    ldr x8, [sp, #56]
    cbnz x8, .Lfail
    ldr x8, [sp, #64]
    ldrb w8, [x8]
    cmp w8, #101
    b.ne .Lfail
    ldr x8, [sp, #72]
    ldrb w8, [x8]
    cmp w8, #112
    b.ne .Lfail
    ldr x8, [sp, #80]
    ldrb w8, [x8]
    cmp w8, #112
    b.ne .Lfail
    ldr x8, [sp, #88]
    cbnz x8, .Lfail
    mov w0, #42
    ret
.Lfail:
    mov w0, #-1
    ret
.size hm_boot_stack_probe_entry, .-hm_boot_stack_probe_entry

.p2align 2
.global hm_enter_workqueue_thread
.hidden hm_enter_workqueue_thread
.type hm_enter_workqueue_thread,%function
// void hm_enter_workqueue_thread(entry, stack, pthread, mach_port, unused, workloop_id, upcall_flags, nevents)
// ABI registers for __pthread_wqthread:
// x0 = pthread
// x1 = mach_port
// x2 = stack low address
// x3 = workloop_id pointer
// x4 = upcall_flags
// x5 = nevents
hm_enter_workqueue_thread:
    stp x29, x30, [sp, #-32]!
    stp x19, x20, [sp, #16]
    mov x29, sp
    mov x19, sp

    mov x9, x0   // entry
    mov sp, x1   // stack

    // Prepare arguments for __pthread_wqthread
    mov x0, x2   // pthread
    mov x1, x3   // mach_port
    mov x2, x4   // stack low address
    mov x3, x5   // workloop_id
    mov x4, x6   // upcall_flags
    mov x5, x7   // nevents

    blr x9

    mov sp, x19
    ldp x19, x20, [sp, #16]
    ldp x29, x30, [sp], #32
    ret
.size hm_enter_workqueue_thread, .-hm_enter_workqueue_thread

.p2align 2
.global hm_enter_guest_state
.hidden hm_enter_guest_state
.type hm_enter_guest_state,%function
// void hm_enter_guest_state(const HmDynamicThreadState *state)
// Enter a validated raw ARM_THREAD_STATE64 without retaining host state in
// guest registers. This entry does not return: faults and thread exit leave
// through the C++ signal guard, which restores the native runner context.
hm_enter_guest_state:
    mov x16, x0

    // ARM_THREAD_STATE64 does not carry SIMD state. Start with a defined
    // empty vector/FPS environment instead of leaking the host runner's.
    movi v0.16b, #0
    movi v1.16b, #0
    movi v2.16b, #0
    movi v3.16b, #0
    movi v4.16b, #0
    movi v5.16b, #0
    movi v6.16b, #0
    movi v7.16b, #0
    movi v8.16b, #0
    movi v9.16b, #0
    movi v10.16b, #0
    movi v11.16b, #0
    movi v12.16b, #0
    movi v13.16b, #0
    movi v14.16b, #0
    movi v15.16b, #0
    movi v16.16b, #0
    movi v17.16b, #0
    movi v18.16b, #0
    movi v19.16b, #0
    movi v20.16b, #0
    movi v21.16b, #0
    movi v22.16b, #0
    movi v23.16b, #0
    movi v24.16b, #0
    movi v25.16b, #0
    movi v26.16b, #0
    movi v27.16b, #0
    movi v28.16b, #0
    movi v29.16b, #0
    movi v30.16b, #0
    movi v31.16b, #0
    mov x9, #0
    msr fpcr, x9
    msr fpsr, x9

    ldr w9, [x16, #264]  // cpsr; only user-visible NZCV is restorable here
    msr nzcv, x9
    ldr x17, [x16, #256] // validated raw pc
    ldr x9, [x16, #248]
    mov sp, x9

    ldp x0, x1, [x16, #0]
    ldp x2, x3, [x16, #16]
    ldp x4, x5, [x16, #32]
    ldp x6, x7, [x16, #48]
    ldp x8, x9, [x16, #64]
    ldp x10, x11, [x16, #80]
    ldp x12, x13, [x16, #96]
    ldp x14, x15, [x16, #112]
    ldp x18, x19, [x16, #144]
    ldp x20, x21, [x16, #160]
    ldp x22, x23, [x16, #176]
    ldp x24, x25, [x16, #192]
    ldp x26, x27, [x16, #208]
    ldp x28, x29, [x16, #224]
    ldr x30, [x16, #240]
    mov x9, x17
    ldp x16, x17, [x16, #128]
    br x9
.size hm_enter_guest_state, .-hm_enter_guest_state

.section .note.GNU-stack,"",%progbits
