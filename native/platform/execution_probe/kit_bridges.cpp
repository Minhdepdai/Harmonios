#include "kit_bridges.h"
#include "scene.h"
#include "session_state.h"
#include "internal.h"
#include "../guest_registry.h"

#include <atomic>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <dirent.h>
#include <dlfcn.h>
#include <mutex>
#include <string>
#include <sys/stat.h>
#include <unordered_map>
#include <unordered_set>

#if defined(__OHOS__)
#include <sensors/vibrator.h>
#include <ohaudio/native_audio_session_manager.h>
#include <network/netmanager/net_connection.h>
#include <NotificationKit/notification.h>
#include <LocationKit/oh_location.h>
#include <sensors/oh_sensor.h>
#endif

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe {
namespace {

struct GuestBlockLiteral {
    void *isa;
    int32_t flags;
    int32_t reserved;
    void *invoke;
    void *descriptor;
};

// ============================================================================
// HarmonyOS Native NDK Dynamic Loaders (dlopen, zero link-time dependency)
// ============================================================================

struct HarmonyKitBackend {
    std::once_flag initOnce;

    // Vibrator (libohvibrator.z.so)
    using VibratorPlayFn = int32_t (*)(int32_t duration,
#if defined(__OHOS__)
        Vibrator_Attribute attribute
#else
        uint64_t attribute
#endif
    );
    using VibratorCancelFn = int32_t (*)();
    VibratorPlayFn vibratorPlay = nullptr;
    VibratorCancelFn vibratorCancel = nullptr;

    // AudioSessionManager (libohaudio.so)
    using GetAudioSessionMgrFn = int32_t (*)(void **mgr);
    using ActivateAudioSessionFn = int32_t (*)(void *mgr, const void *strategy);
    using DeactivateAudioSessionFn = int32_t (*)(void *mgr);
    GetAudioSessionMgrFn getAudioSessionMgr = nullptr;
    ActivateAudioSessionFn activateAudioSession = nullptr;
    DeactivateAudioSessionFn deactivateAudioSession = nullptr;
    void *audioSessionMgr = nullptr;

    // Notification (libohnotification.so)
    using IsNotificationEnabledFn = bool (*)();
    IsNotificationEnabledFn isNotificationEnabled = nullptr;

    // Location (liblocation_ndk.so)
    using IsLocatingEnabledFn = int32_t (*)(bool *enabled);
    IsLocatingEnabledFn isLocatingEnabled = nullptr;

    // Sensors (libohsensor.so)
    using SensorGetInfosFn = int32_t (*)(void **infos, uint32_t *count);
    SensorGetInfosFn sensorGetInfos = nullptr;
    bool sensorsProbed = false;
    bool hasAnySensor = false;

    // NetConn (libnet_connection.so)
    using HasDefaultNetFn = int32_t (*)(int32_t *hasDefaultNet);
    using IsDefaultNetMeteredFn = int32_t (*)(int32_t *isMetered);
    HasDefaultNetFn hasDefaultNet = nullptr;
    IsDefaultNetMeteredFn isDefaultNetMetered = nullptr;

    // AVCodec Kit (libnative_media_codecbase.so + libnative_media_vdec.so)
    // Hardware video decode capability & decoder lifecycle for VideoToolbox bridge.
    using AvGetCapByCatFn = void *(*)(const char *mime, bool isEncoder, int32_t category);
    using AvCapIsHwFn = bool (*)(void *cap);
    using AvCapGetNameFn = const char *(*)(void *cap);
    using AvVdecCreateByMimeFn = void *(*)(const char *mime);
    using AvVdecDestroyFn = int32_t (*)(void *codec);
    AvGetCapByCatFn avGetCapByCategory = nullptr;
    AvCapIsHwFn avCapIsHardware = nullptr;
    AvCapGetNameFn avCapGetName = nullptr;
    AvVdecCreateByMimeFn avVdecCreateByMime = nullptr;
    AvVdecDestroyFn avVdecDestroy = nullptr;
    bool hwAvcDecode = false;
    bool hwHevcDecode = false;
    bool hwVp9Decode = false;
    bool hwAv1Decode = false;

    void EnsureLoaded()
    {
        std::call_once(initOnce, [this]() {
            if (void *h = dlopen("libohvibrator.z.so", RTLD_LAZY | RTLD_LOCAL)) {
                vibratorPlay = reinterpret_cast<VibratorPlayFn>(dlsym(h, "OH_Vibrator_PlayVibration"));
                vibratorCancel = reinterpret_cast<VibratorCancelFn>(dlsym(h, "OH_Vibrator_Cancel"));
            }
            if (void *h = dlopen("libohaudio.so", RTLD_LAZY | RTLD_LOCAL)) {
                getAudioSessionMgr = reinterpret_cast<GetAudioSessionMgrFn>(
                    dlsym(h, "OH_AudioManager_GetAudioSessionManager"));
                activateAudioSession = reinterpret_cast<ActivateAudioSessionFn>(
                    dlsym(h, "OH_AudioSessionManager_ActivateAudioSession"));
                deactivateAudioSession = reinterpret_cast<DeactivateAudioSessionFn>(
                    dlsym(h, "OH_AudioSessionManager_DeactivateAudioSession"));
            }
            if (void *h = dlopen("libohnotification.so", RTLD_LAZY | RTLD_LOCAL)) {
                isNotificationEnabled = reinterpret_cast<IsNotificationEnabledFn>(
                    dlsym(h, "OH_Notification_IsNotificationEnabled"));
            }
            if (void *h = dlopen("liblocation_ndk.so", RTLD_LAZY | RTLD_LOCAL)) {
                isLocatingEnabled = reinterpret_cast<IsLocatingEnabledFn>(
                    dlsym(h, "OH_Location_IsLocatingEnabled"));
            }
            if (void *h = dlopen("libohsensor.so", RTLD_LAZY | RTLD_LOCAL)) {
                sensorGetInfos = reinterpret_cast<SensorGetInfosFn>(dlsym(h, "OH_Sensor_GetInfos"));
            }
            if (void *h = dlopen("libnet_connection.so", RTLD_LAZY | RTLD_LOCAL)) {
                hasDefaultNet = reinterpret_cast<HasDefaultNetFn>(dlsym(h, "OH_NetConn_HasDefaultNet"));
                isDefaultNetMetered = reinterpret_cast<IsDefaultNetMeteredFn>(
                    dlsym(h, "OH_NetConn_IsDefaultNetMetered"));
            }
            if (void *h = dlopen("libnative_media_codecbase.so", RTLD_LAZY | RTLD_LOCAL)) {
                avGetCapByCategory = reinterpret_cast<AvGetCapByCatFn>(
                    dlsym(h, "OH_AVCodec_GetCapabilityByCategory"));
                avCapIsHardware = reinterpret_cast<AvCapIsHwFn>(dlsym(h, "OH_AVCapability_IsHardware"));
                avCapGetName = reinterpret_cast<AvCapGetNameFn>(dlsym(h, "OH_AVCapability_GetName"));
            }
            if (void *h = dlopen("libnative_media_vdec.so", RTLD_LAZY | RTLD_LOCAL)) {
                avVdecCreateByMime = reinterpret_cast<AvVdecCreateByMimeFn>(
                    dlsym(h, "OH_VideoDecoder_CreateByMime"));
                avVdecDestroy = reinterpret_cast<AvVdecDestroyFn>(dlsym(h, "OH_VideoDecoder_Destroy"));
            }
            if (avGetCapByCategory) {
                auto probeHw = [&](const char *mime) -> bool {
                    void *cap = avGetCapByCategory(mime, false, 0 /* HARDWARE */);
                    if (!cap) return false;
                    return avCapIsHardware ? avCapIsHardware(cap) : true;
                };
                hwAvcDecode = probeHw("video/avc");
                hwHevcDecode = probeHw("video/hevc");
                hwVp9Decode = probeHw("video/x-vnd.on2.vp9");
                hwAv1Decode = probeHw("video/av01");
            }
            int32_t netOnline = 0;
            if (hasDefaultNet) hasDefaultNet(&netOnline);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosKits",
                "NDK backends: vibrator=%{public}d audio=%{public}d notif=%{public}d loc=%{public}d sensor=%{public}d net=%{public}d (online=%{public}d) avcodec=%{public}d (hw avc=%{public}d hevc=%{public}d vp9=%{public}d av1=%{public}d)",
                vibratorPlay != nullptr, activateAudioSession != nullptr,
                isNotificationEnabled != nullptr, isLocatingEnabled != nullptr,
                sensorGetInfos != nullptr, hasDefaultNet != nullptr, netOnline,
                (avGetCapByCategory != nullptr && avVdecCreateByMime != nullptr),
                hwAvcDecode, hwHevcDecode, hwVp9Decode, hwAv1Decode);
        });
    }

    void Vibrate(int32_t durationMs, bool isNotification)
    {
        EnsureLoaded();
        if (!vibratorPlay || durationMs <= 0) return;
#if defined(__OHOS__)
        Vibrator_Attribute attr {};
        attr.usage = isNotification ? VIBRATOR_USAGE_NOTIFICATION : VIBRATOR_USAGE_TOUCH;
        vibratorPlay(durationMs, attr);
#else
        (void)isNotification;
#endif
    }

    bool SetAudioSessionActive(bool active)
    {
        EnsureLoaded();
        if (!getAudioSessionMgr || !activateAudioSession || !deactivateAudioSession) return true;
        if (!audioSessionMgr) {
            void *mgr = nullptr;
            if (getAudioSessionMgr(&mgr) == 0 && mgr) {
                audioSessionMgr = mgr;
            }
        }
        if (!audioSessionMgr) return true;
#if defined(__OHOS__)
        if (active) {
            OH_AudioSession_Strategy strategy {};
            strategy.concurrencyMode = CONCURRENCY_MIX_WITH_OTHERS;
            activateAudioSession(audioSessionMgr, &strategy);
        } else {
            deactivateAudioSession(audioSessionMgr);
        }
#else
        (void)active;
#endif
        return true;
    }

    bool QueryNotificationEnabled()
    {
        EnsureLoaded();
        if (isNotificationEnabled) return isNotificationEnabled();
        return true;
    }

    bool QueryLocationEnabled()
    {
        EnsureLoaded();
        if (isLocatingEnabled) {
            bool enabled = false;
            if (isLocatingEnabled(&enabled) == 0) return enabled;
        }
        return false;
    }

    bool QuerySensorsAvailable()
    {
        EnsureLoaded();
        if (!sensorsProbed) {
            sensorsProbed = true;
            if (sensorGetInfos) {
                uint32_t count = 0;
                if (sensorGetInfos(nullptr, &count) == 0 && count > 0) {
                    hasAnySensor = true;
                }
            }
        }
        return hasAnySensor;
    }
};

HarmonyKitBackend &KitBackend()
{
    static HarmonyKitBackend backend;
    return backend;
}

// ============================================================================
// Guest ObjC Helpers
// ============================================================================

struct KitHooksState {
    uint64_t cacheBase = 0;
    bool haptics = false;
    bool audioSession = false;
    bool userNotifications = false;
    bool coreLocation = false;
    bool coreMotion = false;
    bool cloudKit = false;
    bool coreData = false;
    bool photos = false;
    bool localAuth = false;
    bool storeKit = false;
    bool bluetooth = false;
    bool userDefaults = false;
    bool fileCoordinator = false;
    bool provisioningProfile = false;
    bool openGLES = false;

    void *origAddPersistentStore = nullptr;
    void *origCloudKitLoadStores = nullptr;
    void *origSetCloudKitOptions = nullptr;
    void *origUserDefaultsObjectForKey = nullptr;
    void *origUserDefaultsSetObjectForKey = nullptr;
    void *origUserDefaultsRemoveObjectForKey = nullptr;
    void *origUserDefaultsBoolForKey = nullptr;
    void *origUserDefaultsIntegerForKey = nullptr;
    void *origUserDefaultsDoubleForKey = nullptr;
    void *origUserDefaultsFloatForKey = nullptr;
    void *origUserDefaultsStringForKey = nullptr;
    void *origUserDefaultsArrayForKey = nullptr;
    void *origUserDefaultsDictionaryForKey = nullptr;
    void *origUserDefaultsDataForKey = nullptr;
    void *origUserDefaultsStringArrayForKey = nullptr;
};

std::mutex gKitHooksMutex;
KitHooksState gKitHooks;

struct UserDefaultsSuiteStore {
    void *dict = nullptr; // retained guest NSMutableDictionary*
    std::unordered_set<std::string> removedKeys;
    std::string guestPlistPath;
};

std::recursive_mutex gUserDefaultsMutex;
std::unordered_map<std::string, UserDefaultsSuiteStore> gUserDefaultsSuites;
thread_local int gUserDefaultsBridgeDepth = 0;

struct UserDefaultsDepthGuard {
    UserDefaultsDepthGuard() { ++gUserDefaultsBridgeDepth; }
    ~UserDefaultsDepthGuard() { --gUserDefaultsBridgeDepth; }
};

template <typename Fn>
void WithSigSafeUserDefaultsLock(Fn &&fn)
{
    gUserDefaultsMutex.lock();
    const int savedDepth = gUserDefaultsBridgeDepth;
    sigjmp_buf guardJump {};
    auto *savedProbe = activeProbe;
    activeProbe = &guardJump;
    if (sigsetjmp(guardJump, 1) == 0) {
        fn();
        activeProbe = savedProbe;
        gUserDefaultsBridgeDepth = savedDepth;
        gUserDefaultsMutex.unlock();
    } else {
        activeProbe = savedProbe;
        gUserDefaultsBridgeDepth = savedDepth;
        gUserDefaultsMutex.unlock();
        if (savedProbe) siglongjmp(*savedProbe, 1);
    }
}

std::string GuestStringToUtf8(const GuestSceneCalls &calls, void *nsStr)
{
    if (!nsStr) return {};
    const auto *utf8 = reinterpret_cast<const char *>(calls.callObject(nsStr, "UTF8String"));
    return utf8 ? std::string(utf8) : std::string();
}

void *Utf8ToGuestString(const GuestSceneCalls &calls, const char *str)
{
    if (!str) return nullptr;
    void *cls = calls.getClass("NSString");
    if (!cls) return nullptr;
    void *imp = calls.lookup(cls, "stringWithUTF8String:");
    if (!imp) return nullptr;
    using Fn = void *(*)(void *, void *, const char *);
    return reinterpret_cast<Fn>(imp)(cls, calls.selector("stringWithUTF8String:"), str);
}

void *CreateGuestNSError(const GuestSceneCalls &calls, const char *domain, int64_t code)
{
    void *cls = calls.getClass("NSError");
    if (!cls) return nullptr;
    void *imp = calls.lookup(cls, "errorWithDomain:code:userInfo:");
    if (!imp) return nullptr;
    using Fn = void *(*)(void *, void *, void *, int64_t, void *);
    void *domStr = Utf8ToGuestString(calls, domain);
    return reinterpret_cast<Fn>(imp)(cls, calls.selector("errorWithDomain:code:userInfo:"), domStr, code, nullptr);
}

void *CreateGuestEmptyArray(const GuestSceneCalls &calls)
{
    void *cls = calls.getClass("NSArray");
    return cls ? calls.callObject(cls, "array") : nullptr;
}

void *SwizzleInstanceMethod(GuestSceneCalls &calls, void *cls, const char *selName, void *newImp)
{
    if (!cls || !selName || !newImp) return nullptr;
    using GetMethod = void *(*)(void *, void *);
    using SetImp = void *(*)(void *, void *);
    const auto getMethod = reinterpret_cast<GetMethod>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto setImp = reinterpret_cast<SetImp>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!getMethod || !setImp) return nullptr;
    void *sel = calls.selector(selName);
    if (!sel) return nullptr;
    void *m = getMethod(cls, sel);
    if (!m) return nullptr;
    SyncCurrentGuestX18();
    void *orig = setImp(m, newImp);
    return reinterpret_cast<void *>(hm_pac_strip_instruction(reinterpret_cast<uint64_t>(orig)));
}

