use super::system_service::{MachServiceResult, SystemService, XpcMessage};
use crate::darwin::Process;
use crate::xpc::{
    Value, XpcDecoder, XpcDictValueBuilder, XpcEncoder, XpcReplyBuilder, XPC_TYPE_DICTIONARY,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::RwLock;

const TASK_STATE_RUNNING: i64 = 4;
const DEBUG_STATE_NONE: i64 = 0;
const TERMINATION_RESISTANCE_NON_IDLE: i64 = 40;
const MOBILE_EUID: i64 = 501;

/// Active RunningBoard assertion tracked by [`RunningBoardDaemonService`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RbsAssertion {
    pub id: u64,
    pub pid: u32,
    pub explanation: Option<String>,
    pub target_pid: Option<u32>,
}

/// Full in-process `com.apple.runningboard` daemon service for complex iOS apps.
#[derive(Debug)]
pub struct RunningBoardDaemonService {
    port: AtomicU32,
    next_assertion_id: AtomicU64,
    assertions: RwLock<HashMap<u64, RbsAssertion>>,
}

impl Default for RunningBoardDaemonService {
    fn default() -> Self {
        Self::new()
    }
}

impl RunningBoardDaemonService {
    pub fn new() -> Self {
        Self {
            port: AtomicU32::new(0),
            next_assertion_id: AtomicU64::new(1),
            assertions: RwLock::new(HashMap::new()),
        }
    }

    pub fn active_assertion_count(&self) -> usize {
        self.assertions
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    fn is_rbs_xpc(payload: &[u8]) -> bool {
        let Some(root) = XpcDecoder::parse_root(payload) else {
            return false;
        };
        XpcDecoder::dictionary_get(root, b"rbs_selector").is_some()
    }

    fn alloc_assertion_id(&self) -> u64 {
        self.next_assertion_id.fetch_add(1, Ordering::Relaxed)
    }

    fn extract_assertion_metadata(arg0: Option<Value<'_>>) -> (Option<String>, Option<u32>) {
        let Some(val) = arg0 else {
            return (None, None);
        };
        if val.kind == XPC_TYPE_DICTIONARY {
            let explanation = XpcDecoder::dictionary_get(val, b"explanation")
                .and_then(XpcDecoder::string)
                .map(str::to_owned);
            let target_pid = XpcDecoder::dictionary_get(val, b"target-pid")
                .or_else(|| XpcDecoder::dictionary_get(val, b"pid"))
                .and_then(XpcDecoder::integer)
                .and_then(|p| u32::try_from(p).ok());
            (explanation, target_pid)
        } else {
            (XpcDecoder::string(val).map(str::to_owned), None)
        }
    }

    fn extract_assertion_id(arg0: Option<Value<'_>>, arg1: Option<Value<'_>>) -> Option<u64> {
        for candidate in [arg0, arg1].into_iter().flatten() {
            if let Some(id) = XpcDecoder::integer(candidate) {
                return Some(id);
            }
            if candidate.kind == XPC_TYPE_DICTIONARY {
                if let Some(id) = XpcDecoder::dictionary_get(candidate, b"assertion-identifier")
                    .or_else(|| XpcDecoder::dictionary_get(candidate, b"identifier"))
                    .or_else(|| XpcDecoder::dictionary_get(candidate, b"id"))
                    .or_else(|| XpcDecoder::dictionary_get(candidate, b"rbs_assertion_id"))
                    .and_then(XpcDecoder::integer)
                {
                    return Some(id);
                }
            }
        }
        None
    }

    fn handle_handshake(
        &self,
        reply_port: u32,
        process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        let assertion_id = self.alloc_assertion_id();
        let mut nested_buf = [0u8; 256];
        let mut nested = XpcDictValueBuilder::new(&mut nested_buf)?;
        nested.put_int64(b"process-identifier", i64::from(process.pid))?;
        nested.put_int64(b"task-state", TASK_STATE_RUNNING)?;
        nested.put_int64(b"debug-state", DEBUG_STATE_NONE)?;
        nested.put_uint64(b"assertion-identifier", assertion_id)?;
        let nested_len = nested.finish();

        let mut rb = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
        rb.put_raw_value(b"return-value", &nested_buf[..nested_len])?;
        rb.put_int64(b"error", 0)?;
        rb.finish()
    }

    fn handle_acquire_assertion(
        &self,
        arg0: Option<Value<'_>>,
        reply_port: u32,
        process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        let id = self.alloc_assertion_id();
        let (explanation, target_pid) = Self::extract_assertion_metadata(arg0);
        let assertion = RbsAssertion {
            id,
            pid: process.pid,
            explanation,
            target_pid,
        };
        self.assertions
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, assertion);

        let mut rb = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
        rb.put_uint64(b"assertion-identifier", id)?;
        rb.put_uint64(b"return-value", id)?;
        rb.put_int64(b"error", 0)?;
        rb.finish()
    }

