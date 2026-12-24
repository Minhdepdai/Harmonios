//! Thread-safe Mach port allocator and right tracker.

use std::collections::HashMap;
use std::fmt;
use std::sync::RwLock;

/// Mach port name (32-bit integer matching Darwin `mach_port_t`).
pub type MachPort = u32;

/// Null Mach port name (`MACH_PORT_NULL`).
pub const MACH_PORT_NULL: MachPort = 0;

/// Dead Mach port name (`MACH_PORT_DEAD`).
pub const MACH_PORT_DEAD: MachPort = 0xffff_ffff;

/// First dynamically allocated port name; ports below this are reserved for
/// well-known task/host/bootstrap ports.
pub const FIRST_DYNAMIC_PORT: MachPort = 0x1000;

/// Mach port right types tracked by [`PortTable`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PortRight {
    Send,
    Receive,
    SendOnce,
    PortSet,
}

/// Snapshot of a tracked port's rights and metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortEntry {
    pub port: MachPort,
    pub label: Option<String>,
    pub send_refs: u32,
    pub receive_refs: u32,
    pub send_once_refs: u32,
    pub is_port_set: bool,
    pub members: Vec<MachPort>,
    pub alive: bool,
}

impl PortEntry {
    fn new(port: MachPort, right: PortRight, label: Option<String>) -> Self {
        let mut entry = Self {
            port,
            label,
            send_refs: 0,
            receive_refs: 0,
            send_once_refs: 0,
            is_port_set: false,
            members: Vec::new(),
            alive: true,
        };
        entry.increment(right);
        entry
    }

    fn increment(&mut self, right: PortRight) {
        match right {
            PortRight::Send => self.send_refs = self.send_refs.saturating_add(1),
            PortRight::Receive => self.receive_refs = self.receive_refs.saturating_add(1),
            PortRight::SendOnce => self.send_once_refs = self.send_once_refs.saturating_add(1),
            PortRight::PortSet => self.is_port_set = true,
        }
    }

    fn has_right(&self, right: PortRight) -> bool {
        if !self.alive {
            return false;
        }
        match right {
            PortRight::Send => self.send_refs > 0,
            PortRight::Receive => self.receive_refs > 0,
            PortRight::SendOnce => self.send_once_refs > 0,
            PortRight::PortSet => self.is_port_set,
        }
    }

    fn has_any_right(&self) -> bool {
        self.send_refs > 0 || self.receive_refs > 0 || self.send_once_refs > 0 || self.is_port_set
    }
}

/// Errors returned by [`PortTable`] operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortError {
    InvalidPort(MachPort),
    AlreadyExists(MachPort),
    RightNotHeld(MachPort, PortRight),
    NotAPortSet(MachPort),
}

impl fmt::Display for PortError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PortError::InvalidPort(p) => write!(f, "invalid or dead mach port: 0x{p:x}"),
            PortError::AlreadyExists(p) => write!(f, "mach port already exists: 0x{p:x}"),
            PortError::RightNotHeld(p, r) => write!(f, "port 0x{p:x} does not hold right {r:?}"),
            PortError::NotAPortSet(p) => write!(f, "port 0x{p:x} is not a port set"),
        }
    }
}

impl std::error::Error for PortError {}

#[derive(Debug)]
struct PortTableInner {
    next_port: MachPort,
    entries: HashMap<MachPort, PortEntry>,
}

/// Thread-safe Mach port allocator and right tracker.
#[derive(Debug)]
pub struct PortTable {
    inner: RwLock<PortTableInner>,
}

impl Default for PortTable {
    fn default() -> Self {
        Self::new()
    }
}

impl PortTable {
    /// Creates an empty port table with dynamic allocation starting at [`FIRST_DYNAMIC_PORT`].
    pub fn new() -> Self {
        Self {
            inner: RwLock::new(PortTableInner {
                next_port: FIRST_DYNAMIC_PORT,
                entries: HashMap::new(),
            }),
        }
    }

    /// Allocates a fresh port holding the specified `right`.
    pub fn allocate(&self, right: PortRight, label: Option<String>) -> MachPort {
        let mut inner = self.inner.write().expect("port table lock poisoned");
        let port = loop {
            let candidate = inner.next_port;
            inner.next_port = inner.next_port.wrapping_add(1);
            if inner.next_port < FIRST_DYNAMIC_PORT || inner.next_port == MACH_PORT_DEAD {
                inner.next_port = FIRST_DYNAMIC_PORT;
            }
            if candidate != MACH_PORT_NULL
                && candidate != MACH_PORT_DEAD
                && !inner.entries.contains_key(&candidate)
            {
                break candidate;
            }
        };
        inner.entries.insert(port, PortEntry::new(port, right, label));
        port
    }

