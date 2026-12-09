#include "audio_kit.h"

#include <dlfcn.h>
#include <mutex>
#include <unordered_map>
#if defined(__OHOS__)
#include <ohaudio/native_audio_session_manager.h>
#endif

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {

struct OhAudioBackend {
    std::once_flag initOnce;
    using GetAudioSessionMgrFn = int32_t (*)(void **mgr);
    using ActivateAudioSessionFn = int32_t (*)(void *mgr, const void *strategy);
    using DeactivateAudioSessionFn = int32_t (*)(void *mgr);
    using AudioBuilderCreateFn = int32_t (*)(void **builder, int32_t type);
    using AudioBuilderDestroyFn = int32_t (*)(void *builder);
    using AudioBuilderSetIntFn = int32_t (*)(void *builder, int32_t value);
    using AudioBuilderGenRendererFn = int32_t (*)(void *builder, void **renderer);
    using AudioRendererCtrlFn = int32_t (*)(void *renderer);

    GetAudioSessionMgrFn getAudioSessionMgr = nullptr;
    ActivateAudioSessionFn activateAudioSession = nullptr;
    DeactivateAudioSessionFn deactivateAudioSession = nullptr;
    AudioBuilderCreateFn audioBuilderCreate = nullptr;
    AudioBuilderDestroyFn audioBuilderDestroy = nullptr;
    AudioBuilderSetIntFn audioBuilderSetRate = nullptr;
    AudioBuilderSetIntFn audioBuilderSetChannels = nullptr;
    AudioBuilderSetIntFn audioBuilderSetFormat = nullptr;
    AudioBuilderGenRendererFn audioBuilderGenRenderer = nullptr;
    AudioRendererCtrlFn audioRendererStart = nullptr;
    AudioRendererCtrlFn audioRendererStop = nullptr;
    AudioRendererCtrlFn audioRendererPause = nullptr;
    AudioRendererCtrlFn audioRendererRelease = nullptr;
    void *audioSessionMgr = nullptr;

    void EnsureLoaded()
    {
        std::call_once(initOnce, [this]() {
            if (void *h = dlopen("libohaudio.so", RTLD_LAZY | RTLD_LOCAL)) {
                getAudioSessionMgr = reinterpret_cast<GetAudioSessionMgrFn>(
                    dlsym(h, "OH_AudioManager_GetAudioSessionManager"));
                activateAudioSession = reinterpret_cast<ActivateAudioSessionFn>(
                    dlsym(h, "OH_AudioSessionManager_ActivateAudioSession"));
                deactivateAudioSession = reinterpret_cast<DeactivateAudioSessionFn>(
                    dlsym(h, "OH_AudioSessionManager_DeactivateAudioSession"));
                audioBuilderCreate = reinterpret_cast<AudioBuilderCreateFn>(
                    dlsym(h, "OH_AudioStreamBuilder_Create"));
                audioBuilderDestroy = reinterpret_cast<AudioBuilderDestroyFn>(
                    dlsym(h, "OH_AudioStreamBuilder_Destroy"));
                audioBuilderSetRate = reinterpret_cast<AudioBuilderSetIntFn>(
                    dlsym(h, "OH_AudioStreamBuilder_SetSamplingRate"));
                audioBuilderSetChannels = reinterpret_cast<AudioBuilderSetIntFn>(
                    dlsym(h, "OH_AudioStreamBuilder_SetChannelCount"));
                audioBuilderSetFormat = reinterpret_cast<AudioBuilderSetIntFn>(
                    dlsym(h, "OH_AudioStreamBuilder_SetSampleFormat"));
                audioBuilderGenRenderer = reinterpret_cast<AudioBuilderGenRendererFn>(
                    dlsym(h, "OH_AudioStreamBuilder_GenerateRenderer"));
                audioRendererStart = reinterpret_cast<AudioRendererCtrlFn>(
                    dlsym(h, "OH_AudioRenderer_Start"));
                audioRendererStop = reinterpret_cast<AudioRendererCtrlFn>(
                    dlsym(h, "OH_AudioRenderer_Stop"));
                audioRendererPause = reinterpret_cast<AudioRendererCtrlFn>(
                    dlsym(h, "OH_AudioRenderer_Pause"));
                audioRendererRelease = reinterpret_cast<AudioRendererCtrlFn>(
                    dlsym(h, "OH_AudioRenderer_Release"));
            }
        });
    }

    bool SetAudioSessionActive(bool active)
    {
        EnsureLoaded();
        if (!getAudioSessionMgr || !activateAudioSession || !deactivateAudioSession) return true;
        if (!audioSessionMgr) {
            void *mgr = nullptr;
            if (getAudioSessionMgr(&mgr) == 0 && mgr) audioSessionMgr = mgr;
        }
        if (!audioSessionMgr) return true;
#if defined(__OHOS__)
        static bool sessionActivated = false;
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosAudio",
            "SetAudioSessionActive active=%{public}d was=%{public}d", active ? 1 : 0, sessionActivated ? 1 : 0);
        if (active) {
            if (!sessionActivated) {
                OH_AudioSession_Strategy strategy {};
                strategy.concurrencyMode = CONCURRENCY_MIX_WITH_OTHERS;
                activateAudioSession(audioSessionMgr, &strategy);
                sessionActivated = true;
            }
        } else if (sessionActivated) {
            deactivateAudioSession(audioSessionMgr);
            sessionActivated = false;
        }
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosAudio",
            "SetAudioSessionActive done active=%{public}d", active ? 1 : 0);
#else
        (void)active;
#endif
        return true;
    }
};

