#include "jsvm_bridge.h"
#include "scene.h"
#include "session_state.h"
#include "internal.h"
#if defined(__OHOS__)
#include <ark_runtime/jsvm.h>
#endif
#include <dlfcn.h>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <condition_variable>
#include <functional>
#include <mutex>
#include <string>
#include <thread>
#include <unordered_map>
#include <vector>

#if defined(__OHOS__) && defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe {
namespace {

struct JsvmApi {
    bool loaded = false;
    bool available = false;
    void *handle = nullptr;

    decltype(&OH_JSVM_Init) Init = nullptr;
    decltype(&OH_JSVM_GetVMInfo) GetVMInfo = nullptr;
    decltype(&OH_JSVM_CreateVM) CreateVM = nullptr;
    decltype(&OH_JSVM_DestroyVM) DestroyVM = nullptr;
    decltype(&OH_JSVM_OpenVMScope) OpenVMScope = nullptr;
    decltype(&OH_JSVM_CloseVMScope) CloseVMScope = nullptr;
    decltype(&OH_JSVM_CreateEnv) CreateEnv = nullptr;
    decltype(&OH_JSVM_DestroyEnv) DestroyEnv = nullptr;
    decltype(&OH_JSVM_OpenEnvScope) OpenEnvScope = nullptr;
    decltype(&OH_JSVM_CloseEnvScope) CloseEnvScope = nullptr;
    decltype(&OH_JSVM_OpenHandleScope) OpenHandleScope = nullptr;
    decltype(&OH_JSVM_CloseHandleScope) CloseHandleScope = nullptr;
    decltype(&OH_JSVM_CreateStringUtf8) CreateStringUtf8 = nullptr;
    decltype(&OH_JSVM_CreateDouble) CreateDouble = nullptr;
    decltype(&OH_JSVM_CreateInt32) CreateInt32 = nullptr;
    decltype(&OH_JSVM_CreateUint32) CreateUint32 = nullptr;
    decltype(&OH_JSVM_GetBoolean) GetBoolean = nullptr;
    decltype(&OH_JSVM_GetNull) GetNull = nullptr;
    decltype(&OH_JSVM_GetUndefined) GetUndefined = nullptr;
    decltype(&OH_JSVM_CreateObject) CreateObject = nullptr;
    decltype(&OH_JSVM_CreateArray) CreateArray = nullptr;
    decltype(&OH_JSVM_CreateReference) CreateReference = nullptr;
    decltype(&OH_JSVM_DeleteReference) DeleteReference = nullptr;
    decltype(&OH_JSVM_GetReferenceValue) GetReferenceValue = nullptr;
    decltype(&OH_JSVM_CallFunction) CallFunction = nullptr;
    decltype(&OH_JSVM_CompileScript) CompileScript = nullptr;
    decltype(&OH_JSVM_RunScript) RunScript = nullptr;
    decltype(&OH_JSVM_Typeof) Typeof = nullptr;
    decltype(&OH_JSVM_IsArray) IsArray = nullptr;
    decltype(&OH_JSVM_GetArrayLength) GetArrayLength = nullptr;
    decltype(&OH_JSVM_GetValueBool) GetValueBool = nullptr;
    decltype(&OH_JSVM_GetValueDouble) GetValueDouble = nullptr;
    decltype(&OH_JSVM_GetValueStringUtf8) GetValueStringUtf8 = nullptr;
    decltype(&OH_JSVM_CoerceToString) CoerceToString = nullptr;
    decltype(&OH_JSVM_JsonStringify) JsonStringify = nullptr;
    decltype(&OH_JSVM_JsonParse) JsonParse = nullptr;
    decltype(&OH_JSVM_GetGlobal) GetGlobal = nullptr;
    decltype(&OH_JSVM_HasNamedProperty) HasNamedProperty = nullptr;
    decltype(&OH_JSVM_SetNamedProperty) SetNamedProperty = nullptr;
    decltype(&OH_JSVM_GetNamedProperty) GetNamedProperty = nullptr;
    decltype(&OH_JSVM_SetElement) SetElement = nullptr;
    decltype(&OH_JSVM_GetElement) GetElement = nullptr;
    decltype(&OH_JSVM_GetAndClearLastException) GetAndClearLastException = nullptr;
    // Optional APIs for native ObjC block callbacks and ArrayBuffer/TypedArray <-> NSData marshaling.
    decltype(&OH_JSVM_CreateFunction) CreateFunction = nullptr;
    decltype(&OH_JSVM_GetCbInfo) GetCbInfo = nullptr;
    decltype(&OH_JSVM_CreateArraybuffer) CreateArraybuffer = nullptr;
    decltype(&OH_JSVM_IsArraybuffer) IsArraybuffer = nullptr;
    decltype(&OH_JSVM_GetArraybufferInfo) GetArraybufferInfo = nullptr;
    decltype(&OH_JSVM_IsTypedarray) IsTypedarray = nullptr;
    decltype(&OH_JSVM_GetTypedarrayInfo) GetTypedarrayInfo = nullptr;
    decltype(&OH_JSVM_CreateTypedarray) CreateTypedarray = nullptr;
    decltype(&OH_JSVM_CompileScriptWithOrigin) CompileScriptWithOrigin = nullptr;
    decltype(&OH_JSVM_PerformMicrotaskCheckpoint) PerformMicrotaskCheckpoint = nullptr;
    decltype(&OH_JSVM_PumpMessageLoop) PumpMessageLoop = nullptr;
    decltype(&OH_JSVM_IsCallable) IsCallable = nullptr;
    decltype(&OH_JSVM_DeleteProperty) DeleteProperty = nullptr;
    decltype(&OH_JSVM_NewInstance) NewInstance = nullptr;
    decltype(&OH_JSVM_Instanceof) Instanceof = nullptr;
    decltype(&OH_JSVM_DefineProperties) DefineProperties = nullptr;
};

JsvmApi gJsvmApi;
std::once_flag gJsvmInitOnce;
void RunOnJsvmHostThread(std::function<void()> task);

bool EnsureJsvmApiReady()
{
    std::call_once(gJsvmInitOnce, [] {
        gJsvmApi.loaded = true;
        gJsvmApi.handle = dlopen("libjsvm.so", RTLD_LAZY | RTLD_LOCAL);
        if (!gJsvmApi.handle) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosJSVM",
                "dlopen(libjsvm.so) failed: %{public}s", dlerror());
            return;
        }
#define LOAD_SYM(field, sym) \
        gJsvmApi.field = reinterpret_cast<decltype(gJsvmApi.field)>(dlsym(gJsvmApi.handle, #sym)); \
        if (!gJsvmApi.field) { \
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosJSVM", "missing symbol " #sym); \
            return; \
        }
        LOAD_SYM(Init, OH_JSVM_Init);
        LOAD_SYM(GetVMInfo, OH_JSVM_GetVMInfo);
        LOAD_SYM(CreateVM, OH_JSVM_CreateVM);
        LOAD_SYM(DestroyVM, OH_JSVM_DestroyVM);
        LOAD_SYM(OpenVMScope, OH_JSVM_OpenVMScope);
        LOAD_SYM(CloseVMScope, OH_JSVM_CloseVMScope);
        LOAD_SYM(CreateEnv, OH_JSVM_CreateEnv);
        LOAD_SYM(DestroyEnv, OH_JSVM_DestroyEnv);
        LOAD_SYM(OpenEnvScope, OH_JSVM_OpenEnvScope);
        LOAD_SYM(CloseEnvScope, OH_JSVM_CloseEnvScope);
        LOAD_SYM(OpenHandleScope, OH_JSVM_OpenHandleScope);
        LOAD_SYM(CloseHandleScope, OH_JSVM_CloseHandleScope);
        LOAD_SYM(CreateStringUtf8, OH_JSVM_CreateStringUtf8);
        LOAD_SYM(CreateDouble, OH_JSVM_CreateDouble);
        LOAD_SYM(CreateInt32, OH_JSVM_CreateInt32);
        LOAD_SYM(CreateUint32, OH_JSVM_CreateUint32);
        LOAD_SYM(GetBoolean, OH_JSVM_GetBoolean);
        LOAD_SYM(GetNull, OH_JSVM_GetNull);
        LOAD_SYM(GetUndefined, OH_JSVM_GetUndefined);
        LOAD_SYM(CreateObject, OH_JSVM_CreateObject);
        LOAD_SYM(CreateArray, OH_JSVM_CreateArray);
        LOAD_SYM(CreateReference, OH_JSVM_CreateReference);
        LOAD_SYM(DeleteReference, OH_JSVM_DeleteReference);
        LOAD_SYM(GetReferenceValue, OH_JSVM_GetReferenceValue);
        LOAD_SYM(CallFunction, OH_JSVM_CallFunction);
        LOAD_SYM(CompileScript, OH_JSVM_CompileScript);
        LOAD_SYM(RunScript, OH_JSVM_RunScript);
        LOAD_SYM(Typeof, OH_JSVM_Typeof);
        LOAD_SYM(IsArray, OH_JSVM_IsArray);
        LOAD_SYM(GetArrayLength, OH_JSVM_GetArrayLength);
        LOAD_SYM(GetValueBool, OH_JSVM_GetValueBool);
        LOAD_SYM(GetValueDouble, OH_JSVM_GetValueDouble);
        LOAD_SYM(GetValueStringUtf8, OH_JSVM_GetValueStringUtf8);
        LOAD_SYM(CoerceToString, OH_JSVM_CoerceToString);
        LOAD_SYM(JsonStringify, OH_JSVM_JsonStringify);
        LOAD_SYM(JsonParse, OH_JSVM_JsonParse);
        LOAD_SYM(GetGlobal, OH_JSVM_GetGlobal);
        LOAD_SYM(HasNamedProperty, OH_JSVM_HasNamedProperty);
        LOAD_SYM(SetNamedProperty, OH_JSVM_SetNamedProperty);
        LOAD_SYM(GetNamedProperty, OH_JSVM_GetNamedProperty);
        LOAD_SYM(SetElement, OH_JSVM_SetElement);
        LOAD_SYM(GetElement, OH_JSVM_GetElement);
        LOAD_SYM(GetAndClearLastException, OH_JSVM_GetAndClearLastException);
#undef LOAD_SYM
#define LOAD_OPT_SYM(field, sym) \
        gJsvmApi.field = reinterpret_cast<decltype(gJsvmApi.field)>(dlsym(gJsvmApi.handle, #sym));
        LOAD_OPT_SYM(CreateFunction, OH_JSVM_CreateFunction);
        LOAD_OPT_SYM(GetCbInfo, OH_JSVM_GetCbInfo);
        LOAD_OPT_SYM(CreateArraybuffer, OH_JSVM_CreateArraybuffer);
        LOAD_OPT_SYM(IsArraybuffer, OH_JSVM_IsArraybuffer);
        LOAD_OPT_SYM(GetArraybufferInfo, OH_JSVM_GetArraybufferInfo);
        LOAD_OPT_SYM(IsTypedarray, OH_JSVM_IsTypedarray);
        LOAD_OPT_SYM(GetTypedarrayInfo, OH_JSVM_GetTypedarrayInfo);
        LOAD_OPT_SYM(CreateTypedarray, OH_JSVM_CreateTypedarray);
        LOAD_OPT_SYM(CompileScriptWithOrigin, OH_JSVM_CompileScriptWithOrigin);
        LOAD_OPT_SYM(PerformMicrotaskCheckpoint, OH_JSVM_PerformMicrotaskCheckpoint);
        LOAD_OPT_SYM(PumpMessageLoop, OH_JSVM_PumpMessageLoop);
        LOAD_OPT_SYM(IsCallable, OH_JSVM_IsCallable);
        LOAD_OPT_SYM(DeleteProperty, OH_JSVM_DeleteProperty);
        LOAD_OPT_SYM(NewInstance, OH_JSVM_NewInstance);
        LOAD_OPT_SYM(Instanceof, OH_JSVM_Instanceof);
        LOAD_OPT_SYM(DefineProperties, OH_JSVM_DefineProperties);
#undef LOAD_OPT_SYM
        JSVM_Status initStatus = JSVM_GENERIC_FAILURE;
        JSVM_VMInfo vmInfo {};
        JSVM_Status infoStatus = JSVM_GENERIC_FAILURE;
        RunOnJsvmHostThread([&] {
            initStatus = gJsvmApi.Init(nullptr);
            infoStatus = gJsvmApi.GetVMInfo(&vmInfo);
        });
        gJsvmApi.available = true;
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosJSVM",
            "HarmonyOS JSVM ready init=%{public}d info=%{public}d engine=%{public}s version=%{public}s api=%{public}u",
            int(initStatus), int(infoStatus),
            vmInfo.engine ? vmInfo.engine : "unknown",
            vmInfo.version ? vmInfo.version : "unknown",
            vmInfo.apiVersion);
    });
    return gJsvmApi.available;
}

enum class JsvmValKind : int32_t {
    Undefined = 0,
    Null = 1,
    Boolean = 2,
    Number = 3,
    String = 4,
    Object = 5,
    Array = 6,
    Function = 7,
};

enum class BlockArgKind : uint8_t { Void, Bool, Int64, UInt64, Float, Double, Object };
enum class BlockObjHint : uint8_t { Any, JSValue, NSString, NSData, NSNumber, NSArray, NSDictionary };

struct ParsedBlockParam {
    BlockArgKind kind = BlockArgKind::Object;
    BlockObjHint hint = BlockObjHint::Any;
};

struct ParsedBlockSig {
    bool valid = false;
    ParsedBlockParam ret {BlockArgKind::Object, BlockObjHint::Any};
    std::vector<ParsedBlockParam> params;
};

struct JsvmBlockBinding {
    void *blockCopied = nullptr;
    void *jsContext = nullptr;
    JSVM_VM vm = nullptr;
    JSVM_Env env = nullptr;
    ParsedBlockSig sig;
    JSVM_CallbackStruct cbStruct {};
};

struct JsvmExportMethodDesc {
    std::string jsName;
    std::string selName;
    ParsedBlockSig sig;
};

struct JsvmExportMethodBinding {
    void *objRetained = nullptr;
    void *jsContext = nullptr;
    JSVM_VM vm = nullptr;
    JSVM_Env env = nullptr;
    std::string selName;
    ParsedBlockSig sig;
    JSVM_CallbackStruct cbStruct {};
};

struct HMValueRecord {
    JsvmValKind kind = JsvmValKind::Undefined;
    bool boolVal = false;
    double numVal = NAN;
    std::string strVal;
    bool hasBytes = false;
    std::vector<uint8_t> bytesVal;
    void *objRetained = nullptr;
    void *context = nullptr;
    JSVM_Ref jsRef = nullptr;
    JSVM_VM refVm = nullptr;
    JSVM_Env refEnv = nullptr;
    std::thread::id refOwnerThread {};
};

struct JsvmContextEntry {
    JSVM_VM vm = nullptr;
    JSVM_Env env = nullptr;
    std::thread::id ownerThread {};
    void *exceptionRetained = nullptr;
    void *exceptionHandlerRetained = nullptr;
    void *nameRetained = nullptr;
};

struct JsvmGuestState {
    bool installed = false;
    void *nsObjectInit = nullptr;
    void *nsObjectDealloc = nullptr;
    void *hmValueClass = nullptr;
    void *blockCopyFn = nullptr;
    void *blockReleaseFn = nullptr;
};

struct JsvmBridgeGlobals {
    std::mutex mutex;
    std::unordered_map<uint64_t, JsvmGuestState> guests;
    std::unordered_map<void *, JsvmContextEntry> contexts;
    std::unordered_map<void *, HMValueRecord> values;
    std::unordered_map<void *, void *> managedValues;
    std::unordered_map<JSVM_Env, std::vector<std::unique_ptr<JsvmBlockBinding>>> envBindings;
    std::unordered_map<JSVM_Env, std::vector<std::unique_ptr<JsvmExportMethodBinding>>> envExportBindings;
    std::unordered_map<JSVM_Env, std::vector<void *>> envExportedObjs;
};

JsvmBridgeGlobals gJsvm;
JSVM_VM gHostJsvmVm = nullptr;
thread_local void *gCurrentJsContext = nullptr;
thread_local void *gCurrentJsArguments = nullptr;
thread_local JSVM_VM gWorkerOpenVm = nullptr;
thread_local JSVM_Env gWorkerOpenEnv = nullptr;

JsvmGuestState CurrentJsvmGuestState()
{
    const uint64_t base = CurrentSession().g_guestBegin;
    std::lock_guard<std::mutex> lock(gJsvm.mutex);
    auto it = gJsvm.guests.find(base);
    return it != gJsvm.guests.end() ? it->second : JsvmGuestState{};
}

struct JsvmHostWorker {
    struct WorkFrame {
        std::function<void()> fn;
        bool done = false;
    };

    std::mutex topLevelSerializeMutex;
    std::mutex mutex;
    std::condition_variable workerCv;
    std::condition_variable guestCv;
    std::vector<WorkFrame *> jsvmStack;
    std::vector<WorkFrame *> guestStack;
    bool started = false;
    std::thread::id threadId {};
    std::thread::id activeGuestTid {};

    void EnsureStartedLocked() {
        if (started) return;
        started = true;
        std::thread([this] {
            {
                std::lock_guard<std::mutex> lock(mutex);
                threadId = std::this_thread::get_id();
            }
            for (;;) {
                WorkFrame *work = nullptr;
                {
                    std::unique_lock<std::mutex> lock(mutex);
                    workerCv.wait(lock, [this] { return !jsvmStack.empty(); });
                    work = jsvmStack.back();
                    jsvmStack.pop_back();
                }
                if (work && work->fn) work->fn();
                {
                    std::lock_guard<std::mutex> lock(mutex);
                    if (work) work->done = true;
                }
                guestCv.notify_one();
            }
        }).detach();
    }

    void RunSync(std::function<void()> task) {
        if (!task) return;
        const auto selfTid = std::this_thread::get_id();
        bool isReentrantGuest = false;
        {
            std::lock_guard<std::mutex> lock(mutex);
            if (started && selfTid == threadId) {
                task();
                return;
            }
            isReentrantGuest = (activeGuestTid == selfTid);
        }

        std::unique_lock<std::mutex> topLock(topLevelSerializeMutex, std::defer_lock);
        if (!isReentrantGuest) {
            topLock.lock();
        }
        WorkFrame frame {std::move(task), false};
        {
            std::unique_lock<std::mutex> lock(mutex);
            EnsureStartedLocked();
            const std::thread::id prevGuestTid = activeGuestTid;
            activeGuestTid = selfTid;
            jsvmStack.push_back(&frame);
            workerCv.notify_one();
            while (!frame.done) {
                guestCv.wait(lock, [&] { return frame.done || !guestStack.empty(); });
                if (!guestStack.empty()) {
                    WorkFrame *cb = guestStack.back();
                    guestStack.pop_back();
                    lock.unlock();
                    if (cb && cb->fn) cb->fn();
                    lock.lock();
                    if (cb) cb->done = true;
                    workerCv.notify_one();
                }
            }
            activeGuestTid = prevGuestTid;
        }
    }

    void RunOnGuestThread(std::function<void()> task) {
        if (!task) return;
        WorkFrame cb {std::move(task), false};
        std::unique_lock<std::mutex> lock(mutex);
        guestStack.push_back(&cb);
        guestCv.notify_one();
        while (!cb.done) {
            workerCv.wait(lock, [&] { return cb.done || !jsvmStack.empty(); });
            if (!jsvmStack.empty()) {
                WorkFrame *nested = jsvmStack.back();
                jsvmStack.pop_back();
                lock.unlock();
                if (nested && nested->fn) nested->fn();
                lock.lock();
                if (nested) nested->done = true;
                guestCv.notify_one();
            }
        }
    }
};

JsvmHostWorker gJsvmWorker;

void RunOnJsvmHostThread(std::function<void()> task)
{
    gJsvmWorker.RunSync(std::move(task));
}

template <typename Fn>
void WithJsvmEnvScope(JSVM_VM vm, JSVM_Env env, Fn &&fn)
{
    if (!vm || !env) return;
    const bool needVmScope = (gWorkerOpenVm != vm);
    JSVM_VMScope vmScope = nullptr;
    if (needVmScope) {
        if (gJsvmApi.OpenVMScope(vm, &vmScope) != JSVM_OK) return;
    }
    const JSVM_VM prevVm = gWorkerOpenVm;
    gWorkerOpenVm = vm;

    const bool needEnvScope = (gWorkerOpenEnv != env);
    JSVM_EnvScope envScope = nullptr;
    if (!needEnvScope || gJsvmApi.OpenEnvScope(env, &envScope) == JSVM_OK) {
        const JSVM_Env prevEnv = gWorkerOpenEnv;
        gWorkerOpenEnv = env;
        JSVM_HandleScope hs = nullptr;
        gJsvmApi.OpenHandleScope(env, &hs);
        fn();
        if (hs) gJsvmApi.CloseHandleScope(env, hs);
        gWorkerOpenEnv = prevEnv;
        if (needEnvScope) gJsvmApi.CloseEnvScope(env, envScope);
    }

    gWorkerOpenVm = prevVm;
    if (needVmScope) gJsvmApi.CloseVMScope(vm, vmScope);
}

struct HostVal {
    enum class Type : uint8_t { Undefined, Null, Bool, Number, String, Array, Dict, Ref, Bytes, Block, Export };
    Type type = Type::Undefined;
    bool boolVal = false;
    double numVal = 0.0;
    std::string strVal;
    JSVM_Ref jsRef = nullptr;
    JSVM_Env refEnv = nullptr;
    std::vector<HostVal> arrayItems;
    std::vector<std::pair<std::string, HostVal>> dictItems;
    std::vector<uint8_t> bytesVal;
    void *blockCopied = nullptr;
    void *blockJsContext = nullptr;
    ParsedBlockSig blockSig;
    void *exportObjRetained = nullptr;
    std::vector<JsvmExportMethodDesc> exportMethods;
};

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
    void *sel = calls.selector("stringWithUTF8String:");
    using Fn = void *(*)(void *, void *, const char *);
    SyncCurrentGuestX18();
    return reinterpret_cast<Fn>(imp)(nsStringCls, sel, str.c_str());
}

void *MakeNSNumberDouble(const GuestSceneCalls &calls, double v)
{
    void *cls = calls.getClass("NSNumber");
    if (!cls) return nullptr;
    void *imp = calls.lookup(cls, "numberWithDouble:");
    if (!imp) return nullptr;
    void *sel = calls.selector("numberWithDouble:");
    using Fn = void *(*)(void *, void *, double);
    SyncCurrentGuestX18();
    return reinterpret_cast<Fn>(imp)(cls, sel, v);
}

void *MakeNSNumberBool(const GuestSceneCalls &calls, bool v)
{
    void *cls = calls.getClass("NSNumber");
    if (!cls) return nullptr;
    void *imp = calls.lookup(cls, "numberWithBool:");
    if (!imp) return nullptr;
    void *sel = calls.selector("numberWithBool:");
    using Fn = void *(*)(void *, void *, bool);
    SyncCurrentGuestX18();
    return reinterpret_cast<Fn>(imp)(cls, sel, v);
}

std::string JsvmValueToUtf8(JSVM_Env env, JSVM_Value val)
{
    size_t len = 0;
    if (gJsvmApi.GetValueStringUtf8(env, val, nullptr, 0, &len) != JSVM_OK) return {};
    std::string out(len, '\0');
    size_t copied = 0;
    if (gJsvmApi.GetValueStringUtf8(env, val, out.data(), len + 1, &copied) != JSVM_OK) return {};
    out.resize(copied);
    return out;
}

bool LookupHMValue(void *self, HMValueRecord &out)
{
    std::lock_guard<std::mutex> lock(gJsvm.mutex);
    auto it = gJsvm.values.find(self);
    if (it == gJsvm.values.end()) return false;
    out = it->second;
    return true;
}

JsvmContextEntry GetOrCreateJsvmContext(void *jsContext);
HostVal MarshalGuestObjToHost(GuestSceneCalls &calls, void *obj, JSVM_Env targetEnv, void *jsContext = nullptr, int depth = 0);
bool HostValToJsvmValue(JSVM_Env env, JSVM_VM vm, const HostVal &hv, JSVM_Value &outVal);
HMValueRecord JsvmValueToRecord(const JsvmContextEntry &entry, JSVM_Value val);
void *MaterializeRecordToGuest(GuestSceneCalls &calls, void *jsContext, HMValueRecord rec);
std::string ReadJsvmExceptionMessage(JSVM_Env env, JSVM_Value *outExc = nullptr);
void RecordJsvmExceptionMessage(GuestSceneCalls &calls, void *jsContext, const std::string &errMsg, HMValueRecord excRec = {});

void DrainJsvmMicrotasks(JSVM_VM vm)
{
    if (!vm) return;
    if (gJsvmApi.PumpMessageLoop) {
        for (int i = 0; i < 64; ++i) {
            bool hasMore = false;
            if (gJsvmApi.PumpMessageLoop(vm, &hasMore) != JSVM_OK || !hasMore) break;
        }
    }
    if (gJsvmApi.PerformMicrotaskCheckpoint) {
        gJsvmApi.PerformMicrotaskCheckpoint(vm);
    }
}

size_t TypedArrayElemSize(JSVM_TypedarrayType t)
{
    switch (t) {
        case JSVM_INT8_ARRAY:
        case JSVM_UINT8_ARRAY:
        case JSVM_UINT8_CLAMPED_ARRAY: return 1;
        case JSVM_INT16_ARRAY:
        case JSVM_UINT16_ARRAY: return 2;
        case JSVM_INT32_ARRAY:
        case JSVM_UINT32_ARRAY:
        case JSVM_FLOAT32_ARRAY: return 4;
        case JSVM_FLOAT64_ARRAY:
        case JSVM_BIGINT64_ARRAY:
        case JSVM_BIGUINT64_ARRAY: return 8;
    }
    return 1;
}

bool TryExtractJsvmBytes(JSVM_Env env, JSVM_Value val, std::vector<uint8_t> &out)
{
    if (!env || !val) return false;
    if (gJsvmApi.IsArraybuffer && gJsvmApi.GetArraybufferInfo) {
        bool isAb = false;
        if (gJsvmApi.IsArraybuffer(env, val, &isAb) == JSVM_OK && isAb) {
            void *data = nullptr;
            size_t len = 0;
            if (gJsvmApi.GetArraybufferInfo(env, val, &data, &len) == JSVM_OK) {
                if (data && len > 0 && len <= 64 * 1024 * 1024) {
                    const auto *b = static_cast<const uint8_t *>(data);
                    out.assign(b, b + len);
                } else {
                    out.clear();
                }
                return true;
            }
        }
    }
    if (gJsvmApi.IsTypedarray && gJsvmApi.GetTypedarrayInfo) {
        bool isTa = false;
        if (gJsvmApi.IsTypedarray(env, val, &isTa) == JSVM_OK && isTa) {
            JSVM_TypedarrayType taType = JSVM_UINT8_ARRAY;
            size_t taLen = 0;
            void *data = nullptr;
            JSVM_Value ab = nullptr;
            size_t byteOffset = 0;
            if (gJsvmApi.GetTypedarrayInfo(env, val, &taType, &taLen, &data, &ab, &byteOffset) == JSVM_OK) {
                const size_t byteLen = taLen * TypedArrayElemSize(taType);
                if (data && byteLen > 0 && byteLen <= 64 * 1024 * 1024) {
                    const auto *b = static_cast<const uint8_t *>(data);
                    out.assign(b, b + byteLen);
                } else {
                    out.clear();
                }
                return true;
            }
        }
    }
    return false;
}

void *MakeGuestNSDataFromBytes(const GuestSceneCalls &calls, const std::vector<uint8_t> &bytes)
{
    void *nsDataCls = calls.getClass("NSData");
    if (!nsDataCls) return nullptr;
    if (bytes.empty()) {
        return calls.callObject(nsDataCls, "data");
    }
    void *dataImp = calls.lookup(nsDataCls, "dataWithBytes:length:");
    if (!dataImp) return calls.callObject(nsDataCls, "data");
    using DataWithBytesFn = void *(*)(void *, void *, const void *, unsigned long);
    SyncCurrentGuestX18();
    return reinterpret_cast<DataWithBytesFn>(dataImp)(
        nsDataCls, calls.selector("dataWithBytes:length:"), bytes.data(), bytes.size());
}

void *CopyJsvmGuestBlock(void *block)
{
    if (!block) return nullptr;
    const uint64_t base = CurrentSession().g_guestBegin;
    void *fn = nullptr;
    {
        std::lock_guard<std::mutex> lock(gJsvm.mutex);
        auto &gs = gJsvm.guests[base];
        if (!gs.blockCopyFn) {
            gs.blockCopyFn = reinterpret_cast<void *>(GuestObjcRuntimeSymbol("__Block_copy"));
            if (!gs.blockCopyFn) gs.blockCopyFn = reinterpret_cast<void *>(GuestObjcRuntimeSymbol("_Block_copy"));
        }
        fn = gs.blockCopyFn;
    }
    if (!fn) return block;
    using CopyFn = void *(*)(const void *);
    SyncCurrentGuestX18();
    return reinterpret_cast<CopyFn>(hm_pac_sign_pointer(hm_pac_strip_instruction(reinterpret_cast<uint64_t>(fn)), 0, 0))(block);
}

void ReleaseJsvmGuestBlock(void *block)
{
    if (!block) return;
    const uint64_t base = CurrentSession().g_guestBegin;
    void *fn = nullptr;
    {
        std::lock_guard<std::mutex> lock(gJsvm.mutex);
        auto &gs = gJsvm.guests[base];
        if (!gs.blockReleaseFn) {
            gs.blockReleaseFn = reinterpret_cast<void *>(GuestObjcRuntimeSymbol("__Block_release"));
            if (!gs.blockReleaseFn) gs.blockReleaseFn = reinterpret_cast<void *>(GuestObjcRuntimeSymbol("_Block_release"));
        }
        fn = gs.blockReleaseFn;
    }
    if (!fn) return;
    using RelFn = void (*)(const void *);
    SyncCurrentGuestX18();
    reinterpret_cast<RelFn>(hm_pac_sign_pointer(hm_pac_strip_instruction(reinterpret_cast<uint64_t>(fn)), 0, 0))(block);
}

bool IsGuestKindOf(const GuestSceneCalls &calls, void *obj, const char *clsName)
{
    if (!obj || !clsName) return false;
    void *cls = calls.getClass(clsName);
    if (!cls) return false;
    void *imp = calls.lookup(obj, "isKindOfClass:");
    if (!imp) return false;
    using IsKindFn = bool (*)(void *, void *, void *);
    SyncCurrentGuestX18();
    return reinterpret_cast<IsKindFn>(imp)(obj, calls.selector("isKindOfClass:"), cls);
}

bool IsGuestBlockObj(const GuestSceneCalls &calls, void *obj, const char *clsName)
{
    if (!obj) return false;
    if (clsName && (
            std::strstr(clsName, "NSGlobalBlock") != nullptr ||
            std::strstr(clsName, "NSMallocBlock") != nullptr ||
            std::strstr(clsName, "NSStackBlock") != nullptr ||
            std::strstr(clsName, "NSAutoBlock") != nullptr ||
            std::strstr(clsName, "NSFinalizingBlock") != nullptr)) {
        return true;
    }
    return IsGuestKindOf(calls, obj, "NSBlock");
}

struct JsvmGuestBlockLiteral {
    void *isa;
    int32_t flags;
    int32_t reserved;
    void *invoke;
    void *descriptor;
};

ParsedBlockParam ParseOneObjCType(const char *&p)
{
    ParsedBlockParam out {BlockArgKind::Object, BlockObjHint::Any};
    while (*p && (*p == 'r' || *p == 'n' || *p == 'N' || *p == 'o' || *p == 'O' || *p == 'R' || *p == 'V')) {
        ++p;
    }
    if (!*p) return out;
    const char c = *p++;
    switch (c) {
        case 'v': out.kind = BlockArgKind::Void; break;
        case 'B':
        case 'c': out.kind = BlockArgKind::Bool; break;
        case 'C':
        case 'S':
        case 'I':
        case 'L':
        case 'Q': out.kind = BlockArgKind::UInt64; break;
        case 's':
        case 'i':
        case 'l':
        case 'q': out.kind = BlockArgKind::Int64; break;
        case 'f': out.kind = BlockArgKind::Float; break;
        case 'd': out.kind = BlockArgKind::Double; break;
        case '@':
            out.kind = BlockArgKind::Object;
            if (*p == '?') {
                ++p;
                if (*p == '<') {
                    int depth = 1;
                    ++p;
                    while (*p && depth > 0) {
                        if (*p == '<') ++depth;
                        else if (*p == '>') --depth;
                        ++p;
                    }
                }
            } else if (*p == '"') {
                ++p;
                const char *start = p;
                while (*p && *p != '"') ++p;
                const std::string cls(start, static_cast<size_t>(p - start));
                if (*p == '"') ++p;
                if (cls == "JSValue") out.hint = BlockObjHint::JSValue;
                else if (cls == "NSString" || cls == "NSMutableString") out.hint = BlockObjHint::NSString;
                else if (cls == "NSData" || cls == "NSMutableData") out.hint = BlockObjHint::NSData;
                else if (cls == "NSNumber") out.hint = BlockObjHint::NSNumber;
                else if (cls == "NSArray" || cls == "NSMutableArray") out.hint = BlockObjHint::NSArray;
                else if (cls == "NSDictionary" || cls == "NSMutableDictionary") out.hint = BlockObjHint::NSDictionary;
            }
            break;
        case '#':
        case ':':
        case '*':
            out.kind = BlockArgKind::Object;
            break;
        case '^':
            out.kind = BlockArgKind::UInt64;
            if (*p) ParseOneObjCType(p);
            break;
        case '{':
        case '(':
        case '[': {
            const char open = c;
            const char close = (open == '{') ? '}' : ((open == '(') ? ')' : ']');
            int depth = 1;
            while (*p && depth > 0) {
                if (*p == open) ++depth;
                else if (*p == close) --depth;
                ++p;
            }
            out.kind = BlockArgKind::UInt64;
            break;
        }
        default:
            out.kind = BlockArgKind::Object;
            break;
    }
    while (*p >= '0' && *p <= '9') ++p;
    return out;
}

ParsedBlockSig ParseGuestBlockSignature(void *block)
{
    ParsedBlockSig sig;
    if (!block) return sig;
    const auto *lit = reinterpret_cast<const JsvmGuestBlockLiteral *>(block);
    constexpr int32_t kBlockHasCopyDispose = (1 << 25);
    constexpr int32_t kBlockHasSignature = (1 << 30);
    if (!(lit->flags & kBlockHasSignature) || !lit->descriptor) return sig;
    const size_t offset = (lit->flags & kBlockHasCopyDispose) ? (4 * sizeof(void *)) : (2 * sizeof(void *));
    const char *rawSig = *reinterpret_cast<const char *const *>(
        reinterpret_cast<const uint8_t *>(lit->descriptor) + offset);
    if (!rawSig || !rawSig[0]) return sig;

    const char *p = rawSig;
    sig.ret = ParseOneObjCType(p);
    // Skip block-self parameter (@?)
    if (*p) (void)ParseOneObjCType(p);
    while (*p && sig.params.size() < 8) {
        sig.params.push_back(ParseOneObjCType(p));
    }
    sig.valid = true;
    return sig;
}

ParsedBlockSig ParseObjCMethodSignature(const char *rawSig)
{
    ParsedBlockSig sig;
    if (!rawSig || !rawSig[0]) return sig;
    const char *p = rawSig;
    sig.ret = ParseOneObjCType(p);
    // Skip self (@) and _cmd (:)
    if (*p) (void)ParseOneObjCType(p);
    if (*p) (void)ParseOneObjCType(p);
    while (*p && sig.params.size() < 8) {
        sig.params.push_back(ParseOneObjCType(p));
    }
    sig.valid = true;
    return sig;
}

std::string SelectorToJsMethodName(const char *selName)
{
    if (!selName) return {};
    std::string out;
    bool upperNext = false;
    for (const char *p = selName; *p; ++p) {
        if (*p == ':') {
            upperNext = true;
            continue;
        }
        char c = *p;
        if (upperNext && c >= 'a' && c <= 'z') {
            c = static_cast<char>(c - 'a' + 'A');
        }
        upperNext = false;
        out.push_back(c);
    }
    return out;
}

void *ConvertJsvmRefToGuestObject(GuestSceneCalls &calls, const HMValueRecord &r)
{
    if (!r.jsRef || !r.refVm || !r.refEnv) {
        if (r.hasBytes) return MakeGuestNSDataFromBytes(calls, r.bytesVal);
        return nullptr;
    }
    std::string jsonStr;
    bool gotBytes = false;
    std::vector<uint8_t> liveBytes;
    RunOnJsvmHostThread([&] {
        WithJsvmEnvScope(r.refVm, r.refEnv, [&] {
            JSVM_Value val = nullptr;
            if (gJsvmApi.GetReferenceValue(r.refEnv, r.jsRef, &val) == JSVM_OK && val) {
                if (TryExtractJsvmBytes(r.refEnv, val, liveBytes)) {
                    gotBytes = true;
                    return;
                }
                JSVM_Value jsonVal = nullptr;
                if (gJsvmApi.JsonStringify(r.refEnv, val, &jsonVal) == JSVM_OK && jsonVal) {
                    jsonStr = JsvmValueToUtf8(r.refEnv, jsonVal);
                } else {
                    JSVM_Value ignoredExc = nullptr;
                    gJsvmApi.GetAndClearLastException(r.refEnv, &ignoredExc);
                }
            }
        });
    });
    if (gotBytes) {
        return MakeGuestNSDataFromBytes(calls, liveBytes);
    }
    if (r.hasBytes) {
        return MakeGuestNSDataFromBytes(calls, r.bytesVal);
    }
    void *result = nullptr;
    void *nsDataCls = calls.getClass("NSData");
    void *jsonCls = calls.getClass("NSJSONSerialization");
    if (nsDataCls && jsonCls && !jsonStr.empty()) {
        using DataWithBytesFn = void *(*)(void *, void *, const void *, unsigned long);
        using ParseFn = void *(*)(void *, void *, void *, uint64_t, void **);
        void *dataImp = calls.lookup(nsDataCls, "dataWithBytes:length:");
        void *jsonImp = calls.lookup(jsonCls, "JSONObjectWithData:options:error:");
        if (dataImp && jsonImp) {
            void *dataSel = calls.selector("dataWithBytes:length:");
            void *jsonSel = calls.selector("JSONObjectWithData:options:error:");
            SyncCurrentGuestX18();
            void *data = reinterpret_cast<DataWithBytesFn>(dataImp)(
                nsDataCls, dataSel, jsonStr.data(), jsonStr.size());
            void *err = nullptr;
            SyncCurrentGuestX18();
            result = data ? reinterpret_cast<ParseFn>(jsonImp)(
                jsonCls, jsonSel, data, 4ULL, &err) : nullptr;
        }
    }
    return result;
}

void *HMValInit(void *self, void *sel)
{
    GuestX18Guard x18Guard;
    if (void *initImp = CurrentJsvmGuestState().nsObjectInit) {
        SyncCurrentGuestX18();
        return reinterpret_cast<void *(*)(void *, void *)>(initImp)(self, sel);
    }
    return self;
}

void HMValDealloc(void *self, void *sel)
{
    GuestX18Guard x18Guard;
    void *toRelease = nullptr;
    JSVM_Ref refToDelete = nullptr;
    JSVM_VM refVm = nullptr;
    JSVM_Env refEnv = nullptr;
    std::thread::id refOwnerThread {};
    {
        std::lock_guard<std::mutex> lock(gJsvm.mutex);
        auto it = gJsvm.values.find(self);
        if (it != gJsvm.values.end()) {
            toRelease = it->second.objRetained;
            refToDelete = it->second.jsRef;
            refVm = it->second.refVm;
            refEnv = it->second.refEnv;
            refOwnerThread = it->second.refOwnerThread;
            gJsvm.values.erase(it);
        }
    }
    if (refToDelete && refVm && refEnv) {
        RunOnJsvmHostThread([refVm, refEnv, refToDelete] {
            WithJsvmEnvScope(refVm, refEnv, [&] {
                gJsvmApi.DeleteReference(refEnv, refToDelete);
            });
        });
    }
    if (toRelease) {
        GuestSceneCalls calls;
        calls.callObject(toRelease, "release");
    }
    if (void *deallocImp = CurrentJsvmGuestState().nsObjectDealloc) {
        SyncCurrentGuestX18();
        reinterpret_cast<void (*)(void *, void *)>(deallocImp)(self, sel);
    }
}

void *HMValContext(void *self, void *) { GuestX18Guard g; HMValueRecord r; return LookupHMValue(self, r) ? r.context : nullptr; }
bool HMValIsUndefined(void *self, void *) { GuestX18Guard g; HMValueRecord r; return !LookupHMValue(self, r) || r.kind == JsvmValKind::Undefined; }
bool HMValIsNull(void *self, void *) { GuestX18Guard g; HMValueRecord r; return LookupHMValue(self, r) && r.kind == JsvmValKind::Null; }
bool HMValIsBoolean(void *self, void *) { GuestX18Guard g; HMValueRecord r; return LookupHMValue(self, r) && r.kind == JsvmValKind::Boolean; }
bool HMValIsNumber(void *self, void *) { GuestX18Guard g; HMValueRecord r; return LookupHMValue(self, r) && r.kind == JsvmValKind::Number; }
bool HMValIsString(void *self, void *) { GuestX18Guard g; HMValueRecord r; return LookupHMValue(self, r) && r.kind == JsvmValKind::String; }
bool HMValIsArray(void *self, void *) { GuestX18Guard g; HMValueRecord r; return LookupHMValue(self, r) && r.kind == JsvmValKind::Array; }
bool HMValIsObject(void *self, void *)
{
    GuestX18Guard g;
    HMValueRecord r;
    return LookupHMValue(self, r) &&
           (r.kind == JsvmValKind::Object || r.kind == JsvmValKind::Array || r.kind == JsvmValKind::Function);
}

void *HMValToObject(void *self, void *)
{
    GuestX18Guard g;
    HMValueRecord r;
    if (!LookupHMValue(self, r)) return nullptr;
    GuestSceneCalls calls;
    if (r.objRetained) {
        return calls.callObject(calls.callObject(r.objRetained, "retain"), "autorelease");
    }
    if (r.jsRef || r.hasBytes) {
        return ConvertJsvmRefToGuestObject(calls, r);
    }
    return nullptr;
}

void *HMValToString(void *self, void *)
{
    GuestX18Guard g;
    GuestSceneCalls calls;
    HMValueRecord r;
    if (!LookupHMValue(self, r)) return Utf8ToGuestNSString(calls, "undefined");
    if (r.jsRef && r.refVm && r.refEnv &&
        (r.kind == JsvmValKind::Object || r.kind == JsvmValKind::Array || r.kind == JsvmValKind::Function)) {
        std::string liveStr;
        bool gotLive = false;
        RunOnJsvmHostThread([&] {
            WithJsvmEnvScope(r.refVm, r.refEnv, [&] {
                JSVM_Value val = nullptr;
                JSVM_Value strVal = nullptr;
                if (gJsvmApi.GetReferenceValue(r.refEnv, r.jsRef, &val) == JSVM_OK && val) {
                    if (gJsvmApi.CoerceToString(r.refEnv, val, &strVal) == JSVM_OK && strVal) {
                        liveStr = JsvmValueToUtf8(r.refEnv, strVal);
                        gotLive = true;
                    } else {
                        JSVM_Value ignoredExc = nullptr;
                        gJsvmApi.GetAndClearLastException(r.refEnv, &ignoredExc);
                    }
                }
            });
        });
        if (gotLive) return Utf8ToGuestNSString(calls, liveStr);
    }
    return Utf8ToGuestNSString(calls, r.strVal);
}

double HMValToDouble(void *self, void *)
{
    GuestX18Guard g;
    HMValueRecord r;
    if (!LookupHMValue(self, r)) return NAN;
    if (r.kind == JsvmValKind::Null) return 0.0;
    if (r.kind == JsvmValKind::Boolean) return r.boolVal ? 1.0 : 0.0;
    if (r.kind == JsvmValKind::Number) return r.numVal;
    if (r.kind == JsvmValKind::String) {
        char *end = nullptr;
        const double v = std::strtod(r.strVal.c_str(), &end);
        return (end && end != r.strVal.c_str()) ? v : NAN;
    }
    return NAN;
}

int32_t HMValToInt32(void *self, void *)
{
    const double d = HMValToDouble(self, nullptr);
    if (!std::isfinite(d) || d == 0.0) return 0;
    return static_cast<int32_t>(static_cast<int64_t>(std::trunc(d)));
}

uint32_t HMValToUInt32(void *self, void *)
{
    const double d = HMValToDouble(self, nullptr);
    if (!std::isfinite(d) || d == 0.0) return 0;
    return static_cast<uint32_t>(static_cast<int64_t>(std::trunc(d)));
}

bool HMValToBool(void *self, void *)
{
    GuestX18Guard g;
    HMValueRecord r;
    if (!LookupHMValue(self, r)) return false;
    switch (r.kind) {
        case JsvmValKind::Undefined:
        case JsvmValKind::Null: return false;
        case JsvmValKind::Boolean: return r.boolVal;
        case JsvmValKind::Number: return std::isfinite(r.numVal) && r.numVal != 0.0;
        case JsvmValKind::String: return !r.strVal.empty();
        case JsvmValKind::Object:
        case JsvmValKind::Array:
        case JsvmValKind::Function: return true;
    }
    return false;
}

void *HMValToNumber(void *self, void *)
{
    GuestX18Guard g;
    GuestSceneCalls calls;
    return MakeNSNumberDouble(calls, HMValToDouble(self, nullptr));
}

void *HMValToArray(void *self, void *)
{
    GuestX18Guard g;
    HMValueRecord r;
    if (!LookupHMValue(self, r) || r.kind != JsvmValKind::Array) return nullptr;
    GuestSceneCalls calls;
    if (r.objRetained) {
        return calls.callObject(calls.callObject(r.objRetained, "retain"), "autorelease");
    }
    return ConvertJsvmRefToGuestObject(calls, r);
}

void *HMValToDictionary(void *self, void *)
{
    GuestX18Guard g;
    HMValueRecord r;
    if (!LookupHMValue(self, r) || r.kind != JsvmValKind::Object) return nullptr;
    GuestSceneCalls calls;
    if (r.objRetained) {
        return calls.callObject(calls.callObject(r.objRetained, "retain"), "autorelease");
    }
    return ConvertJsvmRefToGuestObject(calls, r);
}

void *CreateUndefinedHMValue(GuestSceneCalls &calls, void *jsContext);

void *HMValObjectForKeyedSubscript(void *self, void *, void *keyObj)
{
    GuestX18Guard g;
    GuestSceneCalls calls;
    HMValueRecord r;
    if (!LookupHMValue(self, r) || !r.jsRef || !r.refVm || !r.refEnv || !keyObj) {
        return CreateUndefinedHMValue(calls, r.context);
    }
    JsvmContextEntry entry {};
    entry.vm = r.refVm;
    entry.env = r.refEnv;
    entry.ownerThread = r.refOwnerThread;

    const char *keyCls = calls.getClassName(calls.getObjectClass(keyObj));
    const bool isNumKey = keyCls && std::strstr(keyCls, "Number") && !std::strstr(keyCls, "Boolean");
    const uint32_t idx = isNumKey ? static_cast<uint32_t>(calls.callCount(keyObj, "unsignedIntValue")) : 0;
    const std::string keyStr = isNumKey ? std::string() : GuestNSStringToUtf8(calls, keyObj);

    HMValueRecord outRec;
    bool ok = false;
    RunOnJsvmHostThread([&] {
        WithJsvmEnvScope(entry.vm, entry.env, [&] {
            JSVM_Value recv = nullptr;
            JSVM_Value prop = nullptr;
            if (gJsvmApi.GetReferenceValue(entry.env, r.jsRef, &recv) == JSVM_OK && recv) {
                JSVM_Status st = isNumKey
                    ? gJsvmApi.GetElement(entry.env, recv, idx, &prop)
                    : gJsvmApi.GetNamedProperty(entry.env, recv, keyStr.c_str(), &prop);
                if (st == JSVM_OK && prop) {
                    outRec = JsvmValueToRecord(entry, prop);
                    ok = true;
                } else {
                    JSVM_Value exc = nullptr;
                    gJsvmApi.GetAndClearLastException(entry.env, &exc);
                }
            }
        });
    });
    return ok ? MaterializeRecordToGuest(calls, r.context, std::move(outRec)) : CreateUndefinedHMValue(calls, r.context);
}

void HMValSetObjectForKeyedSubscript(void *self, void *, void *obj, void *keyObj)
{
    GuestX18Guard g;
    GuestSceneCalls calls;
    HMValueRecord r;
    if (!LookupHMValue(self, r) || !r.jsRef || !r.refVm || !r.refEnv || !keyObj) return;
    JsvmContextEntry entry {};
    entry.vm = r.refVm;
    entry.env = r.refEnv;
    entry.ownerThread = r.refOwnerThread;

    const char *keyCls = calls.getClassName(calls.getObjectClass(keyObj));
    const bool isNumKey = keyCls && std::strstr(keyCls, "Number") && !std::strstr(keyCls, "Boolean");
    const uint32_t idx = isNumKey ? static_cast<uint32_t>(calls.callCount(keyObj, "unsignedIntValue")) : 0;
    const std::string keyStr = isNumKey ? std::string() : GuestNSStringToUtf8(calls, keyObj);
    const HostVal hv = MarshalGuestObjToHost(calls, obj, entry.env, r.context);

    RunOnJsvmHostThread([&] {
        WithJsvmEnvScope(entry.vm, entry.env, [&] {
            JSVM_Value recv = nullptr;
            JSVM_Value val = nullptr;
            if (gJsvmApi.GetReferenceValue(entry.env, r.jsRef, &recv) == JSVM_OK && recv &&
                HostValToJsvmValue(entry.env, entry.vm, hv, val) && val) {
                JSVM_Status st = isNumKey
                    ? gJsvmApi.SetElement(entry.env, recv, idx, val)
                    : gJsvmApi.SetNamedProperty(entry.env, recv, keyStr.c_str(), val);
                if (st != JSVM_OK) {
                    JSVM_Value exc = nullptr;
                    gJsvmApi.GetAndClearLastException(entry.env, &exc);
                }
            }
        });
    });
}

void *HMValObjectAtIndexedSubscript(void *self, void *, unsigned long idx)
{
    GuestX18Guard g;
    GuestSceneCalls calls;
    HMValueRecord r;
    if (!LookupHMValue(self, r) || !r.jsRef || !r.refVm || !r.refEnv) {
        return CreateUndefinedHMValue(calls, r.context);
    }
    JsvmContextEntry entry {};
    entry.vm = r.refVm;
    entry.env = r.refEnv;
    entry.ownerThread = r.refOwnerThread;

    HMValueRecord outRec;
    bool ok = false;
    RunOnJsvmHostThread([&] {
        WithJsvmEnvScope(entry.vm, entry.env, [&] {
            JSVM_Value recv = nullptr;
            JSVM_Value elem = nullptr;
            if (gJsvmApi.GetReferenceValue(entry.env, r.jsRef, &recv) == JSVM_OK && recv &&
                gJsvmApi.GetElement(entry.env, recv, static_cast<uint32_t>(idx), &elem) == JSVM_OK && elem) {
                outRec = JsvmValueToRecord(entry, elem);
                ok = true;
            }
        });
    });
    return ok ? MaterializeRecordToGuest(calls, r.context, std::move(outRec)) : CreateUndefinedHMValue(calls, r.context);
}

void HMValSetObjectAtIndexedSubscript(void *self, void *, void *obj, unsigned long idx)
{
    GuestX18Guard g;
    GuestSceneCalls calls;
    HMValueRecord r;
    if (!LookupHMValue(self, r) || !r.jsRef || !r.refVm || !r.refEnv) return;
    JsvmContextEntry entry {};
    entry.vm = r.refVm;
    entry.env = r.refEnv;
    entry.ownerThread = r.refOwnerThread;
    const HostVal hv = MarshalGuestObjToHost(calls, obj, entry.env, r.context);

    RunOnJsvmHostThread([&] {
        WithJsvmEnvScope(entry.vm, entry.env, [&] {
            JSVM_Value recv = nullptr;
            JSVM_Value val = nullptr;
            if (gJsvmApi.GetReferenceValue(entry.env, r.jsRef, &recv) == JSVM_OK && recv &&
                HostValToJsvmValue(entry.env, entry.vm, hv, val) && val) {
                gJsvmApi.SetElement(entry.env, recv, static_cast<uint32_t>(idx), val);
            }
        });
    });
}

bool HMValHasProperty(void *self, void *, void *propObj)
{
    GuestX18Guard g;
    GuestSceneCalls calls;
    HMValueRecord r;
    if (!LookupHMValue(self, r) || !r.jsRef || !r.refVm || !r.refEnv || !propObj) return false;
    const std::string propName = GuestNSStringToUtf8(calls, propObj);
    bool has = false;
    RunOnJsvmHostThread([&] {
        WithJsvmEnvScope(r.refVm, r.refEnv, [&] {
            JSVM_Value recv = nullptr;
            if (gJsvmApi.GetReferenceValue(r.refEnv, r.jsRef, &recv) == JSVM_OK && recv) {
                gJsvmApi.HasNamedProperty(r.refEnv, recv, propName.c_str(), &has);
            }
        });
    });
    return has;
}

bool HMValDeleteProperty(void *self, void *, void *propObj)
{
    GuestX18Guard g;
    GuestSceneCalls calls;
    HMValueRecord r;
    if (!LookupHMValue(self, r) || !r.jsRef || !r.refVm || !r.refEnv || !propObj || !gJsvmApi.DeleteProperty) {
        return false;
    }
    const std::string propName = GuestNSStringToUtf8(calls, propObj);
    bool deleted = false;
    RunOnJsvmHostThread([&] {
        WithJsvmEnvScope(r.refVm, r.refEnv, [&] {
            JSVM_Value recv = nullptr;
            JSVM_Value keyVal = nullptr;
            if (gJsvmApi.GetReferenceValue(r.refEnv, r.jsRef, &recv) == JSVM_OK && recv &&
                gJsvmApi.CreateStringUtf8(r.refEnv, propName.data(), propName.size(), &keyVal) == JSVM_OK && keyVal) {
                gJsvmApi.DeleteProperty(r.refEnv, recv, keyVal, &deleted);
            }
        });
    });
    return deleted;
}

bool HMValIsInstanceOf(void *self, void *, void *ctorObj)
{
    GuestX18Guard g;
    HMValueRecord r;
    HMValueRecord ctorRec;
    if (!gJsvmApi.Instanceof || !LookupHMValue(self, r) || !LookupHMValue(ctorObj, ctorRec) ||
        !r.jsRef || !ctorRec.jsRef || !r.refVm || r.refEnv != ctorRec.refEnv) {
        return false;
    }
    bool res = false;
    RunOnJsvmHostThread([&] {
        WithJsvmEnvScope(r.refVm, r.refEnv, [&] {
            JSVM_Value objVal = nullptr;
            JSVM_Value ctorVal = nullptr;
            if (gJsvmApi.GetReferenceValue(r.refEnv, r.jsRef, &objVal) == JSVM_OK && objVal &&
                gJsvmApi.GetReferenceValue(r.refEnv, ctorRec.jsRef, &ctorVal) == JSVM_OK && ctorVal) {
                if (gJsvmApi.Instanceof(r.refEnv, objVal, ctorVal, &res) != JSVM_OK) {
                    JSVM_Value ignoredExc = nullptr;
                    gJsvmApi.GetAndClearLastException(r.refEnv, &ignoredExc);
                    res = false;
                }
            }
        });
    });
    return res;
}

bool HMValReturnFalse(void *, void *) { return false; }

void *HMValInvokeMethod(void *self, void *, void *methodObj, void *argsObj)
{
    GuestX18Guard g;
    GuestSceneCalls calls;
    HMValueRecord r;
    if (!LookupHMValue(self, r) || !r.jsRef || !r.refVm || !r.refEnv || !methodObj) {
        return CreateUndefinedHMValue(calls, r.context);
    }
    const std::string methodName = GuestNSStringToUtf8(calls, methodObj);
    if (methodName.empty()) return CreateUndefinedHMValue(calls, r.context);

    JsvmContextEntry entry {};
    entry.vm = r.refVm;
    entry.env = r.refEnv;
    entry.ownerThread = r.refOwnerThread;

    std::vector<HostVal> marshaledArgs;
    if (argsObj) {
        const auto count = calls.callCount(argsObj, "count");
        void *atImp = calls.lookup(argsObj, "objectAtIndex:");
        void *atSel = calls.selector("objectAtIndex:");
        using AtFn = void *(*)(void *, void *, unsigned long);
        if (atImp && count > 0) {
            marshaledArgs.reserve(count);
            for (unsigned long i = 0; i < count; ++i) {
                SyncCurrentGuestX18();
                void *argObj = reinterpret_cast<AtFn>(atImp)(argsObj, atSel, i);
                marshaledArgs.push_back(MarshalGuestObjToHost(calls, argObj, entry.env, r.context));
            }
        }
    }

    HMValueRecord outRec;
    HMValueRecord excRec;
    bool ok = false;
    bool hadExc = false;
    std::string excMsg;
    RunOnJsvmHostThread([&] {
        WithJsvmEnvScope(entry.vm, entry.env, [&] {
            JSVM_Value recv = nullptr;
            JSVM_Value func = nullptr;
            if (gJsvmApi.GetReferenceValue(entry.env, r.jsRef, &recv) == JSVM_OK && recv &&
                gJsvmApi.GetNamedProperty(entry.env, recv, methodName.c_str(), &func) == JSVM_OK && func) {
                JSVM_ValueType ft = JSVM_UNDEFINED;
                if (gJsvmApi.Typeof(entry.env, func, &ft) == JSVM_OK && ft == JSVM_FUNCTION) {
                    std::vector<JSVM_Value> argv;
                    argv.reserve(marshaledArgs.size());
                    for (const auto &hv : marshaledArgs) {
                        JSVM_Value jv = nullptr;
                        if (!HostValToJsvmValue(entry.env, entry.vm, hv, jv) || !jv) {
                            gJsvmApi.GetUndefined(entry.env, &jv);
                        }
                        argv.push_back(jv);
                    }
                    JSVM_Value resultVal = nullptr;
                    const JSVM_Status st = gJsvmApi.CallFunction(
                        entry.env, recv, func, argv.size(), argv.empty() ? nullptr : argv.data(), &resultVal);
                    if (st == JSVM_OK && resultVal) {
                        outRec = JsvmValueToRecord(entry, resultVal);
                        DrainJsvmMicrotasks(entry.vm);
                        ok = true;
                    } else {
                        JSVM_Value excVal = nullptr;
                        excMsg = ReadJsvmExceptionMessage(entry.env, &excVal);
                        if (excVal) excRec = JsvmValueToRecord(entry, excVal);
                        hadExc = true;
                    }
                }
            } else {
                JSVM_Value ignoredExc = nullptr;
                gJsvmApi.GetAndClearLastException(entry.env, &ignoredExc);
            }
        });
    });
    if (hadExc) RecordJsvmExceptionMessage(calls, r.context, excMsg, std::move(excRec));
    return ok ? MaterializeRecordToGuest(calls, r.context, std::move(outRec)) : CreateUndefinedHMValue(calls, r.context);
}

void *HMValCallWithArguments(void *self, void *, void *argsObj)
{
    GuestX18Guard g;
    GuestSceneCalls calls;
    HMValueRecord r;
    if (!LookupHMValue(self, r) || !r.jsRef || !r.refVm || !r.refEnv) {
        return CreateUndefinedHMValue(calls, r.context);
    }
    JsvmContextEntry entry {};
    entry.vm = r.refVm;
    entry.env = r.refEnv;
    entry.ownerThread = r.refOwnerThread;

    std::vector<HostVal> marshaledArgs;
    if (argsObj) {
        const auto count = calls.callCount(argsObj, "count");
        void *atImp = calls.lookup(argsObj, "objectAtIndex:");
        void *atSel = calls.selector("objectAtIndex:");
        using AtFn = void *(*)(void *, void *, unsigned long);
        if (atImp && count > 0) {
            marshaledArgs.reserve(count);
            for (unsigned long i = 0; i < count; ++i) {
                SyncCurrentGuestX18();
                void *argObj = reinterpret_cast<AtFn>(atImp)(argsObj, atSel, i);
                marshaledArgs.push_back(MarshalGuestObjToHost(calls, argObj, entry.env, r.context));
            }
        }
    }

    HMValueRecord outRec;
    HMValueRecord excRec;
    bool ok = false;
    bool hadExc = false;
    std::string excMsg;
    RunOnJsvmHostThread([&] {
        WithJsvmEnvScope(entry.vm, entry.env, [&] {
            JSVM_Value func = nullptr;
            JSVM_Value undef = nullptr;
            if (gJsvmApi.GetReferenceValue(entry.env, r.jsRef, &func) == JSVM_OK && func &&
                gJsvmApi.GetUndefined(entry.env, &undef) == JSVM_OK) {
                JSVM_ValueType ft = JSVM_UNDEFINED;
                if (gJsvmApi.Typeof(entry.env, func, &ft) == JSVM_OK && ft == JSVM_FUNCTION) {
                    std::vector<JSVM_Value> argv;
                    argv.reserve(marshaledArgs.size());
                    for (const auto &hv : marshaledArgs) {
                        JSVM_Value jv = nullptr;
                        if (!HostValToJsvmValue(entry.env, entry.vm, hv, jv) || !jv) {
                            gJsvmApi.GetUndefined(entry.env, &jv);
                        }
                        argv.push_back(jv);
                    }
                    JSVM_Value resultVal = nullptr;
                    const JSVM_Status st = gJsvmApi.CallFunction(
                        entry.env, undef, func, argv.size(), argv.empty() ? nullptr : argv.data(), &resultVal);
                    if (st == JSVM_OK && resultVal) {
                        outRec = JsvmValueToRecord(entry, resultVal);
                        DrainJsvmMicrotasks(entry.vm);
                        ok = true;
                    } else {
                        JSVM_Value excVal = nullptr;
                        excMsg = ReadJsvmExceptionMessage(entry.env, &excVal);
                        if (excVal) excRec = JsvmValueToRecord(entry, excVal);
                        hadExc = true;
                    }
                }
            }
        });
    });
    if (hadExc) RecordJsvmExceptionMessage(calls, r.context, excMsg, std::move(excRec));
    return ok ? MaterializeRecordToGuest(calls, r.context, std::move(outRec)) : CreateUndefinedHMValue(calls, r.context);
}

void *HMValConstructWithArguments(void *self, void *, void *argsObj)
{
    GuestX18Guard g;
    GuestSceneCalls calls;
    HMValueRecord r;
    if (!gJsvmApi.NewInstance || !LookupHMValue(self, r) || !r.jsRef || !r.refVm || !r.refEnv) {
        return CreateUndefinedHMValue(calls, r.context);
    }
    JsvmContextEntry entry {};
    entry.vm = r.refVm;
    entry.env = r.refEnv;
    entry.ownerThread = r.refOwnerThread;

    std::vector<HostVal> marshaledArgs;
    if (argsObj) {
        const auto count = calls.callCount(argsObj, "count");
        void *atImp = calls.lookup(argsObj, "objectAtIndex:");
        void *atSel = calls.selector("objectAtIndex:");
        using AtFn = void *(*)(void *, void *, unsigned long);
        if (atImp && count > 0) {
            marshaledArgs.reserve(count);
            for (unsigned long i = 0; i < count; ++i) {
                SyncCurrentGuestX18();
                void *argObj = reinterpret_cast<AtFn>(atImp)(argsObj, atSel, i);
                marshaledArgs.push_back(MarshalGuestObjToHost(calls, argObj, entry.env, r.context));
            }
        }
    }

    HMValueRecord outRec;
    HMValueRecord excRec;
    bool ok = false;
    bool hadExc = false;
    std::string excMsg;
    RunOnJsvmHostThread([&] {
        WithJsvmEnvScope(entry.vm, entry.env, [&] {
            JSVM_Value ctor = nullptr;
            if (gJsvmApi.GetReferenceValue(entry.env, r.jsRef, &ctor) == JSVM_OK && ctor) {
                std::vector<JSVM_Value> argv;
                argv.reserve(marshaledArgs.size());
                for (const auto &hv : marshaledArgs) {
                    JSVM_Value jv = nullptr;
                    if (!HostValToJsvmValue(entry.env, entry.vm, hv, jv) || !jv) {
                        gJsvmApi.GetUndefined(entry.env, &jv);
                    }
                    argv.push_back(jv);
                }
                JSVM_Value instVal = nullptr;
                const JSVM_Status st = gJsvmApi.NewInstance(
                    entry.env, ctor, argv.size(), argv.empty() ? nullptr : argv.data(), &instVal);
                if (st == JSVM_OK && instVal) {
                    outRec = JsvmValueToRecord(entry, instVal);
                    DrainJsvmMicrotasks(entry.vm);
                    ok = true;
                } else {
                    JSVM_Value excVal = nullptr;
                    excMsg = ReadJsvmExceptionMessage(entry.env, &excVal);
                    if (excVal) excRec = JsvmValueToRecord(entry, excVal);
                    hadExc = true;
                }
            }
        });
    });
    if (hadExc) RecordJsvmExceptionMessage(calls, r.context, excMsg, std::move(excRec));
    return ok ? MaterializeRecordToGuest(calls, r.context, std::move(outRec)) : CreateUndefinedHMValue(calls, r.context);
}

void *EnsureHMValueClass(GuestSceneCalls &calls)
{
    const uint64_t base = CurrentSession().g_guestBegin;
    if (void *cached = CurrentJsvmGuestState().hmValueClass) return cached;
    if (void *existing = calls.getClass("HMJSVMValue")) {
        std::lock_guard<std::mutex> lock(gJsvm.mutex);
        gJsvm.guests[base].hmValueClass = existing;
        return existing;
    }
    void *superCls = calls.getClass("JSValue");
    if (!superCls) superCls = calls.getClass("NSObject");
    if (!superCls) return nullptr;

    using AllocClassFn = void *(*)(void *, const char *, size_t);
    using AddMethodFn = bool (*)(void *, void *, void *, const char *);
    using RegisterClassFn = void (*)(void *);
    const auto allocClass = reinterpret_cast<AllocClassFn>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
    const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
    const auto regClass = reinterpret_cast<RegisterClassFn>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
    if (!allocClass || !addMethod || !regClass) return nullptr;

    void *cls = allocClass(superCls, "HMJSVMValue", 0);
    if (!cls) return nullptr;
    addMethod(cls, calls.selector("init"), reinterpret_cast<void *>(&HMValInit), "@@:");
    addMethod(cls, calls.selector("dealloc"), reinterpret_cast<void *>(&HMValDealloc), "v@:");
    addMethod(cls, calls.selector("context"), reinterpret_cast<void *>(&HMValContext), "@@:");
    addMethod(cls, calls.selector("isUndefined"), reinterpret_cast<void *>(&HMValIsUndefined), "B@:");
    addMethod(cls, calls.selector("isNull"), reinterpret_cast<void *>(&HMValIsNull), "B@:");
    addMethod(cls, calls.selector("isBoolean"), reinterpret_cast<void *>(&HMValIsBoolean), "B@:");
    addMethod(cls, calls.selector("isNumber"), reinterpret_cast<void *>(&HMValIsNumber), "B@:");
    addMethod(cls, calls.selector("isString"), reinterpret_cast<void *>(&HMValIsString), "B@:");
    addMethod(cls, calls.selector("isObject"), reinterpret_cast<void *>(&HMValIsObject), "B@:");
    addMethod(cls, calls.selector("isArray"), reinterpret_cast<void *>(&HMValIsArray), "B@:");
    addMethod(cls, calls.selector("toBool"), reinterpret_cast<void *>(&HMValToBool), "B@:");
    addMethod(cls, calls.selector("toInt32"), reinterpret_cast<void *>(&HMValToInt32), "i@:");
    addMethod(cls, calls.selector("toUInt32"), reinterpret_cast<void *>(&HMValToUInt32), "I@:");
    addMethod(cls, calls.selector("toDouble"), reinterpret_cast<void *>(&HMValToDouble), "d@:");
    addMethod(cls, calls.selector("toNumber"), reinterpret_cast<void *>(&HMValToNumber), "@@:");
    addMethod(cls, calls.selector("toString"), reinterpret_cast<void *>(&HMValToString), "@@:");
    addMethod(cls, calls.selector("description"), reinterpret_cast<void *>(&HMValToString), "@@:");
    addMethod(cls, calls.selector("toObject"), reinterpret_cast<void *>(&HMValToObject), "@@:");
    addMethod(cls, calls.selector("toArray"), reinterpret_cast<void *>(&HMValToArray), "@@:");
    addMethod(cls, calls.selector("toDictionary"), reinterpret_cast<void *>(&HMValToDictionary), "@@:");
    addMethod(cls, calls.selector("objectForKeyedSubscript:"), reinterpret_cast<void *>(&HMValObjectForKeyedSubscript), "@@:@");
    addMethod(cls, calls.selector("setObject:forKeyedSubscript:"), reinterpret_cast<void *>(&HMValSetObjectForKeyedSubscript), "v@:@@");
    addMethod(cls, calls.selector("objectAtIndexedSubscript:"), reinterpret_cast<void *>(&HMValObjectAtIndexedSubscript), "@@:Q");
    addMethod(cls, calls.selector("setObject:atIndexedSubscript:"), reinterpret_cast<void *>(&HMValSetObjectAtIndexedSubscript), "v@:@Q");
    addMethod(cls, calls.selector("valueAtIndex:"), reinterpret_cast<void *>(&HMValObjectAtIndexedSubscript), "@@:Q");
    addMethod(cls, calls.selector("setValue:atIndex:"), reinterpret_cast<void *>(&HMValSetObjectAtIndexedSubscript), "v@:@Q");
    addMethod(cls, calls.selector("valueForProperty:"), reinterpret_cast<void *>(&HMValObjectForKeyedSubscript), "@@:@");
    addMethod(cls, calls.selector("setValue:forProperty:"), reinterpret_cast<void *>(&HMValSetObjectForKeyedSubscript), "v@:@@");
    addMethod(cls, calls.selector("hasProperty:"), reinterpret_cast<void *>(&HMValHasProperty), "B@:@");
    addMethod(cls, calls.selector("deleteProperty:"), reinterpret_cast<void *>(&HMValDeleteProperty), "B@:@");
    addMethod(cls, calls.selector("isInstanceOf:"), reinterpret_cast<void *>(&HMValIsInstanceOf), "B@:@");
    addMethod(cls, calls.selector("isDate"), reinterpret_cast<void *>(&HMValReturnFalse), "B@:");
    addMethod(cls, calls.selector("isSymbol"), reinterpret_cast<void *>(&HMValReturnFalse), "B@:");
    addMethod(cls, calls.selector("invokeMethod:withArguments:"), reinterpret_cast<void *>(&HMValInvokeMethod), "@@:@@");
    addMethod(cls, calls.selector("callWithArguments:"), reinterpret_cast<void *>(&HMValCallWithArguments), "@@:@");
    addMethod(cls, calls.selector("constructWithArguments:"), reinterpret_cast<void *>(&HMValConstructWithArguments), "@@:@");
    regClass(cls);
    {
        std::lock_guard<std::mutex> lock(gJsvm.mutex);
        gJsvm.guests[base].hmValueClass = cls;
    }
    return cls;
}

void *CreateHMValue(GuestSceneCalls &calls, void *jsContext, HMValueRecord rec)
{
    void *cls = EnsureHMValueClass(calls);
    if (!cls) return nullptr;
    void *raw = calls.callObject(calls.callObject(cls, "alloc"), "init");
    if (!raw) return nullptr;
    if (rec.objRetained) calls.callObject(rec.objRetained, "retain");
    rec.context = jsContext;
    {
        std::lock_guard<std::mutex> lock(gJsvm.mutex);
        gJsvm.values[raw] = std::move(rec);
    }
    return calls.callObject(raw, "autorelease");
}

void *CreateUndefinedHMValue(GuestSceneCalls &calls, void *jsContext)
{
    HMValueRecord rec;
    rec.kind = JsvmValKind::Undefined;
    rec.strVal = "undefined";
    return CreateHMValue(calls, jsContext, std::move(rec));
}

JsvmContextEntry GetOrCreateJsvmContext(void *jsContext)
{
    if (!jsContext || !EnsureJsvmApiReady()) return {};
    {
        std::lock_guard<std::mutex> lock(gJsvm.mutex);
        auto it = gJsvm.contexts.find(jsContext);
        if (it != gJsvm.contexts.end()) return it->second;
    }

    JSVM_VM vm = nullptr;
    JSVM_Env env = nullptr;
    JSVM_Status st = JSVM_GENERIC_FAILURE;
    std::thread::id workerTid {};
    RunOnJsvmHostThread([&] {
        workerTid = std::this_thread::get_id();
        if (!gHostJsvmVm) {
            JSVM_CreateVMOptions opts {};
            if (gJsvmApi.CreateVM(&opts, &gHostJsvmVm) != JSVM_OK || !gHostJsvmVm) {
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosJSVM", "OH_JSVM_CreateVM failed");
                return;
            }
        }
        vm = gHostJsvmVm;
        JSVM_VMScope vmScope = nullptr;
        if (gJsvmApi.OpenVMScope(vm, &vmScope) != JSVM_OK) return;
        st = gJsvmApi.CreateEnv(vm, 0, nullptr, &env);
        gJsvmApi.CloseVMScope(vm, vmScope);
    });
    if (!vm || st != JSVM_OK || !env) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosJSVM", "OH_JSVM_CreateEnv failed st=%{public}d", int(st));
        return {};
    }
    JsvmContextEntry entry {};
    entry.vm = vm;
    entry.env = env;
    entry.ownerThread = workerTid;
    {
        std::lock_guard<std::mutex> lock(gJsvm.mutex);
        gJsvm.contexts[jsContext] = entry;
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosJSVM",
        "Created HarmonyOS JSVM env=%{public}p for JSContext=%{public}p (host worker thread)", env, jsContext);
    return entry;
}

std::string ReadJsvmExceptionMessage(JSVM_Env env, JSVM_Value *outExc)
{
    JSVM_Value exc = nullptr;
    std::string errMsg = "JSVM execution error";
    if (gJsvmApi.GetAndClearLastException(env, &exc) == JSVM_OK && exc) {
        if (outExc) *outExc = exc;
        JSVM_Value coerced = nullptr;
        if (gJsvmApi.CoerceToString(env, exc, &coerced) == JSVM_OK && coerced) {
            errMsg = JsvmValueToUtf8(env, coerced);
        } else {
            JSVM_Value ignoredExc = nullptr;
            gJsvmApi.GetAndClearLastException(env, &ignoredExc);
            JSVM_Value msgProp = nullptr;
            if (gJsvmApi.GetNamedProperty(env, exc, "message", &msgProp) == JSVM_OK && msgProp) {
                JSVM_ValueType mt = JSVM_UNDEFINED;
                if (gJsvmApi.Typeof(env, msgProp, &mt) == JSVM_OK && mt == JSVM_STRING) {
                    errMsg = JsvmValueToUtf8(env, msgProp);
                }
            }
        }
    }
    return errMsg;
}

void RecordJsvmExceptionMessage(GuestSceneCalls &calls, void *jsContext, const std::string &errMsg, HMValueRecord excRec)
{
    if (excRec.kind == JsvmValKind::Undefined) {
        excRec.kind = JsvmValKind::String;
        excRec.strVal = errMsg;
        excRec.objRetained = Utf8ToGuestNSString(calls, errMsg);
    } else if (excRec.strVal.empty() || excRec.strVal == "[object Object]") {
        excRec.strVal = errMsg;
    }
    void *errVal = CreateHMValue(calls, jsContext, std::move(excRec));
    void *handlerBlock = nullptr;
    void *oldExc = nullptr;
    if (jsContext) {
        std::lock_guard<std::mutex> lock(gJsvm.mutex);
        auto it = gJsvm.contexts.find(jsContext);
        if (it != gJsvm.contexts.end()) {
            handlerBlock = it->second.exceptionHandlerRetained;
            if (!handlerBlock) {
                if (errVal) calls.callObject(errVal, "retain");
                oldExc = it->second.exceptionRetained;
                it->second.exceptionRetained = errVal;
            }
        }
    }
    if (oldExc) calls.callObject(oldExc, "release");
    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosJSVM",
        "JSVM exception: %{public}s", errMsg.c_str());
    if (handlerBlock && errVal) {
        const auto *lit = reinterpret_cast<const JsvmGuestBlockLiteral *>(handlerBlock);
        const uint64_t fnAddr = lit ? hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke)) : 0;
        if (fnAddr) {
            using HandlerFn = void (*)(void *, void *, void *);
            SyncCurrentGuestX18();
            reinterpret_cast<HandlerFn>(fnAddr)(handlerBlock, jsContext, errVal);
        }
    }
}

