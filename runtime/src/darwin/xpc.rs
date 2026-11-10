//! Bounded local XPC transport for Darwin compatibility.
//! No allocation or blocking host locks on the synchronous trap path.
//! System services are resolved through `BootstrapNamespace` and `SystemService`.

use super::{Process, TrapFrame};
#[cfg(test)]
use crate::services::runningboard::RbsRequestKind;
use crate::services::system_service::MachServiceResult;
#[cfg(test)]
use crate::services::CfprefsdService;
#[cfg(test)]
use crate::services::RunningBoardService;
#[cfg(test)]
use crate::xpc::Value;
use crate::xpc::{XpcDecoder, XpcEncoder, XPC_TYPE_STRING};
use std::cell::UnsafeCell;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

const INVALID_DATA: u32 = 0x10000002;
const SEND_INVALID_DEST: u32 = 0x10000003;
const SEND_TIMED_OUT: u32 = 0x10000004;
const RCV_TOO_LARGE: u32 = 0x10004004;
const RCV_INVALID_DATA: u32 = 0x10004008;
const REPLY_CAPACITY: usize = 8;
const LOCAL_MESSAGE_CAPACITY: usize = 8;
const LOCAL_MESSAGE_BODY_CAPACITY: usize = 4096;
const MAX_TRAILER_SIZE: usize = 68;
const LOCAL_MESSAGE_BYTES: usize = LOCAL_MESSAGE_BODY_CAPACITY + MAX_TRAILER_SIZE;
const LAUNCHD_CHECK_IN: u32 = 0x4000_0325;
const LAUNCHD_USER_SESSIONS_INFO: u32 = 0x4000_0388;
// Named BoardServices listeners declared in com.apple.SpringBoard.plist.
const SPRINGBOARD_LISTENERS: [&[u8]; 4] = [
    b"com.apple.frontboard.systemappservices",
    b"com.apple.posterboardui.services",
    b"com.apple.siri.activation.service",
    b"com.apple.usernotifications.systemservice",
];

/// Zero-allocation bounded stack buffer for logging on the trap hot-path.
pub(crate) struct FixedWriter<const N: usize> {
    buf: [u8; N],
    len: usize,
}

/// One-line guest-stderr diagnostic used by trap-path witnesses.
pub(crate) fn console_line(process: &Process, line: std::fmt::Arguments<'_>) {
    if let Some(console) = process.console {
        let mut writer = FixedWriter::<256>::new();
        let _ = std::io::Write::write_fmt(&mut writer, line);
        let _ = std::io::Write::write_all(&mut writer, b"\n");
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

impl<const N: usize> FixedWriter<N> {
    pub(crate) fn new() -> Self {
        Self {
            buf: [0; N],
            len: 0,
        }
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}

impl<const N: usize> Write for FixedWriter<N> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let remaining = self.buf.len().saturating_sub(self.len);
        let to_copy = data.len().min(remaining);
        self.buf[self.len..self.len + to_copy].copy_from_slice(&data[..to_copy]);
        self.len += to_copy;
        Ok(to_copy)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[derive(Clone, Copy, Default)]
enum ReplySender {
    #[default]
    LocalProcess,
    // The compatibility kernel owns the guest's bootstrap namespace.
    Bootstrap,
}

#[derive(Clone, Copy)]
struct PendingReply {
    bytes: [u8; 2048],
    length: usize,
    port: u32,
    sender: ReplySender,
}

impl Default for PendingReply {
    fn default() -> Self {
        Self {
            bytes: [0; 2048],
            length: 0,
            port: 0,
            sender: ReplySender::LocalProcess,
        }
    }
}

// Ordinary local Mach messages (not XPC replies) have a separate FIFO. They
// share the bounded transport claim and notification epoch so a sender on one
// guest thread can wake a RunLoop receive on another without host allocation.
#[derive(Clone, Copy)]
struct LocalMessage {
    bytes: [u8; LOCAL_MESSAGE_BYTES],
    length: usize,
    port: u32,
}

impl Default for LocalMessage {
    fn default() -> Self {
        Self {
            bytes: [0; LOCAL_MESSAGE_BYTES],
            length: 0,
            port: 0,
        }
    }
}

struct Buffers {
    request: [u8; 4096],
    replies: [PendingReply; REPLY_CAPACITY],
    reply_count: usize,
    local_messages: [LocalMessage; LOCAL_MESSAGE_CAPACITY],
    local_message_count: usize,
    connections: [u32; 8],
    /// The launchd-pipe endpoint handed to the guest after the "w00t"
    /// registration. Modern (launchd-managed) bootstrap lookups arrive here.
    pipe_port: u32,
    springboard_listeners: [u32; SPRINGBOARD_LISTENERS.len()],
}

pub(crate) struct State {
    busy: AtomicBool,
    buffers: UnsafeCell<Buffers>,
    pub(crate) ready: Condvar,
    pub(crate) epoch: Mutex<u64>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            busy: AtomicBool::new(false),
            ready: Condvar::new(),
            epoch: Mutex::new(0),
            buffers: UnsafeCell::new(Buffers {
                request: [0; 4096],
                replies: [PendingReply::default(); REPLY_CAPACITY],
                reply_count: 0,
                local_messages: [LocalMessage::default(); LOCAL_MESSAGE_CAPACITY],
                local_message_count: 0,
                connections: [0; 8],
                pipe_port: 0,
                springboard_listeners: [0; SPRINGBOARD_LISTENERS.len()],
            }),
        }
    }
}

// Every access to the buffers is guarded by a nonblocking atomic claim. A
// nested/concurrent trap fails rather than aliasing mutable buffers or spinning.
unsafe impl Sync for State {}
struct Claim<'a>(&'a AtomicBool);
impl Drop for Claim<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl State {
    pub(super) fn notify(&self) {
        let mut epoch = self.epoch.lock().unwrap_or_else(|e| e.into_inner());
        *epoch = epoch.wrapping_add(1);
        self.ready.notify_all();
    }

    pub(super) fn notification_epoch(&self) -> u64 {
        *self.epoch.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn wait_for_notification(&self, observed: u64, timeout: Option<Duration>) -> u64 {
        let epoch = self.epoch.lock().unwrap_or_else(|e| e.into_inner());
        if *epoch != observed {
            return *epoch;
        }
        let epoch = match timeout {
            Some(duration) => {
                self.ready
                    .wait_timeout(epoch, duration)
                    .unwrap_or_else(|e| e.into_inner())
                    .0
            }
            None => self.ready.wait(epoch).unwrap_or_else(|e| e.into_inner()),
        };
        *epoch
    }

    fn with<T>(&self, operation: impl FnOnce(&mut Buffers) -> T) -> Option<T> {
        self.busy
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .ok()?;
        let _claim = Claim(&self.busy);
        Some(operation(unsafe { &mut *self.buffers.get() }))
    }
}

impl Buffers {
    fn push_reply(
        &mut self,
        port: u32,
        sender: ReplySender,
        build: impl FnOnce(&mut [u8]) -> usize,
    ) -> bool {
        if self.reply_count == self.replies.len() {
            return false;
        }
        let reply = &mut self.replies[self.reply_count];
        reply.bytes.fill(0);
        reply.port = port;
        reply.sender = sender;
        reply.length = build(&mut reply.bytes);
        self.reply_count += 1;
        true
    }

    fn remove_reply(&mut self, index: usize) {
        for position in index..self.reply_count - 1 {
            self.replies[position] = self.replies[position + 1];
        }
        self.reply_count -= 1;
        self.replies[self.reply_count] = PendingReply::default();
    }

    fn remove_local_message(&mut self, index: usize) {
        for position in index..self.local_message_count - 1 {
            self.local_messages[position] = self.local_messages[position + 1];
        }
        self.local_message_count -= 1;
        self.local_messages[self.local_message_count] = LocalMessage::default();
    }
}

#[inline]
pub(crate) fn word(bytes: &[u8], at: usize) -> Option<u32> {
    XpcDecoder::word(bytes, at)
}

#[inline]
pub(crate) fn put(bytes: &mut [u8], at: usize, value: u32) {
    XpcEncoder::put_word(bytes, at, value);
}

#[cfg(test)]
#[inline]
pub(crate) fn padded(size: usize) -> Option<usize> {
    XpcDecoder::padded(size)
}

#[cfg(test)]
#[inline]
pub(crate) fn value<'a>(
    bytes: &'a [u8],
    cursor: &mut usize,
    depth: u32,
    budget: &mut u32,
) -> Option<Value<'a>> {
    XpcDecoder::parse_value(bytes, cursor, depth, budget)
}

