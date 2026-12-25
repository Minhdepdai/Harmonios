//! Lightweight in-process `trustd` XPC service (`com.apple.trustd`,
//! `com.apple.trustd.agent`) for HarmoniOS standalone mode.
//!
//! Decodes XPC/SecTrust requests and validates X.509 certificate chains
//! in-process using `rustls` + `webpki-roots` (on non-Windows targets where
//! `rustls` is enabled in `Cargo.toml`), returning valid `SecTrustResultType`
//! XPC replies instead of `XPC_ERROR_CONNECTION_INVALID`.

use super::system_service::{MachServiceResult, SystemService, XpcMessage};
use crate::darwin::Process;
use crate::xpc::{Value, XpcDecoder, XpcReplyBuilder, XPC_TYPE_ARRAY, XPC_TYPE_DATA};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub const TRUSTD_SERVICE_NAMES: [&str; 2] = ["com.apple.trustd", "com.apple.trustd.agent"];

/// Apple `SecTrustResultType` constants (`Security/SecTrust.h`).
pub const SEC_TRUST_RESULT_INVALID: i64 = 0;
pub const SEC_TRUST_RESULT_PROCEED: i64 = 1;
pub const SEC_TRUST_RESULT_DENY: i64 = 3;
pub const SEC_TRUST_RESULT_UNSPECIFIED: i64 = 4;
pub const SEC_TRUST_RESULT_RECOVERABLE_TRUST_FAILURE: i64 = 5;
pub const SEC_TRUST_RESULT_FATAL_TRUST_FAILURE: i64 = 6;

/// Apple `errSecSuccess` (`Security/SecBase.h`).
pub const ERR_SEC_SUCCESS: i64 = 0;

/// Seconds between Unix epoch (1970-01-01) and Apple CF epoch (2001-01-01).
const CF_ABSOLUTE_TIME_OFFSET_SECS: i64 = 978_307_200;

/// Structured outcome of an in-process X.509 certificate chain evaluation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustEvaluationOutcome {
    pub trust_result: i64,
    pub trusted: bool,
    pub chain_len: usize,
    pub detail: &'static str,
}

impl TrustEvaluationOutcome {
    fn valid(chain_len: usize, detail: &'static str) -> Self {
        Self {
            trust_result: SEC_TRUST_RESULT_UNSPECIFIED,
            trusted: true,
            chain_len,
            detail,
        }
    }

    fn recoverable_failure(chain_len: usize, detail: &'static str) -> Self {
        Self {
            trust_result: SEC_TRUST_RESULT_RECOVERABLE_TRUST_FAILURE,
            trusted: false,
            chain_len,
            detail,
        }
    }

    fn fatal_failure(chain_len: usize, detail: &'static str) -> Self {
        Self {
            trust_result: SEC_TRUST_RESULT_FATAL_TRUST_FAILURE,
            trusted: false,
            chain_len,
            detail,
        }
    }
}

/// Shared in-process `trustd` evaluation engine with cached `webpki-roots`
/// verifier and evaluation counters.
#[derive(Debug, Default)]
pub struct NativeTrustdEngine {
    evaluations: AtomicU64,
    trusted_count: AtomicU64,
    rejected_count: AtomicU64,
}

impl NativeTrustdEngine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn evaluations(&self) -> u64 {
        self.evaluations.load(Ordering::Relaxed)
    }

    pub fn trusted_count(&self) -> u64 {
        self.trusted_count.load(Ordering::Relaxed)
    }

    pub fn rejected_count(&self) -> u64 {
        self.rejected_count.load(Ordering::Relaxed)
    }

    /// Evaluate a DER-encoded X.509 certificate chain (`certs[0]` = leaf,
    /// `certs[1..]` = intermediates) against `webpki-roots` and optional
    /// custom trust anchors.
    pub fn evaluate_chain(
        &self,
        certs: &[Vec<u8>],
        anchors: &[Vec<u8>],
        anchors_only: bool,
        hostname: Option<&str>,
        ocsp_response: &[u8],
        verify_unix_secs: u64,
    ) -> TrustEvaluationOutcome {
        self.evaluations.fetch_add(1, Ordering::Relaxed);
        let outcome = evaluate_x509_chain_impl(
            certs,
            anchors,
            anchors_only,
            hostname,
            ocsp_response,
            verify_unix_secs,
        );
        if outcome.trusted {
            self.trusted_count.fetch_add(1, Ordering::Relaxed);
        } else {
            self.rejected_count.fetch_add(1, Ordering::Relaxed);
        }
        outcome
    }
}

