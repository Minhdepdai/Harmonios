#include "internal.h"
#include "probe_agent.h"
#include <chrono>
#include "jsvm_bridge.h"
#include "process_profile.h"
#include "scene.h"
#include "webkit_bridge.h"
#include "kits/audio/audio_kit.h"
#include "kits/bluetooth/bluetooth_kit.h"
#include "kits/control_center/control_center_kit.h"
#include "kits/foundation/foundation_kit.h"
#include "kits/haptics/haptics_kit.h"
#include "kits/security/security_kit.h"
#include "kits/iconservices/iconservices_kit.h"
#include "kits/location/location_kit.h"
#include "kits/network/dns_kit.h"
#include "kits/network/urlsession_kit.h"
#include "kits/opengles/opengles_kit.h"
#include "kits/storekit/storekit_kit.h"
#include "ca_layer_renderer.h"
#include "../vpm_simulator.h"

extern "C" const char *hm_metal_objc_last_error();

namespace hm::probe {

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
void *BuildCompleteStandaloneTraitCollection(GuestSceneCalls &calls, void *baseTraits);

namespace {

enum LinkedKitFlag : uint32_t {
    kLinkedNone      = 0,
    kLinkedAudio     = 1u << 0,
    kLinkedOpenGLES  = 1u << 1,
    kLinkedLocation  = 1u << 2,
    kLinkedStore     = 1u << 3,
    kLinkedATT       = 1u << 4,
    kLinkedTelephony = 1u << 5,
    kLinkedBluetooth = 1u << 6,
    kLinkedNetwork   = 1u << 7,
    kLinkedSecurity  = 1u << 8,
    kLinkedHaptics   = 1u << 9,
};

uint32_t ScanLinkedKits()
{
    using DlsymFn = void *(*)(void *, const char *);
    using ImageCountFn = uint32_t (*)();
    using ImageHeaderFn = const uint8_t *(*)(uint32_t);
    using ImageNameFn = const char *(*)(uint32_t);

    const auto dlsymFn = reinterpret_cast<DlsymFn>(GuestObjcRuntimeSymbol("_dlsym"));
    if (!dlsymFn) return ~0u;
    void *const rtldDefault = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
    const auto imgCountFn = reinterpret_cast<ImageCountFn>(
        hm_pac_strip_instruction(reinterpret_cast<uint64_t>(dlsymFn(rtldDefault, "_dyld_image_count"))));
    const auto imgHdrFn = reinterpret_cast<ImageHeaderFn>(
        hm_pac_strip_instruction(reinterpret_cast<uint64_t>(dlsymFn(rtldDefault, "_dyld_get_image_header"))));
    const auto imgNameFn = reinterpret_cast<ImageNameFn>(
        hm_pac_strip_instruction(reinterpret_cast<uint64_t>(dlsymFn(rtldDefault, "_dyld_get_image_name"))));
    if (!imgCountFn || !imgHdrFn || !imgNameFn) return ~0u;

    struct MachHeader64Min {
        uint32_t magic;
        uint32_t cputype;
        uint32_t cpusubtype;
        uint32_t filetype;
        uint32_t ncmds;
        uint32_t sizeofcmds;
        uint32_t flags;
        uint32_t reserved;
    };
    struct LoadCmdMin {
        uint32_t cmd;
        uint32_t cmdsize;
    };

    constexpr uint32_t kMhMagic64 = 0xfeedfacfU;
    constexpr uint32_t kLcReqDylib = 0x80000000U;
    constexpr uint32_t kLcLoadDylib = 0x0cU;
    constexpr uint32_t kLcLoadWeakDylib = 0x18U | kLcReqDylib;
    constexpr uint32_t kLcReexportDylib = 0x1fU | kLcReqDylib;

    uint32_t mask = kLinkedNone;
    const uint32_t count = imgCountFn();
    for (uint32_t i = 0; i < count; ++i) {
        const char *name = imgNameFn(i);
        if (!name || std::strstr(name, ".app/") == nullptr) continue;
        const uint8_t *hdrBytes = imgHdrFn(i);
        if (!hdrBytes) continue;
        MachHeader64Min mh {};
        std::memcpy(&mh, hdrBytes, sizeof(mh));
        if (mh.magic != kMhMagic64 || mh.ncmds > 4096 || mh.sizeofcmds > (4u << 20)) continue;
        const uint8_t *cursor = hdrBytes + sizeof(MachHeader64Min);
        const uint8_t *end = cursor + mh.sizeofcmds;
        for (uint32_t c = 0; c < mh.ncmds && cursor + sizeof(LoadCmdMin) <= end; ++c) {
            LoadCmdMin lc {};
            std::memcpy(&lc, cursor, sizeof(lc));
            if (lc.cmdsize < sizeof(LoadCmdMin) || cursor + lc.cmdsize > end) break;
            if ((lc.cmd == kLcLoadDylib || lc.cmd == kLcLoadWeakDylib || lc.cmd == kLcReexportDylib) &&
                lc.cmdsize >= 24) {
                uint32_t strOff = 0;
                std::memcpy(&strOff, cursor + 8, sizeof(strOff));
                if (strOff >= 24 && strOff < lc.cmdsize) {
                    const char *lib = reinterpret_cast<const char *>(cursor + strOff);
                    const size_t maxLen = lc.cmdsize - strOff;
                    auto has = [&](const char *needle) {
                        const size_t nlen = std::strlen(needle);
                        if (nlen > maxLen) return false;
                        return std::strstr(lib, needle) != nullptr;
                    };
                    if (has("/AVFAudio.framework/") || has("/AVFoundation.framework/") ||
                        has("/AudioToolbox.framework/") || has("/MediaPlayer.framework/")) {
                        mask |= kLinkedAudio;
                    }
                    if (has("/OpenGLES.framework/") || has("/GLKit.framework/")) {
                        mask |= kLinkedOpenGLES;
                    }
                    if (has("/CoreLocation.framework/") || has("/MapKit.framework/")) {
                        mask |= kLinkedLocation;
                    }
                    if (has("/StoreKit.framework/")) {
                        mask |= kLinkedStore;
                    }
                    if (has("/AppTrackingTransparency.framework/")) {
                        mask |= kLinkedATT;
                    }
                    if (has("/CoreTelephony.framework/")) {
                        mask |= kLinkedTelephony;
                    }
                    if (has("/CoreBluetooth.framework/")) {
                        mask |= kLinkedBluetooth;
                    }
                    if (has("/CFNetwork.framework/") || has("/Network.framework/") ||
                        has("/WebKit.framework/") || has("/Foundation.framework/")) {
                        mask |= kLinkedNetwork;
                    }
                    if (has("/Security.framework/")) {
                        mask |= kLinkedSecurity;
                    }
                    if (has("/CoreHaptics.framework/") || has("/UIKit.framework/")) {
                        mask |= kLinkedHaptics;
                    }
                }
            }
            cursor += lc.cmdsize;
        }
    }
    return mask;
}

// Pure leaf IMP (`mov w0, #0; ret`): safe to invoke directly from guest ARM64
// code with guest x18 active (touches no host TLS or libc state).
bool SimIconServicesReturnFalse(void *, void *)
{
    return false;
}

using PostNotifImp = void (*)(void *, void *, void *, void *, void *);
struct PostNotifSlot {
    std::atomic<uint64_t> cacheBase {0};
    std::atomic<uintptr_t> origImp {0};
    std::atomic<uintptr_t> dictationNotifPtr {0};
    std::atomic<uint32_t> dictationCount {0};
};
PostNotifSlot g_postNotifSlots[64];

PostNotifSlot *LookupPostNotifSlot(uint64_t logicalPid)
{
    for (auto &slot : g_postNotifSlots) {
        if (slot.cacheBase.load(std::memory_order_acquire) == logicalPid) {
            return &slot;
        }
    }
    return nullptr;
}

void StorePostNotifOrig(uint64_t logicalPid, PostNotifImp orig, uintptr_t dictationNotifPtr)
{
    for (auto &slot : g_postNotifSlots) {
        uint64_t cur = slot.cacheBase.load(std::memory_order_acquire);
        if (cur == logicalPid) {
            slot.origImp.store(reinterpret_cast<uintptr_t>(orig), std::memory_order_release);
            slot.dictationNotifPtr.store(dictationNotifPtr, std::memory_order_release);
            slot.dictationCount.store(0, std::memory_order_release);
            return;
        }
        if (cur == 0 && slot.cacheBase.compare_exchange_strong(cur, logicalPid, std::memory_order_acq_rel)) {
            slot.origImp.store(reinterpret_cast<uintptr_t>(orig), std::memory_order_release);
            slot.dictationNotifPtr.store(dictationNotifPtr, std::memory_order_release);
            slot.dictationCount.store(0, std::memory_order_release);
            return;
        }
    }
}

void HookPostNotificationName(void *self, void *sel, void *name, void *obj, void *userInfo)
{
    const uint64_t logicalPid = CurrentSession().logicalPid;
    PostNotifSlot *slot = LookupPostNotifSlot(logicalPid);
    if (!slot) return;
    const auto orig = reinterpret_cast<PostNotifImp>(slot->origImp.load(std::memory_order_acquire));
    if (!orig) return;

    // AssistantServices + UIDictationController enters a 100 Hz feedback loop
    // posting UIKeyboardDictationAvailabilityDidChangeNotification when
    // assistantd is unavailable, saturating the main thread of Spotlight,
    // Notes, Safari, etc. with 2,400 faccessat/s and leaking memory until OOM.
    const uintptr_t dictPtr = slot->dictationNotifPtr.load(std::memory_order_acquire);
    if (name && dictPtr && reinterpret_cast<uintptr_t>(name) == dictPtr) {
        const uint32_t cnt = slot->dictationCount.fetch_add(1, std::memory_order_relaxed) + 1;
        if (cnt > 1) {
            if (cnt == 2) {
                GuestX18Guard x18Guard;
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosKbd",
                    "Suppressed UIKeyboardDictationAvailabilityDidChangeNotification storm for pid=%{public}llu",
                    static_cast<unsigned long long>(logicalPid));
            }
            return;
        }
    }
    SyncCurrentGuestX18();
    orig(self, sel, name, obj, userInfo);
}

static void LogDefaultFontChainDiag(GuestSceneCalls &calls, uint64_t pidKey)
{
    static std::atomic<bool> s_logged {false};
    if (s_logged.exchange(true, std::memory_order_acq_rel)) return;
    void *labelCls = calls.getClass("UILabel");
    void *fontCls = calls.getClass("UIFont");
    void *btnCls = calls.getClass("UIButton");
    void *labelDefault = nullptr;
    void *opticalFont = nullptr;
    void *btnDefault = nullptr;
    double defaultFontSize = 0.0;
    double buttonFontSize = 0.0;
    if (labelCls) {
        if (void *imp = calls.lookup(labelCls, "defaultFont")) {
            SyncCurrentGuestX18();
            labelDefault = reinterpret_cast<void *(*)(void *, void *)>(imp)(labelCls, calls.selector("defaultFont"));
        }
    }
    if (fontCls) {
        if (void *imp = calls.lookup(fontCls, "defaultFontSize")) {
            SyncCurrentGuestX18();
            defaultFontSize = reinterpret_cast<double (*)(void *, void *)>(imp)(fontCls, calls.selector("defaultFontSize"));
        }
        if (void *imp = calls.lookup(fontCls, "buttonFontSize")) {
            SyncCurrentGuestX18();
            buttonFontSize = reinterpret_cast<double (*)(void *, void *)>(imp)(fontCls, calls.selector("buttonFontSize"));
        }
        if (void *imp = calls.lookup(fontCls, "_opticalSystemFontOfSize:")) {
            SyncCurrentGuestX18();
            opticalFont = reinterpret_cast<void *(*)(void *, void *, double)>(imp)(fontCls, calls.selector("_opticalSystemFontOfSize:"), 15.0);
        }
    }
    if (btnCls) {
        using GetMethodFn = void *(*)(void *, void *);
        using GetImpFn = void *(*)(void *);
        const auto getMethod = reinterpret_cast<GetMethodFn>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
        const auto getImp = reinterpret_cast<GetImpFn>(GuestObjcRuntimeSymbol("_method_getImplementation"));
        void *sel = calls.selector("_defaultFontForIdiom:");
        if (getMethod && getImp && sel) {
            SyncCurrentGuestX18();
            if (void *m = getMethod(btnCls, sel)) {
                if (void *imp = getImp(m)) {
                    void *alloc = calls.callObject(btnCls, "alloc");
                    if (alloc) {
                        SyncCurrentGuestX18();
                        btnDefault = reinterpret_cast<void *(*)(void *, void *, long)>(imp)(alloc, sel, 0);
                    }
                }
            }
        }
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosFontGuard",
        "UpstreamFontDiag pid=%{public}llu labelDefault=%{public}p defaultSize=%{public}.1f buttonSize=%{public}.1f optical15=%{public}p btnDefaultIdiom0=%{public}p",
        static_cast<unsigned long long>(pidKey), labelDefault, defaultFontSize, buttonFontSize, opticalFont, btnDefault);
}

static void InstallAlertActionViewsGuard(GuestSceneCalls &calls)
{
    struct Entry {
        void (*origReload)(void *, void *);
        void *targetCls;
        ptrdiff_t actionViewsOffset;
        char ivarName[64];
    };
    static std::mutex s_mu;
    static std::unordered_map<uint64_t, Entry> s_entriesByPid;
    using GetMethodFn = void *(*)(void *, void *);
    using GetImpFn = void *(*)(void *);
    using SetImpFn = void *(*)(void *, void *);
    using CopyIvarsFn = void **(*)(void *, unsigned int *);
    using IvarNameFn = const char *(*)(void *);
    using IvarTypeFn = const char *(*)(void *);
    using IvarOffsetFn = ptrdiff_t (*)(void *);
    const auto getMethod = reinterpret_cast<GetMethodFn>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto getImp = reinterpret_cast<GetImpFn>(GuestObjcRuntimeSymbol("_method_getImplementation"));
    const auto setImp = reinterpret_cast<SetImpFn>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    const auto copyIvars = reinterpret_cast<CopyIvarsFn>(GuestObjcRuntimeSymbol("_class_copyIvarList"));
    const auto ivarNameFn = reinterpret_cast<IvarNameFn>(GuestObjcRuntimeSymbol("_ivar_getName"));
    const auto ivarTypeFn = reinterpret_cast<IvarTypeFn>(GuestObjcRuntimeSymbol("_ivar_getTypeEncoding"));
    const auto ivarOffsetFn = reinterpret_cast<IvarOffsetFn>(GuestObjcRuntimeSymbol("_ivar_getOffset"));
    if (!getMethod || !getImp || !setImp) return;

    void *reloadSel = calls.selector("_associateActionsWithActionViews");
    if (!reloadSel) return;

    const char *candidates[] = {
        "_UIAlertControllerPhoneTVMacView",
        "_UIAlertControllerView",
        "_UIAlertControllerInterfaceActionGroupView",
        "UIAlertController",
    };
    void *targetCls = nullptr;
    void *reloadMethod = nullptr;
    const char *matchedClsName = nullptr;
    SyncCurrentGuestX18();
    for (const char *clsName : candidates) {
        void *cls = calls.getClass(clsName);
        if (!cls) continue;
        SyncCurrentGuestX18();
        void *m = getMethod(cls, reloadSel);
        if (m) {
            targetCls = cls;
            reloadMethod = m;
            matchedClsName = clsName;
            break;
        }
    }
    if (!targetCls || !reloadMethod) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosAlertGuard",
            "No candidate class implements _associateActionsWithActionViews for pid=%{public}llu",
            static_cast<unsigned long long>(CurrentSession().logicalPid));
        return;
    }
    void *prevImp = getImp(reloadMethod);
    if (!prevImp) return;

    Entry entry {};
    entry.origReload = reinterpret_cast<void (*)(void *, void *)>(prevImp);
    entry.targetCls = targetCls;
    entry.actionViewsOffset = -1;
    if (copyIvars && ivarNameFn && ivarOffsetFn) {
        unsigned int count = 0;
        SyncCurrentGuestX18();
        void **ivars = copyIvars(targetCls, &count);
        for (unsigned int i = 0; ivars && i < count; ++i) {
            const char *name = ivarNameFn(ivars[i]);
            const char *type = ivarTypeFn ? ivarTypeFn(ivars[i]) : "";
            const ptrdiff_t off = ivarOffsetFn(ivars[i]);
            if (!name) continue;
            const bool looksLikeActionViews =
                std::strstr(name, "actionViews") != nullptr ||
                std::strstr(name, "ActionViews") != nullptr ||
                std::strstr(name, "actionView") != nullptr ||
                std::strstr(name, "ActionView") != nullptr;
            const bool isMutableArray = type && std::strstr(type, "NSMutableArray") != nullptr;
            if (looksLikeActionViews && (isMutableArray || entry.actionViewsOffset < 0)) {
                entry.actionViewsOffset = off;
                std::snprintf(entry.ivarName, sizeof(entry.ivarName), "%s", name);
                if (isMutableArray) break;
            }
        }
    }

    const uint64_t pidKey = CurrentSession().logicalPid ? CurrentSession().logicalPid : CurrentSession().g_guestBegin;
    {
        std::lock_guard<std::mutex> lock(s_mu);
        s_entriesByPid[pidKey] = entry;
    }

    struct Holder {
        static Entry Lookup(uint64_t key) {
            std::lock_guard<std::mutex> lock(s_mu);
            auto it = s_entriesByPid.find(key);
            return it != s_entriesByPid.end() ? it->second : Entry {};
        }
        static void HookReload(void *self, void *_cmd) {
            GuestX18Guard x18Guard;
            const uint64_t key = CurrentSession().logicalPid ? CurrentSession().logicalPid : CurrentSession().g_guestBegin;
            const Entry e = Lookup(key);
            if (!e.origReload) return;
            GuestSceneCalls c;
            uint64_t actionsCount = 0;
            if (self) {
                if (void *imp = c.lookup(self, "actions")) {
                    SyncCurrentGuestX18();
                    void *actions = reinterpret_cast<void *(*)(void *, void *)>(imp)(self, c.selector("actions"));
                    if (actions) {
                        if (void *cntImp = c.lookup(actions, "count")) {
                            SyncCurrentGuestX18();
                            actionsCount = reinterpret_cast<uint64_t (*)(void *, void *)>(cntImp)(actions, c.selector("count"));
                        }
                    }
                }
            }
            void *curVal = nullptr;
            if (self && e.actionViewsOffset > 0) {
                std::memcpy(&curVal,
                    reinterpret_cast<const uint8_t *>(self) + e.actionViewsOffset,
                    sizeof(curVal));
                if (!curVal) {
                    if (void *arrCls = c.getClass("NSMutableArray")) {
                        if (void *allocObj = c.callObject(arrCls, "alloc")) {
                            if (void *initObj = c.callObject(allocObj, "init")) {
                                std::memcpy(
                                    reinterpret_cast<uint8_t *>(self) + e.actionViewsOffset,
                                    &initObj, sizeof(initObj));
                                curVal = initObj;
                                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosAlertGuard",
                                    "Initialized nil %{public}s (+0x%{public}zx) to NSMutableArray=%{public}p before _associateActionsWithActionViews actions=%{public}llu pid=%{public}llu",
                                    e.ivarName, static_cast<size_t>(e.actionViewsOffset), initObj,
                                    static_cast<unsigned long long>(actionsCount),
                                    static_cast<unsigned long long>(key));
                            }
                        }
                    }
                }
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosAlertGuard",
                "_associateActionsWithActionViews self=%{public}p actions=%{public}llu ivar=%{public}s(+0x%{public}zx)=%{public}p pid=%{public}llu",
                self, static_cast<unsigned long long>(actionsCount),
                e.ivarName[0] ? e.ivarName : "<none>",
                e.actionViewsOffset > 0 ? static_cast<size_t>(e.actionViewsOffset) : 0,
                curVal, static_cast<unsigned long long>(key));
            SyncCurrentGuestX18();
            e.origReload(self, _cmd);
        }
    };
    SyncCurrentGuestX18();
    setImp(reloadMethod, reinterpret_cast<void *>(&Holder::HookReload));
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosAlertGuard",
        "Installed _associateActionsWithActionViews guard on %{public}s ivar=%{public}s(+0x%{public}zx) pid=%{public}llu",
        matchedClsName, entry.ivarName[0] ? entry.ivarName : "<none>",
        entry.actionViewsOffset > 0 ? static_cast<size_t>(entry.actionViewsOffset) : 0,
        static_cast<unsigned long long>(pidKey));
}

