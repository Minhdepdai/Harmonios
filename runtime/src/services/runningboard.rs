use super::system_service::{SystemService, XpcMessage};
use crate::darwin::Process;
use crate::xpc::{Value, XpcDecoder, XpcDictValueBuilder, XpcEncoder, XpcReplyBuilder, XPC_TYPE_STRING};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RbsRequestKind {
    Handshake,
    Assertion,
    Other,
}

#[derive(Debug, Default)]
pub struct RunningBoardService;

impl RunningBoardService {
    /// Inspect an XPC message payload for RunningBoard selectors.
    pub fn parse_message(bytes: &[u8]) -> Option<(RbsRequestKind, Option<Value<'_>>)> {
        let root = XpcDecoder::parse_root(bytes)?;
        let selector = XpcDecoder::dictionary_get(root, b"rbs_selector")?;
        if selector.kind != XPC_TYPE_STRING {
            return None;
        }
        let arg0 = XpcDecoder::dictionary_get(root, b"rbs_argument_0");
        let kind = if selector.body.starts_with(b"handshakeWithRequest:")
            || selector.body.starts_with(b"handshake")
        {
            RbsRequestKind::Handshake
        } else if selector.body.starts_with(b"acquireAssertion")
            || selector.body.starts_with(b"invalidateAssertion")
        {
            RbsRequestKind::Assertion
        } else {
            RbsRequestKind::Other
        };
        Some((kind, arg0))
    }

    /// Extract the raw `rbs_selector` string (without trailing NUL).
    pub fn selector(bytes: &[u8]) -> Option<&str> {
        let root = XpcDecoder::parse_root(bytes)?;
        let selector = XpcDecoder::dictionary_get(root, b"rbs_selector")?;
        XpcDecoder::string(selector).map(|s| s.trim_end_matches('\0'))
    }

    /// Build a reply for `acquireAssertionWithDescriptor:error:` returning a
    /// unique `RBSAssertionIdentifier { serverPid, clientPid, count }`.
    pub fn build_acquire_assertion_reply(
        reply_buf: &mut [u8],
        reply_port: u32,
        client_pid: u32,
        count: u64,
    ) -> Option<usize> {
        let mut id_buf = [0u8; 256];
        let mut id_dict = XpcDictValueBuilder::new(&mut id_buf)?;
        id_dict.put_string(b"bsx_class", b"RBSAssertionIdentifier")?;
        id_dict.put_int64(b"serverPid", 1)?;
        id_dict.put_int64(b"clientPid", i64::from(client_pid))?;
        id_dict.put_uint64(b"count", count)?;
        let id_len = id_dict.finish();

        let mut b = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
        b.set_message_id(0x2000_0000);
        b.put_raw_value(b"return-value", &id_buf[..id_len])?;
        b.finish()
    }

    /// Build an empty success reply for `void_*` RunningBoard RPCs.
    pub fn build_void_ok_reply(reply_buf: &mut [u8], reply_port: u32) -> Option<usize> {
        let mut b = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
        b.set_message_id(0x2000_0000);
        b.finish()
    }

    /// Build a minimal `RBSHandshakeResponse` containing a live `RBSProcessHandle`
    /// with the caller's real `pid`, `uid`, and `audit_token`.
    pub fn build_handshake_reply(
        reply_buf: &mut [u8],
        reply_port: u32,
        pid: u32,
        uid: u32,
        exec_path: Option<&str>,
    ) -> Option<usize> {
        let mut audit_token = [0u8; 32];
        let words: [u32; 8] = [0, uid, uid, uid, uid, pid, 0, 1];
        for (i, w) in words.iter().enumerate() {
            audit_token[i * 4..(i + 1) * 4].copy_from_slice(&w.to_le_bytes());
        }

        let label = match exec_path {
            Some(p) if p.contains("SpringBoard") => "com.apple.SpringBoard",
            Some(p) if p.contains("backboardd") => "com.apple.backboardd",
            Some(p) => p.rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or("process"),
            None => "process",
        };

        let mut id_buf = [0u8; 512];
        let mut id_dict = XpcDictValueBuilder::new(&mut id_buf)?;
        id_dict.put_string(b"bsx_class", b"RBSOSServiceProcessIdentity")?;
        id_dict.put_string(b"DSER", label.as_bytes())?;
        id_dict.put_string(b"DLAB", label.as_bytes())?;
        id_dict.put_string(b"LABEL", label.as_bytes())?;
        id_dict.put_string(b"_label", label.as_bytes())?;
        id_dict.put_uint64(b"TYPE", 1)?;
        if let Some(p) = exec_path {
            id_dict.put_string(b"_executablePath", p.as_bytes())?;
        }
        let id_len = id_dict.finish();

        let mut pid_ident_buf = [0u8; 128];
        let mut pid_ident_dict = XpcDictValueBuilder::new(&mut pid_ident_buf)?;
        pid_ident_dict.put_string(b"bsx_class", b"RBSProcessIdentifier")?;
        pid_ident_dict.put_uint64(b"_pid", u64::from(pid))?;
        let pid_ident_len = pid_ident_dict.finish();

        let mut inst_buf = [0u8; 768];
        let mut inst_dict = XpcDictValueBuilder::new(&mut inst_buf)?;
        inst_dict.put_string(b"bsx_class", b"RBSProcessInstance")?;
        inst_dict.put_raw_value(b"_identity", &id_buf[..id_len])?;
        inst_dict.put_raw_value(b"_identifier", &pid_ident_buf[..pid_ident_len])?;
        let inst_len = inst_dict.finish();

        let mut handle_buf = [0u8; 1792];
        let mut handle_dict = XpcDictValueBuilder::new(&mut handle_buf)?;
        handle_dict.put_string(b"bsx_class", b"RBSProcessHandle")?;
        handle_dict.put_uint64(b"_pid", u64::from(pid))?;
        handle_dict.put_uint64(b"_data", 0)?;
        handle_dict.put_uint64(b"_euid", u64::from(uid))?;
        handle_dict.put_data(b"_auditToken", &audit_token)?;
        handle_dict.put_raw_value(b"_identity", &id_buf[..id_len])?;
        handle_dict.put_raw_value(b"_identifier", &pid_ident_buf[..pid_ident_len])?;
        handle_dict.put_raw_value(b"_instance", &inst_buf[..inst_len])?;
        let handle_len = handle_dict.finish();

        let mut resp_buf = [0u8; 2048];
        let mut resp_dict = XpcDictValueBuilder::new(&mut resp_buf)?;
        resp_dict.put_string(b"bsx_class", b"RBSHandshakeResponse")?;
        resp_dict.put_raw_value(b"_handle", &handle_buf[..handle_len])?;
        let resp_len = resp_dict.finish();

        let mut b = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
        b.set_message_id(0x2000_0000);
        b.put_raw_value(b"return-value", &resp_buf[..resp_len])?;
        b.finish()
    }
}