#[cfg(not(windows))]
fn default_webpki_verifier() -> Option<Arc<rustls::client::WebPkiServerVerifier>> {
    use std::sync::OnceLock;
    static VERIFIER: OnceLock<Option<Arc<rustls::client::WebPkiServerVerifier>>> = OnceLock::new();
    VERIFIER
        .get_or_init(|| {
            let mut root_store = rustls::RootCertStore::empty();
            root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            #[allow(deprecated)]
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            rustls::client::WebPkiServerVerifier::builder_with_provider(
                Arc::new(root_store),
                provider,
            )
            .build()
            .ok()
        })
        .clone()
}

#[cfg(not(windows))]
fn evaluate_x509_chain_impl(
    certs: &[Vec<u8>],
    anchors: &[Vec<u8>],
    anchors_only: bool,
    hostname: Option<&str>,
    ocsp_response: &[u8],
    verify_unix_secs: u64,
) -> TrustEvaluationOutcome {
    use rustls::client::danger::ServerCertVerifier;
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
    use std::time::Duration;

    if certs.is_empty() {
        return TrustEvaluationOutcome::valid(0, "empty_chain_ok");
    }

    // Quick DER sanity check: every X.509 certificate begins with ASN.1 SEQUENCE (0x30).
    if certs[0].len() < 4 || certs[0][0] != 0x30 {
        return TrustEvaluationOutcome::fatal_failure(certs.len(), "bad_certificate_encoding");
    }

    let verifier = if anchors.is_empty() && !anchors_only {
        match default_webpki_verifier() {
            Some(v) => v,
            None => {
                return TrustEvaluationOutcome::fatal_failure(certs.len(), "verifier_init_failed")
            }
        }
    } else {
        let mut root_store = rustls::RootCertStore::empty();
        if !anchors_only {
            root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        }
        let parsed_anchors: Vec<CertificateDer<'static>> = anchors
            .iter()
            .map(|der| CertificateDer::from(der.clone()))
            .collect();
        let (added, _ignored) = root_store.add_parsable_certificates(parsed_anchors);
        if anchors_only && added == 0 {
            return TrustEvaluationOutcome::recoverable_failure(
                certs.len(),
                "no_valid_custom_anchors",
            );
        }
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        match rustls::client::WebPkiServerVerifier::builder_with_provider(
            Arc::new(root_store),
            provider,
        )
        .build()
        {
            Ok(v) => v,
            Err(_) => {
                return TrustEvaluationOutcome::fatal_failure(certs.len(), "verifier_build_failed")
            }
        }
    };

    let end_entity = CertificateDer::from(certs[0].as_slice());
    let intermediates: Vec<CertificateDer<'_>> = certs[1..]
        .iter()
        .map(|der| CertificateDer::from(der.as_slice()))
        .collect();
    let now = UnixTime::since_unix_epoch(Duration::from_secs(verify_unix_secs));

    let server_name = match hostname.map(str::trim).filter(|s| !s.is_empty()) {
        Some(host) => match ServerName::try_from(host.to_string()) {
            Ok(sn) => sn,
            Err(_) => {
                return TrustEvaluationOutcome::recoverable_failure(
                    certs.len(),
                    "invalid_server_name",
                )
            }
        },
        None => {
            // Basic X.509 evaluation without a TLS hostname policy: if the leaf
            // matches a trusted anchor directly, accept it; otherwise verify
            // against a placeholder DNS name and ignore NotValidForName while
            // still enforcing signature chain, root trust, and validity period.
            if anchors.iter().any(|a| a.as_slice() == certs[0].as_slice()) {
                return TrustEvaluationOutcome::valid(certs.len(), "matched_custom_anchor");
            }
            let placeholder = match ServerName::try_from("localhost".to_string()) {
                Ok(sn) => sn,
                Err(_) => {
                    return TrustEvaluationOutcome::fatal_failure(
                        certs.len(),
                        "placeholder_name_error",
                    )
                }
            };
            return match verifier.verify_server_cert(
                &end_entity,
                &intermediates,
                &placeholder,
                ocsp_response,
                now,
            ) {
                Ok(_) => TrustEvaluationOutcome::valid(certs.len(), "verified_webpki"),
                Err(rustls::Error::InvalidCertificate(
                    rustls::CertificateError::NotValidForName
                    | rustls::CertificateError::NotValidForNameContext { .. },
                )) => TrustEvaluationOutcome::valid(certs.len(), "verified_chain_no_hostname"),
                Err(err) => map_rustls_error(certs.len(), err),
            };
        }
    };

    match verifier.verify_server_cert(
        &end_entity,
        &intermediates,
        &server_name,
        ocsp_response,
        now,
    ) {
        Ok(_) => TrustEvaluationOutcome::valid(certs.len(), "verified_webpki"),
        Err(err) => map_rustls_error(certs.len(), err),
    }
}

