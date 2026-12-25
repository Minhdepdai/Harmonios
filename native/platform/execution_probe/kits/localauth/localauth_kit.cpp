#include "localauth_kit.h"

#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <cstring>
#include <dlfcn.h>
#include <mutex>
#include <string>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {

PerGuestState<bool> gInstalled;

// HarmonyOS UserAuth C ABI constants (loaded dynamically via dlopen("libuserauth.so"))
// AuthType: PIN = 1, FACE = 2, FINGERPRINT = 4
// AuthTrustLevel: ATL1 = 10000, ATL2 = 20000, ATL3 = 30000, ATL4 = 40000
constexpr int32_t kOhAuthTypePin = 1;
constexpr int32_t kOhAuthTypeFace = 2;
constexpr int32_t kOhAuthTypeFingerprint = 4;
constexpr int32_t kOhAuthTrustLevel1 = 10000;
constexpr int32_t kOhUserAuthSuccess = 0;

struct OhUserAuthState {
    std::once_flag initOnce;
    void *handle = nullptr;

    // Possible symbol variants across HarmonyOS API versions
    using GetAvailFn = int32_t (*)(int32_t authType, int32_t authTrustLevel);
    using AuthCbFn = void (*)(uint64_t contextId, int32_t result, const uint8_t *token, uint32_t tokenLen, void *userData);
    using StartAuthFn = uint64_t (*)(int32_t authType, int32_t authTrustLevel, const char *title, AuthCbFn callback, void *userData);
    using CancelAuthFn = int32_t (*)(uint64_t contextId);

    GetAvailFn getAvailableStatus = nullptr;
    StartAuthFn startAuth = nullptr;
    CancelAuthFn cancelAuth = nullptr;

    void EnsureLoaded()
    {
        std::call_once(initOnce, [this]() {
            static const char *const kLibs[] = {
                "libuserauth.so",
                "libuserauth_ndk.z.so",
                "libuseriam_userauth.so",
            };
            for (const char *lib : kLibs) {
                handle = dlopen(lib, RTLD_LAZY | RTLD_LOCAL);
                if (handle) break;
            }
            if (handle) {
                getAvailableStatus = reinterpret_cast<GetAvailFn>(dlsym(handle, "OH_UserAuth_GetAvailableStatus"));
                if (!getAvailableStatus) {
                    getAvailableStatus = reinterpret_cast<GetAvailFn>(dlsym(handle, "UserAuth_GetAvailableStatus"));
                }
                startAuth = reinterpret_cast<StartAuthFn>(dlsym(handle, "OH_UserAuth_StartAuth"));
                if (!startAuth) {
                    startAuth = reinterpret_cast<StartAuthFn>(dlsym(handle, "UserAuth_StartAuth"));
                }
                cancelAuth = reinterpret_cast<CancelAuthFn>(dlsym(handle, "OH_UserAuth_CancelAuth"));
                if (!cancelAuth) {
                    cancelAuth = reinterpret_cast<CancelAuthFn>(dlsym(handle, "UserAuth_CancelAuth"));
                }
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosLocalAuth",
                "OH_UserAuth loader: lib=%{public}d avail=%{public}d start=%{public}d cancel=%{public}d",
                handle != nullptr, getAvailableStatus != nullptr, startAuth != nullptr, cancelAuth != nullptr);
        });
    }
};

OhUserAuthState &UserAuth()
{
    static OhUserAuthState s;
    return s;
}

extern "C" bool hm_graphics_wait_leave();
extern "C" void hm_graphics_wait_enter();

bool IsStandaloneLocalAuthMode()
{
    return !CurrentSession().fullSimulatorProcess.load(std::memory_order_acquire);
}

int32_t SelectOhAuthTypeForPolicy(int64_t policy)
{
    auto &ua = UserAuth();
    ua.EnsureLoaded();
    if (!ua.getAvailableStatus) {
        return kOhAuthTypeFace;
    }
    if (ua.getAvailableStatus(kOhAuthTypeFace, kOhAuthTrustLevel1) == kOhUserAuthSuccess) {
        return kOhAuthTypeFace;
    }
    if (ua.getAvailableStatus(kOhAuthTypeFingerprint, kOhAuthTrustLevel1) == kOhUserAuthSuccess) {
        return kOhAuthTypeFingerprint;
    }
    // Policy 2 = DeviceOwnerAuthentication (allows PIN/passcode fallback)
    if (policy == 2 && ua.getAvailableStatus(kOhAuthTypePin, kOhAuthTrustLevel1) == kOhUserAuthSuccess) {
        return kOhAuthTypePin;
    }
    return 0;
}

struct SyncUserAuthWaiter {
    std::mutex mu;
    std::condition_variable cv;
    bool done = false;
    int32_t result = -1;
};

void OnOhUserAuthResult(uint64_t, int32_t result, const uint8_t *, uint32_t, void *userData)
{
    auto *w = static_cast<SyncUserAuthWaiter *>(userData);
    if (!w) return;
    {
        std::lock_guard<std::mutex> lock(w->mu);
        w->result = result;
        w->done = true;
    }
    w->cv.notify_all();
}

