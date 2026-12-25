#include "webkit_bridge.h"
#include "scene.h"
#include "session_state.h"
#include "internal.h"
#include <algorithm>
#include <arpa/inet.h>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <fstream>
#include <netinet/in.h>
#include <sstream>
#include <sys/socket.h>
#include <sys/stat.h>
#include <thread>
#include <unistd.h>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe {
namespace {

struct CGRect {
    double x;
    double y;
    double width;
    double height;
};

struct GuestBlockLiteral {
    void *isa;
    int32_t flags;
    int32_t reserved;
    void *invoke;
    void *descriptor;
};

struct WebKitHookImps {
    uint64_t cacheBase = 0;
    void *origInitWithFrameConfig = nullptr;
    void *origDealloc = nullptr;
    void *uiViewInitWithFrame = nullptr;
    void *uiViewDealloc = nullptr;
    void *origAddHandler = nullptr;
    void *origAddHandlerWorld = nullptr;
    void *origRemoveHandler = nullptr;
    void *origAddUserScript = nullptr;
    void *origRemoveAllUserScripts = nullptr;
    void *origSetSchemeHandler = nullptr;
    void *scriptMessageClass = nullptr;
    void *navigationActionClass = nullptr;
    void *windowFeaturesClass = nullptr;
    void *frameInfoClass = nullptr;
    std::atomic<bool> simPumpRunning {false};
    uint64_t (*dispatchTime)(uint64_t, int64_t) = nullptr;
    void (*dispatchAfterF)(uint64_t, void *, void *, void (*)(void *)) = nullptr;
    void *mainQueue = nullptr;
};

std::mutex gWebKitHooksMutex;
std::unordered_map<uint64_t, std::unique_ptr<WebKitHookImps>> gWebKitHooksByBase;

WebKitHookImps &CurrentWebKitHooks()
{
    const uint64_t base = CurrentSession().g_guestBegin;
    std::lock_guard<std::mutex> lock(gWebKitHooksMutex);
    auto &ptr = gWebKitHooksByBase[base];
    if (!ptr) {
        ptr = std::make_unique<WebKitHookImps>();
        ptr->cacheBase = base;
    }
    return *ptr;
}

std::mutex gSimWebSessionsMutex;
std::unordered_map<uint64_t, GuestSessionState *> gSimWebSessions;
std::atomic<uint32_t> gNextSimWebViewId {10000};

struct WebViewZOrderState {
    int32_t zOrder = 0;
    bool occluded = false;
};
std::mutex gWebViewZStateMutex;
std::unordered_map<uint32_t, WebViewZOrderState> gWebViewZState;

void ScheduleHeadlessWebKitPumpIfNeeded();

// Associated-object keys for lightweight UIView-backed WKWebView properties
const char kWKConfigKey = 0;
const char kWKScrollViewKey = 0;
const char kWKNavDelegateKey = 0;
const char kWKUIDelegateKey = 0;
const char kWKUserAgentKey = 0;
const char kWKGesturesKey = 0;

struct LocalStaticHttpServer {
    std::mutex mutex;
    std::string rootDir;
    uint16_t port = 0;
    int listenFd = -1;
    std::vector<std::string> handlerNames;
    std::vector<std::string> userScripts;

    static const char *GuessMimeType(const std::string &path)
    {
        const auto dot = path.rfind('.');
        if (dot == std::string::npos) return "application/octet-stream";
        std::string ext = path.substr(dot + 1);
        std::transform(ext.begin(), ext.end(), ext.begin(),
            [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
        if (ext == "html" || ext == "htm") return "text/html; charset=utf-8";
        if (ext == "js" || ext == "mjs") return "application/javascript; charset=utf-8";
        if (ext == "css") return "text/css; charset=utf-8";
        if (ext == "json" || ext == "webmanifest") return "application/json; charset=utf-8";
        if (ext == "wasm") return "application/wasm";
        if (ext == "svg") return "image/svg+xml";
        if (ext == "png") return "image/png";
        if (ext == "jpg" || ext == "jpeg") return "image/jpeg";
        if (ext == "gif") return "image/gif";
        if (ext == "webp") return "image/webp";
        if (ext == "ico") return "image/x-icon";
        if (ext == "otf") return "font/otf";
        if (ext == "ttf") return "font/ttf";
        if (ext == "woff") return "font/woff";
        if (ext == "woff2") return "font/woff2";
        if (ext == "mp3") return "audio/mpeg";
        if (ext == "wav") return "audio/wav";
        if (ext == "ogg") return "audio/ogg";
        if (ext == "p8") return "text/plain; charset=utf-8";
        return "application/octet-stream";
    }

    static std::string UrlDecodePath(const std::string &raw)
    {
        std::string out;
        out.reserve(raw.size());
        for (size_t i = 0; i < raw.size(); ++i) {
            if (raw[i] == '%' && i + 2 < raw.size()) {
                char hex[3] = {raw[i + 1], raw[i + 2], 0};
                char *end = nullptr;
                long v = std::strtol(hex, &end, 16);
                if (end == hex + 2) {
                    out.push_back(static_cast<char>(v));
                    i += 2;
                    continue;
                }
            }
            out.push_back(raw[i]);
        }
        return out;
    }

    void HandleClient(int fd)
    {
        char reqBuf[8192] {};
        ssize_t n = recv(fd, reqBuf, sizeof(reqBuf) - 1, 0);
        if (n <= 0) { close(fd); return; }
        std::string req(reqBuf, static_cast<size_t>(n));
        const auto lineEnd = req.find("\r\n");
        std::string firstLine = lineEnd != std::string::npos ? req.substr(0, lineEnd) : req;
        const auto sp1 = firstLine.find(' ');
        const auto sp2 = sp1 != std::string::npos ? firstLine.find(' ', sp1 + 1) : std::string::npos;
        std::string target = (sp1 != std::string::npos && sp2 != std::string::npos)
            ? firstLine.substr(sp1 + 1, sp2 - sp1 - 1) : "/";
        const auto qpos = target.find('?');
        if (qpos != std::string::npos) target = target.substr(0, qpos);
        target = UrlDecodePath(target);
        if (target.empty() || target == "/") target = "/index.html";

        std::string root;
        std::vector<std::string> handlers;
        std::vector<std::string> scripts;
        {
            std::lock_guard<std::mutex> lock(mutex);
            root = rootDir;
            handlers = handlerNames;
            scripts = userScripts;
        }

        // Prevent path traversal
        if (target.find("..") != std::string::npos || target[0] != '/') {
            const char *resp = "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            (void)send(fd, resp, std::strlen(resp), 0);
            close(fd);
            return;
        }

        std::string filePath = root + target;
        struct stat st {};
        if (stat(filePath.c_str(), &st) != 0 || S_ISDIR(st.st_mode)) {
            // SPA fallback: try appending /index.html or root /index.html for clean routes
            if (target.find('.') == std::string::npos) {
                filePath = root + "/index.html";
                if (stat(filePath.c_str(), &st) != 0 || S_ISDIR(st.st_mode)) {
                    const char *resp = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    (void)send(fd, resp, std::strlen(resp), 0);
                    close(fd);
                    return;
                }
            } else {
                const char *resp = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                (void)send(fd, resp, std::strlen(resp), 0);
                close(fd);
                return;
            }
        }

        std::ifstream file(filePath, std::ios::binary);
        if (!file) {
            const char *resp = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            (void)send(fd, resp, std::strlen(resp), 0);
            close(fd);
            return;
        }
        std::string body((std::istreambuf_iterator<char>(file)), std::istreambuf_iterator<char>());
        const char *mime = GuessMimeType(filePath);

        // Inject WKWebView messageHandlers shim + document-start userScripts into HTML <head>
        // so Capacitor/bridge globals exist before <script type="module"> executes.
        if (std::strstr(mime, "text/html") && (!handlers.empty() || !scripts.empty())) {
            std::string inject = "<script>(function(){window.webkit=window.webkit||{};"
                "window.webkit.messageHandlers=window.webkit.messageHandlers||{};";
            for (const auto &h : handlers) {
                inject += "window.webkit.messageHandlers[";
                // inline minimal JSON-string escape
                inject.push_back('"');
                for (char c : h) {
                    if (c == '"' || c == '\\') inject.push_back('\\');
                    inject.push_back(c);
                }
                inject += "\"]={postMessage:function(b){try{if(window.__hmBridge&&window.__hmBridge.post)"
                    "{window.__hmBridge.post(";
                inject.push_back('"');
                for (char c : h) {
                    if (c == '"' || c == '\\') inject.push_back('\\');
                    inject.push_back(c);
                }
                inject += "\",JSON.stringify(b===undefined?null:b));}}catch(e){}}};";
            }
            inject += "})();</script>";
            for (const auto &s : scripts) {
                if (!s.empty()) {
                    inject += "<script>";
                    inject += s;
                    inject += "</script>";
                }
            }
            const auto headPos = body.find("<head>");
            if (headPos != std::string::npos) {
                body.insert(headPos + 6, inject);
            } else {
                body.insert(0, inject);
            }
        }

        std::ostringstream hdr;
        hdr << "HTTP/1.1 200 OK\r\n"
            << "Content-Type: " << mime << "\r\n"
            << "Content-Length: " << body.size() << "\r\n"
            << "Access-Control-Allow-Origin: *\r\n"
            << "Cache-Control: no-store\r\n"
            << "Connection: close\r\n\r\n";
        const std::string headerStr = hdr.str();
        (void)send(fd, headerStr.data(), headerStr.size(), 0);
        size_t sent = 0;
        while (sent < body.size()) {
            ssize_t w = send(fd, body.data() + sent, body.size() - sent, 0);
            if (w <= 0) break;
            sent += static_cast<size_t>(w);
        }
        close(fd);
    }

    uint16_t EnsureRunning(const std::string &newRoot,
        const std::vector<std::string> &handlers,
        const std::vector<std::string> &scripts)
    {
        std::lock_guard<std::mutex> lock(mutex);
        rootDir = newRoot;
        handlerNames = handlers;
        userScripts = scripts;
        if (port != 0 && listenFd >= 0) return port;

        int fd = socket(AF_INET, SOCK_STREAM, 0);
        if (fd < 0) return 0;
        int opt = 1;
        setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &opt, sizeof(opt));
        sockaddr_in addr {};
        addr.sin_family = AF_INET;
        addr.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        addr.sin_port = 0;
        if (bind(fd, reinterpret_cast<sockaddr *>(&addr), sizeof(addr)) != 0) {
            close(fd);
            return 0;
        }
        socklen_t len = sizeof(addr);
        if (getsockname(fd, reinterpret_cast<sockaddr *>(&addr), &len) != 0) {
            close(fd);
            return 0;
        }
        if (listen(fd, 16) != 0) {
            close(fd);
            return 0;
        }
        listenFd = fd;
        port = ntohs(addr.sin_port);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit",
            "Started local bundle HTTP server 127.0.0.1:%{public}u root=%{public}s",
            unsigned(port), rootDir.c_str());
        std::thread([this, fd]() {
            for (;;) {
                int client = accept(fd, nullptr, nullptr);
                if (client < 0) break;
                HandleClient(client);
            }
        }).detach();
        return port;
    }
};

LocalStaticHttpServer &BundleHttpServer()
{
    static LocalStaticHttpServer server;
    return server;
}

std::string FindGuestWebBundleRoot()
{
    const auto *guest = CurrentSession().g_activeGuest;
    if (!guest || !guest->executable || !guest->executable[0]) return {};
    std::string exe(guest->executable);
    const auto slash = exe.rfind('/');
    if (slash == std::string::npos) return {};
    const std::string bundleDir = exe.substr(0, slash);
    struct stat st {};
    for (const char *sub : {"/public", "/www", "/web", "/dist"}) {
        std::string candidate = bundleDir + sub;
        if (stat((candidate + "/index.html").c_str(), &st) == 0 && S_ISREG(st.st_mode)) {
            return candidate;
        }
    }
    return {};
}

void *GuestDlsym(const char *name)
{
    static thread_local std::unordered_map<const char *, void *> cache;
    const auto it = cache.find(name);
    if (it != cache.end()) return it->second;
    using DlsymFn = void *(*)(void *, const char *);
    static thread_local DlsymFn fn = nullptr;
    if (!fn) fn = reinterpret_cast<DlsymFn>(GuestObjcRuntimeSymbol("_dlsym"));
    void *sym = fn ? fn(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), name) : nullptr;
    if (sym) cache.emplace(name, sym);
    return sym;
}

std::string GuestNSStringToUtf8(const GuestSceneCalls &calls, void *nsStr)
{
    if (!nsStr) return {};
    const auto *utf8 = reinterpret_cast<const char *>(calls.callObject(nsStr, "UTF8String"));
    return utf8 ? std::string(utf8) : std::string();
}

void *Utf8ToGuestNSString(const GuestSceneCalls &calls, const std::string &str)
{
    void *nsStringCls = calls.getClass("NSString");
    if (!nsStringCls) return nullptr;
    void *imp = calls.lookup(nsStringCls, "stringWithUTF8String:");
    if (!imp) return nullptr;
    using Fn = void *(*)(void *, void *, const char *);
    return reinterpret_cast<Fn>(imp)(nsStringCls, calls.selector("stringWithUTF8String:"), str.c_str());
}

void *ParseJsonToGuestObj(const GuestSceneCalls &calls, const std::string &jsonStr)
{
    if (jsonStr.empty() || jsonStr == "null" || jsonStr == "undefined") return nullptr;
    // Fast-path JSON parsing via NSJSONSerialization with NSJSONReadingFragmentsAllowed (4)
    void *nsDataCls = calls.getClass("NSData");
    void *jsonCls = calls.getClass("NSJSONSerialization");
    if (nsDataCls && jsonCls) {
        using DataWithBytesFn = void *(*)(void *, void *, const void *, unsigned long);
        void *dataImp = calls.lookup(nsDataCls, "dataWithBytes:length:");
        void *jsonImp = calls.lookup(jsonCls, "JSONObjectWithData:options:error:");
        if (dataImp && jsonImp) {
            void *data = reinterpret_cast<DataWithBytesFn>(dataImp)(
                nsDataCls, calls.selector("dataWithBytes:length:"), jsonStr.data(), jsonStr.size());
            if (data) {
                void *err = nullptr;
                using ParseFn = void *(*)(void *, void *, void *, uint64_t, void **);
                void *obj = reinterpret_cast<ParseFn>(jsonImp)(
                    jsonCls, calls.selector("JSONObjectWithData:options:error:"), data, 4ULL, &err);
                if (obj) {
                    void *nsNullCls = calls.getClass("NSNull");
                    if (nsNullCls && obj == calls.callObject(nsNullCls, "null")) return nullptr;
                    return obj;
                }
            }
        }
    }
    return Utf8ToGuestNSString(calls, jsonStr);
}

void AppendJsonEscaped(std::string &out, const std::string &s)
{
    out.push_back('"');
    for (unsigned char c : s) {
        switch (c) {
            case '"': out += "\\\""; break;
            case '\\': out += "\\\\"; break;
            case '\b': out += "\\b"; break;
            case '\f': out += "\\f"; break;
            case '\n': out += "\\n"; break;
            case '\r': out += "\\r"; break;
            case '\t': out += "\\t"; break;
            default:
                if (c < 0x20) {
                    char buf[8];
                    std::snprintf(buf, sizeof(buf), "\\u%04x", unsigned(c));
                    out += buf;
                } else {
                    out.push_back(static_cast<char>(c));
                }
                break;
        }
    }
    out.push_back('"');
}

void *CopyGuestBlock(void *block)
{
    if (!block) return nullptr;
    using CopyFn = void *(*)(const void *);
    const auto fn = reinterpret_cast<CopyFn>(GuestDlsym("_Block_copy"));
    return fn ? fn(block) : block;
}

