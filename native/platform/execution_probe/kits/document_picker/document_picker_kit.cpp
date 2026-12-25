#include "document_picker_kit.h"

#include <algorithm>
#include <atomic>
#include <cstdio>
#include <cstring>
#include <deque>
#include <fcntl.h>
#include <mutex>
#include <string>
#include <sys/stat.h>
#include <thread>
#include <unistd.h>
#include <unordered_map>
#include <vector>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {

struct PickerInstanceState {
    uint64_t handle = 0;
    void *delegate = nullptr;
    bool allowsMultipleSelection = false;
    bool asCopy = true;
    uint64_t mode = 0;
};

struct PendingPickerRequest {
    uint64_t requestId = 0;
    uint64_t handle = 0;
    bool allowsMultiple = false;
    bool asCopy = true;
    bool isDocumentBrowser = false;
    std::string dataRoot;
    void *picker = nullptr;   // retained UIDocumentPickerViewController or UIDocumentBrowserViewController
    void *delegate = nullptr; // retained delegate
};

struct PendingPickerResult {
    uint64_t requestId = 0;
    bool cancelled = true;
    std::vector<std::string> guestPaths;
};

std::mutex gDocPickerMutex;
struct DocPickerGuestState {
    bool installed = false;
    bool pickerSwizzled = false;
    bool urlSecuritySwizzled = false;
    void *origPresentVC = nullptr;
};
PerGuestState<DocPickerGuestState> gDocPickerGuest;
std::atomic<uint64_t> gNextRequestId {1};
std::atomic<uint32_t> gPendingResultCount {0};
std::unordered_map<void *, PickerInstanceState> gPickerInstances;
std::deque<PendingPickerRequest> gPendingRequests;
std::vector<PendingPickerRequest> gActiveRequests;
std::deque<PendingPickerResult> gPendingResults;

std::string EscapeJson(const std::string &in)
{
    std::string out;
    out.reserve(in.size() + 8);
    for (char c : in) {
        if (c == '\\') out += "\\\\";
        else if (c == '"') out += "\\\"";
        else if (c == '\n') out += "\\n";
        else if (c == '\r') out += "\\r";
        else out += c;
    }
    return out;
}

std::vector<std::string> ParseJsonStringArray(const char *json)
{
    std::vector<std::string> out;
    if (!json) return out;
    const char *p = json;
    while (*p) {
        while (*p && *p != '"') ++p;
        if (*p != '"') break;
        ++p;
        std::string item;
        while (*p && *p != '"') {
            if (*p == '\\' && p[1]) {
                ++p;
                if (*p == 'n') item += '\n';
                else if (*p == 'r') item += '\r';
                else if (*p == 't') item += '\t';
                else item += *p;
            } else {
                item += *p;
            }
            ++p;
        }
        if (*p == '"') ++p;
        if (!item.empty()) out.push_back(std::move(item));
    }
    return out;
}

void EnsureDir(const std::string &dir)
{
    if (!dir.empty()) {
        ::mkdir(dir.c_str(), 0755);
    }
}

bool NeedsContainerCopy(const std::string &path, const std::string &dataRoot)
{
    if (path.empty() || dataRoot.empty()) return false;
    static const std::string kGuestPrefix = "/HarmoniosData";
    if (path.rfind(kGuestPrefix, 0) == 0) return false;
    if (path.rfind(dataRoot, 0) == 0) return false;
    struct stat st {};
    return ::stat(path.c_str(), &st) == 0 && S_ISREG(st.st_mode);
}

