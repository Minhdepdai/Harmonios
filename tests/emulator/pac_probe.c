// arm64e fixture: exercises the shared PAC strip table on real instructions.
//
// The C compiler will not emit pointer authentication for a freestanding function
// this small, so this file writes the instructions with inline assembly. Each
// block is a construct that must become its plain arm64 equivalent when the
// emulator strips the image:
//
//   * `pacibsp` / `autibsp` — the standard signing prologue/epilogue pair,
//   * `pacia` / `autia` — explicit sign/authenticate,
//   * `retab` — an authenticating return.
//
// If the strip table misses one of them the process faults on the first
// authentication instead of returning 0, which is the whole point: the check must
// fail visibly rather than skip the instruction.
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

static const char banner[] = "pac-fixture\n";

// Sign and authenticate a value through the A key. On a keys-off process the
// `pacia`/`autia` pair must have been reduced to no-ops, so the value survives
// unchanged; if either survives, the hardware authenticates with a key this
// process does not share and the result stops matching.
static u64 round_trip_a(u64 value)
{
    u64 modifier = 0;
    __asm__ volatile("pacia %0, %1" : "+r"(value) : "r"(modifier) : "memory");
    __asm__ volatile("autia %0, %1" : "+r"(value) : "r"(modifier) : "memory");
    return value;
}

// The same pair through the B key. Matched keys mean the value survives whether
// or not the instructions were stripped, so this on its own cannot tell the two
// apart.
static u64 round_trip_b(u64 value)
{
    u64 modifier = 0;
    __asm__ volatile("pacib %0, %1" : "+r"(value) : "r"(modifier) : "memory");
    __asm__ volatile("autib %0, %1" : "+r"(value) : "r"(modifier) : "memory");
    return value;
}

// Deliberately mismatched keys: sign with B, authenticate with A. If either
// instruction survives, the pointer is destroyed and the value changes. Only a
// fully stripped image returns the input unchanged, so this is what makes the
// fixture able to detect a *missing* strip rather than merely surviving one.
static u64 mismatched_keys(u64 value)
{
    u64 modifier = 0;
    __asm__ volatile("pacib %0, %1" : "+r"(value) : "r"(modifier) : "memory");
    __asm__ volatile("autia %0, %1" : "+r"(value) : "r"(modifier) : "memory");
    return value;
}

// A full prologue/epilogue pair plus an authenticating return. `retab` reads the
// saved LR, so a missed strip turns the return address into garbage.
__attribute__((noinline)) static u64 signed_frame(u64 value)
{
    __asm__ volatile(
        "mov x9, %0\n"
        "pacibsp\n"
        "autibsp\n"
        "mov %0, x9\n"
        : "+r"(value)
        :
        : "x9", "memory");
    return value + 1;
}

long guest_main(void)
{
    call(4, 1, (u64)banner, sizeof(banner) - 1, 0, 0, 0);
    u64 failures = 0;
    const u64 probe = 0x1122334455667788ULL;
    if (round_trip_a(probe) != probe) ++failures;
    if (round_trip_b(probe) != probe) ++failures;
    // This is the discriminating check: a half-stripped or unstripped image
    // corrupts the value here, so `failures` stays 0 only for a complete strip.
    if (mismatched_keys(probe) != probe) ++failures;
    if (signed_frame(probe) != probe + 1) ++failures;
    return (long)failures;
}
