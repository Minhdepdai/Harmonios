use crate::darwin::abi::{KernReturn, MachMsgReturn};
use crate::darwin::{Process, TrapFrame};
use crate::mig::encoder::MigEncoder;
use crate::mig::ids::{MachVoucherRoutine, MigSubsystemId};
use crate::mig::message::{MachMessage, MigReply};
use crate::mig::registry::MigSubsystem;

pub struct MachVoucherSubsystem;

impl MigSubsystem for MachVoucherSubsystem {
    fn subsystem_id(&self) -> u32 {
        MigSubsystemId::MachVoucher.raw()
    }

    fn can_handle(&self, id: u32) -> bool {
        MachVoucherRoutine::from_raw(id).is_some()
    }

    fn dispatch(
        &self,
        _process: &Process,
        frame: &TrapFrame,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        let rcv_cap = frame.arguments[6] as u32;
        match MachVoucherRoutine::from_raw(request.id)? {
            MachVoucherRoutine::ExtractAttrRecipe | MachVoucherRoutine::ExtractAllAttrRecipes => {
                // Return empty recipe (0 bytes) with KERN_SUCCESS so libdispatch/libxpc
                // voucher inspection proceeds without aborting.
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
            MachVoucherRoutine::ExtractAttrContent
            | MachVoucherRoutine::AttrCommand
            | MachVoucherRoutine::DebugInfo => {
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::NotSupported))
            }
        }
    }
}
