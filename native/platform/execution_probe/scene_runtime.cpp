#include "scene.h"
#include "kit_bridges.h"
#include "harmony_surface.h"
#include "../vpm_simulator.h"
#include <cmath>
#include <ctime>
#if defined(__aarch64__)
#ifdef HM_HAS_AOT_TARGET
#include "target_image.h"
#endif
#endif

namespace hm::probe {
std::atomic<uint64_t> gStandaloneCrashInfoPtr {0};
#if !defined(__aarch64__) || !defined(HM_HAS_AOT_TARGET)
uint64_t GuestObjcRuntimeSymbol(const char *)
{
    return 0;
}
#endif

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
// objc_setExceptionPreprocessor takes and returns IA/zero function pointers.
// The matching cache implementation authenticates the old slot and re-signs
// the replacement with its address discriminator. Preserve Foundation's own
// preprocessor and the exception it returns; observe only this diagnostic.


uint64_t GuestObjcRuntimeSymbol(const char *name)
{
    const auto *guest = activeGuest ? activeGuest : CurrentSession().g_activeGuest;
    const auto base = guestBegin ? guestBegin : CurrentSession().g_guestBegin;
    if (!guest || !base || std::memcmp(guest->base + 88, HM_TARGET_OBJC_CACHE_UUID, 16)) return 0;
    for (size_t i = 0; i < HM_TARGET_OBJC_RUNTIME_SYMBOL_COUNT; ++i) {
        const auto &symbol = HM_TARGET_OBJC_RUNTIME_SYMBOLS[i];
        if (!std::strcmp(name, symbol.name)) return base + symbol.offset;
    }
    static constexpr uint8_t kRef270CacheUuid[16] = {
        0x55, 0xc7, 0x2a, 0x0a, 0x0b, 0xfa, 0x3c, 0xd1,
        0xb1, 0x8c, 0xa8, 0x3f, 0xf3, 0x41, 0x1a, 0xc3
    };
    const bool isRef270 = std::memcmp(guest->base + 88, kRef270CacheUuid, 16) == 0;
    // Only apply hardcoded iOS 27.0 (24A437) offsets on the matching cache UUID;
    // on other builds (e.g. iOS 27.3), fall through to dynamic guest `_dlsym`.
    if (isRef270) {
        if (!std::strcmp(name, "_method_setImplementation")) return base + 4394028ULL;
        // UIKit's objc_direct hit-test method is outside the selector table.
        if (!std::strcmp(name, "UITouch.rehitTest")) return base + 0x5ea7010ULL;
        if (!std::strcmp(name, "UIGestureEnvironment.update")) return base + 0x565ea70ULL;
    }
    // Dynamic fallback via guest _dlsym for ObjC runtime helpers not in the
    // static descriptor table (e.g. _class_getClassMethod, _objc_allocateClassPair,
    // _class_addMethod, _objc_registerClassPair, _method_getTypeEncoding).
    if (name && name[0] == '_' && std::strcmp(name, "_dlsym") != 0) {
        for (size_t i = 0; i < HM_TARGET_OBJC_RUNTIME_SYMBOL_COUNT; ++i) {
            const auto &symbol = HM_TARGET_OBJC_RUNTIME_SYMBOLS[i];
            if (!std::strcmp("_dlsym", symbol.name)) {
                using DlsymFn = void *(*)(void *, const char *);
                const auto dlsymFn = reinterpret_cast<DlsymFn>(hm_pac_sign_pointer(base + symbol.offset, 0, 0));
                SyncCurrentGuestX18();
                void *resolved = dlsymFn(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), name + 1);
                return hm_pac_strip_instruction(reinterpret_cast<uint64_t>(resolved));
            }
        }
    }
    return 0;
}

// Minimal Objective-C call bridge used by the workspace configuration block.
// The block can be invoked after HmProbeUiScene's local lambdas have gone out
// of scope, so it must not capture those lambdas or host-side C++ objects.
void *CallGuestObject(void *receiver, const char *name, void *a0 = nullptr,
    void *a1 = nullptr, void *a2 = nullptr, void *a3 = nullptr, void *a4 = nullptr)
{
    if (!receiver) return nullptr;
    using RegisterSelector = void *(*)(const char *);
    using GetObjectClass = void *(*)(void *);
    using RespondsToSelector = bool (*)(void *, void *);
    using GetImplementation = void *(*)(void *, void *);
    const auto registerSelector = reinterpret_cast<RegisterSelector>(
        hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_sel_registerName"), 0, 0));
    const auto getObjectClass = reinterpret_cast<GetObjectClass>(
        hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_object_getClass"), 0, 0));
    const auto respondsToSelector = reinterpret_cast<RespondsToSelector>(
        hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_class_respondsToSelector"), 0, 0));
    const auto getImplementation = reinterpret_cast<GetImplementation>(
        hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_class_getMethodImplementation"), 0, 0));
    if (!registerSelector || !getObjectClass || !respondsToSelector || !getImplementation) return nullptr;
    void *methodSelector = reinterpret_cast<void *>(hm_pac_strip_data(
        reinterpret_cast<uint64_t>(registerSelector(name))));
    void *cls = getObjectClass(receiver);
    if (!cls || !respondsToSelector(cls, methodSelector)) return nullptr;
    void *implementation = getImplementation(cls, methodSelector);
    if (!implementation) return nullptr;
    implementation = reinterpret_cast<void *>(hm_pac_sign_pointer(
        hm_pac_strip_instruction(reinterpret_cast<uint64_t>(implementation)), 0, 0));
    using ObjectMethod = void *(*)(void *, void *, void *, void *, void *, void *, void *);
    return reinterpret_cast<ObjectMethod>(implementation)(receiver, methodSelector, a0, a1, a2, a3, a4);
}

void WorkspaceDefinitionInvoke(WorkspaceDefinitionBlock *block, void *definition)
{
    GuestX18Guard x18Guard;
    if (!block || !definition) return;
    void *identity = CallGuestObject(block->identityClass, "identityForIdentifier:", block->uuid);
    CallGuestObject(definition, "setIdentity:", identity);
    CallGuestObject(definition, "setSpecification:", block->specification);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Workspace definition block: definition=%{public}p identity=%{public}p specification=%{public}p",
        definition, identity, block->specification);
}


// This method is installed in the managed guest's private Objective-C cache.
static bool GuestRendersLocally(void *, void *)
{
    GuestX18Guard x18Guard;
    return CurrentSession().logicalPid != 0;
}

bool InstallGuestLocalRendering(GuestSceneCalls &calls)
{
    if (!CurrentSession().logicalPid || !hm_guest_pac_is_stripped()) return false;
    void *applicationClass = calls.getClass("UIApplication");
    if (!applicationClass) return false;

    using GetMethod = void *(*)(void *, void *);
    using SetImplementation = void *(*)(void *, void *);
    const auto getMethod = reinterpret_cast<GetMethod>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto setImplementation = reinterpret_cast<SetImplementation>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!getMethod || !setImplementation) return false;

    void *selector = calls.selector("rendersLocally");
    void *method = getMethod(calls.getObjectClass(applicationClass), selector);
    if (!method) return false;
    setImplementation(method, reinterpret_cast<void *>(GuestRendersLocally));
    const bool rendersLocally = calls.callCount(applicationClass, "rendersLocally") != 0;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "UIKit local rendering: guest=%{public}llu rendersLocally=%{public}d",
        (unsigned long long)CurrentSession().logicalPid, rendersLocally);
    return rendersLocally;
}

static void *FormatByteCountString(long long byteCount, int64_t countStyle)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    const bool binary = (countStyle == 1 /* Memory */ || countStyle == 3 /* Binary */);
    const double base = binary ? 1024.0 : 1000.0;
    const bool negative = byteCount < 0;
    const double absBytes = negative ? -static_cast<double>(byteCount) : static_cast<double>(byteCount);
    char buf[64] {};
    if (byteCount == 0) {
        std::snprintf(buf, sizeof(buf), "Zero KB");
    } else if (absBytes < base) {
        if (byteCount == 1 || byteCount == -1) {
            std::snprintf(buf, sizeof(buf), "%s1 byte", negative ? "-" : "");
        } else {
            std::snprintf(buf, sizeof(buf), "%lld bytes", byteCount);
        }
    } else {
        static constexpr const char *units[] = {"KB", "MB", "GB", "TB", "PB", "EB"};
        double val = absBytes / base;
        size_t idx = 0;
        while (val >= base && idx + 1 < std::size(units)) {
            val /= base;
            ++idx;
        }
        const char *sign = negative ? "-" : "";
        if (idx == 0) {
            std::snprintf(buf, sizeof(buf), "%s%.0f %s", sign, std::round(val), units[idx]);
        } else if (idx == 1) {
            std::snprintf(buf, sizeof(buf), "%s%.1f %s", sign, val, units[idx]);
        } else {
            std::snprintf(buf, sizeof(buf), "%s%.2f %s", sign, val, units[idx]);
        }
    }
    return calls.callObjects(calls.getClass("NSString"), "stringWithUTF8String:", buf);
}

static void *GuestByteCountFormatterClassString(void *, void *, long long byteCount, int64_t countStyle)
{
    return FormatByteCountString(byteCount, countStyle);
}

static void *GuestByteCountFormatterInstanceString(void *self, void *, long long byteCount)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    const int64_t style = static_cast<int64_t>(calls.callCount(self, "countStyle"));
    return FormatByteCountString(byteCount, style);
}

bool InstallGuestByteCountFormatterFallback(GuestSceneCalls &calls)
{
    // Foundation's NSByteCountFormatter loads format strings from
    // Foundation.framework's localized Formatter.loctable on disk. When the
    // minimal sysroot omits Foundation.framework resources, Foundation passes
    // nil to -[NSPlaceholderString initWithFormat:locale:arguments:] and aborts
    // any app that formats file sizes (e.g. Filza listing regular files).
    void *formatterClass = calls.getClass("NSByteCountFormatter");
    if (!formatterClass) return false;
    void *bundle = calls.callObjects(calls.getClass("NSBundle"), "bundleForClass:", formatterClass);
    if (bundle) {
        void *resName = calls.callObjects(calls.getClass("NSString"), "stringWithUTF8String:",
            const_cast<char *>("Formatter"));
        void *resType = calls.callObjects(calls.getClass("NSString"), "stringWithUTF8String:",
            const_cast<char *>("loctable"));
        if (resName && resType && calls.callObjects(bundle, "pathForResource:ofType:", resName, resType)) {
            return true; // Real Foundation.framework localization bundle is present.
        }
    }
    using GetMethod = void *(*)(void *, void *);
    using SetImplementation = void *(*)(void *, void *);
    const auto getMethod = reinterpret_cast<GetMethod>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto setImplementation = reinterpret_cast<SetImplementation>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!getMethod || !setImplementation) return false;

    void *meta = calls.getObjectClass(formatterClass);
    bool installed = false;
    if (void *m = meta ? getMethod(meta, calls.selector("stringFromByteCount:countStyle:")) : nullptr) {
        setImplementation(m, reinterpret_cast<void *>(GuestByteCountFormatterClassString));
        installed = true;
    }
    if (void *m = getMethod(formatterClass, calls.selector("stringFromByteCount:"))) {
        setImplementation(m, reinterpret_cast<void *>(GuestByteCountFormatterInstanceString));
        installed = true;
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Installed NSByteCountFormatter fallback guest=%{public}llu installed=%{public}d",
        (unsigned long long)CurrentSession().logicalPid, int(installed));
    return installed;
}

static void *FormatDateFallbackString(GuestSceneCalls &calls, void *date, int64_t dateStyle, int64_t timeStyle)
{
    if (!date) return nullptr;
    using IntervalFn = double (*)(void *, void *);
    const auto intervalImp = reinterpret_cast<IntervalFn>(calls.lookup(date, "timeIntervalSince1970"));
    if (!intervalImp) return nullptr;
    SyncCurrentGuestX18();
    const double seconds = intervalImp(date, calls.selector("timeIntervalSince1970"));
    if (!std::isfinite(seconds)) return nullptr;
    const time_t epoch = static_cast<time_t>(std::floor(seconds));
    struct tm localTm {};
    if (!localtime_r(&epoch, &localTm)) return nullptr;
    const char *dateFmt = "";
    switch (dateStyle) {
        case 1: dateFmt = "%Y/%m/%d"; break;       // NSDateFormatterShortStyle
        case 2: dateFmt = "%b %d, %Y"; break;      // NSDateFormatterMediumStyle
        case 3: dateFmt = "%B %d, %Y"; break;      // NSDateFormatterLongStyle
        case 4: dateFmt = "%A, %B %d, %Y"; break;  // NSDateFormatterFullStyle
        default: dateFmt = ""; break;
    }
    const char *timeFmt = "";
    switch (timeStyle) {
        case 1: timeFmt = "%H:%M"; break;          // NSDateFormatterShortStyle
        case 2: timeFmt = "%H:%M:%S"; break;       // NSDateFormatterMediumStyle
        case 3:
        case 4: timeFmt = "%H:%M:%S %Z"; break;    // Long / Full
        default: timeFmt = ""; break;
    }
    char fmt[64] {};
    if (dateFmt[0] && timeFmt[0]) {
        std::snprintf(fmt, sizeof(fmt), "%s %s", dateFmt, timeFmt);
    } else if (dateFmt[0]) {
        std::snprintf(fmt, sizeof(fmt), "%s", dateFmt);
    } else if (timeFmt[0]) {
        std::snprintf(fmt, sizeof(fmt), "%s", timeFmt);
    } else {
        std::snprintf(fmt, sizeof(fmt), "%s", "%Y-%m-%d %H:%M");
    }
    char buf[128] {};
    if (std::strftime(buf, sizeof(buf), fmt, &localTm) == 0) {
        std::snprintf(buf, sizeof(buf), "%04d-%02d-%02d",
            localTm.tm_year + 1900, localTm.tm_mon + 1, localTm.tm_mday);
    }
    return calls.callObjects(calls.getClass("NSString"), "stringWithUTF8String:", buf);
}

static void *GuestDateFormatterStringFromDate(void *self, void *cmd, void *date)
{
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    const uint64_t origAddr = session.origDateFormatterStringFromDate.load(std::memory_order_acquire);
    if (origAddr) {
        using OrigFn = void *(*)(void *, void *, void *);
        SyncCurrentGuestX18();
        void *res = reinterpret_cast<OrigFn>(hm_pac_sign_pointer(origAddr, 0, 0))(self, cmd, date);
        if (res || !date) return res;
    }
    if (!date) return nullptr;
    GuestSceneCalls calls;
    const int64_t dateStyle = static_cast<int64_t>(calls.callCount(self, "dateStyle"));
    const int64_t timeStyle = static_cast<int64_t>(calls.callCount(self, "timeStyle"));
    return FormatDateFallbackString(calls, date, dateStyle, timeStyle);
}

static void *GuestDateFormatterLocalizedString(void *self, void *cmd, void *date, int64_t dateStyle, int64_t timeStyle)
{
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    const uint64_t origAddr = session.origDateFormatterLocalizedString.load(std::memory_order_acquire);
    if (origAddr) {
        using OrigFn = void *(*)(void *, void *, void *, int64_t, int64_t);
        SyncCurrentGuestX18();
        void *res = reinterpret_cast<OrigFn>(hm_pac_sign_pointer(origAddr, 0, 0))(self, cmd, date, dateStyle, timeStyle);
        if (res || !date) return res;
    }
    if (!date) return nullptr;
    GuestSceneCalls calls;
    return FormatDateFallbackString(calls, date, dateStyle, timeStyle);
}

bool InstallGuestDateFormatterFallback(GuestSceneCalls &calls)
{
    // On minimal sysroot without full ICU/locale tables, NSDateFormatter
    // stringFromDate: can return nil for valid NSDate instances, causing apps
    // like Filza (-[FileAttributes reloadAttributes]) to throw
    // NSInvalidArgumentException when inserting the formatted date into a
    // dictionary. Call Apple's original IMP first and fall back only on nil.
    auto &session = CurrentSession();
    void *formatterClass = calls.getClass("NSDateFormatter");
    if (!formatterClass) return false;
    using GetMethod = void *(*)(void *, void *);
    using SetImplementation = void *(*)(void *, void *);
    const auto getMethod = reinterpret_cast<GetMethod>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto setImplementation = reinterpret_cast<SetImplementation>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!getMethod || !setImplementation) return false;

    bool installed = false;
    if (!session.origDateFormatterStringFromDate.load(std::memory_order_acquire)) {
        if (void *m = getMethod(formatterClass, calls.selector("stringFromDate:"))) {
            SyncCurrentGuestX18();
            void *orig = setImplementation(m, reinterpret_cast<void *>(GuestDateFormatterStringFromDate));
            session.origDateFormatterStringFromDate.store(
                hm_pac_strip_instruction(reinterpret_cast<uint64_t>(orig)), std::memory_order_release);
            installed = true;
        }
    }
    if (!session.origDateFormatterLocalizedString.load(std::memory_order_acquire)) {
        void *meta = calls.getObjectClass(formatterClass);
        if (void *m = meta ? getMethod(meta, calls.selector("localizedStringFromDate:dateStyle:timeStyle:")) : nullptr) {
            SyncCurrentGuestX18();
            void *orig = setImplementation(m, reinterpret_cast<void *>(GuestDateFormatterLocalizedString));
            session.origDateFormatterLocalizedString.store(
                hm_pac_strip_instruction(reinterpret_cast<uint64_t>(orig)), std::memory_order_release);
            installed = true;
        }
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Installed NSDateFormatter fallback guest=%{public}llu installed=%{public}d",
        (unsigned long long)session.logicalPid, int(installed));
    return installed;
}

static void *GuestBackgroundSessionConfiguration(void *self, void *, void *)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    return calls.callObject(self, "defaultSessionConfiguration");
}

bool InstallGuestBackgroundSessionFallback(GuestSceneCalls &calls)
{
    // Background NSURLSession configurations require Apple's out-of-process
    // nsurlsessiond daemon (plus MobileKeyBag/AppleKeyStore) and call abort()
    // inside CFNetwork when that daemon is absent. Downgrading to an in-process
    // defaultSessionConfiguration lets NSURLSessionDownloadDelegate / data tasks
    // run directly through the guest networking stack.
    void *configClass = calls.getClass("NSURLSessionConfiguration");
    if (!configClass) return false;
    using GetMethod = void *(*)(void *, void *);
    using SetImplementation = void *(*)(void *, void *);
    const auto getMethod = reinterpret_cast<GetMethod>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto setImplementation = reinterpret_cast<SetImplementation>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!getMethod || !setImplementation) return false;

    void *meta = calls.getObjectClass(configClass);
    if (!meta) return false;
    bool installed = false;
    for (const char *sel : {"backgroundSessionConfigurationWithIdentifier:", "backgroundSessionConfiguration:"}) {
        if (void *m = getMethod(meta, calls.selector(sel))) {
            SyncCurrentGuestX18();
            setImplementation(m, reinterpret_cast<void *>(GuestBackgroundSessionConfiguration));
            installed = true;
        }
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Installed NSURLSession background fallback guest=%{public}llu installed=%{public}d",
        (unsigned long long)CurrentSession().logicalPid, int(installed));
    return installed;
}

