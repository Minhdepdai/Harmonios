//! Synchronous messages to compatibility-kernel objects. This is not a daemon
//! registry: unknown RPCs remain unsupported until their object semantics exist.
use super::abi::{
    IdentityPort, KernReturn, MachMsgReturn, MigReturn, Syscall, MPO_INSERT_SEND_RIGHT,
};
use super::{Process, TrapFrame};
use crate::mig::ids::{
    BootstrapStatus, ClockRoutine, HostRoutine, IOKitRoutine, MachPortRoutine, MachVmRoutine,
    MachVoucherRoutine, MemoryEntryRoutine, MiscMachRoutine, TaskRoutine, ThreadActRoutine,
    VmMapRoutine,
};
use crate::mig::{MigEncoder, PortDisposition, NDR};

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn quad(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

fn service_port(process: &Process, port: &std::sync::atomic::AtomicU32) -> Option<u32> {
    let mut existing = port.load(std::sync::atomic::Ordering::Acquire);
    if existing != 0 && process.ports.has_receive(existing) {
        if process.ports.has_send(existing) || process.ports.acquire_send(existing) {
            return Some(existing);
        }
        return None;
    }
    let candidate = process.ports.construct(MPO_INSERT_SEND_RIGHT).ok()?;
    // A local service keeps one send reference for its own dispatch while the
    // MOVE_SEND descriptor gives the guest a separate user reference. Without
    // the service-owned ref, a normal guest deallocation would make later
    // synchronous calls appear to target a dead service.
    if !process.ports.acquire_send(candidate) {
        process.ports.discard_unpublished(candidate);
        return None;
    }
    loop {
        match port.compare_exchange(
            existing,
            candidate,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
        ) {
            Ok(_) => return Some(candidate),
            Err(current) => {
                if current != 0 && process.ports.has_receive(current) {
                    process.ports.discard_unpublished(candidate);
                    if process.ports.has_send(current) || process.ports.acquire_send(current) {
                        return Some(current);
                    }
                    return None;
                }
                existing = current;
            }
        }
    }
}

pub(crate) fn bootstrap_service(process: &Process) -> Option<u32> {
    if super::xpc::is_standalone_bootstrap() {
        super::xpc::log_standalone_bootstrap_once(process);
    }
    let existing = process
        .bootstrap_port
        .load(std::sync::atomic::Ordering::Acquire);
    if existing != 0
        && !process.ports.has_receive(existing)
        && process.ports.has_send(existing)
        && process.ports.acquire_send(existing)
    {
        return Some(existing);
    }
    service_port(process, &process.bootstrap_port)
}

pub(crate) fn clock_service(process: &Process) -> Option<u32> {
    service_port(process, &process.clock_port)
}

pub(crate) fn io_main_service(process: &Process) -> Option<u32> {
    service_port(process, &process.io_main_port)
}

pub(crate) fn io_registry_service(process: &Process) -> Option<u32> {
    service_port(process, &process.io_registry_port)
}

pub(crate) fn io_display_service(process: &Process) -> Option<u32> {
    service_port(process, &process.io_display_service_port)
}

fn write_value(reply: &mut [u8], at: usize, value: u32) {
    reply[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

const MACH64_MSG_VECTOR: u64 = 0x1_0000_0000;
const MACH64_SEND_KOBJECT_CALL: u64 = 0x2_0000_0000;
const MACH64_SEND_MQ_CALL: u64 = 0x4_0000_0000;
const MACH_SEND_MSG: u64 = 0x1;
const MACH_RCV_MSG: u64 = 0x2;

fn send_vector(process: &Process, frame: &TrapFrame) -> Option<u32> {
    let a = frame.arguments;
    let nsend = (a[2] >> 32) as usize;
    if a[1] & MACH64_MSG_VECTOR == 0
        || a[1] & MACH64_SEND_MQ_CALL == 0
        || a[1] & MACH_SEND_MSG == 0
        || !(1..=2).contains(&nsend)
    {
        return None;
    }
    let read = process.copy_in?;
    let mut vectors = [0u8; 48];
    if unsafe {
        read(
            process.host_context,
            a[0],
            vectors.as_mut_ptr(),
            nsend * 24,
        )
    } != 0
    {
        return Some(MachMsgReturn::SendInvalidData.code());
    }
    let mut message = [0u8; 24];
    let mut auxiliary = [0u8; 128];
    let mut auxiliary_size = 0;
    for index in 0..nsend {
        let at = index * 24;
        let data = quad(&vectors, at);
        let send_size = word(&vectors, at + 16) as usize;
        let max_vec_size = if index == 0 { 1_048_576 } else { 4096 };
        if send_size > max_vec_size || (send_size != 0 && data == 0) {
            return Some(MachMsgReturn::SendInvalidData.code());
        }
        if index == 1 && send_size != 0 {
            // libdispatch starts attaching tracing activity after the first
            // activity-ID allocation. This is an independent opaque auxiliary
            // vector, not part of the XPC dictionary or a port descriptor.
            // Bound it to libsyscall's 128-byte auxiliary limit and validate
            // its header without placing a large buffer on the trap stack.
            auxiliary_size = send_size;
            if !(8..=auxiliary.len()).contains(&send_size)
                || unsafe {
                    read(
                        process.host_context,
                        data,
                        auxiliary.as_mut_ptr(),
                        send_size,
                    )
                } != 0
                || word(&auxiliary, 0) as usize != send_size
                || word(&auxiliary, 4) != 0
            {
                return Some(MachMsgReturn::SendInvalidData.code());
            }
        }
        if index == 0
            && (send_size < message.len()
                || unsafe {
                    read(
                        process.host_context,
                        data,
                        message.as_mut_ptr(),
                        message.len(),
                    )
                } != 0)
        {
            return Some(MachMsgReturn::SendInvalidData.code());
        }
    }
    let vec_send_size = word(&vectors, 16);
    let raw_msg_size = word(&message, 4);
    let message_size = if raw_msg_size == 0 {
        vec_send_size
    } else {
        raw_msg_size
    };
    let remote = word(&message, 8);
    let local = word(&message, 12);
    let voucher = word(&message, 16);
    let id = word(&message, 20);
    let is_move_send_once =
        PortDisposition::from_raw(word(&message, 0) & 255) == Some(PortDisposition::MoveSendOnce);
    if message_size < 24
        || u64::from(message_size) > vec_send_size as u64
        || message_size != vec_send_size
        || remote != a[3] as u32
        || local != (a[3] >> 32) as u32
        || voucher != a[4] as u32
        || id != (a[4] >> 32) as u32
        || (!process.ports.has_send(remote)
            && !process.ports.has_receive(remote)
            && !(is_move_send_once
                && (process.ports.send_once_target(remote).is_some()
                    || process.mach_hub.is_remote_port(process.pid, remote))))
    {
        if id == 0x7730_3074 || id == 0x7749_4e74 {
            super::xpc::console_line(
                process,
                format_args!(
                    "SimSendFail(vec-hdr): pid={} id=0x{id:x} remote=0x{remote:x} a3lo=0x{:x} local=0x{local:x} a3hi=0x{:x} msz={message_size} vsz={vec_send_size} hasS={} hasR={} ptype={:?}",
                    process.pid,
                    a[3] as u32,
                    (a[3] >> 32) as u32,
                    u8::from(process.ports.has_send(remote)),
                    u8::from(process.ports.has_receive(remote)),
                    process.ports.port_type(remote)
                ),
            );
        }
        return Some(MachMsgReturn::SendInvalidDest.code());
    }
    let send_result = if let Some(routed) = process.mach_hub.try_route_send(
        process,
        quad(&vectors, 0),
        message_size as usize,
        &auxiliary[..auxiliary_size],
    ) {
        Some(routed)
    } else if is_move_send_once {
        Some(super::xpc::send_local_unrouted_with_auxiliary(
            process,
            frame,
            quad(&vectors, 0),
            message_size as usize,
            &auxiliary[..auxiliary_size],
        ))
    } else {
        let mut send_frame = TrapFrame {
            number: frame.number,
            arguments: frame.arguments,
            ..Default::default()
        };
        send_frame.arguments[2] =
            (u64::from(message_size) << 32) | u64::from(word(&message, 0));
        send_frame.arguments[3] = (u64::from(local) << 32) | u64::from(remote);
        send_frame.arguments[4] = (u64::from(id) << 32) | u64::from(voucher);
        let sent = super::xpc::send_unrouted(
            process,
            &send_frame,
            quad(&vectors, 0),
            message_size as usize,
        );
        if sent.is_some() || !process.ports.has_receive(remote) {
            sent
        } else {
            // Keep the opaque activity payload with the ordinary FIFO message.
            // A RunLoop wakeup can carry the same auxiliary vector as an XPC send.
            Some(super::xpc::send_local_unrouted_with_auxiliary(
                process,
                frame,
                quad(&vectors, 0),
                message_size as usize,
                &auxiliary[..auxiliary_size],
            ))
        }
    };
    if a[1] & MACH_RCV_MSG == 0 {
        return send_result;
    }
    let status = send_result?;
    if status != MachMsgReturn::Success.code() {
        return Some(status);
    }
    let mut receive = TrapFrame {
        number: frame.number,
        arguments: frame.arguments,
        ..Default::default()
    };
    receive.arguments[1] &= !MACH_SEND_MSG;
    super::xpc::receive(process, &receive).or(Some(
        if process.ports.has_receive((a[5] >> 32) as u32)
            || process.ports.has_port_set((a[5] >> 32) as u32)
        {
            MachMsgReturn::RcvTimedOut.code()
        } else {
            MachMsgReturn::RcvInvalidName.code()
        },
    ))
}

/// Handle the legacy `mach_msg` (-31) ABI used by CFRunLoop/libdispatch.
/// Send-only wakeups enter the same local FIFO as mach_msg2, while receives are
/// translated to the existing -47 layout without changing their destination.
pub(super) fn message(process: &Process, frame: &TrapFrame) -> Option<u32> {
    let a = frame.arguments;
    if a[1] & MACH_SEND_MSG != 0 {
        let message_size = a[2] as usize;
        if message_size < 24 {
            return Some(MachMsgReturn::SendInvalidData.code());
        }
        let Some(read) = process.copy_in else {
            return Some(MachMsgReturn::SendInvalidData.code());
        };
        let mut header = [0u8; 24];
        if unsafe {
            read(
                process.host_context,
                a[0],
                header.as_mut_ptr(),
                header.len(),
            )
        } != 0
        {
            return Some(MachMsgReturn::SendInvalidData.code());
        }
        let remote_port = word(&header, 8);
        let local_port = word(&header, 12);
        let voucher_port = word(&header, 16);
        let msg_id = word(&header, 20);
        // Synchronous send+receive targeting a kernel identity/service port via
        // legacy mach_msg (-31): translate directly into the mach_msg2 MIG path.
        if a[1] & (MACH_SEND_MSG | MACH_RCV_MSG) == (MACH_SEND_MSG | MACH_RCV_MSG)
            && process.mig.dispatch_target_matches(remote_port, msg_id)
        {
            let mut mig_frame = TrapFrame {
                number: Syscall::MachMsg2 as i64,
                arguments: [
                    a[0],
                    0x2_0000_0003,
                    ((message_size as u64) << 32) | u64::from(word(&header, 0)),
                    (u64::from(local_port) << 32) | u64::from(remote_port),
                    (u64::from(msg_id) << 32) | u64::from(voucher_port),
                    (a[4] << 32) | (a[1] & 0x1_0000_0000),
                    a[3],
                    0,
                ],
                ..Default::default()
            };
            // Preserve MACH_RCV_NOTIFY/priority = 0 if legacy rcv_name matches local_port.
            mig_frame.arguments[5] = u64::from(a[4] as u32) << 32;
            if let Some(res) = message2(process, &mig_frame) {
                return Some(res);
            }
        }
        let mut send_frame = TrapFrame {
            number: frame.number,
            arguments: frame.arguments,
            ..Default::default()
        };
        send_frame.arguments[2] = ((message_size as u64) << 32) | u64::from(word(&header, 0));
        send_frame.arguments[3] = (u64::from(local_port) << 32) | u64::from(remote_port);
        send_frame.arguments[4] = (u64::from(msg_id) << 32) | u64::from(voucher_port);
        if let Some(routed) = process
            .mach_hub
            .try_route_send(process, a[0], message_size, &[])
        {
            if routed != MachMsgReturn::Success.code() || a[1] & MACH_RCV_MSG == 0 {
                return Some(routed);
            }
        } else {
            if PortDisposition::from_raw(word(&header, 0) & 255) == Some(PortDisposition::MoveSendOnce)
                && a[1] & MACH_RCV_MSG == 0
            {
                return Some(super::xpc::send_local_unrouted(
                    process,
                    &send_frame,
                    a[0],
                    message_size,
                ));
            }
            let sent = super::xpc::send_unrouted(process, &send_frame, a[0], message_size);
            if sent.is_some() || !process.ports.has_receive(send_frame.arguments[3] as u32) {
                return sent;
            }
            let local = super::xpc::send_local_unrouted(process, &send_frame, a[0], message_size);
            if local != MachMsgReturn::Success.code() {
                return Some(local);
            }
            if a[1] & MACH_RCV_MSG == 0 {
                return Some(MachMsgReturn::Success.code());
            }
        }
    }
    if a[1] & MACH_RCV_MSG != 0 {
        let mut receive = TrapFrame {
            number: Syscall::MachMsg2 as i64,
            arguments: frame.arguments,
            ..Default::default()
        };
        receive.arguments[1] &= !MACH_SEND_MSG;
        receive.arguments[2] = 0;
        receive.arguments[4] = 0;
        receive.arguments[5] = a[4] << 32;
        receive.arguments[6] = a[3];
        receive.arguments[7] = a[5];
        let result = super::xpc::receive(process, &receive);
        if result.is_some() {
            return result;
        }
        let receive_name = a[4] as u32;
        return Some(
            if receive_name != 0
                && (process.ports.has_receive(receive_name)
                    || process.ports.has_port_set(receive_name))
            {
                MachMsgReturn::RcvTimedOut.code()
            } else {
                MachMsgReturn::RcvInvalidName.code()
            },
        );
    }
    None
}

pub(super) fn message2(process: &Process, frame: &TrapFrame) -> Option<u32> {
    let a = frame.arguments;
    if let Some(result) = super::xpc::receive(process, frame) {
        return Some(result);
    }
    if let Some(result) = super::iokit_sim::message2(process, frame) {
        return Some(result);
    }
    if let Some(result) = super::display::message2(process, frame) {
        return Some(result);
    }
    if let Some(result) = send_vector(process, frame) {
        return Some(result);
    }
    // mach_msg2 packs send_size (low 32) and rcv_size (high 32) into a[2].
    // Some legacy callers place the size in the high half instead; accept the
    // first plausible value so both ABIs reach the local FIFO.
    let hi = (a[2] >> 32) as usize;
    let lo = (a[2] & 0xffff_ffff) as usize;
    let max_inline = 1_048_576;
    let request_size = if (24..=max_inline).contains(&hi) {
        hi
    } else {
        lo
    };
    let tried_hub_route = a[1] & MACH_SEND_MSG != 0
        && (a[1] & MACH64_SEND_KOBJECT_CALL == 0)
        && (24..=max_inline).contains(&request_size);
    if tried_hub_route {
        let header_override =
            if a[1] & MACH64_MSG_VECTOR == 0 && (a[2] >> 32) >= 24 && (a[3] as u32) != 0 {
                Some([
                    a[2] as u32,
                    request_size as u32,
                    a[3] as u32,
                    (a[3] >> 32) as u32,
                    a[4] as u32,
                    (a[4] >> 32) as u32,
                ])
            } else {
                None
            };
        if let Some(routed) = super::xpc::try_handle_standalone_unserviced_firehose(
            process,
            a[0],
            request_size,
            header_override,
        )
        .or_else(|| {
            process
                .mach_hub
                .try_route_send_with_header(process, a[0], request_size, &[], header_override)
        }) {
            if routed != MachMsgReturn::Success.code() || a[1] & MACH_RCV_MSG == 0 {
                return Some(routed);
            }
            let mut receive = TrapFrame {
                number: frame.number,
                arguments: frame.arguments,
                ..Default::default()
            };
            receive.arguments[1] &= !MACH_SEND_MSG;
            receive.arguments[2] = 0;
            return super::xpc::receive(process, &receive).or(Some(
                if process.ports.has_receive((a[5] >> 32) as u32) {
                    MachMsgReturn::RcvTimedOut.code()
                } else {
                    MachMsgReturn::RcvInvalidName.code()
                },
            ));
        }
    }
    if a[1] & MACH_SEND_MSG != 0 && a[1] & MACH_RCV_MSG == 0 && (24..=4096).contains(&request_size)
    {
        if let Some(read) = process.copy_in {
            let mut header = [0u8; 24];
            if unsafe {
                read(
                    process.host_context,
                    a[0],
                    header.as_mut_ptr(),
                    header.len(),
                )
            } == 0
                && PortDisposition::from_raw(word(&header, 0) & 255)
                    == Some(PortDisposition::MoveSendOnce)
            {
                return Some(if tried_hub_route {
                    super::xpc::send_local_unrouted(process, frame, a[0], request_size)
                } else {
                    super::xpc::send_local(process, frame, a[0], request_size)
                });
            }
        }
    }
    // libdispatch uses the mach_msg2 message-queue fast path for local
    // send-only notifications. Compatibility services keep their handlers;
    // process-owned receive destinations use the real local FIFO below.
    if a[1] & MACH64_SEND_MQ_CALL != 0 {
        if a[1] & MACH_SEND_MSG == 0 {
            if a[1] & MACH_RCV_MSG == 0 {
                return None;
            }
            // Scalar and vector receive-only calls both use a5's high half as
            // the receive name. No queued local/XPC reply was available.
            let receive = (a[5] >> 32) as u32;
            return Some(
                if receive != 0
                    && (process.ports.has_receive(receive) || process.ports.has_port_set(receive))
                {
                    MachMsgReturn::RcvTimedOut.code()
                } else {
                    MachMsgReturn::RcvInvalidName.code()
                },
            );
        }
        if request_size < 24 {
            return None;
        }
        // mach_msg2 packs the receive name (or 0 for send-only) in a[3]; the
        // actual destination lives in the message header. Read it there so the
        // check works for both send-only and combined traps.
        let Some(read) = process.copy_in else {
            return Some(MachMsgReturn::SendInvalidData.code());
        };
        let mut header = [0u8; 24];
        if unsafe {
            read(
                process.host_context,
                a[0],
                header.as_mut_ptr(),
                header.len(),
            )
        } != 0
        {
            return Some(MachMsgReturn::SendInvalidData.code());
        }
        let remote = word(&header, 8);
        // The message header's own msgh_size (offset 4) is authoritative; a[2]'s
        // size packing varies between legacy and mach_msg2 callers.
        let msg_size = word(&header, 4) as usize;
        let body_size = if (24..=1_048_576).contains(&msg_size) {
            msg_size
        } else {
            request_size
        };
        // XNU lets a task send to its own receive right (the runloop poke sends
        // a COPY_SEND message to the main queue port that the task itself owns).
        // Accept a local receive destination even without an explicit send ref.
        let dest_ok = process.ports.has_send(remote) || process.ports.has_receive(remote);
        if !dest_ok {
            let msg_id = word(&header, 20);
            if msg_id == 0x7730_3074 || msg_id == 0x7749_4e74 {
                super::xpc::console_line(
                    process,
                    format_args!(
                        "SimSendFail(mq-dest): pid={} id=0x{msg_id:x} remote=0x{remote:x} ptype={:?}",
                        process.pid,
                        process.ports.port_type(remote)
                    ),
                );
            }
            return Some(MachMsgReturn::SendInvalidDest.code());
        }
        if a[1] & MACH_RCV_MSG == 0 {
            let mut send_frame = TrapFrame {
                number: frame.number,
                arguments: frame.arguments,
                ..Default::default()
            };
            send_frame.arguments[2] = ((body_size as u64) << 32) | u64::from(word(&header, 0));
            send_frame.arguments[3] =
                (u64::from(word(&header, 12)) << 32) | u64::from(word(&header, 8));
            send_frame.arguments[4] =
                (u64::from(word(&header, 20)) << 32) | u64::from(word(&header, 16));
            let sent = if tried_hub_route {
                super::xpc::send_unrouted(process, &send_frame, a[0], body_size)
            } else {
                super::xpc::send(process, &send_frame, a[0], body_size)
            };
            if sent.is_some() || !process.ports.has_receive(remote) {
                return sent;
            }
            return Some(if tried_hub_route {
                super::xpc::send_local_unrouted(process, frame, a[0], body_size)
            } else {
                super::xpc::send_local(process, frame, a[0], body_size)
            });
        }
        if a[1] & MACH_RCV_MSG != 0 {
            let sent = if tried_hub_route {
                super::xpc::send_unrouted(process, frame, a[0], request_size)
            } else {
                super::xpc::send(process, frame, a[0], request_size)
            }
            .unwrap_or(MachMsgReturn::SendInvalidDest.code());
            if sent != MachMsgReturn::Success.code() {
                return Some(sent);
            }
            // A combined send-and-receive must block until its reply or a queued
            // message is delivered: the guest's workqueue/dispatch coordination
            // and general receives depend on this blocking wait (Content Matrix
            // B asserted in the workqueue manager when this was made
            // non-blocking; A's general receive needs it too). The blocking
            // receive waits until a reply or queued message arrives, matching the
            // synchronous semantics the guest expects.
            let mut receive = TrapFrame {
                number: frame.number,
                arguments: frame.arguments,
                ..Default::default()
            };
            receive.arguments[1] &= !MACH_SEND_MSG;
            receive.arguments[2] = 0;
            return super::xpc::receive(process, &receive).or(Some(
                if process.ports.has_receive((a[5] >> 32) as u32) {
                    MachMsgReturn::RcvTimedOut.code()
                } else {
                    MachMsgReturn::RcvInvalidName.code()
                },
            ));
        }
        return Some(MachMsgReturn::Success.code());
    }
    // Scalar send-and-receive, kernel-object call, no voucher, descriptors,
    // timeout or receive priority. Other modes need their own state machine.
    // Receive-only operations cannot block the host signal/trap thread. Known
    // process ports currently have no queued reply, so report Darwin's real
    // MACH_RCV_TIMED_OUT and let the guest event loop continue.
    if a[1] & MACH_RCV_MSG != 0 && a[1] & MACH_SEND_MSG == 0 && a[2] == 0 {
        let receive = (a[5] >> 32) as u32;
        if receive != 0
            && (process.ports.has_receive(receive) || process.ports.has_port_set(receive))
        {
            return Some(MachMsgReturn::RcvTimedOut.code());
        }
    }
    let id = (a[4] >> 32) as u32;
    let task_port = IdentityPort::Task.raw();
    let host_port = IdentityPort::Host.raw();
    // The host bootstrap port is process-owned, but this compatibility kernel
    // does not yet register launchd services. XPC service lookup uses ids with
    // the 0x40000000 flag and an attached voucher. Report the destination as
    // unavailable so libxpc can take its normal optional-service fallback
    // instead of treating the Darwin trap itself as an implementation failure.
    let standalone_bootstrap = super::xpc::is_standalone_bootstrap();
    let known_bootstrap = process
        .bootstrap_port
        .load(std::sync::atomic::Ordering::Acquire);
    let max_mig_size = 4096;
    if !(24..=max_mig_size).contains(&request_size) || !request_size.is_multiple_of(4) {
        return None;
    }
    {
        let bits_low = a[2] as u32 & 0xffff;
        let remote_disp = bits_low & 0x1f;
        let local_disp = (bits_low >> 8) & 0x1f;
        let has_rcv = (a[1] & MACH_RCV_MSG) != 0;
        let remote_ok =
            PortDisposition::from_raw(remote_disp).is_some_and(PortDisposition::is_send_right);
        let local_ok = match local_disp {
            0 => !has_rcv,
            raw => PortDisposition::from_raw(raw) == Some(PortDisposition::MakeSendOnce),
        };
        if (a[1] & MACH_SEND_MSG) == 0
            || (a[1] & (MACH64_MSG_VECTOR | MACH64_SEND_MQ_CALL)) != 0
            || !remote_ok
            || !local_ok
            || a[5] as u32 > 64
        {
            return None;
        }
    }
    let remote = a[3] as u32;
    let local = (a[3] >> 32) as u32;
    let bootstrap_lookup =
        standalone_bootstrap && known_bootstrap != 0 && remote == known_bootstrap && id == 207;
    let known_clock = process
        .clock_port
        .load(std::sync::atomic::Ordering::Acquire);
    let known_io_main = process
        .io_main_port
        .load(std::sync::atomic::Ordering::Acquire);
    let known_io_registry = process
        .io_registry_port
        .load(std::sync::atomic::Ordering::Acquire);
    let known_io_display = process
        .io_display_service_port
        .load(std::sync::atomic::Ordering::Acquire);
    let deferred_reclamation =
        remote == task_port && id == MiscMachRoutine::DeferredReclamationBufferInit.raw();
    let valid_destination = (remote == host_port && HostRoutine::from_raw(id).is_some())
        || (remote == task_port
            && (MachPortRoutine::from_raw(id).is_some()
                || TaskRoutine::from_raw(id).is_some()
                || MachVmRoutine::from_raw(id).is_some()
                || VmMapRoutine::from_raw(id).is_some()))
        || (TaskRoutine::from_raw(id).is_some()
            && process.mach_hub.pid_for_task_port(process.pid, remote).is_some())
        || (MemoryEntryRoutine::from_raw(id).is_some()
            && process.mach_hub.lookup_memory_entry(process.pid, remote).is_some())
        || (MachVoucherRoutine::from_raw(id).is_some() && process.ports.has_send(remote))
        || (ThreadActRoutine::from_raw(id) == Some(ThreadActRoutine::Terminate)
            && process.thread_objects.contains(remote))
        || (TaskRoutine::from_raw(id) == Some(TaskRoutine::IdentityTokenGetTaskPort)
            && process.ports.has_receive(remote))
        || (ThreadActRoutine::from_raw(id)
            .is_some_and(|r| r != ThreadActRoutine::Terminate)
            && (process.thread_objects.contains(remote) || process.is_known_thread_port(remote)))
        || (ClockRoutine::from_raw(id).is_some() && known_clock != 0 && remote == known_clock)
        || (IOKitRoutine::from_raw(id).is_some()
            && ((known_io_main != 0 && remote == known_io_main)
                || (known_io_registry != 0 && remote == known_io_registry)
                || (known_io_display != 0 && remote == known_io_display)
                || process
                    .ports
                    .kobject(remote)
                    .is_ok_and(|(ktype, _)| ktype == 28 || ktype == 29)))
        || deferred_reclamation
        || bootstrap_lookup
        || (standalone_bootstrap && process.bootstrap_namespace.has_port(remote));
    let sim_kobject_fallback = (a[1] & MACH64_SEND_KOBJECT_CALL) != 0
        || matches!(
            remote,
            x if x == host_port
                || x == task_port
                || x == IdentityPort::Thread.raw()
                || (known_clock != 0 && x == known_clock)
                || process.thread_objects.contains(x)
                || process.is_known_thread_port(x)
                || process.mach_hub.pid_for_task_port(process.pid, x).is_some()
                || process.mach_hub.lookup_memory_entry(process.pid, x).is_some()
        );
    if !valid_destination && !sim_kobject_fallback {
        return if (a[1] & MACH_SEND_MSG) != 0 {
            Some(MachMsgReturn::SendInvalidDest.code())
        } else {
            None
        };
    }
    let (read, write) = (process.copy_in?, process.copy_out?);
    if matches!(
        TaskRoutine::from_raw(id),
        Some(
            TaskRoutine::Threads | TaskRoutine::SemaphoreCreate | TaskRoutine::SemaphoreDestroy
        )
    ) && !process.ports.has_send(remote)
        && !process.ports.acquire_send(remote)
    {
        return Some(MachMsgReturn::SendInvalidDest.code());
    }
    if IOKitRoutine::from_raw(id) == Some(IOKitRoutine::RegistryEntryFromPath)
        && known_io_main != 0
        && remote == known_io_main
        && process.ports.has_receive(remote)
        && !process.ports.has_send(remote)
        && !process.ports.acquire_send(remote)
    {
        return Some(MachMsgReturn::SendInvalidDest.code());
    }
    if !process.ports.has_send(remote) {
        return Some(MachMsgReturn::SendInvalidDest.code());
    }
    let has_rcv = (a[1] & MACH_RCV_MSG) != 0;
    if has_rcv {
        let valid_local = local != 0
            && local == (a[5] >> 32) as u32
            && (process.ports.has_receive(local) || process.ports.is_reply(local));
        if !valid_local {
            return Some(MachMsgReturn::RcvInvalidName.code());
        }
    }
    let mut request = [0u8; 4096];
    if unsafe {
        read(
            process.host_context,
            a[0],
            request.as_mut_ptr(),
            request_size,
        )
    } != 0
    {
        return Some(MachMsgReturn::SendInvalidData.code());
    }
    if word(&request, 0) & 0x7fff_ffff != a[2] as u32 & 0x7fff_ffff
        || word(&request, 4) != request_size as u32
        || word(&request, 8) != remote
        || word(&request, 12) != local
        || word(&request, 20) != id
    {
        return Some(MachMsgReturn::SendInvalidHeader.code());
    }

    if bootstrap_lookup {
        super::xpc::log_standalone_bootstrap_once(process);
        let name_bytes = &request[24..request_size];
        let end = name_bytes
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(name_bytes.len());
        let name = std::str::from_utf8(&name_bytes[..end]).unwrap_or("");
        let service_port = process.mach_hub.lookup_service(process, name).or_else(|| {
            process
                .bootstrap_namespace
                .lookup_or_create_port(name, process)
        });
        let success = service_port.is_some();
        let length = if success { 52 } else { 36 };
        if has_rcv && (frame.arguments[6] as u32) < length as u32 {
            if let Some(sp) = service_port {
                let _ = process.ports.deallocate(sp);
            }
            return Some(MachMsgReturn::RcvTooLarge.code());
        }
        let mut reply = [0u8; 72];
        write_value(&mut reply, 0, if success { 0x8000_1200 } else { 0x1200 });
        write_value(&mut reply, 4, length as u32);
        write_value(&mut reply, 12, local);
        write_value(&mut reply, 20, id + 100);
        if let Some(sp) = service_port {
            if !has_rcv {
                let _ = process.ports.deallocate(sp);
                return Some(MachMsgReturn::Success.code());
            }
            write_value(&mut reply, 24, 1);
            MigEncoder::write_port_descriptor(
                &mut reply,
                28,
                sp,
                PortDisposition::MoveSend,
            );
            reply[40..48].copy_from_slice(&NDR);
            write_value(&mut reply, 48, KernReturn::Success.code());
        } else {
            if !has_rcv {
                return Some(MachMsgReturn::Success.code());
            }
            reply[24..32].copy_from_slice(&NDR);
            write_value(&mut reply, 32, BootstrapStatus::UnknownService.code());
        }
        return Some(unsafe { write(process.host_context, a[0], reply.as_ptr(), length) });
    }

    if deferred_reclamation {
        // Deferred reclamation is optional. Apple clients handle a real
        // KERN_NOT_SUPPORTED without creating a reply message.
        return Some(KernReturn::NotSupported.code());
    }

    if standalone_bootstrap && process.bootstrap_namespace.has_port(remote) {
        let services = process.bootstrap_namespace.all_services();
        let mut reply_buf = [0u8; 1096];
        for service in &services {
            if let Some(result) =
                service.handle_mach(&request[..request_size], remote, process, &mut reply_buf)
            {
                super::xpc::log_standalone_bootstrap_once(process);
                match result {
                    crate::services::system_service::MachServiceResult::Accepted => {
                        return Some(MachMsgReturn::Success.code());
                    }
                    crate::services::system_service::MachServiceResult::Reply(len) => {
                        if local == 0 {
                            return Some(MachMsgReturn::Success.code());
                        }
                        if super::xpc::queue_mach_service_reply(
                            process,
                            local,
                            &reply_buf[..len],
                            None,
                        ) {
                            service.mach_reply_queued(id);
                            process.workqueue.machport_message_arrived(&process.ports, local);
                            process.xpc.notify();
                            if !has_rcv {
                                return Some(MachMsgReturn::Success.code());
                            }
                            let mut receive = TrapFrame {
                                number: frame.number,
                                arguments: frame.arguments,
                                ..Default::default()
                            };
                            receive.arguments[1] &= !MACH_SEND_MSG;
                            receive.arguments[2] = 0;
                            return super::xpc::receive(process, &receive);
                        }
                        return Some(MachMsgReturn::SendInvalidData.code());
                    }
                    crate::services::system_service::MachServiceResult::ReplyWithOutOfLine(
                        len,
                        ool,
                    ) => {
                        if local == 0 {
                            return Some(MachMsgReturn::Success.code());
                        }
                        if super::xpc::queue_mach_service_reply(
                            process,
                            local,
                            &reply_buf[..len],
                            Some(ool),
                        ) {
                            service.mach_reply_queued(id);
                            process.workqueue.machport_message_arrived(&process.ports, local);
                            process.xpc.notify();
                            if !has_rcv {
                                return Some(MachMsgReturn::Success.code());
                            }
                            let mut receive = TrapFrame {
                                number: frame.number,
                                arguments: frame.arguments,
                                ..Default::default()
                            };
                            receive.arguments[1] &= !MACH_SEND_MSG;
                            receive.arguments[2] = 0;
                            return super::xpc::receive(process, &receive);
                        }
                        return Some(MachMsgReturn::SendInvalidData.code());
                    }
                }
            }
        }
    }

    let msg = crate::mig::MachMessage::parse(&request[..request_size])?;
    let mut one_way_frame;
    let dispatch_frame = if !has_rcv {
        one_way_frame = *frame;
        if (one_way_frame.arguments[6] as u32) < 512 {
            one_way_frame.arguments[6] = 512;
        }
        &one_way_frame
    } else {
        frame
    };
    enum ReplyStorage {
        Inline([u8; 72]),
        Heap(Vec<u8>),
    }
    impl ReplyStorage {
        fn as_mut_slice(&mut self, len: usize) -> &mut [u8] {
            match self {
                Self::Inline(buf) => &mut buf[..len],
                Self::Heap(vec) => &mut vec[..len],
            }
        }
    }
    let (mut storage, reply_size, is_complex) =
        match process.mig.dispatch(process, dispatch_frame, &msg) {
            Some(crate::mig::MigReply::Status(err)) => {
                return Some(if !has_rcv && err == KernReturn::Success.code() {
                    MachMsgReturn::Success.code()
                } else {
                    err
                });
            }
            Some(crate::mig::MigReply::Buffer {
                bytes,
                size,
                complex,
            }) => (ReplyStorage::Inline(bytes), size as u32, complex),
            Some(crate::mig::MigReply::LargeBuffer { bytes, complex }) => {
                let size = bytes.len() as u32;
                (ReplyStorage::Heap(bytes), size, complex)
            }
            None => {
                super::xpc::console_line(
                    process,
                    format_args!(
                        "[sim-mig-miss] pid={} remote=0x{:x} id={}",
                        process.pid, remote, id
                    ),
                );
                if !has_rcv {
                    return Some(MachMsgReturn::Success.code());
                }
                if (frame.arguments[6] as u32) < 36 {
                    return Some(MachMsgReturn::RcvTooLarge.code());
                }
                let mut buf = [0u8; 72];
                buf[24..32].copy_from_slice(&NDR);
                write_value(&mut buf, 32, MigReturn::BadId.code());
                (ReplyStorage::Inline(buf), 36, false)
            }
        };
    if !has_rcv {
        return Some(MachMsgReturn::Success.code());
    }
    let reply = storage.as_mut_slice(reply_size as usize);
    let rollback_mig_reply_rights = |reply: &[u8]| {
        if is_complex {
            if MachPortRoutine::from_raw(id) == Some(MachPortRoutine::ExtractRight) {
                let port = word(reply, 28);
                let disp = (word(reply, 36) >> 16) & 0xff;
                if PortDisposition::from_raw(disp) == Some(PortDisposition::MoveSendOnce) {
                    process.ports.discard_send_once(port);
                } else {
                    process.ports.deallocate(port);
                }
            }
            if ThreadActRoutine::from_raw(id) == Some(ThreadActRoutine::GetSpecialPort) {
                process.ports.deallocate(word(reply, 28));
            }
            match TaskRoutine::from_raw(id) {
                Some(TaskRoutine::SemaphoreCreate) => {
                    process.semaphores.abandon(process, word(reply, 28));
                }
                Some(TaskRoutine::ThreadCreate | TaskRoutine::ThreadCreateRunning) => {
                    process.thread_objects.abandon(process, word(reply, 28));
                }
                Some(TaskRoutine::CreateIdentityToken) => {
                    process.ports.discard_unpublished(word(reply, 28));
                }
                Some(TaskRoutine::IdentityTokenGetTaskPort) => {
                    process.ports.deallocate(task_port);
                }
                Some(TaskRoutine::GetSpecialPort) => {
                    let port = word(reply, 28);
                    if port == task_port || port == host_port {
                        process.ports.deallocate(port);
                    }
                }
                _ => {}
            }
        } else if matches!(
            MachPortRoutine::from_raw(id),
            Some(MachPortRoutine::Allocate | MachPortRoutine::Construct)
        ) && reply_size >= 40
            && word(reply, 32) == KernReturn::Success.code()
        {
            process.ports.discard_unpublished(word(reply, 36));
        }
    };
    if (frame.arguments[6] as u32) < reply_size {
        rollback_mig_reply_rights(reply);
        return Some(MachMsgReturn::RcvTooLarge.code());
    }
    let reply_bits = if is_complex { 0x8000_1200 } else { 0x1200 };
    for (i, value) in [reply_bits, reply_size, 0, local, 0, id + 100]
        .into_iter()
        .enumerate()
    {
        write_value(reply, i * 4, value);
    }
    // COPY_SEND preserves the host send reference. MAKE_SEND_ONCE supplies a
    // single kernel reply and is consumed by this synchronous delivery; it does
    // not create a lasting user send right on the reply port.
    if unsafe {
        write(
            process.host_context,
            a[0],
            reply.as_ptr(),
            reply_size as usize,
        )
    } != 0
    {
        rollback_mig_reply_rights(reply);
        Some(MachMsgReturn::RcvInvalidData.code())
    } else {
        if TaskRoutine::from_raw(id) == Some(TaskRoutine::ThreadCreateRunning)
            && is_complex
            && !process.thread_objects.publish(word(reply, 28))
        {
            return Some(MachMsgReturn::SendInvalidHeader.code());
        }
        Some(MachMsgReturn::Success.code())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::c_void;

    fn hex(s: &str) -> Vec<u8> {
        assert!(s.len().is_multiple_of(2));
        (0..s.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&s[at..at + 2], 16).unwrap())
            .collect()
    }

    // Validate the actual MIG output with Apple's parser when running on macOS.
    // Checking only its tag bytes missed the mandatory root end marker.
    #[cfg(target_os = "macos")]
    fn assert_native_iokit_property(data: &[u8], number: bool) {
        #[link(name = "IOKit", kind = "framework")]
        unsafe extern "C" {
            fn IOCFUnserializeWithSize(
                bytes: *const u8,
                size: usize,
                allocator: *const c_void,
                options: usize,
                error: *mut *const c_void,
            ) -> *const c_void;
        }
        #[link(name = "CoreFoundation", kind = "framework")]
        unsafe extern "C" {
            fn CFGetTypeID(value: *const c_void) -> usize;
            fn CFBooleanGetTypeID() -> usize;
            fn CFNumberGetTypeID() -> usize;
            fn CFBooleanGetValue(value: *const c_void) -> u8;
            fn CFNumberGetValue(value: *const c_void, kind: isize, output: *mut i64) -> u8;
            fn CFRelease(value: *const c_void);
        }
        unsafe {
            let value = IOCFUnserializeWithSize(
                data.as_ptr(),
                data.len(),
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
            );
            assert!(
                !value.is_null(),
                "IOKit rejected the serialized root property"
            );
            if number {
                assert_eq!(CFGetTypeID(value), CFNumberGetTypeID());
                let mut decoded = 0i64;
                assert_ne!(CFNumberGetValue(value, 4, &mut decoded), 0); // SInt64
                assert_eq!(decoded, 1);
            } else {
                assert_eq!(CFGetTypeID(value), CFBooleanGetTypeID());
                assert_ne!(CFBooleanGetValue(value), 0);
            }
            CFRelease(value);
        }
    }

    #[cfg(target_os = "macos")]
    fn assert_native_iokit_string(data: &[u8], expected: &str) {
        #[link(name = "IOKit", kind = "framework")]
        unsafe extern "C" {
            fn IOCFUnserializeWithSize(
                bytes: *const u8,
                size: usize,
                allocator: *const c_void,
                options: usize,
                error: *mut *const c_void,
            ) -> *const c_void;
        }
        #[link(name = "CoreFoundation", kind = "framework")]
        unsafe extern "C" {
            fn CFGetTypeID(value: *const c_void) -> usize;
            fn CFStringGetTypeID() -> usize;
            fn CFStringGetCString(
                value: *const c_void,
                buffer: *mut i8,
                size: isize,
                encoding: u32,
            ) -> u8;
            fn CFRelease(value: *const c_void);
        }
        unsafe {
            let value = IOCFUnserializeWithSize(
                data.as_ptr(),
                data.len(),
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
            );
            assert!(!value.is_null(), "IOKit rejected the serialized string");
            assert_eq!(CFGetTypeID(value), CFStringGetTypeID());
            let mut decoded = [0i8; 16];
            assert_ne!(
                CFStringGetCString(
                    value,
                    decoded.as_mut_ptr(),
                    decoded.len() as isize,
                    0x0800_0100, // kCFStringEncodingUTF8
                ),
                0
            );
            assert_eq!(
                std::ffi::CStr::from_ptr(decoded.as_ptr()).to_str().unwrap(),
                expected
            );
            CFRelease(value);
        }
    }

    unsafe extern "C" fn read(
        context: *const c_void,
        address: u64,
        out: *mut u8,
        size: usize,
    ) -> u32 {
        let memory = &*(context as *const [u8; 128]);
        let Some(end) = (address as usize).checked_add(size) else {
            return 14;
        };
        let Some(bytes) = memory.get(address as usize..end) else {
            return 14;
        };
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, size);
        0
    }
    unsafe extern "C" fn write(
        context: *const c_void,
        address: u64,
        data: *const u8,
        size: usize,
    ) -> u32 {
        let memory = &mut *(context as *mut [u8; 128]);
        let Some(end) = (address as usize).checked_add(size) else {
            return 14;
        };
        let Some(bytes) = memory.get_mut(address as usize..end) else {
            return 14;
        };
        std::ptr::copy_nonoverlapping(data, bytes.as_mut_ptr(), size);
        0
    }
    unsafe extern "C" fn write_failure(
        _context: *const c_void,
        _address: u64,
        _data: *const u8,
        _size: usize,
    ) -> u32 {
        14
    }
    unsafe extern "C" fn read_send_memory(
        context: *const c_void,
        address: u64,
        out: *mut u8,
        size: usize,
    ) -> u32 {
        let memory = &*(context as *const [u8; 4096]);
        let Some(end) = (address as usize).checked_add(size) else {
            return 14;
        };
        let Some(bytes) = memory.get(address as usize..end) else {
            return 14;
        };
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, size);
        0
    }
    unsafe extern "C" fn write_send_memory(
        context: *const c_void,
        address: u64,
        data: *const u8,
        size: usize,
    ) -> u32 {
        let memory = &mut *(context as *mut [u8; 4096]);
        let Some(end) = (address as usize).checked_add(size) else {
            return 14;
        };
        let Some(bytes) = memory.get_mut(address as usize..end) else {
            return 14;
        };
        std::ptr::copy_nonoverlapping(data, bytes.as_mut_ptr(), size);
        0
    }
    fn request(memory: &mut [u8; 128], local: u32, count: u32) -> TrapFrame {
        memory.fill(0);
        for (i, value) in [0x1513, 40, 0x303, local, 0, 200, 0, 1, 5, count]
            .into_iter()
            .enumerate()
        {
            memory[i * 4..i * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (40 << 32) | 0x1513,
                ((local as u64) << 32) | 0x303,
                200 << 32,
                (local as u64) << 32,
                128,
                0,
            ],
            ..Default::default()
        }
    }
    // The request body is the device-captured MIG3215 request, with only
    // namespace-specific names redirected. Reply layout is Apple-MIG checked.
    fn extract_once(process: &Process, memory: &mut [u8; 128], receive: u32, local: u32) -> u32 {
        memory.fill(0);
        let captured =
            hex("131500002800000003010000030a0000000000008f0c00000000000001000000130e000015000000");
        memory[..40].copy_from_slice(&captured);
        for (at, value) in [(12, local), (32, receive)] {
            memory[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        let frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (40 << 32) | 0x1513,
                (u64::from(local) << 32) | 0x103,
                3215 << 32,
                u64::from(local) << 32,
                128,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(process, &frame), Some(0));
        assert_eq!(
            (word(memory, 0), word(memory, 4), word(memory, 20)),
            (0x8000_1200, 40, 3315)
        );
        assert_eq!(word(memory, 24), 1);
        assert_eq!(&memory[32..40], &[0, 0, 0, 0, 0, 0, 18, 0]);
        word(memory, 28)
    }

    #[test]
    fn extracted_send_once_is_owned_consumed_and_delivered_like_native_mach() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        assert!(process.ports.acquire_send(0x103));
        let receive = process.ports.construct(0).unwrap();
        let local = process.ports.construct(0x1000).unwrap();
        let alias = extract_once(&process, &mut memory, receive, local);
        assert_ne!(alias, receive);
        assert_eq!(process.ports.port_type(alias), Ok(1 << 18));
        assert!(!process.ports.has_send(receive) && !process.ports.has_send(alias));
        assert!(!process.ports.acquire_send(alias));
        let other = Process::new(2, 0, 3);
        assert_eq!(other.ports.send_once_target(alias), None);
        memory.fill(0);
        for (at, value) in [(0, 18u32), (4, 24), (8, alias), (20, 123)] {
            memory[64 + at..68 + at].copy_from_slice(&value.to_le_bytes());
        }
        let send = TrapFrame {
            number: -47,
            arguments: [
                64,
                0x4_0000_0001,
                (24 << 32) | 18,
                u64::from(alias),
                123 << 32,
                0,
                0,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &send), Some(0));
        assert_eq!(process.ports.port_type(alias), Err(15));
        assert_eq!(message2(&process, &send), Some(0x10000003));
        let recv = TrapFrame {
            number: -47,
            arguments: [64, 0x102, 0, 0, 0, u64::from(receive) << 32, 128, 0],
            ..Default::default()
        };
        assert_eq!(message2(&process, &recv), Some(0));
        assert_eq!(
            (
                word(&memory[64..], 0),
                word(&memory[64..], 8),
                word(&memory[64..], 12),
                word(&memory[64..], 20)
            ),
            (18 << 8, 0, receive, 123)
        );
        let alias = process.ports.make_send_once(receive).unwrap();
        assert_eq!(crate::darwin::xpc::drop_send_once(&process, alias), Some(0));
        assert_eq!(message2(&process, &recv), Some(0));
        assert_eq!(
            (
                word(&memory[64..], 4),
                word(&memory[64..], 12),
                word(&memory[64..], 20)
            ),
            (24, receive, 71)
        );
        let alias = process.ports.make_send_once(receive).unwrap();
        assert_eq!(process.ports.destroy(receive), 0);
        assert_eq!(process.ports.port_type(alias), Ok(1 << 20));
        assert_eq!(crate::darwin::xpc::drop_send_once(&process, alias), Some(0));
        assert_eq!(process.ports.port_type(alias), Err(15));
    }

    #[test]
    fn send_once_failed_copyin_and_full_queue_do_not_consume_right() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        let receive = process.ports.construct(0).unwrap();
        for index in 0..=crate::darwin::xpc::LOCAL_MESSAGE_CAPACITY {
            let alias = process.ports.make_send_once(receive).unwrap();
            memory.fill(0);
            for (at, value) in [(0, 18u32), (4, 24), (8, alias), (20, 123)] {
                memory[64 + at..68 + at].copy_from_slice(&value.to_le_bytes());
            }
            let send = TrapFrame {
                number: -47,
                arguments: [
                    64,
                    0x4_0000_0001,
                    (24 << 32) | 18,
                    u64::from(alias),
                    123 << 32,
                    0,
                    0,
                    0,
                ],
                ..Default::default()
            };
            assert_eq!(
                crate::darwin::xpc::send_local(&process, &send, 120, 24),
                0x10000002
            );
            assert_eq!(process.ports.send_once_target(alias), Some(receive));
            if index < crate::darwin::xpc::LOCAL_MESSAGE_CAPACITY {
                assert_eq!(message2(&process, &send), Some(0));
            } else {
                assert_eq!(message2(&process, &send), Some(0x10000004));
                assert_eq!(process.ports.send_once_target(alias), Some(receive));
                let recv = TrapFrame {
                    number: -47,
                    arguments: [96, 0x102, 0, 0, 0, u64::from(receive) << 32, 32, 0],
                    ..Default::default()
                };
                assert_eq!(message2(&process, &recv), Some(0));
                assert_eq!(message2(&process, &send), Some(0));
                assert_eq!(process.ports.port_type(alias), Err(15));
            }
        }
    }

    #[test]
    fn extract_send_once_copyout_failure_rolls_back_name() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write_failure);
        process.ports.acquire_send(0x103);
        let receive = process.ports.construct(0).unwrap();
        let local = process.ports.construct(0x1000).unwrap();
        let mut frame = request(&mut memory, local, 0);
        memory[8..12].copy_from_slice(&0x103u32.to_le_bytes());
        memory[20..24].copy_from_slice(&3215u32.to_le_bytes());
        memory[32..36].copy_from_slice(&receive.to_le_bytes());
        memory[36..40].copy_from_slice(&21u32.to_le_bytes());
        frame.arguments[3] = (u64::from(local) << 32) | 0x103;
        frame.arguments[4] = 3215 << 32;
        assert_eq!(message2(&process, &frame), Some(0x10004008));
        let mut available = 0;
        while process.ports.allocate_receive().is_some() {
            available += 1;
        }
        assert_eq!(available, crate::mach::CAPACITY - 5); // CAPACITY minus three reserved and two owned.
    }

    #[test]
    fn set_port_limits_rpc_updates_state_and_reports_kernel_errors() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        assert!(process.ports.acquire_send(0x103));
        let local = process.ports.construct(0x1000).unwrap();
        let port = process.ports.construct(0x10).unwrap();
        for (name, flavor, count, limit, expected) in [
            (port, 1, 1, 16, 0),
            (port, 1, 1, 1024, 0),
            (port, 1, 1, 1025, 18),
            (port, 2, 1, 5, 4),
            (port, 1, 0, 5, 5),
            (0xbeef, 1, 1, 5, 15),
            (0x103, 1, 1, 5, 17),
        ] {
            memory.fill(0);
            for (offset, value) in [
                (0, 0x1513u32),
                (4, 48),
                (8, 0x103),
                (12, local),
                (20, 3218),
                (32, name),
                (36, flavor),
                (40, count),
                (44, limit),
            ] {
                memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            }
            let send_size = 44 + count * 4;
            memory[4..8].copy_from_slice(&send_size.to_le_bytes());
            memory[24..32].copy_from_slice(&NDR);
            let frame = TrapFrame {
                number: -47,
                arguments: [
                    0,
                    0x2_0000_0003,
                    u64::from(send_size) << 32 | 0x1513,
                    (u64::from(local) << 32) | 0x103,
                    3218 << 32,
                    u64::from(local) << 32,
                    128,
                    0,
                ],
                ..Default::default()
            };
            let old_limit = process.ports.queue_limit(port).unwrap();
            assert_eq!(message2(&process, &frame), Some(0));
            assert_eq!(word(&memory, 20), 3318);
            assert_eq!(word(&memory, 32), expected);
            assert_eq!(word(&memory, 4), 36);
            assert_eq!(word(&memory, 12), local);
            assert_eq!(
                process.ports.queue_limit(port).unwrap(),
                if expected == 0 { limit } else { old_limit }
            );
        }
    }

    #[test]
    fn host_privileged_rpc_returns_the_existing_host_port() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        assert!(process.ports.acquire_send(0x303));
        let local = process.ports.construct(0x1000).unwrap();
        for (offset, value) in [
            (0, 0x1513u32),
            (4, 40),
            (8, 0x303),
            (12, local),
            (20, 412),
            (28, 1),
            (32, u32::MAX),
            (36, 1),
        ] {
            memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        let frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (40 << 32) | 0x1513,
                ((local as u64) << 32) | 0x303,
                412 << 32,
                (local as u64) << 32,
                128,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!((word(&memory, 0), word(&memory, 4)), (0x8000_1200, 40));
        assert_eq!((word(&memory, 24), word(&memory, 28)), (1, 0x303));
        assert_eq!(word(&memory, 36), 19 << 16);
    }

    fn write_main_queue_message(memory: &mut [u8; 4096], address: usize, port: u32, id: u32) {
        for (index, value) in [0x13, 24, port, 0, 0, id].into_iter().enumerate() {
            memory[address + index * 4..address + index * 4 + 4]
                .copy_from_slice(&value.to_le_bytes());
        }
    }

    fn main_queue_send(address: u64, port: u32, id: u32) -> TrapFrame {
        TrapFrame {
            number: -47,
            arguments: [
                address,
                0x4_0000_0011,
                24 << 32 | 0x13,
                u64::from(port),
                u64::from(id) << 32,
                0,
                0,
                0,
            ],
            ..Default::default()
        }
    }

    fn main_queue_vector_receive(
        memory: &mut [u8; 4096],
        output: u64,
        port: u32,
        options: u64,
    ) -> TrapFrame {
        memory[..48].fill(0);
        memory[..8].copy_from_slice(&output.to_le_bytes());
        memory[20..24].copy_from_slice(&512u32.to_le_bytes());
        TrapFrame {
            number: -47,
            arguments: [0, options, 2 << 32, 0, 0, u64::from(port) << 32, 2, 0],
            ..Default::default()
        }
    }

    #[test]
    fn legacy_main_queue_wakeup_uses_the_same_local_fifo() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 4096];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read_send_memory);
        process.copy_out = Some(write_send_memory);
        let port = process.ports.construct(0x10).unwrap();
        write_main_queue_message(&mut memory, 256, port, 0);
        let mut expected = memory[256..280].to_vec();
        expected[12..16].copy_from_slice(&port.to_le_bytes());
        let send = TrapFrame {
            number: -31,
            arguments: [256, 0x11, 24, 0, 0, u64::from(port), 0, 0],
            ..Default::default()
        };
        assert_eq!(message(&process, &send), Some(0));
        let receive = TrapFrame {
            number: -31,
            arguments: [1024, 0x102, 0, 128, u64::from(port), 0, 0, 0],
            ..Default::default()
        };
        assert_eq!(message(&process, &receive), Some(0));
        assert_eq!(&memory[1024..1048], expected.as_slice());
        assert_eq!(message(&process, &receive), Some(0x1000_4003));
    }

    #[test]
    fn main_queue_send_only_message_is_received_before_a_timeout() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 4096];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read_send_memory);
        process.copy_out = Some(write_send_memory);
        let port = process.ports.construct(0x10).unwrap();
        process
            .workqueue
            .present
            .store(true, std::sync::atomic::Ordering::Release);
        process
            .workqueue
            .enabled
            .store(true, std::sync::atomic::Ordering::Release);
        write_main_queue_message(&mut memory, 256, port, 78);
        let mut expected = memory[256..280].to_vec();
        expected[12..16].copy_from_slice(&port.to_le_bytes());
        unsafe {
            assert!(!crate::darwin::kevent::hm_process_next_manager_event(
                &process
            ))
        };
        assert_eq!(message2(&process, &main_queue_send(256, port, 78)), Some(0));
        unsafe {
            assert!(crate::darwin::kevent::hm_process_next_manager_event(
                &process
            ))
        };
        let mut receive = TrapFrame {
            number: -47,
            arguments: [1024, 0x4_0000_0102, 0, 0, 0, u64::from(port) << 32, 24, 0],
            ..Default::default()
        };
        assert_eq!(message2(&process, &receive), Some(0x1000_4004));
        receive.arguments[6] = 128;
        assert_eq!(message2(&process, &receive), Some(0));
        unsafe {
            assert!(!crate::darwin::kevent::hm_process_next_manager_event(
                &process
            ))
        };
        assert_eq!(&memory[1024..1048], expected.as_slice());
        assert_eq!(word(&memory[1024..], 4 + 24), 8);
        assert_eq!(message2(&process, &receive), Some(0x1000_4003));
        // Corrupt the message header's remote port; the destination now comes
        // from the header, so this must be rejected as an invalid destination.
        memory[256 + 8..256 + 12].copy_from_slice(&0x2204u32.to_le_bytes());
        let invalid = main_queue_send(256, port, 78);
        assert_eq!(message2(&process, &invalid), Some(0x1000_0003));
    }

    #[test]
    fn main_queue_vector_send_and_receive_preserve_the_actual_message() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 4096];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read_send_memory);
        process.copy_out = Some(write_send_memory);
        let port = process.ports.construct(0x10).unwrap();
        write_main_queue_message(&mut memory, 512, port, 79);
        let mut expected = memory[512..536].to_vec();
        expected[12..16].copy_from_slice(&port.to_le_bytes());
        memory[..48].fill(0);
        memory[..8].copy_from_slice(&512u64.to_le_bytes());
        memory[16..20].copy_from_slice(&24u32.to_le_bytes());
        let send = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x5_0000_0001,
                (2 << 32) | 0x13,
                u64::from(port),
                79 << 32,
                0,
                0,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &send), Some(0));
        let receive = main_queue_vector_receive(&mut memory, 2048, port, 0x5_0700_0806);
        assert_eq!(message2(&process, &receive), Some(0));
        assert_eq!(&memory[2048..2072], expected.as_slice());
        assert_eq!(word(&memory[2048..], 4 + 24), 68);
        let timed = main_queue_vector_receive(&mut memory, 2048, port, 0x5_0700_0906);
        assert_eq!(message2(&process, &timed), Some(0x1000_4003));
        let no_name = TrapFrame {
            arguments: [0, 0x5_0700_0906, 2 << 32, 0, 0, 0, 2, 0],
            ..timed
        };
        assert_eq!(message2(&process, &no_name), Some(0x1000_4002));
    }

    #[test]
    fn runloop_vector_wakeup_preserves_auxiliary_and_failed_receive() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 4096];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read_send_memory);
        process.copy_out = Some(write_send_memory);
        let port = process.ports.construct(0x10).unwrap();
        write_main_queue_message(&mut memory, 512, port, 0);
        memory[..8].copy_from_slice(&512u64.to_le_bytes());
        memory[16..20].copy_from_slice(&24u32.to_le_bytes());
        memory[24..32].copy_from_slice(&1024u64.to_le_bytes());
        memory[40..44].copy_from_slice(&40u32.to_le_bytes());
        memory[1024..1064].fill(0x6a);
        memory[1024..1028].copy_from_slice(&40u32.to_le_bytes());
        memory[1028..1032].fill(0);
        let auxiliary = memory[1024..1064].to_vec();
        let send = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x5_0000_0011,
                (2 << 32) | 0x13,
                u64::from(port),
                0,
                0,
                2,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &send), Some(0));
        let mut peer = Process::new(2, 0, 3);
        let mut peer_memory = [0u8; 4096];
        peer.host_context = peer_memory.as_mut_ptr().cast();
        peer.copy_in = Some(read_send_memory);
        peer.copy_out = Some(write_send_memory);
        let peer_port = peer.ports.construct(0x10).unwrap();
        assert_eq!(peer_port, port); // names may coincide across guests
        let peer_receive = TrapFrame {
            arguments: [2048, 0x102, 0, 0, 0, u64::from(peer_port) << 32, 128, 0],
            ..Default::default()
        };
        assert_eq!(message2(&peer, &peer_receive), Some(0x10004003));
        let receive = main_queue_vector_receive(&mut memory, 2048, port, 0x5_0700_0906);
        memory[24..32].copy_from_slice(&4090u64.to_le_bytes());
        memory[44..48].copy_from_slice(&128u32.to_le_bytes());
        assert_eq!(message2(&process, &receive), Some(0x10004008));
        memory[24..32].copy_from_slice(&3072u64.to_le_bytes());
        assert_eq!(message2(&process, &receive), Some(0));
        assert_eq!(&memory[3072..3112], auxiliary.as_slice());
        assert_eq!(word(&memory[2048..], 20), 0);
        assert_eq!(message2(&process, &receive), Some(0x10004003));
        // A scalar receiver has no auxiliary buffer: XNU discards the opaque
        // activity vector while still delivering the ordinary message.
        memory[..8].copy_from_slice(&512u64.to_le_bytes());
        memory[16..20].copy_from_slice(&24u32.to_le_bytes());
        memory[24..32].copy_from_slice(&1024u64.to_le_bytes());
        memory[40..44].copy_from_slice(&40u32.to_le_bytes());
        assert_eq!(message2(&process, &send), Some(0));
        let scalar = TrapFrame {
            arguments: [2048, 0x102, 0, 0, 0, u64::from(port) << 32, 128, 0],
            ..Default::default()
        };
        assert_eq!(message2(&process, &scalar), Some(0));
        assert_eq!(message2(&process, &scalar), Some(0x10004003));
    }

    #[test]
    fn main_queue_vector_receive_honors_the_overwrite_address() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 4096];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read_send_memory);
        process.copy_out = Some(write_send_memory);
        let port = process.ports.construct(0x10).unwrap();
        write_main_queue_message(&mut memory, 512, port, 80);
        let mut expected = memory[512..536].to_vec();
        expected[12..16].copy_from_slice(&port.to_le_bytes());
        assert_eq!(message2(&process, &main_queue_send(512, port, 80)), Some(0));
        let receive = main_queue_vector_receive(&mut memory, 2048, port, 0x5_0700_0806);
        memory[8..16].copy_from_slice(&3072u64.to_le_bytes());
        assert_eq!(message2(&process, &receive), Some(0));
        assert_eq!(&memory[3072..3096], expected.as_slice());
        assert_ne!(&memory[2048..2072], expected.as_slice());
    }

    #[test]
    fn local_message_queue_is_bounded_and_preserves_fifo_order() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 4096];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read_send_memory);
        process.copy_out = Some(write_send_memory);
        let port = process.ports.construct(0x10).unwrap();
        let cap = crate::darwin::xpc::LOCAL_MESSAGE_CAPACITY as u32;
        for id in 0..cap {
            write_main_queue_message(&mut memory, 256, port, id);
            assert_eq!(message2(&process, &main_queue_send(256, port, id)), Some(0));
        }
        assert_eq!(
            message2(&process, &main_queue_send(256, port, cap)),
            Some(0x1000_0004)
        );
        for id in 0..cap {
            let receive = TrapFrame {
                number: -47,
                arguments: [1024, 0x4_0000_0102, 0, 0, 0, u64::from(port) << 32, 128, 0],
                ..Default::default()
            };
            assert_eq!(message2(&process, &receive), Some(0));
            assert_eq!(word(&memory[1024..], 20), id);
        }
    }

    #[test]
    fn local_vector_receive_wakes_a_blocked_thread_with_balanced_gate_hooks() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static LEFT: AtomicUsize = AtomicUsize::new(0);
        static ENTERED: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "C" fn leave() {
            LEFT.fetch_add(1, Ordering::SeqCst);
        }
        unsafe extern "C" fn enter() {
            ENTERED.fetch_add(1, Ordering::SeqCst);
        }
        let mut memory = Box::new([0u8; 4096]);
        let mut process = Box::new(Process::new(42, 1, 99));
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read_send_memory);
        process.copy_out = Some(write_send_memory);
        process.wait_leave = Some(leave);
        process.wait_enter = Some(enter);
        let port = process.ports.construct(0x10).unwrap();
        let process_address = (&*process as *const Process) as usize;
        for id in 100..132 {
            write_main_queue_message(&mut memory, 512, port, id);
            let send = main_queue_send(512, port, id);
            let receive = main_queue_vector_receive(&mut memory, 2048, port, 0x5_0700_0806);
            let prior = LEFT.load(Ordering::SeqCst);
            let receiver = std::thread::spawn(move || unsafe {
                message2(&*(process_address as *const Process), &receive)
            });
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
            while LEFT.load(Ordering::SeqCst) <= prior {
                assert!(
                    std::time::Instant::now() < deadline,
                    "local receiver never released the execution gate"
                );
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            assert!(!receiver.is_finished());
            assert_eq!(message2(&process, &send), Some(0));
            assert_eq!(receiver.join().unwrap(), Some(0));
            assert_eq!(word(&memory[2048..], 20), id);
            assert_eq!(LEFT.load(Ordering::SeqCst), ENTERED.load(Ordering::SeqCst));
        }
    }

    #[test]
    fn port_set_scalar_receive_consumes_only_member_messages() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 4096];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read_send_memory);
        process.copy_out = Some(write_send_memory);
        let member = process.ports.construct(0x10).unwrap();
        let nonmember = process.ports.construct(0x10).unwrap();
        let port_set = process.ports.allocate_port_set().unwrap();
        assert_eq!(process.ports.insert_member(member, port_set), 0);
        let receive_set = TrapFrame {
            number: -47,
            arguments: [
                1024,
                0x4_0000_0102,
                0,
                0,
                0,
                u64::from(port_set) << 32,
                128,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &receive_set), Some(0x1000_4003));
        let invalid = TrapFrame {
            arguments: [
                1024,
                0x4_0000_0102,
                0,
                0,
                0,
                u64::from(port_set ^ 1) << 32,
                128,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &invalid), Some(0x1000_4002));

        write_main_queue_message(&mut memory, 256, member, 201);
        let mut expected = memory[256..280].to_vec();
        expected[12..16].copy_from_slice(&member.to_le_bytes());
        assert_eq!(
            message2(&process, &main_queue_send(256, member, 201)),
            Some(0)
        );
        assert_eq!(message2(&process, &receive_set), Some(0));
        assert_eq!(&memory[1024..1048], expected.as_slice());
        assert_eq!(word(&memory[1024..], 8), member);

        write_main_queue_message(&mut memory, 256, nonmember, 202);
        assert_eq!(
            message2(&process, &main_queue_send(256, nonmember, 202)),
            Some(0)
        );
        assert_eq!(message2(&process, &receive_set), Some(0x1000_4003));
        let receive_nonmember = TrapFrame {
            arguments: [
                1024,
                0x4_0000_0102,
                0,
                0,
                0,
                u64::from(nonmember) << 32,
                128,
                0,
            ],
            ..receive_set
        };
        assert_eq!(message2(&process, &receive_nonmember), Some(0));
        assert_eq!(word(&memory[1024..], 8), nonmember);
        assert_eq!(word(&memory[1024..], 20), 202);
    }

    #[test]
    fn port_set_vector_receive_preserves_the_member_remote_port() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 4096];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read_send_memory);
        process.copy_out = Some(write_send_memory);
        let member = process.ports.construct(0x10).unwrap();
        let port_set = process.ports.allocate_port_set().unwrap();
        assert_eq!(process.ports.insert_member(member, port_set), 0);
        write_main_queue_message(&mut memory, 512, member, 203);
        let mut expected = memory[512..536].to_vec();
        expected[12..16].copy_from_slice(&member.to_le_bytes());
        assert_eq!(
            message2(&process, &main_queue_send(512, member, 203)),
            Some(0)
        );
        let receive = main_queue_vector_receive(&mut memory, 2048, port_set, 0x5_0700_0806);
        assert_eq!(message2(&process, &receive), Some(0));
        assert_eq!(&memory[2048..2072], expected.as_slice());
        assert_eq!(word(&memory[2048..], 8), member);
        let timed = main_queue_vector_receive(&mut memory, 2048, port_set, 0x5_0700_0906);
        assert_eq!(message2(&process, &timed), Some(0x1000_4003));
    }

    #[test]
    fn port_set_blocking_receive_wakes_on_member_send_with_balanced_gate_hooks() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static LEFT: AtomicUsize = AtomicUsize::new(0);
        static ENTERED: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "C" fn leave() {
            LEFT.fetch_add(1, Ordering::SeqCst);
        }
        unsafe extern "C" fn enter() {
            ENTERED.fetch_add(1, Ordering::SeqCst);
        }
        let mut memory = Box::new([0u8; 4096]);
        let mut process = Box::new(Process::new(42, 1, 99));
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read_send_memory);
        process.copy_out = Some(write_send_memory);
        process.wait_leave = Some(leave);
        process.wait_enter = Some(enter);
        let member = process.ports.construct(0x10).unwrap();
        let port_set = process.ports.allocate_port_set().unwrap();
        assert_eq!(process.ports.insert_member(member, port_set), 0);
        write_main_queue_message(&mut memory, 512, member, 204);
        let send = main_queue_send(512, member, 204);
        let receive = main_queue_vector_receive(&mut memory, 2048, port_set, 0x5_0700_0806);
        let process_address = (&*process as *const Process) as usize;
        let receiver = std::thread::spawn(move || unsafe {
            message2(&*(process_address as *const Process), &receive)
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        while LEFT.load(Ordering::SeqCst) == 0 {
            assert!(
                std::time::Instant::now() < deadline,
                "port-set receiver never released the execution gate"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(!receiver.is_finished());
        assert_eq!(message2(&process, &send), Some(0));
        assert_eq!(receiver.join().unwrap(), Some(0));
        assert_eq!(word(&memory[2048..], 8), member);
        assert_eq!(word(&memory[2048..], 20), 204);
        assert_eq!(LEFT.load(Ordering::SeqCst), ENTERED.load(Ordering::SeqCst));
    }

    #[test]
    fn notification_center_send_receive_message_queue_uses_local_xpc_reply() {
        let mut process = Process::new(77, 1, 2);
        let mut memory = Box::new([0u8; 4096]);
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read_send_memory);
        process.copy_out = Some(write_send_memory);
        let bootstrap = bootstrap_service(&process).unwrap();
        let reply = process.ports.construct(0x1000).unwrap();

        let request = hex(concat!(
            "13151300d8000000030b0000030d0000030e0000cf000040",
            "435058400500000000f00000b000000006000000",
            "68616e646c650000004000000000000000000000",
            "696e7374616e63650000000000a0000000000000000000000000000000000000",
            "666c616773000000004000000800000000000000",
            "6e616d65000000000090000025000000636f6d2e6170706c652e73797374656d2e",
            "6e6f74696669636174696f6e5f63656e74657200000000",
            "7479706500000000004000000700000000000000",
            "746172676574706964000000003000000000000000000000"
        ));
        assert_eq!(request.len(), 216);
        let mut request = request;
        request[8..12].copy_from_slice(&bootstrap.to_le_bytes());
        request[12..16].copy_from_slice(&reply.to_le_bytes());
        request[16..20].fill(0);
        let message_address = 64usize;
        memory[message_address..message_address + request.len()].copy_from_slice(&request);

        let frame = TrapFrame {
            number: -47,
            arguments: [
                message_address as u64,
                0x4_0311_4207,
                (request.len() as u64) << 32 | 0x13_1513,
                u64::from(reply) << 32 | u64::from(bootstrap),
                0x4000_00cf << 32,
                u64::from(reply) << 32,
                216,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(
            super::super::xpc::bootstrap_lookup_name(&request[24..]),
            Some(b"com.apple.system.notification_center\0".as_slice())
        );
        let mut copied = [0u8; 216];
        assert_eq!(
            unsafe {
                process.copy_in.unwrap()(
                    process.host_context,
                    message_address as u64,
                    copied.as_mut_ptr(),
                    copied.len(),
                )
            },
            0
        );
        assert_eq!(copied.as_slice(), request.as_slice());
        assert_eq!(word(&copied, 8), bootstrap);
        assert_eq!(word(&copied, 12), reply);
        // A missing service must leave launchd's shared pipe usable for the
        // next lookup. Keep the wire envelope identical to the captured call.
        let service_at = request.windows(6).position(|v| v == b"system").unwrap();
        memory[message_address + service_at..message_address + service_at + 6]
            .copy_from_slice(b"absent");
        assert_eq!(message2(&process, &frame), Some(0));
        let failed = &memory[message_address..];
        assert_eq!(word(failed, 0), 0x1200);
        assert_eq!(word(failed, 20), 0x2000_0000);
        assert_eq!(&failed[44..50], b"error\0");
        assert_eq!(word(failed, 52), 0x3000); // signed int64 ESRCH
        assert_eq!(quad(failed, 56), 3);
        let failed_size = word(failed, 4) as usize;
        assert_eq!(word(failed, failed_size + 40), 1); // bootstrap audit pid
        memory[message_address..message_address + request.len()].copy_from_slice(&request);
        assert_eq!(message2(&process, &frame), Some(0));
        let result = &memory[message_address..];
        let size = word(result, 4) as usize;
        assert_eq!(word(result, 12), reply);
        assert_eq!(word(result, 20), 0x2000_0000);
        assert_eq!(word(result, 24), 1); // complex Mach body, one descriptor
        assert!(process.ports.has_send(word(result, 28)));
        assert_eq!(word(result, 36), 17 << 16);
        assert_eq!(word(result, 40), 0x4058_5043);
        assert_eq!(word(result, size + 4), 52); // requested audit trailer
        assert_eq!(word(result, size + 24), 0); // bootstrap effective uid
        assert_eq!(word(result, size + 40), 1); // bootstrap sender, not client pid 77
        let receive = TrapFrame {
            number: -47,
            arguments: [
                message_address as u64,
                0x4_0700_420e,
                0,
                0,
                0,
                u64::from(reply) << 32,
                512,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(
            message2(&process, &receive),
            Some(0x10004003),
            "combined call must not leave a stale reply"
        );
    }

    #[test]
    fn host_io_main_query_returns_a_process_owned_send_right() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        assert!(process.ports.acquire_send(0x303));
        let local = process.ports.construct(0x1000).unwrap();
        memory.fill(0);
        for (offset, value) in [(0, 0x1513u32), (4, 24), (8, 0x303), (12, local), (20, 205)] {
            memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        let frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (24 << 32) | 0x1513,
                ((local as u64) << 32) | 0x303,
                205 << 32,
                (local as u64) << 32,
                128,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!((word(&memory, 0), word(&memory, 4)), (0x8000_1200, 40));
        assert_eq!((word(&memory, 12), word(&memory, 20)), (local, 305));
        assert_eq!((word(&memory, 24), word(&memory, 32)), (1, 0));
        let service = word(&memory, 28);
        assert!(process.ports.has_receive(service));
        assert!(process.ports.has_send(service));
        assert_eq!(word(&memory, 36), 17 << 16);
        // The guest's MOVE_SEND user reference can be released without
        // destroying the service-owned dispatch reference.
        assert_eq!(process.ports.modify_send_refs(service, -1), 0);
        assert!(process.ports.has_send(service));
    }

    #[test]
    fn iokit_server_version_uses_the_local_main_port() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        let io_main = process.ports.construct(0x10).unwrap();
        process
            .io_main_port
            .store(io_main, std::sync::atomic::Ordering::Release);
        let local = process.ports.construct(0x1000).unwrap();
        memory.fill(0);
        for (offset, value) in [
            (0, 0x1513u32),
            (4, 24),
            (8, io_main),
            (12, local),
            (20, 2877),
        ] {
            memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        let frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (24 << 32) | 0x1513,
                ((local as u64) << 32) | u64::from(io_main),
                2877 << 32,
                (local as u64) << 32,
                128,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!((word(&memory, 0), word(&memory, 4)), (0x1200, 44));
        assert_eq!((word(&memory, 12), word(&memory, 20)), (local, 2977));
        assert_eq!(&memory[24..32], &NDR);
        assert_eq!(word(&memory, 32), 0);
        assert_eq!(
            u64::from_le_bytes(memory[36..44].try_into().unwrap()),
            20_210_810
        );
    }

    #[test]
    fn iokit_short_optional_property_returns_not_found() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        let registry = io_registry_service(&process).unwrap();
        let local = process.ports.construct(0x1000).unwrap();
        // UIKit's ui-pip query on its background transition, with the
        // request port names and caller buffer remapped to the test process.
        let request = hex("131500005000000003220000030a000000000000490b00000000000001000000000000000100000000000000000000000700000075692d706970000000000000e8bd6e805b0000000008000000000000");
        memory[..request.len()].copy_from_slice(&request);
        memory[8..12].copy_from_slice(&registry.to_le_bytes());
        memory[12..16].copy_from_slice(&local.to_le_bytes());
        memory[64..72].copy_from_slice(&96u64.to_le_bytes());
        let frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (80 << 32) | 0x1513,
                ((local as u64) << 32) | u64::from(registry),
                2889 << 32,
                (local as u64) << 32,
                128,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!((word(&memory, 0), word(&memory, 4)), (0x1200, 36));
        assert_eq!((word(&memory, 12), word(&memory, 20)), (local, 2989));
        assert_eq!(&memory[24..32], &crate::mig::message::NDR);
        assert_eq!(word(&memory, 32), 0xe000_02f0);
        assert_eq!(&memory[96..], &[0; 32]);
    }

    #[test]
    fn iokit_apt_device_property_returns_a_serialized_number() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        let display = process.ports.construct(0x10).unwrap();
        process
            .io_display_service_port
            .store(display, std::sync::atomic::Ordering::Release);
        let local = process.ports.construct(0x1000).unwrap();
        memory.fill(0);
        for (offset, value) in [
            (0, 0x1513u32),
            (4, 84),
            (8, display),
            (12, local),
            (20, 2889),
            (48, 10),
        ] {
            memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        memory[24..32].copy_from_slice(&NDR);
        memory[52..62].copy_from_slice(b"APTDevice\0");
        memory[68..76].copy_from_slice(&96u64.to_le_bytes());
        memory[76..84].copy_from_slice(&16u64.to_le_bytes());
        let frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (84 << 32) | 0x1513,
                ((local as u64) << 32) | u64::from(display),
                2889 << 32,
                (local as u64) << 32,
                128,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!((word(&memory, 0), word(&memory, 4)), (0x8000_1200, 64));
        assert_eq!((word(&memory, 12), word(&memory, 20)), (local, 2989));
        assert_eq!((word(&memory, 24), word(&memory, 40)), (1, 0));
        assert_eq!(word(&memory, 36), 1 << 24);
        assert_eq!(u64::from_le_bytes(memory[52..60].try_into().unwrap()), 16);
        assert_eq!(&memory[96..100], &[0xd3, 0, 0, 0]);
        assert_eq!(
            u32::from_le_bytes(memory[100..104].try_into().unwrap()),
            0x8400_0040
        );
        assert_eq!(u64::from_le_bytes(memory[104..112].try_into().unwrap()), 1);
        #[cfg(target_os = "macos")]
        assert_native_iokit_property(&memory[96..112], true);
    }

    #[test]
    fn iokit_supports_apt_returns_serialized_true() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        let registry = process.ports.construct(0x10).unwrap();
        process
            .io_registry_port
            .store(registry, std::sync::atomic::Ordering::Release);
        let local = process.ports.construct(0x1000).unwrap();
        memory.fill(0);
        for (offset, value) in [
            (0, 0x1513u32),
            (4, 88),
            (8, registry),
            (12, local),
            (20, 2889),
            (48, 13),
        ] {
            memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        memory[24..32].copy_from_slice(&NDR);
        memory[52..65].copy_from_slice(b"supports-apt\0");
        memory[72..80].copy_from_slice(&96u64.to_le_bytes());
        memory[80..88].copy_from_slice(&8u64.to_le_bytes());
        let frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (88 << 32) | 0x1513,
                ((local as u64) << 32) | u64::from(registry),
                2889 << 32,
                (local as u64) << 32,
                128,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!((word(&memory, 0), word(&memory, 4)), (0x8000_1200, 64));
        assert_eq!(&memory[96..104], &[0xd3, 0, 0, 0, 1, 0, 0, 0x8b]);
        #[cfg(target_os = "macos")]
        assert_native_iokit_property(&memory[96..104], false);
    }

    #[test]
    fn iokit_registry_path_returns_a_local_entry_port() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        let io_main = process.ports.construct(0x10).unwrap();
        process
            .io_main_port
            .store(io_main, std::sync::atomic::Ordering::Release);
        let local = process.ports.construct(0x1000).unwrap();
        memory.fill(0);
        for (offset, value) in [
            (0, 0x1513u32),
            (4, 68),
            (8, io_main),
            (12, local),
            (20, 2809),
            (36, 27),
        ] {
            memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        memory[24..32].copy_from_slice(&NDR);
        memory[40..67].copy_from_slice(b"IODeviceTree:/arm-io/disp0\0");
        let frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (68 << 32) | 0x1513,
                ((local as u64) << 32) | u64::from(io_main),
                2809 << 32,
                (local as u64) << 32,
                128,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!((word(&memory, 0), word(&memory, 4)), (0x8000_1200, 40));
        assert_eq!((word(&memory, 12), word(&memory, 20)), (local, 2909));
        assert_eq!((word(&memory, 24), word(&memory, 32)), (1, 0));
        let service = word(&memory, 28);
        assert!(process.ports.has_receive(service));
        assert!(process.ports.has_send(service));
        assert_eq!(word(&memory, 36), 17 << 16);
    }

    #[test]
    fn iokit_absent_registry_paths_return_null_without_creating_hardware() {
        for malformed in [false, true] {
            let mut process = Process::new(1, 0, 2);
            let mut memory = [0u8; 128];
            process.host_context = memory.as_mut_ptr().cast();
            process.copy_in = Some(read);
            process.copy_out = Some(write);
            let io_main = process.ports.construct(0x10).unwrap();
            process
                .io_main_port
                .store(io_main, std::sync::atomic::Ordering::Release);
            let local = process.ports.construct(0x1000).unwrap();
            for (offset, value) in [
                (0, 0x1513u32),
                (4, 64),
                (8, io_main),
                (12, local),
                (20, 2809),
                (36, 22),
            ] {
                memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            }
            memory[24..32].copy_from_slice(&NDR);
            memory[40..62].copy_from_slice(b"IODeviceTree:/buttons\0");
            if malformed {
                memory[61] = b'x';
            }
            let original = memory;
            let frame = TrapFrame {
                number: -47,
                arguments: [
                    0,
                    0x2_0000_0003,
                    (64 << 32) | 0x1513,
                    ((local as u64) << 32) | u64::from(io_main),
                    2809 << 32,
                    (local as u64) << 32,
                    48,
                    0,
                ],
                ..Default::default()
            };
            if malformed {
                assert_eq!(message2(&process, &frame), None);
                assert_eq!(memory, original);
            } else {
                assert_eq!(message2(&process, &frame), Some(0));
                assert_eq!((word(&memory, 0), word(&memory, 4)), (0x8000_1200, 40));
                assert_eq!((word(&memory, 24), word(&memory, 28)), (1, 0));
                assert_eq!(word(&memory, 36), 17 << 16);
            }
            assert_eq!(
                process
                    .io_registry_port
                    .load(std::sync::atomic::Ordering::Acquire),
                0
            );
        }
    }

    #[test]
    fn iokit_product_path_acquires_receive_only_master_and_returns_local_service() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        let io_main = process.ports.construct(0x10).unwrap();
        assert_eq!(process.ports.deallocate(io_main), 0);
        assert!(process.ports.has_receive(io_main));
        assert!(!process.ports.has_send(io_main));
        process
            .io_main_port
            .store(io_main, std::sync::atomic::Ordering::Release);
        let local = process.ports.construct(0x1000).unwrap();
        memory.fill(0);
        let captured = hex("1315000040000000032200000308000000000000f90a000000000000010000000000000016000000494f446576696365547265653a2f70726f64756374000000");
        assert_eq!(captured.len(), 64);
        memory[..64].copy_from_slice(&captured);
        for (offset, value) in [(8, io_main), (12, local)] {
            memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        let frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (64 << 32) | 0x1513,
                ((local as u64) << 32) | u64::from(io_main),
                2809 << 32,
                (local as u64) << 32,
                48,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!((word(&memory, 0), word(&memory, 4)), (0x8000_1200, 40));
        assert_eq!((word(&memory, 12), word(&memory, 20)), (local, 2909));
        assert_eq!((word(&memory, 24), word(&memory, 32)), (1, 0));
        let service = word(&memory, 28);
        assert_ne!(service, 0);
        assert_ne!(service, io_main);
        assert!(process.ports.has_receive(service));
        assert!(process.ports.has_send(service));
        assert_eq!(word(&memory, 36), 17 << 16);
        assert!(process.ports.has_send(io_main));
        assert_eq!(
            process
                .io_registry_port
                .load(std::sync::atomic::Ordering::Acquire),
            service
        );
        assert_eq!(
            process
                .io_display_service_port
                .load(std::sync::atomic::Ordering::Acquire),
            0
        );

        // Releasing the descriptor's user reference must leave the
        // service-owned dispatch reference usable by the property RPC.
        assert_eq!(process.ports.modify_send_refs(service, -1), 0);
        assert!(process.ports.has_send(service));

        memory.fill(0);
        let captured = hex("1315000060000000032300000308000000000000490b000000000000010000000000000001000000000000000000000016000000617274776f726b2d646973706c61792d67616d757400000000000000a8c067135f0000000008000000000000");
        assert_eq!(captured.len(), 96);
        memory[..96].copy_from_slice(&captured);
        for (offset, value) in [(8, service), (12, local)] {
            memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        // Redirect only the captured guest pointer into this test's memory.
        memory[80..88].copy_from_slice(&96u64.to_le_bytes());
        let property = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (96 << 32) | 0x1513,
                ((local as u64) << 32) | u64::from(service),
                2889 << 32,
                (local as u64) << 32,
                72,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &property), Some(0));
        assert_eq!((word(&memory, 0), word(&memory, 4)), (0x8000_1200, 64));
        assert_eq!((word(&memory, 12), word(&memory, 20)), (local, 2989));
        assert_eq!(word(&memory, 24), 1);
        assert_eq!(quad(&memory, 28), 0); // properties == NULL
        assert_eq!(word(&memory, 36), 1 << 24);
        assert_eq!(word(&memory, 40), 0);
        assert_eq!(&memory[44..52], &NDR);
        assert_eq!(u64::from_le_bytes(memory[52..60].try_into().unwrap()), 12);
        assert_eq!(word(&memory, 60), 0); // propertiesCnt == 0
        let serialized = &[0xd3, 0, 0, 0, 2, 0, 0, 0x89, b'P', b'3', 0, 0];
        assert_eq!(&memory[96..108], serialized);
        assert!(process.ports.has_send(service));
        #[cfg(target_os = "macos")]
        assert_native_iokit_string(&memory[96..108], "P3");
    }

    #[test]
    fn iokit_display_match_returns_a_local_service_port() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        let io_main = process.ports.construct(0x10).unwrap();
        process
            .io_main_port
            .store(io_main, std::sync::atomic::Ordering::Release);
        let local = process.ports.construct(0x1000).unwrap();
        memory.fill(0);
        for (offset, value) in [
            (0, 0x1513u32),
            (4, 80),
            (8, io_main),
            (12, local),
            (20, 2880),
        ] {
            memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        memory[48..63].copy_from_slice(b"IOProviderClass");
        memory[68..77].copy_from_slice(b"AppleCLCD");
        let frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (80 << 32) | 0x1513,
                ((local as u64) << 32) | u64::from(io_main),
                2880 << 32,
                (local as u64) << 32,
                128,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!((word(&memory, 0), word(&memory, 4)), (0x8000_1200, 40));
        assert_eq!((word(&memory, 12), word(&memory, 20)), (local, 2980));
        assert_eq!((word(&memory, 24), word(&memory, 32)), (1, 0));
        let service = word(&memory, 28);
        assert!(process.ports.has_receive(service));
        assert!(process.ports.has_send(service));
        assert_eq!(word(&memory, 36), 17 << 16);
    }

    #[test]
    fn iokit_registry_property_returns_not_found_for_an_absent_value() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        let registry = process.ports.construct(0x10).unwrap();
        process
            .io_registry_port
            .store(registry, std::sync::atomic::Ordering::Release);
        let local = process.ports.construct(0x1000).unwrap();
        memory.fill(0);
        for (offset, value) in [
            (0, 0x1513u32),
            (4, 88),
            (8, registry),
            (12, local),
            (20, 2889),
            (48, 14),
            (72, 0x1000),
            (80, 2048),
        ] {
            memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        memory[24..32].copy_from_slice(&NDR);
        memory[52..66].copy_from_slice(b"missing-value\0");
        let frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (88 << 32) | 0x1513,
                ((local as u64) << 32) | u64::from(registry),
                2889 << 32,
                (local as u64) << 32,
                128,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!((word(&memory, 0), word(&memory, 4)), (0x1200, 36));
        assert_eq!((word(&memory, 12), word(&memory, 20)), (local, 2989));
        assert_eq!(&memory[24..32], &NDR);
        assert_eq!(word(&memory, 32), 0xe000_02f0);
    }

    #[test]
    fn iokit_property_bin_buf_accepts_the_full_captured_layout() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        let registry = process.ports.construct(0x10).unwrap();
        process
            .io_registry_port
            .store(registry, std::sync::atomic::Ordering::Release);
        let local = process.ports.construct(0x1000).unwrap();
        memory.fill(0);
        let captured = hex("1315000068000000033500000308000000000000490b0000000000000100000000000000010000000000000000000000200000004261736541646472657373416c69676e6d656e74526571756972656d656e74000000000048c30f3b5a0000000008000000000000");
        assert_eq!(captured.len(), 104);
        memory[..104].copy_from_slice(&captured);
        for (offset, value) in [(8, registry), (12, local)] {
            memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        let frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (104 << 32) | 0x1513,
                ((local as u64) << 32) | u64::from(registry),
                2889 << 32,
                (local as u64) << 32,
                72,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!((word(&memory, 0), word(&memory, 4)), (0x1200, 36));
        assert_eq!((word(&memory, 12), word(&memory, 20)), (local, 2989));
        assert_eq!(&memory[24..32], &NDR);
        assert_eq!(word(&memory, 32), 0xe000_02f0);
    }

    #[test]
    fn iokit_property_bin_buf_accepts_a_96_byte_request() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        let registry = process.ports.construct(0x10).unwrap();
        process
            .io_registry_port
            .store(registry, std::sync::atomic::Ordering::Release);
        let local = process.ports.construct(0x1000).unwrap();
        memory.fill(0);
        for (offset, value) in [
            (0, 0x1513u32),
            (4, 96),
            (8, registry),
            (12, local),
            (20, 2889),
            (36, 1),
            (48, 23),
        ] {
            memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        memory[24..32].copy_from_slice(&NDR);
        memory[52..75].copy_from_slice(b"IOPlatformSerialNumber\0");
        memory[80..88].copy_from_slice(&96u64.to_le_bytes());
        memory[88..96].copy_from_slice(&2048u64.to_le_bytes());
        let frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (96 << 32) | 0x1513,
                ((local as u64) << 32) | u64::from(registry),
                2889 << 32,
                (local as u64) << 32,
                72,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!((word(&memory, 0), word(&memory, 4)), (0x1200, 36));
        assert_eq!((word(&memory, 12), word(&memory, 20)), (local, 2989));
        assert_eq!(word(&memory, 32), 0xe000_02f0);
    }

    #[test]
    fn iokit_property_bin_buf_accepts_named_plane_and_search_options() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        let registry = process.ports.construct(0x10).unwrap();
        process
            .io_registry_port
            .store(registry, std::sync::atomic::Ordering::Release);
        let local = process.ports.construct(0x1000).unwrap();
        memory.fill(0);
        // Plane "IODeviceTree\0" (13 bytes, padded to 16 at 40..56),
        // name_offset=0 at 56, name_size=13 at 60, name="wifi-address\0" at 64..77,
        // options=3 (kIORegistryIterateRecursively|Parents) at 80,
        // output ptr at 84..92, capacity at 92..100 => total size 100.
        for (offset, value) in [
            (0, 0x1513u32),
            (4, 100),
            (8, registry),
            (12, local),
            (20, 2889),
            (36, 13),
            (60, 13),
            (80, 3),
        ] {
            memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        memory[24..32].copy_from_slice(&NDR);
        memory[40..53].copy_from_slice(b"IODeviceTree\0");
        memory[64..77].copy_from_slice(b"wifi-address\0");
        memory[84..92].copy_from_slice(&104u64.to_le_bytes());
        memory[92..100].copy_from_slice(&2048u64.to_le_bytes());
        let frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (100 << 32) | 0x1513,
                ((local as u64) << 32) | u64::from(registry),
                2889 << 32,
                (local as u64) << 32,
                72,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!((word(&memory, 0), word(&memory, 4)), (0x1200, 36));
        assert_eq!((word(&memory, 12), word(&memory, 20)), (local, 2989));
        assert_eq!(word(&memory, 32), 0xe000_02f0);
    }

    #[test]
    fn host_priority_rpc_returns_a_real_kernel_reply_without_leaking_rights() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        assert!(process.ports.acquire_send(0x303));
        let local = process.ports.construct(0x1000).unwrap();
        let frame = request(&mut memory, local, 8);
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!(word(&memory, 4), 72);
        assert_eq!(word(&memory, 12), local);
        assert_eq!(word(&memory, 20), 300);
        assert_eq!(word(&memory, 32), 0);
        assert_eq!(word(&memory, 36), 8);
        assert_eq!((word(&memory, 52), word(&memory, 68)), (31, 79));
        assert!(process.ports.is_reply(local));
        assert_eq!(process.ports.modify_send_refs(local, -1), 17);
        assert_eq!(process.ports.modify_send_refs(0x303, -1), 0);
        assert!(!process.ports.has_send(0x303));
    }

    fn set_special_port_request(memory: &mut [u8; 128], local: u32, port: u32) -> TrapFrame {
        memory.fill(0);
        for (offset, value) in [
            (0, 0x8000_1513u32),
            (4, 52),
            (8, 0x103),
            (12, local),
            (20, 3410),
            (24, 1),
            (28, port),
            (36, 19 << 16),
            (44, 1),
            (48, 10),
        ] {
            memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (52 << 32) | 0x1513,
                ((local as u64) << 32) | 0x103,
                3410 << 32,
                ((local as u64) << 32) | 1,
                128,
                0,
            ],
            ..Default::default()
        }
    }

    fn bootstrap_request(memory: &mut [u8; 128], local: u32) -> TrapFrame {
        let mut frame = request(memory, local, 8);
        for (offset, value) in [(4, 36u32), (8, 0x103), (20, 3409), (32, 4)] {
            memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        frame.arguments[2] = (36 << 32) | 0x1513;
        frame.arguments[3] = ((local as u64) << 32) | 0x103;
        frame.arguments[4] = 3409 << 32;
        frame
    }

    #[test]
    fn mig_bootstrap_lookup_returns_the_core_animation_send_right() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 4096];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read_send_memory);
        process.copy_out = Some(write_send_memory);
        super::bootstrap_service(&process).unwrap();
        let local = process.ports.construct(0x1000).unwrap();
        assert!(process.ports.acquire_send(0x303));
        let name = b"com.apple.coreanimation.render-server\0";
        let size = 152usize;
        for (index, value) in [0x1513, size as u32, 0x303, local, 0, 207]
            .into_iter()
            .enumerate()
        {
            memory[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        memory[24..24 + name.len()].copy_from_slice(name);
        let frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                ((size as u64) << 32) | 0x1513,
                ((local as u64) << 32) | 0x303,
                207 << 32,
                (local as u64) << 32,
                4096,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!(word(&memory, 4), 52);
        assert_eq!(word(&memory, 12), local);
        assert_eq!(word(&memory, 20), 307);
        assert_eq!(word(&memory, 24), 1);
        assert_eq!(word(&memory, 48), 0);
        assert!(process.ports.has_receive(word(&memory, 28)));
    }

    #[test]
    fn task_bootstrap_port_query_returns_a_process_owned_send_right() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        assert!(process.ports.acquire_send(0x103));
        let local = process.ports.construct(0x1000).unwrap();
        for _ in 0..2 {
            let frame = bootstrap_request(&mut memory, local);
            assert_eq!(message2(&process, &frame), Some(0));
            assert_eq!(word(&memory, 0), 0x8000_1200);
            assert_eq!(
                (word(&memory, 4), word(&memory, 12), word(&memory, 20)),
                (40, local, 3509)
            );
            let service = word(&memory, 28);
            assert_eq!(word(&memory, 24), 1);
            assert_ne!(service, 0);
            assert!(process.ports.has_receive(service));
            assert!(process.ports.has_send(service));
            assert_eq!((word(&memory, 32), word(&memory, 36)), (0, 17 << 16));
        }
        assert_eq!(process.ports.modify_send_refs(0x103, -1), 0);
        assert!(!process.ports.has_send(0x103));
        assert_eq!(process.ports.modify_send_refs(local, -1), 17);
    }

    #[test]
    fn task_identity_token_returns_a_transferable_send_right() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        assert!(process.ports.acquire_send(0x103));
        let local = process.ports.construct(0x1000).unwrap();
        for (offset, value) in [(0, 0x1513u32), (4, 24), (8, 0x103), (12, local), (20, 3457)] {
            memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        let frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (24 << 32) | 0x1513,
                (u64::from(local) << 32) | 0x103,
                3457 << 32,
                u64::from(local) << 32,
                48,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &frame), Some(0));
        let token = word(&memory, 28);
        assert_eq!(
            (
                word(&memory, 0),
                word(&memory, 4),
                word(&memory, 12),
                word(&memory, 20)
            ),
            (0x8000_1200, 40, local, 3557)
        );
        assert_eq!(
            (word(&memory, 24), word(&memory, 36), frame.result[0]),
            (1, 17 << 16, 0)
        );
        assert!(process.ports.has_send(token));
        let reply = process.ports.construct(0x1000).unwrap();
        for (offset, value) in [(0, 0x1513u32), (4, 36), (8, token), (12, reply), (20, 3458)] {
            memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        memory[24..32].copy_from_slice(&crate::mig::NDR);
        memory[32..36].copy_from_slice(&0u32.to_le_bytes());
        let mut frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (36 << 32) | 0x1513,
                (u64::from(reply) << 32) | u64::from(token),
                3458 << 32,
                u64::from(reply) << 32,
                48,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!(
            (word(&memory, 4), word(&memory, 20), word(&memory, 28)),
            (40, 3558, 0x103)
        );
        assert!(process.ports.has_send(0x103));
        memory[4..8].copy_from_slice(&25u32.to_le_bytes());
        assert_eq!(message2(&process, &frame), Some(0x10000010));
        assert!(process.ports.has_send(token));
        memory[4..8].copy_from_slice(&36u32.to_le_bytes());
        memory[8..12].copy_from_slice(&0x777u32.to_le_bytes());
        frame.arguments[3] = (u64::from(reply) << 32) | 0x777;
        assert_eq!(message2(&process, &frame), None);
    }

    #[test]
    fn identity_token_copyout_failure_rolls_back_transferable_rights() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write_failure);
        assert!(process.ports.acquire_send(0x103));
        let local = process.ports.construct(0x1000).unwrap();
        for (offset, value) in [(0, 0x1513u32), (4, 24), (8, 0x103), (12, local), (20, 3457)] {
            memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        let frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (24 << 32) | 0x1513,
                (u64::from(local) << 32) | 0x103,
                3457 << 32,
                u64::from(local) << 32,
                48,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &frame), Some(0x10004008));
        assert_eq!(process.ports.allocate_receive(), Some(0x507));
        process.ports.deallocate(0x507); // The rolled-back token released slot 0x200.

        process.copy_out = Some(write);
        assert_eq!(message2(&process, &frame), Some(0));
        let token = word(&memory, 28);
        let reply = process.ports.construct(0x1000).unwrap();
        for (offset, value) in [(0, 0x1513u32), (4, 36), (8, token), (12, reply), (20, 3458)] {
            memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        memory[24..32].copy_from_slice(&crate::mig::NDR);
        memory[32..36].copy_from_slice(&0u32.to_le_bytes());
        let frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (36 << 32) | 0x1513,
                (u64::from(reply) << 32) | u64::from(token),
                3458 << 32,
                u64::from(reply) << 32,
                48,
                0,
            ],
            ..Default::default()
        };
        process.copy_out = Some(write_failure);
        assert_eq!(message2(&process, &frame), Some(0x10004008));
        assert_eq!(process.ports.modify_send_refs(0x103, -1), 0);
        assert!(!process.ports.has_send(0x103));
    }

    #[test]
    fn compact_debug_control_query_returns_the_installed_send_right() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        assert!(process.ports.acquire_send(0x103));
        let local = process.ports.construct(0x1000).unwrap();
        let debug = process.ports.construct(0x10).unwrap();
        process
            .debug_control_port
            .store(debug, std::sync::atomic::Ordering::Release);
        for (offset, value) in [
            (0, 0x1513u32),
            (4, 36),
            (8, 0x103),
            (12, local),
            (20, 3409),
            (24, 1),
            (28, 10),
            (32, 0),
        ] {
            memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        let frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (36 << 32) | 0x1513,
                ((local as u64) << 32) | 0x103,
                3409 << 32,
                (local as u64) << 32,
                128,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!(word(&memory, 0), 0x8000_1200);
        assert_eq!((word(&memory, 4), word(&memory, 20)), (40, 3509));
        assert_eq!((word(&memory, 24), word(&memory, 28)), (1, debug));
        assert_eq!(word(&memory, 36), 17 << 16);
        assert!(process.ports.has_send(debug));
    }

    #[test]
    fn task_set_special_port_accepts_a_copy_send_debug_control_right() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        assert!(process.ports.acquire_send(0x103));
        let local = process.ports.construct(0x1000).unwrap();
        let debug = process.ports.construct(0x10).unwrap();
        let frame = set_special_port_request(&mut memory, local, debug);
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!(word(&memory, 0), 0x1200);
        assert_eq!(
            (word(&memory, 4), word(&memory, 12), word(&memory, 20)),
            (36, local, 3510)
        );
        assert_eq!((word(&memory, 24), word(&memory, 28)), (0, 1));
        assert_eq!(
            process
                .debug_control_port
                .load(std::sync::atomic::Ordering::Acquire),
            debug
        );
        let mut bad = set_special_port_request(&mut memory, local, debug);
        bad.arguments[6] = 35;
        assert_eq!(message2(&process, &bad), Some(0x10004004));
        assert_eq!(process.ports.modify_send_refs(debug, -1), 0);
    }

    #[test]
    fn thread_create_and_terminate_manage_only_registered_thread_objects() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        assert!(process.ports.acquire_send(0x103));
        let local = process.ports.construct(0x1000).unwrap();
        let mut create = request(&mut memory, local, 8);
        memory[4..8].copy_from_slice(&24u32.to_le_bytes());
        memory[8..12].copy_from_slice(&0x103u32.to_le_bytes());
        memory[20..24].copy_from_slice(&3411u32.to_le_bytes());
        create.arguments[2] = (24 << 32) | 0x1513;
        create.arguments[3] = ((local as u64) << 32) | 0x103;
        create.arguments[4] = 3411 << 32;
        assert_eq!(message2(&process, &create), Some(0));
        assert_eq!(word(&memory, 24), 1);
        let thread = word(&memory, 28);
        assert_eq!(word(&memory, 36), 17 << 16);
        assert!(process.thread_objects.contains(thread));
        assert!(process.ports.acquire_send(thread)); // One extra ref survives termination.
        let mut terminate = request(&mut memory, local, 8);
        memory[0..4].copy_from_slice(&0x1511u32.to_le_bytes()); // MOVE_SEND remote
        memory[4..8].copy_from_slice(&24u32.to_le_bytes());
        memory[8..12].copy_from_slice(&thread.to_le_bytes());
        memory[20..24].copy_from_slice(&3600u32.to_le_bytes());
        terminate.arguments[2] = (24 << 32) | 0x1511;
        terminate.arguments[3] = ((local as u64) << 32) | u64::from(thread);
        terminate.arguments[4] = 3600 << 32;
        terminate.arguments[6] = 35;
        assert_eq!(message2(&process, &terminate), Some(0x10004004));
        assert!(process.thread_objects.is_live(thread));
        assert!(process.ports.has_send(thread));
        terminate.arguments[6] = 128;
        assert_eq!(message2(&process, &terminate), Some(0));
        assert_eq!(word(&memory, 32), 0);
        assert!(process.thread_objects.contains(thread));
        assert!(!process.thread_objects.is_live(thread));
        assert!(process.ports.has_send(thread));
        terminate = request(&mut memory, local, 8);
        memory[0..4].copy_from_slice(&0x1511u32.to_le_bytes());
        memory[4..8].copy_from_slice(&24u32.to_le_bytes());
        memory[8..12].copy_from_slice(&thread.to_le_bytes());
        memory[20..24].copy_from_slice(&3600u32.to_le_bytes());
        terminate.arguments[2] = (24 << 32) | 0x1511;
        terminate.arguments[3] = ((local as u64) << 32) | u64::from(thread);
        terminate.arguments[4] = 3600 << 32;
        assert_eq!(message2(&process, &terminate), Some(0));
        assert_eq!(word(&memory, 32), 37);
        assert_eq!(process.ports.deallocate(thread), 0);
    }

    #[test]
    fn thread_policy_get_reports_unsupported_for_owned_threads_only() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        let thread = unsafe { super::super::threads::hm_process_attach_thread(&process, 1, 0) };
        assert_ne!(thread, 0);
        let local = process.ports.construct(0x1000).unwrap();
        let make = |memory: &mut [u8; 128]| {
            let mut frame = request(memory, local, 8);
            memory[4..8].copy_from_slice(&44u32.to_le_bytes());
            memory[8..12].copy_from_slice(&thread.to_le_bytes());
            memory[20..24].copy_from_slice(&3618u32.to_le_bytes());
            memory[24..32].copy_from_slice(&crate::mig::message::NDR);
            memory[32..36].copy_from_slice(&4u32.to_le_bytes());
            memory[36..40].copy_from_slice(&4u32.to_le_bytes());
            memory[40..44].copy_from_slice(&0u32.to_le_bytes());
            frame.arguments[2] = (44 << 32) | 0x1513;
            frame.arguments[3] = ((local as u64) << 32) | u64::from(thread);
            frame.arguments[4] = 3618 << 32;
            frame
        };
        let mut frame = make(&mut memory);
        frame.arguments[6] = 35;
        assert_eq!(message2(&process, &frame), Some(0x10004004));
        frame = make(&mut memory);
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!(
            (word(&memory, 4), word(&memory, 20), word(&memory, 32)),
            (36, 3718, 46)
        );
        frame = make(&mut memory);
        memory[28] = 0; // Reject an invalid NDR without fabricating policy data.
        assert_eq!(message2(&process, &frame), None);
        frame = make(&mut memory);
        memory[36..40].copy_from_slice(&1025u32.to_le_bytes());
        assert_eq!(message2(&process, &frame), None);
        let other = Process::new(2, 0, 3);
        assert_eq!(message2(&other, &frame), None);
        unsafe { super::super::threads::hm_process_detach_thread(&process) };
        frame = make(&mut memory);
        assert_eq!(message2(&process, &frame), None);
        // The ordinary root uses Process's existing mach_thread_self identity
        // without a dynamic TLS attachment. Exercise that production path too.
        let mut identity = TrapFrame {
            number: -27,
            ..Default::default()
        };
        assert!(process.dispatch(&mut identity));
        let root = identity.result[0] as u32;
        frame = make(&mut memory);
        memory[8..12].copy_from_slice(&root.to_le_bytes());
        frame.arguments[3] = ((local as u64) << 32) | u64::from(root);
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!(word(&memory, 32), 46);
    }

    #[test]
    fn legacy_thread_policy_rejects_changes_without_fabricating_priority() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        let mut identity = TrapFrame {
            number: -27,
            ..Default::default()
        };
        assert!(process.dispatch(&mut identity));
        let thread = identity.result[0] as u32;
        let local = process.ports.construct(0x1000).unwrap();
        let make = |memory: &mut [u8; 128]| {
            let mut f = request(memory, local, 8);
            for (at, value) in [
                (4, 48u32),
                (8, thread),
                (20, 3616),
                (32, 1),
                (36, 1),
                (40, 53),
                (44, 1),
            ] {
                memory[at..at + 4].copy_from_slice(&value.to_le_bytes());
            }
            memory[24..32].copy_from_slice(&crate::mig::message::NDR);
            f.arguments[2] = (48 << 32) | 0x1513;
            f.arguments[3] = ((local as u64) << 32) | u64::from(thread);
            f.arguments[4] = 3616 << 32;
            f
        };
        let f = make(&mut memory);
        assert_eq!(message2(&process, &f), Some(0));
        assert_eq!(
            (word(&memory, 4), word(&memory, 20), word(&memory, 32)),
            (36, 3716, 46)
        );
        let f = make(&mut memory);
        memory[36..40].copy_from_slice(&2u32.to_le_bytes());
        assert_eq!(message2(&process, &f), None);
        let f = make(&mut memory);
        memory[44..48].copy_from_slice(&2u32.to_le_bytes());
        assert_eq!(message2(&process, &f), None);
        let mut f = make(&mut memory);
        f.arguments[6] = 35;
        assert_eq!(message2(&process, &f), Some(0x10004004));
    }

    #[test]
    fn thread_policy_set_reports_unsupported_for_real_wire_request() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        let thread = process.thread_objects.create(&process).unwrap();
        let local = process.ports.construct(0x1000).unwrap();
        let mut frame = request(&mut memory, local, 8);
        // Actual AnimationKit producer request, with its owned names replaced.
        let bytes=hex("131500002c000000170e00000344000000000000210e00000000000001000000010000000100000000000000");
        memory[..bytes.len()].copy_from_slice(&bytes);
        memory[8..12].copy_from_slice(&thread.to_le_bytes());
        memory[12..16].copy_from_slice(&local.to_le_bytes());
        frame.arguments[2] = (44 << 32) | 0x1513;
        frame.arguments[3] = ((local as u64) << 32) | u64::from(thread);
        frame.arguments[4] = 3617 << 32;
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!(
            (word(&memory, 4), word(&memory, 20), word(&memory, 32)),
            (36, 3717, 46)
        );
        memory[..bytes.len()].copy_from_slice(&bytes);
        memory[8..12].copy_from_slice(&thread.to_le_bytes());
        memory[12..16].copy_from_slice(&local.to_le_bytes());
        memory[36..40].copy_from_slice(&2u32.to_le_bytes());
        assert_eq!(message2(&process, &frame), None);
    }

    #[test]
    fn thread_create_copyout_failure_rolls_back_the_unpublished_object() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write_failure);
        assert!(process.ports.acquire_send(0x103));
        let local = process.ports.construct(0x1000).unwrap();
        let mut create = request(&mut memory, local, 8);
        memory[4..8].copy_from_slice(&24u32.to_le_bytes());
        memory[8..12].copy_from_slice(&0x103u32.to_le_bytes());
        memory[20..24].copy_from_slice(&3411u32.to_le_bytes());
        create.arguments[2] = (24 << 32) | 0x1513;
        create.arguments[3] = ((local as u64) << 32) | 0x103;
        create.arguments[4] = 3411 << 32;
        assert_eq!(message2(&process, &create), Some(0x10004008));
        assert_eq!(process.thread_objects.count(), 0);
    }

    fn thread_running_request(
        memory: &mut [u8; 4096],
        local: u32,
        pc: u64,
        sp: u64,
        flags: u32,
    ) -> TrapFrame {
        memory.fill(0);
        for (index, value) in [0x1513, 312, 0x103, local, 0, 3412].into_iter().enumerate() {
            memory[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        memory[24..32].copy_from_slice(&NDR);
        memory[32..36].copy_from_slice(&6u32.to_le_bytes());
        memory[36..40].copy_from_slice(&68u32.to_le_bytes());
        memory[288..296].copy_from_slice(&sp.to_le_bytes());
        memory[296..304].copy_from_slice(&pc.to_le_bytes());
        memory[308..312].copy_from_slice(&flags.to_le_bytes());
        TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (312 << 32) | 0x1513,
                ((local as u64) << 32) | 0x103,
                3412 << 32,
                (local as u64) << 32,
                512,
                0,
            ],
            ..Default::default()
        }
    }

    unsafe extern "C" fn accept_dynamic_state(
        _context: *const c_void,
        pc: u64,
        sp: u64,
        flags: u32,
    ) -> u32 {
        if pc == 0x1000 && sp == 0x8000 && flags == 1 {
            0
        } else {
            22
        }
    }

    #[test]
    fn thread_create_running_queues_attaches_and_finishes_a_real_start_record() {
        assert_eq!(
            std::mem::size_of::<crate::darwin::DynamicThreadState>(),
            272
        );
        assert_eq!(
            std::mem::size_of::<crate::darwin::DynamicThreadStart>(),
            288
        );
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 4096];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read_send_memory);
        process.copy_out = Some(write_send_memory);
        process.validate_dynamic_thread = Some(accept_dynamic_state);
        assert!(process.ports.acquire_send(0x103));
        let local = process.ports.construct(0x1000).unwrap();
        let frame = thread_running_request(&mut memory, local, 0x1000, 0x8000, 1);
        assert_eq!(message2(&process, &frame), Some(0));
        let thread = word(&memory, 28);
        assert!(process.thread_objects.contains(thread));
        let mut start = crate::darwin::DynamicThreadStart::default();
        assert!(unsafe {
            crate::darwin::threads::hm_process_pop_dynamic_thread(&process, 0, &mut start)
        });
        assert_eq!(start.port, thread);
        assert_eq!(start.state.pc, 0x1000);
        assert_eq!(start.state.sp, 0x8000);
        assert!(!unsafe {
            crate::darwin::threads::hm_process_pop_dynamic_thread(&process, 0, &mut start)
        });
        assert_eq!(process.thread_objects.terminate(&process, thread), 46);
        assert_eq!(
            unsafe {
                crate::darwin::threads::hm_process_attach_dynamic_thread(&process, 0, 0x5000)
            },
            thread
        );
        unsafe { crate::darwin::threads::hm_process_finish_dynamic_thread(&process, 0) };
        assert!(!process.thread_objects.is_live(thread));
        assert!(process.ports.has_send(thread)); // caller right; self ref was dropped
        assert_eq!(process.ports.deallocate(thread), 0);
    }

    #[test]
    fn thread_create_running_requires_validation_and_rolls_back_copyout_failure() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 4096];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read_send_memory);
        process.copy_out = Some(write_send_memory);
        assert!(process.ports.acquire_send(0x103));
        let local = process.ports.construct(0x1000).unwrap();
        let frame = thread_running_request(&mut memory, local, 0x1000, 0x8000, 1);
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!(word(&memory, 32), 46);
        assert_eq!(process.thread_objects.count(), 0);
        process.validate_dynamic_thread = Some(accept_dynamic_state);
        process.copy_out = Some(write_failure);
        let frame = thread_running_request(&mut memory, local, 0x1000, 0x8000, 1);
        assert_eq!(message2(&process, &frame), Some(0x10004008));
        assert_eq!(process.thread_objects.count(), 0);
    }

    #[test]
    fn task_bootstrap_query_rejects_malformed_or_unimplemented_special_ports() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        assert!(process.ports.acquire_send(0x103));
        let local = process.ports.construct(0x1000).unwrap();
        let mut frame = bootstrap_request(&mut memory, local);
        frame.arguments[6] = 39;
        let before = memory;
        assert_eq!(message2(&process, &frame), Some(0x10004004));
        assert_eq!(memory, before);
        frame = bootstrap_request(&mut memory, local);
        memory[28] = 2; // Only the native little-endian NDR is accepted.
        assert_eq!(message2(&process, &frame), None);
        frame = bootstrap_request(&mut memory, local);
        memory[0..4].copy_from_slice(&0x8000_1513u32.to_le_bytes());
        frame.arguments[2] |= 0x8000_0000;
        assert_eq!(message2(&process, &frame), None);
        frame = bootstrap_request(&mut memory, local);
        memory[32..36].copy_from_slice(&99u32.to_le_bytes());
        assert_eq!(message2(&process, &frame), None);
        // TASK_KERNEL_PORT (1) returns a send right to the self-task port (0x103).
        frame = bootstrap_request(&mut memory, local);
        memory[32..36].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!(word(&memory, 28), 0x103);
    }

    #[test]
    fn restartable_range_rpc_registers_regions_and_replies_with_kernel_errors() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        assert!(process.ports.acquire_send(0x103));
        let local = process.ports.construct(0x1000).unwrap();
        let mut frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (52 << 32) | 0x1513,
                ((local as u64) << 32) | 0x103,
                8000 << 32,
                (local as u64) << 32,
                44,
                0,
            ],
            ..Default::default()
        };
        fn encode(memory: &mut [u8; 128], local: u32, count: u32) {
            memory.fill(0);
            for (i, value) in [0x1513, 52, 0x103, local, 0, 8000, 0, 1, count]
                .into_iter()
                .enumerate()
            {
                memory[i * 4..i * 4 + 4].copy_from_slice(&value.to_le_bytes());
            }
            memory[36..44].copy_from_slice(&0x1000u64.to_le_bytes());
            memory[44..52].copy_from_slice(&((8u64 << 16) | 8).to_le_bytes());
        }
        encode(&mut memory, local, 2);
        assert_eq!(message2(&process, &frame), None); // Count doesn't fit message.
        assert_eq!(process.restartable.resume_pc(0x1004), 0x1004);
        encode(&mut memory, local, 1);
        frame.arguments[6] = 32;
        assert_eq!(message2(&process, &frame), Some(0x10004004));
        assert_eq!(process.restartable.resume_pc(0x1004), 0x1004);
        frame.arguments[6] = 44;
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!(
            (word(&memory, 4), word(&memory, 20), word(&memory, 32)),
            (36, 8100, 0)
        );
        assert_eq!(process.restartable.resume_pc(0x1004), 0x1008);
        encode(&mut memory, local, 1);
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!(word(&memory, 32), 46);
        encode(&mut memory, local, 1);
        memory[4..8].copy_from_slice(&24u32.to_le_bytes());
        memory[20..24].copy_from_slice(&8001u32.to_le_bytes());
        frame.arguments[2] = (24 << 32) | 0x1513;
        frame.arguments[4] = 8001 << 32;
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!((word(&memory, 20), word(&memory, 32)), (8101, 0));
    }
    unsafe extern "C" fn test_clock(_: *const c_void, _: u32, value: *mut u64) -> u32 {
        *value = 3_000_000_017;
        0
    }

    #[test]
    fn host_clock_service_and_clock_time_round_trip_as_mach_messages() {
        let mut process = Process::new(1, 0, 2);
        process.clock = Some(test_clock);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        assert!(process.ports.acquire_send(0x303));
        let reply_port = process.ports.construct(0x1000).unwrap();
        memory.fill(0);
        for (i, value) in [0x1513, 36, 0x303, reply_port, 0, 206, 0, 1, 0]
            .into_iter()
            .enumerate()
        {
            memory[i * 4..i * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        let mut frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (36 << 32) | 0x1513,
                ((reply_port as u64) << 32) | 0x303,
                206 << 32,
                (reply_port as u64) << 32,
                64,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!((word(&memory, 4), word(&memory, 20)), (40, 306));
        assert_eq!(word(&memory, 0), 0x8000_1200);
        assert_eq!(word(&memory, 24), 1);
        assert_eq!(word(&memory, 36), 17 << 16);
        let service = word(&memory, 28);
        assert!(process.ports.has_send(service));

        let clock_reply = process.ports.construct(0x1000).unwrap();
        memory.fill(0);
        for (i, value) in [0x1513, 24, service, clock_reply, 0, 1000]
            .into_iter()
            .enumerate()
        {
            memory[i * 4..i * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (24 << 32) | 0x1513,
                ((clock_reply as u64) << 32) | service as u64,
                1000 << 32,
                (clock_reply as u64) << 32,
                64,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!((word(&memory, 4), word(&memory, 20)), (44, 1100));
        assert_eq!(word(&memory, 32), 0);
        assert_eq!((word(&memory, 36), word(&memory, 40)), (3, 17));
    }

    #[test]
    fn task_semaphore_create_returns_a_complex_port_reply() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        assert!(process.ports.acquire_send(0x103));
        assert_eq!(process.ports.deallocate(0x103), 0);
        assert!(!process.ports.has_send(0x103));
        let local = process.ports.construct(0x1000).unwrap();
        for (i, value) in [0x1513, 40, 0x103, local, 0, 3418, 0, 1, 0, 0]
            .into_iter()
            .enumerate()
        {
            memory[i * 4..i * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        let frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (40 << 32) | 0x1513,
                ((local as u64) << 32) | 0x103,
                3418 << 32,
                (local as u64) << 32,
                64,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!((word(&memory, 4), word(&memory, 20)), (40, 3518));
        assert_eq!(word(&memory, 0), 0x8000_1200);
        assert_eq!(word(&memory, 24), 1);
        assert_eq!(word(&memory, 36), 17 << 16);
        let first = word(&memory, 28);
        assert!(process.ports.has_send(first));
        for (i, value) in [0x1513, 40, 0x103, local, 0, 3418, 0, 1, 0, 1]
            .into_iter()
            .enumerate()
        {
            memory[i * 4..i * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        assert_eq!(message2(&process, &frame), Some(0));
        let second = word(&memory, 28);
        assert_ne!(first, second);
        let mut wait = TrapFrame {
            number: -36,
            arguments: [u64::from(second), 0, 0, 0, 0, 0, 0, 0],
            ..Default::default()
        };
        assert!(process.dispatch(&mut wait));
        assert_eq!(wait.result[0], 0); // Initial count from the actual MIG request.
        wait.arguments[0] = u64::from(first);
        assert!(!process.dispatch(&mut wait)); // First semaphore was not signaled.
    }

    unsafe extern "C" fn vm_map(
        _: *const c_void,
        address: *mut u64,
        size: u64,
        mask: u64,
        flags: u32,
        protection: u32,
    ) -> u32 {
        if size != 0x41c000 || mask != 0 || flags != 0x0100_0001 || protection != 0 {
            return 4;
        }
        *address = 0x7000_0000;
        0
    }

    #[test]
    fn kernelrpc_mach_vm_map_returns_the_allocated_address() {
        let mut process = Process::new(1, 0, 2);
        process.vm_map = Some(vm_map);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        assert!(process.ports.acquire_send(0x103));
        let local = process.ports.construct(0x1000).unwrap();
        memory.fill(0);
        for (i, value) in [0x8000_1513, 100, 0x103, local, 0, 4811]
            .into_iter()
            .enumerate()
        {
            memory[i * 4..i * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        memory[24..28].copy_from_slice(&1u32.to_le_bytes());
        memory[28..32].copy_from_slice(&0u32.to_le_bytes());
        memory[32..36].copy_from_slice(&(19u32 << 16).to_le_bytes());
        memory[40..48].copy_from_slice(&NDR);
        memory[56..64].copy_from_slice(&0x41c000u64.to_le_bytes());
        memory[72..76].copy_from_slice(&0x0100_0001u32.to_le_bytes());
        let frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (100 << 32) | 0x8000_1513,
                ((local as u64) << 32) | 0x103,
                4811 << 32,
                ((local as u64) << 32) | 1,
                64,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!(word(&memory, 4), 44);
        assert_eq!(word(&memory, 20), 4911);
        assert_eq!(word(&memory, 32), 0);
        assert_eq!(quad(&memory, 36), 0x7000_0000);
    }

    unsafe extern "C" fn vm_reallocate(
        _: *const c_void,
        source: u64,
        source_size: u64,
        destination: *mut u64,
        destination_size: u64,
        mask: u64,
        options: u32,
        flags: u32,
    ) -> u32 {
        if source != 0x5f15c00000
            || source_size != 0x208000
            || *destination != source
            || destination_size != 0x20c000
            || mask != 0x3fffff
            || options != 0
            || flags != 0x03000001
        {
            return 4;
        }
        *destination = 0x71000000;
        0
    }

    #[test]
    fn mach_vm_reallocate_decodes_the_4829_fields_and_returns_the_new_address() {
        let mut process = Process::new(1, 0, 2);
        process.vm_reallocate = Some(vm_reallocate);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        assert!(process.ports.acquire_send(0x103));
        let local = process.ports.construct(0x1000).unwrap();
        let mut request = [0u8; 80];
        for (i, value) in [0x1513, 80, 0x103, local, 0, 4829].into_iter().enumerate() {
            request[i * 4..i * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        request[24..32].copy_from_slice(&NDR);
        request[32..40].copy_from_slice(&0x5f15c00000u64.to_le_bytes());
        request[40..48].copy_from_slice(&0x208000u64.to_le_bytes());
        request[48..56].copy_from_slice(&0x5f15c00000u64.to_le_bytes());
        request[56..64].copy_from_slice(&0x20c000u64.to_le_bytes());
        request[64..72].copy_from_slice(&0x3fffffu64.to_le_bytes());
        request[76..80].copy_from_slice(&0x03000001u32.to_le_bytes());
        let mut frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (80 << 32) | 0x1513,
                ((local as u64) << 32) | 0x103,
                4829 << 32,
                ((local as u64) << 32) | 1,
                64,
                0,
            ],
            ..Default::default()
        };
        memory[..80].copy_from_slice(&request);
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!(&memory[24..32], &NDR);
        assert_eq!(
            (word(&memory, 4), word(&memory, 20), word(&memory, 32)),
            (44, 4929, 0)
        );
        assert_eq!(quad(&memory, 36), 0x71000000);

        memory[..80].copy_from_slice(&request);
        memory[72..76].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!((word(&memory, 4), word(&memory, 32)), (36, 4));

        memory[..80].copy_from_slice(&request);
        memory[..4].copy_from_slice(&0x80001513u32.to_le_bytes());
        frame.arguments[2] = (80 << 32) | 0x80001513;
        assert_eq!(message2(&process, &frame), None);
    }

    unsafe extern "C" fn signed_aot_remap(
        _: *const c_void,
        address: *mut u64,
        size: u64,
        mask: u64,
        flags: u32,
        source: u64,
        copy: u32,
        current: *mut u32,
        maximum: *mut u32,
        inheritance: u32,
    ) -> u32 {
        if *address != 0x70004000
            || size != 0xc000
            || mask != 0
            || flags != 0x4000
            || source != 0x78000000
            || copy != 1
            || inheritance != 0
        {
            return 4;
        }
        *current = 5;
        *maximum = 5;
        0
    }

    #[test]
    fn mach_vm_remap_validates_task_descriptor_and_returns_address_and_protections() {
        fn put(bytes: &mut [u8], at: usize, value: u32) {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        let mut process = Process::new(1, 0, 2);
        process.vm_remap = Some(signed_aot_remap);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        assert!(process.ports.acquire_send(0x103));
        let local = process.ports.construct(0x1000).unwrap();
        let mut request = [0u8; 92];
        for (i, value) in [0x80001513, 92, 0x103, local, 0, 4813]
            .into_iter()
            .enumerate()
        {
            put(&mut request, i * 4, value);
        }
        put(&mut request, 24, 1);
        put(&mut request, 28, 0x103);
        put(&mut request, 36, 19 << 16);
        request[40..48].copy_from_slice(&NDR);
        request[48..56].copy_from_slice(&0x70004000u64.to_le_bytes());
        request[56..64].copy_from_slice(&0xc000u64.to_le_bytes());
        put(&mut request, 72, 0x4000);
        request[76..84].copy_from_slice(&0x78000000u64.to_le_bytes());
        put(&mut request, 84, 1);
        let frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x200000003,
                (92 << 32) | 0x80001513,
                ((local as u64) << 32) | 0x103,
                4813 << 32,
                ((local as u64) << 32) | 1,
                60,
                0,
            ],
            ..Default::default()
        };
        memory[..92].copy_from_slice(&request);
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!(
            (word(&memory, 4), word(&memory, 20), word(&memory, 32)),
            (52, 4913, 0)
        );
        assert_eq!(
            (quad(&memory, 36), word(&memory, 44), word(&memory, 48)),
            (0x70004000, 5, 5)
        );
        memory[..92].copy_from_slice(&request);
        put(&mut memory, 28, 0x303);
        assert_eq!(message2(&process, &frame), None);
        memory[..92].copy_from_slice(&request);
        put(&mut memory, 84, 0);
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!((word(&memory, 4), word(&memory, 32)), (36, 4));
    }

    #[test]
    fn optional_deferred_reclamation_failure_is_delivered() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        assert!(process.ports.acquire_send(0x103));
        let local = process.ports.construct(0x1000).unwrap();
        let request_size = 40u64;
        for (i, value) in [0x1513, 40, 0x103, local, 0, 90].into_iter().enumerate() {
            memory[i * 4..i * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        let frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                (request_size << 32) | 0x1513,
                ((local as u64) << 32) | 0x103,
                90 << 32,
                (local as u64) << 32,
                64,
                0,
            ],
            ..Default::default()
        };
        assert_eq!(message2(&process, &frame), Some(46));
    }

    #[test]
    fn malformed_requests_short_buffers_and_unsupported_queries_do_not_succeed() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 128];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        process.ports.acquire_send(0x303);
        let local = process.ports.construct(0x1000).unwrap();
        let mut frame = request(&mut memory, local, 8);
        frame.arguments[6] = 32;
        assert_eq!(message2(&process, &frame), Some(0x10004004));
        frame.arguments[6] = 128;
        frame.arguments[0] = 120;
        assert_eq!(message2(&process, &frame), Some(0x10000002));
        frame.arguments[0] = 0;
        memory[20..24].copy_from_slice(&201u32.to_le_bytes());
        assert_eq!(message2(&process, &frame), Some(0x10000010));
        frame = request(&mut memory, local, 7);
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!(word(&memory, 4), 36);
        assert_eq!(word(&memory, 32), 5);
        frame = request(&mut memory, local, 8);
        memory[32..36].copy_from_slice(&99u32.to_le_bytes());
        assert_eq!(message2(&process, &frame), None);
        // HOST_BASIC_INFO (flavor 1, 12 natural_t words = 48 bytes payload -> 88-byte MIG reply)
        frame = request(&mut memory, local, 12);
        memory[32..36].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(message2(&process, &frame), Some(0));
        assert_eq!(word(&memory, 4), 88);
        assert_eq!(word(&memory, 32), 0);
        assert_eq!(word(&memory, 36), 12);
    }

    #[test]
    fn task_exception_ports_get_set_and_swap_return_valid_mig_replies() {
        unsafe extern "C" fn read_1k(
            context: *const c_void,
            address: u64,
            out: *mut u8,
            size: usize,
        ) -> u32 {
            let memory = &*(context as *const [u8; 1024]);
            let Some(end) = (address as usize).checked_add(size) else {
                return 14;
            };
            let Some(bytes) = memory.get(address as usize..end) else {
                return 14;
            };
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, size);
            0
        }
        unsafe extern "C" fn write_1k(
            context: *const c_void,
            address: u64,
            data: *const u8,
            size: usize,
        ) -> u32 {
            let memory = &mut *(context as *mut [u8; 1024]);
            let Some(end) = (address as usize).checked_add(size) else {
                return 14;
            };
            let Some(bytes) = memory.get_mut(address as usize..end) else {
                return 14;
            };
            std::ptr::copy_nonoverlapping(data, bytes.as_mut_ptr(), size);
            0
        }
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 1024];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read_1k);
        process.copy_out = Some(write_1k);
        process.ports.acquire_send(0x103);
        let local = process.ports.construct(0x1000).unwrap();

        // 1. task_get_exception_ports (id=3414, 36B simple request, 424B complex empty reply)
        memory.fill(0);
        for (offset, value) in [
            (0usize, 0x1513u32),
            (4, 36),
            (8, 0x103),
            (12, local),
            (20, 3414),
            (28, 1), // NDR
            (32, 0x3fe), // EXC_MASK_ALL
        ] {
            memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        let get_frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                0x1513 | (36u64 << 32),
                0x103 | (u64::from(local) << 32),
                3414u64 << 32,
                u64::from(local) << 32,
                816,
                0,
            ],
            result: [0; 2],
            nzcv: 0,
        };
        assert_eq!(message2(&process, &get_frame), Some(0));
        assert_ne!(word(&memory, 0) & 0x8000_0000, 0); // MACH_MSGH_BITS_COMPLEX
        assert_eq!(word(&memory, 4), 424);
        assert_eq!(word(&memory, 20), 3514);
        assert_eq!(word(&memory, 24), 32); // msgh_descriptor_count
        assert_eq!(word(&memory, 416), 1); // NDR
        assert_eq!(word(&memory, 420), 0); // masksCnt == 0

        // 2. task_set_exception_ports (id=3413, 60B complex request, 36B KERN_SUCCESS reply)
        memory.fill(0);
        for (offset, value) in [
            (0usize, 0x8000_1513u32),
            (4, 60),
            (8, 0x103),
            (12, local),
            (20, 3413),
            (24, 1), // msgh_descriptor_count
            (44, 1), // NDR at offset 40
            (48, 0x3fe),
        ] {
            memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        let set_frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                0x8000_1513 | (60u64 << 32),
                0x103 | (u64::from(local) << 32),
                3413u64 << 32,
                u64::from(local) << 32,
                64,
                0,
            ],
            result: [0; 2],
            nzcv: 0,
        };
        assert_eq!(message2(&process, &set_frame), Some(0));
        assert_eq!(word(&memory, 4), 36);
        assert_eq!(word(&memory, 20), 3513);
        assert_eq!(word(&memory, 32), 0); // KERN_SUCCESS

        // 3. task_swap_exception_ports (id=3415, 60B complex request, 424B complex empty reply)
        memory.fill(0);
        for (offset, value) in [
            (0usize, 0x8000_1513u32),
            (4, 60),
            (8, 0x103),
            (12, local),
            (20, 3415),
            (24, 1),
            (44, 1),
            (48, 0x3fe),
        ] {
            memory[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        let swap_frame = TrapFrame {
            number: -47,
            arguments: [
                0,
                0x2_0000_0003,
                0x8000_1513 | (60u64 << 32),
                0x103 | (u64::from(local) << 32),
                3415u64 << 32,
                u64::from(local) << 32,
                816,
                0,
            ],
            result: [0; 2],
            nzcv: 0,
        };
        assert_eq!(message2(&process, &swap_frame), Some(0));
        assert_ne!(word(&memory, 0) & 0x8000_0000, 0);
        assert_eq!(word(&memory, 4), 424);
        assert_eq!(word(&memory, 20), 3515);
        assert_eq!(word(&memory, 24), 32);
        assert_eq!(word(&memory, 420), 0);
    }
}
