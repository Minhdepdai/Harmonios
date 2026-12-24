use crate::darwin::abi::{IdentityPort, KernReturn, MachMsgReturn, MPO_INSERT_SEND_RIGHT};
use crate::darwin::vpm_proc;
use crate::darwin::{DynamicThreadState, Process, TrapFrame};
use crate::mig::decoder::{MachDescriptor, MigDecoder, PortDisposition};
use crate::mig::encoder::MigEncoder;
use crate::mig::ids::{
    MachMsgDescriptorType, MigSubsystemId, SchedulingPolicy, TaskFlavor, TaskInfoFlavor,
    TaskRoutine, TaskSpecialPort, ThreadStateFlavor,
};
use crate::mig::message::{MachMessage, MigReply};
use crate::mig::registry::MigSubsystem;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct TaskExceptionEntry {
    mask: u32,
    port: u32,
    behavior: u32,
    flavor: u32,
}

#[derive(Clone, Debug)]
struct TaskMigState {
    resource_notify_port: u32,
    extra_special_ports: HashMap<u32, u32>,
    voucher_port: u32,
    exception_ports: Vec<TaskExceptionEntry>,
    exc_guard_behavior: u32,
    affinity_tag: u32,
    flags: u32,
    dyld_all_image_info_addr: u64,
    dyld_all_image_info_size: u64,
    dyld_all_image_info_format: u32,
    power_info: [u32; 12],
    security_config: u32,
    ipc_space_policy: u32,
    policy: u32,
    policy_base: Vec<u32>,
    policy_limit: Vec<u32>,
    policy_flavors: HashMap<u32, Vec<u32>>,
    phys_footprint_limit: i32,
    corpse_forking_behavior: u32,
}

impl Default for TaskMigState {
    fn default() -> Self {
        Self {
            resource_notify_port: 0,
            extra_special_ports: HashMap::new(),
            voucher_port: 0,
            exception_ports: Vec::new(),
            exc_guard_behavior: 0,
            affinity_tag: 0,
            flags: 0x3,
            dyld_all_image_info_addr: 0,
            dyld_all_image_info_size: 0,
            dyld_all_image_info_format: 1,
            power_info: [0; 12],
            security_config: 0,
            ipc_space_policy: 0,
            policy: SchedulingPolicy::Timeshare.raw(),
            policy_base: Vec::new(),
            policy_limit: Vec::new(),
            policy_flavors: HashMap::new(),
            phys_footprint_limit: -1,
            corpse_forking_behavior: 0,
        }
    }
}

type TaskStateKey = (u32, usize);

fn task_state_map() -> &'static Mutex<HashMap<TaskStateKey, TaskMigState>> {
    static TASK_STATE: OnceLock<Mutex<HashMap<TaskStateKey, TaskMigState>>> = OnceLock::new();
    TASK_STATE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn task_state_key(_process: &Process, target_pid: u32) -> TaskStateKey {
    (target_pid, 0)
}

fn with_task_state<R>(process: &Process, target_pid: u32, f: impl FnOnce(&TaskMigState) -> R) -> R {
    let key = task_state_key(process, target_pid);
    let map = task_state_map().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(state) = map.get(&key) {
        f(state)
    } else {
        let default_state = TaskMigState::default();
        f(&default_state)
    }
}

fn with_task_state_mut<R>(
    process: &Process,
    target_pid: u32,
    f: impl FnOnce(&mut TaskMigState) -> R,
) -> R {
    let key = task_state_key(process, target_pid);
    let mut map = task_state_map().lock().unwrap_or_else(|e| e.into_inner());
    let entry = map.entry(key).or_default();
    f(entry)
}

fn apply_exception_ports(
    entries: &mut Vec<TaskExceptionEntry>,
    mask: u32,
    port: u32,
    behavior: u32,
    flavor: u32,
) {
    for entry in entries.iter_mut() {
        entry.mask &= !mask;
    }
    entries.retain(|e| e.mask != 0);
    if port != 0 && mask != 0 {
        if let Some(existing) = entries
            .iter_mut()
            .find(|e| e.port == port && e.behavior == behavior && e.flavor == flavor)
        {
            existing.mask |= mask;
        } else if entries.len() < 32 {
            entries.push(TaskExceptionEntry {
                mask,
                port,
                behavior,
                flavor,
            });
        }
    }
}

fn matching_exception_ports(entries: &[TaskExceptionEntry], mask: u32) -> Vec<TaskExceptionEntry> {
    entries
        .iter()
        .filter_map(|e| {
            let matched = e.mask & mask;
            (matched != 0).then_some(TaskExceptionEntry {
                mask: matched,
                port: e.port,
                behavior: e.behavior,
                flavor: e.flavor,
            })
        })
        .take(32)
        .collect()
}

pub struct TaskSubsystem;

impl TaskSubsystem {
    fn encode_zeroed_info(rcv_cap: u32, count: u32, words: u32) -> MigReply {
        if count < words {
            return MigReply::kern_return(KernReturn::InvalidArgument);
        }
        let reply_size = 40 + words * 4;
        if rcv_cap < reply_size {
            return MigReply::msg_status(MachMsgReturn::RcvTooLarge);
        }
        let mut reply = vec![0u8; reply_size as usize];
        MigEncoder::write_ndr(&mut reply, 24);
        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
        MigEncoder::write_word(&mut reply, 36, words);
        MigReply::LargeBuffer {
            bytes: reply,
            complex: false,
        }
    }

    fn encode_u32_info(rcv_cap: u32, count: u32, value: u32) -> MigReply {
        if count < 1 {
            return MigReply::kern_return(KernReturn::InvalidArgument);
        }
        if rcv_cap < 44 {
            return MigReply::msg_status(MachMsgReturn::RcvTooLarge);
        }
        let mut reply = [0u8; 72];
        MigEncoder::write_ndr(&mut reply, 24);
        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
        MigEncoder::write_word(&mut reply, 36, 1);
        MigEncoder::write_word(&mut reply, 40, value);
        MigReply::Buffer {
            bytes: reply,
            size: 44,
            complex: false,
        }
    }