void *SwizzleClassMethod(GuestSceneCalls &calls, void *cls, const char *selName, void *newImp)
{
    if (!cls || !selName || !newImp) return nullptr;
    using GetObjCls = void *(*)(void *);
    using GetMethod = void *(*)(void *, void *);
    using SetImp = void *(*)(void *, void *);
    const auto getObjCls = reinterpret_cast<GetObjCls>(GuestObjcRuntimeSymbol("_object_getClass"));
    const auto getInstMethod = reinterpret_cast<GetMethod>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto getClsMethod = reinterpret_cast<GetMethod>(GuestObjcRuntimeSymbol("_class_getClassMethod"));
    const auto setImp = reinterpret_cast<SetImp>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!setImp) return nullptr;
    void *sel = calls.selector(selName);
    if (!sel) return nullptr;
    SyncCurrentGuestX18();
    void *m = nullptr;
    if (getObjCls && getInstMethod) {
        if (void *meta = getObjCls(cls)) {
            m = getInstMethod(meta, sel);
        }
    }
    if (!m && getClsMethod) {
        m = getClsMethod(cls, sel);
    }
    if (!m) return nullptr;
    void *orig = setImp(m, newImp);
    return reinterpret_cast<void *>(hm_pac_strip_instruction(reinterpret_cast<uint64_t>(orig)));
}

void InvokeBlockVoidPtr(void *block, void *arg1)
{
    if (!block) return;
    auto *lit = static_cast<GuestBlockLiteral *>(block);
    uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
    if (!fnAddr) return;
    SyncCurrentGuestX18();
    using Fn = void (*)(void *, void *);
    reinterpret_cast<Fn>(fnAddr)(block, arg1);
}

void InvokeBlockTwoPtrs(void *block, void *arg1, void *arg2)
{
    if (!block) return;
    auto *lit = static_cast<GuestBlockLiteral *>(block);
    uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
    if (!fnAddr) return;
    SyncCurrentGuestX18();
    using Fn = void (*)(void *, void *, void *);
    reinterpret_cast<Fn>(fnAddr)(block, arg1, arg2);
}

void InvokeBlockBoolPtr(void *block, bool arg1, void *arg2)
{
    if (!block) return;
    auto *lit = static_cast<GuestBlockLiteral *>(block);
    uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
    if (!fnAddr) return;
    SyncCurrentGuestX18();
    using Fn = void (*)(void *, bool, void *);
    reinterpret_cast<Fn>(fnAddr)(block, arg1, arg2);
}

void InvokeBlockInt64Ptr(void *block, int64_t arg1, void *arg2)
{
    if (!block) return;
    auto *lit = static_cast<GuestBlockLiteral *>(block);
    uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
    if (!fnAddr) return;
    SyncCurrentGuestX18();
    using Fn = void (*)(void *, int64_t, void *);
    reinterpret_cast<Fn>(fnAddr)(block, arg1, arg2);
}

void InvokeBlockInt64(void *block, int64_t arg1)
{
    if (!block) return;
    auto *lit = static_cast<GuestBlockLiteral *>(block);
    uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
    if (!fnAddr) return;
    SyncCurrentGuestX18();
    using Fn = void (*)(void *, int64_t);
    reinterpret_cast<Fn>(fnAddr)(block, arg1);
}

// ============================================================================
// 1. Haptics (UIKit Feedback Generators & CoreHaptics -> OH_Vibrator)
// ============================================================================

void HookImpactOccurred(void *, void *)
{
    GuestX18Guard guard;
    KitBackend().Vibrate(15, false);
}

void HookImpactOccurredIntensity(void *, void *, double intensity)
{
    GuestX18Guard guard;
    int32_t ms = intensity > 0.7 ? 25 : (intensity > 0.3 ? 15 : 8);
    KitBackend().Vibrate(ms, false);
}

void HookNotificationOccurred(void *, void *, int64_t type)
{
    GuestX18Guard guard;
    // 0=Success, 1=Warning, 2=Error
    int32_t ms = (type == 2) ? 40 : ((type == 1) ? 28 : 18);
    KitBackend().Vibrate(ms, true);
}

void HookSelectionChanged(void *, void *)
{
    GuestX18Guard guard;
    KitBackend().Vibrate(10, false);
}

void HookNoopVoid(void *, void *)
{
    GuestX18Guard guard;
}

bool HookHapticStartAndReturnError(void *, void *, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return true;
}

void HookHapticCompletionSuccess(void *, void *, void *completion)
{
    GuestX18Guard guard;
    if (completion) InvokeBlockVoidPtr(completion, nullptr);
}

// ============================================================================
// 2. AVAudioSession (-> OH_AudioSessionManager)
// ============================================================================

bool HookAudioSessionSetActive(void *, void *, bool active, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return KitBackend().SetAudioSessionActive(active);
}

bool HookAudioSessionSetActiveOpts(void *, void *, bool active, uint64_t, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return KitBackend().SetAudioSessionActive(active);
}

bool HookAudioSessionSetCategory1(void *, void *, void *, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return true;
}

bool HookAudioSessionSetCategory2(void *, void *, void *, uint64_t, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return true;
}

bool HookAudioSessionSetCategory3(void *, void *, void *, void *, uint64_t, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return true;
}

bool HookAudioSessionSetCategory4(void *, void *, void *, void *, uint64_t, uint64_t, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return true;
}

bool HookAudioSessionSetMode(void *, void *, void *, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return true;
}

bool HookAudioSessionOverridePort(void *, void *, uint64_t, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return true;
}

bool HookAudioSessionSetDoubleErr(void *, void *, double, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return true;
}

bool HookAudioSessionSetIntErr(void *, void *, int64_t, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return true;
}

bool HookAudioSessionSetBoolErr(void *, void *, bool, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return true;
}

void *HookAudioSessionCategory(void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    return Utf8ToGuestString(calls, "AVAudioSessionCategoryPlayback");
}

void *HookAudioSessionMode(void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    return Utf8ToGuestString(calls, "AVAudioSessionModeDefault");
}

float HookAudioSessionVolume(void *, void *)
{
    GuestX18Guard guard;
    return 1.0f;
}

double HookAudioSessionSampleRate(void *, void *)
{
    GuestX18Guard guard;
    return 48000.0;
}

double HookAudioSessionBufferDuration(void *, void *)
{
    GuestX18Guard guard;
    return 0.005;
}

int64_t HookAudioSessionChannels(void *, void *)
{
    GuestX18Guard guard;
    return 2;
}

int64_t HookAudioSessionZeroInt(void *, void *)
{
    GuestX18Guard guard;
    return 0;
}

bool HookAudioSessionFalse(void *, void *)
{
    GuestX18Guard guard;
    return false;
}

void *HookAudioSessionEmptyArray(void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    return CreateGuestEmptyArray(calls);
}

void HookAudioSessionRequestPerm(void *, void *, void *block)
{
    GuestX18Guard guard;
    if (block) {
        using PermBlock = void (*)(void *, bool);
        struct BlockLit { void *isa; int32_t flags; int32_t reserved; void *invoke; };
        auto *lit = reinterpret_cast<BlockLit *>(block);
        if (lit && lit->invoke) {
            reinterpret_cast<PermBlock>(hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke)))(block, false);
        }
    }
}

uint64_t gStubAudioCacheBase = 0;
void *gStubAudioSession = nullptr;
void *gStubAudioRoute = nullptr;

bool HookAudioSessionIsKindOfClass(void *, void *, void *cls)
{
    GuestX18Guard guard;
    if (!cls) return false;
    GuestSceneCalls calls;
    void *avCls = calls.getClass("AVAudioSession");
    void *nsCls = calls.getClass("NSObject");
    return cls == avCls || cls == nsCls;
}

void *HookAudioRouteEmptyArray(void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    return CreateGuestEmptyArray(calls);
}

void *EnsureStubAudioRoute(GuestSceneCalls &calls)
{
    const uint64_t base = CurrentSession().g_guestBegin;
    if (gStubAudioCacheBase == base && gStubAudioRoute) return gStubAudioRoute;
    void *cls = calls.getClass("HMStubAudioSessionRoute");
    if (!cls) {
        using AllocClsFn = void *(*)(void *, const char *, size_t);
        using AddMethodFn = bool (*)(void *, void *, void *, const char *);
        using RegClsFn = void (*)(void *);
        const auto allocCls = reinterpret_cast<AllocClsFn>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
        const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
        const auto regCls = reinterpret_cast<RegClsFn>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
        if (!allocCls || !addMethod || !regCls) return nullptr;
        cls = allocCls(calls.getClass("NSObject"), "HMStubAudioSessionRoute", 0);
        if (!cls) return nullptr;
        addMethod(cls, calls.selector("inputs"), reinterpret_cast<void *>(&HookAudioRouteEmptyArray), "@@:");
        addMethod(cls, calls.selector("outputs"), reinterpret_cast<void *>(&HookAudioRouteEmptyArray), "@@:");
        regCls(cls);
    }
    void *obj = calls.callObject(calls.callObject(cls, "alloc"), "init");
    if (obj) calls.callObject(obj, "retain");
    gStubAudioRoute = obj;
    return obj;
}

void *HookAudioSessionCurrentRoute(void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    return EnsureStubAudioRoute(calls);
}

