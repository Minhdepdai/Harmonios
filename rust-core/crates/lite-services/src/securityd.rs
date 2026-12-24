//! Pure-Rust persistent Keychain service (`com.apple.securityd` / `com.apple.SecurityServer`).
//!
//! Stores keychain items as atomic JSON in `Library/Keychain/keychain.json`
//! and answers SecItem CRUD operations immediately without hanging.

use crate::storage::{self, JsonValue};
use crate::SandboxPaths;
use lite_ipc::{SystemService, XpcCodec, XpcMessage, XpcValue};
use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::RwLock;

/// Apple Security framework `errSecSuccess` (`0`).
pub const ERR_SEC_SUCCESS: i32 = 0;

/// Apple Security framework `errSecDuplicateItem` (`-25299`).
pub const ERR_SEC_DUPLICATE_ITEM: i32 = -25299;

/// Apple Security framework `errSecItemNotFound` (`-25300`).
pub const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

/// A single Keychain item stored by [`SecuritydService`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeychainItem {
    /// Item class (e.g. `"genp"`, `"inet"`, `"cert"`, `"keys"`).
    pub class: String,
    /// Service name (`kSecAttrService`).
    pub service: String,
    /// Account name (`kSecAttrAccount`).
    pub account: String,
    /// Optional access group (`kSecAttrAccessGroup`).
    pub access_group: String,
    /// Raw secret payload (`kSecValueData`).
    pub data: Vec<u8>,
    /// Optional human-readable label (`kSecAttrLabel`).
    pub label: Option<String>,
}

impl KeychainItem {
    /// Creates a generic password (`"genp"`) keychain item.
    pub fn generic_password(
        service: impl Into<String>,
        account: impl Into<String>,
        data: impl Into<Vec<u8>>,
    ) -> Self {
        Self {
            class: "genp".into(),
            service: service.into(),
            account: account.into(),
            access_group: "default".into(),
            data: data.into(),
            label: None,
        }
    }

    fn key(&self) -> (String, String, String) {
        (
            self.class.clone(),
            self.service.clone(),
            self.account.clone(),
        )
    }

    fn to_json(&self) -> JsonValue {
        let mut map = BTreeMap::new();
        map.insert("class".into(), JsonValue::String(self.class.clone()));
        map.insert("service".into(), JsonValue::String(self.service.clone()));
        map.insert("account".into(), JsonValue::String(self.account.clone()));
        map.insert(
            "access_group".into(),
            JsonValue::String(self.access_group.clone()),
        );
        map.insert(
            "data_hex".into(),
            JsonValue::String(storage::hex_encode(&self.data)),
        );
        if let Some(label) = &self.label {
            map.insert("label".into(), JsonValue::String(label.clone()));
        }
        JsonValue::Object(map)
    }

    fn from_json(v: &JsonValue) -> Option<Self> {
        let obj = v.as_object()?;
        let class = obj.get("class")?.as_str()?.to_string();
        let service = obj.get("service")?.as_str()?.to_string();
        let account = obj.get("account")?.as_str()?.to_string();
        let access_group = obj
            .get("access_group")
            .and_then(JsonValue::as_str)
            .unwrap_or("default")
            .to_string();
        let data_hex = obj.get("data_hex")?.as_str()?;
        let data = storage::hex_decode(data_hex).ok()?;
        let label = obj.get("label").and_then(JsonValue::as_str).map(String::from);
        Some(Self {
            class,
            service,
            account,
            access_group,
            data,
            label,
        })
    }
}

/// Errors returned by [`SecuritydService`] CRUD operations.
#[derive(Debug)]
pub enum KeychainError {
    DuplicateItem,
    NotFound,
    Io(io::Error),
}

impl fmt::Display for KeychainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeychainError::DuplicateItem => write!(f, "keychain item already exists"),
            KeychainError::NotFound => write!(f, "keychain item not found"),
            KeychainError::Io(e) => write!(f, "keychain I/O error: {e}"),
        }
    }
}

impl std::error::Error for KeychainError {}

impl From<io::Error> for KeychainError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

type ItemKey = (String, String, String);

/// Pure-Rust persistent Keychain daemon handling `com.apple.securityd` and
/// `com.apple.SecurityServer` without hanging.
pub struct SecuritydService {
    store_path: PathBuf,
    items: RwLock<BTreeMap<ItemKey, KeychainItem>>,
}

impl SecuritydService {
    /// Creates a new `SecuritydService` backed by `Library/Keychain/keychain.json`.
    pub fn new(sandbox: SandboxPaths) -> Self {
        let store_path = sandbox.keychain.join("keychain.json");
        let loaded = Self::load_from_disk(&store_path);
        Self {
            store_path,
            items: RwLock::new(loaded),
        }
    }

