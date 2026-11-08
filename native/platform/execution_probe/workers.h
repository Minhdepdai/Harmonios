#pragma once
#include "internal.h"

#if defined(__aarch64__)
namespace hm::probe {
struct GuestWorkers;
extern std::atomic<GuestWorkers *> g_activeWorkers;
struct GuestWorkers {
    struct Worker {
        uint64_t allocation = 0, workloop = 0;
        uint64_t calls = 0, parks = 0, rootCalls = 0, rootParks = 0, pc = 0, lr = 0, address = 0;
        int signal = 0;
        int64_t syscall = 0;
        bool primaryFault = false;
        std::string diagnostics;
        std::thread host;
        pthread_t tid = 0;
        std::atomic<bool> inGuest {false};
    } workers[4];
    static constexpr uint32_t DynamicSlots = 32;
    std::thread dynamicHost;
    pthread_t dynamicTid = 0;
    std::atomic<bool> dynamicInGuest {false};
    uint64_t dynamicCalls = 0;
    bool dynamicPrimaryFault = false;
    std::string dynamicDiagnostics;
    HmProcess *process;
    const HmCacheImage *cache;
    const uint8_t *app;
    std::atomic<bool> stopping {false};
    std::atomic<bool> timedOut {false};
    std::mutex timerMutex;
    std::condition_variable timerCondition;
    std::atomic<bool> timerDone {false};
    std::thread timer;
    static constexpr size_t Guard = 0x4000, Stack = 512 * 1024, Pthread = 0x8000;
    static constexpr size_t Allocation = 2 * Guard + Stack + Pthread;

    GuestWorkers(HmProcess *p, const HmCacheImage *c, const uint8_t *a);
    bool Stop();
    void Run(Worker &worker, uint64_t id);
    void RunDynamic();
    bool Start();
    std::string Finish();
};
} // namespace hm::probe
#endif