static void *GuestAppGroupContainerURL(void *self, void *cmd, void *groupIdentifier)
{
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    const uint64_t origAddr = session.origContainerUrlForGroup.load(std::memory_order_acquire);
    if (origAddr) {
        using OrigFn = void *(*)(void *, void *, void *);
        SyncCurrentGuestX18();
        void *res = reinterpret_cast<OrigFn>(hm_pac_sign_pointer(origAddr, 0, 0))(self, cmd, groupIdentifier);
        if (res) return res;
    }
    if (!groupIdentifier) return nullptr;
    GuestSceneCalls calls;
    const char *raw = reinterpret_cast<const char *>(calls.callObject(groupIdentifier, "UTF8String"));
    if (!raw || !raw[0]) return nullptr;
    char safe[160] {};
    size_t len = 0;
    for (size_t i = 0; raw[i] && len + 1 < sizeof(safe); ++i) {
        const unsigned char ch = static_cast<unsigned char>(raw[i]);
        if ((ch >= 'A' && ch <= 'Z') || (ch >= 'a' && ch <= 'z') ||
            (ch >= '0' && ch <= '9') || ch == '.' || ch == '_' || ch == '-') {
            safe[len++] = static_cast<char>(ch);
        } else {
            safe[len++] = '_';
        }
    }
    if (len == 0 || std::strstr(safe, "..")) return nullptr;
    void *urls = calls.callObjects(self, "URLsForDirectory:inDomains:",
        reinterpret_cast<void *>(5), // NSLibraryDirectory
        reinterpret_cast<void *>(1)); // NSUserDomainMask
    void *libUrl = urls ? calls.callObject(urls, "firstObject") : nullptr;
    if (!libUrl) return nullptr;
    void *nsStringClass = calls.getClass("NSString");
    void *groupsName = calls.callObjects(nsStringClass, "stringWithUTF8String:",
        const_cast<char *>("ApplicationGroupContainers"));
    void *groupName = calls.callObjects(nsStringClass, "stringWithUTF8String:", safe);
    if (!groupsName || !groupName) return nullptr;
    void *groupsUrl = calls.callObjects(libUrl, "URLByAppendingPathComponent:isDirectory:",
        groupsName, reinterpret_cast<void *>(1));
    void *groupUrl = groupsUrl ? calls.callObjects(groupsUrl, "URLByAppendingPathComponent:isDirectory:",
        groupName, reinterpret_cast<void *>(1)) : nullptr;
    if (!groupUrl) return nullptr;
    calls.callObjects(self, "createDirectoryAtURL:withIntermediateDirectories:attributes:error:",
        groupUrl, reinterpret_cast<void *>(1), nullptr, nullptr);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "App Group container fallback guest=%{public}llu group=%{public}s url=%{public}p",
        (unsigned long long)session.logicalPid, safe, groupUrl);
    return groupUrl;
}

static bool GuestCreateDirectoryAtURL(void *self, void *sel, void *url, bool withIntermediates, void *attrs, void **errorOut)
{
    auto &session = CurrentSession();
    if (!url) {
        if (errorOut) *errorOut = nullptr;
        return true;
    }
    const uint64_t origAddr = session.origCreateDirectoryAtURL.load(std::memory_order_acquire);
    if (!origAddr) return false;
    using OrigFn = bool (*)(void *, void *, void *, bool, void *, void **);
    SyncCurrentGuestX18();
    return reinterpret_cast<OrigFn>(origAddr)(self, sel, url, withIntermediates, attrs, errorOut);
}

bool InstallGuestAppGroupContainerFallback(GuestSceneCalls &calls)
{
    // Apps with App Groups (iSH, SideStore, Feather, Delta, UTM, LiveContainer)
    // call -[NSFileManager containerURLForSecurityApplicationGroupIdentifier:].
    // Without Apple's containermanagerd daemon, Foundation returns nil and apps
    // panic during didFinishLaunchingWithOptions:. Map missing App Group
    // containers to <sandbox>/Library/ApplicationGroupContainers/<groupId>.
    auto &session = CurrentSession();
    if (session.origContainerUrlForGroup.load(std::memory_order_acquire)) return true;
    void *fmClass = calls.getClass("NSFileManager");
    if (!fmClass) return false;
    using GetMethod = void *(*)(void *, void *);
    using SetImplementation = void *(*)(void *, void *);
    const auto getMethod = reinterpret_cast<GetMethod>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto setImplementation = reinterpret_cast<SetImplementation>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!getMethod || !setImplementation) return false;
    if (void *m = getMethod(fmClass, calls.selector("createDirectoryAtURL:withIntermediateDirectories:attributes:error:"))) {
        SyncCurrentGuestX18();
        void *orig = setImplementation(m, reinterpret_cast<void *>(GuestCreateDirectoryAtURL));
        session.origCreateDirectoryAtURL.store(
            hm_pac_strip_instruction(reinterpret_cast<uint64_t>(orig)), std::memory_order_release);
    }
    if (void *m = getMethod(fmClass, calls.selector("containerURLForSecurityApplicationGroupIdentifier:"))) {
        SyncCurrentGuestX18();
        void *orig = setImplementation(m, reinterpret_cast<void *>(GuestAppGroupContainerURL));
        session.origContainerUrlForGroup.store(
            hm_pac_strip_instruction(reinterpret_cast<uint64_t>(orig)), std::memory_order_release);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Installed NSFileManager App Group fallback guest=%{public}llu",
            (unsigned long long)session.logicalPid);
        return true;
    }
    return false;
}

void GuestAnimatorFinishAtPosition(void *self, void *sel, int64_t position)
{
    auto &session = CurrentSession();
    const uint64_t origAddr = session.origAnimatorFinishAtPosition.load(std::memory_order_acquire);
    if (!origAddr || !self) return;
    GuestSceneCalls calls;
    // UIViewAnimatingState: 0 = Inactive, 1 = Active, 2 = Stopped.
    // finishAnimationAtPosition: throws NSInternalInconsistencyException unless
    // the animator is strictly in Stopped state (state == 2 && _animationState == 2).
    const long long state = static_cast<long long>(calls.callCount(self, "state"));
    const bool hasAnimState = calls.lookup(self, "_animationState") != nullptr;
    const long long animState = hasAnimState
        ? static_cast<long long>(calls.callCount(self, "_animationState"))
        : state;
    const bool running = calls.callCount(self, "isRunning") != 0;
    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosAnim",
        "finishAnimationAtPosition:%{public}lld self=%{public}p state=%{public}lld animState=%{public}lld running=%{public}d",
        (long long)position, self, state, animState, running ? 1 : 0);
    // In UIKitCore, a paused interactive UIViewPropertyAnimator can report
    // state/animState == 5 (active-paused) as well as 1 (active-running).
    // Call stopAnimation:NO for any non-Inactive, non-Stopped state so it
    // transitions cleanly to Stopped (2) before finishAnimationAtPosition:.
    if ((state != 0 && state != 2) || (animState != 0 && animState != 2)) {
        using StopFn = void (*)(void *, void *, bool);
        if (void *stopImp = calls.lookup(self, "stopAnimation:")) {
            reinterpret_cast<StopFn>(stopImp)(self, calls.selector("stopAnimation:"), false);
        }
    }
    const long long afterState = static_cast<long long>(calls.callCount(self, "state"));
    const long long afterAnimState = hasAnimState
        ? static_cast<long long>(calls.callCount(self, "_animationState"))
        : afterState;
    if (afterState != 2 || afterAnimState != 2) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosAnim",
            "Skipping finishAnimationAtPosition:%{public}lld self=%{public}p afterState=%{public}lld afterAnimState=%{public}lld",
            (long long)position, self, afterState, afterAnimState);
        // If the animator still did not enter Stopped (2), ensure any queued
        // completion blocks still fire so UIKit drag/click interactions do not
        // wedge waiting for this animator forever.
        if (void *execComp = calls.lookup(self, "_executeCompletionHandlerWithFinalPosition:")) {
            using ExecCompFn = void (*)(void *, void *, int64_t);
            reinterpret_cast<ExecCompFn>(execComp)(
                self, calls.selector("_executeCompletionHandlerWithFinalPosition:"), position);
        }
        return;
    }
    using OrigFn = void (*)(void *, void *, int64_t);
    reinterpret_cast<OrigFn>(origAddr)(self, sel, position);
}

void InstallGuestPropertyAnimatorGuard(GuestSceneCalls &calls)
{
    auto &session = CurrentSession();
    if (session.origAnimatorFinishAtPosition.load(std::memory_order_acquire)) return;
    void *cls = calls.getClass("UIViewPropertyAnimator");
    if (!cls) return;
    using GetMethod = void *(*)(void *, void *);
    using SetImplementation = void *(*)(void *, void *);
    const auto getMethod = reinterpret_cast<GetMethod>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto setImplementation = reinterpret_cast<SetImplementation>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!getMethod || !setImplementation) return;
    if (void *m = getMethod(cls, calls.selector("finishAnimationAtPosition:"))) {
        SyncCurrentGuestX18();
        void *orig = setImplementation(m, reinterpret_cast<void *>(GuestAnimatorFinishAtPosition));
        session.origAnimatorFinishAtPosition.store(
            hm_pac_strip_instruction(reinterpret_cast<uint64_t>(orig)), std::memory_order_release);
    }
}

void *EnsureCachedHostDisplayConfiguration(GuestSceneCalls &calls)
{
    auto &session = CurrentSession();
    if (uint64_t cached = session.cachedHostDisplayConfig.load(std::memory_order_acquire)) {
        return reinterpret_cast<void *>(cached);
    }
    static thread_local bool inBuild = false;
    if (inBuild) return nullptr;
    inBuild = true;
    // Prefer UIScreen.mainScreen.displayConfiguration if already populated.
    void *cfg = nullptr;
    if (void *scrCls = calls.getClass("UIScreen")) {
        if (void *mainScr = calls.callObject(scrCls, "mainScreen")) {
            cfg = calls.callObject(mainScr, "displayConfiguration");
            if (cfg) calls.callObject(cfg, "retain");
        }
    }
    if (!cfg) {
        bool valid = false;
        cfg = CreateGuestDisplayConfiguration(calls, &valid);
    }
    inBuild = false;
    if (cfg) {
        uint64_t expected = 0;
        if (!session.cachedHostDisplayConfig.compare_exchange_strong(
                expected, reinterpret_cast<uint64_t>(cfg), std::memory_order_acq_rel)) {
            calls.callObject(cfg, "release");
            cfg = reinterpret_cast<void *>(expected);
        } else {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay",
                "Cached fallback FBSDisplayConfiguration=%{public}p headless=%{public}d",
                cfg, session.headless.load(std::memory_order_relaxed) ? 1 : 0);
        }
    }
    return cfg;
}

void *GuestFbsSettingsDisplayConfiguration(void *self, void *sel)
{
    auto &session = CurrentSession();
    const uint64_t origAddr = session.origFbsSettingsDisplayConfig.load(std::memory_order_acquire);
    if (!origAddr) return nullptr;
    using OrigFn = void *(*)(void *, void *);
    void *res = reinterpret_cast<OrigFn>(origAddr)(self, sel);
    if (res) return res;
    if (!session.headless.load(std::memory_order_relaxed) &&
        session.fullSimulatorProcess.load(std::memory_order_acquire)) return nullptr;
    // Do not enter CADisplay/CreateGuestDisplayConfiguration at pre-UI init in standalone
    // mode before CARenderServer client port / applicationEstablished is ready; doing so
    // faults at libdispatch (cache+0x2f73d2b8) and siglongjmps out holding QuartzCore's lock.
    if (!session.fullSimulatorProcess.load(std::memory_order_acquire) &&
        !session.headless.load(std::memory_order_relaxed) &&
        !session.applicationEstablished.load(std::memory_order_acquire)) {
        if (uint64_t cached = session.cachedHostDisplayConfig.load(std::memory_order_acquire)) {
            return reinterpret_cast<void *>(cached);
        }
        return nullptr;
    }
    GuestSceneCalls calls;
    return EnsureCachedHostDisplayConfiguration(calls);
}

void *GuestFbsMonitorMainConfiguration(void *self, void *sel)
{
    auto &session = CurrentSession();
    const uint64_t origAddr = session.origFbsMonitorMainConfig.load(std::memory_order_acquire);
    if (!origAddr) return nullptr;
    using OrigFn = void *(*)(void *, void *);
    void *res = reinterpret_cast<OrigFn>(origAddr)(self, sel);
    if (res) return res;
    if (!session.headless.load(std::memory_order_relaxed) &&
        session.fullSimulatorProcess.load(std::memory_order_acquire)) return nullptr;
    if (!session.fullSimulatorProcess.load(std::memory_order_acquire) &&
        !session.headless.load(std::memory_order_relaxed) &&
        !session.applicationEstablished.load(std::memory_order_acquire)) {
        if (uint64_t cached = session.cachedHostDisplayConfig.load(std::memory_order_acquire)) {
            return reinterpret_cast<void *>(cached);
        }
        return nullptr;
    }
    GuestSceneCalls calls;
    return EnsureCachedHostDisplayConfiguration(calls);
}

void InstallGuestDisplayConfigurationFallback(GuestSceneCalls &calls)
{
    auto &session = CurrentSession();
    using GetMethod = void *(*)(void *, void *);
    using SetImplementation = void *(*)(void *, void *);
    const auto getMethod = reinterpret_cast<GetMethod>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto setImplementation = reinterpret_cast<SetImplementation>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!getMethod || !setImplementation) return;
    if (!session.origFbsSettingsDisplayConfig.load(std::memory_order_acquire)) {
        void *cls = calls.getClass("FBSSceneSettingsCore");
        if (!cls) cls = calls.getClass("FBSSceneSettings");
        if (cls) {
            if (void *m = getMethod(cls, calls.selector("displayConfiguration"))) {
                SyncCurrentGuestX18();
                void *orig = setImplementation(m, reinterpret_cast<void *>(GuestFbsSettingsDisplayConfiguration));
                session.origFbsSettingsDisplayConfig.store(
                    hm_pac_strip_instruction(reinterpret_cast<uint64_t>(orig)), std::memory_order_release);
            }
        }
    }
    if (!session.origFbsMonitorMainConfig.load(std::memory_order_acquire)) {
        if (void *cls = calls.getClass("FBSDisplayMonitor")) {
            if (void *m = getMethod(cls, calls.selector("mainConfiguration"))) {
                SyncCurrentGuestX18();
                void *orig = setImplementation(m, reinterpret_cast<void *>(GuestFbsMonitorMainConfiguration));
                session.origFbsMonitorMainConfig.store(
                    hm_pac_strip_instruction(reinterpret_cast<uint64_t>(orig)), std::memory_order_release);
            }
        }
    }
}

bool GuestWidgetExtListenerShouldAccept(void *self, void *sel, void *listener, void *conn)
{
    (void)self;
    (void)sel;
    (void)listener;
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    void *server = reinterpret_cast<void *>(session.widgetExtServerObj.load(std::memory_order_acquire));
    void *runner = reinterpret_cast<void *>(session.widgetExtRunnerObj.load(std::memory_order_acquire));
    // Ensure the accepted peer NSXPCConnection also uses a dispatch_workloop so
    // its Mach receive port registers via kevent_id (workloop EVFILT_MACHPORT).
    using DlsymFn = void *(*)(void *, const char *);
    if (const auto dlsymFn = reinterpret_cast<DlsymFn>(HmGuestObjcRuntimeSymbol("_dlsym"))) {
        void *globalHandle = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
        SyncCurrentGuestX18();
        using CreateWorkloopFn = void *(*)(const char *);
        using SetTargetQueueFn = void (*)(void *, void *);
        const auto createWorkloop = reinterpret_cast<CreateWorkloopFn>(
            dlsymFn(globalHandle, "dispatch_workloop_create"));
        const auto setTargetQueue = reinterpret_cast<SetTargetQueueFn>(
            dlsymFn(globalHandle, "xpc_connection_set_target_queue"));
        if (createWorkloop && conn) {
            SyncCurrentGuestX18();
            if (void *peerWl = createWorkloop("com.harmonios.widgetkit.peer")) {
                CallGuestObject(conn, "_setQueue:", peerWl);
                if (setTargetQueue) {
                    if (void *peerXpc = CallGuestObject(conn, "_xpcConnection")) {
                        SyncCurrentGuestX18();
                        setTargetQueue(peerXpc, peerWl);
                    }
                }
            }
        }
    }
    bool accepted = false;
    if (server) {
        void *ret = CallGuestObject(server, "shouldAcceptConnection:", conn);
        accepted = (reinterpret_cast<uintptr_t>(ret) & 0xffULL) != 0;
    }
    if (!accepted && runner) {
        void *ret = CallGuestObject(runner, "shouldAcceptXPCConnection:", conn);
        accepted = (reinterpret_cast<uintptr_t>(ret) & 0xffULL) != 0;
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWidgetExt",
        "shouldAcceptNewConnection conn=%{public}p server=%{public}p runner=%{public}p -> %{public}d",
        conn, server, runner, accepted ? 1 : 0);
    return accepted;
}

static void *gOrigCHSIntentRefIntent = nullptr;
static void *gOrigCHSIntentRefTypedIntent = nullptr;
static void *gOrigCHSWidgetIntent = nullptr;

static void *ResolveSiriKitIntentInAppex(GuestSceneCalls &calls, void *rawIntent)
{
    if (!rawIntent) return nullptr;
    void *inAppIntentCls = calls.getClass("INAppIntent");
    void *inIntentCls = calls.getClass("INIntent");
    if (!inAppIntentCls || !inIntentCls) return rawIntent;
    using IsKindFn = bool (*)(void *, void *, void *);
    void *impIsKind = calls.lookup(rawIntent, "isKindOfClass:");
    if (!impIsKind) return rawIntent;
    SyncCurrentGuestX18();
    if (!reinterpret_cast<IsKindFn>(impIsKind)(rawIntent, calls.selector("isKindOfClass:"), inAppIntentCls)) {
        return rawIntent;
    }
    void *idObj = CallGuestObject(rawIntent, "appIntentIdentifier");
    const char *idCStr = idObj
        ? reinterpret_cast<const char *>(CallGuestObject(idObj, "UTF8String"))
        : nullptr;
    if (!idCStr || !idCStr[0]) return rawIntent;
    void *targetCls = calls.getClass(idCStr);
    if (!targetCls || targetCls == inIntentCls || targetCls == inAppIntentCls) return rawIntent;
    using IsSubFn = bool (*)(void *, void *, void *);
    void *impSub = calls.lookup(targetCls, "isSubclassOfClass:");
    if (!impSub) return rawIntent;
    SyncCurrentGuestX18();
    if (!reinterpret_cast<IsSubFn>(impSub)(targetCls, calls.selector("isSubclassOfClass:"), inIntentCls)) {
        return rawIntent;
    }
    void *allocObj = CallGuestObject(targetCls, "alloc");
    void *inst = allocObj ? CallGuestObject(allocObj, "init") : nullptr;
    if (inst) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWidgetExt",
            "Materialized real SiriKit INIntent subclass '%{public}s' -> %{public}p", idCStr, inst);
        return inst;
    }
    return rawIntent;
}

