//! C ABI exports for the HarmonyOS on-device Installer native NAPI bridge.

pub mod engine;

use engine::OhosInstallerEngine;
use serde_json::json;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::path::PathBuf;

fn cstr(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(ptr).to_string_lossy().into_owned() }
}

fn into_cstr(s: String) -> *mut c_char {
    let clean = s.replace('\0', " ");
    CString::new(clean)
        .unwrap_or_else(|_| CString::new("{}").unwrap())
        .into_raw()
}

fn ok_json(data: serde_json::Value) -> *mut c_char {
    into_cstr(json!({ "ok": true, "data": data }).to_string())
}

fn err_json(msg: impl Into<String>) -> *mut c_char {
    into_cstr(json!({ "ok": false, "error": msg.into() }).to_string())
}

/// Free a C string allocated by `hm_ohos_inst_*`.
///
/// # Safety
/// `ptr` must be null or a pointer previously returned by an `hm_ohos_inst_*`
/// function in this library and freed at most once.
#[no_mangle]
pub unsafe extern "C" fn hm_ohos_inst_free_str(ptr: *mut c_char) {
    if !ptr.is_null() {
        unsafe {
            let _ = CString::from_raw(ptr);
        }
    }
}

#[no_mangle]
pub extern "C" fn hm_ohos_inst_init(
    files_dir: *const c_char,
    templates_dir: *const c_char,
) -> *mut c_char {
    let fd = PathBuf::from(cstr(files_dir));
    let td = PathBuf::from(cstr(templates_dir));
    match OhosInstallerEngine::init(fd, td) {
        Ok(eng) => ok_json(serde_json::to_value(eng.get_snapshot()).unwrap_or_default()),
        Err(e) => err_json(e),
    }
}

#[no_mangle]
pub extern "C" fn hm_ohos_inst_get_snapshot() -> *mut c_char {
    match OhosInstallerEngine::get() {
        Ok(eng) => ok_json(serde_json::to_value(eng.get_snapshot()).unwrap_or_default()),
        Err(e) => err_json(e),
    }
}

#[no_mangle]
pub extern "C" fn hm_ohos_inst_connect_hdc(addr: *const c_char) -> *mut c_char {
    let a = cstr(addr);
    match OhosInstallerEngine::get().and_then(|eng| eng.connect_device(&a)) {
        Ok(dev) => ok_json(serde_json::to_value(dev).unwrap_or_default()),
        Err(e) => err_json(e),
    }
}

#[no_mangle]
pub extern "C" fn hm_ohos_inst_start_huawei_sign() -> *mut c_char {
    match OhosInstallerEngine::get().and_then(|eng| eng.start_huawei_auto_sign()) {
        Ok(()) => ok_json(json!({ "started": true })),
        Err(e) => err_json(e),
    }
}

#[no_mangle]
pub extern "C" fn hm_ohos_inst_cancel_huawei_sign() -> *mut c_char {
    match OhosInstallerEngine::get() {
        Ok(eng) => {
            eng.cancel_huawei_auth();
            ok_json(json!({ "cancelled": true }))
        }
        Err(e) => err_json(e),
    }
}

#[no_mangle]
pub extern "C" fn hm_ohos_inst_import_signing(
    p12: *const c_char,
    cer: *const c_char,
    p7b: *const c_char,
    password: *const c_char,
    alias: *const c_char,
) -> *mut c_char {
    let p12 = cstr(p12);
    let cer = cstr(cer);
    let p7b = cstr(p7b);
    let password = cstr(password);
    let alias = cstr(alias);
    match OhosInstallerEngine::get()
        .and_then(|eng| eng.import_signing_files(&p12, &cer, &p7b, &password, &alias))
    {
        Ok(msg) => ok_json(json!({ "message": msg })),
        Err(e) => err_json(e),
    }
}

#[no_mangle]
pub extern "C" fn hm_ohos_inst_start_import_ipsw(ipsw_path: *const c_char) -> *mut c_char {
    let path = cstr(ipsw_path);
    match OhosInstallerEngine::get().and_then(|eng| eng.start_import_ipsw_and_install_env(path)) {
        Ok(()) => ok_json(json!({ "started": true })),
        Err(e) => err_json(e),
    }
}

#[no_mangle]
pub extern "C" fn hm_ohos_inst_start_install_env() -> *mut c_char {
    match OhosInstallerEngine::get().and_then(|eng| eng.start_install_env_only()) {
        Ok(()) => ok_json(json!({ "started": true })),
        Err(e) => err_json(e),
    }
}

#[no_mangle]
pub extern "C" fn hm_ohos_inst_start_update_runtime() -> *mut c_char {
    match OhosInstallerEngine::get().and_then(|eng| eng.start_update_runtime()) {
        Ok(()) => ok_json(json!({ "started": true })),
        Err(e) => err_json(e),
    }
}

#[no_mangle]
pub extern "C" fn hm_ohos_inst_start_install_ipa(
    ipa_path: *const c_char,
    launch: bool,
) -> *mut c_char {
    let path = cstr(ipa_path);
    match OhosInstallerEngine::get().and_then(|eng| eng.start_install_ipa(path, launch)) {
        Ok(()) => ok_json(json!({ "started": true })),
        Err(e) => err_json(e),
    }
}

#[no_mangle]
pub extern "C" fn hm_ohos_inst_start_extract_system_apps(ipsw_path: *const c_char) -> *mut c_char {
    let path = cstr(ipsw_path);
    match OhosInstallerEngine::get().and_then(|eng| eng.start_extract_system_apps(path)) {
        Ok(()) => ok_json(json!({ "started": true })),
        Err(e) => err_json(e),
    }
}

#[no_mangle]
pub extern "C" fn hm_ohos_inst_start_install_system_apps(
    ids_csv: *const c_char,
    force_reinstall: bool,
    launch_home: bool,
) -> *mut c_char {
    let csv = cstr(ids_csv);
    match OhosInstallerEngine::get()
        .and_then(|eng| eng.start_install_system_apps(csv, force_reinstall, launch_home))
    {
        Ok(()) => ok_json(json!({ "started": true })),
        Err(e) => err_json(e),
    }
}

#[no_mangle]
pub extern "C" fn hm_ohos_inst_start_prepare_simulator(
    ipsw_path: *const c_char,
    launch: bool,
) -> *mut c_char {
    let path = cstr(ipsw_path);
    match OhosInstallerEngine::get().and_then(|eng| eng.start_prepare_simulator(path, launch)) {
        Ok(()) => ok_json(json!({ "started": true })),
        Err(e) => err_json(e),
    }
}

#[no_mangle]
pub extern "C" fn hm_ohos_inst_launch_app(
    module_name: *const c_char,
    ability_name: *const c_char,
) -> *mut c_char {
    let m = cstr(module_name);
    let a = cstr(ability_name);
    match OhosInstallerEngine::get().and_then(|eng| eng.launch_app(&m, &a)) {
        Ok(out) => ok_json(json!({ "output": out })),
        Err(e) => err_json(e),
    }
}

#[no_mangle]
pub extern "C" fn hm_ohos_inst_uninstall_app(module_name: *const c_char) -> *mut c_char {
    let m = cstr(module_name);
    match OhosInstallerEngine::get().and_then(|eng| eng.uninstall_app(&m)) {
        Ok(out) => ok_json(json!({ "output": out })),
        Err(e) => err_json(e),
    }
}
