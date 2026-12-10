use crate::darwin::abi::{ClockKind, KernReturn, MachMsgReturn};
use crate::darwin::{Process, TrapFrame};
use crate::mig::encoder::MigEncoder;
use crate::mig::ids::{ClockRoutine, MigSubsystemId};
use crate::mig::message::{MachMessage, MigReply};
use crate::mig::registry::MigSubsystem;

pub struct ClockSubsystem;

impl MigSubsystem for ClockSubsystem {
    fn subsystem_id(&self) -> u32 {
        MigSubsystemId::Clock.raw()
    }

    fn can_handle(&self, id: u32) -> bool {
        ClockRoutine::from_raw(id).is_some()
    }

    fn dispatch(
        &self,
        process: &Process,
        frame: &TrapFrame,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        let a = frame.arguments;
        match ClockRoutine::from_raw(request.id)? {
            ClockRoutine::GetTime => {
                if request.size != 24 {
                    return None;
                }
                let size = 44;
                if (a[6] as u32) < size {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mut value = 0;
                let Some(read_clock) = process.clock else {
                    return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                };
                let error =
                    unsafe { read_clock(process.host_context, ClockKind::Monotonic.raw(), &mut value) };
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, error);
                if error == KernReturn::Success.code() {
                    MigEncoder::write_word(&mut reply, 36, (value / 1_000_000_000) as u32);
                    MigEncoder::write_word(&mut reply, 40, (value % 1_000_000_000) as u32);
                }
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: size as usize,
                    complex: false,
                })
            }
        }
    }
}
