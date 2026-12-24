//! Virtual Process Model (VPM) cross-process Mach IPC hub.
//!
//! All logical Darwin `Process`es running on threads inside the same host OS
//! process share a `MachHub` that owns:
//!   1. Global Mach port objects (`GlobalPortId` -> `Arc<PortChannel>`) stored
//!      across `PORT_SHARDS = 64` independent `RwLock` shards, with per-port
//!      `Mutex<PortQueueState>` + `Condvar`s and single-owner receive /
//!      multi-holder send / send-once rights.
//!   2. Per-PID `ProcessSlot`s (`PROCESS_SHARDS = 64`) holding per-process
//!      port-name bindings behind a per-`pid` `RwLock` and an atomic borrow pin
//!      (`ProcessGuard`) so peer `Process` access is UAF-free without holding
//!      any global lock.
//!   3. Off-hot-path `launchd` bootstrap service registry (`bootstrap_check_in`
//!      and `bootstrap_look_up`) with optional on-demand daemon activation.
//!   4. Zero-copy in-memory `mach_msg` / `mach_msg2` routing with full XNU
//!      header swap, port-right translation (`MOVE_RECEIVE`, `MAKE_SEND`,
//!      `COPY_SEND`, `MOVE_SEND`, `MAKE_SEND_ONCE`, `MOVE_SEND_ONCE`), OOL
//!      memory / OOL port-array descriptors, audit trailers, and both
//!      `mach_msg` + `kevent(EVFILT_MACHPORT)` wakeups.

use crate::darwin::abi::{IdentityPort, MachNotifyId};
use crate::darwin::Process;
use crate::fast_hash::FxHashMap;
use crate::mig::ids::MiscMachRoutine;
use crate::services::locationd::NotifyRoutine;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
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

const PORT_SHARDS: usize = 64;
const PROCESS_SHARDS: usize = 64;
const DEFAULT_PORT_CHANNEL_CAPACITY: usize = 512;

mod inbox;
mod semaphore;

pub use inbox::{DeliveredMessage, DeliveredOolSegment, GlobalPortId, ProcessInbox};
pub use semaphore::SharedSemaphore;

#[derive(Clone, Copy, Debug)]
struct PortBinding {
    global_id: GlobalPortId,
    is_send_once: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SendHolder {
    pid: u32,
    port: u32,
    is_send_once: bool,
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
    let expiry = now + std::time::Duration::from_secs(120);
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

fn is_promoted_service_exe(exe_str: &str) -> bool {
    let Some(map) = PROMOTED_FG_SERVICES.get() else {
        return false;
    };
    let exe_base = exe_str.rsplit('/').next().unwrap_or("");
    if exe_base.len() < 3 {
        return false;
    }
    let now = std::time::Instant::now();
    let Ok(guard) = map.try_lock() else {
        return false;
    };
    guard.iter().any(|(svc, exp)| {
        *exp > now
            && svc.split('.').any(|tok| {
                tok.len() >= 3
                    && !is_generic_service_token(tok)
                    && (exe_base.eq_ignore_ascii_case(tok)
                        || tok.eq_ignore_ascii_case(exe_base)
                        || exe_base
                            .to_ascii_lowercase()
                            .starts_with(&tok.to_ascii_lowercase()))
            })
    })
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
        if exe_base.len() >= 3 {
            for tok in svc.split('.') {
                if tok.len() >= 3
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

/// `launchd` XPC dictionary `"routine"` IDs that claim/check in a service
/// rather than looking one up as a client.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u64)]
enum LaunchdXpcRoutine {
    BootstrapCheckIn = 206,
    DomainCheckIn = 805,
}

impl LaunchdXpcRoutine {
    const fn from_raw(raw: u64) -> Option<Self> {
        match raw {
            206 => Some(Self::BootstrapCheckIn),
            805 => Some(Self::DomainCheckIn),
            _ => None,
        }
    }

    const fn is_check_in(self) -> bool {
        matches!(self, Self::BootstrapCheckIn | Self::DomainCheckIn)
    }
}

fn is_launchd_check_in_routine(routine: Option<u64>) -> bool {
    routine
        .and_then(LaunchdXpcRoutine::from_raw)
        .is_some_and(LaunchdXpcRoutine::is_check_in)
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

enum PortKobject {
    None,
    Task { target_pid: u32 },
    MemoryEntry(MemoryEntry),
    Fileport(FileportEntry),
    IoSurface(u32),
    Semaphore(Arc<SharedSemaphore>),
}

impl PortKobject {
    #[inline]
    fn is_routable(&self) -> bool {
        matches!(self, Self::None)
    }

    #[inline]
    fn task_pid(&self) -> Option<u32> {
        match self {
            Self::Task { target_pid } => Some(*target_pid),
            _ => None,
        }
    }
}

struct PortQueueState {
    owner_pid: u32,
    owner_port: u32,
    send_holders: Vec<SendHolder>,
    /// Global port ID armed via `mach_port_request_notification(..., MACH_NOTIFY_PORT_DESTROYED = 69)`.
    port_destroyed_notify: Option<GlobalPortId>,
    parked: bool,
    native_kind: Option<NativeServiceKind>,
    kobject: PortKobject,
    lookup_name: Option<String>,
    pending_lookup: Option<String>,
    messages: VecDeque<DeliveredMessage>,
    capacity: usize,
    closed: bool,
}

impl PortQueueState {
    fn new(
        owner_pid: u32,
        owner_port: u32,
        send_holders: Vec<SendHolder>,
        parked: bool,
        native_kind: Option<NativeServiceKind>,
        kobject: PortKobject,
    ) -> Self {
        Self {
            owner_pid,
            owner_port,
            send_holders,
            port_destroyed_notify: None,
            parked,
            native_kind,
            kobject,
            lookup_name: None,
            pending_lookup: None,
            messages: VecDeque::new(),
            capacity: DEFAULT_PORT_CHANNEL_CAPACITY,
            closed: false,
        }
    }

    #[inline]
    fn has_non_so_senders_for_other_pid(&self, owner_pid: u32) -> bool {
        self.send_holders
            .iter()
            .any(|h| h.pid != owner_pid && !h.is_send_once)
    }

    #[inline]
    fn push_send_holder_unique(&mut self, holder: SendHolder) {
        if !self.send_holders.contains(&holder) {
            self.send_holders.push(holder);
        }
    }
}

pub(crate) struct PortChannel {
    #[allow(dead_code)]
    id: GlobalPortId,
    owner_pid_hint: AtomicU32,
    /// Two-phase inflight delivery counter (`vpm_inbox.push` + wakeup):
    /// bit 63 = current phase (0 or 1), bits 0..31 = phase 0 count, bits 32..63 = phase 1 count.
    delivery_state: AtomicU64,
    queue: Mutex<PortQueueState>,
    not_empty: Condvar,
    not_full: Condvar,
    pending_count: AtomicUsize,
}

struct DeliveryGuard {
    channel: Arc<PortChannel>,
    phase: usize,
}

impl Drop for DeliveryGuard {
    fn drop(&mut self) {
        self.channel.leave_delivery(self.phase);
    }
}

impl PortChannel {
    fn new(
        id: GlobalPortId,
        owner_pid: u32,
        owner_port: u32,
        send_holders: Vec<SendHolder>,
        parked: bool,
        native_kind: Option<NativeServiceKind>,
        kobject: PortKobject,
    ) -> Arc<Self> {
        Arc::new(Self {
            id,
            owner_pid_hint: AtomicU32::new(owner_pid),
            delivery_state: AtomicU64::new(0),
            queue: Mutex::new(PortQueueState::new(
                owner_pid,
                owner_port,
                send_holders,
                parked,
                native_kind,
                kobject,
            )),
            not_empty: Condvar::new(),
            not_full: Condvar::new(),
            pending_count: AtomicUsize::new(0),
        })
    }

    #[inline]
    fn enter_delivery(self: &Arc<Self>) -> DeliveryGuard {
        let mut cur = self.delivery_state.load(Ordering::Acquire);
        loop {
            let phase = (cur >> 63) as usize;
            let inc = 1u64 << (phase * 32);
            match self.delivery_state.compare_exchange_weak(
                cur,
                cur.wrapping_add(inc),
                Ordering::SeqCst,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return DeliveryGuard {
                        channel: Arc::clone(self),
                        phase,
                    };
                }
                Err(actual) => cur = actual,
            }
        }
    }

    #[inline]
    fn leave_delivery(&self, phase: usize) {
        let dec = 1u64 << (phase * 32);
        self.delivery_state.fetch_sub(dec, Ordering::SeqCst);
    }

    /// Flip the delivery phase after committing `(owner_pid, owner_port)` under `queue`,
    /// then wait ONLY for deliveries from the previous phase so concurrent traffic
    /// targeting the new owner cannot starve `MOVE_RECEIVE`.
    fn quiesce_prev_deliveries(&self) {
        let prev = self.delivery_state.fetch_xor(1u64 << 63, Ordering::SeqCst);
        let prev_phase = (prev >> 63) as usize;
        let shift = prev_phase * 32;
        let mask = 0x7fff_ffffu64;
        let mut spins = 0u32;
        while ((self.delivery_state.load(Ordering::Acquire) >> shift) & mask) != 0 {
            spins = spins.wrapping_add(1);
            if spins < 64 {
                std::hint::spin_loop();
            } else {
                std::thread::yield_now();
            }
        }
    }

    #[allow(dead_code)]
    fn push_blocking(&self, msg: DeliveredMessage, timeout: Option<Duration>) -> Result<(), u32> {
        let deadline = timeout.and_then(|d| Instant::now().checked_add(d));
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if q.closed {
                return Err(MACH_SEND_INVALID_DEST);
            }
            if q.messages.len() < q.capacity {
                q.messages.push_back(msg);
                self.pending_count.store(q.messages.len(), Ordering::Release);
                self.not_empty.notify_one();
                return Ok(());
            }
            q = match deadline {
                Some(end) => {
                    let rem = end.saturating_duration_since(Instant::now());
                    if rem.is_zero() {
                        return Err(0x1000_0004);
                    }
                    self.not_full
                        .wait_timeout(q, rem)
                        .unwrap_or_else(|e| e.into_inner())
                        .0
                }
                None => self.not_full.wait(q).unwrap_or_else(|e| e.into_inner()),
            };
        }
    }

    #[allow(dead_code)]
    fn pop_blocking(&self, timeout: Option<Duration>) -> Option<DeliveredMessage> {
        let deadline = timeout.and_then(|d| Instant::now().checked_add(d));
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(msg) = q.messages.pop_front() {
                self.pending_count.store(q.messages.len(), Ordering::Release);
                self.not_full.notify_one();
                return Some(msg);
            }
            if q.closed {
                return None;
            }
            q = match deadline {
                Some(end) => {
                    let rem = end.saturating_duration_since(Instant::now());
                    if rem.is_zero() {
                        return None;
                    }
                    self.not_empty
                        .wait_timeout(q, rem)
                        .unwrap_or_else(|e| e.into_inner())
                        .0
                }
                None => self.not_empty.wait(q).unwrap_or_else(|e| e.into_inner()),
            };
        }
    }
}

#[derive(Default)]
struct ProcessBindings {
    by_local: FxHashMap<u32, PortBinding>,
    send_by_gid: FxHashMap<GlobalPortId, u32>,
}

impl ProcessBindings {
    fn insert(&mut self, local_port: u32, binding: PortBinding, is_send_right: bool) {
        if let Some(prev) = self.by_local.insert(local_port, binding) {
            if !prev.is_send_once && self.send_by_gid.get(&prev.global_id) == Some(&local_port) {
                self.send_by_gid.remove(&prev.global_id);
            }
        }
        if is_send_right && !binding.is_send_once {
            self.send_by_gid.insert(binding.global_id, local_port);
        } else if !binding.is_send_once
            && self.send_by_gid.get(&binding.global_id) == Some(&local_port)
        {
            self.send_by_gid.remove(&binding.global_id);
        }
    }

    fn remove(&mut self, local_port: u32) -> Option<PortBinding> {
        let prev = self.by_local.remove(&local_port)?;
        if !prev.is_send_once && self.send_by_gid.get(&prev.global_id) == Some(&local_port) {
            self.send_by_gid.remove(&prev.global_id);
        }
        Some(prev)
    }

    fn find_send_port(&self, gid: GlobalPortId, process: &Process) -> Option<u32> {
        if let Some(&port) = self.send_by_gid.get(&gid) {
            if self
                .by_local
                .get(&port)
                .is_some_and(|b| b.global_id == gid && !b.is_send_once)
                && process.ports.has_send(port)
            {
                return Some(port);
            }
        }
        self.by_local.iter().find_map(|(&port, b)| {
            (b.global_id == gid && !b.is_send_once && process.ports.has_send(port))
                .then_some(port)
        })
    }

    fn find_upgradeable_send(&self, gid: GlobalPortId, receiver: &Process) -> Option<u32> {
        if let Some(&port) = self.send_by_gid.get(&gid) {
            if self
                .by_local
                .get(&port)
                .is_some_and(|b| b.global_id == gid && !b.is_send_once)
                && receiver.ports.has_send(port)
                && !receiver.ports.has_receive(port)
            {
                return Some(port);
            }
        }
        self.by_local.iter().find_map(|(&port, b)| {
            (b.global_id == gid
                && !b.is_send_once
                && receiver.ports.has_send(port)
                && !receiver.ports.has_receive(port))
            .then_some(port)
        })
    }

    fn clear_all(&mut self) -> Vec<(u32, PortBinding)> {
        self.send_by_gid.clear();
        self.by_local.drain().collect()
    }
}

struct ProcessSlot {
    pid: u32,
    proc_ptr: AtomicUsize,
    active_borrows: AtomicUsize,
    draining: AtomicBool,
    unregistered: AtomicBool,
    drain_mu: Mutex<()>,
    drain_cv: Condvar,
    lifecycle_mu: Mutex<()>,
    role: AtomicU8,
    bindings: RwLock<ProcessBindings>,
    reply_contexts: Mutex<FxHashMap<u32, ReplyContext>>,
}

struct ProcessGuard {
    slot: Arc<ProcessSlot>,
    ptr: *const Process,
}

impl Drop for ProcessGuard {
    #[inline]
    fn drop(&mut self) {
        self.slot.release_borrow();
    }
}

impl std::ops::Deref for ProcessGuard {
    type Target = Process;
    #[inline]
    fn deref(&self) -> &Process {
        // SAFETY: `ProcessSlot::proc_ptr` was non-null after `active_borrows` was
        // incremented (`SeqCst`), and `detach_and_drain` waits until `active_borrows == 0`
        // before `unregister_process` or `detach_process_for_exec` returns.
        unsafe { &*self.ptr }
    }
}

impl ProcessSlot {
    fn new(pid: u32, proc_ptr: usize) -> Arc<Self> {
        Arc::new(Self {
            pid,
            proc_ptr: AtomicUsize::new(proc_ptr),
            active_borrows: AtomicUsize::new(0),
            draining: AtomicBool::new(false),
            unregistered: AtomicBool::new(false),
            drain_mu: Mutex::new(()),
            drain_cv: Condvar::new(),
            lifecycle_mu: Mutex::new(()),
            role: AtomicU8::new(0),
            bindings: RwLock::new(ProcessBindings::default()),
            reply_contexts: Mutex::new(FxHashMap::default()),
        })
    }

    #[inline]
    fn release_borrow(&self) {
        if self.active_borrows.fetch_sub(1, Ordering::SeqCst) == 1
            && (self.draining.load(Ordering::SeqCst) || self.proc_ptr.load(Ordering::SeqCst) == 0)
        {
            let _g = self.drain_mu.lock().unwrap_or_else(|e| e.into_inner());
            self.drain_cv.notify_all();
        }
    }

    #[inline]
    fn pin(self: &Arc<Self>) -> Option<ProcessGuard> {
        if self.proc_ptr.load(Ordering::Acquire) == 0 {
            return None;
        }
        self.active_borrows.fetch_add(1, Ordering::SeqCst);
        let ptr = self.proc_ptr.load(Ordering::SeqCst);
        if ptr == 0 {
            self.release_borrow();
            return None;
        }
        Some(ProcessGuard {
            slot: Arc::clone(self),
            ptr: ptr as *const Process,
        })
    }

    fn drain_borrows_locked(&self) {
        self.draining.store(true, Ordering::SeqCst);
        if self.active_borrows.load(Ordering::SeqCst) > 0 {
            let mut g = self.drain_mu.lock().unwrap_or_else(|e| e.into_inner());
            while self.active_borrows.load(Ordering::Acquire) > 0 {
                g = self.drain_cv.wait(g).unwrap_or_else(|e| e.into_inner());
            }
        }
        self.draining.store(false, Ordering::Release);
    }
}

#[derive(Default)]
struct ServiceRegistry {
    services: HashMap<String, GlobalPortId>,
    parked_services: HashMap<String, GlobalPortId>,
}

#[derive(Default)]
struct ActivationState {
    activating: HashMap<String, Instant>,
    failed_services: HashMap<String, Instant>,
}

#[derive(Default)]
struct HotPairSampler {
    window_start: Option<Instant>,
    counts: FxHashMap<(u32, u32), u32>,
}

struct HubTables {
    next_port_id: AtomicU64,
    process_shards: [RwLock<FxHashMap<u32, Arc<ProcessSlot>>>; PROCESS_SHARDS],
    ports: [RwLock<FxHashMap<GlobalPortId, Arc<PortChannel>>>; PORT_SHARDS],
    service_registry: RwLock<ServiceRegistry>,
    activation: Mutex<ActivationState>,
    service_ready: Condvar,
    spawner: RwLock<Option<OnDemandSpawner>>,
    exec_spawner: RwLock<Option<OnDemandExecSpawner>>,
    task_ports_by_pid: RwLock<FxHashMap<u32, GlobalPortId>>,
    host_special_ports: RwLock<FxHashMap<u32, GlobalPortId>>,
    absent_lookup_rates: Mutex<FxHashMap<(u32, u64), (Instant, u32)>>,
    hot_pair_sampler: Mutex<HotPairSampler>,
    hot_pair_logged: AtomicU8,
    pending_lookup_count: AtomicUsize,
    lookup_name_count: AtomicUsize,
    status_bar_gid: AtomicU64,
    system_status_pid: AtomicU32,
    springboard_pid: AtomicU32,
    posterboard_pid: AtomicU32,
}

impl HubTables {
    fn new() -> Self {
        Self {
            next_port_id: AtomicU64::new(1),
            process_shards: std::array::from_fn(|_| RwLock::new(FxHashMap::default())),
            ports: std::array::from_fn(|_| RwLock::new(FxHashMap::default())),
            service_registry: RwLock::new(ServiceRegistry::default()),
            activation: Mutex::new(ActivationState::default()),
            service_ready: Condvar::new(),
            spawner: RwLock::new(None),
            exec_spawner: RwLock::new(None),
            task_ports_by_pid: RwLock::new(FxHashMap::default()),
            host_special_ports: RwLock::new(FxHashMap::default()),
            absent_lookup_rates: Mutex::new(FxHashMap::default()),
            hot_pair_sampler: Mutex::new(HotPairSampler::default()),
            hot_pair_logged: AtomicU8::new(0),
            pending_lookup_count: AtomicUsize::new(0),
            lookup_name_count: AtomicUsize::new(0),
            status_bar_gid: AtomicU64::new(0),
            system_status_pid: AtomicU32::new(0),
            springboard_pid: AtomicU32::new(0),
            posterboard_pid: AtomicU32::new(0),
        }
    }

    #[inline]
    fn port_shard_idx(id: GlobalPortId) -> usize {
        (id.0 as usize) & (PORT_SHARDS - 1)
    }

    #[inline]
    fn process_shard_idx(pid: u32) -> usize {
        (pid as usize) & (PROCESS_SHARDS - 1)
    }

    #[inline]
    fn alloc_global_id(&self) -> GlobalPortId {
        GlobalPortId(self.next_port_id.fetch_add(1, Ordering::Relaxed))
    }

    #[inline]
    fn get_port_channel(&self, id: GlobalPortId) -> Option<Arc<PortChannel>> {
        let shard = self.ports[Self::port_shard_idx(id)]
            .read()
            .unwrap_or_else(|e| e.into_inner());
        shard.get(&id).cloned()
    }

    #[inline]
    fn insert_port_channel(&self, ch: Arc<PortChannel>) {
        let mut shard = self.ports[Self::port_shard_idx(ch.id)]
            .write()
            .unwrap_or_else(|e| e.into_inner());
        shard.insert(ch.id, ch);
    }

    #[inline]
    fn remove_port_channel(&self, id: GlobalPortId) -> Option<Arc<PortChannel>> {
        let mut shard = self.ports[Self::port_shard_idx(id)]
            .write()
            .unwrap_or_else(|e| e.into_inner());
        shard.remove(&id)
    }

    #[inline]
    fn get_process_slot(&self, pid: u32) -> Option<Arc<ProcessSlot>> {
        let shard = self.process_shards[Self::process_shard_idx(pid)]
            .read()
            .unwrap_or_else(|e| e.into_inner());
        shard.get(&pid).cloned()
    }

    #[inline]
    fn pin_process(&self, pid: u32) -> Option<ProcessGuard> {
        self.get_process_slot(pid)?.pin()
    }

    fn ensure_process_slot(&self, process: &Process, overwrite_ptr: bool) -> Arc<ProcessSlot> {
        let pid = process.pid;
        let ptr = process as *const Process as usize;
        let shard_idx = Self::process_shard_idx(pid);
        if !overwrite_ptr {
            let shard = self.process_shards[shard_idx]
                .read()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(slot) = shard.get(&pid) {
                if !slot.unregistered.load(Ordering::Acquire) {
                    return Arc::clone(slot);
                }
            }
        }
        loop {
            let slot = {
                let mut shard = self.process_shards[shard_idx]
                    .write()
                    .unwrap_or_else(|e| e.into_inner());
                if let Some(existing) = shard.get(&pid) {
                    Arc::clone(existing)
                } else {
                    let created = ProcessSlot::new(pid, ptr);
                    shard.insert(pid, Arc::clone(&created));
                    return created;
                }
            };
            if !overwrite_ptr {
                if !slot.unregistered.load(Ordering::Acquire) {
                    return slot;
                }
                std::thread::yield_now();
                continue;
            }
            let _life = slot.lifecycle_mu.lock().unwrap_or_else(|e| e.into_inner());
            if slot.unregistered.load(Ordering::Acquire) {
                continue;
            }
            slot.proc_ptr.store(ptr, Ordering::SeqCst);
            return slot;
        }
    }

    fn cached_process_role_for_slot(&self, slot: &ProcessSlot) -> u8 {
        if slot.pid <= 1 {
            return 0;
        }
        let cached = slot.role.load(Ordering::Acquire);
        if cached != 0 {
            return cached;
        }
        self.compute_and_store_role(slot.pid, Some(slot))
    }

    fn cached_process_role_by_pid(&self, pid: u32) -> u8 {
        if pid <= 1 {
            return 0;
        }
        if let Some(slot) = self.get_process_slot(pid) {
            return self.cached_process_role_for_slot(&slot);
        }
        self.compute_and_store_role(pid, None)
    }

    fn compute_and_store_role(&self, pid: u32, slot: Option<&ProcessSlot>) -> u8 {
        let exe = crate::darwin::vpm_proc::executable_of(pid);
        if exe.is_empty() || exe.ends_with("/xpcproxy") {
            return 0;
        }
        let mut role = ROLE_CHECKED;
        if exe.ends_with("/systemstatusd") {
            role |= ROLE_SYSTEM_STATUS;
            self.system_status_pid.store(pid, Ordering::Release);
        } else if exe.ends_with("/SpringBoard") {
            role |= ROLE_SPRINGBOARD;
            self.springboard_pid.store(pid, Ordering::Release);
        } else if exe.ends_with("/PosterBoard") {
            role |= ROLE_POSTERBOARD;
            self.posterboard_pid.store(pid, Ordering::Release);
        } else if exe.ends_with("/securityd") {
            role |= ROLE_SECURITYD;
        } else if exe.ends_with("/mobileactivationd") {
            role |= ROLE_MOBILEACTIVATIOND;
        }
        if let Some(s) = slot {
            s.role.store(role, Ordering::Release);
        }
        role
    }
}

#[cfg(test)]
struct TestHubState {
    bindings: FxHashMap<(u32, u32), PortBinding>,
    port_lookup_names: HashMap<GlobalPortId, String>,
}

#[cfg(test)]
struct TestHubGuard<'a> {
    tables: &'a Arc<HubTables>,
    state: TestHubState,
    initial_names: HashMap<GlobalPortId, String>,
}

#[cfg(test)]
impl TestHubGuard<'_> {
    fn sync_names(&mut self) {
        for (&gid, name) in &self.state.port_lookup_names {
            if self.initial_names.get(&gid) != Some(name) {
                if let Some(ch) = self.tables.get_port_channel(gid) {
                    let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                    if q.lookup_name.is_none() {
                        self.tables.lookup_name_count.fetch_add(1, Ordering::Relaxed);
                    }
                    q.lookup_name = Some(name.clone());
                }
            }
        }
        self.initial_names = self.state.port_lookup_names.clone();
    }
}

#[cfg(test)]
impl Drop for TestHubGuard<'_> {
    fn drop(&mut self) {
        self.sync_names();
    }
}

