use super::system_service::{MachServiceResult, SystemService, XpcMessage};
use crate::darwin::Process;
use crate::xpc::{
    Value, XpcDecoder, XpcDictValueBuilder, XpcEncoder, XpcReplyBuilder, XPC_TYPE_DICTIONARY,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

pub const FRONTBOARD_SERVICE_NAMES: &[&str] = &[
    "com.apple.frontboard.workspace-service",
    "com.apple.frontboard.systemappservices",
    "com.apple.frontboard.*",
];

const DEFAULT_SCENE_ID: &str = "sceneID:main";
const FALLBACK_WIDTH: f64 = 1179.0;
const FALLBACK_HEIGHT: f64 = 2556.0;
const FALLBACK_SCALE: f64 = 3.0;
const DEFAULT_ORIENTATION: i64 = 1;
const DEFAULT_LEVEL: f64 = 0.0;

fn process_display_metrics(process: &Process) -> (f64, f64, f64) {
    if process.display_width > 0 && process.display_height > 0 {
        let scale = if process.display_scale.is_finite() && process.display_scale > 0.0 {
            f64::from(process.display_scale)
        } else {
            FALLBACK_SCALE
        };
        (
            f64::from(process.display_width),
            f64::from(process.display_height),
            scale,
        )
    } else {
        (FALLBACK_WIDTH, FALLBACK_HEIGHT, FALLBACK_SCALE)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SceneRecord {
    pub scene_id: String,
    pub width: f64,
    pub height: f64,
    pub scale: f64,
    pub interface_orientation: i64,
    pub foreground: bool,
    pub level: f64,
    pub transaction_token: u64,
}

impl SceneRecord {
    fn new(
        scene_id: String,
        width: f64,
        height: f64,
        scale: f64,
        transaction_token: u64,
    ) -> Self {
        Self {
            scene_id,
            width,
            height,
            scale,
            interface_orientation: DEFAULT_ORIENTATION,
            foreground: true,
            level: DEFAULT_LEVEL,
            transaction_token,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BsXpcSelector {
    CreateScene,
    UpdateWithSettingsDiff,
    RequestScene,
    SendActions,
    Other,
}

impl BsXpcSelector {
    fn parse(selector: &str) -> Self {
        if selector == "createSceneWithIdentity:parameters:transitionContext:completion:"
            || selector.contains("createScene")
        {
            Self::CreateScene
        } else if selector == "sceneID:updateWithSettingsDiff:transitionContext:completion:"
            || selector.contains("updateWithSettingsDiff")
        {
            Self::UpdateWithSettingsDiff
        } else if selector == "requestSceneWithOptions:completion:"
            || selector.contains("requestScene")
        {
            Self::RequestScene
        } else if selector == "sceneID:sendActions:toExtension:completion:"
            || selector.contains("sendActions")
        {
            Self::SendActions
        } else {
            Self::Other
        }
    }
}

#[derive(Debug, Default)]
struct ScenePatch {
    scene_id: Option<String>,
    width: Option<f64>,
    height: Option<f64>,
    scale: Option<f64>,
    interface_orientation: Option<i64>,
    foreground: Option<bool>,
    level: Option<f64>,
}

/// Full FrontBoard daemon service (`com.apple.frontboard.workspace-service`,
/// `com.apple.frontboard.systemappservices`, `com.apple.frontboard.*`)
/// maintaining an in-memory workspace and scene registry over `bsxpc`.
#[derive(Debug)]
pub struct FrontBoardDaemonService {
    port: AtomicU32,
    calls: AtomicUsize,
    next_token: AtomicU64,
    scenes: Mutex<HashMap<String, SceneRecord>>,
}

impl Default for FrontBoardDaemonService {
    fn default() -> Self {
        Self::new()
    }
}

impl FrontBoardDaemonService {
    pub fn new() -> Self {
        Self {
            port: AtomicU32::new(0),
            calls: AtomicUsize::new(0),
            next_token: AtomicU64::new(1),
            scenes: Mutex::new(HashMap::new()),
        }
    }

    pub fn handles_service_name(name: &str) -> bool {
        name == "com.apple.frontboard.workspace-service"
            || name == "com.apple.frontboard.systemappservices"
            || name.starts_with("com.apple.frontboard.")
    }

    pub fn scene(&self, scene_id: &str) -> Option<SceneRecord> {
        self.scenes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(scene_id)
            .cloned()
    }

    pub fn scene_count(&self) -> usize {
        self.scenes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    fn is_bsxpc(payload: &[u8]) -> bool {
        let Some(root) = XpcDecoder::parse_root(payload) else {
            return false;
        };
        XpcDecoder::dictionary_get(root, b"bsxpc_SEL").is_some()
            || XpcDecoder::dictionary_get(root, b"bsxpc_CID").is_some()
    }

    fn allocate_token(&self) -> u64 {
        self.next_token.fetch_add(1, Ordering::Relaxed)
    }

    fn extract_cid(root: Value<'_>) -> Option<i64> {
        let val = XpcDecoder::dictionary_get(root, b"bsxpc_CID")?;
        XpcDecoder::int64(val).or_else(|| XpcDecoder::uint64(val).map(|u| u as i64))
    }

    fn extract_double_field(dict: Value<'_>, key: &[u8]) -> Option<f64> {
        let val = XpcDecoder::dictionary_get(dict, key)?;
        XpcDecoder::double(val)
            .or_else(|| XpcDecoder::int64(val).map(|v| v as f64))
            .or_else(|| XpcDecoder::uint64(val).map(|v| v as f64))
    }

    fn extract_i64_field(dict: Value<'_>, key: &[u8]) -> Option<i64> {
        let val = XpcDecoder::dictionary_get(dict, key)?;
        XpcDecoder::int64(val).or_else(|| XpcDecoder::uint64(val).map(|v| v as i64))
    }

    fn extract_string_field<'a>(dict: Value<'a>, key: &[u8]) -> Option<&'a str> {
        let val = XpcDecoder::dictionary_get(dict, key)?;
        XpcDecoder::string(val)
    }

    fn extract_bool_field(dict: Value<'_>, key: &[u8]) -> Option<bool> {
        let val = XpcDecoder::dictionary_get(dict, key)?;
        XpcDecoder::bool_val(val)
    }

    fn apply_dict_patch(dict: Value<'_>, patch: &mut ScenePatch) {
        if patch.scene_id.is_none() {
            if let Some(id) = Self::extract_string_field(dict, b"sceneID")
                .or_else(|| Self::extract_string_field(dict, b"identifier"))
            {
                if !id.is_empty() {
                    patch.scene_id = Some(id.to_string());
                }
            }
        }
        if patch.width.is_none() {
            patch.width = Self::extract_double_field(dict, b"width");
        }
        if patch.height.is_none() {
            patch.height = Self::extract_double_field(dict, b"height");
        }
        if patch.scale.is_none() {
            patch.scale = Self::extract_double_field(dict, b"scale");
        }
        if patch.interface_orientation.is_none() {
            patch.interface_orientation = Self::extract_i64_field(dict, b"interfaceOrientation");
        }
        if patch.foreground.is_none() {
            patch.foreground = Self::extract_bool_field(dict, b"foreground");
        }
        if patch.level.is_none() {
            patch.level = Self::extract_double_field(dict, b"level");
        }
        if let Some(frame) = XpcDecoder::dictionary_get(dict, b"frame") {
            if frame.kind == XPC_TYPE_DICTIONARY {
                if patch.width.is_none() {
                    patch.width = Self::extract_double_field(frame, b"width");
                }
                if patch.height.is_none() {
                    patch.height = Self::extract_double_field(frame, b"height");
                }
            }
        }
    }

    fn extract_patch(root: Value<'_>) -> ScenePatch {
        let mut patch = ScenePatch::default();
        if let Some(bsxpc_0) = XpcDecoder::dictionary_get(root, b"bsxpc_0") {
            if bsxpc_0.kind == XPC_TYPE_DICTIONARY {
                Self::apply_dict_patch(bsxpc_0, &mut patch);
                for nested_key in [b"settings".as_slice(), b"parameters".as_slice(), b"identity".as_slice()] {
                    if let Some(nested) = XpcDecoder::dictionary_get(bsxpc_0, nested_key) {
                        if nested.kind == XPC_TYPE_DICTIONARY {
                            Self::apply_dict_patch(nested, &mut patch);
                        }
                    }
                }
            } else if let Some(s) = XpcDecoder::string(bsxpc_0) {
                if !s.is_empty() {
                    patch.scene_id = Some(s.to_string());
                }
            }
        }
        Self::apply_dict_patch(root, &mut patch);
        patch
    }

    fn upsert_scene(&self, patch: ScenePatch, process: &Process) -> SceneRecord {
        let token = self.allocate_token();
        let (default_width, default_height, default_scale) = process_display_metrics(process);
        let scene_id = patch
            .scene_id
            .unwrap_or_else(|| DEFAULT_SCENE_ID.to_string());
        let mut guard = self
            .scenes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let record = guard.entry(scene_id.clone()).or_insert_with(|| {
            SceneRecord::new(scene_id, default_width, default_height, default_scale, token)
        });
        if let Some(w) = patch.width {
            record.width = w;
        }
        if let Some(h) = patch.height {
            record.height = h;
        }
        if let Some(s) = patch.scale {
            record.scale = s;
        }
        if let Some(o) = patch.interface_orientation {
            record.interface_orientation = o;
        }
        if let Some(fg) = patch.foreground {
            record.foreground = fg;
        }
        if let Some(lvl) = patch.level {
            record.level = lvl;
        }
        record.transaction_token = token;
        record.clone()
    }

    fn build_scene_reply(
        reply_buf: &mut [u8],
        reply_port: u32,
        cid: i64,
        record: &SceneRecord,
        include_frame: bool,
    ) -> Option<usize> {
        let mut bsxpc0_buf = [0u8; 512];
        let mut d0 = XpcDictValueBuilder::new(&mut bsxpc0_buf)?;
        d0.put_string(b"sceneID", record.scene_id.as_bytes())?;
        if include_frame {
            let mut frame_buf = [0u8; 160];
            let mut frame = XpcDictValueBuilder::new(&mut frame_buf)?;
            frame.put_double(b"x", 0.0)?;
            frame.put_double(b"y", 0.0)?;
            frame.put_double(b"width", record.width)?;
            frame.put_double(b"height", record.height)?;
            let frame_len = frame.finish();
            d0.put_raw_value(b"frame", &frame_buf[..frame_len])?;
            d0.put_double(b"scale", record.scale)?;
            d0.put_double(b"level", record.level)?;
        }
        d0.put_int64(b"interfaceOrientation", record.interface_orientation)?;
        d0.put_bool(b"foreground", record.foreground)?;
        d0.put_uint64(b"transactionToken", record.transaction_token)?;
        let d0_len = d0.finish();

        let mut b = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
        b.put_int64(b"bsxpc_CID", cid)?;
        b.put_bool(b"bsxpc_CIDr", true)?;
        b.put_raw_value(b"bsxpc_0", &bsxpc0_buf[..d0_len])?;
        b.finish()
    }

    fn build_ack_reply(reply_buf: &mut [u8], reply_port: u32, cid: i64) -> Option<usize> {
        let mut b = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
        b.put_int64(b"bsxpc_CID", cid)?;
        b.put_bool(b"bsxpc_CIDr", true)?;
        b.put_empty_dict(b"bsxpc_0")?;
        b.finish()
    }
}

impl SystemService for FrontBoardDaemonService {
    fn name(&self) -> &'static str {
        "com.apple.frontboard.workspace-service"
    }

    fn bootstrap_port(&self, process: &Process) -> Option<u32> {
        let existing = self.port.load(Ordering::Acquire);
        if existing != 0 && process.ports.has_receive(existing) {
            return Some(existing);
        }
        let candidate = process.ports.construct(0x10).ok()?;
        match self
            .port
            .compare_exchange(existing, candidate, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => Some(candidate),
            Err(existing) => {
                process.ports.discard_unpublished(candidate);
                (existing != 0 && process.ports.has_receive(existing)).then_some(existing)
            }
        }
    }

    fn handle_mach(
        &self,
        request: &[u8],
        remote_dest: u32,
        _process: &Process,
        _reply_buf: &mut [u8],
    ) -> Option<MachServiceResult> {
        let port = self.port.load(Ordering::Acquire);
        if port == 0 || port != remote_dest || request.len() < 24 {
            return None;
        }
        let reply_port = u32::from_le_bytes(request[12..16].try_into().ok()?);
        if reply_port == 0 {
            Some(MachServiceResult::Accepted)
        } else {
            None
        }
    }

    fn can_handle_xpc(
        &self,
        payload: &[u8],
        remote_dest: u32,
        _process: &Process,
        connections: &[u32],
    ) -> bool {
        let port = self.port.load(Ordering::Acquire);
        (port != 0 && port == remote_dest)
            || (connections.contains(&remote_dest) && Self::is_bsxpc(payload))
    }

    fn handle_xpc(
        &self,
        payload: &[u8],
        reply_port: u32,
        _remote_dest: u32,
        process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        let _call = self.calls.fetch_add(1, Ordering::Relaxed);
        let Some(root) = XpcDecoder::parse_root(payload) else {
            return Some(XpcEncoder::build_connection_invalid_reply(
                reply_buf, reply_port,
            ));
        };

        let sel_str = XpcDecoder::dictionary_get(root, b"bsxpc_SEL").and_then(XpcDecoder::string);
        let cid = Self::extract_cid(root);

        if sel_str.is_none() && cid.is_none() {
            return Some(XpcEncoder::build_connection_invalid_reply(
                reply_buf, reply_port,
            ));
        }

        let cid_val = cid.unwrap_or(0);
        let reply_len = match sel_str.map(BsXpcSelector::parse) {
            Some(BsXpcSelector::CreateScene) | Some(BsXpcSelector::RequestScene) => {
                let patch = Self::extract_patch(root);
                let record = self.upsert_scene(patch, process);
                Self::build_scene_reply(reply_buf, reply_port, cid_val, &record, true)
            }
            Some(BsXpcSelector::UpdateWithSettingsDiff) => {
                let patch = Self::extract_patch(root);
                let record = self.upsert_scene(patch, process);
                Self::build_scene_reply(reply_buf, reply_port, cid_val, &record, false)
            }
            Some(BsXpcSelector::SendActions) | Some(BsXpcSelector::Other) | None => {
                Self::build_ack_reply(reply_buf, reply_port, cid_val)
            }
        };

        reply_len.or_else(|| {
            Some(XpcEncoder::build_connection_invalid_reply(
                reply_buf, reply_port,
            ))
        })
    }

    fn handle(&self, _request: &XpcMessage) -> Option<XpcMessage> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xpc::XpcReplyBuilder;

    fn build_xpc_payload<F>(fill: F) -> Vec<u8>
    where
        F: FnOnce(&mut XpcReplyBuilder<'_>),
    {
        let mut buf = [0u8; 1024];
        let mut b = XpcReplyBuilder::new_simple(&mut buf, 0x10).expect("builder");
        fill(&mut b);
        let len = b.finish().expect("finish");
        buf[24..len].to_vec()
    }

    #[test]
    fn create_scene_registers_state_and_returns_scene_dict() {
        let svc = FrontBoardDaemonService::new();
        let proc = Process::new(10, 1, 10);

        let mut d0_buf = [0u8; 256];
        let mut d0 = XpcDictValueBuilder::new(&mut d0_buf).expect("d0");
        d0.put_string(b"sceneID", b"sceneID:com.example.app-default")
            .expect("sceneID");
        d0.put_double(b"width", 1179.0).expect("width");
        d0.put_double(b"height", 2556.0).expect("height");
        d0.put_double(b"scale", 3.0).expect("scale");
        let d0_len = d0.finish();

        let payload = build_xpc_payload(|b| {
            b.put_string(
                b"bsxpc_SEL",
                b"createSceneWithIdentity:parameters:transitionContext:completion:",
            )
            .expect("sel");
            b.put_int64(b"bsxpc_CID", 42).expect("cid");
            b.put_raw_value(b"bsxpc_0", &d0_buf[..d0_len])
                .expect("bsxpc_0");
        });

        let mut reply = [0u8; 1024];
        let len = svc
            .handle_xpc(&payload, 0x20, 0x30, &proc, &mut reply)
            .expect("reply len");

        let root = XpcDecoder::parse_root(&reply[24..len]).expect("parse reply");
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(root, b"bsxpc_CID").unwrap()),
            Some(42)
        );
        assert_eq!(
            XpcDecoder::bool_val(XpcDecoder::dictionary_get(root, b"bsxpc_CIDr").unwrap()),
            Some(true)
        );

        let bsxpc_0 = XpcDecoder::dictionary_get(root, b"bsxpc_0").expect("bsxpc_0");
        assert_eq!(
            XpcDecoder::string(XpcDecoder::dictionary_get(bsxpc_0, b"sceneID").unwrap()),
            Some("sceneID:com.example.app-default")
        );
        assert_eq!(
            XpcDecoder::int64(
                XpcDecoder::dictionary_get(bsxpc_0, b"interfaceOrientation").unwrap()
            ),
            Some(1)
        );
        assert_eq!(
            XpcDecoder::bool_val(XpcDecoder::dictionary_get(bsxpc_0, b"foreground").unwrap()),
            Some(true)
        );
        assert_eq!(
            XpcDecoder::uint64(XpcDecoder::dictionary_get(bsxpc_0, b"transactionToken").unwrap()),
            Some(1)
        );

        let frame = XpcDecoder::dictionary_get(bsxpc_0, b"frame").expect("frame");
        assert_eq!(
            XpcDecoder::double(XpcDecoder::dictionary_get(frame, b"width").unwrap()),
            Some(1179.0)
        );
        assert_eq!(
            XpcDecoder::double(XpcDecoder::dictionary_get(frame, b"height").unwrap()),
            Some(2556.0)
        );

        let stored = svc
            .scene("sceneID:com.example.app-default")
            .expect("stored scene");
        assert_eq!(stored.width, 1179.0);
        assert_eq!(stored.height, 2556.0);
        assert_eq!(stored.scale, 3.0);
        assert_eq!(stored.transaction_token, 1);
    }

    #[test]
    fn update_with_settings_diff_updates_scene_and_advances_token() {
        let svc = FrontBoardDaemonService::new();
        let proc = Process::new(10, 1, 10);

        let create_payload = build_xpc_payload(|b| {
            b.put_string(
                b"bsxpc_SEL",
                b"createSceneWithIdentity:parameters:transitionContext:completion:",
            )
            .expect("sel");
            b.put_int64(b"bsxpc_CID", 1).expect("cid");
            b.put_string(b"sceneID", b"sceneID:main").expect("sceneID");
        });
        let mut reply = [0u8; 1024];
        svc.handle_xpc(&create_payload, 0x20, 0x30, &proc, &mut reply)
            .expect("create reply");

        let mut diff_buf = [0u8; 256];
        let mut diff = XpcDictValueBuilder::new(&mut diff_buf).expect("diff");
        diff.put_string(b"sceneID", b"sceneID:main").expect("sceneID");
        diff.put_int64(b"interfaceOrientation", 3)
            .expect("orientation");
        diff.put_bool(b"foreground", false).expect("foreground");
        diff.put_double(b"level", 2.0).expect("level");
        let diff_len = diff.finish();

        let update_payload = build_xpc_payload(|b| {
            b.put_string(
                b"bsxpc_SEL",
                b"sceneID:updateWithSettingsDiff:transitionContext:completion:",
            )
            .expect("sel");
            b.put_int64(b"bsxpc_CID", 2).expect("cid");
            b.put_raw_value(b"bsxpc_0", &diff_buf[..diff_len])
                .expect("bsxpc_0");
        });

        let len = svc
            .handle_xpc(&update_payload, 0x20, 0x30, &proc, &mut reply)
            .expect("update reply");
        let root = XpcDecoder::parse_root(&reply[24..len]).expect("parse update reply");
        assert_eq!(
            XpcDecoder::bool_val(XpcDecoder::dictionary_get(root, b"bsxpc_CIDr").unwrap()),
            Some(true)
        );
        let bsxpc_0 = XpcDecoder::dictionary_get(root, b"bsxpc_0").expect("bsxpc_0");
        assert_eq!(
            XpcDecoder::uint64(XpcDecoder::dictionary_get(bsxpc_0, b"transactionToken").unwrap()),
            Some(2)
        );

        let stored = svc.scene("sceneID:main").expect("stored");
        assert_eq!(stored.interface_orientation, 3);
        assert!(!stored.foreground);
        assert_eq!(stored.level, 2.0);
        assert_eq!(stored.transaction_token, 2);
    }

    #[test]
    fn request_scene_send_actions_and_handshake_ack_cleanly() {
        let svc = FrontBoardDaemonService::new();
        let proc = Process::new(10, 1, 10);
        let mut reply = [0u8; 512];

        for (cid, sel) in [
            (7, Some("requestSceneWithOptions:completion:")),
            (8, Some("sceneID:sendActions:toExtension:completion:")),
            (9, None),
        ] {
            let payload = build_xpc_payload(|b| {
                if let Some(s) = sel {
                    b.put_string(b"bsxpc_SEL", s.as_bytes()).expect("sel");
                }
                b.put_int64(b"bsxpc_CID", cid).expect("cid");
            });
            let len = svc
                .handle_xpc(&payload, 0x20, 0x30, &proc, &mut reply)
                .expect("ack reply");
            let root = XpcDecoder::parse_root(&reply[24..len]).expect("parse ack");
            assert_eq!(
                XpcDecoder::int64(XpcDecoder::dictionary_get(root, b"bsxpc_CID").unwrap()),
                Some(cid)
            );
            assert_eq!(
                XpcDecoder::bool_val(XpcDecoder::dictionary_get(root, b"bsxpc_CIDr").unwrap()),
                Some(true)
            );
            assert!(XpcDecoder::dictionary_get(root, b"bsxpc_0").is_some());
        }
    }

    #[test]
    fn non_bsxpc_payload_returns_connection_invalid() {
        let svc = FrontBoardDaemonService::new();
        let proc = Process::new(10, 1, 10);
        let mut reply = [0u8; 512];

        let non_bsxpc = build_xpc_payload(|b| {
            b.put_string(b"unrelated_key", b"value").expect("key");
        });
        let len = svc
            .handle_xpc(&non_bsxpc, 0x20, 0x30, &proc, &mut reply)
            .expect("invalid reply");
        let root = XpcDecoder::parse_root(&reply[24..len]).expect("parse invalid");
        assert_eq!(
            XpcDecoder::string(
                XpcDecoder::dictionary_get(root, b"XPCErrorDescription").unwrap()
            ),
            Some("Connection invalid")
        );

        let corrupt_len = svc
            .handle_xpc(b"not-xpc", 0x20, 0x30, &proc, &mut reply)
            .expect("corrupt reply");
        let corrupt_root = XpcDecoder::parse_root(&reply[24..corrupt_len]).expect("parse corrupt");
        assert_eq!(
            XpcDecoder::string(
                XpcDecoder::dictionary_get(corrupt_root, b"XPCErrorDescription").unwrap()
            ),
            Some("Connection invalid")
        );
    }

    #[test]
    fn create_scene_uses_process_display_dimensions_when_unpatched() {
        let svc = FrontBoardDaemonService::new();
        let mut proc = Process::new(10, 1, 10);
        proc.display_width = 1206;
        proc.display_height = 2622;
        proc.display_scale = 3.0;

        let payload = build_xpc_payload(|b| {
            b.put_string(
                b"bsxpc_SEL",
                b"createSceneWithIdentity:parameters:transitionContext:completion:",
            )
            .expect("sel");
            b.put_int64(b"bsxpc_CID", 11).expect("cid");
            b.put_string(b"sceneID", b"sceneID:display-test")
                .expect("sceneID");
        });

        let mut reply = [0u8; 1024];
        let len = svc
            .handle_xpc(&payload, 0x20, 0x30, &proc, &mut reply)
            .expect("reply");
        let root = XpcDecoder::parse_root(&reply[24..len]).expect("parse");
        let bsxpc_0 = XpcDecoder::dictionary_get(root, b"bsxpc_0").expect("bsxpc_0");
        let frame = XpcDecoder::dictionary_get(bsxpc_0, b"frame").expect("frame");
        assert_eq!(
            XpcDecoder::double(XpcDecoder::dictionary_get(frame, b"width").unwrap()),
            Some(1206.0)
        );
        assert_eq!(
            XpcDecoder::double(XpcDecoder::dictionary_get(frame, b"height").unwrap()),
            Some(2622.0)
        );
        assert_eq!(
            XpcDecoder::double(XpcDecoder::dictionary_get(bsxpc_0, b"scale").unwrap()),
            Some(3.0)
        );
    }
}
