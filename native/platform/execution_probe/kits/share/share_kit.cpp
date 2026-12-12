#include "share_kit.h"

#include <atomic>
#include <cctype>
#include <cstdio>
#include <cstring>
#include <ctime>
#include <deque>
#include <mutex>
#include <string>
#include <sys/stat.h>
#include <unordered_map>
#include <vector>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {

struct ShareItem {
    std::string type;  // "text" | "url" | "file"
    std::string value; // UTF-8 text, URL string, or host file path
    std::string mime;  // optional MIME / UTD hint
    std::string title; // optional display title
};

struct PendingShareRequest {
    uint64_t requestId = 0;
    uint64_t handle = 0;
    std::string dataRoot;
    std::vector<ShareItem> items;
    void *activityVC = nullptr;        // retained UIActivityViewController
    void *completionHandler = nullptr; // retained completionWithItemsHandler block (optional)
};

struct PendingShareResult {
    uint64_t requestId = 0;
    bool completed = false;
};

struct PendingOpenUrl {
    uint64_t handle = 0;
    std::string url;
};

std::mutex gShareMutex;
struct ShareGuestState {
    bool installed = false;
    void *origPresentVC = nullptr;
    void *origInitActivityVC = nullptr;
};
PerGuestState<ShareGuestState> gShareGuest;
std::atomic<uint64_t> gNextRequestId {1};
std::unordered_map<void *, void *> gCapturedActivityItems; // UIActivityViewController* -> retained NSArray*
std::deque<PendingShareRequest> gPendingRequests;
std::vector<PendingShareRequest> gActiveRequests;
std::deque<PendingShareResult> gPendingResults;
std::deque<PendingOpenUrl> gPendingOpenUrls;

std::string EscapeJson(const std::string &in)
{
    std::string out;
    out.reserve(in.size() + 8);
    for (char c : in) {
        if (c == '\\') out += "\\\\";
        else if (c == '"') out += "\\\"";
        else if (c == '\n') out += "\\n";
        else if (c == '\r') out += "\\r";
        else if (c == '\t') out += "\\t";
        else if (static_cast<unsigned char>(c) < 0x20) continue;
        else out += c;
    }
    return out;
}

void EnsureDir(const std::string &path)
{
    if (path.empty()) return;
    mkdir(path.c_str(), 0755);
}

std::string GuestPathToHostPath(const std::string &guestPath, const std::string &dataRoot)
{
    if (dataRoot.empty()) return guestPath;
    const std::string prefix = "/HarmoniosData";
    if (guestPath.rfind(prefix, 0) == 0) {
        return dataRoot + guestPath.substr(prefix.size());
    }
    return guestPath;
}

void InvokeShareCompletionBlock(void *block, bool completed)
{
    if (!block) return;
    struct ObjCBlockLiteral {
        void *isa;
        int flags;
        int reserved;
        void *invoke;
    };
    auto *lit = reinterpret_cast<ObjCBlockLiteral *>(block);
    if (!lit->invoke) return;
    using CompletionFn = void (*)(void *, void *, bool, void *, void *);
    auto fn = reinterpret_cast<CompletionFn>(hm_pac_sign_pointer(reinterpret_cast<uint64_t>(lit->invoke), 0, 0));
    SyncCurrentGuestX18();
    fn(block, nullptr, completed, nullptr, nullptr);
}

void *HookInitWithActivityItems(void *self, void *cmd, void *activityItems, void *appActivities)
{
    GuestX18Guard guard;
    void *result = nullptr;
    if (void *orig = gShareGuest.current().origInitActivityVC) {
        using OrigFn = void *(*)(void *, void *, void *, void *);
        result = reinterpret_cast<OrigFn>(orig)(self, cmd, activityItems, appActivities);
    }
    if (result && activityItems) {
        GuestSceneCalls calls;
        calls.callObject(activityItems, "retain");
        std::lock_guard<std::mutex> lock(gShareMutex);
        auto it = gCapturedActivityItems.find(result);
        if (it != gCapturedActivityItems.end() && it->second) {
            calls.callObject(it->second, "release");
        }
        gCapturedActivityItems[result] = activityItems;
    }
    return result;
}

