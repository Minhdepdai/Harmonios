//! Pure-Rust Vulkan 1.2 backend planning and persistent pipeline cache store
//! for HarmonyOS Maleoon (`hvgr_v200`) devices.

use crate::caps::GpuCapabilities;
use crate::swapchain::{SwapchainConfig, DEFAULT_ACQUIRE_RETRY_MS};
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Magic header identifying HarmoniosLite persistent Vulkan pipeline cache blobs.
pub const PIPELINE_CACHE_MAGIC: &[u8; 8] = b"HMVKPC01";

/// Subdirectory under `<filesDir>` where Vulkan pipeline caches are persisted.
pub const VK_CACHE_DIR: &str = "vk_cache";

/// Filename of the persistent Maleoon Vulkan pipeline cache blob.
pub const PIPELINE_CACHE_FILE: &str = "lite_pipeline.bin";

/// Fixed binary header size for `HMVKPC01` (`8 + 4 + 4 + 16 + 8 + 8 = 48` bytes).
pub const PIPELINE_CACHE_HEADER_LEN: usize = 48;

/// Standard Vulkan `VK_KHR_surface` instance extension.
pub const VK_KHR_SURFACE_EXTENSION_NAME: &str = "VK_KHR_surface";

/// HarmonyOS `VK_OHOS_surface` instance extension for `OHNativeWindow`.
pub const VK_OHOS_SURFACE_EXTENSION_NAME: &str = "VK_OHOS_surface";

/// Standard Vulkan `VK_KHR_swapchain` device extension.
pub const VK_KHR_SWAPCHAIN_EXTENSION_NAME: &str = "VK_KHR_swapchain";

/// HarmonyOS `VK_OHOS_external_memory` device extension for `OH_NativeBuffer`.
pub const VK_OHOS_EXTERNAL_MEMORY_EXTENSION_NAME: &str = "VK_OHOS_external_memory";

/// Default triple-buffered swapchain image count for Maleoon displays.
pub const DEFAULT_SWAPCHAIN_IMAGE_COUNT: u32 = 3;

static CACHE_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Hardware and driver identity embedded in `VkPipelineCacheHeaderVersionOne`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PipelineCacheIdentity {
    pub vendor_id: u32,
    pub device_id: u32,
    pub pipeline_cache_uuid: [u8; 16],
}

impl PipelineCacheIdentity {
    /// Returns a representative Maleoon 910 identity for testing and defaults.
    pub const fn maleoon_910(pipeline_cache_uuid: [u8; 16]) -> Self {
        Self {
            vendor_id: 0x19E5, // HiSilicon / Maleoon
            device_id: 0x0910,
            pipeline_cache_uuid,
        }
    }
}

/// Errors produced when reading or validating a persistent pipeline cache blob.
#[derive(Debug)]
pub enum PipelineCacheError {
    Io(io::Error),
    TruncatedHeader {
        actual_bytes: usize,
    },
    InvalidMagic([u8; 8]),
    IdentityMismatch {
        expected: PipelineCacheIdentity,
        actual: PipelineCacheIdentity,
    },
    PayloadLengthMismatch {
        expected: usize,
        actual: usize,
    },
    ChecksumMismatch {
        expected: u64,
        actual: u64,
    },
}

impl fmt::Display for PipelineCacheError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "pipeline cache I/O error: {err}"),
            Self::TruncatedHeader { actual_bytes } => write!(
                f,
                "pipeline cache header truncated: {actual_bytes} bytes < {PIPELINE_CACHE_HEADER_LEN}"
            ),
            Self::InvalidMagic(magic) => {
                write!(f, "invalid pipeline cache magic: {magic:?}")
            }
            Self::IdentityMismatch { expected, actual } => write!(
                f,
                "pipeline cache identity mismatch: expected vendor=0x{:04x} device=0x{:04x}, got vendor=0x{:04x} device=0x{:04x}",
                expected.vendor_id, expected.device_id, actual.vendor_id, actual.device_id
            ),
            Self::PayloadLengthMismatch { expected, actual } => write!(
                f,
                "pipeline cache payload length mismatch: expected {expected} bytes, got {actual}"
            ),
            Self::ChecksumMismatch { expected, actual } => write!(
                f,
                "pipeline cache checksum mismatch: expected 0x{expected:016x}, got 0x{actual:016x}"
            ),
        }
    }
}