#[cfg(test)]
#[inline]
pub(crate) fn dictionary_get<'a>(dictionary: Value<'a>, name: &[u8]) -> Option<Value<'a>> {
    XpcDecoder::dictionary_get(dictionary, name)
}

#[cfg(test)]
#[inline]
pub(crate) fn integer(val: Value<'_>) -> Option<u64> {
    XpcDecoder::integer(val)
}

#[inline]
pub(super) fn bootstrap_lookup_name(bytes: &[u8]) -> Option<&[u8]> {
    XpcDecoder::bootstrap_lookup_name(bytes)
}

#[cfg(test)]
#[inline]
pub(crate) fn preferences_read(bytes: &[u8]) -> Option<u32> {
    CfprefsdService::parse_read_request(bytes)
}

#[cfg(test)]
#[inline]
pub(crate) fn rbs_message(bytes: &[u8]) -> Option<(RbsRequestKind, Option<Value<'_>>)> {
    RunningBoardService::parse_message(bytes)
}

#[inline]
fn bootstrap_service_reply(
    bytes: &mut [u8],
    port: u32,
    service: u32,
    request_pid: u32,
    request_execcnt: u32,
) -> usize {
    XpcEncoder::build_bootstrap_service_reply(bytes, port, service, request_pid, request_execcnt)
}

#[inline]
fn bootstrap_lookup_error(bytes: &mut [u8], port: u32, process: &Process) -> usize {
    XpcEncoder::build_bootstrap_lookup_error(bytes, port, process.pid, process.thread_id as u32)
}

#[cfg(test)]
#[inline]
fn rbs_unavailable_reply(bytes: &mut [u8], port: u32) -> usize {
    XpcEncoder::build_rbs_unavailable_reply(bytes, port)
}

#[cfg(test)]
#[inline]
fn unavailable_reply(bytes: &mut [u8], port: u32) -> usize {
    XpcEncoder::build_preferences_unavailable_reply(bytes, port)
}

