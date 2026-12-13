#include "vpm_daemons.h"
#include "guest_registry.h"
#include "target_image.h"
#include "hm_log.h"
#include <chrono>
#include <condition_variable>
#include <deque>
#include <dirent.h>
#include <dlfcn.h>
#include <fstream>
#include <memory>
#include <mutex>
#include <sstream>
#include <sys/stat.h>
#include <thread>
#include <unordered_map>

extern "C" {
using HmOnDemandDaemonSpawnFn = bool (*)(const char *);
using HmOnDemandExecSpawnFn = uint64_t (*)(const char *);
void hm_mach_hub_set_spawner(HmOnDemandDaemonSpawnFn spawner);
void hm_mach_hub_set_exec_spawner(HmOnDemandExecSpawnFn spawner);
void hm_mach_hub_abort_service_activation(const char *serviceName);
}

namespace hm::vpm {
namespace {

struct SpawnRequest {
    bool isExec = false;
    bool fireAndForget = false;
    uint32_t delayMs = 0;
    std::string target;
    std::mutex doneMutex;
    std::condition_variable doneCv;
    bool done = false;
    uint64_t handle = 0;
};

struct Manager {
    std::mutex mutex;
    std::vector<DaemonSpec> daemons;
    std::unordered_map<std::string, size_t> byService;
    std::unordered_map<std::string, size_t> byLabel;
    std::unordered_map<std::string, size_t> byExecutable;
    bool spawnerInstalled = false;
    bool druidPrewarmScheduled = false;

