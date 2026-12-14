use crate::darwin::abi::{IdentityPort, KernReturn, MachMsgReturn, MPO_INSERT_SEND_RIGHT};
use crate::darwin::ipc::bootstrap_service;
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
use std::sync::atomic::Ordering;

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
                        let mut reply = [0u8; 72];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, WORDS);
                        MigEncoder::write_word(&mut reply, 44, 512 * 1024 * 1024);
                        MigEncoder::write_word(&mut reply, 48, 128 * 1024 * 1024);
                        MigEncoder::write_word(&mut reply, 68, SchedulingPolicy::Timeshare.raw());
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
                        let mut reply = vec![0u8; REPLY_SIZE as usize];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, BASIC64_WORDS);
                        MigEncoder::write_quad(&mut reply, 44, 512 * 1024 * 1024);
                        MigEncoder::write_quad(&mut reply, 52, 128 * 1024 * 1024);
                        MigEncoder::write_word(&mut reply, 76, SchedulingPolicy::Timeshare.raw());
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
                    | TaskInfoFlavor::Sched => Some(Self::encode_zeroed_info(rcv_cap, count, 5)),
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
                        } else if vpm_proc::is_simulator_mode()
                            || vpm_proc::snapshot_pid(process.pid).is_some()
                        {
                            let c = vpm_proc::cred_of(process);
                            (c.euid, c.egid)
                        } else {
                            (501, 501)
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
                        } else if vpm_proc::is_simulator_mode()
                            || vpm_proc::snapshot_pid(process.pid).is_some()
                        {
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
                        } else {
                            [
                                u32::MAX,
                                501,
                                501,
                                501,
                                501,
                                process.pid,
                                100,
                                process.thread_id as u32,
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
                    TaskInfoFlavor::AffinityTag | TaskInfoFlavor::SecurityConfig | TaskInfoFlavor::IpcSpacePolicy => {
                        Some(Self::encode_zeroed_info(rcv_cap, count, 1))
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
                        let mut reply = [0u8; 72];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, WORDS);
                        MigEncoder::write_word(&mut reply, 56, 1);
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
                        let mut reply = vec![0u8; REPLY_SIZE as usize];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, BASIC_WORDS);
                        MigEncoder::write_quad(&mut reply, 40, 512 * 1024 * 1024);
                        MigEncoder::write_quad(&mut reply, 48, 128 * 1024 * 1024);
                        MigEncoder::write_quad(&mut reply, 56, 128 * 1024 * 1024);
                        MigEncoder::write_word(&mut reply, 80, SchedulingPolicy::Timeshare.raw());
                        Some(MigReply::LargeBuffer {
                            bytes: reply,
                            complex: false,
                        })
                    }
                    TaskInfoFlavor::Power => Some(Self::encode_zeroed_info(rcv_cap, count, 12)),
                    TaskInfoFlavor::PowerV2 => {
                        let words = count.min(24);
                        if words < 12 {
                            return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                        }
                        Some(Self::encode_zeroed_info(rcv_cap, count, words))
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
                            MigEncoder::write_quad(&mut reply, 40 + 224, 2 * 1024 * 1024 * 1024);
                        }
                        Some(MigReply::LargeBuffer {
                            bytes: reply,
                            complex: false,
                        })
                    }
                    TaskInfoFlavor::Flags => {
                        const WORDS: u32 = 1;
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
                        MigEncoder::write_word(&mut reply, 40, 0x3);
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: REPLY_SIZE as usize,
                            complex: false,
                        })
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
                    None if vpm_proc::is_simulator_mode() && (1..16).contains(&which_port) => {
                        if rcv_cap < 40 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut reply = [0u8; 72];
                        MigEncoder::write_word(&mut reply, 24, 1);
                        MigEncoder::write_port_descriptor(
                            &mut reply,
                            28,
                            0,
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
                        if vpm_proc::is_simulator_mode() {
                            let mut port = process.bootstrap_port.load(Ordering::Acquire);
                            if port == 0 && process.pid != 1 {
                                if let Some(gid) = vpm_proc::default_bootstrap_gid() {
                                    if let Some(local) =
                                        process.mach_hub.import_port_from_spawn(process, gid)
                                    {
                                        process.bootstrap_port.store(local, Ordering::Release);
                                        port = local;
                                    }
                                }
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
                        } else {
                            let Some(svc) = bootstrap_service(process) else {
                                return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                            };
                            (svc, PortDisposition::MoveSend)
                        }
                    }
                    TaskSpecialPort::DebugControl => {
                        let port = process.debug_control_port.load(Ordering::Acquire);
                        if vpm_proc::is_simulator_mode() {
                            if port != 0 && process.ports.acquire_send(port) {
                                (port, PortDisposition::MoveSend)
                            } else {
                                (0, PortDisposition::MoveSend)
                            }
                        } else {
                            if port == 0 || !process.ports.has_send(port) {
                                return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                            }
                            (port, PortDisposition::MoveSend)
                        }
                    }
                    TaskSpecialPort::RenderServer => {
                        if vpm_proc::is_simulator_mode() {
                            let port = process.render_server_port.load(Ordering::Acquire);
                            if port != 0 && process.ports.acquire_send(port) {
                                (port, PortDisposition::MoveSend)
                            } else {
                                (0, PortDisposition::MoveSend)
                            }
                        } else {
                            let Some(svc) = process
                                .bootstrap_namespace
                                .get_service_by_name("com.apple.coreanimation.render-server")
                                .and_then(|svc| svc.bootstrap_port(process))
                            else {
                                return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                            };
                            (svc, PortDisposition::MoveSend)
                        }
                    }
                    TaskSpecialPort::ResourceNotify => (0, PortDisposition::MoveSend),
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
                    if vpm_proc::is_simulator_mode() && (1..16).contains(&raw_which) {
                        if rcv_cap < 36 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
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
                        if vpm_proc::is_simulator_mode() && target_pid != process.pid {
                            let gid = (port != 0)
                                .then(|| process.mach_hub.export_port_for_spawn(process, port))
                                .flatten();
                            if process.pid == 1 && gid.is_some() && vpm_proc::default_bootstrap_gid().is_none() {
                                vpm_proc::set_default_bootstrap_gid(gid);
                            }
                            vpm_proc::set_pending_bootstrap_gid(target_pid, gid);
                        } else {
                            process.bootstrap_port.store(port, Ordering::Release);
                            if port != 0 {
                                let gid = process.mach_hub.export_port_for_spawn(process, port);
                                if vpm_proc::is_simulator_mode() && process.pid == 1 {
                                    vpm_proc::set_default_bootstrap_gid(gid);
                                }
                            }
                        }
                        Some(MigReply::kern_return(KernReturn::Success))
                    }
                    TaskSpecialPort::RenderServer => {
                        if vpm_proc::is_simulator_mode() {
                            process.render_server_port.store(port, Ordering::Release);
                            Some(MigReply::kern_return(KernReturn::Success))
                        } else {
                            Some(MigReply::kern_return(KernReturn::InvalidArgument))
                        }
                    }
                    TaskSpecialPort::ResourceNotify => {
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
                if request.size != 60 || !request.is_complex() || !request.has_ndr_at(40) {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
            TaskRoutine::GetExceptionPorts => {
                if request.size != 36 || request.is_complex() || !request.has_ndr_at(24) {
                    return None;
                }
                const EMPTY_REPLY_SIZE: u32 = 424;
                if rcv_cap < EMPTY_REPLY_SIZE {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mut reply = vec![0u8; EMPTY_REPLY_SIZE as usize];
                MigEncoder::write_word(&mut reply, 24, 32);
                MigEncoder::write_ndr(&mut reply, 412);
                MigEncoder::write_word(&mut reply, 420, 0);
                Some(MigReply::LargeBuffer {
                    bytes: reply,
                    complex: true,
                })
            }
            TaskRoutine::SwapExceptionPorts => {
                if request.size != 60 || !request.is_complex() || !request.has_ndr_at(40) {
                    return None;
                }
                const EMPTY_REPLY_SIZE: u32 = 424;
                if rcv_cap < EMPTY_REPLY_SIZE {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mut reply = vec![0u8; EMPTY_REPLY_SIZE as usize];
                MigEncoder::write_word(&mut reply, 24, 32);
                MigEncoder::write_ndr(&mut reply, 412);
                MigEncoder::write_word(&mut reply, 420, 0);
                Some(MigReply::LargeBuffer {
                    bytes: reply,
                    complex: true,
                })
            }
            TaskRoutine::GetExceptionPortsInfo => {
                if request.size != 36 || request.is_complex() || !request.has_ndr_at(24) {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                MigEncoder::write_word(&mut reply, 36, 0);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: false,
                })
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
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                MigEncoder::write_word(&mut reply, 36, 0);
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
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_port_descriptor(&mut reply, 28, 0, PortDisposition::MoveSend);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: true,
                })
            }
            TaskRoutine::SetMachVoucher => {
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
            TaskRoutine::SwapMachVoucher => {
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_port_descriptor(&mut reply, 28, 0, PortDisposition::MoveSend);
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
                if vpm_proc::is_simulator_mode() {
                    let _ = vpm_proc::suspend_resume(target_pid, routine == TaskRoutine::Suspend);
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
            TaskRoutine::Suspend2 => {
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                if !process.ports.acquire_send(request.remote) {
                    return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                }
                if vpm_proc::is_simulator_mode() {
                    let _ = vpm_proc::suspend_resume(target_pid, true);
                }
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
                                        if vpm_proc::is_simulator_mode()
                                            && process.pid == 1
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
                    if p != 0 && !process.ports.acquire_send(p) {
                        p = 0;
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
            TaskRoutine::SetInfo
            | TaskRoutine::PolicySet
            | TaskRoutine::SetPolicy
            | TaskRoutine::SetPhysFootprintLimit
            | TaskRoutine::SetCorpseForkingBehavior
            | TaskRoutine::RegisterDyldImageInfos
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
            | TaskRoutine::PolicyGet
            | TaskRoutine::Sample
            | TaskRoutine::Policy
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