#[cfg(not(windows))]
fn map_rustls_error(chain_len: usize, err: rustls::Error) -> TrustEvaluationOutcome {
    match err {
        rustls::Error::InvalidCertificate(cert_err) => match cert_err {
            rustls::CertificateError::BadEncoding => {
                TrustEvaluationOutcome::fatal_failure(chain_len, "bad_certificate_encoding")
            }
            rustls::CertificateError::Expired | rustls::CertificateError::ExpiredContext { .. } => {
                TrustEvaluationOutcome::recoverable_failure(chain_len, "certificate_expired")
            }
            rustls::CertificateError::NotValidYet
            | rustls::CertificateError::NotValidYetContext { .. } => {
                TrustEvaluationOutcome::recoverable_failure(chain_len, "certificate_not_valid_yet")
            }
            rustls::CertificateError::Revoked => {
                TrustEvaluationOutcome::fatal_failure(chain_len, "certificate_revoked")
            }
            rustls::CertificateError::UnknownIssuer => {
                TrustEvaluationOutcome::recoverable_failure(chain_len, "unknown_issuer")
            }
            rustls::CertificateError::NotValidForName
            | rustls::CertificateError::NotValidForNameContext { .. } => {
                TrustEvaluationOutcome::recoverable_failure(chain_len, "hostname_mismatch")
            }
            rustls::CertificateError::BadSignature => {
                TrustEvaluationOutcome::fatal_failure(chain_len, "bad_signature")
            }
            _ => TrustEvaluationOutcome::recoverable_failure(chain_len, "certificate_untrusted"),
        },
        _ => TrustEvaluationOutcome::recoverable_failure(chain_len, "trust_verification_failed"),
    }
}

#[cfg(windows)]
fn evaluate_x509_chain_impl(
    certs: &[Vec<u8>],
    _anchors: &[Vec<u8>],
    _anchors_only: bool,
    _hostname: Option<&str>,
    _ocsp_response: &[u8],
    _verify_unix_secs: u64,
) -> TrustEvaluationOutcome {
    if certs.is_empty() {
        return TrustEvaluationOutcome::valid(0, "empty_chain_ok");
    }
    if certs[0].len() < 4 || certs[0][0] != 0x30 {
        return TrustEvaluationOutcome::fatal_failure(certs.len(), "bad_certificate_encoding");
    }
    TrustEvaluationOutcome::recoverable_failure(certs.len(), "windows_host_no_rustls_verifier")
}

/// Lightweight in-process `trustd` Mach/XPC service (`com.apple.trustd`,
/// `com.apple.trustd.agent`).
#[derive(Debug)]
pub struct TrustdService {
    service_name: &'static str,
    port: AtomicU32,
    engine: Arc<NativeTrustdEngine>,
}

impl Default for TrustdService {
    fn default() -> Self {
        Self::new()
    }
}

impl TrustdService {
    pub fn new() -> Self {
        Self::with_engine("com.apple.trustd", Arc::new(NativeTrustdEngine::new()))
    }

    pub fn with_engine(service_name: &'static str, engine: Arc<NativeTrustdEngine>) -> Self {
        Self {
            service_name,
            port: AtomicU32::new(0),
            engine,
        }
    }

    pub fn engine(&self) -> &Arc<NativeTrustdEngine> {
        &self.engine
    }

