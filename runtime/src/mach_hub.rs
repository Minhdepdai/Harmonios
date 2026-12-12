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
use std::collections::{HashMap, VecDeque};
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

const MACH_MSG_PORT_DESCRIPTOR: u8 = 0;
const MACH_MSG_OOL_DESCRIPTOR: u8 = 1;
const MACH_MSG_OOL_PORTS_DESCRIPTOR: u8 = 2;
const MACH_MSG_OOL_VOLATILE_DESCRIPTOR: u8 = 3;
const MACH_MSG_GUARDED_PORT_DESCRIPTOR: u8 = 4;

const MACH_SEND_INVALID_DEST: u32 = 0x1000_0003;
const MACH_SEND_INVALID_DATA: u32 = 0x1000_0002;
const MACH_SEND_INVALID_RIGHT: u32 = 0x1000_000a;
const MAX_VPM_MESSAGE_BYTES: usize = 64 * 1024;
const MAX_VPM_OOL_BYTES: usize = 4 * 1024 * 1024;
const MAX_INBOX_CAPACITY: usize = 256;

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

/// Per-virtual-process incoming queue of cross-process Mach messages.
#[derive(Default)]
pub struct ProcessInbox {
    queue: Mutex<VecDeque<DeliveredMessage>>,
}

impl ProcessInbox {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&self, msg: DeliveredMessage) -> bool {
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        if q.len() >= MAX_INBOX_CAPACITY {
            return false;
        }
        q.push_back(msg);
        true
    }

    pub fn has_pending_for(&self, ports: &Space, receiver: u32) -> bool {
        let q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        q.iter().any(|m| {
            m.dest_port == receiver || ports.port_set_contains(receiver, m.dest_port)
        })
    }

    /// Peek at the first matching message's `(dest_port, body_len, aux_len)`
    /// without removing it (used for `MACH_RCV_TOO_LARGE` probes).
    pub fn peek_matching(&self, ports: &Space, receiver: u32) -> Option<(u32, usize, usize)> {
        let q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        q.iter()
            .find(|m| m.dest_port == receiver || ports.port_set_contains(receiver, m.dest_port))
            .map(|m| (m.dest_port, m.bytes.len(), m.auxiliary.len()))
    }

    pub fn pop_matching(&self, ports: &Space, receiver: u32) -> Option<DeliveredMessage> {
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        let idx = q.iter().position(|m| {
            m.dest_port == receiver || ports.port_set_contains(receiver, m.dest_port)
        })?;
        q.remove(idx)
    }

    /// Re-insert a message at the front if copyout failed due to a too-small
    /// receiver buffer.
    pub fn push_front(&self, msg: DeliveredMessage) {
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        q.push_front(msg);
    }

    /// Drain all queued messages destined for a receive port being transferred
    /// via `MACH_MSG_TYPE_MOVE_RECEIVE`.
    pub fn drain_for_port(&self, port: u32) -> Vec<DeliveredMessage> {
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        let mut moved = Vec::new();
        let mut remaining = VecDeque::with_capacity(q.len());
        while let Some(m) = q.pop_front() {
            if m.dest_port == port {
                moved.push(m);
            } else {
                remaining.push_back(m);
            }
        }
        *q = remaining;
        moved
    }

    pub fn len(&self) -> usize {
        self.queue.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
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
}

/// Callback invoked when a virtual process looks up an on-demand Mach service
/// that has not yet checked in. Returns `true` if a daemon spawn was initiated.
pub type OnDemandSpawner = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// Callback invoked by Darwin `posix_spawn` to launch a registered virtual
/// executable / `.appex` extension on a new thread inside this host PID.
/// Returns the virtual PID (`> 0`) or `0` if not registered.
pub type OnDemandExecSpawner = Arc<dyn Fn(&str) -> u64 + Send + Sync>;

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
    /// Shared VM memory entries (`mach_make_memory_entry_64` -> `(addr, size)`)
    /// keyed by `GlobalPortId` so `xpc_shmem_t` transfers across virtual processes.
    memory_entries: HashMap<GlobalPortId, (u64, u64)>,
    /// Kernel-owned Darwin fileports (`fileport_makeport` / `fileport_makefd`)
    /// keyed by `GlobalPortId` so `NSFileHandle` / `xpc_fd_t` transfers cleanly
    /// across virtual processes via `MACH_MSG_PORT_DESCRIPTOR`.
    fileports: HashMap<GlobalPortId, FileportEntry>,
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

impl Default for HubState {
    fn default() -> Self {
        Self {
            processes: HashMap::new(),
            ports: HashMap::new(),
            bindings: HashMap::new(),
            services: HashMap::new(),
            spawner: None,
            exec_spawner: None,
            activating: HashMap::new(),
            failed_services: HashMap::new(),
            memory_entries: HashMap::new(),
            fileports: HashMap::new(),
        }
    }
}