static void *HookCHSIntentRefIntent(void *self, void *sel)
{
    GuestX18Guard guard;
    using Fn = void *(*)(void *, void *);
    void *raw = gOrigCHSIntentRefIntent ? reinterpret_cast<Fn>(gOrigCHSIntentRefIntent)(self, sel) : nullptr;
    GuestSceneCalls calls;
    return ResolveSiriKitIntentInAppex(calls, raw);
}

static void *HookCHSIntentRefTypedIntent(void *self, void *sel)
{
    GuestX18Guard guard;
    using Fn = void *(*)(void *, void *);
    void *raw = gOrigCHSIntentRefTypedIntent ? reinterpret_cast<Fn>(gOrigCHSIntentRefTypedIntent)(self, sel) : nullptr;
    GuestSceneCalls calls;
    return ResolveSiriKitIntentInAppex(calls, raw);
}

static void *HookCHSWidgetIntent(void *self, void *sel)
{
    GuestX18Guard guard;
    using Fn = void *(*)(void *, void *);
    void *raw = gOrigCHSWidgetIntent ? reinterpret_cast<Fn>(gOrigCHSWidgetIntent)(self, sel) : nullptr;
    GuestSceneCalls calls;
    return ResolveSiriKitIntentInAppex(calls, raw);
}

static void InstallWidgetExtSiriKitIntentBridge(GuestSceneCalls &calls)
{
    using GetMethod = void *(*)(void *, void *);
    using SetImplementation = void *(*)(void *, void *);
    const auto getMethod = reinterpret_cast<GetMethod>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto setImplementation = reinterpret_cast<SetImplementation>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!getMethod || !setImplementation) return;

    if (void *refCls = calls.getClass("CHSIntentReference")) {
        if (void *m = getMethod(refCls, calls.selector("intent"))) {
            SyncCurrentGuestX18();
            void *prev = setImplementation(m, reinterpret_cast<void *>(HookCHSIntentRefIntent));
            if (prev && prev != reinterpret_cast<void *>(HookCHSIntentRefIntent)) gOrigCHSIntentRefIntent = prev;
        }
        if (void *m = getMethod(refCls, calls.selector("_typedIntent"))) {
            SyncCurrentGuestX18();
            void *prev = setImplementation(m, reinterpret_cast<void *>(HookCHSIntentRefTypedIntent));
            if (prev && prev != reinterpret_cast<void *>(HookCHSIntentRefTypedIntent)) gOrigCHSIntentRefTypedIntent = prev;
        }
    }
    if (void *wCls = calls.getClass("CHSWidget")) {
        if (void *m = getMethod(wCls, calls.selector("intent"))) {
            SyncCurrentGuestX18();
            void *prev = setImplementation(m, reinterpret_cast<void *>(HookCHSWidgetIntent));
            if (prev && prev != reinterpret_cast<void *>(HookCHSWidgetIntent)) gOrigCHSWidgetIntent = prev;
        }
    }
}

void GuestWidgetExtensionStartMachListener(void *selfObj, void *sel)
{
    (void)sel;
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    // Install App Group container fallback + headless Kit bridges (CoreLocation /
    // WeatherDaemon TeaSettings, DNS, NSURLSession -> Open-Meteo WeatherKit bridge,
    // Security) BEFORE @main so WeatherWidget.appex and other extensions get
    // valid group containers and live data.
    {
        GuestSceneCalls preCalls;
        InstallGuestAppGroupContainerFallback(preCalls);
        EnsureHeadlessWidgetKitBridgesInstalled(preCalls);
    }
    // Apple WidgetKit .appex binaries have LC_MAIN pointing to _NSExtensionMain
    // while their Swift `@main WidgetBundle.main()` lives at exported `_main`.
    // Invoke `_main` once BEFORE starting NSXPCListener so the extension's real
    // WidgetBundle registers itself with WidgetKit (otherwise WidgetExtensionXPCServer
    // traps at WidgetKit+0x49904 when serving getAllCurrentDescriptorsWithCompletion:).
    if (!session.widgetExtMainCalled.exchange(true, std::memory_order_acq_rel)) {
        using DlsymFn = void *(*)(void *, const char *);
        if (const auto dlsymFn = reinterpret_cast<DlsymFn>(HmGuestObjcRuntimeSymbol("_dlsym"))) {
            void *rtldMainOnly = reinterpret_cast<void *>(static_cast<intptr_t>(-5));
            SyncCurrentGuestX18();
            void *mainSym = dlsymFn(rtldMainOnly, "main");
            if (!mainSym) {
                void *rtldDefault = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
                SyncCurrentGuestX18();
                mainSym = dlsymFn(rtldDefault, "main");
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWidgetExt",
                "Invoking .appex Swift @main=%{public}p before NSXPCListener (self=%{public}p)",
                mainSym, selfObj);
            if (mainSym) {
                using ExtMainFn = int (*)(int, char **);
                static char arg0[] = "WidgetExtension";
                char *argv[2] = { arg0, nullptr };
                auto *previousProbe = activeProbe;
                const bool previousInspecting = inspectingUiSnapshot;
                const bool wasGateHeld = guestGateHeld;
                sigjmp_buf extMainJump;
                if (sigsetjmp(extMainJump, 1) == 0) {
                    activeProbe = &extMainJump;
                    inspectingUiSnapshot = true;
                    SyncCurrentGuestX18();
                    const int rc = reinterpret_cast<ExtMainFn>(mainSym)(1, argv);
                    activeProbe = previousProbe;
                    inspectingUiSnapshot = previousInspecting;
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWidgetExt",
                        ".appex Swift @main returned rc=%{public}d", rc);
                } else {
                    // WidgetBundle.main() registered the extension's real Swift
                    // WidgetBundle into WidgetKit and then trapped when handing
                    // off to ExtensionFoundation._EXRunningExtension.sharedInstance
                    // (no LaunchServices EXExtensionPoint). Recover cleanly and
                    // start our VPM NSXPCListener with the WidgetBundle live!
                    activeProbe = previousProbe;
                    inspectingUiSnapshot = previousInspecting;
                    caughtSignal = 0;
                    unsupportedDarwinCall = false;
                    if (wasGateHeld) GuestWaitEnter();
                    SyncCurrentGuestX18();
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWidgetExt",
                        ".appex Swift @main registered WidgetBundle and yielded at ExtensionFoundation (sig=%{public}d)",
                        uiSnapshot.signal);
                }
            }
        }
    }
    if (session.widgetExtListenerStarted.exchange(true, std::memory_order_acq_rel)) {
        return;
    }
    GuestSceneCalls calls;
    EnsureHeadlessWidgetKitBridgesInstalled(calls);
    InstallWidgetExtSiriKitIntentBridge(calls);
    void *nsBundleCls = calls.getClass("NSBundle");
    void *mainBundle = nsBundleCls ? CallGuestObject(nsBundleCls, "mainBundle") : nullptr;
    void *bundleIdObj = mainBundle ? CallGuestObject(mainBundle, "bundleIdentifier") : nullptr;
    const char *bidCStr = bundleIdObj
        ? reinterpret_cast<const char *>(CallGuestObject(bundleIdObj, "UTF8String"))
        : nullptr;
    if (!bidCStr || !bidCStr[0]) {
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosWidgetExt",
            "Missing mainBundle bundleIdentifier in headless .appex");
        return;
    }
    const std::string svcNameStr = std::string("com.harmonios.widgetkit.") + bidCStr;

    void *nsStrCls = calls.getClass("NSString");
    void *svcNameObj = nsStrCls
        ? CallGuestObject(nsStrCls, "stringWithUTF8String:", const_cast<char *>(svcNameStr.c_str()))
        : nullptr;

    // Retain runner (if it implements shouldAcceptXPCConnection:) and create
    // Apple's real WidgetKit.WidgetExtensionXPCServer.
    if (selfObj) {
        CallGuestObject(selfObj, "retain");
        session.widgetExtRunnerObj.store(reinterpret_cast<uint64_t>(selfObj), std::memory_order_release);
    }
    void *wkServerCls = calls.getClass("_TtC9WidgetKit24WidgetExtensionXPCServer");
    if (!wkServerCls) {
        using DlopenFn = void *(*)(const char *, int);
        if (const auto dlopenFn = reinterpret_cast<DlopenFn>(HmGuestObjcRuntimeSymbol("_dlopen"))) {
            SyncCurrentGuestX18();
            dlopenFn("/System/Library/Frameworks/WidgetKit.framework/WidgetKit", 1);
            wkServerCls = calls.getClass("_TtC9WidgetKit24WidgetExtensionXPCServer");
        }
    }
    void *wkServer = nullptr;
    if (wkServerCls) {
        void *allocd = CallGuestObject(wkServerCls, "alloc");
        wkServer = allocd ? CallGuestObject(allocd, "init") : nullptr;
        if (wkServer) {
            session.widgetExtServerObj.store(reinterpret_cast<uint64_t>(wkServer), std::memory_order_release);
        }
    }

    // Dynamically register a clean NSXPCListenerDelegate class in this virtual process.
    void *delegateCls = calls.getClass("HMWidgetExtXpcListenerDelegate");
    if (!delegateCls) {
        using AllocPair = void *(*)(void *, const char *, size_t);
        using AddMethod = bool (*)(void *, void *, void *, const char *);
        using RegPair = void (*)(void *);
        const auto allocPair = reinterpret_cast<AllocPair>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
        const auto addMethod = reinterpret_cast<AddMethod>(GuestObjcRuntimeSymbol("_class_addMethod"));
        const auto regPair = reinterpret_cast<RegPair>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
        void *nsObjCls = calls.getClass("NSObject");
        if (allocPair && addMethod && regPair && nsObjCls) {
            delegateCls = allocPair(nsObjCls, "HMWidgetExtXpcListenerDelegate", 0);
            if (delegateCls) {
                addMethod(delegateCls, calls.selector("listener:shouldAcceptNewConnection:"),
                    reinterpret_cast<void *>(GuestWidgetExtListenerShouldAccept), "B@:@@");
                regPair(delegateCls);
            }
        }
    }
    void *delegate = delegateCls ? CallGuestObject(CallGuestObject(delegateCls, "alloc"), "init") : nullptr;
    void *listenerCls = calls.getClass("NSXPCListener");
    void *listener = (listenerCls && svcNameObj)
        ? CallGuestObject(CallGuestObject(listenerCls, "alloc"), "initWithMachServiceName:", svcNameObj)
        : nullptr;
    if (!listener || !delegate) {
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosWidgetExt",
            "Failed to create NSXPCListener for %{public}s (listener=%{public}p delegate=%{public}p)",
            svcNameStr.c_str(), listener, delegate);
        return;
    }
    // Attach a dedicated dispatch_workloop so libxpc registers the listener's
    // Mach receive port via kevent_id (workloop EVFILT_MACHPORT) just like
    // system daemons (druid, containermanagerd).
    using DlsymFn = void *(*)(void *, const char *);
    const auto dlsymFn = reinterpret_cast<DlsymFn>(HmGuestObjcRuntimeSymbol("_dlsym"));
    void *globalHandle = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
    if (dlsymFn) {
        SyncCurrentGuestX18();
        using CreateWorkloopFn = void *(*)(const char *);
        using SetTargetQueueFn = void (*)(void *, void *);
        const auto createWorkloop = reinterpret_cast<CreateWorkloopFn>(
            dlsymFn(globalHandle, "dispatch_workloop_create"));
        const auto setTargetQueue = reinterpret_cast<SetTargetQueueFn>(
            dlsymFn(globalHandle, "xpc_connection_set_target_queue"));
        if (createWorkloop) {
            SyncCurrentGuestX18();
            if (void *wl = createWorkloop("com.harmonios.widgetkit.wl")) {
                CallGuestObject(listener, "_setQueue:", wl);
                if (setTargetQueue) {
                    if (void *xpcConnPre = CallGuestObject(listener, "_xpcConnection")) {
                        SyncCurrentGuestX18();
                        setTargetQueue(xpcConnPre, wl);
                    }
                }
            }
        }
    }
    CallGuestObject(listener, "setDelegate:", delegate);
    session.widgetExtDelegateObj.store(reinterpret_cast<uint64_t>(delegate), std::memory_order_release);
    session.widgetExtListenerObj.store(reinterpret_cast<uint64_t>(listener), std::memory_order_release);
    CallGuestObject(listener, "resume");

    void *xpcConn = CallGuestObject(listener, "_xpcConnection");
    void *curDelegate = CallGuestObject(listener, "delegate");
    void *curQueue = CallGuestObject(listener, "_queue");
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWidgetExt",
        "WidgetKit extension checked in service=%{public}s server=%{public}p runner=%{public}p listener=%{public}p xpc=%{public}p del=%{public}p q=%{public}p",
        svcNameStr.c_str(), wkServer, selfObj, listener, xpcConn, curDelegate, curQueue);

    // Attach a keepalive NSMachPort to NSRunLoop so CFRunLoopRunInMode blocks
    // cleanly in mach_msg2 (zero CPU spin) while servicing main-queue GCD blocks.
    if (void *rlCls = calls.getClass("NSRunLoop")) {
        if (void *rl = CallGuestObject(rlCls, "currentRunLoop")) {
            if (void *portCls = calls.getClass("NSMachPort")) {
                if (void *keepAlivePort = CallGuestObject(portCls, "port")) {
                    void *modeStr = nsStrCls
                        ? CallGuestObject(nsStrCls, "stringWithUTF8String:", const_cast<char *>("kCFRunLoopDefaultMode"))
                        : nullptr;
                    if (modeStr) {
                        CallGuestObject(rl, "addPort:forMode:", keepAlivePort, modeStr);
                    }
                }
            }
        }
    }

    // Park the extension main thread in CoreFoundation RunLoop so XPC dispatch
    // queues serve getAllCurrentDescriptors / getPlaceholders / getTimelines.
    if (dlsymFn) {
        SyncCurrentGuestX18();
        void *modeSym = dlsymFn(globalHandle, "kCFRunLoopDefaultMode");
        void *defaultMode = modeSym ? *reinterpret_cast<void **>(modeSym) : nullptr;
        const auto runMode = reinterpret_cast<int (*)(void *, double, bool)>(
            dlsymFn(globalHandle, "CFRunLoopRunInMode"));
        if (runMode && defaultMode) {
            while (!session.stopRequested.load(std::memory_order_acquire)) {
                SyncCurrentGuestX18();
                runMode(defaultMode, 0.5, false);
            }
            return;
        }
    }
    void *rlCls = calls.getClass("NSRunLoop");
    void *rl = rlCls ? CallGuestObject(rlCls, "currentRunLoop") : nullptr;
    if (rl) CallGuestObject(rl, "run");
}

void InstallGuestWidgetExtensionBootstrap(GuestSceneCalls &calls)
{
    auto &session = CurrentSession();
    if (!session.isWidgetExtension.load(std::memory_order_acquire)) return;
    using DlopenFn = void *(*)(const char *, int);
    if (const auto dlopenFn = reinterpret_cast<DlopenFn>(HmGuestObjcRuntimeSymbol("_dlopen"))) {
        SyncCurrentGuestX18();
        dlopenFn("/System/Library/Frameworks/ExtensionFoundation.framework/ExtensionFoundation", 1);
        dlopenFn("/System/Library/Frameworks/WidgetKit.framework/WidgetKit", 1);
    }
    using GetMethod = void *(*)(void *, void *);
    using SetImplementation = void *(*)(void *, void *);
    const auto getMethod = reinterpret_cast<GetMethod>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto setImplementation = reinterpret_cast<SetImplementation>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!getMethod || !setImplementation) return;

    int hooked = 0;
    const char *runningClasses[] = {
        "_TtC19ExtensionFoundation32_EXRunningLibXPCServiceExtension",
        "_TtC19ExtensionFoundation19_EXRunningExtension",
    };
    for (const char *clsName : runningClasses) {
        void *cls = calls.getClass(clsName);
        if (!cls) continue;
        if (void *m = getMethod(cls, calls.selector("resume"))) {
            SyncCurrentGuestX18();
            setImplementation(m, reinterpret_cast<void *>(GuestWidgetExtensionStartMachListener));
            ++hooked;
        }
    }
    if (void *pkCls = calls.getClass("EXPKService")) {
        if (void *m = getMethod(pkCls, calls.selector("run"))) {
            SyncCurrentGuestX18();
            setImplementation(m, reinterpret_cast<void *>(GuestWidgetExtensionStartMachListener));
            ++hooked;
        }
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWidgetExt",
        "Installed generic .appex VPM XPC bootstrap hooks (count=%{public}d)", hooked);
}

void InstallGuestEarlyRuntimeHooks()
{
    auto &session = CurrentSession();
    if (session.earlyRuntimeHooksInstalled.exchange(true, std::memory_order_acq_rel)) return;
    GuestSceneCalls calls;
    InstallGuestAppGroupContainerFallback(calls);
    InstallGuestDisplayConfigurationFallback(calls);
    if (session.isWidgetExtension.load(std::memory_order_acquire)) {
        InstallGuestWidgetExtensionBootstrap(calls);
        CacheGuestStubSelectors(calls);
        InstallExceptionObserver();
        return;
    }
    InstallGuestPropertyAnimatorGuard(calls);
    InstallGuestBackgroundSessionFallback(calls);
    InstallGuestByteCountFormatterFallback(calls);
    InstallGuestDateFormatterFallback(calls);
    EnsureKitBridgesInstalled(calls);
    CacheGuestStubSelectors(calls);
    InstallExceptionObserver();
}

void CacheGuestStubSelectors(GuestSceneCalls &calls)
{
    auto &session = CurrentSession();
    uint64_t msgSend = hm_pac_strip_instruction(GuestObjcRuntimeSymbol("_objc_msgSend"));
    if (!msgSend) {
        using Dlsym = void *(*)(void *, const char *);
        if (const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"))) {
            SyncCurrentGuestX18();
            void *sym = dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "objc_msgSend");
            msgSend = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(sym));
        }
    }
    if (msgSend) session.cachedObjcMsgSend.store(msgSend, std::memory_order_release);
    session.cachedSelValueWithBytesObjCType.store(
        reinterpret_cast<uint64_t>(calls.selector("initWithBytes:objCType:")), std::memory_order_release);
    session.cachedSelObjCType.store(
        reinterpret_cast<uint64_t>(calls.selector("objCType")), std::memory_order_release);
    session.cachedSelGetValueSize.store(
        reinterpret_cast<uint64_t>(calls.selector("getValue:size:")), std::memory_order_release);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Cached subCache33 stub symbols msgSend=0x%{public}llx sel1=0x%{public}llx sel2=0x%{public}llx sel3=0x%{public}llx",
        (unsigned long long)msgSend,
        (unsigned long long)session.cachedSelValueWithBytesObjCType.load(std::memory_order_relaxed),
        (unsigned long long)session.cachedSelObjCType.load(std::memory_order_relaxed),
        (unsigned long long)session.cachedSelGetValueSize.load(std::memory_order_relaxed));
}

