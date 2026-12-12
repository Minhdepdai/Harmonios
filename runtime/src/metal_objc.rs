//! Minimal C ABI for the guest Objective-C Metal facade.
//!
//! Every nonzero handle owns a real metal2vulkan-runtime object. The C++ side
//! owns the corresponding Objective-C object and releases the handle from its
//! `-dealloc`; clone operations retain the underlying Rust `Arc` rather than
//! manufacturing a second view of raw Vulkan state.

use metal2vulkan::bind::SamplerDescriptor;
use metal2vulkan::library::{FunctionConstantValue, FunctionConstantValues};
use metal2vulkan::metal::state::{DepthStencilDescriptor, StencilDescriptor};
use metal2vulkan::metal::{
    BlendFactor, BlendOperation, ColorWriteMask, CompareFunction, CullMode, DataType,
    DepthClipMode, FunctionOptions, IndexType, PixelFormat, PrimitiveType, SamplerAddressMode,
    SamplerBorderColor, SamplerMinMagFilter, SamplerMipFilter, SamplerReductionMode,
    StencilOperation, TextureType, TextureUsage, TriangleFillMode, VertexFormat,
    VertexStepFunction, Winding,
};
use metal2vulkan::pipeline::{
    ColorAttachmentDescriptor, RenderPipelineDescriptor, StageSource, VertexAttributeDescriptor,
    VertexBufferLayoutDescriptor, VertexDescriptor,
};
use metal2vulkan_runtime::{
    BlitCommandEncoder, BlitOption, Buffer, ClearColor, CommandBuffer, CommandBufferStatus,
    CommandQueue, CpuCacheMode, DepthStencilState, Device, DeviceOptions, Function,
    FunctionDescriptor as RuntimeFunctionDescriptor, HazardTrackingMode, Library, LoadAction,
    Origin, PipelineOptions, PrivateCount, Region, RenderCommandEncoder, RenderPassDescriptor,
    RenderPipelineState, ResourceOptions, SamplerState, SamplerStateOptions, ScissorRect, Size,
    StorageMode, StoreAction, StoreActionOptions, Texture, TextureDescriptor, Viewport,
};
use std::cell::RefCell;
use std::ffi::{CString, c_char, c_void};
use std::path::Path;
use std::ptr;
use std::time::Duration;

/// C layout shared with ca_renderer_probe.cpp. All fields use Metal's raw
/// 64-bit `NSUInteger` representation on the ARM64 guest.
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

/// C layout shared with ca_renderer_probe.cpp for `MTLRegion` readback.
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

/// The single color attachment needed by the scene-0 render pass. Other
/// attachments are rejected by the Objective-C descriptor translator rather
/// than silently discarded.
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
pub struct HmMetalRenderPassInfo {
    pub colors: [HmMetalRenderPassColorInfo; 8],
    pub render_target_array_length: u64,
    pub render_target_width: u64,
    pub render_target_height: u64,
    pub default_raster_sample_count: u64,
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

/// `MTLRenderPipelineColorAttachmentDescriptor`'s real blend state.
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

/// The real `MTLSamplerDescriptor` fields needed to create a sampler state.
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

/// One borrowed function-constant value, valid for the descriptor call.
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

/// Public declaration metadata for one function constant.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HmMetalFunctionConstantInfo {
    pub index: u64,
    pub data_type: u64,
}

/// Reflection metadata for one `MTLVertexAttribute`.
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

/// Reflection metadata for one `MTLArgument` / `MTLBinding`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct HmMetalArgumentReflection {
    pub name: [c_char; 128],
    pub stage: u32, // 0 = vertex, 1 = fragment
    pub binding_type: u32,
    pub access: u32,
    pub index: u32,
    pub active: u8,
    pub _pad: [u8; 7],
    pub buffer_alignment: u64,
    pub buffer_data_size: u64,
    pub buffer_data_type: u64,
    pub texture_type: u64,
    pub texture_data_type: u64,
    pub member_start: u32,
    pub member_count: u32,
}

impl Default for HmMetalArgumentReflection {
    fn default() -> Self {
        Self {
            name: [0; 128],
            stage: 0,
            binding_type: 0,
            access: 0,
            index: 0,
            active: 0,
            _pad: [0; 7],
            buffer_alignment: 0,
            buffer_data_size: 0,
            buffer_data_type: 0,
            texture_type: 0,
            texture_data_type: 0,
            member_start: 0,
            member_count: 0,
        }
    }
}

/// Reflection metadata for one `MTLStructMember` (with optional `MTLArrayType` / nested struct).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct HmMetalStructMemberReflection {
    pub name: [c_char; 128],
    pub offset: u64,
    pub data_type: u64,
    pub argument_index: u32,
    pub array_length: u32,
    pub array_stride: u64,
    pub array_element_type: u64,
    pub child_member_start: u32,
    pub child_member_count: u32,
}

impl Default for HmMetalStructMemberReflection {
    fn default() -> Self {
        Self {
            name: [0; 128],
            offset: 0,
            data_type: 0,
            argument_index: 0,
            array_length: 0,
            array_stride: 0,
            array_element_type: 0,
            child_member_start: 0,
            child_member_count: 0,
        }
    }
}

fn write_fixed_c_str(dst: &mut [c_char; 128], text: &str) {
    dst.fill(0);
    let bytes = text.as_bytes();
    let count = bytes.len().min(dst.len() - 1);
    for (i, &b) in bytes[..count].iter().enumerate() {
        dst[i] = b as c_char;
    }
}

fn flatten_struct_members(
    st: &metal2vulkan::reflection::StructType,
    out: &mut Vec<HmMetalStructMemberReflection>,
) -> (u32, u32) {
    let start = out.len() as u32;
    let count = st.members().len() as u32;
    // Reserve contiguous slots for this struct's direct members so member_start..member_start+member_count is contiguous.
    out.resize(out.len() + st.members().len(), HmMetalStructMemberReflection::default());
    for (i, m) in st.members().iter().enumerate() {
        let mut entry = HmMetalStructMemberReflection::default();
        write_fixed_c_str(&mut entry.name, m.name());
        entry.offset = m.offset();
        entry.data_type = u64::from(m.data_type().as_raw());
        entry.argument_index = m.argument_index();
        if let Some(arr) = m.array_type() {
            entry.array_length = arr.array_length();
            entry.array_stride = arr.stride();
            entry.array_element_type = u64::from(arr.element_type().as_raw());
            if let Some(elem_st) = arr.element_struct_type() {
                let (cs, cc) = flatten_struct_members(elem_st, out);
                entry.child_member_start = cs;
                entry.child_member_count = cc;
            }
        } else if let Some(sub_st) = m.struct_type() {
            let (cs, cc) = flatten_struct_members(sub_st, out);
            entry.child_member_start = cs;
            entry.child_member_count = cc;
        }
        out[start as usize + i] = entry;
    }
    (start, count)
}

fn fallback_vertex_descriptor_from_function(vertex: &Function) -> Option<VertexDescriptor> {
    let attrs = vertex.vertex_attributes().ok()??;
    if attrs.is_empty() {
        return None;
    }
    // Choose a vertex buffer slot that does not collide with any vertex uniform/storage buffer binding.
    let mut used_buffers = std::collections::HashSet::new();
    let probe_desc = RenderPipelineDescriptor::new(StageSource::Function(vertex.function_descriptor()));
    if let Ok(refl) = probe_desc.reflection(&metal2vulkan::Budget::standard()) {
        for b in refl.vertex_bindings() {
            if b.binding_type() == metal2vulkan::metal::BindingType::Buffer {
                used_buffers.insert(b.index());
            }
        }
    }
    let buffer_index = (0u32..=30).rev().find(|idx| !used_buffers.contains(idx)).unwrap_or(30);
    let mut vd = VertexDescriptor::new();
    let mut offset = 0u32;
    for attr in &attrs {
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
        offset = (offset + 3) & !3;
        vd.attributes.insert(
            attr.attribute_index(),
            VertexAttributeDescriptor::new(fmt, offset, buffer_index),
        );
        offset += size;
    }
    if offset == 0 {
        return None;
    }
    let stride = (offset + 3) & !3;
    let mut layout = VertexBufferLayoutDescriptor::new(Some(stride));
    layout.step_function = VertexStepFunction::PerVertex;
    layout.step_rate = 1;
    vd.layouts.insert(buffer_index, layout);
    Some(vd)
}

thread_local! {
    static LAST_ERROR_SET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static LAST_ERROR: RefCell<CString> = RefCell::new(CString::new(Vec::<u8>::new()).unwrap());
}

fn clear_error() {
    LAST_ERROR_SET.with(|flag| flag.set(false));
}

fn set_error(error: impl ToString) {
    let text = error.to_string().replace('\0', " ");
    LAST_ERROR.with(|slot| {
        *slot.borrow_mut() = CString::new(text).unwrap_or_default();
    });
    LAST_ERROR_SET.with(|flag| flag.set(true));
}

pub(crate) fn protect<T>(fallback: T, operation: impl FnOnce() -> Result<T, String>) -> T {
    clear_error();
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(operation)) {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => {
            set_error(error);
            fallback
        }
        Err(_) => {
            set_error("metal2vulkan panicked across the Objective-C bridge operation");
            fallback
        }
    }
}

pub(crate) fn owned_handle<T>(value: T) -> u64 {
    Box::into_raw(Box::new(value)) as usize as u64
}

/// Borrow a handle for one protected operation.
///
/// # Safety
/// `handle` must be a live handle of `T` returned by this module and must not
/// be released concurrently. The Objective-C facade provides that lifetime.
pub(crate) unsafe fn handle_ref<'a, T>(handle: u64, kind: &str) -> Result<&'a T, String> {
    if handle == 0 || handle > usize::MAX as u64 {
        return Err(format!("invalid {kind} handle {handle:#x}"));
    }
    // SAFETY: the caller establishes the handle type and lifetime contract.
    Ok(unsafe { &*(handle as usize as *const T) })
}

pub(crate) unsafe fn take_handle<T>(handle: u64) -> Option<Box<T>> {
    if handle == 0 || handle > usize::MAX as u64 {
        return None;
    }
    // SAFETY: handle was created by owned_handle::<T>.
    Some(unsafe { Box::from_raw(handle as usize as *mut T) })
}

pub(crate) unsafe fn copy_c_string_out(text: &str, output: *mut c_char, output_len: usize) -> Result<(), String> {
    unsafe { copy_c_string(text, output, output_len) }
}

/// Mutably borrow an encoder handle for one protected Objective-C call.
///
/// # Safety
/// The caller must provide unique access to a live handle of `T`.
pub(crate) unsafe fn handle_mut<'a, T>(handle: u64, kind: &str) -> Result<&'a mut T, String> {
    if handle == 0 || handle > usize::MAX as u64 {
        return Err(format!("invalid {kind} handle {handle:#x}"));
    }
    // SAFETY: the caller establishes the handle type, lifetime and uniqueness.
    Ok(unsafe { &mut *(handle as usize as *mut T) })
}

/// Release a handle exactly once.
///
/// # Safety
/// `handle` must be zero or a live handle of `T` from this module.
unsafe fn release_handle<T>(handle: u64) {
    if handle != 0 {
        // SAFETY: the caller transfers the single owned handle back to Rust.
        drop(unsafe { Box::from_raw(handle as usize as *mut T) });
    }
}

/// Copy a bounded C string without exposing Rust-owned storage to the guest.
///
/// # Safety
/// `output` must address `output_len` writable bytes.
unsafe fn copy_c_string(text: &str, output: *mut c_char, output_len: usize) -> Result<(), String> {
    if output.is_null() || output_len == 0 {
        return Err("null or zero-length C string output".into());
    }
    let bytes = text.as_bytes();
    let count = bytes.len().min(output_len - 1);
    // SAFETY: the caller supplies the output range; the NUL fits by construction.
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), output.cast::<u8>(), count);
        *output.add(count) = 0;
    }
    Ok(())
}

fn device_options(enable_ohos_swapchain: bool) -> DeviceOptions {
    let mut options = DeviceOptions::default();
    let custom_loader = std::env::var_os("HM_VULKAN_LOADER").map(std::path::PathBuf::from);
    let loader_path = custom_loader
        .filter(|p| p.exists())
        .or_else(|| {
            let sys = Path::new("/system/lib64/libvulkan.so");
            sys.exists().then(|| sys.to_path_buf())
        });
    if let Some(loader) = loader_path {
        options.loader = Some(loader);
        if enable_ohos_swapchain {
            options
                .instance_extensions
                .push(CString::new("VK_KHR_surface").unwrap());
            #[cfg(target_os = "android")]
            options
                .instance_extensions
                .push(CString::new("VK_KHR_android_surface").unwrap());
            #[cfg(not(target_os = "android"))]
            options
                .instance_extensions
                .push(CString::new("VK_OHOS_surface").unwrap());
            options
                .optional_device_extensions
                .push(CString::new("VK_KHR_swapchain").unwrap());
        }
    }
    // Shader-cache selection intentionally remains DeviceOptions::default():
    // the Harmony host has already established XDG_CACHE_HOME for this app.
    options
}

fn command_buffer_failure(command_buffer: &CommandBuffer) -> String {
    if let Some(description) = command_buffer.error_description() {
        if !description.is_empty() {
            return description;
        }
    }
    if let Some(refusal) = command_buffer.refusal() {
        return refusal.to_string();
    }
    format!("{:?}", command_buffer.error())
}

