//! Lightweight XPC message envelope and binary codec.
//!
//! Supports Darwin XPC `w00t` (`0x7730_3074`) framing, bootstrap lookup message
//! IDs (`207`, `0x4000_00cf`, `0x4000_0324`), and non-hanging service-unavailable
//! replies so callers never stall waiting on missing system daemons.

use crate::port_table::{MachPort, MACH_PORT_NULL};
use std::collections::BTreeMap;
use std::fmt;

/// Darwin XPC wire magic (`"w00t"` = `0x7730_3074`).
pub const XPC_MAGIC_W00T: u32 = 0x7730_3074;

/// Default XPC protocol version tag.
pub const XPC_VERSION_5: u32 = 5;

/// Classic Mach MIG `bootstrap_look_up` message ID.
pub const MACH_MSG_BOOTSTRAP_LOOK_UP: u32 = 207;

/// XPC routine ID for bootstrap lookup (`0x4000_0000 | 207`).
pub const XPC_ROUTINE_BOOTSTRAP_LOOKUP_207: u32 = 0x4000_00cf;

/// XPC routine ID for modern launchd/bootstrap lookup (`0x4000_0000 | 804`).
pub const XPC_ROUTINE_BOOTSTRAP_LOOKUP_804: u32 = 0x4000_0324;

/// Mach `KERN_SUCCESS`.
pub const KERN_SUCCESS: i32 = 0;

/// Darwin `BOOTSTRAP_UNKNOWN_SERVICE` error code (`1102`).
pub const BOOTSTRAP_UNKNOWN_SERVICE: i32 = 1102;

/// Alias for non-hanging XPC unavailable status.
pub const XPC_ERROR_SERVICE_UNAVAILABLE: i32 = BOOTSTRAP_UNKNOWN_SERVICE;

/// Lightweight representation of a Mach message header + body payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachMessage {
    pub msgh_bits: u32,
    pub msgh_size: u32,
    pub remote_port: MachPort,
    pub local_port: MachPort,
    pub msgh_id: u32,
    pub payload: Vec<u8>,
}

impl MachMessage {
    /// Creates a new Mach message with computed size.
    pub fn new(
        remote_port: MachPort,
        local_port: MachPort,
        msgh_id: u32,
        payload: Vec<u8>,
    ) -> Self {
        let msgh_size = (24usize.saturating_add(payload.len())) as u32;
        Self {
            msgh_bits: 0x1513,
            msgh_size,
            remote_port,
            local_port,
            msgh_id,
            payload,
        }
    }

    /// Returns `true` if the payload begins with the XPC `w00t` magic.
    pub fn is_xpc(&self) -> bool {
        XpcCodec::has_w00t_magic(&self.payload)
    }

    /// Returns `true` if this message's ID matches a known bootstrap lookup ID.
    pub fn is_bootstrap_lookup(&self) -> bool {
        XpcCodec::is_bootstrap_lookup_id(self.msgh_id)
    }
}

/// Typed value inside an [`XpcMessage`] dictionary.
#[derive(Debug, Clone, PartialEq)]
pub enum XpcValue {
    Null,
    Bool(bool),
    Int64(i64),
    Uint64(u64),
    Double(f64),
    String(String),
    Data(Vec<u8>),
    MachSend(MachPort),
    Array(Vec<XpcValue>),
    Dict(BTreeMap<String, XpcValue>),
}

impl From<bool> for XpcValue {
    fn from(v: bool) -> Self {
        Self::Bool(v)
    }
}

impl From<i64> for XpcValue {
    fn from(v: i64) -> Self {
        Self::Int64(v)
    }
}

impl From<i32> for XpcValue {
    fn from(v: i32) -> Self {
        Self::Int64(i64::from(v))
    }
}

impl From<u64> for XpcValue {
    fn from(v: u64) -> Self {
        Self::Uint64(v)
    }
}

impl From<f64> for XpcValue {
    fn from(v: f64) -> Self {
        Self::Double(v)
    }
}

impl From<String> for XpcValue {
    fn from(v: String) -> Self {
        Self::String(v)
    }
}