impl std::error::Error for PipelineCacheError {}

impl From<io::Error> for PipelineCacheError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

/// Persistent `VkPipelineCache` store backed by `<filesDir>/vk_cache/lite_pipeline.bin`
/// with `HMVKPC01` header validation and atomic rename writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelineCacheStore {
    cache_path: PathBuf,
    identity: PipelineCacheIdentity,
}

impl PipelineCacheStore {
    /// Creates a store targeting `<files_dir>/vk_cache/lite_pipeline.bin`.
    pub fn new(files_dir: impl AsRef<Path>, identity: PipelineCacheIdentity) -> Self {
        let cache_path = files_dir
            .as_ref()
            .join(VK_CACHE_DIR)
            .join(PIPELINE_CACHE_FILE);
        Self {
            cache_path,
            identity,
        }
    }

    /// Returns the full path to `<filesDir>/vk_cache/lite_pipeline.bin`.
    pub fn cache_path(&self) -> &Path {
        &self.cache_path
    }

    /// Returns the expected GPU/driver identity used to validate cache headers.
    pub const fn identity(&self) -> PipelineCacheIdentity {
        self.identity
    }

    /// Encodes `payload` with the `HMVKPC01` header and FNV-1a 64-bit checksum.
    pub fn encode(&self, payload: &[u8]) -> Vec<u8> {
        let checksum = fnv1a_64(payload);
        let mut out = Vec::with_capacity(PIPELINE_CACHE_HEADER_LEN + payload.len());
        out.extend_from_slice(PIPELINE_CACHE_MAGIC);
        out.extend_from_slice(&self.identity.vendor_id.to_le_bytes());
        out.extend_from_slice(&self.identity.device_id.to_le_bytes());
        out.extend_from_slice(&self.identity.pipeline_cache_uuid);
        out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        out.extend_from_slice(&checksum.to_le_bytes());
        out.extend_from_slice(payload);
        out
    }

    /// Validates an encoded `HMVKPC01` buffer and returns the raw `VkPipelineCache` payload.
    pub fn decode_and_validate(&self, bytes: &[u8]) -> Result<Vec<u8>, PipelineCacheError> {
        if bytes.len() < PIPELINE_CACHE_HEADER_LEN {
            return Err(PipelineCacheError::TruncatedHeader {
                actual_bytes: bytes.len(),
            });
        }

        let mut magic = [0u8; 8];
        magic.copy_from_slice(&bytes[0..8]);
        if &magic != PIPELINE_CACHE_MAGIC {
            return Err(PipelineCacheError::InvalidMagic(magic));
        }

        let vendor_id = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        let device_id = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
        let mut uuid = [0u8; 16];
        uuid.copy_from_slice(&bytes[16..32]);

        let actual_identity = PipelineCacheIdentity {
            vendor_id,
            device_id,
            pipeline_cache_uuid: uuid,
        };
        if actual_identity != self.identity {
            return Err(PipelineCacheError::IdentityMismatch {
                expected: self.identity,
                actual: actual_identity,
            });
        }

        let expected_len_u64 = u64::from_le_bytes([
            bytes[32], bytes[33], bytes[34], bytes[35], bytes[36], bytes[37], bytes[38], bytes[39],
        ]);
        let expected_len = usize::try_from(expected_len_u64).unwrap_or(usize::MAX);
        let payload = &bytes[PIPELINE_CACHE_HEADER_LEN..];
        if payload.len() != expected_len {
            return Err(PipelineCacheError::PayloadLengthMismatch {
                expected: expected_len,
                actual: payload.len(),
            });
        }

        let expected_checksum = u64::from_le_bytes([
            bytes[40], bytes[41], bytes[42], bytes[43], bytes[44], bytes[45], bytes[46], bytes[47],
        ]);
        let actual_checksum = fnv1a_64(payload);
        if actual_checksum != expected_checksum {
            return Err(PipelineCacheError::ChecksumMismatch {
                expected: expected_checksum,
                actual: actual_checksum,
            });
        }

        Ok(payload.to_vec())
    }