std::vector<ShareItem> ExtractActivityItems(GuestSceneCalls &calls, void *itemsArray,
    const std::string &dataRoot, uint64_t reqId)
{
    std::vector<ShareItem> out;
    if (!itemsArray) return out;
    void *nsStringCls = calls.getClass("NSString");
    void *nsUrlCls = calls.getClass("NSURL");
    void *uiImageCls = calls.getClass("UIImage");
    void *nsDataCls = calls.getClass("NSData");

    using IsKindFn = bool (*)(void *, void *, void *);
    using BytesFn = const void *(*)(void *, void *);
    using UIImagePngFn = void *(*)(void *);
    using DlsymFn = void *(*)(void *, const char *);
    const auto dlsym = reinterpret_cast<DlsymFn>(HmGuestObjcRuntimeSymbol("_dlsym"));
    UIImagePngFn pngRepFn = nullptr;
    if (dlsym) {
        auto *global = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
        if (void *sym = dlsym(global, "UIImagePNGRepresentation")) {
            pngRepFn = reinterpret_cast<UIImagePngFn>(hm_pac_sign_pointer(reinterpret_cast<uint64_t>(sym), 0, 0));
        }
    }

    const unsigned long count = calls.callCount(itemsArray, "count");
    for (unsigned long i = 0; i < count && i < 16; ++i) {
        void *item = calls.callObjects(itemsArray, "objectAtIndex:", reinterpret_cast<void *>(i));
        if (!item) continue;
        void *isKindImp = calls.lookup(item, "isKindOfClass:");
        auto isKind = [&](void *cls) -> bool {
            return cls && isKindImp &&
                reinterpret_cast<IsKindFn>(isKindImp)(item, calls.selector("isKindOfClass:"), cls);
        };

        if (isKind(nsStringCls)) {
            std::string s = GuestStringToUtf8(calls, item);
            if (!s.empty()) {
                ShareItem si;
                si.type = (s.rfind("http://", 0) == 0 || s.rfind("https://", 0) == 0) ? "url" : "text";
                si.value = std::move(s);
                out.push_back(std::move(si));
            }
        } else if (isKind(nsUrlCls)) {
            const bool isFile = calls.lookup(item, "isFileURL") && calls.callCount(item, "isFileURL") != 0;
            if (isFile) {
                void *pathObj = calls.callObject(item, "path");
                std::string gpath = GuestStringToUtf8(calls, pathObj);
                if (!gpath.empty()) {
                    ShareItem si;
                    si.type = "file";
                    si.value = GuestPathToHostPath(gpath, dataRoot);
                    const auto slash = gpath.rfind('/');
                    si.title = (slash != std::string::npos) ? gpath.substr(slash + 1) : gpath;
                    out.push_back(std::move(si));
                }
            } else {
                void *absObj = calls.callObject(item, "absoluteString");
                std::string u = GuestStringToUtf8(calls, absObj);
                if (!u.empty()) {
                    ShareItem si;
                    si.type = "url";
                    si.value = std::move(u);
                    out.push_back(std::move(si));
                }
            }
        } else if (isKind(uiImageCls) && pngRepFn && !dataRoot.empty()) {
            void *pngData = pngRepFn(item);
            if (pngData) {
                const unsigned long len = calls.callCount(pngData, "length");
                void *bytesImp = calls.lookup(pngData, "bytes");
                const void *bytes = bytesImp ? reinterpret_cast<BytesFn>(bytesImp)(pngData, calls.selector("bytes")) : nullptr;
                if (bytes && len > 0) {
                    EnsureDir(dataRoot + "/tmp");
                    const std::string shareDir = dataRoot + "/tmp/hm_share";
                    EnsureDir(shareDir);
                    const std::string outPath = shareDir + "/share_" + std::to_string(reqId) + "_" + std::to_string(i) + ".png";
                    if (FILE *fp = std::fopen(outPath.c_str(), "wb")) {
                        std::fwrite(bytes, 1, len, fp);
                        std::fclose(fp);
                        ShareItem si;
                        si.type = "file";
                        si.value = outPath;
                        si.mime = "image/png";
                        si.title = "image.png";
                        out.push_back(std::move(si));
                    }
                }
            }
        } else if (isKind(nsDataCls) && !dataRoot.empty()) {
            const unsigned long len = calls.callCount(item, "length");
            void *bytesImp = calls.lookup(item, "bytes");
            const void *bytes = bytesImp ? reinterpret_cast<BytesFn>(bytesImp)(item, calls.selector("bytes")) : nullptr;
            if (bytes && len > 0) {
                EnsureDir(dataRoot + "/tmp");
                const std::string shareDir = dataRoot + "/tmp/hm_share";
                EnsureDir(shareDir);
                const std::string outPath = shareDir + "/share_" + std::to_string(reqId) + "_" + std::to_string(i) + ".bin";
                if (FILE *fp = std::fopen(outPath.c_str(), "wb")) {
                    std::fwrite(bytes, 1, len, fp);
                    std::fclose(fp);
                    ShareItem si;
                    si.type = "file";
                    si.value = outPath;
                    si.title = "shared_file.bin";
                    out.push_back(std::move(si));
                }
            }
        } else if (calls.lookup(item, "activityViewControllerPlaceholderItem:")) {
            void *placeholder = calls.callObjects(item, "activityViewControllerPlaceholderItem:", nullptr);
            if (placeholder) {
                if (calls.lookup(placeholder, "isKindOfClass:")) {
                    const bool isStr = nsStringCls && reinterpret_cast<IsKindFn>(
                        calls.lookup(placeholder, "isKindOfClass:"))(
                        placeholder, calls.selector("isKindOfClass:"), nsStringCls);
                    if (isStr) {
                        std::string s = GuestStringToUtf8(calls, placeholder);
                        if (!s.empty()) {
                            ShareItem si;
                            si.type = (s.rfind("http://", 0) == 0 || s.rfind("https://", 0) == 0) ? "url" : "text";
                            si.value = std::move(s);
                            out.push_back(std::move(si));
                        }
                    }
                }
            }
        }
    }
    return out;
}