// Returns: 1 = OH_UserAuth succeeded, 0 = OH_UserAuth failed/cancelled (outLaErr set), -1 = OH_UserAuth unavailable (caller should fallback)
int TryEvaluateWithOhUserAuth(int64_t policy, const std::string &reason, int64_t &outLaErr)
{
    auto &ua = UserAuth();
    ua.EnsureLoaded();
    if (!ua.startAuth) return -1;

    int32_t authType = SelectOhAuthTypeForPolicy(policy);
    if (authType == 0) {
        // No enrolled biometric/PIN reported by OH_UserAuth; fall back cleanly in standalone mode.
        return -1;
    }

    auto waiter = std::make_shared<SyncUserAuthWaiter>();
    const char *title = reason.empty() ? "Authenticate" : reason.c_str();
    const bool leftGate = hm_graphics_wait_leave();
    const uint64_t ctxId = ua.startAuth(authType, kOhAuthTrustLevel1, title, &OnOhUserAuthResult, waiter.get());
    if (ctxId == 0) {
        if (leftGate) hm_graphics_wait_enter();
        return -1;
    }
    bool completed = false;
    int32_t authResult = -1;
    {
        std::unique_lock<std::mutex> lock(waiter->mu);
        completed = waiter->cv.wait_for(lock, std::chrono::seconds(30), [&]() { return waiter->done; });
        authResult = waiter->result;
    }
    if (!completed && ua.cancelAuth) {
        ua.cancelAuth(ctxId);
    }
    if (leftGate) hm_graphics_wait_enter();

    if (completed && authResult == kOhUserAuthSuccess) {
        return 1;
    }
    // Map OH_UserAuth failure/cancel to LAError (-2 = userCancel, -1 = authenticationFailed)
    outLaErr = (authResult == 12500003 || authResult == 3) ? -2 : -1;
    return 0;
}

bool HookLACanEvaluatePolicy(void *, void *, int64_t policy, void **errorOut)
{
    GuestX18Guard guard;
    if (IsStandaloneLocalAuthMode()) {
        // Support standard LAPolicy values cleanly in standalone mode:
        // 1 = DeviceOwnerAuthenticationWithBiometrics, 2 = DeviceOwnerAuthentication,
        // 3 = BiometricsOrWatch, 4 = BiometricsOrCompanion.
        auto &ua = UserAuth();
        ua.EnsureLoaded();
        if (ua.getAvailableStatus) {
            const int32_t authType = SelectOhAuthTypeForPolicy(policy);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosLocalAuth",
                "LAContext.canEvaluatePolicy:%{public}lld -> OH_UserAuth authType=%{public}d",
                static_cast<long long>(policy), authType);
            if (authType != 0) {
                if (errorOut) *errorOut = nullptr;
                return true;
            }
            // Fall through to standalone YES so apps without enrolled device biometrics still function
        }
        if (errorOut) *errorOut = nullptr;
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosLocalAuth",
            "LAContext.canEvaluatePolicy:%{public}lld -> YES (standalone)",
            static_cast<long long>(policy));
        return true;
    }
    if (errorOut) {
        GuestSceneCalls calls;
        *errorOut = CreateGuestNSError(calls, "com.apple.LocalAuthentication", -6);
    }
    return false;
}

void HookLAEvaluatePolicy(void *, void *, int64_t policy, void *reasonObj, void *reply)
{
    GuestX18Guard guard;
    if (!reply) return;
    GuestSceneCalls calls;
    if (IsStandaloneLocalAuthMode()) {
        const std::string reason = GuestStringToUtf8(calls, reasonObj);
        int64_t laErr = -1;
        const int ohRc = TryEvaluateWithOhUserAuth(policy, reason, laErr);
        if (ohRc == 1) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosLocalAuth",
                "LAContext.evaluatePolicy:%{public}lld reason=%{public}s -> YES (OH_UserAuth)",
                static_cast<long long>(policy), reason.c_str());
            InvokeBlockBoolPtr(reply, true, nullptr);
            return;
        }
        if (ohRc == 0) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosLocalAuth",
                "LAContext.evaluatePolicy:%{public}lld reason=%{public}s -> NO err=%{public}lld (OH_UserAuth)",
                static_cast<long long>(policy), reason.c_str(), static_cast<long long>(laErr));
            void *err = CreateGuestNSError(calls, "com.apple.LocalAuthentication", laErr);
            InvokeBlockBoolPtr(reply, false, err);
            return;
        }
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosLocalAuth",
            "LAContext.evaluatePolicy:%{public}lld reason=%{public}s -> YES (standalone fallback)",
            static_cast<long long>(policy), reason.c_str());
        InvokeBlockBoolPtr(reply, true, nullptr);
        return;
    }
    void *err = CreateGuestNSError(calls, "com.apple.LocalAuthentication", -6);
    InvokeBlockBoolPtr(reply, false, err);
}

