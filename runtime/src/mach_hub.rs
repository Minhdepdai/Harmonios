//! Virtual Process Model (VPM) cross-process Mach IPC hub.
//!
//! All logical Darwin `Process`es running on threads inside the same host OS
//! process share a `MachHub` that owns:
//!   1. Global Mach port objects (`GlobalPortId`) with single-owner receive
//!      rights and multi-holder send / send-once rights.
//!   2. The shared `launchd` bootstrap service registry (`bootstrap_check_in`
//!      and `bootstrap_look_up`) with optional on-demand daemon activation.
//!   3. Zero-copy in-memory `mach_msg` / `mach_msg2` routing with full XNU
//!      header swap, port-right translation (`MOVE_RECEIVE`, `MAKE_SEND`,
//!      `COPY_SEND`, `MOVE_SEND`, `MAKE_SEND_ONCE`, `MOVE_SEND_ONCE`), OOL
//!      memory / OOL port-array descriptors, audit trailers, and both
//!      `mach_msg` + `kevent(EVFILT_MACHPORT)` wakeups.

use crate::darwin::Process;
use crate::mach::Space;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

// Mach message header & descriptor constants (XNU osfmk/mach/message.h, LP64)
const MACH_MSGH_BITS_COMPLEX: u32 = 0x8000_0000;
const MACH_MSG_TYPE_MOVE_RECEIVE: u32 = 16;
const MACH_MSG_TYPE_MOVE_SEND: u32 = 17;
const MACH_MSG_TYPE_MOVE_SEND_ONCE: u32 = 18;
const MACH_MSG_TYPE_COPY_SEND: u32 = 19;
const MACH_MSG_TYPE_MAKE_SEND: u32 = 20;
const MACH_MSG_TYPE_MAKE_SEND_ONCE: u32 = 21;
const MACH_MSG_TYPE_DISPOSE_RECEIVE: u32 = 24;
const MACH_MSG_TYPE_DISPOSE_SEND: u32 = 25;
const MACH_MSG_TYPE_DISPOSE_SEND_ONCE: u32 = 26;
const MACH_PORT_TYPE_DEAD_NAME: u32 = 1 << 20;

fn copyin_result_disposition(disp: u32) -> Option<u32> {
    match disp {
        0 => Some(0),
        MACH_MSG_TYPE_MOVE_RECEIVE => Some(MACH_MSG_TYPE_MOVE_RECEIVE),
        MACH_MSG_TYPE_MOVE_SEND | MACH_MSG_TYPE_COPY_SEND | MACH_MSG_TYPE_MAKE_SEND => {
            Some(MACH_MSG_TYPE_MOVE_SEND)
        }
        MACH_MSG_TYPE_MOVE_SEND_ONCE | MACH_MSG_TYPE_MAKE_SEND_ONCE => {
            Some(MACH_MSG_TYPE_MOVE_SEND_ONCE)
        }
        MACH_MSG_TYPE_DISPOSE_RECEIVE
        | MACH_MSG_TYPE_DISPOSE_SEND
        | MACH_MSG_TYPE_DISPOSE_SEND_ONCE => Some(0),
        _ => None,
    }
}

const MACH_MSG_PORT_DESCRIPTOR: u8 = 0;
const MACH_MSG_OOL_DESCRIPTOR: u8 = 1;
const MACH_MSG_OOL_PORTS_DESCRIPTOR: u8 = 2;
const MACH_MSG_OOL_VOLATILE_DESCRIPTOR: u8 = 3;
const MACH_MSG_GUARDED_PORT_DESCRIPTOR: u8 = 4;

const MACH_SEND_INVALID_DEST: u32 = 0x1000_0003;
const MACH_SEND_INVALID_DATA: u32 = 0x1000_0002;
const MACH_SEND_INVALID_RIGHT: u32 = 0x1000_000a;
const MAX_VPM_MESSAGE_BYTES: usize = 1024 * 1024;
const MAX_VPM_OOL_BYTES: usize = 64 * 1024 * 1024;
const MAX_INBOX_CAPACITY: usize = 16_384;
const MAX_PORT_INBOX_CAPACITY: usize = 512;

/// Cross-process Mach semaphore shared through `MachHub` port bindings so
/// `IPC::StreamClientConnection` / `IPC::StreamServerConnection` (`WebContent`
/// <-> `GPU`) can `semaphore_signal_trap` and `semaphore_wait_trap` across VPM.
pub struct SharedSemaphore {
    state: Mutex<(u32, u64, bool)>,
    cv: Condvar,
}

impl SharedSemaphore {
    pub fn new(initial_count: u32) -> Self {
        Self {
            state: Mutex::new((initial_count, 0, false)),
            cv: Condvar::new(),
        }
    }

    pub fn signal(&self) -> u32 {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.2 {
            return 42; // KERN_TERMINATED / SemaphoreDestroyed
        }
        s.0 = s.0.saturating_add(1);
        self.cv.notify_one();
        0
    }

    pub fn signal_all(&self) -> u32 {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.2 {
            return 42;
        }
        s.1 = s.1.wrapping_add(1);
        self.cv.notify_all();
        0
    }

    pub fn destroy(&self) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.2 = true;
        self.cv.notify_all();
    }

    pub fn try_acquire(&self) -> Result<bool, u32> {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.2 {
            return Err(42);
        }
        if s.0 > 0 {
            s.0 -= 1;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn wait(
        &self,
        timeout: Option<Duration>,
        stopping: &std::sync::atomic::AtomicBool,
    ) -> u32 {
        let deadline = timeout.and_then(|d| Instant::now().checked_add(d));
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let my_epoch = s.1;
        loop {
            if s.2 {
                return 42; // SemaphoreDestroyed
            }
            if s.0 > 0 {
                s.0 -= 1;
                return 0; // Success
            }
            if s.1 != my_epoch {
                return 0; // Woken by signal_all
            }
            if stopping.load(Ordering::Acquire) {
                return 14; // Aborted
            }
            let slice = match deadline {
                Some(end) => {
                    let now = Instant::now();
                    if now >= end {
                        return 49; // OperationTimedOut
                    }
                    (end - now).min(Duration::from_millis(100))
                }
                None => Duration::from_millis(100),
            };
            let (guard, _) = self
                .cv
                .wait_timeout(s, slice)
                .unwrap_or_else(|e| e.into_inner());
            s = guard;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GlobalPortId(pub u64);

#[derive(Clone, Debug)]
pub struct DeliveredOolSegment {
    /// Byte offset inside `DeliveredMessage::bytes` of the 8-byte `address`
    /// field in the LP64 `mach_msg_ool_descriptor_t` / `mach_msg_ool_ports_descriptor_t`.
    pub descriptor_address_offset: usize,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct DeliveredMessage {
    pub dest_port: u32,
    pub bytes: Vec<u8>,
    pub ool_segments: Vec<DeliveredOolSegment>,
    pub auxiliary: Vec<u8>,
    pub sender_pid: u32,
    pub sender_uid: u32,
    pub sender_tid: u32,
}

struct InboxInner {
    buckets: HashMap<u32, VecDeque<(u64, DeliveredMessage)>>,
    total_len: usize,
    head_seq: u64,
    tail_seq: u64,
}

impl Default for InboxInner {
    fn default() -> Self {
        Self {
            buckets: HashMap::new(),
            total_len: 0,
            head_seq: u64::MAX / 2,
            tail_seq: (u64::MAX / 2) + 1,
        }
    }
}

/// Per-virtual-process incoming queue of cross-process Mach messages bucketed by destination port.
#[derive(Default)]
pub struct ProcessInbox {
    inner: Mutex<InboxInner>,
}

impl ProcessInbox {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&self, msg: DeliveredMessage) -> bool {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.total_len >= MAX_INBOX_CAPACITY
            || inner
                .buckets
                .get(&msg.dest_port)
                .is_some_and(|b| b.len() >= MAX_PORT_INBOX_CAPACITY)
        {
            return false;
        }
        let seq = inner.tail_seq;
        inner.tail_seq = inner.tail_seq.wrapping_add(1);
        inner.total_len += 1;
        inner
            .buckets
            .entry(msg.dest_port)
            .or_default()
            .push_back((seq, msg));
        true
    }

    pub fn has_pending_for(&self, ports: &Space, receiver: u32) -> bool {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner
            .buckets
            .get(&receiver)
            .is_some_and(|q| !q.is_empty())
        {
            return true;
        }
        if !ports.has_port_set(receiver) {
            return false;
        }
        inner
            .buckets
            .iter()
            .any(|(&port, q)| !q.is_empty() && ports.port_set_contains(receiver, port))
    }

    /// Peek at the first matching message's `(dest_port, body_len, aux_len)`
    /// without removing it (used for `MACH_RCV_TOO_LARGE` probes).
    pub fn peek_matching(&self, ports: &Space, receiver: u32) -> Option<(u32, usize, usize)> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, m)) = inner.buckets.get(&receiver).and_then(|q| q.front()) {
            return Some((m.dest_port, m.bytes.len(), m.auxiliary.len()));
        }
        if !ports.has_port_set(receiver) {
            return None;
        }
        inner
            .buckets
            .iter()
            .filter_map(|(&port, q)| {
                let (seq, m) = q.front()?;
                ports
                    .port_set_contains(receiver, port)
                    .then_some((*seq, m))
            })
            .min_by_key(|(seq, _)| *seq)
            .map(|(_, m)| (m.dest_port, m.bytes.len(), m.auxiliary.len()))
    }

    pub fn pop_matching(&self, ports: &Space, receiver: u32) -> Option<DeliveredMessage> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let target_port = if inner
            .buckets
            .get(&receiver)
            .is_some_and(|q| !q.is_empty())
        {
            receiver
        } else if ports.has_port_set(receiver) {
            inner
                .buckets
                .iter()
                .filter_map(|(&port, q)| {
                    let (seq, _) = q.front()?;
                    ports
                        .port_set_contains(receiver, port)
                        .then_some((*seq, port))
                })
                .min_by_key(|(seq, _)| *seq)
                .map(|(_, port)| port)?
        } else {
            return None;
        };
        let (popped, empty) = {
            let q = inner.buckets.get_mut(&target_port)?;
            (q.pop_front(), q.is_empty())
        };
        if empty {
            inner.buckets.remove(&target_port);
        }
        if popped.is_some() {
            inner.total_len = inner.total_len.saturating_sub(1);
        }
        popped.map(|(_, m)| m)
    }

    /// Re-insert a message at the front if copyout failed due to a too-small
    /// receiver buffer.
    pub fn push_front(&self, msg: DeliveredMessage) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let seq = inner.head_seq;
        inner.head_seq = inner.head_seq.wrapping_sub(1);
        inner.total_len += 1;
        inner
            .buckets
            .entry(msg.dest_port)
            .or_default()
            .push_front((seq, msg));
    }

    /// Drain all queued messages destined for a receive port being transferred
    /// via `MACH_MSG_TYPE_MOVE_RECEIVE`.
    pub fn drain_for_port(&self, port: u32) -> Vec<DeliveredMessage> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(q) = inner.buckets.remove(&port) else {
            return Vec::new();
        };
        inner.total_len = inner.total_len.saturating_sub(q.len());
        q.into_iter().map(|(_, m)| m).collect()
    }

    pub fn len(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .total_len
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn debug_summary(&self) -> String {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut ordered: Vec<(u64, &DeliveredMessage)> = inner
            .buckets
            .values()
            .flat_map(|q| q.iter().map(|(seq, m)| (*seq, m)))
            .collect();
        ordered.sort_by_key(|(seq, _)| *seq);
        let mut items = Vec::new();
        for (_, m) in ordered.into_iter().take(6) {
            let id = if m.bytes.len() >= 24 {
                read_u32(&m.bytes, 20)
            } else {
                0
            };
            let hint = m
                .bytes
                .windows(10)
                .position(|w| w == b"com.apple.")
                .map(|pos| {
                    let tail = &m.bytes[pos..];
                    let end = tail
                        .iter()
                        .position(|&b| !(0x21..=0x7e).contains(&b))
                        .unwrap_or(tail.len())
                        .min(48);
                    String::from_utf8_lossy(&tail[..end]).into_owned()
                });
            if let Some(h) = hint {
                items.push(format!(
                    "0x{:x}(id=0x{:x},from={},s={h})",
                    m.dest_port, id, m.sender_pid
                ));
            } else {
                items.push(format!(
                    "0x{:x}(id=0x{:x},from={})",
                    m.dest_port, id, m.sender_pid
                ));
            }
        }
        format!("len={} [{}]", inner.total_len, items.join(", "))
    }

    pub fn peek_ports_and_senders(&self, limit: usize) -> Vec<(u32, u32)> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut ordered: Vec<(u64, u32, u32)> = inner
            .buckets
            .values()
            .flat_map(|q| q.iter().map(|(seq, m)| (*seq, m.dest_port, m.sender_pid)))
            .collect();
        ordered.sort_by_key(|(seq, _, _)| *seq);
        ordered
            .into_iter()
            .take(limit)
            .map(|(_, dest_port, sender_pid)| (dest_port, sender_pid))
            .collect()
    }
}

#[derive(Clone, Copy, Debug)]
struct PortBinding {
    global_id: GlobalPortId,
    is_send_once: bool,
}

struct PortObject {
    owner_pid: u32,
    owner_port: u32,
    send_holders: Vec<(u32, u32)>,
    /// Global port ID armed via `mach_port_request_notification(..., MACH_NOTIFY_PORT_DESTROYED = 69)`.
    /// When the receive right would be destroyed (by task exit or `mach_port_destruct` /
    /// `mach_port_destroy` / `mach_port_mod_refs`), the receive right is transferred back to
    /// the notifier in a 40-byte complex `MACH_NOTIFY_PORT_DESTROYED` (69) Mach message instead
    /// of killing the port and invalidating client send rights (XNU `ipc_port_destroy`).
    port_destroyed_notify: Option<GlobalPortId>,
}

/// Callback invoked when a virtual process looks up an on-demand Mach service
/// that has not yet checked in. Returns `true` if a daemon spawn was initiated.
pub type OnDemandSpawner = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// Callback invoked by Darwin `posix_spawn` to launch a registered virtual
/// executable / `.appex` extension on a new thread inside this host PID.
/// Returns the virtual PID (`> 0`) or `0` if not registered.
pub type OnDemandExecSpawner = Arc<dyn Fn(&str) -> u64 + Send + Sync>;

const ROLE_SYSTEM_STATUS: u8 = 1 << 0;
const ROLE_SPRINGBOARD: u8 = 1 << 1;
const ROLE_POSTERBOARD: u8 = 1 << 2;
const ROLE_SECURITYD: u8 = 1 << 3;
const ROLE_MOBILEACTIVATIOND: u8 = 1 << 4;
const ROLE_CHECKED: u8 = 1 << 7;

/// Explicit toggle for Tier-1 in-process native service interception (`logd`,
/// `cfprefsd`). `notifyd` and `timed` are enabled unconditionally; `logd` and
/// `cfprefsd` remain gated until Firehose/shmem parity is complete.
static NATIVE_TIER1_INTERCEPTION_ENABLED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

static PROMOTED_FG_SERVICES: OnceLock<Mutex<HashMap<String, std::time::Instant>>> =
    OnceLock::new();

fn record_promoted_fg_service(name: &str) {
    if name.is_empty() || name.len() > 160 {
        return;
    }
    let map = PROMOTED_FG_SERVICES.get_or_init(|| Mutex::new(HashMap::new()));
    let now = std::time::Instant::now();
    let expiry = now + std::time::Duration::from_secs(20);
    let Ok(mut guard) = map.try_lock() else {
        return;
    };
    if guard.len() >= 128 {
        guard.retain(|_, exp| *exp > now);
    }
    guard.insert(name.to_string(), expiry);
}

fn is_generic_service_token(tok: &str) -> bool {
    matches!(
        tok,
        "com"
            | "apple"
            | "xpc"
            | "daemon"
            | "agent"
            | "service"
            | "server"
            | "system"
            | "private"
            | "mobile"
            | "internal"
            | "core"
            | "user"
            | "ios"
            | "ui"
            | "app"
            | "kit"
            | "helper"
            | "proxy"
    )
}