void HookPresentViewControllerForShare(void *self, void *cmd, void *vcToPresent, bool animated, void *completion)
{
    GuestX18Guard guard;
    if (vcToPresent) {
        GuestSceneCalls calls;
        void *activityCls = calls.getClass("UIActivityViewController");
        void *isKindImp = calls.lookup(vcToPresent, "isKindOfClass:");
        using IsKindFn = bool (*)(void *, void *, void *);
        const bool isActivityVC = activityCls && isKindImp &&
            reinterpret_cast<IsKindFn>(isKindImp)(vcToPresent, calls.selector("isKindOfClass:"), activityCls);
        if (isActivityVC) {
            void *itemsArr = nullptr;
            {
                std::lock_guard<std::mutex> lock(gShareMutex);
                auto it = gCapturedActivityItems.find(vcToPresent);
                if (it != gCapturedActivityItems.end()) {
                    itemsArr = it->second;
                    gCapturedActivityItems.erase(it);
                }
            }
            if (!itemsArr && calls.lookup(vcToPresent, "activityItems")) {
                itemsArr = calls.callObject(vcToPresent, "activityItems");
                if (itemsArr) calls.callObject(itemsArr, "retain");
            }

            auto &session = CurrentSession();
            const uint64_t reqId = gNextRequestId.fetch_add(1, std::memory_order_relaxed);
            const std::string dataRoot = (session.g_activeGuest && !session.g_activeGuest->dataRoot.empty())
                ? session.g_activeGuest->dataRoot : std::string();
            std::vector<ShareItem> extracted = ExtractActivityItems(calls, itemsArr, dataRoot, reqId);
            if (itemsArr) calls.callObject(itemsArr, "release");

            void *handler = calls.lookup(vcToPresent, "completionWithItemsHandler")
                ? calls.callObject(vcToPresent, "completionWithItemsHandler") : nullptr;
            calls.callObject(vcToPresent, "retain");
            if (handler) calls.callObject(handler, "retain");

            PendingShareRequest req;
            req.requestId = reqId;
            req.handle = session.logicalPid;
            req.dataRoot = dataRoot;
            req.items = std::move(extracted);
            req.activityVC = vcToPresent;
            req.completionHandler = handler;
            {
                std::lock_guard<std::mutex> lock(gShareMutex);
                gPendingRequests.push_back(std::move(req));
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosShare",
                "Intercepted UIActivityViewController present: id=%{public}llu items=%{public}zu",
                (unsigned long long)reqId, gPendingRequests.back().items.size());
            if (completion) InvokeVoidBlock(completion);
            return;
        }
    }
    if (void *orig = gShareGuest.current().origPresentVC) {
        using OrigFn = void (*)(void *, void *, void *, bool, void *);
        reinterpret_cast<OrigFn>(orig)(self, cmd, vcToPresent, animated, completion);
    }
}

