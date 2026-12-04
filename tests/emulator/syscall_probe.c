// Freestanding arm64 iOS probe for the macOS emulator.
//
// No dyld, no Foundation, no libSystem import surface: every OS operation goes
// through `svc #0x80`, which the emulator bridges to a `brk` and the Rust Darwin
// runtime answers. Keep this file dependency-free so the fixture keeps running
// once Apple frameworks are mapped in later milestones.
typedef unsigned long long u64;
typedef unsigned int u32;

// BSD syscalls report failure through the carry flag; Mach traps return a
// kern_return_t in x0 and leave the flags alone. A single helper must therefore
// only consult carry for the BSD half, which is what libsystem's own wrappers
// do. Reading carry after a Mach trap returns stale guest flags.
static long call(long number, u64 a, u64 b, u64 c, u64 d, u64 e, u64 f)
{
    register u64 x0 __asm__("x0") = a;
    register u64 x1 __asm__("x1") = b;
    register u64 x2 __asm__("x2") = c;
    register u64 x3 __asm__("x3") = d;
    register u64 x4 __asm__("x4") = e;
    register u64 x5 __asm__("x5") = f;
    register long x16 __asm__("x16") = number;
    u32 failed = 0;
    __asm__ volatile("svc #0x80\n\tcset %w[failed], cs"
        : "+r"(x0), "+r"(x1), [failed] "=r"(failed)
        : "r"(x2), "r"(x3), "r"(x4), "r"(x5), "r"(x16)
        : "memory", "cc");
    return number >= 0 && failed ? -(long)x0 : (long)x0;
}

static const char banner[] = "emulator-hello\n";

// Written by the guest and read by the host check. Only the return value and
// the console output are used today; the fields exist so a failing run can be
// explained without recompiling the fixture.
struct Result {
    long pid;
    long uid;
    long written;
    long mono1;
    long mono2;
    long thread_self;
    long clock_ok;
    long tls;
};
static struct Result result;


static void put_hex(unsigned long long value)
{
    static const char hex[] = "0123456789abcdef";
    char digits[16];
    int count = 0;
    do {
        digits[count++] = hex[value & 15];
        value >>= 4;
    } while (value);
    char out[19];
    int at = 0;
    while (count) out[at++] = digits[--count];
    out[at++] = '\n';
    call(4, 1, (u64)out, (u64)at, 0, 0, 0);
}

static const char *label;
static void emit(const char *text)
{
    int at = 0;
    while (text[at]) ++at;
    call(4, 1, (u64)text, (u64)at, 0, 0, 0);
}

static void report(void)
{
    emit("pid="); put_hex((unsigned long long)result.pid);
    emit("uid="); put_hex((unsigned long long)result.uid);
    emit("written="); put_hex((unsigned long long)result.written);
    emit("mono1="); put_hex((unsigned long long)result.mono1);
    emit("mono2="); put_hex((unsigned long long)result.mono2);
    emit("clock_ok="); put_hex((unsigned long long)result.clock_ok);
    emit("thread="); put_hex((unsigned long long)result.thread_self);
    emit("tls="); put_hex((unsigned long long)result.tls);
}

long guest_main(void)
{
    result.pid = call(20, 0, 0, 0, 0, 0, 0);
    result.uid = call(24, 0, 0, 0, 0, 0, 0);
    result.written = call(4, 1, (u64)banner, sizeof(banner) - 1, 0, 0, 0);
    result.mono1 = call(-3, 0, 0, 0, 0, 0, 0);
    for (volatile int spin = 0; spin < 20000; ++spin) {
    }
    result.mono2 = call(-3, 0, 0, 0, 0, 0, 0);
    result.clock_ok = (result.mono2 >= result.mono1 && result.mono1 > 0) ? 1 : 0;
    result.thread_self = call(-27, 0, 0, 0, 0, 0, 0);
    // Read the guest's TLS base through the bridged `mrs` hook; the runtime
    // answers with the TSD block attached to this thread.
    __asm__ volatile("mrs %0, tpidrro_el0" : "=r"(result.tls));
    // Print the observed values so a failing run explains itself; the harness
    // only asserts on the exit code and on the banner it saw.
    report();

    long failures = 0;
    if (result.pid <= 0) ++failures;
    if (result.written != (long)(sizeof(banner) - 1)) ++failures;
    if (!result.clock_ok) ++failures;
    if (result.thread_self == 0) ++failures;
    return failures;
}