struct SceneSettingsBlock {
    void *isa;
    uint32_t flags, reserved;
    void (*invoke)(SceneSettingsBlock *, void *, void *);
    WorkspaceBlockDescriptor *descriptor;
    int32_t value;
};

static void SetGuestVisibility(SceneSettingsBlock *block, void *settings, void *)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    using SetBool = void (*)(void *, void *, bool);
    auto set = [&](const char *name, bool value) {
        if (auto imp = calls.lookup(settings, name))
            reinterpret_cast<SetBool>(imp)(settings, calls.selector(name), value);
    };
    set("setForeground:", block->value != 0);
    set("setOccluded:", block->value == 0);
}

static void SetGuestInterfaceStyle(SceneSettingsBlock *block, void *settings, void *)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    constexpr auto name = "setUserInterfaceStyle:";
    if (auto setter = calls.lookup(settings, name)) {
        using Setter = void (*)(void *, void *, int64_t);
        reinterpret_cast<Setter>(setter)(settings, calls.selector(name), block->value);
    }
}

static void *UpdateGuestSceneSettings(GuestSceneCalls &calls, void *scene, int32_t value,
    void (*update)(SceneSettingsBlock *, void *, void *))
{
    using Dlsym = void *(*)(void *, const char *);
    const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
    if (!dlsym || !calls.lookup(scene, "updateSettings:")) return nullptr;
    void *isa = dlsym(reinterpret_cast<void *>(intptr_t(-2)), "_NSConcreteStackBlock");
    if (!isa) return nullptr;
    WorkspaceBlockDescriptor descriptor {0, sizeof(SceneSettingsBlock)};
    SceneSettingsBlock block {isa, 0, 0, update, &descriptor, value};
    calls.callObjects(scene, "updateSettings:", &block);
    return calls.callObject(scene, "settings");
}

bool PublishGuestInterfaceStyle(GuestSceneCalls &calls, void *scene, int32_t style)
{
    void *settings = UpdateGuestSceneSettings(calls, scene, style, SetGuestInterfaceStyle);
    const auto readback = calls.callCount(settings, "userInterfaceStyle");
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Guest scene appearance: guest=%{public}llu requested=%{public}d readback=%{public}lu",
        (unsigned long long)CurrentSession().logicalPid, style, readback);
    return calls.lookup(settings, "userInterfaceStyle") && readback == static_cast<unsigned long>(style);
}

struct SceneSafeAreaBlock {
    void *isa;
    uint32_t flags, reserved;
    void (*invoke)(SceneSafeAreaBlock *, void *, void *);
    WorkspaceBlockDescriptor *descriptor;
    double top, left, bottom, right;
    double width, height;
};

static void SetGuestSafeAreaSettings(SceneSafeAreaBlock *block, void *settings, void *)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    using SetEdges = void (*)(void *, void *, double, double, double, double);
    using SetRect = void (*)(void *, void *, double, double, double, double);
    using SetInt = void (*)(void *, void *, int64_t);
    if (block->width > 0 && block->height > 0) {
        if (auto imp = calls.lookup(settings, "setFrame:")) {
            reinterpret_cast<SetRect>(imp)(settings, calls.selector("setFrame:"),
                0.0, 0.0, block->width, block->height);
        }
    }
    if (auto imp = calls.lookup(settings, "setInterfaceOrientation:")) {
        reinterpret_cast<SetInt>(imp)(settings, calls.selector("setInterfaceOrientation:"), 1);
    }
    if (auto imp = calls.lookup(settings, "setSafeAreaInsetsPortrait:")) {
        reinterpret_cast<SetEdges>(imp)(settings, calls.selector("setSafeAreaInsetsPortrait:"),
            block->top, block->left, block->bottom, block->right);
    }
    if (auto imp = calls.lookup(settings, "setPeripheryInsets:")) {
        reinterpret_cast<SetEdges>(imp)(settings, calls.selector("setPeripheryInsets:"),
            block->top, block->left, block->bottom, block->right);
    }
    if (block->top > 0 && block->width > 0) {
        if (auto imp = calls.lookup(settings, "setStatusBarAvoidanceFrame:")) {
            reinterpret_cast<SetRect>(imp)(settings, calls.selector("setStatusBarAvoidanceFrame:"),
                0.0, 0.0, block->width, block->top);
        }
    }
}

bool PublishGuestSafeArea(GuestSceneCalls &calls, void *scene, double top, double left, double bottom, double right,
    double logicalWidth, double logicalHeight)
{
    using Dlsym = void *(*)(void *, const char *);
    const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
    if (!dlsym || !calls.lookup(scene, "updateSettings:")) return false;
    void *isa = dlsym(reinterpret_cast<void *>(intptr_t(-2)), "_NSConcreteStackBlock");
    if (!isa) return false;
    WorkspaceBlockDescriptor descriptor {0, sizeof(SceneSafeAreaBlock)};
    SceneSafeAreaBlock block {isa, 0, 0, SetGuestSafeAreaSettings, &descriptor, top, left, bottom, right, logicalWidth, logicalHeight};
    calls.callObjects(scene, "updateSettings:", &block);
    void *settings = calls.callObject(scene, "settings");
    struct Edges { double top, left, bottom, right; };
    Edges readback {};
    if (settings && calls.lookup(settings, "safeAreaInsetsPortrait")) {
        using GetEdges = Edges (*)(void *, void *);
        readback = reinterpret_cast<GetEdges>(calls.lookup(settings, "safeAreaInsetsPortrait"))(
            settings, calls.selector("safeAreaInsetsPortrait"));
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Guest scene safeArea: guest=%{public}llu requested=(%{public}.1f,%{public}.1f,%{public}.1f,%{public}.1f) size=(%{public}.1f,%{public}.1f) readback=(%{public}.1f,%{public}.1f,%{public}.1f,%{public}.1f)",
        (unsigned long long)CurrentSession().logicalPid, top, left, bottom, right, logicalWidth, logicalHeight,
        readback.top, readback.left, readback.bottom, readback.right);
    return readback.top > 0 || readback.bottom > 0 || (top == 0 && bottom == 0);
}

bool PublishGuestVisibility(GuestSceneCalls &calls, void *scene, bool visible)
{
    if (void *cur = calls.callObject(scene, "settings")) {
        if (calls.lookup(cur, "isForeground") && bool(calls.callCount(cur, "isForeground")) == visible) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Guest scene visibility already matches: guest=%{public}llu visible=%{public}d",
                (unsigned long long)CurrentSession().logicalPid, visible ? 1 : 0);
            return true;
        }
    }
    void *settings = UpdateGuestSceneSettings(calls, scene, visible, SetGuestVisibility);
    if (!settings) return false;
    const auto foreground = calls.callCount(settings, "isForeground");
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Guest scene visibility: guest=%{public}llu requested=%{public}d foreground=%{public}lu",
        (unsigned long long)CurrentSession().logicalPid, visible, foreground);
    return calls.lookup(settings, "isForeground") && bool(foreground) == visible;
}

bool IsLocalHidClient(void *token)
{
    if (!token) return false;
    using ObjectClass = void *(*)(void *);
    using Selector = void *(*)(const char *);
    using GetImp = void *(*)(void *, void *);
    const auto objectClass = reinterpret_cast<ObjectClass>(GuestObjcRuntimeSymbol("_object_getClass"));
    const auto selector = reinterpret_cast<Selector>(GuestObjcRuntimeSymbol("_sel_registerName"))("pid");
    const auto imp = reinterpret_cast<GetImp>(GuestObjcRuntimeSymbol("_class_getMethodImplementation"))(objectClass(token), selector);
    using Pid = int32_t (*)(void *, void *);
    return imp && reinterpret_cast<Pid>(hm_pac_strip_instruction(reinterpret_cast<uint64_t>(imp)))(token, selector) == static_cast<int32_t>(CurrentSession().logicalPid ? CurrentSession().logicalPid : getpid());
}
void *AppleHidManagerForClient(void *, void *, void *token)
{
    return IsLocalHidClient(token) ? reinterpret_cast<void *>(CurrentSession().appleHidDeliveryManager.load(std::memory_order_acquire)) : nullptr;
}
void *AppleHidObserverForClient(void *, void *, void *token)
{
    if (!IsLocalHidClient(token)) return nullptr;
    auto *manager = reinterpret_cast<void *>(CurrentSession().appleHidDeliveryManager.load(std::memory_order_acquire));
    return CallGuestObject(manager,"observerService");
}

// UIKit asks for backboardd's fixed Mach name. Our two services live in a
// guest-owned ManualSession domain, so resolve these names to the real local
// listener endpoints while leaving Apple's client/serialization code intact.
static void *LocalHidEndpoint(void *self, void *cmd, void *mach, void *service, void *instance)
{
    GuestSceneCalls calls;
    const auto *machName = static_cast<const char *>(calls.callObject(mach,"UTF8String"));
    const auto *serviceName = static_cast<const char *>(calls.callObject(service,"UTF8String"));
    auto &session = CurrentSession();
    if (machName && !std::strcmp(machName, "com.apple.frontboard.systemappservices") &&
        !session.fullSimulatorProcess.load(std::memory_order_acquire) &&
        !hm_vpm_simulator_active()) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "[TUNE] standalone_fb_endpoint_blocked service=%{public}s",
            serviceName ? serviceName : "<null>");
        return nullptr;
    }
    if (machName && serviceName && !std::strcmp(machName,"com.apple.backboard.hid-services.xpc") && !instance) {
        void *server = nullptr;
        if (!std::strcmp(serviceName,"BKHIDEventDeliveryManager"))
            server = reinterpret_cast<void *>(session.appleHidManagerServer.load(std::memory_order_acquire));
        else if (!std::strcmp(serviceName,"BKHIDEventDeliveryObserver"))
            server = reinterpret_cast<void *>(session.appleHidObserverServer.load(std::memory_order_acquire));
        if (server) {
            auto key = [&](const char *name) { return calls.callObjects(calls.getClass("NSString"),"stringWithUTF8String:",const_cast<char *>(name)); };
            void *domainServer = calls.lookup(server,"domainServiceServer") ? calls.callObject(server,"domainServiceServer") : calls.callObjects(server,"valueForKey:",key("server"));
            void *listener = calls.callObjects(domainServer,"valueForKey:",key("connectionListener"));
            void *endpoint = calls.callObject(listener,"endpoint");
            OH_LOG_Print(LOG_APP,LOG_INFO,0x484d,"HarmoniosScene",
                "Apple HID local endpoint: service=%{public}s server=%{public}p listener=%{public}p endpoint=%{public}p",serviceName,server,listener,endpoint);
            if (endpoint) return endpoint;
        }
    }
    const auto original = session.appleHidOriginalEndpointImp.load(std::memory_order_acquire);
    using Endpoint = void *(*)(void *,void *,void *,void *,void *);
    return original ? reinterpret_cast<Endpoint>(hm_pac_sign_pointer(hm_pac_strip_instruction(original),0,0))(self,cmd,mach,service,instance) : nullptr;
}

void *CreateAppleHidDeliveryManager(GuestSceneCalls &calls)
{
    auto &session = CurrentSession();
    if (auto existing = session.appleHidDeliveryManager.load(std::memory_order_acquire))
        return reinterpret_cast<void *>(existing);
    if (!session.appleHidDomainRegistration.load(std::memory_order_acquire)) {
        // The host application is not backboardd. Declare only the two local
        // services implemented below, using BoardServices' own domain parser
        // and registration lifetime. Never alter the guest's Info.plist.
        // Dynamic domains use BoardServices' in-process registration rather
        // than claiming backboardd's fixed system Mach service name.
        static constexpr char domains[] = R"({"BKSHIDServices":{"Start":"ManualSession","Services":{"BKHIDEventDeliveryManager":{},"BKHIDEventDeliveryObserver":{}}}})";
        void *text=calls.callObjects(calls.getClass("NSString"),"stringWithUTF8String:",const_cast<char *>(domains));
        void *data=calls.callObjects(text,"dataUsingEncoding:",reinterpret_cast<void *>(4));
        void *plist=calls.callObjects(calls.getClass("NSJSONSerialization"),"JSONObjectWithData:options:error:",data);
        void *registration=calls.callObjects(calls.getClass("BSServicesConfiguration"),"registerDynamicDomainsFromPlist:",plist);
        void *configuration=calls.callObject(registration,"configuration");
        void *identifier=calls.callObjects(calls.getClass("NSString"),"stringWithUTF8String:",const_cast<char *>("BKSHIDServices"));
        void *domain=calls.callObjects(configuration,"domainForIdentifier:",identifier);
        OH_LOG_Print(LOG_APP,LOG_INFO,0x484d,"HarmoniosScene",
            "Apple HID local domain: registration=%{public}p configuration=%{public}p domain=%{public}p",registration,configuration,domain);
        if(!registration || !domain) {
            calls.callObject(registration,"invalidate");
            return nullptr;
        }
        calls.callObject(registration,"retain");
        session.appleHidDomainRegistration.store(reinterpret_cast<uint64_t>(registration),std::memory_order_release);
        void *activation=calls.callObjects(calls.getClass("BSServicesConfiguration"),"activateManualDomain:",identifier);
        if(!activation) {
            calls.callObject(registration,"invalidate");
            calls.callObject(registration,"release");
            session.appleHidDomainRegistration.store(0,std::memory_order_release);
            return nullptr;
        }
        calls.callObject(activation,"retain");
        session.appleHidDomainActivation.store(reinterpret_cast<uint64_t>(activation),std::memory_order_release);
    }
    // This cache explicitly traps in BKHIDEventDeliveryManager's default init.
    // Use Apple's observer server/service and its designated manager initializer;
    // do not skip that assertion and later poison the client singleton lock.
    using AllocateClass = void *(*)(void *, const char *, size_t);
    using RegisterClass = void (*)(void *);
    using AddMethod = bool (*)(void *, void *, void *, const char *);
    void *providerClass = calls.getClass("HarmoniosHIDLocalClientProvider");
    if (!providerClass) {
        providerClass = reinterpret_cast<AllocateClass>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"))(
            calls.getClass("NSObject"),"HarmoniosHIDLocalClientProvider",0);
        const auto add = reinterpret_cast<AddMethod>(GuestObjcRuntimeSymbol("_class_addMethod"));
        if (!providerClass || !add(providerClass,calls.selector("deliveryManagerForAuditToken:"),
                reinterpret_cast<void *>(AppleHidManagerForClient),"@24@0:8@16") ||
            !add(providerClass,calls.selector("permittedRuleChangeMaskForAuditToken:"),
                reinterpret_cast<void *>(AppleHidPermittedRules),"Q24@0:8@16") ||
            !add(providerClass,calls.selector("deliveryObserverServiceForAuditToken:"),
                reinterpret_cast<void *>(AppleHidObserverForClient),"@24@0:8@16")) return nullptr;
        reinterpret_cast<RegisterClass>(GuestObjcRuntimeSymbol("_objc_registerClassPair"))(providerClass);
    }
    void *provider = calls.callObject(calls.callObject(providerClass,"alloc"),"init");
    void *server = calls.callObjects(calls.callObject(calls.getClass("BKHIDEventDeliveryObserverServer"),"alloc"),
        "initWithDeliveryObserverServiceProvider:",provider);
    void *observer = server ? calls.callObjects(calls.callObject(calls.getClass("BKHIDEventDeliveryObserverService"),"alloc"),
        "initWithServer:",server) : nullptr;
    void *manager = observer ? calls.callObjects(calls.callObject(calls.getClass("BKHIDEventDeliveryManager"),"alloc"),
        "initWithObserverService:",observer) : nullptr;
    OH_LOG_Print(LOG_APP,LOG_INFO,0x484d,"HarmoniosScene",
        "Apple HID designated init: provider=%{public}p observerServer=%{public}p observer=%{public}p manager=%{public}p",
        provider,server,observer,manager);
    if (!manager) return nullptr;
    // The provider is weakly referenced by Apple's incoming handler. Keep all
    // published endpoints with their guest owner, not in a process-wide slot.
    session.appleHidObserverProvider.store(reinterpret_cast<uint64_t>(provider),std::memory_order_release);
    session.appleHidObserverServer.store(reinterpret_cast<uint64_t>(server),std::memory_order_release);
    session.appleHidDeliveryManager.store(reinterpret_cast<uint64_t>(manager),std::memory_order_release);
    calls.callObject(server,"activate");
    if (!session.appleHidOriginalEndpointImp.load(std::memory_order_acquire)) {
        using GetMethod = void *(*)(void *,void *);
        using SetImp = void *(*)(void *,void *);
        const auto getMethod = reinterpret_cast<GetMethod>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
        const auto setImp = reinterpret_cast<SetImp>(GuestObjcRuntimeSymbol("_method_setImplementation"));
        void *method = getMethod(calls.getObjectClass(calls.getClass("BSServiceConnectionEndpoint")),calls.selector("endpointForMachName:service:instance:"));
        if (method) session.appleHidOriginalEndpointImp.store(reinterpret_cast<uint64_t>(setImp(method,reinterpret_cast<void *>(LocalHidEndpoint))),std::memory_order_release);
    }
    return manager;
}

static std::atomic<uint64_t> gStandaloneHooksSessionKey {0};
static std::atomic<void *> gStandaloneCachedInitCtx {nullptr};
static std::atomic<void *> gStandaloneCachedDisplayCtx {nullptr};
static std::atomic<void *> gStandaloneBundleIdStr {nullptr};
static std::atomic<void *> gStandaloneProcessNameStr {nullptr};
static std::atomic<void *> gStandaloneContentSizeLarge {nullptr};
static std::atomic<uint64_t> gStandaloneOrigUisDispConfig {0};
static std::atomic<uint64_t> gStandaloneOrigAppContentSize {0};
static std::atomic<uint64_t> gStandaloneOrigScreenTraits {0};
static std::atomic<uint64_t> gStandaloneOrigScreenCornerRadius {0};
static std::atomic<uint64_t> gStandaloneOrigScreenScale {0};
static std::atomic<uint64_t> gStandaloneOrigScreenNativeScale {0};
static std::atomic<uint64_t> gStandaloneOrigFallbackTraits {0};
static std::atomic<uint64_t> gStandaloneOrigRbsIdBundleId {0};
static std::atomic<uint64_t> gStandaloneOrigRbsIdJobLabel {0};
static std::atomic<uint64_t> gStandaloneOrigRbsIdShortDesc {0};
static std::atomic<uint64_t> gStandaloneOrigRbsIdDesc {0};
static std::atomic<uint64_t> gStandaloneOrigRbsIdIsApp {0};
static std::atomic<uint64_t> gStandaloneOrigRbsIdIsEmbedded {0};
static std::atomic<uint64_t> gStandaloneOrigRbsIdIsExt {0};
static std::atomic<uint64_t> gStandaloneOrigRbsIdIsXpc {0};
static std::atomic<uint64_t> gStandaloneOrigRbsIdIsDaemon {0};
static std::atomic<uint64_t> gStandaloneOrigRbsIdIsAnon {0};
static std::atomic<uint64_t> gStandaloneOrigRbsHandleIdentity {0};
static std::atomic<uint64_t> gStandaloneOrigRbsHandlePid {0};
static std::atomic<uint64_t> gStandaloneOrigRbsHandleIsValid {0};
static std::atomic<uint64_t> gStandaloneOrigRbsHandleName {0};
static std::atomic<uint64_t> gStandaloneOrigRbsHandleIsApp {0};
static std::atomic<uint64_t> gStandaloneOrigRbsHandleIsLifecycle {0};
static std::atomic<uint64_t> gStandaloneOrigRbsHandleHost {0};
static std::atomic<uint64_t> gStandaloneOrigRbsHandleAuditToken {0};
std::atomic<void *> gStandaloneGuestDladdr {nullptr};
std::atomic<void *> gStandaloneClassGetName {nullptr};

