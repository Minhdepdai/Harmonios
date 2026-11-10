use crate::darwin::ipc::{bootstrap_service, semaphore_service};
use crate::darwin::{DynamicThreadState, Process, TrapFrame};
use crate::mig::encoder::MigEncoder;
use crate::mig::message::{MachMessage, MigReply, MACH_RCV_TOO_LARGE, MACH_SEND_INVALID_DEST, NDR};
use crate::mig::registry::MigSubsystem;

pub struct TaskSubsystem;

impl MigSubsystem for TaskSubsystem {
    fn subsystem_id(&self) -> u32 {
        3400
    }

    fn can_handle(&self, id: u32) -> bool {
        matches!(id, 3405 | 3409 | 3410 | 3411 | 3412 | 3418 | 8000 | 8001)
    }

    fn dispatch(
        &self,
        process: &Process,
        frame: &TrapFrame,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        if request.remote != 0x103 {
            return None;
        }
        let a = frame.arguments;
        match request.id {
            3405 => {
                if request.word(32)? != 15 {
                    if let Some(console) = process.console {
                        let message = format!(
                            "[HarmoniosProbe] task info flavor={} count={} size={} ndr={}\n",
                            request.word(32)?,
                            request.word(36)?,
                            request.size,
                            request.has_ndr_at(24)
                        );
                        unsafe {
                            console(process.host_context, 2, message.as_ptr(), message.len());
                        }
                    }
                }
                if request.size == 40 && request.has_ndr_at(24) && request.word(32)? == 3 {
                    if request.word(36)? < 4 {
                        return Some(MigReply::failure(4));
                    }
                    const REPLY_SIZE: u32 = 40 + 4 * 4;
                    if (a[6] as u32) < REPLY_SIZE {
                        return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
                    }
                    let mut reply = [0u8; 72];
                    reply[24..32].copy_from_slice(&NDR);
                    MigEncoder::write_word(&mut reply, 32, 0);
                    MigEncoder::write_word(&mut reply, 36, 4);
                    return Some(MigReply::Buffer {
                        bytes: reply,
                        size: REPLY_SIZE as usize,
                        complex: false,
                    });
                }
                if request.size == 40 && request.has_ndr_at(24) && request.word(32)? == 4 {
                    if request.word(36)? < 7 {
                        return Some(MigReply::failure(4));
                    }
                    const REPLY_SIZE: u32 = 40 + 7 * 4;
                    if (a[6] as u32) < REPLY_SIZE {
                        return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
                    }
                    let mut reply = [0u8; 72];
                    reply[24..32].copy_from_slice(&NDR);
                    MigEncoder::write_word(&mut reply, 32, 0);
                    MigEncoder::write_word(&mut reply, 36, 7);
                    return Some(MigReply::Buffer {
                        bytes: reply,
                        size: REPLY_SIZE as usize,
                        complex: false,
                    });
                }
                if let Some(console) = process.console {
                    let message = format!(
                        "task audit info: size={} ndr={} flavor={} count={} receive=0x{:x}\n",
                        request.size,
                        request.has_ndr_at(24),
                        request.word(32).unwrap_or(u32::MAX),
                        request.word(36).unwrap_or(u32::MAX),
                        a[6]
                    );
                    unsafe {
                        console(process.host_context, 2, message.as_ptr(), message.len());
                    }
                }
                if request.size != 40
                    || !request.has_ndr_at(24)
                    || request.word(32)? != 15
                    || request.word(36)? < 8
                {
                    return None;
                }
                const TOKEN_WORDS: u32 = 8;
                const REPLY_SIZE: u32 = 40 + TOKEN_WORDS * 4;
                if (a[6] as u32) < REPLY_SIZE {
                    return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
                }
                let mut reply = [0u8; 72];
                reply[24..32].copy_from_slice(&NDR);
                MigEncoder::write_word(&mut reply, 32, 0);
                MigEncoder::write_word(&mut reply, 36, TOKEN_WORDS);
                let token = [
                    501,         // mobile-user audit id
                    501,         // effective uid
                    501,         // effective gid
                    501,         // real uid
                    501,         // real gid
                    process.pid, // process id
                    100,         // default audit session id
                    process.thread_id as u32,
                ];
                for (index, value) in token.into_iter().enumerate() {
                    MigEncoder::write_word(&mut reply, 40 + index * 4, value);
                }
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: REPLY_SIZE as usize,
                    complex: false,
                })
            }
            3411 => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                if (a[6] as u32) < 40 {
                    return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
                }
                // task.defs: thread_create returns a new thread send right with
                // initially undefined execution state. It is not running until
                // the caller supplies state and resumes it (or uses 3412).
                let Some(thread) = process.thread_objects.create(process) else {
                    return Some(MigReply::failure(6)); // KERN_RESOURCE_SHORTAGE
                };
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_word(&mut reply, 28, thread);
                MigEncoder::write_word(&mut reply, 32, 0);
                MigEncoder::write_word(&mut reply, 36, 17 << 16); // MOVE_SEND
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: true,
                })
            }
            3412 => {
                if request.size != 312
                    || request.is_complex()
                    || !request.has_ndr_at(24)
                    || request.word(32)? != 6
                    || request.word(36)? != 68
                {
                    return None;
                }
                if (a[6] as u32) < 40 {
                    return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
                }
                let mut state = DynamicThreadState::default();
                for (index, value) in state.x.iter_mut().enumerate() {
                    *value = request.quad(40 + index * 8)?;
                }
                state.fp = request.quad(272)?;
                state.lr = request.quad(280)?;
                state.sp = request.quad(288)?;
                state.pc = request.quad(296)?;
                state.cpsr = request.word(304)?;
                state.flags = request.word(308)?;
                let Some(validate) = process.validate_dynamic_thread else {
                    return Some(MigReply::failure(46)); // No native dynamic runner.
                };
                let error =
                    unsafe { validate(process.host_context, state.pc, state.sp, state.flags) };
                if error != 0 {
                    return Some(MigReply::failure(error));
                }
                let Some(thread) = process.thread_objects.create_running(process, state) else {
                    return Some(MigReply::failure(6)); // KERN_RESOURCE_SHORTAGE
                };
                // ipc.rs publishes QUEUED only after the reply is copied out.
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_word(&mut reply, 28, thread);
                MigEncoder::write_word(&mut reply, 32, 0);
                MigEncoder::write_word(&mut reply, 36, 17 << 16); // MOVE_SEND
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: true,
                })
            }
            3409 => {
                if request.is_complex() {
                    return None;
                }
                let which_port = if request.size == 36 && request.has_ndr_at(24) {
                    request.word(32)?
                } else if request.size == 36 && request.word(24)? == 1 && request.word(32)? == 0 {
                    request.word(28)?
                } else {
                    return None;
                };
                // Record every requested special-port index so the render server's
                // which_port can be identified from the device report (render
                // server = the non-4/10 index CARenderServerGetServerPort asks for).
                if which_port < 64 {
                    process
                        .task_special_port_requests
                        .fetch_or(1u64 << which_port, std::sync::atomic::Ordering::Acquire);
                }
                let service = match which_port {
                    4 => bootstrap_service(process),
                    10 => {
                        let port = process
                            .debug_control_port
                            .load(std::sync::atomic::Ordering::Acquire);
                        (port != 0 && process.ports.has_send(port)).then_some(port)
                    }
                    // The CoreAnimation render server is a task special port on
                    // iOS (index in a QuartzCore global). Serve our local
                    // transport stub so the guest can connect and emit
                    // DisplayLists for the custom Metal shell to render.
                    9 => process
                        .bootstrap_namespace
                        .get_service_by_name("com.apple.coreanimation.render-server")
                        .and_then(|svc| svc.bootstrap_port(process)),
                    _ => return None,
                };
                if (a[6] as u32) < 40 {
                    return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
                }
                let Some(service) = service else {
                    return Some(MigReply::Status(MACH_SEND_INVALID_DEST));
                };
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_word(&mut reply, 28, service);
                MigEncoder::write_word(&mut reply, 32, 0);
                MigEncoder::write_word(&mut reply, 36, 17 << 16); // MOVE_SEND port descriptor
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: true,
                })
            }
            3410 => {
                if request.size != 52
                    || request.word(24)? != 1
                    || request.word(28)? & 0x0fff_ffff == 0
                    || (request.word(36)? >> 16) & 0xff != 19 // COPY_SEND
                    || request.word(36)? >> 24 != 0 // MACH_MSG_PORT_DESCRIPTOR
                    || !request.has_ndr_at(40)
                    || request.word(48)? != 10
                {
                    return None;
                }
                let port = request.word(28)? & 0x0fff_ffff;
                if !process.ports.has_send(port) {
                    return Some(MigReply::Status(MACH_SEND_INVALID_DEST));
                }
                if (a[6] as u32) < 36 {
                    return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
                }
                process
                    .debug_control_port
                    .store(port, std::sync::atomic::Ordering::Release);
                let mut reply = [0u8; 72];
                reply[24..32].copy_from_slice(&NDR);
                MigEncoder::write_word(&mut reply, 32, 0);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 36,
                    complex: false,
                })
            }
            3418 => {
                if request.size != 40 || !request.has_ndr_at(24) {
                    return None;
                }
                let Some(service) = semaphore_service(process) else {
                    return Some(MigReply::Status(MACH_SEND_INVALID_DEST));
                };
                let size = 40;
                if (a[6] as u32) < size {
                    return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
                }
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_word(&mut reply, 28, service);
                MigEncoder::write_word(&mut reply, 32, 0);
                MigEncoder::write_word(&mut reply, 36, 17 << 16);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: size as usize,
                    complex: true,
                })
            }
            8000 => {
                if request.size < 36 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                let count = request.word(32)? as usize;
                if count > 64 || request.size != 36 + count * 16 {
                    return None;
                }
                if (a[6] as u32) < 36 {
                    return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
                }
                let mut reply = [0u8; 72];
                reply[24..32].copy_from_slice(&NDR);
                MigEncoder::write_word(
                    &mut reply,
                    32,
                    process.restartable.register(&request.raw[36..request.size]),
                );
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 36,
                    complex: false,
                })
            }
            8001 => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                if (a[6] as u32) < 36 {
                    return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
                }
                let mut reply = [0u8; 72];
                reply[24..32].copy_from_slice(&NDR);
                MigEncoder::write_word(&mut reply, 32, 0);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 36,
                    complex: false,
                })
            }
            _ => None,
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_thread_times_info_uses_the_four_word_reply_layout() {
        let process = Process::new(42, 1, 99);
        let mut bytes = [0u8; 40];
        bytes[0..4].copy_from_slice(&0x1513u32.to_le_bytes());
        bytes[8..12].copy_from_slice(&0x103u32.to_le_bytes());
        bytes[12..16].copy_from_slice(&0x203u32.to_le_bytes());
        bytes[20..24].copy_from_slice(&3405u32.to_le_bytes());
        bytes[24..32].copy_from_slice(&NDR);
        bytes[32..36].copy_from_slice(&3u32.to_le_bytes());
        bytes[36..40].copy_from_slice(&4u32.to_le_bytes());
        let request = MachMessage::parse(&bytes).unwrap();
        let frame = TrapFrame {
            number: -47,
            arguments: [0, 0, 0, 0, 0, 0, 56, 0],
            ..Default::default()
        };
        let Some(MigReply::Buffer { bytes, size, complex }) =
            TaskSubsystem.dispatch(&process, &frame, &request)
        else {
            panic!("missing task thread times reply");
        };
        assert_eq!(size, 56);
        assert!(!complex);
        assert_eq!(u32::from_le_bytes(bytes[32..36].try_into().unwrap()), 0);
        assert_eq!(u32::from_le_bytes(bytes[36..40].try_into().unwrap()), 4);
        assert!(bytes[40..56].iter().all(|byte| *byte == 0));
    }

    #[test]
    fn task_basic_info_32_uses_the_seven_word_reply_layout() {
        let process = Process::new(42, 1, 99);
        let mut bytes = [0u8; 40];
        bytes[0..4].copy_from_slice(&0x1513u32.to_le_bytes());
        bytes[8..12].copy_from_slice(&0x103u32.to_le_bytes());
        bytes[12..16].copy_from_slice(&0x203u32.to_le_bytes());
        bytes[20..24].copy_from_slice(&3405u32.to_le_bytes());
        bytes[24..32].copy_from_slice(&NDR);
        bytes[32..36].copy_from_slice(&4u32.to_le_bytes());
        bytes[36..40].copy_from_slice(&7u32.to_le_bytes());
        let request = MachMessage::parse(&bytes).unwrap();
        let frame = TrapFrame {
            number: -47,
            arguments: [0, 0, 0, 0, 0, 0, 68, 0],
            ..Default::default()
        };
        let Some(MigReply::Buffer { bytes, size, complex }) =
            TaskSubsystem.dispatch(&process, &frame, &request)
        else {
            panic!("missing task basic info reply");
        };
        assert_eq!(size, 68);
        assert!(!complex);
        assert_eq!(u32::from_le_bytes(bytes[32..36].try_into().unwrap()), 0);
        assert_eq!(u32::from_le_bytes(bytes[36..40].try_into().unwrap()), 7);
        assert!(bytes[40..68].iter().all(|byte| *byte == 0));
    }
}
