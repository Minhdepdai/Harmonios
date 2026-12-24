//! Bounded Mach port fast paths. ABI and error conventions follow XNU
//! osfmk/ipc/mach_kernelrpc.c, mach_port.c and bsd/libkern/copyio.h.
//! Transfers between different names and EXC_GUARD delivery remain explicit
//! unsupported boundaries; successful calls update actual process-owned rights.
use super::abi::{IdentityPort, KernReturn, MachPortRight, Syscall};
use super::{xpc, Process, TrapFrame};
use crate::mig::ids::{MachPortFlavor, NotifyRoutine};
use crate::mig::PortDisposition;
use std::mem::size_of;

const MACH_PORT_NULL: u32 = 0;
const MACH_PORT_DEAD: u32 = u32::MAX;
const NO_PORT_OPTIONS: u32 = 0;
#[cfg(test)]
const MACH_PORT_TYPE_SEND: u32 = 1 << 16;
#[cfg(test)]
const MACH_PORT_TYPE_RECEIVE: u32 = 1 << 17;
#[cfg(test)]
const MACH_PORT_TYPE_PORT_SET: u32 = 1 << 19;
#[cfg(test)]
const MACH_PORT_TYPE_DEAD_NAME: u32 = 1 << 20;

fn copy_word(process: &Process, address: u64, value: u32) -> u32 {
    let Some(write) = process.copy_out else {
        return KernReturn::MemoryError.code();
    };
    if unsafe {
        write(
            process.host_context,
            address,
            value.to_le_bytes().as_ptr(),
            size_of::<u32>(),
        )
    } == 0
    {
        KernReturn::Success.code()
    } else {
        // mach_copyout reports KERN_MEMORY_ERROR rather than BSD EFAULT.
        KernReturn::MemoryError.code()
    }
}

