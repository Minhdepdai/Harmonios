use super::system_service::{SystemService, XpcMessage};
use crate::darwin::{sysctl, Process};
use crate::xpc::{XpcDecoder, XpcDictValueBuilder, XpcReplyBuilder};
use std::io::Write as _;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

const FALLBACK_PRODUCT_TYPE: &str = "iPhone15,2";
const FALLBACK_HARDWARE_MODEL: &str = "D73AP";
const FALLBACK_SCREEN_WIDTH: i64 = 1179;
const FALLBACK_SCREEN_HEIGHT: i64 = 2556;
const FALLBACK_SCREEN_SCALE: f64 = 3.0;
const DEFAULT_MAIN_SCREEN_PITCH: i64 = 460;
const DEFAULT_DEVICE_CORNER_RADIUS: f64 = 55.0;

/// Local MobileGestalt peer (`com.apple.mobilegestalt.xpc`).
/// Answers device identity, display geometry, and hardware capability queries
/// consistently with `sysctl` and `Process` display metrics.
#[derive(Debug, Default)]
pub struct MobileGestaltService {
    port: AtomicU32,
    calls: AtomicUsize,
}

impl MobileGestaltService {
    /// Heuristic: a MobileGestalt query carries one of the known request keys.
    fn looks_like_query(payload: &[u8]) -> bool {
        const NEEDLE: &[u8] = b"getServerAnswerForQuestion";
        if payload.windows(NEEDLE.len()).any(|w| w == NEEDLE) {
            return true;
        }
        let Some(root) = XpcDecoder::parse_root(payload) else {
            return false;
        };
        for key in [
            b"keys".as_ref(),
            b"Questions".as_ref(),
            b"Question".as_ref(),
            b"MsgType".as_ref(),
            b"getServerAnswerForQuestion".as_ref(),
        ] {
            if XpcDecoder::dictionary_get(root, key).is_some() {
                return true;
            }
        }
        false
    }

    fn display_metrics(process: &Process) -> (i64, i64, f64) {
        if process.display_width > 0 && process.display_height > 0 {
            let scale = if process.display_scale.is_finite() && process.display_scale > 0.0 {
                f64::from(process.display_scale)
            } else {
                FALLBACK_SCREEN_SCALE
            };
            (
                i64::from(process.display_width),
                i64::from(process.display_height),
                scale,
            )
        } else {
            (
                FALLBACK_SCREEN_WIDTH,
                FALLBACK_SCREEN_HEIGHT,
                FALLBACK_SCREEN_SCALE,
            )
        }
    }

    fn build_answers_dict(buf: &mut [u8], process: &Process) -> Option<usize> {
        let raw_machine = sysctl::current_machine();
        let product_type = if raw_machine.is_empty() {
            FALLBACK_PRODUCT_TYPE
        } else {
            raw_machine.as_str()
        };
        let product_version = sysctl::current_os_version();
        let build_version = sysctl::current_os_build();
        let (board, _) = sysctl::device_board_for_model(product_type);
        let hardware_model = if board.is_empty() {
            FALLBACK_HARDWARE_MODEL
        } else {
            board
        };
        let device_class = if product_type.starts_with("iPad") {
            "iPad"
        } else if product_type.starts_with("Watch") {
            "Watch"
        } else {
            "iPhone"
        };
        let (screen_width, screen_height, screen_scale) = Self::display_metrics(process);

        let mut d = XpcDictValueBuilder::new(buf)?;
        d.put_string(b"ProductType", product_type.as_bytes())?;
        d.put_string(b"ProductVersion", product_version.as_bytes())?;
        d.put_string(b"BuildVersion", build_version.as_bytes())?;
        d.put_string(b"ProductName", b"iPhone OS")?;
        d.put_string(b"DeviceClass", device_class.as_bytes())?;
        d.put_string(b"DeviceName", device_class.as_bytes())?;
        d.put_string(b"UserAssignedDeviceName", device_class.as_bytes())?;
        d.put_string(b"HardwareModel", hardware_model.as_bytes())?;
        d.put_string(b"HardwarePlatform", b"t8130")?;
        d.put_string(b"CPUArchitecture", b"arm64e")?;
        d.put_string(b"ModelNumber", b"A2650")?;
        d.put_string(b"RegionCode", b"LL")?;
        d.put_int64(b"MainScreenWidth", screen_width)?;
        d.put_int64(b"MainScreenHeight", screen_height)?;
        d.put_double(b"MainScreenScale", screen_scale)?;
        d.put_int64(b"MainScreenPitch", DEFAULT_MAIN_SCREEN_PITCH)?;
        d.put_double(b"DeviceCornerRadius", DEFAULT_DEVICE_CORNER_RADIUS)?;
        d.put_bool(b"HasSeparator", false)?;
        d.put_bool(b"SupportsFaceID", true)?;
        d.put_bool(b"DeviceSupportsFaceID", true)?;
        d.put_bool(b"HasMesa", false)?;
        d.put_bool(b"HasBaseband", false)?;
        d.put_int64(b"HomeButtonType", 2)?;
        d.put_bool(b"DeviceSupportsMetal", true)?;
        d.put_bool(b"DeviceSupports3DImagery", true)?;
        d.put_bool(b"WiFiCapability", true)?;
        d.put_bool(b"BluetoothCapability", true)?;
        d.put_bool(b"EffectiveSecurityModeAp", true)?;
        d.put_bool(b"EffectiveProductionStatusAp", true)?;
        d.put_bool(b"SigningFuse", true)?;
        d.put_bool(b"IsSimulator", false)?;
        Some(d.finish())
    }
}