OhAudioBackend &AudioBackend()
{
    static OhAudioBackend b;
    return b;
}

bool gSessionInstalled = false;
bool gEngineInstalled = false;


bool HookAudioSessionSetActive(void *, void *, bool active, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return AudioBackend().SetAudioSessionActive(active);
}

bool HookAudioSessionSetActiveOpts(void *, void *, bool active, uint64_t, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return AudioBackend().SetAudioSessionActive(active);
}

bool HookAudioSessionSetCategory1(void *, void *, void *, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return true;
}

bool HookAudioSessionSetCategory2(void *, void *, void *, uint64_t, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return true;
}

bool HookAudioSessionSetCategory3(void *, void *, void *, void *, uint64_t, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return true;
}

bool HookAudioSessionSetCategory4(void *, void *, void *, void *, uint64_t, uint64_t, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return true;
}

bool HookAudioSessionSetMode(void *, void *, void *, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return true;
}

bool HookAudioSessionOverridePort(void *, void *, uint64_t, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return true;
}

bool HookAudioSessionSetDoubleErr(void *, void *, double, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return true;
}

bool HookAudioSessionSetIntErr(void *, void *, int64_t, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return true;
}

bool HookAudioSessionSetBoolErr(void *, void *, bool, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return true;
}

void *HookAudioSessionCategory(void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    return Utf8ToGuestString(calls, "AVAudioSessionCategoryPlayback");
}

void *HookAudioSessionMode(void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    return Utf8ToGuestString(calls, "AVAudioSessionModeDefault");
}

float HookAudioSessionVolume(void *, void *)
{
    GuestX18Guard guard;
    return 1.0f;
}

double HookAudioSessionSampleRate(void *, void *)
{
    GuestX18Guard guard;
    return 48000.0;
}

double HookAudioSessionBufferDuration(void *, void *)
{
    GuestX18Guard guard;
    return 0.005;
}

int64_t HookAudioSessionChannels(void *, void *)
{
    GuestX18Guard guard;
    return 2;
}

int64_t HookAudioSessionZeroInt(void *, void *)
{
    GuestX18Guard guard;
    return 0;
}

bool HookAudioSessionFalse(void *, void *)
{
    GuestX18Guard guard;
    return false;
}

void *HookAudioSessionEmptyArray(void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    return CreateGuestEmptyArray(calls);
}

void HookAudioSessionRequestPerm(void *, void *, void *block)
{
    GuestX18Guard guard;
    if (block) {
        using PermBlock = void (*)(void *, bool);
        struct BlockLit { void *isa; int32_t flags; int32_t reserved; void *invoke; };
        auto *lit = reinterpret_cast<BlockLit *>(block);
        if (lit && lit->invoke) {
            reinterpret_cast<PermBlock>(hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke)))(block, false);
        }
    }
}

uint64_t gStubAudioCacheBase = 0;
void *gStubAudioSession = nullptr;
void *gStubAudioRoute = nullptr;

bool HookAudioSessionIsKindOfClass(void *, void *, void *cls)
{
    GuestX18Guard guard;
    if (!cls) return false;
    GuestSceneCalls calls;
    void *avCls = calls.getClass("AVAudioSession");
    void *nsCls = calls.getClass("NSObject");
    return cls == avCls || cls == nsCls;
}

void *HookAudioRouteEmptyArray(void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    return CreateGuestEmptyArray(calls);
}

void *EnsureStubAudioRoute(GuestSceneCalls &calls)
{
    const uint64_t base = CurrentSession().g_guestBegin;
    if (gStubAudioCacheBase == base && gStubAudioRoute) return gStubAudioRoute;
    void *cls = calls.getClass("HMStubAudioSessionRoute");
    if (!cls) {
        using AllocClsFn = void *(*)(void *, const char *, size_t);
        using AddMethodFn = bool (*)(void *, void *, void *, const char *);
        using RegClsFn = void (*)(void *);
        const auto allocCls = reinterpret_cast<AllocClsFn>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
        const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
        const auto regCls = reinterpret_cast<RegClsFn>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
        if (!allocCls || !addMethod || !regCls) return nullptr;
        cls = allocCls(calls.getClass("NSObject"), "HMStubAudioSessionRoute", 0);
        if (!cls) return nullptr;
        addMethod(cls, calls.selector("inputs"), reinterpret_cast<void *>(&HookAudioRouteEmptyArray), "@@:");
        addMethod(cls, calls.selector("outputs"), reinterpret_cast<void *>(&HookAudioRouteEmptyArray), "@@:");
        regCls(cls);
    }
    void *obj = calls.callObject(calls.callObject(cls, "alloc"), "init");
    if (obj) calls.callObject(obj, "retain");
    gStubAudioRoute = obj;
    return obj;
}

void *HookAudioSessionCurrentRoute(void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    return EnsureStubAudioRoute(calls);
}