static void InstallWKWebViewNullPageGuard(GuestSceneCalls &calls)
{
    struct Entry {
        void (*origEval)(void *, void *, void *, void *);
        void (*origDealloc)(void *, void *);
        void (*superDealloc)(void *, void *);
        ptrdiff_t pageOffset;
    };
    static std::mutex s_mu;
    static std::unordered_map<uint64_t, Entry> s_entriesByPid;
    void *wkCls = calls.getClass("WKWebView");
    if (!wkCls) return;
    using GetMethodFn = void *(*)(void *, void *);
    using GetImpFn = void *(*)(void *);
    using SetImpFn = void *(*)(void *, void *);
    using GetIvarFn = void *(*)(void *, const char *);
    using IvarOffsetFn = ptrdiff_t (*)(void *);
    using GetSuperFn = void *(*)(void *);
    const auto getMethod = reinterpret_cast<GetMethodFn>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto getImp = reinterpret_cast<GetImpFn>(GuestObjcRuntimeSymbol("_method_getImplementation"));
    const auto setImp = reinterpret_cast<SetImpFn>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    const auto getIvar = reinterpret_cast<GetIvarFn>(GuestObjcRuntimeSymbol("_class_getInstanceVariable"));
    const auto ivarOffset = reinterpret_cast<IvarOffsetFn>(GuestObjcRuntimeSymbol("_ivar_getOffset"));
    const auto getSuper = reinterpret_cast<GetSuperFn>(GuestObjcRuntimeSymbol("_class_getSuperclass"));
    if (!getMethod || !getImp || !setImp || !getIvar || !ivarOffset) return;
    void *evalSel = calls.selector("evaluateJavaScript:completionHandler:");
    void *deallocSel = calls.selector("dealloc");
    if (!evalSel) return;
    SyncCurrentGuestX18();
    void *evalMethod = getMethod(wkCls, evalSel);
    void *deallocMethod = deallocSel ? getMethod(wkCls, deallocSel) : nullptr;
    void *superCls = getSuper ? getSuper(wkCls) : nullptr;
    void *superDeallocMethod = (superCls && deallocSel) ? getMethod(superCls, deallocSel) : nullptr;
    void *pageIvar = getIvar(wkCls, "_page");
    if (!evalMethod || !pageIvar) return;
    const ptrdiff_t pageOff = ivarOffset(pageIvar);
    if (pageOff <= 0) return;
    void *prevEvalImp = getImp(evalMethod);
    void *prevDeallocImp = deallocMethod ? getImp(deallocMethod) : nullptr;
    void *superDeallocImp = superDeallocMethod ? getImp(superDeallocMethod) : nullptr;
    if (!prevEvalImp) return;
    const uint64_t pidKey = CurrentSession().logicalPid ? CurrentSession().logicalPid : CurrentSession().g_guestBegin;
    {
        std::lock_guard<std::mutex> lock(s_mu);
        s_entriesByPid[pidKey] = {
            reinterpret_cast<void (*)(void *, void *, void *, void *)>(prevEvalImp),
            reinterpret_cast<void (*)(void *, void *)>(prevDeallocImp),
            reinterpret_cast<void (*)(void *, void *)>(superDeallocImp),
            pageOff
        };
    }
    struct Holder {
        static Entry Lookup(uint64_t key) {
            std::lock_guard<std::mutex> lock(s_mu);
            auto it = s_entriesByPid.find(key);
            return it != s_entriesByPid.end() ? it->second : Entry {nullptr, nullptr, nullptr, 0};
        }
        static void HookEval(void *self, void *_cmd, void *jsObj, void *completionBlock) {
            GuestX18Guard x18Guard;
            const uint64_t key = CurrentSession().logicalPid ? CurrentSession().logicalPid : CurrentSession().g_guestBegin;
            const Entry entry = Lookup(key);
            if (!entry.origEval) return;
            void *pagePtr = nullptr;
            if (self && entry.pageOffset > 0) {
                std::memcpy(&pagePtr,
                    reinterpret_cast<const uint8_t *>(self) + entry.pageOffset,
                    sizeof(pagePtr));
            }
            if (pagePtr) {
                SyncCurrentGuestX18();
                entry.origEval(self, _cmd, jsObj, completionBlock);
                return;
            }
            GuestSceneCalls c;
            const char *jsUtf8 = "";
            if (jsObj) {
                if (void *imp = c.lookup(jsObj, "UTF8String")) {
                    SyncCurrentGuestX18();
                    const char *s = reinterpret_cast<const char *(*)(void *, void *)>(imp)(
                        jsObj, c.selector("UTF8String"));
                    if (s) jsUtf8 = s;
                }
            }
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosWebKitGuard",
                "Guarded WKWebView evaluateJavaScript with null _page pid=%{public}llu self=%{public}p js=%{public}.80s",
                static_cast<unsigned long long>(key), self, jsUtf8);
            if (completionBlock) {
                void *resultObj = nullptr;
                if (jsUtf8 && std::strstr(jsUtf8, "userAgent") != nullptr) {
                    if (void *nsStrCls = c.getClass("NSString")) {
                        if (void *imp = c.lookup(nsStrCls, "stringWithUTF8String:")) {
                            SyncCurrentGuestX18();
                            resultObj = reinterpret_cast<void *(*)(void *, void *, const char *)>(imp)(
                                nsStrCls, c.selector("stringWithUTF8String:"),
                                "Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148");
                        }
                    }
                }
                struct GuestBlockLayout {
                    void *isa;
                    int32_t flags;
                    int32_t reserved;
                    void *invoke;
                };
                const auto *blk = reinterpret_cast<const GuestBlockLayout *>(completionBlock);
                if (blk->invoke) {
                    const auto fn = reinterpret_cast<void (*)(void *, void *, void *)>(
                        hm_pac_strip_instruction(reinterpret_cast<uint64_t>(blk->invoke)));
                    SyncCurrentGuestX18();
                    fn(completionBlock, resultObj, nullptr);
                }
            }
        }
        static void HookDealloc(void *self, void *_cmd) {
            GuestX18Guard x18Guard;
            const uint64_t key = CurrentSession().logicalPid ? CurrentSession().logicalPid : CurrentSession().g_guestBegin;
            const Entry entry = Lookup(key);
            if (!entry.origDealloc) return;
            void *pagePtr = nullptr;
            if (self && entry.pageOffset > 0) {
                std::memcpy(&pagePtr,
                    reinterpret_cast<const uint8_t *>(self) + entry.pageOffset,
                    sizeof(pagePtr));
            }
            if (pagePtr) {
                SyncCurrentGuestX18();
                entry.origDealloc(self, _cmd);
                return;
            }
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosWebKitGuard",
                "Guarded WKWebView dealloc with null _page pid=%{public}llu self=%{public}p",
                static_cast<unsigned long long>(key), self);
            if (entry.superDealloc) {
                SyncCurrentGuestX18();
                entry.superDealloc(self, _cmd);
            }
        }
    };
    SyncCurrentGuestX18();
    setImp(evalMethod, reinterpret_cast<void *>(&Holder::HookEval));
    if (deallocMethod && prevDeallocImp) {
        setImp(deallocMethod, reinterpret_cast<void *>(&Holder::HookDealloc));
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKitGuard",
        "Installed WKWebView null-_page guard for pid=%{public}llu pageOff=0x%{public}zx dealloc=%{public}d",
        static_cast<unsigned long long>(pidKey), static_cast<size_t>(pageOff),
        (deallocMethod && prevDeallocImp) ? 1 : 0);
}

