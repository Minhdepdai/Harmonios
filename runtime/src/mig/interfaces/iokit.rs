use crate::darwin::abi::{KernReturn, MachMsgReturn};
use crate::darwin::ipc::{io_display_service, io_registry_service};
use crate::darwin::{Process, TrapFrame};
use crate::mig::decoder::PortDisposition;
use crate::mig::encoder::MigEncoder;
use crate::mig::ids::{IOKitRoutine, IOReturn, MachMsgDescriptorType, MigSubsystemId};
use crate::mig::message::{MachMessage, MigReply};
use crate::mig::registry::MigSubsystem;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};

fn client_service_map() -> &'static Mutex<HashMap<(usize, u32), u32>> {
    static MAP: OnceLock<Mutex<HashMap<(usize, u32), u32>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn process_key(process: &Process) -> usize {
    Arc::as_ptr(&process.vpm_inbox) as usize
}

pub struct IOKitSubsystem;

impl IOKitSubsystem {
    fn encode_cstring_reply(rcv_cap: u32, text: &[u8]) -> MigReply {
        let padded = (text.len() + 3) & !3;
        let size = 44 + padded;
        if rcv_cap < size as u32 {
            return MigReply::msg_status(MachMsgReturn::RcvTooLarge);
        }
        let mut reply = vec![0u8; size];
        MigEncoder::write_ndr(&mut reply, 24);
        MigEncoder::write_word(&mut reply, 32, IOReturn::Success.code());
        MigEncoder::write_word(&mut reply, 36, 0);
        MigEncoder::write_word(&mut reply, 40, text.len() as u32);
        reply[44..44 + text.len()].copy_from_slice(text);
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
        MigEncoder::write_word(&mut reply, 32, IOReturn::Success.code());
        MigEncoder::write_word(&mut reply, 36, value);
        MigReply::Buffer {
            bytes: reply,
            size: 40,
            complex: false,
        }
    }

    fn encode_status(rcv_cap: u32, status: IOReturn) -> MigReply {
        if rcv_cap < 36 {
            return MigReply::msg_status(MachMsgReturn::RcvTooLarge);
        }
        MigReply::success_scalar(status.code())
    }
}

impl MigSubsystem for IOKitSubsystem {
    fn subsystem_id(&self) -> u32 {
        MigSubsystemId::IOKit.raw()
    }

    fn can_handle(&self, id: u32) -> bool {
        IOKitRoutine::from_raw(id).is_some()
    }