void *HookAudioSessionSharedInstance(void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    const uint64_t base = CurrentSession().g_guestBegin;
    if (gStubAudioCacheBase == base && gStubAudioSession) return gStubAudioSession;
    if (gStubAudioCacheBase != base) {
        gStubAudioSession = nullptr;
        gStubAudioRoute = nullptr;
        gStubAudioCacheBase = base;
    }
    EnsureStubAudioRoute(calls);
    void *cls = calls.getClass("HMStubAudioSession");
    if (!cls) {
        using AllocClsFn = void *(*)(void *, const char *, size_t);
        using AddMethodFn = bool (*)(void *, void *, void *, const char *);
        using RegClsFn = void (*)(void *);
        const auto allocCls = reinterpret_cast<AllocClsFn>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
        const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
        const auto regCls = reinterpret_cast<RegClsFn>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
        if (!allocCls || !addMethod || !regCls) return nullptr;
        cls = allocCls(calls.getClass("NSObject"), "HMStubAudioSession", 0);
        if (!cls) return nullptr;
        addMethod(cls, calls.selector("isKindOfClass:"), reinterpret_cast<void *>(&HookAudioSessionIsKindOfClass), "B@:#");
        addMethod(cls, calls.selector("setActive:error:"), reinterpret_cast<void *>(&HookAudioSessionSetActive), "B@:B^@");
        addMethod(cls, calls.selector("setActive:withOptions:error:"), reinterpret_cast<void *>(&HookAudioSessionSetActiveOpts), "B@:BQ^@");
        addMethod(cls, calls.selector("setCategory:error:"), reinterpret_cast<void *>(&HookAudioSessionSetCategory1), "B@:@^@");
        addMethod(cls, calls.selector("setCategory:withOptions:error:"), reinterpret_cast<void *>(&HookAudioSessionSetCategory2), "B@:@Q^@");
        addMethod(cls, calls.selector("setCategory:mode:options:error:"), reinterpret_cast<void *>(&HookAudioSessionSetCategory3), "B@:@@Q^@");
        addMethod(cls, calls.selector("setCategory:mode:routeSharingPolicy:options:error:"), reinterpret_cast<void *>(&HookAudioSessionSetCategory4), "B@:@@QQ^@");
        addMethod(cls, calls.selector("setMode:error:"), reinterpret_cast<void *>(&HookAudioSessionSetMode), "B@:@^@");
        addMethod(cls, calls.selector("overrideOutputAudioPort:error:"), reinterpret_cast<void *>(&HookAudioSessionOverridePort), "B@:Q^@");
        addMethod(cls, calls.selector("setPreferredSampleRate:error:"), reinterpret_cast<void *>(&HookAudioSessionSetDoubleErr), "B@:d^@");
        addMethod(cls, calls.selector("setPreferredIOBufferDuration:error:"), reinterpret_cast<void *>(&HookAudioSessionSetDoubleErr), "B@:d^@");
        addMethod(cls, calls.selector("setPreferredOutputNumberOfChannels:error:"), reinterpret_cast<void *>(&HookAudioSessionSetIntErr), "B@:q^@");
        addMethod(cls, calls.selector("setPreferredInputNumberOfChannels:error:"), reinterpret_cast<void *>(&HookAudioSessionSetIntErr), "B@:q^@");
        addMethod(cls, calls.selector("setAllowHapticsAndSystemSoundsDuringRecording:error:"), reinterpret_cast<void *>(&HookAudioSessionSetBoolErr), "B@:B^@");
        addMethod(cls, calls.selector("setPrefersNoInterruptionsFromSystemAlerts:error:"), reinterpret_cast<void *>(&HookAudioSessionSetBoolErr), "B@:B^@");
        addMethod(cls, calls.selector("category"), reinterpret_cast<void *>(&HookAudioSessionCategory), "@@:");
        addMethod(cls, calls.selector("mode"), reinterpret_cast<void *>(&HookAudioSessionMode), "@@:");
        addMethod(cls, calls.selector("categoryOptions"), reinterpret_cast<void *>(&HookAudioSessionZeroInt), "Q@:");
        addMethod(cls, calls.selector("routeSharingPolicy"), reinterpret_cast<void *>(&HookAudioSessionZeroInt), "Q@:");
        addMethod(cls, calls.selector("recordPermission"), reinterpret_cast<void *>(&HookAudioSessionZeroInt), "Q@:");
        addMethod(cls, calls.selector("outputVolume"), reinterpret_cast<void *>(&HookAudioSessionVolume), "f@:");
        addMethod(cls, calls.selector("sampleRate"), reinterpret_cast<void *>(&HookAudioSessionSampleRate), "d@:");
        addMethod(cls, calls.selector("preferredSampleRate"), reinterpret_cast<void *>(&HookAudioSessionSampleRate), "d@:");
        addMethod(cls, calls.selector("IOBufferDuration"), reinterpret_cast<void *>(&HookAudioSessionBufferDuration), "d@:");
        addMethod(cls, calls.selector("preferredIOBufferDuration"), reinterpret_cast<void *>(&HookAudioSessionBufferDuration), "d@:");
        addMethod(cls, calls.selector("outputLatency"), reinterpret_cast<void *>(&HookAudioSessionBufferDuration), "d@:");
        addMethod(cls, calls.selector("inputLatency"), reinterpret_cast<void *>(&HookAudioSessionBufferDuration), "d@:");
        addMethod(cls, calls.selector("outputNumberOfChannels"), reinterpret_cast<void *>(&HookAudioSessionChannels), "q@:");
        addMethod(cls, calls.selector("maximumOutputNumberOfChannels"), reinterpret_cast<void *>(&HookAudioSessionChannels), "q@:");
        addMethod(cls, calls.selector("preferredOutputNumberOfChannels"), reinterpret_cast<void *>(&HookAudioSessionChannels), "q@:");
        addMethod(cls, calls.selector("inputNumberOfChannels"), reinterpret_cast<void *>(&HookAudioSessionZeroInt), "q@:");
        addMethod(cls, calls.selector("maximumInputNumberOfChannels"), reinterpret_cast<void *>(&HookAudioSessionZeroInt), "q@:");
        addMethod(cls, calls.selector("isOtherAudioPlaying"), reinterpret_cast<void *>(&HookAudioSessionFalse), "B@:");
        addMethod(cls, calls.selector("secondaryAudioShouldBeSilencedHint"), reinterpret_cast<void *>(&HookAudioSessionFalse), "B@:");
        addMethod(cls, calls.selector("isInputAvailable"), reinterpret_cast<void *>(&HookAudioSessionFalse), "B@:");
        addMethod(cls, calls.selector("availableCategories"), reinterpret_cast<void *>(&HookAudioSessionEmptyArray), "@@:");
        addMethod(cls, calls.selector("availableModes"), reinterpret_cast<void *>(&HookAudioSessionEmptyArray), "@@:");
        addMethod(cls, calls.selector("availableInputs"), reinterpret_cast<void *>(&HookAudioSessionEmptyArray), "@@:");
        addMethod(cls, calls.selector("currentRoute"), reinterpret_cast<void *>(&HookAudioSessionCurrentRoute), "@@:");
        addMethod(cls, calls.selector("requestRecordPermission:"), reinterpret_cast<void *>(&HookAudioSessionRequestPerm), "v@:@?");
        regCls(cls);
    }
    void *obj = calls.callObject(calls.callObject(cls, "alloc"), "init");
    if (obj) calls.callObject(obj, "retain");
    gStubAudioSession = obj;
    return obj;
}