    /// Returns the path to `Library/Keychain/keychain.json`.
    pub fn store_path(&self) -> &PathBuf {
        &self.store_path
    }

    /// Adds a new item (`SecItemAdd`). Fails with [`KeychainError::DuplicateItem`] if already present.
    pub fn add(&self, item: KeychainItem) -> Result<(), KeychainError> {
        let snapshot = {
            let mut items = self.items.write().expect("securityd lock poisoned");
            let key = item.key();
            if items.contains_key(&key) {
                return Err(KeychainError::DuplicateItem);
            }
            items.insert(key, item);
            items.values().cloned().collect::<Vec<_>>()
        };
        self.persist(&snapshot)?;
        Ok(())
    }

    /// Retrieves a matching item (`SecItemCopyMatching`).
    pub fn get(&self, class: &str, service: &str, account: &str) -> Option<KeychainItem> {
        let items = self.items.read().expect("securityd lock poisoned");
        items
            .get(&(class.to_string(), service.to_string(), account.to_string()))
            .cloned()
    }

    /// Updates an existing item's secret payload and optional label (`SecItemUpdate`).
    pub fn update(
        &self,
        class: &str,
        service: &str,
        account: &str,
        new_data: Vec<u8>,
        new_label: Option<String>,
    ) -> Result<(), KeychainError> {
        let snapshot = {
            let mut items = self.items.write().expect("securityd lock poisoned");
            let key = (class.to_string(), service.to_string(), account.to_string());
            let entry = items.get_mut(&key).ok_or(KeychainError::NotFound)?;
            entry.data = new_data;
            if new_label.is_some() {
                entry.label = new_label;
            }
            items.values().cloned().collect::<Vec<_>>()
        };
        self.persist(&snapshot)?;
        Ok(())
    }