static void InstallButtonFontGuard(GuestSceneCalls &calls)
{
    static std::mutex s_mu;
    static std::unordered_map<uint64_t, void *(*)(void *, void *)> s_origByPid;
    void *btnCls = calls.getClass("UIButton");
    if (!btnCls) return;
    using GetMethodFn = void *(*)(void *, void *);
    using GetImpFn = void *(*)(void *);
    using SetImpFn = void *(*)(void *, void *);
    const auto getMethod = reinterpret_cast<GetMethodFn>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto getImp = reinterpret_cast<GetImpFn>(GuestObjcRuntimeSymbol("_method_getImplementation"));
    const auto setImp = reinterpret_cast<SetImpFn>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!getMethod || !getImp || !setImp) return;
    void *sel = calls.selector("_font");
    if (!sel) return;
    SyncCurrentGuestX18();
    void *m = getMethod(btnCls, sel);
    if (!m) return;
    const uint64_t pidKey = CurrentSession().logicalPid ? CurrentSession().logicalPid : CurrentSession().g_guestBegin;
    LogDefaultFontChainDiag(calls, pidKey);
    void *prevImp = getImp(m);
    if (!prevImp) return;
    {
        std::lock_guard<std::mutex> lock(s_mu);
        s_origByPid[pidKey] = reinterpret_cast<void *(*)(void *, void *)>(prevImp);
    }
    struct Holder {
        static void *Hook(void *self, void *_cmd) {
            GuestX18Guard x18Guard;
            const uint64_t key = CurrentSession().logicalPid ? CurrentSession().logicalPid : CurrentSession().g_guestBegin;
            void *(*orig)(void *, void *) = nullptr;
            {
                std::lock_guard<std::mutex> lock(s_mu);
                auto it = s_origByPid.find(key);
                if (it != s_origByPid.end()) orig = it->second;
            }
            if (!orig) return nullptr;
            SyncCurrentGuestX18();
            void *res = orig(self, _cmd);
            if (!res) {
                // iOS 27 UIButton._font can return nil before _titleView is created
                // (when _buttonFlags bit 5 is clear), which causes
                // _UIButtonLegacyVisualProvider (cache+0x49fd2e8) to throw
                // @{NSFontAttributeName: nil, NSParagraphStyleAttributeName: ps}.
                GuestSceneCalls c;
                if (void *fontCls = c.getClass("UIFont")) {
                    void *sysSel = c.selector("systemFontOfSize:");
                    if (void *imp = c.lookup(fontCls, "systemFontOfSize:")) {
                        SyncCurrentGuestX18();
                        res = reinterpret_cast<void *(*)(void *, void *, double)>(imp)(fontCls, sysSel, 15.0);
                    }
                }
                static std::atomic<int> s_logs {0};
                if (s_logs.fetch_add(1, std::memory_order_relaxed) < 5) {
                    using ClassGetNameFn = const char *(*)(void *);
                    const auto classGetName = reinterpret_cast<ClassGetNameFn>(GuestObjcRuntimeSymbol("_object_getClassName"));
                    const char *clsName = (self && classGetName) ? classGetName(self) : "<nil>";
                    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosFontGuard",
                        "-[UIButton _font] was nil pid=%{public}llu cls=%{public}s -> fallback=%{public}p",
                        static_cast<unsigned long long>(key), clsName ? clsName : "<null>", res);
                }
            }
            return res;
        }
    };
    SyncCurrentGuestX18();
    void *orig = setImp(m, reinterpret_cast<void *>(&Holder::Hook));
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosFontGuard",
        "Installed -[UIButton _font] guard for pid=%{public}llu orig=%{public}p",
        static_cast<unsigned long long>(pidKey), orig);
}

static void InstallLayoutConstraintDiag(GuestSceneCalls &calls)
{
    static std::mutex s_mu;
    using ConstraintFn = void *(*)(void *, void *, void *, long, long, void *, long, double, double);
    static std::unordered_map<uint64_t, ConstraintFn> s_origByPid;
    void *cls = calls.getClass("NSLayoutConstraint");
    if (!cls) return;
    using GetClassMethodFn = void *(*)(void *, void *);
    using GetImpFn = void *(*)(void *);
    using SetImpFn = void *(*)(void *, void *);
    const auto getClassMethod = reinterpret_cast<GetClassMethodFn>(GuestObjcRuntimeSymbol("_class_getClassMethod"));
    const auto getImp = reinterpret_cast<GetImpFn>(GuestObjcRuntimeSymbol("_method_getImplementation"));
    const auto setImp = reinterpret_cast<SetImpFn>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!getClassMethod || !getImp || !setImp) return;
    void *sel = calls.selector("constraintWithItem:attribute:relatedBy:toItem:attribute:multiplier:constant:");
    if (!sel) return;
    SyncCurrentGuestX18();
    void *m = getClassMethod(cls, sel);
    if (!m) return;
    const uint64_t pidKey = CurrentSession().logicalPid ? CurrentSession().logicalPid : CurrentSession().g_guestBegin;
    void *prevImp = getImp(m);
    if (!prevImp) return;
    {
        std::lock_guard<std::mutex> lock(s_mu);
        s_origByPid[pidKey] = reinterpret_cast<ConstraintFn>(prevImp);
    }
    struct Holder {
        static void *Hook(void *self, void *_cmd, void *item, long attr1, long rel,
                          void *toItem, long attr2, double mult, double constant) {
            GuestX18Guard x18Guard;
            const uint64_t key = CurrentSession().logicalPid ? CurrentSession().logicalPid : CurrentSession().g_guestBegin;
            ConstraintFn orig = nullptr;
            {
                std::lock_guard<std::mutex> lock(s_mu);
                auto it = s_origByPid.find(key);
                if (it != s_origByPid.end()) orig = it->second;
            }
            if (!orig) return nullptr;
            const bool isSize = (attr1 == 7 || attr1 == 8); // NSLayoutAttributeWidth / Height
            if (item && !isSize && (!toItem || mult == 0.0)) {
                static std::atomic<int> s_logs {0};
                if (s_logs.fetch_add(1, std::memory_order_relaxed) < 8) {
                    GuestSceneCalls c;
                    void *superview = c.callObject(item, "superview");
                    using ClassGetNameFn = const char *(*)(void *);
                    const auto classGetName = reinterpret_cast<ClassGetNameFn>(GuestObjcRuntimeSymbol("_object_getClassName"));
                    const char *clsName = classGetName ? classGetName(item) : "?";
                    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosLayoutDiag",
                        "IllegalConstraint pid=%{public}llu item=%{public}p cls=%{public}s superview=%{public}p attr1=%{public}ld rel=%{public}ld toItem=%{public}p attr2=%{public}ld mult=%{public}.3f const=%{public}.3f",
                        static_cast<unsigned long long>(key), item, clsName ? clsName : "?", superview,
                        attr1, rel, toItem, attr2, mult, constant);
                }
                if (!toItem) {
                    toItem = item;
                    attr2 = attr1;
                    mult = 1.0;
                    constant = 0.0;
                }
            }
            SyncCurrentGuestX18();
            return orig(self, _cmd, item, attr1, rel, toItem, attr2, mult, constant);
        }
    };
    SyncCurrentGuestX18();
    (void)setImp(m, reinterpret_cast<void *>(&Holder::Hook));
}

struct StandaloneNavGuardState {
    std::atomic<uint64_t> sessionKey{0};
    std::atomic<uint64_t> origPush{0};
    std::atomic<uint64_t> origSetVCs{0};
    std::atomic<uint64_t> origPresent{0};
    std::atomic<uint64_t> origReload1{0};
    std::atomic<uint64_t> origReload2{0};
    std::atomic<uint64_t> origRkw{0};
    std::atomic<uint64_t> origExRaise{0};
    std::atomic<uint64_t> origExRaiseFmtArgs{0};
    std::atomic<uint64_t> origHandleFailure{0};
    std::atomic<uint64_t> origInsertArranged{0};
    std::atomic<uint64_t> origSetActive{0};
    std::atomic<uint64_t> origActivateAll{0};
    std::atomic<void *> objGetClass{nullptr};
    std::atomic<void *> msgSend0{nullptr};
    std::atomic<void *> clsLayoutGuide{nullptr};
    std::atomic<void *> clsButtonBarBtn{nullptr};
    std::atomic<void *> clsButtonBarStack{nullptr};
    std::atomic<void *> selFirstItem{nullptr};
    std::atomic<void *> selSecondItem{nullptr};
    std::atomic<void *> selOwningView{nullptr};
    std::atomic<void *> selSuperview{nullptr};
    std::atomic<void *> selRespondsTo{nullptr};
    std::atomic<void *> selObjAtIdx{nullptr};
    std::atomic<void *> selCount{nullptr};
    std::atomic<void *> selAddObject{nullptr};
    std::atomic<void *> clsMutArray{nullptr};
    std::atomic<void *> selArray{nullptr};
};
static StandaloneNavGuardState gNavGuard;

static bool IsBenignStandaloneLayoutExceptionMsg(const char *msg)
{
    if (!msg) return false;
    return std::strstr(msg, "Cannot activate a nil constraint") != nullptr ||
           std::strstr(msg, "MaskIV_Leading_BIB_Leadinng") != nullptr ||
           std::strstr(msg, "Unable to activate constraint with anchors") != nullptr ||
           std::strstr(msg, "no common ancestor") != nullptr ||
           std::strstr(msg, "On non-optimal path") != nullptr ||
           std::strstr(msg, "Minimizer") != nullptr;
}

static bool IsOrphanBarOrGuideConstraint(void *constraint)
{
    using ObjGetClassFn = void *(*)(void *);
    using MsgSend0Fn = void *(*)(void *, void *);
    using RespondsFn = bool (*)(void *, void *, void *);
    const auto msgSend0 = reinterpret_cast<MsgSend0Fn>(gNavGuard.msgSend0.load(std::memory_order_acquire));
    const auto objGetClass = reinterpret_cast<ObjGetClassFn>(gNavGuard.objGetClass.load(std::memory_order_acquire));
    if (!constraint || !msgSend0 || !objGetClass) return false;
    const auto responds = reinterpret_cast<RespondsFn>(msgSend0);
    void *selFirst = gNavGuard.selFirstItem.load(std::memory_order_acquire);
    void *selSecond = gNavGuard.selSecondItem.load(std::memory_order_acquire);
    void *selOwning = gNavGuard.selOwningView.load(std::memory_order_acquire);
    void *selSuper = gNavGuard.selSuperview.load(std::memory_order_acquire);
    void *selResp = gNavGuard.selRespondsTo.load(std::memory_order_acquire);
    if (!selFirst || !selSecond || !selOwning || !selSuper || !selResp) return false;

    void *first = msgSend0(constraint, selFirst);
    void *second = msgSend0(constraint, selSecond);
    if (!first || !second) return false;
    void *c1 = objGetClass(first);
    void *c2 = objGetClass(second);
    const bool g1 = responds(first, selResp, selOwning);
    const bool g2 = responds(second, selResp, selOwning);
    void *btnCls = gNavGuard.clsButtonBarBtn.load(std::memory_order_acquire);
    void *stkCls = gNavGuard.clsButtonBarStack.load(std::memory_order_acquire);
    if (!g1 && !g2 && c1 != btnCls && c2 != btnCls && c1 != stkCls && c2 != stkCls) {
        return false;
    }
    auto owningOrRoot = [&](void *item, bool isGuide) -> void * {
        void *view = isGuide ? msgSend0(item, selOwning) : item;
        if (!view || !responds(view, selResp, selSuper)) return nullptr;
        void *cur = view;
        for (int depth = 0; depth < 32; ++depth) {
            if (!responds(cur, selResp, selSuper)) break;
            void *sup = msgSend0(cur, selSuper);
            if (!sup) break;
            cur = sup;
        }
        return cur;
    };
    void *r1 = owningOrRoot(first, g1);
    void *r2 = owningOrRoot(second, g2);
    return !r1 || !r2 || (r1 != r2);
}

