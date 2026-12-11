use crate::darwin::abi::{KernReturn, MachMsgReturn};
use crate::darwin::ipc::{io_display_service, io_registry_service};
use crate::darwin::{Process, TrapFrame};
use crate::mig::decoder::PortDisposition;
use crate::mig::encoder::MigEncoder;
use crate::mig::ids::{IOKitRoutine, IOReturn, MachMsgDescriptorType, MigSubsystemId};
use crate::mig::message::{MachMessage, MigReply};
use crate::mig::registry::MigSubsystem;

pub struct IOKitSubsystem;

impl MigSubsystem for IOKitSubsystem {
    fn subsystem_id(&self) -> u32 {
        MigSubsystemId::IOKit.raw()
    }

    fn can_handle(&self, id: u32) -> bool {
        matches!(
            IOKitRoutine::from_raw(id),
            Some(
                IOKitRoutine::ObjectGetClass
                    | IOKitRoutine::ObjectConformsTo
                    | IOKitRoutine::IteratorReset
                    | IOKitRoutine::RegistryEntryFromPath
                    | IOKitRoutine::RegistryEntryGetName
                    | IOKitRoutine::RegistryGetRootEntry
                    | IOKitRoutine::ObjectGetRetainCount
                    | IOKitRoutine::IteratorIsValid
                    | IOKitRoutine::RegistryEntryGetRegistryEntryId
                    | IOKitRoutine::ServerVersion
                    | IOKitRoutine::ServiceGetMatchingServiceBin
                    | IOKitRoutine::DeviceTreeEntryExistsWithName
                    | IOKitRoutine::RegistryEntryGetPropertyBinBuf
            )
        )
    }

