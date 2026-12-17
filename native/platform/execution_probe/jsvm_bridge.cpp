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

struct HMValueRecord {
    JsvmValKind kind = JsvmValKind::Undefined;
    bool boolVal = false;
    double numVal = NAN;
    std::string strVal;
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
};

struct JsvmBridgeGlobals {
    std::mutex mutex;
    std::unordered_map<uint64_t, JsvmGuestState> guests;
    std::unordered_map<void *, JsvmContextEntry> contexts;
    std::unordered_map<void *, HMValueRecord> values;
};

JsvmBridgeGlobals gJsvm;
JSVM_VM gHostJsvmVm = nullptr;

JsvmGuestState CurrentJsvmGuestState()
{
    const uint64_t base = CurrentSession().g_guestBegin;
    std::lock_guard<std::mutex> lock(gJsvm.mutex);
    auto it = gJsvm.guests.find(base);
    return it != gJsvm.guests.end() ? it->second : JsvmGuestState{};
}

struct JsvmHostWorker {
    std::mutex mutex;
    std::condition_variable cv;
    std::condition_variable doneCv;
    std::function<void()> pending;
    bool hasPending = false;
    bool done = false;
    bool started = false;
    std::thread::id threadId {};

    void EnsureStartedLocked() {
        if (started) return;
        started = true;
        std::thread([this] {
            {
                std::lock_guard<std::mutex> lock(mutex);
                threadId = std::this_thread::get_id();
            }
            for (;;) {
                std::function<void()> task;
                {
                    std::unique_lock<std::mutex> lock(mutex);
                    cv.wait(lock, [this] { return hasPending; });
                    task = std::move(pending);
                    hasPending = false;
                }
                if (task) task();
                {
                    std::lock_guard<std::mutex> lock(mutex);
                    done = true;
                }
                doneCv.notify_one();
            }
        }).detach();
    }

    void RunSync(std::function<void()> task) {
        if (!task) return;
        {
            std::lock_guard<std::mutex> lock(mutex);
            if (started && std::this_thread::get_id() == threadId) {
                task();
                return;
            }
        }
        static std::mutex callSerializeMutex;
        std::lock_guard<std::mutex> callLock(callSerializeMutex);
        std::unique_lock<std::mutex> lock(mutex);
        EnsureStartedLocked();
        pending = std::move(task);
        hasPending = true;
        done = false;
        cv.notify_one();
        doneCv.wait(lock, [this] { return done; });
    }
};

JsvmHostWorker gJsvmWorker;

void RunOnJsvmHostThread(std::function<void()> task)
{
    gJsvmWorker.RunSync(std::move(task));
}

