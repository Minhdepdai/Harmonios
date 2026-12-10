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
        let a = frame.arguments;
        match routine {
            TaskRoutine::IdentityTokenGetTaskPort => {
                if request.size != 36 || request.is_complex() || !request.has_ndr_at(24) {
                    return None;
                }
                if (a[6] as u32) < 40 {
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
                if (a[6] as u32) < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                // task.defs: task_create_identity_token returns a send right.
                // This compatibility kernel has no task-death notification
                // producer, so an ordinary process-owned port carries the
                // identity without fabricating kernel task semantics.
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
                if (a[6] as u32) < 36 {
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
                    TaskInfoFlavor::TaskBasic64 => {
                        // TASK_BASIC_INFO_64: 40 bytes (10 natural_t words).
                        const BASIC64_WORDS: u32 = 10;
                        const REPLY_SIZE: u32 = 40 + BASIC64_WORDS * 4;
                        if count < BASIC64_WORDS {
                            return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                        }
                        if (a[6] as u32) < REPLY_SIZE {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut reply = vec![0u8; REPLY_SIZE as usize];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, BASIC64_WORDS);
                        // suspend_count (4 = 0), virtual_size (8 at 44), resident_size (8 at 52),
                        // user_time (8 at 60), system_time (8 at 68), policy (4 at 76)
                        MigEncoder::write_quad(&mut reply, 44, 512 * 1024 * 1024);
                        MigEncoder::write_quad(&mut reply, 52, 128 * 1024 * 1024);
                        MigEncoder::write_word(&mut reply, 76, SchedulingPolicy::Timeshare.raw());
                        Some(MigReply::LargeBuffer {
                            bytes: reply,
                            complex: false,
                        })
                    }
                    TaskInfoFlavor::AuditToken => {
                        const TOKEN_WORDS: u32 = 8;
                        const REPLY_SIZE: u32 = 40 + TOKEN_WORDS * 4;
                        if count < TOKEN_WORDS {
                            return None;
                        }
                        if (a[6] as u32) < REPLY_SIZE {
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
                    TaskInfoFlavor::MachTaskBasic => {
                        // MACH_TASK_BASIC_INFO: 48 bytes (12 natural_t words).
                        const BASIC_WORDS: u32 = 12;
                        const REPLY_SIZE: u32 = 40 + BASIC_WORDS * 4;
                        if count < BASIC_WORDS {
                            return None;
                        }
                        if (a[6] as u32) < REPLY_SIZE {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut reply = vec![0u8; REPLY_SIZE as usize];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, BASIC_WORDS);
                        // virtual_size (u64), resident_size (u64), resident_size_max (u64)
                        MigEncoder::write_quad(&mut reply, 40, 512 * 1024 * 1024);
                        MigEncoder::write_quad(&mut reply, 48, 128 * 1024 * 1024);
                        MigEncoder::write_quad(&mut reply, 56, 128 * 1024 * 1024);
                        // user_time (8), system_time (8), policy (4 = POLICY_TIMESHARE), suspend_count (4 = 0)
                        MigEncoder::write_word(&mut reply, 80, SchedulingPolicy::Timeshare.raw());
                        Some(MigReply::LargeBuffer {
                            bytes: reply,
                            complex: false,
                        })
                    }
                    TaskInfoFlavor::TaskVmInfo => {
                        // TASK_VM_INFO: rev0..rev5 spans 22..96 natural_t words.
                        const MAX_VM_WORDS: u32 = 96;
                        let words = count.min(MAX_VM_WORDS);
                        if words < 8 {
                            return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                        }
                        let reply_size = 40 + words * 4;
                        if (a[6] as u32) < reply_size {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut reply = vec![0u8; reply_size as usize];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, words);
                        // virtual_size (0), region_count (8), page_size (12),
                        // resident_size (16), resident_size_peak (24)
                        MigEncoder::write_quad(&mut reply, 40, 512 * 1024 * 1024);
                        MigEncoder::write_word(&mut reply, 48, 64);
                        MigEncoder::write_word(&mut reply, 52, 16384);
                        MigEncoder::write_quad(&mut reply, 56, 128 * 1024 * 1024);
                        MigEncoder::write_quad(&mut reply, 64, 128 * 1024 * 1024);
                        if words * 4 >= 168 {
                            // phys_footprint at struct offset 160
                            MigEncoder::write_quad(&mut reply, 40 + 160, 128 * 1024 * 1024);
                        }
                        if words * 4 >= 232 {
                            // limit_bytes_remaining at struct offset 224 (2 GiB)
                            MigEncoder::write_quad(&mut reply, 40 + 224, 2 * 1024 * 1024 * 1024);
                        }
                        Some(MigReply::LargeBuffer {
                            bytes: reply,
                            complex: false,
                        })
                    }
                }
            }
            TaskRoutine::ThreadCreate => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                if (a[6] as u32) < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                // task.defs: thread_create returns a new thread send right with
                // initially undefined execution state. It is not running until
                // the caller supplies state and resumes it (or uses ThreadCreateRunning).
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
                if (a[6] as u32) < 40 {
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
                // ipc.rs publishes QUEUED only after the reply is copied out.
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
                // Record every requested special-port index so the render server's
                // which_port can be identified from the device report (render
                // server = the non-Bootstrap/DebugControl index CARenderServerGetServerPort asks for).
                if which_port < 64 {
                    process
                        .task_special_port_requests
                        .fetch_or(1u64 << which_port, std::sync::atomic::Ordering::Acquire);
                }
                let service = match TaskSpecialPort::from_raw(which_port)? {
                    TaskSpecialPort::Bootstrap => bootstrap_service(process),
                    TaskSpecialPort::DebugControl => {
                        let port = process
                            .debug_control_port
                            .load(std::sync::atomic::Ordering::Acquire);
                        (port != 0 && process.ports.has_send(port)).then_some(port)
                    }
                    // The CoreAnimation render server is a task special port on
                    // iOS (index in a QuartzCore global). Serve our local
                    // transport stub so the guest can connect and emit
                    // DisplayLists for the custom Metal shell to render.
                    TaskSpecialPort::RenderServer => process
                        .bootstrap_namespace
                        .get_service_by_name("com.apple.coreanimation.render-server")
                        .and_then(|svc| svc.bootstrap_port(process)),
                };
                if (a[6] as u32) < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let Some(service) = service else {
                    return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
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
                    || TaskSpecialPort::from_raw(request.word(48)?)
                        != Some(TaskSpecialPort::DebugControl)
                {
                    return None;
                }
                let port = request.word(28)? & 0x0fff_ffff;
                if !process.ports.has_send(port) {
                    return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                }
                if (a[6] as u32) < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                process
                    .debug_control_port
                    .store(port, std::sync::atomic::Ordering::Release);
                Some(MigReply::kern_return(KernReturn::Success))
            }
            TaskRoutine::SemaphoreCreate => {
                if request.size != 40 || request.is_complex() || !request.has_ndr_at(24) {
                    return None;
                }
                let size = 40;
                if (a[6] as u32) < size {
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
                    size: size as usize,
                    complex: true,
                })
            }
            TaskRoutine::SemaphoreDestroy => {
                // semaphore_destroy(task, semaphore)
                if request.size != 40 || !request.is_complex() {
                    return None;
                }
                if (a[6] as u32) < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
            TaskRoutine::RestartableRangesRegister => {
                if request.size < 36 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                let count = request.word(32)? as usize;
                if count > 64 || request.size != 36 + count * 16 {
                    return None;
                }
                if (a[6] as u32) < 36 {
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
                if (a[6] as u32) < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
        }
    }
}