    std::mutex spawnQueueMutex;
    std::condition_variable spawnQueueCv;
    std::deque<std::shared_ptr<SpawnRequest>> spawnQueue;
    bool spawnWorkerStarted = false;
};

Manager &GlobalManager() {
    static auto *mgr = new Manager();
    return *mgr;
}

std::string BasenameOf(const std::string &path) {
    auto slash = path.rfind('/');
    return slash == std::string::npos ? path : path.substr(slash + 1);
}

std::string ExtractJsonStringField(const std::string &json, const std::string &key) {
    const std::string needle = "\"" + key + "\"";
    size_t pos = json.find(needle);
    if (pos == std::string::npos) return {};
    pos = json.find(':', pos + needle.size());
    if (pos == std::string::npos) return {};
    pos = json.find('"', pos + 1);
    if (pos == std::string::npos) return {};
    const size_t end = json.find('"', pos + 1);
    if (end == std::string::npos) return {};
    return json.substr(pos + 1, end - pos - 1);
}

std::vector<std::string> KnownMachServicesForBundleId(const std::string &bundleId) {
    if (bundleId == "com.apple.DragUI.druid") {
        return {
            "com.apple.DragUI.druid.source",
            "com.apple.DragUI.druid.destination",
            "com.apple.DragUI.druid.paste-announcement",
        };
    }
    if (bundleId == "com.apple.pluginkit.pkd") {
        return {"com.apple.pluginkit.pkd"};
    }
    if (bundleId == "com.apple.lsd") {
        return {
            "com.apple.lsd.mapdb",
            "com.apple.lsd.modifydb",
            "com.apple.lsd.extensions",
            "com.apple.lsd.plugin",
            "com.apple.lsd.icons",
            "com.apple.lsd.open",
            "com.apple.lsd.openurl",
            "com.apple.lsd.xpc",
            "com.apple.lsd.installation",
            "com.apple.lsd.diagnostics",
            "com.apple.lsd.advertisingidentifiers",
            "com.apple.lsd.appprotection",
            "com.apple.lsd.personaobserver",
            "com.apple.lsd.rebuild",
        };
    }
    if (bundleId == "com.apple.runningboardd") {
        return {
            "com.apple.runningboard",
            "com.apple.runningboard.resource_notify",
            "com.apple.runningboard.watchdog",
        };
    }
    if (bundleId == "com.apple.chronod") {
        return {
            "com.apple.chronoservices",
            "com.apple.chrono.widgetcenterconnection",
            "com.apple.chrono.controlcenter",
            "com.apple.chrono.accessoryLiveActivities",
            "com.apple.chronod.replicator",
        };
    }
    // Note: Do NOT register com.apple.containermanagerd as a VPM daemon.
    // runtime/src/services/containermanager.rs already provides an instant,
    // full-featured local XPC service for both com.apple.containermanagerd and
    // com.apple.containermanagerd.system (App, App Group, System, and System
    // Group containers). Routing it to the guest containermanagerd binary
    // causes 6.5s XPC timeouts per widget .appex and breaks WeatherDaemon's
    // system/app group container lookups (Foundation+0xa29d0 SIGTRAP).
    return {};
}

void AutoDiscoverInstalledDaemons(const std::string &filesDir) {
    const std::string sysroot = filesDir + "/sysroot";
    const std::string hapsDir = "/data/storage/el2/base/haps";
    DIR *dir = opendir(hapsDir.c_str());
    if (!dir) return;
    while (struct dirent *ent = readdir(dir)) {
        const std::string modName = ent->d_name;
        if (modName.rfind("guest_", 0) != 0) continue;
        const std::string appsDir = hapsDir + "/" + modName + "/files/apps";
        DIR *appDir = opendir(appsDir.c_str());
        if (!appDir) continue;
        while (struct dirent *appEnt = readdir(appDir)) {
            const std::string appName = appEnt->d_name;
            if (appName.empty() || appName[0] == '.') continue;
            const std::string manifestPath = appsDir + "/" + appName + "/manifest.json";
            std::ifstream mf(manifestPath);
            if (!mf) continue;
            std::ostringstream ss;
            ss << mf.rdbuf();
            const std::string content = ss.str();
            const std::string bundleId = ExtractJsonStringField(content, "bundleId");
            const std::string executable = ExtractJsonStringField(content, "executable");
            if (bundleId.empty() || executable.empty()) continue;
            auto services = KnownMachServicesForBundleId(bundleId);
            const bool isWidgetExt =
                (appName.size() > 6 && appName.substr(appName.size() - 6) == ".appex") ||
                (bundleId.size() > 6 && bundleId.substr(bundleId.size() - 6) == "Widget") ||
                (bundleId.size() > 7 && bundleId.substr(bundleId.size() - 7) == ".widget") ||
                (bundleId.size() > 15 && bundleId.substr(bundleId.size() - 15) == "WidgetExtension") ||
                (content.find("com.apple.widgetkit-extension") != std::string::npos);
            if (isWidgetExt) {
                services.push_back("com.harmonios.widgetkit." + bundleId);
            }
            if (services.empty() && !isWidgetExt) continue;
            const std::string execPath = appsDir + "/" + appName + "/" + executable;
            struct stat st {};
            if (stat(execPath.c_str(), &st) != 0) continue;
            const std::string targetSo = "libhm_target_" + modName + ".so";
            const std::string dataRoot = filesDir + "/guest-data/" + bundleId;
            hm_vpm_register_daemon(bundleId, services, targetSo, execPath, sysroot, dataRoot);
        }
        closedir(appDir);
    }
    closedir(dir);
}

uint64_t StartDaemonAtIndexLocked(Manager &mgr, size_t idx, std::unique_lock<std::mutex> &lock, std::string &error) {
    auto &spec = mgr.daemons[idx];
    if (spec.activeHandle != 0) {
        return spec.activeHandle;
    }
    if (spec.launching) {
        return 0;
    }
    if (spec.failed &&
        (std::chrono::steady_clock::now() - spec.failedAt) < std::chrono::seconds(60)) {
        error = "vpm-daemon-cooldown";
        return 0;
    }
    spec.failed = false;
    spec.launching = true;
    const std::string targetSo = spec.targetSoName;
    const std::string execPath = spec.executablePath;
    const std::string sysroot = spec.sysrootPath;
    const std::string dataRoot = spec.dataRoot;
    const std::string label = spec.label;
    lock.unlock();

    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosVPM",
        "Starting virtual daemon label=%{public}s targetSo=%{public}s exec=%{public}s",
        label.c_str(), targetSo.c_str(), execPath.c_str());