    /// Deletes a matching item (`SecItemDelete`). Returns `Ok(true)` if removed.
    pub fn delete(&self, class: &str, service: &str, account: &str) -> Result<bool, KeychainError> {
        let maybe_snapshot = {
            let mut items = self.items.write().expect("securityd lock poisoned");
            let key = (class.to_string(), service.to_string(), account.to_string());
            if items.remove(&key).is_some() {
                Some(items.values().cloned().collect::<Vec<_>>())
            } else {
                None
            }
        };
        if let Some(snapshot) = maybe_snapshot {
            self.persist(&snapshot)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Lists all items optionally filtered by `class` and/or `service`.
    pub fn list(&self, class: Option<&str>, service: Option<&str>) -> Vec<KeychainItem> {
        let items = self.items.read().expect("securityd lock poisoned");
        items
            .values()
            .filter(|item| {
                class.is_none_or(|c| item.class == c) && service.is_none_or(|s| item.service == s)
            })
            .cloned()
            .collect()
    }

    fn load_from_disk(path: &PathBuf) -> BTreeMap<ItemKey, KeychainItem> {
        let mut map = BTreeMap::new();
        let Ok(raw) = fs::read_to_string(path) else {
            return map;
        };
        let Ok(JsonValue::Array(entries)) = storage::parse_json(&raw) else {
            return map;
        };
        for entry in &entries {
            if let Some(item) = KeychainItem::from_json(entry) {
                map.insert(item.key(), item);
            }
        }
        map
    }

    fn persist(&self, items: &[KeychainItem]) -> io::Result<()> {
        let arr = JsonValue::Array(items.iter().map(KeychainItem::to_json).collect());
        let encoded = storage::to_json_pretty(&arr);
        storage::write_atomic(&self.store_path, encoded.as_bytes())
    }
}

impl SystemService for SecuritydService {
    fn name(&self) -> &str {
        "com.apple.securityd"
    }

    fn aliases(&self) -> &[&str] {
        &[
            "com.apple.SecurityServer",
            "com.apple.securityd.xpc",
            "com.apple.secd",
        ]
    }

    fn handle_xpc(&self, msg: &XpcMessage) -> Option<XpcMessage> {
        let op = msg.get_str("op").unwrap_or("copy_matching");
        let class = msg.get_str("class").unwrap_or("genp");
        let service = msg.get_str("service").unwrap_or("");
        let account = msg.get_str("account").unwrap_or("");

        match op {
            "add" => {
                let data = msg
                    .get_bytes("data")
                    .map(|b| b.to_vec())
                    .or_else(|| msg.get_str("data").map(|s| s.as_bytes().to_vec()))
                    .unwrap_or_default();
                let item = KeychainItem {
                    class: class.to_string(),
                    service: service.to_string(),
                    account: account.to_string(),
                    access_group: msg.get_str("access_group").unwrap_or("default").to_string(),
                    data,
                    label: msg.get_str("label").map(String::from),
                };
                match self.add(item) {
                    Ok(()) => Some(
                        XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                            .with_field("status", ERR_SEC_SUCCESS),
                    ),
                    Err(KeychainError::DuplicateItem) => Some(
                        XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                            .with_field("ok", false)
                            .with_field("status", ERR_SEC_DUPLICATE_ITEM),
                    ),
                    Err(KeychainError::NotFound) | Err(KeychainError::Io(_)) => Some(
                        XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                            .with_field("ok", false)
                            .with_field("status", ERR_SEC_ITEM_NOT_FOUND),
                    ),
                }
            }
            "update" => {
                let data = msg
                    .get_bytes("data")
                    .map(|b| b.to_vec())
                    .or_else(|| msg.get_str("data").map(|s| s.as_bytes().to_vec()))
                    .unwrap_or_default();
                let label = msg.get_str("label").map(String::from);
                match self.update(class, service, account, data, label) {
                    Ok(()) => Some(
                        XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                            .with_field("status", ERR_SEC_SUCCESS),
                    ),
                    Err(_) => Some(
                        XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                            .with_field("ok", false)
                            .with_field("status", ERR_SEC_ITEM_NOT_FOUND),
                    ),
                }
            }
            "delete" => match self.delete(class, service, account) {
                Ok(true) => Some(
                    XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                        .with_field("status", ERR_SEC_SUCCESS)
                        .with_field("deleted", true),
                ),
                _ => Some(
                    XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                        .with_field("ok", false)
                        .with_field("status", ERR_SEC_ITEM_NOT_FOUND)
                        .with_field("deleted", false),
                ),
            },
            "copy_matching" | "get" => match self.get(class, service, account) {
                Some(item) => Some(
                    XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                        .with_field("status", ERR_SEC_SUCCESS)
                        .with_field("data", XpcValue::Data(item.data))
                        .with_field("account", item.account)
                        .with_field("service", item.service),
                ),
                None => Some(
                    XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                        .with_field("ok", false)
                        .with_field("status", ERR_SEC_ITEM_NOT_FOUND),
                ),
            },
            _ => {
                // Non-hanging default for trust evaluation / auxiliary securityd pings.
                Some(
                    XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                        .with_field("status", ERR_SEC_SUCCESS),
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::temp_sandbox;

    #[test]
    fn keychain_crud_and_persistence() {
        let sandbox = temp_sandbox("securityd_crud");
        sandbox.ensure_dirs().unwrap();

        {
            let svc = SecuritydService::new(sandbox.clone());
            let item = KeychainItem::generic_password("com.example.auth", "alice", b"secret-123".to_vec());
            svc.add(item.clone()).unwrap();
            assert!(matches!(svc.add(item), Err(KeychainError::DuplicateItem)));
            assert!(svc.store_path().is_file());

            svc.update(
                "genp",
                "com.example.auth",
                "alice",
                b"secret-456".to_vec(),
                Some("Auth Token".into()),
            )
            .unwrap();
        }

        // Reload from Library/Keychain/keychain.json
        let reloaded = SecuritydService::new(sandbox.clone());
        let fetched = reloaded.get("genp", "com.example.auth", "alice").unwrap();
        assert_eq!(fetched.data, b"secret-456");
        assert_eq!(fetched.label.as_deref(), Some("Auth Token"));
        assert_eq!(reloaded.list(Some("genp"), None).len(), 1);

        // XPC copy_matching & delete
        let get_req = XpcMessage::new(20)
            .with_field("op", "copy_matching")
            .with_field("class", "genp")
            .with_field("service", "com.example.auth")
            .with_field("account", "alice");
        let get_reply = reloaded.handle_xpc(&get_req).unwrap();
        assert_eq!(get_reply.get_i64("status"), Some(i64::from(ERR_SEC_SUCCESS)));
        assert_eq!(get_reply.get_bytes("data"), Some(b"secret-456".as_slice()));

        let del_req = XpcMessage::new(21)
            .with_field("op", "delete")
            .with_field("class", "genp")
            .with_field("service", "com.example.auth")
            .with_field("account", "alice");
        let del_reply = reloaded.handle_xpc(&del_req).unwrap();
        assert_eq!(del_reply.get_bool("deleted"), Some(true));
        assert_eq!(reloaded.get("genp", "com.example.auth", "alice"), None);

        let _ = fs::remove_dir_all(sandbox.root.parent().unwrap().parent().unwrap());
    }
}
