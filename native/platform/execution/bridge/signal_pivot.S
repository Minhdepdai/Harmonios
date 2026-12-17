// Userspace entry trampoline targeted by SIGSEGV/SIGBUS signal pivot.
//
// When the signal handler returns via rt_sigreturn:
//   sp = ThreadExecState::StackTopForDepth(depth) (dedicated Interpreter Stack)
//   x0 = &ThreadExecState::frames[depth]          (InterpFrame *)
//   pc = &hm_exec_enter_from_signal
//
// We are now back in normal thread context (normal signal mask, non-altstack,
// Guest SP untouched). Clear FP to terminate unwind chains at the interpreter
// stack boundary and enter C++ `hm_exec_dispatch_entry`.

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
.global HM_ASM_SYM(hm_exec_enter_from_signal)
HM_ASM_TYPE_FUNC(hm_exec_enter_from_signal)
HM_ASM_SYM(hm_exec_enter_from_signal):
    .cfi_startproc
    mov     x29, #0
    mov     x30, #0
    bl      HM_ASM_SYM(hm_exec_dispatch_entry)
    // hm_exec_dispatch_entry must exit via hm_exec_resume_context and never return.
    brk     #0x1
    .cfi_endproc
HM_ASM_SIZE_FUNC(hm_exec_enter_from_signal)

#endif
