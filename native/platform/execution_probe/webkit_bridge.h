#pragma once

#include <cstdint>
#include <deque>
#include <mutex>
#include <string>
#include <unordered_map>
#include <vector>

namespace hm::probe {

struct GuestSessionState;
struct GuestSceneCalls;

struct WebViewCommand {
    uint32_t webViewId = 0;
    uint32_t evalId = 0;
    std::string op;     // loadHtml, loadUrl, evalJs, reload, goBack, goForward, stopLoading, setHandlers, destroy
    std::string arg1;   // html / url / script / comma-separated handler names
    std::string arg2;   // baseUrl
};

struct WebViewHostEvent {
    std::string type;   // didStart, didFinish, didFail, titleChanged, evalResult, scriptMessage
    uint32_t webViewId = 0;
    uint32_t evalId = 0;
    std::string arg1;   // url / resultJson / handlerName / errorMsg
    std::string arg2;   // title / bodyJson / errorCode
    std::string arg3;   // extra
    uint32_t flags = 0; // bit0=ok, bit1=canGoBack, bit2=canGoForward
};

struct WebViewHandlerEntry {
    void *handler = nullptr; // guest-retained WKScriptMessageHandler
    void *nameObj = nullptr; // guest-retained original NSString * passed to addScriptMessageHandler:name:
};

struct WebViewRecord {
    uint32_t id = 0;
    void *guestWebView = nullptr;
    void *userContentController = nullptr;
    double x = 0.0;
    double y = 0.0;
    double width = 0.0;
    double height = 0.0;
    bool visible = false;
    bool isLoading = false;
    bool canGoBack = false;
    bool canGoForward = false;
    std::string url;
    std::string title;
    std::vector<std::string> handlerNames;
    std::unordered_map<std::string, WebViewHandlerEntry> handlers;
    std::vector<std::string> userScripts;
    std::vector<std::string> customSchemes;
};

struct WebViewBridgeState {
    std::mutex mutex;
    uint32_t nextViewId = 1;
    uint32_t nextEvalId = 1;
    std::unordered_map<uint32_t, WebViewRecord> views;
    std::unordered_map<void *, uint32_t> viewIdByGuest;
    // Handlers & scripts registered on a WKUserContentController before initWithFrame:configuration:
    std::unordered_map<void *, std::unordered_map<std::string, WebViewHandlerEntry>> handlersByController;
    std::unordered_map<void *, std::vector<std::string>> scriptsByController;
    // Custom URL schemes registered on a WKWebViewConfiguration before initWithFrame:configuration:
    std::unordered_map<void *, std::vector<std::string>> schemesByConfig;
    std::unordered_map<uint32_t, void *> pendingEvalBlocks; // copied ObjC blocks
    std::deque<WebViewCommand> hostCommands;
    std::deque<WebViewHostEvent> guestEvents;
};

void EnsureWebKitBridgeInstalled(GuestSceneCalls &calls);
void SyncWebViewGeometries(GuestSessionState &session, GuestSceneCalls &calls, void *window);
bool DispatchWebViewEvents(GuestSessionState &session, GuestSceneCalls &calls);
std::string PollSessionWebViewsJson(GuestSessionState &session);
bool EnqueueSessionWebViewEvent(GuestSessionState &session, WebViewHostEvent event);
std::string PollSimulatorWebViewsJson();
bool EnqueueSimulatorWebViewEvent(WebViewHostEvent event);
void UnregisterSimulatorWebViewSession(GuestSessionState *session);

} // namespace hm::probe
