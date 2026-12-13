#include <napi/native_api.h>
#include <hilog/log.h>
#include <functional>
#include <string>
#include <utility>
#include <vector>

extern "C" {
void hm_ohos_inst_free_str(char *ptr);
char *hm_ohos_inst_init(const char *files_dir, const char *templates_dir);
char *hm_ohos_inst_get_snapshot();
char *hm_ohos_inst_connect_hdc(const char *addr);
char *hm_ohos_inst_start_huawei_sign();
char *hm_ohos_inst_cancel_huawei_sign();
char *hm_ohos_inst_import_signing(
    const char *p12,
    const char *cer,
    const char *p7b,
    const char *password,
    const char *alias);
char *hm_ohos_inst_start_import_ipsw(const char *ipsw_path);
char *hm_ohos_inst_start_install_env();
char *hm_ohos_inst_start_update_runtime();
char *hm_ohos_inst_start_install_ipa(const char *ipa_path, bool launch);
char *hm_ohos_inst_start_extract_system_apps(const char *ipsw_path);
char *hm_ohos_inst_start_install_system_apps(const char *ids_csv, bool force_reinstall, bool launch_home);
char *hm_ohos_inst_start_prepare_simulator(const char *ipsw_path, bool launch);
char *hm_ohos_inst_launch_app(const char *module_name, const char *ability_name);
char *hm_ohos_inst_uninstall_app(const char *module_name);
}

