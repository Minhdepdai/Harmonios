//! Direct `UrlSessionKit` network configuration for HarmonyOS without `nsurlsessiond`.

use std::fmt;
use std::path::PathBuf;

/// Default HarmonyOS system TLS root CA bundle path.
pub const DEFAULT_HMOS_CA_BUNDLE_PATH: &str = "/etc/ssl/certs/cacert.pem";

/// Default TCP/TLS connection timeout in milliseconds.
pub const DEFAULT_CONNECT_TIMEOUT_MS: u64 = 10_000;

/// Default per-request timeout in milliseconds (matches `NSURLSessionConfiguration.timeoutIntervalForRequest`).
pub const DEFAULT_REQUEST_TIMEOUT_MS: u64 = 60_000;

/// Default overall resource transfer timeout in milliseconds.
pub const DEFAULT_RESOURCE_TIMEOUT_MS: u64 = 300_000;

/// Default maximum concurrent HTTP connections per host.
pub const DEFAULT_MAX_CONNECTIONS_PER_HOST: u32 = 6;

/// Errors returned when validating a [`NetworkConfig`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkConfigError {
    EmptyDnsResolvers,
    EmptyCaBundlePath,
    ZeroTimeout(&'static str),
    ZeroMaxConnections,
}

impl fmt::Display for NetworkConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyDnsResolvers => write!(f, "at least one DNS resolver is required"),
            Self::EmptyCaBundlePath => write!(f, "TLS root CA bundle path must not be empty"),
            Self::ZeroTimeout(field) => write!(f, "{field} must be greater than zero"),
            Self::ZeroMaxConnections => write!(f, "max_connections_per_host must be >= 1"),
        }
    }
}

impl std::error::Error for NetworkConfigError {}

/// Direct `UrlSessionKit` network configuration replacing `nsurlsessiond` daemon hops.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkConfig {
    /// Ordered list of DNS resolver IP addresses.
    pub dns_servers: Vec<String>,
    /// Path to the PEM-encoded TLS root CA bundle.
    pub tls_ca_bundle_path: PathBuf,
    /// Optional HTTP proxy URL (e.g. `http://127.0.0.1:8888`).
    pub http_proxy: Option<String>,
    /// Optional HTTPS proxy URL.
    pub https_proxy: Option<String>,
    /// TCP/TLS connect timeout in milliseconds.
    pub connect_timeout_ms: u64,
    /// Per-request idle timeout in milliseconds.
    pub request_timeout_ms: u64,
    /// Total resource transfer timeout in milliseconds.
    pub resource_timeout_ms: u64,
    /// Maximum concurrent connections per host.
    pub max_connections_per_host: u32,
    /// Whether cellular/metered interfaces are permitted.
    pub allow_cellular: bool,
}

impl NetworkConfig {
    /// Returns the default HarmonyOS `UrlSessionKit` configuration.
    pub fn hmos_default() -> Self {
        Self {
            dns_servers: vec![
                "223.5.5.5".into(),
                "114.114.114.114".into(),
                "8.8.8.8".into(),
            ],
            tls_ca_bundle_path: PathBuf::from(DEFAULT_HMOS_CA_BUNDLE_PATH),
            http_proxy: None,
            https_proxy: None,
            connect_timeout_ms: DEFAULT_CONNECT_TIMEOUT_MS,
            request_timeout_ms: DEFAULT_REQUEST_TIMEOUT_MS,
            resource_timeout_ms: DEFAULT_RESOURCE_TIMEOUT_MS,
            max_connections_per_host: DEFAULT_MAX_CONNECTIONS_PER_HOST,
            allow_cellular: true,
        }
    }

    /// Replaces the DNS resolver list.
    pub fn with_dns_servers(mut self, servers: Vec<String>) -> Self {
        self.dns_servers = servers;
        self
    }

    /// Overrides the TLS root CA bundle path.
    pub fn with_ca_bundle(mut self, path: impl Into<PathBuf>) -> Self {
        self.tls_ca_bundle_path = path.into();
        self
    }

    /// Sets both HTTP and HTTPS proxy URLs.
    pub fn with_proxy(mut self, proxy: Option<String>) -> Self {
        self.http_proxy = proxy.clone();
        self.https_proxy = proxy;
        self
    }

    /// Validates that DNS resolvers, CA bundle path, timeouts, and connection limits are usable.
    pub fn validate(&self) -> Result<(), NetworkConfigError> {
        if self.dns_servers.is_empty() || self.dns_servers.iter().all(|s| s.trim().is_empty()) {
            return Err(NetworkConfigError::EmptyDnsResolvers);
        }
        if self.tls_ca_bundle_path.as_os_str().is_empty() {
            return Err(NetworkConfigError::EmptyCaBundlePath);
        }
        if self.connect_timeout_ms == 0 {
            return Err(NetworkConfigError::ZeroTimeout("connect_timeout_ms"));
        }
        if self.request_timeout_ms == 0 {
            return Err(NetworkConfigError::ZeroTimeout("request_timeout_ms"));
        }
        if self.resource_timeout_ms == 0 {
            return Err(NetworkConfigError::ZeroTimeout("resource_timeout_ms"));
        }
        if self.max_connections_per_host == 0 {
            return Err(NetworkConfigError::ZeroMaxConnections);
        }
        Ok(())
    }
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self::hmos_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_config_hmos_defaults_and_validation() {
        let cfg = NetworkConfig::default();
        assert_eq!(cfg.dns_servers, vec!["223.5.5.5", "114.114.114.114", "8.8.8.8"]);
        assert_eq!(
            cfg.tls_ca_bundle_path,
            PathBuf::from("/etc/ssl/certs/cacert.pem")
        );
        assert_eq!(cfg.http_proxy, None);
        assert_eq!(cfg.https_proxy, None);
        assert_eq!(cfg.connect_timeout_ms, 10_000);
        assert_eq!(cfg.request_timeout_ms, 60_000);
        assert_eq!(cfg.resource_timeout_ms, 300_000);
        assert_eq!(cfg.max_connections_per_host, 6);
        assert!(cfg.allow_cellular);
        assert!(cfg.validate().is_ok());

        let with_proxy = cfg
            .clone()
            .with_proxy(Some("http://127.0.0.1:8888".into()))
            .with_ca_bundle("/data/local/tmp/custom_ca.pem");
        assert_eq!(
            with_proxy.http_proxy.as_deref(),
            Some("http://127.0.0.1:8888")
        );
        assert_eq!(
            with_proxy.https_proxy.as_deref(),
            Some("http://127.0.0.1:8888")
        );
        assert!(with_proxy.validate().is_ok());

        let bad_dns = cfg.clone().with_dns_servers(vec![]);
        assert_eq!(bad_dns.validate(), Err(NetworkConfigError::EmptyDnsResolvers));

        let mut bad_timeout = cfg;
        bad_timeout.request_timeout_ms = 0;
        assert_eq!(
            bad_timeout.validate(),
            Err(NetworkConfigError::ZeroTimeout("request_timeout_ms"))
        );
    }
}
