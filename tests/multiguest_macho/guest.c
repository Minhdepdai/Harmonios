// Freestanding arm64 iOS Mach-O guest: no host C++ execution loop or UIKit.
// All OS operations below go through Darwin svc #0x80, bridged before signing.
typedef unsigned long long u64;
typedef unsigned int u32;
struct Config { u64 port, id; const int *phase; const int *finish; };
struct State { u64 identity, ticks[4], exchanges[4], fd, queue, error, syscall, last_time; };
static struct State state;
static unsigned char address[16];
static u64 timer[4], event[4], timeout[2];
static u64 sent[3], received[3];
static long call(long number, u64 a, u64 b, u64 c, u64 d, u64 e, u64 f) {
    register u64 x0 __asm__("x0") = a, x1 __asm__("x1") = b;
    register u64 x2 __asm__("x2") = c, x3 __asm__("x3") = d;
    register u64 x4 __asm__("x4") = e, x5 __asm__("x5") = f;
    register long x16 __asm__("x16") = number;
    u32 failed;
    __asm__ volatile("svc #0x80\n\tcset %w[failed], cs"
        : "+r"(x0), "+r"(x1), [failed] "=r"(failed)
        : "r"(x2), "r"(x3), "r"(x4), "r"(x5), "r"(x16) : "memory", "cc");
    if (number >= 0 && failed) { state.error = x0; state.syscall = number; return -1; }
    return x0;
}
#define PTR(p) ((u64)(p))
struct State *guest_main(const struct Config *config) {
    state.identity = call(20, 0, 0, 0, 0, 0, 0);
    if (state.identity != 100 + config->id) { state.error = 9001; return &state; }
    state.fd = call(97, 2, 1, 0, 0, 0, 0);
    address[0]=16; address[1]=2; address[2]=config->port>>8; address[3]=config->port;
    address[4]=127; address[7]=1;
    if (call(98, state.fd, PTR(address), 16, 0, 0, 0)<0) return &state;
    state.queue = call(362, 0, 0, 0, 0, 0, 0);
    // kevent64: ident=42, EVFILT_TIMER=-7, EV_ADD, interval=5ms, private udata.
    timer[0]=42; timer[1]=0x0001fff9; timer[2]=5; timer[3]=0xa000+config->id;
    if (call(363, state.queue, PTR(timer), 1, 0, 0, 0)<0) return &state;
    timeout[1]=5000000;
    u64 sequence=0;
    for (;;) {
        int phase=__atomic_load_n(config->phase, __ATOMIC_ACQUIRE);
        if (__atomic_load_n(config->finish, __ATOMIC_ACQUIRE) || (config->id==0 && phase==3)) break;
        if (phase<0) continue;
        if (phase>3 || ++sequence>10000) { state.error=9002; break; }
        long n=call(363, state.queue, 0, 0, PTR(event), 1, PTR(timeout));
        if (n<0) break;
        if (n) {
            if (event[0]!=42 || (event[1]&65535)!=65529 || event[3]!=0xa000+config->id) {
                state.error=9003; break;
            }
            state.ticks[phase]+=event[2];
        }
        u64 now=call(-3,0,0,0,0,0,0);
        if (now<state.last_time) { state.error=9004; break; }
        state.last_time=now;
        sent[0]=0xabc000+config->id; sent[1]=sequence; sent[2]=~sequence;
        u64 done=0;
        while (done<24) {
            n=call(4,state.fd,PTR(sent)+done,24-done,0,0,0);
            if (n<=0) { if (!state.error) state.error=9005; return &state; }
            done+=n;
        }
        done=0;
        while (done<24) {
            n=call(3,state.fd,PTR(received)+done,24-done,0,0,0);
            if (n<=0) { if (!state.error) state.error=9006; return &state; }
            done+=n;
        }
        if (sent[0]!=received[0] || sent[1]!=received[1] || sent[2]!=received[2]) { state.error=9007; break; }
        ++state.exchanges[phase];
    }
    call(6,state.queue,0,0,0,0,0); call(6,state.fd,0,0,0,0,0);
    return &state;
}
