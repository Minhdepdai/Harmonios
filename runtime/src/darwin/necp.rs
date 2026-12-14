//! XNU Network Extension Control Policy (NECP) syscall emulation.
//!
//! Emulates `necp_open` (501) and `necp_client_action` (502) so Apple's
//! `Network.framework` (`NWPathMonitor`, `NWPathEvaluator`) and
//! `SystemConfiguration.framework` (`SCNetworkReachability`) report a real
//! satisfied Wi-Fi (`en0`) path across all iOS apps.

use std::collections::HashMap;
use std::sync::Mutex;

use super::abi::Errno;
use super::{Process, TrapFrame};

fn copy_in_guest(process: &Process, addr: u64, out: &mut [u8]) -> bool {
    let Some(copy_in) = process.copy_in else {
        return false;
    };
    unsafe { copy_in(process.host_context, addr, out.as_mut_ptr(), out.len()) == 0 }
}

fn copy_out_guest(process: &Process, addr: u64, data: &[u8]) -> bool {
    let Some(copy_out) = process.copy_out else {
        return false;
    };
    unsafe { copy_out(process.host_context, addr, data.as_ptr(), data.len()) == 0 }
}

const NECP_FD_BASE: u32 = 0x4e45_0000;
const NECP_MAX_FDS: u32 = 256;

// XNU bsd/net/necp.h client actions
const NECP_CLIENT_ACTION_ADD: u32 = 1;
const NECP_CLIENT_ACTION_REMOVE: u32 = 2;
const NECP_CLIENT_ACTION_COPY_PARAMETERS: u32 = 3;
const NECP_CLIENT_ACTION_COPY_RESULT: u32 = 4;
const NECP_CLIENT_ACTION_COPY_LIST: u32 = 5;
const NECP_CLIENT_ACTION_REQUEST_NEXUS_INSTANCE: u32 = 6;
const NECP_CLIENT_ACTION_AGENT: u32 = 7;
const NECP_CLIENT_ACTION_COPY_INTERFACE: u32 = 9;
const NECP_CLIENT_ACTION_COPY_ROUTE_STATISTICS: u32 = 11;
const NECP_CLIENT_ACTION_AGENT_USE: u32 = 12;
const NECP_CLIENT_ACTION_MAP_SYSCTLS: u32 = 13;
const NECP_CLIENT_ACTION_UPDATE_CACHE: u32 = 14;
const NECP_CLIENT_ACTION_COPY_CLIENT_UPDATE: u32 = 15;
const NECP_CLIENT_ACTION_COPY_UPDATED_RESULT: u32 = 16;
const NECP_CLIENT_ACTION_ADD_FLOW: u32 = 17;
const NECP_CLIENT_ACTION_REMOVE_FLOW: u32 = 18;
const NECP_CLIENT_ACTION_CLAIM: u32 = 19;
const NECP_CLIENT_ACTION_SIGN: u32 = 20;
const NECP_CLIENT_ACTION_GET_INTERFACE_ADDRESS: u32 = 21;

// XNU bsd/net/necp.h result TLV types
const NECP_CLIENT_RESULT_POLICY_RESULT: u8 = 2;
const NECP_CLIENT_RESULT_INTERFACE_INDEX: u8 = 5;
const NECP_CLIENT_RESULT_FLAGS: u8 = 7;
const NECP_CLIENT_RESULT_INTERFACE: u8 = 8;

// Policy / flag constants
const NECP_KERNEL_POLICY_RESULT_PASS: u32 = 1;
const NECP_CLIENT_RESULT_FLAG_HAS_IPV4: u32 = 0x0004;
const NECP_CLIENT_RESULT_FLAG_HAS_IPV6: u32 = 0x0008;
const NECP_CLIENT_RESULT_FLAG_SATISFIED: u32 = 0x0020;

