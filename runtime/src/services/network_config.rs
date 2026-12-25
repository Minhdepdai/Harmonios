//! Lightweight in-process Network Configuration & Reachability XPC service
//! for HarmoniOS standalone mode:
//! - `com.apple.SystemConfiguration.configd`
//! - `com.apple.SystemConfiguration.DNSConfiguration`
//! - `com.apple.SystemConfiguration.NetworkInformation`
//! - `com.apple.nehelper`
//! - `com.apple.networkd`
//! - `com.apple.mDNSResponder`
//! - `com.apple.dnssd.service`
//!
//! Synthesizes `SCNetworkReachability`, `en0` Wi-Fi interface state, IPv4
//! addressing, NECP path satisfaction, and DNS nameservers directly from
//! `crate::darwin::wifi` so iOS apps never stall or receive
//! `CONNECTION_INVALID` on network configuration queries.

use super::system_service::{MachServiceResult, SystemService, XpcMessage};
use crate::darwin::wifi::{
    self, WifiInterfaceInfo, EN0_IF_INDEX, EN0_MAC, IFRTYPE_FUNCTIONAL_WIFI_INFRA,
};
use crate::darwin::Process;
use crate::xpc::{XpcArrayValueBuilder, XpcDecoder, XpcReplyBuilder};
use std::sync::atomic::{AtomicU32, Ordering};

pub const NETWORK_CONFIG_SERVICE_NAMES: [&str; 7] = [
    "com.apple.SystemConfiguration.configd",
    "com.apple.SystemConfiguration.DNSConfiguration",
    "com.apple.SystemConfiguration.NetworkInformation",
    "com.apple.nehelper",
    "com.apple.networkd",
    "com.apple.mDNSResponder",
    "com.apple.dnssd.service",
];

/// `kSCNetworkReachabilityFlagsReachable` (`SystemConfiguration/SCNetworkReachability.h`).
pub const SC_NETWORK_REACHABILITY_FLAGS_REACHABLE: u64 = 1 << 1;

/// Apple `nw_path_status_t` values (`Network/path.h`).
pub const NW_PATH_STATUS_SATISFIED: i64 = 1;
pub const NW_PATH_STATUS_UNSATISFIED: i64 = 2;

