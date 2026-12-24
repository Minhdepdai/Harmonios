use std::collections::VecDeque;
use std::ffi::{c_char, CStr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use super::system_service::{SystemService, XpcMessage};
use crate::darwin::Process;
use crate::xpc::XpcReplyBuilder;

const MAX_LOG_ENTRIES: usize = 4096;
const MAX_MSG_LEN: usize = 512;

/// Apple Unified Logging (`os_log_type_t`) severity levels.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum LogLevel {
    Debug,
    Info,
    Default,
    Error,
    Fault,
}

impl LogLevel {
    pub fn from_os_log_type(ty: u8) -> Self {
        match ty {
            0x02 => Self::Debug,
            0x01 => Self::Info,
            0x10 => Self::Error,
            0x11 => Self::Fault,
            _ => Self::Default,
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "debug" | "d" => Some(Self::Debug),
            "info" | "i" => Some(Self::Info),
            "default" | "notice" | "n" => Some(Self::Default),
            "error" | "err" | "e" => Some(Self::Error),
            "fault" | "crit" | "critical" | "f" => Some(Self::Fault),
            _ => None,
        }
    }

    pub fn short_char(self) -> char {
        match self {
            Self::Debug => 'D',
            Self::Info => 'I',
            Self::Default => 'N',
            Self::Error => 'E',
            Self::Fault => 'F',
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Debug => "Debug",
            Self::Info => "Info",
            Self::Default => "Default",
            Self::Error => "Error",
            Self::Fault => "Fault",
        }
    }
}

#[derive(Clone, Debug)]
pub struct LogEntry {
    pub seq: u64,
    pub timestamp_ms: u64,
    pub pid: u32,
    pub level: LogLevel,
    pub process: String,
    pub subsystem: String,
    pub message: String,
}

#[derive(Clone, Debug, Default)]
pub struct LogQuery<'a> {
    pub last_secs: Option<u64>,
    pub since_seq: u64,
    pub limit: usize,
    pub process: Option<&'a str>,
    pub process_exact: bool,
    pub subsystem: Option<&'a str>,
    pub contains: Option<&'a str>,
    pub min_level: Option<LogLevel>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct LogStats {
    pub capacity: usize,
    pub retained: usize,
    pub total_recorded: u64,
    pub dropped: u64,
    pub debug_count: u64,
    pub info_count: u64,
    pub default_count: u64,
    pub error_count: u64,
    pub fault_count: u64,
}

#[derive(Default)]
struct LogStoreInner {
    entries: VecDeque<LogEntry>,
    total_recorded: u64,
    dropped: u64,
    debug_count: u64,
    info_count: u64,
    default_count: u64,
    error_count: u64,
    fault_count: u64,
}

struct GlobalLogStore {
    seq: AtomicU64,
    inner: Mutex<LogStoreInner>,
}

fn global_store() -> &'static GlobalLogStore {
    static STORE: OnceLock<GlobalLogStore> = OnceLock::new();
    STORE.get_or_init(|| GlobalLogStore {
        seq: AtomicU64::new(0),
        inner: Mutex::new(LogStoreInner {
            entries: VecDeque::with_capacity(256),
            ..Default::default()
        }),
    })
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn truncate_clean(s: &str, max_len: usize) -> String {
    let trimmed = s.trim_end_matches(['\r', '\n']);
    let mut out = String::with_capacity(trimmed.len().min(max_len));
    for ch in trimmed.chars() {
        if out.len() + ch.len_utf8() > max_len {
            break;
        }
        if ch == '\r' || ch == '\n' {
            out.push(' ');
        } else if !ch.is_control() || ch == '\t' {
            out.push(ch);
        }
    }
    out
}