struct HostVal {
    enum class Type : uint8_t { Undefined, Null, Bool, Number, String, Array, Dict, Ref };
    Type type = Type::Undefined;
    bool boolVal = false;
    double numVal = 0.0;
    std::string strVal;
    JSVM_Ref jsRef = nullptr;
    JSVM_Env refEnv = nullptr;
    std::vector<HostVal> arrayItems;
    std::vector<std::pair<std::string, HostVal>> dictItems;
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
HostVal MarshalGuestObjToHost(GuestSceneCalls &calls, void *obj, JSVM_Env targetEnv, int depth = 0);
bool HostValToJsvmValue(JSVM_Env env, const HostVal &hv, JSVM_Value &outVal);
HMValueRecord JsvmValueToRecord(const JsvmContextEntry &entry, JSVM_Value val);
void *MaterializeRecordToGuest(GuestSceneCalls &calls, void *jsContext, HMValueRecord rec);
std::string ReadJsvmExceptionMessage(JSVM_Env env);
void RecordJsvmExceptionMessage(GuestSceneCalls &calls, void *jsContext, const std::string &errMsg);

void *ConvertJsvmRefToGuestObject(GuestSceneCalls &calls, const HMValueRecord &r)
{
    if (!r.jsRef || !r.refVm || !r.refEnv) return nullptr;
    std::string jsonStr;
    RunOnJsvmHostThread([&] {
        JSVM_VMScope vmScope = nullptr;
        if (gJsvmApi.OpenVMScope(r.refVm, &vmScope) != JSVM_OK) return;
        JSVM_EnvScope envScope = nullptr;
        if (gJsvmApi.OpenEnvScope(r.refEnv, &envScope) == JSVM_OK) {
            JSVM_HandleScope hs = nullptr;
            gJsvmApi.OpenHandleScope(r.refEnv, &hs);
            JSVM_Value val = nullptr;
            if (gJsvmApi.GetReferenceValue(r.refEnv, r.jsRef, &val) == JSVM_OK && val) {
                JSVM_Value jsonVal = nullptr;
                if (gJsvmApi.JsonStringify(r.refEnv, val, &jsonVal) == JSVM_OK && jsonVal) {
                    jsonStr = JsvmValueToUtf8(r.refEnv, jsonVal);
                } else {
                    JSVM_Value ignoredExc = nullptr;
                    gJsvmApi.GetAndClearLastException(r.refEnv, &ignoredExc);
                }
            }
            if (hs) gJsvmApi.CloseHandleScope(r.refEnv, hs);
            gJsvmApi.CloseEnvScope(r.refEnv, envScope);
        }
        gJsvmApi.CloseVMScope(r.refVm, vmScope);
    });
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
            JSVM_VMScope vmScope = nullptr;
            if (gJsvmApi.OpenVMScope(refVm, &vmScope) == JSVM_OK) {
                JSVM_EnvScope envScope = nullptr;
                if (gJsvmApi.OpenEnvScope(refEnv, &envScope) == JSVM_OK) {
                    gJsvmApi.DeleteReference(refEnv, refToDelete);
                    gJsvmApi.CloseEnvScope(refEnv, envScope);
                }
                gJsvmApi.CloseVMScope(refVm, vmScope);
            }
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
    if (r.jsRef) {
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
        JSVM_VMScope vmScope = nullptr;
        if (gJsvmApi.OpenVMScope(entry.vm, &vmScope) == JSVM_OK) {
            JSVM_EnvScope envScope = nullptr;
            if (gJsvmApi.OpenEnvScope(entry.env, &envScope) == JSVM_OK) {
                JSVM_HandleScope hs = nullptr;
                gJsvmApi.OpenHandleScope(entry.env, &hs);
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
                if (hs) gJsvmApi.CloseHandleScope(entry.env, hs);
                gJsvmApi.CloseEnvScope(entry.env, envScope);
            }
            gJsvmApi.CloseVMScope(entry.vm, vmScope);
        }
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
    const HostVal hv = MarshalGuestObjToHost(calls, obj, entry.env);

    RunOnJsvmHostThread([&] {
        JSVM_VMScope vmScope = nullptr;
        if (gJsvmApi.OpenVMScope(entry.vm, &vmScope) != JSVM_OK) return;
        JSVM_EnvScope envScope = nullptr;
        if (gJsvmApi.OpenEnvScope(entry.env, &envScope) == JSVM_OK) {
            JSVM_HandleScope hs = nullptr;
            gJsvmApi.OpenHandleScope(entry.env, &hs);
            JSVM_Value recv = nullptr;
            JSVM_Value val = nullptr;
            if (gJsvmApi.GetReferenceValue(entry.env, r.jsRef, &recv) == JSVM_OK && recv &&
                HostValToJsvmValue(entry.env, hv, val) && val) {
                JSVM_Status st = isNumKey
                    ? gJsvmApi.SetElement(entry.env, recv, idx, val)
                    : gJsvmApi.SetNamedProperty(entry.env, recv, keyStr.c_str(), val);
                if (st != JSVM_OK) {
                    JSVM_Value exc = nullptr;
                    gJsvmApi.GetAndClearLastException(entry.env, &exc);
                }
            }
            if (hs) gJsvmApi.CloseHandleScope(entry.env, hs);
            gJsvmApi.CloseEnvScope(entry.env, envScope);
        }
        gJsvmApi.CloseVMScope(entry.vm, vmScope);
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
        JSVM_VMScope vmScope = nullptr;
        if (gJsvmApi.OpenVMScope(entry.vm, &vmScope) == JSVM_OK) {
            JSVM_EnvScope envScope = nullptr;
            if (gJsvmApi.OpenEnvScope(entry.env, &envScope) == JSVM_OK) {
                JSVM_HandleScope hs = nullptr;
                gJsvmApi.OpenHandleScope(entry.env, &hs);
                JSVM_Value recv = nullptr;
                JSVM_Value elem = nullptr;
                if (gJsvmApi.GetReferenceValue(entry.env, r.jsRef, &recv) == JSVM_OK && recv &&
                    gJsvmApi.GetElement(entry.env, recv, static_cast<uint32_t>(idx), &elem) == JSVM_OK && elem) {
                    outRec = JsvmValueToRecord(entry, elem);
                    ok = true;
                }
                if (hs) gJsvmApi.CloseHandleScope(entry.env, hs);
                gJsvmApi.CloseEnvScope(entry.env, envScope);
            }
            gJsvmApi.CloseVMScope(entry.vm, vmScope);
        }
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
    const HostVal hv = MarshalGuestObjToHost(calls, obj, entry.env);

    RunOnJsvmHostThread([&] {
        JSVM_VMScope vmScope = nullptr;
        if (gJsvmApi.OpenVMScope(entry.vm, &vmScope) != JSVM_OK) return;
        JSVM_EnvScope envScope = nullptr;
        if (gJsvmApi.OpenEnvScope(entry.env, &envScope) == JSVM_OK) {
            JSVM_HandleScope hs = nullptr;
            gJsvmApi.OpenHandleScope(entry.env, &hs);
            JSVM_Value recv = nullptr;
            JSVM_Value val = nullptr;
            if (gJsvmApi.GetReferenceValue(entry.env, r.jsRef, &recv) == JSVM_OK && recv &&
                HostValToJsvmValue(entry.env, hv, val) && val) {
                gJsvmApi.SetElement(entry.env, recv, static_cast<uint32_t>(idx), val);
            }
            if (hs) gJsvmApi.CloseHandleScope(entry.env, hs);
            gJsvmApi.CloseEnvScope(entry.env, envScope);
        }
        gJsvmApi.CloseVMScope(entry.vm, vmScope);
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
        JSVM_VMScope vmScope = nullptr;
        if (gJsvmApi.OpenVMScope(r.refVm, &vmScope) == JSVM_OK) {
            JSVM_EnvScope envScope = nullptr;
            if (gJsvmApi.OpenEnvScope(r.refEnv, &envScope) == JSVM_OK) {
                JSVM_HandleScope hs = nullptr;
                gJsvmApi.OpenHandleScope(r.refEnv, &hs);
                JSVM_Value recv = nullptr;
                if (gJsvmApi.GetReferenceValue(r.refEnv, r.jsRef, &recv) == JSVM_OK && recv) {
                    gJsvmApi.HasNamedProperty(r.refEnv, recv, propName.c_str(), &has);
                }
                if (hs) gJsvmApi.CloseHandleScope(r.refEnv, hs);
                gJsvmApi.CloseEnvScope(r.refEnv, envScope);
            }
            gJsvmApi.CloseVMScope(r.refVm, vmScope);
        }
    });
    return has;
}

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
                marshaledArgs.push_back(MarshalGuestObjToHost(calls, argObj, entry.env));
            }
        }
    }