static void InstallStandaloneNavAndKeyboardGuards(GuestSceneCalls &calls)
{
    if (CurrentSession().fullSimulatorProcess.load(std::memory_order_acquire) || hm_vpm_simulator_active()) {
        return;
    }
    using GetMethodFn = void *(*)(void *, void *);
    using GetClassMethodFn = void *(*)(void *, void *);
    using SetImpFn = void *(*)(void *, void *);
    const auto getMethod = reinterpret_cast<GetMethodFn>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto getClassMethod = reinterpret_cast<GetClassMethodFn>(GuestObjcRuntimeSymbol("_class_getClassMethod"));
    const auto setImp = reinterpret_cast<SetImpFn>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!getMethod || !setImp) return;

    const uint64_t sessKey = CurrentSession().g_guestBegin ? CurrentSession().g_guestBegin : CurrentSession().logicalPid;
    if (sessKey != 0 && gNavGuard.sessionKey.exchange(sessKey, std::memory_order_acq_rel) != sessKey) {
        gNavGuard.origPush.store(0, std::memory_order_release);
        gNavGuard.origSetVCs.store(0, std::memory_order_release);
        gNavGuard.origPresent.store(0, std::memory_order_release);
        gNavGuard.origReload1.store(0, std::memory_order_release);
        gNavGuard.origReload2.store(0, std::memory_order_release);
        gNavGuard.origRkw.store(0, std::memory_order_release);
        gNavGuard.origExRaise.store(0, std::memory_order_release);
        gNavGuard.origExRaiseFmtArgs.store(0, std::memory_order_release);
        gNavGuard.origHandleFailure.store(0, std::memory_order_release);
        gNavGuard.origInsertArranged.store(0, std::memory_order_release);
        gNavGuard.origSetActive.store(0, std::memory_order_release);
        gNavGuard.origActivateAll.store(0, std::memory_order_release);
    }

    auto installIfUnset = [&](std::atomic<uint64_t> &slot, void *m, void *hookPtr) {
        if (!m || !hookPtr || slot.load(std::memory_order_acquire)) return;
        SyncCurrentGuestX18();
        void *prev = setImp(m, hookPtr);
        if (prev && prev != hookPtr) {
            slot.store(reinterpret_cast<uint64_t>(prev), std::memory_order_release);
        }
    };

    if (void *navCls = calls.getClass("UINavigationController")) {
        auto pushHook = +[](void *selfObj, void *selObj, void *vc, bool animated) {
            using OrigFn = void (*)(void *, void *, void *, bool);
            auto orig = reinterpret_cast<OrigFn>(gNavGuard.origPush.load(std::memory_order_acquire));
            if (!orig || !selfObj || !vc) return;
            GuestX18Guard x18Guard;
            static std::atomic<uint32_t> sLogs{0};
            if (sLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
                GuestSceneCalls c;
                const char *vcCls = c.getClassName(c.getObjectClass(vc));
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "[TUNE] nav_push nav=%{public}p vc=%{public}p(%{public}s) animated=%{public}d",
                    selfObj, vc, vcCls ? vcCls : "?", animated ? 1 : 0);
            }
            SyncCurrentGuestX18();
            orig(selfObj, selObj, vc, animated);
        };
        installIfUnset(gNavGuard.origPush, getMethod(navCls, calls.selector("pushViewController:animated:")),
            reinterpret_cast<void *>(+pushHook));

        auto setVCsHook = +[](void *selfObj, void *selObj, void *vcs, bool animated) {
            using OrigFn = void (*)(void *, void *, void *, bool);
            auto orig = reinterpret_cast<OrigFn>(gNavGuard.origSetVCs.load(std::memory_order_acquire));
            if (!orig || !selfObj || !vcs) return;
            GuestX18Guard x18Guard;
            SyncCurrentGuestX18();
            orig(selfObj, selObj, vcs, animated);
        };
        installIfUnset(gNavGuard.origSetVCs, getMethod(navCls, calls.selector("setViewControllers:animated:")),
            reinterpret_cast<void *>(+setVCsHook));
    }

    if (void *vcCls = calls.getClass("UIViewController")) {
        auto presentHook = +[](void *selfObj, void *selObj, void *vc, bool animated, void *completion) {
            using OrigFn = void (*)(void *, void *, void *, bool, void *);
            auto orig = reinterpret_cast<OrigFn>(gNavGuard.origPresent.load(std::memory_order_acquire));
            if (!orig || !selfObj || !vc) return;
            GuestX18Guard x18Guard;
            SyncCurrentGuestX18();
            orig(selfObj, selObj, vc, animated, completion);
        };
        installIfUnset(gNavGuard.origPresent, getMethod(vcCls, calls.selector("presentViewController:animated:completion:")),
            reinterpret_cast<void *>(+presentHook));
    }

    if (void *ksdCls = calls.getClass("UIKeyboardSceneDelegate")) {
        auto reload1Hook = +[](void *selfObj, void *selObj, void *responder) {
            using OrigFn = void (*)(void *, void *, void *);
            auto orig = reinterpret_cast<OrigFn>(gNavGuard.origReload1.load(std::memory_order_acquire));
            if (!orig || !selfObj || !responder) return;
            GuestX18Guard x18Guard;
            SyncCurrentGuestX18();
            orig(selfObj, selObj, responder);
        };
        installIfUnset(gNavGuard.origReload1, getMethod(ksdCls, calls.selector("_reloadInputViewsForResponder:")),
            reinterpret_cast<void *>(+reload1Hook));

        auto reload2Hook = +[](void *selfObj, void *selObj, void *responder) {
            using OrigFn = void (*)(void *, void *, void *);
            auto orig = reinterpret_cast<OrigFn>(gNavGuard.origReload2.load(std::memory_order_acquire));
            if (!orig || !selfObj || !responder) return;
            GuestX18Guard x18Guard;
            SyncCurrentGuestX18();
            orig(selfObj, selObj, responder);
        };
        installIfUnset(gNavGuard.origReload2, getMethod(ksdCls, calls.selector("_reloadInputViewsForKeyWindowSceneResponder:")),
            reinterpret_cast<void *>(+reload2Hook));
    }

    if (getClassMethod) {
        if (void *rkwCls = calls.getClass("UIRemoteKeyboardWindow")) {
            auto rkwHook = +[](void *selfObj, void *selObj, void *screen, bool create) -> void * {
                using OrigFn = void *(*)(void *, void *, void *, bool);
                auto orig = reinterpret_cast<OrigFn>(gNavGuard.origRkw.load(std::memory_order_acquire));
                if (!orig || !screen) return nullptr;
                GuestX18Guard x18Guard;
                SyncCurrentGuestX18();
                return orig(selfObj, selObj, screen, create);
            };
            installIfUnset(gNavGuard.origRkw,
                getClassMethod(rkwCls, calls.selector("remoteKeyboardWindowForScreen:create:")),
                reinterpret_cast<void *>(+rkwHook));
        }
    }

    if (void *exCls = calls.getClass("NSException")) {
        auto raiseHook = +[](void *selfObj, void *selObj) {
            using OrigFn = void (*)(void *, void *);
            auto orig = reinterpret_cast<OrigFn>(gNavGuard.origExRaise.load(std::memory_order_acquire));
            if (!orig || !selfObj) return;
            GuestX18Guard x18Guard;
            GuestSceneCalls c;
            void *reasonObj = c.callObject(selfObj, "reason");
            const char *reason = reasonObj ?
                reinterpret_cast<const char *>(c.callObject(reasonObj, "UTF8String")) : nullptr;
            if (IsBenignStandaloneLayoutExceptionMsg(reason)) {
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosException",
                    "[TUNE] suppressed_layout_exception reason=%{public}s", reason);
                return;
            }
            SyncCurrentGuestX18();
            orig(selfObj, selObj);
        };
        installIfUnset(gNavGuard.origExRaise, getMethod(exCls, calls.selector("raise")),
            reinterpret_cast<void *>(+raiseHook));

        if (getClassMethod) {
            auto raiseFmtHook = +[](void *selfObj, void *selObj, void *nameObj, void *fmtObj, void *argsPtr) {
                using OrigFn = void (*)(void *, void *, void *, void *, void *);
                auto orig = reinterpret_cast<OrigFn>(gNavGuard.origExRaiseFmtArgs.load(std::memory_order_acquire));
                if (!orig) return;
                GuestX18Guard x18Guard;
                GuestSceneCalls c;
                const char *fmt = fmtObj ?
                    reinterpret_cast<const char *>(c.callObject(fmtObj, "UTF8String")) : nullptr;
                if (IsBenignStandaloneLayoutExceptionMsg(fmt)) {
                    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosException",
                        "[TUNE] suppressed_raise_fmt fmt=%{public}s", fmt);
                    return;
                }
                SyncCurrentGuestX18();
                orig(selfObj, selObj, nameObj, fmtObj, argsPtr);
            };
            installIfUnset(gNavGuard.origExRaiseFmtArgs,
                getClassMethod(exCls, calls.selector("raise:format:arguments:")),
                reinterpret_cast<void *>(+raiseFmtHook));
        }
    }

    if (void *ahCls = calls.getClass("NSAssertionHandler")) {
        auto ahHook = +[](void *selfObj, void *selObj, void *methodSel, void *obj,
                          void *fileObj, long line, void *descObj) {
            using OrigFn = void (*)(void *, void *, void *, void *, void *, long, void *);
            auto orig = reinterpret_cast<OrigFn>(gNavGuard.origHandleFailure.load(std::memory_order_acquire));
            GuestX18Guard x18Guard;
            GuestSceneCalls c;
            const char *desc = descObj ?
                reinterpret_cast<const char *>(c.callObject(descObj, "UTF8String")) : nullptr;
            if (IsBenignStandaloneLayoutExceptionMsg(desc)) {
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosException",
                    "[TUNE] suppressed_assertion desc=%{public}s", desc);
                return;
            }
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosException",
                "[TUNE] assertion_passthrough desc=%{public}s", desc ? desc : "null");
            if (orig) {
                SyncCurrentGuestX18();
                orig(selfObj, selObj, methodSel, obj, fileObj, line, descObj);
            }
        };
        installIfUnset(gNavGuard.origHandleFailure,
            getMethod(ahCls, calls.selector("handleFailureInMethod:object:file:lineNumber:description:")),
            reinterpret_cast<void *>(+ahHook));
    }

    if (void *svCls = calls.getClass("UIStackView")) {
        auto insertHook = +[](void *selfObj, void *selObj, void *view, unsigned long index) {
            using OrigFn = void (*)(void *, void *, void *, unsigned long);
            auto orig = reinterpret_cast<OrigFn>(gNavGuard.origInsertArranged.load(std::memory_order_acquire));
            if (!orig || !selfObj || !view) return;
            GuestX18Guard x18Guard;
            GuestSceneCalls c;
            void *arr = c.callObject(selfObj, "arrangedSubviews");
            const unsigned long cnt = arr ? c.callCount(arr, "count") : 0;
            if (index > cnt) {
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                    "[TUNE] clamp_stack_insert view=%{public}p index=%{public}lu -> %{public}lu",
                    view, index, cnt);
                index = cnt;
            }
            SyncCurrentGuestX18();
            orig(selfObj, selObj, view, index);
        };
        installIfUnset(gNavGuard.origInsertArranged,
            getMethod(svCls, calls.selector("insertArrangedSubview:atIndex:")),
            reinterpret_cast<void *>(+insertHook));
    }

    if (void *lcCls = calls.getClass("NSLayoutConstraint")) {
        gNavGuard.objGetClass.store(reinterpret_cast<void *>(GuestObjcRuntimeSymbol("_object_getClass")), std::memory_order_release);
        gNavGuard.msgSend0.store(reinterpret_cast<void *>(GuestObjcRuntimeSymbol("_objc_msgSend")), std::memory_order_release);
        gNavGuard.clsLayoutGuide.store(calls.getClass("UILayoutGuide"), std::memory_order_release);
        gNavGuard.clsButtonBarBtn.store(calls.getClass("_UIButtonBarButton"), std::memory_order_release);
        gNavGuard.clsButtonBarStack.store(calls.getClass("_UIButtonBarStackView"), std::memory_order_release);
        gNavGuard.selFirstItem.store(calls.selector("firstItem"), std::memory_order_release);
        gNavGuard.selSecondItem.store(calls.selector("secondItem"), std::memory_order_release);
        gNavGuard.selOwningView.store(calls.selector("owningView"), std::memory_order_release);
        gNavGuard.selSuperview.store(calls.selector("superview"), std::memory_order_release);
        gNavGuard.selRespondsTo.store(calls.selector("respondsToSelector:"), std::memory_order_release);
        gNavGuard.selObjAtIdx.store(calls.selector("objectAtIndex:"), std::memory_order_release);
        gNavGuard.selCount.store(calls.selector("count"), std::memory_order_release);
        gNavGuard.selAddObject.store(calls.selector("addObject:"), std::memory_order_release);
        gNavGuard.clsMutArray.store(calls.getClass("NSMutableArray"), std::memory_order_release);
        gNavGuard.selArray.store(calls.selector("array"), std::memory_order_release);

        auto setActiveHook = +[](void *selfObj, void *selObj, bool active) {
            using OrigFn = void (*)(void *, void *, bool);
            auto orig = reinterpret_cast<OrigFn>(gNavGuard.origSetActive.load(std::memory_order_acquire));
            if (!orig || !selfObj) return;
            GuestX18Guard x18Guard;
            SyncCurrentGuestX18();
            if (active && IsOrphanBarOrGuideConstraint(selfObj)) return;
            orig(selfObj, selObj, active);
        };
        installIfUnset(gNavGuard.origSetActive, getMethod(lcCls, calls.selector("setActive:")),
            reinterpret_cast<void *>(+setActiveHook));

        if (getClassMethod) {
            auto activateAllHook = +[](void *selfObj, void *selObj, void *constraints) {
                using OrigFn = void (*)(void *, void *, void *);
                using MsgSend0Fn = void *(*)(void *, void *);
                using CountFn = unsigned long (*)(void *, void *);
                using AtIdxFn = void *(*)(void *, void *, unsigned long);
                using AddFn = void (*)(void *, void *, void *);
                auto orig = reinterpret_cast<OrigFn>(gNavGuard.origActivateAll.load(std::memory_order_acquire));
                const auto msgSend0 = reinterpret_cast<MsgSend0Fn>(gNavGuard.msgSend0.load(std::memory_order_acquire));
                if (!orig || !constraints) return;
                if (!msgSend0) {
                    SyncCurrentGuestX18();
                    orig(selfObj, selObj, constraints);
                    return;
                }
                GuestX18Guard x18Guard;
                SyncCurrentGuestX18();
                void *selCount = gNavGuard.selCount.load(std::memory_order_acquire);
                void *selAtIdx = gNavGuard.selObjAtIdx.load(std::memory_order_acquire);
                void *selAdd = gNavGuard.selAddObject.load(std::memory_order_acquire);
                void *clsMutArr = gNavGuard.clsMutArray.load(std::memory_order_acquire);
                void *selArr = gNavGuard.selArray.load(std::memory_order_acquire);
                const unsigned long cnt = reinterpret_cast<CountFn>(msgSend0)(constraints, selCount);
                bool needsFilter = false;
                for (unsigned long i = 0; i < cnt; ++i) {
                    void *item = reinterpret_cast<AtIdxFn>(msgSend0)(constraints, selAtIdx, i);
                    if (IsOrphanBarOrGuideConstraint(item)) {
                        needsFilter = true;
                        break;
                    }
                }
                if (!needsFilter) {
                    orig(selfObj, selObj, constraints);
                    return;
                }
                void *mutArr = (clsMutArr && selArr) ? msgSend0(clsMutArr, selArr) : nullptr;
                if (!mutArr) return;
                for (unsigned long i = 0; i < cnt; ++i) {
                    void *item = reinterpret_cast<AtIdxFn>(msgSend0)(constraints, selAtIdx, i);
                    if (item && !IsOrphanBarOrGuideConstraint(item)) {
                        reinterpret_cast<AddFn>(msgSend0)(mutArr, selAdd, item);
                    }
                }
                if (reinterpret_cast<CountFn>(msgSend0)(mutArr, selCount) > 0) {
                    orig(selfObj, selObj, mutArr);
                }
            };
            installIfUnset(gNavGuard.origActivateAll,
                getClassMethod(lcCls, calls.selector("activateConstraints:")),
                reinterpret_cast<void *>(+activateAllHook));
        }
    }
}

struct StandaloneFontGuardState {
    std::atomic<uint64_t> sessionKey{0};
    std::atomic<uint64_t> origBoldSystemFont{0};
    std::atomic<uint64_t> origItalicSystemFont{0};
    std::atomic<uint64_t> origMonoDigitSystemFont{0};
    std::atomic<uint64_t> origSystemFontWeightWidth{0};
    std::atomic<uint64_t> origOpticalSystemFont{0};
    std::atomic<uint64_t> origLabelDefaultFont{0};
    std::atomic<uint64_t> origFontWithSize{0};
    std::atomic<uint64_t> origPrefDescWithTraits{0};
    std::atomic<uint64_t> origPrefFontWithTraits{0};
};
static StandaloneFontGuardState gStandaloneFontGuard;
static thread_local bool tInStandaloneFontFallback = false;

static bool IsInvalidOrLastResortStandaloneFont(GuestSceneCalls &c, void *font)
{
    if (!font) return true;
    void *nameObj = c.callObject(font, "fontName");
    if (!nameObj) return false;
    const char *name = reinterpret_cast<const char *>(c.callObject(nameObj, "UTF8String"));
    if (!name || !name[0]) return false;
    return std::strstr(name, "LastResort") != nullptr;
}