HostVal MarshalGuestObjToHost(GuestSceneCalls &calls, void *obj, JSVM_Env targetEnv, void *jsContext, int depth)
{
    HostVal hv;
    if (!obj || depth > 16) {
        hv.type = HostVal::Type::Null;
        return hv;
    }

    HMValueRecord hmRec;
    if (LookupHMValue(obj, hmRec)) {
        if (hmRec.jsRef && hmRec.refEnv == targetEnv) {
            hv.type = HostVal::Type::Ref;
            hv.jsRef = hmRec.jsRef;
            hv.refEnv = hmRec.refEnv;
            return hv;
        }
        if (hmRec.hasBytes) {
            hv.type = HostVal::Type::Bytes;
            hv.bytesVal = hmRec.bytesVal;
            return hv;
        }
        switch (hmRec.kind) {
            case JsvmValKind::Undefined:
                hv.type = HostVal::Type::Undefined;
                return hv;
            case JsvmValKind::Null:
                hv.type = HostVal::Type::Null;
                return hv;
            case JsvmValKind::Boolean:
                hv.type = HostVal::Type::Bool;
                hv.boolVal = hmRec.boolVal;
                return hv;
            case JsvmValKind::Number:
                hv.type = HostVal::Type::Number;
                hv.numVal = hmRec.numVal;
                return hv;
            case JsvmValKind::String:
                hv.type = HostVal::Type::String;
                hv.strVal = hmRec.strVal;
                return hv;
            case JsvmValKind::Object:
            case JsvmValKind::Array:
            case JsvmValKind::Function:
                if (hmRec.objRetained) {
                    obj = hmRec.objRetained;
                    break;
                }
                hv.type = HostVal::Type::Dict;
                return hv;
        }
    }

    const char *clsName = calls.getClassName(calls.getObjectClass(obj));
    if (IsGuestBlockObj(calls, obj, clsName)) {
        void *copied = CopyJsvmGuestBlock(obj);
        if (copied) {
            hv.type = HostVal::Type::Block;
            hv.blockCopied = copied;
            hv.blockJsContext = jsContext;
            hv.blockSig = ParseGuestBlockSignature(copied);
            return hv;
        }
    }
    if (clsName && std::strstr(clsName, "Null")) {
        hv.type = HostVal::Type::Null;
        return hv;
    }
    if ((clsName && std::strstr(clsName, "Data") && !std::strstr(clsName, "Date")) ||
        IsGuestKindOf(calls, obj, "NSData")) {
        hv.type = HostVal::Type::Bytes;
        const uint64_t len = calls.callCount(obj, "length");
        if (len > 0 && len <= 64 * 1024 * 1024) {
            const auto *bytes = reinterpret_cast<const uint8_t *>(calls.callObject(obj, "bytes"));
            if (bytes) {
                hv.bytesVal.assign(bytes, bytes + len);
            }
        }
        return hv;
    }
    if (clsName && std::strstr(clsName, "String")) {
        hv.type = HostVal::Type::String;
        hv.strVal = GuestNSStringToUtf8(calls, obj);
        return hv;
    }
    if (clsName && (std::strstr(clsName, "Number") || std::strstr(clsName, "Boolean"))) {
        if (std::strstr(clsName, "Boolean")) {
            hv.type = HostVal::Type::Bool;
            hv.boolVal = calls.callCount(obj, "boolValue") != 0;
            return hv;
        }
        if (void *imp = calls.lookup(obj, "doubleValue")) {
            void *sel = calls.selector("doubleValue");
            SyncCurrentGuestX18();
            hv.type = HostVal::Type::Number;
            hv.numVal = reinterpret_cast<double (*)(void *, void *)>(imp)(obj, sel);
            return hv;
        }
    }
    if (clsName && std::strstr(clsName, "Array")) {
        hv.type = HostVal::Type::Array;
        const auto count = calls.callCount(obj, "count");
        void *atImp = calls.lookup(obj, "objectAtIndex:");
        void *atSel = calls.selector("objectAtIndex:");
        using AtFn = void *(*)(void *, void *, unsigned long);
        if (atImp) {
            hv.arrayItems.reserve(count);
            for (unsigned long i = 0; i < count; ++i) {
                SyncCurrentGuestX18();
                void *elemObj = reinterpret_cast<AtFn>(atImp)(obj, atSel, i);
                hv.arrayItems.push_back(MarshalGuestObjToHost(calls, elemObj, targetEnv, jsContext, depth + 1));
            }
        }
        return hv;
    }
    if (clsName && std::strstr(clsName, "Dictionary")) {
        hv.type = HostVal::Type::Dict;
        void *keys = calls.callObject(obj, "allKeys");
        if (keys) {
            const auto count = calls.callCount(keys, "count");
            void *atImp = calls.lookup(keys, "objectAtIndex:");
            void *atSel = calls.selector("objectAtIndex:");
            void *forKeyImp = calls.lookup(obj, "objectForKey:");
            void *forKeySel = calls.selector("objectForKey:");
            using AtFn = void *(*)(void *, void *, unsigned long);
            using ForKeyFn = void *(*)(void *, void *, void *);
            if (atImp && forKeyImp) {
                hv.dictItems.reserve(count);
                for (unsigned long i = 0; i < count; ++i) {
                    SyncCurrentGuestX18();
                    void *kObj = reinterpret_cast<AtFn>(atImp)(keys, atSel, i);
                    SyncCurrentGuestX18();
                    void *vObj = reinterpret_cast<ForKeyFn>(forKeyImp)(obj, forKeySel, kObj);
                    hv.dictItems.emplace_back(
                        GuestNSStringToUtf8(calls, kObj),
                        MarshalGuestObjToHost(calls, vObj, targetEnv, jsContext, depth + 1));
                }
            }
        }
        return hv;
    }
    // Check JSExport conformance for ObjC objects before falling back to Undefined.
    using GetProtoFn = void *(*)(const char *);
    using ClassConformsFn = bool (*)(void *, void *);
    using ClassCopyProtoListFn = void **(*)(void *, unsigned int *);
    using ProtoConformsFn = bool (*)(void *, void *);
    struct ObjcMethodDesc { void *sel; const char *types; };
    using ProtoCopyMethodsFn = ObjcMethodDesc *(*)(void *, bool, bool, unsigned int *);
    using GetSuperFn = void *(*)(void *);
    using SelGetNameFn = const char *(*)(void *);
    using FreeFn = void (*)(void *);

    const auto getProto = reinterpret_cast<GetProtoFn>(GuestObjcRuntimeSymbol("_objc_getProtocol"));
    const auto classConforms = reinterpret_cast<ClassConformsFn>(GuestObjcRuntimeSymbol("_class_conformsToProtocol"));
    const auto copyProtoList = reinterpret_cast<ClassCopyProtoListFn>(GuestObjcRuntimeSymbol("_class_copyProtocolList"));
    const auto protoConforms = reinterpret_cast<ProtoConformsFn>(GuestObjcRuntimeSymbol("_protocol_conformsToProtocol"));
    const auto copyMethods = reinterpret_cast<ProtoCopyMethodsFn>(GuestObjcRuntimeSymbol("_protocol_copyMethodDescriptionList"));
    const auto getSuper = reinterpret_cast<GetSuperFn>(GuestObjcRuntimeSymbol("_class_getSuperclass"));
    const auto selGetName = reinterpret_cast<SelGetNameFn>(GuestObjcRuntimeSymbol("_sel_getName"));
    const auto guestFree = reinterpret_cast<FreeFn>(GuestObjcRuntimeSymbol("_free"));

    void *jsExportProto = getProto ? getProto("JSExport") : nullptr;
    void *objCls = calls.getObjectClass(obj);
    if (jsExportProto && objCls && classConforms && copyProtoList && protoConforms && copyMethods && selGetName &&
        classConforms(objCls, jsExportProto)) {
        std::vector<JsvmExportMethodDesc> methods;
        for (void *c = objCls; c; c = getSuper ? getSuper(c) : nullptr) {
            unsigned int pCount = 0;
            void **protos = copyProtoList(c, &pCount);
            if (!protos) continue;
            for (unsigned int i = 0; i < pCount; ++i) {
                void *p = protos[i];
                if (!p || !protoConforms(p, jsExportProto)) continue;
                for (bool req : {true, false}) {
                    unsigned int mCount = 0;
                    ObjcMethodDesc *descs = copyMethods(p, req, true, &mCount);
                    if (!descs) continue;
                    for (unsigned int j = 0; j < mCount; ++j) {
                        const char *sName = descs[j].sel ? selGetName(descs[j].sel) : nullptr;
                        if (!sName || !sName[0]) continue;
                        JsvmExportMethodDesc md;
                        md.selName = sName;
                        md.jsName = SelectorToJsMethodName(sName);
                        md.sig = ParseObjCMethodSignature(descs[j].types);
                        if (!md.jsName.empty()) {
                            methods.push_back(std::move(md));
                        }
                    }
                    if (guestFree) guestFree(descs);
                }
            }
            if (guestFree) guestFree(protos);
        }
        if (!methods.empty()) {
            calls.callObject(obj, "retain");
            hv.type = HostVal::Type::Export;
            hv.exportObjRetained = obj;
            hv.exportMethods = std::move(methods);
            return hv;
        }
    }

    hv.type = HostVal::Type::Undefined;
    return hv;
}

