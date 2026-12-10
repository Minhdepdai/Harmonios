use crate::darwin::abi::{IdentityPort, KernReturn, MachMsgReturn, MigReturn};
use crate::darwin::{Process, TrapFrame};
use crate::mig::decoder::PortDisposition;
use crate::mig::encoder::MigEncoder;
use crate::mig::ids::{MachPortFlavor, MachPortRoutine, MigSubsystemId};
use crate::mig::message::{MachMessage, MigReply};
use crate::mig::registry::MigSubsystem;

pub struct PortSubsystem;

impl MigSubsystem for PortSubsystem {
    fn subsystem_id(&self) -> u32 {
        MigSubsystemId::MachPort.raw()
    }

    fn can_handle(&self, id: u32) -> bool {
        MachPortRoutine::from_raw(id).is_some()
    }

    fn dispatch(
        &self,
        process: &Process,
        frame: &TrapFrame,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        if request.remote != IdentityPort::Task.raw() {
            return None;
        }
        let a = frame.arguments;
        match MachPortRoutine::from_raw(request.id)? {
            MachPortRoutine::ExtractRight => {
                // Layout checked against Apple MIG generated from mach_port.defs:
                // request=40; success=40 with one port descriptor and no NDR;
                // failure=36 with NDR/kern_return_t. See run_apple_mig_oracle.py.
                if request.size != 40 || request.is_complex() || !request.has_ndr_at(24) {
                    if a[6] < 36 {
                        return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                    }
                    return Some(MigReply::failure(MigReturn::BadArguments.code()));
                }
                if a[6] < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                // Other dispositions need independent move/copy ownership rules.
                if PortDisposition::from_raw(request.word(36)?)
                    != Some(PortDisposition::MakeSendOnce)
                {
                    return Some(MigReply::kern_return(KernReturn::NotSupported));
                }
                match process.ports.make_send_once(request.word(32)?) {
                    Ok(name) => {
                        let mut bytes = [0u8; 72];
                        MigEncoder::write_word(&mut bytes, 24, 1);
                        MigEncoder::write_port_descriptor(
                            &mut bytes,
                            28,
                            name,
                            PortDisposition::MoveSendOnce,
                        );
                        Some(MigReply::Buffer {
                            bytes,
                            size: 40,
                            complex: true,
                        })
                    }
                    Err(error) => Some(MigReply::failure(error)),
                }
            }
            MachPortRoutine::Type => {
                if request.size < 36 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if (a[6] as u32) < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let port_name = request.word(32)?;
                let (ret_code, ptype) = match process.ports.port_type(port_name) {
                    Ok(t) => (KernReturn::Success.code(), t),
                    Err(err) => (err, 0),
                };
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, ret_code);
                MigEncoder::write_word(&mut reply, 36, ptype);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: false,
                })
            }
            MachPortRoutine::SetAttributes => {
                if request.size < 44 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if (a[6] as u32) < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let count = request.word(40)? as usize;
                if count > 17 || request.size != 44 + 4 * count {
                    return None;
                }
                let error = if MachPortFlavor::from_raw(request.word(36)?)
                    != Some(MachPortFlavor::Limits)
                {
                    KernReturn::InvalidArgument.code()
                } else if count == 0 {
                    KernReturn::Failure.code()
                } else {
                    process
                        .ports
                        .set_queue_limit(request.word(32)?, request.word(44)?)
                        .err()
                        .unwrap_or(KernReturn::Success.code())
                };
                Some(MigReply::success_scalar(error))
            }
            MachPortRoutine::GetContext => {
                if request.size < 36 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if (a[6] as u32) < 44 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let port_name = request.word(32)?;
                let (ret_code, ctx) = match process.ports.get_context(port_name) {
                    Ok(ctx) => (KernReturn::Success.code(), ctx),
                    Err(err) => (err, 0),
                };
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, ret_code);
                MigEncoder::write_quad(&mut reply, 36, ctx);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 44,
                    complex: false,
                })
            }
            MachPortRoutine::SetContext => {
                if request.size < 48 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if (a[6] as u32) < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let port_name = request.word(32)?;
                let ctx = request.quad(40)?;
                let ret_code = process.ports.set_context(port_name, ctx);
                Some(MigReply::success_scalar(ret_code))
            }
            MachPortRoutine::Destruct => {
                if request.size < 48 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if (a[6] as u32) < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let port_name = request.word(32)?;
                let delta = request.word(36)? as i32;
                let guard = request.quad(40)?;
                let ret_code = process.ports.destruct(port_name, delta, guard);
                Some(MigReply::success_scalar(ret_code))
            }
            MachPortRoutine::AllocateName
            | MachPortRoutine::Allocate
            | MachPortRoutine::SetMscount
            | MachPortRoutine::Construct => {
                if request.size < 36 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if (a[6] as u32) < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
        }
    }
}