static void *ResolveStandaloneFallbackFont(GuestSceneCalls &c, double size, double weight, bool useWeight)
{
    if (!(size > 0.0) || size > 512.0) size = 17.0;
    void *fontCls = c.getClass("UIFont");
    if (!fontCls) return nullptr;
    const bool prev = tInStandaloneFontFallback;
    tInStandaloneFontFallback = true;
    void *res = nullptr;
    if (useWeight) {
        if (void *imp = c.lookup(fontCls, "systemFontOfSize:weight:")) {
            SyncCurrentGuestX18();
            res = reinterpret_cast<void *(*)(void *, void *, double, double)>(imp)(
                fontCls, c.selector("systemFontOfSize:weight:"), size, weight);
        }
    }
    if (IsInvalidOrLastResortStandaloneFont(c, res)) {
        if (void *imp = c.lookup(fontCls, "systemFontOfSize:")) {
            SyncCurrentGuestX18();
            res = reinterpret_cast<void *(*)(void *, void *, double)>(imp)(
                fontCls, c.selector("systemFontOfSize:"), size);
        }
    }
    if (IsInvalidOrLastResortStandaloneFont(c, res)) {
        void *nsStrCls = c.getClass("NSString");
        void *strImp = nsStrCls ? c.lookup(nsStrCls, "stringWithUTF8String:") : nullptr;
        void *fwnImp = c.lookup(fontCls, "fontWithName:size:");
        if (nsStrCls && strImp && fwnImp) {
            static constexpr const char *kFallbackNames[] = {
                "PingFangSC-Regular",
                ".SFUI-Regular",
                "HelveticaNeue",
                "Helvetica",
            };
            for (const char *fname : kFallbackNames) {
                SyncCurrentGuestX18();
                void *nsName = reinterpret_cast<void *(*)(void *, void *, const char *)>(strImp)(
                    nsStrCls, c.selector("stringWithUTF8String:"), fname);
                if (!nsName) continue;
                SyncCurrentGuestX18();
                void *cand = reinterpret_cast<void *(*)(void *, void *, void *, double)>(fwnImp)(
                    fontCls, c.selector("fontWithName:size:"), nsName, size);
                if (cand && !IsInvalidOrLastResortStandaloneFont(c, cand)) {
                    res = cand;
                    break;
                }
            }
        }
    }
    tInStandaloneFontFallback = prev;
    return res;
}

static bool IsStandaloneTraitCollectionIncomplete(GuestSceneCalls &c, void *traits)
{
    if (!traits) return true;
    using LongGetterFn = long (*)(void *, void *);
    using DoubleGetterFn = double (*)(void *, void *);
    if (void *imp = c.lookup(traits, "userInterfaceIdiom")) {
        SyncCurrentGuestX18();
        if (reinterpret_cast<LongGetterFn>(imp)(traits, c.selector("userInterfaceIdiom")) < 0) {
            return true;
        }
    }
    if (void *imp = c.lookup(traits, "userInterfaceStyle")) {
        SyncCurrentGuestX18();
        if (reinterpret_cast<LongGetterFn>(imp)(traits, c.selector("userInterfaceStyle")) <= 0) {
            return true;
        }
    }
    if (void *imp = c.lookup(traits, "displayScale")) {
        SyncCurrentGuestX18();
        if (reinterpret_cast<DoubleGetterFn>(imp)(traits, c.selector("displayScale")) <= 0.0) {
            return true;
        }
    }
    void *cat = c.callObject(traits, "preferredContentSizeCategory");
    if (!cat) return true;
    const char *catUtf8 = reinterpret_cast<const char *>(c.callObject(cat, "UTF8String"));
    if (!catUtf8 || !catUtf8[0] || std::strstr(catUtf8, "Unspecified") != nullptr) {
        return true;
    }
    return false;
}

static void RegisterStandaloneSystemFontFiles(GuestSceneCalls &calls)
{
    using DlsymFn = void *(*)(void *, const char *);
    using CtRegFn = bool (*)(void *, uint32_t, void **);
    using GsRegFn = int (*)(void *);
    const auto dlsymFn = reinterpret_cast<DlsymFn>(GuestObjcRuntimeSymbol("_dlsym"));
    if (!dlsymFn) return;
    void *const rtldDefault = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
    auto resolveSym = [&](const char *name) -> void * {
        SyncCurrentGuestX18();
        void *p = dlsymFn(rtldDefault, name);
        return p ? reinterpret_cast<void *>(hm_pac_strip_instruction(reinterpret_cast<uint64_t>(p))) : nullptr;
    };
    const auto ctReg = reinterpret_cast<CtRegFn>(resolveSym("CTFontManagerRegisterFontsForURL"));
    const auto gsReg = reinterpret_cast<GsRegFn>(resolveSym("GSFontRegisterURL"));
    if (!ctReg && !gsReg) return;

    void *nsStrCls = calls.getClass("NSString");
    void *nsUrlCls = calls.getClass("NSURL");
    void *strImp = nsStrCls ? calls.lookup(nsStrCls, "stringWithUTF8String:") : nullptr;
    void *urlImp = nsUrlCls ? calls.lookup(nsUrlCls, "fileURLWithPath:") : nullptr;
    if (!nsStrCls || !nsUrlCls || !strImp || !urlImp) return;

    static constexpr const char *kFontPaths[] = {
        "/System/Library/Fonts/CoreUI/SFUI.ttf",
        "/System/Library/Fonts/CoreUI/SFUIRounded.ttf",
        "/System/Library/Fonts/CoreUI/SFUIMono.ttf",
        "/System/Library/Fonts/Core/SFUI.ttf",
        "/System/Library/Fonts/Core/SFUIItalic.ttf",
        "/System/Library/Fonts/Core/SFUIRounded.ttf",
        "/System/Library/Fonts/Core/SFUIMono.ttf",
        "/System/Library/Fonts/Core/SFUISoft.ttf",
        "/System/Library/Fonts/LanguageSupport/PingFang.ttc",
    };
    uint32_t registeredCount = 0;
    for (const char *path : kFontPaths) {
        SyncCurrentGuestX18();
        void *nsPath = reinterpret_cast<void *(*)(void *, void *, const char *)>(strImp)(
            nsStrCls, calls.selector("stringWithUTF8String:"), path);
        if (!nsPath) continue;
        SyncCurrentGuestX18();
        void *url = reinterpret_cast<void *(*)(void *, void *, void *)>(urlImp)(
            nsUrlCls, calls.selector("fileURLWithPath:"), nsPath);
        if (!url) continue;
        bool ok = false;
        if (ctReg) {
            SyncCurrentGuestX18();
            ok = ctReg(url, 1u /* kCTFontManagerScopeProcess */, nullptr);
        }
        if (!ok && gsReg) {
            SyncCurrentGuestX18();
            ok = (gsReg(url) == 0);
        }
        if (ok) ++registeredCount;
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosFontGuard",
        "[TUNE] standalone_font_register_extra count=%{public}u", registeredCount);
}

static void InstallStandaloneFontAndDynamicTypeGuards(GuestSceneCalls &calls)
{
    if (CurrentSession().fullSimulatorProcess.load(std::memory_order_acquire) || hm_vpm_simulator_active()) {
        return;
    }
    using GetMethodFn = void *(*)(void *, void *);
    using GetClassMethodFn = void *(*)(void *, void *);
    using SetImpFn = void *(*)(void *, void *);
    const auto getMethod = reinterpret_cast<GetMethodFn>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto getClassMethod = reinterpret_cast<GetClassMethodFn>(GuestObjcRuntimeSymbol("_class_getClassMethod"));
    const auto setImp = reinterpret_cast<SetImpFn>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!getMethod || !getClassMethod || !setImp) return;

    const uint64_t sessKey = CurrentSession().g_guestBegin ? CurrentSession().g_guestBegin : CurrentSession().logicalPid;
    if (sessKey != 0 && gStandaloneFontGuard.sessionKey.exchange(sessKey, std::memory_order_acq_rel) != sessKey) {
        gStandaloneFontGuard.origBoldSystemFont.store(0, std::memory_order_release);
        gStandaloneFontGuard.origItalicSystemFont.store(0, std::memory_order_release);
        gStandaloneFontGuard.origMonoDigitSystemFont.store(0, std::memory_order_release);
        gStandaloneFontGuard.origSystemFontWeightWidth.store(0, std::memory_order_release);
        gStandaloneFontGuard.origOpticalSystemFont.store(0, std::memory_order_release);
        gStandaloneFontGuard.origLabelDefaultFont.store(0, std::memory_order_release);
        gStandaloneFontGuard.origFontWithSize.store(0, std::memory_order_release);
        gStandaloneFontGuard.origPrefDescWithTraits.store(0, std::memory_order_release);
        gStandaloneFontGuard.origPrefFontWithTraits.store(0, std::memory_order_release);
        RegisterStandaloneSystemFontFiles(calls);
    }

    auto installIfUnset = [&](std::atomic<uint64_t> &slot, void *m, void *hookPtr) {
        if (!m || !hookPtr || slot.load(std::memory_order_acquire)) return;
        SyncCurrentGuestX18();
        void *prev = setImp(m, hookPtr);
        if (prev && prev != hookPtr) {
            slot.store(reinterpret_cast<uint64_t>(prev), std::memory_order_release);
        }
    };

    if (void *fontCls = calls.getClass("UIFont")) {
        auto boldHook = +[](void *selfObj, void *selObj, double size) -> void * {
            using OrigFn = void *(*)(void *, void *, double);
            auto orig = reinterpret_cast<OrigFn>(gStandaloneFontGuard.origBoldSystemFont.load(std::memory_order_acquire));
            if (!orig) return nullptr;
            GuestX18Guard x18Guard;
            SyncCurrentGuestX18();
            void *res = orig(selfObj, selObj, size);
            if (!tInStandaloneFontFallback) {
                GuestSceneCalls c;
                if (IsInvalidOrLastResortStandaloneFont(c, res)) {
                    void *fb = ResolveStandaloneFallbackFont(c, size, 0.4, true);
                    if (fb) res = fb;
                }
            }
            return res;
        };
        installIfUnset(gStandaloneFontGuard.origBoldSystemFont,
            getClassMethod(fontCls, calls.selector("boldSystemFontOfSize:")),
            reinterpret_cast<void *>(+boldHook));

        auto italicHook = +[](void *selfObj, void *selObj, double size) -> void * {
            using OrigFn = void *(*)(void *, void *, double);
            auto orig = reinterpret_cast<OrigFn>(gStandaloneFontGuard.origItalicSystemFont.load(std::memory_order_acquire));
            if (!orig) return nullptr;
            GuestX18Guard x18Guard;
            SyncCurrentGuestX18();
            void *res = orig(selfObj, selObj, size);
            if (!tInStandaloneFontFallback) {
                GuestSceneCalls c;
                if (IsInvalidOrLastResortStandaloneFont(c, res)) {
                    void *fb = ResolveStandaloneFallbackFont(c, size, 0.0, false);
                    if (fb) res = fb;
                }
            }
            return res;
        };
        installIfUnset(gStandaloneFontGuard.origItalicSystemFont,
            getClassMethod(fontCls, calls.selector("italicSystemFontOfSize:")),
            reinterpret_cast<void *>(+italicHook));

        auto monoDigitHook = +[](void *selfObj, void *selObj, double size, double weight) -> void * {
            using OrigFn = void *(*)(void *, void *, double, double);
            auto orig = reinterpret_cast<OrigFn>(gStandaloneFontGuard.origMonoDigitSystemFont.load(std::memory_order_acquire));
            if (!orig) return nullptr;
            GuestX18Guard x18Guard;
            SyncCurrentGuestX18();
            void *res = orig(selfObj, selObj, size, weight);
            if (!tInStandaloneFontFallback) {
                GuestSceneCalls c;
                if (IsInvalidOrLastResortStandaloneFont(c, res)) {
                    void *fb = ResolveStandaloneFallbackFont(c, size, weight, true);
                    if (fb) res = fb;
                }
            }
            return res;
        };
        installIfUnset(gStandaloneFontGuard.origMonoDigitSystemFont,
            getClassMethod(fontCls, calls.selector("monospacedDigitSystemFontOfSize:weight:")),
            reinterpret_cast<void *>(+monoDigitHook));

        auto weightWidthHook = +[](void *selfObj, void *selObj, double size, double weight, double width) -> void * {
            using OrigFn = void *(*)(void *, void *, double, double, double);
            auto orig = reinterpret_cast<OrigFn>(gStandaloneFontGuard.origSystemFontWeightWidth.load(std::memory_order_acquire));
            if (!orig) return nullptr;
            GuestX18Guard x18Guard;
            SyncCurrentGuestX18();
            void *res = orig(selfObj, selObj, size, weight, width);
            if (!tInStandaloneFontFallback) {
                GuestSceneCalls c;
                if (IsInvalidOrLastResortStandaloneFont(c, res)) {
                    void *fb = ResolveStandaloneFallbackFont(c, size, weight, true);
                    if (fb) res = fb;
                }
            }
            return res;
        };
        installIfUnset(gStandaloneFontGuard.origSystemFontWeightWidth,
            getClassMethod(fontCls, calls.selector("systemFontOfSize:weight:width:")),
            reinterpret_cast<void *>(+weightWidthHook));

        auto opticalHook = +[](void *selfObj, void *selObj, double size) -> void * {
            using OrigFn = void *(*)(void *, void *, double);
            auto orig = reinterpret_cast<OrigFn>(gStandaloneFontGuard.origOpticalSystemFont.load(std::memory_order_acquire));
            if (!orig) return nullptr;
            GuestX18Guard x18Guard;
            SyncCurrentGuestX18();
            void *res = orig(selfObj, selObj, size);
            if (!tInStandaloneFontFallback) {
                GuestSceneCalls c;
                if (IsInvalidOrLastResortStandaloneFont(c, res)) {
                    void *fb = ResolveStandaloneFallbackFont(c, size, 0.0, false);
                    if (fb) res = fb;
                }
            }
            return res;
        };
        installIfUnset(gStandaloneFontGuard.origOpticalSystemFont,
            getClassMethod(fontCls, calls.selector("_opticalSystemFontOfSize:")),
            reinterpret_cast<void *>(+opticalHook));

        auto fontWithSizeHook = +[](void *selfObj, void *selObj, double size) -> void * {
            using OrigFn = void *(*)(void *, void *, double);
            auto orig = reinterpret_cast<OrigFn>(gStandaloneFontGuard.origFontWithSize.load(std::memory_order_acquire));
            if (!orig) return nullptr;
            GuestX18Guard x18Guard;
            SyncCurrentGuestX18();
            void *res = orig(selfObj, selObj, size);
            if (!tInStandaloneFontFallback) {
                GuestSceneCalls c;
                if (IsInvalidOrLastResortStandaloneFont(c, res)) {
                    void *fb = ResolveStandaloneFallbackFont(c, size > 0.0 ? size : 17.0, 0.0, false);
                    if (fb) res = fb;
                }
            }
            return res;
        };
        installIfUnset(gStandaloneFontGuard.origFontWithSize,
            getMethod(fontCls, calls.selector("fontWithSize:")),
            reinterpret_cast<void *>(+fontWithSizeHook));

        auto prefFontHook = +[](void *selfObj, void *selObj, void *textStyle, void *traits) -> void * {
            using OrigFn = void *(*)(void *, void *, void *, void *);
            auto orig = reinterpret_cast<OrigFn>(gStandaloneFontGuard.origPrefFontWithTraits.load(std::memory_order_acquire));
            if (!orig) return nullptr;
            GuestX18Guard x18Guard;
            void *safeTraits = traits;
            if (!tInStandaloneFontFallback) {
                GuestSceneCalls c;
                if (IsStandaloneTraitCollectionIncomplete(c, traits)) {
                    if (void *complete = BuildCompleteStandaloneTraitCollection(c, traits)) {
                        safeTraits = complete;
                    }
                }
            }
            SyncCurrentGuestX18();
            void *res = orig(selfObj, selObj, textStyle, safeTraits);
            if (!tInStandaloneFontFallback) {
                GuestSceneCalls c;
                if (IsInvalidOrLastResortStandaloneFont(c, res)) {
                    void *fb = ResolveStandaloneFallbackFont(c, 17.0, 0.0, false);
                    if (fb) res = fb;
                }
            }
            return res;
        };
        installIfUnset(gStandaloneFontGuard.origPrefFontWithTraits,
            getClassMethod(fontCls, calls.selector("preferredFontForTextStyle:compatibleWithTraitCollection:")),
            reinterpret_cast<void *>(+prefFontHook));
    }

    if (void *labelCls = calls.getClass("UILabel")) {
        auto labelDefHook = +[](void *selfObj, void *selObj) -> void * {
            using OrigFn = void *(*)(void *, void *);
            auto orig = reinterpret_cast<OrigFn>(gStandaloneFontGuard.origLabelDefaultFont.load(std::memory_order_acquire));
            if (!orig) return nullptr;
            GuestX18Guard x18Guard;
            SyncCurrentGuestX18();
            void *res = orig(selfObj, selObj);
            if (!tInStandaloneFontFallback) {
                GuestSceneCalls c;
                if (IsInvalidOrLastResortStandaloneFont(c, res)) {
                    void *fb = ResolveStandaloneFallbackFont(c, 17.0, 0.0, false);
                    if (fb) res = fb;
                }
            }
            return res;
        };
        installIfUnset(gStandaloneFontGuard.origLabelDefaultFont,
            getClassMethod(labelCls, calls.selector("defaultFont")),
            reinterpret_cast<void *>(+labelDefHook));
    }

    if (void *descCls = calls.getClass("UIFontDescriptor")) {
        auto prefDescHook = +[](void *selfObj, void *selObj, void *textStyle, void *traits) -> void * {
            using OrigFn = void *(*)(void *, void *, void *, void *);
            auto orig = reinterpret_cast<OrigFn>(gStandaloneFontGuard.origPrefDescWithTraits.load(std::memory_order_acquire));
            if (!orig) return nullptr;
            GuestX18Guard x18Guard;
            void *safeTraits = traits;
            if (!tInStandaloneFontFallback) {
                GuestSceneCalls c;
                if (IsStandaloneTraitCollectionIncomplete(c, traits)) {
                    if (void *complete = BuildCompleteStandaloneTraitCollection(c, traits)) {
                        safeTraits = complete;
                    }
                }
            }
            SyncCurrentGuestX18();
            void *res = orig(selfObj, selObj, textStyle, safeTraits);
            if (!res && !tInStandaloneFontFallback) {
                GuestSceneCalls c;
                if (void *fbFont = ResolveStandaloneFallbackFont(c, 17.0, 0.0, false)) {
                    res = c.callObject(fbFont, "fontDescriptor");
                }
            }
            return res;
        };
        installIfUnset(gStandaloneFontGuard.origPrefDescWithTraits,
            getClassMethod(descCls, calls.selector("preferredFontDescriptorWithTextStyle:compatibleWithTraitCollection:")),
            reinterpret_cast<void *>(+prefDescHook));
    }
}

