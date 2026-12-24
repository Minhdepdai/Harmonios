//! Bootstrap service registry and Mach/XPC dispatcher.
//!
//! Supports exact service names, aliases, and wildcard prefixes (such as
//! `com.apple.lsd.`, `com.apple.backboard.`, `com.apple.frontboard.`,
//! `com.apple.uikit.`, and `com.apple.coreservices.`) while guaranteeing that
//! unresolved lookups never loop back into an unread `vpm_inbox`.

use crate::fast_hash::FxHashMap;
use crate::port_table::{MachPort, PortRight, PortTable, MACH_PORT_NULL};
use crate::xpc::{MachMessage, XpcCodec, XpcMessage};
use std::sync::{Arc, RwLock};

/// Standard Apple service prefixes supported for wildcard namespace routing.
pub const DEFAULT_WILDCARD_PREFIXES: &[&str] = &[
    "com.apple.lsd.",
    "com.apple.backboard.",
    "com.apple.frontboard.",
    "com.apple.uikit.",
    "com.apple.coreservices.",
];

/// Well-known reserved port name for the bootstrap server itself.
pub const BOOTSTRAP_PORT_RESERVED: MachPort = 0x0103;

/// Trait implemented by in-process Rust system services registered in [`BootstrapNamespace`].
pub trait SystemService: Send + Sync {
    /// Primary Mach/XPC bootstrap name (e.g. `"com.apple.cfprefsd.daemon"`).
    fn name(&self) -> &str;

    /// Additional exact service names that route to this service.
    fn aliases(&self) -> &[&str] {
        &[]
    }

    /// Wildcard prefixes (e.g. `"com.apple.lsd."`) handled by this service.
    fn prefixes(&self) -> &[&str] {
        &[]
    }

    /// Handles a raw [`MachMessage`].
    ///
    /// Default implementation decodes XPC `w00t` payloads and forwards to
    /// [`SystemService::handle_xpc`], returning an immediate non-hanging reply.
    fn handle_mach(&self, msg: &MachMessage) -> Option<MachMessage> {
        if msg.is_xpc() {
            if let Ok(xpc_req) = XpcCodec::decode(&msg.payload) {
                let xpc_reply = self
                    .handle_xpc(&xpc_req)
                    .unwrap_or_else(|| XpcCodec::build_ok_reply(xpc_req.msg_id, msg.local_port));
                let encoded = XpcCodec::encode(&xpc_reply);
                return Some(MachMessage::new(
                    msg.local_port,
                    msg.remote_port,
                    xpc_reply.msg_id,
                    encoded,
                ));
            }
        }
        let reply = XpcCodec::build_ok_reply(msg.msgh_id, msg.local_port)
            .with_field("service", self.name());
        Some(MachMessage::new(
            msg.local_port,
            msg.remote_port,
            reply.msg_id,
            XpcCodec::encode(&reply),
        ))
    }

    /// Handles a decoded [`XpcMessage`] and returns an optional reply.
    fn handle_xpc(&self, msg: &XpcMessage) -> Option<XpcMessage>;
}

struct NamespaceState {
    /// Exact primary name -> service.
    services: FxHashMap<String, Arc<dyn SystemService>>,
    /// Exact alias -> primary name.
    aliases: FxHashMap<String, String>,
    /// Wildcard prefixes sorted longest-first for deterministic matching.
    prefixes: Vec<(String, Arc<dyn SystemService>)>,
    /// Service name -> allocated Mach port.
    name_to_port: FxHashMap<String, MachPort>,
    /// Mach port -> bound service.
    port_to_service: FxHashMap<MachPort, Arc<dyn SystemService>>,
}

/// Thread-safe bootstrap namespace mapping service names, aliases, and wildcard
/// prefixes to Mach ports backed by in-process [`SystemService`] handlers.
pub struct BootstrapNamespace {
    ports: Arc<PortTable>,
    bootstrap_port: MachPort,
    state: RwLock<NamespaceState>,
}

impl Default for BootstrapNamespace {
    fn default() -> Self {
        Self::new()
    }
}

impl BootstrapNamespace {
    /// Creates a new namespace with its own [`PortTable`].
    pub fn new() -> Self {
        Self::with_port_table(Arc::new(PortTable::new()))
    }