impl SystemService for MobileGestaltService {
    fn name(&self) -> &'static str {
        "com.apple.mobilegestalt.xpc"
    }

    fn bootstrap_port(&self, process: &Process) -> Option<u32> {
        let existing = self.port.load(Ordering::Acquire);
        if existing != 0 && process.ports.has_receive(existing) {
            return Some(existing);
        }
        let candidate = process.ports.construct(0x10).ok()?;
        match self
            .port
            .compare_exchange(existing, candidate, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => Some(candidate),
            Err(existing) => {
                process.ports.discard_unpublished(candidate);
                (existing != 0 && process.ports.has_receive(existing)).then_some(existing)
            }
        }
    }

    fn can_handle_xpc(
        &self,
        payload: &[u8],
        remote_dest: u32,
        _process: &Process,
        connections: &[u32],
    ) -> bool {
        let port = self.port.load(Ordering::Acquire);
        if port != 0 && remote_dest == port {
            return true;
        }
        // Connection ports are shared across local services; only claim a
        // connection message when it actually looks like a MobileGestalt
        // query, so we never shadow cfprefsd or runningboard traffic.
        if connections.contains(&remote_dest) && Self::looks_like_query(payload) {
            return true;
        }
        false
    }

    fn handle_xpc(
        &self,
        payload: &[u8],
        reply_port: u32,
        _remote_dest: u32,
        process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        let call = self.calls.fetch_add(1, Ordering::Relaxed);
        if call < 4 {
            if let Some(console) = process.console {
                let mut writer = crate::darwin::xpc::FixedWriter::<192>::new();
                let _ = write!(writer, "[HarmoniosProbe] mobilegestalt query hex:");
                for byte in payload.iter().take(96) {
                    let _ = write!(writer, "{:02x}", byte);
                }
                let _ = writeln!(writer);
                unsafe {
                    console(
                        process.host_context,
                        2,
                        writer.as_bytes().as_ptr(),
                        writer.as_bytes().len(),
                    );
                }
            }
        }

        let mut answers_buf = [0u8; 4096];
        if let Some(answers_len) = Self::build_answers_dict(&mut answers_buf, process) {
            if let Some(mut builder) = XpcReplyBuilder::new_simple(reply_buf, reply_port) {
                if builder
                    .put_raw_value(b"answers", &answers_buf[..answers_len])
                    .is_some()
                    && builder
                        .put_raw_value(b"Answers", &answers_buf[..answers_len])
                        .is_some()
                {
                    if let Some(len) = builder.finish() {
                        return Some(len);
                    }
                }
            }
        }

        let mut builder = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
        builder.put_empty_dict(b"answers")?;
        builder.put_empty_dict(b"Answers")?;
        builder.finish()
    }

    fn handle(&self, _request: &XpcMessage) -> Option<XpcMessage> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_query_payload() -> Vec<u8> {
        let mut buf = [0u8; 256];
        let mut b = XpcReplyBuilder::new_simple(&mut buf, 0x103).expect("builder");
        b.put_string(b"MsgType", b"getServerAnswerForQuestion")
            .expect("msg");
        let len = b.finish().expect("finish");
        buf[24..len].to_vec()
    }

    #[test]
    fn mobilegestalt_returns_populated_device_and_screen_answers() {
        let svc = MobileGestaltService::default();
        let mut proc = Process::new(10, 1, 10);
        proc.display_width = 1206;
        proc.display_height = 2622;
        proc.display_scale = 3.0;

        let payload = build_query_payload();
        let mut reply = [0u8; 8192];
        let len = svc
            .handle_xpc(&payload, 0x203, 0x103, &proc, &mut reply)
            .expect("reply");

        let root = XpcDecoder::parse_root(&reply[24..len]).expect("parse reply");
        for dict_key in [b"answers".as_slice(), b"Answers".as_slice()] {
            let answers = XpcDecoder::dictionary_get(root, dict_key).expect("answers dict");
            assert!(
                XpcDecoder::dictionary_get(answers, b"ProductType")
                    .and_then(XpcDecoder::string)
                    .is_some_and(|s| !s.is_empty())
            );
            assert!(
                XpcDecoder::dictionary_get(answers, b"ProductVersion")
                    .and_then(XpcDecoder::string)
                    .is_some_and(|s| !s.is_empty())
            );
            assert!(
                XpcDecoder::dictionary_get(answers, b"BuildVersion")
                    .and_then(XpcDecoder::string)
                    .is_some_and(|s| !s.is_empty())
            );
            assert_eq!(
                XpcDecoder::dictionary_get(answers, b"DeviceClass").and_then(XpcDecoder::string),
                Some("iPhone")
            );
            assert_eq!(
                XpcDecoder::dictionary_get(answers, b"MainScreenWidth")
                    .and_then(XpcDecoder::int64),
                Some(1206)
            );
            assert_eq!(
                XpcDecoder::dictionary_get(answers, b"MainScreenHeight")
                    .and_then(XpcDecoder::int64),
                Some(2622)
            );
            assert_eq!(
                XpcDecoder::dictionary_get(answers, b"MainScreenScale")
                    .and_then(XpcDecoder::double),
                Some(3.0)
            );
            assert_eq!(
                XpcDecoder::dictionary_get(answers, b"HasSeparator").and_then(XpcDecoder::bool_val),
                Some(false)
            );
            assert_eq!(
                XpcDecoder::dictionary_get(answers, b"SupportsFaceID")
                    .and_then(XpcDecoder::bool_val),
                Some(true)
            );
            assert_eq!(
                XpcDecoder::dictionary_get(answers, b"DeviceCornerRadius")
                    .and_then(XpcDecoder::double),
                Some(55.0)
            );
        }
    }

    #[test]
    fn mobilegestalt_uses_fallback_metrics_when_process_display_unset() {
        let svc = MobileGestaltService::default();
        let proc = Process::new(10, 1, 10);
        let payload = build_query_payload();
        let mut reply = [0u8; 8192];
        let len = svc
            .handle_xpc(&payload, 0x203, 0x103, &proc, &mut reply)
            .expect("reply");

        let root = XpcDecoder::parse_root(&reply[24..len]).expect("parse reply");
        let answers = XpcDecoder::dictionary_get(root, b"answers").expect("answers");
        assert_eq!(
            XpcDecoder::dictionary_get(answers, b"MainScreenWidth").and_then(XpcDecoder::int64),
            Some(FALLBACK_SCREEN_WIDTH)
        );
        assert_eq!(
            XpcDecoder::dictionary_get(answers, b"MainScreenHeight").and_then(XpcDecoder::int64),
            Some(FALLBACK_SCREEN_HEIGHT)
        );
        assert_eq!(
            XpcDecoder::dictionary_get(answers, b"MainScreenScale").and_then(XpcDecoder::double),
            Some(FALLBACK_SCREEN_SCALE)
        );
    }
}