/// Returns true if `arg1` (launchd job label) or `exe` (guest executable path)
/// matches a MachService recently looked up by a foreground interactive process
/// (`SpringBoard`, `backboardd`, `InputUI`, `Spotlight`, `PosterBoard`, `.app/`).
///
/// # Safety
/// `arg1` and `exe` must be null or valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn hm_vpm_is_service_promoted(
    arg1: *const std::ffi::c_char,
    exe: *const std::ffi::c_char,
) -> bool {
    let Some(map) = PROMOTED_FG_SERVICES.get() else {
        return false;
    };
    let arg1_str = if !arg1.is_null() {
        unsafe { std::ffi::CStr::from_ptr(arg1) }.to_str().unwrap_or("")
    } else {
        ""
    };
    let exe_str = if !exe.is_null() {
        unsafe { std::ffi::CStr::from_ptr(exe) }.to_str().unwrap_or("")
    } else {
        ""
    };
    if arg1_str.is_empty() && exe_str.is_empty() {
        return false;
    }
    let exe_base = exe_str.rsplit('/').next().unwrap_or("");
    let now = std::time::Instant::now();
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    guard.retain(|_, exp| *exp > now);
    for svc in guard.keys() {
        if !arg1_str.is_empty()
            && (svc == arg1_str || svc.starts_with(arg1_str) || arg1_str.starts_with(svc.as_str()))
        {
            return true;
        }
        if exe_base.len() >= 4 {
            for tok in svc.split('.') {
                if tok.len() >= 4
                    && !is_generic_service_token(tok)
                    && tok.eq_ignore_ascii_case(exe_base)
                {
                    return true;
                }
            }
        }
    }
    false
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NativeServiceKind {
    Parked,
    FigXpc,
    Logd,
    Notifyd,
    Cfprefsd,
    Timed,
}

#[derive(Default)]
struct HubState {
    /// Registered live virtual processes (`pid -> *const Process`).
    /// Every access to a peer `*const Process` occurs while holding `inner`
    /// so `unregister_process` in `Process::drop` is fully synchronized.
    processes: HashMap<u32, usize>,
    /// Global Mach port objects indexed by `GlobalPortId`.
    ports: HashMap<GlobalPortId, PortObject>,
    /// Per-process port-name bindings `(pid, local_port_name) -> PortBinding`.
    bindings: HashMap<(u32, u32), PortBinding>,
    /// Shared `launchd` bootstrap service table `service_name -> GlobalPortId`.
    services: HashMap<String, GlobalPortId>,
    /// Virtual kernel-parked services for optional daemons whose binary is
    /// absent on disk (e.g. `com.apple.sleepd.sleepserver`).
    parked_services: HashMap<String, GlobalPortId>,
    /// Global port IDs backed by the kernel parked stub or a native in-process
    /// service replacement rather than a live virtual daemon.
    parked_ports: HashSet<GlobalPortId>,
    /// Native in-process service handler kind associated with each parked/native port.
    native_port_kinds: HashMap<GlobalPortId, NativeServiceKind>,
    /// Optional on-demand daemon spawner hook (registered by native host).
    spawner: Option<OnDemandSpawner>,
    /// Optional executable spawner hook for Darwin `posix_spawn`.
    exec_spawner: Option<OnDemandExecSpawner>,
    /// Services currently being activated so concurrent lookups coalesce.
    activating: HashMap<String, Instant>,
    /// Services whose on-demand daemon crashed or timed out recently; lookups
    /// return `None` immediately during cooldown instead of stalling the
    /// caller's main thread for 3.5 seconds per retry.
    failed_services: HashMap<String, Instant>,
    /// Shared VM memory entries (`mach_make_memory_entry_64`) keyed by `GlobalPortId`
    /// so `CA::Render::Shmem` and `xpc_shmem_t` share live physical pages across VPM.
    memory_entries: HashMap<GlobalPortId, MemoryEntry>,
    /// Kernel-owned Darwin fileports (`fileport_makeport` / `fileport_makefd`)
    /// keyed by `GlobalPortId` so `NSFileHandle` / `xpc_fd_t` transfers cleanly
    /// across virtual processes via `MACH_MSG_PORT_DESCRIPTOR`.
    fileports: HashMap<GlobalPortId, FileportEntry>,
    /// Cross-process `IOSurface` Mach ports (`IOSurfaceCreateMachPort` /
    /// `IOSurfaceLookupFromMachPort`) keyed by `GlobalPortId -> surface_id`.
    iosurface_ports: HashMap<GlobalPortId, u32>,
    /// Cross-process Mach semaphores (`semaphore_create`) keyed by `GlobalPortId`
    /// so WebKit's `IPC::StreamClientConnection` / `IPC::StreamServerConnection`
    /// (`WebContent` <-> `GPU`) can signal and wait across virtual processes.
    semaphores: HashMap<GlobalPortId, Arc<SharedSemaphore>>,
    /// Remote task ports (`task_for_pid` / `task_name_for_pid` / `pid_for_task`)
    /// keyed by `target_pid -> GlobalPortId` and `GlobalPortId -> target_pid`.
    task_ports_by_pid: HashMap<u32, GlobalPortId>,
    task_pids_by_port: HashMap<GlobalPortId, u32>,
    /// Host special ports (`host_set_special_port` / `host_get_special_port`).
    host_special_ports: HashMap<u32, GlobalPortId>,
    /// Diagnostic service names inferred from `launchd` `bootstrap_look_up` requests/replies.
    pending_lookups: HashMap<GlobalPortId, String>,
    port_lookup_names: HashMap<GlobalPortId, String>,
    /// Diagnostic last routed send summary keyed by `(sender_pid, reply_port)`.
    last_reply_context: HashMap<(u32, u32), ReplyContext>,
    /// Bounded 2s hot-pair sampler for diagnosing simulator daemon loops.
    hot_pair_window_start: Option<std::time::Instant>,
    hot_pair_counts: HashMap<(u32, u32), u32>,
    hot_pair_logged: u8,
    /// Cached per-PID process role bitmask so hot-path Mach sends avoid
    /// repeated `vpm_proc::executable_of` lock + `String` allocations.
    process_roles: HashMap<u32, u8>,
    /// Generic sliding-window rate tracker for repeated `launchd` lookups of
    /// unregistered/pruned services: `(sender_pid, fnv1a(service_name)) -> (window_start, count)`.
    absent_lookup_rates: HashMap<(u32, u64), (std::time::Instant, u32)>,
    system_status_pid: u32,
    springboard_pid: u32,
    posterboard_pid: u32,
}

#[derive(Clone, Copy, Debug)]
struct ReplyContext {
    dest_pid: u32,
    dest_local_port: u32,
    dest_global_id: GlobalPortId,
    msg_id: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct MemoryEntryInfo {
    pub fd: i32,
    pub src_addr: u64,
    pub size: u64,
    pub base_offset: u64,
    pub immutable: bool,
}

struct MemoryEntry {
    fd: i32,
    owns_fd: bool,
    src_addr: u64,
    size: u64,
    base_offset: u64,
    immutable: bool,
}

impl Drop for MemoryEntry {
    fn drop(&mut self) {
        #[cfg(unix)]
        if self.owns_fd && self.fd >= 0 {
            unsafe {
                host_close_fd(self.fd);
            }
        }
        self.fd = -1;
    }
}

struct FileportEntry {
    host_fd: i32,
    path: Vec<u8>,
    kind: crate::vfs::DescriptorKind,
}

#[cfg(unix)]
unsafe extern "C" {
    #[link_name = "close"]
    fn host_close_fd(fd: i32) -> i32;
}

impl Drop for FileportEntry {
    fn drop(&mut self) {
        #[cfg(unix)]
        if self.host_fd >= 0 {
            unsafe {
                host_close_fd(self.host_fd);
            }
            self.host_fd = -1;
        }
    }
}

pub struct MachHub {
    next_port_id: AtomicU64,
    inner: Mutex<HubState>,
    service_ready: Condvar,
    native_logd: crate::services::NativeLogdEngine,
    native_notifyd: crate::services::NativeNotifydEngine,
    native_cfprefsd: crate::services::NativeCfprefsdEngine,
    native_timed: crate::services::NativeTimedEngine,
}

unsafe impl Send for MachHub {}
unsafe impl Sync for MachHub {}

static GLOBAL_HUB: OnceLock<Arc<MachHub>> = OnceLock::new();

impl Default for MachHub {
    fn default() -> Self {
        Self::new()
    }
}

impl MachHub {
    pub fn global() -> Arc<Self> {
        GLOBAL_HUB
            .get_or_init(|| Arc::new(Self::new()))
            .clone()
    }

    pub fn new() -> Self {
        Self {
            next_port_id: AtomicU64::new(1),
            inner: Mutex::new(HubState::default()),
            service_ready: Condvar::new(),
            native_logd: crate::services::NativeLogdEngine::new(),
            native_notifyd: crate::services::NativeNotifydEngine::new(),
            native_cfprefsd: crate::services::NativeCfprefsdEngine::new(),
            native_timed: crate::services::NativeTimedEngine::new(),
        }
    }

    pub fn native_logd(&self) -> &crate::services::NativeLogdEngine {
        &self.native_logd
    }

    pub fn native_notifyd(&self) -> &crate::services::NativeNotifydEngine {
        &self.native_notifyd
    }

    pub fn native_cfprefsd(&self) -> &crate::services::NativeCfprefsdEngine {
        &self.native_cfprefsd
    }

    pub fn native_timed(&self) -> &crate::services::NativeTimedEngine {
        &self.native_timed
    }

    fn alloc_global_id(&self) -> GlobalPortId {
        GlobalPortId(self.next_port_id.fetch_add(1, Ordering::Relaxed))
    }

    /// Register a live virtual `Process` by its Darwin PID so other virtual
    /// processes can route Mach messages directly to it.
    ///
    /// # Safety
    /// `process` must be null or point to a valid, pinned `Process` whose lifetime
    /// exceeds its registration until `unregister_process` or `detach_process_for_exec`.
    pub unsafe fn register_process(&self, process: *const Process) {
        if process.is_null() {
            return;
        }
        let pid = (*process).pid;
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.processes.insert(pid, process as usize);
    }

    /// Detach a virtual `Process` pointer prior to `Process::drop` during an in-place
    /// `POSIX_SPAWN_SETEXEC` / `execve` replacement, preserving all Mach ports and
    /// service registrations while ensuring no peer dereferences the old `Process`.
    pub fn detach_process_for_exec(&self, pid: u32) {
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(slot) = state.processes.get_mut(&pid) {
            *slot = 0;
        }
    }

    /// Returns true when `(pid, local_port)` is a private reply port previously
    /// sent to a peer (`last_reply_context` present) whose peer has already
    /// consumed/destroyed its send-once right (`send_holders.is_empty()`),
    /// meaning no peer can ever deliver a reply on this port.
    pub fn is_orphaned_reply_port(&self, pid: u32, local_port: u32) -> bool {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(binding) = state.bindings.get(&(pid, local_port)) else {
            return false;
        };
        let Some(obj) = state.ports.get(&binding.global_id) else {
            return false;
        };
        obj.owner_pid == pid
            && obj.owner_port == local_port
            && obj.send_holders.is_empty()
            && state.last_reply_context.contains_key(&(pid, local_port))
    }

    /// Returns true when `(pid, local_port)` has never been bound into
    /// `MachHub` (no cross-process peer holds a send/send-once right to it).
    pub fn is_local_only_port(&self, pid: u32, local_port: u32) -> bool {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        !state.bindings.contains_key(&(pid, local_port))
    }

    /// Describe who owns or holds send/send-once rights to `(pid, local_port)` for
    /// non-intrusive Simulator IPC wait diagnostics.
    pub fn describe_port_target(&self, pid: u32, local_port: u32) -> String {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(binding) = state.bindings.get(&(pid, local_port)) else {
            return "local-only".into();
        };
        let gid = binding.global_id;
        let Some(obj) = state.ports.get(&gid) else {
            return format!("gid={} unmapped", gid.0);
        };
        let mut peers = Vec::new();
        for &(hpid, hport) in &obj.send_holders {
            if hpid == pid {
                peers.push(format!("self@0x{hport:x}"));
            } else {
                let exe = crate::darwin::vpm_proc::executable_of(hpid);
                peers.push(format!("peer={hpid}({exe})@0x{hport:x}"));
            }
        }
        let mut svc_suffix = String::new();
        if let Some(svc) = state
            .port_lookup_names
            .get(&gid)
            .or_else(|| state.pending_lookups.get(&gid))
        {
            svc_suffix = format!(" svc={svc}");
        }
        let mut ctx_suffix = String::new();
        if let Some(&ctx) = state.last_reply_context.get(&(pid, local_port)) {
            let dst_exe = crate::darwin::vpm_proc::executable_of(ctx.dest_pid);
            let short_dst = dst_exe.rsplit('/').next().unwrap_or(&dst_exe);
            let svc = state
                .port_lookup_names
                .get(&ctx.dest_global_id)
                .or_else(|| state.pending_lookups.get(&ctx.dest_global_id))
                .map(String::as_str)
                .unwrap_or("?");
            ctx_suffix = format!(
                " last=to={}({short_dst})@0x{:x}/svc={svc}/id=0x{:x}",
                ctx.dest_pid, ctx.dest_local_port, ctx.msg_id
            );
        }
        format!(
            "gid={} owner={}@0x{:x} holders=[{}]{svc_suffix}{ctx_suffix}",
            gid.0,
            obj.owner_pid,
            obj.owner_port,
            peers.join(",")
        )
    }

    /// Compact per-entry listing of messages queued in `launchd` (`pid=1`) with resolved
    /// service names so `hilog` never truncates them.
    pub fn debug_launchd_inbox_lines(&self, limit: usize) -> Vec<String> {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(&proc_addr) = state.processes.get(&1) else {
            return Vec::new();
        };
        if proc_addr == 0 {
            return Vec::new();
        }
        let proc_ref = unsafe { &*(proc_addr as *const Process) };
        let ordered = {
            let inner = proc_ref.vpm_inbox.inner.lock().unwrap_or_else(|e| e.into_inner());
            let mut items: Vec<(u64, u32, u32, u32)> = inner
                .buckets
                .values()
                .flat_map(|q| {
                    q.iter().map(|(seq, m)| {
                        let id = if m.bytes.len() >= 24 {
                            read_u32(&m.bytes, 20)
                        } else {
                            0
                        };
                        (*seq, m.dest_port, m.sender_pid, id)
                    })
                })
                .collect();
            items.sort_by_key(|(seq, _, _, _)| *seq);
            items.truncate(limit);
            items
        };
        let mut lines = Vec::new();
        for (_, dest_port, sender_pid, id) in ordered {
            let gid = state
                .bindings
                .get(&(1, dest_port))
                .map(|b| b.global_id)
                .unwrap_or(GlobalPortId(0));
            let svc = state
                .port_lookup_names
                .get(&gid)
                .map(String::as_str)
                .or_else(|| {
                    state
                        .services
                        .iter()
                        .find(|(_, &g)| g == gid)
                        .map(|(k, _)| k.as_str())
                })
                .unwrap_or("?");
            let exe = crate::darwin::vpm_proc::executable_of(sender_pid);
            let short_exe = exe.rsplit('/').next().unwrap_or(&exe);
            lines.push(format!(
                "port=0x{:x} gid={} svc={svc} id=0x{id:x} from={}({short_exe})",
                dest_port, gid.0, sender_pid
            ));
        }
        lines
    }

    /// Compact diagnostic snapshot of a peer process's VPM inbox and kevent state.
    pub fn debug_process_ipc_state(&self, target_pid: u32) -> (String, String) {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(&proc_addr) = state.processes.get(&target_pid) else {
            return (format!("pid={target_pid} not-registered"), String::new());
        };
        if proc_addr == 0 {
            return (format!("pid={target_pid} detached-for-exec"), String::new());
        }
        let proc_ref = unsafe { &*(proc_addr as *const Process) };
        let inbox = proc_ref.vpm_inbox.debug_summary();
        let kq = proc_ref.workqueue.debug_summary(proc_ref);
        let mut port_names = String::new();
        if target_pid == 1 {
            let mut seen = Vec::new();
            for item in proc_ref.vpm_inbox.peek_ports_and_senders(8) {
                if seen.contains(&item.0) {
                    continue;
                }
                seen.push(item.0);
                let gid = state
                    .bindings
                    .get(&(target_pid, item.0))
                    .map(|b| b.global_id)
                    .unwrap_or(GlobalPortId(0));
                let svc = state
                    .services
                    .iter()
                    .find(|(_, &g)| g == gid)
                    .map(|(k, _)| k.as_str())
                    .unwrap_or("?");
                let exe = crate::darwin::vpm_proc::executable_of(item.1);
                if !port_names.is_empty() {
                    port_names.push(',');
                }
                port_names.push_str(&format!("0x{:x}=gid{}({svc},from={}={exe})", item.0, gid.0, item.1));
            }
        }
        (
            format!("pid={target_pid} inbox=({inbox}) ports=[{port_names}]"),
            format!("pid={target_pid} kq=({kq})"),
        )
    }

    /// Arm or clear a hub-level `MACH_NOTIFY_PORT_DESTROYED` (69) notification on
    /// `target_port` (owned by `process`). Survives `MACH_MSG_TYPE_MOVE_RECEIVE` so
    /// when a daemon that checked in a `MachServices` port exits, `launchd` receives
    /// the receive right back intact instead of destroying the service port.
    ///
    /// Returns `Some(previous_notify_port)` if a previous hub-level notification was
    /// replaced (expressed as a fresh external `SEND_ONCE` right in `process`), or
    /// `None` if no hub-level notification was previously armed.
    pub fn set_port_destroyed_notify(
        &self,
        process: &Process,
        target_port: u32,
        notify_port: u32,
        want_previous: bool,
    ) -> Option<u32> {
        if target_port == 0 || target_port == u32::MAX || !process.ports.has_receive(target_port) {
            return None;
        }
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state
            .processes
            .entry(process.pid)
            .or_insert(process as *const Process as usize);
        let Ok(target_gid) = self.ensure_global_port_locked(&mut state, process, target_port) else {
            return None;
        };
        let new_notify_gid = if notify_port == 0 || notify_port == u32::MAX {
            None
        } else {
            self.ensure_global_port_locked(&mut state, process, notify_port)
                .ok()
        };
        let prev_gid = state
            .ports
            .get_mut(&target_gid)
            .and_then(|obj| std::mem::replace(&mut obj.port_destroyed_notify, new_notify_gid));
        if !want_previous {
            return None;
        }
        let prev_gid = prev_gid?;
        if !state.ports.contains_key(&prev_gid) {
            return None;
        }
        let prev_so = process.ports.allocate_external_send_once()?;
        if let Some(prev_obj) = state.ports.get_mut(&prev_gid) {
            prev_obj.send_holders.push((process.pid, prev_so));
        }
        state.bindings.insert(
            (process.pid, prev_so),
            PortBinding {
                global_id: prev_gid,
                is_send_once: true,
            },
        );
        Some(prev_so)
    }

    /// Return whether `(pid, port)` has a live hub-level `MACH_NOTIFY_PORT_DESTROYED` (69)
    /// notification armed (even if armed by a prior owner before `MOVE_RECEIVE`).
    pub fn has_port_destroyed_notify(&self, pid: u32, port: u32) -> bool {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(binding) = state.bindings.get(&(pid, port)) else {
            return false;
        };
        let Some(obj) = state.ports.get(&binding.global_id) else {
            return false;
        };
        obj.port_destroyed_notify
            .is_some_and(|ngid| state.ports.contains_key(&ngid))
    }

    /// Allocate a receive right in `receiver` for `global_id`, or upgrade an
    /// existing non-send-once `SEND` right that `receiver` already holds for
    /// `global_id` in-place to `RECEIVE | SEND` (matching XNU `ipc_right_copyout`
    /// so `launchd` gets back the exact original port name on `PORT_DESTROYED`).
    fn allocate_or_upgrade_receive_locked(
        state: &mut HubState,
        global_id: GlobalPortId,
        receiver: &Process,
    ) -> Option<u32> {
        let existing_send = state.ports.get(&global_id).and_then(|obj| {
            obj.send_holders
                .iter()
                .find(|&&(p, n)| {
                    p == receiver.pid
                        && state
                            .bindings
                            .get(&(p, n))
                            .is_some_and(|b| b.global_id == global_id && !b.is_send_once)
                        && receiver.ports.has_send(n)
                        && !receiver.ports.has_receive(n)
                })
                .map(|&(_, n)| n)
        });
        if let Some(existing) = existing_send {
            if receiver.ports.grant_receive_on_existing_send(existing) {
                if let Some(obj) = state.ports.get_mut(&global_id) {
                    obj.send_holders
                        .retain(|&(p, n)| !(p == receiver.pid && n == existing));
                }
                state.bindings.insert(
                    (receiver.pid, existing),
                    PortBinding {
                        global_id,
                        is_send_once: false,
                    },
                );
                return Some(existing);
            }
        }
        let new_recv = receiver.ports.allocate_receive()?;
        crate::darwin::iokit_sim::remove_port(receiver.pid, new_recv);
        state.bindings.insert(
            (receiver.pid, new_recv),
            PortBinding {
                global_id,
                is_send_once: false,
            },
        );
        Some(new_recv)
    }

    fn enqueue_port_destroyed_notification(
        notifier_addr: usize,
        notify_port: u32,
        moved_recv_port: u32,
    ) {
        if notifier_addr == 0 || notify_port == 0 || moved_recv_port == 0 {
            return;
        }
        let notifier = unsafe { &*(notifier_addr as *const Process) };
        if !notifier.ports.has_receive(notify_port) {
            return;
        }
        // XNU mach_port_destroyed_notification_t (LP64, 40 bytes):
        //   0..24:  mach_msg_header_t (bits=COMPLEX | (MOVE_SEND_ONCE<<8), size=40, local=notify_port, id=69)
        //   24..28: mach_msg_body_t (msgh_descriptor_count=1)
        //   28..40: mach_msg_port_descriptor_t (name=moved_recv_port, disposition=MOVE_RECEIVE(16), type=0)
        let mut msg = vec![0u8; 40];
        write_u32(
            &mut msg,
            0,
            MACH_MSGH_BITS_COMPLEX | (MACH_MSG_TYPE_MOVE_SEND_ONCE << 8),
        );
        write_u32(&mut msg, 4, 40);
        write_u32(&mut msg, 8, 0);
        write_u32(&mut msg, 12, notify_port);
        write_u32(&mut msg, 16, 0);
        write_u32(&mut msg, 20, 69);
        write_u32(&mut msg, 24, 1);
        write_u32(&mut msg, 28, moved_recv_port);
        msg[38] = MACH_MSG_TYPE_MOVE_RECEIVE as u8;
        msg[39] = MACH_MSG_PORT_DESCRIPTOR;
        if notifier.vpm_inbox.push(DeliveredMessage {
            dest_port: notify_port,
            bytes: msg,
            ool_segments: Vec::new(),
            auxiliary: Vec::new(),
            sender_pid: 0,
            sender_uid: 0,
            sender_tid: 0,
        }) {
            notifier.workqueue.machport_message_arrived(notify_port);
            notifier.workqueue.dispatch_manager_message_arrived();
            notifier.xpc.notify();
        }
    }

    /// Unregister a virtual `Process` on exit/drop, returning any ports armed
    /// with `MACH_NOTIFY_PORT_DESTROYED` (69) back to their notifier (e.g.
    /// `launchd`), removing remaining services, firing `MACH_NOTIFY_DEAD_NAME`
    /// (72) on peer send rights, and releasing cross-process bindings.
    pub fn unregister_process(&self, pid: u32) {
        self.native_notifyd.unregister_pid(pid);
        crate::iosurface::table().cleanup_process(pid, None);
        crate::darwin::iokit_sim::cleanup_process(pid);
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let dying_proc_ptr = state.processes.remove(&pid).unwrap_or(0);
        if let Some(tport_gid) = state.task_ports_by_pid.remove(&pid) {
            state.task_pids_by_port.remove(&tport_gid);
        }
        let owned_ids: Vec<GlobalPortId> = state
            .ports
            .iter()
            .filter_map(|(id, obj)| (obj.owner_pid == pid).then_some(*id))
            .collect();

        let mut destroyed_ids: Vec<GlobalPortId> = Vec::new();
        let mut pd_notifications: Vec<(usize, u32, u32)> = Vec::new();
        let mut rescued_wakes: Vec<(usize, u32)> = Vec::new();

        for id in owned_ids {
            let rescue_target = state.ports.get(&id).and_then(|obj| {
                let notify_gid = obj.port_destroyed_notify?;
                if notify_gid == id {
                    return None;
                }
                let notify_obj = state.ports.get(&notify_gid)?;
                if notify_obj.owner_pid == 0
                    || notify_obj.owner_pid == pid
                    || notify_obj.owner_port == 0
                {
                    return None;
                }
                let &notifier_addr = state.processes.get(&notify_obj.owner_pid)?;
                (notifier_addr != 0).then_some((
                    notify_obj.owner_pid,
                    notify_obj.owner_port,
                    notifier_addr,
                    obj.owner_port,
                ))
            });

            if let Some((notifier_pid, notify_port, notifier_addr, old_port)) = rescue_target {
                let notifier = unsafe { &*(notifier_addr as *const Process) };
                if let Some(obj) = state.ports.get_mut(&id) {
                    obj.port_destroyed_notify = None;
                }
                if let Some(new_recv) =
                    Self::allocate_or_upgrade_receive_locked(&mut state, id, notifier)
                {
                    state.bindings.remove(&(pid, old_port));
                    if let Some(obj) = state.ports.get_mut(&id) {
                        obj.owner_pid = notifier_pid;
                        obj.owner_port = new_recv;
                        obj.send_holders.retain(|&(p, _)| p != pid);
                    }
                    if dying_proc_ptr != 0 {
                        let dying_proc = unsafe { &*(dying_proc_ptr as *const Process) };
                        let drained = dying_proc.vpm_inbox.drain_for_port(old_port);
                        let had_queued = !drained.is_empty();
                        for mut queued in drained {
                            self.retranslate_queued_message_locked(
                                &mut state,
                                dying_proc,
                                notifier,
                                &mut queued,
                                new_recv,
                            );
                            let _ = notifier.vpm_inbox.push(queued);
                        }
                        if had_queued {
                            rescued_wakes.push((notifier_addr, new_recv));
                        }
                    }
                    pd_notifications.push((notifier_addr, notify_port, new_recv));
                    continue;
                }
            }
            destroyed_ids.push(id);
        }

        let destroyed_set: HashSet<GlobalPortId> = destroyed_ids.iter().copied().collect();
        state.services.retain(|_, id| !destroyed_set.contains(id));
        state
            .host_special_ports
            .retain(|_, id| !destroyed_set.contains(id));
        for id in &destroyed_ids {
            state.pending_lookups.remove(id);
            state.port_lookup_names.remove(id);
        }
        state.process_roles.remove(&pid);
        if state.system_status_pid == pid {
            state.system_status_pid = 0;
        }
        if state.springboard_pid == pid {
            state.springboard_pid = 0;
        }
        if state.posterboard_pid == pid {
            state.posterboard_pid = 0;
        }
        state.last_reply_context.retain(|&(p, _), ctx| {
            p != pid && ctx.dest_pid != pid && !destroyed_set.contains(&ctx.dest_global_id)
        });

        // Also collect any unused cross-process SEND_ONCE rights held by `pid` so
        // waiting callers receive `MACH_NOTIFY_SEND_ONCE` (71) instead of hanging.
        let mut send_once_notifications: Vec<(usize, u32)> = Vec::new();
        for (&(holder_pid, _), binding) in &state.bindings {
            if holder_pid == pid
                && binding.is_send_once
                && !destroyed_set.contains(&binding.global_id)
            {
                if let Some(obj) = state.ports.get(&binding.global_id) {
                    if obj.owner_pid != 0 && obj.owner_pid != pid && obj.owner_port != 0 {
                        if let Some(&owner_addr) = state.processes.get(&obj.owner_pid) {
                            if owner_addr != 0 {
                                send_once_notifications.push((owner_addr, obj.owner_port));
                            }
                        }
                    }
                }
            }
        }

        // Notify live peers holding send rights to any truly destroyed port owned by `pid`
        // (`MACH_NOTIFY_DEAD_NAME = 72` for `launchd` / `runningboardd` / `libxpc` / `backboardd`!).
        let mut dead_notifications: Vec<(usize, u32, u32)> = Vec::new();
        for id in &destroyed_ids {
            if let Some(obj) = state.ports.remove(id) {
                for (holder_pid, holder_port) in obj.send_holders {
                    if holder_pid != pid {
                        if let Some(&proc_addr) = state.processes.get(&holder_pid) {
                            if proc_addr != 0 {
                                dead_notifications.push((proc_addr, holder_port, pid));
                            }
                        }
                    }
                }
            }
        }
        for (notifier_addr, notify_port, new_recv) in pd_notifications {
            static PORT_DESTROYED_LOG_COUNT: std::sync::atomic::AtomicU32 =
                std::sync::atomic::AtomicU32::new(0);
            if notifier_addr != 0 && PORT_DESTROYED_LOG_COUNT.fetch_add(1, Ordering::Relaxed) < 16 {
                let notifier = unsafe { &*(notifier_addr as *const Process) };
                crate::darwin::xpc::console_line(
                    notifier,
                    format_args!(
                        "SimPortDestroyed: dead_pid={pid} -> notifier={} notify_port=0x{notify_port:x} recv_port=0x{new_recv:x}",
                        notifier.pid
                    ),
                );
            }
            Self::enqueue_port_destroyed_notification(notifier_addr, notify_port, new_recv);
        }
        for (notifier_addr, new_recv) in rescued_wakes {
            let notifier = unsafe { &*(notifier_addr as *const Process) };
            notifier.workqueue.machport_message_arrived(new_recv);
            notifier.workqueue.dispatch_manager_message_arrived();
            notifier.xpc.notify();
        }
        for (proc_addr, dead_port, dead_pid) in dead_notifications {
            let holder = unsafe { &*(proc_addr as *const Process) };
            if let Some(notify_port) = holder.ports.mark_remote_dead(dead_port) {
                let mut msg = vec![0u8; 36];
                // mach_dead_name_notification_t: local bits=0x1200 (SEND_ONCE<<8), size=36, local=notify_port, id=72
                write_u32(&mut msg, 0, 0x1200);
                write_u32(&mut msg, 4, 36);
                write_u32(&mut msg, 8, 0);
                write_u32(&mut msg, 12, notify_port);
                write_u32(&mut msg, 16, 0);
                write_u32(&mut msg, 20, 72);
                msg[24..32].copy_from_slice(&[0, 0, 0, 0, 1, 0, 0, 0]); // NDR
                write_u32(&mut msg, 32, dead_port);
                let _ = holder.vpm_inbox.push(DeliveredMessage {
                    dest_port: notify_port,
                    bytes: msg,
                    ool_segments: Vec::new(),
                    auxiliary: Vec::new(),
                    sender_pid: dead_pid,
                    sender_uid: 0,
                    sender_tid: 0,
                });
                holder.workqueue.machport_message_arrived(notify_port);
                holder.workqueue.dispatch_manager_message_arrived();
                holder.xpc.notify();
            }
        }
        for (owner_addr, owner_port) in send_once_notifications {
            Self::enqueue_send_once_notification(owner_addr, owner_port);
        }

        state.bindings.retain(|(p, _), binding| {
            *p != pid && !destroyed_set.contains(&binding.global_id)
        });
        for obj in state.ports.values_mut() {
            obj.send_holders.retain(|(p, _)| *p != pid);
        }
        let orphan_kobjects: Vec<GlobalPortId> = state
            .ports
            .iter()
            .filter_map(|(id, obj)| {
                (obj.owner_pid == 0 && obj.send_holders.is_empty()).then_some(*id)
            })
            .collect();
        let mut released_surfaces: Vec<u32> = Vec::new();
        for id in orphan_kobjects {
            state.ports.remove(&id);
            state.fileports.remove(&id);
            state.memory_entries.remove(&id);
            state.parked_ports.remove(&id);
            state.native_port_kinds.remove(&id);
            state.parked_services.retain(|_, v| *v != id);
            if let Some(surf_id) = state.iosurface_ports.remove(&id) {
                released_surfaces.push(surf_id);
            }
            if let Some(sem) = state.semaphores.remove(&id) {
                sem.destroy();
            }
        }
        drop(state);
        for surf_id in released_surfaces {
            crate::iosurface::table().release_global(surf_id);
        }
        self.service_ready.notify_all();
    }

    fn enqueue_send_once_notification(owner_addr: usize, owner_port: u32) {
        if owner_addr == 0 || owner_port == 0 {
            return;
        }
        let owner = unsafe { &*(owner_addr as *const Process) };
        if !owner.ports.has_receive(owner_port) {
            return;
        }
        let mut msg = vec![0u8; 24];
        // mach_send_once_notification_t: bare 24-byte header, local bits=0x1200 (MOVE_SEND_ONCE<<8), local=owner_port, id=71
        write_u32(&mut msg, 0, 0x1200);
        write_u32(&mut msg, 4, 24);
        write_u32(&mut msg, 8, 0);
        write_u32(&mut msg, 12, owner_port);
        write_u32(&mut msg, 16, 0);
        write_u32(&mut msg, 20, 71);
        if owner.vpm_inbox.push(DeliveredMessage {
            dest_port: owner_port,
            bytes: msg,
            ool_segments: Vec::new(),
            auxiliary: Vec::new(),
            sender_pid: 0,
            sender_uid: 0,
            sender_tid: 0,
        }) {
            owner.workqueue.machport_message_arrived(owner_port);
            owner.xpc.notify();
        }
    }

    /// Clean up stale `MachHub` send/binding entries when a process releases its
    /// last right on `port` so recycled `PortTable` names never collide with old
    /// `iokit_sim` or XPC bindings.
    pub fn unbind_deallocated_port(&self, pid: u32, port: u32) {
        if port == 0 || port == u32::MAX {
            return;
        }
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(binding) = state.bindings.get(&(pid, port)).copied() else {
            return;
        };
        let mut notify_target = None;
        if let Some(obj) = state.ports.get_mut(&binding.global_id) {
            if obj.owner_pid == pid && obj.owner_port == port {
                return;
            }
            obj.send_holders.retain(|&(p, n)| !(p == pid && n == port));
            if binding.is_send_once && obj.owner_pid != 0 && obj.owner_port != 0 {
                notify_target = Some((obj.owner_pid, obj.owner_port));
            }
        }
        state.bindings.remove(&(pid, port));
        if let Some((owner_pid, owner_port)) = notify_target {
            if let Some(&owner_addr) = state.processes.get(&owner_pid) {
                if owner_addr != 0 {
                    Self::enqueue_send_once_notification(owner_addr, owner_port);
                }
            }
        }
    }

    /// Release an unused cross-process `SEND_ONCE` right `(process.pid, name)` and
    /// deliver `MACH_NOTIFY_SEND_ONCE` (71) to the peer receive owner.
    pub fn drop_external_send_once(&self, process: &Process, name: u32) -> Option<u32> {
        if name == 0 || name == u32::MAX {
            return None;
        }
        {
            let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let binding = state.bindings.get(&(process.pid, name)).copied()?;
            if !binding.is_send_once {
                return None;
            }
            state.bindings.remove(&(process.pid, name));
            let mut owner_target = None;
            if let Some(obj) = state.ports.get_mut(&binding.global_id) {
                obj.send_holders
                    .retain(|&(p, n)| !(p == process.pid && n == name));
                if obj.owner_pid != 0 && obj.owner_port != 0 {
                    owner_target = Some((obj.owner_pid, obj.owner_port));
                }
            }
            if let Some((owner_pid, owner_port)) = owner_target {
                if let Some(&owner_addr) = state.processes.get(&owner_pid) {
                    if owner_addr != 0 {
                        Self::enqueue_send_once_notification(owner_addr, owner_port);
                    }
                }
            }
        }
        let _ = process.ports.deallocate(name);
        Some(0)
    }

    /// Handle teardown of a single receive port `(pid, port)` (`mach_port_destruct` /
    /// `mach_port_destroy` / `mach_port_mod_refs(MACH_PORT_RIGHT_RECEIVE, -1)`).
    ///
    /// If `MACH_NOTIFY_PORT_DESTROYED` (69) is armed on this port pointing to a live
    /// notifier, rescues the port by transferring its receive right to the notifier
    /// (preserving `GlobalPortId`, service bindings, queued messages, and all client
    /// send rights) and returns `true`. Otherwise destroys the port, fires
    /// `MACH_NOTIFY_DEAD_NAME` (72) and `MACH_NOTIFY_SEND_ONCE` (71), and returns
    /// `false`.
    pub fn notify_receive_port_destroyed(
        &self,
        pid: u32,
        port: u32,
        keep_caller_send: bool,
    ) -> bool {
        if port == 0 || port == u32::MAX {
            return false;
        }
        let mut dead_notifications: Vec<(usize, u32, u32)> = Vec::new();
        let mut send_once_notifications: Vec<(usize, u32)> = Vec::new();
        {
            let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let Some(binding) = state.bindings.get(&(pid, port)).copied() else {
                return false;
            };
            let is_owner = state
                .ports
                .get(&binding.global_id)
                .is_some_and(|obj| obj.owner_pid == pid && obj.owner_port == port);
            if !is_owner {
                return false;
            }
            let owner_proc_ptr = state.processes.get(&pid).copied().unwrap_or(0);
            let gid = binding.global_id;

            let rescue_target = state.ports.get(&gid).and_then(|obj| {
                let notify_gid = obj.port_destroyed_notify?;
                if notify_gid == gid {
                    return None;
                }
                let notify_obj = state.ports.get(&notify_gid)?;
                if notify_obj.owner_pid == 0 || notify_obj.owner_port == 0 {
                    return None;
                }
                let &notifier_addr = state.processes.get(&notify_obj.owner_pid)?;
                (notifier_addr != 0).then_some((
                    notify_obj.owner_pid,
                    notify_obj.owner_port,
                    notifier_addr,
                ))
            });

            if let Some((notifier_pid, notify_port, notifier_addr)) = rescue_target {
                let notifier = unsafe { &*(notifier_addr as *const Process) };
                if let Some(obj) = state.ports.get_mut(&gid) {
                    obj.port_destroyed_notify = None;
                }
                if let Some(new_recv) =
                    Self::allocate_or_upgrade_receive_locked(&mut state, gid, notifier)
                {
                    if !keep_caller_send {
                        state.bindings.remove(&(pid, port));
                    }
                    if let Some(obj) = state.ports.get_mut(&gid) {
                        obj.owner_pid = notifier_pid;
                        obj.owner_port = new_recv;
                        if keep_caller_send
                            && notifier_pid != pid
                            && !obj.send_holders.contains(&(pid, port))
                        {
                            obj.send_holders.push((pid, port));
                        }
                    }
                    let mut had_queued = false;
                    if owner_proc_ptr != 0 {
                        let owner_proc = unsafe { &*(owner_proc_ptr as *const Process) };
                        let drained = owner_proc.vpm_inbox.drain_for_port(port);
                        had_queued = !drained.is_empty();
                        for mut queued in drained {
                            if notifier_pid == pid {
                                queued.dest_port = new_recv;
                            } else {
                                self.retranslate_queued_message_locked(
                                    &mut state,
                                    owner_proc,
                                    notifier,
                                    &mut queued,
                                    new_recv,
                                );
                            }
                            let _ = notifier.vpm_inbox.push(queued);
                        }
                    }
                    Self::enqueue_port_destroyed_notification(
                        notifier_addr,
                        notify_port,
                        new_recv,
                    );
                    if had_queued {
                        notifier.workqueue.machport_message_arrived(new_recv);
                        notifier.workqueue.dispatch_manager_message_arrived();
                        notifier.xpc.notify();
                    }
                    return true;
                }
            }

            state.bindings.remove(&(pid, port));
            state.services.retain(|_, id| *id != gid);
            state.host_special_ports.retain(|_, id| *id != gid);
            if let Some(obj) = state.ports.remove(&gid) {
                for (holder_pid, holder_port) in obj.send_holders {
                    if holder_pid != pid {
                        if let Some(&proc_addr) = state.processes.get(&holder_pid) {
                            if proc_addr != 0 {
                                dead_notifications.push((proc_addr, holder_port, pid));
                            }
                        }
                    }
                    state.bindings.remove(&(holder_pid, holder_port));
                }
            }
            if owner_proc_ptr != 0 {
                let owner_proc = unsafe { &*(owner_proc_ptr as *const Process) };
                for queued in owner_proc.vpm_inbox.drain_for_port(port) {
                    if queued.bytes.len() >= 24 {
                        let qbits = read_u32(&queued.bytes, 0);
                        let rdisp = qbits & 0x1f;
                        let rport = read_u32(&queued.bytes, 8);
                        if rdisp == MACH_MSG_TYPE_MOVE_SEND_ONCE && rport != 0 {
                            if let Some(rb) = state.bindings.remove(&(pid, rport)) {
                                let mut notify_owner = None;
                                if let Some(ro) = state.ports.get_mut(&rb.global_id) {
                                    ro.send_holders.retain(|&(p, n)| !(p == pid && n == rport));
                                    if ro.owner_pid != 0 && ro.owner_port != 0 {
                                        notify_owner = Some((ro.owner_pid, ro.owner_port));
                                    }
                                }
                                if let Some((opid, oport)) = notify_owner {
                                    if let Some(&oaddr) = state.processes.get(&opid) {
                                        if oaddr != 0 {
                                            send_once_notifications.push((oaddr, oport));
                                        }
                                    }
                                }
                            }
                            let _ = owner_proc.ports.deallocate(rport);
                        }
                    }
                }
            }
            for (proc_addr, dead_port, dead_pid) in dead_notifications {
                let holder = unsafe { &*(proc_addr as *const Process) };
                if let Some(notify_port) = holder.ports.mark_remote_dead(dead_port) {
                    let mut msg = vec![0u8; 36];
                    write_u32(&mut msg, 0, 0x1200);
                    write_u32(&mut msg, 4, 36);
                    write_u32(&mut msg, 8, 0);
                    write_u32(&mut msg, 12, notify_port);
                    write_u32(&mut msg, 16, 0);
                    write_u32(&mut msg, 20, 72);
                    msg[24..32].copy_from_slice(&[0, 0, 0, 0, 1, 0, 0, 0]);
                    write_u32(&mut msg, 32, dead_port);
                    let _ = holder.vpm_inbox.push(DeliveredMessage {
                        dest_port: notify_port,
                        bytes: msg,
                        ool_segments: Vec::new(),
                        auxiliary: Vec::new(),
                        sender_pid: dead_pid,
                        sender_uid: 0,
                        sender_tid: 0,
                    });
                    holder.workqueue.machport_message_arrived(notify_port);
                    holder.workqueue.dispatch_manager_message_arrived();
                    holder.xpc.notify();
                }
            }
            for (owner_addr, owner_port) in send_once_notifications {
                Self::enqueue_send_once_notification(owner_addr, owner_port);
            }
        }
        false
    }

    pub fn set_on_demand_spawner(&self, spawner: Option<OnDemandSpawner>) {
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.spawner = spawner;
    }

    pub fn set_exec_spawner(&self, spawner: Option<OnDemandExecSpawner>) {
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.exec_spawner = spawner;
    }

    pub fn spawn_executable(&self, path: &str) -> Option<u32> {
        let spawner = {
            let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            state.exec_spawner.clone()?
        };
        let handle = spawner(path);
        (handle != 0).then_some(handle as u32)
    }

    pub fn is_process_live(&self, pid: u32) -> bool {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.processes.contains_key(&pid)
    }

    /// Export a Mach send or receive right from `owner` (`PSPA_SPECIAL` /
    /// `PSPA_REGISTERED_PORTS` / inherited `bootstrap_port`) as a `GlobalPortId`
    /// that can be imported into the spawned/execed child `Process`.
    pub fn export_port_for_spawn(&self, owner: &Process, local_port: u32) -> Option<GlobalPortId> {
        if local_port == 0 {
            return None;
        }
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state
            .processes
            .entry(owner.pid)
            .or_insert(owner as *const Process as usize);
        self.ensure_global_port_locked(&mut state, owner, local_port).ok()
    }

    /// Import a `GlobalPortId` exported during `posix_spawn` into `child` as a
    /// local Mach send right.
    pub fn import_port_from_spawn(&self, child: &Process, global_id: GlobalPortId) -> Option<u32> {
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state
            .processes
            .insert(child.pid, child as *const Process as usize);
        let HubState {
            ref mut ports,
            ref mut bindings,
            ..
        } = *state;
        let obj = ports.get_mut(&global_id)?;
        if obj.owner_pid == child.pid && child.ports.has_receive(obj.owner_port) {
            let p = obj.owner_port;
            child.ports.acquire_send(p);
            return Some(p);
        }
        if let Some(&(_, existing)) = obj.send_holders.iter().find(|&&(p, n)| {
            p == child.pid
                && bindings
                    .get(&(p, n))
                    .is_some_and(|b| b.global_id == global_id && !b.is_send_once)
                && child.ports.has_send(n)
        }) {
            child.ports.acquire_send(existing);
            return Some(existing);
        }
        let new_send = child.ports.construct_send()?;
        obj.send_holders.push((child.pid, new_send));
        bindings.insert(
            (child.pid, new_send),
            PortBinding {
                global_id,
                is_send_once: false,
            },
        );
        Some(new_send)
    }

    /// Rebind `pid` to a freshly constructed `Process` across `POSIX_SPAWN_SETEXEC`
    /// (`xpcproxy` -> target daemon/app), clearing stale pre-exec port-name bindings
    /// from `xpcproxy` while preserving `pid` in `MachHub`.
    ///
    /// # Safety
    /// `new_process` must be null or point to a valid, pinned `Process` whose lifetime
    /// exceeds its registration until `unregister_process` or `detach_process_for_exec`.
    pub unsafe fn rebind_process_after_exec(&self, new_process: *const Process) {
        if new_process.is_null() {
            return;
        }
        let pid = (*new_process).pid;
        crate::iosurface::table().cleanup_process(pid, None);
        crate::darwin::iokit_sim::cleanup_process(pid);
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.bindings.retain(|(p, _), _| *p != pid);
        for obj in state.ports.values_mut() {
            obj.send_holders.retain(|(p, _)| *p != pid);
        }
        state.processes.insert(pid, new_process as usize);
    }

    /// Register or create a `mach_make_memory_entry_64` shared memory object in `MachHub`
    /// backed by an anonymous shared FD (when `process.map_file.is_some()` or `MAP_MEM_NAMED_CREATE`),
    /// returning `(entry_port, rounded_size)`.
    pub fn create_memory_entry_full(
        &self,
        process: &Process,
        req_size: u64,
        req_offset: u64,
        permission: u32,
        parent_port: u32,
    ) -> Option<(u32, u64)> {
        if req_size == 0 || req_size > (1u64 << 31) {
            return None;
        }
        let rounded_size = (req_size.checked_add(0x3fff)?) & !0x3fff;

        // Sub-range of an existing parent memory entry
        if parent_port != 0 {
            let parent_info = self.lookup_memory_entry_info(process.pid, parent_port)?;
            let dup_fd = if parent_info.fd >= 0 {
                #[cfg(unix)]
                unsafe {
                    extern "C" {
                        fn dup(fd: i32) -> i32;
                    }
                    dup(parent_info.fd)
                }
                #[cfg(not(unix))]
                {
                    -1
                }
            } else {
                -1
            };
            let port = process.ports.construct_send()?;
            let global_id = self.alloc_global_id();
            let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            state
                .processes
                .entry(process.pid)
                .or_insert(process as *const Process as usize);
            state.ports.insert(
                global_id,
                PortObject {
                    owner_pid: 0,
                    owner_port: 0,
                    send_holders: vec![(process.pid, port)],
                    port_destroyed_notify: None,
                },
            );
            state.bindings.insert(
                (process.pid, port),
                PortBinding {
                    global_id,
                    is_send_once: false,
                },
            );
            state.memory_entries.insert(
                global_id,
                MemoryEntry {
                    fd: dup_fd,
                    owns_fd: dup_fd >= 0,
                    src_addr: if parent_info.src_addr != 0 {
                        parent_info.src_addr.saturating_add(req_offset)
                    } else {
                        0
                    },
                    size: rounded_size,
                    base_offset: parent_info.base_offset.saturating_add(req_offset),
                    immutable: parent_info.immutable,
                },
            );
            return Some((port, rounded_size));
        }

        const MAX_MEMORY_ENTRY_BYTES: u64 = 256 * 1024 * 1024;
        let named_create = (permission & 0x02_0000) != 0; // MAP_MEM_NAMED_CREATE
        let want_copy = (permission & 0x20_0000) != 0; // MAP_MEM_VM_COPY
        let page_offset = if named_create { 0 } else { req_offset & 0x3fff };
        let aligned_addr = if named_create { 0 } else { req_offset & !0x3fff };
        let alloc_len = req_size
            .checked_add(page_offset)
            .and_then(|v| v.checked_add(0x3fff))
            .map(|v| v & !0x3fff)?;
        if alloc_len == 0 || alloc_len > MAX_MEMORY_ENTRY_BYTES {
            return None;
        }

        // Allocate shared backing FD whenever either `MAP_MEM_NAMED_CREATE` is requested
        // or `process` uses real host VM mappings (`process.map_file.is_some()`).
        let use_shared_fd = named_create || process.map_file.is_some();
        let mut backing_fd = -1i32;
        if use_shared_fd {
            if let Some(fd) = crate::iosurface::create_shared_fd(alloc_len) {
                if !named_create
                    && aligned_addr >= 0x4000
                    && aligned_addr.checked_add(alloc_len).is_some()
                {
                    #[cfg(unix)]
                    unsafe {
                        let mut all_pages_valid = false;
                        if let Some(tmp) =
                            crate::iosurface::host_mmap_shared_rw(fd, alloc_len as usize)
                        {
                            if let Some(read_cb) = process.copy_in {
                                // Validate and copy every page in `alloc_len` so host
                                // `MAP_FIXED` can never clobber unmapped/OOB host memory.
                                all_pages_valid = true;
                                let mut off = 0u64;
                                while off < alloc_len {
                                    let rc = read_cb(
                                        process.host_context,
                                        aligned_addr + off,
                                        tmp.add(off as usize),
                                        0x4000,
                                    );
                                    if rc != 0 {
                                        all_pages_valid = false;
                                    }
                                    off += 0x4000;
                                }
                            }
                            extern "C" {
                                fn munmap(addr: *mut std::ffi::c_void, len: usize) -> i32;
                                fn mmap(
                                    addr: *mut std::ffi::c_void,
                                    len: usize,
                                    prot: i32,
                                    flags: i32,
                                    fd: i32,
                                    off: i64,
                                ) -> *mut std::ffi::c_void;
                            }
                            let _ = munmap(tmp.cast(), alloc_len as usize);

                            // For live shared entries (`CA::Render::Shmem` / `VM_SHARE`),
                            // remap the creator's own pages `MAP_SHARED | MAP_FIXED` onto `fd`
                            // ONLY when every page in `aligned_addr..aligned_addr + alloc_len`
                            // was validated as readable guest memory.
                            if !want_copy && all_pages_valid && process.map_file.is_some() {
                                const PROT_RW: i32 = 0x1 | 0x2;
                                const MAP_SHARED_FIXED: i32 = 0x01 | 0x10;
                                let mapped = mmap(
                                    aligned_addr as *mut std::ffi::c_void,
                                    alloc_len as usize,
                                    PROT_RW,
                                    MAP_SHARED_FIXED,
                                    fd,
                                    0,
                                );
                                if mapped.is_null() || (mapped as isize) == -1 {
                                    crate::darwin::xpc::console_line(
                                        process,
                                        format_args!(
                                            "MachHub: MAP_FIXED failed at {aligned_addr:#x} len={alloc_len:#x}"
                                        ),
                                    );
                                }
                            }
                        }
                    }
                }
                backing_fd = fd;
            }
        }

        let port = match process.ports.construct_send() {
            Some(p) => p,
            None => {
                #[cfg(unix)]
                if backing_fd >= 0 {
                    unsafe {
                        host_close_fd(backing_fd);
                    }
                }
                return None;
            }
        };
        let global_id = self.alloc_global_id();
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state
            .processes
            .entry(process.pid)
            .or_insert(process as *const Process as usize);
        state.ports.insert(
            global_id,
            PortObject {
                owner_pid: 0,
                owner_port: 0,
                send_holders: vec![(process.pid, port)],
                port_destroyed_notify: None,
            },
        );
        state.bindings.insert(
            (process.pid, port),
            PortBinding {
                global_id,
                is_send_once: false,
            },
        );
        state.memory_entries.insert(
            global_id,
            MemoryEntry {
                fd: backing_fd,
                owns_fd: backing_fd >= 0,
                src_addr: if named_create { 0 } else { req_offset },
                size: rounded_size,
                base_offset: page_offset,
                immutable: !named_create && want_copy,
            },
        );
        Some((port, rounded_size))
    }

    /// Backwards-compatible helper used by unit tests.
    pub fn register_memory_entry(&self, process: &Process, addr: u64, size: u64) -> Option<u32> {
        let perm = if addr == 0 { 0x02_0003 } else { 0x3 };
        self.create_memory_entry_full(process, size, addr, perm, 0)
            .map(|(port, _)| port)
    }

    /// Look up `(source_addr, size)` for a Mach memory entry port in `pid`.
    pub fn lookup_memory_entry(&self, pid: u32, port: u32) -> Option<(u64, u64)> {
        let info = self.lookup_memory_entry_info(pid, port)?;
        Some((info.src_addr, info.size))
    }

    pub fn lookup_memory_entry_info(&self, pid: u32, port: u32) -> Option<MemoryEntryInfo> {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let binding = state.bindings.get(&(pid, port))?;
        let e = state.memory_entries.get(&binding.global_id)?;
        Some(MemoryEntryInfo {
            fd: e.fd,
            src_addr: e.src_addr,
            size: e.size,
            base_offset: e.base_offset,
            immutable: e.immutable,
        })
    }

    /// Register a cross-process `IOSurface` Mach port (`IOSurfaceCreateMachPort`).
    pub fn register_iosurface_port(&self, process: &Process, surface_id: u32) -> Option<u32> {
        let port = process.ports.construct_send()?;
        let global_id = self.alloc_global_id();
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state
            .processes
            .entry(process.pid)
            .or_insert(process as *const Process as usize);
        state.ports.insert(
            global_id,
            PortObject {
                owner_pid: 0,
                owner_port: 0,
                send_holders: vec![(process.pid, port)],
                port_destroyed_notify: None,
            },
        );
        state.bindings.insert(
            (process.pid, port),
            PortBinding {
                global_id,
                is_send_once: false,
            },
        );
        state.iosurface_ports.insert(global_id, surface_id);
        Some(port)
    }

    /// Look up `surface_id` from a Mach port in `pid` (`IOSurfaceLookupFromMachPort`).
    pub fn lookup_iosurface_port(&self, pid: u32, port: u32) -> Option<u32> {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let binding = state.bindings.get(&(pid, port))?;
        state.iosurface_ports.get(&binding.global_id).copied()
    }

    /// Register a cross-process Mach semaphore (`semaphore_create`) on an existing send port.
    /// Returns `None` for standalone single-process test fixtures not registered in VPM `MachHub`.
    pub fn register_semaphore(
        &self,
        process: &Process,
        port: u32,
        initial_count: u32,
    ) -> Option<Arc<SharedSemaphore>> {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if !state.processes.contains_key(&process.pid) {
            return None;
        }
        drop(state);
        let sem = Arc::new(SharedSemaphore::new(initial_count));
        let global_id = self.alloc_global_id();
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.ports.insert(
            global_id,
            PortObject {
                owner_pid: 0,
                owner_port: 0,
                send_holders: vec![(process.pid, port)],
                port_destroyed_notify: None,
            },
        );
        state.bindings.insert(
            (process.pid, port),
            PortBinding {
                global_id,
                is_send_once: false,
            },
        );
        state.semaphores.insert(global_id, Arc::clone(&sem));
        Some(sem)
    }

    /// Look up a cross-process Mach semaphore by `(pid, port)`.
    pub fn lookup_semaphore(&self, pid: u32, port: u32) -> Option<Arc<SharedSemaphore>> {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let binding = state.bindings.get(&(pid, port))?;
        state.semaphores.get(&binding.global_id).cloned()
    }

    /// Destroy a cross-process Mach semaphore (wakes all waiters with `KERN_TERMINATED` / 42).
    pub fn destroy_semaphore(&self, pid: u32, port: u32) {
        let sem = {
            let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let gid = state.bindings.get(&(pid, port)).map(|b| b.global_id);
            gid.and_then(|id| state.semaphores.remove(&id))
        };
        if let Some(sem) = sem {
            sem.destroy();
        }
    }

    /// Obtain a send right in `caller` naming `target_pid`'s task (`task_for_pid` / `task_name_for_pid`).
    /// When `target_pid` exits, `unregister_process(target_pid)` fires `MACH_NOTIFY_DEAD_NAME` on it!
    pub fn task_port_for_pid(&self, caller: &Process, target_pid: u32) -> Option<u32> {
        if caller.pid == target_pid {
            caller.ports.acquire_send(0x103);
            return Some(0x103);
        }
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let target_alive = state.processes.contains_key(&target_pid)
            || crate::darwin::vpm_proc::snapshot_pid(target_pid).is_some_and(|e| !e.exited);
        if !target_alive {
            return None;
        }
        state
            .processes
            .entry(caller.pid)
            .or_insert(caller as *const Process as usize);
        let global_id = if let Some(&gid) = state.task_ports_by_pid.get(&target_pid) {
            gid
        } else {
            let gid = self.alloc_global_id();
            state.ports.insert(
                gid,
                PortObject {
                    owner_pid: target_pid,
                    owner_port: 0x103, // IdentityPort::Task
                    send_holders: Vec::new(),
                    port_destroyed_notify: None,
                },
            );
            state.task_ports_by_pid.insert(target_pid, gid);
            state.task_pids_by_port.insert(gid, target_pid);
            gid
        };
        let HubState {
            ref mut ports,
            ref mut bindings,
            ..
        } = *state;
        let obj = ports.get_mut(&global_id)?;
        if let Some(&(_, existing)) = obj.send_holders.iter().find(|&&(p, n)| {
            p == caller.pid
                && bindings
                    .get(&(p, n))
                    .is_some_and(|b| b.global_id == global_id && !b.is_send_once)
                && caller.ports.has_send(n)
        }) {
            caller.ports.acquire_send(existing);
            return Some(existing);
        }
        let send_name = caller.ports.construct_send()?;
        obj.send_holders.push((caller.pid, send_name));
        bindings.insert(
            (caller.pid, send_name),
            PortBinding {
                global_id,
                is_send_once: false,
            },
        );
        Some(send_name)
    }

    /// Resolve `target_pid` from a remote task port in `caller_pid` (`pid_for_task` / `task_info`).
    pub fn pid_for_task_port(&self, caller_pid: u32, port: u32) -> Option<u32> {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let binding = state.bindings.get(&(caller_pid, port))?;
        state.task_pids_by_port.get(&binding.global_id).copied()
    }

    /// Store a global host special port (`host_set_special_port`).
    pub fn set_host_special_port(&self, caller: &Process, which: u32, local_port: u32) -> bool {
        if local_port == 0 {
            let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            state.host_special_ports.remove(&which);
            return true;
        }
        let Some(gid) = self.export_port_for_spawn(caller, local_port) else {
            return false;
        };
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.host_special_ports.insert(which, gid);
        true
    }

    /// Look up a global host special port (`host_get_special_port`) into `caller`.
    pub fn get_host_special_port(&self, caller: &Process, which: u32) -> Option<u32> {
        let gid = {
            let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            *state.host_special_ports.get(&which)?
        };
        self.import_port_from_spawn(caller, gid)
    }

    /// Register a Darwin fileport (`fileport_makeport`) backed by a duplicated
    /// host OS fd and return a send-right Mach port name in `process`.
    /// Ownership of `host_fd` transfers to `MachHub` (closed when all holders exit).
    pub fn register_fileport(
        &self,
        process: &Process,
        host_fd: i32,
        path: &[u8],
        kind: crate::vfs::DescriptorKind,
    ) -> Option<u32> {
        let port = process.ports.construct_send()?;
        let global_id = self.alloc_global_id();
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state
            .processes
            .entry(process.pid)
            .or_insert(process as *const Process as usize);
        state.ports.insert(
            global_id,
            PortObject {
                owner_pid: 0,
                owner_port: 0,
                send_holders: vec![(process.pid, port)],
                port_destroyed_notify: None,
            },
        );
        state.bindings.insert(
            (process.pid, port),
            PortBinding {
                global_id,
                is_send_once: false,
            },
        );
        state.fileports.insert(
            global_id,
            FileportEntry {
                host_fd,
                path: path.to_vec(),
                kind,
            },
        );
        Some(port)
    }

    /// Look up the host OS fd, guest path, and kind for a Darwin fileport
    /// (`fileport_makefd`) in `pid`.
    pub fn lookup_fileport(
        &self,
        pid: u32,
        port: u32,
    ) -> Option<(i32, Vec<u8>, crate::vfs::DescriptorKind)> {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let binding = state.bindings.get(&(pid, port))?;
        let entry = state.fileports.get(&binding.global_id)?;
        Some((entry.host_fd, entry.path.clone(), entry.kind))
    }

    /// Check in a Mach service on behalf of a virtual daemon process
    /// (`bootstrap_check_in` / `xpc_connection_create_mach_service(..., LISTENER)`).
    /// Returns the newly allocated receive right in `process`'s port space.
    pub fn check_in_service(&self, process: &Process, name: &str) -> Result<u32, u32> {
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        // Auto-register the calling process if not yet registered.
        state
            .processes
            .entry(process.pid)
            .or_insert(process as *const Process as usize);

        // If an earlier live owner already holds this service, reject duplicate check-in.
        if let Some(&existing_id) = state.services.get(name) {
            if let Some(obj) = state.ports.get(&existing_id) {
                if obj.owner_pid == process.pid {
                    return Ok(obj.owner_port);
                }
                if state.processes.contains_key(&obj.owner_pid) {
                    return Err(1103); // BOOTSTRAP_SERVICE_ACTIVE
                }
            }
        }

        let recv_port = process.ports.allocate_receive().ok_or(6u32)?;
        let global_id = self.alloc_global_id();
        state.ports.insert(
            global_id,
            PortObject {
                owner_pid: process.pid,
                owner_port: recv_port,
                send_holders: Vec::new(),
                port_destroyed_notify: None,
            },
        );
        state.bindings.insert(
            (process.pid, recv_port),
            PortBinding {
                global_id,
                is_send_once: false,
            },
        );
        state.services.insert(name.to_string(), global_id);
        state.activating.remove(name);
        state.failed_services.remove(name);
        self.service_ready.notify_all();
        Ok(recv_port)
    }

    /// Record that the on-demand daemon backing `name` exited before checking in
    /// so any waiter in `lookup_service` wakes up immediately and subsequent
    /// retries fail fast during the cooldown window.
    pub fn abort_service_activation(&self, name: &str) {
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.activating.remove(name);
        state.failed_services.insert(name.to_string(), Instant::now());
        self.service_ready.notify_all();
    }

    /// Returns true if a live virtual process has checked in `name`.
    pub fn has_service(&self, name: &str) -> bool {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state
            .services
            .get(name)
            .and_then(|id| state.ports.get(id))
            .is_some_and(|obj| state.processes.contains_key(&obj.owner_pid))
    }

    /// Look up a Mach service checked in by another virtual process
    /// (`bootstrap_look_up`). Grants a send right in `process`'s port space
    /// bound to the owning daemon's `GlobalPortId`.
    pub fn lookup_service(&self, process: &Process, name: &str) -> Option<u32> {
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state
            .processes
            .entry(process.pid)
            .or_insert(process as *const Process as usize);

        if let Some(port) = Self::grant_service_send_locked(&mut state, process, name) {
            return Some(port);
        }

        // Fail fast if this service's virtual daemon recently crashed or timed out.
        if state
            .failed_services
            .get(name)
            .is_some_and(|t| t.elapsed() < Duration::from_secs(60))
        {
            return None;
        }

        // If an on-demand daemon spawner is installed, trigger it once and wait
        // briefly for the virtual daemon to call `bootstrap_check_in`.
        // `xpc::send` releases `process.xpc.buffers` before invoking
        // `lookup_service`, so it is safe to release `guestGate` (`wait_leave`)
        // across the spawn and condvar wait.
        // CRITICAL: `_wait_guard` MUST be dropped ONLY AFTER `self.inner` lock
        // is dropped (never acquire `guestGate` while holding `MachHub::inner`,
        // which would AB-BA deadlock with sibling threads holding `guestGate`).
        struct WaitLeaveGuard<'a>(&'a Process, bool);
        impl Drop for WaitLeaveGuard<'_> {
            fn drop(&mut self) {
                if self.1 {
                    if let Some(enter) = self.0.wait_enter {
                        unsafe { enter() };
                    }
                }
            }
        }
        let spawner = state.spawner.clone()?;
        let should_spawn = state
            .activating
            .get(name)
            .is_none_or(|t| t.elapsed() > Duration::from_secs(3));
        if should_spawn {
            state.activating.insert(name.to_string(), Instant::now());
        }
        drop(state);

        let left_gate = if let Some(leave) = process.wait_leave {
            unsafe { leave() };
            true
        } else {
            false
        };
        let _wait_guard = WaitLeaveGuard(process, left_gate);

        // Inner block guarantees `inner_state` (MachHub::inner) is ALWAYS
        // dropped before `_wait_guard` calls `process.wait_enter()`!
        {
            let mut inner_state = if should_spawn {
                let started = spawner(name);
                let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                if !started {
                    s.activating.remove(name);
                    return None;
                }
                s
            } else {
                self.inner.lock().unwrap_or_else(|e| e.into_inner())
            };

            let timeout = if name.starts_with("com.harmonios.widgetkit.") {
                Duration::from_secs(20)
            } else {
                Duration::from_millis(3500)
            };
            let deadline = Instant::now() + timeout;
            loop {
                if let Some(port) = Self::grant_service_send_locked(&mut inner_state, process, name)
                {
                    drop(inner_state);
                    crate::darwin::xpc::console_line(
                        process,
                        format_args!(
                            "VPM MachHub lookup ready: pid={} service={} port=0x{:x}",
                            process.pid, name, port
                        ),
                    );
                    return Some(port);
                }
                if inner_state
                    .failed_services
                    .get(name)
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(60))
                {
                    return None;
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() || process.stopping.load(Ordering::Acquire) {
                    inner_state.activating.remove(name);
                    if remaining.is_zero() {
                        inner_state
                            .failed_services
                            .insert(name.to_string(), Instant::now());
                    }
                    return None;
                }
                let (guard, _) = self
                    .service_ready
                    .wait_timeout(inner_state, remaining.min(Duration::from_millis(50)))
                    .unwrap_or_else(|e| e.into_inner());
                inner_state = guard;
            }
        }
    }

    fn grant_global_send_locked(
        state: &mut HubState,
        process: &Process,
        global_id: GlobalPortId,
    ) -> Option<u32> {
        let is_parked = state.parked_ports.contains(&global_id);
        let obj = state.ports.get_mut(&global_id)?;
        if !is_parked && !state.processes.contains_key(&obj.owner_pid) {
            return None;
        }
        // If caller owns the receive right itself, acquire a send ref on its own port.
        if !is_parked && obj.owner_pid == process.pid {
            let local_port = obj.owner_port;
            process.ports.acquire_send(local_port);
            return Some(local_port);
        }
        // Reuse existing non-send-once send binding in caller if still valid.
        if let Some(&(_, existing_port)) = obj.send_holders.iter().find(|&&(p, local)| {
            p == process.pid
                && state
                    .bindings
                    .get(&(p, local))
                    .is_some_and(|b| b.global_id == global_id && !b.is_send_once)
                && process.ports.has_send(local)
        }) {
            process.ports.acquire_send(existing_port);
            return Some(existing_port);
        }
        let send_port = process.ports.construct_send()?;
        obj.send_holders.push((process.pid, send_port));
        state.bindings.insert(
            (process.pid, send_port),
            PortBinding {
                global_id,
                is_send_once: false,
            },
        );
        Some(send_port)
    }

    fn grant_service_send_locked(
        state: &mut HubState,
        process: &Process,
        name: &str,
    ) -> Option<u32> {
        let global_id = *state.services.get(name)?;
        Self::grant_global_send_locked(state, process, global_id)
    }

    fn cached_process_role_locked(state: &mut HubState, pid: u32) -> u8 {
        if pid <= 1 {
            return 0;
        }
        if let Some(&role) = state.process_roles.get(&pid) {
            return role;
        }
        let exe = crate::darwin::vpm_proc::executable_of(pid);
        if exe.is_empty() || exe.ends_with("/xpcproxy") {
            return 0;
        }
        let mut role = ROLE_CHECKED;
        if exe.ends_with("/systemstatusd") {
            role |= ROLE_SYSTEM_STATUS;
            state.system_status_pid = pid;
        } else if exe.ends_with("/SpringBoard") {
            role |= ROLE_SPRINGBOARD;
            state.springboard_pid = pid;
        } else if exe.ends_with("/PosterBoard") {
            role |= ROLE_POSTERBOARD;
            state.posterboard_pid = pid;
        } else if exe.ends_with("/securityd") {
            role |= ROLE_SECURITYD;
        } else if exe.ends_with("/mobileactivationd") {
            role |= ROLE_MOBILEACTIVATIOND;
        }
        state.process_roles.insert(pid, role);
        role
    }

    fn extract_xpc_payload(bytes: &[u8], complex: bool) -> Option<&[u8]> {
        if !complex {
            return bytes.get(24..);
        }
        let mut off = 28usize;
        let limit = bytes.len().min(28 + 16 * 16 + 16);
        while off + 4 <= limit {
            if read_u32(bytes, off) == crate::xpc::XPC_MAGIC {
                return bytes.get(off..);
            }
            off += 4;
        }
        None
    }

    fn extract_bootstrap_lookup_name(bytes: &[u8], complex: bool) -> Option<&str> {
        let payload = Self::extract_xpc_payload(bytes, complex)?;
        let root = crate::xpc::XpcDecoder::parse_root(payload)?;
        let routine = crate::xpc::XpcDecoder::dictionary_get(root, b"routine")
            .and_then(crate::xpc::XpcDecoder::integer);
        if matches!(routine, Some(206 | 805)) {
            return None;
        }
        let name = crate::xpc::XpcDecoder::dictionary_get(root, b"name")
            .and_then(crate::xpc::XpcDecoder::string)?
            .trim_end_matches('\0');
        if name.is_empty() {
            None
        } else {
            Some(name)
        }
    }

    fn is_foreground_requester_pid(pid: u32) -> bool {
        if pid <= 1 {
            return false;
        }
        let exe = crate::darwin::vpm_proc::executable_of(pid);
        if exe.is_empty() {
            return false;
        }
        exe.ends_with("/SpringBoard")
            || exe.ends_with("/backboardd")
            || exe.ends_with("/PosterBoard")
            || exe.contains("InputUI")
            || exe.contains("Spotlight.app/")
            || (exe.contains(".app/") && !exe.contains(".appex/"))
    }

    fn parked_bootstrap_lookup_service(
        bytes: &[u8],
        complex: bool,
    ) -> Option<(String, NativeServiceKind)> {
        let payload = Self::extract_xpc_payload(bytes, complex)?;
        let root = crate::xpc::XpcDecoder::parse_root(payload)?;
        let routine = crate::xpc::XpcDecoder::dictionary_get(root, b"routine")
            .and_then(crate::xpc::XpcDecoder::integer);
        if matches!(routine, Some(206 | 805)) {
            return None;
        }
        let name = crate::xpc::XpcDecoder::dictionary_get(root, b"name")
            .and_then(crate::xpc::XpcDecoder::string)?
            .trim_end_matches('\0');
        let tier1_enabled = NATIVE_TIER1_INTERCEPTION_ENABLED.load(Ordering::Acquire);
        match name {
            // `com.apple.system.notification_center` and `com.apple.timed.xpc`
            // are served in-process by slotless Rust engines (`NativeNotifydEngine`
            // and `NativeTimedEngine`), reclaiming 2 full 6.1 GiB VA slots and
            // eliminating cross-process MIG/XPC boot round-trips.
            // `com.apple.logd*` and `com.apple.cfprefsd.*` stay on the Apple
            // daemons by default (`tier1_enabled == false`) until Firehose/shmem
            // parity is complete.
            "com.apple.logd"
            | "com.apple.logd.events"
            | "com.apple.logd.admin"
            | "com.apple.logd.watchdog"
                if tier1_enabled =>
            {
                Some(("com.apple.logd".to_string(), NativeServiceKind::Logd))
            }
            "com.apple.system.notification_center" if tier1_enabled => Some((
                "com.apple.system.notification_center".to_string(),
                NativeServiceKind::Notifyd,
            )),
            "com.apple.cfprefsd.daemon"
            | "com.apple.cfprefsd.agent"
            | "com.apple.cfprefsd.daemon.system"
                if tier1_enabled =>
            {
                Some((
                    "com.apple.cfprefsd.daemon".to_string(),
                    NativeServiceKind::Cfprefsd,
                ))
            }
            "com.apple.timed.xpc" => {
                Some(("com.apple.timed.xpc".to_string(), NativeServiceKind::Timed))
            }
            "com.apple.DeviceAccess.xpc" => Some((
                "com.apple.DeviceAccess.xpc".to_string(),
                NativeServiceKind::Parked,
            )),
            // Disabled/absent hardware & telemetry services: park them so
            // `SpringBoard`, `powerd`, `backboardd`, `chronod`, `dasd`,
            // `profiled`, and `WeatherWidget` never enter
            // `BOOTSTRAP_UNKNOWN_SERVICE` / `SimAbsentStorm` 200ms sleep
            // cascades during boot or touch.
            "com.apple.sleepd.sleepserver"
            | "com.apple.biome.access.user"
            | "com.apple.biome.access.system"
            | "com.apple.pearld"
            | "com.apple.PerfPowerTelemetryClientRegistrationService"
            | "com.apple.manageddeviced"
            | "com.apple.replicatorservices"
            | "com.apple.locationd.synchronous"
            | "com.apple.NeighborhoodActivityConduitService"
            | "com.apple.geod"
            | "com.apple.kvsd"
            | "com.apple.spotlight.IndexAgent"
            | "com.apple.uiintelligencesupport.agent"
            | "com.apple.email.maild" => Some((
                name.to_string(),
                NativeServiceKind::Parked,
            )),
            _ if name.starts_with("com.apple.assistant.") => {
                Some((name.to_string(), NativeServiceKind::Parked))
            }
            _ if name.starts_with("com.apple.coremedia.") => {
                Some((name.to_string(), NativeServiceKind::FigXpc))
            }
            _ => None,
        }
    }

    fn consume_sender_send_once_locked(
        state: &mut HubState,
        sender: &Process,
        remote_port: u32,
        remote_binding: PortBinding,
        remote_disp: u32,
    ) {
        if !(remote_binding.is_send_once || remote_disp == MACH_MSG_TYPE_MOVE_SEND_ONCE) {
            return;
        }
        if sender.ports.send_once_target(remote_port).is_some() {
            state.bindings.remove(&(sender.pid, remote_port));
            if let Some(obj) = state.ports.get_mut(&remote_binding.global_id) {
                obj.send_holders
                    .retain(|&(p, n)| !(p == sender.pid && n == remote_port));
            }
            let _ = sender.ports.discard_send_once(remote_port);
        } else if sender.ports.has_receive(remote_port) && !remote_binding.is_send_once {
            let _ = sender.ports.consume_self_send_once(remote_port);
        } else {
            state.bindings.remove(&(sender.pid, remote_port));
            if let Some(obj) = state.ports.get_mut(&remote_binding.global_id) {
                obj.send_holders
                    .retain(|&(p, n)| !(p == sender.pid && n == remote_port));
            }
            let _ = sender.ports.deallocate(remote_port);
        }
    }

    fn dealloc_sender_ool(sender: &Process, sender_deallocs: &[(u64, u64)]) {
        if sender_deallocs.is_empty() {
            return;
        }
        if let Some(dealloc) = sender.vm_deallocate {
            for &(addr, sz) in sender_deallocs {
                unsafe {
                    dealloc(sender.host_context, addr, sz);
                }
            }
        }
    }

    fn queue_parked_xpc_reply(
        sender: &Process,
        reply_port: u32,
        reply_bytes: Vec<u8>,
        reply_sender_pid: u32,
    ) -> bool {
        let delivered = DeliveredMessage {
            dest_port: reply_port,
            bytes: reply_bytes,
            ool_segments: Vec::new(),
            auxiliary: Vec::new(),
            sender_pid: reply_sender_pid,
            sender_uid: 0,
            sender_tid: if reply_sender_pid == 1 { 1 } else { 0 },
        };
        if !sender.vpm_inbox.push(delivered) {
            return false;
        }
        sender.workqueue.machport_message_arrived(reply_port);
        sender.workqueue.dispatch_manager_message_arrived();
        sender.xpc.notify();
        true
    }

    /// Enqueue a kernel-originated notification (e.g. `IOSharedDataQueue` HID wakeup)
    /// directly into `target_pid`'s `dest_local_port` and wake its `EVFILT_MACHPORT` workloop.
    pub fn send_kernel_notification(
        &self,
        target_pid: u32,
        dest_local_port: u32,
        msg_bytes: Vec<u8>,
    ) -> bool {
        if dest_local_port == 0 || msg_bytes.len() < 24 {
            return false;
        }
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(&receiver_addr) = state.processes.get(&target_pid) else {
            return false;
        };
        if receiver_addr == 0 {
            return false;
        }
        let receiver: &Process = unsafe { &*(receiver_addr as *const Process) };
        if !receiver.ports.has_receive(dest_local_port) {
            return false;
        }
        let ok = receiver.vpm_inbox.push(DeliveredMessage {
            dest_port: dest_local_port,
            bytes: msg_bytes,
            ool_segments: Vec::new(),
            auxiliary: Vec::new(),
            sender_pid: 0,
            sender_uid: 0,
            sender_tid: 0,
        });
        if ok {
            receiver.workqueue.machport_message_arrived(dest_local_port);
            receiver.workqueue.dispatch_manager_message_arrived();
            receiver.xpc.notify();
        }
        ok
    }

    /// Quick check whether `(pid, local_port)` is a cross-virtual-process port
    /// whose receive owner is another live virtual process.
    pub fn is_remote_port(&self, pid: u32, local_port: u32) -> bool {
        if local_port == 0 {
            return false;
        }
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(binding) = state.bindings.get(&(pid, local_port)) else {
            return false;
        };
        if state.task_pids_by_port.contains_key(&binding.global_id)
            || state.memory_entries.contains_key(&binding.global_id)
            || state.iosurface_ports.contains_key(&binding.global_id)
            || state.fileports.contains_key(&binding.global_id)
            || state.semaphores.contains_key(&binding.global_id)
        {
            return false;
        }
        state
            .ports
            .get(&binding.global_id)
            .is_some_and(|obj| obj.owner_pid != 0 && obj.owner_pid != pid)
    }

    /// Attempt to route a Mach send (`mach_msg` / `mach_msg2`) from `sender`
    /// to another virtual process in the hub.
    ///
    /// Returns:
    /// - `None` if `remote_port` is NOT a cross-process port (caller proceeds
    ///   with normal local/service handling).
    /// - `Some(0)` if delivered to the peer virtual process.
    /// - `Some(mach_err)` if `remote_port` was a cross-process port but the
    ///   send failed (e.g. dead peer or invalid descriptor/memory).
    pub fn try_route_send(
        &self,
        sender: &Process,
        msg_address: u64,
        msg_size: usize,
        auxiliary: &[u8],
    ) -> Option<u32> {
        self.try_route_send_with_header(sender, msg_address, msg_size, auxiliary, None)
    }

    pub fn try_route_send_with_header(
        &self,
        sender: &Process,
        msg_address: u64,
        msg_size: usize,
        auxiliary: &[u8],
        header_override: Option<[u32; 6]>,
    ) -> Option<u32> {
        self.try_route_send_with_mode(
            sender,
            msg_address,
            msg_size,
            auxiliary,
            header_override,
            true,
        )
    }

    fn try_route_send_with_mode(
        &self,
        sender: &Process,
        msg_address: u64,
        msg_size: usize,
        auxiliary: &[u8],
        header_override: Option<[u32; 6]>,
        sim_mode: bool,
    ) -> Option<u32> {
        if msg_address == 0 || !(24..=MAX_VPM_MESSAGE_BYTES).contains(&msg_size) {
            return None;
        }
        let read = sender.copy_in?;
        let mut header = [0u8; 24];
        if unsafe {
            read(
                sender.host_context,
                msg_address,
                header.as_mut_ptr(),
                header.len(),
            )
        } != 0
        {
            return None;
        }
        let mem_remote = read_u32(&header, 8);
        let apply_override = header_override.filter(|hdr| mem_remote == 0 && hdr[2] != 0);
        let remote_port = match apply_override {
            Some(hdr) => hdr[2],
            None => mem_remote,
        };
        if remote_port == 0 {
            return None;
        }
        if !sim_mode {
            // Fast check without copying full body if not a cross-process port.
            if !self.is_remote_port(sender.pid, remote_port) {
                return None;
            }
        } else {
            // Exclude kernel identity / MIG / IOKit service ports so synchronous kernel RPCs
            // never get routed into user message queues. Check live `state.bindings` BEFORE
            // `is_iokit_port` so a recycled port slot previously used as an IOKit handle can
            // never shadow a bound cross-VPM Mach service port.
            if matches!(remote_port, 0x103 | 0x203 | 0x303)
                || remote_port == sender.clock_port.load(Ordering::Acquire)
                || remote_port == sender.io_main_port.load(Ordering::Acquire)
                || remote_port == sender.io_registry_port.load(Ordering::Acquire)
                || remote_port == sender.io_display_service_port.load(Ordering::Acquire)
                || sender.thread_objects.is_live(remote_port)
                || sender.is_known_thread_port(remote_port)
            {
                return None;
            }
            enum SimPortCheck {
                NotRoutable,
                BoundOk,
                Unbound,
            }
            let check = {
                let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(b) = state.bindings.get(&(sender.pid, remote_port)) {
                    if state.task_pids_by_port.contains_key(&b.global_id)
                        || state.memory_entries.contains_key(&b.global_id)
                        || state.iosurface_ports.contains_key(&b.global_id)
                        || state.fileports.contains_key(&b.global_id)
                        || state.semaphores.contains_key(&b.global_id)
                    {
                        SimPortCheck::NotRoutable
                    } else {
                        let ok = state.parked_ports.contains(&b.global_id)
                            || state
                                .ports
                                .get(&b.global_id)
                                .is_some_and(|o| o.owner_pid != 0);
                        if !ok && sim_mode {
                            let msg_id = match apply_override {
                                Some(hdr) if hdr[0] != 0 => hdr[5],
                                _ => read_u32(&header, 20),
                            };
                            if msg_id == 0x7730_3074 || msg_id == 0x7749_4e74 {
                                let svc = state
                                    .port_lookup_names
                                    .get(&b.global_id)
                                    .map(String::as_str)
                                    .unwrap_or("?");
                                crate::darwin::xpc::console_line(
                                    sender,
                                    format_args!(
                                        "SimSendFail(hub-dead): pid={} id=0x{msg_id:x} remote=0x{remote_port:x} gid={} svc={svc}",
                                        sender.pid, b.global_id.0
                                    ),
                                );
                            }
                        }
                        if ok {
                            SimPortCheck::BoundOk
                        } else {
                            SimPortCheck::NotRoutable
                        }
                    }
                } else {
                    SimPortCheck::Unbound
                }
            };
            // Release `self.inner` BEFORE calling into `iokit_sim` to preserve
            // strict lock ordering and prevent 3-thread RWLock AB-BA deadlocks.
            match check {
                SimPortCheck::NotRoutable => return None,
                SimPortCheck::BoundOk => {}
                SimPortCheck::Unbound => {
                    if crate::darwin::iokit_sim::is_iokit_port(sender, remote_port) {
                        return None;
                    }
                    if !(sender.ports.has_receive(remote_port)
                        || sender.ports.send_once_target(remote_port).is_some())
                    {
                        return None;
                    }
                }
            }
        }

        // Copy full inline message bytes from sender memory.
        let mut bytes = vec![0u8; msg_size];
        if unsafe {
            read(
                sender.host_context,
                msg_address,
                bytes.as_mut_ptr(),
                msg_size,
            )
        } != 0
        {
            return Some(MACH_SEND_INVALID_DATA);
        }
        // Normalize msgh_size (and apply scalar mach_msg2 register header overrides
        // matching XNU mach_msg2_trap ONLY when the user buffer header has
        // zero msgh_remote_port, keeping populated in-memory headers authoritative).
        if let Some(hdr) = apply_override {
            if hdr[0] != 0 {
                write_u32(&mut bytes, 0, hdr[0]);
                write_u32(
                    &mut bytes,
                    4,
                    if hdr[1] != 0 { hdr[1] } else { msg_size as u32 },
                );
                write_u32(&mut bytes, 8, hdr[2]);
                write_u32(&mut bytes, 12, hdr[3]);
                write_u32(&mut bytes, 16, hdr[4]);
                write_u32(&mut bytes, 20, hdr[5]);
            }
        }
        write_u32(&mut bytes, 4, msg_size as u32);

        // Pre-copy OOL buffers from sender address space BEFORE acquiring `self.inner`
        // so copying up to 4 MiB OOL payloads never blocks other virtual processes.
        let orig_bits = read_u32(&bytes, 0);
        let complex = orig_bits & MACH_MSGH_BITS_COMPLEX != 0;
        let mut pre_ool_payloads: VecDeque<Vec<u8>> = VecDeque::new();
        let mut sender_deallocs: Vec<(u64, u64)> = Vec::new();
        if complex {
            if bytes.len() < 28 {
                return Some(MACH_SEND_INVALID_DATA);
            }
            let desc_count = read_u32(&bytes, 24) as usize;
            let mut offset = 28usize;
            for _ in 0..desc_count {
                if offset + 12 > bytes.len() {
                    return Some(MACH_SEND_INVALID_DATA);
                }
                let desc_type = bytes[offset + 11];
                match desc_type {
                    MACH_MSG_PORT_DESCRIPTOR => {
                        offset += 12;
                    }
                    MACH_MSG_GUARDED_PORT_DESCRIPTOR => {
                        if offset + 16 > bytes.len() {
                            return Some(MACH_SEND_INVALID_DATA);
                        }
                        offset += 16;
                    }
                    MACH_MSG_OOL_DESCRIPTOR | MACH_MSG_OOL_VOLATILE_DESCRIPTOR => {
                        if offset + 16 > bytes.len() {
                            return Some(MACH_SEND_INVALID_DATA);
                        }
                        let ool_addr = read_u64(&bytes, offset);
                        let ool_dealloc = bytes[offset + 8] != 0;
                        let ool_size = read_u32(&bytes, offset + 12) as usize;
                        if ool_size > MAX_VPM_OOL_BYTES {
                            return Some(MACH_SEND_INVALID_DATA);
                        }
                        let mut ool_data = vec![0u8; ool_size];
                        if ool_size > 0 {
                            if ool_addr == 0
                                || unsafe {
                                    read(
                                        sender.host_context,
                                        ool_addr,
                                        ool_data.as_mut_ptr(),
                                        ool_size,
                                    )
                                } != 0
                            {
                                return Some(MACH_SEND_INVALID_DATA);
                            }
                            if ool_dealloc {
                                sender_deallocs.push((ool_addr, ool_size as u64));
                            }
                        }
                        pre_ool_payloads.push_back(ool_data);
                        offset += 16;
                    }
                    MACH_MSG_OOL_PORTS_DESCRIPTOR => {
                        if offset + 16 > bytes.len() {
                            return Some(MACH_SEND_INVALID_DATA);
                        }
                        let ool_addr = read_u64(&bytes, offset);
                        let ool_dealloc = bytes[offset + 8] != 0;
                        let count = read_u32(&bytes, offset + 12) as usize;
                        let byte_len = count.saturating_mul(4);
                        if byte_len > MAX_VPM_OOL_BYTES {
                            return Some(MACH_SEND_INVALID_DATA);
                        }
                        let mut raw_ports = vec![0u8; byte_len];
                        if byte_len > 0 {
                            if ool_addr == 0
                                || unsafe {
                                    read(
                                        sender.host_context,
                                        ool_addr,
                                        raw_ports.as_mut_ptr(),
                                        byte_len,
                                    )
                                } != 0
                            {
                                return Some(MACH_SEND_INVALID_DATA);
                            }
                            if ool_dealloc {
                                sender_deallocs.push((ool_addr, byte_len as u64));
                            }
                        }
                        pre_ool_payloads.push_back(raw_ports);
                        offset += 16;
                    }
                    _ => {
                        return Some(MACH_SEND_INVALID_DATA);
                    }
                }
            }
        }

        // Pre-evaluate parked bootstrap lookup (which may check `sleepd` on disk)
        // BEFORE acquiring `self.inner` so no filesystem syscalls run under the global lock.
        let pre_local_disp = (orig_bits >> 8) & 0x1f;
        let pre_local_port = read_u32(&bytes, 12);
        let pre_msg_id = read_u32(&bytes, 20);
        let pre_parked_lookup = if sim_mode
            && (pre_msg_id == 0x4000_0324 || pre_msg_id == 0x4000_00cf)
            && pre_local_port != 0
            && pre_local_disp != 0
        {
            let parked = Self::parked_bootstrap_lookup_service(&bytes, complex);
            if parked.is_none() {
                // Dynamic XPC-dependency-aware VA slot promotion: when a foreground
                // interactive process (SpringBoard, backboardd, InputUI, Spotlight,
                // PosterBoard, or any .app/) looks up a MachService, promote that
                // service for 20s so `fg-reserved` cannot deadlock the UI thread.
                if let Some(svc_name) = Self::extract_bootstrap_lookup_name(&bytes, complex) {
                    if Self::is_foreground_requester_pid(sender.pid) {
                        record_promoted_fg_service(svc_name);
                    }
                }
            }
            parked
        } else {
            None
        };

        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state
            .processes
            .entry(sender.pid)
            .or_insert(sender as *const Process as usize);

        let remote_binding = if let Some(&b) = state.bindings.get(&(sender.pid, remote_port)) {
            b
        } else if sim_mode {
            if let Some(target) = sender.ports.send_once_target(remote_port) {
                let Ok(gid) = self.ensure_global_port_locked(&mut state, sender, target) else {
                    return Some(MACH_SEND_INVALID_DEST);
                };
                if let Some(obj) = state.ports.get_mut(&gid) {
                    obj.send_holders.push((sender.pid, remote_port));
                }
                let b = PortBinding {
                    global_id: gid,
                    is_send_once: true,
                };
                state.bindings.insert((sender.pid, remote_port), b);
                b
            } else if sender.ports.has_receive(remote_port) {
                let Ok(gid) = self.ensure_global_port_locked(&mut state, sender, remote_port)
                else {
                    return Some(MACH_SEND_INVALID_DEST);
                };
                PortBinding {
                    global_id: gid,
                    is_send_once: false,
                }
            } else {
                return Some(MACH_SEND_INVALID_DEST);
            }
        } else {
            return Some(MACH_SEND_INVALID_DEST);
        };
        if state.parked_ports.contains(&remote_binding.global_id) {
            let svc_kind = state
                .native_port_kinds
                .get(&remote_binding.global_id)
                .copied()
                .unwrap_or(NativeServiceKind::Parked);
            let remote_disp = orig_bits & 0x1f;
            let local_disp = (orig_bits >> 8) & 0x1f;
            let orig_local_port = read_u32(&bytes, 12);
            let msg_id = read_u32(&bytes, 20);
            Self::consume_sender_send_once_locked(
                &mut state,
                sender,
                remote_port,
                remote_binding,
                remote_disp,
            );
            if (msg_id == 0x7730_3074 || msg_id == 0x7749_4e74) && complex && bytes.len() >= 40 {
                let desc_type = bytes[39];
                let desc_disp = bytes[38] as u32;
                let conn_port = read_u32(&bytes, 28);
                if desc_type == MACH_MSG_PORT_DESCRIPTOR
                    && desc_disp == MACH_MSG_TYPE_MOVE_RECEIVE
                    && conn_port != 0
                {
                    if sender.ports.has_send(conn_port) {
                        let _ = sender.ports.revoke_receive_keep_send(conn_port);
                    }
                    let conn_gid = self.alloc_global_id();
                    let kept_send = sender.ports.has_send(conn_port);
                    state.ports.insert(
                        conn_gid,
                        PortObject {
                            owner_pid: 0,
                            owner_port: 0,
                            send_holders: if kept_send {
                                vec![(sender.pid, conn_port)]
                            } else {
                                Vec::new()
                            },
                            port_destroyed_notify: None,
                        },
                    );
                    state.parked_ports.insert(conn_gid);
                    state.native_port_kinds.insert(conn_gid, svc_kind);
                    if kept_send {
                        state.bindings.insert(
                            (sender.pid, conn_port),
                            PortBinding {
                                global_id: conn_gid,
                                is_send_once: false,
                            },
                        );
                    }
                }
                drop(state);
                Self::dealloc_sender_ool(sender, &sender_deallocs);
                return Some(0);
            }
            // Drop `HubState` lock before invoking native service engines so
            // disk-backed services (cfprefsd) and cross-process fanout (notifyd)
            // never contend with or deadlock on `self.inner`.
            drop(state);

            let reply_port = if orig_local_port != 0 && local_disp != 0 {
                orig_local_port
            } else {
                0
            };
            match svc_kind {
                NativeServiceKind::Logd => {
                    let payload = Self::extract_xpc_payload(&bytes, complex);
                    if let Some(reply) = self.native_logd.handle_message(payload, reply_port) {
                        Self::queue_parked_xpc_reply(sender, reply_port, reply, 0);
                    }
                }
                NativeServiceKind::Timed => {
                    let payload = Self::extract_xpc_payload(&bytes, complex);
                    if let Some(reply) = self.native_timed.handle_message(payload, reply_port) {
                        Self::queue_parked_xpc_reply(sender, reply_port, reply, 0);
                    }
                }
                NativeServiceKind::Cfprefsd => {
                    let payload = Self::extract_xpc_payload(&bytes, complex);
                    if let Some(reply) = self.native_cfprefsd.handle_message(payload, reply_port) {
                        Self::queue_parked_xpc_reply(sender, reply_port, reply, 0);
                    }
                }
                NativeServiceKind::Notifyd => {
                    let outcome = self.native_notifyd.handle_mig(sender, &bytes);
                    if let Some(reply) = outcome.reply {
                        if reply_port != 0 {
                            Self::queue_parked_xpc_reply(sender, reply_port, reply, 0);
                        }
                    }
                    for delivery in outcome.deliveries {
                        let msg = crate::services::NativeNotifydEngine::build_delivery_message(
                            delivery,
                        );
                        self.send_kernel_notification(
                            delivery.target_pid,
                            delivery.target_port,
                            msg,
                        );
                    }
                }
                NativeServiceKind::FigXpc => {
                    if reply_port != 0 {
                        let is_ping = Self::extract_xpc_payload(&bytes, complex)
                            .and_then(crate::xpc::XpcDecoder::parse_root)
                            .and_then(|root| {
                                crate::xpc::XpcDecoder::dictionary_get(root, b".Operation")
                            })
                            .and_then(crate::xpc::XpcDecoder::integer)
                            .map(|op| op == 0x2e70_6e67) // FourCC '.png' handshake
                            .unwrap_or(false);
                        let mut reply_buf = [0u8; 256];
                        if let Some(mut builder) =
                            crate::xpc::XpcReplyBuilder::new_simple(&mut reply_buf, reply_port)
                        {
                            builder.set_message_id(0x2000_0000);
                            // FigXPCRemoteClient validates `.ServerCapabilities` bit 0
                            // to skip secondary server-endpoint setup, reads `.Token`,
                            // and returns `.ErrorReturn`. Succeed on '.png' handshake
                            // so MediaExperience caches the client instead of looping,
                            // and return kFigBaseObjectError_ParamErr (-12780) for RPCs.
                            let _ = builder.put_uint64(b".ServerCapabilities", 1);
                            let _ = builder.put_int64(b".Token", 1);
                            let _ = builder.put_int64(
                                b".ErrorReturn",
                                if is_ping { 0 } else { -12780 },
                            );
                            if let Some(len) = builder.finish() {
                                Self::queue_parked_xpc_reply(
                                    sender,
                                    reply_port,
                                    reply_buf[..len].to_vec(),
                                    0,
                                );
                            }
                        }
                    }
                }
                NativeServiceKind::Parked => {
                    if reply_port != 0 {
                        let mut reply_buf = [0u8; 128];
                        if let Some(mut builder) =
                            crate::xpc::XpcReplyBuilder::new_simple(&mut reply_buf, reply_port)
                        {
                            builder.set_message_id(0x2000_0000);
                            if let Some(len) = builder.finish() {
                                Self::queue_parked_xpc_reply(
                                    sender,
                                    reply_port,
                                    reply_buf[..len].to_vec(),
                                    0,
                                );
                            }
                        }
                    }
                }
            }
            Self::dealloc_sender_ool(sender, &sender_deallocs);
            return Some(0);
        }

        let Some((dest_pid, dest_local_port)) = state
            .ports
            .get(&remote_binding.global_id)
            .map(|o| (o.owner_pid, o.owner_port))
        else {
            return Some(MACH_SEND_INVALID_DEST);
        };
        if !sim_mode && dest_pid == sender.pid {
            return None;
        }
        let remote_disp = orig_bits & 0x1f;
        let local_disp = (orig_bits >> 8) & 0x1f;
        let orig_local_port = read_u32(&bytes, 12);
        let msg_id = read_u32(&bytes, 20);

        if sim_mode
            && dest_pid == 1
            && (msg_id == 0x4000_0324 || msg_id == 0x4000_00cf)
            && orig_local_port != 0
            && local_disp != 0
        {
            if let Some((parked_name, svc_kind)) = pre_parked_lookup {
                if !state.services.contains_key(parked_name.as_str()) {
                    let parked_gid =
                        if let Some(&gid) = state.parked_services.get(parked_name.as_str()) {
                            gid
                        } else {
                            let gid = self.alloc_global_id();
                            state.ports.insert(
                                gid,
                                PortObject {
                                    owner_pid: 0,
                                    owner_port: 0,
                                    send_holders: Vec::new(),
                                    port_destroyed_notify: None,
                                },
                            );
                            state.parked_ports.insert(gid);
                            state.native_port_kinds.insert(gid, svc_kind);
                            state.parked_services.insert(parked_name, gid);
                        gid
                    };
                    if let Some(send_port) =
                        Self::grant_global_send_locked(&mut state, sender, parked_gid)
                    {
                        Self::consume_sender_send_once_locked(
                            &mut state,
                            sender,
                            remote_port,
                            remote_binding,
                            remote_disp,
                        );
                        let mut reply_buf = [0u8; 512];
                        // In simulator mode both `TASK_AUDIT_TOKEN` and
                        // `encode_trailer_explicit` report `pidversion = 1`.
                        // Passing `sender.thread_id` causes `libxpc` to abort
                        // with "request originated from a different execcnt".
                        let len = crate::xpc::XpcEncoder::build_bootstrap_service_reply(
                            &mut reply_buf,
                            orig_local_port,
                            send_port,
                            sender.pid,
                            1,
                        );
                        write_u32(&mut reply_buf, 20, 0x2000_0000);
                        // Spoof `launchd` (pid=1) in the audit trailer so privileged
                        // `libxpc` bootstrap pipes (`_xpc_pipe_routine_with_flags`)
                        // accept the reply instead of trapping with SIGTRAP.
                        if Self::queue_parked_xpc_reply(
                            sender,
                            orig_local_port,
                            reply_buf[..len].to_vec(),
                            1,
                        ) {
                            drop(state);
                            Self::dealloc_sender_ool(sender, &sender_deallocs);
                            return Some(0);
                        }
                    }
                }
            }
        }

        let receiver: &Process = if dest_pid == sender.pid {
            sender
        } else {
            let Some(&receiver_addr) = state.processes.get(&dest_pid) else {
                return Some(MACH_SEND_INVALID_DEST);
            };
            if receiver_addr == 0 {
                return Some(MACH_SEND_INVALID_DEST);
            }
            // SAFETY: `receiver_addr` is live and non-null for the entire duration we hold `state`.
            unsafe { &*(receiver_addr as *const Process) }
        };

        // 1. Translate sender's reply port (`msgh_local_port`) into receiver's
        //    `msgh_remote_port` per XNU `ipc_kmsg_copyout_header`.
        if orig_local_port != 0 && local_disp != 0 && sim_mode {
            if state.last_reply_context.len() >= 4096 {
                state.last_reply_context.clear();
            }
            state.last_reply_context.insert(
                (sender.pid, orig_local_port),
                ReplyContext {
                    dest_pid,
                    dest_local_port,
                    dest_global_id: remote_binding.global_id,
                    msg_id,
                },
            );
        }
        let mut rollback_ports: Vec<(GlobalPortId, u32)> = Vec::new();
        let (rx_remote_port, rx_remote_disp) = if orig_local_port != 0 && local_disp != 0 {
            match self.translate_port_right_locked_tracked(
                &mut state,
                sender,
                receiver,
                orig_local_port,
                local_disp,
                &mut rollback_ports,
            ) {
                Ok(pair) => pair,
                Err(err) => {
                    Self::rollback_translated_ports_locked(&mut state, receiver, &rollback_ports);
                    return Some(err);
                }
            }
        } else {
            (0, 0)
        };

        let rx_local_disp = match remote_disp {
            MACH_MSG_TYPE_MOVE_SEND_ONCE | MACH_MSG_TYPE_MAKE_SEND_ONCE => {
                MACH_MSG_TYPE_MOVE_SEND_ONCE
            }
            _ => MACH_MSG_TYPE_MOVE_SEND,
        };

        // Rewrite Mach header with swapped remote/local ports & dispositions.
        let new_bits = (orig_bits & MACH_MSGH_BITS_COMPLEX)
            | (rx_local_disp << 8)
            | (rx_remote_disp & 0x1f);
        write_u32(&mut bytes, 0, new_bits);
        write_u32(&mut bytes, 8, rx_remote_port);
        write_u32(&mut bytes, 12, dest_local_port);

        // 2. Translate complex descriptors (ports, pre-copied OOL buffers, OOL port arrays).
        let mut ool_segments = Vec::new();
        let mut first_translated_rx_port = 0u32;
        if complex {
            let desc_count = read_u32(&bytes, 24) as usize;
            let mut offset = 28usize;
            for _ in 0..desc_count {
                let desc_type = bytes[offset + 11];
                match desc_type {
                    MACH_MSG_PORT_DESCRIPTOR => {
                        let p_name = read_u32(&bytes, offset);
                        let p_disp = u32::from(bytes[offset + 10]);
                        match self.translate_port_right_locked_tracked(
                            &mut state,
                            sender,
                            receiver,
                            p_name,
                            p_disp,
                            &mut rollback_ports,
                        ) {
                            Ok((new_name, new_disp)) => {
                                if first_translated_rx_port == 0 && new_name != 0 {
                                    first_translated_rx_port = new_name;
                                }
                                write_u32(&mut bytes, offset, new_name);
                                bytes[offset + 10] = new_disp as u8;
                            }
                            Err(err) => {
                                Self::rollback_translated_ports_locked(
                                    &mut state,
                                    receiver,
                                    &rollback_ports,
                                );
                                return Some(err);
                            }
                        }
                        offset += 12;
                    }
                    MACH_MSG_GUARDED_PORT_DESCRIPTOR => {
                        let p_name = read_u32(&bytes, offset + 12);
                        let p_disp = u32::from(bytes[offset + 10]);
                        match self.translate_port_right_locked_tracked(
                            &mut state,
                            sender,
                            receiver,
                            p_name,
                            p_disp,
                            &mut rollback_ports,
                        ) {
                            Ok((new_name, new_disp)) => {
                                write_u32(&mut bytes, offset + 12, new_name);
                                bytes[offset + 10] = new_disp as u8;
                            }
                            Err(err) => {
                                Self::rollback_translated_ports_locked(
                                    &mut state,
                                    receiver,
                                    &rollback_ports,
                                );
                                return Some(err);
                            }
                        }
                        offset += 16;
                    }
                    MACH_MSG_OOL_DESCRIPTOR | MACH_MSG_OOL_VOLATILE_DESCRIPTOR => {
                        let ool_copy = bytes[offset + 9];
                        let ool_data = pre_ool_payloads.pop_front().unwrap_or_default();
                        // Receiver owns virtual-copy OOL pages mapped at copyout.
                        bytes[offset + 8] = u8::from(ool_copy == 1);
                        write_u64(&mut bytes, offset, 0);
                        ool_segments.push(DeliveredOolSegment {
                            descriptor_address_offset: offset,
                            data: ool_data,
                        });
                        offset += 16;
                    }
                    MACH_MSG_OOL_PORTS_DESCRIPTOR => {
                        let p_disp = u32::from(bytes[offset + 10]);
                        let count = read_u32(&bytes, offset + 12) as usize;
                        let mut raw_ports = pre_ool_payloads.pop_front().unwrap_or_default();
                        let mut out_disp = copyin_result_disposition(p_disp).unwrap_or(p_disp);
                        for i in 0..count {
                            let p_name = read_u32(&raw_ports, i * 4);
                            match self.translate_port_right_locked_tracked(
                                &mut state,
                                sender,
                                receiver,
                                p_name,
                                p_disp,
                                &mut rollback_ports,
                            ) {
                                Ok((new_name, new_disp)) => {
                                    write_u32(&mut raw_ports, i * 4, new_name);
                                    if p_name != 0 {
                                        out_disp = new_disp;
                                    }
                                }
                                Err(err) => {
                                    Self::rollback_translated_ports_locked(
                                        &mut state,
                                        receiver,
                                        &rollback_ports,
                                    );
                                    return Some(err);
                                }
                            }
                        }
                        bytes[offset + 10] = out_disp as u8;
                        write_u64(&mut bytes, offset, 0);
                        ool_segments.push(DeliveredOolSegment {
                            descriptor_address_offset: offset,
                            data: raw_ports,
                        });
                        offset += 16;
                    }
                    _ => {
                        Self::rollback_translated_ports_locked(
                            &mut state,
                            receiver,
                            &rollback_ports,
                        );
                        return Some(MACH_SEND_INVALID_DATA);
                    }
                }
            }
        }

        // 3. Consume sender's send-once right if this was a one-shot reply.
        Self::consume_sender_send_once_locked(
            &mut state,
            sender,
            remote_port,
            remote_binding,
            remote_disp,
        );

        // 4. Deliver into receiver's VPM inbox and wake receiver's mach_msg +
        //    kevent(EVFILT_MACHPORT) workloop!
        const LOG_VPM_IPC: bool = false;
        static ROUTE_LOG_COUNT: AtomicU64 = AtomicU64::new(0);
        if LOG_VPM_IPC && ROUTE_LOG_COUNT.fetch_add(1, Ordering::Relaxed) < 60 {
            let msg_id = read_u32(&bytes, 20);
            let msg_bits = read_u32(&bytes, 0);
            crate::darwin::xpc::console_line(
                sender,
                format_args!(
                    "VPM route: pid={} -> pid={} id=0x{:x} bits=0x{:x} size={} dest=0x{:x} reply=0x{:x}",
                    sender.pid,
                    dest_pid,
                    msg_id,
                    msg_bits,
                    bytes.len(),
                    dest_local_port,
                    rx_remote_port,
                ),
            );
        }
        let sender_role = Self::cached_process_role_locked(&mut state, sender.pid);
        let dest_role = Self::cached_process_role_locked(&mut state, dest_pid);
        {
            let port_svc = state
                .port_lookup_names
                .get(&remote_binding.global_id)
                .map(String::as_str);
            let sb_msg_id = read_u32(&bytes, 20);
            let is_status_bar_port = state
                .services
                .get(crate::darwin::wifi::status_bar::UI_STATUS_BAR_SERVER_SERVICE)
                == Some(&remote_binding.global_id)
                || port_svc.is_some_and(crate::darwin::wifi::status_bar::is_status_bar_service);
            let is_status_bar_mig =
                crate::darwin::wifi::status_bar::is_status_bar_mig_id(sb_msg_id);
            if is_status_bar_port || is_status_bar_mig {
                let mut matched_sb = false;
                for seg in &mut ool_segments {
                    if let Some(off) =
                        crate::darwin::wifi::status_bar::locate_status_bar_data_in_ool(&seg.data)
                    {
                        matched_sb = true;
                        let snap = crate::darwin::wifi::status_bar::current_snapshot();
                        let end = off + crate::darwin::wifi::status_bar::UI_STATUS_BAR_DATA_SIZE;
                        let patch = crate::darwin::wifi::status_bar::patch_status_bar_data(
                            &mut seg.data[off..end],
                            &snap,
                        );
                        static SB_OOL_LOGS: AtomicU64 = AtomicU64::new(0);
                        if SB_OOL_LOGS.fetch_add(1, Ordering::Relaxed) < 8 {
                            crate::darwin::xpc::console_line(
                                sender,
                                format_args!(
                                    "SimStatusBarPatch(ool): pid={}->{} id=0x{:x} oolLen={} off={} time={} wifi={} cell={}",
                                    sender.pid,
                                    dest_pid,
                                    sb_msg_id,
                                    seg.data.len(),
                                    off,
                                    patch.patched_time,
                                    patch.patched_wifi,
                                    patch.patched_cellular,
                                ),
                            );
                        }
                    }
                }
                if let Some(patch) = crate::darwin::wifi::status_bar::maybe_patch_mach_message(
                    &mut bytes,
                    is_status_bar_port,
                ) {
                    matched_sb = true;
                    static SB_PATCH_LOGS: AtomicU64 = AtomicU64::new(0);
                    if SB_PATCH_LOGS.fetch_add(1, Ordering::Relaxed) < 8 {
                        crate::darwin::xpc::console_line(
                            sender,
                            format_args!(
                                "SimStatusBarPatch: pid={}->{} id=0x{:x} off={} time={} wifi={} cell={}",
                                sender.pid,
                                dest_pid,
                                patch.msg_id,
                                patch.data_offset,
                                patch.patched_time,
                                patch.patched_wifi,
                                patch.patched_cellular,
                            ),
                        );
                    }
                }
                if !matched_sb && is_status_bar_mig {
                    static SB_MISS_LOGS: AtomicU64 = AtomicU64::new(0);
                    if SB_MISS_LOGS.fetch_add(1, Ordering::Relaxed) < 8 {
                        let ool0_len = ool_segments.first().map(|s| s.data.len()).unwrap_or(0);
                        let ool0_head: u64 = ool_segments
                            .first()
                            .and_then(|s| s.data.get(..8))
                            .map(|b| u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
                            .unwrap_or(0);
                        let mut ool_tokens = String::new();
                        if let Some(seg0) = ool_segments.first() {
                            let mut cur = String::new();
                            for &b in &seg0.data {
                                if b.is_ascii_graphic() {
                                    cur.push(b as char);
                                } else {
                                    if cur.len() >= 4 {
                                        if !ool_tokens.is_empty() {
                                            ool_tokens.push(',');
                                        }
                                        ool_tokens.push_str(&cur);
                                        if ool_tokens.len() >= 180 {
                                            break;
                                        }
                                    }
                                    cur.clear();
                                }
                            }
                            if cur.len() >= 4 && ool_tokens.len() < 180 {
                                if !ool_tokens.is_empty() {
                                    ool_tokens.push(',');
                                }
                                ool_tokens.push_str(&cur);
                            }
                        }
                        crate::darwin::xpc::console_line(
                            sender,
                            format_args!(
                                "SimStatusBarMiss: pid={}->{} id=0x{:x} bits=0x{:x} len={} ool={} ool0Len={} ool0Head=0x{:016x} tok=[{}]",
                                sender.pid,
                                dest_pid,
                                sb_msg_id,
                                read_u32(&bytes, 0),
                                bytes.len(),
                                ool_segments.len(),
                                ool0_len,
                                ool0_head,
                                ool_tokens,
                            ),
                        );
                    }
                }
            }
            // Enrich `systemstatusd` (`com.apple.systemstatus.domains` /
            // `com.apple.systemstatus.publisher.domains`) NSXPCConnection payloads
            // with live Wi-Fi & Cellular status domain data in Simulator Mode.
            let is_ss_svc =
                port_svc.is_some_and(crate::darwin::wifi::status_bar::is_system_status_service);
            if is_ss_svc && dest_pid > 1 {
                state.system_status_pid = dest_pid;
            }
            let ss_pid = state.system_status_pid;
            let sb_pid = state.springboard_pid;
            let pb_pid = state.posterboard_pid;
            let involves_ss = is_ss_svc
                || (sender_role & ROLE_SYSTEM_STATUS) != 0
                || (dest_role & ROLE_SYSTEM_STATUS) != 0
                || (ss_pid != 0 && (sender.pid == ss_pid || dest_pid == ss_pid));
            if involves_ss {
                // Live StatusBar Time injection via `ST_DOMAIN_STATUS_BAR_OVERRIDES` (domain 14).
                // Defer `current_snapshot()` until we confirm the message actually
                // targets a status-bar domain or carries an OOL `bplist17` payload.
                let mut cached_snap: Option<crate::darwin::wifi::status_bar::StatusBarSnapshot> =
                    None;
                static SS_TIME_INLINE_LOGS: AtomicU64 = AtomicU64::new(0);
                static SS_DOM_LOGS: AtomicU64 = AtomicU64::new(0);
                let is_ss_to_sb =
                    ss_pid != 0 && sb_pid != 0 && sender.pid == ss_pid && dest_pid == sb_pid;
                let pre_len = bytes.len();
                let pre_dom = crate::darwin::wifi::status_bar::inspect_xpc_observe_domain(&bytes);
                let is_time_override_inline = matches!(
                    pre_dom,
                    Some((crate::darwin::wifi::status_bar::ST_DOMAIN_STATUS_BAR_OVERRIDES, _))
                );
                let pre_dom_detail = if is_ss_to_sb
                    && matches!(
                        pre_dom,
                        Some((
                            crate::darwin::wifi::status_bar::ST_DOMAIN_STATUS_BAR_DATA_ADDITIONS
                                | crate::darwin::wifi::status_bar::ST_DOMAIN_STATUS_BAR_OVERRIDES,
                            _
                        ))
                    )
                    && (SS_TIME_INLINE_LOGS.load(Ordering::Relaxed) < 8
                        || SS_DOM_LOGS.load(Ordering::Relaxed) < 8)
                {
                    crate::darwin::wifi::status_bar::inspect_xpc_observe_domain_detail(&bytes)
                } else {
                    None
                };
                let mut patched_inline = false;
                if is_time_override_inline {
                    let snap = cached_snap
                        .get_or_insert_with(crate::darwin::wifi::status_bar::current_snapshot);
                    if let Some(patch) =
                        crate::darwin::wifi::status_bar::maybe_patch_system_status_time_override_xpc_inline(
                            &mut bytes,
                            snap,
                        )
                    {
                        patched_inline = true;
                        if SS_TIME_INLINE_LOGS.fetch_add(1, Ordering::Relaxed) < 8 {
                            let prev = pre_dom_detail
                                .as_ref()
                                .map(|(_, _, d)| d.as_str())
                                .unwrap_or("-");
                            crate::darwin::xpc::console_line(
                                sender,
                                format_args!(
                                    "SimSystemStatusTimePatch(inline): pid={}->{} time={} str={} len={}->{} prev=[{}]",
                                    sender.pid,
                                    dest_pid,
                                    patch.patched_time,
                                    snap.short_time_string,
                                    pre_len,
                                    bytes.len(),
                                    prev,
                                ),
                            );
                        }
                    }
                }
                for seg in &mut ool_segments {
                    if !seg.data.starts_with(b"bplist17") {
                        continue;
                    }
                    let snap = cached_snap
                        .get_or_insert_with(crate::darwin::wifi::status_bar::current_snapshot);
                    if let Some((new_bplist, patch)) =
                        crate::darwin::wifi::status_bar::patch_system_status_time_override_bplist17(
                            &seg.data,
                            snap,
                        )
                    {
                        seg.data = new_bplist;
                        static SS_TIME_OOL_LOGS: AtomicU64 = AtomicU64::new(0);
                        if SS_TIME_OOL_LOGS.fetch_add(1, Ordering::Relaxed) < 8 {
                            crate::darwin::xpc::console_line(
                                sender,
                                format_args!(
                                    "SimSystemStatusTimePatch(ool): pid={}->{} time={} str={}",
                                    sender.pid, dest_pid, patch.patched_time, snap.short_time_string,
                                ),
                            );
                        }
                    }
                }
                // Bounded diagnostic for `systemstatusd -> SpringBoard` status-bar domains (13/14).
                if !patched_inline {
                    if let Some((dom, is_nil, detail)) = pre_dom_detail {
                        if (dom == crate::darwin::wifi::status_bar::ST_DOMAIN_STATUS_BAR_DATA_ADDITIONS
                            || dom
                                == crate::darwin::wifi::status_bar::ST_DOMAIN_STATUS_BAR_OVERRIDES)
                            && SS_DOM_LOGS.fetch_add(1, Ordering::Relaxed) < 8
                        {
                            crate::darwin::xpc::console_line(
                                sender,
                                format_args!(
                                    "SimSystemStatusDomain(unpatched): pid={}->{} dom={} nil={} len={} detail=[{}]",
                                    sender.pid,
                                    dest_pid,
                                    dom,
                                    is_nil,
                                    bytes.len(),
                                    detail,
                                ),
                            );
                        }
                    }
                }
            }
            // Note: sim_upd116/117 rewrote `systemstatusd -> SpringBoard`
            // `bplist17` messages under the old off-by-one IDs (9=Stewie, 11=VoiceControl),
            // which triggered an NSAssert at `SpringBoard +0x9c8e90` 650ms later; keep
            // Wi-Fi (12) / Telephony (10) gated until verified separately.
            const ENABLE_LIVE_SYSTEMSTATUS_BPLIST17_REWRITE: bool = false;
            if ENABLE_LIVE_SYSTEMSTATUS_BPLIST17_REWRITE && involves_ss {
                let snap = crate::darwin::wifi::status_bar::current_snapshot();
                if let Some(patch) =
                    crate::darwin::wifi::status_bar::maybe_patch_system_status_xpc_inline(
                        &mut bytes,
                        &snap,
                    )
                {
                    static SS_INLINE_LOGS: AtomicU64 = AtomicU64::new(0);
                    if SS_INLINE_LOGS.fetch_add(1, Ordering::Relaxed) < 8 {
                        crate::darwin::xpc::console_line(
                            sender,
                            format_args!(
                                "SimSystemStatusPatch(inline): pid={}->{} wifi={} cell={}",
                                sender.pid, dest_pid, patch.patched_wifi, patch.patched_cellular,
                            ),
                        );
                    }
                }
                for seg in &mut ool_segments {
                    if let Some((new_bplist, patch)) =
                        crate::darwin::wifi::status_bar::patch_system_status_bplist_any(
                            &seg.data,
                            &snap,
                        )
                    {
                        seg.data = new_bplist;
                        static SS_OOL_LOGS: AtomicU64 = AtomicU64::new(0);
                        if SS_OOL_LOGS.fetch_add(1, Ordering::Relaxed) < 8 {
                            crate::darwin::xpc::console_line(
                                sender,
                                format_args!(
                                    "SimSystemStatusPatch(ool): pid={}->{} wifi={} cell={}",
                                    sender.pid,
                                    dest_pid,
                                    patch.patched_wifi,
                                    patch.patched_cellular,
                                ),
                            );
                        }
                    }
                }
                let involves_sb = sb_pid != 0 && (sender.pid == sb_pid || dest_pid == sb_pid);
                if involves_sb && bytes.len() >= 36 {
                    static SS_WIRE_LOGS: AtomicU64 = AtomicU64::new(0);
                    if SS_WIRE_LOGS.fetch_add(1, Ordering::Relaxed) < 16 {
                        let ool_refs: Vec<&[u8]> =
                            ool_segments.iter().map(|s| s.data.as_slice()).collect();
                        let summary = crate::darwin::wifi::status_bar::summarize_xpc_wire_payload(
                            &bytes, &ool_refs,
                        );
                        let dom_info =
                            crate::darwin::wifi::status_bar::inspect_xpc_observe_domain(&bytes);
                        crate::darwin::xpc::console_line(
                            sender,
                            format_args!(
                                "SimSystemStatusXpc: pid={}->{} id=0x{:x} len={} ool={} dom={:?} {}",
                                sender.pid,
                                dest_pid,
                                sb_msg_id,
                                bytes.len(),
                                ool_segments.len(),
                                dom_info,
                                summary,
                            ),
                        );
                    }
                }
            }
            if pb_pid != 0 && (sender.pid == pb_pid || dest_pid == pb_pid) && bytes.len() >= 36 {
                static PB_WIRE_LOGS: AtomicU64 = AtomicU64::new(0);
                static PB_EXT_WIRE_LOGS: AtomicU64 = AtomicU64::new(0);
                let peer_pid = if sender.pid == pb_pid { dest_pid } else { sender.pid };
                let peer_exe = crate::darwin::vpm_proc::executable_of(peer_pid);
                let peer_short = peer_exe.rsplit('/').next().unwrap_or(&peer_exe);
                let is_poster_ext_peer = peer_short.contains("Poster")
                    || matches!(
                        peer_short,
                        "extensionkitservice"
                            | "SBRendererService"
                            | "PosterPlatformSupportBundleService"
                    );
                let interesting_peer = !matches!(peer_short, "notifyd" | "cfprefsd" | "logd");
                let should_log = (is_poster_ext_peer
                    && PB_EXT_WIRE_LOGS.load(Ordering::Relaxed) < 64)
                    || (interesting_peer && PB_WIRE_LOGS.load(Ordering::Relaxed) < 32);
                if should_log {
                    let ool_refs: Vec<&[u8]> =
                        ool_segments.iter().map(|s| s.data.as_slice()).collect();
                    let summary = crate::darwin::wifi::status_bar::summarize_xpc_wire_payload(
                        &bytes, &ool_refs,
                    );
                    if !summary.ends_with("tokens=[]") {
                        if is_poster_ext_peer {
                            PB_EXT_WIRE_LOGS.fetch_add(1, Ordering::Relaxed);
                        } else {
                            PB_WIRE_LOGS.fetch_add(1, Ordering::Relaxed);
                        }
                        crate::darwin::xpc::console_line(
                            sender,
                            format_args!(
                                "SimPosterBoardXpc: pid={}->{}({}) id=0x{:x} len={} {}",
                                sender.pid, dest_pid, peer_short, sb_msg_id, bytes.len(), summary,
                            ),
                        );
                        if is_poster_ext_peer
                            && (summary.contains("NSError") || summary.contains("<BSAction"))
                        {
                            // `console_line` uses a 256-byte FixedWriter, so skip the
                            // repetitive BSActionResponse/NSError header prefix (start at
                            // `yNSDomain` / `bplist17` / `objects`) and emit chunks <=180B
                            // on dedicated lines so the full NSError domain/code/reason
                            // is never truncated.
                            let mut ascii = String::new();
                            let scan_ascii = |slice: &[u8], out: &mut String| {
                                let start_off = slice
                                    .windows(9)
                                    .position(|w| w == b"yNSDomain")
                                    .or_else(|| {
                                        slice.windows(8).position(|w| w == b"bplist17")
                                    })
                                    .unwrap_or(0);
                                let mut i = start_off;
                                while i < slice.len() && out.len() < 540 {
                                    // Detect UTF-16LE ASCII runs (bplist17 NSString payload)
                                    if i + 5 < slice.len()
                                        && (0x20..=0x7e).contains(&slice[i])
                                        && slice[i + 1] == 0
                                        && (0x20..=0x7e).contains(&slice[i + 2])
                                        && slice[i + 3] == 0
                                        && (0x20..=0x7e).contains(&slice[i + 4])
                                        && slice[i + 5] == 0
                                    {
                                        let mut u16_str = String::new();
                                        while i + 1 < slice.len()
                                            && (0x20..=0x7e).contains(&slice[i])
                                            && slice[i + 1] == 0
                                        {
                                            u16_str.push(slice[i] as char);
                                            i += 2;
                                        }
                                        let trimmed = u16_str.trim();
                                        if trimmed.len() >= 3 {
                                            if !out.is_empty() {
                                                out.push_str(" | ");
                                            }
                                            let take = trimmed
                                                .len()
                                                .min(540usize.saturating_sub(out.len()));
                                            out.push_str(&trimmed[..take]);
                                        }
                                    } else if (0x20..=0x7e).contains(&slice[i]) {
                                        let start = i;
                                        while i < slice.len() && (0x20..=0x7e).contains(&slice[i]) {
                                            i += 1;
                                        }
                                        if i - start >= 3 {
                                            if let Ok(s) = std::str::from_utf8(&slice[start..i]) {
                                                let trimmed = s.trim();
                                                if trimmed.len() >= 3 {
                                                    if !out.is_empty() {
                                                        out.push_str(" | ");
                                                    }
                                                    let take = trimmed
                                                        .len()
                                                        .min(540usize.saturating_sub(out.len()));
                                                    out.push_str(&trimmed[..take]);
                                                }
                                            }
                                        }
                                    } else {
                                        i += 1;
                                    }
                                }
                            };
                            scan_ascii(&bytes, &mut ascii);
                            for blob in &ool_refs {
                                if ascii.len() >= 540 {
                                    break;
                                }
                                scan_ascii(blob, &mut ascii);
                            }
                            for (idx, chunk) in ascii.as_bytes().chunks(175).take(3).enumerate() {
                                if let Ok(s) = std::str::from_utf8(chunk) {
                                    crate::darwin::xpc::console_line(
                                        sender,
                                        format_args!(
                                            "SimPosterErr#{}: pid={}->{}({}) [{}]",
                                            idx, sender.pid, dest_pid, peer_short, s,
                                        ),
                                    );
                                }
                            }
                        }
                    }
                }
            }
            let msg_id = read_u32(&bytes, 20);
            // Track launchd XPC lookup/checkin service names only on bootstrap lookup/checkin requests.
            if dest_pid == 1
                && rx_remote_port != 0
                && (msg_id == 0x4000_0324 || msg_id == 0x4000_0327)
                && state.pending_lookups.len() < 512
            {
                let name_hint = bytes
                    .windows(5)
                    .position(|w| w == b"name\0")
                    .and_then(|p| {
                        let tail = &bytes[p + 5..];
                        tail.windows(10).position(|w| w == b"com.apple.").map(|q| &tail[q..])
                    })
                    .or_else(|| {
                        bytes
                            .windows(10)
                            .position(|w| w == b"com.apple.")
                            .map(|q| &bytes[q..])
                    })
                    .map(|slice| {
                        let end = slice
                            .iter()
                            .position(|&b| !(0x21..=0x7e).contains(&b))
                            .unwrap_or(slice.len())
                            .min(64);
                        String::from_utf8_lossy(&slice[..end]).into_owned()
                    });
                if let Some(svc) = name_hint {
                    if let Some(gid) = state.bindings.get(&(1, rx_remote_port)).map(|b| b.global_id) {
                        state.pending_lookups.insert(gid, svc);
                    }
                }
            } else if sender.pid == 1 {
                if let Some(svc) = state.pending_lookups.remove(&remote_binding.global_id) {
                    let mut svc_hash: u64 = 0xcbf2_9ce4_8422_2325;
                    for &b in svc.as_bytes() {
                        svc_hash ^= u64::from(b);
                        svc_hash = svc_hash.wrapping_mul(0x0000_0100_0000_01b3);
                    }
                    if first_translated_rx_port != 0 {
                        state.absent_lookup_rates.remove(&(dest_pid, svc_hash));
                        if state.port_lookup_names.len() < 4096 {
                            if let Some(gid) = state
                                .bindings
                                .get(&(dest_pid, first_translated_rx_port))
                                .map(|b| b.global_id)
                            {
                                state.port_lookup_names.insert(gid, svc);
                            }
                        }
                    } else {
                        let has_error = Self::extract_xpc_payload(&bytes, complex)
                            .and_then(crate::xpc::XpcDecoder::parse_root)
                            .and_then(|root| {
                                crate::xpc::XpcDecoder::dictionary_get(root, b"error")
                            })
                            .and_then(crate::xpc::XpcDecoder::integer)
                            .is_some_and(|e| e != 0);
                        if has_error {
                            let now = std::time::Instant::now();
                            if state.absent_lookup_rates.len() > 1024 {
                                state
                                    .absent_lookup_rates
                                    .retain(|_, (t, _)| now.duration_since(*t).as_secs() < 5);
                            }
                            let entry = state
                                .absent_lookup_rates
                                .entry((dest_pid, svc_hash))
                                .or_insert((now, 0));
                            if now.duration_since(entry.0).as_secs() >= 2 {
                                entry.0 = now;
                                entry.1 = 1;
                            } else {
                                entry.1 = entry.1.saturating_add(1);
                            }
                        }
                    }
                }
            }
            if state.hot_pair_logged < 8 {
                let now = std::time::Instant::now();
                let expired = state
                    .hot_pair_window_start
                    .is_none_or(|t| now.duration_since(t) >= std::time::Duration::from_secs(2));
                if expired {
                    state.hot_pair_window_start = Some(now);
                    state.hot_pair_counts.clear();
                }
                let cnt = state
                    .hot_pair_counts
                    .entry((sender.pid, dest_pid))
                    .or_insert(0);
                *cnt = cnt.saturating_add(1);
                if *cnt == 300 {
                    state.hot_pair_logged = state.hot_pair_logged.saturating_add(1);
                    let src_exe = crate::darwin::vpm_proc::executable_of(sender.pid);
                    let dst_exe = crate::darwin::vpm_proc::executable_of(dest_pid);
                    let svc = state
                        .port_lookup_names
                        .get(&remote_binding.global_id)
                        .or_else(|| state.pending_lookups.get(&remote_binding.global_id))
                        .map(String::as_str)
                        .unwrap_or("?");
                    let end = bytes.len().min(192);
                    let mut ascii = String::with_capacity(end.saturating_sub(24));
                    for &b in bytes.get(24..end).unwrap_or(&[]) {
                        ascii.push(if (0x20..=0x7e).contains(&b) {
                            b as char
                        } else {
                            '.'
                        });
                    }
                    crate::darwin::xpc::console_line(
                        sender,
                        format_args!(
                            "SimMachHotPair: pid={}({}) -> pid={}({}) id=0x{:x} port=0x{:x} svc={} len={} ascii={}",
                            sender.pid,
                            src_exe.rsplit('/').next().unwrap_or(&src_exe),
                            dest_pid,
                            dst_exe.rsplit('/').next().unwrap_or(&dst_exe),
                            msg_id,
                            dest_local_port,
                            svc,
                            bytes.len(),
                            ascii
                        ),
                    );
                }
            }
            if (msg_id == 0x7730_3074 || msg_id == 0x7749_4e74) && first_translated_rx_port != 0 {
                Self::propagate_conn_service_name_locked(
                    &mut state,
                    remote_binding.global_id,
                    dest_pid,
                    first_translated_rx_port,
                );
            }
            if (0x9d64..=0x9dff).contains(&msg_id) && bytes.len() >= 36 {
                let retcode = read_u32(&bytes, 32) as i32;
                if retcode != 0 {
                    crate::darwin::xpc::console_line(
                        sender,
                        format_args!(
                            "SimCARenderReply err: pid={} -> pid={} id=0x{:x} ret={} len={}",
                            sender.pid, dest_pid, msg_id, retcode, bytes.len()
                        ),
                    );
                }
            }
        }
        if dest_pid == 1 && sender.pid > 1 {
            static TO_L_CNT: std::sync::atomic::AtomicU64 =
                std::sync::atomic::AtomicU64::new(0);
            let n = TO_L_CNT.fetch_add(1, Ordering::Relaxed);
            if n >= 2000 && n % 2000 == 0 {
                let msg_id = read_u32(&bytes, 20);
                let svc = bytes
                    .windows(10)
                    .position(|w| w == b"com.apple.")
                    .map(|p| {
                        let slice = &bytes[p..bytes.len().min(p + 64)];
                        let end = slice
                            .iter()
                            .position(|&b| !(0x21..=0x7e).contains(&b))
                            .unwrap_or(slice.len());
                        String::from_utf8_lossy(&slice[..end]).into_owned()
                    })
                    .unwrap_or_else(|| "?".to_string());
                crate::darwin::xpc::console_line(
                    sender,
                    format_args!(
                        "SimToLaunchd pid={} n={} id=0x{:x} len={} svc={}",
                        sender.pid,
                        n,
                        msg_id,
                        bytes.len(),
                        svc
                    ),
                );
            }
        }
        // Generic absent-service storm controller (zero hardcoded service/process
        // names): only throttle lookups for services where `launchd` itself
        // returned `error != 0` with no port > 8 times within a 2s window.
        // Live services (which resolve to a port) always have 0ms delay.
        let (absent_storm_sleep_ms, absent_storm_log): (u64, Option<(String, u32)>) = if dest_pid
            == 1
            && sender.pid > 1
            && bytes.len() >= 48
            && read_u32(&bytes, 20) == 0x4000_0324
        {
            let maybe_name = Self::extract_xpc_payload(&bytes, complex)
                .and_then(crate::xpc::XpcDecoder::parse_root)
                .and_then(|root| {
                    let routine = crate::xpc::XpcDecoder::dictionary_get(root, b"routine")
                        .and_then(crate::xpc::XpcDecoder::integer);
                    if matches!(routine, Some(206 | 805)) {
                        return None;
                    }
                    crate::xpc::XpcDecoder::dictionary_get(root, b"name")
                        .and_then(crate::xpc::XpcDecoder::string)
                        .map(|s| s.trim_end_matches('\0'))
                })
                .filter(|name| !name.is_empty());
            if let Some(svc_name) = maybe_name {
                let mut h: u64 = 0xcbf2_9ce4_8422_2325;
                for &b in svc_name.as_bytes() {
                    h ^= u64::from(b);
                    h = h.wrapping_mul(0x0000_0100_0000_01b3);
                }
                let now = std::time::Instant::now();
                if let Some(&(t, cnt)) = state.absent_lookup_rates.get(&(sender.pid, h)) {
                    if now.duration_since(t).as_secs() < 2 && cnt > 8 {
                        let log = if cnt == 9 || cnt % 50 == 9 {
                            Some((svc_name.to_string(), cnt))
                        } else {
                            None
                        };
                        (200, log)
                    } else {
                        (0, None)
                    }
                } else {
                    (0, None)
                }
            } else {
                (0, None)
            }
        } else {
            (0, None)
        };
        let secd_log_snapshot = if !bytes.is_empty()
            && (sender_role & ROLE_SECURITYD) != 0
            && (dest_role & ROLE_MOBILEACTIVATIOND) != 0
        {
            static SECD_REPLY_LOG_COUNT: std::sync::atomic::AtomicUsize =
                std::sync::atomic::AtomicUsize::new(0);
            if SECD_REPLY_LOG_COUNT.load(Ordering::Relaxed) < 8
                && bytes.windows(b"error".len()).any(|w| w == b"error")
                && SECD_REPLY_LOG_COUNT.fetch_add(1, Ordering::Relaxed) < 8
            {
                let msg_id = read_u32(&bytes, 20);
                let start = bytes
                    .windows(b"NSDescription".len())
                    .position(|w| w == b"NSDescription")
                    .unwrap_or_else(|| bytes.len().min(24));
                let end = bytes.len().min(start + 180);
                Some((msg_id, bytes.len(), bytes[start..end].to_vec()))
            } else {
                None
            }
        } else {
            None
        };
        let delivered = DeliveredMessage {
            dest_port: dest_local_port,
            bytes,
            ool_segments,
            auxiliary: auxiliary.to_vec(),
            sender_pid: sender.pid,
            sender_uid: crate::darwin::vpm_proc::effective_uid(sender),
            sender_tid: sender.thread_id as u32,
        };
        if !receiver.vpm_inbox.push(delivered) {
            Self::rollback_translated_ports_locked(&mut state, receiver, &rollback_ports);
            return Some(0x1000_0004); // MACH_SEND_TIMED_OUT (queue full)
        }
        receiver.workqueue.machport_message_arrived(dest_local_port);
        receiver.workqueue.dispatch_manager_message_arrived();
        receiver.xpc.notify();
        drop(state);
        if let Some((svc_name, cnt)) = absent_storm_log {
            let exe = crate::darwin::vpm_proc::executable_of(sender.pid);
            let short_exe = exe.rsplit('/').next().unwrap_or(&exe);
            crate::darwin::xpc::console_line(
                sender,
                format_args!(
                    "SimAbsentStorm: pid={}({short_exe}) svc={svc_name} count={cnt} sleepMs={absent_storm_sleep_ms}",
                    sender.pid
                ),
            );
        }
        if absent_storm_sleep_ms > 0 {
            if let (Some(leave), Some(enter)) = (sender.wait_leave, sender.wait_enter) {
                unsafe { leave() };
                std::thread::sleep(std::time::Duration::from_millis(absent_storm_sleep_ms));
                unsafe { enter() };
            } else {
                std::thread::sleep(std::time::Duration::from_millis(absent_storm_sleep_ms));
            }
        }
        if let Some((msg_id, total_len, tail_bytes)) = secd_log_snapshot {
            let mut ascii = String::with_capacity(tail_bytes.len());
            for b in tail_bytes {
                ascii.push(if (0x20..=0x7e).contains(&b) {
                    b as char
                } else {
                    '.'
                });
            }
            crate::darwin::xpc::console_line(
                sender,
                format_args!(
                    "SimSecdReply: pid={} -> pid={} id=0x{:x} len={} tail={}",
                    sender.pid, dest_pid, msg_id, total_len, ascii
                ),
            );
        }
        Self::dealloc_sender_ool(sender, &sender_deallocs);
        Some(0)
    }

    /// Wake `EVFILT_PROC` / signal waiters across live virtual processes when a
    /// virtual process forks, execs, or exits (`parent_pid` receives `SIGCHLD` on exit).
    pub fn notify_process_state_change(&self, parent_pid: u32, is_exit: bool) {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        for (&pid, &ptr) in &state.processes {
            if ptr == 0 {
                continue;
            }
            let proc_ref = unsafe { &*(ptr as *const Process) };
            proc_ref.workqueue.dispatch_manager_message_arrived();
            if is_exit && parent_pid != 0 && pid == parent_pid {
                crate::darwin::semwait::notify_signal(proc_ref);
            } else {
                proc_ref.xpc.notify();
            }
        }
    }

    fn ensure_global_port_locked(
        &self,
        state: &mut HubState,
        owner: &Process,
        local_port: u32,
    ) -> Result<GlobalPortId, u32> {
        if let Some(binding) = state.bindings.get(&(owner.pid, local_port)) {
            return Ok(binding.global_id);
        }
        if local_port == 0x103 {
            // IdentityPort::Task — bind to the process's canonical task port so
            // cross-VPM `CARenderServer` `_XRegisterClient` transfers resolve via
            // `pid_for_task` and fire `MACH_NOTIFY_DEAD_NAME` when the client exits.
            let id = if let Some(&existing) = state.task_ports_by_pid.get(&owner.pid) {
                existing
            } else {
                let id = self.alloc_global_id();
                state.ports.insert(
                    id,
                    PortObject {
                        owner_pid: owner.pid,
                        owner_port: 0x103,
                        send_holders: vec![(owner.pid, 0x103)],
                        port_destroyed_notify: None,
                    },
                );
                state.task_ports_by_pid.insert(owner.pid, id);
                state.task_pids_by_port.insert(id, owner.pid);
                id
            };
            state
                .bindings
                .entry((owner.pid, 0x103))
                .or_insert(PortBinding {
                    global_id: id,
                    is_send_once: false,
                });
            if let Some(obj) = state.ports.get_mut(&id) {
                if !obj.send_holders.contains(&(owner.pid, 0x103)) {
                    obj.send_holders.push((owner.pid, 0x103));
                }
            }
            return Ok(id);
        }
        if owner.ports.has_receive(local_port) {
            let id = self.alloc_global_id();
            state.ports.insert(
                id,
                PortObject {
                    owner_pid: owner.pid,
                    owner_port: local_port,
                    send_holders: Vec::new(),
                    port_destroyed_notify: None,
                },
            );
            state.bindings.insert(
                (owner.pid, local_port),
                PortBinding {
                    global_id: id,
                    is_send_once: false,
                },
            );
            return Ok(id);
        }
        // Kernel/service send rights (e.g. Host, Task, IOKit object ports) have
        // `has_send` without a local receive right; promote them into a kernel-owned
        // global port object so passing them across XPC/MIG never fails with
        // `MACH_SEND_INVALID_RIGHT` (0x1000000a).
        if owner.ports.has_send(local_port) {
            let id = self.alloc_global_id();
            state.ports.insert(
                id,
                PortObject {
                    owner_pid: 0,
                    owner_port: 0,
                    send_holders: vec![(owner.pid, local_port)],
                    port_destroyed_notify: None,
                },
            );
            state.bindings.insert(
                (owner.pid, local_port),
                PortBinding {
                    global_id: id,
                    is_send_once: false,
                },
            );
            return Ok(id);
        }
        if let Some(target) = owner.ports.send_once_target(local_port) {
            return self.ensure_global_port_locked(state, owner, target);
        }
        Err(MACH_SEND_INVALID_RIGHT)
    }

    fn rollback_translated_ports_locked(
        state: &mut HubState,
        receiver: &Process,
        created: &[(GlobalPortId, u32)],
    ) {
        for &(gid, port) in created.iter().rev() {
            state.bindings.remove(&(receiver.pid, port));
            if let Some(obj) = state.ports.get_mut(&gid) {
                obj.send_holders
                    .retain(|&(p, n)| !(p == receiver.pid && n == port));
            }
            if !receiver.ports.discard_send_once(port) {
                let _ = receiver.ports.deallocate(port);
            }
        }
    }

    fn translate_port_right_locked_tracked(
        &self,
        state: &mut HubState,
        sender: &Process,
        receiver: &Process,
        sender_port: u32,
        disposition: u32,
        rollback: &mut Vec<(GlobalPortId, u32)>,
    ) -> Result<(u32, u32), u32> {
        self.translate_port_right_locked_impl(
            state,
            sender,
            receiver,
            sender_port,
            disposition,
            Some(rollback),
        )
    }

    fn translate_port_right_locked(
        &self,
        state: &mut HubState,
        sender: &Process,
        receiver: &Process,
        sender_port: u32,
        disposition: u32,
    ) -> Result<(u32, u32), u32> {
        self.translate_port_right_locked_impl(state, sender, receiver, sender_port, disposition, None)
    }

    fn translate_port_right_locked_impl(
        &self,
        state: &mut HubState,
        sender: &Process,
        receiver: &Process,
        sender_port: u32,
        disposition: u32,
        mut created_rx: Option<&mut Vec<(GlobalPortId, u32)>>,
    ) -> Result<(u32, u32), u32> {
        // XNU `ipc_kmsg_copyin_port_descriptor`: `!MACH_PORT_VALID(name)`
        // (`MACH_PORT_NULL = 0` and `MACH_PORT_DEAD = 0xffff_ffff`) bypasses
        // `ipc_object_copyin` and passes straight through with `copyin_type(disp)`.
        if sender_port == 0 {
            return Ok((0, copyin_result_disposition(disposition).unwrap_or(0)));
        }
        if sender_port == u32::MAX {
            let out_disp =
                copyin_result_disposition(disposition).ok_or(MACH_SEND_INVALID_RIGHT)?;
            return Ok((if out_disp == 0 { 0 } else { u32::MAX }, out_disp));
        }
        // XNU `MACH_MSG_TYPE_DISPOSE_*`: consume sender's right and deliver NULL.
        if matches!(
            disposition,
            MACH_MSG_TYPE_DISPOSE_RECEIVE
                | MACH_MSG_TYPE_DISPOSE_SEND
                | MACH_MSG_TYPE_DISPOSE_SEND_ONCE
        ) {
            match disposition {
                MACH_MSG_TYPE_DISPOSE_RECEIVE => {
                    let _ = sender.ports.destroy(sender_port);
                }
                MACH_MSG_TYPE_DISPOSE_SEND => {
                    let _ = sender.ports.deallocate(sender_port);
                }
                MACH_MSG_TYPE_DISPOSE_SEND_ONCE => {
                    let _ = sender.ports.deallocate(sender_port);
                }
                _ => {}
            }
            return Ok((0, 0));
        }
        // XNU `ipc_object_copyin` (`IPC_OBJECT_COPYIN_FLAGS_DEADOK`): sending a
        // `DEAD_NAME` entry with `COPY_SEND`, `MOVE_SEND`, or `MOVE_SEND_ONCE`
        // succeeds and copies out to the receiver as `MACH_PORT_DEAD` (`u32::MAX`).
        if matches!(
            disposition,
            MACH_MSG_TYPE_COPY_SEND | MACH_MSG_TYPE_MOVE_SEND | MACH_MSG_TYPE_MOVE_SEND_ONCE
        ) && sender.ports.port_type(sender_port) == Ok(MACH_PORT_TYPE_DEAD_NAME)
        {
            if matches!(
                disposition,
                MACH_MSG_TYPE_MOVE_SEND | MACH_MSG_TYPE_MOVE_SEND_ONCE
            ) {
                let _ = sender.ports.modify_dead_name_refs(sender_port, -1);
            }
            let out_disp = copyin_result_disposition(disposition).unwrap_or(MACH_MSG_TYPE_MOVE_SEND);
            return Ok((u32::MAX, out_disp));
        }
        let res = match disposition {
            MACH_MSG_TYPE_MOVE_RECEIVE => {
                if !sender.ports.has_receive(sender_port) {
                    return Err(MACH_SEND_INVALID_RIGHT);
                }
                if sender.pid == receiver.pid {
                    let _ = self.ensure_global_port_locked(state, sender, sender_port)?;
                    return Ok((sender_port, MACH_MSG_TYPE_MOVE_RECEIVE));
                }
                let global_id = self.ensure_global_port_locked(state, sender, sender_port)?;
                let new_recv = Self::allocate_or_upgrade_receive_locked(state, global_id, receiver)
                    .ok_or(MACH_SEND_INVALID_DEST)?;
                // Transfer receive ownership to receiver. If sender still holds
                // send refs to this port, keep its binding pointing to `global_id`
                // so future sends route to the new owner!
                sender.ports.revoke_receive_keep_send(sender_port);
                let sender_kept_send = sender.ports.has_send(sender_port);
                if !sender_kept_send {
                    state.bindings.remove(&(sender.pid, sender_port));
                }
                if let Some(obj) = state.ports.get_mut(&global_id) {
                    obj.owner_pid = receiver.pid;
                    obj.owner_port = new_recv;
                    if sender_kept_send
                        && !obj.send_holders.contains(&(sender.pid, sender_port))
                    {
                        obj.send_holders.push((sender.pid, sender_port));
                    }
                }
                // Drain already-queued VPM messages before modifying bindings, re-translate
                // every embedded reply/descriptor port right from `sender` (e.g. `launchd`)
                // into `receiver` (e.g. checked-in daemon), and wake `receiver`!
                let drained = sender.vpm_inbox.drain_for_port(sender_port);
                let had_queued = !drained.is_empty();
                for mut queued in drained {
                    self.retranslate_queued_message_locked(
                        state,
                        sender,
                        receiver,
                        &mut queued,
                        new_recv,
                    );
                    let _ = receiver.vpm_inbox.push(queued);
                }
                if had_queued {
                    receiver.workqueue.machport_message_arrived(new_recv);
                    receiver.xpc.notify();
                }
                Ok((new_recv, MACH_MSG_TYPE_MOVE_RECEIVE))
            }
            MACH_MSG_TYPE_MAKE_SEND | MACH_MSG_TYPE_COPY_SEND | MACH_MSG_TYPE_MOVE_SEND => {
                let global_id = self.ensure_global_port_locked(state, sender, sender_port)?;
                let Some(obj) = state.ports.get_mut(&global_id) else {
                    return Err(MACH_SEND_INVALID_RIGHT);
                };
                let target_port = if obj.owner_pid == receiver.pid {
                    let p = obj.owner_port;
                    receiver.ports.acquire_send(p);
                    p
                } else if let Some(&(_, existing)) = obj.send_holders.iter().find(|&&(p, n)| {
                    p == receiver.pid
                        && state
                            .bindings
                            .get(&(p, n))
                            .is_some_and(|b| b.global_id == global_id && !b.is_send_once)
                        && receiver.ports.has_send(n)
                }) {
                    receiver.ports.acquire_send(existing);
                    existing
                } else {
                    let new_send = receiver
                        .ports
                        .construct_send()
                        .ok_or(MACH_SEND_INVALID_DEST)?;
                    crate::darwin::iokit_sim::remove_port(receiver.pid, new_send);
                    obj.send_holders.push((receiver.pid, new_send));
                    state.bindings.insert(
                        (receiver.pid, new_send),
                        PortBinding {
                            global_id,
                            is_send_once: false,
                        },
                    );
                    if let Some(ref mut list) = created_rx {
                        list.push((global_id, new_send));
                    }
                    new_send
                };
                if disposition == MACH_MSG_TYPE_MOVE_SEND {
                    let _ = sender.ports.deallocate(sender_port);
                    if !sender.ports.has_send(sender_port) && !sender.ports.has_receive(sender_port)
                    {
                        state.bindings.remove(&(sender.pid, sender_port));
                        if let Some(o) = state.ports.get_mut(&global_id) {
                            o.send_holders
                                .retain(|&(p, n)| !(p == sender.pid && n == sender_port));
                        }
                    }
                }
                Ok((target_port, MACH_MSG_TYPE_MOVE_SEND))
            }
            MACH_MSG_TYPE_MAKE_SEND_ONCE | MACH_MSG_TYPE_MOVE_SEND_ONCE => {
                let global_id = self.ensure_global_port_locked(state, sender, sender_port)?;
                let new_so = receiver
                    .ports
                    .allocate_external_send_once()
                    .ok_or(MACH_SEND_INVALID_DEST)?;
                crate::darwin::iokit_sim::remove_port(receiver.pid, new_so);
                if let Some(obj) = state.ports.get_mut(&global_id) {
                    obj.send_holders.push((receiver.pid, new_so));
                }
                state.bindings.insert(
                    (receiver.pid, new_so),
                    PortBinding {
                        global_id,
                        is_send_once: true,
                    },
                );
                if let Some(ref mut list) = created_rx {
                    list.push((global_id, new_so));
                }
                if disposition == MACH_MSG_TYPE_MOVE_SEND_ONCE {
                    if sender.ports.send_once_target(sender_port).is_some() {
                        state.bindings.remove(&(sender.pid, sender_port));
                        if let Some(o) = state.ports.get_mut(&global_id) {
                            o.send_holders
                                .retain(|&(p, n)| !(p == sender.pid && n == sender_port));
                        }
                        let _ = sender.ports.discard_send_once(sender_port);
                    } else if sender.ports.has_receive(sender_port)
                        && state
                            .bindings
                            .get(&(sender.pid, sender_port))
                            .is_none_or(|b| !b.is_send_once)
                    {
                        let _ = sender.ports.consume_self_send_once(sender_port);
                    } else {
                        state.bindings.remove(&(sender.pid, sender_port));
                        if let Some(o) = state.ports.get_mut(&global_id) {
                            o.send_holders
                                .retain(|&(p, n)| !(p == sender.pid && n == sender_port));
                        }
                        let _ = sender.ports.deallocate(sender_port);
                    }
                }
                Ok((new_so, MACH_MSG_TYPE_MOVE_SEND_ONCE))
            }
            _ => Err(MACH_SEND_INVALID_RIGHT),
        };
        if let Err(err) = res {
            crate::darwin::xpc::console_line(
                sender,
                format_args!(
                    "SimMachRightErr: pid={} -> pid={} port=0x{:x} disp={} ptype={:?} err=0x{:x}",
                    sender.pid,
                    receiver.pid,
                    sender_port,
                    disposition,
                    sender.ports.port_type(sender_port),
                    err
                ),
            );
        }
        res
    }

    fn propagate_conn_service_name_locked(
        state: &mut HubState,
        parent_gid: GlobalPortId,
        dest_pid: u32,
        child_rx_port: u32,
    ) {
        if let Some(parent_svc) = state.port_lookup_names.get(&parent_gid).cloned() {
            let child_gid = state
                .bindings
                .get(&(dest_pid, child_rx_port))
                .map(|b| b.global_id)
                .or_else(|| {
                    state.ports.iter().find_map(|(&gid, obj)| {
                        (obj.owner_pid == dest_pid && obj.owner_port == child_rx_port)
                            .then_some(gid)
                    })
                });
            if let Some(child_gid) = child_gid {
                state
                    .port_lookup_names
                    .entry(child_gid)
                    .or_insert_with(|| format!("conn:{parent_svc}"));
            }
        }
    }

    fn retranslate_queued_message_locked(
        &self,
        state: &mut HubState,
        old_owner: &Process,
        new_owner: &Process,
        queued: &mut DeliveredMessage,
        new_recv: u32,
    ) {
        queued.dest_port = new_recv;
        if queued.bytes.len() < 24 {
            return;
        }
        write_u32(&mut queued.bytes, 12, new_recv);
        let bits = read_u32(&queued.bytes, 0);
        let remote_disp = bits & 0x1f;
        let complex = bits & MACH_MSGH_BITS_COMPLEX != 0;
        let remote_port = read_u32(&queued.bytes, 8);
        if remote_port != 0 && remote_disp != 0 {
            match self.translate_port_right_locked(
                state,
                old_owner,
                new_owner,
                remote_port,
                remote_disp,
            ) {
                Ok((new_remote, new_disp)) => {
                    let updated_bits = (bits & !0x1f) | (new_disp & 0x1f);
                    write_u32(&mut queued.bytes, 0, updated_bits);
                    write_u32(&mut queued.bytes, 8, new_remote);
                }
                Err(_) => {
                    write_u32(&mut queued.bytes, 0, bits & !0x1f);
                    write_u32(&mut queued.bytes, 8, 0);
                }
            }
        }
        if !complex || queued.bytes.len() < 28 {
            return;
        }
        let desc_count = read_u32(&queued.bytes, 24) as usize;
        let mut offset = 28usize;
        for _ in 0..desc_count {
            if offset + 12 > queued.bytes.len() {
                break;
            }
            let desc_type = queued.bytes[offset + 11];
            match desc_type {
                MACH_MSG_PORT_DESCRIPTOR => {
                    let p_name = read_u32(&queued.bytes, offset);
                    let p_disp = u32::from(queued.bytes[offset + 10]);
                    if p_name != 0 && p_disp != 0 {
                        if let Ok((new_name, new_disp)) = self.translate_port_right_locked(
                            state, old_owner, new_owner, p_name, p_disp,
                        ) {
                            write_u32(&mut queued.bytes, offset, new_name);
                            queued.bytes[offset + 10] = new_disp as u8;
                        } else {
                            write_u32(&mut queued.bytes, offset, 0);
                        }
                    }
                    offset += 12;
                }
                MACH_MSG_GUARDED_PORT_DESCRIPTOR => {
                    if offset + 16 > queued.bytes.len() {
                        break;
                    }
                    let p_name = read_u32(&queued.bytes, offset + 12);
                    let p_disp = u32::from(queued.bytes[offset + 10]);
                    if p_name != 0 && p_disp != 0 {
                        if let Ok((new_name, new_disp)) = self.translate_port_right_locked(
                            state, old_owner, new_owner, p_name, p_disp,
                        ) {
                            write_u32(&mut queued.bytes, offset + 12, new_name);
                            queued.bytes[offset + 10] = new_disp as u8;
                        } else {
                            write_u32(&mut queued.bytes, offset + 12, 0);
                        }
                    }
                    offset += 16;
                }
                MACH_MSG_OOL_DESCRIPTOR | MACH_MSG_OOL_VOLATILE_DESCRIPTOR => {
                    if offset + 16 > queued.bytes.len() {
                        break;
                    }
                    offset += 16;
                }
                MACH_MSG_OOL_PORTS_DESCRIPTOR => {
                    if offset + 16 > queued.bytes.len() {
                        break;
                    }
                    let p_disp = u32::from(queued.bytes[offset + 10]);
                    let count = read_u32(&queued.bytes, offset + 12) as usize;
                    if let Some(seg_idx) = queued
                        .ool_segments
                        .iter()
                        .position(|s| s.descriptor_address_offset == offset)
                    {
                        let mut out_disp = p_disp;
                        for i in 0..count {
                            if (i + 1) * 4 > queued.ool_segments[seg_idx].data.len() {
                                break;
                            }
                            let p_name = read_u32(&queued.ool_segments[seg_idx].data, i * 4);
                            if p_name != 0 && p_disp != 0 {
                                if let Ok((new_name, new_disp)) = self.translate_port_right_locked(
                                    state, old_owner, new_owner, p_name, p_disp,
                                ) {
                                    write_u32(&mut queued.ool_segments[seg_idx].data, i * 4, new_name);
                                    out_disp = new_disp;
                                } else {
                                    write_u32(&mut queued.ool_segments[seg_idx].data, i * 4, 0);
                                }
                            }
                        }
                        queued.bytes[offset + 10] = out_disp as u8;
                    }
                    offset += 16;
                }
                _ => break,
            }
        }
    }
}

#[inline]
fn read_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap_or([0; 4]))
}