    /// Creates a new namespace sharing an existing [`PortTable`].
    pub fn with_port_table(ports: Arc<PortTable>) -> Self {
        let bootstrap_port = if ports
            .insert_reserved(
                BOOTSTRAP_PORT_RESERVED,
                PortRight::Receive,
                Some("com.apple.bootstrap".into()),
            )
            .is_ok()
        {
            let _ = ports.add_right(BOOTSTRAP_PORT_RESERVED, PortRight::Send);
            BOOTSTRAP_PORT_RESERVED
        } else {
            ports.allocate_receive_and_send("com.apple.bootstrap")
        };

        Self {
            ports,
            bootstrap_port,
            state: RwLock::new(NamespaceState {
                services: FxHashMap::default(),
                aliases: FxHashMap::default(),
                prefixes: Vec::new(),
                name_to_port: FxHashMap::default(),
                port_to_service: FxHashMap::default(),
            }),
        }
    }

    /// Returns a reference to the underlying [`PortTable`].
    pub fn port_table(&self) -> &Arc<PortTable> {
        &self.ports
    }

    /// Returns the Mach port of the bootstrap service itself.
    pub fn bootstrap_port(&self) -> MachPort {
        self.bootstrap_port
    }

    /// Registers a [`SystemService`] under its primary name, all declared aliases,
    /// and all declared wildcard prefixes, returning its allocated primary port.
    pub fn register_service(&self, service: Arc<dyn SystemService>) -> MachPort {
        let primary = service.name().to_string();
        let port = self.ports.allocate_receive_and_send(primary.clone());

        let mut state = self.state.write().expect("bootstrap namespace lock poisoned");
        state.services.insert(primary.clone(), Arc::clone(&service));
        state.name_to_port.insert(primary.clone(), port);
        state.port_to_service.insert(port, Arc::clone(&service));

        for &alias in service.aliases() {
            state.aliases.insert(alias.to_string(), primary.clone());
        }
        for &prefix in service.prefixes() {
            Self::insert_prefix_locked(&mut state.prefixes, prefix.to_string(), Arc::clone(&service));
        }
        port
    }

    /// Registers an explicit alias pointing to an already-registered service name.
    pub fn register_alias(&self, alias: impl Into<String>, target_name: impl Into<String>) -> bool {
        let target = target_name.into();
        let mut state = self.state.write().expect("bootstrap namespace lock poisoned");
        if !state.services.contains_key(&target) {
            return false;
        }
        state.aliases.insert(alias.into(), target);
        true
    }

    /// Registers a wildcard prefix handler (e.g. `"com.apple.lsd."`).
    pub fn register_prefix(&self, prefix: impl Into<String>, service: Arc<dyn SystemService>) {
        let mut state = self.state.write().expect("bootstrap namespace lock poisoned");
        Self::insert_prefix_locked(&mut state.prefixes, prefix.into(), service);
    }

    fn insert_prefix_locked(
        prefixes: &mut Vec<(String, Arc<dyn SystemService>)>,
        prefix: String,
        service: Arc<dyn SystemService>,
    ) {
        if let Some(existing) = prefixes.iter_mut().find(|(p, _)| *p == prefix) {
            existing.1 = service;
        } else {
            prefixes.push((prefix, service));
        }
        // Longest prefix first so more specific prefixes win deterministically.
        prefixes.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
    }

    /// Resolves `service_name` via exact match -> alias -> longest wildcard prefix.
    pub fn resolve_service(&self, service_name: &str) -> Option<Arc<dyn SystemService>> {
        let state = self.state.read().expect("bootstrap namespace lock poisoned");
        Self::resolve_locked(&state, service_name)
    }

    fn resolve_locked(
        state: &NamespaceState,
        service_name: &str,
    ) -> Option<Arc<dyn SystemService>> {
        if let Some(svc) = state.services.get(service_name) {
            return Some(Arc::clone(svc));
        }
        if let Some(target) = state.aliases.get(service_name) {
            if let Some(svc) = state.services.get(target) {
                return Some(Arc::clone(svc));
            }
        }
        for (prefix, svc) in &state.prefixes {
            if service_name.starts_with(prefix.as_str()) {
                return Some(Arc::clone(svc));
            }
        }
        None
    }