std::string MapOrCopyPathToGuestContainer(
    const std::string &srcPath, const std::string &dataRoot, uint64_t requestId, size_t index)
{
    if (srcPath.empty()) return srcPath;
    static const std::string kGuestPrefix = "/HarmoniosData";
    if (srcPath.rfind(kGuestPrefix, 0) == 0) return srcPath;
    if (dataRoot.empty()) return srcPath;
    if (srcPath.rfind(dataRoot, 0) == 0) {
        return kGuestPrefix + srcPath.substr(dataRoot.size());
    }

    struct stat st {};
    if (::stat(srcPath.c_str(), &st) != 0 || !S_ISREG(st.st_mode)) {
        return srcPath;
    }

    const int srcFd = ::open(srcPath.c_str(), O_RDONLY);
    if (srcFd < 0) return srcPath;

    std::string baseName;
    const size_t slash = srcPath.find_last_of('/');
    baseName = (slash != std::string::npos) ? srcPath.substr(slash + 1) : srcPath;
    if (baseName.empty() || baseName == "." || baseName == "..") {
        baseName = "document_" + std::to_string(index);
    }
    for (char &c : baseName) {
        if (c == '/' || c == '\\' || c == '\0') c = '_';
    }

    const std::string relSubDir = "/tmp/hm_docpicker/" + std::to_string(requestId);
    EnsureDir(dataRoot + "/tmp");
    EnsureDir(dataRoot + "/tmp/hm_docpicker");
    EnsureDir(dataRoot + relSubDir);

    std::string dstHost = dataRoot + relSubDir + "/" + baseName;
    std::string dstGuest = kGuestPrefix + relSubDir + "/" + baseName;
    struct stat existSt {};
    if (::stat(dstHost.c_str(), &existSt) == 0) {
        const std::string prefixed = std::to_string(index) + "_" + baseName;
        dstHost = dataRoot + relSubDir + "/" + prefixed;
        dstGuest = kGuestPrefix + relSubDir + "/" + prefixed;
    }

    const int dstFd = ::open(dstHost.c_str(), O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (dstFd < 0) {
        ::close(srcFd);
        return srcPath;
    }

    char buf[65536];
    bool ok = true;
    for (;;) {
        const ssize_t n = ::read(srcFd, buf, sizeof(buf));
        if (n < 0) {
            ok = false;
            break;
        }
        if (n == 0) break;
        const char *p = buf;
        ssize_t rem = n;
        while (rem > 0) {
            const ssize_t w = ::write(dstFd, p, static_cast<size_t>(rem));
            if (w <= 0) {
                ok = false;
                break;
            }
            p += w;
            rem -= w;
        }
        if (!ok) break;
    }

    ::close(dstFd);
    ::close(srcFd);
    if (!ok) {
        ::unlink(dstHost.c_str());
        return srcPath;
    }
    return dstGuest;
}

void *InitAsBaseUIViewController(void *self)
{
    if (!self) return nullptr;
    GuestSceneCalls calls;
    if (void *vcCls = calls.getClass("UIViewController")) {
        using GetMethodFn = void *(*)(void *, void *);
        using GetImpFn = void *(*)(void *);
        const auto getMethod = reinterpret_cast<GetMethodFn>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
        const auto getImp = reinterpret_cast<GetImpFn>(GuestObjcRuntimeSymbol("_method_getImplementation"));
        void *sel = calls.selector("initWithNibName:bundle:");
        if (getMethod && getImp && sel) {
            if (void *m = getMethod(vcCls, sel)) {
                if (void *rawImp = getImp(m)) {
                    void *imp = reinterpret_cast<void *>(hm_pac_strip_instruction(reinterpret_cast<uint64_t>(rawImp)));
                    if (imp) {
                        SyncCurrentGuestX18();
                        using InitNibFn = void *(*)(void *, void *, void *, void *);
                        return reinterpret_cast<InitNibFn>(imp)(self, sel, nullptr, nullptr);
                    }
                }
            }
        }
    }
    return self;
}

void CallUIViewControllerDealloc(void *self)
{
    if (!self) return;
    GuestSceneCalls calls;
    if (void *vcCls = calls.getClass("UIViewController")) {
        using GetMethodFn = void *(*)(void *, void *);
        using GetImpFn = void *(*)(void *);
        const auto getMethod = reinterpret_cast<GetMethodFn>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
        const auto getImp = reinterpret_cast<GetImpFn>(GuestObjcRuntimeSymbol("_method_getImplementation"));
        void *sel = calls.selector("dealloc");
        if (getMethod && getImp && sel) {
            if (void *m = getMethod(vcCls, sel)) {
                if (void *rawImp = getImp(m)) {
                    void *imp = reinterpret_cast<void *>(hm_pac_strip_instruction(reinterpret_cast<uint64_t>(rawImp)));
                    if (imp) {
                        SyncCurrentGuestX18();
                        using DeallocFn = void (*)(void *, void *);
                        reinterpret_cast<DeallocFn>(imp)(self, sel);
                        return;
                    }
                }
            }
        }
    }
    CallNSObjectDealloc(self);
}

void *RegisterDocPickerInstance(void *self, bool asCopy, uint64_t mode)
{
    void *obj = InitAsBaseUIViewController(self);
    if (!obj) return nullptr;
    PickerInstanceState st;
    st.handle = CurrentSession().logicalPid;
    st.asCopy = asCopy;
    st.mode = mode;
    std::lock_guard<std::mutex> lock(gDocPickerMutex);
    gPickerInstances[obj] = st;
    return obj;
}

void *HookDocPickerInitOpeningTypes(void *self, void *, void *)
{
    GuestX18Guard guard;
    return RegisterDocPickerInstance(self, false, 1);
}

void *HookDocPickerInitOpeningTypesAsCopy(void *self, void *, void *, bool asCopy)
{
    GuestX18Guard guard;
    return RegisterDocPickerInstance(self, asCopy, asCopy ? 0 : 1);
}

void *HookDocPickerInitDocTypesMode(void *self, void *, void *, uint64_t mode)
{
    GuestX18Guard guard;
    return RegisterDocPickerInstance(self, mode == 0, mode);
}

void *HookDocPickerInitExportingURLs(void *self, void *, void *)
{
    GuestX18Guard guard;
    return RegisterDocPickerInstance(self, false, 2);
}

void *HookDocPickerInitExportingURLsAsCopy(void *self, void *, void *, bool asCopy)
{
    GuestX18Guard guard;
    return RegisterDocPickerInstance(self, asCopy, asCopy ? 2 : 3);
}

void *HookDocPickerInitURLMode(void *self, void *, void *, uint64_t mode)
{
    GuestX18Guard guard;
    return RegisterDocPickerInstance(self, mode == 0 || mode == 2, mode);
}

void HookDocPickerSetDelegate(void *self, void *, void *delegate)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gDocPickerMutex);
    auto &st = gPickerInstances[self];
    if (st.handle == 0) st.handle = CurrentSession().logicalPid;
    st.delegate = delegate;
}