void InstallKeyboardNotifDiag(GuestSceneCalls &calls)
{
    using GetMethodFn = void *(*)(void *, void *);
    using SetImpFn = void *(*)(void *, void *);
    using DlsymFn = void *(*)(void *, const char *);
    const auto getMethod = reinterpret_cast<GetMethodFn>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto setImp = reinterpret_cast<SetImpFn>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!getMethod || !setImp) return;
    if (void *afCls = calls.getClass("AFPreferences")) {
        if (void *m = getMethod(afCls, calls.selector("dictationIsEnabled"))) {
            SyncCurrentGuestX18();
            setImp(m, reinterpret_cast<void *>(SimIconServicesReturnFalse));
        }
    }
    uintptr_t dictNotifPtr = 0;
    if (const auto dlsymFn = reinterpret_cast<DlsymFn>(HmGuestObjcRuntimeSymbol("_dlsym"))) {
        SyncCurrentGuestX18();
        void *sym = dlsymFn(reinterpret_cast<void *>(static_cast<intptr_t>(-2)),
            "UIKeyboardDictationAvailabilityDidChangeNotification");
        if (sym) {
            dictNotifPtr = *reinterpret_cast<uintptr_t *>(sym);
        }
    }
    if (!dictNotifPtr) return;
    void *cls = calls.getClass("NSNotificationCenter");
    void *sel = calls.selector("postNotificationName:object:userInfo:");
    if (!cls || !sel) return;
    SyncCurrentGuestX18();
    void *m = getMethod(cls, sel);
    if (!m) return;
    SyncCurrentGuestX18();
    void *prev = setImp(m, reinterpret_cast<void *>(HookPostNotificationName));
    if (prev && prev != reinterpret_cast<void *>(HookPostNotificationName)) {
        StorePostNotifOrig(CurrentSession().logicalPid,
            reinterpret_cast<PostNotifImp>(hm_pac_strip_instruction(reinterpret_cast<uintptr_t>(prev))),
            dictNotifPtr);
    }
}

struct DiRect { double x, y, w, h; };
struct DiPoint { double x, y; };
using SetRectImp = void (*)(void *, void *, DiRect);
using SetPointImp = void (*)(void *, void *, DiPoint);
SetRectImp gOrigApertureSetFrame = nullptr;
SetRectImp gOrigApertureSetBounds = nullptr;
SetPointImp gOrigApertureSetCenter = nullptr;
// Track last requested bounds height so SetCenter can keep top >= 11.55 pt.
std::atomic<double> gLastApertureHeight {36.5};
std::atomic<bool> gLastApertureClamped {false};

void HookApertureSetFrame(void *self, void *cmd, DiRect r)
{
    GuestX18Guard x18Guard;
    // Never let a non-empty Dynamic Island capsule touch or cross y = 0.
    if (r.w > 1.0 && r.h > 1.0) {
        if (r.h > 42.0 && r.h < 120.0 && r.w < 280.0 && r.y < 8.0) {
            r.h = 36.5;
            if (r.w < 175.0) r.w = 125.5;
            r.y = 11.55;
        } else if (r.y < 11.0) {
            r.y = 11.55;
        }
        gLastApertureHeight.store(r.h, std::memory_order_relaxed);
    }
    if (gOrigApertureSetFrame) {
        SyncCurrentGuestX18();
        gOrigApertureSetFrame(self, cmd, r);
    }
}

void HookApertureSetBounds(void *self, void *cmd, DiRect r)
{
    GuestX18Guard x18Guard;
    bool clamped = false;
    // Guard against the SpringBoard App-to-Island transition getting stuck in an
    // inflated/negative-top capsule (e.g. 141.5x62.5 at center.y=25.8 or 256x101)
    // while preserving genuine expanded Live Activities (w >= 280 or h >= 120).
    if (r.w > 1.0 && r.h > 42.0 && r.h < 120.0 && r.w < 280.0) {
        r.h = 36.5;
        if (r.w < 175.0) r.w = 125.5;
        clamped = true;
    }
    gLastApertureHeight.store(r.h > 1.0 ? r.h : 36.5, std::memory_order_relaxed);
    gLastApertureClamped.store(clamped, std::memory_order_relaxed);
    if (gOrigApertureSetBounds) {
        SyncCurrentGuestX18();
        gOrigApertureSetBounds(self, cmd, r);
    }
}

void HookApertureSetCenter(void *self, void *cmd, DiPoint p)
{
    GuestX18Guard x18Guard;
    const double h = gLastApertureHeight.load(std::memory_order_relaxed);
    const double minCenterY = 11.55 + h * 0.5;
    if (p.y < minCenterY || gLastApertureClamped.load(std::memory_order_relaxed)) {
        p.y = minCenterY;
    }
    if (gOrigApertureSetCenter) {
        SyncCurrentGuestX18();
        gOrigApertureSetCenter(self, cmd, p);
    }
}

void InstallSystemApertureDiag(GuestSceneCalls &calls)
{
    using GetMethodFn = void *(*)(void *, void *);
    using SetImpFn = void *(*)(void *, void *);
    const auto getMethod = reinterpret_cast<GetMethodFn>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto setImp = reinterpret_cast<SetImpFn>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!getMethod || !setImp) return;
    void *cls = calls.getClass("SBSystemApertureContainerView");
    if (!cls) return;
    if (void *m = getMethod(cls, calls.selector("setFrame:"))) {
        SyncCurrentGuestX18();
        void *prev = setImp(m, reinterpret_cast<void *>(HookApertureSetFrame));
        if (prev && prev != reinterpret_cast<void *>(HookApertureSetFrame)) {
            gOrigApertureSetFrame = reinterpret_cast<SetRectImp>(hm_pac_strip_instruction(reinterpret_cast<uintptr_t>(prev)));
        }
    }
    if (void *m = getMethod(cls, calls.selector("setBounds:"))) {
        SyncCurrentGuestX18();
        void *prev = setImp(m, reinterpret_cast<void *>(HookApertureSetBounds));
        if (prev && prev != reinterpret_cast<void *>(HookApertureSetBounds)) {
            gOrigApertureSetBounds = reinterpret_cast<SetRectImp>(hm_pac_strip_instruction(reinterpret_cast<uintptr_t>(prev)));
        }
    }
    if (void *m = getMethod(cls, calls.selector("setCenter:"))) {
        SyncCurrentGuestX18();
        void *prev = setImp(m, reinterpret_cast<void *>(HookApertureSetCenter));
        if (prev && prev != reinterpret_cast<void *>(HookApertureSetCenter)) {
            gOrigApertureSetCenter = reinterpret_cast<SetPointImp>(hm_pac_strip_instruction(reinterpret_cast<uintptr_t>(prev)));
        }
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDI",
        "Installed SBSystemApertureContainerView diag cls=%{public}p", cls);
}

int DisableIconServicesGlassInGuest()
{
    using GetClassFn = void *(*)(const char *);
    using RegisterSelFn = void *(*)(const char *);
    using GetMethodFn = void *(*)(void *, void *);
    using SetImpFn = void *(*)(void *, void *);
    const auto getClass = reinterpret_cast<GetClassFn>(GuestObjcRuntimeSymbol("_objc_getClass"));
    const auto regSel = reinterpret_cast<RegisterSelFn>(GuestObjcRuntimeSymbol("_sel_registerName"));
    const auto getMethod = reinterpret_cast<GetMethodFn>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto setImp = reinterpret_cast<SetImpFn>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!getClass || !regSel || !getMethod || !setImp) return 0;

    int swizzled = 0;
    auto swizzleFalse = [&](const char *clsName, const char *selName) {
        SyncCurrentGuestX18();
        void *cls = getClass(clsName);
        if (!cls) return;
        SyncCurrentGuestX18();
        void *sel = regSel(selName);
        if (!sel) return;
        SyncCurrentGuestX18();
        void *method = getMethod(cls, sel);
        if (!method) return;
        SyncCurrentGuestX18();
        (void)setImp(method, reinterpret_cast<void *>(&SimIconServicesReturnFalse));
        ++swizzled;
    };

    // iOS 27 IconServices compiles isEnhancedGlassEnabled / isSolariumEnabled /
    // isSolariumCornerRadiusEnabled to hardcoded `mov w0, #1; ret`, ignoring
    // FeatureFlags plists and FEATUREFLAGS_DISABLED. Swizzle them to NO so
    // iconservicesagent renders standard fast icons instead of stalling in
    // multi-second CPU CoreImage/RenderBox Liquid Glass shaders.
    swizzleFalse("ISDefaults", "isEnhancedGlassEnabled");
    swizzleFalse("ISDefaults", "isSolariumEnabled");
    swizzleFalse("ISDefaults", "isSolariumCornerRadiusEnabled");
    swizzleFalse("ISDefaults", "iconStackAppIconsAllowed");
    swizzleFalse("ISDefaults", "isDarkIconSegmentationEnabled");
    swizzleFalse("ISDefaults", "isIconSegmentationAnalyticsForAllIconsEnabled");
    swizzleFalse("ISCompositor", "canUseCoreImage");
    swizzleFalse("ISCompositor", "canUseCoreImageForEffects");
    return swizzled;
}

// SpringBoard clears the pending mask before applying preferences. Applying
// a backlight-only pair can acquire a fresh assertion, whose release before
// the next validation recreates exactly the same pair on an idle desktop.
constexpr uint32_t kBacklightBegin = 0x800;
constexpr uint32_t kBacklightEnd = 0x1000;
constexpr uint32_t kBacklightPair = kBacklightBegin | kBacklightEnd;
using PrefsImp = void (*)(void *, void *, uint32_t);
PrefsImp gApplyPreferences = nullptr;
PrefsImp gInvalidatePreferences = nullptr;

struct BacklightValidation {
    void *controller = nullptr;
    bool applying = false;
    uint32_t invalidations = 0;
    std::chrono::steady_clock::time_point started {};
};
thread_local BacklightValidation backlightValidation;

void HookInvalidatePreferences(void *self, void *cmd, uint32_t reason)
{
    GuestX18Guard x18Guard;
    auto &cycle = backlightValidation;
    if (cycle.controller == self) {
        // Only a begin from inside validation followed by an external end
        // qualifies. Unrelated invalidations always reach the next update.
        if ((cycle.applying && cycle.invalidations == 0 && reason == kBacklightBegin) ||
            (!cycle.applying && cycle.invalidations == kBacklightBegin && reason == kBacklightEnd)) {
            cycle.invalidations |= reason;
        } else {
            cycle = {};
        }
    }
    SyncCurrentGuestX18();
    gInvalidatePreferences(self, cmd, reason);
}

void HookApplyPreferences(void *self, void *cmd, uint32_t reason)
{
    GuestX18Guard x18Guard;
    auto &cycle = backlightValidation;
    const auto now = std::chrono::steady_clock::now();
    const bool echo = reason == kBacklightPair && cycle.controller == self &&
        cycle.invalidations == kBacklightPair && now - cycle.started < std::chrono::milliseconds(50);
    cycle = {};
    if (echo) return;
    if (reason == kBacklightPair) {
        cycle = {self, true, 0, now};
    }
    SyncCurrentGuestX18();
    gApplyPreferences(self, cmd, reason);
    cycle.applying = false;
}