struct AudioEngineBridgeState {
    void *ohRenderer = nullptr;
    void *mainMixer = nullptr;
    void *outputNode = nullptr;
    void *inputNode = nullptr;
    bool running = false;
};

struct AudioNodeBridgeState {
    void *engine = nullptr;
    bool playing = false;
    bool bypass = false;
    float rate = 1.0f;
    float pitch = 0.0f;
    float overlap = 8.0f;
    float globalGain = 0.0f;
    float outputVolume = 1.0f;
};

std::mutex gAudioEngineMutex;
std::unordered_map<void *, AudioEngineBridgeState> gAudioEngines;
std::unordered_map<void *, AudioNodeBridgeState> gAudioNodes;
void *gCachedAudioFormat = nullptr;

void *EnsureDefaultAudioFormat(GuestSceneCalls &calls)
{
    if (gCachedAudioFormat) return gCachedAudioFormat;
    void *cls = calls.getClass("AVAudioFormat");
    if (!cls) return nullptr;
    void *obj = calls.callObject(cls, "alloc");
    if (!obj) return nullptr;
    void *imp = calls.lookup(cls, "initStandardFormatWithSampleRate:channels:");
    if (!imp) return nullptr;
    using Fn = void *(*)(void *, void *, double, uint32_t);
    void *fmt = reinterpret_cast<Fn>(imp)(obj, calls.selector("initStandardFormatWithSampleRate:channels:"), 44100.0, 2);
    if (fmt) {
        calls.callObject(fmt, "retain");
        gCachedAudioFormat = fmt;
    }
    return gCachedAudioFormat;
}

void *HookAudioEngineInit(void *self, void *)
{
    GuestX18Guard guard;
    if (!self) return nullptr;
    std::lock_guard<std::mutex> lock(gAudioEngineMutex);
    gAudioEngines[self] = AudioEngineBridgeState {};
    return self;
}

void HookAudioEngineDealloc(void *self, void *)
{
    GuestX18Guard guard;
    void *ohRenderer = nullptr;
    {
        std::lock_guard<std::mutex> lock(gAudioEngineMutex);
        auto it = gAudioEngines.find(self);
        if (it != gAudioEngines.end()) {
            ohRenderer = it->second.ohRenderer;
            gAudioEngines.erase(it);
        }
    }
    if (ohRenderer && AudioBackend().audioRendererRelease) {
        if (AudioBackend().audioRendererStop) AudioBackend().audioRendererStop(ohRenderer);
        AudioBackend().audioRendererRelease(ohRenderer);
    }
    CallNSObjectDealloc(self);
}

