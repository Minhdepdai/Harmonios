#pragma once
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <mutex>
#include <memory>
#include <deque>
#include <vector>
#include <pthread.h>
struct HmCacheImage;
struct HmProcess;
namespace hm::graphics { struct RendererSessionState; struct GuestSurfaceState; }
namespace hm::probe {
struct GuestWorkers;
struct GuestTouchEvent { int32_t type; double x, y; uint64_t timestampNs; };
struct XpcServiceNameAudit {
    char name[256] {};
    uint8_t request[512] {}, vectors[48] {};
    size_t capturedSize = 0, fullSize = 0;
    uint32_t destination = 0, calls = 0;
    uint64_t arguments[8] {};
    uint64_t result = 0;
    bool inspector = false;
    bool dispatched = false;
};
// Guest-owned shared state, distinct from each host thread's trap/TLS evidence.
// Its owner must join all workers and detach UI callbacks before destruction.
struct GuestSessionState {
    GuestSessionState();
    ~GuestSessionState();
    GuestSessionState(const GuestSessionState &) = delete;
    GuestSessionState &operator=(const GuestSessionState &) = delete;
    std::unique_ptr<hm::graphics::RendererSessionState> renderer;
    std::unique_ptr<hm::graphics::GuestSurfaceState> surface;
    const HmCacheImage * g_activeGuest {nullptr};
    uintptr_t g_guestBegin {0};
    uintptr_t g_guestEnd {0};
    HmProcess * g_activeProcess {nullptr};
    std::atomic<uint64_t> swiftVwtAddressBridges {0};
    std::atomic<uint64_t> guestConsoleMirrors {0};
    std::atomic<uint64_t> probeConsoleMirrors {0};
    std::atomic<uint64_t> g_establishedWindow {0};
    std::atomic<uint64_t> appCodeTrapCount {0};
    std::atomic<uint64_t> appCodeWitnessPc {0};
    std::atomic<uint64_t> entryWitnessTrapCount {0};
    std::atomic<bool> guestSurfaceGeometryChanged {0};
    std::atomic<bool> g_guestTouchPending {0};
    std::atomic<bool> sceneEventSourceReady {false};
    bool sceneEventInstallAttempted = false, sceneEventDispatching = false;
    std::atomic<bool> sceneFrameObserverReady {false}, sceneNeedsFrame {false};
    void *sceneFrameObserver = nullptr;
    uint64_t sceneLastTimerDelivery = 0;
    bool scenePainting = false;
    std::vector<uint8_t> sceneFramePixels;
    std::atomic<uint64_t> scenePaints {0}, scenePaintFailures {0}, sceneLayerAudits {0};
    void *sceneEventPortObject = nullptr, *sceneEventSource = nullptr;
    std::atomic<uint64_t> sceneEventCallbacks {0}, sceneEventWrongOwner {0};
    std::atomic<bool> appCodeExecuted {0};
    std::atomic<bool> applicationEstablished {0};
    std::atomic<bool> caRendererProbeAttempted {0};
    std::atomic<bool> g_swiftUIRedLayerReady {0};
    std::atomic<double> g_safeTop {0};
    std::atomic<double> g_safeLeft {0};
    std::atomic<double> g_safeBottom {0};
    std::atomic<double> g_safeRight {0};
    std::atomic<double> hostSurfacePixelRatio {1};
    uint64_t g_rsBootstrapSlot {0};
    uint64_t g_rsTaskPortSlot {0};
    uint64_t g_rsEarlyByte {0};
    uint64_t g_rsEarlyGlobal {0};
    uint64_t g_rs3544 {0};
    uint64_t g_rsBssFlag {0};
    uint64_t g_rsLookUpFn {0};
    uint64_t g_libxpcPage {0};
    uint64_t g_libxpcInnerSend {0};
    std::atomic<uint64_t> rootTid {0},sampleCount {0},samplePc {0},sampleLr {0},sampleSp {0},sampleFp {0},sampleMask {0};
    std::atomic<uint64_t> sampleFrames[16] {};
    std::atomic<unsigned> sampleFrameCount {0};
    std::atomic<uint64_t> sampleSequence {0};
    std::atomic<uint64_t> lastFaultLoaded {0};
    std::atomic<const char *> lastPagerError {""};
    std::atomic<uint64_t> signalCount {0},lastSignalPc {0},lastSignalLr {0},lastSignalAddress {0},lastSignalNumber {0};
    std::atomic<GuestWorkers *> g_activeWorkers {nullptr};
    XpcServiceNameAudit xpcServiceNames[32] {};
    size_t xpcServiceNameCount=0, xpcServiceNameDropped=0;
    uint64_t logicalPid=0;
    uint32_t diagnosticTimeoutSeconds=180;
    std::atomic<bool> stopRequested {false};
    std::mutex executionMutex;
    pthread_mutex_t guestGate = PTHREAD_MUTEX_INITIALIZER;
    std::mutex guestTouchMutex;
    std::deque<GuestTouchEvent> guestTouchQueue;
    bool renderServerAttempted=false;
    unsigned renderServerEnsureCalls=0;
    uint64_t renderWatchTraps=0;
    uint32_t renderLastToken=0;
    bool renderWatchInit=false,renderWatchArmed=false,renderLoggedBootstrap=false,renderLoggedTask=false;
    void *persistentTouch=nullptr;
    void *(*g_orig_systemFontOfSize)(void *,void *,double)=nullptr;
    void *(*g_orig_systemFontOfSizeWeight)(void *,void *,double,double)=nullptr;
    void *(*g_orig_preferredLanguages)(void *,void *)=nullptr;
    void *(*g_orig_preferredLanguagesForCurrentUser)(void *,void *,bool)=nullptr;
    bool fontsRegistered=false;
    uint64_t previousExceptionPreprocessor=0;
    bool exceptionObserverInstalled=false;
    std::atomic<uint64_t> appleHidDeliveryManager {0};
    bool appleHidSetupFaulted=false,bksDeliveryProbeFaulted=false;
    bool fbsMethodsDumped=false,sceneConnectionMethodsDumped=false;
    bool hostingMethodsDumped=false,symbolClassesDumped=false,bitmapFormatProbeDone=false;

};
GuestSessionState &CurrentSession() noexcept;
// Legacy callers without a session retain the previous single-App behavior.
GuestSessionState &LegacySession() noexcept;
// Switch scopes with no execution gate held, or select the same session.
// Signal reads use already initialized TLS and perform no host allocation.
class GuestSessionScope {
public:
    explicit GuestSessionScope(GuestSessionState &session) noexcept;
    ~GuestSessionScope();
    GuestSessionScope(const GuestSessionScope &)=delete;
    GuestSessionScope &operator=(const GuestSessionScope &)=delete;
private:
    GuestSessionState *previous_;
};
void SetSessionProcess(HmProcess *process);
bool DispatchSessionTouch(GuestSessionState &,int32_t type,double x,double y);
void CancelGuestSession(GuestSessionState &);
extern thread_local bool guestGateHeld;
extern "C" void GuestWaitLeave();
extern "C" void GuestWaitEnter();
} // namespace hm::probe