void HookLAEvaluateAccessControl(void *, void *, void *, int64_t operation, void *reasonObj, void *reply)
{
    GuestX18Guard guard;
    if (!reply) return;
    GuestSceneCalls calls;
    if (IsStandaloneLocalAuthMode()) {
        const std::string reason = GuestStringToUtf8(calls, reasonObj);
        int64_t laErr = -1;
        const int ohRc = TryEvaluateWithOhUserAuth(2 /* DeviceOwnerAuthentication */, reason, laErr);
        if (ohRc == 1) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosLocalAuth",
                "LAContext.evaluateAccessControl op=%{public}lld reason=%{public}s -> YES (OH_UserAuth)",
                static_cast<long long>(operation), reason.c_str());
            InvokeBlockBoolPtr(reply, true, nullptr);
            return;
        }
        if (ohRc == 0) {
            void *err = CreateGuestNSError(calls, "com.apple.LocalAuthentication", laErr);
            InvokeBlockBoolPtr(reply, false, err);
            return;
        }
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosLocalAuth",
            "LAContext.evaluateAccessControl op=%{public}lld reason=%{public}s -> YES (standalone fallback)",
            static_cast<long long>(operation), reason.c_str());
        InvokeBlockBoolPtr(reply, true, nullptr);
        return;
    }
    void *err = CreateGuestNSError(calls, "com.apple.LocalAuthentication", -6);
    InvokeBlockBoolPtr(reply, false, err);
}

int64_t HookLABiometryType(void *, void *)
{
    GuestX18Guard guard;
    if (!IsStandaloneLocalAuthMode()) return 0;
    auto &ua = UserAuth();
    ua.EnsureLoaded();
    if (ua.getAvailableStatus) {
        if (ua.getAvailableStatus(kOhAuthTypeFace, kOhAuthTrustLevel1) == kOhUserAuthSuccess) {
            return 2; // LABiometryTypeFaceID
        }
        if (ua.getAvailableStatus(kOhAuthTypeFingerprint, kOhAuthTrustLevel1) == kOhUserAuthSuccess) {
            return 1; // LABiometryTypeTouchID
        }
    }
    // Fallback: 2 = LABiometryTypeFaceID in standalone
    return 2;
}

void *HookLAEvaluatedPolicyDomainState(void *, void *)
{
    GuestX18Guard guard;
    if (!IsStandaloneLocalAuthMode()) return nullptr;
    GuestSceneCalls calls;
    void *nsDataCls = calls.getClass("NSData");
    if (!nsDataCls) return nullptr;
    void *imp = calls.lookup(nsDataCls, "dataWithBytes:length:");
    if (!imp) return nullptr;
    static const uint8_t kDomainState[16] = {
        0x48, 0x4d, 0x4f, 0x53, 0x4c, 0x41, 0x44, 0x53,
        0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08
    };
    using DataFn = void *(*)(void *, void *, const void *, unsigned long);
    SyncCurrentGuestX18();
    return reinterpret_cast<DataFn>(imp)(
        nsDataCls, calls.selector("dataWithBytes:length:"), kDomainState, sizeof(kDomainState));
}

void HookLAInvalidate(void *, void *)
{
    GuestX18Guard guard;
}

} // namespace

void ResetLocalAuthKit() { gInstalled.eraseCurrent(); }

bool InstallLocalAuthKit(GuestSceneCalls &calls)
{
    if (gInstalled.current()) return false;
    void *cls = calls.getClass("LAContext");
    if (!cls) return false;
    UserAuth().EnsureLoaded();
    SwizzleInstanceMethod(calls, cls, "canEvaluatePolicy:error:", reinterpret_cast<void *>(&HookLACanEvaluatePolicy));
    SwizzleInstanceMethod(calls, cls, "evaluatePolicy:localizedReason:reply:", reinterpret_cast<void *>(&HookLAEvaluatePolicy));
    SwizzleInstanceMethod(calls, cls, "evaluateAccessControl:operation:localizedReason:reply:",
        reinterpret_cast<void *>(&HookLAEvaluateAccessControl));
    if (IsStandaloneLocalAuthMode()) {
        SwizzleInstanceMethod(calls, cls, "biometryType", reinterpret_cast<void *>(&HookLABiometryType));
        SwizzleInstanceMethod(calls, cls, "evaluatedPolicyDomainState", reinterpret_cast<void *>(&HookLAEvaluatedPolicyDomainState));
        SwizzleInstanceMethod(calls, cls, "invalidate", reinterpret_cast<void *>(&HookLAInvalidate));
    }
    gInstalled.current() = true;
    return true;
}

} // namespace hm::probe::kits

extern "C" __attribute__((visibility("default")))
bool hm_localauth_authenticate_sync(int64_t policy, const char *reason)
{
    if (!hm::probe::kits::IsStandaloneLocalAuthMode()) {
        return false;
    }
    int64_t laErr = -1;
    const std::string r = reason ? std::string(reason) : std::string("Keychain Access");
    const int ohRc = hm::probe::kits::TryEvaluateWithOhUserAuth(policy, r, laErr);
    if (ohRc == 0) {
        return false;
    }
    // ohRc == 1 (OH_UserAuth succeeded) or -1 (unavailable -> clean standalone fallback)
    return true;
}
#endif
