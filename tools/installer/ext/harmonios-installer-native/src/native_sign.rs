//! Java-free HarmonyOS signing for the desktop installer.
//!
//! Replaces every former `java -jar hap-sign-tool.jar` / `keytool` call with the
//! MIT-licensed pure-Rust [`hapsigner`](https://github.com/harmony-contrib/hapsigner-rs)
//! library (HAP signing block V2/V3, CMS/PKCS#7, fs-verity code signing for
//! `.abc` / `.so`, PKCS#12 + JKS keystores):
//! - `generate-keypair` + `generate-csr`  -> [`generate_keystore_and_csr`]
//! - `sign-app -mode localSign -signCode 1` -> [`sign_hap_native`]
//! - `keytool -exportcert` p12/cer pairing check -> [`verify_keystore_matches_cert`]
//!
//! It also decrypts DevEco Studio's machine-local encrypted keystore passwords
//! ([`decrypt_deveco_password`]), the same way Hvigor's `DecipherUtil` does, so
//! certificates created by DevEco can be used without re-typing the password.

use der::{Decode, Encode};
use hapsigner::{
    generate_csr, generate_key_pair_entry, parse_distinguished_name, public_key_from_der,
    ApplicationVerifier, CertificateSignatureAlgorithm, CsrParameters, HapSigner, InputFormat,
    IssuingKey, KeyPairParameters, KeySize, KeystoreFormat, Pkcs12Material, SignOptions,
    SigningAlgorithm, SigningKey, SigningMaterial as HsMaterial,
};
use harmonios_converter::toolkit::hap_repack::SigningMaterial;
use std::fs;
use std::path::Path;
use std::str::FromStr;

/// Sign an unsigned `.hap` / `.hsp` exactly like
/// `hap-sign-tool.jar sign-app -mode localSign -profileSigned 1 -signCode 1`.
pub fn sign_hap_native(m: &SigningMaterial, input: &Path, output: &Path) -> Result<(), String> {
    let keystore =
        fs::read(&m.keystore_file).map_err(|e| format!("读取密钥库 {} 失败: {e}", m.keystore_file))?;
    let cert = fs::read(&m.app_cert_file)
        .map_err(|e| format!("读取证书 {} 失败: {e}", m.app_cert_file))?;
    let profile = fs::read(&m.profile_file)
        .map_err(|e| format!("读取 Profile {} 失败: {e}", m.profile_file))?;
    let algorithm = SigningAlgorithm::from_str(if m.sign_alg.is_empty() {
        "SHA256withECDSA"
    } else {
        &m.sign_alg
    })
    .map_err(|e| format!("不支持的签名算法 {}: {e}", m.sign_alg))?;
    let key_pwd = if m.key_pwd.is_empty() { &m.keystore_pwd } else { &m.key_pwd };
    let alias = resolve_alias(&keystore, &m.keystore_pwd, &m.key_alias, key_pwd);
    let material = HsMaterial::from_pkcs12(Pkcs12Material {
        pkcs12: &keystore,
        store_password: &m.keystore_pwd,
        key_alias: &alias,
        key_password: key_pwd,
        app_certificate_chain: &cert,
        signed_profile: profile,
        algorithm,
    })
    .map_err(|e| map_keystore_error(e.to_string()))?;
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let options = SignOptions {
        compatible_version: if m.compatible_version == 0 { 12 } else { m.compatible_version },
        code_signing: true,
    };
    HapSigner::new(material, options)
        .sign_file(input, output)
        .map_err(|e| format!("签名 {} 失败: {e}", input.display()))
}

/// Verify a signed package with the same checks as official `verify-app`.
/// Returns the number of certificates in the embedded chain.
#[cfg_attr(not(test), allow(dead_code))]
pub fn verify_signed_package(path: &Path) -> Result<usize, String> {
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let report = ApplicationVerifier::new(&bytes)
        .verify(InputFormat::Zip)
        .map_err(|e| format!("验签失败: {e}"))?;
    if report.profile.is_none() {
        return Err("签名包中缺少 Profile".into());
    }
    Ok(report.certificates.len())
}

/// `generate-keypair -keyAlg ECC -keySize NIST-P-256` + `generate-csr -signAlg SHA256withECDSA`.
pub fn generate_keystore_and_csr(
    p12_path: &Path,
    csr_path: &Path,
    alias: &str,
    password: &str,
    subject: &str,
) -> Result<(), String> {
    if let Some(parent) = p12_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let keystore = generate_key_pair_entry(&KeyPairParameters {
        alias,
        size: KeySize::EccP256,
        key_password: password,
        store_password: password,
        format: KeystoreFormat::Pkcs12,
    })
    .map_err(|e| format!("生成密钥库失败: {e}"))?;
    fs::write(p12_path, &keystore).map_err(|e| format!("写入密钥库失败: {e}"))?;

    let key = SigningKey::from_keystore(&keystore, password, alias, password)
        .map_err(|e| format!("读取新密钥库失败: {e}"))?;
    let public_key = leaf_public_key_der(&key.cert_chain)?;
    let issuing = IssuingKey::from_pkcs8_der(&key.private_key_der)
        .map_err(|e| format!("解析私钥失败: {e}"))?;
    let csr_der = generate_csr(&CsrParameters {
        subject: parse_distinguished_name(subject).map_err(|e| format!("证书主题无效: {e}"))?,
        public_key: public_key_from_der(&public_key).map_err(|e| e.to_string())?,
        signing_key: &issuing,
        signature_algorithm: CertificateSignatureAlgorithm::EcdsaSha256,
    })
    .map_err(|e| format!("生成 CSR 失败: {e}"))?;
    let pem = hapsigner::certificate_request_pem(&csr_der).map_err(|e| e.to_string())?;
    fs::write(csr_path, pem).map_err(|e| format!("写入 CSR 失败: {e}"))?;
    Ok(())
}