    HMValueRecord outRec;
    bool ok = false;
    bool hadExc = false;
    std::string excMsg;
    RunOnJsvmHostThread([&] {
        JSVM_VMScope vmScope = nullptr;
        if (gJsvmApi.OpenVMScope(entry.vm, &vmScope) == JSVM_OK) {
            JSVM_EnvScope envScope = nullptr;
            if (gJsvmApi.OpenEnvScope(entry.env, &envScope) == JSVM_OK) {
                JSVM_HandleScope hs = nullptr;
                gJsvmApi.OpenHandleScope(entry.env, &hs);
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
                            if (!HostValToJsvmValue(entry.env, hv, jv) || !jv) {
                                gJsvmApi.GetUndefined(entry.env, &jv);
                            }
                            argv.push_back(jv);
                        }
                        JSVM_Value resultVal = nullptr;
                        const JSVM_Status st = gJsvmApi.CallFunction(
                            entry.env, recv, func, argv.size(), argv.empty() ? nullptr : argv.data(), &resultVal);
                        if (st == JSVM_OK && resultVal) {
                            outRec = JsvmValueToRecord(entry, resultVal);
                            ok = true;
                        } else {
                            excMsg = ReadJsvmExceptionMessage(entry.env);
                            hadExc = true;
                        }
                    }
                }
                if (hs) gJsvmApi.CloseHandleScope(entry.env, hs);
                gJsvmApi.CloseEnvScope(entry.env, envScope);
            }
            gJsvmApi.CloseVMScope(entry.vm, vmScope);
        }
    });
    if (hadExc) RecordJsvmExceptionMessage(calls, r.context, excMsg);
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
                marshaledArgs.push_back(MarshalGuestObjToHost(calls, argObj, entry.env));
            }
        }
    }

    HMValueRecord outRec;
    bool ok = false;
    bool hadExc = false;
    std::string excMsg;
    RunOnJsvmHostThread([&] {
        JSVM_VMScope vmScope = nullptr;
        if (gJsvmApi.OpenVMScope(entry.vm, &vmScope) == JSVM_OK) {
            JSVM_EnvScope envScope = nullptr;
            if (gJsvmApi.OpenEnvScope(entry.env, &envScope) == JSVM_OK) {
                JSVM_HandleScope hs = nullptr;
                gJsvmApi.OpenHandleScope(entry.env, &hs);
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
                            if (!HostValToJsvmValue(entry.env, hv, jv) || !jv) {
                                gJsvmApi.GetUndefined(entry.env, &jv);
                            }
                            argv.push_back(jv);
                        }
                        JSVM_Value resultVal = nullptr;
                        const JSVM_Status st = gJsvmApi.CallFunction(
                            entry.env, undef, func, argv.size(), argv.empty() ? nullptr : argv.data(), &resultVal);
                        if (st == JSVM_OK && resultVal) {
                            outRec = JsvmValueToRecord(entry, resultVal);
                            ok = true;
                        } else {
                            excMsg = ReadJsvmExceptionMessage(entry.env);
                            hadExc = true;
                        }
                    }
                }
                if (hs) gJsvmApi.CloseHandleScope(entry.env, hs);
                gJsvmApi.CloseEnvScope(entry.env, envScope);
            }
            gJsvmApi.CloseVMScope(entry.vm, vmScope);
        }
    });
    if (hadExc) RecordJsvmExceptionMessage(calls, r.context, excMsg);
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
    addMethod(cls, calls.selector("valueForProperty:"), reinterpret_cast<void *>(&HMValObjectForKeyedSubscript), "@@:@");
    addMethod(cls, calls.selector("setValue:forProperty:"), reinterpret_cast<void *>(&HMValSetObjectForKeyedSubscript), "v@:@@");
    addMethod(cls, calls.selector("hasProperty:"), reinterpret_cast<void *>(&HMValHasProperty), "B@:@");
    addMethod(cls, calls.selector("invokeMethod:withArguments:"), reinterpret_cast<void *>(&HMValInvokeMethod), "@@:@@");
    addMethod(cls, calls.selector("callWithArguments:"), reinterpret_cast<void *>(&HMValCallWithArguments), "@@:@");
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

