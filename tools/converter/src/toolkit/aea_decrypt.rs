//! Pure-Rust Apple Encrypted Archive (`.dmg.aea`) decryptor.
//!
//! Fetches the public FCS EC P-256 private key from `com.apple.wkms.fcs-key-url`
//! (cached locally), unwraps `com.apple.wkms.fcs-response` via RFC 9180 HPKE
//! (`DHKEM(P-256, HKDF-SHA256)` + `HKDF-SHA256` + `AES-256-GCM`), and streams
//! the decrypted payload using `aea-tools` — zero external tools, works on
//! Android, macOS, Linux, and Windows.

use aea_tools::reader::AeaReader;
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine as _;
use hkdf::Hkdf;
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::pkcs8::DecodePrivateKey;
use p256::{PublicKey, SecretKey};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::Duration;

const HPKE_VERSION: &[u8] = b"HPKE-v1";
/// DHKEM(P-256, HKDF-SHA256): kem_id = 0x0010
const SUITE_ID_KEM: &[u8] = b"KEM\x00\x10";
/// HPKE suite: kem_id = 0x0010, kdf_id = 0x0001 (HKDF-SHA256), aead_id = 0x0002 (AES-256-GCM)
const SUITE_ID_HPKE: &[u8] = b"HPKE\x00\x10\x00\x01\x00\x02";

/// Parse AEA1 header `auth_data` TLV dictionary (`[len: u32 LE][key\0value]`).
pub fn parse_aea_auth_data<R: Read + Seek>(reader: &mut R) -> Result<HashMap<String, Vec<u8>>, String> {
    reader.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let mut hdr = [0u8; 12];
    reader
        .read_exact(&mut hdr)
        .map_err(|e| format!("Failed to read AEA header: {e}"))?;
    if &hdr[0..4] != b"AEA1" {
        return Err("Not a valid Apple Encrypted Archive (AEA1) file".into());
    }
    let auth_len = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]) as usize;
    if auth_len > 16 * 1024 * 1024 {
        return Err(format!("Unexpected AEA auth_data length: {auth_len}"));
    }
    let mut ad = vec![0u8; auth_len];
    reader
        .read_exact(&mut ad)
        .map_err(|e| format!("Failed to read AEA auth_data: {e}"))?;
    let mut map = HashMap::new();
    let mut pos = 0usize;
    while pos + 4 <= ad.len() {
        let entry_len = u32::from_le_bytes([ad[pos], ad[pos + 1], ad[pos + 2], ad[pos + 3]]) as usize;
        if entry_len < 4 || pos + entry_len > ad.len() {
            break;
        }
        let body = &ad[pos + 4..pos + entry_len];
        if let Some(nul) = body.iter().position(|&b| b == 0) {
            let key = String::from_utf8_lossy(&body[..nul]).into_owned();
            map.insert(key, body[nul + 1..].to_vec());
        }
        pos += entry_len;
    }
    Ok(map)
}

fn labeled_extract(suite_id: &[u8], salt: &[u8], label: &[u8], ikm: &[u8]) -> Hkdf<Sha256> {
    let mut labeled_ikm = Vec::with_capacity(HPKE_VERSION.len() + suite_id.len() + label.len() + ikm.len());
    labeled_ikm.extend_from_slice(HPKE_VERSION);
    labeled_ikm.extend_from_slice(suite_id);
    labeled_ikm.extend_from_slice(label);
    labeled_ikm.extend_from_slice(ikm);
    let effective_salt: &[u8] = if salt.is_empty() { &[0u8; 32] } else { salt };
    Hkdf::<Sha256>::new(Some(effective_salt), &labeled_ikm)
}

fn labeled_extract_bytes(suite_id: &[u8], salt: &[u8], label: &[u8], ikm: &[u8]) -> [u8; 32] {
    let mut labeled_ikm = Vec::with_capacity(HPKE_VERSION.len() + suite_id.len() + label.len() + ikm.len());
    labeled_ikm.extend_from_slice(HPKE_VERSION);
    labeled_ikm.extend_from_slice(suite_id);
    labeled_ikm.extend_from_slice(label);
    labeled_ikm.extend_from_slice(ikm);
    let effective_salt: &[u8] = if salt.is_empty() { &[0u8; 32] } else { salt };
    let (prk, _) = Hkdf::<Sha256>::extract(Some(effective_salt), &labeled_ikm);
    prk.into()
}

