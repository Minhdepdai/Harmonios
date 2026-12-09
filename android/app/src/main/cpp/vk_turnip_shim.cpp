#include <adrenotools/driver.h>
#include <android/log.h>
#include <cstdlib>
#include <dlfcn.h>
#include <mutex>
#include <string>

namespace {
using PfnGetInstanceProcAddr = void *(*)(void *, const char *);

std::once_flag gInitOnce;
void *gVulkanLib = nullptr;
PfnGetInstanceProcAddr gGetInstanceProcAddr = nullptr;

void EnsureTurnipLoaded()
{
    std::call_once(gInitOnce, []() {
        const char *hookDir = std::getenv("HM_ADRENOTOOLS_HOOK_DIR");
        const char *driverName = std::getenv("HM_ADRENOTOOLS_DRIVER");
        if (!driverName || !driverName[0]) driverName = "libvulkan_turnip.so";
        if (hookDir && hookDir[0]) {
            std::string dirSlash(hookDir);
            if (dirSlash.back() != '/') dirSlash.push_back('/');
            gVulkanLib = adrenotools_open_libvulkan(
                RTLD_NOW,
                ADRENOTOOLS_DRIVER_CUSTOM,
                nullptr,
                dirSlash.c_str(),
                dirSlash.c_str(),
                driverName,
                nullptr,
                nullptr);
            if (gVulkanLib) {
                gGetInstanceProcAddr = reinterpret_cast<PfnGetInstanceProcAddr>(
                    dlsym(gVulkanLib, "vkGetInstanceProcAddr"));
                __android_log_print(ANDROID_LOG_INFO, "HarmoniosVulkan",
                    "adrenotools_open_libvulkan(%s/%s) succeeded handle=%p getProc=%p",
                    hookDir, driverName, gVulkanLib, reinterpret_cast<void *>(gGetInstanceProcAddr));
            } else {
                __android_log_print(ANDROID_LOG_WARN, "HarmoniosVulkan",
                    "adrenotools_open_libvulkan(%s/%s) failed; falling back to system libvulkan.so",
                    hookDir, driverName);
            }
        }
        if (!gGetInstanceProcAddr) {
            gVulkanLib = dlopen("/system/lib64/libvulkan.so", RTLD_NOW | RTLD_LOCAL);
            if (gVulkanLib) {
                gGetInstanceProcAddr = reinterpret_cast<PfnGetInstanceProcAddr>(
                    dlsym(gVulkanLib, "vkGetInstanceProcAddr"));
            }
        }
    });
}
} // namespace

extern "C" __attribute__((visibility("default")))
void *vkGetInstanceProcAddr(void *instance, const char *pName)
{
    EnsureTurnipLoaded();
    return gGetInstanceProcAddr ? gGetInstanceProcAddr(instance, pName) : nullptr;
}