void DeliverOpenUrlToGuest(GuestSceneCalls &calls, const std::string &urlStr)
{
    void *nsUrlCls = calls.getClass("NSURL");
    void *uiAppCls = calls.getClass("UIApplication");
    if (!nsUrlCls || !uiAppCls) return;
    void *app = calls.callObject(uiAppCls, "sharedApplication");
    if (!app) return;

    void *nsUrl = nullptr;
    if (urlStr.rfind("file://", 0) == 0) {
        const std::string path = urlStr.substr(7);
        void *nsPath = Utf8ToGuestString(calls, path.c_str());
        if (nsPath) nsUrl = calls.callObjects(nsUrlCls, "fileURLWithPath:", nsPath);
    } else {
        void *nsStr = Utf8ToGuestString(calls, urlStr.c_str());
        if (nsStr) nsUrl = calls.callObjects(nsUrlCls, "URLWithString:", nsStr);
    }
    if (!nsUrl) return;

    using RespondsFn = bool (*)(void *, void *, void *);
    auto respondsTo = [&](void *obj, const char *selName) -> bool {
        if (!obj) return false;
        void *imp = calls.lookup(obj, "respondsToSelector:");
        if (!imp) return false;
        return reinterpret_cast<RespondsFn>(imp)(obj, calls.selector("respondsToSelector:"), calls.selector(selName));
    };

    bool delivered = false;
    void *delegate = calls.callObject(app, "delegate");
    if (delegate) {
        void *dictCls = calls.getClass("NSDictionary");
        void *emptyDict = dictCls ? calls.callObject(dictCls, "dictionary") : nullptr;
        if (respondsTo(delegate, "application:openURL:options:")) {
            using OpenUrlOptsFn = bool (*)(void *, void *, void *, void *, void *);
            void *imp = calls.lookup(delegate, "application:openURL:options:");
            if (imp) {
                reinterpret_cast<OpenUrlOptsFn>(imp)(
                    delegate, calls.selector("application:openURL:options:"), app, nsUrl, emptyDict);
                delivered = true;
            }
        } else if (respondsTo(delegate, "application:openURL:sourceApplication:annotation:")) {
            using OpenUrlOldFn = bool (*)(void *, void *, void *, void *, void *, void *);
            void *imp = calls.lookup(delegate, "application:openURL:sourceApplication:annotation:");
            if (imp) {
                reinterpret_cast<OpenUrlOldFn>(imp)(
                    delegate, calls.selector("application:openURL:sourceApplication:annotation:"),
                    app, nsUrl, nullptr, nullptr);
                delivered = true;
            }
        }
    }

    // Also deliver via UISceneDelegate scene:openURLContexts: if connected scenes exist.
    void *scenes = calls.lookup(app, "connectedScenes") ? calls.callObject(app, "connectedScenes") : nullptr;
    if (scenes && calls.lookup(scenes, "allObjects")) {
        void *arr = calls.callObject(scenes, "allObjects");
        const unsigned long scCount = arr ? calls.callCount(arr, "count") : 0;
        void *ctxCls = calls.getClass("UIOpenURLContext");
        void *setCls = calls.getClass("NSSet");
        for (unsigned long i = 0; i < scCount; ++i) {
            void *scene = calls.callObjects(arr, "objectAtIndex:", reinterpret_cast<void *>(i));
            if (!scene) continue;
            void *sceneDel = calls.lookup(scene, "delegate") ? calls.callObject(scene, "delegate") : nullptr;
            if (!sceneDel || !respondsTo(sceneDel, "scene:openURLContexts:")) continue;
            if (ctxCls && setCls) {
                void *ctx = calls.callObject(ctxCls, "alloc");
                if (ctx && calls.lookup(ctx, "initWithURL:options:")) {
                    ctx = calls.callObjects(ctx, "initWithURL:options:", nsUrl, nullptr);
                } else if (ctx) {
                    ctx = calls.callObject(ctx, "init");
                }
                if (ctx) {
                    void *ctxSet = calls.callObjects(setCls, "setWithObject:", ctx);
                    if (ctxSet) {
                        calls.callObjects(sceneDel, "scene:openURLContexts:", scene, ctxSet);
                        delivered = true;
                    }
                    calls.callObject(ctx, "release");
                }
            }
        }
    }

    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosShare",
        "DeliverOpenUrlToGuest url=%{public}s delivered=%{public}d", urlStr.c_str(), int(delivered));
}

