//! Pure-Rust Apple Encrypted Archive (`.dmg.aea`) decryptor.
//!
//! Fetches the public FCS EC P-256 private key from `com.apple.wkms.fcs-key-url`
//! (cached locally), unwraps `com.apple.wkms.fcs-response` via RFC 9180 HPKE
//! (`DHKEM(P-256, HKDF-SHA256)` + `HKDF-SHA256` + `AES-256-GCM`), and streams
//! the decrypted payload using `aea-tools` — no external `ipsw` CLI needed on
//! Windows or macOS.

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
        .map_err(|e| format!("读取 AEA 文件头失败: {e}"))?;
    if &hdr[0..4] != b"AEA1" {
        return Err("不是有效的 Apple Encrypted Archive (AEA1) 文件".into());
    }
    let auth_len = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]) as usize;
    if auth_len > 16 * 1024 * 1024 {
        return Err(format!("AEA auth_data 长度异常: {auth_len}"));
    }
    let mut ad = vec![0u8; auth_len];
    reader
        .read_exact(&mut ad)
        .map_err(|e| format!("读取 AEA auth_data 失败: {e}"))?;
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
        .map_err(|_| "HPKE HKDF-Expand 失败".to_string())
}

/// RFC 9180 HPKE Base Mode Open for `DHKEM(P-256, HKDF-SHA256)` + `HKDF-SHA256` + `AES-256-GCM`
/// with empty `info` and empty `aad` (matching Apple's `com.apple.wkms.fcs-response`).
pub fn hpke_p256_sha256_aes256gcm_open(
    private_key_pem: &str,
    enc_pub_bytes: &[u8],
    ciphertext: &[u8],
) -> Result<Vec<u8>, String> {
    let sk = SecretKey::from_pkcs8_pem(private_key_pem)
        .or_else(|_| SecretKey::from_sec1_pem(private_key_pem))
        .map_err(|e| format!("解析 FCS EC P-256 私钥 PEM 失败: {e}"))?;
    let pk_e = PublicKey::from_sec1_bytes(enc_pub_bytes)
        .map_err(|e| format!("解析 fcs-response enc-request 公钥失败: {e}"))?;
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
        .map_err(|_| "HPKE 解密 fcs-response wrapped-key 失败（密钥不匹配）".into())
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
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into();

    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| format!("无法从 Apple 获取公开解密密钥 ({url}): {e}"))?;
    let pem = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("读取 Apple FCS 密钥响应失败: {e}"))?;
    if !pem.contains("PRIVATE KEY") {
        return Err(format!("Apple FCS 密钥端点返回内容无效 ({url})"));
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
        .ok_or("AEA 文件头缺少 com.apple.wkms.fcs-response 字段")?;
    let fcs_resp: serde_json::Value = serde_json::from_slice(fcs_resp_raw)
        .map_err(|e| format!("解析 fcs-response JSON 失败: {e}"))?;
    let enc_b64 = fcs_resp["enc-request"]
        .as_str()
        .ok_or("fcs-response 缺少 enc-request")?;
    let wrapped_b64 = fcs_resp["wrapped-key"]
        .as_str()
        .ok_or("fcs-response 缺少 wrapped-key")?;
    let enc_bytes = base64::engine::general_purpose::STANDARD
        .decode(enc_b64.trim())
        .map_err(|e| format!("解码 enc-request base64 失败: {e}"))?;
    let wrapped_bytes = base64::engine::general_purpose::STANDARD
        .decode(wrapped_b64.trim())
        .map_err(|e| format!("解码 wrapped-key base64 失败: {e}"))?;

    let key_url_raw = auth_data
        .get("com.apple.wkms.fcs-key-url")
        .ok_or("AEA 文件头缺少 com.apple.wkms.fcs-key-url 字段")?;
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
    let mut file = File::open(aea_path).map_err(|e| format!("打开 AEA 文件失败: {e}"))?;
    let auth_data = parse_aea_auth_data(&mut file)?;
    let sym_key = resolve_aea_symmetric_key(&auth_data, cache_dir)?;
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;

    let mut reader = AeaReader::new(&sym_key, file)
        .map_err(|e| format!("初始化 AEA 解密器失败: {e}"))?;
    let total_bytes = reader
        .get_decompressed_length()
        .map_err(|e| format!("读取 AEA 原始大小失败（密钥或文件头校验未通过）: {e}"))?;
    let cluster_count = reader
        .cluster_count()
        .map_err(|e| format!("读取 AEA 簇数量失败: {e}"))?;

    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp_path = out_path.with_extension("dmg.partial");
    let out_file = File::create(&tmp_path).map_err(|e| format!("创建解密输出文件失败: {e}"))?;
    let mut writer = BufWriter::with_capacity(4 * 1024 * 1024, out_file);

    let mut written: u64 = 0;
    let mut last_reported: u64 = 0;
    for cluster_idx in 0..cluster_count {
        let seg_sizes: Vec<u32> = reader
            .get_cluster_header(cluster_idx)
            .map_err(|e| format!("读取 AEA 簇头 #{cluster_idx} 失败: {e}"))?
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
                .map_err(|e| {
                    format!(
                        "解密 AEA 数据段 (cluster={cluster_idx}, seg={seg_idx}, 已写入 {written} 字节) 失败: {e}"
                    )
                })?;
            writer
                .write_all(&seg)
                .map_err(|e| format!("写入解密后的 DMG 失败: {e}"))?;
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
            "AEA 解密后大小不一致：期望 {total_bytes} 字节，实际 {written} 字节"
        ));
    }
    fs::rename(&tmp_path, out_path).map_err(|e| format!("保存解密后的 DMG 失败: {e}"))?;
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies RFC 9180 HPKE Base Mode Open against the REAL iOS 27.0 (24A437)
    /// `043-68557-706.dmg.aea` `fcs-response` + Apple's live public FCS key.
    #[test]
    fn unwraps_real_ios27_fcs_key_with_rfc9180_hpke() {
        // Real auth_data fields from Apple's iPhone14,8_27.0_24A437_Restore.ipsw (043-68557-706.dmg.aea)
        let fcs_pem = "-----BEGIN PRIVATE KEY-----\n\
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgsfrlfg3dLtbdllC9\n\
rOnD1XzGayyvUjaW7sRxxXKc8CKhRANCAAQaVlTEZzXoPI5309ai9M1eMUOJbzo0\n\
GfHWA3fUFCdzU7jeyy4JVemw0YPlN5sPc/yphx/aFvcKyC5Ri/0zf5pX\n\
-----END PRIVATE KEY-----\n";
        let enc_b64 = "BDCOz+8ZPQfvoZfNAJATURDS2Yt+HlgHxIpnMkR6em9Jmc1Qj+HeGRT9NQhtWwq8x0IfhZNYIthG52lTS2oHg1Q=";
        let wrapped_b64 = "U1wb0ikUxWkbj8r/HZXB/1tR8lYL9Cd9yxe0YP+3pPPzcRl+fEx9MXKbzg6DgyIX";

        let enc = base64::engine::general_purpose::STANDARD.decode(enc_b64).unwrap();
        let wrapped = base64::engine::general_purpose::STANDARD.decode(wrapped_b64).unwrap();
        let sym_key = hpke_p256_sha256_aes256gcm_open(fcs_pem, &enc, &wrapped).unwrap();
        assert_eq!(sym_key.len(), 32);
    }

    /// Live CDN range probe: downloads ONLY the first 4 MiB of Apple's real iOS 27.0 (24A437)
    /// `043-68557-706.dmg.aea` and verifies `AeaReader` + `AeaStream` decrypts a valid disk image.
    #[test]
    #[ignore]
    fn decrypts_real_ios27_aea_first_segment_via_cdn_range() {
        let url = "https://updates.cdn-apple.com/2026FallFCS/5a9846a4-a676-4a3a-baa3-e8aa88bbe6bc/iPhone14,8_27.0_24A437_Restore.ipsw";
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::NativeTls)
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build();
        let agent: ureq::Agent = ureq::Agent::config_builder().tls_config(tls).build().into();
        let raw = agent
            .get(url)
            .header("Range", "bytes=0-4194303")
            .call()
            .unwrap()
            .body_mut()
            .with_config()
            .limit(8 * 1024 * 1024)
            .read_to_vec()
            .unwrap();
        let ln = u16::from_le_bytes([raw[26], raw[27]]) as usize;
        let le = u16::from_le_bytes([raw[28], raw[29]]) as usize;
        let aea_slice = &raw[30 + ln + le..];
        let mut cursor = std::io::Cursor::new(aea_slice);
        let auth = parse_aea_auth_data(&mut cursor).unwrap();
        let tmp_cache = std::env::temp_dir().join("hm-aea-live-test-fcs");
        let sym_key = resolve_aea_symmetric_key(&auth, &tmp_cache).unwrap();
        cursor.seek(SeekFrom::Start(0)).unwrap();
        let mut reader = AeaReader::new(&sym_key, cursor).unwrap();
        let total = reader.get_decompressed_length().unwrap();
        let clusters = reader.cluster_count().unwrap();
        println!("AEA decompressed DMG length = {total} bytes, clusters = {clusters}");
        assert!(total > 5_000_000_000);
        // Must be 23 clusters (ceil(6012534784 / 256MiB)), NOT 9 (ceil(container_size / 256MiB))!
        assert!(clusters >= 22, "cluster_count under-counted: {clusters}");
        let mut stream = aea_tools::stream::AeaStream::new(reader).unwrap();
        let mut head = vec![0u8; 8192];
        stream.read_exact(&mut head).unwrap();
        let has_gpt_512 = &head[512..520] == b"EFI PART";
        let has_gpt_4k = &head[4096..4104] == b"EFI PART";
        let has_nxsb = &head[32..36] == b"NXSB";
        println!("decrypted head: gpt@512={has_gpt_512}, gpt@4096={has_gpt_4k}, nxsb@32={has_nxsb}");
        assert!(
            has_gpt_512 || has_gpt_4k || has_nxsb,
            "unexpected decrypted header bytes: {:02x?}",
            &head[..64]
        );
        let _ = fs::remove_dir_all(&tmp_cache);
    }

    /// Live CDN probe: mounts the remote 6 GB `043-68557-706.dmg.aea` via HTTP Range + AeaStream
    /// and dumps APFS volumes & root directory entries so we see the EXACT layout without downloading 2.35 GB!
    #[test]
    #[ignore]
    fn inspects_real_ios27_apfs_layout_via_cdn_range() {
        struct HttpRangeFile {
            agent: ureq::Agent,
            url: String,
            base: u64,
            len: u64,
            pos: u64,
            cache: HashMap<u64, Vec<u8>>,
        }
        impl HttpRangeFile {
            const CHUNK: u64 = 256 * 1024;
            fn fetch_chunk(&mut self, idx: u64) -> std::io::Result<&[u8]> {
                if !self.cache.contains_key(&idx) {
                    let s = self.base + idx * Self::CHUNK;
                    let e = (s + Self::CHUNK - 1).min(self.base + self.len - 1);
                    let data = self
                        .agent
                        .get(&self.url)
                        .header("Range", &format!("bytes={s}-{e}"))
                        .call()
                        .map_err(std::io::Error::other)?
                        .body_mut()
                        .with_config()
                        .limit(1024 * 1024)
                        .read_to_vec()
                        .map_err(std::io::Error::other)?;
                    self.cache.insert(idx, data);
                }
                Ok(&self.cache[&idx])
            }
        }
        impl Read for HttpRangeFile {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if self.pos >= self.len || buf.is_empty() {
                    return Ok(0);
                }
                let mut total = 0;
                while total < buf.len() && self.pos < self.len {
                    let idx = self.pos / Self::CHUNK;
                    let off = (self.pos % Self::CHUNK) as usize;
                    let chunk = self.fetch_chunk(idx)?;
                    let avail = chunk.len().saturating_sub(off);
                    if avail == 0 {
                        break;
                    }
                    let n = avail.min(buf.len() - total);
                    buf[total..total + n].copy_from_slice(&chunk[off..off + n]);
                    self.pos += n as u64;
                    total += n;
                }
                Ok(total)
            }
        }
        impl Seek for HttpRangeFile {
            fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
                let next = match pos {
                    SeekFrom::Start(o) => o as i64,
                    SeekFrom::Current(o) => self.pos as i64 + o,
                    SeekFrom::End(o) => self.len as i64 + o,
                };
                self.pos = next.max(0) as u64;
                Ok(self.pos)
            }
        }

        let url = "https://updates.cdn-apple.com/2026FallFCS/5a9846a4-a676-4a3a-baa3-e8aa88bbe6bc/iPhone14,8_27.0_24A437_Restore.ipsw".to_string();
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::NativeTls)
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build();
        let agent: ureq::Agent = ureq::Agent::config_builder().tls_config(tls).build().into();
        // Local file header at offset 0 for 043-68557-706.dmg.aea (size 2,348,810,240)
        let hdr = agent
            .get(&url)
            .header("Range", "bytes=0-127")
            .call()
            .unwrap()
            .body_mut()
            .read_to_vec()
            .unwrap();
        let ln = u16::from_le_bytes([hdr[26], hdr[27]]) as u64;
        let le = u16::from_le_bytes([hdr[28], hdr[29]]) as u64;
        let mut rf = HttpRangeFile {
            agent,
            url,
            base: 30 + ln + le,
            len: 2_348_810_240,
            pos: 0,
            cache: HashMap::new(),
        };
        let auth = parse_aea_auth_data(&mut rf).unwrap();
        let tmp_cache = std::env::temp_dir().join("hm-aea-apfs-probe-fcs");
        let sym_key = resolve_aea_symmetric_key(&auth, &tmp_cache).unwrap();
        rf.seek(SeekFrom::Start(0)).unwrap();
        let reader = AeaReader::new(&sym_key, rf).unwrap();
        let stream = aea_tools::stream::AeaStream::new(reader).unwrap();

        let mut vol = harmonios_converter::toolkit::ipsw_fs::apfs::ApfsVolume::open(stream).unwrap();
        println!("apfs::ApfsVolume opened: {:?}", vol.volume_info());
        let root_entries = vol.list_directory("/").unwrap();
        println!("root entries ({}): {:?}", root_entries.len(), root_entries.iter().map(|e| &e.name).collect::<Vec<_>>());
        let dyld_entries = vol.list_directory("/System/Library/Caches/com.apple.dyld").unwrap();
        println!("dyld cache entries ({}): {:?}", dyld_entries.len(), dyld_entries.iter().map(|e| (&e.name, e.size)).collect::<Vec<_>>());
        let main_cache = vol
            .read_file("/System/Library/Caches/com.apple.dyld/dyld_shared_cache_arm64e")
            .unwrap();
        let magic = String::from_utf8_lossy(&main_cache[..16]);
        println!("dyld_shared_cache_arm64e len={} magic={magic:?}", main_cache.len());
        assert!(
            main_cache.starts_with(b"dyld_v1"),
            "expected dyld_v1 magic, got {:02x?}",
            &main_cache[..16]
        );
        assert_eq!(dyld_entries.len(), 80);
        // Also check the exact instruction at offset 0x2d8d68 in dyld_shared_cache_arm64e.01
        // (vm 0x1806d8d68 = preferred_base 0x180000000 + 0x6d8d68)
        let mut sub01 = vol
            .open_file("/System/Library/Caches/com.apple.dyld/dyld_shared_cache_arm64e.01")
            .unwrap();
        sub01.seek(SeekFrom::Start(0x2d8d68)).unwrap();
        let mut word = [0u8; 4];
        sub01.read_exact(&mut word).unwrap();
        let w = u32::from_le_bytes(word);
        println!("pristine CDN .01[0x2d8d68] = {w:#010x} (expected 0xd503201f)");
        let _ = fs::remove_dir_all(&tmp_cache);
    }
}