void ReleaseGuestBlock(void *block)
{
    if (!block) return;
    using ReleaseFn = void (*)(const void *);
    const auto fn = reinterpret_cast<ReleaseFn>(GuestDlsym("_Block_release"));
    if (fn) fn(block);
}

bool GuestRespondsTo(const GuestSceneCalls &calls, void *obj, const char *selName)
{
    if (!obj) return false;
    void *imp = calls.lookup(obj, "respondsToSelector:");
    if (!imp) return false;
    using Fn = bool (*)(void *, void *, void *);
    return reinterpret_cast<Fn>(imp)(obj, calls.selector("respondsToSelector:"), calls.selector(selName));
}

void *GuestCFRetain(void *obj)
{
    if (!obj) return nullptr;
    using RetainFn = void *(*)(void *);
    const auto fn = reinterpret_cast<RetainFn>(GuestDlsym("CFRetain"));
    return fn ? fn(obj) : obj;
}

void GuestCFRelease(void *obj)
{
    if (!obj) return;
    using ReleaseFn = void (*)(void *);
    const auto fn = reinterpret_cast<ReleaseFn>(GuestDlsym("CFRelease"));
    if (fn) fn(obj);
}

// Runtime ObjC class HMBridgeScriptMessage (responds to -body, -name, -webView)
const char kMsgBodyKey = 0;
const char kMsgNameKey = 0;
const char kMsgWebViewKey = 0;

void *GetAssoc(void *obj, const void *key)
{
    using GetFn = void *(*)(void *, const void *);
    const auto fn = reinterpret_cast<GetFn>(GuestDlsym("objc_getAssociatedObject"));
    return (fn && obj) ? fn(obj, key) : nullptr;
}

void SetAssoc(void *obj, const void *key, void *val, uintptr_t policy = 1 /* OBJC_ASSOCIATION_RETAIN_NONATOMIC */)
{
    using SetFn = void (*)(void *, const void *, void *, uintptr_t);
    const auto fn = reinterpret_cast<SetFn>(GuestDlsym("objc_setAssociatedObject"));
    if (fn && obj) fn(obj, key, val, policy);
}

void *HMBridgeMsgBody(void *self, void *) { GuestX18Guard g; return GetAssoc(self, &kMsgBodyKey); }
void *HMBridgeMsgName(void *self, void *) { GuestX18Guard g; return GetAssoc(self, &kMsgNameKey); }
void *HMBridgeMsgWebView(void *self, void *) { GuestX18Guard g; return GetAssoc(self, &kMsgWebViewKey); }
bool HMBridgeFrameInfoIsMainFrame(void *, void *) { GuestX18Guard g; return true; }
void *HMBridgeMsgFrameInfo(void *self, void *) { GuestX18Guard g; return self; }

void *EnsureScriptMessageClass(const GuestSceneCalls &calls)
{
    auto &hooks = CurrentWebKitHooks();
    if (hooks.scriptMessageClass) return hooks.scriptMessageClass;
    void *existing = calls.getClass("HMBridgeScriptMessage");
    if (existing) {
        hooks.scriptMessageClass = existing;
        return existing;
    }
    using AllocClsFn = void *(*)(void *, const char *, size_t);
    using AddMethodFn = bool (*)(void *, void *, void *, const char *);
    using RegClsFn = void (*)(void *);
    const auto allocCls = reinterpret_cast<AllocClsFn>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
    const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
    const auto regCls = reinterpret_cast<RegClsFn>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
    if (!allocCls || !addMethod || !regCls) return nullptr;
    void *cls = allocCls(calls.getClass("NSObject"), "HMBridgeScriptMessage", 0);
    if (!cls) return nullptr;
    addMethod(cls, calls.selector("body"), reinterpret_cast<void *>(&HMBridgeMsgBody), "@@:");
    addMethod(cls, calls.selector("name"), reinterpret_cast<void *>(&HMBridgeMsgName), "@@:");
    addMethod(cls, calls.selector("webView"), reinterpret_cast<void *>(&HMBridgeMsgWebView), "@@:");
    addMethod(cls, calls.selector("frameInfo"), reinterpret_cast<void *>(&HMBridgeMsgFrameInfo), "@@:");
    addMethod(cls, calls.selector("isMainFrame"), reinterpret_cast<void *>(&HMBridgeFrameInfoIsMainFrame), "B@:");
    regCls(cls);
    hooks.scriptMessageClass = cls;
    return cls;
}

// Runtime ObjC class HMBridgeNavigationAction (responds to -request, -navigationType, -sourceFrame, -targetFrame)
const char kNavActionRequestKey = 0;
const char kNavActionIsPopupKey = 0;
const char kFrameInfoWebViewKey = 0;
const char kFrameInfoRequestKey = 0;

void *HMBridgeNavActionRequest(void *self, void *) { GuestX18Guard g; return GetAssoc(self, &kNavActionRequestKey); }
int64_t HMBridgeNavActionType(void *, void *) { GuestX18Guard g; return 0; /* WKNavigationTypeLinkActivated */ }
void *HMBridgeNavActionSourceFrame(void *self, void *) { GuestX18Guard g; return self; }
void *HMBridgeNavActionTargetFrame(void *self, void *)
{
    GuestX18Guard g;
    // Per WKNavigationAction docs, targetFrame == nil indicates a new window (target="_blank" / window.open).
    if (GetAssoc(self, &kNavActionIsPopupKey) != nullptr) return nullptr;
    return self;
}
int64_t HMBridgeNavActionZero(void *, void *) { GuestX18Guard g; return 0; }
void *HMBridgeNilReturn(void *, void *) { GuestX18Guard g; return nullptr; }
void *HMBridgeFrameInfoWebView(void *self, void *) { GuestX18Guard g; return GetAssoc(self, &kFrameInfoWebViewKey); }
void *HMBridgeFrameInfoRequest(void *self, void *) { GuestX18Guard g; return GetAssoc(self, &kFrameInfoRequestKey); }

void *EnsureNavigationActionClass(const GuestSceneCalls &calls)
{
    auto &hooks = CurrentWebKitHooks();
    if (hooks.navigationActionClass) return hooks.navigationActionClass;
    void *existing = calls.getClass("HMBridgeNavigationAction");
    if (existing) {
        hooks.navigationActionClass = existing;
        return existing;
    }
    using AllocClsFn = void *(*)(void *, const char *, size_t);
    using AddMethodFn = bool (*)(void *, void *, void *, const char *);
    using RegClsFn = void (*)(void *);
    const auto allocCls = reinterpret_cast<AllocClsFn>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
    const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
    const auto regCls = reinterpret_cast<RegClsFn>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
    if (!allocCls || !addMethod || !regCls) return nullptr;
    void *cls = allocCls(calls.getClass("NSObject"), "HMBridgeNavigationAction", 0);
    if (!cls) return nullptr;
    addMethod(cls, calls.selector("request"), reinterpret_cast<void *>(&HMBridgeNavActionRequest), "@@:");
    addMethod(cls, calls.selector("navigationType"), reinterpret_cast<void *>(&HMBridgeNavActionType), "q@:");
    addMethod(cls, calls.selector("sourceFrame"), reinterpret_cast<void *>(&HMBridgeNavActionSourceFrame), "@@:");
    addMethod(cls, calls.selector("targetFrame"), reinterpret_cast<void *>(&HMBridgeNavActionTargetFrame), "@@:");
    addMethod(cls, calls.selector("isMainFrame"), reinterpret_cast<void *>(&HMBridgeFrameInfoIsMainFrame), "B@:");
    addMethod(cls, calls.selector("modifierFlags"), reinterpret_cast<void *>(&HMBridgeNavActionZero), "q@:");
    addMethod(cls, calls.selector("buttonNumber"), reinterpret_cast<void *>(&HMBridgeNavActionZero), "q@:");
    regCls(cls);
    hooks.navigationActionClass = cls;
    return cls;
}

void *EnsureWindowFeaturesClass(const GuestSceneCalls &calls)
{
    auto &hooks = CurrentWebKitHooks();
    if (hooks.windowFeaturesClass) return hooks.windowFeaturesClass;
    void *existing = calls.getClass("HMBridgeWindowFeatures");
    if (existing) {
        hooks.windowFeaturesClass = existing;
        return existing;
    }
    using AllocClsFn = void *(*)(void *, const char *, size_t);
    using AddMethodFn = bool (*)(void *, void *, void *, const char *);
    using RegClsFn = void (*)(void *);
    const auto allocCls = reinterpret_cast<AllocClsFn>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
    const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
    const auto regCls = reinterpret_cast<RegClsFn>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
    if (!allocCls || !addMethod || !regCls) return nullptr;
    void *superCls = calls.getClass("WKWindowFeatures");
    if (!superCls) superCls = calls.getClass("NSObject");
    if (!superCls) return nullptr;
    void *cls = allocCls(superCls, "HMBridgeWindowFeatures", 0);
    if (!cls) return nullptr;
    for (const char *sel : {"menuBarVisibility", "statusBarVisibility", "toolbarsVisibility",
            "allowsResizing", "x", "y", "width", "height"}) {
        addMethod(cls, calls.selector(sel), reinterpret_cast<void *>(&HMBridgeNilReturn), "@@:");
    }
    regCls(cls);
    hooks.windowFeaturesClass = cls;
    return cls;
}

void *EnsureFrameInfoClass(const GuestSceneCalls &calls)
{
    auto &hooks = CurrentWebKitHooks();
    if (hooks.frameInfoClass) return hooks.frameInfoClass;
    void *existing = calls.getClass("HMBridgeFrameInfo");
    if (existing) {
        hooks.frameInfoClass = existing;
        return existing;
    }
    using AllocClsFn = void *(*)(void *, const char *, size_t);
    using AddMethodFn = bool (*)(void *, void *, void *, const char *);
    using RegClsFn = void (*)(void *);
    const auto allocCls = reinterpret_cast<AllocClsFn>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
    const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
    const auto regCls = reinterpret_cast<RegClsFn>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
    if (!allocCls || !addMethod || !regCls) return nullptr;
    void *superCls = calls.getClass("WKFrameInfo");
    if (!superCls) superCls = calls.getClass("NSObject");
    if (!superCls) return nullptr;
    void *cls = allocCls(superCls, "HMBridgeFrameInfo", 0);
    if (!cls) return nullptr;
    addMethod(cls, calls.selector("isMainFrame"), reinterpret_cast<void *>(&HMBridgeFrameInfoIsMainFrame), "B@:");
    addMethod(cls, calls.selector("webView"), reinterpret_cast<void *>(&HMBridgeFrameInfoWebView), "@@:");
    addMethod(cls, calls.selector("request"), reinterpret_cast<void *>(&HMBridgeFrameInfoRequest), "@@:");
    addMethod(cls, calls.selector("securityOrigin"), reinterpret_cast<void *>(&HMBridgeNilReturn), "@@:");
    regCls(cls);
    hooks.frameInfoClass = cls;
    return cls;
}

void *CreateGuestFrameInfo(const GuestSceneCalls &calls, void *wv, const std::string &urlStr)
{
    void *cls = EnsureFrameInfoClass(calls);
    if (!cls) return nullptr;
    void *obj = calls.callObject(cls, "alloc");
    if (!obj) return nullptr;
    if (void *nsObj = calls.getClass("NSObject")) {
        using GetMethodFn = void *(*)(void *, void *);
        using GetImpFn = void *(*)(void *);
        const auto getMethod = reinterpret_cast<GetMethodFn>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
        const auto getImp = reinterpret_cast<GetImpFn>(GuestObjcRuntimeSymbol("_method_getImplementation"));
        if (getMethod && getImp) {
            void *sel = calls.selector("init");
            if (void *m = getMethod(nsObj, sel)) {
                if (void *imp = getImp(m)) {
                    using InitFn = void *(*)(void *, void *);
                    SyncCurrentGuestX18();
                    obj = reinterpret_cast<InitFn>(imp)(obj, sel);
                }
            }
        }
    }
    if (!obj) return nullptr;
    SetAssoc(obj, &kFrameInfoWebViewKey, wv, 0 /* ASSIGN */);
    if (!urlStr.empty()) {
        void *nsUrlCls = calls.getClass("NSURL");
        void *nsReqCls = calls.getClass("NSURLRequest");
        void *nsUrl = nsUrlCls ? calls.callObjects(nsUrlCls, "URLWithString:", Utf8ToGuestNSString(calls, urlStr)) : nullptr;
        void *nsReq = (nsReqCls && nsUrl) ? calls.callObjects(nsReqCls, "requestWithURL:", nsUrl) : nullptr;
        if (nsReq) SetAssoc(obj, &kFrameInfoRequestKey, nsReq, 1);
    }
    return obj; // +1 retained; caller releases
}

struct JsDialogBlockDescriptor {
    unsigned long reserved;
    unsigned long size;
};

struct JsAlertCompletionBlock {
    void *isa;
    uint32_t flags;
    uint32_t reserved;
    void (*invoke)(void *);
    JsDialogBlockDescriptor *descriptor;
};

struct JsConfirmCompletionBlock {
    void *isa;
    uint32_t flags;
    uint32_t reserved;
    void (*invoke)(void *, bool);
    JsDialogBlockDescriptor *descriptor;
};

struct JsPromptCompletionBlock {
    void *isa;
    uint32_t flags;
    uint32_t reserved;
    void (*invoke)(void *, void *);
    JsDialogBlockDescriptor *descriptor;
};

JsDialogBlockDescriptor gJsAlertDesc {0, sizeof(JsAlertCompletionBlock)};
JsDialogBlockDescriptor gJsConfirmDesc {0, sizeof(JsConfirmCompletionBlock)};
JsDialogBlockDescriptor gJsPromptDesc {0, sizeof(JsPromptCompletionBlock)};

void JsAlertCompletionInvoke(void *)
{
    GuestX18Guard g;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit", "JS alert panel completed");
}

void JsConfirmCompletionInvoke(void *, bool result)
{
    GuestX18Guard g;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit", "JS confirm panel completed result=%{public}d", int(result));
}

void JsPromptCompletionInvoke(void *, void *textObj)
{
    GuestX18Guard g;
    GuestSceneCalls calls;
    const std::string text = GuestNSStringToUtf8(calls, textObj);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit", "JS prompt panel completed text=%{public}s", text.c_str());
}

void PresentFallbackAlertInGuest(GuestSceneCalls &calls, void *wv, const std::string &message)
{
    if (CurrentSession().headless.load(std::memory_order_acquire) ||
        CurrentSession().fullSimulatorProcess.load(std::memory_order_acquire)) {
        return;
    }
    void *alertCls = calls.getClass("UIAlertController");
    void *actionCls = calls.getClass("UIAlertAction");
    if (!alertCls || !actionCls || !wv) return;
    void *win = calls.callObject(wv, "window");
    void *vc = win ? calls.callObject(win, "rootViewController") : nullptr;
    while (vc && calls.lookup(vc, "presentedViewController")) {
        void *next = calls.callObject(vc, "presentedViewController");
        if (!next || next == vc) break;
        vc = next;
    }
    if (!vc) return;
    void *createImp = calls.lookup(alertCls, "alertControllerWithTitle:message:preferredStyle:");
    void *actionImp = calls.lookup(actionCls, "actionWithTitle:style:handler:");
    void *presentImp = calls.lookup(vc, "presentViewController:animated:completion:");
    if (!createImp || !actionImp || !presentImp) return;
    using CreateAlertFn = void *(*)(void *, void *, void *, void *, int64_t);
    using CreateActionFn = void *(*)(void *, void *, void *, int64_t, void *);
    using PresentFn = void (*)(void *, void *, void *, bool, void *);
    SyncCurrentGuestX18();
    void *alert = reinterpret_cast<CreateAlertFn>(createImp)(
        alertCls, calls.selector("alertControllerWithTitle:message:preferredStyle:"),
        nullptr, Utf8ToGuestNSString(calls, message), 1 /* UIAlertControllerStyleAlert */);
    if (!alert) return;
    SyncCurrentGuestX18();
    void *okAction = reinterpret_cast<CreateActionFn>(actionImp)(
        actionCls, calls.selector("actionWithTitle:style:handler:"),
        Utf8ToGuestNSString(calls, "OK"), 0 /* UIAlertActionStyleDefault */, nullptr);
    if (okAction) calls.callObjects(alert, "addAction:", okAction);
    SyncCurrentGuestX18();
    reinterpret_cast<PresentFn>(presentImp)(
        vc, calls.selector("presentViewController:animated:completion:"), alert, true, nullptr);
}