    uint64_t handle = 0;
    void *soHandle = dlopen(targetSo.c_str(), RTLD_NOW | RTLD_LOCAL);
    if (!soHandle) {
        const char *dlErr = dlerror();
        error = std::string("vpm-dlopen-failed:") + (dlErr ? dlErr : "unknown");
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosVPM",
            "Failed to dlopen %{public}s: %{public}s", targetSo.c_str(), error.c_str());
    } else {
        using DescribeFn = const HmTargetDescriptor *(*)();
        auto describe = reinterpret_cast<DescribeFn>(dlsym(soHandle, "hm_target_descriptor_v1"));
        const HmTargetDescriptor *desc = describe ? describe() : nullptr;
        if (!desc) {
            error = "vpm-target-descriptor-missing";
            OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosVPM",
                "Missing hm_target_descriptor_v1 in %{public}s", targetSo.c_str());
        } else {
            handle = hm_guest_registry_start_headless(desc, execPath, sysroot, dataRoot, error);
            if (handle != 0) {
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosVPM",
                    "Virtual daemon %{public}s live on handle=%{public}llu",
                    label.c_str(), (unsigned long long)handle);
            } else {
                OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosVPM",
                    "Virtual daemon %{public}s start failed: %{public}s",
                    label.c_str(), error.c_str());
            }
        }
    }

    lock.lock();
    if (idx < mgr.daemons.size()) {
        mgr.daemons[idx].launching = false;
        if (handle != 0) {
            mgr.daemons[idx].activeHandle = handle;
        }
    }
    return handle;
}

void EnsureSpawnWorkerStarted(Manager &mgr) {
    std::lock_guard<std::mutex> qlock(mgr.spawnQueueMutex);
    if (mgr.spawnWorkerStarted) return;
    mgr.spawnWorkerStarted = true;
    // Run dlopen + hm_guest_registry_start_headless on a dedicated host thread
    // with a full host stack, never on a guest's 1 MiB SIGTRAP signal stack.
    std::thread([&mgr]() {
        for (;;) {
            std::shared_ptr<SpawnRequest> req;
            {
                std::unique_lock<std::mutex> lock(mgr.spawnQueueMutex);
                mgr.spawnQueueCv.wait(lock, [&]() { return !mgr.spawnQueue.empty(); });
                req = std::move(mgr.spawnQueue.front());
                mgr.spawnQueue.pop_front();
            }
            if (!req) continue;
            if (req->delayMs > 0) {
                std::this_thread::sleep_for(std::chrono::milliseconds(req->delayMs));
            }
            std::string err;
            const uint64_t handle = req->isExec
                ? hm_vpm_spawn_executable(req->target, err)
                : hm_vpm_start_daemon(req->target, err);
            if (!req->fireAndForget) {
                {
                    std::lock_guard<std::mutex> dl(req->doneMutex);
                    req->handle = handle;
                    req->done = true;
                }
                req->doneCv.notify_all();
            }
        }
    }).detach();
}

uint64_t EnqueueSpawnOnHostThread(const char *target, bool isExec, bool fireAndForget, uint32_t delayMs = 0) {
    if (!target || !target[0]) return 0;
    auto &mgr = GlobalManager();
    EnsureSpawnWorkerStarted(mgr);
    auto req = std::make_shared<SpawnRequest>();
    req->isExec = isExec;
    req->fireAndForget = fireAndForget;
    req->delayMs = delayMs;
    req->target = target;
    {
        std::lock_guard<std::mutex> lock(mgr.spawnQueueMutex);
        mgr.spawnQueue.push_back(req);
    }
    mgr.spawnQueueCv.notify_one();
    if (fireAndForget) return 1;
    std::unique_lock<std::mutex> dl(req->doneMutex);
    req->doneCv.wait_for(dl, std::chrono::seconds(5), [&]() { return req->done; });
    return req->done ? req->handle : 0;
}

