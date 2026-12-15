//! Guest descriptors own their host handles; arbitrary host descriptor numbers
//! are never accepted from a Darwin caller. Fixed slots support the trap path.
//! Operation leases prevent close/reuse from changing a live host operation.
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::Mutex;

const FREE: i32 = -1;
const INSERTING: i32 = -2;
const CLOSING: i32 = -3;
const TAKING: i32 = -4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum DescriptorKind {
    File = 0,
    Socket = 1,
}

pub type CloseDescriptor = unsafe extern "C" fn(*const c_void, i32) -> u32;

struct Entry {
    descriptor: AtomicI32,
    operations: AtomicU32,
    kind: AtomicU8,
    synthetic_dir_emitted: AtomicU8,
    ofd_id: AtomicU64,
}

impl Entry {
    fn release(&self, host: i32, context: *const c_void, close: Option<CloseDescriptor>) {
        let previous = self.operations.fetch_sub(1, Ordering::AcqRel);
        if previous == 1
            && self
                .descriptor
                .compare_exchange(CLOSING, FREE, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            // Only the single CLOSING→FREE winner may close the host handle.
            // This also covers a lease that loses its publication recheck.
            if let Some(close) = close {
                unsafe { close(context, host) };
            }
        }
    }
}

/// Keeps one host descriptor stable across an entire Native callback. A close
/// may become visible to new guests immediately, but the final host close is
/// deferred until the last live operation leaves the C ABI.
pub struct DescriptorLease<'a> {
    entry: &'a Entry,
    host: i32,
    kind: DescriptorKind,
    context: *const c_void,
    close: Option<CloseDescriptor>,
}

impl DescriptorLease<'_> {
    pub fn host(&self) -> i32 {
        self.host
    }
    pub fn kind(&self) -> DescriptorKind {
        self.kind
    }
}

impl Drop for DescriptorLease<'_> {
    fn drop(&mut self) {
        self.entry.release(self.host, self.context, self.close);
    }
}