impl SystemService for RunningBoardService {
    fn name(&self) -> &'static str {
        "com.apple.runningboard"
    }

    fn can_handle_xpc(
        &self,
        payload: &[u8],
        remote_dest: u32,
        _process: &Process,
        connections: &[u32],
    ) -> bool {
        connections.contains(&remote_dest) && Self::parse_message(payload).is_some()
    }

    fn handle_xpc(
        &self,
        payload: &[u8],
        reply_port: u32,
        _remote_dest: u32,
        process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        if let Some((RbsRequestKind::Handshake, _)) = Self::parse_message(payload) {
            if let Some(len) =
                Self::build_handshake_reply(reply_buf, reply_port, process.pid, 0, None)
            {
                return Some(len);
            }
        }
        Some(XpcEncoder::build_rbs_unavailable_reply(
            reply_buf, reply_port,
        ))
    }

    fn handle(&self, _request: &XpcMessage) -> Option<XpcMessage> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handshake_reply_encodes_handle_and_pid() {
        let mut buf = [0u8; 2048];
        let len = RunningBoardService::build_handshake_reply(
            &mut buf,
            0x1234,
            26,
            501,
            Some("/System/Library/CoreServices/SpringBoard.app/SpringBoard"),
        )
        .expect("build_handshake_reply");
        assert!(len > 64);
        let root = XpcDecoder::parse_root(&buf[24..len]).expect("parse root");
        let resp = XpcDecoder::dictionary_get(root, b"return-value").expect("return-value");
        let cls = XpcDecoder::dictionary_get(resp, b"bsx_class")
            .and_then(XpcDecoder::string)
            .expect("bsx_class");
        assert_eq!(cls.trim_end_matches('\0'), "RBSHandshakeResponse");
        let handle = XpcDecoder::dictionary_get(resp, b"_handle").expect("_handle");
        let pid = XpcDecoder::dictionary_get(handle, b"_pid")
            .and_then(XpcDecoder::integer)
            .expect("_pid");
        assert_eq!(pid, 26);
    }

    #[test]
    fn acquire_assertion_reply_encodes_identifier() {
        let mut buf = [0u8; 512];
        let len = RunningBoardService::build_acquire_assertion_reply(&mut buf, 0x2222, 27, 42)
            .expect("build_acquire_assertion_reply");
        let root = XpcDecoder::parse_root(&buf[24..len]).expect("parse root");
        let rv = XpcDecoder::dictionary_get(root, b"return-value").expect("return-value");
        let cls = XpcDecoder::dictionary_get(rv, b"bsx_class")
            .and_then(XpcDecoder::string)
            .expect("bsx_class");
        assert_eq!(cls.trim_end_matches('\0'), "RBSAssertionIdentifier");
        let cpid = XpcDecoder::dictionary_get(rv, b"clientPid")
            .and_then(XpcDecoder::integer)
            .expect("clientPid");
        assert_eq!(cpid, 27);
        let cnt = XpcDecoder::dictionary_get(rv, b"count")
            .and_then(XpcDecoder::integer)
            .expect("count");
        assert_eq!(cnt, 42);
    }
}
