use crate::darwin::abi::{KernReturn, MachMsgReturn};
use crate::darwin::{DynamicThreadState, Process, TrapFrame};
use crate::mig::decoder::{MigDecoder, PortDisposition};
use crate::mig::encoder::MigEncoder;
use crate::mig::ids::{
    MachMsgDescriptorType, MigSubsystemId, SchedulingPolicy, ThreadActRoutine, ThreadInfoFlavor,
    ThreadRunState, ThreadSpecialPort, ThreadStateFlavor,
};
use crate::mig::message::{MachMessage, MigReply};
use crate::mig::registry::MigSubsystem;

pub struct ThreadActSubsystem;

impl ThreadActSubsystem {
    fn encode_bytes_words(rcv_cap: u32, max_count: u32, words: u32, data: &[u8]) -> MigReply {
        if max_count < words {
            return MigReply::kern_return(KernReturn::NotSupported);
        }
        let byte_len = (words as usize) * 4;
        let reply_size = 40 + byte_len;
        if rcv_cap < reply_size as u32 {
            return MigReply::msg_status(MachMsgReturn::RcvTooLarge);
        }
        let mut buf = vec![0u8; reply_size];
        MigEncoder::write_ndr(&mut buf, 24);
        MigEncoder::write_word(&mut buf, 32, KernReturn::Success.code());
        MigEncoder::write_word(&mut buf, 36, words);
        let copy_len = byte_len.min(data.len());
        buf[40..40 + copy_len].copy_from_slice(&data[..copy_len]);
        MigReply::LargeBuffer {
            bytes: buf,
            complex: false,
        }
    }

