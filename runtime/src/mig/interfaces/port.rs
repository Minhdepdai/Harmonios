use crate::darwin::abi::{
    IdentityPort, KernReturn, MachMsgReturn, MachPortRight, MigReturn, MPO_CONTEXT_AS_GUARD,
    MPO_INSERT_SEND_RIGHT, MPO_QLIMIT, MPO_REPLY_PORT, MPO_STRICT,
};
use crate::darwin::vpm_proc;
use crate::darwin::{Process, TrapFrame};
use crate::mig::decoder::{MigDecoder, PortDisposition};
use crate::mig::encoder::MigEncoder;
use crate::mig::ids::{MachPortFlavor, MachPortRoutine, MigSubsystemId, NotifyRoutine};
use crate::mig::message::{MachMessage, MigReply};
use crate::mig::registry::MigSubsystem;
use std::sync::atomic::Ordering;

pub struct PortSubsystem;

impl PortSubsystem {
    fn write_port_status_words(process: &Process, name: u32, buf: &mut [u8], base: usize, qlimit: u32) {
        let pset_count = process.ports.member_pset_count(name);
        let seqno = process.ports.seqno(name).unwrap_or(0);
        let mscount = process.ports.mscount(name).unwrap_or(0);
        let sorights = process.ports.self_send_once_refs(name);
        let srights = u32::from(process.ports.has_send(name));
        let (mut pdrequest, nsrequest) = match process.ports.notification_info(name) {
            Some((id, _)) if id == NotifyRoutine::PortDestroyed.raw() => (1, 0),
            Some((id, _)) if id == NotifyRoutine::NoSenders.raw() => (0, 1),
            _ => (0, 0),
        };
        if pdrequest == 0 && process.mach_hub.has_port_destroyed_notify(process.pid, name) {
            pdrequest = 1;
        }
        let flags = if process.ports.is_service_throttled(name).unwrap_or(false) {
            0x10u32
        } else {
            0u32
        };
        MigEncoder::write_word(buf, base, pset_count); // mps_pset
        MigEncoder::write_word(buf, base + 4, seqno); // mps_seqno
        MigEncoder::write_word(buf, base + 8, mscount); // mps_mscount
        MigEncoder::write_word(buf, base + 12, qlimit); // mps_qlimit
        MigEncoder::write_word(buf, base + 20, sorights); // mps_sorights
        MigEncoder::write_word(buf, base + 24, srights); // mps_srights
        MigEncoder::write_word(buf, base + 28, pdrequest); // mps_pdrequest
        MigEncoder::write_word(buf, base + 32, nsrequest); // mps_nsrequest
        MigEncoder::write_word(buf, base + 36, flags); // mps_flags
    }