    /// Convenience helper that allocates a port holding both `Receive` and `Send` rights.
    pub fn allocate_receive_and_send(&self, label: impl Into<String>) -> MachPort {
        let port = self.allocate(PortRight::Receive, Some(label.into()));
        let _ = self.add_right(port, PortRight::Send);
        port
    }

    /// Inserts a well-known / reserved port name into the table.
    pub fn insert_reserved(
        &self,
        port: MachPort,
        right: PortRight,
        label: Option<String>,
    ) -> Result<(), PortError> {
        if port == MACH_PORT_NULL || port == MACH_PORT_DEAD {
            return Err(PortError::InvalidPort(port));
        }
        let mut inner = self.inner.write().expect("port table lock poisoned");
        if inner.entries.contains_key(&port) {
            return Err(PortError::AlreadyExists(port));
        }
        inner.entries.insert(port, PortEntry::new(port, right, label));
        Ok(())
    }

    /// Adds a right reference to an existing live port.
    pub fn add_right(&self, port: MachPort, right: PortRight) -> Result<(), PortError> {
        let mut inner = self.inner.write().expect("port table lock poisoned");
        let entry = inner
            .entries
            .get_mut(&port)
            .filter(|e| e.alive)
            .ok_or(PortError::InvalidPort(port))?;
        entry.increment(right);
        Ok(())
    }

    /// Releases a single reference of `right`.
    ///
    /// Returns `Ok(true)` if the port has no remaining rights and was removed.
    pub fn release_right(&self, port: MachPort, right: PortRight) -> Result<bool, PortError> {
        let mut inner = self.inner.write().expect("port table lock poisoned");
        let should_remove = {
            let entry = inner
                .entries
                .get_mut(&port)
                .filter(|e| e.alive)
                .ok_or(PortError::InvalidPort(port))?;
            match right {
                PortRight::Send => {
                    if entry.send_refs == 0 {
                        return Err(PortError::RightNotHeld(port, right));
                    }
                    entry.send_refs -= 1;
                }
                PortRight::Receive => {
                    if entry.receive_refs == 0 {
                        return Err(PortError::RightNotHeld(port, right));
                    }
                    entry.receive_refs -= 1;
                }
                PortRight::SendOnce => {
                    if entry.send_once_refs == 0 {
                        return Err(PortError::RightNotHeld(port, right));
                    }
                    entry.send_once_refs -= 1;
                }
                PortRight::PortSet => {
                    if !entry.is_port_set {
                        return Err(PortError::RightNotHeld(port, right));
                    }
                    entry.is_port_set = false;
                    entry.members.clear();
                }
            }
            !entry.has_any_right()
        };

        if should_remove {
            inner.entries.remove(&port);
            for other in inner.entries.values_mut() {
                if other.is_port_set {
                    other.members.retain(|&m| m != port);
                }
            }
        }
        Ok(should_remove)
    }

    /// Adds `member` to a `PortSet`.
    pub fn add_to_port_set(&self, set_port: MachPort, member: MachPort) -> Result<(), PortError> {
        let mut inner = self.inner.write().expect("port table lock poisoned");
        if !inner.entries.get(&member).is_some_and(|e| e.alive) {
            return Err(PortError::InvalidPort(member));
        }
        let set_entry = inner
            .entries
            .get_mut(&set_port)
            .filter(|e| e.alive)
            .ok_or(PortError::InvalidPort(set_port))?;
        if !set_entry.is_port_set {
            return Err(PortError::NotAPortSet(set_port));
        }
        if !set_entry.members.contains(&member) {
            set_entry.members.push(member);
        }
        Ok(())
    }

    /// Removes `member` from a `PortSet`.
    pub fn remove_from_port_set(
        &self,
        set_port: MachPort,
        member: MachPort,
    ) -> Result<(), PortError> {
        let mut inner = self.inner.write().expect("port table lock poisoned");
        let set_entry = inner
            .entries
            .get_mut(&set_port)
            .filter(|e| e.alive)
            .ok_or(PortError::InvalidPort(set_port))?;
        if !set_entry.is_port_set {
            return Err(PortError::NotAPortSet(set_port));
        }
        set_entry.members.retain(|&m| m != member);
        Ok(())
    }