// Interface details constants (en0 Wi-Fi)
const IFRTYPE_FUNCTIONAL_WIFI_INFRA: u32 = 2;
const NECP_INTERFACE_FLAG_SUPPORTS_MULTICAST: u32 = 0x0200;
const NECP_INTERFACE_FLAG_HAS_DNS: u32 = 0x0400;

#[derive(Default)]
struct NecpFdState {
    clients: HashMap<[u8; 16], bool>, // client_uuid -> has_unread_result
}

#[derive(Default)]
struct Inner {
    fds: HashMap<u32, NecpFdState>,
    next_slot: u32,
    next_uuid_seq: u64,
}

#[derive(Default)]
pub(crate) struct State {
    inner: Mutex<Inner>,
}

impl State {
    pub(crate) fn open(&self) -> Option<u32> {
        let mut inner = self.inner.lock().ok()?;
        for _ in 0..NECP_MAX_FDS {
            let slot = inner.next_slot % NECP_MAX_FDS;
            inner.next_slot = inner.next_slot.wrapping_add(1);
            let fd = NECP_FD_BASE + slot;
            if let std::collections::hash_map::Entry::Vacant(slot) = inner.fds.entry(fd) {
                slot.insert(NecpFdState::default());
                return Some(fd);
            }
        }
        None
    }

    pub(crate) fn contains(&self, fd: u32) -> bool {
        if !(NECP_FD_BASE..NECP_FD_BASE + NECP_MAX_FDS).contains(&fd) {
            return false;
        }
        self.inner
            .lock()
            .map(|inner| inner.fds.contains_key(&fd))
            .unwrap_or(false)
    }

    pub(crate) fn close(&self, fd: u32) -> bool {
        if !(NECP_FD_BASE..NECP_FD_BASE + NECP_MAX_FDS).contains(&fd) {
            return false;
        }
        self.inner
            .lock()
            .map(|mut inner| inner.fds.remove(&fd).is_some())
            .unwrap_or(false)
    }

    pub(crate) fn poll_readable(&self, fd: u32) -> Option<u64> {
        let inner = self.inner.lock().ok()?;
        let state = inner.fds.get(&fd)?;
        if state.clients.values().any(|&unread| unread) {
            Some(1)
        } else {
            None
        }
    }
}

fn push_tlv(out: &mut Vec<u8>, kind: u8, payload: &[u8]) {
    out.push(kind);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
}

fn build_satisfied_wifi_result() -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    push_tlv(
        &mut out,
        NECP_CLIENT_RESULT_POLICY_RESULT,
        &NECP_KERNEL_POLICY_RESULT_PASS.to_le_bytes(),
    );
    push_tlv(&mut out, NECP_CLIENT_RESULT_INTERFACE_INDEX, &1u32.to_le_bytes());
    let flags = NECP_CLIENT_RESULT_FLAG_SATISFIED
        | NECP_CLIENT_RESULT_FLAG_HAS_IPV4
        | NECP_CLIENT_RESULT_FLAG_HAS_IPV6;
    push_tlv(&mut out, NECP_CLIENT_RESULT_FLAGS, &flags.to_le_bytes());
    let mut iface = [0u8; 8];
    iface[0..4].copy_from_slice(&1u32.to_le_bytes()); // generation
    iface[4..8].copy_from_slice(&1u32.to_le_bytes()); // index = 1 (en0)
    push_tlv(&mut out, NECP_CLIENT_RESULT_INTERFACE, &iface);
    out
}