/// Check that the private key in `keystore_file` belongs to the leaf certificate in
/// `cer_file` (replaces `keytool -exportcert` + public-key comparison).
pub fn verify_keystore_matches_cert(
    keystore_file: &Path,
    alias: &str,
    password: &str,
    key_password: &str,
    cer_file: &Path,
) -> Result<(), String> {
    let keystore = fs::read(keystore_file).map_err(|e| format!("读取密钥库失败: {e}"))?;
    let key_pwd = if key_password.is_empty() { password } else { key_password };
    let alias = resolve_alias(&keystore, password, alias, key_pwd);
    let key = SigningKey::from_keystore(&keystore, password, &alias, key_pwd)
        .map_err(|e| map_keystore_error(e.to_string()))?;
    let keystore_pub = leaf_public_key_der(&key.cert_chain)?;
    let cer = fs::read(cer_file).map_err(|e| format!("读取证书失败: {e}"))?;
    let chain = SigningKey::cert_chain_from_bytes(&cer).map_err(|e| format!("解析证书失败: {e}"))?;
    let cer_pub = leaf_public_key_der(&chain)?;
    if keystore_pub != cer_pub {
        return Err(
            "密钥库 (.p12) 与证书 (.cer) 不配套：请使用同一次生成/下载的 .p12 + .cer + .p7b".into(),
        );
    }
    Ok(())
}

/// Java's PKCS#12 `KeyStore` treats aliases case-insensitively (DevEco writes
/// `debugKey` in build-profile.json5 while the keystore stores `debugkey`).
fn resolve_alias(keystore: &[u8], store_pwd: &str, alias: &str, key_pwd: &str) -> String {
    match SigningKey::from_keystore(keystore, store_pwd, alias, key_pwd) {
        Err(hapsigner::SignError::KeyAliasNotFound { available, .. }) => available
            .iter()
            .find(|a| a.eq_ignore_ascii_case(alias))
            .or_else(|| if available.len() == 1 { available.first() } else { None })
            .cloned()
            .unwrap_or_else(|| alias.to_string()),
        _ => alias.to_string(),
    }
}

fn leaf_public_key_der(chain: &[Vec<u8>]) -> Result<Vec<u8>, String> {
    let leaf = chain.first().ok_or("证书链为空")?;
    let cert = x509_cert::Certificate::from_der(leaf).map_err(|e| format!("解析证书失败: {e}"))?;
    cert.tbs_certificate
        .subject_public_key_info
        .to_der()
        .map_err(|e| e.to_string())
}

fn map_keystore_error(raw: String) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("alias") {
        format!("密钥库中找不到指定别名 (Key Alias)：{raw}")
    } else if lower.contains("mac")
        || lower.contains("password")
        || lower.contains("decrypt")
        || lower.contains("pbes")
    {
        "密钥库 (.p12) 密码错误，请重新输入。".into()
    } else {
        format!("无法读取密钥库：{raw}")
    }
}

