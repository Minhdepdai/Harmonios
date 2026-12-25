//! High-performance async HTTP/2 + TLS + cached-DNS stack for guest NSURLSession.
//!
//! Replaces the legacy ArkTS `@kit.NetworkKit` + N-API JSON/Base64 polling bridge
//! with a direct in-process Tokio + reqwest/hyper (HTTP/2, rustls+ring, webpki-roots)
//! engine. Responses are pushed back via an immediate C callback with zero polling.

use std::collections::{HashMap, HashSet};
use std::ffi::c_char;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{
    AUTHORIZATION, CONTENT_LENGTH, CONTENT_TYPE, COOKIE, HOST, HeaderMap, HeaderName, HeaderValue,
    LOCATION, PROXY_AUTHORIZATION, SET_COOKIE,
};
use reqwest::redirect::Policy;
use reqwest::{Client, Method, StatusCode, Url};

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

const MAX_COOKIES: usize = 2048;
const MAX_REDIRECTS: usize = 10;
const MAX_TRACKED_FINAL_URLS: usize = 512;

#[derive(Clone, Debug)]
struct StoredCookie {
    name: String,
    value: String,
    domain: String,
    host_only: bool,
    path: String,
    secure: bool,
    expires: Option<SystemTime>,
}

/// Process-wide RFC 6265 in-memory cookie jar shared across HTTP/2, HTTP/1.1,
/// redirect hops, and HTTPDNS-pinned clients without requiring external crates.
struct InMemoryCookieJar {
    cookies: RwLock<HashMap<(String, String, String), StoredCookie>>,
}

impl InMemoryCookieJar {
    fn new() -> Self {
        Self {
            cookies: RwLock::new(HashMap::new()),
        }
    }

    fn default_cookie_path(req_path: &str) -> String {
        if !req_path.starts_with('/') {
            return "/".to_string();
        }
        match req_path.rfind('/') {
            Some(0) | None => "/".to_string(),
            Some(idx) => req_path[..idx].to_string(),
        }
    }

    fn is_ip_host(host: &str) -> bool {
        let stripped = host.trim_start_matches('[').trim_end_matches(']');
        stripped.parse::<IpAddr>().is_ok()
    }

    fn domain_matches(req_host: &str, cookie_domain: &str, host_only: bool) -> bool {
        if req_host == cookie_domain {
            return true;
        }
        if host_only || Self::is_ip_host(req_host) || cookie_domain.is_empty() {
            return false;
        }
        req_host.len() > cookie_domain.len()
            && req_host.ends_with(cookie_domain)
            && req_host.as_bytes()[req_host.len() - cookie_domain.len() - 1] == b'.'
    }

    fn path_matches(req_path: &str, cookie_path: &str) -> bool {
        if req_path == cookie_path {
            return true;
        }
        if let Some(rest) = req_path.strip_prefix(cookie_path) {
            return cookie_path.ends_with('/') || rest.starts_with('/');
        }
        false
    }

    fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
        let y = year - i64::from(month <= 2);
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = (y - era * 400) as u64;
        let m = month as u64;
        let d = day as u64;
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146097 + doe as i64 - 719468
    }

    fn parse_month(token: &str) -> Option<u32> {
        match token.to_ascii_lowercase().as_str() {
            "jan" => Some(1),
            "feb" => Some(2),
            "mar" => Some(3),
            "apr" => Some(4),
            "may" => Some(5),
            "jun" => Some(6),
            "jul" => Some(7),
            "aug" => Some(8),
            "sep" => Some(9),
            "oct" => Some(10),
            "nov" => Some(11),
            "dec" => Some(12),
            _ => None,
        }
    }

    fn parse_http_date(raw: &str) -> Option<SystemTime> {
        let s = raw.trim();
        let after_comma = s.split_once(',').map(|(_, r)| r.trim()).unwrap_or(s);
        let parts: Vec<&str> = after_comma
            .split(|c: char| c.is_ascii_whitespace() || c == '-')
            .filter(|p| !p.is_empty())
            .collect();
        if parts.len() < 4 {
            return None;
        }
        let day: u32 = parts[0].parse().ok()?;
        let month: u32 = Self::parse_month(parts[1])?;
        let mut year: i64 = parts[2].parse().ok()?;
        if year < 100 {
            year += if year >= 70 { 1900 } else { 2000 };
        }
        let mut hms = parts[3].split(':');
        let hour: u64 = hms.next()?.parse().ok()?;
        let min: u64 = hms.next()?.parse().ok()?;
        let sec: u64 = hms.next()?.parse().ok()?;
        if !(1..=31).contains(&day) || hour > 23 || min > 59 || sec > 60 {
            return None;
        }
        let days = Self::days_from_civil(year, month, day);
        let total_secs = days.checked_mul(86_400)?
            .checked_add((hour * 3600 + min * 60 + sec) as i64)?;
        if total_secs <= 0 {
            Some(UNIX_EPOCH)
        } else {
            Some(UNIX_EPOCH + Duration::from_secs(total_secs as u64))
        }
    }

    fn store_from_headers(&self, url: &Url, headers: &HeaderMap) {
        let Some(host_raw) = url.host_str() else {
            return;
        };
        let req_host = host_raw.to_ascii_lowercase();
        let now = SystemTime::now();

        let mut parsed_updates = Vec::new();
        for hv in headers.get_all(SET_COOKIE) {
            let Ok(raw) = hv.to_str() else {
                continue;
            };
            let mut parts = raw.split(';');
            let Some(name_val) = parts.next() else {
                continue;
            };
            let Some((raw_name, raw_val)) = name_val.split_once('=') else {
                continue;
            };
            let name = raw_name.trim().to_string();
            if name.is_empty() {
                continue;
            }
            let value = raw_val.trim().to_string();

            let mut domain = req_host.clone();
            let mut host_only = true;
            let mut path = Self::default_cookie_path(url.path());
            let mut secure = false;
            let mut max_age: Option<i64> = None;
            let mut expires: Option<SystemTime> = None;
            let mut invalid_domain = false;

            for attr in parts {
                let attr = attr.trim();
                if attr.is_empty() {
                    continue;
                }
                if let Some((ak, av)) = attr.split_once('=') {
                    let key = ak.trim().to_ascii_lowercase();
                    let val = av.trim();
                    match key.as_str() {
                        "domain" => {
                            let d = val.trim_start_matches('.').to_ascii_lowercase();
                            if !d.is_empty() {
                                if Self::domain_matches(&req_host, &d, false) {
                                    domain = d;
                                    host_only = false;
                                } else {
                                    invalid_domain = true;
                                }
                            }
                        }
                        "path" => {
                            if val.starts_with('/') {
                                path = val.to_string();
                            }
                        }
                        "max-age" => {
                            if let Ok(secs) = val.parse::<i64>() {
                                max_age = Some(secs);
                            }
                        }
                        "expires" => {
                            if let Some(ts) = Self::parse_http_date(val) {
                                expires = Some(ts);
                            }
                        }
                        _ => {}
                    }
                } else if attr.eq_ignore_ascii_case("secure") {
                    secure = true;
                }
            }

            if invalid_domain {
                continue;
            }
            let final_expires = if let Some(secs) = max_age {
                if secs <= 0 {
                    Some(UNIX_EPOCH)
                } else {
                    Some(now + Duration::from_secs(secs as u64))
                }
            } else {
                expires
            };
            let expired = final_expires.is_some_and(|exp| exp <= now);
            parsed_updates.push((
                (domain.clone(), path.clone(), name.clone()),
                if expired {
                    None
                } else {
                    Some(StoredCookie {
                        name,
                        value,
                        domain,
                        host_only,
                        path,
                        secure,
                        expires: final_expires,
                    })
                },
            ));
        }

        if parsed_updates.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.cookies.write() {
            for (key, maybe_cookie) in parsed_updates {
                match maybe_cookie {
                    Some(cookie) => {
                        if guard.len() >= MAX_COOKIES && !guard.contains_key(&key) {
                            guard.retain(|_, c| c.expires.is_none_or(|exp| exp > now));
                        }
                        if guard.len() < MAX_COOKIES || guard.contains_key(&key) {
                            guard.insert(key, cookie);
                        }
                    }
                    None => {
                        guard.remove(&key);
                    }
                }
            }
        }
    }

    fn cookie_header_for(&self, url: &Url) -> Option<String> {
        let req_host = url.host_str()?.to_ascii_lowercase();
        let req_path = url.path();
        let is_https = url.scheme().eq_ignore_ascii_case("https");
        let now = SystemTime::now();

        let guard = self.cookies.read().ok()?;
        let mut matched: Vec<(&str, &str, usize)> = Vec::new();
        for cookie in guard.values() {
            if cookie.secure && !is_https {
                continue;
            }
            if cookie.expires.is_some_and(|exp| exp <= now) {
                continue;
            }
            if !Self::domain_matches(&req_host, &cookie.domain, cookie.host_only) {
                continue;
            }
            if !Self::path_matches(req_path, &cookie.path) {
                continue;
            }
            matched.push((&cookie.name, &cookie.value, cookie.path.len()));
        }
        if matched.is_empty() {
            return None;
        }
        matched.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(b.0)));
        let mut out = String::new();
        for (idx, (k, v, _)) in matched.into_iter().enumerate() {
            if idx > 0 {
                out.push_str("; ");
            }
            out.push_str(k);
            out.push('=');
            out.push_str(v);
        }
        Some(out)
    }

    fn attach_cookies(&self, url: &Url, headers: &mut HeaderMap) {
        let Some(jar_hdr) = self.cookie_header_for(url) else {
            return;
        };
        let existing_vals: Vec<String> = headers
            .get_all(COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect();
        let combined = if existing_vals.is_empty() {
            jar_hdr
        } else {
            let existing_joined = existing_vals.join("; ");
            let mut seen_names: HashSet<String> = HashSet::new();
            for pair in existing_joined.split(';') {
                if let Some((n, _)) = pair.split_once('=') {
                    let trimmed = n.trim();
                    if !trimmed.is_empty() {
                        seen_names.insert(trimmed.to_string());
                    }
                }
            }
            let mut out = existing_joined;
            for pair in jar_hdr.split("; ") {
                if let Some((n, _)) = pair.split_once('=') {
                    if !seen_names.contains(n.trim()) {
                        out.push_str("; ");
                        out.push_str(pair);
                    }
                }
            }
            out
        };
        if let Ok(hv) = HeaderValue::from_str(&combined) {
            headers.insert(COOKIE, hv);
        }
    }
}

