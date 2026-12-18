use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemSnapshot {
    pub total_pss_mb: f64,
    pub gl_mb: f64,
    pub graph_mb: f64,
    pub native_heap_mb: f64,
    pub ark_ts_heap_mb: f64,
    pub anon_other_mb: f64,
    pub so_mb: f64,
    pub gpu_used_mb: f64,
    pub gpu_alloc_mb: f64,
    pub gpu_host_mb: f64,
    pub vk_image_mb: f64,
    pub vk_buffer_mb: f64,
    pub vk_default_mb: f64,
    pub vk_shader_mb: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaintStages {
    pub guest: u64,
    pub paint: u64,
    pub walk_ms: f64,
    pub flush_ms: f64,
    pub render_ms: f64,
    pub regions: u64,
    pub present_mode: String,
    pub present_ms: f64,
    pub t: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderStages {
    pub frame: u64,
    pub setup_ms: f64,
    pub begin_frame_ms: f64,
    pub carender_ms: f64,
    pub fence_ms: f64,
    pub drain_ms: f64,
    pub get_bytes_ms: f64,
    pub copy_wait_ms: f64,
    pub copy_ms: f64,
    pub draw_us: u64,
    pub draw_count: u64,
    pub buffer_us: u64,
    pub buffer_count: u64,
    pub pipeline_us: u64,
    pub pipeline_count: u64,
    pub texture_us: u64,
    pub texture_count: u64,
    pub lookup_us: u64,
    pub lookup_count: u64,
    pub t: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuAudit {
    pub frame: u64,
    pub images_made: u64,
    pub images_destroyed: u64,
    pub recycled: u64,
    pub parked: u64,
    pub evicted: u64,
    pub mem_allocated: u64,
    pub mem_freed: u64,
    pub kept: u64,
    pub pooled: u64,
    pub t: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuPidStat {
    pub pid: u32,
    pub commits: u32,
    pub passes: u32,
    pub draws: u32,
    pub wait_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VpmPerfSnapshot {
    pub active: bool,
    pub fps: f64,
    pub frames_1s: u32,
    pub vsync_hz: u32,
    pub dt_p50_ms: f64,
    pub dt_p95_ms: f64,
    pub dt_p99_ms: f64,
    pub present_p50_ms: f64,
    pub present_p95_ms: f64,
    pub present_p99_ms: f64,
    pub draws_per_sec: u64,
    pub passes_per_sec: u64,
    pub touch_to_present_ms: f64,
    pub direct_scanout: bool,
    pub overlays: u64,
    pub glass_batches: u64,
    pub bb_enc_ms: u64,
    pub bb_enc_rust_ms: u64,
    pub bb_draw_ms: u64,
    pub bb_end_ms: u64,
    pub bb_commit_ms: u64,
    pub bb_set_ms: u64,
    pub bb_res_ms: u64,
    pub sw_fence_us: u64,
    pub sw_sched_us: u64,
    pub sw_acquire_us: u64,
    pub m2v_inline: u64,
    pub m2v_non_inline: u64,
    pub traps_per_sec: f64,
    pub traps_fast_per_sec: f64,
    pub traps_slow_per_sec: f64,
    pub top_gpu_pids: Vec<GpuPidStat>,
    pub updated_at: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    pub ts: String,
    pub pid: u64,
    pub tid: u64,
    pub level: String,
    pub tag: String,
    pub msg: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkRequest {
    pub id: String,
    pub seq: u64,
    pub source: String,
    pub resource_type: String,
    pub method: String,
    pub url: String,
    pub host: String,
    pub path: String,
    pub status: i32,
    pub status_text: String,
    pub state: String,
    pub mime_type: String,
    pub req_size: u64,
    pub resp_size: u64,
    pub started_at: f64,
    pub finished_at: Option<f64>,
    pub duration_ms: f64,
    pub start_ts: String,
    pub error_code: i32,
    pub error_msg: String,
    pub req_headers: BTreeMap<String, String>,
    pub resp_headers: BTreeMap<String, String>,
    pub req_body: String,
    pub req_body_binary: bool,
    pub resp_body: String,
    pub resp_body_binary: bool,
}

#[derive(Debug, Clone)]
pub enum NetEvent {
    HttpReq {
        id: u64,
        method: String,
        url: String,
        req_size: u64,
        req_headers: BTreeMap<String, String>,
        req_body: String,
        req_body_binary: bool,
    },
    HttpResp {
        id: u64,
        status: i32,
        resp_size: u64,
        error_code: i32,
        error_msg: String,
        resp_headers: BTreeMap<String, String>,
        resp_body: String,
        resp_body_binary: bool,
    },
    WebViewLoad {
        wv_id: u64,
        url: String,
    },
    WebViewFinish {
        wv_id: u64,
        url: String,
        title: String,
        failed: bool,
    },
    DnsLookup {
        host: String,
        service: String,
        ok: bool,
        count: i32,
        err_code: i32,
    },
}

#[derive(Debug, Clone)]
pub struct ProcStat {
    pub tid: u64,
    pub name: String,
    pub state: String,
    pub utime: u64,
    pub stime: u64,
    pub threads: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlameRect {
    pub depth: u32,
    pub x0: f64,
    pub x1: f64,
    pub name: String,
    pub image: String,
    pub category: String,
    pub samples: u64,
    pub self_samples: u64,
    pub pct: f64,
    pub self_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotspotRow {
    pub symbol: String,
    pub image: String,
    pub category: String,
    pub samples: u64,
    pub self_samples: u64,
    pub total_samples: u64,
    pub self_pct: f64,
    pub total_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadSampleRow {
    pub tid: u64,
    pub samples: u64,
    pub pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfilerResult {
    pub total_samples: u64,
    pub max_depth: u32,
    pub pid: u64,
    pub tid: Option<u64>,
    pub duration: u32,
    pub frequency: u32,
    pub recorded_at: String,
    pub categories: BTreeMap<String, f64>,
    pub threads: Vec<ThreadSampleRow>,
    pub bottom_up: Vec<HotspotRow>,
    pub top_down: Vec<HotspotRow>,
    pub flame: Vec<FlameRect>,
}

pub fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

pub fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

pub fn parse_jpeg_size(data: &[u8]) -> (u32, u32) {
    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return (0, 0);
    }
    let mut i = 2usize;
    while i + 9 < data.len() {
        if data[i] != 0xFF {
            i += 1;
            continue;
        }
        let marker = data[i + 1];
        if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            i += 2;
            continue;
        }
        let length = ((data[i + 2] as usize) << 8) | (data[i + 3] as usize);
        if length < 2 {
            break;
        }
        if matches!(
            marker,
            0xC0 | 0xC1 | 0xC2 | 0xC3 | 0xC5 | 0xC6 | 0xC7 | 0xC9 | 0xCA | 0xCB | 0xCD | 0xCE | 0xCF
        ) {
            let height = ((data[i + 5] as u32) << 8) | (data[i + 6] as u32);
            let width = ((data[i + 7] as u32) << 8) | (data[i + 8] as u32);
            return (width, height);
        }
        i += 2 + length;
    }
    (0, 0)
}

pub fn parse_proc_stat_line(line: &str) -> Option<ProcStat> {
    let lpar = line.find('(')?;
    let rpar = line.rfind(')')?;
    if rpar <= lpar {
        return None;
    }
    let tid = line[..lpar].trim().parse::<u64>().ok()?;
    let name = line[lpar + 1..rpar].to_string();
    let rest: Vec<&str> = line[rpar + 1..].split_whitespace().collect();
    if rest.len() < 18 {
        return None;
    }
    Some(ProcStat {
        tid,
        name,
        state: rest[0].to_string(),
        utime: rest[11].parse().ok()?,
        stime: rest[12].parse().ok()?,
        threads: rest[17].parse().ok()?,
    })
}

pub fn parse_hidumper_mem(text: &str) -> MemSnapshot {
    let mut out = MemSnapshot::default();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let first_kb = |prefix: &str| -> Option<f64> {
            let rest = line.strip_prefix(prefix)?;
            if !rest.starts_with(char::is_whitespace) {
                return None;
            }
            let num = rest.split_whitespace().next()?.parse::<u64>().ok()?;
            Some(round2(num as f64 / 1024.0))
        };
        if let Some(v) = first_kb("GL") {
            out.gl_mb = v;
        } else if let Some(v) = first_kb("Graph") {
            out.graph_mb = v;
        } else if let Some(v) = first_kb("native heap") {
            out.native_heap_mb = v;
        } else if let Some(v) = first_kb("ark ts heap") {
            out.ark_ts_heap_mb = v;
        } else if let Some(v) = first_kb("AnonPage other") {
            out.anon_other_mb = v;
        } else if let Some(v) = first_kb(".so") {
            out.so_mb = v;
        } else if let Some(v) = first_kb("Total") {
            out.total_pss_mb = v;
        } else if let Some(rest) = line.strip_prefix("Total U(device):") {
            if let Ok(b) = rest.trim().parse::<u64>() {
                out.gpu_used_mb = round2(b as f64 / (1024.0 * 1024.0));
            }
        } else if let Some(rest) = line.strip_prefix("Total A(device):") {
            if let Ok(b) = rest.trim().parse::<u64>() {
                out.gpu_alloc_mb = round2(b as f64 / (1024.0 * 1024.0));
            }
        } else if let Some(rest) = line.strip_prefix("Total U(host):") {
            if let Ok(b) = rest.trim().parse::<u64>() {
                out.gpu_host_mb = round2(b as f64 / (1024.0 * 1024.0));
            }
        } else if let Some(rest) = line.strip_prefix("C: vulkan image :") {
            if let Ok(b) = rest.trim().parse::<u64>() {
                out.vk_image_mb = round2(b as f64 / (1024.0 * 1024.0));
            }
        } else if let Some(rest) = line.strip_prefix("C: vulkan buffer :") {
            if let Ok(b) = rest.trim().parse::<u64>() {
                out.vk_buffer_mb = round2(b as f64 / (1024.0 * 1024.0));
            }
        } else if let Some(rest) = line.strip_prefix("C: vulkan default device :") {
            if let Ok(b) = rest.trim().parse::<u64>() {
                out.vk_default_mb = round2(b as f64 / (1024.0 * 1024.0));
            }
        } else if line.starts_with("C: host vulkan shadermodule (Total memory:") {
            if let Some(after) = line.split("Total memory:").nth(1) {
                let digits: String = after
                    .trim()
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if let Ok(b) = digits.parse::<u64>() {
                    out.vk_shader_mb = round2(b as f64 / (1024.0 * 1024.0));
                }
            }
        }
    }
    out
}

pub fn parse_hilog_raw(line: &str) -> Option<(LogEntry, String)> {
    // Format: "12-18 14:44:24.657  7790 29183 I A0484D/fun.oboard.harmonios/HarmoniosSim: msg"
    // Note: 4-digit PIDs/TIDs are right-aligned with multiple spaces in hilog!
    let mut rest = line.trim_start();
    fn take_token<'a>(s: &mut &'a str) -> Option<&'a str> {
        let trimmed = s.trim_start();
        if trimmed.is_empty() {
            return None;
        }
        let end = trimmed.find(char::is_whitespace).unwrap_or(trimmed.len());
        let tok = &trimmed[..end];
        *s = &trimmed[end..];
        Some(tok)
    }
    let date = take_token(&mut rest)?;
    if date.len() != 5 || !date.contains('-') {
        return None;
    }
    let time = take_token(&mut rest)?;
    let pid = take_token(&mut rest)?.parse::<u64>().ok()?;
    let tid = take_token(&mut rest)?.parse::<u64>().ok()?;
    let level = take_token(&mut rest)?;
    let body = rest.trim_start();
    let (domain_tag, msg) = body.split_once(':')?;
    let tag = domain_tag.rsplit('/').next()?.trim();
    let msg_trimmed = msg.trim();
    let capped: String = msg_trimmed.chars().take(400).collect();
    Some((
        LogEntry {
            ts: format!("{date} {time}"),
            pid,
            tid,
            level: level.to_string(),
            tag: tag.to_string(),
            msg: capped,
        },
        msg_trimmed.to_string(),
    ))
}

#[allow(dead_code)]
pub fn parse_hilog_header(line: &str) -> Option<LogEntry> {
    parse_hilog_raw(line).map(|(entry, _)| entry)
}

pub fn split_url_host_path(url: &str) -> (String, String) {
    if let Some(rest) = url.strip_prefix("file://") {
        let name = rest.rsplit('/').next().unwrap_or(rest);
        return ("local-file".to_string(), format!("/{name}"));
    }
    let after_scheme = url
        .split_once("://")
        .map(|(_, r)| r)
        .unwrap_or(url);
    if let Some((host, path)) = after_scheme.split_once('/') {
        let p = format!("/{path}");
        (host.to_string(), p)
    } else {
        (after_scheme.to_string(), "/".to_string())
    }
}

pub fn infer_mime_type(url: &str, resp_headers: &BTreeMap<String, String>, resp_body: &str) -> String {
    for (k, v) in resp_headers {
        if k.eq_ignore_ascii_case("content-type") {
            return v.split(';').next().unwrap_or(v).trim().to_string();
        }
    }
    let lower = url.to_ascii_lowercase();
    if lower.contains(".json") || resp_body.trim_start().starts_with('{') || resp_body.trim_start().starts_with('[') {
        return "application/json".to_string();
    }
    if lower.contains(".html") || lower.contains(".htm") {
        return "text/html".to_string();
    }
    if lower.contains(".js") {
        return "application/javascript".to_string();
    }
    if lower.contains(".css") {
        return "text/css".to_string();
    }
    if lower.contains(".png") || lower.contains(".jpg") || lower.contains(".jpeg") || lower.contains(".webp") {
        return "image/*".to_string();
    }
    "application/octet-stream".to_string()
}

pub fn http_status_text(status: i32, error_code: i32) -> String {
    if error_code != 0 {
        return match error_code {
            -999 => "Cancelled (-999)".to_string(),
            -1001 => "Timeout (-1001)".to_string(),
            -1004 => "Cannot Connect (-1004)".to_string(),
            -1009 => "Offline / Net Err (-1009)".to_string(),
            _ => format!("Error ({error_code})"),
        };
    }
    match status {
        0 => "Pending".to_string(),
        200 => "200 OK".to_string(),
        201 => "201 Created".to_string(),
        204 => "204 No Content".to_string(),
        301 => "301 Moved".to_string(),
        302 => "302 Found".to_string(),
        304 => "304 Not Modified".to_string(),
        400 => "400 Bad Request".to_string(),
        401 => "401 Unauthorized".to_string(),
        403 => "403 Forbidden".to_string(),
        404 => "404 Not Found".to_string(),
        429 => "429 Too Many Requests".to_string(),
        500 => "500 Internal Error".to_string(),
        502 => "502 Bad Gateway".to_string(),
        503 => "503 Unavailable".to_string(),
        _ => format!("{status}"),
    }
}

pub fn parse_net_trace_json(raw: &str) -> Option<NetEvent> {
    let v: serde_json::Value = serde_json::from_str(raw).ok()?;
    let ev = v.get("ev")?.as_str()?;
    let id = v.get("id")?.as_u64()?;
    if ev == "req" {
        let mut req_headers = BTreeMap::new();
        if let Some(obj) = v.get("reqHeaders").and_then(|x| x.as_object()) {
            for (k, val) in obj {
                let s = val
                    .as_str()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| val.to_string());
                req_headers.insert(k.clone(), s);
            }
        }
        return Some(NetEvent::HttpReq {
            id,
            method: v.get("method").and_then(|x| x.as_str()).unwrap_or("GET").to_string(),
            url: v.get("url").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            req_size: v.get("reqSize").and_then(|x| x.as_u64()).unwrap_or(0),
            req_headers,
            req_body: v.get("reqBody").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            req_body_binary: v.get("reqBodyBinary").and_then(|x| x.as_bool()).unwrap_or(false),
        });
    }
    if ev == "resp" {
        let mut resp_headers = BTreeMap::new();
        if let Some(obj) = v.get("respHeaders").and_then(|x| x.as_object()) {
            for (k, val) in obj {
                let s = val
                    .as_str()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| val.to_string());
                resp_headers.insert(k.clone(), s);
            }
        }
        return Some(NetEvent::HttpResp {
            id,
            status: v.get("status").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
            resp_size: v.get("respSize").and_then(|x| x.as_u64()).unwrap_or(0),
            error_code: v.get("err").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
            error_msg: v.get("errMsg").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            resp_headers,
            resp_body: v.get("respBody").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            resp_body_binary: v.get("respBodyBinary").and_then(|x| x.as_bool()).unwrap_or(false),
        });
    }
    None
}

pub fn parse_net_summary(msg: &str) -> Option<NetEvent> {
    if msg.starts_with("HTTP enqueue ") {
        // HTTP enqueue id=10 POST https://... body=160 hdrs=9
        let toks: Vec<&str> = msg.split_whitespace().collect();
        if toks.len() < 5 {
            return None;
        }
        let id = toks[2].strip_prefix("id=")?.parse::<u64>().ok()?;
        let method = toks[3].to_string();
        let url = toks[4].to_string();
        let req_size = kv_u64(msg, "body").unwrap_or(0);
        return Some(NetEvent::HttpReq {
            id,
            method,
            url,
            req_size,
            req_headers: BTreeMap::new(),
            req_body: String::new(),
            req_body_binary: false,
        });
    }
    if msg.starts_with("HTTP deliver ") {
        // HTTP deliver id=10 status=200 bytes=2407 err=0 cb=0
        let id = kv_u64(msg, "id")?;
        let status = kv_str(msg, "status")?.parse::<i32>().ok()?;
        let resp_size = kv_u64(msg, "bytes").unwrap_or(0);
        let error_code = kv_str(msg, "err").and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
        return Some(NetEvent::HttpResp {
            id,
            status,
            resp_size,
            error_code,
            error_msg: String::new(),
            resp_headers: BTreeMap::new(),
            resp_body: String::new(),
            resp_body_binary: false,
        });
    }
    None
}

pub fn parse_webkit_net_event(msg: &str) -> Option<NetEvent> {
    if msg.starts_with("loadFileURL ") || msg.starts_with("loadRequest ") {
        let wv_id = kv_u64(msg, "id")?;
        let url = kv_str(msg, "url")?.to_string();
        return Some(NetEvent::WebViewLoad { wv_id, url });
    }
    if msg.starts_with("Delivering didFinish ") {
        let wv_id = kv_u64(msg, "id")?;
        let url = kv_str(msg, "url").unwrap_or("").to_string();
        let title = msg
            .split_once("title=")
            .map(|(_, t)| t.trim().to_string())
            .unwrap_or_default();
        return Some(NetEvent::WebViewFinish {
            wv_id,
            url,
            title,
            failed: false,
        });
    }
    if msg.starts_with("Delivering didFail ") {
        let wv_id = kv_u64(msg, "id")?;
        let url = kv_str(msg, "url").unwrap_or("").to_string();
        return Some(NetEvent::WebViewFinish {
            wv_id,
            url,
            title: String::new(),
            failed: true,
        });
    }
    None
}

pub fn parse_dns_event(msg: &str) -> Option<NetEvent> {
    // getaddrinfo(host, svc) -> ok count=2
    // getaddrinfo(host, svc) failed linuxRc=-2
    let rest = msg.strip_prefix("getaddrinfo(")?;
    let (inside, after) = rest.split_once(')')?;
    let (host, service) = inside
        .split_once(',')
        .map(|(h, s)| (h.trim().to_string(), s.trim().to_string()))
        .unwrap_or_else(|| (inside.trim().to_string(), String::new()));
    if after.contains("-> ok") {
        let count = kv_str(after, "count").and_then(|s| s.parse::<i32>().ok()).unwrap_or(1);
        return Some(NetEvent::DnsLookup {
            host,
            service,
            ok: true,
            count,
            err_code: 0,
        });
    }
    if after.contains("failed") {
        let err_code = kv_str(after, "linuxRc").and_then(|s| s.parse::<i32>().ok()).unwrap_or(-1);
        return Some(NetEvent::DnsLookup {
            host,
            service,
            ok: false,
            count: 0,
            err_code,
        });
    }
    None
}

fn kv_str<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    for tok in text.split_whitespace() {
        if let Some(val) = tok.strip_prefix(key) {
            if let Some(v) = val.strip_prefix('=') {
                return Some(v);
            }
        }
    }
    None
}

fn kv_u64(text: &str, key: &str) -> Option<u64> {
    kv_str(text, key)?.parse::<u64>().ok()
}

fn kv_ms(text: &str, key: &str) -> Option<f64> {
    kv_str(text, key)?.strip_suffix("ms")?.parse::<f64>().ok()
}

fn kv_us_count(text: &str, key: &str) -> Option<(u64, u64)> {
    let val = kv_str(text, key)?;
    let (us_s, cnt_s) = val.split_once('/')?;
    let us = us_s.strip_suffix("us")?.parse::<u64>().ok()?;
    let cnt = cnt_s.parse::<u64>().ok()?;
    Some((us, cnt))
}

pub fn parse_paint_stages(msg: &str, now: f64) -> Option<PaintStages> {
    if !msg.contains("Paint stages ") {
        return None;
    }
    let present_raw = kv_str(msg, "present")?;
    let is_async = present_raw == "async";
    let present_ms = if is_async {
        0.0
    } else {
        present_raw
            .strip_suffix("ms")
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(0.0)
    };
    Some(PaintStages {
        guest: kv_u64(msg, "guest").unwrap_or(0),
        paint: kv_u64(msg, "paint").unwrap_or(0),
        walk_ms: kv_ms(msg, "walk").unwrap_or(0.0),
        flush_ms: kv_ms(msg, "flush").unwrap_or(0.0),
        render_ms: kv_ms(msg, "render").unwrap_or(0.0),
        regions: kv_u64(msg, "regions").unwrap_or(0),
        present_mode: if is_async {
            "async".to_string()
        } else {
            "sync".to_string()
        },
        present_ms,
        t: round2(now),
    })
}

pub fn parse_render_stages(msg: &str, now: f64) -> Option<RenderStages> {
    if !msg.contains("render stages ") {
        return None;
    }
    let (draw_us, draw_count) = kv_us_count(msg, "draw").unwrap_or((0, 0));
    let (buffer_us, buffer_count) = kv_us_count(msg, "buffer").unwrap_or((0, 0));
    let (pipeline_us, pipeline_count) = kv_us_count(msg, "pipeline").unwrap_or((0, 0));
    let (texture_us, texture_count) = kv_us_count(msg, "texture").unwrap_or((0, 0));
    let (lookup_us, lookup_count) = kv_us_count(msg, "lookup").unwrap_or((0, 0));
    Some(RenderStages {
        frame: kv_u64(msg, "frame").unwrap_or(0),
        setup_ms: kv_ms(msg, "setup").unwrap_or(0.0),
        begin_frame_ms: kv_ms(msg, "beginFrame").unwrap_or(0.0),
        carender_ms: kv_ms(msg, "carender").unwrap_or(0.0),
        fence_ms: kv_ms(msg, "fence").unwrap_or(0.0),
        drain_ms: kv_ms(msg, "drain").unwrap_or(0.0),
        get_bytes_ms: kv_ms(msg, "getBytes").unwrap_or(0.0),
        copy_wait_ms: kv_ms(msg, "copyWait").unwrap_or(0.0),
        copy_ms: kv_ms(msg, "copy").unwrap_or(0.0),
        draw_us,
        draw_count,
        buffer_us,
        buffer_count,
        pipeline_us,
        pipeline_count,
        texture_us,
        texture_count,
        lookup_us,
        lookup_count,
        t: round2(now),
    })
}

pub fn parse_async_readback_ms(msg: &str) -> Option<f64> {
    if !msg.contains("async readback ") {
        return None;
    }
    kv_ms(msg, "getBytes")
}

pub fn parse_async_present_ms(msg: &str) -> Option<f64> {
    if !msg.contains("async present ") {
        return None;
    }
    kv_ms(msg, "present")
}

pub fn parse_gpu_audit(msg: &str, now: f64) -> Option<GpuAudit> {
    if !msg.contains("imagesMade=") {
        return None;
    }
    Some(GpuAudit {
        frame: kv_u64(msg, "frame").unwrap_or(0),
        images_made: kv_u64(msg, "imagesMade").unwrap_or(0),
        images_destroyed: kv_u64(msg, "imagesDestroyed").unwrap_or(0),
        recycled: kv_u64(msg, "recycled").unwrap_or(0),
        parked: kv_u64(msg, "parked").unwrap_or(0),
        evicted: kv_u64(msg, "evicted").unwrap_or(0),
        mem_allocated: kv_u64(msg, "memAllocated").unwrap_or(0),
        mem_freed: kv_u64(msg, "memFreed").unwrap_or(0),
        kept: kv_u64(msg, "kept").unwrap_or(0),
        pooled: kv_u64(msg, "pooled").unwrap_or(0),
        t: round2(now),
    })
}

pub fn parse_frame_timeline(msg: &str) -> Option<Vec<(u64, u64)>> {
    if !msg.starts_with("Frame timeline ") {
        return None;
    }
    let mut pairs = Vec::new();
    for tok in msg.split_whitespace().skip(4) {
        if let Some((a, b)) = tok.split_once(':') {
            if let (Ok(seq), Ok(ts)) = (a.parse::<u64>(), b.parse::<u64>()) {
                pairs.push((seq, ts));
            }
        }
    }
    Some(pairs)
}

pub fn parse_continuous_frame(msg: &str) -> Option<(u64, u64, u64, Option<u64>, Option<u64>)> {
    if !msg.starts_with("Continuous frame ") {
        return None;
    }
    Some((
        kv_u64(msg, "guest").unwrap_or(0),
        kv_u64(msg, "timerReceives").unwrap_or(0),
        kv_u64(msg, "paints").unwrap_or(0),
        kv_u64(msg, "tls"),
        kv_u64(msg, "signals"),
    ))
}

pub fn classify_image(image: &str) -> &'static str {
    let low = image.to_ascii_lowercase();
    if low.contains("libharmonios") {
        "harmonios"
    } else if low.contains("dyld")
        || low.contains("swiftui")
        || low.contains("uikit")
        || low.contains("quartzcore")
        || low.contains(".app")
        || low == "unknown"
    {
        "ios"
    } else if low.contains("vulkan")
        || low.contains("mali")
        || low.contains("maleoon")
        || low.contains("gpu")
        || low.contains("gralloc")
    {
        "gpu"
    } else {
        "system"
    }
}

fn find_first_existing(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates.iter().find(|p| p.exists()).cloned()
}

fn extract_hex_token(sym: &str) -> Option<String> {
    let idx = sym.find("0x")?;
    let digits: String = sym[idx + 2..]
        .chars()
        .take_while(|c| c.is_ascii_hexdigit())
        .collect();
    if digits.is_empty() {
        None
    } else {
        Some(format!("0x{digits}"))
    }
}

struct TreeNode {
    name: String,
    image: String,
    category: String,
    value: u64,
    self_value: u64,
    children: HashMap<String, TreeNode>,
}

impl TreeNode {
    fn new(name: String, image: String, category: String) -> Self {
        Self {
            name,
            image,
            category,
            value: 0,
            self_value: 0,
            children: HashMap::new(),
        }
    }
}

fn layout_flame(
    node: &TreeNode,
    depth: u32,
    x0: f64,
    span: f64,
    total_samples: u64,
    out: &mut Vec<FlameRect>,
) {
    let min_width = 0.004;
    if depth > 22 || span < min_width {
        return;
    }
    if depth > 0 {
        let name: String = node.name.chars().take(120).collect();
        out.push(FlameRect {
            depth: depth - 1,
            x0: (x0 * 100000.0).round() / 100000.0,
            x1: ((x0 + span) * 100000.0).round() / 100000.0,
            name,
            image: node.image.clone(),
            category: node.category.clone(),
            samples: node.value,
            self_samples: node.self_value,
            pct: round2(100.0 * node.value as f64 / total_samples.max(1) as f64),
            self_pct: round2(100.0 * node.self_value as f64 / total_samples.max(1) as f64),
        });
    }
    let mut children: Vec<&TreeNode> = node.children.values().collect();
    children.sort_by(|a, b| b.value.cmp(&a.value));
    let mut cursor = x0;
    let parent_val = node.value.max(1) as f64;
    for ch in children {
        let ch_span = span * (ch.value as f64 / parent_val);
        if ch_span >= min_width {
            layout_flame(ch, depth + 1, cursor, ch_span, total_samples, out);
        }
        cursor += ch_span;
    }
}

fn parse_callchain_line(raw: &str) -> Option<(u64, String, String)> {
    // Example: "    0:0x5a4c1234 : foo+0x10@/data/.../libharmonios.so:0"
    let trimmed = raw.trim_start();
    let first_colon = trimmed.find(':')?;
    if !trimmed[..first_colon].chars().all(|c| c.is_ascii_digit()) || first_colon == 0 {
        return None;
    }
    let rest = &trimmed[first_colon + 1..];
    let hex_part = rest.strip_prefix("0x")?;
    let hex_len = hex_part
        .chars()
        .take_while(|c| c.is_ascii_hexdigit())
        .count();
    if hex_len == 0 {
        return None;
    }
    let addr = u64::from_str_radix(&hex_part[..hex_len], 16).ok()?;
    let after_addr = hex_part[hex_len..].trim_start();
    let after_sep = after_addr.strip_prefix(':')?.trim_start();
    let at_pos = after_sep.rfind('@')?;
    let sym_raw = after_sep[..at_pos].trim();
    let img_and_line = &after_sep[at_pos + 1..];
    let img_path = img_and_line
        .rsplit_once(':')
        .map(|(p, _)| p)
        .unwrap_or(img_and_line)
        .trim();
    let img_name = Path::new(img_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(img_path)
        .to_string();
    let sym = if sym_raw.is_empty() {
        format!("0x{addr:x}")
    } else {
        sym_raw.to_string()
    };
    Some((addr, sym, img_name))
}

pub fn build_hiperf_profile(
    dump_text: &str,
    repo_root: Option<&Path>,
    pid: u64,
    tid: Option<u64>,
    duration: u32,
    frequency: u32,
    recorded_at: String,
) -> ProfilerResult {
    struct Sample {
        tid: u64,
        chain: Vec<(u64, String, String)>,
    }

    let mut samples: Vec<Sample> = Vec::new();
    let mut current: Option<Sample> = None;

    for raw in dump_text.lines() {
        if raw.starts_with("record ") {
            if let Some(s) = current.take() {
                if !s.chain.is_empty() {
                    samples.push(s);
                }
            }
            if raw.starts_with("record sample:") {
                current = Some(Sample {
                    tid: 0,
                    chain: Vec::new(),
                });
            }
            continue;
        }
        let Some(cur) = current.as_mut() else {
            continue;
        };
        let trimmed = raw.trim();
        if let Some(rest) = trimmed.strip_prefix("pid ") {
            if let Some((_, tid_part)) = rest.split_once("tid ") {
                if let Ok(t) = tid_part
                    .split(|c: char| !c.is_ascii_digit())
                    .next()
                    .unwrap_or("")
                    .parse::<u64>()
                {
                    cur.tid = t;
                }
            }
            continue;
        }
        if let Some(frame) = parse_callchain_line(raw) {
            cur.chain.push(frame);
        }
    }
    if let Some(s) = current.take() {
        if !s.chain.is_empty() {
            samples.push(s);
        }
    }

    // Optional llvm-addr2line symbolization for libharmonios.so
    let mut resolved_map: HashMap<String, String> = HashMap::new();
    if let Some(root) = repo_root {
        let so_candidates = vec![
            root.join("hmruntime/build/default/intermediates/cmake/default/obj/arm64-v8a/libharmonios.so"),
            root.join("artifacts/hmruntime-unstripped/libharmonios.so"),
        ];
        let a2l_candidates = vec![
            PathBuf::from("/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/native/llvm/bin/llvm-addr2line"),
            PathBuf::from("/opt/homebrew/opt/llvm/bin/llvm-addr2line"),
            PathBuf::from("/usr/local/bin/llvm-addr2line"),
        ];
        if let (Some(so_path), Some(a2l_path)) = (
            find_first_existing(&so_candidates),
            find_first_existing(&a2l_candidates),
        ) {
            let mut offsets: HashSet<String> = HashSet::new();
            for s in &samples {
                for (_, sym, img) in &s.chain {
                    if img.contains("libharmonios.so") {
                        if let Some(hex) = extract_hex_token(sym) {
                            offsets.insert(hex);
                        }
                    }
                }
            }
            if !offsets.is_empty() {
                let mut offset_list: Vec<String> = offsets.into_iter().collect();
                offset_list.sort();
                offset_list.truncate(350);
                if let Ok(out) = Command::new(a2l_path)
                    .arg("-f")
                    .arg("-C")
                    .arg("-e")
                    .arg(&so_path)
                    .args(&offset_list)
                    .output()
                {
                    if out.status.success() {
                        let stdout = String::from_utf8_lossy(&out.stdout);
                        let lines: Vec<&str> = stdout.lines().collect();
                        for (idx, off) in offset_list.iter().enumerate() {
                            if let Some(fn_line) = lines.get(idx * 2) {
                                let fn_name = fn_line.trim();
                                if !fn_name.is_empty() && fn_name != "??" {
                                    resolved_map.insert(off.clone(), fn_name.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let resolve_sym = |sym: &str, img: &str| -> String {
        if img.contains("libharmonios.so") && !resolved_map.is_empty() {
            if let Some(hex) = extract_hex_token(sym) {
                if let Some(fn_name) = resolved_map.get(&hex) {
                    return fn_name.clone();
                }
            }
        }
        sym.to_string()
    };

    let total_samples = samples.len() as u64;
    let mut self_counts: HashMap<(String, String), u64> = HashMap::new();
    let mut total_counts: HashMap<(String, String), u64> = HashMap::new();
    let mut thread_counts: HashMap<u64, u64> = HashMap::new();
    let mut cat_counts: HashMap<&'static str, u64> = HashMap::new();
    let mut tree_root = TreeNode::new("all".into(), "root".into(), "system".into());

    for s in &samples {
        *thread_counts.entry(s.tid).or_insert(0) += 1;
        let frames: Vec<(String, String)> = s
            .chain
            .iter()
            .map(|(_, sym, img)| (resolve_sym(sym, img), img.clone()))
            .collect();
        if frames.is_empty() {
            continue;
        }
        let leaf = &frames[0];
        *self_counts.entry(leaf.clone()).or_insert(0) += 1;
        *cat_counts.entry(classify_image(&leaf.1)).or_insert(0) += 1;

        let mut seen = HashSet::new();
        for pair in &frames {
            if seen.insert(pair.clone()) {
                *total_counts.entry(pair.clone()).or_insert(0) += 1;
            }
        }

        let top_down: Vec<(String, String)> = frames.into_iter().rev().take(28).collect();
        tree_root.value += 1;
        let mut node = &mut tree_root;
        let last_idx = top_down.len().saturating_sub(1);
        for (idx, (sym, img)) in top_down.into_iter().enumerate() {
            let key = format!("{sym}@@{img}");
            let cat = classify_image(&img).to_string();
            node = node
                .children
                .entry(key)
                .or_insert_with(|| TreeNode::new(sym, img, cat));
            node.value += 1;
            if idx == last_idx {
                node.self_value += 1;
            }
        }
    }

    let mut flame = Vec::new();
    layout_flame(&tree_root, 0, 0.0, 1.0, total_samples, &mut flame);
    flame.truncate(600);
    let max_depth = flame.iter().map(|r| r.depth).max().unwrap_or(0) + 1;

    let build_hotspots = |counts: &HashMap<(String, String), u64>| -> Vec<HotspotRow> {
        let mut items: Vec<(&(String, String), &u64)> = counts.iter().collect();
        items.sort_by(|a, b| b.1.cmp(a.1));
        items
            .into_iter()
            .take(40)
            .map(|((sym, img), &count)| {
                let s_cnt = *self_counts.get(&(sym.clone(), img.clone())).unwrap_or(&0);
                let t_cnt = *total_counts.get(&(sym.clone(), img.clone())).unwrap_or(&0);
                HotspotRow {
                    symbol: sym.chars().take(140).collect(),
                    image: img.clone(),
                    category: classify_image(img).to_string(),
                    samples: count,
                    self_samples: s_cnt,
                    total_samples: t_cnt,
                    self_pct: round2(100.0 * s_cnt as f64 / total_samples.max(1) as f64),
                    total_pct: round2(100.0 * t_cnt as f64 / total_samples.max(1) as f64),
                }
            })
            .collect()
    };

    let mut categories = BTreeMap::new();
    for key in ["harmonios", "ios", "gpu", "system"] {
        let cnt = *cat_counts.get(key).unwrap_or(&0);
        categories.insert(
            key.to_string(),
            round1(100.0 * cnt as f64 / total_samples.max(1) as f64),
        );
    }

    let mut threads: Vec<(u64, u64)> = thread_counts.into_iter().collect();
    threads.sort_by(|a, b| b.1.cmp(&a.1));
    let thread_rows: Vec<ThreadSampleRow> = threads
        .into_iter()
        .take(12)
        .map(|(t, cnt)| ThreadSampleRow {
            tid: t,
            samples: cnt,
            pct: round1(100.0 * cnt as f64 / total_samples.max(1) as f64),
        })
        .collect();

    ProfilerResult {
        total_samples,
        max_depth,
        pid,
        tid,
        duration,
        frequency,
        recorded_at,
        categories,
        threads: thread_rows,
        bottom_up: build_hotspots(&self_counts),
        top_down: build_hotspots(&total_counts),
        flame,
    }
}

fn extract_num_after<'a>(s: &'a str, key: &str) -> Option<&'a str> {
    let idx = s.find(key)?;
    let rest = &s[idx + key.len()..];
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(rest.len());
    if end == 0 {
        None
    } else {
        Some(&rest[..end])
    }
}

fn parse_u64_after(s: &str, key: &str) -> Option<u64> {
    extract_num_after(s, key)?.parse::<u64>().ok()
}

fn parse_f64_after(s: &str, key: &str) -> Option<f64> {
    extract_num_after(s, key)?.parse::<f64>().ok()
}

/// Parse `SimFps1s frames=62 fps=61.4 vsyncHz=120 ... dtUs(p50=8400 p95=16500 p99=24100) presentUs(...) draws=+4950 passes=+1549 topGpu=[...]`
pub fn parse_sim_fps_1s(msg: &str, now: f64, out: &mut VpmPerfSnapshot) -> bool {
    if !msg.contains("SimFps1s ") {
        return false;
    }
    let Some(fps) = parse_f64_after(msg, "fps=") else {
        return false;
    };
    out.active = true;
    out.fps = round1(fps);
    out.updated_at = now;
    if let Some(v) = parse_u64_after(msg, "frames=") {
        out.frames_1s = v as u32;
    }
    if let Some(v) = parse_u64_after(msg, "vsyncHz=") {
        out.vsync_hz = v as u32;
    }
    if let Some(idx) = msg.find("dtUs(") {
        if let Some(end) = msg[idx..].find(')') {
            let sub = &msg[idx..idx + end];
            if let Some(v) = parse_u64_after(sub, "p50=") {
                out.dt_p50_ms = round2(v as f64 / 1000.0);
            }
            if let Some(v) = parse_u64_after(sub, "p95=") {
                out.dt_p95_ms = round2(v as f64 / 1000.0);
            }
            if let Some(v) = parse_u64_after(sub, "p99=") {
                out.dt_p99_ms = round2(v as f64 / 1000.0);
            }
        }
    }
    if let Some(idx) = msg.find("presentUs(") {
        if let Some(end) = msg[idx..].find(')') {
            let sub = &msg[idx..idx + end];
            if let Some(v) = parse_u64_after(sub, "p50=") {
                out.present_p50_ms = round2(v as f64 / 1000.0);
            }
            if let Some(v) = parse_u64_after(sub, "p95=") {
                out.present_p95_ms = round2(v as f64 / 1000.0);
            }
            if let Some(v) = parse_u64_after(sub, "p99=") {
                out.present_p99_ms = round2(v as f64 / 1000.0);
            }
        }
    }
    if let Some(v) = parse_u64_after(msg, "draws=+") {
        out.draws_per_sec = v;
    }
    if let Some(v) = parse_u64_after(msg, "passes=+") {
        out.passes_per_sec = v;
    }
    if let Some(idx) = msg.find("topGpu=[") {
        let rest = &msg[idx + 8..];
        let body = rest.split(']').next().unwrap_or("");
        let mut pids = Vec::new();
        for tok in body.split_whitespace() {
            if let Some(bb_idx) = tok.strip_prefix("bbMs(") {
                let _ = bb_idx;
            } else if let Some(sw_rest) = tok.strip_prefix("sw=") {
                let nums: Vec<u64> = sw_rest.split('/').filter_map(|p| p.parse().ok()).collect();
                if nums.len() == 3 {
                    out.sw_fence_us = nums[0];
                    out.sw_sched_us = nums[1];
                    out.sw_acquire_us = nums[2];
                }
            } else if let Some((pid_s, stats_s)) = tok.split_once(':') {
                if let Ok(pid) = pid_s.parse::<u32>() {
                    let parts: Vec<&str> = stats_s.split('/').collect();
                    if parts.len() == 4 {
                        let commits = parts[0].parse().unwrap_or(0);
                        let passes = parts[1].parse().unwrap_or(0);
                        let draws = parts[2].parse().unwrap_or(0);
                        let wait_ms = parts[3].trim_end_matches("ms").parse().unwrap_or(0);
                        pids.push(GpuPidStat {
                            pid,
                            commits,
                            passes,
                            draws,
                            wait_ms,
                        });
                    }
                }
            }
        }
        out.top_gpu_pids = pids;
        if out.draws_per_sec == 0 && !out.top_gpu_pids.is_empty() {
            out.draws_per_sec = out.top_gpu_pids.iter().map(|p| p.draws as u64).sum();
        }
        if out.passes_per_sec == 0 && !out.top_gpu_pids.is_empty() {
            out.passes_per_sec = out.top_gpu_pids.iter().map(|p| p.passes as u64).sum();
        }
        if let Some(b_idx) = body.find("bbMs(") {
            if let Some(b_end) = body[b_idx..].find(')') {
                let bb = &body[b_idx + 5..b_idx + b_end];
                if let Some(e_idx) = bb.find("e=") {
                    let e_tok = bb[e_idx + 2..].split_whitespace().next().unwrap_or("");
                    if let Some((a, b)) = e_tok.split_once('/') {
                        out.bb_enc_ms = a.parse().unwrap_or(0);
                        out.bb_enc_rust_ms = b.parse().unwrap_or(0);
                    } else if let Ok(v) = e_tok.parse() {
                        out.bb_enc_ms = v;
                    }
                }
                if let Some(v) = parse_u64_after(bb, "d=") {
                    out.bb_draw_ms = v;
                }
                if let Some(v) = parse_u64_after(bb, "n=") {
                    out.bb_end_ms = v;
                }
                if let Some(v) = parse_u64_after(bb, "c=") {
                    out.bb_commit_ms = v;
                }
                if let Some(v) = parse_u64_after(bb, "s=") {
                    out.bb_set_ms = v;
                }
                if let Some(v) = parse_u64_after(bb, "r=") {
                    out.bb_res_ms = v;
                }
            }
        }
    }
    true
}

/// Parse `TouchToPresentMs=4.1 (4100 us)`
pub fn parse_touch_to_present(msg: &str, out: &mut VpmPerfSnapshot) -> bool {
    if let Some(ms) = parse_f64_after(msg, "TouchToPresentMs=") {
        out.active = true;
        out.touch_to_present_ms = round1(ms);
        return true;
    }
    false
}

/// Parse `Presented GPU zero-copy frame #120 ... overlays=0 direct=1 ... glass=18`
pub fn parse_presented_gpu_frame(msg: &str, out: &mut VpmPerfSnapshot) -> bool {
    if !msg.contains("Presented GPU zero-copy frame") {
        return false;
    }
    out.active = true;
    if let Some(v) = parse_u64_after(msg, "direct=") {
        out.direct_scanout = v != 0;
    }
    if let Some(v) = parse_u64_after(msg, "overlays=") {
        out.overlays = v;
    }
    if let Some(v) = parse_u64_after(msg, "glass=") {
        out.glass_batches = v;
    }
    true
}

/// Parse `M2vCounts inl=3193 ni(dc=0 att=0 lay=0 act=0 drw=4)`
pub fn parse_m2v_counts(msg: &str, out: &mut VpmPerfSnapshot) -> bool {
    if !msg.contains("M2vCounts ") {
        return false;
    }
    out.active = true;
    if let Some(v) = parse_u64_after(msg, "inl=") {
        out.m2v_inline = v;
    }
    if let Some(idx) = msg.find("ni(") {
        if let Some(end) = msg[idx..].find(')') {
            let sub = &msg[idx + 3..idx + end];
            let mut sum = 0u64;
            for tok in sub.split_whitespace() {
                if let Some((_, val)) = tok.split_once('=') {
                    if let Ok(n) = val.parse::<u64>() {
                        sum += n;
                    }
                }
            }
            out.m2v_non_inline = sum;
        }
    }
    true
}

/// Parse `traps/s=8420 (fast=6568 slow=1852) ...`
pub fn parse_darwin_traps(msg: &str, out: &mut VpmPerfSnapshot) -> bool {
    let Some(total) = parse_f64_after(msg, "traps/s=") else {
        return false;
    };
    out.active = true;
    out.traps_per_sec = round1(total);
    if let Some(fast) = parse_f64_after(msg, "fast=") {
        out.traps_fast_per_sec = round1(fast);
    }
    if let Some(slow) = parse_f64_after(msg, "slow=") {
        out.traps_slow_per_sec = round1(slow);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_hidumper_mem() {
        let sample = "\
               GL         203480              0              0              0         203480
            Graph          42900              0              0              0          42900
      native heap         105742           7972              0         104648              0
            Total         560424          81804           5776         299488         248196
Total U(device): 202630881
Total A(device): 206622720
C: vulkan image : 134217728
C: vulkan buffer : 67108864
C: host vulkan shadermodule (Total memory: 3814616)
";
        let mem = parse_hidumper_mem(sample);
        assert!((mem.total_pss_mb - 547.29).abs() < 0.1);
        assert!((mem.gl_mb - 198.71).abs() < 0.1);
        assert!((mem.vk_image_mb - 128.0).abs() < 0.01);
        assert!((mem.vk_buffer_mb - 64.0).abs() < 0.01);
        assert!((mem.vk_shader_mb - 3.64).abs() < 0.05);
    }

    #[test]
    fn parses_hilog_paint_and_timeline() {
        let line = "12-05 01:55:34.664 20935 24806 I A0484D/fun.oboard.harmonios/HarmoniosClock: Paint stages guest=1001 paint=98 walk=2.2ms flush=3.2ms render=37.8ms regions=0 present=1.9ms success=1";
        let entry = parse_hilog_header(line).expect("header");
        assert_eq!(entry.tag, "HarmoniosClock");
        assert_eq!(entry.pid, 20935);
        let paint = parse_paint_stages(&entry.msg, 10.0).expect("paint");
        assert_eq!(paint.paint, 98);
        assert_eq!(paint.present_mode, "sync");
        assert!((paint.render_ms - 37.8).abs() < 0.01);

        let tl = parse_frame_timeline("Frame timeline guest=1001 frames=2 10:1000000 11:1016666")
            .expect("timeline");
        assert_eq!(tl, vec![(10, 1000000), (11, 1016666)]);
    }

    #[test]
    fn parses_proc_stat_and_hiperf_dump() {
        let stat = "35416 (OS_FFRT_2_1) R 591 1 1 0 0 0 0 0 0 0 1200 300 0 0 20 0 39 0 1 2 3";
        let ps = parse_proc_stat_line(stat).expect("proc stat");
        assert_eq!(ps.tid, 35416);
        assert_eq!(ps.name, "OS_FFRT_2_1");
        assert_eq!(ps.utime + ps.stime, 1500);
        assert_eq!(ps.threads, 39);

        let dump = "\
record sample:
  pid 20935, tid 24806
    0:0x1000 : read_region@/data/libharmonios.so:0
    1:0x2000 : RefreshEstablishedWindow@/data/libharmonios.so:0
record sample:
  pid 20935, tid 24806
    0:0x1000 : read_region@/data/libharmonios.so:0
    1:0x2000 : RefreshEstablishedWindow@/data/libharmonios.so:0
";
        let prof = build_hiperf_profile(dump, None, 20935, None, 2, 500, "11:20:00".into());
        assert_eq!(prof.total_samples, 2);
        assert_eq!(prof.bottom_up[0].symbol, "read_region");
        assert!((prof.bottom_up[0].self_pct - 100.0).abs() < 0.01);
        assert_eq!(prof.flame.len(), 2);
    }

    #[test]
    fn parses_network_trace_and_summary_events() {
        let req_json = r#"{"ev":"req","id":10,"method":"POST","url":"https://candycrush-live.ext.p.midasplayer.cloud/rpc/ClientApi","reqSize":74,"reqBodyBinary":false,"reqHeaders":{"Content-Type":"application/json"},"reqBody":"[{\"method\":\"AppTimeApi.getServerTime\"}]"}"#;
        match parse_net_trace_json(req_json).expect("req trace") {
            NetEvent::HttpReq { id, method, url, req_size, req_headers, req_body, .. } => {
                assert_eq!(id, 10);
                assert_eq!(method, "POST");
                assert!(url.ends_with("/rpc/ClientApi"));
                assert_eq!(req_size, 74);
                assert_eq!(req_headers.get("Content-Type").map(|s| s.as_str()), Some("application/json"));
                assert!(req_body.contains("getServerTime"));
            }
            _ => panic!("expected HttpReq"),
        }

        let resp_json = r#"{"ev":"resp","id":10,"status":200,"respSize":49,"err":0,"errMsg":"","respBodyBinary":false,"respHeaders":{"content-type":"application/json; charset=utf-8"},"respBody":"[{\"result\":1733745000}]"}"#;
        match parse_net_trace_json(resp_json).expect("resp trace") {
            NetEvent::HttpResp { id, status, resp_size, error_code, resp_headers, resp_body, .. } => {
                assert_eq!(id, 10);
                assert_eq!(status, 200);
                assert_eq!(resp_size, 49);
                assert_eq!(error_code, 0);
                assert_eq!(infer_mime_type("https://a/b", &resp_headers, &resp_body), "application/json");
            }
            _ => panic!("expected HttpResp"),
        }

        let sum = parse_net_summary("HTTP deliver id=11 status=200 bytes=1161 err=0 cb=0").expect("summary");
        assert!(matches!(sum, NetEvent::HttpResp { id: 11, status: 200, resp_size: 1161, error_code: 0, .. }));

        let dns = parse_dns_event("getaddrinfo(candycrush-live.ext.p.midasplayer.cloud, 443) -> ok count=2").expect("dns");
        assert!(matches!(dns, NetEvent::DnsLookup { ok: true, count: 2, .. }));
    }

    #[test]
    fn parses_vpm_sim_fps_m2v_and_traps() {
        let mut snap = VpmPerfSnapshot::default();
        let sim = "SimFps1s frames=62 fps=61.4 vsyncHz=120 vsyncPeriodUs=8333 dtUs(p50=8400 p95=16500 p99=24100) presentUs(p50=410 p95=850 p99=1200) draws=+4950 passes=+1549 topGpu=[72:60/60/660/185ms bbMs(e=120/45 d=35 n=28 c=40 s=15 r=12) sw=6/12/18]";
        assert!(parse_sim_fps_1s(sim, 100.0, &mut snap));
        assert_eq!(snap.frames_1s, 62);
        assert!((snap.fps - 61.4).abs() < 0.01);
        assert_eq!(snap.vsync_hz, 120);
        assert!((snap.dt_p50_ms - 8.4).abs() < 0.01);
        assert!((snap.dt_p95_ms - 16.5).abs() < 0.01);
        assert_eq!(snap.draws_per_sec, 4950);
        assert_eq!(snap.passes_per_sec, 1549);
        assert_eq!(snap.bb_enc_ms, 120);
        assert_eq!(snap.bb_enc_rust_ms, 45);
        assert_eq!(snap.bb_commit_ms, 40);
        assert_eq!(snap.sw_fence_us, 6);
        assert_eq!(snap.top_gpu_pids.len(), 1);
        assert_eq!(snap.top_gpu_pids[0].pid, 72);

        assert!(parse_touch_to_present("TouchToPresentMs=4.1 (4100 us)", &mut snap));
        assert!((snap.touch_to_present_ms - 4.1).abs() < 0.01);

        assert!(parse_presented_gpu_frame(
            "Presented GPU zero-copy frame #120 swap=120 surface=12 overlays=0 direct=1 draws=+420 passes=+53 presentUs(p50=380 p95=790 p99=1100) glass=18",
            &mut snap
        ));
        assert!(snap.direct_scanout);
        assert_eq!(snap.glass_batches, 18);

        assert!(parse_m2v_counts("M2vCounts inl=3193 ni(dc=0 att=0 lay=0 act=0 drw=4)", &mut snap));
        assert_eq!(snap.m2v_inline, 3193);
        assert_eq!(snap.m2v_non_inline, 4);

        assert!(parse_darwin_traps("traps/s=8420 (fast=6568 slow=1852) pids=[1:100]", &mut snap));
        assert!((snap.traps_slow_per_sec - 1852.0).abs() < 0.1);

        // Regression test: 4-digit PID right-aligned with double space in real hilog output
        let padded = "12-18 14:44:24.657  7790 29183 I A0484D/fun.oboard.harmonios/HarmoniosSim: SimFps1s frames=61 fps=60.6 vsyncHz=120 vsyncPeriodUs=8310 dtUs(p50=16062 p95=32121 p99=34297) presentUs(p50=762 p95=1105 p99=1231) draws=+0 passes=+0 topGpu=[44:61/732/1281/0ms 78:60/60/420/433ms bbMs(e=37/29 d=106 n=50 c=5 s=6 r=1) sw=10/1204/495]";
        let (entry, _) = parse_hilog_raw(padded).expect("must parse double-space 4-digit PID");
        assert_eq!(entry.pid, 7790);
        assert_eq!(entry.tid, 29183);
        assert_eq!(entry.tag, "HarmoniosSim");
        let mut s2 = VpmPerfSnapshot::default();
        assert!(parse_sim_fps_1s(&entry.msg, 200.0, &mut s2));
        assert!((s2.fps - 60.6).abs() < 0.01);
        assert_eq!(s2.draws_per_sec, 1281 + 420);
        assert_eq!(s2.passes_per_sec, 732 + 60);
    }
}
