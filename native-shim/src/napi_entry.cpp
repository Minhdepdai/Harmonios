#include "lite_runtime_shim.h"

#include <dlfcn.h>
#include <napi/native_api.h>

#include <atomic>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <fstream>
#include <mutex>
#include <sstream>
#include <string>
#include <vector>

#if defined(__OHOS__) || defined(OHOS_PLATFORM)
#include <hilog/log.h>
#define HM_NAPI_LOGI(fmt, ...) \
    OH_LOG_Print(LOG_APP, LOG_INFO, 0xD004C11, "HarmoniosLiteNapi", fmt, ##__VA_ARGS__)
#define HM_NAPI_LOGW(fmt, ...) \
    OH_LOG_Print(LOG_APP, LOG_WARN, 0xD004C11, "HarmoniosLiteNapi", fmt, ##__VA_ARGS__)
#define HM_NAPI_LOGE(fmt, ...) \
    OH_LOG_Print(LOG_APP, LOG_ERROR, 0xD004C11, "HarmoniosLiteNapi", fmt, ##__VA_ARGS__)
#else
#define HM_NAPI_LOGI(fmt, ...) std::fprintf(stderr, "[HarmoniosLiteNapi][I] " fmt "\n", ##__VA_ARGS__)
#define HM_NAPI_LOGW(fmt, ...) std::fprintf(stderr, "[HarmoniosLiteNapi][W] " fmt "\n", ##__VA_ARGS__)
#define HM_NAPI_LOGE(fmt, ...) std::fprintf(stderr, "[HarmoniosLiteNapi][E] " fmt "\n", ##__VA_ARGS__)
#endif

// Weak fallbacks so the shim links cleanly even if rust-core omits an optional symbol during bring-up
extern "C" {
__attribute__((weak)) void hm_lite_register_objc_thunks(
    uint64_t msg_send,
    uint64_t msg_send_super,
    uint64_t msg_send_super2,
    uint64_t msg_send_stret) {
    (void)msg_send;
    (void)msg_send_super;
    (void)msg_send_super2;
    (void)msg_send_stret;
}

__attribute__((weak)) int32_t hm_lite_on_background(uint64_t handle) {
    (void)handle;
    return 0;
}

__attribute__((weak)) int32_t hm_lite_init_session(const HmLiteSessionConfig* config, uint64_t* out_handle) {
    if (!config || !out_handle) {
        return -1;
    }
    static std::atomic<uint64_t> next_handle{1};
    *out_handle = next_handle.fetch_add(1, std::memory_order_relaxed);
    return 0;
}

__attribute__((weak)) int32_t hm_lite_attach_surface(
    uint64_t handle,
    void* native_window,
    const char* surface_id,
    uint32_t width,
    uint32_t height,
    float dpr,
    float ppi) {
    (void)handle;
    (void)native_window;
    (void)surface_id;
    (void)width;
    (void)height;
    (void)dpr;
    (void)ppi;
    return 0;
}

__attribute__((weak)) int32_t hm_lite_send_touch(
    uint64_t handle,
    int32_t action,
    int32_t pointer_id,
    float x,
    float y,
    int64_t timestamp_ns) {
    (void)handle;
    (void)action;
    (void)pointer_id;
    (void)x;
    (void)y;
    (void)timestamp_ns;
    return 0;
}

__attribute__((weak)) int32_t hm_lite_get_hud_stats(HmLiteHudStats* out_stats) {
    if (!out_stats) {
        return -1;
    }
    out_stats->fps = 0.0f;
    out_stats->rss_mb = 0;
    out_stats->mem_avail_mb = 0;
    out_stats->swap_used_mb = 0;
    out_stats->procs = 1;
    return 0;
}
}  // extern "C"

namespace harmonios_lite {
namespace {

// Minimal Vulkan ABI subset for eager device prewarm BEFORE guest VA reservation.
// Keeping this self-contained via dlopen("libvulkan.so") avoids hard compile-time
// dependency on vulkan_core.h while ensuring the GPU driver claims its VA first.
using VkResult = int32_t;
using VkFlags = uint32_t;
using VkInstance = void*;
using VkPhysicalDevice = void*;
using VkDevice = void*;

struct VkApplicationInfo {
    int32_t sType;
    const void* pNext;
    const char* pApplicationName;
    uint32_t applicationVersion;
    const char* pEngineName;
    uint32_t engineVersion;
    uint32_t apiVersion;
};

struct VkInstanceCreateInfo {
    int32_t sType;
    const void* pNext;
    VkFlags flags;
    const VkApplicationInfo* pApplicationInfo;
    uint32_t enabledLayerCount;
    const char* const* ppEnabledLayerNames;
    uint32_t enabledExtensionCount;
    const char* const* ppEnabledExtensionNames;
};

struct VkDeviceQueueCreateInfo {
    int32_t sType;
    const void* pNext;
    VkFlags flags;
    uint32_t queueFamilyIndex;
    uint32_t queueCount;
    const float* pQueuePriorities;
};

struct VkDeviceCreateInfo {
    int32_t sType;
    const void* pNext;
    VkFlags flags;
    uint32_t queueCreateInfoCount;
    const VkDeviceQueueCreateInfo* pQueueCreateInfos;
    uint32_t enabledLayerCount;
    const char* const* ppEnabledLayerNames;
    uint32_t enabledExtensionCount;
    const char* const* ppEnabledExtensionNames;
    const void* pEnabledFeatures;
};

constexpr int32_t kVkStructureTypeApplicationInfo = 0;
constexpr int32_t kVkStructureTypeInstanceCreateInfo = 1;
constexpr int32_t kVkStructureTypeDeviceQueueCreateInfo = 2;
constexpr int32_t kVkStructureTypeDeviceCreateInfo = 3;
constexpr VkResult kVkSuccess = 0;

using PfnVkCreateInstance = VkResult (*)(const VkInstanceCreateInfo*, const void*, VkInstance*);
using PfnVkDestroyInstance = void (*)(VkInstance, const void*);
using PfnVkEnumeratePhysicalDevices = VkResult (*)(VkInstance, uint32_t*, VkPhysicalDevice*);
using PfnVkCreateDevice = VkResult (*)(VkPhysicalDevice, const VkDeviceCreateInfo*, const void*, VkDevice*);
using PfnVkDestroyDevice = void (*)(VkDevice, const void*);

struct VkSurfaceCreateInfoOHOS {
    int32_t sType;
    const void* pNext;
    VkFlags flags;
    void* window;
};
using VkSurfaceKHR = void*;
constexpr int32_t kVkStructureTypeSurfaceCreateInfoOHOS = 1000068000;
using PfnVkCreateSurfaceOHOS = VkResult (*)(VkInstance, const VkSurfaceCreateInfoOHOS*, const void*, VkSurfaceKHR*);
using PfnVkDestroySurfaceKHR = void (*)(VkInstance, VkSurfaceKHR, const void*);

std::once_flag g_vk_prewarm_once;
bool g_vk_prewarm_ok = false;
void* g_vk_lib = nullptr;
VkInstance g_vk_instance = nullptr;
VkPhysicalDevice g_vk_phys_device = nullptr;
VkDevice g_vk_device = nullptr;
VkSurfaceKHR g_vk_surface = nullptr;

// OHNativeWindow dynamic lookup for surfaceId -> OHNativeWindow*
using PfnCreateNativeWindowFromSurfaceId = int32_t (*)(uint64_t surfaceId, void** window);
using PfnNativeWindowHandleOpt = int32_t (*)(void* window, int code, ...);
constexpr int kSetBufferGeometry = 0;

void* resolve_native_window_from_surface_id(const std::string& surface_id_str, uint32_t width, uint32_t height) {
    if (surface_id_str.empty()) {
        return nullptr;
    }
    uint64_t surface_id = 0;
    try {
        surface_id = std::stoull(surface_id_str);
    } catch (...) {
        return nullptr;
    }

    void* lib = dlopen("libnative_window.so", RTLD_NOW | RTLD_LOCAL);
    if (!lib) {
        return nullptr;
    }
    auto create_fn = reinterpret_cast<PfnCreateNativeWindowFromSurfaceId>(
        dlsym(lib, "OH_NativeWindow_CreateNativeWindowFromSurfaceId"));
    if (!create_fn) {
        return nullptr;
    }

    void* window = nullptr;
    if (create_fn(surface_id, &window) != 0 || !window) {
        HM_NAPI_LOGW("OH_NativeWindow_CreateNativeWindowFromSurfaceId(%llu) failed",
                     static_cast<unsigned long long>(surface_id));
        return nullptr;
    }

    auto opt_fn = reinterpret_cast<PfnNativeWindowHandleOpt>(
        dlsym(lib, "OH_NativeWindow_NativeWindowHandleOpt"));
    if (opt_fn && width > 0 && height > 0) {
        opt_fn(window, kSetBufferGeometry, static_cast<int32_t>(width), static_cast<int32_t>(height));
    }
    return window;
}

uint32_t read_proc_self_rss_mb() {
    std::ifstream status("/proc/self/status");
    std::string line;
    while (std::getline(status, line)) {
        if (line.rfind("VmRSS:", 0) == 0) {
            std::istringstream iss(line.substr(6));
            uint64_t kb = 0;
            if (iss >> kb) {
                return static_cast<uint32_t>(kb / 1024U);
            }
        }
    }
    return 0;
}

void read_proc_meminfo_mb(uint32_t& out_avail_mb, uint32_t& out_swap_used_mb) {
    std::ifstream meminfo("/proc/meminfo");
    std::string line;
    uint64_t mem_avail_kb = 0;
    uint64_t swap_total_kb = 0;
    uint64_t swap_free_kb = 0;
    while (std::getline(meminfo, line)) {
        if (line.rfind("MemAvailable:", 0) == 0) {
            std::istringstream iss(line.substr(13));
            iss >> mem_avail_kb;
        } else if (line.rfind("SwapTotal:", 0) == 0) {
            std::istringstream iss(line.substr(10));
            iss >> swap_total_kb;
        } else if (line.rfind("SwapFree:", 0) == 0) {
            std::istringstream iss(line.substr(9));
            iss >> swap_free_kb;
        }
    }
    out_avail_mb = static_cast<uint32_t>(mem_avail_kb / 1024U);
    const uint64_t swap_used_kb = (swap_total_kb > swap_free_kb) ? (swap_total_kb - swap_free_kb) : 0;
    out_swap_used_mb = static_cast<uint32_t>(swap_used_kb / 1024U);
}

std::string get_napi_string_prop(napi_env env, napi_value obj, const char* key, const char* fallback = "") {
    bool has = false;
    if (napi_has_named_property(env, obj, key, &has) != napi_ok || !has) {
        return fallback;
    }
    napi_value val = nullptr;
    if (napi_get_named_property(env, obj, key, &val) != napi_ok || !val) {
        return fallback;
    }
    napi_valuetype type = napi_undefined;
    if (napi_typeof(env, val, &type) != napi_ok || type != napi_string) {
        return fallback;
    }
    size_t len = 0;
    if (napi_get_value_string_utf8(env, val, nullptr, 0, &len) != napi_ok) {
        return fallback;
    }
    std::string out(len, '\0');
    size_t copied = 0;
    napi_get_value_string_utf8(env, val, &out[0], len + 1, &copied);
    out.resize(copied);
    return out;
}

double get_napi_double_prop(napi_env env, napi_value obj, const char* key, double fallback) {
    bool has = false;
    if (napi_has_named_property(env, obj, key, &has) != napi_ok || !has) {
        return fallback;
    }
    napi_value val = nullptr;
    if (napi_get_named_property(env, obj, key, &val) != napi_ok || !val) {
        return fallback;
    }
    napi_valuetype type = napi_undefined;
    if (napi_typeof(env, val, &type) != napi_ok || type != napi_number) {
        return fallback;
    }
    double out = fallback;
    napi_get_value_double(env, val, &out);
    return out;
}

std::string get_napi_string_arg(napi_env env, napi_value val) {
    size_t len = 0;
    if (napi_get_value_string_utf8(env, val, nullptr, 0, &len) != napi_ok) {
        return {};
    }
    std::string out(len, '\0');
    size_t copied = 0;
    napi_get_value_string_utf8(env, val, &out[0], len + 1, &copied);
    out.resize(copied);
    return out;
}

void set_named_int32(napi_env env, napi_value obj, const char* key, int32_t value) {
    napi_value v = nullptr;
    napi_create_int32(env, value, &v);
    napi_set_named_property(env, obj, key, v);
}

void set_named_uint32(napi_env env, napi_value obj, const char* key, uint32_t value) {
    napi_value v = nullptr;
    napi_create_uint32(env, value, &v);
    napi_set_named_property(env, obj, key, v);
}

void set_named_double(napi_env env, napi_value obj, const char* key, double value) {
    napi_value v = nullptr;
    napi_create_double(env, value, &v);
    napi_set_named_property(env, obj, key, v);
}

void set_named_bool(napi_env env, napi_value obj, const char* key, bool value) {
    napi_value v = nullptr;
    napi_get_boolean(env, value, &v);
    napi_set_named_property(env, obj, key, v);
}

// ---------------------------------------------------------------------------
// N-API Exports
// ---------------------------------------------------------------------------

// startStandaloneApp(config: {
//   bundleId, appRoot, sharedCachePath, iosRootPath,
//   renderScale?, width?, height?, dpr?, ppi?
// }) -> { ok: boolean, handle: number, vkPrewarmed: boolean, isKirin9000S: boolean }
napi_value NapiStartStandaloneApp(napi_env env, napi_callback_info info) {
    size_t argc = 1;
    napi_value args[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);

    if (argc < 1) {
        napi_throw_type_error(env, nullptr, "startStandaloneApp(config) requires a config object");
        return nullptr;
    }

    // Elevate UI/session init thread QoS & detect Kirin 9000S topology
    const CpuTopology& topo = detect_kirin9000s_topology();
    apply_thread_qos(ThreadRole::Ui);

    // CRITICAL: Eagerly prewarm Vulkan device BEFORE hm_lite_init_session reserves guest VA
    const bool vk_ok = prewarm_vulkan_device_before_guest_va();

    const std::string bundle_id = get_napi_string_prop(env, args[0], "bundleId", "com.harmonios.lite.app");
    const std::string app_root = get_napi_string_prop(env, args[0], "appRoot", "");
    const std::string shared_cache = get_napi_string_prop(env, args[0], "sharedCachePath", "");
    const std::string ios_root = get_napi_string_prop(env, args[0], "iosRootPath", "");

    const float render_scale = static_cast<float>(get_napi_double_prop(env, args[0], "renderScale", 0.62));
    const uint32_t width = static_cast<uint32_t>(get_napi_double_prop(env, args[0], "width", 720));
    const uint32_t height = static_cast<uint32_t>(get_napi_double_prop(env, args[0], "height", 1280));
    const float dpr = static_cast<float>(get_napi_double_prop(env, args[0], "dpr", 3.0));
    const float ppi = static_cast<float>(get_napi_double_prop(env, args[0], "ppi", 440.0));

    HmLiteSessionConfig cfg{};
    cfg.bundle_id = bundle_id.c_str();
    cfg.app_root = app_root.c_str();
    cfg.shared_cache_path = shared_cache.c_str();
    cfg.ios_root_path = ios_root.c_str();
    cfg.render_scale = render_scale;
    cfg.width = width;
    cfg.height = height;
    cfg.dpr = dpr;
    cfg.ppi = ppi;

    uint64_t handle = 0;
    const int32_t rc = hm_lite_init_session(&cfg, &handle);
    if (rc == 0) {
#if defined(__aarch64__)
        hm_lite_register_objc_thunks(
            reinterpret_cast<uint64_t>(&hm_lite_objc_msgSend),
            reinterpret_cast<uint64_t>(&hm_lite_objc_msgSendSuper),
            reinterpret_cast<uint64_t>(&hm_lite_objc_msgSendSuper2),
            reinterpret_cast<uint64_t>(&hm_lite_objc_msgSend_stret));
#endif
    }
    HM_NAPI_LOGI("startStandaloneApp bundle=%s rc=%d handle=%llu vkPrewarm=%d",
                 bundle_id.c_str(), rc, static_cast<unsigned long long>(handle), vk_ok ? 1 : 0);

    napi_value result = nullptr;
    napi_create_object(env, &result);
    set_named_bool(env, result, "ok", rc == 0);
    set_named_double(env, result, "handle", static_cast<double>(handle));
    set_named_int32(env, result, "code", rc);
    set_named_bool(env, result, "vkPrewarmed", vk_ok);
    set_named_bool(env, result, "isKirin9000S", topo.is_kirin_9000s);
    return result;
}

// attachSurface(handle: number, surfaceId: string, w: number, h: number, dpr: number, ppi: number) -> boolean
napi_value NapiAttachSurface(napi_env env, napi_callback_info info) {
    size_t argc = 6;
    napi_value args[6] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);

    if (argc < 6) {
        napi_throw_type_error(env, nullptr, "attachSurface(handle, surfaceId, w, h, dpr, ppi) requires 6 arguments");
        return nullptr;
    }

    double handle_d = 0.0;
    double w_d = 0.0;
    double h_d = 0.0;
    double dpr_d = 1.0;
    double ppi_d = 326.0;
    napi_get_value_double(env, args[0], &handle_d);
    const std::string surface_id = get_napi_string_arg(env, args[1]);
    napi_get_value_double(env, args[2], &w_d);
    napi_get_value_double(env, args[3], &h_d);
    napi_get_value_double(env, args[4], &dpr_d);
    napi_get_value_double(env, args[5], &ppi_d);

    const uint64_t handle = static_cast<uint64_t>(handle_d);
    const uint32_t width = (w_d > 0.0) ? static_cast<uint32_t>(w_d) : 320U;
    const uint32_t height = (h_d > 0.0) ? static_cast<uint32_t>(h_d) : 480U;

    apply_thread_qos(ThreadRole::Render);

    void* native_window = resolve_native_window_from_surface_id(surface_id, width, height);
    if (native_window && g_vk_lib && g_vk_instance) {
        auto create_surface_ohos = reinterpret_cast<PfnVkCreateSurfaceOHOS>(
            dlsym(g_vk_lib, "vkCreateSurfaceOHOS"));
        auto destroy_surface = reinterpret_cast<PfnVkDestroySurfaceKHR>(
            dlsym(g_vk_lib, "vkDestroySurfaceKHR"));
        if (create_surface_ohos) {
            if (g_vk_surface && destroy_surface) {
                destroy_surface(g_vk_instance, g_vk_surface, nullptr);
                g_vk_surface = nullptr;
            }
            VkSurfaceCreateInfoOHOS surf_info{};
            surf_info.sType = kVkStructureTypeSurfaceCreateInfoOHOS;
            surf_info.window = native_window;
            VkSurfaceKHR new_surface = nullptr;
            if (create_surface_ohos(g_vk_instance, &surf_info, nullptr, &new_surface) == kVkSuccess && new_surface) {
                g_vk_surface = new_surface;
                HM_NAPI_LOGI("Created VkSurfaceKHR from OHNativeWindow (%ux%u)", width, height);
            }
        }
    }
    const int32_t rc = hm_lite_attach_surface(
        handle,
        native_window,
        surface_id.c_str(),
        width,
        height,
        static_cast<float>(dpr_d),
        static_cast<float>(ppi_d));

    HM_NAPI_LOGI("attachSurface handle=%llu surface=%s %ux%u dpr=%.2f ppi=%.1f rc=%d",
                 static_cast<unsigned long long>(handle), surface_id.c_str(),
                 width, height, dpr_d, ppi_d, rc);

    napi_value ok = nullptr;
    napi_get_boolean(env, rc == 0, &ok);
    return ok;
}

// sendTouch(handle: number, action: number, pointerId: number, x: number, y: number, timestampNs?: number) -> boolean
napi_value NapiSendTouch(napi_env env, napi_callback_info info) {
    size_t argc = 6;
    napi_value args[6] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);

    if (argc < 5) {
        napi_throw_type_error(env, nullptr, "sendTouch(handle, action, pointerId, x, y, timestampNs?) requires >= 5 args");
        return nullptr;
    }

    double handle_d = 0.0;
    int32_t action = 0;
    int32_t pointer_id = 0;
    double x = 0.0;
    double y = 0.0;
    double ts_d = 0.0;

    napi_get_value_double(env, args[0], &handle_d);
    napi_get_value_int32(env, args[1], &action);
    napi_get_value_int32(env, args[2], &pointer_id);
    napi_get_value_double(env, args[3], &x);
    napi_get_value_double(env, args[4], &y);
    if (argc >= 6 && args[5] != nullptr) {
        napi_get_value_double(env, args[5], &ts_d);
    }

    const int32_t rc = hm_lite_send_touch(
        static_cast<uint64_t>(handle_d),
        action,
        pointer_id,
        static_cast<float>(x),
        static_cast<float>(y),
        static_cast<int64_t>(ts_d));

    napi_value ok = nullptr;
    napi_get_boolean(env, rc == 0, &ok);
    return ok;
}

// getHudStats() -> { fps, rssMb, memAvailMb, swapUsedMb, procs: 1 }
napi_value NapiGetHudStats(napi_env env, napi_callback_info info) {
    (void)info;

    HmLiteHudStats stats{};
    stats.procs = 1;
    (void)hm_lite_get_hud_stats(&stats);

    const uint32_t proc_rss = read_proc_self_rss_mb();
    uint32_t proc_avail = 0;
    uint32_t proc_swap = 0;
    read_proc_meminfo_mb(proc_avail, proc_swap);

    const uint32_t rss_mb = (stats.rss_mb > 0) ? stats.rss_mb : proc_rss;
    const uint32_t avail_mb = (stats.mem_avail_mb > 0) ? stats.mem_avail_mb : proc_avail;
    const uint32_t swap_mb = (stats.swap_used_mb > 0) ? stats.swap_used_mb : proc_swap;

    napi_value obj = nullptr;
    napi_create_object(env, &obj);
    set_named_double(env, obj, "fps", static_cast<double>(stats.fps));
    set_named_uint32(env, obj, "rssMb", rss_mb);
    set_named_uint32(env, obj, "memAvailMb", avail_mb);
    set_named_uint32(env, obj, "swapUsedMb", swap_mb);
    set_named_uint32(env, obj, "procs", 1U);
    return obj;
}

// launchGuest(handle: number, binaryPath: string) -> boolean
napi_value NapiLaunchGuest(napi_env env, napi_callback_info info) {
    size_t argc = 2;
    napi_value args[2] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    if (argc < 2) {
        napi_throw_type_error(env, nullptr, "launchGuest(handle, binaryPath) requires 2 arguments");
        return nullptr;
    }
    double handle_d = 0.0;
    napi_get_value_double(env, args[0], &handle_d);
    const std::string binary_path = get_napi_string_arg(env, args[1]);
    const int32_t rc = hm_lite_exec_guest_thread(static_cast<uint64_t>(handle_d), binary_path.c_str());
    napi_value ok = nullptr;
    napi_get_boolean(env, rc == 0, &ok);
    return ok;
}

// onBackground(handle: number) -> number (reclaimed 16 KiB pages)
napi_value NapiOnBackground(napi_env env, napi_callback_info info) {
    size_t argc = 1;
    napi_value args[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    double handle_d = 0.0;
    if (argc >= 1 && args[0] != nullptr) {
        napi_get_value_double(env, args[0], &handle_d);
    }
    const int32_t pages = hm_lite_on_background(static_cast<uint64_t>(handle_d));
    napi_value res = nullptr;
    napi_create_int32(env, pages, &res);
    return res;
}

napi_value Init(napi_env env, napi_value exports) {
    napi_property_descriptor desc[] = {
        {"startStandaloneApp", nullptr, NapiStartStandaloneApp, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"attachSurface", nullptr, NapiAttachSurface, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"sendTouch", nullptr, NapiSendTouch, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"getHudStats", nullptr, NapiGetHudStats, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"launchGuest", nullptr, NapiLaunchGuest, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"onBackground", nullptr, NapiOnBackground, nullptr, nullptr, nullptr, napi_default, nullptr},
    };
    napi_define_properties(env, exports, sizeof(desc) / sizeof(desc[0]), desc);
    return exports;
}

}  // namespace

bool prewarm_vulkan_device_before_guest_va() {
    std::call_once(g_vk_prewarm_once, []() {
        void* vk_lib = dlopen("libvulkan.so", RTLD_NOW | RTLD_LOCAL);
        if (!vk_lib) {
            vk_lib = dlopen("libvulkan.so.1", RTLD_NOW | RTLD_LOCAL);
        }
        if (!vk_lib) {
            HM_NAPI_LOGW("Vulkan prewarm skipped: libvulkan.so unavailable");
            return;
        }

        auto create_instance = reinterpret_cast<PfnVkCreateInstance>(dlsym(vk_lib, "vkCreateInstance"));
        auto destroy_instance = reinterpret_cast<PfnVkDestroyInstance>(dlsym(vk_lib, "vkDestroyInstance"));
        auto enum_phys = reinterpret_cast<PfnVkEnumeratePhysicalDevices>(dlsym(vk_lib, "vkEnumeratePhysicalDevices"));
        auto create_device = reinterpret_cast<PfnVkCreateDevice>(dlsym(vk_lib, "vkCreateDevice"));
        auto destroy_device = reinterpret_cast<PfnVkDestroyDevice>(dlsym(vk_lib, "vkDestroyDevice"));
        if (!create_instance || !destroy_instance || !enum_phys || !create_device || !destroy_device) {
            HM_NAPI_LOGW("Vulkan prewarm skipped: missing core Vulkan entry points");
            return;
        }

        VkApplicationInfo app_info{};
        app_info.sType = kVkStructureTypeApplicationInfo;
        app_info.pApplicationName = "HarmoniosLite";
        app_info.applicationVersion = 1;
        app_info.pEngineName = "HarmoniosLite";
        app_info.engineVersion = 1;
        app_info.apiVersion = (1U << 22) | (1U << 12);  // VK_API_VERSION_1_1

        const char* inst_exts[] = {"VK_KHR_surface", "VK_OHOS_surface"};
        VkInstanceCreateInfo inst_info{};
        inst_info.sType = kVkStructureTypeInstanceCreateInfo;
        inst_info.pApplicationInfo = &app_info;
        inst_info.enabledExtensionCount = 2;
        inst_info.ppEnabledExtensionNames = inst_exts;

        VkInstance instance = nullptr;
        if (create_instance(&inst_info, nullptr, &instance) != kVkSuccess || !instance) {
            inst_info.enabledExtensionCount = 0;
            inst_info.ppEnabledExtensionNames = nullptr;
            if (create_instance(&inst_info, nullptr, &instance) != kVkSuccess || !instance) {
                HM_NAPI_LOGW("Vulkan prewarm: vkCreateInstance failed");
                return;
            }
        }

        uint32_t gpu_count = 0;
        if (enum_phys(instance, &gpu_count, nullptr) == kVkSuccess && gpu_count > 0) {
            std::vector<VkPhysicalDevice> gpus(gpu_count, nullptr);
            if (enum_phys(instance, &gpu_count, gpus.data()) == kVkSuccess && gpus[0]) {
                float prio = 1.0f;
                VkDeviceQueueCreateInfo q_info{};
                q_info.sType = kVkStructureTypeDeviceQueueCreateInfo;
                q_info.queueFamilyIndex = 0;
                q_info.queueCount = 1;
                q_info.pQueuePriorities = &prio;

                const char* dev_exts[] = {"VK_KHR_swapchain"};
                VkDeviceCreateInfo dev_info{};
                dev_info.sType = kVkStructureTypeDeviceCreateInfo;
                dev_info.queueCreateInfoCount = 1;
                dev_info.pQueueCreateInfos = &q_info;
                dev_info.enabledExtensionCount = 1;
                dev_info.ppEnabledExtensionNames = dev_exts;

                VkDevice device = nullptr;
                if (create_device(gpus[0], &dev_info, nullptr, &device) != kVkSuccess || !device) {
                    dev_info.enabledExtensionCount = 0;
                    dev_info.ppEnabledExtensionNames = nullptr;
                    (void)create_device(gpus[0], &dev_info, nullptr, &device);
                }
                if (device) {
                    g_vk_lib = vk_lib;
                    g_vk_instance = instance;
                    g_vk_phys_device = gpus[0];
                    g_vk_device = device;
                    g_vk_prewarm_ok = true;
                    HM_NAPI_LOGI("Vulkan persistent device prewarm succeeded before guest VA reservation (gpus=%u)", gpu_count);
                    return;
                }
            }
        }
        destroy_instance(instance, nullptr);
    });
    return g_vk_prewarm_ok;
}

}  // namespace harmonios_lite

static napi_module g_harmonios_lite_module = {
    .nm_version = 1,
    .nm_flags = 0,
    .nm_filename = nullptr,
    .nm_register_func = harmonios_lite::Init,
    .nm_modname = "harmonios_lite",
    .nm_priv = nullptr,
    .reserved = {0},
};

extern "C" __attribute__((constructor)) void RegisterHarmoniosLiteModule(void) {
    napi_module_register(&g_harmonios_lite_module);
}