    /// Looks up the port for `service_name`, allocating and binding a fresh port
    /// on demand if the name resolves via an alias or wildcard prefix.
    ///
    /// Returns `None` if no service matches; never loops back to an unread inbox.
    pub fn lookup_or_create_port(&self, service_name: &str) -> Option<MachPort> {
        // Fast path: already bound to a live port.
        {
            let state = self.state.read().expect("bootstrap namespace lock poisoned");
            if let Some(&port) = state.name_to_port.get(service_name) {
                if self.ports.contains(port) {
                    return Some(port);
                }
            }
        }

        // Slow path: resolve exact/alias/prefix and bind a port.
        let mut state = self.state.write().expect("bootstrap namespace lock poisoned");
        if let Some(&port) = state.name_to_port.get(service_name) {
            if self.ports.contains(port) {
                return Some(port);
            }
        }

        let service = Self::resolve_locked(&state, service_name)?;

        // If this was an exact alias to a service whose primary port is already live,
        // reuse the primary port or allocate a dedicated port for wildcard children.
        let port = if let Some(target) = state.aliases.get(service_name) {
            if let Some(&primary_port) = state.name_to_port.get(target) {
                if self.ports.contains(primary_port) {
                    state.name_to_port.insert(service_name.to_string(), primary_port);
                    return Some(primary_port);
                }
            }
            self.ports.allocate_receive_and_send(service_name)
        } else {
            self.ports.allocate_receive_and_send(service_name)
        };

        state.name_to_port.insert(service_name.to_string(), port);
        state.port_to_service.insert(port, service);
        Some(port)
    }

    /// Returns `true` if `port` is a live port managed by this namespace
    /// (either the bootstrap port itself or a bound service port).
    pub fn has_port(&self, port: MachPort) -> bool {
        if port == MACH_PORT_NULL || !self.ports.contains(port) {
            return false;
        }
        if port == self.bootstrap_port {
            return true;
        }
        let state = self.state.read().expect("bootstrap namespace lock poisoned");
        state.port_to_service.contains_key(&port)
    }

    /// Returns the service bound to `port`, if any.
    pub fn service_for_port(&self, port: MachPort) -> Option<Arc<dyn SystemService>> {
        let state = self.state.read().expect("bootstrap namespace lock poisoned");
        state.port_to_service.get(&port).cloned()
    }

    /// Lists all registered primary service names.
    pub fn registered_services(&self) -> Vec<String> {
        let state = self.state.read().expect("bootstrap namespace lock poisoned");
        let mut names: Vec<String> = state.services.keys().cloned().collect();
        names.sort();
        names
    }

    /// Dispatches a [`MachMessage`] synchronously without ever blocking or looping
    /// back into an unread `vpm_inbox`.
    pub fn dispatch_mach(&self, msg: &MachMessage) -> MachMessage {
        if msg.remote_port == self.bootstrap_port || msg.is_bootstrap_lookup() {
            let service_name = XpcCodec::extract_bootstrap_service_name(msg)
                .unwrap_or_else(|| "<unnamed>".to_string());
            let reply = match self.lookup_or_create_port(&service_name) {
                Some(port) => XpcCodec::build_bootstrap_lookup_reply(
                    msg.msgh_id,
                    msg.local_port,
                    &service_name,
                    port,
                ),
                None => XpcCodec::build_service_unavailable_reply(
                    msg.msgh_id,
                    msg.local_port,
                    &service_name,
                ),
            };
            return MachMessage::new(
                msg.local_port,
                self.bootstrap_port,
                reply.msg_id,
                XpcCodec::encode(&reply),
            );
        }

        if let Some(service) = self.service_for_port(msg.remote_port) {
            if let Some(reply) = service.handle_mach(msg) {
                return reply;
            }
            let ok = XpcCodec::build_ok_reply(msg.msgh_id, msg.local_port)
                .with_field("service", service.name());
            return MachMessage::new(
                msg.local_port,
                msg.remote_port,
                ok.msg_id,
                XpcCodec::encode(&ok),
            );
        }

        let label = self
            .ports
            .label(msg.remote_port)
            .unwrap_or_else(|| format!("port:0x{:x}", msg.remote_port));
        let unavailable =
            XpcCodec::build_service_unavailable_reply(msg.msgh_id, msg.local_port, &label);
        MachMessage::new(
            msg.local_port,
            msg.remote_port,
            unavailable.msg_id,
            XpcCodec::encode(&unavailable),
        )
    }

