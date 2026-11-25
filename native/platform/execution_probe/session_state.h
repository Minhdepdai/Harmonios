#pragma once
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <condition_variable>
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
    // Set when the design-compatibility Info.plist patch ran: UIKit then
    // never builds Liquid Glass layers, so per-layer filter stripping in
    // the render walk is dead work and is skipped.
    std::atomic<bool> designCompatActive {false};
    // Walk diagnostics for the dirty-rect decision (rate-limited logging).
    std::atomic<uint32_t> walkVisited {0};
    // Cumulative main-thread walk time, in microseconds. Summed across frames
    // because the per-frame log line is rate limited.
    std::atomic<uint64_t> walkMicroseconds {0};
    // Rust queue hand-off cost, and the render/present split, to tell a slower
    // render from a longer wait.
    std::atomic<uint64_t> rentUs {0}, rentN {0}, offerUs {0}, offerN {0};
    std::atomic<uint64_t> renderSegUs {0}, presentSegUs {0}, segN {0};
    std::atomic<uint64_t> paintSpanUs {0}, paintSpanN {0};
    std::atomic<uint64_t> syncRenderUs {0}, syncRenderN {0};
    std::atomic<uint64_t> walkPaintCount {0};
    // Layers and messages per paint: the walk's cost is messages times their
    // price, so both sides of that product need measuring.
    std::atomic<uint64_t> walkLayersTotal {0};
    // Time in the walk that is not a guest message: the frame-diff map under
    // its mutex, and the layout/display update calls.
    std::atomic<uint64_t> msgGlassUs {0};
    std::atomic<uint64_t> walkMessagesTotal {0};
    std::atomic<uint32_t> walkPresentation {0};
    std::atomic<uint32_t> walkMoved {0};
    std::atomic<uint32_t> walkRasterized {0};
    // Dirty-region decision telemetry: rects collected/merged, their pixel
    // area, and the verdict (0 none, 1 too large, 2 region render).
    std::atomic<uint32_t> dirtyRectsCollected {0};
    std::atomic<uint32_t> dirtyRectsMerged {0};
    std::atomic<uint64_t> dirtyAreaPixels {0};
    std::atomic<int> dirtyVerdict {0};
    std::atomic<uint64_t> sceneIdleSkips {0};
    // Set on the guest main thread when a runloop wake times out (mach_msg
    // with a deadline returning timed-out): the moment NSTimer callbacks
    // become due. The scene event hook arms a short countdown from it.
    std::atomic<bool> sceneRunloopWake {false};
    std::atomic<uint32_t> sceneRunloopWakeCountdown {0};
    std::atomic<uint64_t> sceneDisplayDriverPosts {0};
    std::atomic<uint32_t> sceneIdleDirtyStreak {0};
    std::atomic<uint64_t> sceneCountdownCutEarly {0};
    // True when the previous refresh ended with at least one dirty rect.
    // With no touch, no post-tap countdown, no geometry change and no
    // external frame request, a false value means nothing has asked for a
    // repaint since, so the whole walk can be skipped (it costs 20-34ms).
    std::atomic<bool> sceneLastWalkHadDirty {true};
    std::atomic<uint64_t> sceneWalkSkips {0};
    std::atomic<bool> sceneEventSourceReady {false};
    bool sceneEventInstallAttempted = false, sceneEventDispatching = false;
    bool sceneEventDeferred = false;
    std::atomic<bool> sceneFrameObserverReady {false}, sceneNeedsFrame {false};
    // A completed guest tap can change SwiftUI state without the hosting view
    // ever being told to lay out; consume this once on the next refresh.
    std::atomic<bool> guestTapCompleted {false};
    void *sceneFrameObserver = nullptr;
    uint64_t sceneLastTimerDelivery = 0;
    bool scenePainting = false;
    std::vector<uint8_t> sceneFramePixels;
    // Asynchronous present: the worker thread owns the memcpy into the
    // HarmonyOS graphic buffer and FlushBuffer (5-90ms when the compositor
    // stalls). The guest main thread hands over a full frame and returns;
    // depth is one frame (newest wins) so no backlog builds up.
    struct PresentSlot {
        std::mutex mutex;
        std::condition_variable ready;
        std::vector<uint8_t> buffer;
        uint32_t width = 0, height = 0;
        bool pending = false, stop = false, started = false;
        // Deferred-readback mode: the worker receives a retained texture
        // and does getBytes + present itself. textureBusy guards the single
        // CARenderer target texture against being re-rendered while the
        // worker still reads it.
        void *texture = nullptr;
        std::atomic<bool> textureBusy {false};
        // Double-buffer the deferred path: one texture may still be read
        // back while the main thread renders the next frame into the other
        // CARenderer target. depth counts textures handed over but not yet
        // released; inFlight counts renders whose readback is not done.
        std::atomic<unsigned> inFlight {0};
        // Full render job: the worker owns beginFrame/render/endFrame (under
        // a CATransaction lock) plus readback and present, so the guest main
        // thread only walks the tree and commits the transaction.
        void *renderLayer = nullptr;   // retained root layer
        uint32_t renderWidth = 0, renderHeight = 0;
        double renderLogicalWidth = 0, renderLogicalHeight = 0;
        bool renderJob = false;
        std::atomic<uint64_t> renderJobs {0};
        pthread_t thread {};
        std::atomic<uint64_t> submitted {0};
        std::atomic<uint64_t> completed {0};
        std::atomic<uint64_t> dropped {0};
        std::atomic<uint64_t> failures {0};
    };
    PresentSlot presentSlot;
    // The frame hand-off lives in Rust (runtime/src/present_queue.rs): one slot
    // with a guard, renting buffers so a frame moves instead of being copied.
    void *presentQueue {nullptr};
    // One Rust walk per session: it holds per-layer records keyed by layer
    // pointer, and two guests share an address space, so a single global walk
    // mixed their trees and faulted the second guest.
    void *walkHandle {nullptr};
    // Per-session caches that used to be process-wide statics. They key on layer
    // pointers, and two guests share an address space, so one guest's entries
    // were hit by the other - the two trees collided and the second guest
    // faulted within a minute. Owned by the session and destroyed with it.
    void *renderCache {nullptr};
    std::atomic<uint64_t> scenePaints {0}, scenePaintFailures {0}, sceneLayerAudits {0};
    void *sceneEventPortObject = nullptr, *sceneEventSource = nullptr;
    // The connected UIKit scene owns this FBS scene. Access only on the guest root.
    void *sceneVisibilityTarget = nullptr;
    bool scenePublishedVisible = false;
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
    // Cumulative pager-fault accounting for the guest SIGSEGV/SIGBUS data
    // path. The per-thread ProbeSignal entry log caps at 50, so during a
    // trap storm these counters are the only durable record of the fault
    // stream. Fault addresses are stored as guest-base-relative offsets in
    // a small distinct-value table so the storm's read targets can be
    // classified offline against the cache image map (dyld fixup chains
    // vs elsewhere) without hardcoding image bounds in the signal path.
    std::atomic<uint64_t> dataFaultRequests {0}, dataFaultLoaded {0}, dataFaultFailed {0};
    std::atomic<uint64_t> dataFaultAddressOffsets[16] {};
    std::atomic<uint64_t> dataFaultAddressHits[16] {};
    std::atomic<unsigned> dataFaultAddressCount {0};
    std::atomic<uint64_t> dataFaultAddressOverflow {0}, lastFaultAddressOffset {0};
    // Boot faults thousands of distinct pages once each, filling the table
    // before any interaction. Arm it at first touch so the table describes
    // the touch-triggered phase (the storm) only.
    std::atomic<bool> dataFaultTableArmed {false};
    // Trap-site offsets for the touch-triggered phase, cleared together with
    // the fault table at first touch. Distinct storm sites otherwise hide
    // behind boot traffic and the per-thread entry log cap.
    std::atomic<uint64_t> trapSiteOffsets[64] {};
    std::atomic<uint64_t> trapSiteHits[64] {};
    std::atomic<unsigned> trapSiteCount {0};
    // TLS fast-path accounting: traps handled without the gate guard and
    // trace record. Also drives the rate-limited drain-caller stack scan.
    std::atomic<uint64_t> tlsFastTraps {0};
    // Display-query probe: one-shot guard (QuartzCore CASGetDisplays).
    bool displayQueryProbeAttempted = false;
    uint64_t velocitySampleOriginal = 0;
    bool sceneUpdateProbeAttempted = false;
    uint64_t sceneUpdatePhaseHits[3] {};
    unsigned sceneUpdatePaintCountdown = 0;
    bool sceneUpdatePaintedAfterInput = false;