void *HookAudioSessionSharedInstance(void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    const uint64_t base = CurrentSession().g_guestBegin;
    if (gStubAudioCacheBase == base && gStubAudioSession) return gStubAudioSession;
    if (gStubAudioCacheBase != base) {
        gStubAudioSession = nullptr;
        gStubAudioRoute = nullptr;
        gStubAudioCacheBase = base;
    }
    EnsureStubAudioRoute(calls);
    void *cls = calls.getClass("HMStubAudioSession");
    if (!cls) {
        using AllocClsFn = void *(*)(void *, const char *, size_t);
        using AddMethodFn = bool (*)(void *, void *, void *, const char *);
        using RegClsFn = void (*)(void *);
        const auto allocCls = reinterpret_cast<AllocClsFn>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
        const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
        const auto regCls = reinterpret_cast<RegClsFn>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
        if (!allocCls || !addMethod || !regCls) return nullptr;
        cls = allocCls(calls.getClass("NSObject"), "HMStubAudioSession", 0);
        if (!cls) return nullptr;
        addMethod(cls, calls.selector("isKindOfClass:"), reinterpret_cast<void *>(&HookAudioSessionIsKindOfClass), "B@:#");
        addMethod(cls, calls.selector("setActive:error:"), reinterpret_cast<void *>(&HookAudioSessionSetActive), "B@:B^@");
        addMethod(cls, calls.selector("setActive:withOptions:error:"), reinterpret_cast<void *>(&HookAudioSessionSetActiveOpts), "B@:BQ^@");
        addMethod(cls, calls.selector("setCategory:error:"), reinterpret_cast<void *>(&HookAudioSessionSetCategory1), "B@:@^@");
        addMethod(cls, calls.selector("setCategory:withOptions:error:"), reinterpret_cast<void *>(&HookAudioSessionSetCategory2), "B@:@Q^@");
        addMethod(cls, calls.selector("setCategory:mode:options:error:"), reinterpret_cast<void *>(&HookAudioSessionSetCategory3), "B@:@@Q^@");
        addMethod(cls, calls.selector("setCategory:mode:routeSharingPolicy:options:error:"), reinterpret_cast<void *>(&HookAudioSessionSetCategory4), "B@:@@QQ^@");
        addMethod(cls, calls.selector("setMode:error:"), reinterpret_cast<void *>(&HookAudioSessionSetMode), "B@:@^@");
        addMethod(cls, calls.selector("overrideOutputAudioPort:error:"), reinterpret_cast<void *>(&HookAudioSessionOverridePort), "B@:Q^@");
        addMethod(cls, calls.selector("setPreferredSampleRate:error:"), reinterpret_cast<void *>(&HookAudioSessionSetDoubleErr), "B@:d^@");
        addMethod(cls, calls.selector("setPreferredIOBufferDuration:error:"), reinterpret_cast<void *>(&HookAudioSessionSetDoubleErr), "B@:d^@");
        addMethod(cls, calls.selector("setPreferredOutputNumberOfChannels:error:"), reinterpret_cast<void *>(&HookAudioSessionSetIntErr), "B@:q^@");
        addMethod(cls, calls.selector("setPreferredInputNumberOfChannels:error:"), reinterpret_cast<void *>(&HookAudioSessionSetIntErr), "B@:q^@");
        addMethod(cls, calls.selector("setAllowHapticsAndSystemSoundsDuringRecording:error:"), reinterpret_cast<void *>(&HookAudioSessionSetBoolErr), "B@:B^@");
        addMethod(cls, calls.selector("setPrefersNoInterruptionsFromSystemAlerts:error:"), reinterpret_cast<void *>(&HookAudioSessionSetBoolErr), "B@:B^@");
        addMethod(cls, calls.selector("category"), reinterpret_cast<void *>(&HookAudioSessionCategory), "@@:");
        addMethod(cls, calls.selector("mode"), reinterpret_cast<void *>(&HookAudioSessionMode), "@@:");
        addMethod(cls, calls.selector("categoryOptions"), reinterpret_cast<void *>(&HookAudioSessionZeroInt), "Q@:");
        addMethod(cls, calls.selector("routeSharingPolicy"), reinterpret_cast<void *>(&HookAudioSessionZeroInt), "Q@:");
        addMethod(cls, calls.selector("recordPermission"), reinterpret_cast<void *>(&HookAudioSessionZeroInt), "Q@:");
        addMethod(cls, calls.selector("outputVolume"), reinterpret_cast<void *>(&HookAudioSessionVolume), "f@:");
        addMethod(cls, calls.selector("sampleRate"), reinterpret_cast<void *>(&HookAudioSessionSampleRate), "d@:");
        addMethod(cls, calls.selector("preferredSampleRate"), reinterpret_cast<void *>(&HookAudioSessionSampleRate), "d@:");
        addMethod(cls, calls.selector("IOBufferDuration"), reinterpret_cast<void *>(&HookAudioSessionBufferDuration), "d@:");
        addMethod(cls, calls.selector("preferredIOBufferDuration"), reinterpret_cast<void *>(&HookAudioSessionBufferDuration), "d@:");
        addMethod(cls, calls.selector("outputLatency"), reinterpret_cast<void *>(&HookAudioSessionBufferDuration), "d@:");
        addMethod(cls, calls.selector("inputLatency"), reinterpret_cast<void *>(&HookAudioSessionBufferDuration), "d@:");
        addMethod(cls, calls.selector("outputNumberOfChannels"), reinterpret_cast<void *>(&HookAudioSessionChannels), "q@:");
        addMethod(cls, calls.selector("maximumOutputNumberOfChannels"), reinterpret_cast<void *>(&HookAudioSessionChannels), "q@:");
        addMethod(cls, calls.selector("preferredOutputNumberOfChannels"), reinterpret_cast<void *>(&HookAudioSessionChannels), "q@:");
        addMethod(cls, calls.selector("inputNumberOfChannels"), reinterpret_cast<void *>(&HookAudioSessionZeroInt), "q@:");
        addMethod(cls, calls.selector("maximumInputNumberOfChannels"), reinterpret_cast<void *>(&HookAudioSessionZeroInt), "q@:");
        addMethod(cls, calls.selector("isOtherAudioPlaying"), reinterpret_cast<void *>(&HookAudioSessionFalse), "B@:");
        addMethod(cls, calls.selector("secondaryAudioShouldBeSilencedHint"), reinterpret_cast<void *>(&HookAudioSessionFalse), "B@:");
        addMethod(cls, calls.selector("isInputAvailable"), reinterpret_cast<void *>(&HookAudioSessionFalse), "B@:");
        addMethod(cls, calls.selector("availableCategories"), reinterpret_cast<void *>(&HookAudioSessionEmptyArray), "@@:");
        addMethod(cls, calls.selector("availableModes"), reinterpret_cast<void *>(&HookAudioSessionEmptyArray), "@@:");
        addMethod(cls, calls.selector("availableInputs"), reinterpret_cast<void *>(&HookAudioSessionEmptyArray), "@@:");
        addMethod(cls, calls.selector("currentRoute"), reinterpret_cast<void *>(&HookAudioSessionCurrentRoute), "@@:");
        addMethod(cls, calls.selector("requestRecordPermission:"), reinterpret_cast<void *>(&HookAudioSessionRequestPerm), "v@:@?");
        regCls(cls);
    }
    void *obj = calls.callObject(calls.callObject(cls, "alloc"), "init");
    if (obj) calls.callObject(obj, "retain");
    gStubAudioSession = obj;
    return obj;
}

// ============================================================================
// 15. OpenGLES (EAGLContext) & GLKit (GLKView) compatibility bridge
// ============================================================================

std::mutex gEaglMutex;
std::unordered_map<void *, uint64_t> gEaglApis;
std::unordered_map<void *, void *> gGlkViewContexts;
thread_local void *gCurrentEaglContext = nullptr;
void *gCachedEaglSharegroup = nullptr;

void *HookEaglInitWithApi(void *self, void *, uint64_t api)
{
    GuestX18Guard guard;
    if (!self) return nullptr;
    {
        std::lock_guard<std::mutex> lock(gEaglMutex);
        gEaglApis[self] = api ? api : 2;
    }
    static std::atomic<unsigned> logs {0};
    if (logs.fetch_add(1, std::memory_order_relaxed) < 8) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosKits",
            "EAGLContext initWithAPI:%{public}llu bridged self=%{public}p",
            (unsigned long long)api, self);
    }
    return self;
}

void *HookEaglInitWithApiSharegroup(void *self, void *, uint64_t api, void *)
{
    return HookEaglInitWithApi(self, nullptr, api);
}

uint64_t HookEaglApi(void *self, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gEaglMutex);
    auto it = gEaglApis.find(self);
    return it != gEaglApis.end() ? it->second : 2;
}

void *HookEaglSharegroup(void *, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gEaglMutex);
    if (!gCachedEaglSharegroup) {
        GuestSceneCalls calls;
        if (void *sgCls = calls.getClass("EAGLSharegroup")) {
            gCachedEaglSharegroup = calls.callObject(sgCls, "alloc");
        } else if (void *objCls = calls.getClass("NSObject")) {
            gCachedEaglSharegroup = calls.callObject(calls.callObject(objCls, "alloc"), "init");
        }
    }
    return gCachedEaglSharegroup;
}

bool HookEaglSetCurrentContext(void *, void *, void *ctx)
{
    GuestX18Guard guard;
    gCurrentEaglContext = ctx;
    return true;
}

void *HookEaglCurrentContext(void *, void *)
{
    GuestX18Guard guard;
    return gCurrentEaglContext;
}

bool HookEaglReturnYes1(void *, void *, uint64_t)
{
    GuestX18Guard guard;
    return true;
}

bool HookEaglReturnYes2(void *, void *, uint64_t, void *)
{
    GuestX18Guard guard;
    return true;
}

bool HookEaglReturnNo(void *, void *)
{
    GuestX18Guard guard;
    return false;
}

void HookEaglSetBoolNoop(void *, void *, bool)
{
    GuestX18Guard guard;
}

void HookEaglDealloc(void *self, void *)
{
    GuestX18Guard guard;
    if (self) {
        std::lock_guard<std::mutex> lock(gEaglMutex);
        gEaglApis.erase(self);
        if (gCurrentEaglContext == self) gCurrentEaglContext = nullptr;
    }
    using FreeFn = void (*)(void *);
    if (const auto dispose = reinterpret_cast<FreeFn>(HmGuestObjcRuntimeSymbol("_object_dispose"))) {
        dispose(self);
    }
}

void HookGlkViewSetContext(void *self, void *, void *ctx)
{
    GuestX18Guard guard;
    if (!self) return;
    GuestSceneCalls calls;
    void *prev = nullptr;
    {
        std::lock_guard<std::mutex> lock(gEaglMutex);
        auto it = gGlkViewContexts.find(self);
        if (it != gGlkViewContexts.end()) prev = it->second;
        if (ctx) {
            calls.callObject(ctx, "retain");
            gGlkViewContexts[self] = ctx;
        } else {
            gGlkViewContexts.erase(self);
        }
    }
    if (prev) calls.callObject(prev, "release");
}

void *HookGlkViewContext(void *self, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gEaglMutex);
    auto it = gGlkViewContexts.find(self);
    return it != gGlkViewContexts.end() ? it->second : nullptr;
}

// ============================================================================
// 3. UserNotifications (-> OH_Notification_IsNotificationEnabled)
// ============================================================================

void HookUNRequestAuth(void *, void *, uint64_t, void *completion)
{
    GuestX18Guard guard;
    const bool granted = KitBackend().QueryNotificationEnabled();
    if (completion) InvokeBlockBoolPtr(completion, granted, nullptr);
}

void HookUNAddRequest(void *, void *, void *, void *completion)
{
    GuestX18Guard guard;
    if (completion) InvokeBlockVoidPtr(completion, nullptr);
}

void HookUNSetBadgeCount(void *, void *, int64_t, void *completion)
{
    GuestX18Guard guard;
    if (completion) InvokeBlockVoidPtr(completion, nullptr);
}

void HookUNGetEmptyList(void *, void *, void *completion)
{
    GuestX18Guard guard;
    if (!completion) return;
    GuestSceneCalls calls;
    InvokeBlockVoidPtr(completion, CreateGuestEmptyArray(calls));
}

void HookUNNoopArg(void *, void *, void *)
{
    GuestX18Guard guard;
}

// ============================================================================
// 4. CoreLocation (-> OH_Location_IsLocatingEnabled)
// ============================================================================

bool HookLocationServicesEnabled(void *, void *)
{
    GuestX18Guard guard;
    return KitBackend().QueryLocationEnabled();
}

int32_t HookLocationAuthStatus(void *, void *)
{
    GuestX18Guard guard;
    return 0; // kCLAuthorizationStatusNotDetermined
}

// ============================================================================
// 5. CoreMotion (-> OH_Sensor_GetInfos)
// ============================================================================

bool HookMotionAvailable(void *, void *)
{
    GuestX18Guard guard;
    return KitBackend().QuerySensorsAvailable();
}

