// Negative fixture: the guest traps on purpose.
//
// `brk #0` is not one of the sites the emulator bridges, so the harness must
// report an unhandled trap and stop. This exists to pin the rule that a run
// never continues past a trap it did not answer: a silently skipped trap would
// turn a guest bug into a harness bug and look like a passing check.
typedef unsigned long long u64;

static long call(long number, u64 a, u64 b, u64 c, u64 d, u64 e, u64 f)
{
    register u64 x0 __asm__("x0") = a;
    register u64 x1 __asm__("x1") = b;
    register u64 x2 __asm__("x2") = c;
    register u64 x3 __asm__("x3") = d;
    register u64 x4 __asm__("x4") = e;
    register u64 x5 __asm__("x5") = f;
    register long x16 __asm__("x16") = number;
    unsigned int failed = 0;
    __asm__ volatile("svc #0x80\n\tcset %w[failed], cs"
        : "+r"(x0), "+r"(x1), [failed] "=r"(failed)
        : "r"(x2), "r"(x3), "r"(x4), "r"(x5), "r"(x16)
        : "memory", "cc");
    return number >= 0 && failed ? -(long)x0 : (long)x0;
}

static const char before[] = "before-unhandled-trap\n";

long guest_main(void)
{
    call(4, 1, (u64)before, sizeof(before) - 1, 0, 0, 0);
    // Deliberate unimplemented trap. The run must stop here with a report,
    // not fall through to the return below.
    __asm__ volatile("brk #0");
    return 0;
}