/// Record a structured log entry into the in-process `logd` ring buffer.
pub fn record(pid: u32, level: LogLevel, process: &str, subsystem: &str, message: &str) {
    let msg = truncate_clean(message, MAX_MSG_LEN);
    if msg.is_empty() {
        return;
    }
    let store = global_store();
    let seq = store.seq.fetch_add(1, Ordering::Relaxed) + 1;
    let proc_name = if process.is_empty() {
        format!("pid{pid}")
    } else {
        process.rsplit('/').next().unwrap_or(process).to_string()
    };
    let entry = LogEntry {
        seq,
        timestamp_ms: now_epoch_ms(),
        pid,
        level,
        process: proc_name,
        subsystem: subsystem.to_string(),
        message: msg,
    };
    let mut guard = store.inner.lock().unwrap_or_else(|e| e.into_inner());
    guard.total_recorded += 1;
    match level {
        LogLevel::Debug => guard.debug_count += 1,
        LogLevel::Info => guard.info_count += 1,
        LogLevel::Default => guard.default_count += 1,
        LogLevel::Error => guard.error_count += 1,
        LogLevel::Fault => guard.fault_count += 1,
    }
    if guard.entries.len() >= MAX_LOG_ENTRIES {
        guard.entries.pop_front();
        guard.dropped += 1;
    }
    guard.entries.push_back(entry);
}

/// Parse and record a raw RFC3164 syslog datagram (e.g. `<13>Dec 13 10:45:00 launchd[1]: msg`).
pub fn record_syslog(pid: u32, raw: &[u8]) {
    let Ok(text) = std::str::from_utf8(raw) else {
        return;
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return;
    }
    let mut rest = trimmed;
    let mut level = LogLevel::Default;
    if let Some(after_lt) = rest.strip_prefix('<') {
        if let Some(gt) = after_lt.find('>') {
            if let Ok(pri) = after_lt[..gt].parse::<u32>() {
                let sev = pri & 0x7;
                level = match sev {
                    0..=2 => LogLevel::Fault,
                    3 => LogLevel::Error,
                    4..=5 => LogLevel::Default,
                    6 => LogLevel::Info,
                    _ => LogLevel::Debug,
                };
            }
            rest = after_lt[gt + 1..].trim_start();
        }
    }
    record(pid, level, "", "syslog", rest);
}

pub fn latest_seq() -> u64 {
    global_store().seq.load(Ordering::Acquire)
}

pub fn stats() -> LogStats {
    let guard = global_store()
        .inner
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    LogStats {
        capacity: MAX_LOG_ENTRIES,
        retained: guard.entries.len(),
        total_recorded: guard.total_recorded,
        dropped: guard.dropped,
        debug_count: guard.debug_count,
        info_count: guard.info_count,
        default_count: guard.default_count,
        error_count: guard.error_count,
        fault_count: guard.fault_count,
    }
}

pub fn clear() {
    let mut guard = global_store()
        .inner
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    guard.entries.clear();
}

pub fn query(
    q: &LogQuery<'_>,
    pid_names: Option<&std::collections::BTreeMap<u32, String>>,
) -> Vec<LogEntry> {
    let now_ms = now_epoch_ms();
    let cutoff_ms = q
        .last_secs
        .map(|s| now_ms.saturating_sub(s.saturating_mul(1000)));
    let proc_lc = q.process.map(|s| s.to_ascii_lowercase());
    let sub_lc = q.subsystem.map(|s| s.to_ascii_lowercase());
    let msg_lc = q.contains.map(|s| s.to_ascii_lowercase());

    let guard = global_store()
        .inner
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut matched = Vec::new();
    for entry in &guard.entries {
        if entry.seq <= q.since_seq {
            continue;
        }
        if let Some(cut) = cutoff_ms {
            if entry.timestamp_ms < cut {
                continue;
            }
        }
        if let Some(min_lvl) = q.min_level {
            if entry.level < min_lvl {
                continue;
            }
        }
        let resolved_proc = if entry.process.starts_with("pid") {
            pid_names
                .and_then(|m| m.get(&entry.pid))
                .map(|s| s.as_str())
                .unwrap_or(entry.process.as_str())
        } else {
            entry.process.as_str()
        };
        if let Some(ref p) = proc_lc {
            let ep = resolved_proc.to_ascii_lowercase();
            let hit = if q.process_exact {
                ep == *p
            } else {
                ep.contains(p.as_str())
            };
            if !hit {
                continue;
            }
        }
        if let Some(ref s) = sub_lc {
            if !entry.subsystem.to_ascii_lowercase().contains(s.as_str()) {
                continue;
            }
        }
        if let Some(ref m) = msg_lc {
            if !entry.message.to_ascii_lowercase().contains(m.as_str())
                && !resolved_proc.to_ascii_lowercase().contains(m.as_str())
                && !entry.subsystem.to_ascii_lowercase().contains(m.as_str())
            {
                continue;
            }
        }
        let mut cloned = entry.clone();
        if resolved_proc != cloned.process {
            cloned.process = resolved_proc.to_string();
        }
        matched.push(cloned);
    }
    if q.limit > 0 && matched.len() > q.limit {
        matched.drain(..matched.len() - q.limit);
    }
    matched
}

