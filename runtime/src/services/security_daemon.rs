//! Native Rust replacement for iOS Keychain & Security XPC daemons:
//! `com.apple.securityd`, `com.apple.SecurityServer`,
//! `com.apple.securityd.general`, and `com.apple.secd`.
//!
//! Provides an in-memory `NativeKeychainStore` with optional JSON persistence
//! under `<root>/Library/Keychains/harmonios_keychain.json`, plus `SecRandomCopyBytes`
//! and `SecTrustEvaluate` XPC handlers.

use super::system_service::{SystemService, XpcMessage};
use crate::darwin::Process;
use crate::xpc::{
    Value, XpcArrayValueBuilder, XpcDecoder, XpcDictValueBuilder, XpcReplyBuilder,
    XPC_TYPE_BOOL, XPC_TYPE_DATA, XPC_TYPE_DICTIONARY, XPC_TYPE_INT64, XPC_TYPE_STRING,
    XPC_TYPE_UINT64,
};
use serde::{Deserialize, Serialize};
use std::collections::hash_map::RandomState;
use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

pub const SECURITY_SERVICE_NAMES: [&str; 4] = [
    "com.apple.securityd",
    "com.apple.SecurityServer",
    "com.apple.securityd.general",
    "com.apple.secd",
];

pub const ERR_SEC_SUCCESS: i64 = 0;
pub const ERR_SEC_PARAM: i64 = -50;
pub const ERR_SEC_DUPLICATE_ITEM: i64 = -25299;
pub const ERR_SEC_ITEM_NOT_FOUND: i64 = -25300;

const KEYCHAIN_REL_PATH: &str = "Library/Keychains/harmonios_keychain.json";
const LEGACY_KEYCHAIN_REL_PATH: &str = "var/Keychains/harmonios_keychain.json";
const MAX_RANDOM_BYTES: usize = 4096;
const MAX_XPC_ATTRS: u32 = 64;