void *GetOrCreateEngineNode(void *engine, void *AudioEngineBridgeState::*member, const char *clsName)
{
    {
        std::lock_guard<std::mutex> lock(gAudioEngineMutex);
        auto &st = gAudioEngines[engine];
        if (st.*member) return st.*member;
    }
    GuestSceneCalls calls;
    void *cls = calls.getClass(clsName);
    if (!cls) return nullptr;
    void *node = calls.callObject(calls.callObject(cls, "alloc"), "init");
    if (!node) return nullptr;
    calls.callObject(node, "retain");
    std::lock_guard<std::mutex> lock(gAudioEngineMutex);
    gAudioEngines[engine].*member = node;
    gAudioNodes[node].engine = engine;
    return node;
}

void *HookAudioEngineMainMixerNode(void *self, void *)
{
    GuestX18Guard guard;
    return GetOrCreateEngineNode(self, &AudioEngineBridgeState::mainMixer, "AVAudioMixerNode");
}

void *HookAudioEngineOutputNode(void *self, void *)
{
    GuestX18Guard guard;
    return GetOrCreateEngineNode(self, &AudioEngineBridgeState::outputNode, "AVAudioOutputNode");
}

void *HookAudioEngineInputNode(void *self, void *)
{
    GuestX18Guard guard;
    return GetOrCreateEngineNode(self, &AudioEngineBridgeState::inputNode, "AVAudioInputNode");
}

void HookAudioEngineAttachNode(void *self, void *, void *node)
{
    GuestX18Guard guard;
    if (!node) return;
    std::lock_guard<std::mutex> lock(gAudioEngineMutex);
    gAudioNodes[node].engine = self;
}

void HookAudioEngineDetachNode(void *, void *, void *node)
{
    GuestX18Guard guard;
    if (!node) return;
    std::lock_guard<std::mutex> lock(gAudioEngineMutex);
    auto it = gAudioNodes.find(node);
    if (it != gAudioNodes.end()) it->second.engine = nullptr;
}

void HookAudioEngineConnect(void *, void *, void *, void *, void *) {}
void HookAudioEngineConnectBuses(void *, void *, void *, void *, uint64_t, uint64_t, void *) {}
void HookAudioEngineDisconnect(void *, void *, void *) {}
void HookAudioEngineDisconnectBus(void *, void *, void *, uint64_t) {}

bool HookAudioEngineStart(void *self, void *, void **outError)
{
    GuestX18Guard guard;
    if (outError) *outError = nullptr;
    auto &backend = AudioBackend();
    backend.EnsureLoaded();
    void *renderer = nullptr;
    {
        std::lock_guard<std::mutex> lock(gAudioEngineMutex);
        auto &st = gAudioEngines[self];
        renderer = st.ohRenderer;
        st.running = true;
    }
    if (!renderer && backend.audioBuilderCreate && backend.audioBuilderGenRenderer) {
        void *builder = nullptr;
        if (backend.audioBuilderCreate(&builder, 1 /* AUDIOSTREAM_TYPE_RENDERER */) == 0 && builder) {
            if (backend.audioBuilderSetRate) backend.audioBuilderSetRate(builder, 44100);
            if (backend.audioBuilderSetChannels) backend.audioBuilderSetChannels(builder, 2);
            if (backend.audioBuilderSetFormat) backend.audioBuilderSetFormat(builder, 1 /* S16LE */);
            if (backend.audioBuilderGenRenderer(builder, &renderer) == 0 && renderer) {
                std::lock_guard<std::mutex> lock(gAudioEngineMutex);
                gAudioEngines[self].ohRenderer = renderer;
            }
            if (backend.audioBuilderDestroy) backend.audioBuilderDestroy(builder);
        }
    }
    if (renderer && backend.audioRendererStart) {
        backend.audioRendererStart(renderer);
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosKits",
        "AVAudioEngine startAndReturnError: engine=%{public}p ohRenderer=%{public}p", self, renderer);
    return true;
}

void HookAudioEnginePause(void *self, void *)
{
    GuestX18Guard guard;
    void *renderer = nullptr;
    {
        std::lock_guard<std::mutex> lock(gAudioEngineMutex);
        auto &st = gAudioEngines[self];
        st.running = false;
        renderer = st.ohRenderer;
    }
    if (renderer && AudioBackend().audioRendererPause) AudioBackend().audioRendererPause(renderer);
}

void HookAudioEngineStop(void *self, void *)
{
    GuestX18Guard guard;
    void *renderer = nullptr;
    {
        std::lock_guard<std::mutex> lock(gAudioEngineMutex);
        auto &st = gAudioEngines[self];
        st.running = false;
        renderer = st.ohRenderer;
    }
    if (renderer && AudioBackend().audioRendererStop) AudioBackend().audioRendererStop(renderer);
}

bool HookAudioEngineIsRunning(void *self, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gAudioEngineMutex);
    auto it = gAudioEngines.find(self);
    return it != gAudioEngines.end() && it->second.running;
}

void *HookAudioNodeInit(void *self, void *)
{
    GuestX18Guard guard;
    if (!self) return nullptr;
    std::lock_guard<std::mutex> lock(gAudioEngineMutex);
    gAudioNodes[self] = AudioNodeBridgeState {};
    return self;
}

void *HookAudioNodeInit1(void *self, void *, uint64_t)
{
    return HookAudioNodeInit(self, nullptr);
}

void *HookAudioNodeInit2(void *self, void *, void *, void *)
{
    return HookAudioNodeInit(self, nullptr);
}

