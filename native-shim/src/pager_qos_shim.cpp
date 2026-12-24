#include "lite_runtime_shim.h"

#include <dlfcn.h>
#include <errno.h>
#include <sched.h>
#include <sys/mman.h>
#include <unistd.h>

#include <algorithm>
#include <cstdint>
#include <fstream>
#include <mutex>
#include <string>
#include <utility>
#include <vector>

#if defined(__OHOS__) || defined(OHOS_PLATFORM)
#include <hilog/log.h>
#define HM_QOS_LOGI(fmt, ...) \
    OH_LOG_Print(LOG_APP, LOG_INFO, 0xD004C10, "HarmoniosLiteQoS", fmt, ##__VA_ARGS__)
#define HM_QOS_LOGW(fmt, ...) \
    OH_LOG_Print(LOG_APP, LOG_WARN, 0xD004C10, "HarmoniosLiteQoS", fmt, ##__VA_ARGS__)
#else
#include <cstdio>
#define HM_QOS_LOGI(fmt, ...) std::fprintf(stderr, "[HarmoniosLiteQoS][I] " fmt "\n", ##__VA_ARGS__)
#define HM_QOS_LOGW(fmt, ...) std::fprintf(stderr, "[HarmoniosLiteQoS][W] " fmt "\n", ##__VA_ARGS__)
#endif

namespace harmonios_lite {
namespace {

using OhQosSetThreadFn = int (*)(int level);

OhQosSetThreadFn resolve_oh_qos_fn() {
    static std::once_flag once;
    static OhQosSetThreadFn fn = nullptr;
    std::call_once(once, []() {
        const char* candidates[] = {"libqos.so", "libqos.z.so", nullptr};
        for (const char* lib : candidates) {
            void* handle = dlopen(lib, RTLD_NOW | RTLD_LOCAL);
            if (!handle) {
                continue;
            }
            void* sym = dlsym(handle, "OH_QoS_SetThreadQoS");
            if (sym) {
                fn = reinterpret_cast<OhQosSetThreadFn>(sym);
                break;
            }
        }
    });
    return fn;
}

long read_cpu_max_freq_khz(int cpu_id) {
    const std::string path =
        "/sys/devices/system/cpu/cpu" + std::to_string(cpu_id) + "/cpufreq/cpuinfo_max_freq";
    std::ifstream file(path);
    long freq = 0;
    if (file >> freq) {
        return freq;
    }
    return 0;
}

bool pin_current_thread_to_cpus(const std::vector<int>& cpus) {
    if (cpus.empty()) {
        return false;
    }
    cpu_set_t set;
    CPU_ZERO(&set);
    for (int cpu : cpus) {
        if (cpu >= 0 && cpu < CPU_SETSIZE) {
            CPU_SET(cpu, &set);
        }
    }
    return sched_setaffinity(0, sizeof(set), &set) == 0;
}

CpuTopology build_topology() {
    CpuTopology topo;
    long ncpu = sysconf(_SC_NPROCESSORS_CONF);
    if (ncpu <= 0) {
        ncpu = sysconf(_SC_NPROCESSORS_ONLN);
    }
    if (ncpu <= 0) {
        ncpu = 12;
    }
    topo.total_cpus = static_cast<int>(ncpu);

    // Kirin 9000S standard 12-thread layout:
    //   little = [0..3]  (4x Cortex-A510)
    //   perf   = [4..11] (6x Taishan mid [4..9] + 2x Taishan prime [10..11])
    //   prime  = [10..11]
    if (topo.total_cpus == 12) {
        topo.little = {0, 1, 2, 3};
        topo.perf = {4, 5, 6, 7, 8, 9, 10, 11};
        topo.prime = {10, 11};
        topo.is_kirin_9000s = true;
        HM_QOS_LOGI("Detected Kirin 9000S 12-core topology: little=[0..3] perf=[4..11] prime=[10..11]");
        return topo;
    }

    // Generic heterogeneous ARM64 fallback using cpufreq tiers
    std::vector<std::pair<long, int>> freqs;
    freqs.reserve(static_cast<size_t>(topo.total_cpus));
    for (int i = 0; i < topo.total_cpus; ++i) {
        freqs.emplace_back(read_cpu_max_freq_khz(i), i);
    }
    std::sort(freqs.begin(), freqs.end());

    const int little_count = std::max(1, topo.total_cpus / 3);
    const int prime_start = std::max(little_count, topo.total_cpus - 2);
    for (int idx = 0; idx < topo.total_cpus; ++idx) {
        int cpu = freqs[static_cast<size_t>(idx)].second;
        if (idx < little_count) {
            topo.little.push_back(cpu);
        } else {
            topo.perf.push_back(cpu);
            if (idx >= prime_start) {
                topo.prime.push_back(cpu);
            }
        }
    }
    if (topo.perf.empty()) {
        topo.perf = topo.little;
    }
    if (topo.prime.empty()) {
        topo.prime = topo.perf;
    }
    HM_QOS_LOGI("Detected generic %d-core topology: little=%zu perf=%zu prime=%zu",
                topo.total_cpus, topo.little.size(), topo.perf.size(), topo.prime.size());
    return topo;
}

}  // namespace

const CpuTopology& detect_kirin9000s_topology() {
    static const CpuTopology kTopology = build_topology();
    return kTopology;
}

bool set_oh_qos_level(int qos_level) {
    OhQosSetThreadFn fn = resolve_oh_qos_fn();
    if (!fn) {
        return false;
    }
    const int rc = fn(qos_level);
    if (rc != 0) {
        HM_QOS_LOGW("OH_QoS_SetThreadQoS(%d) returned %d", qos_level, rc);
        return false;
    }
    return true;
}

bool apply_thread_qos(ThreadRole role) {
    const CpuTopology& topo = detect_kirin9000s_topology();
    switch (role) {
        case ThreadRole::Render:
        case ThreadRole::Ui:
        case ThreadRole::VSync: {
            // QOS_USER_INTERACTIVE (5) for latency-critical Render / UI / VSync threads
            const bool qos_ok = set_oh_qos_level(5);
            const bool aff_ok = pin_current_thread_to_cpus(topo.perf);
            return qos_ok || aff_ok;
        }
        case ThreadRole::Reclaim: {
            // QOS_BACKGROUND (0) + littleSet [0..3] for background page reclaim
            const bool qos_ok = set_oh_qos_level(0);
            const bool aff_ok = pin_current_thread_to_cpus(topo.little);
            return qos_ok || aff_ok;
        }
    }
    return false;
}

size_t reclaim_clean_pages(void* addr, size_t len) {
    if (!addr || len == 0) {
        return 0;
    }

    // Ensure background reclaim runs at QoS(0) on little cores [0..3]
    apply_thread_qos(ThreadRole::Reclaim);

    const long page_size_raw = sysconf(_SC_PAGESIZE);
    const size_t page_size = (page_size_raw > 0) ? static_cast<size_t>(page_size_raw) : 4096U;

    const uintptr_t start = reinterpret_cast<uintptr_t>(addr);
    const uintptr_t end = start + len;
    const uintptr_t aligned_start = (start + page_size - 1U) & ~(page_size - 1U);
    const uintptr_t aligned_end = end & ~(page_size - 1U);
    if (aligned_end <= aligned_start) {
        return 0;
    }

    const size_t aligned_len = static_cast<size_t>(aligned_end - aligned_start);
    if (madvise(reinterpret_cast<void*>(aligned_start), aligned_len, MADV_DONTNEED) != 0) {
        HM_QOS_LOGW("madvise(MADV_DONTNEED, %zu) failed: errno=%d", aligned_len, errno);
        return 0;
    }
    return aligned_len;
}

}  // namespace harmonios_lite