    fn dispatch(
        &self,
        process: &Process,
        frame: &TrapFrame,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        let rcv_cap = frame.arguments[6] as u32;
        match IOKitRoutine::from_raw(request.id)? {
            IOKitRoutine::ObjectGetClass => {
                // io_object_get_class(object) -> io_name_t (128B inline cstring)
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                let class_name: &[u8] = if request.remote
                    == process
                        .io_display_service_port
                        .load(std::sync::atomic::Ordering::Acquire)
                {
                    b"AppleCLCD\0"
                } else {
                    b"IOPlatformExpertDevice\0"
                };
                let padded = (class_name.len() + 3) & !3;
                let size = 44 + padded;
                if rcv_cap < size as u32 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mut reply = vec![0u8; size];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, IOReturn::Success.code());
                MigEncoder::write_word(&mut reply, 36, 0);
                MigEncoder::write_word(&mut reply, 40, class_name.len() as u32);
                reply[44..44 + class_name.len()].copy_from_slice(class_name);
                Some(MigReply::LargeBuffer {
                    bytes: reply,
                    complex: false,
                })
            }
            IOKitRoutine::ObjectConformsTo => {
                if request.size < 44 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, IOReturn::Success.code());
                MigEncoder::write_word(&mut reply, 36, 0);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: false,
                })
            }
            IOKitRoutine::IteratorReset => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                if rcv_cap < 36 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                Some(MigReply::success_scalar(IOReturn::Success.code()))
            }
            IOKitRoutine::IteratorIsValid => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, IOReturn::Success.code());
                MigEncoder::write_word(&mut reply, 36, 1);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: false,
                })
            }
            IOKitRoutine::ObjectGetRetainCount => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, IOReturn::Success.code());
                MigEncoder::write_word(&mut reply, 36, 1);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: false,
                })
            }
            IOKitRoutine::RegistryGetRootEntry => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let Some(service) = io_registry_service(process) else {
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
            IOKitRoutine::RegistryEntryGetRegistryEntryId => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                if rcv_cap < 44 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, IOReturn::Success.code());
                MigEncoder::write_quad(&mut reply, 36, 0x1000_0000_u64 | u64::from(request.remote));
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 44,
                    complex: false,
                })
            }
            IOKitRoutine::DeviceTreeEntryExistsWithName => {
                if request.size < 44 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, IOReturn::Success.code());
                MigEncoder::write_word(&mut reply, 36, 0);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 40,
                    complex: false,
                })
            }
            IOKitRoutine::RegistryEntryFromPath => {
                if !(44..=552).contains(&request.size)
                    || !request.size.is_multiple_of(4)
                    || !request.has_ndr_at(24)
                    || request.word(32)? != 0
                {
                    return None;
                }
                let path_size = request.word(36)? as usize;
                let path_end = 40usize.checked_add(path_size)?;
                if !(2..=512).contains(&path_size)
                    || path_end > request.size
                    || (path_end + 3) & !3 != request.size
                    || request.raw[path_end - 1] != 0
                    || request.raw[40..path_end - 1].contains(&0)
                {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let path = &request.raw[40..path_end - 1];
                let service =
                    if path == b"IODeviceTree:/arm-io/disp0" || path == b"IODeviceTree:/product" {
                        let Some(service) = io_registry_service(process) else {
                            return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                        };
                        service
                    } else {
                        0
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
            IOKitRoutine::ServerVersion => {
                if request.size != 24 {
                    return None;
                }
                let size = 44;
                if rcv_cap < size {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
                MigEncoder::write_quad(&mut reply, 36, 20_210_810);
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: size as usize,
                    complex: false,
                })
            }
            IOKitRoutine::ServiceGetMatchingServiceBin => {
                if request.size < 40 || !request.size.is_multiple_of(4) {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let is_display = request.size == 80
                    && request
                        .raw
                        .windows(15)
                        .any(|window| window == b"IOProviderClass")
                    && request.raw.windows(9).any(|window| window == b"AppleCLCD");
                let service = if is_display {
                    let Some(service) = io_display_service(process) else {
                        return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                    };
                    service
                } else {
                    0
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
            IOKitRoutine::RegistryEntryGetPropertyBinBuf => {
                if request.size < 76 || !request.has_ndr_at(24) {
                    return None;
                }
                if request.word(32)? != 0 {
                    return None;
                }
                let plane_size = request.word(36)? as usize;
                if plane_size > 128 {
                    return None;
                }
                let plane_end = 40usize.checked_add(plane_size)?;
                if plane_end > request.size {
                    return None;
                }
                if plane_size > 0 && request.raw[plane_end - 1] != 0 {
                    return None;
                }
                let plane_padded = (plane_size.max(1) + 3) & !3;
                let name_header = 40usize.checked_add(plane_padded)?;
                if name_header.checked_add(8)? > request.size || request.word(name_header)? != 0 {
                    return None;
                }
                let name_size = request.word(name_header + 4)? as usize;
                let name_start = name_header + 8;
                let name_end = name_start.checked_add(name_size)?;
                let options_offset = (name_end + 3) & !3;
                let output_offset = options_offset.checked_add(4)?;
                let capacity_offset = output_offset.checked_add(8)?;
                if !(2..=128).contains(&name_size)
                    || name_end > request.size
                    || request.raw[name_end - 1] != 0
                    || request.raw[name_start..name_end - 1].contains(&0)
                    || capacity_offset + 8 != request.size
                {
                    return None;
                }
                let property = &request.raw[name_start..name_end - 1];
                if property != b"APTDevice"
                    && property != b"supports-apt"
                    && property != b"artwork-display-gamut"
                {
                    if rcv_cap < 36 {
                        return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                    }
                    let mut reply = [0u8; 72];
                    MigEncoder::write_ndr(&mut reply, 24);
                    MigEncoder::write_word(&mut reply, 32, IOReturn::NotFound.code());
                    Some(MigReply::Buffer {
                        bytes: reply,
                        size: 36,
                        complex: false,
                    })
                } else {
                    let value_size = match property {
                        b"supports-apt" => 8,
                        b"artwork-display-gamut" => 12,
                        _ => 16,
                    };
                    let output = request.quad(output_offset)?;
                    let capacity = request.quad(capacity_offset)?;
                    if output == 0 || capacity < value_size as u64 {
                        return None;
                    }
                    if rcv_cap < 64 {
                        return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                    }
                    let Some(write) = process.copy_out else {
                        return Some(MigReply::msg_status(MachMsgReturn::RcvInvalidData));
                    };
                    let mut value = [0u8; 16];
                    value[..4].copy_from_slice(&[0xd3, 0, 0, 0]);
                    if property == b"supports-apt" {
                        value[4..8].copy_from_slice(&0x8b00_0001u32.to_le_bytes());
                    } else if property == b"artwork-display-gamut" {
                        value[4..8].copy_from_slice(&0x8900_0002u32.to_le_bytes());
                        value[8..12].copy_from_slice(b"P3\0\0");
                    } else {
                        value[4..8].copy_from_slice(&0x8400_0040u32.to_le_bytes());
                        value[8..].copy_from_slice(&1u64.to_le_bytes());
                    }
                    if unsafe { write(process.host_context, output, value.as_ptr(), value_size) }
                        != 0
                    {
                        return Some(MigReply::msg_status(MachMsgReturn::RcvInvalidData));
                    }
                    let mut reply = [0u8; 72];
                    MigEncoder::write_word(&mut reply, 24, 1);
                    MigEncoder::write_word(&mut reply, 36, MachMsgDescriptorType::Ool.type_word());
                    MigEncoder::write_word(&mut reply, 40, 0);
                    MigEncoder::write_ndr(&mut reply, 44);
                    MigEncoder::write_quad(&mut reply, 52, value_size as u64);
                    MigEncoder::write_word(&mut reply, 60, 0);
                    Some(MigReply::Buffer {
                        bytes: reply,
                        size: 64,
                        complex: true,
                    })
                }
            }
            IOKitRoutine::RegistryEntryGetName => None,
            _ => None,
        }
    }
}