pub(super) fn send(process: &Process, frame: &TrapFrame, address: u64, size: usize) -> Option<u32> {
    if !(24..=4096).contains(&size) {
        return None;
    }
    let read = process.copy_in?;
    let result = process.xpc.with(|buffers| {
        if unsafe {
            read(
                process.host_context,
                address,
                buffers.request.as_mut_ptr(),
                size,
            )
        } != 0
        {
            return Some(INVALID_DATA);
        }
        let request = &buffers.request[..size];
        if word(request, 8) == Some(0x403) {
            if let Some(console) = process.console {
                let mut writer = FixedWriter::<512>::new();
                let _ = write!(writer, "CASGetDisplays raw:");
                for index in 0..6 {
                    let _ = write!(writer, " {:x}", word(request, index * 4).unwrap_or(0));
                }
                let _ = write!(writer, " expected: {:x} {:x} {:x} {:x} {:x} {:x}\n",
                    frame.arguments[2] as u32, size as u32, frame.arguments[3] as u32,
                    (frame.arguments[3] >> 32) as u32, frame.arguments[4] as u32,
                    (frame.arguments[4] >> 32) as u32);
                unsafe {
                    console(process.host_context, 2, writer.as_bytes().as_ptr(), writer.as_bytes().len());
                }
            }
        }
        if word(request, 0)? != frame.arguments[2] as u32
            || (word(request, 4)? != 0 && word(request, 4)? != size as u32)
            || word(request, 8)? != frame.arguments[3] as u32
            || word(request, 12)? != (frame.arguments[3] >> 32) as u32
            || word(request, 16)? != frame.arguments[4] as u32
            || word(request, 20)? != (frame.arguments[4] >> 32) as u32
        {
            return Some(INVALID_DATA);
        }
        let id = word(request, 20)?;
        if let Some(console) = process.console {
            let mut writer = FixedWriter::<512>::new();
            let _ = write!(
                writer,
                "xpc send: id=0x{:x} size={} remote=0x{:x}",
                id, size, frame.arguments[3] as u32
            );
            let _ = write!(writer, " hex:");
            for byte in request.iter().take(size.min(64)) {
                let _ = write!(writer, "{:02x}", byte);
            }
            if size >= 40 {
                let payload = &request[24..];
                if word(payload, 0) == Some(0x4058_5043) {
                    let mut cursor = 8;
                    if let Some(root) = XpcDecoder::parse_value(payload, &mut cursor, 0, &mut 256) {
                        if root.kind == 0xf000 {
                            let mut k_cur = 0;
                            let mut budget = 256;
                            for _ in 0..root.count.min(8) {
                                if let Some(k) = XpcDecoder::key(root.body, &mut k_cur) {
                                    if let Some(v) = XpcDecoder::parse_value(
                                        root.body,
                                        &mut k_cur,
                                        0,
                                        &mut budget,
                                    ) {
                                        let k_str = std::str::from_utf8(k).unwrap_or("");
                                        let _ = write!(writer, " k={}", k_str);
                                        if v.kind == 0x9000 {
                                            let s = std::str::from_utf8(
                                                v.body.strip_suffix(b"\0").unwrap_or(v.body),
                                            )
                                            .unwrap_or("");
                                            let _ = write!(writer, ":{}", s);
                                        }
                                    }
                                }
                            }
                            let _ = writeln!(writer);
                        }
                    }
                }
            }
            unsafe {
                console(
                    process.host_context,
                    2,
                    writer.as_bytes().as_ptr(),
                    writer.as_bytes().len(),
                );
            }
        }
        if id == 0x7730_3074 {
            // Ground-truth dump of the pipe-registration message (full wire
            // bytes) before validation, for the native reference capture.
            if let Some(console) = process.console {
                let mut writer = FixedWriter::<192>::new();
                let _ = write!(writer, "pipe reg msg:");
                for byte in request.iter().take(52) {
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
            if size != 52 || word(request, 0)? & 0x8000_ffff != 0x8000_0013 {
                return None;
            }
            // Descriptor layout per XNU osfmk/mach/message.h (LP64 userspace
            // keeps pad1, so a port descriptor is 12 bytes):
            //   name u32 @+0, pad1 u32 @+4, pad2 u16 @+8, disposition u8 @+10,
            //   type u8 @+11. With count==2 and 24 bytes of descriptor space,
            //   both descriptors are 12-byte slots. disposition 20 =
            //   MACH_MSG_TYPE_MAKE_SEND (a port-RIGHT transfer, NOT a fileport).
            let receive = word(request, 28)?;
            let aux = word(request, 40)?;
            let tail1 = word(request, 36)?;
            let tail2 = word(request, 48)?;
            let disp1 = tail1 >> 16 & 0xff; // byte 38
            let type1 = tail1 >> 24 & 0xff; // byte 39
            let disp2 = tail2 >> 16 & 0xff; // byte 50
            let type2 = tail2 >> 24 & 0xff; // byte 51
            if let Some(console) = process.console {
                let mut writer = FixedWriter::<160>::new();
                let _ = writeln!(
                    writer,
                    "pipe reg parsed: d1 name=0x{:x} pad2=0x{:x} disp={} type={} | d2 name=0x{:x} disp={} type={}",
                    receive,
                    tail1 & 0xffff,
                    disp1,
                    type1,
                    aux,
                    disp2,
                    type2
                );
                unsafe {
                    console(
                        process.host_context,
                        2,
                        writer.as_bytes().as_ptr(),
                        writer.as_bytes().len(),
                    );
                }
            }
            // Only the proven port-descriptor shape is accepted; anything else
            // is an explicit protocol error, not a silent drop.
            if type1 != 0 || type2 != 0 {
                if let Some(console) = process.console {
                    let mut writer = FixedWriter::<96>::new();
                    let _ = writeln!(
                        writer,
                        "pipe reg REJECTED: non-port descriptor type {}/{}",
                        type1, type2
                    );
                    unsafe {
                        console(
                            process.host_context,
                            2,
                            writer.as_bytes().as_ptr(),
                            writer.as_bytes().len(),
                        );
                    }
                }
                return None;
            }
            if !process.ports.has_receive(receive) {
                return None;
            }
            if buffers.connections.contains(&receive) {
                return Some(0);
            }
            let Some(slot) = buffers.connections.iter_mut().find(|slot| **slot == 0) else {
                return Some(0);
            };
            *slot = receive;
            // Establish the pipe. Descriptor semantics (wire-verified):
            //   d1 = MOVE_RECEIVE(16) of `receive` (0x2503) - the launchd-side
            //        request port: the client SENDS pipe requests here.
            //   d2 = MAKE_SEND(20) of `client_recv` (0x2403) - the client's
            //        receive port: launchd SENDS the pipe endpoint here.
            // Until the client receives the endpoint, its connection keeps a
            // token in the send field and every modern lookup fails locally
            // with EPIPE(32). The first experiment queued the endpoint to d1;
            // the delivery witness proved the guest never receives there.
            let client_recv = aux;
            if buffers.pipe_port == 0 && process.ports.has_receive(client_recv) {
                if let Ok(pipe) = process.ports.construct(0x10) {
                    let mut msg = [0u8; 44];
                    put(&mut msg, 0, 0x8000_1200);
                    put(&mut msg, 4, 44);
                    put(&mut msg, 8, client_recv);
                    put(&mut msg, 20, 0x7730_3074);
                    put(&mut msg, 24, 1); // one port descriptor
                    put(&mut msg, 28, pipe);
                    put(&mut msg, 36, 17 << 16); // MOVE_SEND
                    if buffers.local_message_count < LOCAL_MESSAGE_CAPACITY {
                        let m = &mut buffers.local_messages[buffers.local_message_count];
                        m.bytes[..44].copy_from_slice(&msg);
                        m.length = 44;
                        m.port = client_recv;
                        buffers.local_message_count += 1;
                        buffers.pipe_port = pipe;
                        if let Some(console) = process.console {
                            let mut writer = FixedWriter::<96>::new();
                            let _ = writeln!(
                                writer,
                                "pipe established: endpoint=0x{:x} -> client_recv=0x{:x}",
                                pipe, client_recv
                            );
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
                }
            }
            return Some(0);
        }
        let reply_port = word(request, 12)?;
        if reply_port != 0 && !process.ports.has_receive(reply_port) {
            return None;
        }
        let payload = request.get(24..)?;
        let remote_dest = frame.arguments[3] as u32;
        let bootstrap = process.bootstrap_port.load(Ordering::Acquire);
        if reply_port != 0
            && (remote_dest == bootstrap || remote_dest == buffers.pipe_port)
            && matches!(id, LAUNCHD_CHECK_IN | LAUNCHD_USER_SESSIONS_INFO)
        {
            let root = XpcDecoder::parse_root(payload)?;
            if buffers.reply_count == REPLY_CAPACITY {
                return Some(SEND_TIMED_OUT);
            }
            let result = if id == LAUNCHD_CHECK_IN {
                let name = XpcDecoder::dictionary_get(root, b"name")?;
                if name.kind != XPC_TYPE_STRING {
                    return Some(INVALID_DATA);
                }
                let name = name.body.strip_suffix(b"\0")?;
                let executable = if process.executable.is_null() {
                    &[][..]
                } else {
                    // The launcher owns this immutable string for the process lifetime.
                    unsafe {
                        std::slice::from_raw_parts(
                            process.executable.cast::<u8>(),
                            process.executable_len,
                        )
                    }
                };
                match SPRINGBOARD_LISTENERS.iter().position(|entry| *entry == name) {
                    Some(index) if executable.ends_with(b"/SpringBoard.app/SpringBoard") => {
                        let port = &mut buffers.springboard_listeners[index];
                        if process.ports.has_receive(*port) {
                            Err(16) // EBUSY
                        } else {
                            process
                                .ports
                                .construct(0x10)
                                .map(|name| {
                                    *port = name;
                                    name
                                })
                                .map_err(|_| 12) // ENOMEM
                        }
                    }
                    _ => Err(3), // ESRCH
                }
            } else {
                // Optional launchd user-sessions query. Report its absence on
                // the live pipe so subsequent requests can still reach launchd.
                Err(78) // ENOSYS
            };
            buffers.push_reply(reply_port, ReplySender::Bootstrap, |reply| match result {
                Ok(port) => XpcEncoder::build_launchd_check_in_reply(reply, reply_port, port),
                Err(error) => XpcEncoder::build_launchd_error(reply, reply_port, error),
            });
            process.workqueue.machport_message_arrived(reply_port);
            process.workqueue.dispatch_manager_message_arrived();
            process.xpc.notify();
            return Some(0);
        }
        if let Some(name) = bootstrap_lookup_name(payload) {
            let name_str =
                std::str::from_utf8(name.strip_suffix(b"\0").unwrap_or(name)).unwrap_or("");
            if let Some(console) = process.console {
                let mut writer = FixedWriter::<128>::new();
                let _ = writeln!(writer, "[HarmoniosProbe] bootstrap lookup request: {}", name_str);
                unsafe {
                    console(
                        process.host_context,
                        2,
                        writer.as_bytes().as_ptr(),
                        writer.as_bytes().len(),
                    );
                }
            }
            if !process.bootstrap_namespace.is_registered(name_str) {
                if let Some(console) = process.console {
                    let mut writer = FixedWriter::<128>::new();
                    let _ = write!(writer, "bootstrap lookup unregistered service: ");
                    let _ = writer.write_all(name);
                    let _ = writer.write_all(b"\n");
                    unsafe {
                        console(
                            process.host_context,
                            2,
                            writer.as_bytes().as_ptr(),
                            writer.as_bytes().len(),
                        );
                    }
                }
                if !buffers.push_reply(reply_port, ReplySender::Bootstrap, |reply| {
                    bootstrap_lookup_error(reply, reply_port, process)
                }) {
                    return Some(SEND_TIMED_OUT);
                }
                process.workqueue.machport_message_arrived(reply_port);
                process.workqueue.dispatch_manager_message_arrived();
                process.xpc.notify();
                return Some(0);
            }
            let matched_service = process.bootstrap_namespace.get_service_by_name(name_str);
            if matched_service.is_some()
                && matched_service
                    .as_ref()
                    .and_then(|svc| svc.bootstrap_port(process))
                    .is_none()
            {
                if let Some(console) = process.console {
                    let mut writer = FixedWriter::<128>::new();
                    let _ = writeln!(
                        writer,
                        "local XPC: {} lookup dropped (no bootstrap port)",
                        name_str
                    );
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
            if let Some(service) = matched_service {
                if let Some(service_port) = service.bootstrap_port(process) {
                    if !process.ports.acquire_send(service_port) {
                        return Some(SEND_INVALID_DEST);
                    }
                    if !buffers.push_reply(reply_port, ReplySender::Bootstrap, |reply| {
                        bootstrap_service_reply(
                            reply,
                            reply_port,
                            service_port,
                            process.pid,
                            process.thread_id as u32,
                        )
                    }) {
                        return Some(SEND_TIMED_OUT);
                    }
                    process.workqueue.machport_message_arrived(reply_port);
                    process.workqueue.dispatch_manager_message_arrived();
                    process.xpc.notify();
                    if let Some(console) = process.console {
                        let mut writer = FixedWriter::<128>::new();
                        let _ =
                            writeln!(writer, "local XPC: {} lookup -> local port", service.name());
                        unsafe {
                            console(
                                process.host_context,
                                2,
                                writer.as_bytes().as_ptr(),
                                writer.as_bytes().len(),
                            );
                        }
                    }
                    return Some(0);
                }
            }
            return None;
        }

        for service in process.bootstrap_namespace.all_services() {
            let mut temp_reply = [0u8; 2048];
            match service.handle_mach(request, remote_dest, process, &mut temp_reply) {
                Some(MachServiceResult::Accepted) => return Some(0),
                Some(MachServiceResult::Reply(reply_len)) => {
                    if reply_len > temp_reply.len() {
                        return Some(INVALID_DATA);
                    }
                    if !buffers.push_reply(reply_port, ReplySender::LocalProcess, |reply| {
                        reply[..reply_len].copy_from_slice(&temp_reply[..reply_len]);
                        reply_len
                    }) {
                        return Some(SEND_TIMED_OUT);
                    }
                    process.workqueue.machport_message_arrived(reply_port);
                    process.workqueue.dispatch_manager_message_arrived();
                    process.xpc.notify();
                    return Some(0);
                }
                None => {}
            }
        }
        if id != 0x4000_0000 && id != 207 || word(request, 0)? & 0x8000_ffff != 0x1513 {
            return None;
        }

        for service in process.bootstrap_namespace.all_services() {
            if service.can_handle_xpc(payload, remote_dest, process, &buffers.connections) {
                let mut temp_reply = [0u8; 512];
                let reply_len = service
                    .handle_xpc(payload, reply_port, remote_dest, process, &mut temp_reply)
                    .unwrap_or(0);
                if !buffers.push_reply(reply_port, ReplySender::LocalProcess, |reply| {
                    reply[..reply_len].copy_from_slice(&temp_reply[..reply_len]);
                    reply_len
                }) {
                    return Some(SEND_TIMED_OUT);
                }
                process.workqueue.machport_message_arrived(reply_port);
                process.workqueue.dispatch_manager_message_arrived();
                process.xpc.notify();
                if let Some(console) = process.console {
                    let mut writer = FixedWriter::<128>::new();
                    let _ = writeln!(writer, "local XPC: {} request -> reply", service.name());
                    unsafe {
                        console(
                            process.host_context,
                            2,
                            writer.as_bytes().as_ptr(),
                            writer.as_bytes().len(),
                        );
                    }
                }
                return Some(0);
            }
        }

        if let Some(console) = process.console {
            static DROPPED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            if DROPPED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 24 {
                let mut writer = FixedWriter::<256>::new();
                let _ = writeln!(
                    writer,
                    "[HarmoniosProbe] xpc send dropped unhandled: id=0x{:x} size={} remote=0x{:x} bits=0x{:x}",
                    id,
                    size,
                    remote_dest,
                    word(request, 0).unwrap_or(0)
                );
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

        if reply_port != 0 {
            if !buffers.push_reply(reply_port, ReplySender::LocalProcess, |reply| {
                XpcEncoder::build_connection_invalid_reply(reply, reply_port)
            }) {
                return Some(SEND_TIMED_OUT);
            }
            process.workqueue.machport_message_arrived(reply_port);
            process.workqueue.dispatch_manager_message_arrived();
            process.xpc.notify();
            return Some(0);
        }

        None
    })?;
    if result == Some(0) {
        process.xpc.notify();
    }
    result
}

pub(super) fn local_message_waiting(process: &Process, port: u32) -> bool {
    let direct = process.ports.has_receive(port);
    let port_set = process.ports.has_port_set(port);
    if !direct && !port_set {
        return false;
    }
    process
        .xpc
        .with(|buffers| {
            (0..buffers.local_message_count).any(|index| {
                let member = buffers.local_messages[index].port;
                (direct && member == port)
                    || (port_set && process.ports.port_set_contains(port, member))
            })
        })
        .unwrap_or(false)
}

/// Enqueue an ordinary send-only Mach message to a receive right owned by this
/// process. Known XPC services are attempted by the caller first; this FIFO is
/// for local producers such as libdispatch's main-queue RunLoop wakeup.
pub(super) fn send_local(
    process: &Process,
    _frame: &TrapFrame,
    address: u64,
    message_size: usize,
) -> u32 {
    let Some(read) = process.copy_in else {
        return INVALID_DATA;
    };
    if address == 0 || !(24..=LOCAL_MESSAGE_BODY_CAPACITY).contains(&message_size) {
        return INVALID_DATA;
    }
    // Read the message header first so the destination port comes from the
    // message itself, not from trap-specific register semantics (mach_msg vs
    // mach_msg2 disagree on which argument carries the remote port).
    let mut header = [0u8; 24];
    if unsafe {
        read(
            process.host_context,
            address,
            header.as_mut_ptr(),
            header.len(),
        )
    } != 0
    {
        return INVALID_DATA;
    }
    let Some(port) = word(&header, 8) else {
        return INVALID_DATA;
    };
    if !process.ports.has_receive(port) {
        return SEND_INVALID_DEST;
    }
    let result = process.xpc.with(|buffers| {
        for index in (0..buffers.local_message_count).rev() {
            if !process
                .ports
                .has_receive(buffers.local_messages[index].port)
            {
                buffers.remove_local_message(index);
            }
        }
        if buffers.local_message_count == LOCAL_MESSAGE_CAPACITY {
            return SEND_TIMED_OUT;
        }
        let slot = &mut buffers.local_messages[buffers.local_message_count];
        slot.bytes.fill(0);
        slot.length = message_size;
        slot.port = port;
        if unsafe {
            read(
                process.host_context,
                address,
                slot.bytes.as_mut_ptr(),
                message_size,
            )
        } != 0
        {
            *slot = LocalMessage::default();
            return INVALID_DATA;
        }
        // Validate the destination port only. The header's msgh_size field may be
        // 0 for mach_msg2 messages (the real length comes from the trap's a[2]),
        // so comparing it against message_size would wrongly reject valid sends.
        if word(&slot.bytes, 8) != Some(port) {
            *slot = LocalMessage::default();
            return SEND_INVALID_DEST;
        }
        buffers.local_message_count += 1;
        0
    });
    if result == Some(0) {
        process.workqueue.machport_message_arrived(port);
        process.workqueue.dispatch_manager_message_arrived();
        process.xpc.notify();
    }
    // A nested/concurrent trap cannot safely alias the transport buffers. Do
    // not turn that temporary inability to enqueue into a successful send.
    result.unwrap_or(SEND_TIMED_OUT)
}

fn encode_trailer(
    process: &Process,
    bytes: &mut [u8],
    length: usize,
    trailer: usize,
    sender: ReplySender,
) {
    bytes[length..length + trailer].fill(0);
    put(bytes, length + 4, trailer as u32);
    if trailer >= 20 {
        let (uid, pid) = match sender {
            ReplySender::LocalProcess => (501, process.pid),
            ReplySender::Bootstrap => (0, 1),
        };
        put(bytes, length + 12, uid);
        put(bytes, length + 16, uid);
        if trailer >= 52 {
            for (field, value) in [
                u32::MAX,
                uid,
                uid,
                uid,
                uid,
                pid,
                100,
                process.thread_id as u32,
            ]
            .into_iter()
            .enumerate()
            {
                put(bytes, length + 20 + field * 4, value);
            }
        }
    }
}

fn requested_trailer(options: u64) -> Option<usize> {
    match (options >> 24) & 0xff {
        0 => Some(8),
        1 => Some(12),
        2 => Some(20),
        3 => Some(52),
        4 => Some(60),
        7 => Some(68),
        _ => None,
    }
}

struct ReceiveLayout {
    address: u64,
    capacity: usize,
}

fn local_receive_layout(process: &Process, frame: &TrapFrame) -> Option<ReceiveLayout> {
    let a = frame.arguments;
    if a[1] & 0x1_0000_0000 == 0 {
        return Some(ReceiveLayout {
            address: a[0],
            capacity: a[6] as u32 as usize,
        });
    }
    if a[2] >> 32 != 2 {
        return None;
    }
    let read = process.copy_in?;
    let mut vectors = [0u8; 48];
    if unsafe {
        read(
            process.host_context,
            a[0],
            vectors.as_mut_ptr(),
            vectors.len(),
        )
    } != 0
    {
        return None;
    }
    // This vertical slice carries an ordinary message, not an XPC auxiliary
    // activity vector. A nonempty auxiliary output remains explicitly outside
    // the boundary instead of being silently discarded.
    if word(&vectors, 40)? != 0 {
        return None;
    }
    let data = u64::from_le_bytes(vectors[..8].try_into().ok()?);
    let receive_address = u64::from_le_bytes(vectors[8..16].try_into().ok()?);
    Some(ReceiveLayout {
        // mach_msg_vector_t: data, rcv_addr, send_size, rcv_size.
        // A distinct overwrite buffer takes precedence over the send buffer.
        address: if receive_address != 0 {
            receive_address
        } else {
            data
        },
        capacity: word(&vectors, 20)? as usize,
    })
}

fn receive_local_once(process: &Process, frame: &TrapFrame) -> Option<u32> {
    let a = frame.arguments;
    let port = (a[5] >> 32) as u32;
    let direct = process.ports.has_receive(port);
    let port_set = process.ports.has_port_set(port);
    if !direct && !port_set {
        return None;
    }
    let layout = local_receive_layout(process, frame)?;
    if layout.address == 0 {
        return None;
    }
    let trailer = requested_trailer(a[1])?;
    let write = process.copy_out?;
    process.xpc.with(|buffers| {
        let index = (0..buffers.local_message_count).find(|index| {
            let member = buffers.local_messages[*index].port;
            (direct && member == port)
                || (port_set && process.ports.port_set_contains(port, member))
        })?;
        let message = &mut buffers.local_messages[index];
        let length = message.length;
        // Witness: deliveries to the launchd-pipe registration port show
        // whether the guest actually picks up the queued pipe endpoint.
        if message.length == 44 && word(&message.bytes, 20) == Some(0x7730_3074) {
            if let Some(console) = process.console {
                let mut writer = FixedWriter::<96>::new();
                let _ = writeln!(
                    writer,
                    "pipe endpoint delivered: recv=0x{:x} id=0x{:x}",
                    message.port,
                    word(&message.bytes, 20).unwrap_or(0)
                );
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
        // Mach delivery names the receiving port in msgh_local_port. CF's runloop
        // reads it back as livePort to recognise the main-queue dispatch wake;
        // without this it stays the sender's (NULL) reply port and the wake is
        // never serviced.
        message.bytes[12..16].copy_from_slice(&message.port.to_le_bytes());
        if layout.capacity < length + trailer {
            return Some(RCV_TOO_LARGE);
        }
        encode_trailer(
            process,
            &mut message.bytes,
            length,
            trailer,
            ReplySender::LocalProcess,
        );
        if unsafe {
            write(
                process.host_context,
                layout.address,
                message.bytes.as_ptr(),
                length + trailer,
            )
        } != 0
        {
            return Some(RCV_INVALID_DATA);
        }
        buffers.remove_local_message(index);
        process
            .workqueue
            .dispatch_manager_message_consumed(buffers.local_message_count == 0);
        Some(0)
    })?
}

fn receive_timer_once(process: &Process, frame: &TrapFrame) -> Option<u32> {
    let a = frame.arguments;
    if a[1] & 3 != 2 || a[1] & 0x1_0000_0000 != 0 {
        return None;
    }
    let port = (a[5] >> 32) as u32;
    let deadline = process.ports.timer_deadline(port)?;
    let clock = process.clock?;
    let mut now = 0u64;
    if unsafe { clock(process.host_context, 0, &mut now) } != 0 || now < deadline {
        return None;
    }
    if (a[6] as u32) < 48 {
        return Some(RCV_TOO_LARGE);
    }
    let write = process.copy_out?;
    let mut message = [0u8; 48];
    for (index, value) in [0x1513, 48, port, 0, 0, 0].into_iter().enumerate() {
        message[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    if unsafe { write(process.host_context, a[0], message.as_ptr(), message.len()) } != 0 {
        return Some(RCV_INVALID_DATA);
    }
    process.ports.cancel_timer(port).ok()?;
    Some(0)
}

pub(super) fn receive_ready(process: &Process, frame: &TrapFrame, vector: bool) -> Option<u32> {
    if !vector {
        if let Some(result) = receive_timer_once(process, frame) {
            return Some(result);
        }
        if let Some(result) = receive_once(process, frame) {
            return Some(result);
        }
    }
    receive_local_once(process, frame)
}

pub(super) fn receive(process: &Process, frame: &TrapFrame) -> Option<u32> {
    process.copy_out?;
    let a = frame.arguments;
    let vector = a[1] & 0x1_0000_0000 != 0;
    if a[1] & 3 != 2
        || (vector && a[2] >> 32 != 2)
        || requested_trailer(a[1]).is_none()
    {
        return None;
    }
    if vector && !local_receive_layout(process, frame).is_some_and(|layout| layout.address != 0) {
        return None;
    }
    let port = (a[5] >> 32) as u32;
    let (Some(leave), Some(enter)) = (process.wait_leave, process.wait_enter) else {
        return receive_ready(process, frame, vector);
    };
    if a[1] & 0x100 != 0 {
        return receive_ready(process, frame, vector);
    }
    loop {
        let observed = *process.xpc.epoch.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(result) = receive_ready(process, frame, vector) {
            return Some(result);
        }
        if process.stopping.load(Ordering::Acquire) {
            return Some(0x10004005);
        }
        if process.touch_pending.load(Ordering::Acquire) {
            return Some(0x10004003);
        }
        if !process.ports.has_receive(port) && !process.ports.has_port_set(port) {
            return Some(0x10004002);
        }
        let epoch = process.xpc.epoch.lock().unwrap_or_else(|e| e.into_inner());
        if *epoch != observed {
            continue;
        }
        // As with ulock, let another guest worker execute while the calling
        // thread waits for a real reply or local message. Never hold the
        // notification mutex while reacquiring the guest execution gate.
        unsafe {
            leave();
        }
        let (epoch, _) = process
            .xpc
            .ready
            .wait_timeout(epoch, Duration::from_millis(20))
            .unwrap_or_else(|e| e.into_inner());
        drop(epoch);
        unsafe {
            enter();
        }
    }
}

fn receive_once(process: &Process, frame: &TrapFrame) -> Option<u32> {
    let a = frame.arguments;
    if a[1] & 3 != 2 || a[1] & 0x1_0000_0000 != 0 {
        return None;
    }
    let port = (a[5] >> 32) as u32;
    let write = process.copy_out?;
    process.xpc.with(|buffers| {
        let index = (0..buffers.reply_count).find(|index| buffers.replies[*index].port == port)?;
        let trailer = requested_trailer(a[1])?;
        let length = buffers.replies[index].length;
        let capacity = a[6] as u32 as usize;
        if capacity < length + trailer {
            const MACH_RCV_LARGE: u64 = 0x4;
            // A size-probing receive leaves the reply queued and reports the
            // Mach message size (without the trailer) in msgh_size.
            if a[1] & MACH_RCV_LARGE != 0 && capacity >= 8 {
                let size = (length as u32).to_le_bytes();
                if unsafe { write(process.host_context, a[0] + 4, size.as_ptr(), size.len()) } != 0 {
                    return Some(RCV_INVALID_DATA);
                }
            }
            return Some(RCV_TOO_LARGE);
        }
        {
            let sender = buffers.replies[index].sender;
            let reply = &mut buffers.replies[index].bytes;
            encode_trailer(process, reply, length, trailer, sender);
            if word(reply, 20) == Some(0x9d8b) {
                if let Some(console) = process.console {
                    let mut writer = FixedWriter::<512>::new();
                    let _ = write!(writer, "CASGetDisplays reply:");
                    for index in 0..14 {
                        let _ = write!(writer, " {:x}", word(reply, index * 4).unwrap_or(0));
                    }
                    let _ = writeln!(writer);
                    unsafe {
                        console(process.host_context, 2, writer.as_bytes().as_ptr(), writer.as_bytes().len());
                    }
                }
            }
            if unsafe { write(process.host_context, a[0], reply.as_ptr(), length + trailer) } != 0 {
                return Some(RCV_INVALID_DATA);
            }
        }
        buffers.remove_reply(index);
        Some(0)
    })?
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sanitized protocol test for the launchd pipe registration, built from
    /// the on-device wire capture (52 bytes, remote=0x1403, id "w00t").
    /// Locks the raw descriptor tail words so any future capture drift fails
    /// here instead of being mis-decoded. NOTE: under the XNU message.h
    /// layout (LP64 userspace port descriptor = 12 bytes: name, pad1,
    /// pad2:16, disposition@+10, type@+11): descriptor 1 =
    /// MOVE_RECEIVE(disposition 16) of the launchd-side request port,
    /// descriptor 2 = MAKE_SEND(disposition 20) of the client's receive
    /// port. Both are plain PORT type - no fileport anywhere. Earlier
    /// "fileport" and "unknown type 3" readings were hex-transcription
    /// errors, corrected by programmatic decode of the capture.
    #[test]
    fn pipe_registration_wire_capture_decode() {
        let msg = hex(concat!(
            "13001380340000000314000000000000030f00007430307702000000",
            "032500000000000000001000032400000000000000001400"
        ));
        assert_eq!(msg.len(), 52);
        assert_eq!(word(&msg, 4), Some(52)); // msgh_size
        assert_eq!(word(&msg, 8), Some(0x1403)); // remote
        assert_eq!(word(&msg, 12), Some(0)); // msgh_local (fire-and-forget)
        assert_eq!(word(&msg, 20), Some(0x7730_3074)); // "w00t"
        assert_eq!(word(&msg, 24), Some(2)); // descriptor count
        // Descriptor 1 @28 (12-byte slot, XNU message.h LP64 layout:
        // name u32, pad1 u32, pad2 u16 @+8, disposition u8 @+10, type u8 @+11).
        assert_eq!(word(&msg, 28), Some(0x2503)); // name
        let tail1 = word(&msg, 36).unwrap();
        assert_eq!(tail1, 0x0010_0000);
        assert_eq!(tail1 >> 16 & 0xff, 16); // disposition byte 38 = MOVE_RECEIVE
        assert_eq!(tail1 >> 24 & 0xff, 0x00); // type byte 39 = PORT
        // Descriptor 2 @40: MOVE_SEND of the client's receive port.
        assert_eq!(word(&msg, 40), Some(0x2403)); // name
        let tail2 = word(&msg, 48).unwrap();
        assert_eq!(tail2, 0x0014_0000);
        assert_eq!(tail2 >> 16 & 0xff, 20); // disposition byte 50 = MAKE_SEND
        assert_eq!(tail2 >> 24 & 0xff, 0x00); // type byte 51 = PORT
    }

    use std::ffi::c_void;
    use std::sync::atomic::AtomicU64;

    #[test]
    fn untimed_receive_waits_for_a_reply_and_cancels_with_balanced_gate_hooks() {
        use std::sync::atomic::AtomicUsize;
        static LEFT: AtomicUsize = AtomicUsize::new(0);
        static ENTERED: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "C" fn leave() {
            LEFT.fetch_add(1, Ordering::SeqCst);
        }
        unsafe extern "C" fn enter() {
            ENTERED.fetch_add(1, Ordering::SeqCst);
        }
        let mut memory = Box::new([0u8; 8192]);
        let mut process = Box::new(Process::new(42, 1, 99));
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_out = Some(write);
        process.wait_leave = Some(leave);
        process.wait_enter = Some(enter);
        let port = process.ports.construct(0x1000).unwrap();
        let address = (&*process as *const Process) as usize;
        let start_receiver = || {
            std::thread::spawn(move || unsafe {
                receive(
                    &*(address as *const Process),
                    &TrapFrame {
                        number: -47,
                        arguments: [4096, 0x4_0700_020e, 0, 0, 0, u64::from(port) << 32, 512, 0],
                        ..Default::default()
                    },
                )
            })
        };
        let wait_until_left = |prior| {
            let deadline = std::time::Instant::now() + Duration::from_secs(1);
            while LEFT.load(Ordering::SeqCst) <= prior {
                assert!(
                    std::time::Instant::now() < deadline,
                    "receiver never released execution gate"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        let receiver = start_receiver();
        wait_until_left(0);
        assert!(!receiver.is_finished());
        assert_eq!(
            process
                .xpc
                .with(|b| b.push_reply(
                    port,
                    ReplySender::LocalProcess,
                    |bytes| unavailable_reply(bytes, port)
                )),
            Some(true)
        );
        process.xpc.notify();
        assert_eq!(receiver.join().unwrap(), Some(0));
        assert_eq!(word(&memory[4096..], 12), Some(port));
        let prior = LEFT.load(Ordering::SeqCst);
        let receiver = start_receiver();
        wait_until_left(prior);
        process.stopping.store(true, Ordering::Release);
        process.xpc.notify();
        assert_eq!(receiver.join().unwrap(), Some(0x10004005));
        assert_eq!(LEFT.load(Ordering::SeqCst), ENTERED.load(Ordering::SeqCst));
    }

    #[test]
    fn mach_timer_expiry_is_delivered_once_and_disarmed_only_after_copyout() {
        static NOW: AtomicU64 = AtomicU64::new(0);
        unsafe extern "C" fn clock(_context: *const c_void, _kind: u32, output: *mut u64) -> u32 {
            unsafe { *output = NOW.load(Ordering::SeqCst) };
            0
        }
        let mut memory = Box::new([0u8; 8192]);
        let mut process = Box::new(Process::new(42, 1, 99));
        process.host_context = memory.as_mut_ptr().cast();
        process.copy_out = Some(write);
        process.clock = Some(clock);
        let timer = process.ports.construct_timer().unwrap();
        process.ports.arm_timer(timer, 100);
        let mut frame = TrapFrame {
            number: -47,
            arguments: [4096, 2, 0, 0, 0, u64::from(timer) << 32, 512, 0],
            ..Default::default()
        };
        NOW.store(99, Ordering::SeqCst);
        assert_eq!(receive_timer_once(&process, &frame), None);
        NOW.store(100, Ordering::SeqCst);
        assert_eq!(receive_timer_once(&process, &frame), Some(0));
        assert_eq!(word(&memory[4096..], 0), Some(0x1513));
        assert_eq!(word(&memory[4096..], 4), Some(48));
        assert_eq!(word(&memory[4096..], 8), Some(timer));
        assert_eq!(word(&memory[4096..], 12), Some(0));
        assert_eq!(word(&memory[4096..], 20), Some(0));
        assert_eq!(process.ports.timer_deadline(timer), None);
        assert_eq!(receive_timer_once(&process, &frame), None);
        process.ports.arm_timer(timer, 100);
        frame.arguments[6] = 47;
        assert_eq!(receive_timer_once(&process, &frame), Some(RCV_TOO_LARGE));
        assert_eq!(process.ports.timer_deadline(timer), Some(100));
    }

    fn number(n: u64) -> Vec<u8> {
        let mut bytes = 0x3000u32.to_le_bytes().to_vec();
        bytes.extend(n.to_le_bytes());
        bytes
    }

    fn text(s: &str) -> Vec<u8> {
        let mut bytes = 0x9000u32.to_le_bytes().to_vec();
        bytes.extend((s.len() as u32 + 1).to_le_bytes());
        bytes.extend(s.as_bytes());
        bytes.push(0);
        bytes.resize(padded(bytes.len()).unwrap(), 0);
        bytes
    }

    fn hex(s: &str) -> Vec<u8> {
        assert!(s.len().is_multiple_of(2));
        (0..s.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&s[at..at + 2], 16).unwrap())
            .collect()
    }

    fn container(kind: u32, count: u32, content: Vec<u8>) -> Vec<u8> {
        let mut bytes = kind.to_le_bytes().to_vec();
        bytes.extend((content.len() as u32 + 4).to_le_bytes());
        bytes.extend(count.to_le_bytes());
        bytes.extend(content);
        bytes
    }

    fn dict(fields: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut content = Vec::new();
        for (name, value) in fields {
            content.extend(name.as_bytes());
            content.push(0);
            content.resize(padded(content.len()).unwrap(), 0);
            content.extend(value);
        }
        container(0xf000, fields.len() as u32, content)
    }

    fn batch(operation: u64) -> Vec<u8> {
        let read = dict(&[
            ("CFPreferencesOperation", number(operation)),
            ("CFPreferencesDomain", text("app.test")),
        ]);
        let array = container(0xe000, 2, [read, 0x1000u32.to_le_bytes().to_vec()].concat());
        let mut bytes = [0x4058_5043u32.to_le_bytes(), 5u32.to_le_bytes()].concat();
        bytes.extend(dict(&[
            ("CFPreferencesOperation", number(5)),
            ("CFPreferencesMessages", array),
        ]));
        bytes
    }

    #[test]
    fn validates_read_batches_and_rejects_truncation_and_other_operations() {
        let good = batch(1);
        assert_eq!(preferences_read(&good), Some(1));
        let mut single = [0x4058_5043u32.to_le_bytes(), 5u32.to_le_bytes()].concat();
        single.extend(dict(&[
            ("CFPreferencesOperation", number(1)),
            ("CFPreferencesDomain", text("app.test")),
        ]));
        assert_eq!(preferences_read(&single), Some(1));
        for end in 0..single.len() {
            assert_eq!(preferences_read(&single[..end]), None);
        }
        for end in 0..good.len() {
            assert_eq!(preferences_read(&good[..end]), None);
        }
        assert_eq!(preferences_read(&batch(2)), None);
        for at in 0..good.len() {
            let mut malformed = good.clone();
            malformed[at] ^= 0xff;
            let _ = preferences_read(&malformed);
        }
        let mut trailing = good.clone();
        trailing.push(0);
        assert_eq!(preferences_read(&trailing), None);
        let mut nested = 0x1000u32.to_le_bytes().to_vec();
        for _ in 0..12 {
            nested = container(0xe000, 1, nested);
        }
        assert!(value(&nested, &mut 0, 0, &mut 256).is_none());
        let duplicate = dict(&[("op", number(1)), ("op", number(2))]);
        let root = value(&duplicate, &mut 0, 0, &mut 256).unwrap();
        assert!(dictionary_get(root, b"op").is_none());
    }

    #[test]
    #[ignore = "requires a local, uncommitted device capture"]
    fn private_device_preferences_capture_is_a_valid_read_batch() {
        let bytes = std::fs::read(std::env::var("HARMONIOS_XPC_CAPTURE").unwrap()).unwrap();
        let expected = std::env::var("HARMONIOS_XPC_READS")
            .unwrap_or("7".into())
            .parse()
            .unwrap();
        assert_eq!(preferences_read(&bytes[24..]), Some(expected));
    }

    unsafe extern "C" fn read(
        context: *const c_void,
        address: u64,
        out: *mut u8,
        size: usize,
    ) -> u32 {
        let bytes = &*(context as *const [u8; 8192]);
        let Some(end) = (address as usize).checked_add(size) else {
            return 14;
        };
        let Some(part) = bytes.get(address as usize..end) else {
            return 14;
        };
        std::ptr::copy_nonoverlapping(part.as_ptr(), out, size);
        0
    }

    unsafe extern "C" fn write(
        context: *const c_void,
        address: u64,
        data: *const u8,
        size: usize,
    ) -> u32 {
        let bytes = &mut *(context as *mut [u8; 8192]);
        let Some(end) = (address as usize).checked_add(size) else {
            return 14;
        };
        let Some(part) = bytes.get_mut(address as usize..end) else {
            return 14;
        };
        std::ptr::copy_nonoverlapping(data, part.as_mut_ptr(), size);
        0
    }

    fn vector(
        memory: &mut [u8; 8192],
        remote: u32,
        local: u32,
        id: u32,
        bits: u32,
        body: &[u8],
    ) -> TrapFrame {
        let size = 24 + body.len();
        memory[..48].fill(0);
        memory[..8].copy_from_slice(&256u64.to_le_bytes());
        put(memory, 16, size as u32);
        for (index, value) in [bits, size as u32, remote, local, 0, id]
            .into_iter()
            .enumerate()
        {
            put(memory, 256 + index * 4, value);
        }
        memory[280..280 + body.len()].copy_from_slice(body);
        TrapFrame {
            number: -47,
            arguments: [
                0,
                0x5_0000_0001,
                (2 << 32) | u64::from(bits),
                u64::from(remote) | (u64::from(local) << 32),
                u64::from(id) << 32,
                0,
                0,
                0,
            ],
            ..Default::default()
        }
    }

    #[test]
    fn launchd_user_sessions_error_leaves_named_check_in_available() {
        let mut process = Process::new(42, 1, 99);
        let mut memory = [0u8; 8192];
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        process.host_context = memory.as_mut_ptr().cast();
        let executable = b"/System/Library/CoreServices/SpringBoard.app/SpringBoard";
        process.executable = executable.as_ptr().cast();
        process.executable_len = executable.len();
        let bootstrap = super::super::ipc::bootstrap_service(&process).unwrap();
        let reply = process.ports.construct(0x1000).unwrap();
        let mut payload = [0x4058_5043u32.to_le_bytes(), 5u32.to_le_bytes()].concat();
        payload.extend(dict(&[]));
        let query = vector(
            &mut memory,
            bootstrap,
            reply,
            LAUNCHD_USER_SESSIONS_INFO,
            0x1513,
            &payload,
        );
        assert_eq!(super::super::ipc::message2(&process, &query), Some(0));
        let mut receive = TrapFrame {
            number: -47,
            arguments: [256, 0x4_0311_0206, 0x2c_0013_1513, 0, 0, u64::from(reply) << 32, 44, 0],
            ..Default::default()
        };
        assert_eq!(super::super::ipc::message2(&process, &receive), Some(RCV_TOO_LARGE));
        let reply_size = word(&memory, 260).unwrap();
        assert_eq!(reply_size, 64);
        receive.arguments[1] &= !0x4;
        receive.arguments[6] = u64::from(reply_size) + 52;
        assert_eq!(super::super::ipc::message2(&process, &receive), Some(0));
        assert_eq!(word(&memory, 256 + 20), Some(0x2000_0000));
        assert_eq!(word(&memory, 256 + 56), Some(78));

        payload.truncate(8);
        payload.extend(dict(&[
            ("type", number(6)),
            ("handle", number(0)),
            ("name", text("com.apple.frontboard.systemappservices")),
        ]));
        let check_in = vector(
            &mut memory,
            bootstrap,
            reply,
            LAUNCHD_CHECK_IN,
            0x1513,
            &payload,
        );
        assert_eq!(super::super::ipc::message2(&process, &check_in), Some(0));
        assert_eq!(super::super::ipc::message2(&process, &check_in), Some(0));

        process
            .xpc
            .with(|buffers| {
                assert_eq!(buffers.reply_count, 2);
                let check_in = &buffers.replies[0].bytes;
                assert_eq!(word(check_in, 20), Some(0x2000_0000));
                assert_eq!(word(check_in, 24), Some(1));
                assert_eq!(word(check_in, 36), Some(16 << 16));
                assert_eq!(word(check_in, 68), Some(0x15000));
                assert!(process.ports.has_receive(word(check_in, 28).unwrap()));
                assert_eq!(word(&buffers.replies[1].bytes, 56), Some(16));
            })
            .unwrap();
    }

    #[test]
    fn core_animation_transport_accepts_async_and_rejects_unknown_sync() {
        let mut process = Process::new(42, 1, 99);
        let mut memory = [0u8; 8192];
        process.copy_in = Some(read);
        process.host_context = memory.as_mut_ptr().cast();
        let service = process
            .bootstrap_namespace
            .get_service_by_name("com.apple.coreanimation.render-server")
            .unwrap();
        let remote = service.bootstrap_port(&process).unwrap();
        let asynchronous = vector(&mut memory, remote, 0, 0x1234, 0x1513, &[]);
        assert_eq!(
            super::super::ipc::message2(&process, &asynchronous),
            Some(0)
        );
        process.xpc.with(|buffers| {
            assert_eq!(buffers.reply_count, 0);
            assert_eq!(buffers.local_message_count, 0);
        });

        let reply_port = process.ports.construct(0x10).unwrap();
        let synchronous = vector(&mut memory, remote, reply_port, 0x1234, 0x1513, &[]);
        assert_eq!(super::super::ipc::message2(&process, &synchronous), Some(0));
        process.xpc.with(|buffers| {
            assert_eq!(buffers.reply_count, 1);
            let reply = &buffers.replies[0];
            assert_eq!(reply.port, reply_port);
            assert_eq!(word(&reply.bytes, 20), Some(0x1234 + 100));
            assert_eq!(word(&reply.bytes, 32), Some((-304i32) as u32));
        });
    }

    #[test]
    fn xpc_bootstrap_lookup_207_resolves_the_render_server_alias() {
        let mut process = Process::new(42, 1, 99);
        let mut memory = [0u8; 8192];
        process.copy_in = Some(read);
        process.host_context = memory.as_mut_ptr().cast();
        let reply_port = process.ports.construct(0x1000).unwrap();
        let service = process
            .bootstrap_namespace
            .get_service_by_name("com.apple.CARenderServer")
            .unwrap();
        let service_port = service.bootstrap_port(&process).unwrap();
        let mut payload = [0x4058_5043u32.to_le_bytes(), 5u32.to_le_bytes()].concat();
        payload.extend(dict(&[
            ("name", text("com.apple.CARenderServer")),
            ("flags", number(0)),
        ]));
        let bootstrap = super::super::ipc::bootstrap_service(&process).unwrap();
        let frame = vector(&mut memory, bootstrap, reply_port, 207, 0x1513, &payload);
        assert_eq!(super::super::ipc::message2(&process, &frame), Some(0));
        assert!(process.ports.has_send(service_port));
        process.xpc.with(|buffers| {
            assert_eq!(buffers.reply_count, 1);
            let reply = &buffers.replies[0];
            assert_eq!(reply.port, reply_port);
            assert_eq!(word(&reply.bytes, 28), Some(service_port));
            assert_eq!(word(&reply.bytes, 36), Some(17 << 16));
        });
    }

    #[test]
    fn local_transport_preserves_pending_errors_until_successful_copyout() {
        let mut process = Process::new(42, 1, 99);
        let mut memory = [0u8; 8192];
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        process.host_context = memory.as_mut_ptr().cast();
        let listener = process.ports.construct(0x10).unwrap();
        let peer = process.ports.construct(0x10).unwrap();
        let client = process.ports.construct(0x10).unwrap();
        let reply = process.ports.construct(0x10).unwrap();
        let mut checkin = [0u8; 28];
        for (index, value) in [2, peer, 0, 16 << 16, client, 0, 20 << 16]
            .into_iter()
            .enumerate()
        {
            put(&mut checkin, index * 4, value);
        }
        let frame = vector(&mut memory, listener, 0, 0x7730_3074, 0x8000_0013, &checkin);
        assert_eq!(super::super::ipc::message2(&process, &frame), Some(0));
        // The accepted registration queues the pipe endpoint (44B, id
        // "w00t") to the client's receive port (descriptor 2 target); drain
        // and verify it so the rest of the sequence sees an empty queue.
        let drain_frame = TrapFrame {
            number: -47,
            arguments: [4096, 0x4_0700_420e, 0, 0, 0, u64::from(client) << 32, 1024, 0],
            ..Default::default()
        };
        assert_eq!(super::super::ipc::message2(&process, &drain_frame), Some(0));
        assert_eq!(word(&memory[4096..], 20), Some(0x7730_3074));
        let frame = vector(&mut memory, peer, reply, 0x4000_0000, 0x1513, &batch(1));
        memory[24..32].copy_from_slice(&6000u64.to_le_bytes());
        put(&mut memory, 40, 40);
        put(&mut memory, 6000, 40);
        put(&mut memory, 6004, 1); // reserved auxiliary header must be zero
        assert_eq!(
            super::super::ipc::message2(&process, &frame),
            Some(INVALID_DATA)
        );
        put(&mut memory, 6004, 0);
        assert_eq!(super::super::ipc::message2(&process, &frame), Some(0));
        assert_eq!(super::super::ipc::message2(&process, &frame), Some(0));
        let mut receive = TrapFrame {
            number: -47,
            arguments: [4096, 0x4_0700_420e, 0, 0, 0, u64::from(reply) << 32, 4, 0],
            ..Default::default()
        };
        assert_eq!(
            super::super::ipc::message2(&process, &receive),
            Some(RCV_TOO_LARGE)
        );
        receive.arguments[6] = 1024;
        receive.arguments[0] = 8192;
        assert_eq!(
            super::super::ipc::message2(&process, &receive),
            Some(RCV_INVALID_DATA)
        );
        receive.arguments[0] = 4096;
        receive.arguments[5] = u64::from(client) << 32;
        assert_eq!(
            super::super::ipc::message2(&process, &receive),
            Some(0x10004003)
        );
        receive.arguments[5] = u64::from(reply) << 32;
        assert_eq!(super::super::ipc::message2(&process, &receive), Some(0));
        let output = &memory[4096..];
        let size = word(output, 4).unwrap() as usize;
        assert_eq!(word(output, 12), Some(reply));
        assert_eq!(word(output, 20), Some(0x3000_0000));
        assert_eq!(word(output, size + 4), Some(68));
        assert_eq!(word(output, size + 40), Some(42)); // peer is this local process
        let mut at = 32;
        let dictionary = value(output, &mut at, 0, &mut 256).unwrap();
        assert_eq!(
            integer(dictionary_get(dictionary, b"CFPreferencesErrorType").unwrap()),
            Some(0)
        );
        assert!(dictionary_get(dictionary, b"CFPreferencesMessages").is_none());
        assert_eq!(super::super::ipc::message2(&process, &receive), Some(0));
        assert_eq!(
            super::super::ipc::message2(&process, &receive),
            Some(0x10004003)
        );
        process
            .xpc
            .with(|_| assert!(process.xpc.with(|_| ()).is_none()));
    }

    #[test]
    fn notification_center_bootstrap_lookup_returns_an_inline_send_right() {
        let mut lookup = [0x4058_5043u32.to_le_bytes(), 5u32.to_le_bytes()].concat();
        lookup.extend(dict(&[
            ("name", text("com.apple.system.notification_center")),
            ("flags", number(0x8000)),
        ]));
        assert_eq!(
            bootstrap_lookup_name(&lookup),
            Some(b"com.apple.system.notification_center\0".as_slice())
        );

        let mut reply = [0u8; 512];
        let length = bootstrap_service_reply(&mut reply, 0x1234, 0xb03, 77, 99);
        assert_eq!(word(&reply, 0), Some(0x8000_1200));
        assert_eq!(word(&reply, 4), Some(length as u32));
        assert_eq!(word(&reply, 8), Some(0));
        assert_eq!(word(&reply, 12), Some(0x1234));
        assert_eq!(word(&reply, 20), Some(0x3000_0000));
        let mut cursor = 48;
        let root = value(&reply, &mut cursor, 0, &mut 256).unwrap();
        let port = dictionary_get(root, b"port").unwrap();
        assert_eq!(port.kind, 0xd000);
        assert_eq!(integer(dictionary_get(root, b"req_pid").unwrap()), Some(77));
        assert_eq!(
            integer(dictionary_get(root, b"rec_execcnt").unwrap()),
            Some(99)
        );
        assert_eq!(cursor, length);
        assert_eq!(word(&reply, 24), Some(1));
        assert_eq!(word(&reply, 28), Some(0xb03));
        assert_eq!(word(&reply, 36), Some(17 << 16));
    }

    #[test]
    fn captured_notification_center_lookup_accepts_uuid_values() {
        let request = hex(concat!(
            "13151300d8000000030b0000030d0000030e0000cf000040",
            "435058400500000000f00000b000000006000000",
            "68616e646c650000004000000000000000000000",
            "696e7374616e63650000000000a0000000000000000000000000000000000000",
            "666c616773000000004000000800000000000000",
            "6e616d65000000000090000025000000636f6d2e6170706c652e73797374656d2e",
            "6e6f74696669636174696f6e5f63656e74657200000000",
            "7479706500000000004000000700000000000000",
            "746172676574706964000000003000000000000000000000"
        ));
        assert_eq!(request.len(), 216);
        assert_eq!(
            bootstrap_lookup_name(&request[24..]),
            Some(b"com.apple.system.notification_center\0".as_slice())
        );
    }

    #[test]
    fn rbs_handshake_and_assertion_messages_are_identified_and_replied_with_domain_error() {
        let handshake_dict = dict(&[
            ("rbs_selector", text("handshakeWithRequest:")),
            ("rbs_argument_0", number(42)),
        ]);
        let mut hs_msg = [0x4058_5043u32.to_le_bytes(), 5u32.to_le_bytes()].concat();
        hs_msg.extend(handshake_dict);
        let parsed = rbs_message(&hs_msg);
        assert_eq!(parsed.map(|(k, _)| k), Some(RbsRequestKind::Handshake));

        let assertion_dict = dict(&[
            ("rbs_selector", text("acquireAssertion:error:")),
            ("rbs_argument_0", number(100)),
        ]);
        let mut as_msg = [0x4058_5043u32.to_le_bytes(), 5u32.to_le_bytes()].concat();
        as_msg.extend(assertion_dict);
        let parsed_as = rbs_message(&as_msg);
        assert_eq!(parsed_as.map(|(k, _)| k), Some(RbsRequestKind::Assertion));

        let mut reply_buf = [0u8; 512];
        let reply_len = rbs_unavailable_reply(&mut reply_buf, 0x1234);
        assert!(reply_len > 44);
        assert_eq!(word(&reply_buf, 0), Some(0x1200));
        assert_eq!(word(&reply_buf, 12), Some(0x1234));
        assert_eq!(word(&reply_buf, 20), Some(0x3000_0000));
        assert_eq!(word(&reply_buf, 24), Some(0x4058_5043));
        let mut cursor = 32;
        let root = value(&reply_buf, &mut cursor, 0, &mut 256).unwrap();
        assert_eq!(root.kind, 0xf000);
        assert_eq!(
            integer(dictionary_get(root, b"__RBSXPCError__").unwrap()),
            Some(1)
        );
    }
}