static void *ResolveStandaloneBundleIdentifier(GuestSceneCalls &calls)
{
    if (void *cached = gStandaloneBundleIdStr.load(std::memory_order_acquire)) {
        return cached;
    }
    void *bid = nullptr;
    if (void *bundleCls = calls.getClass("NSBundle")) {
        if (void *mainBundle = calls.callObject(bundleCls, "mainBundle")) {
            bid = calls.callObject(mainBundle, "bundleIdentifier");
        }
    }
    if (!bid) {
        if (void *strCls = calls.getClass("NSString")) {
            bid = calls.callObjects(strCls, "stringWithUTF8String:",
                const_cast<char *>("com.harmonios.standalone"));
        }
    }
    if (bid) {
        calls.callObject(bid, "retain");
        void *expected = nullptr;
        if (!gStandaloneBundleIdStr.compare_exchange_strong(expected, bid, std::memory_order_acq_rel)) {
            calls.callObject(bid, "release");
            bid = expected;
        }
    }
    return bid;
}

static void *ResolveStandaloneProcessName(GuestSceneCalls &calls)
{
    if (void *cached = gStandaloneProcessNameStr.load(std::memory_order_acquire)) {
        return cached;
    }
    void *name = nullptr;
    if (void *piCls = calls.getClass("NSProcessInfo")) {
        if (void *pi = calls.callObject(piCls, "processInfo")) {
            name = calls.callObject(pi, "processName");
        }
    }
    if (!name) {
        const auto &argv = CurrentSession().customArgv;
        const char *fallback = "StandaloneApp";
        if (!argv.empty() && !argv[0].empty()) {
            const char *slash = std::strrchr(argv[0].c_str(), '/');
            fallback = (slash && slash[1]) ? (slash + 1) : argv[0].c_str();
        }
        if (void *strCls = calls.getClass("NSString")) {
            name = calls.callObjects(strCls, "stringWithUTF8String:", const_cast<char *>(fallback));
        }
    }
    if (name) {
        calls.callObject(name, "retain");
        void *expected = nullptr;
        if (!gStandaloneProcessNameStr.compare_exchange_strong(expected, name, std::memory_order_acq_rel)) {
            calls.callObject(name, "release");
            name = expected;
        }
    }
    return name;
}

void *ResolveStandaloneContentSizeCategoryLarge(GuestSceneCalls &calls)
{
    if (void *cached = gStandaloneContentSizeLarge.load(std::memory_order_acquire)) {
        return cached;
    }
    void *cat = nullptr;
    using DlsymFn = void *(*)(void *, const char *);
    if (const auto dlsymFn = reinterpret_cast<DlsymFn>(HmGuestObjcRuntimeSymbol("_dlsym"))) {
        SyncCurrentGuestX18();
        if (auto **sym = reinterpret_cast<void **>(
                dlsymFn(reinterpret_cast<void *>(static_cast<intptr_t>(-2)),
                    "UIContentSizeCategoryLarge"))) {
            cat = *sym;
        }
    }
    if (!cat) {
        if (void *strCls = calls.getClass("NSString")) {
            cat = calls.callObjects(strCls, "stringWithUTF8String:",
                const_cast<char *>("UICTContentSizeCategoryL"));
        }
    }
    if (cat) {
        calls.callObject(cat, "retain");
        void *expected = nullptr;
        if (!gStandaloneContentSizeLarge.compare_exchange_strong(expected, cat, std::memory_order_acq_rel)) {
            calls.callObject(cat, "release");
            cat = expected;
        }
    }
    return cat;
}

static bool IsUnspecifiedContentSizeCategory(GuestSceneCalls &calls, void *cat)
{
    if (!cat) return true;
    if (!calls.lookup(cat, "UTF8String")) return false;
    const char *s = reinterpret_cast<const char *>(calls.callObject(cat, "UTF8String"));
    if (!s || !s[0]) return true;
    return std::strstr(s, "Unspecified") != nullptr;
}

static double StandaloneEffectiveDisplayScale()
{
    uint32_t pw = 0, ph = 0;
    (void)hm_harmony_surface_get_geometry(&pw, &ph);
    auto &session = CurrentSession();
    return ResolveGuestDisplayScale(
        activeProcess ? activeProcess : session.g_activeProcess, pw, 3.0);
}

void *BuildCompleteStandaloneTraitCollection(GuestSceneCalls &calls, void *baseTraits)
{
    static thread_local bool inBuild = false;
    if (inBuild) return baseTraits;
    void *tcCls = calls.getClass("UITraitCollection");
    if (!tcCls) return baseTraits;

    auto readInt = [&](void *obj, const char *selName, int64_t defVal) -> int64_t {
        if (!obj) return defVal;
        void *imp = calls.lookup(obj, selName);
        if (!imp) return defVal;
        SyncCurrentGuestX18();
        return reinterpret_cast<int64_t (*)(void *, void *)>(imp)(obj, calls.selector(selName));
    };
    auto readDouble = [&](void *obj, const char *selName, double defVal) -> double {
        if (!obj) return defVal;
        void *imp = calls.lookup(obj, selName);
        if (!imp) return defVal;
        SyncCurrentGuestX18();
        return reinterpret_cast<double (*)(void *, void *)>(imp)(obj, calls.selector(selName));
    };

    if (baseTraits) {
        const int64_t idiom = readInt(baseTraits, "userInterfaceIdiom", -1);
        const int64_t style = readInt(baseTraits, "userInterfaceStyle", 0);
        const double scale = readDouble(baseTraits, "displayScale", 0.0);
        const int64_t gamut = readInt(baseTraits, "displayGamut", -1);
        const int64_t hSize = readInt(baseTraits, "horizontalSizeClass", 0);
        const int64_t vSize = readInt(baseTraits, "verticalSizeClass", 0);
        const int64_t level = readInt(baseTraits, "userInterfaceLevel", -1);
        const int64_t contrast = readInt(baseTraits, "accessibilityContrast", -1);
        const int64_t legibility = readInt(baseTraits, "legibilityWeight", -1);
        const int64_t activeApp = readInt(baseTraits, "activeAppearance", -1);
        void *cat = calls.lookup(baseTraits, "preferredContentSizeCategory")
            ? calls.callObject(baseTraits, "preferredContentSizeCategory")
            : nullptr;
        if (idiom >= 0 && style > 0 && std::isfinite(scale) && scale > 0.5 &&
            gamut >= 0 && hSize > 0 && vSize > 0 && level >= 0 &&
            contrast >= 0 && legibility >= 0 && activeApp >= 0 &&
            !IsUnspecifiedContentSizeCategory(calls, cat)) {
            return baseTraits;
        }
    }

    inBuild = true;
    void *result = baseTraits;
    auto &session = CurrentSession();
    const int32_t rawStyle = session.interfaceStyle.load(std::memory_order_acquire);
    const int64_t effStyle = rawStyle > 0 ? static_cast<int64_t>(rawStyle) : 1; // Light default
    const double effScale = StandaloneEffectiveDisplayScale();
    uint32_t pw = 0, ph = 0;
    const bool landscape = hm_harmony_surface_get_geometry(&pw, &ph) && pw > ph;
    const int64_t hSize = landscape ? 2 : 1; // Regular / Compact
    const int64_t vSize = landscape ? 1 : 2; // Compact / Regular

    std::vector<void *> parts;
    parts.reserve(14);
    auto addIntTrait = [&](const char *selName, int64_t val) {
        if (void *imp = calls.lookup(tcCls, selName)) {
            SyncCurrentGuestX18();
            if (void *t = reinterpret_cast<void *(*)(void *, void *, int64_t)>(imp)(
                    tcCls, calls.selector(selName), val)) {
                parts.push_back(t);
            }
        }
    };
    auto addDoubleTrait = [&](const char *selName, double val) {
        if (void *imp = calls.lookup(tcCls, selName)) {
            SyncCurrentGuestX18();
            if (void *t = reinterpret_cast<void *(*)(void *, void *, double)>(imp)(
                    tcCls, calls.selector(selName), val)) {
                parts.push_back(t);
            }
        }
    };
    addIntTrait("traitCollectionWithUserInterfaceIdiom:", 0 /* Phone */);
    addIntTrait("traitCollectionWithUserInterfaceStyle:", effStyle);
    addDoubleTrait("traitCollectionWithDisplayScale:", effScale);
    addIntTrait("traitCollectionWithDisplayGamut:", 1 /* P3 */);
    addIntTrait("traitCollectionWithHorizontalSizeClass:", hSize);
    addIntTrait("traitCollectionWithVerticalSizeClass:", vSize);
    addIntTrait("traitCollectionWithUserInterfaceLevel:", 0 /* Base */);
    addIntTrait("traitCollectionWithAccessibilityContrast:", 0 /* Normal */);
    addIntTrait("traitCollectionWithLegibilityWeight:", 0 /* Regular */);
    addIntTrait("traitCollectionWithActiveAppearance:", 1 /* Active */);
    addIntTrait("traitCollectionWithLayoutDirection:", 0 /* LTR */);
    addIntTrait("traitCollectionWithForceTouchCapability:", 1 /* Unavailable */);
    if (void *largeCat = ResolveStandaloneContentSizeCategoryLarge(calls)) {
        if (void *t = calls.callObjects(tcCls, "traitCollectionWithPreferredContentSizeCategory:", largeCat)) {
            parts.push_back(t);
        }
    }
    // Append baseTraits LAST so any explicit trait already set on baseTraits
    // overrides our defaults while all Unspecified traits inherit real iOS defaults.
    if (baseTraits) {
        parts.push_back(baseTraits);
    }
    if (!parts.empty()) {
        if (void *arrCls = calls.getClass("NSArray")) {
            if (void *arr = calls.callObjects(arrCls, "arrayWithObjects:count:",
                    parts.data(), reinterpret_cast<void *>(parts.size()))) {
                if (void *merged = calls.callObjects(tcCls, "traitCollectionWithTraitsFromCollections:", arr)) {
                    result = merged;
                }
            }
        }
    }
    inBuild = false;
    return result;
}

void UpdateStandaloneInitContextDisplay(GuestSceneCalls &calls, void *displayConfig)
{
    auto &session = CurrentSession();
    if (!displayConfig || session.fullSimulatorProcess.load(std::memory_order_acquire) ||
        hm_vpm_simulator_active()) {
        return;
    }
    if (session.cachedHostDisplayConfig.load(std::memory_order_acquire) == 0) {
        calls.callObject(displayConfig, "retain");
        uint64_t expected = 0;
        if (!session.cachedHostDisplayConfig.compare_exchange_strong(
                expected, reinterpret_cast<uint64_t>(displayConfig), std::memory_order_acq_rel)) {
            calls.callObject(displayConfig, "release");
        }
    }
    void *dispCtx = gStandaloneCachedDisplayCtx.load(std::memory_order_acquire);
    void *initCtx = gStandaloneCachedInitCtx.load(std::memory_order_acquire);
    if (dispCtx && calls.lookup(dispCtx, "setDisplayConfiguration:")) {
        sigjmp_buf updJump;
        auto *prevProbe = activeProbe;
        if (sigsetjmp(updJump, 1) == 0) {
            activeProbe = &updJump;
            calls.callObjects(dispCtx, "setDisplayConfiguration:", displayConfig);
            if (initCtx && calls.lookup(initCtx, "setDisplayContext:")) {
                calls.callObjects(initCtx, "setDisplayContext:", dispCtx);
            }
            activeProbe = prevProbe;
        } else {
            activeProbe = prevProbe;
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                "[TUNE] UpdateStandaloneInitContextDisplay faulted; keeping cached fallback");
        }
    }
}

static void *BuildStandaloneApplicationInitializationContext(GuestSceneCalls &calls)
{
    void *ctxClass = calls.getClass("UISMutableApplicationInitializationContext");
    if (!ctxClass) ctxClass = calls.getClass("UISApplicationInitializationContext");
    if (!ctxClass) return nullptr;
    void *baseCtx = calls.callObject(calls.callObject(ctxClass, "alloc"), "init");
    void *dispCtx = nullptr;
    void *devCtx = nullptr;
    void *volatile hostDisplay = nullptr;
    void *sceneToken = nullptr;
    if (baseCtx) {
        calls.callObject(baseCtx, "retain");
        // Publish baseCtx before populating display/device contexts so any
        // re-entrant lookup returns immediately without recursing into
        // _UIApplicationConfigurationLoader.
        if (!gStandaloneCachedInitCtx.load(std::memory_order_acquire)) {
            gStandaloneCachedInitCtx.store(baseCtx, std::memory_order_release);
        }

        // Never call +[UISDisplayContext defaultContext], +[UISDeviceContext defaultContext],
        // or +[FBSSceneIdentityToken tokenWithStringRepresentation:] here (they assert/SIGTRAP
        // in standalone mode without backboardd/FrontBoard). Allocate mutable contexts directly
        // and populate only selectors verified via calls.lookup(...).
        if (void *mutDispCls = calls.getClass("UISMutableDisplayContext")) {
            dispCtx = calls.callObject(calls.callObject(mutDispCls, "alloc"), "init");
        }
        if (dispCtx) {
            calls.callObject(dispCtx, "retain");
            gStandaloneCachedDisplayCtx.store(dispCtx, std::memory_order_release);
            sigjmp_buf dispJump;
            auto *prevDispProbe = activeProbe;
            if (sigsetjmp(dispJump, 1) == 0) {
                activeProbe = &dispJump;
                auto &session = CurrentSession();
                // Do NOT call EnsureCachedHostDisplayConfiguration(calls) here:
                // at pre-UI init it enters CADisplay/FrontBoard before BKSDisplayServices
                // is ready, faults at libdispatch (cache+0x2f73d2b8), and siglongjmps out
                // while holding an os_unfair_lock (0x203), deadlocking UIKit 500ms later.
                // If cachedHostDisplayConfig is already populated, attach it lock-free.
                if (uint64_t cachedDisp = session.cachedHostDisplayConfig.load(std::memory_order_acquire)) {
                    hostDisplay = reinterpret_cast<void *>(cachedDisp);
                    if (calls.lookup(dispCtx, "setDisplayConfiguration:")) {
                        calls.callObjects(dispCtx, "setDisplayConfiguration:", hostDisplay);
                    }
                }
                if (calls.lookup(dispCtx, "setDisplayEdgeInfo:")) {
                    void *edgeCls = calls.getClass("UISApplicationSupportDisplayEdgeInfo");
                    void *wrapCls = calls.getClass("UISApplicationSupportDisplayEdgeInsetsWrapper");
                    void *edgeInfo = edgeCls ? calls.callObject(calls.callObject(edgeCls, "alloc"), "init") : nullptr;
                    if (edgeInfo) {
                        const double safeTop = session.g_safeTop.load(std::memory_order_acquire);
                        const double safeLeft = session.g_safeLeft.load(std::memory_order_acquire);
                        const double safeBottom = session.g_safeBottom.load(std::memory_order_acquire);
                        const double safeRight = session.g_safeRight.load(std::memory_order_acquire);
                        void *wrapper = nullptr;
                        if (wrapCls) {
                            void *wAlloc = calls.callObject(wrapCls, "alloc");
                            if (wAlloc) {
                                if (void *initImp = calls.lookup(wAlloc, "initWithTop:left:bottom:right:")) {
                                    using InitEdgesFn = void *(*)(void *, void *, double, double, double, double);
                                    SyncCurrentGuestX18();
                                    wrapper = reinterpret_cast<InitEdgesFn>(initImp)(
                                        wAlloc, calls.selector("initWithTop:left:bottom:right:"),
                                        safeTop, safeLeft, safeBottom, safeRight);
                                } else {
                                    calls.callObject(wAlloc, "release");
                                }
                            }
                        }
                        if (wrapper) {
                            if (calls.lookup(edgeInfo, "setSafeAreaInsetsPortrait:")) {
                                calls.callObjects(edgeInfo, "setSafeAreaInsetsPortrait:", wrapper);
                            }
                            if (calls.lookup(edgeInfo, "setPeripheryInsets:")) {
                                calls.callObjects(edgeInfo, "setPeripheryInsets:", wrapper);
                            }
                            if (calls.lookup(edgeInfo, "setSafeAreaInsetsLandscapeLeft:")) {
                                calls.callObjects(edgeInfo, "setSafeAreaInsetsLandscapeLeft:", wrapper);
                            }
                            if (calls.lookup(edgeInfo, "setSafeAreaInsetsLandscapeRight:")) {
                                calls.callObjects(edgeInfo, "setSafeAreaInsetsLandscapeRight:", wrapper);
                            }
                            calls.callObject(wrapper, "release");
                        }
                        if (void *numCls = calls.getClass("NSNumber")) {
                            if (void *numImp = calls.lookup(numCls, "numberWithDouble:")) {
                                using NumDblFn = void *(*)(void *, void *, double);
                                if (calls.lookup(edgeInfo, "setStatusBarHeight:")) {
                                    SyncCurrentGuestX18();
                                    void *n = reinterpret_cast<NumDblFn>(numImp)(
                                        numCls, calls.selector("numberWithDouble:"), safeTop);
                                    if (n) calls.callObjects(edgeInfo, "setStatusBarHeight:", n);
                                }
                                if (calls.lookup(edgeInfo, "setHomeAffordanceOverlayAllowance:")) {
                                    SyncCurrentGuestX18();
                                    void *n = reinterpret_cast<NumDblFn>(numImp)(
                                        numCls, calls.selector("numberWithDouble:"), safeBottom);
                                    if (n) calls.callObjects(edgeInfo, "setHomeAffordanceOverlayAllowance:", n);
                                }
                            }
                        }
                        calls.callObjects(dispCtx, "setDisplayEdgeInfo:", edgeInfo);
                        calls.callObject(edgeInfo, "release");
                    }
                }
                using SetUInt = void (*)(void *, void *, uint64_t);
                if (auto imp = calls.lookup(dispCtx, "setArtworkSubtype:")) {
                    void *sel = calls.selector("setArtworkSubtype:");
                    SyncCurrentGuestX18();
                    reinterpret_cast<SetUInt>(imp)(dispCtx, sel, 2622ULL);
                }
                if (auto imp = calls.lookup(dispCtx, "setUserInterfaceStyle:")) {
                    const int32_t rawStyle = session.interfaceStyle.load(std::memory_order_acquire);
                    const uint64_t style = rawStyle > 0 ? static_cast<uint64_t>(rawStyle) : 1ULL;
                    void *sel = calls.selector("setUserInterfaceStyle:");
                    SyncCurrentGuestX18();
                    reinterpret_cast<SetUInt>(imp)(dispCtx, sel, style);
                }
                activeProbe = prevDispProbe;
            } else {
                activeProbe = prevDispProbe;
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                    "[TUNE] standalone_uis_display_ctx populate faulted; keeping partial context");
            }
            if (calls.lookup(baseCtx, "setDisplayContext:")) {
                calls.callObjects(baseCtx, "setDisplayContext:", dispCtx);
            }
        }

        if (void *mutDevCls = calls.getClass("UISMutableDeviceContext")) {
            devCtx = calls.callObject(calls.callObject(mutDevCls, "alloc"), "init");
        }
        if (devCtx) {
            sigjmp_buf devJump;
            auto *prevProbe = activeProbe;
            if (sigsetjmp(devJump, 1) == 0) {
                activeProbe = &devJump;
                using SetInt = void (*)(void *, void *, int64_t);
                if (auto imp = calls.lookup(devCtx, "setUserInterfaceIdiom:")) {
                    void *sel = calls.selector("setUserInterfaceIdiom:");
                    SyncCurrentGuestX18();
                    reinterpret_cast<SetInt>(imp)(devCtx, sel, 0 /* UIUserInterfaceIdiomPhone */);
                } else if (auto imp = calls.lookup(devCtx, "setDeviceClass:")) {
                    void *sel = calls.selector("setDeviceClass:");
                    SyncCurrentGuestX18();
                    reinterpret_cast<SetInt>(imp)(devCtx, sel, 0 /* UIUserInterfaceIdiomPhone */);
                }
                if (calls.lookup(devCtx, "setDeviceInfoValue:forKey:")) {
                    using DlsymFn = void *(*)(void *, const char *);
                    const auto dlsymFn = reinterpret_cast<DlsymFn>(HmGuestObjcRuntimeSymbol("_dlsym"));
                    void *strCls = calls.getClass("NSString");
                    void *numCls = calls.getClass("NSNumber");
                    auto resolveKey = [&](const char *symName, const char *fallbackName) -> void * {
                        void *key = nullptr;
                        if (dlsymFn && symName) {
                            SyncCurrentGuestX18();
                            if (auto **sym = reinterpret_cast<void **>(
                                    dlsymFn(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), symName))) {
                                key = *sym;
                            }
                        }
                        if (!key && strCls && fallbackName) {
                            key = calls.callObjects(strCls, "stringWithUTF8String:",
                                const_cast<char *>(fallbackName));
                        }
                        return key;
                    };
                    auto setIntInfo = [&](const char *symName, const char *fallbackName, int64_t intVal) {
                        void *key = resolveKey(symName, fallbackName);
                        void *val = numCls ? calls.callObjects(numCls, "numberWithInteger:",
                            reinterpret_cast<void *>(static_cast<intptr_t>(intVal))) : nullptr;
                        if (key && val) {
                            calls.callObjects(devCtx, "setDeviceInfoValue:forKey:", val, key);
                        }
                    };
                    auto setDoubleInfo = [&](const char *symName, const char *fallbackName, double dblVal) {
                        void *key = resolveKey(symName, fallbackName);
                        void *val = nullptr;
                        if (numCls) {
                            if (void *imp = calls.lookup(numCls, "numberWithDouble:")) {
                                SyncCurrentGuestX18();
                                val = reinterpret_cast<void *(*)(void *, void *, double)>(imp)(
                                    numCls, calls.selector("numberWithDouble:"), dblVal);
                            }
                        }
                        if (key && val) {
                            calls.callObjects(devCtx, "setDeviceInfoValue:forKey:", val, key);
                        }
                    };
                    // Match modern iPhone (Face ID / Dynamic Island) device traits required by
                    // iOS 26/27 Solarium floating TabBar and concentric glass corner radii.
                    setIntInfo("UISDeviceContextDeviceClassKey", "device-class", 0 /* Phone */);
                    setIntInfo("UISDeviceContextHomeButtonTypeKey", "home-button-type", 2 /* None / Face ID */);
                    setDoubleInfo("UISDeviceContextDeviceCornerRadiusKey", "device-corner-radius", 55.0);
                    setIntInfo("UISDeviceContextDeviceCornerRadiusContinuousKey", "device-corner-radius-continuous", 1);
                }
                activeProbe = prevProbe;
            } else {
                activeProbe = prevProbe;
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                    "[TUNE] standalone_uis_device_ctx populate faulted; keeping partial context");
            }
            if (calls.lookup(baseCtx, "setDeviceContext:")) {
                calls.callObjects(baseCtx, "setDeviceContext:", devCtx);
            }
        }

        if (calls.lookup(baseCtx, "defaultSceneToken")) {
            sceneToken = calls.callObject(baseCtx, "defaultSceneToken");
        }

        gStandaloneCachedInitCtx.store(baseCtx, std::memory_order_release);
    }
    void *loggedHostDisplay = hostDisplay;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "[TUNE] standalone_uis_init_ctx ctx=%{public}p display=%{public}p hostDisp=%{public}p device=%{public}p token=%{public}p",
        baseCtx, dispCtx, loggedHostDisplay, devCtx, sceneToken);
    return baseCtx;
}