using CIInitOptsImp = void *(*)(void *, void *, void *);

void *HookCIInternalContextWithMTL(void *self, void *, void *, void *options)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    return calls.callObjects(self, "internalSWContextWithOptions:", options);
}

void *HookCIContextInitWithOptions(void *self, void *cmd, void *options)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    void *cls = calls.getClass("CIContext");
    if (cls) {
        void *sw = calls.callObjects(cls, "internalSWContextWithOptions:", options);
        if (sw) {
            return calls.callObjects(self, "_initWithInternalRepresentation:", sw);
        }
    }
    const uint64_t origPtr = CurrentSession().origCIInitWithOptions.load(std::memory_order_acquire);
    if (!origPtr) return self;
    SyncCurrentGuestX18();
    return reinterpret_cast<CIInitOptsImp>(static_cast<uintptr_t>(origPtr))(self, cmd, options);
}

void *HookCIContextInitWithMTLOptions(void *self, void *, void *, void *options)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    return calls.callObjects(self, "initWithOptions:", options);
}

void *HookCIContextWithMTLDevice(void *self, void *, void *)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    void *ctx = calls.callObjects(self, "softwareContextWithOptions:", nullptr);
    return ctx ? ctx : calls.callObjects(self, "contextWithOptions:", nullptr);
}

void *HookCIContextWithMTLDeviceOptions(void *self, void *, void *, void *options)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    void *ctx = calls.callObjects(self, "softwareContextWithOptions:", options);
    return ctx ? ctx : calls.callObjects(self, "contextWithOptions:", options);
}

int InstallCoreImageSoftwareGuard(GuestSceneCalls &calls)
{
    void *cls = calls.getClass("CIContext");
    if (!cls) return 0;
    int count = 0;
    if (!CurrentSession().origCIInitWithOptions.load(std::memory_order_acquire)) {
        void *orig = hm::probe::kits::SwizzleInstanceMethod(
            calls, cls, "initWithOptions:", reinterpret_cast<void *>(&HookCIContextInitWithOptions));
        if (orig) {
            CurrentSession().origCIInitWithOptions.store(
                static_cast<uint64_t>(reinterpret_cast<uintptr_t>(orig)),
                std::memory_order_release);
            ++count;
        }
    }
    if (hm::probe::kits::SwizzleInstanceMethod(
            calls, cls, "initWithMTLDevice:options:", reinterpret_cast<void *>(&HookCIContextInitWithMTLOptions))) {
        ++count;
    }
    if (hm::probe::kits::SwizzleInstanceMethod(
            calls, cls, "initWithMTLCommandQueue:options:", reinterpret_cast<void *>(&HookCIContextInitWithMTLOptions))) {
        ++count;
    }
    if (hm::probe::kits::SwizzleClassMethod(
            calls, cls, "internalContextWithMTLDevice:options:", reinterpret_cast<void *>(&HookCIInternalContextWithMTL))) {
        ++count;
    }
    if (hm::probe::kits::SwizzleClassMethod(
            calls, cls, "internalContextWithMTLCommandQueue:options:", reinterpret_cast<void *>(&HookCIInternalContextWithMTL))) {
        ++count;
    }
    if (hm::probe::kits::SwizzleClassMethod(
            calls, cls, "contextWithMTLDevice:", reinterpret_cast<void *>(&HookCIContextWithMTLDevice))) {
        ++count;
    }
    if (hm::probe::kits::SwizzleClassMethod(
            calls, cls, "contextWithMTLDevice:options:", reinterpret_cast<void *>(&HookCIContextWithMTLDeviceOptions))) {
        ++count;
    }
    if (hm::probe::kits::SwizzleClassMethod(
            calls, cls, "contextWithMTLCommandQueue:", reinterpret_cast<void *>(&HookCIContextWithMTLDevice))) {
        ++count;
    }
    if (hm::probe::kits::SwizzleClassMethod(
            calls, cls, "contextWithMTLCommandQueue:options:", reinterpret_cast<void *>(&HookCIContextWithMTLDeviceOptions))) {
        ++count;
    }
    return count;
}

void InstallAperturePreferenceGuard(GuestSceneCalls &calls)
{
    void *cls = calls.getClass("SBSystemApertureViewController");
    if (!cls || gApplyPreferences) return;
    if (!gInvalidatePreferences) {
        gInvalidatePreferences = reinterpret_cast<PrefsImp>(hm::probe::kits::SwizzleInstanceMethod(
            calls, cls, "_invalidatePreferencesForReason:", reinterpret_cast<void *>(&HookInvalidatePreferences)));
    }
    if (gInvalidatePreferences) {
        gApplyPreferences = reinterpret_cast<PrefsImp>(hm::probe::kits::SwizzleInstanceMethod(
            calls, cls, "_updateWithPreferencesFromStackForValidationReason:",
            reinterpret_cast<void *>(&HookApplyPreferences)));
    }
}
} // namespace
#endif

extern "C" uint64_t hm_scene_probe_from_guest()
{
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
    GuestX18Guard x18Guard;
    if (simMetalRegisterPending) {
        simMetalRegisterPending = false;
        const uint64_t savedResumePc = sceneResumePc;
        auto *previousProbe = activeProbe;
        const bool previousInspecting = inspectingUiSnapshot;
        sigjmp_buf mtlJump;
        if (sigsetjmp(mtlJump, 1) == 0) {
            activeProbe = &mtlJump;
            inspectingUiSnapshot = true;
            const bool disableIconGlass =
                CurrentSession().simDisableIconGlass.exchange(false, std::memory_order_acq_rel);
            if (disableIconGlass) {
                // Keep iconservicesagent on pure CoreGraphics/CPU CoreImage: handing it
                // our Metal facade triggers a CoreImage internal SIGSEGV at +0x28 across
                // all workqueue workers, stalling SpringBoard & Settings icon queries.
                const int swizzled = DisableIconServicesGlassInGuest();
                GuestSceneCalls iconCalls;
                const bool staticIcons = kits::InstallStaticIconCompositor(iconCalls);
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSim",
                    "Disabled IconServices EnhancedGlass/Solarium/CoreImage for pid=%{public}llu swizzled=%{public}d staticIcons=%{public}d (CPU icon path)",
                    static_cast<unsigned long long>(CurrentSession().logicalPid), swizzled, staticIcons ? 1 : 0);
            } else {
                const std::string &guestExe = CurrentSession().customArgv.empty()
                    ? std::string()
                    : CurrentSession().customArgv[0];
                const auto profile = hm::probe::ResolveProcessProfile(
                    CurrentSession().profileFlags.load(std::memory_order_relaxed), guestExe);
                const bool isWebKitNetworking = profile.has(hm::probe::kProfWebKitNetworking);
                if (isWebKitNetworking) {
                    GuestSceneCalls netCalls;
                    CacheGuestStubSelectors(netCalls);
                    const bool dnsOk = hm::probe::kits::InstallDnsKit(netCalls);
                    const bool urlOk = hm::probe::kits::InstallUrlSessionKit(netCalls);
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosNet",
                        "Installed Network kits (dns=%{public}d url=%{public}d) for simulator pid=%{public}llu exe=%{public}s",
                        dnsOk ? 1 : 0, urlOk ? 1 : 0,
                        static_cast<unsigned long long>(CurrentSession().logicalPid),
                        guestExe.c_str());
                } else {
                bool ok = false;
                const char *err = "";
                {
                    auto *outerProbe = activeProbe;
                    sigjmp_buf innerMtlJump;
                    if (sigsetjmp(innerMtlJump, 1) == 0) {
                        activeProbe = &innerMtlJump;
                        ok = hm_ca_renderer_register_default_metal_device();
                        err = ok ? "" : hm_metal_objc_last_error();
                    } else {
                        err = "sigjmp during metal register";
                    }
                    activeProbe = outerProbe;
                }
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSim",
                    "Registered shared Vulkan MTLDevice for pid=%{public}llu ok=%{public}d err=%{public}s",
                    static_cast<unsigned long long>(CurrentSession().logicalPid), ok ? 1 : 0,
                    err ? err : "");
                if (profile.has(hm::probe::kProfBackboard)) {
                    CurrentSession().exceptionObserverInstalled = false;
                    InstallExceptionObserver();
                }
                // Align SpringBoard/app ISDefaults with iconservicesagent so Home Screen
                // icons don't get a mismatched Solarium corner-radius white rim.
                const int iconSwizzled = DisableIconServicesGlassInGuest();
                if (iconSwizzled > 0) {
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSim",
                        "Aligned ISDefaults icon glass for pid=%{public}llu swizzled=%{public}d",
                        static_cast<unsigned long long>(CurrentSession().logicalPid), iconSwizzled);
                }
                GuestSceneCalls ccCalls;
                CacheGuestStubSelectors(ccCalls);
                if (!profile.has(hm::probe::kProfBackboard)) {
                    const int ciSwizzled = InstallCoreImageSoftwareGuard(ccCalls);
                    if (ciSwizzled > 0) {
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSim",
                            "Installed CoreImage software renderer guard for pid=%{public}llu swizzled=%{public}d",
                            static_cast<unsigned long long>(CurrentSession().logicalPid), ciSwizzled);
                    }
                }
                const bool isSpringBoard = profile.has(hm::probe::kProfSpringBoard);
                const bool isUserApp = profile.has(hm::probe::kProfUserApp);
                const bool isStandalone =
                    !CurrentSession().fullSimulatorProcess.load(std::memory_order_acquire) &&
                    !hm_vpm_simulator_active();
                const bool scanKitsForApp = isUserApp || isStandalone;
                const bool isThirdPartyApp =
                    isStandalone || guestExe.find("/Bundle/Application/") != std::string::npos;
                const bool isWeatherWidgetOrDaemon = profile.has(hm::probe::kProfWeatherWidgetOrDaemon);
                const uint32_t linkedKits = scanKitsForApp ? ScanLinkedKits() : kLinkedNone;
                if (scanKitsForApp) {
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosKits",
                        "Scanned linked kits=0x%{public}x for pid=%{public}llu thirdParty=%{public}d standalone=%{public}d exe=%{public}s",
                        linkedKits,
                        static_cast<unsigned long long>(CurrentSession().logicalPid),
                        isThirdPartyApp ? 1 : 0,
                        isStandalone ? 1 : 0,
                        guestExe.c_str());
                }
                const bool btOk = (!scanKitsForApp || (linkedKits & kLinkedBluetooth)) &&
                    hm::probe::kits::InstallBluetoothKit(ccCalls);
                const bool ccOk = !isThirdPartyApp && hm::probe::kits::InstallControlCenterKit(ccCalls);
                if (btOk || ccOk) {
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCC",
                        "Installed ControlCenter/Bluetooth IOKit bridge hooks for pid=%{public}llu",
                        static_cast<unsigned long long>(CurrentSession().logicalPid));
                }
                if (isSpringBoard || profile.has(hm::probe::kProfAssistiveTouch) ||
                    (scanKitsForApp && (linkedKits & kLinkedHaptics))) {
                    (void)hm::probe::kits::InstallHapticsKit(ccCalls);
                }
                if (scanKitsForApp) {
                    (void)hm::probe::kits::InstallIconServicesKit(ccCalls);
                    if ((linkedKits & kLinkedOpenGLES) && hm::probe::kits::InstallOpenGLESKit(ccCalls)) {
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosGLES",
                            "Installed OpenGL ES kit bridge for simulator pid=%{public}llu exe=%{public}s",
                            static_cast<unsigned long long>(CurrentSession().logicalPid),
                            guestExe.c_str());
                    }
                    if (linkedKits & kLinkedAudio) {
                        const int audioInstalled = hm::probe::kits::InstallAudioKit(ccCalls);
                        if (audioInstalled > 0) {
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosAudio",
                                "Installed Audio kit bridge count=%{public}d for simulator pid=%{public}llu exe=%{public}s",
                                audioInstalled,
                                static_cast<unsigned long long>(CurrentSession().logicalPid),
                                guestExe.c_str());
                        }
                    }
                }
                if (isWeatherWidgetOrDaemon || (scanKitsForApp && (linkedKits & kLinkedNetwork))) {
                    const bool dnsOk = hm::probe::kits::InstallDnsKit(ccCalls);
                    const bool urlOk = hm::probe::kits::InstallUrlSessionKit(ccCalls);
                    if (dnsOk || urlOk) {
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosNet",
                            "Installed Network kits (dns=%{public}d url=%{public}d) for simulator pid=%{public}llu exe=%{public}s",
                            dnsOk ? 1 : 0, urlOk ? 1 : 0,
                            static_cast<unsigned long long>(CurrentSession().logicalPid),
                            guestExe.c_str());
                    }
                }
                if (isWeatherWidgetOrDaemon || (scanKitsForApp && (linkedKits & kLinkedLocation))) {
                    const bool locOk = hm::probe::kits::InstallLocationKit(ccCalls);
                    if (locOk) {
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosKits",
                            "Installed LocationKit bridge for simulator pid=%{public}llu exe=%{public}s",
                            static_cast<unsigned long long>(CurrentSession().logicalPid),
                            guestExe.c_str());
                    }
                }
                if (scanKitsForApp) {
                    if (isThirdPartyApp) {
                        ccCalls.EnsureFontsInitialized(CurrentSession().g_guestBegin);
                        InstallButtonFontGuard(ccCalls);
                        InstallLayoutConstraintDiag(ccCalls);
                        InstallWKWebViewNullPageGuard(ccCalls);
                        InstallAlertActionViewsGuard(ccCalls);
                    }
                    InstallExceptionObserver();
                    InstallKeyboardNotifDiag(ccCalls);
                    if (linkedKits & kLinkedATT) {
                        (void)hm::probe::kits::InstallAppTrackingKit(ccCalls);
                    }
                    if (isThirdPartyApp && (linkedKits & kLinkedTelephony)) {
                        (void)hm::probe::kits::InstallTelephonyKit(ccCalls);
                    }
                    if (linkedKits & kLinkedStore) {
                        (void)hm::probe::kits::InstallStoreKit(ccCalls);
                    }
                    if ((linkedKits & kLinkedSecurity) && hm::probe::kits::InstallSecurityKit(ccCalls)) {
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSecurity",
                            "Installed SecurityKit bridge for simulator pid=%{public}llu exe=%{public}s",
                            static_cast<unsigned long long>(CurrentSession().logicalPid),
                            guestExe.c_str());
                    }
                    if (isStandalone) {
                        InstallStandaloneFontAndDynamicTypeGuards(ccCalls);
                        InstallStandaloneNavAndKeyboardGuards(ccCalls);
                        InstallGuestEarlyRuntimeHooks();
                        if (!CurrentSession().standaloneSceneKitsLogged.exchange(true, std::memory_order_acq_rel)) {
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "Harmonios",
                                "[TUNE] standalone_scene_kits_active=1 pid=%{public}llu exe=%{public}s",
                                static_cast<unsigned long long>(CurrentSession().logicalPid),
                                guestExe.c_str());
                        }
                    }
                    // WKWebView -> ArkWeb override is disabled in simulator mode:
                    // NWebDelegate::InitializeCef crashes the host main thread and
                    // Safari/WebKit internals rely on native WebPageProxy invariants.
                }
                if (guestExe.find("/SpringBoard") != std::string::npos) {
                    InstallSystemApertureDiag(ccCalls);
                    InstallAperturePreferenceGuard(ccCalls);
                }
                }
            }
            if (CurrentSession().simEnableGlassAndCorners.exchange(false, std::memory_order_acq_rel)) {
                InstallVpmGlassAndCornerObserver();
            }
        } else {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSim",
                "Shared Vulkan MTLDevice registration faulted for pid=%{public}llu",
                static_cast<unsigned long long>(CurrentSession().logicalPid));
        }
        activeProbe = previousProbe;
        inspectingUiSnapshot = previousInspecting;
        return savedResumePc;
    }
    if (probeDrainPending) {
        probeDrainPending = false;
        const uint64_t savedResumePc = sceneResumePc;
        const uint32_t pid = static_cast<uint32_t>(CurrentSession().logicalPid);
        auto *previousProbe = activeProbe;
        const bool previousInspecting = inspectingUiSnapshot;
        sigjmp_buf probeJump;
        if (sigsetjmp(probeJump, 1) == 0) {
            activeProbe = &probeJump;
            inspectingUiSnapshot = true;
            hm::probe::DrainProbeQueue(pid);
        } else {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSim",
                "probe drain faulted for pid=%{public}u", pid);
        }
        activeProbe = previousProbe;
        inspectingUiSnapshot = previousInspecting;
        return savedResumePc;
    }
    if (simExceptionObserverPending) {
        simExceptionObserverPending = false;
        const uint64_t savedResumePc = sceneResumePc;
        auto *previousProbe = activeProbe;
        const bool previousInspecting = inspectingUiSnapshot;
        sigjmp_buf excJump;
        if (sigsetjmp(excJump, 1) == 0) {
            activeProbe = &excJump;
            inspectingUiSnapshot = true;
            InstallExceptionObserver();
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSim",
                "Installed simulator exception observer for pid=%{public}llu ok=%{public}d",
                static_cast<unsigned long long>(CurrentSession().logicalPid),
                CurrentSession().exceptionObserverInstalled ? 1 : 0);
        } else {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSim",
                "Simulator exception observer install faulted for pid=%{public}llu",
                static_cast<unsigned long long>(CurrentSession().logicalPid));
        }
        activeProbe = previousProbe;
        inspectingUiSnapshot = previousInspecting;
        return savedResumePc;
    }
    if (earlyHooksPending) {
        earlyHooksPending = false;
        const uint64_t savedResumePc = sceneResumePc;
        auto *previousProbe = activeProbe;
        const bool previousInspecting = inspectingUiSnapshot;
        if (!CurrentSession().fullSimulatorProcess.load(std::memory_order_acquire) &&
            !hm_vpm_simulator_active() &&
            hm_guest_pac_is_stripped() &&
            !CurrentSession().appleHidSetupFaulted &&
            CurrentSession().appleHidManagerServer.load(std::memory_order_acquire) == 0) {
            sigjmp_buf hidEarlyJump;
            if (sigsetjmp(hidEarlyJump, 1) == 0) {
                activeProbe = &hidEarlyJump;
                inspectingUiSnapshot = true;
                GuestSceneCalls hidCalls;
                using Dlopen = void *(*)(const char *, int);
                auto guestDlopen = reinterpret_cast<Dlopen>(GuestObjcRuntimeSymbol("_dlopen"));
                if (guestDlopen) {
                    guestDlopen("/System/Library/PrivateFrameworks/BackBoardHIDEventFoundation.framework/BackBoardHIDEventFoundation", 2);
                }
                void *manager = CreateAppleHidDeliveryManager(hidCalls);
                void *adapterClass = hidCalls.getClass("HarmoniosHIDLocalClientProvider");
                void *serverClass = hidCalls.getClass("BKHIDEventDeliveryManagerServer");
                bool hidActivated = false;
                if (serverClass && manager && adapterClass) {
                    CurrentSession().appleHidDeliveryManager.store(reinterpret_cast<uint64_t>(manager), std::memory_order_release);
                    void *adapter = hidCalls.callObject(hidCalls.callObject(adapterClass, "alloc"), "init");
                    void *server = hidCalls.callObjects(hidCalls.callObject(serverClass, "alloc"),
                        "initWithDeliveryManagerProvider:ruleChangeAuthority:", adapter, adapter);
                    CurrentSession().appleHidManagerServer.store(reinterpret_cast<uint64_t>(server), std::memory_order_release);
                    if (server && hidCalls.lookup(server, "activate")) {
                        hidCalls.callObject(server, "activate");
                        hidActivated = true;
                    }
                }
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "Harmonios",
                    "[TUNE] standalone_early_hooks=1 hidActivated=%{public}d",
                    hidActivated ? 1 : 0);
            } else {
                CurrentSession().appleHidSetupFaulted = true;
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                    "Early Apple HID setup faulted; continuing");
            }
            activeProbe = previousProbe;
            inspectingUiSnapshot = previousInspecting;
        }
        sigjmp_buf hookJump;
        if (sigsetjmp(hookJump, 1) == 0) {
            activeProbe = &hookJump;
            inspectingUiSnapshot = true;
            InstallGuestEarlyRuntimeHooks();
            if (CurrentSession().widgetExtDirectStart.exchange(false, std::memory_order_acq_rel)) {
                activeProbe = previousProbe;
                inspectingUiSnapshot = previousInspecting;
                GuestWidgetExtensionStartMachListener(nullptr, nullptr);
                return savedResumePc;
            }
        } else {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                "Early runtime hooks faulted; continuing UIApplicationMain");
        }
        activeProbe = previousProbe;
        inspectingUiSnapshot = previousInspecting;
        return savedResumePc;
    }
    auto *previousProbe = activeProbe;
    const bool previousInspecting = inspectingUiSnapshot;
    const auto previousSignal = caughtSignal;
    const auto startingTraps = trapCount.load(std::memory_order_relaxed);
    sigjmp_buf sceneJump;
    if (sigsetjmp(sceneJump, 1) == 0) {
        activeProbe = &sceneJump;
        inspectingUiSnapshot = true;
        if (!CurrentSession().fullSimulatorProcess.load(std::memory_order_acquire) &&
            !hm_vpm_simulator_active() &&
            !CurrentSession().standaloneSceneKitsLogged.exchange(true, std::memory_order_acq_rel)) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "Harmonios",
                "[TUNE] standalone_scene_kits_active=1 pid=%{public}llu",
                static_cast<unsigned long long>(CurrentSession().logicalPid));
        }
        HmProbeUiScene();
    } else {
        RestoreExceptionObserver();
        uiSnapshot.faulted = !cancelledByScheduler;
        if (cancelledByScheduler) {
            uiSnapshot.signal = 0;
            uiSnapshot.faultPc = uiSnapshot.faultAddress = 0;
        }
    }
    uiSnapshot.traps = trapCount.load(std::memory_order_relaxed) - startingTraps;
    activeProbe = previousProbe;
    inspectingUiSnapshot = previousInspecting;
    caughtSignal = previousSignal;
    if (previousProbe && (uiSnapshot.faulted || cancelledByScheduler)) {
        if (CurrentSession().g_establishedWindow.load(std::memory_order_relaxed)) {
            // Once the UI window has been established, secondary faults or background thread exits
            // should not tear down the UI process. Keep the UI active!
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                "UI window is established (0x%{public}llx); suppressing bail-out on fault/cancellation",
                (unsigned long long)CurrentSession().g_establishedWindow.load(std::memory_order_relaxed));
            uiSnapshot.faulted = false;
        } else {
            caughtSignal = uiSnapshot.signal;
            faultPc = uiSnapshot.faultPc;
            faultAddress = uiSnapshot.faultAddress;
            faultLr = uiSnapshot.faultLr;
            std::copy(std::begin(uiSnapshot.faultArguments), std::end(uiSnapshot.faultArguments), faultArguments);
            siglongjmp(*previousProbe, 1);
        }
    }
    const auto priorRetries = uiSnapshot.retryCount;
    if (!uiSnapshot.faulted && !cancelledByScheduler && priorRetries < 5 && !CurrentSession().g_establishedWindow.load(std::memory_order_relaxed)) {
        timespec now {};
        if (!clock_gettime(CLOCK_MONOTONIC, &now)) {
            uiSnapshot.retryCount = priorRetries + 1;
            sceneRetryAfterNs = uint64_t(now.tv_sec) * 1000000000ULL + now.tv_nsec + 50000000ULL;
            sceneBootstrapAttempted = false;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Arming scene retry %{public}u: windowCount=%{public}llu",
                uiSnapshot.retryCount, (unsigned long long)uiSnapshot.windowCount);
        }
    }