bool RoutePopupUrlToOpenURLBridge(GuestSceneCalls &calls, void *nsUrl)
{
    if (!nsUrl) return false;
    void *appCls = calls.getClass("UIApplication");
    void *sharedApp = appCls ? calls.callObject(appCls, "sharedApplication") : nullptr;
    if (!sharedApp) return false;
    if (void *imp = calls.lookup(sharedApp, "openURL:options:completionHandler:")) {
        void *dictCls = calls.getClass("NSDictionary");
        void *emptyOpts = dictCls ? calls.callObject(dictCls, "dictionary") : nullptr;
        using OpenFn = void (*)(void *, void *, void *, void *, void *);
        SyncCurrentGuestX18();
        reinterpret_cast<OpenFn>(imp)(
            sharedApp, calls.selector("openURL:options:completionHandler:"), nsUrl, emptyOpts, nullptr);
        return true;
    }
    if (calls.lookup(sharedApp, "openURL:")) {
        calls.callObjects(sharedApp, "openURL:", nsUrl);
        return true;
    }
    return false;
}

bool IsHttpOrHttpsUrl(const std::string &url)
{
    return url.rfind("http://", 0) == 0 || url.rfind("https://", 0) == 0 ||
           url.rfind("HTTP://", 0) == 0 || url.rfind("HTTPS://", 0) == 0;
}

const std::string &GetNavAndDialogShimScript()
{
    static const std::string kScript =
        "(function(){if(window.__hmNavHooked)return;window.__hmNavHooked=1;"
        "document.addEventListener('click',function(e){"
        "var a=e.target&&e.target.closest?e.target.closest('a[href]'):null;"
        "if(!a)return;var h=a.getAttribute('href');"
        "if(!h||h.indexOf('#')===0||h.indexOf('javascript:')===0)return;"
        "if(window.__hmBridge&&window.__hmBridge.post){"
        "e.preventDefault();e.stopPropagation();"
        "var t=(a.getAttribute('target')||'').toLowerCase();"
        "if(t&&t!=='_self'&&t!=='_top'&&t!=='_parent'){"
        "window.__hmBridge.post('__hm_popup',JSON.stringify({url:a.href,target:t,features:''}));"
        "}else{"
        "window.__hmBridge.post('__hm_nav_action',JSON.stringify({url:a.href}));"
        "}}},true);"
        "window.open=function(u,t,f){"
        "var resolved='';try{resolved=u?new URL(String(u),location.href).href:'';}catch(e){resolved=String(u||'');}"
        "if(resolved&&window.__hmBridge&&window.__hmBridge.post){"
        "try{window.__hmBridge.post('__hm_popup',JSON.stringify({url:resolved,target:String(t||'_blank'),features:String(f||'')}));}catch(e){}}"
        "return {closed:false,close:function(){this.closed=true;},focus:function(){},blur:function(){},location:{href:resolved}};"
        "};"
        "window.alert=function(m){"
        "try{if(window.__hmBridge&&window.__hmBridge.post){"
        "window.__hmBridge.post('__hm_js_alert',JSON.stringify({message:String(m===undefined?'':m)}));}}catch(e){}"
        "};"
        "window.confirm=function(m){"
        "try{if(window.__hmBridge&&window.__hmBridge.post){"
        "window.__hmBridge.post('__hm_js_confirm',JSON.stringify({message:String(m===undefined?'':m)}));}}catch(e){}"
        "return true;"
        "};"
        "window.prompt=function(m,d){"
        "try{if(window.__hmBridge&&window.__hmBridge.post){"
        "window.__hmBridge.post('__hm_js_prompt',JSON.stringify({message:String(m===undefined?'':m),defaultText:String(d===undefined?'':d)}));}}catch(e){}"
        "return d===undefined?'':String(d);"
        "};"
        "})();";
    return kScript;
}

struct NavPolicyBlockDescriptor {
    unsigned long reserved;
    unsigned long size;
};

struct NavPolicyDecisionBlock {
    void *isa;
    uint32_t flags;
    uint32_t reserved;
    void (*invoke)(NavPolicyDecisionBlock *, int64_t);
    NavPolicyBlockDescriptor *descriptor;
    GuestSessionState *session;
    uint32_t webViewId;
    std::string url;
    bool decided;
};

NavPolicyBlockDescriptor gNavPolicyBlockDescriptor {0, sizeof(NavPolicyDecisionBlock)};

void NavPolicyDecisionInvoke(NavPolicyDecisionBlock *block, int64_t policy)
{
    GuestX18Guard g;
    if (!block || block->decided) return;
    block->decided = true;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit",
        "decidePolicy id=%{public}u url=%{public}s policy=%{public}lld",
        block->webViewId, block->url.c_str(), static_cast<long long>(policy));
    if (policy == 1 /* WKNavigationActionPolicyAllow */ && block->session && !block->url.empty()) {
        auto &bridge = block->session->webViewBridge;
        std::lock_guard<std::mutex> lock(bridge.mutex);
        bridge.hostCommands.push_back({block->webViewId, 0, "loadUrl", block->url, ""});
    }
}

uint32_t EnsureWebViewRegistered(GuestSessionState &session, GuestSceneCalls &calls, void *wv, void *config)
{
    if (!wv) return 0;
    auto &bridge = session.webViewBridge;
    std::lock_guard<std::mutex> lock(bridge.mutex);
    const auto it = bridge.viewIdByGuest.find(wv);
    if (it != bridge.viewIdByGuest.end()) return it->second;

    const bool isSim = session.fullSimulatorProcess.load(std::memory_order_acquire);
    const uint32_t id = isSim
        ? gNextSimWebViewId.fetch_add(1, std::memory_order_relaxed)
        : bridge.nextViewId++;
    WebViewRecord rec;
    rec.id = id;
    rec.guestWebView = wv;
    void *ucc = config ? calls.callObject(config, "userContentController") : nullptr;
    rec.userContentController = ucc;
    if (ucc) {
        const auto hit = bridge.handlersByController.find(ucc);
        if (hit != bridge.handlersByController.end()) {
            for (const auto &[name, entry] : hit->second) {
                rec.handlerNames.push_back(name);
                rec.handlers[name] = entry;
            }
        }
        const auto sit = bridge.scriptsByController.find(ucc);
        if (sit != bridge.scriptsByController.end()) {
            rec.userScripts = sit->second;
        }
    }
    if (config) {
        const auto scit = bridge.schemesByConfig.find(config);
        if (scit != bridge.schemesByConfig.end()) {
            rec.customSchemes = scit->second;
        }
    }
    bridge.viewIdByGuest[wv] = id;
    bridge.views[id] = std::move(rec);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit",
        "Registered WKWebView id=%{public}u ptr=%{public}p handlers=%{public}zu scripts=%{public}zu schemes=%{public}zu",
        id, wv, bridge.views[id].handlerNames.size(), bridge.views[id].userScripts.size(),
        bridge.views[id].customSchemes.size());
    if (isSim) {
        {
            std::lock_guard<std::mutex> slock(gSimWebSessionsMutex);
            gSimWebSessions[session.logicalPid] = &session;
        }
        ScheduleHeadlessWebKitPumpIfNeeded();
    }
    return id;
}

// ---- Swizzled WKUserContentController methods ----

void HookAddScriptMessageHandler(void *self, void *sel, void *handler, void *nameObj)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    const std::string name = GuestNSStringToUtf8(calls, nameObj);
    if (self && handler && !name.empty()) {
        auto &bridge = CurrentSession().webViewBridge;
        std::lock_guard<std::mutex> lock(bridge.mutex);
        GuestCFRetain(handler);
        if (nameObj) GuestCFRetain(nameObj);
        auto &map = bridge.handlersByController[self];
        if (auto old = map.find(name); old != map.end()) {
            if (old->second.handler) GuestCFRelease(old->second.handler);
            if (old->second.nameObj) GuestCFRelease(old->second.nameObj);
        }
        const WebViewHandlerEntry entry {handler, nameObj};
        map[name] = entry;
        // Also propagate to any already-registered WKWebView using this controller
        for (auto &[id, rec] : bridge.views) {
            if (rec.userContentController == self) {
                rec.handlers[name] = entry;
                if (std::find(rec.handlerNames.begin(), rec.handlerNames.end(), name) == rec.handlerNames.end()) {
                    rec.handlerNames.push_back(name);
                }
            }
        }
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit",
            "addScriptMessageHandler ucc=%{public}p name=%{public}s handler=%{public}p",
            self, name.c_str(), handler);
    }
    auto &hooks = CurrentWebKitHooks();
    if (hooks.origAddHandler) {
        using Fn = void (*)(void *, void *, void *, void *);
        reinterpret_cast<Fn>(hooks.origAddHandler)(self, sel, handler, nameObj);
    }
}

void HookAddScriptMessageHandlerWorld(void *self, void *sel, void *handler, void *world, void *nameObj)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    const std::string name = GuestNSStringToUtf8(calls, nameObj);
    if (self && handler && !name.empty()) {
        auto &bridge = CurrentSession().webViewBridge;
        std::lock_guard<std::mutex> lock(bridge.mutex);
        GuestCFRetain(handler);
        if (nameObj) GuestCFRetain(nameObj);
        auto &map = bridge.handlersByController[self];
        if (auto old = map.find(name); old != map.end()) {
            if (old->second.handler) GuestCFRelease(old->second.handler);
            if (old->second.nameObj) GuestCFRelease(old->second.nameObj);
        }
        const WebViewHandlerEntry entry {handler, nameObj};
        map[name] = entry;
        for (auto &[id, rec] : bridge.views) {
            if (rec.userContentController == self) {
                rec.handlers[name] = entry;
                if (std::find(rec.handlerNames.begin(), rec.handlerNames.end(), name) == rec.handlerNames.end()) {
                    rec.handlerNames.push_back(name);
                }
            }
        }
    }
    auto &hooks = CurrentWebKitHooks();
    if (hooks.origAddHandlerWorld) {
        using Fn = void (*)(void *, void *, void *, void *, void *);
        reinterpret_cast<Fn>(hooks.origAddHandlerWorld)(self, sel, handler, world, nameObj);
    }
}

void HookRemoveScriptMessageHandler(void *self, void *sel, void *nameObj)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    const std::string name = GuestNSStringToUtf8(calls, nameObj);
    if (self && !name.empty()) {
        auto &bridge = CurrentSession().webViewBridge;
        std::lock_guard<std::mutex> lock(bridge.mutex);
        auto it = bridge.handlersByController.find(self);
        if (it != bridge.handlersByController.end()) {
            auto hit = it->second.find(name);
            if (hit != it->second.end()) {
                if (hit->second.handler) GuestCFRelease(hit->second.handler);
                if (hit->second.nameObj) GuestCFRelease(hit->second.nameObj);
                it->second.erase(hit);
            }
        }
        for (auto &[id, rec] : bridge.views) {
            if (rec.userContentController == self) {
                rec.handlers.erase(name);
                rec.handlerNames.erase(
                    std::remove(rec.handlerNames.begin(), rec.handlerNames.end(), name),
                    rec.handlerNames.end());
            }
        }
    }
    auto &hooks = CurrentWebKitHooks();
    if (hooks.origRemoveHandler) {
        using Fn = void (*)(void *, void *, void *);
        reinterpret_cast<Fn>(hooks.origRemoveHandler)(self, sel, nameObj);
    }
}

void HookAddUserScript(void *self, void *sel, void *userScriptObj)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    if (self && userScriptObj) {
        void *srcObj = calls.callObject(userScriptObj, "source");
        const std::string src = GuestNSStringToUtf8(calls, srcObj);
        int64_t injectionTime = 0;
        if (void *imp = calls.lookup(userScriptObj, "injectionTime")) {
            using Fn = int64_t (*)(void *, void *);
            injectionTime = reinterpret_cast<Fn>(imp)(userScriptObj, calls.selector("injectionTime"));
        }
        if (!src.empty()) {
            std::string wrapped = src;
            if (injectionTime == 1) {
                static std::atomic<uint64_t> sScriptSeq {1};
                const uint64_t seq = sScriptSeq.fetch_add(1, std::memory_order_relaxed);
                const std::string guard = "__hmEndUS_" + std::to_string(seq);
                wrapped = "(function(){if(window." + guard + ")return;window." + guard + "=1;"
                    "var __r=function(){\n" + src + "\n};"
                    "if(document.readyState==='loading'){document.addEventListener('DOMContentLoaded',__r,{once:true});}"
                    "else{__r();}})();";
            }
            auto &bridge = CurrentSession().webViewBridge;
            std::lock_guard<std::mutex> lock(bridge.mutex);
            auto &vec = bridge.scriptsByController[self];
            if (vec.size() < 32) {
                vec.push_back(wrapped);
                for (auto &[id, rec] : bridge.views) {
                    if (rec.userContentController == self) {
                        rec.userScripts.push_back(wrapped);
                    }
                }
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit",
                "addUserScript ucc=%{public}p len=%{public}zu time=%{public}lld",
                self, src.size(), static_cast<long long>(injectionTime));
        }
    }
    auto &hooks = CurrentWebKitHooks();
    if (hooks.origAddUserScript) {
        using Fn = void (*)(void *, void *, void *);
        reinterpret_cast<Fn>(hooks.origAddUserScript)(self, sel, userScriptObj);
    }
}

void HookRemoveAllUserScripts(void *self, void *sel)
{
    GuestX18Guard x18Guard;
    if (self) {
        auto &bridge = CurrentSession().webViewBridge;
        std::lock_guard<std::mutex> lock(bridge.mutex);
        bridge.scriptsByController.erase(self);
        for (auto &[id, rec] : bridge.views) {
            if (rec.userContentController == self) {
                rec.userScripts.clear();
            }
        }
    }
    auto &hooks = CurrentWebKitHooks();
    if (hooks.origRemoveAllUserScripts) {
        using Fn = void (*)(void *, void *);
        reinterpret_cast<Fn>(hooks.origRemoveAllUserScripts)(self, sel);
    }
}

void HookSetURLSchemeHandler(void *self, void *sel, void *handler, void *schemeObj)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    std::string scheme = GuestNSStringToUtf8(calls, schemeObj);
    std::transform(scheme.begin(), scheme.end(), scheme.begin(),
        [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
    if (self && !scheme.empty()) {
        auto &bridge = CurrentSession().webViewBridge;
        std::lock_guard<std::mutex> lock(bridge.mutex);
        auto &schemes = bridge.schemesByConfig[self];
        if (std::find(schemes.begin(), schemes.end(), scheme) == schemes.end()) {
            schemes.push_back(scheme);
        }
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit",
            "setURLSchemeHandler cfg=%{public}p scheme=%{public}s handler=%{public}p",
            self, scheme.c_str(), handler);
    }
    auto &hooks = CurrentWebKitHooks();
    if (hooks.origSetSchemeHandler) {
        using Fn = void (*)(void *, void *, void *, void *);
        reinterpret_cast<Fn>(hooks.origSetSchemeHandler)(self, sel, handler, schemeObj);
    }
}

// ---- Swizzled WKWebView methods ----
// Bypass Apple's real WKWebView initializer (which spins trying to connect to
// nonexistent WebKit XPC processes) and back WKWebView directly with UIView +
// HarmonyOS ArkWeb.

