#include <jni.h>
#include <android/native_window_jni.h>

#include "hm_log.h"
#include "harmonios.h"
#include "execution_probe.h"
#include "guest_registry.h"
#include "target_descriptor.h"
#include "android_wx_loader.h"
#include "harmony_surface.h"
#include "frame_diagnostics.h"
#include "vpm_simulator.h"
#include "vpm_hardware_bridge.h"
#include "kits/opengles/opengles_kit.h"
#include "kits/document_picker/document_picker_kit.h"
#include "kits/share/share_kit.h"
#include "kits/network/urlsession_kit.h"
#include "kits/haptics/haptics_kit.h"

#include <cstdlib>
#include <dlfcn.h>
#include <fcntl.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>
#include <string>
#include <vector>

extern "C" int32_t hm_metal_probe_render_json(char *output, size_t outputLen);
extern "C" bool hm_metal_objc_swapchain_is_landscape();
extern "C" void hm_ios_simulator_set_host_location(
    double latitude, double longitude, double altitude, double accuracy,
    double speed, double course, int64_t timestampMs,
    const char *city, const char *state, const char *country,
    const char *countryCode, const char *subLocality,
    const char *street, const char *postalCode);

namespace {
std::string FromJString(JNIEnv *env, jstring value)
{
    if (!value) return {};
    const char *chars = env->GetStringUTFChars(value, nullptr);
    if (!chars) return {};
    std::string out(chars);
    env->ReleaseStringUTFChars(value, chars);
    return out;
}

std::string SurfaceResultToJson(const HmRenderSurfaceResult &res)
{
    std::string out = "{\"success\":";
    out += res.success ? "true" : "false";
    out += ",\"status\":\"";
    out += res.status ? res.status : "";
    out += "\"}";
    return out;
}
} // namespace