void *HookDocPickerDelegate(void *self, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gDocPickerMutex);
    auto it = gPickerInstances.find(self);
    return (it != gPickerInstances.end()) ? it->second.delegate : nullptr;
}

void HookDocPickerSetAllowsMultiple(void *self, void *, bool allows)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gDocPickerMutex);
    auto &st = gPickerInstances[self];
    if (st.handle == 0) st.handle = CurrentSession().logicalPid;
    st.allowsMultipleSelection = allows;
}

bool HookDocPickerAllowsMultiple(void *self, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gDocPickerMutex);
    auto it = gPickerInstances.find(self);
    return (it != gPickerInstances.end()) ? it->second.allowsMultipleSelection : false;
}

uint64_t HookDocPickerMode(void *self, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gDocPickerMutex);
    auto it = gPickerInstances.find(self);
    return (it != gPickerInstances.end()) ? it->second.mode : 0;
}

void HookDocPickerDealloc(void *self, void *)
{
    GuestX18Guard guard;
    {
        std::lock_guard<std::mutex> lock(gDocPickerMutex);
        gPickerInstances.erase(self);
    }
    CallUIViewControllerDealloc(self);
}

bool HookUrlStartSecurityScoped(void *, void *)
{
    GuestX18Guard guard;
    return true;
}

