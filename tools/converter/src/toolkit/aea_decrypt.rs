//! Apple Encrypted Archive (`.dmg.aea`) decryptor.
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
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .into();

    let mut last_err = String::new();
    let mut pem = String::new();
    for attempt in 1..=3 {
        match agent.get(url).call() {
            Ok(mut resp) => match resp.body_mut().read_to_string() {
                Ok(body) => {
                    pem = body;
                    break;
                }
                Err(e) => last_err = format!("Failed to read Apple FCS key response: {e}"),
            },
            Err(e) => {
                last_err = format!("Failed to fetch Apple public FCS key ({url}) [try {attempt}/3]: {e}");
            }
        }
        if attempt < 3 {
            std::thread::sleep(Duration::from_millis(500 * attempt as u64));
        }
    }
    if pem.is_empty() {
        return Err(last_err);
    }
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
        if s.len().is_multiple_of(2) && !s.is_empty() {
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

/// Bounded zero-copy slice view over an open `File`, used to decrypt `.dmg.aea`
/// directly out of a stored ZIP entry inside `.ipsw` without first copying 4-6 GB
/// of `.dmg.aea` to flash.
pub(crate) struct SubFile {
    file: File,
    start: u64,
    len: u64,
    pos: u64,
}

impl SubFile {
    pub(crate) fn new(mut file: File, start: u64, len: u64) -> Result<Self, String> {
        file.seek(SeekFrom::Start(start))
            .map_err(|e| format!("Failed to seek SubFile start @{start}: {e}"))?;
        Ok(Self {
            file,
            start,
            len,
            pos: 0,
        })
    }

    pub(crate) fn inner_file(&self) -> &File {
        &self.file
    }

    pub(crate) fn len(&self) -> u64 {
        self.len
    }
}

#[derive(Clone, Copy, Debug)]
struct AeaSegmentIndex {
    logical_start: u64,
    logical_len: u32,
    cluster_idx: u32,
    seg_idx: u32,
    is_zero: bool,
}

const AEA_RANDOM_LRU_MAX_BYTES: usize = 96 * 1024 * 1024; // 96 MiB bounded segment LRU
const AEA_RANDOM_PREFETCH_BATCH: usize = 8; // Decode up to 8 consecutive 1 MiB segments in parallel
const AEA_RANDOM_STREAM_SLOTS: usize = 4; // Track independent metadata + data sequential streams
const AEA_RANDOM_FADVISE_INTERVAL: u64 = 64 * 1024 * 1024;

/// On-demand random-access decryptor over an Apple Encrypted Archive (`.dmg.aea`),
/// backed directly by a ZIP-Stored `SubFile` inside `.ipsw` so 5–6 GB DMGs never
/// need to be decrypted onto flash before APFS extraction.
/// Uses adaptive multi-core sequential prefetch (`get_segments_parallel`) across up
/// to 4 concurrent streams (so interleaved APFS B-tree metadata sweeps and file
/// extent data sweeps never clobber each other's sequential detector).
pub struct AeaRandomAccess {
    reader: AeaReader<SubFile>,
    segments: Vec<AeaSegmentIndex>,
    total_len: u64,
    lru: std::collections::VecDeque<((u32, u32), Vec<u8>)>,
    lru_bytes: usize,
    bytes_read_since_advise: u64,
    recent_streams: [Option<(usize, usize)>; AEA_RANDOM_STREAM_SLOTS],
    next_stream_slot: usize,
}

impl AeaRandomAccess {
    pub fn open_subfile(
        file: File,
        start: u64,
        len: u64,
        cache_dir: &Path,
    ) -> Result<Self, String> {
        let mut sub = SubFile::new(file, start, len)?;
        let auth_data = parse_aea_auth_data(&mut sub)?;
        let sym_key = resolve_aea_symmetric_key(&auth_data, cache_dir)?;
        sub.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;

        let mut reader = AeaReader::new(&sym_key, sub)
            .map_err(|e| format!("Failed to initialize random-access AEA reader: {e}"))?;
        let cluster_count = reader
            .cluster_count()
            .map_err(|e| format!("Failed to read AEA cluster count: {e}"))?;

        let mut segments = Vec::with_capacity((cluster_count as usize).saturating_mul(256));
        let mut logical_cursor: u64 = 0;
        for cluster_idx in 0..cluster_count {
            super::check_cancelled()?;
            let ch = reader
                .get_cluster_header(cluster_idx)
                .map_err(|e| format!("Failed to read AEA cluster header #{cluster_idx}: {e}"))?;
            for (seg_idx, si) in ch.segment_info.iter().enumerate() {
                if si.decompressed_size == 0 {
                    continue;
                }
                segments.push(AeaSegmentIndex {
                    logical_start: logical_cursor,
                    logical_len: si.decompressed_size,
                    cluster_idx,
                    seg_idx: seg_idx as u32,
                    is_zero: si.compressed_size == 0,
                });
                logical_cursor = logical_cursor.saturating_add(si.decompressed_size as u64);
            }
        }
        Ok(Self {
            reader,
            segments,
            total_len: logical_cursor,
            lru: std::collections::VecDeque::with_capacity(112),
            lru_bytes: 0,
            bytes_read_since_advise: 0,
            recent_streams: [None; AEA_RANDOM_STREAM_SLOTS],
            next_stream_slot: 0,
        })
    }

    fn insert_lru(&mut self, key: (u32, u32), data: Vec<u8>) {
        let seg_len = data.len();
        if seg_len > AEA_RANDOM_LRU_MAX_BYTES {
            return;
        }
        if let Some(pos) = self.lru.iter().position(|(k, _)| *k == key) {
            if let Some((_, old)) = self.lru.remove(pos) {
                self.lru_bytes = self.lru_bytes.saturating_sub(old.len());
            }
        }
        while self.lru_bytes.saturating_add(seg_len) > AEA_RANDOM_LRU_MAX_BYTES
            && !self.lru.is_empty()
        {
            if let Some((_, evicted)) = self.lru.pop_back() {
                self.lru_bytes = self.lru_bytes.saturating_sub(evicted.len());
            }
        }
        self.lru_bytes = self.lru_bytes.saturating_add(seg_len);
        self.lru.push_front((key, data));
    }

    pub fn len(&self) -> u64 {
        self.total_len
    }

    pub fn is_empty(&self) -> bool {
        self.total_len == 0
    }

    pub fn read_into(&mut self, offset: u64, out: &mut [u8]) -> Result<(), String> {
        if out.is_empty() {
            return Ok(());
        }
        let end = offset
            .checked_add(out.len() as u64)
            .ok_or("AEA read offset overflow")?;
        if end > self.total_len {
            return Err(format!(
                "AEA read out of bounds: {offset:#x}+{} > {:#x}",
                out.len(),
                self.total_len
            ));
        }

        let mut cur = offset;
        let mut dst_pos = 0usize;
        let mut remaining = out.len();

        while remaining > 0 {
            let idx = self
                .segments
                .partition_point(|s| s.logical_start + s.logical_len as u64 <= cur);
            let seg_meta = self
                .segments
                .get(idx)
                .copied()
                .ok_or_else(|| format!("AEA segment index missing for offset {cur:#x}"))?;
            let in_seg = (cur - seg_meta.logical_start) as usize;
            let avail = (seg_meta.logical_len as usize).saturating_sub(in_seg);
            if avail == 0 {
                return Err(format!("AEA zero-length segment span at {cur:#x}"));
            }
            let step = remaining.min(avail);
            if seg_meta.is_zero {
                out[dst_pos..dst_pos + step].fill(0);
                cur += step as u64;
                dst_pos += step;
                remaining -= step;
                continue;
            }
            let key = (seg_meta.cluster_idx, seg_meta.seg_idx);

            if let Some(pos) = self.lru.iter().position(|(k, _)| *k == key) {
                if pos != 0 {
                    if let Some(item) = self.lru.remove(pos) {
                        self.lru.push_front(item);
                    }
                }
                let data = &self.lru[0].1;
                if in_seg + step > data.len() {
                    return Err(format!(
                        "AEA segment ({},{}) shorter than header ({} < {})",
                        key.0,
                        key.1,
                        data.len(),
                        in_seg + step
                    ));
                }
                out[dst_pos..dst_pos + step].copy_from_slice(&data[in_seg..in_seg + step]);
            } else {
                // Trigger multi-core batch prefetch when sweeping forward on ANY of the
                // tracked sequential streams (e.g. APFS Catalog B-tree stream + file data
                // extent stream running interleaved) or when a read spans multiple segments.
                let matched_stream = self.recent_streams.iter().position(|slot| {
                    slot.is_some_and(|(prev, end)| idx > prev && idx <= end.saturating_add(16))
                });
                let is_sequential = matched_stream.is_some();
                let multi_seg_read = remaining > step;
                let mut batch_keys: Vec<(u32, u32)> = Vec::with_capacity(AEA_RANDOM_PREFETCH_BATCH);
                batch_keys.push(key);
                let mut batch_end_idx = idx;
                if is_sequential || multi_seg_read {
                    let mut scan = idx + 1;
                    let max_scan = (idx + AEA_RANDOM_PREFETCH_BATCH * 2).min(self.segments.len());
                    while scan < max_scan && batch_keys.len() < AEA_RANDOM_PREFETCH_BATCH {
                        let cand = self.segments[scan];
                        if !cand.is_zero {
                            let ckey = (cand.cluster_idx, cand.seg_idx);
                            if !self.lru.iter().any(|(k, _)| *k == ckey)
                                && !batch_keys.contains(&ckey)
                            {
                                batch_keys.push(ckey);
                                batch_end_idx = scan;
                            }
                        }
                        scan += 1;
                    }
                }

                let mut fetched = if batch_keys.len() > 1 {
                    self.reader
                        .get_segments_parallel(&batch_keys)
                        .map_err(|e| format!("AEA parallel decrypt @seg({},{})x{}: {e}", key.0, key.1, batch_keys.len()))?
                } else {
                    let data = self
                        .reader
                        .get_segment(key.0, key.1)
                        .map_err(|e| format!("AEA decrypt segment ({},{}): {e}", key.0, key.1))?;
                    vec![(key, data)]
                };

                if let Some(slot_idx) = matched_stream {
                    self.recent_streams[slot_idx] = Some((idx, batch_end_idx));
                } else {
                    let slot_idx = self.next_stream_slot;
                    self.recent_streams[slot_idx] = Some((idx, batch_end_idx));
                    self.next_stream_slot = (slot_idx + 1) % AEA_RANDOM_STREAM_SLOTS;
                }

                let mut total_fetched_bytes = 0u64;
                // Copy requested segment bytes out first, then insert prefetched segments
                // back-to-front so the requested segment ends up hottest at LRU front.
                let (_, first_data) = &fetched[0];
                if in_seg + step > first_data.len() {
                    return Err(format!(
                        "AEA segment ({},{}) shorter than header ({} < {})",
                        key.0,
                        key.1,
                        first_data.len(),
                        in_seg + step
                    ));
                }
                out[dst_pos..dst_pos + step].copy_from_slice(&first_data[in_seg..in_seg + step]);
                for (fkey, fdata) in fetched.drain(..).rev() {
                    total_fetched_bytes = total_fetched_bytes.saturating_add(fdata.len() as u64);
                    self.insert_lru(fkey, fdata);
                }

                self.bytes_read_since_advise =
                    self.bytes_read_since_advise.saturating_add(total_fetched_bytes);
                if self.bytes_read_since_advise >= AEA_RANDOM_FADVISE_INTERVAL {
                    self.bytes_read_since_advise = 0;
                    super::ipsw_fs::drop_file_page_cache(self.reader.stream_ref().inner_file());
                }
            }

            cur += step as u64;
            dst_pos += step;
            remaining -= step;
        }
        Ok(())
    }
}

impl Read for SubFile {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.pos >= self.len {
            return Ok(0);
        }
        let max_read = ((self.len - self.pos) as usize).min(buf.len());
        let n = self.file.read(&mut buf[..max_read])?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for SubFile {
    fn seek(&mut self, style: SeekFrom) -> std::io::Result<u64> {
        let next: i64 = match style {
            SeekFrom::Start(off) => off as i64,
            SeekFrom::End(delta) => (self.len as i64).saturating_add(delta),
            SeekFrom::Current(delta) => (self.pos as i64).saturating_add(delta),
        };
        if next < 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "SubFile negative seek",
            ));
        }
        self.pos = next as u64;
        let abs = self.start.saturating_add(self.pos);
        self.file.seek(SeekFrom::Start(abs))?;
        Ok(self.pos)
    }
}