/// Format an epoch millisecond timestamp as `YYYY-MM-DD HH:MM:SS.mmm`.
pub fn format_timestamp_ms(ts_ms: u64) -> String {
    let total_secs = (ts_ms / 1000) as i64;
    let ms = ts_ms % 1000;
    let days = total_secs.div_euclid(86400);
    let sod = total_secs.rem_euclid(86400);
    let hh = sod / 3600;
    let mm = (sod % 3600) / 60;
    let ss = sod % 60;
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    format!("{year:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02}.{ms:03}")
}

/// Format a log entry in `compact`, `syslog`, or `default` macOS `log show` style.
pub fn format_entry(entry: &LogEntry, style: &str) -> String {
    let ts = format_timestamp_ms(entry.timestamp_ms);
    match style {
        "syslog" => {
            if entry.subsystem.is_empty() {
                format!("{ts} iPhone {}[{}] <{}>: {}", entry.process, entry.pid, entry.level.label(), entry.message)
            } else {
                format!(
                    "{ts} iPhone {}[{}]({}) <{}>: {}",
                    entry.process,
                    entry.pid,
                    entry.subsystem,
                    entry.level.label(),
                    entry.message
                )
            }
        }
        "default" => {
            if entry.subsystem.is_empty() {
                format!(
                    "{ts} {:<7} {:<18} [pid={}] {}",
                    entry.level.label(),
                    entry.process,
                    entry.pid,
                    entry.message
                )
            } else {
                format!(
                    "{ts} {:<7} {:<18} [pid={} {}] {}",
                    entry.level.label(),
                    entry.process,
                    entry.pid,
                    entry.subsystem,
                    entry.message
                )
            }
        }
        _ => {
            // `compact` (macOS `log show --style compact`)
            if entry.subsystem.is_empty() {
                format!(
                    "{ts} {} {}[{}] {}",
                    entry.level.short_char(),
                    entry.process,
                    entry.pid,
                    entry.message
                )
            } else {
                format!(
                    "{ts} {} {}[{}] [{}] {}",
                    entry.level.short_char(),
                    entry.process,
                    entry.pid,
                    entry.subsystem,
                    entry.message
                )
            }
        }
    }
}

/// C-ABI entry point for native hooks (`logging_kit.cpp`: `_os_log_impl`, `syslog`, `NSLog`).
#[no_mangle]
pub extern "C" fn hm_logd_record_c(
    pid: u32,
    os_log_type: u8,
    process: *const c_char,
    subsystem: *const c_char,
    message: *const c_char,
) {
    let cstr_to_str = |ptr: *const c_char| -> &str {
        if ptr.is_null() {
            ""
        } else {
            unsafe { CStr::from_ptr(ptr) }.to_str().unwrap_or("")
        }
    };
    let msg = cstr_to_str(message);
    if msg.is_empty() {
        return;
    }
    record(
        pid,
        LogLevel::from_os_log_type(os_log_type),
        cstr_to_str(process),
        cstr_to_str(subsystem),
        msg,
    );
}