void HookMotionStartUpdatesToQueue(void *, void *, void *, void *)
{
    GuestX18Guard guard;
}

// ============================================================================
// 6. CloudKit & NSPersistentCloudKitContainer (Safe Local Fallback + Diag)
// ============================================================================

void *gStubCKContainer = nullptr;
void *gStubCKDatabase = nullptr;
uint64_t gStubCKCacheBase = 0;

void *CreateCKNotAuthError(const GuestSceneCalls &calls)
{
    // CKErrorDomain / CKErrorNotAuthenticated = 9
    return CreateGuestNSError(calls, "CKErrorDomain", 9);
}

void InvokeBlockThreePtrs(void *block, void *arg1, void *arg2, void *arg3)
{
    if (!block) return;
    auto *lit = static_cast<GuestBlockLiteral *>(block);
    uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
    if (!fnAddr) return;
    SyncCurrentGuestX18();
    using Fn = void (*)(void *, void *, void *, void *);
    reinterpret_cast<Fn>(fnAddr)(block, arg1, arg2, arg3);
}

void HookCKAccountStatus(void *, void *, void *completion)
{
    GuestX18Guard guard;
    // CKAccountStatusNoAccount = 3
    if (completion) InvokeBlockInt64Ptr(completion, 3, nullptr);
}

void HookCKPermissionStatus(void *, void *, uint64_t, void *completion)
{
    GuestX18Guard guard;
    // CKApplicationPermissionStatusDenied = 2
    if (completion) InvokeBlockInt64Ptr(completion, 2, nullptr);
}

void HookCKCompleteWithNotAuthError(void *, void *, void *completion)
{
    GuestX18Guard guard;
    if (!completion) return;
    GuestSceneCalls calls;
    InvokeBlockTwoPtrs(completion, nullptr, CreateCKNotAuthError(calls));
}

void HookCKCompleteArgWithNotAuthError(void *, void *, void *, void *completion)
{
    GuestX18Guard guard;
    if (!completion) return;
    GuestSceneCalls calls;
    InvokeBlockTwoPtrs(completion, nullptr, CreateCKNotAuthError(calls));
}

void HookCKCompleteEmptyArray(void *, void *, void *completion)
{
    GuestX18Guard guard;
    if (!completion) return;
    GuestSceneCalls calls;
    InvokeBlockTwoPtrs(completion, CreateGuestEmptyArray(calls), nullptr);
}

void HookCKPerformQuery(void *, void *, void *, void *, void *completion)
{
    GuestX18Guard guard;
    if (!completion) return;
    GuestSceneCalls calls;
    InvokeBlockTwoPtrs(completion, CreateGuestEmptyArray(calls), nullptr);
}

void HookCKAddOperation(void *, void *, void *op)
{
    GuestX18Guard guard;
    if (!op) return;
    GuestSceneCalls calls;
    void *err = CreateCKNotAuthError(calls);
    // Resume common CloudKit operation completion blocks (including Swift async
    // overlays) with CKErrorNotAuthenticated so callers never hang awaiting cloudd.
    if (calls.lookup(op, "modifyRecordZonesCompletionBlock")) {
        if (void *blk = calls.callObject(op, "modifyRecordZonesCompletionBlock")) {
            InvokeBlockThreePtrs(blk, nullptr, nullptr, err);
            return;
        }
    }
    if (calls.lookup(op, "modifyRecordsCompletionBlock")) {
        if (void *blk = calls.callObject(op, "modifyRecordsCompletionBlock")) {
            InvokeBlockThreePtrs(blk, nullptr, nullptr, err);
            return;
        }
    }
    if (calls.lookup(op, "fetchRecordZonesCompletionBlock")) {
        if (void *blk = calls.callObject(op, "fetchRecordZonesCompletionBlock")) {
            InvokeBlockTwoPtrs(blk, nullptr, err);
            return;
        }
    }
    if (calls.lookup(op, "fetchRecordsCompletionBlock")) {
        if (void *blk = calls.callObject(op, "fetchRecordsCompletionBlock")) {
            InvokeBlockTwoPtrs(blk, nullptr, err);
            return;
        }
    }
    if (calls.lookup(op, "queryCompletionBlock")) {
        if (void *blk = calls.callObject(op, "queryCompletionBlock")) {
            InvokeBlockTwoPtrs(blk, nullptr, err);
            return;
        }
    }
    if (calls.lookup(op, "fetchDatabaseChangesCompletionBlock")) {
        if (void *blk = calls.callObject(op, "fetchDatabaseChangesCompletionBlock")) {
            InvokeBlockThreePtrs(blk, nullptr, nullptr, err);
            return;
        }
    }
    if (calls.lookup(op, "fetchRecordZoneChangesCompletionBlock")) {
        if (void *blk = calls.callObject(op, "fetchRecordZoneChangesCompletionBlock")) {
            InvokeBlockVoidPtr(blk, err);
            return;
        }
    }
    if (calls.lookup(op, "modifySubscriptionsCompletionBlock")) {
        if (void *blk = calls.callObject(op, "modifySubscriptionsCompletionBlock")) {
            InvokeBlockThreePtrs(blk, nullptr, nullptr, err);
            return;
        }
    }
    if (calls.lookup(op, "fetchSubscriptionsCompletionBlock")) {
        if (void *blk = calls.callObject(op, "fetchSubscriptionsCompletionBlock")) {
            InvokeBlockTwoPtrs(blk, nullptr, err);
            return;
        }
    }
}

int64_t HookCKDatabaseScope(void *, void *)
{
    return 2; // CKDatabaseScopePrivate
}

void *HookCKContainerIdentifier(void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    return Utf8ToGuestString(calls, "iCloud.harmonios.local");
}

bool HookCKContainerIsKindOfClass(void *self, void *, void *cls)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    if (!cls) return false;
    void *ckCls = calls.getClass("CKContainer");
    void *nsCls = calls.getClass("NSObject");
    if (cls == ckCls || cls == nsCls) return true;
    using GetClsFn = void *(*)(void *);
    const auto getCls = reinterpret_cast<GetClsFn>(GuestObjcRuntimeSymbol("_object_getClass"));
    return getCls && getCls(self) == cls;
}

bool HookCKDatabaseIsKindOfClass(void *self, void *, void *cls)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    if (!cls) return false;
    void *dbCls = calls.getClass("CKDatabase");
    void *nsCls = calls.getClass("NSObject");
    if (cls == dbCls || cls == nsCls) return true;
    using GetClsFn = void *(*)(void *);
    const auto getCls = reinterpret_cast<GetClsFn>(GuestObjcRuntimeSymbol("_object_getClass"));
    return getCls && getCls(self) == cls;
}

void *EnsureStubCKDatabase(GuestSceneCalls &calls)
{
    const uint64_t base = CurrentSession().g_guestBegin;
    if (gStubCKCacheBase == base && gStubCKDatabase) return gStubCKDatabase;
    void *cls = calls.getClass("HMStubCKDatabase");
    if (!cls) {
        using AllocClsFn = void *(*)(void *, const char *, size_t);
        using AddMethodFn = bool (*)(void *, void *, void *, const char *);
        using RegClsFn = void (*)(void *);
        const auto allocCls = reinterpret_cast<AllocClsFn>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
        const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
        const auto regCls = reinterpret_cast<RegClsFn>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
        if (!allocCls || !addMethod || !regCls) return nullptr;
        cls = allocCls(calls.getClass("NSObject"), "HMStubCKDatabase", 0);
        if (!cls) return nullptr;
        addMethod(cls, calls.selector("isKindOfClass:"), reinterpret_cast<void *>(&HookCKDatabaseIsKindOfClass), "B@:#");
        addMethod(cls, calls.selector("databaseScope"), reinterpret_cast<void *>(&HookCKDatabaseScope), "q@:");
        addMethod(cls, calls.selector("addOperation:"), reinterpret_cast<void *>(&HookCKAddOperation), "v@:@");
        addMethod(cls, calls.selector("fetchAllRecordZonesWithCompletionHandler:"), reinterpret_cast<void *>(&HookCKCompleteEmptyArray), "v@:@?");
        addMethod(cls, calls.selector("fetchAllSubscriptionsWithCompletionHandler:"), reinterpret_cast<void *>(&HookCKCompleteEmptyArray), "v@:@?");
        addMethod(cls, calls.selector("performQuery:inZoneWithID:completionHandler:"), reinterpret_cast<void *>(&HookCKPerformQuery), "v@:@@@?");
        addMethod(cls, calls.selector("fetchRecordWithID:completionHandler:"), reinterpret_cast<void *>(&HookCKCompleteArgWithNotAuthError), "v@:@@?");
        addMethod(cls, calls.selector("saveRecord:completionHandler:"), reinterpret_cast<void *>(&HookCKCompleteArgWithNotAuthError), "v@:@@?");
        addMethod(cls, calls.selector("deleteRecordWithID:completionHandler:"), reinterpret_cast<void *>(&HookCKCompleteArgWithNotAuthError), "v@:@@?");
        addMethod(cls, calls.selector("fetchRecordZoneWithID:completionHandler:"), reinterpret_cast<void *>(&HookCKCompleteArgWithNotAuthError), "v@:@@?");
        addMethod(cls, calls.selector("saveRecordZone:completionHandler:"), reinterpret_cast<void *>(&HookCKCompleteArgWithNotAuthError), "v@:@@?");
        addMethod(cls, calls.selector("deleteRecordZoneWithID:completionHandler:"), reinterpret_cast<void *>(&HookCKCompleteArgWithNotAuthError), "v@:@@?");
        addMethod(cls, calls.selector("saveSubscription:completionHandler:"), reinterpret_cast<void *>(&HookCKCompleteArgWithNotAuthError), "v@:@@?");
        addMethod(cls, calls.selector("deleteSubscriptionWithID:completionHandler:"), reinterpret_cast<void *>(&HookCKCompleteArgWithNotAuthError), "v@:@@?");
        regCls(cls);
    }
    void *inst = calls.callObject(calls.callObject(cls, "alloc"), "init");
    gStubCKCacheBase = base;
    gStubCKDatabase = inst;
    return inst;
}

void *HookCKGetDatabase(void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    return EnsureStubCKDatabase(calls);
}

void *HookCKGetDatabaseForScope(void *, void *, int64_t)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    return EnsureStubCKDatabase(calls);
}

void *EnsureStubCKContainer(GuestSceneCalls &calls)
{
    const uint64_t base = CurrentSession().g_guestBegin;
    if (gStubCKCacheBase == base && gStubCKContainer) return gStubCKContainer;
    if (gStubCKCacheBase != base) {
        gStubCKContainer = nullptr;
        gStubCKDatabase = nullptr;
    }
    EnsureStubCKDatabase(calls);
    void *cls = calls.getClass("HMStubCKContainer");
    if (!cls) {
        using AllocClsFn = void *(*)(void *, const char *, size_t);
        using AddMethodFn = bool (*)(void *, void *, void *, const char *);
        using RegClsFn = void (*)(void *);
        const auto allocCls = reinterpret_cast<AllocClsFn>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
        const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
        const auto regCls = reinterpret_cast<RegClsFn>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
        if (!allocCls || !addMethod || !regCls) return nullptr;
        cls = allocCls(calls.getClass("NSObject"), "HMStubCKContainer", 0);
        if (!cls) return nullptr;
        addMethod(cls, calls.selector("isKindOfClass:"), reinterpret_cast<void *>(&HookCKContainerIsKindOfClass), "B@:#");
        addMethod(cls, calls.selector("containerIdentifier"), reinterpret_cast<void *>(&HookCKContainerIdentifier), "@@:");
        addMethod(cls, calls.selector("privateCloudDatabase"), reinterpret_cast<void *>(&HookCKGetDatabase), "@@:");
        addMethod(cls, calls.selector("publicCloudDatabase"), reinterpret_cast<void *>(&HookCKGetDatabase), "@@:");
        addMethod(cls, calls.selector("sharedCloudDatabase"), reinterpret_cast<void *>(&HookCKGetDatabase), "@@:");
        addMethod(cls, calls.selector("databaseWithDatabaseScope:"), reinterpret_cast<void *>(&HookCKGetDatabaseForScope), "@@:q");
        addMethod(cls, calls.selector("accountStatusWithCompletionHandler:"), reinterpret_cast<void *>(&HookCKAccountStatus), "v@:@?");
        addMethod(cls, calls.selector("accountInfoWithCompletionHandler:"), reinterpret_cast<void *>(&HookCKCompleteWithNotAuthError), "v@:@?");
        addMethod(cls, calls.selector("fetchUserRecordIDWithCompletionHandler:"), reinterpret_cast<void *>(&HookCKCompleteWithNotAuthError), "v@:@?");
        addMethod(cls, calls.selector("statusForApplicationPermission:completionHandler:"), reinterpret_cast<void *>(&HookCKPermissionStatus), "v@:Q@?");
        addMethod(cls, calls.selector("requestApplicationPermission:completionHandler:"), reinterpret_cast<void *>(&HookCKPermissionStatus), "v@:Q@?");
        addMethod(cls, calls.selector("addOperation:"), reinterpret_cast<void *>(&HookCKAddOperation), "v@:@");
        regCls(cls);
    }
    void *inst = calls.callObject(calls.callObject(cls, "alloc"), "init");
    gStubCKCacheBase = base;
    gStubCKContainer = inst;
    return inst;
}