void *RecordToGuestBlockObjArg(GuestSceneCalls &calls, void *jsContext, const HMValueRecord &rec, void *hmValObj, BlockObjHint hint)
{
    if (hint == BlockObjHint::JSValue) {
        return hmValObj;
    }
    if (hint == BlockObjHint::NSString) {
        if (rec.kind == JsvmValKind::Undefined || rec.kind == JsvmValKind::Null) return nullptr;
        return Utf8ToGuestNSString(calls, rec.strVal);
    }
    if (hint == BlockObjHint::NSData) {
        if (rec.hasBytes) return MakeGuestNSDataFromBytes(calls, rec.bytesVal);
        return nullptr;
    }
    if (hint == BlockObjHint::NSNumber) {
        if (rec.kind == JsvmValKind::Boolean) return MakeNSNumberBool(calls, rec.boolVal);
        if (rec.kind == JsvmValKind::Number) return MakeNSNumberDouble(calls, rec.numVal);
        return nullptr;
    }
    switch (rec.kind) {
        case JsvmValKind::Undefined:
        case JsvmValKind::Null:
            return nullptr;
        case JsvmValKind::Boolean:
            return MakeNSNumberBool(calls, rec.boolVal);
        case JsvmValKind::Number:
            return MakeNSNumberDouble(calls, rec.numVal);
        case JsvmValKind::String:
            return Utf8ToGuestNSString(calls, rec.strVal);
        case JsvmValKind::Object:
        case JsvmValKind::Array: {
            if (rec.hasBytes) return MakeGuestNSDataFromBytes(calls, rec.bytesVal);
            if (void *converted = ConvertJsvmRefToGuestObject(calls, rec)) return converted;
            return hmValObj;
        }
        case JsvmValKind::Function:
            return hmValObj;
    }
    (void)jsContext;
    return hmValObj;
}

