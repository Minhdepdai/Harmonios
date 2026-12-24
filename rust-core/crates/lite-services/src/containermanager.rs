//! Pure-Rust container manager service (`com.apple.containermanagerd`).
//!
//! Answers container path queries directly from [`SandboxPaths`].

use crate::storage;
use crate::SandboxPaths;
use lite_ipc::{SystemService, XpcCodec, XpcMessage};
use std::path::PathBuf;

/// Resolved container descriptor returned by [`ContainerManagerService`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerInfo {
    pub identifier: String,
    pub kind: String,
    pub path: PathBuf,
}

/// Handles `com.apple.containermanagerd` queries directly from [`SandboxPaths`].
pub struct ContainerManagerService {
    sandbox: SandboxPaths,
}

impl ContainerManagerService {
    pub fn new(sandbox: SandboxPaths) -> Self {
        Self { sandbox }
    }

    /// Resolves a container path by `kind` (`"data"`, `"documents"`, `"library"`,
    /// `"preferences"`, `"keychain"`, `"caches"`, `"application_support"`, `"tmp"`, `"group"`).
    pub fn query_container(&self, kind: &str, identifier: Option<&str>) -> ContainerInfo {
        let id = identifier.unwrap_or(&self.sandbox.bundle_id).to_string();
        let path = match kind {
            "documents" => self.sandbox.documents.clone(),
            "library" => self.sandbox.library.clone(),
            "preferences" => self.sandbox.preferences.clone(),
            "keychain" => self.sandbox.keychain.clone(),
            "caches" => self.sandbox.caches.clone(),
            "application_support" => self.sandbox.application_support.clone(),
            "tmp" | "temp" => self.sandbox.tmp.clone(),
            "group" | "app_group" => self
                .sandbox
                .root
                .join("AppGroup")
                .join(storage::sanitize_component(&id)),
            _ => self.sandbox.root.clone(),
        };

        ContainerInfo {
            identifier: id,
            kind: kind.to_string(),
            path,
        }
    }
}

impl SystemService for ContainerManagerService {
    fn name(&self) -> &str {
        "com.apple.containermanagerd"
    }

    fn aliases(&self) -> &[&str] {
        &[
            "com.apple.mobile.containermanagerd",
            "com.apple.containermanagerd.system",
        ]
    }

    fn handle_xpc(&self, msg: &XpcMessage) -> Option<XpcMessage> {
        let kind = msg.get_str("kind").unwrap_or("data");
        let identifier = msg.get_str("identifier").or_else(|| msg.get_str("bundle_id"));
        let info = self.query_container(kind, identifier);

        Some(
            XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                .with_field("identifier", info.identifier)
                .with_field("kind", info.kind)
                .with_field("path", info.path.to_string_lossy().into_owned())
                .with_field(
                    "documents",
                    self.sandbox.documents.to_string_lossy().into_owned(),
                )
                .with_field(
                    "library",
                    self.sandbox.library.to_string_lossy().into_owned(),
                )
                .with_field("caches", self.sandbox.caches.to_string_lossy().into_owned())
                .with_field("tmp", self.sandbox.tmp.to_string_lossy().into_owned()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::temp_sandbox;

    #[test]
    fn answers_container_queries_from_sandbox_paths() {
        let sandbox = temp_sandbox("containermanager");
        let svc = ContainerManagerService::new(sandbox.clone());

        let data = svc.query_container("data", None);
        assert_eq!(data.path, sandbox.root);

        let caches = svc.query_container("caches", None);
        assert_eq!(caches.path, sandbox.caches);

        let req = XpcMessage::new(30)
            .with_field("kind", "documents")
            .with_field("bundle_id", "com.example.TestApp");
        let reply = svc.handle_xpc(&req).unwrap();
        assert_eq!(reply.get_bool("ok"), Some(true));
        assert_eq!(
            reply.get_str("path"),
            Some(sandbox.documents.to_string_lossy().as_ref())
        );
    }
}