bool OnDemandMachServiceSpawner(const char *serviceName) {
    if (!serviceName || !serviceName[0]) return false;
    {
        auto &mgr = GlobalManager();
        std::lock_guard<std::mutex> lock(mgr.mutex);
        auto it = mgr.byService.find(serviceName);
        if (it == mgr.byService.end()) return false;
        const auto &spec = mgr.daemons[it->second];
        if (spec.failed &&
            (std::chrono::steady_clock::now() - spec.failedAt) < std::chrono::seconds(60)) {
            return false;
        }
    }
    return EnqueueSpawnOnHostThread(serviceName, false, false) != 0;
}

uint64_t OnDemandExecSpawner(const char *execPath) {
    if (!execPath || !execPath[0]) return 0;
    return EnqueueSpawnOnHostThread(execPath, true, false);
}

} // namespace

void hm_vpm_notify_daemon_exited(uint64_t handle) {
    if (handle == 0) return;
    std::vector<std::string> servicesToAbort;
    std::string label;
    {
        auto &mgr = GlobalManager();
        std::lock_guard<std::mutex> lock(mgr.mutex);
        for (auto &spec : mgr.daemons) {
            if (spec.activeHandle == handle) {
                spec.activeHandle = 0;
                spec.failed = true;
                spec.failedAt = std::chrono::steady_clock::now();
                label = spec.label;
                servicesToAbort = spec.machServices;
                break;
            }
        }
    }
    for (const auto &svc : servicesToAbort) {
        hm_mach_hub_abort_service_activation(svc.c_str());
    }
    if (!label.empty()) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosVPM",
            "Virtual daemon %{public}s (handle=%{public}llu) exited; aborted %{public}zu service activations",
            label.c_str(), (unsigned long long)handle, servicesToAbort.size());
    }
}

void hm_vpm_register_daemon(
    const std::string &label,
    const std::vector<std::string> &machServices,
    const std::string &targetSoName,
    const std::string &executablePath,
    const std::string &sysrootPath,
    const std::string &dataRoot) {
    if (label.empty() || targetSoName.empty() || executablePath.empty()) return;
    auto &mgr = GlobalManager();
    std::lock_guard<std::mutex> lock(mgr.mutex);

    size_t idx = mgr.daemons.size();
    auto existing = mgr.byLabel.find(label);
    if (existing != mgr.byLabel.end()) {
        idx = existing->second;
        auto &spec = mgr.daemons[idx];
        spec.machServices = machServices;
        spec.targetSoName = targetSoName;
        spec.executablePath = executablePath;
        spec.sysrootPath = sysrootPath;
        spec.dataRoot = dataRoot;
    } else {
        DaemonSpec spec;
        spec.label = label;
        spec.machServices = machServices;
        spec.targetSoName = targetSoName;
        spec.executablePath = executablePath;
        spec.sysrootPath = sysrootPath;
        spec.dataRoot = dataRoot;
        mgr.daemons.push_back(std::move(spec));
        mgr.byLabel[label] = idx;
    }

    for (const auto &svc : machServices) {
        if (!svc.empty()) mgr.byService[svc] = idx;
    }
    mgr.byExecutable[executablePath] = idx;
    mgr.byExecutable[BasenameOf(executablePath)] = idx;

    if (!mgr.spawnerInstalled) {
        hm_mach_hub_set_spawner(&OnDemandMachServiceSpawner);
        hm_mach_hub_set_exec_spawner(&OnDemandExecSpawner);
        mgr.spawnerInstalled = true;
    }

    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosVPM",
        "Registered virtual daemon label=%{public}s services=%{public}zu targetSo=%{public}s",
        label.c_str(), machServices.size(), targetSoName.c_str());
}

uint64_t hm_vpm_start_daemon(const std::string &labelOrService, std::string &error) {
    error.clear();
    auto &mgr = GlobalManager();
    std::unique_lock<std::mutex> lock(mgr.mutex);
    size_t idx = SIZE_MAX;
    if (auto it = mgr.byLabel.find(labelOrService); it != mgr.byLabel.end()) {
        idx = it->second;
    } else if (auto it2 = mgr.byService.find(labelOrService); it2 != mgr.byService.end()) {
        idx = it2->second;
    }
    if (idx == SIZE_MAX) {
        error = "vpm-daemon-not-registered";
        return 0;
    }
    return StartDaemonAtIndexLocked(mgr, idx, lock, error);
}