void *HookWKWebViewInitWithFrameConfig(void *self, void *sel, CGRect frame, void *config)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    void *result = self;
    auto &hooks = CurrentWebKitHooks();
    if (hooks.uiViewInitWithFrame) {
        using UIViewInitFn = void *(*)(void *, void *, CGRect);
        result = reinterpret_cast<UIViewInitFn>(hooks.uiViewInitWithFrame)(
            self, calls.selector("initWithFrame:"), frame);
    } else if (hooks.origInitWithFrameConfig) {
        using Fn = void *(*)(void *, void *, CGRect, void *);
        result = reinterpret_cast<Fn>(hooks.origInitWithFrameConfig)(self, sel, frame, config);
    }
    if (result) {
        if (!config) {
            if (void *cfgCls = calls.getClass("WKWebViewConfiguration")) {
                config = calls.callObject(calls.callObject(cfgCls, "alloc"), "init");
            }
        }
        if (config) SetAssoc(result, &kWKConfigKey, config, 1);
        EnsureWebViewRegistered(CurrentSession(), calls, result, config);
    }
    return result;
}

void *HookWKWebViewInitWithFrame(void *self, void *sel, CGRect frame)
{
    return HookWKWebViewInitWithFrameConfig(self, sel, frame, nullptr);
}

void *HookWKWebViewConfiguration(void *self, void *)
{
    GuestX18Guard x18Guard;
    void *cfg = GetAssoc(self, &kWKConfigKey);
    if (!cfg && self) {
        GuestSceneCalls calls;
        if (void *cfgCls = calls.getClass("WKWebViewConfiguration")) {
            cfg = calls.callObject(calls.callObject(cfgCls, "alloc"), "init");
            if (cfg) SetAssoc(self, &kWKConfigKey, cfg, 1);
        }
    }
    return cfg;
}

void *HookWKWebViewScrollView(void *self, void *)
{
    GuestX18Guard x18Guard;
    void *sv = GetAssoc(self, &kWKScrollViewKey);
    if (!sv && self) {
        GuestSceneCalls calls;
        if (void *svCls = calls.getClass("UIScrollView")) {
            void *allocSv = calls.callObject(svCls, "alloc");
            if (allocSv) {
                using InitFrameFn = void *(*)(void *, void *, CGRect);
                void *imp = calls.lookup(allocSv, "initWithFrame:");
                CGRect zero {0, 0, 0, 0};
                sv = imp ? reinterpret_cast<InitFrameFn>(imp)(allocSv, calls.selector("initWithFrame:"), zero)
                         : calls.callObject(allocSv, "init");
                if (sv) SetAssoc(self, &kWKScrollViewKey, sv, 1);
            }
        }
    }
    return sv;
}

void *HookWKWebViewGetNavDelegate(void *self, void *)
{
    GuestX18Guard x18Guard;
    return GetAssoc(self, &kWKNavDelegateKey);
}

void HookWKWebViewSetNavDelegate(void *self, void *, void *del)
{
    GuestX18Guard x18Guard;
    SetAssoc(self, &kWKNavDelegateKey, del, 0 /* OBJC_ASSOCIATION_ASSIGN */);
}

void *HookWKWebViewGetUIDelegate(void *self, void *)
{
    GuestX18Guard x18Guard;
    return GetAssoc(self, &kWKUIDelegateKey);
}

void HookWKWebViewSetUIDelegate(void *self, void *, void *del)
{
    GuestX18Guard x18Guard;
    SetAssoc(self, &kWKUIDelegateKey, del, 0 /* OBJC_ASSOCIATION_ASSIGN */);
}

void *HookWKWebViewGetUserAgent(void *self, void *)
{
    GuestX18Guard x18Guard;
    return GetAssoc(self, &kWKUserAgentKey);
}

void *HookWKWebViewPrivateUserAgent(void *self, void *)
{
    GuestX18Guard x18Guard;
    if (void *custom = GetAssoc(self, &kWKUserAgentKey)) {
        return custom;
    }
    GuestSceneCalls calls;
    if (void *strCls = calls.getClass("NSString")) {
        return calls.callObjects(strCls, "stringWithUTF8String:",
            const_cast<char *>("Mozilla/5.0 (iPhone; CPU iPhone OS 18_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148"));
    }
    return nullptr;
}

void HookWKWebViewSetUserAgent(void *self, void *, void *ua)
{
    GuestX18Guard x18Guard;
    SetAssoc(self, &kWKUserAgentKey, ua, 3 /* OBJC_ASSOCIATION_COPY_NONATOMIC */);
}

bool HookWKWebViewBoolFalse(void *, void *) { return false; }
void HookWKWebViewSetBoolNoop(void *, void *, bool) {}

double HookWKWebViewEstimatedProgress(void *self, void *)
{
    GuestX18Guard x18Guard;
    auto &bridge = CurrentSession().webViewBridge;
    std::lock_guard<std::mutex> lock(bridge.mutex);
    auto it = bridge.viewIdByGuest.find(self);
    if (it != bridge.viewIdByGuest.end()) {
        auto vit = bridge.views.find(it->second);
        if (vit != bridge.views.end() && vit->second.isLoading) return 0.5;
    }
    return 1.0;
}

void HookWKWebViewDealloc(void *self, void *sel)
{
    GuestX18Guard x18Guard;
    if (self) {
        auto &bridge = CurrentSession().webViewBridge;
        std::lock_guard<std::mutex> lock(bridge.mutex);
        auto it = bridge.viewIdByGuest.find(self);
        if (it != bridge.viewIdByGuest.end()) {
            const uint32_t id = it->second;
            bridge.views.erase(id);
            bridge.viewIdByGuest.erase(it);
            {
                std::lock_guard<std::mutex> zlock(gWebViewZStateMutex);
                gWebViewZState.erase(id);
            }
            bridge.hostCommands.push_back({id, 0, "destroy", "", ""});
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit",
                "Destroyed WKWebView id=%{public}u ptr=%{public}p", id, self);
        }
    }
    auto &hooks = CurrentWebKitHooks();
    if (hooks.uiViewDealloc) {
        using Fn = void (*)(void *, void *);
        reinterpret_cast<Fn>(hooks.uiViewDealloc)(self, sel);
    } else if (hooks.origDealloc) {
        using Fn = void (*)(void *, void *);
        reinterpret_cast<Fn>(hooks.origDealloc)(self, sel);
    }
}

void *HookWKWebViewLoadHTMLString(void *self, void *, void *htmlObj, void *baseUrlObj)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    auto &session = CurrentSession();
    void *config = calls.callObject(self, "configuration");
    const uint32_t id = EnsureWebViewRegistered(session, calls, self, config);
    const std::string html = GuestNSStringToUtf8(calls, htmlObj);
    std::string baseUrl = "https://harmonios.local/";
    if (baseUrlObj) {
        const std::string abs = GuestNSStringToUtf8(calls, calls.callObject(baseUrlObj, "absoluteString"));
        if (!abs.empty()) baseUrl = abs;
    }
    {
        auto &bridge = session.webViewBridge;
        std::lock_guard<std::mutex> lock(bridge.mutex);
        auto it = bridge.views.find(id);
        if (it != bridge.views.end()) {
            it->second.url = baseUrl;
            it->second.isLoading = true;
        }
        bridge.hostCommands.push_back({id, 0, "loadHtml", html, baseUrl});
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit",
        "loadHTMLString id=%{public}u len=%{public}zu base=%{public}s",
        id, html.size(), baseUrl.c_str());
    return nullptr;
}

void *HookWKWebViewLoadRequest(void *self, void *, void *requestObj)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    auto &session = CurrentSession();
    void *config = calls.callObject(self, "configuration");
    const uint32_t id = EnsureWebViewRegistered(session, calls, self, config);
    void *urlObj = requestObj ? calls.callObject(requestObj, "URL") : nullptr;
    std::string url = urlObj ? GuestNSStringToUtf8(calls, calls.callObject(urlObj, "absoluteString")) : "";
    if (!url.empty()) {
        // Rewrite custom-scheme bundled web app URLs (e.g. capacitor://localhost/...)
        // to our local loopback HTTP server serving <App>.app/public so ArkWeb
        // loads ES modules, WASM, and Capacitor native-bridge.js without CORS issues.
        const auto schemeEnd = url.find("://");
        if (schemeEnd != std::string::npos) {
            std::string scheme = url.substr(0, schemeEnd);
            std::transform(scheme.begin(), scheme.end(), scheme.begin(),
                [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
            if (scheme != "http" && scheme != "https" && scheme != "file" && scheme != "about" && scheme != "data") {
                const std::string webRoot = FindGuestWebBundleRoot();
                if (!webRoot.empty()) {
                    std::vector<std::string> handlers;
                    std::vector<std::string> scripts;
                    {
                        auto &bridge = session.webViewBridge;
                        std::lock_guard<std::mutex> lock(bridge.mutex);
                        auto it = bridge.views.find(id);
                        if (it != bridge.views.end()) {
                            handlers = it->second.handlerNames;
                            scripts = it->second.userScripts;
                        }
                    }
                    const uint16_t port = BundleHttpServer().EnsureRunning(webRoot, handlers, scripts);
                    if (port != 0) {
                        const auto pathStart = url.find('/', schemeEnd + 3);
                        const std::string path = (pathStart != std::string::npos) ? url.substr(pathStart) : "/";
                        const std::string rewritten = "http://127.0.0.1:" + std::to_string(port) + path;
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit",
                            "Rewrote custom scheme %{public}s -> %{public}s", url.c_str(), rewritten.c_str());
                        url = rewritten;
                    }
                }
            }
        }
        auto &bridge = session.webViewBridge;
        std::lock_guard<std::mutex> lock(bridge.mutex);
        auto it = bridge.views.find(id);
        if (it != bridge.views.end()) {
            it->second.url = url;
            it->second.isLoading = true;
        }
        // Push existing guest NSHTTPCookieStorage cookies for HTTP(S) URLs to ArkWeb before loading.
        if (urlObj && IsHttpOrHttpsUrl(url)) {
            if (void *storageCls = calls.getClass("NSHTTPCookieStorage")) {
                if (void *storage = calls.callObject(storageCls, "sharedHTTPCookieStorage")) {
                    if (void *cookies = calls.callObjects(storage, "cookiesForURL:", urlObj)) {
                        const unsigned long cCount = std::min<unsigned long>(calls.callCount(cookies, "count"), 64);
                        for (unsigned long ci = 0; ci < cCount; ++ci) {
                            void *c = calls.callObjects(cookies, "objectAtIndex:", reinterpret_cast<void *>(ci));
                            if (!c) continue;
                            const std::string cname = GuestNSStringToUtf8(calls, calls.callObject(c, "name"));
                            const std::string cval = GuestNSStringToUtf8(calls, calls.callObject(c, "value"));
                            if (cname.empty()) continue;
                            std::string cpath = GuestNSStringToUtf8(calls, calls.callObject(c, "path"));
                            if (cpath.empty()) cpath = "/";
                            std::string hdr = cname + "=" + cval + "; Path=" + cpath;
                            if (calls.callCount(c, "isSecure")) hdr += "; Secure";
                            if (calls.callCount(c, "isHTTPOnly")) hdr += "; HttpOnly";
                            bridge.hostCommands.push_back({id, 0, "setCookie", url, hdr});
                        }
                    }
                }
            }
        }
        bridge.hostCommands.push_back({id, 0, "loadUrl", url, ""});
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit",
            "loadRequest id=%{public}u url=%{public}s", id, url.c_str());
    }
    return nullptr;
}

void *HookWKWebViewLoadFileURL(void *self, void *, void *fileUrlObj, void *)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    auto &session = CurrentSession();
    void *config = calls.callObject(self, "configuration");
    const uint32_t id = EnsureWebViewRegistered(session, calls, self, config);
    const std::string url = fileUrlObj ? GuestNSStringToUtf8(calls, calls.callObject(fileUrlObj, "absoluteString")) : "";
    if (!url.empty()) {
        auto &bridge = session.webViewBridge;
        std::lock_guard<std::mutex> lock(bridge.mutex);
        auto it = bridge.views.find(id);
        if (it != bridge.views.end()) {
            it->second.url = url;
            it->second.isLoading = true;
        }
        bridge.hostCommands.push_back({id, 0, "loadUrl", url, ""});
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit",
            "loadFileURL id=%{public}u url=%{public}s", id, url.c_str());
    }
    return nullptr;
}

void HookWKWebViewEvaluateJS(void *self, void *, void *scriptObj, void *completionBlock)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    auto &session = CurrentSession();
    void *config = calls.callObject(self, "configuration");
    const uint32_t id = EnsureWebViewRegistered(session, calls, self, config);
    const std::string script = GuestNSStringToUtf8(calls, scriptObj);
    uint32_t evalId = 0;
    {
        auto &bridge = session.webViewBridge;
        std::lock_guard<std::mutex> lock(bridge.mutex);
        evalId = bridge.nextEvalId++;
        if (completionBlock) {
            bridge.pendingEvalBlocks[evalId] = CopyGuestBlock(completionBlock);
        }
        bridge.hostCommands.push_back({id, evalId, "evalJs", script, ""});
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit",
        "evaluateJavaScript id=%{public}u evalId=%{public}u len=%{public}zu head=%{public}.140s",
        id, evalId, script.size(), script.c_str());
}

void HookWKWebViewEvaluateJSInFrame(void *self, void *sel, void *scriptObj, void *, void *, void *completionBlock)
{
    HookWKWebViewEvaluateJS(self, sel, scriptObj, completionBlock);
}

void *HookWKWebViewReload(void *self, void *)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    const uint32_t id = EnsureWebViewRegistered(CurrentSession(), calls, self, calls.callObject(self, "configuration"));
    auto &bridge = CurrentSession().webViewBridge;
    std::lock_guard<std::mutex> lock(bridge.mutex);
    bridge.hostCommands.push_back({id, 0, "reload", "", ""});
    return nullptr;
}

void *HookWKWebViewGoBack(void *self, void *)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    const uint32_t id = EnsureWebViewRegistered(CurrentSession(), calls, self, calls.callObject(self, "configuration"));
    auto &bridge = CurrentSession().webViewBridge;
    std::lock_guard<std::mutex> lock(bridge.mutex);
    bridge.hostCommands.push_back({id, 0, "goBack", "", ""});
    return nullptr;
}

void *HookWKWebViewGoForward(void *self, void *)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    const uint32_t id = EnsureWebViewRegistered(CurrentSession(), calls, self, calls.callObject(self, "configuration"));
    auto &bridge = CurrentSession().webViewBridge;
    std::lock_guard<std::mutex> lock(bridge.mutex);
    bridge.hostCommands.push_back({id, 0, "goForward", "", ""});
    return nullptr;
}

void HookWKWebViewStopLoading(void *self, void *)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    const uint32_t id = EnsureWebViewRegistered(CurrentSession(), calls, self, calls.callObject(self, "configuration"));
    auto &bridge = CurrentSession().webViewBridge;
    std::lock_guard<std::mutex> lock(bridge.mutex);
    bridge.hostCommands.push_back({id, 0, "stopLoading", "", ""});
}

void *HookWKWebViewTitle(void *self, void *)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    std::string title;
    {
        auto &bridge = CurrentSession().webViewBridge;
        std::lock_guard<std::mutex> lock(bridge.mutex);
        auto it = bridge.viewIdByGuest.find(self);
        if (it != bridge.viewIdByGuest.end()) {
            auto vit = bridge.views.find(it->second);
            if (vit != bridge.views.end()) title = vit->second.title;
        }
    }
    return title.empty() ? nullptr : Utf8ToGuestNSString(calls, title);
}

