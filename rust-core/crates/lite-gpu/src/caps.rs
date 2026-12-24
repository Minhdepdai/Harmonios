//! Vulkan 1.2 / Maleoon GPU capability description and compute workgroup clamping.

/// Default maximum compute workgroup invocations on Maleoon GPUs.
pub const MALEOON_MAX_COMPUTE_WORK_GROUP_INVOCATIONS: u32 = 512;

/// Vulkan 1.2 GPU capability profile, with Maleoon-specific defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuCapabilities {
    /// Supports `VK_MEMORY_PROPERTY_LAZILY_ALLOCATED_BIT` (memoryless render targets).
    pub has_lazily_allocated_memory: bool,
    /// `VkPhysicalDeviceLimits::maxComputeWorkGroupInvocations` (512 on Maleoon).
    pub max_compute_work_group_invocations: u32,
    /// `VkPhysicalDeviceLimits::maxComputeWorkGroupSize` per axis `(x, y, z)`.
    pub max_compute_work_group_size: [u32; 3],
    /// Supports `VK_KHR_imageless_framebuffer` (core in Vulkan 1.2).
    pub has_imageless_framebuffer: bool,
    /// Supports `VK_KHR_descriptor_update_template` (core in Vulkan 1.1+).
    pub has_descriptor_update_template: bool,
    /// Supports `VK_EXT_inline_uniform_block`.
    pub has_inline_uniform_block: bool,
    /// Supports `VK_EXT_astc_decode_mode` (FP16/UNORM8 ASTC decode).
    pub has_astc_decode_mode: bool,
}

/// Alias emphasizing Maleoon-tuned Vulkan 1.2 capability profile.
pub type MaleoonCaps = GpuCapabilities;

impl GpuCapabilities {
    /// Returns the baseline Vulkan 1.2 capability profile for HarmonyOS Maleoon GPUs.
    pub const fn maleoon_default() -> Self {
        Self {
            has_lazily_allocated_memory: true,
            max_compute_work_group_invocations: MALEOON_MAX_COMPUTE_WORK_GROUP_INVOCATIONS,
            max_compute_work_group_size: [512, 512, 64],
            has_imageless_framebuffer: true,
            has_descriptor_update_template: true,
            has_inline_uniform_block: true,
            has_astc_decode_mode: true,
        }
    }

    /// Returns whether memoryless (lazily allocated) attachments are supported.
    pub const fn supports_memoryless(&self) -> bool {
        self.has_lazily_allocated_memory
    }

    /// Clamps a requested compute workgroup `(tx, ty, tz)` so that:
    /// 1. Each dimension is at least `1` and at most `max_compute_work_group_size[axis]`.
    /// 2. The total invocation count `x * y * z <= max_compute_work_group_invocations`.
    ///
    /// Dimensions are reduced deterministically (Z, then Y, then X) to preserve
    /// wavefront/warp locality along X while strictly respecting the hardware limit.
    pub fn clamp_compute_workgroup(&self, tx: u32, ty: u32, tz: u32) -> (u32, u32, u32) {
        let max_inv = self.max_compute_work_group_invocations.max(1) as u64;
        let max_x = self.max_compute_work_group_size[0].max(1).min(max_inv as u32);
        let max_y = self.max_compute_work_group_size[1].max(1).min(max_inv as u32);
        let max_z = self.max_compute_work_group_size[2].max(1).min(max_inv as u32);

        let mut x = tx.max(1).min(max_x) as u64;
        let mut y = ty.max(1).min(max_y) as u64;
        let mut z = tz.max(1).min(max_z) as u64;

        // First shrink Z if x * y * z exceeds max_inv.
        if x.saturating_mul(y).saturating_mul(z) > max_inv {
            let xy = x.saturating_mul(y);
            if xy >= max_inv {
                z = 1;
            } else {
                z = (max_inv / xy).max(1);
            }
        }

        // Next shrink Y if x * y * z still exceeds max_inv.
        if x.saturating_mul(y).saturating_mul(z) > max_inv {
            let xz = x.saturating_mul(z);
            if xz >= max_inv {
                y = 1;
            } else {
                y = (max_inv / xz).max(1);
            }
        }

        // Finally shrink X if needed.
        if x.saturating_mul(y).saturating_mul(z) > max_inv {
            let yz = y.saturating_mul(z);
            x = (max_inv / yz).max(1);
        }

        (x as u32, y as u32, z as u32)
    }
}

impl Default for GpuCapabilities {
    fn default() -> Self {
        Self::maleoon_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maleoon_defaults_match_spec() {
        let caps = MaleoonCaps::default();
        assert!(caps.has_lazily_allocated_memory);
        assert!(caps.supports_memoryless());
        assert_eq!(caps.max_compute_work_group_invocations, 512);
        assert!(caps.has_imageless_framebuffer);
        assert!(caps.has_descriptor_update_template);
        assert!(caps.has_inline_uniform_block);
        assert!(caps.has_astc_decode_mode);
    }

    #[test]
    fn clamp_within_limits_is_unchanged() {
        let caps = MaleoonCaps::default();
        assert_eq!(caps.clamp_compute_workgroup(16, 16, 2), (16, 16, 2));
        assert_eq!(caps.clamp_compute_workgroup(32, 16, 1), (32, 16, 1));
    }

    #[test]
    fn clamp_exceeding_512_preserves_x_locality() {
        let caps = MaleoonCaps::default();
        // 32 * 32 * 1 = 1024 -> clamped to (32, 16, 1) = 512
        let (x, y, z) = caps.clamp_compute_workgroup(32, 32, 1);
        assert_eq!((x, y, z), (32, 16, 1));
        assert!(x * y * z <= 512);

        // 16 * 16 * 8 = 2048 -> clamped to (16, 16, 2) = 512
        let (x, y, z) = caps.clamp_compute_workgroup(16, 16, 8);
        assert_eq!((x, y, z), (16, 16, 2));
        assert!(x * y * z <= 512);

        // 1024 * 1024 * 1024 -> clamped to (512, 1, 1) = 512
        let (x, y, z) = caps.clamp_compute_workgroup(1024, 1024, 1024);
        assert_eq!((x, y, z), (512, 1, 1));
        assert!(x * y * z <= 512);
    }

    #[test]
    fn clamp_handles_zeros_and_u32_max() {
        let caps = MaleoonCaps::default();
        assert_eq!(caps.clamp_compute_workgroup(0, 0, 0), (1, 1, 1));
        let (x, y, z) = caps.clamp_compute_workgroup(u32::MAX, u32::MAX, u32::MAX);
        assert!(x >= 1 && y >= 1 && z >= 1);
        assert!((x as u64) * (y as u64) * (z as u64) <= 512);
    }
}