void HookPresentViewController(void *self, void *cmd, void *vcToPresent, bool animated, void *completion)
{
    GuestX18Guard guard;
    if (vcToPresent) {
        GuestSceneCalls calls;
        const char *vcClassName = calls.getClassName(calls.getObjectClass(vcToPresent));
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDocPicker",
            "presentViewController: vc=%{public}p class=%{public}s",
            vcToPresent, vcClassName ? vcClassName : "null");
        void *docPickerCls = calls.getClass("UIDocumentPickerViewController");
        void *docBrowserCls = calls.getClass("UIDocumentBrowserViewController");
        using IsKindFn = bool (*)(void *, void *, void *);
        void *isKindImp = calls.lookup(vcToPresent, "isKindOfClass:");
        const bool isDocPicker = docPickerCls && isKindImp &&
            reinterpret_cast<IsKindFn>(isKindImp)(vcToPresent, calls.selector("isKindOfClass:"), docPickerCls);
        const bool isDocBrowser = !isDocPicker && docBrowserCls && isKindImp &&
            reinterpret_cast<IsKindFn>(isKindImp)(vcToPresent, calls.selector("isKindOfClass:"), docBrowserCls);
        if (isDocPicker || isDocBrowser) {
            void *delegate = nullptr;
            bool multiple = false;
            bool asCopy = true;
            bool foundTracked = false;
            {
                std::lock_guard<std::mutex> lock(gDocPickerMutex);
                auto it = gPickerInstances.find(vcToPresent);
                if (it != gPickerInstances.end()) {
                    delegate = it->second.delegate;
                    multiple = it->second.allowsMultipleSelection;
                    asCopy = it->second.asCopy;
                    foundTracked = true;
                }
            }
            if (!delegate && calls.lookup(vcToPresent, "delegate")) {
                delegate = calls.callObject(vcToPresent, "delegate");
            }
            if (!foundTracked) {
                multiple = calls.lookup(vcToPresent, "allowsMultipleSelection")
                    ? (calls.callCount(vcToPresent, "allowsMultipleSelection") != 0)
                    : (calls.lookup(vcToPresent, "allowsPickingMultipleItems")
                        ? (calls.callCount(vcToPresent, "allowsPickingMultipleItems") != 0) : false);
            }
            calls.callObject(vcToPresent, "retain");
            if (delegate) calls.callObject(delegate, "retain");

            auto &session = CurrentSession();
            const uint64_t reqId = gNextRequestId.fetch_add(1, std::memory_order_relaxed);
            PendingPickerRequest req;
            req.requestId = reqId;
            req.handle = session.logicalPid;
            req.allowsMultiple = multiple;
            req.asCopy = asCopy;
            req.isDocumentBrowser = isDocBrowser;
            req.dataRoot = (session.g_activeGuest && !session.g_activeGuest->dataRoot.empty())
                ? session.g_activeGuest->dataRoot : std::string();
            req.picker = vcToPresent;
            req.delegate = delegate;
            {
                std::lock_guard<std::mutex> lock(gDocPickerMutex);
                gPendingRequests.push_back(req);
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDocPicker",
                "Intercepted %{public}s present: id=%{public}llu multiple=%{public}d asCopy=%{public}d delegate=%{public}p",
                isDocBrowser ? "UIDocumentBrowserViewController" : "UIDocumentPickerViewController",
                (unsigned long long)reqId, int(multiple), int(asCopy), delegate);
            if (completion) InvokeVoidBlock(completion);
            return;
        }
    }
    if (void *orig = gDocPickerGuest.current().origPresentVC) {
        if (vcToPresent) {
            auto &session = CurrentSession();
            session.metalDirectBlockedByUiOverlay.store(true, std::memory_order_release);
            session.lastMetalDirectPresentNs.store(0, std::memory_order_release);
            session.guestSurfaceNeedsPresent.store(true, std::memory_order_release);
            session.sceneNeedsFrame.store(true, std::memory_order_release);
            if (session.frameSchedule) hm_frame_schedule_arm_settle(session.frameSchedule);
        }
        SyncCurrentGuestX18();
        using OrigFn = void (*)(void *, void *, void *, bool, void *);
        reinterpret_cast<OrigFn>(orig)(self, cmd, vcToPresent, animated, completion);
    }
}

void EnqueueResolvedPickerResult(PendingPickerResult res)
{
    std::lock_guard<std::mutex> lock(gDocPickerMutex);
    gPendingResults.push_back(std::move(res));
    gPendingResultCount.fetch_add(1, std::memory_order_release);
}

} // namespace

