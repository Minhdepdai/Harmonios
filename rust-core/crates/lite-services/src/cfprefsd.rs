//! Pure-Rust persistent preferences service (`com.apple.cfprefsd.daemon`).
//!
//! Stores per-domain preferences as JSON files under
//! `Library/Preferences/<domain>.json` (with read-fallback for simple Apple XML
//! `.plist` files), backed by an in-memory cache and atomic rename writes.

use crate::storage::{self, JsonValue};
use crate::SandboxPaths;
use lite_ipc::{SystemService, XpcCodec, XpcMessage, XpcValue};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::RwLock;

/// Preference value stored in `cfprefsd`.
#[derive(Debug, Clone, PartialEq)]
pub enum PrefValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Array(Vec<PrefValue>),
    Dict(BTreeMap<String, PrefValue>),
}

impl From<bool> for PrefValue {
    fn from(v: bool) -> Self {
        Self::Bool(v)
    }
}

impl From<i64> for PrefValue {
    fn from(v: i64) -> Self {
        Self::Int(v)
    }
}

impl From<f64> for PrefValue {
    fn from(v: f64) -> Self {
        Self::Float(v)
    }
}

impl From<String> for PrefValue {
    fn from(v: String) -> Self {
        Self::String(v)
    }
}

impl From<&str> for PrefValue {
    fn from(v: &str) -> Self {
        Self::String(v.to_string())
    }
}

impl PrefValue {
    fn to_json(&self) -> JsonValue {
        match self {
            PrefValue::Null => JsonValue::Null,
            PrefValue::Bool(b) => JsonValue::Bool(*b),
            PrefValue::Int(i) => JsonValue::Int(*i),
            PrefValue::Float(f) => JsonValue::Float(*f),
            PrefValue::String(s) => JsonValue::String(s.clone()),
            PrefValue::Array(items) => {
                JsonValue::Array(items.iter().map(PrefValue::to_json).collect())
            }
            PrefValue::Dict(map) => JsonValue::Object(
                map.iter()
                    .map(|(k, v)| (k.clone(), v.to_json()))
                    .collect(),
            ),
        }
    }

    fn from_json(v: &JsonValue) -> Self {
        match v {
            JsonValue::Null => PrefValue::Null,
            JsonValue::Bool(b) => PrefValue::Bool(*b),
            JsonValue::Int(i) => PrefValue::Int(*i),
            JsonValue::Float(f) => PrefValue::Float(*f),
            JsonValue::String(s) => PrefValue::String(s.clone()),
            JsonValue::Array(items) => {
                PrefValue::Array(items.iter().map(PrefValue::from_json).collect())
            }
            JsonValue::Object(map) => PrefValue::Dict(
                map.iter()
                    .map(|(k, v)| (k.clone(), PrefValue::from_json(v)))
                    .collect(),
            ),
        }
    }

    fn to_xpc(&self) -> XpcValue {
        match self {
            PrefValue::Null => XpcValue::Null,
            PrefValue::Bool(b) => XpcValue::Bool(*b),
            PrefValue::Int(i) => XpcValue::Int64(*i),
            PrefValue::Float(f) => XpcValue::Double(*f),
            PrefValue::String(s) => XpcValue::String(s.clone()),
            PrefValue::Array(items) => {
                XpcValue::Array(items.iter().map(PrefValue::to_xpc).collect())
            }
            PrefValue::Dict(map) => XpcValue::Dict(
                map.iter()
                    .map(|(k, v)| (k.clone(), v.to_xpc()))
                    .collect(),
            ),
        }
    }

    fn from_xpc(v: &XpcValue) -> Self {
        match v {
            XpcValue::Null => PrefValue::Null,
            XpcValue::Bool(b) => PrefValue::Bool(*b),
            XpcValue::Int64(i) => PrefValue::Int(*i),
            XpcValue::Uint64(u) => PrefValue::Int(*u as i64),
            XpcValue::Double(f) => PrefValue::Float(*f),
            XpcValue::String(s) => PrefValue::String(s.clone()),
            XpcValue::Data(b) => PrefValue::String(storage::hex_encode(b)),
            XpcValue::MachSend(p) => PrefValue::Int(i64::from(*p)),
            XpcValue::Array(items) => {
                PrefValue::Array(items.iter().map(PrefValue::from_xpc).collect())
            }
            XpcValue::Dict(map) => PrefValue::Dict(
                map.iter()
                    .map(|(k, v)| (k.clone(), PrefValue::from_xpc(v)))
                    .collect(),
            ),
        }
    }
}