bool WriteCrossAppLaunchRequest(const std::string &bundleId, const std::string &urlStr)
{
    auto &session = CurrentSession();
    const std::string dataRoot = (session.g_activeGuest && !session.g_activeGuest->dataRoot.empty())
        ? session.g_activeGuest->dataRoot : std::string();
    if (dataRoot.empty() || (bundleId.empty() && urlStr.empty())) return false;
    const std::string libDir = dataRoot + "/Library";
    const std::string sbDir = libDir + "/SpringBoard";
    EnsureDir(libDir);
    EnsureDir(sbDir);
    struct timespec ts {};
    clock_gettime(CLOCK_REALTIME, &ts);
    const uint64_t tsMs = static_cast<uint64_t>(ts.tv_sec) * 1000ULL + static_cast<uint64_t>(ts.tv_nsec) / 1000000ULL;
    const std::string reqPath = sbDir + "/launch_request.json";
    const std::string tmpPath = reqPath + ".tmp";
    FILE *fp = std::fopen(tmpPath.c_str(), "wb");
    if (!fp) return false;
    std::string json = "{\"bundleId\":\"" + EscapeJson(bundleId) +
        "\",\"url\":\"" + EscapeJson(urlStr) +
        "\",\"ts\":" + std::to_string(tsMs) + "}";
    std::fwrite(json.data(), 1, json.size(), fp);
    std::fclose(fp);
    std::rename(tmpPath.c_str(), reqPath.c_str());
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosShare",
        "Wrote cross-app launch request bundleId=%{public}s url=%{public}s",
        bundleId.c_str(), urlStr.c_str());
    return true;
}

std::string ExtractUrlString(GuestSceneCalls &calls, void *nsUrl)
{
    if (!nsUrl) return {};
    void *absStr = calls.lookup(nsUrl, "absoluteString") ? calls.callObject(nsUrl, "absoluteString") : nullptr;
    if (!absStr) return {};
    return GuestStringToUtf8(calls, absStr);
}

void InvokeBoolCompletionBlock(void *block, bool success)
{
    if (!block) return;
    struct ObjCBlockLiteral {
        void *isa;
        int flags;
        int reserved;
        void *invoke;
    };
    auto *lit = reinterpret_cast<ObjCBlockLiteral *>(block);
    if (!lit->invoke) return;
    const uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
    if (!fnAddr) return;
    SyncCurrentGuestX18();
    using BoolBlockFn = void (*)(void *, bool);
    reinterpret_cast<BoolBlockFn>(fnAddr)(block, success);
}

void HookUIAppOpenUrlOptionsCompletion(void *, void *, void *nsUrl, void *, void *completion)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    const std::string urlStr = ExtractUrlString(calls, nsUrl);
    const bool ok = !urlStr.empty() && WriteCrossAppLaunchRequest("", urlStr);
    if (completion) InvokeBoolCompletionBlock(completion, ok);
}

bool HookUIAppOpenUrlLegacy(void *, void *, void *nsUrl)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    const std::string urlStr = ExtractUrlString(calls, nsUrl);
    return !urlStr.empty() && WriteCrossAppLaunchRequest("", urlStr);
}

bool HookUIAppCanOpenUrl(void *, void *, void *nsUrl)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    const std::string urlStr = ExtractUrlString(calls, nsUrl);
    const size_t colon = urlStr.find(':');
    if (colon == std::string::npos || colon == 0) return false;
    std::string scheme = urlStr.substr(0, colon);
    for (char &c : scheme) c = static_cast<char>(std::tolower(static_cast<unsigned char>(c)));
    static const char *kSupported[] = {
        "http", "https", "prefs", "app-prefs", "weather", "mobilenotes", "notes",
        "calshow", "photos-redirect", "shortcuts", "clock-alarm", "clock-timer",
        "clock-worldclock", "clock-stopwatch", "calculator", "x-apple-reminderkit",
        "reminders", "shareddocuments", "files", "camera", "stocks", "books",
        "ibooks", "shoebox", "wallet", "voicememos", "passwords", "journal",
        "tips", "translate", "compass", "measure", "magnifier", "contacts",
        "code", "harmonios", "harmonioshome", "mailto", "tel", "sms", "maps"
    };
    for (const char *s : kSupported) {
        if (scheme == s) return true;
    }
    return false;
}

