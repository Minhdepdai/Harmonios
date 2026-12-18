//! High-performance async HTTP/2 + TLS + cached-DNS stack for guest NSURLSession.
//!
//! Replaces the legacy ArkTS `@kit.NetworkKit` + N-API JSON/Base64 polling bridge
//! with a direct in-process Tokio + reqwest/hyper (HTTP/2, rustls+ring, webpki-roots)
//! engine. Responses are pushed back via an immediate C callback with zero polling.

use std::collections::HashMap;
use std::ffi::c_char;
use std::net::SocketAddr;
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant};

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, Method};

#[repr(C)]
pub struct HmHttpHeaderKV {
    pub name: *const c_char,
    pub name_len: usize,
    pub value: *const c_char,
    pub value_len: usize,
}

pub type HmHttpCompleteCb = extern "C" fn(
    request_id: u64,
    status_code: i32,
    headers_json: *const c_char,
    headers_json_len: usize,
    body: *const u8,
    body_len: usize,
    error_code: i32,
    error_msg: *const c_char,
    error_msg_len: usize,
);

/// In-memory TTL DNS cache to eliminate repeated `getaddrinfo` latency on hot API hosts.
struct CachedDnsResolver {
    cache: RwLock<HashMap<String, (Vec<SocketAddr>, Instant)>>,
}

impl CachedDnsResolver {
    fn new() -> Self {
        Self {
            cache: RwLock::new(HashMap::new()),
        }
    }
}

impl Resolve for CachedDnsResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_ascii_lowercase();
        let now = Instant::now();
        if let Ok(guard) = self.cache.read() {
            if let Some((addrs, expires)) = guard.get(&host) {
                if *expires > now && !addrs.is_empty() {
                    let cloned = addrs.clone();
                    return Box::pin(async move {
                        let iter: Addrs = Box::new(cloned.into_iter());
                        Ok(iter)
                    });
                }
            }
        }
        let cache_ptr = &self.cache as *const RwLock<HashMap<String, (Vec<SocketAddr>, Instant)>> as usize;
        Box::pin(async move {
            let lookup_host = host.clone();
            let resolved: Vec<SocketAddr> = tokio::net::lookup_host((lookup_host.as_str(), 0))
                .await
                .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send + Sync>)?
                .collect();
            if !resolved.is_empty() {
                // SAFETY: CachedDnsResolver lives inside the global OnceLock<HttpEngine>
                // for the lifetime of the process.
                let cache = unsafe {
                    &*(cache_ptr as *const RwLock<HashMap<String, (Vec<SocketAddr>, Instant)>>)
                };
                if let Ok(mut guard) = cache.write() {
                    if guard.len() > 256 {
                        let t = Instant::now();
                        guard.retain(|_, (_, exp)| *exp > t);
                    }
                    guard.insert(host, (resolved.clone(), Instant::now() + Duration::from_secs(120)));
                }
            }
            let iter: Addrs = Box::new(resolved.into_iter());
            Ok(iter)
        })
    }
}

struct HttpEngine {
    rt: tokio::runtime::Runtime,
    client: Client,
}

static HTTP_ENGINE: OnceLock<Option<HttpEngine>> = OnceLock::new();

fn build_engine() -> Option<HttpEngine> {
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());

    let mut root_store = rustls::RootCertStore::empty();
    root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

    let mut tls_cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .ok()?
        .with_root_certificates(root_store)
        .with_no_client_auth();
    tls_cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("hm-http-io")
        .enable_all()
        .build()
        .ok()?;

    let client = Client::builder()
        .use_preconfigured_tls(tls_cfg)
        .dns_resolver(Arc::new(CachedDnsResolver::new()))
        .pool_max_idle_per_host(16)
        .pool_idle_timeout(Duration::from_secs(90))
        .tcp_nodelay(true)
        .tcp_keepalive(Duration::from_secs(30))
        .http2_adaptive_window(true)
        .http2_keep_alive_interval(Duration::from_secs(20))
        .http2_keep_alive_while_idle(true)
        .connect_timeout(Duration::from_secs(15))
        .build()
        .ok()?;

    Some(HttpEngine { rt, client })
}

fn engine() -> Option<&'static HttpEngine> {
    HTTP_ENGINE.get_or_init(build_engine).as_ref()
}

fn map_reqwest_error(err: &reqwest::Error) -> (i32, String) {
    let msg = err.to_string();
    let code = if err.is_timeout() {
        -1001 // NSURLErrorTimedOut
    } else if err.is_connect() {
        if msg.contains("dns") || msg.contains("lookup") || msg.contains("resolve") {
            -1003 // NSURLErrorCannotFindHost
        } else {
            -1004 // NSURLErrorCannotConnectToHost
        }
    } else if msg.contains("tls") || msg.contains("certificate") || msg.contains("handshake") {
        -1200 // NSURLErrorSecureConnectionFailed
    } else {
        -1009 // NSURLErrorNotConnectedToInternet
    };
    (code, msg)
}