void ResetDocumentPickerKit()
{
    gDocPickerGuest.eraseCurrent();
    const uint64_t myHandle = CurrentSession().logicalPid;
    std::lock_guard<std::mutex> lock(gDocPickerMutex);
    auto matchHandle = [myHandle](const PendingPickerRequest &r) {
        return myHandle == 0 || r.handle == myHandle;
    };
    gPendingRequests.erase(
        std::remove_if(gPendingRequests.begin(), gPendingRequests.end(), matchHandle),
        gPendingRequests.end());
    gActiveRequests.erase(
        std::remove_if(gActiveRequests.begin(), gActiveRequests.end(), matchHandle),
        gActiveRequests.end());
    for (auto it = gPickerInstances.begin(); it != gPickerInstances.end(); ) {
        if (myHandle == 0 || it->second.handle == myHandle) {
            it = gPickerInstances.erase(it);
        } else {
            ++it;
        }
    }
}

bool InstallDocumentPickerKit(GuestSceneCalls &calls)
{
    auto &gs = gDocPickerGuest.current();
    bool installedAny = false;
    if (!gs.installed) {
        void *vcCls = calls.getClass("UIViewController");
        if (vcCls) {
            void *orig = SwizzleInstanceMethod(
                calls, vcCls, "presentViewController:animated:completion:",
                reinterpret_cast<void *>(&HookPresentViewController));
            if (orig) {
                gs.origPresentVC = orig;
                gs.installed = true;
                installedAny = true;
            }
        }
    }
    if (!gs.pickerSwizzled) {
        if (void *dpCls = calls.getClass("UIDocumentPickerViewController")) {
            SwizzleInstanceMethod(calls, dpCls, "initForOpeningContentTypes:",
                reinterpret_cast<void *>(&HookDocPickerInitOpeningTypes));
            SwizzleInstanceMethod(calls, dpCls, "initForOpeningContentTypes:asCopy:",
                reinterpret_cast<void *>(&HookDocPickerInitOpeningTypesAsCopy));
            SwizzleInstanceMethod(calls, dpCls, "initWithDocumentTypes:inMode:",
                reinterpret_cast<void *>(&HookDocPickerInitDocTypesMode));
            SwizzleInstanceMethod(calls, dpCls, "initForExportingURLs:",
                reinterpret_cast<void *>(&HookDocPickerInitExportingURLs));
            SwizzleInstanceMethod(calls, dpCls, "initForExportingURLs:asCopy:",
                reinterpret_cast<void *>(&HookDocPickerInitExportingURLsAsCopy));
            SwizzleInstanceMethod(calls, dpCls, "initWithURL:inMode:",
                reinterpret_cast<void *>(&HookDocPickerInitURLMode));
            SwizzleInstanceMethod(calls, dpCls, "initWithURLs:inMode:",
                reinterpret_cast<void *>(&HookDocPickerInitURLMode));
            SwizzleInstanceMethod(calls, dpCls, "setDelegate:",
                reinterpret_cast<void *>(&HookDocPickerSetDelegate));
            SwizzleInstanceMethod(calls, dpCls, "delegate",
                reinterpret_cast<void *>(&HookDocPickerDelegate));
            SwizzleInstanceMethod(calls, dpCls, "setAllowsMultipleSelection:",
                reinterpret_cast<void *>(&HookDocPickerSetAllowsMultiple));
            SwizzleInstanceMethod(calls, dpCls, "allowsMultipleSelection",
                reinterpret_cast<void *>(&HookDocPickerAllowsMultiple));
            SwizzleInstanceMethod(calls, dpCls, "documentPickerMode",
                reinterpret_cast<void *>(&HookDocPickerMode));
            SwizzleInstanceMethod(calls, dpCls, "dealloc",
                reinterpret_cast<void *>(&HookDocPickerDealloc));
            gs.pickerSwizzled = true;
            installedAny = true;
        }
    }
    if (!gs.urlSecuritySwizzled) {
        if (void *urlCls = calls.getClass("NSURL")) {
            SwizzleInstanceMethod(calls, urlCls, "startAccessingSecurityScopedResource",
                reinterpret_cast<void *>(&HookUrlStartSecurityScoped));
            SwizzleInstanceMethod(calls, urlCls, "stopAccessingSecurityScopedResource",
                reinterpret_cast<void *>(&HookNoopVoid));
            gs.urlSecuritySwizzled = true;
        }
    }
    return installedAny;
}