void *HookWKWebViewURL(void *self, void *)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    std::string url;
    {
        auto &bridge = CurrentSession().webViewBridge;
        std::lock_guard<std::mutex> lock(bridge.mutex);
        auto it = bridge.viewIdByGuest.find(self);
        if (it != bridge.viewIdByGuest.end()) {
            auto vit = bridge.views.find(it->second);
            if (vit != bridge.views.end()) url = vit->second.url;
        }
    }
    if (url.empty()) return nullptr;
    void *nsUrlCls = calls.getClass("NSURL");
    void *strObj = Utf8ToGuestNSString(calls, url);
    return (nsUrlCls && strObj) ? calls.callObjects(nsUrlCls, "URLWithString:", strObj) : nullptr;
}

bool HookWKWebViewCanGoBack(void *self, void *)
{
    GuestX18Guard x18Guard;
    auto &bridge = CurrentSession().webViewBridge;
    std::lock_guard<std::mutex> lock(bridge.mutex);
    auto it = bridge.viewIdByGuest.find(self);
    if (it == bridge.viewIdByGuest.end()) return false;
    auto vit = bridge.views.find(it->second);
    return vit != bridge.views.end() && vit->second.canGoBack;
}

bool HookWKWebViewCanGoForward(void *self, void *)
{
    GuestX18Guard x18Guard;
    auto &bridge = CurrentSession().webViewBridge;
    std::lock_guard<std::mutex> lock(bridge.mutex);
    auto it = bridge.viewIdByGuest.find(self);
    if (it == bridge.viewIdByGuest.end()) return false;
    auto vit = bridge.views.find(it->second);
    return vit != bridge.views.end() && vit->second.canGoForward;
}

bool HookWKWebViewIsLoading(void *self, void *)
{
    GuestX18Guard x18Guard;
    auto &bridge = CurrentSession().webViewBridge;
    std::lock_guard<std::mutex> lock(bridge.mutex);
    auto it = bridge.viewIdByGuest.find(self);
    if (it == bridge.viewIdByGuest.end()) return false;
    auto vit = bridge.views.find(it->second);
    return vit != bridge.views.end() && vit->second.isLoading;
}

void *ReplaceMethod(GuestSceneCalls &calls, void *cls, const char *selName, void *replacement)
{
    if (!cls || !replacement) return nullptr;
    using GetMethodFn = void *(*)(void *, void *);
    using GetImpFn = void *(*)(void *);
    using GetEncFn = const char *(*)(void *);
    using AddMethodFn = bool (*)(void *, void *, void *, const char *);
    using SetImpFn = void *(*)(void *, void *);
    const auto getMethod = reinterpret_cast<GetMethodFn>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto getImp = reinterpret_cast<GetImpFn>(GuestObjcRuntimeSymbol("_method_getImplementation"));
    const auto getEnc = reinterpret_cast<GetEncFn>(GuestObjcRuntimeSymbol("_method_getTypeEncoding"));
    const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
    const auto setImp = reinterpret_cast<SetImpFn>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!getMethod || !getImp || !setImp) return nullptr;
    void *sel = calls.selector(selName);
    void *method = getMethod(cls, sel);
    if (!method) return nullptr;
    const uint64_t orig = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(getImp(method)));
    if (!orig || orig == reinterpret_cast<uint64_t>(replacement)) return reinterpret_cast<void *>(orig);
    // Add on cls first so we never mutate an inherited superclass Method (e.g. UIView).
    if (addMethod && getEnc) {
        if (addMethod(cls, sel, replacement, getEnc(method))) {
            return reinterpret_cast<void *>(orig);
        }
    }
    setImp(method, replacement);
    return reinterpret_cast<void *>(orig);
}

void HeadlessWebKitPumpTick(void *)
{
    GuestX18Guard guard;
    auto &session = CurrentSession();
    GuestSceneCalls calls;
    SyncWebViewGeometries(session, calls, nullptr);
    DispatchWebViewEvents(session, calls);
    bool hasViews = false;
    {
        auto &bridge = session.webViewBridge;
        std::lock_guard<std::mutex> lock(bridge.mutex);
        hasViews = !bridge.views.empty() || !bridge.guestEvents.empty();
    }
    auto &hooks = CurrentWebKitHooks();
    if (hasViews && !session.stopRequested.load(std::memory_order_acquire) &&
        hooks.dispatchTime && hooks.dispatchAfterF && hooks.mainQueue) {
        SyncCurrentGuestX18();
        uint64_t when = hooks.dispatchTime(0ULL, 60LL * 1000LL * 1000LL);
        SyncCurrentGuestX18();
        hooks.dispatchAfterF(when, hooks.mainQueue, nullptr, HeadlessWebKitPumpTick);
        return;
    }
    hooks.simPumpRunning.store(false, std::memory_order_release);
}

void ScheduleHeadlessWebKitPumpIfNeeded()
{
    if (!CurrentSession().fullSimulatorProcess.load(std::memory_order_acquire) &&
        !CurrentSession().simNeedsMetalDevice.load(std::memory_order_acquire)) return;
    auto &hooks = CurrentWebKitHooks();
    if (!hooks.dispatchAfterF) {
        using DlsymFn = void *(*)(void *, const char *);
        const auto dlsymAddr = hm_pac_strip_instruction(GuestObjcRuntimeSymbol("_dlsym"));
        if (dlsymAddr) {
            auto dlsymFn = reinterpret_cast<DlsymFn>(hm_pac_sign_pointer(dlsymAddr, 0, 0));
            void *rtldDefault = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
            SyncCurrentGuestX18();
            if (void *s = dlsymFn(rtldDefault, "dispatch_time")) {
                hooks.dispatchTime = reinterpret_cast<decltype(hooks.dispatchTime)>(
                    hm_pac_sign_pointer(hm_pac_strip_instruction(reinterpret_cast<uint64_t>(s)), 0, 0));
            }
            SyncCurrentGuestX18();
            if (void *s = dlsymFn(rtldDefault, "dispatch_after_f")) {
                hooks.dispatchAfterF = reinterpret_cast<decltype(hooks.dispatchAfterF)>(
                    hm_pac_sign_pointer(hm_pac_strip_instruction(reinterpret_cast<uint64_t>(s)), 0, 0));
            }
            SyncCurrentGuestX18();
            if (void *s = dlsymFn(rtldDefault, "_dispatch_main_q")) {
                hooks.mainQueue = s;
            }
        }
    }
    if (!hooks.dispatchTime || !hooks.dispatchAfterF || !hooks.mainQueue) return;
    if (hooks.simPumpRunning.exchange(true, std::memory_order_acq_rel)) return;
    SyncCurrentGuestX18();
    uint64_t when = hooks.dispatchTime(0ULL, 50LL * 1000LL * 1000LL);
    SyncCurrentGuestX18();
    hooks.dispatchAfterF(when, hooks.mainQueue, nullptr, HeadlessWebKitPumpTick);
}

void InvokeVoidBlock(void *block)
{
    if (!block) return;
    auto *lit = reinterpret_cast<GuestBlockLiteral *>(block);
    const uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
    if (!fnAddr) return;
    using Fn = void (*)(void *);
    SyncCurrentGuestX18();
    reinterpret_cast<Fn>(hm_pac_sign_pointer(fnAddr, 0, 0))(block);
}

void InvokeObjBlock(void *block, void *arg)
{
    if (!block) return;
    auto *lit = reinterpret_cast<GuestBlockLiteral *>(block);
    const uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
    if (!fnAddr) return;
    using Fn = void (*)(void *, void *);
    SyncCurrentGuestX18();
    reinterpret_cast<Fn>(hm_pac_sign_pointer(fnAddr, 0, 0))(block, arg);
}

void EnqueueCookieCommandToHost(GuestSceneCalls &calls, void *cookieObj, bool isDelete)
{
    if (!cookieObj) return;
    const std::string name = GuestNSStringToUtf8(calls, calls.callObject(cookieObj, "name"));
    const std::string val = GuestNSStringToUtf8(calls, calls.callObject(cookieObj, "value"));
    std::string domain = GuestNSStringToUtf8(calls, calls.callObject(cookieObj, "domain"));
    std::string path = GuestNSStringToUtf8(calls, calls.callObject(cookieObj, "path"));
    if (name.empty() || domain.empty()) return;
    if (path.empty()) path = "/";
    std::string cleanDomain = domain;
    if (!cleanDomain.empty() && cleanDomain[0] == '.') cleanDomain.erase(0, 1);
    const bool secure = calls.callCount(cookieObj, "isSecure") != 0;
    const bool httpOnly = calls.callCount(cookieObj, "isHTTPOnly") != 0;
    const std::string url = std::string(secure ? "https://" : "http://") + cleanDomain + path;
    std::string header = name + "=" + (isDelete ? "" : val) + "; Domain=" + domain + "; Path=" + path;
    if (isDelete) {
        header += "; Max-Age=0";
    }
    if (secure) header += "; Secure";
    if (httpOnly) header += "; HttpOnly";
    auto &bridge = CurrentSession().webViewBridge;
    std::lock_guard<std::mutex> lock(bridge.mutex);
    uint32_t targetId = 0;
    if (!bridge.views.empty()) targetId = bridge.views.begin()->first;
    bridge.hostCommands.push_back({targetId, 0, isDelete ? "deleteCookie" : "setCookie", url, header});
}

void HookWKCookieStoreSetCookie(void *, void *, void *cookieObj, void *completion)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    if (cookieObj) {
        if (void *storageCls = calls.getClass("NSHTTPCookieStorage")) {
            if (void *storage = calls.callObject(storageCls, "sharedHTTPCookieStorage")) {
                calls.callObjects(storage, "setCookie:", cookieObj);
            }
        }
        EnqueueCookieCommandToHost(calls, cookieObj, false);
    }
    InvokeVoidBlock(completion);
}

void HookWKCookieStoreDeleteCookie(void *, void *, void *cookieObj, void *completion)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    if (cookieObj) {
        if (void *storageCls = calls.getClass("NSHTTPCookieStorage")) {
            if (void *storage = calls.callObject(storageCls, "sharedHTTPCookieStorage")) {
                calls.callObjects(storage, "deleteCookie:", cookieObj);
            }
        }
        EnqueueCookieCommandToHost(calls, cookieObj, true);
    }
    InvokeVoidBlock(completion);
}

void HookWKCookieStoreGetAllCookies(void *, void *, void *completion)
{
    GuestX18Guard guard;
    if (!completion) return;
    GuestSceneCalls calls;
    void *cookies = nullptr;
    if (void *storageCls = calls.getClass("NSHTTPCookieStorage")) {
        if (void *storage = calls.callObject(storageCls, "sharedHTTPCookieStorage")) {
            cookies = calls.callObject(storage, "cookies");
        }
    }
    if (!cookies) {
        if (void *arrCls = calls.getClass("NSArray")) {
            cookies = calls.callObject(arrCls, "array");
        }
    }
    InvokeObjBlock(completion, cookies);
}

void SyncCookiesFromHostToGuest(GuestSceneCalls &calls, const std::string &urlStr, const std::string &cookieStr)
{
    if (urlStr.empty() || cookieStr.empty()) return;
    void *storageCls = calls.getClass("NSHTTPCookieStorage");
    void *cookieCls = calls.getClass("NSHTTPCookie");
    void *dictCls = calls.getClass("NSMutableDictionary");
    if (!storageCls || !cookieCls || !dictCls) return;
    void *storage = calls.callObject(storageCls, "sharedHTTPCookieStorage");
    if (!storage) return;

    // Extract host from urlStr
    std::string host;
    const auto schemePos = urlStr.find("://");
    if (schemePos != std::string::npos) {
        const size_t hostStart = schemePos + 3;
        size_t hostEnd = urlStr.find_first_of(":/?#", hostStart);
        host = (hostEnd == std::string::npos)
            ? urlStr.substr(hostStart)
            : urlStr.substr(hostStart, hostEnd - hostStart);
    }
    if (host.empty()) return;

    void *kName = Utf8ToGuestNSString(calls, "Name");
    void *kValue = Utf8ToGuestNSString(calls, "Value");
    void *kDomain = Utf8ToGuestNSString(calls, "Domain");
    void *kPath = Utf8ToGuestNSString(calls, "Path");
    void *nsDomain = Utf8ToGuestNSString(calls, host);
    void *nsPath = Utf8ToGuestNSString(calls, "/");
    if (!kName || !kValue || !kDomain || !kPath || !nsDomain || !nsPath) return;

    size_t pos = 0;
    unsigned synced = 0;
    while (pos < cookieStr.size() && synced < 64) {
        size_t semi = cookieStr.find(';', pos);
        std::string pair = (semi == std::string::npos)
            ? cookieStr.substr(pos)
            : cookieStr.substr(pos, semi - pos);
        pos = (semi == std::string::npos) ? cookieStr.size() : (semi + 1);
        size_t eq = pair.find('=');
        if (eq == std::string::npos) continue;
        std::string n = pair.substr(0, eq);
        std::string v = pair.substr(eq + 1);
        auto trim = [](std::string &s) {
            size_t b = 0;
            while (b < s.size() && (s[b] == ' ' || s[b] == '\t')) ++b;
            size_t e = s.size();
            while (e > b && (s[e - 1] == ' ' || s[e - 1] == '\t')) --e;
            s = s.substr(b, e - b);
        };
        trim(n);
        trim(v);
        if (n.empty()) continue;
        void *dict = calls.callObject(dictCls, "dictionary");
        if (!dict) continue;
        void *nsN = Utf8ToGuestNSString(calls, n);
        void *nsV = Utf8ToGuestNSString(calls, v);
        if (!nsN || !nsV) continue;
        calls.callObjects(dict, "setObject:forKey:", nsN, kName);
        calls.callObjects(dict, "setObject:forKey:", nsV, kValue);
        calls.callObjects(dict, "setObject:forKey:", nsDomain, kDomain);
        calls.callObjects(dict, "setObject:forKey:", nsPath, kPath);
        if (void *cookie = calls.callObjects(cookieCls, "cookieWithProperties:", dict)) {
            calls.callObjects(storage, "setCookie:", cookie);
            ++synced;
        }
    }
}

int32_t ComputeViewDfsOrder(GuestSceneCalls &calls, void *root, void *target, int32_t &counter, unsigned depth)
{
    if (!root || !target || depth > 48 || counter > 4096) return -1;
    if (root == target) return counter;
    ++counter;
    void *subs = calls.callObject(root, "subviews");
    const unsigned long count = std::min<unsigned long>(calls.callCount(subs, "count"), 256);
    for (unsigned long i = 0; i < count; ++i) {
        void *child = calls.callObjects(subs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
        const int32_t found = ComputeViewDfsOrder(calls, child, target, counter, depth + 1);
        if (found >= 0) return found;
    }
    return -1;
}

} // namespace