void *HookCKDefaultContainer(void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosKit", "CloudKit defaultContainer -> local stub");
    return EnsureStubCKContainer(calls);
}

void *HookCKContainerWithIdentifier(void *, void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosKit", "CloudKit containerWithIdentifier -> local stub");
    return EnsureStubCKContainer(calls);
}

void HookSetCloudKitContainerOptions(void *self, void *cmd, void *options)
{
    GuestX18Guard guard;
    // Strip CloudKit container options (CoreData + SwiftData ModelConfiguration)
    // so persistent stores always open locally instead of aborting on missing cloudd.
    (void)options;
    if (gKitHooks.origSetCloudKitOptions) {
        SyncCurrentGuestX18();
        using OrigFn = void (*)(void *, void *, void *);
        reinterpret_cast<OrigFn>(gKitHooks.origSetCloudKitOptions)(self, cmd, nullptr);
    }
}

void HookCloudKitContainerLoadStores(void *self, void *cmd, void *completion)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    // Strip cloudKitContainerOptions from every NSPersistentStoreDescription so
    // CoreData/SwiftData opens its real local SQLite database instead of failing
    // on the absent cloudd daemon.
    if (void *descs = calls.callObject(self, "persistentStoreDescriptions")) {
        const unsigned long count = calls.callCount(descs, "count");
        for (unsigned long i = 0; i < count; ++i) {
            using AtIdxFn = void *(*)(void *, void *, unsigned long);
            void *atImp = calls.lookup(descs, "objectAtIndex:");
            if (!atImp) break;
            void *desc = reinterpret_cast<AtIdxFn>(atImp)(descs, calls.selector("objectAtIndex:"), i);
            if (desc && calls.lookup(desc, "setCloudKitContainerOptions:")) {
                calls.callObjects(desc, "setCloudKitContainerOptions:", nullptr);
            }
        }
    }
    if (gKitHooks.origCloudKitLoadStores) {
        SyncCurrentGuestX18();
        using OrigFn = void (*)(void *, void *, void *);
        reinterpret_cast<OrigFn>(gKitHooks.origCloudKitLoadStores)(self, cmd, completion);
    }
}

void *HookAddPersistentStore(void *self, void *cmd, void *storeType, void *config, void *url, void *options, void **errorOut)
{
    GuestX18Guard guard;
    void *localErr = nullptr;
    void **errPtr = errorOut ? errorOut : &localErr;
    void *store = nullptr;
    if (gKitHooks.origAddPersistentStore) {
        SyncCurrentGuestX18();
        using OrigFn = void *(*)(void *, void *, void *, void *, void *, void *, void **);
        store = reinterpret_cast<OrigFn>(gKitHooks.origAddPersistentStore)(
            self, cmd, storeType, config, url, options, errPtr);
    }
    if (store) {
        static std::atomic<int> okLogs {0};
        if (okLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
            GuestSceneCalls calls;
            std::string urlStr = url ? GuestStringToUtf8(calls, calls.callObject(url, "absoluteString")) : "";
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCoreData",
                "addPersistentStore OK url=%{public}s store=%{public}p", urlStr.c_str(), store);
        }
    } else if (*errPtr) {
        GuestSceneCalls calls;
        std::string urlStr = url ? GuestStringToUtf8(calls, calls.callObject(url, "absoluteString")) : "";
        std::string domainStr = GuestStringToUtf8(calls, calls.callObject(*errPtr, "domain"));
        long code = static_cast<long>(calls.callCount(*errPtr, "code"));
        std::string descStr = GuestStringToUtf8(calls, calls.callObject(*errPtr, "localizedDescription"));
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosCoreData",
            "addPersistentStore FAILED url=%{public}s domain=%{public}s code=%{public}ld desc=%{public}s",
            urlStr.c_str(), domainStr.c_str(), code, descStr.c_str());
    }
    return store;
}

// ============================================================================
// 7. Photos, LocalAuthentication, StoreKit, CoreBluetooth (Safe Placeholders)
// ============================================================================

int64_t HookPHAuthStatus(void *, void *)
{
    GuestX18Guard guard;
    return 2; // PHAuthorizationStatusDenied
}

int64_t HookPHAuthStatusForLevel(void *, void *, int64_t)
{
    GuestX18Guard guard;
    return 2; // PHAuthorizationStatusDenied
}

void HookPHRequestAuth(void *, void *, void *handler)
{
    GuestX18Guard guard;
    if (handler) InvokeBlockInt64(handler, 2);
}

void HookPHRequestAuthForLevel(void *, void *, int64_t, void *handler)
{
    GuestX18Guard guard;
    if (handler) InvokeBlockInt64(handler, 2);
}

bool HookLACanEvaluatePolicy(void *, void *, int64_t, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) {
        GuestSceneCalls calls;
        *errorOut = CreateGuestNSError(calls, "com.apple.LocalAuthentication", -6);
    }
    return false;
}

void HookLAEvaluatePolicy(void *, void *, int64_t, void *, void *reply)
{
    GuestX18Guard guard;
    if (reply) {
        GuestSceneCalls calls;
        void *err = CreateGuestNSError(calls, "com.apple.LocalAuthentication", -6);
        InvokeBlockBoolPtr(reply, false, err);
    }
}

bool HookReturnFalse(void *, void *)
{
    GuestX18Guard guard;
    return false;
}

int64_t HookCBStateUnsupported(void *, void *)
{
    GuestX18Guard guard;
    return 2; // CBManagerStateUnsupported
}

// ============================================================================
// 12. NSUserDefaults Persistent Local Backing Store
// ============================================================================
// CFPreferences XPC daemon (cfprefsd) is disabled in the guest container, so
// standard NSUserDefaults writes are dropped on read-back. Mirror writes into
// a per-suite guest NSMutableDictionary persisted as a plist under
// /var/mobile/Library/Preferences/<suite>.plist while still forwarding to
// original NSUserDefaults methods for KVO (@AppStorage) and registerDefaults:.