JSVM_Value JsvmBlockTrampoline(JSVM_Env env, JSVM_CallbackInfo cbinfo)
{
    JSVM_Value undef = nullptr;
    gJsvmApi.GetUndefined(env, &undef);
    if (!gJsvmApi.GetCbInfo) return undef;

    size_t argc = 8;
    JSVM_Value argv[8] {};
    void *data = nullptr;
    if (gJsvmApi.GetCbInfo(env, cbinfo, &argc, argv, nullptr, &data) != JSVM_OK || !data) {
        return undef;
    }
    if (argc > 8) argc = 8;
    auto *binding = static_cast<JsvmBlockBinding *>(data);
    if (!binding->blockCopied) return undef;

    JsvmContextEntry entry {};
    entry.vm = binding->vm;
    entry.env = binding->env;
    entry.ownerThread = std::this_thread::get_id();

    std::vector<HMValueRecord> argRecords;
    argRecords.reserve(argc);
    for (size_t i = 0; i < argc; ++i) {
        argRecords.push_back(JsvmValueToRecord(entry, argv[i]));
    }

    HostVal retHostVal;
    retHostVal.type = HostVal::Type::Undefined;

    gJsvmWorker.RunOnGuestThread([&] {
        GuestSceneCalls calls;
        void *mutArrCls = calls.getClass("NSMutableArray");
        void *jsArgsArr = mutArrCls ? calls.callObject(mutArrCls, "array") : nullptr;
        std::vector<void *> hmVals;
        hmVals.reserve(argRecords.size());
        for (size_t i = 0; i < argRecords.size(); ++i) {
            HMValueRecord recCopy = argRecords[i];
            void *hmVal = MaterializeRecordToGuest(calls, binding->jsContext, std::move(recCopy));
            hmVals.push_back(hmVal);
            if (jsArgsArr && hmVal) {
                calls.callObjects(jsArgsArr, "addObject:", hmVal);
            }
        }

        uint64_t xArgs[7] {};
        double dArgs[8] {};
        size_t xi = 0;
        size_t di = 0;
        const size_t paramCount = binding->sig.valid ? binding->sig.params.size() : std::min<size_t>(argRecords.size(), 7);
        for (size_t i = 0; i < paramCount; ++i) {
            const ParsedBlockParam param = binding->sig.valid
                ? binding->sig.params[i]
                : ParsedBlockParam{BlockArgKind::Object, BlockObjHint::Any};
            const bool hasArg = i < argRecords.size();
            const HMValueRecord emptyRec {};
            const HMValueRecord &rec = hasArg ? argRecords[i] : emptyRec;
            void *hmVal = hasArg ? hmVals[i] : CreateUndefinedHMValue(calls, binding->jsContext);

            switch (param.kind) {
                case BlockArgKind::Bool:
                    if (xi < 7) {
                        bool b = false;
                        if (rec.kind == JsvmValKind::Boolean) b = rec.boolVal;
                        else if (rec.kind == JsvmValKind::Number) b = std::isfinite(rec.numVal) && rec.numVal != 0.0;
                        else if (rec.kind == JsvmValKind::String) b = !rec.strVal.empty();
                        else if (rec.kind == JsvmValKind::Object || rec.kind == JsvmValKind::Array || rec.kind == JsvmValKind::Function) b = true;
                        xArgs[xi++] = b ? 1ULL : 0ULL;
                    }
                    break;
                case BlockArgKind::Int64:
                    if (xi < 7) {
                        const double v = (rec.kind == JsvmValKind::Number && std::isfinite(rec.numVal))
                            ? rec.numVal : (rec.kind == JsvmValKind::Boolean ? (rec.boolVal ? 1.0 : 0.0) : 0.0);
                        xArgs[xi++] = static_cast<uint64_t>(static_cast<int64_t>(std::trunc(v)));
                    }
                    break;
                case BlockArgKind::UInt64:
                    if (xi < 7) {
                        const double v = (rec.kind == JsvmValKind::Number && std::isfinite(rec.numVal))
                            ? rec.numVal : (rec.kind == JsvmValKind::Boolean ? (rec.boolVal ? 1.0 : 0.0) : 0.0);
                        xArgs[xi++] = static_cast<uint64_t>(std::trunc(v));
                    }
                    break;
                case BlockArgKind::Double:
                    if (di < 8) {
                        dArgs[di++] = (rec.kind == JsvmValKind::Number && std::isfinite(rec.numVal))
                            ? rec.numVal : (rec.kind == JsvmValKind::Boolean ? (rec.boolVal ? 1.0 : 0.0) : 0.0);
                    }
                    break;
                case BlockArgKind::Float:
                    if (di < 8) {
                        const float fv = (rec.kind == JsvmValKind::Number && std::isfinite(rec.numVal))
                            ? static_cast<float>(rec.numVal) : 0.0f;
                        dArgs[di] = 0.0;
                        std::memcpy(&dArgs[di], &fv, sizeof(float));
                        ++di;
                    }
                    break;
                case BlockArgKind::Object:
                case BlockArgKind::Void:
                    if (xi < 7) {
                        void *argObj = hasArg
                            ? RecordToGuestBlockObjArg(calls, binding->jsContext, rec, hmVal, param.hint)
                            : nullptr;
                        xArgs[xi++] = reinterpret_cast<uint64_t>(argObj);
                    }
                    break;
            }
        }

        const auto *lit = reinterpret_cast<const JsvmGuestBlockLiteral *>(binding->blockCopied);
        const uint64_t fnAddr = lit ? hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke)) : 0;
        if (!fnAddr) return;

        void *prevCtx = gCurrentJsContext;
        void *prevArgs = gCurrentJsArguments;
        gCurrentJsContext = binding->jsContext;
        gCurrentJsArguments = jsArgsArr;

        sigjmp_buf blockJump {};
        auto *savedProbe = activeProbe;
        activeProbe = &blockJump;
        if (sigsetjmp(blockJump, 1) == 0) {
            const BlockArgKind retKind = binding->sig.valid ? binding->sig.ret.kind : BlockArgKind::Object;
            SyncCurrentGuestX18();
            if (retKind == BlockArgKind::Void) {
                using Fn = void (*)(void *, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t,
                    double, double, double, double, double, double, double, double);
                reinterpret_cast<Fn>(fnAddr)(binding->blockCopied,
                    xArgs[0], xArgs[1], xArgs[2], xArgs[3], xArgs[4], xArgs[5], xArgs[6],
                    dArgs[0], dArgs[1], dArgs[2], dArgs[3], dArgs[4], dArgs[5], dArgs[6], dArgs[7]);
                retHostVal.type = HostVal::Type::Undefined;
            } else if (retKind == BlockArgKind::Double) {
                using Fn = double (*)(void *, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t,
                    double, double, double, double, double, double, double, double);
                const double rv = reinterpret_cast<Fn>(fnAddr)(binding->blockCopied,
                    xArgs[0], xArgs[1], xArgs[2], xArgs[3], xArgs[4], xArgs[5], xArgs[6],
                    dArgs[0], dArgs[1], dArgs[2], dArgs[3], dArgs[4], dArgs[5], dArgs[6], dArgs[7]);
                retHostVal.type = HostVal::Type::Number;
                retHostVal.numVal = rv;
            } else if (retKind == BlockArgKind::Float) {
                using Fn = float (*)(void *, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t,
                    double, double, double, double, double, double, double, double);
                const float rv = reinterpret_cast<Fn>(fnAddr)(binding->blockCopied,
                    xArgs[0], xArgs[1], xArgs[2], xArgs[3], xArgs[4], xArgs[5], xArgs[6],
                    dArgs[0], dArgs[1], dArgs[2], dArgs[3], dArgs[4], dArgs[5], dArgs[6], dArgs[7]);
                retHostVal.type = HostVal::Type::Number;
                retHostVal.numVal = static_cast<double>(rv);
            } else {
                using Fn = uint64_t (*)(void *, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t,
                    double, double, double, double, double, double, double, double);
                const uint64_t rawRet = reinterpret_cast<Fn>(fnAddr)(binding->blockCopied,
                    xArgs[0], xArgs[1], xArgs[2], xArgs[3], xArgs[4], xArgs[5], xArgs[6],
                    dArgs[0], dArgs[1], dArgs[2], dArgs[3], dArgs[4], dArgs[5], dArgs[6], dArgs[7]);
                if (retKind == BlockArgKind::Bool) {
                    retHostVal.type = HostVal::Type::Bool;
                    retHostVal.boolVal = (rawRet & 0xffULL) != 0;
                } else if (retKind == BlockArgKind::Int64) {
                    retHostVal.type = HostVal::Type::Number;
                    retHostVal.numVal = static_cast<double>(static_cast<int64_t>(rawRet));
                } else if (retKind == BlockArgKind::UInt64) {
                    retHostVal.type = HostVal::Type::Number;
                    retHostVal.numVal = static_cast<double>(rawRet);
                } else {
                    void *retObj = reinterpret_cast<void *>(rawRet);
                    retHostVal = retObj
                        ? MarshalGuestObjToHost(calls, retObj, binding->env, binding->jsContext)
                        : HostVal{HostVal::Type::Undefined};
                }
            }
        } else {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosJSVM",
                "Guest ObjC block callback faulted; returning undefined to JS");
            retHostVal.type = HostVal::Type::Undefined;
        }
        activeProbe = savedProbe;
        gCurrentJsContext = prevCtx;
        gCurrentJsArguments = prevArgs;
    });

    JSVM_Value jsRet = nullptr;
    if (HostValToJsvmValue(env, binding->vm, retHostVal, jsRet) && jsRet) {
        return jsRet;
    }
    return undef;
}

