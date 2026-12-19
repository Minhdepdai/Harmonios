//! Per-process Mach message inbox and global port identity types.

use super::read_u32;
use crate::mach::Space;
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

const MAX_INBOX_CAPACITY: usize = 16_384;
pub(super) const MAX_PORT_INBOX_CAPACITY: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GlobalPortId(pub u64);

#[derive(Clone, Debug)]
pub struct DeliveredOolSegment {
    /// Byte offset inside `DeliveredMessage::bytes` of the 8-byte `address`
    /// field in the LP64 `mach_msg_ool_descriptor_t` / `mach_msg_ool_ports_descriptor_t`.
    pub descriptor_address_offset: usize,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct DeliveredMessage {
    pub dest_port: u32,
    pub bytes: Vec<u8>,
    pub ool_segments: Vec<DeliveredOolSegment>,
    pub auxiliary: Vec<u8>,
    pub sender_pid: u32,
    pub sender_uid: u32,
    pub sender_tid: u32,
}

pub(super) struct InboxInner {
    pub(super) buckets: HashMap<u32, VecDeque<(u64, DeliveredMessage)>>,
    total_len: usize,
    head_seq: u64,
    tail_seq: u64,
}

impl Default for InboxInner {
    fn default() -> Self {
        Self {
            buckets: HashMap::new(),
            total_len: 0,
            head_seq: u64::MAX / 2,
            tail_seq: (u64::MAX / 2) + 1,
        }
    }
}

/// Per-virtual-process incoming queue of cross-process Mach messages bucketed by destination port.
#[derive(Default)]
pub struct ProcessInbox {
    pub(super) inner: Mutex<InboxInner>,
}

impl ProcessInbox {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&self, msg: DeliveredMessage) -> bool {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.total_len >= MAX_INBOX_CAPACITY
            || inner
                .buckets
                .get(&msg.dest_port)
                .is_some_and(|b| b.len() >= MAX_PORT_INBOX_CAPACITY)
        {
            return false;
        }
        let seq = inner.tail_seq;
        inner.tail_seq = inner.tail_seq.wrapping_add(1);
        inner.total_len += 1;
        inner
            .buckets
            .entry(msg.dest_port)
            .or_default()
            .push_back((seq, msg));
        true
    }

    pub fn has_pending_for(&self, ports: &Space, receiver: u32) -> bool {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner
            .buckets
            .get(&receiver)
            .is_some_and(|q| !q.is_empty())
        {
            return true;
        }
        if !ports.has_port_set(receiver) {
            return false;
        }
        inner
            .buckets
            .iter()
            .any(|(&port, q)| !q.is_empty() && ports.port_set_contains(receiver, port))
    }

    /// Peek at the first matching message's `(dest_port, body_len, aux_len)`
    /// without removing it (used for `MACH_RCV_TOO_LARGE` probes).
    pub fn peek_matching(&self, ports: &Space, receiver: u32) -> Option<(u32, usize, usize)> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, m)) = inner.buckets.get(&receiver).and_then(|q| q.front()) {
            return Some((m.dest_port, m.bytes.len(), m.auxiliary.len()));
        }
        if !ports.has_port_set(receiver) {
            return None;
        }
        inner
            .buckets
            .iter()
            .filter_map(|(&port, q)| {
                let (seq, m) = q.front()?;
                ports
                    .port_set_contains(receiver, port)
                    .then_some((*seq, m))
            })
            .min_by_key(|(seq, _)| *seq)
            .map(|(_, m)| (m.dest_port, m.bytes.len(), m.auxiliary.len()))
    }

    pub fn pop_matching(&self, ports: &Space, receiver: u32) -> Option<DeliveredMessage> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let target_port = if inner
            .buckets
            .get(&receiver)
            .is_some_and(|q| !q.is_empty())
        {
            receiver
        } else if ports.has_port_set(receiver) {
            inner
                .buckets
                .iter()
                .filter_map(|(&port, q)| {
                    let (seq, _) = q.front()?;
                    ports
                        .port_set_contains(receiver, port)
                        .then_some((*seq, port))
                })
                .min_by_key(|(seq, _)| *seq)
                .map(|(_, port)| port)?
        } else {
            return None;
        };
        let (popped, empty) = {
            let q = inner.buckets.get_mut(&target_port)?;
            (q.pop_front(), q.is_empty())
        };
        if empty {
            inner.buckets.remove(&target_port);
        }
        if popped.is_some() {
            inner.total_len = inner.total_len.saturating_sub(1);
        }
        popped.map(|(_, m)| m)
    }

    /// Re-insert a message at the front if copyout failed due to a too-small
    /// receiver buffer.
    pub fn push_front(&self, msg: DeliveredMessage) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let seq = inner.head_seq;
        inner.head_seq = inner.head_seq.wrapping_sub(1);
        inner.total_len += 1;
        inner
            .buckets
            .entry(msg.dest_port)
            .or_default()
            .push_front((seq, msg));
    }

    /// Drain all queued messages destined for a receive port being transferred
    /// via `MACH_MSG_TYPE_MOVE_RECEIVE`.
    pub fn drain_for_port(&self, port: u32) -> Vec<DeliveredMessage> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(q) = inner.buckets.remove(&port) else {
            return Vec::new();
        };
        inner.total_len = inner.total_len.saturating_sub(q.len());
        q.into_iter().map(|(_, m)| m).collect()
    }

    pub fn len(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .total_len
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn debug_summary(&self) -> String {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut ordered: Vec<(u64, &DeliveredMessage)> = inner
            .buckets
            .values()
            .flat_map(|q| q.iter().map(|(seq, m)| (*seq, m)))
            .collect();
        ordered.sort_by_key(|(seq, _)| *seq);
        let mut items = Vec::new();
        for (_, m) in ordered.into_iter().take(6) {
            let id = if m.bytes.len() >= 24 {
                read_u32(&m.bytes, 20)
            } else {
                0
            };
            let hint = m
                .bytes
                .windows(10)
                .position(|w| w == b"com.apple.")
                .map(|pos| {
                    let tail = &m.bytes[pos..];
                    let end = tail
                        .iter()
                        .position(|&b| !(0x21..=0x7e).contains(&b))
                        .unwrap_or(tail.len())
                        .min(48);
                    String::from_utf8_lossy(&tail[..end]).into_owned()
                });
            if let Some(h) = hint {
                items.push(format!(
                    "0x{:x}(id=0x{:x},from={},s={h})",
                    m.dest_port, id, m.sender_pid
                ));
            } else {
                items.push(format!(
                    "0x{:x}(id=0x{:x},from={})",
                    m.dest_port, id, m.sender_pid
                ));
            }
        }
        format!("len={} [{}]", inner.total_len, items.join(", "))
    }

    pub fn peek_ports_and_senders(&self, limit: usize) -> Vec<(u32, u32)> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut ordered: Vec<(u64, u32, u32)> = inner
            .buckets
            .values()
            .flat_map(|q| q.iter().map(|(seq, m)| (*seq, m.dest_port, m.sender_pid)))
            .collect();
        ordered.sort_by_key(|(seq, _, _)| *seq);
        ordered
            .into_iter()
            .take(limit)
            .map(|(_, dest_port, sender_pid)| (dest_port, sender_pid))
            .collect()
    }
}
