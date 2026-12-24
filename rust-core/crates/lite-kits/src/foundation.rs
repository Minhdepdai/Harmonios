//! Direct Rust bridge for Apple `Foundation` (`NSUserDefaults`, `NSFileManager`)
//! backed by [`lite_services::CfprefsdService`] and [`lite_services::SandboxPaths`].

use lite_services::{CfprefsdService, PrefValue, SandboxPaths};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Apple `NSSearchPathDirectory` subset mapped directly to [`SandboxPaths`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchPathDirectory {
    Home,
    Temporary,
    Documents,
    Library,
    Preferences,
    Caches,
    ApplicationSupport,
}

/// Direct Rust-to-HMOS `Foundation` bridge replacing ObjC/XPC `cfprefsd` and
/// `NSFileManager` daemon hops.
#[derive(Clone)]
pub struct FoundationBridge {
    sandbox: SandboxPaths,
    prefs: Arc<CfprefsdService>,
}

impl FoundationBridge {
    /// Creates a new `FoundationBridge` for `sandbox` and ensures sandbox directories exist.
    pub fn new(sandbox: SandboxPaths) -> io::Result<Self> {
        sandbox.ensure_dirs()?;
        let prefs = Arc::new(CfprefsdService::new(sandbox.clone()));
        Ok(Self { sandbox, prefs })
    }

    /// Creates a `FoundationBridge` sharing an existing [`CfprefsdService`] instance.
    pub fn with_shared_prefs(sandbox: SandboxPaths, prefs: Arc<CfprefsdService>) -> Self {
        Self { sandbox, prefs }
    }

    /// Returns the underlying [`SandboxPaths`].
    pub fn sandbox(&self) -> &SandboxPaths {
        &self.sandbox
    }

    /// Returns the default `NSUserDefaults` domain (`bundle_id`).
    pub fn standard_domain(&self) -> &str {
        &self.sandbox.bundle_id
    }

    // --- NSFileManager direct mappings ---

    /// Equivalent to `NSHomeDirectory()`.
    pub fn home_directory(&self) -> &Path {
        &self.sandbox.root
    }

    /// Equivalent to `NSTemporaryDirectory()`.
    pub fn temporary_directory(&self) -> &Path {
        &self.sandbox.tmp
    }

    /// Equivalent to `NSFileManager.urls(for:in:)` for the sandboxed app domain.
    pub fn path_for_directory(&self, dir: SearchPathDirectory) -> PathBuf {
        match dir {
            SearchPathDirectory::Home => self.sandbox.root.clone(),
            SearchPathDirectory::Temporary => self.sandbox.tmp.clone(),
            SearchPathDirectory::Documents => self.sandbox.documents.clone(),
            SearchPathDirectory::Library => self.sandbox.library.clone(),
            SearchPathDirectory::Preferences => self.sandbox.preferences.clone(),
            SearchPathDirectory::Caches => self.sandbox.caches.clone(),
            SearchPathDirectory::ApplicationSupport => self.sandbox.application_support.clone(),
        }
    }

    // --- NSUserDefaults direct mappings ---

    /// Sets `key = value` in the standard `NSUserDefaults` domain (`bundle_id`).
    pub fn set_default(&self, key: impl Into<String>, value: impl Into<PrefValue>) -> io::Result<()> {
        self.set_object(self.standard_domain(), key, value.into())
    }

    /// Sets `key = value` in a specific `NSUserDefaults` suite/domain.
    pub fn set_object(
        &self,
        domain: &str,
        key: impl Into<String>,
        value: PrefValue,
    ) -> io::Result<()> {
        self.prefs.set(domain, key, value)
    }

    /// Reads an arbitrary [`PrefValue`] from the standard `NSUserDefaults` domain.
    pub fn default_object(&self, key: &str) -> Option<PrefValue> {
        self.object_for_key(self.standard_domain(), key)
    }

    /// Reads an arbitrary [`PrefValue`] from `domain`.
    pub fn object_for_key(&self, domain: &str, key: &str) -> Option<PrefValue> {
        self.prefs.get(domain, key)
    }

    /// Equivalent to `NSUserDefaults.bool(forKey:)` on the standard domain.
    pub fn bool_for_key(&self, key: &str) -> bool {
        match self.default_object(key) {
            Some(PrefValue::Bool(b)) => b,
            Some(PrefValue::Int(i)) => i != 0,
            Some(PrefValue::String(s)) => matches!(s.as_str(), "true" | "YES" | "1"),
            _ => false,
        }
    }

    /// Equivalent to `NSUserDefaults.integer(forKey:)` on the standard domain.
    pub fn integer_for_key(&self, key: &str) -> i64 {
        match self.default_object(key) {
            Some(PrefValue::Int(i)) => i,
            Some(PrefValue::Float(f)) => f as i64,
            Some(PrefValue::Bool(b)) => i64::from(b),
            Some(PrefValue::String(s)) => s.trim().parse::<i64>().unwrap_or(0),
            _ => 0,
        }
    }

    /// Equivalent to `NSUserDefaults.string(forKey:)` on the standard domain.
    pub fn string_for_key(&self, key: &str) -> Option<String> {
        match self.default_object(key) {
            Some(PrefValue::String(s)) => Some(s),
            Some(PrefValue::Int(i)) => Some(i.to_string()),
            Some(PrefValue::Bool(b)) => Some(b.to_string()),
            _ => None,
        }
    }

    /// Equivalent to `NSUserDefaults.removeObject(forKey:)` on `domain`.
    pub fn remove_object_for_key(&self, domain: &str, key: &str) -> io::Result<bool> {
        self.prefs.remove(domain, key)
    }

    /// Equivalent to `NSUserDefaults.synchronize()` on the standard domain.
    pub fn synchronize(&self) -> io::Result<()> {
        self.prefs.synchronize(self.standard_domain())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_sandbox(tag: &str) -> SandboxPaths {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "harmonios_kits_foundation_{tag}_{}_{}",
            std::process::id(),
            nanos
        ));
        SandboxPaths::new(base, "com.example.FoundationTest")
    }

    #[test]
    fn foundation_bridge_maps_file_manager_paths_and_user_defaults() {
        let sandbox = temp_sandbox("paths_prefs");
        let bridge = FoundationBridge::new(sandbox.clone()).unwrap();

        // NSFileManager path mappings
        assert_eq!(bridge.home_directory(), sandbox.root.as_path());
        assert_eq!(bridge.temporary_directory(), sandbox.tmp.as_path());
        assert_eq!(
            bridge.path_for_directory(SearchPathDirectory::Documents),
            sandbox.documents
        );
        assert_eq!(
            bridge.path_for_directory(SearchPathDirectory::Caches),
            sandbox.caches
        );
        assert_eq!(
            bridge.path_for_directory(SearchPathDirectory::Preferences),
            sandbox.preferences
        );
        assert!(sandbox.documents.is_dir());
        assert!(sandbox.caches.is_dir());
        assert!(sandbox.tmp.is_dir());

        // NSUserDefaults -> CfprefsdService roundtrip
        bridge.set_default("onboarding_done", true).unwrap();
        bridge.set_default("launch_count", 7_i64).unwrap();
        bridge.set_default("username", "kirin").unwrap();
        bridge.synchronize().unwrap();

        assert!(bridge.bool_for_key("onboarding_done"));
        assert_eq!(bridge.integer_for_key("launch_count"), 7);
        assert_eq!(bridge.string_for_key("username").as_deref(), Some("kirin"));

        // Re-open with a fresh FoundationBridge to verify disk persistence
        let reloaded = FoundationBridge::new(sandbox.clone()).unwrap();
        assert!(reloaded.bool_for_key("onboarding_done"));
        assert_eq!(reloaded.integer_for_key("launch_count"), 7);
        assert_eq!(reloaded.string_for_key("username").as_deref(), Some("kirin"));

        assert!(reloaded
            .remove_object_for_key(reloaded.standard_domain(), "username")
            .unwrap());
        assert_eq!(reloaded.string_for_key("username"), None);

        let _ = fs::remove_dir_all(sandbox.root.parent().unwrap().parent().unwrap());
    }
}