bool HookLSOpenAppWithBundleId(void *, void *, void *nsBundleId)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    const std::string bid = nsBundleId ? GuestStringToUtf8(calls, nsBundleId) : std::string();
    if (bid.empty()) return false;
    return WriteCrossAppLaunchRequest(bid, "");
}

bool HookLSOpenUrlWithOptions(void *, void *, void *nsUrl, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    const std::string urlStr = ExtractUrlString(calls, nsUrl);
    return !urlStr.empty() && WriteCrossAppLaunchRequest("", urlStr);
}

} // namespace

void ResetShareKit()
{
    gShareGuest.eraseCurrent();
    const uint64_t myHandle = CurrentSession().logicalPid;
    std::lock_guard<std::mutex> lock(gShareMutex);
    auto matchHandle = [myHandle](const PendingShareRequest &r) {
        return myHandle == 0 || r.handle == myHandle;
    };
    gPendingRequests.erase(
        std::remove_if(gPendingRequests.begin(), gPendingRequests.end(), matchHandle),
        gPendingRequests.end());
    gActiveRequests.erase(
        std::remove_if(gActiveRequests.begin(), gActiveRequests.end(), matchHandle),
        gActiveRequests.end());
    // Preserve gPendingOpenUrls and other guests' captured items / results.
}

bool InstallShareKit(GuestSceneCalls &calls)
{
    auto &gs = gShareGuest.current();
    if (gs.installed) return false;
    void *vcCls = calls.getClass("UIViewController");
    if (!vcCls) return false;
    void *orig = SwizzleInstanceMethod(
        calls, vcCls, "presentViewController:animated:completion:",
        reinterpret_cast<void *>(&HookPresentViewControllerForShare));
    if (!orig) return false;
    gs.origPresentVC = orig;
    if (void *actCls = calls.getClass("UIActivityViewController")) {
        gs.origInitActivityVC = SwizzleInstanceMethod(
            calls, actCls, "initWithActivityItems:applicationActivities:",
            reinterpret_cast<void *>(&HookInitWithActivityItems));
    }
    if (void *appCls = calls.getClass("UIApplication")) {
        SwizzleInstanceMethod(calls, appCls, "openURL:options:completionHandler:",
            reinterpret_cast<void *>(&HookUIAppOpenUrlOptionsCompletion));
        SwizzleInstanceMethod(calls, appCls, "openURL:",
            reinterpret_cast<void *>(&HookUIAppOpenUrlLegacy));
        SwizzleInstanceMethod(calls, appCls, "canOpenURL:",
            reinterpret_cast<void *>(&HookUIAppCanOpenUrl));
    }
    if (void *lsCls = calls.getClass("LSApplicationWorkspace")) {
        SwizzleInstanceMethod(calls, lsCls, "openApplicationWithBundleID:",
            reinterpret_cast<void *>(&HookLSOpenAppWithBundleId));
        SwizzleInstanceMethod(calls, lsCls, "openSensitiveURL:withOptions:",
            reinterpret_cast<void *>(&HookLSOpenUrlWithOptions));
        SwizzleInstanceMethod(calls, lsCls, "openURL:withOptions:",
            reinterpret_cast<void *>(&HookLSOpenUrlWithOptions));
    }
    gs.installed = true;
    return true;
}