    /// Returns the current members of a `PortSet`.
    pub fn port_set_members(&self, set_port: MachPort) -> Result<Vec<MachPort>, PortError> {
        let inner = self.inner.read().expect("port table lock poisoned");
        let set_entry = inner
            .entries
            .get(&set_port)
            .filter(|e| e.alive)
            .ok_or(PortError::InvalidPort(set_port))?;
        if !set_entry.is_port_set {
            return Err(PortError::NotAPortSet(set_port));
        }
        Ok(set_entry.members.clone())
    }

    /// Returns `true` if `port` is live in this table.
    pub fn contains(&self, port: MachPort) -> bool {
        let inner = self.inner.read().expect("port table lock poisoned");
        inner.entries.get(&port).is_some_and(|e| e.alive)
    }

    /// Returns `true` if `port` is live and currently holds `right`.
    pub fn has_right(&self, port: MachPort, right: PortRight) -> bool {
        let inner = self.inner.read().expect("port table lock poisoned");
        inner.entries.get(&port).is_some_and(|e| e.has_right(right))
    }

    /// Returns a cloned snapshot of `port`'s entry, if present.
    pub fn get(&self, port: MachPort) -> Option<PortEntry> {
        let inner = self.inner.read().expect("port table lock poisoned");
        inner.entries.get(&port).cloned()
    }

    /// Returns the optional diagnostic label associated with `port`.
    pub fn label(&self, port: MachPort) -> Option<String> {
        let inner = self.inner.read().expect("port table lock poisoned");
        inner.entries.get(&port).and_then(|e| e.label.clone())
    }

    /// Immediately deallocates `port` and removes it from any port sets.
    pub fn deallocate(&self, port: MachPort) -> bool {
        let mut inner = self.inner.write().expect("port table lock poisoned");
        let removed = inner.entries.remove(&port).is_some();
        if removed {
            for other in inner.entries.values_mut() {
                if other.is_port_set {
                    other.members.retain(|&m| m != port);
                }
            }
        }
        removed
    }

    /// Number of currently live ports.
    pub fn len(&self) -> usize {
        let inner = self.inner.read().expect("port table lock poisoned");
        inner.entries.len()
    }

    /// Returns `true` if there are no live ports.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn allocates_unique_ports_and_tracks_rights() {
        let table = PortTable::new();
        let p1 = table.allocate(PortRight::Receive, Some("svc.one".into()));
        let p2 = table.allocate(PortRight::SendOnce, Some("reply.one".into()));
        assert_ne!(p1, p2);
        assert!(p1 >= FIRST_DYNAMIC_PORT);
        assert!(table.has_right(p1, PortRight::Receive));
        assert!(!table.has_right(p1, PortRight::Send));
        assert!(table.has_right(p2, PortRight::SendOnce));

        table.add_right(p1, PortRight::Send).unwrap();
        assert!(table.has_right(p1, PortRight::Send));
        assert!(!table.release_right(p1, PortRight::Send).unwrap());
        assert!(table.contains(p1));
        assert!(table.release_right(p1, PortRight::Receive).unwrap());
        assert!(!table.contains(p1));
    }

    #[test]
    fn manages_port_sets_and_cleans_up_on_deallocate() {
        let table = PortTable::new();
        let set = table.allocate(PortRight::PortSet, Some("main.set".into()));
        let member = table.allocate_receive_and_send("member.a");

        table.add_to_port_set(set, member).unwrap();
        assert_eq!(table.port_set_members(set).unwrap(), vec![member]);

        assert!(table.deallocate(member));
        assert!(table.port_set_members(set).unwrap().is_empty());
    }

    #[test]
    fn thread_safe_concurrent_allocation() {
        let table = Arc::new(PortTable::new());
        let mut handles = Vec::new();
        for t in 0..8 {
            let tbl = Arc::clone(&table);
            handles.push(thread::spawn(move || {
                (0..64)
                    .map(|i| tbl.allocate(PortRight::Send, Some(format!("t{t}-{i}"))))
                    .collect::<Vec<_>>()
            }));
        }
        let mut all_ports = Vec::new();
        for h in handles {
            all_ports.extend(h.join().unwrap());
        }
        all_ports.sort_unstable();
        all_ports.dedup();
        assert_eq!(all_ports.len(), 8 * 64);
        assert_eq!(table.len(), 8 * 64);
    }
}