#endif
    return sceneResumePc;
}

extern "C" int hm_safe_probe_ui_scene()
{
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
    sigjmp_buf probeJump;
    if (sigsetjmp(probeJump, 1) == 0) {
        auto *prev = activeProbe;
        activeProbe = &probeJump;
        int res = HmProbeUiScene();
        activeProbe = prev;
        return res;
    }
    return 0;
#else
    return 0;
#endif
}

extern "C" int hm_ca_renderer_probe(char *json, size_t len);
extern "C" int hm_ca_renderer_probe_scene1(char *json, size_t len);
extern "C" int hm_ca_renderer_probe_scene2(char *json, size_t len);
extern "C" int hm_ca_renderer_probe_scene3(char *json, size_t len);

std::mutex caRendererReportMutex;
std::string caRendererLastReport;

extern "C" int hm_ca_renderer_last_report(char *json, size_t len)
{
    if (!json || len < 2) return 1;
    std::lock_guard<std::mutex> lock(caRendererReportMutex);
    if (caRendererLastReport.size() >= len) return 1;
    std::memcpy(json, caRendererLastReport.c_str(), caRendererLastReport.size() + 1);
    return 0;
}

extern "C" void hm_clear_ca_renderer_last_report()
{
    std::lock_guard<std::mutex> lock(caRendererReportMutex);
    caRendererLastReport.clear();
    CurrentSession().caRendererProbeAttempted.store(false, std::memory_order_release);
}

void StoreCaRendererReport(const char *json)
{
    std::lock_guard<std::mutex> lock(caRendererReportMutex);
    caRendererLastReport = json ? json : "";
}

int SafeCaRendererProbe(char *json, size_t len, int scene)
{
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
    sigjmp_buf probeJump;
    auto *prev = activeProbe;
    auto *previousStopping = guestStopping;
    if (sigsetjmp(probeJump, 1) == 0) {
        activeProbe = &probeJump;
        // The independent offscreen CA probe runs after the original App run
        // has stopped. Its own Darwin/TSD traps must not inherit that stop gate.
        guestStopping = nullptr;
        if (scene == 3) {
            setenv("HM_CA_PROBE_DUMP_PATH", "/data/storage/el2/base/haps/harmonios/files/ca-scene3.bgra", 1);
        }
        const int result = scene == 3 ? hm_ca_renderer_probe_scene3(json, len) :
            scene == 2 ? hm_ca_renderer_probe_scene2(json, len) :
            scene == 1 ? hm_ca_renderer_probe_scene1(json, len) : hm_ca_renderer_probe(json, len);
        guestStopping = previousStopping;
        activeProbe = prev;
        StoreCaRendererReport(json);
        return result;
    }
    guestStopping = previousStopping;
    activeProbe = prev;
    if (uiSnapshot.machSendRequestSize) {
        std::ostringstream dump;
        dump << std::hex;
        const size_t bytes = std::min<size_t>(uiSnapshot.machSendRequestSize, 128);
        for (size_t index = 0; index < bytes; ++index) {
            dump << "0123456789abcdef"[uiSnapshot.machSendRequest[index] >> 4]
                 << "0123456789abcdef"[uiSnapshot.machSendRequest[index] & 15];
        }
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
            "unhandled Mach request size=%{public}zu bytes=%{public}s",
            uiSnapshot.machSendRequestSize, dump.str().c_str());
    }
    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
        "exception name=%{public}s reason=%{public}s abort=%{public}s",
        uiSnapshot.exceptionName, uiSnapshot.exceptionReason, uiSnapshot.abortReason);
    for (size_t index = 0; index < uiSnapshot.faultFrameCount; ++index) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
            "abort frame %{public}u = 0x%{public}llx", (unsigned)index,
            (unsigned long long)uiSnapshot.faultFrames[index]);
    }
    if (json && len > 1) {
        uint32_t machMessageId = 0;
        if (uiSnapshot.machSendRequestSize >= 24) {
            std::memcpy(&machMessageId, uiSnapshot.machSendRequest + 20, sizeof(machMessageId));
        }
        std::snprintf(json, len,
            "{\"success\":false,\"scene\":%d,\"stage\":\"guest-signal\","
            "\"error\":\"CARenderer probe caught a guest signal\",\"signal\":%d,"
            "\"faultPc\":\"%llu\",\"machMessageId\":%u}",
            scene, uiSnapshot.signal, static_cast<unsigned long long>(uiSnapshot.faultPc), machMessageId);
    }
    StoreCaRendererReport(json);
    return 1;
#else
    if (json && len > 1) std::snprintf(json, len, "{\"success\":false,\"error\":\"unsupported host\"}");
    StoreCaRendererReport(json);
    return 1;
#endif
}

extern "C" int hm_safe_ca_renderer_probe(char *json, size_t len)
{
    return SafeCaRendererProbe(json, len, 0);
}

extern "C" int hm_safe_ca_renderer_probe_scene1(char *json, size_t len)
{
    return SafeCaRendererProbe(json, len, 1);
}

extern "C" int hm_safe_ca_renderer_probe_scene2(char *json, size_t len)
{
    return SafeCaRendererProbe(json, len, 2);
}

extern "C" int hm_safe_ca_renderer_probe_scene3(char *json, size_t len)
{
    return SafeCaRendererProbe(json, len, 3);
}

} // namespace hm::probe