std::string ReadJsvmExceptionMessage(JSVM_Env env)
{
    JSVM_Value exc = nullptr;
    std::string errMsg = "JSVM execution error";
    if (gJsvmApi.GetAndClearLastException(env, &exc) == JSVM_OK && exc) {
        JSVM_Value msgProp = nullptr;
        if (gJsvmApi.GetNamedProperty(env, exc, "message", &msgProp) == JSVM_OK && msgProp) {
            JSVM_ValueType mt = JSVM_UNDEFINED;
            if (gJsvmApi.Typeof(env, msgProp, &mt) == JSVM_OK && mt == JSVM_STRING) {
                errMsg = JsvmValueToUtf8(env, msgProp);
            }
        } else {
            JSVM_Value coerced = nullptr;
            if (gJsvmApi.CoerceToString(env, exc, &coerced) == JSVM_OK && coerced) {
                errMsg = JsvmValueToUtf8(env, coerced);
            }
        }
    }
    return errMsg;
}

void RecordJsvmExceptionMessage(GuestSceneCalls &calls, void *jsContext, const std::string &errMsg)
{
    HMValueRecord errRec;
    errRec.kind = JsvmValKind::String;
    errRec.strVal = errMsg;
    errRec.objRetained = Utf8ToGuestNSString(calls, errMsg);
    void *errVal = CreateHMValue(calls, jsContext, std::move(errRec));
    if (errVal) calls.callObject(errVal, "retain");
    void *oldExc = nullptr;
    if (jsContext) {
        std::lock_guard<std::mutex> lock(gJsvm.mutex);
        auto it = gJsvm.contexts.find(jsContext);
        if (it != gJsvm.contexts.end()) {
            oldExc = it->second.exceptionRetained;
            it->second.exceptionRetained = errVal;
        }
    }
    if (oldExc) calls.callObject(oldExc, "release");
    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosJSVM",
        "JSVM exception: %{public}s", errMsg.c_str());
}