void EnsureWebKitBridgeInstalled(GuestSceneCalls &calls)
{
    if (!hm_guest_pac_is_stripped()) return;
    auto &hooks = CurrentWebKitHooks();
    if (hooks.origInitWithFrameConfig) return;
    void *wkCls = calls.getClass("WKWebView");
    if (!wkCls) return;

    if (void *uccCls = calls.getClass("WKUserContentController")) {
        hooks.origAddHandler = ReplaceMethod(calls, uccCls,
            "addScriptMessageHandler:name:", reinterpret_cast<void *>(&HookAddScriptMessageHandler));
        hooks.origAddHandlerWorld = ReplaceMethod(calls, uccCls,
            "addScriptMessageHandler:contentWorld:name:", reinterpret_cast<void *>(&HookAddScriptMessageHandlerWorld));
        hooks.origRemoveHandler = ReplaceMethod(calls, uccCls,
            "removeScriptMessageHandlerForName:", reinterpret_cast<void *>(&HookRemoveScriptMessageHandler));
        hooks.origAddUserScript = ReplaceMethod(calls, uccCls,
            "addUserScript:", reinterpret_cast<void *>(&HookAddUserScript));
        hooks.origRemoveAllUserScripts = ReplaceMethod(calls, uccCls,
            "removeAllUserScripts", reinterpret_cast<void *>(&HookRemoveAllUserScripts));
    }
    if (void *cfgCls = calls.getClass("WKWebViewConfiguration")) {
        hooks.origSetSchemeHandler = ReplaceMethod(calls, cfgCls,
            "setURLSchemeHandler:forURLScheme:", reinterpret_cast<void *>(&HookSetURLSchemeHandler));
    }
    if (void *cookieStoreCls = calls.getClass("WKHTTPCookieStore")) {
        ReplaceMethod(calls, cookieStoreCls, "setCookie:completionHandler:",
            reinterpret_cast<void *>(&HookWKCookieStoreSetCookie));
        ReplaceMethod(calls, cookieStoreCls, "deleteCookie:completionHandler:",
            reinterpret_cast<void *>(&HookWKCookieStoreDeleteCookie));
        ReplaceMethod(calls, cookieStoreCls, "getAllCookies:",
            reinterpret_cast<void *>(&HookWKCookieStoreGetAllCookies));
    }

    if (void *uiViewCls = calls.getClass("UIView")) {
        using GetMethodFn = void *(*)(void *, void *);
        using GetImpFn = void *(*)(void *);
        const auto getMethod = reinterpret_cast<GetMethodFn>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
        const auto getImp = reinterpret_cast<GetImpFn>(GuestObjcRuntimeSymbol("_method_getImplementation"));
        auto uiViewImp = [&](const char *selName) -> void * {
            if (!getMethod || !getImp) return nullptr;
            void *m = getMethod(uiViewCls, calls.selector(selName));
            if (!m) return nullptr;
            const uint64_t raw = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(getImp(m)));
            return reinterpret_cast<void *>(raw);
        };
        hooks.uiViewInitWithFrame = uiViewImp("initWithFrame:");
        hooks.uiViewDealloc = uiViewImp("dealloc");
        for (const char *selName : {
                "setFrame:", "setBounds:", "layoutSubviews",
                "didMoveToWindow", "didMoveToSuperview",
                "willMoveToWindow:", "willMoveToSuperview:",
                "safeAreaInsetsDidChange", "traitCollectionDidChange:",
                "hitTest:withEvent:", "pointInside:withEvent:",
                "setOpaque:", "isOpaque", "setBackgroundColor:", "backgroundColor"}) {
            if (void *imp = uiViewImp(selName)) {
                ReplaceMethod(calls, wkCls, selName, imp);
            }
        }
    }

    hooks.origInitWithFrameConfig = ReplaceMethod(calls, wkCls,
        "initWithFrame:configuration:", reinterpret_cast<void *>(&HookWKWebViewInitWithFrameConfig));
    ReplaceMethod(calls, wkCls, "initWithFrame:", reinterpret_cast<void *>(&HookWKWebViewInitWithFrame));
    hooks.origDealloc = ReplaceMethod(calls, wkCls,
        "dealloc", reinterpret_cast<void *>(&HookWKWebViewDealloc));
    ReplaceMethod(calls, wkCls, "configuration", reinterpret_cast<void *>(&HookWKWebViewConfiguration));
    ReplaceMethod(calls, wkCls, "scrollView", reinterpret_cast<void *>(&HookWKWebViewScrollView));
    ReplaceMethod(calls, wkCls, "navigationDelegate", reinterpret_cast<void *>(&HookWKWebViewGetNavDelegate));
    ReplaceMethod(calls, wkCls, "setNavigationDelegate:", reinterpret_cast<void *>(&HookWKWebViewSetNavDelegate));
    ReplaceMethod(calls, wkCls, "UIDelegate", reinterpret_cast<void *>(&HookWKWebViewGetUIDelegate));
    ReplaceMethod(calls, wkCls, "setUIDelegate:", reinterpret_cast<void *>(&HookWKWebViewSetUIDelegate));
    ReplaceMethod(calls, wkCls, "customUserAgent", reinterpret_cast<void *>(&HookWKWebViewGetUserAgent));
    ReplaceMethod(calls, wkCls, "setCustomUserAgent:", reinterpret_cast<void *>(&HookWKWebViewSetUserAgent));
    ReplaceMethod(calls, wkCls, "_userAgent", reinterpret_cast<void *>(&HookWKWebViewPrivateUserAgent));
    ReplaceMethod(calls, wkCls, "_customUserAgent", reinterpret_cast<void *>(&HookWKWebViewGetUserAgent));
    ReplaceMethod(calls, wkCls, "_setCustomUserAgent:", reinterpret_cast<void *>(&HookWKWebViewSetUserAgent));
    ReplaceMethod(calls, wkCls, "allowsBackForwardNavigationGestures", reinterpret_cast<void *>(&HookWKWebViewBoolFalse));
    ReplaceMethod(calls, wkCls, "setAllowsBackForwardNavigationGestures:", reinterpret_cast<void *>(&HookWKWebViewSetBoolNoop));
    ReplaceMethod(calls, wkCls, "allowsLinkPreview", reinterpret_cast<void *>(&HookWKWebViewBoolFalse));
    ReplaceMethod(calls, wkCls, "setAllowsLinkPreview:", reinterpret_cast<void *>(&HookWKWebViewSetBoolNoop));
    ReplaceMethod(calls, wkCls, "isInspectable", reinterpret_cast<void *>(&HookWKWebViewBoolFalse));
    ReplaceMethod(calls, wkCls, "setInspectable:", reinterpret_cast<void *>(&HookWKWebViewSetBoolNoop));
    ReplaceMethod(calls, wkCls, "estimatedProgress", reinterpret_cast<void *>(&HookWKWebViewEstimatedProgress));
    ReplaceMethod(calls, wkCls, "loadHTMLString:baseURL:", reinterpret_cast<void *>(&HookWKWebViewLoadHTMLString));
    ReplaceMethod(calls, wkCls, "loadRequest:", reinterpret_cast<void *>(&HookWKWebViewLoadRequest));
    ReplaceMethod(calls, wkCls, "loadFileURL:allowingReadAccessToURL:", reinterpret_cast<void *>(&HookWKWebViewLoadFileURL));
    ReplaceMethod(calls, wkCls, "evaluateJavaScript:completionHandler:", reinterpret_cast<void *>(&HookWKWebViewEvaluateJS));
    ReplaceMethod(calls, wkCls, "evaluateJavaScript:inFrame:inContentWorld:completionHandler:",
        reinterpret_cast<void *>(&HookWKWebViewEvaluateJSInFrame));
    ReplaceMethod(calls, wkCls, "reload", reinterpret_cast<void *>(&HookWKWebViewReload));
    ReplaceMethod(calls, wkCls, "goBack", reinterpret_cast<void *>(&HookWKWebViewGoBack));
    ReplaceMethod(calls, wkCls, "goForward", reinterpret_cast<void *>(&HookWKWebViewGoForward));
    ReplaceMethod(calls, wkCls, "stopLoading", reinterpret_cast<void *>(&HookWKWebViewStopLoading));
    ReplaceMethod(calls, wkCls, "title", reinterpret_cast<void *>(&HookWKWebViewTitle));
    ReplaceMethod(calls, wkCls, "URL", reinterpret_cast<void *>(&HookWKWebViewURL));
    ReplaceMethod(calls, wkCls, "canGoBack", reinterpret_cast<void *>(&HookWKWebViewCanGoBack));
    ReplaceMethod(calls, wkCls, "canGoForward", reinterpret_cast<void *>(&HookWKWebViewCanGoForward));
    ReplaceMethod(calls, wkCls, "isLoading", reinterpret_cast<void *>(&HookWKWebViewIsLoading));

    EnsureScriptMessageClass(calls);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit",
        "Installed WKWebView -> ArkWeb bridge hooks wkCls=%{public}p", wkCls);
}

void SyncWebViewGeometries(GuestSessionState &session, GuestSceneCalls &calls, void *window)
{
    auto &bridge = session.webViewBridge;
    std::vector<std::pair<uint32_t, void *>> liveViews;
    {
        std::lock_guard<std::mutex> lock(bridge.mutex);
        if (bridge.views.empty()) return;
        liveViews.reserve(bridge.views.size());
        for (const auto &[id, rec] : bridge.views) {
            if (rec.guestWebView) liveViews.emplace_back(id, rec.guestWebView);
        }
    }
    struct LocalPoint { double x, y; };
    using BoundsFn = CGRect (*)(void *, void *);
    using ConvertFn = CGRect (*)(void *, void *, CGRect, void *);
    using AlphaFn = double (*)(void *, void *);
    using WindowLevelFn = double (*)(void *, void *);
    using HitTestFn = void *(*)(void *, void *, LocalPoint, void *);
    using IsDescendantFn = bool (*)(void *, void *, void *);
    void *selHitTest = calls.selector("hitTest:withEvent:");
    void *selIsDescendant = calls.selector("isDescendantOfView:");
    for (const auto &entry : liveViews) {
        const uint32_t id = entry.first;
        void *wv = entry.second;
        void *wvWindow = calls.callObject(wv, "window");
        bool visible = (wvWindow != nullptr);
        bool occluded = false;
        int32_t zOrder = 0;
        for (void *cur = wv; visible && cur; cur = calls.callObject(cur, "superview")) {
            if (calls.callCount(cur, "isHidden")) { visible = false; break; }
            if (void *alphaImp = calls.lookup(cur, "alpha")) {
                if (reinterpret_cast<AlphaFn>(alphaImp)(cur, calls.selector("alpha")) < 0.01) {
                    visible = false; break;
                }
            }
        }
        CGRect rect {};
        if (visible) {
            void *boundsImp = calls.lookup(wv, "bounds");
            void *convImp = calls.lookup(wv, "convertRect:toView:");
            if (boundsImp && convImp) {
                const CGRect b = reinterpret_cast<BoundsFn>(boundsImp)(wv, calls.selector("bounds"));
                rect = reinterpret_cast<ConvertFn>(convImp)(wv, calls.selector("convertRect:toView:"), b, wvWindow);
            }
            if (!std::isfinite(rect.x) || !std::isfinite(rect.y) ||
                !std::isfinite(rect.width) || !std::isfinite(rect.height) ||
                rect.width < 1.0 || rect.height < 1.0) {
                visible = false;
            }
        }
        // Check modal/sheet presentation & higher-level UIWindow occlusion.
        if (visible && wvWindow) {
            double myLevel = 0.0;
            if (void *lvlImp = calls.lookup(wvWindow, "windowLevel")) {
                myLevel = reinterpret_cast<WindowLevelFn>(lvlImp)(wvWindow, calls.selector("windowLevel"));
            }
            int32_t dfsCounter = 0;
            const int32_t dfsIdx = ComputeViewDfsOrder(calls, wvWindow, wv, dfsCounter, 0);
            zOrder = static_cast<int32_t>(std::clamp(myLevel, -1000.0, 10000.0)) * 100 +
                     (dfsIdx >= 0 ? (dfsIdx % 100) : 0);

            const double cx = rect.x + rect.width * 0.5;
            const double cy = rect.y + rect.height * 0.5;

            // 1. Check if a higher-windowLevel visible UIWindow (e.g. alert/sheet window) covers wv.
            if (void *winScene = calls.callObject(wvWindow, "windowScene")) {
                if (void *wins = calls.callObject(winScene, "windows")) {
                    const unsigned long wCount = std::min<unsigned long>(calls.callCount(wins, "count"), 16);
                    for (unsigned long wi = 0; wi < wCount; ++wi) {
                        void *otherWin = calls.callObjects(wins, "objectAtIndexedSubscript:", reinterpret_cast<void *>(wi));
                        if (!otherWin || otherWin == wvWindow) continue;
                        if (calls.callCount(otherWin, "isHidden")) continue;
                        if (void *alphaImp = calls.lookup(otherWin, "alpha")) {
                            if (reinterpret_cast<AlphaFn>(alphaImp)(otherWin, calls.selector("alpha")) < 0.01) continue;
                        }
                        double otherLevel = 0.0;
                        if (void *lvlImp = calls.lookup(otherWin, "windowLevel")) {
                            otherLevel = reinterpret_cast<WindowLevelFn>(lvlImp)(otherWin, calls.selector("windowLevel"));
                        }
                        if (otherLevel > myLevel) {
                            if (void *hitImp = calls.lookup(otherWin, "hitTest:withEvent:")) {
                                SyncCurrentGuestX18();
                                if (reinterpret_cast<HitTestFn>(hitImp)(otherWin, selHitTest, LocalPoint {cx, cy}, nullptr) != nullptr) {
                                    occluded = true;
                                    visible = false;
                                    break;
                                }
                            }
                        }
                    }
                }
            }

            // 2. Check if rootViewController has a presented UIKit modal/sheet covering wv.
            if (visible && selIsDescendant) {
                void *rootVc = calls.callObject(wvWindow, "rootViewController");
                void *topPresented = nullptr;
                for (void *vc = rootVc; vc && calls.lookup(vc, "presentedViewController"); ) {
                    void *next = calls.callObject(vc, "presentedViewController");
                    if (!next || next == vc) break;
                    topPresented = next;
                    vc = next;
                }
                if (topPresented) {
                    void *modalView = calls.lookup(topPresented, "viewIfLoaded")
                        ? calls.callObject(topPresented, "viewIfLoaded")
                        : calls.callObject(topPresented, "view");
                    if (modalView && calls.callObject(modalView, "window") == wvWindow &&
                        !calls.callCount(modalView, "isHidden")) {
                        bool wvInsideModal = (wv == modalView);
                        if (!wvInsideModal) {
                            if (void *descImp = calls.lookup(wv, "isDescendantOfView:")) {
                                SyncCurrentGuestX18();
                                wvInsideModal = reinterpret_cast<IsDescendantFn>(descImp)(wv, selIsDescendant, modalView);
                            }
                        }
                        if (!wvInsideModal) {
                            void *boundsImp = calls.lookup(modalView, "bounds");
                            void *convImp = calls.lookup(modalView, "convertRect:toView:");
                            if (boundsImp && convImp) {
                                const CGRect mb = reinterpret_cast<BoundsFn>(boundsImp)(modalView, calls.selector("bounds"));
                                const CGRect mRect = reinterpret_cast<ConvertFn>(convImp)(modalView, calls.selector("convertRect:toView:"), mb, wvWindow);
                                const bool coversCenter =
                                    cx >= mRect.x && cx <= (mRect.x + mRect.width) &&
                                    cy >= mRect.y && cy <= (mRect.y + mRect.height);
                                if (coversCenter && mRect.width >= 32.0 && mRect.height >= 32.0) {
                                    occluded = true;
                                    visible = false;
                                }
                            }
                        }
                    }
                }
            }
        }
        // Native ArkWeb overlays render above the Vulkan UIKit surface. Use UIKit's
        // authoritative window hit-test so occluded background WKWebViews (e.g.
        // Monaco behind SwiftUI Welcome/Sidebar/Sheets) stay hidden and overlapping
        // UINavigationBars / sidebars are clipped instead of covered by ArkWeb.
        if (visible && wvWindow && selHitTest && selIsDescendant) {
            void *hitImp = calls.lookup(wvWindow, "hitTest:withEvent:");
            if (hitImp) {
                auto hitsWv = [&](double px, double py) -> bool {
                    SyncCurrentGuestX18();
                    void *hit = reinterpret_cast<HitTestFn>(hitImp)(
                        wvWindow, selHitTest, LocalPoint {px, py}, nullptr);
                    if (!hit) return false;
                    if (hit == wv) return true;
                    void *descImp = calls.lookup(hit, "isDescendantOfView:");
                    if (!descImp) return false;
                    SyncCurrentGuestX18();
                    return reinterpret_cast<IsDescendantFn>(descImp)(hit, selIsDescendant, wv);
                };
                const double cx = rect.x + rect.width * 0.5;
                const double cy = rect.y + rect.height * 0.5;
                const double padX = std::min(16.0, rect.width * 0.25);
                const double padY = std::min(16.0, rect.height * 0.25);
                const bool anyHit =
                    hitsWv(cx, cy) ||
                    hitsWv(rect.x + padX, rect.y + padY) ||
                    hitsWv(rect.x + rect.width - padX, rect.y + padY) ||
                    hitsWv(rect.x + padX, rect.y + rect.height - padY) ||
                    hitsWv(rect.x + rect.width - padX, rect.y + rect.height - padY);
                if (!anyHit) {
                    occluded = true;
                    visible = false;
                } else {
                    // Clip top edge below overlapping UINavigationBar / toolbar.
                    if (!hitsWv(cx, rect.y + 6.0)) {
                        const double maxTop = rect.y + std::min(140.0, rect.height * 0.5);
                        double y = rect.y + 8.0;
                        while (y < maxTop && !hitsWv(cx, y)) y += 8.0;
                        if (y < rect.y + rect.height - 1.0 && hitsWv(cx, y)) {
                            rect.height -= (y - rect.y);
                            rect.y = y;
                        }
                    }
                    // Clip left edge right of an overlapping sidebar panel.
                    const double midY = rect.y + rect.height * 0.5;
                    if (!hitsWv(rect.x + 8.0, midY)) {
                        const double maxLeft = rect.x + rect.width - 16.0;
                        double x = rect.x + 16.0;
                        while (x < maxLeft && !hitsWv(x, midY)) x += 16.0;
                        if (x < rect.x + rect.width - 1.0 && hitsWv(x, midY)) {
                            rect.width -= (x - rect.x);
                            rect.x = x;
                        }
                    }
                }
            }
        }
        {
            std::lock_guard<std::mutex> zlock(gWebViewZStateMutex);
            gWebViewZState[id] = WebViewZOrderState {zOrder, occluded};
        }
        std::lock_guard<std::mutex> lock(bridge.mutex);
        auto it = bridge.views.find(id);
        if (it != bridge.views.end()) {
            it->second.visible = visible;
            if (visible) {
                it->second.x = rect.x;
                it->second.y = rect.y;
                it->second.width = rect.width;
                it->second.height = rect.height;
            }
        }
    }
}

