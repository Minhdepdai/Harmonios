//! GPU capability detection, partial-eviction pipeline caches, and swapchain
//! configuration tuned for HarmonyOS Maleoon Vulkan 1.2 GPUs.

pub mod caps;
pub mod frame_schedule;
pub mod pipeline_cache;
pub mod swapchain;
pub mod vk_backend;

pub use caps::{GpuCapabilities, MaleoonCaps};
pub use frame_schedule::{FrameSchedule, FrameScheduleStats, SETTLE_REPAINTS, TOUCH_REPAINTS};
pub use pipeline_cache::{
    ComputePipelineCache, FunctionCache, FunctionEntry, RenderPipelineCache, ShaderStage,
    COMPUTE_PIPELINE_CACHE_CAP, COMPUTE_PIPELINE_EVICT_COUNT, RENDER_PIPELINE_CACHE_CAP,
    RENDER_PIPELINE_EVICT_COUNT,
};
pub use swapchain::{
    SwapchainConfig, DEFAULT_ACQUIRE_RETRY_MS, DEFAULT_MIN_HEIGHT, DEFAULT_MIN_WIDTH,
    DEFAULT_RENDER_SCALE,
};
pub use vk_backend::{
    NativeSurfaceSpec, PipelineCacheError, PipelineCacheIdentity, PipelineCacheStore,
    VkSwapchainPlan, PIPELINE_CACHE_FILE, PIPELINE_CACHE_MAGIC, VK_CACHE_DIR,
    VK_KHR_SURFACE_EXTENSION_NAME, VK_KHR_SWAPCHAIN_EXTENSION_NAME,
    VK_OHOS_EXTERNAL_MEMORY_EXTENSION_NAME, VK_OHOS_SURFACE_EXTENSION_NAME,
};
