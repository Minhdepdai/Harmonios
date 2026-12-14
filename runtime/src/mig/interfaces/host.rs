use crate::darwin::abi::{ClockKind, IdentityPort, KernReturn, MachMsgReturn};
use crate::darwin::vpm_proc;
use crate::darwin::{Process, TrapFrame};
use crate::mig::decoder::PortDisposition;
use crate::mig::encoder::MigEncoder;
use crate::mig::ids::{
    HostInfoFlavor, HostRoutine, HostSpecialPort, HostStatisticsFlavor, MigSubsystemId,
};
use crate::mig::message::{MachMessage, MigReply};
use crate::mig::registry::MigSubsystem;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};

const PRIORITIES: [u32; 8] = [80, 80, 64, 31, 0, 0, 0, 79];
const CPU_TYPE_ARM64: u32 = 0x0100_000c;
const CPU_SUBTYPE_ARM64_ALL: u32 = 0;
const CPU_SUBTYPE_ARM64E: u32 = 2;
const GUEST_PAGE_SIZE: u64 = 16384;
const KERNEL_VERSION: &[u8] =
    b"Darwin Kernel Version 26.0.0: Harmonios ARM64 Compatibility Kernel\0";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct HostExceptionEntry {
    mask: u32,
    port: u32,
    behavior: u32,
    flavor: u32,
}

#[derive(Default)]
struct HostMigState {
    exception_ports: Vec<HostExceptionEntry>,
    atm_diagnostic_flag: u32,
    multiuser_config_flags: u32,
}

fn host_state_map() -> &'static Mutex<HashMap<usize, HostMigState>> {
    static HOST_STATE: OnceLock<Mutex<HashMap<usize, HostMigState>>> = OnceLock::new();
    HOST_STATE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn host_state_key(process: &Process) -> usize {
    if vpm_proc::is_simulator_mode() {
        0
    } else {
        Arc::as_ptr(&process.vpm_inbox) as usize
    }
}

fn with_host_state<R>(process: &Process, f: impl FnOnce(&HostMigState) -> R) -> R {
    let key = host_state_key(process);
    let map = host_state_map().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(state) = map.get(&key) {
        f(state)
    } else {
        let default_state = HostMigState::default();
        f(&default_state)
    }
}

fn with_host_state_mut<R>(process: &Process, f: impl FnOnce(&mut HostMigState) -> R) -> R {
    let key = host_state_key(process);
    let mut map = host_state_map().lock().unwrap_or_else(|e| e.into_inner());
    let entry = map.entry(key).or_default();
    f(entry)
}

fn apply_host_exception_ports(
    entries: &mut Vec<HostExceptionEntry>,
    mask: u32,
    port: u32,
    behavior: u32,
    flavor: u32,
) {
    for entry in entries.iter_mut() {
        entry.mask &= !mask;
    }
    entries.retain(|e| e.mask != 0);
    if port != 0 && mask != 0 {
        if let Some(existing) = entries
            .iter_mut()
            .find(|e| e.port == port && e.behavior == behavior && e.flavor == flavor)
        {
            existing.mask |= mask;
        } else if entries.len() < 32 {
            entries.push(HostExceptionEntry {
                mask,
                port,
                behavior,
                flavor,
            });
        }
    }
}

fn matching_host_exception_ports(entries: &[HostExceptionEntry], mask: u32) -> Vec<HostExceptionEntry> {
    entries
        .iter()
        .filter_map(|e| {
            let matched = e.mask & mask;
            (matched != 0).then_some(HostExceptionEntry {
                mask: matched,
                port: e.port,
                behavior: e.behavior,
                flavor: e.flavor,
            })
        })
        .take(32)
        .collect()
}

pub struct HostSubsystem;