JSVM_Value JsvmExportMethodTrampoline(JSVM_Env env, JSVM_CallbackInfo cbinfo)
{
    JSVM_Value undef = nullptr;
    gJsvmApi.GetUndefined(env, &undef);
    if (!gJsvmApi.GetCbInfo) return undef;

    size_t argc = 8;
    JSVM_Value argv[8] {};
    void *data = nullptr;
    if (gJsvmApi.GetCbInfo(env, cbinfo, &argc, argv, nullptr, &data) != JSVM_OK || !data) {
        return undef;
    }
    if (argc > 8) argc = 8;
    auto *binding = static_cast<JsvmExportMethodBinding *>(data);
    if (!binding->objRetained || binding->selName.empty()) return undef;

    JsvmContextEntry entry {};
    entry.vm = binding->vm;
    entry.env = binding->env;
    entry.ownerThread = std::this_thread::get_id();

    std::vector<HMValueRecord> argRecords;
    argRecords.reserve(argc);
    for (size_t i = 0; i < argc; ++i) {
        argRecords.push_back(JsvmValueToRecord(entry, argv[i]));
    }

    HostVal retHostVal;
    retHostVal.type = HostVal::Type::Undefined;

    gJsvmWorker.RunOnGuestThread([&] {
        GuestSceneCalls calls;
        void *imp = calls.lookup(binding->objRetained, binding->selName.c_str());
        if (!imp) return;
        void *sel = calls.selector(binding->selName.c_str());

        uint64_t xArgs[6] {};
        double dArgs[8] {};
        size_t xi = 0;
        size_t di = 0;
        const size_t paramCount = binding->sig.valid ? binding->sig.params.size() : std::min<size_t>(argRecords.size(), 6);
        for (size_t i = 0; i < paramCount; ++i) {
            const ParsedBlockParam param = binding->sig.valid
                ? binding->sig.params[i]
                : ParsedBlockParam{BlockArgKind::Object, BlockObjHint::Any};
            const bool hasArg = i < argRecords.size();
            const HMValueRecord emptyRec {};
            const HMValueRecord &rec = hasArg ? argRecords[i] : emptyRec;
            void *hmVal = hasArg ? MaterializeRecordToGuest(calls, binding->jsContext, HMValueRecord(rec))
                                 : CreateUndefinedHMValue(calls, binding->jsContext);
            switch (param.kind) {
                case BlockArgKind::Bool:
                    if (xi < 6) {
                        bool b = false;
                        if (rec.kind == JsvmValKind::Boolean) b = rec.boolVal;
                        else if (rec.kind == JsvmValKind::Number) b = std::isfinite(rec.numVal) && rec.numVal != 0.0;
                        else if (rec.kind == JsvmValKind::String) b = !rec.strVal.empty();
                        else if (rec.kind == JsvmValKind::Object || rec.kind == JsvmValKind::Array || rec.kind == JsvmValKind::Function) b = true;
                        xArgs[xi++] = b ? 1ULL : 0ULL;
                    }
                    break;
                case BlockArgKind::Int64:
                    if (xi < 6) {
                        const double v = (rec.kind == JsvmValKind::Number && std::isfinite(rec.numVal))
                            ? rec.numVal : (rec.kind == JsvmValKind::Boolean ? (rec.boolVal ? 1.0 : 0.0) : 0.0);
                        xArgs[xi++] = static_cast<uint64_t>(static_cast<int64_t>(std::trunc(v)));
                    }
                    break;
                case BlockArgKind::UInt64:
                    if (xi < 6) {
                        const double v = (rec.kind == JsvmValKind::Number && std::isfinite(rec.numVal))
                            ? rec.numVal : (rec.kind == JsvmValKind::Boolean ? (rec.boolVal ? 1.0 : 0.0) : 0.0);
                        xArgs[xi++] = static_cast<uint64_t>(std::trunc(v));
                    }
                    break;
                case BlockArgKind::Double:
                    if (di < 8) {
                        dArgs[di++] = (rec.kind == JsvmValKind::Number && std::isfinite(rec.numVal))
                            ? rec.numVal : (rec.kind == JsvmValKind::Boolean ? (rec.boolVal ? 1.0 : 0.0) : 0.0);
                    }
                    break;
                case BlockArgKind::Float:
                    if (di < 8) {
                        const float fv = (rec.kind == JsvmValKind::Number && std::isfinite(rec.numVal))
                            ? static_cast<float>(rec.numVal) : 0.0f;
                        dArgs[di] = 0.0;
                        std::memcpy(&dArgs[di], &fv, sizeof(float));
                        ++di;
                    }
                    break;
                case BlockArgKind::Object:
                case BlockArgKind::Void:
                    if (xi < 6) {
                        void *argObj = hasArg
                            ? RecordToGuestBlockObjArg(calls, binding->jsContext, rec, hmVal, param.hint)
                            : nullptr;
                        xArgs[xi++] = reinterpret_cast<uint64_t>(argObj);
                    }
                    break;
            }
        }

        const BlockArgKind retKind = binding->sig.valid ? binding->sig.ret.kind : BlockArgKind::Object;
        SyncCurrentGuestX18();
        if (retKind == BlockArgKind::Void) {
            using Fn = void (*)(void *, void *, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t,
                double, double, double, double, double, double, double, double);
            reinterpret_cast<Fn>(imp)(binding->objRetained, sel,
                xArgs[0], xArgs[1], xArgs[2], xArgs[3], xArgs[4], xArgs[5],
                dArgs[0], dArgs[1], dArgs[2], dArgs[3], dArgs[4], dArgs[5], dArgs[6], dArgs[7]);
            retHostVal.type = HostVal::Type::Undefined;
        } else if (retKind == BlockArgKind::Double) {
            using Fn = double (*)(void *, void *, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t,
                double, double, double, double, double, double, double, double);
            const double rv = reinterpret_cast<Fn>(imp)(binding->objRetained, sel,
                xArgs[0], xArgs[1], xArgs[2], xArgs[3], xArgs[4], xArgs[5],
                dArgs[0], dArgs[1], dArgs[2], dArgs[3], dArgs[4], dArgs[5], dArgs[6], dArgs[7]);
            retHostVal.type = HostVal::Type::Number;
            retHostVal.numVal = rv;
        } else if (retKind == BlockArgKind::Float) {
            using Fn = float (*)(void *, void *, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t,
                double, double, double, double, double, double, double, double);
            const float rv = reinterpret_cast<Fn>(imp)(binding->objRetained, sel,
                xArgs[0], xArgs[1], xArgs[2], xArgs[3], xArgs[4], xArgs[5],
                dArgs[0], dArgs[1], dArgs[2], dArgs[3], dArgs[4], dArgs[5], dArgs[6], dArgs[7]);
            retHostVal.type = HostVal::Type::Number;
            retHostVal.numVal = static_cast<double>(rv);
        } else {
            using Fn = uint64_t (*)(void *, void *, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t,
                double, double, double, double, double, double, double, double);
            const uint64_t rawRet = reinterpret_cast<Fn>(imp)(binding->objRetained, sel,
                xArgs[0], xArgs[1], xArgs[2], xArgs[3], xArgs[4], xArgs[5],
                dArgs[0], dArgs[1], dArgs[2], dArgs[3], dArgs[4], dArgs[5], dArgs[6], dArgs[7]);
            if (retKind == BlockArgKind::Bool) {
                retHostVal.type = HostVal::Type::Bool;
                retHostVal.boolVal = (rawRet & 0xffULL) != 0;
            } else if (retKind == BlockArgKind::Int64) {
                retHostVal.type = HostVal::Type::Number;
                retHostVal.numVal = static_cast<double>(static_cast<int64_t>(rawRet));
            } else if (retKind == BlockArgKind::UInt64) {
                retHostVal.type = HostVal::Type::Number;
                retHostVal.numVal = static_cast<double>(rawRet);
            } else {
                void *retObj = reinterpret_cast<void *>(rawRet);
                retHostVal = retObj
                    ? MarshalGuestObjToHost(calls, retObj, binding->env, binding->jsContext)
                    : HostVal{HostVal::Type::Undefined};
            }
        }
    });

    JSVM_Value jsRet = nullptr;
    if (HostValToJsvmValue(env, binding->vm, retHostVal, jsRet) && jsRet) {
        return jsRet;
    }
    return undef;
}

