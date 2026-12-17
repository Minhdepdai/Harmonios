//! Stateful Darwin concurrency, timer, process, SysV IPC, and POSIX AIO syscalls.
//!
//! Covers:
//! - All 13 `BsdthreadCtlOp` operations (`__bsdthread_ctl`, 478)
//! - All 11 `WorkIntervalOp` operations (`__work_interval_ctl`, 499)
//! - All 9 `WorkqOp` operations (`workq_kernreturn`, 368)
//! - Interval timers (`setitimer` 83, `getitimer` 86)
//! - Pthread cancellation (`__pthread_markcancel` 332, `__pthread_canceled` 333)
//! - Mach eventlink (`mach_eventlink_signal` 496, `mach_eventlink_wait_until` 497,
//!   `mach_eventlink_signal_wait_until` 498)
//! - Supplementary groups (`getgroups` 79, `setgroups` 80, `setsgroups` 287,
//!   `getsgroups` 288, `setwgroups` 289, `getwgroups` 290) and priority
//!   (`setpriority` 96, `getpriority` 100)
//! - Clock / NTP / bridge time (`adjtime` 140, `ntp_adjtime` 527, `ntp_gettime` 528,
//!   `__mach_bridge_remote_time` 531)
//! - SysV IPC: shared memory (`shmget`/`shmat`/`shmdt`/`shmctl`/`shmsys`),
//!   semaphores (`semget`/`semop`/`semctl`/`semsys`), and message queues
//!   (`msgget`/`msgsnd`/`msgrcv`/`msgctl`/`msgsys`)
//! - POSIX AIO (`aio_read`/`aio_write`/`aio_readv`/`aio_writev`/`aio_fsync`/
//!   `aio_error`/`aio_return`/`aio_cancel`/`aio_suspend`/`lio_listio`)

use super::abi::{
    BsdthreadCtlOp, ClockKind, Errno, IdentityPort, KernReturn, WorkIntervalOp, WorkqOp,
    ARM64_PAGE_MASK, QOS_CLASS_MAX, QOS_MAX_PARALLELISM_FLAGS_MASK, QOS_PARALLELISM_REALTIME,
    WORK_INTERVAL_FLAG_JOINABLE,
};
use super::{threads, vpm_proc, Process, TrapFrame};
use crate::vfs::DescriptorKind;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// ============================================================================
// Common helpers
// ============================================================================

fn host_parallelism() -> u64 {
    static PARALLELISM: OnceLock<u64> = OnceLock::new();
    *PARALLELISM.get_or_init(|| {
        std::thread::available_parallelism()
            .map(|count| count.get() as u64)
            .unwrap_or(1)
    })
}

fn current_thread_key(process: &Process) -> u64 {
    threads::port(process)
        .map(u64::from)
        .unwrap_or_else(|| IdentityPort::Thread.as_u64())
}

fn resolve_thread_key(process: &Process, port_arg: u64) -> u64 {
    if port_arg != 0 {
        port_arg
    } else {
        current_thread_key(process)
    }
}

fn copy_in_bytes(process: &Process, addr: u64, dst: &mut [u8]) -> Result<(), u32> {
    if dst.is_empty() {
        return Ok(());
    }
    if addr == 0 {
        return Err(Errno::Efault.code());
    }
    let Some(read) = process.copy_in else {
        return Err(Errno::Efault.code());
    };
    if unsafe { read(process.host_context, addr, dst.as_mut_ptr(), dst.len()) } != 0 {
        Err(Errno::Efault.code())
    } else {
        Ok(())
    }
}

fn copy_out_bytes(process: &Process, addr: u64, src: &[u8]) -> Result<(), u32> {
    if src.is_empty() {
        return Ok(());
    }
    if addr == 0 {
        return Err(Errno::Efault.code());
    }
    let Some(write) = process.copy_out else {
        return Err(Errno::Efault.code());
    };
    if unsafe { write(process.host_context, addr, src.as_ptr(), src.len()) } != 0 {
        Err(Errno::Efault.code())
    } else {
        Ok(())
    }
}

fn read_clock_ns(process: &Process, kind: ClockKind) -> u64 {
    if let Some(clock) = process.clock {
        let mut value = 0u64;
        if unsafe { clock(process.host_context, kind.raw(), &mut value) } == 0 {
            return value;
        }
    }
    match kind {
        ClockKind::Realtime => SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as u64,
        ClockKind::Monotonic | ClockKind::Continuous => {
            static EPOCH: OnceLock<Instant> = OnceLock::new();
            let start = EPOCH.get_or_init(Instant::now);
            start.elapsed().as_nanos() as u64
        }
    }
}

fn realtime_sec(process: &Process) -> i64 {
    (read_clock_ns(process, ClockKind::Realtime) / 1_000_000_000) as i64
}

fn read_le_u16(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

fn read_le_i16(buf: &[u8], off: usize) -> i16 {
    i16::from_le_bytes([buf[off], buf[off + 1]])
}

fn read_le_u32(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

fn read_le_i32(buf: &[u8], off: usize) -> i32 {
    i32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

fn read_le_u64(buf: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
        buf[off + 4],
        buf[off + 5],
        buf[off + 6],
        buf[off + 7],
    ])
}

fn read_le_i64(buf: &[u8], off: usize) -> i64 {
    i64::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
        buf[off + 4],
        buf[off + 5],
        buf[off + 6],
        buf[off + 7],
    ])
}

// ============================================================================
// Per-process state container
// ============================================================================

#[derive(Default)]
#[allow(dead_code)]
struct ThreadQosState {
    qos: u64,
    voucher: u32,
    set_self_flags: u64,
    overrides: Vec<(u64, u64)>, // (resource, priority)
    dispatch_override: u64,
    async_overrides: HashMap<u64, u64>, // resource -> priority
    workq_allow_kill: bool,
    dispatch_apply_attr: u64,
}

impl ThreadQosState {
    fn effective_qos(&self) -> u64 {
        let mut eff = self.qos.max(self.dispatch_override);
        for &(_, prio) in &self.overrides {
            eff = eff.max(prio);
        }
        for &prio in self.async_overrides.values() {
            eff = eff.max(prio);
        }
        eff
    }
}