impl HostSubsystem {
    fn encode_exception_ports_reply(
        process: &Process,
        rcv_cap: u32,
        entries: &[HostExceptionEntry],
    ) -> MigReply {
        let n = entries.len().min(32);
        let reply_size = 424 + n * 12;
        if rcv_cap < reply_size as u32 {
            return MigReply::msg_status(MachMsgReturn::RcvTooLarge);
        }
        let mut reply = vec![0u8; reply_size];
        MigEncoder::write_word(&mut reply, 24, 32);
        for (i, entry) in entries[..n].iter().enumerate() {
            if entry.port != 0 {
                let _ = process.ports.acquire_send(entry.port);
            }
            MigEncoder::write_port_descriptor(
                &mut reply,
                28 + i * 12,
                entry.port,
                PortDisposition::MoveSend,
            );
        }
        MigEncoder::write_ndr(&mut reply, 412);
        MigEncoder::write_word(&mut reply, 420, n as u32);
        for (i, entry) in entries[..n].iter().enumerate() {
            MigEncoder::write_word(&mut reply, 424 + i * 4, entry.mask);
            MigEncoder::write_word(&mut reply, 424 + n * 4 + i * 4, entry.behavior);
            MigEncoder::write_word(&mut reply, 424 + n * 8 + i * 4, entry.flavor);
        }
        MigReply::LargeBuffer {
            bytes: reply,
            complex: true,
        }
    }

    fn read_monotonic_ns(process: &Process) -> u64 {
        if let Some(read_clock) = process.clock {
            let mut value = 0u64;
            if unsafe { read_clock(process.host_context, ClockKind::Monotonic.raw(), &mut value) } == 0
                && value != 0
            {
                return value;
            }
        }
        static START: OnceLock<std::time::Instant> = OnceLock::new();
        let start = START.get_or_init(std::time::Instant::now);
        start.elapsed().as_nanos().max(1_000_000) as u64
    }
    fn encode_zeroed_words(rcv_cap: u32, count: u32, words: u32) -> MigReply {
        if count < words {
            return MigReply::kern_return(KernReturn::Failure);
        }
        let size = 40 + (words as usize) * 4;
        if rcv_cap < size as u32 {
            return MigReply::msg_status(MachMsgReturn::RcvTooLarge);
        }
        let mut reply = vec![0u8; size];
        MigEncoder::write_ndr(&mut reply, 24);
        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
        MigEncoder::write_word(&mut reply, 36, words);
        MigReply::LargeBuffer {
            bytes: reply,
            complex: false,
        }
    }

    fn encode_u32_reply(rcv_cap: u32, value: u32) -> MigReply {
        if rcv_cap < 40 {
            return MigReply::msg_status(MachMsgReturn::RcvTooLarge);
        }
        let mut reply = [0u8; 72];
        MigEncoder::write_ndr(&mut reply, 24);
        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
        MigEncoder::write_word(&mut reply, 36, value);
        MigReply::Buffer {
            bytes: reply,
            size: 40,
            complex: false,
        }
    }
}

impl MigSubsystem for HostSubsystem {
    fn subsystem_id(&self) -> u32 {
        MigSubsystemId::Host.raw()
    }

    fn can_handle(&self, id: u32) -> bool {
        HostRoutine::from_raw(id).is_some()
    }