std::string ResolveUserDefaultsSuiteKey(const GuestSceneCalls &calls, void *self)
{
    std::string raw = "standard";
    if (self && calls.lookup(self, "_identifier")) {
        if (void *ident = calls.callObject(self, "_identifier")) {
            std::string s = GuestStringToUtf8(calls, ident);
            if (!s.empty()) raw = s;
        }
    }
    std::string safe;
    safe.reserve(raw.size());
    for (unsigned char c : raw) {
        if ((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
            (c >= '0' && c <= '9') || c == '.' || c == '_' || c == '-') {
            safe.push_back(static_cast<char>(c));
        } else {
            safe.push_back('_');
        }
    }
    return safe.empty() ? std::string("standard") : safe;
}

UserDefaultsSuiteStore &GetOrLoadUserDefaultsSuiteLocked(const GuestSceneCalls &calls, void *self)
{
    UserDefaultsDepthGuard depth;
    const std::string key = ResolveUserDefaultsSuiteKey(calls, self);
    auto it = gUserDefaultsSuites.find(key);
    if (it != gUserDefaultsSuites.end()) return it->second;

    UserDefaultsSuiteStore store;
    if (const auto *guest = CurrentSession().g_activeGuest; guest && !guest->dataRoot.empty()) {
        std::string libDir = guest->dataRoot + "/Library";
        std::string prefDir = libDir + "/Preferences";
        mkdir(libDir.c_str(), 0700);
        mkdir(prefDir.c_str(), 0700);
        store.guestPlistPath = "/var/mobile/Library/Preferences/hm_defaults_" + key + ".plist";
    }

    if (!store.guestPlistPath.empty()) {
        if (void *nsDictCls = calls.getClass("NSDictionary")) {
            if (void *pathStr = Utf8ToGuestString(calls, store.guestPlistPath.c_str())) {
                if (void *loaded = calls.callObjects(nsDictCls, "dictionaryWithContentsOfFile:", pathStr)) {
                    store.dict = calls.callObject(loaded, "mutableCopy");
                }
            }
        }
    }
    if (!store.dict) {
        if (void *mutCls = calls.getClass("NSMutableDictionary")) {
            if (void *allocObj = calls.callObject(mutCls, "alloc")) {
                store.dict = calls.callObject(allocObj, "init");
            }
        }
    }
    auto [inserted, _] = gUserDefaultsSuites.emplace(key, std::move(store));
    return inserted->second;
}

void PersistUserDefaultsSuiteLocked(const GuestSceneCalls &calls, const UserDefaultsSuiteStore &store)
{
    if (!store.dict || store.guestPlistPath.empty()) return;
    UserDefaultsDepthGuard depth;
    void *pathStr = Utf8ToGuestString(calls, store.guestPlistPath.c_str());
    if (!pathStr) return;
    void *imp = calls.lookup(store.dict, "writeToFile:atomically:");
    if (!imp) return;
    using WriteFn = bool (*)(void *, void *, void *, bool);
    reinterpret_cast<WriteFn>(imp)(store.dict, calls.selector("writeToFile:atomically:"), pathStr, true);
}

bool LookupUserDefaultsLocal(const GuestSceneCalls &calls, void *self, void *key, void **valueOut, bool *removedOut)
{
    *valueOut = nullptr;
    *removedOut = false;
    bool found = false;
    WithSigSafeUserDefaultsLock([&]() {
        auto &suite = GetOrLoadUserDefaultsSuiteLocked(calls, self);
        if (suite.dict) {
            UserDefaultsDepthGuard depth;
            if (void *val = calls.callObjects(suite.dict, "objectForKey:", key)) {
                calls.callObject(val, "retain");
                calls.callObject(val, "autorelease");
                *valueOut = val;
                found = true;
                return;
            }
        }
        if (calls.lookup(key, "UTF8String")) {
            const std::string keyUtf8 = GuestStringToUtf8(calls, key);
            if (!keyUtf8.empty() && suite.removedKeys.count(keyUtf8)) {
                *removedOut = true;
                found = true;
                return;
            }
        }
    });
    return found;
}

void *HookUserDefaultsObjectForKey(void *self, void *cmd, void *key)
{
    GuestX18Guard guard;
    using OrigFn = void *(*)(void *, void *, void *);
    auto orig = reinterpret_cast<OrigFn>(gKitHooks.origUserDefaultsObjectForKey);
    if (!key || gUserDefaultsBridgeDepth > 0) {
        SyncCurrentGuestX18();
        return orig ? orig(self, cmd, key) : nullptr;
    }

    GuestSceneCalls calls;
    if (hm_liquidGlassEnabled.load(std::memory_order_relaxed) && calls.lookup(key, "UTF8String")) {
        if (GuestStringToUtf8(calls, key) == "com.apple.SwiftUI.IgnoreSolariumHardwareCheck") {
            return calls.callObjects(calls.getClass("NSNumber"), "numberWithBool:", reinterpret_cast<void *>(1));
        }
    }
    void *val = nullptr;
    bool removed = false;
    if (LookupUserDefaultsLocal(calls, self, key, &val, &removed)) {
        return removed ? nullptr : val;
    }
    if (orig) {
        SyncCurrentGuestX18();
        return orig(self, cmd, key);
    }
    return nullptr;
}

bool HookUserDefaultsBoolForKey(void *self, void *cmd, void *key)
{
    GuestX18Guard guard;
    using OrigFn = bool (*)(void *, void *, void *);
    auto orig = reinterpret_cast<OrigFn>(gKitHooks.origUserDefaultsBoolForKey);
    if (!key || gUserDefaultsBridgeDepth > 0) {
        SyncCurrentGuestX18();
        return orig ? orig(self, cmd, key) : false;
    }
    GuestSceneCalls calls;
    if (hm_liquidGlassEnabled.load(std::memory_order_relaxed) && calls.lookup(key, "UTF8String")) {
        if (GuestStringToUtf8(calls, key) == "com.apple.SwiftUI.IgnoreSolariumHardwareCheck") {
            return true;
        }
    }
    void *val = nullptr;
    bool removed = false;
    if (LookupUserDefaultsLocal(calls, self, key, &val, &removed)) {
        if (removed || !val) return false;
        UserDefaultsDepthGuard depth;
        if (calls.lookup(val, "boolValue")) {
            return (calls.callCount(val, "boolValue") & 0xff) != 0;
        }
        return false;
    }
    if (orig) {
        SyncCurrentGuestX18();
        return orig(self, cmd, key);
    }
    return false;
}

int64_t HookUserDefaultsIntegerForKey(void *self, void *cmd, void *key)
{
    GuestX18Guard guard;
    using OrigFn = int64_t (*)(void *, void *, void *);
    auto orig = reinterpret_cast<OrigFn>(gKitHooks.origUserDefaultsIntegerForKey);
    if (!key || gUserDefaultsBridgeDepth > 0) {
        SyncCurrentGuestX18();
        return orig ? orig(self, cmd, key) : 0;
    }
    GuestSceneCalls calls;
    void *val = nullptr;
    bool removed = false;
    if (LookupUserDefaultsLocal(calls, self, key, &val, &removed)) {
        if (removed || !val) return 0;
        UserDefaultsDepthGuard depth;
        if (calls.lookup(val, "integerValue")) {
            return static_cast<int64_t>(calls.callCount(val, "integerValue"));
        }
        return 0;
    }
    if (orig) {
        SyncCurrentGuestX18();
        return orig(self, cmd, key);
    }
    return 0;
}

double HookUserDefaultsDoubleForKey(void *self, void *cmd, void *key)
{
    GuestX18Guard guard;
    using OrigFn = double (*)(void *, void *, void *);
    auto orig = reinterpret_cast<OrigFn>(gKitHooks.origUserDefaultsDoubleForKey);
    if (!key || gUserDefaultsBridgeDepth > 0) {
        SyncCurrentGuestX18();
        return orig ? orig(self, cmd, key) : 0.0;
    }
    GuestSceneCalls calls;
    void *val = nullptr;
    bool removed = false;
    if (LookupUserDefaultsLocal(calls, self, key, &val, &removed)) {
        if (removed || !val) return 0.0;
        UserDefaultsDepthGuard depth;
        if (void *imp = calls.lookup(val, "doubleValue")) {
            using Fn = double (*)(void *, void *);
            return reinterpret_cast<Fn>(imp)(val, calls.selector("doubleValue"));
        }
        return 0.0;
    }
    if (orig) {
        SyncCurrentGuestX18();
        return orig(self, cmd, key);
    }
    return 0.0;
}

float HookUserDefaultsFloatForKey(void *self, void *cmd, void *key)
{
    GuestX18Guard guard;
    using OrigFn = float (*)(void *, void *, void *);
    auto orig = reinterpret_cast<OrigFn>(gKitHooks.origUserDefaultsFloatForKey);
    if (!key || gUserDefaultsBridgeDepth > 0) {
        SyncCurrentGuestX18();
        return orig ? orig(self, cmd, key) : 0.0f;
    }
    GuestSceneCalls calls;
    void *val = nullptr;
    bool removed = false;
    if (LookupUserDefaultsLocal(calls, self, key, &val, &removed)) {
        if (removed || !val) return 0.0f;
        UserDefaultsDepthGuard depth;
        if (void *imp = calls.lookup(val, "floatValue")) {
            using Fn = float (*)(void *, void *);
            return reinterpret_cast<Fn>(imp)(val, calls.selector("floatValue"));
        }
        return 0.0f;
    }
    if (orig) {
        SyncCurrentGuestX18();
        return orig(self, cmd, key);
    }
    return 0.0f;
}

void *HookUserDefaultsStringForKey(void *self, void *cmd, void *key)
{
    GuestX18Guard guard;
    using OrigFn = void *(*)(void *, void *, void *);
    auto orig = reinterpret_cast<OrigFn>(gKitHooks.origUserDefaultsStringForKey);
    if (!key || gUserDefaultsBridgeDepth > 0) {
        SyncCurrentGuestX18();
        return orig ? orig(self, cmd, key) : nullptr;
    }
    GuestSceneCalls calls;
    void *val = nullptr;
    bool removed = false;
    if (LookupUserDefaultsLocal(calls, self, key, &val, &removed)) {
        if (removed || !val) return nullptr;
        UserDefaultsDepthGuard depth;
        if (void *strCls = calls.getClass("NSString");
            strCls && calls.callObjects(val, "isKindOfClass:", strCls) != nullptr) {
            return val;
        }
        if (void *numCls = calls.getClass("NSNumber");
            numCls && calls.callObjects(val, "isKindOfClass:", numCls) != nullptr &&
            calls.lookup(val, "stringValue")) {
            return calls.callObject(val, "stringValue");
        }
        return nullptr;
    }
    if (orig) {
        SyncCurrentGuestX18();
        return orig(self, cmd, key);
    }
    return nullptr;
}

void *HookUserDefaultsKindChecked(void *self, void *cmd, void *key, void *origImp, const char *className)
{
    GuestX18Guard guard;
    using OrigFn = void *(*)(void *, void *, void *);
    auto orig = reinterpret_cast<OrigFn>(origImp);
    if (!key || gUserDefaultsBridgeDepth > 0) {
        SyncCurrentGuestX18();
        return orig ? orig(self, cmd, key) : nullptr;
    }
    GuestSceneCalls calls;
    void *val = nullptr;
    bool removed = false;
    if (LookupUserDefaultsLocal(calls, self, key, &val, &removed)) {
        if (removed || !val) return nullptr;
        UserDefaultsDepthGuard depth;
        if (void *cls = calls.getClass(className);
            cls && calls.callObjects(val, "isKindOfClass:", cls) != nullptr) {
            return val;
        }
        return nullptr;
    }
    if (orig) {
        SyncCurrentGuestX18();
        return orig(self, cmd, key);
    }
    return nullptr;
}

void *HookUserDefaultsArrayForKey(void *self, void *cmd, void *key)
{
    return HookUserDefaultsKindChecked(self, cmd, key, gKitHooks.origUserDefaultsArrayForKey, "NSArray");
}

void *HookUserDefaultsDictionaryForKey(void *self, void *cmd, void *key)
{
    return HookUserDefaultsKindChecked(self, cmd, key, gKitHooks.origUserDefaultsDictionaryForKey, "NSDictionary");
}

void *HookUserDefaultsDataForKey(void *self, void *cmd, void *key)
{
    return HookUserDefaultsKindChecked(self, cmd, key, gKitHooks.origUserDefaultsDataForKey, "NSData");
}

void *HookUserDefaultsStringArrayForKey(void *self, void *cmd, void *key)
{
    return HookUserDefaultsKindChecked(self, cmd, key, gKitHooks.origUserDefaultsStringArrayForKey, "NSArray");
}

void HookUserDefaultsSetObjectForKey(void *self, void *cmd, void *value, void *key)
{
    GuestX18Guard guard;
    using OrigFn = void (*)(void *, void *, void *, void *);
    auto orig = reinterpret_cast<OrigFn>(gKitHooks.origUserDefaultsSetObjectForKey);
    if (!key || gUserDefaultsBridgeDepth > 0) {
        if (orig) {
            SyncCurrentGuestX18();
            orig(self, cmd, value, key);
        }
        return;
    }

    GuestSceneCalls calls;
    WithSigSafeUserDefaultsLock([&]() {
        auto &suite = GetOrLoadUserDefaultsSuiteLocked(calls, self);
        std::string keyUtf8;
        if (calls.lookup(key, "UTF8String")) keyUtf8 = GuestStringToUtf8(calls, key);
        if (suite.dict) {
            UserDefaultsDepthGuard depth;
            if (value) {
                if (!keyUtf8.empty()) suite.removedKeys.erase(keyUtf8);
                calls.callObjects(suite.dict, "setObject:forKey:", value, key);
            } else {
                if (!keyUtf8.empty()) suite.removedKeys.insert(keyUtf8);
                calls.callObjects(suite.dict, "removeObjectForKey:", key);
            }
            PersistUserDefaultsSuiteLocked(calls, suite);
        }
        static std::atomic<int> setLogs {0};
        if (setLogs.fetch_add(1, std::memory_order_relaxed) < 20) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosKits",
                "NSUserDefaults setObject:%{public}p forKey:%{public}s",
                value, keyUtf8.c_str());
        }
    });
    if (orig) {
        SyncCurrentGuestX18();
        orig(self, cmd, value, key);
    }
}

void HookUserDefaultsRemoveObjectForKey(void *self, void *cmd, void *key)
{
    GuestX18Guard guard;
    using OrigFn = void (*)(void *, void *, void *);
    auto orig = reinterpret_cast<OrigFn>(gKitHooks.origUserDefaultsRemoveObjectForKey);
    if (!key || gUserDefaultsBridgeDepth > 0) {
        if (orig) {
            SyncCurrentGuestX18();
            orig(self, cmd, key);
        }
        return;
    }

    GuestSceneCalls calls;
    WithSigSafeUserDefaultsLock([&]() {
        auto &suite = GetOrLoadUserDefaultsSuiteLocked(calls, self);
        if (calls.lookup(key, "UTF8String")) {
            const std::string keyUtf8 = GuestStringToUtf8(calls, key);
            if (!keyUtf8.empty()) suite.removedKeys.insert(keyUtf8);
        }
        if (suite.dict) {
            UserDefaultsDepthGuard depth;
            calls.callObjects(suite.dict, "removeObjectForKey:", key);
            PersistUserDefaultsSuiteLocked(calls, suite);
        }
    });
    if (orig) {
        SyncCurrentGuestX18();
        orig(self, cmd, key);
    }
}

// ============================================================================
// 13. NSFileCoordinator Local In-Process Bridge
// ============================================================================
// Without com.apple.FileCoordination daemon, NSFileCoordinator blocks forever
// on an XPC semaphore waiting for filecoordinationd. Execute accessor blocks
// locally without holding a host mutex across guest code (a worker fault/siglongjmp
// inside the accessor would otherwise leak the host lock and deadlock the app).

void HookFileCoordSingleURL(void *, void *, void *url, uint64_t, void **errorOut, void *accessor)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    if (!accessor) return;
    InvokeBlockVoidPtr(accessor, url);
}

void HookFileCoordTwoURLs(void *, void *, void *url1, uint64_t, void *url2, uint64_t, void **errorOut, void *accessor)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    if (!accessor) return;
    InvokeBlockTwoPtrs(accessor, url1, url2);
}

void HookFileCoordIntents(void *, void *, void *, void *, void *accessor)
{
    GuestX18Guard guard;
    if (!accessor) return;
    InvokeBlockVoidPtr(accessor, nullptr);
}

// ============================================================================
// 14. Synthetic embedded.mobileprovision for Unsigned IPAs
// ============================================================================
// Unsigned GitHub-release IPAs (e.g. SideStore) omit embedded.mobileprovision,
// which real iOS sideloaders inject at install time. When absent, synthesize a
// standards-compliant XML provisioning profile plist in the staged .app bundle
// (and any PlugIns/*.appex bundles) so bundle validators read valid metadata.

void WriteSyntheticMobileprovision(const std::string &filePath, const std::string &bundleId,
    const std::string &appName, const std::string &groupId, const std::string &uuid)
{
    if (FILE *existing = std::fopen(filePath.c_str(), "rb")) {
        char head[6] {};
        const size_t n = std::fread(head, 1, 5, existing);
        std::fclose(existing);
        // Keep real CMS-wrapped provisioning profiles; overwrite our older
        // unprefixed XML-at-offset-0 placeholder so NSScanner.scanUpTo("<?xml") succeeds.
        if (!(n == 5 && std::memcmp(head, "<?xml", 5) == 0)) return;
    }
    FILE *fp = std::fopen(filePath.c_str(), "wb");
    if (!fp) return;
    // Non-empty ASCII prefix before <?xml so NSScanner.scanUpToString("<?xml")
    // returns a non-nil prefix string (matching CMS-wrapped .mobileprovision).
    std::fprintf(fp,
        "HARMONIOS-CMS-WRAPPER\n"
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"
        "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n"
        "<plist version=\"1.0\">\n"
        "<dict>\n"
        "\t<key>AppIDName</key>\n\t<string>%s</string>\n"
        "\t<key>ApplicationIdentifierPrefix</key>\n\t<array>\n\t\t<string>HARMONIOS1</string>\n\t</array>\n"
        "\t<key>CreationDate</key>\n\t<date>2026-12-01T00:00:00Z</date>\n"
        "\t<key>DeveloperCertificates</key>\n\t<array/>\n"
        "\t<key>Entitlements</key>\n\t<dict>\n"
        "\t\t<key>application-identifier</key>\n\t\t<string>HARMONIOS1.%s</string>\n"
        "\t\t<key>com.apple.developer.team-identifier</key>\n\t\t<string>HARMONIOS1</string>\n"
        "\t\t<key>get-task-allow</key>\n\t\t<true/>\n"
        "\t\t<key>keychain-access-groups</key>\n\t\t<array>\n\t\t\t<string>HARMONIOS1.*</string>\n\t\t</array>\n"
        "\t\t<key>com.apple.security.application-groups</key>\n\t\t<array>\n\t\t\t<string>%s</string>\n\t\t</array>\n"
        "\t</dict>\n"
        "\t<key>ExpirationDate</key>\n\t<date>2027-12-01T00:00:00Z</date>\n"
        "\t<key>Name</key>\n\t<string>%s Profile</string>\n"
        "\t<key>ProvisionedDevices</key>\n\t<array>\n\t\t<string>00000000-0000-0000-0000-000000000000</string>\n\t</array>\n"
        "\t<key>TeamIdentifier</key>\n\t<array>\n\t\t<string>HARMONIOS1</string>\n\t</array>\n"
        "\t<key>TeamName</key>\n\t<string>Harmonios</string>\n"
        "\t<key>TimeToLive</key>\n\t<integer>365</integer>\n"
        "\t<key>UUID</key>\n\t<string>%s</string>\n"
        "\t<key>Version</key>\n\t<integer>1</integer>\n"
        "</dict>\n"
        "</plist>\n",
        appName.c_str(), bundleId.c_str(), groupId.c_str(), appName.c_str(), uuid.c_str());
    std::fclose(fp);
}

