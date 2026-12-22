#pragma once

#include <cstddef>
#include <cstdint>

#ifdef __cplusplus
extern "C" {
#endif

// Execute a probe command for target pid (0 for global commands: list/rm/log/clear/help).
// Writes UTF-8 output (text or JSON when --json is passed) into out (NUL-terminated).
// Returns 0 on success, non-zero on error/timeout.
int hm_probe_exec(uint32_t pid, const char *cmdline, char *out, size_t out_cap);

// Fast-path check called from guest syscall exit (single relaxed atomic load).
bool hm_probe_has_pending_pid(uint32_t pid);

// Drain queued probe commands for pid on the target guest's thread inside a safe fault guard.
void hm_probe_drain_pid(uint32_t pid);

// Clean up all hooks, queues, and state owned by an exited guest PID.
void hm_probe_cleanup_pid(uint32_t pid);

// Return the monotonic sequence number of the latest ring-buffer log entry.
uint64_t hm_probe_log_seq(void);

#ifdef __cplusplus
}

namespace hm::probe {

inline bool HasPendingProbeForPid(uint32_t pid) noexcept {
    return pid != 0 && hm_probe_has_pending_pid(pid);
}

inline void DrainProbeQueue(uint32_t pid) {
    if (pid != 0) hm_probe_drain_pid(pid);
}

inline void CleanupProbeForPid(uint32_t pid) {
    if (pid != 0) hm_probe_cleanup_pid(pid);
}

} // namespace hm::probe
#endif