bool HostValToJsvmValue(JSVM_Env env, JSVM_VM vm, const HostVal &hv, JSVM_Value &outVal)
{
    switch (hv.type) {
        case HostVal::Type::Undefined:
            return gJsvmApi.GetUndefined(env, &outVal) == JSVM_OK;
        case HostVal::Type::Null:
            return gJsvmApi.GetNull(env, &outVal) == JSVM_OK;
        case HostVal::Type::Bool:
            return gJsvmApi.GetBoolean(env, hv.boolVal, &outVal) == JSVM_OK;
        case HostVal::Type::Number:
            return gJsvmApi.CreateDouble(env, hv.numVal, &outVal) == JSVM_OK;
        case HostVal::Type::String:
            return gJsvmApi.CreateStringUtf8(env, hv.strVal.data(), hv.strVal.size(), &outVal) == JSVM_OK;
        case HostVal::Type::Ref:
            if (hv.jsRef && hv.refEnv == env) {
                return gJsvmApi.GetReferenceValue(env, hv.jsRef, &outVal) == JSVM_OK && outVal;
            }
            return gJsvmApi.GetUndefined(env, &outVal) == JSVM_OK;
        case HostVal::Type::Bytes: {
            if (gJsvmApi.CreateArraybuffer) {
                void *backing = nullptr;
                if (gJsvmApi.CreateArraybuffer(env, hv.bytesVal.size(), &backing, &outVal) == JSVM_OK && outVal) {
                    if (backing && !hv.bytesVal.empty()) {
                        std::memcpy(backing, hv.bytesVal.data(), hv.bytesVal.size());
                    }
                    return true;
                }
            }
            if (gJsvmApi.CreateArray(env, &outVal) != JSVM_OK || !outVal) return false;
            for (size_t i = 0; i < hv.bytesVal.size(); ++i) {
                JSVM_Value byteVal = nullptr;
                gJsvmApi.CreateUint32(env, hv.bytesVal[i], &byteVal);
                if (byteVal) gJsvmApi.SetElement(env, outVal, static_cast<uint32_t>(i), byteVal);
            }
            return true;
        }
        case HostVal::Type::Block: {
            if (gJsvmApi.CreateFunction && gJsvmApi.GetCbInfo && hv.blockCopied) {
                auto binding = std::make_unique<JsvmBlockBinding>();
                binding->blockCopied = hv.blockCopied;
                binding->jsContext = hv.blockJsContext;
                binding->vm = vm;
                binding->env = env;
                binding->sig = hv.blockSig;
                binding->cbStruct.callback = &JsvmBlockTrampoline;
                binding->cbStruct.data = binding.get();
                JsvmBlockBinding *rawBinding = binding.get();
                {
                    std::lock_guard<std::mutex> lock(gJsvm.mutex);
                    gJsvm.envBindings[env].push_back(std::move(binding));
                }
                if (gJsvmApi.CreateFunction(env, "objcBlock", JSVM_AUTO_LENGTH, &rawBinding->cbStruct, &outVal) == JSVM_OK && outVal) {
                    return true;
                }
            }
            return gJsvmApi.GetUndefined(env, &outVal) == JSVM_OK;
        }
        case HostVal::Type::Export: {
            if (gJsvmApi.CreateObject(env, &outVal) != JSVM_OK || !outVal) return false;
            if (hv.exportObjRetained) {
                {
                    std::lock_guard<std::mutex> lock(gJsvm.mutex);
                    gJsvm.envExportedObjs[env].push_back(hv.exportObjRetained);
                }
                if (gJsvmApi.CreateFunction && gJsvmApi.GetCbInfo) {
                    for (const auto &md : hv.exportMethods) {
                        auto binding = std::make_unique<JsvmExportMethodBinding>();
                        binding->objRetained = hv.exportObjRetained;
                        binding->jsContext = hv.blockJsContext;
                        binding->vm = vm;
                        binding->env = env;
                        binding->selName = md.selName;
                        binding->sig = md.sig;
                        binding->cbStruct.callback = &JsvmExportMethodTrampoline;
                        binding->cbStruct.data = binding.get();
                        JsvmExportMethodBinding *rawBinding = binding.get();
                        {
                            std::lock_guard<std::mutex> lock(gJsvm.mutex);
                            gJsvm.envExportBindings[env].push_back(std::move(binding));
                        }
                        JSVM_Value fnVal = nullptr;
                        if (gJsvmApi.CreateFunction(env, md.jsName.c_str(), JSVM_AUTO_LENGTH,
                                &rawBinding->cbStruct, &fnVal) == JSVM_OK && fnVal) {
                            gJsvmApi.SetNamedProperty(env, outVal, md.jsName.c_str(), fnVal);
                        }
                    }
                }
            }
            return true;
        }
        case HostVal::Type::Array: {
            if (gJsvmApi.CreateArray(env, &outVal) != JSVM_OK || !outVal) return false;
            for (size_t i = 0; i < hv.arrayItems.size(); ++i) {
                JSVM_Value elemVal = nullptr;
                if (!HostValToJsvmValue(env, vm, hv.arrayItems[i], elemVal) || !elemVal) {
                    gJsvmApi.GetUndefined(env, &elemVal);
                }
                gJsvmApi.SetElement(env, outVal, static_cast<uint32_t>(i), elemVal);
            }
            return true;
        }
        case HostVal::Type::Dict: {
            if (gJsvmApi.CreateObject(env, &outVal) != JSVM_OK || !outVal) return false;
            for (const auto &[k, v] : hv.dictItems) {
                JSVM_Value vVal = nullptr;
                if (!HostValToJsvmValue(env, vm, v, vVal) || !vVal) {
                    gJsvmApi.GetUndefined(env, &vVal);
                }
                gJsvmApi.SetNamedProperty(env, outVal, k.c_str(), vVal);
            }
            return true;
        }
    }
    return gJsvmApi.GetUndefined(env, &outVal) == JSVM_OK;
}