    fn encode_exception_ports_reply(
        process: &Process,
        rcv_cap: u32,
        entries: &[crate::darwin::threads::ThreadExceptionEntry],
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
        entries: &[crate::darwin::threads::ThreadExceptionEntry],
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
                | ThreadActRoutine::SetPolicy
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
                    ThreadStateFlavor::ArmExceptionState64 => {
                        // arm_exception_state64_t = 4 words (16B: far u64, esr u32, exception u32)
                        let bytes = process
                            .thread_objects
                            .with_extended(request.remote, |ext| ext.exception_state64);
                        Some(Self::encode_bytes_words(rcv_cap, max_count, 4, &bytes))
                    }
                    ThreadStateFlavor::ArmExceptionState64V2 => {
                        // arm_exception_state64_v2_t = 4 words (16B) or 6 words (24B)
                        let (bytes, stored_len) = process
                            .thread_objects
                            .with_extended(request.remote, |ext| {
                                (ext.exception_state64_v2, ext.exception_state64_v2_len)
                            });
                        let words = if stored_len == 24 && max_count >= 6 {
                            6
                        } else {
                            4
                        };
                        Some(Self::encode_bytes_words(
                            rcv_cap,
                            max_count,
                            words,
                            &bytes[..(words as usize) * 4],
                        ))
                    }
                    ThreadStateFlavor::ArmDebugState64 => {
                        // arm_debug_state64_t: 130 words (520B) or 68 words (272B)
                        let (bytes, stored_len) = process
                            .thread_objects
                            .with_extended(request.remote, |ext| {
                                (ext.debug_state64, ext.debug_state64_len)
                            });
                        let words = if stored_len == 272 || (68..130).contains(&max_count) {
                            68
                        } else {
                            130
                        };
                        Some(Self::encode_bytes_words(
                            rcv_cap,
                            max_count,
                            words,
                            &bytes[..(words as usize) * 4],
                        ))
                    }
                    ThreadStateFlavor::ArmNeonState64 => {
                        // arm_neon_state64_t = 132 words (528B: 32*16B vregs + fpsr + fpcr + pad);
                        // also accommodate 130-word (520B) callers.
                        let bytes = process
                            .thread_objects
                            .with_extended(request.remote, |ext| ext.neon_state64);
                        let words = if max_count >= 132 {
                            132
                        } else if max_count >= 130 {
                            130
                        } else {
                            132
                        };
                        Some(Self::encode_bytes_words(
                            rcv_cap,
                            max_count,
                            words,
                            &bytes[..(words as usize) * 4],
                        ))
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
                    ThreadStateFlavor::ArmNeonState64 if count == 132 || count == 130 => {
                        let byte_len = count * 4;
                        let payload = request.raw.get(40..40 + byte_len)?;
                        process.thread_objects.with_extended_mut(request.remote, |ext| {
                            ext.neon_state64.fill(0);
                            ext.neon_state64[..byte_len].copy_from_slice(payload);
                        });
                        return Some(MigReply::kern_return(KernReturn::Success));
                    }
                    ThreadStateFlavor::ArmDebugState64 if count == 130 || count == 68 => {
                        let byte_len = count * 4;
                        let payload = request.raw.get(40..40 + byte_len)?;
                        process.thread_objects.with_extended_mut(request.remote, |ext| {
                            ext.debug_state64.fill(0);
                            ext.debug_state64[..byte_len].copy_from_slice(payload);
                            ext.debug_state64_len = byte_len;
                        });
                        return Some(MigReply::kern_return(KernReturn::Success));
                    }
                    ThreadStateFlavor::ArmExceptionState64 if count == 4 => {
                        let payload = request.raw.get(40..56)?;
                        process.thread_objects.with_extended_mut(request.remote, |ext| {
                            ext.exception_state64.copy_from_slice(payload);
                        });
                        return Some(MigReply::kern_return(KernReturn::Success));
                    }
                    ThreadStateFlavor::ArmExceptionState64V2 if count == 4 || count == 6 => {
                        let byte_len = count * 4;
                        let payload = request.raw.get(40..40 + byte_len)?;
                        process.thread_objects.with_extended_mut(request.remote, |ext| {
                            ext.exception_state64_v2.fill(0);
                            ext.exception_state64_v2[..byte_len].copy_from_slice(payload);
                            ext.exception_state64_v2_len = byte_len;
                        });
                        return Some(MigReply::kern_return(KernReturn::Success));
                    }
                    ThreadStateFlavor::ArmNeonState64
                    | ThreadStateFlavor::ArmDebugState64
                    | ThreadStateFlavor::ArmExceptionState64
                    | ThreadStateFlavor::ArmExceptionState64V2 => {
                        return Some(MigReply::kern_return(KernReturn::InvalidArgument));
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
                let stored = process
                    .thread_objects
                    .with_extended(request.remote, |ext| ext.special_ports.get(&which.raw()).copied());
                let target_port = match stored {
                    Some(0) => 0,
                    Some(p) => {
                        if !process.ports.acquire_send(p) {
                            return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                        }
                        p
                    }
                    None => {
                        if !process.ports.acquire_send(request.remote) {
                            return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                        }
                        request.remote
                    }
                };
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_port_descriptor(
                    &mut reply,
                    28,
                    target_port,
                    PortDisposition::MoveSend,
                );
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: true,
                })
            }
            ThreadActRoutine::SetSpecialPort => {
                if request.size != 52
                    || !request.is_complex()
                    || request.word(24)? != 1
                    || !request.has_ndr_at(40)
                {
                    return None;
                }
                let desc_word = request.word(36)?;
                let disp = PortDisposition::from_raw((desc_word >> 16) & 0xff);
                if !matches!(
                    disp,
                    Some(
                        PortDisposition::CopySend
                            | PortDisposition::MakeSend
                            | PortDisposition::MoveSend
                    )
                ) || MachMsgDescriptorType::from_raw(desc_word >> 24)
                    != Some(MachMsgDescriptorType::Port)
                {
                    return None;
                }
                let Some(which) = ThreadSpecialPort::from_raw(request.word(48)?) else {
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
                process.thread_objects.with_extended_mut(request.remote, |ext| {
                    ext.special_ports.insert(which.raw(), port);
                });
                Some(MigReply::kern_return(KernReturn::Success))
            }
            ThreadActRoutine::Info => {
                if request.size != 40 || !request.has_ndr_at(24) {
                    return None;
                }
                let Some(flavor) = ThreadInfoFlavor::from_raw(request.word(32)?) else {
                    return Some(MigReply::kern_return(KernReturn::NotSupported));
                };
                let max_count = request.word(36)?;
                let policy_state = process
                    .thread_objects
                    .with_extended(request.remote, |ext| ext.policy.clone());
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
                        MigEncoder::write_word(&mut buf, 40 + 20, policy_state.policy);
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
                        let base_prio = policy_state.base.first().copied().unwrap_or(31);
                        let max_prio = policy_state.limit.first().copied().unwrap_or(63);
                        let mut buf = vec![0u8; REPLY_SIZE];
                        MigEncoder::write_ndr(&mut buf, 24);
                        MigEncoder::write_word(&mut buf, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut buf, 36, EXT_WORDS);
                        MigEncoder::write_word(&mut buf, 40 + 20, policy_state.policy);
                        MigEncoder::write_word(&mut buf, 40 + 24, ThreadRunState::Running.raw());
                        MigEncoder::write_word(&mut buf, 40 + 36, base_prio);
                        MigEncoder::write_word(&mut buf, 40 + 40, base_prio);
                        MigEncoder::write_word(&mut buf, 40 + 44, max_prio);
                        Some(MigReply::LargeBuffer {
                            bytes: buf,
                            complex: false,
                        })
                    }
                    ThreadInfoFlavor::SchedTimeshare
                    | ThreadInfoFlavor::SchedRr
                    | ThreadInfoFlavor::SchedFifo => {
                        if max_count < 5 {
                            return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                        }
                        const WORDS: u32 = 5;
                        const REPLY_SIZE: usize = 40 + (WORDS as usize) * 4;
                        if rcv_cap < REPLY_SIZE as u32 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut buf = vec![0u8; REPLY_SIZE];
                        MigEncoder::write_ndr(&mut buf, 24);
                        MigEncoder::write_word(&mut buf, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut buf, 36, WORDS);
                        let max_prio = policy_state.limit.first().copied().unwrap_or(63);
                        let base_prio = policy_state.base.first().copied().unwrap_or(31);
                        let cur_prio = base_prio;
                        MigEncoder::write_word(&mut buf, 40, max_prio);
                        MigEncoder::write_word(&mut buf, 44, base_prio);
                        MigEncoder::write_word(&mut buf, 48, cur_prio);
                        for (i, &w) in policy_state.base.iter().skip(1).take(2).enumerate() {
                            MigEncoder::write_word(&mut buf, 52 + i * 4, w);
                        }
                        Some(MigReply::LargeBuffer {
                            bytes: buf,
                            complex: false,
                        })
                    }
                    ThreadInfoFlavor::DebugInfoInternal => {
                        Some(MigReply::kern_return(KernReturn::NotSupported))
                    }
                }
            }
            ThreadActRoutine::SetExceptionPorts => {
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
                process
                    .thread_objects
                    .set_exception_ports(request.remote, mask, port, behavior, flavor);
                Some(MigReply::kern_return(KernReturn::Success))
            }
            ThreadActRoutine::GetExceptionPorts => {
                if request.size != 36 || request.is_complex() || !request.has_ndr_at(24) {
                    return None;
                }
                let mask = request.word(32)?;
                let entries = process
                    .thread_objects
                    .get_exception_ports(request.remote, mask);
                Some(Self::encode_exception_ports_reply(process, rcv_cap, &entries))
            }
            ThreadActRoutine::SwapExceptionPorts => {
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
                let old = process.thread_objects.swap_exception_ports(
                    request.remote,
                    mask,
                    port,
                    behavior,
                    flavor,
                );
                Some(Self::encode_exception_ports_reply(process, rcv_cap, &old))
            }
            ThreadActRoutine::GetExceptionPortsInfo => {
                if request.size != 36 || request.is_complex() || !request.has_ndr_at(24) {
                    return None;
                }
                let mask = request.word(32)?;
                let entries = process
                    .thread_objects
                    .get_exception_ports(request.remote, mask);
                Some(Self::encode_exception_ports_info_reply(rcv_cap, &entries))
            }
            ThreadActRoutine::GetMachVoucher => {
                if request.size != 36 || !request.has_ndr_at(24) {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let voucher = process
                    .thread_objects
                    .with_extended(request.remote, |ext| ext.voucher_port);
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
            ThreadActRoutine::SetMachVoucher => {
                if !request.is_complex() || request.size < 40 || request.word(24)? != 1 {
                    return None;
                }
                let desc = MigDecoder::parse_port_descriptor(request, 28)?;
                let voucher = desc.name & 0x0fff_ffff;
                if voucher != 0 {
                    let _ = process.ports.acquire_send(voucher);
                }
                process.thread_objects.with_extended_mut(request.remote, |ext| {
                    ext.voucher_port = voucher;
                });
                Some(MigReply::kern_return(KernReturn::Success))
            }
            ThreadActRoutine::SwapMachVoucher => {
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
                let old_voucher = process.thread_objects.with_extended_mut(request.remote, |ext| {
                    std::mem::replace(&mut ext.voucher_port, new_voucher)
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
            ThreadActRoutine::SetPolicy => {
                // Complex request: msgh_body(24), pset(28..40), NDR(40..48),
                // policy(48), baseCnt(52), base[baseCnt](56..), limitCnt, limit[limitCnt].
                if !request.is_complex()
                    || request.size < 60
                    || request.word(24)? != 1
                    || !request.has_ndr_at(40)
                {
                    return None;
                }
                let policy = request.word(48)?;
                if SchedulingPolicy::from_raw(policy).is_none() {
                    return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                }
                let base_cnt = request.word(52)? as usize;
                let limit_cnt_off = 56usize.checked_add(base_cnt.checked_mul(4)?)?;
                if base_cnt > 16 || limit_cnt_off + 4 > request.size {
                    return None;
                }
                let limit_cnt = request.word(limit_cnt_off)? as usize;
                let end = limit_cnt_off + 4 + limit_cnt.checked_mul(4)?;
                if limit_cnt > 16 || end != request.size {
                    return None;
                }
                let mut base = Vec::with_capacity(base_cnt);
                for i in 0..base_cnt {
                    base.push(request.word(56 + i * 4)?);
                }
                let mut limit = Vec::with_capacity(limit_cnt);
                for i in 0..limit_cnt {
                    limit.push(request.word(limit_cnt_off + 4 + i * 4)?);
                }
                process.thread_objects.with_extended_mut(request.remote, |ext| {
                    ext.policy.policy = policy;
                    ext.policy.base = base;
                    ext.policy.limit = limit;
                });
                Some(MigReply::kern_return(KernReturn::Success))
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
            | ThreadActRoutine::ConvertThreadState
            | ThreadActRoutine::AdoptExceptionHandler
            | ThreadActRoutine::Suspend2
            | ThreadActRoutine::Resume2 => Some(MigReply::kern_return(KernReturn::NotSupported)),
        }
    }
}