/// Pure-Rust `cfprefsd` implementation with in-memory domain cache and atomic JSON persistence.
pub struct CfprefsdService {
    sandbox: SandboxPaths,
    cache: RwLock<HashMap<String, BTreeMap<String, PrefValue>>>,
}

impl CfprefsdService {
    /// Creates a new `cfprefsd` service storing domain files under `sandbox.preferences`.
    pub fn new(sandbox: SandboxPaths) -> Self {
        Self {
            sandbox,
            cache: RwLock::new(HashMap::new()),
        }
    }

    /// Resolves the canonical JSON path `Library/Preferences/<domain>.json`.
    pub fn domain_json_path(&self, domain: &str) -> PathBuf {
        let safe = storage::sanitize_component(domain);
        self.sandbox.preferences.join(format!("{safe}.json"))
    }

    /// Resolves the optional XML plist fallback path `Library/Preferences/<domain>.plist`.
    pub fn domain_plist_path(&self, domain: &str) -> PathBuf {
        let safe = storage::sanitize_component(domain);
        self.sandbox.preferences.join(format!("{safe}.plist"))
    }

    /// Reads a single key from `domain`, loading from disk on cache miss.
    pub fn get(&self, domain: &str, key: &str) -> Option<PrefValue> {
        self.ensure_domain_loaded(domain);
        let cache = self.cache.read().expect("cfprefsd cache lock poisoned");
        cache.get(domain).and_then(|d| d.get(key)).cloned()
    }

    /// Sets `key = value` in `domain` and atomically persists `Library/Preferences/<domain>.json`.
    pub fn set(
        &self,
        domain: &str,
        key: impl Into<String>,
        value: PrefValue,
    ) -> io::Result<()> {
        self.ensure_domain_loaded(domain);
        let snapshot = {
            let mut cache = self.cache.write().expect("cfprefsd cache lock poisoned");
            let entry = cache.entry(domain.to_string()).or_default();
            entry.insert(key.into(), value);
            entry.clone()
        };
        self.persist_domain(domain, &snapshot)
    }

