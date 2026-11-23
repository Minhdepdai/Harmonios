use crate::darwin::Process;
use std::fmt::Debug;

#[derive(Debug, Clone)]
pub struct XpcMessage {
    pub raw: Vec<u8>,
}

impl XpcMessage {
    pub fn from_slice(bytes: &[u8]) -> Self {
        Self {
            raw: bytes.to_vec(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MachOutOfLineData {
    Static(&'static [u8]),
    Word([u8; 8]),
    Bytes24([u8; 24]),
}

impl MachOutOfLineData {
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Static(bytes) => bytes,
            Self::Word(bytes) => bytes,
            Self::Bytes24(bytes) => bytes,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MachOutOfLineSegment {
    pub descriptor_address_offset: usize,
    pub data: MachOutOfLineData,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MachOutOfLine {
    segments: [Option<MachOutOfLineSegment>; 2],
}

impl MachOutOfLine {
    pub const fn one(descriptor_address_offset: usize, data: MachOutOfLineData) -> Self {
        Self {
            segments: [
                Some(MachOutOfLineSegment {
                    descriptor_address_offset,
                    data,
                }),
                None,
            ],
        }
    }

    pub const fn two(first: MachOutOfLineSegment, second: MachOutOfLineSegment) -> Self {
        Self {
            segments: [Some(first), Some(second)],
        }
    }

    pub fn segments(&self) -> &[Option<MachOutOfLineSegment>; 2] {
        &self.segments
    }

    pub fn is_valid_for(&self, message_length: usize, page_size: usize) -> bool {
        let mut seen = 0;
        for segment in self.segments.iter().flatten() {
            let Some(address_end) = segment.descriptor_address_offset.checked_add(8) else {
                return false;
            };
            let length = segment.data.bytes().len();
            if address_end > message_length || length == 0 || length > page_size {
                return false;
            }
            seen += 1;
        }
        seen != 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MachServiceResult {
    /// The bounded transport accepted the request and has no reply to queue.
    Accepted,
    /// Queue this many bytes as the service's real reply message.
    Reply(usize),
    /// Queue a reply with one 64-bit out-of-line memory descriptor.
    ReplyWithOutOfLine(usize, MachOutOfLine),
}

pub trait SystemService: Send + Sync + Debug {
    fn name(&self) -> &'static str;

    fn mach_diagnostics(&self, _message_id: u32) -> [u64; 3] {
        [0; 3]
    }

    fn mach_reply_queued(&self, _message_id: u32) {}

    /// Allocate or retrieve a service Mach port for bootstrap lookup.
    fn bootstrap_port(&self, _process: &Process) -> Option<u32> {
        None
    }

    /// Check if this service handles an incoming XPC message.
    fn can_handle_xpc(
        &self,
        _payload: &[u8],
        _remote_dest: u32,
        _process: &Process,
        _connections: &[u32],
    ) -> bool {
        false
    }

    /// Handle a complete Mach request before ordinary XPC validation. The
    /// default leaves the existing unknown-service path unchanged.
    fn handle_mach(
        &self,
        _request: &[u8],
        _remote_dest: u32,
        _process: &Process,
        _reply_buf: &mut [u8],
    ) -> Option<MachServiceResult> {
        None
    }

    /// Process the request and serialize a reply into `reply_buf`.
    /// Returns the length of the serialized Mach reply message.
    fn handle_xpc(
        &self,
        _payload: &[u8],
        _reply_port: u32,
        _remote_dest: u32,
        _process: &Process,
        _reply_buf: &mut [u8; 512],
    ) -> Option<usize> {
        None
    }

    fn handle(&self, _request: &XpcMessage) -> Option<XpcMessage> {
        None
    }
}
