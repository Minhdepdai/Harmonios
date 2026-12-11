use crate::darwin::abi::{IdentityPort, KernReturn, MachMsgReturn, MPO_INSERT_SEND_RIGHT};
use crate::darwin::ipc::bootstrap_service;
use crate::darwin::{DynamicThreadState, Process, TrapFrame};
use crate::mig::decoder::PortDisposition;
use crate::mig::encoder::MigEncoder;
use crate::mig::ids::{
    MachMsgDescriptorType, MigSubsystemId, SchedulingPolicy, TaskFlavor, TaskInfoFlavor,
    TaskRoutine, TaskSpecialPort, ThreadStateFlavor,
};
use crate::mig::message::{MachMessage, MigReply};
use crate::mig::registry::MigSubsystem;
use std::sync::atomic::Ordering;

pub struct TaskSubsystem;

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
        if request.remote != IdentityPort::Task.raw()
            && !(routine == TaskRoutine::IdentityTokenGetTaskPort
                && process.ports.has_receive(request.remote))
        {
            return None;
        }
        let rcv_cap = frame.arguments[6] as u32;
        match routine {
            TaskRoutine::IdentityTokenGetTaskPort => {
                if request.size != 36 || request.is_complex() || !request.has_ndr_at(24) {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                // TASK_FLAVOR_CONTROL is the only task capability represented
                // by this compatibility kernel's fixed self-task port.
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
                // task_threads: return KERN_FAILURE cleanly instead of terminating worker.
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
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: REPLY_SIZE as usize,
                            complex: false,
                        })
                    }
                    TaskInfoFlavor::ThreadTimes => {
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
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: REPLY_SIZE as usize,
                            complex: false,
                        })
                    }
                    TaskInfoFlavor::TaskBasic32 => {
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
                        // TASK_BASIC_INFO_64: 40 bytes (10 natural_t words).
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
                    TaskInfoFlavor::SecurityToken => {
                        const WORDS: u32 = 2;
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
                        MigEncoder::write_word(&mut reply, 40, 501);
                        MigEncoder::write_word(&mut reply, 44, 501);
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
                        let token = [
                            u32::MAX,    // unset audit id
                            501,         // effective uid
                            501,         // effective gid
                            501,         // real uid
                            501,         // real gid
                            process.pid, // process id
                            100,         // default audit session id
                            process.thread_id as u32,
                        ];
                        for (index, value) in token.into_iter().enumerate() {
                            MigEncoder::write_word(&mut reply, 40 + index * 4, value);
                        }
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: REPLY_SIZE as usize,
                            complex: false,
                        })
                    }
                    TaskInfoFlavor::Dyld => {
                        // task_dyld_info_data_t: 5 words (addr u64, size u64, format u32 = 1 for 64-bit)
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
                        MigEncoder::write_word(&mut reply, 56, 1); // TASK_DYLD_ALL_IMAGE_INFO_64
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: REPLY_SIZE as usize,
                            complex: false,
                        })
                    }
                    TaskInfoFlavor::MachTaskBasic => {
                        // MACH_TASK_BASIC_INFO: 48 bytes (12 natural_t words).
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
                    TaskInfoFlavor::TaskVmInfo | TaskInfoFlavor::TaskVmInfoPurgeable => {
                        // TASK_VM_INFO: rev0..rev7 spans 22..96 natural_t words.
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
                        // TF_LP64 (0x1) | TF_64B_DATA (0x2)
                        MigEncoder::write_word(&mut reply, 40, 0x3);
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: REPLY_SIZE as usize,
                            complex: false,
                        })
                    }
                    TaskInfoFlavor::SharedRegion => {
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
                    _ => Some(MigReply::kern_return(KernReturn::InvalidArgument)),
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
                let special = TaskSpecialPort::from_raw(which_port)?;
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
                        let Some(svc) = bootstrap_service(process) else {
                            return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                        };
                        (svc, PortDisposition::MoveSend)
                    }
                    TaskSpecialPort::DebugControl => {
                        let port = process.debug_control_port.load(Ordering::Acquire);
                        if port == 0 || !process.ports.has_send(port) {
                            return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                        }
                        (port, PortDisposition::MoveSend)
                    }
                    TaskSpecialPort::RenderServer => {
                        let Some(svc) = process
                            .bootstrap_namespace
                            .get_service_by_name("com.apple.coreanimation.render-server")
                            .and_then(|svc| svc.bootstrap_port(process))
                        else {
                            return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                        };
                        (svc, PortDisposition::MoveSend)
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
                if request.size != 52
                    || request.word(24)? != 1
                    || request.word(28)? & 0x0fff_ffff == 0
                    || PortDisposition::from_raw((desc_word >> 16) & 0xff)
                        != Some(PortDisposition::CopySend)
                    || MachMsgDescriptorType::from_raw(desc_word >> 24)
                        != Some(MachMsgDescriptorType::Port)
                    || !request.has_ndr_at(40)
                {
                    return None;
                }
                let which = TaskSpecialPort::from_raw(request.word(48)?)?;
                let port = request.word(28)? & 0x0fff_ffff;
                if !process.ports.has_send(port) {
                    return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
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
                        process.bootstrap_port.store(port, Ordering::Release);
                        Some(MigReply::kern_return(KernReturn::Success))
                    }
                    _ => None,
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
                if request.size != 40 || !request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::Success))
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
                MigEncoder::write_word(&mut reply, 36, 0); // TASK_EXC_GUARD_NONE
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
                MigEncoder::write_word(&mut reply, 36, 1);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: false,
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
            TaskRoutine::Suspend | TaskRoutine::Resume | TaskRoutine::PolicySet => {
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
            _ => {
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::NotSupported))
            }
        }
    }
}