/// Build `struct necp_interface_details` matching XNU `bsd/net/necp.h` (ARM64).
fn build_wifi_interface_details() -> Vec<u8> {
    // Layout (packed/natural on arm64):
    //   char name[16]                      @ 0..16
    //   u32 index                          @ 16..20
    //   u32 generation                     @ 20..24
    //   u32 functional_type                @ 24..28
    //   u32 delegate_index                 @ 28..32
    //   u32 flags                          @ 32..36
    //   u32 mtu                            @ 36..40
    //   necp_interface_signature ipv4 (21) @ 40..61
    //   necp_interface_signature ipv6 (21) @ 61..82
    //   padding (2)                        @ 82..84
    //   u32 ipv4_netmask                   @ 84..88
    //   u32 ipv4_broadcast                 @ 88..92
    //   u32 tso_max_segment_size_v4        @ 92..96
    //   u32 tso_max_segment_size_v6        @ 96..100
    //   u32 hwcsum_flags                   @ 100..104
    //   u8  radio_type + pad               @ 104..108
    let mut buf = vec![0u8; 160];
    buf[0..3].copy_from_slice(b"en0");
    buf[16..20].copy_from_slice(&1u32.to_le_bytes()); // index
    buf[20..24].copy_from_slice(&1u32.to_le_bytes()); // generation
    buf[24..28].copy_from_slice(&IFRTYPE_FUNCTIONAL_WIFI_INFRA.to_le_bytes());
    buf[28..32].copy_from_slice(&0u32.to_le_bytes()); // delegate_index
    let flags = NECP_INTERFACE_FLAG_HAS_DNS | NECP_INTERFACE_FLAG_SUPPORTS_MULTICAST;
    buf[32..36].copy_from_slice(&flags.to_le_bytes());
    buf[36..40].copy_from_slice(&1500u32.to_le_bytes()); // mtu
    buf[84..88].copy_from_slice(&0x00ff_ffffu32.to_le_bytes()); // 255.255.255.0
    buf[88..92].copy_from_slice(&0xff00_a8c0u32.to_le_bytes()); // 192.168.0.255
    buf
}

pub(crate) fn open(process: &Process, frame: &mut TrapFrame) -> bool {
    match process.necp.open() {
        Some(fd) => process.complete_bsd_ok(frame, u64::from(fd)),
        None => process.complete_bsd_errno(frame, Errno::Emfile),
    }
}