    /// Dispatches an [`XpcMessage`] to `remote_port` (or handles bootstrap lookups),
    /// always returning a non-hanging reply.
    pub fn dispatch_xpc(&self, remote_port: MachPort, msg: &XpcMessage) -> XpcMessage {
        if remote_port == self.bootstrap_port || msg.is_bootstrap_lookup() {
            let service_name = msg.bootstrap_service_name().unwrap_or("<unnamed>");
            return match self.lookup_or_create_port(service_name) {
                Some(port) => XpcCodec::build_bootstrap_lookup_reply(
                    msg.msg_id,
                    msg.reply_port,
                    service_name,
                    port,
                ),
                None => XpcCodec::build_service_unavailable_reply(
                    msg.msg_id,
                    msg.reply_port,
                    service_name,
                ),
            };
        }

        if let Some(service) = self.service_for_port(remote_port) {
            return service
                .handle_xpc(msg)
                .unwrap_or_else(|| XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port));
        }

        let label = self
            .ports
            .label(remote_port)
            .unwrap_or_else(|| format!("port:0x{:x}", remote_port));
        XpcCodec::build_service_unavailable_reply(msg.msg_id, msg.reply_port, &label)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xpc::{
        BOOTSTRAP_UNKNOWN_SERVICE, MACH_MSG_BOOTSTRAP_LOOK_UP, XPC_ROUTINE_BOOTSTRAP_LOOKUP_207,
        XPC_ROUTINE_BOOTSTRAP_LOOKUP_804,
    };

    struct DummyService {
        primary: &'static str,
        aliases: &'static [&'static str],
        prefixes: &'static [&'static str],
    }

    impl SystemService for DummyService {
        fn name(&self) -> &str {
            self.primary
        }

        fn aliases(&self) -> &[&str] {
            self.aliases
        }

        fn prefixes(&self) -> &[&str] {
            self.prefixes
        }

        fn handle_xpc(&self, msg: &XpcMessage) -> Option<XpcMessage> {
            Some(
                XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                    .with_field("handled_by", self.primary),
            )
        }
    }

    #[test]
    fn resolves_exact_alias_and_wildcard_prefixes() {
        let ns = BootstrapNamespace::new();
        let lsd = Arc::new(DummyService {
            primary: "com.apple.lsd.mapdb",
            aliases: &["com.apple.lsd.open"],
            prefixes: &["com.apple.lsd."],
        });
        let primary_port = ns.register_service(lsd);
        assert!(ns.has_port(primary_port));
        assert!(ns.has_port(ns.bootstrap_port()));

        // Alias resolves to primary port.
        let alias_port = ns.lookup_or_create_port("com.apple.lsd.open").unwrap();
        assert_eq!(alias_port, primary_port);

        // Wildcard prefix allocates a live port on demand.
        let child_port = ns.lookup_or_create_port("com.apple.lsd.advertising").unwrap();
        assert!(ns.has_port(child_port));
        assert_eq!(
            ns.lookup_or_create_port("com.apple.lsd.advertising"),
            Some(child_port)
        );

        let reply = ns.dispatch_xpc(child_port, &XpcMessage::new(1));
        assert_eq!(reply.get_bool("ok"), Some(true));
        assert_eq!(reply.get_str("handled_by"), Some("com.apple.lsd.mapdb"));
    }

    #[test]
    fn unknown_service_returns_immediate_unavailable_reply() {
        let ns = BootstrapNamespace::new();
        assert_eq!(ns.lookup_or_create_port("com.apple.does.not.exist"), None);
        assert!(!ns.has_port(0x9999));

        for lookup_id in [
            MACH_MSG_BOOTSTRAP_LOOK_UP,
            XPC_ROUTINE_BOOTSTRAP_LOOKUP_207,
            XPC_ROUTINE_BOOTSTRAP_LOOKUP_804,
        ] {
            let req = XpcMessage::new(lookup_id)
                .with_reply_port(0x1234)
                .with_field("name", "com.apple.missing.svc");
            let reply = ns.dispatch_xpc(ns.bootstrap_port(), &req);
            assert_eq!(reply.get_bool("ok"), Some(false));
            assert_eq!(
                reply.get_i64("error"),
                Some(i64::from(BOOTSTRAP_UNKNOWN_SERVICE))
            );
            assert_eq!(reply.get_port("port"), Some(MACH_PORT_NULL));
        }

        // Raw Mach dispatch to unknown port also never hangs.
        let raw = MachMessage::new(0x9999, 0x1234, 42, vec![]);
        let reply_mach = ns.dispatch_mach(&raw);
        let decoded = XpcCodec::decode(&reply_mach.payload).unwrap();
        assert_eq!(decoded.get_bool("ok"), Some(false));
        assert_eq!(
            decoded.get_i64("error"),
            Some(i64::from(BOOTSTRAP_UNKNOWN_SERVICE))
        );
    }
}
