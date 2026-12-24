//! Per-process Mach message inbox and global port identity types.

use super::read_u32;
use crate::fast_hash::FxHashMap;
use crate::mach::Space;
use std::collections::hash_map::Entry;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const MAX_INBOX_CAPACITY: usize = 16_384;
pub(super) const MAX_PORT_INBOX_CAPACITY: usize = 512;
const MAX_FREE_DEQUES: usize = 16;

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
    pub(super) buckets: FxHashMap<u32, VecDeque<(u64, DeliveredMessage)>>,
    free_deques: Vec<VecDeque<(u64, DeliveredMessage)>>,
    total_len: usize,
    head_seq: u64,
    tail_seq: u64,
}

impl Default for InboxInner {
    fn default() -> Self {
        Self {
            buckets: FxHashMap::default(),
            free_deques: Vec::new(),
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
    total_len: AtomicUsize,
}

impl ProcessInbox {
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub fn push(&self, msg: DeliveredMessage) -> bool {
        if msg.bytes.len() > 160 && {
            static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            *TRACE.get_or_init(|| std::env::var_os("HM_TRACE_BOOTSTRAP").is_some())
        } && (msg.bytes.windows(15).any(|w| w == b"Terminating app")
            || msg.bytes.windows(5).any(|w| w == b"IOMFB")
            || msg.bytes.windows(12).any(|w| w == b"WindowServer")
            || msg.bytes.windows(10).any(|w| w == b"failure in")
            || msg.bytes.windows(8).any(|w| w == b"CFBundle")
            || msg.bytes.windows(9).any(|w| w == b"BSService")
            || msg.bytes.windows(10).any(|w| w == b"Info.plist")
            || msg.bytes.windows(19).any(|w| w == b"IOMobileFramebuffer"))
        {
            let mut s = String::new();
            for &b in msg.bytes.iter().skip(120) {
                s.push(if (0x20..=0x7e).contains(&b) { b as char } else { ' ' });
            }
            eprintln!("[inbox-exc] pid={} dest={:#x} {s}", msg.sender_pid, msg.dest_port);
        }
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.total_len >= MAX_INBOX_CAPACITY {
            return false;
        }
        let inner = &mut *inner;
        let seq = inner.tail_seq;
        let dest_port = msg.dest_port;
        match inner.buckets.entry(dest_port) {
            Entry::Occupied(mut occ) => {
                let q = occ.get_mut();
                if q.len() >= MAX_PORT_INBOX_CAPACITY {
                    return false;
                }
                q.push_back((seq, msg));
            }
            Entry::Vacant(vac) => {
                let mut q = inner.free_deques.pop().unwrap_or_default();
                q.push_back((seq, msg));
                vac.insert(q);
            }
        }
        inner.tail_seq = seq.wrapping_add(1);
        inner.total_len += 1;
        self.total_len.store(inner.total_len, Ordering::Release);
        true
    }

    #[inline]
    pub fn has_pending_for(&self, ports: &Space, receiver: u32) -> bool {
        if self.total_len.load(Ordering::Acquire) == 0 {
            return false;
        }
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.total_len == 0 {
            return false;
        }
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

    #[inline]
    pub fn pop_matching(&self, ports: &Space, receiver: u32) -> Option<DeliveredMessage> {
        if self.total_len.load(Ordering::Acquire) == 0 {
            return None;
        }
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.total_len == 0 {
            return None;
        }
        // Fast path: single hash lookup when messages are queued directly on `receiver`.
        if let Entry::Occupied(mut occ) = inner.buckets.entry(receiver) {
            let popped = occ.get_mut().pop_front();
            let empty = occ.get().is_empty();
            if empty {
                let recycled = occ.remove();
                if inner.free_deques.len() < MAX_FREE_DEQUES {
                    inner.free_deques.push(recycled);
                }
            }
            if let Some((_, m)) = popped {
                inner.total_len = inner.total_len.saturating_sub(1);
                self.total_len.store(inner.total_len, Ordering::Release);
                return Some(m);
            }
        }
        if !ports.has_port_set(receiver) {
            return None;
        }
        let target_port = inner
            .buckets
            .iter()
            .filter_map(|(&port, q)| {
                let (seq, _) = q.front()?;
                ports
                    .port_set_contains(receiver, port)
                    .then_some((*seq, port))
            })
            .min_by_key(|(seq, _)| *seq)
            .map(|(_, port)| port)?;
        let (popped, recycled) = match inner.buckets.entry(target_port) {
            Entry::Occupied(mut occ) => {
                let p = occ.get_mut().pop_front();
                let r = if occ.get().is_empty() {
                    Some(occ.remove())
                } else {
                    None
                };
                (p, r)
            }
            Entry::Vacant(_) => return None,
        };
        if let Some(q) = recycled {
            if inner.free_deques.len() < MAX_FREE_DEQUES {
                inner.free_deques.push(q);
            }
        }
        if popped.is_some() {
            inner.total_len = inner.total_len.saturating_sub(1);
            self.total_len.store(inner.total_len, Ordering::Release);
        }
        popped.map(|(_, m)| m)
    }

    /// Drain all queued messages addressed directly to `port` in FIFO order.
    /// Used when `MOVE_RECEIVE` transfers a receive right across OS processes.
    pub fn drain_port(&self, port: u32) -> Vec<DeliveredMessage> {
        if self.total_len.load(Ordering::Acquire) == 0 {
            return Vec::new();
        }
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(q) = inner.buckets.remove(&port) else {
            return Vec::new();
        };
        let count = q.len();
        inner.total_len = inner.total_len.saturating_sub(count);
        self.total_len.store(inner.total_len, Ordering::Release);
        q.into_iter().map(|(_, m)| m).collect()
    }

    /// Re-insert a message at the front if copyout failed due to a too-small
    /// receiver buffer.
    #[inline]
    pub fn push_front(&self, msg: DeliveredMessage) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let inner = &mut *inner;
        let seq = inner.head_seq;
        inner.head_seq = seq.wrapping_sub(1);
        inner.total_len += 1;
        self.total_len.store(inner.total_len, Ordering::Release);
        let dest_port = msg.dest_port;
        match inner.buckets.entry(dest_port) {
            Entry::Occupied(mut occ) => occ.get_mut().push_front((seq, msg)),
            Entry::Vacant(vac) => {
                let mut q = inner.free_deques.pop().unwrap_or_default();
                q.push_front((seq, msg));
                vac.insert(q);
            }
        }
    }

    /// Drain all queued messages destined for a receive port being transferred
    /// via `MACH_MSG_TYPE_MOVE_RECEIVE`.
    pub fn drain_for_port(&self, port: u32) -> Vec<DeliveredMessage> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(q) = inner.buckets.remove(&port) else {
            return Vec::new();
        };
        inner.total_len = inner.total_len.saturating_sub(q.len());
        self.total_len.store(inner.total_len, Ordering::Release);
        q.into_iter().map(|(_, m)| m).collect()
    }

    pub fn len(&self) -> usize {
        self.total_len.load(Ordering::Acquire)
    }

    pub fn count_for_port(&self, port: u32) -> u32 {
        if self.total_len.load(Ordering::Acquire) == 0 {
            return 0;
        }
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner
            .buckets
            .get(&port)
            .map_or(0, |q| q.len().min(u32::MAX as usize) as u32)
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

    pub fn debug_sample_messages(&self, limit: usize) -> Vec<String> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut ordered: Vec<(u64, &DeliveredMessage)> = inner
            .buckets
            .values()
            .flat_map(|q| q.iter().map(|(seq, m)| (*seq, m)))
            .collect();
        ordered.sort_by_key(|(seq, _)| *seq);
        let skip_n = ordered.len().saturating_sub(limit);
        let mut out = Vec::new();
        for (_, m) in ordered.into_iter().skip(skip_n) {
            let id = if m.bytes.len() >= 24 {
                read_u32(&m.bytes, 20)
            } else {
                0
            };
            let mut ascii = String::new();
            let mut run = String::new();
            for &b in m.bytes.iter().skip(120) {
                if (0x20..=0x7e).contains(&b) {
                    run.push(b as char);
                } else {
                    if run.len() >= 4 {
                        if !ascii.is_empty() {
                            ascii.push_str(" | ");
                        }
                        ascii.push_str(&run);
                    }
                    run.clear();
                }
            }
            if run.len() >= 4 {
                if !ascii.is_empty() {
                    ascii.push_str(" | ");
                }
                ascii.push_str(&run);
            }
            out.push(format!(
                "dest={:#x} id={id:#x} from={} len={} {ascii}",
                m.dest_port,
                m.sender_pid,
                m.bytes.len()
            ));
        }
        out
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