bool DispatchWebViewEvents(GuestSessionState &session, GuestSceneCalls &calls)
{
    std::deque<WebViewHostEvent> events;
    {
        auto &bridge = session.webViewBridge;
        std::lock_guard<std::mutex> lock(bridge.mutex);
        if (bridge.guestEvents.empty()) return false;
        events.swap(bridge.guestEvents);
    }
    bool delivered = false;
    for (const auto &ev : events) {
        void *wv = nullptr;
        void *ucc = nullptr;
        void *handler = nullptr;
        void *handlerNameObj = nullptr;
        void *evalBlock = nullptr;
        {
            auto &bridge = session.webViewBridge;
            std::lock_guard<std::mutex> lock(bridge.mutex);
            auto it = bridge.views.find(ev.webViewId);
            if (it != bridge.views.end()) {
                wv = it->second.guestWebView;
                ucc = it->second.userContentController;
                if (ev.type == "didStart") {
                    it->second.isLoading = true;
                    if (!ev.arg1.empty()) it->second.url = ev.arg1;
                } else if (ev.type == "didFinish") {
                    it->second.isLoading = false;
                    if (!ev.arg1.empty()) it->second.url = ev.arg1;
                    if (!ev.arg2.empty()) it->second.title = ev.arg2;
                    it->second.canGoBack = (ev.flags & 2u) != 0;
                    it->second.canGoForward = (ev.flags & 4u) != 0;
                } else if (ev.type == "didFail") {
                    it->second.isLoading = false;
                } else if (ev.type == "titleChanged") {
                    it->second.title = ev.arg1;
                } else if (ev.type == "scriptMessage") {
                    auto hit = it->second.handlers.find(ev.arg1);
                    if (hit != it->second.handlers.end()) {
                        handler = hit->second.handler;
                        handlerNameObj = hit->second.nameObj;
                    }
                }
            }
            if (ev.type == "evalResult" && ev.evalId != 0) {
                auto bit = bridge.pendingEvalBlocks.find(ev.evalId);
                if (bit != bridge.pendingEvalBlocks.end()) {
                    evalBlock = bit->second;
                    bridge.pendingEvalBlocks.erase(bit);
                }
            }
        }
        if (ev.type == "evalResult" && evalBlock) {
            auto *lit = reinterpret_cast<GuestBlockLiteral *>(evalBlock);
            const uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
            if (fnAddr) {
                void *resObj = nullptr;
                void *errObj = nullptr;
                const bool ok = (ev.flags & 1u) != 0;
                if (ok) {
                    resObj = ParseJsonToGuestObj(calls, ev.arg1);
                } else {
                    void *nsErrCls = calls.getClass("NSError");
                    void *nsDictCls = calls.getClass("NSDictionary");
                    void *domain = Utf8ToGuestNSString(calls, "WKErrorDomain");
                    void *msg = Utf8ToGuestNSString(calls, ev.arg1.empty() ? "JavaScript evaluation failed" : ev.arg1);
                    void *key = Utf8ToGuestNSString(calls, "NSLocalizedDescription");
                    void *userInfo = (nsDictCls && msg && key)
                        ? calls.callObjects(nsDictCls, "dictionaryWithObject:forKey:", msg, key) : nullptr;
                    if (nsErrCls && domain) {
                        void *imp = calls.lookup(nsErrCls, "errorWithDomain:code:userInfo:");
                        if (imp) {
                            using ErrFn = void *(*)(void *, void *, void *, int64_t, void *);
                            errObj = reinterpret_cast<ErrFn>(imp)(
                                nsErrCls, calls.selector("errorWithDomain:code:userInfo:"), domain, 4, userInfo);
                        }
                    }
                }
                using BlockInvokeFn = void (*)(void *, void *, void *);
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit",
                    "Delivering evalResult id=%{public}u evalId=%{public}u ok=%{public}d res=%{public}s",
                    ev.webViewId, ev.evalId, ok ? 1 : 0, ev.arg1.c_str());
                reinterpret_cast<BlockInvokeFn>(fnAddr)(evalBlock, resObj, errObj);
                delivered = true;
            }
            ReleaseGuestBlock(evalBlock);
            continue;
        }
        if (ev.type == "cookiesSync") {
            SyncCookiesFromHostToGuest(calls, ev.arg1, ev.arg2);
            continue;
        }
        if (!wv) continue;
        if (ev.type == "didStart") {
            void *del = calls.callObject(wv, "navigationDelegate");
            if (del && GuestRespondsTo(calls, del, "webView:didStartProvisionalNavigation:")) {
                calls.callObjects(del, "webView:didStartProvisionalNavigation:", wv, nullptr);
            }
            if (del && GuestRespondsTo(calls, del, "webView:didCommitNavigation:")) {
                calls.callObjects(del, "webView:didCommitNavigation:", wv, nullptr);
            }
            delivered = true;
        } else if (ev.type == "didFinish") {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit",
                "Delivering didFinish id=%{public}u url=%{public}s title=%{public}s",
                ev.webViewId, ev.arg1.c_str(), ev.arg2.c_str());
            void *del = calls.callObject(wv, "navigationDelegate");
            if (del && GuestRespondsTo(calls, del, "webView:didFinishNavigation:")) {
                calls.callObjects(del, "webView:didFinishNavigation:", wv, nullptr);
            }
            delivered = true;
        } else if (ev.type == "didFail") {
            void *del = calls.callObject(wv, "navigationDelegate");
            if (del && GuestRespondsTo(calls, del, "webView:didFailNavigation:withError:")) {
                void *nsErrCls = calls.getClass("NSError");
                void *nsDictCls = calls.getClass("NSDictionary");
                void *domain = Utf8ToGuestNSString(calls, "NSURLErrorDomain");
                void *msg = Utf8ToGuestNSString(calls, ev.arg1.empty() ? "Navigation failed" : ev.arg1);
                void *key = Utf8ToGuestNSString(calls, "NSLocalizedDescription");
                void *userInfo = (nsDictCls && msg && key)
                    ? calls.callObjects(nsDictCls, "dictionaryWithObject:forKey:", msg, key) : nullptr;
                void *errObj = nullptr;
                if (nsErrCls && domain) {
                    void *imp = calls.lookup(nsErrCls, "errorWithDomain:code:userInfo:");
                    if (imp) {
                        using ErrFn = void *(*)(void *, void *, void *, int64_t, void *);
                        errObj = reinterpret_cast<ErrFn>(imp)(
                            nsErrCls, calls.selector("errorWithDomain:code:userInfo:"), domain, -1, userInfo);
                    }
                }
                calls.callObjects(del, "webView:didFailNavigation:withError:", wv, nullptr, errObj);
            }
            delivered = true;
        } else if ((ev.type == "scriptMessage" && ev.arg1 == "__hm_popup") || ev.type == "windowNew") {
            std::string urlStr = (ev.type == "windowNew") ? ev.arg1 : std::string();
            if (urlStr.empty()) {
                void *bodyObj = ParseJsonToGuestObj(calls, ev.arg2);
                if (bodyObj && GuestRespondsTo(calls, bodyObj, "objectForKey:")) {
                    void *urlVal = calls.callObjects(bodyObj, "objectForKey:", Utf8ToGuestNSString(calls, "url"));
                    urlStr = GuestNSStringToUtf8(calls, urlVal);
                }
            }
            if (!urlStr.empty()) {
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit",
                    "Handling popup id=%{public}u url=%{public}s", ev.webViewId, urlStr.c_str());
                void *nsUrlCls = calls.getClass("NSURL");
                void *nsReqCls = calls.getClass("NSURLRequest");
                void *nsUrl = nsUrlCls ? calls.callObjects(nsUrlCls, "URLWithString:", Utf8ToGuestNSString(calls, urlStr)) : nullptr;
                void *nsReq = (nsReqCls && nsUrl) ? calls.callObjects(nsReqCls, "requestWithURL:", nsUrl) : nullptr;
                void *uiDel = calls.callObject(wv, "UIDelegate");
                bool handledByDelegate = false;
                if (uiDel && nsReq &&
                    GuestRespondsTo(calls, uiDel, "webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:")) {
                    void *actCls = EnsureNavigationActionClass(calls);
                    void *navAct = actCls ? calls.callObject(calls.callObject(actCls, "alloc"), "init") : nullptr;
                    void *featCls = EnsureWindowFeaturesClass(calls);
                    void *features = nullptr;
                    if (featCls) {
                        features = calls.callObject(featCls, "alloc");
                        if (features && calls.lookup(features, "init")) {
                            features = calls.callObject(features, "init");
                        }
                    }
                    void *cfg = calls.callObject(wv, "configuration");
                    if (navAct) {
                        SetAssoc(navAct, &kNavActionRequestKey, nsReq);
                        SetAssoc(navAct, &kNavActionIsPopupKey, navAct, 0 /* ASSIGN marker */);
                        using CreateWvFn = void *(*)(void *, void *, void *, void *, void *, void *);
                        if (void *imp = calls.lookup(uiDel,
                                "webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:")) {
                            SyncCurrentGuestX18();
                            void *newWv = reinterpret_cast<CreateWvFn>(imp)(
                                uiDel,
                                calls.selector("webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:"),
                                wv, cfg, navAct, features);
                            handledByDelegate = true;
                            if (newWv) {
                                void *newCfg = calls.callObject(newWv, "configuration");
                                const uint32_t newId = EnsureWebViewRegistered(session, calls, newWv, newCfg);
                                auto &bridge = session.webViewBridge;
                                std::lock_guard<std::mutex> lock(bridge.mutex);
                                auto vit = bridge.views.find(newId);
                                if (vit != bridge.views.end()) {
                                    vit->second.url = urlStr;
                                    vit->second.isLoading = true;
                                }
                                bridge.hostCommands.push_back({newId, 0, "loadUrl", urlStr, ""});
                            }
                        }
                        calls.callObject(navAct, "release");
                    }
                    if (features) calls.callObject(features, "release");
                }
                if (!handledByDelegate) {
                    if (!IsHttpOrHttpsUrl(urlStr) && nsUrl) {
                        RoutePopupUrlToOpenURLBridge(calls, nsUrl);
                    } else {
                        // Navigate in-place cleanly when no WKUIDelegate creates a popup WKWebView.
                        auto &bridge = session.webViewBridge;
                        std::lock_guard<std::mutex> lock(bridge.mutex);
                        auto vit = bridge.views.find(ev.webViewId);
                        if (vit != bridge.views.end()) {
                            vit->second.url = urlStr;
                            vit->second.isLoading = true;
                        }
                        bridge.hostCommands.push_back({ev.webViewId, 0, "loadUrl", urlStr, ""});
                    }
                }
                delivered = true;
            }
        } else if ((ev.type == "scriptMessage" && ev.arg1 == "__hm_js_alert") || ev.type == "jsAlert") {
            std::string msg = (ev.type == "jsAlert") ? ev.arg1 : std::string();
            if (ev.type == "scriptMessage") {
                void *bodyObj = ParseJsonToGuestObj(calls, ev.arg2);
                if (bodyObj && GuestRespondsTo(calls, bodyObj, "objectForKey:")) {
                    msg = GuestNSStringToUtf8(calls,
                        calls.callObjects(bodyObj, "objectForKey:", Utf8ToGuestNSString(calls, "message")));
                }
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit",
                "JS alert id=%{public}u msg=%{public}s", ev.webViewId, msg.c_str());
            void *uiDel = calls.callObject(wv, "UIDelegate");
            void *globalIsa = GuestDlsym("_NSConcreteGlobalBlock");
            if (uiDel && globalIsa &&
                GuestRespondsTo(calls, uiDel, "webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:")) {
                static JsAlertCompletionBlock sAlertBlk {
                    nullptr, (1u << 28), 0, &JsAlertCompletionInvoke, &gJsAlertDesc
                };
                sAlertBlk.isa = globalIsa;
                std::string curUrl;
                {
                    auto &bridge = session.webViewBridge;
                    std::lock_guard<std::mutex> lock(bridge.mutex);
                    auto vit = bridge.views.find(ev.webViewId);
                    if (vit != bridge.views.end()) curUrl = vit->second.url;
                }
                void *frameInfo = CreateGuestFrameInfo(calls, wv, curUrl);
                using AlertFn = void (*)(void *, void *, void *, void *, void *, void *);
                if (void *imp = calls.lookup(uiDel,
                        "webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:")) {
                    SyncCurrentGuestX18();
                    reinterpret_cast<AlertFn>(imp)(
                        uiDel,
                        calls.selector("webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:"),
                        wv, Utf8ToGuestNSString(calls, msg), frameInfo, &sAlertBlk);
                }
                if (frameInfo) calls.callObject(frameInfo, "release");
            } else {
                PresentFallbackAlertInGuest(calls, wv, msg);
            }
            delivered = true;
        } else if ((ev.type == "scriptMessage" && ev.arg1 == "__hm_js_confirm") || ev.type == "jsConfirm") {
            std::string msg = (ev.type == "jsConfirm") ? ev.arg1 : std::string();
            if (ev.type == "scriptMessage") {
                void *bodyObj = ParseJsonToGuestObj(calls, ev.arg2);
                if (bodyObj && GuestRespondsTo(calls, bodyObj, "objectForKey:")) {
                    msg = GuestNSStringToUtf8(calls,
                        calls.callObjects(bodyObj, "objectForKey:", Utf8ToGuestNSString(calls, "message")));
                }
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit",
                "JS confirm id=%{public}u msg=%{public}s", ev.webViewId, msg.c_str());
            void *uiDel = calls.callObject(wv, "UIDelegate");
            void *globalIsa = GuestDlsym("_NSConcreteGlobalBlock");
            if (uiDel && globalIsa &&
                GuestRespondsTo(calls, uiDel, "webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:")) {
                static JsConfirmCompletionBlock sConfirmBlk {
                    nullptr, (1u << 28), 0, &JsConfirmCompletionInvoke, &gJsConfirmDesc
                };
                sConfirmBlk.isa = globalIsa;
                std::string curUrl;
                {
                    auto &bridge = session.webViewBridge;
                    std::lock_guard<std::mutex> lock(bridge.mutex);
                    auto vit = bridge.views.find(ev.webViewId);
                    if (vit != bridge.views.end()) curUrl = vit->second.url;
                }
                void *frameInfo = CreateGuestFrameInfo(calls, wv, curUrl);
                using ConfirmFn = void (*)(void *, void *, void *, void *, void *, void *);
                if (void *imp = calls.lookup(uiDel,
                        "webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:")) {
                    SyncCurrentGuestX18();
                    reinterpret_cast<ConfirmFn>(imp)(
                        uiDel,
                        calls.selector("webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:"),
                        wv, Utf8ToGuestNSString(calls, msg), frameInfo, &sConfirmBlk);
                }
                if (frameInfo) calls.callObject(frameInfo, "release");
            }
            delivered = true;
        } else if ((ev.type == "scriptMessage" && ev.arg1 == "__hm_js_prompt") || ev.type == "jsPrompt") {
            std::string prompt = (ev.type == "jsPrompt") ? ev.arg1 : std::string();
            std::string defText = (ev.type == "jsPrompt") ? ev.arg2 : std::string();
            if (ev.type == "scriptMessage") {
                void *bodyObj = ParseJsonToGuestObj(calls, ev.arg2);
                if (bodyObj && GuestRespondsTo(calls, bodyObj, "objectForKey:")) {
                    prompt = GuestNSStringToUtf8(calls,
                        calls.callObjects(bodyObj, "objectForKey:", Utf8ToGuestNSString(calls, "message")));
                    defText = GuestNSStringToUtf8(calls,
                        calls.callObjects(bodyObj, "objectForKey:", Utf8ToGuestNSString(calls, "defaultText")));
                }
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit",
                "JS prompt id=%{public}u msg=%{public}s default=%{public}s",
                ev.webViewId, prompt.c_str(), defText.c_str());
            void *uiDel = calls.callObject(wv, "UIDelegate");
            void *globalIsa = GuestDlsym("_NSConcreteGlobalBlock");
            if (uiDel && globalIsa &&
                GuestRespondsTo(calls, uiDel, "webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:")) {
                static JsPromptCompletionBlock sPromptBlk {
                    nullptr, (1u << 28), 0, &JsPromptCompletionInvoke, &gJsPromptDesc
                };
                sPromptBlk.isa = globalIsa;
                std::string curUrl;
                {
                    auto &bridge = session.webViewBridge;
                    std::lock_guard<std::mutex> lock(bridge.mutex);
                    auto vit = bridge.views.find(ev.webViewId);
                    if (vit != bridge.views.end()) curUrl = vit->second.url;
                }
                void *frameInfo = CreateGuestFrameInfo(calls, wv, curUrl);
                using PromptFn = void (*)(void *, void *, void *, void *, void *, void *, void *);
                if (void *imp = calls.lookup(uiDel,
                        "webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:")) {
                    SyncCurrentGuestX18();
                    reinterpret_cast<PromptFn>(imp)(
                        uiDel,
                        calls.selector("webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:"),
                        wv, Utf8ToGuestNSString(calls, prompt), Utf8ToGuestNSString(calls, defText), frameInfo, &sPromptBlk);
                }
                if (frameInfo) calls.callObject(frameInfo, "release");
            }
            delivered = true;
        } else if (ev.type == "scriptMessage" && ev.arg1 == "__hm_nav_action") {
            void *bodyObj = ParseJsonToGuestObj(calls, ev.arg2);
            std::string urlStr;
            if (bodyObj && GuestRespondsTo(calls, bodyObj, "objectForKey:")) {
                void *urlVal = calls.callObjects(bodyObj, "objectForKey:", Utf8ToGuestNSString(calls, "url"));
                urlStr = GuestNSStringToUtf8(calls, urlVal);
            }
            if (!urlStr.empty()) {
                void *del = calls.callObject(wv, "navigationDelegate");
                if (del && GuestRespondsTo(calls, del, "webView:decidePolicyForNavigationAction:decisionHandler:")) {
                    void *nsUrlCls = calls.getClass("NSURL");
                    void *nsReqCls = calls.getClass("NSURLRequest");
                    void *nsUrl = nsUrlCls ? calls.callObjects(nsUrlCls, "URLWithString:", Utf8ToGuestNSString(calls, urlStr)) : nullptr;
                    void *nsReq = (nsReqCls && nsUrl) ? calls.callObjects(nsReqCls, "requestWithURL:", nsUrl) : nullptr;
                    void *actCls = EnsureNavigationActionClass(calls);
                    void *navAct = actCls ? calls.callObject(calls.callObject(actCls, "alloc"), "init") : nullptr;
                    void *globalBlockIsa = GuestDlsym("_NSConcreteGlobalBlock");
                    if (navAct && nsReq && globalBlockIsa) {
                        SetAssoc(navAct, &kNavActionRequestKey, nsReq);
                        auto *blk = new NavPolicyDecisionBlock {
                            globalBlockIsa,
                            (1u << 28) /* BLOCK_IS_GLOBAL */,
                            0,
                            &NavPolicyDecisionInvoke,
                            &gNavPolicyBlockDescriptor,
                            &session,
                            ev.webViewId,
                            urlStr,
                            false
                        };
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit",
                            "Dispatching decidePolicy id=%{public}u url=%{public}s",
                            ev.webViewId, urlStr.c_str());
                        calls.callObjects(del, "webView:decidePolicyForNavigationAction:decisionHandler:", wv, navAct, blk);
                        calls.callObject(navAct, "release");
                        delivered = true;
                    }
                } else {
                    auto &bridge = session.webViewBridge;
                    std::lock_guard<std::mutex> lock(bridge.mutex);
                    bridge.hostCommands.push_back({ev.webViewId, 0, "loadUrl", urlStr, ""});
                    delivered = true;
                }
            }
        } else if (ev.type == "scriptMessage" && handler) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosWebKit",
                "Delivering scriptMessage id=%{public}u name=%{public}s body=%{public}s",
                ev.webViewId, ev.arg1.c_str(), ev.arg2.c_str());
            void *msgCls = EnsureScriptMessageClass(calls);
            void *msg = msgCls ? calls.callObject(calls.callObject(msgCls, "alloc"), "init") : nullptr;
            if (msg) {
                void *bodyObj = ParseJsonToGuestObj(calls, ev.arg2);
                SetAssoc(msg, &kMsgBodyKey, bodyObj);
                SetAssoc(msg, &kMsgNameKey, handlerNameObj ? handlerNameObj : Utf8ToGuestNSString(calls, ev.arg1));
                SetAssoc(msg, &kMsgWebViewKey, wv);
                if (GuestRespondsTo(calls, handler, "userContentController:didReceiveScriptMessage:")) {
                    calls.callObjects(handler, "userContentController:didReceiveScriptMessage:", ucc, msg);
                }
                calls.callObject(msg, "release");
                delivered = true;
            }
        }
    }
    if (delivered) {
        session.guestTapCompleted.store(true, std::memory_order_release);
        session.sceneNeedsFrame.store(true, std::memory_order_release);
        hm_frame_schedule_arm_settle(session.frameSchedule);
    }
    return delivered;
}

