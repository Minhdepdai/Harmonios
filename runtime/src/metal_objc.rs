//! Thin C-ABI bridge between the guest Objective-C Metal facade (`native/graphics/metal_objc_bridge.cpp`)
//! and `metal2vulkan-runtime`.
//!
//! Every nonzero `u64` handle owns a boxed `metal2vulkan_runtime` object (or `OwnedBuffer`).
//! All Vulkan pipeline caching, shader translation, framebuffer fetch (`own_inputs`), and
//! descriptor management are delegated directly to `metal2vulkan-runtime`.
#![allow(clippy::missing_safety_doc)]

use ash::vk::Handle as VkHandle;
use metal2vulkan::bind::SamplerDescriptor;
use metal2vulkan::library::{FunctionConstantValue, FunctionConstantValues, FunctionStage};
use metal2vulkan::metal::state::{DepthStencilDescriptor, StencilDescriptor};
use metal2vulkan::metal::{
    BlendFactor, BlendOperation, ColorWriteMask, CompareFunction, CullMode, DataType,
    DepthClipMode, FunctionOptions, IndexType, PixelFormat, PrimitiveType, SamplerAddressMode,
    SamplerBorderColor, SamplerMinMagFilter, SamplerMipFilter, SamplerReductionMode,
    StencilOperation, TextureSwizzle, TextureSwizzleChannels, TextureType, TextureUsage,
    TriangleFillMode, VertexFormat, VertexStepFunction, Winding,
};
use metal2vulkan::pipeline::{
    ColorAttachmentDescriptor, ComputePipelineDescriptor, RenderPipelineDescriptor, StageSource,
    VertexAttributeDescriptor, VertexBufferLayoutDescriptor, VertexDescriptor,
};
use metal2vulkan_runtime::{
    BlitCommandEncoder, BlitOption, Block, Buffer, BufferLayout, ClearColor, CommandBuffer,
    CommandBufferStatus, CommandQueue, ComputeCommandEncoder, ComputePipelineState,
    DepthStencilState, Device, DeviceExtension, DeviceOptions, DispatchType,
    FunctionDescriptor as RuntimeFunctionDescriptor, HostBytes, IndexBuffer, IndexClass, Instance,
    Library, LoadAction, MemoryClass, NumberedSampler, Region, RenderCommandEncoder,
    RenderPassDescriptor, RenderPipelineState, SamplerState, ScissorRect, StorageMode, StoreAction,
    Texture, TextureDescriptor, TexturePlace, Viewport, MAX_BUFFER_LENGTH,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, Once, OnceLock};

type Function = RuntimeFunctionDescriptor;

