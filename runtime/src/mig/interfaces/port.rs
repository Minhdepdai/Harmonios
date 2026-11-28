use crate::darwin::{Process, TrapFrame};
use crate::mig::encoder::MigEncoder;
use crate::mig::message::{MachMessage, MigReply, MACH_RCV_TOO_LARGE, NDR};
use crate::mig::registry::MigSubsystem;

pub struct PortSubsystem;

impl MigSubsystem for PortSubsystem {
    fn subsystem_id(&self) -> u32 {
        3200
    }

    fn can_handle(&self, id: u32) -> bool {
        matches!(
            id,
            3201 | 3205 | 3206 | 3214 | 3215 | 3218 | 3228 | 3229 | 3231 | 3232
        )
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
        if request.id == 3215 {
            // Layout checked against Apple MIG generated from mach_port.defs:
            // request=40; success=40 with one port descriptor and no NDR;
            // failure=36 with NDR/kern_return_t. See run_apple_mig_oracle.py.
            if request.size != 40 || request.is_complex() || !request.has_ndr_at(24) {
                if a[6] < 36 {
                    return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
                }
                return Some(MigReply::failure((-304i32) as u32));
            }
            if a[6] < 40 {
                return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
            }
            // Other dispositions need independent move/copy ownership rules.
            if request.word(36)? != 21 {
                return Some(MigReply::failure(46));
            }
            match process.ports.make_send_once(request.word(32)?) {
                Ok(name) => {
                    let mut bytes = [0u8; 72];
                    MigEncoder::write_word(&mut bytes, 24, 1);
                    MigEncoder::write_port_descriptor(&mut bytes, 28, name, 18);
                    Some(MigReply::Buffer {
                        bytes,
                        size: 40,
                        complex: true,
                    })
                }
                Err(error) => Some(MigReply::failure(error)),
            }
        } else if request.id == 3201 {
            if request.size < 36 || !request.has_ndr_at(24) || request.is_complex() {
                return None;
            }
            if (a[6] as u32) < 40 {
                return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
            }
            let port_name = request.word(32)?;
            let (ret_code, ptype) = match process.ports.port_type(port_name) {
                Ok(t) => (0, t),
                Err(err) => (err, 0),
            };
            let mut reply = [0u8; 72];
            reply[24..32].copy_from_slice(&NDR);
            MigEncoder::write_word(&mut reply, 32, ret_code);
            MigEncoder::write_word(&mut reply, 36, ptype);
            Some(MigReply::Buffer {
                bytes: reply,
                size: 40,
                complex: false,
            })
        } else if request.id == 3218 {
            if request.size < 44 || !request.has_ndr_at(24) || request.is_complex() {
                return None;
            }
            if (a[6] as u32) < 36 {
                return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
            }
            let count = request.word(40)? as usize;
            if count > 17 || request.size != 44 + 4 * count {
                return None;
            }
            let error = if request.word(36)? != 1 {
                4
            } else if count == 0 {
                5
            } else {
                process
                    .ports
                    .set_queue_limit(request.word(32)?, request.word(44)?)
                    .err()
                    .unwrap_or(0)
            };
            let mut reply = [0u8; 72];
            reply[24..32].copy_from_slice(&NDR);
            MigEncoder::write_word(&mut reply, 32, error);
            Some(MigReply::Buffer {
                bytes: reply,
                size: 36,
                complex: false,
            })
        } else if request.id == 3228 {
            if request.size < 36 || !request.has_ndr_at(24) || request.is_complex() {
                return None;
            }
            if (a[6] as u32) < 44 {
                return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
            }
            let port_name = request.word(32)?;
            let (ret_code, ctx) = match process.ports.get_context(port_name) {
                Ok(ctx) => (0, ctx),
                Err(err) => (err, 0),
            };
            let mut reply = [0u8; 72];
            reply[24..32].copy_from_slice(&NDR);
            MigEncoder::write_word(&mut reply, 32, ret_code);
            reply[36..44].copy_from_slice(&ctx.to_le_bytes());
            Some(MigReply::Buffer {
                bytes: reply,
                size: 44,
                complex: false,
            })
        } else if request.id == 3229 {
            if request.size < 48 || !request.has_ndr_at(24) || request.is_complex() {
                return None;
            }
            if (a[6] as u32) < 36 {
                return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
            }
            let port_name = request.word(32)?;
            let ctx = request.quad(40)?;
            let ret_code = process.ports.set_context(port_name, ctx);
            let mut reply = [0u8; 72];
            reply[24..32].copy_from_slice(&NDR);
            MigEncoder::write_word(&mut reply, 32, ret_code);
            Some(MigReply::Buffer {
                bytes: reply,
                size: 36,
                complex: false,
            })
        } else if request.id == 3232 {
            if request.size < 48 || !request.has_ndr_at(24) || request.is_complex() {
                return None;
            }
            if (a[6] as u32) < 36 {
                return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
            }
            let port_name = request.word(32)?;
            let delta = request.word(36)? as i32;
            let guard = request.quad(40)?;
            let ret_code = process.ports.destruct(port_name, delta, guard);
            let mut reply = [0u8; 72];
            reply[24..32].copy_from_slice(&NDR);
            MigEncoder::write_word(&mut reply, 32, ret_code);
            Some(MigReply::Buffer {
                bytes: reply,
                size: 36,
                complex: false,
            })
        } else if matches!(request.id, 3205 | 3206 | 3214 | 3231) {
            if request.size < 36 || !request.has_ndr_at(24) || request.is_complex() {
                return None;
            }
            if (a[6] as u32) < 36 {
                return Some(MigReply::Status(MACH_RCV_TOO_LARGE));
            }
            let mut reply = [0u8; 72];
            reply[24..32].copy_from_slice(&NDR);
            MigEncoder::write_word(&mut reply, 32, 0); // KERN_SUCCESS
            Some(MigReply::Buffer {
                bytes: reply,
                size: 36,
                complex: false,
            })
        } else {
            None
        }
    }
}