/// Native in-process replacement for iOS `logd` (`com.apple.logd`,
/// `com.apple.logd.events`, `com.apple.logd.admin`, `com.apple.logd.watchdog`).
///
/// Consumes high-frequency `os_log` / `os_activity` XPC traffic in-process
/// without spawning a dedicated virtual process, eliminating one full dyld
/// shared-cache view, thousands of VMAs, and cross-process Mach/XPC round-trips.
#[derive(Debug, Default)]
pub struct NativeLogdEngine {
    messages_received: AtomicU64,
    sync_replies: AtomicU64,
    firehose_reclaim_seq: AtomicU64,
}

impl NativeLogdEngine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn messages_received(&self) -> u64 {
        self.messages_received.load(Ordering::Relaxed)
    }

    pub fn sync_replies(&self) -> u64 {
        self.sync_replies.load(Ordering::Relaxed)
    }

    /// Handle an incoming Mach/XPC message addressed to a `logd` service or
    /// connection port. Returns `Some(reply_bytes)` when `reply_port != 0` and
    /// a synchronous reply is expected, or `None` for fire-and-forget log chunks.
    pub fn handle_message(&self, payload: Option<&[u8]>, reply_port: u32) -> Option<Vec<u8>> {
        self.handle_message_with_id(payload, 0x1000_0000, reply_port)
    }

    /// Variant that distinguishes synchronous Firehose/MIG requests (e.g. `0x2d51`,
    /// where `req_id < 0x1000_0000`) from XPC messages. Returns a valid 36-byte MIG
    /// error reply (`RetCode = KERN_FAILURE`) for synchronous MIG calls so
    /// `libsystem_trace` never blocks or dereferences a missing shmem mapping.
    pub fn handle_message_with_id(
        &self,
        _payload: Option<&[u8]>,
        req_id: u32,
        reply_port: u32,
    ) -> Option<Vec<u8>> {
        self.messages_received.fetch_add(1, Ordering::Relaxed);
        if reply_port == 0 {
            return None;
        }
        if req_id != 0 && req_id < 0x1000_0000 {
            if req_id == 0x2d51 {
                // `firehose_send_push_and_wait_sync` expects a 56-byte simple
                // MIG reply (`msgh_id = 0x2db5`, `msgh_size = 0x38`, `RetCode = 0`,
                // `uint64_t[2]` reclaimed bank cursors at offset `36..52`, and
                // `uint32_t out_flags` at `52..56`). Both banks cannot be
                // `u64::MAX` (`libdispatch` traps on `x8 & x9 == ~0`).
                let seq = self.firehose_reclaim_seq.fetch_add(1, Ordering::Relaxed) + 1;
                let mut buf = [0u8; 56];
                buf[0..4].copy_from_slice(&0x1200u32.to_le_bytes());
                buf[4..8].copy_from_slice(&56u32.to_le_bytes());
                buf[12..16].copy_from_slice(&reply_port.to_le_bytes());
                buf[20..24].copy_from_slice(&req_id.wrapping_add(100).to_le_bytes());
                buf[24..32].copy_from_slice(&[0, 0, 0, 1, 0, 0, 0, 0]);
                // RetCode = KERN_SUCCESS (0) at 32..36.
                buf[36..44].copy_from_slice(&seq.to_le_bytes());
                buf[44..52].copy_from_slice(&seq.to_le_bytes());
                // out_flags = 0 at 52..56.
                self.sync_replies.fetch_add(1, Ordering::Relaxed);
                return Some(buf.to_vec());
            }
            let mut buf = [0u8; 36];
            // XNU post-copyout header for `vpm_inbox`:
            // msgh_bits = MACH_MSGH_BITS(0, MACH_MSG_TYPE_MOVE_SEND_ONCE = 18) = 0x1200
            buf[0..4].copy_from_slice(&0x1200u32.to_le_bytes());
            buf[4..8].copy_from_slice(&36u32.to_le_bytes());
            // remote_port = 0, local_port = reply_port, voucher_port = 0
            buf[12..16].copy_from_slice(&reply_port.to_le_bytes());
            buf[20..24].copy_from_slice(&req_id.wrapping_add(100).to_le_bytes());
            // NDR_record (little-endian, 1-byte char, 4-byte int, IEEE float)
            buf[24..32].copy_from_slice(&[0, 0, 0, 1, 0, 0, 0, 0]);
            // RetCode = KERN_SUCCESS (0)
            buf[32..36].copy_from_slice(&0u32.to_le_bytes());
            self.sync_replies.fetch_add(1, Ordering::Relaxed);
            return Some(buf.to_vec());
        }
        let mut buf = [0u8; 128];
        let mut b = XpcReplyBuilder::new_simple(&mut buf, reply_port)?;
        b.set_message_id(0x2000_0000);
        b.put_int64(b"status", 0)?;
        let len = b.finish()?;
        self.sync_replies.fetch_add(1, Ordering::Relaxed);
        Some(buf[..len].to_vec())
    }
}