namespace {

std::string ReadStringArg(napi_env env, napi_value val) {
    size_t len = 0;
    if (napi_get_value_string_utf8(env, val, nullptr, 0, &len) != napi_ok) {
        return "";
    }
    std::string out(len, '\0');
    if (len > 0) {
        napi_get_value_string_utf8(env, val, &out[0], len + 1, &len);
    }
    return out;
}

napi_value TakeRustString(napi_env env, char *ptr) {
    napi_value out = nullptr;
    if (!ptr) {
        napi_create_string_utf8(env, "{\"ok\":false,\"error\":\"null response\"}", NAPI_AUTO_LENGTH, &out);
        return out;
    }
    napi_create_string_utf8(env, ptr, NAPI_AUTO_LENGTH, &out);
    hm_ohos_inst_free_str(ptr);
    return out;
}

struct AsyncRustWork {
    napi_async_work work = nullptr;
    napi_deferred deferred = nullptr;
    std::function<char *()> fn;
    std::string result;
};

napi_value QueueAsyncRustString(napi_env env, const char *workName, std::function<char *()> fn) {
    auto *ctx = new AsyncRustWork();
    ctx->fn = std::move(fn);

    napi_value promise = nullptr;
    napi_create_promise(env, &ctx->deferred, &promise);
    napi_value name = nullptr;
    napi_create_string_utf8(env, workName, NAPI_AUTO_LENGTH, &name);
    napi_create_async_work(
        env,
        nullptr,
        name,
        [](napi_env, void *data) {
            auto *w = static_cast<AsyncRustWork *>(data);
            char *raw = w->fn();
            if (raw) {
                w->result.assign(raw);
                hm_ohos_inst_free_str(raw);
            } else {
                w->result = "{\"ok\":false,\"error\":\"null response\"}";
            }
        },
        [](napi_env env, napi_status, void *data) {
            auto *w = static_cast<AsyncRustWork *>(data);
            napi_value val = nullptr;
            napi_create_string_utf8(env, w->result.c_str(), w->result.size(), &val);
            napi_resolve_deferred(env, w->deferred, val);
            napi_delete_async_work(env, w->work);
            delete w;
        },
        ctx,
        &ctx->work);
    napi_queue_async_work(env, ctx->work);
    return promise;
}

napi_value NapiInit(napi_env env, napi_callback_info info) {
    size_t argc = 2;
    napi_value argv[2] = {nullptr, nullptr};
    napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
    std::string filesDir = argc >= 1 ? ReadStringArg(env, argv[0]) : "";
    std::string templatesDir = argc >= 2 ? ReadStringArg(env, argv[1]) : "";
    return QueueAsyncRustString(env, "hm_inst_init", [filesDir, templatesDir]() {
        return hm_ohos_inst_init(filesDir.c_str(), templatesDir.c_str());
    });
}

napi_value NapiGetSnapshot(napi_env env, napi_callback_info) {
    return QueueAsyncRustString(env, "hm_inst_get_snapshot", []() {
        return hm_ohos_inst_get_snapshot();
    });
}

napi_value NapiConnectHdc(napi_env env, napi_callback_info info) {
    size_t argc = 1;
    napi_value argv[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
    std::string addr = argc >= 1 ? ReadStringArg(env, argv[0]) : "";
    return QueueAsyncRustString(env, "hm_inst_connect_hdc", [addr]() {
        return hm_ohos_inst_connect_hdc(addr.c_str());
    });
}

napi_value NapiStartHuaweiSign(napi_env env, napi_callback_info) {
    return TakeRustString(env, hm_ohos_inst_start_huawei_sign());
}

napi_value NapiCancelHuaweiSign(napi_env env, napi_callback_info) {
    return TakeRustString(env, hm_ohos_inst_cancel_huawei_sign());
}

napi_value NapiImportSigning(napi_env env, napi_callback_info info) {
    size_t argc = 5;
    napi_value argv[5] = {};
    napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
    std::string p12 = argc >= 1 ? ReadStringArg(env, argv[0]) : "";
    std::string cer = argc >= 2 ? ReadStringArg(env, argv[1]) : "";
    std::string p7b = argc >= 3 ? ReadStringArg(env, argv[2]) : "";
    std::string pwd = argc >= 4 ? ReadStringArg(env, argv[3]) : "";
    std::string alias = argc >= 5 ? ReadStringArg(env, argv[4]) : "debugKey";
    return QueueAsyncRustString(env, "hm_inst_import_signing", [p12, cer, p7b, pwd, alias]() {
        return hm_ohos_inst_import_signing(
            p12.c_str(), cer.c_str(), p7b.c_str(), pwd.c_str(), alias.c_str());
    });
}

napi_value NapiStartImportIpsw(napi_env env, napi_callback_info info) {
    size_t argc = 1;
    napi_value argv[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
    std::string path = argc >= 1 ? ReadStringArg(env, argv[0]) : "";
    return TakeRustString(env, hm_ohos_inst_start_import_ipsw(path.c_str()));
}

napi_value NapiStartInstallEnv(napi_env env, napi_callback_info) {
    return TakeRustString(env, hm_ohos_inst_start_install_env());
}

napi_value NapiStartUpdateRuntime(napi_env env, napi_callback_info) {
    return TakeRustString(env, hm_ohos_inst_start_update_runtime());
}

napi_value NapiStartInstallIpa(napi_env env, napi_callback_info info) {
    size_t argc = 2;
    napi_value argv[2] = {nullptr, nullptr};
    napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
    std::string path = argc >= 1 ? ReadStringArg(env, argv[0]) : "";
    bool launch = true;
    if (argc >= 2) {
        napi_get_value_bool(env, argv[1], &launch);
    }
    return TakeRustString(env, hm_ohos_inst_start_install_ipa(path.c_str(), launch));
}

napi_value NapiStartExtractSystemApps(napi_env env, napi_callback_info info) {
    size_t argc = 1;
    napi_value argv[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
    std::string path = argc >= 1 ? ReadStringArg(env, argv[0]) : "";
    return TakeRustString(env, hm_ohos_inst_start_extract_system_apps(path.c_str()));
}

napi_value NapiStartInstallSystemApps(napi_env env, napi_callback_info info) {
    size_t argc = 3;
    napi_value argv[3] = {nullptr, nullptr, nullptr};
    napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
    std::string csv = argc >= 1 ? ReadStringArg(env, argv[0]) : "recommended";
    bool forceReinstall = false;
    bool launchHome = false;
    if (argc >= 2) {
        napi_get_value_bool(env, argv[1], &forceReinstall);
    }
    if (argc >= 3) {
        napi_get_value_bool(env, argv[2], &launchHome);
    }
    return TakeRustString(env, hm_ohos_inst_start_install_system_apps(csv.c_str(), forceReinstall, launchHome));
}

napi_value NapiStartPrepareSimulator(napi_env env, napi_callback_info info) {
    size_t argc = 2;
    napi_value argv[2] = {nullptr, nullptr};
    napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
    std::string path = argc >= 1 ? ReadStringArg(env, argv[0]) : "";
    bool launch = true;
    if (argc >= 2) {
        napi_get_value_bool(env, argv[1], &launch);
    }
    return TakeRustString(env, hm_ohos_inst_start_prepare_simulator(path.c_str(), launch));
}

napi_value NapiLaunchApp(napi_env env, napi_callback_info info) {
    size_t argc = 2;
    napi_value argv[2] = {nullptr, nullptr};
    napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
    std::string mod = argc >= 1 ? ReadStringArg(env, argv[0]) : "";
    std::string abil = argc >= 2 ? ReadStringArg(env, argv[1]) : "";
    return QueueAsyncRustString(env, "hm_inst_launch_app", [mod, abil]() {
        return hm_ohos_inst_launch_app(mod.c_str(), abil.c_str());
    });
}

napi_value NapiUninstallApp(napi_env env, napi_callback_info info) {
    size_t argc = 1;
    napi_value argv[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, argv, nullptr, nullptr);
    std::string mod = argc >= 1 ? ReadStringArg(env, argv[0]) : "";
    return QueueAsyncRustString(env, "hm_inst_uninstall_app", [mod]() {
        return hm_ohos_inst_uninstall_app(mod.c_str());
    });
}

napi_value RegisterModule(napi_env env, napi_value exports) {
    napi_property_descriptor desc[] = {
        {"init", nullptr, NapiInit, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"getSnapshot", nullptr, NapiGetSnapshot, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"connectHdc", nullptr, NapiConnectHdc, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"startHuaweiSign", nullptr, NapiStartHuaweiSign, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"cancelHuaweiSign", nullptr, NapiCancelHuaweiSign, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"importSigning", nullptr, NapiImportSigning, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"startImportIpsw", nullptr, NapiStartImportIpsw, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"startInstallEnv", nullptr, NapiStartInstallEnv, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"startUpdateRuntime", nullptr, NapiStartUpdateRuntime, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"startInstallIpa", nullptr, NapiStartInstallIpa, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"startExtractSystemApps", nullptr, NapiStartExtractSystemApps, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"startInstallSystemApps", nullptr, NapiStartInstallSystemApps, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"startPrepareSimulator", nullptr, NapiStartPrepareSimulator, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"launchApp", nullptr, NapiLaunchApp, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"uninstallApp", nullptr, NapiUninstallApp, nullptr, nullptr, nullptr, napi_default, nullptr},
    };
    napi_define_properties(env, exports, sizeof(desc) / sizeof(desc[0]), desc);
    return exports;
}

napi_module gInstallerModule = {
    1,
    0,
    nullptr,
    RegisterModule,
    "hm_installer",
    nullptr,
    {0},
};

} // namespace

extern "C" __attribute__((constructor)) void RegisterHmInstallerModule(void) {
    napi_module_register(&gInstallerModule);
}
