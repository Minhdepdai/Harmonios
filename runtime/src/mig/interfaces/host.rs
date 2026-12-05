use crate::darwin::{Process, TrapFrame};
use crate::mig::encoder::MigEncoder;
use crate::mig::message::{MachMessage, MigReply, MACH_RCV_TOO_LARGE, MACH_SEND_INVALID_DEST, NDR};
use crate::mig::registry::MigSubsystem;

const PRIORITIES: [u32; 8] = [80, 80, 64, 31, 0, 0, 0, 79];

pub struct HostSubsystem;

impl MigSubsystem for HostSubsystem {
    fn subsystem_id(&self) -> u32 {
        200
    }

    fn can_handle(&self, id: u32) -> bool {
        matches!(id, 200 | 205 | 206 | 412)
    }

    fn dispatch(
        &self,
        process: &Process,
        frame: &TrapFrame,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        if request.remote != 0x303 {
            return None;
        }
        let a = frame.arguments;
        match request.id {
            200 => {
                if request.size != 40 || !request.has_ndr_at(24) {
                    return None;
                }
                let flavor = request.word(32)?;
                let count = request.word(36)?;
                match flavor {
                    1 => {
                        // HOST_BASIC_INFO (12 u32 words = 48 bytes; old = 5 words)
                        let ncpu = std::thread::available_parallelism()
                            .map(|n| n.get().clamp(1, 32) as u32)
                            .unwrap_or(8);
                        let max_mem: u64 = 6 * 1024 * 1024 * 1024;
                        let words: [u32; 12] = [
                            ncpu,
                            ncpu,
                            0x8000_0000, // 2 GiB 32-bit cap
                            0x0100_000c, // CPU_TYPE_ARM64
                            2,           // CPU_SUBTYPE_ARM64E
                            0,           // cpu_threadtype
                            ncpu,        // physical_cpu
                            ncpu,        // physical_cpu_max
                            ncpu,        // logical_cpu
                            ncpu,        // logical_cpu_max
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
                        if (a[6] as u32) < size as u32 {
                            return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
                        }
                        let mut reply = vec![0u8; size];
                        reply[24..32].copy_from_slice(&NDR);
                        if out_words == 0 {
                            MigEncoder::write_word(&mut reply, 32, 5); // KERN_FAILURE
                        } else {
                            MigEncoder::write_word(&mut reply, 32, 0);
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
                    3 => {
                        // HOST_SCHED_INFO (2 words: min_timeout=10ms, min_quantum=10ms)
                        let size = if count >= 2 { 48 } else { 36 };
                        if (a[6] as u32) < size {
                            return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
                        }
                        let mut reply = [0u8; 72];
                        reply[24..32].copy_from_slice(&NDR);
                        if count < 2 {
                            MigEncoder::write_word(&mut reply, 32, 5);
                        } else {
                            MigEncoder::write_word(&mut reply, 32, 0);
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
                    5 => {
                        // HOST_PRIORITY_INFO (8 words)
                        let size = if count >= 8 { 72 } else { 36 };
                        if (a[6] as u32) < size {
                            return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
                        }
                        let mut reply = [0u8; 72];
                        reply[24..32].copy_from_slice(&NDR);
                        if count < 8 {
                            MigEncoder::write_word(&mut reply, 32, 5); // KERN_FAILURE
                        } else {
                            MigEncoder::write_word(&mut reply, 32, 0);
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
                    11 => {
                        // HOST_CAN_HAS_DEBUGGER (1 word: 0)
                        let size = if count >= 1 { 44 } else { 36 };
                        if (a[6] as u32) < size {
                            return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
                        }
                        let mut reply = [0u8; 72];
                        reply[24..32].copy_from_slice(&NDR);
                        if count < 1 {
                            MigEncoder::write_word(&mut reply, 32, 5);
                        } else {
                            MigEncoder::write_word(&mut reply, 32, 0);
                            MigEncoder::write_word(&mut reply, 36, 1);
                            MigEncoder::write_word(&mut reply, 40, 0);
                        }
                        Some(MigReply::Buffer {
                            bytes: reply,
                            size: size as usize,
                            complex: false,
                        })
                    }
                    _ => None,
                }
            }
            205 => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                if (a[6] as u32) < 40 {
                    return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
                }
                let Some(service) = crate::darwin::ipc::io_main_service(process) else {
                    return Some(MigReply::Status(MACH_SEND_INVALID_DEST));
                };
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_word(&mut reply, 28, service);
                MigEncoder::write_word(&mut reply, 32, 0);
                MigEncoder::write_word(&mut reply, 36, 17 << 16); // MOVE_SEND
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: true,
                })
            }
            206 => {
                if request.size != 36 || !request.has_ndr_at(24) || request.word(32)? > 1 {
                    return None;
                }
                let Some(service) = crate::darwin::ipc::clock_service(process) else {
                    return Some(MigReply::Status(MACH_SEND_INVALID_DEST));
                };
                if (a[6] as u32) < 40 {
                    return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
                }
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_word(&mut reply, 28, service);
                MigEncoder::write_word(&mut reply, 32, 0);
                MigEncoder::write_word(&mut reply, 36, 17 << 16);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: true,
                })
            }
            412 => {
                if request.size != 40
                    || !request.has_ndr_at(24)
                    || request.word(32)? != u32::MAX
                    || request.word(36)? != 1
                {
                    return None;
                }
                if (a[6] as u32) < 40 {
                    return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
                }
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_word(&mut reply, 28, 0x303);
                MigEncoder::write_word(&mut reply, 32, 0);
                MigEncoder::write_word(&mut reply, 36, 19 << 16); // COPY_SEND
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: true,
                })
            }
            _ => None,
        }
    }
}