    /// Loads and validates the persisted `VkPipelineCache` blob.
    ///
    /// Returns `Ok(None)` if the cache file does not exist yet.
    pub fn load(&self) -> Result<Option<Vec<u8>>, PipelineCacheError> {
        match fs::read(&self.cache_path) {
            Ok(bytes) => self.decode_and_validate(&bytes).map(Some),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(PipelineCacheError::Io(err)),
        }
    }

    /// Loads the persisted `VkPipelineCache` blob, falling back to an empty `Vec`
    /// if the file is missing, unreadable, or fails header/checksum validation.
    pub fn load_or_empty(&self) -> Vec<u8> {
        self.load().ok().flatten().unwrap_or_default()
    }

    /// Persists `blob` to `<filesDir>/vk_cache/lite_pipeline.bin` via a sibling
    /// temp file, `sync_all`, and atomic rename.
    pub fn save(&self, blob: &[u8]) -> Result<(), PipelineCacheError> {
        let encoded = self.encode(blob);
        write_atomic(&self.cache_path, &encoded)?;
        Ok(())
    }

    /// Removes the persisted cache file if present.
    pub fn clear(&self) -> io::Result<()> {
        match fs::remove_file(&self.cache_path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err),
        }
    }
}

/// HarmonyOS `OHNativeWindow` surface specification mapped to `VK_OHOS_surface`
/// and `VK_OHOS_external_memory` (`OH_NativeBuffer`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeSurfaceSpec {
    /// Opaque `OHNativeWindow*` handle (`0` when running headless/unbound).
    pub native_window_handle: u64,
    /// Native surface width in physical pixels.
    pub native_width: u32,
    /// Native surface height in physical pixels.
    pub native_height: u32,
    /// Retry delay in milliseconds for `vkAcquireNextImageKHR` (default `1`).
    pub acquire_retry_ms: u32,
    /// Eagerly initialize `VkDevice` before large guest allocations (default `true`).
    pub eager_vk_device_init: bool,
    /// Enable `VK_OHOS_external_memory` for zero-copy `OH_NativeBuffer` import.
    pub use_oh_native_buffer: bool,
}

impl NativeSurfaceSpec {
    /// Creates a `NativeSurfaceSpec` with HarmonyOS Maleoon defaults
    /// (`acquire_retry_ms = 1`, `eager_vk_device_init = true`, `OH_NativeBuffer` enabled).
    pub const fn new(native_window_handle: u64, native_width: u32, native_height: u32) -> Self {
        Self {
            native_window_handle,
            native_width,
            native_height,
            acquire_retry_ms: DEFAULT_ACQUIRE_RETRY_MS,
            eager_vk_device_init: true,
            use_oh_native_buffer: true,
        }
    }

    /// Required Vulkan instance extensions for HarmonyOS native surfaces.
    pub fn required_instance_extensions(&self) -> Vec<&'static str> {
        vec![
            VK_KHR_SURFACE_EXTENSION_NAME,
            VK_OHOS_SURFACE_EXTENSION_NAME,
        ]
    }

    /// Required Vulkan device extensions for swapchain and `OH_NativeBuffer` import.
    pub fn required_device_extensions(&self) -> Vec<&'static str> {
        let mut exts = vec![VK_KHR_SWAPCHAIN_EXTENSION_NAME];
        if self.use_oh_native_buffer {
            exts.push(VK_OHOS_EXTERNAL_MEMORY_EXTENSION_NAME);
        }
        exts
    }
}