/// `SystemService` adapter for single-process mode compatibility.
#[derive(Debug, Default)]
pub struct LogdService {
    engine: NativeLogdEngine,
}

impl SystemService for LogdService {
    fn name(&self) -> &'static str {
        "com.apple.logd"
    }

    fn can_handle_xpc(
        &self,
        _payload: &[u8],
        remote_dest: u32,
        _process: &Process,
        connections: &[u32],
    ) -> bool {
        connections.contains(&remote_dest)
    }

    fn handle_xpc(
        &self,
        payload: &[u8],
        reply_port: u32,
        _remote_dest: u32,
        _process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        let reply = self.engine.handle_message(Some(payload), reply_port)?;
        if reply.len() > reply_buf.len() {
            return None;
        }
        reply_buf[..reply.len()].copy_from_slice(&reply);
        Some(reply.len())
    }

    fn handle(&self, _request: &XpcMessage) -> Option<XpcMessage> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xpc::XpcDecoder;

    #[test]
    fn fire_and_forget_consumes_without_reply() {
        let engine = NativeLogdEngine::new();
        assert!(engine.handle_message(None, 0).is_none());
        assert_eq!(engine.messages_received(), 1);
        assert_eq!(engine.sync_replies(), 0);
    }

    #[test]
    fn sync_request_returns_ok_xpc_reply() {
        let engine = NativeLogdEngine::new();
        let reply = engine.handle_message(None, 0x103).expect("reply");
        assert_eq!(u32::from_le_bytes(reply[20..24].try_into().unwrap()), 0x2000_0000);
        let root = XpcDecoder::parse_root(&reply[24..]).expect("xpc root");
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(root, b"status").unwrap()),
            Some(0)
        );
        assert_eq!(engine.messages_received(), 1);
        assert_eq!(engine.sync_replies(), 1);
    }

    #[test]
    fn firehose_mig_request_returns_reclaim_reply() {
        let engine = NativeLogdEngine::new();
        let reply = engine
            .handle_message_with_id(None, 0x2d51, 0x203)
            .expect("mig reply");
        assert_eq!(reply.len(), 56);
        assert_eq!(u32::from_le_bytes(reply[0..4].try_into().unwrap()), 0x1200);
        assert_eq!(u32::from_le_bytes(reply[4..8].try_into().unwrap()), 56);
        assert_eq!(u32::from_le_bytes(reply[12..16].try_into().unwrap()), 0x203);
        assert_eq!(u32::from_le_bytes(reply[20..24].try_into().unwrap()), 0x2db5);
        assert_eq!(u32::from_le_bytes(reply[32..36].try_into().unwrap()), 0);
        assert_eq!(u64::from_le_bytes(reply[36..44].try_into().unwrap()), 1);
        assert_eq!(u64::from_le_bytes(reply[44..52].try_into().unwrap()), 1);
        assert_eq!(u32::from_le_bytes(reply[52..56].try_into().unwrap()), 0);
        let reply2 = engine
            .handle_message_with_id(None, 0x2d51, 0x203)
            .expect("mig reply 2");
        assert_eq!(u64::from_le_bytes(reply2[36..44].try_into().unwrap()), 2);
        assert_eq!(u64::from_le_bytes(reply2[44..52].try_into().unwrap()), 2);
    }
}