fn labeled_expand(
    suite_id: &[u8],
    prk: &Hkdf<Sha256>,
    label: &[u8],
    info: &[u8],
    out: &mut [u8],
) -> Result<(), String> {
    let l = u16::try_from(out.len()).map_err(|_| "HPKE expand length overflow".to_string())?;
    let mut labeled_info = Vec::with_capacity(2 + HPKE_VERSION.len() + suite_id.len() + label.len() + info.len());
    labeled_info.extend_from_slice(&l.to_be_bytes());
    labeled_info.extend_from_slice(HPKE_VERSION);
    labeled_info.extend_from_slice(suite_id);
    labeled_info.extend_from_slice(label);
    labeled_info.extend_from_slice(info);
    prk.expand(&labeled_info, out)
        .map_err(|_| "HPKE HKDF-Expand failed".to_string())
}

/// RFC 9180 HPKE Base Mode Open for `DHKEM(P-256, HKDF-SHA256)` + `HKDF-SHA256` + `AES-256-GCM`.
pub fn hpke_p256_sha256_aes256gcm_open(
    private_key_pem: &str,
    enc_pub_bytes: &[u8],
    ciphertext: &[u8],
) -> Result<Vec<u8>, String> {
    let sk = SecretKey::from_pkcs8_pem(private_key_pem)
        .or_else(|_| SecretKey::from_sec1_pem(private_key_pem))
        .map_err(|e| format!("Failed to parse FCS EC P-256 private key PEM: {e}"))?;
    let pk_e = PublicKey::from_sec1_bytes(enc_pub_bytes)
        .map_err(|e| format!("Failed to parse fcs-response enc-request public key: {e}"))?;
    let pk_r_point = sk.public_key().to_encoded_point(false);
    let pk_r_bytes = pk_r_point.as_bytes();

    // 1. DHKEM Decap
    let shared_point = p256::ecdh::diffie_hellman(sk.to_nonzero_scalar(), pk_e.as_affine());
    let dh = shared_point.raw_secret_bytes();
    let mut kem_context = Vec::with_capacity(enc_pub_bytes.len() + pk_r_bytes.len());
    kem_context.extend_from_slice(enc_pub_bytes);
    kem_context.extend_from_slice(pk_r_bytes);
    let eae_prk = labeled_extract(SUITE_ID_KEM, b"", b"eae_prk", dh.as_slice());
    let mut shared_secret = [0u8; 32];
    labeled_expand(SUITE_ID_KEM, &eae_prk, b"shared_secret", &kem_context, &mut shared_secret)?;

    // 2. KeySchedule (Base mode = 0x00, psk = "", psk_id = "", info = "")
    let psk_id_hash = labeled_extract_bytes(SUITE_ID_HPKE, b"", b"psk_id_hash", b"");
    let info_hash = labeled_extract_bytes(SUITE_ID_HPKE, b"", b"info_hash", b"");
    let mut ks_context = Vec::with_capacity(1 + 32 + 32);
    ks_context.push(0x00);
    ks_context.extend_from_slice(&psk_id_hash);
    ks_context.extend_from_slice(&info_hash);

    let secret_hkdf = labeled_extract(SUITE_ID_HPKE, &shared_secret, b"secret", b"");
    let mut aead_key = [0u8; 32];
    labeled_expand(SUITE_ID_HPKE, &secret_hkdf, b"key", &ks_context, &mut aead_key)?;
    let mut base_nonce = [0u8; 12];
    labeled_expand(SUITE_ID_HPKE, &secret_hkdf, b"base_nonce", &ks_context, &mut base_nonce)?;

    // 3. AES-256-GCM Open (seq = 0 -> nonce = base_nonce, aad = "")
    let cipher = Aes256Gcm::new(&aead_key.into());
    cipher
        .decrypt(Nonce::from_slice(&base_nonce), Payload { msg: ciphertext, aad: b"" })
        .map_err(|_| "HPKE decrypt of fcs-response wrapped-key failed".into())
}

fn fetch_fcs_key_pem(url: &str, cache_dir: &Path) -> Result<String, String> {
    let mut h = Sha256::new();
    h.update(url.as_bytes());
    let key_hash: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    let cached = cache_dir.join(format!("{key_hash}.pem"));
    if let Ok(pem) = fs::read_to_string(&cached) {
        if pem.contains("BEGIN") && pem.contains("PRIVATE KEY") {
            return Ok(pem);
        }
    }

    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .root_certs(ureq::tls::RootCerts::WebPki)
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into();

    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| format!("Failed to fetch Apple public FCS key ({url}): {e}"))?;
    let pem = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("Failed to read Apple FCS key response: {e}"))?;
    if !pem.contains("PRIVATE KEY") {
        return Err(format!("Invalid Apple FCS key response ({url})"));
    }
    let _ = fs::create_dir_all(cache_dir);
    let _ = fs::write(&cached, &pem);
    Ok(pem)
}