pub struct Files {
    entries: Box<[Entry]>,
    paths: Mutex<HashMap<usize, Box<[u8]>>>,
    next_ofd_id: AtomicU64,
}
impl Default for Files {
    fn default() -> Self {
        Self {
            entries: (0..1024)
                .map(|_| Entry {
                    descriptor: AtomicI32::new(FREE),
                    operations: AtomicU32::new(0),
                    kind: AtomicU8::new(DescriptorKind::File as u8),
                    synthetic_dir_emitted: AtomicU8::new(0),
                    ofd_id: AtomicU64::new(0),
                })
                .collect::<Vec<_>>()
                .into_boxed_slice(),
            paths: Mutex::new(HashMap::new()),
            next_ofd_id: AtomicU64::new(1),
        }
    }
}
impl Files {
    pub fn insert(&self, host: i32) -> Option<u32> {
        self.insert_path(host, b"")
    }
    pub fn insert_socket(&self, host: i32) -> Option<u32> {
        self.insert_typed(host, b"", DescriptorKind::Socket)
    }
    pub fn insert_path(&self, host: i32, path: &[u8]) -> Option<u32> {
        self.insert_typed(host, path, DescriptorKind::File)
    }
    pub fn insert_typed(&self, host: i32, path: &[u8], kind: DescriptorKind) -> Option<u32> {
        self.insert_from(3, host, path, kind)
    }
    pub fn insert_from(
        &self,
        min_guest: u32,
        host: i32,
        path: &[u8],
        kind: DescriptorKind,
    ) -> Option<u32> {
        let ofd_id = self.next_ofd_id.fetch_add(1, Ordering::Relaxed);
        self.insert_from_with_ofd(min_guest, host, path, kind, ofd_id)
    }
    pub fn insert_from_with_ofd(
        &self,
        min_guest: u32,
        host: i32,
        path: &[u8],
        kind: DescriptorKind,
        ofd_id: u64,
    ) -> Option<u32> {
        if host < 0 || path.len() >= 1024 || path.contains(&0) {
            return None;
        }
        let assigned_ofd = if ofd_id == 0 {
            self.next_ofd_id.fetch_add(1, Ordering::Relaxed)
        } else {
            ofd_id
        };
        let skip = (min_guest as usize).max(3);
        self.entries
            .iter()
            .enumerate()
            .skip(skip)
            .find_map(|(index, entry)| {
                entry
                    .descriptor
                    .compare_exchange(FREE, INSERTING, Ordering::AcqRel, Ordering::Relaxed)
                    .ok()?;
                self.paths
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(index, path.to_vec().into_boxed_slice());
                entry.kind.store(kind as u8, Ordering::Relaxed);
                entry.synthetic_dir_emitted.store(0, Ordering::Relaxed);
                entry.ofd_id.store(assigned_ofd, Ordering::Relaxed);
                entry.descriptor.store(host, Ordering::Release);
                Some(index as u32)
            })
    }
    /// # Safety
    /// If `close_cb` is `Some`, `context` must be valid to pass to `close_cb`.
    pub unsafe fn insert_at(
        &self,
        guest: u32,
        host: i32,
        path: &[u8],
        kind: DescriptorKind,
        context: *const c_void,
        close_cb: Option<CloseDescriptor>,
    ) -> bool {
        self.insert_at_with_ofd(guest, host, path, kind, 0, context, close_cb)
    }
    /// # Safety
    /// If `close_cb` is `Some`, `context` must be valid to pass to `close_cb`.
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn insert_at_with_ofd(
        &self,
        guest: u32,
        host: i32,
        path: &[u8],
        kind: DescriptorKind,
        ofd_id: u64,
        context: *const c_void,
        close_cb: Option<CloseDescriptor>,
    ) -> bool {
        if host < 0 || path.len() >= 1024 || path.contains(&0) {
            return false;
        }
        let Some(entry) = self.entries.get(guest as usize) else {
            return false;
        };
        if let Some(cb) = close_cb {
            let _ = self.close(guest, context, cb);
        }
        if entry
            .descriptor
            .compare_exchange(FREE, INSERTING, Ordering::AcqRel, Ordering::Relaxed)
            .is_err()
        {
            return false;
        }
        let assigned_ofd = if ofd_id == 0 {
            self.next_ofd_id.fetch_add(1, Ordering::Relaxed)
        } else {
            ofd_id
        };
        self.paths
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(guest as usize, path.to_vec().into_boxed_slice());
        entry.kind.store(kind as u8, Ordering::Relaxed);
        entry.synthetic_dir_emitted.store(0, Ordering::Relaxed);
        entry.ofd_id.store(assigned_ofd, Ordering::Relaxed);
        entry.descriptor.store(host, Ordering::Release);
        true
    }
    pub fn ofd_id(&self, guest: u32) -> Option<u64> {
        let entry = self.entries.get(guest as usize)?;
        let host = entry.descriptor.load(Ordering::Acquire);
        if host < 0 {
            return None;
        }
        let id = entry.ofd_id.load(Ordering::Acquire);
        (entry.descriptor.load(Ordering::Acquire) == host && id != 0).then_some(id)
    }
    pub fn any_with_ofd(&self, ofd_id: u64, exclude_guest: Option<u32>) -> bool {
        if ofd_id == 0 {
            return false;
        }
        self.entries.iter().enumerate().any(|(idx, entry)| {
            if exclude_guest == Some(idx as u32) {
                return false;
            }
            let host = entry.descriptor.load(Ordering::Acquire);
            host >= 0 && entry.ofd_id.load(Ordering::Acquire) == ofd_id
        })
    }
    pub fn host(&self, guest: u32) -> Option<i32> {
        self.entries.get(guest as usize).and_then(|slot| {
            let host = slot.descriptor.load(Ordering::Acquire);
            (host >= 0).then_some(host)
        })
    }
    pub fn mark_synthetic_dir_emitted(&self, guest: u32) -> bool {
        self.entries.get(guest as usize).is_some_and(|slot| {
            slot.descriptor.load(Ordering::Acquire) >= 0
                && slot.synthetic_dir_emitted.swap(1, Ordering::AcqRel) == 0
        })
    }
    pub fn kind(&self, guest: u32) -> Option<DescriptorKind> {
        self.host(guest)?;
        let kind = self.entries[guest as usize].kind.load(Ordering::Acquire);
        match kind {
            0 => Some(DescriptorKind::File),
            1 => Some(DescriptorKind::Socket),
            _ => None,
        }
    }
    pub fn lease(
        &self,
        guest: u32,
        context: *const c_void,
        close: Option<CloseDescriptor>,
    ) -> Option<DescriptorLease<'_>> {
        let entry = self.entries.get(guest as usize)?;
        loop {
            let host = entry.descriptor.load(Ordering::Acquire);
            if host == TAKING {
                std::hint::spin_loop();
                continue;
            }
            if host < 0 {
                return None;
            }
            entry.operations.fetch_add(1, Ordering::AcqRel);
            if entry.descriptor.load(Ordering::Acquire) == host {
                let kind = match entry.kind.load(Ordering::Acquire) {
                    0 => DescriptorKind::File,
                    1 => DescriptorKind::Socket,
                    _ => {
                        entry.release(host, context, close);
                        return None;
                    }
                };
                return Some(DescriptorLease {
                    entry,
                    host,
                    kind,
                    context,
                    close,
                });
            }
            // close() won the race after our first descriptor read. Although no
            // host callback was started, this may still be the final operation
            // responsible for completing the deferred close.
            entry.release(host, context, close);
        }
    }
    /// Marks a guest descriptor closed immediately. The host close is deferred
    /// while leases exist and is executed by the final lease instead.
    ///
    /// # Safety
    /// `context` must remain valid for `close` both now and until the final
    /// `DescriptorLease` on `guest` is dropped.
    pub unsafe fn close(
        &self,
        guest: u32,
        context: *const c_void,
        close: CloseDescriptor,
    ) -> Option<u32> {
        let entry = self.entries.get(guest as usize)?;
        let host = entry.descriptor.load(Ordering::Acquire);
        if host < 0 {
            return None;
        }
        entry
            .descriptor
            .compare_exchange(host, CLOSING, Ordering::AcqRel, Ordering::Acquire)
            .ok()?;
        if entry.operations.load(Ordering::Acquire) == 0
            && entry
                .descriptor
                .compare_exchange(CLOSING, FREE, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            self.paths
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&(guest as usize));
            return Some(close(context, host));
        }
        Some(0)
    }
    /// Takes only an unleased descriptor. A busy CLOSING entry is completed by
    /// its final lease, so drain never closes the same host handle twice.
    pub fn take(&self, guest: u32) -> Option<i32> {
        self.entries.get(guest as usize).and_then(|entry| {
            let host = entry.descriptor.load(Ordering::Acquire);
            if host < 0 {
                return None;
            }
            entry
                .descriptor
                .compare_exchange(host, TAKING, Ordering::AcqRel, Ordering::Acquire)
                .ok()?;
            if entry.operations.load(Ordering::Acquire) != 0 {
                let _ = entry.descriptor.compare_exchange(
                    TAKING,
                    host,
                    Ordering::Release,
                    Ordering::Relaxed,
                );
                return None;
            }
            entry
                .descriptor
                .compare_exchange(TAKING, FREE, Ordering::AcqRel, Ordering::Acquire)
                .ok()?;
            self.paths
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&(guest as usize));
            Some(host)
        })
    }
    pub fn path(&self, guest: u32, output: &mut [u8; 1024]) -> Option<usize> {
        let entry = self.entries.get(guest as usize)?;
        let host = entry.descriptor.load(Ordering::Acquire);
        if host < 0 {
            return None;
        }
        let len = {
            let paths = self.paths.lock().unwrap_or_else(|e| e.into_inner());
            let bytes = paths.get(&(guest as usize))?;
            if bytes.len() >= output.len() {
                return None;
            }
            output[..bytes.len()].copy_from_slice(bytes);
            output[bytes.len()] = 0;
            bytes.len() + 1
        };
        (entry.descriptor.load(Ordering::Acquire) == host).then_some(len)
    }
    pub fn drain(&self, mut close: impl FnMut(i32)) {
        for index in 0..self.entries.len() {
            if let Some(host) = self.take(index as u32) {
                close(host);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" fn close(context: *const c_void, descriptor: i32) -> u32 {
        (*(context as *mut Vec<i32>)).push(descriptor);
        0
    }

    #[test]
    fn descriptor_reuse_preserves_the_virtual_path_for_each_object() {
        let files = Files::default();
        assert_eq!(files.insert_path(91, b"/"), Some(3));
        assert_eq!(files.insert_path(105, b"/usr/lib/dyld"), Some(4));
        let mut path = [0u8; 1024];
        assert_eq!(files.path(3, &mut path), Some(2));
        assert_eq!(&path[..2], b"/\0");
        assert_eq!(files.path(4, &mut path), Some(14));
        assert_eq!(&path[..14], b"/usr/lib/dyld\0");
        assert_eq!(files.take(3), Some(91));
        assert_eq!(files.insert_path(106, b"/usr"), Some(3));
        assert_eq!(files.path(3, &mut path), Some(5));
        assert_eq!(&path[..5], b"/usr\0");
        assert!(files.insert_path(107, b"invalid\0suffix").is_none());
    }
    #[test]
    fn guest_names_are_separate_and_handles_close_exactly_once() {
        let files = Files::default();
        assert_eq!(files.insert(91), Some(3));
        assert_eq!(files.insert(105), Some(4));
        assert_eq!(files.host(3), Some(91));
        assert_eq!(files.kind(3), Some(DescriptorKind::File));
        assert_eq!(files.host(91), None);
        assert_eq!(files.insert_socket(108), Some(5));
        assert_eq!(files.kind(5), Some(DescriptorKind::Socket));
        assert_eq!(files.host(5), Some(108));
        assert_eq!(files.take(3), Some(91));
        assert_eq!(files.take(3), None);
        let mut closed = vec![];
        files.drain(|fd| closed.push(fd));
        files.drain(|_| panic!("descriptor closed twice"));
        assert_eq!(closed, [105, 108]);
    }

    #[test]
    fn close_waits_for_live_leases_without_reusing_or_retyping_the_slot() {
        let files = Files::default();
        let mut closed = vec![];
        let context = (&mut closed as *mut Vec<i32>).cast();
        assert_eq!(files.insert_socket(91), Some(3));
        let lease = files.lease(3, context, Some(close)).unwrap();
        assert_eq!(lease.host(), 91);
        assert_eq!(lease.kind(), DescriptorKind::Socket);
        assert_eq!(unsafe { files.close(3, context, close) }, Some(0));
        assert!(closed.is_empty());
        assert_eq!(files.insert(105), Some(4));
        assert_eq!(files.take(4), Some(105));
        assert!(files.lease(3, context, Some(close)).is_none());
        assert_eq!(unsafe { files.close(3, context, close) }, None);
        drop(lease);
        assert_eq!(closed, [91]);
        assert_eq!(files.insert_socket(105), Some(3));
        assert_eq!(files.kind(3), Some(DescriptorKind::Socket));
        assert_eq!(files.take(3), Some(105));
    }

    #[test]
    fn failed_lease_publication_still_completes_a_deferred_close() {
        let files = Files::default();
        let mut closed = vec![];
        let context = (&mut closed as *mut Vec<i32>).cast();
        assert_eq!(files.insert_socket(91), Some(3));
        let entry = &files.entries[3];
        // Controlled interleaving: the acquirer incremented operations, then
        // close wins before the second descriptor load rejects publication.
        entry.operations.fetch_add(1, Ordering::AcqRel);
        assert_eq!(unsafe { files.close(3, context, close) }, Some(0));
        assert!(closed.is_empty());
        entry.release(91, context, Some(close));
        assert_eq!(closed, [91]);
        assert_eq!(entry.descriptor.load(Ordering::Acquire), FREE);
        assert_eq!(entry.operations.load(Ordering::Acquire), 0);
        assert_eq!(files.insert_socket(105), Some(3));
        assert_eq!(files.take(3), Some(105));
    }

    #[test]
    fn take_restores_descriptor_when_operation_lease_is_active() {
        let files = Files::default();
        let mut closed = vec![];
        let context = (&mut closed as *mut Vec<i32>).cast();
        assert_eq!(files.insert_socket(91), Some(3));
        let lease = files.lease(3, context, Some(close)).unwrap();
        assert_eq!(files.take(3), None);
        assert_eq!(files.host(3), Some(91));
        drop(lease);
        assert_eq!(files.take(3), Some(91));
        assert!(closed.is_empty());
    }

    #[test]
    fn ofd_ids_distinguish_separate_opens_and_share_across_dup() {
        let files = Files::default();
        let fd1 = files.insert_path(10, b"/tmp/lock.db").unwrap();
        let fd2 = files.insert_path(11, b"/tmp/lock.db").unwrap();
        let ofd1 = files.ofd_id(fd1).unwrap();
        let ofd2 = files.ofd_id(fd2).unwrap();
        assert_ne!(ofd1, ofd2);
        let fd3 = files
            .insert_from_with_ofd(3, 12, b"/tmp/lock.db", DescriptorKind::File, ofd1)
            .unwrap();
        assert_eq!(files.ofd_id(fd3), Some(ofd1));
        assert!(files.any_with_ofd(ofd1, Some(fd1)));
        assert!(!files.any_with_ofd(ofd2, Some(fd2)));
        assert_eq!(files.take(fd1), Some(10));
        assert!(files.ofd_id(fd1).is_none());
        assert!(files.any_with_ofd(ofd1, None));
        assert_eq!(files.take(fd3), Some(12));
        assert!(!files.any_with_ofd(ofd1, None));
    }
}