/// The most recent protected-bridge error on this thread, or an empty string.
/// The pointer remains valid until the next bridge call on the same thread.
#[no_mangle]
pub extern "C" fn hm_metal_objc_last_error() -> *const c_char {
    static EMPTY: &[u8] = b"\0";
    if LAST_ERROR_SET.with(|flag| flag.get()) {
        LAST_ERROR.with(|slot| slot.borrow().as_ptr())
    } else {
        EMPTY.as_ptr().cast()
    }
}

/// Create the system default runtime device using the Harmony Vulkan loader
/// when present. Returns zero on failure.
#[no_mangle]
pub extern "C" fn hm_metal_objc_device_create() -> u64 {
    protect(0, || {
        let device = match Device::system_default_with(&device_options(true)) {
            Ok(device) => device,
            Err(_) => Device::system_default_with(&device_options(false))
                .map_err(|e| e.to_string())?,
        };
        Ok(owned_handle(device))
    })
}

/// Return the logical device's enabled dual-source blending capability.
///
/// # Safety
/// `device` must be a live device handle.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_dual_source_blend(device: u64) -> bool {
    protect(false, || {
        let device = unsafe { handle_ref::<Device>(device, "device")? };
        Ok(device.compile_device().profile().fragment().dual_src_blend)
    })
}

/// Clone (retain) a device handle. Returns zero on failure.
///
/// # Safety
/// `device` must be a live device handle.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_clone(device: u64) -> u64 {
    protect(0, || {
        Ok(owned_handle(
            unsafe { handle_ref::<Device>(device, "device")? }.clone(),
        ))
    })
}

/// Sample backend resource lifecycle counters for graphics diagnostics.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_image_counts(device: u64, output: *mut u64, len: usize) -> bool {
    protect(false, || {
        if output.is_null() || len < 12 { return Err("invalid image counter output".into()); }
        let counts = unsafe { handle_ref::<Device>(device, "device")? }.work_counts();
        let churn = counts.object_churn;
        let values = [churn.vk_images_made, churn.vk_images_destroyed,
            churn.images_own_memory, churn.textures_image, churn.images_recycled,
            churn.images_parked, churn.images_evicted, churn.vk_memory_allocations,
            churn.vk_memory_freed, counts.kept_backings_made,
            counts.pooled_backings_made, counts.storage_placeholders_made];
        unsafe { std::ptr::copy_nonoverlapping(values.as_ptr(), output, values.len()); }
        Ok(true)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_image_sites(device: u64, output: *mut c_char, len: usize) -> bool {
    protect(false, || {
        if output.is_null() || len == 0 { return Err("invalid image site output".into()); }
        let churn = unsafe { handle_ref::<Device>(device, "device")? }.work_counts().object_churn;
        let mut summary = String::new();
        for site in churn.making_sites.iter().filter(|site| site.command.contains("Image") || site.command.contains("Memory")) {
            use std::fmt::Write;
            let _ = write!(summary, "{}@{}:{}={} ", site.command, site.file, site.line, site.calls);
        }
        let bytes = summary.as_bytes();
        let count = bytes.len().min(len - 1);
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), output.cast::<u8>(), count); *output.add(count) = 0; }
        Ok(true)
    })
}

/// Release a device handle. Zero is accepted.
///
/// # Safety
/// `device` must be zero or a live device handle owned by the caller.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_release(device: u64) {
    protect((), || {
        unsafe { release_handle::<Device>(device) };
        Ok(())
    });
}

/// Read a device's real Vulkan-backed name into a bounded buffer.
///
/// # Safety
/// `device` must be live and `output` must address `output_len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_name(
    device: u64,
    output: *mut c_char,
    output_len: usize,
) -> i32 {
    protect(1, || {
        let name = unsafe { handle_ref::<Device>(device, "device")? }.name();
        unsafe { copy_c_string(name, output, output_len)? };
        Ok(0)
    })
}

/// Return a device's Metal-compatible registry identifier.
///
/// # Safety
/// `device` must be a live device handle.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_registry_id(device: u64) -> u64 {
    protect(0, || {
        Ok(unsafe { handle_ref::<Device>(device, "device")? }.registry_id())
    })
}

/// Return Metal's `maxBufferLength` from the actual runtime device.
///
/// # Safety
/// `device` must be a live device handle.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_max_buffer_length(device: u64) -> u64 {
    protect(0, || {
        Ok(unsafe { handle_ref::<Device>(device, "device")? }
            .properties()
            .max_buffer_length)
    })
}

/// Return the attachment limit for the QuartzCore Objective-C bridge.
///
/// # Safety
/// `device` must be a live device handle.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_max_color_attachments(device: u64) -> u64 {
    protect(0, || {
        let device = unsafe { handle_ref::<Device>(device, "device")? };
        let profile = device.compile_device().profile();
        let limits = profile.limits();
        let fragment = profile.fragment();
        // Even a reported limit of one can select CA shaders that read the
        // destination. Zero preserves the legacy path until fetch is available.
        if !fragment.rasterization_order_color_access && !fragment.pixel_interlock {
            return Ok(0);
        }
        Ok(u64::from(
            limits
                .max_color_attachments
                .min(limits.max_fragment_output_attachments)
                .min(8),
        ))
    })
}

/// Return an Apple private numeric MTLDevice property when metal2vulkan has a
/// device-backed answer. Unknown properties and Apple-only reference values
/// remain errors rather than impersonating the host GPU.
///
/// # Safety
/// `device` must be live and `name` must point to a NUL-terminated selector.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_private_count(
    device: u64,
    name: *const c_char,
) -> u64 {
    protect(0, || {
        if name.is_null() {
            return Err("null private device property name".into());
        }
        let name = unsafe { std::ffi::CStr::from_ptr(name) }
            .to_str()
            .map_err(|e| e.to_string())?;
        let property = PrivateCount::ALL
            .into_iter()
            .find(|property| property.selector() == name)
            .ok_or_else(|| format!("unknown private device property {name}"))?;
        unsafe { handle_ref::<Device>(device, "device")? }
            .private_properties()
            .count(property)
            .value()
            .ok_or_else(|| format!("no device-backed answer for private device property {name}"))
    })
}

/// Create a shared 2D BGRA8 texture for CARenderer and real blit readback,
/// matching `MTLTextureDescriptor`'s default storage mode and preserving Store.
/// `usage` contains Metal `MTLTextureUsage` bits. Returns zero on failure.
///
/// # Safety
/// `device` must be a live device handle.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_new_bgra8_texture(
    device: u64,
    width: u64,
    height: u64,
    usage: u32,
) -> u64 {
    protect(0, || {
        new_2d_texture(
            device,
            width,
            height,
            usage,
            PixelFormat::BGRA8Unorm.as_raw(),
        )
    })
}

/// Create a shared, single-level 2D texture with the descriptor's real pixel
/// format. This is the upload/render-target path used by CoreAnimation.
///
/// # Safety
/// `device` must be a live device handle.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_new_texture(
    device: u64,
    width: u64,
    height: u64,
    usage: u32,
    pixel_format: u64,
) -> u64 {
    protect(0, || {
        let pixel_format = u32::try_from(pixel_format).map_err(|e| e.to_string())?;
        new_2d_texture(device, width, height, usage, pixel_format)
    })
}

fn new_2d_texture(
    device: u64,
    width: u64,
    height: u64,
    usage: u32,
    pixel_format: u32,
) -> Result<u64, String> {
    new_shaped_texture(device, width, height, 1, 2, usage, pixel_format)
}

/// Create a single-level, single-slice 2D or 3D texture using the backend's
/// actual texture shape. The dimensions are never flattened to a 2D image.
///
/// # Safety
/// `device` must be a live device handle.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_new_shaped_texture(
    device: u64,
    width: u64,
    height: u64,
    depth: u64,
    texture_type: u64,
    usage: u32,
    pixel_format: u64,
) -> u64 {
    protect(0, || {
        let pixel_format = u32::try_from(pixel_format).map_err(|e| e.to_string())?;
        new_shaped_texture(
            device,
            width,
            height,
            depth,
            texture_type,
            usage,
            pixel_format,
        )
    })
}

fn new_shaped_texture(
    device: u64,
    width: u64,
    height: u64,
    depth: u64,
    texture_type: u64,
    usage: u32,
    pixel_format: u32,
) -> Result<u64, String> {
    if width == 0 || height == 0 || depth == 0 {
        return Err("texture dimensions must be nonzero".into());
    }
    if !matches!(texture_type, 2 | 7) || (texture_type == 2 && depth != 1) {
        return Err("only 2D and 3D texture shapes are supported".into());
    }
    let pixel_format = PixelFormat::try_from(pixel_format).map_err(|e| e.to_string())?;
    let usage = TextureUsage::try_from(usage).map_err(|e| e.to_string())?;
    let mut descriptor = TextureDescriptor::texture_2d(pixel_format, width, height, false);
    descriptor.texture_type = if texture_type == 7 {
        TextureType::Type3D
    } else {
        TextureType::Type2D
    };
    descriptor.depth = depth;
    descriptor.usage = usage;
    descriptor.resource_options = ResourceOptions::new(
        StorageMode::Shared,
        CpuCacheMode::DefaultCache,
        HazardTrackingMode::Default,
    );
    let texture = unsafe { handle_ref::<Device>(device, "device")? }
        .new_texture(&descriptor)
        .map_err(|e| e.to_string())?;
    Ok(owned_handle(texture))
}

/// Create a real command queue. Returns zero on failure.
///
/// # Safety
/// `device` must be a live device handle.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_new_command_queue(device: u64) -> u64 {
    protect(0, || {
        let queue = unsafe { handle_ref::<Device>(device, "device")? }
            .new_command_queue()
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(queue))
    })
}

/// Clone (retain) a texture handle.
///
/// # Safety
/// `texture` must be a live texture handle.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_texture_clone(texture: u64) -> u64 {
    protect(0, || {
        Ok(owned_handle(
            unsafe { handle_ref::<Texture>(texture, "texture")? }.clone(),
        ))
    })
}

/// Copy a completed BGRA render target into an independent shared texture.
/// The returned handle can be read after the renderer reuses its destination.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_texture_snapshot(texture: u64) -> u64 {
    use metal2vulkan_runtime::{Origin, Size};
    protect(0, || {
        let source = unsafe { handle_ref::<Texture>(texture, "texture")? };
        if source.texture_type() != TextureType::Type2D
            || source.pixel_format() != PixelFormat::BGRA8Unorm
            || source.storage_mode() != StorageMode::Shared
            || source.mipmap_level_count() != 1
            || source.array_length() != 1
            || source.depth() != 1
        {
            return Err("texture snapshot requires a single shared BGRA 2D texture".into());
        }
        let device = source.device();
        let mut descriptor = TextureDescriptor::texture_2d(
            PixelFormat::BGRA8Unorm,
            source.width(),
            source.height(),
            false,
        );
        descriptor.usage = source.usage();
        descriptor.resource_options = source.resource_options();
        let destination = device.new_texture(&descriptor).map_err(|e| e.to_string())?;
        let queue = device.new_command_queue().map_err(|e| e.to_string())?;
        let command = queue.command_buffer().map_err(|e| e.to_string())?;
        let mut blit = command.blit_command_encoder().map_err(|e| e.to_string())?;
        blit.copy_from_texture_to_texture(
            source,
            0,
            0,
            Origin::new(0, 0, 0),
            Size::new(source.width(), source.height(), 1),
            &destination,
            0,
            0,
            Origin::new(0, 0, 0),
        )
        .map_err(|e| e.to_string())?;
        blit.end_encoding().map_err(|e| e.to_string())?;
        command.commit().map_err(|e| e.to_string())?;
        command
            .wait_until_completed_for(Duration::from_secs(60))
            .map_err(|_| "texture snapshot timed out".to_string())?;
        if command.status() != CommandBufferStatus::Completed {
            return Err(command_buffer_failure(&command));
        }
        Ok(owned_handle(destination))
    })
}

/// Copy the current attachment on the command buffer that produced it.
/// Keeping the blit in this stream gives the following render pass a real
/// attachment-load boundary without a second queue or a CPU wait.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_texture_copy_on_command_buffer(
    texture: u64,
    command_buffer: u64,
) -> u64 {
    use metal2vulkan_runtime::{Origin, Size};
    protect(0, || {
        let source = unsafe { handle_ref::<Texture>(texture, "texture")? };
        if source.texture_type() != TextureType::Type2D
            || source.pixel_format() != PixelFormat::BGRA8Unorm
            || source.storage_mode() != StorageMode::Shared
            || source.mipmap_level_count() != 1
            || source.array_length() != 1
            || source.depth() != 1
        {
            return Err("attachment copy requires a single shared BGRA 2D texture".into());
        }
        let mut descriptor = TextureDescriptor::texture_2d(
            PixelFormat::BGRA8Unorm,
            source.width(),
            source.height(),
            false,
        );
        descriptor.usage = source.usage();
        descriptor.resource_options = source.resource_options();
        let destination = source
            .device()
            .new_texture(&descriptor)
            .map_err(|e| e.to_string())?;
        let command = unsafe { handle_ref::<CommandBuffer>(command_buffer, "command buffer")? };
        let mut blit = command.blit_command_encoder().map_err(|e| e.to_string())?;
        blit.copy_from_texture_to_texture(
            source,
            0,
            0,
            Origin::new(0, 0, 0),
            Size::new(source.width(), source.height(), 1),
            &destination,
            0,
            0,
            Origin::new(0, 0, 0),
        )
        .map_err(|e| e.to_string())?;
        blit.end_encoding().map_err(|e| e.to_string())?;
        Ok(owned_handle(destination))
    })
}