void DispatchDocumentPickerEvents(GuestSceneCalls &calls)
{
    if (gPendingResultCount.load(std::memory_order_acquire) == 0) return;

    const uint64_t myHandle = CurrentSession().logicalPid;
    std::vector<std::pair<PendingPickerRequest, PendingPickerResult>> ready;
    {
        std::lock_guard<std::mutex> lock(gDocPickerMutex);
        std::deque<PendingPickerResult> remaining;
        while (!gPendingResults.empty()) {
            PendingPickerResult res = std::move(gPendingResults.front());
            gPendingResults.pop_front();
            bool matched = false;
            bool belongsToOther = false;
            for (auto it = gActiveRequests.begin(); it != gActiveRequests.end(); ++it) {
                if (it->requestId == res.requestId) {
                    if (myHandle != 0 && it->handle != 0 && it->handle != myHandle) {
                        belongsToOther = true;
                    } else {
                        ready.emplace_back(std::move(*it), std::move(res));
                        gActiveRequests.erase(it);
                        matched = true;
                    }
                    break;
                }
            }
            if (belongsToOther && !matched) {
                remaining.push_back(std::move(res));
            }
        }
        gPendingResults.swap(remaining);
        gPendingResultCount.store(static_cast<uint32_t>(gPendingResults.size()), std::memory_order_release);
    }
    if (ready.empty()) return;

    void *nsUrlCls = calls.getClass("NSURL");
    void *nsMutArrCls = calls.getClass("NSMutableArray");
    using RespondsFn = bool (*)(void *, void *, void *);
    for (auto &item : ready) {
        auto &req = item.first;
        auto &res = item.second;
        if (req.delegate && req.picker) {
            void *delegate = req.delegate;
            void *respondsImp = calls.lookup(delegate, "respondsToSelector:");
            auto respondsTo = [&](const char *selName) -> bool {
                if (!respondsImp) return false;
                SyncCurrentGuestX18();
                return reinterpret_cast<RespondsFn>(respondsImp)(
                    delegate, calls.selector("respondsToSelector:"), calls.selector(selName));
            };
            if (res.cancelled || res.guestPaths.empty()) {
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDocPicker",
                    "Delivering documentPickerWasCancelled id=%{public}llu", (unsigned long long)req.requestId);
                if (respondsTo("documentPickerWasCancelled:")) {
                    calls.callObjects(req.delegate, "documentPickerWasCancelled:", req.picker);
                }
            } else if (nsUrlCls && nsMutArrCls) {
                void *urls = calls.callObject(nsMutArrCls, "array");
                void *firstUrl = nullptr;
                for (const auto &p : res.guestPaths) {
                    void *nsPath = Utf8ToGuestString(calls, p.c_str());
                    void *url = nsPath ? calls.callObjects(nsUrlCls, "fileURLWithPath:", nsPath) : nullptr;
                    if (url) {
                        if (!firstUrl) firstUrl = url;
                        calls.callObjects(urls, "addObject:", url);
                    }
                }
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDocPicker",
                    "Delivering picked documents id=%{public}llu count=%{public}zu",
                    (unsigned long long)req.requestId, res.guestPaths.size());
                if (req.isDocumentBrowser) {
                    if (respondsTo("documentBrowser:didPickDocumentsAtURLs:")) {
                        calls.callObjects(req.delegate, "documentBrowser:didPickDocumentsAtURLs:", req.picker, urls);
                    } else if (respondsTo("documentBrowser:didPickDocumentURLs:")) {
                        calls.callObjects(req.delegate, "documentBrowser:didPickDocumentURLs:", req.picker, urls);
                    }
                } else {
                    if (respondsTo("documentPicker:didPickDocumentsAtURLs:")) {
                        calls.callObjects(req.delegate, "documentPicker:didPickDocumentsAtURLs:", req.picker, urls);
                    } else if (firstUrl && respondsTo("documentPicker:didPickDocumentAtURL:")) {
                        calls.callObjects(req.delegate, "documentPicker:didPickDocumentAtURL:", req.picker, firstUrl);
                    }
                }
            }
        }
        if (req.delegate) calls.callObject(req.delegate, "release");
        if (req.picker) calls.callObject(req.picker, "release");
    }
}

} // namespace hm::probe::kits

