#include "document_picker_kit.h"

#include <atomic>
#include <cstdio>
#include <cstring>
#include <deque>
#include <mutex>
#include <string>
#include <vector>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {

struct PendingPickerRequest {
    uint64_t requestId = 0;
    uint64_t handle = 0;
    bool allowsMultiple = false;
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
    void *origPresentVC = nullptr;
};
PerGuestState<DocPickerGuestState> gDocPickerGuest;
std::atomic<uint64_t> gNextRequestId {1};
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
            void *delegate = calls.lookup(vcToPresent, "delegate")
                ? calls.callObject(vcToPresent, "delegate") : nullptr;
            const bool multiple = calls.lookup(vcToPresent, "allowsMultipleSelection")
                ? (calls.callCount(vcToPresent, "allowsMultipleSelection") != 0)
                : (calls.lookup(vcToPresent, "allowsPickingMultipleItems")
                    ? (calls.callCount(vcToPresent, "allowsPickingMultipleItems") != 0) : false);
            calls.callObject(vcToPresent, "retain");
            if (delegate) calls.callObject(delegate, "retain");

            auto &session = CurrentSession();
            const uint64_t reqId = gNextRequestId.fetch_add(1, std::memory_order_relaxed);
            PendingPickerRequest req;
            req.requestId = reqId;
            req.handle = session.logicalPid;
            req.allowsMultiple = multiple;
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
                "Intercepted %{public}s present: id=%{public}llu multiple=%{public}d delegate=%{public}p",
                isDocBrowser ? "UIDocumentBrowserViewController" : "UIDocumentPickerViewController",
                (unsigned long long)reqId, int(multiple), delegate);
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
        using OrigFn = void (*)(void *, void *, void *, bool, void *);
        reinterpret_cast<OrigFn>(orig)(self, cmd, vcToPresent, animated, completion);
    }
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
}

bool InstallDocumentPickerKit(GuestSceneCalls &calls)
{
    auto &gs = gDocPickerGuest.current();
    if (gs.installed) return false;
    void *vcCls = calls.getClass("UIViewController");
    if (!vcCls) return false;
    void *orig = SwizzleInstanceMethod(
        calls, vcCls, "presentViewController:animated:completion:",
        reinterpret_cast<void *>(&HookPresentViewController));
    if (!orig) return false;
    gs.origPresentVC = orig;
    gs.installed = true;
    return true;
}

void DispatchDocumentPickerEvents(GuestSceneCalls &calls)
{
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
    hm::probe::kits::PendingPickerResult res;
    res.requestId = requestId;
    res.cancelled = cancelled;
    res.guestPaths = hm::probe::kits::ParseJsonStringArray(pathsJson);
    {
        std::lock_guard<std::mutex> lock(hm::probe::kits::gDocPickerMutex);
        hm::probe::kits::gPendingResults.push_back(std::move(res));
    }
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