void HookAudioNodeDealloc(void *self, void *)
{
    GuestX18Guard guard;
    {
        std::lock_guard<std::mutex> lock(gAudioEngineMutex);
        gAudioNodes.erase(self);
    }
    CallNSObjectDealloc(self);
}

void *HookAudioNodeFormatForBus(void *, void *, uint64_t)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    return EnsureDefaultAudioFormat(calls);
}

void *HookAudioNodeEngine(void *self, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gAudioEngineMutex);
    auto it = gAudioNodes.find(self);
    return it != gAudioNodes.end() ? it->second.engine : nullptr;
}

void HookAudioPlayerPlay(void *self, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gAudioEngineMutex);
    gAudioNodes[self].playing = true;
}

void HookAudioPlayerStop(void *self, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gAudioEngineMutex);
    gAudioNodes[self].playing = false;
}

bool HookAudioPlayerIsPlaying(void *self, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gAudioEngineMutex);
    auto it = gAudioNodes.find(self);
    return it != gAudioNodes.end() && it->second.playing;
}

void HookAudioPlayerSchedule2(void *, void *, void *, void *handler)
{
    GuestX18Guard guard;
    InvokeVoidBlock(handler);
}

void HookAudioPlayerSchedule3(void *, void *, void *, int64_t, void *handler)
{
    GuestX18Guard guard;
    InvokeVoidBlock(handler);
}

void HookAudioPlayerSchedule4(void *, void *, void *, void *, uint64_t, void *handler)
{
    GuestX18Guard guard;
    InvokeVoidBlock(handler);
}

float HookAudioTimePitchRate(void *self, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gAudioEngineMutex);
    auto it = gAudioNodes.find(self);
    return it != gAudioNodes.end() ? it->second.rate : 1.0f;
}

void HookAudioTimePitchSetRate(void *self, void *, float rate)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gAudioEngineMutex);
    gAudioNodes[self].rate = rate;
}

float HookAudioTimePitchPitch(void *self, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gAudioEngineMutex);
    auto it = gAudioNodes.find(self);
    return it != gAudioNodes.end() ? it->second.pitch : 0.0f;
}

void HookAudioTimePitchSetPitch(void *self, void *, float pitch)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gAudioEngineMutex);
    gAudioNodes[self].pitch = pitch;
}

float HookAudioTimePitchOverlap(void *self, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gAudioEngineMutex);
    auto it = gAudioNodes.find(self);
    return it != gAudioNodes.end() ? it->second.overlap : 8.0f;
}

void HookAudioTimePitchSetOverlap(void *self, void *, float overlap)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gAudioEngineMutex);
    gAudioNodes[self].overlap = overlap;
}

bool HookAudioEffectBypass(void *self, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gAudioEngineMutex);
    auto it = gAudioNodes.find(self);
    return it != gAudioNodes.end() && it->second.bypass;
}

void HookAudioEffectSetBypass(void *self, void *, bool bypass)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gAudioEngineMutex);
    gAudioNodes[self].bypass = bypass;
}

float HookAudioEQGlobalGain(void *self, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gAudioEngineMutex);
    auto it = gAudioNodes.find(self);
    return it != gAudioNodes.end() ? it->second.globalGain : 0.0f;
}

void HookAudioEQSetGlobalGain(void *self, void *, float gain)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gAudioEngineMutex);
    gAudioNodes[self].globalGain = gain;
}

void *HookAudioEQBands(void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    return CreateGuestEmptyArray(calls);
}

float HookAudioMixerOutputVolume(void *self, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gAudioEngineMutex);
    auto it = gAudioNodes.find(self);
    return it != gAudioNodes.end() ? it->second.outputVolume : 1.0f;
}

void HookAudioMixerSetOutputVolume(void *self, void *, float vol)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gAudioEngineMutex);
    gAudioNodes[self].outputVolume = vol;
}



} // namespace

void ResetAudioKit()
{
    gSessionInstalled = false;
    gEngineInstalled = false;
    gStubAudioSession = nullptr;
    gStubAudioRoute = nullptr;
    gStubAudioCacheBase = 0;
    std::lock_guard<std::mutex> lock(gAudioEngineMutex);
    gAudioEngines.clear();
    gAudioNodes.clear();
    gCachedAudioFormat = nullptr;
}

