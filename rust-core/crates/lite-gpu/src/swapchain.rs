//! Swapchain configuration tuned for HarmonyOS Maleoon (`hvgr_v200`) devices.

/// Default retry delay (ms) when `vkAcquireNextImageKHR` transiently stalls.
pub const DEFAULT_ACQUIRE_RETRY_MS: u32 = 1;
/// Default render scale factor for high-DPI HarmonyOS displays.
pub const DEFAULT_RENDER_SCALE: f32 = 0.62;
/// Minimum clamped render target width in pixels.
pub const DEFAULT_MIN_WIDTH: u32 = 320;
/// Minimum clamped render target height in pixels.
pub const DEFAULT_MIN_HEIGHT: u32 = 480;

/// Swapchain and device-initialization configuration for HarmoniosLite.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SwapchainConfig {
    /// Retry delay in milliseconds for `vkAcquireNextImageKHR`.
    pub acquire_retry_ms: u32,
    /// Eagerly create the `VkDevice` at startup before large guest allocations
    /// fragment the Maleoon `hvgr_v200` 4 GiB virtual address space (VA OOM).
    pub eager_vk_device_init: bool,
    /// Render scale multiplier applied to native surface dimensions (default `0.62`).
    pub render_scale: f32,
    /// Minimum width after applying `render_scale` (default `320`).
    pub min_width: u32,
    /// Minimum height after applying `render_scale` (default `480`).
    pub min_height: u32,
}

impl SwapchainConfig {
    /// Returns the default HarmonyOS Maleoon swapchain configuration.
    pub const fn maleoon_default() -> Self {
        Self {
            acquire_retry_ms: DEFAULT_ACQUIRE_RETRY_MS,
            eager_vk_device_init: true,
            render_scale: DEFAULT_RENDER_SCALE,
            min_width: DEFAULT_MIN_WIDTH,
            min_height: DEFAULT_MIN_HEIGHT,
        }
    }

    /// Returns a clamped render scale in `[0.25, 1.0]`.
    pub fn effective_render_scale(&self) -> f32 {
        if self.render_scale.is_nan() {
            DEFAULT_RENDER_SCALE
        } else {
            self.render_scale.clamp(0.25, 1.0)
        }
    }

    /// Computes scaled swapchain dimensions clamped to at least
    /// `(min_width, min_height)` (default `320x480`).
    pub fn clamp_render_extent(&self, native_width: u32, native_height: u32) -> (u32, u32) {
        let scale = self.effective_render_scale();
        let scaled_w = ((native_width as f32) * scale).round() as u32;
        let scaled_h = ((native_height as f32) * scale).round() as u32;
        (scaled_w.max(self.min_width), scaled_h.max(self.min_height))
    }
}

impl Default for SwapchainConfig {
    fn default() -> Self {
        Self::maleoon_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_swapchain_config_matches_maleoon_policy() {
        let cfg = SwapchainConfig::default();
        assert_eq!(cfg.acquire_retry_ms, 1);
        assert!(cfg.eager_vk_device_init);
        assert!((cfg.render_scale - 0.62).abs() < f32::EPSILON);
        assert_eq!(cfg.min_width, 320);
        assert_eq!(cfg.min_height, 480);
    }

    #[test]
    fn render_extent_scales_and_clamps_to_minimum() {
        let cfg = SwapchainConfig::default();
        // 1080 * 0.62 = 669.6 -> 670; 2340 * 0.62 = 1450.8 -> 1451
        assert_eq!(cfg.clamp_render_extent(1080, 2340), (670, 1451));
        // Small native dimensions are clamped up to 320x480 minimum.
        assert_eq!(cfg.clamp_render_extent(400, 600), (320, 480));
        assert_eq!(cfg.clamp_render_extent(0, 0), (320, 480));
    }
}