impl From<&str> for XpcValue {
    fn from(v: &str) -> Self {
        Self::String(v.to_string())
    }
}

impl From<Vec<u8>> for XpcValue {
    fn from(v: Vec<u8>) -> Self {
        Self::Data(v)
    }
}

/// Structured XPC envelope carrying `w00t` magic, routine/message ID, reply port,
/// and dictionary payload.
#[derive(Debug, Clone, PartialEq)]
pub struct XpcMessage {
    pub magic: u32,
    pub version: u32,
    pub msg_id: u32,
    pub reply_port: MachPort,
    pub body: BTreeMap<String, XpcValue>,
}

impl XpcMessage {
    /// Creates an empty XPC message with the `w00t` magic and version 5.
    pub fn new(msg_id: u32) -> Self {
        Self {
            magic: XPC_MAGIC_W00T,
            version: XPC_VERSION_5,
            msg_id,
            reply_port: MACH_PORT_NULL,
            body: BTreeMap::new(),
        }
    }

    /// Sets the reply port on this message (builder pattern).
    pub fn with_reply_port(mut self, reply_port: MachPort) -> Self {
        self.reply_port = reply_port;
        self
    }

    /// Inserts a key-value pair into the message body (builder pattern).
    pub fn with_field(mut self, key: impl Into<String>, value: impl Into<XpcValue>) -> Self {
        self.body.insert(key.into(), value.into());
        self
    }

    /// Inserts a key-value pair into the message body.
    pub fn insert(&mut self, key: impl Into<String>, value: impl Into<XpcValue>) {
        self.body.insert(key.into(), value.into());
    }

    pub fn get_str(&self, key: &str) -> Option<&str> {
        match self.body.get(key) {
            Some(XpcValue::String(s)) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn get_i64(&self, key: &str) -> Option<i64> {
        match self.body.get(key) {
            Some(XpcValue::Int64(v)) => Some(*v),
            Some(XpcValue::Uint64(v)) => i64::try_from(*v).ok(),
            _ => None,
        }
    }

    pub fn get_u64(&self, key: &str) -> Option<u64> {
        match self.body.get(key) {
            Some(XpcValue::Uint64(v)) => Some(*v),
            Some(XpcValue::Int64(v)) if *v >= 0 => Some(*v as u64),
            _ => None,
        }
    }

    pub fn get_bool(&self, key: &str) -> Option<bool> {
        match self.body.get(key) {
            Some(XpcValue::Bool(v)) => Some(*v),
            _ => None,
        }
    }

    pub fn get_bytes(&self, key: &str) -> Option<&[u8]> {
        match self.body.get(key) {
            Some(XpcValue::Data(b)) => Some(b.as_slice()),
            _ => None,
        }
    }

    pub fn get_port(&self, key: &str) -> Option<MachPort> {
        match self.body.get(key) {
            Some(XpcValue::MachSend(p)) => Some(*p),
            Some(XpcValue::Uint64(p)) => u32::try_from(*p).ok(),
            Some(XpcValue::Int64(p)) => u32::try_from(*p).ok(),
            _ => None,
        }
    }

    /// Returns `true` if `msg_id` is one of the recognized bootstrap lookup IDs.
    pub fn is_bootstrap_lookup(&self) -> bool {
        XpcCodec::is_bootstrap_lookup_id(self.msg_id)
    }

    /// Extracts the requested service name from common bootstrap lookup keys.
    pub fn bootstrap_service_name(&self) -> Option<&str> {
        self.get_str("name")
            .or_else(|| self.get_str("service"))
            .or_else(|| self.get_str("subsystem"))
    }
}

/// Errors produced by [`XpcCodec`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XpcError {
    Truncated,
    InvalidMagic(u32),
    UnknownTypeTag(u8),
    InvalidUtf8,
}

impl fmt::Display for XpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            XpcError::Truncated => write!(f, "truncated XPC frame"),
            XpcError::InvalidMagic(m) => write!(f, "invalid XPC magic: 0x{m:08x}"),
            XpcError::UnknownTypeTag(t) => write!(f, "unknown XPC value type tag: {t}"),
            XpcError::InvalidUtf8 => write!(f, "invalid UTF-8 in XPC string"),
        }
    }
}