extern "C" {

JNIEXPORT jstring JNICALL
Java_org_harmonios_android_NativeBridge_attachRenderSurface(
    JNIEnv *env, jobject, jobject surface, jint width, jint height)
{
    if (!surface || width <= 0 || height <= 0) {
        return env->NewStringUTF("{\"success\":false,\"status\":\"invalid-surface\"}");
    }
    ANativeWindow *win = ANativeWindow_fromSurface(env, surface);
    if (!win) {
        return env->NewStringUTF("{\"success\":false,\"status\":\"native-window-null\"}");
    }
    auto res = hm_harmony_surface_attach_native_window(
        win, static_cast<uint32_t>(width), static_cast<uint32_t>(height));
    ANativeWindow_release(win);
    return env->NewStringUTF(SurfaceResultToJson(res).c_str());
}

JNIEXPORT void JNICALL
Java_org_harmonios_android_NativeBridge_detachRenderSurface(JNIEnv *, jobject)
{
    hm_harmony_surface_detach();
}

JNIEXPORT jstring JNICALL
Java_org_harmonios_android_NativeBridge_setRenderSurfaceVisible(
    JNIEnv *env, jobject, jboolean visible)
{
    auto res = hm_harmony_surface_set_visible(visible == JNI_TRUE);
    return env->NewStringUTF(SurfaceResultToJson(res).c_str());
}

JNIEXPORT jstring JNICALL
Java_org_harmonios_android_NativeBridge_presentTestPattern(
    JNIEnv *env, jobject, jint patternId)
{
    auto res = hm_harmony_surface_present_test_pattern(static_cast<uint32_t>(patternId));
    return env->NewStringUTF(SurfaceResultToJson(res).c_str());
}

JNIEXPORT jstring JNICALL
Java_org_harmonios_android_NativeBridge_vulkanPreflight(JNIEnv *env, jobject)
{
    void *vk = dlopen("/system/lib64/libvulkan.so", RTLD_NOW | RTLD_LOCAL);
    if (!vk) vk = dlopen("libvulkan.so", RTLD_NOW | RTLD_LOCAL);
    if (!vk) {
        std::string msg = std::string("{\"available\":false,\"error\":\"") +
            (dlerror() ? dlerror() : "dlopen-failed") + "\"}";
        return env->NewStringUTF(msg.c_str());
    }
    void *getProc = dlsym(vk, "vkGetInstanceProcAddr");
    dlclose(vk);
    if (!getProc) {
        return env->NewStringUTF("{\"available\":false,\"error\":\"missing-vkGetInstanceProcAddr\"}");
    }
    return env->NewStringUTF("{\"available\":true,\"loader\":\"libvulkan.so\"}");
}

JNIEXPORT jstring JNICALL
Java_org_harmonios_android_NativeBridge_metalRenderProbe(JNIEnv *env, jobject)
{
    std::vector<char> buf(4096, '\0');
    hm_metal_probe_render_json(buf.data(), buf.size());
    return env->NewStringUTF(buf.data());
}

JNIEXPORT jboolean JNICALL
Java_org_harmonios_android_NativeBridge_attachGlesSurface(
    JNIEnv *env, jobject, jlong handle, jobject surface, jint width, jint height)
{
    if (!surface || width <= 0 || height <= 0) return JNI_FALSE;
    ANativeWindow *win = ANativeWindow_fromSurface(env, surface);
    if (!win) return JNI_FALSE;
    bool ok = hm_gles_attach_native_window(
        static_cast<uint64_t>(handle), win,
        static_cast<uint32_t>(width), static_cast<uint32_t>(height));
    ANativeWindow_release(win);
    return ok ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT void JNICALL
Java_org_harmonios_android_NativeBridge_detachGlesSurface(
    JNIEnv *, jobject, jlong handle)
{
    hm_gles_detach_surface(static_cast<uint64_t>(handle));
}

JNIEXPORT void JNICALL
Java_org_harmonios_android_NativeBridge_configureVulkanDriver(
    JNIEnv *env, jobject, jstring nativeLibDir)
{
    std::string libDir = FromJString(env, nativeLibDir);
    if (libDir.empty()) return;
    std::string turnipDriver = libDir + "/libvulkan_turnip.so";
    std::string turnipShim = libDir + "/libhm_vk_turnip.so";
    struct stat st1 {}, st2 {};
    if (stat(turnipDriver.c_str(), &st1) == 0 && stat(turnipShim.c_str(), &st2) == 0) {
        setenv("HM_ADRENOTOOLS_HOOK_DIR", libDir.c_str(), 1);
        setenv("HM_ADRENOTOOLS_DRIVER", "libvulkan_turnip.so", 1);
        setenv("HM_VULKAN_LOADER", turnipShim.c_str(), 1);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosAndroid",
            "Configured bundled Mesa Turnip Vulkan loader: %s", turnipShim.c_str());
    }
}

JNIEXPORT jlong JNICALL
Java_org_harmonios_android_NativeBridge_startGuest(
    JNIEnv *env, jobject, jstring executable, jstring sysroot, jstring dataRoot,
    jstring targetElfPath, jobject surface, jint width, jint height,
    jdouble pixelRatio, jint interfaceStyle)
{
    std::string execPath = FromJString(env, executable);
    std::string sysrootPath = FromJString(env, sysroot);
    std::string dataRootPath = FromJString(env, dataRoot);
    std::string elfPath = FromJString(env, targetElfPath);
    std::string error;

    if (!sysrootPath.empty()) {
        setenv("HM_SYSROOT", sysrootPath.c_str(), 1);
    }
    if (!dataRootPath.empty()) {
        std::string cacheDir = dataRootPath + "/cache";
        mkdir(cacheDir.c_str(), 0755);
        setenv("XDG_CACHE_HOME", cacheDir.c_str(), 1);
    }

    // Only fall back to CG-direct if no bundled Turnip loader is configured AND
    // the system physical Vulkan driver reports < 1.2.
    if (!getenv("HM_CA_CG_DIRECT") && !getenv("HM_VULKAN_LOADER")) {
        bool hasVulkan12 = false;
        if (void *vk = dlopen("/system/lib64/libvulkan.so", RTLD_NOW | RTLD_LOCAL)) {
            using GetProc = void *(*)(void *, const char *);
            using CreateInst = int (*)(const void *, const void *, void **);
            using DestroyInst = void (*)(void *, const void *);
            using EnumPhys = int (*)(void *, uint32_t *, void **);
            using GetProps = void (*)(void *, void *);
            auto getProc = reinterpret_cast<GetProc>(dlsym(vk, "vkGetInstanceProcAddr"));
            auto createInst = getProc ? reinterpret_cast<CreateInst>(getProc(nullptr, "vkCreateInstance")) : nullptr;
            if (createInst) {
                struct { uint32_t sType; void *pNext; const char *app; uint32_t av; const char *eng; uint32_t ev; uint32_t api; } app {0, nullptr, "hm", 1, "hm", 1, (1u << 22) | (2u << 12)};
                struct { uint32_t sType; void *pNext; uint32_t flags; void *pApp; uint32_t lc; void *ln; uint32_t ec; void *en; } ci {1, nullptr, 0, &app, 0, nullptr, 0, nullptr};
                void *inst = nullptr;
                if (createInst(&ci, nullptr, &inst) == 0 && inst) {
                    auto enumPhys = reinterpret_cast<EnumPhys>(getProc(inst, "vkEnumeratePhysicalDevices"));
                    auto getProps = reinterpret_cast<GetProps>(getProc(inst, "vkGetPhysicalDeviceProperties"));
                    auto destroyInst = reinterpret_cast<DestroyInst>(getProc(inst, "vkDestroyInstance"));
                    uint32_t count = 4;
                    void *devs[4] {};
                    if (enumPhys && getProps && enumPhys(inst, &count, devs) == 0) {
                        for (uint32_t i = 0; i < count; ++i) {
                            uint32_t props[256] {};
                            getProps(devs[i], props);
                            if (props[0] >= ((1u << 22) | (2u << 12))) {
                                hasVulkan12 = true;
                                break;
                            }
                        }
                    }
                    if (destroyInst) destroyInst(inst, nullptr);
                }
            }
            dlclose(vk);
        }
        if (!hasVulkan12) {
            setenv("HM_CA_CG_DIRECT", "1", 1);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosAndroid",
                "Physical Vulkan < 1.2 detected; enabled HM_CA_CG_DIRECT=1");
        }
    }

    const HmTargetDescriptor *targetDescriptor = nullptr;
    if (!elfPath.empty()) {
        std::string wxErr;
        targetDescriptor = hm_android_load_wx_target_elf(elfPath.c_str(), wxErr);
        if (!targetDescriptor) {
            OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosAndroid",
                "hm_android_load_wx_target_elf(%s) failed: %s", elfPath.c_str(), wxErr.c_str());
        }
    } else if (void *targetLib = dlopen("libhm_target.so", RTLD_NOW | RTLD_LOCAL)) {
        using DescriptorFn = const HmTargetDescriptor *(*)();
        auto fn = reinterpret_cast<DescriptorFn>(dlsym(targetLib, "hm_target_descriptor_v1"));
        if (fn) {
            targetDescriptor = fn();
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosAndroid",
                "Loaded libhm_target.so descriptor=%p span=%llu",
                targetDescriptor,
                targetDescriptor ? (unsigned long long)targetDescriptor->span : 0ULL);
        } else {
            OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosAndroid",
                "libhm_target.so missing hm_target_descriptor_v1");
        }
    } else {
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosAndroid",
            "dlopen(libhm_target.so) failed: %s", dlerror() ? dlerror() : "unknown");
    }

    HmGuestSurfaceOptions opts;
    ANativeWindow *win = nullptr;
    if (surface && width > 0 && height > 0) {
        win = ANativeWindow_fromSurface(env, surface);
        opts.nativeWindow = win;
        opts.dataRoot = dataRootPath;
        opts.width = static_cast<uint32_t>(width);
        opts.height = static_cast<uint32_t>(height);
        opts.pixelRatio = pixelRatio > 0 ? pixelRatio : 1.0;
        opts.interfaceStyle = interfaceStyle;
    }

    uint64_t handle = hm_guest_registry_start(
        targetDescriptor, execPath, sysrootPath, error, win ? &opts : nullptr);
    if (win) ANativeWindow_release(win);
    if (!handle) {
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosAndroid",
            "startGuest failed: %s", error.c_str());
    }
    return static_cast<jlong>(handle);
}

