//! Helper binary to sign `ohos-installer/entry/build/default/outputs/default/entry-default-unsigned.hap`
//! using the cached Huawei developer OAuth session in `~/.harmonios-installer/signing/huawei-auth.json`
//! (or a pre-existing `.p12`/`.cer`/`.p7b` in `~/.harmonios-installer/installer-signing/`).

use harmonios_installer_native::huawei_sign::{execute_huawei_auto_sign, HuaweiEndpoints};
use harmonios_installer_native::native_sign::{
    decrypt_deveco_password, generate_keystore_and_csr, sign_hap_native,
};
use harmonios_converter::toolkit::hap_repack::SigningMaterial;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

fn main() -> Result<(), String> {
    if std::env::args().any(|a| a == "--dump-host-state") {
        let home = std::env::var("HOME").map_err(|e| e.to_string())?;
        let cfg_dir = PathBuf::from(&home).join(".ohos/config");
        let store_pwd = decrypt_deveco_password(
            &cfg_dir,
            "0000001B25A527D866B9B9A94D955722759823F9F9863302C0204BD65C3CAAAE0F30FAE8B2ECAAA110D6A7",
        )?;
        let key_pwd = decrypt_deveco_password(
            &cfg_dir,
            "0000001B2FA6DA062CEDD549407BC7B5BE390EBB342655227795B0D4F20FE86780E2001F897142115A5AEB",
        )?;
        let state = serde_json::json!({
            "hdcAddr": "127.0.0.1:37269",
            "targetBundle": "fun.oboard.harmonios",
            "keystoreFile": "/data/storage/el2/base/files/signing/host.p12",
            "keystorePwd": store_pwd,
            "keyAlias": "debugKey",
            "keyPwd": key_pwd,
            "appCertFile": "/data/storage/el2/base/files/signing/host.cer",
            "profileFile": "/data/storage/el2/base/files/signing/host.p7b",
            "signAlg": "SHA256withECDSA"
        });
        fs::write("/tmp/ohos_inst_state.json", serde_json::to_string_pretty(&state).unwrap())
            .map_err(|e| e.to_string())?;
        eprintln!("Wrote /tmp/ohos_inst_state.json");
        return Ok(());
    }
    let home = std::env::var("HOME").map_err(|e| e.to_string())?;
    let base = PathBuf::from(&home).join(".harmonios-installer");
    let signing_dir = base.join("installer-app-signing");
    fs::create_dir_all(&signing_dir).map_err(|e| e.to_string())?;

    // Copy cached Huawei auth token if present so no browser login is needed
    let src_auth = base.join("signing/huawei-auth.json");
    let dst_auth = signing_dir.join("huawei-auth.json");
    if src_auth.is_file() && !dst_auth.is_file() {
        let _ = fs::copy(&src_auth, &dst_auth);
    }

    let udid = std::env::var("HM_UDID")
        .unwrap_or_else(|_| "A003778CEF02B6DC23A4F8999480C4C91D293CAD7FA8074B0B0AD5C60BC3E391".into());
    let bundle = "fun.oboard.harmonios.installer";
    let p12_path = signing_dir.join("installer_debug.p12");
    let csr_path = signing_dir.join("installer_debug.csr");
    let key_alias = "debugKey";
    let key_pwd = "harmonios123456";
    let subject = "C=CN,O=Harmonios,OU=Debug,CN=Harmonios Installer Debug";

    let force_refresh = std::env::args().any(|a| a == "--refresh-cert")
        || std::env::var("HM_REFRESH_SIGNING").ok().as_deref() == Some("1");
    let unsigned = PathBuf::from("ohos-installer/entry/build/default/outputs/default/entry-default-unsigned.hap");
    let signed = PathBuf::from("ohos-installer/entry/build/default/outputs/default/entry-default-signed.hap");

    let cached_cer = signing_dir.join("harmonios-debug.cer");
    let cached_p7b = signing_dir.join("harmonios-debug.p7b");
    if !force_refresh && p12_path.is_file() && cached_cer.is_file() && cached_p7b.is_file() {
        let mat = SigningMaterial {
            keystore_file: p12_path.to_string_lossy().to_string(),
            keystore_pwd: key_pwd.to_string(),
            key_alias: key_alias.to_string(),
            key_pwd: key_pwd.to_string(),
            app_cert_file: cached_cer.to_string_lossy().to_string(),
            profile_file: cached_p7b.to_string_lossy().to_string(),
            sign_alg: "SHA256withECDSA".to_string(),
            compatible_version: 12,
        };
        match sign_hap_native(&mat, &unsigned, &signed) {
            Ok(()) => {
                eprintln!("Signed successfully (cached cert/profile): {}", signed.display());
                return Ok(());
            }
            Err(e) => {
                eprintln!("Cached signing material failed ({e}); refreshing via Huawei Cloud...");
            }
        }
    }

    let cancel = AtomicBool::new(false);
    let res = execute_huawei_auto_sign(
        &HuaweiEndpoints::production(),
        &signing_dir,
        &udid,
        bundle,
        false,
        Duration::from_secs(15),
        &cancel,
        |url| Err(format!("cached Huawei auth expired; manual browser login needed: {url}")),
        || {
            generate_keystore_and_csr(&p12_path, &csr_path, key_alias, key_pwd, subject)?;
            fs::read_to_string(&csr_path).map_err(|e| e.to_string())
        },
        |msg, pct| eprintln!("[{pct}%] {msg}"),
    )?;

    let mat = SigningMaterial {
        keystore_file: p12_path.to_string_lossy().to_string(),
        keystore_pwd: key_pwd.to_string(),
        key_alias: key_alias.to_string(),
        key_pwd: key_pwd.to_string(),
        app_cert_file: res.cer_path.to_string_lossy().to_string(),
        profile_file: res.p7b_path.to_string_lossy().to_string(),
        sign_alg: "SHA256withECDSA".to_string(),
        compatible_version: 12,
    };
    sign_hap_native(&mat, &unsigned, &signed)?;
    eprintln!("Signed successfully: {}", signed.display());
    Ok(())
}