fn decrypt_aea_reader<R: Read + Seek + Unpin, F>(
    mut stream: R,
    out_path: &Path,
    cache_dir: &Path,
    mut on_progress: F,
) -> Result<u64, String>
where
    F: FnMut(u64, u64),
{
    let auth_data = parse_aea_auth_data(&mut stream)?;
    let sym_key = resolve_aea_symmetric_key(&auth_data, cache_dir)?;
    stream.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;

    let mut reader = AeaReader::new(&sym_key, stream)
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

    // Overlap flash disk writes with parallel AES-GCM + LZFSE decompression.
    let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(4);
    let writer_handle = std::thread::spawn(move || -> std::io::Result<()> {
        let mut writer = BufWriter::with_capacity(8 * 1024 * 1024, out_file);
        for chunk in rx {
            writer.write_all(&chunk)?;
        }
        writer.flush()?;
        Ok(())
    });

    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(8)
        .clamp(4, 16);
    let mut written: u64 = 0;
    let mut last_reported: u64 = 0;
    let decrypt_res: Result<(), String> = (|| {
        for cluster_idx in 0..cluster_count {
            super::check_cancelled()?;
            reader
                .decrypt_cluster_parallel(cluster_idx, workers, |_seg_idx, seg| {
                    if super::is_cancelled() {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::Interrupted,
                            super::CANCELLED_ERR,
                        ));
                    }
                    if tx.send(seg.to_vec()).is_err() {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::BrokenPipe,
                            "AEA writer thread exited unexpectedly",
                        ));
                    }
                    written += seg.len() as u64;
                    if written.saturating_sub(last_reported) >= 32 * 1024 * 1024 || written >= total_bytes {
                        on_progress(written, total_bytes);
                        last_reported = written;
                    }
                    Ok(())
                })
                .map_err(|e| format!("Failed to decrypt AEA cluster #{cluster_idx}: {e}"))?;
        }
        Ok(())
    })();

    drop(tx);
    let write_res = writer_handle
        .join()
        .map_err(|_| "AEA writer thread panicked".to_string())?;

    if let Err(e) = decrypt_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("Failed to write decrypted DMG: {e}"));
    }
    if written != total_bytes {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "AEA decrypted size mismatch: expected {total_bytes} bytes, got {written}"
        ));
    }
    fs::rename(&tmp_path, out_path).map_err(|e| format!("Failed to finalize decrypted DMG: {e}"))?;
    Ok(written)
}

