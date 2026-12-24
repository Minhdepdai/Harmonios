//! Pure-Rust LaunchServices daemon (`com.apple.lsd.mapdb`, `com.apple.lsd.open`,
//! and wildcard prefix `com.apple.lsd.`).

use crate::SandboxPaths;
use lite_ipc::{SystemService, XpcCodec, XpcMessage};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::RwLock;

/// Lightweight bundle registration record tracked by [`LaunchServicesService`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleRecord {
    pub bundle_id: String,
    pub container_path: PathBuf,
    pub url_schemes: Vec<String>,
}

/// Handles `com.apple.lsd.mapdb`, `com.apple.lsd.open`, and all `com.apple.lsd.*` queries.
pub struct LaunchServicesService {
    default_bundle_id: String,
    bundles: RwLock<HashMap<String, BundleRecord>>,
}

impl LaunchServicesService {
    /// Creates a LaunchServices registry pre-populated with the active sandbox bundle.
    pub fn new(sandbox: SandboxPaths) -> Self {
        let mut bundles = HashMap::new();
        bundles.insert(
            sandbox.bundle_id.clone(),
            BundleRecord {
                bundle_id: sandbox.bundle_id.clone(),
                container_path: sandbox.root,
                url_schemes: vec!["http".into(), "https".into()],
            },
        );
        Self {
            default_bundle_id: sandbox.bundle_id,
            bundles: RwLock::new(bundles),
        }
    }

    /// Registers an additional bundle record.
    pub fn register_bundle(&self, record: BundleRecord) {
        let mut bundles = self.bundles.write().expect("lsd bundles lock poisoned");
        bundles.insert(record.bundle_id.clone(), record);
    }

    /// Looks up a bundle record by bundle identifier.
    pub fn lookup_bundle(&self, bundle_id: &str) -> Option<BundleRecord> {
        let bundles = self.bundles.read().expect("lsd bundles lock poisoned");
        bundles.get(bundle_id).cloned()
    }

    /// Returns `true` if any registered bundle declares support for `scheme`.
    pub fn can_open_scheme(&self, scheme: &str) -> bool {
        let lower = scheme.to_ascii_lowercase();
        if matches!(lower.as_str(), "http" | "https") {
            return true;
        }
        let bundles = self.bundles.read().expect("lsd bundles lock poisoned");
        bundles
            .values()
            .any(|b| b.url_schemes.iter().any(|s| s.eq_ignore_ascii_case(&lower)))
    }
}

impl SystemService for LaunchServicesService {
    fn name(&self) -> &str {
        "com.apple.lsd.mapdb"
    }

    fn aliases(&self) -> &[&str] {
        &[
            "com.apple.lsd.open",
            "com.apple.lsd.modifydb",
            "com.apple.lsd.advertisingidentifiers",
            "com.apple.lsd.xpc",
        ]
    }

    fn prefixes(&self) -> &[&str] {
        &["com.apple.lsd."]
    }

    fn handle_xpc(&self, msg: &XpcMessage) -> Option<XpcMessage> {
        let op = msg.get_str("op").unwrap_or("mapdb");
        match op {
            "can_open_url" => {
                let url = msg.get_str("url").unwrap_or("");
                let scheme = url.split(':').next().unwrap_or("");
                let can_open = self.can_open_scheme(scheme);
                Some(
                    XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                        .with_field("can_open", can_open)
                        .with_field("scheme", scheme),
                )
            }
            "open" | "open_url" => {
                let url = msg.get_str("url").unwrap_or("");
                Some(
                    XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                        .with_field("opened", !url.is_empty())
                        .with_field("url", url),
                )
            }
            _ => {
                let bundle_id = msg
                    .get_str("bundle_id")
                    .unwrap_or(self.default_bundle_id.as_str());
                let mut reply = XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                    .with_field("bundle_id", bundle_id);
                if let Some(rec) = self.lookup_bundle(bundle_id) {
                    reply.insert("found", true);
                    reply.insert(
                        "container_path",
                        rec.container_path.to_string_lossy().into_owned(),
                    );
                } else {
                    reply.insert("found", false);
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
    fn handles_mapdb_and_url_scheme_queries() {
        let sandbox = temp_sandbox("lsd");
        let svc = LaunchServicesService::new(sandbox.clone());

        let map_req = XpcMessage::new(40).with_field("op", "mapdb");
        let map_reply = svc.handle_xpc(&map_req).unwrap();
        assert_eq!(map_reply.get_bool("found"), Some(true));
        assert_eq!(
            map_reply.get_str("container_path"),
            Some(sandbox.root.to_string_lossy().as_ref())
        );

        let url_req = XpcMessage::new(41)
            .with_field("op", "can_open_url")
            .with_field("url", "https://example.com");
        let url_reply = svc.handle_xpc(&url_req).unwrap();
        assert_eq!(url_reply.get_bool("can_open"), Some(true));
    }
}
