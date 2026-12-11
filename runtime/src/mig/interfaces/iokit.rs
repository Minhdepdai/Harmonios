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
                IOKitRoutine::RegistryEntryFromPath
                    | IOKitRoutine::ServerVersion
                    | IOKitRoutine::ServiceGetMatchingServiceBin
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
        let a = frame.arguments;
        match IOKitRoutine::from_raw(request.id)? {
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
                if (a[6] as u32) < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let path = &request.raw[40..path_end - 1];
                let service =
                    if path == b"IODeviceTree:/arm-io/disp0" || path == b"IODeviceTree:/product" {
                        // /product is a real IOPlatformDevice registry entry, not
                        // an alias for an AGX or display service.
                        let Some(service) = io_registry_service(process) else {
                            return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                        };
                        service
                    } else {
                        0
                    };
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_port_descriptor(&mut reply, 28, service, PortDisposition::MoveSend);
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
                if (a[6] as u32) < size {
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
                if (a[6] as u32) < 40 {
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
                MigEncoder::write_port_descriptor(&mut reply, 28, service, PortDisposition::MoveSend);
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
                // io_registry_entry_get_property_bin_buf: plane string
                // (empty, single NUL, or named plane such as "IODeviceTree"),
                // then property name, search options, caller buffer and inout
                // capacity.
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
                    if (a[6] as u32) < 36 {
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
                    if (a[6] as u32) < 64 {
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
                        // Apple's native /product registry stores the CFString "P3".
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
        }
    }
}