/// Decrypt an Apple Encrypted Archive (`.dmg.aea`) into `out_path` using pure Rust.
pub fn decrypt_aea_file<F>(
    aea_path: &Path,
    out_path: &Path,
    cache_dir: &Path,
    on_progress: F,
) -> Result<u64, String>
where
    F: FnMut(u64, u64),
{
    let file = File::open(aea_path).map_err(|e| format!("Failed to open AEA file: {e}"))?;
    decrypt_aea_reader(file, out_path, cache_dir, on_progress)
}

/// Directly stream & decrypt a `.dmg.aea` (or copy Stored/deflated `.dmg`) member
/// out of a local `.ipsw` ZIP file into `out_path`, eliminating any intermediate
/// 4–6 GB `.dmg.aea` temporary copy on flash when Stored.
pub fn decrypt_aea_from_ipsw_member<F>(
    ipsw_path: &Path,
    member: &str,
    out_path: &Path,
    cache_dir: &Path,
    on_progress: F,
) -> Result<u64, String>
where
    F: FnMut(u64, u64),
{
    let is_aea = member.ends_with(".aea");
    let stored_span = {
        let file = File::open(ipsw_path)
            .map_err(|e| format!("open IPSW {}: {e}", ipsw_path.display()))?;
        let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("invalid IPSW zip: {e}"))?;
        let entry = zip
            .by_name(member)
            .map_err(|e| format!("member '{member}' missing in IPSW: {e}"))?;
        if entry.compression() == zip::CompressionMethod::Stored {
            Some((entry.data_start(), entry.size()))
        } else {
            None
        }
    };

    if is_aea {
        if let Some((data_start, total_size)) = stored_span {
            let raw = File::open(ipsw_path)
                .map_err(|e| format!("reopen IPSW {}: {e}", ipsw_path.display()))?;
            let sub = SubFile::new(raw, data_start, total_size)?;
            return decrypt_aea_reader(sub, out_path, cache_dir, on_progress);
        }
        let leaf = Path::new(member)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("payload.dmg.aea");
        let tmp_raw = out_path.with_file_name(format!(".tmp.{leaf}"));
        super::ipsw_fs::extract_ipsw_member(ipsw_path, member, &tmp_raw)?;
        let res = decrypt_aea_file(&tmp_raw, out_path, cache_dir, on_progress);
        let _ = fs::remove_file(&tmp_raw);
        return res;
    }

    super::ipsw_fs::extract_ipsw_member(ipsw_path, member, out_path)?;
    fs::metadata(out_path)
        .map(|m| m.len())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subfile_read_and_seek_respects_window() {
        let mut path = std::env::temp_dir();
        path.push(format!("harmonios_subfile_{}.bin", std::process::id()));
        fs::write(&path, b"0123456789ABCDEF").unwrap();
        let file = File::open(&path).unwrap();
        let mut sub = SubFile::new(file, 4, 8).unwrap();

        let mut buf = [0u8; 4];
        assert_eq!(sub.read(&mut buf).unwrap(), 4);
        assert_eq!(&buf, b"4567");
        assert_eq!(sub.seek(SeekFrom::End(-3)).unwrap(), 5);
        let mut tail = [0u8; 8];
        assert_eq!(sub.read(&mut tail).unwrap(), 3);
        assert_eq!(&tail[..3], b"9AB");
        assert_eq!(sub.seek(SeekFrom::Start(0)).unwrap(), 0);
        assert_eq!(sub.seek(SeekFrom::Current(2)).unwrap(), 2);
        assert_eq!(sub.read(&mut buf[..2]).unwrap(), 2);
        assert_eq!(&buf[..2], b"67");
        let _ = fs::remove_file(&path);
    }
}