    fn dispatch(
        &self,
        process: &Process,
        frame: &TrapFrame,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        if request.remote != IdentityPort::Host.raw() {
            return None;
        }
        let rcv_cap = frame.arguments[6] as u32;
        match HostRoutine::from_raw(request.id)? {
            HostRoutine::Info => {
                if request.size != 40 || !request.has_ndr_at(24) {
                    return None;
                }
                let flavor = HostInfoFlavor::from_raw(request.word(32)?)?;
                let count = request.word(36)?;
                match flavor {
                    HostInfoFlavor::Basic => {
                        static NCPU: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
                        let ncpu = *NCPU.get_or_init(|| {
                            std::thread::available_parallelism()
                                .map(|n| n.get().clamp(1, 32) as u32)
                                .unwrap_or(8)
                        });
                        let max_mem: u64 = 6 * 1024 * 1024 * 1024;
                        let words: [u32; 12] = [
                            ncpu,
                            ncpu,
                            0x8000_0000,
                            CPU_TYPE_ARM64,
                            CPU_SUBTYPE_ARM64E,
                            0,
                            ncpu,
                            ncpu,
                            ncpu,
                            ncpu,
                            max_mem as u32,
                            (max_mem >> 32) as u32,
                        ];
                        let out_words = if count >= 12 {
                            12usize
                        } else if count >= 5 {
                            5usize
                        } else {
                            0usize
                        };
                        let size = if out_words > 0 {
                            40 + out_words * 4
                        } else {
                            36
                        };
                        if rcv_cap < size as u32 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut reply = vec![0u8; size];
                        MigEncoder::write_ndr(&mut reply, 24);
                        if out_words == 0 {
                            MigEncoder::write_word(&mut reply, 32, KernReturn::Failure.code());
                        } else {
                            MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                            MigEncoder::write_word(&mut reply, 36, out_words as u32);
                            for (i, w) in words[..out_words].iter().enumerate() {
                                MigEncoder::write_word(&mut reply, 40 + i * 4, *w);
                            }
                        }
                        Some(MigReply::LargeBuffer {
                            bytes: reply,
                            complex: false,
                        })
                    }
                    HostInfoFlavor::Sched => {
                        let size = if count >= 2 { 48 } else { 36 };
                        if rcv_cap < size {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut reply = [0u8; 72];
                        MigEncoder::write_ndr(&mut reply, 24);
                        if count < 2 {
                            MigEncoder::write_word(&mut reply, 32, KernReturn::Failure.code());
                        } else {
                            MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                            MigEncoder::write_word(&mut reply, 36, 2);
                            MigEncoder::write_word(&mut reply, 40, 10);
                            MigEncoder::write_word(&mut reply, 44, 10);
                        }
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: size as usize,
                            complex: false,
                        })
                    }
                    HostInfoFlavor::ResourceSizes => {
                        // struct kernel_resource_sizes (5 words):
                        // task, thread, port, memory_region, memory_object
                        const WORDS: u32 = 5;
                        const SIZE: usize = 40 + (WORDS as usize) * 4;
                        if count < WORDS {
                            return Some(MigReply::kern_return(KernReturn::Failure));
                        }
                        if rcv_cap < SIZE as u32 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut reply = vec![0u8; SIZE];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, WORDS);
                        MigEncoder::write_word(&mut reply, 40, 1024); // task limit
                        MigEncoder::write_word(&mut reply, 44, 4096); // thread limit
                        MigEncoder::write_word(&mut reply, 48, crate::mach::CAPACITY as u32); // port limit
                        MigEncoder::write_word(&mut reply, 52, GUEST_PAGE_SIZE as u32); // memory_region (16384)
                        MigEncoder::write_word(&mut reply, 56, GUEST_PAGE_SIZE as u32); // memory_object (16384)
                        Some(MigReply::LargeBuffer {
                            bytes: reply,
                            complex: false,
                        })
                    }
                    HostInfoFlavor::PreferredUserArch => {
                        let size = if count >= 2 { 48 } else { 36 };
                        if rcv_cap < size {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut reply = [0u8; 72];
                        MigEncoder::write_ndr(&mut reply, 24);
                        if count < 2 {
                            MigEncoder::write_word(&mut reply, 32, KernReturn::Failure.code());
                        } else {
                            MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                            MigEncoder::write_word(&mut reply, 36, 2);
                            MigEncoder::write_word(&mut reply, 40, CPU_TYPE_ARM64);
                            MigEncoder::write_word(&mut reply, 44, CPU_SUBTYPE_ARM64_ALL);
                        }
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: size as usize,
                            complex: false,
                        })
                    }
                    HostInfoFlavor::Priority => {
                        let size = if count >= 8 { 72 } else { 36 };
                        if rcv_cap < size {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut reply = [0u8; 72];
                        MigEncoder::write_ndr(&mut reply, 24);
                        if count < 8 {
                            MigEncoder::write_word(&mut reply, 32, KernReturn::Failure.code());
                        } else {
                            MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                            MigEncoder::write_word(&mut reply, 36, 8);
                            for (i, priority) in PRIORITIES.iter().enumerate() {
                                MigEncoder::write_word(&mut reply, 40 + i * 4, *priority);
                            }
                        }
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: size as usize,
                            complex: false,
                        })
                    }
                    HostInfoFlavor::CanHasDebugger => {
                        let size = if count >= 1 { 44 } else { 36 };
                        if rcv_cap < size {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut reply = [0u8; 72];
                        MigEncoder::write_ndr(&mut reply, 24);
                        if count < 1 {
                            MigEncoder::write_word(&mut reply, 32, KernReturn::Failure.code());
                        } else {
                            MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                            MigEncoder::write_word(&mut reply, 36, 1);
                            MigEncoder::write_word(&mut reply, 40, 0);
                        }
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: size as usize,
                            complex: false,
                        })
                    }
                    HostInfoFlavor::SemaphoreTraps | HostInfoFlavor::MachMsgTrap => {
                        Some(Self::encode_u32_reply(rcv_cap, 0))
                    }
                    HostInfoFlavor::VmPurgable => {
                        // vm_purgeable_info_t: bounded zeroed stats up to 68 words
                        let words = count.min(68);
                        if words == 0 {
                            return Some(MigReply::kern_return(KernReturn::Failure));
                        }
                        Some(Self::encode_zeroed_words(rcv_cap, count, words))
                    }
                    HostInfoFlavor::DebugInfoInternal => {
                        if rcv_cap < 36 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        Some(MigReply::kern_return(KernReturn::NotSupported))
                    }
                }
            }
            HostRoutine::KernelVersion => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                let cnt = KERNEL_VERSION.len();
                let padded = (cnt + 3) & !3;
                let size = 44 + padded;
                if rcv_cap < size as u32 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mut reply = vec![0u8; size];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                MigEncoder::write_word(&mut reply, 36, 0);
                MigEncoder::write_word(&mut reply, 40, cnt as u32);
                reply[44..44 + cnt].copy_from_slice(KERNEL_VERSION);
                Some(MigReply::LargeBuffer {
                    bytes: reply,
                    complex: false,
                })
            }
            HostRoutine::PageSize => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                if rcv_cap < 44 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                MigEncoder::write_quad(&mut reply, 36, GUEST_PAGE_SIZE);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 44,
                    complex: false,
                })
            }
            HostRoutine::GetIoMain => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let Some(service) = crate::darwin::ipc::io_main_service(process) else {
                    return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                };
                process
                    .ports
                    .set_kobject(service, 29 /* IKOT_IOKIT_OBJECT */, u64::from(service));
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_port_descriptor(
                    &mut reply,
                    28,
                    service,
                    PortDisposition::MoveSend,
                );
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: true,
                })
            }
            HostRoutine::GetClockService | HostRoutine::GetClockControl => {
                if request.size != 36 || !request.has_ndr_at(24) || request.word(32)? > 1 {
                    return None;
                }
                let Some(service) = crate::darwin::ipc::clock_service(process) else {
                    return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                };
                process
                    .ports
                    .set_kobject(service, 25 /* IKOT_CLOCK */, u64::from(service));
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_port_descriptor(
                    &mut reply,
                    28,
                    service,
                    PortDisposition::MoveSend,
                );
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: true,
                })
            }
            HostRoutine::Statistics | HostRoutine::Statistics64 | HostRoutine::PrivStatistics => {
                if request.size != 40 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                let Some(flavor) = HostStatisticsFlavor::from_raw(request.word(32)?) else {
                    return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                };
                let count = request.word(36)?;
                match flavor {
                    HostStatisticsFlavor::Load => Some(Self::encode_zeroed_words(rcv_cap, count, 6)),
                    HostStatisticsFlavor::CpuLoad => {
                        const WORDS: u32 = 4;
                        const SIZE: usize = 40 + (WORDS as usize) * 4;
                        if count < WORDS {
                            return Some(MigReply::kern_return(KernReturn::Failure));
                        }
                        if rcv_cap < SIZE as u32 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let handled = process.handled.load(Ordering::Relaxed);
                        let elapsed_ticks = (Self::read_monotonic_ns(process) / 10_000_000) as u32;
                        let user_ticks = (handled as u32).max(1);
                        let sys_ticks = ((handled / 4) as u32).max(1);
                        let idle_ticks = elapsed_ticks.max(100);
                        let mut reply = [0u8; 72];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, WORDS);
                        MigEncoder::write_word(&mut reply, 40, user_ticks); // CPU_STATE_USER
                        MigEncoder::write_word(&mut reply, 44, sys_ticks); // CPU_STATE_SYSTEM
                        MigEncoder::write_word(&mut reply, 48, idle_ticks); // CPU_STATE_IDLE
                        MigEncoder::write_word(&mut reply, 52, 0); // CPU_STATE_NICE
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: SIZE,
                            complex: false,
                        })
                    }
                    HostStatisticsFlavor::Vm => {
                        const MAX_WORDS: u32 = 15;
                        let words = count.min(MAX_WORDS);
                        if words < 4 {
                            return Some(MigReply::kern_return(KernReturn::Failure));
                        }
                        let size = 40 + (words as usize) * 4;
                        if rcv_cap < size as u32 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let (_, _, ports_inuse) = process.ports.space_basic_info();
                        let active_pages = 65_536u32.saturating_add(ports_inuse);
                        let mut reply = vec![0u8; size];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, words);
                        MigEncoder::write_word(&mut reply, 40, 262_144); // free_count
                        MigEncoder::write_word(&mut reply, 44, active_pages); // active_count
                        MigEncoder::write_word(&mut reply, 48, 32_768); // inactive_count
                        MigEncoder::write_word(&mut reply, 52, 32_768); // wire_count
                        if words >= 8 {
                            let handled = process.handled.load(Ordering::Relaxed) as u32;
                            MigEncoder::write_word(&mut reply, 68, handled.max(1)); // faults
                        }
                        Some(MigReply::LargeBuffer {
                            bytes: reply,
                            complex: false,
                        })
                    }
                    HostStatisticsFlavor::Vm64 => {
                        const MAX_WORDS: u32 = 104;
                        let words = count.min(MAX_WORDS);
                        if words < 4 {
                            return Some(MigReply::kern_return(KernReturn::Failure));
                        }
                        let size = 40 + (words as usize) * 4;
                        if rcv_cap < size as u32 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let (_, _, ports_inuse) = process.ports.space_basic_info();
                        let active_pages = 65_536u32.saturating_add(ports_inuse);
                        let handled = process.handled.load(Ordering::Relaxed);
                        let mut reply = vec![0u8; size];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, words);
                        MigEncoder::write_word(&mut reply, 40, 262_144); // free_count
                        MigEncoder::write_word(&mut reply, 44, active_pages); // active_count
                        MigEncoder::write_word(&mut reply, 48, 32_768); // inactive_count
                        MigEncoder::write_word(&mut reply, 52, 32_768); // wire_count
                        if words >= 10 {
                            MigEncoder::write_quad(&mut reply, 56, 1024); // zero_fill_count
                            MigEncoder::write_quad(&mut reply, 72, handled.max(1)); // faults
                        }
                        if words >= 24 {
                            MigEncoder::write_word(&mut reply, 40 + 88, 16_384); // internal_page_count
                            MigEncoder::write_word(&mut reply, 40 + 92, 8_192); // external_page_count
                        }
                        Some(MigReply::LargeBuffer {
                            bytes: reply,
                            complex: false,
                        })
                    }
                    HostStatisticsFlavor::Extmod64 => {
                        Some(Self::encode_zeroed_words(rcv_cap, count, 20))
                    }
                    HostStatisticsFlavor::ExpiredTask => {
                        let words = count.min(24);
                        if words < 12 {
                            return Some(MigReply::kern_return(KernReturn::Failure));
                        }
                        Some(Self::encode_zeroed_words(rcv_cap, count, words))
                    }
                    HostStatisticsFlavor::CpuCounters => {
                        // host_cpu_counters_info: up to 12 words (6 x u64), minimum 8 words.
                        let words = count.min(12);
                        if words < 8 {
                            return Some(MigReply::kern_return(KernReturn::Failure));
                        }
                        let size = 40 + (words as usize) * 4;
                        if rcv_cap < size as u32 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let now_ns = Self::read_monotonic_ns(process);
                        let handled = process.handled.load(Ordering::Relaxed);
                        let user_ns = handled.saturating_mul(1_000).max(1_000);
                        let sys_ns = handled.saturating_mul(250).max(500);
                        let idle_ns = now_ns.saturating_sub(user_ns.saturating_add(sys_ns)).max(1_000);
                        let mut reply = vec![0u8; size];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, words);
                        MigEncoder::write_quad(&mut reply, 40, user_ns); // user_time_mach
                        MigEncoder::write_quad(&mut reply, 48, sys_ns); // system_time_mach
                        MigEncoder::write_quad(&mut reply, 56, idle_ns); // idle_time_mach
                        Some(MigReply::LargeBuffer {
                            bytes: reply,
                            complex: false,
                        })
                    }
                }
            }
            HostRoutine::RequestNotification => {
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
            HostRoutine::GetAtmDiagnosticFlag => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                let flag = with_host_state(process, |s| s.atm_diagnostic_flag);
                Some(Self::encode_u32_reply(rcv_cap, flag))
            }
            HostRoutine::GetMultiuserConfigFlags => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                let flags = with_host_state(process, |s| s.multiuser_config_flags);
                Some(Self::encode_u32_reply(rcv_cap, flags))
            }
            HostRoutine::CheckMultiuserMode => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                Some(Self::encode_u32_reply(rcv_cap, 0))
            }
            HostRoutine::GetSpecialPort => {
                if request.size != 40 || !request.has_ndr_at(24) {
                    return None;
                }
                let node = request.word(32)?;
                if node != u32::MAX && node != 0 {
                    return None;
                }
                let raw_which = request.word(36)?;
                let which = HostSpecialPort::from_raw(raw_which)?;
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let (port, disposition) = match which {
                    HostSpecialPort::Host | HostSpecialPort::Priv => {
                        (IdentityPort::Host.raw(), PortDisposition::CopySend)
                    }
                    HostSpecialPort::IoMain => {
                        let Some(svc) = crate::darwin::ipc::io_main_service(process) else {
                            return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                        };
                        (svc, PortDisposition::MoveSend)
                    }
                    _ => {
                        if let Some(p) = process.mach_hub.get_host_special_port(process, raw_which)
                        {
                            (p, PortDisposition::MoveSend)
                        } else if crate::darwin::vpm_proc::is_simulator_mode() {
                            (0, PortDisposition::MoveSend)
                        } else {
                            return Some(MigReply::kern_return(KernReturn::Failure));
                        }
                    }
                };
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_port_descriptor(&mut reply, 28, port, disposition);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: true,
                })
            }
            HostRoutine::SetSpecialPort => {
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                if request.is_complex() && request.size >= 52 && request.word(24) == Some(1) {
                    let port = request.word(28).unwrap_or(0) & 0x0fff_ffff;
                    let which = request.word(48).unwrap_or(0);
                    let _ = process.mach_hub.set_host_special_port(process, which, port);
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
            HostRoutine::MemoryObjectMemoryEntry | HostRoutine::MemoryObjectMemoryEntry64 => {
                // `mach_make_memory_entry[_64]` on `mach_host_self()` (routines 203 / 215):
                // complex request with 1 parent port descriptor at 28..40, NDR at 40..48,
                // internal(48), size(52..60 or 56..64), permission, pager...
                if !request.is_complex() || request.size < 64 || !request.has_ndr_at(40) {
                    return None;
                }
                if rcv_cap < 56 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let parent_port = request.word(28).unwrap_or(0);
                let (req_size, perm) = if request.id == HostRoutine::MemoryObjectMemoryEntry64.raw()
                    && request.size >= 64
                {
                    (request.quad(52)?, request.word(60)?)
                } else {
                    (u64::from(request.word(52)?), request.word(56)?)
                };
                let Some((entry_port, actual_size)) = process.mach_hub.create_memory_entry_full(
                    process,
                    req_size,
                    0,
                    perm | 0x02_0000, // host memory_object_memory_entry always creates anonymous backing
                    parent_port,
                ) else {
                    return Some(MigReply::kern_return(KernReturn::NoSpace));
                };
                process
                    .ports
                    .set_kobject(entry_port, 27 /* IKOT_NAMED_ENTRY */, actual_size);
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_port_descriptor(
                    &mut reply,
                    28,
                    entry_port,
                    PortDisposition::MoveSend,
                );
                MigEncoder::write_ndr(&mut reply, 40);
                if request.id == HostRoutine::MemoryObjectMemoryEntry64.raw() {
                    MigEncoder::write_quad(&mut reply, 48, actual_size);
                    Some(MigReply::Buffer {
                        bytes: reply,
                        size: 56,
                        complex: true,
                    })
                } else {
                    MigEncoder::write_word(&mut reply, 48, KernReturn::Success.code());
                    MigEncoder::write_word(&mut reply, 52, actual_size as u32);
                    Some(MigReply::Buffer {
                        bytes: reply,
                        size: 56,
                        complex: true,
                    })
                }
            }
            HostRoutine::SetAtmDiagnosticFlag => {
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                if request.size >= 36 && request.has_ndr_at(24) {
                    if let Some(flag) = request.word(32) {
                        with_host_state_mut(process, |s| s.atm_diagnostic_flag = flag);
                    }
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
            HostRoutine::SetMultiuserConfigFlags => {
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                if request.size >= 36 && request.has_ndr_at(24) {
                    if let Some(flags) = request.word(32) {
                        with_host_state_mut(process, |s| s.multiuser_config_flags = flags);
                    }
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
            HostRoutine::GetExceptionPorts => {
                if request.size != 36 || request.is_complex() || !request.has_ndr_at(24) {
                    return None;
                }
                let mask = request.word(32)?;
                let entries = with_host_state(process, |s| {
                    matching_host_exception_ports(&s.exception_ports, mask)
                });
                Some(Self::encode_exception_ports_reply(process, rcv_cap, &entries))
            }
            HostRoutine::SetExceptionPorts => {
                if request.size != 60
                    || !request.is_complex()
                    || request.word(24)? != 1
                    || !request.has_ndr_at(40)
                {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let port = request.word(28)? & 0x0fff_ffff;
                let mask = request.word(48)?;
                let behavior = request.word(52)?;
                let flavor = request.word(56)?;
                with_host_state_mut(process, |s| {
                    apply_host_exception_ports(&mut s.exception_ports, mask, port, behavior, flavor);
                });
                Some(MigReply::kern_return(KernReturn::Success))
            }
            HostRoutine::SwapExceptionPorts => {
                if request.size != 60
                    || !request.is_complex()
                    || request.word(24)? != 1
                    || !request.has_ndr_at(40)
                {
                    return None;
                }
                let port = request.word(28)? & 0x0fff_ffff;
                let mask = request.word(48)?;
                let behavior = request.word(52)?;
                let flavor = request.word(56)?;
                let old = with_host_state_mut(process, |s| {
                    let old = matching_host_exception_ports(&s.exception_ports, mask);
                    apply_host_exception_ports(&mut s.exception_ports, mask, port, behavior, flavor);
                    old
                });
                Some(Self::encode_exception_ports_reply(process, rcv_cap, &old))
            }
            HostRoutine::CreateMachVoucher
            | HostRoutine::ProcessorInfo
            | HostRoutine::KmodGetInfo
            | HostRoutine::VirtualPhysicalTableInfo
            | HostRoutine::ProcessorSetDefault
            | HostRoutine::ProcessorSetCreate
            | HostRoutine::LockgroupInfo
            | HostRoutine::MachZoneInfo
            | HostRoutine::RegisterMachVoucherAttrManager
            | HostRoutine::RegisterWellKnownMachVoucherAttrManager
            | HostRoutine::MachMemoryInfo
            | HostRoutine::MachZoneInfoForZone
            | HostRoutine::MachMemoryInfoRedacted
            | HostRoutine::GetBootInfo
            | HostRoutine::Reboot
            | HostRoutine::DefaultMemoryManager
            | HostRoutine::VmWire
            | HostRoutine::ThreadWire
            | HostRoutine::VmAllocateCpm
            | HostRoutine::Processors
            | HostRoutine::KmodCreate
            | HostRoutine::KmodDestroy
            | HostRoutine::KmodControl
            | HostRoutine::MachVmWire
            | HostRoutine::ProcessorSets
            | HostRoutine::ProcessorSetPriv
            | HostRoutine::SetUndServer
            | HostRoutine::GetUndServer
            | HostRoutine::KextRequest => {
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::NotSupported))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::darwin::abi::Syscall;
    use crate::darwin::{Process, TrapFrame};
    use crate::mig::message::NDR;

    #[test]
    fn host_info_preferred_user_arch_returns_arm64() {
        let process = Process::new(100, 1, 2);
        let mut raw = [0u8; 40];
        raw[0..4].copy_from_slice(&0x1513u32.to_le_bytes());
        raw[4..8].copy_from_slice(&40u32.to_le_bytes());
        raw[8..12].copy_from_slice(&IdentityPort::Host.raw().to_le_bytes());
        raw[12..16].copy_from_slice(&IdentityPort::Thread.raw().to_le_bytes());
        raw[20..24].copy_from_slice(&HostRoutine::Info.raw().to_le_bytes());
        raw[24..32].copy_from_slice(&NDR);
        raw[32..36].copy_from_slice(&HostInfoFlavor::PreferredUserArch.raw().to_le_bytes());
        raw[36..40].copy_from_slice(&2u32.to_le_bytes());
        let req = MachMessage::parse(&raw).expect("valid mach message");
        let frame = TrapFrame {
            number: Syscall::MachMsg2 as i64,
            arguments: [
                0,
                0x2_0000_0003,
                (40 << 32) | 0x1513,
                0,
                u64::from(HostRoutine::Info.raw()) << 32,
                0,
                128,
                0,
            ],
            ..Default::default()
        };
        let reply = HostSubsystem.dispatch(&process, &frame, &req).expect("reply");
        match reply {
            MigReply::Buffer {
                bytes,
                size,
                complex,
            } => {
                assert!(!complex);
                assert_eq!(size, 48);
                assert_eq!(
                    u32::from_le_bytes(bytes[32..36].try_into().unwrap()),
                    KernReturn::Success.code()
                );
                assert_eq!(u32::from_le_bytes(bytes[36..40].try_into().unwrap()), 2);
                assert_eq!(
                    u32::from_le_bytes(bytes[40..44].try_into().unwrap()),
                    CPU_TYPE_ARM64
                );
                assert_eq!(
                    u32::from_le_bytes(bytes[44..48].try_into().unwrap()),
                    CPU_SUBTYPE_ARM64_ALL
                );
            }
            other => panic!("unexpected reply: {other:?}"),
        }
    }
}
