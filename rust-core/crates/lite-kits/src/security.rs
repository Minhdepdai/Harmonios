//! Direct Rust bridge for Apple `Security.framework` Keychain APIs
//! (`SecItemAdd`, `SecItemCopyMatching`, `SecItemUpdate`, `SecItemDelete`)
//! backed by [`lite_services::SecuritydService`].

use lite_services::{
    KeychainError, KeychainItem, SandboxPaths, SecuritydService, ERR_SEC_DUPLICATE_ITEM,
    ERR_SEC_ITEM_NOT_FOUND, ERR_SEC_SUCCESS,
};
use std::sync::Arc;

/// Direct Rust-to-HMOS `Security` bridge replacing XPC `securityd` daemon hops.
#[derive(Clone)]
pub struct SecurityBridge {
    service: Arc<SecuritydService>,
}

impl SecurityBridge {
    /// Creates a new `SecurityBridge` backed by `sandbox.keychain/keychain.json`.
    pub fn new(sandbox: SandboxPaths) -> Self {
        Self {
            service: Arc::new(SecuritydService::new(sandbox)),
        }
    }

    /// Creates a `SecurityBridge` sharing an existing [`SecuritydService`].
    pub fn with_shared_service(service: Arc<SecuritydService>) -> Self {
        Self { service }
    }

    /// Equivalent to `SecItemAdd`.
    pub fn sec_item_add(&self, item: KeychainItem) -> Result<(), KeychainError> {
        self.service.add(item)
    }

    /// Equivalent to `SecItemCopyMatching` for a single item.
    pub fn sec_item_copy_matching(
        &self,
        class: &str,
        service: &str,
        account: &str,
    ) -> Result<KeychainItem, KeychainError> {
        self.service
            .get(class, service, account)
            .ok_or(KeychainError::NotFound)
    }

    /// Equivalent to `SecItemUpdate`.
    pub fn sec_item_update(
        &self,
        class: &str,
        service: &str,
        account: &str,
        new_data: Vec<u8>,
        new_label: Option<String>,
    ) -> Result<(), KeychainError> {
        self.service
            .update(class, service, account, new_data, new_label)
    }

    /// Equivalent to `SecItemDelete`. Returns `Err(KeychainError::NotFound)` if
    /// no matching item existed.
    pub fn sec_item_delete(
        &self,
        class: &str,
        service: &str,
        account: &str,
    ) -> Result<(), KeychainError> {
        if self.service.delete(class, service, account)? {
            Ok(())
        } else {
            Err(KeychainError::NotFound)
        }
    }

    /// Maps a [`KeychainError`] result to Apple `OSStatus` (`ERR_SEC_*`).
    pub fn to_os_status(result: Result<(), KeychainError>) -> i32 {
        match result {
            Ok(()) => ERR_SEC_SUCCESS,
            Err(KeychainError::DuplicateItem) => ERR_SEC_DUPLICATE_ITEM,
            Err(KeychainError::NotFound) => ERR_SEC_ITEM_NOT_FOUND,
            Err(KeychainError::Io(_)) => -25291, // errSecNotAvailable
        }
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
            "harmonios_kits_security_{tag}_{}_{}",
            std::process::id(),
            nanos
        ));
        SandboxPaths::new(base, "com.example.SecurityTest")
    }

    #[test]
    fn security_bridge_sec_item_crud_and_os_status() {
        let sandbox = temp_sandbox("crud");
        let bridge = SecurityBridge::new(sandbox.clone());

        let item = KeychainItem::generic_password("auth.api", "alice", b"secret-token-1".to_vec());
        assert_eq!(
            SecurityBridge::to_os_status(bridge.sec_item_add(item.clone())),
            ERR_SEC_SUCCESS
        );
        // Duplicate add -> errSecDuplicateItem
        assert_eq!(
            SecurityBridge::to_os_status(bridge.sec_item_add(item)),
            ERR_SEC_DUPLICATE_ITEM
        );

        // CopyMatching
        let fetched = bridge
            .sec_item_copy_matching("genp", "auth.api", "alice")
            .unwrap();
        assert_eq!(fetched.data, b"secret-token-1");

        // Update
        bridge
            .sec_item_update(
                "genp",
                "auth.api",
                "alice",
                b"secret-token-2".to_vec(),
                Some("rotated".into()),
            )
            .unwrap();
        let updated = bridge
            .sec_item_copy_matching("genp", "auth.api", "alice")
            .unwrap();
        assert_eq!(updated.data, b"secret-token-2");
        assert_eq!(updated.label.as_deref(), Some("rotated"));

        // Delete
        assert_eq!(
            SecurityBridge::to_os_status(bridge.sec_item_delete("genp", "auth.api", "alice")),
            ERR_SEC_SUCCESS
        );
        assert_eq!(
            SecurityBridge::to_os_status(bridge.sec_item_delete("genp", "auth.api", "alice")),
            ERR_SEC_ITEM_NOT_FOUND
        );
        assert!(matches!(
            bridge.sec_item_copy_matching("genp", "auth.api", "alice"),
            Err(KeychainError::NotFound)
        ));

        let _ = fs::remove_dir_all(sandbox.root.parent().unwrap().parent().unwrap());
    }
}
