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

impl ThreadActSubsystem {
    fn encode_zeroed_words(rcv_cap: u32, max_count: u32, words: u32) -> MigReply {
        if max_count < words {
            return MigReply::kern_return(KernReturn::InvalidArgument);
        }
        let reply_size = 40 + (words as usize) * 4;
        if rcv_cap < reply_size as u32 {
            return MigReply::msg_status(MachMsgReturn::RcvTooLarge);
        }
        let mut buf = vec![0u8; reply_size];
        MigEncoder::write_ndr(&mut buf, 24);
        MigEncoder::write_word(&mut buf, 32, KernReturn::Success.code());
        MigEncoder::write_word(&mut buf, 36, words);
        MigReply::LargeBuffer {
            bytes: buf,
            complex: false,
        }
    }
}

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
                if request.size != 40 || !request.has_ndr_at(24) {
                    return None;
                }
                let Some(flavor) = ThreadStateFlavor::from_raw(request.word(32)?) else {
                    return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                };
                let max_count = request.word(36)?;
                const ARM_THREAD_STATE64_COUNT: u32 = 68;
                const ARM_UNIFIED_THREAD_STATE_COUNT: u32 = 70;
                let state = process
                    .thread_objects
                    .state_for_port(request.remote)
                    .unwrap_or_default();
                let state_bytes: [u8; 272] = unsafe { std::mem::transmute(state) };
                match flavor {
                    ThreadStateFlavor::ArmThreadState64 => {
                        if max_count < ARM_THREAD_STATE64_COUNT {
                            return Some(MigReply::kern_return(KernReturn::NotSupported));
                        }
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
                    ThreadStateFlavor::ArmUnifiedThreadState => {
                        if max_count < ARM_UNIFIED_THREAD_STATE_COUNT {
                            return Some(MigReply::kern_return(KernReturn::NotSupported));
                        }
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
                    ThreadStateFlavor::ArmExceptionState64
                    | ThreadStateFlavor::ArmExceptionState64V2 => {
                        // arm_exception_state64_t = 4 words (far u64, esr u32, exception u32)
                        Some(Self::encode_zeroed_words(rcv_cap, max_count, 4))
                    }
                    ThreadStateFlavor::ArmDebugState64 => {
                        // arm_debug_state64_t = 130 words (bvr[16], bcr[16], wvr[16], wcr[16], mdscr_el1)
                        Some(Self::encode_zeroed_words(rcv_cap, max_count, 130))
                    }
                    ThreadStateFlavor::ArmNeonState64 => {
                        // arm_neon_state64_t = 130 words (32*16B vregs + fpsr + fpcr)
                        Some(Self::encode_zeroed_words(rcv_cap, max_count, 130))
                    }
                    ThreadStateFlavor::ArmVfpState
                    | ThreadStateFlavor::ArmExceptionState
                    | ThreadStateFlavor::ArmDebugState
                    | ThreadStateFlavor::ArmThreadState32
                    | ThreadStateFlavor::ArmDebugState32
                    | ThreadStateFlavor::ArmNeonState
                    | ThreadStateFlavor::ArmCpmuState64
                    | ThreadStateFlavor::ArmPageinState
                    | ThreadStateFlavor::ArmSmeState
                    | ThreadStateFlavor::ArmSveZState1
                    | ThreadStateFlavor::ArmSveZState2
                    | ThreadStateFlavor::ArmSvePState
                    | ThreadStateFlavor::ArmSmeZaState1
                    | ThreadStateFlavor::ArmSmeZaState2
                    | ThreadStateFlavor::ArmSmeZaState3
                    | ThreadStateFlavor::ArmSmeZaState4
                    | ThreadStateFlavor::ArmSmeZaState5
                    | ThreadStateFlavor::ArmSmeZaState6
                    | ThreadStateFlavor::ArmSmeZaState7
                    | ThreadStateFlavor::ArmSmeZaState8
                    | ThreadStateFlavor::ArmSmeZaState9
                    | ThreadStateFlavor::ArmSmeZaState10
                    | ThreadStateFlavor::ArmSmeZaState11
                    | ThreadStateFlavor::ArmSmeZaState12
                    | ThreadStateFlavor::ArmSmeZaState13
                    | ThreadStateFlavor::ArmSmeZaState14
                    | ThreadStateFlavor::ArmSmeZaState15
                    | ThreadStateFlavor::ArmSmeZaState16
                    | ThreadStateFlavor::ArmSme2State => {
                        Some(MigReply::kern_return(KernReturn::NotSupported))
                    }
                }
            }
            ThreadActRoutine::SetState | ThreadActRoutine::ActSetState => {
                if request.size < 40 || !request.has_ndr_at(24) {
                    return None;
                }
                let Some(flavor) = ThreadStateFlavor::from_raw(request.word(32)?) else {
                    return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                };
                let count = request.word(36)? as usize;
                if request.size != 40 + count * 4 {
                    return None;
                }
                let raw_offset = match flavor {
                    ThreadStateFlavor::ArmThreadState64 if count == 68 => 40,
                    ThreadStateFlavor::ArmUnifiedThreadState if count == 70 => 48,
                    ThreadStateFlavor::ArmNeonState64
                    | ThreadStateFlavor::ArmDebugState64
                    | ThreadStateFlavor::ArmExceptionState64
                    | ThreadStateFlavor::ArmExceptionState64V2 => {
                        return Some(MigReply::kern_return(KernReturn::Success));
                    }
                    ThreadStateFlavor::ArmThreadState64
                    | ThreadStateFlavor::ArmUnifiedThreadState
                    | ThreadStateFlavor::ArmVfpState
                    | ThreadStateFlavor::ArmExceptionState
                    | ThreadStateFlavor::ArmDebugState
                    | ThreadStateFlavor::ArmThreadState32
                    | ThreadStateFlavor::ArmDebugState32
                    | ThreadStateFlavor::ArmNeonState
                    | ThreadStateFlavor::ArmCpmuState64
                    | ThreadStateFlavor::ArmPageinState
                    | ThreadStateFlavor::ArmSmeState
                    | ThreadStateFlavor::ArmSveZState1
                    | ThreadStateFlavor::ArmSveZState2
                    | ThreadStateFlavor::ArmSvePState
                    | ThreadStateFlavor::ArmSmeZaState1
                    | ThreadStateFlavor::ArmSmeZaState2
                    | ThreadStateFlavor::ArmSmeZaState3
                    | ThreadStateFlavor::ArmSmeZaState4
                    | ThreadStateFlavor::ArmSmeZaState5
                    | ThreadStateFlavor::ArmSmeZaState6
                    | ThreadStateFlavor::ArmSmeZaState7
                    | ThreadStateFlavor::ArmSmeZaState8
                    | ThreadStateFlavor::ArmSmeZaState9
                    | ThreadStateFlavor::ArmSmeZaState10
                    | ThreadStateFlavor::ArmSmeZaState11
                    | ThreadStateFlavor::ArmSmeZaState12
                    | ThreadStateFlavor::ArmSmeZaState13
                    | ThreadStateFlavor::ArmSmeZaState14
                    | ThreadStateFlavor::ArmSmeZaState15
                    | ThreadStateFlavor::ArmSmeZaState16
                    | ThreadStateFlavor::ArmSme2State => {
                        return Some(MigReply::kern_return(KernReturn::NotSupported));
                    }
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
            ThreadActRoutine::SetSpecialPort => {
                Some(MigReply::kern_return(KernReturn::InvalidArgument))
            }
            ThreadActRoutine::Info => {
                if request.size != 40 || !request.has_ndr_at(24) {
                    return None;
                }
                let Some(flavor) = ThreadInfoFlavor::from_raw(request.word(32)?) else {
                    return Some(MigReply::kern_return(KernReturn::NotSupported));
                };
                let max_count = request.word(36)?;
                match flavor {
                    ThreadInfoFlavor::Basic => {
                        if max_count < 10 {
                            return Some(MigReply::kern_return(KernReturn::NotSupported));
                        }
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
                    ThreadInfoFlavor::Identifier => {
                        if max_count < 6 {
                            return Some(MigReply::kern_return(KernReturn::NotSupported));
                        }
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
                    ThreadInfoFlavor::Extended => {
                        if max_count < 28 {
                            return Some(MigReply::kern_return(KernReturn::NotSupported));
                        }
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
                        MigEncoder::write_word(&mut buf, 40 + 36, 31);
                        MigEncoder::write_word(&mut buf, 40 + 40, 31);
                        MigEncoder::write_word(&mut buf, 40 + 44, 63);
                        Some(MigReply::LargeBuffer {
                            bytes: buf,
                            complex: false,
                        })
                    }
                    ThreadInfoFlavor::SchedTimeshare
                    | ThreadInfoFlavor::SchedRr
                    | ThreadInfoFlavor::SchedFifo => {
                        Some(Self::encode_zeroed_words(rcv_cap, max_count, 5))
                    }
                    ThreadInfoFlavor::DebugInfoInternal => {
                        Some(MigReply::kern_return(KernReturn::NotSupported))
                    }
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
            ThreadActRoutine::GetExceptionPortsInfo => {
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
            ThreadActRoutine::GetMachVoucher => {
                if request.size != 36 || !request.has_ndr_at(24) {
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
            ThreadActRoutine::SetMachVoucher => Some(MigReply::kern_return(KernReturn::Success)),
            ThreadActRoutine::SwapMachVoucher => {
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
            ThreadActRoutine::Policy => {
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
            ThreadActRoutine::Sample
            | ThreadActRoutine::EtapTraceThread
            | ThreadActRoutine::Assign
            | ThreadActRoutine::AssignDefault
            | ThreadActRoutine::GetAssignment
            | ThreadActRoutine::SetPolicy
            | ThreadActRoutine::ConvertThreadState
            | ThreadActRoutine::AdoptExceptionHandler
            | ThreadActRoutine::Suspend2
            | ThreadActRoutine::Resume2 => Some(MigReply::kern_return(KernReturn::NotSupported)),
        }
    }
}