#[cfg(test)]
impl std::ops::Deref for TestHubGuard<'_> {
    type Target = TestHubState;
    fn deref(&self) -> &Self::Target {
        &self.state
    }
}

#[cfg(test)]
impl std::ops::DerefMut for TestHubGuard<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.state
    }
}

#[cfg(test)]
struct TestHubInner {
    tables: Arc<HubTables>,
}

#[cfg(test)]
impl TestHubInner {
    fn lock(&self) -> Result<TestHubGuard<'_>, std::convert::Infallible> {
        let mut bindings = FxHashMap::default();
        for shard_lock in &self.tables.process_shards {
            let slots: Vec<Arc<ProcessSlot>> = {
                let shard = shard_lock.read().unwrap_or_else(|e| e.into_inner());
                shard.values().cloned().collect()
            };
            for slot in slots {
                let b = slot.bindings.read().unwrap_or_else(|e| e.into_inner());
                for (&local_port, &binding) in &b.by_local {
                    bindings.insert((slot.pid, local_port), binding);
                }
            }
        }
        let mut port_lookup_names = HashMap::new();
        for shard_lock in &self.tables.ports {
            let channels: Vec<Arc<PortChannel>> = {
                let shard = shard_lock.read().unwrap_or_else(|e| e.into_inner());
                shard.values().cloned().collect()
            };
            for ch in channels {
                let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(ref name) = q.lookup_name {
                    port_lookup_names.insert(ch.id, name.clone());
                }
            }
        }
        let initial_names = port_lookup_names.clone();
        Ok(TestHubGuard {
            tables: &self.tables,
            state: TestHubState {
                bindings,
                port_lookup_names,
            },
            initial_names,
        })
    }
}

pub struct MachHub {
    tables: Arc<HubTables>,
    native_logd: crate::services::NativeLogdEngine,
    native_notifyd: crate::services::NativeNotifydEngine,
    native_cfprefsd: crate::services::NativeCfprefsdEngine,
    native_timed: crate::services::NativeTimedEngine,
    #[cfg(test)]
    inner: TestHubInner,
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
        let tables = Arc::new(HubTables::new());
        Self {
            #[cfg(test)]
            inner: TestHubInner {
                tables: Arc::clone(&tables),
            },
            tables,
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
        let proc_ref = unsafe { &*process };
        let _ = self.tables.ensure_process_slot(proc_ref, true);
    }

    /// Detach a virtual `Process` pointer prior to `Process::drop` during an in-place
    /// `POSIX_SPAWN_SETEXEC` / `execve` replacement, preserving all Mach ports and
    /// service registrations while ensuring no peer dereferences the old `Process`.
    pub fn detach_process_for_exec(&self, pid: u32) {
        if let Some(slot) = self.tables.get_process_slot(pid) {
            let _life = slot.lifecycle_mu.lock().unwrap_or_else(|e| e.into_inner());
            slot.proc_ptr.swap(0, Ordering::SeqCst);
            slot.drain_borrows_locked();
        }
    }

    /// Returns true when `(pid, local_port)` is a private reply port previously
    /// sent to a peer (`last_reply_context` present) whose peer has already
    /// consumed/destroyed its send-once right (`send_holders.is_empty()`),
    /// meaning no peer can ever deliver a reply on this port.
    pub fn is_orphaned_reply_port(&self, pid: u32, local_port: u32) -> bool {
        let Some(slot) = self.tables.get_process_slot(pid) else {
            return false;
        };
        let binding = {
            let b = slot.bindings.read().unwrap_or_else(|e| e.into_inner());
            b.by_local.get(&local_port).copied()
        };
        let Some(binding) = binding else {
            return false;
        };
        let Some(ch) = self.tables.get_port_channel(binding.global_id) else {
            return false;
        };
        let is_orphan_port = {
            let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
            q.owner_pid == pid && q.owner_port == local_port && q.send_holders.is_empty()
        };
        if !is_orphan_port {
            return false;
        }
        let ctx_opt = {
            let ctxs = slot.reply_contexts.lock().unwrap_or_else(|e| e.into_inner());
            ctxs.get(&local_port).copied()
        };
        let Some(ctx) = ctx_opt else {
            return false;
        };
        self.is_process_live(ctx.dest_pid)
            && self.tables.get_port_channel(ctx.dest_global_id).is_some()
    }

    /// Returns true when `(pid, local_port)` has never been bound into
    /// `MachHub` (no cross-process peer holds a send/send-once right to it).
    pub fn is_local_only_port(&self, pid: u32, local_port: u32) -> bool {
        let Some(slot) = self.tables.get_process_slot(pid) else {
            return true;
        };
        let b = slot.bindings.read().unwrap_or_else(|e| e.into_inner());
        !b.by_local.contains_key(&local_port)
    }

    /// Describe who owns or holds send/send-once rights to `(pid, local_port)` for
    /// non-intrusive Simulator IPC wait diagnostics.
    pub fn describe_port_target(&self, pid: u32, local_port: u32) -> String {
        let Some(slot) = self.tables.get_process_slot(pid) else {
            return "local-only".into();
        };
        let binding = {
            let b = slot.bindings.read().unwrap_or_else(|e| e.into_inner());
            b.by_local.get(&local_port).copied()
        };
        let Some(binding) = binding else {
            return "local-only".into();
        };
        let gid = binding.global_id;
        let Some(ch) = self.tables.get_port_channel(gid) else {
            return format!("gid={} unmapped", gid.0);
        };
        let (owner_pid, owner_port, holders, svc_opt) = {
            let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
            (
                q.owner_pid,
                q.owner_port,
                q.send_holders.clone(),
                q.lookup_name.clone().or_else(|| q.pending_lookup.clone()),
            )
        };
        let mut peers = Vec::new();
        for holder in holders {
            if holder.pid == pid {
                peers.push(format!("self@0x{:x}", holder.port));
            } else {
                let exe = crate::darwin::vpm_proc::executable_of(holder.pid);
                peers.push(format!("peer={}({exe})@0x{:x}", holder.pid, holder.port));
            }
        }
        let svc_suffix = svc_opt
            .map(|svc| format!(" svc={svc}"))
            .unwrap_or_default();
        let ctx_opt = {
            let ctxs = slot.reply_contexts.lock().unwrap_or_else(|e| e.into_inner());
            ctxs.get(&local_port).copied()
        };
        let mut ctx_suffix = String::new();
        if let Some(ctx) = ctx_opt {
            let dst_exe = crate::darwin::vpm_proc::executable_of(ctx.dest_pid);
            let short_dst = dst_exe.rsplit('/').next().unwrap_or(&dst_exe);
            let dst_svc = self
                .tables
                .get_port_channel(ctx.dest_global_id)
                .and_then(|c| {
                    let q = c.queue.lock().unwrap_or_else(|e| e.into_inner());
                    q.lookup_name.clone().or_else(|| q.pending_lookup.clone())
                })
                .unwrap_or_else(|| "?".to_string());
            ctx_suffix = format!(
                " last=to={}({short_dst})@0x{:x}/svc={dst_svc}/id=0x{:x}",
                ctx.dest_pid, ctx.dest_local_port, ctx.msg_id
            );
        }
        format!(
            "gid={} owner={}@0x{:x} holders=[{}]{svc_suffix}{ctx_suffix}",
            gid.0,
            owner_pid,
            owner_port,
            peers.join(",")
        )
    }

