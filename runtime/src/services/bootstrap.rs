use super::launchservices_daemon::LaunchServicesDaemonService;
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
    prefix_services: Mutex<Vec<(&'static str, Arc<dyn SystemService>)>>,
    launchservices: Mutex<Option<Arc<LaunchServicesDaemonService>>>,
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
            prefix_services: Mutex::new(Vec::new()),
            launchservices: Mutex::new(None),
        }
    }

    pub fn set_launchservices(&self, lsd: Arc<LaunchServicesDaemonService>) {
        *self
            .launchservices
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(lsd);
    }

    pub fn launchservices(&self) -> Option<Arc<LaunchServicesDaemonService>> {
        self.launchservices
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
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

    pub fn register_prefix_service(&self, prefix: &'static str, service: Arc<dyn SystemService>) {
        self.prefix_services
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((prefix, service));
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
        if let Some(service) = self
            .services
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&name)
            .cloned()
        {
            return Some(service);
        }
        self.prefix_services
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|(prefix, _)| name_str.starts_with(prefix))
            .map(|(_, service)| service.clone())
    }

    pub fn lookup_or_create_port(
        &self,
        name_str: &str,
        process: &crate::darwin::Process,
    ) -> Option<u32> {
        let name = ServiceName::from(name_str);
        if let Some(existing) = self.bootstrap_look_up(&name) {
            if existing != 0 && process.ports.has_receive(existing) {
                return Some(existing);
            }
        }
        let service = self.get_service_by_name(name_str)?;
        let port = if let Some(port) = service.bootstrap_port(process) {
            port
        } else {
            process.ports.construct(0x10).ok()?
        };
        let mut ports = self.ports.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&existing) = ports.get(&name) {
            if existing != 0 && process.ports.has_receive(existing) {
                return Some(existing);
            }
        }
        ports.insert(name, port);
        Some(port)
    }

    pub fn has_port(&self, port: u32) -> bool {
        if port == 0 {
            return false;
        }
        self.ports
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .any(|&p| p == port)
    }

    pub fn service_name_for_port(&self, port: u32) -> Option<String> {
        if port == 0 {
            return None;
        }
        self.ports
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find_map(|(name, &p)| (p == port).then(|| name.0.clone()))
    }

    pub fn service_for_port(&self, port: u32) -> Option<Arc<dyn SystemService>> {
        let name = self.service_name_for_port(port)?;
        self.get_service_by_name(&name)
    }

    pub fn all_services(&self) -> Vec<Arc<dyn SystemService>> {
        let mut list: Vec<Arc<dyn SystemService>> = self
            .services
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        for (_, svc) in self
            .prefix_services
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
        {
            list.push(svc.clone());
        }
        list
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
            || self
                .prefix_services
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .any(|(prefix, _)| name_str.starts_with(prefix))
    }
}