#[inline]
fn read_u64(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap_or([0; 8]))
}

#[inline]
fn write_u32(bytes: &mut [u8], at: usize, val: u32) {
    if at + 4 <= bytes.len() {
        bytes[at..at + 4].copy_from_slice(&val.to_le_bytes());
    }
}

#[inline]
fn write_u64(bytes: &mut [u8], at: usize, val: u64) {
    if at + 8 <= bytes.len() {
        bytes[at..at + 8].copy_from_slice(&val.to_le_bytes());
    }
}

pub(crate) fn format_services_report(filter: Option<&str>) -> String {
    let hub = MachHub::global();
    let state = hub.inner.lock().unwrap_or_else(|e| e.into_inner());
    let mut rows: Vec<(String, u32, String)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for (gid, name) in &state.port_lookup_names {
        if let Some(f) = filter {
            if !name.contains(f) {
                continue;
            }
        }
        if !seen.insert(name.clone()) {
            continue;
        }
        let owner_pid = state.ports.get(gid).map(|p| p.owner_pid).unwrap_or(0);
        let kind = if let Some(nk) = state.native_port_kinds.get(gid) {
            format!("native:{nk:?}")
        } else if state.parked_ports.contains(gid) {
            "parked".to_string()
        } else {
            "live".to_string()
        };
        rows.push((name.clone(), owner_pid, kind));
    }
    for (name, gid) in &state.parked_services {
        if let Some(f) = filter {
            if !name.contains(f) {
                continue;
            }
        }
        if !seen.insert(name.clone()) {
            continue;
        }
        let kind = state
            .native_port_kinds
            .get(gid)
            .map(|nk| format!("native:{nk:?}"))
            .unwrap_or_else(|| "parked".to_string());
        rows.push((name.clone(), 0, kind));
    }
    drop(state);
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = format!("{:<6} {:<16} {}\n", "PID", "KIND", "SERVICE");
    for (name, pid, kind) in &rows {
        let exe = if *pid > 0 {
            let e = crate::darwin::vpm_proc::executable_of(*pid);
            let leaf = e.rsplit('/').next().unwrap_or(&e);
            format!("{kind}({leaf})")
        } else {
            kind.clone()
        };
        out.push_str(&format!("{:<6} {:<24} {}\n", pid, exe, name));
    }
    out.push_str(&format!("Total: {} services\n", rows.len()));
    out
}

