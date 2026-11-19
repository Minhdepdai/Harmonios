use crate::darwin::{Process, TrapFrame};
use crate::mig::message::{MachMessage, MigReply, MACH_RCV_TOO_LARGE};
use crate::mig::registry::MigSubsystem;

pub struct ThreadActSubsystem;

impl MigSubsystem for ThreadActSubsystem {
    fn subsystem_id(&self) -> u32 {
        3600
    }

    fn can_handle(&self, id: u32) -> bool {
        matches!(id, 3600 | 3618)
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
            && !(request.id == 3618 && process.is_known_thread_port(request.remote))
        {
            return None;
        }
        if (frame.arguments[6] as u32) < 36 {
            return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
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
