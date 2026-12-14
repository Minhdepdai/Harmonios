use super::system_service::SystemService;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
pub struct ServiceName(pub String);

impl From<&str> for ServiceName {
    fn from(s: &str) -> Self {
        Self(s.to_string())
    }
}

impl AsRef<str> for ServiceName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

pub struct BootstrapNamespace {
    ports: Mutex<HashMap<ServiceName, u32>>,
    services: Mutex<HashMap<ServiceName, Arc<dyn SystemService>>>,
}

impl Default for BootstrapNamespace {
    fn default() -> Self {
        Self::new()
    }
}

impl BootstrapNamespace {
    pub fn new() -> Self {
        Self {
            ports: Mutex::new(HashMap::new()),
            services: Mutex::new(HashMap::new()),
        }
    }

    pub fn register_service(&self, service: Arc<dyn SystemService>) {
        let name = ServiceName::from(service.name());
        self.services
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(name, service);
    }

    pub fn register_service_alias(&self, alias: &str, service: Arc<dyn SystemService>) {
        self.services
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(ServiceName::from(alias), service);
    }

    pub fn bootstrap_register(&self, name: ServiceName, port: u32) {
        self.ports
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(name, port);
    }

    pub fn bootstrap_look_up(&self, name: &ServiceName) -> Option<u32> {
        self.ports
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(name)
            .copied()
    }

    pub fn get_service(&self, name: &ServiceName) -> Option<Arc<dyn SystemService>> {
        self.services
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(name)
            .cloned()
    }

    pub fn get_service_by_name(&self, name_str: &str) -> Option<Arc<dyn SystemService>> {
        let name = ServiceName::from(name_str);
        self.services
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&name)
            .cloned()
    }

    pub fn all_services(&self) -> Vec<Arc<dyn SystemService>> {
        self.services
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect()
    }

    pub fn is_registered(&self, name_str: &str) -> bool {
        let name = ServiceName::from(name_str);
        self.services
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(&name)
            || self
                .ports
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(&name)
    }
}