pub(crate) fn format_ports_report(pid_filter: Option<u32>) -> String {
    let hub = MachHub::global();
    let state = hub.inner.lock().unwrap_or_else(|e| e.into_inner());
    let mut by_pid: std::collections::BTreeMap<u32, (usize, usize)> =
        std::collections::BTreeMap::new();
    for port in state.ports.values() {
        by_pid.entry(port.owner_pid).or_default().0 += 1;
        for &(holder_pid, _) in &port.send_holders {
            by_pid.entry(holder_pid).or_default().1 += 1;
        }
    }
    let pending: Vec<(u64, String)> = state
        .pending_lookups
        .iter()
        .map(|(&gid, name)| (gid.0, name.clone()))
        .collect();
    let mut detail_ports: Vec<(u64, u32, usize, String)> = Vec::new();
    if let Some(pid) = pid_filter {
        for (&gid, port) in &state.ports {
            if port.owner_pid == pid {
                let svc = state
                    .port_lookup_names
                    .get(&gid)
                    .cloned()
                    .unwrap_or_default();
                detail_ports.push((gid.0, port.owner_port, port.send_holders.len(), svc));
            }
        }
        detail_ports.sort_by_key(|x| x.1);
    }
    let total_ports = state.ports.len();
    let total_bindings = state.bindings.len();
    drop(state);

    let mut out = String::new();
    if let Some(pid) = pid_filter {
        let exe = crate::darwin::vpm_proc::executable_of(pid);
        out.push_str(&format!(
            "PID {pid} ({exe}): {} owned receive ports\n",
            detail_ports.len()
        ));
        out.push_str(&format!(
            "{:<10} {:<10} {:<8} {}\n",
            "LOCAL", "GLOBAL", "SENDERS", "SERVICE"
        ));
        for (gid, local, senders, svc) in detail_ports.iter().take(64) {
            out.push_str(&format!(
                "0x{:<8x} 0x{:<8x} {:<8} {}\n",
                local, gid, senders, svc
            ));
        }
        if detail_ports.len() > 64 {
            out.push_str(&format!("... ({} more)\n", detail_ports.len() - 64));
        }
    } else {
        out.push_str(&format!(
            "MachHub: {} global ports, {} bindings, {} pending lookups\n",
            total_ports,
            total_bindings,
            pending.len()
        ));
        out.push_str(&format!("{:<6} {:<8} {:<8} {}\n", "PID", "RX", "TX", "EXE"));
        for (pid, (rx, tx)) in &by_pid {
            let exe = if *pid == 0 {
                "<kernel>".to_string()
            } else {
                let e = crate::darwin::vpm_proc::executable_of(*pid);
                e.rsplit('/').next().unwrap_or(&e).to_string()
            };
            out.push_str(&format!("{:<6} {:<8} {:<8} {}\n", pid, rx, tx, exe));
        }
        if !pending.is_empty() {
            out.push_str("\nPending launchd lookups:\n");
            for (gid, name) in pending.iter().take(20) {
                out.push_str(&format!("  reply_gid=0x{gid:x} {name}\n"));
            }
        }
    }
    out
}