HostVal MarshalGuestObjToHost(GuestSceneCalls &calls, void *obj, JSVM_Env targetEnv, int depth)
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
    if (clsName && std::strstr(clsName, "Null")) {
        hv.type = HostVal::Type::Null;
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
                hv.arrayItems.push_back(MarshalGuestObjToHost(calls, elemObj, targetEnv, depth + 1));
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
                        MarshalGuestObjToHost(calls, vObj, targetEnv, depth + 1));
                }
            }
        }
        return hv;
    }
    hv.type = HostVal::Type::Undefined;
    return hv;
}

bool HostValToJsvmValue(JSVM_Env env, const HostVal &hv, JSVM_Value &outVal)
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
        case HostVal::Type::Array: {
            if (gJsvmApi.CreateArray(env, &outVal) != JSVM_OK || !outVal) return false;
            for (size_t i = 0; i < hv.arrayItems.size(); ++i) {
                JSVM_Value elemVal = nullptr;
                if (!HostValToJsvmValue(env, hv.arrayItems[i], elemVal) || !elemVal) {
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
                if (!HostValToJsvmValue(env, v, vVal) || !vVal) {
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

void *EvaluateWithJsvm(void *self, void *scriptObj)
{
    GuestSceneCalls calls;
    const auto entry = GetOrCreateJsvmContext(self);
    if (!entry.vm || !entry.env) return CreateUndefinedHMValue(calls, self);
    const std::string code = GuestNSStringToUtf8(calls, scriptObj);

    HMValueRecord outRec;
    bool ok = false;
    bool hadExc = false;
    std::string excMsg;
    RunOnJsvmHostThread([&] {
        JSVM_VMScope vmScope = nullptr;
        if (gJsvmApi.OpenVMScope(entry.vm, &vmScope) != JSVM_OK) return;
        JSVM_EnvScope envScope = nullptr;
        if (gJsvmApi.OpenEnvScope(entry.env, &envScope) != JSVM_OK) {
            gJsvmApi.CloseVMScope(entry.vm, vmScope);
            return;
        }
        JSVM_HandleScope handleScope = nullptr;
        gJsvmApi.OpenHandleScope(entry.env, &handleScope);

        JSVM_Value jsSrc = nullptr;
        JSVM_Script compiled = nullptr;
        JSVM_Value jsVal = nullptr;
        bool cacheRejected = false;
        JSVM_Status st = gJsvmApi.CreateStringUtf8(entry.env, code.data(), code.size(), &jsSrc);
        if (st == JSVM_OK) {
            st = gJsvmApi.CompileScript(entry.env, jsSrc, nullptr, 0, false, &cacheRejected, &compiled);
        }
        if (st == JSVM_OK) {
            st = gJsvmApi.RunScript(entry.env, compiled, &jsVal);
        }
        if (st == JSVM_OK && jsVal) {
            outRec = JsvmValueToRecord(entry, jsVal);
            ok = true;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosJSVM",
                "Evaluated script len=%{public}zu via HarmonyOS V8 JSVM ok", code.size());
        } else {
            excMsg = ReadJsvmExceptionMessage(entry.env);
            hadExc = true;
        }

        if (handleScope) gJsvmApi.CloseHandleScope(entry.env, handleScope);
        gJsvmApi.CloseEnvScope(entry.env, envScope);
        gJsvmApi.CloseVMScope(entry.vm, vmScope);
    });
    if (hadExc) {
        RecordJsvmExceptionMessage(calls, self, excMsg);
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

void *HookJSContextEvaluateScriptWithURL(void *self, void *, void *scriptObj, void *)
{
    GuestX18Guard x18Guard;
    return EvaluateWithJsvm(self, scriptObj);
}

void HookJSContextSetObjectForKeyedSubscript(void *self, void *, void *obj, void *keyObj)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    const auto entry = GetOrCreateJsvmContext(self);
    if (!entry.vm || !entry.env || !keyObj) return;
    const std::string key = GuestNSStringToUtf8(calls, keyObj);
    if (key.empty()) return;

    const HostVal hv = MarshalGuestObjToHost(calls, obj, entry.env);
    RunOnJsvmHostThread([&] {
        JSVM_VMScope vmScope = nullptr;
        if (gJsvmApi.OpenVMScope(entry.vm, &vmScope) != JSVM_OK) return;
        JSVM_EnvScope envScope = nullptr;
        if (gJsvmApi.OpenEnvScope(entry.env, &envScope) == JSVM_OK) {
            JSVM_HandleScope hs = nullptr;
            gJsvmApi.OpenHandleScope(entry.env, &hs);
            JSVM_Value global = nullptr;
            JSVM_Value val = nullptr;
            if (gJsvmApi.GetGlobal(entry.env, &global) == JSVM_OK && global &&
                HostValToJsvmValue(entry.env, hv, val) && val) {
                gJsvmApi.SetNamedProperty(entry.env, global, key.c_str(), val);
            }
            if (hs) gJsvmApi.CloseHandleScope(entry.env, hs);
            gJsvmApi.CloseEnvScope(entry.env, envScope);
        }
        gJsvmApi.CloseVMScope(entry.vm, vmScope);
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
        JSVM_VMScope vmScope = nullptr;
        if (gJsvmApi.OpenVMScope(entry.vm, &vmScope) == JSVM_OK) {
            JSVM_EnvScope envScope = nullptr;
            if (gJsvmApi.OpenEnvScope(entry.env, &envScope) == JSVM_OK) {
                JSVM_HandleScope hs = nullptr;
                gJsvmApi.OpenHandleScope(entry.env, &hs);
                JSVM_Value global = nullptr;
                JSVM_Value val = nullptr;
                if (gJsvmApi.GetGlobal(entry.env, &global) == JSVM_OK && global &&
                    gJsvmApi.GetNamedProperty(entry.env, global, key.c_str(), &val) == JSVM_OK && val) {
                    outRec = JsvmValueToRecord(entry, val);
                    ok = true;
                }
                if (hs) gJsvmApi.CloseHandleScope(entry.env, hs);
                gJsvmApi.CloseEnvScope(entry.env, envScope);
            }
            gJsvmApi.CloseVMScope(entry.vm, vmScope);
        }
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
        JSVM_VMScope vmScope = nullptr;
        if (gJsvmApi.OpenVMScope(entry.vm, &vmScope) == JSVM_OK) {
            JSVM_EnvScope envScope = nullptr;
            if (gJsvmApi.OpenEnvScope(entry.env, &envScope) == JSVM_OK) {
                JSVM_HandleScope hs = nullptr;
                gJsvmApi.OpenHandleScope(entry.env, &hs);
                JSVM_Value global = nullptr;
                if (gJsvmApi.GetGlobal(entry.env, &global) == JSVM_OK && global) {
                    outRec = JsvmValueToRecord(entry, global);
                    ok = true;
                }
                if (hs) gJsvmApi.CloseHandleScope(entry.env, hs);
                gJsvmApi.CloseEnvScope(entry.env, envScope);
            }
            gJsvmApi.CloseVMScope(entry.vm, vmScope);
        }
    });
    return ok ? MaterializeRecordToGuest(calls, self, std::move(outRec)) : CreateUndefinedHMValue(calls, self);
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
        JSVM_VMScope vmScope = nullptr;
        if (gJsvmApi.OpenVMScope(entry.vm, &vmScope) == JSVM_OK) {
            JSVM_EnvScope envScope = nullptr;
            if (gJsvmApi.OpenEnvScope(entry.env, &envScope) == JSVM_OK) {
                JSVM_HandleScope hs = nullptr;
                gJsvmApi.OpenHandleScope(entry.env, &hs);
                JSVM_Value obj = nullptr;
                if (gJsvmApi.CreateObject(entry.env, &obj) == JSVM_OK && obj) {
                    outRec = JsvmValueToRecord(entry, obj);
                    ok = true;
                }
                if (hs) gJsvmApi.CloseHandleScope(entry.env, hs);
                gJsvmApi.CloseEnvScope(entry.env, envScope);
            }
            gJsvmApi.CloseVMScope(entry.vm, vmScope);
        }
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
        JSVM_VMScope vmScope = nullptr;
        if (gJsvmApi.OpenVMScope(entry.vm, &vmScope) == JSVM_OK) {
            JSVM_EnvScope envScope = nullptr;
            if (gJsvmApi.OpenEnvScope(entry.env, &envScope) == JSVM_OK) {
                JSVM_HandleScope hs = nullptr;
                gJsvmApi.OpenHandleScope(entry.env, &hs);
                JSVM_Value arr = nullptr;
                if (gJsvmApi.CreateArray(entry.env, &arr) == JSVM_OK && arr) {
                    outRec = JsvmValueToRecord(entry, arr);
                    ok = true;
                }
                if (hs) gJsvmApi.CloseHandleScope(entry.env, hs);
                gJsvmApi.CloseEnvScope(entry.env, envScope);
            }
            gJsvmApi.CloseVMScope(entry.vm, vmScope);
        }
    });
    return ok ? MaterializeRecordToGuest(calls, jsContext, std::move(outRec)) : CreateUndefinedHMValue(calls, jsContext);
}

void *HookJSValueWithObject(void *, void *, void *obj, void *jsContext)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    const auto entry = GetOrCreateJsvmContext(jsContext);
    if (!entry.vm || !entry.env) return CreateUndefinedHMValue(calls, jsContext);

    const HostVal hv = MarshalGuestObjToHost(calls, obj, entry.env);
    HMValueRecord outRec;
    bool ok = false;
    RunOnJsvmHostThread([&] {
        JSVM_VMScope vmScope = nullptr;
        if (gJsvmApi.OpenVMScope(entry.vm, &vmScope) == JSVM_OK) {
            JSVM_EnvScope envScope = nullptr;
            if (gJsvmApi.OpenEnvScope(entry.env, &envScope) == JSVM_OK) {
                JSVM_HandleScope hs = nullptr;
                gJsvmApi.OpenHandleScope(entry.env, &hs);
                JSVM_Value jv = nullptr;
                if (HostValToJsvmValue(entry.env, hv, jv) && jv) {
                    outRec = JsvmValueToRecord(entry, jv);
                    ok = true;
                }
                if (hs) gJsvmApi.CloseHandleScope(entry.env, hs);
                gJsvmApi.CloseEnvScope(entry.env, envScope);
            }
            gJsvmApi.CloseVMScope(entry.vm, vmScope);
        }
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
    rec.strVal = std::to_string(val);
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
    GuestSceneCalls calls;
    if (val) calls.callObject(val, "retain");
    void *old = nullptr;
    {
        std::lock_guard<std::mutex> lock(gJsvm.mutex);
        auto it = gJsvm.contexts.find(self);
        if (it != gJsvm.contexts.end()) {
            old = it->second.exceptionHandlerRetained;
            it->second.exceptionHandlerRetained = val;
        }
    }
    if (old) calls.callObject(old, "release");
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
    {
        std::lock_guard<std::mutex> lock(gJsvm.mutex);
        auto it = gJsvm.contexts.find(self);
        if (it != gJsvm.contexts.end()) {
            entry = it->second;
            gJsvm.contexts.erase(it);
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
    GuestSceneCalls calls;
    if (entry.exceptionRetained) calls.callObject(entry.exceptionRetained, "release");
    if (entry.exceptionHandlerRetained) calls.callObject(entry.exceptionHandlerRetained, "release");
    if (entry.nameRetained) calls.callObject(entry.nameRetained, "release");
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
