use crate::darwin::abi::{KernReturn, MachMsgReturn};
use crate::darwin::{Process, TrapFrame};
use crate::mig::encoder::MigEncoder;
use crate::mig::ids::{MemoryEntryRoutine, MigSubsystemId};
use crate::mig::message::{MachMessage, MigReply};
use crate::mig::registry::MigSubsystem;

pub struct MemoryEntrySubsystem;

impl MigSubsystem for MemoryEntrySubsystem {
    fn subsystem_id(&self) -> u32 {
        MigSubsystemId::MemoryEntry.raw()
    }

    fn can_handle(&self, id: u32) -> bool {
        MemoryEntryRoutine::from_raw(id).is_some()
    }

    fn dispatch(
        &self,
        process: &Process,
        frame: &TrapFrame,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        let rcv_cap = frame.arguments[6] as u32;
        if process
            .mach_hub
            .lookup_memory_entry(process.pid, request.remote)
            .is_none()
        {
            return Some(MigReply::kern_return(KernReturn::InvalidArgument));
        }
        match MemoryEntryRoutine::from_raw(request.id)? {
            MemoryEntryRoutine::PurgableControl => {
                // __Request__mach_memory_entry_purgable_control_t (40B): NDR(24..32), control(32), state(36).
                // __Reply__mach_memory_entry_purgable_control_t (40B): NDR(24..32), RetCode(32), state(36).
                if request.size != 40 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                MigEncoder::write_word(&mut reply, 36, 0); // VM_PURGABLE_NONVOLATILE
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: false,
                })
            }
            MemoryEntryRoutine::Ownership => {
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
            MemoryEntryRoutine::AccessTracking
            | MemoryEntryRoutine::GetPageCounts
            | MemoryEntryRoutine::RegionInfo => {
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::NotSupported))
            }
        }
    }
}