HMValueRecord JsvmValueToRecord(const JsvmContextEntry &entry, JSVM_Value val)
{
    JSVM_Env env = entry.env;
    HMValueRecord rec;
    JSVM_ValueType type = JSVM_UNDEFINED;
    if (gJsvmApi.Typeof(env, val, &type) != JSVM_OK) {
        rec.kind = JsvmValKind::Undefined;
        rec.strVal = "undefined";
        return rec;
    }
    switch (type) {
        case JSVM_UNDEFINED:
            rec.kind = JsvmValKind::Undefined;
            rec.strVal = "undefined";
            return rec;
        case JSVM_NULL:
            rec.kind = JsvmValKind::Null;
            rec.numVal = 0.0;
            rec.strVal = "null";
            return rec;
        case JSVM_BOOLEAN: {
            bool b = false;
            gJsvmApi.GetValueBool(env, val, &b);
            rec.kind = JsvmValKind::Boolean;
            rec.boolVal = b;
            rec.numVal = b ? 1.0 : 0.0;
            rec.strVal = b ? "true" : "false";
            return rec;
        }
        case JSVM_NUMBER: {
            double d = 0.0;
            gJsvmApi.GetValueDouble(env, val, &d);
            rec.kind = JsvmValKind::Number;
            rec.numVal = d;
            rec.boolVal = std::isfinite(d) && d != 0.0;
            JSVM_Value strVal = nullptr;
            if (gJsvmApi.CoerceToString(env, val, &strVal) == JSVM_OK && strVal) {
                rec.strVal = JsvmValueToUtf8(env, strVal);
            }
            return rec;
        }
        case JSVM_STRING:
            rec.kind = JsvmValKind::String;
            rec.strVal = JsvmValueToUtf8(env, val);
            return rec;
        case JSVM_OBJECT:
        case JSVM_FUNCTION: {
            if (type == JSVM_FUNCTION) {
                rec.kind = JsvmValKind::Function;
                rec.strVal = "[function]";
            } else {
                bool isArr = false;
                gJsvmApi.IsArray(env, val, &isArr);
                rec.kind = isArr ? JsvmValKind::Array : JsvmValKind::Object;
                rec.strVal = isArr ? "[object Array]" : "[object Object]";
                if (!isArr && TryExtractJsvmBytes(env, val, rec.bytesVal)) {
                    rec.hasBytes = true;
                    rec.strVal = "[object ArrayBuffer]";
                }
            }
            JSVM_Ref ref = nullptr;
            if (gJsvmApi.CreateReference(env, val, 1, &ref) == JSVM_OK && ref) {
                rec.jsRef = ref;
                rec.refVm = entry.vm;
                rec.refEnv = entry.env;
                rec.refOwnerThread = entry.ownerThread;
            }
            return rec;
        }
        default: {
            JSVM_Value strVal = nullptr;
            if (gJsvmApi.CoerceToString(env, val, &strVal) == JSVM_OK && strVal) {
                rec.strVal = JsvmValueToUtf8(env, strVal);
            } else {
                JSVM_Value ignoredExc = nullptr;
                gJsvmApi.GetAndClearLastException(env, &ignoredExc);
            }
            rec.kind = JsvmValKind::Undefined;
            return rec;
        }
    }
}

void *MaterializeRecordToGuest(GuestSceneCalls &calls, void *jsContext, HMValueRecord rec)
{
    switch (rec.kind) {
        case JsvmValKind::Null: {
            void *nsNullCls = calls.getClass("NSNull");
            rec.objRetained = nsNullCls ? calls.callObject(nsNullCls, "null") : nullptr;
            break;
        }
        case JsvmValKind::Boolean:
            rec.objRetained = MakeNSNumberBool(calls, rec.boolVal);
            break;
        case JsvmValKind::Number:
            rec.objRetained = MakeNSNumberDouble(calls, rec.numVal);
            break;
        case JsvmValKind::String:
            rec.objRetained = Utf8ToGuestNSString(calls, rec.strVal);
            break;
        default:
            break;
    }
    return CreateHMValue(calls, jsContext, std::move(rec));
}

void *EvaluateWithJsvm(void *self, void *scriptObj, const std::string &sourceUrl = {})
{
    GuestSceneCalls calls;
    const auto entry = GetOrCreateJsvmContext(self);
    if (!entry.vm || !entry.env) return CreateUndefinedHMValue(calls, self);
    const std::string code = GuestNSStringToUtf8(calls, scriptObj);

    HMValueRecord outRec;
    HMValueRecord excRec;
    bool ok = false;
    bool hadExc = false;
    std::string excMsg;
    RunOnJsvmHostThread([&] {
        WithJsvmEnvScope(entry.vm, entry.env, [&] {
            JSVM_Value jsSrc = nullptr;
            JSVM_Script compiled = nullptr;
            JSVM_Value jsVal = nullptr;
            bool cacheRejected = false;
            JSVM_Status st = gJsvmApi.CreateStringUtf8(entry.env, code.data(), code.size(), &jsSrc);
            if (st == JSVM_OK) {
                if (!sourceUrl.empty() && gJsvmApi.CompileScriptWithOrigin) {
                    JSVM_ScriptOrigin origin {};
                    origin.resourceName = sourceUrl.c_str();
                    st = gJsvmApi.CompileScriptWithOrigin(
                        entry.env, jsSrc, nullptr, 0, false, &cacheRejected, &origin, &compiled);
                } else {
                    st = gJsvmApi.CompileScript(entry.env, jsSrc, nullptr, 0, false, &cacheRejected, &compiled);
                }
            }
            if (st == JSVM_OK) {
                st = gJsvmApi.RunScript(entry.env, compiled, &jsVal);
            }
            if (st == JSVM_OK && jsVal) {
                outRec = JsvmValueToRecord(entry, jsVal);
                DrainJsvmMicrotasks(entry.vm);
                ok = true;
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosJSVM",
                    "Evaluated script len=%{public}zu src=%{public}s via HarmonyOS V8 JSVM ok",
                    code.size(), sourceUrl.empty() ? "<eval>" : sourceUrl.c_str());
            } else {
                JSVM_Value excVal = nullptr;
                excMsg = ReadJsvmExceptionMessage(entry.env, &excVal);
                if (excVal) excRec = JsvmValueToRecord(entry, excVal);
                hadExc = true;
            }
        });
    });
    if (hadExc) {
        RecordJsvmExceptionMessage(calls, self, excMsg, std::move(excRec));
        return CreateUndefinedHMValue(calls, self);
    }
    return ok ? MaterializeRecordToGuest(calls, self, std::move(outRec)) : CreateUndefinedHMValue(calls, self);
}

void *HookJSVirtualMachineInit(void *self, void *sel)
{
    GuestX18Guard x18Guard;
    if (void *initImp = CurrentJsvmGuestState().nsObjectInit) {
        return reinterpret_cast<void *(*)(void *, void *)>(initImp)(self, sel);
    }
    return self;
}

void HookJSVirtualMachineDealloc(void *self, void *sel)
{
    GuestX18Guard x18Guard;
    if (void *deallocImp = CurrentJsvmGuestState().nsObjectDealloc) {
        reinterpret_cast<void (*)(void *, void *)>(deallocImp)(self, sel);
    }
}

void *HookJSContextInit(void *self, void *sel)
{
    GuestX18Guard x18Guard;
    if (void *initImp = CurrentJsvmGuestState().nsObjectInit) {
        self = reinterpret_cast<void *(*)(void *, void *)>(initImp)(self, sel);
    }
    if (self) GetOrCreateJsvmContext(self);
    return self;
}

void *HookJSContextInitWithVM(void *self, void *sel, void *)
{
    return HookJSContextInit(self, sel);
}

void *HookJSContextEvaluateScript(void *self, void *, void *scriptObj)
{
    GuestX18Guard x18Guard;
    return EvaluateWithJsvm(self, scriptObj);
}

void *HookJSContextEvaluateScriptWithURL(void *self, void *, void *scriptObj, void *urlObj)
{
    GuestX18Guard x18Guard;
    std::string sourceUrl;
    if (urlObj) {
        GuestSceneCalls calls;
        void *strObj = calls.lookup(urlObj, "absoluteString") ? calls.callObject(urlObj, "absoluteString") : urlObj;
        sourceUrl = GuestNSStringToUtf8(calls, strObj);
    }
    return EvaluateWithJsvm(self, scriptObj, sourceUrl);
}

void HookJSContextSetObjectForKeyedSubscript(void *self, void *, void *obj, void *keyObj)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    const auto entry = GetOrCreateJsvmContext(self);
    if (!entry.vm || !entry.env || !keyObj) return;
    const std::string key = GuestNSStringToUtf8(calls, keyObj);
    if (key.empty()) return;

    const HostVal hv = MarshalGuestObjToHost(calls, obj, entry.env, self);
    RunOnJsvmHostThread([&] {
        WithJsvmEnvScope(entry.vm, entry.env, [&] {
            JSVM_Value global = nullptr;
            JSVM_Value val = nullptr;
            if (gJsvmApi.GetGlobal(entry.env, &global) == JSVM_OK && global &&
                HostValToJsvmValue(entry.env, entry.vm, hv, val) && val) {
                gJsvmApi.SetNamedProperty(entry.env, global, key.c_str(), val);
            }
        });
    });
}

void *HookJSContextObjectForKeyedSubscript(void *self, void *, void *keyObj)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    const auto entry = GetOrCreateJsvmContext(self);
    if (!entry.vm || !entry.env || !keyObj) return CreateUndefinedHMValue(calls, self);
    const std::string key = GuestNSStringToUtf8(calls, keyObj);
    if (key.empty()) return CreateUndefinedHMValue(calls, self);

    HMValueRecord outRec;
    bool ok = false;
    RunOnJsvmHostThread([&] {
        WithJsvmEnvScope(entry.vm, entry.env, [&] {
            JSVM_Value global = nullptr;
            JSVM_Value val = nullptr;
            if (gJsvmApi.GetGlobal(entry.env, &global) == JSVM_OK && global &&
                gJsvmApi.GetNamedProperty(entry.env, global, key.c_str(), &val) == JSVM_OK && val) {
                outRec = JsvmValueToRecord(entry, val);
                ok = true;
            }
        });
    });
    return ok ? MaterializeRecordToGuest(calls, self, std::move(outRec)) : CreateUndefinedHMValue(calls, self);
}

void *HookJSContextGlobalObject(void *self, void *)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    const auto entry = GetOrCreateJsvmContext(self);
    if (!entry.vm || !entry.env) return CreateUndefinedHMValue(calls, self);

    HMValueRecord outRec;
    bool ok = false;
    RunOnJsvmHostThread([&] {
        WithJsvmEnvScope(entry.vm, entry.env, [&] {
            JSVM_Value global = nullptr;
            if (gJsvmApi.GetGlobal(entry.env, &global) == JSVM_OK && global) {
                outRec = JsvmValueToRecord(entry, global);
                ok = true;
            }
        });
    });
    return ok ? MaterializeRecordToGuest(calls, self, std::move(outRec)) : CreateUndefinedHMValue(calls, self);
}

void *HookJSContextCurrentContext(void *, void *)
{
    return gCurrentJsContext;
}

void *HookJSContextCurrentArguments(void *, void *)
{
    return gCurrentJsArguments;
}

void *HookJSValueWithNewObject(void *, void *, void *jsContext)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    const auto entry = GetOrCreateJsvmContext(jsContext);
    if (!entry.vm || !entry.env) return CreateUndefinedHMValue(calls, jsContext);

    HMValueRecord outRec;
    bool ok = false;
    RunOnJsvmHostThread([&] {
        WithJsvmEnvScope(entry.vm, entry.env, [&] {
            JSVM_Value obj = nullptr;
            if (gJsvmApi.CreateObject(entry.env, &obj) == JSVM_OK && obj) {
                outRec = JsvmValueToRecord(entry, obj);
                ok = true;
            }
        });
    });
    return ok ? MaterializeRecordToGuest(calls, jsContext, std::move(outRec)) : CreateUndefinedHMValue(calls, jsContext);
}

void *HookJSValueWithNewArray(void *, void *, void *jsContext)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    const auto entry = GetOrCreateJsvmContext(jsContext);
    if (!entry.vm || !entry.env) return CreateUndefinedHMValue(calls, jsContext);

    HMValueRecord outRec;
    bool ok = false;
    RunOnJsvmHostThread([&] {
        WithJsvmEnvScope(entry.vm, entry.env, [&] {
            JSVM_Value arr = nullptr;
            if (gJsvmApi.CreateArray(entry.env, &arr) == JSVM_OK && arr) {
                outRec = JsvmValueToRecord(entry, arr);
                ok = true;
            }
        });
    });
    return ok ? MaterializeRecordToGuest(calls, jsContext, std::move(outRec)) : CreateUndefinedHMValue(calls, jsContext);
}

void *HookJSValueWithObject(void *, void *, void *obj, void *jsContext)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    const auto entry = GetOrCreateJsvmContext(jsContext);
    if (!entry.vm || !entry.env) return CreateUndefinedHMValue(calls, jsContext);

    const HostVal hv = MarshalGuestObjToHost(calls, obj, entry.env, jsContext);
    HMValueRecord outRec;
    bool ok = false;
    RunOnJsvmHostThread([&] {
        WithJsvmEnvScope(entry.vm, entry.env, [&] {
            JSVM_Value jv = nullptr;
            if (HostValToJsvmValue(entry.env, entry.vm, hv, jv) && jv) {
                outRec = JsvmValueToRecord(entry, jv);
                ok = true;
            }
        });
    });
    return ok ? MaterializeRecordToGuest(calls, jsContext, std::move(outRec)) : CreateUndefinedHMValue(calls, jsContext);
}

void *HookJSValueWithBool(void *, void *, bool val, void *jsContext)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    HMValueRecord rec;
    rec.kind = JsvmValKind::Boolean;
    rec.boolVal = val;
    rec.numVal = val ? 1.0 : 0.0;
    rec.strVal = val ? "true" : "false";
    rec.objRetained = MakeNSNumberBool(calls, val);
    return CreateHMValue(calls, jsContext, std::move(rec));
}

void *HookJSValueWithDouble(void *, void *, double val, void *jsContext)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    HMValueRecord rec;
    rec.kind = JsvmValKind::Number;
    rec.numVal = val;
    rec.boolVal = std::isfinite(val) && val != 0.0;
    char buf[64];
    std::snprintf(buf, sizeof(buf), "%.15g", val);
    rec.strVal = buf;
    rec.objRetained = MakeNSNumberDouble(calls, val);
    return CreateHMValue(calls, jsContext, std::move(rec));
}

void *HookJSValueWithInt32(void *cls, void *sel, int32_t val, void *jsContext)
{
    return HookJSValueWithDouble(cls, sel, static_cast<double>(val), jsContext);
}

void *HookJSValueWithUInt32(void *cls, void *sel, uint32_t val, void *jsContext)
{
    return HookJSValueWithDouble(cls, sel, static_cast<double>(val), jsContext);
}

void *HookJSValueWithNull(void *, void *, void *jsContext)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    void *nsNullCls = calls.getClass("NSNull");
    HMValueRecord rec;
    rec.kind = JsvmValKind::Null;
    rec.numVal = 0.0;
    rec.strVal = "null";
    rec.objRetained = nsNullCls ? calls.callObject(nsNullCls, "null") : nullptr;
    return CreateHMValue(calls, jsContext, std::move(rec));
}

void *HookJSValueWithUndefined(void *, void *, void *jsContext)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    return CreateUndefinedHMValue(calls, jsContext);
}

void *HookJSValueWithNewErrorFromMessage(void *, void *, void *msgObj, void *jsContext)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    const auto entry = GetOrCreateJsvmContext(jsContext);
    if (!entry.vm || !entry.env) return CreateUndefinedHMValue(calls, jsContext);
    const std::string msg = GuestNSStringToUtf8(calls, msgObj);

    HMValueRecord outRec;
    bool ok = false;
    RunOnJsvmHostThread([&] {
        WithJsvmEnvScope(entry.vm, entry.env, [&] {
            JSVM_Value global = nullptr;
            JSVM_Value errCtor = nullptr;
            JSVM_Value msgVal = nullptr;
            JSVM_Value errVal = nullptr;
            if (gJsvmApi.NewInstance &&
                gJsvmApi.GetGlobal(entry.env, &global) == JSVM_OK && global &&
                gJsvmApi.GetNamedProperty(entry.env, global, "Error", &errCtor) == JSVM_OK && errCtor &&
                gJsvmApi.CreateStringUtf8(entry.env, msg.data(), msg.size(), &msgVal) == JSVM_OK && msgVal &&
                gJsvmApi.NewInstance(entry.env, errCtor, 1, &msgVal, &errVal) == JSVM_OK && errVal) {
                outRec = JsvmValueToRecord(entry, errVal);
                ok = true;
            }
        });
    });
    return ok ? MaterializeRecordToGuest(calls, jsContext, std::move(outRec)) : CreateUndefinedHMValue(calls, jsContext);
}

void *HookJSValueWithNewPromiseResolved(void *, void *, void *resultObj, void *jsContext)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    const auto entry = GetOrCreateJsvmContext(jsContext);
    if (!entry.vm || !entry.env) return CreateUndefinedHMValue(calls, jsContext);
    const HostVal hv = MarshalGuestObjToHost(calls, resultObj, entry.env, jsContext);

    HMValueRecord outRec;
    bool ok = false;
    RunOnJsvmHostThread([&] {
        WithJsvmEnvScope(entry.vm, entry.env, [&] {
            JSVM_Value global = nullptr;
            JSVM_Value promCls = nullptr;
            JSVM_Value resolveFn = nullptr;
            JSVM_Value argVal = nullptr;
            JSVM_Value promVal = nullptr;
            if (gJsvmApi.GetGlobal(entry.env, &global) == JSVM_OK && global &&
                gJsvmApi.GetNamedProperty(entry.env, global, "Promise", &promCls) == JSVM_OK && promCls &&
                gJsvmApi.GetNamedProperty(entry.env, promCls, "resolve", &resolveFn) == JSVM_OK && resolveFn) {
                if (!HostValToJsvmValue(entry.env, entry.vm, hv, argVal) || !argVal) {
                    gJsvmApi.GetUndefined(entry.env, &argVal);
                }
                if (gJsvmApi.CallFunction(entry.env, promCls, resolveFn, 1, &argVal, &promVal) == JSVM_OK && promVal) {
                    outRec = JsvmValueToRecord(entry, promVal);
                    ok = true;
                }
            }
        });
    });
    return ok ? MaterializeRecordToGuest(calls, jsContext, std::move(outRec)) : CreateUndefinedHMValue(calls, jsContext);
}

void *HookJSValueWithNewPromiseRejected(void *, void *, void *reasonObj, void *jsContext)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    const auto entry = GetOrCreateJsvmContext(jsContext);
    if (!entry.vm || !entry.env) return CreateUndefinedHMValue(calls, jsContext);
    const HostVal hv = MarshalGuestObjToHost(calls, reasonObj, entry.env, jsContext);

    HMValueRecord outRec;
    bool ok = false;
    RunOnJsvmHostThread([&] {
        WithJsvmEnvScope(entry.vm, entry.env, [&] {
            JSVM_Value global = nullptr;
            JSVM_Value promCls = nullptr;
            JSVM_Value rejectFn = nullptr;
            JSVM_Value argVal = nullptr;
            JSVM_Value promVal = nullptr;
            if (gJsvmApi.GetGlobal(entry.env, &global) == JSVM_OK && global &&
                gJsvmApi.GetNamedProperty(entry.env, global, "Promise", &promCls) == JSVM_OK && promCls &&
                gJsvmApi.GetNamedProperty(entry.env, promCls, "reject", &rejectFn) == JSVM_OK && rejectFn) {
                if (!HostValToJsvmValue(entry.env, entry.vm, hv, argVal) || !argVal) {
                    gJsvmApi.GetUndefined(entry.env, &argVal);
                }
                if (gJsvmApi.CallFunction(entry.env, promCls, rejectFn, 1, &argVal, &promVal) == JSVM_OK && promVal) {
                    outRec = JsvmValueToRecord(entry, promVal);
                    ok = true;
                }
            }
        });
    });
    return ok ? MaterializeRecordToGuest(calls, jsContext, std::move(outRec)) : CreateUndefinedHMValue(calls, jsContext);
}

