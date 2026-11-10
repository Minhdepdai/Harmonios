use crate::darwin::{Process, TrapFrame};
use crate::mig::encoder::MigEncoder;
use crate::mig::message::{MachMessage, MigReply, MACH_SEND_INVALID_DEST, NDR};
use crate::mig::registry::MigSubsystem;

pub struct VmSubsystem;

impl MigSubsystem for VmSubsystem {
    fn subsystem_id(&self) -> u32 {
        4800
    }

    fn can_handle(&self, id: u32) -> bool {
        matches!(id, 4807 | 4811 | 4813 | 4829)
    }

    fn dispatch(
        &self,
        process: &Process,
        _frame: &TrapFrame,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        if request.remote != 0x103 {
            return None;
        }
        match request.id {
            4807 => {
                if request.size != 56 {
                    return None;
                }
                let src = request.quad(32)?;
                let size = request.quad(40)?;
                let dst = request.quad(48)?;
                let error = if size == 0 {
                    0
                } else if size > 64 * 1024 * 1024 {
                    1
                } else if let (Some(read), Some(write)) = (process.copy_in, process.copy_out) {
                    let mut buf = vec![0u8; size as usize];
                    let r1 = unsafe {
                        read(
                            process.host_context,
                            src,
                            buf.as_mut_ptr(),
                            size as usize,
                        )
                    };
                    let r2 = if r1 == 0 {
                        unsafe {
                            write(
                                process.host_context,
                                dst,
                                buf.as_ptr(),
                                size as usize,
                            )
                        }
                    } else {
                        1
                    };
                    if r1 == 0 && r2 == 0 {
                        0
                    } else {
                        1
                    }
                } else {
                    1
                };
                let mut reply = [0u8; 72];
                reply[24..32].copy_from_slice(&NDR);
                MigEncoder::write_word(&mut reply, 32, error);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 36,
                    complex: false,
                })
            }
            4811 => {
                if request.size != 100 || !request.is_complex() || request.word(24)? != 1 {
                    return None;
                }
                let size = request.quad(56)?;
                if size == 0 {
                    let mut reply = [0u8; 72];
                    reply[24..32].copy_from_slice(&NDR);
                    MigEncoder::write_word(&mut reply, 32, 4);
                    return Some(MigReply::Buffer {
                        bytes: reply,
                        size: 36,
                        complex: false,
                    });
                }
                if request.word(28)? != 0 {
                    return None;
                }
                let Some(map) = process.vm_map else {
                    return Some(MigReply::Status(MACH_SEND_INVALID_DEST));
                };
                let mut address = request.quad(48)?;
                let mask = request.quad(64)?;
                let flags = request.word(72)?;
                let current_protection = request.word(88)?;
                let maximum_protection = request.word(92)?;
                if current_protection & !maximum_protection != 0 {
                    return None;
                }
                let error = unsafe {
                    map(
                        process.host_context,
                        &mut address,
                        size,
                        mask,
                        flags,
                        current_protection,
                    )
                };
                let mut reply = [0u8; 72];
                reply[24..32].copy_from_slice(&NDR);
                MigEncoder::write_word(&mut reply, 32, error);
                let size = if error == 0 {
                    reply[36..44].copy_from_slice(&address.to_le_bytes());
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
            4813 => {
                if request.size != 92
                    || !request.is_complex()
                    || request.word(24)? != 1
                    || request.word(28)? != 0x103
                    || request.word(32)? != 0
                    || request.word(36)? != 19 << 16
                    || !request.has_ndr_at(40)
                {
                    return None;
                }
                let Some(remap) = process.vm_remap else {
                    return Some(MigReply::Status(MACH_SEND_INVALID_DEST));
                };
                let mut address = request.quad(48)?;
                let mut current = 0;
                let mut maximum = 0;
                let error = unsafe {
                    remap(
                        process.host_context,
                        &mut address,
                        request.quad(56)?,
                        request.quad(64)?,
                        request.word(72)?,
                        request.quad(76)?,
                        request.word(84)?,
                        &mut current,
                        &mut maximum,
                        request.word(88)?,
                    )
                };
                let mut reply = [0u8; 72];
                reply[24..32].copy_from_slice(&NDR);
                MigEncoder::write_word(&mut reply, 32, error);
                let size = if error == 0 {
                    reply[36..44].copy_from_slice(&address.to_le_bytes());
                    MigEncoder::write_word(&mut reply, 44, current);
                    MigEncoder::write_word(&mut reply, 48, maximum);
                    52
                } else {
                    36
                };
                Some(MigReply::Buffer {
                    bytes: reply,
                    size,
                    complex: false,
                })
            }
            4829 => {
                if request.size != 80 || request.is_complex() || !request.has_ndr_at(24) {
                    return None;
                }
                let Some(reallocate) = process.vm_reallocate else {
                    return Some(MigReply::Status(MACH_SEND_INVALID_DEST));
                };
                let source = request.quad(32)?;
                let source_size = request.quad(40)?;
                let mut destination = request.quad(48)?;
                let error = unsafe {
                    reallocate(
                        process.host_context,
                        source,
                        source_size,
                        &mut destination,
                        request.quad(56)?,
                        request.quad(64)?,
                        request.word(72)?,
                        request.word(76)?,
                    )
                };
                let mut reply = [0u8; 72];
                reply[24..32].copy_from_slice(&NDR);
                MigEncoder::write_word(&mut reply, 32, error);
                let size = if error == 0 {
                    reply[36..44].copy_from_slice(&destination.to_le_bytes());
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
            _ => None,
        }
    }
}