    fn handle_invalidate_assertion(
        &self,
        arg0: Option<Value<'_>>,
        arg1: Option<Value<'_>>,
        reply_port: u32,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        let removed = Self::extract_assertion_id(arg0, arg1)
            .and_then(|id| {
                self.assertions
                    .write()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id)
            })
            .is_some();

        let error_code = if removed { 0 } else { 1 };
        let mut rb = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
        rb.put_int64(b"error", error_code)?;
        rb.finish()
    }

    fn handle_states_query(
        reply_port: u32,
        process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        let mut nested_buf = [0u8; 384];
        let mut nested = XpcDictValueBuilder::new(&mut nested_buf)?;
        nested.put_int64(b"taskState", TASK_STATE_RUNNING)?;
        nested.put_int64(b"task-state", TASK_STATE_RUNNING)?;
        nested.put_int64(b"debugState", DEBUG_STATE_NONE)?;
        nested.put_int64(b"debug-state", DEBUG_STATE_NONE)?;
        nested.put_int64(b"process-identifier", i64::from(process.pid))?;
        nested.put_int64(b"pid", i64::from(process.pid))?;
        nested.put_int64(b"terminationResistance", TERMINATION_RESISTANCE_NON_IDLE)?;
        let nested_len = nested.finish();

        let mut rb = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
        rb.put_raw_value(b"return-value", &nested_buf[..nested_len])?;
        rb.put_int64(b"error", 0)?;
        rb.finish()
    }

    fn handle_process_handle_query(
        reply_port: u32,
        process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        let mut nested_buf = [0u8; 384];
        let mut nested = XpcDictValueBuilder::new(&mut nested_buf)?;
        nested.put_int64(b"pid", i64::from(process.pid))?;
        nested.put_int64(b"process-identifier", i64::from(process.pid))?;
        nested.put_int64(b"taskState", TASK_STATE_RUNNING)?;
        nested.put_int64(b"task-state", TASK_STATE_RUNNING)?;
        nested.put_int64(b"debugState", DEBUG_STATE_NONE)?;
        nested.put_int64(b"debug-state", DEBUG_STATE_NONE)?;
        nested.put_int64(b"euid", MOBILE_EUID)?;
        nested.put_bool(b"isReported", true)?;
        let nested_len = nested.finish();

        let mut rb = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
        rb.put_raw_value(b"return-value", &nested_buf[..nested_len])?;
        rb.put_int64(b"error", 0)?;
        rb.finish()
    }

    fn handle_limitations_query(reply_port: u32, reply_buf: &mut [u8]) -> Option<usize> {
        let mut rb = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
        rb.put_empty_array(b"return-value")?;
        rb.put_int64(b"error", 0)?;
        rb.finish()
    }

    fn handle_empty_dict_ok(reply_port: u32, reply_buf: &mut [u8]) -> Option<usize> {
        let mut rb = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
        rb.put_empty_dict(b"return-value")?;
        rb.put_int64(b"error", 0)?;
        rb.finish()
    }

    fn handle_bool_ok(reply_port: u32, value: bool, reply_buf: &mut [u8]) -> Option<usize> {
        let mut rb = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
        rb.put_bool(b"return-value", value)?;
        rb.put_int64(b"error", 0)?;
        rb.finish()
    }

    fn handle_host_pid_query(
        reply_port: u32,
        process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        let mut rb = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
        rb.put_int64(b"return-value", i64::from(process.pid))?;
        rb.put_int64(b"error", 0)?;
        rb.finish()
    }
}