/// DevEco Studio stores keystore passwords encrypted with machine-local material
/// under `<config_dir>/material/{fd,ac,ce}`. This mirrors Hvigor's
/// `DecipherUtil.decryptPwd`: root key = PBKDF2-SHA256(xor(fd parts + component),
/// salt=ac, 10000, 16); work key = AES-128-GCM(root, ce); password =
/// AES-128-GCM(work key, hex ciphertext).
pub fn decrypt_deveco_password(config_dir: &Path, cipher_hex: &str) -> Result<String, String> {
    const COMPONENT: [u8; 16] = [
        49, 243, 9, 115, 214, 175, 91, 184, 211, 190, 177, 88, 101, 131, 192, 119,
    ];
    let hex = cipher_hex.trim();
    if hex.len() < 32 || hex.len() % 2 != 0 {
        return Err("DevEco 加密密码格式无效".into());
    }
    let material = config_dir.join("material");
    let read_single = |dir: &Path| -> Result<Vec<u8>, String> {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .map_err(|e| format!("找不到 DevEco 签名材料目录 {}: {e}", dir.display()))?
            .flatten()
            .filter(|e| e.file_name() != ".DS_Store")
            .collect();
        if entries.len() != 1 {
            return Err(format!("DevEco 签名材料目录 {} 内容异常", dir.display()));
        }
        fs::read(entries.remove(0).path()).map_err(|e| e.to_string())
    };
    let mut fd_parts: Vec<Vec<u8>> = Vec::new();
    let fd_dir = material.join("fd");
    let mut fd_entries: Vec<_> = fs::read_dir(&fd_dir)
        .map_err(|e| format!("找不到 DevEco 签名材料 {}: {e}", fd_dir.display()))?
        .flatten()
        .filter(|e| e.file_name() != ".DS_Store")
        .collect();
    // Node's readdirSync returns entries sorted by name; XOR is order-independent anyway.
    fd_entries.sort_by_key(|e| e.file_name());
    if fd_entries.len() != 3 {
        return Err("DevEco 签名材料 fd 目录应包含 3 个分量".into());
    }
    for entry in fd_entries {
        fd_parts.push(read_single(&entry.path())?);
    }
    let salt = read_single(&material.join("ac"))?;
    let work_material = read_single(&material.join("ce"))?;

    let mut xored = [0u8; 16];
    for part in fd_parts.iter().map(Vec::as_slice).chain(std::iter::once(&COMPONENT[..])) {
        if part.len() != 16 {
            return Err("DevEco 签名材料分量长度异常".into());
        }
        for (x, b) in xored.iter_mut().zip(part) {
            *x ^= b;
        }
    }
    // Hvigor calls `Buffer.toString()` (UTF-8, lossy) on the XOR result before PBKDF2.
    let password_material = String::from_utf8_lossy(&xored).into_owned();
    let mut root_key = [0u8; 16];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password_material.as_bytes(), &salt, 10_000, &mut root_key);
    let work_key = aes_gcm_open(&root_key, &work_material)?;
    let cipher = decode_hex(hex)?;
    let plain = aes_gcm_open(&work_key, &cipher)?;
    String::from_utf8(plain).map_err(|_| "DevEco 密码解密结果不是 UTF-8".into())
}

/// Hvigor framing: `[payload_len: u32 BE][iv][ciphertext][tag(16)]`, where
/// `payload_len = len(ciphertext) + 16` and the IV takes the remaining bytes.
fn aes_gcm_open(key: &[u8], blob: &[u8]) -> Result<Vec<u8>, String> {
    use aes_gcm::aead::{Aead, KeyInit, Payload};
    use aes_gcm::{Aes128Gcm, Nonce};
    if blob.len() < 4 + 16 {
        return Err("DevEco 加密数据过短".into());
    }
    let payload_len = u32::from_be_bytes([blob[0], blob[1], blob[2], blob[3]]) as usize;
    if payload_len < 16 || 4 + payload_len > blob.len() {
        return Err("DevEco 加密数据格式无效".into());
    }
    let iv_len = blob.len() - 4 - payload_len;
    if iv_len != 12 {
        return Err(format!("DevEco 加密数据 IV 长度异常 ({iv_len})"));
    }
    let key: [u8; 16] = key.try_into().map_err(|_| "AES 密钥长度错误".to_string())?;
    let nonce = Nonce::from_slice(&blob[4..4 + iv_len]);
    let cipher = Aes128Gcm::new(&key.into());
    cipher
        .decrypt(nonce, Payload { msg: &blob[4 + iv_len..], aad: &[] })
        .map_err(|_| "DevEco 密码解密失败（签名材料与密文不匹配）".into())
}

fn decode_hex(s: &str) -> Result<Vec<u8>, String> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| "密文不是十六进制".to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch(name: &str) -> std::path::PathBuf {
        let n = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("hm-native-sign-{name}-{n}"));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn generates_p12_and_csr_and_detects_pairing() {
        let d = scratch("csr");
        let p12 = d.join("k.p12");
        let csr = d.join("k.csr");
        generate_keystore_and_csr(&p12, &csr, "harmonios_debug_key", "Pwd12345!", "C=CN,O=Harmonios,OU=Harmonios,CN=Harmonios IT")
            .unwrap();
        let pem = fs::read_to_string(&csr).unwrap();
        assert!(pem.contains("BEGIN CERTIFICATE REQUEST") || pem.contains("BEGIN NEW CERTIFICATE REQUEST"));
        // Wrong password is reported clearly
        let err = verify_keystore_matches_cert(&p12, "harmonios_debug_key", "wrong", "", &p12).unwrap_err();
        assert!(err.contains("密码") || err.contains("证书"), "{err}");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn aes_gcm_framing_round_trip() {
        use aes_gcm::aead::{Aead, KeyInit};
        use aes_gcm::{Aes128Gcm, Nonce};
        let key = [7u8; 16];
        let iv = [3u8; 12];
        let ct = Aes128Gcm::new(&key.into()).encrypt(Nonce::from_slice(&iv), b"secret".as_ref()).unwrap();
        let mut blob = ((ct.len()) as u32).to_be_bytes().to_vec();
        blob.extend_from_slice(&iv);
        blob.extend_from_slice(&ct);
        assert_eq!(aes_gcm_open(&key, &blob).unwrap(), b"secret");
    }
}