int InstallAudioKit(GuestSceneCalls &calls)
{
    AudioBackend().EnsureLoaded();
    int installed = 0;
    if (!gSessionInstalled) {
        if (void *cls = calls.getClass("AVAudioSession")) {
            SwizzleClassMethod(calls, cls, "sharedInstance", reinterpret_cast<void *>(HookAudioSessionSharedInstance));
            SwizzleInstanceMethod(calls, cls, "setActive:error:", reinterpret_cast<void *>(HookAudioSessionSetActive));
            SwizzleInstanceMethod(calls, cls, "setActive:withOptions:error:", reinterpret_cast<void *>(HookAudioSessionSetActiveOpts));
            SwizzleInstanceMethod(calls, cls, "setCategory:error:", reinterpret_cast<void *>(HookAudioSessionSetCategory1));
            SwizzleInstanceMethod(calls, cls, "setCategory:withOptions:error:", reinterpret_cast<void *>(HookAudioSessionSetCategory2));
            SwizzleInstanceMethod(calls, cls, "setCategory:mode:options:error:", reinterpret_cast<void *>(HookAudioSessionSetCategory3));
            SwizzleInstanceMethod(calls, cls, "setCategory:mode:routeSharingPolicy:options:error:", reinterpret_cast<void *>(HookAudioSessionSetCategory4));
            SwizzleInstanceMethod(calls, cls, "setMode:error:", reinterpret_cast<void *>(HookAudioSessionSetMode));
            SwizzleInstanceMethod(calls, cls, "overrideOutputAudioPort:error:", reinterpret_cast<void *>(HookAudioSessionOverridePort));
            gSessionInstalled = true;
            ++installed;
        }
    }
    if (!gEngineInstalled) {
        if (void *engCls = calls.getClass("AVAudioEngine")) {
            SwizzleInstanceMethod(calls, engCls, "init", reinterpret_cast<void *>(HookAudioEngineInit));
            SwizzleInstanceMethod(calls, engCls, "dealloc", reinterpret_cast<void *>(HookAudioEngineDealloc));
            SwizzleInstanceMethod(calls, engCls, "mainMixerNode", reinterpret_cast<void *>(HookAudioEngineMainMixerNode));
            SwizzleInstanceMethod(calls, engCls, "outputNode", reinterpret_cast<void *>(HookAudioEngineOutputNode));
            SwizzleInstanceMethod(calls, engCls, "inputNode", reinterpret_cast<void *>(HookAudioEngineInputNode));
            SwizzleInstanceMethod(calls, engCls, "attachNode:", reinterpret_cast<void *>(HookAudioEngineAttachNode));
            SwizzleInstanceMethod(calls, engCls, "detachNode:", reinterpret_cast<void *>(HookAudioEngineDetachNode));
            SwizzleInstanceMethod(calls, engCls, "connect:to:format:", reinterpret_cast<void *>(HookAudioEngineConnect));
            SwizzleInstanceMethod(calls, engCls, "connect:to:fromBus:toBus:format:", reinterpret_cast<void *>(HookAudioEngineConnectBuses));
            SwizzleInstanceMethod(calls, engCls, "connect:toConnectionPoints:fromBus:format:", reinterpret_cast<void *>(HookAudioEngineConnect));
            SwizzleInstanceMethod(calls, engCls, "disconnectNodeInput:", reinterpret_cast<void *>(HookAudioEngineDisconnect));
            SwizzleInstanceMethod(calls, engCls, "disconnectNodeInput:bus:", reinterpret_cast<void *>(HookAudioEngineDisconnectBus));
            SwizzleInstanceMethod(calls, engCls, "disconnectNodeOutput:", reinterpret_cast<void *>(HookAudioEngineDisconnect));
            SwizzleInstanceMethod(calls, engCls, "disconnectNodeOutput:bus:", reinterpret_cast<void *>(HookAudioEngineDisconnectBus));
            SwizzleInstanceMethod(calls, engCls, "prepare", reinterpret_cast<void *>(HookNoopVoid));
            SwizzleInstanceMethod(calls, engCls, "startAndReturnError:", reinterpret_cast<void *>(HookAudioEngineStart));
            SwizzleInstanceMethod(calls, engCls, "pause", reinterpret_cast<void *>(HookAudioEnginePause));
            SwizzleInstanceMethod(calls, engCls, "stop", reinterpret_cast<void *>(HookAudioEngineStop));
            SwizzleInstanceMethod(calls, engCls, "reset", reinterpret_cast<void *>(HookAudioEngineStop));
            SwizzleInstanceMethod(calls, engCls, "isRunning", reinterpret_cast<void *>(HookAudioEngineIsRunning));
            if (void *nodeCls = calls.getClass("AVAudioNode")) {
                SwizzleInstanceMethod(calls, nodeCls, "init", reinterpret_cast<void *>(HookAudioNodeInit));
                SwizzleInstanceMethod(calls, nodeCls, "dealloc", reinterpret_cast<void *>(HookAudioNodeDealloc));
                SwizzleInstanceMethod(calls, nodeCls, "outputFormatForBus:", reinterpret_cast<void *>(HookAudioNodeFormatForBus));
                SwizzleInstanceMethod(calls, nodeCls, "inputFormatForBus:", reinterpret_cast<void *>(HookAudioNodeFormatForBus));
                SwizzleInstanceMethod(calls, nodeCls, "engine", reinterpret_cast<void *>(HookAudioNodeEngine));
                SwizzleInstanceMethod(calls, nodeCls, "reset", reinterpret_cast<void *>(HookNoopVoid));
            }
            if (void *unitCls = calls.getClass("AVAudioUnit")) {
                SwizzleInstanceMethod(calls, unitCls, "init", reinterpret_cast<void *>(HookAudioNodeInit));
                SwizzleInstanceMethod(calls, unitCls, "dealloc", reinterpret_cast<void *>(HookAudioNodeDealloc));
            }
            if (void *effCls = calls.getClass("AVAudioUnitEffect")) {
                SwizzleInstanceMethod(calls, effCls, "bypass", reinterpret_cast<void *>(HookAudioEffectBypass));
                SwizzleInstanceMethod(calls, effCls, "setBypass:", reinterpret_cast<void *>(HookAudioEffectSetBypass));
            }
            if (void *tpCls = calls.getClass("AVAudioUnitTimePitch")) {
                SwizzleInstanceMethod(calls, tpCls, "init", reinterpret_cast<void *>(HookAudioNodeInit));
                SwizzleInstanceMethod(calls, tpCls, "rate", reinterpret_cast<void *>(HookAudioTimePitchRate));
                SwizzleInstanceMethod(calls, tpCls, "setRate:", reinterpret_cast<void *>(HookAudioTimePitchSetRate));
                SwizzleInstanceMethod(calls, tpCls, "pitch", reinterpret_cast<void *>(HookAudioTimePitchPitch));
                SwizzleInstanceMethod(calls, tpCls, "setPitch:", reinterpret_cast<void *>(HookAudioTimePitchSetPitch));
                SwizzleInstanceMethod(calls, tpCls, "overlap", reinterpret_cast<void *>(HookAudioTimePitchOverlap));
                SwizzleInstanceMethod(calls, tpCls, "setOverlap:", reinterpret_cast<void *>(HookAudioTimePitchSetOverlap));
                SwizzleInstanceMethod(calls, tpCls, "bypass", reinterpret_cast<void *>(HookAudioEffectBypass));
                SwizzleInstanceMethod(calls, tpCls, "setBypass:", reinterpret_cast<void *>(HookAudioEffectSetBypass));
            }
            if (void *eqCls = calls.getClass("AVAudioUnitEQ")) {
                SwizzleInstanceMethod(calls, eqCls, "init", reinterpret_cast<void *>(HookAudioNodeInit));
                SwizzleInstanceMethod(calls, eqCls, "initWithNumberOfBands:", reinterpret_cast<void *>(HookAudioNodeInit1));
                SwizzleInstanceMethod(calls, eqCls, "bands", reinterpret_cast<void *>(HookAudioEQBands));
                SwizzleInstanceMethod(calls, eqCls, "globalGain", reinterpret_cast<void *>(HookAudioEQGlobalGain));
                SwizzleInstanceMethod(calls, eqCls, "setGlobalGain:", reinterpret_cast<void *>(HookAudioEQSetGlobalGain));
                SwizzleInstanceMethod(calls, eqCls, "bypass", reinterpret_cast<void *>(HookAudioEffectBypass));
                SwizzleInstanceMethod(calls, eqCls, "setBypass:", reinterpret_cast<void *>(HookAudioEffectSetBypass));
            }
            if (void *plCls = calls.getClass("AVAudioPlayerNode")) {
                SwizzleInstanceMethod(calls, plCls, "init", reinterpret_cast<void *>(HookAudioNodeInit));
                SwizzleInstanceMethod(calls, plCls, "play", reinterpret_cast<void *>(HookAudioPlayerPlay));
                SwizzleInstanceMethod(calls, plCls, "pause", reinterpret_cast<void *>(HookAudioPlayerStop));
                SwizzleInstanceMethod(calls, plCls, "stop", reinterpret_cast<void *>(HookAudioPlayerStop));
                SwizzleInstanceMethod(calls, plCls, "isPlaying", reinterpret_cast<void *>(HookAudioPlayerIsPlaying));
                SwizzleInstanceMethod(calls, plCls, "scheduleBuffer:completionHandler:", reinterpret_cast<void *>(HookAudioPlayerSchedule2));
                SwizzleInstanceMethod(calls, plCls, "scheduleBuffer:completionCallbackType:completionHandler:", reinterpret_cast<void *>(HookAudioPlayerSchedule3));
                SwizzleInstanceMethod(calls, plCls, "scheduleBuffer:atTime:options:completionHandler:", reinterpret_cast<void *>(HookAudioPlayerSchedule4));
            }
            if (void *srcCls = calls.getClass("AVAudioSourceNode")) {
                SwizzleInstanceMethod(calls, srcCls, "initWithRenderBlock:", reinterpret_cast<void *>(HookAudioNodeInit1));
                SwizzleInstanceMethod(calls, srcCls, "initWithFormat:renderBlock:", reinterpret_cast<void *>(HookAudioNodeInit2));
            }
            if (void *mixCls = calls.getClass("AVAudioMixerNode")) {
                SwizzleInstanceMethod(calls, mixCls, "init", reinterpret_cast<void *>(HookAudioNodeInit));
                SwizzleInstanceMethod(calls, mixCls, "outputVolume", reinterpret_cast<void *>(HookAudioMixerOutputVolume));
                SwizzleInstanceMethod(calls, mixCls, "setOutputVolume:", reinterpret_cast<void *>(HookAudioMixerSetOutputVolume));
            }
            if (void *outCls = calls.getClass("AVAudioOutputNode")) {
                SwizzleInstanceMethod(calls, outCls, "init", reinterpret_cast<void *>(HookAudioNodeInit));
            }
            if (void *inCls = calls.getClass("AVAudioInputNode")) {
                SwizzleInstanceMethod(calls, inCls, "init", reinterpret_cast<void *>(HookAudioNodeInit));
            }
            gEngineInstalled = true;
            ++installed;
        }
    }
    return installed;
}

} // namespace hm::probe::kits
#endif