pub(crate) fn client_action(process: &Process, frame: &mut TrapFrame) -> bool {
    let fd = frame.arguments[0] as u32;
    let action = frame.arguments[1] as u32;
    let client_id_addr = frame.arguments[2];
    let client_id_len = frame.arguments[3] as usize;
    let buffer_addr = frame.arguments[4];
    let buffer_size = frame.arguments[5] as usize;

    if !process.necp.contains(fd) {
        return process.complete_bsd_errno(frame, Errno::Ebadf);
    }

    match action {
        NECP_CLIENT_ACTION_ADD => {
            if client_id_addr == 0 || client_id_len != 16 {
                return process.complete_bsd_errno(frame, Errno::Einval);
            }
            let Ok(mut inner) = process.necp.inner.lock() else {
                return process.complete_bsd_errno(frame, Errno::Eagain);
            };
            inner.next_uuid_seq = inner.next_uuid_seq.wrapping_add(1);
            let seq = inner.next_uuid_seq;
            let mut uuid = [0u8; 16];
            uuid[0..8].copy_from_slice(&0x484d_4e45_4350_0001u64.to_le_bytes());
            uuid[8..16].copy_from_slice(&seq.to_le_bytes());
            if let Some(state) = inner.fds.get_mut(&fd) {
                state.clients.insert(uuid, true);
            }
            drop(inner);
            if !copy_out_guest(process, client_id_addr, &uuid) {
                return process.complete_bsd_errno(frame, Errno::Efault);
            }
            process.complete_bsd_ok(frame, 0)
        }
        NECP_CLIENT_ACTION_REMOVE => {
            if client_id_addr != 0 && client_id_len == 16 {
                let mut uuid = [0u8; 16];
                if copy_in_guest(process, client_id_addr, &mut uuid) {
                    if let Ok(mut inner) = process.necp.inner.lock() {
                        if let Some(state) = inner.fds.get_mut(&fd) {
                            state.clients.remove(&uuid);
                        }
                    }
                }
            }
            process.complete_bsd_ok(frame, 0)
        }
        NECP_CLIENT_ACTION_COPY_RESULT | NECP_CLIENT_ACTION_COPY_UPDATED_RESULT => {
            if client_id_addr == 0 || client_id_len != 16 {
                return process.complete_bsd_errno(frame, Errno::Einval);
            }
            let mut uuid = [0u8; 16];
            if !copy_in_guest(process, client_id_addr, &mut uuid) {
                return process.complete_bsd_errno(frame, Errno::Efault);
            }
            if uuid == [0u8; 16] {
                let matched_uuid = process
                    .necp
                    .inner
                    .lock()
                    .ok()
                    .and_then(|mut inner| {
                        let state = inner.fds.get_mut(&fd)?;
                        let (&client_uuid, unread) =
                            state.clients.iter_mut().find(|(_, u)| **u)?;
                        *unread = false;
                        Some(client_uuid)
                    });
                let Some(matched_uuid) = matched_uuid else {
                    return process.complete_bsd_errno(frame, Errno::Enoent);
                };
                if !copy_out_guest(process, client_id_addr, &matched_uuid) {
                    return process.complete_bsd_errno(frame, Errno::Efault);
                }
            } else {
                let Ok(mut inner) = process.necp.inner.lock() else {
                    return process.complete_bsd_errno(frame, Errno::Eagain);
                };
                let Some(state) = inner.fds.get_mut(&fd) else {
                    return process.complete_bsd_errno(frame, Errno::Ebadf);
                };
                let Some(unread) = state.clients.get_mut(&uuid) else {
                    return process.complete_bsd_errno(frame, Errno::Enoent);
                };
                if action == NECP_CLIENT_ACTION_COPY_UPDATED_RESULT && !*unread {
                    return process.complete_bsd_ok(frame, 0);
                }
                *unread = false;
            }
            let result = build_satisfied_wifi_result();
            if buffer_addr == 0 || buffer_size < result.len() {
                return process.complete_bsd_errno(frame, Errno::Einval);
            }
            if !copy_out_guest(process, buffer_addr, &result) {
                return process.complete_bsd_errno(frame, Errno::Efault);
            }
            process.complete_bsd_ok(frame, result.len() as u64)
        }
        NECP_CLIENT_ACTION_COPY_LIST => {
            let uuids: Vec<[u8; 16]> = process
                .necp
                .inner
                .lock()
                .ok()
                .and_then(|inner| inner.fds.get(&fd).map(|s| s.clients.keys().copied().collect()))
                .unwrap_or_default();
            let mut out = Vec::with_capacity(4 + uuids.len() * 16);
            out.extend_from_slice(&(uuids.len() as u32).to_le_bytes());
            for u in uuids {
                out.extend_from_slice(&u);
            }
            if buffer_addr == 0 || buffer_size < out.len() {
                return process.complete_bsd_errno(frame, Errno::Einval);
            }
            if !copy_out_guest(process, buffer_addr, &out) {
                return process.complete_bsd_errno(frame, Errno::Efault);
            }
            process.complete_bsd_ok(frame, out.len() as u64)
        }
        NECP_CLIENT_ACTION_COPY_INTERFACE => {
            let details = build_wifi_interface_details();
            let copy_len = buffer_size.min(details.len());
            if buffer_addr == 0 || copy_len == 0 {
                return process.complete_bsd_errno(frame, Errno::Einval);
            }
            if !copy_out_guest(process, buffer_addr, &details[..copy_len]) {
                return process.complete_bsd_errno(frame, Errno::Efault);
            }
            process.complete_bsd_ok(frame, copy_len as u64)
        }
        NECP_CLIENT_ACTION_COPY_CLIENT_UPDATE => {
            if let Ok(mut inner) = process.necp.inner.lock() {
                if let Some(state) = inner.fds.get_mut(&fd) {
                    for unread in state.clients.values_mut() {
                        *unread = false;
                    }
                }
            }
            // XNU necp_client_copy_client_update returns ENOENT when update_list
            // is empty; returning 0 causes Network.framework to loop forever.
            process.complete_bsd_errno(frame, Errno::Enoent)
        }
        NECP_CLIENT_ACTION_COPY_PARAMETERS
        | NECP_CLIENT_ACTION_CLAIM
        | NECP_CLIENT_ACTION_SIGN
        | NECP_CLIENT_ACTION_UPDATE_CACHE
        | NECP_CLIENT_ACTION_COPY_ROUTE_STATISTICS
        | NECP_CLIENT_ACTION_REMOVE_FLOW
        | NECP_CLIENT_ACTION_GET_INTERFACE_ADDRESS => process.complete_bsd_ok(frame, 0),
        NECP_CLIENT_ACTION_MAP_SYSCTLS => process.complete_bsd_errno(frame, Errno::Enotsup),
        NECP_CLIENT_ACTION_REQUEST_NEXUS_INSTANCE
        | NECP_CLIENT_ACTION_AGENT
        | NECP_CLIENT_ACTION_AGENT_USE
        | NECP_CLIENT_ACTION_ADD_FLOW => process.complete_bsd_errno(frame, Errno::Enoent),
        _ => process.complete_bsd_errno(frame, Errno::Enotsup),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn necp_open_and_close_tracks_fds() {
        let state = State::default();
        let fd = state.open().expect("open necp fd");
        assert!(state.contains(fd));
        assert!(state.poll_readable(fd).is_none());
        assert!(state.close(fd));
        assert!(!state.contains(fd));
    }

    #[test]
    fn satisfied_wifi_result_encodes_expected_tlvs() {
        let bytes = build_satisfied_wifi_result();
        // TLV 1: POLICY_RESULT = PASS (1)
        assert_eq!(bytes[0], NECP_CLIENT_RESULT_POLICY_RESULT);
        assert_eq!(u32::from_le_bytes(bytes[1..5].try_into().unwrap()), 4);
        assert_eq!(
            u32::from_le_bytes(bytes[5..9].try_into().unwrap()),
            NECP_KERNEL_POLICY_RESULT_PASS
        );
        // TLV 2: INTERFACE_INDEX = 1
        assert_eq!(bytes[9], NECP_CLIENT_RESULT_INTERFACE_INDEX);
        assert_eq!(u32::from_le_bytes(bytes[14..18].try_into().unwrap()), 1);
        // TLV 3: FLAGS includes SATISFIED | HAS_IPV4 | HAS_IPV6
        assert_eq!(bytes[18], NECP_CLIENT_RESULT_FLAGS);
        let flags = u32::from_le_bytes(bytes[23..27].try_into().unwrap());
        assert_ne!(flags & NECP_CLIENT_RESULT_FLAG_SATISFIED, 0);
        assert_ne!(flags & NECP_CLIENT_RESULT_FLAG_HAS_IPV4, 0);
        assert_ne!(flags & NECP_CLIENT_RESULT_FLAG_HAS_IPV6, 0);
        // TLV 4: INTERFACE (gen=1, index=1)
        assert_eq!(bytes[27], NECP_CLIENT_RESULT_INTERFACE);
        assert_eq!(u32::from_le_bytes(bytes[28..32].try_into().unwrap()), 8);
        assert_eq!(u32::from_le_bytes(bytes[32..36].try_into().unwrap()), 1);
        assert_eq!(u32::from_le_bytes(bytes[36..40].try_into().unwrap()), 1);
    }

    #[test]
    fn wifi_interface_details_names_en0_and_wifi_type() {
        let details = build_wifi_interface_details();
        assert_eq!(&details[0..4], b"en0\0");
        assert_eq!(u32::from_le_bytes(details[16..20].try_into().unwrap()), 1);
        assert_eq!(
            u32::from_le_bytes(details[24..28].try_into().unwrap()),
            IFRTYPE_FUNCTIONAL_WIFI_INFRA
        );
        let flags = u32::from_le_bytes(details[32..36].try_into().unwrap());
        assert_ne!(flags & NECP_INTERFACE_FLAG_HAS_DNS, 0);
    }

    #[test]
    fn copy_client_update_clears_unread_readability() {
        let process = Process::new(1, 0, 2);
        let fd = process.necp.open().expect("open necp fd");
        {
            let mut inner = process.necp.inner.lock().unwrap();
            inner.fds.get_mut(&fd).unwrap().clients.insert([1u8; 16], true);
        }
        assert_eq!(process.necp.poll_readable(fd), Some(1));
        let mut frame = TrapFrame {
            number: 502,
            arguments: [fd as u64, NECP_CLIENT_ACTION_COPY_CLIENT_UPDATE as u64, 0, 0, 0, 0, 0, 0],
            ..Default::default()
        };
        assert!(client_action(&process, &mut frame));
        assert_eq!(frame.result[0], Errno::Enoent as u64);
        assert_eq!(process.necp.poll_readable(fd), None);
    }

    unsafe extern "C" fn test_copy_in(
        _ctx: *const core::ffi::c_void,
        src: u64,
        dst: *mut u8,
        len: usize,
    ) -> u32 {
        std::ptr::copy_nonoverlapping(src as *const u8, dst, len);
        0
    }

    unsafe extern "C" fn test_copy_out(
        _ctx: *const core::ffi::c_void,
        dst: u64,
        src: *const u8,
        len: usize,
    ) -> u32 {
        std::ptr::copy_nonoverlapping(src, dst as *mut u8, len);
        0
    }

    #[test]
    fn copy_updated_result_wildcard_and_unknown_uuid_return_enoent_when_drained() {
        let mut process = Process::new(1, 0, 2);
        process.copy_in = Some(test_copy_in);
        process.copy_out = Some(test_copy_out);
        let fd = process.necp.open().expect("open necp fd");
        let added_uuid = [0x42u8; 16];
        {
            let mut inner = process.necp.inner.lock().unwrap();
            inner.fds.get_mut(&fd).unwrap().clients.insert(added_uuid, true);
        }

        let mut wildcard = [0u8; 16];
        let mut out_buf = [0u8; 64];
        let mut frame = TrapFrame {
            number: 502,
            arguments: [
                fd as u64,
                NECP_CLIENT_ACTION_COPY_UPDATED_RESULT as u64,
                wildcard.as_mut_ptr() as u64,
                16,
                out_buf.as_mut_ptr() as u64,
                out_buf.len() as u64,
                0,
                0,
            ],
            ..Default::default()
        };
        assert!(client_action(&process, &mut frame));
        assert_eq!(frame.result[0], 40);
        assert_eq!(wildcard, added_uuid);

        // Second wildcard drain finds no unread client and must return ENOENT.
        wildcard = [0u8; 16];
        let mut drain_frame = TrapFrame {
            number: 502,
            arguments: [
                fd as u64,
                NECP_CLIENT_ACTION_COPY_UPDATED_RESULT as u64,
                wildcard.as_mut_ptr() as u64,
                16,
                out_buf.as_mut_ptr() as u64,
                out_buf.len() as u64,
                0,
                0,
            ],
            ..Default::default()
        };
        assert!(client_action(&process, &mut drain_frame));
        assert_eq!(drain_frame.result[0], Errno::Enoent as u64);

        // Unknown non-zero client_id also returns ENOENT instead of spinning.
        let mut unknown = [0x99u8; 16];
        let mut unknown_frame = TrapFrame {
            number: 502,
            arguments: [
                fd as u64,
                NECP_CLIENT_ACTION_COPY_UPDATED_RESULT as u64,
                unknown.as_mut_ptr() as u64,
                16,
                out_buf.as_mut_ptr() as u64,
                out_buf.len() as u64,
                0,
                0,
            ],
            ..Default::default()
        };
        assert!(client_action(&process, &mut unknown_frame));
        assert_eq!(unknown_frame.result[0], Errno::Enoent as u64);
    }
}