extern "C" size_t hm_docpicker_poll_request(uint64_t handle, char *outJson, size_t capacity)
{
    if (!outJson || capacity < 2) return 0;
    outJson[0] = '\0';
    std::lock_guard<std::mutex> lock(hm::probe::kits::gDocPickerMutex);
    for (auto it = hm::probe::kits::gPendingRequests.begin(); it != hm::probe::kits::gPendingRequests.end(); ++it) {
        if (handle != 0 && it->handle != 0 && it->handle != handle) continue;
        hm::probe::kits::PendingPickerRequest req = std::move(*it);
        hm::probe::kits::gPendingRequests.erase(it);
        const std::string json = std::string("{\"id\":") + std::to_string(req.requestId) +
            ",\"multiple\":" + (req.allowsMultiple ? "true" : "false") +
            ",\"dataRoot\":\"" + hm::probe::kits::EscapeJson(req.dataRoot) + "\"}";
        hm::probe::kits::gActiveRequests.push_back(std::move(req));
        const size_t n = json.size() < capacity - 1 ? json.size() : capacity - 1;
        std::memcpy(outJson, json.data(), n);
        outJson[n] = '\0';
        return n;
    }
    return 0;
}

extern "C" bool hm_docpicker_post_result(uint64_t, uint64_t requestId, bool cancelled, const char *pathsJson)
{
    std::vector<std::string> rawPaths = hm::probe::kits::ParseJsonStringArray(pathsJson);
    std::string dataRoot;
    {
        std::lock_guard<std::mutex> lock(hm::probe::kits::gDocPickerMutex);
        for (const auto &r : hm::probe::kits::gActiveRequests) {
            if (r.requestId == requestId) {
                dataRoot = r.dataRoot;
                break;
            }
        }
        if (dataRoot.empty()) {
            for (const auto &r : hm::probe::kits::gPendingRequests) {
                if (r.requestId == requestId) {
                    dataRoot = r.dataRoot;
                    break;
                }
            }
        }
    }

    bool needsAsyncCopy = false;
    if (!cancelled && !dataRoot.empty()) {
        for (const auto &p : rawPaths) {
            if (hm::probe::kits::NeedsContainerCopy(p, dataRoot)) {
                needsAsyncCopy = true;
                break;
            }
        }
    }

    if (needsAsyncCopy) {
        std::thread([requestId, cancelled, rawPaths = std::move(rawPaths), dataRoot = std::move(dataRoot)]() mutable {
            hm::probe::kits::PendingPickerResult res;
            res.requestId = requestId;
            res.cancelled = cancelled;
            res.guestPaths.reserve(rawPaths.size());
            for (size_t i = 0; i < rawPaths.size(); ++i) {
                res.guestPaths.push_back(
                    hm::probe::kits::MapOrCopyPathToGuestContainer(rawPaths[i], dataRoot, requestId, i));
            }
            hm::probe::kits::EnqueueResolvedPickerResult(std::move(res));
        }).detach();
        return true;
    }

    hm::probe::kits::PendingPickerResult res;
    res.requestId = requestId;
    res.cancelled = cancelled;
    res.guestPaths.reserve(rawPaths.size());
    for (size_t i = 0; i < rawPaths.size(); ++i) {
        res.guestPaths.push_back(
            hm::probe::kits::MapOrCopyPathToGuestContainer(rawPaths[i], dataRoot, requestId, i));
    }
    hm::probe::kits::EnqueueResolvedPickerResult(std::move(res));
    return true;
}
#else
namespace hm::probe::kits {
void ResetDocumentPickerKit() {}
bool InstallDocumentPickerKit(GuestSceneCalls &) { return false; }
void DispatchDocumentPickerEvents(GuestSceneCalls &) {}
}
extern "C" size_t hm_docpicker_poll_request(uint64_t, char *outJson, size_t)
{
    if (outJson) outJson[0] = '\0';
    return 0;
}
extern "C" bool hm_docpicker_post_result(uint64_t, uint64_t, bool, const char *) { return false; }
#endif