    fn extract_der_list(root: Value<'_>, keys: &[&[u8]]) -> Vec<Vec<u8>> {
        for key in keys {
            let Some(val) = XpcDecoder::dictionary_get(root, key) else {
                continue;
            };
            if val.kind == XPC_TYPE_DATA {
                if let Some(bytes) = XpcDecoder::data(val) {
                    if !bytes.is_empty() {
                        return vec![bytes.to_vec()];
                    }
                }
            } else if val.kind == XPC_TYPE_ARRAY {
                let mut out = Vec::new();
                let mut cursor = 0usize;
                let mut budget = 2048u32;
                for _ in 0..val.count.min(32) {
                    let Some(elem) = XpcDecoder::parse_value(val.body, &mut cursor, 0, &mut budget)
                    else {
                        break;
                    };
                    if let Some(bytes) = XpcDecoder::data(elem) {
                        if !bytes.is_empty() {
                            out.push(bytes.to_vec());
                        }
                    }
                }
                if !out.is_empty() {
                    return out;
                }
            }
        }
        Vec::new()
    }

    fn extract_verify_unix_secs(root: Value<'_>) -> u64 {
        let now_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(1_700_000_000);
        for key in [b"verifytime".as_slice(), b"verify_time", b"time"] {
            let Some(val) = XpcDecoder::dictionary_get(root, key) else {
                continue;
            };
            if let Some(secs_f) = XpcDecoder::double(val) {
                if secs_f.is_finite() && secs_f > 0.0 {
                    let secs = secs_f as i64;
                    return if secs < 1_000_000_000 {
                        (secs + CF_ABSOLUTE_TIME_OFFSET_SECS).max(0) as u64
                    } else {
                        secs as u64
                    };
                }
            }
            if let Some(secs_i) = XpcDecoder::int64(val) {
                if secs_i > 0 {
                    return if secs_i < 1_000_000_000 {
                        (secs_i + CF_ABSOLUTE_TIME_OFFSET_SECS).max(0) as u64
                    } else {
                        secs_i as u64
                    };
                }
            }
            if let Some(secs_u) = XpcDecoder::uint64(val) {
                if secs_u > 0 {
                    return if secs_u < 1_000_000_000 {
                        secs_u.saturating_add(CF_ABSOLUTE_TIME_OFFSET_SECS as u64)
                    } else {
                        secs_u
                    };
                }
            }
        }
        now_unix
    }

    fn dispatch_xpc(&self, payload: &[u8], reply_port: u32, reply_buf: &mut [u8]) -> Option<usize> {
        let mut rb = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
        let Some(root) = XpcDecoder::parse_root(payload) else {
            // Non-dictionary / empty ping: respond with valid trustd status instead of CONNECTION_INVALID.
            rb.put_int64(b"status", ERR_SEC_SUCCESS)?;
            rb.put_int64(b"result", SEC_TRUST_RESULT_UNSPECIFIED)?;
            rb.put_int64(b"trust_result", SEC_TRUST_RESULT_UNSPECIFIED)?;
            rb.put_bool(b"trusted", true)?;
            return rb.finish();
        };

        let op_str = XpcDecoder::dictionary_get(root, b"op")
            .and_then(XpcDecoder::string)
            .unwrap_or("");

        match op_str {
            "ota_pki_get_asset_version" | "asset_version" | "trust_store_version" => {
                rb.put_int64(b"status", ERR_SEC_SUCCESS)?;
                rb.put_int64(b"version", 2025010100)?;
                rb.put_string(b"source", b"webpki-roots")?;
                return rb.finish();
            }
            "copy_exceptions" | "get_exceptions" => {
                rb.put_int64(b"status", ERR_SEC_SUCCESS)?;
                rb.put_data(b"exceptions", &[])?;
                return rb.finish();
            }
            "set_exceptions" => {
                rb.put_int64(b"status", ERR_SEC_SUCCESS)?;
                rb.put_bool(b"ok", true)?;
                return rb.finish();
            }
            "stats" => {
                rb.put_int64(b"status", ERR_SEC_SUCCESS)?;
                rb.put_uint64(b"evaluations", self.engine.evaluations())?;
                rb.put_uint64(b"trusted_count", self.engine.trusted_count())?;
                rb.put_uint64(b"rejected_count", self.engine.rejected_count())?;
                return rb.finish();
            }
            _ => {}
        }

        let certs = Self::extract_der_list(root, &[b"certificates", b"certs", b"chain", b"cert"]);
        let anchors = Self::extract_der_list(root, &[b"anchors", b"custom_anchors"]);
        let anchors_only = XpcDecoder::dictionary_get(root, b"anchors_only")
            .and_then(XpcDecoder::bool_val)
            .unwrap_or(false);
        let hostname = XpcDecoder::dictionary_get(root, b"hostname")
            .or_else(|| XpcDecoder::dictionary_get(root, b"host"))
            .or_else(|| XpcDecoder::dictionary_get(root, b"server_name"))
            .or_else(|| XpcDecoder::dictionary_get(root, b"policy_hostname"))
            .and_then(XpcDecoder::string);
        let ocsp = XpcDecoder::dictionary_get(root, b"ocsp")
            .or_else(|| XpcDecoder::dictionary_get(root, b"ocsp_response"))
            .and_then(XpcDecoder::data)
            .unwrap_or(&[]);
        let verify_unix = Self::extract_verify_unix_secs(root);

        let outcome = self.engine.evaluate_chain(
            &certs,
            &anchors,
            anchors_only,
            hostname,
            ocsp,
            verify_unix,
        );

        rb.put_int64(b"status", ERR_SEC_SUCCESS)?;
        rb.put_int64(b"result", outcome.trust_result)?;
        rb.put_int64(b"trust_result", outcome.trust_result)?;
        rb.put_bool(b"trusted", outcome.trusted)?;
        rb.put_int64(b"chain_length", outcome.chain_len as i64)?;
        rb.put_string(b"detail", outcome.detail.as_bytes())?;
        if !outcome.trusted {
            rb.put_string(b"error", outcome.detail.as_bytes())?;
        }
        rb.finish()
    }
}