namespace {
struct StandaloneBgTaskBlockLiteral {
    void *isa;
    int32_t flags;
    int32_t reserved;
    void *invoke;
    void *descriptor;
};

struct StandaloneBgTaskEntry {
    uintptr_t id = 0;
    uint64_t sessionKey = 0;
    uint64_t deadlineNs = 0;
    void *expirationBlock = nullptr;
    std::string name;
};

constexpr uint64_t kStandaloneBgTaskTimeoutNs = 25ULL * 1000000000ULL; // ~25s bounded timer
std::mutex gStandaloneBgTaskMutex;
std::unordered_map<uintptr_t, StandaloneBgTaskEntry> gStandaloneBgTasks;
std::atomic<uintptr_t> gStandaloneNextBgTaskId {1};
std::atomic<uint32_t> gStandaloneActiveBgTaskCount {0};

uint64_t StandaloneBgMonotonicNowNs()
{
    timespec ts {};
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return static_cast<uint64_t>(ts.tv_sec) * 1000000000ULL + static_cast<uint64_t>(ts.tv_nsec);
}

void *StandaloneBgCopyBlock(void *block)
{
    if (!block) return nullptr;
    using DlsymFn = void *(*)(void *, const char *);
    using CopyFn = void *(*)(const void *);
    const uint64_t dlsymAddr = GuestObjcRuntimeSymbol("_dlsym");
    if (!dlsymAddr) return block;
    SyncCurrentGuestX18();
    void *sym = reinterpret_cast<DlsymFn>(hm_pac_sign_pointer(dlsymAddr, 0, 0))(
        reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "_Block_copy");
    if (!sym) return block;
    const auto fn = reinterpret_cast<CopyFn>(hm_pac_sign_pointer(
        hm_pac_strip_instruction(reinterpret_cast<uint64_t>(sym)), 0, 0));
    SyncCurrentGuestX18();
    return fn(block);
}

void StandaloneBgReleaseBlock(void *block)
{
    if (!block) return;
    using DlsymFn = void *(*)(void *, const char *);
    using ReleaseFn = void (*)(const void *);
    const uint64_t dlsymAddr = GuestObjcRuntimeSymbol("_dlsym");
    if (!dlsymAddr) return;
    SyncCurrentGuestX18();
    void *sym = reinterpret_cast<DlsymFn>(hm_pac_sign_pointer(dlsymAddr, 0, 0))(
        reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "_Block_release");
    if (!sym) return;
    const auto fn = reinterpret_cast<ReleaseFn>(hm_pac_sign_pointer(
        hm_pac_strip_instruction(reinterpret_cast<uint64_t>(sym)), 0, 0));
    SyncCurrentGuestX18();
    fn(block);
}

uintptr_t RegisterStandaloneBgTask(void *nameObj, void *expirationHandler)
{
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    const uint64_t sessionKey = session.logicalPid ? session.logicalPid : session.g_guestBegin;
    std::string taskName;
    if (nameObj) {
        GuestSceneCalls calls;
        const char *utf8 = reinterpret_cast<const char *>(calls.callObject(nameObj, "UTF8String"));
        if (utf8) taskName = utf8;
    }
    const uintptr_t taskId = gStandaloneNextBgTaskId.fetch_add(1, std::memory_order_relaxed);
    void *copiedBlock = expirationHandler ? StandaloneBgCopyBlock(expirationHandler) : nullptr;
    StandaloneBgTaskEntry entry;
    entry.id = taskId;
    entry.sessionKey = sessionKey;
    entry.deadlineNs = StandaloneBgMonotonicNowNs() + kStandaloneBgTaskTimeoutNs;
    entry.expirationBlock = copiedBlock;
    entry.name = std::move(taskName);
    const std::string loggedName = entry.name;
    {
        std::lock_guard<std::mutex> lock(gStandaloneBgTaskMutex);
        // Bound total tracked tasks per process to avoid unbounded growth from leaky apps.
        if (gStandaloneBgTasks.size() >= 64) {
            auto oldest = gStandaloneBgTasks.begin();
            for (auto it = gStandaloneBgTasks.begin(); it != gStandaloneBgTasks.end(); ++it) {
                if (it->second.deadlineNs < oldest->second.deadlineNs) oldest = it;
            }
            void *staleBlock = oldest->second.expirationBlock;
            const bool sameSession = (oldest->second.sessionKey == sessionKey);
            gStandaloneBgTasks.erase(oldest);
            if (staleBlock && sameSession) StandaloneBgReleaseBlock(staleBlock);
        }
        gStandaloneBgTasks.emplace(taskId, std::move(entry));
        gStandaloneActiveBgTaskCount.store(static_cast<uint32_t>(gStandaloneBgTasks.size()),
            std::memory_order_release);
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "StandaloneBeginBackgroundTask id=%{public}lu name=%{public}s hasHandler=%{public}d timeout=25s",
        static_cast<unsigned long>(taskId),
        loggedName.empty() ? "<unnamed>" : loggedName.c_str(),
        copiedBlock ? 1 : 0);
    return taskId;
}
} // namespace

void PumpStandaloneBackgroundTasks()
{
    if (gStandaloneActiveBgTaskCount.load(std::memory_order_acquire) == 0) return;
    auto &session = CurrentSession();
    if (session.fullSimulatorProcess.load(std::memory_order_acquire)) return;
    const uint64_t sessionKey = session.logicalPid ? session.logicalPid : session.g_guestBegin;
    if (!sessionKey) return;
    const uint64_t nowNs = StandaloneBgMonotonicNowNs();
    std::vector<StandaloneBgTaskEntry> expired;
    {
        std::lock_guard<std::mutex> lock(gStandaloneBgTaskMutex);
        for (auto it = gStandaloneBgTasks.begin(); it != gStandaloneBgTasks.end(); ) {
            if (it->second.sessionKey == sessionKey && nowNs >= it->second.deadlineNs) {
                expired.push_back(std::move(it->second));
                it = gStandaloneBgTasks.erase(it);
            } else {
                ++it;
            }
        }
        gStandaloneActiveBgTaskCount.store(static_cast<uint32_t>(gStandaloneBgTasks.size()),
            std::memory_order_release);
    }
    for (auto &task : expired) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "StandaloneBackgroundTask expired id=%{public}lu name=%{public}s invokingHandler=%{public}d",
            static_cast<unsigned long>(task.id), task.name.c_str(), task.expirationBlock ? 1 : 0);
        if (task.expirationBlock) {
            auto *lit = reinterpret_cast<StandaloneBgTaskBlockLiteral *>(task.expirationBlock);
            const uint64_t rawInvoke = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
            if (rawInvoke) {
                using BlockInvokeFn = void (*)(void *);
                const auto invokeFn = reinterpret_cast<BlockInvokeFn>(hm_pac_sign_pointer(rawInvoke, 0, 0));
                SyncCurrentGuestX18();
                invokeFn(task.expirationBlock);
            }
            StandaloneBgReleaseBlock(task.expirationBlock);
        }
    }
}

static uintptr_t StandaloneBeginBackgroundTask(void *, void *, void *expirationHandler)
{
    return RegisterStandaloneBgTask(nullptr, expirationHandler);
}

static uintptr_t StandaloneBeginBackgroundTaskNamed(void *, void *, void *nameObj, void *expirationHandler)
{
    return RegisterStandaloneBgTask(nameObj, expirationHandler);
}

static void StandaloneEndBackgroundTask(void *, void *, uintptr_t taskId)
{
    if (taskId == 0) return;
    GuestX18Guard x18Guard;
    void *blockToRelease = nullptr;
    bool sameSession = false;
    const auto &session = CurrentSession();
    const uint64_t sessionKey = session.logicalPid ? session.logicalPid : session.g_guestBegin;
    {
        std::lock_guard<std::mutex> lock(gStandaloneBgTaskMutex);
        auto it = gStandaloneBgTasks.find(taskId);
        if (it != gStandaloneBgTasks.end()) {
            blockToRelease = it->second.expirationBlock;
            sameSession = (it->second.sessionKey == sessionKey);
            gStandaloneBgTasks.erase(it);
            gStandaloneActiveBgTaskCount.store(static_cast<uint32_t>(gStandaloneBgTasks.size()),
                std::memory_order_release);
        }
    }
    if (blockToRelease && sameSession) {
        StandaloneBgReleaseBlock(blockToRelease);
    }
}

static double StandaloneBackgroundTimeRemaining(void *, void *)
{
    if (gStandaloneActiveBgTaskCount.load(std::memory_order_acquire) == 0) {
        return 25.0;
    }
    const auto &session = CurrentSession();
    const uint64_t sessionKey = session.logicalPid ? session.logicalPid : session.g_guestBegin;
    const uint64_t nowNs = StandaloneBgMonotonicNowNs();
    uint64_t earliestDeadline = 0;
    {
        std::lock_guard<std::mutex> lock(gStandaloneBgTaskMutex);
        for (const auto &[id, entry] : gStandaloneBgTasks) {
            if (entry.sessionKey != sessionKey) continue;
            if (earliestDeadline == 0 || entry.deadlineNs < earliestDeadline) {
                earliestDeadline = entry.deadlineNs;
            }
        }
    }
    if (earliestDeadline == 0) return 25.0;
    if (earliestDeadline <= nowNs) return 0.0;
    return static_cast<double>(earliestDeadline - nowNs) / 1e9;
}

static bool StandaloneRbsAcquireWithError(void *, void *, void *)
{
    return true;
}

static bool StandaloneRbsIsValid(void *, void *)
{
    return true;
}

static void StandaloneRbsInvalidate(void *, void *)
{
}

static std::atomic<void *> gStandaloneProcessIdentity {nullptr};
static std::atomic<void *> gStandaloneProcessHandle {nullptr};

static void *StandaloneUisDisplayContextDisplayConfig(void *self, void *sel)
{
    const uint64_t origAddr = gStandaloneOrigUisDispConfig.load(std::memory_order_acquire);
    void *res = nullptr;
    if (origAddr) {
        using OrigFn = void *(*)(void *, void *);
        SyncCurrentGuestX18();
        res = reinterpret_cast<OrigFn>(hm_pac_sign_pointer(origAddr, 0, 0))(self, sel);
    }
    if (res) return res;
    if (uint64_t cached = CurrentSession().cachedHostDisplayConfig.load(std::memory_order_acquire)) {
        return reinterpret_cast<void *>(cached);
    }
    return nullptr;
}

static void *StandaloneAppPreferredContentSizeCategory(void *self, void *sel)
{
    GuestX18Guard x18Guard;
    const uint64_t origAddr = gStandaloneOrigAppContentSize.load(std::memory_order_acquire);
    void *res = nullptr;
    if (origAddr) {
        using OrigFn = void *(*)(void *, void *);
        SyncCurrentGuestX18();
        res = reinterpret_cast<OrigFn>(hm_pac_sign_pointer(origAddr, 0, 0))(self, sel);
    }
    GuestSceneCalls calls;
    if (res && !IsUnspecifiedContentSizeCategory(calls, res)) {
        return res;
    }
    return ResolveStandaloneContentSizeCategoryLarge(calls);
}

static void *StandaloneScreenTraitCollection(void *self, void *sel)
{
    GuestX18Guard x18Guard;
    const uint64_t origAddr = gStandaloneOrigScreenTraits.load(std::memory_order_acquire);
    void *res = nullptr;
    if (origAddr) {
        using OrigFn = void *(*)(void *, void *);
        SyncCurrentGuestX18();
        res = reinterpret_cast<OrigFn>(hm_pac_sign_pointer(origAddr, 0, 0))(self, sel);
    }
    GuestSceneCalls calls;
    return BuildCompleteStandaloneTraitCollection(calls, res);
}

static double StandaloneScreenDisplayCornerRadius(void *self, void *sel)
{
    GuestX18Guard x18Guard;
    const uint64_t origAddr = gStandaloneOrigScreenCornerRadius.load(std::memory_order_acquire);
    double r = 0.0;
    if (origAddr) {
        using OrigFn = double (*)(void *, void *);
        SyncCurrentGuestX18();
        r = reinterpret_cast<OrigFn>(hm_pac_sign_pointer(origAddr, 0, 0))(self, sel);
    }
    return (std::isfinite(r) && r > 0.0) ? r : 55.0;
}

static double StandaloneScreenScale(void *self, void *sel)
{
    GuestX18Guard x18Guard;
    const uint64_t origAddr = gStandaloneOrigScreenScale.load(std::memory_order_acquire);
    double sc = 0.0;
    if (origAddr) {
        using OrigFn = double (*)(void *, void *);
        SyncCurrentGuestX18();
        sc = reinterpret_cast<OrigFn>(hm_pac_sign_pointer(origAddr, 0, 0))(self, sel);
    }
    return (std::isfinite(sc) && sc > 0.5) ? sc : StandaloneEffectiveDisplayScale();
}

static double StandaloneScreenNativeScale(void *self, void *sel)
{
    GuestX18Guard x18Guard;
    const uint64_t origAddr = gStandaloneOrigScreenNativeScale.load(std::memory_order_acquire);
    double sc = 0.0;
    if (origAddr) {
        using OrigFn = double (*)(void *, void *);
        SyncCurrentGuestX18();
        sc = reinterpret_cast<OrigFn>(hm_pac_sign_pointer(origAddr, 0, 0))(self, sel);
    }
    return (std::isfinite(sc) && sc > 0.5) ? sc : StandaloneEffectiveDisplayScale();
}

static void *StandaloneFallbackTraitCollection(void *self, void *sel)
{
    GuestX18Guard x18Guard;
    const uint64_t origAddr = gStandaloneOrigFallbackTraits.load(std::memory_order_acquire);
    void *res = nullptr;
    if (origAddr) {
        using OrigFn = void *(*)(void *, void *);
        SyncCurrentGuestX18();
        res = reinterpret_cast<OrigFn>(hm_pac_sign_pointer(origAddr, 0, 0))(self, sel);
    }
    GuestSceneCalls calls;
    return BuildCompleteStandaloneTraitCollection(calls, res);
}