void EnsureSyntheticProvisioningProfiles(const GuestSceneCalls &calls)
{
    const auto *guest = CurrentSession().g_activeGuest;
    if (!guest || !guest->executable || !*guest->executable) return;
    std::string exePath(guest->executable);
    const auto slash = exePath.rfind('/');
    if (slash == std::string::npos) return;
    const std::string appDir = exePath.substr(0, slash);
    std::string bundleId;
    std::string appName;
    if (void *bundleCls = calls.getClass("NSBundle")) {
        if (void *mainBundle = calls.callObject(bundleCls, "mainBundle")) {
            if (void *bid = calls.callObject(mainBundle, "bundleIdentifier")) {
                bundleId = GuestStringToUtf8(calls, bid);
            }
            if (void *info = calls.callObject(mainBundle, "infoDictionary")) {
                if (void *nameKey = Utf8ToGuestString(calls, "CFBundleName")) {
                    if (void *n = calls.callObjects(info, "objectForKey:", nameKey)) {
                        if (calls.lookup(n, "UTF8String")) appName = GuestStringToUtf8(calls, n);
                    }
                }
            }
        }
    }
    if (bundleId.empty()) return;
    if (appName.empty()) appName = bundleId;
    const std::string groupId = "group." + bundleId;
    WriteSyntheticMobileprovision(appDir + "/embedded.mobileprovision", bundleId, appName, groupId,
        "11111111-2222-4333-8444-555555555555");

    const std::string pluginsDir = appDir + "/PlugIns";
    if (DIR *dir = opendir(pluginsDir.c_str())) {
        unsigned extIdx = 1;
        while (struct dirent *ent = readdir(dir)) {
            std::string name(ent->d_name);
            if (name.size() <= 6 || name.substr(name.size() - 6) != ".appex") continue;
            const std::string extPath = pluginsDir + "/" + name;
            std::string extBundleId = bundleId + "." + name.substr(0, name.size() - 6);
            if (void *bundleCls = calls.getClass("NSBundle")) {
                if (void *nsExtPath = Utf8ToGuestString(calls, extPath.c_str())) {
                    if (void *extBundle = calls.callObjects(bundleCls, "bundleWithPath:", nsExtPath)) {
                        if (void *ebid = calls.callObject(extBundle, "bundleIdentifier")) {
                            std::string s = GuestStringToUtf8(calls, ebid);
                            if (!s.empty()) extBundleId = s;
                        }
                    }
                }
            }
            char uuidBuf[64];
            std::snprintf(uuidBuf, sizeof(uuidBuf), "11111111-2222-4333-8444-55555555%04u", extIdx++);
            WriteSyntheticMobileprovision(extPath + "/embedded.mobileprovision", extBundleId,
                name.substr(0, name.size() - 6), groupId, uuidBuf);
        }
        closedir(dir);
    }
}

} // namespace

