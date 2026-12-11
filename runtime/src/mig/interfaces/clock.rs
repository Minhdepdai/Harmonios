use crate::darwin::abi::{ClockKind, KernReturn, MachMsgReturn};
use crate::darwin::{Process, TrapFrame};
use crate::mig::encoder::MigEncoder;
use crate::mig::ids::{ClockAttrFlavor, ClockRoutine, MigSubsystemId};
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
        let rcv_cap = frame.arguments[6] as u32;
        match ClockRoutine::from_raw(request.id)? {
            ClockRoutine::GetTime => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                let size = 44;
                if rcv_cap < size {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mut value = 0;
                let Some(read_clock) = process.clock else {
                    return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                };
                let error = unsafe {
                    read_clock(process.host_context, ClockKind::Monotonic.raw(), &mut value)
                };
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
            ClockRoutine::GetAttributes => {
                // __Request__clock_get_attributes_t (40B): NDR(24..32), flavor(32), count(36).
                // __Reply__clock_get_attributes_t (44B): NDR(24..32), RetCode(32), count(36), attr(40).
                if request.size != 40 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                let Some(flavor) = ClockAttrFlavor::from_raw(request.word(32)?) else {
                    return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                };
                let count = request.word(36)?;
                if count < 1 {
                    return Some(MigReply::kern_return(KernReturn::Failure));
                }
                if rcv_cap < 44 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let resolution_ns: u32 = match flavor {
                    ClockAttrFlavor::GetTimeRes => 1,
                    ClockAttrFlavor::AlarmCurres | ClockAttrFlavor::AlarmMinres => 1_000,
                    ClockAttrFlavor::AlarmMaxres => 1_000_000_000,
                };
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                MigEncoder::write_word(&mut reply, 36, 1);
                MigEncoder::write_word(&mut reply, 40, resolution_ns);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 44,
                    complex: false,
                })
            }
            ClockRoutine::Alarm
            | ClockRoutine::SetTime
            | ClockRoutine::SetAttributes
            | ClockRoutine::AlarmReply => {
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::NotSupported))
            }
        }
    }
}