// ---------------------------------------------------------------------------
// C-ABI descriptor structs (layout-locked to native/graphics/metal_objc_ffi.h)
// ---------------------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HmMetalTextureInfo {
    pub device_registry_id: u64,
    pub pixel_format: u64,
    pub texture_type: u64,
    pub width: u64,
    pub height: u64,
    pub depth: u64,
    pub mipmap_level_count: u64,
    pub array_length: u64,
    pub sample_count: u64,
    pub usage: u64,
    pub storage_mode: u64,
    pub cpu_cache_mode: u64,
    pub hazard_tracking_mode: u64,
    pub resource_options: u64,
    pub allow_gpu_optimized_contents: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HmMetalRegion {
    pub origin_x: u64,
    pub origin_y: u64,
    pub origin_z: u64,
    pub width: u64,
    pub height: u64,
    pub depth: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HmMetalRenderPassColorInfo {
    pub texture: u64,
    pub level: u64,
    pub slice: u64,
    pub depth_plane: u64,
    pub load_action: u64,
    pub store_action: u64,
    pub store_action_options: u64,
    pub clear_red: f64,
    pub clear_green: f64,
    pub clear_blue: f64,
    pub clear_alpha: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HmMetalRenderPassColorInfoEx {
    pub base: HmMetalRenderPassColorInfo,
    pub resolve_texture: u64,
    pub resolve_level: u64,
    pub resolve_slice: u64,
    pub resolve_depth_plane: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HmMetalRenderPassDepthInfo {
    pub texture: u64,
    pub level: u64,
    pub slice: u64,
    pub depth_plane: u64,
    pub resolve_texture: u64,
    pub resolve_level: u64,
    pub resolve_slice: u64,
    pub resolve_depth_plane: u64,
    pub load_action: u64,
    pub store_action: u64,
    pub store_action_options: u64,
    pub clear_depth: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HmMetalRenderPassStencilInfo {
    pub texture: u64,
    pub level: u64,
    pub slice: u64,
    pub depth_plane: u64,
    pub resolve_texture: u64,
    pub resolve_level: u64,
    pub resolve_slice: u64,
    pub resolve_depth_plane: u64,
    pub load_action: u64,
    pub store_action: u64,
    pub store_action_options: u64,
    pub clear_stencil: u32,
    pub _pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HmMetalRenderPassInfoEx {
    pub colors: [HmMetalRenderPassColorInfoEx; 8],
    pub depth: HmMetalRenderPassDepthInfo,
    pub stencil: HmMetalRenderPassStencilInfo,
    pub render_target_array_length: u64,
    pub render_target_width: u64,
    pub render_target_height: u64,
    pub default_raster_sample_count: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HmMetalStencilInfo {
    pub compare_function: u64,
    pub stencil_failure_operation: u64,
    pub depth_failure_operation: u64,
    pub depth_stencil_pass_operation: u64,
    pub read_mask: u32,
    pub write_mask: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HmMetalDepthStencilInfo {
    pub depth_compare_function: u64,
    pub depth_write_enabled: u64,
    pub has_front_stencil: u64,
    pub has_back_stencil: u64,
    pub front_stencil: HmMetalStencilInfo,
    pub back_stencil: HmMetalStencilInfo,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HmMetalColorAttachmentInfo {
    pub pixel_format: u64,
    pub blending_enabled: u64,
    pub source_rgb_blend_factor: u64,
    pub destination_rgb_blend_factor: u64,
    pub rgb_blend_operation: u64,
    pub source_alpha_blend_factor: u64,
    pub destination_alpha_blend_factor: u64,
    pub alpha_blend_operation: u64,
    pub write_mask: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HmMetalVertexAttributeInfo {
    pub index: u64,
    pub format: u64,
    pub offset: u64,
    pub buffer_index: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HmMetalVertexLayoutInfo {
    pub buffer_index: u64,
    pub stride: u64,
    pub step_function: u64,
    pub step_rate: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HmMetalSamplerInfo {
    pub min_filter: u64,
    pub mag_filter: u64,
    pub mip_filter: u64,
    pub s_address_mode: u64,
    pub t_address_mode: u64,
    pub r_address_mode: u64,
    pub border_color: u64,
    pub normalized_coordinates: u64,
    pub max_anisotropy: u64,
    pub compare_function: u64,
    pub reduction_mode: u64,
    pub support_argument_buffers: u64,
    pub lod_average: u64,
    pub lod_min_clamp: f32,
    pub lod_max_clamp: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct HmMetalFunctionConstantValue {
    pub name: *const c_char,
    pub index: u64,
    pub use_index: u64,
    pub data_type: u64,
    pub bytes: *const u8,
    pub byte_count: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct HmMetalVertexAttrReflection {
    pub name: [c_char; 128],
    pub attribute_index: u64,
    pub attribute_type: u64,
    pub active: u8,
    pub patch_data: u8,
    pub patch_control_point_data: u8,
    pub _pad: [u8; 5],
}

impl Default for HmMetalVertexAttrReflection {
    fn default() -> Self {
        Self {
            name: [0; 128],
            attribute_index: 0,
            attribute_type: 0,
            active: 0,
            patch_data: 0,
            patch_control_point_data: 0,
            _pad: [0; 5],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HmVulkanSharedHandles {
    pub vk_instance: u64,
    pub vk_physical_device: u64,
    pub vk_device: u64,
    pub vk_queue: u64,
    pub queue_family_index: u32,
    pub _pad: u32,
    pub device_handle: u64,
    pub queue_handle: u64,
}

// ---------------------------------------------------------------------------
// Handle / error helpers (shared with ohos_swapchain.rs)
// ---------------------------------------------------------------------------

thread_local! {
    static LAST_ERROR: RefCell<CString> = RefCell::new(CString::new("").unwrap());
    static LAST_ERROR_SET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn clear_error() {
    LAST_ERROR_SET.with(|f| f.set(false));
}

fn set_error(err: impl ToString) {
    let text = err.to_string().replace('\0', " ");
    let c = CString::new(text).unwrap_or_else(|_| CString::new("metal bridge error").unwrap());
    LAST_ERROR.with(|slot| *slot.borrow_mut() = c);
    LAST_ERROR_SET.with(|f| f.set(true));
}

pub(crate) fn protect<T>(fallback: T, f: impl FnOnce() -> Result<T, String>) -> T {
    clear_error();
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => {
            set_error(e);
            fallback
        }
        Err(_) => {
            set_error("panic across metal_objc FFI boundary");
            fallback
        }
    }
}

pub(crate) fn owned_handle<T>(value: T) -> u64 {
    Box::into_raw(Box::new(value)) as usize as u64
}

pub(crate) unsafe fn handle_ref<'a, T>(handle: u64, label: &str) -> Result<&'a T, String> {
    if handle == 0 || handle > usize::MAX as u64 {
        return Err(format!("invalid {label} handle {handle:#x}"));
    }
    Ok(unsafe { &*(handle as usize as *const T) })
}

pub(crate) unsafe fn handle_mut<'a, T>(handle: u64, label: &str) -> Result<&'a mut T, String> {
    if handle == 0 || handle > usize::MAX as u64 {
        return Err(format!("invalid {label} handle {handle:#x}"));
    }
    Ok(unsafe { &mut *(handle as usize as *mut T) })
}

pub(crate) unsafe fn take_handle<T>(handle: u64) -> Option<Box<T>> {
    if handle == 0 || handle > usize::MAX as u64 {
        return None;
    }
    Some(unsafe { Box::from_raw(handle as usize as *mut T) })
}

unsafe fn release_handle<T>(handle: u64) {
    if handle != 0 && handle <= usize::MAX as u64 {
        drop(unsafe { Box::from_raw(handle as usize as *mut T) });
    }
}

pub(crate) unsafe fn copy_c_string_out(
    text: &str,
    out: *mut c_char,
    out_len: usize,
) -> Result<(), String> {
    if out.is_null() || out_len == 0 {
        return Err("null or empty output string buffer".into());
    }
    let bytes = text.as_bytes();
    let n = bytes.len().min(out_len - 1);
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr().cast::<c_char>(), out, n);
        *out.add(n) = 0;
    }
    Ok(())
}

fn write_fixed_c_str(dst: &mut [c_char; 128], text: &str) {
    let bytes = text.as_bytes();
    let n = bytes.len().min(dst.len() - 1);
    for (slot, &b) in dst.iter_mut().take(n).zip(bytes) {
        *slot = b as c_char;
    }
    dst[n] = 0;
}

#[inline]
fn to_u32(v: u64) -> Result<u32, String> {
    u32::try_from(v).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// OwnedBuffer (pairs a metal2vulkan Buffer with its memory Block)
// ---------------------------------------------------------------------------

struct OwnedBuffer {
    device: Device,
    block: Option<Block>,
    buffer: Buffer,
}

impl std::ops::Deref for OwnedBuffer {
    type Target = Buffer;
    fn deref(&self) -> &Self::Target {
        &self.buffer
    }
}

impl Drop for OwnedBuffer {
    fn drop(&mut self) {
        if let Some(block) = self.block.take() {
            let _ = self.device.release_block(block);
        }
    }
}

fn alloc_owned_buffer(device: &Device, length: u64, class: MemoryClass) -> Result<OwnedBuffer, String> {
    let alloc_len = length.max(16);
    let block = device.take_block(class, alloc_len).map_err(|e| e.to_string())?;
    let block_id = block.id;
    match device.new_buffer(block_id, 0, alloc_len, None) {
        Ok(buffer) => Ok(OwnedBuffer {
            device: device.clone(),
            block: Some(block),
            buffer,
        }),
        Err(e) => {
            let _ = device.release_block(block);
            Err(e.to_string())
        }
    }
}

// ---------------------------------------------------------------------------
// Sampler index allocator + shared device/queue + cache dir
// ---------------------------------------------------------------------------

static NEXT_SAMPLER_INDEX: AtomicU32 = AtomicU32::new(0);
static VULKAN_CACHE_DIR: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
static SHARED_DEVICE: Mutex<Option<Device>> = Mutex::new(None);
static SHARED_QUEUE: Mutex<Option<CommandQueue>> = Mutex::new(None);

fn next_sampler_index() -> u32 {
    let range = IndexClass::Sampler.range();
    let span = (range.end - range.start).min(16384).max(1);
    let off = NEXT_SAMPLER_INDEX.fetch_add(1, Ordering::Relaxed);
    range.start + (off % span)
}

fn alloc_sampler_ids(samplers: &[NumberedSampler]) -> Result<Vec<u32>, metal2vulkan_runtime::Error> {
    Ok((0..samplers.len()).map(|_| next_sampler_index()).collect())
}

fn resolve_vulkan_cache_dir() -> Option<PathBuf> {
    if let Some(m) = VULKAN_CACHE_DIR.get() {
        if let Ok(g) = m.lock() {
            if let Some(p) = g.as_ref() {
                return Some(p.clone());
            }
        }
    }
    std::env::var_os("HM_VULKAN_CACHE_DIR").map(PathBuf::from)
}

#[no_mangle]
pub unsafe extern "C" fn hm_vulkan_set_cache_dir(path: *const c_char) {
    if path.is_null() {
        return;
    }
    if let Ok(s) = unsafe { CStr::from_ptr(path) }.to_str() {
        if !s.is_empty() {
            let p = PathBuf::from(s);
            let _ = std::fs::create_dir_all(&p);
            let m = VULKAN_CACHE_DIR.get_or_init(|| Mutex::new(None));
            if let Ok(mut g) = m.lock() {
                *g = Some(p);
            }
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn hm_vulkan_flush_pipeline_cache(_device: u64) -> bool {
    // Pipeline caching is managed natively by metal2vulkan-runtime via DeviceOptions::pipeline_cache_dir.
    true
}

fn create_runtime_device(enable_ohos_swapchain: bool) -> Result<Device, String> {
    let custom_loader = std::env::var_os("HM_VULKAN_LOADER")
        .map(PathBuf::from)
        .filter(|p| p.exists());
    let is_ohos = Path::new("/system/lib64/libvulkan.so").exists();
    let mut inst_exts: Vec<&CStr> = Vec::new();
    let mut options = DeviceOptions::default();
    if is_ohos && enable_ohos_swapchain {
        inst_exts.push(c"VK_KHR_surface");
        #[cfg(target_os = "android")]
        inst_exts.push(c"VK_KHR_android_surface");
        #[cfg(not(target_os = "android"))]
        inst_exts.push(c"VK_OHOS_surface");
        options.extensions.push(DeviceExtension::new(c"VK_KHR_swapchain"));
    }
    if let Some(cache_dir) = resolve_vulkan_cache_dir() {
        let m2v_dir = cache_dir.join("metal2vulkan");
        let _ = std::fs::create_dir_all(&m2v_dir);
        options.pipeline_cache_dir = Some(m2v_dir);
    }
    let instance = match custom_loader.as_deref() {
        Some(path) => unsafe { Instance::with_drivers(Some(path), &inst_exts, &[]) },
        None => Instance::new(&inst_exts),
    }
    .map_err(|e| e.to_string())?;
    let physical = instance
        .physical_devices()
        .map_err(|e| e.to_string())?
        .into_iter()
        .next()
        .ok_or_else(|| "no Vulkan physical device found".to_owned())?;
    let device = Device::new(&physical, options).map_err(|e| e.to_string())?;
    let range = IndexClass::Sampler.range();
    let grant_count = (range.end - range.start).min(16384);
    if grant_count > 0 {
        let _ = device.grant_indices(IndexClass::Sampler, range.start, grant_count);
    }
    Ok(device)
}

fn get_or_create_shared_device() -> Result<Device, String> {
    let mut slot = SHARED_DEVICE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(existing) = slot.as_ref() {
        return Ok(existing.clone());
    }
    let device = create_runtime_device(true).or_else(|_| create_runtime_device(false))?;
    {
        let raw = device.raw();
        let out_path = resolve_vulkan_cache_dir()
            .and_then(|d| d.parent().map(|p| p.join("vk_probe_report.txt")))
            .unwrap_or_else(|| PathBuf::from("vk_probe_report.txt"));
        unsafe {
            crate::vk_probe::run_once(raw.instance, raw.physical_device, &out_path);
        }
    }
    *slot = Some(device.clone());
    Ok(device)
}

// ---------------------------------------------------------------------------
// IOSurface <-> Texture table & CPU pixel sync
// ---------------------------------------------------------------------------

static IOSURFACE_TEXTURES: OnceLock<Mutex<HashMap<u32, Texture>>> = OnceLock::new();
static IOSURFACE_CPU_SEEDS: OnceLock<Mutex<HashMap<u32, u32>>> = OnceLock::new();
static IOSURFACE_RELEASE_HOOK_ONCE: Once = Once::new();

fn iosurface_textures() -> &'static Mutex<HashMap<u32, Texture>> {
    IOSURFACE_TEXTURES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn iosurface_cpu_seeds() -> &'static Mutex<HashMap<u32, u32>> {
    IOSURFACE_CPU_SEEDS.get_or_init(|| Mutex::new(HashMap::new()))
}

extern "C" fn iosurface_gpu_release_cb(surface_id: u32, _backing: *const crate::iosurface::GpuBacking) {
    iosurface_textures().lock().unwrap_or_else(|e| e.into_inner()).remove(&surface_id);
    iosurface_cpu_seeds().lock().unwrap_or_else(|e| e.into_inner()).remove(&surface_id);
}

fn ensure_iosurface_release_hook() {
    IOSURFACE_RELEASE_HOOK_ONCE.call_once(|| {
        crate::iosurface::set_gpu_release_callback(Some(iosurface_gpu_release_cb));
    });
}

pub(crate) fn lookup_iosurface_texture(surface_id: u32) -> Option<Texture> {
    iosurface_textures()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&surface_id)
        .cloned()
}

pub(crate) fn sync_iosurface_cpu_if_needed(surface_id: u32, texture: &Texture) {
    if texture.descriptor().storage_mode == StorageMode::Private {
        return;
    }
    if let Some(gpu) = crate::iosurface::table().lookup_gpu_image(surface_id) {
        if gpu.last_write_generation > 0 {
            return;
        }
    }
    let seed = crate::iosurface::table().surface_seed(surface_id);
    if seed <= 1 {
        return;
    }
    if iosurface_cpu_seeds()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&surface_id)
        .copied()
        .unwrap_or(0)
        >= seed
    {
        return;
    }
    let uploaded = crate::iosurface::table()
        .with_surface_pixels(surface_id, |props, pixels| {
            let td = texture.descriptor();
            if props.width != u64::from(td.width)
                || props.height != u64::from(td.height)
                || props.bytes_per_row == 0
            {
                return false;
            }
            let needed = (props.bytes_per_row as usize).saturating_mul(props.height as usize);
            if pixels.len() < needed {
                return false;
            }
            let region = Region {
                origin: [0, 0, 0],
                size: [td.width, td.height, 1],
            };
            texture
                .replace_region(
                    region,
                    0,
                    0,
                    HostBytes::from(&pixels[..needed]),
                    props.bytes_per_row,
                    0,
                )
                .is_ok()
        })
        .unwrap_or(false);
    if uploaded {
        iosurface_cpu_seeds()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(surface_id, seed);
    }
}

// ---------------------------------------------------------------------------
// Raw Metal enum conversions
// ---------------------------------------------------------------------------

fn command_buffer_status_raw(status: CommandBufferStatus) -> i32 {
    match status {
        CommandBufferStatus::NotEnqueued => 0,
        CommandBufferStatus::Enqueued => 1,
        CommandBufferStatus::Committed => 2,
        CommandBufferStatus::Scheduled => 3,
        CommandBufferStatus::Completed => 4,
        CommandBufferStatus::Error => 5,
    }
}

fn load_action_from_raw(raw: u64) -> Result<LoadAction, String> {
    match raw {
        0 => Ok(LoadAction::DontCare),
        1 => Ok(LoadAction::Load),
        2 => Ok(LoadAction::Clear),
        _ => Err(format!("invalid load action {raw}")),
    }
}

fn store_action_from_raw(raw: u64) -> Result<StoreAction, String> {
    match raw {
        0 => Ok(StoreAction::DontCare),
        1 => Ok(StoreAction::Store),
        2 => Ok(StoreAction::MultisampleResolve),
        3 => Ok(StoreAction::StoreAndMultisampleResolve),
        4 => Ok(StoreAction::Unknown),
        5 => Ok(StoreAction::CustomSampleDepthStore),
        _ => Err(format!("invalid store action {raw}")),
    }
}

fn storage_mode_to_raw(mode: StorageMode) -> u64 {
    match mode {
        StorageMode::Shared => 0,
        StorageMode::Managed => 1,
        StorageMode::Private => 2,
        StorageMode::Memoryless => 3,
    }
}

fn is_depth_or_stencil_format(raw_format: u32) -> bool {
    matches!(raw_format, 250 | 252 | 253 | 255 | 260 | 261 | 262)
}

fn decode_swizzle(raw: u32) -> Result<TextureSwizzleChannels, String> {
    let ch = |shift: u32| -> Result<TextureSwizzle, String> {
        TextureSwizzle::try_from((raw >> shift) & 0xff).map_err(|e| e.to_string())
    };
    Ok(TextureSwizzleChannels::new(ch(0)?, ch(8)?, ch(16)?, ch(24)?))
}

fn encode_swizzle(swizzle: TextureSwizzleChannels) -> u32 {
    (swizzle.red.as_raw() & 0xff)
        | ((swizzle.green.as_raw() & 0xff) << 8)
        | ((swizzle.blue.as_raw() & 0xff) << 16)
        | ((swizzle.alpha.as_raw() & 0xff) << 24)
}

fn fallback_vertex_descriptor_from_function(vertex: &Function) -> Option<VertexDescriptor> {
    let props = vertex
        .function
        .properties(&metal2vulkan::Budget::standard())
        .ok()?;
    let attrs = props.vertex_attributes()?;
    if attrs.is_empty() {
        return None;
    }
    let mut used_buffers = HashSet::new();
    let probe = RenderPipelineDescriptor::new(StageSource::Function(vertex.clone()));
    if let Ok(refl) = probe.reflection(&metal2vulkan::Budget::standard()) {
        for b in refl.vertex_bindings() {
            if b.binding_type() == metal2vulkan::metal::BindingType::Buffer {
                used_buffers.insert(b.index());
            }
        }
    }
    let buffer_index = (0u32..=30).rev().find(|idx| !used_buffers.contains(idx)).unwrap_or(30);
    let mut vd = VertexDescriptor::new();
    let mut offset = 0u32;
    for attr in attrs {
        let (fmt, size) = match attr.attribute_type() {
            DataType::Float => (VertexFormat::Float, 4u32),
            DataType::Float2 => (VertexFormat::Float2, 8),
            DataType::Float3 => (VertexFormat::Float3, 12),
            DataType::Float4 => (VertexFormat::Float4, 16),
            DataType::Half => (VertexFormat::Half, 2),
            DataType::Half2 => (VertexFormat::Half2, 4),
            DataType::Half3 => (VertexFormat::Half3, 6),
            DataType::Half4 => (VertexFormat::Half4, 8),
            DataType::Int => (VertexFormat::Int, 4),
            DataType::Int2 => (VertexFormat::Int2, 8),
            DataType::Int3 => (VertexFormat::Int3, 12),
            DataType::Int4 => (VertexFormat::Int4, 16),
            DataType::UInt => (VertexFormat::UInt, 4),
            DataType::UInt2 => (VertexFormat::UInt2, 8),
            DataType::UInt3 => (VertexFormat::UInt3, 12),
            DataType::UInt4 => (VertexFormat::UInt4, 16),
            DataType::Short => (VertexFormat::Short, 2),
            DataType::Short2 => (VertexFormat::Short2, 4),
            DataType::Short3 => (VertexFormat::Short3, 6),
            DataType::Short4 => (VertexFormat::Short4, 8),
            DataType::UShort => (VertexFormat::UShort, 2),
            DataType::UShort2 => (VertexFormat::UShort2, 4),
            DataType::UShort3 => (VertexFormat::UShort3, 6),
            DataType::UShort4 => (VertexFormat::UShort4, 8),
            DataType::Char => (VertexFormat::Char, 1),
            DataType::Char2 => (VertexFormat::Char2, 2),
            DataType::Char3 => (VertexFormat::Char3, 3),
            DataType::Char4 => (VertexFormat::Char4, 4),
            DataType::UChar => (VertexFormat::UChar, 1),
            DataType::UChar2 => (VertexFormat::UChar2, 2),
            DataType::UChar3 => (VertexFormat::UChar3, 3),
            DataType::UChar4 => (VertexFormat::UChar4, 4),
            _ => (VertexFormat::Float4, 16),
        };
        vd.attributes.insert(
            attr.attribute_index(),
            VertexAttributeDescriptor::new(fmt, offset, buffer_index),
        );
        offset += size;
    }
    let stride = (offset + 3) & !3;
    vd.layouts.insert(buffer_index, VertexBufferLayoutDescriptor::new(Some(stride)));
    Some(vd)
}

/// Apple's Metal 2.x `metallib` linker omits the 4-byte `ENDT` extended-header
/// terminator when `entries_end == public_metadata.offset`.
pub(crate) fn normalize_mtlb_extended_header(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() < 88 || &bytes[0..4] != b"MTLB" {
        return None;
    }
    let read_u64 = |off: usize| u64::from_le_bytes(bytes[off..off + 8].try_into().unwrap());
    let file_size = read_u64(16);
    if file_size != bytes.len() as u64 {
        return None;
    }
    let fl_off = read_u64(24);
    let fl_sz = read_u64(32);
    let pm_off = read_u64(40);
    let pr_off = read_u64(56);
    let bc_off = read_u64(72);
    let entries_end = fl_off.checked_add(4)?.checked_add(fl_sz)?;
    if entries_end != pm_off || entries_end < 88 || entries_end + 4 > file_size {
        return None;
    }
    let split = usize::try_from(entries_end).ok()?;
    if &bytes[split..split + 4] == b"ENDT" {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() + 4);
    out.extend_from_slice(&bytes[..split]);
    out.extend_from_slice(b"ENDT");
    out.extend_from_slice(&bytes[split..]);
    let bump = |buf: &mut [u8], off: usize, val: u64| {
        buf[off..off + 8].copy_from_slice(&(val + 4).to_le_bytes());
    };
    bump(&mut out, 16, file_size);
    bump(&mut out, 40, pm_off);
    if pr_off >= entries_end {
        bump(&mut out, 56, pr_off);
    }
    if bc_off >= entries_end {
        bump(&mut out, 72, bc_off);
    }
    Some(out)
}

// ---------------------------------------------------------------------------
// Error & Device FFI
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "C" fn hm_metal_objc_last_error() -> *const c_char {
    static EMPTY: &[u8] = b"\0";
    if LAST_ERROR_SET.with(|f| f.get()) {
        LAST_ERROR.with(|slot| slot.borrow().as_ptr())
    } else {
        EMPTY.as_ptr().cast()
    }
}

#[no_mangle]
pub extern "C" fn hm_metal_objc_device_create() -> u64 {
    protect(0, || Ok(owned_handle(get_or_create_shared_device()?)))
}

#[no_mangle]
pub extern "C" fn hm_metal_objc_get_shared_device() -> u64 {
    protect(0, || Ok(owned_handle(get_or_create_shared_device()?)))
}

#[no_mangle]
pub extern "C" fn hm_metal_objc_get_shared_queue() -> u64 {
    protect(0, || {
        let mut slot = SHARED_QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = slot.as_ref() {
            return Ok(owned_handle(existing.clone()));
        }
        let dev = get_or_create_shared_device()?;
        let queue = dev.new_command_queue(64).map_err(|e| e.to_string())?;
        *slot = Some(queue.clone());
        Ok(owned_handle(queue))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_release(device: u64) {
    protect((), || {
        unsafe { release_handle::<Device>(device) };
        Ok(())
    });
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_raw_vk_handles(
    device: u64,
    queue: u64,
    out: *mut HmVulkanSharedHandles,
) -> bool {
    protect(false, || {
        if out.is_null() {
            return Err("null HmVulkanSharedHandles output".into());
        }
        let owned_dev;
        let dev: &Device = if device != 0 {
            unsafe { handle_ref::<Device>(device, "device")? }
        } else {
            let guard = SHARED_DEVICE.lock().unwrap_or_else(|e| e.into_inner());
            owned_dev = guard
                .as_ref()
                .ok_or_else(|| "shared Vulkan device not initialized".to_string())?
                .clone();
            &owned_dev
        };
        let handles = dev.raw();
        let vk_queue = dev.with_present_queue(|vq| vq.as_raw());
        unsafe {
            *out = HmVulkanSharedHandles {
                vk_instance: handles.instance.handle().as_raw(),
                vk_physical_device: handles.physical_device.as_raw(),
                vk_device: handles.device.handle().as_raw(),
                vk_queue,
                queue_family_index: handles.queue_family_index,
                _pad: 0,
                device_handle: device,
                queue_handle: queue,
            };
        }
        Ok(true)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_name(
    device: u64,
    output: *mut c_char,
    output_len: usize,
) -> i32 {
    protect(1, || {
        let dev = unsafe { handle_ref::<Device>(device, "device")? };
        let raw = dev.raw();
        let props = unsafe { raw.instance.get_physical_device_properties(raw.physical_device) };
        let name = unsafe { CStr::from_ptr(props.device_name.as_ptr()) }.to_string_lossy();
        unsafe { copy_c_string_out(&name, output, output_len)? };
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_registry_id(device: u64) -> u64 {
    protect(0, || {
        let dev = unsafe { handle_ref::<Device>(device, "device")? };
        let raw = dev.raw();
        let props = unsafe { raw.instance.get_physical_device_properties(raw.physical_device) };
        Ok(((u64::from(props.vendor_id) << 32) | u64::from(props.device_id)).max(1))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_max_buffer_length(_device: u64) -> u64 {
    MAX_BUFFER_LENGTH
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_max_color_attachments(device: u64) -> u64 {
    protect(0, || {
        let dev = unsafe { handle_ref::<Device>(device, "device")? };
        let raw = dev.raw();
        let props = unsafe { raw.instance.get_physical_device_properties(raw.physical_device) };
        Ok(u64::from(props.limits.max_color_attachments).min(8))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_max_threadgroup_memory_length(device: u64) -> u64 {
    protect(32 * 1024, || {
        let dev = unsafe { handle_ref::<Device>(device, "device")? };
        let len = u64::from(dev.max_threadgroup_memory_length());
        Ok(if len > 0 { len } else { 32 * 1024 })
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_max_threads_per_threadgroup(
    device: u64,
    out_w: *mut u64,
    out_h: *mut u64,
    out_d: *mut u64,
) -> i32 {
    protect(1, || {
        let dev = unsafe { handle_ref::<Device>(device, "device")? };
        let raw = dev.raw();
        let props = unsafe { raw.instance.get_physical_device_properties(raw.physical_device) };
        let wg = props.limits.max_compute_work_group_size;
        if !out_w.is_null() {
            unsafe { *out_w = u64::from(wg[0].max(1)) };
        }
        if !out_h.is_null() {
            unsafe { *out_h = u64::from(wg[1].max(1)) };
        }
        if !out_d.is_null() {
            unsafe { *out_d = u64::from(wg[2].max(1)) };
        }
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_supports_family(device: u64, family: i64) -> bool {
    protect(false, || {
        let _dev = unsafe { handle_ref::<Device>(device, "device")? };
        Ok(matches!(family, 1001..=1007 | 3001..=3003))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_supports_framebuffer_fetch(device: u64) -> bool {
    protect(true, || {
        let _dev = unsafe { handle_ref::<Device>(device, "device")? };
        let disabled = std::env::var("HM_NATIVE_FRAMEBUFFER_FETCH")
            .ok()
            .as_deref()
            == Some("0");
        Ok(!disabled)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_dual_source_blend(device: u64) -> bool {
    protect(false, || {
        let dev = unsafe { handle_ref::<Device>(device, "device")? };
        let raw = dev.raw();
        let feats = unsafe { raw.instance.get_physical_device_features(raw.physical_device) };
        Ok(feats.dual_src_blend != 0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_private_count(
    device: u64,
    name: *const c_char,
) -> u64 {
    protect(0, || {
        let dev = unsafe { handle_ref::<Device>(device, "device")? };
        let name = if name.is_null() {
            return Err("null private count name".into());
        } else {
            unsafe { CStr::from_ptr(name) }.to_str().map_err(|e| e.to_string())?
        };
        let raw = dev.raw();
        let props = unsafe { raw.instance.get_physical_device_properties(raw.physical_device) };
        match name {
            "maxColorAttachments" => Ok(u64::from(props.limits.max_color_attachments).min(8)),
            "maxTextureWidth2D" | "maxTextureHeight2D" => {
                Ok(u64::from(props.limits.max_image_dimension2_d))
            }
            "maxTextureWidth3D" | "maxTextureHeight3D" | "maxTextureDepth3D" => {
                Ok(u64::from(props.limits.max_image_dimension3_d))
            }
            "maxTextureDimensionCube" => Ok(u64::from(props.limits.max_image_dimension_cube)),
            "maxTextureLayers" => Ok(u64::from(props.limits.max_image_array_layers)),
            "maxFragmentBuffers" | "maxVertexBuffers" => Ok(31),
            "maxFragmentTextures" | "maxVertexTextures" => Ok(128),
            "maxFragmentSamplers" | "maxVertexSamplers" => Ok(16),
            _ => Ok(0),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_new_command_queue(device: u64) -> u64 {
    protect(0, || {
        let dev = unsafe { handle_ref::<Device>(device, "device")? };
        Ok(owned_handle(dev.new_command_queue(64).map_err(|e| e.to_string())?))
    })
}

// ---------------------------------------------------------------------------
// Textures & IOSurface binding
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_iosurface_ensure_texture(
    device: u64,
    surface_id: u32,
    width: u64,
    height: u64,
    pixel_format: u64,
    usage: u32,
    storage_mode: u64,
    owner_pid: u32,
) -> u64 {
    protect(0, || {
        if surface_id == 0 || width == 0 || height == 0 {
            return Err("invalid IOSurface texture dimensions or id".into());
        }
        ensure_iosurface_release_hook();
        if let Some(existing) = lookup_iosurface_texture(surface_id) {
            let td = existing.descriptor();
            if u64::from(td.width) == width && u64::from(td.height) == height {
                sync_iosurface_cpu_if_needed(surface_id, &existing);
                return Ok(owned_handle(existing));
            }
        }
        let dev = unsafe { handle_ref::<Device>(device, "device")? };
        let raw_fmt = to_u32(pixel_format)?;
        let pf = PixelFormat::try_from(raw_fmt).map_err(|e| e.to_string())?;
        let parsed_usage = TextureUsage::try_from(usage).map_err(|e| e.to_string())?;
        let mut desc = TextureDescriptor::new(TextureType::Type2D, pf, to_u32(width)?, to_u32(height)?);
        desc.usage = parsed_usage | TextureUsage::SHADER_READ | TextureUsage::RENDER_TARGET;
        desc.storage_mode = if is_depth_or_stencil_format(raw_fmt) || storage_mode == 2 || storage_mode == 3 {
            StorageMode::Private
        } else {
            StorageMode::Shared
        };
        let texture = dev.new_texture(&desc, None).map_err(|e| e.to_string())?;
        let raw_vk_image = texture.vk_image().map(|img| img.as_raw()).unwrap_or(0);

        let (canonical, replaced) = {
            let mut map = iosurface_textures().lock().unwrap_or_else(|e| e.into_inner());
            if let Some(winner) = map
                .get(&surface_id)
                .filter(|t| {
                    let d = t.descriptor();
                    u64::from(d.width) == width && u64::from(d.height) == height
                })
                .cloned()
            {
                return Ok(owned_handle(winner));
            }
            let old = map.insert(surface_id, texture.clone());
            (raw_vk_image, old)
        };
        if replaced.is_some() {
            iosurface_cpu_seeds().lock().unwrap_or_else(|e| e.into_inner()).remove(&surface_id);
        }
        sync_iosurface_cpu_if_needed(surface_id, &texture);
        crate::iosurface::table().register_gpu_image(
            surface_id,
            crate::iosurface::GpuBacking {
                vk_image: canonical,
                vk_image_view: 0,
                vk_device_memory: 0,
                metal_texture_handle: 0,
                width: width as u32,
                height: height as u32,
                vk_format: raw_fmt,
                is_private_gpu: desc.storage_mode == StorageMode::Private,
                _pad0: [0; 3],
                owner_pid,
                last_write_generation: 0,
                is_fullscreen_candidate: false,
                _pad1: [0; 7],
            },
        );
        Ok(owned_handle(texture))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_new_texture_ex2(
    device: u64,
    width: u64,
    height: u64,
    depth: u64,
    mipmap_level_count: u64,
    array_length: u64,
    sample_count: u64,
    texture_type: u64,
    usage: u32,
    pixel_format: u64,
    storage_mode: u64,
    swizzle: u32,
) -> u64 {
    protect(0, || {
        if width == 0 || height == 0 || depth == 0 {
            return Err("texture dimensions must be nonzero".into());
        }
        let raw_fmt = to_u32(pixel_format)?;
        let pf = PixelFormat::try_from(raw_fmt).map_err(|e| e.to_string())?;
        let usage = TextureUsage::try_from(usage).map_err(|e| e.to_string())?;
        let tex_type = TextureType::try_from(to_u32(texture_type)?).map_err(|e| e.to_string())?;
        let mut desc = TextureDescriptor::new(tex_type, pf, to_u32(width)?, to_u32(height)?);
        desc.depth = to_u32(depth)?;
        desc.mipmap_level_count = to_u32(mipmap_level_count.max(1))?;
        desc.array_length = to_u32(array_length.max(1))?;
        desc.sample_count = to_u32(sample_count.max(1))?;
        desc.usage = usage;
        desc.swizzle = decode_swizzle(swizzle)?;
        desc.storage_mode = if is_depth_or_stencil_format(raw_fmt)
            || sample_count > 1
            || texture_type == 4
            || storage_mode == 2
            || storage_mode == 3
        {
            StorageMode::Private
        } else {
            StorageMode::Shared
        };
        let texture = unsafe { handle_ref::<Device>(device, "device")? }
            .new_texture(&desc, None)
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(texture))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_buffer_new_texture(
    buffer: u64,
    width: u64,
    height: u64,
    depth: u64,
    mipmap_level_count: u64,
    array_length: u64,
    sample_count: u64,
    texture_type: u64,
    usage: u32,
    pixel_format: u64,
    swizzle: u32,
    offset: u64,
    bytes_per_row: u64,
    _bytes_per_image: u64,
    _is_linear_spi: u64,
) -> u64 {
    protect(0, || {
        if width == 0 || height == 0 || depth == 0 {
            return Err("buffer texture dimensions must be nonzero".into());
        }
        let buf = unsafe { handle_ref::<OwnedBuffer>(buffer, "buffer")? };
        let pf = PixelFormat::try_from(to_u32(pixel_format)?).map_err(|e| e.to_string())?;
        let parsed_usage = TextureUsage::try_from(usage).map_err(|e| e.to_string())?;
        let tex_type = TextureType::try_from(to_u32(texture_type)?).map_err(|e| e.to_string())?;
        let mut desc = TextureDescriptor::new(tex_type, pf, to_u32(width)?, to_u32(height)?);
        desc.depth = to_u32(depth)?;
        desc.mipmap_level_count = to_u32(mipmap_level_count.max(1))?;
        desc.array_length = to_u32(array_length.max(1))?;
        desc.sample_count = to_u32(sample_count.max(1))?;
        desc.usage = parsed_usage;
        desc.swizzle = decode_swizzle(swizzle)?;
        desc.storage_mode = if buf.contents().is_some() {
            StorageMode::Shared
        } else {
            StorageMode::Private
        };
        let tex = buf
            .new_texture(&desc, None, offset, bytes_per_row)
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(tex))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_texture_new_view(texture: u64, pixel_format: u64) -> u64 {
    protect(0, || {
        let tex = unsafe { handle_ref::<Texture>(texture, "texture")? };
        let pf = PixelFormat::try_from(to_u32(pixel_format)?).map_err(|e| e.to_string())?;
        let d = tex.descriptor();
        let view = tex
            .new_texture_view(pf, d.texture_type, 0..d.mipmap_level_count, 0..d.array_length, None)
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(view))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_texture_new_view_range(
    texture: u64,
    pixel_format: u64,
    texture_type: u64,
    level_start: u64,
    level_len: u64,
    slice_start: u64,
    slice_len: u64,
) -> u64 {
    protect(0, || {
        let tex = unsafe { handle_ref::<Texture>(texture, "texture")? };
        let pf = PixelFormat::try_from(to_u32(pixel_format)?).map_err(|e| e.to_string())?;
        let tt = TextureType::try_from(to_u32(texture_type)?).map_err(|e| e.to_string())?;
        let (ls, ll, ss, sl) = (to_u32(level_start)?, to_u32(level_len)?, to_u32(slice_start)?, to_u32(slice_len)?);
        let view = tex
            .new_texture_view(pf, tt, ls..ls.saturating_add(ll), ss..ss.saturating_add(sl), None)
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(view))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_texture_new_view_swizzle(
    texture: u64,
    pixel_format: u64,
    texture_type: u64,
    level_start: u64,
    level_len: u64,
    slice_start: u64,
    slice_len: u64,
    swizzle: u32,
) -> u64 {
    protect(0, || {
        let tex = unsafe { handle_ref::<Texture>(texture, "texture")? };
        let pf = PixelFormat::try_from(to_u32(pixel_format)?).map_err(|e| e.to_string())?;
        let tt = TextureType::try_from(to_u32(texture_type)?).map_err(|e| e.to_string())?;
        let (ls, ll, ss, sl) = (to_u32(level_start)?, to_u32(level_len)?, to_u32(slice_start)?, to_u32(slice_len)?);
        let view = tex
            .new_texture_view_with_swizzle(
                pf,
                tt,
                ls..ls.saturating_add(ll),
                ss..ss.saturating_add(sl),
                decode_swizzle(swizzle)?,
                None,
            )
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(view))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_texture_swizzle(texture: u64) -> u32 {
    protect(encode_swizzle(TextureSwizzleChannels::DEFAULT), || {
        let tex = unsafe { handle_ref::<Texture>(texture, "texture")? };
        Ok(encode_swizzle(tex.descriptor().swizzle))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_texture_release(texture: u64) {
    protect((), || {
        unsafe { release_handle::<Texture>(texture) };
        Ok(())
    });
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_texture_protection_options(texture: u64) -> u64 {
    protect(0, || {
        let _ = unsafe { handle_ref::<Texture>(texture, "texture")? };
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_texture_info(
    texture: u64,
    info: *mut HmMetalTextureInfo,
) -> i32 {
    protect(1, || {
        if info.is_null() {
            return Err("null texture info pointer".into());
        }
        let tex = unsafe { handle_ref::<Texture>(texture, "texture")? };
        let d = tex.descriptor();
        let raw = tex.device().raw();
        let props = unsafe { raw.instance.get_physical_device_properties(raw.physical_device) };
        let reg_id = ((u64::from(props.vendor_id) << 32) | u64::from(props.device_id)).max(1);
        let sm = storage_mode_to_raw(d.storage_mode);
        unsafe {
            *info = HmMetalTextureInfo {
                device_registry_id: reg_id,
                pixel_format: u64::from(d.pixel_format.as_raw()),
                texture_type: u64::from(d.texture_type.as_raw()),
                width: u64::from(d.width),
                height: u64::from(d.height),
                depth: u64::from(d.depth),
                mipmap_level_count: u64::from(d.mipmap_level_count),
                array_length: u64::from(d.array_length),
                sample_count: u64::from(d.sample_count),
                usage: u64::from(d.usage.as_raw()),
                storage_mode: sm,
                cpu_cache_mode: 0,
                hazard_tracking_mode: 0,
                resource_options: sm << 4,
                allow_gpu_optimized_contents: 1,
            };
        }
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_texture_get_bytes(
    texture: u64,
    output: *mut u8,
    output_len: usize,
    bytes_per_row: u64,
    bytes_per_image: u64,
    region: *const HmMetalRegion,
    mipmap_level: u64,
    slice: u64,
) -> i32 {
    protect(1, || {
        if output.is_null() || region.is_null() {
            return Err("null texture getBytes argument".into());
        }
        let tex = unsafe { handle_ref::<Texture>(texture, "texture")? };
        let r = unsafe { *region };
        let dst = unsafe { std::slice::from_raw_parts_mut(output, output_len) };
        let level = to_u32(mipmap_level)?;
        let slice = to_u32(slice)?;
        let size = [to_u32(r.width)?, to_u32(r.height)?, to_u32(r.depth)?];
        let origin = [to_u32(r.origin_x)?, to_u32(r.origin_y)?, to_u32(r.origin_z)?];
        if tex.descriptor().storage_mode == StorageMode::Private {
            let dev = tex.device();
            let owned_buf = alloc_owned_buffer(dev, output_len as u64, MemoryClass::Shared)?;
            let queue = dev.new_command_queue(1).map_err(|e| e.to_string())?;
            let cb = queue.command_buffer().map_err(|e| e.to_string())?;
            let mut blit = cb.blit_command_encoder().map_err(|e| e.to_string())?;
            blit.copy_from_texture_to_buffer_with_options(
                tex,
                TexturePlace { slice, level, origin },
                size,
                &owned_buf,
                BufferLayout { offset: 0, bytes_per_row, bytes_per_image },
                BlitOption::None,
            )
            .map_err(|e| e.to_string())?;
            blit.end_encoding();
            cb.commit().map_err(|e| e.to_string())?;
            let _ = cb.wait_until_completed();
            let ptr = owned_buf.contents().ok_or_else(|| "staging buffer has no CPU contents".to_string())?;
            unsafe { ptr::copy_nonoverlapping(ptr.as_ptr(), output, output_len) };
        } else {
            tex.get_bytes(
                dst,
                bytes_per_row,
                bytes_per_image,
                Region { origin, size },
                level,
                slice,
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_texture_replace_region(
    texture: u64,
    bytes: *const u8,
    bytes_len: usize,
    bytes_per_row: u64,
    bytes_per_image: u64,
    region: *const HmMetalRegion,
    mipmap_level: u64,
    slice: u64,
) -> i32 {
    protect(1, || {
        if bytes.is_null() || region.is_null() {
            return Err("null texture replaceRegion argument".into());
        }
        let tex = unsafe { handle_ref::<Texture>(texture, "texture")? };
        let r = unsafe { *region };
        let src = unsafe { std::slice::from_raw_parts(bytes, bytes_len) };
        tex.replace_region(
            Region {
                origin: [to_u32(r.origin_x)?, to_u32(r.origin_y)?, to_u32(r.origin_z)?],
                size: [to_u32(r.width)?, to_u32(r.height)?, to_u32(r.depth)?],
            },
            to_u32(mipmap_level)?,
            to_u32(slice)?,
            HostBytes::from(src),
            bytes_per_row,
            bytes_per_image,
        )
        .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_texture_copy_on_command_buffer(
    texture: u64,
    command_buffer: u64,
) -> u64 {
    protect(0, || {
        let src = unsafe { handle_ref::<Texture>(texture, "texture")? };
        let cb = unsafe { handle_ref::<CommandBuffer>(command_buffer, "command buffer")? };
        let d = src.descriptor();
        let mut desc = TextureDescriptor::new(TextureType::Type2D, d.pixel_format, d.width, d.height);
        desc.usage = TextureUsage::SHADER_READ;
        desc.storage_mode = StorageMode::Private;
        let dst = src.device().new_texture(&desc, None).map_err(|e| e.to_string())?;
        let mut blit = cb.blit_command_encoder().map_err(|e| e.to_string())?;
        blit.copy_from_texture(
            src,
            TexturePlace { slice: 0, level: 0, origin: [0, 0, 0] },
            [d.width, d.height, 1],
            &dst,
            TexturePlace { slice: 0, level: 0, origin: [0, 0, 0] },
        )
        .map_err(|e| e.to_string())?;
        blit.end_encoding();
        Ok(owned_handle(dst))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_texture_copy_to_buffer_on_command_buffer(
    texture: u64,
    buffer: u64,
    command_buffer: u64,
    bytes_per_row: u64,
    bytes_per_image: u64,
) -> i32 {
    protect(1, || {
        let src = unsafe { handle_ref::<Texture>(texture, "texture")? };
        let dst = unsafe { handle_ref::<OwnedBuffer>(buffer, "buffer")? };
        let cb = unsafe { handle_ref::<CommandBuffer>(command_buffer, "command buffer")? };
        let d = src.descriptor();
        let mut blit = cb.blit_command_encoder().map_err(|e| e.to_string())?;
        blit.copy_from_texture_to_buffer_with_options(
            src,
            TexturePlace { slice: 0, level: 0, origin: [0, 0, 0] },
            [d.width, d.height, 1],
            dst,
            BufferLayout { offset: 0, bytes_per_row, bytes_per_image },
            BlitOption::None,
        )
        .map_err(|e| e.to_string())?;
        blit.end_encoding();
        Ok(0)
    })
}

// ---------------------------------------------------------------------------
// Buffers
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_new_buffer(
    device: u64,
    bytes: *const u8,
    length: u64,
    options: u64,
) -> u64 {
    protect(0, || {
        let dev = unsafe { handle_ref::<Device>(device, "device")? };
        let storage_bits = (options >> 4) & 0xf;
        let class = if storage_bits == 2 && bytes.is_null() {
            MemoryClass::Private
        } else {
            MemoryClass::Shared
        };
        let owned = alloc_owned_buffer(dev, length, class)?;
        if let Some(ptr) = owned.contents() {
            let len = usize::try_from(length).map_err(|e| e.to_string())?;
            if bytes.is_null() {
                unsafe { ptr::write_bytes(ptr.as_ptr(), 0, len) };
            } else if len > 0 {
                unsafe { ptr::copy_nonoverlapping(bytes, ptr.as_ptr(), len) };
            }
        } else if !bytes.is_null() && length > 0 {
            return Err("private buffer cannot be initialized with CPU bytes".into());
        }
        Ok(owned_handle(owned))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_buffer_release(buffer: u64) {
    protect((), || {
        unsafe { release_handle::<OwnedBuffer>(buffer) };
        Ok(())
    });
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_buffer_length(buffer: u64) -> u64 {
    protect(0, || Ok(unsafe { handle_ref::<OwnedBuffer>(buffer, "buffer")? }.length()))
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_buffer_contents(buffer: u64) -> *mut c_void {
    protect(ptr::null_mut(), || {
        let contents = unsafe { handle_ref::<OwnedBuffer>(buffer, "buffer")? }
            .contents()
            .ok_or_else(|| "buffer has no CPU contents".to_string())?;
        Ok(contents.as_ptr().cast::<c_void>())
    })
}

// ---------------------------------------------------------------------------
// Libraries & Functions
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_new_library_with_data(
    device: u64,
    data: *const u8,
    data_len: usize,
) -> u64 {
    protect(0, || {
        if data.is_null() || data_len == 0 {
            return Err("library data is empty".into());
        }
        let raw_bytes = unsafe { std::slice::from_raw_parts(data, data_len) };
        let bytes = if raw_bytes.starts_with(b"MTLB") {
            raw_bytes
        } else if let Some(pos) = raw_bytes.windows(4).position(|w| w == b"MTLB") {
            &raw_bytes[pos..]
        } else {
            return Err(format!("library data missing MTLB magic (len={data_len})"));
        };
        let _dev = unsafe { handle_ref::<Device>(device, "device")? };
        let mut owned = normalize_mtlb_extended_header(bytes);
        let candidate = owned.as_deref().unwrap_or(bytes);
        if let Some(upgraded) = crate::air_v1_to_v2::upgrade_mtlb_bitcode_v1_to_v2(candidate) {
            owned = Some(upgraded);
        }
        let library = Library::from_metallib(owned.as_deref().unwrap_or(bytes))
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(library))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_new_library_with_source(
    device: u64,
    source: *const u8,
    source_len: usize,
) -> u64 {
    static AIR_CACHE: OnceLock<Mutex<HashMap<String, Vec<u8>>>> = OnceLock::new();
    protect(0, || {
        if source.is_null() || source_len == 0 {
            return Err("MSL source is empty".into());
        }
        let bytes = unsafe { std::slice::from_raw_parts(source, source_len) };
        let src = std::str::from_utf8(bytes)
            .map_err(|e| format!("MSL source is not valid UTF-8: {e}"))?;
        let _dev = unsafe { handle_ref::<Device>(device, "device")? };
        let cache = AIR_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        let air = if let Some(hit) = cache.lock().ok().and_then(|m| m.get(src).cloned()) {
            hit
        } else {
            let compiled = crate::msl_compiler::compile_msl_to_air(src)?;
            if let Ok(mut m) = cache.lock() {
                if m.len() >= 256 {
                    m.clear();
                }
                m.insert(src.to_owned(), compiled.clone());
            }
            compiled
        };
        let library = Library::from_air(&air).map_err(|e| e.to_string())?;
        Ok(owned_handle(library))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_library_release(library: u64) {
    protect((), || {
        unsafe { release_handle::<Library>(library) };
        Ok(())
    });
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_library_new_function(
    library: u64,
    name: *const c_char,
) -> u64 {
    protect(0, || {
        if name.is_null() {
            return Err("null function name".into());
        }
        let name = unsafe { CStr::from_ptr(name) }.to_str().map_err(|e| e.to_string())?;
        let func = unsafe { handle_ref::<Library>(library, "library")? }
            .function(name)
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(RuntimeFunctionDescriptor::new(func)))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_library_new_function_descriptor(
    library: u64,
    name: *const c_char,
    options: u64,
    has_constant_values: u64,
    constants: *const HmMetalFunctionConstantValue,
    constant_count: u64,
) -> u64 {
    protect(0, || {
        if name.is_null() || (constant_count != 0 && constants.is_null()) {
            return Err("null function descriptor argument".into());
        }
        let name = unsafe { CStr::from_ptr(name) }.to_str().map_err(|e| e.to_string())?;
        let _options = FunctionOptions::try_from(to_u32(options)?).map_err(|e| e.to_string())?;
        let func = unsafe { handle_ref::<Library>(library, "library")? }
            .function(name)
            .map_err(|e| e.to_string())?;
        let mut descriptor = RuntimeFunctionDescriptor::new(func);
        if has_constant_values != 0 {
            let count = usize::try_from(constant_count).map_err(|e| e.to_string())?;
            let borrowed = if count == 0 {
                &[][..]
            } else {
                unsafe { std::slice::from_raw_parts(constants, count) }
            };
            let mut values = FunctionConstantValues::defaults();
            for c in borrowed {
                if c.bytes.is_null() {
                    return Err("null function constant bytes".into());
                }
                let byte_count = usize::try_from(c.byte_count).map_err(|e| e.to_string())?;
                let ty = DataType::try_from(to_u32(c.data_type)?).map_err(|e| e.to_string())?;
                let bytes = unsafe { std::slice::from_raw_parts(c.bytes, byte_count) };
                let value = FunctionConstantValue::new(ty, bytes.to_vec());
                if c.use_index != 0 {
                    values = values.with_index(to_u32(c.index)?, value);
                } else {
                    if c.name.is_null() {
                        return Err("named function constant has null name".into());
                    }
                    let cname = unsafe { CStr::from_ptr(c.name) }.to_str().map_err(|e| e.to_string())?;
                    values = values.with_name(cname, value);
                }
            }
            descriptor.constants = values;
            descriptor.specialized = true;
        }
        Ok(owned_handle(descriptor))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_function_release(function: u64) {
    protect((), || {
        unsafe { release_handle::<Function>(function) };
        Ok(())
    });
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_function_type(function: u64) -> u64 {
    protect(0, || {
        let stage = unsafe { handle_ref::<Function>(function, "function")? }
            .function
            .info()
            .stage;
        Ok(match stage {
            FunctionStage::Vertex => 1,
            FunctionStage::Fragment => 2,
            FunctionStage::Kernel => 3,
            FunctionStage::Visible => 5,
            FunctionStage::Intersection => 6,
            FunctionStage::Mesh => 7,
            FunctionStage::Object => 8,
            _ => 0,
        })
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_function_name(
    function: u64,
    output: *mut c_char,
    output_len: usize,
) -> i32 {
    protect(1, || {
        let name = unsafe { handle_ref::<Function>(function, "function")? }
            .function
            .info()
            .name;
        unsafe { copy_c_string_out(name, output, output_len)? };
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_function_vertex_attributes(
    function: u64,
    out: *mut HmMetalVertexAttrReflection,
    capacity: usize,
) -> usize {
    protect(0, || {
        let func = unsafe { handle_ref::<Function>(function, "function")? };
        let props = func
            .function
            .properties(&metal2vulkan::Budget::standard())
            .map_err(|e| e.to_string())?;
        let Some(attrs) = props.vertex_attributes() else {
            return Ok(0);
        };
        if !out.is_null() && capacity > 0 {
            let n = attrs.len().min(capacity);
            let slice = unsafe { std::slice::from_raw_parts_mut(out, n) };
            for (dst, attr) in slice.iter_mut().zip(attrs.iter()) {
                *dst = HmMetalVertexAttrReflection::default();
                write_fixed_c_str(&mut dst.name, attr.name());
                dst.attribute_index = u64::from(attr.attribute_index());
                dst.attribute_type = u64::from(attr.attribute_type().as_raw());
                dst.active = u8::from(attr.is_active());
                dst.patch_data = u8::from(attr.is_patch_data());
                dst.patch_control_point_data = u8::from(attr.is_patch_control_point_data());
            }
        }
        Ok(attrs.len())
    })
}

// ---------------------------------------------------------------------------
// Pipelines, Samplers, Depth-Stencil States
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_new_render_pipeline_ex(
    device: u64,
    vertex: u64,
    fragment: u64,
    attachment_info: *const HmMetalColorAttachmentInfo,
    attributes: *const HmMetalVertexAttributeInfo,
    attribute_count: u64,
    layouts: *const HmMetalVertexLayoutInfo,
    layout_count: u64,
    depth_pixel_format: u64,
    stencil_pixel_format: u64,
    raster_sample_count: u64,
) -> u64 {
    protect(0, || {
        if attachment_info.is_null() {
            return Err("null render pipeline color attachment".into());
        }
        let vertex = unsafe { handle_ref::<Function>(vertex, "vertex function")? };
        let mut desc = RenderPipelineDescriptor::new(StageSource::Function(vertex.clone()));
        desc.fragment = if fragment != 0 {
            Some(StageSource::Function(
                unsafe { handle_ref::<Function>(fragment, "fragment function")? }.clone(),
            ))
        } else {
            None
        };
        let attachments = unsafe { std::slice::from_raw_parts(attachment_info, 8) };
        for (slot, info) in desc.color_attachments.iter_mut().zip(attachments) {
            if info.pixel_format == 0 {
                continue;
            }
            let pf = PixelFormat::try_from(to_u32(info.pixel_format)?).map_err(|e| e.to_string())?;
            let mut color = ColorAttachmentDescriptor::new(pf);
            color.blending_enabled = info.blending_enabled != 0;
            color.source_rgb_blend_factor =
                BlendFactor::try_from(to_u32(info.source_rgb_blend_factor)?).map_err(|e| e.to_string())?;
            color.destination_rgb_blend_factor =
                BlendFactor::try_from(to_u32(info.destination_rgb_blend_factor)?).map_err(|e| e.to_string())?;
            color.rgb_blend_operation =
                BlendOperation::try_from(to_u32(info.rgb_blend_operation)?).map_err(|e| e.to_string())?;
            color.source_alpha_blend_factor =
                BlendFactor::try_from(to_u32(info.source_alpha_blend_factor)?).map_err(|e| e.to_string())?;
            color.destination_alpha_blend_factor =
                BlendFactor::try_from(to_u32(info.destination_alpha_blend_factor)?).map_err(|e| e.to_string())?;
            color.alpha_blend_operation =
                BlendOperation::try_from(to_u32(info.alpha_blend_operation)?).map_err(|e| e.to_string())?;
            color.write_mask =
                ColorWriteMask::try_from(to_u32(info.write_mask)?).map_err(|e| e.to_string())?;
            *slot = Some(color);
        }
        if depth_pixel_format != 0 {
            desc.depth_format = Some(PixelFormat::try_from(to_u32(depth_pixel_format)?).map_err(|e| e.to_string())?);
        }
        if stencil_pixel_format != 0 {
            desc.stencil_format = Some(PixelFormat::try_from(to_u32(stencil_pixel_format)?).map_err(|e| e.to_string())?);
        }
        if raster_sample_count > 1 {
            desc.raster_sample_count = to_u32(raster_sample_count)?;
        }
        if attribute_count != 0 {
            if attributes.is_null() || (layout_count != 0 && layouts.is_null()) {
                return Err("null vertex descriptor array".into());
            }
            let ac = usize::try_from(attribute_count).map_err(|e| e.to_string())?;
            let lc = usize::try_from(layout_count).map_err(|e| e.to_string())?;
            let attrs = unsafe { std::slice::from_raw_parts(attributes, ac) };
            let lays = if lc == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(layouts, lc) } };
            let mut vd = VertexDescriptor::new();
            for a in attrs {
                vd.attributes.insert(
                    to_u32(a.index)?,
                    VertexAttributeDescriptor::new(
                        VertexFormat::try_from(to_u32(a.format)?).map_err(|e| e.to_string())?,
                        to_u32(a.offset)?,
                        to_u32(a.buffer_index)?,
                    ),
                );
            }
            for l in lays {
                let stride = if l.stride == u64::MAX { None } else { Some(to_u32(l.stride)?) };
                let mut conv = VertexBufferLayoutDescriptor::new(stride);
                conv.step_function =
                    VertexStepFunction::try_from(to_u32(l.step_function)?).map_err(|e| e.to_string())?;
                conv.step_rate = to_u32(l.step_rate)?;
                vd.layouts.insert(to_u32(l.buffer_index)?, conv);
            }
            desc.vertex_descriptor = Some(vd);
        } else if let Some(fb) = fallback_vertex_descriptor_from_function(vertex) {
            desc.vertex_descriptor = Some(fb);
        }
        let pipeline = unsafe { handle_ref::<Device>(device, "device")? }
            .new_render_pipeline_state(&desc, alloc_sampler_ids)
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(pipeline))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_pipeline_release(pipeline: u64) {
    protect((), || {
        unsafe { release_handle::<RenderPipelineState>(pipeline) };
        Ok(())
    });
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_new_compute_pipeline(
    device: u64,
    compute_function: u64,
) -> u64 {
    protect(0, || {
        let dev = unsafe { handle_ref::<Device>(device, "device")? };
        let func = unsafe { handle_ref::<Function>(compute_function, "compute function")? };
        let desc = ComputePipelineDescriptor::new(StageSource::Function(func.clone()));
        let pso = dev
            .new_compute_pipeline_state(&desc, alloc_sampler_ids)
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(pso))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_compute_pipeline_release(pipeline: u64) {
    protect((), || {
        unsafe { release_handle::<ComputePipelineState>(pipeline) };
        Ok(())
    });
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_compute_pipeline_max_total_threads(pipeline: u64) -> u64 {
    protect(0, || {
        Ok(u64::from(
            unsafe { handle_ref::<ComputePipelineState>(pipeline, "compute pipeline")? }
                .max_total_threads_per_threadgroup(),
        ))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_compute_pipeline_thread_execution_width(pipeline: u64) -> u64 {
    protect(0, || {
        Ok(u64::from(
            unsafe { handle_ref::<ComputePipelineState>(pipeline, "compute pipeline")? }
                .thread_execution_width(),
        ))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_compute_pipeline_static_threadgroup_memory(pipeline: u64) -> u64 {
    protect(0, || {
        Ok(u64::from(
            unsafe { handle_ref::<ComputePipelineState>(pipeline, "compute pipeline")? }
                .static_threadgroup_memory_length(),
        ))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_new_sampler(
    device: u64,
    info: *const HmMetalSamplerInfo,
) -> u64 {
    protect(0, || {
        if info.is_null() {
            return Err("null sampler descriptor".into());
        }
        let info = unsafe { *info };
        let mut desc = SamplerDescriptor::new();
        desc.min_filter = SamplerMinMagFilter::try_from(to_u32(info.min_filter)?).map_err(|e| e.to_string())?;
        desc.mag_filter = SamplerMinMagFilter::try_from(to_u32(info.mag_filter)?).map_err(|e| e.to_string())?;
        desc.mip_filter = SamplerMipFilter::try_from(to_u32(info.mip_filter)?).map_err(|e| e.to_string())?;
        desc.s_address_mode = SamplerAddressMode::try_from(to_u32(info.s_address_mode)?).map_err(|e| e.to_string())?;
        desc.t_address_mode = SamplerAddressMode::try_from(to_u32(info.t_address_mode)?).map_err(|e| e.to_string())?;
        desc.r_address_mode = SamplerAddressMode::try_from(to_u32(info.r_address_mode)?).map_err(|e| e.to_string())?;
        desc.border_color = SamplerBorderColor::try_from(to_u32(info.border_color)?).map_err(|e| e.to_string())?;
        desc.normalized_coordinates = info.normalized_coordinates != 0;
        desc.lod_min_clamp = info.lod_min_clamp;
        desc.lod_max_clamp = info.lod_max_clamp;
        desc.lod_average = info.lod_average != 0;
        desc.max_anisotropy = to_u32(info.max_anisotropy)?;
        desc.compare_function = CompareFunction::try_from(to_u32(info.compare_function)?).map_err(|e| e.to_string())?;
        desc.reduction_mode = SamplerReductionMode::try_from(to_u32(info.reduction_mode)?).map_err(|e| e.to_string())?;
        let sampler = unsafe { handle_ref::<Device>(device, "device")? }
            .new_sampler_state(&desc, next_sampler_index())
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(sampler))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_sampler_release(sampler: u64) {
    protect((), || {
        unsafe { release_handle::<SamplerState>(sampler) };
        Ok(())
    });
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_new_depth_stencil_state(
    device: u64,
    info: *const HmMetalDepthStencilInfo,
) -> u64 {
    protect(0, || {
        if info.is_null() {
            return Err("null depth stencil descriptor".into());
        }
        let info = unsafe { *info };
        fn make_stencil(s: HmMetalStencilInfo) -> Result<StencilDescriptor, String> {
            let mut out = StencilDescriptor::default();
            out.stencil_compare_function =
                CompareFunction::try_from(to_u32(s.compare_function)?).map_err(|e| e.to_string())?;
            out.stencil_failure_operation =
                StencilOperation::try_from(to_u32(s.stencil_failure_operation)?).map_err(|e| e.to_string())?;
            out.depth_failure_operation =
                StencilOperation::try_from(to_u32(s.depth_failure_operation)?).map_err(|e| e.to_string())?;
            out.depth_stencil_pass_operation =
                StencilOperation::try_from(to_u32(s.depth_stencil_pass_operation)?).map_err(|e| e.to_string())?;
            out.read_mask = s.read_mask;
            out.write_mask = s.write_mask;
            Ok(out)
        }
        let mut desc = DepthStencilDescriptor::default();
        desc.depth_compare_function =
            CompareFunction::try_from(to_u32(info.depth_compare_function)?).map_err(|e| e.to_string())?;
        desc.depth_write_enabled = info.depth_write_enabled != 0;
        if info.has_front_stencil != 0 {
            desc.front_face_stencil = make_stencil(info.front_stencil)?;
        }
        if info.has_back_stencil != 0 {
            desc.back_face_stencil = make_stencil(info.back_stencil)?;
        }
        let state = unsafe { handle_ref::<Device>(device, "device")? }.new_depth_stencil_state(&desc);
        Ok(owned_handle(state))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_depth_stencil_release(state: u64) {
    protect((), || {
        unsafe { release_handle::<DepthStencilState>(state) };
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// Command Queue & Command Buffer
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_queue_release(queue: u64) {
    protect((), || {
        unsafe { release_handle::<CommandQueue>(queue) };
        Ok(())
    });
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_queue_command_buffer(queue: u64) -> u64 {
    protect(0, || {
        let cb = unsafe { handle_ref::<CommandQueue>(queue, "command queue")? }
            .command_buffer()
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(cb))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_command_buffer_release(command_buffer: u64) {
    protect((), || {
        unsafe { release_handle::<CommandBuffer>(command_buffer) };
        Ok(())
    });
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_command_buffer_commit(command_buffer: u64) -> i32 {
    protect(1, || {
        unsafe { handle_ref::<CommandBuffer>(command_buffer, "command buffer")? }
            .commit()
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_command_buffer_wait(
    command_buffer: u64,
    _timeout_ms: u64,
) -> i32 {
    protect(1, || {
        let cb = unsafe { handle_ref::<CommandBuffer>(command_buffer, "command buffer")? };
        let _ = cb.wait_until_completed();
        if cb.status() == CommandBufferStatus::Error {
            return Err(format!("{:?}", cb.error()));
        }
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_command_buffer_status(command_buffer: u64) -> i32 {
    protect(-1, || {
        Ok(command_buffer_status_raw(
            unsafe { handle_ref::<CommandBuffer>(command_buffer, "command buffer")? }.status(),
        ))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_command_buffer_error(
    command_buffer: u64,
    output: *mut c_char,
    output_len: usize,
) -> i32 {
    protect(1, || {
        let cb = unsafe { handle_ref::<CommandBuffer>(command_buffer, "command buffer")? };
        let msg = if let Some(err) = cb.error() {
            format!("{err:?}")
        } else {
            String::new()
        };
        unsafe { copy_c_string_out(&msg, output, output_len)? };
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_command_buffer_set_protection_options(
    command_buffer: u64,
    _options: u64,
) -> i32 {
    protect(1, || {
        let _ = unsafe { handle_ref::<CommandBuffer>(command_buffer, "command buffer")? };
        Ok(0)
    })
}

// ---------------------------------------------------------------------------
// Render Command Encoder
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_command_buffer_render_encoder_ex(
    command_buffer: u64,
    pass_info: *const HmMetalRenderPassInfoEx,
) -> u64 {
    protect(0, || {
        if pass_info.is_null() {
            return Err("null render pass descriptor".into());
        }
        let info = unsafe { *pass_info };
        let mut pass = RenderPassDescriptor::default();
        for (color, slot) in pass.color_attachments.iter_mut().zip(info.colors) {
            if slot.base.texture == 0 {
                continue;
            }
            color.texture = Some(unsafe { handle_ref::<Texture>(slot.base.texture, "texture")? }.clone());
            color.level = to_u32(slot.base.level)?;
            color.slice = to_u32(slot.base.slice)?;
            color.depth_plane = to_u32(slot.base.depth_plane)?;
            if slot.resolve_texture != 0 {
                color.resolve_texture = Some(
                    unsafe { handle_ref::<Texture>(slot.resolve_texture, "resolve texture")? }.clone(),
                );
                color.resolve_level = to_u32(slot.resolve_level)?;
                color.resolve_slice = to_u32(slot.resolve_slice)?;
                color.resolve_depth_plane = to_u32(slot.resolve_depth_plane)?;
            }
            color.load_action = load_action_from_raw(slot.base.load_action)?;
            color.store_action = store_action_from_raw(slot.base.store_action)?;
            color.clear_color = ClearColor::new(
                slot.base.clear_red,
                slot.base.clear_green,
                slot.base.clear_blue,
                slot.base.clear_alpha,
            );
        }
        if info.depth.texture != 0 {
            let d = &mut pass.depth_attachment;
            d.texture = Some(unsafe { handle_ref::<Texture>(info.depth.texture, "depth texture")? }.clone());
            d.level = to_u32(info.depth.level)?;
            d.slice = to_u32(info.depth.slice)?;
            if info.depth.resolve_texture != 0 {
                d.resolve_texture = Some(
                    unsafe { handle_ref::<Texture>(info.depth.resolve_texture, "depth resolve texture")? }.clone(),
                );
                d.resolve_level = to_u32(info.depth.resolve_level)?;
                d.resolve_slice = to_u32(info.depth.resolve_slice)?;
                d.resolve_depth_plane = to_u32(info.depth.resolve_depth_plane)?;
            }
            d.load_action = load_action_from_raw(info.depth.load_action)?;
            d.store_action = store_action_from_raw(info.depth.store_action)?;
            d.clear_depth = info.depth.clear_depth;
        }
        if info.stencil.texture != 0 {
            let s = &mut pass.stencil_attachment;
            s.texture = Some(unsafe { handle_ref::<Texture>(info.stencil.texture, "stencil texture")? }.clone());
            s.level = to_u32(info.stencil.level)?;
            s.slice = to_u32(info.stencil.slice)?;
            if info.stencil.resolve_texture != 0 {
                s.resolve_texture = Some(
                    unsafe { handle_ref::<Texture>(info.stencil.resolve_texture, "stencil resolve texture")? }.clone(),
                );
                s.resolve_level = to_u32(info.stencil.resolve_level)?;
                s.resolve_slice = to_u32(info.stencil.resolve_slice)?;
                s.resolve_depth_plane = to_u32(info.stencil.resolve_depth_plane)?;
            }
            s.load_action = load_action_from_raw(info.stencil.load_action)?;
            s.store_action = store_action_from_raw(info.stencil.store_action)?;
            s.clear_stencil = info.stencil.clear_stencil;
        }
        pass.render_target_array_length = to_u32(info.render_target_array_length)?;
        pass.render_target_width = to_u32(info.render_target_width)?;
        pass.render_target_height = to_u32(info.render_target_height)?;
        pass.default_raster_sample_count = to_u32(info.default_raster_sample_count)?;
        let encoder = unsafe { handle_ref::<CommandBuffer>(command_buffer, "command buffer")? }
            .render_command_encoder(&pass)
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(encoder))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_release(encoder: u64) {
    protect((), || {
        unsafe { release_handle::<RenderCommandEncoder>(encoder) };
        Ok(())
    });
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_end(encoder: u64) -> i32 {
    protect(1, || {
        let enc = unsafe { take_handle::<RenderCommandEncoder>(encoder) }
            .ok_or_else(|| format!("invalid render encoder handle {encoder:#x}"))?;
        (*enc).end_encoding();
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_pipeline(encoder: u64, pipeline: u64) -> i32 {
    protect(1, || {
        let pso = unsafe { handle_ref::<RenderPipelineState>(pipeline, "pipeline")? };
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_render_pipeline_state(pso)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_viewport(
    encoder: u64,
    origin_x: f64,
    origin_y: f64,
    width: f64,
    height: f64,
    znear: f64,
    zfar: f64,
) -> i32 {
    protect(1, || {
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_viewport(Viewport { origin_x, origin_y, width, height, znear, zfar })
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_scissor(
    encoder: u64,
    x: u64,
    y: u64,
    width: u64,
    height: u64,
) -> i32 {
    protect(1, || {
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_scissor_rect(ScissorRect { x, y, width, height });
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_buffer(
    encoder: u64,
    buffer: u64,
    offset: u64,
    index: u64,
    fragment: u64,
) -> i32 {
    protect(1, || {
        let buf = if buffer == 0 {
            None
        } else {
            Some(&**unsafe { handle_ref::<OwnedBuffer>(buffer, "buffer")? })
        };
        let idx = to_u32(index)?;
        let enc = unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? };
        if fragment != 0 {
            enc.set_fragment_buffer(buf, offset, idx)
        } else {
            enc.set_vertex_buffer(buf, offset, idx)
        }
        .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_buffer_offset(
    encoder: u64,
    offset: u64,
    index: u64,
    fragment: u64,
) -> i32 {
    protect(1, || {
        let idx = to_u32(index)?;
        let enc = unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? };
        if fragment != 0 {
            enc.set_fragment_buffer_offset(offset, idx)
        } else {
            enc.set_vertex_buffer_offset(offset, idx)
        }
        .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_bytes(
    encoder: u64,
    bytes: *const u8,
    length: u64,
    index: u64,
    fragment: u64,
) -> i32 {
    protect(1, || {
        if bytes.is_null() && length > 0 {
            return Err("null inline bytes pointer".into());
        }
        let len = usize::try_from(length).map_err(|e| e.to_string())?;
        let slice = if len == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(bytes, len) } };
        let idx = to_u32(index)?;
        let enc = unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? };
        if fragment != 0 {
            enc.set_fragment_bytes(slice, idx)
        } else {
            enc.set_vertex_bytes(slice, idx)
        }
        .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_vertex_texture(
    encoder: u64,
    texture: u64,
    index: u64,
) -> i32 {
    protect(1, || {
        let tex = if texture == 0 {
            None
        } else {
            let t = unsafe { handle_ref::<Texture>(texture, "texture")? };
            let sid = crate::gpu::bridge::hm_gpu_texture_get_iosurface_id(texture);
            if sid != 0 {
                sync_iosurface_cpu_if_needed(sid, t);
            }
            Some(t)
        };
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_vertex_texture(tex, to_u32(index)?)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_fragment_texture(
    encoder: u64,
    texture: u64,
    index: u64,
) -> i32 {
    protect(1, || {
        let tex = if texture == 0 {
            None
        } else {
            let t = unsafe { handle_ref::<Texture>(texture, "texture")? };
            let sid = crate::gpu::bridge::hm_gpu_texture_get_iosurface_id(texture);
            if sid != 0 {
                sync_iosurface_cpu_if_needed(sid, t);
            }
            Some(t)
        };
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_fragment_texture(tex, to_u32(index)?)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_vertex_sampler(
    encoder: u64,
    sampler: u64,
    index: u64,
) -> i32 {
    protect(1, || {
        let s = if sampler == 0 {
            None
        } else {
            Some(unsafe { handle_ref::<SamplerState>(sampler, "sampler")? })
        };
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_vertex_sampler_state(s, to_u32(index)?)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_fragment_sampler(
    encoder: u64,
    sampler: u64,
    index: u64,
) -> i32 {
    protect(1, || {
        let s = if sampler == 0 {
            None
        } else {
            Some(unsafe { handle_ref::<SamplerState>(sampler, "sampler")? })
        };
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_fragment_sampler_state(s, to_u32(index)?)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_depth_stencil_state(
    encoder: u64,
    state: u64,
) -> i32 {
    protect(1, || {
        let s = if state == 0 {
            None
        } else {
            Some(unsafe { handle_ref::<DepthStencilState>(state, "depth stencil state")? })
        };
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_depth_stencil_state(s)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_stencil_reference_value(
    encoder: u64,
    value: u32,
) -> i32 {
    protect(1, || {
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_stencil_reference_value(value);
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_stencil_reference_values(
    encoder: u64,
    front: u32,
    back: u32,
) -> i32 {
    protect(1, || {
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_stencil_front_back_reference_value(front, back);
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_cull_mode(encoder: u64, mode: u64) -> i32 {
    protect(1, || {
        let mode = CullMode::try_from(to_u32(mode)?).map_err(|e| e.to_string())?;
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }.set_cull_mode(mode);
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_front_facing_winding(
    encoder: u64,
    winding: u64,
) -> i32 {
    protect(1, || {
        let w = Winding::try_from(to_u32(winding)?).map_err(|e| e.to_string())?;
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_front_facing_winding(w);
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_triangle_fill_mode(
    encoder: u64,
    mode: u64,
) -> i32 {
    protect(1, || {
        let m = TriangleFillMode::try_from(to_u32(mode)?).map_err(|e| e.to_string())?;
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_triangle_fill_mode(m)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_depth_clip_mode(
    encoder: u64,
    mode: u64,
) -> i32 {
    protect(1, || {
        let m = DepthClipMode::try_from(to_u32(mode)?).map_err(|e| e.to_string())?;
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_depth_clip_mode(m)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_blend_color(
    encoder: u64,
    red: f32,
    green: f32,
    blue: f32,
    alpha: f32,
) -> i32 {
    protect(1, || {
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_blend_color(red, green, blue, alpha);
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_color_store_action(
    encoder: u64,
    action: u64,
    index: u64,
) -> i32 {
    protect(1, || {
        let parsed = store_action_from_raw(action)?;
        let idx = usize::try_from(index).map_err(|e| e.to_string())?;
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_color_store_action(parsed, idx)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_depth_store_action(
    encoder: u64,
    action: u64,
) -> i32 {
    protect(1, || {
        let parsed = store_action_from_raw(action)?;
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_depth_store_action(parsed)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_stencil_store_action(
    encoder: u64,
    action: u64,
) -> i32 {
    protect(1, || {
        let parsed = store_action_from_raw(action)?;
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_stencil_store_action(parsed)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_draw(
    encoder: u64,
    primitive_type: u64,
    vertex_start: u64,
    vertex_count: u64,
    instance_count: u64,
    base_instance: u64,
) -> i32 {
    protect(1, || {
        let pt = PrimitiveType::try_from(to_u32(primitive_type)?).map_err(|e| e.to_string())?;
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .draw_primitives(
                pt,
                to_u32(vertex_start)?,
                to_u32(vertex_count)?,
                to_u32(instance_count)?,
                to_u32(base_instance)?,
            )
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_draw_indexed(
    encoder: u64,
    primitive_type: u64,
    index_count: u64,
    index_type: u64,
    index_buffer: u64,
    index_buffer_offset: u64,
    instance_count: u64,
    base_vertex: i64,
    base_instance: u64,
) -> i32 {
    protect(1, || {
        let pt = PrimitiveType::try_from(to_u32(primitive_type)?).map_err(|e| e.to_string())?;
        let it = IndexType::try_from(to_u32(index_type)?).map_err(|e| e.to_string())?;
        let ib = unsafe { handle_ref::<OwnedBuffer>(index_buffer, "index buffer")? };
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .draw_indexed_primitives(
                pt,
                to_u32(index_count)?,
                IndexBuffer {
                    buffer: ib,
                    offset: index_buffer_offset,
                    index_type: it,
                },
                to_u32(instance_count)?,
                i32::try_from(base_vertex).map_err(|e| e.to_string())?,
                to_u32(base_instance)?,
            )
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

// ---------------------------------------------------------------------------
// Blit Command Encoder
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_command_buffer_blit_encoder(command_buffer: u64) -> u64 {
    protect(0, || {
        let enc = unsafe { handle_ref::<CommandBuffer>(command_buffer, "command buffer")? }
            .blit_command_encoder()
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(enc))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_blit_release(encoder: u64) {
    protect((), || {
        unsafe { release_handle::<BlitCommandEncoder>(encoder) };
        Ok(())
    });
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_blit_end(encoder: u64) -> i32 {
    protect(1, || {
        let enc = unsafe { take_handle::<BlitCommandEncoder>(encoder) }
            .ok_or_else(|| format!("invalid blit encoder handle {encoder:#x}"))?;
        (*enc).end_encoding();
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_blit_copy_buffer_to_buffer(
    encoder: u64,
    src_buffer: u64,
    src_offset: u64,
    dst_buffer: u64,
    dst_offset: u64,
    size: u64,
) -> i32 {
    protect(1, || {
        let src = unsafe { handle_ref::<OwnedBuffer>(src_buffer, "source buffer")? };
        let dst = unsafe { handle_ref::<OwnedBuffer>(dst_buffer, "destination buffer")? };
        unsafe { handle_mut::<BlitCommandEncoder>(encoder, "blit encoder")? }
            .copy_from_buffer_to_buffer(src, src_offset, dst, dst_offset, size)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_blit_copy_buffer_to_texture(
    encoder: u64,
    src_buffer: u64,
    src_offset: u64,
    src_bytes_per_row: u64,
    src_bytes_per_image: u64,
    w: u64,
    h: u64,
    d: u64,
    dst_texture: u64,
    dst_slice: u64,
    dst_level: u64,
    dst_x: u64,
    dst_y: u64,
    dst_z: u64,
) -> i32 {
    protect(1, || {
        let src = unsafe { handle_ref::<OwnedBuffer>(src_buffer, "source buffer")? };
        let dst = unsafe { handle_ref::<Texture>(dst_texture, "destination texture")? };
        unsafe { handle_mut::<BlitCommandEncoder>(encoder, "blit encoder")? }
            .copy_from_buffer(
                src,
                BufferLayout {
                    offset: src_offset,
                    bytes_per_row: src_bytes_per_row,
                    bytes_per_image: src_bytes_per_image,
                },
                [to_u32(w)?, to_u32(h)?, to_u32(d)?],
                dst,
                TexturePlace {
                    slice: to_u32(dst_slice)?,
                    level: to_u32(dst_level)?,
                    origin: [to_u32(dst_x)?, to_u32(dst_y)?, to_u32(dst_z)?],
                },
            )
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_blit_copy_texture_to_buffer(
    encoder: u64,
    src_texture: u64,
    src_slice: u64,
    src_level: u64,
    src_x: u64,
    src_y: u64,
    src_z: u64,
    w: u64,
    h: u64,
    d: u64,
    dst_buffer: u64,
    dst_offset: u64,
    dst_bytes_per_row: u64,
    dst_bytes_per_image: u64,
) -> i32 {
    protect(1, || {
        let src = unsafe { handle_ref::<Texture>(src_texture, "source texture")? };
        let dst = unsafe { handle_ref::<OwnedBuffer>(dst_buffer, "destination buffer")? };
        unsafe { handle_mut::<BlitCommandEncoder>(encoder, "blit encoder")? }
            .copy_from_texture_to_buffer(
                src,
                TexturePlace {
                    slice: to_u32(src_slice)?,
                    level: to_u32(src_level)?,
                    origin: [to_u32(src_x)?, to_u32(src_y)?, to_u32(src_z)?],
                },
                [to_u32(w)?, to_u32(h)?, to_u32(d)?],
                dst,
                BufferLayout {
                    offset: dst_offset,
                    bytes_per_row: dst_bytes_per_row,
                    bytes_per_image: dst_bytes_per_image,
                },
            )
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_blit_copy_texture_to_texture(
    encoder: u64,
    src_texture: u64,
    src_slice: u64,
    src_level: u64,
    src_x: u64,
    src_y: u64,
    src_z: u64,
    w: u64,
    h: u64,
    d: u64,
    dst_texture: u64,
    dst_slice: u64,
    dst_level: u64,
    dst_x: u64,
    dst_y: u64,
    dst_z: u64,
) -> i32 {
    protect(1, || {
        let src = unsafe { handle_ref::<Texture>(src_texture, "source texture")? };
        let dst = unsafe { handle_ref::<Texture>(dst_texture, "destination texture")? };
        unsafe { handle_mut::<BlitCommandEncoder>(encoder, "blit encoder")? }
            .copy_from_texture(
                src,
                TexturePlace {
                    slice: to_u32(src_slice)?,
                    level: to_u32(src_level)?,
                    origin: [to_u32(src_x)?, to_u32(src_y)?, to_u32(src_z)?],
                },
                [to_u32(w)?, to_u32(h)?, to_u32(d)?],
                dst,
                TexturePlace {
                    slice: to_u32(dst_slice)?,
                    level: to_u32(dst_level)?,
                    origin: [to_u32(dst_x)?, to_u32(dst_y)?, to_u32(dst_z)?],
                },
            )
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_blit_fill_buffer(
    encoder: u64,
    buffer: u64,
    location: u64,
    length: u64,
    value: u8,
) -> i32 {
    protect(1, || {
        let buf = unsafe { handle_ref::<OwnedBuffer>(buffer, "fill buffer")? };
        unsafe { handle_mut::<BlitCommandEncoder>(encoder, "blit encoder")? }
            .fill_buffer(buf, location..location.saturating_add(length), value)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_blit_generate_mipmaps(encoder: u64, texture: u64) -> i32 {
    protect(1, || {
        let tex = unsafe { handle_ref::<Texture>(texture, "texture")? };
        unsafe { handle_mut::<BlitCommandEncoder>(encoder, "blit encoder")? }
            .generate_mipmaps(tex)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

// ---------------------------------------------------------------------------
// Compute Command Encoder
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_command_buffer_compute_encoder(
    command_buffer: u64,
    dispatch_type: u64,
) -> u64 {
    protect(0, || {
        let dt = if dispatch_type == 1 { DispatchType::Concurrent } else { DispatchType::Serial };
        let enc = unsafe { handle_ref::<CommandBuffer>(command_buffer, "command buffer")? }
            .compute_command_encoder(dt)
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(enc))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_compute_release(encoder: u64) {
    protect((), || {
        unsafe { release_handle::<ComputeCommandEncoder>(encoder) };
        Ok(())
    });
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_compute_end(encoder: u64) -> i32 {
    protect(1, || {
        let enc = unsafe { take_handle::<ComputeCommandEncoder>(encoder) }
            .ok_or_else(|| format!("invalid compute encoder handle {encoder:#x}"))?;
        (*enc).end_encoding();
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_compute_set_pipeline(encoder: u64, pipeline: u64) -> i32 {
    protect(1, || {
        let pso = unsafe { handle_ref::<ComputePipelineState>(pipeline, "compute pipeline")? };
        unsafe { handle_mut::<ComputeCommandEncoder>(encoder, "compute encoder")? }
            .set_compute_pipeline_state(pso)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_compute_set_buffer(
    encoder: u64,
    buffer: u64,
    offset: u64,
    index: u64,
) -> i32 {
    protect(1, || {
        let buf = if buffer == 0 {
            None
        } else {
            Some(&**unsafe { handle_ref::<OwnedBuffer>(buffer, "buffer")? })
        };
        unsafe { handle_mut::<ComputeCommandEncoder>(encoder, "compute encoder")? }
            .set_buffer(buf, offset, to_u32(index)?)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_compute_set_buffer_offset(
    encoder: u64,
    offset: u64,
    index: u64,
) -> i32 {
    protect(1, || {
        unsafe { handle_mut::<ComputeCommandEncoder>(encoder, "compute encoder")? }
            .set_buffer_offset(offset, to_u32(index)?)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_compute_set_bytes(
    encoder: u64,
    bytes: *const u8,
    length: u64,
    index: u64,
) -> i32 {
    protect(1, || {
        let len = usize::try_from(length).map_err(|e| e.to_string())?;
        let slice = if len == 0 {
            &[][..]
        } else {
            if bytes.is_null() {
                return Err("null compute setBytes pointer".into());
            }
            unsafe { std::slice::from_raw_parts(bytes, len) }
        };
        unsafe { handle_mut::<ComputeCommandEncoder>(encoder, "compute encoder")? }
            .set_bytes(slice, to_u32(index)?)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_compute_set_texture(
    encoder: u64,
    texture: u64,
    index: u64,
) -> i32 {
    protect(1, || {
        let tex = if texture == 0 {
            None
        } else {
            Some(unsafe { handle_ref::<Texture>(texture, "texture")? })
        };
        unsafe { handle_mut::<ComputeCommandEncoder>(encoder, "compute encoder")? }
            .set_texture(tex, to_u32(index)?)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_compute_set_sampler(
    encoder: u64,
    sampler: u64,
    index: u64,
) -> i32 {
    protect(1, || {
        let smp = if sampler == 0 {
            None
        } else {
            Some(unsafe { handle_ref::<SamplerState>(sampler, "sampler")? })
        };
        unsafe { handle_mut::<ComputeCommandEncoder>(encoder, "compute encoder")? }
            .set_sampler_state(smp, to_u32(index)?)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_compute_set_threadgroup_memory_length(
    encoder: u64,
    length: u64,
    index: u64,
) -> i32 {
    protect(1, || {
        unsafe { handle_mut::<ComputeCommandEncoder>(encoder, "compute encoder")? }
            .set_threadgroup_memory_length(to_u32(length)?, to_u32(index)?)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_compute_dispatch_threadgroups(
    encoder: u64,
    gx: u64,
    gy: u64,
    gz: u64,
    tx: u64,
    ty: u64,
    tz: u64,
) -> i32 {
    protect(1, || {
        unsafe { handle_mut::<ComputeCommandEncoder>(encoder, "compute encoder")? }
            .dispatch_threadgroups([to_u32(gx)?, to_u32(gy)?, to_u32(gz)?], [to_u32(tx)?, to_u32(ty)?, to_u32(tz)?])
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_compute_dispatch_threads(
    encoder: u64,
    wx: u64,
    wy: u64,
    wz: u64,
    tx: u64,
    ty: u64,
    tz: u64,
) -> i32 {
    protect(1, || {
        unsafe { handle_mut::<ComputeCommandEncoder>(encoder, "compute encoder")? }
            .dispatch_threads([to_u32(wx)?, to_u32(wy)?, to_u32(wz)?], [to_u32(tx)?, to_u32(ty)?, to_u32(tz)?])
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_compute_dispatch_threadgroups_indirect(
    encoder: u64,
    buffer: u64,
    offset: u64,
    tx: u64,
    ty: u64,
    tz: u64,
) -> i32 {
    protect(1, || {
        let buf = unsafe { handle_ref::<OwnedBuffer>(buffer, "indirect buffer")? };
        unsafe { handle_mut::<ComputeCommandEncoder>(encoder, "compute encoder")? }
            .dispatch_threadgroups_with_indirect_buffer(buf, offset, [to_u32(tx)?, to_u32(ty)?, to_u32(tz)?])
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_compute_memory_barrier_scope(
    encoder: u64,
    _scope: u64,
) -> i32 {
    protect(1, || {
        unsafe { handle_mut::<ComputeCommandEncoder>(encoder, "compute encoder")? }.memory_barrier();
        Ok(0)
    })
}

// ---------------------------------------------------------------------------
// Legacy glass hook (no-op: iOS renders Liquid Glass natively via metal2vulkan)
// ---------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_glass_render_batch(
    _device: u64,
    _queue: u64,
    _target_texture: u64,
    prev_cmd: u64,
    _next_cmd: u64,
    _descs: *const crate::gpu::glass_registry::HmGlassDescriptor,
    _count: usize,
    _blur_epoch: u64,
) -> i32 {
    protect(1, || {
        if prev_cmd != 0 {
            let prev = unsafe { handle_ref::<CommandBuffer>(prev_cmd, "prev command buffer")? };
            let _ = prev.commit();
        }
        Ok(0)
    })
}