void EnsureKitBridgesInstalled(GuestSceneCalls &calls)
{
    if (!hm_guest_pac_is_stripped()) return;
    std::lock_guard<std::mutex> lock(gKitHooksMutex);
    const uint64_t cacheBase = CurrentSession().g_guestBegin;
    if (gKitHooks.cacheBase != cacheBase) {
        gKitHooks = KitHooksState {};
        gKitHooks.cacheBase = cacheBase;
        {
            std::lock_guard<std::recursive_mutex> udLock(gUserDefaultsMutex);
            gUserDefaultsSuites.clear();
        }
        {
            std::lock_guard<std::mutex> eaglLock(gEaglMutex);
            gEaglApis.clear();
            gGlkViewContexts.clear();
            gCachedEaglSharegroup = nullptr;
        }
    }

    KitBackend().EnsureLoaded();
    int installedNow = 0;

    // 1. Haptics (UIKit Feedback Generators + CoreHaptics)
    if (!gKitHooks.haptics) {
        if (void *cls = calls.getClass("UIImpactFeedbackGenerator")) {
            SwizzleInstanceMethod(calls, cls, "impactOccurred", reinterpret_cast<void *>(HookImpactOccurred));
            SwizzleInstanceMethod(calls, cls, "impactOccurredWithIntensity:", reinterpret_cast<void *>(HookImpactOccurredIntensity));
            SwizzleInstanceMethod(calls, cls, "prepare", reinterpret_cast<void *>(HookNoopVoid));
            if (void *nCls = calls.getClass("UINotificationFeedbackGenerator")) {
                SwizzleInstanceMethod(calls, nCls, "notificationOccurred:", reinterpret_cast<void *>(HookNotificationOccurred));
                SwizzleInstanceMethod(calls, nCls, "prepare", reinterpret_cast<void *>(HookNoopVoid));
            }
            if (void *sCls = calls.getClass("UISelectionFeedbackGenerator")) {
                SwizzleInstanceMethod(calls, sCls, "selectionChanged", reinterpret_cast<void *>(HookSelectionChanged));
                SwizzleInstanceMethod(calls, sCls, "prepare", reinterpret_cast<void *>(HookNoopVoid));
            }
            if (void *chCls = calls.getClass("CHHapticEngine")) {
                SwizzleInstanceMethod(calls, chCls, "startAndReturnError:", reinterpret_cast<void *>(HookHapticStartAndReturnError));
                SwizzleInstanceMethod(calls, chCls, "startWithCompletionHandler:", reinterpret_cast<void *>(HookHapticCompletionSuccess));
                SwizzleInstanceMethod(calls, chCls, "stopWithCompletionHandler:", reinterpret_cast<void *>(HookHapticCompletionSuccess));
            }
            gKitHooks.haptics = true;
            ++installedNow;
        }
    }

    // 2. AVFoundation AVAudioSession
    if (!gKitHooks.audioSession) {
        if (void *cls = calls.getClass("AVAudioSession")) {
            SwizzleClassMethod(calls, cls, "sharedInstance", reinterpret_cast<void *>(HookAudioSessionSharedInstance));
            SwizzleInstanceMethod(calls, cls, "setActive:error:", reinterpret_cast<void *>(HookAudioSessionSetActive));
            SwizzleInstanceMethod(calls, cls, "setActive:withOptions:error:", reinterpret_cast<void *>(HookAudioSessionSetActiveOpts));
            SwizzleInstanceMethod(calls, cls, "setCategory:error:", reinterpret_cast<void *>(HookAudioSessionSetCategory1));
            SwizzleInstanceMethod(calls, cls, "setCategory:withOptions:error:", reinterpret_cast<void *>(HookAudioSessionSetCategory2));
            SwizzleInstanceMethod(calls, cls, "setCategory:mode:options:error:", reinterpret_cast<void *>(HookAudioSessionSetCategory3));
            SwizzleInstanceMethod(calls, cls, "setCategory:mode:routeSharingPolicy:options:error:", reinterpret_cast<void *>(HookAudioSessionSetCategory4));
            SwizzleInstanceMethod(calls, cls, "setMode:error:", reinterpret_cast<void *>(HookAudioSessionSetMode));
            SwizzleInstanceMethod(calls, cls, "overrideOutputAudioPort:error:", reinterpret_cast<void *>(HookAudioSessionOverridePort));
            gKitHooks.audioSession = true;
            ++installedNow;
        }
    }

    // 3. UserNotifications
    if (!gKitHooks.userNotifications) {
        if (void *cls = calls.getClass("UNUserNotificationCenter")) {
            SwizzleInstanceMethod(calls, cls, "requestAuthorizationWithOptions:completionHandler:", reinterpret_cast<void *>(HookUNRequestAuth));
            SwizzleInstanceMethod(calls, cls, "addNotificationRequest:withCompletionHandler:", reinterpret_cast<void *>(HookUNAddRequest));
            SwizzleInstanceMethod(calls, cls, "setBadgeCount:withCompletionHandler:", reinterpret_cast<void *>(HookUNSetBadgeCount));
            SwizzleInstanceMethod(calls, cls, "getPendingNotificationRequestsWithCompletionHandler:", reinterpret_cast<void *>(HookUNGetEmptyList));
            SwizzleInstanceMethod(calls, cls, "getDeliveredNotificationsWithCompletionHandler:", reinterpret_cast<void *>(HookUNGetEmptyList));
            SwizzleInstanceMethod(calls, cls, "removePendingNotificationRequestsWithIdentifiers:", reinterpret_cast<void *>(HookUNNoopArg));
            SwizzleInstanceMethod(calls, cls, "removeAllPendingNotificationRequests", reinterpret_cast<void *>(HookNoopVoid));
            SwizzleInstanceMethod(calls, cls, "removeDeliveredNotificationsWithIdentifiers:", reinterpret_cast<void *>(HookUNNoopArg));
            SwizzleInstanceMethod(calls, cls, "removeAllDeliveredNotifications", reinterpret_cast<void *>(HookNoopVoid));
            gKitHooks.userNotifications = true;
            ++installedNow;
        }
    }

    // 4. CoreLocation
    if (!gKitHooks.coreLocation) {
        if (void *cls = calls.getClass("CLLocationManager")) {
            SwizzleClassMethod(calls, cls, "locationServicesEnabled", reinterpret_cast<void *>(HookLocationServicesEnabled));
            SwizzleClassMethod(calls, cls, "authorizationStatus", reinterpret_cast<void *>(HookLocationAuthStatus));
            SwizzleInstanceMethod(calls, cls, "authorizationStatus", reinterpret_cast<void *>(HookLocationAuthStatus));
            SwizzleInstanceMethod(calls, cls, "requestWhenInUseAuthorization", reinterpret_cast<void *>(HookNoopVoid));
            SwizzleInstanceMethod(calls, cls, "requestAlwaysAuthorization", reinterpret_cast<void *>(HookNoopVoid));
            SwizzleInstanceMethod(calls, cls, "startUpdatingLocation", reinterpret_cast<void *>(HookNoopVoid));
            SwizzleInstanceMethod(calls, cls, "stopUpdatingLocation", reinterpret_cast<void *>(HookNoopVoid));
            gKitHooks.coreLocation = true;
            ++installedNow;
        }
    }

    // 5. CoreMotion
    if (!gKitHooks.coreMotion) {
        if (void *cls = calls.getClass("CMMotionManager")) {
            SwizzleInstanceMethod(calls, cls, "isAccelerometerAvailable", reinterpret_cast<void *>(HookMotionAvailable));
            SwizzleInstanceMethod(calls, cls, "isGyroAvailable", reinterpret_cast<void *>(HookMotionAvailable));
            SwizzleInstanceMethod(calls, cls, "isDeviceMotionAvailable", reinterpret_cast<void *>(HookMotionAvailable));
            SwizzleInstanceMethod(calls, cls, "isMagnetometerAvailable", reinterpret_cast<void *>(HookMotionAvailable));
            SwizzleInstanceMethod(calls, cls, "startAccelerometerUpdatesToQueue:withHandler:", reinterpret_cast<void *>(HookMotionStartUpdatesToQueue));
            SwizzleInstanceMethod(calls, cls, "startGyroUpdatesToQueue:withHandler:", reinterpret_cast<void *>(HookMotionStartUpdatesToQueue));
            SwizzleInstanceMethod(calls, cls, "startDeviceMotionUpdatesToQueue:withHandler:", reinterpret_cast<void *>(HookMotionStartUpdatesToQueue));
            SwizzleInstanceMethod(calls, cls, "stopAccelerometerUpdates", reinterpret_cast<void *>(HookNoopVoid));
            SwizzleInstanceMethod(calls, cls, "stopGyroUpdates", reinterpret_cast<void *>(HookNoopVoid));
            SwizzleInstanceMethod(calls, cls, "stopDeviceMotionUpdates", reinterpret_cast<void *>(HookNoopVoid));
            gKitHooks.coreMotion = true;
            ++installedNow;
        }
    }

    // 6. CloudKit (safe no-account local stub prevents CKException on missing entitlements)
    if (!gKitHooks.cloudKit) {
        if (void *cls = calls.getClass("CKContainer")) {
            SwizzleClassMethod(calls, cls, "defaultContainer", reinterpret_cast<void *>(HookCKDefaultContainer));
            SwizzleClassMethod(calls, cls, "containerWithIdentifier:", reinterpret_cast<void *>(HookCKContainerWithIdentifier));
            SwizzleInstanceMethod(calls, cls, "initWithContainerID:", reinterpret_cast<void *>(HookCKContainerWithIdentifier));
            SwizzleInstanceMethod(calls, cls, "accountStatusWithCompletionHandler:", reinterpret_cast<void *>(HookCKAccountStatus));
            SwizzleInstanceMethod(calls, cls, "fetchUserRecordIDWithCompletionHandler:", reinterpret_cast<void *>(HookCKCompleteWithNotAuthError));
            if (void *dbCls = calls.getClass("CKDatabase")) {
                SwizzleInstanceMethod(calls, dbCls, "addOperation:", reinterpret_cast<void *>(HookCKAddOperation));
            }
            gKitHooks.cloudKit = true;
            ++installedNow;
        }
    }

    // 7. CoreData (NSPersistentCloudKitContainer local fallback + diagnostic logger)
    if (!gKitHooks.coreData) {
        if (void *pscCls = calls.getClass("NSPersistentStoreCoordinator")) {
            gKitHooks.origAddPersistentStore = SwizzleInstanceMethod(
                calls, pscCls, "addPersistentStoreWithType:configuration:URL:options:error:",
                reinterpret_cast<void *>(HookAddPersistentStore));
            if (void *ckcCls = calls.getClass("NSPersistentCloudKitContainer")) {
                gKitHooks.origCloudKitLoadStores = SwizzleInstanceMethod(
                    calls, ckcCls, "loadPersistentStoresWithCompletionHandler:",
                    reinterpret_cast<void *>(HookCloudKitContainerLoadStores));
            }
            if (void *psdCls = calls.getClass("NSPersistentStoreDescription")) {
                gKitHooks.origSetCloudKitOptions = SwizzleInstanceMethod(
                    calls, psdCls, "setCloudKitContainerOptions:",
                    reinterpret_cast<void *>(HookSetCloudKitContainerOptions));
            }
            gKitHooks.coreData = true;
            ++installedNow;
        }
    }

    // 8. Photos
    if (!gKitHooks.photos) {
        if (void *cls = calls.getClass("PHPhotoLibrary")) {
            SwizzleClassMethod(calls, cls, "authorizationStatus", reinterpret_cast<void *>(HookPHAuthStatus));
            SwizzleClassMethod(calls, cls, "authorizationStatusForAccessLevel:", reinterpret_cast<void *>(HookPHAuthStatusForLevel));
            SwizzleClassMethod(calls, cls, "requestAuthorization:", reinterpret_cast<void *>(HookPHRequestAuth));
            SwizzleClassMethod(calls, cls, "requestAuthorizationForAccessLevel:handler:", reinterpret_cast<void *>(HookPHRequestAuthForLevel));
            gKitHooks.photos = true;
            ++installedNow;
        }
    }

    // 9. LocalAuthentication
    if (!gKitHooks.localAuth) {
        if (void *cls = calls.getClass("LAContext")) {
            SwizzleInstanceMethod(calls, cls, "canEvaluatePolicy:error:", reinterpret_cast<void *>(HookLACanEvaluatePolicy));
            SwizzleInstanceMethod(calls, cls, "evaluatePolicy:localizedReason:reply:", reinterpret_cast<void *>(HookLAEvaluatePolicy));
            gKitHooks.localAuth = true;
            ++installedNow;
        }
    }

    // 10. StoreKit
    if (!gKitHooks.storeKit) {
        if (void *cls = calls.getClass("SKPaymentQueue")) {
            SwizzleClassMethod(calls, cls, "canMakePayments", reinterpret_cast<void *>(HookReturnFalse));
            if (void *revCls = calls.getClass("SKStoreReviewController")) {
                SwizzleClassMethod(calls, revCls, "requestReview", reinterpret_cast<void *>(HookNoopVoid));
                SwizzleClassMethod(calls, revCls, "requestReviewInScene:", reinterpret_cast<void *>(HookUNNoopArg));
            }
            gKitHooks.storeKit = true;
            ++installedNow;
        }
    }

    // 11. CoreBluetooth
    if (!gKitHooks.bluetooth) {
        if (void *cls = calls.getClass("CBCentralManager")) {
            SwizzleInstanceMethod(calls, cls, "state", reinterpret_cast<void *>(HookCBStateUnsupported));
            SwizzleInstanceMethod(calls, cls, "stopScan", reinterpret_cast<void *>(HookNoopVoid));
            gKitHooks.bluetooth = true;
            ++installedNow;
        }
    }

    // 12. NSUserDefaults persistent local backing store
    if (!gKitHooks.userDefaults) {
        if (void *cls = calls.getClass("NSUserDefaults")) {
            gKitHooks.origUserDefaultsObjectForKey = SwizzleInstanceMethod(
                calls, cls, "objectForKey:", reinterpret_cast<void *>(HookUserDefaultsObjectForKey));
            gKitHooks.origUserDefaultsSetObjectForKey = SwizzleInstanceMethod(
                calls, cls, "setObject:forKey:", reinterpret_cast<void *>(HookUserDefaultsSetObjectForKey));
            gKitHooks.origUserDefaultsRemoveObjectForKey = SwizzleInstanceMethod(
                calls, cls, "removeObjectForKey:", reinterpret_cast<void *>(HookUserDefaultsRemoveObjectForKey));
            gKitHooks.origUserDefaultsBoolForKey = SwizzleInstanceMethod(
                calls, cls, "boolForKey:", reinterpret_cast<void *>(HookUserDefaultsBoolForKey));
            gKitHooks.origUserDefaultsIntegerForKey = SwizzleInstanceMethod(
                calls, cls, "integerForKey:", reinterpret_cast<void *>(HookUserDefaultsIntegerForKey));
            gKitHooks.origUserDefaultsDoubleForKey = SwizzleInstanceMethod(
                calls, cls, "doubleForKey:", reinterpret_cast<void *>(HookUserDefaultsDoubleForKey));
            gKitHooks.origUserDefaultsFloatForKey = SwizzleInstanceMethod(
                calls, cls, "floatForKey:", reinterpret_cast<void *>(HookUserDefaultsFloatForKey));
            gKitHooks.origUserDefaultsStringForKey = SwizzleInstanceMethod(
                calls, cls, "stringForKey:", reinterpret_cast<void *>(HookUserDefaultsStringForKey));
            gKitHooks.origUserDefaultsArrayForKey = SwizzleInstanceMethod(
                calls, cls, "arrayForKey:", reinterpret_cast<void *>(HookUserDefaultsArrayForKey));
            gKitHooks.origUserDefaultsDictionaryForKey = SwizzleInstanceMethod(
                calls, cls, "dictionaryForKey:", reinterpret_cast<void *>(HookUserDefaultsDictionaryForKey));
            gKitHooks.origUserDefaultsDataForKey = SwizzleInstanceMethod(
                calls, cls, "dataForKey:", reinterpret_cast<void *>(HookUserDefaultsDataForKey));
            gKitHooks.origUserDefaultsStringArrayForKey = SwizzleInstanceMethod(
                calls, cls, "stringArrayForKey:", reinterpret_cast<void *>(HookUserDefaultsStringArrayForKey));
            gKitHooks.userDefaults = true;
            ++installedNow;
        }
    }

    // 13. NSFileCoordinator local in-process bridge
    if (!gKitHooks.fileCoordinator) {
        if (void *cls = calls.getClass("NSFileCoordinator")) {
            SwizzleInstanceMethod(calls, cls, "coordinateReadingItemAtURL:options:error:byAccessor:",
                reinterpret_cast<void *>(HookFileCoordSingleURL));
            SwizzleInstanceMethod(calls, cls, "coordinateWritingItemAtURL:options:error:byAccessor:",
                reinterpret_cast<void *>(HookFileCoordSingleURL));
            SwizzleInstanceMethod(calls, cls, "coordinateReadingItemAtURL:options:writingItemAtURL:options:error:byAccessor:",
                reinterpret_cast<void *>(HookFileCoordTwoURLs));
            SwizzleInstanceMethod(calls, cls, "coordinateWritingItemAtURL:options:writingItemAtURL:options:error:byAccessor:",
                reinterpret_cast<void *>(HookFileCoordTwoURLs));
            SwizzleInstanceMethod(calls, cls, "coordinateAccessWithIntents:queue:byAccessor:",
                reinterpret_cast<void *>(HookFileCoordIntents));
            gKitHooks.fileCoordinator = true;
            ++installedNow;
        }
    }

    // 14. Synthetic embedded.mobileprovision for unsigned IPAs
    if (!gKitHooks.provisioningProfile) {
        EnsureSyntheticProvisioningProfiles(calls);
        gKitHooks.provisioningProfile = true;
    }

    // 15. OpenGLES (EAGLContext) & GLKit (GLKView) bridge
    if (!gKitHooks.openGLES) {
        if (void *eaglCls = calls.getClass("EAGLContext")) {
            SwizzleInstanceMethod(calls, eaglCls, "initWithAPI:", reinterpret_cast<void *>(HookEaglInitWithApi));
            SwizzleInstanceMethod(calls, eaglCls, "initWithAPI:sharegroup:", reinterpret_cast<void *>(HookEaglInitWithApiSharegroup));
            SwizzleInstanceMethod(calls, eaglCls, "API", reinterpret_cast<void *>(HookEaglApi));
            SwizzleInstanceMethod(calls, eaglCls, "sharegroup", reinterpret_cast<void *>(HookEaglSharegroup));
            SwizzleInstanceMethod(calls, eaglCls, "renderbufferStorage:fromDrawable:", reinterpret_cast<void *>(HookEaglReturnYes2));
            SwizzleInstanceMethod(calls, eaglCls, "presentRenderbuffer:", reinterpret_cast<void *>(HookEaglReturnYes1));
            SwizzleInstanceMethod(calls, eaglCls, "isMultiThreaded", reinterpret_cast<void *>(HookEaglReturnNo));
            SwizzleInstanceMethod(calls, eaglCls, "setMultiThreaded:", reinterpret_cast<void *>(HookEaglSetBoolNoop));
            SwizzleInstanceMethod(calls, eaglCls, "dealloc", reinterpret_cast<void *>(HookEaglDealloc));
            SwizzleClassMethod(calls, eaglCls, "setCurrentContext:", reinterpret_cast<void *>(HookEaglSetCurrentContext));
            SwizzleClassMethod(calls, eaglCls, "currentContext", reinterpret_cast<void *>(HookEaglCurrentContext));
            if (void *glkCls = calls.getClass("GLKView")) {
                SwizzleInstanceMethod(calls, glkCls, "setContext:", reinterpret_cast<void *>(HookGlkViewSetContext));
                SwizzleInstanceMethod(calls, glkCls, "context", reinterpret_cast<void *>(HookGlkViewContext));
                SwizzleInstanceMethod(calls, glkCls, "display", reinterpret_cast<void *>(HookNoopVoid));
                SwizzleInstanceMethod(calls, glkCls, "bindDrawable", reinterpret_cast<void *>(HookNoopVoid));
                SwizzleInstanceMethod(calls, glkCls, "deleteDrawable", reinterpret_cast<void *>(HookNoopVoid));
            }
            gKitHooks.openGLES = true;
            ++installedNow;
        }
    }

    if (installedNow > 0) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosKits",
            "Installed %{public}d Kit bridges (haptics=%{public}d audio=%{public}d notif=%{public}d loc=%{public}d motion=%{public}d ck=%{public}d cd=%{public}d photos=%{public}d la=%{public}d sk=%{public}d bt=%{public}d ud=%{public}d fc=%{public}d gles=%{public}d)",
            installedNow, gKitHooks.haptics, gKitHooks.audioSession, gKitHooks.userNotifications,
            gKitHooks.coreLocation, gKitHooks.coreMotion, gKitHooks.cloudKit, gKitHooks.coreData,
            gKitHooks.photos, gKitHooks.localAuth, gKitHooks.storeKit, gKitHooks.bluetooth,
            gKitHooks.userDefaults, gKitHooks.fileCoordinator, gKitHooks.openGLES);
    }
}

} // namespace hm::probe
#else
namespace hm::probe {
void EnsureKitBridgesInstalled(GuestSceneCalls &) {}
} // namespace hm::probe
#endif