void *HookJSContextException(void *self, void *)
{
    GuestX18Guard g;
    void *exc = nullptr;
    {
        std::lock_guard<std::mutex> lock(gJsvm.mutex);
        auto it = gJsvm.contexts.find(self);
        if (it != gJsvm.contexts.end()) exc = it->second.exceptionRetained;
    }
    if (!exc) return nullptr;
    GuestSceneCalls calls;
    return calls.callObject(calls.callObject(exc, "retain"), "autorelease");
}

void HookJSContextSetException(void *self, void *, void *val)
{
    GuestX18Guard g;
    GuestSceneCalls calls;
    if (val) calls.callObject(val, "retain");
    void *old = nullptr;
    {
        std::lock_guard<std::mutex> lock(gJsvm.mutex);
        auto it = gJsvm.contexts.find(self);
        if (it != gJsvm.contexts.end()) {
            old = it->second.exceptionRetained;
            it->second.exceptionRetained = val;
        }
    }
    if (old) calls.callObject(old, "release");
}

void *HookJSContextExceptionHandler(void *self, void *)
{
    GuestX18Guard g;
    std::lock_guard<std::mutex> lock(gJsvm.mutex);
    auto it = gJsvm.contexts.find(self);
    return it != gJsvm.contexts.end() ? it->second.exceptionHandlerRetained : nullptr;
}

void HookJSContextSetExceptionHandler(void *self, void *, void *val)
{
    GuestX18Guard g;
    void *copied = val ? CopyJsvmGuestBlock(val) : nullptr;
    void *old = nullptr;
    {
        std::lock_guard<std::mutex> lock(gJsvm.mutex);
        auto it = gJsvm.contexts.find(self);
        if (it != gJsvm.contexts.end()) {
            old = it->second.exceptionHandlerRetained;
            it->second.exceptionHandlerRetained = copied;
        }
    }
    if (old) ReleaseJsvmGuestBlock(old);
}

void *HookJSContextName(void *self, void *)
{
    GuestX18Guard g;
    std::lock_guard<std::mutex> lock(gJsvm.mutex);
    auto it = gJsvm.contexts.find(self);
    return it != gJsvm.contexts.end() ? it->second.nameRetained : nullptr;
}

void HookJSContextSetName(void *self, void *, void *val)
{
    GuestX18Guard g;
    GuestSceneCalls calls;
    if (val) calls.callObject(val, "retain");
    void *old = nullptr;
    {
        std::lock_guard<std::mutex> lock(gJsvm.mutex);
        auto it = gJsvm.contexts.find(self);
        if (it != gJsvm.contexts.end()) {
            old = it->second.nameRetained;
            it->second.nameRetained = val;
        }
    }
    if (old) calls.callObject(old, "release");
}

void HookJSContextDealloc(void *self, void *sel)
{
    GuestX18Guard x18Guard;
    JsvmContextEntry entry {};
    std::vector<JSVM_Ref> refsToDelete;
    std::vector<std::unique_ptr<JsvmBlockBinding>> bindingsToFree;
    std::vector<std::unique_ptr<JsvmExportMethodBinding>> exportBindingsToFree;
    std::vector<void *> exportedObjsToRelease;
    {
        std::lock_guard<std::mutex> lock(gJsvm.mutex);
        auto it = gJsvm.contexts.find(self);
        if (it != gJsvm.contexts.end()) {
            entry = it->second;
            gJsvm.contexts.erase(it);
        }
        if (entry.env) {
            auto bit = gJsvm.envBindings.find(entry.env);
            if (bit != gJsvm.envBindings.end()) {
                bindingsToFree = std::move(bit->second);
                gJsvm.envBindings.erase(bit);
            }
            auto ebit = gJsvm.envExportBindings.find(entry.env);
            if (ebit != gJsvm.envExportBindings.end()) {
                exportBindingsToFree = std::move(ebit->second);
                gJsvm.envExportBindings.erase(ebit);
            }
            auto eoit = gJsvm.envExportedObjs.find(entry.env);
            if (eoit != gJsvm.envExportedObjs.end()) {
                exportedObjsToRelease = std::move(eoit->second);
                gJsvm.envExportedObjs.erase(eoit);
            }
        }
        for (auto &kv : gJsvm.values) {
            if (kv.second.context == self) {
                if (kv.second.jsRef) {
                    refsToDelete.push_back(kv.second.jsRef);
                    kv.second.jsRef = nullptr;
                }
                kv.second.refEnv = nullptr;
                kv.second.refVm = nullptr;
                kv.second.context = nullptr;
            }
        }
    }
    if (entry.env && entry.vm) {
        RunOnJsvmHostThread([&] {
            JSVM_VMScope vmScope = nullptr;
            if (gJsvmApi.OpenVMScope(entry.vm, &vmScope) == JSVM_OK) {
                if (!refsToDelete.empty()) {
                    JSVM_EnvScope envScope = nullptr;
                    if (gJsvmApi.OpenEnvScope(entry.env, &envScope) == JSVM_OK) {
                        for (JSVM_Ref ref : refsToDelete) {
                            gJsvmApi.DeleteReference(entry.env, ref);
                        }
                        gJsvmApi.CloseEnvScope(entry.env, envScope);
                    }
                }
                gJsvmApi.DestroyEnv(entry.env);
                gJsvmApi.CloseVMScope(entry.vm, vmScope);
            }
        });
    }
    for (auto &b : bindingsToFree) {
        if (b && b->blockCopied) {
            ReleaseJsvmGuestBlock(b->blockCopied);
            b->blockCopied = nullptr;
        }
    }
    GuestSceneCalls calls;
    for (void *eo : exportedObjsToRelease) {
        if (eo) calls.callObject(eo, "release");
    }
    if (entry.exceptionRetained) calls.callObject(entry.exceptionRetained, "release");
    if (entry.exceptionHandlerRetained) ReleaseJsvmGuestBlock(entry.exceptionHandlerRetained);
    if (entry.nameRetained) calls.callObject(entry.nameRetained, "release");
    if (void *deallocImp = CurrentJsvmGuestState().nsObjectDealloc) {
        SyncCurrentGuestX18();
        reinterpret_cast<void (*)(void *, void *)>(deallocImp)(self, sel);
    }
}

void HookJSVirtualMachineNoop(void *, void *, void *, void *) {}

void *HookJSManagedValueInitWithValue(void *self, void *sel, void *jsVal)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    if (void *initImp = CurrentJsvmGuestState().nsObjectInit) {
        SyncCurrentGuestX18();
        self = reinterpret_cast<void *(*)(void *, void *)>(initImp)(self, sel);
    }
    if (self && jsVal) {
        calls.callObject(jsVal, "retain");
        std::lock_guard<std::mutex> lock(gJsvm.mutex);
        gJsvm.managedValues[self] = jsVal;
    }
    return self;
}

void *HookJSManagedValueInitWithValueOwner(void *self, void *sel, void *jsVal, void *)
{
    return HookJSManagedValueInitWithValue(self, sel, jsVal);
}

void *HookJSManagedValueWithValue(void *cls, void *, void *jsVal)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    void *alloc = calls.callObject(cls, "alloc");
    if (!alloc) return nullptr;
    void *inst = calls.callObjects(alloc, "initWithValue:", jsVal);
    return inst ? calls.callObject(inst, "autorelease") : nullptr;
}

void *HookJSManagedValueWithValueOwner(void *cls, void *sel, void *jsVal, void *)
{
    return HookJSManagedValueWithValue(cls, sel, jsVal);
}

void *HookJSManagedValueGetValue(void *self, void *)
{
    GuestX18Guard x18Guard;
    void *val = nullptr;
    {
        std::lock_guard<std::mutex> lock(gJsvm.mutex);
        auto it = gJsvm.managedValues.find(self);
        if (it != gJsvm.managedValues.end()) val = it->second;
    }
    if (!val) return nullptr;
    GuestSceneCalls calls;
    return calls.callObject(calls.callObject(val, "retain"), "autorelease");
}

void HookJSManagedValueDealloc(void *self, void *sel)
{
    GuestX18Guard x18Guard;
    void *val = nullptr;
    {
        std::lock_guard<std::mutex> lock(gJsvm.mutex);
        auto it = gJsvm.managedValues.find(self);
        if (it != gJsvm.managedValues.end()) {
            val = it->second;
            gJsvm.managedValues.erase(it);
        }
    }
    if (val) {
        GuestSceneCalls calls;
        calls.callObject(val, "release");
    }
    if (void *deallocImp = CurrentJsvmGuestState().nsObjectDealloc) {
        SyncCurrentGuestX18();
        reinterpret_cast<void (*)(void *, void *)>(deallocImp)(self, sel);
    }
}

void *ReplaceJscMethod(GuestSceneCalls &calls, void *cls, const char *selName, void *replacement)
{
    if (!cls || !replacement) return nullptr;
    using GetMethodFn = void *(*)(void *, void *);
    using GetImpFn = void *(*)(void *);
    using SetImpFn = void *(*)(void *, void *);
    const auto getMethod = reinterpret_cast<GetMethodFn>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto getImp = reinterpret_cast<GetImpFn>(GuestObjcRuntimeSymbol("_method_getImplementation"));
    const auto setImp = reinterpret_cast<SetImpFn>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!getMethod || !getImp || !setImp) return nullptr;
    void *method = getMethod(cls, calls.selector(selName));
    if (!method) return nullptr;
    const uint64_t orig = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(getImp(method)));
    if (!orig || orig == reinterpret_cast<uint64_t>(replacement)) return reinterpret_cast<void *>(orig);
    setImp(method, replacement);
    return reinterpret_cast<void *>(orig);
}

void *GetInstanceImp(GuestSceneCalls &calls, void *cls, const char *selName)
{
    using GetMethodFn = void *(*)(void *, void *);
    using GetImpFn = void *(*)(void *);
    const auto getMethod = reinterpret_cast<GetMethodFn>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto getImp = reinterpret_cast<GetImpFn>(GuestObjcRuntimeSymbol("_method_getImplementation"));
    if (!cls || !getMethod || !getImp) return nullptr;
    void *method = getMethod(cls, calls.selector(selName));
    if (!method) return nullptr;
    const uint64_t imp = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(getImp(method)));
    return reinterpret_cast<void *>(imp);
}

} // namespace

void PrewarmJsvmHostRuntime()
{
    if (!EnsureJsvmApiReady()) return;
    RunOnJsvmHostThread([] {
        if (!gHostJsvmVm && gJsvmApi.CreateVM) {
            JSVM_CreateVMOptions opts {};
            gJsvmApi.CreateVM(&opts, &gHostJsvmVm);
        }
    });
}

void EnsureJsvmBridgeInstalled(GuestSceneCalls &calls)
{
    if (!hm_guest_pac_is_stripped()) return;
    const uint64_t base = CurrentSession().g_guestBegin;
    {
        std::lock_guard<std::mutex> lock(gJsvm.mutex);
        auto it = gJsvm.guests.find(base);
        if (it != gJsvm.guests.end() && it->second.installed) return;
    }
    void *jsCtxCls = calls.getClass("JSContext");
    void *nsObjCls = calls.getClass("NSObject");
    if (!jsCtxCls || !nsObjCls) return;
    if (!EnsureJsvmApiReady()) return;

    void *initImp = GetInstanceImp(calls, nsObjCls, "init");
    void *deallocImp = GetInstanceImp(calls, nsObjCls, "dealloc");
    {
        std::lock_guard<std::mutex> lock(gJsvm.mutex);
        auto &gs = gJsvm.guests[base];
        gs.nsObjectInit = initImp;
        gs.nsObjectDealloc = deallocImp;
    }

    if (void *jsVmCls = calls.getClass("JSVirtualMachine")) {
        ReplaceJscMethod(calls, jsVmCls, "init", reinterpret_cast<void *>(&HookJSVirtualMachineInit));
        ReplaceJscMethod(calls, jsVmCls, "dealloc", reinterpret_cast<void *>(&HookJSVirtualMachineDealloc));
        ReplaceJscMethod(calls, jsVmCls, "addManagedReference:withOwner:", reinterpret_cast<void *>(&HookJSVirtualMachineNoop));
        ReplaceJscMethod(calls, jsVmCls, "removeManagedReference:withOwner:", reinterpret_cast<void *>(&HookJSVirtualMachineNoop));
    }

    if (void *jsManagedCls = calls.getClass("JSManagedValue")) {
        ReplaceJscMethod(calls, jsManagedCls, "initWithValue:", reinterpret_cast<void *>(&HookJSManagedValueInitWithValue));
        ReplaceJscMethod(calls, jsManagedCls, "initWithValue:andOwner:", reinterpret_cast<void *>(&HookJSManagedValueInitWithValueOwner));
        ReplaceJscMethod(calls, jsManagedCls, "value", reinterpret_cast<void *>(&HookJSManagedValueGetValue));
        ReplaceJscMethod(calls, jsManagedCls, "dealloc", reinterpret_cast<void *>(&HookJSManagedValueDealloc));
        if (void *jsManagedMeta = calls.getObjectClass(jsManagedCls)) {
            ReplaceJscMethod(calls, jsManagedMeta, "managedValueWithValue:", reinterpret_cast<void *>(&HookJSManagedValueWithValue));
            ReplaceJscMethod(calls, jsManagedMeta, "managedValueWithValue:andOwner:", reinterpret_cast<void *>(&HookJSManagedValueWithValueOwner));
        }
    }

    ReplaceJscMethod(calls, jsCtxCls, "init", reinterpret_cast<void *>(&HookJSContextInit));
    ReplaceJscMethod(calls, jsCtxCls, "initWithVirtualMachine:", reinterpret_cast<void *>(&HookJSContextInitWithVM));
    ReplaceJscMethod(calls, jsCtxCls, "evaluateScript:", reinterpret_cast<void *>(&HookJSContextEvaluateScript));
    ReplaceJscMethod(calls, jsCtxCls, "evaluateScript:withSourceURL:", reinterpret_cast<void *>(&HookJSContextEvaluateScriptWithURL));
    ReplaceJscMethod(calls, jsCtxCls, "setObject:forKeyedSubscript:", reinterpret_cast<void *>(&HookJSContextSetObjectForKeyedSubscript));
    ReplaceJscMethod(calls, jsCtxCls, "objectForKeyedSubscript:", reinterpret_cast<void *>(&HookJSContextObjectForKeyedSubscript));
    ReplaceJscMethod(calls, jsCtxCls, "globalObject", reinterpret_cast<void *>(&HookJSContextGlobalObject));
    ReplaceJscMethod(calls, jsCtxCls, "exception", reinterpret_cast<void *>(&HookJSContextException));
    ReplaceJscMethod(calls, jsCtxCls, "setException:", reinterpret_cast<void *>(&HookJSContextSetException));
    ReplaceJscMethod(calls, jsCtxCls, "exceptionHandler", reinterpret_cast<void *>(&HookJSContextExceptionHandler));
    ReplaceJscMethod(calls, jsCtxCls, "setExceptionHandler:", reinterpret_cast<void *>(&HookJSContextSetExceptionHandler));
    ReplaceJscMethod(calls, jsCtxCls, "name", reinterpret_cast<void *>(&HookJSContextName));
    ReplaceJscMethod(calls, jsCtxCls, "setName:", reinterpret_cast<void *>(&HookJSContextSetName));
    ReplaceJscMethod(calls, jsCtxCls, "dealloc", reinterpret_cast<void *>(&HookJSContextDealloc));
    if (void *jsCtxMeta = calls.getObjectClass(jsCtxCls)) {
        ReplaceJscMethod(calls, jsCtxMeta, "currentContext", reinterpret_cast<void *>(&HookJSContextCurrentContext));
        ReplaceJscMethod(calls, jsCtxMeta, "currentArguments", reinterpret_cast<void *>(&HookJSContextCurrentArguments));
    }

    if (void *jsValCls = calls.getClass("JSValue")) {
        void *jsValMeta = calls.getObjectClass(jsValCls);
        if (jsValMeta) {
            ReplaceJscMethod(calls, jsValMeta, "valueWithNewObjectInContext:", reinterpret_cast<void *>(&HookJSValueWithNewObject));
            ReplaceJscMethod(calls, jsValMeta, "valueWithNewArrayInContext:", reinterpret_cast<void *>(&HookJSValueWithNewArray));
            ReplaceJscMethod(calls, jsValMeta, "valueWithObject:inContext:", reinterpret_cast<void *>(&HookJSValueWithObject));
            ReplaceJscMethod(calls, jsValMeta, "valueWithBool:inContext:", reinterpret_cast<void *>(&HookJSValueWithBool));
            ReplaceJscMethod(calls, jsValMeta, "valueWithDouble:inContext:", reinterpret_cast<void *>(&HookJSValueWithDouble));
            ReplaceJscMethod(calls, jsValMeta, "valueWithInt32:inContext:", reinterpret_cast<void *>(&HookJSValueWithInt32));
            ReplaceJscMethod(calls, jsValMeta, "valueWithUInt32:inContext:", reinterpret_cast<void *>(&HookJSValueWithUInt32));
            ReplaceJscMethod(calls, jsValMeta, "valueWithNullInContext:", reinterpret_cast<void *>(&HookJSValueWithNull));
            ReplaceJscMethod(calls, jsValMeta, "valueWithUndefinedInContext:", reinterpret_cast<void *>(&HookJSValueWithUndefined));
            ReplaceJscMethod(calls, jsValMeta, "valueWithNewErrorFromMessage:inContext:", reinterpret_cast<void *>(&HookJSValueWithNewErrorFromMessage));
            ReplaceJscMethod(calls, jsValMeta, "valueWithNewPromiseResolvedWithResult:inContext:", reinterpret_cast<void *>(&HookJSValueWithNewPromiseResolved));
            ReplaceJscMethod(calls, jsValMeta, "valueWithNewPromiseRejectedWithReason:inContext:", reinterpret_cast<void *>(&HookJSValueWithNewPromiseRejected));
        }
    }

    EnsureHMValueClass(calls);
    {
        std::lock_guard<std::mutex> lock(gJsvm.mutex);
        gJsvm.guests[base].installed = true;
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosJSVM",
        "Installed direct JSContext/JSValue -> HarmonyOS V8 JSVM bridge jsCtxCls=%{public}p", jsCtxCls);
}

} // namespace hm::probe
#else
namespace hm::probe {
void PrewarmJsvmHostRuntime() {}
void EnsureJsvmBridgeInstalled(GuestSceneCalls &) {}
} // namespace hm::probe
#endif