impl SystemService for TrustdService {
    fn name(&self) -> &'static str {
        self.service_name
    }

    fn bootstrap_port(&self, process: &Process) -> Option<u32> {
        let existing = self.port.load(Ordering::Acquire);
        if existing != 0 && process.ports.has_receive(existing) {
            return Some(existing);
        }
        let candidate = process.ports.construct(0x10).ok()?;
        match self
            .port
            .compare_exchange(0, candidate, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => Some(candidate),
            Err(existing) => {
                process.ports.discard_unpublished(candidate);
                (existing != 0 && process.ports.has_receive(existing)).then_some(existing)
            }
        }
    }

    fn handle_mach(
        &self,
        request: &[u8],
        remote_dest: u32,
        _process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<MachServiceResult> {
        let port = self.port.load(Ordering::Acquire);
        if port == 0 || port != remote_dest || request.len() < 24 {
            return None;
        }
        let reply_port = u32::from_le_bytes(request[12..16].try_into().ok()?);
        let msg_id = u32::from_le_bytes(request[20..24].try_into().ok()?);
        if reply_port == 0 {
            return Some(MachServiceResult::Accepted);
        }
        let is_xpc = msg_id == 0x1000_0000
            || (msg_id & 0xffff_0000) == 0x4000_0000
            || msg_id == 0x7730_3074
            || msg_id == 0x7749_4e74
            || (request.len() >= 28 && request[24..28] == 0x4213_3742u32.to_le_bytes());
        if !is_xpc && reply_buf.len() >= 36 {
            let reply_id = msg_id.wrapping_add(100);
            reply_buf[0..4].copy_from_slice(&0x0000_1200u32.to_le_bytes());
            reply_buf[4..8].copy_from_slice(&36u32.to_le_bytes());
            reply_buf[8..12].copy_from_slice(&0u32.to_le_bytes());
            reply_buf[12..16].copy_from_slice(&reply_port.to_le_bytes());
            reply_buf[16..20].copy_from_slice(&0u32.to_le_bytes());
            reply_buf[20..24].copy_from_slice(&reply_id.to_le_bytes());
            reply_buf[24..32].copy_from_slice(&[0u8; 8]);
            reply_buf[32..36].copy_from_slice(&(-303i32).to_le_bytes());
            return Some(MachServiceResult::Reply(36));
        }
        None
    }

    fn can_handle_xpc(
        &self,
        _payload: &[u8],
        remote_dest: u32,
        _process: &Process,
        _connections: &[u32],
    ) -> bool {
        let port = self.port.load(Ordering::Acquire);
        port != 0 && port == remote_dest
    }

    fn handle_xpc(
        &self,
        payload: &[u8],
        reply_port: u32,
        _remote_dest: u32,
        _process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        if reply_port == 0 {
            return None;
        }
        self.dispatch_xpc(payload, reply_port, reply_buf)
    }

    fn handle(&self, request: &XpcMessage) -> Option<XpcMessage> {
        let mut reply_buf = [0u8; 4096];
        let len = self.dispatch_xpc(&request.raw, 0x103, &mut reply_buf)?;
        Some(XpcMessage::from_slice(&reply_buf[..len]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xpc::XpcArrayValueBuilder;

    fn send_req(
        svc: &TrustdService,
        build: impl FnOnce(&mut XpcReplyBuilder<'_>),
    ) -> Vec<u8> {
        let mut req_buf = [0u8; 2048];
        let mut rb = XpcReplyBuilder::new_simple(&mut req_buf, 0x103).unwrap();
        build(&mut rb);
        let len = rb.finish().unwrap();
        let reply = svc
            .handle(&XpcMessage::from_slice(&req_buf[24..len]))
            .expect("trustd reply");
        reply.raw
    }

    #[test]
    fn trustd_rejects_corrupt_der_certificate_with_fatal_trust_failure() {
        let svc = TrustdService::new();
        let reply = send_req(&svc, |b| {
            let mut arr_buf = [0u8; 256];
            let mut arr = XpcArrayValueBuilder::new(&mut arr_buf).unwrap();
            arr.push_data(b"not-a-valid-x509-der").unwrap();
            let arr_len = arr.finish();
            b.put_string(b"op", b"evaluate").unwrap();
            b.put_string(b"hostname", b"example.com").unwrap();
            b.put_raw_value(b"certificates", &arr_buf[..arr_len]).unwrap();
        });
        let root = XpcDecoder::parse_root(&reply[24..]).unwrap();
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(root, b"status").unwrap()),
            Some(ERR_SEC_SUCCESS)
        );
        assert_eq!(
            XpcDecoder::bool_val(XpcDecoder::dictionary_get(root, b"trusted").unwrap()),
            Some(false)
        );
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(root, b"result").unwrap()),
            Some(SEC_TRUST_RESULT_FATAL_TRUST_FAILURE)
        );
        assert_eq!(
            XpcDecoder::string(XpcDecoder::dictionary_get(root, b"detail").unwrap()),
            Some("bad_certificate_encoding")
        );
        assert_eq!(svc.engine().evaluations(), 1);
        assert_eq!(svc.engine().rejected_count(), 1);
    }

    #[test]
    fn trustd_returns_valid_reply_for_empty_or_metadata_requests() {
        let svc = TrustdService::new();
        let reply = send_req(&svc, |b| {
            b.put_string(b"op", b"trust_store_version").unwrap();
        });
        let root = XpcDecoder::parse_root(&reply[24..]).unwrap();
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(root, b"status").unwrap()),
            Some(ERR_SEC_SUCCESS)
        );
        assert_eq!(
            XpcDecoder::string(XpcDecoder::dictionary_get(root, b"source").unwrap()),
            Some("webpki-roots")
        );

        let empty_reply = send_req(&svc, |b| {
            b.put_uint64(b"operation", 1).unwrap();
        });
        let empty_root = XpcDecoder::parse_root(&empty_reply[24..]).unwrap();
        assert_eq!(
            XpcDecoder::bool_val(XpcDecoder::dictionary_get(empty_root, b"trusted").unwrap()),
            Some(true)
        );
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(empty_root, b"result").unwrap()),
            Some(SEC_TRUST_RESULT_UNSPECIFIED)
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn trustd_rejects_unparseable_asn1_sequence_via_webpki() {
        let svc = TrustdService::new();
        // Starts with 0x30 (ASN.1 SEQUENCE) so it reaches rustls WebPkiServerVerifier.
        let fake_der = vec![0x30, 0x82, 0x00, 0x04, 0x01, 0x02, 0x03, 0x04];
        let outcome = svc.engine().evaluate_chain(
            &[fake_der],
            &[],
            false,
            Some("apple.com"),
            &[],
            1_700_000_000,
        );
        assert!(!outcome.trusted);
        assert_eq!(outcome.trust_result, SEC_TRUST_RESULT_FATAL_TRUST_FAILURE);
        assert_eq!(outcome.detail, "bad_certificate_encoding");
    }
}