std::string PollSessionWebViewsJson(GuestSessionState &session)
{
    auto &bridge = session.webViewBridge;
    std::lock_guard<std::mutex> lock(bridge.mutex);
    if (bridge.views.empty() && bridge.hostCommands.empty()) return {};

    std::string out = "{\"views\":[";
    bool firstView = true;
    for (const auto &[id, rec] : bridge.views) {
        if (!firstView) out.push_back(',');
        firstView = false;
        WebViewZOrderState zState {};
        {
            std::lock_guard<std::mutex> zlock(gWebViewZStateMutex);
            auto zit = gWebViewZState.find(id);
            if (zit != gWebViewZState.end()) zState = zit->second;
        }
        char buf[224];
        std::snprintf(buf, sizeof(buf),
            "{\"id\":%u,\"x\":%.2f,\"y\":%.2f,\"w\":%.2f,\"h\":%.2f,\"visible\":%s,\"zOrder\":%d,\"occluded\":%s,\"handlers\":[",
            id, rec.x, rec.y, rec.width, rec.height, rec.visible ? "true" : "false",
            zState.zOrder, zState.occluded ? "true" : "false");
        out += buf;
        for (size_t i = 0; i < rec.handlerNames.size(); ++i) {
            if (i) out.push_back(',');
            AppendJsonEscaped(out, rec.handlerNames[i]);
        }
        out += "],\"schemes\":[";
        for (size_t i = 0; i < rec.customSchemes.size(); ++i) {
            if (i) out.push_back(',');
            AppendJsonEscaped(out, rec.customSchemes[i]);
        }
        out += "],\"userScripts\":[";
        AppendJsonEscaped(out, GetNavAndDialogShimScript());
        for (size_t i = 0; i < rec.userScripts.size(); ++i) {
            out.push_back(',');
            AppendJsonEscaped(out, rec.userScripts[i]);
        }
        out += "]}";
    }
    out += "],\"commands\":[";
    bool firstCmd = true;
    while (!bridge.hostCommands.empty()) {
        const auto cmd = std::move(bridge.hostCommands.front());
        bridge.hostCommands.pop_front();
        if (!firstCmd) out.push_back(',');
        firstCmd = false;
        char head[96];
        std::snprintf(head, sizeof(head), "{\"id\":%u,\"evalId\":%u,\"op\":", cmd.webViewId, cmd.evalId);
        out += head;
        AppendJsonEscaped(out, cmd.op);
        out += ",\"arg1\":";
        AppendJsonEscaped(out, cmd.arg1);
        out += ",\"arg2\":";
        AppendJsonEscaped(out, cmd.arg2);
        out.push_back('}');
    }
    out += "]}";
    return out;
}

bool EnqueueSessionWebViewEvent(GuestSessionState &session, WebViewHostEvent event)
{
    {
        auto &bridge = session.webViewBridge;
        std::lock_guard<std::mutex> lock(bridge.mutex);
        if (bridge.guestEvents.size() >= 256) return false;
        bridge.guestEvents.push_back(std::move(event));
    }
    std::lock_guard<std::mutex> lock(session.sceneEventMutex);
    if (session.g_activeProcess && session.sceneEventSourceReady.load(std::memory_order_acquire)) {
        hm_process_post_scene_event(session.g_activeProcess);
    }
    return true;
}

void UnregisterSimulatorWebViewSession(GuestSessionState *session)
{
    if (!session) return;
    std::lock_guard<std::mutex> lock(gSimWebSessionsMutex);
    for (auto it = gSimWebSessions.begin(); it != gSimWebSessions.end(); ) {
        if (it->second == session) {
            it = gSimWebSessions.erase(it);
        } else {
            ++it;
        }
    }
}

std::string PollSimulatorWebViewsJson()
{
    std::vector<GuestSessionState *> sessions;
    {
        std::lock_guard<std::mutex> lock(gSimWebSessionsMutex);
        if (gSimWebSessions.empty()) return {};
        for (auto it = gSimWebSessions.begin(); it != gSimWebSessions.end(); ) {
            if (!it->second || it->second->stopRequested.load(std::memory_order_acquire)) {
                it = gSimWebSessions.erase(it);
            } else {
                sessions.push_back(it->second);
                ++it;
            }
        }
    }
    if (sessions.empty()) return {};

    std::string viewsOut;
    std::string cmdsOut;
    bool firstView = true;
    bool firstCmd = true;
    for (GuestSessionState *session : sessions) {
        if (session->stopRequested.load(std::memory_order_acquire)) continue;
        auto &bridge = session->webViewBridge;
        std::lock_guard<std::mutex> lock(bridge.mutex);
        for (const auto &[id, rec] : bridge.views) {
            if (!firstView) viewsOut.push_back(',');
            firstView = false;
            WebViewZOrderState zState {};
            {
                std::lock_guard<std::mutex> zlock(gWebViewZStateMutex);
                auto zit = gWebViewZState.find(id);
                if (zit != gWebViewZState.end()) zState = zit->second;
            }
            char buf[224];
            std::snprintf(buf, sizeof(buf),
                "{\"id\":%u,\"x\":%.2f,\"y\":%.2f,\"w\":%.2f,\"h\":%.2f,\"visible\":%s,\"zOrder\":%d,\"occluded\":%s,\"handlers\":[",
                id, rec.x, rec.y, rec.width, rec.height, rec.visible ? "true" : "false",
                zState.zOrder, zState.occluded ? "true" : "false");
            viewsOut += buf;
            for (size_t i = 0; i < rec.handlerNames.size(); ++i) {
                if (i) viewsOut.push_back(',');
                AppendJsonEscaped(viewsOut, rec.handlerNames[i]);
            }
            viewsOut += "],\"schemes\":[";
            for (size_t i = 0; i < rec.customSchemes.size(); ++i) {
                if (i) viewsOut.push_back(',');
                AppendJsonEscaped(viewsOut, rec.customSchemes[i]);
            }
            viewsOut += "],\"userScripts\":[";
            AppendJsonEscaped(viewsOut, GetNavAndDialogShimScript());
            for (size_t i = 0; i < rec.userScripts.size(); ++i) {
                viewsOut.push_back(',');
                AppendJsonEscaped(viewsOut, rec.userScripts[i]);
            }
            viewsOut += "]}";
        }
        while (!bridge.hostCommands.empty()) {
            const auto cmd = std::move(bridge.hostCommands.front());
            bridge.hostCommands.pop_front();
            if (!firstCmd) cmdsOut.push_back(',');
            firstCmd = false;
            char head[96];
            std::snprintf(head, sizeof(head), "{\"id\":%u,\"evalId\":%u,\"op\":", cmd.webViewId, cmd.evalId);
            cmdsOut += head;
            AppendJsonEscaped(cmdsOut, cmd.op);
            cmdsOut += ",\"arg1\":";
            AppendJsonEscaped(cmdsOut, cmd.arg1);
            cmdsOut += ",\"arg2\":";
            AppendJsonEscaped(cmdsOut, cmd.arg2);
            cmdsOut.push_back('}');
        }
    }
    if (firstView && firstCmd) return {};
    return "{\"views\":[" + viewsOut + "],\"commands\":[" + cmdsOut + "]}";
}

bool EnqueueSimulatorWebViewEvent(WebViewHostEvent event)
{
    std::vector<GuestSessionState *> sessions;
    {
        std::lock_guard<std::mutex> lock(gSimWebSessionsMutex);
        for (const auto &[pid, s] : gSimWebSessions) {
            if (s && !s->stopRequested.load(std::memory_order_acquire)) {
                sessions.push_back(s);
            }
        }
    }
    for (GuestSessionState *session : sessions) {
        auto &bridge = session->webViewBridge;
        std::lock_guard<std::mutex> lock(bridge.mutex);
        if (bridge.views.find(event.webViewId) != bridge.views.end()) {
            if (bridge.guestEvents.size() >= 256) return false;
            bridge.guestEvents.push_back(std::move(event));
            return true;
        }
    }
    return false;
}

} // namespace hm::probe
#else
namespace hm::probe {
void EnsureWebKitBridgeInstalled(GuestSceneCalls &) {}
void SyncWebViewGeometries(GuestSessionState &, GuestSceneCalls &, void *) {}
bool DispatchWebViewEvents(GuestSessionState &, GuestSceneCalls &) { return false; }
std::string PollSessionWebViewsJson(GuestSessionState &) { return {}; }
bool EnqueueSessionWebViewEvent(GuestSessionState &, WebViewHostEvent) { return false; }
std::string PollSimulatorWebViewsJson() { return {}; }
bool EnqueueSimulatorWebViewEvent(WebViewHostEvent) { return false; }
void UnregisterSimulatorWebViewSession(GuestSessionState *) {}
} // namespace hm::probe
#endif