static void *StandaloneRbsSharedInstance(void *, void *)
{
    return nullptr;
}

static void *StandaloneRbsIdentityOfCurrentProcess(void *, void *)
{
    return gStandaloneProcessIdentity.load(std::memory_order_acquire);
}

static void *StandaloneRbsIdBundleId(void *self, void *sel)
{
    GuestX18Guard x18Guard;
    if (self == gStandaloneProcessIdentity.load(std::memory_order_acquire)) {
        GuestSceneCalls calls;
        return ResolveStandaloneBundleIdentifier(calls);
    }
    if (const uint64_t orig = gStandaloneOrigRbsIdBundleId.load(std::memory_order_acquire)) {
        SyncCurrentGuestX18();
        return reinterpret_cast<void *(*)(void *, void *)>(hm_pac_sign_pointer(orig, 0, 0))(self, sel);
    }
    return nullptr;
}

static void *StandaloneRbsIdJobLabel(void *self, void *sel)
{
    GuestX18Guard x18Guard;
    if (self == gStandaloneProcessIdentity.load(std::memory_order_acquire)) {
        GuestSceneCalls calls;
        return ResolveStandaloneBundleIdentifier(calls);
    }
    if (const uint64_t orig = gStandaloneOrigRbsIdJobLabel.load(std::memory_order_acquire)) {
        SyncCurrentGuestX18();
        return reinterpret_cast<void *(*)(void *, void *)>(hm_pac_sign_pointer(orig, 0, 0))(self, sel);
    }
    return nullptr;
}

static void *StandaloneRbsIdShortDesc(void *self, void *sel)
{
    GuestX18Guard x18Guard;
    if (self == gStandaloneProcessIdentity.load(std::memory_order_acquire)) {
        GuestSceneCalls calls;
        return ResolveStandaloneBundleIdentifier(calls);
    }
    if (const uint64_t orig = gStandaloneOrigRbsIdShortDesc.load(std::memory_order_acquire)) {
        SyncCurrentGuestX18();
        return reinterpret_cast<void *(*)(void *, void *)>(hm_pac_sign_pointer(orig, 0, 0))(self, sel);
    }
    return nullptr;
}

static void *StandaloneRbsIdDesc(void *self, void *sel)
{
    GuestX18Guard x18Guard;
    if (self == gStandaloneProcessIdentity.load(std::memory_order_acquire)) {
        GuestSceneCalls calls;
        return ResolveStandaloneBundleIdentifier(calls);
    }
    if (const uint64_t orig = gStandaloneOrigRbsIdDesc.load(std::memory_order_acquire)) {
        SyncCurrentGuestX18();
        return reinterpret_cast<void *(*)(void *, void *)>(hm_pac_sign_pointer(orig, 0, 0))(self, sel);
    }
    return nullptr;
}

static bool StandaloneRbsIdIsApp(void *self, void *sel)
{
    if (self == gStandaloneProcessIdentity.load(std::memory_order_acquire)) return true;
    if (const uint64_t orig = gStandaloneOrigRbsIdIsApp.load(std::memory_order_acquire)) {
        SyncCurrentGuestX18();
        return reinterpret_cast<bool (*)(void *, void *)>(hm_pac_sign_pointer(orig, 0, 0))(self, sel);
    }
    return false;
}

static bool StandaloneRbsIdIsEmbedded(void *self, void *sel)
{
    if (self == gStandaloneProcessIdentity.load(std::memory_order_acquire)) return true;
    if (const uint64_t orig = gStandaloneOrigRbsIdIsEmbedded.load(std::memory_order_acquire)) {
        SyncCurrentGuestX18();
        return reinterpret_cast<bool (*)(void *, void *)>(hm_pac_sign_pointer(orig, 0, 0))(self, sel);
    }
    return false;
}

static bool StandaloneRbsIdIsExt(void *self, void *sel)
{
    if (self == gStandaloneProcessIdentity.load(std::memory_order_acquire)) return false;
    if (const uint64_t orig = gStandaloneOrigRbsIdIsExt.load(std::memory_order_acquire)) {
        SyncCurrentGuestX18();
        return reinterpret_cast<bool (*)(void *, void *)>(hm_pac_sign_pointer(orig, 0, 0))(self, sel);
    }
    return false;
}

static bool StandaloneRbsIdIsXpc(void *self, void *sel)
{
    if (self == gStandaloneProcessIdentity.load(std::memory_order_acquire)) return false;
    if (const uint64_t orig = gStandaloneOrigRbsIdIsXpc.load(std::memory_order_acquire)) {
        SyncCurrentGuestX18();
        return reinterpret_cast<bool (*)(void *, void *)>(hm_pac_sign_pointer(orig, 0, 0))(self, sel);
    }
    return false;
}

static bool StandaloneRbsIdIsDaemon(void *self, void *sel)
{
    if (self == gStandaloneProcessIdentity.load(std::memory_order_acquire)) return false;
    if (const uint64_t orig = gStandaloneOrigRbsIdIsDaemon.load(std::memory_order_acquire)) {
        SyncCurrentGuestX18();
        return reinterpret_cast<bool (*)(void *, void *)>(hm_pac_sign_pointer(orig, 0, 0))(self, sel);
    }
    return false;
}

static bool StandaloneRbsIdIsAnon(void *self, void *sel)
{
    if (self == gStandaloneProcessIdentity.load(std::memory_order_acquire)) return false;
    if (const uint64_t orig = gStandaloneOrigRbsIdIsAnon.load(std::memory_order_acquire)) {
        SyncCurrentGuestX18();
        return reinterpret_cast<bool (*)(void *, void *)>(hm_pac_sign_pointer(orig, 0, 0))(self, sel);
    }
    return false;
}

static void *StandaloneRbsCurrentProcess(void *, void *)
{
    return gStandaloneProcessHandle.load(std::memory_order_acquire);
}

static void *StandaloneRbsHandleIdentity(void *self, void *sel)
{
    if (self == gStandaloneProcessHandle.load(std::memory_order_acquire)) {
        return gStandaloneProcessIdentity.load(std::memory_order_acquire);
    }
    if (const uint64_t orig = gStandaloneOrigRbsHandleIdentity.load(std::memory_order_acquire)) {
        SyncCurrentGuestX18();
        return reinterpret_cast<void *(*)(void *, void *)>(hm_pac_sign_pointer(orig, 0, 0))(self, sel);
    }
    return gStandaloneProcessIdentity.load(std::memory_order_acquire);
}

static int StandaloneRbsHandlePid(void *self, void *sel)
{
    if (self == gStandaloneProcessHandle.load(std::memory_order_acquire)) {
        const uint64_t pid = CurrentSession().logicalPid;
        return pid ? static_cast<int>(pid) : 1000;
    }
    if (const uint64_t orig = gStandaloneOrigRbsHandlePid.load(std::memory_order_acquire)) {
        SyncCurrentGuestX18();
        return reinterpret_cast<int (*)(void *, void *)>(hm_pac_sign_pointer(orig, 0, 0))(self, sel);
    }
    const uint64_t pid = CurrentSession().logicalPid;
    return pid ? static_cast<int>(pid) : 1000;
}

static bool StandaloneRbsHandleIsValid(void *self, void *sel)
{
    if (self == gStandaloneProcessHandle.load(std::memory_order_acquire)) {
        return true;
    }
    if (const uint64_t orig = gStandaloneOrigRbsHandleIsValid.load(std::memory_order_acquire)) {
        SyncCurrentGuestX18();
        return reinterpret_cast<bool (*)(void *, void *)>(hm_pac_sign_pointer(orig, 0, 0))(self, sel);
    }
    return true;
}

static void *StandaloneRbsHandleName(void *self, void *sel)
{
    GuestX18Guard x18Guard;
    if (self == gStandaloneProcessHandle.load(std::memory_order_acquire)) {
        GuestSceneCalls calls;
        return ResolveStandaloneProcessName(calls);
    }
    if (const uint64_t orig = gStandaloneOrigRbsHandleName.load(std::memory_order_acquire)) {
        SyncCurrentGuestX18();
        return reinterpret_cast<void *(*)(void *, void *)>(hm_pac_sign_pointer(orig, 0, 0))(self, sel);
    }
    return nullptr;
}

static bool StandaloneRbsHandleIsApp(void *self, void *sel)
{
    if (self == gStandaloneProcessHandle.load(std::memory_order_acquire)) return true;
    if (const uint64_t orig = gStandaloneOrigRbsHandleIsApp.load(std::memory_order_acquire)) {
        SyncCurrentGuestX18();
        return reinterpret_cast<bool (*)(void *, void *)>(hm_pac_sign_pointer(orig, 0, 0))(self, sel);
    }
    return false;
}

static bool StandaloneRbsHandleIsLifecycleManaged(void *self, void *sel)
{
    if (self == gStandaloneProcessHandle.load(std::memory_order_acquire)) return true;
    if (const uint64_t orig = gStandaloneOrigRbsHandleIsLifecycle.load(std::memory_order_acquire)) {
        SyncCurrentGuestX18();
        return reinterpret_cast<bool (*)(void *, void *)>(hm_pac_sign_pointer(orig, 0, 0))(self, sel);
    }
    return false;
}

static void *StandaloneRbsHandleHostProcess(void *self, void *sel)
{
    if (self == gStandaloneProcessHandle.load(std::memory_order_acquire)) return nullptr;
    if (const uint64_t orig = gStandaloneOrigRbsHandleHost.load(std::memory_order_acquire)) {
        SyncCurrentGuestX18();
        return reinterpret_cast<void *(*)(void *, void *)>(hm_pac_sign_pointer(orig, 0, 0))(self, sel);
    }
    return nullptr;
}

struct DarwinAuditToken {
    uint32_t val[8];
};

static DarwinAuditToken StandaloneRbsHandleAuditToken(void *self, void *sel)
{
    if (self == gStandaloneProcessHandle.load(std::memory_order_acquire)) {
        const uint32_t pid = CurrentSession().logicalPid
            ? static_cast<uint32_t>(CurrentSession().logicalPid)
            : 1000u;
        return DarwinAuditToken {{0u, 501u, 501u, 501u, 501u, pid, 100000u, pid}};
    }
    if (const uint64_t orig = gStandaloneOrigRbsHandleAuditToken.load(std::memory_order_acquire)) {
        SyncCurrentGuestX18();
        return reinterpret_cast<DarwinAuditToken (*)(void *, void *)>(hm_pac_sign_pointer(orig, 0, 0))(self, sel);
    }
    return DarwinAuditToken {{0u, 501u, 501u, 501u, 501u, 1000u, 100000u, 1000u}};
}

static void *StandaloneApplicationInitializationContext(void *, void *, void *)
{
    if (void *cached = gStandaloneCachedInitCtx.load(std::memory_order_acquire)) {
        return cached;
    }
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    static thread_local bool inBuild = false;
    if (inBuild) {
        void *ctxClass = calls.getClass("UISApplicationInitializationContext");
        return ctxClass ? calls.callObject(calls.callObject(ctxClass, "alloc"), "init") : nullptr;
    }
    inBuild = true;
    void *ctx = BuildStandaloneApplicationInitializationContext(calls);
    inBuild = false;
    if (ctx) {
        gStandaloneCachedInitCtx.store(ctx, std::memory_order_release);
    }
    return ctx;
}

void InstallStandalonePreUiHooks()
{
    auto &session = CurrentSession();
    if (session.fullSimulatorProcess.load(std::memory_order_acquire) || hm_vpm_simulator_active()) {
        return;
    }
    const uint64_t sessionKey = session.logicalPid ? session.logicalPid : session.g_guestBegin;
    if (!sessionKey) return;
    if (gStandaloneHooksSessionKey.exchange(sessionKey, std::memory_order_acq_rel) == sessionKey) {
        return;
    }
    // Reset per-session cached guest pointers when launching a new standalone session.
    {
        std::lock_guard<std::mutex> lock(gStandaloneBgTaskMutex);
        for (auto it = gStandaloneBgTasks.begin(); it != gStandaloneBgTasks.end(); ) {
            if (it->second.sessionKey != sessionKey) {
                it = gStandaloneBgTasks.erase(it);
            } else {
                ++it;
            }
        }
        gStandaloneActiveBgTaskCount.store(static_cast<uint32_t>(gStandaloneBgTasks.size()),
            std::memory_order_release);
    }
    gStandaloneCachedInitCtx.store(nullptr, std::memory_order_release);
    gStandaloneCachedDisplayCtx.store(nullptr, std::memory_order_release);
    gStandaloneProcessIdentity.store(nullptr, std::memory_order_release);
    gStandaloneProcessHandle.store(nullptr, std::memory_order_release);
    gStandaloneBundleIdStr.store(nullptr, std::memory_order_release);
    gStandaloneProcessNameStr.store(nullptr, std::memory_order_release);
    gStandaloneContentSizeLarge.store(nullptr, std::memory_order_release);
    gStandaloneOrigUisDispConfig.store(0, std::memory_order_release);
    gStandaloneOrigAppContentSize.store(0, std::memory_order_release);
    gStandaloneOrigScreenTraits.store(0, std::memory_order_release);
    gStandaloneOrigScreenCornerRadius.store(0, std::memory_order_release);
    gStandaloneOrigScreenScale.store(0, std::memory_order_release);
    gStandaloneOrigScreenNativeScale.store(0, std::memory_order_release);
    gStandaloneOrigFallbackTraits.store(0, std::memory_order_release);
    gStandaloneOrigRbsIdBundleId.store(0, std::memory_order_release);
    gStandaloneOrigRbsIdJobLabel.store(0, std::memory_order_release);
    gStandaloneOrigRbsIdShortDesc.store(0, std::memory_order_release);
    gStandaloneOrigRbsIdDesc.store(0, std::memory_order_release);
    gStandaloneOrigRbsIdIsApp.store(0, std::memory_order_release);
    gStandaloneOrigRbsIdIsEmbedded.store(0, std::memory_order_release);
    gStandaloneOrigRbsIdIsExt.store(0, std::memory_order_release);
    gStandaloneOrigRbsIdIsXpc.store(0, std::memory_order_release);
    gStandaloneOrigRbsIdIsDaemon.store(0, std::memory_order_release);
    gStandaloneOrigRbsIdIsAnon.store(0, std::memory_order_release);
    gStandaloneOrigRbsHandleIdentity.store(0, std::memory_order_release);
    gStandaloneOrigRbsHandlePid.store(0, std::memory_order_release);
    gStandaloneOrigRbsHandleIsValid.store(0, std::memory_order_release);
    gStandaloneOrigRbsHandleName.store(0, std::memory_order_release);
    gStandaloneOrigRbsHandleIsApp.store(0, std::memory_order_release);
    gStandaloneOrigRbsHandleIsLifecycle.store(0, std::memory_order_release);
    gStandaloneOrigRbsHandleHost.store(0, std::memory_order_release);
    gStandaloneOrigRbsHandleAuditToken.store(0, std::memory_order_release);

    GuestX18Guard x18Guard;
    if (!GuestObjcRuntimeSymbol("_objc_getClass") || !GuestObjcRuntimeSymbol("_sel_registerName")) return;
    if (uint64_t dlsymAddr = GuestObjcRuntimeSymbol("_dlsym")) {
        using DlsymFn = void *(*)(void *, const char *);
        if (void *dladdrPtr = reinterpret_cast<DlsymFn>(dlsymAddr)(reinterpret_cast<void *>(intptr_t(-2)), "dladdr")) {
            gStandaloneGuestDladdr.store(dladdrPtr, std::memory_order_release);
        }
        if (uint64_t clsNameAddr = GuestObjcRuntimeSymbol("_class_getName")) {
            gStandaloneClassGetName.store(reinterpret_cast<void *>(clsNameAddr), std::memory_order_release);
        }
    }
    GuestSceneCalls calls;
    InstallGuestDisplayConfigurationFallback(calls);
    InstallGuestLocalRendering(calls);
    using GetMethod = void *(*)(void *, void *);
    using SetImp = void *(*)(void *, void *);
    const auto getMethod = reinterpret_cast<GetMethod>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto setImp = reinterpret_cast<SetImp>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (getMethod && setImp) {
        auto hookSave = [&](void *cls, const char *selName, void *newImp, std::atomic<uint64_t> &origSlot) {
            if (!cls || !selName || !newImp) return;
            if (void *m = getMethod(cls, calls.selector(selName))) {
                SyncCurrentGuestX18();
                void *orig = setImp(m, newImp);
                origSlot.store(hm_pac_strip_instruction(reinterpret_cast<uint64_t>(orig)),
                    std::memory_order_release);
            }
        };
        if (void *uisClient = calls.getClass("UISApplicationSupportClient")) {
            if (void *m = getMethod(uisClient, calls.selector("applicationInitializationContextWithParameters:"))) {
                setImp(m, reinterpret_cast<void *>(StandaloneApplicationInitializationContext));
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "[TUNE] standalone_uis_client_hooked=1");
            }
        }
        if (void *uisDisp = calls.getClass("UISDisplayContext")) {
            hookSave(uisDisp, "displayConfiguration",
                reinterpret_cast<void *>(StandaloneUisDisplayContextDisplayConfig),
                gStandaloneOrigUisDispConfig);
        }
        if (void *uiApp = calls.getClass("UIApplication")) {
            if (void *m = getMethod(uiApp, calls.selector("beginBackgroundTaskWithExpirationHandler:"))) {
                setImp(m, reinterpret_cast<void *>(StandaloneBeginBackgroundTask));
            }
            if (void *m = getMethod(uiApp, calls.selector("beginBackgroundTaskWithName:expirationHandler:"))) {
                setImp(m, reinterpret_cast<void *>(StandaloneBeginBackgroundTaskNamed));
            }
            if (void *m = getMethod(uiApp, calls.selector("endBackgroundTask:"))) {
                setImp(m, reinterpret_cast<void *>(StandaloneEndBackgroundTask));
            }
            if (void *m = getMethod(uiApp, calls.selector("backgroundTimeRemaining"))) {
                setImp(m, reinterpret_cast<void *>(StandaloneBackgroundTimeRemaining));
            }
            hookSave(uiApp, "preferredContentSizeCategory",
                reinterpret_cast<void *>(StandaloneAppPreferredContentSizeCategory),
                gStandaloneOrigAppContentSize);
        }
        if (void *uiScreen = calls.getClass("UIScreen")) {
            hookSave(uiScreen, "traitCollection",
                reinterpret_cast<void *>(StandaloneScreenTraitCollection),
                gStandaloneOrigScreenTraits);
            hookSave(uiScreen, "_displayCornerRadius",
                reinterpret_cast<void *>(StandaloneScreenDisplayCornerRadius),
                gStandaloneOrigScreenCornerRadius);
            hookSave(uiScreen, "scale",
                reinterpret_cast<void *>(StandaloneScreenScale),
                gStandaloneOrigScreenScale);
            hookSave(uiScreen, "nativeScale",
                reinterpret_cast<void *>(StandaloneScreenNativeScale),
                gStandaloneOrigScreenNativeScale);
        }
        if (void *tcCls = calls.getClass("UITraitCollection")) {
            if (void *tcMeta = calls.getObjectClass(tcCls)) {
                hookSave(tcMeta, "_fallbackTraitCollection",
                    reinterpret_cast<void *>(StandaloneFallbackTraitCollection),
                    gStandaloneOrigFallbackTraits);
            }
        }
        if (void *rbs = calls.getClass("RBSAssertion")) {
            if (void *m = getMethod(rbs, calls.selector("acquireWithError:"))) {
                setImp(m, reinterpret_cast<void *>(StandaloneRbsAcquireWithError));
            }
            if (void *m = getMethod(rbs, calls.selector("isValid"))) {
                setImp(m, reinterpret_cast<void *>(StandaloneRbsIsValid));
            }
            if (void *m = getMethod(rbs, calls.selector("invalidate"))) {
                setImp(m, reinterpret_cast<void *>(StandaloneRbsInvalidate));
            }
        }
        if (void *rbsConn = calls.getClass("RBSConnection")) {
            if (void *m = getMethod(calls.getObjectClass(rbsConn), calls.selector("sharedInstance"))) {
                setImp(m, reinterpret_cast<void *>(StandaloneRbsSharedInstance));
            }
        }
        if (void *rbsIdCls = calls.getClass("RBSProcessIdentity")) {
            // +alloc gives a real RBSProcessIdentity instance without triggering
            // RunningBoard assertion traps in factory constructors.
            void *idObj = calls.callObject(rbsIdCls, "alloc");
            if (idObj) {
                calls.callObject(idObj, "retain");
                gStandaloneProcessIdentity.store(idObj, std::memory_order_release);
            }
            if (void *m = getMethod(calls.getObjectClass(rbsIdCls), calls.selector("identityOfCurrentProcess"))) {
                setImp(m, reinterpret_cast<void *>(StandaloneRbsIdentityOfCurrentProcess));
            }
            hookSave(rbsIdCls, "embeddedApplicationIdentifier",
                reinterpret_cast<void *>(StandaloneRbsIdBundleId), gStandaloneOrigRbsIdBundleId);
            hookSave(rbsIdCls, "applicationJobLabel",
                reinterpret_cast<void *>(StandaloneRbsIdJobLabel), gStandaloneOrigRbsIdJobLabel);
            hookSave(rbsIdCls, "shortDescription",
                reinterpret_cast<void *>(StandaloneRbsIdShortDesc), gStandaloneOrigRbsIdShortDesc);
            hookSave(rbsIdCls, "description",
                reinterpret_cast<void *>(StandaloneRbsIdDesc), gStandaloneOrigRbsIdDesc);
            hookSave(rbsIdCls, "isApplication",
                reinterpret_cast<void *>(StandaloneRbsIdIsApp), gStandaloneOrigRbsIdIsApp);
            hookSave(rbsIdCls, "isEmbeddedApplication",
                reinterpret_cast<void *>(StandaloneRbsIdIsEmbedded), gStandaloneOrigRbsIdIsEmbedded);
            hookSave(rbsIdCls, "isExtension",
                reinterpret_cast<void *>(StandaloneRbsIdIsExt), gStandaloneOrigRbsIdIsExt);
            hookSave(rbsIdCls, "isXPCService",
                reinterpret_cast<void *>(StandaloneRbsIdIsXpc), gStandaloneOrigRbsIdIsXpc);
            hookSave(rbsIdCls, "isDaemon",
                reinterpret_cast<void *>(StandaloneRbsIdIsDaemon), gStandaloneOrigRbsIdIsDaemon);
            hookSave(rbsIdCls, "isAnonymous",
                reinterpret_cast<void *>(StandaloneRbsIdIsAnon), gStandaloneOrigRbsIdIsAnon);
        }
        if (void *rbsHandleCls = calls.getClass("RBSProcessHandle")) {
            // Do NOT call -init on RBSProcessHandle (it asserts unavailable).
            // +alloc gives a valid zeroed instance whose identity/pid/isValid/name/auditToken we hook.
            void *handleObj = calls.callObject(rbsHandleCls, "alloc");
            if (handleObj) {
                calls.callObject(handleObj, "retain");
                gStandaloneProcessHandle.store(handleObj, std::memory_order_release);
            }
            if (void *m = getMethod(calls.getObjectClass(rbsHandleCls), calls.selector("currentProcess"))) {
                setImp(m, reinterpret_cast<void *>(StandaloneRbsCurrentProcess));
            }
            hookSave(rbsHandleCls, "identity",
                reinterpret_cast<void *>(StandaloneRbsHandleIdentity), gStandaloneOrigRbsHandleIdentity);
            hookSave(rbsHandleCls, "pid",
                reinterpret_cast<void *>(StandaloneRbsHandlePid), gStandaloneOrigRbsHandlePid);
            hookSave(rbsHandleCls, "isValid",
                reinterpret_cast<void *>(StandaloneRbsHandleIsValid), gStandaloneOrigRbsHandleIsValid);
            hookSave(rbsHandleCls, "name",
                reinterpret_cast<void *>(StandaloneRbsHandleName), gStandaloneOrigRbsHandleName);
            hookSave(rbsHandleCls, "isApplication",
                reinterpret_cast<void *>(StandaloneRbsHandleIsApp), gStandaloneOrigRbsHandleIsApp);
            hookSave(rbsHandleCls, "isLifecycleManaged",
                reinterpret_cast<void *>(StandaloneRbsHandleIsLifecycleManaged), gStandaloneOrigRbsHandleIsLifecycle);
            hookSave(rbsHandleCls, "hostProcess",
                reinterpret_cast<void *>(StandaloneRbsHandleHostProcess), gStandaloneOrigRbsHandleHost);
            hookSave(rbsHandleCls, "auditToken",
                reinterpret_cast<void *>(StandaloneRbsHandleAuditToken), gStandaloneOrigRbsHandleAuditToken);
        }
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "[TUNE] standalone_rbs_identity=%{public}p handle=%{public}p",
            gStandaloneProcessIdentity.load(std::memory_order_acquire),
            gStandaloneProcessHandle.load(std::memory_order_acquire));
    }
    // Pre-build UISApplicationInitializationContext outside UIKitCore's dispatch_once
    // so worker threads calling applicationInitializationContextWithParameters: never
    // trigger +initialize recursion back into _UIApplicationConfigurationLoader.
    if (!gStandaloneCachedInitCtx.load(std::memory_order_acquire)) {
        if (void *ctx = BuildStandaloneApplicationInitializationContext(calls)) {
            gStandaloneCachedInitCtx.store(ctx, std::memory_order_release);
        }
    }
    if (!session.appleHidOriginalEndpointImp.load(std::memory_order_acquire)) {
        void *endpointClass = calls.getClass("BSServiceConnectionEndpoint");
        if (getMethod && setImp && endpointClass) {
            void *method = getMethod(calls.getObjectClass(endpointClass),
                calls.selector("endpointForMachName:service:instance:"));
            if (method) {
                session.appleHidOriginalEndpointImp.store(
                    reinterpret_cast<uint64_t>(setImp(method, reinterpret_cast<void *>(LocalHidEndpoint))),
                    std::memory_order_release);
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "[TUNE] standalone_pre_ui_hooks=1");
            }
        }
    }
}
uint64_t AppleHidPermittedRules(void *, void *, void *token)
{
    // iOS 27 submitRuleChanges: consumes bits 0..8. The in-process server
    // accepts only this guest's audit identity; other clients get no rules.
    return IsLocalHidClient(token) ? 0x1ff : 0;
}

