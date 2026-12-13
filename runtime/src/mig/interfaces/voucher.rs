use crate::darwin::abi::{KernReturn, MachMsgReturn};
use crate::darwin::vpm_proc;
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
        process: &Process,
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
            MachVoucherRoutine::AttrCommand => {
                // `mach_voucher_attr_command`: support BANK_PERSONA_ID (key=3, cmd=3) and
                // BANK_PERSONA_ADOPT_ANY (key=3, cmd=4) used by `containermanagerd` / `usermanagerd`.
                if request.size >= 48 && request.has_ndr_at(24) && !request.is_complex() {
                    let key = request.word(32)?;
                    let command = request.word(36)?;
                    let in_count = request.word(40)?;
                    let out_cap_off = 44usize.saturating_add(((in_count as usize) + 3) & !3);
                    if in_count <= 4096
                        && out_cap_off + 4 <= request.size
                        && key == 3
                        && (command == 3 || command == 4)
                    {
                        let out_cap = request.word(out_cap_off)?;
                        if out_cap >= 4 {
                            if rcv_cap < 44 {
                                return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                            }
                            let val = if command == 3 {
                                if let Some(vp) = process.ports.voucher_persona(request.remote) {
                                    vp
                                } else {
                                    let p = vpm_proc::persona_of_pid(process.pid);
                                    if p == vpm_proc::PERSONA_NONE {
                                        vpm_proc::PERSONA_MOBILE_ID
                                    } else {
                                        p
                                    }
                                }
                            } else {
                                1u32
                            };
                            let mut reply = [0u8; 72];
                            MigEncoder::write_ndr(&mut reply, 24);
                            MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                            MigEncoder::write_word(&mut reply, 36, 4);
                            MigEncoder::write_word(&mut reply, 40, val);
                            return Some(MigReply::Buffer {
                                bytes: reply,
                                size: 44,
                                complex: false,
                            });
                        }
                    }
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::InvalidArgument))
            }
            MachVoucherRoutine::ExtractAttrContent | MachVoucherRoutine::DebugInfo => {
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::NotSupported))
            }
        }
    }
}