JNIEXPORT jstring JNICALL
Java_org_harmonios_android_NativeBridge_attachGuestSurface(
    JNIEnv *env, jobject, jlong handle, jobject surface, jint width, jint height, jdouble pixelRatio)
{
    if (!handle || !surface || width <= 0 || height <= 0) {
        return env->NewStringUTF("{\"success\":false,\"status\":\"invalid-surface\"}");
    }
    ANativeWindow *win = ANativeWindow_fromSurface(env, surface);
    if (!win) {
        return env->NewStringUTF("{\"success\":false,\"status\":\"native-window-null\"}");
    }
    HmGuestSurfaceOptions opts;
    opts.nativeWindow = win;
    opts.width = static_cast<uint32_t>(width);
    opts.height = static_cast<uint32_t>(height);
    opts.pixelRatio = pixelRatio > 0 ? pixelRatio : 1.0;
    auto res = hm_guest_registry_attach_surface(static_cast<uint64_t>(handle), opts);
    ANativeWindow_release(win);
    return env->NewStringUTF(SurfaceResultToJson(res).c_str());
}

JNIEXPORT jboolean JNICALL
Java_org_harmonios_android_NativeBridge_stopGuest(JNIEnv *, jobject, jlong handle)
{
    return hm_guest_registry_stop(static_cast<uint64_t>(handle)) ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT jstring JNICALL
Java_org_harmonios_android_NativeBridge_getGuestState(
    JNIEnv *env, jobject, jlong handle, jboolean sampleRoot)
{
    std::string json = hm_guest_registry_state(
        static_cast<uint64_t>(handle), sampleRoot == JNI_TRUE);
    return env->NewStringUTF(json.c_str());
}

JNIEXPORT jboolean JNICALL
Java_org_harmonios_android_NativeBridge_dispatchTouch(
    JNIEnv *, jobject, jlong handle, jint type, jdouble x, jdouble y)
{
    return hm_guest_registry_touch(static_cast<uint64_t>(handle), type, x, y)
        ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT void JNICALL
Java_org_harmonios_android_NativeBridge_setSafeArea(
    JNIEnv *, jobject, jlong handle, jdouble top, jdouble left, jdouble bottom, jdouble right)
{
    hm_guest_registry_safe_area(static_cast<uint64_t>(handle), top, left, bottom, right);
}

JNIEXPORT jboolean JNICALL
Java_org_harmonios_android_NativeBridge_setInterfaceStyle(
    JNIEnv *, jobject, jlong handle, jint style)
{
    return hm_guest_registry_set_interface_style(static_cast<uint64_t>(handle), style)
        ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT void JNICALL
Java_org_harmonios_android_NativeBridge_setLiquidGlassEnabled(
    JNIEnv *, jobject, jboolean enabled)
{
    hm_liquidGlassEnabled.store(enabled == JNI_TRUE, std::memory_order_release);
}

JNIEXPORT jboolean JNICALL
Java_org_harmonios_android_NativeBridge_setGuestVisible(
    JNIEnv *, jobject, jlong handle, jboolean visible)
{
    return hm_guest_registry_set_visible(static_cast<uint64_t>(handle), visible == JNI_TRUE).success
        ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT jboolean JNICALL
Java_org_harmonios_android_NativeBridge_getTextFocus(JNIEnv *, jobject, jlong handle)
{
    return hm_guest_registry_text_focus(static_cast<uint64_t>(handle)) ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT jboolean JNICALL
Java_org_harmonios_android_NativeBridge_dispatchText(
    JNIEnv *env, jobject, jlong handle, jint operation, jstring jText, jint count)
{
    const std::string text = FromJString(env, jText);
    return hm_guest_registry_text_input(static_cast<uint64_t>(handle), operation, text, count)
        ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT jstring JNICALL
Java_org_harmonios_android_NativeBridge_pollWebViews(JNIEnv *env, jobject, jlong handle)
{
    return env->NewStringUTF(hm_guest_registry_poll_webviews(static_cast<uint64_t>(handle)).c_str());
}

JNIEXPORT jboolean JNICALL
Java_org_harmonios_android_NativeBridge_postWebViewEvent(
    JNIEnv *env, jobject, jlong handle, jstring jType, jint webViewId, jint evalId,
    jstring jArg1, jstring jArg2, jstring jArg3, jint flags)
{
    const bool ok = hm_guest_registry_webview_event(
        static_cast<uint64_t>(handle),
        FromJString(env, jType),
        static_cast<uint32_t>(webViewId),
        static_cast<uint32_t>(evalId),
        FromJString(env, jArg1),
        FromJString(env, jArg2),
        FromJString(env, jArg3),
        static_cast<uint32_t>(flags));
    return ok ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT jstring JNICALL
Java_org_harmonios_android_NativeBridge_pollDocumentPicker(JNIEnv *env, jobject, jlong handle)
{
    char buf[2048] {};
    hm_docpicker_poll_request(static_cast<uint64_t>(handle), buf, sizeof(buf));
    return env->NewStringUTF(buf);
}

JNIEXPORT jboolean JNICALL
Java_org_harmonios_android_NativeBridge_postDocumentPickerResult(
    JNIEnv *env, jobject, jlong handle, jlong requestId, jboolean cancelled, jstring jPathsJson)
{
    const std::string pathsJson = FromJString(env, jPathsJson);
    return hm_docpicker_post_result(
        static_cast<uint64_t>(handle),
        static_cast<uint64_t>(requestId),
        cancelled == JNI_TRUE,
        pathsJson.c_str()) ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT jstring JNICALL
Java_org_harmonios_android_NativeBridge_pollShare(JNIEnv *env, jobject, jlong handle)
{
    char buf[8192] {};
    hm_share_poll_request(static_cast<uint64_t>(handle), buf, sizeof(buf));
    return env->NewStringUTF(buf);
}

JNIEXPORT jboolean JNICALL
Java_org_harmonios_android_NativeBridge_postShareResult(
    JNIEnv *, jobject, jlong handle, jlong requestId, jboolean completed)
{
    return hm_share_post_result(
        static_cast<uint64_t>(handle),
        static_cast<uint64_t>(requestId),
        completed == JNI_TRUE) ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT jboolean JNICALL
Java_org_harmonios_android_NativeBridge_postOpenUrl(
    JNIEnv *env, jobject, jlong handle, jstring jUrl)
{
    const std::string url = FromJString(env, jUrl);
    return hm_share_post_open_url(static_cast<uint64_t>(handle), url.c_str())
        ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT jstring JNICALL
Java_org_harmonios_android_NativeBridge_pollHttpRequests(JNIEnv *env, jobject, jlong handle)
{
    std::vector<char> buf(256 * 1024, '\0');
    hm_urlsession_poll_requests(static_cast<uint64_t>(handle), buf.data(), buf.size());
    return env->NewStringUTF(buf.data());
}

JNIEXPORT jboolean JNICALL
Java_org_harmonios_android_NativeBridge_postHttpResponse(
    JNIEnv *env, jobject, jlong handle, jlong requestId, jint statusCode,
    jstring jHeadersJson, jbyteArray jBodyBytes, jint errorCode, jstring jErrorMsg)
{
    const std::string headersJson = FromJString(env, jHeadersJson);
    const std::string errorMsg = FromJString(env, jErrorMsg);
    jbyte *bodyPtr = nullptr;
    jsize bodyLen = 0;
    if (jBodyBytes) {
        bodyLen = env->GetArrayLength(jBodyBytes);
        if (bodyLen > 0) {
            bodyPtr = env->GetByteArrayElements(jBodyBytes, nullptr);
        }
    }
    const bool ok = hm_urlsession_post_response(
        static_cast<uint64_t>(handle),
        static_cast<uint64_t>(requestId),
        statusCode,
        headersJson.c_str(),
        reinterpret_cast<const uint8_t *>(bodyPtr),
        static_cast<size_t>(bodyLen > 0 ? bodyLen : 0),
        errorCode,
        errorMsg.c_str());
    if (bodyPtr) {
        env->ReleaseByteArrayElements(jBodyBytes, bodyPtr, JNI_ABORT);
    }
    return ok ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT jint JNICALL
Java_org_harmonios_android_NativeBridge_pollHapticsDurationMs(JNIEnv *, jobject)
{
    return hm_haptics_poll_duration_ms();
}

JNIEXPORT jboolean JNICALL
Java_org_harmonios_android_NativeBridge_isSwapchainLandscape(JNIEnv *, jobject)
{
    return hm_metal_objc_swapchain_is_landscape() ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT jstring JNICALL
Java_org_harmonios_android_NativeBridge_startIosSimulator(
    JNIEnv *env, jobject, jstring jIosRoot, jstring jHostFilesDir,
    jint width, jint height, jint ppi, jint refreshHz)
{
    HmIosSimulatorConfig cfg;
    cfg.iosRoot = FromJString(env, jIosRoot);
    cfg.hostFilesDir = FromJString(env, jHostFilesDir);
    if (width > 0) cfg.width = static_cast<uint32_t>(width);
    if (height > 0) cfg.height = static_cast<uint32_t>(height);
    if (ppi > 0) cfg.ppi = static_cast<uint32_t>(ppi);
    if (refreshHz > 0) cfg.refreshHz = static_cast<uint32_t>(refreshHz);
    if (!cfg.iosRoot.empty()) {
        setenv("HM_SYSROOT", cfg.iosRoot.c_str(), 1);
    }
    if (!cfg.hostFilesDir.empty()) {
        std::string cacheDir = cfg.hostFilesDir + "/cache";
        mkdir(cacheDir.c_str(), 0755);
        setenv("XDG_CACHE_HOME", cacheDir.c_str(), 1);
    }
    std::string error;
    const bool ok = hm_ios_simulator_start(cfg, error);
    std::string out = "{\"success\":";
    out += ok ? "true" : "false";
    out += ",\"error\":\"";
    for (char c : error) {
        if (c == '"' || c == '\\') out.push_back('\\');
        out.push_back(c);
    }
    out += "\"}";
    return env->NewStringUTF(out.c_str());
}

JNIEXPORT jboolean JNICALL
Java_org_harmonios_android_NativeBridge_stopIosSimulator(JNIEnv *, jobject)
{
    hm_ios_simulator_stop();
    return JNI_TRUE;
}

JNIEXPORT void JNICALL
Java_org_harmonios_android_NativeBridge_dispatchIosSimulatorTouch(
    JNIEnv *, jobject, jint finger, jint phase, jfloat normX, jfloat normY, jlong timeNs)
{
    hm_ios_simulator_touch(
        static_cast<uint32_t>(finger),
        static_cast<uint32_t>(phase),
        normX,
        normY,
        timeNs > 0 ? static_cast<uint64_t>(timeNs) : 0ULL);
}

JNIEXPORT void JNICALL
Java_org_harmonios_android_NativeBridge_dispatchIosSimulatorButton(
    JNIEnv *, jobject, jint usagePage, jint usage, jboolean down, jlong timeNs)
{
    hm_ios_simulator_button(
        static_cast<uint32_t>(usagePage),
        static_cast<uint32_t>(usage),
        down == JNI_TRUE,
        timeNs > 0 ? static_cast<uint64_t>(timeNs) : 0ULL);
}

JNIEXPORT void JNICALL
Java_org_harmonios_android_NativeBridge_setIosSimulatorBattery(
    JNIEnv *, jobject, jint percent, jboolean charging, jboolean external)
{
    if (percent > 0) {
        hm_ios_simulator_set_battery(
            static_cast<uint32_t>(percent),
            charging == JNI_TRUE,
            external == JNI_TRUE);
    }
}

JNIEXPORT void JNICALL
Java_org_harmonios_android_NativeBridge_setIosSimulatorMicPermission(
    JNIEnv *, jobject, jboolean granted)
{
    hm_vpm_hw_set_mic_permission(granted == JNI_TRUE);
}

JNIEXPORT void JNICALL
Java_org_harmonios_android_NativeBridge_setIosSimulatorBluetoothState(
    JNIEnv *, jobject, jint cbState, jboolean poweredOn)
{
    hm_vpm_hw_set_bluetooth_state(static_cast<uint32_t>(cbState), poweredOn == JNI_TRUE);
}

JNIEXPORT jfloat JNICALL
Java_org_harmonios_android_NativeBridge_getIosSimulatorBrightness(JNIEnv *, jobject)
{
    uint64_t seq = 0;
    return hm_vpm_hw_get_brightness(&seq);
}

JNIEXPORT void JNICALL
Java_org_harmonios_android_NativeBridge_setIosSimulatorLocation(
    JNIEnv *env, jobject, jdouble lat, jdouble lon, jdouble alt, jdouble acc,
    jdouble speed, jdouble course, jlong timestampMs,
    jstring jCity, jstring jState, jstring jCountry, jstring jCountryCode)
{
    const std::string city = FromJString(env, jCity);
    const std::string state = FromJString(env, jState);
    const std::string country = FromJString(env, jCountry);
    const std::string countryCode = FromJString(env, jCountryCode);
    hm_ios_simulator_set_host_location(
        lat, lon, alt, acc, speed, course, static_cast<int64_t>(timestampMs),
        city.c_str(), state.c_str(), country.c_str(), countryCode.c_str(),
        "", "", "");
}

JNIEXPORT jboolean JNICALL
Java_org_harmonios_android_NativeBridge_openIosSimulatorApp(
    JNIEnv *env, jobject, jstring jBundleId)
{
    const std::string bundleId = FromJString(env, jBundleId);
    if (bundleId.empty()) return JNI_FALSE;
    return hm_ios_simulator_open_app(bundleId) ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT jstring JNICALL
Java_org_harmonios_android_NativeBridge_getIosSimulatorStatus(JNIEnv *env, jobject)
{
    return env->NewStringUTF(hm_ios_simulator_status_json().c_str());
}

JNIEXPORT jboolean JNICALL
Java_org_harmonios_android_NativeBridge_isIosSimulatorLandscape(JNIEnv *, jobject)
{
    return hm_ios_simulator_is_landscape() ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT jint JNICALL
Java_org_harmonios_android_NativeBridge_runConverterImportIpsw(
    JNIEnv *env, jobject, jstring jCliPath, jint ipswFd, jstring jSysrootDir, jstring jLogPath)
{
    const std::string cliPath = FromJString(env, jCliPath);
    const std::string sysrootDir = FromJString(env, jSysrootDir);
    const std::string logPath = FromJString(env, jLogPath);
    if (cliPath.empty() || ipswFd < 0 || sysrootDir.empty() || logPath.empty()) {
        return -1;
    }

    const int logFd = open(logPath.c_str(), O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC, 0644);
    if (logFd < 0) {
        return -2;
    }

    const pid_t pid = fork();
    if (pid < 0) {
        close(logFd);
        return -3;
    }
    if (pid == 0) {
        // Child process: expose the SAF ParcelFileDescriptor at FD 3 without FD_CLOEXEC
        // so libhm_converter_cli.so can seek directly inside /proc/self/fd/3 with zero 8 GB copy.
        if (ipswFd != 3) {
            dup2(ipswFd, 3);
        }
        fcntl(3, F_SETFD, 0);
        dup2(logFd, STDOUT_FILENO);
        dup2(logFd, STDERR_FILENO);
        close(logFd);
        execl(cliPath.c_str(), cliPath.c_str(), "import-ipsw", "/proc/self/fd/3", sysrootDir.c_str(), nullptr);
        _exit(127);
    }

    close(logFd);
    int status = 0;
    while (waitpid(pid, &status, 0) < 0 && errno == EINTR) {}
    if (WIFEXITED(status)) return WEXITSTATUS(status);
    if (WIFSIGNALED(status)) return 128 + WTERMSIG(status);
    return -4;
}

} // extern "C"