pub fn resolve_aea_symmetric_key(
    auth_data: &HashMap<String, Vec<u8>>,
    cache_dir: &Path,
) -> Result<Vec<u8>, String> {
    if let Some(hex_key) = auth_data.get("encryption_key") {
        let s = String::from_utf8_lossy(hex_key).trim().to_string();
        if s.len() % 2 == 0 && !s.is_empty() {
            let bytes: Result<Vec<u8>, _> = (0..s.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&s[i..i + 2], 16))
                .collect();
            if let Ok(k) = bytes {
                return Ok(k);
            }
        }
    }

    let fcs_resp_raw = auth_data
        .get("com.apple.wkms.fcs-response")
        .ok_or("AEA header missing com.apple.wkms.fcs-response")?;
    let fcs_resp: serde_json::Value = serde_json::from_slice(fcs_resp_raw)
        .map_err(|e| format!("Failed to parse fcs-response JSON: {e}"))?;
    let enc_b64 = fcs_resp["enc-request"]
        .as_str()
        .ok_or("fcs-response missing enc-request")?;
    let wrapped_b64 = fcs_resp["wrapped-key"]
        .as_str()
        .ok_or("fcs-response missing wrapped-key")?;
    let enc_bytes = base64::engine::general_purpose::STANDARD
        .decode(enc_b64.trim())
        .map_err(|e| format!("Failed to decode enc-request base64: {e}"))?;
    let wrapped_bytes = base64::engine::general_purpose::STANDARD
        .decode(wrapped_b64.trim())
        .map_err(|e| format!("Failed to decode wrapped-key base64: {e}"))?;

    let key_url_raw = auth_data
        .get("com.apple.wkms.fcs-key-url")
        .ok_or("AEA header missing com.apple.wkms.fcs-key-url")?;
    let key_url = String::from_utf8_lossy(key_url_raw).trim().to_string();
    let pem = fetch_fcs_key_pem(&key_url, cache_dir)?;

    hpke_p256_sha256_aes256gcm_open(&pem, &enc_bytes, &wrapped_bytes)
}

/// Decrypt an Apple Encrypted Archive (`.dmg.aea`) into `out_path` using pure Rust.
pub fn decrypt_aea_file<F>(
    aea_path: &Path,
    out_path: &Path,
    cache_dir: &Path,
    mut on_progress: F,
) -> Result<u64, String>
where
    F: FnMut(u64, u64),
{
    let mut file = File::open(aea_path).map_err(|e| format!("Failed to open AEA file: {e}"))?;
    let auth_data = parse_aea_auth_data(&mut file)?;
    let sym_key = resolve_aea_symmetric_key(&auth_data, cache_dir)?;
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;

    let mut reader = AeaReader::new(&sym_key, file)
        .map_err(|e| format!("Failed to initialize AEA reader: {e}"))?;
    let total_bytes = reader
        .get_decompressed_length()
        .map_err(|e| format!("Failed to read AEA decompressed length: {e}"))?;
    let cluster_count = reader
        .cluster_count()
        .map_err(|e| format!("Failed to read AEA cluster count: {e}"))?;

    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp_path = out_path.with_extension("dmg.partial");
    let out_file = File::create(&tmp_path).map_err(|e| format!("Failed to create decrypted DMG: {e}"))?;
    let mut writer = BufWriter::with_capacity(4 * 1024 * 1024, out_file);

    let mut written: u64 = 0;
    let mut last_reported: u64 = 0;
    for cluster_idx in 0..cluster_count {
        let seg_sizes: Vec<u32> = reader
            .get_cluster_header(cluster_idx)
            .map_err(|e| format!("Failed to read AEA cluster header #{cluster_idx}: {e}"))?
            .segment_info
            .iter()
            .map(|s| s.decompressed_size)
            .collect();
        for (seg_idx, decompressed_size) in seg_sizes.into_iter().enumerate() {
            if decompressed_size == 0 {
                continue;
            }
            let seg = reader
                .get_segment(cluster_idx, seg_idx as u32)
                .map_err(|e| format!("Failed to decrypt AEA segment ({cluster_idx},{seg_idx}): {e}"))?;
            writer
                .write_all(&seg)
                .map_err(|e| format!("Failed to write decrypted DMG: {e}"))?;
            written += seg.len() as u64;
            if written.saturating_sub(last_reported) >= 32 * 1024 * 1024 || written >= total_bytes {
                on_progress(written, total_bytes);
                last_reported = written;
            }
        }
    }
    writer.flush().map_err(|e| e.to_string())?;
    drop(writer);
    if written != total_bytes {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "AEA decrypted size mismatch: expected {total_bytes} bytes, got {written}"
        ));
    }
    fs::rename(&tmp_path, out_path).map_err(|e| format!("Failed to finalize decrypted DMG: {e}"))?;
    Ok(written)
}