pub(super) fn dispatch(process: &Process, frame: &TrapFrame) -> Option<u32> {
    let trap = i32::try_from(frame.number).ok().and_then(Syscall::from_raw)?;

    match trap {
        Syscall::MachPortModRefs => {
            if frame.arguments[0] != IdentityPort::Task.as_u64() {
                return None;
            }
            let name = frame.arguments[1] as u32;
            let raw_right = frame.arguments[2] as u32;
            let delta = frame.arguments[3] as i32;
            let Some(right) = MachPortRight::from_raw(raw_right) else {
                return Some(KernReturn::InvalidValue.code());
            };
            if name == MACH_PORT_NULL || name == MACH_PORT_DEAD {
                return Some(
                    if matches!(right, MachPortRight::Send | MachPortRight::SendOnce) {
                        KernReturn::Success.code()
                    } else {
                        KernReturn::InvalidName.code()
                    },
                );
            }
            if matches!(
                name,
                x if x == IdentityPort::Task.raw()
                    || x == IdentityPort::Thread.raw()
                    || x == IdentityPort::Host.raw()
            ) && right == MachPortRight::Send
                && delta < 0
            {
                let _ = process.ports.modify_send_refs(name, delta);
                if !process.ports.has_send(name) {
                    let _ = process.ports.acquire_send(name);
                }
                return Some(KernReturn::Success.code());
            }
            return Some(match right {
                MachPortRight::Send => {
                    let res = process.ports.modify_send_refs(name, delta);
                    if res == KernReturn::InvalidRight.code() {
                        let dead_res = process.ports.modify_dead_name_refs(name, delta);
                        if dead_res == KernReturn::Success.code() {
                            return Some(KernReturn::Success.code());
                        }
                    }
                    process.finish_send_release(name, res);
                    process.iokit.reap(process);
                    res
                }
                MachPortRight::Receive => {
                    if delta < 0 {
                        if !process.ports.has_receive(name) {
                            KernReturn::InvalidRight.code()
                        } else {
                            let keep_send = process.ports.has_send(name);
                            let rescued = process
                                .mach_hub
                                .notify_receive_port_destroyed(process.pid, name, keep_send);
                            let r = if rescued {
                                process.ports.destruct_relaxed_with_rescue(name, 0, true)
                            } else {
                                process.ports.destruct_relaxed_with_rescue(name, 0, false)
                            };
                            process.xpc.notify();
                            r
                        }
                    } else if delta == 0 && process.ports.has_receive(name) {
                        KernReturn::Success.code()
                    } else {
                        KernReturn::InvalidRight.code()
                    }
                }
                MachPortRight::SendOnce => {
                    if delta < 0 {
                        for _ in 0..delta.saturating_neg() {
                            let _ = xpc::drop_send_once(process, name);
                        }
                    }
                    KernReturn::Success.code()
                }
                MachPortRight::PortSet => process.ports.modify_port_set_refs(name, delta),
                MachPortRight::DeadName => process.ports.modify_dead_name_refs(name, delta),
                MachPortRight::LabelH => KernReturn::InvalidValue.code(),
            });
        }
        Syscall::MkTimerCreate => {
            return Some(process.ports.construct_timer().unwrap_or(MACH_PORT_NULL));
        }
        Syscall::SwtchPri | Syscall::Swtch => {
            std::thread::yield_now();
            return Some(KernReturn::Success.code());
        }
        Syscall::ThreadSwitch => {
            // Darwin `thread_switch(new_thread, option, option_time_ms)`:
            // Only back off a thread that calls `thread_switch` > 64 times within 5ms
            // (e.g. `keybagd`'s 400k/s spin loop). Reset the burst counter whenever
            // > 5ms elapses between calls so `backboardd` and `SpringBoard` never
            // incur a 500us timer-slack stall on ordinary lock contention.
            let option = frame.arguments[1] as u32;
            let option_time_ms = frame.arguments[2] as u32;
            thread_local! {
                static SPIN_STATE: std::cell::Cell<(u64, u32)> = const { std::cell::Cell::new((0, 0)) };
            }
            let now_ms = {
                static TS_EPOCH: std::sync::OnceLock<std::time::Instant> =
                    std::sync::OnceLock::new();
                TS_EPOCH
                    .get_or_init(std::time::Instant::now)
                    .elapsed()
                    .as_millis() as u64
            };
            let burst = SPIN_STATE.with(|s| {
                let (prev_ms, cnt) = s.get();
                let next_cnt = if now_ms.saturating_sub(prev_ms) > 5 {
                    1
                } else {
                    cnt.saturating_add(1)
                };
                s.set((now_ms, next_cnt));
                next_cnt
            });
            if option != 0 && option_time_ms > 0 && burst > 64 {
                if burst == 513 || (burst > 513 && burst % 2048 == 0) {
                    crate::darwin::xpc::console_line(
                        process,
                        format_args!(
                            "SimThreadSwitchSpin: pid={} target={:#x} opt={} ms={} burst={}",
                            process.pid, frame.arguments[0], option, option_time_ms, burst
                        ),
                    );
                }
                let sleep_us = if burst > 512 { 2000 } else { 500 };
                if let (Some(leave), Some(enter)) = (process.wait_leave, process.wait_enter) {
                    unsafe { leave() };
                    std::thread::sleep(std::time::Duration::from_micros(sleep_us));
                    unsafe { enter() };
                } else {
                    std::thread::sleep(std::time::Duration::from_micros(sleep_us));
                }
            } else {
                std::thread::yield_now();
            }
            return Some(KernReturn::Success.code());
        }
        Syscall::MkTimerDestroy => {
            return Some(process.ports.destroy(frame.arguments[0] as u32));
        }
        Syscall::MkTimerArm => {
            process
                .timer_arms
                .fetch_add(1, std::sync::atomic::Ordering::Release);
            let deadline_ns = super::mach_ticks_to_ns(frame.arguments[1]);
            let result = process
                .ports
                .arm_timer(frame.arguments[0] as u32, deadline_ns);
            if result == KernReturn::Success.code() {
                process.xpc.notify();
            }
            return Some(result);
        }
        Syscall::MkTimerArmLeeway => {
            // mk_timer_arm_leeway(name, flags, expire_time, leeway): flags and
            // leeway do not move the absolute deadline out of argument two.
            process
                .timer_arms
                .fetch_add(1, std::sync::atomic::Ordering::Release);
            let deadline_ns = super::mach_ticks_to_ns(frame.arguments[2]);
            let result = process
                .ports
                .arm_timer(frame.arguments[0] as u32, deadline_ns);
            if result == KernReturn::Success.code() {
                process.xpc.notify();
            }
            return Some(result);
        }
        Syscall::MkTimerCancel => {
            process
                .timer_cancels_by_guest
                .fetch_add(1, std::sync::atomic::Ordering::Release);
            let result = match process.ports.cancel_timer(frame.arguments[0] as u32) {
                Ok(_deadline) if frame.arguments[1] == 0 => KernReturn::Success.code(),
                Ok(deadline_ns) => match process.copy_out {
                    Some(write) => unsafe {
                        let deadline_ticks = super::ns_to_mach_ticks(deadline_ns);
                        write(
                            process.host_context,
                            frame.arguments[1],
                            deadline_ticks.to_le_bytes().as_ptr(),
                            size_of::<u64>(),
                        )
                    },
                    None => KernReturn::InvalidAddress.code(),
                },
                Err(error) => error,
            };
            return Some(result);
        }
        _ => {}
    }

    if frame.arguments[0] as u32 != IdentityPort::Task.raw() {
        return None;
    }
    let name = frame.arguments[1] as u32;
    match trap {
        Syscall::MachPortDestruct => {
            let delta = frame.arguments[2] as u32 as i32;
            let _guard = frame.arguments[3];
            if !process.ports.has_receive(name) {
                if let Some(res) = xpc::drop_alias_or_external_send_once(process, name) {
                    return Some(res);
                }
            }
            let mut rescued = false;
            if process.ports.has_receive(name) && delta <= 0 {
                let keep_send = process.ports.remaining_send_after_delta(name, delta) > 0;
                rescued = process
                    .mach_hub
                    .notify_receive_port_destroyed(process.pid, name, keep_send);
            }
            let r = process.ports.destruct_relaxed_with_rescue(name, delta, rescued);
            process.xpc.notify();
            if !process.ports.has_send(name) && !process.ports.has_receive(name) {
                super::iokit_sim::remove_port(process.pid, name);
                process.mach_hub.unbind_deallocated_port(process.pid, name);
            }
            Some(r)
        }
        Syscall::MachPortGetAttributes => {
            let (Some(read), Some(write)) = (process.copy_in, process.copy_out) else {
                return Some(KernReturn::MemoryError.code());
            };
            let mut count = [0u8; 4];
            if unsafe {
                read(
                    process.host_context,
                    frame.arguments[4],
                    count.as_mut_ptr(),
                    4,
                )
            } != 0
            {
                return Some(KernReturn::MemoryError.code());
            }
            let max_words = u32::from_le_bytes(count);
            let Some(flavor) = MachPortFlavor::from_raw(frame.arguments[2] as u32) else {
                return Some(KernReturn::InvalidArgument.code());
            };
            if flavor != MachPortFlavor::Limits {
                if name == MACH_PORT_NULL || name == MACH_PORT_DEAD {
                    return Some(KernReturn::InvalidName.code());
                }
                if let Err(err) = process.ports.port_type(name) {
                    return Some(err);
                }
                return Some(match flavor {
                    MachPortFlavor::ReceiveStatus | MachPortFlavor::InfoExt => {
                        let words = if flavor == MachPortFlavor::InfoExt { 17u32 } else { 10u32 };
                        if max_words < words {
                            return Some(KernReturn::Failure.code());
                        }
                        let qlimit = match process.ports.queue_limit(name) {
                            Ok(v) => v,
                            Err(e) => return Some(e),
                        };
                        let mut out = [0u8; 68];
                        let pset_present = u32::from(process.ports.member_pset_count(name) > 0);
                        let srights = u32::from(process.mach_hub.has_senders(process, name));
                        let (mut pdreq, nsreq) = match process.ports.notification_info(name) {
                            Some((id, _)) if id == NotifyRoutine::PortDestroyed.raw() => (1u32, 0u32),
                            Some((id, _)) if id == NotifyRoutine::NoSenders.raw() => (0u32, 1u32),
                            _ => (0u32, 0u32),
                        };
                        if pdreq == 0 && process.mach_hub.has_port_destroyed_notify(process.pid, name) {
                            pdreq = 1;
                        }
                        out[0..4].copy_from_slice(&pset_present.to_le_bytes());
                        let mscount = process.ports.mscount(name).unwrap_or(0);
                        out[8..12].copy_from_slice(&mscount.to_le_bytes());
                        out[12..16].copy_from_slice(&qlimit.to_le_bytes());
                        out[24..28].copy_from_slice(&srights.to_le_bytes());
                        out[28..32].copy_from_slice(&pdreq.to_le_bytes());
                        out[32..36].copy_from_slice(&nsreq.to_le_bytes());
                        let byte_len = (words as usize) * 4;
                        if copy_word(process, frame.arguments[4], words)
                            != KernReturn::Success.code()
                            || unsafe {
                                write(
                                    process.host_context,
                                    frame.arguments[3],
                                    out.as_ptr(),
                                    byte_len,
                                )
                            } != 0
                        {
                            KernReturn::MemoryError.code()
                        } else {
                            KernReturn::Success.code()
                        }
                    }
                    MachPortFlavor::DnrequestsSize | MachPortFlavor::ServiceThrottled => {
                        if max_words < 1 {
                            KernReturn::Failure.code()
                        } else if copy_word(process, frame.arguments[4], 1)
                            != KernReturn::Success.code()
                            || copy_word(process, frame.arguments[3], 0)
                                != KernReturn::Success.code()
                        {
                            KernReturn::MemoryError.code()
                        } else {
                            KernReturn::Success.code()
                        }
                    }
                    MachPortFlavor::GuardInfo => {
                        if max_words < 2 {
                            KernReturn::Failure.code()
                        } else if !process.ports.has_receive(name) {
                            KernReturn::InvalidRight.code()
                        } else {
                            let g = process.ports.guard(name).unwrap_or(0).to_le_bytes();
                            if copy_word(process, frame.arguments[4], 2)
                                != KernReturn::Success.code()
                                || unsafe {
                                    write(process.host_context, frame.arguments[3], g.as_ptr(), 8)
                                } != 0
                            {
                                KernReturn::MemoryError.code()
                            } else {
                                KernReturn::Success.code()
                            }
                        }
                    }
                    MachPortFlavor::Limits => unreachable!(),
                    MachPortFlavor::Tempowner
                    | MachPortFlavor::ImportanceReceiver
                    | MachPortFlavor::DenapReceiver => KernReturn::InvalidArgument.code(),
                });
            }
            if flavor != MachPortFlavor::Limits {
                return Some(KernReturn::InvalidArgument.code());
            }
            if max_words < 1 {
                return Some(KernReturn::Failure.code());
            }
            if name == MACH_PORT_NULL || name == MACH_PORT_DEAD {
                return Some(copy_word(process, frame.arguments[4], 0));
            }
            let limit = match process.ports.queue_limit(name) {
                Ok(value) => value,
                Err(error) => return Some(error),
            };
            if copy_word(process, frame.arguments[4], 1) != KernReturn::Success.code() {
                return Some(KernReturn::MemoryError.code());
            }
            Some(
                if unsafe {
                    write(
                        process.host_context,
                        frame.arguments[3],
                        limit.to_le_bytes().as_ptr(),
                        4,
                    )
                } == 0
                {
                    KernReturn::Success.code()
                } else {
                    KernReturn::MemoryError.code()
                },
            )
        }
        Syscall::MachPortType => Some(match process.ports.port_type(name) {
            Ok(rights) => copy_word(process, frame.arguments[2], rights),
            Err(error) => error,
        }),
        Syscall::MachPortAllocate => {
            let right = MachPortRight::from_raw(frame.arguments[1] as u32)?;
            let allocated = match right {
                MachPortRight::Receive => process.ports.construct(NO_PORT_OPTIONS),
                MachPortRight::PortSet => process
                    .ports
                    .allocate_port_set()
                    .ok_or(KernReturn::ResourceShortage.code()),
                MachPortRight::DeadName => process
                    .ports
                    .allocate_dead_name()
                    .ok_or(KernReturn::ResourceShortage.code()),
                _ => return None,
            };
            let name = match allocated {
                Ok(name) => name,
                Err(error) => return Some(error),
            };
            let error = copy_word(process, frame.arguments[2], name);
            if error != KernReturn::Success.code() {
                process.ports.discard_unpublished(name);
            }
            Some(error)
        }
        Syscall::MachPortInsertMember => {
            let pset = frame.arguments[2] as u32;
            let res = process.ports.insert_member(name, pset);
            if res == 0 && pset != 0 && process.vpm_inbox.has_pending_for(&process.ports, name) {
                process.workqueue.machport_message_arrived(&process.ports, name);
            }
            if res != 0 {
                let mraw = process.ports.debug_slot_raw(name);
                let sraw = process.ports.debug_slot_raw(pset);
                xpc::console_line(
                    process,
                    format_args!(
                        "SimInsertMemberFail: pid={} member=0x{name:x} pset=0x{pset:x} res={res} mraw=0x{mraw:x} sraw=0x{sraw:x}",
                        process.pid
                    ),
                );
                for (tid, op, hname, old, new) in process.ports.slot_history(name) {
                    xpc::console_line(
                        process,
                        format_args!(
                            "SimSlotHist: pid={} slot=0x{:x} tid=0x{tid:x} op={op} name=0x{hname:x} 0x{old:x}->0x{new:x}",
                            process.pid,
                            name >> 8
                        ),
                    );
                }
            }
            Some(res)
        }
        Syscall::MachPortMoveMember => {
            let after = frame.arguments[2] as u32;
            let res = process.ports.move_member(name, after);
            if res == 0
                && after != 0
                && process.vpm_inbox.has_pending_for(&process.ports, name)
            {
                process.workqueue.machport_message_arrived(&process.ports, name);
            }
            Some(res)
        }
        Syscall::MachPortExtractMember => Some(
            process
                .ports
                .extract_member(name, frame.arguments[2] as u32),
        ),
        Syscall::MachPortInsertRight => {
            let disposition = PortDisposition::from_raw(frame.arguments[3] as u32)?;
            if name != frame.arguments[2] as u32 || name == MACH_PORT_DEAD {
                return Some(KernReturn::InvalidArgument.code());
            }
            Some(match disposition {
                PortDisposition::MakeSend => process.ports.insert_send(name, true),
                PortDisposition::CopySend => process.ports.insert_send(name, false),
                PortDisposition::MoveSend => {
                    if process.ports.has_send(name) {
                        KernReturn::Success.code()
                    } else {
                        KernReturn::InvalidRight.code()
                    }
                }
                PortDisposition::MakeSendOnce => process.ports.insert_send_once(name),
                _ => KernReturn::InvalidArgument.code(),
            })
        }
        Syscall::MachPortGuard | Syscall::MachPortUnguard => {
            Some(if trap == Syscall::MachPortGuard {
                let _ = process.ports.remove_guard(name, process.ports.guard(name).unwrap_or(0));
                process
                    .ports
                    .apply_guard(name, frame.arguments[2], frame.arguments[3] as u32 != 0)
            } else {
                let g = process.ports.guard(name).unwrap_or(frame.arguments[2]);
                let _ = process.ports.remove_guard(name, g);
                let _ = process.ports.set_context(name, 0);
                KernReturn::Success.code()
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::darwin::CARRY;
    use std::ffi::c_void;

    #[test]
    fn port_limits_query_uses_owned_receive_right_and_preserves_errors() {
        unsafe extern "C" fn read(ctx: *const c_void, addr: u64, out: *mut u8, len: usize) -> u32 {
            if addr > 128 || len > 128 - addr as usize {
                return 10;
            }
            std::ptr::copy_nonoverlapping((ctx as *const u8).add(addr as usize), out, len);
            0
        }
        unsafe extern "C" fn copy(
            ctx: *const c_void,
            addr: u64,
            data: *const u8,
            len: usize,
        ) -> u32 {
            if addr > 128 || len > 128 - addr as usize {
                return 10;
            }
            std::ptr::copy_nonoverlapping(data, (ctx as *mut u8).add(addr as usize), len);
            0
        }
        let mut memory = [0xa5u8; 128];
        memory[64..68].copy_from_slice(&2u32.to_le_bytes());
        let mut process = Process::new(1, 0, 2);
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(read);
        process.copy_out = Some(copy);
        let name = process.ports.construct(0x10).unwrap();
        let mut trap = trap_frame(
            Syscall::MachPortGetAttributes,
            [0x103, name.into(), 1, 32, 64, 0, 0, 0],
        );
        assert!(process.dispatch(&mut trap));
        assert_eq!(trap.result[0], 0);
        assert_eq!(u32::from_le_bytes(memory[32..36].try_into().unwrap()), 5);
        assert_eq!(u32::from_le_bytes(memory[64..68].try_into().unwrap()), 1);
        process.ports.set_queue_limit(name, 1024).unwrap();
        assert!(process.dispatch(&mut trap));
        assert_eq!(trap.result[0], 0);
        assert_eq!(u32::from_le_bytes(memory[32..36].try_into().unwrap()), 1024);
        assert_eq!(process.ports.set_queue_limit(name, 1025), Err(18));
        assert!(process.ports.acquire_send(0x103));
        for (port, flavor, count, error) in [
            (name, 1, 0u32, 5),
            (name, 99, 1, 4),
            (0xbeef, 1, 1, 15),
            (0x103, 1, 1, 17),
        ] {
            memory[64..68].copy_from_slice(&count.to_le_bytes());
            let before = memory;
            trap.arguments[1] = port.into();
            trap.arguments[2] = flavor;
            assert!(process.dispatch(&mut trap));
            assert_eq!(trap.result[0], error);
            assert_eq!(memory, before);
        }
        for port in [0u32, u32::MAX] {
            memory[64..68].copy_from_slice(&1u32.to_le_bytes());
            trap.arguments[1] = port.into();
            trap.arguments[2] = 1;
            let before = memory[32..36].to_vec();
            assert!(process.dispatch(&mut trap));
            assert_eq!(trap.result[0], 0);
            assert_eq!(&memory[32..36], before.as_slice());
            assert_eq!(u32::from_le_bytes(memory[64..68].try_into().unwrap()), 0);
        }
        trap.arguments[1] = name.into();
        trap.arguments[2] = 1;
        trap.arguments[4] = 126;
        assert!(process.dispatch(&mut trap));
        assert_eq!(trap.result[0], 10);
    }

    const OUTPUT_ADDRESS: u64 = 32;
    const GUARD_CONTEXT: u64 = 0x1234;
    const OTHER_GUARD_CONTEXT: u64 = 0x9999;
    const TIMER_DEADLINE: u64 = 0x1234;
    const INVALID_ADDRESS: u64 = 999;

    unsafe extern "C" fn write(
        context: *const c_void,
        address: u64,
        data: *const u8,
        size: usize,
    ) -> u32 {
        if address != OUTPUT_ADDRESS || (size != size_of::<u32>() && size != size_of::<u64>()) {
            return KernReturn::MemoryError.code();
        }
        std::ptr::copy_nonoverlapping(data, (context as *mut u8).add(address as usize), size);
        KernReturn::Success.code()
    }

    const SELF_TASK_PORT: u32 = IdentityPort::Task.raw();

    fn trap_frame(number: Syscall, arguments: [u64; 8]) -> TrapFrame {
        TrapFrame {
            number: number as i64,
            arguments,
            ..Default::default()
        }
    }

    fn code(error: KernReturn) -> u64 {
        error.code() as u64
    }

    fn task_arguments(name: u32, address: u64) -> [u64; 8] {
        [SELF_TASK_PORT as u64, name as u64, address, 0, 0, 0, 0, 0]
    }

    #[test]
    fn destruct_trap_changes_receive_rights_without_returning_fake_guard_success() {
        let process = Process::new(1, 0, 2);
        let name = process.ports.construct(0).unwrap();
        let mut frame = trap_frame(
            Syscall::MachPortDestruct,
            [0x103, name.into(), 0, 0, 0, 0, 0, 0],
        );
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 0);
        assert!(!process.ports.has_receive(name));
        let guarded = process.ports.construct(0x10).unwrap();
        process.ports.apply_guard(guarded, 42, true);
        frame.arguments[1] = guarded.into();
        assert!(!process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 46);
        assert!(process.ports.has_receive(guarded));
        frame.arguments[2] = (-1i64) as u64;
        frame.arguments[3] = 42;
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 0);
        assert_eq!(process.ports.port_type(guarded), Err(15));
    }

    #[test]
    fn rights_lifecycle_is_visible_through_traps_and_copyout_is_bounded() {
        let mut memory = [0u8; 40];
        let mut process = Process::new(1, 0, 2);
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_out = Some(write);
        let mut frame = trap_frame(
            Syscall::MachPortAllocate,
            [
                SELF_TASK_PORT as u64,
                MachPortRight::Receive.as_u32() as u64,
                INVALID_ADDRESS,
                0,
                0,
                0,
                0,
                0,
            ],
        );
        frame.nzcv = CARRY;
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], code(KernReturn::MemoryError));
        assert_eq!(frame.nzcv & CARRY, 0);
        frame.arguments[2] = OUTPUT_ADDRESS;
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], code(KernReturn::Success));
        let name = u32::from_le_bytes(
            memory[OUTPUT_ADDRESS as usize..OUTPUT_ADDRESS as usize + 4]
                .try_into()
                .unwrap(),
        );
        assert_eq!(name >> 8, 4); // slot rolled back; generation still advances
        frame = trap_frame(Syscall::MachPortType, task_arguments(name, OUTPUT_ADDRESS));
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], code(KernReturn::Success));
        assert_eq!(
            u32::from_le_bytes(
                memory[OUTPUT_ADDRESS as usize..OUTPUT_ADDRESS as usize + 4]
                    .try_into()
                    .unwrap()
            ),
            MACH_PORT_TYPE_RECEIVE
        );
        frame = trap_frame(
            Syscall::MachPortInsertRight,
            [
                SELF_TASK_PORT as u64,
                name as u64,
                name as u64,
                PortDisposition::CopySend as u64,
                0,
                0,
                0,
                0,
            ],
        );
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], code(KernReturn::InvalidRight));
        frame.arguments[3] = PortDisposition::MakeSend as u64;
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], code(KernReturn::Success));
        frame.arguments[3] = PortDisposition::CopySend as u64;
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], code(KernReturn::Success));
        assert_eq!(
            process.ports.port_type(name),
            Ok(MACH_PORT_TYPE_RECEIVE | MACH_PORT_TYPE_SEND)
        );
        assert_eq!(process.ports.modify_send_refs(name, -2), 0);
        assert_eq!(process.ports.port_type(name), Ok(MACH_PORT_TYPE_RECEIVE));
    }

    #[test]
    fn mach_port_mod_refs_updates_only_checked_send_rights() {
        let process = Process::new(1, 0, 2);
        let name = process.ports.construct_send().unwrap();
        assert!(process.ports.acquire_send(name));
        let mut frame = trap_frame(
            Syscall::MachPortModRefs,
            [
                SELF_TASK_PORT as u64,
                name as u64,
                1,
                (-1i64) as u64,
                0,
                0,
                0,
                0,
            ],
        );
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 0);
        assert!(process.ports.has_send(name));
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 0);
        assert!(!process.ports.has_send(name));
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 15);
        frame.arguments[2] = 2;
        assert!(!process.dispatch(&mut frame));
    }

    #[test]
    fn mach_port_mod_refs_destroys_port_sets_on_negative_one_delta() {
        let process = Process::new(1, 0, 2);
        let member = process.ports.construct(NO_PORT_OPTIONS).unwrap();
        let port_set = process.ports.allocate_port_set().unwrap();
        assert_eq!(process.ports.insert_member(member, port_set), 0);
        let mut frame = trap_frame(
            Syscall::MachPortModRefs,
            [
                SELF_TASK_PORT as u64,
                port_set as u64,
                3,
                (-1i64) as u64,
                0,
                0,
                0,
                0,
            ],
        );
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], code(KernReturn::Success));
        assert_eq!(process.ports.port_type(port_set), Err(15));
        assert!(process.ports.has_receive(member));
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], code(KernReturn::InvalidName));
    }

    #[test]
    fn timer_traps_create_arm_cancel_and_destroy_a_receive_port() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 72];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_out = Some(write);
        let mut frame = trap_frame(Syscall::MkTimerCreate, [0; 8]);
        assert!(process.dispatch(&mut frame));
        let timer = frame.result[0] as u32;
        assert_ne!(timer, MACH_PORT_NULL);
        assert!(process.ports.is_timer(timer));
        assert!(process.ports.has_receive(timer));
        assert!(process.ports.has_send(timer));

        frame = trap_frame(
            Syscall::MkTimerArm,
            [timer as u64, TIMER_DEADLINE, 0, 0, 0, 0, 0, 0],
        );
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], code(KernReturn::Success));
        assert_eq!(
            process.ports.timer_deadline(timer),
            Some(super::super::mach_ticks_to_ns(TIMER_DEADLINE))
        );

        frame = trap_frame(
            Syscall::MkTimerCancel,
            [timer as u64, OUTPUT_ADDRESS, 0, 0, 0, 0, 0, 0],
        );
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], code(KernReturn::Success));
        assert_eq!(
            u64::from_le_bytes(
                memory[OUTPUT_ADDRESS as usize..OUTPUT_ADDRESS as usize + 8]
                    .try_into()
                    .unwrap()
            ),
            super::super::ns_to_mach_ticks(super::super::mach_ticks_to_ns(TIMER_DEADLINE))
        );
        assert_eq!(process.ports.timer_deadline(timer), None);

        frame = trap_frame(Syscall::MkTimerDestroy, [timer as u64, 0, 0, 0, 0, 0, 0, 0]);
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], code(KernReturn::Success));
        assert!(!process.ports.has_receive(timer));
    }

    #[test]
    fn timer_arm_leeway_reads_the_deadline_from_argument_two() {
        let process = Process::new(1, 0, 2);
        let mut frame = trap_frame(Syscall::MkTimerCreate, [0; 8]);
        assert!(process.dispatch(&mut frame));
        let timer = frame.result[0] as u32;
        frame = trap_frame(
            Syscall::MkTimerArmLeeway,
            [timer as u64, 1, TIMER_DEADLINE, 0x1234_5678, 0, 0, 0, 0],
        );
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], code(KernReturn::Success));
        assert_eq!(
            process.ports.timer_deadline(timer),
            Some(super::super::mach_ticks_to_ns(TIMER_DEADLINE))
        );
        assert_ne!(process.ports.timer_deadline(timer), Some(1));
    }

    #[test]
    fn port_sets_allocate_and_track_receive_membership() {
        let mut process = Process::new(1, 0, 2);
        let mut memory = [0u8; 40];
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_out = Some(write);
        let mut frame = trap_frame(
            Syscall::MachPortAllocate,
            [
                SELF_TASK_PORT as u64,
                MachPortRight::PortSet.as_u32() as u64,
                OUTPUT_ADDRESS,
                0,
                0,
                0,
                0,
                0,
            ],
        );
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], code(KernReturn::Success));
        let port_set = u32::from_le_bytes(
            memory[OUTPUT_ADDRESS as usize..OUTPUT_ADDRESS as usize + 4]
                .try_into()
                .unwrap(),
        );
        assert!(process.ports.has_port_set(port_set));
        assert_eq!(
            process.ports.port_type(port_set),
            Ok(MACH_PORT_TYPE_PORT_SET)
        );

        let member = process.ports.construct(NO_PORT_OPTIONS).unwrap();
        frame = trap_frame(
            Syscall::MachPortInsertMember,
            [
                SELF_TASK_PORT as u64,
                member as u64,
                port_set as u64,
                0,
                0,
                0,
                0,
                0,
            ],
        );
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], code(KernReturn::Success));
        assert!(process.ports.port_set_contains(port_set, member));
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], code(KernReturn::AlreadyInSet));
        frame.number = Syscall::MachPortExtractMember as i64;
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], code(KernReturn::Success));
        assert!(!process.ports.port_set_contains(port_set, member));
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], code(KernReturn::NotInSet));
    }

    #[test]
    fn null_dead_stale_names_and_copyout_failures_are_distinct() {
        let process = Process::new(1, 0, 2);
        let name = process.ports.construct(NO_PORT_OPTIONS).unwrap();
        for (name, expected) in [
            (MACH_PORT_NULL, code(KernReturn::InvalidName)),
            (name ^ 1, code(KernReturn::InvalidName)),
            (name, code(KernReturn::MemoryError)),
            (MACH_PORT_DEAD, code(KernReturn::MemoryError)),
        ] {
            let mut frame = trap_frame(Syscall::MachPortType, task_arguments(name, INVALID_ADDRESS));
            assert!(process.dispatch(&mut frame));
            assert_eq!(frame.result[0], expected);
        }
        assert_eq!(
            process.ports.port_type(MACH_PORT_DEAD),
            Ok(MACH_PORT_TYPE_DEAD_NAME)
        );
        let mut frame = trap_frame(Syscall::MachPortType, [0x203, name as u64, 32, 0, 0, 0, 0, 0]);
        assert!(!process.dispatch(&mut frame));
        assert_eq!(frame.result[0], code(KernReturn::NotSupported));
    }

    #[test]
    fn guard_operations_preserve_state_when_exception_delivery_is_needed() {
        let process = Process::new(1, 0, 2);
        let name = process.ports.construct(NO_PORT_OPTIONS).unwrap();
        let mut frame = trap_frame(
            Syscall::MachPortGuard,
            [
                SELF_TASK_PORT as u64,
                name as u64,
                GUARD_CONTEXT,
                1,
                0,
                0,
                0,
                0,
            ],
        );
        assert!(process.dispatch(&mut frame));
        assert_eq!(process.ports.guard(name), Some(GUARD_CONTEXT));
        assert!(!process.dispatch(&mut frame));
        frame.number = Syscall::MachPortUnguard as i64;
        frame.arguments[2] = OTHER_GUARD_CONTEXT;
        assert!(!process.dispatch(&mut frame));
        assert_eq!(process.ports.guard(name), Some(GUARD_CONTEXT));
        frame.arguments[2] = GUARD_CONTEXT;
        assert!(process.dispatch(&mut frame));
        assert_eq!(process.ports.guard(name), None);
        frame.number = Syscall::MachPortGuard as i64;
        frame.arguments[2] = 0; // A zero guard is valid and still guarded.
        assert!(process.dispatch(&mut frame));
        assert_eq!(process.ports.guard(name), Some(0));
        assert!(process.dispatch(&mut frame)); // XNU permits reapplying a zero context
        frame.number = Syscall::MachPortUnguard as i64;
        assert!(process.dispatch(&mut frame));
        assert_eq!(process.ports.guard(name), None);
    }

    #[test]
    fn unmodeled_rights_and_transfers_do_not_mutate_the_space() {
        let process = Process::new(1, 0, 2);
        for right in [0, 2, 4, u32::MAX] {
            let mut frame = trap_frame(
                Syscall::MachPortAllocate,
                [SELF_TASK_PORT as u64, right as u64, 32, 0, 0, 0, 0, 0],
            );
            assert!(!process.dispatch(&mut frame));
        }
        let name = process.ports.construct(NO_PORT_OPTIONS).unwrap();
        assert_eq!(name, 0x403);
        let mut frame = trap_frame(
            Syscall::MachPortInsertRight,
            [
                SELF_TASK_PORT as u64,
                name as u64,
                name as u64 + 256,
                PortDisposition::MakeSend as u64,
                0,
                0,
                0,
                0,
            ],
        );
        assert!(!process.dispatch(&mut frame));
        assert_eq!(process.ports.port_type(name), Ok(MACH_PORT_TYPE_RECEIVE));
    }

    #[test]
    fn mig_insert_make_send_once_mod_refs_and_deallocate_precedence() {
        unsafe extern "C" fn mem_read(
            ctx: *const c_void,
            addr: u64,
            out: *mut u8,
            len: usize,
        ) -> u32 {
            if addr > 4096 || len > 4096 - addr as usize {
                return 10;
            }
            std::ptr::copy_nonoverlapping((ctx as *const u8).add(addr as usize), out, len);
            0
        }
        unsafe extern "C" fn mem_write(
            ctx: *const c_void,
            addr: u64,
            data: *const u8,
            len: usize,
        ) -> u32 {
            if addr > 4096 || len > 4096 - addr as usize {
                return 10;
            }
            std::ptr::copy_nonoverlapping(data, (ctx as *mut u8).add(addr as usize), len);
            0
        }
        let mut memory = [0u8; 4096];
        let mut process = Process::new(1, 0, 2);
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_in = Some(mem_read);
        process.copy_out = Some(mem_write);
        assert!(process.ports.acquire_send(SELF_TASK_PORT));
        let reply = process.ports.construct(0x1000).unwrap();
        let name = process.ports.construct(0x10).unwrap(); // RECEIVE | SEND(1)

        // MIG mach_port_insert_right(MAKE_SEND_ONCE) adds self_send_once_refs.
        let mut req = [0u8; 52];
        req[0..4].copy_from_slice(&0x8000_1513u32.to_le_bytes());
        req[4..8].copy_from_slice(&52u32.to_le_bytes());
        req[8..12].copy_from_slice(&SELF_TASK_PORT.to_le_bytes());
        req[12..16].copy_from_slice(&reply.to_le_bytes());
        req[20..24].copy_from_slice(&3214u32.to_le_bytes()); // InsertRight
        req[24..28].copy_from_slice(&1u32.to_le_bytes());
        req[28..32].copy_from_slice(&name.to_le_bytes());
        req[38] = PortDisposition::MakeSendOnce as u8;
        req[40..48].copy_from_slice(&crate::mig::NDR);
        req[48..52].copy_from_slice(&name.to_le_bytes());
        memory[..52].copy_from_slice(&req);
        let mut frame = trap_frame(
            Syscall::MachMsg2,
            [
                0,
                0x2_0000_0003,
                ((52u64) << 32) | 0x8000_1513,
                (u64::from(reply) << 32) | u64::from(SELF_TASK_PORT),
                3214u64 << 32,
                u64::from(reply) << 32,
                256,
                0,
            ],
        );
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 0);
        assert_eq!(
            process.ports.port_type(name),
            Ok(MACH_PORT_TYPE_RECEIVE | MACH_PORT_TYPE_SEND | (1 << 18))
        );
        assert_eq!(
            process.ports.get_refs(name, MachPortRight::SendOnce),
            Ok(1)
        );

        // First MachPortDeallocate consumes SEND ref (precedence over self SEND_ONCE).
        let mut dealloc = trap_frame(Syscall::MachPortDeallocate, [SELF_TASK_PORT as u64, name as u64, 0, 0, 0, 0, 0, 0]);
        assert!(process.dispatch(&mut dealloc));
        assert_eq!(dealloc.result[0], 0);
        assert!(!process.ports.has_send(name));
        assert_eq!(process.ports.self_send_once_refs(name), 1);

        // Second MachPortDeallocate consumes self SEND_ONCE and enqueues id=71.
        assert!(process.dispatch(&mut dealloc));
        assert_eq!(dealloc.result[0], 0);
        assert_eq!(process.ports.self_send_once_refs(name), 0);
        let mut rx = trap_frame(
            Syscall::MachMsg2,
            [2048, 2, 0, 0, 0, u64::from(name) << 32, 256, 0],
        );
        assert!(process.dispatch(&mut rx));
        assert_eq!(rx.result[0], 0);
        assert_eq!(
            u32::from_le_bytes(memory[2048 + 20..2048 + 24].try_into().unwrap()),
            71
        );

        // Direct MachPortInsertRight(MAKE_SEND_ONCE) + MIG ModRefs(SendOnce, -1) also delivers 71.
        assert_eq!(process.ports.insert_send_once(name), 0);
        let mut mod_req = [0u8; 44];
        mod_req[0..4].copy_from_slice(&0x1513u32.to_le_bytes());
        mod_req[4..8].copy_from_slice(&44u32.to_le_bytes());
        mod_req[8..12].copy_from_slice(&SELF_TASK_PORT.to_le_bytes());
        mod_req[12..16].copy_from_slice(&reply.to_le_bytes());
        mod_req[20..24].copy_from_slice(&3208u32.to_le_bytes()); // ModRefs
        mod_req[24..32].copy_from_slice(&crate::mig::NDR);
        mod_req[32..36].copy_from_slice(&name.to_le_bytes());
        mod_req[36..40].copy_from_slice(&2u32.to_le_bytes()); // MACH_PORT_RIGHT_SEND_ONCE
        mod_req[40..44].copy_from_slice(&(-1i32 as u32).to_le_bytes());
        memory[..44].copy_from_slice(&mod_req);
        let mut mod_frame = trap_frame(
            Syscall::MachMsg2,
            [
                0,
                0x2_0000_0003,
                ((44u64) << 32) | 0x1513,
                (u64::from(reply) << 32) | u64::from(SELF_TASK_PORT),
                3208u64 << 32,
                u64::from(reply) << 32,
                256,
                0,
            ],
        );
        assert!(process.dispatch(&mut mod_frame));
        assert_eq!(mod_frame.result[0], 0);
        assert_eq!(process.ports.self_send_once_refs(name), 0);
        assert!(process.dispatch(&mut rx));
        assert_eq!(rx.result[0], 0);
        assert_eq!(
            u32::from_le_bytes(memory[2048 + 20..2048 + 24].try_into().unwrap()),
            71
        );
    }
}