#[derive(Default)]
#[allow(dead_code)]
struct BsdthreadState {
    threads: HashMap<u64, ThreadQosState>,
    workq_allow_sigmask: u64,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[allow(dead_code)]
struct WorkIntervalNotify {
    start: u64,
    finish: u64,
    deadline: u64,
    next_start: u64,
    notify_flags: u32,
    create_flags: u32,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[allow(dead_code)]
struct WorkIntervalInstance {
    id: u64,
    start: u64,
    finish: u64,
    deadline: u64,
    complexity: u64,
    flags: u32,
}

#[allow(dead_code)]
struct WorkIntervalEntry {
    id: u64,
    port: u32,
    create_flags: u32,
    name: String,
    workload_id: u64,
    workload_flags: u32,
    last_notify: Option<WorkIntervalNotify>,
    instances: HashMap<u64, WorkIntervalInstance>,
}

struct WorkIntervalState {
    next_id: u64,
    next_instance_id: u64,
    intervals: HashMap<u64, WorkIntervalEntry>,
    joined: HashMap<u64, u64>, // thread_key -> interval_id
}

impl Default for WorkIntervalState {
    fn default() -> Self {
        Self {
            next_id: 1,
            next_instance_id: 1,
            intervals: HashMap::new(),
            joined: HashMap::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[allow(dead_code)]
struct WorkqDispatchConfig {
    version: u32,
    flags: u32,
    raw: [u8; 24],
    len: usize,
}

#[derive(Default)]
#[allow(dead_code)]
struct WorkqState {
    event_manager_priority: u32,
    dispatch_config: Option<WorkqDispatchConfig>,
    active_workers: u32,
    return_count: u64,
}

#[derive(Clone, Copy, Default)]
struct ItimerSlot {
    interval_us: u64,
    deadline_ns: u64,
}

#[derive(Clone, Copy)]
#[allow(dead_code)]
struct CancelState {
    enabled: bool,
    async_mode: bool,
    pending: bool,
}

impl Default for CancelState {
    fn default() -> Self {
        Self {
            enabled: true,
            async_mode: false,
            pending: false,
        }
    }
}

#[derive(Default)]
struct EventlinkEntry {
    signal_count: u64,
}

#[derive(Default)]
struct GroupState {
    groups: Option<Vec<u32>>,
    sgroups: Vec<u8>,
    wgroups: Vec<u8>,
}

struct NtpState {
    adj_sec: i64,
    adj_usec: i32,
    offset: i64,
    freq: i64,
    maxerror: i64,
    esterror: i64,
    status: i32,
    constant: i64,
    tai: i64,
}

impl Default for NtpState {
    fn default() -> Self {
        Self {
            adj_sec: 0,
            adj_usec: 0,
            offset: 0,
            freq: 0,
            maxerror: 500_000,
            esterror: 16_000,
            status: 0,
            constant: 2,
            tai: 37,
        }
    }
}

#[derive(Clone, Copy)]
struct IpcPerm {
    uid: u32,
    gid: u32,
    cuid: u32,
    cgid: u32,
    mode: u16,
    seq: u16,
    key: i32,
}

impl IpcPerm {
    fn from_process(process: &Process, key: i32, mode: u16, seq: u16) -> Self {
        let cred = vpm_proc::cred_of(process);
        Self {
            uid: cred.euid,
            gid: cred.egid,
            cuid: cred.euid,
            cgid: cred.egid,
            mode: mode & 0o777,
            seq,
            key,
        }
    }

    fn encode(&self) -> [u8; 24] {
        let mut out = [0u8; 24];
        out[0..4].copy_from_slice(&self.uid.to_le_bytes());
        out[4..8].copy_from_slice(&self.gid.to_le_bytes());
        out[8..12].copy_from_slice(&self.cuid.to_le_bytes());
        out[12..16].copy_from_slice(&self.cgid.to_le_bytes());
        out[16..18].copy_from_slice(&self.mode.to_le_bytes());
        out[18..20].copy_from_slice(&self.seq.to_le_bytes());
        out[20..24].copy_from_slice(&self.key.to_le_bytes());
        out
    }

    fn apply_ipc_set(&mut self, bytes: &[u8]) {
        self.uid = read_le_u32(bytes, 0);
        self.gid = read_le_u32(bytes, 4);
        self.mode = read_le_u16(bytes, 16) & 0o777;
    }
}

struct ShmSegment {
    id: i32,
    key: i32,
    perm: IpcPerm,
    size: usize,
    lpid: u32,
    cpid: u32,
    nattch: u16,
    atime: i64,
    dtime: i64,
    ctime: i64,
    marked_rmid: bool,
    backing: Option<Box<[u8]>>,
}

struct ShmAttachment {
    shmid: i32,
    size: u64,
    via_vm_map: bool,
}

struct SysvShmTable {
    next_id: i32,
    segments: HashMap<i32, ShmSegment>,
    attachments: HashMap<u64, ShmAttachment>,
}

impl Default for SysvShmTable {
    fn default() -> Self {
        Self {
            next_id: 1,
            segments: HashMap::new(),
            attachments: HashMap::new(),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct SemEntry {
    val: u16,
    pid: u32,
    ncnt: u16,
    zcnt: u16,
}

struct SemSet {
    id: i32,
    key: i32,
    perm: IpcPerm,
    sems: Vec<SemEntry>,
    otime: i64,
    ctime: i64,
    undo_adj: HashMap<(u32, usize), i32>,
}

struct SysvSemTable {
    next_id: i32,
    sets: HashMap<i32, SemSet>,
}

impl Default for SysvSemTable {
    fn default() -> Self {
        Self {
            next_id: 1,
            sets: HashMap::new(),
        }
    }
}

struct MsgQueue {
    id: i32,
    key: i32,
    perm: IpcPerm,
    qbytes: usize,
    cbytes: usize,
    lspid: u32,
    lrpid: u32,
    stime: i64,
    rtime: i64,
    ctime: i64,
    messages: VecDeque<(i64, Vec<u8>)>,
}

struct SysvMsgTable {
    next_id: i32,
    queues: HashMap<i32, MsgQueue>,
}

impl Default for SysvMsgTable {
    fn default() -> Self {
        Self {
            next_id: 1,
            queues: HashMap::new(),
        }
    }
}

#[derive(Clone, Copy)]
struct AioCompletion {
    fd: i32,
    errno: u32,
    bytes: usize,
}

/// Thread-safe per-process state for extended Darwin/POSIX syscalls.
pub(crate) struct State {
    bsdthread: Mutex<BsdthreadState>,
    work_intervals: Mutex<WorkIntervalState>,
    workq: Mutex<WorkqState>,
    itimers: Mutex<[ItimerSlot; 3]>,
    cancels: Mutex<HashMap<u64, CancelState>>,
    eventlinks: Mutex<HashMap<u32, Arc<(Mutex<EventlinkEntry>, Condvar)>>>,
    groups: Mutex<GroupState>,
    priorities: Mutex<HashMap<(i32, u64), i32>>,
    ntp: Mutex<NtpState>,
    sysv_shm: Mutex<SysvShmTable>,
    sysv_sem: Mutex<SysvSemTable>,
    sysv_sem_cv: Condvar,
    sysv_msg: Mutex<SysvMsgTable>,
    sysv_msg_cv: Condvar,
    aio: Mutex<HashMap<u64, AioCompletion>>,
}

impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}

impl State {
    pub(crate) fn new() -> Self {
        Self {
            bsdthread: Mutex::new(BsdthreadState::default()),
            work_intervals: Mutex::new(WorkIntervalState::default()),
            workq: Mutex::new(WorkqState::default()),
            itimers: Mutex::new([ItimerSlot::default(); 3]),
            cancels: Mutex::new(HashMap::new()),
            eventlinks: Mutex::new(HashMap::new()),
            groups: Mutex::new(GroupState::default()),
            priorities: Mutex::new(HashMap::new()),
            ntp: Mutex::new(NtpState::default()),
            sysv_shm: Mutex::new(SysvShmTable::default()),
            sysv_sem: Mutex::new(SysvSemTable::default()),
            sysv_sem_cv: Condvar::new(),
            sysv_msg: Mutex::new(SysvMsgTable::default()),
            sysv_msg_cv: Condvar::new(),
            aio: Mutex::new(HashMap::new()),
        }
    }

    #[cfg(test)]
    fn work_interval_snapshot(&self, id: u64) -> Option<(u32, u32, String, u64, u32)> {
        let guard = self
            .work_intervals
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.intervals.get(&id).map(|e| {
            (
                e.port,
                e.create_flags,
                e.name.clone(),
                e.workload_id,
                e.workload_flags,
            )
        })
    }

    #[allow(dead_code)]
    pub(crate) fn work_interval_lookup_by_id(&self, id: u64) -> Option<(u64, u32, u32)> {
        if id == 0 {
            return None;
        }
        let guard = self
            .work_intervals
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard
            .intervals
            .get(&id)
            .map(|e| (e.id, e.port, e.create_flags))
    }

    #[allow(dead_code)]
    pub(crate) fn apply_sysv_sem_undo_for_pid(&self, pid: u32) {
        let mut table = self.sysv_sem.lock().unwrap_or_else(|e| e.into_inner());
        let mut changed = false;
        for set in table.sets.values_mut() {
            let keys: Vec<(u32, usize)> = set
                .undo_adj
                .keys()
                .copied()
                .filter(|&(p, _)| p == pid)
                .collect();
            for key in keys {
                if let Some(adj) = set.undo_adj.remove(&key) {
                    if let Some(sem) = set.sems.get_mut(key.1) {
                        let next = (i32::from(sem.val) + adj).clamp(0, SEMVMX);
                        sem.val = next as u16;
                        changed = true;
                    }
                }
            }
        }
        if changed {
            self.sysv_sem_cv.notify_all();
        }
    }
}

// ============================================================================
// 1. __bsdthread_ctl (478) — all 13 BsdthreadCtlOp operations
// ============================================================================

pub(crate) fn bsdthread_ctl(
    process: &Process,
    state: &State,
    frame: &TrapFrame,
) -> Option<Result<u64, u32>> {
    let op = BsdthreadCtlOp::from_raw(frame.arguments[0])?;
    let a = frame.arguments;
    let res = match op {
        BsdthreadCtlOp::SetQos => {
            let key = resolve_thread_key(process, a[1]);
            let qos = if a[2] == 0 {
                0
            } else if process.copy_in.is_some() {
                let mut buf = [0u8; 8];
                match copy_in_bytes(process, a[2], &mut buf) {
                    Ok(()) => u64::from_le_bytes(buf),
                    Err(e) => return Some(Err(e)),
                }
            } else {
                a[2]
            };
            let mut guard = state.bsdthread.lock().unwrap_or_else(|e| e.into_inner());
            guard.threads.entry(key).or_default().qos = qos;
            Ok(0)
        }
        BsdthreadCtlOp::GetQos => {
            let key = resolve_thread_key(process, a[1]);
            let eff = {
                let guard = state.bsdthread.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .threads
                    .get(&key)
                    .map_or(0, ThreadQosState::effective_qos)
            };
            if a[2] != 0 && process.copy_out.is_some() {
                if let Err(e) = copy_out_bytes(process, a[2], &eff.to_le_bytes()) {
                    return Some(Err(e));
                }
            }
            Ok(eff)
        }
        BsdthreadCtlOp::QosOverrideStart => {
            let key = resolve_thread_key(process, a[1]);
            let priority = a[2];
            let resource = a[3];
            let mut guard = state.bsdthread.lock().unwrap_or_else(|e| e.into_inner());
            if priority != 0 || resource != 0 {
                guard
                    .threads
                    .entry(key)
                    .or_default()
                    .overrides
                    .push((resource, priority));
            }
            Ok(0)
        }
        BsdthreadCtlOp::QosOverrideEnd => {
            if a[3] != 0 {
                return Some(Err(Errno::Einval.code()));
            }
            let key = resolve_thread_key(process, a[1]);
            let resource = a[2];
            let mut guard = state.bsdthread.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(entry) = guard.threads.get_mut(&key) {
                if let Some(pos) = entry
                    .overrides
                    .iter()
                    .rposition(|&(res, _)| res == resource)
                {
                    entry.overrides.remove(pos);
                } else if resource == 0 {
                    entry.overrides.pop();
                }
            }
            Ok(0)
        }
        BsdthreadCtlOp::SetSelf => {
            let key = current_thread_key(process);
            let mut guard = state.bsdthread.lock().unwrap_or_else(|e| e.into_inner());
            let entry = guard.threads.entry(key).or_default();
            entry.qos = a[1];
            entry.voucher = a[2] as u32;
            entry.set_self_flags = a[3];
            Ok(0)
        }
        BsdthreadCtlOp::QosOverrideReset => {
            let key = current_thread_key(process);
            let mut guard = state.bsdthread.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(entry) = guard.threads.get_mut(&key) {
                entry.dispatch_override = 0;
                entry.overrides.clear();
            }
            Ok(0)
        }
        BsdthreadCtlOp::QosOverrideDispatch => {
            let key = resolve_thread_key(process, a[1]);
            let priority = a[2];
            let mut guard = state.bsdthread.lock().unwrap_or_else(|e| e.into_inner());
            let entry = guard.threads.entry(key).or_default();
            entry.dispatch_override = entry.dispatch_override.max(priority);
            Ok(0)
        }
        BsdthreadCtlOp::QosDispatchAsynchronousOverrideAdd => {
            let key = resolve_thread_key(process, a[1]);
            let priority = a[2];
            let resource = a[3];
            let mut guard = state.bsdthread.lock().unwrap_or_else(|e| e.into_inner());
            let entry = guard.threads.entry(key).or_default();
            let slot = entry.async_overrides.entry(resource).or_insert(0);
            *slot = (*slot).max(priority);
            Ok(0)
        }
        BsdthreadCtlOp::QosDispatchAsynchronousOverrideReset => {
            let reset_all = a[1] != 0;
            let resource = a[2];
            let key = current_thread_key(process);
            let mut guard = state.bsdthread.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(entry) = guard.threads.get_mut(&key) {
                if reset_all {
                    entry.async_overrides.clear();
                } else {
                    entry.async_overrides.remove(&resource);
                }
            }
            Ok(0)
        }
        BsdthreadCtlOp::QosMaxParallelism => {
            let qos = a[1] as u32;
            let flags = a[2];
            let invalid = a[3] != 0
                || flags & !QOS_MAX_PARALLELISM_FLAGS_MASK != 0
                || (flags & QOS_PARALLELISM_REALTIME != 0 && qos != 0)
                || (flags & QOS_PARALLELISM_REALTIME == 0 && (qos == 0 || qos >= QOS_CLASS_MAX));
            if invalid {
                Err(Errno::Einval.code())
            } else {
                Ok(host_parallelism())
            }
        }
        BsdthreadCtlOp::WorkqAllowKill => {
            if a[2] != 0 || a[3] != 0 {
                Err(Errno::Einval.code())
            } else {
                let key = current_thread_key(process);
                let mut guard = state.bsdthread.lock().unwrap_or_else(|e| e.into_inner());
                guard.threads.entry(key).or_default().workq_allow_kill = a[1] != 0;
                Ok(0)
            }
        }
        BsdthreadCtlOp::DispatchApplyAttr => {
            let key = current_thread_key(process);
            let mut guard = state.bsdthread.lock().unwrap_or_else(|e| e.into_inner());
            guard.threads.entry(key).or_default().dispatch_apply_attr = a[1];
            Ok(0)
        }
        BsdthreadCtlOp::WorkqAllowSigmask => {
            let mut guard = state.bsdthread.lock().unwrap_or_else(|e| e.into_inner());
            guard.workq_allow_sigmask = a[1];
            Ok(0)
        }
    };
    Some(res)
}

// ============================================================================
// 2. __work_interval_ctl (499) — all 11 WorkIntervalOp operations
// ============================================================================

pub(crate) fn work_interval_ctl(
    process: &Process,
    state: &State,
    frame: &TrapFrame,
) -> Result<u64, u32> {
    let Some(op) = WorkIntervalOp::from_raw(frame.arguments[0]) else {
        return Err(Errno::Einval.code());
    };
    let id_or_port = frame.arguments[1];
    let arg = frame.arguments[2];
    let len = frame.arguments[3];

    match op {
        WorkIntervalOp::Create => {
            if arg == 0 || len < 8 {
                return Err(Errno::Einval.code());
            }
            let id = {
                let mut guard = state
                    .work_intervals
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let id = guard.next_id;
                guard.next_id = guard.next_id.wrapping_add(1).max(1);
                guard.intervals.insert(
                    id,
                    WorkIntervalEntry {
                        id,
                        port: 0,
                        create_flags: 0,
                        name: String::new(),
                        workload_id: 0,
                        workload_flags: 0,
                        last_notify: None,
                        instances: HashMap::new(),
                    },
                );
                id
            };
            if let Err(e) = copy_out_bytes(process, arg, &id.to_le_bytes()) {
                let mut guard = state
                    .work_intervals
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                guard.intervals.remove(&id);
                return Err(e);
            }
            Ok(0)
        }
        WorkIntervalOp::Create2 => {
            if arg == 0 || len < 16 {
                return Err(Errno::Einval.code());
            }
            let mut params = [0u8; 16];
            copy_in_bytes(process, arg, &mut params)?;
            let create_flags = read_le_u32(&params, 12);
            let joinable = (create_flags & WORK_INTERVAL_FLAG_JOINABLE) != 0;
            let port = if joinable {
                let Some(p) = process.ports.construct_send() else {
                    return Err(Errno::Enomem.code());
                };
                p
            } else {
                0
            };
            let id = {
                let mut guard = state
                    .work_intervals
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let id = guard.next_id;
                guard.next_id = guard.next_id.wrapping_add(1).max(1);
                guard.intervals.insert(
                    id,
                    WorkIntervalEntry {
                        id,
                        port,
                        create_flags,
                        name: String::new(),
                        workload_id: 0,
                        workload_flags: 0,
                        last_notify: None,
                        instances: HashMap::new(),
                    },
                );
                id
            };
            params[0..8].copy_from_slice(&id.to_le_bytes());
            params[8..12].copy_from_slice(&port.to_le_bytes());
            params[12..16].copy_from_slice(&create_flags.to_le_bytes());
            if let Err(e) = copy_out_bytes(process, arg, &params) {
                let mut guard = state
                    .work_intervals
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                guard.intervals.remove(&id);
                return Err(e);
            }
            Ok(0)
        }
        WorkIntervalOp::Destroy => {
            let mut guard = state
                .work_intervals
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            guard.intervals.remove(&id_or_port);
            guard.joined.retain(|_, &mut v| v != id_or_port);
            Ok(0)
        }
        WorkIntervalOp::Notify => {
            if arg != 0 && len >= 40 {
                let mut buf = [0u8; 40];
                copy_in_bytes(process, arg, &mut buf)?;
                let notify = WorkIntervalNotify {
                    start: read_le_u64(&buf, 0),
                    finish: read_le_u64(&buf, 8),
                    deadline: read_le_u64(&buf, 16),
                    next_start: read_le_u64(&buf, 24),
                    notify_flags: read_le_u32(&buf, 32),
                    create_flags: read_le_u32(&buf, 36),
                };
                let mut guard = state
                    .work_intervals
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if let Some(entry) = guard.intervals.get_mut(&id_or_port) {
                    entry.last_notify = Some(notify);
                }
            }
            Ok(0)
        }
        WorkIntervalOp::Join => {
            let thread_key = current_thread_key(process);
            let mut guard = state
                .work_intervals
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let target_port = if arg != 0 { arg as u32 } else { 0 };
            if id_or_port == 0 && target_port == 0 {
                guard.joined.remove(&thread_key);
            } else if target_port != 0 {
                let resolved = guard
                    .intervals
                    .values()
                    .find(|e| e.port == target_port)
                    .map(|e| e.id)
                    .unwrap_or(u64::from(target_port));
                guard.joined.insert(thread_key, resolved);
            } else {
                guard.joined.insert(thread_key, id_or_port);
            }
            Ok(0)
        }
        WorkIntervalOp::GetFlags | WorkIntervalOp::GetFlagsFromPort => {
            if arg == 0 || len < 4 {
                return Err(Errno::Einval.code());
            }
            let (id, port, flags) = {
                let guard = state
                    .work_intervals
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if op == WorkIntervalOp::GetFlagsFromPort {
                    let target_port = id_or_port as u32;
                    guard
                        .intervals
                        .values()
                        .find(|e| e.port == target_port && target_port != 0)
                        .map(|e| (e.id, e.port, e.create_flags))
                        .unwrap_or((0, target_port, 0))
                } else {
                    guard
                        .intervals
                        .get(&id_or_port)
                        .map(|e| (e.id, e.port, e.create_flags))
                        .unwrap_or((id_or_port, 0, 0))
                }
            };
            if len >= 16 {
                let mut params = [0u8; 16];
                params[0..8].copy_from_slice(&id.to_le_bytes());
                params[8..12].copy_from_slice(&port.to_le_bytes());
                params[12..16].copy_from_slice(&flags.to_le_bytes());
                copy_out_bytes(process, arg, &params)?;
            } else {
                copy_out_bytes(process, arg, &flags.to_le_bytes())?;
            }
            Ok(0)
        }
        WorkIntervalOp::InstanceCreate => {
            let inst_id = {
                let mut guard = state
                    .work_intervals
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let inst_id = guard.next_instance_id;
                guard.next_instance_id = guard.next_instance_id.wrapping_add(1).max(1);
                if let Some(entry) = guard.intervals.get_mut(&id_or_port) {
                    entry.instances.insert(
                        inst_id,
                        WorkIntervalInstance {
                            id: inst_id,
                            ..Default::default()
                        },
                    );
                }
                inst_id
            };
            if arg != 0 && len >= 8 {
                copy_out_bytes(process, arg, &inst_id.to_le_bytes())?;
            }
            Ok(0)
        }
        WorkIntervalOp::InstanceUpdate => {
            if arg != 0 && len >= 8 {
                let copy_len = (len as usize).min(40);
                let mut buf = [0u8; 40];
                copy_in_bytes(process, arg, &mut buf[..copy_len])?;
                let inst_id = read_le_u64(&buf, 0);
                let mut guard = state
                    .work_intervals
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if let Some(entry) = guard.intervals.get_mut(&id_or_port) {
                    let inst =
                        entry
                            .instances
                            .entry(inst_id)
                            .or_insert_with(|| WorkIntervalInstance {
                                id: inst_id,
                                ..Default::default()
                            });
                    if copy_len >= 16 {
                        inst.start = read_le_u64(&buf, 8);
                    }
                    if copy_len >= 24 {
                        inst.finish = read_le_u64(&buf, 16);
                    }
                    if copy_len >= 32 {
                        inst.deadline = read_le_u64(&buf, 24);
                    }
                    if copy_len >= 36 {
                        inst.flags = read_le_u32(&buf, 32);
                    }
                    if copy_len >= 40 {
                        inst.complexity = u64::from(read_le_u32(&buf, 36));
                    }
                }
            }
            Ok(0)
        }
        WorkIntervalOp::SetName => {
            if arg != 0 && len > 0 {
                let copy_len = (len as usize).min(32);
                let mut buf = [0u8; 32];
                copy_in_bytes(process, arg, &mut buf[..copy_len])?;
                let nul = buf[..copy_len]
                    .iter()
                    .position(|&b| b == 0)
                    .unwrap_or(copy_len);
                let name = String::from_utf8_lossy(&buf[..nul]).into_owned();
                let mut guard = state
                    .work_intervals
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if let Some(entry) = guard.intervals.get_mut(&id_or_port) {
                    entry.name = name;
                }
            }
            Ok(0)
        }
        WorkIntervalOp::SetWorkloadId => {
            if arg != 0 && len >= 8 {
                let copy_len = (len as usize).min(16);
                let mut buf = [0u8; 16];
                copy_in_bytes(process, arg, &mut buf[..copy_len])?;
                let workload_id = read_le_u64(&buf, 0);
                let workload_flags = if copy_len >= 12 {
                    read_le_u32(&buf, 8)
                } else {
                    0
                };
                let mut guard = state
                    .work_intervals
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if let Some(entry) = guard.intervals.get_mut(&id_or_port) {
                    entry.workload_id = workload_id;
                    entry.workload_flags = workload_flags;
                }
            }
            Ok(0)
        }
    }
}

// ============================================================================
// 3. workq_kernreturn (368) — all 9 WorkqOp operations
// ============================================================================

pub(crate) fn workq_kernreturn(
    process: &Process,
    state: &State,
    frame: &TrapFrame,
) -> Result<u64, u32> {
    let Some(op) = WorkqOp::from_raw(frame.arguments[0]) else {
        return Err(Errno::Enotsup.code());
    };
    match op {
        WorkqOp::ThreadReturn | WorkqOp::ThreadKeventReturn | WorkqOp::ThreadWorkloopReturn => {
            let mut guard = state.workq.lock().unwrap_or_else(|e| e.into_inner());
            guard.return_count = guard.return_count.saturating_add(1);
            guard.active_workers = guard.active_workers.saturating_sub(1);
            Ok(0)
        }
        WorkqOp::QueueNewSpiSupp => Ok(0),
        WorkqOp::QueueReqThreads | WorkqOp::QueueReqThreads2 => {
            if process.wait_leave.is_some() && process.wait_enter.is_some() {
                let count = frame.arguments[2] as u32;
                let prio = frame.arguments[3] as u32;
                process.root_threads.request(count, prio)?;
                let mut guard = state.workq.lock().unwrap_or_else(|e| e.into_inner());
                guard.active_workers = guard.active_workers.saturating_add(count);
                Ok(0)
            } else {
                Err(Errno::Enotsup.code())
            }
        }
        WorkqOp::SetEventManagerPriority => {
            let prio = if frame.arguments[2] != 0 {
                frame.arguments[2] as u32
            } else {
                frame.arguments[3] as u32
            };
            let mut guard = state.workq.lock().unwrap_or_else(|e| e.into_inner());
            guard.event_manager_priority = guard.event_manager_priority.max(prio);
            Ok(0)
        }
        WorkqOp::ShouldNarrow => {
            let guard = state.workq.lock().unwrap_or_else(|e| e.into_inner());
            let max_par = host_parallelism().min(u64::from(u32::MAX)) as u32;
            Ok(u64::from(guard.active_workers > max_par))
        }
        WorkqOp::SetupDispatch => {
            if process.copy_in.is_none() {
                return Err(Errno::Efault.code());
            }
            let size = frame.arguments[2].min(24) as usize;
            if size == 0 {
                return Err(Errno::Einval.code());
            }
            let mut config = [0u8; 24];
            copy_in_bytes(process, frame.arguments[1], &mut config[..size])?;
            let version = read_le_u32(&config, 0);
            let flags = read_le_u32(&config, 4);
            if version < 1 || flags != 0 {
                return Err(Errno::Enotsup.code());
            }
            let mut guard = state.workq.lock().unwrap_or_else(|e| e.into_inner());
            guard.dispatch_config = Some(WorkqDispatchConfig {
                version,
                flags,
                raw: config,
                len: size,
            });
            Ok(0)
        }
    }
}

// ============================================================================
// 4. Interval timers: setitimer (83) & getitimer (86)
// ============================================================================

fn encode_itimerval(interval_us: u64, remaining_us: u64) -> [u8; 32] {
    let mut buf = [0u8; 32];
    let int_sec = (interval_us / 1_000_000) as i64;
    let int_usec = (interval_us % 1_000_000) as i32;
    let val_sec = (remaining_us / 1_000_000) as i64;
    let val_usec = (remaining_us % 1_000_000) as i32;
    buf[0..8].copy_from_slice(&int_sec.to_le_bytes());
    buf[8..12].copy_from_slice(&int_usec.to_le_bytes());
    buf[16..24].copy_from_slice(&val_sec.to_le_bytes());
    buf[24..28].copy_from_slice(&val_usec.to_le_bytes());
    buf
}

fn decode_itimerval(buf: &[u8; 32]) -> Result<(u64, u64), u32> {
    let int_sec = read_le_i64(buf, 0);
    let int_usec = read_le_i32(buf, 8);
    let val_sec = read_le_i64(buf, 16);
    let val_usec = read_le_i32(buf, 24);
    if int_sec < 0
        || !(0..1_000_000).contains(&int_usec)
        || val_sec < 0
        || !(0..1_000_000).contains(&val_usec)
    {
        return Err(Errno::Einval.code());
    }
    let interval_us = (int_sec as u64)
        .saturating_mul(1_000_000)
        .saturating_add(int_usec as u64);
    let value_us = (val_sec as u64)
        .saturating_mul(1_000_000)
        .saturating_add(val_usec as u64);
    Ok((interval_us, value_us))
}

fn compute_remaining_us(slot: &mut ItimerSlot, now_ns: u64) -> (u64, u64) {
    if slot.deadline_ns == 0 {
        return (slot.interval_us, 0);
    }
    if now_ns < slot.deadline_ns {
        let rem_ns = slot.deadline_ns - now_ns;
        return (slot.interval_us, rem_ns.div_ceil(1_000));
    }
    if slot.interval_us > 0 {
        let interval_ns = slot.interval_us.saturating_mul(1_000).max(1);
        let elapsed = now_ns - slot.deadline_ns;
        let rem_ns = interval_ns - (elapsed % interval_ns);
        slot.deadline_ns = now_ns.saturating_add(rem_ns);
        (slot.interval_us, rem_ns.div_ceil(1_000))
    } else {
        slot.deadline_ns = 0;
        (0, 0)
    }
}

pub(crate) fn setitimer(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let which = frame.arguments[0];
    if which > 2 {
        return Err(Errno::Einval.code());
    }
    let itv_ptr = frame.arguments[1];
    let oitv_ptr = frame.arguments[2];

    let new_timer = if itv_ptr != 0 {
        let mut raw = [0u8; 32];
        copy_in_bytes(process, itv_ptr, &mut raw)?;
        Some(decode_itimerval(&raw)?)
    } else {
        None
    };

    let now_ns = read_clock_ns(process, ClockKind::Monotonic);
    let old_bytes = {
        let mut slots = state.itimers.lock().unwrap_or_else(|e| e.into_inner());
        let slot = &mut slots[which as usize];
        let (old_int_us, old_rem_us) = compute_remaining_us(slot, now_ns);
        let old = encode_itimerval(old_int_us, old_rem_us);
        if let Some((interval_us, value_us)) = new_timer {
            if value_us == 0 {
                slot.interval_us = 0;
                slot.deadline_ns = 0;
            } else {
                slot.interval_us = interval_us;
                slot.deadline_ns = now_ns.saturating_add(value_us.saturating_mul(1_000));
            }
        }
        old
    };

    if oitv_ptr != 0 {
        copy_out_bytes(process, oitv_ptr, &old_bytes)?;
    }
    Ok(0)
}

pub(crate) fn getitimer(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let which = frame.arguments[0];
    let itv_ptr = frame.arguments[1];
    if which > 2 {
        return Err(Errno::Einval.code());
    }
    let now_ns = read_clock_ns(process, ClockKind::Monotonic);
    let bytes = {
        let mut slots = state.itimers.lock().unwrap_or_else(|e| e.into_inner());
        let (int_us, rem_us) = compute_remaining_us(&mut slots[which as usize], now_ns);
        encode_itimerval(int_us, rem_us)
    };
    copy_out_bytes(process, itv_ptr, &bytes)?;
    Ok(0)
}

// ============================================================================
// 5. Pthread cancellation: __pthread_markcancel (332) & __pthread_canceled (333)
// ============================================================================

pub(crate) fn pthread_markcancel(
    _process: &Process,
    state: &State,
    frame: &TrapFrame,
) -> Result<u64, u32> {
    let thread_port = frame.arguments[0];
    if thread_port == 0 {
        return Err(Errno::Esrch.code());
    }
    let mut guard = state.cancels.lock().unwrap_or_else(|e| e.into_inner());
    guard.entry(thread_port).or_default().pending = true;
    Ok(0)
}

pub(crate) fn pthread_canceled(
    process: &Process,
    state: &State,
    frame: &TrapFrame,
) -> Result<u64, u32> {
    let action = frame.arguments[0] as i32;
    let key = current_thread_key(process);
    let mut guard = state.cancels.lock().unwrap_or_else(|e| e.into_inner());
    let entry = guard.entry(key).or_default();
    match action {
        0 => {
            if entry.enabled && entry.pending {
                entry.pending = false;
                Err(Errno::Ecanceled.code())
            } else {
                Ok(0)
            }
        }
        1 => {
            entry.enabled = true;
            Ok(0)
        }
        2 => {
            entry.enabled = false;
            Ok(0)
        }
        3 => {
            entry.async_mode = false;
            Ok(0)
        }
        4 => {
            entry.async_mode = true;
            Ok(0)
        }
        _ => Err(Errno::Einval.code()),
    }
}

// ============================================================================
// 6. Mach Eventlink (496, 497, 498)
// ============================================================================

const EVENTLINK_SIGNAL_COUNT_MASK: u64 = 0x00ff_ffff_ffff_ffff;
const EVENTLINK_SIGNAL_ERROR_SHIFT: u32 = 56;
const MELSW_OPTION_NO_WAIT: u32 = 0x1;

fn encode_eventlink_retval(count: u64, kr: KernReturn) -> u64 {
    (count & EVENTLINK_SIGNAL_COUNT_MASK)
        | ((u64::from(kr.code()) & 0xff) << EVENTLINK_SIGNAL_ERROR_SHIFT)
}

fn eventlink_for_port(state: &State, port: u32) -> Arc<(Mutex<EventlinkEntry>, Condvar)> {
    let mut map = state.eventlinks.lock().unwrap_or_else(|e| e.into_inner());
    Arc::clone(
        map.entry(port)
            .or_insert_with(|| Arc::new((Mutex::new(EventlinkEntry::default()), Condvar::new()))),
    )
}

fn eventlink_do_wait(
    process: &Process,
    pair: &Arc<(Mutex<EventlinkEntry>, Condvar)>,
    wait_count: u64,
    deadline: u64,
    option: u32,
) -> u64 {
    let (lock, cv) = &**pair;
    let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    if guard.signal_count > wait_count {
        return encode_eventlink_retval(guard.signal_count, KernReturn::Success);
    }
    if (option & MELSW_OPTION_NO_WAIT) != 0 {
        return encode_eventlink_retval(guard.signal_count, KernReturn::OperationTimedOut);
    }
    drop(guard);

    let hooks = process.wait_leave.zip(process.wait_enter);
    if let Some((leave, _)) = hooks {
        unsafe { leave() };
    }

    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let ret = loop {
        if guard.signal_count > wait_count {
            break encode_eventlink_retval(guard.signal_count, KernReturn::Success);
        }
        if process.stopping.load(Ordering::Acquire) {
            break encode_eventlink_retval(guard.signal_count, KernReturn::Aborted);
        }
        let slice = if deadline != 0 {
            let now_ns = read_clock_ns(process, ClockKind::Monotonic);
            if now_ns >= deadline {
                break encode_eventlink_retval(guard.signal_count, KernReturn::OperationTimedOut);
            }
            Duration::from_nanos(deadline - now_ns).min(Duration::from_millis(50))
        } else {
            Duration::from_millis(50)
        };
        guard = cv
            .wait_timeout(guard, slice)
            .unwrap_or_else(|e| e.into_inner())
            .0;
    };
    drop(guard);

    if let Some((_, enter)) = hooks {
        unsafe { enter() };
    }
    ret
}

pub(crate) fn mach_eventlink_signal(
    _process: &Process,
    state: &State,
    frame: &TrapFrame,
) -> Result<u64, u32> {
    let port = frame.arguments[0] as u32;
    let signal_count = frame.arguments[1];
    if port == 0 {
        return Ok(encode_eventlink_retval(0, KernReturn::InvalidName));
    }
    let pair = eventlink_for_port(state, port);
    let (lock, cv) = &*pair;
    let new_count = {
        let mut entry = lock.lock().unwrap_or_else(|e| e.into_inner());
        entry.signal_count = if signal_count > entry.signal_count {
            signal_count
        } else {
            entry.signal_count.saturating_add(1)
        };
        let c = entry.signal_count;
        cv.notify_all();
        c
    };
    Ok(encode_eventlink_retval(new_count, KernReturn::Success))
}

pub(crate) fn mach_eventlink_wait_until(
    process: &Process,
    state: &State,
    frame: &TrapFrame,
) -> Result<u64, u32> {
    let port = frame.arguments[0] as u32;
    let wait_count = frame.arguments[1];
    let deadline = frame.arguments[2];
    let _clock_id = frame.arguments[3] as u32;
    let option = frame.arguments[4] as u32;
    if port == 0 {
        return Ok(encode_eventlink_retval(0, KernReturn::InvalidName));
    }
    let pair = eventlink_for_port(state, port);
    Ok(eventlink_do_wait(
        process, &pair, wait_count, deadline, option,
    ))
}

pub(crate) fn mach_eventlink_signal_wait_until(
    process: &Process,
    state: &State,
    frame: &TrapFrame,
) -> Result<u64, u32> {
    let port = frame.arguments[0] as u32;
    let wait_count = frame.arguments[1];
    let signal_count = frame.arguments[2];
    let deadline = frame.arguments[3];
    let _clock_id = frame.arguments[4] as u32;
    let option = frame.arguments[5] as u32;
    if port == 0 {
        return Ok(encode_eventlink_retval(0, KernReturn::InvalidName));
    }
    let pair = eventlink_for_port(state, port);
    {
        let (lock, cv) = &*pair;
        let mut entry = lock.lock().unwrap_or_else(|e| e.into_inner());
        entry.signal_count = if signal_count > entry.signal_count {
            signal_count
        } else {
            entry.signal_count.saturating_add(1)
        };
        cv.notify_all();
    }
    Ok(eventlink_do_wait(
        process, &pair, wait_count, deadline, option,
    ))
}

// ============================================================================
// 7. Supplementary Groups & Priority
// ============================================================================

const MAX_GROUPS: usize = 64;
const MAX_GUID_GROUPS_BYTES: usize = 256;

pub(crate) fn getgroups(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let ngroups = frame.arguments[0] as i32;
    let out_ptr = frame.arguments[1];
    if ngroups < 0 {
        return Err(Errno::Einval.code());
    }
    let list = {
        let mut guard = state.groups.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .groups
            .get_or_insert_with(|| vec![vpm_proc::cred_of(process).egid])
            .clone()
    };
    if ngroups == 0 {
        return Ok(list.len() as u64);
    }
    if (ngroups as usize) < list.len() {
        return Err(Errno::Einval.code());
    }
    if !list.is_empty() && (process.copy_out.is_some() || out_ptr == 0) {
        let mut bytes = Vec::with_capacity(list.len() * 4);
        for g in &list {
            bytes.extend_from_slice(&g.to_le_bytes());
        }
        copy_out_bytes(process, out_ptr, &bytes)?;
    }
    Ok(list.len() as u64)
}

pub(crate) fn setgroups(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let ngroups = frame.arguments[0] as i32;
    let in_ptr = frame.arguments[1];
    if ngroups < 0 || (ngroups as usize) > MAX_GROUPS {
        return Err(Errno::Einval.code());
    }
    let count = ngroups as usize;
    let mut next = Vec::with_capacity(count);
    if count > 0 {
        let mut raw = vec![0u8; count * 4];
        copy_in_bytes(process, in_ptr, &mut raw)?;
        for chunk in raw.chunks_exact(4) {
            next.push(read_le_u32(chunk, 0));
        }
    }
    let mut guard = state.groups.lock().unwrap_or_else(|e| e.into_inner());
    guard.groups = Some(next);
    Ok(0)
}

fn set_guid_groups(
    process: &Process,
    state: &State,
    frame: &TrapFrame,
    is_wgroups: bool,
) -> Result<u64, u32> {
    let setlen = frame.arguments[0] as i32;
    let in_ptr = frame.arguments[1];
    if setlen < 0 || (setlen as usize) > MAX_GUID_GROUPS_BYTES {
        return Err(Errno::Einval.code());
    }
    let len = setlen as usize;
    let mut data = vec![0u8; len];
    if len > 0 {
        copy_in_bytes(process, in_ptr, &mut data)?;
    }
    let mut guard = state.groups.lock().unwrap_or_else(|e| e.into_inner());
    if is_wgroups {
        guard.wgroups = data;
    } else {
        guard.sgroups = data;
    }
    Ok(0)
}

fn get_guid_groups(
    process: &Process,
    state: &State,
    frame: &TrapFrame,
    is_wgroups: bool,
) -> Result<u64, u32> {
    let setlen_ptr = frame.arguments[0];
    let out_ptr = frame.arguments[1];
    let mut cap_buf = [0u8; 4];
    copy_in_bytes(process, setlen_ptr, &mut cap_buf)?;
    let cap = i32::from_le_bytes(cap_buf);
    if cap < 0 {
        return Err(Errno::Einval.code());
    }
    let stored = {
        let guard = state.groups.lock().unwrap_or_else(|e| e.into_inner());
        if is_wgroups {
            guard.wgroups.clone()
        } else {
            guard.sgroups.clone()
        }
    };
    copy_out_bytes(process, setlen_ptr, &(stored.len() as i32).to_le_bytes())?;
    if out_ptr != 0 {
        if (cap as usize) < stored.len() {
            return Err(Errno::Enomem.code());
        }
        if !stored.is_empty() {
            copy_out_bytes(process, out_ptr, &stored)?;
        }
    }
    Ok(0)
}

pub(crate) fn setsgroups(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    set_guid_groups(process, state, frame, false)
}

pub(crate) fn getsgroups(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    get_guid_groups(process, state, frame, false)
}

pub(crate) fn setwgroups(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    set_guid_groups(process, state, frame, true)
}

pub(crate) fn getwgroups(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    get_guid_groups(process, state, frame, true)
}

fn normalize_priority_target(process: &Process, which: i32, who: u64) -> Result<(i32, u64), u32> {
    let target = match which {
        0 | 1 | 4 | 0x1000 | 0x1001 => {
            if who == 0 {
                u64::from(process.pid)
            } else {
                who
            }
        }
        2 => {
            if who == 0 {
                u64::from(vpm_proc::cred_of(process).euid)
            } else {
                who
            }
        }
        3 => {
            if who == 0 {
                current_thread_key(process)
            } else {
                who
            }
        }
        _ => return Err(Errno::Einval.code()),
    };
    Ok((which, target))
}

pub(crate) fn setpriority(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let which = frame.arguments[0] as i32;
    let who = frame.arguments[1];
    let raw_prio = frame.arguments[2] as i32;
    let key = normalize_priority_target(process, which, who)?;
    let prio = if (0..=2).contains(&which) {
        raw_prio.clamp(-20, 20)
    } else {
        raw_prio
    };
    let mut guard = state.priorities.lock().unwrap_or_else(|e| e.into_inner());
    guard.insert(key, prio);
    drop(guard);
    // Let iOS's own `setpriority` (PRIO_DARWIN_THREAD / PRIO_PROCESS) drive the
    // host Linux thread's nice value (clamped to [2, 19] so HarmonyOS watchdogs
    // at nice 0 are never starved).
    #[cfg(any(target_os = "linux", target_env = "ohos"))]
    {
        let mapped_nice = if which == 3 && who == 0 {
            // PRIO_DARWIN_THREAD: PRIO_DARWIN_BG (0x1000), PRIO_DARWIN_NONUI (0x1001), normal (0)
            match prio {
                0x1000 => Some(15),
                0x1001 => Some(8),
                0 => Some(4),
                _ => None,
            }
        } else if which == 0 && (who == 0 || who as u32 == process.pid) {
            Some(prio.clamp(2, 19))
        } else {
            None
        };
        if let Some(nice) = mapped_nice {
            unsafe extern "C" {
                fn setpriority(which: i32, who: u32, prio: i32) -> i32;
            }
            unsafe {
                let _ = setpriority(0, 0, nice);
            }
        }
    }
    Ok(0)
}

pub(crate) fn getpriority(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let which = frame.arguments[0] as i32;
    let who = frame.arguments[1];
    let key = normalize_priority_target(process, which, who)?;
    let guard = state.priorities.lock().unwrap_or_else(|e| e.into_inner());
    let val = guard.get(&key).copied().unwrap_or(0);
    Ok(i64::from(val) as u64)
}

// ============================================================================
// 8. Clock / NTP / Bridge time (140, 527, 528, 531)
// ============================================================================

const MOD_OFFSET: u32 = 0x0001;
const MOD_FREQUENCY: u32 = 0x0002;
const MOD_MAXERROR: u32 = 0x0004;
const MOD_ESTERROR: u32 = 0x0008;
const MOD_STATUS: u32 = 0x0010;
const MOD_TIMECONST: u32 = 0x0020;
const MOD_TAI: u32 = 0x0080;

pub(crate) fn adjtime(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let delta_ptr = frame.arguments[0];
    let olddelta_ptr = frame.arguments[1];

    let new_delta = if delta_ptr != 0 {
        let mut raw = [0u8; 16];
        copy_in_bytes(process, delta_ptr, &mut raw)?;
        let sec = read_le_i64(&raw, 0);
        let usec = read_le_i32(&raw, 8);
        if !(-999_999..=999_999).contains(&usec) {
            return Err(Errno::Einval.code());
        }
        Some((sec, usec))
    } else {
        None
    };

    let old_bytes = {
        let mut guard = state.ntp.lock().unwrap_or_else(|e| e.into_inner());
        let mut out = [0u8; 16];
        out[0..8].copy_from_slice(&guard.adj_sec.to_le_bytes());
        out[8..12].copy_from_slice(&guard.adj_usec.to_le_bytes());
        if let Some((sec, usec)) = new_delta {
            guard.adj_sec = sec;
            guard.adj_usec = usec;
        }
        out
    };

    if olddelta_ptr != 0 {
        copy_out_bytes(process, olddelta_ptr, &old_bytes)?;
    }
    Ok(0)
}

pub(crate) fn ntp_gettime(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let ntvp = frame.arguments[0];
    let now_ns = read_clock_ns(process, ClockKind::Realtime);
    let sec = (now_ns / 1_000_000_000) as i64;
    let nsec = (now_ns % 1_000_000_000) as i64;
    let (maxerror, esterror, tai) = {
        let guard = state.ntp.lock().unwrap_or_else(|e| e.into_inner());
        (guard.maxerror, guard.esterror, guard.tai)
    };
    let mut buf = [0u8; 48];
    buf[0..8].copy_from_slice(&sec.to_le_bytes());
    buf[8..16].copy_from_slice(&nsec.to_le_bytes());
    buf[16..24].copy_from_slice(&maxerror.to_le_bytes());
    buf[24..32].copy_from_slice(&esterror.to_le_bytes());
    buf[32..40].copy_from_slice(&tai.to_le_bytes());
    buf[40..44].copy_from_slice(&0i32.to_le_bytes()); // TIME_OK
    copy_out_bytes(process, ntvp, &buf)?;
    Ok(0)
}

pub(crate) fn ntp_adjtime(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let txp = frame.arguments[0];
    let mut buf = [0u8; 136];
    copy_in_bytes(process, txp, &mut buf)?;
    let modes = read_le_u32(&buf, 0);

    {
        let mut guard = state.ntp.lock().unwrap_or_else(|e| e.into_inner());
        if (modes & MOD_OFFSET) != 0 {
            guard.offset = read_le_i64(&buf, 8);
        }
        if (modes & MOD_FREQUENCY) != 0 {
            guard.freq = read_le_i64(&buf, 16);
        }
        if (modes & MOD_MAXERROR) != 0 {
            guard.maxerror = read_le_i64(&buf, 24);
        }
        if (modes & MOD_ESTERROR) != 0 {
            guard.esterror = read_le_i64(&buf, 32);
        }
        if (modes & MOD_STATUS) != 0 {
            guard.status = read_le_i32(&buf, 40);
        }
        if (modes & MOD_TIMECONST) != 0 {
            guard.constant = read_le_i64(&buf, 48);
        }
        if (modes & MOD_TAI) != 0 {
            guard.tai = read_le_i64(&buf, 48);
        }
        buf[8..16].copy_from_slice(&guard.offset.to_le_bytes());
        buf[16..24].copy_from_slice(&guard.freq.to_le_bytes());
        buf[24..32].copy_from_slice(&guard.maxerror.to_le_bytes());
        buf[32..40].copy_from_slice(&guard.esterror.to_le_bytes());
        buf[40..44].copy_from_slice(&guard.status.to_le_bytes());
        buf[48..56].copy_from_slice(&guard.constant.to_le_bytes());
        buf[56..64].copy_from_slice(&1i64.to_le_bytes()); // precision: 1 us
        buf[64..72].copy_from_slice(&32_768_000i64.to_le_bytes()); // tolerance: 500 ppm
    }

    copy_out_bytes(process, txp, &buf)?;
    Ok(0)
}

pub(crate) fn mach_bridge_remote_time(
    process: &Process,
    _state: &State,
    frame: &TrapFrame,
) -> Result<u64, u32> {
    if frame.arguments[0] != 0 {
        Ok(frame.arguments[0])
    } else {
        Ok(read_clock_ns(process, ClockKind::Continuous))
    }
}

// ============================================================================
// 9. SysV IPC (Shared Memory, Semaphores, Message Queues)
// ============================================================================

const IPC_PRIVATE: i32 = 0;
const IPC_CREAT: u32 = 0o1000;
const IPC_EXCL: u32 = 0o2000;
const IPC_NOWAIT: u32 = 0o4000;
const IPC_RMID: i32 = 0;
const IPC_SET: i32 = 1;
const IPC_STAT: i32 = 2;

const SHM_RDONLY: u32 = 0o10000;
const SHM_RND: u32 = 0o20000;
const MAX_SHM_SIZE: usize = 256 * 1024 * 1024;
const VM_FLAGS_ANYWHERE: u32 = 1;

const SEM_GETNCNT: i32 = 3;
const SEM_GETPID: i32 = 4;
const SEM_GETVAL: i32 = 5;
const SEM_GETALL: i32 = 6;
const SEM_GETZCNT: i32 = 7;
const SEM_SETVAL: i32 = 8;
const SEM_SETALL: i32 = 9;
const SEM_UNDO: i16 = 0o10000;
const SEMVMX: i32 = 32767;
const MAX_NSEMS: usize = 250;
const MAX_NSOPS: usize = 32;

const MSG_NOERROR: u32 = 0o10000;
const DEFAULT_MSG_QBYTES: usize = 65536;
const MAX_MSG_SIZE: usize = 65536;

fn shift_sysv_frame(frame: &TrapFrame) -> TrapFrame {
    let mut shifted = *frame;
    shifted.arguments[..7].copy_from_slice(&frame.arguments[1..8]);
    shifted.arguments[7] = 0;
    shifted
}

// --- 9a. SysV Shared Memory ---

pub(crate) fn shmget(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let key = frame.arguments[0] as i32;
    let size = frame.arguments[1] as usize;
    let shmflg = frame.arguments[2] as u32;
    let now = realtime_sec(process);

    let mut table = state.sysv_shm.lock().unwrap_or_else(|e| e.into_inner());
    if key != IPC_PRIVATE {
        if let Some(existing) = table
            .segments
            .values()
            .find(|s| s.key == key && !s.marked_rmid)
        {
            if (shmflg & (IPC_CREAT | IPC_EXCL)) == (IPC_CREAT | IPC_EXCL) {
                return Err(Errno::Eexist.code());
            }
            if size > existing.size {
                return Err(Errno::Einval.code());
            }
            return Ok(existing.id as u64);
        }
        if (shmflg & IPC_CREAT) == 0 {
            return Err(Errno::Enoent.code());
        }
    }

    if size == 0 {
        return Err(Errno::Einval.code());
    }
    if size > MAX_SHM_SIZE {
        return Err(Errno::Enomem.code());
    }

    let id = table.next_id;
    table.next_id = table.next_id.wrapping_add(1).max(1);
    let perm = IpcPerm::from_process(process, key, (shmflg & 0o777) as u16, id as u16);
    table.segments.insert(
        id,
        ShmSegment {
            id,
            key,
            perm,
            size,
            lpid: 0,
            cpid: process.pid,
            nattch: 0,
            atime: 0,
            dtime: 0,
            ctime: now,
            marked_rmid: false,
            backing: None,
        },
    );
    Ok(id as u64)
}

pub(crate) fn shmat(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let shmid = frame.arguments[0] as i32;
    let shmaddr = frame.arguments[1];
    let shmflg = frame.arguments[2] as u32;
    let now = realtime_sec(process);
    let prot = if (shmflg & SHM_RDONLY) != 0 {
        1u32
    } else {
        3u32
    };

    let mut table = state.sysv_shm.lock().unwrap_or_else(|e| e.into_inner());
    let Some(seg) = table.segments.get_mut(&shmid) else {
        return Err(Errno::Einval.code());
    };

    let map_size = (seg.size as u64)
        .checked_add(ARM64_PAGE_MASK)
        .map(|n| n & !ARM64_PAGE_MASK)
        .ok_or(Errno::Enomem.code())?;

    let (addr, via_vm_map) = if let Some(vm_map) = process.vm_map {
        let mut target = if shmaddr != 0 && (shmflg & SHM_RND) != 0 {
            shmaddr & !ARM64_PAGE_MASK
        } else {
            shmaddr
        };
        if target != 0 && (target & ARM64_PAGE_MASK) != 0 {
            return Err(Errno::Einval.code());
        }
        let vm_flags = if target == 0 { VM_FLAGS_ANYWHERE } else { 0 };
        let rc = unsafe {
            vm_map(
                process.host_context,
                &mut target,
                map_size,
                ARM64_PAGE_MASK,
                vm_flags,
                prot,
            )
        };
        if rc != 0 {
            return Err(Errno::Enomem.code());
        }
        (target, true)
    } else {
        let backing = seg
            .backing
            .get_or_insert_with(|| vec![0u8; seg.size].into_boxed_slice());
        (backing.as_ptr() as u64, false)
    };

    seg.nattch = seg.nattch.saturating_add(1);
    seg.lpid = process.pid;
    seg.atime = now;
    table.attachments.insert(
        addr,
        ShmAttachment {
            shmid,
            size: map_size,
            via_vm_map,
        },
    );
    Ok(addr)
}

pub(crate) fn shmdt(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let addr = frame.arguments[0];
    let now = realtime_sec(process);
    let mut table = state.sysv_shm.lock().unwrap_or_else(|e| e.into_inner());
    let Some(att) = table.attachments.remove(&addr) else {
        return Err(Errno::Einval.code());
    };
    if att.via_vm_map {
        if let Some(dealloc) = process.vm_deallocate {
            unsafe {
                let _ = dealloc(process.host_context, addr, att.size);
            }
        }
    }
    let remove_seg = if let Some(seg) = table.segments.get_mut(&att.shmid) {
        seg.nattch = seg.nattch.saturating_sub(1);
        seg.lpid = process.pid;
        seg.dtime = now;
        seg.marked_rmid && seg.nattch == 0
    } else {
        false
    };
    if remove_seg {
        table.segments.remove(&att.shmid);
    }
    Ok(0)
}

pub(crate) fn shmctl(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let shmid = frame.arguments[0] as i32;
    let cmd = frame.arguments[1] as i32;
    let buf_ptr = frame.arguments[2];
    let now = realtime_sec(process);

    match cmd {
        IPC_STAT => {
            let encoded = {
                let table = state.sysv_shm.lock().unwrap_or_else(|e| e.into_inner());
                let Some(seg) = table.segments.get(&shmid) else {
                    return Err(Errno::Einval.code());
                };
                let mut out = [0u8; 76];
                out[0..24].copy_from_slice(&seg.perm.encode());
                out[24..32].copy_from_slice(&(seg.size as u64).to_le_bytes());
                out[32..36].copy_from_slice(&seg.lpid.to_le_bytes());
                out[36..40].copy_from_slice(&seg.cpid.to_le_bytes());
                out[40..42].copy_from_slice(&seg.nattch.to_le_bytes());
                out[44..52].copy_from_slice(&seg.atime.to_le_bytes());
                out[52..60].copy_from_slice(&seg.dtime.to_le_bytes());
                out[60..68].copy_from_slice(&seg.ctime.to_le_bytes());
                out
            };
            copy_out_bytes(process, buf_ptr, &encoded)?;
            Ok(0)
        }
        IPC_SET => {
            let mut raw = [0u8; 76];
            copy_in_bytes(process, buf_ptr, &mut raw)?;
            let mut table = state.sysv_shm.lock().unwrap_or_else(|e| e.into_inner());
            let Some(seg) = table.segments.get_mut(&shmid) else {
                return Err(Errno::Einval.code());
            };
            seg.perm.apply_ipc_set(&raw[0..24]);
            seg.ctime = now;
            Ok(0)
        }
        IPC_RMID => {
            let mut table = state.sysv_shm.lock().unwrap_or_else(|e| e.into_inner());
            let Some(seg) = table.segments.get_mut(&shmid) else {
                return Err(Errno::Einval.code());
            };
            seg.marked_rmid = true;
            if seg.nattch == 0 {
                table.segments.remove(&shmid);
            }
            Ok(0)
        }
        _ => Err(Errno::Einval.code()),
    }
}

pub(crate) fn shmsys(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let shifted = shift_sysv_frame(frame);
    match frame.arguments[0] as u32 {
        0 => shmat(process, state, &shifted),
        1 | 4 => shmctl(process, state, &shifted),
        2 => shmdt(process, state, &shifted),
        3 => shmget(process, state, &shifted),
        _ => Err(Errno::Einval.code()),
    }
}

// --- 9b. SysV Semaphores ---

pub(crate) fn semget(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let key = frame.arguments[0] as i32;
    let nsems = frame.arguments[1] as i32;
    let semflg = frame.arguments[2] as u32;
    let now = realtime_sec(process);

    let mut table = state.sysv_sem.lock().unwrap_or_else(|e| e.into_inner());
    if key != IPC_PRIVATE {
        if let Some(existing) = table.sets.values().find(|s| s.key == key) {
            if (semflg & (IPC_CREAT | IPC_EXCL)) == (IPC_CREAT | IPC_EXCL) {
                return Err(Errno::Eexist.code());
            }
            if nsems < 0 || (nsems as usize) > existing.sems.len() {
                return Err(Errno::Einval.code());
            }
            return Ok(existing.id as u64);
        }
        if (semflg & IPC_CREAT) == 0 {
            return Err(Errno::Enoent.code());
        }
    }

    if nsems <= 0 || (nsems as usize) > MAX_NSEMS {
        return Err(Errno::Einval.code());
    }

    let id = table.next_id;
    table.next_id = table.next_id.wrapping_add(1).max(1);
    let perm = IpcPerm::from_process(process, key, (semflg & 0o777) as u16, id as u16);
    table.sets.insert(
        id,
        SemSet {
            id,
            key,
            perm,
            sems: vec![SemEntry::default(); nsems as usize],
            otime: 0,
            ctime: now,
            undo_adj: HashMap::new(),
        },
    );
    Ok(id as u64)
}

pub(crate) fn semop(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let semid = frame.arguments[0] as i32;
    let sops_ptr = frame.arguments[1];
    let nsops = frame.arguments[2] as usize;
    if nsops == 0 {
        return Ok(0);
    }
    if nsops > MAX_NSOPS {
        return Err(Errno::E2big.code());
    }

    let mut raw = vec![0u8; nsops * 6];
    copy_in_bytes(process, sops_ptr, &mut raw)?;
    let mut ops = Vec::with_capacity(nsops);
    for chunk in raw.chunks_exact(6) {
        ops.push((
            read_le_u16(chunk, 0) as usize,
            read_le_i16(chunk, 2),
            read_le_i16(chunk, 4),
        ));
    }

    let mut waited = false;
    loop {
        let now = realtime_sec(process);
        let mut table = state.sysv_sem.lock().unwrap_or_else(|e| e.into_inner());
        let Some(set) = table.sets.get_mut(&semid) else {
            return Err(if waited {
                Errno::Eidrm.code()
            } else {
                Errno::Einval.code()
            });
        };

        let mut trial: Vec<i32> = set.sems.iter().map(|s| i32::from(s.val)).collect();
        let mut block_target: Option<(usize, bool, bool)> = None; // (idx, is_zero, nowait)

        for &(num, op, flg) in &ops {
            if num >= trial.len() {
                return Err(Errno::Efbig.code());
            }
            let nowait = (flg as u32 & IPC_NOWAIT) != 0;
            if op > 0 {
                let next = trial[num] + i32::from(op);
                if next > SEMVMX {
                    return Err(Errno::Erange.code());
                }
                trial[num] = next;
            } else if op < 0 {
                let need = -i32::from(op);
                if trial[num] < need {
                    block_target = Some((num, false, nowait));
                    break;
                }
                trial[num] -= need;
            } else if trial[num] != 0 {
                block_target = Some((num, true, nowait));
                break;
            }
        }

        if let Some((idx, is_zero, nowait)) = block_target {
            if nowait {
                return Err(Errno::Eagain.code());
            }
            if process.stopping.load(Ordering::Acquire) {
                return Err(Errno::Eintr.code());
            }
            if is_zero {
                set.sems[idx].zcnt = set.sems[idx].zcnt.saturating_add(1);
            } else {
                set.sems[idx].ncnt = set.sems[idx].ncnt.saturating_add(1);
            }
            drop(table);

            let hooks = process.wait_leave.zip(process.wait_enter);
            if let Some((leave, _)) = hooks {
                unsafe { leave() };
            }
            let guard = state.sysv_sem.lock().unwrap_or_else(|e| e.into_inner());
            let mut guard = state
                .sysv_sem_cv
                .wait_timeout(guard, Duration::from_millis(50))
                .unwrap_or_else(|e| e.into_inner())
                .0;
            if let Some(set) = guard.sets.get_mut(&semid) {
                if let Some(sem) = set.sems.get_mut(idx) {
                    if is_zero {
                        sem.zcnt = sem.zcnt.saturating_sub(1);
                    } else {
                        sem.ncnt = sem.ncnt.saturating_sub(1);
                    }
                }
            }
            drop(guard);
            if let Some((_, enter)) = hooks {
                unsafe { enter() };
            }
            waited = true;
            continue;
        }

        // Commit all semaphore updates atomically.
        for (idx, val) in trial.into_iter().enumerate() {
            set.sems[idx].val = val as u16;
        }
        for &(num, op, flg) in &ops {
            set.sems[num].pid = process.pid;
            if (flg & SEM_UNDO) != 0 && op != 0 {
                let adj = set.undo_adj.entry((process.pid, num)).or_insert(0);
                *adj -= i32::from(op);
            }
        }
        set.otime = now;
        state.sysv_sem_cv.notify_all();
        return Ok(0);
    }
}

pub(crate) fn semctl(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let semid = frame.arguments[0] as i32;
    let semnum = frame.arguments[1] as i32;
    let cmd = frame.arguments[2] as i32;
    let arg = frame.arguments[3];
    let now = realtime_sec(process);

    match cmd {
        IPC_RMID => {
            let mut table = state.sysv_sem.lock().unwrap_or_else(|e| e.into_inner());
            if table.sets.remove(&semid).is_none() {
                return Err(Errno::Einval.code());
            }
            state.sysv_sem_cv.notify_all();
            Ok(0)
        }
        IPC_STAT => {
            let encoded = {
                let table = state.sysv_sem.lock().unwrap_or_else(|e| e.into_inner());
                let Some(set) = table.sets.get(&semid) else {
                    return Err(Errno::Einval.code());
                };
                let mut out = [0u8; 72];
                out[0..24].copy_from_slice(&set.perm.encode());
                out[28..30].copy_from_slice(&(set.sems.len() as u16).to_le_bytes());
                out[32..40].copy_from_slice(&set.otime.to_le_bytes());
                out[44..52].copy_from_slice(&set.ctime.to_le_bytes());
                out
            };
            copy_out_bytes(process, arg, &encoded)?;
            Ok(0)
        }
        IPC_SET => {
            let mut raw = [0u8; 72];
            copy_in_bytes(process, arg, &mut raw)?;
            let mut table = state.sysv_sem.lock().unwrap_or_else(|e| e.into_inner());
            let Some(set) = table.sets.get_mut(&semid) else {
                return Err(Errno::Einval.code());
            };
            set.perm.apply_ipc_set(&raw[0..24]);
            set.ctime = now;
            Ok(0)
        }
        SEM_GETVAL | SEM_GETPID | SEM_GETNCNT | SEM_GETZCNT => {
            let table = state.sysv_sem.lock().unwrap_or_else(|e| e.into_inner());
            let Some(set) = table.sets.get(&semid) else {
                return Err(Errno::Einval.code());
            };
            if semnum < 0 || (semnum as usize) >= set.sems.len() {
                return Err(Errno::Einval.code());
            }
            let sem = set.sems[semnum as usize];
            Ok(match cmd {
                SEM_GETVAL => u64::from(sem.val),
                SEM_GETPID => u64::from(sem.pid),
                SEM_GETNCNT => u64::from(sem.ncnt),
                SEM_GETZCNT => u64::from(sem.zcnt),
                _ => unreachable!(),
            })
        }
        SEM_SETVAL => {
            let val = arg as i32;
            if !(0..=SEMVMX).contains(&val) {
                return Err(Errno::Erange.code());
            }
            let mut table = state.sysv_sem.lock().unwrap_or_else(|e| e.into_inner());
            let Some(set) = table.sets.get_mut(&semid) else {
                return Err(Errno::Einval.code());
            };
            if semnum < 0 || (semnum as usize) >= set.sems.len() {
                return Err(Errno::Einval.code());
            }
            let idx = semnum as usize;
            set.sems[idx].val = val as u16;
            set.sems[idx].pid = process.pid;
            set.undo_adj.retain(|&(_, s), _| s != idx);
            set.ctime = now;
            state.sysv_sem_cv.notify_all();
            Ok(0)
        }
        SEM_GETALL => {
            let bytes = {
                let table = state.sysv_sem.lock().unwrap_or_else(|e| e.into_inner());
                let Some(set) = table.sets.get(&semid) else {
                    return Err(Errno::Einval.code());
                };
                let mut buf = Vec::with_capacity(set.sems.len() * 2);
                for sem in &set.sems {
                    buf.extend_from_slice(&sem.val.to_le_bytes());
                }
                buf
            };
            copy_out_bytes(process, arg, &bytes)?;
            Ok(0)
        }
        SEM_SETALL => {
            let count = {
                let table = state.sysv_sem.lock().unwrap_or_else(|e| e.into_inner());
                let Some(set) = table.sets.get(&semid) else {
                    return Err(Errno::Einval.code());
                };
                set.sems.len()
            };
            let mut raw = vec![0u8; count * 2];
            copy_in_bytes(process, arg, &mut raw)?;
            let mut vals = Vec::with_capacity(count);
            for chunk in raw.chunks_exact(2) {
                let v = read_le_u16(chunk, 0);
                if i32::from(v) > SEMVMX {
                    return Err(Errno::Erange.code());
                }
                vals.push(v);
            }
            let mut table = state.sysv_sem.lock().unwrap_or_else(|e| e.into_inner());
            let Some(set) = table.sets.get_mut(&semid) else {
                return Err(Errno::Einval.code());
            };
            for (sem, v) in set.sems.iter_mut().zip(vals) {
                sem.val = v;
                sem.pid = process.pid;
            }
            set.undo_adj.clear();
            set.ctime = now;
            state.sysv_sem_cv.notify_all();
            Ok(0)
        }
        _ => Err(Errno::Einval.code()),
    }
}

pub(crate) fn semsys(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let shifted = shift_sysv_frame(frame);
    match frame.arguments[0] as u32 {
        0 => semctl(process, state, &shifted),
        1 => semget(process, state, &shifted),
        2 => semop(process, state, &shifted),
        _ => Err(Errno::Einval.code()),
    }
}

// --- 9c. SysV Message Queues ---

pub(crate) fn msgget(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let key = frame.arguments[0] as i32;
    let msgflg = frame.arguments[1] as u32;
    let now = realtime_sec(process);

    let mut table = state.sysv_msg.lock().unwrap_or_else(|e| e.into_inner());
    if key != IPC_PRIVATE {
        if let Some(existing) = table.queues.values().find(|q| q.key == key) {
            if (msgflg & (IPC_CREAT | IPC_EXCL)) == (IPC_CREAT | IPC_EXCL) {
                return Err(Errno::Eexist.code());
            }
            return Ok(existing.id as u64);
        }
        if (msgflg & IPC_CREAT) == 0 {
            return Err(Errno::Enoent.code());
        }
    }

    let id = table.next_id;
    table.next_id = table.next_id.wrapping_add(1).max(1);
    let perm = IpcPerm::from_process(process, key, (msgflg & 0o777) as u16, id as u16);
    table.queues.insert(
        id,
        MsgQueue {
            id,
            key,
            perm,
            qbytes: DEFAULT_MSG_QBYTES,
            cbytes: 0,
            lspid: 0,
            lrpid: 0,
            stime: 0,
            rtime: 0,
            ctime: now,
            messages: VecDeque::new(),
        },
    );
    Ok(id as u64)
}

pub(crate) fn msgsnd(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let msqid = frame.arguments[0] as i32;
    let msgp = frame.arguments[1];
    let msgsz = frame.arguments[2] as usize;
    let msgflg = frame.arguments[3] as u32;
    if msgp == 0 {
        return Err(Errno::Efault.code());
    }
    if msgsz > MAX_MSG_SIZE {
        return Err(Errno::Einval.code());
    }

    let mut mtype_buf = [0u8; 8];
    copy_in_bytes(process, msgp, &mut mtype_buf)?;
    let mtype = i64::from_le_bytes(mtype_buf);
    if mtype <= 0 {
        return Err(Errno::Einval.code());
    }
    let mut payload = vec![0u8; msgsz];
    if msgsz > 0 {
        copy_in_bytes(process, msgp.wrapping_add(8), &mut payload)?;
    }

    let mut waited = false;
    loop {
        let now = realtime_sec(process);
        let mut table = state.sysv_msg.lock().unwrap_or_else(|e| e.into_inner());
        let Some(q) = table.queues.get_mut(&msqid) else {
            return Err(if waited {
                Errno::Eidrm.code()
            } else {
                Errno::Einval.code()
            });
        };
        if q.cbytes.saturating_add(msgsz) <= q.qbytes {
            q.cbytes = q.cbytes.saturating_add(msgsz);
            q.lspid = process.pid;
            q.stime = now;
            q.messages.push_back((mtype, payload));
            state.sysv_msg_cv.notify_all();
            return Ok(0);
        }
        if (msgflg & IPC_NOWAIT) != 0 {
            return Err(Errno::Eagain.code());
        }
        if process.stopping.load(Ordering::Acquire) {
            return Err(Errno::Eintr.code());
        }
        drop(table);

        let hooks = process.wait_leave.zip(process.wait_enter);
        if let Some((leave, _)) = hooks {
            unsafe { leave() };
        }
        let guard = state.sysv_msg.lock().unwrap_or_else(|e| e.into_inner());
        let _ = state
            .sysv_msg_cv
            .wait_timeout(guard, Duration::from_millis(50))
            .unwrap_or_else(|e| e.into_inner());
        if let Some((_, enter)) = hooks {
            unsafe { enter() };
        }
        waited = true;
    }
}

fn find_matching_msg(messages: &VecDeque<(i64, Vec<u8>)>, msgtyp: i64) -> Option<usize> {
    if msgtyp == 0 {
        return (!messages.is_empty()).then_some(0);
    }
    if msgtyp > 0 {
        return messages.iter().position(|(t, _)| *t == msgtyp);
    }
    let limit = msgtyp.unsigned_abs();
    let mut best: Option<(usize, i64)> = None;
    for (idx, (t, _)) in messages.iter().enumerate() {
        if *t > 0 && (*t as u64) <= limit && best.is_none_or(|(_, bt)| *t < bt) {
            best = Some((idx, *t));
        }
    }
    best.map(|(idx, _)| idx)
}

pub(crate) fn msgrcv(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let msqid = frame.arguments[0] as i32;
    let msgp = frame.arguments[1];
    let msgsz = frame.arguments[2] as usize;
    let msgtyp = frame.arguments[3] as i64;
    let msgflg = frame.arguments[4] as u32;
    if msgp == 0 {
        return Err(Errno::Efault.code());
    }

    let mut waited = false;
    loop {
        let now = realtime_sec(process);
        let mut table = state.sysv_msg.lock().unwrap_or_else(|e| e.into_inner());
        let Some(q) = table.queues.get_mut(&msqid) else {
            return Err(if waited {
                Errno::Eidrm.code()
            } else {
                Errno::Einval.code()
            });
        };
        if let Some(idx) = find_matching_msg(&q.messages, msgtyp) {
            let msg_len = q.messages[idx].1.len();
            if msg_len > msgsz && (msgflg & MSG_NOERROR) == 0 {
                return Err(Errno::E2big.code());
            }
            let Some((mtype, payload)) = q.messages.remove(idx) else {
                continue;
            };
            q.cbytes = q.cbytes.saturating_sub(payload.len());
            q.lrpid = process.pid;
            q.rtime = now;
            state.sysv_msg_cv.notify_all();
            drop(table);

            let copy_len = payload.len().min(msgsz);
            copy_out_bytes(process, msgp, &mtype.to_le_bytes())?;
            if copy_len > 0 {
                copy_out_bytes(process, msgp.wrapping_add(8), &payload[..copy_len])?;
            }
            return Ok(copy_len as u64);
        }

        if (msgflg & IPC_NOWAIT) != 0 {
            return Err(Errno::Enomsg.code());
        }
        if process.stopping.load(Ordering::Acquire) {
            return Err(Errno::Eintr.code());
        }
        drop(table);

        let hooks = process.wait_leave.zip(process.wait_enter);
        if let Some((leave, _)) = hooks {
            unsafe { leave() };
        }
        let guard = state.sysv_msg.lock().unwrap_or_else(|e| e.into_inner());
        let _ = state
            .sysv_msg_cv
            .wait_timeout(guard, Duration::from_millis(50))
            .unwrap_or_else(|e| e.into_inner());
        if let Some((_, enter)) = hooks {
            unsafe { enter() };
        }
        waited = true;
    }
}

pub(crate) fn msgctl(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let msqid = frame.arguments[0] as i32;
    let cmd = frame.arguments[1] as i32;
    let buf_ptr = frame.arguments[2];
    let now = realtime_sec(process);

    match cmd {
        IPC_STAT => {
            let encoded = {
                let table = state.sysv_msg.lock().unwrap_or_else(|e| e.into_inner());
                let Some(q) = table.queues.get(&msqid) else {
                    return Err(Errno::Einval.code());
                };
                let mut out = [0u8; 116];
                out[0..24].copy_from_slice(&q.perm.encode());
                out[32..40].copy_from_slice(&(q.cbytes as u64).to_le_bytes());
                out[40..48].copy_from_slice(&(q.messages.len() as u64).to_le_bytes());
                out[48..56].copy_from_slice(&(q.qbytes as u64).to_le_bytes());
                out[56..60].copy_from_slice(&q.lspid.to_le_bytes());
                out[60..64].copy_from_slice(&q.lrpid.to_le_bytes());
                out[64..72].copy_from_slice(&q.stime.to_le_bytes());
                out[76..84].copy_from_slice(&q.rtime.to_le_bytes());
                out[88..96].copy_from_slice(&q.ctime.to_le_bytes());
                out
            };
            copy_out_bytes(process, buf_ptr, &encoded)?;
            Ok(0)
        }
        IPC_SET => {
            let mut raw = [0u8; 116];
            copy_in_bytes(process, buf_ptr, &mut raw)?;
            let mut table = state.sysv_msg.lock().unwrap_or_else(|e| e.into_inner());
            let Some(q) = table.queues.get_mut(&msqid) else {
                return Err(Errno::Einval.code());
            };
            q.perm.apply_ipc_set(&raw[0..24]);
            let new_qbytes = read_le_u64(&raw, 48) as usize;
            if new_qbytes > 0 {
                q.qbytes = new_qbytes.min(1024 * 1024);
            }
            q.ctime = now;
            state.sysv_msg_cv.notify_all();
            Ok(0)
        }
        IPC_RMID => {
            let mut table = state.sysv_msg.lock().unwrap_or_else(|e| e.into_inner());
            if table.queues.remove(&msqid).is_none() {
                return Err(Errno::Einval.code());
            }
            state.sysv_msg_cv.notify_all();
            Ok(0)
        }
        _ => Err(Errno::Einval.code()),
    }
}

pub(crate) fn msgsys(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let shifted = shift_sysv_frame(frame);
    match frame.arguments[0] as u32 {
        0 => msgctl(process, state, &shifted),
        1 => msgget(process, state, &shifted),
        2 => msgsnd(process, state, &shifted),
        3 => msgrcv(process, state, &shifted),
        _ => Err(Errno::Einval.code()),
    }
}

// ============================================================================
// 10. POSIX AIO (246, 247, 313..=320)
// ============================================================================

const AIO_ALLDONE: u64 = 1;
const AIO_CANCEL_ALL_NP: i32 = 0x8041_4c4c_u32 as i32;
const AIO_LISTIO_MAX: usize = 16;
const LIO_NOP: i32 = 0;
const LIO_READ: i32 = 1;
const LIO_WRITE: i32 = 2;
const LIO_READV: i32 = 3;
const LIO_WRITEV: i32 = 4;
const LIO_NOWAIT: i32 = 1;
const LIO_WAIT: i32 = 2;
const DARWIN_O_SYNC: i32 = 0x0080;
const DARWIN_O_DSYNC: i32 = 0x40_0000;
const MAX_AIO_IOV: usize = 1024;
const AIO_CHUNK_SIZE: usize = 64 * 1024;

struct ParsedAiocb {
    fildes: i32,
    offset: i64,
    buf: u64,
    nbytes: u64,
    reqprio: i32,
    lio_opcode: i32,
}

fn read_aiocb(process: &Process, aiocbp: u64, with_opcode: bool) -> Result<ParsedAiocb, u32> {
    if aiocbp == 0 {
        return Err(Errno::Einval.code());
    }
    let mut raw = [0u8; 80];
    let len = if with_opcode { 80 } else { 40 };
    copy_in_bytes(process, aiocbp, &mut raw[..len])?;
    Ok(ParsedAiocb {
        fildes: read_le_i32(&raw, 0),
        offset: read_le_i64(&raw, 8),
        buf: read_le_u64(&raw, 16),
        nbytes: read_le_u64(&raw, 24),
        reqprio: read_le_i32(&raw, 32),
        lio_opcode: if with_opcode {
            read_le_i32(&raw, 72)
        } else {
            0
        },
    })
}

fn validate_aiocb_basic(cb: &ParsedAiocb) -> Result<u32, u32> {
    if cb.fildes < 0 {
        return Err(Errno::Ebadf.code());
    }
    if cb.offset < 0 || cb.reqprio < 0 {
        return Err(Errno::Einval.code());
    }
    Ok(cb.fildes as u32)
}

fn exec_pread_range(
    process: &Process,
    host_fd: i32,
    offset: i64,
    dst_addr: u64,
    nbytes: usize,
) -> (u32, usize) {
    let Some(read_fn) = process.file_read else {
        return (Errno::Enosys.code(), 0);
    };
    if nbytes == 0 {
        return (0, 0);
    }
    if dst_addr == 0 {
        return (Errno::Efault.code(), 0);
    }
    let mut total = 0usize;
    let mut scratch = vec![0u8; nbytes.min(AIO_CHUNK_SIZE)];
    while total < nbytes {
        let want = (nbytes - total).min(scratch.len());
        let mut got = 0usize;
        let rc = unsafe {
            read_fn(
                process.host_context,
                host_fd,
                scratch.as_mut_ptr(),
                want,
                offset.saturating_add(total as i64),
                &mut got,
            )
        };
        if rc != 0 {
            return if total > 0 { (0, total) } else { (rc, 0) };
        }
        if got == 0 {
            break;
        }
        if got > want {
            return if total > 0 {
                (0, total)
            } else {
                (Errno::Eio.code(), 0)
            };
        }
        if let Err(e) = copy_out_bytes(
            process,
            dst_addr.wrapping_add(total as u64),
            &scratch[..got],
        ) {
            return (e, total);
        }
        total += got;
        if got < want {
            break;
        }
    }
    (0, total)
}

fn exec_pwrite_range(
    process: &Process,
    host_fd: i32,
    offset: i64,
    src_addr: u64,
    nbytes: usize,
) -> (u32, usize) {
    let Some(write_fn) = process.file_write else {
        return (Errno::Enosys.code(), 0);
    };
    if nbytes == 0 {
        return (0, 0);
    }
    if src_addr == 0 {
        return (Errno::Efault.code(), 0);
    }
    let mut total = 0usize;
    let mut scratch = vec![0u8; nbytes.min(AIO_CHUNK_SIZE)];
    while total < nbytes {
        let want = (nbytes - total).min(scratch.len());
        if let Err(e) = copy_in_bytes(
            process,
            src_addr.wrapping_add(total as u64),
            &mut scratch[..want],
        ) {
            return (e, total);
        }
        let mut wrote = 0usize;
        let rc = unsafe {
            write_fn(
                process.host_context,
                host_fd,
                scratch.as_ptr(),
                want,
                offset.saturating_add(total as i64),
                &mut wrote,
            )
        };
        if rc != 0 {
            return if total > 0 { (0, total) } else { (rc, 0) };
        }
        if wrote > want {
            return if total > 0 {
                (0, total)
            } else {
                (Errno::Eio.code(), 0)
            };
        }
        total += wrote;
        if wrote == 0 || wrote < want {
            break;
        }
    }
    (0, total)
}

fn exec_aio_single(
    process: &Process,
    cb: &ParsedAiocb,
    is_write: bool,
) -> Result<AioCompletion, u32> {
    let guest_fd = validate_aiocb_basic(cb)?;
    let Some(lease) = process
        .files
        .lease(guest_fd, process.host_context, process.close)
    else {
        return Err(Errno::Ebadf.code());
    };
    if lease.kind() != DescriptorKind::File {
        return Err(Errno::Ebadf.code());
    }
    let nbytes = usize::try_from(cb.nbytes).map_err(|_| Errno::Einval.code())?;
    let (errno, bytes) = if is_write {
        exec_pwrite_range(process, lease.host(), cb.offset, cb.buf, nbytes)
    } else {
        exec_pread_range(process, lease.host(), cb.offset, cb.buf, nbytes)
    };
    Ok(AioCompletion {
        fd: cb.fildes,
        errno,
        bytes,
    })
}

fn exec_aio_vectored(
    process: &Process,
    cb: &ParsedAiocb,
    is_write: bool,
) -> Result<AioCompletion, u32> {
    let guest_fd = validate_aiocb_basic(cb)?;
    let iovcnt = usize::try_from(cb.nbytes).map_err(|_| Errno::Einval.code())?;
    if iovcnt == 0 || iovcnt > MAX_AIO_IOV {
        return Err(Errno::Einval.code());
    }
    let Some(lease) = process
        .files
        .lease(guest_fd, process.host_context, process.close)
    else {
        return Err(Errno::Ebadf.code());
    };
    if lease.kind() != DescriptorKind::File {
        return Err(Errno::Ebadf.code());
    }
    let mut raw_iov = vec![0u8; iovcnt * 16];
    copy_in_bytes(process, cb.buf, &mut raw_iov)?;

    let mut total = 0usize;
    let mut cur_off = cb.offset;
    for chunk in raw_iov.chunks_exact(16) {
        let base = read_le_u64(chunk, 0);
        let len = usize::try_from(read_le_u64(chunk, 8)).map_err(|_| Errno::Einval.code())?;
        if len == 0 {
            continue;
        }
        let (err, moved) = if is_write {
            exec_pwrite_range(process, lease.host(), cur_off, base, len)
        } else {
            exec_pread_range(process, lease.host(), cur_off, base, len)
        };
        total += moved;
        cur_off = cur_off.saturating_add(moved as i64);
        if err != 0 {
            return Ok(AioCompletion {
                fd: cb.fildes,
                errno: if total > 0 { 0 } else { err },
                bytes: total,
            });
        }
        if moved < len {
            break;
        }
    }
    Ok(AioCompletion {
        fd: cb.fildes,
        errno: 0,
        bytes: total,
    })
}

pub(crate) fn aio_read(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let aiocbp = frame.arguments[0];
    let cb = read_aiocb(process, aiocbp, false)?;
    let comp = exec_aio_single(process, &cb, false)?;
    state
        .aio
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(aiocbp, comp);
    Ok(0)
}

pub(crate) fn aio_write(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let aiocbp = frame.arguments[0];
    let cb = read_aiocb(process, aiocbp, false)?;
    let comp = exec_aio_single(process, &cb, true)?;
    state
        .aio
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(aiocbp, comp);
    Ok(0)
}

pub(crate) fn aio_readv(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let aiocbp = frame.arguments[0];
    let cb = read_aiocb(process, aiocbp, false)?;
    let comp = exec_aio_vectored(process, &cb, false)?;
    state
        .aio
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(aiocbp, comp);
    Ok(0)
}

pub(crate) fn aio_writev(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let aiocbp = frame.arguments[0];
    let cb = read_aiocb(process, aiocbp, false)?;
    let comp = exec_aio_vectored(process, &cb, true)?;
    state
        .aio
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(aiocbp, comp);
    Ok(0)
}

pub(crate) fn aio_fsync(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let op = frame.arguments[0] as i32;
    let aiocbp = frame.arguments[1];
    if op != DARWIN_O_SYNC && op != DARWIN_O_DSYNC && op != 0 {
        return Err(Errno::Einval.code());
    }
    let cb = read_aiocb(process, aiocbp, false)?;
    if cb.fildes < 0 {
        return Err(Errno::Ebadf.code());
    }
    let Some(lease) = process
        .files
        .lease(cb.fildes as u32, process.host_context, process.close)
    else {
        return Err(Errno::Ebadf.code());
    };
    if lease.kind() != DescriptorKind::File {
        return Err(Errno::Ebadf.code());
    }
    let err = if let Some(sync) = process.file_sync {
        unsafe { sync(process.host_context, lease.host()) }
    } else {
        0
    };
    state.aio.lock().unwrap_or_else(|e| e.into_inner()).insert(
        aiocbp,
        AioCompletion {
            fd: cb.fildes,
            errno: err,
            bytes: 0,
        },
    );
    Ok(0)
}

pub(crate) fn aio_error(_process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let aiocbp = frame.arguments[0];
    let guard = state.aio.lock().unwrap_or_else(|e| e.into_inner());
    let Some(entry) = guard.get(&aiocbp) else {
        return Err(Errno::Einval.code());
    };
    Ok(u64::from(entry.errno))
}

pub(crate) fn aio_return(_process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let aiocbp = frame.arguments[0];
    let Some(entry) = state
        .aio
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&aiocbp)
    else {
        return Err(Errno::Einval.code());
    };
    if entry.errno != 0 {
        Err(entry.errno)
    } else {
        Ok(entry.bytes as u64)
    }
}

pub(crate) fn aio_cancel(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let fd = frame.arguments[0] as i32;
    let aiocbp = frame.arguments[1];
    let guard = state.aio.lock().unwrap_or_else(|e| e.into_inner());
    if fd != AIO_CANCEL_ALL_NP {
        if fd < 0 {
            return Err(Errno::Ebadf.code());
        }
        let known_fd =
            process.files.host(fd as u32).is_some() || guard.values().any(|entry| entry.fd == fd);
        if !known_fd {
            return Err(Errno::Ebadf.code());
        }
    }
    if aiocbp != 0 {
        let Some(entry) = guard.get(&aiocbp) else {
            return Err(Errno::Einval.code());
        };
        if fd != AIO_CANCEL_ALL_NP && entry.fd != fd {
            return Err(Errno::Einval.code());
        }
    }
    // Operations execute to completion on submission, so all tracked ops are already done.
    Ok(AIO_ALLDONE)
}

pub(crate) fn aio_suspend(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let list_ptr = frame.arguments[0];
    let nent = frame.arguments[1] as i32;
    let timeout_ptr = frame.arguments[2];
    if nent < 0 || (nent as usize) > AIO_LISTIO_MAX * 64 {
        return Err(Errno::Einval.code());
    }
    if timeout_ptr != 0 {
        let mut ts = [0u8; 16];
        copy_in_bytes(process, timeout_ptr, &mut ts)?;
        let sec = read_le_i64(&ts, 0);
        let nsec = read_le_i64(&ts, 8);
        if sec < 0 || !(0..1_000_000_000).contains(&nsec) {
            return Err(Errno::Einval.code());
        }
    }
    let count = nent as usize;
    if count == 0 {
        return Ok(0);
    }
    let mut raw_ptrs = vec![0u8; count * 8];
    copy_in_bytes(process, list_ptr, &mut raw_ptrs)?;
    let guard = state.aio.lock().unwrap_or_else(|e| e.into_inner());
    let mut saw_non_null = false;
    for chunk in raw_ptrs.chunks_exact(8) {
        let ptr = read_le_u64(chunk, 0);
        if ptr == 0 {
            continue;
        }
        saw_non_null = true;
        if guard.contains_key(&ptr) {
            return Ok(0);
        }
    }
    if !saw_non_null {
        Ok(0)
    } else {
        Err(Errno::Eagain.code())
    }
}

pub(crate) fn lio_listio(process: &Process, state: &State, frame: &TrapFrame) -> Result<u64, u32> {
    let mode = frame.arguments[0] as i32;
    let list_ptr = frame.arguments[1];
    let nent = frame.arguments[2] as i32;
    let _sigp = frame.arguments[3];
    if mode != LIO_WAIT && mode != LIO_NOWAIT {
        return Err(Errno::Einval.code());
    }
    if nent < 0 || (nent as usize) > AIO_LISTIO_MAX {
        return Err(Errno::Einval.code());
    }
    let count = nent as usize;
    if count == 0 {
        return Ok(0);
    }
    let mut raw_ptrs = vec![0u8; count * 8];
    copy_in_bytes(process, list_ptr, &mut raw_ptrs)?;

    let mut any_error = false;
    for chunk in raw_ptrs.chunks_exact(8) {
        let aiocbp = read_le_u64(chunk, 0);
        if aiocbp == 0 {
            continue;
        }
        let cb = match read_aiocb(process, aiocbp, true) {
            Ok(cb) => cb,
            Err(e) => {
                state.aio.lock().unwrap_or_else(|e| e.into_inner()).insert(
                    aiocbp,
                    AioCompletion {
                        fd: -1,
                        errno: e,
                        bytes: 0,
                    },
                );
                any_error = true;
                continue;
            }
        };
        let comp = match cb.lio_opcode {
            LIO_NOP => continue,
            LIO_READ => exec_aio_single(process, &cb, false),
            LIO_WRITE => exec_aio_single(process, &cb, true),
            LIO_READV => exec_aio_vectored(process, &cb, false),
            LIO_WRITEV => exec_aio_vectored(process, &cb, true),
            _ => Err(Errno::Einval.code()),
        };
        let entry = match comp {
            Ok(c) => {
                if c.errno != 0 {
                    any_error = true;
                }
                c
            }
            Err(e) => {
                any_error = true;
                AioCompletion {
                    fd: cb.fildes,
                    errno: e,
                    bytes: 0,
                }
            }
        };
        state
            .aio
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(aiocbp, entry);
    }
    if any_error {
        Err(Errno::Eio.code())
    } else {
        Ok(0)
    }
}

// ============================================================================
// Unit tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::c_void;

    struct TestHost {
        memory: Vec<u8>,
        clock_mono_ns: u64,
        clock_real_ns: u64,
        file_data: Vec<u8>,
        synced_fds: Vec<i32>,
    }

    impl TestHost {
        fn new() -> Self {
            Self {
                memory: vec![0u8; 8192],
                clock_mono_ns: 10_000_000_000,
                clock_real_ns: 1_750_000_000_123_456_789,
                file_data: b"Hello Harmonios AIO world!".to_vec(),
                synced_fds: Vec::new(),
            }
        }
    }

    unsafe extern "C" fn host_copy_in(
        ctx: *const c_void,
        addr: u64,
        out: *mut u8,
        len: usize,
    ) -> u32 {
        let host = &*(ctx as *const TestHost);
        let Ok(start) = usize::try_from(addr) else {
            return Errno::Efault.code();
        };
        let Some(end) = start.checked_add(len) else {
            return Errno::Efault.code();
        };
        let Some(slice) = host.memory.get(start..end) else {
            return Errno::Efault.code();
        };
        std::ptr::copy_nonoverlapping(slice.as_ptr(), out, len);
        0
    }

    unsafe extern "C" fn host_copy_out(
        ctx: *const c_void,
        addr: u64,
        src: *const u8,
        len: usize,
    ) -> u32 {
        let host = &mut *(ctx as *mut TestHost);
        let Ok(start) = usize::try_from(addr) else {
            return Errno::Efault.code();
        };
        let Some(end) = start.checked_add(len) else {
            return Errno::Efault.code();
        };
        let Some(slice) = host.memory.get_mut(start..end) else {
            return Errno::Efault.code();
        };
        std::ptr::copy_nonoverlapping(src, slice.as_mut_ptr(), len);
        0
    }

    unsafe extern "C" fn host_clock(ctx: *const c_void, kind: u32, out: *mut u64) -> u32 {
        let host = &*(ctx as *const TestHost);
        *out = if kind == ClockKind::Realtime.raw() {
            host.clock_real_ns
        } else {
            host.clock_mono_ns
        };
        0
    }

    unsafe extern "C" fn host_file_read(
        ctx: *const c_void,
        _fd: i32,
        out: *mut u8,
        len: usize,
        offset: i64,
        got: *mut usize,
    ) -> u32 {
        let host = &*(ctx as *const TestHost);
        let off = offset.max(0) as usize;
        if off >= host.file_data.len() {
            *got = 0;
            return 0;
        }
        let avail = (host.file_data.len() - off).min(len);
        std::ptr::copy_nonoverlapping(host.file_data[off..].as_ptr(), out, avail);
        *got = avail;
        0
    }

    unsafe extern "C" fn host_file_write(
        ctx: *const c_void,
        _fd: i32,
        src: *const u8,
        len: usize,
        offset: i64,
        wrote: *mut usize,
    ) -> u32 {
        let host = &mut *(ctx as *mut TestHost);
        let off = offset.max(0) as usize;
        if off + len > host.file_data.len() {
            host.file_data.resize(off + len, 0);
        }
        let bytes = std::slice::from_raw_parts(src, len);
        host.file_data[off..off + len].copy_from_slice(bytes);
        *wrote = len;
        0
    }

    unsafe extern "C" fn host_file_sync(ctx: *const c_void, fd: i32) -> u32 {
        let host = &mut *(ctx as *mut TestHost);
        host.synced_fds.push(fd);
        0
    }

    fn make_process(host: &mut TestHost) -> Process {
        let mut p = Process::new(42, 1, 100);
        p.host_context = (host as *mut TestHost).cast();
        p.copy_in = Some(host_copy_in);
        p.copy_out = Some(host_copy_out);
        p.clock = Some(host_clock);
        p.file_read = Some(host_file_read);
        p.file_write = Some(host_file_write);
        p.file_sync = Some(host_file_sync);
        p
    }

    fn mkframe(args: &[u64]) -> TrapFrame {
        let mut f = TrapFrame::default();
        for (i, &v) in args.iter().enumerate().take(8) {
            f.arguments[i] = v;
        }
        f
    }

    #[test]
    fn bsdthread_ctl_tracks_qos_overrides_async_overrides_and_flags() {
        let mut host = TestHost::new();
        host.memory[16..24].copy_from_slice(&0x15u64.to_le_bytes());
        let process = make_process(&mut host);
        let state = State::new();

        // SetQos via guest pointer
        assert_eq!(
            bsdthread_ctl(&process, &state, &mkframe(&[0x10, 0, 16, 0])),
            Some(Ok(0))
        );
        assert_eq!(
            bsdthread_ctl(&process, &state, &mkframe(&[0x20, 0, 32, 0])),
            Some(Ok(0x15))
        );
        assert_eq!(read_le_u64(&host.memory, 32), 0x15);

        // QosOverrideStart raises effective QoS, QosOverrideEnd restores it
        assert_eq!(
            bsdthread_ctl(&process, &state, &mkframe(&[0x40, 0, 0x25, 0xaaa])),
            Some(Ok(0))
        );
        assert_eq!(
            bsdthread_ctl(&process, &state, &mkframe(&[0x20, 0, 0, 0])),
            Some(Ok(0x25))
        );
        assert_eq!(
            bsdthread_ctl(&process, &state, &mkframe(&[0x80, 0, 0xaaa, 0])),
            Some(Ok(0))
        );
        assert_eq!(
            bsdthread_ctl(&process, &state, &mkframe(&[0x20, 0, 0, 0])),
            Some(Ok(0x15))
        );

        // Dispatch override + reset
        assert_eq!(
            bsdthread_ctl(&process, &state, &mkframe(&[0x400, 0, 0x31, 0])),
            Some(Ok(0))
        );
        assert_eq!(
            bsdthread_ctl(&process, &state, &mkframe(&[0x20, 0, 0, 0])),
            Some(Ok(0x31))
        );
        assert_eq!(
            bsdthread_ctl(&process, &state, &mkframe(&[0x200, 0, 0, 0])),
            Some(Ok(0))
        );
        assert_eq!(
            bsdthread_ctl(&process, &state, &mkframe(&[0x20, 0, 0, 0])),
            Some(Ok(0x15))
        );

        // Async override add & reset
        assert_eq!(
            bsdthread_ctl(&process, &state, &mkframe(&[0x401, 0, 0x41, 0xbbb])),
            Some(Ok(0))
        );
        assert_eq!(
            bsdthread_ctl(&process, &state, &mkframe(&[0x20, 0, 0, 0])),
            Some(Ok(0x41))
        );
        assert_eq!(
            bsdthread_ctl(&process, &state, &mkframe(&[0x402, 0, 0xbbb, 0])),
            Some(Ok(0))
        );
        assert_eq!(
            bsdthread_ctl(&process, &state, &mkframe(&[0x20, 0, 0, 0])),
            Some(Ok(0x15))
        );

        // SetSelf, QosMaxParallelism, WorkqAllowKill, DispatchApplyAttr, WorkqAllowSigmask
        assert_eq!(
            bsdthread_ctl(&process, &state, &mkframe(&[0x100, 0x19, 0x503, 1])),
            Some(Ok(0))
        );
        assert_eq!(
            bsdthread_ctl(&process, &state, &mkframe(&[0x20, 0, 0, 0])),
            Some(Ok(0x19))
        );
        assert_eq!(
            bsdthread_ctl(&process, &state, &mkframe(&[0x800, 4, 1, 0])),
            Some(Ok(host_parallelism()))
        );
        assert_eq!(
            bsdthread_ctl(&process, &state, &mkframe(&[0x800, 4, 4, 0])),
            Some(Err(Errno::Einval.code()))
        );
        assert_eq!(
            bsdthread_ctl(&process, &state, &mkframe(&[0x1000, 1, 0, 0])),
            Some(Ok(0))
        );
        assert_eq!(
            bsdthread_ctl(&process, &state, &mkframe(&[0x1000, 1, 1, 0])),
            Some(Err(Errno::Einval.code()))
        );
        assert_eq!(
            bsdthread_ctl(&process, &state, &mkframe(&[0x2000, 0x99, 0, 0])),
            Some(Ok(0))
        );
        assert_eq!(
            bsdthread_ctl(&process, &state, &mkframe(&[0x4000, 0x7, 0, 0])),
            Some(Ok(0))
        );
        assert_eq!(state.bsdthread.lock().unwrap().workq_allow_sigmask, 0x7);
    }

    #[test]
    fn work_interval_ctl_tracks_create2_name_workload_notify_instances_and_flags() {
        let mut host = TestHost::new();
        let flags: u32 = 0x20001; // COREANIMATION | JOINABLE
        host.memory[28..32].copy_from_slice(&flags.to_le_bytes());
        host.memory[64..74].copy_from_slice(b"render_wi\0");
        host.memory[96..104].copy_from_slice(&0x1234_5678u64.to_le_bytes());
        host.memory[104..108].copy_from_slice(&0x5u32.to_le_bytes());
        let process = make_process(&mut host);
        let state = State::new();

        // Create2
        assert_eq!(
            work_interval_ctl(&process, &state, &mkframe(&[4, 0, 16, 16])),
            Ok(0)
        );
        let id = read_le_u64(&host.memory, 16);
        let port = read_le_u32(&host.memory, 24);
        assert_ne!(id, 0);
        assert_ne!(port, 0);

        // SetName + SetWorkloadId
        assert_eq!(
            work_interval_ctl(&process, &state, &mkframe(&[10, id, 64, 10])),
            Ok(0)
        );
        assert_eq!(
            work_interval_ctl(&process, &state, &mkframe(&[11, id, 96, 12])),
            Ok(0)
        );
        let snap = state.work_interval_snapshot(id).unwrap();
        assert_eq!(
            snap,
            (port, flags, "render_wi".to_string(), 0x1234_5678, 0x5)
        );

        // GetFlags (4B) & GetFlagsFromPort (16B)
        assert_eq!(
            work_interval_ctl(&process, &state, &mkframe(&[6, id, 128, 4])),
            Ok(0)
        );
        assert_eq!(read_le_u32(&host.memory, 128), flags);
        assert_eq!(
            work_interval_ctl(&process, &state, &mkframe(&[9, u64::from(port), 144, 16])),
            Ok(0)
        );
        assert_eq!(read_le_u64(&host.memory, 144), id);
        assert_eq!(read_le_u32(&host.memory, 156), flags);

        // InstanceCreate + InstanceUpdate + Notify + Join + Destroy
        assert_eq!(
            work_interval_ctl(&process, &state, &mkframe(&[7, id, 200, 8])),
            Ok(0)
        );
        let inst_id = read_le_u64(&host.memory, 200);
        assert_ne!(inst_id, 0);
        assert_eq!(
            work_interval_ctl(&process, &state, &mkframe(&[8, id, 200, 8])),
            Ok(0)
        );
        assert_eq!(
            work_interval_ctl(&process, &state, &mkframe(&[3, id, 0, 0])),
            Ok(0)
        );
        assert_eq!(
            work_interval_ctl(&process, &state, &mkframe(&[5, id, u64::from(port), 0])),
            Ok(0)
        );
        assert_eq!(
            work_interval_ctl(&process, &state, &mkframe(&[2, id, 0, 0])),
            Ok(0)
        );
        assert!(state.work_interval_lookup_by_id(id).is_none());
    }

    #[test]
    fn workq_kernreturn_tracks_event_manager_priority_dispatch_config_and_narrowing() {
        unsafe extern "C" fn noop() {}
        let mut host = TestHost::new();
        host.memory[16..20].copy_from_slice(&1u32.to_le_bytes());
        host.memory[20..24].copy_from_slice(&0u32.to_le_bytes());
        let mut process = make_process(&mut host);
        process.wait_leave = Some(noop);
        process.wait_enter = Some(noop);
        let state = State::new();

        assert_eq!(
            workq_kernreturn(&process, &state, &mkframe(&[0x400, 16, 24, 0])),
            Ok(0)
        );
        assert_eq!(
            workq_kernreturn(&process, &state, &mkframe(&[0x80, 0, 0x400, 0])),
            Ok(0)
        );
        assert_eq!(
            workq_kernreturn(&process, &state, &mkframe(&[0x80, 0, 0x200, 0])),
            Ok(0)
        );
        assert_eq!(state.workq.lock().unwrap().event_manager_priority, 0x400);
        assert_eq!(
            workq_kernreturn(&process, &state, &mkframe(&[0x200, 0, 0, 0])),
            Ok(0)
        );
        // Request more threads than host parallelism -> ShouldNarrow returns 1
        let many = host_parallelism() + 2;
        assert_eq!(
            workq_kernreturn(&process, &state, &mkframe(&[0x20, 0, many, 0x8ff])),
            Ok(0)
        );
        assert_eq!(
            workq_kernreturn(&process, &state, &mkframe(&[0x200, 0, 0, 0])),
            Ok(1)
        );
    }

    #[test]
    fn setitimer_and_getitimer_compute_real_remaining_time_and_validate() {
        let mut host = TestHost::new();
        // interval = 0.5s, value = 2.0s (stored at non-zero guest address 16)
        host.memory[16..24].copy_from_slice(&0i64.to_le_bytes());
        host.memory[24..28].copy_from_slice(&500_000i32.to_le_bytes());
        host.memory[32..40].copy_from_slice(&2i64.to_le_bytes());
        host.memory[40..44].copy_from_slice(&0i32.to_le_bytes());
        let process = make_process(&mut host);
        let state = State::new();

        assert_eq!(setitimer(&process, &state, &mkframe(&[0, 16, 64])), Ok(0));
        // Advance monotonic clock by 0.75s -> 1.25s remaining
        host.clock_mono_ns += 750_000_000;
        assert_eq!(getitimer(&process, &state, &mkframe(&[0, 128])), Ok(0));
        assert_eq!(read_le_i64(&host.memory, 128), 0);
        assert_eq!(read_le_i32(&host.memory, 136), 500_000);
        assert_eq!(read_le_i64(&host.memory, 144), 1);
        assert_eq!(read_le_i32(&host.memory, 152), 250_000);

        // Invalid which
        assert_eq!(
            getitimer(&process, &state, &mkframe(&[3, 128])),
            Err(Errno::Einval.code())
        );
    }

    #[test]
    fn pthread_cancel_state_machine_tracks_enable_disable_and_pending() {
        let process = Process::new(1, 0, 2);
        let state = State::new();
        let self_port = IdentityPort::Thread.as_u64();

        // Not canceled initially
        assert_eq!(pthread_canceled(&process, &state, &mkframe(&[0])), Ok(0));
        // Disable cancellation, then mark canceled
        assert_eq!(pthread_canceled(&process, &state, &mkframe(&[2])), Ok(0));
        assert_eq!(
            pthread_markcancel(&process, &state, &mkframe(&[self_port])),
            Ok(0)
        );
        // Still returns 0 while disabled
        assert_eq!(pthread_canceled(&process, &state, &mkframe(&[0])), Ok(0));
        // Re-enable -> checking pending returns ECANCELED and clears pending
        assert_eq!(pthread_canceled(&process, &state, &mkframe(&[1])), Ok(0));
        assert_eq!(
            pthread_canceled(&process, &state, &mkframe(&[0])),
            Err(Errno::Ecanceled.code())
        );
        assert_eq!(pthread_canceled(&process, &state, &mkframe(&[0])), Ok(0));
    }

    #[test]
    fn mach_eventlink_signal_and_wait_until_wake_and_timeout() {
        let mut host = TestHost::new();
        let process = make_process(&mut host);
        let state = State::new();
        let port = 0x1203u64;

        // NO_WAIT when count == 0 and waiting for > 0 -> OperationTimedOut
        let timed = mach_eventlink_wait_until(
            &process,
            &state,
            &mkframe(&[port, 0, 0, 1, u64::from(MELSW_OPTION_NO_WAIT)]),
        )
        .unwrap();
        assert_eq!(
            (timed >> EVENTLINK_SIGNAL_ERROR_SHIFT) as u32,
            KernReturn::OperationTimedOut.code()
        );

        // Signal from another thread wakes blocked waiter
        std::thread::scope(|scope| {
            let s_ref = &state;
            let waiter = scope.spawn(move || {
                let waiter_proc = Process::new(42, 1, 101);
                mach_eventlink_wait_until(&waiter_proc, s_ref, &mkframe(&[port, 0, 0, 1, 0]))
                    .unwrap()
            });
            std::thread::sleep(Duration::from_millis(10));
            let sig = mach_eventlink_signal(&process, s_ref, &mkframe(&[port, 5])).unwrap();
            assert_eq!(sig & EVENTLINK_SIGNAL_COUNT_MASK, 5);
            let woke = waiter.join().unwrap();
            assert_eq!(woke & EVENTLINK_SIGNAL_COUNT_MASK, 5);
            assert_eq!((woke >> EVENTLINK_SIGNAL_ERROR_SHIFT) as u32, 0);
        });

        // Combined signal_wait_until advances count and returns immediately when signal > wait
        let combined =
            mach_eventlink_signal_wait_until(&process, &state, &mkframe(&[port, 5, 8, 0, 1, 0]))
                .unwrap();
        assert_eq!(combined & EVENTLINK_SIGNAL_COUNT_MASK, 8);
        assert_eq!((combined >> EVENTLINK_SIGNAL_ERROR_SHIFT) as u32, 0);
    }

    #[test]
    fn groups_priority_and_ntp_round_trip() {
        let mut host = TestHost::new();
        // Set groups [100, 200, 300] at non-zero guest address 16
        host.memory[16..20].copy_from_slice(&100u32.to_le_bytes());
        host.memory[20..24].copy_from_slice(&200u32.to_le_bytes());
        host.memory[24..28].copy_from_slice(&300u32.to_le_bytes());
        let process = make_process(&mut host);
        let state = State::new();

        assert_eq!(setgroups(&process, &state, &mkframe(&[3, 16])), Ok(0));
        assert_eq!(getgroups(&process, &state, &mkframe(&[0, 0])), Ok(3));
        assert_eq!(getgroups(&process, &state, &mkframe(&[3, 64])), Ok(3));
        assert_eq!(read_le_u32(&host.memory, 64), 100);
        assert_eq!(read_le_u32(&host.memory, 68), 200);
        assert_eq!(read_le_u32(&host.memory, 72), 300);

        // Groups: setsgroups/getsgroups & setwgroups/getwgroups
        let guid = [0xabu8; 16];
        host.memory[200..216].copy_from_slice(&guid);
        assert_eq!(setsgroups(&process, &state, &mkframe(&[16, 200])), Ok(0));
        host.memory[240..244].copy_from_slice(&32i32.to_le_bytes());
        assert_eq!(getsgroups(&process, &state, &mkframe(&[240, 256])), Ok(0));
        assert_eq!(read_le_i32(&host.memory, 240), 16);
        assert_eq!(&host.memory[256..272], &guid);

        let wguid = [0xcdu8; 16];
        host.memory[300..316].copy_from_slice(&wguid);
        assert_eq!(setwgroups(&process, &state, &mkframe(&[16, 300])), Ok(0));
        host.memory[340..344].copy_from_slice(&32i32.to_le_bytes());
        assert_eq!(getwgroups(&process, &state, &mkframe(&[340, 356])), Ok(0));
        assert_eq!(read_le_i32(&host.memory, 340), 16);
        assert_eq!(&host.memory[356..372], &wguid);

        // Priority clamped to [-20, 20]
        assert_eq!(
            setpriority(&process, &state, &mkframe(&[0, 0, (-50i32) as u64])),
            Ok(0)
        );
        assert_eq!(
            getpriority(&process, &state, &mkframe(&[0, 0])),
            Ok((-20i64) as u64)
        );

        // adjtime + ntp_adjtime + ntp_gettime + bridge remote time
        host.memory[400..408].copy_from_slice(&2i64.to_le_bytes());
        host.memory[408..412].copy_from_slice(&500i32.to_le_bytes());
        assert_eq!(adjtime(&process, &state, &mkframe(&[400, 420])), Ok(0));
        assert_eq!(adjtime(&process, &state, &mkframe(&[0, 420])), Ok(0));
        assert_eq!(read_le_i64(&host.memory, 420), 2);
        assert_eq!(read_le_i32(&host.memory, 428), 500);

        host.memory[500..504].copy_from_slice(&MOD_TAI.to_le_bytes());
        host.memory[548..556].copy_from_slice(&38i64.to_le_bytes());
        assert_eq!(ntp_adjtime(&process, &state, &mkframe(&[500])), Ok(0));

        assert_eq!(ntp_gettime(&process, &state, &mkframe(&[128])), Ok(0));
        assert_eq!(read_le_i64(&host.memory, 128), 1_750_000_000);
        assert_eq!(read_le_i64(&host.memory, 136), 123_456_789);
        assert_eq!(read_le_i64(&host.memory, 160), 38); // updated TAI
        assert_eq!(
            mach_bridge_remote_time(&process, &state, &mkframe(&[0x5555])),
            Ok(0x5555)
        );
    }

    #[test]
    fn sysv_shm_sem_and_msg_round_trip() {
        let mut host = TestHost::new();
        let process = make_process(&mut host);
        let state = State::new();

        // SysV SHM: shmget -> shmat -> shmctl(IPC_STAT) -> shmdt -> shmctl(IPC_RMID)
        let shmid = shmget(
            &process,
            &state,
            &mkframe(&[0x1234, 4096, u64::from(IPC_CREAT | 0o600)]),
        )
        .unwrap();
        let addr = shmat(&process, &state, &mkframe(&[shmid, 0, 0])).unwrap();
        assert_ne!(addr, 0);
        assert_eq!(
            shmctl(&process, &state, &mkframe(&[shmid, IPC_STAT as u64, 256])),
            Ok(0)
        );
        assert_eq!(read_le_u64(&host.memory, 256 + 24), 4096);
        assert_eq!(read_le_u16(&host.memory, 256 + 40), 1); // nattch == 1
        assert_eq!(shmdt(&process, &state, &mkframe(&[addr])), Ok(0));
        assert_eq!(
            shmctl(&process, &state, &mkframe(&[shmid, IPC_RMID as u64, 0])),
            Ok(0)
        );

        // SysV SEM: semget -> semctl(SETVAL) -> semop(-1, +2) -> semctl(GETVAL)
        let semid = semget(
            &process,
            &state,
            &mkframe(&[0x2345, 2, u64::from(IPC_CREAT | 0o600)]),
        )
        .unwrap();
        assert_eq!(
            semctl(
                &process,
                &state,
                &mkframe(&[semid, 0, SEM_SETVAL as u64, 3])
            ),
            Ok(0)
        );
        // sembuf: sem_num=0, sem_op=-2, sem_flg=0
        host.memory[512..514].copy_from_slice(&0u16.to_le_bytes());
        host.memory[514..516].copy_from_slice(&(-2i16).to_le_bytes());
        host.memory[516..518].copy_from_slice(&0i16.to_le_bytes());
        assert_eq!(semop(&process, &state, &mkframe(&[semid, 512, 1])), Ok(0));
        assert_eq!(
            semctl(
                &process,
                &state,
                &mkframe(&[semid, 0, SEM_GETVAL as u64, 0])
            ),
            Ok(1)
        );
        // NOWAIT underflow returns EAGAIN
        assert_eq!(
            {
                host.memory[514..516].copy_from_slice(&(-5i16).to_le_bytes());
                host.memory[516..518].copy_from_slice(&(IPC_NOWAIT as i16).to_le_bytes());
                semop(&process, &state, &mkframe(&[semid, 512, 1]))
            },
            Err(Errno::Eagain.code())
        );

        // SysV MSG: msgget -> msgsnd(type=2, type=1) -> msgrcv(msgtyp=-2 picks lowest=1)
        let msqid = msgget(
            &process,
            &state,
            &mkframe(&[0x3456, u64::from(IPC_CREAT | 0o600)]),
        )
        .unwrap();
        host.memory[600..608].copy_from_slice(&2i64.to_le_bytes());
        host.memory[608..611].copy_from_slice(b"two");
        assert_eq!(
            msgsnd(&process, &state, &mkframe(&[msqid, 600, 3, 0])),
            Ok(0)
        );
        host.memory[640..648].copy_from_slice(&1i64.to_le_bytes());
        host.memory[648..651].copy_from_slice(b"one");
        assert_eq!(
            msgsnd(&process, &state, &mkframe(&[msqid, 640, 3, 0])),
            Ok(0)
        );
        let n = msgrcv(
            &process,
            &state,
            &mkframe(&[msqid, 700, 16, (-2i64) as u64, 0]),
        )
        .unwrap();
        assert_eq!(n, 3);
        assert_eq!(read_le_i64(&host.memory, 700), 1);
        assert_eq!(&host.memory[708..711], b"one");

        // Multiplexer dispatchers: shmsys(3=shmget), semsys(1=semget), msgsys(1=msgget)
        let shmid2 = shmsys(
            &process,
            &state,
            &mkframe(&[3, 0, 1024, u64::from(IPC_CREAT | 0o600)]),
        )
        .unwrap();
        assert_ne!(shmid2, 0);
        let semid2 = semsys(
            &process,
            &state,
            &mkframe(&[1, 0, 1, u64::from(IPC_CREAT | 0o600)]),
        )
        .unwrap();
        assert_ne!(semid2, 0);
        let msqid2 = msgsys(
            &process,
            &state,
            &mkframe(&[1, 0, u64::from(IPC_CREAT | 0o600)]),
        )
        .unwrap();
        assert_ne!(msqid2, 0);
    }

    #[test]
    fn posix_aio_read_write_fsync_error_return_and_lio_listio() {
        let mut host = TestHost::new();
        let process = make_process(&mut host);
        let fd = process.files.insert(77).unwrap() as i32;
        let state = State::new();

        // Build aiocb at guest addr 1024: read 9 bytes at offset 6 into guest addr 1200
        let aiocb_read = 1024u64;
        host.memory[1024..1028].copy_from_slice(&fd.to_le_bytes());
        host.memory[1032..1040].copy_from_slice(&6i64.to_le_bytes());
        host.memory[1040..1048].copy_from_slice(&1200u64.to_le_bytes());
        host.memory[1048..1056].copy_from_slice(&9u64.to_le_bytes());

        assert_eq!(aio_read(&process, &state, &mkframe(&[aiocb_read])), Ok(0));
        assert_eq!(aio_error(&process, &state, &mkframe(&[aiocb_read])), Ok(0));
        assert_eq!(
            aio_cancel(&process, &state, &mkframe(&[fd as u64, aiocb_read])),
            Ok(AIO_ALLDONE)
        );
        assert_eq!(aio_return(&process, &state, &mkframe(&[aiocb_read])), Ok(9));
        assert_eq!(&host.memory[1200..1209], b"Harmonios");
        // Second aio_return on same aiocb returns EINVAL
        assert_eq!(
            aio_return(&process, &state, &mkframe(&[aiocb_read])),
            Err(Errno::Einval.code())
        );

        // aio_write at offset 0: write "Hi!!!" (5 bytes)
        let aiocb_write = 1400u64;
        host.memory[1500..1505].copy_from_slice(b"Hi!!!");
        host.memory[1400..1404].copy_from_slice(&fd.to_le_bytes());
        host.memory[1408..1416].copy_from_slice(&0i64.to_le_bytes());
        host.memory[1416..1424].copy_from_slice(&1500u64.to_le_bytes());
        host.memory[1424..1432].copy_from_slice(&5u64.to_le_bytes());
        assert_eq!(aio_write(&process, &state, &mkframe(&[aiocb_write])), Ok(0));
        assert_eq!(
            aio_return(&process, &state, &mkframe(&[aiocb_write])),
            Ok(5)
        );
        assert_eq!(&host.file_data[0..5], b"Hi!!!");

        // aio_fsync
        assert_eq!(
            aio_fsync(
                &process,
                &state,
                &mkframe(&[DARWIN_O_SYNC as u64, aiocb_write])
            ),
            Ok(0)
        );
        assert_eq!(
            aio_return(&process, &state, &mkframe(&[aiocb_write])),
            Ok(0)
        );
        assert_eq!(host.synced_fds, vec![77]);

        // lio_listio with LIO_READ at offset 0 (5 bytes -> "Hi!!!")
        let aiocb_lio = 2000u64;
        host.memory[2000..2004].copy_from_slice(&fd.to_le_bytes());
        host.memory[2008..2016].copy_from_slice(&0i64.to_le_bytes());
        host.memory[2016..2024].copy_from_slice(&2200u64.to_le_bytes());
        host.memory[2024..2032].copy_from_slice(&5u64.to_le_bytes());
        host.memory[2072..2076].copy_from_slice(&LIO_READ.to_le_bytes());
        host.memory[2100..2108].copy_from_slice(&aiocb_lio.to_le_bytes());
        assert_eq!(
            lio_listio(&process, &state, &mkframe(&[LIO_WAIT as u64, 2100, 1, 0])),
            Ok(0)
        );
        assert_eq!(aio_return(&process, &state, &mkframe(&[aiocb_lio])), Ok(5));
        assert_eq!(&host.memory[2200..2205], b"Hi!!!");

        // aio_readv with two iovecs (2 + 3 = 5 bytes from offset 0) + aio_suspend
        host.memory[2400..2408].copy_from_slice(&2600u64.to_le_bytes());
        host.memory[2408..2416].copy_from_slice(&2u64.to_le_bytes());
        host.memory[2416..2424].copy_from_slice(&2610u64.to_le_bytes());
        host.memory[2424..2432].copy_from_slice(&3u64.to_le_bytes());
        let aiocb_rv = 2500u64;
        host.memory[2500..2504].copy_from_slice(&fd.to_le_bytes());
        host.memory[2508..2516].copy_from_slice(&0i64.to_le_bytes());
        host.memory[2516..2524].copy_from_slice(&2400u64.to_le_bytes());
        host.memory[2524..2532].copy_from_slice(&2u64.to_le_bytes());
        assert_eq!(aio_readv(&process, &state, &mkframe(&[aiocb_rv])), Ok(0));
        host.memory[2700..2708].copy_from_slice(&aiocb_rv.to_le_bytes());
        assert_eq!(
            aio_suspend(&process, &state, &mkframe(&[2700, 1, 0])),
            Ok(0)
        );
        assert_eq!(aio_return(&process, &state, &mkframe(&[aiocb_rv])), Ok(5));
        assert_eq!(&host.memory[2600..2602], b"Hi");
        assert_eq!(&host.memory[2610..2613], b"!!!");
    }
}
