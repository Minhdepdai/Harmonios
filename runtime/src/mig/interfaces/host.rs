use crate::darwin::abi::{IdentityPort, KernReturn, MachMsgReturn};
use crate::darwin::{Process, TrapFrame};
use crate::mig::decoder::PortDisposition;
use crate::mig::encoder::MigEncoder;
use crate::mig::ids::{
    HostInfoFlavor, HostRoutine, HostSpecialPort, HostStatisticsFlavor, MigSubsystemId,
};
use crate::mig::message::{MachMessage, MigReply};
use crate::mig::registry::MigSubsystem;

const PRIORITIES: [u32; 8] = [80, 80, 64, 31, 0, 0, 0, 79];
const CPU_TYPE_ARM64: u32 = 0x0100_000c;
const CPU_SUBTYPE_ARM64_ALL: u32 = 0;
const CPU_SUBTYPE_ARM64E: u32 = 2;
const GUEST_PAGE_SIZE: u64 = 16384;
const KERNEL_VERSION: &[u8] =
    b"Darwin Kernel Version 26.0.0: Harmonios ARM64 Compatibility Kernel\0";

pub struct HostSubsystem;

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
                        // HOST_BASIC_INFO (12 u32 words = 48 bytes; old = 5 words)
                        let ncpu = std::thread::available_parallelism()
                            .map(|n| n.get().clamp(1, 32) as u32)
                            .unwrap_or(8);
                        let max_mem: u64 = 6 * 1024 * 1024 * 1024;
                        let words: [u32; 12] = [
                            ncpu,
                            ncpu,
                            0x8000_0000, // 2 GiB 32-bit cap
                            CPU_TYPE_ARM64,
                            CPU_SUBTYPE_ARM64E,
                            0,    // cpu_threadtype
                            ncpu, // physical_cpu
                            ncpu, // physical_cpu_max
                            ncpu, // logical_cpu
                            ncpu, // logical_cpu_max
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
                        // HOST_SCHED_INFO (2 words: min_timeout=10ms, min_quantum=10ms)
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
                    HostInfoFlavor::PreferredUserArch => {
                        // HOST_PREFERRED_USER_ARCH (2 words: cpu_type=ARM64, cpu_subtype=ALL)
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
                        // HOST_PRIORITY_INFO (8 words)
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
                        // HOST_CAN_HAS_DEBUGGER (1 word: 0)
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
                    _ => {
                        if rcv_cap < 36 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        Some(MigReply::kern_return(KernReturn::InvalidArgument))
                    }
                }
            }
            HostRoutine::KernelVersion => {
                // __Reply__host_kernel_version_t:
                // NDR(24..32), RetCode(32), offset(36=0), cnt(40), padded cstring(44..).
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
                // __Reply___host_page_size_t (44B): NDR(24..32), RetCode(32), out_page_size(36..44).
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
            HostRoutine::GetClockService => {
                if request.size != 36 || !request.has_ndr_at(24) || request.word(32)? > 1 {
                    return None;
                }
                let Some(service) = crate::darwin::ipc::clock_service(process) else {
                    return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                };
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
            HostRoutine::Statistics | HostRoutine::Statistics64 => {
                if request.size != 40 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                let Some(flavor) = HostStatisticsFlavor::from_raw(request.word(32)?) else {
                    return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                };
                let count = request.word(36)?;
                match flavor {
                    HostStatisticsFlavor::Load => {
                        const WORDS: u32 = 6;
                        if count < WORDS {
                            return Some(MigReply::kern_return(KernReturn::Failure));
                        }
                        let size = 40 + (WORDS as usize) * 4;
                        if rcv_cap < size as u32 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut reply = [0u8; 72];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, WORDS);
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size,
                            complex: false,
                        })
                    }
                    HostStatisticsFlavor::CpuLoad => {
                        const WORDS: u32 = 4;
                        if count < WORDS {
                            return Some(MigReply::kern_return(KernReturn::Failure));
                        }
                        let size = 40 + (WORDS as usize) * 4;
                        if rcv_cap < size as u32 {
                            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                        }
                        let mut reply = [0u8; 72];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, WORDS);
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size,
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
                        let mut reply = vec![0u8; size];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, words);
                        // 6 GiB / 16 KiB = 393216 pages: report ~262144 free, 65536 active, 32768 inactive, 32768 wire.
                        MigEncoder::write_word(&mut reply, 40, 262_144);
                        MigEncoder::write_word(&mut reply, 44, 65_536);
                        MigEncoder::write_word(&mut reply, 48, 32_768);
                        MigEncoder::write_word(&mut reply, 52, 32_768);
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
                        let mut reply = vec![0u8; size];
                        MigEncoder::write_ndr(&mut reply, 24);
                        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                        MigEncoder::write_word(&mut reply, 36, words);
                        MigEncoder::write_word(&mut reply, 40, 262_144);
                        MigEncoder::write_word(&mut reply, 44, 65_536);
                        MigEncoder::write_word(&mut reply, 48, 32_768);
                        MigEncoder::write_word(&mut reply, 52, 32_768);
                        Some(MigReply::LargeBuffer {
                            bytes: reply,
                            complex: false,
                        })
                    }
                    _ => Some(MigReply::kern_return(KernReturn::InvalidArgument)),
                }
            }
            HostRoutine::RequestNotification => {
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::Success))
            }
            HostRoutine::GetSpecialPort => {
                if request.size != 40 || !request.has_ndr_at(24) || request.word(32)? != u32::MAX {
                    return None;
                }
                let Some(which) = HostSpecialPort::from_raw(request.word(36)?) else {
                    return None;
                };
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
                    _ => return Some(MigReply::kern_return(KernReturn::Failure)),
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
            HostRoutine::CreateMachVoucher => {
                // host_create_mach_voucher (222): return KERN_NOT_SUPPORTED cleanly.
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::kern_return(KernReturn::NotSupported))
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
        raw[36..40].copy_from_slice(&2u32.to_le_bytes()); // count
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
