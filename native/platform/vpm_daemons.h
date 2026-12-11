#pragma once
#include <chrono>
#include <cstdint>
#include <string>
#include <vector>

namespace hm::vpm {

struct DaemonSpec {
    std::string label;
    std::vector<std::string> machServices;
    std::string targetSoName;   // e.g. "libhm_target_guest_druid_12345678.so"
    std::string executablePath; // guest Mach-O path on host filesystem
    std::string sysrootPath;
    std::string dataRoot;
    uint64_t activeHandle = 0;
    bool launching = false;
    bool failed = false;
    std::chrono::steady_clock::time_point failedAt {};
};

/// Notify VPM that a headless virtual daemon handle exited/crashed so
/// subsequent on-demand lookups fail fast instead of stalling for 3.5s each.
void hm_vpm_notify_daemon_exited(uint64_t handle);

/// Register an AOT-packaged Apple system daemon or .appex extension with the
/// in-process Virtual Process Model (VPM) manager. Also installs the on-demand
/// MachHub spawner hook so `bootstrap_look_up` automatically starts the daemon
/// thread on first request.
void hm_vpm_register_daemon(
    const std::string &label,
    const std::vector<std::string> &machServices,
    const std::string &targetSoName,
    const std::string &executablePath,
    const std::string &sysrootPath,
    const std::string &dataRoot);

/// Eagerly start a registered daemon by label or Mach service name.
/// Returns the virtual process handle (>0) or 0 on failure.
uint64_t hm_vpm_start_daemon(const std::string &labelOrService, std::string &error);

/// Spawn a virtual process by guest executable path (for Darwin posix_spawn
/// and ExtensionKit .appex hosting).
uint64_t hm_vpm_spawn_executable(const std::string &guestExecPath, std::string &error);

/// Return JSON diagnostics listing all registered virtual daemons and handles.
std::string hm_vpm_list_daemons_json();

/// Load daemon specs from `${filesDir}/vpm-daemons.tsv` (tab-separated:
/// label, comma-separated Mach services, targetSoName, executablePath,
/// sysrootPath, dataRoot). Safe to call repeatedly.
void hm_vpm_load_registry_file(const std::string &filesDir);

} // namespace hm::vpm