    /// Compact per-entry listing of messages queued in `launchd` (`pid=1`) with resolved
    /// service names so `hilog` never truncates them.
    pub fn debug_launchd_inbox_lines(&self, limit: usize) -> Vec<String> {
        let Some(slot1) = self.tables.get_process_slot(1) else {
            return Vec::new();
        };
        let ordered = {
            let Some(proc_ref) = slot1.pin() else {
                return Vec::new();
            };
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
        let dest_ports: Vec<u32> = ordered.iter().map(|&(_, d, _, _)| d).collect();
        let gids: FxHashMap<u32, GlobalPortId> = {
            let b = slot1.bindings.read().unwrap_or_else(|e| e.into_inner());
            dest_ports
                .into_iter()
                .filter_map(|p| b.by_local.get(&p).map(|bind| (p, bind.global_id)))
                .collect()
        };
        let svc_names_snapshot: Vec<(String, GlobalPortId)> = {
            let reg = self
                .tables
                .service_registry
                .read()
                .unwrap_or_else(|e| e.into_inner());
            reg.services.iter().map(|(k, &v)| (k.clone(), v)).collect()
        };
        let mut lines = Vec::new();
        for (_, dest_port, sender_pid, id) in ordered {
            let gid = gids.get(&dest_port).copied().unwrap_or(GlobalPortId(0));
            let lookup_name = if gid.0 != 0 {
                self.tables.get_port_channel(gid).and_then(|c| {
                    let q = c.queue.lock().unwrap_or_else(|e| e.into_inner());
                    q.lookup_name.clone()
                })
            } else {
                None
            };
            let svc = lookup_name.unwrap_or_else(|| {
                svc_names_snapshot
                    .iter()
                    .find(|(_, g)| *g == gid)
                    .map(|(k, _)| k.clone())
                    .unwrap_or_else(|| "?".to_string())
            });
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
        let Some(slot) = self.tables.get_process_slot(target_pid) else {
            return (format!("pid={target_pid} not-registered"), String::new());
        };
        let Some(proc_ref) = slot.pin() else {
            return (format!("pid={target_pid} detached-for-exec"), String::new());
        };
        let inbox = proc_ref.vpm_inbox.debug_summary();
        let kq = proc_ref.workqueue.debug_summary(&proc_ref);
        let peek_items = if target_pid == 1 {
            proc_ref.vpm_inbox.peek_ports_and_senders(8)
        } else {
            Vec::new()
        };
        drop(proc_ref);

        let mut port_names = String::new();
        if target_pid == 1 && !peek_items.is_empty() {
            let mut seen = Vec::new();
            let mut unique_items = Vec::new();
            for item in peek_items {
                if !seen.contains(&item.0) {
                    seen.push(item.0);
                    unique_items.push(item);
                }
            }
            let gids: FxHashMap<u32, GlobalPortId> = {
                let b = slot.bindings.read().unwrap_or_else(|e| e.into_inner());
                unique_items
                    .iter()
                    .filter_map(|&(p, _)| b.by_local.get(&p).map(|bind| (p, bind.global_id)))
                    .collect()
            };
            let services: Vec<(String, GlobalPortId)> = {
                let reg = self
                    .tables
                    .service_registry
                    .read()
                    .unwrap_or_else(|e| e.into_inner());
                reg.services.iter().map(|(k, &v)| (k.clone(), v)).collect()
            };
            for (local_port, sender_pid) in unique_items {
                let gid = gids.get(&local_port).copied().unwrap_or(GlobalPortId(0));
                let svc = services
                    .iter()
                    .find(|(_, g)| *g == gid)
                    .map(|(k, _)| k.as_str())
                    .unwrap_or("?");
                let exe = crate::darwin::vpm_proc::executable_of(sender_pid);
                if !port_names.is_empty() {
                    port_names.push(',');
                }
                port_names.push_str(&format!(
                    "0x{:x}=gid{}({svc},from={}={exe})",
                    local_port, gid.0, sender_pid
                ));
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
        let slot = self.tables.ensure_process_slot(process, false);
        let Ok(target_gid) = self.ensure_global_port(process, &slot, target_port) else {
            return None;
        };
        let new_notify_gid = if notify_port == 0 || notify_port == u32::MAX {
            None
        } else {
            self.ensure_global_port(process, &slot, notify_port).ok()
        };
        let target_ch = self.tables.get_port_channel(target_gid)?;
        let prev_gid = {
            let mut q = target_ch.queue.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::replace(&mut q.port_destroyed_notify, new_notify_gid)
        };
        if !want_previous {
            return None;
        }
        let prev_gid = prev_gid?;
        let prev_ch = self.tables.get_port_channel(prev_gid)?;
        let prev_so = process.ports.allocate_external_send_once()?;
        {
            let mut q = prev_ch.queue.lock().unwrap_or_else(|e| e.into_inner());
            if q.closed {
                drop(q);
                let _ = process.ports.discard_send_once(prev_so);
                let _ = process.ports.deallocate(prev_so);
                return None;
            }
            q.send_holders.push(SendHolder {
                pid: process.pid,
                port: prev_so,
                is_send_once: true,
            });
        }
        {
            let mut b = slot.bindings.write().unwrap_or_else(|e| e.into_inner());
            b.insert(
                prev_so,
                PortBinding {
                    global_id: prev_gid,
                    is_send_once: true,
                },
                false,
            );
        }
        Some(prev_so)
    }

    /// Return whether `(pid, port)` has a live hub-level `MACH_NOTIFY_PORT_DESTROYED` (69)
    /// notification armed (even if armed by a prior owner before `MOVE_RECEIVE`).
    pub fn has_port_destroyed_notify(&self, pid: u32, port: u32) -> bool {
        let Some(slot) = self.tables.get_process_slot(pid) else {
            return false;
        };
        let gid = {
            let b = slot.bindings.read().unwrap_or_else(|e| e.into_inner());
            b.by_local.get(&port).map(|x| x.global_id)
        };
        let Some(gid) = gid else {
            return false;
        };
        let Some(ch) = self.tables.get_port_channel(gid) else {
            return false;
        };
        let ngid = {
            let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
            q.port_destroyed_notify
        };
        ngid.is_some_and(|n| self.tables.get_port_channel(n).is_some())
    }

    /// Allocate a receive right in `receiver` for `global_id`, or upgrade an
    /// existing non-send-once `SEND` right that `receiver` already holds for
    /// `global_id` in-place to `RECEIVE | SEND` (matching XNU `ipc_right_copyout`
    /// so `launchd` gets back the exact original port name on `PORT_DESTROYED`).
    fn allocate_or_upgrade_receive(
        &self,
        global_id: GlobalPortId,
        channel: &Arc<PortChannel>,
        receiver: &Process,
        receiver_slot: &Arc<ProcessSlot>,
    ) -> Option<(u32, bool)> {
        let existing = {
            let mut b = receiver_slot
                .bindings
                .write()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(found) = b.find_upgradeable_send(global_id, receiver) {
                if receiver.ports.grant_receive_on_existing_send(found) {
                    b.insert(
                        found,
                        PortBinding {
                            global_id,
                            is_send_once: false,
                        },
                        false,
                    );
                    Some(found)
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some(port) = existing {
            let mut q = channel.queue.lock().unwrap_or_else(|e| e.into_inner());
            q.send_holders
                .retain(|h| !(h.pid == receiver.pid && h.port == port));
            return Some((port, true));
        }
        let new_recv = receiver.ports.allocate_receive()?;
        crate::darwin::iokit_sim::remove_port(receiver.pid, new_recv);
        {
            let mut b = receiver_slot
                .bindings
                .write()
                .unwrap_or_else(|e| e.into_inner());
            b.insert(
                new_recv,
                PortBinding {
                    global_id,
                    is_send_once: false,
                },
                false,
            );
        }
        Some((new_recv, false))
    }

    fn enqueue_port_destroyed_notification(
        notifier: &Process,
        notify_port: u32,
        moved_recv_port: u32,
    ) {
        if notify_port == 0 || moved_recv_port == 0 || !notifier.ports.has_receive(notify_port) {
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
            notifier.workqueue.machport_message_arrived(&notifier.ports, notify_port);
            notifier.workqueue.dispatch_manager_message_arrived();
            notifier.xpc.notify();
        }
    }

    fn enqueue_dead_name_notification(holder: &Process, dead_port: u32) {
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
                sender_pid: 0,
                sender_uid: 0,
                sender_tid: 0,
            });
            holder.workqueue.machport_message_arrived(&holder.ports, notify_port);
            holder.workqueue.dispatch_manager_message_arrived();
            holder.xpc.notify();
        }
    }

    fn enqueue_send_once_notification_proc(owner: &Process, owner_port: u32) {
        if owner_port == 0 || !owner.ports.has_receive(owner_port) {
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
            owner.workqueue.machport_message_arrived(&owner.ports, owner_port);
            owner.xpc.notify();
        }
    }

    fn notify_send_once_owner_pid(&self, owner_pid: u32, owner_port: u32) {
        if owner_pid == 0 || owner_port == 0 {
            return;
        }
        if let Some(owner) = self.tables.pin_process(owner_pid) {
            Self::enqueue_send_once_notification_proc(&owner, owner_port);
        }
    }

    fn attempt_rescue_port(
        &self,
        ch: &Arc<PortChannel>,
        dying_pid: u32,
        dying_proc: Option<&Process>,
        keep_caller_send: bool,
    ) -> Option<(u32, u32, u32, bool)> {
        let (old_port, notify_gid) = {
            let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
            if q.closed || q.owner_pid != dying_pid || q.owner_port == 0 {
                return None;
            }
            let notify_gid = q.port_destroyed_notify?;
            if notify_gid == ch.id {
                return None;
            }
            (q.owner_port, notify_gid)
        };
        let notify_ch = self.tables.get_port_channel(notify_gid)?;
        let (notifier_pid, notify_port) = {
            let nq = notify_ch.queue.lock().unwrap_or_else(|e| e.into_inner());
            if nq.closed || nq.owner_pid == 0 || nq.owner_port == 0 {
                return None;
            }
            if !keep_caller_send && nq.owner_pid == dying_pid {
                return None;
            }
            (nq.owner_pid, nq.owner_port)
        };
        let notifier_slot = self.tables.get_process_slot(notifier_pid)?;
        let notifier_guard = notifier_slot.pin()?;
        let (new_recv, upgraded_existing) =
            self.allocate_or_upgrade_receive(ch.id, ch, &notifier_guard, &notifier_slot)?;

        // Re-lock target channel and re-verify state before committing ownership transfer.
        {
            let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
            if q.closed
                || q.owner_pid != dying_pid
                || q.owner_port != old_port
                || q.port_destroyed_notify != Some(notify_gid)
            {
                drop(q);
                if !upgraded_existing {
                    let mut b = notifier_slot
                        .bindings
                        .write()
                        .unwrap_or_else(|e| e.into_inner());
                    b.remove(new_recv);
                    drop(b);
                    let _ = notifier_guard.ports.destroy(new_recv);
                }
                return None;
            }
            q.port_destroyed_notify = None;
            q.owner_pid = notifier_pid;
            q.owner_port = new_recv;
            ch.owner_pid_hint.store(notifier_pid, Ordering::Release);
            if keep_caller_send {
                if notifier_pid != dying_pid {
                    q.push_send_holder_unique(SendHolder {
                        pid: dying_pid,
                        port: old_port,
                        is_send_once: false,
                    });
                }
            } else {
                q.send_holders.retain(|h| h.pid != dying_pid);
            }
        }
        ch.quiesce_prev_deliveries();

        if let Some(dying_slot) = self.tables.get_process_slot(dying_pid) {
            let mut b = dying_slot
                .bindings
                .write()
                .unwrap_or_else(|e| e.into_inner());
            if !keep_caller_send {
                b.remove(old_port);
            } else {
                b.insert(
                    old_port,
                    PortBinding {
                        global_id: ch.id,
                        is_send_once: false,
                    },
                    true,
                );
            }
        }

        let mut had_queued = false;
        if let Some(dying) = dying_proc {
            let drained = dying.vpm_inbox.drain_for_port(old_port);
            had_queued = !drained.is_empty();
            for mut queued in drained {
                if notifier_pid == dying_pid {
                    queued.dest_port = new_recv;
                } else {
                    self.retranslate_queued_message(
                        dying,
                        &notifier_guard,
                        &mut queued,
                        new_recv,
                    );
                }
                let _ = notifier_guard.vpm_inbox.push(queued);
            }
        }
        Some((notifier_pid, notify_port, new_recv, had_queued))
    }

    /// Unregister a virtual `Process` on exit/drop, returning any ports armed
    /// with `MACH_NOTIFY_PORT_DESTROYED` (69) back to their notifier (e.g.
    /// `launchd`), removing remaining services, firing `MACH_NOTIFY_DEAD_NAME`
    /// (72) on peer send rights, and releasing cross-process bindings.
    pub fn unregister_process(&self, pid: u32) {
        self.native_notifyd.unregister_pid(pid);
        crate::iosurface::table().cleanup_process(pid, None);
        crate::darwin::iokit_sim::cleanup_process(pid);

        let slot_opt = self.tables.get_process_slot(pid);
        let dying_proc_ptr = if let Some(ref slot) = slot_opt {
            let _life = slot.lifecycle_mu.lock().unwrap_or_else(|e| e.into_inner());
            slot.unregistered.store(true, Ordering::SeqCst);
            {
                let mut shard = self.tables.process_shards[HubTables::process_shard_idx(pid)]
                    .write()
                    .unwrap_or_else(|e| e.into_inner());
                if shard.get(&pid).is_some_and(|cur| Arc::ptr_eq(cur, slot)) {
                    shard.remove(&pid);
                }
            }
            let old_ptr = slot.proc_ptr.swap(0, Ordering::SeqCst);
            slot.drain_borrows_locked();
            old_ptr
        } else {
            0
        };

        let tport_gid = {
            let mut tp = self
                .tables
                .task_ports_by_pid
                .write()
                .unwrap_or_else(|e| e.into_inner());
            tp.remove(&pid)
        };

        let dying_proc_opt = if dying_proc_ptr != 0 {
            Some(unsafe { &*(dying_proc_ptr as *const Process) })
        } else {
            None
        };

        // Collect all ports currently owned by `pid`.
        let mut owned_channels: Vec<Arc<PortChannel>> = Vec::new();
        for shard_lock in &self.tables.ports {
            let shard = shard_lock.read().unwrap_or_else(|e| e.into_inner());
            for ch in shard.values() {
                if ch.owner_pid_hint.load(Ordering::Acquire) == pid || tport_gid == Some(ch.id) {
                    owned_channels.push(Arc::clone(ch));
                }
            }
        }

        let mut destroyed_channels: Vec<Arc<PortChannel>> = Vec::new();
        let mut pd_notifications: Vec<(u32, u32, u32)> = Vec::new();
        let mut rescued_wakes: Vec<(u32, u32)> = Vec::new();

        for ch in owned_channels {
            let is_owned = {
                let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                !q.closed && q.owner_pid == pid
            };
            if !is_owned {
                continue;
            }
            if let Some((notifier_pid, notify_port, new_recv, had_queued)) =
                self.attempt_rescue_port(&ch, pid, dying_proc_opt, false)
            {
                if had_queued {
                    rescued_wakes.push((notifier_pid, new_recv));
                }
                pd_notifications.push((notifier_pid, notify_port, new_recv));
                continue;
            }
            destroyed_channels.push(ch);
        }

        let destroyed_set: HashSet<GlobalPortId> =
            destroyed_channels.iter().map(|c| c.id).collect();
        if !destroyed_set.is_empty() {
            {
                let mut reg = self
                    .tables
                    .service_registry
                    .write()
                    .unwrap_or_else(|e| e.into_inner());
                reg.services.retain(|_, id| !destroyed_set.contains(id));
            }
            {
                let mut hsp = self
                    .tables
                    .host_special_ports
                    .write()
                    .unwrap_or_else(|e| e.into_inner());
                hsp.retain(|_, id| !destroyed_set.contains(id));
            }
            let sb_gid = self.tables.status_bar_gid.load(Ordering::Acquire);
            if sb_gid != 0 && destroyed_set.contains(&GlobalPortId(sb_gid)) {
                self.tables
                    .status_bar_gid
                    .compare_exchange(sb_gid, 0, Ordering::AcqRel, Ordering::Acquire)
                    .ok();
            }
        }

        self.tables.system_status_pid.compare_exchange(pid, 0, Ordering::AcqRel, Ordering::Acquire).ok();
        self.tables.springboard_pid.compare_exchange(pid, 0, Ordering::AcqRel, Ordering::Acquire).ok();
        self.tables.posterboard_pid.compare_exchange(pid, 0, Ordering::AcqRel, Ordering::Acquire).ok();

        let mut dead_notifications: Vec<(u32, u32)> = Vec::new();
        let mut released_surfaces: Vec<u32> = Vec::new();

        for ch in &destroyed_channels {
            self.tables.remove_port_channel(ch.id);
            let holders = {
                let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                q.closed = true;
                q.owner_pid = 0;
                q.owner_port = 0;
                ch.owner_pid_hint.store(0, Ordering::Release);
                if q.lookup_name.take().is_some() {
                    self.tables.lookup_name_count.fetch_sub(1, Ordering::Relaxed);
                }
                if q.pending_lookup.take().is_some() {
                    self.tables
                        .pending_lookup_count
                        .fetch_sub(1, Ordering::Relaxed);
                }
                match std::mem::replace(&mut q.kobject, PortKobject::None) {
                    PortKobject::IoSurface(surf_id) => released_surfaces.push(surf_id),
                    PortKobject::Semaphore(sem) => sem.destroy(),
                    _ => {}
                }
                ch.not_empty.notify_all();
                ch.not_full.notify_all();
                std::mem::take(&mut q.send_holders)
            };
            for holder in holders {
                if holder.pid != pid {
                    dead_notifications.push((holder.pid, holder.port));
                    if let Some(holder_slot) = self.tables.get_process_slot(holder.pid) {
                        let mut b = holder_slot
                            .bindings
                            .write()
                            .unwrap_or_else(|e| e.into_inner());
                        b.remove(holder.port);
                    }
                }
            }
        }

        // Release all bindings owned by `pid` (including send & send-once rights to surviving ports).
        let mut released = HashSet::new();
        let mut send_once_notifications: Vec<(u32, u32)> = Vec::new();
        let mut orphan_candidates: Vec<Arc<PortChannel>> = Vec::new();

        if let Some(ref slot) = slot_opt {
            let drained_bindings = {
                let mut b = slot.bindings.write().unwrap_or_else(|e| e.into_inner());
                b.clear_all()
            };
            {
                let mut ctxs = slot.reply_contexts.lock().unwrap_or_else(|e| e.into_inner());
                ctxs.clear();
            }
            for (local_port, binding) in drained_bindings {
                if destroyed_set.contains(&binding.global_id) {
                    continue;
                }
                let Some(ch) = self.tables.get_port_channel(binding.global_id) else {
                    continue;
                };
                let (owner_target, became_orphan, is_live_non_so) = {
                    let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                    q.send_holders
                        .retain(|h| !(h.pid == pid && h.port == local_port));
                    let owner_target = if binding.is_send_once
                        && q.owner_pid != 0
                        && q.owner_pid != pid
                        && q.owner_port != 0
                    {
                        Some((q.owner_pid, q.owner_port))
                    } else {
                        None
                    };
                    let orphan = q.owner_pid == 0 && q.send_holders.is_empty();
                    let live_non_so = !binding.is_send_once && !q.closed && q.owner_pid != 0;
                    (owner_target, orphan, live_non_so)
                };
                if let Some(target) = owner_target {
                    send_once_notifications.push(target);
                }
                if is_live_non_so {
                    released.insert(binding.global_id);
                }
                if became_orphan {
                    orphan_candidates.push(ch);
                }
            }
        }

        // Also scrub any lingering `send_holders` references to `pid` (e.g. after `exec` rebinds)
        // and reap orphan kernel objects.
        for shard_lock in &self.tables.ports {
            let candidates: Vec<Arc<PortChannel>> = {
                let shard = shard_lock.read().unwrap_or_else(|e| e.into_inner());
                shard.values().cloned().collect()
            };
            for ch in candidates {
                let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                let before = q.send_holders.len();
                if before > 0 {
                    q.send_holders.retain(|h| h.pid != pid);
                }
                let removed_holder = q.send_holders.len() != before;
                let orphan = q.owner_pid == 0 && q.send_holders.is_empty() && !q.closed;
                if removed_holder && q.owner_pid != 0 && !q.closed {
                    released.insert(ch.id);
                }
                drop(q);
                if orphan {
                    orphan_candidates.push(ch);
                }
            }
        }

        let mut orphan_ids: Vec<GlobalPortId> = Vec::new();
        for ch in orphan_candidates {
            let removed = self.tables.remove_port_channel(ch.id);
            let Some(removed_ch) = removed else {
                continue;
            };
            let mut q = removed_ch.queue.lock().unwrap_or_else(|e| e.into_inner());
            if q.owner_pid != 0 || !q.send_holders.is_empty() {
                // Raced with a new holder or owner; re-insert and continue.
                let reinsert = Arc::clone(&removed_ch);
                drop(q);
                self.tables.insert_port_channel(reinsert);
                continue;
            }
            q.closed = true;
            if q.lookup_name.take().is_some() {
                self.tables.lookup_name_count.fetch_sub(1, Ordering::Relaxed);
            }
            if q.pending_lookup.take().is_some() {
                self.tables
                    .pending_lookup_count
                    .fetch_sub(1, Ordering::Relaxed);
            }
            match std::mem::replace(&mut q.kobject, PortKobject::None) {
                PortKobject::IoSurface(surf_id) => released_surfaces.push(surf_id),
                PortKobject::Semaphore(sem) => sem.destroy(),
                _ => {}
            }
            removed_ch.not_empty.notify_all();
            removed_ch.not_full.notify_all();
            orphan_ids.push(ch.id);
        }
        if !orphan_ids.is_empty() {
            let orphan_set: HashSet<GlobalPortId> = orphan_ids.into_iter().collect();
            let mut reg = self
                .tables
                .service_registry
                .write()
                .unwrap_or_else(|e| e.into_inner());
            reg.parked_services
                .retain(|_, v| !orphan_set.contains(v));
        }

        {
            let mut rates = self
                .tables
                .absent_lookup_rates
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            rates.retain(|&(p, _), _| p != pid);
        }

        for (notifier_pid, notify_port, new_recv) in pd_notifications {
            static PORT_DESTROYED_LOG_COUNT: std::sync::atomic::AtomicU32 =
                std::sync::atomic::AtomicU32::new(0);
            if let Some(notifier) = self.tables.pin_process(notifier_pid) {
                if notifier.pid == 1
                    && PORT_DESTROYED_LOG_COUNT.fetch_add(1, Ordering::Relaxed) < 32
                {
                    crate::darwin::xpc::console_line(
                        &notifier,
                        format_args!(
                            "SimPortDestroyed: dead_pid={pid} -> notifier=1 notify_port=0x{notify_port:x} recv_port=0x{new_recv:x}"
                        ),
                    );
                }
                Self::enqueue_port_destroyed_notification(&notifier, notify_port, new_recv);
            }
        }
        for (notifier_pid, new_recv) in rescued_wakes {
            if let Some(notifier) = self.tables.pin_process(notifier_pid) {
                notifier
                    .workqueue
                    .machport_message_arrived(&notifier.ports, new_recv);
                notifier.workqueue.dispatch_manager_message_arrived();
                notifier.xpc.notify();
            }
        }
        for (holder_pid, dead_port) in dead_notifications {
            if let Some(holder) = self.tables.pin_process(holder_pid) {
                Self::enqueue_dead_name_notification(&holder, dead_port);
            }
        }
        for (owner_pid, owner_port) in send_once_notifications {
            self.notify_send_once_owner_pid(owner_pid, owner_port);
        }
        std::sync::atomic::fence(Ordering::SeqCst);
        for gid in released {
            self.check_owner_no_senders(gid);
        }
        for surf_id in released_surfaces {
            crate::iosurface::table().release_global(surf_id);
        }
        self.tables.service_ready.notify_all();
    }

    // SEND_ONCE rights are independent of the ordinary send rights counted by
    // MACH_PORT_RECEIVE_STATUS and MACH_NOTIFY_NO_SENDERS.
    fn has_remote_senders_in_channel(ch: &Arc<PortChannel>, owner_pid: u32) -> bool {
        let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
        !q.closed && q.has_non_so_senders_for_other_pid(owner_pid)
    }

    pub(crate) fn has_senders(&self, owner: &Process, port: u32) -> bool {
        if owner.ports.has_send(port) {
            return true;
        }
        let Some(slot) = self.tables.get_process_slot(owner.pid) else {
            return false;
        };
        let gid = {
            let b = slot.bindings.read().unwrap_or_else(|e| e.into_inner());
            b.by_local.get(&port).map(|x| x.global_id)
        };
        let Some(gid) = gid else {
            return false;
        };
        let Some(ch) = self.tables.get_port_channel(gid) else {
            return false;
        };
        Self::has_remote_senders_in_channel(&ch, owner.pid)
    }

    fn check_no_senders_for_owner(&self, owner: &Process, port: u32, sync: u32) {
        let Some((id, notify)) = owner.ports.notification_info(port) else {
            return;
        };
        if id != MachNotifyId::NoSenders as u32 || owner.ports.has_send(port) {
            return;
        }
        std::sync::atomic::fence(Ordering::SeqCst);
        if let Some(slot) = self.tables.get_process_slot(owner.pid) {
            let gid = {
                let b = slot.bindings.read().unwrap_or_else(|e| e.into_inner());
                b.by_local.get(&port).map(|x| x.global_id)
            };
            if let Some(gid) = gid {
                if let Some(ch) = self.tables.get_port_channel(gid) {
                    if Self::has_remote_senders_in_channel(&ch, owner.pid) {
                        return;
                    }
                }
            }
        }
        let count = owner.ports.mscount(port).unwrap_or(0);
        if count >= sync && owner.ports.take_no_senders(port, notify) {
            crate::darwin::xpc::enqueue_kernel_notification(owner, notify, id, Some(count));
        }
    }

    pub(crate) fn check_no_senders(&self, owner: &Process, port: u32, sync: u32) {
        if !matches!(
            owner.ports.notification_info(port),
            Some((id, _)) if id == MachNotifyId::NoSenders as u32
        ) {
            return;
        }
        self.check_no_senders_for_owner(owner, port, sync);
    }

    fn check_owner_no_senders(&self, gid: GlobalPortId) {
        let Some(ch) = self.tables.get_port_channel(gid) else {
            return;
        };
        let (owner_pid, owner_port, has_remote) = {
            let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
            if q.closed || q.owner_pid == 0 || q.owner_port == 0 {
                return;
            }
            (
                q.owner_pid,
                q.owner_port,
                q.has_non_so_senders_for_other_pid(q.owner_pid),
            )
        };
        if has_remote {
            return;
        }
        std::sync::atomic::fence(Ordering::SeqCst);
        if let Some(owner) = self.tables.pin_process(owner_pid) {
            if owner.ports.has_receive(owner_port) {
                self.check_no_senders_for_owner(&owner, owner_port, 0);
            }
        }
    }

    /// Clean up stale `MachHub` send/binding entries when a process releases its
    /// last right on `port` so recycled `PortTable` names never collide with old
    /// `iokit_sim` or XPC bindings.
    pub fn unbind_deallocated_port(&self, pid: u32, port: u32) {
        if port == 0 || port == u32::MAX {
            return;
        }
        let Some(slot) = self.tables.get_process_slot(pid) else {
            return;
        };
        let binding = {
            let b = slot.bindings.read().unwrap_or_else(|e| e.into_inner());
            b.by_local.get(&port).copied()
        };
        let Some(binding) = binding else {
            return;
        };
        let mut notify_target = None;
        if let Some(ch) = self.tables.get_port_channel(binding.global_id) {
            let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
            if q.owner_pid == pid && q.owner_port == port {
                return;
            }
            q.send_holders
                .retain(|h| !(h.pid == pid && h.port == port));
            if binding.is_send_once && q.owner_pid != 0 && q.owner_port != 0 {
                notify_target = Some((q.owner_pid, q.owner_port));
            }
        }
        {
            let mut b = slot.bindings.write().unwrap_or_else(|e| e.into_inner());
            if b.by_local
                .get(&port)
                .is_some_and(|cur| cur.global_id == binding.global_id)
            {
                b.remove(port);
            }
        }
        std::sync::atomic::fence(Ordering::SeqCst);
        if !binding.is_send_once {
            self.check_owner_no_senders(binding.global_id);
        }
        if let Some((owner_pid, owner_port)) = notify_target {
            self.notify_send_once_owner_pid(owner_pid, owner_port);
        }
    }

    /// Release an unused cross-process `SEND_ONCE` right `(process.pid, name)` and
    /// deliver `MACH_NOTIFY_SEND_ONCE` (71) to the peer receive owner.
    pub fn drop_external_send_once(&self, process: &Process, name: u32) -> Option<u32> {
        if name == 0 || name == u32::MAX {
            return None;
        }
        let slot = self.tables.get_process_slot(process.pid)?;
        let binding = {
            let mut b = slot.bindings.write().unwrap_or_else(|e| e.into_inner());
            let found = b.by_local.get(&name).copied()?;
            if !found.is_send_once {
                return None;
            }
            b.remove(name);
            found
        };
        let mut owner_target = None;
        if let Some(ch) = self.tables.get_port_channel(binding.global_id) {
            let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
            q.send_holders
                .retain(|h| !(h.pid == process.pid && h.port == name));
            if q.owner_pid != 0 && q.owner_port != 0 {
                owner_target = Some((q.owner_pid, q.owner_port));
            }
        }
        if let Some((owner_pid, owner_port)) = owner_target {
            self.notify_send_once_owner_pid(owner_pid, owner_port);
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
        let Some(slot) = self.tables.get_process_slot(pid) else {
            return false;
        };
        let Some(binding) = ({
            let b = slot.bindings.read().unwrap_or_else(|e| e.into_inner());
            b.by_local.get(&port).copied()
        }) else {
            return false;
        };
        let gid = binding.global_id;
        let Some(ch) = self.tables.get_port_channel(gid) else {
            return false;
        };
        let is_owner = {
            let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
            !q.closed && q.owner_pid == pid && q.owner_port == port
        };
        if !is_owner {
            return false;
        }

        let owner_guard = slot.pin();
        if let Some((notifier_pid, notify_port, new_recv, had_queued)) =
            self.attempt_rescue_port(&ch, pid, owner_guard.as_deref(), keep_caller_send)
        {
            if let Some(notifier) = self.tables.pin_process(notifier_pid) {
                Self::enqueue_port_destroyed_notification(&notifier, notify_port, new_recv);
                if had_queued {
                    notifier
                        .workqueue
                        .machport_message_arrived(&notifier.ports, new_recv);
                    notifier.workqueue.dispatch_manager_message_arrived();
                    notifier.xpc.notify();
                }
            }
            return true;
        }

        // Destroy the port cleanly.
        {
            let mut b = slot.bindings.write().unwrap_or_else(|e| e.into_inner());
            b.remove(port);
        }
        {
            let mut reg = self
                .tables
                .service_registry
                .write()
                .unwrap_or_else(|e| e.into_inner());
            reg.services.retain(|_, id| *id != gid);
        }
        {
            let mut hsp = self
                .tables
                .host_special_ports
                .write()
                .unwrap_or_else(|e| e.into_inner());
            hsp.retain(|_, id| *id != gid);
        }
        let sb_gid = self.tables.status_bar_gid.load(Ordering::Acquire);
        if sb_gid == gid.0 {
            self.tables
                .status_bar_gid
                .compare_exchange(sb_gid, 0, Ordering::AcqRel, Ordering::Acquire)
                .ok();
        }

        let mut dead_notifications: Vec<(u32, u32)> = Vec::new();
        let mut released_surfaces: Vec<u32> = Vec::new();
        if let Some(removed_ch) = self.tables.remove_port_channel(gid) {
            let holders = {
                let mut q = removed_ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                q.closed = true;
                q.owner_pid = 0;
                q.owner_port = 0;
                removed_ch.owner_pid_hint.store(0, Ordering::Release);
                if q.lookup_name.take().is_some() {
                    self.tables.lookup_name_count.fetch_sub(1, Ordering::Relaxed);
                }
                if q.pending_lookup.take().is_some() {
                    self.tables
                        .pending_lookup_count
                        .fetch_sub(1, Ordering::Relaxed);
                }
                match std::mem::replace(&mut q.kobject, PortKobject::None) {
                    PortKobject::IoSurface(surf_id) => released_surfaces.push(surf_id),
                    PortKobject::Semaphore(sem) => sem.destroy(),
                    _ => {}
                }
                removed_ch.not_empty.notify_all();
                removed_ch.not_full.notify_all();
                std::mem::take(&mut q.send_holders)
            };
            for holder in holders {
                if holder.pid != pid {
                    dead_notifications.push((holder.pid, holder.port));
                }
                if let Some(holder_slot) = self.tables.get_process_slot(holder.pid) {
                    let mut b = holder_slot
                        .bindings
                        .write()
                        .unwrap_or_else(|e| e.into_inner());
                    b.remove(holder.port);
                }
            }
        }

        let mut send_once_notifications: Vec<(u32, u32)> = Vec::new();
        if let Some(ref owner_proc) = owner_guard {
            for queued in owner_proc.vpm_inbox.drain_for_port(port) {
                if queued.bytes.len() >= 24 {
                    let qbits = read_u32(&queued.bytes, 0);
                    let rdisp = qbits & 0x1f;
                    let rport = read_u32(&queued.bytes, 8);
                    if rdisp == MACH_MSG_TYPE_MOVE_SEND_ONCE && rport != 0 {
                        let removed_rb = {
                            let mut b = slot.bindings.write().unwrap_or_else(|e| e.into_inner());
                            b.remove(rport)
                        };
                        if let Some(rb) = removed_rb {
                            if let Some(rch) = self.tables.get_port_channel(rb.global_id) {
                                let notify_owner = {
                                    let mut rq = rch.queue.lock().unwrap_or_else(|e| e.into_inner());
                                    rq.send_holders
                                        .retain(|h| !(h.pid == pid && h.port == rport));
                                    if rq.owner_pid != 0 && rq.owner_port != 0 {
                                        Some((rq.owner_pid, rq.owner_port))
                                    } else {
                                        None
                                    }
                                };
                                if let Some(target) = notify_owner {
                                    send_once_notifications.push(target);
                                }
                            }
                        }
                        let _ = owner_proc.ports.deallocate(rport);
                    }
                }
            }
        }
        drop(owner_guard);

        for (holder_pid, dead_port) in dead_notifications {
            if let Some(holder) = self.tables.pin_process(holder_pid) {
                Self::enqueue_dead_name_notification(&holder, dead_port);
            }
        }
        for (owner_pid, owner_port) in send_once_notifications {
            self.notify_send_once_owner_pid(owner_pid, owner_port);
        }
        for surf_id in released_surfaces {
            crate::iosurface::table().release_global(surf_id);
        }
        false
    }

    pub fn set_on_demand_spawner(&self, spawner: Option<OnDemandSpawner>) {
        let mut s = self
            .tables
            .spawner
            .write()
            .unwrap_or_else(|e| e.into_inner());
        *s = spawner;
    }

    pub fn set_exec_spawner(&self, spawner: Option<OnDemandExecSpawner>) {
        let mut s = self
            .tables
            .exec_spawner
            .write()
            .unwrap_or_else(|e| e.into_inner());
        *s = spawner;
    }

    pub fn spawn_executable(&self, path: &str) -> Option<u32> {
        let spawner = {
            let s = self
                .tables
                .exec_spawner
                .read()
                .unwrap_or_else(|e| e.into_inner());
            s.clone()?
        };
        let handle = spawner(path);
        (handle != 0).then_some(handle as u32)
    }

    pub fn is_process_live(&self, pid: u32) -> bool {
        self.tables
            .get_process_slot(pid)
            .is_some_and(|s| !s.unregistered.load(Ordering::Acquire))
    }

    /// Export a Mach send or receive right from `owner` (`PSPA_SPECIAL` /
    /// `PSPA_REGISTERED_PORTS` / inherited `bootstrap_port`) as a `GlobalPortId`
    /// that can be imported into the spawned/execed child `Process`.
    pub fn export_port_for_spawn(&self, owner: &Process, local_port: u32) -> Option<GlobalPortId> {
        if local_port == 0 {
            return None;
        }
        let slot = self.tables.ensure_process_slot(owner, false);
        self.ensure_global_port(owner, &slot, local_port).ok()
    }

    /// Import a `GlobalPortId` exported during `posix_spawn` into `child` as a
    /// local Mach send right.
    pub fn import_port_from_spawn(&self, child: &Process, global_id: GlobalPortId) -> Option<u32> {
        let slot = self.tables.ensure_process_slot(child, true);
        let ch = self.tables.get_port_channel(global_id)?;
        {
            let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
            if q.closed {
                return None;
            }
            if q.owner_pid == child.pid && child.ports.has_receive(q.owner_port) {
                let p = q.owner_port;
                drop(q);
                child.ports.acquire_send(p);
                return Some(p);
            }
        }
        {
            let b = slot.bindings.read().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = b.find_send_port(global_id, child) {
                drop(b);
                child.ports.acquire_send(existing);
                return Some(existing);
            }
        }
        let new_send = child.ports.construct_send()?;
        {
            let mut b = slot.bindings.write().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = b.find_send_port(global_id, child) {
                drop(b);
                let _ = child.ports.deallocate(new_send);
                child.ports.acquire_send(existing);
                return Some(existing);
            }
            b.insert(
                new_send,
                PortBinding {
                    global_id,
                    is_send_once: false,
                },
                true,
            );
        }
        let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
        if q.closed {
            drop(q);
            let mut b = slot.bindings.write().unwrap_or_else(|e| e.into_inner());
            b.remove(new_send);
            drop(b);
            let _ = child.ports.deallocate(new_send);
            return None;
        }
        q.push_send_holder_unique(SendHolder {
            pid: child.pid,
            port: new_send,
            is_send_once: false,
        });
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
        let proc_ref = unsafe { &*new_process };
        let pid = proc_ref.pid;
        crate::iosurface::table().cleanup_process(pid, None);
        crate::darwin::iokit_sim::cleanup_process(pid);
        if let Some(slot) = self.tables.get_process_slot(pid) {
            let old_bindings = {
                let mut b = slot.bindings.write().unwrap_or_else(|e| e.into_inner());
                b.clear_all()
            };
            {
                let mut ctxs = slot.reply_contexts.lock().unwrap_or_else(|e| e.into_inner());
                ctxs.clear();
            }
            slot.role.store(0, Ordering::Release);
            let mut visited: HashSet<GlobalPortId> = HashSet::new();
            for (_, binding) in old_bindings {
                if !visited.insert(binding.global_id) {
                    continue;
                }
                if let Some(ch) = self.tables.get_port_channel(binding.global_id) {
                    let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                    q.send_holders.retain(|h| h.pid != pid);
                }
            }
        }
        let _ = self.tables.ensure_process_slot(proc_ref, true);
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
            let global_id = self.tables.alloc_global_id();
            let slot = self.tables.ensure_process_slot(process, false);
            let entry = MemoryEntry {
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
            };
            let ch = PortChannel::new(
                global_id,
                0,
                0,
                vec![SendHolder {
                    pid: process.pid,
                    port,
                    is_send_once: false,
                }],
                false,
                None,
                PortKobject::MemoryEntry(entry),
            );
            self.tables.insert_port_channel(ch);
            {
                let mut b = slot.bindings.write().unwrap_or_else(|e| e.into_inner());
                b.insert(
                    port,
                    PortBinding {
                        global_id,
                        is_send_once: false,
                    },
                    true,
                );
            }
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
                        extern "C" {
                            fn mmap(
                                addr: *mut std::ffi::c_void,
                                len: usize,
                                prot: i32,
                                flags: i32,
                                fd: i32,
                                off: i64,
                            ) -> *mut std::ffi::c_void;
                            fn pwrite(
                                fd: i32,
                                buf: *const std::ffi::c_void,
                                count: usize,
                                offset: i64,
                            ) -> isize;
                        }
                        let mut all_pages_valid = false;
                        let mut pwrite_failed = false;
                        let mut active_fd = fd;
                        let mut retried_disk = false;
                        if let Some(read_cb) = process.copy_in {
                            // Copy through a 16 KiB bounce buffer + pwrite() instead of
                            // memcpy'ing directly into a lazy-backed memfd mmap: on ENOSPC
                            // (tmpfs/memfd pressure), a direct memcpy crashes inside
                            // libharmonios.so!hm_guest_copy_in with SIGSEGV/SIGBUS.
                            let mut bounce = [0u8; 0x4000];
                            loop {
                                all_pages_valid = true;
                                pwrite_failed = false;
                                let mut hit_enospc = false;
                                let mut off = 0u64;
                                while off < alloc_len {
                                    let rc = read_cb(
                                        process.host_context,
                                        aligned_addr + off,
                                        bounce.as_mut_ptr(),
                                        bounce.len(),
                                    );
                                    if rc != 0 {
                                        all_pages_valid = false;
                                        off += 0x4000;
                                        continue;
                                    }
                                    let mut written = 0usize;
                                    while written < bounce.len() {
                                        let n = pwrite(
                                            active_fd,
                                            bounce.as_ptr().add(written).cast(),
                                            bounce.len() - written,
                                            (off + written as u64) as i64,
                                        );
                                        if n <= 0 {
                                            if n < 0 {
                                                let err = std::io::Error::last_os_error();
                                                if err.kind() == std::io::ErrorKind::Interrupted {
                                                    continue;
                                                }
                                                if err.raw_os_error() == Some(28) {
                                                    hit_enospc = true;
                                                } else {
                                                    crate::darwin::xpc::console_line(
                                                        process,
                                                        format_args!(
                                                            "MachHub: pwrite failed off={off:#x} len={alloc_len:#x} err={err}"
                                                        ),
                                                    );
                                                }
                                            }
                                            all_pages_valid = false;
                                            pwrite_failed = true;
                                            break;
                                        }
                                        written += n as usize;
                                    }
                                    if pwrite_failed {
                                        break;
                                    }
                                    off += 0x4000;
                                }
                                if pwrite_failed && hit_enospc && !retried_disk {
                                    if let Some(disk_fd) =
                                        crate::iosurface::create_shared_fd_disk(alloc_len)
                                    {
                                        host_close_fd(active_fd);
                                        active_fd = disk_fd;
                                        retried_disk = true;
                                        continue;
                                    }
                                }
                                break;
                            }
                        }
                        if pwrite_failed {
                            host_close_fd(active_fd);
                            backing_fd = -1;
                        } else {
                            // For live shared entries (`CA::Render::Shmem` / `VM_SHARE`),
                            // remap the creator's own pages `MAP_SHARED | MAP_FIXED` onto `active_fd`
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
                                    active_fd,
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
                            backing_fd = active_fd;
                        }
                    }
                } else {
                    backing_fd = fd;
                }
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
        let global_id = self.tables.alloc_global_id();
        let slot = self.tables.ensure_process_slot(process, false);
        let entry = MemoryEntry {
            fd: backing_fd,
            owns_fd: backing_fd >= 0,
            src_addr: if named_create { 0 } else { req_offset },
            size: rounded_size,
            base_offset: page_offset,
            immutable: !named_create && want_copy,
        };
        let ch = PortChannel::new(
            global_id,
            0,
            0,
            vec![SendHolder {
                pid: process.pid,
                port,
                is_send_once: false,
            }],
            false,
            None,
            PortKobject::MemoryEntry(entry),
        );
        self.tables.insert_port_channel(ch);
        {
            let mut b = slot.bindings.write().unwrap_or_else(|e| e.into_inner());
            b.insert(
                port,
                PortBinding {
                    global_id,
                    is_send_once: false,
                },
                true,
            );
        }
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
        let slot = self.tables.get_process_slot(pid)?;
        let gid = {
            let b = slot.bindings.read().unwrap_or_else(|e| e.into_inner());
            b.by_local.get(&port).map(|x| x.global_id)
        }?;
        let ch = self.tables.get_port_channel(gid)?;
        let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
        match &q.kobject {
            PortKobject::MemoryEntry(e) => Some(MemoryEntryInfo {
                fd: e.fd,
                src_addr: e.src_addr,
                size: e.size,
                base_offset: e.base_offset,
                immutable: e.immutable,
            }),
            _ => None,
        }
    }

    /// Register a cross-process `IOSurface` Mach port (`IOSurfaceCreateMachPort`).
    pub fn register_iosurface_port(&self, process: &Process, surface_id: u32) -> Option<u32> {
        let port = process.ports.construct_send()?;
        let global_id = self.tables.alloc_global_id();
        let slot = self.tables.ensure_process_slot(process, false);
        let ch = PortChannel::new(
            global_id,
            0,
            0,
            vec![SendHolder {
                pid: process.pid,
                port,
                is_send_once: false,
            }],
            false,
            None,
            PortKobject::IoSurface(surface_id),
        );
        self.tables.insert_port_channel(ch);
        {
            let mut b = slot.bindings.write().unwrap_or_else(|e| e.into_inner());
            b.insert(
                port,
                PortBinding {
                    global_id,
                    is_send_once: false,
                },
                true,
            );
        }
        Some(port)
    }

    /// Look up `surface_id` from a Mach port in `pid` (`IOSurfaceLookupFromMachPort`).
    pub fn lookup_iosurface_port(&self, pid: u32, port: u32) -> Option<u32> {
        let slot = self.tables.get_process_slot(pid)?;
        let gid = {
            let b = slot.bindings.read().unwrap_or_else(|e| e.into_inner());
            b.by_local.get(&port).map(|x| x.global_id)
        }?;
        let ch = self.tables.get_port_channel(gid)?;
        let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
        match q.kobject {
            PortKobject::IoSurface(id) => Some(id),
            _ => None,
        }
    }

    /// Register a cross-process Mach semaphore (`semaphore_create`) on an existing send port.
    /// Returns `None` for standalone single-process test fixtures not registered in VPM `MachHub`.
    pub fn register_semaphore(
        &self,
        process: &Process,
        port: u32,
        initial_count: u32,
    ) -> Option<Arc<SharedSemaphore>> {
        let slot = self.tables.get_process_slot(process.pid)?;
        if slot.unregistered.load(Ordering::Acquire) {
            return None;
        }
        let sem = Arc::new(SharedSemaphore::new(initial_count));
        let global_id = self.tables.alloc_global_id();
        let ch = PortChannel::new(
            global_id,
            0,
            0,
            vec![SendHolder {
                pid: process.pid,
                port,
                is_send_once: false,
            }],
            false,
            None,
            PortKobject::Semaphore(Arc::clone(&sem)),
        );
        self.tables.insert_port_channel(ch);
        {
            let mut b = slot.bindings.write().unwrap_or_else(|e| e.into_inner());
            b.insert(
                port,
                PortBinding {
                    global_id,
                    is_send_once: false,
                },
                true,
            );
        }
        Some(sem)
    }

    /// Look up a cross-process Mach semaphore by `(pid, port)`.
    pub fn lookup_semaphore(&self, pid: u32, port: u32) -> Option<Arc<SharedSemaphore>> {
        let slot = self.tables.get_process_slot(pid)?;
        let gid = {
            let b = slot.bindings.read().unwrap_or_else(|e| e.into_inner());
            b.by_local.get(&port).map(|x| x.global_id)
        }?;
        let ch = self.tables.get_port_channel(gid)?;
        let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
        match &q.kobject {
            PortKobject::Semaphore(sem) => Some(Arc::clone(sem)),
            _ => None,
        }
    }

    /// Destroy a cross-process Mach semaphore (wakes all waiters with `KERN_TERMINATED` / 42).
    pub fn destroy_semaphore(&self, pid: u32, port: u32) {
        let Some(slot) = self.tables.get_process_slot(pid) else {
            return;
        };
        let gid = {
            let b = slot.bindings.read().unwrap_or_else(|e| e.into_inner());
            b.by_local.get(&port).map(|x| x.global_id)
        };
        let Some(gid) = gid else {
            return;
        };
        let Some(ch) = self.tables.get_port_channel(gid) else {
            return;
        };
        let sem = {
            let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
            if matches!(q.kobject, PortKobject::Semaphore(_)) {
                match std::mem::replace(&mut q.kobject, PortKobject::None) {
                    PortKobject::Semaphore(sem) => Some(sem),
                    _ => None,
                }
            } else {
                None
            }
        };
        if let Some(sem) = sem {
            sem.destroy();
        }
    }

    fn get_or_create_task_port_gid(&self, target_pid: u32) -> GlobalPortId {
        {
            let tp = self
                .tables
                .task_ports_by_pid
                .read()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(&gid) = tp.get(&target_pid) {
                if self.tables.get_port_channel(gid).is_some() {
                    return gid;
                }
            }
        }
        let gid = self.tables.alloc_global_id();
        let ch = PortChannel::new(
            gid,
            target_pid,
            0x103, // IdentityPort::Task
            Vec::new(),
            false,
            None,
            PortKobject::Task { target_pid },
        );
        self.tables.insert_port_channel(ch);
        let winner = {
            let mut tp = self
                .tables
                .task_ports_by_pid
                .write()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(&existing) = tp.get(&target_pid) {
                if self.tables.get_port_channel(existing).is_some() {
                    existing
                } else {
                    tp.insert(target_pid, gid);
                    gid
                }
            } else {
                tp.insert(target_pid, gid);
                gid
            }
        };
        if winner != gid {
            self.tables.remove_port_channel(gid);
        }
        winner
    }

    /// Obtain a send right in `caller` naming `target_pid`'s task (`task_for_pid` / `task_name_for_pid`).
    /// When `target_pid` exits, `unregister_process(target_pid)` fires `MACH_NOTIFY_DEAD_NAME` on it!
    pub fn task_port_for_pid(&self, caller: &Process, target_pid: u32) -> Option<u32> {
        if caller.pid == target_pid {
            caller.ports.acquire_send(0x103);
            return Some(0x103);
        }
        let target_alive = self.is_process_live(target_pid)
            || crate::darwin::vpm_proc::snapshot_pid(target_pid).is_some_and(|e| !e.exited);
        if !target_alive {
            return None;
        }
        let caller_slot = self.tables.ensure_process_slot(caller, false);
        let global_id = self.get_or_create_task_port_gid(target_pid);
        let ch = self.tables.get_port_channel(global_id)?;
        {
            let b = caller_slot
                .bindings
                .read()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = b.find_send_port(global_id, caller) {
                drop(b);
                caller.ports.acquire_send(existing);
                return Some(existing);
            }
        }
        let send_name = caller.ports.construct_send()?;
        {
            let mut b = caller_slot
                .bindings
                .write()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = b.find_send_port(global_id, caller) {
                drop(b);
                let _ = caller.ports.deallocate(send_name);
                caller.ports.acquire_send(existing);
                return Some(existing);
            }
            b.insert(
                send_name,
                PortBinding {
                    global_id,
                    is_send_once: false,
                },
                true,
            );
        }
        {
            let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
            if q.closed {
                drop(q);
                let mut b = caller_slot
                    .bindings
                    .write()
                    .unwrap_or_else(|e| e.into_inner());
                b.remove(send_name);
                drop(b);
                let _ = caller.ports.deallocate(send_name);
                return None;
            }
            q.push_send_holder_unique(SendHolder {
                pid: caller.pid,
                port: send_name,
                is_send_once: false,
            });
        }
        Some(send_name)
    }

    /// Resolve `target_pid` from a remote task port in `caller_pid` (`pid_for_task` / `task_info`).
    pub fn pid_for_task_port(&self, caller_pid: u32, port: u32) -> Option<u32> {
        let slot = self.tables.get_process_slot(caller_pid)?;
        let gid = {
            let b = slot.bindings.read().unwrap_or_else(|e| e.into_inner());
            b.by_local.get(&port).map(|x| x.global_id)
        }?;
        let ch = self.tables.get_port_channel(gid)?;
        let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
        q.kobject.task_pid()
    }

    /// Store a global host special port (`host_set_special_port`).
    pub fn set_host_special_port(&self, caller: &Process, which: u32, local_port: u32) -> bool {
        if local_port == 0 {
            let mut hsp = self
                .tables
                .host_special_ports
                .write()
                .unwrap_or_else(|e| e.into_inner());
            hsp.remove(&which);
            return true;
        }
        let Some(gid) = self.export_port_for_spawn(caller, local_port) else {
            return false;
        };
        let mut hsp = self
            .tables
            .host_special_ports
            .write()
            .unwrap_or_else(|e| e.into_inner());
        hsp.insert(which, gid);
        true
    }

    /// Look up a global host special port (`host_get_special_port`) into `caller`.
    pub fn get_host_special_port(&self, caller: &Process, which: u32) -> Option<u32> {
        let gid = {
            let hsp = self
                .tables
                .host_special_ports
                .read()
                .unwrap_or_else(|e| e.into_inner());
            *hsp.get(&which)?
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
        let global_id = self.tables.alloc_global_id();
        let slot = self.tables.ensure_process_slot(process, false);
        let fp = FileportEntry {
            host_fd,
            path: path.to_vec(),
            kind,
        };
        let ch = PortChannel::new(
            global_id,
            0,
            0,
            vec![SendHolder {
                pid: process.pid,
                port,
                is_send_once: false,
            }],
            false,
            None,
            PortKobject::Fileport(fp),
        );
        self.tables.insert_port_channel(ch);
        {
            let mut b = slot.bindings.write().unwrap_or_else(|e| e.into_inner());
            b.insert(
                port,
                PortBinding {
                    global_id,
                    is_send_once: false,
                },
                true,
            );
        }
        Some(port)
    }

    /// Look up the host OS fd, guest path, and kind for a Darwin fileport
    /// (`fileport_makefd`) in `pid`.
    pub fn lookup_fileport(
        &self,
        pid: u32,
        port: u32,
    ) -> Option<(i32, Vec<u8>, crate::vfs::DescriptorKind)> {
        let slot = self.tables.get_process_slot(pid)?;
        let gid = {
            let b = slot.bindings.read().unwrap_or_else(|e| e.into_inner());
            b.by_local.get(&port).map(|x| x.global_id)
        }?;
        let ch = self.tables.get_port_channel(gid)?;
        let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
        match &q.kobject {
            PortKobject::Fileport(entry) => Some((entry.host_fd, entry.path.clone(), entry.kind)),
            _ => None,
        }
    }

    /// Check in a Mach service on behalf of a virtual daemon process
    /// (`bootstrap_check_in` / `xpc_connection_create_mach_service(..., LISTENER)`).
    /// Returns the newly allocated receive right in `process`'s port space.
    pub fn check_in_service(&self, process: &Process, name: &str) -> Result<u32, u32> {
        let slot = self.tables.ensure_process_slot(process, false);
        {
            let mut reg = self
                .tables
                .service_registry
                .write()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(&existing_id) = reg.services.get(name) {
                if let Some(ch) = self.tables.get_port_channel(existing_id) {
                    let (owner_pid, owner_port) = {
                        let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                        (q.owner_pid, q.owner_port)
                    };
                    if owner_pid == process.pid {
                        return Ok(owner_port);
                    }
                    if owner_pid != 0 && self.is_process_live(owner_pid) {
                        return Err(1103); // BOOTSTRAP_SERVICE_ACTIVE
                    }
                }
            }
            let recv_port = process.ports.allocate_receive().ok_or(6u32)?;
            let global_id = self.tables.alloc_global_id();
            let ch = PortChannel::new(
                global_id,
                process.pid,
                recv_port,
                Vec::new(),
                false,
                None,
                PortKobject::None,
            );
            self.tables.insert_port_channel(ch);
            {
                let mut b = slot.bindings.write().unwrap_or_else(|e| e.into_inner());
                b.insert(
                    recv_port,
                    PortBinding {
                        global_id,
                        is_send_once: false,
                    },
                    false,
                );
            }
            reg.services.insert(name.to_string(), global_id);
            if name == crate::darwin::wifi::status_bar::UI_STATUS_BAR_SERVER_SERVICE {
                self.tables
                    .status_bar_gid
                    .store(global_id.0, Ordering::Release);
            }
        }
        {
            let mut act = self
                .tables
                .activation
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            act.activating.remove(name);
            act.failed_services.remove(name);
            self.tables.service_ready.notify_all();
        }
        Ok(self
            .tables
            .service_registry
            .read()
            .ok()
            .and_then(|reg| reg.services.get(name).copied())
            .and_then(|gid| self.tables.get_port_channel(gid))
            .map(|ch| {
                let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                q.owner_port
            })
            .unwrap_or(0))
    }

    /// Record that the on-demand daemon backing `name` exited before checking in
    /// so any waiter in `lookup_service` wakes up immediately and subsequent
    /// retries fail fast during the cooldown window.
    pub fn abort_service_activation(&self, name: &str) {
        let mut act = self
            .tables
            .activation
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        act.activating.remove(name);
        act.failed_services.insert(name.to_string(), Instant::now());
        self.tables.service_ready.notify_all();
    }

    /// Returns true if a live virtual process has checked in `name`.
    pub fn has_service(&self, name: &str) -> bool {
        let gid = {
            let reg = self
                .tables
                .service_registry
                .read()
                .unwrap_or_else(|e| e.into_inner());
            reg.services.get(name).copied()
        };
        let Some(gid) = gid else {
            return false;
        };
        let Some(ch) = self.tables.get_port_channel(gid) else {
            return false;
        };
        let owner_pid = {
            let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
            if q.closed {
                return false;
            }
            q.owner_pid
        };
        self.is_process_live(owner_pid)
    }

    /// Look up a Mach service checked in by another virtual process
    /// (`bootstrap_look_up`). Grants a send right in `process`'s port space
    /// bound to the owning daemon's `GlobalPortId`.
    pub fn lookup_service(&self, process: &Process, name: &str) -> Option<u32> {
        let slot = self.tables.ensure_process_slot(process, false);
        if let Some(port) = self.grant_service_send(process, &slot, name) {
            return Some(port);
        }

        // Fail fast if this service's virtual daemon recently crashed or timed out.
        {
            let act = self
                .tables
                .activation
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if act
                .failed_services
                .get(name)
                .is_some_and(|t| t.elapsed() < Duration::from_secs(60))
            {
                return None;
            }
        }

        // If an on-demand daemon spawner is installed, trigger it once and wait
        // briefly for the virtual daemon to call `bootstrap_check_in`.
        // CRITICAL: `_wait_guard` MUST be dropped ONLY AFTER `self.tables.activation`
        // lock is dropped (never acquire `guestGate` while holding `activation`,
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
        let spawner = {
            let sp = self
                .tables
                .spawner
                .read()
                .unwrap_or_else(|e| e.into_inner());
            sp.clone()?
        };
        let should_spawn = {
            let mut act = self
                .tables
                .activation
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(port) = self.grant_service_send(process, &slot, name) {
                return Some(port);
            }
            if act
                .failed_services
                .get(name)
                .is_some_and(|t| t.elapsed() < Duration::from_secs(60))
            {
                return None;
            }
            let spawn_now = act
                .activating
                .get(name)
                .is_none_or(|t| t.elapsed() > Duration::from_secs(3));
            if spawn_now {
                act.activating.insert(name.to_string(), Instant::now());
            }
            spawn_now
        };

        let left_gate = if let Some(leave) = process.wait_leave {
            unsafe { leave() };
            true
        } else {
            false
        };
        let _wait_guard = WaitLeaveGuard(process, left_gate);

        // Inner block guarantees `act_guard` (`activation`) is ALWAYS
        // dropped before `_wait_guard` calls `process.wait_enter()`!
        {
            if should_spawn {
                let started = spawner(name);
                if !started {
                    let mut act = self
                        .tables
                        .activation
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    act.activating.remove(name);
                    return None;
                }
            }

            let timeout = if name.starts_with("com.harmonios.widgetkit.") {
                Duration::from_secs(20)
            } else {
                Duration::from_millis(3500)
            };
            let deadline = Instant::now() + timeout;
            let mut act_guard = self
                .tables
                .activation
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(port) = self.grant_service_send(process, &slot, name) {
                    drop(act_guard);
                    crate::darwin::xpc::console_line(
                        process,
                        format_args!(
                            "VPM MachHub lookup ready: pid={} service={} port=0x{:x}",
                            process.pid, name, port
                        ),
                    );
                    return Some(port);
                }
                if act_guard
                    .failed_services
                    .get(name)
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(60))
                {
                    return None;
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() || process.stopping.load(Ordering::Acquire) {
                    act_guard.activating.remove(name);
                    if remaining.is_zero() {
                        act_guard
                            .failed_services
                            .insert(name.to_string(), Instant::now());
                    }
                    return None;
                }
                let (guard, _) = self
                    .tables
                    .service_ready
                    .wait_timeout(act_guard, remaining.min(Duration::from_millis(50)))
                    .unwrap_or_else(|e| e.into_inner());
                act_guard = guard;
            }
        }
    }

    fn grant_global_send(
        &self,
        process: &Process,
        slot: &Arc<ProcessSlot>,
        global_id: GlobalPortId,
    ) -> Option<u32> {
        let ch = self.tables.get_port_channel(global_id)?;
        let (is_parked, owner_pid, owner_port) = {
            let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
            if q.closed {
                return None;
            }
            (q.parked, q.owner_pid, q.owner_port)
        };
        if !is_parked && !self.is_process_live(owner_pid) {
            return None;
        }
        // If caller owns the receive right itself, acquire a send ref on its own port.
        if !is_parked && owner_pid == process.pid {
            process.ports.acquire_send(owner_port);
            return Some(owner_port);
        }
        // Reuse existing non-send-once send binding in caller if still valid.
        {
            let b = slot.bindings.read().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = b.find_send_port(global_id, process) {
                drop(b);
                process.ports.acquire_send(existing);
                return Some(existing);
            }
        }
        let send_port = process.ports.construct_send()?;
        {
            let mut b = slot.bindings.write().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = b.find_send_port(global_id, process) {
                drop(b);
                let _ = process.ports.deallocate(send_port);
                process.ports.acquire_send(existing);
                return Some(existing);
            }
            b.insert(
                send_port,
                PortBinding {
                    global_id,
                    is_send_once: false,
                },
                true,
            );
        }
        let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
        if q.closed {
            drop(q);
            let mut b = slot.bindings.write().unwrap_or_else(|e| e.into_inner());
            b.remove(send_port);
            drop(b);
            let _ = process.ports.deallocate(send_port);
            return None;
        }
        q.push_send_holder_unique(SendHolder {
            pid: process.pid,
            port: send_port,
            is_send_once: false,
        });
        Some(send_port)
    }

    fn grant_service_send(
        &self,
        process: &Process,
        slot: &Arc<ProcessSlot>,
        name: &str,
    ) -> Option<u32> {
        let global_id = {
            let reg = self
                .tables
                .service_registry
                .read()
                .unwrap_or_else(|e| e.into_inner());
            *reg.services.get(name)?
        };
        self.grant_global_send(process, slot, global_id)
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
        if is_launchd_check_in_routine(routine) {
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
            || is_promoted_service_exe(&exe)
    }

    fn parked_bootstrap_lookup_service(
        bytes: &[u8],
        complex: bool,
        sim_mode: bool,
    ) -> Option<(String, NativeServiceKind)> {
        let payload = Self::extract_xpc_payload(bytes, complex)?;
        let root = crate::xpc::XpcDecoder::parse_root(payload)?;
        let routine = crate::xpc::XpcDecoder::dictionary_get(root, b"routine")
            .and_then(crate::xpc::XpcDecoder::integer);
        if is_launchd_check_in_routine(routine) {
            return None;
        }
        let name = crate::xpc::XpcDecoder::dictionary_get(root, b"name")
            .and_then(crate::xpc::XpcDecoder::string)?
            .trim_end_matches('\0');
        let tier1_enabled = !sim_mode || NATIVE_TIER1_INTERCEPTION_ENABLED.load(Ordering::Acquire);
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
            | "com.apple.email.maild" => Some((name.to_string(), NativeServiceKind::Parked)),
            _ if name.starts_with("com.apple.assistant.") => {
                Some((name.to_string(), NativeServiceKind::Parked))
            }
            _ if name.starts_with("com.apple.coremedia.") => {
                let is_cam_service = matches!(
                    name,
                    "com.apple.coremedia.cameraviewfinder"
                        | "com.apple.coremedia.capturesession"
                        | "com.apple.coremedia.capturesource"
                        | "com.apple.coremedia.flashlight"
                        | "com.apple.coremedia.capture.deferred.containermanager.xpc"
                        | "com.apple.coremedia.externalstoragedevicemanager.xpc"
                        | "com.apple.coremedia.figvirtualcapturecard.xpc"
                        | "com.apple.coremedia.sandboxserver.xpc"
                );
                if is_cam_service && crate::darwin::vpm_proc::is_camera_provider_enabled() {
                    return None;
                }
                Some((name.to_string(), NativeServiceKind::FigXpc))
            }
            // In standalone mode (no launchd/SpringBoard/system daemons), park
            // core system services so apps never hang in SimXpcWait or fail startup.
            "com.apple.lsd.mapdb"
            | "com.apple.runningboard"
            | "com.apple.securityd"
            | "com.apple.tccd"
            | "com.apple.tccd.system"
            | "com.apple.wifid"
                if !sim_mode =>
            {
                Some((name.to_string(), NativeServiceKind::Parked))
            }
            _ if !sim_mode
                && (name.starts_with("com.apple.containermanagerd")
                    || name.starts_with("com.apple.usernotifications")
                    || name.starts_with("com.apple.backboard")) =>
            {
                Some((name.to_string(), NativeServiceKind::Parked))
            }
            _ => None,
        }
    }

    fn consume_sender_send_once(
        &self,
        sender: &Process,
        sender_slot: &Arc<ProcessSlot>,
        remote_port: u32,
        remote_binding: PortBinding,
        remote_disp: u32,
    ) {
        if !(remote_binding.is_send_once || remote_disp == MACH_MSG_TYPE_MOVE_SEND_ONCE) {
            return;
        }
        if sender.ports.send_once_target(remote_port).is_some() {
            {
                let mut b = sender_slot
                    .bindings
                    .write()
                    .unwrap_or_else(|e| e.into_inner());
                b.remove(remote_port);
            }
            if let Some(ch) = self.tables.get_port_channel(remote_binding.global_id) {
                let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                q.send_holders
                    .retain(|h| !(h.pid == sender.pid && h.port == remote_port));
            }
            let _ = sender.ports.discard_send_once(remote_port);
        } else if sender.ports.has_receive(remote_port) && !remote_binding.is_send_once {
            let _ = sender.ports.consume_self_send_once(remote_port);
        } else {
            {
                let mut b = sender_slot
                    .bindings
                    .write()
                    .unwrap_or_else(|e| e.into_inner());
                b.remove(remote_port);
            }
            if let Some(ch) = self.tables.get_port_channel(remote_binding.global_id) {
                let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                q.send_holders
                    .retain(|h| !(h.pid == sender.pid && h.port == remote_port));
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
        sender.workqueue.machport_message_arrived(&sender.ports, reply_port);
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
        let Some(receiver) = self.tables.pin_process(target_pid) else {
            return false;
        };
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
            receiver
                .workqueue
                .machport_message_arrived(&receiver.ports, dest_local_port);
            receiver.workqueue.dispatch_manager_message_arrived();
            receiver.xpc.notify();
        }
        ok
    }

    /// Send a kernel-originated Mach message directly to a registered guest Mach service
    /// (e.g. `com.apple.system.notification_center`), patching `msgh_local_port` to the
    /// service owner's receive port.
    pub fn send_to_registered_service(&self, name: &str, mut msg_bytes: Vec<u8>) -> bool {
        if msg_bytes.len() < 24 {
            return false;
        }
        let gid = {
            let reg = self
                .tables
                .service_registry
                .read()
                .unwrap_or_else(|e| e.into_inner());
            let Some(&gid) = reg.services.get(name) else {
                return false;
            };
            gid
        };
        let Some(ch) = self.tables.get_port_channel(gid) else {
            return false;
        };
        let target = {
            let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
            if q.closed {
                return false;
            }
            (q.owner_pid, q.owner_port)
        };
        if target.0 == 0 || target.1 == 0 {
            return false;
        }
        write_u32(&mut msg_bytes, 12, target.1);
        self.send_kernel_notification(target.0, target.1, msg_bytes)
    }

    /// Quick check whether `(pid, local_port)` is a cross-virtual-process port
    /// whose receive owner is another live virtual process.
    pub fn is_remote_port(&self, pid: u32, local_port: u32) -> bool {
        if local_port == 0 {
            return false;
        }
        let Some(slot) = self.tables.get_process_slot(pid) else {
            return false;
        };
        let gid = {
            let b = slot.bindings.read().unwrap_or_else(|e| e.into_inner());
            b.by_local.get(&local_port).map(|x| x.global_id)
        };
        let Some(gid) = gid else {
            return false;
        };
        let Some(ch) = self.tables.get_port_channel(gid) else {
            return false;
        };
        let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
        !q.closed && q.kobject.is_routable() && q.owner_pid != 0 && q.owner_pid != pid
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
            // Allow bootstrap_look_up (routine 207) interception in standalone mode too,
            // while fast-exiting non-remote non-bootstrap ports.
            let msg_id = read_u32(&header, 20);
            if msg_id != 0x4000_0324
                && msg_id != 0x4000_00cf
                && !self.is_remote_port(sender.pid, remote_port)
            {
                return None;
            }
        } else {
            // Exclude kernel identity / MIG / IOKit service ports so synchronous kernel RPCs
            // never get routed into user message queues. Check live bindings BEFORE
            // `is_iokit_port` so a recycled port slot previously used as an IOKit handle can
            // never shadow a bound cross-VPM Mach service port.
            if IdentityPort::from_raw(remote_port).is_some()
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
            let bound_gid = self.tables.get_process_slot(sender.pid).and_then(|slot| {
                let b = slot.bindings.read().unwrap_or_else(|e| e.into_inner());
                b.by_local.get(&remote_port).map(|x| x.global_id)
            });
            let check = if let Some(gid) = bound_gid {
                if let Some(ch) = self.tables.get_port_channel(gid) {
                    let (routable, ok, dead_svc) = {
                        let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                        if !q.kobject.is_routable() {
                            (false, false, None)
                        } else {
                            let ok = !q.closed && (q.parked || q.owner_pid != 0);
                            let svc = if !ok {
                                Some(
                                    q.lookup_name
                                        .clone()
                                        .unwrap_or_else(|| "?".to_string()),
                                )
                            } else {
                                None
                            };
                            (true, ok, svc)
                        }
                    };
                    if !routable {
                        SimPortCheck::NotRoutable
                    } else if ok {
                        SimPortCheck::BoundOk
                    } else {
                        if sim_mode {
                            let msg_id = match apply_override {
                                Some(hdr) if hdr[0] != 0 => hdr[5],
                                _ => read_u32(&header, 20),
                            };
                            if msg_id == 0x7730_3074 || msg_id == 0x7749_4e74 {
                                crate::darwin::xpc::console_line(
                                    sender,
                                    format_args!(
                                        "SimSendFail(hub-dead): pid={} id=0x{msg_id:x} remote=0x{remote_port:x} gid={} svc={}",
                                        sender.pid,
                                        gid.0,
                                        dead_svc.as_deref().unwrap_or("?")
                                    ),
                                );
                            }
                        }
                        SimPortCheck::NotRoutable
                    }
                } else {
                    SimPortCheck::NotRoutable
                }
            } else {
                SimPortCheck::Unbound
            };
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

        // Pre-copy OOL buffers from sender address space BEFORE acquiring hub locks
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
                        let mut ool_size = read_u32(&bytes, offset + 12) as usize;
                        if ool_addr == 0 && ool_size == 0xaaaa_aaaa {
                            write_u32(&mut bytes, offset + 12, 0);
                            ool_size = 0;
                        }
                        if ool_size > MAX_VPM_OOL_BYTES {
                            return Some(MACH_SEND_INVALID_DATA);
                        }
                        let mut ool_data = vec![0u8; ool_size];
                        if ool_size > 0 {
                            let rc = if ool_addr == 0 {
                                0xffff
                            } else {
                                unsafe {
                                    read(
                                        sender.host_context,
                                        ool_addr,
                                        ool_data.as_mut_ptr(),
                                        ool_size,
                                    )
                                }
                            };
                            if rc != 0 {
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
                            let rc = if ool_addr == 0 {
                                0xffff
                            } else {
                                unsafe {
                                    read(
                                        sender.host_context,
                                        ool_addr,
                                        raw_ports.as_mut_ptr(),
                                        byte_len,
                                    )
                                }
                            };
                            if rc != 0 {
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

        // Pre-evaluate parked bootstrap lookup BEFORE acquiring hub locks.
        let pre_local_disp = (orig_bits >> 8) & 0x1f;
        let pre_local_port = read_u32(&bytes, 12);
        let pre_msg_id = read_u32(&bytes, 20);
        let pre_parked_lookup = if (pre_msg_id == 0x4000_0324 || pre_msg_id == 0x4000_00cf)
            && pre_local_port != 0
            && pre_local_disp != 0
        {
            let parked = Self::parked_bootstrap_lookup_service(&bytes, complex, sim_mode);
            if sim_mode && parked.is_none() {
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

        let sender_slot = self.tables.ensure_process_slot(sender, false);
        let existing_binding = {
            let b = sender_slot
                .bindings
                .read()
                .unwrap_or_else(|e| e.into_inner());
            b.by_local.get(&remote_port).copied()
        };
        let remote_binding = if let Some(b) = existing_binding {
            b
        } else if pre_parked_lookup.is_some() {
            let Ok(gid) = self.ensure_global_port(sender, &sender_slot, remote_port) else {
                return Some(MACH_SEND_INVALID_DEST);
            };
            PortBinding {
                global_id: gid,
                is_send_once: false,
            }
        } else if sim_mode {
            if let Some(target) = sender.ports.send_once_target(remote_port) {
                let Ok(gid) = self.ensure_global_port(sender, &sender_slot, target) else {
                    return Some(MACH_SEND_INVALID_DEST);
                };
                let b = PortBinding {
                    global_id: gid,
                    is_send_once: true,
                };
                {
                    let mut bs = sender_slot
                        .bindings
                        .write()
                        .unwrap_or_else(|e| e.into_inner());
                    bs.insert(remote_port, b, false);
                }
                if let Some(ch) = self.tables.get_port_channel(gid) {
                    let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                    q.send_holders.push(SendHolder {
                        pid: sender.pid,
                        port: remote_port,
                        is_send_once: true,
                    });
                }
                b
            } else if sender.ports.has_receive(remote_port) {
                let Ok(gid) = self.ensure_global_port(sender, &sender_slot, remote_port) else {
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

        let remote_ch = match self.tables.get_port_channel(remote_binding.global_id) {
            Some(ch) => ch,
            None => return Some(MACH_SEND_INVALID_DEST),
        };

        let (is_parked, svc_kind, port_svc, initial_dest_pid, initial_dest_local_port) = {
            let q = remote_ch.queue.lock().unwrap_or_else(|e| e.into_inner());
            if q.closed {
                return Some(MACH_SEND_INVALID_DEST);
            }
            let svc_name = q.lookup_name.clone().or_else(|| q.pending_lookup.clone());
            (
                q.parked,
                q.native_kind.unwrap_or(NativeServiceKind::Parked),
                svc_name,
                q.owner_pid,
                q.owner_port,
            )
        };

        if is_parked {
            let remote_disp = orig_bits & 0x1f;
            let local_disp = (orig_bits >> 8) & 0x1f;
            let orig_local_port = read_u32(&bytes, 12);
            let msg_id = read_u32(&bytes, 20);
            self.consume_sender_send_once(
                sender,
                &sender_slot,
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
                    let conn_gid = self.tables.alloc_global_id();
                    let kept_send = sender.ports.has_send(conn_port);
                    let holders = if kept_send {
                        vec![SendHolder {
                            pid: sender.pid,
                            port: conn_port,
                            is_send_once: false,
                        }]
                    } else {
                        Vec::new()
                    };
                    let conn_ch = PortChannel::new(
                        conn_gid,
                        0,
                        0,
                        holders,
                        true,
                        Some(svc_kind),
                        PortKobject::None,
                    );
                    if let Some(ref svc_name) = port_svc {
                        let mut cq = conn_ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                        cq.lookup_name = Some(format!("conn:{svc_name}"));
                        self.tables.lookup_name_count.fetch_add(1, Ordering::Relaxed);
                    }
                    self.tables.insert_port_channel(conn_ch);
                    if kept_send {
                        let mut b = sender_slot
                            .bindings
                            .write()
                            .unwrap_or_else(|e| e.into_inner());
                        b.insert(
                            conn_port,
                            PortBinding {
                                global_id: conn_gid,
                                is_send_once: false,
                            },
                            true,
                        );
                    }
                }
                Self::dealloc_sender_ool(sender, &sender_deallocs);
                return Some(0);
            }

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
                        let msg =
                            crate::services::NativeNotifydEngine::build_delivery_message(delivery);
                        self.send_kernel_notification(
                            delivery.target_pid,
                            delivery.target_port,
                            msg,
                        );
                    }
                }
                NativeServiceKind::FigXpc => {
                    if reply_port != 0 {
                        let op = Self::extract_xpc_payload(&bytes, complex)
                            .and_then(crate::xpc::XpcDecoder::parse_root)
                            .and_then(|root| {
                                crate::xpc::XpcDecoder::dictionary_get(root, b".Operation")
                            })
                            .and_then(crate::xpc::XpcDecoder::integer)
                            .unwrap_or(0);
                        let is_ping = op == 0x2e70_6e67;
                        let is_cre8 = op == 0x6372_6538;
                        static FIG_LOG_CNT: std::sync::atomic::AtomicU32 =
                            std::sync::atomic::AtomicU32::new(0);
                        if !is_ping
                            && sender.pid != 25
                            && sender.pid != 33
                            && sender.pid != 61
                            && sender.pid != 62
                            && sender.pid != 71
                            && sender.pid != 72
                            && FIG_LOG_CNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 40
                        {
                            let b = (op as u32).to_be_bytes();
                            let c = |x: u8| {
                                if x.is_ascii_graphic() {
                                    x as char
                                } else {
                                    '.'
                                }
                            };
                            crate::darwin::xpc::console_line(
                                sender,
                                format_args!(
                                    "FIG_XPC: pid={} svc={} op=0x{:x} ({}{}{}{}) len={}",
                                    sender.pid,
                                    port_svc.as_deref().unwrap_or("?"),
                                    op,
                                    c(b[0]),
                                    c(b[1]),
                                    c(b[2]),
                                    c(b[3]),
                                    bytes.len(),
                                ),
                            );
                        }
                        let mut reply_buf = [0u8; 256];
                        if let Some(mut builder) =
                            crate::xpc::XpcReplyBuilder::new_simple(&mut reply_buf, reply_port)
                        {
                            builder.set_message_id(0x2000_0000);
                            let _ = builder.put_uint64(b".ServerCapabilities", 1);
                            let _ = builder.put_int64(b".Token", 1);
                            let _ = builder.put_int64(
                                b".ErrorReturn",
                                if is_ping || is_cre8 { 0 } else { -12780 },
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

        if initial_dest_pid == 0 || initial_dest_local_port == 0 {
            return Some(MACH_SEND_INVALID_DEST);
        }
        if !sim_mode && initial_dest_pid == sender.pid {
            return None;
        }
        let remote_disp = orig_bits & 0x1f;
        let local_disp = (orig_bits >> 8) & 0x1f;
        let orig_local_port = read_u32(&bytes, 12);
        let msg_id = read_u32(&bytes, 20);

        if sim_mode
            && initial_dest_pid == 1
            && (msg_id == 0x4000_0324 || msg_id == 0x4000_00cf)
            && orig_local_port != 0
            && local_disp != 0
        {
            if let Some((parked_name, svc_kind)) = pre_parked_lookup {
                let parked_gid_opt = {
                    let mut reg = self
                        .tables
                        .service_registry
                        .write()
                        .unwrap_or_else(|e| e.into_inner());
                    if reg.services.contains_key(parked_name.as_str()) {
                        None
                    } else if let Some(&gid) = reg.parked_services.get(parked_name.as_str()) {
                        Some(gid)
                    } else {
                        let gid = self.tables.alloc_global_id();
                        let ch = PortChannel::new(
                            gid,
                            0,
                            0,
                            Vec::new(),
                            true,
                            Some(svc_kind),
                            PortKobject::None,
                        );
                        {
                            let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                            q.lookup_name = Some(parked_name.clone());
                            self.tables.lookup_name_count.fetch_add(1, Ordering::Relaxed);
                        }
                        self.tables.insert_port_channel(ch);
                        reg.parked_services.insert(parked_name, gid);
                        Some(gid)
                    }
                };
                if let Some(parked_gid) = parked_gid_opt {
                    if let Some(send_port) =
                        self.grant_global_send(sender, &sender_slot, parked_gid)
                    {
                        self.consume_sender_send_once(
                            sender,
                            &sender_slot,
                            remote_port,
                            remote_binding,
                            remote_disp,
                        );
                        let mut reply_buf = [0u8; 512];
                        let len = crate::xpc::XpcEncoder::build_bootstrap_service_reply(
                            &mut reply_buf,
                            orig_local_port,
                            send_port,
                            sender.pid,
                            1,
                        );
                        write_u32(&mut reply_buf, 20, 0x2000_0000);
                        if Self::queue_parked_xpc_reply(
                            sender,
                            orig_local_port,
                            reply_buf[..len].to_vec(),
                            1,
                        ) {
                            Self::dealloc_sender_ool(sender, &sender_deallocs);
                            return Some(0);
                        }
                    }
                }
            }
        }

        let mut dest_pid = initial_dest_pid;
        let mut dest_local_port = initial_dest_local_port;
        let mut receiver_guard = if dest_pid == sender.pid {
            None
        } else {
            let Some(guard) = self.tables.pin_process(dest_pid) else {
                return Some(MACH_SEND_INVALID_DEST);
            };
            Some(guard)
        };
        let mut receiver_slot = self.tables.get_process_slot(dest_pid);
        let receiver_ref: &Process = match &receiver_guard {
            Some(g) => g,
            None => sender,
        };
        let recv_slot_ref = match &receiver_slot {
            Some(s) => s,
            None => &sender_slot,
        };

        // 1. Translate sender's reply port (`msgh_local_port`) into receiver's
        //    `msgh_remote_port` per XNU `ipc_kmsg_copyout_header`.
        if orig_local_port != 0 && local_disp != 0 && sim_mode {
            let mut ctxs = sender_slot
                .reply_contexts
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if ctxs.len() >= 1024 {
                ctxs.clear();
            }
            ctxs.insert(
                orig_local_port,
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
            match self.translate_port_right_tracked(
                sender,
                &sender_slot,
                receiver_ref,
                recv_slot_ref,
                orig_local_port,
                local_disp,
                &mut rollback_ports,
            ) {
                Ok(pair) => pair,
                Err(err) => {
                    self.rollback_translated_ports(receiver_ref, recv_slot_ref, &rollback_ports);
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
                        match self.translate_port_right_tracked(
                            sender,
                            &sender_slot,
                            receiver_ref,
                            recv_slot_ref,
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
                                self.rollback_translated_ports(
                                    receiver_ref,
                                    recv_slot_ref,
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
                        match self.translate_port_right_tracked(
                            sender,
                            &sender_slot,
                            receiver_ref,
                            recv_slot_ref,
                            p_name,
                            p_disp,
                            &mut rollback_ports,
                        ) {
                            Ok((new_name, new_disp)) => {
                                write_u32(&mut bytes, offset + 12, new_name);
                                bytes[offset + 10] = new_disp as u8;
                            }
                            Err(err) => {
                                self.rollback_translated_ports(
                                    receiver_ref,
                                    recv_slot_ref,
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
                            match self.translate_port_right_tracked(
                                sender,
                                &sender_slot,
                                receiver_ref,
                                recv_slot_ref,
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
                                    self.rollback_translated_ports(
                                        receiver_ref,
                                        recv_slot_ref,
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
                        self.rollback_translated_ports(
                            receiver_ref,
                            recv_slot_ref,
                            &rollback_ports,
                        );
                        return Some(MACH_SEND_INVALID_DATA);
                    }
                }
            }
        }

        // 3. Consume sender's send-once right if this was a one-shot reply.
        self.consume_sender_send_once(
            sender,
            &sender_slot,
            remote_port,
            remote_binding,
            remote_disp,
        );

        // 4. Enrich/observe payload & deliver into receiver's VPM inbox.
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
        let sender_role = self.tables.cached_process_role_for_slot(&sender_slot);
        let dest_role = self.tables.cached_process_role_by_pid(dest_pid);
        let sb_msg_id = read_u32(&bytes, 20);
        let is_status_bar_port = self.tables.status_bar_gid.load(Ordering::Acquire)
            == remote_binding.global_id.0
            || port_svc
                .as_deref()
                .is_some_and(crate::darwin::wifi::status_bar::is_status_bar_service);
        let is_status_bar_mig = crate::darwin::wifi::status_bar::is_status_bar_mig_id(sb_msg_id);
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
                        .map(|b| {
                            u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
                        })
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
        let is_ss_svc = port_svc
            .as_deref()
            .is_some_and(crate::darwin::wifi::status_bar::is_system_status_service);
        if is_ss_svc && dest_pid > 1 {
            self.tables
                .system_status_pid
                .store(dest_pid, Ordering::Release);
        }
        let ss_pid = self.tables.system_status_pid.load(Ordering::Acquire);
        let sb_pid = self.tables.springboard_pid.load(Ordering::Acquire);
        let pb_pid = self.tables.posterboard_pid.load(Ordering::Acquire);
        let involves_ss = is_ss_svc
            || (sender_role & ROLE_SYSTEM_STATUS) != 0
            || (dest_role & ROLE_SYSTEM_STATUS) != 0
            || (ss_pid != 0 && (sender.pid == ss_pid || dest_pid == ss_pid));
        let _ = (is_ss_svc, ss_pid, sb_pid, pb_pid, involves_ss);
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
                        let mut ascii = String::new();
                        let scan_ascii = |slice: &[u8], out: &mut String| {
                            let start_off = slice
                                .windows(9)
                                .position(|w| w == b"yNSDomain")
                                .or_else(|| slice.windows(8).position(|w| w == b"bplist17"))
                                .unwrap_or(0);
                            let mut i = start_off;
                            while i < slice.len() && out.len() < 540 {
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
                                        let take =
                                            trimmed.len().min(540usize.saturating_sub(out.len()));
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
        if dest_pid == 1
            && rx_remote_port != 0
            && (msg_id == 0x4000_0324 || msg_id == 0x4000_0327)
            && self.tables.pending_lookup_count.load(Ordering::Relaxed) < 512
        {
            let name_hint = bytes
                .windows(5)
                .position(|w| w == b"name\0")
                .and_then(|p| {
                    let tail = &bytes[p + 5..];
                    tail.windows(10)
                        .position(|w| w == b"com.apple.")
                        .map(|q| &tail[q..])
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
                let gid = {
                    let b = recv_slot_ref
                        .bindings
                        .read()
                        .unwrap_or_else(|e| e.into_inner());
                    b.by_local.get(&rx_remote_port).map(|x| x.global_id)
                };
                if let Some(gid) = gid {
                    if let Some(ch) = self.tables.get_port_channel(gid) {
                        let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                        if q.pending_lookup.is_none() {
                            self.tables
                                .pending_lookup_count
                                .fetch_add(1, Ordering::Relaxed);
                        }
                        q.pending_lookup = Some(svc);
                    }
                }
            }
        } else if sender.pid == 1 {
            let taken = {
                let mut q = remote_ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                let taken = q.pending_lookup.take();
                if taken.is_some() {
                    self.tables
                        .pending_lookup_count
                        .fetch_sub(1, Ordering::Relaxed);
                }
                taken
            };
            if let Some(svc) = taken {
                let mut svc_hash: u64 = 0xcbf2_9ce4_8422_2325;
                for &b in svc.as_bytes() {
                    svc_hash ^= u64::from(b);
                    svc_hash = svc_hash.wrapping_mul(0x0000_0100_0000_01b3);
                }
                if first_translated_rx_port != 0 {
                    {
                        let mut rates = self
                            .tables
                            .absent_lookup_rates
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        rates.remove(&(dest_pid, svc_hash));
                    }
                    if self.tables.lookup_name_count.load(Ordering::Relaxed) < 4096 {
                        let gid = {
                            let b = recv_slot_ref
                                .bindings
                                .read()
                                .unwrap_or_else(|e| e.into_inner());
                            b.by_local
                                .get(&first_translated_rx_port)
                                .map(|x| x.global_id)
                        };
                        if let Some(gid) = gid {
                            if let Some(ch) = self.tables.get_port_channel(gid) {
                                let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                                if q.lookup_name.is_none() {
                                    self.tables
                                        .lookup_name_count
                                        .fetch_add(1, Ordering::Relaxed);
                                }
                                q.lookup_name = Some(svc);
                            }
                        }
                    }
                } else {
                    let has_error = Self::extract_xpc_payload(&bytes, complex)
                        .and_then(crate::xpc::XpcDecoder::parse_root)
                        .and_then(|root| crate::xpc::XpcDecoder::dictionary_get(root, b"error"))
                        .and_then(crate::xpc::XpcDecoder::integer)
                        .is_some_and(|e| e != 0);
                    if has_error {
                        let now = Instant::now();
                        let mut rates = self
                            .tables
                            .absent_lookup_rates
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        if rates.len() > 1024 {
                            rates.retain(|_, (t, _)| now.duration_since(*t).as_secs() < 5);
                        }
                        let entry = rates.entry((dest_pid, svc_hash)).or_insert((now, 0));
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
        if self.tables.hot_pair_logged.load(Ordering::Relaxed) < 8 {
            let log_cnt = {
                let mut sampler = self
                    .tables
                    .hot_pair_sampler
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let now = Instant::now();
                let expired = sampler
                    .window_start
                    .is_none_or(|t| now.duration_since(t) >= Duration::from_secs(2));
                if expired {
                    sampler.window_start = Some(now);
                    sampler.counts.clear();
                }
                let cnt = sampler.counts.entry((sender.pid, dest_pid)).or_insert(0);
                *cnt = cnt.saturating_add(1);
                *cnt
            };
            if log_cnt == 300 {
                self.tables.hot_pair_logged.fetch_add(1, Ordering::Relaxed);
                let src_exe = crate::darwin::vpm_proc::executable_of(sender.pid);
                let dst_exe = crate::darwin::vpm_proc::executable_of(dest_pid);
                let svc = port_svc.as_deref().unwrap_or("?");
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
            self.propagate_conn_service_name(
                port_svc.as_deref(),
                dest_pid,
                recv_slot_ref,
                first_translated_rx_port,
            );
        }
        if (0x9d6c..=0x9dce).contains(&msg_id) && bytes.len() >= 36 {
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
        if dest_pid == 1 && sender.pid > 1 {
            static TO_L_CNT: AtomicU64 = AtomicU64::new(0);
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
                        sender.pid, n, msg_id, bytes.len(), svc
                    ),
                );
            }
        }
        let (absent_storm_sleep_ms, absent_storm_log): (u64, Option<(String, u32)>) = if dest_pid
            == 1
            && sender.pid > 1
            && bytes.len() >= 48
            && read_u32(&bytes, 20) == MiscMachRoutine::DomainLookupEndpointPipe.raw()
        {
            let maybe_name = Self::extract_xpc_payload(&bytes, complex)
                .and_then(crate::xpc::XpcDecoder::parse_root)
                .and_then(|root| {
                    let routine = crate::xpc::XpcDecoder::dictionary_get(root, b"routine")
                        .and_then(crate::xpc::XpcDecoder::integer);
                    if is_launchd_check_in_routine(routine) {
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
                let now = Instant::now();
                let rates = self
                    .tables
                    .absent_lookup_rates
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if let Some(&(t, cnt)) = rates.get(&(sender.pid, h)) {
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
            static SECD_REPLY_LOG_COUNT: AtomicUsize = AtomicUsize::new(0);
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
        let obs_msg_id = read_u32(&bytes, 20);
        if let Some(obs_routine) =
            NotifyRoutine::from_raw(obs_msg_id).filter(|r| r.is_observed())
        {
            let obs_port = if obs_routine.is_reply() {
                dest_local_port
            } else {
                read_u32(&bytes, 8)
            };
            let obs_gid = if obs_port != 0 {
                let b = recv_slot_ref
                    .bindings
                    .read()
                    .unwrap_or_else(|e| e.into_inner());
                b.by_local.get(&obs_port).map(|x| x.global_id.0).unwrap_or(0)
            } else {
                0
            };
            crate::services::locationd::observe_notifyd_ipc(
                obs_routine,
                obs_gid,
                dest_pid,
                dest_local_port,
                &bytes,
            );
        }

        let mut delivered = DeliveredMessage {
            dest_port: dest_local_port,
            bytes,
            ool_segments,
            auxiliary: auxiliary.to_vec(),
            sender_pid: sender.pid,
            sender_uid: crate::darwin::vpm_proc::effective_uid(sender),
            sender_tid: sender.thread_id as u32,
        };

        // Re-verify owner under `remote_ch.queue` and acquire `DeliveryGuard`
        // so concurrent `MOVE_RECEIVE` cannot lose messages across `drain_for_port`.
        let mut delivery_guard: Option<DeliveryGuard> = None;
        for _ in 0..4 {
            let (cur_closed, cur_pid, cur_port) = {
                let q = remote_ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                if !q.closed && q.owner_pid == dest_pid && q.owner_port == dest_local_port {
                    delivery_guard = Some(remote_ch.enter_delivery());
                    (false, q.owner_pid, q.owner_port)
                } else {
                    (q.closed, q.owner_pid, q.owner_port)
                }
            };
            if delivery_guard.is_some() {
                break;
            }
            if cur_closed || cur_pid == 0 || cur_port == 0 {
                let r_ref: &Process = match &receiver_guard {
                    Some(g) => g,
                    None => sender,
                };
                let r_slot = match &receiver_slot {
                    Some(s) => s,
                    None => &sender_slot,
                };
                self.rollback_translated_ports(r_ref, r_slot, &rollback_ports);
                return Some(MACH_SEND_INVALID_DEST);
            }
            let new_guard = if cur_pid == sender.pid {
                None
            } else {
                let Some(g) = self.tables.pin_process(cur_pid) else {
                    let r_ref: &Process = match &receiver_guard {
                        Some(g) => g,
                        None => sender,
                    };
                    let r_slot = match &receiver_slot {
                        Some(s) => s,
                        None => &sender_slot,
                    };
                    self.rollback_translated_ports(r_ref, r_slot, &rollback_ports);
                    return Some(MACH_SEND_INVALID_DEST);
                };
                Some(g)
            };
            let new_slot = self.tables.get_process_slot(cur_pid);
            let old_ref: &Process = match &receiver_guard {
                Some(g) => g,
                None => sender,
            };
            let new_ref: &Process = match &new_guard {
                Some(g) => g,
                None => sender,
            };
            if cur_pid == dest_pid {
                delivered.dest_port = cur_port;
                write_u32(&mut delivered.bytes, 12, cur_port);
            } else {
                self.retranslate_queued_message(old_ref, new_ref, &mut delivered, cur_port);
                rollback_ports.clear();
            }
            dest_pid = cur_pid;
            dest_local_port = cur_port;
            receiver_guard = new_guard;
            receiver_slot = new_slot;
        }
        let Some(guard) = delivery_guard else {
            let r_ref: &Process = match &receiver_guard {
                Some(g) => g,
                None => sender,
            };
            let r_slot = match &receiver_slot {
                Some(s) => s,
                None => &sender_slot,
            };
            self.rollback_translated_ports(r_ref, r_slot, &rollback_ports);
            return Some(MACH_SEND_INVALID_DEST);
        };

        let final_receiver: &Process = match &receiver_guard {
            Some(g) => g,
            None => sender,
        };
        let final_slot = match &receiver_slot {
            Some(s) => s,
            None => &sender_slot,
        };
        if !final_receiver.vpm_inbox.push(delivered) {
            drop(guard);
            self.rollback_translated_ports(final_receiver, final_slot, &rollback_ports);
            return Some(0x1000_0004); // MACH_SEND_TIMED_OUT (queue full)
        }
        final_receiver
            .workqueue
            .machport_message_arrived(&final_receiver.ports, dest_local_port);
        final_receiver
            .workqueue
            .dispatch_manager_message_arrived();
        final_receiver.xpc.notify();
        drop(guard);
        // Drop peer `ProcessGuard` BEFORE any sleep (`absent_storm_sleep_ms`).
        drop(receiver_guard);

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
                std::thread::sleep(Duration::from_millis(absent_storm_sleep_ms));
                unsafe { enter() };
            } else {
                std::thread::sleep(Duration::from_millis(absent_storm_sleep_ms));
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
        let mut live_slots: Vec<Arc<ProcessSlot>> = Vec::new();
        for shard_lock in &self.tables.process_shards {
            let shard = shard_lock.read().unwrap_or_else(|e| e.into_inner());
            live_slots.extend(shard.values().cloned());
        }
        for slot in live_slots {
            let Some(proc_ref) = slot.pin() else {
                continue;
            };
            proc_ref.workqueue.dispatch_manager_message_arrived();
            proc_ref.workqueue.wake_workers();
            if is_exit && parent_pid != 0 && slot.pid == parent_pid {
                proc_ref.workqueue.deliver_signal(20); // SIGCHLD
                crate::darwin::semwait::notify_signal(&proc_ref);
            } else {
                proc_ref.xpc.notify();
            }
        }
    }

    fn ensure_global_port(
        &self,
        owner: &Process,
        owner_slot: &Arc<ProcessSlot>,
        local_port: u32,
    ) -> Result<GlobalPortId, u32> {
        {
            let b = owner_slot
                .bindings
                .read()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(binding) = b.by_local.get(&local_port) {
                return Ok(binding.global_id);
            }
        }
        if local_port == 0x103 {
            // IdentityPort::Task — bind to the process's canonical task port so
            // cross-VPM `CARenderServer` `_XRegisterClient` transfers resolve via
            // `pid_for_task` and fire `MACH_NOTIFY_DEAD_NAME` when the client exits.
            let id = self.get_or_create_task_port_gid(owner.pid);
            let inserted = {
                let mut b = owner_slot
                    .bindings
                    .write()
                    .unwrap_or_else(|e| e.into_inner());
                if let Some(existing) = b.by_local.get(&0x103) {
                    return Ok(existing.global_id);
                }
                b.insert(
                    0x103,
                    PortBinding {
                        global_id: id,
                        is_send_once: false,
                    },
                    true,
                );
                true
            };
            if inserted {
                if let Some(ch) = self.tables.get_port_channel(id) {
                    let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                    q.push_send_holder_unique(SendHolder {
                        pid: owner.pid,
                        port: 0x103,
                        is_send_once: false,
                    });
                }
            }
            return Ok(id);
        }
        if owner.ports.has_receive(local_port) {
            let id = self.tables.alloc_global_id();
            let ch = PortChannel::new(
                id,
                owner.pid,
                local_port,
                Vec::new(),
                false,
                None,
                PortKobject::None,
            );
            self.tables.insert_port_channel(ch);
            let winner = {
                let mut b = owner_slot
                    .bindings
                    .write()
                    .unwrap_or_else(|e| e.into_inner());
                if let Some(existing) = b.by_local.get(&local_port) {
                    existing.global_id
                } else {
                    b.insert(
                        local_port,
                        PortBinding {
                            global_id: id,
                            is_send_once: false,
                        },
                        false,
                    );
                    id
                }
            };
            if winner != id {
                self.tables.remove_port_channel(id);
            }
            return Ok(winner);
        }
        // Kernel/service send rights (e.g. Host, Task, IOKit object ports) have
        // `has_send` without a local receive right; promote them into a kernel-owned
        // global port object so passing them across XPC/MIG never fails with
        // `MACH_SEND_INVALID_RIGHT` (0x1000000a).
        if owner.ports.has_send(local_port) {
            let id = self.tables.alloc_global_id();
            let ch = PortChannel::new(
                id,
                0,
                0,
                vec![SendHolder {
                    pid: owner.pid,
                    port: local_port,
                    is_send_once: false,
                }],
                false,
                None,
                PortKobject::None,
            );
            self.tables.insert_port_channel(ch);
            let winner = {
                let mut b = owner_slot
                    .bindings
                    .write()
                    .unwrap_or_else(|e| e.into_inner());
                if let Some(existing) = b.by_local.get(&local_port) {
                    existing.global_id
                } else {
                    b.insert(
                        local_port,
                        PortBinding {
                            global_id: id,
                            is_send_once: false,
                        },
                        true,
                    );
                    id
                }
            };
            if winner != id {
                self.tables.remove_port_channel(id);
            }
            return Ok(winner);
        }
        if let Some(target) = owner.ports.send_once_target(local_port) {
            return self.ensure_global_port(owner, owner_slot, target);
        }
        Err(MACH_SEND_INVALID_RIGHT)
    }

    fn rollback_translated_ports(
        &self,
        receiver: &Process,
        receiver_slot: &Arc<ProcessSlot>,
        created: &[(GlobalPortId, u32)],
    ) {
        for &(gid, port) in created.iter().rev() {
            {
                let mut b = receiver_slot
                    .bindings
                    .write()
                    .unwrap_or_else(|e| e.into_inner());
                b.remove(port);
            }
            if let Some(ch) = self.tables.get_port_channel(gid) {
                let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                q.send_holders
                    .retain(|h| !(h.pid == receiver.pid && h.port == port));
            }
            if !receiver.ports.discard_send_once(port) {
                let _ = receiver.ports.deallocate(port);
            }
        }
    }

    fn translate_port_right_tracked(
        &self,
        sender: &Process,
        sender_slot: &Arc<ProcessSlot>,
        receiver: &Process,
        receiver_slot: &Arc<ProcessSlot>,
        sender_port: u32,
        disposition: u32,
        rollback: &mut Vec<(GlobalPortId, u32)>,
    ) -> Result<(u32, u32), u32> {
        self.translate_port_right_impl(
            sender,
            sender_slot,
            receiver,
            receiver_slot,
            sender_port,
            disposition,
            Some(rollback),
        )
    }

    fn translate_port_right(
        &self,
        sender: &Process,
        receiver: &Process,
        sender_port: u32,
        disposition: u32,
    ) -> Result<(u32, u32), u32> {
        let sender_slot = self.tables.ensure_process_slot(sender, false);
        let receiver_slot = self.tables.ensure_process_slot(receiver, false);
        self.translate_port_right_impl(
            sender,
            &sender_slot,
            receiver,
            &receiver_slot,
            sender_port,
            disposition,
            None,
        )
    }

    #[cfg(test)]
    fn translate_port_right_locked(
        &self,
        state: &mut TestHubState,
        sender: &Process,
        receiver: &Process,
        sender_port: u32,
        disposition: u32,
    ) -> Result<(u32, u32), u32> {
        let _ = state;
        self.translate_port_right(sender, receiver, sender_port, disposition)
    }

    fn translate_port_right_impl(
        &self,
        sender: &Process,
        sender_slot: &Arc<ProcessSlot>,
        receiver: &Process,
        receiver_slot: &Arc<ProcessSlot>,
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
                    let _ = self.ensure_global_port(sender, sender_slot, sender_port)?;
                    return Ok((sender_port, MACH_MSG_TYPE_MOVE_RECEIVE));
                }
                let global_id = self.ensure_global_port(sender, sender_slot, sender_port)?;
                let ch = self
                    .tables
                    .get_port_channel(global_id)
                    .ok_or(MACH_SEND_INVALID_DEST)?;
                let (new_recv, upgraded_existing) = self
                    .allocate_or_upgrade_receive(global_id, &ch, receiver, receiver_slot)
                    .ok_or(MACH_SEND_INVALID_DEST)?;
                // Transfer receive ownership to receiver. If sender still holds
                // send refs to this port, keep its binding pointing to `global_id`
                // so future sends route to the new owner!
                sender.ports.revoke_receive_keep_send(sender_port);
                let sender_kept_send = sender.ports.has_send(sender_port);
                {
                    let mut sb = sender_slot
                        .bindings
                        .write()
                        .unwrap_or_else(|e| e.into_inner());
                    if !sender_kept_send {
                        sb.remove(sender_port);
                    } else {
                        sb.insert(
                            sender_port,
                            PortBinding {
                                global_id,
                                is_send_once: false,
                            },
                            true,
                        );
                    }
                }
                let updated = {
                    let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                    if q.closed {
                        false
                    } else {
                        q.owner_pid = receiver.pid;
                        q.owner_port = new_recv;
                        ch.owner_pid_hint.store(receiver.pid, Ordering::Release);
                        q.send_holders
                            .retain(|h| !(h.pid == receiver.pid && h.port == new_recv));
                        if sender_kept_send {
                            q.push_send_holder_unique(SendHolder {
                                pid: sender.pid,
                                port: sender_port,
                                is_send_once: false,
                            });
                        }
                        true
                    }
                };
                if !updated {
                    if !upgraded_existing {
                        let mut rb = receiver_slot
                            .bindings
                            .write()
                            .unwrap_or_else(|e| e.into_inner());
                        rb.remove(new_recv);
                        drop(rb);
                        let _ = receiver.ports.destroy(new_recv);
                    }
                    return Err(MACH_SEND_INVALID_DEST);
                }
                // Quiesce in-flight deliveries that read `sender` as owner BEFORE
                // draining `sender.vpm_inbox`.
                ch.quiesce_prev_deliveries();
                let drained = sender.vpm_inbox.drain_for_port(sender_port);
                let had_queued = !drained.is_empty();
                for mut queued in drained {
                    self.retranslate_queued_message(sender, receiver, &mut queued, new_recv);
                    let _ = receiver.vpm_inbox.push(queued);
                }
                if had_queued {
                    receiver
                        .workqueue
                        .machport_message_arrived(&receiver.ports, new_recv);
                    receiver.xpc.notify();
                }
                Ok((new_recv, MACH_MSG_TYPE_MOVE_RECEIVE))
            }
            MACH_MSG_TYPE_MAKE_SEND | MACH_MSG_TYPE_COPY_SEND | MACH_MSG_TYPE_MOVE_SEND => {
                let global_id = self.ensure_global_port(sender, sender_slot, sender_port)?;
                let ch = self
                    .tables
                    .get_port_channel(global_id)
                    .ok_or(MACH_SEND_INVALID_RIGHT)?;
                let owner_match = {
                    let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                    if q.closed {
                        return Err(MACH_SEND_INVALID_RIGHT);
                    }
                    (q.owner_pid == receiver.pid && q.owner_port != 0).then_some(q.owner_port)
                };
                let target_port = if let Some(p) = owner_match {
                    receiver.ports.acquire_send(p);
                    p
                } else {
                    let existing_opt = {
                        let rb = receiver_slot
                            .bindings
                            .read()
                            .unwrap_or_else(|e| e.into_inner());
                        rb.find_send_port(global_id, receiver)
                    };
                    if let Some(existing) = existing_opt {
                        receiver.ports.acquire_send(existing);
                        existing
                    } else {
                        let new_send = receiver
                            .ports
                            .construct_send()
                            .ok_or(MACH_SEND_INVALID_DEST)?;
                        crate::darwin::iokit_sim::remove_port(receiver.pid, new_send);
                        let mut reused_raced: Option<u32> = None;
                        {
                            let mut rb = receiver_slot
                                .bindings
                                .write()
                                .unwrap_or_else(|e| e.into_inner());
                            if let Some(existing) = rb.find_send_port(global_id, receiver) {
                                reused_raced = Some(existing);
                            } else {
                                rb.insert(
                                    new_send,
                                    PortBinding {
                                        global_id,
                                        is_send_once: false,
                                    },
                                    true,
                                );
                            }
                        }
                        if let Some(existing) = reused_raced {
                            let _ = receiver.ports.deallocate(new_send);
                            receiver.ports.acquire_send(existing);
                            existing
                        } else {
                            let ok = {
                                let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                                if q.closed {
                                    false
                                } else if q.owner_pid == receiver.pid && q.owner_port != 0 {
                                    // Rare race: receiver acquired receive right simultaneously.
                                    let op = q.owner_port;
                                    drop(q);
                                    let mut rb = receiver_slot
                                        .bindings
                                        .write()
                                        .unwrap_or_else(|e| e.into_inner());
                                    rb.remove(new_send);
                                    drop(rb);
                                    let _ = receiver.ports.deallocate(new_send);
                                    receiver.ports.acquire_send(op);
                                    return self.finish_make_or_move_send(
                                        sender,
                                        sender_slot,
                                        sender_port,
                                        disposition,
                                        global_id,
                                        &ch,
                                        op,
                                    );
                                } else {
                                    q.push_send_holder_unique(SendHolder {
                                        pid: receiver.pid,
                                        port: new_send,
                                        is_send_once: false,
                                    });
                                    true
                                }
                            };
                            if !ok {
                                let mut rb = receiver_slot
                                    .bindings
                                    .write()
                                    .unwrap_or_else(|e| e.into_inner());
                                rb.remove(new_send);
                                drop(rb);
                                let _ = receiver.ports.deallocate(new_send);
                                return Err(MACH_SEND_INVALID_RIGHT);
                            }
                            if let Some(ref mut list) = created_rx {
                                list.push((global_id, new_send));
                            }
                            new_send
                        }
                    }
                };
                self.finish_make_or_move_send(
                    sender,
                    sender_slot,
                    sender_port,
                    disposition,
                    global_id,
                    &ch,
                    target_port,
                )
            }
            MACH_MSG_TYPE_MAKE_SEND_ONCE | MACH_MSG_TYPE_MOVE_SEND_ONCE => {
                let global_id = self.ensure_global_port(sender, sender_slot, sender_port)?;
                let ch = self
                    .tables
                    .get_port_channel(global_id)
                    .ok_or(MACH_SEND_INVALID_RIGHT)?;
                let new_so = receiver
                    .ports
                    .allocate_external_send_once()
                    .ok_or(MACH_SEND_INVALID_DEST)?;
                crate::darwin::iokit_sim::remove_port(receiver.pid, new_so);
                {
                    let mut rb = receiver_slot
                        .bindings
                        .write()
                        .unwrap_or_else(|e| e.into_inner());
                    rb.insert(
                        new_so,
                        PortBinding {
                            global_id,
                            is_send_once: true,
                        },
                        false,
                    );
                }
                {
                    let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                    if q.closed {
                        drop(q);
                        let mut rb = receiver_slot
                            .bindings
                            .write()
                            .unwrap_or_else(|e| e.into_inner());
                        rb.remove(new_so);
                        drop(rb);
                        let _ = receiver.ports.discard_send_once(new_so);
                        let _ = receiver.ports.deallocate(new_so);
                        return Err(MACH_SEND_INVALID_DEST);
                    }
                    q.send_holders.push(SendHolder {
                        pid: receiver.pid,
                        port: new_so,
                        is_send_once: true,
                    });
                }
                if let Some(ref mut list) = created_rx {
                    list.push((global_id, new_so));
                }
                if disposition == MACH_MSG_TYPE_MOVE_SEND_ONCE {
                    if sender.ports.send_once_target(sender_port).is_some() {
                        {
                            let mut sb = sender_slot
                                .bindings
                                .write()
                                .unwrap_or_else(|e| e.into_inner());
                            sb.remove(sender_port);
                        }
                        {
                            let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                            q.send_holders
                                .retain(|h| !(h.pid == sender.pid && h.port == sender_port));
                        }
                        let _ = sender.ports.discard_send_once(sender_port);
                    } else if sender.ports.has_receive(sender_port)
                        && ({
                            let sb = sender_slot
                                .bindings
                                .read()
                                .unwrap_or_else(|e| e.into_inner());
                            sb.by_local.get(&sender_port).is_none_or(|b| !b.is_send_once)
                        })
                    {
                        let _ = sender.ports.consume_self_send_once(sender_port);
                    } else {
                        {
                            let mut sb = sender_slot
                                .bindings
                                .write()
                                .unwrap_or_else(|e| e.into_inner());
                            sb.remove(sender_port);
                        }
                        {
                            let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                            q.send_holders
                                .retain(|h| !(h.pid == sender.pid && h.port == sender_port));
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

    #[allow(clippy::too_many_arguments)]
    fn finish_make_or_move_send(
        &self,
        sender: &Process,
        sender_slot: &Arc<ProcessSlot>,
        sender_port: u32,
        disposition: u32,
        global_id: GlobalPortId,
        ch: &Arc<PortChannel>,
        target_port: u32,
    ) -> Result<(u32, u32), u32> {
        if disposition == MACH_MSG_TYPE_MAKE_SEND {
            sender.ports.note_make_send(sender_port);
        }
        if disposition == MACH_MSG_TYPE_MOVE_SEND {
            let _ = sender.ports.deallocate(sender_port);
            if !sender.ports.has_send(sender_port) {
                if !sender.ports.has_receive(sender_port) {
                    {
                        let mut sb = sender_slot
                            .bindings
                            .write()
                            .unwrap_or_else(|e| e.into_inner());
                        sb.remove(sender_port);
                    }
                    {
                        let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                        q.send_holders
                            .retain(|h| !(h.pid == sender.pid && h.port == sender_port));
                    }
                    std::sync::atomic::fence(Ordering::SeqCst);
                    self.check_owner_no_senders(global_id);
                } else {
                    std::sync::atomic::fence(Ordering::SeqCst);
                    self.check_no_senders_for_owner(sender, sender_port, 0);
                }
            }
        }
        Ok((target_port, MACH_MSG_TYPE_MOVE_SEND))
    }

    fn propagate_conn_service_name(
        &self,
        parent_svc: Option<&str>,
        dest_pid: u32,
        dest_slot: &Arc<ProcessSlot>,
        child_rx_port: u32,
    ) {
        let Some(parent_svc) = parent_svc else {
            return;
        };
        let child_gid = {
            let b = dest_slot
                .bindings
                .read()
                .unwrap_or_else(|e| e.into_inner());
            b.by_local.get(&child_rx_port).map(|x| x.global_id)
        }
        .or_else(|| {
            for shard_lock in &self.tables.ports {
                let channels: Vec<Arc<PortChannel>> = {
                    let shard = shard_lock.read().unwrap_or_else(|e| e.into_inner());
                    shard
                        .values()
                        .filter(|c| c.owner_pid_hint.load(Ordering::Acquire) == dest_pid)
                        .cloned()
                        .collect()
                };
                for ch in channels {
                    let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                    if q.owner_pid == dest_pid && q.owner_port == child_rx_port {
                        return Some(ch.id);
                    }
                }
            }
            None
        });
        if let Some(child_gid) = child_gid {
            if let Some(ch) = self.tables.get_port_channel(child_gid) {
                let mut q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                if q.lookup_name.is_none() {
                    q.lookup_name = Some(format!("conn:{parent_svc}"));
                    self.tables.lookup_name_count.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
    }

    fn retranslate_queued_message(
        &self,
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
            match self.translate_port_right(old_owner, new_owner, remote_port, remote_disp) {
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
                        if let Ok((new_name, new_disp)) =
                            self.translate_port_right(old_owner, new_owner, p_name, p_disp)
                        {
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
                        if let Ok((new_name, new_disp)) =
                            self.translate_port_right(old_owner, new_owner, p_name, p_disp)
                        {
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
                                if let Ok((new_name, new_disp)) =
                                    self.translate_port_right(old_owner, new_owner, p_name, p_disp)
                                {
                                    write_u32(
                                        &mut queued.ool_segments[seg_idx].data,
                                        i * 4,
                                        new_name,
                                    );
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
    let mut rows: Vec<(String, u32, String)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for shard_lock in &hub.tables.ports {
        let channels: Vec<Arc<PortChannel>> = {
            let shard = shard_lock.read().unwrap_or_else(|e| e.into_inner());
            shard.values().cloned().collect()
        };
        for ch in channels {
            let (name_opt, owner_pid, native_kind, parked) = {
                let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
                (q.lookup_name.clone(), q.owner_pid, q.native_kind, q.parked)
            };
            let Some(name) = name_opt else {
                continue;
            };
            if let Some(f) = filter {
                if !name.contains(f) {
                    continue;
                }
            }
            if !seen.insert(name.clone()) {
                continue;
            }
            let kind = if let Some(nk) = native_kind {
                format!("native:{nk:?}")
            } else if parked {
                "parked".to_string()
            } else {
                "live".to_string()
            };
            rows.push((name, owner_pid, kind));
        }
    }

    let parked_snapshot: Vec<(String, GlobalPortId)> = {
        let reg = hub
            .tables
            .service_registry
            .read()
            .unwrap_or_else(|e| e.into_inner());
        reg.parked_services
            .iter()
            .map(|(k, &v)| (k.clone(), v))
            .collect()
    };
    for (name, gid) in parked_snapshot {
        if let Some(f) = filter {
            if !name.contains(f) {
                continue;
            }
        }
        if !seen.insert(name.clone()) {
            continue;
        }
        let native_kind = hub.tables.get_port_channel(gid).and_then(|ch| {
            let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
            q.native_kind
        });
        let kind = native_kind
            .map(|nk| format!("native:{nk:?}"))
            .unwrap_or_else(|| "parked".to_string());
        rows.push((name, 0, kind));
    }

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
    let mut by_pid: std::collections::BTreeMap<u32, (usize, usize)> =
        std::collections::BTreeMap::new();
    let mut pending: Vec<(u64, String)> = Vec::new();
    let mut detail_ports: Vec<(u64, u32, usize, String)> = Vec::new();
    let mut total_ports = 0usize;

    for shard_lock in &hub.tables.ports {
        let channels: Vec<Arc<PortChannel>> = {
            let shard = shard_lock.read().unwrap_or_else(|e| e.into_inner());
            shard.values().cloned().collect()
        };
        total_ports += channels.len();
        for ch in channels {
            let q = ch.queue.lock().unwrap_or_else(|e| e.into_inner());
            by_pid.entry(q.owner_pid).or_default().0 += 1;
            for h in &q.send_holders {
                by_pid.entry(h.pid).or_default().1 += 1;
            }
            if let Some(ref p_name) = q.pending_lookup {
                pending.push((ch.id.0, p_name.clone()));
            }
            if pid_filter == Some(q.owner_pid) {
                detail_ports.push((
                    ch.id.0,
                    q.owner_port,
                    q.send_holders.len(),
                    q.lookup_name.clone().unwrap_or_default(),
                ));
            }
        }
    }
    if pid_filter.is_some() {
        detail_ports.sort_by_key(|x| x.1);
    }

    let mut total_bindings = 0usize;
    for shard_lock in &hub.tables.process_shards {
        let slots: Vec<Arc<ProcessSlot>> = {
            let shard = shard_lock.read().unwrap_or_else(|e| e.into_inner());
            shard.values().cloned().collect()
        };
        for slot in slots {
            let b = slot.bindings.read().unwrap_or_else(|e| e.into_inner());
            total_bindings += b.by_local.len();
        }
    }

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
    let now = Instant::now();
    let mut rows: Vec<(u32, u64, u32, u128)> = {
        let rates = hub
            .tables
            .absent_lookup_rates
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        rates
            .iter()
            .map(|(&(pid, hash), &(started, count))| {
                (pid, hash, count, now.saturating_duration_since(started).as_millis())
            })
            .collect()
    };
    rows.sort_by(|a, b| b.2.cmp(&a.2));
    if rows.is_empty() {
        return "No absent-service lookup storms recorded.\n".to_string();
    }
    let mut out = format!(
        "{:<6} {:<8} {:<10} {:<18} {}\n",
        "PID", "COUNT", "AGE_MS", "HASH", "EXE"
    );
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
mod tests;

#[cfg(test)]
mod sharded_concurrency_tests {
    use super::*;
    use crate::darwin::TrapFrame;
    use std::ffi::c_void;
    use std::sync::Barrier;

    struct StressVm {
        mem: Vec<u8>,
        next_alloc: u64,
    }

    impl StressVm {
        fn new() -> Self {
            Self {
                mem: vec![0u8; 256 * 1024],
                next_alloc: 65536,
            }
        }
    }

    unsafe extern "C" fn stress_copy_in(
        ctx: *const c_void,
        addr: u64,
        out: *mut u8,
        len: usize,
    ) -> u32 {
        let vm = &*(ctx as *const StressVm);
        let a = addr as usize;
        if a + len > vm.mem.len() {
            return 14;
        }
        std::ptr::copy_nonoverlapping(vm.mem.as_ptr().add(a), out, len);
        0
    }

    unsafe extern "C" fn stress_copy_out(
        ctx: *const c_void,
        addr: u64,
        data: *const u8,
        len: usize,
    ) -> u32 {
        let vm = &mut *(ctx as *mut StressVm);
        let a = addr as usize;
        if a + len > vm.mem.len() {
            return 14;
        }
        std::ptr::copy_nonoverlapping(data, vm.mem.as_mut_ptr().add(a), len);
        0
    }

    unsafe extern "C" fn stress_vm_map(
        ctx: *const c_void,
        addr_out: *mut u64,
        size: u64,
        _mask: u64,
        _flags: u32,
        _prot: u32,
    ) -> u32 {
        let vm = &mut *(ctx as *mut StressVm);
        let aligned = (vm.next_alloc + 0x3fff) & !0x3fff;
        if (aligned + size) as usize > vm.mem.len() {
            return 3;
        }
        vm.next_alloc = aligned + size;
        *addr_out = aligned;
        0
    }

    unsafe extern "C" fn stress_vm_dealloc(_ctx: *const c_void, _addr: u64, _size: u64) -> u32 {
        0
    }

    unsafe extern "C" fn stress_wait_noop() {}

    fn make_stress_process(pid: u32, hub: Arc<MachHub>, vm: &mut StressVm) -> Box<Process> {
        let mut p = Box::new(Process::new_with_hub(pid, 1, u64::from(pid) * 10, hub.clone()));
        p.host_context = (vm as *mut StressVm).cast();
        p.copy_in = Some(stress_copy_in);
        p.copy_out = Some(stress_copy_out);
        p.vm_map = Some(stress_vm_map);
        p.vm_deallocate = Some(stress_vm_dealloc);
        p.wait_leave = Some(stress_wait_noop);
        p.wait_enter = Some(stress_wait_noop);
        unsafe { hub.register_process(&*p as *const Process) };
        p
    }

    #[test]
    fn concurrent_32_threads_100k_mach_msg_across_16_ports_no_deadlocks() {
        const PORT_COUNT: usize = 16;
        const MSGS_PER_SENDER: usize = 6_250; // 16 senders * 6250 = 100,000 mach_msg
        const EXPECTED_TOTAL: usize = PORT_COUNT * MSGS_PER_SENDER;

        let hub = Arc::new(MachHub::new());
        let checked_in = Arc::new(Barrier::new(32));
        let done_barrier = Arc::new(Barrier::new(32));
        let total_received = Arc::new(AtomicUsize::new(0));
        let mut handles = Vec::with_capacity(32);

        for p in 0..PORT_COUNT {
            let h = Arc::clone(&hub);
            let b_in = Arc::clone(&checked_in);
            let b_done = Arc::clone(&done_barrier);
            let rx_total = Arc::clone(&total_received);
            handles.push(std::thread::spawn(move || {
                let mut vm = Box::new(StressVm::new());
                let server = make_stress_process(4001 + p as u32, Arc::clone(&h), &mut vm);
                let svc_name = format!("com.test.sharded.port.{p}");
                let srv_recv = h.check_in_service(&server, &svc_name).expect("check_in");
                b_in.wait();

                let srv_buf = 4096u64;
                let mut received = 0usize;
                let deadline = Instant::now() + Duration::from_secs(60);
                while received < MSGS_PER_SENDER {
                    assert!(
                        Instant::now() < deadline,
                        "receiver {p} timed out after {received}/{MSGS_PER_SENDER} messages"
                    );
                    let mut rx_frame = TrapFrame {
                        number: -47,
                        arguments: [
                            srv_buf,
                            2 | 0x100, // MACH_RCV_MSG | MACH_RCV_TIMEOUT
                            0,
                            0,
                            0,
                            u64::from(srv_recv) << 32,
                            512,
                            200,
                        ],
                        ..Default::default()
                    };
                    assert!(server.dispatch(&mut rx_frame));
                    let res = rx_frame.result[0] as u32;
                    if res == 0 {
                        assert_eq!(read_u32(&vm.mem, srv_buf as usize + 12), srv_recv);
                        assert_eq!(read_u32(&vm.mem, srv_buf as usize + 20), 0x5000_0000);
                        assert_eq!(read_u32(&vm.mem, srv_buf as usize + 28), p as u32);
                        received += 1;
                    } else {
                        assert_eq!(res, 0x1000_4003); // MACH_RCV_TIMED_OUT
                    }
                }
                rx_total.fetch_add(received, Ordering::AcqRel);
                b_done.wait();
                drop(server);
            }));
        }

        for s in 0..PORT_COUNT {
            let h = Arc::clone(&hub);
            let b_in = Arc::clone(&checked_in);
            let b_done = Arc::clone(&done_barrier);
            handles.push(std::thread::spawn(move || {
                let mut vm = Box::new(StressVm::new());
                let client = make_stress_process(5001 + s as u32, Arc::clone(&h), &mut vm);
                b_in.wait();

                let mut send_ports = [0u32; PORT_COUNT];
                for p in 0..PORT_COUNT {
                    let svc_name = format!("com.test.sharded.port.{p}");
                    send_ports[p] = h.lookup_service(&client, &svc_name).expect("lookup");
                }

                let req_addr = 4096usize;
                let msg_len = 32usize;
                for m in 0..MSGS_PER_SENDER {
                    let target_port_idx = (s + m) % PORT_COUNT;
                    write_u32(&mut vm.mem, req_addr, MACH_MSG_TYPE_COPY_SEND);
                    write_u32(&mut vm.mem, req_addr + 4, msg_len as u32);
                    write_u32(&mut vm.mem, req_addr + 8, send_ports[target_port_idx]);
                    write_u32(&mut vm.mem, req_addr + 12, 0);
                    write_u32(&mut vm.mem, req_addr + 16, 0);
                    write_u32(&mut vm.mem, req_addr + 20, 0x5000_0000);
                    write_u32(&mut vm.mem, req_addr + 24, s as u32);
                    write_u32(&mut vm.mem, req_addr + 28, target_port_idx as u32);
                    loop {
                        match h.try_route_send(&client, req_addr as u64, msg_len, &[]) {
                            Some(0) => break,
                            Some(0x1000_0004) => std::thread::yield_now(), // inbox cap backpressure
                            other => panic!("unexpected route status: {other:?}"),
                        }
                    }
                }
                b_done.wait();
                drop(client);
            }));
        }

        for handle in handles {
            handle.join().expect("worker thread panicked");
        }
        assert_eq!(total_received.load(Ordering::Acquire), EXPECTED_TOTAL);
    }

    #[test]
    fn port_channel_32_threads_100k_condvar_backpressure_no_deadlocks() {
        const PORT_COUNT: usize = 16;
        const MSGS_PER_SENDER: usize = 6_250; // 100,000 total
        const EXPECTED_TOTAL: usize = PORT_COUNT * MSGS_PER_SENDER;

        let hub = Arc::new(MachHub::new());
        let mut channels = Vec::with_capacity(PORT_COUNT);
        for i in 0..PORT_COUNT {
            let gid = hub.tables.alloc_global_id();
            let ch = PortChannel::new(
                gid,
                4000 + i as u32,
                0x1000 + i as u32,
                Vec::new(),
                false,
                None,
                PortKobject::None,
            );
            {
                let mut q = ch.queue.lock().unwrap();
                q.capacity = 32; // Force frequent `not_full` / `not_empty` Condvar waits.
            }
            hub.tables.insert_port_channel(Arc::clone(&ch));
            channels.push((gid, ch));
        }

        let total_received = Arc::new(AtomicUsize::new(0));
        let mut handles = Vec::with_capacity(32);

        for p in 0..PORT_COUNT {
            let h = Arc::clone(&hub);
            let gid = channels[p].0;
            let rx_total = Arc::clone(&total_received);
            handles.push(std::thread::spawn(move || {
                let mut received = 0usize;
                while received < MSGS_PER_SENDER {
                    let ch = h.tables.get_port_channel(gid).expect("port channel");
                    let msg = ch
                        .pop_blocking(Some(Duration::from_secs(10)))
                        .expect("channel pop timed out");
                    assert_eq!(msg.dest_port, p as u32);
                    received += 1;
                }
                rx_total.fetch_add(received, Ordering::AcqRel);
            }));
        }

        for s in 0..PORT_COUNT {
            let h = Arc::clone(&hub);
            let gids: Vec<GlobalPortId> = channels.iter().map(|(g, _)| *g).collect();
            handles.push(std::thread::spawn(move || {
                for m in 0..MSGS_PER_SENDER {
                    let p = (s + m) % PORT_COUNT;
                    let ch = h.tables.get_port_channel(gids[p]).expect("port channel");
                    let msg = DeliveredMessage {
                        dest_port: p as u32,
                        bytes: vec![0u8; 24],
                        ool_segments: Vec::new(),
                        auxiliary: Vec::new(),
                        sender_pid: 5000 + s as u32,
                        sender_uid: 501,
                        sender_tid: 1,
                    };
                    ch.push_blocking(msg, Some(Duration::from_secs(10)))
                        .expect("channel push timed out");
                }
            }));
        }

        for handle in handles {
            handle.join().expect("channel stress thread panicked");
        }
        assert_eq!(total_received.load(Ordering::Acquire), EXPECTED_TOTAL);
        for (_, ch) in channels {
            assert_eq!(ch.pending_count.load(Ordering::Acquire), 0);
        }
    }
}
