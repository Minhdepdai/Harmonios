#include <napi/native_api.h>
#include <hilog/log.h>
#include <string>

std::string RunMultiGuestKernelProbe();
std::string RunSignedAliasProbe();
std::string RunGuestSessionProbe();
#ifdef HM_CACHE_LEAF_PROBE
std::string RunAppleCacheLeafProbe();
#endif
#ifdef HM_MULTIGUEST_MACHO
std::string RunMachOGuestProbe();
#endif
#ifdef HM_CACHE_MEMORY_PROBE
std::string RunCacheMemoryProbe();
#endif
namespace {
struct Work { napi_deferred deferred; napi_async_work work; std::string result; };
void Execute(napi_env, void *data) {
    auto &work = *static_cast<Work *>(data);
    const auto kernel = RunMultiGuestKernelProbe();
    work.result = "{\"kernel\":" + kernel + ",\"signedCodeAlias\":" + RunSignedAliasProbe() + "}";
#ifdef HM_MULTIGUEST_MACHO
    work.result.pop_back();
    work.result += ",\"machoGuests\":" + RunMachOGuestProbe() + "}";
#endif
#ifdef HM_CACHE_LEAF_PROBE
    work.result.pop_back();
    work.result += ",\"appleCacheLeaf\":" + RunAppleCacheLeafProbe() + "}";
#endif
#ifdef HM_CACHE_MEMORY_PROBE
    work.result.pop_back();
    work.result += ",\"cacheMemory\":" + RunCacheMemoryProbe() + "}";
#endif
    work.result.pop_back();
    work.result += ",\"guestSessions\":" + RunGuestSessionProbe() + "}";
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "MultiGuestKernel", "%{public}s", work.result.c_str());
}
void Complete(napi_env env, napi_status status, void *data) {
    auto *work = static_cast<Work *>(data);
    napi_value value;
    napi_create_string_utf8(env, work->result.c_str(), work->result.size(), &value);
    if (status == napi_ok) napi_resolve_deferred(env, work->deferred, value);
    else napi_reject_deferred(env, work->deferred, value);
    napi_delete_async_work(env, work->work); delete work;
}
napi_value Run(napi_env env, napi_callback_info) {
    auto *work = new Work {};
    napi_value promise, name;
    napi_create_promise(env, &work->deferred, &promise);
    napi_create_string_utf8(env, "multi guest kernel check", NAPI_AUTO_LENGTH, &name);
    napi_create_async_work(env, nullptr, name, Execute, Complete, work, &work->work);
    napi_queue_async_work(env, work->work); return promise;
}
napi_value Init(napi_env env, napi_value exports) {
    napi_property_descriptor properties[] = {
        {"run", nullptr, Run, nullptr, nullptr, nullptr, napi_default, nullptr}
    };
    napi_define_properties(env, exports, 1, properties); return exports;
}
napi_module module = {.nm_version=1, .nm_flags=0, .nm_filename=nullptr,
    .nm_register_func=Init, .nm_modname="multiguest_kernel", .nm_priv=nullptr, .reserved={0}};
}
extern "C" __attribute__((constructor)) void RegisterMultiGuestKernel() { napi_module_register(&module); }