void DispatchShareEvents(GuestSceneCalls &calls)
{
    // 1. Outgoing share completions
    std::vector<std::pair<PendingShareRequest, PendingShareResult>> ready;
    std::vector<std::string> openUrls;
    const uint64_t currentHandle = CurrentSession().logicalPid;
    {
        std::lock_guard<std::mutex> lock(gShareMutex);
        std::deque<PendingShareResult> remaining;
        while (!gPendingResults.empty()) {
            PendingShareResult res = std::move(gPendingResults.front());
            gPendingResults.pop_front();
            bool matched = false;
            bool belongsToOther = false;
            for (auto it = gActiveRequests.begin(); it != gActiveRequests.end(); ++it) {
                if (it->requestId == res.requestId) {
                    if (currentHandle != 0 && it->handle != 0 && it->handle != currentHandle) {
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
        for (auto it = gPendingOpenUrls.begin(); it != gPendingOpenUrls.end(); ) {
            if (it->handle == 0 || currentHandle == 0 || it->handle == currentHandle) {
                openUrls.push_back(std::move(it->url));
                it = gPendingOpenUrls.erase(it);
            } else {
                ++it;
            }
        }
    }

    for (auto &pair : ready) {
        auto &req = pair.first;
        auto &res = pair.second;
        if (req.completionHandler) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosShare",
                "Delivering UIActivityViewController completion id=%{public}llu completed=%{public}d",
                (unsigned long long)req.requestId, int(res.completed));
            InvokeShareCompletionBlock(req.completionHandler, res.completed);
            calls.callObject(req.completionHandler, "release");
        }
        if (req.activityVC) calls.callObject(req.activityVC, "release");
    }

    // 2. Incoming share / Open-In URLs
    for (const auto &u : openUrls) {
        DeliverOpenUrlToGuest(calls, u);
    }
}

} // namespace hm::probe::kits

extern "C" size_t hm_share_poll_request(uint64_t handle, char *outJson, size_t capacity)
{
    if (!outJson || capacity < 2) return 0;
    outJson[0] = '\0';
    std::lock_guard<std::mutex> lock(hm::probe::kits::gShareMutex);
    for (auto it = hm::probe::kits::gPendingRequests.begin(); it != hm::probe::kits::gPendingRequests.end(); ++it) {
        if (handle != 0 && it->handle != 0 && it->handle != handle) continue;
        hm::probe::kits::PendingShareRequest req = std::move(*it);
        hm::probe::kits::gPendingRequests.erase(it);
        std::string json = "{\"id\":" + std::to_string(req.requestId) +
            ",\"dataRoot\":\"" + hm::probe::kits::EscapeJson(req.dataRoot) + "\",\"items\":[";
        for (size_t i = 0; i < req.items.size(); ++i) {
            if (i > 0) json += ",";
            json += "{\"type\":\"" + hm::probe::kits::EscapeJson(req.items[i].type) +
                "\",\"value\":\"" + hm::probe::kits::EscapeJson(req.items[i].value) +
                "\",\"mime\":\"" + hm::probe::kits::EscapeJson(req.items[i].mime) +
                "\",\"title\":\"" + hm::probe::kits::EscapeJson(req.items[i].title) + "\"}";
        }
        json += "]}";
        hm::probe::kits::gActiveRequests.push_back(std::move(req));
        const size_t n = json.size() < capacity - 1 ? json.size() : capacity - 1;
        std::memcpy(outJson, json.data(), n);
        outJson[n] = '\0';
        return n;
    }
    return 0;
}

extern "C" bool hm_share_post_result(uint64_t, uint64_t requestId, bool completed)
{
    hm::probe::kits::PendingShareResult res;
    res.requestId = requestId;
    res.completed = completed;
    {
        std::lock_guard<std::mutex> lock(hm::probe::kits::gShareMutex);
        hm::probe::kits::gPendingResults.push_back(std::move(res));
    }
    return true;
}

extern "C" bool hm_share_post_open_url(uint64_t handle, const char *url)
{
    if (!url || !url[0]) return false;
    hm::probe::kits::PendingOpenUrl item;
    item.handle = handle;
    item.url = url;
    {
        std::lock_guard<std::mutex> lock(hm::probe::kits::gShareMutex);
        hm::probe::kits::gPendingOpenUrls.push_back(std::move(item));
    }
    return true;
}
#else
namespace hm::probe::kits {
void ResetShareKit() {}
bool InstallShareKit(GuestSceneCalls &) { return false; }
void DispatchShareEvents(GuestSceneCalls &) {}
}
extern "C" size_t hm_share_poll_request(uint64_t, char *outJson, size_t)
{
    if (outJson) outJson[0] = '\0';
    return 0;
}
extern "C" bool hm_share_post_result(uint64_t, uint64_t, bool) { return false; }
extern "C" bool hm_share_post_open_url(uint64_t, const char *) { return false; }
#endif
