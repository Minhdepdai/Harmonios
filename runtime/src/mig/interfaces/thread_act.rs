use crate::darwin::abi::{KernReturn, MachMsgReturn};
use crate::darwin::{Process, TrapFrame};
use crate::mig::encoder::MigEncoder;
use crate::mig::ids::{
    MigSubsystemId, SchedulingPolicy, ThreadActRoutine, ThreadInfoFlavor, ThreadRunState,
    ThreadStateFlavor,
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
        if request.is_complex() {
            return None;
        }
        let routine = ThreadActRoutine::from_raw(request.id)?;
        let allows_known_thread_port = !matches!(routine, ThreadActRoutine::Terminate);
        if !process.thread_objects.contains(request.remote)
            && !(allows_known_thread_port && process.is_known_thread_port(request.remote))
        {
            return None;
        }
        if (frame.arguments[6] as u32) < 36 {
            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
        }
        match routine {
            ThreadActRoutine::GetState => {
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
                        if (frame.arguments[6] as u32) < reply_size as u32 {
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
                        if (frame.arguments[6] as u32) < reply_size as u32 {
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
            ThreadActRoutine::Suspend | ThreadActRoutine::Resume => {
                // Header-only (24 bytes).
                if request.size != 24 {
                    return None;
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
            ThreadActRoutine::Info => {
                // thread_info: NDR (24..32), flavor (32), thread_info_outCnt (36).
                if request.size != 40 || !request.has_ndr_at(24) {
                    return None;
                }
                let flavor = ThreadInfoFlavor::from_raw(request.word(32)?);
                let max_count = request.word(36)?;
                if flavor == Some(ThreadInfoFlavor::Basic) && max_count >= 10 {
                    // THREAD_BASIC_INFO (10 words): user_time(2), system_time(2),
                    // cpu_usage, policy(POLICY_TIMESHARE), run_state(TH_STATE_RUNNING),
                    // flags, suspend_count, sleep_time.
                    const BASIC_WORDS: u32 = 10;
                    const REPLY_SIZE: usize = 40 + (BASIC_WORDS as usize) * 4;
                    if (frame.arguments[6] as u32) < REPLY_SIZE as u32 {
                        return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                    }
                    let mut buf = vec![0u8; REPLY_SIZE];
                    MigEncoder::write_ndr(&mut buf, 24);
                    MigEncoder::write_word(&mut buf, 32, KernReturn::Success.code());
                    MigEncoder::write_word(&mut buf, 36, BASIC_WORDS);
                    MigEncoder::write_word(&mut buf, 40 + 20, SchedulingPolicy::Timeshare.raw());
                    MigEncoder::write_word(&mut buf, 40 + 24, ThreadRunState::Running.raw());
                    return Some(MigReply::LargeBuffer {
                        bytes: buf,
                        complex: false,
                    });
                }
                Some(MigReply::kern_return(KernReturn::NotSupported))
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
                // No native scheduling policy has been queried. Let the caller
                // handle a real KERN_NOT_SUPPORTED; never invent a policy value.
                Some(MigReply::kern_return(KernReturn::NotSupported))
            }
            ThreadActRoutine::Terminate => {
                if request.size != 24 {
                    return None;
                }
                if !process.thread_objects.is_live(request.remote) {
                    return Some(MigReply::kern_return(KernReturn::Terminated));
                }
                // Only a registered live thread can be terminated. MOVE_SEND consumes
                // one right while additional copied refs preserve the object lifetime.
                Some(MigReply::success_scalar(
                    process.thread_objects.terminate(process, request.remote),
                ))
            }
        }
    }
}