impl std::error::Error for XpcError {}

/// Binary encoder/decoder and helper factory for lightweight XPC envelopes.
pub struct XpcCodec;

const TAG_NULL: u8 = 0;
const TAG_BOOL: u8 = 1;
const TAG_INT64: u8 = 2;
const TAG_UINT64: u8 = 3;
const TAG_DOUBLE: u8 = 4;
const TAG_STRING: u8 = 5;
const TAG_DATA: u8 = 6;
const TAG_MACH_SEND: u8 = 7;
const TAG_ARRAY: u8 = 8;
const TAG_DICT: u8 = 9;

impl XpcCodec {
    /// Returns `true` if `msg_id` is a bootstrap lookup routine (`207`, `0x4000_00cf`, `0x4000_0324`).
    pub fn is_bootstrap_lookup_id(msg_id: u32) -> bool {
        matches!(
            msg_id,
            MACH_MSG_BOOTSTRAP_LOOK_UP
                | XPC_ROUTINE_BOOTSTRAP_LOOKUP_207
                | XPC_ROUTINE_BOOTSTRAP_LOOKUP_804
        )
    }

    /// Returns `true` if `bytes` starts with the `w00t` (`0x7730_3074`) magic in little- or big-endian.
    pub fn has_w00t_magic(bytes: &[u8]) -> bool {
        if bytes.len() < 4 {
            return false;
        }
        let le = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        let be = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        le == XPC_MAGIC_W00T || be == XPC_MAGIC_W00T
    }

    /// Encodes an [`XpcMessage`] into a self-contained binary frame beginning with `0x7730_3074`.
    pub fn encode(msg: &XpcMessage) -> Vec<u8> {
        let mut out = Vec::with_capacity(64);
        out.extend_from_slice(&msg.magic.to_le_bytes());
        out.extend_from_slice(&msg.version.to_le_bytes());
        out.extend_from_slice(&msg.msg_id.to_le_bytes());
        out.extend_from_slice(&msg.reply_port.to_le_bytes());
        encode_dict(&msg.body, &mut out);
        out
    }

    /// Decodes a binary XPC frame produced by [`XpcCodec::encode`].
    pub fn decode(bytes: &[u8]) -> Result<XpcMessage, XpcError> {
        let mut cursor = Cursor::new(bytes);
        let magic = cursor.read_u32()?;
        if magic != XPC_MAGIC_W00T {
            return Err(XpcError::InvalidMagic(magic));
        }
        let version = cursor.read_u32()?;
        let msg_id = cursor.read_u32()?;
        let reply_port = cursor.read_u32()?;
        let body = decode_dict(&mut cursor)?;
        Ok(XpcMessage {
            magic,
            version,
            msg_id,
            reply_port,
            body,
        })
    }

    /// Extracts a bootstrap service name from either an XPC-encoded `MachMessage`
    /// or a raw NUL-terminated MIG `bootstrap_look_up` payload.
    pub fn extract_bootstrap_service_name(msg: &MachMessage) -> Option<String> {
        if Self::has_w00t_magic(&msg.payload) {
            if let Ok(xpc) = Self::decode(&msg.payload) {
                if let Some(name) = xpc.bootstrap_service_name() {
                    return Some(name.to_string());
                }
            }
        }
        // Fallback for raw MIG bootstrap_look_up payload: first NUL-terminated UTF-8 string.
        let end = msg
            .payload
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(msg.payload.len());
        let trimmed = std::str::from_utf8(&msg.payload[..end]).ok()?.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    }

    /// Builds a successful bootstrap lookup reply carrying the resolved service port.
    pub fn build_bootstrap_lookup_reply(
        request_id: u32,
        reply_port: MachPort,
        service_name: &str,
        service_port: MachPort,
    ) -> XpcMessage {
        XpcMessage::new(request_id.saturating_add(100))
            .with_reply_port(reply_port)
            .with_field("ok", true)
            .with_field("error", KERN_SUCCESS)
            .with_field("service", service_name)
            .with_field("port", XpcValue::MachSend(service_port))
    }