pub struct MachHub {
    next_port_id: AtomicU64,
    inner: Mutex<HubState>,
    service_ready: Condvar,
}

unsafe impl Send for MachHub {}
unsafe impl Sync for MachHub {}

static GLOBAL_HUB: OnceLock<Arc<MachHub>> = OnceLock::new();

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
        }
    }

    fn alloc_global_id(&self) -> GlobalPortId {
        GlobalPortId(self.next_port_id.fetch_add(1, Ordering::Relaxed))
    }

    /// Register a live virtual `Process` by its Darwin PID so other virtual
    /// processes can route Mach messages directly to it.
    pub fn register_process(&self, process: *const Process) {
        if process.is_null() {
            return;
        }
        let pid = unsafe { (*process).pid };
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.processes.insert(pid, process as usize);
    }

    /// Unregister a virtual `Process` on exit/drop, removing its services and
    /// releasing any cross-process bindings it held.
    pub fn unregister_process(&self, pid: u32) {
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.processes.remove(&pid);
        let owned_ids: Vec<GlobalPortId> = state
            .ports
            .iter()
            .filter_map(|(id, obj)| (obj.owner_pid == pid).then_some(*id))
            .collect();
        state.services.retain(|_, id| !owned_ids.contains(id));
        for id in &owned_ids {
            state.ports.remove(id);
            state.memory_entries.remove(id);
        }
        state.bindings.retain(|(p, _), binding| {
            *p != pid && !owned_ids.contains(&binding.global_id)
        });
        for obj in state.ports.values_mut() {
            obj.send_holders.retain(|(p, _)| *p != pid);
        }
        let orphan_fileports: Vec<GlobalPortId> = state
            .ports
            .iter()
            .filter_map(|(id, obj)| {
                (obj.owner_pid == 0 && obj.send_holders.is_empty()).then_some(*id)
            })
            .collect();
        for id in orphan_fileports {
            state.ports.remove(&id);
            state.fileports.remove(&id);
        }
        self.service_ready.notify_all();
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

    /// Register a `mach_make_memory_entry_64` shared memory object in `MachHub`
    /// and return a send-right port name in `process`'s Mach port space.
    pub fn register_memory_entry(&self, process: &Process, addr: u64, size: u64) -> Option<u32> {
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
                owner_pid: process.pid,
                owner_port: port,
                send_holders: vec![(process.pid, port)],
            },
        );
        state.bindings.insert(
            (process.pid, port),
            PortBinding {
                global_id,
                is_send_once: false,
            },
        );
        state.memory_entries.insert(global_id, (addr, size));
        Some(port)
    }

    /// Look up `(source_addr, size)` for a Mach memory entry port in `pid`.
    pub fn lookup_memory_entry(&self, pid: u32, port: u32) -> Option<(u64, u64)> {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let binding = state.bindings.get(&(pid, port))?;
        state.memory_entries.get(&binding.global_id).copied()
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

    fn grant_service_send_locked(
        state: &mut HubState,
        process: &Process,
        name: &str,
    ) -> Option<u32> {
        let global_id = *state.services.get(name)?;
        let obj = state.ports.get_mut(&global_id)?;
        if !state.processes.contains_key(&obj.owner_pid) {
            return None;
        }
        // If caller owns the receive right itself, acquire a send ref on its own port.
        if obj.owner_pid == process.pid {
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
        let remote_port = read_u32(&header, 8);
        if remote_port == 0 {
            return None;
        }

        // Fast check without copying full body if not a cross-process port.
        if !self.is_remote_port(sender.pid, remote_port) {
            return None;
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
        // Normalize msgh_size (mach_msg2 scalar callers may leave header size 0).
        write_u32(&mut bytes, 4, msg_size as u32);

        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state
            .processes
            .entry(sender.pid)
            .or_insert(sender as *const Process as usize);

        let Some(&remote_binding) = state.bindings.get(&(sender.pid, remote_port)) else {
            return Some(MACH_SEND_INVALID_DEST);
        };
        let Some((dest_pid, dest_local_port)) = state
            .ports
            .get(&remote_binding.global_id)
            .map(|o| (o.owner_pid, o.owner_port))
        else {
            return Some(MACH_SEND_INVALID_DEST);
        };
        if dest_pid == sender.pid {
            return None;
        }
        let Some(&receiver_addr) = state.processes.get(&dest_pid) else {
            return Some(MACH_SEND_INVALID_DEST);
        };
        // SAFETY: `receiver_addr` is live for the entire duration we hold `state`.
        let receiver: &Process = unsafe { &*(receiver_addr as *const Process) };

        let orig_bits = read_u32(&bytes, 0);
        let remote_disp = orig_bits & 0x1f;
        let local_disp = (orig_bits >> 8) & 0x1f;
        let complex = orig_bits & MACH_MSGH_BITS_COMPLEX != 0;
        let orig_local_port = read_u32(&bytes, 12);

        // 1. Translate sender's reply port (`msgh_local_port`) into receiver's
        //    `msgh_remote_port` per XNU `ipc_kmsg_copyout_header`.
        let (rx_remote_port, rx_remote_disp) = if orig_local_port != 0 && local_disp != 0 {
            match self.translate_port_right_locked(
                &mut state,
                sender,
                receiver,
                orig_local_port,
                local_disp,
            ) {
                Ok(pair) => pair,
                Err(err) => return Some(err),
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

        // 2. Translate complex descriptors (ports, OOL buffers, OOL port arrays).
        let mut ool_segments = Vec::new();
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
                // LP64 descriptor type byte lives at +11 for 12-byte port desc
                // and +15 for 16-byte OOL / OOL-ports desc. Peek +11 first:
                // in LP64 XNU `mach_msg_type_descriptor_t`, `type` is ALWAYS
                // byte +11 for `mach_msg_port_descriptor_t` (0), and for OOL (1)
                // / OOL_PORTS (2) byte +11 is part of `deallocate/copy/pad1`
                // while `type` is at byte +15? Let's verify LP64 layout:
                //   mach_msg_port_descriptor_t (12 bytes):
                //     u32 name (+0), u32 pad1 (+4), u16 pad2 (+8), u8 disp (+10), u8 type (+11)
                //   mach_msg_ool_descriptor_t (16 bytes on LP64):
                //     u64 address (+0), u8 deallocate (+8), u8 copy (+9), u8 pad1 (+10),
                //     u8 type (+11), u32 size (+12)
                //   mach_msg_ool_ports_descriptor_t (16 bytes on LP64):
                //     u64 address (+0), u8 deallocate (+8), u8 copy (+9), u8 disp (+10),
                //     u8 type (+11), u32 count (+12)
                // Notice: in XNU LP64 `type` is ALWAYS at byte offset +11!!
                let desc_type = bytes[offset + 11];
                match desc_type {
                    MACH_MSG_PORT_DESCRIPTOR => {
                        let p_name = read_u32(&bytes, offset);
                        let p_disp = u32::from(bytes[offset + 10]);
                        if p_name != 0 {
                            match self.translate_port_right_locked(
                                &mut state, sender, receiver, p_name, p_disp,
                            ) {
                                Ok((new_name, new_disp)) => {
                                    write_u32(&mut bytes, offset, new_name);
                                    bytes[offset + 10] = new_disp as u8;
                                }
                                Err(err) => return Some(err),
                            }
                        }
                        offset += 12;
                    }
                    MACH_MSG_GUARDED_PORT_DESCRIPTOR => {
                        // XNU LP64 mach_msg_guarded_port_descriptor_t (16 bytes):
                        // guard_ctx (+0..8), flags (+8..10), disp (+10), type=4 (+11), name (+12..16).
                        if offset + 16 > bytes.len() {
                            return Some(MACH_SEND_INVALID_DATA);
                        }
                        let p_name = read_u32(&bytes, offset + 12);
                        let p_disp = u32::from(bytes[offset + 10]);
                        if p_name != 0 {
                            match self.translate_port_right_locked(
                                &mut state, sender, receiver, p_name, p_disp,
                            ) {
                                Ok((new_name, new_disp)) => {
                                    write_u32(&mut bytes, offset + 12, new_name);
                                    bytes[offset + 10] = new_disp as u8;
                                }
                                Err(err) => return Some(err),
                            }
                        }
                        offset += 16;
                    }
                    MACH_MSG_OOL_DESCRIPTOR | MACH_MSG_OOL_VOLATILE_DESCRIPTOR => {
                        if offset + 16 > bytes.len() {
                            return Some(MACH_SEND_INVALID_DATA);
                        }
                        let ool_addr = read_u64(&bytes, offset);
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
                        }
                        write_u64(&mut bytes, offset, 0);
                        ool_segments.push(DeliveredOolSegment {
                            descriptor_address_offset: offset,
                            data: ool_data,
                        });
                        offset += 16;
                    }
                    MACH_MSG_OOL_PORTS_DESCRIPTOR => {
                        if offset + 16 > bytes.len() {
                            return Some(MACH_SEND_INVALID_DATA);
                        }
                        let ool_addr = read_u64(&bytes, offset);
                        let p_disp = u32::from(bytes[offset + 10]);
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
                        }
                        let mut out_disp = p_disp;
                        for i in 0..count {
                            let p_name = read_u32(&raw_ports, i * 4);
                            if p_name != 0 {
                                match self.translate_port_right_locked(
                                    &mut state, sender, receiver, p_name, p_disp,
                                ) {
                                    Ok((new_name, new_disp)) => {
                                        write_u32(&mut raw_ports, i * 4, new_name);
                                        out_disp = new_disp;
                                    }
                                    Err(err) => return Some(err),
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
                        crate::darwin::xpc::console_line(
                            sender,
                            format_args!(
                                "VPM route unsupported desc: pid={} -> pid={} type={} off={} size={}",
                                sender.pid, dest_pid, desc_type, offset, bytes.len()
                            ),
                        );
                        return Some(MACH_SEND_INVALID_DATA);
                    }
                }
            }
        }

        // 3. Consume sender's send-once right if this was a one-shot reply.
        if remote_binding.is_send_once || remote_disp == MACH_MSG_TYPE_MOVE_SEND_ONCE {
            state.bindings.remove(&(sender.pid, remote_port));
            if let Some(obj) = state.ports.get_mut(&remote_binding.global_id) {
                obj.send_holders
                    .retain(|&(p, n)| !(p == sender.pid && n == remote_port));
            }
            let _ = sender.ports.deallocate(remote_port);
        }

        // 4. Deliver into receiver's VPM inbox and wake receiver's mach_msg +
        //    kevent(EVFILT_MACHPORT) workloop!
        static ROUTE_LOG_COUNT: AtomicU64 = AtomicU64::new(0);
        if ROUTE_LOG_COUNT.fetch_add(1, Ordering::Relaxed) < 60 {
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
        let delivered = DeliveredMessage {
            dest_port: dest_local_port,
            bytes,
            ool_segments,
            auxiliary: auxiliary.to_vec(),
            sender_pid: sender.pid,
            sender_uid: 501,
            sender_tid: sender.thread_id as u32,
        };
        if !receiver.vpm_inbox.push(delivered) {
            return Some(0x1000_0004); // MACH_SEND_TIMED_OUT (queue full)
        }
        receiver.workqueue.machport_message_arrived(dest_local_port);
        receiver.workqueue.dispatch_manager_message_arrived();
        receiver.xpc.notify();
        Some(0)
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
        if !owner.ports.has_receive(local_port) {
            return Err(MACH_SEND_INVALID_RIGHT);
        }
        let id = self.alloc_global_id();
        state.ports.insert(
            id,
            PortObject {
                owner_pid: owner.pid,
                owner_port: local_port,
                send_holders: Vec::new(),
            },
        );
        state.bindings.insert(
            (owner.pid, local_port),
            PortBinding {
                global_id: id,
                is_send_once: false,
            },
        );
        Ok(id)
    }

    fn translate_port_right_locked(
        &self,
        state: &mut HubState,
        sender: &Process,
        receiver: &Process,
        sender_port: u32,
        disposition: u32,
    ) -> Result<(u32, u32), u32> {
        match disposition {
            MACH_MSG_TYPE_MOVE_RECEIVE => {
                if !sender.ports.has_receive(sender_port) {
                    return Err(MACH_SEND_INVALID_RIGHT);
                }
                let global_id = self.ensure_global_port_locked(state, sender, sender_port)?;
                let new_recv = receiver
                    .ports
                    .allocate_receive()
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
                state.bindings.insert(
                    (receiver.pid, new_recv),
                    PortBinding {
                        global_id,
                        is_send_once: false,
                    },
                );
                // Move any already-queued VPM messages along with the receive right.
                for mut queued in sender.vpm_inbox.drain_for_port(sender_port) {
                    queued.dest_port = new_recv;
                    write_u32(&mut queued.bytes, 12, new_recv);
                    let _ = receiver.vpm_inbox.push(queued);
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
                    obj.send_holders.push((receiver.pid, new_send));
                    state.bindings.insert(
                        (receiver.pid, new_send),
                        PortBinding {
                            global_id,
                            is_send_once: false,
                        },
                    );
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
                if disposition == MACH_MSG_TYPE_MOVE_SEND_ONCE {
                    state.bindings.remove(&(sender.pid, sender_port));
                    if let Some(o) = state.ports.get_mut(&global_id) {
                        o.send_holders
                            .retain(|&(p, n)| !(p == sender.pid && n == sender_port));
                    }
                    let _ = sender.ports.deallocate(sender_port);
                }
                Ok((new_so, MACH_MSG_TYPE_MOVE_SEND_ONCE))
            }
            _ => Err(MACH_SEND_INVALID_RIGHT),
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
        hub.register_process(&*p as *const Process);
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
}