/// Copy a 2D BGRA8 render target directly into a host-visible shared buffer on
/// an existing command buffer. Eliminates the extra texture snapshot allocation
/// and the second GPU queue submission/fence wait performed by `Texture::get_bytes`.
/// Returns zero on success and one on failure.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_texture_copy_to_buffer_on_command_buffer(
    texture: u64,
    buffer: u64,
    command_buffer: u64,
    bytes_per_row: u64,
    bytes_per_image: u64,
) -> i32 {
    use metal2vulkan_runtime::{BlitOption, Origin, Size};
    protect(1, || {
        let source = unsafe { handle_ref::<Texture>(texture, "texture")? };
        if source.texture_type() != TextureType::Type2D
            || source.pixel_format() != PixelFormat::BGRA8Unorm
            || source.mipmap_level_count() != 1
            || source.array_length() != 1
            || source.depth() != 1
        {
            return Err("buffer blit requires a single 2D BGRA8 texture".into());
        }
        let destination = unsafe { handle_ref::<Buffer>(buffer, "buffer")? };
        let row_bytes = source
            .width()
            .checked_mul(4)
            .ok_or_else(|| "texture row byte overflow".to_string())?;
        if bytes_per_row < row_bytes {
            return Err("destination bytes_per_row is smaller than texture row".into());
        }
        let min_len = bytes_per_row
            .checked_mul(source.height().saturating_sub(1))
            .and_then(|v| v.checked_add(row_bytes))
            .ok_or_else(|| "destination buffer size overflow".to_string())?;
        if destination.length() < min_len {
            return Err("destination buffer is smaller than texture readback extent".into());
        }
        let command = unsafe { handle_ref::<CommandBuffer>(command_buffer, "command buffer")? };
        let mut blit = command.blit_command_encoder().map_err(|e| e.to_string())?;
        blit.copy_from_texture_to_buffer(
            source,
            0,
            0,
            Origin::new(0, 0, 0),
            Size::new(source.width(), source.height(), 1),
            destination,
            0,
            bytes_per_row,
            bytes_per_image,
            BlitOption::None,
        )
        .map_err(|e| e.to_string())?;
        blit.end_encoding().map_err(|e| e.to_string())?;
        Ok(0)
    })
}

/// Release a texture handle. Zero is accepted.
///
/// # Safety
/// `texture` must be zero or a live texture handle owned by the caller.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_texture_release(texture: u64) {
    protect((), || {
        unsafe { release_handle::<Texture>(texture) };
        Ok(())
    });
}

/// Clone the texture's device into a new owned handle.
///
/// # Safety
/// `texture` must be a live texture handle.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_texture_device(texture: u64) -> u64 {
    protect(0, || {
        Ok(owned_handle(
            unsafe { handle_ref::<Texture>(texture, "texture")? }
                .device()
                .clone(),
        ))
    })
}

/// Read real texture properties. Returns zero on success and one on failure.
///
/// # Safety
/// `texture` must be live and `info` must address a writable info structure.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_texture_info(
    texture: u64,
    info: *mut HmMetalTextureInfo,
) -> i32 {
    protect(1, || {
        if info.is_null() {
            return Err("null texture info output".into());
        }
        let texture = unsafe { handle_ref::<Texture>(texture, "texture")? };
        let value = HmMetalTextureInfo {
            device_registry_id: texture.device().registry_id(),
            pixel_format: u64::from(texture.pixel_format().as_raw()),
            texture_type: u64::from(texture.texture_type().as_raw()),
            width: texture.width(),
            height: texture.height(),
            depth: texture.depth(),
            mipmap_level_count: texture.mipmap_level_count(),
            array_length: texture.array_length(),
            sample_count: texture.sample_count(),
            usage: u64::from(texture.usage().as_raw()),
            storage_mode: texture.storage_mode().raw(),
            cpu_cache_mode: texture.cpu_cache_mode().raw(),
            hazard_tracking_mode: texture.hazard_tracking_mode().raw(),
            resource_options: texture.resource_options().raw(),
            allow_gpu_optimized_contents: u64::from(texture.allow_gpu_optimized_contents()),
        };
        // SAFETY: the caller supplies the writable output structure.
        unsafe { *info = value };
        Ok(0)
    })
}

/// Synchronously read texels through `Texture::get_bytes` (Metal `getBytes`).
/// Returns zero on success and one on failure.
///
/// # Safety
/// `texture` must be live, `region` must be readable, and `output` must address
/// `output_len` writable bytes with the supplied row/image strides.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_texture_get_bytes(
    texture: u64,
    output: *mut c_void,
    output_len: usize,
    bytes_per_row: u64,
    bytes_per_image: u64,
    region: *const HmMetalRegion,
    level: u64,
    slice: u64,
) -> i32 {
    protect(1, || {
        if output.is_null() || region.is_null() {
            return Err("null texture readback argument".into());
        }
        let region = unsafe { *region };
        let bytes = unsafe { std::slice::from_raw_parts_mut(output.cast::<u8>(), output_len) };
        let texture = unsafe { handle_ref::<Texture>(texture, "texture")? };
        if texture.storage_mode() == StorageMode::Private {
            use metal2vulkan_runtime::{BlitOption, Origin, Size};
            let device = texture.device();
            let options = ResourceOptions::from_raw(0).map_err(|e| e.to_string())?;
            let staging = device
                .new_buffer(output_len as u64, options)
                .map_err(|e| e.to_string())?;
            let queue = device.new_command_queue().map_err(|e| e.to_string())?;
            let cmd = queue.command_buffer().map_err(|e| e.to_string())?;
            let mut blit = cmd.blit_command_encoder().map_err(|e| e.to_string())?;
            let bpi = if bytes_per_image != 0 {
                bytes_per_image
            } else {
                bytes_per_row.saturating_mul(region.height)
            };
            blit.copy_from_texture_to_buffer(
                texture,
                slice,
                level,
                Origin::new(region.origin_x, region.origin_y, region.origin_z),
                Size::new(region.width, region.height, region.depth),
                &staging,
                0,
                bytes_per_row,
                bpi,
                BlitOption::None,
            )
            .map_err(|e| e.to_string())?;
            blit.end_encoding().map_err(|e| e.to_string())?;
            cmd.commit().map_err(|e| e.to_string())?;
            cmd.wait_until_completed_for(Duration::from_secs(10))
                .map_err(|_| "private texture readback timed out".to_string())?;
            if cmd.status() != CommandBufferStatus::Completed {
                return Err(command_buffer_failure(&cmd));
            }
            let contents = staging
                .contents()
                .ok_or_else(|| "staging buffer has no CPU contents".to_string())?;
            unsafe {
                ptr::copy_nonoverlapping(contents.as_ptr().cast::<u8>(), bytes.as_mut_ptr(), output_len)
            };
            return Ok(0);
        }
        texture
            .get_bytes(
                bytes,
                bytes_per_row,
                bytes_per_image,
                Region::new_3d(
                    region.origin_x,
                    region.origin_y,
                    region.origin_z,
                    region.width,
                    region.height,
                    region.depth,
                ),
                level,
                slice,
            )
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

/// Read the host probe's offscreen target directly via GPU blit.
/// The texture must be live and output must cover 128 * 128 * 4 bytes.
#[cfg(target_os = "macos")]
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_probe_blit_128(texture: u64, output: *mut u8) -> i32 {
    use metal2vulkan_runtime::{BlitOption, Origin, Size};
    protect(1, || {
        const LEN: usize = 128 * 128 * 4;
        let texture = unsafe { handle_ref::<Texture>(texture, "texture")? };
        if output.is_null() || texture.width() != 128 || texture.height() != 128 {
            return Err("invalid offscreen target for the probe".into());
        }
        let device = texture.device();
        let options = ResourceOptions::from_raw(0).map_err(|e| e.to_string())?;
        let staging = device
            .new_buffer(LEN as u64, options)
            .map_err(|e| e.to_string())?;
        let queue = device.new_command_queue().map_err(|e| e.to_string())?;
        let cmd = queue.command_buffer().map_err(|e| e.to_string())?;
        let mut blit = cmd.blit_command_encoder().map_err(|e| e.to_string())?;
        blit.copy_from_texture_to_buffer(
            texture,
            0,
            0,
            Origin::new(0, 0, 0),
            Size::new(128, 128, 1),
            &staging,
            0,
            128 * 4,
            LEN as u64,
            BlitOption::None,
        )
        .map_err(|e| e.to_string())?;
        blit.end_encoding().map_err(|e| e.to_string())?;
        cmd.commit().map_err(|e| e.to_string())?;
        cmd.wait_until_completed_for(Duration::from_secs(5))
            .map_err(|_| "probe blit timed out".to_string())?;
        if cmd.status() != CommandBufferStatus::Completed {
            return Err(command_buffer_failure(&cmd));
        }
        let contents = staging
            .contents()
            .ok_or_else(|| "probe staging has no CPU contents".to_string())?;
        unsafe { ptr::copy_nonoverlapping(contents.as_ptr().cast::<u8>(), output, LEN) };
        Ok(0)
    })
}

/// Upload real caller-owned texels through `Texture::replace_region` (Metal
/// `replaceRegion`). The runtime consumes the bytes synchronously; no pointer
/// is retained after this call.
///
/// # Safety
/// `texture` must be live, `region` readable, and `bytes` must address
/// `bytes_len` readable bytes with the supplied row/image strides.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_texture_replace_region(
    texture: u64,
    bytes: *const c_void,
    bytes_len: usize,
    bytes_per_row: u64,
    bytes_per_image: u64,
    region: *const HmMetalRegion,
    level: u64,
    slice: u64,
) -> i32 {
    protect(1, || {
        if bytes.is_null() || region.is_null() {
            return Err("null texture upload argument".into());
        }
        let region = unsafe { *region };
        let bytes = unsafe { std::slice::from_raw_parts(bytes.cast::<u8>(), bytes_len) };
        unsafe { handle_ref::<Texture>(texture, "texture")? }
            .replace_region(
                Region::new_3d(
                    region.origin_x,
                    region.origin_y,
                    region.origin_z,
                    region.width,
                    region.height,
                    region.depth,
                ),
                level,
                slice,
                bytes,
                bytes_per_row,
                bytes_per_image,
            )
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

/// Clone (retain) a command queue handle.
///
/// # Safety
/// `queue` must be a live command queue handle.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_queue_clone(queue: u64) -> u64 {
    protect(0, || {
        Ok(owned_handle(
            unsafe { handle_ref::<CommandQueue>(queue, "command queue")? }.clone(),
        ))
    })
}

/// Release a command queue handle. Zero is accepted.
///
/// # Safety
/// `queue` must be zero or a live queue handle owned by the caller.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_queue_release(queue: u64) {
    protect((), || {
        unsafe { release_handle::<CommandQueue>(queue) };
        Ok(())
    });
}

/// Clone the queue's device into a new owned handle.
///
/// # Safety
/// `queue` must be a live command queue handle.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_queue_device(queue: u64) -> u64 {
    protect(0, || {
        Ok(owned_handle(
            unsafe { handle_ref::<CommandQueue>(queue, "command queue")? }
                .device()
                .clone(),
        ))
    })
}

/// Create a command buffer. Returns zero on failure.
///
/// # Safety
/// `queue` must be a live command queue handle.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_queue_command_buffer(queue: u64) -> u64 {
    protect(0, || {
        let command_buffer = unsafe { handle_ref::<CommandQueue>(queue, "command queue")? }
            .command_buffer()
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(command_buffer))
    })
}

/// Release a command buffer handle. Zero is accepted.
///
/// # Safety
/// `command_buffer` must be zero or a live command buffer owned by the caller.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_command_buffer_clone(command_buffer: u64) -> u64 {
    protect(0, || {
        Ok(owned_handle(
            unsafe { handle_ref::<CommandBuffer>(command_buffer, "command buffer")? }.clone(),
        ))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_command_buffer_release(command_buffer: u64) {
    protect((), || {
        unsafe { release_handle::<CommandBuffer>(command_buffer) };
        Ok(())
    });
}

/// Clone the command buffer's device into a new owned handle.
///
/// # Safety
/// `command_buffer` must be a live command buffer handle.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_command_buffer_device(command_buffer: u64) -> u64 {
    protect(0, || {
        Ok(owned_handle(
            unsafe { handle_ref::<CommandBuffer>(command_buffer, "command buffer")? }
                .device()
                .clone(),
        ))
    })
}

/// Commit real recorded work. Returns zero on success and one on refusal.
///
/// # Safety
/// `command_buffer` must be a live command buffer handle.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_command_buffer_commit(command_buffer: u64) -> i32 {
    protect(1, || {
        unsafe { handle_ref::<CommandBuffer>(command_buffer, "command buffer")? }
            .commit()
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

/// Wait for completion, requiring `MTLCommandBufferStatusCompleted`.
/// `timeout_ms == 0` selects the runtime's unbounded wait; otherwise the wait
/// is bounded. Returns zero only for successful completion.
///
/// # Safety
/// `command_buffer` must be a live command buffer handle.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_command_buffer_wait(
    command_buffer: u64,
    timeout_ms: u64,
) -> i32 {
    protect(1, || {
        let command_buffer =
            unsafe { handle_ref::<CommandBuffer>(command_buffer, "command buffer")? };
        if timeout_ms == 0 {
            command_buffer
                .wait_until_completed()
                .map_err(|e| e.to_string())?;
        } else {
            command_buffer
                .wait_until_completed_for(Duration::from_millis(timeout_ms))
                .map_err(|_| format!("command buffer did not complete within {timeout_ms} ms"))?;
        }
        if command_buffer.status() != CommandBufferStatus::Completed {
            return Err(command_buffer_failure(command_buffer));
        }
        Ok(0)
    })
}

/// Return the real `MTLCommandBufferStatus` ordinal, or -1 for a bad handle.
///
/// # Safety
/// `command_buffer` must be a live command buffer handle.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_command_buffer_status(command_buffer: u64) -> i32 {
    protect(-1, || {
        Ok(
            unsafe { handle_ref::<CommandBuffer>(command_buffer, "command buffer")? }
                .status()
                .raw() as i32,
        )
    })
}

/// Copy the command buffer's real error description, or an empty string when
/// it has not failed. Returns zero on success and one on bridge failure.
///
/// # Safety
/// `command_buffer` must be live and `output` must address `output_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_command_buffer_error(
    command_buffer: u64,
    output: *mut c_char,
    output_len: usize,
) -> i32 {
    protect(1, || {
        let command_buffer =
            unsafe { handle_ref::<CommandBuffer>(command_buffer, "command buffer")? };
        let text = if command_buffer.status() == CommandBufferStatus::Error {
            command_buffer_failure(command_buffer)
        } else {
            String::new()
        };
        unsafe { copy_c_string(&text, output, output_len)? };
        Ok(0)
    })
}