    fn encode_exception_ports_reply(
        process: &Process,
        rcv_cap: u32,
        entries: &[TaskExceptionEntry],
    ) -> MigReply {
        let n = entries.len().min(32);
        let reply_size = 424 + n * 12;
        if rcv_cap < reply_size as u32 {
            return MigReply::msg_status(MachMsgReturn::RcvTooLarge);
        }
        let mut reply = vec![0u8; reply_size];
        MigEncoder::write_word(&mut reply, 24, 32);
        for (i, entry) in entries[..n].iter().enumerate() {
            if entry.port != 0 {
                let _ = process.ports.acquire_send(entry.port);
            }
            MigEncoder::write_port_descriptor(
                &mut reply,
                28 + i * 12,
                entry.port,
                PortDisposition::MoveSend,
            );
        }
        MigEncoder::write_ndr(&mut reply, 412);
        MigEncoder::write_word(&mut reply, 420, n as u32);
        for (i, entry) in entries[..n].iter().enumerate() {
            MigEncoder::write_word(&mut reply, 424 + i * 4, entry.mask);
            MigEncoder::write_word(&mut reply, 424 + n * 4 + i * 4, entry.behavior);
            MigEncoder::write_word(&mut reply, 424 + n * 8 + i * 4, entry.flavor);
        }
        MigReply::LargeBuffer {
            bytes: reply,
            complex: true,
        }
    }

    fn encode_exception_ports_info_reply(
        rcv_cap: u32,
        entries: &[TaskExceptionEntry],
    ) -> MigReply {
        let n = entries.len().min(32);
        let reply_size = 40 + n * 20;
        if rcv_cap < reply_size as u32 {
            return MigReply::msg_status(MachMsgReturn::RcvTooLarge);
        }
        let mut reply = vec![0u8; reply_size];
        MigEncoder::write_ndr(&mut reply, 24);
        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
        MigEncoder::write_word(&mut reply, 36, n as u32);
        for (i, entry) in entries[..n].iter().enumerate() {
            MigEncoder::write_word(&mut reply, 40 + i * 4, entry.mask);
            MigEncoder::write_word(&mut reply, 40 + n * 4 + i * 8, entry.port);
            MigEncoder::write_word(&mut reply, 40 + n * 4 + i * 8 + 4, entry.port);
            MigEncoder::write_word(&mut reply, 40 + n * 12 + i * 4, entry.behavior);
            MigEncoder::write_word(&mut reply, 40 + n * 16 + i * 4, entry.flavor);
        }
        MigReply::LargeBuffer {
            bytes: reply,
            complex: false,
        }
    }
}

impl MigSubsystem for TaskSubsystem {
    fn subsystem_id(&self) -> u32 {
        MigSubsystemId::Task.raw()
    }

    fn can_handle(&self, id: u32) -> bool {
        TaskRoutine::from_raw(id).is_some()
    }