    /// Removes `key` from `domain` and atomically persists if the key existed.
    pub fn remove(&self, domain: &str, key: &str) -> io::Result<bool> {
        self.ensure_domain_loaded(domain);
        let maybe_snapshot = {
            let mut cache = self.cache.write().expect("cfprefsd cache lock poisoned");
            if let Some(entry) = cache.get_mut(domain) {
                if entry.remove(key).is_some() {
                    Some(entry.clone())
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some(snapshot) = maybe_snapshot {
            self.persist_domain(domain, &snapshot)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Returns a cloned copy of all key-value pairs in `domain`.
    pub fn read_domain(&self, domain: &str) -> BTreeMap<String, PrefValue> {
        self.ensure_domain_loaded(domain);
        let cache = self.cache.read().expect("cfprefsd cache lock poisoned");
        cache.get(domain).cloned().unwrap_or_default()
    }

    /// Forces an atomic write of the cached `domain` to disk.
    pub fn synchronize(&self, domain: &str) -> io::Result<()> {
        let snapshot = self.read_domain(domain);
        self.persist_domain(domain, &snapshot)
    }

    fn ensure_domain_loaded(&self, domain: &str) {
        {
            let cache = self.cache.read().expect("cfprefsd cache lock poisoned");
            if cache.contains_key(domain) {
                return;
            }
        }
        let loaded = self.load_domain_from_disk(domain);
        let mut cache = self.cache.write().expect("cfprefsd cache lock poisoned");
        cache.entry(domain.to_string()).or_insert(loaded);
    }

    fn load_domain_from_disk(&self, domain: &str) -> BTreeMap<String, PrefValue> {
        let json_path = self.domain_json_path(domain);
        if let Ok(raw) = fs::read_to_string(&json_path) {
            if let Ok(JsonValue::Object(map)) = storage::parse_json(&raw) {
                return map
                    .iter()
                    .map(|(k, v)| (k.clone(), PrefValue::from_json(v)))
                    .collect();
            }
        }
        let plist_path = self.domain_plist_path(domain);
        if let Ok(raw) = fs::read_to_string(&plist_path) {
            return parse_simple_xml_plist(&raw);
        }
        BTreeMap::new()
    }

    fn persist_domain(
        &self,
        domain: &str,
        values: &BTreeMap<String, PrefValue>,
    ) -> io::Result<()> {
        let json_obj = JsonValue::Object(
            values
                .iter()
                .map(|(k, v)| (k.clone(), v.to_json()))
                .collect(),
        );
        let encoded = storage::to_json_pretty(&json_obj);
        storage::write_atomic(&self.domain_json_path(domain), encoded.as_bytes())
    }
}

/// Minimal fallback parser for flat Apple XML `.plist` dictionaries
/// (`<key>...</key>` followed by `<string>`, `<integer>`, `<real>`, `<true/>`, `<false/>`).
fn parse_simple_xml_plist(xml: &str) -> BTreeMap<String, PrefValue> {
    let mut map = BTreeMap::new();
    let mut rest = xml;
    while let Some(key_start) = rest.find("<key>") {
        let after_key = &rest[key_start + 5..];
        let Some(key_end) = after_key.find("</key>") else {
            break;
        };
        let key = after_key[..key_end].trim().to_string();
        rest = &after_key[key_end + 6..];
        let trimmed = rest.trim_start();
        if let Some(after) = trimmed.strip_prefix("<string>") {
            if let Some(end) = after.find("</string>") {
                map.insert(key, PrefValue::String(after[..end].to_string()));
                rest = &after[end + 9..];
            }
        } else if let Some(after) = trimmed.strip_prefix("<integer>") {
            if let Some(end) = after.find("</integer>") {
                if let Ok(v) = after[..end].trim().parse::<i64>() {
                    map.insert(key, PrefValue::Int(v));
                }
                rest = &after[end + 10..];
            }
        } else if let Some(after) = trimmed.strip_prefix("<real>") {
            if let Some(end) = after.find("</real>") {
                if let Ok(v) = after[..end].trim().parse::<f64>() {
                    map.insert(key, PrefValue::Float(v));
                }
                rest = &after[end + 7..];
            }
        } else if let Some(after) = trimmed.strip_prefix("<true/>") {
            map.insert(key, PrefValue::Bool(true));
            rest = after;
        } else if let Some(after) = trimmed.strip_prefix("<false/>") {
            map.insert(key, PrefValue::Bool(false));
            rest = after;
        }
    }
    map
}

impl SystemService for CfprefsdService {
    fn name(&self) -> &str {
        "com.apple.cfprefsd.daemon"
    }

    fn aliases(&self) -> &[&str] {
        &[
            "com.apple.cfprefsd.agent",
            "com.apple.cfprefsd.daemon.system",
        ]
    }

    fn handle_xpc(&self, msg: &XpcMessage) -> Option<XpcMessage> {
        let domain = msg
            .get_str("domain")
            .unwrap_or(self.sandbox.bundle_id.as_str());
        let op = msg.get_str("op").unwrap_or("read");

        match op {
            "write" | "set" => {
                if let (Some(key), Some(val)) = (msg.get_str("key"), msg.body.get("value")) {
                    let ok = self.set(domain, key, PrefValue::from_xpc(val)).is_ok();
                    Some(
                        XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                            .with_field("ok", ok)
                            .with_field("domain", domain)
                            .with_field("key", key),
                    )
                } else {
                    Some(
                        XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                            .with_field("ok", false)
                            .with_field("reason", "missing key or value"),
                    )
                }
            }
            "delete" | "remove" => {
                let removed = msg
                    .get_str("key")
                    .and_then(|k| self.remove(domain, k).ok())
                    .unwrap_or(false);
                Some(
                    XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                        .with_field("removed", removed)
                        .with_field("domain", domain),
                )
            }
            "sync" | "synchronize" => {
                let ok = self.synchronize(domain).is_ok();
                Some(
                    XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                        .with_field("ok", ok)
                        .with_field("domain", domain),
                )
            }
            "read_domain" | "list" => {
                let values = self
                    .read_domain(domain)
                    .into_iter()
                    .map(|(k, v)| (k, v.to_xpc()))
                    .collect();
                Some(
                    XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                        .with_field("domain", domain)
                        .with_field("values", XpcValue::Dict(values)),
                )
            }
            _ => {
                let mut reply = XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                    .with_field("domain", domain);
                if let Some(key) = msg.get_str("key") {
                    if let Some(val) = self.get(domain, key) {
                        reply.insert("found", true);
                        reply.insert("value", val.to_xpc());
                    } else {
                        reply.insert("found", false);
                        reply.insert("value", XpcValue::Null);
                    }
                }
                Some(reply)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::temp_sandbox;

    #[test]
    fn preferences_persist_across_restarts_and_xpc() {
        let sandbox = temp_sandbox("cfprefsd_persist");
        sandbox.ensure_dirs().unwrap();

        {
            let svc = CfprefsdService::new(sandbox.clone());
            svc.set("com.example.TestApp", "theme", PrefValue::from("dark"))
                .unwrap();
            svc.set("com.example.TestApp", "launch_count", PrefValue::Int(7))
                .unwrap();
            svc.set("com.example.TestApp", "beta", PrefValue::Bool(true))
                .unwrap();
            assert!(svc.domain_json_path("com.example.TestApp").is_file());
        }

        // Fresh instance must load persisted values from disk.
        let reloaded = CfprefsdService::new(sandbox.clone());
        assert_eq!(
            reloaded.get("com.example.TestApp", "theme"),
            Some(PrefValue::String("dark".into()))
        );
        assert_eq!(
            reloaded.get("com.example.TestApp", "launch_count"),
            Some(PrefValue::Int(7))
        );
        assert_eq!(
            reloaded.get("com.example.TestApp", "beta"),
            Some(PrefValue::Bool(true))
        );

        // XPC write + read + delete
        let write_req = XpcMessage::new(10)
            .with_field("op", "set")
            .with_field("domain", "com.example.TestApp")
            .with_field("key", "locale")
            .with_field("value", "en_US");
        let w_reply = reloaded.handle_xpc(&write_req).unwrap();
        assert_eq!(w_reply.get_bool("ok"), Some(true));

        let read_req = XpcMessage::new(11)
            .with_field("op", "read")
            .with_field("domain", "com.example.TestApp")
            .with_field("key", "locale");
        let r_reply = reloaded.handle_xpc(&read_req).unwrap();
        assert_eq!(r_reply.get_bool("found"), Some(true));
        assert_eq!(r_reply.get_str("value"), Some("en_US"));

        assert!(reloaded.remove("com.example.TestApp", "beta").unwrap());
        assert_eq!(reloaded.get("com.example.TestApp", "beta"), None);

        let _ = fs::remove_dir_all(sandbox.root.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn reads_xml_plist_fallback() {
        let sandbox = temp_sandbox("cfprefsd_plist");
        sandbox.ensure_dirs().unwrap();
        let plist = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
  <key>UserName</key><string>alice</string>
  <key>Retries</key><integer>3</integer>
  <key>Enabled</key><true/>
</dict></plist>"#;
        fs::write(sandbox.preferences.join("legacy.domain.plist"), plist).unwrap();

        let svc = CfprefsdService::new(sandbox.clone());
        assert_eq!(
            svc.get("legacy.domain", "UserName"),
            Some(PrefValue::String("alice".into()))
        );
        assert_eq!(svc.get("legacy.domain", "Retries"), Some(PrefValue::Int(3)));
        assert_eq!(
            svc.get("legacy.domain", "Enabled"),
            Some(PrefValue::Bool(true))
        );

        let _ = fs::remove_dir_all(sandbox.root.parent().unwrap().parent().unwrap());
    }
}