/// Apple's Metal 2.x `metallib` linker (used by Flutter Impeller) omits the
/// empty 4-byte `ENDT` extended-header terminator when `entries_end ==
/// public_metadata.offset`, whereas `metal2vulkan-air` unconditionally reads an
/// extended tag list at `entries_end`. Insert an empty `ENDT` sentinel and
/// shift the subsequent section offsets by +4 so `metal2vulkan` parses the
/// container without touching `external_refs/metal2vulkan`.
pub(crate) fn normalize_mtlb_extended_header(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() < 88 || &bytes[0..4] != b"MTLB" {
        return None;
    }
    let read_u64 = |off: usize| -> u64 {
        u64::from_le_bytes(bytes[off..off + 8].try_into().unwrap())
    };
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

/// Create a real Metal library from metallib bytes.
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
        let bytes = unsafe { std::slice::from_raw_parts(data, data_len) };
        let dev = unsafe { handle_ref::<Device>(device, "device")? };
        // Normalize Metal 1.x/2.x MTLB containers (such as Flutter Impeller's
        // prebuilt shaders): insert missing empty ENDT sentinel if needed, and
        // upgrade any LLVM Bitcode v1 shader modules to Bitcode v2 (STRTAB_BLOCK)
        // so metal2vulkan compiles them cleanly.
        let mut owned_bytes: Option<Vec<u8>> = normalize_mtlb_extended_header(bytes);
        let candidate = owned_bytes.as_deref().unwrap_or(bytes);
        if let Some(upgraded) = crate::air_v1_to_v2::upgrade_mtlb_bitcode_v1_to_v2(candidate) {
            owned_bytes = Some(upgraded);
        }
        let final_bytes = owned_bytes.as_deref().unwrap_or(bytes);
        let library = dev
            .new_library_with_data(final_bytes)
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(library))
    })
}

/// Compile Metal Shading Language (MSL) source code in-process to LLVM AIR v2
/// and create a real `metal2vulkan_runtime::Library` (with source-hash AIR caching).
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_new_library_with_source(
    device: u64,
    source: *const u8,
    source_len: usize,
) -> u64 {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};

    static AIR_CACHE: OnceLock<Mutex<HashMap<u64, (String, Vec<u8>)>>> = OnceLock::new();

    protect(0, || {
        if source.is_null() || source_len == 0 {
            return Err("MSL source is empty".into());
        }
        let bytes = unsafe { std::slice::from_raw_parts(source, source_len) };
        let src = std::str::from_utf8(bytes)
            .map_err(|e| format!("MSL source is not valid UTF-8: {e}"))?;
        let dev = unsafe { handle_ref::<Device>(device, "device")? };

        // Fast FNV-1a 64-bit hash for in-memory AIR cache lookup
        let mut h: u64 = 0xcbf29ce484222325;
        for &b in bytes {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }

        let cache = AIR_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        let cached_air = cache.lock().ok().and_then(|map| {
            map.get(&h)
                .filter(|(cached_src, _)| cached_src == src)
                .map(|(_, air)| air.clone())
        });

        let air = match cached_air {
            Some(air) => air,
            None => {
                let compiled_air = crate::msl_compiler::compile_msl_to_air(src)?;
                if let Ok(mut map) = cache.lock() {
                    if map.len() >= 512 {
                        map.clear();
                    }
                    map.insert(h, (src.to_owned(), compiled_air.clone()));
                }
                compiled_air
            }
        };

        let compiled =
            metal2vulkan::library::Library::from_air(&air).map_err(|e| e.to_string())?;
        let library = dev.new_library_with_compile_library(compiled);
        Ok(owned_handle(library))
    })
}

/// Diagnostic importer for already-specialized AIR. Unlike Metal's
/// `newLibraryWithData:`, this uses the translator's explicit raw-AIR API.
///
/// # Safety
/// `device` must be live; `data` must address `data_len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_probe_function_with_air(
    device: u64,
    data: *const u8,
    data_len: usize,
) -> u64 {
    protect(0, || {
        if data.is_null() || data_len == 0 {
            return Err("probe AIR is empty".into());
        }
        let bytes = unsafe { std::slice::from_raw_parts(data, data_len) };
        let compiled =
            metal2vulkan::library::Library::from_air(bytes).map_err(|e| e.to_string())?;
        let library = unsafe { handle_ref::<Device>(device, "device")? }
            .new_library_with_compile_library(compiled);
        let names = library.function_names();
        if names.len() != 1 {
            return Err(format!(
                "specialized AIR must contain one entry, got {}",
                names.len()
            ));
        }
        let function = library
            .new_function_with_name(&names[0])
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(function))
    })
}

/// Create a function from a real Metal library entry point.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_library_new_function(
    library: u64,
    name: *const c_char,
) -> u64 {
    protect(0, || {
        if name.is_null() {
            return Err("null function name".into());
        }
        let name = unsafe { std::ffi::CStr::from_ptr(name) }
            .to_str()
            .map_err(|e| e.to_string())?;
        let function = unsafe { handle_ref::<Library>(library, "library")? }
            .new_function_with_name(name)
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(function))
    })
}