/// Concrete Vulkan swapchain and device initialization plan derived from
/// [`NativeSurfaceSpec`], [`SwapchainConfig`], and [`GpuCapabilities`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VkSwapchainPlan {
    pub native_window_handle: u64,
    pub render_extent: (u32, u32),
    pub image_count: u32,
    pub acquire_retry_ms: u32,
    pub eager_vk_device_init: bool,
    pub use_oh_native_buffer: bool,
    pub use_lazily_allocated_depth: bool,
    pub use_imageless_framebuffer: bool,
    pub instance_extensions: Vec<&'static str>,
    pub device_extensions: Vec<&'static str>,
}

impl VkSwapchainPlan {
    /// Builds a [`VkSwapchainPlan`] using the surface, swapchain policy, and GPU capabilities.
    pub fn from_surface(
        surface: NativeSurfaceSpec,
        config: SwapchainConfig,
        caps: GpuCapabilities,
    ) -> Self {
        let render_extent = config.clamp_render_extent(surface.native_width, surface.native_height);
        Self {
            native_window_handle: surface.native_window_handle,
            render_extent,
            image_count: DEFAULT_SWAPCHAIN_IMAGE_COUNT,
            acquire_retry_ms: surface.acquire_retry_ms.max(config.acquire_retry_ms),
            eager_vk_device_init: surface.eager_vk_device_init && config.eager_vk_device_init,
            use_oh_native_buffer: surface.use_oh_native_buffer,
            use_lazily_allocated_depth: caps.supports_memoryless(),
            use_imageless_framebuffer: caps.has_imageless_framebuffer,
            instance_extensions: surface.required_instance_extensions(),
            device_extensions: surface.required_device_extensions(),
        }
    }

    /// Builds a [`VkSwapchainPlan`] using Maleoon default [`SwapchainConfig`] and [`GpuCapabilities`].
    pub fn maleoon_default(surface: NativeSurfaceSpec) -> Self {
        Self::from_surface(surface, SwapchainConfig::default(), GpuCapabilities::default())
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0100_0000_01b3;
    let mut hash = OFFSET_BASIS;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let seq = CACHE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("lite_pipeline.bin");
    let tmp_path = path.with_file_name(format!(".{file_name}.tmp.{pid}.{seq}"));

    {
        let mut file = fs::File::create(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }

    match fs::rename(&tmp_path, path) {
        Ok(()) => Ok(()),
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_files_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "harmonios_vk_backend_{tag}_{}_{}",
            std::process::id(),
            nanos
        ))
    }

    fn test_identity() -> PipelineCacheIdentity {
        PipelineCacheIdentity::maleoon_910([
            0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80, 0x90, 0xa0, 0xb0, 0xc0, 0xd0, 0xe0,
            0xf0, 0x01,
        ])
    }

    #[test]
    fn pipeline_cache_persistence_roundtrip() {
        let files_dir = temp_files_dir("roundtrip");
        let store = PipelineCacheStore::new(&files_dir, test_identity());
        assert_eq!(
            store.cache_path(),
            files_dir.join("vk_cache").join("lite_pipeline.bin")
        );
        assert_eq!(store.load().unwrap(), None);

        let blob = b"\x01\x02\x03\x04maleoon-shader-cache-payload";
        store.save(blob).unwrap();

        let loaded = store.load().unwrap().expect("expected cached blob");
        assert_eq!(loaded, blob);

        // Overwrite with a new blob via atomic rename.
        let updated_blob = b"updated-maleoon-pipeline-v2";
        store.save(updated_blob).unwrap();
        assert_eq!(store.load_or_empty(), updated_blob);

        store.clear().unwrap();
        assert_eq!(store.load().unwrap(), None);
        let _ = fs::remove_dir_all(&files_dir);
    }