    fn dispatch(
        &self,
        process: &Process,
        frame: &TrapFrame,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        let rcv_cap = frame.arguments[6] as u32;
        let is_display_port = request.remote != 0
            && request.remote == process.io_display_service_port.load(Ordering::Acquire);
        match IOKitRoutine::from_raw(request.id)? {
            IOKitRoutine::ObjectGetClass => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                let class_name: &[u8] = if is_display_port {
                    b"AppleCLCD\0"
                } else {
                    b"IOPlatformExpertDevice\0"
                };
                Some(Self::encode_cstring_reply(rcv_cap, class_name))
            }
            IOKitRoutine::ObjectConformsTo => {
                if request.size < 44 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                let name_len = request.word(36)? as usize;
                let conforms = if let Some(raw_name) = request.raw.get(40..40 + name_len) {
                    let trimmed = raw_name.strip_suffix(b"\0").unwrap_or(raw_name);
                    matches!(
                        trimmed,
                        b"OSObject" | b"IORegistryEntry" | b"IOService"
                    ) || (is_display_port && trimmed == b"AppleCLCD")
                        || (!is_display_port && trimmed == b"IOPlatformExpertDevice")
                } else {
                    false
                };
                Some(Self::encode_u32_reply(rcv_cap, u32::from(conforms)))
            }
            IOKitRoutine::IteratorNext => {
                Some(Self::encode_status(rcv_cap, IOReturn::NoDevice))
            }
            IOKitRoutine::IteratorReset => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                Some(Self::encode_status(rcv_cap, IOReturn::Success))
            }
            IOKitRoutine::IteratorIsValid => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                Some(Self::encode_u32_reply(rcv_cap, 1))
            }
            IOKitRoutine::ObjectGetRetainCount => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                Some(Self::encode_u32_reply(rcv_cap, 1))
            }
            IOKitRoutine::ObjectGetSuperclass => {
                if request.size < 44 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                Some(Self::encode_cstring_reply(rcv_cap, b"IOService\0"))
            }
            IOKitRoutine::ObjectGetBundleIdentifier => {
                if request.size < 44 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                Some(Self::encode_cstring_reply(
                    rcv_cap,
                    b"com.apple.iokit.IOPlatformFamily\0",
                ))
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
            IOKitRoutine::RegistryEntryGetName => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                let entry_name: &[u8] = if is_display_port {
                    b"disp0\0"
                } else {
                    b"product\0"
                };
                Some(Self::encode_cstring_reply(rcv_cap, entry_name))
            }
            IOKitRoutine::RegistryEntryGetNameInPlane => {
                if request.size < 44 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                let entry_name: &[u8] = if is_display_port {
                    b"disp0\0"
                } else {
                    b"product\0"
                };
                Some(Self::encode_cstring_reply(rcv_cap, entry_name))
            }
            IOKitRoutine::RegistryEntryGetLocationInPlane => {
                if request.size < 44 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                Some(Self::encode_cstring_reply(rcv_cap, b"0\0"))
            }
            IOKitRoutine::RegistryEntryGetPath => {
                if request.size < 44 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                let plane_len = request.word(36)? as usize;
                let plane_bytes = request
                    .raw
                    .get(40..40 + plane_len)
                    .map(|raw| {
                        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
                        &raw[..end]
                    })
                    .unwrap_or(b"");
                let plane = if plane_bytes.is_empty() {
                    b"IODeviceTree".as_slice()
                } else {
                    plane_bytes
                };
                let entry_path: &[u8] = if is_display_port {
                    b"arm-io/disp0"
                } else {
                    b"product"
                };
                let mut full_path = Vec::with_capacity(plane.len() + 2 + entry_path.len() + 1);
                full_path.extend_from_slice(plane);
                full_path.extend_from_slice(b":/");
                full_path.extend_from_slice(entry_path);
                full_path.push(0);
                Some(Self::encode_cstring_reply(rcv_cap, &full_path))
            }
            IOKitRoutine::RegistryEntryInPlane => {
                if request.size < 44 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                Some(Self::encode_u32_reply(rcv_cap, 1))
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
            IOKitRoutine::ServiceGetBusyState => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                Some(Self::encode_u32_reply(rcv_cap, 0))
            }
            IOKitRoutine::ServiceWaitQuiet | IOKitRoutine::ServiceWaitQuietWithOptions => {
                Some(Self::encode_status(rcv_cap, IOReturn::Success))
            }
            IOKitRoutine::ServiceGetState => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                if rcv_cap < 56 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mut reply = [0u8; 72];
                MigEncoder::write_ndr(&mut reply, 24);
                MigEncoder::write_word(&mut reply, 32, IOReturn::Success.code());
                MigEncoder::write_quad(&mut reply, 36, 0x3); // registered | matched
                MigEncoder::write_word(&mut reply, 44, 0); // busy_state
                MigEncoder::write_quad(&mut reply, 48, 0); // accumulated_busy_time
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 56,
                    complex: false,
                })
            }
            IOKitRoutine::ServiceMatchPropertyTable
            | IOKitRoutine::ServiceMatchPropertyTableOol
            | IOKitRoutine::ServiceMatchPropertyTableBin => {
                Some(Self::encode_u32_reply(rcv_cap, 0))
            }
            IOKitRoutine::ServiceOpenExtended => {
                if !request.is_complex() || request.size < 40 || request.word(24)? < 1 {
                    return None;
                }
                if rcv_cap < 52 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let Some(client) = process.ports.construct_send() else {
                    return Some(Self::encode_status(rcv_cap, IOReturn::NoResources));
                };
                process
                    .ports
                    .set_kobject(client, 28 /* IKOT_IOKIT_CONNECT */, u64::from(request.remote));
                process.iokit_open_count.fetch_add(1, Ordering::Relaxed);
                client_service_map()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert((process_key(process), client), request.remote);
                let mut reply = [0u8; 72];
                MigEncoder::write_word(&mut reply, 24, 1);
                MigEncoder::write_port_descriptor(
                    &mut reply,
                    28,
                    client,
                    PortDisposition::MoveSend,
                );
                MigEncoder::write_ndr(&mut reply, 40);
                MigEncoder::write_word(&mut reply, 48, IOReturn::Success.code());
                Some(MigReply::Buffer {
                    bytes: reply,
                    size: 52,
                    complex: true,
                })
            }
            IOKitRoutine::ConnectGetService => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                if rcv_cap < 40 {
                    return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                }
                let mapped_service = client_service_map()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&(process_key(process), request.remote))
                    .copied();
                let service = if let Some(svc) = mapped_service {
                    if !process.ports.acquire_send(svc) {
                        return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                    }
                    svc
                } else {
                    let Some(svc) = io_registry_service(process) else {
                        return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                    };
                    svc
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
            IOKitRoutine::ServiceClose => {
                if request.size != 24 || request.is_complex() {
                    return None;
                }
                client_service_map()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&(process_key(process), request.remote));
                Some(Self::encode_status(rcv_cap, IOReturn::Success))
            }
            IOKitRoutine::DeviceTreeEntryExistsWithName => {
                if request.size < 44 || !request.has_ndr_at(24) || request.is_complex() {
                    return None;
                }
                let name_len = request.word(36)? as usize;
                let exists = request
                    .raw
                    .get(40..40 + name_len)
                    .map(|raw| {
                        let s = raw.strip_suffix(b"\0").unwrap_or(raw);
                        s == b"product" || s == b"disp0" || s == b"arm-io"
                    })
                    .unwrap_or(false);
                Some(Self::encode_u32_reply(rcv_cap, u32::from(exists)))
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
                let value_size = match property {
                    b"supports-apt" => 8,
                    b"artwork-display-gamut" => 12,
                    b"APTDevice" => 16,
                    _ => return Some(Self::encode_status(rcv_cap, IOReturn::NotFound)),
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
                if unsafe { write(process.host_context, output, value.as_ptr(), value_size) } != 0 {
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
            IOKitRoutine::ServiceGetMatchingService
            | IOKitRoutine::ServiceGetMatchingServiceOol
            | IOKitRoutine::RegistryEntryFromPathOol
            | IOKitRoutine::RegistryEntryGetProperty
            | IOKitRoutine::RegistryEntryGetPropertyBytes
            | IOKitRoutine::RegistryEntryGetPropertyRecursively
            | IOKitRoutine::RegistryEntryGetPropertyBin
            | IOKitRoutine::RegistryEntryGetProperties
            | IOKitRoutine::RegistryEntryGetPropertiesBin
            | IOKitRoutine::RegistryEntryGetPropertiesBinBuf => {
                Some(Self::encode_status(rcv_cap, IOReturn::NotFound))
            }
            IOKitRoutine::ServiceGetMatchingServices
            | IOKitRoutine::ServiceGetMatchingServicesOol
            | IOKitRoutine::ServiceGetMatchingServicesBin
            | IOKitRoutine::RegistryCreateIterator
            | IOKitRoutine::RegistryIteratorEnterEntry
            | IOKitRoutine::RegistryIteratorExitEntry
            | IOKitRoutine::RegistryEntryGetChildIterator
            | IOKitRoutine::RegistryEntryGetParentIterator
            | IOKitRoutine::RegistryEntryCreateIterator
            | IOKitRoutine::RegistryEntryGetPathOol
            | IOKitRoutine::RegistryEntrySetProperties
            | IOKitRoutine::ConnectMapSharedMemory
            | IOKitRoutine::ConnectAddClient
            | IOKitRoutine::ConnectSetProperties
            | IOKitRoutine::ConnectGetNotificationSemaphore
            | IOKitRoutine::ConnectMapMemoryIntoTask
            | IOKitRoutine::ConnectUnmapMemoryFromTask
            | IOKitRoutine::ConnectMethod
            | IOKitRoutine::ConnectAsyncMethod
            | IOKitRoutine::ConnectMethodVarOutput
            | IOKitRoutine::ConnectSetNotificationPort
            | IOKitRoutine::ServiceAddNotification
            | IOKitRoutine::ServiceAddInterestNotification
            | IOKitRoutine::ServiceAddNotificationOol
            | IOKitRoutine::ServiceAddNotificationBin
            | IOKitRoutine::ServiceRequestProbe
            | IOKitRoutine::ServiceGetAuthorizationId
            | IOKitRoutine::ServiceSetAuthorizationId
            | IOKitRoutine::ServiceGetWaitInfo
            | IOKitRoutine::CatalogSendData
            | IOKitRoutine::CatalogTerminate
            | IOKitRoutine::CatalogGetData
            | IOKitRoutine::CatalogGetGenCount
            | IOKitRoutine::CatalogModuleLoaded
            | IOKitRoutine::CatalogReset => {
                Some(Self::encode_status(rcv_cap, IOReturn::Unsupported))
            }
        }
    }
}