    /// Builds a guaranteed non-hanging reply for an unavailable or unregistered service.
    pub fn build_service_unavailable_reply(
        request_id: u32,
        reply_port: MachPort,
        service_name: &str,
    ) -> XpcMessage {
        XpcMessage::new(request_id.saturating_add(100))
            .with_reply_port(reply_port)
            .with_field("ok", false)
            .with_field("error", XPC_ERROR_SERVICE_UNAVAILABLE)
            .with_field("status", "service_unavailable")
            .with_field("service", service_name)
            .with_field("port", XpcValue::MachSend(MACH_PORT_NULL))
    }

    /// Builds a standard non-hanging success reply envelope.
    pub fn build_ok_reply(request_id: u32, reply_port: MachPort) -> XpcMessage {
        XpcMessage::new(request_id.saturating_add(100))
            .with_reply_port(reply_port)
            .with_field("ok", true)
            .with_field("error", KERN_SUCCESS)
    }
}

fn encode_str(s: &str, out: &mut Vec<u8>) {
    let bytes = s.as_bytes();
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(bytes);
}

fn encode_dict(map: &BTreeMap<String, XpcValue>, out: &mut Vec<u8>) {
    out.extend_from_slice(&(map.len() as u32).to_le_bytes());
    for (k, v) in map {
        encode_str(k, out);
        encode_value(v, out);
    }
}

fn encode_value(val: &XpcValue, out: &mut Vec<u8>) {
    match val {
        XpcValue::Null => out.push(TAG_NULL),
        XpcValue::Bool(b) => {
            out.push(TAG_BOOL);
            out.push(u8::from(*b));
        }
        XpcValue::Int64(v) => {
            out.push(TAG_INT64);
            out.extend_from_slice(&v.to_le_bytes());
        }
        XpcValue::Uint64(v) => {
            out.push(TAG_UINT64);
            out.extend_from_slice(&v.to_le_bytes());
        }
        XpcValue::Double(v) => {
            out.push(TAG_DOUBLE);
            out.extend_from_slice(&v.to_bits().to_le_bytes());
        }
        XpcValue::String(s) => {
            out.push(TAG_STRING);
            encode_str(s, out);
        }
        XpcValue::Data(b) => {
            out.push(TAG_DATA);
            out.extend_from_slice(&(b.len() as u32).to_le_bytes());
            out.extend_from_slice(b);
        }
        XpcValue::MachSend(port) => {
            out.push(TAG_MACH_SEND);
            out.extend_from_slice(&port.to_le_bytes());
        }
        XpcValue::Array(items) => {
            out.push(TAG_ARRAY);
            out.extend_from_slice(&(items.len() as u32).to_le_bytes());
            for item in items {
                encode_value(item, out);
            }
        }
        XpcValue::Dict(map) => {
            out.push(TAG_DICT);
            encode_dict(map, out);
        }
    }
}

struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn read_bytes(&mut self, n: usize) -> Result<&'a [u8], XpcError> {
        let end = self.pos.checked_add(n).ok_or(XpcError::Truncated)?;
        if end > self.buf.len() {
            return Err(XpcError::Truncated);
        }
        let slice = &self.buf[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_u8(&mut self) -> Result<u8, XpcError> {
        Ok(self.read_bytes(1)?[0])
    }

    fn read_u32(&mut self) -> Result<u32, XpcError> {
        let b = self.read_bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_u64(&mut self) -> Result<u64, XpcError> {
        let b = self.read_bytes(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_i64(&mut self) -> Result<i64, XpcError> {
        let b = self.read_bytes(8)?;
        Ok(i64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_str(&mut self) -> Result<String, XpcError> {
        let len = self.read_u32()? as usize;
        let bytes = self.read_bytes(len)?;
        std::str::from_utf8(bytes)
            .map(|s| s.to_string())
            .map_err(|_| XpcError::InvalidUtf8)
    }
}

fn decode_dict(cursor: &mut Cursor<'_>) -> Result<BTreeMap<String, XpcValue>, XpcError> {
    let count = cursor.read_u32()? as usize;
    let mut map = BTreeMap::new();
    for _ in 0..count {
        let key = cursor.read_str()?;
        let val = decode_value(cursor)?;
        map.insert(key, val);
    }
    Ok(map)
}

fn decode_value(cursor: &mut Cursor<'_>) -> Result<XpcValue, XpcError> {
    match cursor.read_u8()? {
        TAG_NULL => Ok(XpcValue::Null),
        TAG_BOOL => Ok(XpcValue::Bool(cursor.read_u8()? != 0)),
        TAG_INT64 => Ok(XpcValue::Int64(cursor.read_i64()?)),
        TAG_UINT64 => Ok(XpcValue::Uint64(cursor.read_u64()?)),
        TAG_DOUBLE => Ok(XpcValue::Double(f64::from_bits(cursor.read_u64()?))),
        TAG_STRING => Ok(XpcValue::String(cursor.read_str()?)),
        TAG_DATA => {
            let len = cursor.read_u32()? as usize;
            Ok(XpcValue::Data(cursor.read_bytes(len)?.to_vec()))
        }
        TAG_MACH_SEND => Ok(XpcValue::MachSend(cursor.read_u32()?)),
        TAG_ARRAY => {
            let count = cursor.read_u32()? as usize;
            let mut items = Vec::with_capacity(count);
            for _ in 0..count {
                items.push(decode_value(cursor)?);
            }
            Ok(XpcValue::Array(items))
        }
        TAG_DICT => Ok(XpcValue::Dict(decode_dict(cursor)?)),
        tag => Err(XpcError::UnknownTypeTag(tag)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_xpc_envelope_with_w00t_magic() {
        let mut nested = BTreeMap::new();
        nested.insert("flag".into(), XpcValue::Bool(true));
        let msg = XpcMessage::new(XPC_ROUTINE_BOOTSTRAP_LOOKUP_207)
            .with_reply_port(0x1042)
            .with_field("name", "com.apple.cfprefsd.daemon")
            .with_field("port", XpcValue::MachSend(0x2001))
            .with_field("data", vec![1u8, 2, 3, 4])
            .with_field("nested", XpcValue::Dict(nested));

        let encoded = XpcCodec::encode(&msg);
        assert!(XpcCodec::has_w00t_magic(&encoded));

        let decoded = XpcCodec::decode(&encoded).unwrap();
        assert_eq!(decoded, msg);
        assert!(decoded.is_bootstrap_lookup());
        assert_eq!(
            decoded.bootstrap_service_name(),
            Some("com.apple.cfprefsd.daemon")
        );
    }

    #[test]
    fn recognizes_all_bootstrap_lookup_ids() {
        assert!(XpcCodec::is_bootstrap_lookup_id(207));
        assert!(XpcCodec::is_bootstrap_lookup_id(0x4000_00cf));
        assert!(XpcCodec::is_bootstrap_lookup_id(0x4000_0324));
        assert!(!XpcCodec::is_bootstrap_lookup_id(999));
    }

    #[test]
    fn builds_non_hanging_service_unavailable_reply() {
        let reply = XpcCodec::build_service_unavailable_reply(
            XPC_ROUTINE_BOOTSTRAP_LOOKUP_804,
            0x1055,
            "com.apple.nonexistent.daemon",
        );
        assert_eq!(reply.magic, XPC_MAGIC_W00T);
        assert_eq!(reply.reply_port, 0x1055);
        assert_eq!(reply.get_bool("ok"), Some(false));
        assert_eq!(reply.get_i64("error"), Some(i64::from(BOOTSTRAP_UNKNOWN_SERVICE)));
        assert_eq!(reply.get_str("service"), Some("com.apple.nonexistent.daemon"));
        assert_eq!(reply.get_port("port"), Some(MACH_PORT_NULL));
    }
}