/// Create a function from a real `MTLFunctionDescriptor`, including all
/// supplied function-constant bytes and their indexed/named identity.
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
        let name = unsafe { std::ffi::CStr::from_ptr(name) }
            .to_str()
            .map_err(|e| e.to_string())?;
        let mut descriptor = RuntimeFunctionDescriptor::new(name);
        descriptor.options =
            FunctionOptions::try_from(u32::try_from(options).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        if has_constant_values != 0 {
            let count = usize::try_from(constant_count).map_err(|e| e.to_string())?;
            let borrowed = if count == 0 {
                &[][..]
            } else {
                unsafe { std::slice::from_raw_parts(constants, count) }
            };
            let mut values = FunctionConstantValues::defaults();
            for constant in borrowed {
                if constant.bytes.is_null() {
                    return Err("null function constant bytes".into());
                }
                let byte_count = usize::try_from(constant.byte_count).map_err(|e| e.to_string())?;
                let ty = DataType::try_from(
                    u32::try_from(constant.data_type).map_err(|e| e.to_string())?,
                )
                .map_err(|e| e.to_string())?;
                let bytes = unsafe { std::slice::from_raw_parts(constant.bytes, byte_count) };
                let value = FunctionConstantValue::new(ty, bytes.to_vec());
                if constant.use_index != 0 {
                    let index = u32::try_from(constant.index).map_err(|e| e.to_string())?;
                    values = values.with_index(index, value);
                } else {
                    if constant.name.is_null() {
                        return Err("named function constant has a null name".into());
                    }
                    let name = unsafe { std::ffi::CStr::from_ptr(constant.name) }
                        .to_str()
                        .map_err(|e| e.to_string())?;
                    values = values.with_name(name, value);
                }
            }
            descriptor.constant_values = Some(values);
        }
        let function = unsafe { handle_ref::<Library>(library, "library")? }
            .new_function_with_descriptor(&descriptor)
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(function))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_function_type(function: u64) -> u64 {
    protect(0, || {
        let kind = unsafe { handle_ref::<Function>(function, "function")? }
            .function_type()
            .map_err(|e| e.to_string())?;
        Ok(kind.as_raw() as u64)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_function_name(
    function: u64,
    output: *mut c_char,
    output_len: usize,
) -> i32 {
    protect(1, || {
        let name = unsafe { handle_ref::<Function>(function, "function")? }.name();
        unsafe { copy_c_string(name, output, output_len)? };
        Ok(0)
    })
}

/// Return the number of constants declared by a real Metal function.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_function_constant_count(function: u64) -> u64 {
    protect(0, || {
        let constants = unsafe { handle_ref::<Function>(function, "function")? }
            .function_constants_dictionary()
            .map_err(|e| e.to_string())?;
        u64::try_from(constants.len()).map_err(|e| e.to_string())
    })
}

/// Read one declared constant's index, type and name for default-value setup.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_function_constant_info(
    function: u64,
    ordinal: u64,
    info: *mut HmMetalFunctionConstantInfo,
    name: *mut c_char,
    name_len: usize,
) -> i32 {
    protect(1, || {
        if info.is_null() {
            return Err("null function constant info".into());
        }
        let constants = unsafe { handle_ref::<Function>(function, "function")? }
            .function_constants_dictionary()
            .map_err(|e| e.to_string())?;
        let ordinal = usize::try_from(ordinal).map_err(|e| e.to_string())?;
        let constant = constants
            .values()
            .nth(ordinal)
            .ok_or_else(|| "function constant ordinal is out of range".to_string())?;
        unsafe {
            *info = HmMetalFunctionConstantInfo {
                index: u64::from(constant.index()),
                data_type: u64::from(constant.data_type().as_raw()),
            };
        }
        unsafe { copy_c_string(constant.name(), name, name_len)? };
        Ok(0)
    })
}

/// Reflect a vertex function's `MTLVertexAttribute` array.
/// Returns the total attribute count (writing up to `capacity` entries if `out` is non-null).
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_function_vertex_attributes(
    function: u64,
    out: *mut HmMetalVertexAttrReflection,
    capacity: usize,
) -> usize {
    protect(0, || {
        let func = unsafe { handle_ref::<Function>(function, "function")? };
        let Some(attrs) = func.vertex_attributes().map_err(|e| e.to_string())? else {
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

/// Reflect a render pipeline's vertex and fragment bindings (`MTLRenderPipelineReflection`).
/// Returns total binding count written (or available if `out_args` is null).
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_render_pipeline_reflection(
    vertex: u64,
    fragment: u64,
    out_args: *mut HmMetalArgumentReflection,
    args_cap: usize,
    out_members: *mut HmMetalStructMemberReflection,
    members_cap: usize,
    out_member_count: *mut usize,
) -> usize {
    protect(0, || {
        let vertex_fn = unsafe { handle_ref::<Function>(vertex, "vertex function")? };
        let mut descriptor =
            RenderPipelineDescriptor::new(StageSource::Function(vertex_fn.function_descriptor()));
        if fragment != 0 {
            let fragment_fn = unsafe { handle_ref::<Function>(fragment, "fragment function")? };
            descriptor.fragment = Some(StageSource::Function(fragment_fn.function_descriptor()));
        }
        let refl = descriptor
            .reflection(&metal2vulkan::Budget::standard())
            .map_err(|e| e.to_string())?;
        let mut args_vec = Vec::new();
        let mut members_vec = Vec::new();
        let mut push_stage = |stage: u32, bindings: &[metal2vulkan::reflection::Binding]| {
            for b in bindings {
                let mut entry = HmMetalArgumentReflection::default();
                write_fixed_c_str(&mut entry.name, b.name());
                entry.stage = stage;
                entry.binding_type = b.binding_type().as_raw();
                entry.access = b.access().as_raw();
                entry.index = b.index();
                entry.active = u8::from(b.is_used());
                if let Some(buf) = b.buffer() {
                    entry.buffer_alignment = buf.buffer_alignment();
                    entry.buffer_data_size = buf.buffer_data_size();
                    entry.buffer_data_type = u64::from(buf.buffer_data_type().as_raw());
                    if let Some(st) = buf.buffer_struct_type() {
                        let (ms, mc) = flatten_struct_members(st, &mut members_vec);
                        entry.member_start = ms;
                        entry.member_count = mc;
                    }
                }
                if let Some(tex) = b.texture() {
                    entry.texture_type = u64::from(tex.texture_type().as_raw());
                    entry.texture_data_type = u64::from(tex.texture_data_type().as_raw());
                }
                args_vec.push(entry);
            }
        };
        push_stage(0, refl.vertex_bindings());
        push_stage(1, refl.fragment_bindings());
        if !out_member_count.is_null() {
            unsafe { *out_member_count = members_vec.len() };
        }
        if !out_members.is_null() && members_cap > 0 && !members_vec.is_empty() {
            let n = members_vec.len().min(members_cap);
            unsafe { ptr::copy_nonoverlapping(members_vec.as_ptr(), out_members, n) };
        }
        if !out_args.is_null() && args_cap > 0 && !args_vec.is_empty() {
            let n = args_vec.len().min(args_cap);
            unsafe { ptr::copy_nonoverlapping(args_vec.as_ptr(), out_args, n) };
        }
        Ok(args_vec.len())
    })
}

/// Create a render pipeline from real vertex/fragment functions.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_new_render_pipeline(
    device: u64,
    vertex: u64,
    fragment: u64,
    attachment_info: *const HmMetalColorAttachmentInfo,
    attributes: *const HmMetalVertexAttributeInfo,
    attribute_count: u64,
    layouts: *const HmMetalVertexLayoutInfo,
    layout_count: u64,
) -> u64 {
    protect(0, || {
        if attachment_info.is_null() {
            return Err("null render pipeline color attachment".into());
        }
        let vertex = unsafe { handle_ref::<Function>(vertex, "vertex function")? };
        let fragment = unsafe { handle_ref::<Function>(fragment, "fragment function")? };
        fn raw(value: u64) -> Result<u32, String> {
            u32::try_from(value).map_err(|e| e.to_string())
        }
        let mut descriptor =
            RenderPipelineDescriptor::new(StageSource::Function(vertex.function_descriptor()));
        descriptor.fragment = Some(StageSource::Function(fragment.function_descriptor()));
        // The facade supplies all eight Metal slots, including unused gaps.
        let attachments = unsafe { std::slice::from_raw_parts(attachment_info, 8) };
        for (slot, info) in descriptor.color_attachments.iter_mut().zip(attachments) {
            if info.pixel_format == 0 {
                continue;
            }
            let pixel_format =
                PixelFormat::try_from(raw(info.pixel_format)?).map_err(|e| e.to_string())?;
            let mut color = ColorAttachmentDescriptor::new(pixel_format);
            color.blending_enabled = info.blending_enabled != 0;
            color.source_rgb_blend_factor =
                BlendFactor::try_from(raw(info.source_rgb_blend_factor)?)
                    .map_err(|e| e.to_string())?;
            color.destination_rgb_blend_factor =
                BlendFactor::try_from(raw(info.destination_rgb_blend_factor)?)
                    .map_err(|e| e.to_string())?;
            color.rgb_blend_operation = BlendOperation::try_from(raw(info.rgb_blend_operation)?)
                .map_err(|e| e.to_string())?;
            color.source_alpha_blend_factor =
                BlendFactor::try_from(raw(info.source_alpha_blend_factor)?)
                    .map_err(|e| e.to_string())?;
            color.destination_alpha_blend_factor =
                BlendFactor::try_from(raw(info.destination_alpha_blend_factor)?)
                    .map_err(|e| e.to_string())?;
            color.alpha_blend_operation =
                BlendOperation::try_from(raw(info.alpha_blend_operation)?)
                    .map_err(|e| e.to_string())?;
            color.write_mask =
                ColorWriteMask::try_from(raw(info.write_mask)?).map_err(|e| e.to_string())?;
            *slot = Some(color);
        }
        if attribute_count != 0 {
            if attributes.is_null() || (layout_count != 0 && layouts.is_null()) {
                return Err("null vertex descriptor array".into());
            }
            let attribute_count = usize::try_from(attribute_count).map_err(|e| e.to_string())?;
            let layout_count = usize::try_from(layout_count).map_err(|e| e.to_string())?;
            let attributes = unsafe { std::slice::from_raw_parts(attributes, attribute_count) };
            let layouts = if layout_count == 0 {
                &[][..]
            } else {
                unsafe { std::slice::from_raw_parts(layouts, layout_count) }
            };
            let mut vertex_descriptor = VertexDescriptor::new();
            for attribute in attributes {
                let index = u32::try_from(attribute.index).map_err(|e| e.to_string())?;
                let format =
                    VertexFormat::try_from(raw(attribute.format)?).map_err(|e| e.to_string())?;
                let offset = u32::try_from(attribute.offset).map_err(|e| e.to_string())?;
                let buffer_index =
                    u32::try_from(attribute.buffer_index).map_err(|e| e.to_string())?;
                vertex_descriptor.attributes.insert(
                    index,
                    VertexAttributeDescriptor::new(format, offset, buffer_index),
                );
            }
            for layout in layouts {
                let buffer_index = u32::try_from(layout.buffer_index).map_err(|e| e.to_string())?;
                let stride = if layout.stride == u64::MAX {
                    None
                } else {
                    Some(u32::try_from(layout.stride).map_err(|e| e.to_string())?)
                };
                let step_function = VertexStepFunction::try_from(raw(layout.step_function)?)
                    .map_err(|e| e.to_string())?;
                let step_rate = u32::try_from(layout.step_rate).map_err(|e| e.to_string())?;
                let mut converted = VertexBufferLayoutDescriptor::new(stride);
                converted.step_function = step_function;
                converted.step_rate = step_rate;
                vertex_descriptor.layouts.insert(buffer_index, converted);
            }
            descriptor.vertex_descriptor = Some(vertex_descriptor);
        } else if let Some(fallback_vd) = fallback_vertex_descriptor_from_function(vertex) {
            descriptor.vertex_descriptor = Some(fallback_vd);
        }
        let pipeline = unsafe { handle_ref::<Device>(device, "device")? }
            .new_render_pipeline_state(&descriptor, &PipelineOptions::default())
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(pipeline))
    })
}

/// Create a real sampler state from the Objective-C descriptor. No sampler
/// property is replaced with a scene-specific constant.
///
/// # Safety
/// `device` must be live and `info` must point to a readable descriptor.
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
        fn raw(value: u64) -> Result<u32, String> {
            u32::try_from(value).map_err(|e| e.to_string())
        }
        let mut descriptor = SamplerDescriptor::new();
        descriptor.min_filter =
            SamplerMinMagFilter::try_from(raw(info.min_filter)?).map_err(|e| e.to_string())?;
        descriptor.mag_filter =
            SamplerMinMagFilter::try_from(raw(info.mag_filter)?).map_err(|e| e.to_string())?;
        descriptor.mip_filter =
            SamplerMipFilter::try_from(raw(info.mip_filter)?).map_err(|e| e.to_string())?;
        descriptor.s_address_mode =
            SamplerAddressMode::try_from(raw(info.s_address_mode)?).map_err(|e| e.to_string())?;
        descriptor.t_address_mode =
            SamplerAddressMode::try_from(raw(info.t_address_mode)?).map_err(|e| e.to_string())?;
        descriptor.r_address_mode =
            SamplerAddressMode::try_from(raw(info.r_address_mode)?).map_err(|e| e.to_string())?;
        descriptor.border_color =
            SamplerBorderColor::try_from(raw(info.border_color)?).map_err(|e| e.to_string())?;
        descriptor.normalized_coordinates = info.normalized_coordinates != 0;
        descriptor.lod_min_clamp = info.lod_min_clamp;
        descriptor.lod_max_clamp = info.lod_max_clamp;
        descriptor.lod_average = info.lod_average != 0;
        descriptor.max_anisotropy = raw(info.max_anisotropy)?;
        descriptor.compare_function =
            CompareFunction::try_from(raw(info.compare_function)?).map_err(|e| e.to_string())?;
        descriptor.reduction_mode =
            SamplerReductionMode::try_from(raw(info.reduction_mode)?).map_err(|e| e.to_string())?;
        let mut options = SamplerStateOptions::default();
        options.support_argument_buffers = info.support_argument_buffers != 0;
        let sampler = unsafe { handle_ref::<Device>(device, "device")? }
            .new_sampler_state_with_options(&descriptor, options)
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
pub unsafe extern "C" fn hm_metal_objc_library_clone(library: u64) -> u64 {
    protect(0, || {
        Ok(owned_handle(
            unsafe { handle_ref::<Library>(library, "library")? }.clone(),
        ))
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
pub unsafe extern "C" fn hm_metal_objc_function_clone(function: u64) -> u64 {
    protect(0, || {
        Ok(owned_handle(
            unsafe { handle_ref::<Function>(function, "function")? }.clone(),
        ))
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
pub unsafe extern "C" fn hm_metal_objc_pipeline_clone(pipeline: u64) -> u64 {
    protect(0, || {
        Ok(owned_handle(
            unsafe { handle_ref::<RenderPipelineState>(pipeline, "pipeline")? }.clone(),
        ))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_pipeline_release(pipeline: u64) {
    protect((), || {
        unsafe { release_handle::<RenderPipelineState>(pipeline) };
        Ok(())
    });
}

/// Return the runtime texture's actual protection options (Metal's default is
/// zero; this runtime does not manufacture protected resources).
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_texture_protection_options(texture: u64) -> u64 {
    protect(0, || {
        Ok(unsafe { handle_ref::<Texture>(texture, "texture")? }.protection_options())
    })
}

/// Apply Metal's real command-buffer protection state transition.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_command_buffer_set_protection_options(
    command_buffer: u64,
    options: u64,
) -> i32 {
    protect(1, || {
        unsafe { handle_ref::<CommandBuffer>(command_buffer, "command buffer")? }
            .set_protection_options(options)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

/// Create a real buffer, copying bytes when `bytes` is non-null and otherwise
/// returning Metal's zero-initialized buffer of `length` bytes.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_new_buffer(
    device: u64,
    bytes: *const u8,
    length: u64,
    options: u64,
) -> u64 {
    protect(0, || {
        let device = unsafe { handle_ref::<Device>(device, "device")? };
        let options = ResourceOptions::from_raw(options).map_err(|e| e.to_string())?;
        let buffer = if bytes.is_null() {
            device.new_buffer(length, options)
        } else {
            let length = usize::try_from(length).map_err(|e| e.to_string())?;
            let bytes = unsafe { std::slice::from_raw_parts(bytes, length) };
            device.new_buffer_with_bytes(bytes, options)
        }
        .map_err(|e| e.to_string())?;
        Ok(owned_handle(buffer))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_buffer_clone(buffer: u64) -> u64 {
    protect(0, || {
        Ok(owned_handle(
            unsafe { handle_ref::<Buffer>(buffer, "buffer")? }.clone(),
        ))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_buffer_release(buffer: u64) {
    protect((), || {
        unsafe { release_handle::<Buffer>(buffer) };
        Ok(())
    });
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_buffer_device(buffer: u64) -> u64 {
    protect(0, || {
        Ok(owned_handle(
            unsafe { handle_ref::<Buffer>(buffer, "buffer")? }
                .device()
                .clone(),
        ))
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_buffer_length(buffer: u64) -> u64 {
    protect(0, || {
        Ok(unsafe { handle_ref::<Buffer>(buffer, "buffer")? }.length())
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_buffer_contents(buffer: u64) -> *mut c_void {
    protect(ptr::null_mut(), || {
        let contents = unsafe { handle_ref::<Buffer>(buffer, "buffer")? }
            .contents()
            .ok_or_else(|| "buffer has no CPU contents".to_string())?;
        Ok(contents.as_ptr().cast::<c_void>())
    })
}

/// Open a real render encoder from the translated descriptor. The returned
/// object owns the runtime encoder until `endEncoding` consumes it.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_command_buffer_render_encoder(
    command_buffer: u64,
    pass_info: *const HmMetalRenderPassInfo,
) -> u64 {
    protect(0, || {
        if pass_info.is_null() {
            return Err("null render pass descriptor".into());
        }
        let info = unsafe { *pass_info };
        let mut pass = RenderPassDescriptor::new();
        for (color, slot) in pass.color_attachments.iter_mut().zip(info.colors) {
            if slot.texture == 0 {
                continue;
            }
            color.texture =
                Some(unsafe { handle_ref::<Texture>(slot.texture, "texture")? }.clone());
            color.level = slot.level;
            color.slice = slot.slice;
            color.depth_plane = slot.depth_plane;
            color.load_action =
                LoadAction::from_raw(slot.load_action).map_err(|e| e.to_string())?;
            color.store_action =
                StoreAction::from_raw(slot.store_action).map_err(|e| e.to_string())?;
            color.store_action_options = StoreActionOptions::from_raw(slot.store_action_options)
                .map_err(|e| e.to_string())?;
            color.clear_color = ClearColor::new(
                slot.clear_red,
                slot.clear_green,
                slot.clear_blue,
                slot.clear_alpha,
            );
        }
        pass.render_target_array_length = info.render_target_array_length;
        pass.render_target_width = info.render_target_width;
        pass.render_target_height = info.render_target_height;
        pass.default_raster_sample_count = info.default_raster_sample_count;
        let encoder = unsafe { handle_ref::<CommandBuffer>(command_buffer, "command buffer")? }
            .render_command_encoder(&pass)
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(encoder))
    })
}

/// Drop an encoder abandoned without `endEncoding`.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_release(encoder: u64) {
    protect((), || {
        unsafe { release_handle::<RenderCommandEncoder>(encoder) };
        Ok(())
    });
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_pipeline(encoder: u64, pipeline: u64) -> i32 {
    protect(1, || {
        let pipeline = unsafe { handle_ref::<RenderPipelineState>(pipeline, "pipeline")? };
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_render_pipeline_state(pipeline)
            .map_err(|e| e.to_string())?;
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
        let buffer = if buffer == 0 {
            None
        } else {
            Some(unsafe { handle_ref::<Buffer>(buffer, "buffer")? })
        };
        let index = u32::try_from(index).map_err(|e| e.to_string())?;
        let encoder = unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? };
        if fragment != 0 {
            encoder.set_fragment_buffer(buffer, offset, index)
        } else {
            encoder.set_vertex_buffer(buffer, offset, index)
        }
        .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

/// Bind or unbind a real fragment texture. The runtime encoder retains the
/// resource according to its normal command-buffer lifetime rules.
///
/// # Safety
/// `encoder` must be live; a nonzero `texture` must be a live texture handle.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_fragment_texture(
    encoder: u64,
    texture: u64,
    index: u64,
) -> i32 {
    protect(1, || {
        let texture = if texture == 0 {
            None
        } else {
            Some(unsafe { handle_ref::<Texture>(texture, "texture")? })
        };
        let index = u32::try_from(index).map_err(|e| e.to_string())?;
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_fragment_texture(texture, index)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_probe_bind_target_copy(encoder: u64, texture: u64) -> i32 {
    use metal2vulkan::metal::{BarrierScope, RenderStages};
    protect(1, || {
        let texture = unsafe { handle_ref::<Texture>(texture, "texture")? };
        let encoder = unsafe { handle_mut::<RenderCommandEncoder>(encoder, "encoder")? };
        encoder.memory_barrier_with_scope(
            BarrierScope::RENDER_TARGETS,
            RenderStages::FRAGMENT,
            RenderStages::FRAGMENT,
        );
        encoder
            .set_fragment_texture(Some(texture), 31)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

/// Bind or unbind a real fragment sampler state.
///
/// # Safety
/// `encoder` must be live; a nonzero `sampler` must be a live sampler handle.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_fragment_sampler(
    encoder: u64,
    sampler: u64,
    index: u64,
) -> i32 {
    protect(1, || {
        let sampler = if sampler == 0 {
            None
        } else {
            Some(unsafe { handle_ref::<SamplerState>(sampler, "sampler")? })
        };
        let index = u32::try_from(index).map_err(|e| e.to_string())?;
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_fragment_sampler_state(sampler, index)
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
            .set_viewport(Viewport::new(
                origin_x, origin_y, width, height, znear, zfar,
            ))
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
        let primitive_type =
            PrimitiveType::try_from(u32::try_from(primitive_type).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        let vertex_start = u32::try_from(vertex_start).map_err(|e| e.to_string())?;
        let vertex_count = u32::try_from(vertex_count).map_err(|e| e.to_string())?;
        let instance_count = u32::try_from(instance_count).map_err(|e| e.to_string())?;
        let base_instance = u32::try_from(base_instance).map_err(|e| e.to_string())?;
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .draw_primitives(
                primitive_type,
                vertex_start,
                vertex_count,
                instance_count,
                base_instance,
            )
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

/// Consume the Rust encoder exactly once. Both success and failure consume it,
/// matching `RenderCommandEncoder::end_encoding(self)`.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_end(encoder: u64) -> i32 {
    protect(1, || {
        if encoder == 0 || encoder > usize::MAX as u64 {
            return Err(format!("invalid render encoder handle {encoder:#x}"));
        }
        let encoder = unsafe { Box::from_raw(encoder as usize as *mut RenderCommandEncoder) };
        (*encoder).end_encoding().map_err(|e| e.to_string())?;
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
            .set_scissor_rect(ScissorRect::new(x, y, width, height))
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
        let index = u32::try_from(index).map_err(|e| e.to_string())?;
        let encoder = unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? };
        if fragment != 0 {
            encoder.set_fragment_buffer_offset(offset, index)
        } else {
            encoder.set_vertex_buffer_offset(offset, index)
        }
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
        let primitive_type =
            PrimitiveType::try_from(u32::try_from(primitive_type).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        let index_count = u32::try_from(index_count).map_err(|e| e.to_string())?;
        let index_type = IndexType::try_from(u32::try_from(index_type).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        let index_buffer = unsafe { handle_ref::<Buffer>(index_buffer, "index buffer")? };
        let instance_count = u32::try_from(instance_count).map_err(|e| e.to_string())?;
        let base_vertex = i32::try_from(base_vertex).map_err(|e| e.to_string())?;
        let base_instance = u32::try_from(base_instance).map_err(|e| e.to_string())?;
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .draw_indexed_primitives(
                primitive_type,
                index_count,
                index_type,
                index_buffer,
                index_buffer_offset,
                instance_count,
                base_vertex,
                base_instance,
            )
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

fn is_depth_or_stencil_format(raw_format: u32) -> bool {
    matches!(raw_format, 250 | 252 | 253 | 255 | 260 | 261 | 262)
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_new_texture_ex(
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
) -> u64 {
    protect(0, || {
        if width == 0 || height == 0 || depth == 0 {
            return Err("texture dimensions must be nonzero".into());
        }
        let raw_fmt = u32::try_from(pixel_format).map_err(|e| e.to_string())?;
        let pixel_format = PixelFormat::try_from(raw_fmt).map_err(|e| e.to_string())?;
        let usage = TextureUsage::try_from(usage).map_err(|e| e.to_string())?;
        let tex_type = TextureType::try_from(u32::try_from(texture_type).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        let mut descriptor = TextureDescriptor::texture_2d(
            pixel_format,
            width,
            height,
            mipmap_level_count > 1,
        );
        descriptor.texture_type = tex_type;
        descriptor.depth = depth;
        descriptor.mipmap_level_count = mipmap_level_count.max(1);
        descriptor.array_length = array_length.max(1);
        descriptor.sample_count = sample_count.max(1);
        descriptor.usage = usage;
        // Depth/stencil, multisample, and explicitly Private/Memoryless textures
        // use StorageMode::Private (VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT), which
        // enables GPU tile/AFBC framebuffer compression on mobile GPUs instead of
        // forcing uncached host-visible DRAM bandwidth on every render pass.
        let sm = if is_depth_or_stencil_format(raw_fmt)
            || sample_count > 1
            || texture_type == 4
            || storage_mode == 2
            || storage_mode == 3
        {
            StorageMode::Private
        } else {
            StorageMode::Shared
        };
        descriptor.resource_options = ResourceOptions::new(
            sm,
            CpuCacheMode::DefaultCache,
            HazardTrackingMode::Default,
        );
        let texture = unsafe { handle_ref::<Device>(device, "device")? }
            .new_texture(&descriptor)
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(texture))
    })
}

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
        fn raw(value: u64) -> Result<u32, String> {
            u32::try_from(value).map_err(|e| e.to_string())
        }
        let mut descriptor =
            RenderPipelineDescriptor::new(StageSource::Function(vertex.function_descriptor()));
        if fragment != 0 {
            let fragment = unsafe { handle_ref::<Function>(fragment, "fragment function")? };
            descriptor.fragment = Some(StageSource::Function(fragment.function_descriptor()));
        } else {
            descriptor.fragment = None;
        }
        let attachments = unsafe { std::slice::from_raw_parts(attachment_info, 8) };
        for (slot, info) in descriptor.color_attachments.iter_mut().zip(attachments) {
            if info.pixel_format == 0 {
                continue;
            }
            let pixel_format =
                PixelFormat::try_from(raw(info.pixel_format)?).map_err(|e| e.to_string())?;
            let mut color = ColorAttachmentDescriptor::new(pixel_format);
            color.blending_enabled = info.blending_enabled != 0;
            color.source_rgb_blend_factor =
                BlendFactor::try_from(raw(info.source_rgb_blend_factor)?)
                    .map_err(|e| e.to_string())?;
            color.destination_rgb_blend_factor =
                BlendFactor::try_from(raw(info.destination_rgb_blend_factor)?)
                    .map_err(|e| e.to_string())?;
            color.rgb_blend_operation = BlendOperation::try_from(raw(info.rgb_blend_operation)?)
                .map_err(|e| e.to_string())?;
            color.source_alpha_blend_factor =
                BlendFactor::try_from(raw(info.source_alpha_blend_factor)?)
                    .map_err(|e| e.to_string())?;
            color.destination_alpha_blend_factor =
                BlendFactor::try_from(raw(info.destination_alpha_blend_factor)?)
                    .map_err(|e| e.to_string())?;
            color.alpha_blend_operation =
                BlendOperation::try_from(raw(info.alpha_blend_operation)?)
                    .map_err(|e| e.to_string())?;
            color.write_mask =
                ColorWriteMask::try_from(raw(info.write_mask)?).map_err(|e| e.to_string())?;
            *slot = Some(color);
        }
        if depth_pixel_format != 0 {
            descriptor.depth_format = Some(
                PixelFormat::try_from(raw(depth_pixel_format)?).map_err(|e| e.to_string())?,
            );
        }
        if stencil_pixel_format != 0 {
            descriptor.stencil_format = Some(
                PixelFormat::try_from(raw(stencil_pixel_format)?).map_err(|e| e.to_string())?,
            );
        }
        if raster_sample_count > 1 {
            descriptor.raster_sample_count = raw(raster_sample_count)?;
        }
        if attribute_count != 0 {
            if attributes.is_null() || (layout_count != 0 && layouts.is_null()) {
                return Err("null vertex descriptor array".into());
            }
            let attribute_count = usize::try_from(attribute_count).map_err(|e| e.to_string())?;
            let layout_count = usize::try_from(layout_count).map_err(|e| e.to_string())?;
            let attributes = unsafe { std::slice::from_raw_parts(attributes, attribute_count) };
            let layouts = if layout_count == 0 {
                &[][..]
            } else {
                unsafe { std::slice::from_raw_parts(layouts, layout_count) }
            };
            let mut vertex_descriptor = VertexDescriptor::new();
            for attribute in attributes {
                let index = u32::try_from(attribute.index).map_err(|e| e.to_string())?;
                let format =
                    VertexFormat::try_from(raw(attribute.format)?).map_err(|e| e.to_string())?;
                let offset = u32::try_from(attribute.offset).map_err(|e| e.to_string())?;
                let buffer_index =
                    u32::try_from(attribute.buffer_index).map_err(|e| e.to_string())?;
                vertex_descriptor.attributes.insert(
                    index,
                    VertexAttributeDescriptor::new(format, offset, buffer_index),
                );
            }
            for layout in layouts {
                let buffer_index = u32::try_from(layout.buffer_index).map_err(|e| e.to_string())?;
                let stride = if layout.stride == u64::MAX {
                    None
                } else {
                    Some(u32::try_from(layout.stride).map_err(|e| e.to_string())?)
                };
                let step_function = VertexStepFunction::try_from(raw(layout.step_function)?)
                    .map_err(|e| e.to_string())?;
                let step_rate = u32::try_from(layout.step_rate).map_err(|e| e.to_string())?;
                let mut converted = VertexBufferLayoutDescriptor::new(stride);
                converted.step_function = step_function;
                converted.step_rate = step_rate;
                vertex_descriptor.layouts.insert(buffer_index, converted);
            }
            descriptor.vertex_descriptor = Some(vertex_descriptor);
        } else if let Some(fallback_vd) = fallback_vertex_descriptor_from_function(vertex) {
            descriptor.vertex_descriptor = Some(fallback_vd);
        }
        let pipeline = unsafe { handle_ref::<Device>(device, "device")? }
            .new_render_pipeline_state(&descriptor, &PipelineOptions::default())
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(pipeline))
    })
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
        fn raw(value: u64) -> Result<u32, String> {
            u32::try_from(value).map_err(|e| e.to_string())
        }
        fn make_stencil(s: HmMetalStencilInfo) -> Result<StencilDescriptor, String> {
            let mut out = StencilDescriptor::default();
            out.stencil_compare_function =
                CompareFunction::try_from(raw(s.compare_function)?).map_err(|e| e.to_string())?;
            out.stencil_failure_operation =
                StencilOperation::try_from(raw(s.stencil_failure_operation)?)
                    .map_err(|e| e.to_string())?;
            out.depth_failure_operation =
                StencilOperation::try_from(raw(s.depth_failure_operation)?)
                    .map_err(|e| e.to_string())?;
            out.depth_stencil_pass_operation =
                StencilOperation::try_from(raw(s.depth_stencil_pass_operation)?)
                    .map_err(|e| e.to_string())?;
            out.read_mask = s.read_mask;
            out.write_mask = s.write_mask;
            Ok(out)
        }
        let mut desc = DepthStencilDescriptor::default();
        desc.depth_compare_function =
            CompareFunction::try_from(raw(info.depth_compare_function)?)
                .map_err(|e| e.to_string())?;
        desc.depth_write_enabled = info.depth_write_enabled != 0;
        if info.has_front_stencil != 0 {
            desc.front_face_stencil = make_stencil(info.front_stencil)?;
        }
        if info.has_back_stencil != 0 {
            desc.back_face_stencil = make_stencil(info.back_stencil)?;
        }
        let state = unsafe { handle_ref::<Device>(device, "device")? }
            .new_depth_stencil_state(&desc)
            .map_err(|e| e.to_string())?;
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
        let mut pass = RenderPassDescriptor::new();
        for (color, slot) in pass.color_attachments.iter_mut().zip(info.colors) {
            if slot.base.texture == 0 {
                continue;
            }
            color.texture =
                Some(unsafe { handle_ref::<Texture>(slot.base.texture, "texture")? }.clone());
            color.level = slot.base.level;
            color.slice = slot.base.slice;
            color.depth_plane = slot.base.depth_plane;
            if slot.resolve_texture != 0 {
                color.resolve_texture = Some(
                    unsafe { handle_ref::<Texture>(slot.resolve_texture, "resolve texture")? }
                        .clone(),
                );
                color.resolve_level = slot.resolve_level;
                color.resolve_slice = slot.resolve_slice;
                color.resolve_depth_plane = slot.resolve_depth_plane;
            }
            color.load_action =
                LoadAction::from_raw(slot.base.load_action).map_err(|e| e.to_string())?;
            color.store_action =
                StoreAction::from_raw(slot.base.store_action).map_err(|e| e.to_string())?;
            color.store_action_options =
                StoreActionOptions::from_raw(slot.base.store_action_options)
                    .map_err(|e| e.to_string())?;
            color.clear_color = ClearColor::new(
                slot.base.clear_red,
                slot.base.clear_green,
                slot.base.clear_blue,
                slot.base.clear_alpha,
            );
        }
        if info.depth.texture != 0 {
            let d = &mut pass.depth_attachment;
            d.texture =
                Some(unsafe { handle_ref::<Texture>(info.depth.texture, "depth texture")? }.clone());
            d.level = info.depth.level;
            d.slice = info.depth.slice;
            d.depth_plane = info.depth.depth_plane;
            if info.depth.resolve_texture != 0 {
                d.resolve_texture = Some(
                    unsafe {
                        handle_ref::<Texture>(info.depth.resolve_texture, "depth resolve texture")?
                    }
                    .clone(),
                );
                d.resolve_level = info.depth.resolve_level;
                d.resolve_slice = info.depth.resolve_slice;
                d.resolve_depth_plane = info.depth.resolve_depth_plane;
            }
            d.load_action =
                LoadAction::from_raw(info.depth.load_action).map_err(|e| e.to_string())?;
            d.store_action =
                StoreAction::from_raw(info.depth.store_action).map_err(|e| e.to_string())?;
            d.store_action_options =
                StoreActionOptions::from_raw(info.depth.store_action_options)
                    .map_err(|e| e.to_string())?;
            d.clear_depth = info.depth.clear_depth;
        }
        if info.stencil.texture != 0 {
            let s = &mut pass.stencil_attachment;
            s.texture = Some(
                unsafe { handle_ref::<Texture>(info.stencil.texture, "stencil texture")? }.clone(),
            );
            s.level = info.stencil.level;
            s.slice = info.stencil.slice;
            s.depth_plane = info.stencil.depth_plane;
            if info.stencil.resolve_texture != 0 {
                s.resolve_texture = Some(
                    unsafe {
                        handle_ref::<Texture>(
                            info.stencil.resolve_texture,
                            "stencil resolve texture",
                        )?
                    }
                    .clone(),
                );
                s.resolve_level = info.stencil.resolve_level;
                s.resolve_slice = info.stencil.resolve_slice;
                s.resolve_depth_plane = info.stencil.resolve_depth_plane;
            }
            s.load_action =
                LoadAction::from_raw(info.stencil.load_action).map_err(|e| e.to_string())?;
            s.store_action =
                StoreAction::from_raw(info.stencil.store_action).map_err(|e| e.to_string())?;
            s.store_action_options =
                StoreActionOptions::from_raw(info.stencil.store_action_options)
                    .map_err(|e| e.to_string())?;
            s.clear_stencil = info.stencil.clear_stencil;
        }
        pass.render_target_array_length = info.render_target_array_length;
        pass.render_target_width = info.render_target_width;
        pass.render_target_height = info.render_target_height;
        pass.default_raster_sample_count = info.default_raster_sample_count;
        let encoder = unsafe { handle_ref::<CommandBuffer>(command_buffer, "command buffer")? }
            .render_command_encoder(&pass)
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(encoder))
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
        let slice = if len == 0 {
            &[][..]
        } else {
            unsafe { std::slice::from_raw_parts(bytes, len) }
        };
        let index = u32::try_from(index).map_err(|e| e.to_string())?;
        let encoder = unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? };
        if fragment != 0 {
            encoder.set_fragment_bytes(slice, index)
        } else {
            encoder.set_vertex_bytes(slice, index)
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
        let texture = if texture == 0 {
            None
        } else {
            Some(unsafe { handle_ref::<Texture>(texture, "texture")? })
        };
        let index = u32::try_from(index).map_err(|e| e.to_string())?;
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_vertex_texture(texture, index)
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
        let sampler = if sampler == 0 {
            None
        } else {
            Some(unsafe { handle_ref::<SamplerState>(sampler, "sampler")? })
        };
        let index = u32::try_from(index).map_err(|e| e.to_string())?;
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_vertex_sampler_state(sampler, index)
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
        let state = if state == 0 {
            None
        } else {
            Some(unsafe { handle_ref::<DepthStencilState>(state, "depth stencil state")? })
        };
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_depth_stencil_state(state)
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
            .set_stencil_reference_values(front, back);
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_cull_mode(encoder: u64, mode: u64) -> i32 {
    protect(1, || {
        let mode = CullMode::try_from(u32::try_from(mode).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_cull_mode(mode);
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_front_facing_winding(
    encoder: u64,
    winding: u64,
) -> i32 {
    protect(1, || {
        let winding = Winding::try_from(u32::try_from(winding).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_front_facing_winding(winding);
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_encoder_set_triangle_fill_mode(
    encoder: u64,
    mode: u64,
) -> i32 {
    protect(1, || {
        let mode = TriangleFillMode::try_from(u32::try_from(mode).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_triangle_fill_mode(mode)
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
        let mode = DepthClipMode::try_from(u32::try_from(mode).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        unsafe { handle_mut::<RenderCommandEncoder>(encoder, "render encoder")? }
            .set_depth_clip_mode(mode)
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
pub unsafe extern "C" fn hm_metal_objc_command_buffer_blit_encoder(command_buffer: u64) -> u64 {
    protect(0, || {
        let encoder = unsafe { handle_ref::<CommandBuffer>(command_buffer, "command buffer")? }
            .blit_command_encoder()
            .map_err(|e| e.to_string())?;
        Ok(owned_handle(encoder))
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
        if encoder == 0 || encoder > usize::MAX as u64 {
            return Err(format!("invalid blit encoder handle {encoder:#x}"));
        }
        let encoder = unsafe { Box::from_raw(encoder as usize as *mut BlitCommandEncoder) };
        (*encoder).end_encoding().map_err(|e| e.to_string())?;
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
        let src = unsafe { handle_ref::<Buffer>(src_buffer, "source buffer")? };
        let dst = unsafe { handle_ref::<Buffer>(dst_buffer, "destination buffer")? };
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
        let src = unsafe { handle_ref::<Buffer>(src_buffer, "source buffer")? };
        let dst = unsafe { handle_ref::<Texture>(dst_texture, "destination texture")? };
        unsafe { handle_mut::<BlitCommandEncoder>(encoder, "blit encoder")? }
            .copy_from_buffer_to_texture(
                src,
                src_offset,
                src_bytes_per_row,
                src_bytes_per_image,
                Size::new(w, h, d),
                dst,
                dst_slice,
                dst_level,
                Origin::new(dst_x, dst_y, dst_z),
                BlitOption::None,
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
        let dst = unsafe { handle_ref::<Buffer>(dst_buffer, "destination buffer")? };
        unsafe { handle_mut::<BlitCommandEncoder>(encoder, "blit encoder")? }
            .copy_from_texture_to_buffer(
                src,
                src_slice,
                src_level,
                Origin::new(src_x, src_y, src_z),
                Size::new(w, h, d),
                dst,
                dst_offset,
                dst_bytes_per_row,
                dst_bytes_per_image,
                BlitOption::None,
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
            .copy_from_texture_to_texture(
                src,
                src_slice,
                src_level,
                Origin::new(src_x, src_y, src_z),
                Size::new(w, h, d),
                dst,
                dst_slice,
                dst_level,
                Origin::new(dst_x, dst_y, dst_z),
            )
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_blit_generate_mipmaps(
    encoder: u64,
    texture: u64,
) -> i32 {
    protect(1, || {
        let tex = unsafe { handle_ref::<Texture>(texture, "texture")? };
        unsafe { handle_mut::<BlitCommandEncoder>(encoder, "blit encoder")? }
            .generate_mipmaps(tex)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_supports_family(device: u64, family: i64) -> bool {
    protect(false, || {
        Ok(unsafe { handle_ref::<Device>(device, "device")? }.supports_family(family))
    })
}

/// Returns true when the underlying Vulkan GPU exposes rasterization-order
/// color attachment access or fragment-shader pixel interlock, enabling
/// Apple's native QuartzCore Liquid Glass (`FramebufferFetch` / `[[color(0)]]`)
/// shaders to compile and execute directly through metal2vulkan.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_device_supports_framebuffer_fetch(device: u64) -> bool {
    protect(false, || {
        let dev = unsafe { handle_ref::<Device>(device, "device")? };
        let frag = dev.compile_device().profile().fragment();
        Ok(frag.rasterization_order_color_access || frag.pixel_interlock)
    })
}

/// Execute an inline GPU Vulkan Frosted Glass or Liquid Glass pass on `target_texture`,
/// chained asynchronously between `prev_cmd` (committed here) and `next_cmd` via Vulkan
/// binary semaphores so foreground layers draw sharply on top with zero CPU stalls.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_glass_render_batch(
    device: u64,
    queue: u64,
    target_texture: u64,
    prev_cmd: u64,
    next_cmd: u64,
    descs: *const crate::glass_renderer::HmGlassDescriptor,
    count: usize,
    blur_epoch: u64,
) -> i32 {
    protect(1, || {
        if count == 0 {
            return Ok(0);
        }
        if descs.is_null() {
            return Err("glass descriptors pointer is null".into());
        }
        let dev = unsafe { handle_ref::<Device>(device, "device")? };
        let q = unsafe { handle_ref::<CommandQueue>(queue, "command queue")? };
        let tex = unsafe { handle_ref::<Texture>(target_texture, "target texture")? };
        let prev = unsafe { handle_ref::<CommandBuffer>(prev_cmd, "prev command buffer")? };
        let next = unsafe { handle_ref::<CommandBuffer>(next_cmd, "next command buffer")? };
        let slice = unsafe { std::slice::from_raw_parts(descs, count) };
        unsafe {
            crate::glass_renderer::render_glass_batch(
                device, dev, q, tex, prev, next, slice, blur_epoch,
            )
        }?;
        Ok(0)
    })
}

#[no_mangle]
pub unsafe extern "C" fn hm_metal_objc_glass_render(
    device: u64,
    queue: u64,
    target_texture: u64,
    prev_cmd: u64,
    next_cmd: u64,
    desc: *const crate::glass_renderer::HmGlassDescriptor,
    blur_epoch: u64,
) -> i32 {
    protect(1, || {
        if desc.is_null() {
            return Err("glass descriptor is null".into());
        }
        let dev = unsafe { handle_ref::<Device>(device, "device")? };
        let q = unsafe { handle_ref::<CommandQueue>(queue, "command queue")? };
        let tex = unsafe { handle_ref::<Texture>(target_texture, "target texture")? };
        let prev = unsafe { handle_ref::<CommandBuffer>(prev_cmd, "prev command buffer")? };
        let next = unsafe { handle_ref::<CommandBuffer>(next_cmd, "next command buffer")? };
        let d = unsafe { &*desc };
        unsafe {
            crate::glass_renderer::render_glass_pass(device, dev, q, tex, prev, next, d, blur_epoch)
        }?;
        Ok(0)
    })
}

#[cfg(test)]
mod volume_texture_tests {
    use super::*;

    #[test]
    #[ignore = "requires a real Vulkan ICD; run explicitly with the host GPU"]
    fn texture_snapshot_preserves_source_after_reuse() {
        struct Resources {
            device: u64,
            source: u64,
            snapshot: u64,
        }
        impl Drop for Resources {
            fn drop(&mut self) {
                unsafe {
                    hm_metal_objc_texture_release(self.snapshot);
                    hm_metal_objc_texture_release(self.source);
                    hm_metal_objc_device_release(self.device);
                }
            }
        }
        let mut owned = Resources {
            device: hm_metal_objc_device_create(),
            source: 0,
            snapshot: 0,
        };
        assert_ne!(owned.device, 0, "a real Vulkan device is required");
        owned.source = unsafe { hm_metal_objc_device_new_bgra8_texture(owned.device, 2, 2, 5) };
        assert_ne!(owned.source, 0);
        let region = HmMetalRegion {
            width: 2,
            height: 2,
            depth: 1,
            ..Default::default()
        };
        let red = [0, 0, 255, 255].repeat(4);
        let blue = [255, 0, 0, 255].repeat(4);
        unsafe {
            assert_eq!(
                hm_metal_objc_texture_replace_region(
                    owned.source,
                    red.as_ptr().cast(),
                    red.len(),
                    8,
                    16,
                    &region,
                    0,
                    0
                ),
                0
            );
            owned.snapshot = hm_metal_objc_texture_snapshot(owned.source);
            assert_ne!(owned.snapshot, 0);
            assert_eq!(
                hm_metal_objc_texture_replace_region(
                    owned.source,
                    blue.as_ptr().cast(),
                    blue.len(),
                    8,
                    16,
                    &region,
                    0,
                    0
                ),
                0
            );
            let mut original = [0u8; 16];
            let mut changed = [0u8; 16];
            assert_eq!(
                hm_metal_objc_texture_get_bytes(
                    owned.snapshot,
                    original.as_mut_ptr().cast(),
                    original.len(),
                    8,
                    16,
                    &region,
                    0,
                    0
                ),
                0
            );
            assert_eq!(
                hm_metal_objc_texture_get_bytes(
                    owned.source,
                    changed.as_mut_ptr().cast(),
                    changed.len(),
                    8,
                    16,
                    &region,
                    0,
                    0
                ),
                0
            );
            assert_eq!(original.as_slice(), red);
            assert_eq!(changed.as_slice(), blue);
        }
    }

    #[test]
    #[ignore = "requires a real Vulkan ICD; run explicitly with the host GPU"]
    fn render_pass_keeps_sparse_color_slots_and_independent_clears() {
        struct DeviceHandle(u64);
        impl Drop for DeviceHandle {
            fn drop(&mut self) {
                unsafe { hm_metal_objc_device_release(self.0) };
            }
        }
        let handle = DeviceHandle(hm_metal_objc_device_create());
        let device = unsafe { handle_ref::<Device>(handle.0, "device") }.unwrap();
        let queue = device.new_command_queue().unwrap();
        let command = queue.command_buffer().unwrap();
        let mut descriptor = TextureDescriptor::texture_2d(PixelFormat::BGRA8Unorm, 2, 2, false);
        descriptor.usage = TextureUsage::try_from(4).unwrap(); // MTLTextureUsageRenderTarget
        let first = device.new_texture(&descriptor).unwrap();
        let third = device.new_texture(&descriptor).unwrap();
        let mut info = HmMetalRenderPassInfo::default();
        for (slot, texture, red, green) in [(0, &first, 1.0, 0.0), (2, &third, 0.0, 1.0)] {
            info.colors[slot] = HmMetalRenderPassColorInfo {
                texture: texture as *const Texture as u64,
                load_action: LoadAction::Clear.raw(),
                store_action: StoreAction::Store.raw(),
                clear_red: red,
                clear_green: green,
                clear_alpha: 1.0,
                ..Default::default()
            };
        }
        let command_handle = &command as *const CommandBuffer as u64;
        let encoder = unsafe { hm_metal_objc_command_buffer_render_encoder(command_handle, &info) };
        assert_ne!(encoder, 0);
        assert_eq!(unsafe { hm_metal_objc_encoder_end(encoder) }, 0);
        assert_eq!(
            unsafe { hm_metal_objc_command_buffer_commit(command_handle) },
            0
        );
        assert_eq!(
            unsafe { hm_metal_objc_command_buffer_wait(command_handle, 2000) },
            0
        );
        let region = HmMetalRegion {
            width: 2,
            height: 2,
            depth: 1,
            ..Default::default()
        };
        for (texture, pixel) in [(&first, [0, 0, 255, 255]), (&third, [0, 255, 0, 255])] {
            let mut bytes = [0u8; 16];
            assert_eq!(
                unsafe {
                    hm_metal_objc_texture_get_bytes(
                        texture as *const Texture as u64,
                        bytes.as_mut_ptr().cast(),
                        bytes.len(),
                        8,
                        16,
                        &region,
                        0,
                        0,
                    )
                },
                0
            );
            assert!(bytes.chunks_exact(4).all(|actual| actual == pixel));
        }
    }

    #[test]
    #[ignore = "requires a real Vulkan ICD; run explicitly with the host GPU"]
    fn volume_texture_roundtrips_separate_depth_planes() {
        struct Resources {
            device: u64,
            texture: u64,
        }
        impl Drop for Resources {
            fn drop(&mut self) {
                unsafe {
                    hm_metal_objc_texture_release(self.texture);
                    hm_metal_objc_device_release(self.device);
                }
            }
        }
        let mut owned = Resources {
            device: hm_metal_objc_device_create(),
            texture: 0,
        };
        assert_ne!(owned.device, 0, "a real Vulkan device is required");
        unsafe {
            // Invalid shape requests must not silently turn into 2D textures.
            assert_eq!(
                hm_metal_objc_device_new_shaped_texture(owned.device, 2, 3, 2, 2, 1, 70),
                0
            );
            assert_eq!(
                hm_metal_objc_device_new_shaped_texture(owned.device, 2, 3, 0, 7, 1, 70),
                0
            );
            owned.texture =
                hm_metal_objc_device_new_shaped_texture(owned.device, 2, 3, 2, 7, 1, 70);
            assert_ne!(owned.texture, 0);
            let mut info = HmMetalTextureInfo::default();
            assert_eq!(hm_metal_objc_texture_info(owned.texture, &mut info), 0);
            assert_eq!(
                (info.texture_type, info.width, info.height, info.depth),
                (7, 2, 3, 2)
            );
            let region = HmMetalRegion {
                width: 2,
                height: 3,
                depth: 2,
                ..Default::default()
            };
            let mut input = [0xa5u8; 96];
            for z in 0..2 {
                for y in 0..3 {
                    for x in 0..2 {
                        let offset = z * 48 + y * 12 + x * 4;
                        input[offset..offset + 4].copy_from_slice(&[
                            (50 * z + 10 * y + x + 1) as u8,
                            2,
                            3,
                            255,
                        ]);
                    }
                }
            }
            assert_eq!(
                hm_metal_objc_texture_replace_region(
                    owned.texture,
                    input.as_ptr().cast(),
                    input.len(),
                    12,
                    48,
                    &region,
                    0,
                    0
                ),
                0
            );
            let mut output = [0xd3u8; 96];
            assert_eq!(
                hm_metal_objc_texture_get_bytes(
                    owned.texture,
                    output.as_mut_ptr().cast(),
                    output.len(),
                    12,
                    48,
                    &region,
                    0,
                    0
                ),
                0
            );
            for z in 0..2 {
                for y in 0..3 {
                    for x in 0..2 {
                        let offset = z * 48 + y * 12 + x * 4;
                        assert_eq!(
                            &output[offset..offset + 4],
                            &input[offset..offset + 4],
                            "depth {z}, row {y}, column {x}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn normalize_mtlb_inserts_endt_and_shifts_section_offsets() {
        // Minimal synthetic MTLB where entries_end == pm_off without ENDT.
        let mut raw = vec![0u8; 108];
        raw[0..4].copy_from_slice(b"MTLB");
        raw[16..24].copy_from_slice(&(108u64).to_le_bytes()); // file_size
        raw[24..32].copy_from_slice(&(88u64).to_le_bytes());  // fl_off
        raw[32..40].copy_from_slice(&(4u64).to_le_bytes());   // fl_sz -> entries_end = 96
        raw[40..48].copy_from_slice(&(96u64).to_le_bytes());  // pm_off == entries_end
        raw[56..64].copy_from_slice(&(100u64).to_le_bytes()); // pr_off
        raw[72..80].copy_from_slice(&(104u64).to_le_bytes()); // bc_off
        raw[96..100].copy_from_slice(b"VATT");
        let norm = normalize_mtlb_extended_header(&raw).expect("should insert ENDT");
        assert_eq!(norm.len(), 112);
        assert_eq!(&norm[96..100], b"ENDT");
        assert_eq!(&norm[100..104], b"VATT");
        assert_eq!(u64::from_le_bytes(norm[16..24].try_into().unwrap()), 112);
        assert_eq!(u64::from_le_bytes(norm[40..48].try_into().unwrap()), 100);
        assert_eq!(u64::from_le_bytes(norm[56..64].try_into().unwrap()), 104);
        assert_eq!(u64::from_le_bytes(norm[72..80].try_into().unwrap()), 108);
        // Already normalized bytes must not be modified again.
        assert!(normalize_mtlb_extended_header(&norm).is_none());
    }

    #[test]
    fn flutter_impeller_metallibs_parse_after_endt_normalization() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../artifacts/ipa-suite/level3");
        for (name, expected_min) in [("Mirarr.ipa", 50usize), ("Spotube5.ipa", 45usize)] {
            let path = dir.join(name);
            if !path.exists() {
                continue;
            }
            // Extract Flutter metallib only if zip bytes happen to be pre-extracted
            // in an adjacent `.metallib` fixture; synthetic test above always runs.
            let lib_path = path.with_extension("metallib");
            let Ok(raw) = std::fs::read(&lib_path) else {
                continue;
            };
            assert!(
                metal2vulkan::library::Library::parse(&raw).is_err(),
                "{name} expected raw parse to fail before normalization"
            );
            let norm = normalize_mtlb_extended_header(&raw)
                .unwrap_or_else(|| panic!("{name} expected ENDT normalization"));
            let lib = metal2vulkan::library::Library::parse(&norm)
                .unwrap_or_else(|e| panic!("{name} normalized parse failed: {e}"));
            let count = lib.functions().count();
            assert!(
                count >= expected_min,
                "{name} parsed only {count} functions (expected >= {expected_min})"
            );
        }
    }

    #[test]
    fn msl_source_reflection_and_empty_vertex_descriptor_fallback() {
        let src = br#"
using namespace metal;
struct xlatMtlShaderInput {
    float3 a_position [[attribute(0)]];
    float2 a_texcoord0 [[attribute(1)]];
};
struct xlatMtlShaderOutput {
    float4 gl_Position [[position]];
    float2 v_uv;
};
struct xlatMtlShaderUniform {
    float4x4 u_modelViewProj;
    float4 u_tint[2];
};
vertex xlatMtlShaderOutput xlatMtlMain(
    xlatMtlShaderInput _mtl_i [[stage_in]],
    constant xlatMtlShaderUniform& _mtl_u [[buffer(0)]]
) {
    xlatMtlShaderOutput _mtl_o;
    _mtl_o.gl_Position = _mtl_u.u_modelViewProj * float4(_mtl_i.a_position, 1.0);
    _mtl_o.v_uv = _mtl_i.a_texcoord0;
    return _mtl_o;
}
fragment float4 fragMain(
    xlatMtlShaderOutput _mtl_i [[stage_in]],
    constant xlatMtlShaderUniform& _mtl_u [[buffer(0)]],
    texturecube<float> s_tex [[texture(0)]],
    sampler _mtlsmp_s_tex [[sampler(0)]]
) {
    return s_tex.sample(_mtlsmp_s_tex, float3(_mtl_i.v_uv, 1.0)) * _mtl_u.u_tint[0];
}
"#;
        let device = hm_metal_objc_device_create();
        if device == 0 {
            return;
        }
        unsafe {
            let lib = hm_metal_objc_device_new_library_with_source(device, src.as_ptr(), src.len());
            assert_ne!(lib, 0, "compile failed: {:?}", std::ffi::CStr::from_ptr(hm_metal_objc_last_error()));
            let vname = CString::new("xlatMtlMain").unwrap();
            let fname = CString::new("fragMain").unwrap();
            let vfn = hm_metal_objc_library_new_function(lib, vname.as_ptr());
            let ffn = hm_metal_objc_library_new_function(lib, fname.as_ptr());
            assert_ne!(vfn, 0);
            assert_ne!(ffn, 0);

            let mut attrs = [HmMetalVertexAttrReflection::default(); 8];
            let attr_count = hm_metal_objc_function_vertex_attributes(vfn, attrs.as_mut_ptr(), attrs.len());
            assert_eq!(attr_count, 2);
            let name0 = std::ffi::CStr::from_ptr(attrs[0].name.as_ptr()).to_str().unwrap();
            let name1 = std::ffi::CStr::from_ptr(attrs[1].name.as_ptr()).to_str().unwrap();
            assert_eq!(name0, "a_position");
            assert_eq!(attrs[0].attribute_index, 0);
            assert_eq!(attrs[0].attribute_type, u64::from(DataType::Float3.as_raw()));
            assert_eq!(attrs[0].active, 1);
            assert_eq!(name1, "a_texcoord0");
            assert_eq!(attrs[1].attribute_index, 1);
            assert_eq!(attrs[1].attribute_type, u64::from(DataType::Float2.as_raw()));

            let mut args = [HmMetalArgumentReflection::default(); 16];
            let mut members = [HmMetalStructMemberReflection::default(); 32];
            let mut member_count = 0usize;
            let arg_count = hm_metal_objc_render_pipeline_reflection(
                vfn,
                ffn,
                args.as_mut_ptr(),
                args.len(),
                members.as_mut_ptr(),
                members.len(),
                &mut member_count,
            );
            assert!(arg_count >= 4, "expected >= 4 bindings, got {arg_count}");
            assert!(member_count >= 2, "expected >= 2 struct members, got {member_count}");
            let vbuf = args[..arg_count]
                .iter()
                .find(|a| a.stage == 0 && a.binding_type == 0)
                .expect("vertex uniform buffer");
            assert_eq!(vbuf.index, 0);
            assert_eq!(vbuf.buffer_data_size, 96);
            assert_eq!(vbuf.member_count, 2);
            let m0 = &members[vbuf.member_start as usize];
            assert_eq!(std::ffi::CStr::from_ptr(m0.name.as_ptr()).to_str().unwrap(), "u_modelViewProj");
            assert_eq!(m0.offset, 0);
            let m1 = &members[vbuf.member_start as usize + 1];
            assert_eq!(std::ffi::CStr::from_ptr(m1.name.as_ptr()).to_str().unwrap(), "u_tint");
            assert_eq!(m1.offset, 64);
            assert_eq!(m1.array_length, 2);
            assert_eq!(m1.array_stride, 16);

            let ftex = args[..arg_count]
                .iter()
                .find(|a| a.stage == 1 && a.binding_type == 2)
                .expect("fragment texturecube");
            assert_eq!(ftex.index, 0);
            assert_eq!(ftex.texture_type, u64::from(TextureType::Cube.as_raw()));

            // Pipeline creation with 0 explicit vertex attributes should succeed via fallback VertexDescriptor.
            let mut attachments = [HmMetalColorAttachmentInfo::default(); 8];
            attachments[0].pixel_format = u64::from(PixelFormat::BGRA8Unorm.as_raw());
            attachments[0].write_mask = 15;
            let pso = hm_metal_objc_device_new_render_pipeline_ex(
                device,
                vfn,
                ffn,
                attachments.as_ptr(),
                ptr::null(),
                0,
                ptr::null(),
                0,
                0,
                0,
                1,
            );
            assert_ne!(pso, 0, "fallback pipeline failed: {:?}", std::ffi::CStr::from_ptr(hm_metal_objc_last_error()));

            hm_metal_objc_pipeline_release(pso);
            hm_metal_objc_function_release(ffn);
            hm_metal_objc_function_release(vfn);
            hm_metal_objc_library_release(lib);
            hm_metal_objc_device_release(device);
        }
    }
}
