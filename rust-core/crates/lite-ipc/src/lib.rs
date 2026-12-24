//! Lightweight Mach IPC, XPC envelope codec, and bootstrap service namespace.
//!
//! Designed for standalone, zero-simulator-bloat execution where every IPC
//! lookup or dispatch either resolves to an in-process Rust service or returns
//! an immediate non-hanging error reply.

pub mod bootstrap;
pub mod fast_hash;
pub mod port_table;
pub mod process_model;
pub mod xpc;

pub use bootstrap::{BootstrapNamespace, SystemService, DEFAULT_WILDCARD_PREFIXES};
pub use fast_hash::{FxBuildHasher, FxHashMap, FxHashSet, FxHasher};
pub use process_model::{ExecutionMode, InProcessHost, IpcTransport, ProcessHost, RelayedMachMsg};
pub use port_table::{
    MachPort, PortEntry, PortError, PortRight, PortTable, FIRST_DYNAMIC_PORT, MACH_PORT_DEAD,
    MACH_PORT_NULL,
};
pub use xpc::{
    MachMessage, XpcCodec, XpcError, XpcMessage, XpcValue, BOOTSTRAP_UNKNOWN_SERVICE, KERN_SUCCESS,
    MACH_MSG_BOOTSTRAP_LOOK_UP, XPC_ERROR_SERVICE_UNAVAILABLE, XPC_MAGIC_W00T,
    XPC_ROUTINE_BOOTSTRAP_LOOKUP_207, XPC_ROUTINE_BOOTSTRAP_LOOKUP_804, XPC_VERSION_5,
};
