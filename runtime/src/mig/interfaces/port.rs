use crate::darwin::abi::{
    IdentityPort, KernReturn, MachMsgReturn, MachPortRight, MigReturn, MPO_CONTEXT_AS_GUARD,
    MPO_INSERT_SEND_RIGHT, MPO_QLIMIT, MPO_REPLY_PORT,
};
use crate::darwin::{Process, TrapFrame};
use crate::mig::decoder::{MigDecoder, PortDisposition};
use crate::mig::encoder::MigEncoder;
use crate::mig::ids::{MachPortFlavor, MachPortRoutine, MigSubsystemId, NotifyRoutine};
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
        let rcv_cap = a[6] as u32;
        match MachPortRoutine::from_raw(request.id)? {
            MachPortRoutine::Type => {
                if request.size != 36 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 40 {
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
                let size = if ret_code == KernReturn::Success.code() {
                    MigEncoder::write_word(&mut reply, 36, ptype);
                    40
                } else {
                    36
                };
                Some(MigReply::Buffer {
                    bytes: reply,
                    size,
                    complex: false,
                })
            }
            MachPortRoutine::Allocate => {
                // __Request__mach_port_allocate_t (36B): NDR(24..32), right(32..36).
                // __Reply__mach_port_allocate_t (40B): NDR(24..32), RetCode(32..36), name(36..40).
                if request.size != 36 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let Some(right) = MachPortRight::from_raw(request.word(32)?) else {
                    return Some(MigReply::kern_return(KernReturn::InvalidValue));
                };
                let allocated = match right {
                    MachPortRight::Receive => process.ports.construct(0),
                    MachPortRight::PortSet => process
                        .ports
                        .allocate_port_set()
                        .ok_or(KernReturn::ResourceShortage.code()),
                    _ => Err(KernReturn::InvalidValue.code()),
                };
                match allocated {
                    Ok(name) => {
                        let mut reply = [0u8; 72];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, name);
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: 40,
                            complex: false,
                        })
                    }
                    Err(err) => Some(MigReply::failure(err)),
                }
            }
            MachPortRoutine::Destroy => {
                // __Request__mach_port_destroy_t (36B): NDR(24..32), name(32..36).
                if request.size != 36 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let name = request.word(32)?;
                let ret = if let Some(res) = crate::darwin::xpc::drop_send_once(process, name) {
                    res
                } else {
                    process.ports.destroy_name(name)
                };
                Some(MigReply::success_scalar(ret))
            }
            MachPortRoutine::Deallocate => {
                // __Request__mach_port_deallocate_t (36B): NDR(24..32), name(32..36).
                if request.size != 36 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let name = request.word(32)?;
                if name == 0 || name == u32::MAX {
                    return Some(MigReply::kern_return(KernReturn::Success));
                }
                let ret = if let Some(res) = crate::darwin::xpc::drop_send_once(process, name) {
                    res
                } else {
                    process.ports.deallocate(name)
                };
                Some(MigReply::success_scalar(ret))
            }
            MachPortRoutine::GetRefs => {
                // __Request__mach_port_get_refs_t (40B): NDR(24..32), name(32..36), right(36..40).
                if request.size != 40 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let name = request.word(32)?;
                let Some(right) = MachPortRight::from_raw(request.word(36)?) else {
                    return Some(MigReply::kern_return(KernReturn::InvalidValue));
                };
                match process.ports.get_refs(name, right) {
                    Ok(refs) => {
                        let mut reply = [0u8; 72];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, refs);
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: 40,
                            complex: false,
                        })
                    }
                    Err(err) => Some(MigReply::failure(err)),
                }
            }
            MachPortRoutine::ModRefs => {
                // __Request__mach_port_mod_refs_t (44B): NDR(24..32), name(32), right(36), delta(40).
                if request.size != 44 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let name = request.word(32)?;
                let Some(right) = MachPortRight::from_raw(request.word(36)?) else {
                    return Some(MigReply::kern_return(KernReturn::InvalidValue));
                };
                let delta = request.word(40)? as i32;
                let ret = match right {
                    MachPortRight::Send => process.ports.modify_send_refs(name, delta),
                    MachPortRight::Receive => match delta {
                        0 if process.ports.has_receive(name) => KernReturn::Success.code(),
                        -1 => process.ports.destroy(name),
                        d if d < -1 => KernReturn::InvalidValue.code(),
                        _ => KernReturn::UrefsOverflow.code(),
                    },
                    MachPortRight::SendOnce => match delta {
                        0 if process.ports.send_once_target(name).is_some() => {
                            KernReturn::Success.code()
                        }
                        -1 => crate::darwin::xpc::drop_send_once(process, name)
                            .unwrap_or(KernReturn::InvalidRight.code()),
                        d if d < -1 => KernReturn::InvalidValue.code(),
                        _ => KernReturn::UrefsOverflow.code(),
                    },
                    MachPortRight::PortSet => process.ports.modify_port_set_refs(name, delta),
                    MachPortRight::DeadName => process.ports.modify_dead_name_refs(name, delta),
                };
                Some(MigReply::success_scalar(ret))
            }
            MachPortRoutine::SetMscount => {
                // __Request__mach_port_set_mscount_t (40B): NDR(24..32), name(32), mscount(36).
                if request.size != 40 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let name = request.word(32)?;
                if let Err(err) = process.ports.port_type(name) {
                    return Some(MigReply::failure(err));
                }
                if !process.ports.has_receive(name) {
                    return Some(MigReply::kern_return(KernReturn::InvalidRight));
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
            MachPortRoutine::MoveMember => {
                // __Request__mach_port_move_member_t (40B): NDR(24..32), member(32), after(36).
                if request.size != 40 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let ret = process
                    .ports
                    .move_member(request.word(32)?, request.word(36)?);
                Some(MigReply::success_scalar(ret))
            }
            MachPortRoutine::RequestNotification => {
                // __Request__mach_port_request_notification_t (60B, complex):
                // msgh_body(24), notify port desc(28..40), NDR(40..48), name(48), msgid(52), sync(56).
                // __Reply__mach_port_request_notification_t (40B, complex):
                // msgh_body(24), previous port desc(28..40).
                if request.size != 60
                    || !request.is_complex()
                    || request.word(24)? != 1
                    || !request.has_ndr_at(40)
                {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let notify_desc = MigDecoder::parse_port_descriptor(request, 28)?;
                let name = request.word(48)?;
                let msgid = request.word(52)?;
                match process.ports.request_notification(
                    name,
                    msgid,
                    notify_desc.name,
                    notify_desc.disposition,
                ) {
                    Ok(previous) => {
                        let mut reply = [0u8; 72];
                        MigEncoder::write_word(&mut reply, 24, 1);
                        let disp = if previous != 0 {
                            PortDisposition::MoveSendOnce
                        } else {
                            PortDisposition::MoveSendOnce
                        };
                        MigEncoder::write_port_descriptor(&mut reply, 28, previous, disp);
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: 40,
                            complex: true,
                        })
                    }
                    Err(err) => Some(MigReply::failure(err)),
                }
            }
            MachPortRoutine::InsertRight => {
                // __Request__mach_port_insert_right_t (52B, complex):
                // msgh_body(24), poly port desc(28..40), NDR(40..48), name(48).
                if request.size != 52
                    || !request.is_complex()
                    || request.word(24)? != 1
                    || !request.has_ndr_at(40)
                {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let poly = MigDecoder::parse_port_descriptor(request, 28)?;
                let name = request.word(48)?;
                let Some(disp) = PortDisposition::from_raw(poly.disposition) else {
                    return Some(MigReply::kern_return(KernReturn::InvalidValue));
                };
                if name != poly.name || name == u32::MAX {
                    return Some(MigReply::kern_return(KernReturn::NotSupported));
                }
                let ret = match disp {
                    PortDisposition::MakeSend => process.ports.insert_send(name, true),
                    PortDisposition::CopySend | PortDisposition::MoveSend => {
                        process.ports.insert_send(name, false)
                    }
                    _ => KernReturn::NotSupported.code(),
                };
                Some(MigReply::success_scalar(ret))
            }
            MachPortRoutine::ExtractRight => {
                // Layout checked against Apple MIG generated from mach_port.defs:
                // request=40; success=40 with one port descriptor and no NDR;
                // failure=36 with NDR/kern_return_t. See run_apple_mig_oracle.py.
                if request.size != 40 || request.is_complex() || !request.has_ndr_at(24) {
                    if rcv_cap < 36 {
                        return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                    }
                    return Some(MigReply::failure(MigReturn::BadArguments.code()));
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let name = request.word(32)?;
                match PortDisposition::from_raw(request.word(36)?) {
                    Some(PortDisposition::MakeSendOnce) => {
                        match process.ports.make_send_once(name) {
                            Ok(alias) => {
                                let mut bytes = [0u8; 72];
                                MigEncoder::write_word(&mut bytes, 24, 1);
                                MigEncoder::write_port_descriptor(
                                    &mut bytes,
                                    28,
                                    alias,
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
                    Some(PortDisposition::MakeSend) => {
                        if let Err(err) = process.ports.port_type(name) {
                            return Some(MigReply::failure(err));
                        }
                        if !process.ports.has_receive(name) {
                            return Some(MigReply::kern_return(KernReturn::InvalidRight));
                        }
                        if !process.ports.acquire_send(name) {
                            return Some(MigReply::kern_return(KernReturn::UrefsOverflow));
                        }
                        let mut bytes = [0u8; 72];
                        MigEncoder::write_word(&mut bytes, 24, 1);
                        MigEncoder::write_port_descriptor(
                            &mut bytes,
                            28,
                            name,
                            PortDisposition::MoveSend,
                        );
                        Some(MigReply::Buffer {
                            bytes,
                            size: 40,
                            complex: true,
                        })
                    }
                    Some(PortDisposition::CopySend) => {
                        if let Err(err) = process.ports.port_type(name) {
                            return Some(MigReply::failure(err));
                        }
                        if !process.ports.has_send(name) {
                            return Some(MigReply::kern_return(KernReturn::InvalidRight));
                        }
                        if !process.ports.acquire_send(name) {
                            return Some(MigReply::kern_return(KernReturn::UrefsOverflow));
                        }
                        let mut bytes = [0u8; 72];
                        MigEncoder::write_word(&mut bytes, 24, 1);
                        MigEncoder::write_port_descriptor(
                            &mut bytes,
                            28,
                            name,
                            PortDisposition::MoveSend,
                        );
                        Some(MigReply::Buffer {
                            bytes,
                            size: 40,
                            complex: true,
                        })
                    }
                    _ => Some(MigReply::kern_return(KernReturn::NotSupported)),
                }
            }
            MachPortRoutine::GetAttributes => {
                // __Request__mach_port_get_attributes_t (44B):
                // NDR(24..32), name(32), flavor(36), port_info_outCnt(40).
                if request.size != 44 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                let name = request.word(32)?;
                let Some(flavor) = MachPortFlavor::from_raw(request.word(36)?) else {
                    return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                };
                let max_count = request.word(40)?;
                match flavor {
                    MachPortFlavor::Limits => {
                        if max_count < 1 {
                            return Some(MigReply::kern_return(KernReturn::Failure));
                        }
                        if name == 0 || name == u32::MAX {
                            if rcv_cap < 40 {
                                return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                            }
                            let mut reply = [0u8; 72];
                            MigEncoder::write_ndr(&mut reply, 24);
                            MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                            MigEncoder::write_word(&mut reply, 36, 0);
                            return Some(MigReply::Buffer {
                                bytes: reply,
                                size: 40,
                                complex: false,
                            });
                        }
                        let limit = match process.ports.queue_limit(name) {
                            Ok(v) => v,
                            Err(err) => return Some(MigReply::failure(err)),
                        };
                        if rcv_cap < 44 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut reply = [0u8; 72];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, 1);
                        MigEncoder::write_word(&mut reply, 40, limit);
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: 44,
                            complex: false,
                        })
                    }
                    MachPortFlavor::ReceiveStatus => {
                        // mach_port_status_t = 10 u32 words (40 bytes), reply = 80 bytes.
                        const STATUS_WORDS: u32 = 10;
                        const REPLY_SIZE: usize = 40 + (STATUS_WORDS as usize) * 4;
                        if max_count < STATUS_WORDS {
                            return Some(MigReply::kern_return(KernReturn::Failure));
                        }
                        let qlimit = match process.ports.queue_limit(name) {
                            Ok(v) => v,
                            Err(err) => return Some(MigReply::failure(err)),
                        };
                        if rcv_cap < REPLY_SIZE as u32 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let pset_count = process.ports.member_pset_count(name);
                        let srights = u32::from(process.ports.has_send(name));
                        let (pdrequest, nsrequest) = match process.ports.notification_info(name) {
                            Some((id, _)) if id == NotifyRoutine::PortDestroyed.raw() => (1, 0),
                            Some((id, _)) if id == NotifyRoutine::NoSenders.raw() => (0, 1),
                            _ => (0, 0),
                        };
                        let mut reply = vec![0u8; REPLY_SIZE];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, STATUS_WORDS);
                        MigEncoder::write_word(&mut reply, 40, pset_count); // mps_pset
                        MigEncoder::write_word(&mut reply, 52, qlimit); // mps_qlimit
                        MigEncoder::write_word(&mut reply, 64, srights); // mps_srights
                        MigEncoder::write_word(&mut reply, 68, pdrequest); // mps_pdrequest
                        MigEncoder::write_word(&mut reply, 72, nsrequest); // mps_nsrequest
                        Some(MigReply::LargeBuffer {
                            bytes: reply,
                            complex: false,
                        })
                    }
                    MachPortFlavor::DnrequestsSize => {
                        if max_count < 1 {
                            return Some(MigReply::kern_return(KernReturn::Failure));
                        }
                        if let Err(err) = process.ports.port_type(name) {
                            return Some(MigReply::failure(err));
                        }
                        if rcv_cap < 44 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut reply = [0u8; 72];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, 1);
                        MigEncoder::write_word(&mut reply, 40, 0);
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: 44,
                            complex: false,
                        })
                    }
                    MachPortFlavor::GuardInfo => {
                        if max_count < 2 {
                            return Some(MigReply::kern_return(KernReturn::Failure));
                        }
                        if let Err(err) = process.ports.port_type(name) {
                            return Some(MigReply::failure(err));
                        }
                        if !process.ports.has_receive(name) {
                            return Some(MigReply::kern_return(KernReturn::InvalidRight));
                        }
                        if rcv_cap < 48 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let guard = process.ports.guard(name).unwrap_or(0);
                        let mut reply = [0u8; 72];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, 2);
                        MigEncoder::write_quad(&mut reply, 40, guard);
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: 48,
                            complex: false,
                        })
                    }
                    _ => Some(MigReply::kern_return(KernReturn::InvalidArgument)),
                }
            }
            MachPortRoutine::SetAttributes => {
                if request.size < 44 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let count = request.word(40)? as usize;
                if count > 17 || request.size != 44 + 4 * count {
                    return None;
                }
                let name = request.word(32)?;
                let error = match MachPortFlavor::from_raw(request.word(36)?) {
                    Some(MachPortFlavor::Limits) => {
                        if count == 0 {
                            KernReturn::Failure.code()
                        } else {
                            process
                                .ports
                                .set_queue_limit(name, request.word(44)?)
                                .err()
                                .unwrap_or(KernReturn::Success.code())
                        }
                    }
                    Some(
                        MachPortFlavor::Tempowner
                        | MachPortFlavor::ImportanceReceiver
                        | MachPortFlavor::DenapReceiver,
                    ) => {
                        if let Err(err) = process.ports.port_type(name) {
                            err
                        } else if !process.ports.has_receive(name) {
                            KernReturn::InvalidRight.code()
                        } else {
                            KernReturn::Success.code()
                        }
                    }
                    _ => KernReturn::InvalidArgument.code(),
                };
                Some(MigReply::success_scalar(error))
            }
            MachPortRoutine::InsertMember => {
                if request.size != 40 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let ret = process
                    .ports
                    .insert_member(request.word(32)?, request.word(36)?);
                Some(MigReply::success_scalar(ret))
            }
            MachPortRoutine::ExtractMember => {
                if request.size != 40 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let ret = process
                    .ports
                    .extract_member(request.word(32)?, request.word(36)?);
                Some(MigReply::success_scalar(ret))
            }
            MachPortRoutine::GetContext => {
                if request.size != 36 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 44 {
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
                let size = if ret_code == KernReturn::Success.code() {
                    MigEncoder::write_quad(&mut reply, 36, ctx);
                    44
                } else {
                    36
                };
                Some(MigReply::Buffer {
                    bytes: reply,
                    size,
                    complex: false,
                })
            }
            MachPortRoutine::SetContext => {
                // Apple ARM64 packed MIG layout (__Request__mach_port_set_context_t):
                // size = 44 (name@32, context@36). Also accept 48-byte unpacked form (context@40).
                if !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                let ctx = match request.size {
                    44 => request.quad(36)?,
                    48 => request.quad(40)?,
                    _ => return None,
                };
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let port_name = request.word(32)?;
                let ret_code = process.ports.set_context(port_name, ctx);
                Some(MigReply::success_scalar(ret_code))
            }
            MachPortRoutine::Construct => {
                // __Request__mach_port_construct_t (60B, complex):
                // msgh_body(24), options OOL descriptor(28..44), NDR(44..52), context(52..60).
                // __Reply__mach_port_construct_t (40B): NDR(24..32), RetCode(32), name(36).
                if request.size != 60
                    || !request.is_complex()
                    || request.word(24)? != 1
                    || !request.has_ndr_at(44)
                {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let ool = MigDecoder::parse_ool_descriptor(request, 28)?;
                let context = request.quad(52)?;
                let (flags, qlimit) = if ool.address != 0 && ool.size >= 8 {
                    let Some(read) = process.copy_in else {
                        return Some(MigReply::kern_return(KernReturn::MemoryError));
                    };
                    let mut opts = [0u8; 8];
                    if unsafe { read(process.host_context, ool.address, opts.as_mut_ptr(), 8) } != 0
                    {
                        return Some(MigReply::kern_return(KernReturn::MemoryError));
                    }
                    (
                        u32::from_le_bytes(opts[0..4].try_into().unwrap()),
                        u32::from_le_bytes(opts[4..8].try_into().unwrap()),
                    )
                } else {
                    (0, 0)
                };
                let construct_flags = if flags & MPO_REPLY_PORT != 0 {
                    MPO_REPLY_PORT
                } else if flags & MPO_INSERT_SEND_RIGHT != 0 {
                    MPO_INSERT_SEND_RIGHT
                } else {
                    0
                };
                let name = match process.ports.construct(construct_flags) {
                    Ok(n) => n,
                    Err(err) => return Some(MigReply::failure(err)),
                };
                if flags & MPO_QLIMIT != 0 {
                    if let Err(err) = process.ports.set_queue_limit(name, qlimit) {
                        process.ports.discard_unpublished(name);
                        return Some(MigReply::failure(err));
                    }
                }
                if flags & MPO_CONTEXT_AS_GUARD != 0 {
                    let strict = (flags & 0x04) != 0; // MPO_STRICT
                    let err = process.ports.apply_guard(name, context, strict);
                    if err != KernReturn::Success.code() {
                        process.ports.discard_unpublished(name);
                        return Some(MigReply::failure(err));
                    }
                } else if context != 0 {
                    let _ = process.ports.set_context(name, context);
                }
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                MigEncoder::write_word(&mut reply, 36, name);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: false,
                })
            }
            MachPortRoutine::Destruct => {
                if request.size != 48 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let port_name = request.word(32)?;
                let delta = request.word(36)? as i32;
                let guard = request.quad(40)?;
                let ret_code = process.ports.destruct(port_name, delta, guard);
                Some(MigReply::success_scalar(ret_code))
            }
            MachPortRoutine::Guard => {
                // __Request__mach_port_guard_t (48B): NDR(24..32), name(32), guard(36..44), strict(44).
                if request.size != 48 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let ret = process.ports.apply_guard(
                    request.word(32)?,
                    request.quad(36)?,
                    request.word(44)? != 0,
                );
                Some(MigReply::success_scalar(ret))
            }
            MachPortRoutine::Unguard => {
                // __Request__mach_port_unguard_t (44B): NDR(24..32), name(32), guard(36..44).
                if request.size != 44 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let ret = process
                    .ports
                    .remove_guard(request.word(32)?, request.quad(36)?);
                Some(MigReply::success_scalar(ret))
            }
            MachPortRoutine::GuardWithFlags => {
                // __Request__mach_port_guard_with_flags_t (52B): NDR(24..32), name(32), guard(36..44), flags(44..52).
                if request.size != 52 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let flags = request.quad(44)?;
                let strict = (flags & 0x1) != 0; // MPG_STRICT
                let ret = process
                    .ports
                    .apply_guard(request.word(32)?, request.quad(36)?, strict);
                Some(MigReply::success_scalar(ret))
            }
            MachPortRoutine::SwapGuard => {
                // __Request__mach_port_swap_guard_t (52B): NDR(24..32), name(32), old_guard(36..44), new_guard(44..52).
                if request.size != 52 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let ret = process.ports.swap_guard(
                    request.word(32)?,
                    request.quad(36)?,
                    request.quad(44)?,
                );
                Some(MigReply::success_scalar(ret))
            }
            MachPortRoutine::SpaceBasicInfo => {
                // __Request__mach_port_space_basic_info_t (24B).
                // __Reply__mach_port_space_basic_info_t (60B): NDR(24..32), RetCode(32), ipc_info_space_basic_t(36..60).
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                if rcv_cap < 60 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let (table_size, table_next, table_inuse) = process.ports.space_basic_info();
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                MigEncoder::write_word(&mut reply, 36, 0xfc); // iisb_genno_mask
                MigEncoder::write_word(&mut reply, 40, table_size);
                MigEncoder::write_word(&mut reply, 44, table_next);
                MigEncoder::write_word(&mut reply, 48, table_inuse);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 60,
                    complex: false,
                })
            }
            MachPortRoutine::SpecialReplyPortResetLink => {
                if request.size != 36 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let name = request.word(32)?;
                if !process.ports.has_receive(name) {
                    return Some(MigReply::kern_return(KernReturn::InvalidRight));
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
            _ => {
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::NotSupported))
            }
        }
    }
}