    #[test]
    fn pipeline_cache_header_validation_rejects_identity_mismatch() {
        let files_dir = temp_files_dir("identity_mismatch");
        let id_a = test_identity();
        let mut id_b = id_a;
        id_b.device_id = 0x0920;

        let store_a = PipelineCacheStore::new(&files_dir, id_a);
        store_a.save(b"pipeline-data").unwrap();

        let store_b = PipelineCacheStore::new(&files_dir, id_b);
        let err = store_b.load().unwrap_err();
        assert!(matches!(err, PipelineCacheError::IdentityMismatch { .. }));
        assert!(store_b.load_or_empty().is_empty());

        let mut id_c = id_a;
        id_c.pipeline_cache_uuid[15] ^= 0xff;
        let store_c = PipelineCacheStore::new(&files_dir, id_c);
        assert!(matches!(
            store_c.load().unwrap_err(),
            PipelineCacheError::IdentityMismatch { .. }
        ));

        let _ = fs::remove_dir_all(&files_dir);
    }

    #[test]
    fn pipeline_cache_rejects_corrupt_magic_truncated_and_checksum() {
        let files_dir = temp_files_dir("corrupt");
        let store = PipelineCacheStore::new(&files_dir, test_identity());
        fs::create_dir_all(store.cache_path().parent().unwrap()).unwrap();

        // 1. Truncated header
        fs::write(store.cache_path(), b"HMVKPC01").unwrap();
        assert!(matches!(
            store.load().unwrap_err(),
            PipelineCacheError::TruncatedHeader { actual_bytes: 8 }
        ));

        // 2. Invalid magic
        let mut bad_magic = store.encode(b"payload");
        bad_magic[0] = b'X';
        fs::write(store.cache_path(), &bad_magic).unwrap();
        assert!(matches!(
            store.load().unwrap_err(),
            PipelineCacheError::InvalidMagic(_)
        ));

        // 3. Truncated payload (length mismatch)
        let mut truncated_payload = store.encode(b"payload");
        truncated_payload.pop();
        fs::write(store.cache_path(), &truncated_payload).unwrap();
        assert!(matches!(
            store.load().unwrap_err(),
            PipelineCacheError::PayloadLengthMismatch {
                expected: 7,
                actual: 6
            }
        ));

        // 4. Bit-flip in payload (checksum mismatch)
        let mut flipped = store.encode(b"payload");
        let last = flipped.len() - 1;
        flipped[last] ^= 0x01;
        fs::write(store.cache_path(), &flipped).unwrap();
        assert!(matches!(
            store.load().unwrap_err(),
            PipelineCacheError::ChecksumMismatch { .. }
        ));
        assert!(store.load_or_empty().is_empty());

        let _ = fs::remove_dir_all(&files_dir);
    }

    #[test]
    fn native_surface_and_swapchain_plan_enforce_maleoon_defaults() {
        let surface = NativeSurfaceSpec::new(0xDEAD_BEEF, 1080, 2340);
        assert_eq!(surface.acquire_retry_ms, 1);
        assert!(surface.eager_vk_device_init);
        assert!(surface.use_oh_native_buffer);

        let plan = VkSwapchainPlan::maleoon_default(surface);
        assert_eq!(plan.native_window_handle, 0xDEAD_BEEF);
        assert_eq!(plan.render_extent, (670, 1451));
        assert_eq!(plan.image_count, 3);
        assert_eq!(plan.acquire_retry_ms, 1);
        assert!(plan.eager_vk_device_init);
        assert!(plan.use_oh_native_buffer);
        assert!(plan.use_lazily_allocated_depth);
        assert!(plan.use_imageless_framebuffer);
        assert_eq!(
            plan.instance_extensions,
            vec!["VK_KHR_surface", "VK_OHOS_surface"]
        );
        assert_eq!(
            plan.device_extensions,
            vec!["VK_KHR_swapchain", "VK_OHOS_external_memory"]
        );
    }
}