fn normalize_sec_class(raw: &str) -> String {
    match raw {
        "genp" | "kSecClassGenericPassword" => "genp".to_string(),
        "inet" | "kSecClassInternetPassword" => "inet".to_string(),
        "cert" | "kSecClassCertificate" => "cert".to_string(),
        "keys" | "kSecClassKey" => "keys".to_string(),
        other => other.to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MatchLimit {
    One,
    All,
    Count(usize),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct KeychainKey {
    pub class: String,
    pub service: String,
    pub account: String,
    pub access_group: String,
}

impl KeychainKey {
    pub fn new(
        class: impl Into<String>,
        service: impl Into<String>,
        account: impl Into<String>,
        access_group: impl Into<String>,
    ) -> Self {
        Self {
            class: class.into(),
            service: service.into(),
            account: account.into(),
            access_group: access_group.into(),
        }
    }

    fn matches_query(&self, query: &KeychainQuery) -> bool {
        if let Some(ref c) = query.class {
            if !c.is_empty() && self.class != *c {
                return false;
            }
        }
        if let Some(ref s) = query.service {
            if !s.is_empty() && self.service != *s {
                return false;
            }
        }
        if let Some(ref a) = query.account {
            if !a.is_empty() && self.account != *a {
                return false;
            }
        }
        if let Some(ref g) = query.access_group {
            if !g.is_empty() && self.access_group != *g {
                return false;
            }
        }
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeychainAttrValue {
    String(String),
    Data(Vec<u8>),
    Int64(i64),
    Bool(bool),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeychainItem {
    pub data: Vec<u8>,
    pub persistent_ref: Vec<u8>,
    pub attributes: HashMap<String, KeychainAttrValue>,
}

#[derive(Debug, Clone, Default)]
pub struct KeychainQuery {
    pub class: Option<String>,
    pub service: Option<String>,
    pub account: Option<String>,
    pub access_group: Option<String>,
}

impl KeychainQuery {
    fn to_exact_key(&self) -> KeychainKey {
        KeychainKey {
            class: self
                .class
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "genp".to_string()),
            service: self.service.clone().unwrap_or_default(),
            account: self.account.clone().unwrap_or_default(),
            access_group: self.access_group.clone().unwrap_or_default(),
        }
    }

    fn has_any_filter(&self) -> bool {
        self.class.as_deref().is_some_and(|s| !s.is_empty())
            || self.service.as_deref().is_some_and(|s| !s.is_empty())
            || self.account.as_deref().is_some_and(|s| !s.is_empty())
            || self.access_group.as_deref().is_some_and(|s| !s.is_empty())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedKeychainEntry {
    key: KeychainKey,
    item: KeychainItem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SecurityOp {
    Add,
    CopyMatching,
    Update,
    Delete,
    RandomBytes,
    TrustEvaluate,
}

impl SecurityOp {
    fn from_root(root: Value<'_>) -> Option<Self> {
        if let Some(op_val) = XpcDecoder::dictionary_get(root, b"op") {
            if let Some(op_str) = XpcDecoder::string(op_val) {
                return match op_str {
                    "add" | "sec_item_add" | "SecItemAdd" => Some(Self::Add),
                    "copy_matching" | "sec_item_copy_matching" | "SecItemCopyMatching" => {
                        Some(Self::CopyMatching)
                    }
                    "update" | "sec_item_update" | "SecItemUpdate" => Some(Self::Update),
                    "delete" | "sec_item_delete" | "SecItemDelete" => Some(Self::Delete),
                    "random_bytes" | "sec_random_copy_bytes" | "SecRandomCopyBytes" => {
                        Some(Self::RandomBytes)
                    }
                    "trust_evaluate" | "sec_trust_evaluate" | "SecTrustEvaluate" => {
                        Some(Self::TrustEvaluate)
                    }
                    _ => None,
                };
            }
        }
        if let Some(op_num) = XpcDecoder::dictionary_get(root, b"operation").and_then(XpcDecoder::integer)
        {
            return match op_num {
                1 => Some(Self::Add),
                2 => Some(Self::CopyMatching),
                3 => Some(Self::Update),
                4 => Some(Self::Delete),
                5 => Some(Self::RandomBytes),
                6 => Some(Self::TrustEvaluate),
                _ => None,
            };
        }
        None
    }
}

#[derive(Debug, Default)]
struct KeychainState {
    items: HashMap<KeychainKey, KeychainItem>,
    loaded_path: Option<PathBuf>,
}

#[derive(Debug, Default)]
pub struct NativeKeychainStore {
    root_override: Option<PathBuf>,
    state: Mutex<KeychainState>,
    next_ref_id: AtomicU64,
    rng_state: AtomicU64,
}

impl NativeKeychainStore {
    pub fn new() -> Self {
        let store = Self {
            root_override: None,
            state: Mutex::new(KeychainState::default()),
            next_ref_id: AtomicU64::new(1),
            rng_state: AtomicU64::new(Self::initial_seed()),
        };
        store.load_from_disk();
        store
    }

    pub fn with_root(root: PathBuf) -> Self {
        let store = Self {
            root_override: Some(root),
            state: Mutex::new(KeychainState::default()),
            next_ref_id: AtomicU64::new(1),
            rng_state: AtomicU64::new(Self::initial_seed()),
        };
        store.load_from_disk();
        store
    }

    fn initial_seed() -> u64 {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9e37_79b9_7f4a_7c15);
        let rs = RandomState::new().build_hasher().finish();
        nanos ^ rs ^ 0xa076_1d64_78bd_642f
    }

    fn ios_root(&self) -> Option<PathBuf> {
        if let Some(ref r) = self.root_override {
            return Some(r.clone());
        }
        let s = crate::darwin::vpm_proc::ios_root();
        let trimmed = s.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(PathBuf::from(trimmed))
        }
    }

    fn persistence_path(&self) -> Option<PathBuf> {
        Some(self.ios_root()?.join(KEYCHAIN_REL_PATH))
    }

    fn legacy_persistence_path(&self) -> Option<PathBuf> {
        Some(self.ios_root()?.join(LEGACY_KEYCHAIN_REL_PATH))
    }

    fn ensure_loaded_locked(&self, guard: &mut KeychainState) {
        let Some(path) = self.persistence_path() else {
            return;
        };
        if guard.loaded_path.as_ref() == Some(&path) {
            return;
        }
        let prev_loaded = guard.loaded_path.replace(path.clone());
        if prev_loaded.is_some() {
            guard.items.clear();
        }
        let bytes = std::fs::read(&path).ok().or_else(|| {
            self.legacy_persistence_path()
                .and_then(|legacy| std::fs::read(&legacy).ok())
        });
        let Some(bytes) = bytes else {
            return;
        };
        let Ok(entries) = serde_json::from_slice::<Vec<PersistedKeychainEntry>>(&bytes) else {
            return;
        };
        let mut max_id = 0u64;
        for entry in entries {
            if entry.item.persistent_ref.len() >= 16 {
                if let Ok(raw) = entry.item.persistent_ref[8..16].try_into() {
                    max_id = max_id.max(u64::from_le_bytes(raw));
                }
            }
            guard.items.entry(entry.key).or_insert(entry.item);
        }
        if max_id > 0 {
            self.next_ref_id.fetch_max(max_id + 1, Ordering::AcqRel);
        }
    }

    fn load_from_disk(&self) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.ensure_loaded_locked(&mut guard);
    }

    fn save_to_disk_locked(&self, guard: &KeychainState) {
        let Some(path) = self.persistence_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let entries: Vec<PersistedKeychainEntry> = guard
            .items
            .iter()
            .map(|(k, v)| PersistedKeychainEntry {
                key: k.clone(),
                item: v.clone(),
            })
            .collect();
        if let Ok(json) = serde_json::to_vec_pretty(&entries) {
            let tmp_path = path.with_extension("json.tmp");
            if std::fs::write(&tmp_path, &json).is_ok() {
                if std::fs::rename(&tmp_path, &path).is_err() {
                    let _ = std::fs::write(&path, &json);
                    let _ = std::fs::remove_file(&tmp_path);
                }
            }
        }
    }

    fn next_persistent_ref(&self, key: &KeychainKey) -> Vec<u8> {
        let id = self.next_ref_id.fetch_add(1, Ordering::AcqRel);
        let mut out = Vec::with_capacity(16);
        out.extend_from_slice(b"HARMREF\0");
        out.extend_from_slice(&id.to_le_bytes());
        // Mix key hash into the tag bytes for uniqueness across restarts.
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in key
            .class
            .bytes()
            .chain(key.service.bytes())
            .chain(key.account.bytes())
            .chain(key.access_group.bytes())
        {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        out.extend_from_slice(&h.to_le_bytes());
        out
    }

    pub fn add_item(
        &self,
        mut key: KeychainKey,
        data: Vec<u8>,
        attributes: HashMap<String, KeychainAttrValue>,
    ) -> Result<Vec<u8>, i64> {
        key.class = normalize_sec_class(&key.class);
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.ensure_loaded_locked(&mut guard);
        if guard.items.contains_key(&key) {
            return Err(ERR_SEC_DUPLICATE_ITEM);
        }
        let persistent_ref = self.next_persistent_ref(&key);
        guard.items.insert(
            key,
            KeychainItem {
                data,
                persistent_ref: persistent_ref.clone(),
                attributes,
            },
        );
        self.save_to_disk_locked(&guard);
        Ok(persistent_ref)
    }

    pub fn copy_matching(&self, query: &KeychainQuery) -> Result<(KeychainKey, KeychainItem), i64> {
        if !query.has_any_filter() {
            return Err(ERR_SEC_PARAM);
        }
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.ensure_loaded_locked(&mut guard);
        let exact = query.to_exact_key();
        if let Some(item) = guard.items.get(&exact) {
            return Ok((exact, item.clone()));
        }
        guard
            .items
            .iter()
            .find(|(k, _)| k.matches_query(query))
            .map(|(k, v)| (k.clone(), v.clone()))
            .ok_or(ERR_SEC_ITEM_NOT_FOUND)
    }

    pub fn copy_matching_all(
        &self,
        query: &KeychainQuery,
        limit: Option<usize>,
    ) -> Result<Vec<(KeychainKey, KeychainItem)>, i64> {
        if !query.has_any_filter() {
            return Err(ERR_SEC_PARAM);
        }
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.ensure_loaded_locked(&mut guard);
        let mut matches: Vec<(KeychainKey, KeychainItem)> = guard
            .items
            .iter()
            .filter(|(k, _)| k.matches_query(query))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if matches.is_empty() {
            return Err(ERR_SEC_ITEM_NOT_FOUND);
        }
        matches.sort_by(|(a, _), (b, _)| {
            (&a.class, &a.service, &a.account, &a.access_group)
                .cmp(&(&b.class, &b.service, &b.account, &b.access_group))
        });
        if let Some(max_items) = limit {
            matches.truncate(max_items);
        }
        Ok(matches)
    }

    pub fn update_item(
        &self,
        query: &KeychainQuery,
        new_data: Option<Vec<u8>>,
        new_attrs: HashMap<String, KeychainAttrValue>,
    ) -> Result<(), i64> {
        if !query.has_any_filter() {
            return Err(ERR_SEC_PARAM);
        }
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.ensure_loaded_locked(&mut guard);
        let exact = query.to_exact_key();
        let target_key = if guard.items.contains_key(&exact) {
            Some(exact)
        } else {
            guard
                .items
                .keys()
                .find(|k| k.matches_query(query))
                .cloned()
        };
        let Some(key) = target_key else {
            return Err(ERR_SEC_ITEM_NOT_FOUND);
        };
        if let Some(item) = guard.items.get_mut(&key) {
            if let Some(d) = new_data {
                item.data = d;
            }
            for (k, v) in new_attrs {
                item.attributes.insert(k, v);
            }
        }
        self.save_to_disk_locked(&guard);
        Ok(())
    }

    pub fn delete_items(&self, query: &KeychainQuery) -> Result<usize, i64> {
        if !query.has_any_filter() {
            return Err(ERR_SEC_PARAM);
        }
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.ensure_loaded_locked(&mut guard);
        let before = guard.items.len();
        guard.items.retain(|k, _| !k.matches_query(query));
        let removed = before.saturating_sub(guard.items.len());
        if removed == 0 {
            return Err(ERR_SEC_ITEM_NOT_FOUND);
        }
        self.save_to_disk_locked(&guard);
        Ok(removed)
    }

    pub fn fill_random_bytes(&self, out: &mut [u8]) {
        // SplitMix64 stepped atomically so concurrent callers receive distinct output.
        for chunk in out.chunks_mut(8) {
            let s = self
                .rng_state
                .fetch_add(0x9e37_79b9_7f4a_7c15, Ordering::Relaxed)
                .wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = s;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^= z >> 31;
            let bytes = z.to_le_bytes();
            chunk.copy_from_slice(&bytes[..chunk.len()]);
        }
    }

    fn extract_str(root: Value<'_>, keys: &[&[u8]]) -> Option<String> {
        for key in keys {
            if let Some(val) = XpcDecoder::dictionary_get(root, key) {
                if let Some(s) = XpcDecoder::string(val) {
                    return Some(s.to_string());
                }
            }
        }
        None
    }

    fn extract_data(root: Value<'_>, keys: &[&[u8]]) -> Option<Vec<u8>> {
        for key in keys {
            if let Some(val) = XpcDecoder::dictionary_get(root, key) {
                if let Some(bytes) = XpcDecoder::data(val) {
                    return Some(bytes.to_vec());
                }
                if let Some(s) = XpcDecoder::string(val) {
                    return Some(s.as_bytes().to_vec());
                }
            }
        }
        None
    }

    fn extract_bool(root: Value<'_>, keys: &[&[u8]]) -> Option<bool> {
        for key in keys {
            if let Some(val) = XpcDecoder::dictionary_get(root, key) {
                if let Some(b) = XpcDecoder::bool_val(val) {
                    return Some(b);
                }
                if let Some(n) = XpcDecoder::integer(val) {
                    return Some(n != 0);
                }
            }
        }
        None
    }

    fn extract_match_limit(root: Value<'_>) -> MatchLimit {
        let source = XpcDecoder::dictionary_get(root, b"query")
            .filter(|v| v.kind == XPC_TYPE_DICTIONARY)
            .unwrap_or(root);
        for key in [b"m_Limit".as_slice(), b"kSecMatchLimit".as_slice(), b"match_limit".as_slice()] {
            if let Some(val) = XpcDecoder::dictionary_get(source, key)
                .or_else(|| XpcDecoder::dictionary_get(root, key))
            {
                if let Some(s) = XpcDecoder::string(val) {
                    return match s {
                        "m_LimitAll" | "kSecMatchLimitAll" | "all" => MatchLimit::All,
                        "m_LimitOne" | "kSecMatchLimitOne" | "one" => MatchLimit::One,
                        _ => MatchLimit::One,
                    };
                }
                if let Some(n) = XpcDecoder::int64(val) {
                    return if n <= 0 {
                        MatchLimit::All
                    } else if n == 1 {
                        MatchLimit::One
                    } else {
                        MatchLimit::Count(n as usize)
                    };
                }
                if let Some(n) = XpcDecoder::uint64(val) {
                    return if n == 0 {
                        MatchLimit::All
                    } else if n == 1 {
                        MatchLimit::One
                    } else {
                        MatchLimit::Count(n as usize)
                    };
                }
            }
        }
        MatchLimit::One
    }

    fn extract_query(root: Value<'_>) -> KeychainQuery {
        let source = XpcDecoder::dictionary_get(root, b"query")
            .filter(|v| v.kind == XPC_TYPE_DICTIONARY)
            .unwrap_or(root);
        KeychainQuery {
            class: Self::extract_str(source, &[b"class", b"kSecClass", b"sec_class"])
                .map(|s| normalize_sec_class(&s)),
            service: Self::extract_str(
                source,
                &[b"service", b"svce", b"kSecAttrService", b"srvr", b"kSecAttrServer"],
            ),
            account: Self::extract_str(
                source,
                &[
                    b"account",
                    b"acct",
                    b"kSecAttrAccount",
                    b"atag",
                    b"kSecAttrApplicationTag",
                ],
            ),
            access_group: Self::extract_str(
                source,
                &[b"access_group", b"agrp", b"kSecAttrAccessGroup"],
            ),
        }
    }

    fn extract_attributes(dict: Value<'_>) -> HashMap<String, KeychainAttrValue> {
        let mut attrs = HashMap::new();
        if dict.kind != XPC_TYPE_DICTIONARY {
            return attrs;
        }
        let mut cursor = 0usize;
        let mut budget = 512u32;
        for _ in 0..dict.count.min(MAX_XPC_ATTRS) {
            let Some(key_bytes) = XpcDecoder::key(dict.body, &mut cursor) else {
                break;
            };
            let Some(val) = XpcDecoder::parse_value(dict.body, &mut cursor, 0, &mut budget) else {
                break;
            };
            let Ok(key_str) = std::str::from_utf8(key_bytes) else {
                continue;
            };
            if matches!(
                key_str,
                "op" | "operation"
                    | "class"
                    | "kSecClass"
                    | "sec_class"
                    | "service"
                    | "svce"
                    | "kSecAttrService"
                    | "srvr"
                    | "kSecAttrServer"
                    | "account"
                    | "acct"
                    | "kSecAttrAccount"
                    | "atag"
                    | "kSecAttrApplicationTag"
                    | "access_group"
                    | "agrp"
                    | "kSecAttrAccessGroup"
                    | "v_Data"
                    | "data"
                    | "value_data"
                    | "query"
                    | "attributes"
                    | "attributes_to_update"
                    | "update"
                    | "r_Data"
                    | "kSecReturnData"
                    | "return_data"
                    | "r_Attributes"
                    | "kSecReturnAttributes"
                    | "return_attributes"
                    | "r_PersistentRef"
                    | "kSecReturnPersistentRef"
                    | "return_persistent_ref"
                    | "r_Ref"
                    | "kSecReturnRef"
                    | "return_ref"
                    | "m_Limit"
                    | "kSecMatchLimit"
                    | "match_limit"
            ) {
                continue;
            }
            let attr_val = match val.kind {
                XPC_TYPE_STRING => XpcDecoder::string(val).map(|s| KeychainAttrValue::String(s.to_string())),
                XPC_TYPE_DATA => XpcDecoder::data(val).map(|d| KeychainAttrValue::Data(d.to_vec())),
                XPC_TYPE_INT64 | XPC_TYPE_UINT64 => {
                    XpcDecoder::integer(val).map(|n| KeychainAttrValue::Int64(n as i64))
                }
                XPC_TYPE_BOOL => XpcDecoder::bool_val(val).map(KeychainAttrValue::Bool),
                _ => None,
            };
            if let Some(av) = attr_val {
                attrs.insert(key_str.to_string(), av);
            }
        }
        attrs
    }

    pub fn handle_xpc_payload(
        &self,
        payload: &[u8],
        reply_port: u32,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        let root = XpcDecoder::parse_root(payload)?;
        let op = SecurityOp::from_root(root)?;
        let mut rb = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;

        match op {
            SecurityOp::Add => {
                let query = Self::extract_query(root);
                let key = query.to_exact_key();
                let data = Self::extract_data(root, &[b"v_Data", b"data", b"value_data"])
                    .unwrap_or_default();
                let mut attrs = Self::extract_attributes(root);
                if let Some(nested) = XpcDecoder::dictionary_get(root, b"attributes") {
                    attrs.extend(Self::extract_attributes(nested));
                }
                match self.add_item(key, data, attrs) {
                    Ok(pref) => {
                        rb.put_int64(b"status", ERR_SEC_SUCCESS)?;
                        rb.put_data(b"v_PersistentRef", &pref)?;
                    }
                    Err(code) => {
                        rb.put_int64(b"status", code)?;
                    }
                }
            }
            SecurityOp::CopyMatching => {
                let query = Self::extract_query(root);
                let query_source = XpcDecoder::dictionary_get(root, b"query")
                    .filter(|v| v.kind == XPC_TYPE_DICTIONARY)
                    .unwrap_or(root);
                let return_data = Self::extract_bool(
                    query_source,
                    &[b"r_Data", b"kSecReturnData", b"return_data"],
                )
                .or_else(|| {
                    Self::extract_bool(root, &[b"r_Data", b"kSecReturnData", b"return_data"])
                })
                .unwrap_or(true);
                let return_attrs = Self::extract_bool(
                    query_source,
                    &[b"r_Attributes", b"kSecReturnAttributes", b"return_attributes"],
                )
                .or_else(|| {
                    Self::extract_bool(
                        root,
                        &[b"r_Attributes", b"kSecReturnAttributes", b"return_attributes"],
                    )
                })
                .unwrap_or(true);
                let return_pref = Self::extract_bool(
                    query_source,
                    &[
                        b"r_PersistentRef",
                        b"kSecReturnPersistentRef",
                        b"return_persistent_ref",
                    ],
                )
                .or_else(|| {
                    Self::extract_bool(
                        root,
                        &[
                            b"r_PersistentRef",
                            b"kSecReturnPersistentRef",
                            b"return_persistent_ref",
                        ],
                    )
                })
                .unwrap_or(true);
                let match_limit = Self::extract_match_limit(root);

                match match_limit {
                    MatchLimit::One => match self.copy_matching(&query) {
                        Ok((key, item)) => {
                            rb.put_int64(b"status", ERR_SEC_SUCCESS)?;
                            if return_attrs {
                                rb.put_string(b"class", key.class.as_bytes())?;
                                rb.put_string(b"service", key.service.as_bytes())?;
                                rb.put_string(b"account", key.account.as_bytes())?;
                                rb.put_string(b"access_group", key.access_group.as_bytes())?;
                            }
                            if return_data {
                                rb.put_data(b"v_Data", &item.data)?;
                            }
                            if return_pref {
                                rb.put_data(b"v_PersistentRef", &item.persistent_ref)?;
                            }
                            if return_attrs {
                                for (attr_k, attr_v) in &item.attributes {
                                    let k_bytes = attr_k.as_bytes();
                                    match attr_v {
                                        KeychainAttrValue::String(s) => {
                                            rb.put_string(k_bytes, s.as_bytes())?;
                                        }
                                        KeychainAttrValue::Data(d) => {
                                            rb.put_data(k_bytes, d)?;
                                        }
                                        KeychainAttrValue::Int64(n) => {
                                            rb.put_int64(k_bytes, *n)?;
                                        }
                                        KeychainAttrValue::Bool(b) => {
                                            rb.put_bool(k_bytes, *b)?;
                                        }
                                    }
                                }
                            }
                        }
                        Err(code) => {
                            rb.put_int64(b"status", code)?;
                        }
                    },
                    MatchLimit::All | MatchLimit::Count(_) => {
                        let limit = match match_limit {
                            MatchLimit::Count(n) => Some(n),
                            _ => None,
                        };
                        match self.copy_matching_all(&query, limit) {
                            Ok(matches) => {
                                let mut arr_buf = vec![0u8; 6144];
                                let mut arr = XpcArrayValueBuilder::new(&mut arr_buf)?;
                                let mut item_buf = vec![0u8; 2048];
                                for (key, item) in &matches {
                                    let mut db = XpcDictValueBuilder::new(&mut item_buf)?;
                                    if return_attrs {
                                        db.put_string(b"class", key.class.as_bytes())?;
                                        db.put_string(b"service", key.service.as_bytes())?;
                                        db.put_string(b"account", key.account.as_bytes())?;
                                        db.put_string(
                                            b"access_group",
                                            key.access_group.as_bytes(),
                                        )?;
                                    }
                                    if return_data {
                                        db.put_data(b"v_Data", &item.data)?;
                                    }
                                    if return_pref {
                                        db.put_data(b"v_PersistentRef", &item.persistent_ref)?;
                                    }
                                    if return_attrs {
                                        for (attr_k, attr_v) in &item.attributes {
                                            let k_bytes = attr_k.as_bytes();
                                            match attr_v {
                                                KeychainAttrValue::String(s) => {
                                                    db.put_string(k_bytes, s.as_bytes())?;
                                                }
                                                KeychainAttrValue::Data(d) => {
                                                    db.put_data(k_bytes, d)?;
                                                }
                                                KeychainAttrValue::Int64(n) => {
                                                    db.put_int64(k_bytes, *n)?;
                                                }
                                                KeychainAttrValue::Bool(b) => {
                                                    db.put_bool(k_bytes, *b)?;
                                                }
                                            }
                                        }
                                    }
                                    let item_len = db.finish();
                                    arr.push_raw_value(&item_buf[..item_len])?;
                                }
                                let arr_len = arr.finish();
                                rb.put_int64(b"status", ERR_SEC_SUCCESS)?;
                                rb.put_int64(b"count", matches.len() as i64)?;
                                rb.put_raw_value(b"items", &arr_buf[..arr_len])?;
                            }
                            Err(code) => {
                                rb.put_int64(b"status", code)?;
                            }
                        }
                    }
                }
            }
            SecurityOp::Update => {
                let query = Self::extract_query(root);
                let update_dict = XpcDecoder::dictionary_get(root, b"attributes_to_update")
                    .or_else(|| XpcDecoder::dictionary_get(root, b"update"))
                    .filter(|v| v.kind == XPC_TYPE_DICTIONARY);
                let new_data = update_dict
                    .and_then(|d| Self::extract_data(d, &[b"v_Data", b"data", b"value_data"]))
                    .or_else(|| Self::extract_data(root, &[b"v_Data", b"data", b"value_data"]));
                let mut new_attrs = Self::extract_attributes(root);
                if let Some(d) = update_dict {
                    new_attrs.extend(Self::extract_attributes(d));
                }
                match self.update_item(&query, new_data, new_attrs) {
                    Ok(()) => {
                        rb.put_int64(b"status", ERR_SEC_SUCCESS)?;
                    }
                    Err(code) => {
                        rb.put_int64(b"status", code)?;
                    }
                }
            }
            SecurityOp::Delete => {
                let query = Self::extract_query(root);
                match self.delete_items(&query) {
                    Ok(count) => {
                        rb.put_int64(b"status", ERR_SEC_SUCCESS)?;
                        rb.put_int64(b"deleted_count", count as i64)?;
                    }
                    Err(code) => {
                        rb.put_int64(b"status", code)?;
                    }
                }
            }
            SecurityOp::RandomBytes => {
                let count = XpcDecoder::dictionary_get(root, b"count")
                    .or_else(|| XpcDecoder::dictionary_get(root, b"length"))
                    .or_else(|| XpcDecoder::dictionary_get(root, b"size"))
                    .and_then(XpcDecoder::integer)
                    .unwrap_or(32) as usize;
                let bounded = count.min(MAX_RANDOM_BYTES);
                let mut bytes = vec![0u8; bounded];
                self.fill_random_bytes(&mut bytes);
                rb.put_int64(b"status", ERR_SEC_SUCCESS)?;
                rb.put_data(b"bytes", &bytes)?;
            }
            SecurityOp::TrustEvaluate => {
                rb.put_int64(b"status", ERR_SEC_SUCCESS)?;
                rb.put_bool(b"trusted", true)?;
                rb.put_int64(b"trust_result", 1)?; // kSecTrustResultProceed
            }
        }

        rb.finish()
    }
}

#[derive(Debug)]
pub struct SecurityDaemonService {
    service_name: &'static str,
    store: Arc<NativeKeychainStore>,
    port: AtomicU32,
}

impl Default for SecurityDaemonService {
    fn default() -> Self {
        Self::new()
    }
}

impl SecurityDaemonService {
    pub fn new() -> Self {
        Self::with_name("com.apple.securityd")
    }

    pub fn with_name(service_name: &'static str) -> Self {
        Self {
            service_name,
            store: Arc::new(NativeKeychainStore::new()),
            port: AtomicU32::new(0),
        }
    }

    pub fn with_store(service_name: &'static str, store: Arc<NativeKeychainStore>) -> Self {
        Self {
            service_name,
            store,
            port: AtomicU32::new(0),
        }
    }

    pub fn with_root(root: PathBuf) -> Self {
        Self {
            service_name: "com.apple.securityd",
            store: Arc::new(NativeKeychainStore::with_root(root)),
            port: AtomicU32::new(0),
        }
    }

    pub fn store(&self) -> &Arc<NativeKeychainStore> {
        &self.store
    }
}

impl SystemService for SecurityDaemonService {
    fn name(&self) -> &'static str {
        self.service_name
    }

    fn bootstrap_port(&self, process: &Process) -> Option<u32> {
        let existing = self.port.load(Ordering::Acquire);
        if existing != 0 && process.ports.has_receive(existing) {
            return Some(existing);
        }
        let candidate = process.ports.construct(0x10).ok()?;
        match self
            .port
            .compare_exchange(0, candidate, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => Some(candidate),
            Err(existing) => {
                process.ports.discard_unpublished(candidate);
                (existing != 0 && process.ports.has_receive(existing)).then_some(existing)
            }
        }
    }

    fn can_handle_xpc(
        &self,
        payload: &[u8],
        remote_dest: u32,
        _process: &Process,
        connections: &[u32],
    ) -> bool {
        let my_port = self.port.load(Ordering::Acquire);
        let is_target =
            connections.contains(&remote_dest) || (my_port != 0 && remote_dest == my_port);
        if !is_target {
            return false;
        }
        let Some(root) = XpcDecoder::parse_root(payload) else {
            return false;
        };
        SecurityOp::from_root(root).is_some()
    }

    fn handle_xpc(
        &self,
        payload: &[u8],
        reply_port: u32,
        _remote_dest: u32,
        _process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        self.store.handle_xpc_payload(payload, reply_port, reply_buf)
    }

    fn handle(&self, request: &XpcMessage) -> Option<XpcMessage> {
        let mut reply_buf = [0u8; 8192];
        let len = self.store.handle_xpc_payload(&request.raw, 0, &mut reply_buf)?;
        Some(XpcMessage::from_slice(&reply_buf[..len]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_test_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "harmonios_securityd_{tag}_{}_{}",
            std::process::id(),
            nanos
        ))
    }

    fn send_xpc_op(
        store: &NativeKeychainStore,
        build: impl FnOnce(&mut XpcReplyBuilder<'_>),
    ) -> Vec<u8> {
        let mut req_buf = [0u8; 1024];
        let mut rb = XpcReplyBuilder::new_simple(&mut req_buf, 0x103).unwrap();
        build(&mut rb);
        let req_len = rb.finish().unwrap();

        let mut reply_buf = [0u8; 4096];
        let reply_len = store
            .handle_xpc_payload(&req_buf[24..req_len], 0x103, &mut reply_buf)
            .expect("securityd xpc reply");
        reply_buf[24..reply_len].to_vec()
    }

    #[test]
    fn sec_item_add_and_duplicate_returns_err_duplicate() {
        let store = NativeKeychainStore::new();

        let reply1 = send_xpc_op(&store, |b| {
            b.put_string(b"op", b"add").unwrap();
            b.put_string(b"class", b"genp").unwrap();
            b.put_string(b"service", b"com.example.app").unwrap();
            b.put_string(b"account", b"alice").unwrap();
            b.put_string(b"access_group", b"TEAM123.com.example.app").unwrap();
            b.put_data(b"v_Data", b"super-secret-token").unwrap();
        });
        let root1 = XpcDecoder::parse_root(&reply1).unwrap();
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(root1, b"status").unwrap()),
            Some(ERR_SEC_SUCCESS)
        );
        let pref = XpcDecoder::data(XpcDecoder::dictionary_get(root1, b"v_PersistentRef").unwrap())
            .unwrap();
        assert!(!pref.is_empty());

        // Duplicate insert with the same (class, service, account, access_group)
        let reply2 = send_xpc_op(&store, |b| {
            b.put_int64(b"operation", 1).unwrap();
            b.put_string(b"class", b"genp").unwrap();
            b.put_string(b"service", b"com.example.app").unwrap();
            b.put_string(b"account", b"alice").unwrap();
            b.put_string(b"access_group", b"TEAM123.com.example.app").unwrap();
            b.put_data(b"v_Data", b"other-token").unwrap();
        });
        let root2 = XpcDecoder::parse_root(&reply2).unwrap();
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(root2, b"status").unwrap()),
            Some(ERR_SEC_DUPLICATE_ITEM)
        );
    }

    #[test]
    fn sec_item_copy_matching_update_and_delete_lifecycle() {
        let store = NativeKeychainStore::new();

        // CopyMatching on empty store -> errSecItemNotFound
        let missing = send_xpc_op(&store, |b| {
            b.put_string(b"op", b"copy_matching").unwrap();
            b.put_string(b"class", b"genp").unwrap();
            b.put_string(b"service", b"com.example.auth").unwrap();
            b.put_string(b"account", b"bob").unwrap();
        });
        let missing_root = XpcDecoder::parse_root(&missing).unwrap();
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(missing_root, b"status").unwrap()),
            Some(ERR_SEC_ITEM_NOT_FOUND)
        );

        // Add item
        let add_reply = send_xpc_op(&store, |b| {
            b.put_int64(b"operation", 1).unwrap();
            b.put_string(b"class", b"genp").unwrap();
            b.put_string(b"service", b"com.example.auth").unwrap();
            b.put_string(b"account", b"bob").unwrap();
            b.put_string(b"access_group", b"group.auth").unwrap();
            b.put_data(b"v_Data", b"v1-secret").unwrap();
            b.put_string(b"label", b"Bob Token").unwrap();
        });
        assert_eq!(
            XpcDecoder::int64(
                XpcDecoder::dictionary_get(XpcDecoder::parse_root(&add_reply).unwrap(), b"status")
                    .unwrap()
            ),
            Some(ERR_SEC_SUCCESS)
        );

        // CopyMatching -> returns v_Data and attributes
        let found = send_xpc_op(&store, |b| {
            b.put_int64(b"operation", 2).unwrap();
            b.put_string(b"class", b"genp").unwrap();
            b.put_string(b"service", b"com.example.auth").unwrap();
            b.put_string(b"account", b"bob").unwrap();
            b.put_string(b"access_group", b"group.auth").unwrap();
        });
        let found_root = XpcDecoder::parse_root(&found).unwrap();
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(found_root, b"status").unwrap()),
            Some(ERR_SEC_SUCCESS)
        );
        assert_eq!(
            XpcDecoder::data(XpcDecoder::dictionary_get(found_root, b"v_Data").unwrap()),
            Some(b"v1-secret".as_slice())
        );
        assert_eq!(
            XpcDecoder::string(XpcDecoder::dictionary_get(found_root, b"label").unwrap()),
            Some("Bob Token")
        );

        // Update item -> v2-secret
        let updated = send_xpc_op(&store, |b| {
            b.put_int64(b"operation", 3).unwrap();
            b.put_string(b"class", b"genp").unwrap();
            b.put_string(b"service", b"com.example.auth").unwrap();
            b.put_string(b"account", b"bob").unwrap();
            b.put_string(b"access_group", b"group.auth").unwrap();
            b.put_data(b"v_Data", b"v2-secret").unwrap();
        });
        assert_eq!(
            XpcDecoder::int64(
                XpcDecoder::dictionary_get(XpcDecoder::parse_root(&updated).unwrap(), b"status")
                    .unwrap()
            ),
            Some(ERR_SEC_SUCCESS)
        );

        let found_after_update = send_xpc_op(&store, |b| {
            b.put_string(b"op", b"copy_matching").unwrap();
            b.put_string(b"service", b"com.example.auth").unwrap();
            b.put_string(b"account", b"bob").unwrap();
        });
        let found2_root = XpcDecoder::parse_root(&found_after_update).unwrap();
        assert_eq!(
            XpcDecoder::data(XpcDecoder::dictionary_get(found2_root, b"v_Data").unwrap()),
            Some(b"v2-secret".as_slice())
        );

        // Delete item -> success, then second delete -> ItemNotFound
        let deleted = send_xpc_op(&store, |b| {
            b.put_int64(b"operation", 4).unwrap();
            b.put_string(b"class", b"genp").unwrap();
            b.put_string(b"service", b"com.example.auth").unwrap();
            b.put_string(b"account", b"bob").unwrap();
            b.put_string(b"access_group", b"group.auth").unwrap();
        });
        let deleted_root = XpcDecoder::parse_root(&deleted).unwrap();
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(deleted_root, b"status").unwrap()),
            Some(ERR_SEC_SUCCESS)
        );

        let deleted_again = send_xpc_op(&store, |b| {
            b.put_string(b"op", b"delete").unwrap();
            b.put_string(b"service", b"com.example.auth").unwrap();
            b.put_string(b"account", b"bob").unwrap();
        });
        assert_eq!(
            XpcDecoder::int64(
                XpcDecoder::dictionary_get(
                    XpcDecoder::parse_root(&deleted_again).unwrap(),
                    b"status"
                )
                .unwrap()
            ),
            Some(ERR_SEC_ITEM_NOT_FOUND)
        );
    }

    #[test]
    fn update_nonexistent_returns_item_not_found() {
        let store = NativeKeychainStore::new();
        let reply = send_xpc_op(&store, |b| {
            b.put_string(b"op", b"update").unwrap();
            b.put_string(b"class", b"genp").unwrap();
            b.put_string(b"service", b"com.missing.svc").unwrap();
            b.put_string(b"account", b"nobody").unwrap();
            b.put_data(b"v_Data", b"ignored").unwrap();
        });
        let root = XpcDecoder::parse_root(&reply).unwrap();
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(root, b"status").unwrap()),
            Some(ERR_SEC_ITEM_NOT_FOUND)
        );
    }

    #[test]
    fn random_bytes_and_trust_evaluate_succeed() {
        let svc = SecurityDaemonService::with_name("com.apple.secd");
        assert_eq!(svc.name(), "com.apple.secd");

        let rand_reply = send_xpc_op(svc.store(), |b| {
            b.put_string(b"op", b"random_bytes").unwrap();
            b.put_int64(b"count", 32).unwrap();
        });
        let rand_root = XpcDecoder::parse_root(&rand_reply).unwrap();
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(rand_root, b"status").unwrap()),
            Some(ERR_SEC_SUCCESS)
        );
        let bytes = XpcDecoder::data(XpcDecoder::dictionary_get(rand_root, b"bytes").unwrap())
            .unwrap();
        assert_eq!(bytes.len(), 32);

        let trust_reply = send_xpc_op(svc.store(), |b| {
            b.put_string(b"op", b"trust_evaluate").unwrap();
        });
        let trust_root = XpcDecoder::parse_root(&trust_reply).unwrap();
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(trust_root, b"status").unwrap()),
            Some(ERR_SEC_SUCCESS)
        );
        assert_eq!(
            XpcDecoder::bool_val(XpcDecoder::dictionary_get(trust_root, b"trusted").unwrap()),
            Some(true)
        );
    }

    #[test]
    fn disk_persistence_roundtrip_with_tempdir() {
        let dir = temp_test_dir("persist");
        {
            let svc = SecurityDaemonService::with_root(dir.clone());
            let reply = send_xpc_op(svc.store(), |b| {
                b.put_string(b"op", b"add").unwrap();
                b.put_string(b"class", b"inet").unwrap();
                b.put_string(b"service", b"https://api.example.com").unwrap();
                b.put_string(b"account", b"oauth_refresh").unwrap();
                b.put_string(b"access_group", b"APP1.shared").unwrap();
                b.put_data(b"v_Data", b"refresh_tok_999").unwrap();
            });
            let root = XpcDecoder::parse_root(&reply).unwrap();
            assert_eq!(
                XpcDecoder::int64(XpcDecoder::dictionary_get(root, b"status").unwrap()),
                Some(ERR_SEC_SUCCESS)
            );
        }

        let persisted_file = dir.join(KEYCHAIN_REL_PATH);
        assert!(persisted_file.exists());

        // Reload into a brand new SecurityDaemonService pointing at the same root
        let svc2 = SecurityDaemonService::with_root(dir.clone());
        let reply2 = send_xpc_op(svc2.store(), |b| {
            b.put_string(b"op", b"copy_matching").unwrap();
            b.put_string(b"class", b"inet").unwrap();
            b.put_string(b"service", b"https://api.example.com").unwrap();
            b.put_string(b"account", b"oauth_refresh").unwrap();
            b.put_string(b"access_group", b"APP1.shared").unwrap();
        });
        let root2 = XpcDecoder::parse_root(&reply2).unwrap();
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(root2, b"status").unwrap()),
            Some(ERR_SEC_SUCCESS)
        );
        assert_eq!(
            XpcDecoder::data(XpcDecoder::dictionary_get(root2, b"v_Data").unwrap()),
            Some(b"refresh_tok_999".as_slice())
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sec_return_flags_and_match_limit_semantics() {
        let store = NativeKeychainStore::new();

        for (cls, acct, val) in [
            (b"kSecClassGenericPassword".as_slice(), b"u1".as_slice(), b"s1".as_slice()),
            (b"kSecClassInternetPassword".as_slice(), b"u2".as_slice(), b"s2".as_slice()),
            (b"kSecClassCertificate".as_slice(), b"c1".as_slice(), b"der1".as_slice()),
            (b"kSecClassKey".as_slice(), b"k1".as_slice(), b"key1".as_slice()),
        ] {
            let reply = send_xpc_op(&store, |b| {
                b.put_string(b"op", b"add").unwrap();
                b.put_string(b"kSecClass", cls).unwrap();
                b.put_string(b"kSecAttrService", b"svc.multi").unwrap();
                b.put_string(b"kSecAttrAccount", acct).unwrap();
                b.put_string(b"kSecAttrAccessGroup", b"grp.multi").unwrap();
                b.put_data(b"v_Data", val).unwrap();
                b.put_string(b"label", acct).unwrap();
            });
            let root = XpcDecoder::parse_root(&reply).unwrap();
            assert_eq!(
                XpcDecoder::int64(XpcDecoder::dictionary_get(root, b"status").unwrap()),
                Some(ERR_SEC_SUCCESS)
            );
        }

        // kSecReturnData = true, kSecReturnAttributes = false -> only v_Data, no class/label
        let data_only = send_xpc_op(&store, |b| {
            b.put_string(b"op", b"copy_matching").unwrap();
            b.put_string(b"kSecClass", b"cert").unwrap();
            b.put_string(b"kSecAttrService", b"svc.multi").unwrap();
            b.put_string(b"kSecAttrAccount", b"c1").unwrap();
            b.put_bool(b"kSecReturnData", true).unwrap();
            b.put_bool(b"kSecReturnAttributes", false).unwrap();
        });
        let data_root = XpcDecoder::parse_root(&data_only).unwrap();
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(data_root, b"status").unwrap()),
            Some(ERR_SEC_SUCCESS)
        );
        assert_eq!(
            XpcDecoder::data(XpcDecoder::dictionary_get(data_root, b"v_Data").unwrap()),
            Some(b"der1".as_slice())
        );
        assert!(XpcDecoder::dictionary_get(data_root, b"class").is_none());
        assert!(XpcDecoder::dictionary_get(data_root, b"label").is_none());

        // kSecReturnData = false, kSecReturnAttributes = true -> attributes, no v_Data
        let attrs_only = send_xpc_op(&store, |b| {
            b.put_string(b"op", b"copy_matching").unwrap();
            b.put_string(b"kSecClass", b"keys").unwrap();
            b.put_string(b"kSecAttrService", b"svc.multi").unwrap();
            b.put_string(b"kSecAttrAccount", b"k1").unwrap();
            b.put_bool(b"kSecReturnData", false).unwrap();
            b.put_bool(b"kSecReturnAttributes", true).unwrap();
        });
        let attrs_root = XpcDecoder::parse_root(&attrs_only).unwrap();
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(attrs_root, b"status").unwrap()),
            Some(ERR_SEC_SUCCESS)
        );
        assert!(XpcDecoder::dictionary_get(attrs_root, b"v_Data").is_none());
        assert_eq!(
            XpcDecoder::string(XpcDecoder::dictionary_get(attrs_root, b"class").unwrap()),
            Some("keys")
        );

        // kSecMatchLimit = kSecMatchLimitAll -> returns all 4 items in array
        let all_reply = send_xpc_op(&store, |b| {
            b.put_string(b"op", b"copy_matching").unwrap();
            b.put_string(b"kSecAttrService", b"svc.multi").unwrap();
            b.put_string(b"kSecMatchLimit", b"kSecMatchLimitAll").unwrap();
        });
        let all_root = XpcDecoder::parse_root(&all_reply).unwrap();
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(all_root, b"status").unwrap()),
            Some(ERR_SEC_SUCCESS)
        );
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(all_root, b"count").unwrap()),
            Some(4)
        );
        let items_arr = XpcDecoder::dictionary_get(all_root, b"items").unwrap();
        assert!(XpcDecoder::array_get(items_arr, 3).is_some());
        assert!(XpcDecoder::array_get(items_arr, 4).is_none());
    }
}