fn headers_to_json(headers: &HeaderMap) -> String {
    let mut map = serde_json::Map::with_capacity(headers.len());
    for (k, v) in headers.iter() {
        if let Ok(val_str) = v.to_str() {
            let key = k.as_str().to_string();
            if let Some(serde_json::Value::String(existing)) = map.get_mut(&key) {
                existing.push_str(", ");
                existing.push_str(val_str);
            } else {
                map.insert(key, serde_json::Value::String(val_str.to_string()));
            }
        }
    }
    serde_json::Value::Object(map).to_string()
}

/// Submit an async HTTP/HTTPS request directly to the Rust Tokio + reqwest engine.
///
/// Copies all request parameters before returning, then invokes `on_complete`
/// on the Tokio worker thread as soon as the response or error arrives.
///
/// # Safety
/// Pointers must remain valid for the duration of this call only.
#[no_mangle]
pub unsafe extern "C" fn hm_rust_http_submit(
    request_id: u64,
    method: *const c_char,
    method_len: usize,
    url: *const c_char,
    url_len: usize,
    headers: *const HmHttpHeaderKV,
    header_count: usize,
    body: *const u8,
    body_len: usize,
    timeout_ms: u32,
    on_complete: Option<HmHttpCompleteCb>,
) -> bool {
    let Some(cb) = on_complete else {
        return false;
    };
    let Some(eng) = engine() else {
        return false;
    };
    if url.is_null() || url_len == 0 {
        return false;
    }

    let method_str = if !method.is_null() && method_len > 0 {
        String::from_utf8_lossy(std::slice::from_raw_parts(method as *const u8, method_len))
            .into_owned()
    } else {
        "GET".to_string()
    };
    let url_str = String::from_utf8_lossy(std::slice::from_raw_parts(url as *const u8, url_len))
        .into_owned();

    let mut hdr_map = HeaderMap::new();
    if !headers.is_null() && header_count > 0 {
        let slice = std::slice::from_raw_parts(headers, header_count.min(128));
        for kv in slice {
            if kv.name.is_null() || kv.name_len == 0 || kv.value.is_null() {
                continue;
            }
            let n = std::slice::from_raw_parts(kv.name as *const u8, kv.name_len);
            let v = std::slice::from_raw_parts(kv.value as *const u8, kv.value_len);
            if let (Ok(hn), Ok(hv)) = (HeaderName::from_bytes(n), HeaderValue::from_bytes(v)) {
                hdr_map.append(hn, hv);
            }
        }
    }

    let body_vec = if !body.is_null() && body_len > 0 {
        std::slice::from_raw_parts(body, body_len).to_vec()
    } else {
        Vec::new()
    };

    let req_timeout = Duration::from_millis(if timeout_ms > 0 { timeout_ms as u64 } else { 30_000 });
    let client = eng.client.clone();

    eng.rt.spawn(async move {
        let parsed_method = Method::from_bytes(method_str.as_bytes()).unwrap_or(Method::GET);
        let mut builder = client
            .request(parsed_method, &url_str)
            .headers(hdr_map)
            .timeout(req_timeout);
        if !body_vec.is_empty() {
            builder = builder.body(body_vec);
        }

        match builder.send().await {
            Ok(resp) => {
                let status = resp.status().as_u16() as i32;
                let hdrs_json = headers_to_json(resp.headers());
                match resp.bytes().await {
                    Ok(bytes) => {
                        cb(
                            request_id,
                            status,
                            hdrs_json.as_ptr() as *const c_char,
                            hdrs_json.len(),
                            bytes.as_ptr(),
                            bytes.len(),
                            0,
                            std::ptr::null(),
                            0,
                        );
                    }
                    Err(e) => {
                        let (code, msg) = map_reqwest_error(&e);
                        cb(
                            request_id,
                            0,
                            b"{}".as_ptr() as *const c_char,
                            2,
                            std::ptr::null(),
                            0,
                            code,
                            msg.as_ptr() as *const c_char,
                            msg.len(),
                        );
                    }
                }
            }
            Err(e) => {
                let (code, msg) = map_reqwest_error(&e);
                cb(
                    request_id,
                    0,
                    b"{}".as_ptr() as *const c_char,
                    2,
                    std::ptr::null(),
                    0,
                    code,
                    msg.as_ptr() as *const c_char,
                    msg.len(),
                );
            }
        }
    });

    true
}