pub(crate) fn format_storms_report() -> String {
    let hub = MachHub::global();
    let state = hub.inner.lock().unwrap_or_else(|e| e.into_inner());
    let now = std::time::Instant::now();
    let mut rows: Vec<(u32, u64, u32, u128)> = state
        .absent_lookup_rates
        .iter()
        .map(|(&(pid, hash), &(started, count))| {
            (pid, hash, count, now.saturating_duration_since(started).as_millis())
        })
        .collect();
    drop(state);
    rows.sort_by(|a, b| b.2.cmp(&a.2));
    if rows.is_empty() {
        return "No absent-service lookup storms recorded.\n".to_string();
    }
    let mut out = format!("{:<6} {:<8} {:<10} {:<18} {}\n", "PID", "COUNT", "AGE_MS", "HASH", "EXE");
    for (pid, hash, count, age_ms) in rows.iter().take(40) {
        let exe = crate::darwin::vpm_proc::executable_of(*pid);
        let leaf = exe.rsplit('/').next().unwrap_or(&exe);
        out.push_str(&format!(
            "{:<6} {:<8} {:<10} 0x{:016x} {}\n",
            pid, count, age_ms, hash, leaf
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::darwin::TrapFrame;
    use std::ffi::c_void;

    struct FakeVm {
        mem: Vec<u8>,
        next_alloc: u64,
    }

    impl FakeVm {
        fn new() -> Self {
            Self {
                mem: vec![0u8; 256 * 1024],
                next_alloc: 65536,
            }
        }
    }

    unsafe extern "C" fn copy_in(ctx: *const c_void, addr: u64, out: *mut u8, len: usize) -> u32 {
        let vm = &*(ctx as *const FakeVm);
        let a = addr as usize;
        if a + len > vm.mem.len() {
            return 14;
        }
        std::ptr::copy_nonoverlapping(vm.mem.as_ptr().add(a), out, len);
        0
    }

    unsafe extern "C" fn copy_out(ctx: *const c_void, addr: u64, data: *const u8, len: usize) -> u32 {
        let vm = &mut *(ctx as *mut FakeVm);
        let a = addr as usize;
        if a + len > vm.mem.len() {
            return 14;
        }
        std::ptr::copy_nonoverlapping(data, vm.mem.as_mut_ptr().add(a), len);
        0
    }

    unsafe extern "C" fn vm_map(
        ctx: *const c_void,
        addr_out: *mut u64,
        size: u64,
        _mask: u64,
        _flags: u32,
        _prot: u32,
    ) -> u32 {
        let vm = &mut *(ctx as *mut FakeVm);
        let aligned = (vm.next_alloc + 0x3fff) & !0x3fff;
        if (aligned + size) as usize > vm.mem.len() {
            return 3;
        }
        vm.next_alloc = aligned + size;
        *addr_out = aligned;
        0
    }

    unsafe extern "C" fn vm_dealloc(_ctx: *const c_void, _addr: u64, _size: u64) -> u32 {
        0
    }

    fn make_virtual_process(
        pid: u32,
        hub: Arc<MachHub>,
        vm: &mut FakeVm,
    ) -> Box<Process> {
        let mut p = Box::new(Process::new_with_hub(pid, 1, u64::from(pid) * 10, hub.clone()));
        p.host_context = (vm as *mut FakeVm).cast();
        p.copy_in = Some(copy_in);
        p.copy_out = Some(copy_out);
        p.vm_map = Some(vm_map);
        p.vm_deallocate = Some(vm_dealloc);
        unsafe { hub.register_process(&*p as *const Process) };
        p
    }

    #[test]
    fn vpm_checkin_lookup_and_request_reply_roundtrip() {
        let hub = Arc::new(MachHub::new());
        let mut server_vm = FakeVm::new();
        let mut client_vm = FakeVm::new();
        let server = make_virtual_process(2001, hub.clone(), &mut server_vm);
        let client = make_virtual_process(2002, hub.clone(), &mut client_vm);

        // 1. Server (e.g. druid) checks in a Mach service.
        let server_recv = hub
            .check_in_service(&server, "com.apple.DragUI.druid.source")
            .expect("check_in");
        assert!(server.ports.has_receive(server_recv));

        // 2. Client (e.g. SpringBoardHome) looks up the service and receives a send right.
        let client_send = hub
            .lookup_service(&client, "com.apple.DragUI.druid.source")
            .expect("lookup");
        assert!(client.ports.has_send(client_send));
        assert!(hub.is_remote_port(client.pid, client_send));

        // 3. Client sends a Mach request with a MAKE_SEND_ONCE reply port + payload.
        let client_reply = client.ports.construct(0).expect("reply port");
        let req_addr = 4096usize;
        let payload = b"DRAG_BEGIN_HELLO";
        let req_len = 24 + payload.len();
        write_u32(&mut client_vm.mem, req_addr, 0x1513); // remote=COPY_SEND(19), local=MAKE_SEND_ONCE(21)
        write_u32(&mut client_vm.mem, req_addr + 4, req_len as u32);
        write_u32(&mut client_vm.mem, req_addr + 8, client_send);
        write_u32(&mut client_vm.mem, req_addr + 12, client_reply);
        write_u32(&mut client_vm.mem, req_addr + 20, 0x4000_0001);
        client_vm.mem[req_addr + 24..req_addr + req_len].copy_from_slice(payload);

        let routed = hub.try_route_send(&client, req_addr as u64, req_len, &[]);
        assert_eq!(routed, Some(0));

        // 4. Server receives the message via mach_msg2 receive path with audit trailer.
        let srv_buf = 8192u64;
        let mut rx_frame = TrapFrame {
            number: -47,
            arguments: [
                srv_buf,
                2 | (3u64 << 24) | 0x100, // MACH_RCV_MSG | TRAILER_AUDIT(3) | TIMEOUT
                0,
                0,
                0,
                u64::from(server_recv) << 32,
                512,
                0,
            ],
            ..Default::default()
        };
        assert!(server.dispatch(&mut rx_frame));
        assert_eq!(rx_frame.result[0], 0);
        let rx_bits = read_u32(&server_vm.mem, srv_buf as usize);
        let rx_reply_port = read_u32(&server_vm.mem, srv_buf as usize + 8);
        let rx_dest_port = read_u32(&server_vm.mem, srv_buf as usize + 12);
        let rx_id = read_u32(&server_vm.mem, srv_buf as usize + 20);
        assert_eq!(rx_bits, 0x1112); // local=MOVE_SEND(17), remote=MOVE_SEND_ONCE(18)
        assert_ne!(rx_reply_port, 0);
        assert_eq!(rx_dest_port, server_recv);
        assert_eq!(rx_id, 0x4000_0001);
        assert_eq!(
            &server_vm.mem[srv_buf as usize + 24..srv_buf as usize + req_len],
            payload
        );
        // Verify audit trailer stamped client's real virtual PID (2002)!
        let trailer_pid = read_u32(&server_vm.mem, srv_buf as usize + req_len + 40);
        assert_eq!(trailer_pid, 2002);

        // 5. Server sends reply back to the translated send-once reply port.
        let rep_addr = 12288usize;
        let rep_body = b"DRAG_ACCEPTED_OK";
        let rep_len = 24 + rep_body.len();
        write_u32(&mut server_vm.mem, rep_addr, 0x0012); // remote=MOVE_SEND_ONCE(18)
        write_u32(&mut server_vm.mem, rep_addr + 4, rep_len as u32);
        write_u32(&mut server_vm.mem, rep_addr + 8, rx_reply_port);
        write_u32(&mut server_vm.mem, rep_addr + 12, 0);
        write_u32(&mut server_vm.mem, rep_addr + 20, 0x3000_0000);
        server_vm.mem[rep_addr + 24..rep_addr + rep_len].copy_from_slice(rep_body);

        assert_eq!(hub.try_route_send(&server, rep_addr as u64, rep_len, &[]), Some(0));
        // Send-once right must be consumed after one reply!
        assert!(!hub.is_remote_port(server.pid, rx_reply_port));

        // 6. Client receives the reply on its original reply port with server's virtual PID (2001)!
        let cli_buf = 16384u64;
        let mut cli_rx = TrapFrame {
            number: -47,
            arguments: [
                cli_buf,
                2 | (3u64 << 24) | 0x100,
                0,
                0,
                0,
                u64::from(client_reply) << 32,
                512,
                0,
            ],
            ..Default::default()
        };
        assert!(client.dispatch(&mut cli_rx));
        assert_eq!(cli_rx.result[0], 0);
        assert_eq!(read_u32(&client_vm.mem, cli_buf as usize), 0x1200);
        assert_eq!(read_u32(&client_vm.mem, cli_buf as usize + 12), client_reply);
        assert_eq!(
            &client_vm.mem[cli_buf as usize + 24..cli_buf as usize + rep_len],
            rep_body
        );
        let rep_pid = read_u32(&client_vm.mem, cli_buf as usize + rep_len + 40);
        assert_eq!(rep_pid, 2001);
    }

    #[test]
    fn vpm_xpc_w00t_move_receive_and_ool_transfer() {
        let hub = Arc::new(MachHub::new());
        let mut server_vm = FakeVm::new();
        let mut client_vm = FakeVm::new();
        let server = make_virtual_process(3001, hub.clone(), &mut server_vm);
        let client = make_virtual_process(3002, hub.clone(), &mut client_vm);

        let srv_service = hub.check_in_service(&server, "com.apple.chrono.test").unwrap();
        let cli_service = hub.lookup_service(&client, "com.apple.chrono.test").unwrap();

        // Client simulates libxpc "w00t" handshake:
        //   d0 = MOVE_RECEIVE(16) of peer_req (client keeps send ref!)
        //   d1 = MAKE_SEND(20) of peer_rep (client keeps receive right!)
        let peer_req = client.ports.construct(0x10).unwrap(); // RECEIVE + SEND
        let peer_rep = client.ports.construct(0).unwrap();    // RECEIVE only
        let woot_addr = 4096usize;
        write_u32(&mut client_vm.mem, woot_addr, 0x8000_0013); // COMPLEX | COPY_SEND
        write_u32(&mut client_vm.mem, woot_addr + 4, 52);
        write_u32(&mut client_vm.mem, woot_addr + 8, cli_service);
        write_u32(&mut client_vm.mem, woot_addr + 20, 0x7730_3074); // "w00t"
        write_u32(&mut client_vm.mem, woot_addr + 24, 2); // 2 descriptors
        // d0: MOVE_RECEIVE(16), type 0
        write_u32(&mut client_vm.mem, woot_addr + 28, peer_req);
        write_u32(&mut client_vm.mem, woot_addr + 36, 16 << 16);
        // d1: MAKE_SEND(20), type 0
        write_u32(&mut client_vm.mem, woot_addr + 40, peer_rep);
        write_u32(&mut client_vm.mem, woot_addr + 48, 20 << 16);

        assert_eq!(hub.try_route_send(&client, woot_addr as u64, 52, &[]), Some(0));
        // Client lost RECEIVE on peer_req, kept SEND, and it now routes to server!
        assert!(!client.ports.has_receive(peer_req));
        assert!(client.ports.has_send(peer_req));
        assert!(hub.is_remote_port(client.pid, peer_req));

        // Server receives "w00t" and gets the transferred receive right + peer send right!
        let srv_msg = server.vpm_inbox.pop_matching(&server.ports, srv_service).unwrap();
        let srv_peer_req = read_u32(&srv_msg.bytes, 28);
        let srv_peer_rep = read_u32(&srv_msg.bytes, 40);
        assert!(server.ports.has_receive(srv_peer_req));
        assert_eq!(srv_msg.bytes[38], 16); // MOVE_RECEIVE
        assert!(server.ports.has_send(srv_peer_rep));
        assert_eq!(srv_msg.bytes[50], 17); // MOVE_SEND

        // Now Client sends an OOL payload over the newly established per-client `peer_req`!
        let ool_src = 20000usize;
        let ool_payload = b"REAL_WIDGET_TIMELINE_DATA_1234567890";
        client_vm.mem[ool_src..ool_src + ool_payload.len()].copy_from_slice(ool_payload);
        let msg_addr = 8192usize;
        write_u32(&mut client_vm.mem, msg_addr, 0x8000_0013);
        write_u32(&mut client_vm.mem, msg_addr + 4, 44);
        write_u32(&mut client_vm.mem, msg_addr + 8, peer_req);
        write_u32(&mut client_vm.mem, msg_addr + 20, 0x4000_0000);
        write_u32(&mut client_vm.mem, msg_addr + 24, 1); // 1 OOL descriptor
        write_u64(&mut client_vm.mem, msg_addr + 28, ool_src as u64);
        client_vm.mem[msg_addr + 39] = MACH_MSG_OOL_DESCRIPTOR;
        write_u32(&mut client_vm.mem, msg_addr + 40, ool_payload.len() as u32);

        assert_eq!(hub.try_route_send(&client, msg_addr as u64, 44, &[]), Some(0));

        // Server receives OOL message via mach_msg2 -> OOL buffer is auto-mapped in server_vm!
        let rx_addr = 12288u64;
        let mut rx = TrapFrame {
            number: -47,
            arguments: [
                rx_addr,
                2 | 0x100,
                0,
                0,
                0,
                u64::from(srv_peer_req) << 32,
                512,
                0,
            ],
            ..Default::default()
        };
        assert!(server.dispatch(&mut rx));
        assert_eq!(rx.result[0], 0);
        let mapped_ool = read_u64(&server_vm.mem, rx_addr as usize + 28) as usize;
        assert!(mapped_ool >= 65536);
        assert_eq!(
            &server_vm.mem[mapped_ool..mapped_ool + ool_payload.len()],
            ool_payload
        );
    }

    #[test]
    fn abort_service_activation_wakes_lookup_and_fails_fast_during_cooldown() {
        let hub = Arc::new(MachHub::new());
        let spawn_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let spawn_calls_clone = spawn_calls.clone();
        let hub_clone = hub.clone();
        hub.set_on_demand_spawner(Some(Arc::new(move |svc| {
            spawn_calls_clone.fetch_add(1, Ordering::SeqCst);
            let h = hub_clone.clone();
            let s = svc.to_string();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(20));
                h.abort_service_activation(&s);
            });
            true
        })));

        let client = Process::new(77, 1, 2);
        let t0 = Instant::now();
        assert_eq!(hub.lookup_service(&client, "com.apple.lsd.open"), None);
        assert!(
            t0.elapsed() < Duration::from_millis(500),
            "aborted daemon should wake lookup_service immediately, took {:?}",
            t0.elapsed()
        );
        assert_eq!(spawn_calls.load(Ordering::SeqCst), 1);

        // Second lookup during cooldown must fail immediately without re-spawning or waiting 3.5s.
        let t1 = Instant::now();
        assert_eq!(hub.lookup_service(&client, "com.apple.lsd.open"), None);
        assert!(t1.elapsed() < Duration::from_millis(50));
        assert_eq!(spawn_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn move_receive_retranslates_queued_reply_and_drop_external_send_once_notifies_caller() {
        let hub = Arc::new(MachHub::new());
        let mut launchd_vm = FakeVm::new();
        let mut client_vm = FakeVm::new();
        let mut daemon_vm = FakeVm::new();
        let launchd = make_virtual_process(1, hub.clone(), &mut launchd_vm);
        let client = make_virtual_process(27, hub.clone(), &mut client_vm);
        let daemon = make_virtual_process(42, hub.clone(), &mut daemon_vm);

        // 1. launchd creates an on-demand MachServices receive port and registers it.
        let svc_port_in_launchd = hub.check_in_service(&launchd, "com.apple.logd").unwrap();
        let daemon_ctrl_in_daemon = hub.check_in_service(&daemon, "com.test.daemon_checkin").unwrap();

        // 2. Client looks up com.apple.logd while launchd still owns its receive right,
        //    and sends a request carrying a MAKE_SEND_ONCE reply port!
        let client_svc_send = hub.lookup_service(&client, "com.apple.logd").unwrap();
        let client_reply_recv = client.ports.construct(0).unwrap();
        let req_addr = 0x1000usize;
        write_u32(
            &mut client_vm.mem,
            req_addr,
            (MACH_MSG_TYPE_MAKE_SEND_ONCE << 8) | MACH_MSG_TYPE_COPY_SEND,
        );
        write_u32(&mut client_vm.mem, req_addr + 4, 28);
        write_u32(&mut client_vm.mem, req_addr + 8, client_svc_send);
        write_u32(&mut client_vm.mem, req_addr + 12, client_reply_recv);
        write_u32(&mut client_vm.mem, req_addr + 20, 0x1234);
        write_u32(&mut client_vm.mem, req_addr + 24, 0xcafe_babe);
        assert_eq!(
            hub.try_route_send(&client, req_addr as u64, 28, &[]),
            Some(0)
        );
        assert_eq!(launchd.vpm_inbox.len(), 1);

        // 3. launchd transfers `svc_port_in_launchd` to `daemon` via MACH_MSG_TYPE_MOVE_RECEIVE
        //    (bootstrap_check_in). The queued client message must move into `daemon`'s inbox AND
        //    have its `msgh_remote_port` re-bound into `daemon`'s port table!
        let launchd_to_daemon = hub.lookup_service(&launchd, "com.test.daemon_checkin").unwrap();
        let xfer_addr = 0x2000usize;
        write_u32(
            &mut launchd_vm.mem,
            xfer_addr,
            MACH_MSGH_BITS_COMPLEX | MACH_MSG_TYPE_COPY_SEND,
        );
        write_u32(&mut launchd_vm.mem, xfer_addr + 4, 40);
        write_u32(&mut launchd_vm.mem, xfer_addr + 8, launchd_to_daemon);
        write_u32(&mut launchd_vm.mem, xfer_addr + 12, 0);
        write_u32(&mut launchd_vm.mem, xfer_addr + 20, 0x4000_02ce);
        write_u32(&mut launchd_vm.mem, xfer_addr + 24, 1); // 1 descriptor
        write_u32(&mut launchd_vm.mem, xfer_addr + 28, svc_port_in_launchd);
        launchd_vm.mem[xfer_addr + 38] = MACH_MSG_TYPE_MOVE_RECEIVE as u8;
        launchd_vm.mem[xfer_addr + 39] = MACH_MSG_PORT_DESCRIPTOR;
        assert_eq!(
            hub.try_route_send(&launchd, xfer_addr as u64, 40, &[]),
            Some(0)
        );

        let checkin_msg = daemon
            .vpm_inbox
            .pop_matching(&daemon.ports, daemon_ctrl_in_daemon)
            .unwrap();
        let moved_svc_recv = read_u32(&checkin_msg.bytes, 28);
        assert!(daemon.ports.has_receive(moved_svc_recv));

        // Pop the pre-queued client message from `moved_svc_recv` in `daemon`!
        let queued_client_msg = daemon
            .vpm_inbox
            .pop_matching(&daemon.ports, moved_svc_recv)
            .unwrap();
        let daemon_reply_so = read_u32(&queued_client_msg.bytes, 8);
        assert_ne!(daemon_reply_so, 0);
        assert!(daemon.ports.has_send(daemon_reply_so));
        assert!(hub.is_remote_port(daemon.pid, daemon_reply_so));

        // 4. Daemon replies using `daemon_reply_so` -> must arrive at `client_reply_recv`!
        let rep_addr = 0x3000usize;
        write_u32(&mut daemon_vm.mem, rep_addr, MACH_MSG_TYPE_MOVE_SEND_ONCE);
        write_u32(&mut daemon_vm.mem, rep_addr + 4, 28);
        write_u32(&mut daemon_vm.mem, rep_addr + 8, daemon_reply_so);
        write_u32(&mut daemon_vm.mem, rep_addr + 20, 0x1234 + 100);
        write_u32(&mut daemon_vm.mem, rep_addr + 24, 0xfeed_face);
        assert_eq!(
            hub.try_route_send(&daemon, rep_addr as u64, 28, &[]),
            Some(0)
        );
        let got_reply = client
            .vpm_inbox
            .pop_matching(&client.ports, client_reply_recv)
            .unwrap();
        assert_eq!(read_u32(&got_reply.bytes, 24), 0xfeed_face);

        // 5. Also verify dropping an unused cross-process SEND_ONCE delivers MACH_NOTIFY_SEND_ONCE (71).
        write_u32(
            &mut client_vm.mem,
            req_addr,
            (MACH_MSG_TYPE_MAKE_SEND_ONCE << 8) | MACH_MSG_TYPE_COPY_SEND,
        );
        assert_eq!(
            hub.try_route_send(&client, req_addr as u64, 28, &[]),
            Some(0)
        );
        let msg2 = daemon
            .vpm_inbox
            .pop_matching(&daemon.ports, moved_svc_recv)
            .unwrap();
        let daemon_reply_so2 = read_u32(&msg2.bytes, 8);
        assert_eq!(hub.drop_external_send_once(&daemon, daemon_reply_so2), Some(0));
        let notify71 = client
            .vpm_inbox
            .pop_matching(&client.ports, client_reply_recv)
            .unwrap();
        assert_eq!(read_u32(&notify71.bytes, 0), 0x1200);
        assert_eq!(read_u32(&notify71.bytes, 20), 71);

        // 6. Verify unbind_deallocated_port on an external SEND_ONCE also delivers MACH_NOTIFY_SEND_ONCE (71).
        write_u32(
            &mut client_vm.mem,
            req_addr,
            (MACH_MSG_TYPE_MAKE_SEND_ONCE << 8) | MACH_MSG_TYPE_COPY_SEND,
        );
        assert_eq!(
            hub.try_route_send(&client, req_addr as u64, 28, &[]),
            Some(0)
        );
        let msg3 = daemon
            .vpm_inbox
            .pop_matching(&daemon.ports, moved_svc_recv)
            .unwrap();
        let daemon_reply_so3 = read_u32(&msg3.bytes, 8);
        let _ = daemon.ports.deallocate(daemon_reply_so3);
        hub.unbind_deallocated_port(daemon.pid, daemon_reply_so3);
        let notify71_unbind = client
            .vpm_inbox
            .pop_matching(&client.ports, client_reply_recv)
            .unwrap();
        assert_eq!(read_u32(&notify71_unbind.bytes, 0), 0x1200);
        assert_eq!(read_u32(&notify71_unbind.bytes, 20), 71);
    }

    #[test]
    fn mach_port_dead_and_dead_name_descriptors_copyin_without_invalid_right() {
        let hub = Arc::new(MachHub::new());
        let mut sender_vm = FakeVm::new();
        let mut receiver_vm = FakeVm::new();
        let sender = make_virtual_process(1, hub.clone(), &mut sender_vm);
        let receiver = make_virtual_process(30, hub.clone(), &mut receiver_vm);

        let rx_port = hub.check_in_service(&receiver, "com.test.rx").unwrap();
        let tx_dest = hub.lookup_service(&sender, "com.test.rx").unwrap();
        let dead_name_port = sender.ports.allocate_dead_name().unwrap();

        let msg_addr = 0x1000usize;
        write_u32(
            &mut sender_vm.mem,
            msg_addr,
            MACH_MSGH_BITS_COMPLEX | MACH_MSG_TYPE_COPY_SEND,
        );
        write_u32(&mut sender_vm.mem, msg_addr + 4, 52);
        write_u32(&mut sender_vm.mem, msg_addr + 8, tx_dest);
        write_u32(&mut sender_vm.mem, msg_addr + 20, 0x4000_02ce);
        write_u32(&mut sender_vm.mem, msg_addr + 24, 2);
        // Descriptor 0: explicit MACH_PORT_DEAD (u32::MAX) with MOVE_SEND (17)
        write_u32(&mut sender_vm.mem, msg_addr + 28, u32::MAX);
        sender_vm.mem[msg_addr + 38] = MACH_MSG_TYPE_MOVE_SEND as u8;
        sender_vm.mem[msg_addr + 39] = MACH_MSG_PORT_DESCRIPTOR;
        // Descriptor 1: DEAD_NAME slot in sender's port table with COPY_SEND (19)
        write_u32(&mut sender_vm.mem, msg_addr + 40, dead_name_port);
        sender_vm.mem[msg_addr + 50] = MACH_MSG_TYPE_COPY_SEND as u8;
        sender_vm.mem[msg_addr + 51] = MACH_MSG_PORT_DESCRIPTOR;

        assert_eq!(
            hub.try_route_send(&sender, msg_addr as u64, 52, &[]),
            Some(0)
        );
        let got = receiver
            .vpm_inbox
            .pop_matching(&receiver.ports, rx_port)
            .unwrap();
        assert_eq!(read_u32(&got.bytes, 28), u32::MAX);
        assert_eq!(got.bytes[38], MACH_MSG_TYPE_MOVE_SEND as u8);
        assert_eq!(read_u32(&got.bytes, 40), u32::MAX);
        assert_eq!(got.bytes[50], MACH_MSG_TYPE_MOVE_SEND as u8);
    }

    #[test]
    fn port_destroyed_notification_returns_receive_right_to_launchd_and_preserves_client_send_rights()
    {
        let hub = Arc::new(MachHub::new());
        let mut launchd_vm = FakeVm::new();
        let mut daemon_vm = FakeVm::new();
        let mut client_vm = FakeVm::new();
        let launchd = make_virtual_process(1, hub.clone(), &mut launchd_vm);
        let daemon = make_virtual_process(38, hub.clone(), &mut daemon_vm);
        let client = make_virtual_process(34, hub.clone(), &mut client_vm);

        // 1. launchd creates a MachServices port (RECEIVE | SEND) and arms
        //    MACH_NOTIFY_PORT_DESTROYED (69) pointing to `launchd_notify`.
        let svc_port_in_launchd = hub.check_in_service(&launchd, "com.apple.cm.test").unwrap();
        assert!(launchd.ports.acquire_send(svc_port_in_launchd));
        let launchd_notify = launchd.ports.construct(0x10).unwrap();
        assert_eq!(
            hub.set_port_destroyed_notify(&launchd, svc_port_in_launchd, launchd_notify, true),
            None
        );

        // 2. Client looks up the service and gets a SEND right.
        let client_svc_send = hub.lookup_service(&client, "com.apple.cm.test").unwrap();
        let daemon_ctrl = hub.check_in_service(&daemon, "com.test.cm.ctrl").unwrap();
        let launchd_to_daemon = hub.lookup_service(&launchd, "com.test.cm.ctrl").unwrap();

        // 3. launchd hands RECEIVE of svc_port_in_launchd to daemon via MOVE_RECEIVE
        //    (keeping its own SEND right on `svc_port_in_launchd`).
        let xfer_addr = 0x1000usize;
        write_u32(
            &mut launchd_vm.mem,
            xfer_addr,
            MACH_MSGH_BITS_COMPLEX | MACH_MSG_TYPE_COPY_SEND,
        );
        write_u32(&mut launchd_vm.mem, xfer_addr + 4, 40);
        write_u32(&mut launchd_vm.mem, xfer_addr + 8, launchd_to_daemon);
        write_u32(&mut launchd_vm.mem, xfer_addr + 20, 0x4000_02ce);
        write_u32(&mut launchd_vm.mem, xfer_addr + 24, 1);
        write_u32(&mut launchd_vm.mem, xfer_addr + 28, svc_port_in_launchd);
        launchd_vm.mem[xfer_addr + 38] = MACH_MSG_TYPE_MOVE_RECEIVE as u8;
        launchd_vm.mem[xfer_addr + 39] = MACH_MSG_PORT_DESCRIPTOR;
        assert_eq!(
            hub.try_route_send(&launchd, xfer_addr as u64, 40, &[]),
            Some(0)
        );
        assert!(!launchd.ports.has_receive(svc_port_in_launchd));
        assert!(launchd.ports.has_send(svc_port_in_launchd));

        let checkin = daemon
            .vpm_inbox
            .pop_matching(&daemon.ports, daemon_ctrl)
            .unwrap();
        let daemon_svc_recv = read_u32(&checkin.bytes, 28);
        assert!(daemon.ports.has_receive(daemon_svc_recv));
        assert!(hub.has_port_destroyed_notify(daemon.pid, daemon_svc_recv));

        // 4. Client queues a request onto daemon's service port right before daemon exits.
        let req_addr = 0x2000usize;
        write_u32(&mut client_vm.mem, req_addr, MACH_MSG_TYPE_COPY_SEND);
        write_u32(&mut client_vm.mem, req_addr + 4, 28);
        write_u32(&mut client_vm.mem, req_addr + 8, client_svc_send);
        write_u32(&mut client_vm.mem, req_addr + 20, 0x7777);
        write_u32(&mut client_vm.mem, req_addr + 24, 0xdead_beef);
        assert_eq!(
            hub.try_route_send(&client, req_addr as u64, 28, &[]),
            Some(0)
        );

        // 5. Daemon exits cleanly (Process::drop -> unregister_process).
        drop(daemon);

        // 6. launchd receives MACH_NOTIFY_PORT_DESTROYED (69) carrying its ORIGINAL
        //    port name `svc_port_in_launchd`, upgraded back to RECEIVE | SEND!
        let pd_msg = launchd
            .vpm_inbox
            .pop_matching(&launchd.ports, launchd_notify)
            .unwrap();
        assert_eq!(read_u32(&pd_msg.bytes, 0), MACH_MSGH_BITS_COMPLEX | 0x1200);
        assert_eq!(read_u32(&pd_msg.bytes, 4), 40);
        assert_eq!(read_u32(&pd_msg.bytes, 12), launchd_notify);
        assert_eq!(read_u32(&pd_msg.bytes, 20), 69);
        assert_eq!(read_u32(&pd_msg.bytes, 24), 1);
        assert_eq!(read_u32(&pd_msg.bytes, 28), svc_port_in_launchd);
        assert_eq!(pd_msg.bytes[38], MACH_MSG_TYPE_MOVE_RECEIVE as u8);
        assert_eq!(pd_msg.bytes[39], MACH_MSG_PORT_DESCRIPTOR);
        assert!(launchd.ports.has_receive(svc_port_in_launchd));
        assert!(launchd.ports.has_send(svc_port_in_launchd));

        // 7. The queued client request was preserved and moved back to launchd!
        let queued = launchd
            .vpm_inbox
            .pop_matching(&launchd.ports, svc_port_in_launchd)
            .unwrap();
        assert_eq!(read_u32(&queued.bytes, 20), 0x7777);
        assert_eq!(read_u32(&queued.bytes, 24), 0xdead_beef);

        // 8. Client's send right is STILL live (NOT DEAD_NAME) and routes future messages!
        assert!(client.ports.has_send(client_svc_send));
        assert_eq!(
            hub.try_route_send(&client, req_addr as u64, 28, &[]),
            Some(0)
        );
        let second = launchd
            .vpm_inbox
            .pop_matching(&launchd.ports, svc_port_in_launchd)
            .unwrap();
        assert_eq!(read_u32(&second.bytes, 20), 0x7777);
    }

    #[test]
    fn null_port_descriptor_translates_copy_send_disposition_to_move_send() {
        let hub = Arc::new(MachHub::new());
        let mut client_vm = FakeVm::new();
        let mut server_vm = FakeVm::new();
        let client = make_virtual_process(26, hub.clone(), &mut client_vm);
        let server = make_virtual_process(34, hub.clone(), &mut server_vm);

        let srv_port = hub
            .check_in_service(&server, "com.apple.CARenderServer.test")
            .unwrap();
        let client_send = hub
            .lookup_service(&client, "com.apple.CARenderServer.test")
            .unwrap();

        // Build a complex message with 2 port descriptors:
        // desc 0: task_self (0x103) with COPY_SEND (19)
        // desc 1: MACH_PORT_NULL (0) with COPY_SEND (19)
        let addr = 0x100usize;
        let msg_size = 24 + 4 + 12 + 12;
        write_u32(&mut client_vm.mem, addr, MACH_MSGH_BITS_COMPLEX | MACH_MSG_TYPE_COPY_SEND);
        write_u32(&mut client_vm.mem, addr + 4, msg_size as u32);
        write_u32(&mut client_vm.mem, addr + 8, client_send);
        write_u32(&mut client_vm.mem, addr + 20, 0x9d0a);
        write_u32(&mut client_vm.mem, addr + 24, 2);
        // desc 0: task_self
        write_u32(&mut client_vm.mem, addr + 28, 0x103);
        client_vm.mem[addr + 28 + 10] = MACH_MSG_TYPE_COPY_SEND as u8;
        client_vm.mem[addr + 28 + 11] = MACH_MSG_PORT_DESCRIPTOR;
        // desc 1: MACH_PORT_NULL
        write_u32(&mut client_vm.mem, addr + 40, 0);
        client_vm.mem[addr + 40 + 10] = MACH_MSG_TYPE_COPY_SEND as u8;
        client_vm.mem[addr + 40 + 11] = MACH_MSG_PORT_DESCRIPTOR;

        assert_eq!(hub.try_route_send(&client, addr as u64, msg_size, &[]), Some(0));

        let rx = server.vpm_inbox.pop_matching(&server.ports, srv_port).unwrap();
        let rx_task_port = read_u32(&rx.bytes, 28);
        assert_ne!(rx_task_port, 0);
        assert_eq!(rx.bytes[28 + 10], MACH_MSG_TYPE_MOVE_SEND as u8);
        assert_eq!(hub.pid_for_task_port(server.pid, rx_task_port), Some(client.pid));

        // Null port descriptor MUST have disposition translated 19 -> 17 (MOVE_SEND)
        // so MIG `_XRegisterClient` does not reject it with MIG_TYPE_ERROR (-300).
        assert_eq!(read_u32(&rx.bytes, 40), 0);
        assert_eq!(rx.bytes[40 + 10], MACH_MSG_TYPE_MOVE_SEND as u8);
    }

    #[test]
    fn scalar_mach_msg2_register_header_override_routes_zeroed_user_header() {
        let hub = Arc::new(MachHub::new());
        let mut client_vm = FakeVm::new();
        let mut server_vm = FakeVm::new();
        let client = make_virtual_process(26, hub.clone(), &mut client_vm);
        let server = make_virtual_process(1, hub.clone(), &mut server_vm);

        let srv_port = hub
            .check_in_service(&server, "com.apple.scalar.test")
            .unwrap();
        let client_send = hub
            .lookup_service(&client, "com.apple.scalar.test")
            .unwrap();
        let client_reply = client.ports.construct(0).unwrap();

        let addr = 0x200usize;
        let msg_size = 32usize;
        // Leave user buffer header bytes 0..24 zeroed like scalar mach_msg2 callers can,
        // passing only body bytes and register header override.
        client_vm.mem[addr + 24..addr + msg_size].copy_from_slice(b"SCALAR!!");
        let override_hdr = [
            0x1513u32, // remote=COPY_SEND(19), local=MAKE_SEND_ONCE(21)
            msg_size as u32,
            client_send,
            client_reply,
            0,
            0x4000_0324,
        ];
        assert_eq!(
            hub.try_route_send_with_header(&client, addr as u64, msg_size, &[], Some(override_hdr)),
            Some(0)
        );
        let rx = server.vpm_inbox.pop_matching(&server.ports, srv_port).unwrap();
        assert_eq!(read_u32(&rx.bytes, 20), 0x4000_0324);
        assert_eq!(read_u32(&rx.bytes, 12), srv_port);
        assert_ne!(read_u32(&rx.bytes, 8), 0);
        assert_eq!(&rx.bytes[24..msg_size], b"SCALAR!!");
    }

    #[test]
    fn local_send_once_alias_descriptor_routes_cross_process_and_replies() {
        let hub = Arc::new(MachHub::new());
        let mut client_vm = FakeVm::new();
        let mut server_vm = FakeVm::new();
        let client = make_virtual_process(38, hub.clone(), &mut client_vm);
        let server = make_virtual_process(26, hub.clone(), &mut server_vm);

        let srv_recv = hub.check_in_service(&server, "com.apple.chrono.test").unwrap();
        let client_to_srv = hub.lookup_service(&client, "com.apple.chrono.test").unwrap();
        let client_cb_recv = client.ports.construct(0).unwrap();
        let local_so_alias = client.ports.make_send_once(client_cb_recv).unwrap();

        let addr = 0x400usize;
        let msg_size = 40usize;
        write_u32(
            &mut client_vm.mem,
            addr,
            MACH_MSGH_BITS_COMPLEX | MACH_MSG_TYPE_COPY_SEND,
        );
        write_u32(&mut client_vm.mem, addr + 4, msg_size as u32);
        write_u32(&mut client_vm.mem, addr + 8, client_to_srv);
        write_u32(&mut client_vm.mem, addr + 20, 0x2000_0000);
        write_u32(&mut client_vm.mem, addr + 24, 1);
        write_u32(&mut client_vm.mem, addr + 28, local_so_alias);
        client_vm.mem[addr + 28 + 10] = MACH_MSG_TYPE_MOVE_SEND_ONCE as u8;
        client_vm.mem[addr + 28 + 11] = MACH_MSG_PORT_DESCRIPTOR;

        assert_eq!(hub.try_route_send(&client, addr as u64, msg_size, &[]), Some(0));
        // Moved alias must be consumed cleanly WITHOUT generating a spurious drop notify (71).
        assert_eq!(client.ports.send_once_target(local_so_alias), None);
        assert!(client.vpm_inbox.pop_matching(&client.ports, client_cb_recv).is_none());

        let rx = server.vpm_inbox.pop_matching(&server.ports, srv_recv).unwrap();
        let server_so = read_u32(&rx.bytes, 28);
        assert_ne!(server_so, 0);
        assert_eq!(rx.bytes[28 + 10], MACH_MSG_TYPE_MOVE_SEND_ONCE as u8);

        // Server uses the translated SEND_ONCE descriptor to reply back to `client_cb_recv`.
        let rep_addr = 0x800usize;
        write_u32(&mut server_vm.mem, rep_addr, MACH_MSG_TYPE_MOVE_SEND_ONCE);
        write_u32(&mut server_vm.mem, rep_addr + 4, 28);
        write_u32(&mut server_vm.mem, rep_addr + 8, server_so);
        write_u32(&mut server_vm.mem, rep_addr + 20, 0x2000_0001);
        write_u32(&mut server_vm.mem, rep_addr + 24, 0xcafe_babe);
        assert_eq!(hub.try_route_send(&server, rep_addr as u64, 28, &[]), Some(0));

        let cb_msg = client
            .vpm_inbox
            .pop_matching(&client.ports, client_cb_recv)
            .unwrap();
        assert_eq!(read_u32(&cb_msg.bytes, 20), 0x2000_0001);
        assert_eq!(read_u32(&cb_msg.bytes, 24), 0xcafe_babe);
    }

    #[test]
    fn woot_propagates_conn_service_name_when_parent_lookup_is_known() {
        let hub = Arc::new(MachHub::new());
        let mut client_vm = FakeVm::new();
        let mut server_vm = FakeVm::new();
        let client = make_virtual_process(38, hub.clone(), &mut client_vm);
        let server = make_virtual_process(26, hub.clone(), &mut server_vm);

        let srv_recv = hub.check_in_service(&server, "com.apple.SystemConfiguration.configd").unwrap();
        let client_to_srv = hub
            .lookup_service(&client, "com.apple.SystemConfiguration.configd")
            .unwrap();
        let client_conn_recv = client.ports.construct(0).unwrap();

        {
            let mut state = hub.inner.lock().unwrap();
            let srv_gid = state.bindings.get(&(server.pid, srv_recv)).unwrap().global_id;
            state
                .port_lookup_names
                .insert(srv_gid, "com.apple.SystemConfiguration.configd".to_string());
        }

        let addr = 0x500usize;
        let msg_size = 40usize;
        write_u32(
            &mut client_vm.mem,
            addr,
            MACH_MSGH_BITS_COMPLEX | MACH_MSG_TYPE_COPY_SEND,
        );
        write_u32(&mut client_vm.mem, addr + 4, msg_size as u32);
        write_u32(&mut client_vm.mem, addr + 8, client_to_srv);
        write_u32(&mut client_vm.mem, addr + 20, 0x7730_3074);
        write_u32(&mut client_vm.mem, addr + 24, 1);
        write_u32(&mut client_vm.mem, addr + 28, client_conn_recv);
        client_vm.mem[addr + 28 + 10] = MACH_MSG_TYPE_MOVE_RECEIVE as u8;
        client_vm.mem[addr + 28 + 11] = MACH_MSG_PORT_DESCRIPTOR;

        let routed = hub.try_route_send(&client, addr as u64, msg_size, &[]);
        assert_eq!(routed, Some(0));

        let rx = server.vpm_inbox.pop_matching(&server.ports, srv_recv).unwrap();
        let server_conn_recv = read_u32(&rx.bytes, 28);
        assert_ne!(server_conn_recv, 0);

        let state = hub.inner.lock().unwrap();
        let conn_gid = state
            .bindings
            .get(&(server.pid, server_conn_recv))
            .unwrap()
            .global_id;
        assert_eq!(
            state.port_lookup_names.get(&conn_gid).map(String::as_str),
            Some("conn:com.apple.SystemConfiguration.configd")
        );
    }

    #[test]
    fn header_override_applies_only_when_in_memory_remote_port_is_zero() {
        let hub = Arc::new(MachHub::new());
        let mut client_vm = FakeVm::new();
        let mut server_vm = FakeVm::new();
        let client = make_virtual_process(38, hub.clone(), &mut client_vm);
        let server = make_virtual_process(26, hub.clone(), &mut server_vm);

        let srv_recv = hub.check_in_service(&server, "com.apple.test.hdr").unwrap();
        let client_to_srv = hub.lookup_service(&client, "com.apple.test.hdr").unwrap();

        // Case 1: in-memory header is zeroed; override supplies remote port and message id.
        let addr1 = 0x400usize;
        let hdr = [
            MACH_MSG_TYPE_COPY_SEND,
            24,
            client_to_srv,
            0,
            0,
            0x1234_5678,
        ];
        assert_eq!(
            hub.try_route_send_with_header(&client, addr1 as u64, 24, &[], Some(hdr)),
            Some(0)
        );
        let rx1 = server.vpm_inbox.pop_matching(&server.ports, srv_recv).unwrap();
        assert_eq!(read_u32(&rx1.bytes, 20), 0x1234_5678);

        // Case 2: in-memory header already has remote port; in-memory bits/id remain authoritative.
        let addr2 = 0x440usize;
        write_u32(&mut client_vm.mem, addr2, MACH_MSG_TYPE_COPY_SEND);
        write_u32(&mut client_vm.mem, addr2 + 4, 24);
        write_u32(&mut client_vm.mem, addr2 + 8, client_to_srv);
        write_u32(&mut client_vm.mem, addr2 + 20, 0xaaaa_bbbb);
        let bogus_override = [MACH_MSG_TYPE_COPY_SEND, 24, 0xdead_beef, 0, 0, 0x9999_0000];
        assert_eq!(
            hub.try_route_send_with_header(&client, addr2 as u64, 24, &[], Some(bogus_override)),
            Some(0)
        );
        let rx2 = server.vpm_inbox.pop_matching(&server.ports, srv_recv).unwrap();
        assert_eq!(read_u32(&rx2.bytes, 20), 0xaaaa_bbbb);
    }

    #[test]
    fn process_inbox_per_port_cap_isolates_flooded_port() {
        let inbox = ProcessInbox::new();
        let make_msg = |dest_port: u32, tag: u8| DeliveredMessage {
            dest_port,
            bytes: vec![tag; 24],
            ool_segments: Vec::new(),
            auxiliary: Vec::new(),
            sender_pid: 26,
            sender_uid: 501,
            sender_tid: 1,
        };
        for i in 0..MAX_PORT_INBOX_CAPACITY {
            assert!(inbox.push(make_msg(0x1003, (i & 0xff) as u8)));
        }
        assert!(!inbox.push(make_msg(0x1003, 0xff)));
        assert!(inbox.push(make_msg(0x11db3, 0x42)));
    }

    #[test]
    fn missing_sleepd_lookup_parks_and_handles_w00t_and_sync_rpc() {
        let hub = Arc::new(MachHub::new());
        let mut launchd_vm = FakeVm::new();
        let mut sb_vm = FakeVm::new();
        let launchd = make_virtual_process(1, hub.clone(), &mut launchd_vm);
        let sb = make_virtual_process(26, hub.clone(), &mut sb_vm);

        let launchd_recv = hub
            .check_in_service(&launchd, "com.apple.xpc.launchd.test")
            .expect("launchd check_in");
        let sb_to_launchd = hub
            .lookup_service(&sb, "com.apple.xpc.launchd.test")
            .expect("sb->launchd lookup");

        // 1. Build XPC pipe bootstrap_look_up for `com.apple.sleepd.sleepserver`.
        let lookup_reply_port = sb.ports.construct(0).expect("lookup reply");
        let lookup_addr = 0x400usize;
        let mut req_buf = [0u8; 512];
        let mut b =
            crate::xpc::XpcReplyBuilder::new_simple(&mut req_buf, lookup_reply_port).unwrap();
        b.put_string(b"name", b"com.apple.sleepd.sleepserver").unwrap();
        b.put_uint64(b"routine", 207).unwrap();
        let req_len = b.finish().unwrap();
        write_u32(&mut req_buf, 0, 0x1513); // remote=COPY_SEND(19), local=MAKE_SEND_ONCE(21)
        write_u32(&mut req_buf, 8, sb_to_launchd);
        write_u32(&mut req_buf, 12, lookup_reply_port);
        write_u32(&mut req_buf, 20, 0x4000_0324);
        sb_vm.mem[lookup_addr..lookup_addr + req_len].copy_from_slice(&req_buf[..req_len]);

        assert_eq!(
            hub.try_route_send_with_mode(&sb, lookup_addr as u64, req_len, &[], None, true),
            Some(0)
        );
        // Must NOT wake launchd with an impossible sleepd lookup!
        assert!(launchd
            .vpm_inbox
            .pop_matching(&launchd.ports, launchd_recv)
            .is_none());

        // SpringBoard receives parked send port in XPC_PIPE_REPLY (id=0x20000000).
        let reply = sb
            .vpm_inbox
            .pop_matching(&sb.ports, lookup_reply_port)
            .unwrap();
        assert_eq!(read_u32(&reply.bytes, 20), 0x2000_0000);
        assert_eq!(reply.sender_pid, 1, "bootstrap pipe replies must carry launchd pid=1");
        let parked_service_port = read_u32(&reply.bytes, 28);
        assert_ne!(parked_service_port, 0);
        assert!(sb.ports.has_send(parked_service_port));

        // 2. Client performs XPC w00t handshake moving `conn_port` receive right to server.
        let conn_port = sb.ports.construct(0x10).expect("conn_port"); // MPO_INSERT_SEND_RIGHT
        let client_event_recv = sb.ports.construct(0).expect("client_event");
        let w00t_addr = 0x800usize;
        write_u32(&mut sb_vm.mem, w00t_addr, 0x8000_0013);
        write_u32(&mut sb_vm.mem, w00t_addr + 4, 52);
        write_u32(&mut sb_vm.mem, w00t_addr + 8, parked_service_port);
        write_u32(&mut sb_vm.mem, w00t_addr + 20, 0x7730_3074);
        write_u32(&mut sb_vm.mem, w00t_addr + 24, 2);
        write_u32(&mut sb_vm.mem, w00t_addr + 28, conn_port);
        sb_vm.mem[w00t_addr + 38] = MACH_MSG_TYPE_MOVE_RECEIVE as u8;
        sb_vm.mem[w00t_addr + 39] = MACH_MSG_PORT_DESCRIPTOR;
        write_u32(&mut sb_vm.mem, w00t_addr + 40, client_event_recv);
        sb_vm.mem[w00t_addr + 50] = MACH_MSG_TYPE_MAKE_SEND as u8;
        sb_vm.mem[w00t_addr + 51] = MACH_MSG_PORT_DESCRIPTOR;

        assert_eq!(
            hub.try_route_send_with_mode(&sb, w00t_addr as u64, 52, &[], None, true),
            Some(0)
        );
        assert!(!sb.ports.has_receive(conn_port));
        assert!(sb.ports.has_send(conn_port));

        // 3. Subsequent sync XPC request on `conn_port` yields an empty XPC dict reply.
        let rpc_reply_port = sb.ports.construct(0).expect("rpc reply");
        let rpc_addr = 0xc00usize;
        let mut rpc_buf = [0u8; 64];
        let rpc_b = crate::xpc::XpcReplyBuilder::new_simple(&mut rpc_buf, rpc_reply_port).unwrap();
        let rpc_len = rpc_b.finish().unwrap();
        write_u32(&mut rpc_buf, 0, 0x1513);
        write_u32(&mut rpc_buf, 8, conn_port);
        write_u32(&mut rpc_buf, 12, rpc_reply_port);
        write_u32(&mut rpc_buf, 20, 0x1000_0000);
        sb_vm.mem[rpc_addr..rpc_addr + rpc_len].copy_from_slice(&rpc_buf[..rpc_len]);

        assert_eq!(
            hub.try_route_send_with_mode(&sb, rpc_addr as u64, rpc_len, &[], None, true),
            Some(0)
        );
        let rpc_reply = sb
            .vpm_inbox
            .pop_matching(&sb.ports, rpc_reply_port)
            .unwrap();
        assert_eq!(read_u32(&rpc_reply.bytes, 20), 0x2000_0000);
        assert!(launchd.ports.has_receive(launchd_recv));
    }

    #[test]
    fn dasd_0x4000_0324_lookup_forwards_to_real_launchd_without_intercept() {
        let hub = Arc::new(MachHub::new());
        let mut launchd_vm = FakeVm::new();
        let mut chronod_vm = FakeVm::new();
        let launchd = make_virtual_process(1, hub.clone(), &mut launchd_vm);
        let chronod = make_virtual_process(41, hub.clone(), &mut chronod_vm);

        let launchd_recv = hub
            .check_in_service(&launchd, "com.apple.xpc.launchd.dasd_test")
            .expect("launchd check_in");
        let chronod_to_launchd = hub
            .lookup_service(&chronod, "com.apple.xpc.launchd.dasd_test")
            .expect("chronod->launchd lookup");

        let lookup_reply_port = chronod.ports.construct(0).expect("lookup reply");
        let lookup_addr = 0x400usize;
        let mut req_buf = [0u8; 512];
        let mut b =
            crate::xpc::XpcReplyBuilder::new_simple(&mut req_buf, lookup_reply_port).unwrap();
        b.put_uint64(b"handle", 0).unwrap();
        b.put_uint64(b"flags", 8).unwrap();
        b.put_string(b"name", b"com.apple.duetactivityscheduler").unwrap();
        b.put_uint64(b"type", 7).unwrap();
        b.put_uint64(b"lookup-handle", 0).unwrap();
        let req_len = b.finish().unwrap();
        write_u32(&mut req_buf, 0, 0x1513);
        write_u32(&mut req_buf, 8, chronod_to_launchd);
        write_u32(&mut req_buf, 12, lookup_reply_port);
        write_u32(&mut req_buf, 20, 0x4000_0324);
        chronod_vm.mem[lookup_addr..lookup_addr + req_len].copy_from_slice(&req_buf[..req_len]);

        assert_eq!(
            hub.try_route_send_with_mode(&chronod, lookup_addr as u64, req_len, &[], None, true),
            Some(0)
        );
        // Must forward directly to real launchd so launchd formats the authentic
        // 0x4000_0324 BOOTSTRAP_UNKNOWN_SERVICE reply without crashing chronod.
        assert!(chronod
            .vpm_inbox
            .pop_matching(&chronod.ports, lookup_reply_port)
            .is_none());
        let forwarded = launchd
            .vpm_inbox
            .pop_matching(&launchd.ports, launchd_recv)
            .expect("launchd must receive 0x4000_0324 lookup for duetactivityscheduler");
        assert_eq!(read_u32(&forwarded.bytes, 20), 0x4000_0324);
    }

    #[test]
    fn native_tier1_services_route_end_to_end_without_waking_launchd() {
        struct Tier1Guard(bool);
        impl Drop for Tier1Guard {
            fn drop(&mut self) {
                NATIVE_TIER1_INTERCEPTION_ENABLED.store(self.0, Ordering::Release);
            }
        }
        let _tier1_guard =
            Tier1Guard(NATIVE_TIER1_INTERCEPTION_ENABLED.swap(true, Ordering::AcqRel));

        let hub = Arc::new(MachHub::new());
        let mut launchd_vm = FakeVm::new();
        let mut sb_vm = FakeVm::new();
        let mut app_vm = FakeVm::new();
        let launchd = make_virtual_process(1, hub.clone(), &mut launchd_vm);
        let sb = make_virtual_process(26, hub.clone(), &mut sb_vm);
        let app = make_virtual_process(60, hub.clone(), &mut app_vm);

        let launchd_recv = hub
            .check_in_service(&launchd, "com.apple.xpc.launchd.tier1_test")
            .expect("launchd check_in");
        let sb_to_launchd = hub
            .lookup_service(&sb, "com.apple.xpc.launchd.tier1_test")
            .expect("sb->launchd");
        let app_to_launchd = hub
            .lookup_service(&app, "com.apple.xpc.launchd.tier1_test")
            .expect("app->launchd");

        let lookup_service = |proc_: &Process,
                              vm: &mut FakeVm,
                              to_launchd: u32,
                              msg_id: u32,
                              svc: &str,
                              addr: usize|
         -> u32 {
            let reply_port = proc_.ports.construct(0).unwrap();
            let mut req_buf = [0u8; 512];
            let mut b = crate::xpc::XpcReplyBuilder::new_simple(&mut req_buf, reply_port).unwrap();
            b.put_string(b"name", svc.as_bytes()).unwrap();
            b.put_uint64(b"routine", 207).unwrap();
            let len = b.finish().unwrap();
            write_u32(&mut req_buf, 0, 0x1513);
            write_u32(&mut req_buf, 8, to_launchd);
            write_u32(&mut req_buf, 12, reply_port);
            write_u32(&mut req_buf, 20, msg_id);
            vm.mem[addr..addr + len].copy_from_slice(&req_buf[..len]);
            assert_eq!(
                hub.try_route_send_with_mode(proc_, addr as u64, len, &[], None, true),
                Some(0)
            );
            let reply = proc_
                .vpm_inbox
                .pop_matching(&proc_.ports, reply_port)
                .expect("bootstrap reply");
            assert_eq!(reply.sender_pid, 1);
            assert_eq!(read_u32(&reply.bytes, 20), 0x2000_0000);
            read_u32(&reply.bytes, 28)
        };

        let do_w00t = |proc_: &Process, vm: &mut FakeVm, svc_port: u32, addr: usize| -> u32 {
            let conn_port = proc_.ports.construct(0x10).unwrap();
            let client_ev = proc_.ports.construct(0).unwrap();
            write_u32(&mut vm.mem, addr, 0x8000_0013);
            write_u32(&mut vm.mem, addr + 4, 52);
            write_u32(&mut vm.mem, addr + 8, svc_port);
            write_u32(&mut vm.mem, addr + 20, 0x7730_3074);
            write_u32(&mut vm.mem, addr + 24, 2);
            write_u32(&mut vm.mem, addr + 28, conn_port);
            vm.mem[addr + 38] = MACH_MSG_TYPE_MOVE_RECEIVE as u8;
            vm.mem[addr + 39] = MACH_MSG_PORT_DESCRIPTOR;
            write_u32(&mut vm.mem, addr + 40, client_ev);
            vm.mem[addr + 50] = MACH_MSG_TYPE_MAKE_SEND as u8;
            vm.mem[addr + 51] = MACH_MSG_PORT_DESCRIPTOR;
            assert_eq!(
                hub.try_route_send_with_mode(proc_, addr as u64, 52, &[], None, true),
                Some(0)
            );
            conn_port
        };

        // 1. logd: lookup + w00t + fire-and-forget
        let logd_port = lookup_service(&sb, &mut sb_vm, sb_to_launchd, 0x4000_0324, "com.apple.logd", 0x400);
        let logd_conn = do_w00t(&sb, &mut sb_vm, logd_port, 0x600);
        let mut log_msg = [0u8; 64];
        let log_b = crate::xpc::XpcReplyBuilder::new_simple(&mut log_msg, 0).unwrap();
        let log_len = log_b.finish().unwrap();
        write_u32(&mut log_msg, 0, 0x0013);
        write_u32(&mut log_msg, 8, logd_conn);
        write_u32(&mut log_msg, 12, 0);
        write_u32(&mut log_msg, 20, 0x1000_0000);
        sb_vm.mem[0x800..0x800 + log_len].copy_from_slice(&log_msg[..log_len]);
        assert_eq!(
            hub.try_route_send_with_mode(&sb, 0x800, log_len, &[], None, true),
            Some(0)
        );
        assert_eq!(hub.native_logd().messages_received(), 1);

        // 2. timed: lookup + w00t + TMGetReferenceTime
        let timed_port = lookup_service(
            &sb,
            &mut sb_vm,
            sb_to_launchd,
            0x4000_0324,
            "com.apple.timed.xpc",
            0x900,
        );
        let timed_conn = do_w00t(&sb, &mut sb_vm, timed_port, 0xb00);
        let timed_reply_p = sb.ports.construct(0).unwrap();
        let mut tbuf = [0u8; 256];
        let mut tb = crate::xpc::XpcReplyBuilder::new_simple(&mut tbuf, timed_reply_p).unwrap();
        tb.put_string(b"TMCommand", b"TMGetReferenceTime").unwrap();
        let tlen = tb.finish().unwrap();
        write_u32(&mut tbuf, 0, 0x1513);
        write_u32(&mut tbuf, 8, timed_conn);
        write_u32(&mut tbuf, 12, timed_reply_p);
        write_u32(&mut tbuf, 20, 0x1000_0000);
        sb_vm.mem[0xd00..0xd00 + tlen].copy_from_slice(&tbuf[..tlen]);
        assert_eq!(
            hub.try_route_send_with_mode(&sb, 0xd00, tlen, &[], None, true),
            Some(0)
        );
        let timed_reply = sb
            .vpm_inbox
            .pop_matching(&sb.ports, timed_reply_p)
            .expect("timed reply");
        let timed_root = crate::xpc::XpcDecoder::parse_root(&timed_reply.bytes[24..]).unwrap();
        assert!(crate::xpc::XpcDecoder::dictionary_get(timed_root, b"TMCurrentTime").is_some());

        // 3. notifyd via 0x4000_00cf (bootstrap_look_up): cross-VPM common port delivery
        let sb_notify = lookup_service(
            &sb,
            &mut sb_vm,
            sb_to_launchd,
            0x4000_00cf,
            "com.apple.system.notification_center",
            0x1000,
        );
        let app_notify = lookup_service(
            &app,
            &mut app_vm,
            app_to_launchd,
            0x4000_00cf,
            "com.apple.system.notification_center",
            0x400,
        );

        // sb requests common port (1025)
        let cp_reply = sb.ports.construct(0).unwrap();
        write_u32(&mut sb_vm.mem, 0x1200, 0x1513);
        write_u32(&mut sb_vm.mem, 0x1204, 24);
        write_u32(&mut sb_vm.mem, 0x1208, sb_notify);
        write_u32(&mut sb_vm.mem, 0x120c, cp_reply);
        write_u32(&mut sb_vm.mem, 0x1214, 1025);
        assert_eq!(hub.try_route_send_with_mode(&sb, 0x1200, 24, &[], None, true), Some(0));
        let cp_msg = sb.vpm_inbox.pop_matching(&sb.ports, cp_reply).unwrap();
        let sb_common_port = read_u32(&cp_msg.bytes, 28);
        assert!(sb.ports.has_receive(sb_common_port));

        // sb registers token 11 for "com.test.ping" (1026)
        let name = b"com.test.ping\0\0\0"; // 16 bytes aligned
        let reg_len = 32 + 8 + name.len() + 4;
        write_u32(&mut sb_vm.mem, 0x1300, 0x0013);
        write_u32(&mut sb_vm.mem, 0x1304, reg_len as u32);
        write_u32(&mut sb_vm.mem, 0x1308, sb_notify);
        write_u32(&mut sb_vm.mem, 0x1314, 1026);
        sb_vm.mem[0x1318..0x1320].copy_from_slice(&[0, 0, 0, 0, 1, 0, 0, 0]);
        write_u32(&mut sb_vm.mem, 0x1320, 0);
        write_u32(&mut sb_vm.mem, 0x1324, 14);
        sb_vm.mem[0x1328..0x1328 + name.len()].copy_from_slice(name);
        write_u32(&mut sb_vm.mem, 0x1328 + name.len(), 11);
        assert_eq!(
            hub.try_route_send_with_mode(&sb, 0x1300, reg_len, &[], None, true),
            Some(0)
        );

        // app posts "com.test.ping" (1010) -> sb receives Mach msg with msgh_id=11 on sb_common_port!
        let post_len = 32 + 8 + name.len() + 4;
        write_u32(&mut app_vm.mem, 0x700, 0x0013);
        write_u32(&mut app_vm.mem, 0x704, post_len as u32);
        write_u32(&mut app_vm.mem, 0x708, app_notify);
        write_u32(&mut app_vm.mem, 0x714, 1010);
        app_vm.mem[0x718..0x720].copy_from_slice(&[0, 0, 0, 0, 1, 0, 0, 0]);
        write_u32(&mut app_vm.mem, 0x720, 0);
        write_u32(&mut app_vm.mem, 0x724, 14);
        app_vm.mem[0x728..0x728 + name.len()].copy_from_slice(name);
        write_u32(&mut app_vm.mem, 0x728 + name.len(), 0);
        assert_eq!(
            hub.try_route_send_with_mode(&app, 0x700, post_len, &[], None, true),
            Some(0)
        );
        let delivered = sb
            .vpm_inbox
            .pop_matching(&sb.ports, sb_common_port)
            .expect("sb must receive cross-VPM notify_post wakeup");
        assert_eq!(read_u32(&delivered.bytes, 20), 11);

        // launchd must never have been woken for any of these native lookups!
        assert!(launchd
            .vpm_inbox
            .pop_matching(&launchd.ports, launchd_recv)
            .is_none());
    }
}