static FINAL_URLS: OnceLock<RwLock<HashMap<u64, String>>> = OnceLock::new();

fn record_final_url(request_id: u64, url: String) {
    let map = FINAL_URLS.get_or_init(|| RwLock::new(HashMap::new()));
    if let Ok(mut guard) = map.write() {
        if guard.len() >= MAX_TRACKED_FINAL_URLS {
            guard.clear();
        }
        guard.insert(request_id, url);
    }
}

/// Retrieve and remove the final (post-redirect) URL for `request_id`.
///
/// Copies up to `out_cap.saturating_sub(1)` bytes plus a NUL terminator into
/// `out_buf` and returns the full URL byte length (or 0 if none was recorded).
///
/// # Safety
/// `out_buf` may be null (to query length) or point to `out_cap` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn hm_rust_http_take_final_url(
    request_id: u64,
    out_buf: *mut c_char,
    out_cap: usize,
) -> usize {
    let Some(map) = FINAL_URLS.get() else {
        return 0;
    };
    let url = {
        let Ok(mut guard) = map.write() else {
            return 0;
        };
        guard.remove(&request_id)
    };
    let Some(url) = url else {
        return 0;
    };
    let bytes = url.as_bytes();
    if !out_buf.is_null() && out_cap > 0 {
        let copy_len = bytes.len().min(out_cap - 1);
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), out_buf as *mut u8, copy_len);
        *(out_buf as *mut u8).add(copy_len) = 0;
    }
    bytes.len()
}