impl SystemService for RunningBoardDaemonService {
    fn name(&self) -> &'static str {
        "com.apple.runningboard"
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

    fn handle_mach(
        &self,
        request: &[u8],
        remote_dest: u32,
        _process: &Process,
        _reply_buf: &mut [u8],
    ) -> Option<MachServiceResult> {
        let port = self.port.load(Ordering::Acquire);
        if port == 0 || port != remote_dest || request.len() < 24 {
            return None;
        }
        let reply_port = u32::from_le_bytes(request[12..16].try_into().ok()?);
        if reply_port == 0 {
            Some(MachServiceResult::Accepted)
        } else {
            None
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
        (port != 0 && port == remote_dest)
            || (connections.contains(&remote_dest) && Self::is_rbs_xpc(payload))
    }

    fn handle_xpc(
        &self,
        payload: &[u8],
        reply_port: u32,
        _remote_dest: u32,
        process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        let Some(root) = XpcDecoder::parse_root(payload) else {
            return Some(XpcEncoder::build_connection_invalid_reply(
                reply_buf, reply_port,
            ));
        };
        let Some(selector_val) = XpcDecoder::dictionary_get(root, b"rbs_selector") else {
            return Some(XpcEncoder::build_connection_invalid_reply(
                reply_buf, reply_port,
            ));
        };
        let Some(selector) = XpcDecoder::string(selector_val) else {
            return Some(XpcEncoder::build_connection_invalid_reply(
                reply_buf, reply_port,
            ));
        };

        let arg0 = XpcDecoder::dictionary_get(root, b"rbs_argument_0");
        let arg1 = XpcDecoder::dictionary_get(root, b"rbs_argument_1");

        match selector {
            "handshakeWithRequest:" | "handshake" => {
                self.handle_handshake(reply_port, process, reply_buf)
            }
            "acquireAssertion:error:"
            | "acquireAssertion:"
            | "acquireAssertionWithDescriptor:error:" => {
                self.handle_acquire_assertion(arg0, reply_port, process, reply_buf)
            }
            "invalidateAssertion:"
            | "invalidateAssertion:error:"
            | "invalidateAssertionWithIdentifier:"
            | "invalidateAssertionWithIdentifier:error:" => {
                self.handle_invalidate_assertion(arg0, arg1, reply_port, reply_buf)
            }
            "statesForPredicate:descriptor:error:"
            | "statesForPredicate:withDescriptor:error:" => {
                Self::handle_states_query(reply_port, process, reply_buf)
            }
            "handleForKey:fetchIfNeeded:"
            | "handleForPredicate:error:"
            | "handleForIdentifier:error:" => {
                Self::handle_process_handle_query(reply_port, process, reply_buf)
            }
            "limitationsForInstance:error:"
            | "preventLaunchPredicatesWithError:"
            | "busyExtensionInstancesFromSet:error:" => {
                Self::handle_limitations_query(reply_port, reply_buf)
            }
            "infoPlistResultForInstance:forKeys:error:"
            | "assertionDescriptorsByPidWithFlattenedAttributes:error:"
            | "lastExitContextForInstance:error:" => {
                Self::handle_empty_dict_ok(reply_port, reply_buf)
            }
            "isIdentityAnAngel:" => Self::handle_bool_ok(reply_port, false, reply_buf),
            "subscribeToProcessStateChangesWithConfiguration:error:"
            | "subscribeToProcessDeath:handler:" => {
                Self::handle_bool_ok(reply_port, true, reply_buf)
            }
            "hostPidForProcess:error:" => {
                Self::handle_host_pid_query(reply_port, process, reply_buf)
            }
            _ => Some(XpcEncoder::build_rbs_unavailable_reply(
                reply_buf, reply_port,
            )),
        }
    }

    fn handle(&self, _request: &XpcMessage) -> Option<XpcMessage> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xpc::XPC_TYPE_ARRAY;

    fn build_rbs_request(selector: &[u8], arg0: Option<&[u8]>) -> Vec<u8> {
        let mut buf = [0u8; 512];
        let mut b = XpcReplyBuilder::new_simple(&mut buf, 0x103).expect("builder");
        b.put_string(b"rbs_selector", selector).expect("selector");
        if let Some(raw) = arg0 {
            b.put_raw_value(b"rbs_argument_0", raw).expect("arg0");
        }
        let total = b.finish().expect("finish");
        buf[24..total].to_vec()
    }

    #[test]
    fn bootstrap_port_allocation_is_idempotent() {
        let proc = Process::new(42, 1, 42);
        let svc = RunningBoardDaemonService::new();

        let p1 = svc.bootstrap_port(&proc).expect("allocated port");
        let p2 = svc.bootstrap_port(&proc).expect("reused port");
        assert_ne!(p1, 0);
        assert_eq!(p1, p2);
        assert!(proc.ports.has_receive(p1));
    }

    #[test]
    fn handle_mach_accepts_one_way_and_defers_rpc() {
        let proc = Process::new(42, 1, 42);
        let svc = RunningBoardDaemonService::new();
        let port = svc.bootstrap_port(&proc).expect("port");
        let mut reply_buf = [0u8; 256];

        let mut one_way = [0u8; 24];
        one_way[12..16].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(
            svc.handle_mach(&one_way, port, &proc, &mut reply_buf),
            Some(MachServiceResult::Accepted)
        );

        let mut rpc = [0u8; 24];
        rpc[12..16].copy_from_slice(&0x503u32.to_le_bytes());
        assert_eq!(svc.handle_mach(&rpc, port, &proc, &mut reply_buf), None);
        assert_eq!(
            svc.handle_mach(&one_way, port + 1, &proc, &mut reply_buf),
            None
        );
    }

    #[test]
    fn can_handle_xpc_matches_port_or_rbs_connection() {
        let proc = Process::new(42, 1, 42);
        let svc = RunningBoardDaemonService::new();
        let port = svc.bootstrap_port(&proc).expect("port");
        let req = build_rbs_request(b"handshake", None);

        assert!(svc.can_handle_xpc(&req, port, &proc, &[]));
        assert!(svc.can_handle_xpc(&req, 0x903, &proc, &[0x903]));
        assert!(!svc.can_handle_xpc(&[], 0x903, &proc, &[0x903]));
        assert!(!svc.can_handle_xpc(&req, 0x903, &proc, &[0x803]));
    }

    #[test]
    fn handshake_returns_process_state_and_assertion_id() {
        let proc = Process::new(77, 1, 77);
        let svc = RunningBoardDaemonService::new();

        for selector in [b"handshakeWithRequest:".as_slice(), b"handshake".as_slice()] {
            let req = build_rbs_request(selector, None);
            let mut reply_buf = [0u8; 512];
            let len = svc
                .handle_xpc(&req, 0x203, 0x103, &proc, &mut reply_buf)
                .expect("handshake reply");
            let root = XpcDecoder::parse_root(&reply_buf[24..len]).expect("valid xpc reply");
            assert_eq!(
                XpcDecoder::dictionary_get(root, b"error").and_then(XpcDecoder::int64),
                Some(0)
            );
            let ret = XpcDecoder::dictionary_get(root, b"return-value").expect("return-value");
            assert_eq!(ret.kind, XPC_TYPE_DICTIONARY);
            assert_eq!(
                XpcDecoder::dictionary_get(ret, b"process-identifier").and_then(XpcDecoder::int64),
                Some(77)
            );
            assert_eq!(
                XpcDecoder::dictionary_get(ret, b"task-state").and_then(XpcDecoder::int64),
                Some(4)
            );
            assert_eq!(
                XpcDecoder::dictionary_get(ret, b"debug-state").and_then(XpcDecoder::int64),
                Some(0)
            );
            assert!(XpcDecoder::dictionary_get(ret, b"assertion-identifier")
                .and_then(XpcDecoder::integer)
                .is_some());
        }
    }

    #[test]
    fn acquire_and_invalidate_assertion_lifecycle() {
        let proc = Process::new(88, 1, 88);
        let svc = RunningBoardDaemonService::new();
        assert_eq!(svc.active_assertion_count(), 0);

        let mut arg_buf = [0u8; 128];
        let mut arg_builder = XpcDictValueBuilder::new(&mut arg_buf).expect("arg dict");
        arg_builder
            .put_string(b"explanation", b"keep-alive")
            .expect("explanation");
        arg_builder.put_int64(b"target-pid", 88).expect("target-pid");
        let arg_len = arg_builder.finish();

        // Acquire first assertion
        let req1 = build_rbs_request(b"acquireAssertion:error:", Some(&arg_buf[..arg_len]));
        let mut reply_buf = [0u8; 512];
        let len1 = svc
            .handle_xpc(&req1, 0x203, 0x103, &proc, &mut reply_buf)
            .expect("acquire reply 1");
        let root1 = XpcDecoder::parse_root(&reply_buf[24..len1]).expect("valid reply 1");
        assert_eq!(
            XpcDecoder::dictionary_get(root1, b"error").and_then(XpcDecoder::int64),
            Some(0)
        );
        let id1 = XpcDecoder::dictionary_get(root1, b"assertion-identifier")
            .and_then(XpcDecoder::uint64)
            .expect("id1");

        // Acquire second assertion
        let req2 = build_rbs_request(b"acquireAssertion:", None);
        let len2 = svc
            .handle_xpc(&req2, 0x203, 0x103, &proc, &mut reply_buf)
            .expect("acquire reply 2");
        let root2 = XpcDecoder::parse_root(&reply_buf[24..len2]).expect("valid reply 2");
        let id2 = XpcDecoder::dictionary_get(root2, b"assertion-identifier")
            .and_then(XpcDecoder::uint64)
            .expect("id2");
        assert_ne!(id1, id2);
        assert_eq!(svc.active_assertion_count(), 2);

        // Invalidate first assertion by scalar uint64 in rbs_argument_0
        let mut scalar_buf = [0u8; 256];
        let mut sb = XpcReplyBuilder::new_simple(&mut scalar_buf, 0x103).expect("sb");
        sb.put_string(b"rbs_selector", b"invalidateAssertion:")
            .expect("sel");
        sb.put_uint64(b"rbs_argument_0", id1).expect("arg0");
        let scalar_len = sb.finish().expect("finish");

        let inv_len1 = svc
            .handle_xpc(&scalar_buf[24..scalar_len], 0x203, 0x103, &proc, &mut reply_buf)
            .expect("invalidate 1");
        let inv_root1 = XpcDecoder::parse_root(&reply_buf[24..inv_len1]).expect("valid inv 1");
        assert_eq!(
            XpcDecoder::dictionary_get(inv_root1, b"error").and_then(XpcDecoder::int64),
            Some(0)
        );
        assert_eq!(svc.active_assertion_count(), 1);

        // Invalidating the same assertion again returns error = 1
        let inv_len_dup = svc
            .handle_xpc(&scalar_buf[24..scalar_len], 0x203, 0x103, &proc, &mut reply_buf)
            .expect("invalidate dup");
        let inv_root_dup =
            XpcDecoder::parse_root(&reply_buf[24..inv_len_dup]).expect("valid inv dup");
        assert_eq!(
            XpcDecoder::dictionary_get(inv_root_dup, b"error").and_then(XpcDecoder::int64),
            Some(1)
        );

        // Invalidate second assertion via invalidateAssertionWithIdentifier: with dict
        let mut dict_arg_buf = [0u8; 128];
        let mut db = XpcDictValueBuilder::new(&mut dict_arg_buf).expect("db");
        db.put_uint64(b"assertion-identifier", id2).expect("id2");
        let dict_arg_len = db.finish();
        let req_inv2 = build_rbs_request(
            b"invalidateAssertionWithIdentifier:",
            Some(&dict_arg_buf[..dict_arg_len]),
        );
        let inv_len2 = svc
            .handle_xpc(&req_inv2, 0x203, 0x103, &proc, &mut reply_buf)
            .expect("invalidate 2");
        let inv_root2 = XpcDecoder::parse_root(&reply_buf[24..inv_len2]).expect("valid inv 2");
        assert_eq!(
            XpcDecoder::dictionary_get(inv_root2, b"error").and_then(XpcDecoder::int64),
            Some(0)
        );
        assert_eq!(svc.active_assertion_count(), 0);
    }

    #[test]
    fn state_limitation_and_host_pid_queries() {
        let proc = Process::new(123, 1, 123);
        let svc = RunningBoardDaemonService::new();
        let mut reply_buf = [0u8; 512];

        // statesForPredicate:descriptor:error:
        let states_req = build_rbs_request(b"statesForPredicate:descriptor:error:", None);
        let states_len = svc
            .handle_xpc(&states_req, 0x203, 0x103, &proc, &mut reply_buf)
            .expect("states reply");
        let states_root = XpcDecoder::parse_root(&reply_buf[24..states_len]).expect("states root");
        assert_eq!(
            XpcDecoder::dictionary_get(states_root, b"error").and_then(XpcDecoder::int64),
            Some(0)
        );
        let states_ret =
            XpcDecoder::dictionary_get(states_root, b"return-value").expect("states return-value");
        assert_eq!(
            XpcDecoder::dictionary_get(states_ret, b"taskState").and_then(XpcDecoder::int64),
            Some(4)
        );
        assert_eq!(
            XpcDecoder::dictionary_get(states_ret, b"debugState").and_then(XpcDecoder::int64),
            Some(0)
        );
        assert_eq!(
            XpcDecoder::dictionary_get(states_ret, b"process-identifier")
                .and_then(XpcDecoder::int64),
            Some(123)
        );

        // limitationsForInstance:error:
        let lim_req = build_rbs_request(b"limitationsForInstance:error:", None);
        let lim_len = svc
            .handle_xpc(&lim_req, 0x203, 0x103, &proc, &mut reply_buf)
            .expect("limitations reply");
        let lim_root = XpcDecoder::parse_root(&reply_buf[24..lim_len]).expect("lim root");
        assert_eq!(
            XpcDecoder::dictionary_get(lim_root, b"error").and_then(XpcDecoder::int64),
            Some(0)
        );
        let lim_ret =
            XpcDecoder::dictionary_get(lim_root, b"return-value").expect("lim return-value");
        assert_eq!(lim_ret.kind, XPC_TYPE_ARRAY);
        assert_eq!(lim_ret.count, 0);

        // hostPidForProcess:error:
        let pid_req = build_rbs_request(b"hostPidForProcess:error:", None);
        let pid_len = svc
            .handle_xpc(&pid_req, 0x203, 0x103, &proc, &mut reply_buf)
            .expect("hostPid reply");
        let pid_root = XpcDecoder::parse_root(&reply_buf[24..pid_len]).expect("pid root");
        assert_eq!(
            XpcDecoder::dictionary_get(pid_root, b"error").and_then(XpcDecoder::int64),
            Some(0)
        );
        assert_eq!(
            XpcDecoder::dictionary_get(pid_root, b"return-value").and_then(XpcDecoder::int64),
            Some(123)
        );
    }

    #[test]
    fn unknown_selector_falls_back_to_rbs_unavailable() {
        let proc = Process::new(55, 1, 55);
        let svc = RunningBoardDaemonService::new();
        let req = build_rbs_request(b"someUnknownSelector:", None);
        let mut reply_buf = [0u8; 512];

        let len = svc
            .handle_xpc(&req, 0x203, 0x103, &proc, &mut reply_buf)
            .expect("unavailable reply");
        let root = XpcDecoder::parse_root(&reply_buf[24..len]).expect("valid unavailable reply");
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"__RBSXPCError__").and_then(XpcDecoder::int64),
            Some(1)
        );
    }

    #[test]
    fn process_handle_queries_and_invalidate_error_selector() {
        let proc = Process::new(202, 1, 202);
        let svc = RunningBoardDaemonService::new();
        let mut reply_buf = [0u8; 512];

        for sel in [
            b"handleForIdentifier:error:".as_slice(),
            b"handleForPredicate:error:".as_slice(),
            b"handleForKey:fetchIfNeeded:".as_slice(),
        ] {
            let req = build_rbs_request(sel, None);
            let len = svc
                .handle_xpc(&req, 0x203, 0x103, &proc, &mut reply_buf)
                .expect("handle reply");
            let root = XpcDecoder::parse_root(&reply_buf[24..len]).expect("parse");
            assert_eq!(
                XpcDecoder::dictionary_get(root, b"error").and_then(XpcDecoder::int64),
                Some(0)
            );
            let ret = XpcDecoder::dictionary_get(root, b"return-value").expect("return-value");
            assert_eq!(
                XpcDecoder::dictionary_get(ret, b"pid").and_then(XpcDecoder::int64),
                Some(202)
            );
            assert_eq!(
                XpcDecoder::dictionary_get(ret, b"taskState").and_then(XpcDecoder::int64),
                Some(TASK_STATE_RUNNING)
            );
            assert_eq!(
                XpcDecoder::dictionary_get(ret, b"isReported").and_then(XpcDecoder::bool_val),
                Some(true)
            );
        }

        // Acquire and invalidate via invalidateAssertion:error:
        let acq = build_rbs_request(b"acquireAssertionWithDescriptor:error:", None);
        let acq_len = svc
            .handle_xpc(&acq, 0x203, 0x103, &proc, &mut reply_buf)
            .expect("acquire");
        let acq_root = XpcDecoder::parse_root(&reply_buf[24..acq_len]).expect("parse acq");
        let id = XpcDecoder::dictionary_get(acq_root, b"return-value")
            .and_then(XpcDecoder::uint64)
            .expect("return-value id");
        assert_eq!(svc.active_assertion_count(), 1);

        let mut inv_buf = [0u8; 256];
        let mut ib = XpcReplyBuilder::new_simple(&mut inv_buf, 0x103).expect("ib");
        ib.put_string(b"rbs_selector", b"invalidateAssertion:error:")
            .expect("sel");
        ib.put_uint64(b"rbs_argument_0", id).expect("id");
        let inv_req_len = ib.finish().expect("finish");
        let inv_len = svc
            .handle_xpc(&inv_buf[24..inv_req_len], 0x203, 0x103, &proc, &mut reply_buf)
            .expect("inv");
        let inv_root = XpcDecoder::parse_root(&reply_buf[24..inv_len]).expect("parse inv");
        assert_eq!(
            XpcDecoder::dictionary_get(inv_root, b"error").and_then(XpcDecoder::int64),
            Some(0)
        );
        assert_eq!(svc.active_assertion_count(), 0);
    }
}