    fn dispatch(
        &self,
        process: &Process,
        frame: &TrapFrame,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        let routine = TaskRoutine::from_raw(request.id)?;
        let remote_task_pid = if request.remote == IdentityPort::Task.raw() {
            Some(process.pid)
        } else {
            process.mach_hub.pid_for_task_port(process.pid, request.remote)
        };
        if remote_task_pid.is_none()
            && !(routine == TaskRoutine::IdentityTokenGetTaskPort
                && process.ports.has_receive(request.remote))
        {
            return None;
        }
        let target_pid = remote_task_pid.unwrap_or(process.pid);
        let rcv_cap = frame.arguments[6] as u32;
        match routine {
            TaskRoutine::IdentityTokenGetTaskPort => {
                if request.size != 36 || request.is_complex() || !request.has_ndr_at(24) {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let flavor = TaskFlavor::from_raw(request.word(32)?);
                if !process.ports.has_receive(request.remote)
                    || flavor != Some(TaskFlavor::Control)
                {
                    return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                }
                if !process.ports.acquire_send(IdentityPort::Task.raw()) {
                    return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                }
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_port_descriptor(
                    &mut reply,
                    28,
                    IdentityPort::Task.raw(),
                    PortDisposition::MoveSend,
                );
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: true,
                })
            }
            TaskRoutine::CreateIdentityToken => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let token = match process.ports.construct(MPO_INSERT_SEND_RIGHT) {
                    Ok(token) => token,
                    Err(error) => return Some(MigReply::failure(error)),
                };
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_port_descriptor(
                    &mut reply,
                    28,
                    token,
                    PortDisposition::MoveSend,
                );
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: true,
                })
            }
            TaskRoutine::Threads => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::Failure))
            }
            TaskRoutine::Info => {
                if request.size != 40 || !request.has_ndr_at(24) {
                    return None;
                }
                let Some(flavor) = TaskInfoFlavor::from_raw(request.word(32)?) else {
                    return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                };
                let count = request.word(36)?;
                match flavor {
                    TaskInfoFlavor::AbsoluteTime | TaskInfoFlavor::Events => {
                        Some(Self::encode_zeroed_info(rcv_cap, count, 8))
                    }
                    TaskInfoFlavor::ThreadTimes => {
                        Some(Self::encode_zeroed_info(rcv_cap, count, 4))
                    }
                    TaskInfoFlavor::TaskBasic32 | TaskInfoFlavor::TaskBasic2_32 => {
                        const WORDS: u32 = 8;
                        const REPLY_SIZE: u32 = 40 + WORDS * 4;
                        if count < WORDS {
                            return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                        }
                        if rcv_cap < REPLY_SIZE {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let policy = with_task_state(process, target_pid, |s| s.policy);
                        let mut reply = [0u8; 72];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, WORDS);
                        MigEncoder::write_word(&mut reply, 44, 512 * 1024 * 1024);
                        MigEncoder::write_word(&mut reply, 48, 128 * 1024 * 1024);
                        MigEncoder::write_word(&mut reply, 68, policy);
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: REPLY_SIZE as usize,
                            complex: false,
                        })
                    }
                    TaskInfoFlavor::TaskBasic64 | TaskInfoFlavor::TaskBasic64_2 => {
                        const BASIC64_WORDS: u32 = 10;
                        const REPLY_SIZE: u32 = 40 + BASIC64_WORDS * 4;
                        if count < BASIC64_WORDS {
                            return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                        }
                        if rcv_cap < REPLY_SIZE {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let policy = with_task_state(process, target_pid, |s| s.policy);
                        let mut reply = vec![0u8; REPLY_SIZE as usize];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, BASIC64_WORDS);
                        MigEncoder::write_quad(&mut reply, 44, 512 * 1024 * 1024);
                        MigEncoder::write_quad(&mut reply, 52, 128 * 1024 * 1024);
                        MigEncoder::write_word(&mut reply, 76, policy);
                        Some(MigReply::LargeBuffer {
                            bytes: reply,
                            complex: false,
                        })
                    }
                    TaskInfoFlavor::KernelMemory => {
                        Some(Self::encode_zeroed_info(rcv_cap, count, 4))
                    }
                    TaskInfoFlavor::SchedTimeshare
                    | TaskInfoFlavor::SchedRr
                    | TaskInfoFlavor::SchedFifo
                    | TaskInfoFlavor::Sched => {
                        if count < 5 {
                            return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                        }
                        const WORDS: u32 = 5;
                        const REPLY_SIZE: u32 = 40 + WORDS * 4;
                        if rcv_cap < REPLY_SIZE {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let (base, limit) = with_task_state(process, target_pid, |s| {
                            (s.policy_base.clone(), s.policy_limit.clone())
                        });
                        let mut reply = vec![0u8; REPLY_SIZE as usize];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, WORDS);
                        MigEncoder::write_word(&mut reply, 40, limit.first().copied().unwrap_or(63));
                        MigEncoder::write_word(&mut reply, 44, base.first().copied().unwrap_or(31));
                        for (i, &w) in base.iter().skip(1).take(3).enumerate() {
                            MigEncoder::write_word(&mut reply, 48 + i * 4, w);
                        }
                        Some(MigReply::LargeBuffer {
                            bytes: reply,
                            complex: false,
                        })
                    }
                    TaskInfoFlavor::SecurityToken => {
                        const WORDS: u32 = 2;
                        const REPLY_SIZE: u32 = 40 + WORDS * 4;
                        if count < WORDS {
                            return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                        }
                        if rcv_cap < REPLY_SIZE {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let (euid, egid) = if target_pid != process.pid {
                            let Some(snap) = vpm_proc::snapshot_pid(target_pid) else {
                                return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                            };
                            (snap.cred.euid, snap.cred.egid)
                        } else {
                            let c = vpm_proc::cred_of(process);
                            (c.euid, c.egid)
                        };
                        let mut reply = [0u8; 72];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, WORDS);
                        MigEncoder::write_word(&mut reply, 40, euid);
                        MigEncoder::write_word(&mut reply, 44, egid);
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: REPLY_SIZE as usize,
                            complex: false,
                        })
                    }
                    TaskInfoFlavor::AuditToken => {
                        const TOKEN_WORDS: u32 = 8;
                        const REPLY_SIZE: u32 = 40 + TOKEN_WORDS * 4;
                        if count < TOKEN_WORDS {
                            return None;
                        }
                        if rcv_cap < REPLY_SIZE {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut reply = [0u8; 72];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, TOKEN_WORDS);
                        let token = if target_pid != process.pid {
                            let Some(snap) = vpm_proc::snapshot_pid(target_pid) else {
                                return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                            };
                            [
                                u32::MAX,
                                snap.cred.euid,
                                snap.cred.egid,
                                snap.cred.ruid,
                                snap.cred.rgid,
                                target_pid,
                                snap.asid as u32,
                                1,
                            ]
                        } else {
                            let c = vpm_proc::cred_of(process);
                            [
                                u32::MAX,
                                c.euid,
                                c.egid,
                                c.ruid,
                                c.rgid,
                                process.pid,
                                vpm_proc::asid_of_pid(process.pid) as u32,
                                1,
                            ]
                        };
                        for (index, value) in token.into_iter().enumerate() {
                            MigEncoder::write_word(&mut reply, 40 + index * 4, value);
                        }
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: REPLY_SIZE as usize,
                            complex: false,
                        })
                    }
                    TaskInfoFlavor::AffinityTag => {
                        let tag = with_task_state(process, target_pid, |s| s.affinity_tag);
                        Some(Self::encode_u32_info(rcv_cap, count, tag))
                    }
                    TaskInfoFlavor::SecurityConfig => {
                        let cfg = with_task_state(process, target_pid, |s| s.security_config);
                        Some(Self::encode_u32_info(rcv_cap, count, cfg))
                    }
                    TaskInfoFlavor::IpcSpacePolicy => {
                        let pol = with_task_state(process, target_pid, |s| s.ipc_space_policy);
                        Some(Self::encode_u32_info(rcv_cap, count, pol))
                    }
                    TaskInfoFlavor::Dyld => {
                        const WORDS: u32 = 5;
                        const REPLY_SIZE: u32 = 40 + WORDS * 4;
                        if count < WORDS {
                            return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                        }
                        if rcv_cap < REPLY_SIZE {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let (addr, size, fmt) = with_task_state(process, target_pid, |s| {
                            (
                                s.dyld_all_image_info_addr,
                                s.dyld_all_image_info_size,
                                s.dyld_all_image_info_format,
                            )
                        });
                        let mut reply = [0u8; 72];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, WORDS);
                        MigEncoder::write_quad(&mut reply, 40, addr);
                        MigEncoder::write_quad(&mut reply, 48, size);
                        MigEncoder::write_word(&mut reply, 56, fmt);
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: REPLY_SIZE as usize,
                            complex: false,
                        })
                    }
                    TaskInfoFlavor::Extmod => Some(Self::encode_zeroed_info(rcv_cap, count, 20)),
                    TaskInfoFlavor::MachTaskBasic => {
                        const BASIC_WORDS: u32 = 12;
                        const REPLY_SIZE: u32 = 40 + BASIC_WORDS * 4;
                        if count < BASIC_WORDS {
                            return None;
                        }
                        if rcv_cap < REPLY_SIZE {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let policy = with_task_state(process, target_pid, |s| s.policy);
                        let mut reply = vec![0u8; REPLY_SIZE as usize];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, BASIC_WORDS);
                        MigEncoder::write_quad(&mut reply, 40, 512 * 1024 * 1024);
                        MigEncoder::write_quad(&mut reply, 48, 128 * 1024 * 1024);
                        MigEncoder::write_quad(&mut reply, 56, 128 * 1024 * 1024);
                        MigEncoder::write_word(&mut reply, 80, policy);
                        Some(MigReply::LargeBuffer {
                            bytes: reply,
                            complex: false,
                        })
                    }
                    TaskInfoFlavor::Power => {
                        const WORDS: u32 = 12;
                        const REPLY_SIZE: u32 = 40 + WORDS * 4;
                        if count < WORDS {
                            return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                        }
                        if rcv_cap < REPLY_SIZE {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let power = with_task_state(process, target_pid, |s| s.power_info);
                        let mut reply = vec![0u8; REPLY_SIZE as usize];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, WORDS);
                        for (i, w) in power.into_iter().enumerate() {
                            MigEncoder::write_word(&mut reply, 40 + i * 4, w);
                        }
                        Some(MigReply::LargeBuffer {
                            bytes: reply,
                            complex: false,
                        })
                    }
                    TaskInfoFlavor::PowerV2 => {
                        let words = count.min(24);
                        if words < 12 {
                            return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                        }
                        let reply_size = 40 + words * 4;
                        if rcv_cap < reply_size {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let power = with_task_state(process, target_pid, |s| s.power_info);
                        let mut reply = vec![0u8; reply_size as usize];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, words);
                        for (i, w) in power.into_iter().enumerate() {
                            MigEncoder::write_word(&mut reply, 40 + i * 4, w);
                        }
                        Some(MigReply::LargeBuffer {
                            bytes: reply,
                            complex: false,
                        })
                    }
                    TaskInfoFlavor::TaskVmInfo
                    | TaskInfoFlavor::TaskVmInfoPurgeable
                    | TaskInfoFlavor::TaskVmInfoPurgeableAccount => {
                        const MAX_VM_WORDS: u32 = 96;
                        let words = count.min(MAX_VM_WORDS);
                        if words < 8 {
                            return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                        }
                        let reply_size = 40 + words * 4;
                        if rcv_cap < reply_size {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let limit_mb =
                            with_task_state(process, target_pid, |s| s.phys_footprint_limit);
                        let limit_bytes = if limit_mb >= 0 {
                            (limit_mb as u64).saturating_mul(1024 * 1024)
                        } else {
                            2 * 1024 * 1024 * 1024
                        };
                        let mut reply = vec![0u8; reply_size as usize];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, words);
                        MigEncoder::write_quad(&mut reply, 40, 512 * 1024 * 1024);
                        MigEncoder::write_word(&mut reply, 48, 64);
                        MigEncoder::write_word(&mut reply, 52, 16384);
                        MigEncoder::write_quad(&mut reply, 56, 128 * 1024 * 1024);
                        MigEncoder::write_quad(&mut reply, 64, 128 * 1024 * 1024);
                        if words * 4 >= 168 {
                            MigEncoder::write_quad(&mut reply, 40 + 160, 128 * 1024 * 1024);
                        }
                        if words * 4 >= 232 {
                            MigEncoder::write_quad(&mut reply, 40 + 224, limit_bytes);
                        }
                        Some(MigReply::LargeBuffer {
                            bytes: reply,
                            complex: false,
                        })
                    }
                    TaskInfoFlavor::Flags => {
                        let flags = with_task_state(process, target_pid, |s| s.flags);
                        Some(Self::encode_u32_info(rcv_cap, count, flags))
                    }
                    TaskInfoFlavor::VmSharedCache | TaskInfoFlavor::SharedRegion => {
                        const WORDS: u32 = 4;
                        const REPLY_SIZE: u32 = 40 + WORDS * 4;
                        if count < WORDS {
                            return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                        }
                        if rcv_cap < REPLY_SIZE {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut reply = [0u8; 72];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, WORDS);
                        MigEncoder::write_quad(&mut reply, 40, process.shared_region_base);
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: REPLY_SIZE as usize,
                            complex: false,
                        })
                    }
                    TaskInfoFlavor::TraceMemory
                    | TaskInfoFlavor::WaitState
                    | TaskInfoFlavor::DebugInfoInternal => {
                        Some(MigReply::kern_return(KernReturn::NotSupported))
                    }
                }
            }
            TaskRoutine::ThreadCreate => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let Some(thread) = process.thread_objects.create(process) else {
                    return Some(MigReply::kern_return(KernReturn::ResourceShortage));
                };
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_port_descriptor(
                    &mut reply,
                    28,
                    thread,
                    PortDisposition::MoveSend,
                );
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: true,
                })
            }
            TaskRoutine::ThreadCreateRunning => {
                if request.size != 312
                    || request.is_complex()
                    || !request.has_ndr_at(24)
                    || ThreadStateFlavor::from_raw(request.word(32)?)
                        != Some(ThreadStateFlavor::ArmThreadState64)
                    || request.word(36)? != 68
                {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mut state = DynamicThreadState::default();
                for (index, value) in state.x.iter_mut().enumerate() {
                    *value = request.quad(40 + index * 8)?;
                }
                state.fp = request.quad(272)?;
                state.lr = request.quad(280)?;
                state.sp = request.quad(288)?;
                state.pc = request.quad(296)?;
                state.cpsr = request.word(304)?;
                state.flags = request.word(308)?;
                let Some(validate) = process.validate_dynamic_thread else {
                    return Some(MigReply::kern_return(KernReturn::NotSupported));
                };
                let error =
                    unsafe { validate(process.host_context, state.pc, state.sp, state.flags) };
                if error != KernReturn::Success.code() {
                    return Some(MigReply::failure(error));
                }
                let Some(thread) = process.thread_objects.create_running(process, state) else {
                    return Some(MigReply::kern_return(KernReturn::ResourceShortage));
                };
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_port_descriptor(
                    &mut reply,
                    28,
                    thread,
                    PortDisposition::MoveSend,
                );
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: true,
                })
            }
            TaskRoutine::GetSpecialPort => {
                if request.is_complex() {
                    return None;
                }
                let which_port = if request.size == 36 && request.has_ndr_at(24) {
                    request.word(32)?
                } else if request.size == 36 && request.word(24)? == 1 && request.word(32)? == 0 {
                    request.word(28)?
                } else {
                    return None;
                };
                if which_port < 64 {
                    process
                        .task_special_port_requests
                        .fetch_or(1u64 << which_port, Ordering::Acquire);
                }
                let special = match TaskSpecialPort::from_raw(which_port) {
                    Some(sp) => sp,
                    None if (1..16).contains(&which_port) => {
                        if rcv_cap < 40 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut port = with_task_state(process, target_pid, |s| {
                            s.extra_special_ports.get(&which_port).copied().unwrap_or(0)
                        });
                        if port != 0 && !process.ports.acquire_send(port) {
                            port = 0;
                        }
                        let mut reply = [0u8; 72];
                        MigEncoder::write_word(&mut reply, 24, 1);
                        MigEncoder::write_port_descriptor(
                            &mut reply,
                            28,
                            port,
                            PortDisposition::MoveSend,
                        );
                        return Some(MigReply::Buffer {
                            bytes: reply,
                            size: 40,
                            complex: true,
                        });
                    }
                    None => return None,
                };
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let (service, disposition) = match special {
                    TaskSpecialPort::Kernel
                    | TaskSpecialPort::Name
                    | TaskSpecialPort::Inspect
                    | TaskSpecialPort::Read => {
                        let task = IdentityPort::Task.raw();
                        if !process.ports.acquire_send(task) {
                            return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                        }
                        (task, PortDisposition::MoveSend)
                    }
                    TaskSpecialPort::Host => {
                        let host = IdentityPort::Host.raw();
                        if !process.ports.acquire_send(host) {
                            return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                        }
                        (host, PortDisposition::MoveSend)
                    }
                    TaskSpecialPort::Bootstrap => {
                        let mut port = process.bootstrap_port.load(Ordering::Acquire);
                        if port == 0 && process.pid != 1 {
                            if let Some(gid) = vpm_proc::default_bootstrap_gid() {
                                if let Some(local) =
                                    process.mach_hub.import_port_from_spawn(process, gid)
                                {
                                    process.bootstrap_port.store(local, Ordering::Release);
                                    port = local;
                                }
                            } else if let Some(local) = process
                                .mach_hub
                                .lookup_service(process, "com.apple.xpc.launchd.bootstrap")
                            {
                                process.bootstrap_port.store(local, Ordering::Release);
                                port = local;
                            }
                        }
                        if std::env::var_os("HM_TRACE_BOOTSTRAP").is_some() {
                            eprintln!(
                                "[task] pid={} GetSpecialPort(Bootstrap) -> {port:#x}",
                                process.pid
                            );
                        }
                        if port == 0 {
                            // XNU starts PID 1 (`/sbin/launchd`) with `TASK_BOOTSTRAP_PORT == MACH_PORT_NULL`;
                            // `_libxpc_initializer` checks `bootstrap_port == 0` to detect PID 1!
                            (0, PortDisposition::MoveSend)
                        } else {
                            if !process.ports.acquire_send(port) {
                                return Some(MigReply::msg_status(
                                    MachMsgReturn::SendInvalidDest,
                                ));
                            }
                            (port, PortDisposition::MoveSend)
                        }
                    }
                    TaskSpecialPort::DebugControl => {
                        let port = process.debug_control_port.load(Ordering::Acquire);
                        if port != 0 && process.ports.acquire_send(port) {
                            (port, PortDisposition::MoveSend)
                        } else {
                            (0, PortDisposition::MoveSend)
                        }
                    }
                    TaskSpecialPort::RenderServer => {
                        let port = process.render_server_port.load(Ordering::Acquire);
                        if port != 0 && process.ports.acquire_send(port) {
                            (port, PortDisposition::MoveSend)
                        } else {
                            (0, PortDisposition::MoveSend)
                        }
                    }
                    TaskSpecialPort::ResourceNotify => {
                        let port =
                            with_task_state(process, target_pid, |s| s.resource_notify_port);
                        if port != 0 && process.ports.acquire_send(port) {
                            (port, PortDisposition::MoveSend)
                        } else {
                            (0, PortDisposition::MoveSend)
                        }
                    }
                };
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_port_descriptor(&mut reply, 28, service, disposition);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: true,
                })
            }
            TaskRoutine::SetSpecialPort => {
                let desc_word = request.word(36)?;
                let disp = PortDisposition::from_raw((desc_word >> 16) & 0xff);
                if request.size != 52
                    || request.word(24)? != 1
                    || !matches!(
                        disp,
                        Some(
                            PortDisposition::CopySend
                                | PortDisposition::MakeSend
                                | PortDisposition::MoveSend
                        )
                    )
                    || MachMsgDescriptorType::from_raw(desc_word >> 24)
                        != Some(MachMsgDescriptorType::Port)
                    || !request.has_ndr_at(40)
                {
                    return None;
                }
                let raw_which = request.word(48)?;
                let Some(which) = TaskSpecialPort::from_raw(raw_which) else {
                    if (1..16).contains(&raw_which) {
                        if rcv_cap < 36 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let port = request.word(28)? & 0x0fff_ffff;
                        with_task_state_mut(process, target_pid, |s| {
                            s.extra_special_ports.insert(raw_which, port);
                        });
                        return Some(MigReply::kern_return(KernReturn::Success));
                    }
                    return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                };
                let port = request.word(28)? & 0x0fff_ffff;
                if port != 0 {
                    if disp == Some(PortDisposition::MakeSend) {
                        if !process.ports.has_receive(port)
                            || (!process.ports.has_send(port) && !process.ports.acquire_send(port))
                        {
                            return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                        }
                    } else if !process.ports.has_send(port) {
                        return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                    }
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                match which {
                    TaskSpecialPort::DebugControl => {
                        process.debug_control_port.store(port, Ordering::Release);
                        Some(MigReply::kern_return(KernReturn::Success))
                    }
                    TaskSpecialPort::Bootstrap => {
                        if target_pid != process.pid {
                            let gid = (port != 0)
                                .then(|| process.mach_hub.export_port_for_spawn(process, port))
                                .flatten();
                            if process.pid == 1 && gid.is_some() && vpm_proc::default_bootstrap_gid().is_none() {
                                vpm_proc::set_default_bootstrap_gid(gid);
                                #[cfg(unix)]
                                if let Some(transport) = crate::mach_hub::ipc_transport() {
                                    let _ = transport.register_service(
                                        1,
                                        "com.apple.xpc.launchd.bootstrap",
                                        &format!("port:{port:#x}"),
                                    );
                                }
                            }
                            vpm_proc::set_pending_bootstrap_gid(target_pid, gid);
                        } else {
                            process.bootstrap_port.store(port, Ordering::Release);
                            if port != 0 {
                                let gid = process.mach_hub.export_port_for_spawn(process, port);
                                if process.pid == 1 {
                                    vpm_proc::set_default_bootstrap_gid(gid);
                                    #[cfg(unix)]
                                    if let Some(transport) = crate::mach_hub::ipc_transport() {
                                        let _ = transport.register_service(
                                            1,
                                            "com.apple.xpc.launchd.bootstrap",
                                            &format!("port:{port:#x}"),
                                        );
                                    }
                                }
                            }
                        }
                        if std::env::var_os("HM_TRACE_BOOTSTRAP").is_some() {
                            eprintln!(
                                "[task] pid={} SetSpecialPort(Bootstrap, target={target_pid}, port={port:#x})",
                                process.pid
                            );
                        }
                        Some(MigReply::kern_return(KernReturn::Success))
                    }
                    TaskSpecialPort::RenderServer => {
                        process.render_server_port.store(port, Ordering::Release);
                        Some(MigReply::kern_return(KernReturn::Success))
                    }
                    TaskSpecialPort::ResourceNotify => {
                        with_task_state_mut(process, target_pid, |s| {
                            s.resource_notify_port = port;
                        });
                        Some(MigReply::kern_return(KernReturn::Success))
                    }
                    TaskSpecialPort::Kernel
                    | TaskSpecialPort::Host
                    | TaskSpecialPort::Name
                    | TaskSpecialPort::Inspect
                    | TaskSpecialPort::Read => {
                        Some(MigReply::kern_return(KernReturn::InvalidArgument))
                    }
                }
            }
            TaskRoutine::SetExceptionPorts => {
                if request.size != 60
                    || !request.is_complex()
                    || request.word(24)? != 1
                    || !request.has_ndr_at(40)
                {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let port = request.word(28)? & 0x0fff_ffff;
                let mask = request.word(48)?;
                let behavior = request.word(52)?;
                let flavor = request.word(56)?;
                with_task_state_mut(process, target_pid, |s| {
                    apply_exception_ports(&mut s.exception_ports, mask, port, behavior, flavor);
                });
                Some(MigReply::kern_return(KernReturn::Success))
            }
            TaskRoutine::GetExceptionPorts => {
                if request.size != 36 || request.is_complex() || !request.has_ndr_at(24) {
                    return None;
                }
                let mask = request.word(32)?;
                let entries = with_task_state(process, target_pid, |s| {
                    matching_exception_ports(&s.exception_ports, mask)
                });
                Some(Self::encode_exception_ports_reply(process, rcv_cap, &entries))
            }
            TaskRoutine::SwapExceptionPorts => {
                if request.size != 60
                    || !request.is_complex()
                    || request.word(24)? != 1
                    || !request.has_ndr_at(40)
                {
                    return None;
                }
                let port = request.word(28)? & 0x0fff_ffff;
                let mask = request.word(48)?;
                let behavior = request.word(52)?;
                let flavor = request.word(56)?;
                let old = with_task_state_mut(process, target_pid, |s| {
                    let old = matching_exception_ports(&s.exception_ports, mask);
                    apply_exception_ports(&mut s.exception_ports, mask, port, behavior, flavor);
                    old
                });
                Some(Self::encode_exception_ports_reply(process, rcv_cap, &old))
            }
            TaskRoutine::GetExceptionPortsInfo => {
                if request.size != 36 || request.is_complex() || !request.has_ndr_at(24) {
                    return None;
                }
                let mask = request.word(32)?;
                let entries = with_task_state(process, target_pid, |s| {
                    matching_exception_ports(&s.exception_ports, mask)
                });
                Some(Self::encode_exception_ports_info_reply(rcv_cap, &entries))
            }
            TaskRoutine::SemaphoreCreate => {
                if request.size != 40 || request.is_complex() || !request.has_ndr_at(24) {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let service = match process.semaphores.create(
                    process,
                    request.word(32)?,
                    request.word(36)? as i32,
                ) {
                    Ok(name) => name,
                    Err(error) => return Some(MigReply::failure(error)),
                };
                process
                    .ports
                    .set_kobject(service, 26 /* IKOT_SEMAPHORE */, u64::from(service));
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_port_descriptor(
                    &mut reply,
                    28,
                    service,
                    PortDisposition::MoveSend,
                );
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: true,
                })
            }
            TaskRoutine::SemaphoreDestroy => {
                if request.size != 40 || !request.is_complex() || request.word(24)? != 1 {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let sem_port = request.word(28)?;
                let res = process.semaphores.destroy(process, sem_port);
                if res == KernReturn::Success.code() {
                    Some(MigReply::kern_return(KernReturn::Success))
                } else {
                    Some(MigReply::failure(res))
                }
            }
            TaskRoutine::GetExcGuardBehavior => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let behavior = with_task_state(process, target_pid, |s| s.exc_guard_behavior);
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                MigEncoder::write_word(&mut reply, 36, behavior);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: false,
                })
            }
            TaskRoutine::SetExcGuardBehavior => {
                if request.size != 36 || request.is_complex() || !request.has_ndr_at(24) {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let behavior = request.word(32)?;
                with_task_state_mut(process, target_pid, |s| {
                    s.exc_guard_behavior = behavior;
                });
                Some(MigReply::kern_return(KernReturn::Success))
            }
            TaskRoutine::IsSelf => {
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                MigEncoder::write_word(&mut reply, 36, u32::from(target_pid == process.pid));
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: false,
                })
            }
            TaskRoutine::GetMachVoucher => {
                if request.size != 36 || request.is_complex() || !request.has_ndr_at(24) {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let voucher = with_task_state(process, target_pid, |s| s.voucher_port);
                if voucher != 0 {
                    let _ = process.ports.acquire_send(voucher);
                }
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_port_descriptor(
                    &mut reply,
                    28,
                    voucher,
                    PortDisposition::MoveSend,
                );
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: true,
                })
            }
            TaskRoutine::SetMachVoucher => {
                if !request.is_complex() || request.size < 40 || request.word(24)? != 1 {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let desc = MigDecoder::parse_port_descriptor(request, 28)?;
                let voucher = desc.name & 0x0fff_ffff;
                if voucher != 0 {
                    let _ = process.ports.acquire_send(voucher);
                }
                with_task_state_mut(process, target_pid, |s| {
                    s.voucher_port = voucher;
                });
                Some(MigReply::kern_return(KernReturn::Success))
            }
            TaskRoutine::SwapMachVoucher => {
                if !request.is_complex() || request.size < 40 || request.word(24)? < 1 {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let new_desc = MigDecoder::parse_port_descriptor(request, 28)?;
                let new_voucher = new_desc.name & 0x0fff_ffff;
                if new_voucher != 0 {
                    let _ = process.ports.acquire_send(new_voucher);
                }
                let old_voucher = with_task_state_mut(process, target_pid, |s| {
                    std::mem::replace(&mut s.voucher_port, new_voucher)
                });
                if old_voucher != 0 {
                    let _ = process.ports.acquire_send(old_voucher);
                }
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_port_descriptor(
                    &mut reply,
                    28,
                    old_voucher,
                    PortDisposition::MoveSend,
                );
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: true,
                })
            }
            TaskRoutine::RestartableRangesRegister => {
                if request.size < 36 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                let count = request.word(32)? as usize;
                if count > 64 || request.size != 36 + count * 16 {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::success_scalar(
                    process.restartable.register(&request.raw[36..request.size]),
                ))
            }
            TaskRoutine::RestartableRangesSynchronize => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
            TaskRoutine::Suspend | TaskRoutine::Resume | TaskRoutine::Resume2 => {
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let _ = vpm_proc::suspend_resume(target_pid, routine == TaskRoutine::Suspend);
                Some(MigReply::kern_return(KernReturn::Success))
            }
            TaskRoutine::Suspend2 => {
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                if !process.ports.acquire_send(request.remote) {
                    return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                }
                let _ = vpm_proc::suspend_resume(target_pid, true);
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_port_descriptor(
                    &mut reply,
                    28,
                    request.remote,
                    PortDisposition::MoveSend,
                );
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: true,
                })
            }
            TaskRoutine::PortsRegister => {
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                for slot in &process.registered_ports {
                    slot.store(0, Ordering::Release);
                }
                if request.is_complex() && request.size >= 28 {
                    let desc_count = request.word(24).unwrap_or(0).min(16);
                    let mut off = 28usize;
                    let mut port_idx = 0usize;
                    for _ in 0..desc_count {
                        let Some((desc, next)) = MigDecoder::parse_descriptor(request, off) else {
                            break;
                        };
                        off = next;
                        match desc {
                            MachDescriptor::Port(pd) => {
                                if port_idx < 3 {
                                    if pd.name != 0 {
                                        let _ = process.ports.acquire_send(pd.name);
                                        if process.pid == 1
                                            && port_idx == 0
                                            && vpm_proc::default_bootstrap_gid().is_none()
                                        {
                                            vpm_proc::set_default_bootstrap_gid(
                                                process
                                                    .mach_hub
                                                    .export_port_for_spawn(process, pd.name),
                                            );
                                        }
                                    }
                                    process.registered_ports[port_idx]
                                        .store(pd.name, Ordering::Release);
                                    port_idx += 1;
                                }
                            }
                            MachDescriptor::OolPorts(ool) => {
                                if let Some(read) = process.copy_in {
                                    let count = (ool.count as usize).min(3);
                                    for i in 0..count {
                                        let mut pbuf = [0u8; 4];
                                        if unsafe {
                                            read(
                                                process.host_context,
                                                ool.address + (i as u64) * 4,
                                                pbuf.as_mut_ptr(),
                                                4,
                                            )
                                        } == 0
                                        {
                                            let pname = u32::from_le_bytes(pbuf);
                                            if pname != 0 {
                                                let _ = process.ports.acquire_send(pname);
                                            }
                                            process.registered_ports[i]
                                                .store(pname, Ordering::Release);
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
            TaskRoutine::PortsLookup => {
                // `_kernelrpc_mach_ports_lookup3` (same MIG ID 3404): 3 inline port descriptors (64 bytes).
                if rcv_cap < 64 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 3);
                for i in 0..3 {
                    let mut p = process.registered_ports[i].load(Ordering::Acquire);
                    if i == 0 && p == 0 && process.pid != 1 {
                        let mut bs = process.bootstrap_port.load(Ordering::Acquire);
                        if bs == 0 {
                            if let Some(gid) = vpm_proc::default_bootstrap_gid() {
                                if let Some(local) =
                                    process.mach_hub.import_port_from_spawn(process, gid)
                                {
                                    process.bootstrap_port.store(local, Ordering::Release);
                                    bs = local;
                                }
                            } else if let Some(local) = process
                                .mach_hub
                                .lookup_service(process, "com.apple.xpc.launchd.bootstrap")
                            {
                                process.bootstrap_port.store(local, Ordering::Release);
                                bs = local;
                            }
                        }
                        if bs != 0 {
                            process.registered_ports[0].store(bs, Ordering::Release);
                            p = bs;
                        }
                    }
                    if p != 0 && !process.ports.acquire_send(p) {
                        p = 0;
                    }
                    if i == 0 && std::env::var_os("HM_TRACE_BOOTSTRAP").is_some() {
                        eprintln!(
                            "[task] pid={} PortsLookup[0] -> {p:#x}",
                            process.pid
                        );
                    }
                    MigEncoder::write_port_descriptor(
                        &mut reply,
                        28 + i * 12,
                        p,
                        PortDisposition::MoveSend,
                    );
                }
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 64,
                    complex: true,
                })
            }
            TaskRoutine::SetInfo => {
                if request.size < 40 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let Some(flavor) = TaskInfoFlavor::from_raw(request.word(32)?) else {
                    return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                };
                let count = request.word(36)? as usize;
                if count > 94 || request.size < 40 + count * 4 {
                    return None;
                }
                with_task_state_mut(process, target_pid, |s| match flavor {
                    TaskInfoFlavor::AffinityTag if count >= 1 => {
                        if let Some(v) = request.word(40) {
                            s.affinity_tag = v;
                        }
                    }
                    TaskInfoFlavor::Flags if count >= 1 => {
                        if let Some(v) = request.word(40) {
                            s.flags = v;
                        }
                    }
                    TaskInfoFlavor::Dyld if count >= 5 => {
                        if let (Some(a), Some(sz), Some(fmt)) =
                            (request.quad(40), request.quad(48), request.word(56))
                        {
                            s.dyld_all_image_info_addr = a;
                            s.dyld_all_image_info_size = sz;
                            s.dyld_all_image_info_format = fmt;
                        }
                    }
                    TaskInfoFlavor::Power if count >= 1 => {
                        for i in 0..count.min(12) {
                            if let Some(w) = request.word(40 + i * 4) {
                                s.power_info[i] = w;
                            }
                        }
                    }
                    TaskInfoFlavor::SecurityConfig if count >= 1 => {
                        if let Some(v) = request.word(40) {
                            s.security_config = v;
                        }
                    }
                    TaskInfoFlavor::IpcSpacePolicy if count >= 1 => {
                        if let Some(v) = request.word(40) {
                            s.ipc_space_policy = v;
                        }
                    }
                    _ => {}
                });
                Some(MigReply::kern_return(KernReturn::Success))
            }
            TaskRoutine::PolicySet => {
                if request.size < 40 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let flavor = request.word(32)?;
                let count = request.word(36)? as usize;
                if count > 16 || request.size < 40 + count * 4 {
                    return None;
                }
                let mut params = Vec::with_capacity(count);
                for i in 0..count {
                    params.push(request.word(40 + i * 4)?);
                }
                with_task_state_mut(process, target_pid, |s| {
                    s.policy_flavors.insert(flavor, params);
                });
                Some(MigReply::kern_return(KernReturn::Success))
            }
            TaskRoutine::PolicyGet => {
                if request.size != 44 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                let flavor = request.word(32)?;
                let max_count = request.word(36)?.min(16) as usize;
                let get_default = request.word(40)? != 0;
                let stored = if get_default {
                    None
                } else {
                    with_task_state(process, target_pid, |s| {
                        s.policy_flavors.get(&flavor).cloned()
                    })
                };
                let (params, is_default) = match stored {
                    Some(v) => (v, 0u32),
                    None => (vec![0u32; max_count], 1u32),
                };
                let out_cnt = params.len().min(max_count);
                let reply_size = 44 + out_cnt * 4;
                if rcv_cap < reply_size as u32 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mut reply = vec![0u8; reply_size];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                MigEncoder::write_word(&mut reply, 36, out_cnt as u32);
                for (i, &w) in params[..out_cnt].iter().enumerate() {
                    MigEncoder::write_word(&mut reply, 40 + i * 4, w);
                }
                MigEncoder::write_word(&mut reply, 40 + out_cnt * 4, is_default);
                Some(MigReply::LargeBuffer {
                    bytes: reply,
                    complex: false,
                })
            }
            TaskRoutine::Policy => {
                if request.size < 44 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let policy = request.word(32)?;
                if SchedulingPolicy::from_raw(policy).is_none() {
                    return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                }
                let count = request.word(36)? as usize;
                if count > 16 || request.size < 44 + count * 4 {
                    return None;
                }
                let mut base = Vec::with_capacity(count);
                for i in 0..count {
                    base.push(request.word(40 + i * 4)?);
                }
                let set_limit = request.word(40 + count * 4)? != 0;
                with_task_state_mut(process, target_pid, |s| {
                    s.policy = policy;
                    if set_limit {
                        s.policy_limit = base.clone();
                    }
                    s.policy_base = base;
                });
                Some(MigReply::kern_return(KernReturn::Success))
            }
            TaskRoutine::SetPolicy => {
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let (policy, base, limit) =
                    if request.is_complex() && request.size >= 60 && request.has_ndr_at(40) {
                        let policy = request.word(48)?;
                        let base_cnt = (request.word(52)? as usize).min(16);
                        let mut base = Vec::with_capacity(base_cnt);
                        for i in 0..base_cnt {
                            if let Some(w) = request.word(56 + i * 4) {
                                base.push(w);
                            }
                        }
                        let limit_off = 56 + base_cnt * 4;
                        let limit_cnt = request.word(limit_off).unwrap_or(0).min(16) as usize;
                        let mut limit = Vec::with_capacity(limit_cnt);
                        for i in 0..limit_cnt {
                            if let Some(w) = request.word(limit_off + 4 + i * 4) {
                                limit.push(w);
                            }
                        }
                        (policy, base, limit)
                    } else if !request.is_complex() && request.size >= 40 && request.has_ndr_at(24) {
                        let policy = request.word(32)?;
                        let base_cnt = (request.word(36)? as usize).min(16);
                        let mut base = Vec::with_capacity(base_cnt);
                        for i in 0..base_cnt {
                            if let Some(w) = request.word(40 + i * 4) {
                                base.push(w);
                            }
                        }
                        (policy, base, Vec::new())
                    } else {
                        return None;
                    };
                if SchedulingPolicy::from_raw(policy).is_none() {
                    return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                }
                with_task_state_mut(process, target_pid, |s| {
                    s.policy = policy;
                    s.policy_base = base;
                    if !limit.is_empty() {
                        s.policy_limit = limit;
                    }
                });
                Some(MigReply::kern_return(KernReturn::Success))
            }
            TaskRoutine::SetPhysFootprintLimit => {
                if request.size != 36 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let new_limit = request.word(32)? as i32;
                let old_limit = with_task_state_mut(process, target_pid, |s| {
                    std::mem::replace(&mut s.phys_footprint_limit, new_limit)
                });
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                MigEncoder::write_word(&mut reply, 36, old_limit as u32);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: false,
                })
            }
            TaskRoutine::SetCorpseForkingBehavior => {
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                if request.size >= 36 && request.has_ndr_at(24) {
                    if let Some(b) = request.word(32) {
                        with_task_state_mut(process, target_pid, |s| {
                            s.corpse_forking_behavior = b;
                        });
                    }
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
            TaskRoutine::RegisterDyldImageInfos
            | TaskRoutine::UnregisterDyldImageInfos
            | TaskRoutine::RegisterDyldSharedCacheImageInfo
            | TaskRoutine::RegisterDyldSetDyldState => {
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
            TaskRoutine::Create
            | TaskRoutine::Terminate
            | TaskRoutine::LockSetCreate
            | TaskRoutine::LockSetDestroy
            | TaskRoutine::Sample
            | TaskRoutine::SetEmulation
            | TaskRoutine::GetEmulationVector
            | TaskRoutine::SetEmulationVector
            | TaskRoutine::SetRasPc
            | TaskRoutine::ZoneInfo
            | TaskRoutine::Assign
            | TaskRoutine::AssignDefault
            | TaskRoutine::GetAssignment
            | TaskRoutine::GetState
            | TaskRoutine::SetState
            | TaskRoutine::PurgableInfo
            | TaskRoutine::GenerateCorpse
            | TaskRoutine::MapCorpseInfo
            | TaskRoutine::GetDyldImageInfos
            | TaskRoutine::RegisterDyldGetProcessState
            | TaskRoutine::MapCorpseInfo64
            | TaskRoutine::Inspect
            | TaskRoutine::DyldProcessInfoNotifyRegister
            | TaskRoutine::DyldProcessInfoNotifyDeregister
            | TaskRoutine::TestSyncUpcall
            | TaskRoutine::TestAsyncUpcallPropagation
            | TaskRoutine::MapKcdataObject64
            | TaskRoutine::RegisterHardenedExceptionHandler => {
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::NotSupported))
            }
        }
    }
}