struct HttpEngine {
    rt: tokio::runtime::Runtime,
    client: Client,
    http1_client: Client,
    tls_cfg_h1: rustls::ClientConfig,
    cookie_jar: Arc<InMemoryCookieJar>,
}

static HTTP_ENGINE: OnceLock<Option<HttpEngine>> = OnceLock::new();

fn build_tls_config(alpn: Vec<Vec<u8>>) -> Option<rustls::ClientConfig> {
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());

    let mut root_store = rustls::RootCertStore::empty();
    root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

    let mut tls_cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .ok()?
        .with_root_certificates(root_store)
        .with_no_client_auth();
    tls_cfg.alpn_protocols = alpn;
    Some(tls_cfg)
}

fn build_engine() -> Option<HttpEngine> {
    let tls_cfg = build_tls_config(vec![b"h2".to_vec(), b"http/1.1".to_vec()])?;
    let tls_cfg_h1 = build_tls_config(vec![b"http/1.1".to_vec()])?;

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("hm-http-io")
        .enable_all()
        .build()
        .ok()?;

    let dns = Arc::new(CachedDnsResolver::new());
    let cookie_jar = Arc::new(InMemoryCookieJar::new());
    let client = Client::builder()
        .use_preconfigured_tls(tls_cfg)
        .dns_resolver(dns.clone())
        .redirect(Policy::none())
        .pool_max_idle_per_host(16)
        .pool_idle_timeout(Duration::from_secs(90))
        .tcp_nodelay(true)
        .tcp_keepalive(Duration::from_secs(30))
        .http2_keep_alive_interval(Duration::from_secs(20))
        .http2_keep_alive_while_idle(true)
        .connect_timeout(Duration::from_secs(15))
        .build()
        .ok()?;

    // Fallback HTTP/1.1 client for CDNs whose HTTP/2 stack trips hyper's strict
    // flow-control / stream-reset checks on large media/resource downloads.
    let http1_client = Client::builder()
        .use_preconfigured_tls(tls_cfg_h1)
        .dns_resolver(dns)
        .redirect(Policy::none())
        .pool_max_idle_per_host(16)
        .pool_idle_timeout(Duration::from_secs(90))
        .tcp_nodelay(true)
        .tcp_keepalive(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(15))
        .build()
        .ok()?;

    Some(HttpEngine {
        rt,
        client,
        http1_client,
        tls_cfg_h1: {
            let mut root_store = rustls::RootCertStore::empty();
            root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            #[allow(deprecated)]
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let mut cfg = rustls::ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .ok()?
                .with_root_certificates(root_store)
                .with_no_client_auth();
            cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
            cfg
        },
        cookie_jar,
    })
}