void DumpGuestConnectionClass(const char *name)
{
    using GetClass = void *(*)(const char *);
    using ObjectClass = void *(*)(void *);
    using CopyMethods = void **(*)(void *, unsigned *);
    using MethodName = void *(*)(void *);
    using MethodImp = uint64_t (*)(void *);
    using GuestFree = void (*)(void *);
    const auto getClass = reinterpret_cast<GetClass>(GuestObjcRuntimeSymbol("_objc_getClass"));
    const auto objectClass = reinterpret_cast<ObjectClass>(GuestObjcRuntimeSymbol("_object_getClass"));
    const auto copyMethods = reinterpret_cast<CopyMethods>(GuestObjcRuntimeSymbol("_class_copyMethodList"));
    const auto methodName = reinterpret_cast<MethodName>(GuestObjcRuntimeSymbol("_method_getName"));
    const auto methodImp = reinterpret_cast<MethodImp>(GuestObjcRuntimeSymbol("_method_getImplementation"));
    const auto freeMethods = reinterpret_cast<GuestFree>(GuestObjcRuntimeSymbol("_free"));
    void *cls = getClass(name);
    if (!cls) return;
    for (unsigned meta = 0; meta < 2; ++meta) {
        unsigned count = 0;
        auto **methods = copyMethods(meta ? objectClass(cls) : cls, &count);
        if (!methods) continue;
        for (unsigned i = 0; i < count && i < 2048; ++i) {
            char selector[192] {};
            const auto address = hm_pac_strip_data(reinterpret_cast<uint64_t>(methodName(methods[i])));
            for (size_t n = 0; n + 1 < sizeof(selector); ++n) {
                if (hm_guest_copy_in(activeGuest, address + n,
                        reinterpret_cast<uint8_t *>(selector + n), 1) || !selector[n]) break;
            }
            if (!std::strstr(selector, "onnect") && !std::strstr(selector, "lient") &&
                !std::strstr(selector, "ervice") && !std::strstr(selector, "ndpoint") &&
                !std::strstr(selector, "nitialize") && !std::strstr(selector, "init") &&
                !std::strstr(selector, "ontext") && !std::strstr(selector, "actory") &&
                !std::strstr(selector, "shared") && !std::strstr(selector, "ctiv") &&
                !std::strstr(selector, "oreground")) continue;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosConnection",
                "%{public}s %{public}s%{public}s cache+0x%{public}llx", name, meta ? "+" : "-", selector,
                (unsigned long long)(hm_pac_strip_instruction(methodImp(methods[i])) - guestBegin));
        }
        freeMethods(methods);
    }
}

void RestoreExceptionObserver()
{
    GuestX18Guard x18Guard;
    if (!CurrentSession().exceptionObserverInstalled) return;
    using SetPreprocessor = uint64_t (*)(uint64_t);
    const auto setter = GuestObjcRuntimeSymbol("_objc_setExceptionPreprocessor");
    if (!setter) {
        CurrentSession().exceptionObserverInstalled = false;
        return;
    }
    SyncCurrentGuestX18();
    reinterpret_cast<SetPreprocessor>(setter)(CurrentSession().previousExceptionPreprocessor);
    CurrentSession().exceptionObserverInstalled = false;
}

void *ObserveSceneException(void *exception)
{
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    const auto previous = session.previousExceptionPreprocessor;
    RestoreExceptionObserver();
    if (previous && hm_pac_strip_instruction(previous) !=
            hm_pac_strip_instruction(reinterpret_cast<uint64_t>(ObserveSceneException))) {
        using Preprocessor = void *(*)(void *);
        SyncCurrentGuestX18();
        exception = reinterpret_cast<Preprocessor>(hm_pac_auth_function(previous))(exception);
    }
    if (!exception) {
        InstallExceptionObserver();
        return exception;
    }
    const auto *guest = activeGuest ? activeGuest : session.g_activeGuest;
    uiSnapshot.exceptionObject = reinterpret_cast<uint64_t>(exception);
    std::memset(uiSnapshot.exceptionName, 0, sizeof(uiSnapshot.exceptionName));
    std::memset(uiSnapshot.exceptionReason, 0, sizeof(uiSnapshot.exceptionReason));
    uiSnapshot.exceptionFrameCount = 0;
    using RegisterSelector = void *(*)(const char *);
    using GetClass = void *(*)(void *);
    using GetImp = uint64_t (*)(void *, void *);
    using Unary = void *(*)(void *, void *);
    auto call = [](void *object, const char *name) -> void * {
        if (!object) return nullptr;
        SyncCurrentGuestX18();
        auto selector = reinterpret_cast<void *>(hm_pac_strip_data(reinterpret_cast<uint64_t>(
            reinterpret_cast<RegisterSelector>(GuestObjcRuntimeSymbol("_sel_registerName"))(name))));
        SyncCurrentGuestX18();
        auto cls = reinterpret_cast<GetClass>(GuestObjcRuntimeSymbol("_object_getClass"))(object);
        if (!cls) return nullptr;
        SyncCurrentGuestX18();
        auto imp = reinterpret_cast<GetImp>(GuestObjcRuntimeSymbol("_class_getMethodImplementation"))(cls, selector);
        if (!imp) return nullptr;
        SyncCurrentGuestX18();
        return reinterpret_cast<Unary>(hm_pac_auth_function(imp))(object, selector);
    };
    auto copy = [&](const char *property, char *output, size_t capacity) {
        if (!guest) return;
        const auto text = reinterpret_cast<uint64_t>(call(call(exception, property), "UTF8String"));
        for (size_t n = 0; text && n + 1 < capacity; ++n) {
            uint8_t byte = 0;
            if (hm_guest_copy_in(guest, text + n, &byte, 1) || !byte) break;
            output[n] = byte >= 32 || byte == '\n' ? static_cast<char>(byte) : '?';
        }
    };
    uint64_t frame = reinterpret_cast<uint64_t>(__builtin_frame_address(0));
    while (guest && uiSnapshot.exceptionFrameCount < std::size(uiSnapshot.exceptionFrames)) {
        uint64_t record[2];
        if ((frame & 15) || hm_guest_copy_in(guest, frame,
                reinterpret_cast<uint8_t *>(record), sizeof(record))) break;
        uiSnapshot.exceptionFrames[uiSnapshot.exceptionFrameCount++] = hm_pac_strip_instruction(record[1]);
        const auto next = hm_pac_strip_data(record[0]);
        if (next <= frame) break;
        frame = next;
    }
    copy("name", uiSnapshot.exceptionName, sizeof(uiSnapshot.exceptionName));
    copy("reason", uiSnapshot.exceptionReason, sizeof(uiSnapshot.exceptionReason));
    OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosException",
        "ObserveSceneException: name=%{public}s reason=%{public}s",
        uiSnapshot.exceptionName, uiSnapshot.exceptionReason);
    std::ostringstream observedFrames;
    for (size_t index = 0; index < uiSnapshot.exceptionFrameCount; ++index)
        observedFrames << " 0x" << std::hex << uiSnapshot.exceptionFrames[index];
    const std::string framesText = observedFrames.str();
    OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosException",
        "Exception frames:%{public}s", framesText.c_str());
    using DlInfo = struct { const char *dli_fname; void *dli_fbase; const char *dli_sname; void *dli_saddr; };
    using DlAddrFn = int (*)(const void *, DlInfo *);
    if (const auto dladdrFn = reinterpret_cast<DlAddrFn>(GuestObjcRuntimeSymbol("_dladdr"))) {
        for (size_t index = 0; index < uiSnapshot.exceptionFrameCount && index < 12; ++index) {
            DlInfo info {};
            const uint64_t addr = uiSnapshot.exceptionFrames[index];
            SyncCurrentGuestX18();
            if (dladdrFn(reinterpret_cast<const void *>(addr), &info) && (info.dli_sname || info.dli_fname)) {
                const char *fname = info.dli_fname ? info.dli_fname : "?";
                if (const char *slash = std::strrchr(fname, '/')) fname = slash + 1;
                const uint64_t symOff = info.dli_saddr ? (addr - reinterpret_cast<uint64_t>(info.dli_saddr)) : 0;
                OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosException",
                    "  #%{public}zu %{public}s %{public}s+0x%{public}llx (0x%{public}llx)",
                    index, fname, info.dli_sname ? info.dli_sname : "?",
                    static_cast<unsigned long long>(symOff),
                    static_cast<unsigned long long>(addr));
            }
        }
    }
    {
        timespec ts {};
        clock_gettime(CLOCK_MONOTONIC, &ts);
        std::lock_guard<std::mutex> lock(session.exceptionMutex);
        session.lastExceptionName = uiSnapshot.exceptionName;
        session.lastExceptionReason = uiSnapshot.exceptionReason;
        session.lastExceptionFrames = framesText;
        session.lastExceptionTimestampNs = uint64_t(ts.tv_sec) * 1000000000ULL + ts.tv_nsec;
    }

    if (activeProbe && inspectingUiSnapshot && session.sceneEventCallbacks.load() == 0 &&
        session.fullSimulatorProcess.load(std::memory_order_acquire)) {
        RestoreExceptionObserver();
        siglongjmp(*activeProbe, 1);
    }
    // Re-install so subsequent unhandled exceptions after caught app exceptions
    // (such as Filza's internal license check) are still captured for crash logs.
    InstallExceptionObserver();
    return exception;
}

void InstallExceptionObserver()
{
    GuestX18Guard x18Guard;
    if (CurrentSession().exceptionObserverInstalled) return;
    using SetPreprocessor = uint64_t (*)(uint64_t);
    const auto setter = GuestObjcRuntimeSymbol("_objc_setExceptionPreprocessor");
    if (!setter) return;
    const auto observer = hm_pac_sign_pointer(reinterpret_cast<uint64_t>(ObserveSceneException), 0, 0);
    SyncCurrentGuestX18();
    CurrentSession().previousExceptionPreprocessor = reinterpret_cast<SetPreprocessor>(setter)(observer);
    CurrentSession().exceptionObserverInstalled = true;
}
#endif

extern "C" uint32_t hm_process_core_animation_port(void *process);

void SceneDelegateWillConnectOnMain(void *context)
{
#if defined(__aarch64__)
    auto *call = static_cast<SceneDelegateCall *>(context);
    using RegisterSelector = void *(*)(const char *);
    using GetObjectClass = void *(*)(void *);
    using GetMethodImplementation = void *(*)(void *, void *);
    const auto registerSelector = reinterpret_cast<RegisterSelector>(GuestObjcRuntimeSymbol("_sel_registerName"));
    const auto getObjectClass = reinterpret_cast<GetObjectClass>(GuestObjcRuntimeSymbol("_object_getClass"));
    const auto getImplementation = reinterpret_cast<GetMethodImplementation>(GuestObjcRuntimeSymbol("_class_getMethodImplementation"));
    void *selector = registerSelector("scene:willConnectToSession:options:");
    selector = reinterpret_cast<void *>(hm_pac_strip_data(reinterpret_cast<uint64_t>(selector)));
    void *implementation = getImplementation(getObjectClass(call->delegate), selector);
    if (!implementation) return;
    implementation = reinterpret_cast<void *>(hm_pac_sign_pointer(
        hm_pac_strip_instruction(reinterpret_cast<uint64_t>(implementation)), 0, 0));
    using Method = void (*)(void *, void *, void *, void *, void *);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "SceneDelegateWillConnectOnMain entry");
    reinterpret_cast<Method>(implementation)(call->delegate, selector, call->scene, call->session, call->options);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "SceneDelegateWillConnectOnMain returned");
    if (call->done) call->done->store(true, std::memory_order_release);
    if (call->returnJump) siglongjmp(*call->returnJump, 1);
#endif
}

} // namespace hm::probe