#ifdef HM_CA_HOLD_EVENT_PROBE
    void *sceneHoldFrameTouch = nullptr;
#endif
    std::atomic<uint64_t> velocitySampleCount {0};
    std::atomic<uint64_t> signalCount {0},lastSignalPc {0},lastSignalLr {0},lastSignalAddress {0},lastSignalNumber {0};
    // pc minus the app-image base, for symbolising against the IPA.
    std::atomic<uint64_t> lastSignalTargetOffset {~0ULL};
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
    std::atomic<uint64_t> appleHidObserverServer {0};
    std::atomic<uint64_t> appleHidManagerServer {0};
    std::atomic<uint64_t> appleHidOriginalEndpointImp {0};
    std::atomic<uint64_t> appleHidObserverProvider {0};
    std::atomic<uint64_t> appleHidDomainRegistration {0};
    std::atomic<uint64_t> appleHidDomainActivation {0};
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
// Makes the calling thread able to run guest code safely.
//
// The signal handlers refuse to touch guest state unless this thread has a
// recovery point (`activeProbe`) and agrees on which image the guest is
// (`activeGuest`, `activeApp`, `activeProcess`). Only the guest main thread
// ever set those, so any other thread that called guest Objective-C - the
// presenter worker rendering the layer tree, for instance - faulted the whole
// process instead of failing one frame.
//
// Construct one of these around guest work on a non-guest thread. It installs
// every thread-local the handlers need and a sigsetjmp recovery point, and a
// fault inside the scope unwinds to Faulted() instead of killing the process.
class GuestExecutionScope {
public:
    explicit GuestExecutionScope(GuestSessionState &session) noexcept;
    ~GuestExecutionScope();
    GuestExecutionScope(const GuestExecutionScope &)=delete;
    GuestExecutionScope &operator=(const GuestExecutionScope &)=delete;

    /// True when the guest faulted inside this scope; the caller should fail
    /// the work item and carry on.
    bool Faulted() const noexcept { return faulted_; }
    /// Clears the fault so the scope can be reused for the next work item.
    void Reset() noexcept { faulted_ = false; }

private:
    GuestSessionState *previousSession_;
    void *jump_;
    void *previousProbe_;
    const void *previousGuest_;
    const void *previousApp_;
    HmProcess *previousProcess_;
    uintptr_t previousBegin_, previousEnd_;
    bool faulted_;
};

void SetSessionProcess(HmProcess *process);
bool DispatchSessionTouch(GuestSessionState &,int32_t type,double x,double y);
void CancelGuestSession(GuestSessionState &);
extern thread_local bool guestGateHeld;
extern "C" void GuestWaitLeave();
extern "C" void GuestWaitEnter();
} // namespace hm::probe
