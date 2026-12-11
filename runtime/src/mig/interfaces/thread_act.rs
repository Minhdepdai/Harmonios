use crate::darwin::abi::{KernReturn, MachMsgReturn};
use crate::darwin::{DynamicThreadState, Process, TrapFrame};
use crate::mig::decoder::PortDisposition;
use crate::mig::encoder::MigEncoder;
use crate::mig::ids::{
    MigSubsystemId, SchedulingPolicy, ThreadActRoutine, ThreadInfoFlavor, ThreadRunState,
    ThreadSpecialPort, ThreadStateFlavor,
};
use crate::mig::message::{MachMessage, MigReply};
use crate::mig::registry::MigSubsystem;

pub struct ThreadActSubsystem;

impl MigSubsystem for ThreadActSubsystem {
    fn subsystem_id(&self) -> u32 {
        MigSubsystemId::ThreadAct.raw()
    }

    fn can_handle(&self, id: u32) -> bool {
        ThreadActRoutine::from_raw(id).is_some()
    }

    fn dispatch(
        &self,
        process: &Process,
        frame: &TrapFrame,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        let routine = ThreadActRoutine::from_raw(request.id)?;
        let allows_complex = matches!(
            routine,
            ThreadActRoutine::SetSpecialPort
                | ThreadActRoutine::SetExceptionPorts
                | ThreadActRoutine::SwapExceptionPorts
                | ThreadActRoutine::SetMachVoucher
                | ThreadActRoutine::SwapMachVoucher
                | ThreadActRoutine::Assign
        );
        if request.is_complex() && !allows_complex {
            return None;
        }
        let allows_known_thread_port = !matches!(routine, ThreadActRoutine::Terminate);
        if !process.thread_objects.contains(request.remote)
            && !(allows_known_thread_port && process.is_known_thread_port(request.remote))
        {
            return None;
        }
        let rcv_cap = frame.arguments[6] as u32;
        if rcv_cap < 36 {
            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
        }
        match routine {
            ThreadActRoutine::GetState | ThreadActRoutine::ActGetState => {
                // thread_get_state: NDR (24..32), flavor (32), old_stateCnt (36).
                if request.size != 40 || !request.has_ndr_at(24) {
                    return None;
                }
                let flavor = ThreadStateFlavor::from_raw(request.word(32)?);
                let max_count = request.word(36)?;
                const ARM_THREAD_STATE64_COUNT: u32 = 68;
                const ARM_UNIFIED_THREAD_STATE_COUNT: u32 = 70;
                let state = process
                    .thread_objects
                    .state_for_port(request.remote)
                    .unwrap_or_default();
                let state_bytes: [u8; 272] = unsafe { std::mem::transmute(state) };
                match flavor {
                    Some(ThreadStateFlavor::ArmThreadState64)
                        if max_count >= ARM_THREAD_STATE64_COUNT =>
                    {
                        let reply_size = 40 + (ARM_THREAD_STATE64_COUNT as usize) * 4;
                        if rcv_cap < reply_size as u32 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut buf = vec![0u8; reply_size];
                        MigEncoder::write_ndr(&mut buf, 24);
                        MigEncoder::write_word(&mut buf, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut buf, 36, ARM_THREAD_STATE64_COUNT);
                        buf[40..40 + 272].copy_from_slice(&state_bytes);
                        Some(MigReply::LargeBuffer {
                            bytes: buf,
                            complex: false,
                        })
                    }
                    Some(ThreadStateFlavor::ArmUnifiedThreadState)
                        if max_count >= ARM_UNIFIED_THREAD_STATE_COUNT =>
                    {
                        let reply_size = 40 + (ARM_UNIFIED_THREAD_STATE_COUNT as usize) * 4;
                        if rcv_cap < reply_size as u32 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut buf = vec![0u8; reply_size];
                        MigEncoder::write_ndr(&mut buf, 24);
                        MigEncoder::write_word(&mut buf, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut buf, 36, ARM_UNIFIED_THREAD_STATE_COUNT);
                        MigEncoder::write_word(
                            &mut buf,
                            40,
                            ThreadStateFlavor::ArmThreadState64.raw(),
                        );
                        MigEncoder::write_word(&mut buf, 44, ARM_THREAD_STATE64_COUNT);
                        buf[48..48 + 272].copy_from_slice(&state_bytes);
                        Some(MigReply::LargeBuffer {
                            bytes: buf,
                            complex: false,
                        })
                    }
                    _ => Some(MigReply::kern_return(KernReturn::NotSupported)),
                }
            }
            ThreadActRoutine::SetState | ThreadActRoutine::ActSetState => {
                // __Request__thread_set_state_t: NDR(24..32), flavor(32), new_stateCnt(36), new_state(40..).
                if request.size < 40 || !request.has_ndr_at(24) {
                    return None;
                }
                let flavor = ThreadStateFlavor::from_raw(request.word(32)?);
                let count = request.word(36)? as usize;
                if request.size != 40 + count * 4 {
                    return None;
                }
                let raw_offset = match flavor {
                    Some(ThreadStateFlavor::ArmThreadState64) if count == 68 => 40,
                    Some(ThreadStateFlavor::ArmUnifiedThreadState) if count == 70 => 48,
                    _ => return Some(MigReply::kern_return(KernReturn::NotSupported)),
                };
                let mut state = DynamicThreadState::default();
                for (index, value) in state.x.iter_mut().enumerate() {
                    *value = request.quad(raw_offset + index * 8)?;
                }
                state.fp = request.quad(raw_offset + 232)?;
                state.lr = request.quad(raw_offset + 240)?;
                state.sp = request.quad(raw_offset + 248)?;
                state.pc = request.quad(raw_offset + 256)?;
                state.cpsr = request.word(raw_offset + 264)?;
                state.flags = request.word(raw_offset + 268)?;
                if process.thread_objects.set_state_for_port(request.remote, state) {
                    Some(MigReply::kern_return(KernReturn::Success))
                } else {
                    Some(MigReply::kern_return(KernReturn::Terminated))
                }
            }
            ThreadActRoutine::Suspend
            | ThreadActRoutine::Resume
            | ThreadActRoutine::Abort
            | ThreadActRoutine::AbortSafely
            | ThreadActRoutine::DepressAbort => {
                if request.size != 24 {
                    return None;
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
            ThreadActRoutine::GetSpecialPort => {
                // __Request__thread_get_special_port_t (36B): NDR(24..32), which_port(32).
                if request.size != 36 || !request.has_ndr_at(24) {
                    return None;
                }
                let Some(which) = ThreadSpecialPort::from_raw(request.word(32)?) else {
                    return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                };
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let _ = which;
                if !process.ports.acquire_send(request.remote) {
                    return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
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
            ThreadActRoutine::Info => {
                // thread_info: NDR (24..32), flavor (32), thread_info_outCnt (36).
                if request.size != 40 || !request.has_ndr_at(24) {
                    return None;
                }
                let flavor = ThreadInfoFlavor::from_raw(request.word(32)?);
                let max_count = request.word(36)?;
                match flavor {
                    Some(ThreadInfoFlavor::Basic) if max_count >= 10 => {
                        const BASIC_WORDS: u32 = 10;
                        const REPLY_SIZE: usize = 40 + (BASIC_WORDS as usize) * 4;
                        if rcv_cap < REPLY_SIZE as u32 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut buf = vec![0u8; REPLY_SIZE];
                        MigEncoder::write_ndr(&mut buf, 24);
                        MigEncoder::write_word(&mut buf, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut buf, 36, BASIC_WORDS);
                        MigEncoder::write_word(&mut buf, 40 + 20, SchedulingPolicy::Timeshare.raw());
                        MigEncoder::write_word(&mut buf, 40 + 24, ThreadRunState::Running.raw());
                        Some(MigReply::LargeBuffer {
                            bytes: buf,
                            complex: false,
                        })
                    }
                    Some(ThreadInfoFlavor::Identifier) if max_count >= 6 => {
                        // thread_identifier_info_data_t: 6 words (thread_id u64, thread_handle u64, dispatch_qaddr u64)
                        const ID_WORDS: u32 = 6;
                        const REPLY_SIZE: usize = 40 + (ID_WORDS as usize) * 4;
                        if rcv_cap < REPLY_SIZE as u32 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let tid = process
                            .thread_objects
                            .thread_id_for_port(request.remote)
                            .unwrap_or(process.thread_id);
                        let mut buf = [0u8; 72];
                        MigEncoder::write_ndr(&mut buf, 24);
                        MigEncoder::write_word(&mut buf, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut buf, 36, ID_WORDS);
                        MigEncoder::write_quad(&mut buf, 40, tid);
                        MigEncoder::write_quad(&mut buf, 48, u64::from(request.remote));
                        MigEncoder::write_quad(&mut buf, 56, 0);
                        Some(MigReply::Buffer {
                            bytes: buf,
                            size: REPLY_SIZE,
                            complex: false,
                        })
                    }
                    Some(ThreadInfoFlavor::Extended) if max_count >= 28 => {
                        // thread_extended_info_data_t: 28 words (112 bytes)
                        const EXT_WORDS: u32 = 28;
                        const REPLY_SIZE: usize = 40 + (EXT_WORDS as usize) * 4;
                        if rcv_cap < REPLY_SIZE as u32 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut buf = vec![0u8; REPLY_SIZE];
                        MigEncoder::write_ndr(&mut buf, 24);
                        MigEncoder::write_word(&mut buf, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut buf, 36, EXT_WORDS);
                        MigEncoder::write_word(&mut buf, 40 + 20, SchedulingPolicy::Timeshare.raw());
                        MigEncoder::write_word(&mut buf, 40 + 24, ThreadRunState::Running.raw());
                        MigEncoder::write_word(&mut buf, 40 + 36, 31); // pth_curpri
                        MigEncoder::write_word(&mut buf, 40 + 40, 31); // pth_priority
                        MigEncoder::write_word(&mut buf, 40 + 44, 63); // pth_maxpriority
                        Some(MigReply::LargeBuffer {
                            bytes: buf,
                            complex: false,
                        })
                    }
                    _ => Some(MigReply::kern_return(KernReturn::NotSupported)),
                }
            }
            ThreadActRoutine::SetExceptionPorts => {
                if request.size != 60 || !request.is_complex() || !request.has_ndr_at(40) {
                    return None;
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
            ThreadActRoutine::GetExceptionPorts => {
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
            ThreadActRoutine::SwapExceptionPorts => {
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
            ThreadActRoutine::Policy => {
                // Legacy thread_policy: NDR, policy, base count/data, set_limit.
                let count = request.word(36)? as usize;
                if !request.has_ndr_at(24)
                    || count > 16
                    || request.size != 44 + 4 * count
                    || request.word(40 + 4 * count)? > 1
                {
                    return None;
                }
                Some(MigReply::kern_return(KernReturn::NotSupported))
            }
            ThreadActRoutine::PolicySet => {
                let count = request.word(36)? as usize;
                if !request.has_ndr_at(24) || count > 16 || request.size != 40 + 4 * count {
                    return None;
                }
                Some(MigReply::kern_return(KernReturn::NotSupported))
            }
            ThreadActRoutine::PolicyGet => {
                // thread_act.defs: NDR, flavor, output capacity, get_default.
                if request.size != 44
                    || !request.has_ndr_at(24)
                    || request.word(36)? > 1024
                    || request.word(40)? > 1
                {
                    return None;
                }
                Some(MigReply::kern_return(KernReturn::NotSupported))
            }
            ThreadActRoutine::Terminate => {
                if request.size != 24 {
                    return None;
                }
                if !process.thread_objects.is_live(request.remote) {
                    return Some(MigReply::kern_return(KernReturn::Terminated));
                }
                Some(MigReply::success_scalar(
                    process.thread_objects.terminate(process, request.remote),
                ))
            }
            _ => Some(MigReply::kern_return(KernReturn::NotSupported)),
        }
    }
}
