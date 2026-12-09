use crate::darwin::{Process, TrapFrame};
use crate::mig::message::{MachMessage, MigReply, MACH_RCV_TOO_LARGE};
use crate::mig::registry::MigSubsystem;

pub struct ThreadActSubsystem;

impl MigSubsystem for ThreadActSubsystem {
    fn subsystem_id(&self) -> u32 {
        3600
    }

    fn can_handle(&self, id: u32) -> bool {
        matches!(id, 3600 | 3612 | 3616 | 3617 | 3618)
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
        if !process.thread_objects.contains(request.remote)
            && !(matches!(request.id, 3612 | 3616 | 3617 | 3618)
                && process.is_known_thread_port(request.remote))
        {
            return None;
        }
        if (frame.arguments[6] as u32) < 36 {
            return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
        }
        if request.id == 3612 {
            // thread_info: NDR (24..32), flavor (32), thread_info_outCnt (36).
            if request.size != 40 || !request.has_ndr_at(24) {
                return None;
            }
            let flavor = request.word(32)?;
            let max_count = request.word(36)?;
            if flavor == 3 && max_count >= 10 {
                // THREAD_BASIC_INFO (10 words): user_time(2), system_time(2),
                // cpu_usage, policy(POLICY_TIMESHARE=1), run_state(TH_STATE_RUNNING=1),
                // flags, suspend_count, sleep_time.
                let reply_size = 40 + 40;
                if (frame.arguments[6] as u32) < reply_size as u32 {
                    return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
                }
                let mut buf = vec![0u8; reply_size];
                buf[24..32].copy_from_slice(&[0, 0, 0, 0, 1, 0, 0, 0]);
                buf[32..36].copy_from_slice(&0u32.to_le_bytes()); // KERN_SUCCESS
                buf[36..40].copy_from_slice(&10u32.to_le_bytes()); // count = 10
                buf[40 + 20..40 + 24].copy_from_slice(&1u32.to_le_bytes()); // POLICY_TIMESHARE
                buf[40 + 24..40 + 28].copy_from_slice(&1u32.to_le_bytes()); // TH_STATE_RUNNING
                return Some(MigReply::LargeBuffer {
                    bytes: buf,
                    complex: false,
                });
            }
            return Some(MigReply::failure(46)); // KERN_NOT_SUPPORTED
        }
        if request.id == 3616 {
            // Legacy thread_policy: NDR, policy, base count/data, set_limit.
            let count = request.word(36)? as usize;
            if !request.has_ndr_at(24)
                || count > 16
                || request.size != 44 + 4 * count
                || request.word(40 + 4 * count)? > 1
            {
                return None;
            }
            return Some(MigReply::failure(46));
        }
        if request.id == 3617 {
            let count = request.word(36)? as usize;
            if !request.has_ndr_at(24) || count > 16 || request.size != 40 + 4 * count {
                return None;
            }
            return Some(MigReply::failure(46));
        }
        if request.id == 3618 {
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
            return Some(MigReply::failure(46));
        }
        if request.id != 3600 || request.size != 24 {
            return None;
        }
        if !process.thread_objects.is_live(request.remote) {
            return Some(MigReply::failure(37)); // KERN_TERMINATED
        }
        // Only a registered live thread can be terminated. MOVE_SEND consumes
        // one right while additional copied refs preserve the object lifetime.
        Some(MigReply::success_scalar(
            process.thread_objects.terminate(process, request.remote),
        ))
    }
}