/// Detect HTTPDNS requests targeting `https://<ip>[:port]/...` with a domain `Host:` header.
/// Returns `(rewritten_url, domain_host, target_socket_addr)` so `reqwest` validates TLS
/// against the real hostname while still connecting to the HTTPDNS IP.
fn rewrite_httpdns_target(url: &str, headers: &HeaderMap) -> Option<(String, String, SocketAddr)> {
    let rest = url.strip_prefix("https://")?;
    let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..auth_end];
    let tail = &rest[auth_end..];
    let (ip_str, port) = if let Some(after_bracket) = authority.strip_prefix('[') {
        let close = after_bracket.find(']')?;
        let ip_part = &after_bracket[..close];
        let port_part = &after_bracket[close + 1..];
        let port = if port_part.is_empty() {
            443u16
        } else {
            port_part.strip_prefix(':')?.parse::<u16>().ok()?
        };
        (ip_part, port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        (h, p.parse::<u16>().ok()?)
    } else {
        (authority, 443u16)
    };
    let ip: IpAddr = ip_str.parse().ok()?;
    let host_val = headers.get(HOST)?.to_str().ok()?.trim();
    if host_val.is_empty() || host_val.contains(['/', ' ', '\t', '@']) {
        return None;
    }
    let domain = if let Some((d, _)) = host_val.rsplit_once(':') {
        d
    } else {
        host_val
    };
    if domain.is_empty() || domain.parse::<IpAddr>().is_ok() {
        return None;
    }
    let rewritten = if port == 443 {
        format!("https://{domain}{tail}")
    } else {
        format!("https://{domain}:{port}{tail}")
    };
    Some((rewritten, domain.to_string(), SocketAddr::new(ip, port)))
}

fn engine() -> Option<&'static HttpEngine> {
    HTTP_ENGINE.get_or_init(build_engine).as_ref()
}

fn format_reqwest_error(err: &reqwest::Error) -> String {
    use std::error::Error;
    let mut msg = err.to_string();
    let mut src = err.source();
    let mut depth = 0;
    while let Some(cause) = src {
        if depth >= 3 {
            break;
        }
        msg.push_str(" | cause: ");
        msg.push_str(&cause.to_string());
        src = cause.source();
        depth += 1;
    }
    msg
}

fn map_reqwest_error(err: &reqwest::Error) -> (i32, String) {
    let msg = format_reqwest_error(err);
    let lower = msg.to_ascii_lowercase();
    let code = if err.is_timeout() {
        -1001 // NSURLErrorTimedOut
    } else if err.is_builder() {
        -1000 // NSURLErrorBadURL
    } else if err.is_redirect() {
        -1007 // NSURLErrorHTTPTooManyRedirects
    } else if err.is_connect() {
        if lower.contains("dns")
            || lower.contains("lookup")
            || lower.contains("resolve")
            || lower.contains("no address")
        {
            -1003 // NSURLErrorCannotFindHost
        } else if lower.contains("tls")
            || lower.contains("ssl")
            || lower.contains("certificate")
            || lower.contains("handshake")
        {
            -1200 // NSURLErrorSecureConnectionFailed
        } else {
            -1004 // NSURLErrorCannotConnectToHost
        }
    } else if lower.contains("tls")
        || lower.contains("ssl")
        || lower.contains("certificate")
        || lower.contains("handshake")
    {
        -1200 // NSURLErrorSecureConnectionFailed
    } else if err.is_decode() {
        -1015 // NSURLErrorCannotDecodeRawData
    } else if err.is_body() {
        -1005 // NSURLErrorNetworkConnectionLost
    } else {
        -1009 // NSURLErrorNotConnectedToInternet
    };
    (code, msg)
}

fn headers_to_json(headers: &HeaderMap, redirected_final_url: Option<&str>) -> String {
    let mut map = serde_json::Map::with_capacity(headers.len() + usize::from(redirected_final_url.is_some()));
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
    if let Some(final_url) = redirected_final_url {
        map.entry("x-harmonios-final-url".to_string())
            .or_insert_with(|| serde_json::Value::String(final_url.to_string()));
    }
    serde_json::Value::Object(map).to_string()
}

fn is_redirect_status(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::MOVED_PERMANENTLY
            | StatusCode::FOUND
            | StatusCode::SEE_OTHER
            | StatusCode::TEMPORARY_REDIRECT
            | StatusCode::PERMANENT_REDIRECT
    )
}

fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme().eq_ignore_ascii_case(b.scheme())
        && a.host_str().map(|h| h.to_ascii_lowercase())
            == b.host_str().map(|h| h.to_ascii_lowercase())
        && a.port_or_known_default() == b.port_or_known_default()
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
    let http1_client = eng.http1_client.clone();
    let cookie_jar = eng.cookie_jar.clone();
    let httpdns = rewrite_httpdns_target(&url_str, &hdr_map);
    let tls_cfg_h1 = if httpdns.is_some() {
        Some(eng.tls_cfg_h1.clone())
    } else {
        None
    };

    eng.rt.spawn(async move {
        let parsed_method = Method::from_bytes(method_str.as_bytes()).unwrap_or(Method::GET);
        let can_retry_h1 = parsed_method == Method::GET || parsed_method == Method::HEAD;

        let (eff_url, eff_headers, httpdns_client) =
            if let (Some((rewritten, domain, addr)), Some(tls_cfg)) = (httpdns, tls_cfg_h1) {
                let mut h = hdr_map.clone();
                h.remove(HOST);
                let c = Client::builder()
                    .use_preconfigured_tls(tls_cfg)
                    .resolve(&domain, addr)
                    .redirect(Policy::none())
                    .tcp_nodelay(true)
                    .connect_timeout(Duration::from_secs(15))
                    .build()
                    .ok();
                if let Some(c) = c {
                    (rewritten, h, Some(c))
                } else {
                    (url_str, hdr_map, None)
                }
            } else {
                (url_str, hdr_map, None)
            };

        let exec_once = |initial_client: &Client, fallback_client: &Client| {
            let start_url = eff_url.clone();
            let start_headers = eff_headers.clone();
            let start_method = parsed_method.clone();
            let start_body = body_vec.clone();
            let jar = cookie_jar.clone();
            let initial_client = initial_client.clone();
            let fallback_client = fallback_client.clone();
            async move {
                let deadline = Instant::now() + req_timeout;
                let mut cur_url = Url::parse(&start_url).ok();
                let mut cur_url_str = start_url.clone();
                let mut cur_method = start_method;
                let mut cur_headers = start_headers;
                let mut cur_body = start_body;
                let mut use_initial = true;

                for hop in 0..=MAX_REDIRECTS {
                    let mut hop_headers = cur_headers.clone();
                    if let Some(ref parsed_url) = cur_url {
                        jar.attach_cookies(parsed_url, &mut hop_headers);
                    }
                    let remaining = deadline
                        .saturating_duration_since(Instant::now())
                        .max(Duration::from_millis(100));
                    let active_client = if use_initial {
                        &initial_client
                    } else {
                        &fallback_client
                    };
                    let mut builder = active_client
                        .request(cur_method.clone(), &cur_url_str)
                        .headers(hop_headers)
                        .timeout(remaining);
                    if !cur_body.is_empty() {
                        builder = builder.body(cur_body.clone());
                    }
                    let resp = builder.send().await?;
                    let resp_url = resp.url().clone();
                    jar.store_from_headers(&resp_url, resp.headers());
                    let status = resp.status();

                    if hop < MAX_REDIRECTS && is_redirect_status(status) {
                        if let Some(loc) = resp
                            .headers()
                            .get(LOCATION)
                            .and_then(|v| v.to_str().ok())
                        {
                            if let Ok(next_url) = resp_url.join(loc.trim()) {
                                if matches!(next_url.scheme(), "http" | "https") {
                                    if !same_origin(&resp_url, &next_url) {
                                        cur_headers.remove(AUTHORIZATION);
                                        cur_headers.remove(PROXY_AUTHORIZATION);
                                        cur_headers.remove(COOKIE);
                                        cur_headers.remove(HOST);
                                        use_initial = false;
                                    }
                                    if status == StatusCode::SEE_OTHER
                                        || ((status == StatusCode::MOVED_PERMANENTLY
                                            || status == StatusCode::FOUND)
                                            && cur_method == Method::POST)
                                    {
                                        if cur_method != Method::HEAD {
                                            cur_method = Method::GET;
                                        }
                                        cur_body.clear();
                                        cur_headers.remove(CONTENT_LENGTH);
                                        cur_headers.remove(CONTENT_TYPE);
                                    }
                                    cur_url_str = next_url.to_string();
                                    cur_url = Some(next_url);
                                    continue;
                                }
                            }
                        }
                    }

                    let final_url = resp_url.to_string();
                    let redirected = final_url != start_url;
                    let hdrs_json = headers_to_json(
                        resp.headers(),
                        redirected.then_some(final_url.as_str()),
                    );
                    let bytes = resp.bytes().await?;
                    return Ok::<_, reqwest::Error>((
                        status.as_u16() as i32,
                        hdrs_json,
                        bytes,
                        final_url,
                    ));
                }
                unreachable!()
            }
        };

        let result = if let Some(ref pinned) = httpdns_client {
            exec_once(pinned, &client).await
        } else {
            match exec_once(&client, &client).await {
                Ok(ok) => Ok(ok),
                Err(e) if can_retry_h1 && (e.is_body() || e.is_decode()) => {
                    exec_once(&http1_client, &http1_client).await
                }
                Err(e) => Err(e),
            }
        };

        match result {
            Ok((status, hdrs_json, bytes, final_url)) => {
                record_final_url(request_id, final_url);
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
    });

    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookie_jar_stores_matches_merges_and_expires_cookies() {
        let jar = InMemoryCookieJar::new();
        let login_url = Url::parse("https://auth.example.com/api/v1/login").unwrap();
        let mut resp_headers = HeaderMap::new();
        resp_headers.append(
            SET_COOKIE,
            HeaderValue::from_static("sid=abc123; Domain=.example.com; Path=/; Secure; HttpOnly"),
        );
        resp_headers.append(
            SET_COOKIE,
            HeaderValue::from_static("local=only_auth; Path=/api"),
        );
        resp_headers.append(
            SET_COOKIE,
            HeaderValue::from_static("evil=nope; Domain=other.com; Path=/"),
        );
        jar.store_from_headers(&login_url, &resp_headers);

        // Subdomain HTTPS request receives domain-scoped `sid`, not host-only `local` or rejected `evil`.
        let api_url = Url::parse("https://api.example.com/data").unwrap();
        assert_eq!(jar.cookie_header_for(&api_url).as_deref(), Some("sid=abc123"));

        // Plain HTTP does not send `Secure` cookie.
        let insecure_url = Url::parse("http://api.example.com/data").unwrap();
        assert_eq!(jar.cookie_header_for(&insecure_url), None);

        // Same host & matching path receives both `local` (more specific path first) and `sid`.
        let auth_sub = Url::parse("https://auth.example.com/api/profile").unwrap();
        assert_eq!(
            jar.cookie_header_for(&auth_sub).as_deref(),
            Some("local=only_auth; sid=abc123")
        );

        // Explicit Cookie header merges without duplicating caller-supplied keys.
        let mut req_headers = HeaderMap::new();
        req_headers.insert(COOKIE, HeaderValue::from_static("sid=override"));
        jar.attach_cookies(&auth_sub, &mut req_headers);
        assert_eq!(
            req_headers.get(COOKIE).and_then(|v| v.to_str().ok()),
            Some("sid=override; local=only_auth")
        );

        // Max-Age=0 deletes cookie.
        let mut logout_headers = HeaderMap::new();
        logout_headers.append(
            SET_COOKIE,
            HeaderValue::from_static("sid=; Domain=.example.com; Path=/; Max-Age=0"),
        );
        jar.store_from_headers(&login_url, &logout_headers);
        assert_eq!(jar.cookie_header_for(&api_url), None);
    }

    #[test]
    fn headers_json_includes_final_url_only_when_redirected() {
        let mut h = HeaderMap::new();
        h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        let plain = headers_to_json(&h, None);
        assert!(!plain.contains("x-harmonios-final-url"));
        let redir = headers_to_json(&h, Some("https://cdn.example.com/final"));
        assert!(redir.contains("\"x-harmonios-final-url\":\"https://cdn.example.com/final\""));
    }
}