fn format_ipv4(ip: [u8; 4]) -> String {
    format!("{}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3])
}

fn format_mac(mac: [u8; 6]) -> String {
    format!(
        "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
        mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NetworkQueryKind {
    Reachability,
    DnsConfig,
    NetworkInfo,
    PathStatus,
    ConfigSummary,
}

/// Lightweight in-process Mach/XPC responder for SystemConfiguration, nehelper,
/// networkd, and mDNSResponder.
#[derive(Debug)]
pub struct NetworkConfigService {
    service_name: &'static str,
    port: AtomicU32,
    override_info: Option<WifiInterfaceInfo>,
}

impl NetworkConfigService {
    pub fn with_name(service_name: &'static str) -> Self {
        Self {
            service_name,
            port: AtomicU32::new(0),
            override_info: None,
        }
    }

    /// Construct with an explicit `WifiInterfaceInfo` snapshot (used in tests).
    pub fn with_info(service_name: &'static str, info: WifiInterfaceInfo) -> Self {
        Self {
            service_name,
            port: AtomicU32::new(0),
            override_info: Some(info),
        }
    }

    fn current_wifi_info(&self) -> WifiInterfaceInfo {
        self.override_info
            .clone()
            .unwrap_or_else(wifi::current_info)
    }

    fn default_query_kind(&self) -> NetworkQueryKind {
        match self.service_name {
            "com.apple.SystemConfiguration.DNSConfiguration"
            | "com.apple.mDNSResponder"
            | "com.apple.dnssd.service" => NetworkQueryKind::DnsConfig,
            "com.apple.SystemConfiguration.NetworkInformation" => NetworkQueryKind::NetworkInfo,
            "com.apple.nehelper" | "com.apple.networkd" => NetworkQueryKind::PathStatus,
            _ => NetworkQueryKind::ConfigSummary,
        }
    }

    fn classify_query(&self, payload: &[u8]) -> (NetworkQueryKind, Option<String>) {
        let Some(root) = XpcDecoder::parse_root(payload) else {
            return (self.default_query_kind(), None);
        };
        let op = XpcDecoder::dictionary_get(root, b"op")
            .or_else(|| XpcDecoder::dictionary_get(root, b"command"))
            .or_else(|| XpcDecoder::dictionary_get(root, b"request"))
            .and_then(XpcDecoder::string)
            .unwrap_or("");
        let host = XpcDecoder::dictionary_get(root, b"hostname")
            .or_else(|| XpcDecoder::dictionary_get(root, b"host"))
            .and_then(XpcDecoder::string)
            .map(str::to_string);

        let kind = match op {
            "reachability" | "check_reachability" | "sc_reachability" => {
                NetworkQueryKind::Reachability
            }
            "dns" | "dns_config" | "get_dns" | "copy_dns" | "resolve" | "getaddrinfo" => {
                NetworkQueryKind::DnsConfig
            }
            "interfaces" | "network_info" | "wifi_info" | "ipv4" | "primary_interface" => {
                NetworkQueryKind::NetworkInfo
            }
            "path_status" | "nehelper" | "necp_status" | "policy" => NetworkQueryKind::PathStatus,
            "dynamic_store" | "copy_value" | "sc_config" => NetworkQueryKind::ConfigSummary,
            _ => self.default_query_kind(),
        };
        (kind, host)
    }

    fn write_dns_array(rb: &mut XpcReplyBuilder<'_>, key: &[u8], servers: &[[u8; 4]]) {
        let mut arr_buf = [0u8; 512];
        if let Some(mut arr) = XpcArrayValueBuilder::new(&mut arr_buf) {
            for s in servers {
                let text = format_ipv4(*s);
                if arr.push_string(text.as_bytes()).is_none() {
                    break;
                }
            }
            let len = arr.finish();
            let _ = rb.put_raw_value(key, &arr_buf[..len]);
        }
    }

    fn dispatch_xpc(&self, payload: &[u8], reply_port: u32, reply_buf: &mut [u8]) -> Option<usize> {
        let info = self.current_wifi_info();
        let (kind, host) = self.classify_query(payload);
        let reach_flags = if info.online {
            SC_NETWORK_REACHABILITY_FLAGS_REACHABLE
        } else {
            0
        };
        let path_status = if info.online {
            NW_PATH_STATUS_SATISFIED
        } else {
            NW_PATH_STATUS_UNSATISFIED
        };

        let mut rb = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
        rb.put_int64(b"status", 0)?;

        match kind {
            NetworkQueryKind::Reachability => {
                rb.put_bool(b"reachable", info.online)?;
                rb.put_uint64(b"flags", reach_flags)?;
                rb.put_string(b"interface", b"en0")?;
                rb.put_int64(b"interface_index", i64::from(EN0_IF_INDEX))?;
                rb.put_string(b"interface_type", b"wifi")?;
                rb.put_int64(b"functional_type", i64::from(IFRTYPE_FUNCTIONAL_WIFI_INFRA))?;
                rb.put_bool(b"is_wifi", info.online)?;
                rb.put_bool(b"is_wwan", false)?;
            }
            NetworkQueryKind::DnsConfig => {
                rb.put_string(b"interface", b"en0")?;
                rb.put_bool(b"online", info.online)?;
                rb.put_bool(b"mdns_available", true)?;
                Self::write_dns_array(&mut rb, b"servers", &info.dns_servers);
                if let Some(first) = info.dns_servers.first() {
                    let primary = format_ipv4(*first);
                    rb.put_string(b"primary_dns", primary.as_bytes())?;
                }
                let mut search_buf = [0u8; 128];
                if let Some(mut arr) = XpcArrayValueBuilder::new(&mut search_buf) {
                    let _ = arr.push_string(b"local");
                    let len = arr.finish();
                    let _ = rb.put_raw_value(b"search_domains", &search_buf[..len]);
                }
                if let Some(ref h) = host {
                    rb.put_string(b"hostname", h.as_bytes())?;
                    if h.eq_ignore_ascii_case("localhost") {
                        rb.put_string(b"resolved_ipv4", b"127.0.0.1")?;
                    }
                }
            }
            NetworkQueryKind::NetworkInfo => {
                let ip = format_ipv4(info.ipv4_addr);
                let mask = format_ipv4(info.ipv4_mask);
                let brd = format_ipv4(info.ipv4_broadcast);
                let gw = format_ipv4(info.ipv4_gateway);
                let mac = format_mac(EN0_MAC);
                rb.put_string(b"primary_interface", b"en0")?;
                rb.put_string(b"interface", b"en0")?;
                rb.put_int64(b"interface_index", i64::from(EN0_IF_INDEX))?;
                rb.put_int64(b"functional_type", i64::from(IFRTYPE_FUNCTIONAL_WIFI_INFRA))?;
                rb.put_bool(b"online", info.online)?;
                rb.put_bool(b"has_default_route", info.has_default_route)?;
                rb.put_string(b"ipv4", ip.as_bytes())?;
                rb.put_string(b"netmask", mask.as_bytes())?;
                rb.put_string(b"broadcast", brd.as_bytes())?;
                rb.put_string(b"gateway", gw.as_bytes())?;
                rb.put_string(b"mac", mac.as_bytes())?;
                rb.put_int64(b"mtu", i64::from(info.mtu))?;
                rb.put_uint64(b"if_flags", u64::from(info.darwin_flags()))?;
                if info.online {
                    rb.put_string(b"ssid", b"Harmonios-WiFi")?;
                }
                Self::write_dns_array(&mut rb, b"dns_servers", &info.dns_servers);
            }
            NetworkQueryKind::PathStatus => {
                rb.put_int64(b"path_status", path_status)?;
                rb.put_bool(b"satisfied", info.online)?;
                rb.put_string(b"interface", b"en0")?;
                rb.put_int64(b"interface_index", i64::from(EN0_IF_INDEX))?;
                rb.put_int64(b"functional_type", i64::from(IFRTYPE_FUNCTIONAL_WIFI_INFRA))?;
                rb.put_bool(b"has_ipv4", info.online)?;
                rb.put_bool(b"has_dns", !info.dns_servers.is_empty())?;
                rb.put_int64(b"mtu", i64::from(info.mtu))?;
                rb.put_bool(b"vpn_active", false)?;
                rb.put_bool(b"proxy_enabled", false)?;
            }
            NetworkQueryKind::ConfigSummary => {
                let ip = format_ipv4(info.ipv4_addr);
                let gw = format_ipv4(info.ipv4_gateway);
                rb.put_bool(b"reachable", info.online)?;
                rb.put_uint64(b"flags", reach_flags)?;
                rb.put_int64(b"path_status", path_status)?;
                rb.put_string(b"primary_interface", b"en0")?;
                rb.put_int64(b"interface_index", i64::from(EN0_IF_INDEX))?;
                rb.put_string(b"ipv4", ip.as_bytes())?;
                rb.put_string(b"gateway", gw.as_bytes())?;
                rb.put_int64(b"mtu", i64::from(info.mtu))?;
                Self::write_dns_array(&mut rb, b"dns_servers", &info.dns_servers);
            }
        }

        rb.finish()
    }
}

impl SystemService for NetworkConfigService {
    fn name(&self) -> &'static str {
        self.service_name
    }

    fn bootstrap_port(&self, process: &Process) -> Option<u32> {
        let existing = self.port.load(Ordering::Acquire);
        if existing != 0 && process.ports.has_receive(existing) {
            return Some(existing);
        }
        let candidate = process.ports.construct(0x10).ok()?;
        match self
            .port
            .compare_exchange(0, candidate, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => Some(candidate),
            Err(existing) => {
                process.ports.discard_unpublished(candidate);
                (existing != 0 && process.ports.has_receive(existing)).then_some(existing)
            }
        }
    }

    fn handle_mach(
        &self,
        request: &[u8],
        remote_dest: u32,
        _process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<MachServiceResult> {
        let port = self.port.load(Ordering::Acquire);
        if port == 0 || port != remote_dest || request.len() < 24 {
            return None;
        }
        let reply_port = u32::from_le_bytes(request[12..16].try_into().ok()?);
        let msg_id = u32::from_le_bytes(request[20..24].try_into().ok()?);
        if reply_port == 0 {
            return Some(MachServiceResult::Accepted);
        }
        let is_xpc = msg_id == 0x1000_0000
            || (msg_id & 0xffff_0000) == 0x4000_0000
            || msg_id == 0x7730_3074
            || msg_id == 0x7749_4e74
            || (request.len() >= 28 && request[24..28] == 0x4213_3742u32.to_le_bytes());
        if !is_xpc && reply_buf.len() >= 36 {
            let reply_id = msg_id.wrapping_add(100);
            reply_buf[0..4].copy_from_slice(&0x0000_1200u32.to_le_bytes());
            reply_buf[4..8].copy_from_slice(&36u32.to_le_bytes());
            reply_buf[8..12].copy_from_slice(&0u32.to_le_bytes());
            reply_buf[12..16].copy_from_slice(&reply_port.to_le_bytes());
            reply_buf[16..20].copy_from_slice(&0u32.to_le_bytes());
            reply_buf[20..24].copy_from_slice(&reply_id.to_le_bytes());
            reply_buf[24..32].copy_from_slice(&[0u8; 8]);
            reply_buf[32..36].copy_from_slice(&(-303i32).to_le_bytes());
            return Some(MachServiceResult::Reply(36));
        }
        None
    }

    fn can_handle_xpc(
        &self,
        _payload: &[u8],
        remote_dest: u32,
        _process: &Process,
        _connections: &[u32],
    ) -> bool {
        let port = self.port.load(Ordering::Acquire);
        port != 0 && port == remote_dest
    }

    fn handle_xpc(
        &self,
        payload: &[u8],
        reply_port: u32,
        _remote_dest: u32,
        _process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        if reply_port == 0 {
            return None;
        }
        self.dispatch_xpc(payload, reply_port, reply_buf)
    }

    fn handle(&self, request: &XpcMessage) -> Option<XpcMessage> {
        let mut reply_buf = [0u8; 4096];
        let len = self.dispatch_xpc(&request.raw, 0x103, &mut reply_buf)?;
        Some(XpcMessage::from_slice(&reply_buf[..len]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_online() -> WifiInterfaceInfo {
        WifiInterfaceInfo::from_ipv4(
            [192, 168, 1, 55],
            [255, 255, 255, 0],
            [192, 168, 1, 1],
            true,
            vec![[223, 5, 5, 5], [8, 8, 8, 8]],
        )
    }

    fn send_op(svc: &NetworkConfigService, op: &str) -> Vec<u8> {
        let mut req_buf = [0u8; 512];
        let mut rb = XpcReplyBuilder::new_simple(&mut req_buf, 0x103).unwrap();
        rb.put_string(b"op", op.as_bytes()).unwrap();
        let len = rb.finish().unwrap();
        svc.handle(&XpcMessage::from_slice(&req_buf[24..len]))
            .expect("network config reply")
            .raw
    }

    #[test]
    fn synthesizes_online_reachability_wifi_and_dns() {
        let cfg = NetworkConfigService::with_info(
            "com.apple.SystemConfiguration.configd",
            sample_online(),
        );
        let reach_reply = send_op(&cfg, "reachability");
        let reach_root = XpcDecoder::parse_root(&reach_reply[24..]).unwrap();
        assert_eq!(
            XpcDecoder::bool_val(XpcDecoder::dictionary_get(reach_root, b"reachable").unwrap()),
            Some(true)
        );
        assert_eq!(
            XpcDecoder::uint64(XpcDecoder::dictionary_get(reach_root, b"flags").unwrap()),
            Some(SC_NETWORK_REACHABILITY_FLAGS_REACHABLE)
        );
        assert_eq!(
            XpcDecoder::string(XpcDecoder::dictionary_get(reach_root, b"interface").unwrap()),
            Some("en0")
        );

        let info_svc = NetworkConfigService::with_info(
            "com.apple.SystemConfiguration.NetworkInformation",
            sample_online(),
        );
        let info_reply = send_op(&info_svc, "network_info");
        let info_root = XpcDecoder::parse_root(&info_reply[24..]).unwrap();
        assert_eq!(
            XpcDecoder::string(XpcDecoder::dictionary_get(info_root, b"ipv4").unwrap()),
            Some("192.168.1.55")
        );
        assert_eq!(
            XpcDecoder::string(XpcDecoder::dictionary_get(info_root, b"gateway").unwrap()),
            Some("192.168.1.1")
        );

        let dns_svc = NetworkConfigService::with_info(
            "com.apple.SystemConfiguration.DNSConfiguration",
            sample_online(),
        );
        let dns_reply = send_op(&dns_svc, "dns");
        let dns_root = XpcDecoder::parse_root(&dns_reply[24..]).unwrap();
        assert_eq!(
            XpcDecoder::string(XpcDecoder::dictionary_get(dns_root, b"primary_dns").unwrap()),
            Some("223.5.5.5")
        );
        let servers = XpcDecoder::dictionary_get(dns_root, b"servers").unwrap();
        assert_eq!(servers.count, 2);
        assert_eq!(
            XpcDecoder::string(XpcDecoder::array_get(servers, 1).unwrap()),
            Some("8.8.8.8")
        );
    }

    #[test]
    fn nehelper_reports_unsatisfied_when_offline() {
        let svc = NetworkConfigService::with_info("com.apple.nehelper", WifiInterfaceInfo::offline());
        let reply = send_op(&svc, "path_status");
        let root = XpcDecoder::parse_root(&reply[24..]).unwrap();
        assert_eq!(
            XpcDecoder::bool_val(XpcDecoder::dictionary_get(root, b"satisfied").unwrap()),
            Some(false)
        );
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(root, b"path_status").unwrap()),
            Some(NW_PATH_STATUS_UNSATISFIED)
        );
    }
}