uint64_t hm_vpm_spawn_executable(const std::string &guestExecPath, std::string &error) {
    error.clear();
    auto &mgr = GlobalManager();
    std::unique_lock<std::mutex> lock(mgr.mutex);
    auto it = mgr.byExecutable.find(guestExecPath);
    if (it == mgr.byExecutable.end()) {
        it = mgr.byExecutable.find(BasenameOf(guestExecPath));
    }
    if (it == mgr.byExecutable.end()) {
        error = "vpm-executable-not-registered";
        return 0;
    }
    return StartDaemonAtIndexLocked(mgr, it->second, lock, error);
}

std::string hm_vpm_list_daemons_json() {
    auto &mgr = GlobalManager();
    std::lock_guard<std::mutex> lock(mgr.mutex);
    std::ostringstream out;
    out << "[";
    for (size_t i = 0; i < mgr.daemons.size(); ++i) {
        const auto &d = mgr.daemons[i];
        if (i) out << ",";
        out << "{\"label\":\"" << d.label
            << "\",\"targetSo\":\"" << d.targetSoName
            << "\",\"handle\":" << d.activeHandle
            << ",\"services\":" << d.machServices.size() << "}";
    }
    out << "]";
    return out.str();
}

void hm_vpm_load_registry_file(const std::string &filesDir) {
    if (filesDir.empty()) return;
    AutoDiscoverInstalledDaemons(filesDir);
    const std::string path = filesDir + "/vpm-daemons.tsv";
    std::ifstream in(path);
    if (in) {
        std::string line;
        while (std::getline(in, line)) {
            if (line.empty() || line[0] == '#') continue;
            std::vector<std::string> cols;
            size_t start = 0;
            while (start <= line.size()) {
                const size_t tab = line.find('\t', start);
                if (tab == std::string::npos) {
                    cols.push_back(line.substr(start));
                    break;
                }
                cols.push_back(line.substr(start, tab - start));
                start = tab + 1;
            }
            if (cols.size() < 6) continue;
            std::vector<std::string> services;
            size_t sStart = 0;
            const std::string &csv = cols[1];
            while (sStart <= csv.size()) {
                const size_t comma = csv.find(',', sStart);
                std::string item = comma == std::string::npos ? csv.substr(sStart) : csv.substr(sStart, comma - sStart);
                if (!item.empty()) services.push_back(std::move(item));
                if (comma == std::string::npos) break;
                sStart = comma + 1;
            }
            hm_vpm_register_daemon(cols[0], services, cols[2], cols[3], cols[4], cols[5]);
        }
    }
    for (const std::string &autoPath : {filesDir + "/vpm-autostart.txt", std::string("/data/local/tmp/vpm-autostart.txt")}) {
        std::ifstream autoIn(autoPath);
        if (!autoIn) continue;
        std::string label;
        while (std::getline(autoIn, label)) {
            while (!label.empty() && (label.back() == '\r' || label.back() == '\n' || label.back() == ' ')) {
                label.pop_back();
            }
            if (label.empty() || label[0] == '#') continue;
            std::string err;
            hm_vpm_start_daemon(label, err);
        }
    }
    // Pre-warm real headless Apple druid in the background (1.5s after foreground
    // guest boot) so the user's very first SpringBoardHome drag gesture has 0ms
    // daemon cold-start latency.
    auto &mgr = GlobalManager();
    bool scheduleDruid = false;
    {
        std::lock_guard<std::mutex> lock(mgr.mutex);
        if (!mgr.druidPrewarmScheduled &&
            mgr.byLabel.find("com.apple.DragUI.druid") != mgr.byLabel.end()) {
            mgr.druidPrewarmScheduled = true;
            scheduleDruid = true;
        }
    }
    if (scheduleDruid) {
        EnqueueSpawnOnHostThread("com.apple.DragUI.druid", false, true, 1500);
    }
}

} // namespace hm::vpm