    fn resolve_kobject(process: &Process, name: u32) -> Result<(u32, u64), u32> {
        let (stored_type, stored_addr) = process.ports.kobject(name)?;
        if stored_type != 0 {
            let addr = if stored_addr != 0 {
                stored_addr
            } else if name == IdentityPort::Task.raw() {
                u64::from(process.pid)
            } else if name == IdentityPort::Thread.raw() {
                process.thread_id
            } else if name == IdentityPort::Host.raw() {
                1
            } else {
                u64::from(name)
            };
            return Ok((stored_type, addr));
        }
        // IKOT_NONE=0, IKOT_THREAD_CONTROL=1, IKOT_TASK_CONTROL=2, IKOT_HOST=3,
        // IKOT_TIMER=24, IKOT_CLOCK=25, IKOT_SEMAPHORE=26, IKOT_NAMED_ENTRY=27,
        // IKOT_IOKIT_CONNECT=28, IKOT_IOKIT_OBJECT=29, IKOT_VOUCHER=37
        if name == IdentityPort::Thread.raw()
            || process.thread_objects.contains(name)
            || process.is_known_thread_port(name)
        {
            let tid = process
                .thread_objects
                .thread_id_for_port(name)
                .unwrap_or(process.thread_id);
            return Ok((1, tid));
        }
        if name == IdentityPort::Task.raw() {
            return Ok((2, u64::from(process.pid)));
        }
        if name == IdentityPort::Host.raw() {
            return Ok((3, 1));
        }
        if name != 0 && name == process.clock_port.load(Ordering::Acquire) {
            return Ok((25, u64::from(name)));
        }
        if process.mach_hub.lookup_memory_entry(process.pid, name).is_some() {
            return Ok((27, u64::from(name)));
        }
        if name != 0
            && (name == process.io_main_port.load(Ordering::Acquire)
                || name == process.io_registry_port.load(Ordering::Acquire)
                || name == process.io_display_service_port.load(Ordering::Acquire))
        {
            return Ok((29, u64::from(name)));
        }
        if process.ports.voucher_persona(name).is_some() {
            return Ok((37, u64::from(name)));
        }
        if process.ports.is_timer(name) {
            return Ok((24, u64::from(name)));
        }
        Ok((0, 0))
    }
}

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
        let rcv_cap = frame.arguments[6] as u32;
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
                    MachPortRight::DeadName => process
                        .ports
                        .allocate_dead_name()
                        .ok_or(KernReturn::ResourceShortage.code()),
                    MachPortRight::Send | MachPortRight::SendOnce | MachPortRight::LabelH => {
                        Err(KernReturn::InvalidValue.code())
                    }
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
            MachPortRoutine::AllocateQos => {
                // __Request__mach_port_allocate_qos_t (44B): NDR(24..32), right(32), qos.flags(36), qos.len(40)
                // __Reply__mach_port_allocate_qos_t (48B): NDR(24..32), RetCode(32), qos.flags(36), qos.len(40), name(44)
                if request.size != 44 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 48 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let Some(right) = MachPortRight::from_raw(request.word(32)?) else {
                    return Some(MigReply::kern_return(KernReturn::InvalidValue));
                };
                let qos_flags = request.word(36)?;
                let qos_len = request.word(40)?;
                let allocated = match right {
                    MachPortRight::Receive => process.ports.construct(0),
                    MachPortRight::PortSet => process
                        .ports
                        .allocate_port_set()
                        .ok_or(KernReturn::ResourceShortage.code()),
                    MachPortRight::DeadName => process
                        .ports
                        .allocate_dead_name()
                        .ok_or(KernReturn::ResourceShortage.code()),
                    MachPortRight::Send | MachPortRight::SendOnce | MachPortRight::LabelH => {
                        Err(KernReturn::InvalidValue.code())
                    }
                };
                match allocated {
                    Ok(name) => {
                        process.ports.set_qos(name, qos_flags, qos_len);
                        let mut reply = [0u8; 72];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, qos_flags);
                        MigEncoder::write_word(&mut reply, 40, qos_len);
                        MigEncoder::write_word(&mut reply, 44, name);
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: 48,
                            complex: false,
                        })
                    }
                    Err(err) => Some(MigReply::failure(err)),
                }
            }
            MachPortRoutine::AllocateFull => {
                // __Request__mach_port_allocate_full_t (64B complex):
                // msgh_body(24), proto(28..40), NDR(40..48), right(48), qos.flags(52), qos.len(56), name(60).
                // Also support simple 48B layout (NDR@24, right@32, qos@36..44, name@44).
                let (proto, right_raw, qos_flags, qos_len) =
                    if request.is_complex() && request.size == 64 && request.word(24)? == 1 && request.has_ndr_at(40) {
                        let desc = MigDecoder::parse_port_descriptor(request, 28)?;
                        (desc.name, request.word(48)?, request.word(52)?, request.word(56)?)
                    } else if !request.is_complex() && request.size >= 44 && request.has_ndr_at(24) {
                        (0, request.word(32)?, request.word(36)?, request.word(40)?)
                    } else {
                        return None;
                    };
                if rcv_cap < 48 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let Some(right) = MachPortRight::from_raw(right_raw) else {
                    return Some(MigReply::kern_return(KernReturn::InvalidValue));
                };
                let allocated = match right {
                    MachPortRight::Receive => process.ports.construct(0),
                    MachPortRight::PortSet => process
                        .ports
                        .allocate_port_set()
                        .ok_or(KernReturn::ResourceShortage.code()),
                    MachPortRight::DeadName => process
                        .ports
                        .allocate_dead_name()
                        .ok_or(KernReturn::ResourceShortage.code()),
                    MachPortRight::Send | MachPortRight::SendOnce | MachPortRight::LabelH => {
                        Err(KernReturn::InvalidValue.code())
                    }
                };
                match allocated {
                    Ok(name) => {
                        process.ports.set_qos(name, qos_flags, qos_len);
                        if proto != 0 && right == MachPortRight::Receive && process.ports.has_port_set(proto) {
                            let _ = process.ports.insert_member(name, proto);
                        }
                        let mut reply = [0u8; 72];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, qos_flags);
                        MigEncoder::write_word(&mut reply, 40, qos_len);
                        MigEncoder::write_word(&mut reply, 44, name);
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: 48,
                            complex: false,
                        })
                    }
                    Err(err) => Some(MigReply::failure(err)),
                }
            }
            MachPortRoutine::Destroy => {
                if request.size != 36 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let name = request.word(32)?;
                let ret = if let Some(res) =
                    crate::darwin::xpc::drop_alias_or_external_send_once(process, name)
                {
                    res
                } else {
                    let r = if vpm_proc::is_simulator_mode() && process.ports.has_receive(name) {
                        let _ = process
                            .mach_hub
                            .notify_receive_port_destroyed(process.pid, name, false);
                        process.ports.destruct_relaxed(name, -i32::MAX)
                    } else {
                        process.ports.destroy_name(name)
                    };
                    process.xpc.notify();
                    r
                };
                if !process.ports.has_send(name) && !process.ports.has_receive(name) {
                    crate::darwin::iokit_sim::remove_port(process.pid, name);
                    process.mach_hub.unbind_deallocated_port(process.pid, name);
                }
                Some(MigReply::success_scalar(ret))
            }
            MachPortRoutine::Deallocate => {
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
                let ret = if let Some(res) =
                    crate::darwin::xpc::drop_alias_or_external_send_once(process, name)
                {
                    res
                } else {
                    let r = process.ports.deallocate(name);
                    if r == KernReturn::InvalidRight.code() {
                        crate::darwin::xpc::drop_self_send_once(process, name).unwrap_or(r)
                    } else {
                        r
                    }
                };
                if !process.ports.has_send(name) && !process.ports.has_receive(name) {
                    crate::darwin::iokit_sim::remove_port(process.pid, name);
                    process.mach_hub.unbind_deallocated_port(process.pid, name);
                }
                Some(MigReply::success_scalar(ret))
            }
            MachPortRoutine::GetRefs => {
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
                    MachPortRight::Send => {
                        let res = process.ports.modify_send_refs(name, delta);
                        if !process.ports.has_send(name) && !process.ports.has_receive(name) {
                            crate::darwin::iokit_sim::remove_port(process.pid, name);
                            process.mach_hub.unbind_deallocated_port(process.pid, name);
                        }
                        res
                    }
                    MachPortRight::Receive => match delta {
                        0 if process.ports.has_receive(name) => KernReturn::Success.code(),
                        -1 => {
                            let rescued = if vpm_proc::is_simulator_mode() {
                                let keep_send = process.ports.has_send(name);
                                process
                                    .mach_hub
                                    .notify_receive_port_destroyed(process.pid, name, keep_send)
                            } else {
                                false
                            };
                            let r = if rescued {
                                process.ports.destruct_relaxed_with_rescue(name, 0, true)
                            } else if vpm_proc::is_simulator_mode() {
                                process.ports.destruct_relaxed_with_rescue(name, 0, false)
                            } else {
                                process.ports.destroy(name)
                            };
                            process.xpc.notify();
                            r
                        }
                        d if d < -1 => KernReturn::InvalidValue.code(),
                        _ => KernReturn::UrefsOverflow.code(),
                    },
                    MachPortRight::SendOnce => match delta {
                        0 if process.ports.send_once_target(name).is_some()
                            || process.ports.self_send_once_refs(name) > 0 =>
                        {
                            KernReturn::Success.code()
                        }
                        d if d < 0 => {
                            if let Some(res) = crate::darwin::xpc::drop_send_once(process, name) {
                                for _ in 1..d.saturating_neg() {
                                    let _ = crate::darwin::xpc::drop_send_once(process, name);
                                }
                                res
                            } else if vpm_proc::is_simulator_mode() {
                                KernReturn::Success.code()
                            } else {
                                KernReturn::InvalidRight.code()
                            }
                        }
                        _ => KernReturn::UrefsOverflow.code(),
                    },
                    MachPortRight::PortSet => process.ports.modify_port_set_refs(name, delta),
                    MachPortRight::DeadName => process.ports.modify_dead_name_refs(name, delta),
                    MachPortRight::LabelH => KernReturn::InvalidValue.code(),
                };
                Some(MigReply::success_scalar(ret))
            }
            MachPortRoutine::SetMscount => {
                if request.size != 40 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let name = request.word(32)?;
                let mscount = request.word(36)?;
                let ret = process.ports.set_mscount(name, mscount);
                Some(MigReply::success_scalar(ret))
            }
            MachPortRoutine::SetSeqno => {
                if request.size != 40 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let name = request.word(32)?;
                let seqno = request.word(36)?;
                let ret = process.ports.set_seqno(name, seqno);
                Some(MigReply::success_scalar(ret))
            }
            MachPortRoutine::MoveMember => {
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
                let sync = request.word(56)?;
                let res = if vpm_proc::is_simulator_mode() {
                    crate::darwin::xpc::request_notification_sim(
                        process,
                        name,
                        msgid,
                        sync,
                        notify_desc.name,
                        notify_desc.disposition,
                    )
                } else {
                    process.ports.request_notification(
                        name,
                        msgid,
                        notify_desc.name,
                        notify_desc.disposition,
                    )
                };
                match res {
                    Ok(mut previous) => {
                        if msgid == NotifyRoutine::PortDestroyed.raw()
                            && !vpm_proc::is_simulator_mode()
                        {
                            if let Some(hub_prev) = process.mach_hub.set_port_destroyed_notify(
                                process,
                                name,
                                notify_desc.name,
                                previous == 0,
                            ) {
                                previous = hub_prev;
                            }
                        }
                        let mut reply = [0u8; 72];
                        MigEncoder::write_word(&mut reply, 24, 1);
                        MigEncoder::write_port_descriptor(
                            &mut reply,
                            28,
                            previous,
                            PortDisposition::MoveSendOnce,
                        );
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
                    PortDisposition::MakeSendOnce => process.ports.insert_send_once(name),
                    PortDisposition::MoveReceive
                    | PortDisposition::MoveSendOnce
                    | PortDisposition::CopyReceive
                    | PortDisposition::DisposeReceive
                    | PortDisposition::DisposeSend
                    | PortDisposition::DisposeSendOnce => KernReturn::NotSupported.code(),
                };
                Some(MigReply::success_scalar(ret))
            }
            MachPortRoutine::ExtractRight => {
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
                let Some(disp) = PortDisposition::from_raw(request.word(36)?) else {
                    return Some(MigReply::kern_return(KernReturn::InvalidValue));
                };
                match disp {
                    PortDisposition::MakeSendOnce => {
                        if rcv_cap < 40 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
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
                    PortDisposition::MakeSend => {
                        if rcv_cap < 40 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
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
                    PortDisposition::CopySend => {
                        if rcv_cap < 40 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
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
                    PortDisposition::MoveReceive
                    | PortDisposition::MoveSend
                    | PortDisposition::MoveSendOnce
                    | PortDisposition::CopyReceive
                    | PortDisposition::DisposeReceive
                    | PortDisposition::DisposeSend
                    | PortDisposition::DisposeSendOnce => {
                        Some(MigReply::kern_return(KernReturn::NotSupported))
                    }
                }
            }
            MachPortRoutine::GetAttributes => {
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
                        let mut reply = vec![0u8; REPLY_SIZE];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, STATUS_WORDS);
                        Self::write_port_status_words(process, name, &mut reply, 40, qlimit);
                        Some(MigReply::LargeBuffer {
                            bytes: reply,
                            complex: false,
                        })
                    }
                    MachPortFlavor::InfoExt => {
                        // mach_port_info_ext_t = 17 words (68B): mach_port_status_t(40B) +
                        // mpie_boost_cnt(4B) + reserved[6](24B).
                        const EXT_WORDS: u32 = 17;
                        const REPLY_SIZE: usize = 40 + (EXT_WORDS as usize) * 4;
                        if max_count < EXT_WORDS {
                            return Some(MigReply::kern_return(KernReturn::Failure));
                        }
                        let qlimit = match process.ports.queue_limit(name) {
                            Ok(v) => v,
                            Err(err) => return Some(MigReply::failure(err)),
                        };
                        if rcv_cap < REPLY_SIZE as u32 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut reply = vec![0u8; REPLY_SIZE];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, EXT_WORDS);
                        Self::write_port_status_words(process, name, &mut reply, 40, qlimit);
                        Some(MigReply::LargeBuffer {
                            bytes: reply,
                            complex: false,
                        })
                    }
                    MachPortFlavor::DnrequestsSize => {
                        if max_count < 1 {
                            return Some(MigReply::kern_return(KernReturn::Failure));
                        }
                        let count = match process.ports.dnrequest_count(name) {
                            Ok(c) => c,
                            Err(err) => return Some(MigReply::failure(err)),
                        };
                        if rcv_cap < 44 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut reply = [0u8; 72];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, 1);
                        MigEncoder::write_word(&mut reply, 40, count);
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: 44,
                            complex: false,
                        })
                    }
                    MachPortFlavor::ServiceThrottled => {
                        if max_count < 1 {
                            return Some(MigReply::kern_return(KernReturn::Failure));
                        }
                        let throttled = match process.ports.is_service_throttled(name) {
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
                        MigEncoder::write_word(&mut reply, 40, u32::from(throttled));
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
                    MachPortFlavor::Tempowner
                    | MachPortFlavor::ImportanceReceiver
                    | MachPortFlavor::DenapReceiver => {
                        Some(MigReply::kern_return(KernReturn::InvalidArgument))
                    }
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
                let Some(flavor) = MachPortFlavor::from_raw(request.word(36)?) else {
                    return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                };
                let error = match flavor {
                    MachPortFlavor::Limits => {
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
                    MachPortFlavor::Tempowner
                    | MachPortFlavor::ImportanceReceiver
                    | MachPortFlavor::DenapReceiver
                    | MachPortFlavor::DnrequestsSize => {
                        if let Err(err) = process.ports.port_type(name) {
                            err
                        } else if !process.ports.has_receive(name) {
                            KernReturn::InvalidRight.code()
                        } else {
                            KernReturn::Success.code()
                        }
                    }
                    MachPortFlavor::ReceiveStatus
                    | MachPortFlavor::InfoExt
                    | MachPortFlavor::GuardInfo
                    | MachPortFlavor::ServiceThrottled => KernReturn::InvalidArgument.code(),
                };
                Some(MigReply::success_scalar(error))
            }
            MachPortRoutine::AssertAttributes => {
                if request.size < 44 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let name = request.word(32)?;
                if let Err(err) = process.ports.port_type(name) {
                    return Some(MigReply::failure(err));
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
            MachPortRoutine::GetSrights => {
                if request.size != 36 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let name = request.word(32)?;
                if let Err(err) = process.ports.port_type(name) {
                    return Some(MigReply::failure(err));
                }
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                MigEncoder::write_word(&mut reply, 36, u32::from(process.ports.has_send(name)));
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: false,
                })
            }
            MachPortRoutine::DnrequestInfo => {
                if request.size != 36 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 44 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let name = request.word(32)?;
                let count = match process.ports.dnrequest_count(name) {
                    Ok(c) => c,
                    Err(err) => return Some(MigReply::failure(err)),
                };
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                MigEncoder::write_word(&mut reply, 36, count); // total
                MigEncoder::write_word(&mut reply, 40, count); // used
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 44,
                    complex: false,
                })
            }
            MachPortRoutine::KernelObject => {
                if request.size != 36 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 44 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let name = request.word(32)?;
                let (otype, oaddr) = match Self::resolve_kobject(process, name) {
                    Ok(pair) => pair,
                    Err(err) => return Some(MigReply::failure(err)),
                };
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                MigEncoder::write_word(&mut reply, 36, otype);
                MigEncoder::write_word(&mut reply, 40, oaddr as u32);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 44,
                    complex: false,
                })
            }
            MachPortRoutine::Kobject => {
                if request.size != 36 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 48 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let name = request.word(32)?;
                let (otype, oaddr) = match Self::resolve_kobject(process, name) {
                    Ok(pair) => pair,
                    Err(err) => return Some(MigReply::failure(err)),
                };
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                MigEncoder::write_word(&mut reply, 36, otype);
                MigEncoder::write_quad(&mut reply, 40, oaddr);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 48,
                    complex: false,
                })
            }
            MachPortRoutine::IsConnectionForService => {
                if request.size != 40 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 44 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                MigEncoder::write_quad(&mut reply, 36, 0);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 44,
                    complex: false,
                })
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
                if !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                let ctx = if request.size == 44 {
                    request.quad(36)?
                } else if request.size == 48 {
                    request.quad(40)?
                } else {
                    return None;
                };
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let port_name = request.word(32)?;
                let ret_code = process.ports.set_context(port_name, ctx);
                Some(MigReply::success_scalar(ret_code))
            }
            MachPortRoutine::Construct => {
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
                    let effective_qlimit = if vpm_proc::is_simulator_mode() {
                        qlimit.min(1024)
                    } else {
                        qlimit
                    };
                    if let Err(err) = process.ports.set_queue_limit(name, effective_qlimit) {
                        process.ports.discard_unpublished(name);
                        return Some(MigReply::failure(err));
                    }
                }
                if flags & MPO_CONTEXT_AS_GUARD != 0 {
                    let strict = (flags & MPO_STRICT) != 0;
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
                let ret_code = if vpm_proc::is_simulator_mode() {
                    let mut rescued = false;
                    if process.ports.has_receive(port_name) && delta <= 0 {
                        let keep_send =
                            process.ports.remaining_send_after_delta(port_name, delta) > 0;
                        rescued = process
                            .mach_hub
                            .notify_receive_port_destroyed(process.pid, port_name, keep_send);
                    }
                    process
                        .ports
                        .destruct_relaxed_with_rescue(port_name, delta, rescued)
                } else {
                    process.ports.destruct(port_name, delta, guard)
                };
                Some(MigReply::success_scalar(ret_code))
            }
            MachPortRoutine::Guard => {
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
                if request.size != 52 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let flags = request.quad(44)?;
                let strict = (flags & 0x1) != 0;
                let ret = process
                    .ports
                    .apply_guard(request.word(32)?, request.quad(36)?, strict);
                Some(MigReply::success_scalar(ret))
            }
            MachPortRoutine::SwapGuard => {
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
                MigEncoder::write_word(&mut reply, 36, 0xfc);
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
            MachPortRoutine::TaskSetPortSpace => {
                if request.size != 36 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
            MachPortRoutine::Names
            | MachPortRoutine::Rename
            | MachPortRoutine::AllocateName
            | MachPortRoutine::Peek
            | MachPortRoutine::GetSetStatus
            | MachPortRoutine::SpaceInfo
            | MachPortRoutine::KobjectDescription
            | MachPortRoutine::GetServicePortInfo => {
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::NotSupported))
            }
        }
    }
}
