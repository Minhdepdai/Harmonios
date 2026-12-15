// Offscreen scene-0 CALayer/CARenderer probe over metal2vulkan-runtime.
//
// This file deliberately contains no UIWindow, presentationLayer, render-server
// IPC, or synthetic pixels. Apple CoreAnimation receives real CALayer objects
// and Metal facade objects whose handles own real Rust runtime objects.
//
// Type encodings used for registered methods were checked against the Apple
// SDK runtime on ARM64. Forwarded selectors use protocol_getMethodDescription;
// no private method signature is guessed.

#include <algorithm>
#include <chrono>
#include "render_performance.h"
#include "../platform/execution_probe/session_state.h"
#include <array>
#include <cinttypes>
#include <cmath>
#include <cstdarg>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <cxxabi.h>
#include <condition_variable>
#include <deque>
#include <dlfcn.h>
#include <exception>
#include <fstream>
#include <limits>
#include <mutex>
#include <new>
#include <set>
#include <sstream>
#include <string>
#include <unordered_map>
#include <utility>
#include <vector>
#include <unistd.h>

// The snapshot candidate selects the shader table and, with it, the audit
// members that ca_renderer_state.h declares. It has to be known before that
// header is parsed, otherwise the audit code below refers to fields the
// struct never got. The candidate header needs the fixed-width types, so it
// comes after the standard headers.
#ifdef HM_CA_SNAPSHOT_CANDIDATE
#include HM_CA_SNAPSHOT_CANDIDATE
#else
#include "navigation_transition_shaders.h"
#define HM_CA_SNAPSHOT_CANDIDATE "navigation_transition_shaders.h"
#endif
#include "ca_layer_renderer.h"
#include "ca_renderer_state.h"
#include "harmony_surface.h"

#if __has_include(<hilog/log.h>) || defined(__ANDROID__)
#include "hm_log.h"
#define HM_CA_HAS_HILOG 1
#else
#define HM_CA_HAS_HILOG 0
#endif

// Supplied by execution_probe.cpp while an audited Apple cache is active.
uint64_t HmGuestObjcRuntimeSymbol(const char *name);
#if defined(__aarch64__) && !defined(__APPLE__)
uint64_t hm_guest_sign_pointer(uint64_t,uint64_t,uint32_t);
namespace hm::probe { void SyncCurrentGuestX18() noexcept; }
#endif

extern "C" {
// Supplied by native/abi/pac_sign.S on Harmony ARM64.
uint64_t hm_pac_sign_pointer(uint64_t pointer, uint64_t modifier, uint32_t key);
uint64_t hm_pac_strip_instruction(uint64_t pointer);
uint64_t hm_pac_strip_data(uint64_t pointer);

// Rust C ABI from runtime/src/metal_objc.rs.
const char *hm_metal_objc_last_error();
uint64_t hm_metal_objc_device_create();
uint64_t hm_metal_objc_device_clone(uint64_t device);
bool hm_metal_objc_device_image_counts(uint64_t device, uint64_t *output, size_t len);
bool hm_metal_objc_device_image_sites(uint64_t device, char *output, size_t len);
void hm_metal_objc_device_release(uint64_t device);
int32_t hm_metal_objc_device_name(uint64_t device, char *output, size_t output_len);
uint64_t hm_metal_objc_device_registry_id(uint64_t device);
uint64_t hm_metal_objc_device_max_buffer_length(uint64_t device);
uint64_t hm_metal_objc_device_max_color_attachments(uint64_t device);
uint64_t hm_metal_objc_device_private_count(uint64_t device, const char *name);
uint64_t hm_metal_objc_device_new_bgra8_texture(
    uint64_t device, uint64_t width, uint64_t height, uint32_t usage);
uint64_t hm_metal_objc_device_new_texture(
    uint64_t device, uint64_t width, uint64_t height, uint32_t usage, uint64_t pixel_format);
uint64_t hm_metal_objc_device_new_shaped_texture(uint64_t device, uint64_t width,
    uint64_t height, uint64_t depth, uint64_t texture_type, uint32_t usage, uint64_t pixel_format);
uint64_t hm_metal_objc_iosurface_ensure_texture(uint64_t device, uint32_t surface_id,
    uint64_t width, uint64_t height, uint64_t pixel_format, uint32_t usage,
    uint64_t storage_mode, uint32_t owner_pid);
uint64_t hm_iosurface_mark_gpu_written(uint32_t surface_id);
uint64_t hm_iokit_shared_event_register(uint32_t pid, uint32_t port, uint32_t *out_port);
uint64_t hm_iokit_shared_event_lookup(uint32_t pid, uint32_t port);
bool hm_iokit_shared_event_retain(uint64_t event_id, uint32_t pid, uint32_t port);
uint64_t hm_iokit_shared_event_signal(uint64_t event_id, uint64_t value);
uint64_t hm_iokit_shared_event_value(uint64_t event_id);
bool hm_iokit_shared_event_wait(uint64_t event_id, uint64_t value, uint64_t timeout_ms);
void hm_iokit_shared_event_unregister(uint32_t pid, uint32_t port, uint64_t event_id);
uint64_t hm_iokit_shared_event_signal_gen();
#if defined(HM_CA_APPLE_SPECIALIZATION_PROBE) || defined(HM_CA_SNAPSHOT_CANDIDATE)
uint64_t hm_metal_objc_probe_function_with_air(uint64_t, const uint8_t *, size_t);
int32_t hm_metal_objc_probe_bind_target_copy(uint64_t, uint64_t);
#endif
uint64_t hm_metal_objc_device_new_command_queue(uint64_t device);
uint64_t hm_metal_objc_texture_clone(uint64_t texture);
uint64_t hm_metal_objc_texture_snapshot(uint64_t texture);
uint64_t hm_metal_objc_texture_copy_on_command_buffer(uint64_t texture, uint64_t command_buffer);
int32_t hm_metal_objc_texture_copy_to_buffer_on_command_buffer(uint64_t texture, uint64_t buffer,
    uint64_t command_buffer, uint64_t bytes_per_row, uint64_t bytes_per_image);
void hm_metal_objc_texture_release(uint64_t texture);
uint64_t hm_metal_objc_texture_device(uint64_t texture);
uint64_t hm_metal_objc_queue_clone(uint64_t queue);
void hm_metal_objc_queue_release(uint64_t queue);
uint64_t hm_metal_objc_queue_device(uint64_t queue);
uint64_t hm_metal_objc_queue_command_buffer(uint64_t queue);
uint64_t hm_metal_objc_command_buffer_clone(uint64_t command_buffer);
void hm_metal_objc_command_buffer_release(uint64_t command_buffer);
uint64_t hm_metal_objc_command_buffer_device(uint64_t command_buffer);
int32_t hm_metal_objc_command_buffer_commit(uint64_t command_buffer);
int32_t hm_metal_objc_command_buffer_wait(uint64_t command_buffer, uint64_t timeout_ms);
int32_t hm_metal_objc_command_buffer_status(uint64_t command_buffer);
int32_t hm_metal_objc_command_buffer_error(
    uint64_t command_buffer, char *output, size_t output_len);

struct HmMetalTextureInfo {
    uint64_t device_registry_id;
    uint64_t pixel_format;
    uint64_t texture_type;
    uint64_t width;
    uint64_t height;
    uint64_t depth;
    uint64_t mipmap_level_count;
    uint64_t array_length;
    uint64_t sample_count;
    uint64_t usage;
    uint64_t storage_mode;
    uint64_t cpu_cache_mode;
    uint64_t hazard_tracking_mode;
    uint64_t resource_options;
    uint64_t allow_gpu_optimized_contents;
};

struct HmMetalRegion {
    uint64_t origin_x, origin_y, origin_z;
    uint64_t width, height, depth;
};

int32_t hm_metal_objc_texture_info(uint64_t texture, HmMetalTextureInfo *info);
int32_t hm_metal_objc_texture_get_bytes(uint64_t texture, void *output, size_t output_len,
    uint64_t bytes_per_row, uint64_t bytes_per_image, const HmMetalRegion *region,
    uint64_t level, uint64_t slice);
int32_t hm_metal_objc_texture_replace_region(uint64_t texture, const void *bytes,
    size_t bytes_len, uint64_t bytes_per_row, uint64_t bytes_per_image,
    const HmMetalRegion *region, uint64_t level, uint64_t slice);
uint64_t hm_metal_objc_device_new_library_with_data(uint64_t device, const uint8_t *data, size_t data_len);
uint64_t hm_metal_objc_device_new_library_with_source(uint64_t device, const uint8_t *source, size_t source_len);
uint64_t hm_metal_objc_library_new_function(uint64_t library, const char *name);
struct HmMetalColorAttachmentInfo {
    uint64_t pixel_format;
    uint64_t blending_enabled;
    uint64_t source_rgb_blend_factor;
    uint64_t destination_rgb_blend_factor;
    uint64_t rgb_blend_operation;
    uint64_t source_alpha_blend_factor;
    uint64_t destination_alpha_blend_factor;
    uint64_t alpha_blend_operation;
    uint64_t write_mask;
};
struct HmMetalRenderPassColorInfo {
    uint64_t texture;
    uint64_t level, slice, depth_plane;
    uint64_t load_action, store_action, store_action_options;
    double clear_red, clear_green, clear_blue, clear_alpha;
};
struct HmMetalRenderPassInfo {
    HmMetalRenderPassColorInfo colors[8];
    uint64_t render_target_array_length;
    uint64_t render_target_width, render_target_height;
    uint64_t default_raster_sample_count;
};
struct HmMetalVertexAttributeInfo { uint64_t index, format, offset, buffer_index; };
struct HmMetalVertexLayoutInfo { uint64_t buffer_index, stride, step_function, step_rate; };
struct HmMetalSamplerInfo {
    uint64_t min_filter, mag_filter, mip_filter;
    uint64_t s_address_mode, t_address_mode, r_address_mode, border_color;
    uint64_t normalized_coordinates, max_anisotropy, compare_function, reduction_mode;
    uint64_t support_argument_buffers, lod_average;
    float lod_min_clamp, lod_max_clamp;
};
uint64_t hm_metal_objc_device_new_sampler(uint64_t device, const HmMetalSamplerInfo *info);
void hm_metal_objc_sampler_release(uint64_t sampler);
uint64_t hm_metal_objc_device_new_render_pipeline(uint64_t device, uint64_t vertex,
    uint64_t fragment, const HmMetalColorAttachmentInfo *attachment,
    const HmMetalVertexAttributeInfo *attributes, uint64_t attribute_count,
    const HmMetalVertexLayoutInfo *layouts, uint64_t layout_count);
uint64_t hm_metal_objc_library_clone(uint64_t library);
void hm_metal_objc_library_release(uint64_t library);
uint64_t hm_metal_objc_function_clone(uint64_t function);
void hm_metal_objc_function_release(uint64_t function);
struct HmMetalFunctionConstantValue {
    const char *name;
    uint64_t index, use_index, data_type;
    const uint8_t *bytes;
    uint64_t byte_count;
};
uint64_t hm_metal_objc_library_new_function_descriptor(uint64_t library, const char *name,
    uint64_t options, uint64_t has_constant_values, const HmMetalFunctionConstantValue *constants,
    uint64_t constant_count);
int32_t hm_metal_objc_function_name(uint64_t function, char *output, size_t output_len);
uint64_t hm_metal_objc_function_type(uint64_t function);
struct HmMetalFunctionConstantInfo { uint64_t index, data_type; };
uint64_t hm_metal_objc_function_constant_count(uint64_t function);
int32_t hm_metal_objc_function_constant_info(uint64_t function, uint64_t ordinal,
    HmMetalFunctionConstantInfo *info, char *name, size_t name_len);
struct HmMetalVertexAttrReflection {
    char name[128];
    uint64_t attribute_index;
    uint64_t attribute_type;
    uint8_t active;
    uint8_t patch_data;
    uint8_t patch_control_point_data;
    uint8_t _pad[5];
};
struct HmMetalArgumentReflection {
    char name[128];
    uint32_t stage;
    uint32_t binding_type;
    uint32_t access;
    uint32_t index;
    uint8_t active;
    uint8_t _pad[7];
    uint64_t buffer_alignment;
    uint64_t buffer_data_size;
    uint64_t buffer_data_type;
    uint64_t texture_type;
    uint64_t texture_data_type;
    uint32_t member_start;
    uint32_t member_count;
};
struct HmMetalStructMemberReflection {
    char name[128];
    uint64_t offset;
    uint64_t data_type;
    uint32_t argument_index;
    uint32_t array_length;
    uint64_t array_stride;
    uint64_t array_element_type;
    uint32_t child_member_start;
    uint32_t child_member_count;
};
size_t hm_metal_objc_function_vertex_attributes(uint64_t function,
    HmMetalVertexAttrReflection *out, size_t capacity);
size_t hm_metal_objc_render_pipeline_reflection(uint64_t vertex, uint64_t fragment,
    HmMetalArgumentReflection *out_args, size_t args_cap,
    HmMetalStructMemberReflection *out_members, size_t members_cap,
    size_t *out_member_count);
uint64_t hm_metal_objc_pipeline_clone(uint64_t pipeline);
void hm_metal_objc_pipeline_release(uint64_t pipeline);
uint64_t hm_metal_objc_device_new_compute_pipeline(uint64_t device, uint64_t compute_function);
void hm_metal_objc_compute_pipeline_release(uint64_t pipeline);
uint64_t hm_metal_objc_compute_pipeline_max_total_threads(uint64_t pipeline);
uint64_t hm_metal_objc_compute_pipeline_thread_execution_width(uint64_t pipeline);
uint64_t hm_metal_objc_compute_pipeline_static_threadgroup_memory(uint64_t pipeline);
uint64_t hm_metal_objc_texture_protection_options(uint64_t texture);
int32_t hm_metal_objc_command_buffer_set_protection_options(uint64_t command_buffer, uint64_t options);
uint64_t hm_metal_objc_device_new_buffer(uint64_t device, const uint8_t *bytes,
    uint64_t length, uint64_t options);
uint64_t hm_metal_objc_buffer_clone(uint64_t buffer);
void hm_metal_objc_buffer_release(uint64_t buffer);
uint64_t hm_metal_objc_buffer_device(uint64_t buffer);
uint64_t hm_metal_objc_buffer_length(uint64_t buffer);
void *hm_metal_objc_buffer_contents(uint64_t buffer);
uint64_t hm_metal_objc_command_buffer_render_encoder(uint64_t command_buffer,
    const HmMetalRenderPassInfo *pass);
void hm_metal_objc_encoder_release(uint64_t encoder);
int32_t hm_metal_objc_encoder_set_pipeline(uint64_t encoder, uint64_t pipeline);
int32_t hm_metal_objc_encoder_set_buffer(uint64_t encoder, uint64_t buffer,
    uint64_t offset, uint64_t index, uint64_t fragment);
int32_t hm_metal_objc_encoder_set_fragment_texture(uint64_t encoder,
    uint64_t texture, uint64_t index);
int32_t hm_metal_objc_encoder_set_fragment_sampler(uint64_t encoder,
    uint64_t sampler, uint64_t index);
int32_t hm_metal_objc_encoder_set_viewport(uint64_t encoder, double origin_x,
    double origin_y, double width, double height, double znear, double zfar);
int32_t hm_metal_objc_encoder_draw(uint64_t encoder, uint64_t primitive_type,
    uint64_t vertex_start, uint64_t vertex_count, uint64_t instance_count, uint64_t base_instance);
int32_t hm_metal_objc_encoder_set_scissor(uint64_t encoder, uint64_t x,
    uint64_t y, uint64_t width, uint64_t height);
int32_t hm_metal_objc_encoder_set_buffer_offset(uint64_t encoder, uint64_t offset,
    uint64_t index, uint64_t fragment);
int32_t hm_metal_objc_encoder_draw_indexed(uint64_t encoder, uint64_t primitive_type,
    uint64_t index_count, uint64_t index_type, uint64_t index_buffer,
    uint64_t index_buffer_offset, uint64_t instance_count, int64_t base_vertex,
    uint64_t base_instance);
int32_t hm_metal_objc_encoder_end(uint64_t encoder);

struct HmMetalRenderPassColorInfoEx {
    HmMetalRenderPassColorInfo base;
    uint64_t resolve_texture, resolve_level, resolve_slice, resolve_depth_plane;
};
struct HmMetalRenderPassDepthInfo {
    uint64_t texture, level, slice, depth_plane;
    uint64_t resolve_texture, resolve_level, resolve_slice, resolve_depth_plane;
    uint64_t load_action, store_action, store_action_options;
    double clear_depth;
};
struct HmMetalRenderPassStencilInfo {
    uint64_t texture, level, slice, depth_plane;
    uint64_t resolve_texture, resolve_level, resolve_slice, resolve_depth_plane;
    uint64_t load_action, store_action, store_action_options;
    uint32_t clear_stencil, _pad;
};
struct HmMetalRenderPassInfoEx {
    HmMetalRenderPassColorInfoEx colors[8];
    HmMetalRenderPassDepthInfo depth;
    HmMetalRenderPassStencilInfo stencil;
    uint64_t render_target_array_length;
    uint64_t render_target_width, render_target_height;
    uint64_t default_raster_sample_count;
};
struct HmMetalStencilInfo {
    uint64_t compare_function, stencil_failure_operation, depth_failure_operation, depth_stencil_pass_operation;
    uint32_t read_mask, write_mask;
};
struct HmMetalDepthStencilInfo {
    uint64_t depth_compare_function, depth_write_enabled, has_front_stencil, has_back_stencil;
    HmMetalStencilInfo front_stencil, back_stencil;
};

uint64_t hm_metal_objc_device_new_texture_ex(uint64_t device, uint64_t width, uint64_t height,
    uint64_t depth, uint64_t mipmap_level_count, uint64_t array_length, uint64_t sample_count,
    uint64_t texture_type, uint32_t usage, uint64_t pixel_format, uint64_t storage_mode);
uint64_t hm_metal_objc_device_new_texture_ex2(uint64_t device, uint64_t width, uint64_t height,
    uint64_t depth, uint64_t mipmap_level_count, uint64_t array_length, uint64_t sample_count,
    uint64_t texture_type, uint32_t usage, uint64_t pixel_format, uint64_t storage_mode,
    uint32_t swizzle);
uint64_t hm_metal_objc_buffer_new_texture(uint64_t buffer, uint64_t width, uint64_t height,
    uint64_t depth, uint64_t mipmap_level_count, uint64_t array_length, uint64_t sample_count,
    uint64_t texture_type, uint32_t usage, uint64_t pixel_format, uint32_t swizzle,
    uint64_t offset, uint64_t bytes_per_row, uint64_t bytes_per_image, uint64_t is_linear_spi);
uint64_t hm_metal_objc_texture_new_view(uint64_t texture, uint64_t pixel_format);
uint64_t hm_metal_objc_texture_new_view_range(uint64_t texture, uint64_t pixel_format,
    uint64_t texture_type, uint64_t level_start, uint64_t level_len,
    uint64_t slice_start, uint64_t slice_len);
uint64_t hm_metal_objc_texture_new_view_swizzle(uint64_t texture, uint64_t pixel_format,
    uint64_t texture_type, uint64_t level_start, uint64_t level_len,
    uint64_t slice_start, uint64_t slice_len, uint32_t swizzle);
uint32_t hm_metal_objc_texture_swizzle(uint64_t texture);
uint64_t hm_metal_objc_device_new_render_pipeline_ex(uint64_t device, uint64_t vertex,
    uint64_t fragment, const HmMetalColorAttachmentInfo *attachment,
    const HmMetalVertexAttributeInfo *attributes, uint64_t attribute_count,
    const HmMetalVertexLayoutInfo *layouts, uint64_t layout_count,
    uint64_t depth_pixel_format, uint64_t stencil_pixel_format, uint64_t raster_sample_count);
uint64_t hm_metal_objc_device_new_depth_stencil_state(uint64_t device, const HmMetalDepthStencilInfo *info);
void hm_metal_objc_depth_stencil_release(uint64_t state);
uint64_t hm_metal_objc_command_buffer_render_encoder_ex(uint64_t command_buffer,
    const HmMetalRenderPassInfoEx *pass);
int32_t hm_metal_objc_encoder_set_bytes(uint64_t encoder, const uint8_t *bytes, uint64_t length,
    uint64_t index, uint64_t fragment);
int32_t hm_metal_objc_encoder_set_vertex_texture(uint64_t encoder, uint64_t texture, uint64_t index);
int32_t hm_metal_objc_encoder_set_vertex_sampler(uint64_t encoder, uint64_t sampler, uint64_t index);
int32_t hm_metal_objc_encoder_set_depth_stencil_state(uint64_t encoder, uint64_t state);
int32_t hm_metal_objc_encoder_set_stencil_reference_value(uint64_t encoder, uint32_t value);
int32_t hm_metal_objc_encoder_set_stencil_reference_values(uint64_t encoder, uint32_t front, uint32_t back);
int32_t hm_metal_objc_encoder_set_cull_mode(uint64_t encoder, uint64_t mode);
int32_t hm_metal_objc_encoder_set_front_facing_winding(uint64_t encoder, uint64_t winding);
int32_t hm_metal_objc_encoder_set_triangle_fill_mode(uint64_t encoder, uint64_t mode);
int32_t hm_metal_objc_encoder_set_depth_clip_mode(uint64_t encoder, uint64_t mode);
int32_t hm_metal_objc_encoder_set_blend_color(uint64_t encoder, float r, float g, float b, float a);
uint64_t hm_metal_objc_command_buffer_blit_encoder(uint64_t command_buffer);
void hm_metal_objc_blit_release(uint64_t encoder);
int32_t hm_metal_objc_blit_end(uint64_t encoder);
int32_t hm_metal_objc_blit_copy_buffer_to_buffer(uint64_t encoder, uint64_t src_buffer,
    uint64_t src_offset, uint64_t dst_buffer, uint64_t dst_offset, uint64_t size);
int32_t hm_metal_objc_blit_copy_buffer_to_texture(uint64_t encoder, uint64_t src_buffer,
    uint64_t src_offset, uint64_t src_bytes_per_row, uint64_t src_bytes_per_image,
    uint64_t w, uint64_t h, uint64_t d, uint64_t dst_texture, uint64_t dst_slice,
    uint64_t dst_level, uint64_t dst_x, uint64_t dst_y, uint64_t dst_z);
int32_t hm_metal_objc_blit_copy_texture_to_buffer(uint64_t encoder, uint64_t src_texture,
    uint64_t src_slice, uint64_t src_level, uint64_t src_x, uint64_t src_y, uint64_t src_z,
    uint64_t w, uint64_t h, uint64_t d, uint64_t dst_buffer, uint64_t dst_offset,
    uint64_t dst_bytes_per_row, uint64_t dst_bytes_per_image);
int32_t hm_metal_objc_blit_copy_texture_to_texture(uint64_t encoder, uint64_t src_texture,
    uint64_t src_slice, uint64_t src_level, uint64_t src_x, uint64_t src_y, uint64_t src_z,
    uint64_t w, uint64_t h, uint64_t d, uint64_t dst_texture, uint64_t dst_slice,
    uint64_t dst_level, uint64_t dst_x, uint64_t dst_y, uint64_t dst_z);
int32_t hm_metal_objc_blit_generate_mipmaps(uint64_t encoder, uint64_t texture);
uint64_t hm_metal_objc_command_buffer_compute_encoder(uint64_t command_buffer, uint64_t dispatch_type);
void hm_metal_objc_compute_release(uint64_t encoder);
int32_t hm_metal_objc_compute_end(uint64_t encoder);
int32_t hm_metal_objc_compute_set_pipeline(uint64_t encoder, uint64_t pipeline);
int32_t hm_metal_objc_compute_set_buffer(uint64_t encoder, uint64_t buffer, uint64_t offset, uint64_t index);
int32_t hm_metal_objc_compute_set_buffer_offset(uint64_t encoder, uint64_t offset, uint64_t index);
int32_t hm_metal_objc_compute_set_bytes(uint64_t encoder, const uint8_t *bytes, uint64_t length, uint64_t index);
int32_t hm_metal_objc_compute_set_texture(uint64_t encoder, uint64_t texture, uint64_t index);
int32_t hm_metal_objc_compute_set_sampler(uint64_t encoder, uint64_t sampler, uint64_t index);
int32_t hm_metal_objc_compute_set_threadgroup_memory_length(uint64_t encoder, uint64_t length, uint64_t index);
int32_t hm_metal_objc_compute_dispatch_threadgroups(uint64_t encoder,
    uint64_t gx, uint64_t gy, uint64_t gz, uint64_t tx, uint64_t ty, uint64_t tz);
int32_t hm_metal_objc_compute_dispatch_threads(uint64_t encoder,
    uint64_t wx, uint64_t wy, uint64_t wz, uint64_t tx, uint64_t ty, uint64_t tz);
int32_t hm_metal_objc_compute_memory_barrier_scope(uint64_t encoder, uint64_t scope);
int32_t hm_metal_objc_compute_dispatch_threadgroups_indirect(uint64_t encoder, uint64_t buffer,
    uint64_t offset, uint64_t tx, uint64_t ty, uint64_t tz);
int32_t hm_metal_objc_blit_fill_buffer(uint64_t encoder, uint64_t buffer, uint64_t location,
    uint64_t length, uint8_t value);
int32_t hm_metal_objc_encoder_set_color_store_action(uint64_t encoder, uint64_t action, uint64_t index);
int32_t hm_metal_objc_encoder_set_depth_store_action(uint64_t encoder, uint64_t action);
int32_t hm_metal_objc_encoder_set_stencil_store_action(uint64_t encoder, uint64_t action);
uint64_t hm_metal_objc_device_max_threadgroup_memory_length(uint64_t device);
int32_t hm_metal_objc_device_max_threads_per_threadgroup(uint64_t device,
    uint64_t *out_w, uint64_t *out_h, uint64_t *out_d);
bool hm_metal_objc_device_supports_family(uint64_t device, int64_t family);
bool hm_metal_objc_device_supports_framebuffer_fetch(uint64_t device);
int32_t hm_metal_objc_glass_render(uint64_t device, uint64_t queue, uint64_t target_texture,
    uint64_t prev_cmd, uint64_t next_cmd, const HmGlassDescriptor *desc, uint64_t blur_epoch);
int32_t hm_metal_objc_glass_render_batch(uint64_t device, uint64_t queue, uint64_t target_texture,
    uint64_t prev_cmd, uint64_t next_cmd, const HmGlassDescriptor *descs, size_t count, uint64_t blur_epoch);
}

namespace {

// ============================================================================
// Inline GPU Vulkan Frosted Glass & Liquid Glass registry + encoder state
// ============================================================================
struct GlassBufSlot {
    uint64_t handle = 0;
    uint64_t offset = 0;
    std::vector<uint8_t> inlineBytes {};
    bool isBytes = false;
    bool bound = false;
};

struct GlassEncoderState {
    HmMetalRenderPassInfoEx passInfo {};
    void *cmdBufFacade = nullptr;
    uint64_t targetTexture = 0;
    uint8_t boundGlassId = 0;
    uint64_t nonGlassDraws = 0;
    uint64_t pipeline = 0;
    bool hasViewport = false;
    double viewport[6] {};
    bool hasScissor = false;
    uint64_t scissor[4] {};
    GlassBufSlot vBuf[32] {};
    GlassBufSlot fBuf[32] {};
    uint64_t fTex[32] {};
    bool fTexBound[32] {};
    uint8_t fTexGlassId[32] {};
    uint64_t fSamp[32] {};
    bool fSampBound[32] {};
    uint64_t depthStencil = 0;
    bool hasDepthStencil = false;
    uint32_t stencilFront = 0, stencilBack = 0;
    bool hasStencilRef = false;
    uint64_t cullMode = 0;
    bool hasCull = false;
    uint64_t frontFace = 0;
    bool hasFrontFace = false;
    float blendColor[4] {};
    bool hasBlendColor = false;
    std::vector<HmGlassDescriptor> pendingGlass {};
    uint64_t pendingGlassEpoch = 0;
    uint64_t renderedGlassMask[4] {};
};

std::mutex gGlassMutex;
HmGlassDescriptor gGlassTable[256] {};
uint8_t gGlassNextId = 1;
std::unordered_map<void *, GlassEncoderState> gGlassEncoders;
std::atomic<uint64_t> gGlassFrameEpoch {1};
std::atomic<float> gGlassOccluderTopY {0.0f};
std::atomic<bool> gGlassDirtyThisWalk {false};
std::atomic<bool> gGlassAnyRegistered {false};
std::atomic<uint32_t> gGlassTargetWidth {0};
std::atomic<uint32_t> gGlassTargetHeight {0};

static uint8_t DetectGlassSentinelId(const uint8_t *b, size_t len, uint64_t w, uint64_t h, uint64_t bytesPerRow)
{
    if (!b || w != 2 || h != 2 || bytesPerRow < 8 || len < bytesPerRow + 8) return 0;
    const uint8_t *r0 = b;
    const uint8_t *r1 = b + bytesPerRow;
    const uint8_t *px[4] = {r0, r0 + 4, r1, r1 + 4};
    // Check RGBA (0x48, 0x4D, id, 0xFF) or BGRA (id, 0x4D, 0x48, 0xFF) across all 4 pixels.
    if (px[0][0] == 0x48 && px[0][1] == 0x4D && px[0][3] == 0xFF && px[0][2] >= 1 && px[0][2] <= 254) {
        const uint8_t id = px[0][2];
        for (int p = 1; p < 4; ++p) {
            if (px[p][0] != 0x48 || px[p][1] != 0x4D || px[p][2] != id || px[p][3] != 0xFF)
                return 0;
        }
        return id;
    }
    if (px[0][2] == 0x48 && px[0][1] == 0x4D && px[0][3] == 0xFF && px[0][0] >= 1 && px[0][0] <= 254) {
        const uint8_t id = px[0][0];
        for (int p = 1; p < 4; ++p) {
            if (px[p][0] != id || px[p][1] != 0x4D || px[p][2] != 0x48 || px[p][3] != 0xFF)
                return 0;
        }
        return id;
    }
    return 0;
}

static bool FlushPendingGlassBatch(void *encoderFacade, bool reopenEncoder);
static bool TryRunInlineGlassDraw(void *encoderFacade);


constexpr uint64_t kWidth = 256;
constexpr uint64_t kHeight = 256;
constexpr uint64_t kA8Unorm = 1;
constexpr uint64_t kRGBA8Unorm = 70;
constexpr uint64_t kBGRA8Unorm = 80;
constexpr uint64_t kRGBA16Unorm = 110;
constexpr uint64_t kBGRA10XR = 115;
constexpr uint64_t kTextureType2D = 2;
constexpr uint64_t kTextureUsageShaderRead = 0x1;
constexpr uint64_t kTextureUsageRenderTarget = 0x4;
constexpr uint64_t kCompleted = 4;
// Native Apple CARenderer scene-0 reference (tests/ca_renderer_scene0.m).
constexpr uint64_t kScene0ReferenceFnv1a64 = 0xd15e8d0a54169a25ULL;
// Native Maleoon blend rounding: R is one LSB lower only in the 4,800
// red/green-overlap texels not covered by the opaque blue layer.
constexpr uint64_t kScene0MaleoonRoundingFnv1a64 = 0x8445581fde5db025ULL;
// Native Apple CARenderer scene-1 reference, same CGImage and layer geometry.
constexpr uint64_t kScene1ReferenceFnv1a64 = 0x71b0a93f2a0f4f25ULL;
// Native Apple CARenderer scene-2 reference: a real axial CAGradientLayer,
// opaque red at startPoint=(0,0.5), opaque blue at endPoint=(1,0.5).
constexpr uint64_t kScene2ReferenceFnv1a64 = 0x7103cb201d85fe35ULL;
// Native Apple CARenderer scene-3 reference: guest CoreText draws "鸿蒙"
// from the bundled PingFang SC 32pt TTF into a real 224x64 CGBitmapContext.
// CGBitmapContextCreateImage supplies an ordinary CALayer's contents. No old
// CATextLayer hash, backend profile or reference texel constructs the scene.
constexpr uint64_t kScene3AppleReferenceFnv1a64 = 0x1ff8a71d36a1d74cULL;
constexpr uint64_t kScene3BackendReferenceFnv1a64 = 0xf30c0f733e400003ULL;
constexpr size_t kMaxLoggedSelectors = 32;

void Log(const char *level, const std::string &message);

// One-time: log a known function's runtime address so a crash PC in this
// library can be symbolized against the local .so without /proc access.
static const bool facadeBaseLogged = [] {
#if HM_CA_HAS_HILOG
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCARenderer",
        "facade base marker: Log=%{public}p", reinterpret_cast<const void *>(&Log));
#else
    std::fprintf(stderr, "HarmoniosCARenderer host log bridge ready\n");
#endif
    return true;
}();

inline bool FacadeVerbose()
{
    static const bool verbose = [] {
        const char *flag = getenv("HM_CA_FACADE_VERBOSE");
        return flag && flag[0] == '1';
    }();
    return verbose;
}

void Log(const char *level, const std::string &message)
{
    // INFO diagnostics are off by default: the encode path logs per draw
    // and per buffer binding (hundreds of hilog writes per frame cost
    // 30-150ms of the ~150ms render stage). Enable with
    // HM_CA_FACADE_VERBOSE=1 for per-call traces; errors always emit.
    if (!FacadeVerbose() && std::strcmp(level, "ERROR") != 0) return;
#if HM_CA_HAS_HILOG
    OH_LOG_Print(LOG_APP, std::strcmp(level, "ERROR") == 0 ? LOG_ERROR : LOG_INFO,
        0x484d, "HarmoniosCARenderer", "%{public}s: %{public}s", level, message.c_str());
#else
    std::fprintf(stderr, "HarmoniosCARenderer %s: %s\n", level, message.c_str());
#endif
}

// Per-frame facade call accounting: accumulated per category and sampled
// (and reset) by the render-stage diagnostics so the CARenderer render
// cost can be attributed to draw calls, buffer/pipeline/texture bindings
// or other encoder work.
struct FacadeProfile {
    std::mutex mutex;
    uint64_t nsDraw = 0, nsBuffer = 0, nsPipeline = 0, nsTexture = 0, nsOther = 0;
    uint64_t draws = 0, buffers = 0, pipelines = 0, textures = 0, others = 0;
    void add(int slot, uint64_t ns) {
        std::lock_guard<std::mutex> lock(mutex);
        switch (slot) {
            case 0: nsDraw += ns; ++draws; break;
            case 1: nsBuffer += ns; ++buffers; break;
            case 2: nsPipeline += ns; ++pipelines; break;
            case 3: nsTexture += ns; ++textures; break;
            default: nsOther += ns; ++others; break;
        }
    }
    std::string sample() {
        std::lock_guard<std::mutex> lock(mutex);
        std::string out = "draw=" + std::to_string(nsDraw / 1000) + "us/" + std::to_string(draws) +
            " buffer=" + std::to_string(nsBuffer / 1000) + "us/" + std::to_string(buffers) +
            " pipeline=" + std::to_string(nsPipeline / 1000) + "us/" + std::to_string(pipelines) +
            " texture=" + std::to_string(nsTexture / 1000) + "us/" + std::to_string(textures) +
            " other=" + std::to_string(nsOther / 1000) + "us/" + std::to_string(others);
        nsDraw = nsBuffer = nsPipeline = nsTexture = nsOther = 0;
        draws = buffers = pipelines = textures = others = 0;
        return out;
    }
};
static FacadeProfile g_facadeProfile;
static std::atomic<bool> g_profileFrameActive {false};
static std::atomic<bool> gAnySnapshotOrAuditPipeline {false};

// Ultra-lightweight 2s Metal render perf counters (relaxed atomics; 0 syscalls per draw).
struct MetalPerfCounters {
    std::atomic<uint64_t> draws {0};
    std::atomic<uint64_t> pipelines {0};
    std::atomic<uint64_t> buffers {0};
    std::atomic<uint64_t> textures {0};
    std::atomic<uint64_t> encoders {0};
    std::atomic<uint64_t> encodeNs {0};
    std::atomic<uint64_t> commitNs {0};
    std::atomic<uint64_t> gpuWaitNs {0};
};
static MetalPerfCounters gMetalPerf;

uint64_t Handle(void *object);

struct ThreadActiveEncoderCache {
    void *obj = nullptr;
    uint64_t handle = 0;
    hm::graphics::RenderGeometry geometry {};
    uint64_t openNs = 0;
};
static thread_local ThreadActiveEncoderCache t_activeEnc {};

inline uint64_t FastEncoderHandle(void *self)
{
    if (t_activeEnc.obj == self && t_activeEnc.handle) return t_activeEnc.handle;
    return Handle(self);
}

inline uint64_t MonotonicNsFast()
{
    timespec ts {};
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return uint64_t(ts.tv_sec) * 1000000000ULL + ts.tv_nsec;
}

class FacadeSlotTimer {
public:
    explicit FacadeSlotTimer(int slot)
        : slot_(slot), active_(g_profileFrameActive.load(std::memory_order_relaxed)) {
        if (active_) start_ = std::chrono::steady_clock::now();
    }
    ~FacadeSlotTimer() {
        if (!active_) return;
        g_facadeProfile.add(slot_,
            std::chrono::duration_cast<std::chrono::nanoseconds>(
                std::chrono::steady_clock::now() - start_).count());
    }
private:
    int slot_;
    bool active_;
    std::chrono::steady_clock::time_point start_;
};

struct BridgePhaseProfile {
    uint64_t lookupNs = 0;
    uint64_t lookupCalls = 0;
    uint64_t backendNs[4] = {};
    uint64_t backendCalls[4] = {};
    static thread_local BridgePhaseProfile instance;
};
thread_local BridgePhaseProfile BridgePhaseProfile::instance;

// Separate Objective-C IMP resolution (Lookup + selector/runtime work)
// from the actual hm_metal_objc_* -> Rust/Vulkan backend calls. Without
// these buckets, "facade" mixes our C++ glue with Apple's own guest work
// and cannot answer where carender is really going.
class BridgePhaseTimer {
public:
    explicit BridgePhaseTimer(int phase)
        : phase_(phase), active_(g_profileFrameActive.load(std::memory_order_relaxed)) {
        if (active_) start_ = std::chrono::steady_clock::now();
    }
    ~BridgePhaseTimer() {
        if (!active_) return;
        auto &p = BridgePhaseProfile::instance;
        const auto elapsed = std::chrono::duration_cast<std::chrono::nanoseconds>(
            std::chrono::steady_clock::now() - start_).count();
        if (phase_ < 0) {
            p.lookupNs += elapsed;
            ++p.lookupCalls;
        } else {
            p.backendNs[phase_] += elapsed;
            ++p.backendCalls[phase_];
        }
    }
private:
    int phase_;
    bool active_;
    std::chrono::steady_clock::time_point start_;
};

static std::string BridgePhaseSample()
{
    auto &p = BridgePhaseProfile::instance;
    std::string out = "lookup=" + std::to_string(p.lookupNs / 1000) + "us/" + std::to_string(p.lookupCalls) +
        " backend[draw=" + std::to_string(p.backendNs[0] / 1000) + "us/" + std::to_string(p.backendCalls[0]) +
        " buffer=" + std::to_string(p.backendNs[1] / 1000) + "us/" + std::to_string(p.backendCalls[1]) +
        " pipeline=" + std::to_string(p.backendNs[2] / 1000) + "us/" + std::to_string(p.backendCalls[2]) +
        " texture=" + std::to_string(p.backendNs[3] / 1000) + "us/" + std::to_string(p.backendCalls[3]) + "]";
    p.lookupNs = p.lookupCalls = 0;
    for (int i = 0; i < 4; ++i) p.backendNs[i] = p.backendCalls[i] = 0;
    return out;
}

uint64_t StripCode(uint64_t pointer)
{
#if defined(__aarch64__)
    return hm_pac_strip_instruction(pointer);
#else
    return pointer;
#endif
}

uint64_t StripData(uint64_t pointer)
{
#if defined(__aarch64__)
    return hm_pac_strip_data(pointer);
#else
    return pointer;
#endif
}

template <typename T>
T CodePointer(uint64_t pointer)
{
    if (!pointer) return nullptr;
    const uint64_t raw = StripCode(pointer);
#if defined(__aarch64__) && defined(__APPLE__)
    return reinterpret_cast<T>(hm_pac_sign_pointer(raw, 0, 0));
#else
    // The ELF host emits plain BLR, not BLRAA. Native C++ calls require a
    // canonical code address even when the destination contains Apple code.
    return reinterpret_cast<T>(raw);
#endif
}

template <typename T>
T HostImplementation(T pointer)
{
#if defined(__aarch64__) && !defined(__APPLE__)
    // The installed Apple cache may have PAC authentication stripped offline.
    // Match its convention for IMPs stored into that guest's ObjC runtime.
    return reinterpret_cast<T>(hm_guest_sign_pointer(reinterpret_cast<uint64_t>(pointer),0,0));
#elif defined(__aarch64__)
    return reinterpret_cast<T>(hm_pac_sign_pointer(reinterpret_cast<uint64_t>(pointer),0,0));
#else
    return pointer;
#endif
}

using namespace hm::graphics;
RendererSessionState &Renderer()
{
    // Session construction happens before signal handlers/guest execution.
    // Root and worker threads select the same owner through GuestSessionScope.
    return *hm::probe::CurrentSession().renderer;
}

template <typename T>
bool ResolveRuntime(T &output, const char *name, std::vector<std::string> &missing)
{
    const uint64_t address = HmGuestObjcRuntimeSymbol(name);
    if (!address) {
        missing.emplace_back(name);
        return false;
    }
    output = CodePointer<T>(address);
    return output != nullptr;
}

bool EnsureRuntime()
{
    if (Renderer().runtimeReady) return true;
    std::lock_guard<std::mutex> lock(Renderer().runtimeMutex);
    if (Renderer().runtimeReady) return true;
    RuntimeApi api;
    std::vector<std::string> missing;
    ResolveRuntime(api.objc_getClass, "_objc_getClass", missing);
    ResolveRuntime(api.objc_allocateClassPair, "_objc_allocateClassPair", missing);
    ResolveRuntime(api.objc_registerClassPair, "_objc_registerClassPair", missing);
    ResolveRuntime(api.class_addMethod, "_class_addMethod", missing);
    ResolveRuntime(api.class_addProtocol, "_class_addProtocol", missing);
    ResolveRuntime(api.class_conformsToProtocol, "_class_conformsToProtocol", missing);
    ResolveRuntime(api.object_getClass, "_object_getClass", missing);
    ResolveRuntime(api.class_getName, "_class_getName", missing);
    ResolveRuntime(api.class_getSuperclass, "_class_getSuperclass", missing);
    ResolveRuntime(api.class_getInstanceMethod, "_class_getInstanceMethod", missing);
    ResolveRuntime(api.sel_registerName, "_sel_registerName", missing);
    ResolveRuntime(api.sel_getName, "_sel_getName", missing);
    ResolveRuntime(api.class_getMethodImplementation, "_class_getMethodImplementation", missing);
    ResolveRuntime(api.class_respondsToSelector, "_class_respondsToSelector", missing);
    ResolveRuntime(api.method_getTypeEncoding, "_method_getTypeEncoding", missing);
    ResolveRuntime(api.objc_getProtocol, "_objc_getProtocol", missing);
    ResolveRuntime(api.objc_copyProtocolList, "_objc_copyProtocolList", missing);
    ResolveRuntime(api.protocol_getName, "_protocol_getName", missing);
    ResolveRuntime(api.protocol_getMethodDescription, "_protocol_getMethodDescription", missing);
    ResolveRuntime(api.guest_free, "_free", missing);
    ResolveRuntime(api.dlopen, "_dlopen", missing);
    ResolveRuntime(api.dlsym, "_dlsym", missing);
    if (api.dlsym) {
        api.method_setImplementation = CodePointer<decltype(api.method_setImplementation)>(reinterpret_cast<uint64_t>(
            api.dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "method_setImplementation")));
        api.object_dispose = CodePointer<decltype(api.object_dispose)>(reinterpret_cast<uint64_t>(
            api.dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "object_dispose")));
        if (!api.object_dispose) missing.push_back("object_dispose");
        api.block_copy = CodePointer<decltype(api.block_copy)>(reinterpret_cast<uint64_t>(
            api.dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "_Block_copy")));
        api.block_release = CodePointer<decltype(api.block_release)>(reinterpret_cast<uint64_t>(
            api.dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "_Block_release")));
        api.stackBlockClass = api.dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "_NSConcreteStackBlock");
        if (!api.block_copy || !api.block_release || !api.stackBlockClass) missing.push_back("Block runtime");
    }
    if (!missing.empty()) {
        std::ostringstream error;
        error << "guest runtime symbols unavailable:";
        for (const auto &name : missing) error << ' ' << name;
        Renderer().runtimeError = error.str();
        return false;
    }
    Renderer().runtime = api;
    // RTLD_NOW on Darwin is 2. Loading the real frameworks also makes their
    // classes, protocols, C entry points and exported NSString keys visible.
    const char *const frameworks[] = {
        "/System/Library/Frameworks/Foundation.framework/Foundation",
        "/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics",
        "/System/Library/Frameworks/CoreText.framework/CoreText",
        "/System/Library/Frameworks/Metal.framework/Metal",
        "/System/Library/Frameworks/QuartzCore.framework/QuartzCore",
    };
    for (const char *path : frameworks) {
        if (!Renderer().runtime.dlopen(path, 2)) {
            Renderer().runtimeError = std::string("guest dlopen failed: ") + path;
            Renderer().runtime = {};
            return false;
        }
    }
    Renderer().runtimeReady = true;
    Renderer().runtimeError.clear();
    return true;
}

void *Selector(const char *name)
{
    if (!Renderer().runtimeReady || !name) return nullptr;
    return reinterpret_cast<void *>(StripData(
        reinterpret_cast<uint64_t>(Renderer().runtime.sel_registerName(name))));
}

void *GetClass(const char *name)
{
    return Renderer().runtimeReady && name ? Renderer().runtime.objc_getClass(name) : nullptr;
}

void *Lookup(void *receiver, const char *name)
{
    BridgePhaseTimer bridgePhaseTimer(-1);
    if (!receiver || !name) return nullptr;
    void *selector = Selector(name);
    void *cls = Renderer().runtime.object_getClass(receiver);
    if (!selector || !cls || !Renderer().runtime.class_respondsToSelector(cls, selector)) return nullptr;
    return CodePointer<void *>(reinterpret_cast<uint64_t>(
        Renderer().runtime.class_getMethodImplementation(cls, selector)));
}

// Local equivalents of the execution probe's minimal helpers. They resolve
// through Apple class_getMethodImplementation rather than objc_msgSend so the
// same PAC convention is applied at every indirect guest call.
void *CallObject(void *receiver, const char *name)
{
    void *implementation = Lookup(receiver, name);
    if (!implementation) return nullptr;
    using Method = void *(*)(void *, void *);
    return reinterpret_cast<Method>(implementation)(receiver, Selector(name));
}

void *CallObjects(void *receiver, const char *name, void *a0 = nullptr,
    void *a1 = nullptr, void *a2 = nullptr, void *a3 = nullptr, void *a4 = nullptr)
{
    void *implementation = Lookup(receiver, name);
    if (!implementation) return nullptr;
    using Method = void *(*)(void *, void *, void *, void *, void *, void *, void *);
    return reinterpret_cast<Method>(implementation)(receiver, Selector(name), a0, a1, a2, a3, a4);
}

bool CallVoid(void *receiver, const char *name)
{
    void *implementation = Lookup(receiver, name);
    if (!implementation) return false;
    using Method = void (*)(void *, void *);
    reinterpret_cast<Method>(implementation)(receiver, Selector(name));
    return true;
}

bool CallVoidObjects(void *receiver, const char *name, void *a0 = nullptr,
    void *a1 = nullptr, void *a2 = nullptr, void *a3 = nullptr, void *a4 = nullptr)
{
    void *implementation = Lookup(receiver, name);
    if (!implementation) return false;
    using Method = void (*)(void *, void *, void *, void *, void *, void *, void *);
    reinterpret_cast<Method>(implementation)(receiver, Selector(name), a0, a1, a2, a3, a4);
    return true;
}

constexpr uint32_t kDefaultTextureSwizzle = 0x05040302u;

uint32_t CallSwizzle(void *receiver, const char *name)
{
    void *implementation = Lookup(receiver, name);
    if (!implementation) return kDefaultTextureSwizzle;
    using Method = uint32_t (*)(void *, void *);
    return reinterpret_cast<Method>(implementation)(receiver, Selector(name));
}

uint64_t CallUint(void *receiver, const char *name)
{
    void *implementation = Lookup(receiver, name);
    if (!implementation) return 0;
    using Method = uint64_t (*)(void *, void *);
    return reinterpret_cast<Method>(implementation)(receiver, Selector(name));
}

float CallFloat(void *receiver, const char *name)
{
    void *implementation = Lookup(receiver, name);
    if (!implementation) return 0;
    using Method = float (*)(void *, void *);
    return reinterpret_cast<Method>(implementation)(receiver, Selector(name));
}

double CallDouble(void *receiver, const char *name)
{
    void *implementation = Lookup(receiver, name);
    if (!implementation) return 0;
    using Method = double (*)(void *, void *);
    return reinterpret_cast<Method>(implementation)(receiver, Selector(name));
}

CGSize CallSize(void *receiver, const char *name)
{
    CGSize value {};
    void *implementation = Lookup(receiver, name);
    if (!implementation) return value;
    using Method = CGSize (*)(void *, void *);
    return reinterpret_cast<Method>(implementation)(receiver, Selector(name));
}

static_assert(sizeof(CGPoint) == 16 && sizeof(CGRect) == 32 && sizeof(CATransform3D) == 128,
    "ARM64 CoreGraphics/CoreAnimation layout");

struct MTLTextureDescriptorPrivatePrefix {
    uint64_t textureType, pixelFormat, width, height, depth, mipmapLevelCount, sampleCount, arrayLength;
    bool zeroFill;
    uint64_t rotation;
    bool framebufferOnly, isDrawable;
    uint32_t swizzle;
    bool writeSwizzleEnabled;
    uint64_t compressionMode, usage;
};
static_assert(sizeof(MTLTextureDescriptorPrivatePrefix) == 112 &&
    offsetof(MTLTextureDescriptorPrivatePrefix, width) == 16 &&
    offsetof(MTLTextureDescriptorPrivatePrefix, usage) == 104,
    "MTLTextureDescriptorPrivate prefix layout");

struct MTLOrigin { uint64_t x, y, z; };
struct MTLSize { uint64_t width, height, depth; };
struct MTLRegion { MTLOrigin origin; MTLSize size; };
struct MTLClearColor { double red, green, blue, alpha; };
struct MTLViewport { double originX, originY, width, height, znear, zfar; };
struct MTLScissorRect { uint64_t x, y, width, height; };
static_assert(sizeof(MTLRegion) == 48, "ARM64 MTLRegion layout");
static_assert(sizeof(MTLClearColor) == 32, "ARM64 MTLClearColor layout");

MTLClearColor CallClearColor(void *receiver, const char *name)
{
    void *implementation = Lookup(receiver, name);
    if (!implementation) return {0, 0, 0, 1};
    using Method = MTLClearColor (*)(void *, void *);
    return reinterpret_cast<Method>(implementation)(receiver, Selector(name));
}

bool CallBool(void *receiver, const char *name)
{
    void *implementation = Lookup(receiver, name);
    if (!implementation) return false;
    using Method = bool (*)(void *, void *);
    return reinterpret_cast<Method>(implementation)(receiver, Selector(name));
}

bool SetRect(void *receiver, const char *name, CGRect value)
{
    void *implementation = Lookup(receiver, name);
    if (!implementation) return false;
    using Method = void (*)(void *, void *, CGRect);
    reinterpret_cast<Method>(implementation)(receiver, Selector(name), value);
    return true;
}

CGRect CallRect(void *receiver, const char *name)
{
    CGRect value {};
    void *implementation = Lookup(receiver, name);
    if (!implementation) return value;
    using Method = CGRect (*)(void *, void *);
    return reinterpret_cast<Method>(implementation)(receiver, Selector(name));
}

bool SetPoint(void *receiver, const char *name, CGPoint value)
{
    void *implementation = Lookup(receiver, name);
    if (!implementation) return false;
    using Method = void (*)(void *, void *, CGPoint);
    reinterpret_cast<Method>(implementation)(receiver, Selector(name), value);
    return true;
}

bool SetBool(void *receiver, const char *name, bool value)
{
    void *implementation = Lookup(receiver, name);
    if (!implementation) return false;
    using Method = void (*)(void *, void *, bool);
    reinterpret_cast<Method>(implementation)(receiver, Selector(name), value);
    return true;
}

bool SetUint(void *receiver, const char *name, uint64_t value)
{
    void *implementation = Lookup(receiver, name);
    if (!implementation) return false;
    using Method = void (*)(void *, void *, uint64_t);
    reinterpret_cast<Method>(implementation)(receiver, Selector(name), value);
    return true;
}

bool SetDouble(void *receiver, const char *name, double value)
{
    void *implementation = Lookup(receiver, name);
    if (!implementation) return false;
    using Method = void (*)(void *, void *, double);
    reinterpret_cast<Method>(implementation)(receiver, Selector(name), value);
    return true;
}

bool SetLayerTransform(void *receiver, CATransform3D transform)
{
    void *implementation = Lookup(receiver, "setTransform:");
    if (!implementation) return false;
    using Method = void (*)(void *, void *, CATransform3D);
    reinterpret_cast<Method>(implementation)(receiver, Selector("setTransform:"), transform);
    return true;
}

std::string BridgeError()
{
    const char *error = hm_metal_objc_last_error();
    return error && *error ? error : "unspecified Metal bridge error";
}


thread_local std::string t_facadeError;

void NoteUnimplemented(void *receiver, void *selector)
{
    const char *selectorName = selector ? Renderer().runtime.sel_getName(selector) : nullptr;
    void *cls = receiver ? Renderer().runtime.object_getClass(receiver) : nullptr;
    const char *className = cls ? Renderer().runtime.class_getName(cls) : nullptr;
    std::string key = std::string(className ? className : "<nil>") + " " +
        (selectorName ? selectorName : "<nil>");
    {
        std::lock_guard<std::mutex> lock(Renderer().selectorMutex);
        if (!Renderer().seenSelectors.insert(key).second) return;
        if (Renderer().unimplementedSelectors.size() < kMaxLoggedSelectors)
            Renderer().unimplementedSelectors.push_back(key);
    }
    Log("INFO", key + ": unimplemented selector; forwarding a zero return");
#if HM_CA_HAS_HILOG
    static std::atomic<unsigned> unimplLogs {0};
    if (unimplLogs.fetch_add(1, std::memory_order_relaxed) < 64) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMetalLayer",
            "MTL unimplemented pid=%{public}llu %{public}s",
            static_cast<unsigned long long>(hm::probe::CurrentSession().logicalPid),
            key.c_str());
    }
#endif
}

constexpr const char *kFacadeProtocols[kFacadeCount][4] = {
    {"MTLDeviceSPI", "MTLDevice", nullptr, nullptr},
    {"MTLTextureSPI", "MTLTexture", "MTLTextureImplementation", "MTLResourceSPI"},
    {"MTLCommandQueueSPI", "MTLCommandQueue", nullptr, nullptr},
    {"MTLCommandBufferSPI", "MTLCommandBuffer", nullptr, nullptr},
    {"MTLLibrarySPI", "MTLLibrary", nullptr, nullptr},
    {"MTLFunctionSPI", "MTLFunction", nullptr, nullptr},
    {"MTLRenderPipelineStateSPI", "MTLRenderPipelineState", nullptr, nullptr},
    {"MTLBufferSPI", "MTLBuffer", "MTLResourceSPI", "MTLResource"},
    {"MTLRenderCommandEncoderSPI", "MTLRenderCommandEncoder", "MTLCommandEncoder", nullptr},
    {"MTLSamplerStateSPI", "MTLSamplerState", "MTLAllocation", nullptr},
    {"MTLBlitCommandEncoderSPI", "MTLBlitCommandEncoder", "MTLCommandEncoder", nullptr},
    {"MTLDepthStencilStateSPI", "MTLDepthStencilState", nullptr, nullptr},
    {"MTLComputePipelineStateSPI", "MTLComputePipelineState", nullptr, nullptr},
    {"MTLComputeCommandEncoderSPI", "MTLComputeCommandEncoder", "MTLCommandEncoder", nullptr},
};

void *MethodSignatureForSelector(void *self, void *, void *selector)
{
    void *cls = Renderer().runtime.object_getClass(self);
    void *method = Renderer().runtime.class_getInstanceMethod(cls, selector);
    if (method) {
        const char *types = Renderer().runtime.method_getTypeEncoding(method);
        if (types) return CallObjects(GetClass("NSMethodSignature"),
            "signatureWithObjCTypes:", const_cast<char *>(types));
    }
    // Avoid walking unrelated protocol lists in the guest dyld cache.
    const auto &classes = Renderer().facadeClasses;
    const auto *found = std::find(classes.begin(), classes.end(), cls);
    if (found == classes.end()) return nullptr;
    for (const char *name : kFacadeProtocols[found - classes.begin()]) {
        if (!name) continue;
        void *protocol = Renderer().runtime.objc_getProtocol(name);
        if (!protocol) continue;
        for (int required = 1; required >= 0; --required) {
            ObjcMethodDescription description = Renderer().runtime.protocol_getMethodDescription(
                protocol, selector, required != 0, true);
            if (description.name && description.types) {
                return CallObjects(GetClass("NSMethodSignature"),
                    "signatureWithObjCTypes:", const_cast<char *>(description.types));
            }
        }
    }
    const char *name = Renderer().runtime.sel_getName(selector);
    const char *clsName = Renderer().runtime.class_getName(cls);
    Log("INFO", std::string("Metal facade missing signature: ") + (clsName ? clsName : "?") + " " + (name ? name : "<unknown>"));
#if HM_CA_HAS_HILOG
    static std::atomic<unsigned> missingSigLogs {0};
    if (missingSigLogs.fetch_add(1, std::memory_order_relaxed) < 32) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosMetalLayer",
            "MTL missing signature pid=%{public}llu %{public}s %{public}s",
            static_cast<unsigned long long>(hm::probe::CurrentSession().logicalPid),
            clsName ? clsName : "?",
            name ? name : "<unknown>");
    }
#endif
    return nullptr;
}

void ForwardInvocation(void *self, void *, void *invocation)
{
    void *selector = CallObject(invocation, "selector");
    NoteUnimplemented(self, selector);
    void *signature = CallObject(invocation, "methodSignature");
    const uint64_t length = signature ? CallUint(signature, "methodReturnLength") : 0;
    if (!length) return;
    if (length > 4096) {
        Log("ERROR", "refusing an excessive forwarded return allocation");
        return;
    }
    std::vector<uint8_t> zero(static_cast<size_t>(length), 0);
    CallVoidObjects(invocation, "setReturnValue:", zero.data());
}


const std::array<const char *, kFacadeCount> g_facadeNames {{
    "HarmoniosMetalDevice", "HarmoniosMetalTexture",
    "HarmoniosMetalCommandQueue", "HarmoniosMetalCommandBuffer",
    "HarmoniosMetalLibrary", "HarmoniosMetalFunction", "HarmoniosMetalRenderPipelineState",
    "HarmoniosMetalBuffer", "HarmoniosMetalRenderCommandEncoder",
    "HarmoniosMetalSamplerState", "HarmoniosMetalBlitCommandEncoder",
    "HarmoniosMetalDepthStencilState", "HarmoniosMetalComputePipelineState",
    "HarmoniosMetalComputeCommandEncoder"
}};



std::atomic<uint64_t> g_handleCacheGen {1};
std::atomic_flag g_fastCacheLock = ATOMIC_FLAG_INIT;
struct HandleCacheEntry {
    void *obj = nullptr;
    uint64_t handle = 0;
    FacadeKind kind = FacadeKind::Count;
    uint64_t gen = 0;
};
std::array<HandleCacheEntry, 64> g_handleCache {};

struct ActiveEncoderCache {
    void *encoder = nullptr;
    uint64_t lastPipeline = 0;
    uint64_t lastFragTex[4] = {};
    bool fragTexBound[4] = {};
    void reset(void *enc = nullptr) {
        encoder = enc;
        lastPipeline = 0;
        for (int i = 0; i < 4; ++i) { lastFragTex[i] = 0; fragTexBound[i] = false; }
    }
};
ActiveEncoderCache g_encCache {};

struct FastSpinGuard {
    FastSpinGuard() { while (g_fastCacheLock.test_and_set(std::memory_order_acquire)) {} }
    ~FastSpinGuard() { g_fastCacheLock.clear(std::memory_order_release); }
};

inline bool LookupHandleFast(void *object, uint64_t &outHandle, FacadeKind &outKind)
{
    if (!object) {
        outHandle = 0;
        outKind = FacadeKind::Count;
        return false;
    }
    const uint64_t gen = g_handleCacheGen.load(std::memory_order_relaxed);
    const size_t slot = (reinterpret_cast<uintptr_t>(object) >> 4) & 63u;
    {
        FastSpinGuard guard;
        const auto &cached = g_handleCache[slot];
        if (cached.obj == object && cached.gen == gen) {
            outHandle = cached.handle;
            outKind = cached.kind;
            return outKind != FacadeKind::Count;
        }
    }
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto found = Renderer().handles.find(object);
    if (found == Renderer().handles.end()) {
        outHandle = 0;
        outKind = FacadeKind::Count;
        return false;
    }
    outHandle = found->second.handle;
    outKind = found->second.kind;
    {
        FastSpinGuard guard;
        g_handleCache[slot] = {object, outHandle, outKind, gen};
    }
    return true;
}

uint64_t Handle(void *object)
{
    uint64_t h = 0;
    FacadeKind k = FacadeKind::Count;
    LookupHandleFast(object, h, k);
    return h;
}

FacadeKind Kind(void *object)
{
    uint64_t h = 0;
    FacadeKind k = FacadeKind::Count;
    LookupHandleFast(object, h, k);
    return k;
}

uint64_t TakeHandle(void *object, FacadeKind expected, uint64_t *snapshot = nullptr)
{
    HandleEntry entry {FacadeKind::Count, 0};
    {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        auto found = Renderer().handles.find(object);
        if (found == Renderer().handles.end() || found->second.kind != expected) return 0;
        entry = found->second;
        Renderer().handles.erase(found);
        g_handleCacheGen.fetch_add(1, std::memory_order_relaxed);
    }
    if (entry.label) CallVoid(entry.label, "release");
    if (entry.parent) CallVoid(entry.parent, "release");
    if (entry.iosurface) CallVoid(entry.iosurface, "release");
    if (entry.parentBuffer) CallVoid(entry.parentBuffer, "release");
    if (entry.parentTexture) CallVoid(entry.parentTexture, "release");
    for (void *drawable : entry.presentDrawables) {
        if (drawable) CallVoid(drawable, "release");
    }
#ifdef HM_CA_SNAPSHOT_CANDIDATE
    if (snapshot) *snapshot = entry.snapshotTarget;
    else if (entry.snapshotTarget) hm_metal_objc_texture_release(entry.snapshotTarget);
#else
    (void)snapshot;
#endif
    return entry.handle;
}

uint64_t CommandBufferProtection(void *object)
{
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto found = Renderer().handles.find(object);
    return found != Renderer().handles.end() && found->second.kind == FacadeKind::CommandBuffer
        ? found->second.protectionOptions : 0;
}

void *Parent(void *object)
{
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto found = Renderer().handles.find(object);
    return found == Renderer().handles.end() ? nullptr : found->second.parent;
}

void ReleaseRustHandle(FacadeKind kind, uint64_t handle)
{
    if (!handle) return;
    switch (kind) {
    case FacadeKind::Device: hm_metal_objc_device_release(handle); break;
    case FacadeKind::Texture: hm_metal_objc_texture_release(handle); break;
    case FacadeKind::Queue: hm_metal_objc_queue_release(handle); break;
    case FacadeKind::CommandBuffer: hm_metal_objc_command_buffer_release(handle); break;
    case FacadeKind::Library: hm_metal_objc_library_release(handle); break;
    case FacadeKind::Function: hm_metal_objc_function_release(handle); break;
    case FacadeKind::Pipeline: hm_metal_objc_pipeline_release(handle); break;
    case FacadeKind::Buffer: hm_metal_objc_buffer_release(handle); break;
    case FacadeKind::RenderEncoder: hm_metal_objc_encoder_release(handle); break;
    case FacadeKind::Sampler: hm_metal_objc_sampler_release(handle); break;
    case FacadeKind::BlitEncoder: hm_metal_objc_blit_release(handle); break;
    case FacadeKind::DepthStencil: hm_metal_objc_depth_stencil_release(handle); break;
    case FacadeKind::ComputePipeline: hm_metal_objc_compute_pipeline_release(handle); break;
    case FacadeKind::ComputeEncoder: hm_metal_objc_compute_release(handle); break;
    case FacadeKind::Count: break;
    }
}

struct QueueDispatchQueues {
    void *submissionQueue = nullptr;
    void *completionQueue = nullptr;
};
std::mutex g_queueDispatchMutex;
std::unordered_map<void *, QueueDispatchQueues> g_queueDispatchMap;

struct BufferNoCopyDeallocator {
    void *block = nullptr;
    void *bytes = nullptr;
    uint64_t length = 0;
};
std::mutex g_bufferDeallocatorMutex;
std::unordered_map<void *, BufferNoCopyDeallocator> g_bufferDeallocatorMap;

struct SharedEventWaiter {
    uint64_t value = 0;
    void *block = nullptr; // copied ObjC block
};
struct SharedEventState {
    void *device = nullptr;
    void *label = nullptr;
    uint64_t signaledValue = 0;
    uint64_t eventId = 0;
    uint32_t eventPort = 0;
    uint32_t ownerPid = 0;
    bool ownsMachPort = false;
    std::vector<SharedEventWaiter> waiters {};
};
std::mutex g_sharedEventMutex;
std::unordered_map<void *, SharedEventState> g_sharedEventMap;
std::atomic<uint64_t> g_lastDrainedSharedEventGen {0};
void DrainReadySharedEventWaiters();

std::mutex g_cbSignalEventsMutex;
std::unordered_map<void *, std::vector<std::pair<void *, uint64_t>>> g_cbSignalEventsMap;

void Dealloc(void *self, void *)
{
    HandleEntry entry {FacadeKind::Count, 0};
    {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        auto found = Renderer().handles.find(self);
        if (found != Renderer().handles.end()) {
            entry = found->second;
            if (entry.kind != FacadeKind::CommandBuffer) {
                Renderer().handles.erase(found);
                g_handleCacheGen.fetch_add(1, std::memory_order_release);
            }
        }
    }
    if (entry.kind == FacadeKind::CommandBuffer) {
        // The base destructor executes its registered handlers. They may query
        // this command buffer's status/device, so its Rust ownership and map
        // entry must remain valid until those callbacks and cleanup return.
        Renderer().commandBufferDisposals.fetch_add(1, std::memory_order_relaxed);
        void *base = Renderer().runtime.class_getSuperclass(
            Renderer().facadeClasses[static_cast<size_t>(FacadeKind::CommandBuffer)]);
        void *dealloc = base ? Renderer().runtime.class_getMethodImplementation(base, Selector("dealloc")) : nullptr;
        if (dealloc) {
            using Dispose = void (*)(void *, void *);
            CodePointer<Dispose>(reinterpret_cast<uint64_t>(dealloc))(self, Selector("dealloc"));
        } else {
            Renderer().runtime.object_dispose(self);
        }
        // self may now be freed. Only use its pointer value as an external key.
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        auto found = Renderer().handles.find(self);
        if (found != Renderer().handles.end() && found->second.handle == entry.handle) {
            Renderer().handles.erase(found);
            g_handleCacheGen.fetch_add(1, std::memory_order_release);
        }
    }
    ReleaseRustHandle(entry.kind, entry.handle);
#ifdef HM_CA_SNAPSHOT_CANDIDATE
    if (entry.snapshotTarget) hm_metal_objc_texture_release(entry.snapshotTarget);
#endif
    if (entry.label) CallVoid(entry.label, "release");
    if (entry.parent) CallVoid(entry.parent, "release");
    if (entry.iosurface) CallVoid(entry.iosurface, "release");
    if (entry.parentBuffer) CallVoid(entry.parentBuffer, "release");
    if (entry.parentTexture) CallVoid(entry.parentTexture, "release");
    for (void *drawable : entry.presentDrawables) {
        if (drawable) CallVoid(drawable, "release");
    }
    if (entry.kind == FacadeKind::Buffer) {
        BufferNoCopyDeallocator deallocInfo {};
        {
            std::lock_guard<std::mutex> lock(g_bufferDeallocatorMutex);
            auto it = g_bufferDeallocatorMap.find(self);
            if (it != g_bufferDeallocatorMap.end()) {
                deallocInfo = it->second;
                g_bufferDeallocatorMap.erase(it);
            }
        }
        if (deallocInfo.block) {
            struct GuestDeallocatorBlock {
                void *isa;
                int32_t flags;
                int32_t reserved;
                void *invoke;
                void *descriptor;
            };
            auto *lit = static_cast<GuestDeallocatorBlock *>(deallocInfo.block);
            auto fn = CodePointer<void (*)(void *, void *, uint64_t)>(
                reinterpret_cast<uint64_t>(lit->invoke));
            if (fn) fn(deallocInfo.block, deallocInfo.bytes, deallocInfo.length);
            if (Renderer().runtime.block_release) {
                Renderer().runtime.block_release(deallocInfo.block);
            }
        }
    }
    if (entry.kind == FacadeKind::Queue) {
        void *subQ = nullptr;
        void *compQ = nullptr;
        {
            std::lock_guard<std::mutex> lock(g_queueDispatchMutex);
            auto it = g_queueDispatchMap.find(self);
            if (it != g_queueDispatchMap.end()) {
                subQ = it->second.submissionQueue;
                compQ = it->second.completionQueue;
                g_queueDispatchMap.erase(it);
            }
        }
        if (subQ) CallVoid(subQ, "release");
        if (compQ) CallVoid(compQ, "release");
    }
    if (entry.kind == FacadeKind::CommandBuffer) {
        std::vector<std::pair<void *, uint64_t>> orphaned;
        {
            std::lock_guard<std::mutex> lock(g_cbSignalEventsMutex);
            auto it = g_cbSignalEventsMap.find(self);
            if (it != g_cbSignalEventsMap.end()) {
                orphaned.swap(it->second);
                g_cbSignalEventsMap.erase(it);
            }
        }
        for (const auto &ev : orphaned) {
            if (ev.first) CallVoid(ev.first, "release");
        }
    }
}

struct MethodSpec { const char *name; void *implementation; const char *types; };

bool AddMethods(void *cls, const MethodSpec *specs, size_t count)
{
    for (size_t i = 0; i < count; ++i) {
        const char *name = specs[i].name;
        if (!std::strcmp(name, "allocatedSize") || !std::strcmp(name, "currentAllocatedSize") ||
                !std::strcmp(name, "addCompletedHandler:") || !std::strcmp(name, "addScheduledHandler:")) {
            void *base = Renderer().runtime.class_getSuperclass(cls);
            if (!base || !Renderer().runtime.class_getInstanceMethod(base, Selector(name))) {
                Log("INFO", std::string("diagnostic leaves absent inherited selector unchanged: ") + name);
                continue;
            }
        }
        if (!Renderer().runtime.class_addMethod(cls, Selector(specs[i].name), specs[i].implementation, specs[i].types)) {
            Log("ERROR", std::string("class_addMethod failed for ") + specs[i].name);
            return false;
        }
    }
    return true;
}

bool AddProtocol(void *cls, const char *name)
{
    void *protocol = Renderer().runtime.objc_getProtocol(name);
    if (!protocol) {
        Log("INFO", std::string("optional protocol absent: ") + name);
        return true;
    }
    if (Renderer().runtime.class_conformsToProtocol(cls, protocol)) return true;
    if (Renderer().runtime.class_addProtocol(cls, protocol)) return true;
    return Renderer().runtime.class_conformsToProtocol(cls, protocol);
}

void *MakeFacade(FacadeKind kind, uint64_t handle, void *parent = nullptr);

void *DeviceNewTexture(void *self, void *, void *descriptor);
void *DeviceNewTextureIOSurface(void *self, void *, void *descriptor, void *ioSurface, uint64_t plane);
void *DeviceNewTextureIOSurfaceSlice(void *self, void *, void *descriptor, void *ioSurface, uint64_t plane, uint64_t slice);
void *DeviceNewTextureIOSurfaceOptions(void *self, void *, void *descriptor, void *ioSurface, uint64_t plane, uint64_t options);
void *DeviceNewTextureIOSurfaceSliceOptions(void *self, void *, void *descriptor, void *ioSurface, uint64_t plane, uint64_t slice, uint64_t options);
void *DeviceNewQueue(void *self, void *);
void *DeviceNewQueueMaxCount(void *self, void *, uint64_t maxCommandBufferCount);
void *DeviceNewQueueDescriptor(void *self, void *, void *);
void *DeviceName(void *self, void *);
uint64_t DeviceRegistryID(void *self, void *);
// iOS 27.x A15 (AGXMetalG14) featureProfile = 9 (see iDroid reims-vgpu patch 0007).
// Returning 1 (A7/Apple1) causes QuartzCore/MetalPerformanceShaders to reject the
// Metal device or fall back to CPU software compositing.
uint64_t DeviceFeatureProfile(void *, void *) { return 9; }
uint64_t DeviceMaxBufferLength(void *self, void *);
uint64_t DevicePrivateCount(void *self, void *selector);
uint64_t DeviceMaxColorAttachments(void *self, void *);
void CommandBufferCommit(void *self, void *);
bool CommandBufferCommitAndWaitUntilSubmitted(void *self, void *);
void CommandBufferEncodeSignalEvent(void *self, void *, void *event, uint64_t value);
void CommandBufferEncodeWaitForEvent(void *self, void *, void *event, uint64_t value);
void *DeviceNewSharedEvent(void *self, void *);
void *DeviceNewSharedEventWithOptions(void *self, void *, uint64_t options);
void *DeviceNewSharedEventWithHandle(void *self, void *, void *handle);
void *DeviceNewSharedEventWithMachPort(void *self, void *, uint32_t port);
void *SharedEventDevice(void *self, void *);
void *SharedEventLabel(void *self, void *);
void SharedEventSetLabel(void *self, void *, void *label);
uint64_t SharedEventSignaledValue(void *self, void *);
void SharedEventSetSignaledValue(void *self, void *, uint64_t value);
bool SharedEventWaitUntilSignaledValue(void *self, void *, uint64_t value, uint64_t timeoutMs);
void SharedEventNotifyListener(void *self, void *, void *listener, uint64_t value, void *block);
void *SharedEventNewHandle(void *self, void *);
uint32_t SharedEventPort(void *self, void *);
bool SharedEventSupportsRollback(void *, void *) { return false; }
void SharedEventDealloc(void *self, void *);
void *DeviceNewTextureBytesNoCopy(void *self, void *, void *bytes, uint64_t length, void *descriptor, void *deallocator);
void *DeviceNewBufferIOSurface(void *self, void *, void *ioSurface);
uint64_t DeviceMinConstantBufferAlignmentBytes(void *, void *) { return 256; }
uint64_t DeviceMinLinearTextureAlignmentForFormat(void *, void *, uint64_t) { return 64; }
uint64_t DeviceReturn64(void *, void *) { return 64; }
uint64_t DeviceReturnPageSize(void *, void *) { return 16384; }
uint64_t DeviceReturn16384(void *, void *) { return 16384; }
uint64_t DeviceReturn2048(void *, void *) { return 2048; }
uint64_t DeviceReturn31(void *, void *) { return 31; }
uint64_t DeviceReturn32(void *, void *) { return 32; }
uint64_t DeviceReturn124(void *, void *) { return 124; }
uint64_t DeviceReturn256(void *, void *) { return 256; }
uint64_t DeviceRecommendedMaxWorkingSetSize(void *, void *) { return 2ULL << 30; }
uint64_t DeviceReturn65536(void *, void *) { return 65536; }
uint64_t DeviceReturn2(void *, void *) { return 2; }
uint64_t DeviceReturn1(void *, void *) { return 1; }
bool DeviceReturnTrue(void *, void *) { return true; }
bool DeviceReturnFalse(void *, void *) { return false; }
void *DeviceNewTextureLayout(void *, void *, void *, bool) { return nullptr; }
bool DeviceSupportsVertexAmplification(void *, void *, uint64_t) { return false; }
bool DeviceSupportsTextureSampleCount(void *, void *, uint64_t sampleCount) { return sampleCount == 1; }
bool DeviceSupportsFamily(void *self, void *, int64_t family)
{
    bool ok = false;
    if (family >= 1001 && family <= 1008) {
        // Apple GPU families 1..8 (A7..A15): required by iOS 27 QuartzCore
        // (CA::OGL::MetalContext queries Apple7=1007) and MetalPerformanceShaders.
        ok = true;
    } else if ((family >= 1009 && family <= 1999) ||
               (family >= 2001 && family <= 2999) ||
               (family >= 4001 && family <= 4999)) {
        // Apple9+, Mac, and Mac Catalyst families are not exposed on A15 iOS.
        ok = false;
    } else if (family == 3001) {
        ok = true;
    } else {
        ok = hm_metal_objc_device_supports_family(Handle(self), family);
    }
#if HM_CA_HAS_HILOG
    static std::atomic<unsigned> logs {0};
    if (logs.fetch_add(1, std::memory_order_relaxed) < 16) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMetalLayer",
            "MTLDevice supportsFamily:%{public}lld -> %{public}d", (long long)family, int(ok));
    }
#endif
    return ok;
}
bool DeviceSupportsFeatureSet(void *, void *, uint64_t featureSet)
{
    // A15 iOS supports all iOS feature sets (0..=16) and no macOS/tvOS sets (>= 10000).
    const bool ok = featureSet <= 16;
#if HM_CA_HAS_HILOG
    static std::atomic<unsigned> logs {0};
    if (logs.fetch_add(1, std::memory_order_relaxed) < 16) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMetalLayer",
            "MTLDevice supportsFeatureSet:%{public}llu -> %{public}d", (unsigned long long)featureSet, int(ok));
    }
#endif
    return ok;
}
void *DeviceNewDepthStencil(void *self, void *, void *descriptor);
void *DeviceNewLibraryURL(void *self, void *, void *url, void **error);
void *DeviceNewLibraryURLOptions(void *self, void *, void *url, void *options, void **error);
void *DeviceNewLibraryData(void *self, void *, void *data, void **error);
void *DeviceNewLibrarySource(void *self, void *, void *source, void *options, void **error);
void DeviceNewLibrarySourceAsync(void *self, void *, void *source, void *options, void *completionHandler);
void *DeviceNewDefaultLibrary(void *self, void *);
void *DeviceNewDefaultLibraryWithBundle(void *self, void *, void *bundle, void **error);
void *MakeMetalNSError(const char *domain, int64_t code);
void *DeviceNewRenderPipeline(void *self, void *, void *descriptor, void **error);
void DeviceNewRenderPipelineAsync(void *self, void *, void *descriptor, void *completionHandler);
void *DeviceNewRenderPipelineOptionsReflection(void *self, void *, void *descriptor,
    uint64_t options, void **reflection, void **error);
void DeviceNewRenderPipelineOptionsAsync(void *self, void *, void *descriptor,
    uint64_t options, void *completionHandler);
void *DeviceNewComputePipelineFunction(void *self, void *, void *function, void **error);
void DeviceNewComputePipelineFunctionAsync(void *self, void *, void *function, void *completionHandler);
void *DeviceNewComputePipelineFunctionOptionsReflection(void *self, void *, void *function,
    uint64_t options, void **reflection, void **error);
void DeviceNewComputePipelineFunctionOptionsAsync(void *self, void *, void *function,
    uint64_t options, void *completionHandler);
void *DeviceNewComputePipelineDescriptor(void *self, void *, void *descriptor, void **error);
void *DeviceNewComputePipelineDescriptorOptionsReflection(void *self, void *, void *descriptor,
    uint64_t options, void **reflection, void **error);
void DeviceNewComputePipelineOptionsAsync(void *self, void *, void *descriptor,
    uint64_t options, void *completionHandler);
void *ComputePipelineLabel(void *, void *);
uint64_t ComputePipelineMaxTotalThreads(void *self, void *);
uint64_t ComputePipelineThreadExecutionWidth(void *self, void *);
uint64_t ComputePipelineStaticThreadgroupMemory(void *self, void *);
void *DeviceNewSampler(void *self, void *, void *descriptor);
void *SamplerDevice(void *, void *);
void *SamplerLabel(void *, void *);
void *LibraryNewFunction(void *self, void *, void *name);
void *LibraryNewFunctionConstants(void *self, void *, void *name, void *constantValues, void **error);
void LibraryNewFunctionConstantsAsync(void *self, void *, void *name, void *constantValues, void *completionHandler);
void *LibraryNewFunctionDescriptorNoArchive(void *self, void *, void *descriptor, void **error);
void *LibraryNewFunctionDescriptor(void *self, void *, void *descriptor, void *archive, void **error);
void LibraryNewFunctionDescriptorAsync(void *self, void *, void *descriptor, void *completionHandler);
void *LibraryNewFunctionConstantsPipelineLib(void *self, void *, void *name, void *constantValues, void *pipelineLib, void **error);
void LibraryNewFunctionConstantsPipelineLibAsync(void *self, void *, void *name, void *constantValues, void *pipelineLib, void *completionHandler);
void LibraryNewFunctionConstantsCacheNamedAsync(void *self, void *, void *name, void *constantValues, void *cache, void *specializedName, void *completionHandler);
void *LibraryNewSpecializedDescriptorInternal(void *self, void *, void *descriptor, void *archive, void *cache, void **error);
uint64_t LibraryType(void *, void *) { return 0; }
void *FunctionName(void *self, void *);
uint64_t FunctionType(void *self, void *);
void *FunctionVertexAttributes(void *self, void *);
void *FunctionNewSpecialized(void *self, void *, void *descriptor, void *archive,
    void *cache, void **error);
void FunctionNewSpecializedAsync(void *self, void *, void *descriptor, void *archive,
    void *cache, bool sync, void *completionHandler);
void *PipelineDevice(void *, void *);
void *PipelineLabel(void *, void *);
void *DepthLabel(void *, void *);
void *DepthDevice(void *, void *);
uint64_t DepthCompare(void *, void *);
bool DepthWrite(void *, void *);
bool DepthReadsDepth(void *, void *);
bool DepthReadsStencil(void *, void *);
bool DepthWritesDepth(void *, void *);
bool DepthWritesStencil(void *, void *);
uint64_t DepthUniqueIdentifier(void *, void *);
uint64_t DepthResourceIndex(void *, void *);
uint64_t DepthHash(void *, void *);
struct DepthResourceID;
DepthResourceID DepthGpuResourceID(void *, void *);
void *UnsupportedObject(void *self, void *selector);
void *UnsupportedObjectObject(void *self, void *selector, void *object);
void *UnsupportedObjectObjectError(void *self, void *selector, void *object, void **error);
void *DeviceNewBufferLength(void *self, void *, uint64_t length, uint64_t options);
void *DeviceNewBufferBytes(void *self, void *, const void *bytes,
    uint64_t length, uint64_t options);
void *DeviceNewBufferBytesNoCopy(void *self, void *, void *bytes,
    uint64_t length, uint64_t options, void *deallocator);
void *BufferDevice(void *self, void *);
uint64_t BufferLength(void *self, void *);
void *BufferContents(void *self, void *);
void *BufferNewTexture(void *self, void *, void *descriptor, uint64_t offset, uint64_t bytesPerRow);
void *BufferNewLinearTexture(void *self, void *, void *descriptor, uint64_t offset,
    uint64_t bytesPerRow, uint64_t bytesPerImage);
void BufferSetLabel(void *self, void *, void *label);
void TextureSetLabel(void *self, void *, void *label);
void TextureSetResponsibleProcess(void *, void *, int32_t) {}
uint64_t ReturnZeroUint(void *, void *) { return 0; }
uint64_t TextureSetPurgeable(void *, void *, uint64_t state) { return state == 1 ? 2 : state; }
struct GuestNSRange { uint64_t location; uint64_t length; };
void BufferDidModifyRange(void *, void *, GuestNSRange) {}
void *TextureLabel(void *self, void *);
void *BufferLabel(void *self, void *);
void *TextureDevice(void *self, void *);
uint64_t TextureWidth(void *self, void *);
uint64_t TextureHeight(void *self, void *);
uint64_t TextureDepth(void *self, void *);
uint64_t TextureMipmaps(void *self, void *);
uint64_t TextureArrayLength(void *self, void *);
uint64_t TextureSamples(void *self, void *);
uint64_t TexturePixelFormat(void *self, void *);
uint64_t TextureType(void *self, void *);
uint64_t TextureUsage(void *self, void *);
uint64_t TextureAPI(void *, void *) { return 2; }
void *StandaloneResourceHeap(void *, void *)
{
    // All supported texture/buffer creation paths allocate standalone Vulkan
    // resources. MTLResource.heap is nil for resources not created by MTLHeap.
    Renderer().resourceHeapQueries.fetch_add(1, std::memory_order_relaxed);
    return nullptr;
}
uint64_t TextureStorageMode(void *self, void *);
uint64_t TextureCacheMode(void *self, void *);
uint64_t TextureHazardMode(void *self, void *);
uint64_t TextureResourceOptions(void *self, void *);
bool TextureAllowOptimized(void *self, void *);
bool TextureFramebufferOnly(void *, void *) { return false; }
uint64_t TextureProtectionOptions(void *self, void *);
void *TextureIOSurface(void *self, void *);
uint64_t TextureIOSurfacePlane(void *self, void *);
bool TextureIsShareable(void *self, void *);
void *TextureNewViewPixelFormat(void *self, void *, uint64_t pixelFormat);
void *TextureNewViewRange(void *self, void *, uint64_t pixelFormat, uint64_t textureType, uint64_t lvlLoc, uint64_t lvlLen, uint64_t sliceLoc, uint64_t sliceLen);
void *TextureNewViewSwizzle(void *self, void *, uint64_t pixelFormat, uint64_t textureType, uint64_t lvlLoc, uint64_t lvlLen, uint64_t sliceLoc, uint64_t sliceLen, uint32_t swizzle);
void *TextureParentTexture(void *self, void *);
void *TextureBuffer(void *self, void *);
void *TextureRootResource(void *self, void *);
uint64_t TextureParentRelativeLevel(void *self, void *);
uint64_t TextureParentRelativeSlice(void *self, void *);
uint64_t TextureBufferOffset(void *self, void *);
uint64_t TextureBufferBytesPerRow(void *self, void *);
uint32_t TextureSwizzle(void *self, void *);
void *TextureReturnNil(void *, void *) { return nullptr; }
uint64_t TextureReturnZero(void *, void *) { return 0; }
uint64_t ResourceSizeAudit(void *self, void *selector);
void TextureGetBytes(void *self, void *, void *bytes, uint64_t bytesPerRow,
    MTLRegion region, uint64_t level);
void TextureGetBytesSlice(void *self, void *, void *bytes, uint64_t bytesPerRow,
    uint64_t bytesPerImage, MTLRegion region, uint64_t level, uint64_t slice);
void TextureReplaceRegion(void *self, void *, MTLRegion region, uint64_t level,
    const void *bytes, uint64_t bytesPerRow);
void TextureReplaceRegionSlice(void *self, void *, MTLRegion region, uint64_t level,
    uint64_t slice, const void *bytes, uint64_t bytesPerRow, uint64_t bytesPerImage);
void *QueueDevice(void *self, void *);
void *QueueCommandBuffer(void *self, void *);
void *QueueCommandBufferDescriptor(void *self, void *, void *);
void QueueSetLabel(void *self, void *, void *label);
void *QueueLabel(void *self, void *);
void QueueSetSubmissionQueue(void *self, void *, void *queue);
void *QueueSubmissionQueue(void *self, void *);
void QueueSetCompletionQueue(void *self, void *, void *queue);
void *QueueCompletionQueue(void *self, void *);
uint64_t QueueMaxCommandBufferCount(void *, void *) { return 64; }
uint64_t QueueQosLevel(void *, void *) { return 2; }
void *QueueCommitQueue(void *, void *) { return nullptr; }
void QueueNoopVoid(void *, void *) {}
void QueueNoopBool(void *, void *, bool) {}
bool QueueReturnFalse(void *, void *) { return false; }
bool QueueReturnTrue(void *, void *) { return true; }
uint64_t QueueGetGPUPriority(void *, void *) { return 2; } // MTLGPUPriorityNormal
bool QueueSetGPUPriority(void *, void *, uint64_t) { return true; }
bool QueueSetGPUPriorityOffset(void *, void *, uint64_t, uint16_t) { return true; }
bool QueueSetGPUPriorityBoth(void *, void *, uint64_t, uint64_t) { return true; }
void *CommandBufferDevice(void *self, void *);
void CommandBufferCommit(void *self, void *);
void CommandBufferAddHandler(void *self, void *selector, void *block);
void CommandBufferWait(void *self, void *);
void CommandBufferWaitScheduled(void *self, void *);
uint64_t CommandBufferStatus(void *self, void *);
bool CommandBufferRetainedReferences(void *, void *) { return true; }
void CommandBufferSetProtectionOptions(void *self, void *, uint64_t options);
uint64_t CommandBufferProtectionOptions(void *self, void *);
void CommandBufferSetResponsibleTaskIDs(void *self, void *, const uint32_t *ids, uint32_t count);
void CommandBufferPresentDrawable(void *self, void *, void *drawable);
void CommandBufferPresentDrawableAtTime(void *self, void *, void *drawable, double time);
void CommandBufferPresentDrawableAfterMinDuration(void *self, void *, void *drawable, double duration);
void *CommandBufferRenderEncoder(void *self, void *, void *descriptor);
void *CommandBufferBlitEncoder(void *self, void *);
void *CommandBufferBlitEncoderDescriptor(void *self, void *, void *);
void *CommandBufferComputeEncoder(void *self, void *);
void *CommandBufferComputeEncoderDescriptor(void *self, void *, void *);
void *CommandBufferComputeEncoderDispatchType(void *self, void *, uint64_t dispatchType);
uint64_t DeviceMaxThreadgroupMemoryLength(void *self, void *)
{
    return hm_metal_objc_device_max_threadgroup_memory_length(Handle(self));
}
MTLSize DeviceMaxThreadsPerThreadgroup(void *self, void *)
{
    uint64_t w = 1024, h = 1024, d = 64;
    if (hm_metal_objc_device_max_threads_per_threadgroup(Handle(self), &w, &h, &d) == 0) {
        return {w, h, d};
    }
    return {1024, 1024, 64};
}
void ComputeSetLabel(void *self, void *, void *label);
void *ComputeLabel(void *self, void *);
uint64_t ComputeDispatchType(void *self, void *);
void ComputeSetPipeline(void *self, void *, void *pipeline);
void ComputeSetBuffer(void *self, void *, void *buffer, uint64_t offset, uint64_t index);
void ComputeSetBuffers(void *self, void *, void *const *buffers, const uint64_t *offsets, GuestNSRange range);
void ComputeSetBufferOffset(void *self, void *, uint64_t offset, uint64_t index);
void ComputeSetBytes(void *self, void *, const void *bytes, uint64_t length, uint64_t index);
void ComputeSetTexture(void *self, void *, void *texture, uint64_t index);
void ComputeSetTextures(void *self, void *, void *const *textures, GuestNSRange range);
void ComputeSetSampler(void *self, void *, void *sampler, uint64_t index);
void ComputeSetSamplers(void *self, void *, void *const *samplers, GuestNSRange range);
void ComputeSetSamplerLod(void *self, void *, void *sampler, float lodMin, float lodMax, uint64_t index);
void ComputeSetSamplersLod(void *self, void *, void *const *samplers, const float *lodMins, const float *lodMaxs, GuestNSRange range);
void ComputeSetThreadgroupMemoryLength(void *self, void *, uint64_t length, uint64_t index);
void ComputeDispatchThreadgroups(void *self, void *, MTLSize groups, MTLSize threadsPerGroup);
void ComputeDispatchThreadgroupsIndirect(void *self, void *, void *buffer, uint64_t offset, MTLSize threadsPerGroup);
void ComputeDispatchThreads(void *self, void *, MTLSize threads, MTLSize threadsPerGroup);
void ComputeMemoryBarrierScope(void *self, void *, uint64_t scope);
void ComputeMemoryBarrierResources(void *self, void *, void *const *resources, uint64_t count);
void ComputeUseResourceNoOp(void *, void *, void *, uint64_t) {}
void ComputeUseResourcesNoOp(void *, void *, void *const *, uint64_t, uint64_t) {}
void ComputeUseHeapNoOp(void *, void *, void *) {}
void ComputeUseHeapsNoOp(void *, void *, void *const *, uint64_t) {}
void ComputeEnd(void *self, void *);
void EncoderSetFragmentTextures(void *self, void *, void *const *textures, GuestNSRange range);
void EncoderSetFragmentBuffers(void *self, void *, void *const *buffers, const uint64_t *offsets, GuestNSRange range);
void EncoderSetFragmentSamplers(void *self, void *, void *const *samplers, GuestNSRange range);
void EncoderSetFragmentSamplerLod(void *self, void *, void *sampler, float lodMin, float lodMax, uint64_t index);
void EncoderSetVertexTextures(void *self, void *, void *const *textures, GuestNSRange range);
void EncoderSetVertexBuffers(void *self, void *, void *const *buffers, const uint64_t *offsets, GuestNSRange range);
void EncoderSetVertexSamplers(void *self, void *, void *const *samplers, GuestNSRange range);
void EncoderSetVertexSamplerLod(void *self, void *, void *sampler, float lodMin, float lodMax, uint64_t index);
void EncoderSetColorStoreAction(void *self, void *, uint64_t action, uint64_t index);
void EncoderSetDepthStoreAction(void *self, void *, uint64_t action);
void EncoderSetStencilStoreAction(void *self, void *, uint64_t action);
void EncoderUseResourceStagesNoOp(void *, void *, void *, uint64_t, uint64_t) {}
void EncoderUseResourcesStagesNoOp(void *, void *, void *const *, uint64_t, uint64_t, uint64_t) {}
void BlitFillBuffer(void *self, void *, void *buffer, GuestNSRange range, uint8_t value);
void BlitCopyTextureWhole(void *self, void *, void *srcTex, void *dstTex);
void BlitCopyTextureSlices(void *self, void *, void *srcTex, uint64_t srcSlice, uint64_t srcLevel,
    void *dstTex, uint64_t dstSlice, uint64_t dstLevel, uint64_t sliceCount, uint64_t levelCount);
void EncoderSetLabel(void *self, void *, void *label);
void *EncoderLabel(void *self, void *);
void EncoderSetViewport(void *self, void *, MTLViewport viewport);
void EncoderSetScissor(void *self, void *, MTLScissorRect rect);
void EncoderSetVertexBufferOffset(void *self, void *, uint64_t offset, uint64_t index);
void EncoderSetFragmentBufferOffset(void *self, void *, uint64_t offset, uint64_t index);
void EncoderSetVertexBytes(void *self, void *, const void *bytes, uint64_t length, uint64_t index);
void EncoderSetFragmentBytes(void *self, void *, const void *bytes, uint64_t length, uint64_t index);
void EncoderSetVertexTexture(void *self, void *, void *texture, uint64_t index);
void EncoderSetVertexSampler(void *self, void *, void *sampler, uint64_t index);
void EncoderSetDepthStencilState(void *self, void *, void *state);
void EncoderSetStencilReferenceValue(void *self, void *, uint32_t value);
void EncoderSetStencilFrontBackReference(void *self, void *, uint32_t front, uint32_t back);
void EncoderSetCullMode(void *self, void *, uint64_t mode);
void EncoderSetFrontFacingWinding(void *self, void *, uint64_t winding);
void EncoderSetTriangleFillMode(void *self, void *, uint64_t mode);
void EncoderSetDepthClipMode(void *self, void *, uint64_t mode);
void EncoderSetBlendColor(void *self, void *, float r, float g, float b, float a);
void EncoderNoOpObject(void *, void *, void *) {}
void EncoderNoOpVoid(void *, void *) {}
void EncoderDrawIndexed(void *self, void *, uint64_t primitive, uint64_t count,
    uint64_t indexType, void *indexBuffer, uint64_t indexOffset);
void EncoderDrawIndexedInstances(void *self, void *, uint64_t primitive, uint64_t count,
    uint64_t indexType, void *indexBuffer, uint64_t indexOffset, uint64_t instanceCount);
void EncoderDrawIndexedBaseVertex(void *self, void *, uint64_t primitive, uint64_t count,
    uint64_t indexType, void *indexBuffer, uint64_t indexOffset, uint64_t instanceCount,
    int64_t baseVertex, uint64_t baseInstance);
void EncoderSetPipeline(void *self, void *, void *pipeline);
void EncoderSetVertexBuffer(void *self, void *, void *buffer, uint64_t offset, uint64_t index);
void EncoderSetFragmentBuffer(void *self, void *, void *buffer, uint64_t offset, uint64_t index);
void EncoderSetFragmentTexture(void *self, void *, void *texture, uint64_t index);
void EncoderSetFragmentSampler(void *self, void *, void *sampler, uint64_t index);
void EncoderDraw(void *self, void *, uint64_t primitive, uint64_t start, uint64_t count);
void EncoderDrawInstances(void *self, void *, uint64_t primitive, uint64_t start,
    uint64_t count, uint64_t instances);
void EncoderDrawBaseInstance(void *self, void *, uint64_t primitive, uint64_t start,
    uint64_t count, uint64_t instances, uint64_t baseInstance);
void EncoderEnd(void *self, void *);
void BlitSetLabel(void *self, void *, void *label);
void *BlitLabel(void *self, void *);
void BlitCopyBufferToBuffer(void *self, void *, void *src, uint64_t srcOff, void *dst, uint64_t dstOff, uint64_t size);
void BlitCopyBufferToTexture(void *self, void *, void *src, uint64_t srcOff, uint64_t bpr, uint64_t bpi,
    MTLSize size, void *dst, uint64_t slice, uint64_t level, MTLOrigin origin);
void BlitCopyBufferToTextureOptions(void *self, void *, void *src, uint64_t srcOff, uint64_t bpr, uint64_t bpi,
    MTLSize size, void *dst, uint64_t slice, uint64_t level, MTLOrigin origin, uint64_t options);
void BlitCopyTextureToBuffer(void *self, void *, void *src, uint64_t slice, uint64_t level,
    MTLOrigin origin, MTLSize size, void *dst, uint64_t dstOff, uint64_t bpr, uint64_t bpi);
void BlitCopyTextureToBufferOptions(void *self, void *, void *src, uint64_t slice, uint64_t level,
    MTLOrigin origin, MTLSize size, void *dst, uint64_t dstOff, uint64_t bpr, uint64_t bpi, uint64_t options);
void BlitCopyTextureToTexture(void *self, void *, void *src, uint64_t srcSlice, uint64_t srcLevel,
    MTLOrigin srcOrigin, MTLSize srcSize, void *dst, uint64_t dstSlice, uint64_t dstLevel, MTLOrigin dstOrigin);
void BlitGenerateMipmaps(void *self, void *, void *texture);
void BlitSynchronizeResource(void *, void *, void *) {}
void BlitEnd(void *self, void *);
void EnsureMetalLayerBridge();
void PresentMetalDrawable(void *drawable);

bool EnsureFacades()
{
    auto &mutex = Renderer().facadeMutex;
    auto &ready = Renderer().facadesReady;
    if (ready) return true;
    std::lock_guard<std::mutex> lock(mutex);
    if (ready) return true;
    if (!EnsureRuntime()) return false;

    const MethodSpec deviceMethods[] = {
        {"newTextureWithDescriptor:", reinterpret_cast<void *>(&DeviceNewTexture), "@24@0:8@16"},
        {"newSharedTextureWithDescriptor:", reinterpret_cast<void *>(&DeviceNewTexture), "@24@0:8@16"},
        {"newTextureWithBytesNoCopy:length:descriptor:deallocator:", reinterpret_cast<void *>(&DeviceNewTextureBytesNoCopy), "@48@0:8^v16Q24@32@?40"},
        {"newTextureWithDescriptor:iosurface:plane:", reinterpret_cast<void *>(&DeviceNewTextureIOSurface), "@40@0:8@16^{__IOSurface=}24Q32"},
        {"newTextureWithDescriptor:iosurface:plane:slice:", reinterpret_cast<void *>(&DeviceNewTextureIOSurfaceSlice), "@48@0:8@16^{__IOSurface=}24Q32Q40"},
        {"newTextureWithDescriptor:iosurface:plane:options:", reinterpret_cast<void *>(&DeviceNewTextureIOSurfaceOptions), "@48@0:8@16^{__IOSurface=}24Q32Q40"},
        {"newTextureWithDescriptor:iosurface:plane:slice:options:", reinterpret_cast<void *>(&DeviceNewTextureIOSurfaceSliceOptions), "@56@0:8@16^{__IOSurface=}24Q32Q40Q48"},
        {"newBufferWithIOSurface:", reinterpret_cast<void *>(&DeviceNewBufferIOSurface), "@24@0:8^{__IOSurface=}16"},
        {"newCommandQueue", reinterpret_cast<void *>(&DeviceNewQueue), "@16@0:8"},
        {"newCommandQueueWithMaxCommandBufferCount:", reinterpret_cast<void *>(&DeviceNewQueueMaxCount), "@24@0:8Q16"},
        {"newCommandQueueWithDescriptor:", reinterpret_cast<void *>(&DeviceNewQueueDescriptor), "@24@0:8@16"},
        {"name", reinterpret_cast<void *>(&DeviceName), "@16@0:8"},
        {"registryID", reinterpret_cast<void *>(&DeviceRegistryID), "Q16@0:8"},
        {"currentAllocatedSize", reinterpret_cast<void *>(&ResourceSizeAudit), "Q16@0:8"},
        {"featureProfile", reinterpret_cast<void *>(&DeviceFeatureProfile), "Q16@0:8"},
        {"maxBufferLength", reinterpret_cast<void *>(&DeviceMaxBufferLength), "Q16@0:8"},
        {"maxColorAttachments", reinterpret_cast<void *>(&DeviceMaxColorAttachments), "Q16@0:8"},
        {"gpuCoreCount", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"maxVertexAmplificationCount", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"deviceLinearTextureAlignmentBytes", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"linearTextureAlignmentBytes", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"iosurfaceTextureAlignmentBytes", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"iosurfaceReadOnlyTextureAlignmentBytes", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"maxVertexBuffers", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"maxFragmentBuffers", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"maxComputeBuffers", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"maxTileBuffers", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"maxVertexTextures", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"maxFragmentTextures", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"maxComputeTextures", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"maxTileTextures", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"maxVertexSamplers", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"maxFragmentSamplers", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"maxComputeSamplers", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"maxTileSamplers", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"maxComputeLocalMemorySizes", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"maxComputeThreadgroupMemory", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"maxThreadgroupMemoryLength", reinterpret_cast<void *>(&DeviceMaxThreadgroupMemoryLength), "Q16@0:8"},
        {"maxComputeThreadgroupMemoryAlignmentBytes", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"maxPredicatedNestingDepth", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"maxRasterizationRateLayerCount", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"maxTextureWidth2D", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"maxTextureHeight2D", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"maxTextureLayers", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"maxTotalComputeThreadsPerThreadgroup", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"maxThreadsPerThreadgroup", reinterpret_cast<void *>(&DeviceMaxThreadsPerThreadgroup), "{?=QQQ}16@0:8"},
        {"maxViewportCount", reinterpret_cast<void *>(&DevicePrivateCount), "Q16@0:8"},
        {"supportsVertexAmplificationCount:", reinterpret_cast<void *>(&DeviceSupportsVertexAmplification), "B24@0:8Q16"},
        {"supportsTextureSampleCount:", reinterpret_cast<void *>(&DeviceSupportsTextureSampleCount), "B24@0:8Q16"},
        {"supportsFamily:", reinterpret_cast<void *>(&DeviceSupportsFamily), "B24@0:8q16"},
        {"supportsFeatureSet:", reinterpret_cast<void *>(&DeviceSupportsFeatureSet), "B24@0:8Q16"},
        {"minConstantBufferAlignmentBytes", reinterpret_cast<void *>(&DeviceMinConstantBufferAlignmentBytes), "Q16@0:8"},
        {"minimumLinearTextureAlignmentForPixelFormat:", reinterpret_cast<void *>(&DeviceMinLinearTextureAlignmentForFormat), "Q24@0:8Q16"},
        {"minLinearTextureAlignmentForPixelFormat:", reinterpret_cast<void *>(&DeviceMinLinearTextureAlignmentForFormat), "Q24@0:8Q16"},
        {"minimumTextureBufferAlignmentForPixelFormat:", reinterpret_cast<void *>(&DeviceMinLinearTextureAlignmentForFormat), "Q24@0:8Q16"},
        {"minBufferNoCopyAlignmentBytes", reinterpret_cast<void *>(&DeviceReturnPageSize), "Q16@0:8"},
        {"linearTextureArrayAlignmentBytes", reinterpret_cast<void *>(&DeviceReturn64), "Q16@0:8"},
        {"linearTextureArrayAlignmentSlice", reinterpret_cast<void *>(&DeviceReturn64), "Q16@0:8"},
        {"deviceLinearReadOnlyTextureAlignmentBytes", reinterpret_cast<void *>(&DeviceReturn64), "Q16@0:8"},
        {"maxTextureWidth1D", reinterpret_cast<void *>(&DeviceReturn16384), "Q16@0:8"},
        {"maxTextureWidth3D", reinterpret_cast<void *>(&DeviceReturn2048), "Q16@0:8"},
        {"maxTextureHeight3D", reinterpret_cast<void *>(&DeviceReturn2048), "Q16@0:8"},
        {"maxTextureDepth3D", reinterpret_cast<void *>(&DeviceReturn2048), "Q16@0:8"},
        {"maxTextureDimensionCube", reinterpret_cast<void *>(&DeviceReturn16384), "Q16@0:8"},
        {"maxTextureBufferWidth", reinterpret_cast<void *>(&DeviceReturn16384), "Q16@0:8"},
        {"maxVertexAttributes", reinterpret_cast<void *>(&DeviceReturn31), "Q16@0:8"},
        {"maxInterpolants", reinterpret_cast<void *>(&DeviceReturn32), "Q16@0:8"},
        {"maxInterpolatedComponents", reinterpret_cast<void *>(&DeviceReturn124), "Q16@0:8"},
        {"maxFramebufferStorageBits", reinterpret_cast<void *>(&DeviceReturn256), "Q16@0:8"},
        {"maxFunctionConstantIndices", reinterpret_cast<void *>(&DeviceReturn65536), "Q16@0:8"},
        {"maxConstantBufferArguments", reinterpret_cast<void *>(&DeviceReturn31), "Q16@0:8"},
        {"readWriteTextureSupport", reinterpret_cast<void *>(&DeviceReturn2), "Q16@0:8"},
        {"argumentBuffersSupport", reinterpret_cast<void *>(&DeviceReturn1), "Q16@0:8"},
        {"hasUnifiedMemory", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsSharedStorageTextures", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsBufferWithIOSurface", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsSharedTextureHandles", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsRenderToLinearTextures", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsLinearTextureFromSharedBuffer", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsNonPrivateDepthStencilTextures", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsSRGBwrites", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsTextureSwizzle", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsBGR10A2", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsRGBA10A2Gamma", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supports32BitFloatFiltering", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsRenderTextureWrites", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsRelaxedTextureViewRequirements", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsSeparateDepthStencil", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsRenderTargetTextureRotation", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsFragmentOnlyEncoders", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsLargeFramebufferConfigs", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsASTCTextureCompression", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsFastMathInfNaNPropagation", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsInvariantVertexPosition", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsComputeMemoryBarrier", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsRenderMemoryBarrier", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsPartialRenderMemoryBarrier", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsDepthClipMode", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsBaseVertexInstanceDrawing", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsSamplerCompareFunction", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsArrayOfTextures", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsArrayOfSamplers", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsFragmentBufferWrites", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsRenderPassWithoutRenderTarget", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsTextureOutOfBoundsReads", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsQuadGroup", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsQuadShufflesAndBroadcast", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsNonUniformThreadgroupSize", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsMipLevelsSmallerThanBlockSize", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsConcurrentComputeDispatch", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsReadWriteBufferArguments", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsReadWriteTextureArguments", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsExtendedYUVFormats", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsLimitedYUVFormats", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsPublicXR10Formats", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsExtendedXR10Formats", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsDynamicAttributeStride", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsLinearTexture2DArray", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsMemorylessRenderTargets", reinterpret_cast<void *>(&DeviceReturnFalse), "B16@0:8"},
        {"supportsNativeHardwareFP16", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsTileShaders", reinterpret_cast<void *>(&DeviceReturnFalse), "B16@0:8"},
        {"supportsRasterOrderGroups", reinterpret_cast<void *>(&DeviceReturnFalse), "B16@0:8"},
        {"supportsSIMDGroup", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsSIMDShuffleAndFill", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsSIMDReduction", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsCorrectTextureUsageBits", reinterpret_cast<void *>(&DeviceReturnTrue), "B16@0:8"},
        {"supportsYCBCRFormats12", reinterpret_cast<void *>(&DeviceReturnFalse), "B16@0:8"},
        {"supportsYCBCRPackedFormats12", reinterpret_cast<void *>(&DeviceReturnFalse), "B16@0:8"},
        {"newTextureLayoutWithDescriptor:isHeapOrBufferBacked:", reinterpret_cast<void *>(&DeviceNewTextureLayout), "@28@0:8@16B24"},
        {"newSharedEvent", reinterpret_cast<void *>(&DeviceNewSharedEvent), "@16@0:8"},
        {"newSharedEventWithOptions:", reinterpret_cast<void *>(&DeviceNewSharedEventWithOptions), "@24@0:8Q16"},
        {"newSharedEventWithHandle:", reinterpret_cast<void *>(&DeviceNewSharedEventWithHandle), "@24@0:8@16"},
        {"newSharedEventWithMachPort:", reinterpret_cast<void *>(&DeviceNewSharedEventWithMachPort), "@20@0:8I16"},
        {"newEvent", reinterpret_cast<void *>(&DeviceNewSharedEvent), "@16@0:8"},
        {"newLibraryWithURL:error:", reinterpret_cast<void *>(&DeviceNewLibraryURL), "@32@0:8@16^@24"},
        {"newLibraryWithURL:options:error:", reinterpret_cast<void *>(&DeviceNewLibraryURLOptions), "@40@0:8@16@24^@32"},
        {"newLibraryWithFile:error:", reinterpret_cast<void *>(&DeviceNewLibraryURL), "@32@0:8@16^@24"},
        {"newLibraryWithFile:options:error:", reinterpret_cast<void *>(&DeviceNewLibraryURLOptions), "@40@0:8@16@24^@32"},
        {"newLibraryWithData:error:", reinterpret_cast<void *>(&DeviceNewLibraryData), "@32@0:8@16^@24"},
        {"newLibraryWithSource:options:error:", reinterpret_cast<void *>(&DeviceNewLibrarySource), "@40@0:8@16@24^@32"},
        {"newLibraryWithSource:options:completionHandler:",
            reinterpret_cast<void *>(&DeviceNewLibrarySourceAsync), "v40@0:8@16@24@?32"},
        {"newDefaultLibrary", reinterpret_cast<void *>(&DeviceNewDefaultLibrary), "@16@0:8"},
        {"newDefaultLibraryWithBundle:error:", reinterpret_cast<void *>(&DeviceNewDefaultLibraryWithBundle), "@32@0:8@16^@24"},
        {"newBufferWithLength:options:", reinterpret_cast<void *>(&DeviceNewBufferLength), "@32@0:8Q16Q24"},
        {"newBufferWithBytes:length:options:", reinterpret_cast<void *>(&DeviceNewBufferBytes), "@40@0:8r^v16Q24Q32"},
        {"newBufferWithBytesNoCopy:length:options:deallocator:",
            reinterpret_cast<void *>(&DeviceNewBufferBytesNoCopy), "@48@0:8^v16Q24Q32@?40"},
        {"newRenderPipelineStateWithDescriptor:error:", reinterpret_cast<void *>(&DeviceNewRenderPipeline), "@32@0:8@16^@24"},
        {"newRenderPipelineStateWithDescriptor:completionHandler:",
            reinterpret_cast<void *>(&DeviceNewRenderPipelineAsync), "v32@0:8@16@?24"},
        {"newRenderPipelineStateWithDescriptor:options:reflection:error:",
            reinterpret_cast<void *>(&DeviceNewRenderPipelineOptionsReflection), "@48@0:8@16Q24^@32^@40"},
        {"newRenderPipelineStateWithDescriptor:options:completionHandler:",
            reinterpret_cast<void *>(&DeviceNewRenderPipelineOptionsAsync), "v40@0:8@16Q24@?32"},
        {"newComputePipelineStateWithFunction:error:",
            reinterpret_cast<void *>(&DeviceNewComputePipelineFunction), "@32@0:8@16^@24"},
        {"newComputePipelineStateWithFunction:completionHandler:",
            reinterpret_cast<void *>(&DeviceNewComputePipelineFunctionAsync), "v32@0:8@16@?24"},
        {"newComputePipelineStateWithFunction:options:reflection:error:",
            reinterpret_cast<void *>(&DeviceNewComputePipelineFunctionOptionsReflection), "@48@0:8@16Q24^@32^@40"},
        {"newComputePipelineStateWithFunction:options:completionHandler:",
            reinterpret_cast<void *>(&DeviceNewComputePipelineFunctionOptionsAsync), "v40@0:8@16Q24@?32"},
        {"newComputePipelineStateWithDescriptor:error:",
            reinterpret_cast<void *>(&DeviceNewComputePipelineDescriptor), "@32@0:8@16^@24"},
        {"newComputePipelineStateWithDescriptor:options:reflection:error:",
            reinterpret_cast<void *>(&DeviceNewComputePipelineDescriptorOptionsReflection), "@48@0:8@16Q24^@32^@40"},
        {"newComputePipelineStateWithDescriptor:options:completionHandler:",
            reinterpret_cast<void *>(&DeviceNewComputePipelineOptionsAsync), "v40@0:8@16Q24@?32"},
        {"newSamplerStateWithDescriptor:", reinterpret_cast<void *>(&DeviceNewSampler), "@24@0:8@16"},
        {"newDepthStencilStateWithDescriptor:", reinterpret_cast<void *>(&DeviceNewDepthStencil), "@24@0:8@16"},
        {"recommendedMaxWorkingSetSize", reinterpret_cast<void *>(&DeviceRecommendedMaxWorkingSetSize), "Q16@0:8"},
        {"isLowPower", reinterpret_cast<void *>(&DeviceReturnFalse), "B16@0:8"},
        {"isHeadless", reinterpret_cast<void *>(&DeviceReturnFalse), "B16@0:8"},
        {"isRemovable", reinterpret_cast<void *>(&DeviceReturnFalse), "B16@0:8"},
        {"supportsDynamicLibraries", reinterpret_cast<void *>(&DeviceReturnFalse), "B16@0:8"},
        {"supportsFunctionPointers", reinterpret_cast<void *>(&DeviceReturnFalse), "B16@0:8"},
    };
    const MethodSpec textureMethods[] = {
        {"heap", reinterpret_cast<void *>(&StandaloneResourceHeap), "@16@0:8"},
        {"device", reinterpret_cast<void *>(&TextureDevice), "@16@0:8"},
        {"width", reinterpret_cast<void *>(&TextureWidth), "Q16@0:8"},
        {"allocatedSize", reinterpret_cast<void *>(&ResourceSizeAudit), "Q16@0:8"},
        {"height", reinterpret_cast<void *>(&TextureHeight), "Q16@0:8"},
        {"depth", reinterpret_cast<void *>(&TextureDepth), "Q16@0:8"},
        {"mipmapLevelCount", reinterpret_cast<void *>(&TextureMipmaps), "Q16@0:8"},
        {"arrayLength", reinterpret_cast<void *>(&TextureArrayLength), "Q16@0:8"},
        {"sampleCount", reinterpret_cast<void *>(&TextureSamples), "Q16@0:8"},
        {"pixelFormat", reinterpret_cast<void *>(&TexturePixelFormat), "Q16@0:8"},
        {"setLabel:", reinterpret_cast<void *>(&TextureSetLabel), "v24@0:8@16"},
        {"setResponsibleProcess:", reinterpret_cast<void *>(&TextureSetResponsibleProcess), "v20@0:8i16"},
        {"label", reinterpret_cast<void *>(&TextureLabel), "@16@0:8"},
        {"textureType", reinterpret_cast<void *>(&TextureType), "Q16@0:8"},
        {"usage", reinterpret_cast<void *>(&TextureUsage), "Q16@0:8"},
        {"API", reinterpret_cast<void *>(&TextureAPI), "Q16@0:8"},
        {"storageMode", reinterpret_cast<void *>(&TextureStorageMode), "Q16@0:8"},
        {"cpuCacheMode", reinterpret_cast<void *>(&TextureCacheMode), "Q16@0:8"},
        {"hazardTrackingMode", reinterpret_cast<void *>(&TextureHazardMode), "Q16@0:8"},
        {"resourceOptions", reinterpret_cast<void *>(&TextureResourceOptions), "Q16@0:8"},
        {"allowGPUOptimizedContents", reinterpret_cast<void *>(&TextureAllowOptimized), "B16@0:8"},
        {"isFramebufferOnly", reinterpret_cast<void *>(&TextureFramebufferOnly), "B16@0:8"},
        {"protectionOptions", reinterpret_cast<void *>(&TextureProtectionOptions), "Q16@0:8"},
        {"iosurface", reinterpret_cast<void *>(&TextureIOSurface), "^{__IOSurface=}16@0:8"},
        {"iosurfacePlane", reinterpret_cast<void *>(&TextureIOSurfacePlane), "Q16@0:8"},
        {"isShareable", reinterpret_cast<void *>(&TextureIsShareable), "B16@0:8"},
        {"parentTexture", reinterpret_cast<void *>(&TextureParentTexture), "@16@0:8"},
        {"buffer", reinterpret_cast<void *>(&TextureBuffer), "@16@0:8"},
        {"rootResource", reinterpret_cast<void *>(&TextureRootResource), "@16@0:8"},
        {"parentRelativeLevel", reinterpret_cast<void *>(&TextureParentRelativeLevel), "Q16@0:8"},
        {"parentRelativeSlice", reinterpret_cast<void *>(&TextureParentRelativeSlice), "Q16@0:8"},
        {"bufferOffset", reinterpret_cast<void *>(&TextureBufferOffset), "Q16@0:8"},
        {"bufferBytesPerRow", reinterpret_cast<void *>(&TextureBufferBytesPerRow), "Q16@0:8"},
        {"swizzle", reinterpret_cast<void *>(&TextureSwizzle), "{?=CCCC}16@0:8"},
        {"newTextureViewWithPixelFormat:", reinterpret_cast<void *>(&TextureNewViewPixelFormat), "@24@0:8Q16"},
        {"newTextureViewWithPixelFormat:textureType:levels:slices:", reinterpret_cast<void *>(&TextureNewViewRange), "@64@0:8Q16Q24{_NSRange=QQ}32{_NSRange=QQ}48"},
        {"newTextureViewWithPixelFormat:textureType:levels:slices:swizzle:", reinterpret_cast<void *>(&TextureNewViewSwizzle), "@68@0:8Q16Q24{_NSRange=QQ}32{_NSRange=QQ}48{?=CCCC}64"},
        {"getBytes:bytesPerRow:fromRegion:mipmapLevel:", reinterpret_cast<void *>(&TextureGetBytes),
            "v88@0:8^v16Q24{?={?=QQQ}{?=QQQ}}32Q80"},
        {"getBytes:bytesPerRow:bytesPerImage:fromRegion:mipmapLevel:slice:",
            reinterpret_cast<void *>(&TextureGetBytesSlice),
            "v104@0:8^v16Q24Q32{?={?=QQQ}{?=QQQ}}40Q88Q96"},
        {"replaceRegion:mipmapLevel:withBytes:bytesPerRow:",
            reinterpret_cast<void *>(&TextureReplaceRegion),
            "v88@0:8{?={?=QQQ}{?=QQQ}}16Q64^v72Q80"},
        {"replaceRegion:mipmapLevel:slice:withBytes:bytesPerRow:bytesPerImage:",
            reinterpret_cast<void *>(&TextureReplaceRegionSlice),
            "v104@0:8{?={?=QQQ}{?=QQQ}}16Q64Q72^v80Q88Q96"},
    };
    const MethodSpec queueMethods[] = {
        {"device", reinterpret_cast<void *>(&QueueDevice), "@16@0:8"},
        {"setLabel:", reinterpret_cast<void *>(&QueueSetLabel), "v24@0:8@16"},
        {"label", reinterpret_cast<void *>(&QueueLabel), "@16@0:8"},
        {"commandBuffer", reinterpret_cast<void *>(&QueueCommandBuffer), "@16@0:8"},
        {"commandBufferWithUnretainedReferences", reinterpret_cast<void *>(&QueueCommandBuffer), "@16@0:8"},
        {"commandBufferWithDescriptor:", reinterpret_cast<void *>(&QueueCommandBufferDescriptor), "@24@0:8@16"},
        {"setSubmissionQueue:", reinterpret_cast<void *>(&QueueSetSubmissionQueue), "v24@0:8@16"},
        {"submissionQueue", reinterpret_cast<void *>(&QueueSubmissionQueue), "@16@0:8"},
        {"setCompletionQueue:", reinterpret_cast<void *>(&QueueSetCompletionQueue), "v24@0:8@16"},
        {"completionQueue", reinterpret_cast<void *>(&QueueCompletionQueue), "@16@0:8"},
        {"commitQueue", reinterpret_cast<void *>(&QueueCommitQueue), "@16@0:8"},
        {"maxCommandBufferCount", reinterpret_cast<void *>(&QueueMaxCommandBufferCount), "Q16@0:8"},
        {"qosLevel", reinterpret_cast<void *>(&QueueQosLevel), "Q16@0:8"},
        {"finish", reinterpret_cast<void *>(&QueueNoopVoid), "v16@0:8"},
        {"insertDebugCaptureBoundary", reinterpret_cast<void *>(&QueueNoopVoid), "v16@0:8"},
        {"isStatEnabled", reinterpret_cast<void *>(&QueueReturnFalse), "B16@0:8"},
        {"setStatEnabled:", reinterpret_cast<void *>(&QueueNoopBool), "v20@0:8B16"},
        {"skipRender", reinterpret_cast<void *>(&QueueReturnFalse), "B16@0:8"},
        {"setSkipRender:", reinterpret_cast<void *>(&QueueNoopBool), "v20@0:8B16"},
        {"executionEnabled", reinterpret_cast<void *>(&QueueReturnTrue), "B16@0:8"},
        {"setExecutionEnabled:", reinterpret_cast<void *>(&QueueNoopBool), "v20@0:8B16"},
        {"isProfilingEnabled", reinterpret_cast<void *>(&QueueReturnFalse), "B16@0:8"},
        {"setProfilingEnabled:", reinterpret_cast<void *>(&QueueNoopBool), "v20@0:8B16"},
        {"getGPUPriority", reinterpret_cast<void *>(&QueueGetGPUPriority), "Q16@0:8"},
        {"getBackgroundGPUPriority", reinterpret_cast<void *>(&QueueGetGPUPriority), "Q16@0:8"},
        {"setGPUPriority:", reinterpret_cast<void *>(&QueueSetGPUPriority), "B24@0:8Q16"},
        {"setGPUPriority:offset:", reinterpret_cast<void *>(&QueueSetGPUPriorityOffset), "B26@0:8Q16S24"},
        {"setBackgroundGPUPriority:", reinterpret_cast<void *>(&QueueSetGPUPriority), "B24@0:8Q16"},
        {"setBackgroundGPUPriority:offset:", reinterpret_cast<void *>(&QueueSetGPUPriorityOffset), "B26@0:8Q16S24"},
        {"_setGPUPriority:backgroundPriority:", reinterpret_cast<void *>(&QueueSetGPUPriorityBoth), "B32@0:8Q16Q24"},
    };
    const MethodSpec bufferMethods[] = {
        {"device", reinterpret_cast<void *>(&CommandBufferDevice), "@16@0:8"},
        {"commit", reinterpret_cast<void *>(&CommandBufferCommit), "v16@0:8"},
        {"commitAndWaitUntilSubmitted", reinterpret_cast<void *>(&CommandBufferCommitAndWaitUntilSubmitted), "B16@0:8"},
        {"encodeSignalEvent:value:", reinterpret_cast<void *>(&CommandBufferEncodeSignalEvent), "v32@0:8@16Q24"},
        {"encodeWaitForEvent:value:", reinterpret_cast<void *>(&CommandBufferEncodeWaitForEvent), "v32@0:8@16Q24"},
        {"addCompletedHandler:", reinterpret_cast<void *>(&CommandBufferAddHandler), "v24@0:8@?16"},
        {"addScheduledHandler:", reinterpret_cast<void *>(&CommandBufferAddHandler), "v24@0:8@?16"},
        {"waitUntilCompleted", reinterpret_cast<void *>(&CommandBufferWait), "v16@0:8"},
        {"waitUntilComplete", reinterpret_cast<void *>(&CommandBufferWait), "v16@0:8"},
        {"waitUntilScheduled", reinterpret_cast<void *>(&CommandBufferWaitScheduled), "v16@0:8"},
        {"status", reinterpret_cast<void *>(&CommandBufferStatus), "Q16@0:8"},
        {"retainedReferences", reinterpret_cast<void *>(&CommandBufferRetainedReferences), "B16@0:8"},
        {"setResponsibleTaskIDs:count:", reinterpret_cast<void *>(&CommandBufferSetResponsibleTaskIDs), "v28@0:8r^I16I24"},
        {"setProtectionOptions:", reinterpret_cast<void *>(&CommandBufferSetProtectionOptions), "v24@0:8Q16"},
        {"protectionOptions", reinterpret_cast<void *>(&CommandBufferProtectionOptions), "Q16@0:8"},
        {"renderCommandEncoderWithDescriptor:", reinterpret_cast<void *>(&CommandBufferRenderEncoder), "@24@0:8@16"},
        {"presentDrawable:", reinterpret_cast<void *>(&CommandBufferPresentDrawable), "v24@0:8@16"},
        {"presentDrawable:atTime:", reinterpret_cast<void *>(&CommandBufferPresentDrawableAtTime), "v32@0:8@16d24"},
        {"presentDrawable:afterMinimumDuration:", reinterpret_cast<void *>(&CommandBufferPresentDrawableAfterMinDuration), "v32@0:8@16d24"},
        {"blitCommandEncoder", reinterpret_cast<void *>(&CommandBufferBlitEncoder), "@16@0:8"},
        {"computeCommandEncoder", reinterpret_cast<void *>(&CommandBufferComputeEncoder), "@16@0:8"},
        {"computeCommandEncoderWithDescriptor:", reinterpret_cast<void *>(&CommandBufferComputeEncoderDescriptor), "@24@0:8@16"},
        {"computeCommandEncoderWithDispatchType:", reinterpret_cast<void *>(&CommandBufferComputeEncoderDispatchType), "@24@0:8Q16"},
        {"blitCommandEncoderWithDescriptor:", reinterpret_cast<void *>(&CommandBufferBlitEncoderDescriptor), "@24@0:8@16"},
    };
    const MethodSpec libraryMethods[] = {
        {"device", reinterpret_cast<void *>(&PipelineDevice), "@16@0:8"},
        {"type", reinterpret_cast<void *>(&LibraryType), "q16@0:8"},
        {"newFunctionWithName:", reinterpret_cast<void *>(&LibraryNewFunction), "@24@0:8@16"},
        {"newFunctionWithNameInternal:", reinterpret_cast<void *>(&LibraryNewFunction), "@24@0:8@16"},
        {"newFunctionWithName:constantValues:error:",
            reinterpret_cast<void *>(&LibraryNewFunctionConstants), "@40@0:8@16@24^@32"},
        {"newFunctionWithName:constantValues:completionHandler:",
            reinterpret_cast<void *>(&LibraryNewFunctionConstantsAsync), "v40@0:8@16@24@?32"},
        {"newFunctionWithName:constantValues:pipelineLibrary:error:",
            reinterpret_cast<void *>(&LibraryNewFunctionConstantsPipelineLib), "@48@0:8@16@24@32^@40"},
        {"newFunctionWithName:constantValues:pipelineLibrary:completionHandler:",
            reinterpret_cast<void *>(&LibraryNewFunctionConstantsPipelineLibAsync), "v48@0:8@16@24@32@?40"},
        {"newFunctionWithName:constantValues:functionCache:error:",
            reinterpret_cast<void *>(&LibraryNewFunctionConstantsPipelineLib), "@48@0:8@16@24@32^@40"},
        {"newFunctionWithName:constantValues:functionCache:specializedName:completionHandler:",
            reinterpret_cast<void *>(&LibraryNewFunctionConstantsCacheNamedAsync), "v56@0:8@16@24@32@40@?48"},
        {"newFunctionWithDescriptor:error:",
            reinterpret_cast<void *>(&LibraryNewFunctionDescriptorNoArchive), "@32@0:8@16^@24"},
        {"newFunctionWithDescriptor:destinationArchive:error:",
            reinterpret_cast<void *>(&LibraryNewFunctionDescriptor), "@40@0:8@16@24^@32"},
        {"newSpecializedFunctionWithDescriptorInternal:destinationArchive:functionCache:error:",
            reinterpret_cast<void *>(&LibraryNewSpecializedDescriptorInternal), "@48@0:8@16@24@32^@40"},
        {"newFunctionWithDescriptor:completionHandler:",
            reinterpret_cast<void *>(&LibraryNewFunctionDescriptorAsync), "v32@0:8@16@?24"},
    };
    const MethodSpec functionMethods[] = {
        {"name", reinterpret_cast<void *>(&FunctionName), "@16@0:8"},
        {"functionType", reinterpret_cast<void *>(&FunctionType), "Q16@0:8"},
        {"vertexAttributes", reinterpret_cast<void *>(&FunctionVertexAttributes), "@16@0:8"},
        {"stageInputAttributes", reinterpret_cast<void *>(&FunctionVertexAttributes), "@16@0:8"},
        {"newSpecializedFunctionWithDescriptor:destinationArchive:functionCache:error:",
            reinterpret_cast<void *>(&FunctionNewSpecialized), "@48@0:8@16@24@32^@40"},
        {"newSpecializedFunctionWithDescriptor:destinationArchive:functionCache:sync:completionHandler:",
            reinterpret_cast<void *>(&FunctionNewSpecializedAsync), "v52@0:8@16@24@32B40@?44"},
    };
    const MethodSpec pipelineMethods[] = {
        {"label", reinterpret_cast<void *>(&PipelineLabel), "@16@0:8"},
        {"device", reinterpret_cast<void *>(&PipelineDevice), "@16@0:8"},
    };
    const MethodSpec realBufferMethods[] = {
        {"heap", reinterpret_cast<void *>(&StandaloneResourceHeap), "@16@0:8"},
        {"heapOffset", reinterpret_cast<void *>(&ReturnZeroUint), "Q16@0:8"},
        {"device", reinterpret_cast<void *>(&BufferDevice), "@16@0:8"},
        {"length", reinterpret_cast<void *>(&BufferLength), "Q16@0:8"},
        {"allocatedSize", reinterpret_cast<void *>(&BufferLength), "Q16@0:8"},
        {"contents", reinterpret_cast<void *>(&BufferContents), "^v16@0:8"},
        {"cpuCacheMode", reinterpret_cast<void *>(&ReturnZeroUint), "Q16@0:8"},
        {"storageMode", reinterpret_cast<void *>(&ReturnZeroUint), "Q16@0:8"},
        {"hazardTrackingMode", reinterpret_cast<void *>(&ReturnZeroUint), "Q16@0:8"},
        {"resourceOptions", reinterpret_cast<void *>(&ReturnZeroUint), "Q16@0:8"},
        {"setPurgeableState:", reinterpret_cast<void *>(&TextureSetPurgeable), "Q24@0:8Q16"},
        {"didModifyRange:", reinterpret_cast<void *>(&BufferDidModifyRange), "v32@0:8{_NSRange=QQ}16"},
        {"setResponsibleProcess:", reinterpret_cast<void *>(&TextureSetResponsibleProcess), "v20@0:8i16"},
        {"setLabel:", reinterpret_cast<void *>(&BufferSetLabel), "v24@0:8@16"},
        {"label", reinterpret_cast<void *>(&BufferLabel), "@16@0:8"},
        {"newTextureWithDescriptor:offset:bytesPerRow:",
            reinterpret_cast<void *>(&BufferNewTexture), "@40@0:8@16Q24Q32"},
        {"newLinearTextureWithDescriptor:offset:bytesPerRow:bytesPerImage:",
            reinterpret_cast<void *>(&BufferNewLinearTexture), "@48@0:8@16Q24Q32Q40"},
    };
    const MethodSpec encoderMethods[] = {
        {"setLabel:", reinterpret_cast<void *>(&EncoderSetLabel), "v24@0:8@16"},
        {"label", reinterpret_cast<void *>(&EncoderLabel), "@16@0:8"},
        {"pushDebugGroup:", reinterpret_cast<void *>(&EncoderNoOpObject), "v24@0:8@16"},
        {"popDebugGroup", reinterpret_cast<void *>(&EncoderNoOpVoid), "v16@0:8"},
        {"insertDebugSignpost:", reinterpret_cast<void *>(&EncoderNoOpObject), "v24@0:8@16"},
        {"setViewport:", reinterpret_cast<void *>(&EncoderSetViewport), "v64@0:8{?=dddddd}16"},
        {"setScissorRect:", reinterpret_cast<void *>(&EncoderSetScissor), "v48@0:8{?=QQQQ}16"},
        {"setVertexBufferOffset:atIndex:", reinterpret_cast<void *>(&EncoderSetVertexBufferOffset), "v32@0:8Q16Q24"},
        {"setFragmentBufferOffset:atIndex:", reinterpret_cast<void *>(&EncoderSetFragmentBufferOffset), "v32@0:8Q16Q24"},
        {"setVertexBytes:length:atIndex:", reinterpret_cast<void *>(&EncoderSetVertexBytes), "v40@0:8r^v16Q24Q32"},
        {"setFragmentBytes:length:atIndex:", reinterpret_cast<void *>(&EncoderSetFragmentBytes), "v40@0:8r^v16Q24Q32"},
        {"setVertexTexture:atIndex:", reinterpret_cast<void *>(&EncoderSetVertexTexture), "v32@0:8@16Q24"},
        {"setVertexSamplerState:atIndex:", reinterpret_cast<void *>(&EncoderSetVertexSampler), "v32@0:8@16Q24"},
        {"setDepthStencilState:", reinterpret_cast<void *>(&EncoderSetDepthStencilState), "v24@0:8@16"},
        {"setStencilReferenceValue:", reinterpret_cast<void *>(&EncoderSetStencilReferenceValue), "v20@0:8I16"},
        {"setStencilFrontReferenceValue:backReferenceValue:", reinterpret_cast<void *>(&EncoderSetStencilFrontBackReference), "v24@0:8I16I20"},
        {"setCullMode:", reinterpret_cast<void *>(&EncoderSetCullMode), "v24@0:8Q16"},
        {"setFrontFacingWinding:", reinterpret_cast<void *>(&EncoderSetFrontFacingWinding), "v24@0:8Q16"},
        {"setTriangleFillMode:", reinterpret_cast<void *>(&EncoderSetTriangleFillMode), "v24@0:8Q16"},
        {"setDepthClipMode:", reinterpret_cast<void *>(&EncoderSetDepthClipMode), "v24@0:8Q16"},
        {"setBlendColorRed:green:blue:alpha:", reinterpret_cast<void *>(&EncoderSetBlendColor), "v32@0:8f16f20f24f28"},
        {"drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:", reinterpret_cast<void *>(&EncoderDrawIndexed), "v56@0:8Q16Q24Q32@40Q48"},
        {"drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:instanceCount:", reinterpret_cast<void *>(&EncoderDrawIndexedInstances), "v64@0:8Q16Q24Q32@40Q48Q56"},
        {"drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:instanceCount:baseVertex:baseInstance:", reinterpret_cast<void *>(&EncoderDrawIndexedBaseVertex), "v80@0:8Q16Q24Q32@40Q48Q56q64Q72"},
        {"setRenderPipelineState:", reinterpret_cast<void *>(&EncoderSetPipeline), "v24@0:8@16"},
        {"setVertexBuffer:offset:atIndex:", reinterpret_cast<void *>(&EncoderSetVertexBuffer), "v40@0:8@16Q24Q32"},
        {"setVertexBuffers:offsets:withRange:", reinterpret_cast<void *>(&EncoderSetVertexBuffers), "v48@0:8r^@16r^Q24{_NSRange=QQ}32"},
        {"setVertexTextures:withRange:", reinterpret_cast<void *>(&EncoderSetVertexTextures), "v40@0:8r^@16{_NSRange=QQ}24"},
        {"setVertexSamplerStates:withRange:", reinterpret_cast<void *>(&EncoderSetVertexSamplers), "v40@0:8r^@16{_NSRange=QQ}24"},
        {"setVertexSamplerState:lodMinClamp:lodMaxClamp:atIndex:", reinterpret_cast<void *>(&EncoderSetVertexSamplerLod), "v40@0:8@16f24f28Q32"},
        {"setFragmentBuffer:offset:atIndex:", reinterpret_cast<void *>(&EncoderSetFragmentBuffer), "v40@0:8@16Q24Q32"},
        {"setFragmentBuffers:offsets:withRange:", reinterpret_cast<void *>(&EncoderSetFragmentBuffers), "v48@0:8r^@16r^Q24{_NSRange=QQ}32"},
        {"setFragmentTexture:atIndex:", reinterpret_cast<void *>(&EncoderSetFragmentTexture), "v32@0:8@16Q24"},
        {"setFragmentTextures:withRange:", reinterpret_cast<void *>(&EncoderSetFragmentTextures), "v40@0:8r^@16{_NSRange=QQ}24"},
        {"setFragmentSamplerState:atIndex:", reinterpret_cast<void *>(&EncoderSetFragmentSampler), "v32@0:8@16Q24"},
        {"setFragmentSamplerStates:withRange:", reinterpret_cast<void *>(&EncoderSetFragmentSamplers), "v40@0:8r^@16{_NSRange=QQ}24"},
        {"setFragmentSamplerState:lodMinClamp:lodMaxClamp:atIndex:", reinterpret_cast<void *>(&EncoderSetFragmentSamplerLod), "v40@0:8@16f24f28Q32"},
        {"setColorStoreAction:atIndex:", reinterpret_cast<void *>(&EncoderSetColorStoreAction), "v32@0:8Q16Q24"},
        {"setDepthStoreAction:", reinterpret_cast<void *>(&EncoderSetDepthStoreAction), "v24@0:8Q16"},
        {"setStencilStoreAction:", reinterpret_cast<void *>(&EncoderSetStencilStoreAction), "v24@0:8Q16"},
        {"useResource:usage:", reinterpret_cast<void *>(&ComputeUseResourceNoOp), "v32@0:8@16Q24"},
        {"useResources:count:usage:", reinterpret_cast<void *>(&ComputeUseResourcesNoOp), "v40@0:8r^@16Q24Q32"},
        {"useResource:usage:stages:", reinterpret_cast<void *>(&EncoderUseResourceStagesNoOp), "v40@0:8@16Q24Q32"},
        {"useResources:count:usage:stages:", reinterpret_cast<void *>(&EncoderUseResourcesStagesNoOp), "v48@0:8r^@16Q24Q32Q40"},
        {"drawPrimitives:vertexStart:vertexCount:", reinterpret_cast<void *>(&EncoderDraw), "v40@0:8Q16Q24Q32"},
        {"drawPrimitives:vertexStart:vertexCount:instanceCount:", reinterpret_cast<void *>(&EncoderDrawInstances), "v48@0:8Q16Q24Q32Q40"},
        {"drawPrimitives:vertexStart:vertexCount:instanceCount:baseInstance:", reinterpret_cast<void *>(&EncoderDrawBaseInstance), "v56@0:8Q16Q24Q32Q40Q48"},
        {"endEncoding", reinterpret_cast<void *>(&EncoderEnd), "v16@0:8"},
    };
    const MethodSpec samplerMethods[] = {
        {"label", reinterpret_cast<void *>(&SamplerLabel), "@16@0:8"},
        {"device", reinterpret_cast<void *>(&SamplerDevice), "@16@0:8"},
    };
    const MethodSpec blitMethods[] = {
        {"setLabel:", reinterpret_cast<void *>(&BlitSetLabel), "v24@0:8@16"},
        {"label", reinterpret_cast<void *>(&BlitLabel), "@16@0:8"},
        {"pushDebugGroup:", reinterpret_cast<void *>(&EncoderNoOpObject), "v24@0:8@16"},
        {"popDebugGroup", reinterpret_cast<void *>(&EncoderNoOpVoid), "v16@0:8"},
        {"insertDebugSignpost:", reinterpret_cast<void *>(&EncoderNoOpObject), "v24@0:8@16"},
        {"copyFromBuffer:sourceOffset:toBuffer:destinationOffset:size:", reinterpret_cast<void *>(&BlitCopyBufferToBuffer), "v56@0:8@16Q24@32Q40Q48"},
        {"copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:", reinterpret_cast<void *>(&BlitCopyBufferToTexture), "v120@0:8@16Q24Q32Q40{?=QQQ}48@72Q80Q88{?=QQQ}96"},
        {"copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:options:", reinterpret_cast<void *>(&BlitCopyBufferToTextureOptions), "v128@0:8@16Q24Q32Q40{?=QQQ}48@72Q80Q88{?=QQQ}96Q120"},
        {"copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:", reinterpret_cast<void *>(&BlitCopyTextureToBuffer), "v120@0:8@16Q24Q32{?=QQQ}40{?=QQQ}64@88Q96Q104Q112"},
        {"copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:options:", reinterpret_cast<void *>(&BlitCopyTextureToBufferOptions), "v128@0:8@16Q24Q32{?=QQQ}40{?=QQQ}64@88Q96Q104Q112Q120"},
        {"copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:", reinterpret_cast<void *>(&BlitCopyTextureToTexture), "v136@0:8@16Q24Q32{?=QQQ}40{?=QQQ}64@88Q96Q104{?=QQQ}112"},
        {"copyFromTexture:toTexture:", reinterpret_cast<void *>(&BlitCopyTextureWhole), "v32@0:8@16@24"},
        {"copyFromTexture:sourceSlice:sourceLevel:toTexture:destinationSlice:destinationLevel:sliceCount:levelCount:", reinterpret_cast<void *>(&BlitCopyTextureSlices), "v80@0:8@16Q24Q32@40Q48Q56Q64Q72"},
        {"fillBuffer:range:value:", reinterpret_cast<void *>(&BlitFillBuffer), "v40@0:8@16{_NSRange=QQ}24C36"},
        {"generateMipmapsForTexture:", reinterpret_cast<void *>(&BlitGenerateMipmaps), "v24@0:8@16"},
        {"synchronizeResource:", reinterpret_cast<void *>(&BlitSynchronizeResource), "v24@0:8@16"},
        {"endEncoding", reinterpret_cast<void *>(&BlitEnd), "v16@0:8"},
    };
    const MethodSpec depthStencilMethods[] = {
        {"label", reinterpret_cast<void *>(&DepthLabel), "@16@0:8"},
        {"device", reinterpret_cast<void *>(&DepthDevice), "@16@0:8"},
        {"depthCompareFunction", reinterpret_cast<void *>(&DepthCompare), "Q16@0:8"},
        {"depthWriteEnabled", reinterpret_cast<void *>(&DepthWrite), "B16@0:8"},
        {"readsDepth", reinterpret_cast<void *>(&DepthReadsDepth), "B16@0:8"},
        {"readsStencil", reinterpret_cast<void *>(&DepthReadsStencil), "B16@0:8"},
        {"writesDepth", reinterpret_cast<void *>(&DepthWritesDepth), "B16@0:8"},
        {"writesStencil", reinterpret_cast<void *>(&DepthWritesStencil), "B16@0:8"},
        {"uniqueIdentifier", reinterpret_cast<void *>(&DepthUniqueIdentifier), "Q16@0:8"},
        {"resourceIndex", reinterpret_cast<void *>(&DepthResourceIndex), "Q16@0:8"},
        {"hash", reinterpret_cast<void *>(&DepthHash), "Q16@0:8"},
        {"gpuResourceID", reinterpret_cast<void *>(&DepthGpuResourceID), "{MTLResourceID=Q}16@0:8"},
    };
    const MethodSpec computePipelineMethods[] = {
        {"device", reinterpret_cast<void *>(&PipelineDevice), "@16@0:8"},
        {"label", reinterpret_cast<void *>(&ComputePipelineLabel), "@16@0:8"},
        {"maxTotalThreadsPerThreadgroup", reinterpret_cast<void *>(&ComputePipelineMaxTotalThreads), "Q16@0:8"},
        {"threadExecutionWidth", reinterpret_cast<void *>(&ComputePipelineThreadExecutionWidth), "Q16@0:8"},
        {"staticThreadgroupMemoryLength", reinterpret_cast<void *>(&ComputePipelineStaticThreadgroupMemory), "Q16@0:8"},
    };
    const MethodSpec computeEncoderMethods[] = {
        {"setLabel:", reinterpret_cast<void *>(&ComputeSetLabel), "v24@0:8@16"},
        {"label", reinterpret_cast<void *>(&ComputeLabel), "@16@0:8"},
        {"dispatchType", reinterpret_cast<void *>(&ComputeDispatchType), "Q16@0:8"},
        {"pushDebugGroup:", reinterpret_cast<void *>(&EncoderNoOpObject), "v24@0:8@16"},
        {"popDebugGroup", reinterpret_cast<void *>(&EncoderNoOpVoid), "v16@0:8"},
        {"insertDebugSignpost:", reinterpret_cast<void *>(&EncoderNoOpObject), "v24@0:8@16"},
        {"setComputePipelineState:", reinterpret_cast<void *>(&ComputeSetPipeline), "v24@0:8@16"},
        {"setBuffer:offset:atIndex:", reinterpret_cast<void *>(&ComputeSetBuffer), "v40@0:8@16Q24Q32"},
        {"setBuffers:offsets:withRange:", reinterpret_cast<void *>(&ComputeSetBuffers), "v48@0:8r^@16r^Q24{_NSRange=QQ}32"},
        {"setBufferOffset:atIndex:", reinterpret_cast<void *>(&ComputeSetBufferOffset), "v32@0:8Q16Q24"},
        {"setBytes:length:atIndex:", reinterpret_cast<void *>(&ComputeSetBytes), "v40@0:8r^v16Q24Q32"},
        {"setTexture:atIndex:", reinterpret_cast<void *>(&ComputeSetTexture), "v32@0:8@16Q24"},
        {"setTextures:withRange:", reinterpret_cast<void *>(&ComputeSetTextures), "v40@0:8r^@16{_NSRange=QQ}24"},
        {"setSamplerState:atIndex:", reinterpret_cast<void *>(&ComputeSetSampler), "v32@0:8@16Q24"},
        {"setSamplerStates:withRange:", reinterpret_cast<void *>(&ComputeSetSamplers), "v40@0:8r^@16{_NSRange=QQ}24"},
        {"setSamplerState:lodMinClamp:lodMaxClamp:atIndex:", reinterpret_cast<void *>(&ComputeSetSamplerLod), "v40@0:8@16f24f28Q32"},
        {"setSamplerStates:lodMinClamps:lodMaxClamps:withRange:", reinterpret_cast<void *>(&ComputeSetSamplersLod), "v56@0:8r^@16r^f24r^f32{_NSRange=QQ}40"},
        {"setThreadgroupMemoryLength:atIndex:", reinterpret_cast<void *>(&ComputeSetThreadgroupMemoryLength), "v32@0:8Q16Q24"},
        {"dispatchThreadgroups:threadsPerThreadgroup:", reinterpret_cast<void *>(&ComputeDispatchThreadgroups), "v64@0:8{?=QQQ}16{?=QQQ}40"},
        {"dispatchThreadgroupsWithIndirectBuffer:indirectBufferOffset:threadsPerThreadgroup:", reinterpret_cast<void *>(&ComputeDispatchThreadgroupsIndirect), "v56@0:8@16Q24{?=QQQ}32"},
        {"dispatchThreads:threadsPerThreadgroup:", reinterpret_cast<void *>(&ComputeDispatchThreads), "v64@0:8{?=QQQ}16{?=QQQ}40"},
        {"memoryBarrierWithScope:", reinterpret_cast<void *>(&ComputeMemoryBarrierScope), "v24@0:8Q16"},
        {"memoryBarrierWithResources:count:", reinterpret_cast<void *>(&ComputeMemoryBarrierResources), "v32@0:8r^@16Q24"},
        {"useResource:usage:", reinterpret_cast<void *>(&ComputeUseResourceNoOp), "v32@0:8@16Q24"},
        {"useResources:count:usage:", reinterpret_cast<void *>(&ComputeUseResourcesNoOp), "v40@0:8r^@16Q24Q32"},
        {"useHeap:", reinterpret_cast<void *>(&ComputeUseHeapNoOp), "v24@0:8@16"},
        {"useHeaps:count:", reinterpret_cast<void *>(&ComputeUseHeapsNoOp), "v32@0:8r^@16Q24"},
        {"endEncoding", reinterpret_cast<void *>(&ComputeEnd), "v16@0:8"},
    };
    const MethodSpec fallbackMethods[] = {
        {"dealloc", reinterpret_cast<void *>(&Dealloc), "v16@0:8"},
        {"methodSignatureForSelector:", reinterpret_cast<void *>(&MethodSignatureForSelector), "@24@0:8:16"},
        {"forwardInvocation:", reinterpret_cast<void *>(&ForwardInvocation), "v24@0:8@16"},
    };
    const MethodSpec *methods[kFacadeCount] = {deviceMethods, textureMethods, queueMethods, bufferMethods,
        libraryMethods, functionMethods, pipelineMethods, realBufferMethods, encoderMethods, samplerMethods,
        blitMethods, depthStencilMethods, computePipelineMethods, computeEncoderMethods};
    const size_t counts[kFacadeCount] = {
        std::size(deviceMethods), std::size(textureMethods), std::size(queueMethods), std::size(bufferMethods),
        std::size(libraryMethods), std::size(functionMethods), std::size(pipelineMethods),
        std::size(realBufferMethods), std::size(encoderMethods), std::size(samplerMethods),
        std::size(blitMethods), std::size(depthStencilMethods), std::size(computePipelineMethods),
        std::size(computeEncoderMethods)
    };
    const char *superclasses[kFacadeCount] = {"_MTLDevice", "_MTLResource", "_MTLCommandQueue", "_MTLCommandBuffer",
        "_MTLLibrary", "_MTLFunction", "_MTLRenderPipelineState", "_MTLBuffer", "_MTLRenderCommandEncoder",
        "_MTLSamplerState", "_MTLBlitCommandEncoder", "_MTLDepthStencilState", "_MTLComputePipelineState",
        "_MTLComputeCommandEncoder"};
    const char *protocols[kFacadeCount][3] = {
        {"MTLDeviceSPI", "MTLDevice", nullptr},
        {"MTLTexture", "MTLTextureImplementation", nullptr},
        {"MTLCommandQueueSPI", "MTLCommandQueue", nullptr},
        {"MTLCommandBufferSPI", "MTLCommandBuffer", nullptr},
        {"MTLLibrary", nullptr, nullptr},
        {"MTLFunction", nullptr, nullptr},
        {"MTLRenderPipelineState", nullptr, nullptr},
        {"MTLBuffer", nullptr, nullptr},
        {"MTLRenderCommandEncoder", nullptr, nullptr},
        {"MTLSamplerState", nullptr, nullptr},
        {"MTLBlitCommandEncoder", nullptr, nullptr},
        {"MTLDepthStencilState", nullptr, nullptr},
        {"MTLComputePipelineState", nullptr, nullptr},
        {"MTLComputeCommandEncoder", nullptr, nullptr},
    };
    void *nsobject = GetClass("NSObject");
    if (!nsobject) {
        Renderer().runtimeError = "NSObject is unavailable in the guest";
        return false;
    }
    void *commandBase = GetClass("_MTLCommandBuffer");
    const char *notificationNames[] = {"didScheduleWithStartTime:endTime:error:", "didCompleteWithStartTime:endTime:error:"};
    for (unsigned n = 0; n < 2; ++n) {
        void *sel = Selector(notificationNames[n]);
        void *method = commandBase ? Renderer().runtime.class_getInstanceMethod(commandBase, sel) : nullptr;
        const char *types = method ? Renderer().runtime.method_getTypeEncoding(method) : nullptr;
        if (!types || std::strcmp(types, "v40@0:8Q16Q24@32")) {
            Renderer().runtimeError = "unsupported Metal command-buffer notification ABI";
            return false;
        }
        auto function = CodePointer<decltype(Renderer().entries.notifyScheduled)>(reinterpret_cast<uintptr_t>(
            Renderer().runtime.class_getMethodImplementation(commandBase, sel)));
        if (n == 0) Renderer().entries.notifyScheduled = function;
        else Renderer().entries.notifyCompleted = function;
    }
    for (size_t i = 0; i < kFacadeCount; ++i) {
        const char *name = g_facadeNames[i];
        void *cls = GetClass(name);
        if (!cls) {
            void *superclass = GetClass(superclasses[i]);
            if (!superclass) superclass = nsobject;
            cls = Renderer().runtime.objc_allocateClassPair(superclass, name, 0);
            if (!cls) {
                Renderer().runtimeError = std::string("objc_allocateClassPair failed: ") + name;
                return false;
            }
            if (!AddMethods(cls, methods[i], counts[i]) ||
                !AddMethods(cls, fallbackMethods, std::size(fallbackMethods))) {
                Renderer().runtimeError = std::string("method registration failed: ") + name;
                return false;
            }
            for (size_t p = 0; protocols[i][p]; ++p) {
                if (!AddProtocol(cls, protocols[i][p])) {
                    Renderer().runtimeError = std::string("protocol registration failed: ") + protocols[i][p];
                    return false;
                }
            }
            Renderer().runtime.objc_registerClassPair(cls);
        }
        Renderer().facadeClasses[i] = cls;
    }
    if (!GetClass("HMMetalDepthStencilState")) {
        void *superclass = GetClass("_MTLDepthStencilState");
        if (!superclass) superclass = nsobject;
        void *cls = Renderer().runtime.objc_allocateClassPair(superclass, "HMMetalDepthStencilState", 0);
        const MethodSpec methods[] = {
            {"label", reinterpret_cast<void *>(&DepthLabel), "@16@0:8"},
            {"device", reinterpret_cast<void *>(&DepthDevice), "@16@0:8"},
            {"depthCompareFunction", reinterpret_cast<void *>(&DepthCompare), "Q16@0:8"},
            {"depthWriteEnabled", reinterpret_cast<void *>(&DepthWrite), "B16@0:8"},
            {"readsDepth", reinterpret_cast<void *>(&DepthReadsDepth), "B16@0:8"},
            {"readsStencil", reinterpret_cast<void *>(&DepthReadsStencil), "B16@0:8"},
            {"writesDepth", reinterpret_cast<void *>(&DepthWritesDepth), "B16@0:8"},
            {"writesStencil", reinterpret_cast<void *>(&DepthWritesStencil), "B16@0:8"},
            {"uniqueIdentifier", reinterpret_cast<void *>(&DepthUniqueIdentifier), "Q16@0:8"},
            {"resourceIndex", reinterpret_cast<void *>(&DepthResourceIndex), "Q16@0:8"},
            {"hash", reinterpret_cast<void *>(&DepthHash), "Q16@0:8"},
            {"gpuResourceID", reinterpret_cast<void *>(&DepthGpuResourceID), "{MTLResourceID=Q}16@0:8"},
            {"description", reinterpret_cast<void *>(&DepthLabel), "@16@0:8"},
            {"debugDescription", reinterpret_cast<void *>(&DepthLabel), "@16@0:8"},
        };
        if (!cls || !AddMethods(cls, methods, std::size(methods))) {
            Renderer().runtimeError = "depth-stencil class registration failed";
            return false;
        }
        AddProtocol(cls, "MTLDepthStencilState");
        Renderer().runtime.objc_registerClassPair(cls);
    }
    if (!GetClass("HarmoniosMetalSharedEvent")) {
        void *cls = Renderer().runtime.objc_allocateClassPair(nsobject, "HarmoniosMetalSharedEvent", 0);
        const MethodSpec sharedEventMethods[] = {
            {"device", reinterpret_cast<void *>(&SharedEventDevice), "@16@0:8"},
            {"label", reinterpret_cast<void *>(&SharedEventLabel), "@16@0:8"},
            {"setLabel:", reinterpret_cast<void *>(&SharedEventSetLabel), "v24@0:8@16"},
            {"signaledValue", reinterpret_cast<void *>(&SharedEventSignaledValue), "Q16@0:8"},
            {"setSignaledValue:", reinterpret_cast<void *>(&SharedEventSetSignaledValue), "v24@0:8Q16"},
            {"waitUntilSignaledValue:timeoutMS:", reinterpret_cast<void *>(&SharedEventWaitUntilSignaledValue), "B32@0:8Q16Q24"},
            {"notifyListener:atValue:block:", reinterpret_cast<void *>(&SharedEventNotifyListener), "v40@0:8@16Q24@?32"},
            {"newSharedEventHandle", reinterpret_cast<void *>(&SharedEventNewHandle), "@16@0:8"},
            {"eventPort", reinterpret_cast<void *>(&SharedEventPort), "I16@0:8"},
            {"supportsRollback", reinterpret_cast<void *>(&SharedEventSupportsRollback), "B16@0:8"},
            {"dealloc", reinterpret_cast<void *>(&SharedEventDealloc), "v16@0:8"},
        };
        // Skip fallbackMethods[0] ("dealloc") because sharedEventMethods already
        // registers SharedEventDealloc; duplicate class_addMethod("dealloc") fails.
        if (!cls || !AddMethods(cls, sharedEventMethods, std::size(sharedEventMethods)) ||
            !AddMethods(cls, fallbackMethods + 1, std::size(fallbackMethods) - 1)) {
            Renderer().runtimeError = "shared-event class registration failed";
            return false;
        }
        AddProtocol(cls, "MTLSharedEvent");
        AddProtocol(cls, "MTLSharedEventSPI");
        AddProtocol(cls, "MTLEvent");
        Renderer().runtime.objc_registerClassPair(cls);
    }
    ready = true;
    EnsureMetalLayerBridge();
    return true;
}

void *Autorelease(void *object)
{
    return object ? CallObject(object, "autorelease") : nullptr;
}

// ============================================================================
// Metal Reflection Objective-C Objects (MTLVertexAttribute,
// MTLRenderPipelineReflection, MTLArgument, MTLStructType, MTLStructMember,
// MTLArrayType)
// ============================================================================
namespace {

struct ReflectionVertexAttrData {
    void *name = nullptr; // retained NSString
    uint64_t attributeIndex = 0;
    uint64_t attributeType = 0;
    bool active = false;
    bool patchData = false;
    bool patchControlPointData = false;
};

struct ReflectionPipelineData {
    void *vertexArguments = nullptr;   // retained NSArray
    void *fragmentArguments = nullptr; // retained NSArray
};

struct ReflectionArgumentData {
    void *name = nullptr;             // retained NSString
    uint64_t type = 0;
    uint64_t access = 0;
    uint64_t index = 0;
    bool active = false;
    uint64_t bufferAlignment = 0;
    uint64_t bufferDataSize = 0;
    uint64_t bufferDataType = 0;
    void *bufferStructType = nullptr; // retained HMMetalStructType
    uint64_t textureType = 0;
    uint64_t textureDataType = 0;
};

struct ReflectionStructTypeData {
    void *members = nullptr; // retained NSArray
    std::unordered_map<std::string, void *> byName; // non-owning; members array retains them
};

struct ReflectionStructMemberData {
    void *name = nullptr;       // retained NSString
    uint64_t offset = 0;
    uint64_t dataType = 0;
    uint64_t argumentIndex = 0;
    void *structType = nullptr; // retained HMMetalStructType
    void *arrayType = nullptr;  // retained HMMetalArrayType
};

struct ReflectionArrayTypeData {
    uint64_t arrayLength = 0;
    uint64_t elementType = 0;
    uint64_t stride = 0;
    void *elementStructType = nullptr; // retained HMMetalStructType
};

struct ReflectionStore {
    std::mutex mutex;
    std::unordered_map<void *, ReflectionVertexAttrData> vertexAttrs;
    std::unordered_map<void *, ReflectionPipelineData> pipelines;
    std::unordered_map<void *, ReflectionArgumentData> arguments;
    std::unordered_map<void *, ReflectionStructTypeData> structs;
    std::unordered_map<void *, ReflectionStructMemberData> members;
    std::unordered_map<void *, ReflectionArrayTypeData> arrays;
    void *clsVertexAttr = nullptr;
    void *clsPipeline = nullptr;
    void *clsArgument = nullptr;
    void *clsStructType = nullptr;
    void *clsStructMember = nullptr;
    void *clsArrayType = nullptr;
};

ReflectionStore &ReflStore()
{
    static auto *s = new ReflectionStore();
    return *s;
}

void DisposeNSObject(void *self)
{
    void *nsobj = GetClass("NSObject");
    void *dealloc = nsobj ? Renderer().runtime.class_getMethodImplementation(nsobj, Selector("dealloc")) : nullptr;
    if (dealloc) {
        using Dispose = void (*)(void *, void *);
        CodePointer<Dispose>(reinterpret_cast<uint64_t>(dealloc))(self, Selector("dealloc"));
    } else {
        Renderer().runtime.object_dispose(self);
    }
}

void *MakeRetainedNSString(const char *utf8)
{
    const char *s = utf8 ? utf8 : "";
    void *str = CallObjects(GetClass("NSString"), "stringWithUTF8String:", const_cast<char *>(s));
    return str ? CallObject(str, "retain") : nullptr;
}

void *MakeRetainedNSArray(const std::vector<void *> &items)
{
    void *arr = items.empty()
        ? CallObject(GetClass("NSArray"), "array")
        : CallObjects(GetClass("NSArray"), "arrayWithObjects:count:",
              const_cast<void **>(items.data()), reinterpret_cast<void *>(items.size()));
    return arr ? CallObject(arr, "retain") : nullptr;
}

// --- HMMetalVertexAttribute ---
void *ReflVAttrName(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().vertexAttrs.find(self);
    return it != ReflStore().vertexAttrs.end() ? it->second.name : nullptr;
}
uint64_t ReflVAttrIndex(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().vertexAttrs.find(self);
    return it != ReflStore().vertexAttrs.end() ? it->second.attributeIndex : 0;
}
uint64_t ReflVAttrType(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().vertexAttrs.find(self);
    return it != ReflStore().vertexAttrs.end() ? it->second.attributeType : 0;
}
bool ReflVAttrActive(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().vertexAttrs.find(self);
    return it != ReflStore().vertexAttrs.end() ? it->second.active : false;
}
bool ReflVAttrPatchData(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().vertexAttrs.find(self);
    return it != ReflStore().vertexAttrs.end() ? it->second.patchData : false;
}
bool ReflVAttrPatchCP(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().vertexAttrs.find(self);
    return it != ReflStore().vertexAttrs.end() ? it->second.patchControlPointData : false;
}
void ReflVAttrDealloc(void *self, void *) {
    ReflectionVertexAttrData d {};
    {
        std::lock_guard<std::mutex> lock(ReflStore().mutex);
        auto it = ReflStore().vertexAttrs.find(self);
        if (it != ReflStore().vertexAttrs.end()) { d = it->second; ReflStore().vertexAttrs.erase(it); }
    }
    if (d.name) CallVoid(d.name, "release");
    DisposeNSObject(self);
}

// --- HMMetalRenderPipelineReflection ---
void *ReflPipeVertexArgs(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().pipelines.find(self);
    return it != ReflStore().pipelines.end() ? it->second.vertexArguments : nullptr;
}
void *ReflPipeFragmentArgs(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().pipelines.find(self);
    return it != ReflStore().pipelines.end() ? it->second.fragmentArguments : nullptr;
}
void ReflPipeDealloc(void *self, void *) {
    ReflectionPipelineData d {};
    {
        std::lock_guard<std::mutex> lock(ReflStore().mutex);
        auto it = ReflStore().pipelines.find(self);
        if (it != ReflStore().pipelines.end()) { d = it->second; ReflStore().pipelines.erase(it); }
    }
    if (d.vertexArguments) CallVoid(d.vertexArguments, "release");
    if (d.fragmentArguments) CallVoid(d.fragmentArguments, "release");
    DisposeNSObject(self);
}

// --- HMMetalArgument ---
void *ReflArgName(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().arguments.find(self);
    return it != ReflStore().arguments.end() ? it->second.name : nullptr;
}
uint64_t ReflArgType(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().arguments.find(self);
    return it != ReflStore().arguments.end() ? it->second.type : 0;
}
uint64_t ReflArgAccess(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().arguments.find(self);
    return it != ReflStore().arguments.end() ? it->second.access : 0;
}
uint64_t ReflArgIndex(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().arguments.find(self);
    return it != ReflStore().arguments.end() ? it->second.index : 0;
}
bool ReflArgActive(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().arguments.find(self);
    return it != ReflStore().arguments.end() ? it->second.active : false;
}
bool ReflArgIsArgument(void *, void *) { return true; }
uint64_t ReflArgBufAlign(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().arguments.find(self);
    return it != ReflStore().arguments.end() ? it->second.bufferAlignment : 0;
}
uint64_t ReflArgBufSize(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().arguments.find(self);
    return it != ReflStore().arguments.end() ? it->second.bufferDataSize : 0;
}
uint64_t ReflArgBufType(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().arguments.find(self);
    return it != ReflStore().arguments.end() ? it->second.bufferDataType : 0;
}
void *ReflArgBufStruct(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().arguments.find(self);
    return it != ReflStore().arguments.end() ? it->second.bufferStructType : nullptr;
}
uint64_t ReflArgTexType(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().arguments.find(self);
    return it != ReflStore().arguments.end() ? it->second.textureType : 0;
}
uint64_t ReflArgTexDataType(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().arguments.find(self);
    return it != ReflStore().arguments.end() ? it->second.textureDataType : 0;
}
bool ReflArgIsDepthTex(void *, void *) { return false; }
uint64_t ReflArgArrayLength(void *, void *) { return 1; }
void ReflArgDealloc(void *self, void *) {
    ReflectionArgumentData d {};
    {
        std::lock_guard<std::mutex> lock(ReflStore().mutex);
        auto it = ReflStore().arguments.find(self);
        if (it != ReflStore().arguments.end()) { d = it->second; ReflStore().arguments.erase(it); }
    }
    if (d.name) CallVoid(d.name, "release");
    if (d.bufferStructType) CallVoid(d.bufferStructType, "release");
    DisposeNSObject(self);
}

// --- HMMetalStructType ---
void *ReflStructMembers(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().structs.find(self);
    return it != ReflStore().structs.end() ? it->second.members : nullptr;
}
void *ReflStructMemberByName(void *self, void *, void *nameObj) {
    const char *utf8 = nameObj ? reinterpret_cast<const char *>(CallObject(nameObj, "UTF8String")) : nullptr;
    if (!utf8) return nullptr;
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().structs.find(self);
    if (it == ReflStore().structs.end()) return nullptr;
    auto mit = it->second.byName.find(utf8);
    return mit != it->second.byName.end() ? mit->second : nullptr;
}
void ReflStructDealloc(void *self, void *) {
    void *members = nullptr;
    {
        std::lock_guard<std::mutex> lock(ReflStore().mutex);
        auto it = ReflStore().structs.find(self);
        if (it != ReflStore().structs.end()) { members = it->second.members; ReflStore().structs.erase(it); }
    }
    if (members) CallVoid(members, "release");
    DisposeNSObject(self);
}

// --- HMMetalStructMember ---
void *ReflMemberName(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().members.find(self);
    return it != ReflStore().members.end() ? it->second.name : nullptr;
}
uint64_t ReflMemberOffset(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().members.find(self);
    return it != ReflStore().members.end() ? it->second.offset : 0;
}
uint64_t ReflMemberDataType(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().members.find(self);
    return it != ReflStore().members.end() ? it->second.dataType : 0;
}
uint64_t ReflMemberArgIndex(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().members.find(self);
    return it != ReflStore().members.end() ? it->second.argumentIndex : 0;
}
void *ReflMemberStructType(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().members.find(self);
    return it != ReflStore().members.end() ? it->second.structType : nullptr;
}
void *ReflMemberArrayType(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().members.find(self);
    return it != ReflStore().members.end() ? it->second.arrayType : nullptr;
}
void ReflMemberDealloc(void *self, void *) {
    ReflectionStructMemberData d {};
    {
        std::lock_guard<std::mutex> lock(ReflStore().mutex);
        auto it = ReflStore().members.find(self);
        if (it != ReflStore().members.end()) { d = it->second; ReflStore().members.erase(it); }
    }
    if (d.name) CallVoid(d.name, "release");
    if (d.structType) CallVoid(d.structType, "release");
    if (d.arrayType) CallVoid(d.arrayType, "release");
    DisposeNSObject(self);
}

// --- HMMetalArrayType ---
uint64_t ReflArrayLength(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().arrays.find(self);
    return it != ReflStore().arrays.end() ? it->second.arrayLength : 0;
}
uint64_t ReflArrayElemType(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().arrays.find(self);
    return it != ReflStore().arrays.end() ? it->second.elementType : 0;
}
uint64_t ReflArrayStride(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().arrays.find(self);
    return it != ReflStore().arrays.end() ? it->second.stride : 0;
}
uint64_t ReflArrayArgIndexStride(void *, void *) { return 0; }
void *ReflArrayElemStruct(void *self, void *) {
    std::lock_guard<std::mutex> lock(ReflStore().mutex);
    auto it = ReflStore().arrays.find(self);
    return it != ReflStore().arrays.end() ? it->second.elementStructType : nullptr;
}
void *ReflArrayElemArray(void *, void *) { return nullptr; }
void ReflArrayDealloc(void *self, void *) {
    void *elemStruct = nullptr;
    {
        std::lock_guard<std::mutex> lock(ReflStore().mutex);
        auto it = ReflStore().arrays.find(self);
        if (it != ReflStore().arrays.end()) { elemStruct = it->second.elementStructType; ReflStore().arrays.erase(it); }
    }
    if (elemStruct) CallVoid(elemStruct, "release");
    DisposeNSObject(self);
}

bool EnsureReflectionClasses()
{
    auto &store = ReflStore();
    static std::atomic<bool> ready {false};
    if (ready.load(std::memory_order_acquire)) return true;
    static std::mutex regMutex;
    std::lock_guard<std::mutex> lock(regMutex);
    if (ready.load(std::memory_order_relaxed)) return true;
    void *nsobject = GetClass("NSObject");
    if (!nsobject) return false;
    auto reg = [&](const char *name, const MethodSpec *ms, size_t cnt, const char *proto1 = nullptr) -> void * {
        void *cls = GetClass(name);
        if (cls) return cls;
        cls = Renderer().runtime.objc_allocateClassPair(nsobject, name, 0);
        if (!cls || !AddMethods(cls, ms, cnt)) return nullptr;
        if (proto1) AddProtocol(cls, proto1);
        Renderer().runtime.objc_registerClassPair(cls);
        return cls;
    };
    const MethodSpec vattrMethods[] = {
        {"name", reinterpret_cast<void *>(&ReflVAttrName), "@16@0:8"},
        {"attributeIndex", reinterpret_cast<void *>(&ReflVAttrIndex), "Q16@0:8"},
        {"attributeType", reinterpret_cast<void *>(&ReflVAttrType), "Q16@0:8"},
        {"isActive", reinterpret_cast<void *>(&ReflVAttrActive), "B16@0:8"},
        {"isPatchData", reinterpret_cast<void *>(&ReflVAttrPatchData), "B16@0:8"},
        {"isPatchControlPointData", reinterpret_cast<void *>(&ReflVAttrPatchCP), "B16@0:8"},
        {"dealloc", reinterpret_cast<void *>(&ReflVAttrDealloc), "v16@0:8"},
    };
    const MethodSpec pipeMethods[] = {
        {"vertexArguments", reinterpret_cast<void *>(&ReflPipeVertexArgs), "@16@0:8"},
        {"fragmentArguments", reinterpret_cast<void *>(&ReflPipeFragmentArgs), "@16@0:8"},
        {"vertexBindings", reinterpret_cast<void *>(&ReflPipeVertexArgs), "@16@0:8"},
        {"fragmentBindings", reinterpret_cast<void *>(&ReflPipeFragmentArgs), "@16@0:8"},
        {"dealloc", reinterpret_cast<void *>(&ReflPipeDealloc), "v16@0:8"},
    };
    const MethodSpec argMethods[] = {
        {"name", reinterpret_cast<void *>(&ReflArgName), "@16@0:8"},
        {"type", reinterpret_cast<void *>(&ReflArgType), "Q16@0:8"},
        {"access", reinterpret_cast<void *>(&ReflArgAccess), "Q16@0:8"},
        {"index", reinterpret_cast<void *>(&ReflArgIndex), "Q16@0:8"},
        {"isActive", reinterpret_cast<void *>(&ReflArgActive), "B16@0:8"},
        {"isUsed", reinterpret_cast<void *>(&ReflArgActive), "B16@0:8"},
        {"isArgument", reinterpret_cast<void *>(&ReflArgIsArgument), "B16@0:8"},
        {"bufferAlignment", reinterpret_cast<void *>(&ReflArgBufAlign), "Q16@0:8"},
        {"bufferDataSize", reinterpret_cast<void *>(&ReflArgBufSize), "Q16@0:8"},
        {"bufferDataType", reinterpret_cast<void *>(&ReflArgBufType), "Q16@0:8"},
        {"bufferStructType", reinterpret_cast<void *>(&ReflArgBufStruct), "@16@0:8"},
        {"textureType", reinterpret_cast<void *>(&ReflArgTexType), "Q16@0:8"},
        {"textureDataType", reinterpret_cast<void *>(&ReflArgTexDataType), "Q16@0:8"},
        {"isDepthTexture", reinterpret_cast<void *>(&ReflArgIsDepthTex), "B16@0:8"},
        {"arrayLength", reinterpret_cast<void *>(&ReflArgArrayLength), "Q16@0:8"},
        {"dealloc", reinterpret_cast<void *>(&ReflArgDealloc), "v16@0:8"},
    };
    const MethodSpec structMethods[] = {
        {"members", reinterpret_cast<void *>(&ReflStructMembers), "@16@0:8"},
        {"memberByName:", reinterpret_cast<void *>(&ReflStructMemberByName), "@24@0:8@16"},
        {"dealloc", reinterpret_cast<void *>(&ReflStructDealloc), "v16@0:8"},
    };
    const MethodSpec memberMethods[] = {
        {"name", reinterpret_cast<void *>(&ReflMemberName), "@16@0:8"},
        {"offset", reinterpret_cast<void *>(&ReflMemberOffset), "Q16@0:8"},
        {"dataType", reinterpret_cast<void *>(&ReflMemberDataType), "Q16@0:8"},
        {"argumentIndex", reinterpret_cast<void *>(&ReflMemberArgIndex), "Q16@0:8"},
        {"structType", reinterpret_cast<void *>(&ReflMemberStructType), "@16@0:8"},
        {"arrayType", reinterpret_cast<void *>(&ReflMemberArrayType), "@16@0:8"},
        {"dealloc", reinterpret_cast<void *>(&ReflMemberDealloc), "v16@0:8"},
    };
    const MethodSpec arrayMethods[] = {
        {"arrayLength", reinterpret_cast<void *>(&ReflArrayLength), "Q16@0:8"},
        {"elementType", reinterpret_cast<void *>(&ReflArrayElemType), "Q16@0:8"},
        {"stride", reinterpret_cast<void *>(&ReflArrayStride), "Q16@0:8"},
        {"argumentIndexStride", reinterpret_cast<void *>(&ReflArrayArgIndexStride), "Q16@0:8"},
        {"elementStructType", reinterpret_cast<void *>(&ReflArrayElemStruct), "@16@0:8"},
        {"elementArrayType", reinterpret_cast<void *>(&ReflArrayElemArray), "@16@0:8"},
        {"dealloc", reinterpret_cast<void *>(&ReflArrayDealloc), "v16@0:8"},
    };
    store.clsVertexAttr = reg("HMMetalVertexAttribute", vattrMethods, std::size(vattrMethods));
    store.clsArgument = reg("HMMetalArgument", argMethods, std::size(argMethods), "MTLBinding");
    store.clsStructType = reg("HMMetalStructType", structMethods, std::size(structMethods));
    store.clsStructMember = reg("HMMetalStructMember", memberMethods, std::size(memberMethods));
    store.clsArrayType = reg("HMMetalArrayType", arrayMethods, std::size(arrayMethods));
    store.clsPipeline = reg("HMMetalRenderPipelineReflection", pipeMethods, std::size(pipeMethods));
    const bool ok = store.clsPipeline != nullptr;
    if (ok) ready.store(true, std::memory_order_release);
    return ok;
}

void *BuildStructTypeObj(const std::vector<HmMetalStructMemberReflection> &allMembers,
    uint32_t start, uint32_t count)
{
    auto &store = ReflStore();
    if (!store.clsStructType || count == 0 || start + count > allMembers.size()) return nullptr;
    std::vector<void *> memberObjs;
    memberObjs.reserve(count);
    std::unordered_map<std::string, void *> byName;
    for (uint32_t i = 0; i < count; ++i) {
        const auto &m = allMembers[start + i];
        void *mObj = CallObject(CallObject(store.clsStructMember, "alloc"), "init");
        if (!mObj) continue;
        ReflectionStructMemberData md {};
        md.name = MakeRetainedNSString(m.name);
        md.offset = m.offset;
        md.dataType = m.data_type;
        md.argumentIndex = m.argument_index;
        if (m.array_length > 0) {
            void *arrObj = CallObject(CallObject(store.clsArrayType, "alloc"), "init");
            if (arrObj) {
                ReflectionArrayTypeData ad {};
                ad.arrayLength = m.array_length;
                ad.elementType = m.array_element_type;
                ad.stride = m.array_stride;
                if (m.child_member_count > 0) {
                    ad.elementStructType = BuildStructTypeObj(allMembers, m.child_member_start, m.child_member_count);
                }
                {
                    std::lock_guard<std::mutex> lock(store.mutex);
                    store.arrays.emplace(arrObj, ad);
                }
                md.arrayType = arrObj;
            }
        } else if (m.child_member_count > 0) {
            md.structType = BuildStructTypeObj(allMembers, m.child_member_start, m.child_member_count);
        }
        {
            std::lock_guard<std::mutex> lock(store.mutex);
            store.members.emplace(mObj, md);
        }
        memberObjs.push_back(mObj);
        if (m.name[0]) byName[m.name] = mObj;
    }
    void *stObj = CallObject(CallObject(store.clsStructType, "alloc"), "init");
    if (!stObj) {
        for (void *o : memberObjs) CallVoid(o, "release");
        return nullptr;
    }
    ReflectionStructTypeData sd {};
    sd.members = MakeRetainedNSArray(memberObjs);
    sd.byName = std::move(byName);
    for (void *o : memberObjs) CallVoid(o, "release");
    {
        std::lock_guard<std::mutex> lock(store.mutex);
        store.structs.emplace(stObj, std::move(sd));
    }
    return stObj;
}

void *MakePipelineReflection(uint64_t vertexHandle, uint64_t fragmentHandle)
{
    if (!vertexHandle || !EnsureReflectionClasses()) return nullptr;
    size_t memberCount = 0;
    const size_t totalArgs = hm_metal_objc_render_pipeline_reflection(
        vertexHandle, fragmentHandle, nullptr, 0, nullptr, 0, &memberCount);
    std::vector<HmMetalArgumentReflection> args(totalArgs);
    std::vector<HmMetalStructMemberReflection> members(memberCount);
    if (totalArgs > 0) {
        hm_metal_objc_render_pipeline_reflection(
            vertexHandle, fragmentHandle, args.data(), args.size(),
            members.empty() ? nullptr : members.data(), members.size(), &memberCount);
    }
    auto &store = ReflStore();
    std::vector<void *> vArgs;
    std::vector<void *> fArgs;
    for (const auto &a : args) {
        void *aObj = CallObject(CallObject(store.clsArgument, "alloc"), "init");
        if (!aObj) continue;
        ReflectionArgumentData ad {};
        ad.name = MakeRetainedNSString(a.name);
        ad.type = a.binding_type;
        ad.access = a.access;
        ad.index = a.index;
        ad.active = a.active != 0;
        ad.bufferAlignment = a.buffer_alignment;
        ad.bufferDataSize = a.buffer_data_size;
        ad.bufferDataType = a.buffer_data_type;
        if (a.member_count > 0) {
            ad.bufferStructType = BuildStructTypeObj(members, a.member_start, a.member_count);
        }
        ad.textureType = a.texture_type;
        ad.textureDataType = a.texture_data_type;
        {
            std::lock_guard<std::mutex> lock(store.mutex);
            store.arguments.emplace(aObj, ad);
        }
        if (a.stage == 0) vArgs.push_back(aObj);
        else fArgs.push_back(aObj);
    }
    void *reflObj = CallObject(CallObject(store.clsPipeline, "alloc"), "init");
    if (!reflObj) {
        for (void *o : vArgs) CallVoid(o, "release");
        for (void *o : fArgs) CallVoid(o, "release");
        return nullptr;
    }
    ReflectionPipelineData pd {};
    pd.vertexArguments = MakeRetainedNSArray(vArgs);
    pd.fragmentArguments = MakeRetainedNSArray(fArgs);
    for (void *o : vArgs) CallVoid(o, "release");
    for (void *o : fArgs) CallVoid(o, "release");
    {
        std::lock_guard<std::mutex> lock(store.mutex);
        store.pipelines.emplace(reflObj, pd);
    }
#if HM_CA_HAS_HILOG
    static std::atomic<unsigned> reflLogs {0};
    if (reflLogs.fetch_add(1, std::memory_order_relaxed) < 16) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMetalLayer",
            "MTLRenderPipelineReflection vArgs=%{public}zu fArgs=%{public}zu members=%{public}zu",
            vArgs.size(), fArgs.size(), members.size());
    }
#endif
    return reflObj;
}

} // namespace

void *MakeFacade(FacadeKind kind, uint64_t handle, void *parent)
{
    if (!handle) return nullptr;
    void *cls = Renderer().facadeClasses[static_cast<size_t>(kind)];
    void *object = CallObject(cls, "alloc");
    if (!object) {
        ReleaseRustHandle(kind, handle);
        return nullptr;
    }
    // The facade's state lives in the Rust handle map. Device/queue objects do
    // not need Metal's base initializers. A texture, however, also needs its
    // _MTLResource state initialized from the real descriptor.
    void *initialized = object;
    if (kind == FacadeKind::Texture && parent && Lookup(object, "initWithDevice:descriptor:")) {
        initialized = CallObjects(object, "initWithDevice:descriptor:", Renderer().defaultDevice, parent);
    }
    if (!initialized) {
        ReleaseRustHandle(kind, handle);
        return nullptr;
    }
    {
        HandleEntry entry {kind, handle};
        if (kind == FacadeKind::Function && parent) entry.parent = CallObject(parent, "retain");
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        Renderer().handles.emplace(initialized, entry);
    }
    return initialized;
}

void *DeviceNewTexture(void *self, void *, void *descriptor)
{
    Log("INFO", "DeviceNewTexture: entry");
    if (!descriptor) return nullptr;
    const uint64_t pixelFormat = CallUint(descriptor, "pixelFormat");
    const uint64_t textureType = CallUint(descriptor, "textureType");
    const uint64_t depth = CallUint(descriptor, "depth");
    const uint64_t mipmaps = CallUint(descriptor, "mipmapLevelCount");
    const uint64_t arrayLength = CallUint(descriptor, "arrayLength");
    const uint64_t samples = CallUint(descriptor, "sampleCount");
    const uint64_t storageMode = CallUint(descriptor, "storageMode");
    const uint32_t swizzle = CallSwizzle(descriptor, "swizzle");
    Log("INFO", "texture descriptor pixelFormat=" + std::to_string(pixelFormat) +
        " type=" + std::to_string(textureType) + " depth=" + std::to_string(depth) +
        " mipmaps=" + std::to_string(mipmaps) + " arrayLength=" + std::to_string(arrayLength) +
        " samples=" + std::to_string(samples) + " storageMode=" + std::to_string(storageMode));
    void *privateDescriptor = CallObject(descriptor, "descriptorPrivate");
    const auto *privateValues = static_cast<const MTLTextureDescriptorPrivatePrefix *>(privateDescriptor);
    const uint64_t width = privateValues ? privateValues->width : CallUint(descriptor, "width");
    const uint64_t height = privateValues ? privateValues->height : CallUint(descriptor, "height");
    const uint64_t usage = privateValues ? privateValues->usage : CallUint(descriptor, "usage");
#if HM_CA_HAS_HILOG
    if (width >= 540 && hm::probe::CurrentSession().fullSimulatorProcess.load(std::memory_order_relaxed)) {
        static std::atomic<uint32_t> sSimLargeTexLogs {0};
        if (sSimLargeTexLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMetalLayer",
                "DeviceNewTexture pid=%{public}llu %{public}llux%{public}llu fmt=%{public}llu usage=0x%{public}llx",
                (unsigned long long)hm::probe::CurrentSession().logicalPid,
                (unsigned long long)width, (unsigned long long)height,
                (unsigned long long)pixelFormat, (unsigned long long)usage);
        }
    }
#endif
    if (usage > std::numeric_limits<uint32_t>::max()) {
        t_facadeError = "texture usage exceeds the Metal bitset";
        return nullptr;
    }
    uint64_t texture = hm_metal_objc_device_new_texture_ex2(
        Handle(self), width, height, depth ? depth : 1, mipmaps ? mipmaps : 1,
        arrayLength ? arrayLength : 1, samples ? samples : 1, textureType,
        static_cast<uint32_t>(usage), pixelFormat, storageMode, swizzle);
    if (!texture) {
        t_facadeError = BridgeError();
        Log("ERROR", "newTextureWithDescriptor: fmt=" + std::to_string(pixelFormat) +
            " " + std::to_string(width) + "x" + std::to_string(height) +
            " type=" + std::to_string(textureType) + " samples=" + std::to_string(samples) +
            " err=" + t_facadeError);
        return nullptr;
    }
    void *facade = MakeFacade(FacadeKind::Texture, texture, descriptor);
    if (facade && Renderer().textureCreationAudits.fetch_add(1, std::memory_order_relaxed) < 8) {
        // Observe the actual Apple caller without installing custom retain /
        // release methods, which can change ObjC's optimized ownership path.
        std::ostringstream audit;
        audit << "texture creator audit object=" << facade << " width=" << width << " height=" << height
              << " caller=" << reinterpret_cast<void *>(hm_pac_strip_instruction(
                     reinterpret_cast<uint64_t>(__builtin_return_address(0))));
        for (const char *name : {"retain", "release", "dealloc"})
            audit << " " << name << "Imp=" << Lookup(facade, name);
        Log("INFO", audit.str());
    }
    Log("INFO", "DeviceNewTexture: after facade");
    return facade;
}

uint32_t ResolveGuestIOSurfaceID(void *ioSurface)
{
    if (!ioSurface) return 0;
    // Note: in single-process VPM simulator mode each virtual process maps the
    // dyld shared cache at a distinct base address, so never cache a process-global
    // `IOSurfaceGetID` function pointer across sessions. Resolve per-session via
    // `Renderer().runtime.dlsym`, with ObjC `[ioSurface surfaceID]` fallback.
    if (Renderer().runtime.dlsym) {
        using GetIdFn = uint32_t (*)(void *);
        void *rtldDefault = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
        if (void *sym = Renderer().runtime.dlsym(rtldDefault, "IOSurfaceGetID")) {
            auto getIdFn = CodePointer<GetIdFn>(reinterpret_cast<uint64_t>(sym));
            const uint32_t id = getIdFn ? getIdFn(ioSurface) : 0;
            if (id != 0) return id;
        }
    }
    return static_cast<uint32_t>(CallUint(ioSurface, "surfaceID"));
}

void *DeviceNewTextureIOSurface(void *self, void *, void *descriptor, void *ioSurface, uint64_t plane)
{
    if (!descriptor) return nullptr;
    const uint32_t surfaceId = ResolveGuestIOSurfaceID(ioSurface);
    const uint64_t pixelFormat = CallUint(descriptor, "pixelFormat");
    const uint64_t storageMode = CallUint(descriptor, "storageMode");
    void *privateDescriptor = CallObject(descriptor, "descriptorPrivate");
    const auto *privateValues = static_cast<const MTLTextureDescriptorPrivatePrefix *>(privateDescriptor);
    const uint64_t width = privateValues ? privateValues->width : CallUint(descriptor, "width");
    const uint64_t height = privateValues ? privateValues->height : CallUint(descriptor, "height");
    const uint64_t usage = privateValues ? privateValues->usage : CallUint(descriptor, "usage");
    if (surfaceId == 0 || !width || !height || usage > std::numeric_limits<uint32_t>::max()) {
#if HM_CA_HAS_HILOG
        static std::atomic<uint32_t> sIosFallbackLogs {0};
        if (sIosFallbackLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosMetalLayer",
                "DeviceNewTextureIOSurface fallback pid=%{public}llu ioSurface=%{public}p sid=%{public}u %{public}llux%{public}llu",
                (unsigned long long)hm::probe::CurrentSession().logicalPid, ioSurface, surfaceId,
                (unsigned long long)width, (unsigned long long)height);
        }
#endif
        return DeviceNewTexture(self, nullptr, descriptor);
    }
    const uint32_t ownerPid = hm::probe::CurrentSession().logicalPid;
    uint64_t texture = hm_metal_objc_iosurface_ensure_texture(
        Handle(self), surfaceId, width, height, pixelFormat,
        static_cast<uint32_t>(usage), storageMode, ownerPid);
    hm::probe::SyncCurrentGuestX18();
#if HM_CA_HAS_HILOG
    static std::atomic<uint32_t> sIosTexLogs {0};
    if (sIosTexLogs.fetch_add(1, std::memory_order_relaxed) < 16) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMetalLayer",
            "DeviceNewTextureIOSurface pid=%{public}u sid=%{public}u %{public}llux%{public}llu fmt=%{public}llu usage=0x%{public}llx sm=%{public}llu plane=%{public}llu tex=%{public}llu",
            ownerPid, surfaceId, (unsigned long long)width, (unsigned long long)height,
            (unsigned long long)pixelFormat, (unsigned long long)usage,
            (unsigned long long)storageMode, (unsigned long long)plane,
            (unsigned long long)texture);
    }
#endif
    if (!texture) {
        return DeviceNewTexture(self, nullptr, descriptor);
    }
    void *facade = MakeFacade(FacadeKind::Texture, texture, descriptor);
    if (facade) {
        void *retainedSurface = ioSurface ? CallObject(ioSurface, "retain") : nullptr;
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        auto it = Renderer().handles.find(facade);
        if (it != Renderer().handles.end()) {
            it->second.iosurfaceId = surfaceId;
            it->second.iosurface = retainedSurface;
            it->second.iosurfacePlane = plane;
        } else if (retainedSurface) {
            CallVoid(retainedSurface, "release");
        }
    }
    return facade;
}

void *DeviceNewTextureIOSurfaceSlice(void *self, void *cmd, void *descriptor, void *ioSurface, uint64_t plane, uint64_t /*slice*/)
{
    return DeviceNewTextureIOSurface(self, cmd, descriptor, ioSurface, plane);
}

void *DeviceNewTextureIOSurfaceOptions(void *self, void *cmd, void *descriptor, void *ioSurface, uint64_t plane, uint64_t /*options*/)
{
    return DeviceNewTextureIOSurface(self, cmd, descriptor, ioSurface, plane);
}

void *DeviceNewTextureIOSurfaceSliceOptions(void *self, void *cmd, void *descriptor, void *ioSurface, uint64_t plane, uint64_t /*slice*/, uint64_t /*options*/)
{
    return DeviceNewTextureIOSurface(self, cmd, descriptor, ioSurface, plane);
}

void *TextureIOSurface(void *self, void *)
{
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto it = Renderer().handles.find(self);
    return (it != Renderer().handles.end()) ? it->second.iosurface : nullptr;
}

void *DeviceNewTextureBytesNoCopy(void *self, void *, void *bytes, uint64_t length, void *descriptor, void *)
{
    void *tex = DeviceNewTexture(self, nullptr, descriptor);
    if (tex && bytes && length > 0 && descriptor) {
        const uint64_t width = CallUint(descriptor, "width");
        const uint64_t height = CallUint(descriptor, "height");
        if (width > 0 && height > 0) {
            const uint64_t bpr = length / height;
            if (bpr > 0) {
                const HmMetalRegion r {0, 0, 0, width, height, 1};
                hm_metal_objc_texture_replace_region(Handle(tex), bytes, static_cast<size_t>(length), bpr, 0, &r, 0, 0);
            }
        }
    }
    return tex;
}

void *DeviceNewBufferIOSurface(void *self, void *, void *ioSurface)
{
    uint64_t allocSize = 4096;
    if (ioSurface && Renderer().runtime.dlsym) {
        using GetSizeFn = size_t (*)(void *);
        void *rtldDefault = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
        if (void *sym = Renderer().runtime.dlsym(rtldDefault, "IOSurfaceGetAllocSize")) {
            auto fn = CodePointer<GetSizeFn>(reinterpret_cast<uint64_t>(sym));
            const size_t sz = fn ? fn(ioSurface) : 0;
            if (sz > 0) allocSize = sz;
        }
    }
    return DeviceNewBufferLength(self, nullptr, allocSize, 0);
}

uint64_t TextureIOSurfacePlane(void *self, void *)
{
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto it = Renderer().handles.find(self);
    return (it != Renderer().handles.end()) ? it->second.iosurfacePlane : 0;
}

bool TextureIsShareable(void *self, void *)
{
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto it = Renderer().handles.find(self);
    return (it != Renderer().handles.end()) && it->second.iosurfaceId != 0;
}

static void *WrapTextureViewFacade(void *parentTex, uint64_t viewHandle,
    uint64_t relativeLevel, uint64_t relativeSlice)
{
    if (!viewHandle) return nullptr;
    void *facade = MakeFacade(FacadeKind::Texture, viewHandle);
    if (!facade) {
        hm_metal_objc_texture_release(viewHandle);
        return nullptr;
    }
    void *retainedParent = parentTex ? CallObject(parentTex, "retain") : nullptr;
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto it = Renderer().handles.find(facade);
    if (it != Renderer().handles.end()) {
        it->second.parentTexture = retainedParent;
        it->second.parentRelativeLevel = relativeLevel;
        it->second.parentRelativeSlice = relativeSlice;
        if (parentTex) {
            auto pit = Renderer().handles.find(parentTex);
            if (pit != Renderer().handles.end()) {
                it->second.geometry = pit->second.geometry;
            }
        }
    } else if (retainedParent) {
        CallVoid(retainedParent, "release");
    }
    return facade;
}

void *TextureNewViewPixelFormat(void *self, void *, uint64_t pixelFormat)
{
    if (!self) return nullptr;
    const uint64_t h = Handle(self);
    if (!h) return CallObject(self, "retain");
    uint64_t view = hm_metal_objc_texture_new_view(h, pixelFormat);
    if (!view) {
#if HM_CA_HAS_HILOG
        static std::atomic<uint32_t> sViewFailLogs {0};
        if (sViewFailLogs.fetch_add(1, std::memory_order_relaxed) < 16) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosMetalLayer",
                "TextureNewViewPixelFormat fmt=%{public}llu failed: %{public}s",
                (unsigned long long)pixelFormat, BridgeError().c_str());
        }
#endif
        return CallObject(self, "retain");
    }
    return WrapTextureViewFacade(self, view, 0, 0);
}

void *TextureNewViewRange(void *self, void *, uint64_t pixelFormat, uint64_t textureType,
    uint64_t lvlLoc, uint64_t lvlLen, uint64_t sliceLoc, uint64_t sliceLen)
{
    if (!self) return nullptr;
    const uint64_t h = Handle(self);
    if (!h) return CallObject(self, "retain");
    uint64_t view = hm_metal_objc_texture_new_view_range(
        h, pixelFormat, textureType, lvlLoc, lvlLen, sliceLoc, sliceLen);
    if (!view) {
#if HM_CA_HAS_HILOG
        static std::atomic<uint32_t> sViewRangeFailLogs {0};
        if (sViewRangeFailLogs.fetch_add(1, std::memory_order_relaxed) < 16) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosMetalLayer",
                "TextureNewViewRange fmt=%{public}llu type=%{public}llu lvl=%{public}llu+%{public}llu slice=%{public}llu+%{public}llu failed: %{public}s",
                (unsigned long long)pixelFormat, (unsigned long long)textureType,
                (unsigned long long)lvlLoc, (unsigned long long)lvlLen,
                (unsigned long long)sliceLoc, (unsigned long long)sliceLen,
                BridgeError().c_str());
        }
#endif
        return CallObject(self, "retain");
    }
    return WrapTextureViewFacade(self, view, lvlLoc, sliceLoc);
}

void *TextureNewViewSwizzle(void *self, void *, uint64_t pixelFormat, uint64_t textureType,
    uint64_t lvlLoc, uint64_t lvlLen, uint64_t sliceLoc, uint64_t sliceLen, uint32_t swizzle)
{
    if (!self) return nullptr;
    const uint64_t h = Handle(self);
    if (!h) return CallObject(self, "retain");
    uint64_t view = hm_metal_objc_texture_new_view_swizzle(
        h, pixelFormat, textureType, lvlLoc, lvlLen, sliceLoc, sliceLen, swizzle);
    if (!view) {
#if HM_CA_HAS_HILOG
        static std::atomic<uint32_t> sViewSwizFailLogs {0};
        if (sViewSwizFailLogs.fetch_add(1, std::memory_order_relaxed) < 16) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosMetalLayer",
                "TextureNewViewSwizzle fmt=%{public}llu type=%{public}llu swizzle=0x%{public}x failed: %{public}s",
                (unsigned long long)pixelFormat, (unsigned long long)textureType,
                swizzle, BridgeError().c_str());
        }
#endif
        return CallObject(self, "retain");
    }
    return WrapTextureViewFacade(self, view, lvlLoc, sliceLoc);
}

void *TextureParentTexture(void *self, void *)
{
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto it = Renderer().handles.find(self);
    return (it != Renderer().handles.end()) ? it->second.parentTexture : nullptr;
}

void *TextureBuffer(void *self, void *)
{
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto it = Renderer().handles.find(self);
    return (it != Renderer().handles.end()) ? it->second.parentBuffer : nullptr;
}

void *TextureRootResource(void *self, void *)
{
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto it = Renderer().handles.find(self);
    if (it == Renderer().handles.end()) return nullptr;
    if (it->second.parentBuffer) return it->second.parentBuffer;
    return it->second.parentTexture;
}

uint64_t TextureParentRelativeLevel(void *self, void *)
{
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto it = Renderer().handles.find(self);
    return (it != Renderer().handles.end()) ? it->second.parentRelativeLevel : 0;
}

uint64_t TextureParentRelativeSlice(void *self, void *)
{
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto it = Renderer().handles.find(self);
    return (it != Renderer().handles.end()) ? it->second.parentRelativeSlice : 0;
}

uint64_t TextureBufferOffset(void *self, void *)
{
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto it = Renderer().handles.find(self);
    return (it != Renderer().handles.end()) ? it->second.bufferOffset : 0;
}

uint64_t TextureBufferBytesPerRow(void *self, void *)
{
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto it = Renderer().handles.find(self);
    return (it != Renderer().handles.end()) ? it->second.bufferBytesPerRow : 0;
}

uint32_t TextureSwizzle(void *self, void *)
{
    const uint64_t h = Handle(self);
    return h ? hm_metal_objc_texture_swizzle(h) : kDefaultTextureSwizzle;
}

void *DepthLabel(void *, void *)
{
    Log("INFO", "DepthLabel");
    const char name[] = "Harmonios default depth state";
    return CallObjects(GetClass("NSString"), "stringWithUTF8String:", const_cast<char *>(name));
}
void *DepthDevice(void *, void *) { Log("INFO", "DepthDevice"); return Renderer().defaultDevice; }
uint64_t DepthCompare(void *, void *) { Log("INFO", "DepthCompare"); return 1; }
bool DepthWrite(void *, void *) { Log("INFO", "DepthWrite"); return true; }
bool DepthReadsDepth(void *, void *) { return true; }
bool DepthReadsStencil(void *, void *) { return false; }
bool DepthWritesDepth(void *, void *) { return true; }
bool DepthWritesStencil(void *, void *) { return false; }
uint64_t DepthUniqueIdentifier(void *, void *) { return 1; }
uint64_t DepthResourceIndex(void *, void *) { return 0; }
uint64_t DepthHash(void *, void *) { return 1; }
struct DepthResourceID { uint64_t value; };
DepthResourceID DepthGpuResourceID(void *, void *) { return {1}; }

void *DeviceNewDepthStencil(void *self, void *, void *descriptor)
{
    HmMetalDepthStencilInfo info {};
    info.depth_compare_function = 7; // MTLCompareFunctionAlways
    info.depth_write_enabled = 0;
    if (descriptor) {
        info.depth_compare_function = CallUint(descriptor, "depthCompareFunction");
        info.depth_write_enabled = CallBool(descriptor, "isDepthWriteEnabled") ? 1 : 0;
        auto fillStencil = [](void *s, HmMetalStencilInfo &out) {
            out.compare_function = CallUint(s, "stencilCompareFunction");
            out.stencil_failure_operation = CallUint(s, "stencilFailureOperation");
            out.depth_failure_operation = CallUint(s, "depthFailureOperation");
            out.depth_stencil_pass_operation = CallUint(s, "depthStencilPassOperation");
            out.read_mask = static_cast<uint32_t>(CallUint(s, "readMask"));
            out.write_mask = static_cast<uint32_t>(CallUint(s, "writeMask"));
        };
        if (void *front = CallObject(descriptor, "frontFaceStencil")) {
            info.has_front_stencil = 1;
            fillStencil(front, info.front_stencil);
        }
        if (void *back = CallObject(descriptor, "backFaceStencil")) {
            info.has_back_stencil = 1;
            fillStencil(back, info.back_stencil);
        }
    }
    uint64_t state = hm_metal_objc_device_new_depth_stencil_state(Handle(self), &info);
    if (!state) {
        t_facadeError = BridgeError();
        Log("ERROR", "newDepthStencilStateWithDescriptor: " + t_facadeError);
        return nullptr;
    }
    return MakeFacade(FacadeKind::DepthStencil, state, self);
}

void *DeviceNewQueue(void *self, void *)
{
    const uint64_t devHandle = Handle(self);
    uint64_t queue = hm_metal_objc_device_new_command_queue(devHandle);
#if HM_CA_HAS_HILOG
    if (hm::probe::CurrentSession().fullSimulatorProcess.load(std::memory_order_relaxed)) {
        static std::atomic<uint32_t> sQueueLogs {0};
        if (sQueueLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMetalLayer",
                "DeviceNewQueue pid=%{public}llu dev=%{public}llu q=%{public}llu",
                (unsigned long long)hm::probe::CurrentSession().logicalPid,
                (unsigned long long)devHandle, (unsigned long long)queue);
        }
    }
#endif
    if (!queue) {
        t_facadeError = BridgeError();
        Log("ERROR", "newCommandQueue: " + t_facadeError);
        return nullptr;
    }
    hm_harmony_surface_set_shared_device(devHandle, queue);
    return MakeFacade(FacadeKind::Queue, queue, self);
}

void *DeviceNewQueueMaxCount(void *self, void *, uint64_t)
{
    return DeviceNewQueue(self, nullptr);
}

void *DeviceNewQueueDescriptor(void *self, void *, void *)
{
    return DeviceNewQueue(self, nullptr);
}

std::vector<uint8_t> ReadFileBytes(const char *path)
{
    std::string actual = path ? path : "";
#if !defined(__APPLE__)
    // Guest frameworks resolve against the simulator ios-root first, then the shared
    // application sysroot that every module's AppRunner stages into.
    const bool isGuestAbsolute =
        actual.rfind("/System/", 0) == 0 ||
        actual.rfind("/Applications/", 0) == 0 ||
        actual.rfind("/usr/", 0) == 0 ||
        actual.rfind("/Library/", 0) == 0;
    if (isGuestAbsolute) {
        const char *const envRoots[] = {
            std::getenv("HM_SIM_IOS_ROOT"),
            "/data/storage/el2/base/files/ios-root",
            std::getenv("HM_SYSROOT"),
            "/data/storage/el2/base/files/sysroot",
            "/data/storage/el2/base/haps/harmonios/files/sysroot",
        };
        for (const char *root : envRoots) {
            if (!root || !root[0]) continue;
            const std::string candidate = std::string(root) + actual;
            if (access(candidate.c_str(), R_OK) == 0) {
                actual = candidate;
                break;
            }
        }
    }
#endif
    std::ifstream file(actual, std::ios::binary | std::ios::ate);
    if (!file) return {};
    const auto endPos = file.tellg();
    if (endPos <= 0) return {};
    const size_t fileSize = static_cast<size_t>(endPos);
    file.seekg(0, std::ios::beg);
    std::vector<uint8_t> bytes(fileSize);
    if (!file.read(reinterpret_cast<char *>(bytes.data()), static_cast<std::streamsize>(fileSize))) {
        return {};
    }
    if (bytes.size() >= 8 && std::memcmp(bytes.data(), "\xca\xfe\xba\xbe", 4) == 0) {
        auto bigEndian32 = [&](size_t offset) {
            return (uint32_t(bytes[offset]) << 24) | (uint32_t(bytes[offset + 1]) << 16) |
                (uint32_t(bytes[offset + 2]) << 8) | uint32_t(bytes[offset + 3]);
        };
        const uint32_t architectures = bigEndian32(4);
        if (architectures <= 64 && bytes.size() >= 8 + static_cast<size_t>(architectures) * 20) {
            for (uint32_t index = 0; index < architectures; ++index) {
                const size_t entry = 8 + static_cast<size_t>(index) * 20;
                const uint32_t offset = bigEndian32(entry + 8);
                const uint32_t size = bigEndian32(entry + 12);
                if (offset <= bytes.size() && size <= bytes.size() - offset && size >= 4 &&
                    std::memcmp(bytes.data() + offset, "MTLB", 4) == 0) {
                    return std::vector<uint8_t>(bytes.begin() + offset, bytes.begin() + offset + size);
                }
            }
        }
    }
    if (bytes.size() >= 4 && std::memcmp(bytes.data(), "MTLB", 4) != 0) {
        const size_t limit = std::min<size_t>(bytes.size(), 64);
        for (size_t offset = 0; offset + 4 <= limit; ++offset) {
            if (std::memcmp(bytes.data() + offset, "MTLB", 4) == 0) {
                return std::vector<uint8_t>(bytes.begin() + offset, bytes.end());
            }
        }
    }
    return bytes;
}

static const char *ExtractPathFromUrlOrString(void *urlOrStr)
{
    if (!urlOrStr) return nullptr;
    if (Lookup(urlOrStr, "fileSystemRepresentation")) {
        if (const char *fs = reinterpret_cast<const char *>(CallObject(urlOrStr, "fileSystemRepresentation"))) {
            return fs;
        }
    }
    if (Lookup(urlOrStr, "UTF8String")) {
        if (const char *utf8 = reinterpret_cast<const char *>(CallObject(urlOrStr, "UTF8String"))) {
            return utf8;
        }
    }
    if (Lookup(urlOrStr, "path")) {
        void *pathObj = CallObject(urlOrStr, "path");
        if (pathObj && Lookup(pathObj, "UTF8String")) {
            return reinterpret_cast<const char *>(CallObject(pathObj, "UTF8String"));
        }
    }
    return nullptr;
}

void *DeviceNewLibraryURL(void *self, void *, void *url, void **outError)
{
    if (outError) *outError = nullptr;
    const char *path = ExtractPathFromUrlOrString(url);
    if (!path || !path[0]) {
        if (outError) *outError = MakeMetalNSError("MTLLibraryErrorDomain", 1);
        return nullptr;
    }
    const auto bytes = ReadFileBytes(path);
    if (bytes.empty()) {
        Log("ERROR", std::string("library file is empty or missing: ") + path);
#if HM_CA_HAS_HILOG
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
            "DeviceNewLibraryURL missing/empty: %{public}s", path);
#endif
        if (outError) *outError = MakeMetalNSError("MTLLibraryErrorDomain", 1);
        return nullptr;
    }
    uint64_t library = hm_metal_objc_device_new_library_with_data(Handle(self), bytes.data(), bytes.size());
    if (!library) {
        const std::string err = BridgeError();
        Log("ERROR", std::string("newLibraryWithData failed: ") + path + ": " + err);
#if HM_CA_HAS_HILOG
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosCARenderer",
            "DeviceNewLibraryURL failed path=%{public}s bytes=%{public}zu err=%{public}s",
            path, bytes.size(), err.c_str());
#endif
        if (outError) *outError = MakeMetalNSError("MTLLibraryErrorDomain", 1);
        return nullptr;
    }
    Log("INFO", std::string("library loaded: ") + path + " bytes=" + std::to_string(bytes.size()));
#if HM_CA_HAS_HILOG
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCARenderer",
        "DeviceNewLibraryURL loaded path=%{public}s bytes=%{public}zu handle=%{public}llu",
        path, bytes.size(), static_cast<unsigned long long>(library));
#endif
    return MakeFacade(FacadeKind::Library, library, self);
}

void *DeviceNewLibraryURLOptions(void *self, void *sel, void *url, void *, void **outError)
{
    return DeviceNewLibraryURL(self, sel, url, outError);
}

void *DeviceNewLibraryData(void *self, void *, void *data, void **outError)
{
    if (outError) *outError = nullptr;
    if (!data) return nullptr;
    const void *bytes = nullptr;
    uint64_t length = 0;
    void *mappedDispatchData = nullptr;
    if (Lookup(data, "bytes") && Lookup(data, "length")) {
        bytes = CallObject(data, "bytes");
        length = CallUint(data, "length");
    }
    if ((!bytes || !length) && Renderer().runtime.dlsym) {
        using DispatchDataCreateMap = void *(*)(void *, const void **, size_t *);
        void *const rtlDDefault = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
        auto mapFn = CodePointer<DispatchDataCreateMap>(reinterpret_cast<uint64_t>(
            Renderer().runtime.dlsym(rtlDDefault, "dispatch_data_create_map")));
        if (mapFn) {
            const void *buf = nullptr;
            size_t sz = 0;
            mappedDispatchData = mapFn(data, &buf, &sz);
            if (buf && sz) {
                bytes = buf;
                length = sz;
            }
        }
    }
    uint64_t library = (bytes && length)
        ? hm_metal_objc_device_new_library_with_data(Handle(self),
            reinterpret_cast<const uint8_t *>(bytes), static_cast<size_t>(length))
        : 0;
    if (mappedDispatchData) CallVoid(mappedDispatchData, "release");
    if (!library) {
        const std::string errStr = (!bytes || !length)
            ? "empty dispatch_data/NSData"
            : BridgeError();
        Log("ERROR", "DeviceNewLibraryData failed (len=" + std::to_string(length) + "): " + errStr);
        if (outError) {
            void *nsErrorCls = GetClass("NSError");
            void *nsStringCls = GetClass("NSString");
            void *nsDictCls = GetClass("NSDictionary");
            if (nsErrorCls && nsStringCls && nsDictCls) {
                void *domain = CallObjects(nsStringCls, "stringWithUTF8String:",
                    const_cast<char *>("MTLLibraryErrorDomain"));
                void *descKey = CallObjects(nsStringCls, "stringWithUTF8String:",
                    const_cast<char *>("NSLocalizedDescription"));
                void *descVal = CallObjects(nsStringCls, "stringWithUTF8String:",
                    const_cast<char *>(errStr.empty() ? "Unsupported metallib" : errStr.c_str()));
                void *info = (descKey && descVal)
                    ? CallObjects(nsDictCls, "dictionaryWithObject:forKey:", descVal, descKey)
                    : nullptr;
                using ErrorWithDomain = void *(*)(void *, void *, void *, int64_t, void *);
                if (void *imp = Lookup(nsErrorCls, "errorWithDomain:code:userInfo:")) {
                    *outError = CodePointer<ErrorWithDomain>(reinterpret_cast<uint64_t>(imp))(
                        nsErrorCls, Selector("errorWithDomain:code:userInfo:"), domain, 1, info);
                }
            }
        }
        return nullptr;
    }
    Log("INFO", "DeviceNewLibraryData loaded len=" + std::to_string(length));
    return MakeFacade(FacadeKind::Library, library, self);
}

void *DeviceNewDefaultLibrary(void *self, void *)
{
#if defined(__APPLE__)
    const char path[] = "/System/Library/Frameworks/QuartzCore.framework/Resources/default.metallib";
#else
    const char path[] = "/System/Library/Frameworks/QuartzCore.framework/default.metallib";
#endif
    void *url = CallObjects(GetClass("NSString"), "stringWithUTF8String:", const_cast<char *>(path));
    return DeviceNewLibraryURL(self, nullptr, url, nullptr);
}

void *DeviceNewDefaultLibraryWithBundle(void *self, void *, void *bundle, void **outError)
{
    if (outError) *outError = nullptr;
    if (!bundle) {
        return DeviceNewDefaultLibrary(self, nullptr);
    }
    void *nsStringCls = GetClass("NSString");
    void *resName = nsStringCls
        ? CallObjects(nsStringCls, "stringWithUTF8String:", const_cast<char *>("default"))
        : nullptr;
    void *resExt = nsStringCls
        ? CallObjects(nsStringCls, "stringWithUTF8String:", const_cast<char *>("metallib"))
        : nullptr;
    if (resName && resExt) {
        void *resUrl = Lookup(bundle, "URLForResource:withExtension:")
            ? CallObjects(bundle, "URLForResource:withExtension:", resName, resExt)
            : nullptr;
        if (resUrl) {
            if (void *lib = DeviceNewLibraryURL(self, nullptr, resUrl, outError)) {
                return lib;
            }
        }
        void *resPath = Lookup(bundle, "pathForResource:ofType:")
            ? CallObjects(bundle, "pathForResource:ofType:", resName, resExt)
            : nullptr;
        if (resPath) {
            if (void *lib = DeviceNewLibraryURL(self, nullptr, resPath, outError)) {
                return lib;
            }
        }
    }
    std::string bundleDesc = "(unknown)";
    if (Lookup(bundle, "bundlePath")) {
        void *bpObj = CallObject(bundle, "bundlePath");
        const char *bp = bpObj && Lookup(bpObj, "UTF8String")
            ? reinterpret_cast<const char *>(CallObject(bpObj, "UTF8String"))
            : nullptr;
        if (bp && bp[0]) {
            bundleDesc = bp;
            const std::string candidates[2] = {
                bundleDesc + "/default.metallib",
                bundleDesc + "/Resources/default.metallib",
            };
            for (const std::string &cand : candidates) {
                if (!nsStringCls) break;
                void *candStr = CallObjects(nsStringCls, "stringWithUTF8String:",
                    const_cast<char *>(cand.c_str()));
                if (candStr) {
                    if (void *lib = DeviceNewLibraryURL(self, nullptr, candStr, outError)) {
                        return lib;
                    }
                }
            }
        }
    }
    Log("WARN", "DeviceNewDefaultLibraryWithBundle failed for bundle: " + bundleDesc);
#if HM_CA_HAS_HILOG
    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
        "DeviceNewDefaultLibraryWithBundle failed bundle=%{public}s", bundleDesc.c_str());
#endif
    if (outError && !*outError) *outError = MakeMetalNSError("MTLLibraryErrorDomain", 1);
    return nullptr;
}

void *DeviceNewRenderPipeline(void *self, void *, void *descriptor, void **)
{
    Log("INFO", "DeviceNewRenderPipeline: entry");
    void *vertex = CallObject(descriptor, "vertexFunction");
    void *fragment = CallObject(descriptor, "fragmentFunction");
    void *attachments = CallObject(descriptor, "colorAttachments");
    if (!vertex || !attachments) {
        t_facadeError = "render pipeline requires vertex function and color descriptors";
        Log("ERROR", t_facadeError);
        return nullptr;
    }
    std::array<HmMetalColorAttachmentInfo, 8> colors {};
    for (uint64_t index = 0; index < colors.size(); ++index) {
        void *attachment = CallObjects(attachments, "objectAtIndexedSubscript:", reinterpret_cast<void *>(index));
        const auto format = attachment ? CallUint(attachment, "pixelFormat") : 0;
        if (!format) continue;
        colors[index] = {
            format, static_cast<uint64_t>(CallBool(attachment, "isBlendingEnabled")),
            CallUint(attachment, "sourceRGBBlendFactor"),
            CallUint(attachment, "destinationRGBBlendFactor"),
            CallUint(attachment, "rgbBlendOperation"),
            CallUint(attachment, "sourceAlphaBlendFactor"),
            CallUint(attachment, "destinationAlphaBlendFactor"),
            CallUint(attachment, "alphaBlendOperation"),
            CallUint(attachment, "writeMask"),
        };
    }
    Log("INFO", "DeviceNewRenderPipeline: blend descriptor read");
    std::vector<HmMetalVertexAttributeInfo> vertexAttributes;
    std::vector<HmMetalVertexLayoutInfo> vertexLayouts;
    std::set<uint64_t> usedBuffers;
    void *vertexDescriptor = CallObject(descriptor, "vertexDescriptor");
    void *attributeDescriptors = vertexDescriptor ? CallObject(vertexDescriptor, "attributes") : nullptr;
    void *layoutDescriptors = vertexDescriptor ? CallObject(vertexDescriptor, "layouts") : nullptr;
    for (uint64_t index = 0; attributeDescriptors && index < 31; ++index) {
        void *attribute = CallObjects(attributeDescriptors, "objectAtIndexedSubscript:",
            reinterpret_cast<void *>(index));
        const uint64_t format = attribute ? CallUint(attribute, "format") : 0;
        if (!format) continue;
        const uint64_t buffer = CallUint(attribute, "bufferIndex");
        const auto offset = CallUint(attribute, "offset");
        Log("INFO", "vertex attribute index=" + std::to_string(index) + " format=" +
            std::to_string(format) + " buffer=" + std::to_string(buffer) + " offset=" + std::to_string(offset));
        vertexAttributes.push_back({index, format, offset, buffer});
        usedBuffers.insert(buffer);
    }
    for (uint64_t buffer : usedBuffers) {
        void *layout = layoutDescriptors ? CallObjects(layoutDescriptors,
            "objectAtIndexedSubscript:", reinterpret_cast<void *>(buffer)) : nullptr;
        if (!layout) {
            t_facadeError = "vertex attribute references a missing buffer layout";
            Log("ERROR", t_facadeError);
            return nullptr;
        }
        vertexLayouts.push_back({buffer, CallUint(layout, "stride"),
            CallUint(layout, "stepFunction"), CallUint(layout, "stepRate")});
    }
    Log("INFO", "DeviceNewRenderPipeline: vertex attributes=" +
        std::to_string(vertexAttributes.size()) + " layouts=" + std::to_string(vertexLayouts.size()));
    const auto &info = colors[0];
    const uint64_t rasterSamples = CallUint(descriptor, "rasterSampleCount");
    const uint64_t depthFormat = CallUint(descriptor, "depthAttachmentPixelFormat");
    const uint64_t stencilFormat = CallUint(descriptor, "stencilAttachmentPixelFormat");
    Log("INFO", "render pipeline colorFormat=" + std::to_string(info.pixel_format) +
        " blend=" + std::to_string(info.blending_enabled) +
        " rgb=" + std::to_string(info.source_rgb_blend_factor) + '/' +
        std::to_string(info.destination_rgb_blend_factor) + '/' + std::to_string(info.rgb_blend_operation) +
        " alpha=" + std::to_string(info.source_alpha_blend_factor) + '/' +
        std::to_string(info.destination_alpha_blend_factor) + '/' + std::to_string(info.alpha_blend_operation) +
        " writeMask=" + std::to_string(info.write_mask) +
        " rasterSamples=" + std::to_string(rasterSamples) +
        " depthFormat=" + std::to_string(depthFormat) +
        " stencilFormat=" + std::to_string(stencilFormat));
    uint64_t pipeline = hm_metal_objc_device_new_render_pipeline_ex(
        Handle(self), Handle(vertex), fragment ? Handle(fragment) : 0, colors.data(),
        vertexAttributes.empty() ? nullptr : vertexAttributes.data(), vertexAttributes.size(),
        vertexLayouts.empty() ? nullptr : vertexLayouts.data(), vertexLayouts.size(),
        depthFormat, stencilFormat, rasterSamples ? rasterSamples : 1);
    if (!pipeline) {
        t_facadeError = BridgeError();
        Log("ERROR", "CA_FETCH_AUDIT failed fragment=" + std::to_string(fragment ? Handle(fragment) : 0));
        Log("ERROR", "newRenderPipelineStateWithDescriptor: " + t_facadeError);
#if HM_CA_HAS_HILOG
        static std::atomic<unsigned> psoFailLogs {0};
        if (psoFailLogs.fetch_add(1, std::memory_order_relaxed) < 32) {
            char vname[64] {}, fname[64] {};
            hm_metal_objc_function_name(Handle(vertex), vname, sizeof(vname));
            if (fragment) hm_metal_objc_function_name(Handle(fragment), fname, sizeof(fname));
            std::string attrSummary;
            for (size_t ai = 0; ai < std::min<size_t>(vertexAttributes.size(), 6); ++ai) {
                const auto &a = vertexAttributes[ai];
                attrSummary += " [" + std::to_string(a.index) + ":fmt=" + std::to_string(a.format) +
                    ",off=" + std::to_string(a.offset) + ",buf=" + std::to_string(a.buffer_index) + "]";
            }
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosMetalLayer",
                "MTLDevice newRenderPipeline failed: %{public}s vs=%{public}s fs=%{public}s colorFmt=%{public}llu depthFmt=%{public}llu stencilFmt=%{public}llu samples=%{public}llu vdesc=%{public}p attrs=%{public}zu%{public}s",
                t_facadeError.c_str(), vname, fname, (unsigned long long)info.pixel_format,
                (unsigned long long)depthFormat, (unsigned long long)stencilFormat,
                (unsigned long long)rasterSamples, vertexDescriptor,
                vertexAttributes.size(), attrSummary.c_str());
        }
#endif
        return nullptr;
    }
#if HM_CA_HAS_HILOG
    {
        static std::atomic<unsigned> psoOkLogs {0};
        if (psoOkLogs.fetch_add(1, std::memory_order_relaxed) < 16) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMetalLayer",
                "MTLDevice newRenderPipeline ok handle=%{public}llu colorFmt=%{public}llu depthFmt=%{public}llu attrs=%{public}zu",
                (unsigned long long)pipeline, (unsigned long long)info.pixel_format,
                (unsigned long long)depthFormat, vertexAttributes.size());
        }
    }
#endif
    auto *facade = MakeFacade(FacadeKind::Pipeline, pipeline);
#ifdef HM_CA_SNAPSHOT_CANDIDATE
    if (facade) {
        char name[128] {};
        const bool named = fragment && !hm_metal_objc_function_name(Handle(fragment), name, sizeof(name));
        const bool snapshot = named && std::strcmp(name, "hm_ca_fetch_snapshot") == 0;
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        auto &entry = Renderer().handles.at(facade);
        entry.auditPositions = std::any_of(vertexLayouts.begin(), vertexLayouts.end(), [](const auto &l) {
            return l.buffer_index == 1 && l.stride == 48 && l.step_function == 1;
        }) && std::any_of(vertexAttributes.begin(), vertexAttributes.end(), [](const auto &a) {
            return a.index == 0 && a.buffer_index == 1 && a.offset == 0 && a.format == 31;
        });
        entry.snapshotPipeline = snapshot;
        if (snapshot || entry.auditPositions) {
            gAnySnapshotOrAuditPipeline.store(true, std::memory_order_release);
        }
        if (named) std::memcpy(entry.auditPipelineName.data(), name, sizeof(name));
    }
#endif
    return facade;
}

void *DeviceNewSampler(void *self, void *, void *descriptor)
{
    if (!descriptor) return nullptr;
    HmMetalSamplerInfo info {};
    info.min_filter = CallUint(descriptor, "minFilter");
    info.mag_filter = CallUint(descriptor, "magFilter");
    info.mip_filter = CallUint(descriptor, "mipFilter");
    info.s_address_mode = CallUint(descriptor, "sAddressMode");
    info.t_address_mode = CallUint(descriptor, "tAddressMode");
    info.r_address_mode = CallUint(descriptor, "rAddressMode");
    info.border_color = CallUint(descriptor, "borderColor");
    info.normalized_coordinates = CallBool(descriptor, "normalizedCoordinates");
    info.max_anisotropy = CallUint(descriptor, "maxAnisotropy");
    info.compare_function = CallUint(descriptor, "compareFunction");
    info.reduction_mode = CallUint(descriptor, "reductionMode");
    info.support_argument_buffers = CallBool(descriptor, "supportArgumentBuffers");
    info.lod_average = CallBool(descriptor, "lodAverage");
    info.lod_min_clamp = CallFloat(descriptor, "lodMinClamp");
    info.lod_max_clamp = CallFloat(descriptor, "lodMaxClamp");
    uint64_t sampler = hm_metal_objc_device_new_sampler(Handle(self), &info);
    if (!sampler) {
        t_facadeError = BridgeError();
        Log("ERROR", "newSamplerStateWithDescriptor: " + t_facadeError);
        return nullptr;
    }
    Log("INFO", "real sampler state created from MTLSamplerDescriptor");
    return MakeFacade(FacadeKind::Sampler, sampler, self);
}

void *SamplerDevice(void *, void *) { return Renderer().defaultDevice; }
void *SamplerLabel(void *, void *)
{
    const char label[] = "Harmonios sampler state";
    return CallObjects(GetClass("NSString"), "stringWithUTF8String:", const_cast<char *>(label));
}

void *LibraryNewFunction(void *self, void *, void *name)
{
    const char *entry = name ? reinterpret_cast<const char *>(CallObject(name, "UTF8String")) : nullptr;
    if (!entry) return nullptr;
    uint64_t function = hm_metal_objc_library_new_function(Handle(self), entry);
    return function ? MakeFacade(FacadeKind::Function, function, self) : nullptr;
}

void *LibraryNewFunctionDescriptor(void *self, void *, void *descriptor, void *archive, void **error)
{
    if (error) *error = nullptr;
    void *nameObject = descriptor ? CallObject(descriptor, "name") : nullptr;
    const char *name = nameObject ? reinterpret_cast<const char *>(CallObject(nameObject, "UTF8String")) : nullptr;
    if (!name) {
        t_facadeError = "function descriptor has no name";
        Log("ERROR", t_facadeError);
        if (error) *error = MakeMetalNSError("MTLLibraryErrorDomain", 1);
        return nullptr;
    }
    uint64_t reflection = hm_metal_objc_library_new_function(Handle(self), name);
    if (!reflection) {
        t_facadeError = BridgeError();
        Log("ERROR", "function descriptor reflection base: " + t_facadeError);
        if (error) *error = MakeMetalNSError("MTLLibraryErrorDomain", 1);
        return nullptr;
    }
    void *base = MakeFacade(FacadeKind::Function, reflection, self);
    if (!base) {
        if (error) *error = MakeMetalNSError("MTLLibraryErrorDomain", 1);
        return nullptr;
    }
    void *specialized = FunctionNewSpecialized(base, nullptr, descriptor, archive, nullptr, error);
    CallVoid(base, "release");
    return specialized;
}

void *LibraryNewFunctionDescriptorNoArchive(void *self, void *, void *descriptor, void **error)
{
    return LibraryNewFunctionDescriptor(self, nullptr, descriptor, nullptr, error);
}

uint64_t FunctionType(void *self, void *)
{
    return hm_metal_objc_function_type(Handle(self));
}

void *FunctionName(void *self, void *)
{
    char name[1024] {};
    if (hm_metal_objc_function_name(Handle(self), name, sizeof(name)) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "function name: " + t_facadeError);
        return nullptr;
    }
    return CallObjects(GetClass("NSString"), "stringWithUTF8String:", name);
}

void *FunctionVertexAttributes(void *self, void *)
{
    const uint64_t fnHandle = Handle(self);
    if (!fnHandle || !EnsureReflectionClasses()) return nullptr;
    const size_t total = hm_metal_objc_function_vertex_attributes(fnHandle, nullptr, 0);
    if (total == 0) return nullptr;
    std::vector<HmMetalVertexAttrReflection> attrs(total);
    const size_t written = hm_metal_objc_function_vertex_attributes(fnHandle, attrs.data(), attrs.size());
    auto &store = ReflStore();
    std::vector<void *> objs;
    objs.reserve(written);
    for (size_t i = 0; i < written; ++i) {
        const auto &a = attrs[i];
        void *obj = CallObject(CallObject(store.clsVertexAttr, "alloc"), "init");
        if (!obj) continue;
        ReflectionVertexAttrData d {};
        d.name = MakeRetainedNSString(a.name);
        d.attributeIndex = a.attribute_index;
        d.attributeType = a.attribute_type;
        d.active = a.active != 0;
        d.patchData = a.patch_data != 0;
        d.patchControlPointData = a.patch_control_point_data != 0;
        {
            std::lock_guard<std::mutex> lock(store.mutex);
            store.vertexAttrs.emplace(obj, d);
        }
        objs.push_back(obj);
    }
#if HM_CA_HAS_HILOG
    static std::atomic<unsigned> attrLogs {0};
    if (attrLogs.fetch_add(1, std::memory_order_relaxed) < 16) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMetalLayer",
            "MTLFunction vertexAttributes count=%{public}zu first=%{public}s(idx=%{public}llu,type=%{public}llu)",
            written, written > 0 ? attrs[0].name : "",
            written > 0 ? (unsigned long long)attrs[0].attribute_index : 0ULL,
            written > 0 ? (unsigned long long)attrs[0].attribute_type : 0ULL);
    }
#endif
    void *arr = CallObjects(GetClass("NSArray"), "arrayWithObjects:count:",
        objs.data(), reinterpret_cast<void *>(objs.size()));
    for (void *o : objs) CallVoid(o, "release");
    return arr;
}

size_t FunctionConstantSize(uint64_t type)
{
    if (type >= 3 && type <= 15) {
        constexpr size_t sizes[] = {4, 8, 12, 16, 16, 24, 32, 24, 36, 48, 32, 48, 64};
        return sizes[type - 3];
    }
    if (type >= 16 && type <= 28) {
        constexpr size_t sizes[] = {2, 4, 6, 8, 8, 12, 16, 12, 18, 24, 16, 24, 32};
        return sizes[type - 16];
    }
    if ((type >= 29 && type <= 36) || (type >= 81 && type <= 88)) {
        const uint64_t component = type >= 81 ? 8 : 4;
        const uint64_t first = type >= 81 ? 81 : 29;
        const uint64_t group = (type - first) % 4;
        return static_cast<size_t>(component * (group + 1));
    }
    if (type >= 37 && type <= 56) {
        const uint64_t component = type >= 37 && type <= 44 ? 2 : 1;
        const uint64_t group = (type - 37) % 4;
        return static_cast<size_t>(component * (group + 1));
    }
    if (type >= 121 && type <= 124) return static_cast<size_t>(2 * (type - 120));
    return 0;
}

void *FunctionNewSpecialized(void *self, void *, void *descriptor, void *archive,
    void *cache, void **error)
{
    if (error) *error = nullptr;
    (void)archive;
    (void)cache;
#if defined(HM_CA_APPLE_SPECIALIZATION_PROBE)
    extern void *(*g_probeFunctionProvider)(void *);
    if (g_probeFunctionProvider && descriptor && !archive && !cache)
        return g_probeFunctionProvider(descriptor);
#endif
    if (!descriptor) {
        t_facadeError = "specialized function requires a descriptor";
        Log("ERROR", t_facadeError);
        if (error) *error = MakeMetalNSError("MTLLibraryErrorDomain", 1);
        return nullptr;
    }
    void *library = Parent(self);
    void *nameObject = CallObject(descriptor, "name");
    const char *name = nameObject ? reinterpret_cast<const char *>(CallObject(nameObject, "UTF8String")) : nullptr;
    if (!library || Kind(library) != FacadeKind::Library || !name) {
        t_facadeError = "specialized function has no real library or descriptor name";
        Log("ERROR", t_facadeError);
        if (error) *error = MakeMetalNSError("MTLLibraryErrorDomain", 1);
        return nullptr;
    }
    void *constantValues = CallObject(descriptor, "constantValues");
    std::vector<HmMetalFunctionConstantValue> constants;
    std::vector<std::string> constantNames;
    void *namedArray = nullptr;
    void *indexedArray = nullptr;
#ifdef HM_CA_SNAPSHOT_CANDIDATE
    const bool usesColorAttachment = std::strcmp(name, "fixed_frag_lph_cpf") == 0 && constantValues;
    bool snapshotMatch = usesColorAttachment;
#ifdef HM_CA_SNAPSHOT_SECONDARY
    bool secondaryMatch = usesColorAttachment;
#endif
#ifdef HM_CA_SNAPSHOT_TERTIARY
    bool tertiaryMatch = usesColorAttachment;
#endif
#ifdef HM_CA_SNAPSHOT_ORDINARY
    bool ordinaryMatch = usesColorAttachment;
#endif
#ifdef HM_CA_SNAPSHOT_VIBRANT_OPAQUE
    bool vibrantBgraOpaqueMatch = usesColorAttachment;
    bool vibrantAlphaOpaqueMatch = usesColorAttachment;
#endif
#endif
    if (constantValues) {
        namedArray = CallObject(constantValues, "newNamedConstantArray");
        indexedArray = CallObject(constantValues, "newIndexedConstantArray");
        if (!namedArray || !indexedArray) {
            if (namedArray) CallVoid(namedArray, "release");
            if (indexedArray) CallVoid(indexedArray, "release");
            t_facadeError = "could not read the real function constant arrays";
            Log("ERROR", t_facadeError);
            if (error) *error = MakeMetalNSError("MTLLibraryErrorDomain", 1);
            return nullptr;
        }
        static const uint8_t zeroes[64] {};
        const uint64_t declared = hm_metal_objc_function_constant_count(Handle(self));
#ifdef HM_CA_SNAPSHOT_CANDIDATE
        snapshotMatch &= declared == std::size(kSnapshotConstants);
#ifdef HM_CA_SNAPSHOT_SECONDARY
        secondaryMatch &= declared == std::size(secondarySnapshot::kSnapshotConstants);
#endif
#ifdef HM_CA_SNAPSHOT_TERTIARY
        tertiaryMatch &= declared == std::size(tertiarySnapshot::kSnapshotConstants);
#endif
#ifdef HM_CA_SNAPSHOT_ORDINARY
        ordinaryMatch &= declared == std::size(ordinarySnapshot::kSnapshotConstants);
#endif
#ifdef HM_CA_SNAPSHOT_VIBRANT_OPAQUE
        vibrantBgraOpaqueMatch &= declared == std::size(vibrantBgraOpaqueSnapshot::kSnapshotConstants);
        vibrantAlphaOpaqueMatch &= declared == std::size(vibrantAlphaOpaqueSnapshot::kSnapshotConstants);
#endif
#endif
        const char *reflectionError = hm_metal_objc_last_error();
        if (reflectionError && *reflectionError) {
            CallVoid(namedArray, "release");
            CallVoid(indexedArray, "release");
            t_facadeError = reflectionError;
            Log("ERROR", "function constant reflection: " + t_facadeError);
            if (error) *error = MakeMetalNSError("MTLLibraryErrorDomain", 1);
            return nullptr;
        }
        constantNames.reserve(declared);
        constants.reserve(declared);
        const uint64_t namedCount = CallUint(namedArray, "count");
        const uint64_t indexedCount = CallUint(indexedArray, "count");
        std::unordered_map<std::string, void *> namedEntries;
        std::unordered_map<uint64_t, void *> indexedEntries;
        namedEntries.reserve(namedCount);
        indexedEntries.reserve(indexedCount);
        for (uint64_t candidate = 0; candidate < indexedCount; ++candidate) {
            void *entry = CallObjects(indexedArray, "objectAtIndexedSubscript:",
                reinterpret_cast<void *>(candidate));
            if (entry) indexedEntries.try_emplace(CallUint(entry, "index"), entry);
        }
        for (uint64_t candidate = 0; candidate < namedCount; ++candidate) {
            void *entry = CallObjects(namedArray, "objectAtIndexedSubscript:",
                reinterpret_cast<void *>(candidate));
            void *entryName = entry ? CallObject(entry, "name") : nullptr;
            const char *text = entryName ? reinterpret_cast<const char *>(
                CallObject(entryName, "UTF8String")) : nullptr;
            if (text && *text) namedEntries.try_emplace(text, entry);
        }
        for (uint64_t ordinal = 0; ordinal < declared; ++ordinal) {
            HmMetalFunctionConstantInfo info {};
            char declarationName[1024] {};
            if (hm_metal_objc_function_constant_info(Handle(self), ordinal, &info,
                    declarationName, sizeof(declarationName)) != 0) {
                CallVoid(namedArray, "release");
                CallVoid(indexedArray, "release");
                t_facadeError = BridgeError();
                Log("ERROR", "function constant reflection: " + t_facadeError);
                if (error) *error = MakeMetalNSError("MTLLibraryErrorDomain", 1);
                return nullptr;
            }
            const bool hasIndex = info.index != std::numeric_limits<uint64_t>::max();
            const auto byIndex = hasIndex ? indexedEntries.find(info.index) : indexedEntries.end();
            const auto byName = namedEntries.find(declarationName);
            void *indexedEntry = byIndex != indexedEntries.end() ? byIndex->second : nullptr;
            void *namedEntry = byName != namedEntries.end() ? byName->second : nullptr;
            // Each declaration has one value source: explicit indexed, explicit
            // named, then the zero supplied by MTLFunctionConstantValues.reset.
            void *selected = indexedEntry ? indexedEntry : namedEntry;
            const bool useIndex = selected ? selected == indexedEntry : hasIndex;
            const uint64_t type = selected ? CallUint(selected, "dataType") : info.data_type;
            const size_t size = FunctionConstantSize(type);
            if ((selected && type != info.data_type) || !size) {
                CallVoid(namedArray, "release");
                CallVoid(indexedArray, "release");
                t_facadeError = "invalid or unsupported function constant MTLDataType " +
                    std::to_string(type);
                Log("ERROR", t_facadeError);
                if (error) *error = MakeMetalNSError("MTLLibraryErrorDomain", 1);
                return nullptr;
            }
            const void *data = selected ? CallObject(selected, "data") : zeroes;
#ifdef HM_CA_SNAPSHOT_CANDIDATE
            const auto matches = [&](const auto &table) {
                const auto *match = std::find_if(std::begin(table), std::end(table),
                    [&](const auto &item) { return std::strcmp(item.name, declarationName) == 0; });
                return match != std::end(table) && data && match->type == type &&
                    match->size == size && std::memcmp(match->bytes, data, size) == 0;
            };
            snapshotMatch = snapshotMatch && matches(kSnapshotConstants);
#ifdef HM_CA_SNAPSHOT_SECONDARY
            secondaryMatch = secondaryMatch && matches(secondarySnapshot::kSnapshotConstants);
#endif
#ifdef HM_CA_SNAPSHOT_TERTIARY
            tertiaryMatch = tertiaryMatch && matches(tertiarySnapshot::kSnapshotConstants);
#endif
#ifdef HM_CA_SNAPSHOT_ORDINARY
            ordinaryMatch = ordinaryMatch && matches(ordinarySnapshot::kSnapshotConstants);
#endif
#ifdef HM_CA_SNAPSHOT_VIBRANT_OPAQUE
            vibrantBgraOpaqueMatch = vibrantBgraOpaqueMatch && matches(vibrantBgraOpaqueSnapshot::kSnapshotConstants);
            vibrantAlphaOpaqueMatch = vibrantAlphaOpaqueMatch && matches(vibrantAlphaOpaqueSnapshot::kSnapshotConstants);
#endif
#endif
#if defined(HM_CA_CONSTANT_AUDIT)
            Log("INFO", std::string("TRACE constant mapping function=") + name +
                " name=" + declarationName + " index=" + std::to_string(info.index) +
                " source=" + (indexedEntry ? "indexed" : namedEntry ? "named" : "reset") +
                " firstByte=" + std::to_string(data ? *static_cast<const uint8_t *>(data) : 0));
#endif
            if (!data) {
                CallVoid(namedArray, "release");
                CallVoid(indexedArray, "release");
                t_facadeError = "function constant has no data bytes";
                Log("ERROR", t_facadeError);
                if (error) *error = MakeMetalNSError("MTLLibraryErrorDomain", 1);
                return nullptr;
            }
            if (useIndex) {
                constants.push_back({nullptr, info.index, 1, type,
                    reinterpret_cast<const uint8_t *>(data), size});
            } else {
                constantNames.emplace_back(declarationName);
                constants.push_back({constantNames.back().c_str(), info.index, 0, type,
                    reinterpret_cast<const uint8_t *>(data), size});
            }
            if (info.index == 53 || info.index == 3) {
                Log("INFO", "function constant index=" + std::to_string(info.index) + " source=" +
                    std::string(selected ? "explicit" : "reset") + " type=" + std::to_string(type) +
                    " size=" + std::to_string(size) + " value=" +
                    std::to_string(*reinterpret_cast<const uint8_t *>(data)));
            }
        }
    }
    uint64_t function =
#ifdef HM_CA_SNAPSHOT_CANDIDATE
        snapshotMatch ? hm_metal_objc_probe_function_with_air(
            Handle(Renderer().defaultDevice), kSnapshotAir, sizeof(kSnapshotAir)) :
#ifdef HM_CA_SNAPSHOT_SECONDARY
        secondaryMatch ? hm_metal_objc_probe_function_with_air(Handle(Renderer().defaultDevice),
            secondarySnapshot::kSnapshotAir, sizeof(secondarySnapshot::kSnapshotAir)) :
#endif
#ifdef HM_CA_SNAPSHOT_TERTIARY
        tertiaryMatch ? hm_metal_objc_probe_function_with_air(Handle(Renderer().defaultDevice),
            tertiarySnapshot::kSnapshotAir, sizeof(tertiarySnapshot::kSnapshotAir)) :
#endif
#ifdef HM_CA_SNAPSHOT_ORDINARY
        ordinaryMatch ? hm_metal_objc_probe_function_with_air(Handle(Renderer().defaultDevice),
            ordinarySnapshot::kSnapshotAir, sizeof(ordinarySnapshot::kSnapshotAir)) :
#endif
#ifdef HM_CA_SNAPSHOT_VIBRANT_OPAQUE
        vibrantBgraOpaqueMatch ? hm_metal_objc_probe_function_with_air(Handle(Renderer().defaultDevice),
            vibrantBgraOpaqueSnapshot::kSnapshotAir, sizeof(vibrantBgraOpaqueSnapshot::kSnapshotAir)) :
        vibrantAlphaOpaqueMatch ? hm_metal_objc_probe_function_with_air(Handle(Renderer().defaultDevice),
            vibrantAlphaOpaqueSnapshot::kSnapshotAir, sizeof(vibrantAlphaOpaqueSnapshot::kSnapshotAir)) :
#endif
#endif
        hm_metal_objc_library_new_function_descriptor(Handle(library), name,
        CallUint(descriptor, "options"), constantValues ? 1 : 0,
        constants.empty() ? nullptr : constants.data(), constants.size());
    bool unmatchedAttachmentFetch = function &&
        std::strcmp(name, "fixed_frag_lph_cpf") == 0;
#ifdef HM_CA_SNAPSHOT_CANDIDATE
    unmatchedAttachmentFetch &= !snapshotMatch;
#ifdef HM_CA_SNAPSHOT_SECONDARY
    unmatchedAttachmentFetch &= !secondaryMatch;
#endif
#ifdef HM_CA_SNAPSHOT_TERTIARY
    unmatchedAttachmentFetch &= !tertiaryMatch;
#endif
#ifdef HM_CA_SNAPSHOT_ORDINARY
    unmatchedAttachmentFetch &= !ordinaryMatch;
#endif
#ifdef HM_CA_SNAPSHOT_VIBRANT_OPAQUE
    unmatchedAttachmentFetch &= !vibrantBgraOpaqueMatch && !vibrantAlphaOpaqueMatch;
#endif
#endif
    if (unmatchedAttachmentFetch) {
        constexpr char hex[] = "0123456789abcdef";
        for (size_t i = 0; i < constants.size(); ++i) {
            const auto &constant = constants[i];
            std::string values;
            for (size_t j = 0; j < constant.byte_count; ++j) {
                values += hex[constant.bytes[j] >> 4];
                values += hex[constant.bytes[j] & 15];
            }
            const auto key = constant.use_index ? std::to_string(constant.index) : constant.name;
            Log("ERROR", "CA_FETCH_AUDIT fragment=" + std::to_string(function) +
                " ordinal=" + std::to_string(i) + "/" + std::to_string(constants.size()) +
                " key=" + key + " type=" + std::to_string(constant.data_type) + " bytes=" + values);
        }
    }
#ifdef HM_CA_SNAPSHOT_CANDIDATE
    if (snapshotMatch) Log("ERROR", "CA snapshot candidate matched primary constants");
#ifdef HM_CA_SNAPSHOT_SECONDARY
    if (secondaryMatch) Log("ERROR", "CA snapshot candidate matched secondary constants");
#endif
#ifdef HM_CA_SNAPSHOT_TERTIARY
    if (tertiaryMatch) Log("ERROR", "CA snapshot candidate matched tertiary constants");
#endif
#ifdef HM_CA_SNAPSHOT_ORDINARY
    if (ordinaryMatch) Log("ERROR", "CA snapshot candidate matched ordinary constants");
#endif
#ifdef HM_CA_SNAPSHOT_VIBRANT_OPAQUE
    if (vibrantBgraOpaqueMatch) Log("ERROR", "CA snapshot candidate matched vibrantBgraOpaque constants");
    if (vibrantAlphaOpaqueMatch) Log("ERROR", "CA snapshot candidate matched vibrantAlphaOpaque constants");
#endif
#endif
    if (namedArray) CallVoid(namedArray, "release");
    if (indexedArray) CallVoid(indexedArray, "release");
    if (!function) {
        t_facadeError = BridgeError();
        Log("ERROR", "newSpecializedFunctionWithDescriptor: " + t_facadeError);
        if (error) *error = MakeMetalNSError("MTLLibraryErrorDomain", 1);
        return nullptr;
    }
    Log("INFO", "real specialized function created with " + std::to_string(constants.size()) + " constant values");
    void *facade = MakeFacade(FacadeKind::Function, function, library);
    Log("INFO", "specialized function facade returned");
    return facade;
}

struct GuestMetalCompletionBlock {
    void *isa;
    int32_t flags;
    int32_t reserved;
    void *invoke;
    void *descriptor;
};

void *MakeMetalNSError(const char *domain, int64_t code)
{
    void *errCls = GetClass("NSError");
    if (!errCls) return nullptr;
    void *domStr = CallObjects(GetClass("NSString"), "stringWithUTF8String:", const_cast<char *>(domain));
    using ErrFn = void *(*)(void *, void *, void *, int64_t, void *);
    void *sel = Renderer().runtime.sel_registerName("errorWithDomain:code:userInfo:");
    void *imp = Renderer().runtime.class_getMethodImplementation(
        Renderer().runtime.object_getClass(errCls), sel);
    if (!imp) return nullptr;
    return CodePointer<ErrFn>(reinterpret_cast<uint64_t>(imp))(errCls, sel, domStr, code, nullptr);
}

void InvokeMetalBlock2(void *block, void *arg1, void *arg2)
{
    if (!block) return;
    auto *lit = static_cast<GuestMetalCompletionBlock *>(block);
    auto fn = CodePointer<void (*)(void *, void *, void *)>(reinterpret_cast<uint64_t>(lit->invoke));
    if (fn) fn(block, arg1, arg2);
}

void InvokeMetalBlock3(void *block, void *arg1, void *arg2, void *arg3)
{
    if (!block) return;
    auto *lit = static_cast<GuestMetalCompletionBlock *>(block);
    auto fn = CodePointer<void (*)(void *, void *, void *, void *)>(reinterpret_cast<uint64_t>(lit->invoke));
    if (fn) fn(block, arg1, arg2, arg3);
}

void FunctionNewSpecializedAsync(void *self, void *, void *descriptor, void *,
    void *, bool, void *completionHandler)
{
    // Ignore Apple's internal archive/functionCache parameters so Flutter Impeller
    // specialization flows cleanly through our real metal2vulkan compiler.
    void *err = nullptr;
    void *fn = FunctionNewSpecialized(self, nullptr, descriptor, nullptr, nullptr, &err);
    if (!fn && !err) err = MakeMetalNSError("MTLLibraryErrorDomain", 1);
    InvokeMetalBlock2(completionHandler, fn, err);
    if (fn) CallVoid(fn, "release");
}

void *LibraryNewFunctionConstants(void *self, void *, void *name, void *constantValues, void **error)
{
    if (!name) return nullptr;
    void *descCls = GetClass("MTLFunctionDescriptor");
    if (!descCls) return LibraryNewFunction(self, nullptr, name);
    void *desc = CallObject(descCls, "functionDescriptor");
    if (!desc) return LibraryNewFunction(self, nullptr, name);
    CallVoidObjects(desc, "setName:", name);
    if (constantValues) CallVoidObjects(desc, "setConstantValues:", constantValues);
    return LibraryNewFunctionDescriptor(self, nullptr, desc, nullptr, error);
}

void LibraryNewFunctionConstantsAsync(void *self, void *, void *name, void *constantValues, void *completionHandler)
{
    void *err = nullptr;
    void *fn = LibraryNewFunctionConstants(self, nullptr, name, constantValues, &err);
    if (!fn && !err) err = MakeMetalNSError("MTLLibraryErrorDomain", 1);
    InvokeMetalBlock2(completionHandler, fn, err);
    if (fn) CallVoid(fn, "release");
}

void *LibraryNewFunctionConstantsPipelineLib(void *self, void *, void *name, void *constantValues, void *, void **error)
{
    return LibraryNewFunctionConstants(self, nullptr, name, constantValues, error);
}

void LibraryNewFunctionConstantsPipelineLibAsync(void *self, void *, void *name, void *constantValues, void *, void *completionHandler)
{
    LibraryNewFunctionConstantsAsync(self, nullptr, name, constantValues, completionHandler);
}

void LibraryNewFunctionConstantsCacheNamedAsync(void *self, void *, void *name, void *constantValues, void *, void *, void *completionHandler)
{
    LibraryNewFunctionConstantsAsync(self, nullptr, name, constantValues, completionHandler);
}

void *LibraryNewSpecializedDescriptorInternal(void *self, void *, void *descriptor, void *archive, void *, void **error)
{
    return LibraryNewFunctionDescriptor(self, nullptr, descriptor, archive, error);
}

void LibraryNewFunctionDescriptorAsync(void *self, void *, void *descriptor, void *completionHandler)
{
    void *err = nullptr;
    void *fn = LibraryNewFunctionDescriptor(self, nullptr, descriptor, nullptr, &err);
    if (!fn && !err) err = MakeMetalNSError("MTLLibraryErrorDomain", 1);
    InvokeMetalBlock2(completionHandler, fn, err);
    if (fn) CallVoid(fn, "release");
}

void DeviceNewRenderPipelineAsync(void *self, void *, void *descriptor, void *completionHandler)
{
    void *err = nullptr;
    void *pso = DeviceNewRenderPipeline(self, nullptr, descriptor, &err);
    if (!pso && !err) err = MakeMetalNSError("MTLLibraryErrorDomain", 1);
    InvokeMetalBlock2(completionHandler, pso, err);
    if (pso) CallVoid(pso, "release");
}

void *DeviceNewRenderPipelineOptionsReflection(void *self, void *, void *descriptor,
    uint64_t, void **reflection, void **error)
{
    if (reflection) *reflection = nullptr;
    void *pso = DeviceNewRenderPipeline(self, nullptr, descriptor, error);
    if (pso && reflection && descriptor) {
        void *vertex = CallObject(descriptor, "vertexFunction");
        void *fragment = CallObject(descriptor, "fragmentFunction");
        if (vertex) {
            void *refl = MakePipelineReflection(Handle(vertex), fragment ? Handle(fragment) : 0);
            if (refl) *reflection = Autorelease(refl);
        }
    }
    return pso;
}

void DeviceNewRenderPipelineOptionsAsync(void *self, void *, void *descriptor,
    uint64_t, void *completionHandler)
{
    void *err = nullptr;
    void *pso = DeviceNewRenderPipeline(self, nullptr, descriptor, &err);
    void *refl = nullptr;
    if (pso && descriptor) {
        void *vertex = CallObject(descriptor, "vertexFunction");
        void *fragment = CallObject(descriptor, "fragmentFunction");
        if (vertex) {
            refl = MakePipelineReflection(Handle(vertex), fragment ? Handle(fragment) : 0);
        }
    }
    if (!pso && !err) err = MakeMetalNSError("MTLLibraryErrorDomain", 1);
    InvokeMetalBlock3(completionHandler, pso, refl, err);
    if (refl) CallVoid(refl, "release");
    if (pso) CallVoid(pso, "release");
}

void *DeviceNewLibrarySource(void *self, void *, void *source, void *, void **error)
{
    if (error) *error = nullptr;
    const char *utf8 = source ? reinterpret_cast<const char *>(CallObject(source, "UTF8String")) : nullptr;
    const size_t len = utf8 ? std::strlen(utf8) : 0;
    if (!utf8 || len == 0) {
        if (error) *error = MakeMetalNSError("MTLLibraryErrorDomain", 3);
        return nullptr;
    }
    uint64_t library = hm_metal_objc_device_new_library_with_source(
        Handle(self), reinterpret_cast<const uint8_t *>(utf8), len);
    if (!library) {
        const std::string errStr = BridgeError();
        static std::atomic<unsigned> failLogs {0};
        if (failLogs.fetch_add(1, std::memory_order_relaxed) < 32) {
#if HM_CA_HAS_HILOG
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosMetalLayer",
                "MTLDevice newLibraryWithSource compile failed len=%{public}zu err=%{public}s preview=%{public}.240s",
                len, errStr.c_str(), utf8);
#endif
        }
        Log("ERROR", std::string("newLibraryWithSource failed: ") + errStr);
        if (error) *error = MakeMetalNSError("MTLLibraryErrorDomain", 3);
        return nullptr;
    }
    static std::atomic<unsigned> okLogs {0};
    if (okLogs.fetch_add(1, std::memory_order_relaxed) < 48) {
#if HM_CA_HAS_HILOG
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMetalLayer",
            "MTLDevice newLibraryWithSource compiled len=%{public}zu handle=%{public}llu",
            len, static_cast<unsigned long long>(library));
#endif
    }
    Log("INFO", "MSL source library compiled len=" + std::to_string(len));
    return MakeFacade(FacadeKind::Library, library, self);
}

void DeviceNewLibrarySourceAsync(void *self, void *, void *source, void *options, void *completionHandler)
{
    void *err = nullptr;
    void *lib = DeviceNewLibrarySource(self, nullptr, source, options, &err);
    if (!lib && !err) err = MakeMetalNSError("MTLLibraryErrorDomain", 3);
    InvokeMetalBlock2(completionHandler, lib, err);
    if (lib) CallVoid(lib, "release");
}

static void *CreateComputePipelineFromFunction(void *deviceObj, void *functionObj, void **error)
{
    if (error) *error = nullptr;
    const uint64_t devHandle = Handle(deviceObj);
    const uint64_t fnHandle = Handle(functionObj);
    if (!devHandle || !fnHandle) {
        t_facadeError = "compute pipeline requires valid device and function handles";
        Log("ERROR", t_facadeError);
        if (error) *error = MakeMetalNSError("MTLLibraryErrorDomain", 3);
        return nullptr;
    }
    const uint64_t pipeline = hm_metal_objc_device_new_compute_pipeline(devHandle, fnHandle);
    if (!pipeline) {
        t_facadeError = BridgeError();
        Log("ERROR", "newComputePipelineState failed: " + t_facadeError);
#if HM_CA_HAS_HILOG
        static std::atomic<unsigned> failLogs {0};
        if (failLogs.fetch_add(1, std::memory_order_relaxed) < 24) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosMetalLayer",
                "MTLDevice newComputePipelineState failed fn=%{public}llu err=%{public}s",
                static_cast<unsigned long long>(fnHandle), t_facadeError.c_str());
        }
#endif
        if (error) *error = MakeMetalNSError("MTLLibraryErrorDomain", 3);
        return nullptr;
    }
#if HM_CA_HAS_HILOG
    static std::atomic<unsigned> okLogs {0};
    if (okLogs.fetch_add(1, std::memory_order_relaxed) < 24) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMetalLayer",
            "MTLDevice newComputePipelineState created fn=%{public}llu pso=%{public}llu",
            static_cast<unsigned long long>(fnHandle), static_cast<unsigned long long>(pipeline));
    }
#endif
    return MakeFacade(FacadeKind::ComputePipeline, pipeline);
}

void *DeviceNewComputePipelineFunction(void *self, void *, void *function, void **error)
{
    return CreateComputePipelineFromFunction(self, function, error);
}

void DeviceNewComputePipelineFunctionAsync(void *self, void *, void *function, void *completionHandler)
{
    void *err = nullptr;
    void *pso = DeviceNewComputePipelineFunction(self, nullptr, function, &err);
    if (!pso && !err) err = MakeMetalNSError("MTLLibraryErrorDomain", 3);
    InvokeMetalBlock2(completionHandler, pso, err);
    if (pso) CallVoid(pso, "release");
}

void *DeviceNewComputePipelineFunctionOptionsReflection(void *self, void *, void *function,
    uint64_t, void **reflection, void **error)
{
    if (reflection) *reflection = nullptr;
    return CreateComputePipelineFromFunction(self, function, error);
}

void DeviceNewComputePipelineFunctionOptionsAsync(void *self, void *, void *function,
    uint64_t, void *completionHandler)
{
    void *err = nullptr;
    void *pso = DeviceNewComputePipelineFunction(self, nullptr, function, &err);
    if (!pso && !err) err = MakeMetalNSError("MTLLibraryErrorDomain", 3);
    InvokeMetalBlock3(completionHandler, pso, nullptr, err);
    if (pso) CallVoid(pso, "release");
}

void *DeviceNewComputePipelineDescriptorOptionsReflection(void *self, void *, void *descriptor,
    uint64_t, void **reflection, void **error)
{
    if (reflection) *reflection = nullptr;
    void *function = descriptor ? CallObject(descriptor, "computeFunction") : nullptr;
    return CreateComputePipelineFromFunction(self, function, error);
}

void *DeviceNewComputePipelineDescriptor(void *self, void *, void *descriptor, void **error)
{
    return DeviceNewComputePipelineDescriptorOptionsReflection(self, nullptr, descriptor, 0, nullptr, error);
}

void DeviceNewComputePipelineOptionsAsync(void *self, void *, void *descriptor, uint64_t, void *completionHandler)
{
    void *err = nullptr;
    void *pso = DeviceNewComputePipelineDescriptor(self, nullptr, descriptor, &err);
    if (!pso && !err) err = MakeMetalNSError("MTLLibraryErrorDomain", 3);
    InvokeMetalBlock3(completionHandler, pso, nullptr, err);
    if (pso) CallVoid(pso, "release");
}

void *ComputePipelineLabel(void *, void *)
{
    const char label[] = "Harmonios compute pipeline";
    return CallObjects(GetClass("NSString"), "stringWithUTF8String:", const_cast<char *>(label));
}

uint64_t ComputePipelineMaxTotalThreads(void *self, void *)
{
    return hm_metal_objc_compute_pipeline_max_total_threads(Handle(self));
}

uint64_t ComputePipelineThreadExecutionWidth(void *self, void *)
{
    return hm_metal_objc_compute_pipeline_thread_execution_width(Handle(self));
}

uint64_t ComputePipelineStaticThreadgroupMemory(void *self, void *)
{
    return hm_metal_objc_compute_pipeline_static_threadgroup_memory(Handle(self));
}

#if defined(HM_CA_APPLE_SPECIALIZATION_PROBE)
void *(*g_probeFunctionProvider)(void *) = nullptr;
#endif

void *PipelineDevice(void *, void *) { return Renderer().defaultDevice; }
void *PipelineLabel(void *, void *)
{
    const char label[] = "Harmonios render pipeline";
    return CallObjects(GetClass("NSString"), "stringWithUTF8String:", const_cast<char *>(label));
}

void *DeviceName(void *self, void *)
{
    char name[512] {};
    if (hm_metal_objc_device_name(Handle(self), name, sizeof(name)) != 0) return nullptr;
    return CallObjects(GetClass("NSString"), "stringWithUTF8String:", name);
}

uint64_t DeviceRegistryID(void *self, void *)
{
    return hm_metal_objc_device_registry_id(Handle(self));
}

uint64_t DeviceMaxBufferLength(void *self, void *)
{
    return hm_metal_objc_device_max_buffer_length(Handle(self));
}

uint64_t DeviceMaxColorAttachments(void *self, void *)
{
    return hm_metal_objc_device_max_color_attachments(Handle(self));
}

uint64_t DevicePrivateCount(void *self, void *selector)
{
    const char *name = selector ? Renderer().runtime.sel_getName(selector) : nullptr;
    if (!name) {
        t_facadeError = "private device property has no selector name";
        return 0;
    }
    const uint64_t value = hm_metal_objc_device_private_count(Handle(self), name);
    if (!value) {
        const char *error = hm_metal_objc_last_error();
        if (error && *error) {
            t_facadeError = error;
            NoteUnimplemented(self, selector);
        }
    }
    return value;
}

void *MarkUnsupported(void *self, void *selector)
{
    NoteUnimplemented(self, selector);
    const char *name = selector ? Renderer().runtime.sel_getName(selector) : nullptr;
    t_facadeError = std::string("Metal selector is not implemented: ") + (name ? name : "<nil>");
#if HM_CA_HAS_HILOG
    static std::atomic<unsigned> unsupLogs {0};
    if (unsupLogs.fetch_add(1, std::memory_order_relaxed) < 32) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosMetalLayer",
            "Metal selector not implemented: %{public}s", name ? name : "<nil>");
    }
#endif
    return nullptr;
}

void *UnsupportedObject(void *self, void *selector)
{
    return MarkUnsupported(self, selector);
}

void *UnsupportedObjectObject(void *self, void *selector, void *)
{
    return MarkUnsupported(self, selector);
}

void *UnsupportedObjectObjectError(void *self, void *selector, void *, void **)
{
    return MarkUnsupported(self, selector);
}

void *DeviceNewBufferLength(void *self, void *, uint64_t length, uint64_t options)
{
    uint64_t buffer = hm_metal_objc_device_new_buffer(Handle(self), nullptr, length, options);
    if (!buffer) {
        t_facadeError = BridgeError();
        Log("ERROR", "newBufferWithLength: " + t_facadeError);
        return nullptr;
    }
    return MakeFacade(FacadeKind::Buffer, buffer, self);
}

void *DeviceNewBufferBytes(void *self, void *, const void *bytes, uint64_t length, uint64_t options)
{
    if (!bytes) {
        t_facadeError = "newBufferWithBytes received a null byte pointer";
        Log("ERROR", t_facadeError);
        return nullptr;
    }
    uint64_t buffer = hm_metal_objc_device_new_buffer(Handle(self),
        reinterpret_cast<const uint8_t *>(bytes), length, options);
    if (!buffer) {
        t_facadeError = BridgeError();
        Log("ERROR", "newBufferWithBytes: " + t_facadeError);
        return nullptr;
    }
    return MakeFacade(FacadeKind::Buffer, buffer, self);
}

void *DeviceNewBufferBytesNoCopy(void *self, void *, void *bytes,
    uint64_t length, uint64_t options, void *deallocator)
{
    void *buf = DeviceNewBufferBytes(self, nullptr, bytes, length, options);
    if (buf && deallocator) {
        void *copied = Renderer().runtime.block_copy
            ? Renderer().runtime.block_copy(deallocator)
            : deallocator;
        std::lock_guard<std::mutex> lock(g_bufferDeallocatorMutex);
        g_bufferDeallocatorMap[buf] = BufferNoCopyDeallocator {copied, bytes, length};
    }
    return buf;
}

void *BufferDevice(void *self, void *)
{
    return Renderer().defaultDevice ? Renderer().defaultDevice :
        Autorelease(MakeFacade(FacadeKind::Device, hm_metal_objc_buffer_device(Handle(self))));
}

uint64_t BufferLength(void *self, void *)
{
    return hm_metal_objc_buffer_length(Handle(self));
}

void *BufferContents(void *self, void *)
{
    void *contents = hm_metal_objc_buffer_contents(Handle(self));
    if (!contents) {
        t_facadeError = BridgeError();
        Log("ERROR", "buffer contents: " + t_facadeError);
    }
    return contents;
}

void BufferSetLabel(void *self, void *, void *label)
{
    void *retained = label ? CallObject(label, "retain") : nullptr;
    void *previous = nullptr;
    {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        auto found = Renderer().handles.find(self);
        if (found == Renderer().handles.end() || found->second.kind != FacadeKind::Buffer) {
            if (retained) CallVoid(retained, "release");
            t_facadeError = "setLabel called on an invalid buffer";
            Log("ERROR", t_facadeError);
            return;
        }
        previous = found->second.label;
        found->second.label = retained;
    }
    if (previous) CallVoid(previous, "release");
}

void *BufferLabel(void *self, void *)
{
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto found = Renderer().handles.find(self);
    return found != Renderer().handles.end() && found->second.kind == FacadeKind::Buffer
        ? found->second.label : nullptr;
}

void TextureSetLabel(void *self, void *, void *label)
{
    void *retained = label ? CallObject(label, "copy") : nullptr;
    {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        auto found = Renderer().handles.find(self);
        if (found != Renderer().handles.end() && found->second.kind == FacadeKind::Texture)
            std::swap(retained, found->second.label);
    }
    if (retained) CallVoid(retained, "release");
}

void *TextureLabel(void *self, void *)
{
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto found = Renderer().handles.find(self);
    return found != Renderer().handles.end() && found->second.kind == FacadeKind::Texture
        ? found->second.label : nullptr;
}

bool GetTextureInfo(void *self, HmMetalTextureInfo &info)
{
    if (hm_metal_objc_texture_info(Handle(self), &info) == 0) return true;
    t_facadeError = BridgeError();
    return false;
}

uint64_t TextureScalar(void *self, uint64_t HmMetalTextureInfo::*field)
{
    HmMetalTextureInfo info {};
    return GetTextureInfo(self, info) ? info.*field : 0;
}


void *TextureDevice(void *self, void *)
{
    return Renderer().defaultDevice ? Renderer().defaultDevice :
        Autorelease(MakeFacade(FacadeKind::Device, hm_metal_objc_texture_device(Handle(self))));
}
uint64_t ResourceSizeAudit(void *self, void *selector)
{
    const bool texture = selector == Selector("allocatedSize");
    const auto kind = texture ? FacadeKind::Texture : FacadeKind::Device;
    void *base = Renderer().runtime.class_getSuperclass(Renderer().facadeClasses[static_cast<size_t>(kind)]);
    void *method = base ? Renderer().runtime.class_getInstanceMethod(base, selector) : nullptr;
    void *implementation = method ? Renderer().runtime.class_getMethodImplementation(base, selector) : nullptr;
    using Size = uint64_t (*)(void *, void *);
    const uint64_t size = implementation ? CodePointer<Size>(reinterpret_cast<uint64_t>(implementation))(self, selector) : 0;
    auto &queries = texture ? Renderer().textureSizeQueries : Renderer().deviceSizeQueries;
    auto &last = texture ? Renderer().textureSizeLast : Renderer().deviceSizeLast;
    last.store(size, std::memory_order_relaxed);
    if (queries.fetch_add(1, std::memory_order_relaxed) < 16)
        Log("INFO", std::string("resource size audit kind=") + (texture ? "texture" : "device") +
            " size=" + std::to_string(size) + " inherited=" + (method ? "true" : "false"));
    return size;
}

uint64_t TextureWidth(void *self, void *) { return TextureScalar(self, &HmMetalTextureInfo::width); }
uint64_t TextureHeight(void *self, void *) { return TextureScalar(self, &HmMetalTextureInfo::height); }
uint64_t TextureDepth(void *self, void *) { return TextureScalar(self, &HmMetalTextureInfo::depth); }
uint64_t TextureMipmaps(void *self, void *) { return TextureScalar(self, &HmMetalTextureInfo::mipmap_level_count); }
uint64_t TextureArrayLength(void *self, void *) { return TextureScalar(self, &HmMetalTextureInfo::array_length); }
uint64_t TextureSamples(void *self, void *) { return TextureScalar(self, &HmMetalTextureInfo::sample_count); }
uint64_t TexturePixelFormat(void *self, void *) { return TextureScalar(self, &HmMetalTextureInfo::pixel_format); }
uint64_t TextureType(void *self, void *) { return TextureScalar(self, &HmMetalTextureInfo::texture_type); }
uint64_t TextureUsage(void *self, void *) { return TextureScalar(self, &HmMetalTextureInfo::usage); }
uint64_t TextureStorageMode(void *self, void *) { return TextureScalar(self, &HmMetalTextureInfo::storage_mode); }
uint64_t TextureCacheMode(void *self, void *) { return TextureScalar(self, &HmMetalTextureInfo::cpu_cache_mode); }
uint64_t TextureHazardMode(void *self, void *) { return TextureScalar(self, &HmMetalTextureInfo::hazard_tracking_mode); }
uint64_t TextureResourceOptions(void *self, void *) { return TextureScalar(self, &HmMetalTextureInfo::resource_options); }
bool TextureAllowOptimized(void *self, void *) { return TextureScalar(self, &HmMetalTextureInfo::allow_gpu_optimized_contents) != 0; }
uint64_t TextureProtectionOptions(void *self, void *)
{
    return hm_metal_objc_texture_protection_options(Handle(self));
}

bool ReadbackLength(void *self, size_t &result, uint64_t bytesPerRow,
    uint64_t bytesPerImage, const MTLRegion &region)
{
    HmMetalTextureInfo info {};
    if (!GetTextureInfo(self, info)) return false;
    auto checked = [](uint64_t a, uint64_t b, uint64_t &out) {
        if (a && b > std::numeric_limits<uint64_t>::max() / a) return false;
        out = a * b;
        return true;
    };
    const uint64_t fmt = info.pixel_format;
    // Compressed block formats (BC, PVRTC, EAC/ETC2, ASTC): compute block grid
    // dimensions and block byte size so replaceRegion uploads pass BufferRange.
    uint64_t blockW = 1, blockH = 1, blockBytes = 0;
    if (fmt == 130 || fmt == 131 || fmt == 140 || fmt == 141) { // BC1, BC4
        blockW = 4; blockH = 4; blockBytes = 8;
    } else if (fmt == 132 || fmt == 133 || fmt == 134 || fmt == 135 ||
               fmt == 142 || fmt == 143 || fmt == 150 || fmt == 151 ||
               fmt == 152 || fmt == 153) { // BC2, BC3, BC5, BC6H, BC7
        blockW = 4; blockH = 4; blockBytes = 16;
    } else if (fmt == 160 || fmt == 161 || fmt == 164 || fmt == 165) { // PVRTC 2bpp
        blockW = 8; blockH = 4; blockBytes = 8;
    } else if (fmt == 162 || fmt == 163 || fmt == 166 || fmt == 167) { // PVRTC 4bpp
        blockW = 4; blockH = 4; blockBytes = 8;
    } else if (fmt == 170 || fmt == 172 || fmt == 180 || fmt == 181 ||
               fmt == 182 || fmt == 183) { // EAC_R11, ETC2_RGB8, ETC2_RGB8A1
        blockW = 4; blockH = 4; blockBytes = 8;
    } else if (fmt == 174 || fmt == 176 || fmt == 178 || fmt == 179) { // EAC_RG11, EAC_RGBA8
        blockW = 4; blockH = 4; blockBytes = 16;
    } else if ((fmt >= 186 && fmt <= 198) || (fmt >= 204 && fmt <= 216) ||
               (fmt >= 222 && fmt <= 234)) { // ASTC sRGB / LDR / HDR
        const uint64_t base = fmt >= 222 ? 222 : (fmt >= 204 ? 204 : 186);
        static constexpr uint8_t kAstcW[13] = {4, 5, 5, 6, 6, 8, 8, 8, 10, 10, 10, 10, 12};
        static constexpr uint8_t kAstcH[13] = {4, 4, 5, 5, 6, 5, 6, 8, 5, 6, 8, 10, 10};
        const uint64_t idx = fmt - base;
        if (idx < 13) { blockW = kAstcW[idx]; blockH = kAstcH[idx]; blockBytes = 16; }
        else { blockW = 12; blockH = 12; blockBytes = 16; }
    } else if (fmt == 199 || fmt == 217 || fmt == 235) { // ASTC 12x12
        blockW = 12; blockH = 12; blockBytes = 16;
    }

    uint64_t packedRow = 0;
    uint64_t rowCount = region.size.height;
    if (blockBytes > 0) {
        const uint64_t blocksX = (region.size.width + blockW - 1) / blockW;
        rowCount = (region.size.height + blockH - 1) / blockH;
        // PVRTC requires at least 32 bytes (minimum 2x2 blocks).
        if (fmt >= 160 && fmt <= 167) {
            const uint64_t minX = blocksX < 2 ? 2 : blocksX;
            const uint64_t minY = rowCount < 2 ? 2 : rowCount;
            packedRow = minX * blockBytes;
            rowCount = minY;
        } else {
            packedRow = blocksX * blockBytes;
        }
    } else {
        const uint64_t texelSize =
            (fmt == kA8Unorm || fmt == 10 || fmt == 11 || fmt == 12 || fmt == 13 || fmt == 14) ? 1 :
            (fmt == 20 || fmt == 22 || fmt == 23 || fmt == 24 || fmt == 25 ||
             fmt == 30 || fmt == 31 || fmt == 32 || fmt == 33 || fmt == 34 ||
             fmt == 40 || fmt == 41 || fmt == 42 || fmt == 43) ? 2 :
            (fmt == kBGRA10XR || fmt == kRGBA16Unorm ||
             (fmt >= 103 && fmt <= 105) || (fmt >= 110 && fmt <= 115) ||
             (fmt >= 552 && fmt <= 555)) ? 8 :
            (fmt >= 123 && fmt <= 125) ? 16 : 4;
        if (region.size.width > std::numeric_limits<uint64_t>::max() / texelSize) return false;
        packedRow = region.size.width * texelSize;
    }

    uint64_t rowSpan = packedRow;
    if (bytesPerRow && rowCount > 1) {
        uint64_t rows = 0;
        if (!checked(bytesPerRow, rowCount - 1, rows) ||
            rows > std::numeric_limits<uint64_t>::max() - packedRow) return false;
        rowSpan = rows + packedRow;
    } else if (bytesPerRow == 0 && rowCount > 1) {
        if (!checked(packedRow, rowCount, rowSpan)) return false;
    }
    if (bytesPerImage && region.size.depth == 1 && bytesPerImage > rowSpan) {
        rowSpan = bytesPerImage;
    }
    uint64_t span = rowSpan;
    if (bytesPerImage && region.size.depth > 1) {
        uint64_t images = 0;
        if (!checked(bytesPerImage, region.size.depth - 1, images) ||
            images > std::numeric_limits<uint64_t>::max() - rowSpan) return false;
        span = images + rowSpan;
    }
    if (span > std::numeric_limits<size_t>::max()) return false;
    result = static_cast<size_t>(span);
    return true;
}

#if !defined(__APPLE__)
extern "C" bool hm_graphics_wait_leave();
extern "C" void hm_graphics_wait_enter();
#endif

struct GraphicsWaitScope {
    bool released = false;
    GraphicsWaitScope() {
#if !defined(__APPLE__)
        released = hm_graphics_wait_leave();
#endif
    }
    ~GraphicsWaitScope() {
#if !defined(__APPLE__)
        if (released) hm_graphics_wait_enter();
#endif
    }
};

void TextureGetBytesSlice(void *self, void *, void *bytes, uint64_t bytesPerRow,
    uint64_t bytesPerImage, MTLRegion region, uint64_t level, uint64_t slice)
{
    GraphicsWaitScope wait;
    size_t outputLength = 0;
    if (!bytes || !ReadbackLength(self, outputLength, bytesPerRow, bytesPerImage, region)) {
        t_facadeError = "invalid texture readback range";
        Log("ERROR", t_facadeError);
        return;
    }
    HmMetalRegion converted {
        region.origin.x, region.origin.y, region.origin.z,
        region.size.width, region.size.height, region.size.depth
    };
    if (hm_metal_objc_texture_get_bytes(Handle(self), bytes, outputLength,
            bytesPerRow, bytesPerImage, &converted, level, slice) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "getBytes: " + t_facadeError);
    }
}

void TextureGetBytes(void *self, void *, void *bytes, uint64_t bytesPerRow,
    MTLRegion region, uint64_t level)
{
    TextureGetBytesSlice(self, nullptr, bytes, bytesPerRow, 0, region, level, 0);
}

void TextureReplaceRegionSlice(void *self, void *, MTLRegion region, uint64_t level,
    uint64_t slice, const void *bytes, uint64_t bytesPerRow, uint64_t bytesPerImage)
{
    GraphicsWaitScope wait;
    size_t bytesLength = 0;
    if (!bytes || !ReadbackLength(self, bytesLength, bytesPerRow, bytesPerImage, region)) {
        t_facadeError = "invalid texture upload range";
        Log("ERROR", t_facadeError);
        return;
    }
    HmMetalRegion converted {
        region.origin.x, region.origin.y, region.origin.z,
        region.size.width, region.size.height, region.size.depth
    };
    if (FacadeVerbose() && bytes && bytesLength >= 16) {
        const auto *b = reinterpret_cast<const uint8_t *>(bytes);
        Log("INFO", "TextureReplaceRegionSlice: bytes[0..15]=" +
            std::to_string(b[0]) + "," + std::to_string(b[1]) + "," + std::to_string(b[2]) + "," + std::to_string(b[3]) + " " +
            std::to_string(b[4]) + "," + std::to_string(b[5]) + "," + std::to_string(b[6]) + "," + std::to_string(b[7]) + " " +
            std::to_string(b[8]) + "," + std::to_string(b[9]) + "," + std::to_string(b[10]) + "," + std::to_string(b[11]) + " " +
            std::to_string(b[12]) + "," + std::to_string(b[13]) + "," + std::to_string(b[14]) + "," + std::to_string(b[15]));
    }
    const uint8_t glassId = DetectGlassSentinelId(reinterpret_cast<const uint8_t *>(bytes),
        bytesLength, region.size.width, region.size.height, bytesPerRow);
    if (glassId != 0) {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        if (auto found = Renderer().handles.find(self); found != Renderer().handles.end())
            found->second.glassId = glassId;
    }
    if (hm_metal_objc_texture_replace_region(Handle(self), bytes, bytesLength,
            bytesPerRow, bytesPerImage, &converted, level, slice) != 0) {
        t_facadeError = BridgeError();
        HmMetalTextureInfo dbgInfo {};
        GetTextureInfo(self, dbgInfo);
        Log("ERROR", "replaceRegion: " + t_facadeError +
            " fmt=" + std::to_string(dbgInfo.pixel_format) +
            " reg=" + std::to_string(region.size.width) + "x" + std::to_string(region.size.height) +
            "x" + std::to_string(region.size.depth) +
            " bpr=" + std::to_string(bytesPerRow) + " bpi=" + std::to_string(bytesPerImage) +
            " len=" + std::to_string(bytesLength));
        return;
    }
    if (FacadeVerbose()) Log("INFO", "real texture replaceRegion upload completed");
}

void TextureReplaceRegion(void *self, void *, MTLRegion region, uint64_t level,
    const void *bytes, uint64_t bytesPerRow)
{
    TextureReplaceRegionSlice(self, nullptr, region, level, 0, bytes, bytesPerRow, 0);
}

static void *CreateBufferBackedTexture(void *self, void *descriptor,
    uint64_t offset, uint64_t bytesPerRow, uint64_t bytesPerImage, bool isLinearSpi)
{
    if (!self || !descriptor) return nullptr;
    const uint64_t pixelFormat = CallUint(descriptor, "pixelFormat");
    const uint64_t textureType = CallUint(descriptor, "textureType");
    const uint64_t depth = CallUint(descriptor, "depth");
    const uint64_t mipmaps = CallUint(descriptor, "mipmapLevelCount");
    const uint64_t arrayLength = CallUint(descriptor, "arrayLength");
    const uint64_t samples = CallUint(descriptor, "sampleCount");
    const uint32_t swizzle = CallSwizzle(descriptor, "swizzle");
    void *privateDescriptor = CallObject(descriptor, "descriptorPrivate");
    const auto *privateValues = static_cast<const MTLTextureDescriptorPrivatePrefix *>(privateDescriptor);
    const uint64_t width = privateValues ? privateValues->width : CallUint(descriptor, "width");
    const uint64_t height = privateValues ? privateValues->height : CallUint(descriptor, "height");
    const uint64_t usage = privateValues ? privateValues->usage : CallUint(descriptor, "usage");

    if (width > 0 && height > 0 && usage <= std::numeric_limits<uint32_t>::max()) {
        const uint64_t texHandle = hm_metal_objc_buffer_new_texture(
            Handle(self), width, height, depth ? depth : 1, mipmaps ? mipmaps : 1,
            arrayLength ? arrayLength : 1, samples ? samples : 1, textureType,
            static_cast<uint32_t>(usage), pixelFormat, swizzle,
            offset, bytesPerRow, bytesPerImage, isLinearSpi ? 1ULL : 0ULL);
        if (texHandle) {
            void *facade = MakeFacade(FacadeKind::Texture, texHandle, descriptor);
            if (facade) {
                void *retainedBuf = CallObject(self, "retain");
                std::lock_guard<std::mutex> lock(Renderer().handleMutex);
                auto it = Renderer().handles.find(facade);
                if (it != Renderer().handles.end()) {
                    it->second.parentBuffer = retainedBuf;
                    it->second.bufferOffset = offset;
                    it->second.bufferBytesPerRow = bytesPerRow;
                } else if (retainedBuf) {
                    CallVoid(retainedBuf, "release");
                }
                return facade;
            }
            hm_metal_objc_texture_release(texHandle);
        }
#if HM_CA_HAS_HILOG
        static std::atomic<uint32_t> sBufTexFailLogs {0};
        if (sBufTexFailLogs.fetch_add(1, std::memory_order_relaxed) < 16) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosMetalLayer",
                "BufferNewTexture native fallback %{public}llux%{public}llu fmt=%{public}llu off=%{public}llu bpr=%{public}llu spi=%{public}d err=%{public}s",
                (unsigned long long)width, (unsigned long long)height,
                (unsigned long long)pixelFormat, (unsigned long long)offset,
                (unsigned long long)bytesPerRow, int(isLinearSpi), BridgeError().c_str());
        }
#endif
    }

    // Fallback: standalone texture with one-time copy from buffer contents.
    void *device = BufferDevice(self, nullptr);
    if (!device) return nullptr;
    void *tex = DeviceNewTexture(device, nullptr, descriptor);
    if (!tex) return nullptr;
    void *contents = BufferContents(self, nullptr);
    const uint64_t bufLen = BufferLength(self, nullptr);
    if (contents && offset < bufLen) {
        HmMetalTextureInfo info {};
        if (GetTextureInfo(tex, info) && info.width > 0 && info.height > 0) {
            const uint64_t d = info.depth ? info.depth : 1;
            const MTLRegion region {{0, 0, 0}, {info.width, info.height, d}};
            size_t uploadLen = 0;
            const uint64_t available = bufLen - offset;
            const auto *src = static_cast<const uint8_t *>(contents) + offset;
            if (ReadbackLength(tex, uploadLen, bytesPerRow, bytesPerImage, region) &&
                uploadLen > 0 && uploadLen <= available) {
                TextureReplaceRegionSlice(tex, nullptr, region, 0, 0, src, bytesPerRow, bytesPerImage);
            } else if (available > 0) {
                const HmMetalRegion r {0, 0, 0, info.width, info.height, d};
                GraphicsWaitScope wait;
                hm_metal_objc_texture_replace_region(
                    Handle(tex), src, static_cast<size_t>(available),
                    bytesPerRow, bytesPerImage, &r, 0, 0);
            }
        }
    }
    return tex;
}

void *BufferNewLinearTexture(void *self, void *, void *descriptor,
    uint64_t offset, uint64_t bytesPerRow, uint64_t bytesPerImage)
{
    return CreateBufferBackedTexture(self, descriptor, offset, bytesPerRow, bytesPerImage, true);
}

void *BufferNewTexture(void *self, void *, void *descriptor,
    uint64_t offset, uint64_t bytesPerRow)
{
    return CreateBufferBackedTexture(self, descriptor, offset, bytesPerRow, 0, false);
}

void *QueueDevice(void *self, void *)
{
    return Renderer().defaultDevice ? Renderer().defaultDevice :
        Autorelease(MakeFacade(FacadeKind::Device, hm_metal_objc_queue_device(Handle(self))));
}

void *QueueCommandBuffer(void *self, void *)
{
    uint64_t commandBuffer = hm_metal_objc_queue_command_buffer(Handle(self));
    if (!commandBuffer) {
        t_facadeError = BridgeError();
        Log("ERROR", "commandBuffer: " + t_facadeError);
        return nullptr;
    }
#if HM_CA_HAS_HILOG
    static std::atomic<unsigned> cbLogs {0};
    if (cbLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMetalLayer",
            "MTLQueue commandBuffer handle=%{public}llu", (unsigned long long)commandBuffer);
    }
#endif
    return Autorelease(MakeFacade(FacadeKind::CommandBuffer, commandBuffer, self));
}

void *QueueCommandBufferDescriptor(void *self, void *, void *)
{
    return QueueCommandBuffer(self, nullptr);
}

void QueueSetLabel(void *self, void *, void *label)
{
    void *retained = label ? CallObject(label, "copy") : nullptr;
    {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        auto found = Renderer().handles.find(self);
        if (found != Renderer().handles.end() && found->second.kind == FacadeKind::Queue)
            std::swap(retained, found->second.label);
    }
    if (retained) CallVoid(retained, "release");
}

void *QueueLabel(void *self, void *)
{
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto found = Renderer().handles.find(self);
    return found != Renderer().handles.end() && found->second.kind == FacadeKind::Queue
        ? found->second.label : nullptr;
}

void QueueSetSubmissionQueue(void *self, void *, void *queue)
{
    void *retained = queue ? CallObject(queue, "retain") : nullptr;
    {
        std::lock_guard<std::mutex> lock(g_queueDispatchMutex);
        std::swap(retained, g_queueDispatchMap[self].submissionQueue);
    }
    if (retained) CallVoid(retained, "release");
}

void *QueueSubmissionQueue(void *self, void *)
{
    std::lock_guard<std::mutex> lock(g_queueDispatchMutex);
    auto it = g_queueDispatchMap.find(self);
    return it != g_queueDispatchMap.end() ? it->second.submissionQueue : nullptr;
}

void QueueSetCompletionQueue(void *self, void *, void *queue)
{
    void *retained = queue ? CallObject(queue, "retain") : nullptr;
    {
        std::lock_guard<std::mutex> lock(g_queueDispatchMutex);
        std::swap(retained, g_queueDispatchMap[self].completionQueue);
    }
    if (retained) CallVoid(retained, "release");
}

void *QueueCompletionQueue(void *self, void *)
{
    std::lock_guard<std::mutex> lock(g_queueDispatchMutex);
    auto it = g_queueDispatchMap.find(self);
    return it != g_queueDispatchMap.end() ? it->second.completionQueue : nullptr;
}

void *CommandBufferDevice(void *self, void *)
{
    return Renderer().defaultDevice ? Renderer().defaultDevice :
        Autorelease(MakeFacade(FacadeKind::Device, hm_metal_objc_command_buffer_device(Handle(self))));
}

struct HandlerAuditBlock;
struct HandlerAuditDescriptor {
    uintptr_t reserved, size;
    void (*copy)(HandlerAuditBlock *, const HandlerAuditBlock *);
    void (*dispose)(HandlerAuditBlock *);
    const char *signature;
};
struct HandlerAuditBlock {
    void *isa;
    uint32_t flags, reserved;
    void (*invoke)(HandlerAuditBlock *, void *);
    HandlerAuditDescriptor *descriptor;
    void *original;
    void *(*copyOriginal)(const void *);
    void (*releaseOriginal)(const void *);
    std::atomic<uint64_t> *invocations;
    std::atomic<uint64_t> *disposals = nullptr;
    hm::graphics::RendererSessionState *owner = nullptr;
};
void CopyHandlerAudit(HandlerAuditBlock *destination, const HandlerAuditBlock *source)
{
    destination->original = source->copyOriginal(source->original);
}
void DisposeHandlerAudit(HandlerAuditBlock *block)
{
    if (block->original) block->releaseOriginal(block->original);
    if (block->disposals) block->disposals->fetch_add(1, std::memory_order_relaxed);
}
void InvokeHandlerAudit(HandlerAuditBlock *block, void *commandBuffer)
{
    block->invocations->fetch_add(1, std::memory_order_relaxed);
    if (block->owner && commandBuffer && block->invocations == &block->owner->completedHandlerInvocations) {
        uint64_t handle = 0;
        {
            std::lock_guard<std::mutex> lock(block->owner->handleMutex);
            auto found = block->owner->handles.find(commandBuffer);
            if (found != block->owner->handles.end() && found->second.kind == FacadeKind::CommandBuffer)
                handle = found->second.handle;
        }
        if (!handle) {
            if (block->owner->completedCallbacksWithoutHandle.fetch_add(1, std::memory_order_relaxed) < 16)
                Log("INFO", "completed callback sees no live command-buffer handle");
        } else if (hm_metal_objc_command_buffer_status(handle) == kCompleted) {
            block->owner->completedCallbacksWithCompletedHandle.fetch_add(1, std::memory_order_relaxed);
        }
    }
    // Preserve the actual thread and timing chosen by the inherited handler.
    struct OriginalHeader { void *isa; uint32_t flags, reserved; void *invoke; };
    const auto *original = static_cast<const OriginalHeader *>(block->original);
    using Invoke = void (*)(void *, void *);
    CodePointer<Invoke>(reinterpret_cast<uint64_t>(original->invoke))(block->original, commandBuffer);
}

void InvokeHandlerAuditProbe(HandlerAuditBlock *block, void *)
{
    block->invocations->fetch_add(1, std::memory_order_relaxed);
}

bool ValidateHandlerAudit()
{
    if (Renderer().handlerAuditSelfTestsPassed.load(std::memory_order_acquire)) return true;
    std::atomic<uint64_t> originalCalls {0}, wrapperCalls {0}, disposals {0};
    static HandlerAuditDescriptor descriptor {0, sizeof(HandlerAuditBlock),
        &CopyHandlerAudit, &DisposeHandlerAudit, "v16@?0@8"};
    HandlerAuditBlock original {Renderer().runtime.stackBlockClass, 0, 0,
        &InvokeHandlerAuditProbe, &descriptor, nullptr, nullptr, nullptr, &originalCalls};
    HandlerAuditBlock wrapper {Renderer().runtime.stackBlockClass, (1U << 25) | (1U << 30), 0,
        &InvokeHandlerAudit, &descriptor, &original, Renderer().runtime.block_copy, Renderer().runtime.block_release,
        &wrapperCalls, &disposals};
    auto *copied = static_cast<HandlerAuditBlock *>(Renderer().runtime.block_copy(&wrapper));
    if (!copied) return false;
    const bool copiedStorage = copied != &wrapper && copied->original != &original;
    CodePointer<decltype(copied->invoke)>(reinterpret_cast<uint64_t>(copied->invoke))(copied, nullptr);
    Renderer().runtime.block_release(copied);
    const bool passed = copiedStorage && originalCalls.load() == 1 && wrapperCalls.load() == 1 && disposals.load() == 1;
    if (passed) Renderer().handlerAuditSelfTestsPassed.fetch_add(1, std::memory_order_release);
    Log(passed ? "INFO" : "ERROR", std::string("handler audit nested block copy/invoke/dispose self-test=") +
        (passed ? "passed" : "failed"));
    return passed;
}

void CommandBufferAddHandler(void *self, void *selector, void *block)
{
    const bool completed = selector == Selector("addCompletedHandler:");
    auto &counter = completed ? Renderer().completedHandlerRegistrations : Renderer().scheduledHandlerRegistrations;
    const auto count = counter.fetch_add(1, std::memory_order_relaxed) + 1;
    void *base = Renderer().runtime.class_getSuperclass(
        Renderer().facadeClasses[static_cast<size_t>(FacadeKind::CommandBuffer)]);
    const bool inherited = base && Renderer().runtime.class_getInstanceMethod(base, selector);
    void *implementation = inherited ? Renderer().runtime.class_getMethodImplementation(base, selector) : nullptr;
    if (count <= 16)
        Log("INFO", std::string("command handler registration kind=") + (completed ? "completed" : "scheduled") +
            " count=" + std::to_string(count) + " inherited=" + (implementation ? "true" : "false"));
    if (implementation) {
        // Diagnostic pass-through: retain the inherited block ownership and
        // dispatch behavior. Do not invoke a guest block on a backend thread.
        using AddHandler = void (*)(void *, void *, void *);
        if (!ValidateHandlerAudit()) {
            CodePointer<AddHandler>(reinterpret_cast<uint64_t>(implementation))(self, selector, block);
            return;
        }
        static HandlerAuditDescriptor descriptor {0, sizeof(HandlerAuditBlock),
            &CopyHandlerAudit, &DisposeHandlerAudit, "v16@?0@8"};
        if (block && count <= 4) {
            struct OriginalBlock { void *isa; uint32_t flags, reserved; void *invoke; const uintptr_t *descriptor; };
            const auto *original = static_cast<const OriginalBlock *>(block);
            const auto *originalDescriptor = reinterpret_cast<const uintptr_t *>(StripData(
                reinterpret_cast<uintptr_t>(original->descriptor)));
            const auto size = originalDescriptor[1];
            std::ostringstream audit;
            audit << "handler capture audit kind=" << (completed ? "completed" : "scheduled")
                  << " size=" << size << " flags=0x" << std::hex << original->flags
                  << " invoke=" << CodePointer<void *>(reinterpret_cast<uintptr_t>(original->invoke));
            if (original->flags & (1U << 25))
                audit << " dispose=" << CodePointer<void *>(originalDescriptor[3]);
            if (size >= sizeof(OriginalBlock) && size <= 512) {
                const size_t words = std::min<size_t>((size - sizeof(OriginalBlock)) / sizeof(uintptr_t), 4);
                const auto *captures = reinterpret_cast<const uint8_t *>(block) + sizeof(OriginalBlock);
                audit << " captures=";
                for (size_t i=0; i<words; ++i) {
                    uintptr_t value=0;std::memcpy(&value,captures+i*sizeof(value),sizeof(value));
                    audit << value << ',';
                }
            }
            Log("INFO", audit.str());
        }
        HandlerAuditBlock wrapper {Renderer().runtime.stackBlockClass, (1U << 25) | (1U << 30), 0,
            &InvokeHandlerAudit, &descriptor, block, Renderer().runtime.block_copy, Renderer().runtime.block_release,
            completed ? &Renderer().completedHandlerInvocations : &Renderer().scheduledHandlerInvocations,
            completed ? &Renderer().completedHandlerDisposals : &Renderer().scheduledHandlerDisposals, &Renderer()};
        CodePointer<AddHandler>(reinterpret_cast<uint64_t>(implementation))(self, selector, block ? &wrapper : nullptr);
    } else {
        Log("ERROR", "command handler inherited implementation unavailable");
    }
}

void *CommandBufferBackendError(uint64_t handle)
{
    char message[2048] {};
    if (hm_metal_objc_command_buffer_error(handle, message, sizeof(message)) != 0) return nullptr;
    void *description = CallObjects(GetClass("NSString"), "stringWithUTF8String:",
        const_cast<char *>(message[0] ? message : "GPU command buffer failed"));
    void *key = CallObjects(GetClass("NSString"), "stringWithUTF8String:", const_cast<char *>("NSLocalizedDescription"));
    void *domain = CallObjects(GetClass("NSString"), "stringWithUTF8String:", const_cast<char *>("HarmoniosMetalBackend"));
    void *info = description && key ? CallObjects(GetClass("NSDictionary"), "dictionaryWithObject:forKey:", description, key) : nullptr;
    return domain ? CallObjects(GetClass("NSError"), "errorWithDomain:code:userInfo:", domain,
        reinterpret_cast<void *>(uintptr_t(1)), info) : nullptr;
}

bool DrainReadyCommandBuffers()
{
    std::lock_guard<std::recursive_mutex> drainLock(Renderer().cbDrainMutex);
    std::vector<std::pair<uint64_t, void *>> pending;
    {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        for (const auto &item : Renderer().handles)
            if (item.second.kind == FacadeKind::CommandBuffer && item.second.committed && !item.second.completedNotified)
                pending.emplace_back(item.second.commitSequence, item.first);
    }
    std::sort(pending.begin(), pending.end());
    // The commit reference keeps the snapshot alive. Take transient references
    // before any callbacks, since a callback can recursively wait on another CB.
    for (const auto &item : pending) CallObject(item.second, "retain");
    bool ok = true;
    for (const auto &item : pending) {
        void *buffer = item.second;
        const uint64_t handle = Handle(buffer);
        const int32_t status = hm_metal_objc_command_buffer_status(handle);
        const bool complete = status == kCompleted;
        const bool failed = status == 5;
        void *error = failed ? CommandBufferBackendError(handle) : nullptr;
        if (failed && !error) {
            Log("ERROR", "could not bridge command-buffer failure");
            ok = false;
            CallVoid(buffer, "release");
            continue;
        }
        bool scheduled = false, completed = false;
        if (status == 3 || complete || failed) {
            std::lock_guard<std::mutex> lock(Renderer().handleMutex);
            auto found = Renderer().handles.find(buffer);
            if (found != Renderer().handles.end()) {
                scheduled = !found->second.scheduledNotified;
                completed = (complete || failed) && !found->second.completedNotified;
                found->second.scheduledNotified = true;
                if (completed) found->second.completedNotified = true;
            }
        } else if (status < 0) {
            Log("ERROR", "command-buffer completion status: " + BridgeError());
            ok = false;
        }
        // No Apple call is made with handleMutex held or the guest gate dropped.
        // Zero timestamps leave GPU timing unavailable rather than fabricate it.
        if (scheduled) {
            Renderer().scheduledNotifications.fetch_add(1, std::memory_order_relaxed);
            Renderer().entries.notifyScheduled(buffer, Selector("didScheduleWithStartTime:endTime:error:"), 0, 0, error);
        }
        if (completed) {
            std::vector<void *> drawablesToPresent;
            {
                std::lock_guard<std::mutex> lock(Renderer().handleMutex);
                auto found = Renderer().handles.find(buffer);
                if (found != Renderer().handles.end() && !found->second.presentDrawables.empty()) {
                    drawablesToPresent.swap(found->second.presentDrawables);
                }
            }
            for (void *drawable : drawablesToPresent) {
                PresentMetalDrawable(drawable);
                if (drawable) CallVoid(drawable, "release");
            }
            Renderer().completedNotifications.fetch_add(1, std::memory_order_relaxed);
            Renderer().entries.notifyCompleted(buffer, Selector("didCompleteWithStartTime:endTime:error:"), 0, 0, error);
            bool release = false;
            {
                std::lock_guard<std::mutex> lock(Renderer().handleMutex);
                auto found = Renderer().handles.find(buffer);
                if (found != Renderer().handles.end()) {
                    release = found->second.completionRetain;
                    found->second.completionRetain = false;
                }
            }
            if (release) CallVoid(buffer, "release");
        }
        CallVoid(buffer, "release");
    }
    DrainReadySharedEventWaiters();
    return ok;
}

#if defined(__aarch64__) && !defined(__APPLE__)
void *CommandBufferCompletionThreadMain(void *arg)
{
    auto *renderer = static_cast<hm::graphics::RendererSessionState *>(arg);
    if (!renderer) return nullptr;
    using PoolPushFn = void *(*)();
    using PoolPopFn = void (*)(void *);
    auto poolPush = CodePointer<PoolPushFn>(HmGuestObjcRuntimeSymbol("_objc_autoreleasePoolPush"));
    auto poolPop = CodePointer<PoolPopFn>(HmGuestObjcRuntimeSymbol("_objc_autoreleasePoolPop"));
#if HM_CA_HAS_HILOG
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMetalLayer",
        "Metal command-buffer completion guest pthread started");
#endif
    while (!renderer->cbCompleteThreadStop.load(std::memory_order_acquire) &&
           !hm::probe::CurrentSession().stopRequested.load(std::memory_order_acquire) &&
           hm::probe::CurrentSession().renderer.get() == renderer) {
        uint64_t seenSeq = 0;
        {
            std::lock_guard<std::mutex> lock(renderer->cbCompleteMutex);
            seenSeq = renderer->cbCompleteNotifySeq;
        }
        uint64_t clonedHandle = 0;
        {
            std::lock_guard<std::mutex> lock(renderer->handleMutex);
            uint64_t bestSeq = std::numeric_limits<uint64_t>::max();
            uint64_t bestHandle = 0;
            for (const auto &item : renderer->handles) {
                if (item.second.kind == FacadeKind::CommandBuffer &&
                    item.second.committed && !item.second.completedNotified &&
                    item.second.commitSequence < bestSeq) {
                    bestSeq = item.second.commitSequence;
                    bestHandle = item.second.handle;
                }
            }
            if (bestHandle) {
                clonedHandle = hm_metal_objc_command_buffer_clone(bestHandle);
            }
        }
        if (!clonedHandle) {
            if (hm_iokit_shared_event_signal_gen() != g_lastDrainedSharedEventGen.load(std::memory_order_acquire)) {
                hm::probe::SyncCurrentGuestX18();
                void *pool = poolPush ? poolPush() : nullptr;
                DrainReadySharedEventWaiters();
                if (poolPop && pool) {
                    hm::probe::SyncCurrentGuestX18();
                    poolPop(pool);
                }
            }
            GraphicsWaitScope wait;
            std::unique_lock<std::mutex> lock(renderer->cbCompleteMutex);
            renderer->cbCompleteCv.wait_for(lock, std::chrono::milliseconds(16), [&]() {
                return renderer->cbCompleteNotifySeq != seenSeq ||
                       renderer->cbCompleteThreadStop.load(std::memory_order_acquire) ||
                       hm::probe::CurrentSession().stopRequested.load(std::memory_order_acquire);
            });
            continue;
        }
        {
            const uint64_t w0 = MonotonicNsFast();
            GraphicsWaitScope wait;
            (void)hm_metal_objc_command_buffer_wait(clonedHandle, 50);
            hm_metal_objc_command_buffer_release(clonedHandle);
            const uint64_t w1 = MonotonicNsFast();
            if (w1 > w0) gMetalPerf.gpuWaitNs.fetch_add(w1 - w0, std::memory_order_relaxed);
        }
        if (renderer->cbCompleteThreadStop.load(std::memory_order_acquire) ||
            hm::probe::CurrentSession().stopRequested.load(std::memory_order_acquire) ||
            hm::probe::CurrentSession().renderer.get() != renderer) {
            break;
        }
        hm::probe::SyncCurrentGuestX18();
        void *pool = poolPush ? poolPush() : nullptr;
        DrainReadyCommandBuffers();
        if (poolPop && pool) {
            hm::probe::SyncCurrentGuestX18();
            poolPop(pool);
        }
    }
    renderer->cbCompleteThreadStarted.store(false, std::memory_order_release);
    return nullptr;
}

void EnsureCommandBufferCompletionThread()
{
    auto &r = Renderer();
    bool expected = false;
    if (!r.cbCompleteThreadStarted.compare_exchange_strong(expected, true, std::memory_order_acq_rel)) {
        return;
    }
    using PthreadCreateFn = int (*)(void **, const void *, void *(*)(void *), void *);
    using PthreadDetachFn = int (*)(void *);
    if (!r.runtime.dlsym) {
        r.cbCompleteThreadStarted.store(false, std::memory_order_release);
        return;
    }
    void *const rtldDefault = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
    hm::probe::SyncCurrentGuestX18();
    const auto ptCreate = CodePointer<PthreadCreateFn>(
        reinterpret_cast<uint64_t>(r.runtime.dlsym(rtldDefault, "pthread_create")));
    const auto ptDetach = CodePointer<PthreadDetachFn>(
        reinterpret_cast<uint64_t>(r.runtime.dlsym(rtldDefault, "pthread_detach")));
    if (!ptCreate) {
        r.cbCompleteThreadStarted.store(false, std::memory_order_release);
        return;
    }
    void *guestTid = nullptr;
    hm::probe::SyncCurrentGuestX18();
    if (ptCreate(&guestTid, nullptr, &CommandBufferCompletionThreadMain, &r) == 0) {
        if (ptDetach && guestTid) {
            hm::probe::SyncCurrentGuestX18();
            ptDetach(guestTid);
        }
    } else {
        r.cbCompleteThreadStarted.store(false, std::memory_order_release);
    }
}
#endif

void CommandBufferCommit(void *self, void *)
{
    const auto handle = Handle(self);
    {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        auto found = Renderer().handles.find(self);
        if (found == Renderer().handles.end() || found->second.completionRetain || found->second.committed) {
            Log("ERROR", "refusing duplicate or invalid command-buffer commit");
            return;
        }
    }
    CallObject(self, "retain");
    {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        auto &entry = Renderer().handles.at(self);
        entry.completionRetain = true;
        entry.commitSequence = Renderer().commandBufferCommitSequence.fetch_add(1) + 1;
    }
    int result;
    {
        const uint64_t c0 = MonotonicNsFast();
        GraphicsWaitScope wait;
        result = hm_metal_objc_command_buffer_commit(handle);
        const uint64_t c1 = MonotonicNsFast();
        if (c1 > c0) gMetalPerf.commitNs.fetch_add(c1 - c0, std::memory_order_relaxed);
    }
    std::vector<uint32_t> writtenSurfaces;
    {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        auto &entry = Renderer().handles.at(self);
        entry.committed = result == 0;
        if (result != 0) {
            entry.completionRetain = false;
        } else if (!entry.writtenIosurfaceIds.empty()) {
            writtenSurfaces.swap(entry.writtenIosurfaceIds);
        }
    }
    if (result != 0) {
        Log("ERROR", "command buffer commit: " + BridgeError());
        CallVoid(self, "release");
        return;
    }
    for (uint32_t sid : writtenSurfaces) {
        if (sid != 0) (void)hm_iosurface_mark_gpu_written(sid);
    }
    {
        std::vector<std::pair<void *, uint64_t>> toSignal;
        {
            std::lock_guard<std::mutex> lock(g_cbSignalEventsMutex);
            auto it = g_cbSignalEventsMap.find(self);
            if (it != g_cbSignalEventsMap.end()) {
                toSignal.swap(it->second);
                g_cbSignalEventsMap.erase(it);
            }
        }
        for (const auto &ev : toSignal) {
            if (ev.first) {
                bool ours = false;
                {
                    std::lock_guard<std::mutex> lock(g_sharedEventMutex);
                    ours = g_sharedEventMap.find(ev.first) != g_sharedEventMap.end();
                }
                if (ours) {
                    SharedEventSetSignaledValue(ev.first, nullptr, ev.second);
                } else if (void *imp = Lookup(ev.first, "setSignaledValue:")) {
                    using SetValFn = void (*)(void *, void *, uint64_t);
                    CodePointer<SetValFn>(reinterpret_cast<uint64_t>(imp))(
                        ev.first, Selector("setSignaledValue:"), ev.second);
                }
                CallVoid(ev.first, "release");
            }
        }
    }
#if HM_CA_HAS_HILOG
    static std::atomic<unsigned> commitLogs {0};
    if (commitLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMetalLayer",
            "MTLCommandBuffer commit ok handle=%{public}llu", (unsigned long long)handle);
    }
#endif
#if defined(__aarch64__) && !defined(__APPLE__)
    EnsureCommandBufferCompletionThread();
    {
        std::lock_guard<std::mutex> lock(Renderer().cbCompleteMutex);
        ++Renderer().cbCompleteNotifySeq;
    }
    Renderer().cbCompleteCv.notify_one();
#endif
    DrainReadyCommandBuffers();
}

bool CommandBufferCommitAndWaitUntilSubmitted(void *self, void *)
{
    CommandBufferCommit(self, nullptr);
    return true;
}

void CommandBufferEncodeSignalEvent(void *self, void *, void *event, uint64_t value)
{
    if (!self || !event) return;
    CallObject(event, "retain");
    std::lock_guard<std::mutex> lock(g_cbSignalEventsMutex);
    g_cbSignalEventsMap[self].emplace_back(event, value);
}

void CommandBufferEncodeWaitForEvent(void *, void *, void *, uint64_t)
{
    // Vulkan FIFO queue submission already serializes prior command buffers.
}

uint32_t AllocateGuestSharedEventPort(bool *outOwnsMachPort)
{
    if (outOwnsMachPort) *outOwnsMachPort = false;
#if !defined(__APPLE__)
    if (Renderer().runtime.dlsym) {
        void *const rtldDefault = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
        using MachPortAllocateFn = int (*)(uint32_t, int, uint32_t *);
        using MachPortInsertRightFn = int (*)(uint32_t, uint32_t, uint32_t, uint32_t);
        auto *taskSelfPtr = static_cast<const uint32_t *>(
            Renderer().runtime.dlsym(rtldDefault, "mach_task_self_"));
        auto allocateFn = CodePointer<MachPortAllocateFn>(reinterpret_cast<uint64_t>(
            Renderer().runtime.dlsym(rtldDefault, "mach_port_allocate")));
        auto insertRightFn = CodePointer<MachPortInsertRightFn>(reinterpret_cast<uint64_t>(
            Renderer().runtime.dlsym(rtldDefault, "mach_port_insert_right")));
        if (allocateFn) {
            const uint32_t taskPort = (taskSelfPtr && *taskSelfPtr) ? *taskSelfPtr : 0x103u;
            uint32_t port = 0;
            hm::probe::SyncCurrentGuestX18();
            if (allocateFn(taskPort, 1 /* MACH_PORT_RIGHT_RECEIVE */, &port) == 0 && port != 0) {
                if (insertRightFn) {
                    hm::probe::SyncCurrentGuestX18();
                    (void)insertRightFn(taskPort, port, port, 20 /* MACH_MSG_TYPE_MAKE_SEND */);
                }
                if (outOwnsMachPort) *outOwnsMachPort = true;
                return port;
            }
        }
    }
#endif
    return 0;
}

void DrainReadySharedEventWaiters()
{
    const uint64_t curGen = hm_iokit_shared_event_signal_gen();
    if (curGen == g_lastDrainedSharedEventGen.load(std::memory_order_acquire)) {
        return;
    }
    struct ReadyCallback {
        void *eventObj = nullptr;
        uint64_t value = 0;
        void *block = nullptr;
    };
    std::vector<ReadyCallback> ready;
    {
        std::lock_guard<std::mutex> lock(g_sharedEventMutex);
        for (auto &kv : g_sharedEventMap) {
            auto &st = kv.second;
            if (st.waiters.empty() || st.eventId == 0) continue;
            const uint64_t kvVal = hm_iokit_shared_event_value(st.eventId);
            if (kvVal > st.signaledValue) {
                st.signaledValue = kvVal;
            }
            for (auto wit = st.waiters.begin(); wit != st.waiters.end(); ) {
                if (st.signaledValue >= wit->value) {
                    void *evRetained = kv.first ? CallObject(kv.first, "retain") : nullptr;
                    ready.push_back({evRetained, wit->value, wit->block});
                    wit = st.waiters.erase(wit);
                } else {
                    ++wit;
                }
            }
        }
    }
    g_lastDrainedSharedEventGen.store(curGen, std::memory_order_release);
    for (const auto &cb : ready) {
        if (cb.block) {
            InvokeMetalBlock2(cb.block, cb.eventObj, reinterpret_cast<void *>(static_cast<uintptr_t>(cb.value)));
            CallVoid(cb.block, "release");
        }
        if (cb.eventObj) {
            CallVoid(cb.eventObj, "release");
        }
    }
}

void *DeviceNewSharedEvent(void *self, void *)
{
    void *cls = GetClass("HarmoniosMetalSharedEvent");
    if (!cls) return nullptr;
    void *obj = CallObject(CallObject(cls, "alloc"), "init");
    if (!obj) return nullptr;
    void *retainedDevice = self ? CallObject(self, "retain") : nullptr;
    const uint32_t ownerPid = hm::probe::CurrentSession().logicalPid;
    bool ownsMachPort = false;
    const uint32_t reqPort = AllocateGuestSharedEventPort(&ownsMachPort);
    uint32_t finalPort = reqPort;
    const uint64_t eventId = hm_iokit_shared_event_register(ownerPid, reqPort, &finalPort);
    {
        std::lock_guard<std::mutex> lock(g_sharedEventMutex);
        auto &st = g_sharedEventMap[obj];
        st.device = retainedDevice;
        st.label = nullptr;
        st.signaledValue = 0;
        st.eventId = eventId;
        st.eventPort = finalPort;
        st.ownerPid = ownerPid;
        st.ownsMachPort = ownsMachPort;
    }
#if HM_CA_HAS_HILOG
    static std::atomic<uint32_t> sEvLogs {0};
    if (sEvLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMetalLayer",
            "DeviceNewSharedEvent pid=%{public}u ev=%{public}p port=0x%{public}x id=%{public}llu",
            ownerPid, obj, finalPort, static_cast<unsigned long long>(eventId));
    }
#endif
    return obj;
}

void *DeviceNewSharedEventWithOptions(void *self, void *cmd, uint64_t)
{
    return DeviceNewSharedEvent(self, cmd);
}

void *DeviceNewSharedEventWithHandle(void *self, void *cmd, void *handle)
{
    if (handle) {
        std::lock_guard<std::mutex> lock(g_sharedEventMutex);
        if (g_sharedEventMap.find(handle) != g_sharedEventMap.end()) {
            return CallObject(handle, "retain");
        }
    }
    return DeviceNewSharedEvent(self, cmd);
}

void *DeviceNewSharedEventWithMachPort(void *self, void *cmd, uint32_t port)
{
    if (port == 0) {
        return DeviceNewSharedEvent(self, cmd);
    }
    void *cls = GetClass("HarmoniosMetalSharedEvent");
    if (!cls) return nullptr;
    void *obj = CallObject(CallObject(cls, "alloc"), "init");
    if (!obj) return nullptr;
    void *retainedDevice = self ? CallObject(self, "retain") : nullptr;
    const uint32_t ownerPid = hm::probe::CurrentSession().logicalPid;
    uint32_t finalPort = port;
    uint64_t eventId = hm_iokit_shared_event_lookup(ownerPid, port);
    if (eventId != 0) {
        (void)hm_iokit_shared_event_retain(eventId, ownerPid, port);
    } else {
        eventId = hm_iokit_shared_event_register(ownerPid, port, &finalPort);
    }
    const uint64_t curVal = hm_iokit_shared_event_value(eventId);
    {
        std::lock_guard<std::mutex> lock(g_sharedEventMutex);
        auto &st = g_sharedEventMap[obj];
        st.device = retainedDevice;
        st.label = nullptr;
        st.signaledValue = curVal;
        st.eventId = eventId;
        st.eventPort = finalPort;
        st.ownerPid = ownerPid;
        st.ownsMachPort = false;
    }
    return obj;
}

uint32_t SharedEventPort(void *self, void *)
{
    std::lock_guard<std::mutex> lock(g_sharedEventMutex);
    auto it = g_sharedEventMap.find(self);
    return it != g_sharedEventMap.end() ? it->second.eventPort : 0;
}

void *SharedEventDevice(void *self, void *)
{
    std::lock_guard<std::mutex> lock(g_sharedEventMutex);
    auto it = g_sharedEventMap.find(self);
    return it != g_sharedEventMap.end() ? it->second.device : nullptr;
}

void *SharedEventLabel(void *self, void *)
{
    std::lock_guard<std::mutex> lock(g_sharedEventMutex);
    auto it = g_sharedEventMap.find(self);
    return it != g_sharedEventMap.end() ? it->second.label : nullptr;
}

void SharedEventSetLabel(void *self, void *, void *label)
{
    void *copied = label ? CallObject(label, "copy") : nullptr;
    void *old = nullptr;
    {
        std::lock_guard<std::mutex> lock(g_sharedEventMutex);
        auto it = g_sharedEventMap.find(self);
        if (it != g_sharedEventMap.end()) {
            old = it->second.label;
            it->second.label = copied;
            copied = nullptr;
        }
    }
    if (old) CallVoid(old, "release");
    if (copied) CallVoid(copied, "release");
}

uint64_t SharedEventSignaledValue(void *self, void *)
{
    uint64_t localVal = 0;
    uint64_t eventId = 0;
    {
        std::lock_guard<std::mutex> lock(g_sharedEventMutex);
        auto it = g_sharedEventMap.find(self);
        if (it != g_sharedEventMap.end()) {
            localVal = it->second.signaledValue;
            eventId = it->second.eventId;
        }
    }
    if (eventId != 0) {
        const uint64_t kernelVal = hm_iokit_shared_event_value(eventId);
        if (kernelVal > localVal) localVal = kernelVal;
    }
    return localVal;
}

void SharedEventSetSignaledValue(void *self, void *, uint64_t value)
{
    std::vector<SharedEventWaiter> ready;
    uint64_t eventId = 0;
    uint64_t newVal = value;
    {
        std::lock_guard<std::mutex> lock(g_sharedEventMutex);
        auto it = g_sharedEventMap.find(self);
        if (it == g_sharedEventMap.end()) return;
        eventId = it->second.eventId;
        if (value > it->second.signaledValue) {
            it->second.signaledValue = value;
        }
        newVal = it->second.signaledValue;
        auto &waiters = it->second.waiters;
        for (auto wit = waiters.begin(); wit != waiters.end(); ) {
            if (newVal >= wit->value) {
                ready.push_back(*wit);
                wit = waiters.erase(wit);
            } else {
                ++wit;
            }
        }
    }
    if (eventId != 0) {
        (void)hm_iokit_shared_event_signal(eventId, newVal);
    }
    for (const auto &w : ready) {
        if (w.block) {
            InvokeMetalBlock2(w.block, self, reinterpret_cast<void *>(static_cast<uintptr_t>(w.value)));
            CallVoid(w.block, "release");
        }
    }
}

bool SharedEventWaitUntilSignaledValue(void *self, void *, uint64_t value, uint64_t timeoutMs)
{
    uint64_t eventId = 0;
    {
        std::lock_guard<std::mutex> lock(g_sharedEventMutex);
        auto it = g_sharedEventMap.find(self);
        if (it == g_sharedEventMap.end()) return true;
        if (it->second.signaledValue >= value) return true;
        eventId = it->second.eventId;
    }
    if (eventId == 0) return false;
    bool ok = false;
    {
        GraphicsWaitScope wait;
        ok = hm_iokit_shared_event_wait(eventId, value, timeoutMs);
    }
    if (ok) {
        const uint64_t kv = hm_iokit_shared_event_value(eventId);
        std::lock_guard<std::mutex> lock(g_sharedEventMutex);
        auto it = g_sharedEventMap.find(self);
        if (it != g_sharedEventMap.end() && kv > it->second.signaledValue) {
            it->second.signaledValue = kv;
        }
    }
    return ok;
}

void SharedEventNotifyListener(void *self, void *, void *, uint64_t value, void *block)
{
    if (!self || !block) return;
    bool alreadyReady = false;
    void *copied = nullptr;
    {
        std::lock_guard<std::mutex> lock(g_sharedEventMutex);
        auto it = g_sharedEventMap.find(self);
        if (it == g_sharedEventMap.end()) {
            alreadyReady = true;
        } else {
            if (it->second.eventId != 0) {
                const uint64_t kv = hm_iokit_shared_event_value(it->second.eventId);
                if (kv > it->second.signaledValue) {
                    it->second.signaledValue = kv;
                }
            }
            if (it->second.signaledValue >= value) {
                alreadyReady = true;
            } else {
                copied = CallObject(block, "copy");
                it->second.waiters.push_back({value, copied});
            }
        }
    }
    if (alreadyReady) {
        InvokeMetalBlock2(block, self, reinterpret_cast<void *>(static_cast<uintptr_t>(value)));
    } else {
#if defined(__aarch64__) && !defined(__APPLE__)
        EnsureCommandBufferCompletionThread();
        {
            std::lock_guard<std::mutex> lock(Renderer().cbCompleteMutex);
            ++Renderer().cbCompleteNotifySeq;
        }
        Renderer().cbCompleteCv.notify_one();
#endif
    }
}

void *SharedEventNewHandle(void *self, void *)
{
    return self ? CallObject(self, "retain") : nullptr;
}

void SharedEventDealloc(void *self, void *)
{
    SharedEventState st {};
    {
        std::lock_guard<std::mutex> lock(g_sharedEventMutex);
        auto it = g_sharedEventMap.find(self);
        if (it != g_sharedEventMap.end()) {
            st = std::move(it->second);
            g_sharedEventMap.erase(it);
        }
    }
    if (st.eventId != 0 || st.eventPort != 0) {
        hm_iokit_shared_event_unregister(st.ownerPid, st.eventPort, st.eventId);
    }
#if !defined(__APPLE__)
    if (st.ownsMachPort && st.eventPort != 0 && Renderer().runtime.dlsym) {
        void *const rtldDefault = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
        using MachPortDestroyFn = int (*)(uint32_t, uint32_t);
        auto *taskSelfPtr = static_cast<const uint32_t *>(
            Renderer().runtime.dlsym(rtldDefault, "mach_task_self_"));
        auto destroyFn = CodePointer<MachPortDestroyFn>(reinterpret_cast<uint64_t>(
            Renderer().runtime.dlsym(rtldDefault, "mach_port_destroy")));
        if (destroyFn) {
            const uint32_t taskPort = (taskSelfPtr && *taskSelfPtr) ? *taskSelfPtr : 0x103u;
            hm::probe::SyncCurrentGuestX18();
            (void)destroyFn(taskPort, st.eventPort);
        }
    }
#endif
    for (const auto &w : st.waiters) {
        if (w.block) CallVoid(w.block, "release");
    }
    if (st.label) CallVoid(st.label, "release");
    if (st.device) CallVoid(st.device, "release");
    void *nsobject = GetClass("NSObject");
    void *dealloc = nsobject ? Renderer().runtime.class_getMethodImplementation(nsobject, Selector("dealloc")) : nullptr;
    if (dealloc) {
        using Dispose = void (*)(void *, void *);
        CodePointer<Dispose>(reinterpret_cast<uint64_t>(dealloc))(self, Selector("dealloc"));
    } else {
        Renderer().runtime.object_dispose(self);
    }
}

void CommandBufferWait(void *self, void *)
{
    const auto handle = Handle(self);
    int result;
    {
        GraphicsWaitScope wait;
        result = hm_metal_objc_command_buffer_wait(handle, 60000);
    }
    if (result != 0)
        Log("ERROR", "command buffer wait: " + BridgeError());
    else DrainReadyCommandBuffers();
}

void CommandBufferWaitScheduled(void *self, void *)
{
    // A completed wait is stronger than the requested scheduled wait and does
    // not claim scheduling earlier than the runtime can prove it.
    CommandBufferWait(self, nullptr);
}

uint64_t CommandBufferStatus(void *self, void *)
{
    const int32_t status = hm_metal_objc_command_buffer_status(Handle(self));
    return status < 0 ? 5 : static_cast<uint64_t>(status);
}

void CommandBufferSetResponsibleTaskIDs(void *self, void *, const uint32_t *ids, uint32_t count)
{
    if ((count != 0 && !ids) || count > 4096) {
        t_facadeError = "invalid responsible task ID array";
        Log("ERROR", t_facadeError);
        return;
    }
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto found = Renderer().handles.find(self);
    if (found == Renderer().handles.end() || found->second.kind != FacadeKind::CommandBuffer) {
        t_facadeError = "responsible task IDs target a non-command-buffer object";
        Log("ERROR", t_facadeError);
        return;
    }
    // This is task-attribution metadata, not a GPU command. Keep an owned copy
    // for the command buffer's lifetime instead of retaining Apple's pointer.
    if (count == 0) {
        found->second.responsibleTaskIds.clear();
    } else {
        found->second.responsibleTaskIds.assign(ids, ids + count);
    }
    Log("INFO", "command buffer responsible task IDs count=" + std::to_string(count));
}

void CommandBufferSetProtectionOptions(void *self, void *, uint64_t options)
{
    if (hm_metal_objc_command_buffer_set_protection_options(Handle(self), options) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "setProtectionOptions: " + t_facadeError);
        return;
    }
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto found = Renderer().handles.find(self);
    if (found != Renderer().handles.end() && found->second.kind == FacadeKind::CommandBuffer)
        found->second.protectionOptions = options;
}

uint64_t CommandBufferProtectionOptions(void *self, void *)
{
    return CommandBufferProtection(self);
}

void CommandBufferPresentDrawable(void *self, void *, void *drawable)
{
    if (!self || !drawable) return;
    void *retained = CallObject(drawable, "retain");
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto found = Renderer().handles.find(self);
    if (found != Renderer().handles.end() && found->second.kind == FacadeKind::CommandBuffer) {
        found->second.presentDrawables.push_back(retained);
    } else if (retained) {
        CallVoid(retained, "release");
    }
}

void CommandBufferPresentDrawableAtTime(void *self, void *, void *drawable, double)
{
    CommandBufferPresentDrawable(self, nullptr, drawable);
}

void CommandBufferPresentDrawableAfterMinDuration(void *self, void *, void *drawable, double)
{
    CommandBufferPresentDrawable(self, nullptr, drawable);
}

void *CommandBufferBlitEncoder(void *self, void *)
{
    uint64_t encoder = hm_metal_objc_command_buffer_blit_encoder(Handle(self));
    if (!encoder) {
        t_facadeError = BridgeError();
        Log("ERROR", "blitCommandEncoder: " + t_facadeError);
        return nullptr;
    }
#if HM_CA_HAS_HILOG
    static std::atomic<unsigned> blitLogs {0};
    if (blitLogs.fetch_add(1, std::memory_order_relaxed) < 4) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMetalLayer",
            "MTLCommandBuffer blitCommandEncoder ok cb=%{public}llu enc=%{public}llu",
            static_cast<unsigned long long>(Handle(self)), static_cast<unsigned long long>(encoder));
    }
#endif
    return Autorelease(MakeFacade(FacadeKind::BlitEncoder, encoder, self));
}

void *CommandBufferBlitEncoderDescriptor(void *self, void *, void *)
{
    return CommandBufferBlitEncoder(self, nullptr);
}

void *CommandBufferComputeEncoderDispatchType(void *self, void *, uint64_t dispatchType)
{
    uint64_t encoder = hm_metal_objc_command_buffer_compute_encoder(Handle(self), dispatchType);
    if (!encoder) {
        t_facadeError = BridgeError();
        Log("ERROR", "computeCommandEncoder: " + t_facadeError);
#if HM_CA_HAS_HILOG
        static std::atomic<unsigned> compEncErrLogs {0};
        if (compEncErrLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosMetalLayer",
                "MTLCommandBuffer computeCommandEncoder failed cb=%{public}llu err=%{public}s",
                static_cast<unsigned long long>(Handle(self)), t_facadeError.c_str());
        }
#endif
        return nullptr;
    }
#if HM_CA_HAS_HILOG
    static std::atomic<unsigned> compEncLogs {0};
    if (compEncLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMetalLayer",
            "MTLCommandBuffer computeCommandEncoder ok cb=%{public}llu enc=%{public}llu dt=%{public}llu",
            static_cast<unsigned long long>(Handle(self)),
            static_cast<unsigned long long>(encoder),
            static_cast<unsigned long long>(dispatchType));
    }
#endif
    void *facade = MakeFacade(FacadeKind::ComputeEncoder, encoder, self);
    if (facade) {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        auto it = Renderer().handles.find(facade);
        if (it != Renderer().handles.end()) {
            it->second.computeDispatchType = (dispatchType == 1) ? 1 : 0;
        }
    }
    return Autorelease(facade);
}

void *CommandBufferComputeEncoder(void *self, void *)
{
    return CommandBufferComputeEncoderDispatchType(self, nullptr, 0);
}

void *CommandBufferComputeEncoderDescriptor(void *self, void *, void *descriptor)
{
    const uint64_t dt = descriptor ? CallUint(descriptor, "dispatchType") : 0;
    return CommandBufferComputeEncoderDispatchType(self, nullptr, dt);
}

void *CommandBufferRenderEncoder(void *self, void *, void *descriptor)
{
#if HM_CA_HAS_HILOG
    static std::atomic<unsigned> renderEncLogs {0};
    if (renderEncLogs.fetch_add(1, std::memory_order_relaxed) < 6) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMetalLayer",
            "MTLCommandBuffer renderCommandEncoderWithDescriptor cb=%{public}llu desc=%{public}p",
            static_cast<unsigned long long>(Handle(self)), descriptor);
    }
#endif
    if (!descriptor) {
        t_facadeError = "renderCommandEncoderWithDescriptor received nil";
        Log("ERROR", t_facadeError);
        return nullptr;
    }
    void *attachments = CallObject(descriptor, "colorAttachments");
    void *depth = CallObject(descriptor, "depthAttachment");
    void *stencil = CallObject(descriptor, "stencilAttachment");
    HmMetalRenderPassInfoEx info {};
    info.render_target_array_length = CallUint(descriptor, "renderTargetArrayLength");
    info.render_target_width = CallUint(descriptor, "renderTargetWidth");
    info.render_target_height = CallUint(descriptor, "renderTargetHeight");
    info.default_raster_sample_count = CallUint(descriptor, "defaultRasterSampleCount");
    void *firstTexture = nullptr;
    for (uint64_t index = 0; attachments && index < std::size(info.colors); ++index) {
        void *attachment = CallObjects(attachments, "objectAtIndexedSubscript:", reinterpret_cast<void *>(index));
        if (!attachment) continue;
        void *texture = CallObject(attachment, "texture");
        if (!texture) continue;
        if (Kind(texture) != FacadeKind::Texture) {
            t_facadeError = "render pass requires real color attachment textures";
            Log("ERROR", t_facadeError);
            return nullptr;
        }
        if (!firstTexture) firstTexture = texture;
        {
            std::lock_guard<std::mutex> lock(Renderer().handleMutex);
            auto texIt = Renderer().handles.find(texture);
            if (texIt != Renderer().handles.end() && texIt->second.iosurfaceId != 0) {
                auto cbIt = Renderer().handles.find(self);
                if (cbIt != Renderer().handles.end()) {
                    const uint32_t sid = texIt->second.iosurfaceId;
                    auto &list = cbIt->second.writtenIosurfaceIds;
                    if (std::find(list.begin(), list.end(), sid) == list.end()) {
                        list.push_back(sid);
                    }
                }
            }
        }
        const auto clear = CallClearColor(attachment, "clearColor");
        auto &slot = info.colors[index];
        slot.base = {
            Handle(texture), CallUint(attachment, "level"), CallUint(attachment, "slice"),
            CallUint(attachment, "depthPlane"), CallUint(attachment, "loadAction"),
            CallUint(attachment, "storeAction"), CallUint(attachment, "storeActionOptions"),
            clear.red, clear.green, clear.blue, clear.alpha,
        };
        if (void *resolveTex = CallObject(attachment, "resolveTexture")) {
            if (Kind(resolveTex) == FacadeKind::Texture) {
                slot.resolve_texture = Handle(resolveTex);
                slot.resolve_level = CallUint(attachment, "resolveLevel");
                slot.resolve_slice = CallUint(attachment, "resolveSlice");
                slot.resolve_depth_plane = CallUint(attachment, "resolveDepthPlane");
            }
        }
    }
    if (depth) {
        if (void *dTex = CallObject(depth, "texture")) {
            if (Kind(dTex) == FacadeKind::Texture) {
                info.depth.texture = Handle(dTex);
                info.depth.level = CallUint(depth, "level");
                info.depth.slice = CallUint(depth, "slice");
                info.depth.depth_plane = CallUint(depth, "depthPlane");
                info.depth.load_action = CallUint(depth, "loadAction");
                info.depth.store_action = CallUint(depth, "storeAction");
                info.depth.store_action_options = CallUint(depth, "storeActionOptions");
                info.depth.clear_depth = CallDouble(depth, "clearDepth");
                if (void *rTex = CallObject(depth, "resolveTexture")) {
                    if (Kind(rTex) == FacadeKind::Texture) {
                        info.depth.resolve_texture = Handle(rTex);
                        info.depth.resolve_level = CallUint(depth, "resolveLevel");
                        info.depth.resolve_slice = CallUint(depth, "resolveSlice");
                        info.depth.resolve_depth_plane = CallUint(depth, "resolveDepthPlane");
                    }
                }
            }
        }
    }
    if (stencil) {
        if (void *sTex = CallObject(stencil, "texture")) {
            if (Kind(sTex) == FacadeKind::Texture) {
                info.stencil.texture = Handle(sTex);
                info.stencil.level = CallUint(stencil, "level");
                info.stencil.slice = CallUint(stencil, "slice");
                info.stencil.depth_plane = CallUint(stencil, "depthPlane");
                info.stencil.load_action = CallUint(stencil, "loadAction");
                info.stencil.store_action = CallUint(stencil, "storeAction");
                info.stencil.store_action_options = CallUint(stencil, "storeActionOptions");
                info.stencil.clear_stencil = static_cast<uint32_t>(CallUint(stencil, "clearStencil"));
                if (void *rTex = CallObject(stencil, "resolveTexture")) {
                    if (Kind(rTex) == FacadeKind::Texture) {
                        info.stencil.resolve_texture = Handle(rTex);
                        info.stencil.resolve_level = CallUint(stencil, "resolveLevel");
                        info.stencil.resolve_slice = CallUint(stencil, "resolveSlice");
                        info.stencil.resolve_depth_plane = CallUint(stencil, "resolveDepthPlane");
                    }
                }
            }
        }
    }
    if (!firstTexture && !info.depth.texture && !info.stencil.texture) {
        t_facadeError = "render pass requires at least one attachment texture";
        Log("ERROR", t_facadeError);
        return nullptr;
    }
#ifdef HM_CA_SNAPSHOT_CANDIDATE
    uint64_t snapshotTarget = 0;
    const auto &color = info.colors[0].base;
    HmMetalTextureInfo textureInfo {};
    if (firstTexture && color.texture && !info.depth.texture && !info.stencil.texture &&
        GetTextureInfo(firstTexture, textureInfo) &&
        textureInfo.pixel_format == 80 && textureInfo.sample_count == 1 &&
        color.store_action == 1 && !color.level && !color.slice && !color.depth_plane &&
        info.render_target_array_length <= 1 &&
        std::none_of(std::begin(info.colors) + 1, std::end(info.colors), [](const auto &slot) { return slot.base.texture; })) {
        // The fragment input must be separate from the current attachment.
        // Encode the copy before opening the new render pass to preserve
        // command-buffer ordering in the Vulkan backend.
        snapshotTarget = hm_metal_objc_texture_copy_on_command_buffer(color.texture, Handle(self));
    }
#endif
    uint64_t encoder = hm_metal_objc_command_buffer_render_encoder_ex(Handle(self), &info);
    if (!encoder) {
#ifdef HM_CA_SNAPSHOT_CANDIDATE
        if (snapshotTarget) hm_metal_objc_texture_release(snapshotTarget);
#endif
        t_facadeError = BridgeError();
        Log("ERROR", "renderCommandEncoderWithDescriptor: " + t_facadeError);
        return nullptr;
    }
    Log("INFO", "real renderCommandEncoderWithDescriptor opened");
    void *facade = MakeFacade(FacadeKind::RenderEncoder, encoder, self);
#ifdef HM_CA_SNAPSHOT_CANDIDATE
    if (!facade && snapshotTarget) hm_metal_objc_texture_release(snapshotTarget);
#endif
    if (facade) {
        RenderGeometry encGeom {};
        {
            std::lock_guard<std::mutex> lock(Renderer().handleMutex);
            auto &entry = Renderer().handles.at(facade);
            if (firstTexture) {
                auto foundTex = Renderer().handles.find(firstTexture);
                if (foundTex != Renderer().handles.end()) {
                    entry.geometry = foundTex->second.geometry;
                    encGeom = entry.geometry;
                }
            }
#ifdef HM_CA_SNAPSHOT_CANDIDATE
            entry.snapshotTarget = snapshotTarget;
            entry.auditTargetHandle = color.texture;
            entry.auditTargetWidth = textureInfo.width;
            entry.auditTargetHeight = textureInfo.height;
#endif
        }
        t_activeEnc = {facade, encoder, encGeom, MonotonicNsFast()};
        gMetalPerf.encoders.fetch_add(1, std::memory_order_relaxed);
    }
    {
        FastSpinGuard guard;
        g_encCache.reset(facade);
    }
    if (facade && firstTexture && info.colors[0].base.texture) {
        HmMetalTextureInfo tinfo {};
        const bool isScreenTarget = GetTextureInfo(firstTexture, tinfo) &&
            (tinfo.pixel_format == 80 || tinfo.pixel_format == 81) &&
            tinfo.sample_count == 1 && tinfo.width >= 300 && tinfo.height >= 300;
        if (isScreenTarget) {
            gGlassTargetWidth.store(static_cast<uint32_t>(tinfo.width), std::memory_order_relaxed);
            gGlassTargetHeight.store(static_cast<uint32_t>(tinfo.height), std::memory_order_relaxed);
            if (gGlassAnyRegistered.load(std::memory_order_relaxed)) {
                std::lock_guard<std::mutex> glock(gGlassMutex);
                GlassEncoderState st {};
                st.passInfo = info;
                st.passInfo.colors[0].base.load_action = 1; // MTLLoadActionLoad on resume
                if (st.passInfo.depth.texture) st.passInfo.depth.load_action = 1;
                if (st.passInfo.stencil.texture) st.passInfo.stencil.load_action = 1;
                st.cmdBufFacade = self;
                st.targetTexture = info.colors[0].base.texture;
                gGlassEncoders[facade] = std::move(st);
                gGlassFrameEpoch.fetch_add(1, std::memory_order_relaxed);
            }
        }
    }
    return Autorelease(facade);
}

void EncoderSetLabel(void *self, void *, void *label)
{
    Log("INFO", "encoder setLabel");
    void *retained = label ? CallObject(label, "retain") : nullptr;
    void *previous = nullptr;
    {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        auto found = Renderer().handles.find(self);
        if (found == Renderer().handles.end() || found->second.kind != FacadeKind::RenderEncoder) {
            if (retained) CallVoid(retained, "release");
            t_facadeError = "setLabel called on an ended or invalid render encoder";
            Log("ERROR", t_facadeError);
            return;
        }
        previous = found->second.label;
        found->second.label = retained;
    }
    if (previous) CallVoid(previous, "release");
}

void *EncoderLabel(void *self, void *)
{
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto found = Renderer().handles.find(self);
    return found != Renderer().handles.end() && found->second.kind == FacadeKind::RenderEncoder
        ? found->second.label : nullptr;
}

void EncoderSetViewport(void *self, void *, MTLViewport viewport)
{
    RenderGeometry geometry;
    {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        auto found = Renderer().handles.find(self);
        if (found != Renderer().handles.end()) geometry = found->second.geometry;
    }
    // Only the final app-window target carries this mapping. Intermediate
    // render textures and ordinary Metal command encoders keep pixel units.
    viewport.originX *= geometry.scaleX;
    viewport.originY *= geometry.scaleY;
    viewport.width *= geometry.scaleX;
    viewport.height *= geometry.scaleY;
    // CARenderer truncates non-integer logical bounds (e.g. 2860 / 3.5 = 817.14
    // -> 817.0), leaving a sub-point gap at the bottom/right edge (817 * 3.5 =
    // 2859.5) so Vulkan's top-left rule misses the last pixel row (y = 2859).
    if (geometry.width && geometry.height &&
            viewport.originX == 0.0 && viewport.originY == 0.0) {
        if (viewport.width < geometry.width &&
                geometry.width - viewport.width <= geometry.scaleX) {
            viewport.width = geometry.width;
        }
        if (viewport.height < geometry.height &&
                geometry.height - viewport.height <= geometry.scaleY) {
            viewport.height = geometry.height;
        }
    }
#ifdef HM_CA_SNAPSHOT_CANDIDATE
    {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        if (auto found = Renderer().handles.find(self); found != Renderer().handles.end())
            found->second.originalViewport = {viewport.originX, viewport.originY, viewport.width,
                viewport.height, viewport.znear, viewport.zfar};
    }
#endif
    if (FacadeVerbose()) {
        std::ostringstream debug;
        debug << "encoder setViewport " << viewport.originX << ',' << viewport.originY << ' '
              << viewport.width << 'x' << viewport.height << " depth " << viewport.znear << ".." << viewport.zfar;
        Log("INFO", debug.str());
    }
    if (hm_metal_objc_encoder_set_viewport(Handle(self), viewport.originX, viewport.originY,
            viewport.width, viewport.height, viewport.znear, viewport.zfar) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "setViewport: " + t_facadeError);
    } else if (gGlassAnyRegistered.load(std::memory_order_relaxed)) {
        std::lock_guard<std::mutex> glock(gGlassMutex);
        if (auto it = gGlassEncoders.find(self); it != gGlassEncoders.end()) {
            it->second.hasViewport = true;
            it->second.viewport[0] = viewport.originX;
            it->second.viewport[1] = viewport.originY;
            it->second.viewport[2] = viewport.width;
            it->second.viewport[3] = viewport.height;
            it->second.viewport[4] = viewport.znear;
            it->second.viewport[5] = viewport.zfar;
        }
    }
}

void EncoderSetScissor(void *self, void *, MTLScissorRect rect)
{
    RenderGeometry geometry;
    {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        auto found = Renderer().handles.find(self);
        if (found != Renderer().handles.end()) geometry = found->second.geometry;
    }
    if (geometry.width && geometry.height) {
        const auto clip = [](double value, uint32_t extent) {
            return std::max(0.0, std::min(value, static_cast<double>(extent)));
        };
        const double x = clip(std::floor(rect.x * geometry.scaleX), geometry.width);
        const double y = clip(std::floor(rect.y * geometry.scaleY), geometry.height);
        const double right = clip(std::ceil((double(rect.x) + rect.width) * geometry.scaleX), geometry.width);
        const double bottom = clip(std::ceil((double(rect.y) + rect.height) * geometry.scaleY), geometry.height);
        rect = {uint64_t(x), uint64_t(y), uint64_t(std::max(0.0, right - x)), uint64_t(std::max(0.0, bottom - y))};
    }
    if (hm_metal_objc_encoder_set_scissor(Handle(self), rect.x, rect.y, rect.width, rect.height) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "setScissorRect: " + t_facadeError);
    } else if (gGlassAnyRegistered.load(std::memory_order_relaxed)) {
        std::lock_guard<std::mutex> glock(gGlassMutex);
        if (auto it = gGlassEncoders.find(self); it != gGlassEncoders.end()) {
            it->second.hasScissor = true;
            it->second.scissor[0] = rect.x;
            it->second.scissor[1] = rect.y;
            it->second.scissor[2] = rect.width;
            it->second.scissor[3] = rect.height;
        }
    }
}

void EncoderSetBufferOffset(void *self, uint64_t offset, uint64_t index, bool fragment)
{
    gMetalPerf.buffers.fetch_add(1, std::memory_order_relaxed);
    if (hm_metal_objc_encoder_set_buffer_offset(FastEncoderHandle(self), offset, index, fragment ? 1 : 0) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "set buffer offset: " + t_facadeError);
    } else {
        if (index < 32 && gGlassAnyRegistered.load(std::memory_order_relaxed)) {
            std::lock_guard<std::mutex> glock(gGlassMutex);
            if (auto it = gGlassEncoders.find(self); it != gGlassEncoders.end()) {
                auto &slot = fragment ? it->second.fBuf[index] : it->second.vBuf[index];
                slot.offset = offset;
                slot.isBytes = false;
            }
        }
#ifdef HM_CA_SNAPSHOT_CANDIDATE
        if (!fragment && index >= 1 && index <= 3 && gAnySnapshotOrAuditPipeline.load(std::memory_order_relaxed)) {
            std::lock_guard<std::mutex> lock(Renderer().handleMutex);
            Renderer().handles.at(self).auditVertexOffsets[index - 1] = offset;
        }
#endif
    }
}

#ifdef HM_CA_SNAPSHOT_CANDIDATE
void AuditIndexedPositions(void *self, void *indexBuffer, uint64_t offset, uint64_t count)
{
    const auto frame = Renderer().layerTarget.frames.load(std::memory_order_relaxed);
    if (!count || count > 96 || frame > 5) return;
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    const auto &entry = Renderer().handles.at(self);
    if (!entry.auditPositions) return;
    const auto vb = Renderer().handles.find(entry.auditVertexBuffers[0]);
    const auto ib = Renderer().handles.find(indexBuffer);
    if (vb == Renderer().handles.end() || vb->second.kind != FacadeKind::Buffer ||
        ib == Renderer().handles.end()) return;
    const auto ilen = hm_metal_objc_buffer_length(ib->second.handle);
    const auto vlen = hm_metal_objc_buffer_length(vb->second.handle);
    const auto base = entry.auditVertexOffsets[0];
    if (offset > ilen || count * 2 > ilen - offset || base > vlen || vlen - base < 16) return;
    const auto *indices = static_cast<const uint8_t *>(hm_metal_objc_buffer_contents(ib->second.handle));
    const auto *vertices = static_cast<const uint8_t *>(hm_metal_objc_buffer_contents(vb->second.handle));
    if (!indices || !vertices) return;
    uint64_t hash = 14695981039346656037ULL;
    uint64_t vertexHash = hash;
    bool fullVertex = true;
    std::array<float, 2> minimum {}, maximum {};
    bool finitePositions = true;
    for (uint64_t i = 0; i < count; ++i) {
        uint16_t index;
        std::memcpy(&index, indices + offset + i * 2, 2);
        if (index * 48ULL > vlen - base - 16) return;
        const auto *position = vertices + base + index * 48ULL;
        std::array<float, 2> xy;
        std::memcpy(xy.data(), position, sizeof(xy));
        for (size_t axis = 0; axis < xy.size(); ++axis) {
            if (!std::isfinite(xy[axis])) finitePositions = false;
            minimum[axis] = i ? std::min(minimum[axis], xy[axis]) : xy[axis];
            maximum[axis] = i ? std::max(maximum[axis], xy[axis]) : xy[axis];
        }
        for (unsigned j = 0; j < 16; ++j) hash = (hash ^ position[j]) * 1099511628211ULL;
        if (vlen - base - index * 48ULL < 48) fullVertex = false;
        else for (unsigned j = 0; j < 40; ++j) vertexHash = (vertexHash ^ position[j]) * 1099511628211ULL;
    }
    const auto constantHash = [&](size_t slot, uint64_t size) -> std::string {
        const auto it = Renderer().handles.find(entry.auditVertexBuffers[slot - 1]);
        if (it == Renderer().handles.end() || it->second.kind != FacadeKind::Buffer) return "-";
        const auto length = hm_metal_objc_buffer_length(it->second.handle);
        const auto start = entry.auditVertexOffsets[slot - 1];
        if (start > length || size > length - start) return "-";
        const auto *bytes = static_cast<const uint8_t *>(hm_metal_objc_buffer_contents(it->second.handle));
        if (!bytes) return "-";
        uint64_t value = 14695981039346656037ULL;
        for (uint64_t i = 0; i < size; ++i) value = (value ^ bytes[start + i]) * 1099511628211ULL;
        return std::to_string(value);
    };
    std::ostringstream inputs;
    for (size_t slot = 0; slot < entry.auditFragmentTextures.size(); ++slot) {
        if (const auto texture = entry.auditFragmentTextures[slot]) inputs << slot << ':' << texture << ',';
    }
    std::ostringstream bounds;
    if (count && finitePositions) bounds << minimum[0] << ',' << minimum[1] << ':' << maximum[0] << ',' << maximum[1];
    Log("INFO", "CA vertex audit frame=" + std::to_string(frame) + " offset=" + std::to_string(offset) +
        " count=" + std::to_string(count) + " positionHash=" + std::to_string(hash) +
        " vertex40Hash=" + (fullVertex ? std::to_string(vertexHash) : "-") +
        " slot2Hash=" + constantHash(2, 64) + " slot3Hash=" + constantHash(3, 16) +
        " target=" + std::to_string(entry.auditTargetWidth) + "x" + std::to_string(entry.auditTargetHeight) +
        " fragment=" + entry.auditPipelineName.data() + " xy=" + bounds.str() +
        " targetHandle=" + std::to_string(entry.auditTargetHandle) + " boundTextures=" + inputs.str());
}
#endif

void EncoderSetVertexBufferOffset(void *self, void *, uint64_t offset, uint64_t index)
{
    EncoderSetBufferOffset(self, offset, index, false);
}

void EncoderSetFragmentBufferOffset(void *self, void *, uint64_t offset, uint64_t index)
{
    EncoderSetBufferOffset(self, offset, index, true);
}

void EncoderDrawIndexed(void *self, void *, uint64_t primitive, uint64_t count,
    uint64_t indexType, void *indexBuffer, uint64_t indexOffset)
{
    gMetalPerf.draws.fetch_add(1, std::memory_order_relaxed);
    FacadeSlotTimer profileTimer(0);
    if (gGlassAnyRegistered.load(std::memory_order_relaxed) && TryRunInlineGlassDraw(self)) return;
    uint64_t ibHandle = 0;
    FacadeKind ibKind = FacadeKind::Count;
    LookupHandleFast(indexBuffer, ibHandle, ibKind);
    if (ibKind != FacadeKind::Buffer) {
        t_facadeError = "indexed draw received an invalid index buffer";
        Log("ERROR", t_facadeError);
        return;
    }
    const auto encoder = FastEncoderHandle(self);
#ifdef HM_CA_SNAPSHOT_CANDIDATE
    bool snapshot = false;
    if (gAnySnapshotOrAuditPipeline.load(std::memory_order_relaxed)) {
        if (primitive == 3 && indexType == 0) AuditIndexedPositions(self, indexBuffer, indexOffset, count);
        bool slotOccupied = false;
        uint64_t target = 0;
        std::array<double, 6> viewport {};
        {
            std::lock_guard<std::mutex> lock(Renderer().handleMutex);
            const auto &entry = Renderer().handles.at(self);
            snapshot = entry.snapshotPipeline;
            target = entry.snapshotTarget;
            slotOccupied = entry.slot31Bound;
            viewport = entry.originalViewport;
        }
        if (snapshot) {
            if (!target || slotOccupied || primitive != 3 || count > 4096 || indexType != 0 ||
                hm_metal_objc_probe_bind_target_copy(encoder, target) != 0) {
                t_facadeError = "CA snapshot candidate rejected indexed draw";
                Log("ERROR", t_facadeError);
                return;
            }
            if (viewport[2] > 0 && viewport[3] > 0 &&
                hm_metal_objc_encoder_set_viewport(encoder, viewport[0], viewport[1],
                    viewport[2], viewport[3], viewport[4], viewport[5]) != 0) {
                t_facadeError = "CA snapshot candidate could not restore the target viewport";
                Log("ERROR", t_facadeError);
                return;
            }
        }
    }
#endif
    const int result = [&] {
        BridgePhaseTimer backendTimer(0);
        return hm_metal_objc_encoder_draw_indexed(encoder, primitive, count, indexType,
            ibHandle, indexOffset, 1, 0, 0);
    }();
    if (result != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "drawIndexedPrimitives: " + t_facadeError);
    }
#ifdef HM_CA_SNAPSHOT_CANDIDATE
    if (snapshot && hm_metal_objc_encoder_set_fragment_texture(encoder, 0, 31) != 0)
        t_facadeError = BridgeError();
#endif
    if (result != 0) return;
    if (FacadeVerbose()) {
        std::ostringstream debug;
        debug << "real drawIndexedPrimitives primitive=" << primitive << " indices=" << count
              << " indexType=" << indexType << " indexOffset=" << indexOffset;
        Log("INFO", debug.str());
    }
}

void EncoderSetPipeline(void *self, void *, void *pipeline)
{
    FacadeSlotTimer profileTimer(2);
    if (FacadeVerbose()) Log("INFO", "encoder setRenderPipelineState");
    uint64_t pipeHandle = 0;
    FacadeKind pipeKind = FacadeKind::Count;
    LookupHandleFast(pipeline, pipeHandle, pipeKind);
    if (pipeKind == FacadeKind::Pipeline) {
        FastSpinGuard guard;
        if (g_encCache.encoder == self && g_encCache.lastPipeline == pipeHandle) {
            return;
        }
    }
    const int result = pipeKind != FacadeKind::Pipeline ? 1 : [&] {
        gMetalPerf.pipelines.fetch_add(1, std::memory_order_relaxed);
        BridgePhaseTimer backendTimer(2);
        return hm_metal_objc_encoder_set_pipeline(FastEncoderHandle(self), pipeHandle);
    }();
    if (FacadeVerbose()) Log("INFO", "encoder setRenderPipelineState returned " + std::to_string(result));
    if (result != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "setRenderPipelineState: " + t_facadeError);
    } else {
        {
            FastSpinGuard guard;
            if (g_encCache.encoder == self) g_encCache.lastPipeline = pipeHandle;
        }
        if (gGlassAnyRegistered.load(std::memory_order_relaxed)) {
            std::lock_guard<std::mutex> glock(gGlassMutex);
            if (auto it = gGlassEncoders.find(self); it != gGlassEncoders.end()) {
                it->second.pipeline = pipeHandle;
            }
        }
#ifdef HM_CA_SNAPSHOT_CANDIDATE
        if (gAnySnapshotOrAuditPipeline.load(std::memory_order_relaxed)) {
            std::lock_guard<std::mutex> lock(Renderer().handleMutex);
            Renderer().handles.at(self).snapshotPipeline = Renderer().handles.at(pipeline).snapshotPipeline;
            Renderer().handles.at(self).auditPositions = Renderer().handles.at(pipeline).auditPositions;
            Renderer().handles.at(self).auditPipelineName = Renderer().handles.at(pipeline).auditPipelineName;
        }
#endif
    }
}

void EncoderSetBuffer(void *self, void *buffer, uint64_t offset, uint64_t index, bool fragment)
{
    gMetalPerf.buffers.fetch_add(1, std::memory_order_relaxed);
    FacadeSlotTimer profileTimer(1);
    if (FacadeVerbose()) {
        std::ostringstream debug;
        debug << "encoder " << (fragment ? "setFragmentBuffer" : "setVertexBuffer")
              << " index=" << index << " offset=" << offset;
        Log("INFO", debug.str());
    }
    uint64_t bufHandle = 0;
    if (buffer) {
        FacadeKind bufKind = FacadeKind::Count;
        LookupHandleFast(buffer, bufHandle, bufKind);
        if (bufKind != FacadeKind::Buffer) {
            t_facadeError = "render encoder received a non-buffer binding";
            Log("ERROR", t_facadeError);
            return;
        }
    }
    if ([&] {
        BridgePhaseTimer backendTimer(1);
        return hm_metal_objc_encoder_set_buffer(FastEncoderHandle(self), bufHandle, offset, index,
            fragment ? 1 : 0);
    }() != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", std::string(fragment ? "setFragmentBuffer: " : "setVertexBuffer: ") + t_facadeError);
    } else {
        if (index < 32 && gGlassAnyRegistered.load(std::memory_order_relaxed)) {
            std::lock_guard<std::mutex> glock(gGlassMutex);
            if (auto it = gGlassEncoders.find(self); it != gGlassEncoders.end()) {
                auto &slot = fragment ? it->second.fBuf[index] : it->second.vBuf[index];
                slot.handle = bufHandle;
                slot.offset = offset;
                slot.isBytes = false;
                slot.bound = true;
            }
        }
#ifdef HM_CA_SNAPSHOT_CANDIDATE
        if (!fragment && index >= 1 && index <= 3 && gAnySnapshotOrAuditPipeline.load(std::memory_order_relaxed)) {
            std::lock_guard<std::mutex> lock(Renderer().handleMutex);
            auto &entry = Renderer().handles.at(self);
            entry.auditVertexBuffers[index - 1] = buffer;
            entry.auditVertexOffsets[index - 1] = offset;
        }
#endif
    }
}

void EncoderSetVertexBuffer(void *self, void *, void *buffer, uint64_t offset, uint64_t index)
{
    EncoderSetBuffer(self, buffer, offset, index, false);
}

void EncoderSetFragmentBuffer(void *self, void *, void *buffer, uint64_t offset, uint64_t index)
{
    EncoderSetBuffer(self, buffer, offset, index, true);
}

void EncoderSetFragmentTexture(void *self, void *, void *texture, uint64_t index)
{
    FacadeSlotTimer profileTimer(3);
    uint64_t textureHandle = 0;
    FacadeKind texKind = FacadeKind::Count;
    if (texture) {
        LookupHandleFast(texture, textureHandle, texKind);
        if (texKind != FacadeKind::Texture) {
            t_facadeError = "fragment texture binding received a non-texture object";
            Log("ERROR", t_facadeError);
            return;
        }
    }
    const bool glassActive = gGlassAnyRegistered.load(std::memory_order_relaxed);
    if (!glassActive && index < 4) {
        FastSpinGuard guard;
        if (g_encCache.encoder == self &&
            g_encCache.fragTexBound[index] && g_encCache.lastFragTex[index] == textureHandle) {
            return;
        }
    }
    uint8_t texGlassId = 0;
    if (glassActive && texture && index < 32) {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        if (auto found = Renderer().handles.find(texture); found != Renderer().handles.end())
            texGlassId = found->second.glassId;
    }
    if ([&] {
        gMetalPerf.textures.fetch_add(1, std::memory_order_relaxed);
        BridgePhaseTimer backendTimer(3);
        return hm_metal_objc_encoder_set_fragment_texture(FastEncoderHandle(self), textureHandle, index);
    }() != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "setFragmentTexture: " + t_facadeError);
        return;
    }
    if (index < 4) {
        FastSpinGuard guard;
        if (g_encCache.encoder == self) {
            g_encCache.lastFragTex[index] = textureHandle;
            g_encCache.fragTexBound[index] = true;
        }
    }
    if (glassActive) {
        std::lock_guard<std::mutex> glock(gGlassMutex);
        if (auto it = gGlassEncoders.find(self); it != gGlassEncoders.end()) {
            if (index < 32) {
                it->second.fTex[index] = textureHandle;
                it->second.fTexBound[index] = true;
                it->second.fTexGlassId[index] = texGlassId;
                uint8_t active = 0;
                for (int s = 0; s < 32; ++s) {
                    if (it->second.fTexGlassId[s]) { active = it->second.fTexGlassId[s]; break; }
                }
                it->second.boundGlassId = active;
            }
        } else if (texGlassId != 0) {
#if HM_CA_HAS_HILOG
            static std::atomic<unsigned> missLogs {0};
            if (missLogs.fetch_add(1, std::memory_order_relaxed) < 6) {
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosGlass",
                    "glass tex id=%{public}u bound at slot=%{public}llu on non-tracked encoder=%{public}p",
                    (unsigned)texGlassId, (unsigned long long)index, self);
            }
#endif
        }
    }
#ifdef HM_CA_SNAPSHOT_CANDIDATE
    if (gAnySnapshotOrAuditPipeline.load(std::memory_order_relaxed)) {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        auto &entry = Renderer().handles.at(self);
        if (index == 31) entry.slot31Bound = texture != nullptr;
        if (index < entry.auditFragmentTextures.size()) entry.auditFragmentTextures[index] = textureHandle;
    }
#endif
    if (FacadeVerbose()) {
        HmMetalTextureInfo tinfo {};
        if (GetTextureInfo(texture, tinfo)) {
            Log("INFO", "real setFragmentTexture binding index=" + std::to_string(index) +
                " format=" + std::to_string(tinfo.pixel_format) + " size=" + std::to_string(tinfo.width) + "x" + std::to_string(tinfo.height));
        } else {
            Log("INFO", "real setFragmentTexture binding index=" + std::to_string(index));
        }
    }
}

void EncoderSetFragmentSampler(void *self, void *, void *sampler, uint64_t index)
{
    if (sampler && Kind(sampler) != FacadeKind::Sampler) {
        t_facadeError = "fragment sampler binding received a non-sampler object";
        Log("ERROR", t_facadeError);
        return;
    }
    const uint64_t sampHandle = Handle(sampler);
    if (hm_metal_objc_encoder_set_fragment_sampler(Handle(self), sampHandle, index) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "setFragmentSamplerState: " + t_facadeError);
        return;
    }
    if (index < 32 && gGlassAnyRegistered.load(std::memory_order_relaxed)) {
        std::lock_guard<std::mutex> glock(gGlassMutex);
        if (auto it = gGlassEncoders.find(self); it != gGlassEncoders.end()) {
            it->second.fSamp[index] = sampHandle;
            it->second.fSampBound[index] = true;
        }
    }
    if (FacadeVerbose()) Log("INFO", "real setFragmentSamplerState binding index=" + std::to_string(index));
}

void EncoderDrawCall(void *self, uint64_t primitive, uint64_t start, uint64_t count,
    uint64_t instances, uint64_t baseInstance)
{
    gMetalPerf.draws.fetch_add(1, std::memory_order_relaxed);
    if (gGlassAnyRegistered.load(std::memory_order_relaxed) && TryRunInlineGlassDraw(self)) return;
    if (hm_metal_objc_encoder_draw(FastEncoderHandle(self), primitive, start, count, instances, baseInstance) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "drawPrimitives: " + t_facadeError);
        return;
    }
    if (FacadeVerbose()) {
        std::ostringstream debug;
        debug << "real drawPrimitives primitive=" << primitive << " start=" << start
              << " vertices=" << count << " instances=" << instances << " baseInstance=" << baseInstance;
        Log("INFO", debug.str());
    }
}

void EncoderDraw(void *self, void *, uint64_t primitive, uint64_t start, uint64_t count)
{
    FacadeSlotTimer profileTimer(0);
    EncoderDrawCall(self, primitive, start, count, 1, 0);
}

void EncoderDrawInstances(void *self, void *, uint64_t primitive, uint64_t start,
    uint64_t count, uint64_t instances)
{
    FacadeSlotTimer profileTimer(0);
    EncoderDrawCall(self, primitive, start, count, instances, 0);
}

void EncoderDrawBaseInstance(void *self, void *, uint64_t primitive, uint64_t start,
    uint64_t count, uint64_t instances, uint64_t baseInstance)
{
    FacadeSlotTimer profileTimer(0);
    EncoderDrawCall(self, primitive, start, count, instances, baseInstance);
}

void EncoderEnd(void *self, void *)
{
    if (t_activeEnc.obj == self) {
        const uint64_t endNs = MonotonicNsFast();
        if (t_activeEnc.openNs && endNs > t_activeEnc.openNs) {
            gMetalPerf.encodeNs.fetch_add(endNs - t_activeEnc.openNs, std::memory_order_relaxed);
        }
        t_activeEnc = {};
    }
    {
        FastSpinGuard guard;
        if (g_encCache.encoder == self) g_encCache.reset();
    }
    const bool glassActive = gGlassAnyRegistered.load(std::memory_order_relaxed);
    const bool flushedAtEnd = glassActive ? FlushPendingGlassBatch(self, /*reopenEncoder=*/false) : false;
    if (glassActive) {
        std::lock_guard<std::mutex> glock(gGlassMutex);
        gGlassEncoders.erase(self);
    }
    // Remove ownership before entering Rust: end_encoding(self) consumes the
    // encoder on both success and failure, so dealloc must not release it again.
    uint64_t snapshot = 0;
    const uint64_t encoder = TakeHandle(self, FacadeKind::RenderEncoder, &snapshot);
    if (flushedAtEnd) {
        if (snapshot) hm_metal_objc_texture_release(snapshot);
        return;
    }
    if (!encoder) {
        t_facadeError = "endEncoding called on an ended or invalid render encoder";
        Log("ERROR", t_facadeError);
        return;
    }
    const int result = hm_metal_objc_encoder_end(encoder);
    // The encoded command buffer keeps any bound texture alive until GPU
    // completion. The facade's own snapshot retain ends with the encoder.
    if (snapshot) hm_metal_objc_texture_release(snapshot);
    if (result != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "endEncoding: " + t_facadeError);
        return;
    }
    Log("INFO", "real render encoder endEncoding consumed");
}

void EncoderSetVertexBytes(void *self, void *, const void *bytes, uint64_t length, uint64_t index)
{
    if (hm_metal_objc_encoder_set_bytes(Handle(self), reinterpret_cast<const uint8_t *>(bytes), length, index, 0) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "setVertexBytes: " + t_facadeError);
    } else if (gGlassAnyRegistered.load(std::memory_order_relaxed) && index < 32 && bytes && length <= 4096) {
        std::lock_guard<std::mutex> glock(gGlassMutex);
        if (auto it = gGlassEncoders.find(self); it != gGlassEncoders.end()) {
            auto &slot = it->second.vBuf[index];
            slot.inlineBytes.assign(reinterpret_cast<const uint8_t *>(bytes),
                reinterpret_cast<const uint8_t *>(bytes) + length);
            slot.isBytes = true;
            slot.bound = true;
        }
    }
}

void EncoderSetFragmentBytes(void *self, void *, const void *bytes, uint64_t length, uint64_t index)
{
    if (hm_metal_objc_encoder_set_bytes(Handle(self), reinterpret_cast<const uint8_t *>(bytes), length, index, 1) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "setFragmentBytes: " + t_facadeError);
    } else if (gGlassAnyRegistered.load(std::memory_order_relaxed) && index < 32 && bytes && length <= 4096) {
        std::lock_guard<std::mutex> glock(gGlassMutex);
        if (auto it = gGlassEncoders.find(self); it != gGlassEncoders.end()) {
            auto &slot = it->second.fBuf[index];
            slot.inlineBytes.assign(reinterpret_cast<const uint8_t *>(bytes),
                reinterpret_cast<const uint8_t *>(bytes) + length);
            slot.isBytes = true;
            slot.bound = true;
        }
    }
}

void EncoderSetVertexTexture(void *self, void *, void *texture, uint64_t index)
{
    if (texture && Kind(texture) != FacadeKind::Texture) return;
    if (hm_metal_objc_encoder_set_vertex_texture(Handle(self), Handle(texture), index) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "setVertexTexture: " + t_facadeError);
    }
}

void EncoderSetVertexSampler(void *self, void *, void *sampler, uint64_t index)
{
    if (sampler && Kind(sampler) != FacadeKind::Sampler) return;
    if (hm_metal_objc_encoder_set_vertex_sampler(Handle(self), Handle(sampler), index) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "setVertexSamplerState: " + t_facadeError);
    }
}

void EncoderSetDepthStencilState(void *self, void *, void *state)
{
    const uint64_t h = (state && Kind(state) == FacadeKind::DepthStencil) ? Handle(state) : 0;
    if (hm_metal_objc_encoder_set_depth_stencil_state(Handle(self), h) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "setDepthStencilState: " + t_facadeError);
    }
}

void EncoderSetStencilReferenceValue(void *self, void *, uint32_t value)
{
    hm_metal_objc_encoder_set_stencil_reference_value(Handle(self), value);
}

void EncoderSetStencilFrontBackReference(void *self, void *, uint32_t front, uint32_t back)
{
    hm_metal_objc_encoder_set_stencil_reference_values(Handle(self), front, back);
}

void EncoderSetCullMode(void *self, void *, uint64_t mode)
{
    hm_metal_objc_encoder_set_cull_mode(Handle(self), mode);
}

void EncoderSetFrontFacingWinding(void *self, void *, uint64_t winding)
{
    hm_metal_objc_encoder_set_front_facing_winding(Handle(self), winding);
}

void EncoderSetTriangleFillMode(void *self, void *, uint64_t mode)
{
    hm_metal_objc_encoder_set_triangle_fill_mode(Handle(self), mode);
}

void EncoderSetDepthClipMode(void *self, void *, uint64_t mode)
{
    hm_metal_objc_encoder_set_depth_clip_mode(Handle(self), mode);
}

void EncoderSetBlendColor(void *self, void *, float r, float g, float b, float a)
{
    hm_metal_objc_encoder_set_blend_color(Handle(self), r, g, b, a);
}

void EncoderDrawIndexedInstances(void *self, void *, uint64_t primitive, uint64_t count,
    uint64_t indexType, void *indexBuffer, uint64_t indexOffset, uint64_t instanceCount)
{
    gMetalPerf.draws.fetch_add(1, std::memory_order_relaxed);
    if (gGlassAnyRegistered.load(std::memory_order_relaxed) && TryRunInlineGlassDraw(self)) return;
    uint64_t ibHandle = 0;
    FacadeKind ibKind = FacadeKind::Count;
    LookupHandleFast(indexBuffer, ibHandle, ibKind);
    if (ibKind != FacadeKind::Buffer) return;
    if (hm_metal_objc_encoder_draw_indexed(FastEncoderHandle(self), primitive, count, indexType,
            ibHandle, indexOffset, instanceCount, 0, 0) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "drawIndexedPrimitives(instanced): " + t_facadeError);
    }
}

void EncoderDrawIndexedBaseVertex(void *self, void *, uint64_t primitive, uint64_t count,
    uint64_t indexType, void *indexBuffer, uint64_t indexOffset, uint64_t instanceCount,
    int64_t baseVertex, uint64_t baseInstance)
{
    gMetalPerf.draws.fetch_add(1, std::memory_order_relaxed);
    if (gGlassAnyRegistered.load(std::memory_order_relaxed) && TryRunInlineGlassDraw(self)) return;
    uint64_t ibHandle = 0;
    FacadeKind ibKind = FacadeKind::Count;
    LookupHandleFast(indexBuffer, ibHandle, ibKind);
    if (ibKind != FacadeKind::Buffer) return;
    if (hm_metal_objc_encoder_draw_indexed(FastEncoderHandle(self), primitive, count, indexType,
            ibHandle, indexOffset, instanceCount, baseVertex, baseInstance) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "drawIndexedPrimitives(baseVertex): " + t_facadeError);
    }
}

static bool FlushPendingGlassBatch(void *encoderFacade, bool reopenEncoder)
{
    GlassEncoderState stCopy {};
    std::vector<HmGlassDescriptor> batch;
    uint64_t blurEpoch = 0;
    {
        std::lock_guard<std::mutex> glock(gGlassMutex);
        auto it = gGlassEncoders.find(encoderFacade);
        if (it == gGlassEncoders.end() || it->second.pendingGlass.empty()) return false;
        batch.swap(it->second.pendingGlass);
        blurEpoch = it->second.pendingGlassEpoch;
        stCopy = it->second;
    }

    // Resolve old encoder, command buffer, queue, and device handles.
    uint64_t oldEncHandle = 0, oldCmdHandle = 0, queueHandle = 0, deviceHandle = 0;
    void *cmdFacade = stCopy.cmdBufFacade;
    void *queueFacade = nullptr;
    {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        auto ef = Renderer().handles.find(encoderFacade);
        auto cf = Renderer().handles.find(cmdFacade);
        if (ef == Renderer().handles.end() || cf == Renderer().handles.end()) return false;
        oldEncHandle = ef->second.handle;
        oldCmdHandle = cf->second.handle;
        queueFacade = cf->second.parent ? cf->second.parent : Renderer().layerTarget.queue;
        auto qf = queueFacade ? Renderer().handles.find(queueFacade) : Renderer().handles.end();
        if (qf == Renderer().handles.end()) return false;
        queueHandle = qf->second.handle;
        void *devFacade = qf->second.parent ? qf->second.parent : Renderer().defaultDevice;
        auto df = devFacade ? Renderer().handles.find(devFacade) : Renderer().handles.end();
        if (df == Renderer().handles.end()) return false;
        deviceHandle = df->second.handle;
    }
    if (!oldEncHandle || !oldCmdHandle || !queueHandle || !deviceHandle) return false;

    // 1. End current Metal encoder and allocate continuation command buffer.
    if (hm_metal_objc_encoder_end(oldEncHandle) != 0) return false;
    const uint64_t newCmdHandle = hm_metal_objc_queue_command_buffer(queueHandle);
    if (!newCmdHandle) return false;

    // 2. Run inline GPU Vulkan Dual-Kawase blur + batched Frosted/Liquid Glass SDF pass.
    const int32_t rc = hm_metal_objc_glass_render_batch(deviceHandle, queueHandle,
        stCopy.targetTexture, oldCmdHandle, newCmdHandle, batch.data(), batch.size(), blurEpoch);
    if (rc != 0) {
        static std::atomic<unsigned> errLogs {0};
        const unsigned n = errLogs.fetch_add(1, std::memory_order_relaxed);
        if (n < 4 || (n % 60) == 0) {
#if HM_CA_HAS_HILOG
            OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosGlass",
                "GPU glass batch FAILED n=%{public}u count=%{public}zu err=%{public}s",
                n, batch.size(), BridgeError().c_str());
#endif
        }
    } else {
        static std::atomic<unsigned> okLogs {0};
        const unsigned n = okLogs.fetch_add(1, std::memory_order_relaxed);
        if (n < 4 || (n % 200) == 0) {
#if HM_CA_HAS_HILOG
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosGlass",
                "GPU glass batch OK n=%{public}u count=%{public}zu kind=%{public}u first=(%{public}.0f,%{public}.0f %{public}.0fx%{public}.0f)",
                n, batch.size(), batch[0].kind, batch[0].x, batch[0].y, batch[0].width, batch[0].height);
#endif
        }
    }
    hm_metal_objc_command_buffer_release(oldCmdHandle);

    if (!reopenEncoder) {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        if (auto cf = Renderer().handles.find(cmdFacade); cf != Renderer().handles.end())
            cf->second.handle = newCmdHandle;
        if (auto ef = Renderer().handles.find(encoderFacade); ef != Renderer().handles.end())
            ef->second.handle = 0;
        g_handleCacheGen.fetch_add(1, std::memory_order_relaxed);
        if (t_activeEnc.obj == encoderFacade) t_activeEnc.handle = 0;
        { FastSpinGuard guard; g_encCache.reset(); }
        return true;
    }

    // 3. Open continuation Metal render encoder with MTLLoadActionLoad and swap handles.
    const uint64_t newEncHandle = hm_metal_objc_command_buffer_render_encoder_ex(
        newCmdHandle, &stCopy.passInfo);
    {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        if (auto cf = Renderer().handles.find(cmdFacade); cf != Renderer().handles.end())
            cf->second.handle = newCmdHandle;
        if (auto ef = Renderer().handles.find(encoderFacade); ef != Renderer().handles.end())
            ef->second.handle = newEncHandle;
        g_handleCacheGen.fetch_add(1, std::memory_order_relaxed);
    }
    if (t_activeEnc.obj == encoderFacade) t_activeEnc.handle = newEncHandle;
    { FastSpinGuard guard; g_encCache.reset(encoderFacade); }
    if (!newEncHandle) return true;

    // 4. Replay bound Metal encoder state onto the resumed encoder.
    if (stCopy.pipeline) hm_metal_objc_encoder_set_pipeline(newEncHandle, stCopy.pipeline);
    if (stCopy.hasViewport) {
        hm_metal_objc_encoder_set_viewport(newEncHandle, stCopy.viewport[0], stCopy.viewport[1],
            stCopy.viewport[2], stCopy.viewport[3], stCopy.viewport[4], stCopy.viewport[5]);
    }
    if (stCopy.hasScissor) {
        hm_metal_objc_encoder_set_scissor(newEncHandle, stCopy.scissor[0], stCopy.scissor[1],
            stCopy.scissor[2], stCopy.scissor[3]);
    }
    for (uint64_t i = 0; i < 32; ++i) {
        if (stCopy.vBuf[i].bound) {
            if (stCopy.vBuf[i].isBytes) {
                hm_metal_objc_encoder_set_bytes(newEncHandle, stCopy.vBuf[i].inlineBytes.data(),
                    stCopy.vBuf[i].inlineBytes.size(), i, 0);
            } else {
                hm_metal_objc_encoder_set_buffer(newEncHandle, stCopy.vBuf[i].handle, stCopy.vBuf[i].offset, i, 0);
            }
        }
        if (stCopy.fBuf[i].bound) {
            if (stCopy.fBuf[i].isBytes) {
                hm_metal_objc_encoder_set_bytes(newEncHandle, stCopy.fBuf[i].inlineBytes.data(),
                    stCopy.fBuf[i].inlineBytes.size(), i, 1);
            } else {
                hm_metal_objc_encoder_set_buffer(newEncHandle, stCopy.fBuf[i].handle, stCopy.fBuf[i].offset, i, 1);
            }
        }
        if (stCopy.fTexBound[i]) hm_metal_objc_encoder_set_fragment_texture(newEncHandle, stCopy.fTex[i], i);
        if (stCopy.fSampBound[i]) hm_metal_objc_encoder_set_fragment_sampler(newEncHandle, stCopy.fSamp[i], i);
    }
    if (stCopy.hasDepthStencil) hm_metal_objc_encoder_set_depth_stencil_state(newEncHandle, stCopy.depthStencil);
    if (stCopy.hasStencilRef) hm_metal_objc_encoder_set_stencil_reference_values(newEncHandle, stCopy.stencilFront, stCopy.stencilBack);
    if (stCopy.hasCull) hm_metal_objc_encoder_set_cull_mode(newEncHandle, stCopy.cullMode);
    if (stCopy.hasFrontFace) hm_metal_objc_encoder_set_front_facing_winding(newEncHandle, stCopy.frontFace);
    if (stCopy.hasBlendColor) {
        hm_metal_objc_encoder_set_blend_color(newEncHandle,
            stCopy.blendColor[0], stCopy.blendColor[1], stCopy.blendColor[2], stCopy.blendColor[3]);
    }
    return true;
}

static bool TryRunInlineGlassDraw(void *encoderFacade)
{
    if (!gGlassAnyRegistered.load(std::memory_order_relaxed)) return false;
    bool needFlushBeforeNonGlass = false;
    {
        std::lock_guard<std::mutex> glock(gGlassMutex);
        auto it = gGlassEncoders.find(encoderFacade);
        if (it == gGlassEncoders.end()) return false;
        const uint8_t gid = it->second.boundGlassId;
        if (gid != 0) {
            // CoreAnimation may split a large CABackdropLayer (e.g. sheet nav bar) into
            // dozens of tiled/clipped draw calls using the same glass sentinel texture.
            // Deduplicate by glassId within each frame/encoder so each glass pill renders once.
            const unsigned word = gid >> 6;
            const uint64_t bit = 1ULL << (gid & 63u);
            if ((it->second.renderedGlassMask[word] & bit) != 0) {
                return true;
            }
            it->second.renderedGlassMask[word] |= bit;
            const HmGlassDescriptor desc = gGlassTable[gid];
            // Skip glass pills behind an opaque full-width modal sheet (flag 16 marks
            // glass layers inside the modal sheet itself).
            const float occTopY = gGlassOccluderTopY.load(std::memory_order_relaxed);
            if (occTopY > 0.0f && (desc.flags & 16u) == 0 && (desc.y + 4.0f) >= occTopY) {
                return true;
            }
            if (desc.width > 1.0f && desc.height > 1.0f) {
                if (it->second.pendingGlass.empty()) {
                    // Reuse one full-screen Dual-Kawase backdrop blur per frame across
                    // all glass batches to keep 60-120 FPS even with interleaved glass pills.
                    it->second.pendingGlassEpoch = gGlassFrameEpoch.load(std::memory_order_relaxed);
                }
                it->second.pendingGlass.push_back(desc);
            }
            return true;
        }
        needFlushBeforeNonGlass = !it->second.pendingGlass.empty();
        it->second.nonGlassDraws++;
    }
    if (needFlushBeforeNonGlass) {
        FlushPendingGlassBatch(encoderFacade, /*reopenEncoder=*/true);
    }
    return false;
}

void BlitSetLabel(void *self, void *, void *label)
{
    void *retained = label ? CallObject(label, "retain") : nullptr;
    void *previous = nullptr;
    {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        auto found = Renderer().handles.find(self);
        if (found != Renderer().handles.end() && found->second.kind == FacadeKind::BlitEncoder) {
            previous = found->second.label;
            found->second.label = retained;
            retained = nullptr;
        }
    }
    if (retained) CallVoid(retained, "release");
    if (previous) CallVoid(previous, "release");
}

void *BlitLabel(void *self, void *)
{
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto found = Renderer().handles.find(self);
    return found != Renderer().handles.end() && found->second.kind == FacadeKind::BlitEncoder
        ? found->second.label : nullptr;
}

void BlitCopyBufferToBuffer(void *self, void *, void *src, uint64_t srcOff, void *dst, uint64_t dstOff, uint64_t size)
{
    if (Kind(src) != FacadeKind::Buffer || Kind(dst) != FacadeKind::Buffer) return;
    if (hm_metal_objc_blit_copy_buffer_to_buffer(Handle(self), Handle(src), srcOff, Handle(dst), dstOff, size) != 0) {
        Log("ERROR", "blit copyBufferToBuffer: " + BridgeError());
    }
}

void BlitCopyBufferToTexture(void *self, void *, void *src, uint64_t srcOff, uint64_t bpr, uint64_t bpi,
    MTLSize size, void *dst, uint64_t slice, uint64_t level, MTLOrigin origin)
{
    if (Kind(src) != FacadeKind::Buffer || Kind(dst) != FacadeKind::Texture) return;
    if (size.width == 2 && size.height == 2) {
        const uint64_t srcHandle = Handle(src);
        const uint64_t srcLen = hm_metal_objc_buffer_length(srcHandle);
        const auto *base = static_cast<const uint8_t *>(hm_metal_objc_buffer_contents(srcHandle));
        uint8_t glassId = 0;
        if (base && srcOff < srcLen) {
            glassId = DetectGlassSentinelId(base + srcOff, srcLen - srcOff,
                size.width, size.height, bpr);
            if (glassId != 0) {
                std::lock_guard<std::mutex> lock(Renderer().handleMutex);
                if (auto found = Renderer().handles.find(dst); found != Renderer().handles.end())
                    found->second.glassId = glassId;
            }
        }
    }
    if (hm_metal_objc_blit_copy_buffer_to_texture(Handle(self), Handle(src), srcOff, bpr, bpi,
            size.width, size.height, size.depth, Handle(dst), slice, level, origin.x, origin.y, origin.z) != 0) {
        Log("ERROR", "blit copyBufferToTexture: " + BridgeError());
    }
}

void BlitCopyBufferToTextureOptions(void *self, void *, void *src, uint64_t srcOff, uint64_t bpr, uint64_t bpi,
    MTLSize size, void *dst, uint64_t slice, uint64_t level, MTLOrigin origin, uint64_t)
{
    BlitCopyBufferToTexture(self, nullptr, src, srcOff, bpr, bpi, size, dst, slice, level, origin);
}

void BlitCopyTextureToBuffer(void *self, void *, void *src, uint64_t slice, uint64_t level,
    MTLOrigin origin, MTLSize size, void *dst, uint64_t dstOff, uint64_t bpr, uint64_t bpi)
{
    if (Kind(src) != FacadeKind::Texture || Kind(dst) != FacadeKind::Buffer) return;
    if (hm_metal_objc_blit_copy_texture_to_buffer(Handle(self), Handle(src), slice, level,
            origin.x, origin.y, origin.z, size.width, size.height, size.depth, Handle(dst), dstOff, bpr, bpi) != 0) {
        Log("ERROR", "blit copyTextureToBuffer: " + BridgeError());
    }
}

void BlitCopyTextureToBufferOptions(void *self, void *, void *src, uint64_t slice, uint64_t level,
    MTLOrigin origin, MTLSize size, void *dst, uint64_t dstOff, uint64_t bpr, uint64_t bpi, uint64_t)
{
    BlitCopyTextureToBuffer(self, nullptr, src, slice, level, origin, size, dst, dstOff, bpr, bpi);
}

void BlitCopyTextureToTexture(void *self, void *, void *src, uint64_t srcSlice, uint64_t srcLevel,
    MTLOrigin srcOrigin, MTLSize srcSize, void *dst, uint64_t dstSlice, uint64_t dstLevel, MTLOrigin dstOrigin)
{
    if (Kind(src) != FacadeKind::Texture || Kind(dst) != FacadeKind::Texture) return;
    if (hm_metal_objc_blit_copy_texture_to_texture(Handle(self), Handle(src), srcSlice, srcLevel,
            srcOrigin.x, srcOrigin.y, srcOrigin.z, srcSize.width, srcSize.height, srcSize.depth,
            Handle(dst), dstSlice, dstLevel, dstOrigin.x, dstOrigin.y, dstOrigin.z) != 0) {
        Log("ERROR", "blit copyTextureToTexture: " + BridgeError());
    }
}

void BlitGenerateMipmaps(void *self, void *, void *texture)
{
    if (Kind(texture) != FacadeKind::Texture) return;
    if (hm_metal_objc_blit_generate_mipmaps(Handle(self), Handle(texture)) != 0) {
        Log("ERROR", "blit generateMipmaps: " + BridgeError());
    }
}

void BlitFillBuffer(void *self, void *, void *buffer, GuestNSRange range, uint8_t value)
{
    if (!buffer || Kind(buffer) != FacadeKind::Buffer) return;
    if (hm_metal_objc_blit_fill_buffer(Handle(self), Handle(buffer), range.location, range.length, value) != 0) {
        Log("ERROR", "blit fillBuffer: " + BridgeError());
    }
}

void BlitCopyTextureSlices(void *self, void *, void *srcTex, uint64_t srcSlice, uint64_t srcLevel,
    void *dstTex, uint64_t dstSlice, uint64_t dstLevel, uint64_t sliceCount, uint64_t levelCount)
{
    if (Kind(srcTex) != FacadeKind::Texture || Kind(dstTex) != FacadeKind::Texture) return;
    HmMetalTextureInfo sinfo {};
    if (!GetTextureInfo(srcTex, sinfo)) return;
    for (uint64_t l = 0; l < levelCount; ++l) {
        const uint64_t lw = std::max<uint64_t>(1, sinfo.width >> (srcLevel + l));
        const uint64_t lh = std::max<uint64_t>(1, sinfo.height >> (srcLevel + l));
        const uint64_t ld = std::max<uint64_t>(1, sinfo.depth >> (srcLevel + l));
        for (uint64_t s = 0; s < sliceCount; ++s) {
            if (hm_metal_objc_blit_copy_texture_to_texture(Handle(self),
                    Handle(srcTex), srcSlice + s, srcLevel + l, 0, 0, 0, lw, lh, ld,
                    Handle(dstTex), dstSlice + s, dstLevel + l, 0, 0, 0) != 0) {
                Log("ERROR", "blit copyFromTexture(slices): " + BridgeError());
                return;
            }
        }
    }
}

void BlitCopyTextureWhole(void *self, void *, void *srcTex, void *dstTex)
{
    if (Kind(srcTex) != FacadeKind::Texture || Kind(dstTex) != FacadeKind::Texture) return;
    HmMetalTextureInfo sinfo {}, dinfo {};
    if (!GetTextureInfo(srcTex, sinfo) || !GetTextureInfo(dstTex, dinfo)) return;
    const uint64_t levels = std::min<uint64_t>(std::max<uint64_t>(1, sinfo.mipmap_level_count),
        std::max<uint64_t>(1, dinfo.mipmap_level_count));
    const uint64_t slices = std::min<uint64_t>(std::max<uint64_t>(1, sinfo.array_length),
        std::max<uint64_t>(1, dinfo.array_length));
    BlitCopyTextureSlices(self, nullptr, srcTex, 0, 0, dstTex, 0, 0, slices, levels);
}

void EncoderSetFragmentTextures(void *self, void *, void *const *textures, GuestNSRange range)
{
    if (!textures) return;
    for (uint64_t i = 0; i < range.length; ++i) {
        EncoderSetFragmentTexture(self, nullptr, textures[i], range.location + i);
    }
}

void EncoderSetFragmentBuffers(void *self, void *, void *const *buffers, const uint64_t *offsets, GuestNSRange range)
{
    if (!buffers) return;
    for (uint64_t i = 0; i < range.length; ++i) {
        EncoderSetFragmentBuffer(self, nullptr, buffers[i], offsets ? offsets[i] : 0, range.location + i);
    }
}

void EncoderSetFragmentSamplers(void *self, void *, void *const *samplers, GuestNSRange range)
{
    if (!samplers) return;
    for (uint64_t i = 0; i < range.length; ++i) {
        EncoderSetFragmentSampler(self, nullptr, samplers[i], range.location + i);
    }
}

void EncoderSetFragmentSamplerLod(void *self, void *, void *sampler, float, float, uint64_t index)
{
    EncoderSetFragmentSampler(self, nullptr, sampler, index);
}

void EncoderSetVertexTextures(void *self, void *, void *const *textures, GuestNSRange range)
{
    if (!textures) return;
    for (uint64_t i = 0; i < range.length; ++i) {
        EncoderSetVertexTexture(self, nullptr, textures[i], range.location + i);
    }
}

void EncoderSetVertexBuffers(void *self, void *, void *const *buffers, const uint64_t *offsets, GuestNSRange range)
{
    if (!buffers) return;
    for (uint64_t i = 0; i < range.length; ++i) {
        EncoderSetVertexBuffer(self, nullptr, buffers[i], offsets ? offsets[i] : 0, range.location + i);
    }
}

void EncoderSetVertexSamplers(void *self, void *, void *const *samplers, GuestNSRange range)
{
    if (!samplers) return;
    for (uint64_t i = 0; i < range.length; ++i) {
        EncoderSetVertexSampler(self, nullptr, samplers[i], range.location + i);
    }
}

void EncoderSetVertexSamplerLod(void *self, void *, void *sampler, float, float, uint64_t index)
{
    EncoderSetVertexSampler(self, nullptr, sampler, index);
}

void EncoderSetColorStoreAction(void *self, void *, uint64_t action, uint64_t index)
{
    if (hm_metal_objc_encoder_set_color_store_action(Handle(self), action, index) != 0) {
        Log("ERROR", "setColorStoreAction: " + BridgeError());
    }
}

void EncoderSetDepthStoreAction(void *self, void *, uint64_t action)
{
    if (hm_metal_objc_encoder_set_depth_store_action(Handle(self), action) != 0) {
        Log("ERROR", "setDepthStoreAction: " + BridgeError());
    }
}

void EncoderSetStencilStoreAction(void *self, void *, uint64_t action)
{
    if (hm_metal_objc_encoder_set_stencil_store_action(Handle(self), action) != 0) {
        Log("ERROR", "setStencilStoreAction: " + BridgeError());
    }
}

void BlitEnd(void *self, void *)
{
    const uint64_t encoder = TakeHandle(self, FacadeKind::BlitEncoder);
    if (!encoder) return;
    if (hm_metal_objc_blit_end(encoder) != 0) {
        Log("ERROR", "blit endEncoding: " + BridgeError());
    }
}

void ComputeSetLabel(void *self, void *, void *label)
{
    void *retained = label ? CallObject(label, "copy") : nullptr;
    void *previous = nullptr;
    {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        auto found = Renderer().handles.find(self);
        if (found != Renderer().handles.end() && found->second.kind == FacadeKind::ComputeEncoder) {
            previous = found->second.label;
            found->second.label = retained;
            retained = nullptr;
        }
    }
    if (previous) CallVoid(previous, "release");
    if (retained) CallVoid(retained, "release");
}

void *ComputeLabel(void *self, void *)
{
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto found = Renderer().handles.find(self);
    return found != Renderer().handles.end() && found->second.kind == FacadeKind::ComputeEncoder
        ? found->second.label : nullptr;
}

uint64_t ComputeDispatchType(void *self, void *)
{
    std::lock_guard<std::mutex> lock(Renderer().handleMutex);
    auto found = Renderer().handles.find(self);
    return found != Renderer().handles.end() && found->second.kind == FacadeKind::ComputeEncoder
        ? found->second.computeDispatchType : 0;
}

void ComputeSetPipeline(void *self, void *, void *pipeline)
{
    if (!pipeline || Kind(pipeline) != FacadeKind::ComputePipeline) return;
    if (hm_metal_objc_compute_set_pipeline(Handle(self), Handle(pipeline)) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "compute setComputePipelineState: " + t_facadeError);
    }
}

void ComputeSetBuffer(void *self, void *, void *buffer, uint64_t offset, uint64_t index)
{
    const uint64_t bh = (buffer && Kind(buffer) == FacadeKind::Buffer) ? Handle(buffer) : 0;
    if (hm_metal_objc_compute_set_buffer(Handle(self), bh, offset, index) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "compute setBuffer: " + t_facadeError);
    }
}

void ComputeSetBuffers(void *self, void *, void *const *buffers, const uint64_t *offsets, GuestNSRange range)
{
    if (!buffers) return;
    for (uint64_t i = 0; i < range.length; ++i) {
        ComputeSetBuffer(self, nullptr, buffers[i], offsets ? offsets[i] : 0, range.location + i);
    }
}

void ComputeSetBufferOffset(void *self, void *, uint64_t offset, uint64_t index)
{
    if (hm_metal_objc_compute_set_buffer_offset(Handle(self), offset, index) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "compute setBufferOffset: " + t_facadeError);
    }
}

void ComputeSetBytes(void *self, void *, const void *bytes, uint64_t length, uint64_t index)
{
    if (hm_metal_objc_compute_set_bytes(Handle(self),
            reinterpret_cast<const uint8_t *>(bytes), length, index) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "compute setBytes: " + t_facadeError);
    }
}

void ComputeSetTexture(void *self, void *, void *texture, uint64_t index)
{
    const uint64_t th = (texture && Kind(texture) == FacadeKind::Texture) ? Handle(texture) : 0;
    if (hm_metal_objc_compute_set_texture(Handle(self), th, index) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "compute setTexture: " + t_facadeError);
    }
}

void ComputeSetTextures(void *self, void *, void *const *textures, GuestNSRange range)
{
    if (!textures) return;
    for (uint64_t i = 0; i < range.length; ++i) {
        ComputeSetTexture(self, nullptr, textures[i], range.location + i);
    }
}

void ComputeSetSampler(void *self, void *, void *sampler, uint64_t index)
{
    const uint64_t sh = (sampler && Kind(sampler) == FacadeKind::Sampler) ? Handle(sampler) : 0;
    if (hm_metal_objc_compute_set_sampler(Handle(self), sh, index) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "compute setSamplerState: " + t_facadeError);
    }
}

void ComputeSetSamplers(void *self, void *, void *const *samplers, GuestNSRange range)
{
    if (!samplers) return;
    for (uint64_t i = 0; i < range.length; ++i) {
        ComputeSetSampler(self, nullptr, samplers[i], range.location + i);
    }
}

void ComputeSetSamplerLod(void *self, void *, void *sampler, float, float, uint64_t index)
{
    ComputeSetSampler(self, nullptr, sampler, index);
}

void ComputeSetSamplersLod(void *self, void *, void *const *samplers, const float *, const float *, GuestNSRange range)
{
    ComputeSetSamplers(self, nullptr, samplers, range);
}

void ComputeSetThreadgroupMemoryLength(void *self, void *, uint64_t length, uint64_t index)
{
    if (hm_metal_objc_compute_set_threadgroup_memory_length(Handle(self), length, index) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "compute setThreadgroupMemoryLength: " + t_facadeError);
    }
}

void ComputeDispatchThreadgroups(void *self, void *, MTLSize groups, MTLSize threadsPerGroup)
{
    if (hm_metal_objc_compute_dispatch_threadgroups(Handle(self),
            groups.width, groups.height, groups.depth,
            threadsPerGroup.width, threadsPerGroup.height, threadsPerGroup.depth) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "compute dispatchThreadgroups: " + t_facadeError);
    }
}

void ComputeDispatchThreadgroupsIndirect(void *self, void *, void *buffer, uint64_t offset, MTLSize threadsPerGroup)
{
    if (!buffer || Kind(buffer) != FacadeKind::Buffer) return;
    if (hm_metal_objc_compute_dispatch_threadgroups_indirect(Handle(self), Handle(buffer), offset,
            threadsPerGroup.width, threadsPerGroup.height, threadsPerGroup.depth) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "compute dispatchThreadgroupsWithIndirectBuffer: " + t_facadeError);
    }
}

void ComputeDispatchThreads(void *self, void *, MTLSize threads, MTLSize threadsPerGroup)
{
    if (hm_metal_objc_compute_dispatch_threads(Handle(self),
            threads.width, threads.height, threads.depth,
            threadsPerGroup.width, threadsPerGroup.height, threadsPerGroup.depth) != 0) {
        t_facadeError = BridgeError();
        Log("ERROR", "compute dispatchThreads: " + t_facadeError);
    }
}

void ComputeMemoryBarrierScope(void *self, void *, uint64_t scope)
{
    hm_metal_objc_compute_memory_barrier_scope(Handle(self), scope);
}

void ComputeMemoryBarrierResources(void *self, void *, void *const *, uint64_t)
{
    // Scope barrier covers both buffers and textures conservatively.
    hm_metal_objc_compute_memory_barrier_scope(Handle(self), 3);
}

void ComputeEnd(void *self, void *)
{
    const uint64_t encoder = TakeHandle(self, FacadeKind::ComputeEncoder);
    if (!encoder) return;
    if (hm_metal_objc_compute_end(encoder) != 0) {
        Log("ERROR", "compute endEncoding: " + BridgeError());
    }
}

void *DrawableTexture(void *self, void *)
{
    std::lock_guard<std::mutex> lock(Renderer().metalLayerMutex);
    auto it = Renderer().metalDrawables.find(self);
    return it != Renderer().metalDrawables.end() ? it->second.texture : nullptr;
}

void *DrawableLayer(void *self, void *)
{
    std::lock_guard<std::mutex> lock(Renderer().metalLayerMutex);
    auto it = Renderer().metalDrawables.find(self);
    return it != Renderer().metalDrawables.end() ? it->second.layer : nullptr;
}

uint64_t DrawableID(void *self, void *)
{
    std::lock_guard<std::mutex> lock(Renderer().metalLayerMutex);
    auto it = Renderer().metalDrawables.find(self);
    return it != Renderer().metalDrawables.end() ? it->second.drawableId : 0;
}

double DrawablePresentedTime(void *, void *)
{
    return Renderer().entries.currentMediaTime ? Renderer().entries.currentMediaTime() : 0.0;
}

void DrawableAddPresentedHandler(void *, void *, void *) {}

void PresentMetalDrawable(void *drawable)
{
    if (!drawable) return;
    void *texture = nullptr;
    void *layer = nullptr;
    uint32_t w = 0, h = 0;
    {
        std::lock_guard<std::mutex> lock(Renderer().metalLayerMutex);
        auto it = Renderer().metalDrawables.find(drawable);
        if (it == Renderer().metalDrawables.end() || it->second.presented) return;
        it->second.presented = true;
        texture = it->second.texture;
        layer = it->second.layer;
        w = it->second.width;
        h = it->second.height;
    }
    if (!texture || !layer || !w || !h) return;
    if (!hm_harmony_surface_is_visible()) return;
    const uint64_t texHandle = Handle(texture);
    if (!texHandle) return;

    // Fast path: full-screen CAMetalLayer (e.g. Unity / Flutter / Metal games)
    // presents the Vulkan-backed MTLTexture directly to the OHNativeWindow
    // VkSwapchain on the GPU, avoiding 14+ MB CPU readback + CGImage + CARenderer.
    // Supports render-scaled drawables (down to 0.40x) linearly upscaled via vkCmdBlitImage.
    uint32_t surfW = 0, surfH = 0;
    const bool fullScreenMetalLayer =
        hm_harmony_surface_is_visible() &&
        hm_harmony_surface_get_geometry(&surfW, &surfH) &&
        surfW > 0 && surfH > 0 &&
        w >= (surfW * 2) / 5 && h >= (surfH * 2) / 5;
    const bool uiOverlayActive =
        hm::probe::CurrentSession().metalDirectBlockedByUiOverlay.load(std::memory_order_acquire) ||
        hm_harmony_surface_get_overlay_count() > 0;
    if (fullScreenMetalLayer && !uiOverlayActive && Renderer().defaultDevice) {
        const uint64_t devHandle = Handle(Renderer().defaultDevice);
        uint64_t queueHandle = 0;
        if (auto &r = hm::probe::CurrentSession().renderer) {
            if (r->layerTarget.queue) queueHandle = Handle(r->layerTarget.queue);
        }
        if (!queueHandle && devHandle) {
            std::lock_guard<std::mutex> lock(Renderer().metalLayerMutex);
            if (!Renderer().metalDirectQueue) {
                Renderer().metalDirectQueue = hm_metal_objc_device_new_command_queue(devHandle);
            }
            queueHandle = Renderer().metalDirectQueue;
        }
        if (devHandle && queueHandle) {
            timespec t0 {}, t1 {};
            clock_gettime(CLOCK_MONOTONIC, &t0);
            bool directOk = false;
            {
                GraphicsWaitScope wait;
                directOk = hm_harmony_surface_present_vk_texture(
                    devHandle, queueHandle, texHandle, w, h);
            }
            if (directOk) {
                clock_gettime(CLOCK_MONOTONIC, &t1);
                const uint64_t t0Ns = uint64_t(t0.tv_sec) * 1000000000ULL + t0.tv_nsec;
                const uint64_t t1Ns = uint64_t(t1.tv_sec) * 1000000000ULL + t1.tv_nsec;
                hm::probe::CurrentSession().lastMetalDirectPresentNs.store(
                    t1Ns, std::memory_order_release);
                const uint64_t count =
                    Renderer().metalLayerPresentCount.fetch_add(1, std::memory_order_relaxed) + 1;
#if HM_CA_HAS_HILOG
                static uint64_t sFpsWinStartNs = 0;
                static uint32_t sFpsWinFrames = 0;
                static uint64_t sPresentNsAcc = 0;
                if (sFpsWinStartNs == 0) {
                    sFpsWinStartNs = t1Ns;
                    sFpsWinFrames = 0;
                    sPresentNsAcc = 0;
                }
                ++sFpsWinFrames;
                if (t1Ns >= t0Ns) sPresentNsAcc += (t1Ns - t0Ns);
                if (count == 1 || t1Ns - sFpsWinStartNs >= 2000000000ULL) {
                    const double dt = (t1Ns > sFpsWinStartNs) ? double(t1Ns - sFpsWinStartNs) : 1e9;
                    const double fps = double(sFpsWinFrames) * 1e9 / dt;
                    const double avgMs = double(sPresentNsAcc) / (1e6 * double(sFpsWinFrames));
                    const uint64_t dCnt = gMetalPerf.draws.exchange(0, std::memory_order_relaxed);
                    const uint64_t pCnt = gMetalPerf.pipelines.exchange(0, std::memory_order_relaxed);
                    const uint64_t bCnt = gMetalPerf.buffers.exchange(0, std::memory_order_relaxed);
                    const uint64_t tCnt = gMetalPerf.textures.exchange(0, std::memory_order_relaxed);
                    const uint64_t eCnt = gMetalPerf.encoders.exchange(0, std::memory_order_relaxed);
                    const double encMs = double(gMetalPerf.encodeNs.exchange(0, std::memory_order_relaxed)) / (1e6 * double(sFpsWinFrames));
                    const double cmtMs = double(gMetalPerf.commitNs.exchange(0, std::memory_order_relaxed)) / (1e6 * double(sFpsWinFrames));
                    const double waitMs = double(gMetalPerf.gpuWaitNs.exchange(0, std::memory_order_relaxed)) / (1e6 * double(sFpsWinFrames));
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMetalLayer",
                        "CAMetalDrawable direct-VkSwapchain count=%{public}llu size=%{public}ux%{public}u fps=%{public}.1f present=%{public}.2fms enc=%{public}.2fms cmt=%{public}.2fms wait=%{public}.2fms perFrame[draws=%{public}.0f encs=%{public}.1f pipes=%{public}.0f bufs=%{public}.0f texs=%{public}.0f]",
                        (unsigned long long)count, w, h, fps, avgMs, encMs, cmtMs, waitMs,
                        double(dCnt) / double(sFpsWinFrames), double(eCnt) / double(sFpsWinFrames),
                        double(pCnt) / double(sFpsWinFrames), double(bCnt) / double(sFpsWinFrames),
                        double(tCnt) / double(sFpsWinFrames));
                    sFpsWinStartNs = t1Ns;
                    sFpsWinFrames = 0;
                    sPresentNsAcc = 0;
                }
#endif
                return;
            }
        }
    }

    if (fullScreenMetalLayer && uiOverlayActive) {
        // While a UIKit overlay (e.g. UIAlertController) is composited over a
        // full-screen Metal layer, throttle CPU readbacks to ~10 FPS so the
        // render thread does not saturate memory bandwidth behind a modal alert.
        timespec nowTs {};
        uint64_t nowNs = 0;
        if (clock_gettime(CLOCK_MONOTONIC, &nowTs) == 0) {
            nowNs = uint64_t(nowTs.tv_sec) * 1000000000ULL + nowTs.tv_nsec;
        }
        std::lock_guard<std::mutex> lock(Renderer().metalLayerMutex);
        if (Renderer().pendingMetalFrames.find(layer) != Renderer().pendingMetalFrames.end()) {
            return;
        }
        if (nowNs && Renderer().lastOverlayReadbackNs &&
                nowNs > Renderer().lastOverlayReadbackNs &&
                (nowNs - Renderer().lastOverlayReadbackNs) < 100000000ULL) {
            return;
        }
        Renderer().lastOverlayReadbackNs = nowNs;
    }

    std::vector<uint8_t> pixels(static_cast<size_t>(w) * h * 4);
    const HmMetalRegion region {0, 0, 0, w, h, 1};
    int rc = 0;
    {
        GraphicsWaitScope wait;
        rc = hm_metal_objc_texture_get_bytes(texHandle, pixels.data(), pixels.size(),
            static_cast<uint64_t>(w) * 4, 0, &region, 0, 0);
    }
    if (rc != 0) {
        Log("ERROR", "CAMetalDrawable present readback failed: " + BridgeError());
        return;
    }
    void *retainedLayer = CallObject(layer, "retain");
    void *oldLayer = nullptr;
    {
        std::lock_guard<std::mutex> lock(Renderer().metalLayerMutex);
        auto it = Renderer().pendingMetalFrames.find(layer);
        if (it != Renderer().pendingMetalFrames.end()) {
            oldLayer = it->second.layer;
            it->second.layer = retainedLayer;
            it->second.pixels = std::move(pixels);
            it->second.width = w;
            it->second.height = h;
        } else {
            Renderer().pendingMetalFrames.emplace(layer,
                PendingMetalLayerFrame {retainedLayer, std::move(pixels), w, h});
        }
    }
    if (oldLayer) CallVoid(oldLayer, "release");
    hm::probe::CurrentSession().sceneNeedsFrame.store(true, std::memory_order_release);
    const uint64_t count = Renderer().metalLayerPresentCount.fetch_add(1, std::memory_order_relaxed) + 1;
#if HM_CA_HAS_HILOG
    if (count <= 8 || (count & 31) == 0) {
        size_t nonZero = 0;
        const size_t totalPx = static_cast<size_t>(w) * h;
        const uint8_t *pxData = nullptr;
        {
            std::lock_guard<std::mutex> lock(Renderer().metalLayerMutex);
            auto it = Renderer().pendingMetalFrames.find(layer);
            if (it != Renderer().pendingMetalFrames.end()) pxData = it->second.pixels.data();
        }
        if (pxData) {
            for (size_t i = 0; i < totalPx; i += 17) {
                if (pxData[i * 4] || pxData[i * 4 + 1] || pxData[i * 4 + 2] || pxData[i * 4 + 3]) ++nonZero;
            }
        }
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMetalLayer",
            "CAMetalDrawable presented count=%{public}llu layer=%{public}p size=%{public}ux%{public}u nonZeroSample=%{public}zu",
            (unsigned long long)count, layer, w, h, nonZero);
    }
#endif
}

void DrawablePresent(void *self, void *) { PresentMetalDrawable(self); }
void DrawablePresentAtTime(void *self, void *, double) { PresentMetalDrawable(self); }
void DrawablePresentAfterMinDuration(void *self, void *, double) { PresentMetalDrawable(self); }

void DrawableDealloc(void *self, void *)
{
    MetalDrawableEntry entry {};
    {
        std::lock_guard<std::mutex> lock(Renderer().metalLayerMutex);
        auto it = Renderer().metalDrawables.find(self);
        if (it != Renderer().metalDrawables.end()) {
            entry = it->second;
            Renderer().metalDrawables.erase(it);
        }
    }
    if (entry.texture) CallVoid(entry.texture, "release");
    if (entry.layer) CallVoid(entry.layer, "release");
    void *nsobject = GetClass("NSObject");
    void *superDealloc = nsobject ? Renderer().runtime.class_getMethodImplementation(nsobject, Selector("dealloc")) : nullptr;
    if (superDealloc) {
        using Dispose = void (*)(void *, void *);
        CodePointer<Dispose>(reinterpret_cast<uint64_t>(superDealloc))(self, Selector("dealloc"));
    } else if (Renderer().runtime.object_dispose) {
        Renderer().runtime.object_dispose(self);
    }
}

void DrawableFlutterPrepareForPresent(void *, void *, void *)
{
}

void *DrawableAssociatedSkiaSurface(void *self, void *)
{
    std::lock_guard<std::mutex> lock(Renderer().metalLayerMutex);
    auto it = Renderer().metalDrawables.find(self);
    return it != Renderer().metalDrawables.end() ? it->second.associatedSkiaSurface : nullptr;
}

void DrawableSetAssociatedSkiaSurface(void *self, void *, void *surface)
{
    static std::atomic<unsigned> logs {0};
    if (logs.fetch_add(1, std::memory_order_relaxed) < 8) {
#if HM_CA_HAS_HILOG
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMetalLayer",
            "CMPDrawable setAssociatedSkiaSurface=%{public}p self=%{public}p", surface, self);
#endif
    }
    std::lock_guard<std::mutex> lock(Renderer().metalLayerMutex);
    auto it = Renderer().metalDrawables.find(self);
    if (it != Renderer().metalDrawables.end()) {
        it->second.associatedSkiaSurface = surface;
    }
}

CGSize DrawableTextureSize(void *self, void *)
{
    std::lock_guard<std::mutex> lock(Renderer().metalLayerMutex);
    auto it = Renderer().metalDrawables.find(self);
    if (it == Renderer().metalDrawables.end()) return CGSize {0.0, 0.0};
    return CGSize {static_cast<double>(it->second.width), static_cast<double>(it->second.height)};
}

void *DrawableSurface(void *, void *)
{
    return nullptr;
}

bool DrawableIsWaitingForCompletion(void *self, void *)
{
    std::lock_guard<std::mutex> lock(Renderer().metalLayerMutex);
    auto it = Renderer().metalDrawables.find(self);
    return it != Renderer().metalDrawables.end() ? it->second.waitingForCompletion : false;
}

void DrawableSetIsWaitingForCompletion(void *self, void *, bool waiting)
{
    bool becameReady = false;
    {
        std::lock_guard<std::mutex> lock(Renderer().metalLayerMutex);
        auto it = Renderer().metalDrawables.find(self);
        if (it != Renderer().metalDrawables.end()) {
            becameReady = it->second.waitingForCompletion && !waiting;
            it->second.waitingForCompletion = waiting;
        }
    }
    if (becameReady) PresentMetalDrawable(self);
}

void DrawableSetPresentedTime(void *self, void *, double t)
{
    std::lock_guard<std::mutex> lock(Renderer().metalLayerMutex);
    auto it = Renderer().metalDrawables.find(self);
    if (it != Renderer().metalDrawables.end()) {
        it->second.presentedTime = t;
    }
}

void DrawableDispose(void *, void *)
{
}

bool RegisterDefaultDevice(std::string &error);
bool EnsureScene1EntryPoints();

void *HookMetalLayerNextDrawable(void *self, void *)
{
    if (!self) return nullptr;
    CGSize sz = CallSize(self, "drawableSize");
    double wD = sz.width, hD = sz.height;
    if (!std::isfinite(wD) || !std::isfinite(hD) || wD < 1.0 || hD < 1.0) {
        const CGRect bounds = CallRect(self, "bounds");
        double scale = CallDouble(self, "contentsScale");
        if (!std::isfinite(scale) || scale <= 0.0) scale = 1.0;
        wD = std::round(bounds.size.width * scale);
        hD = std::round(bounds.size.height * scale);
    }
    if (!std::isfinite(wD) || wD < 1.0) wD = 1.0;
    if (!std::isfinite(hD) || hD < 1.0) hD = 1.0;
    const uint32_t w = static_cast<uint32_t>(std::min(wD, 4096.0));
    const uint32_t h = static_cast<uint32_t>(std::min(hD, 4096.0));
    uint64_t pixelFormat = CallUint(self, "pixelFormat");
    if (!pixelFormat) pixelFormat = kBGRA8Unorm;
    void *device = CallObject(self, "device");
    if (!device || Kind(device) != FacadeKind::Device) device = Renderer().defaultDevice;
    if (!device) {
        std::string err;
        RegisterDefaultDevice(err);
        device = Renderer().defaultDevice;
    }
    if (!device) return nullptr;

    // Reuse a triple-buffered MTLTexture pool per (layer, w, h, pixelFormat)
    // to avoid per-frame 14+ MB VkImage/vkAllocateMemory/vkFreeMemory stalls.
    void *texture = nullptr;
    std::vector<void *> stalePoolTextures;
    uint32_t poolSlot = 0;
    {
        std::lock_guard<std::mutex> lock(Renderer().metalLayerMutex);
        auto &pool = Renderer().metalTexturePools[self];
        if (pool.width != w || pool.height != h || pool.pixelFormat != pixelFormat) {
            for (void *&t : pool.textures) {
                if (t) {
                    stalePoolTextures.push_back(t);
                    t = nullptr;
                }
            }
            pool.width = w;
            pool.height = h;
            pool.pixelFormat = pixelFormat;
            pool.nextIndex = 0;
        }
        poolSlot = pool.nextIndex;
        pool.nextIndex = (pool.nextIndex + 1) % 4;
        if (pool.textures[poolSlot]) {
            texture = pool.textures[poolSlot];
        }
    }
    for (void *t : stalePoolTextures) {
        CallVoid(t, "release");
    }
    if (texture) {
        CallObject(texture, "retain");
    } else {
        void *descCls = GetClass("MTLTextureDescriptor");
        void *desc = nullptr;
        if (descCls) {
            using MakeDesc = void *(*)(void *, void *, uint64_t, uint64_t, uint64_t, bool);
            if (void *imp = Lookup(descCls, "texture2DDescriptorWithPixelFormat:width:height:mipmapped:")) {
                desc = reinterpret_cast<MakeDesc>(imp)(descCls,
                    Selector("texture2DDescriptorWithPixelFormat:width:height:mipmapped:"),
                    pixelFormat, w, h, false);
            }
        }
        if (desc) {
            SetUint(desc, "setUsage:", kTextureUsageRenderTarget | kTextureUsageShaderRead);
            // CAMetalLayer drawables present via GPU-to-GPU direct-VkSwapchain;
            // StorageMode::Private (2) enables DEVICE_LOCAL + AFBC tile compression.
            // Rare UIKit overlay readbacks fall back to a staging blit inside get_bytes.
            SetUint(desc, "setStorageMode:", 2);
        }
        texture = desc ? DeviceNewTexture(device, nullptr, desc) : nullptr;
        if (!texture) {
            uint64_t texHandle = hm_metal_objc_device_new_texture_ex(Handle(device), w, h, 1, 1, 1, 1,
                kTextureType2D, static_cast<uint32_t>(kTextureUsageRenderTarget | kTextureUsageShaderRead),
                pixelFormat, 2);
            if (!texHandle) return nullptr;
            texture = MakeFacade(FacadeKind::Texture, texHandle);
        }
        if (!texture) return nullptr;
        // Retain one reference in the triple-buffered pool (matching current geometry).
        bool storedInPool = false;
        {
            std::lock_guard<std::mutex> lock(Renderer().metalLayerMutex);
            auto it = Renderer().metalTexturePools.find(self);
            if (it != Renderer().metalTexturePools.end() &&
                it->second.width == w && it->second.height == h &&
                it->second.pixelFormat == pixelFormat &&
                it->second.textures[poolSlot] == nullptr) {
                it->second.textures[poolSlot] = texture;
                storedInPool = true;
            }
        }
        if (storedInPool) {
            CallObject(texture, "retain");
        }
    }

    void *drawableCls = Renderer().metalDrawableClass;
    if (!drawableCls) {
        CallVoid(texture, "release");
        return nullptr;
    }
    void *drawable = CallObject(drawableCls, "alloc");
    if (drawable) drawable = CallObject(drawable, "init");
    if (!drawable) {
        CallVoid(texture, "release");
        return nullptr;
    }
    const uint64_t id = Renderer().metalDrawableIdSeq.fetch_add(1, std::memory_order_relaxed) + 1;
    void *retainedLayer = CallObject(self, "retain");
    {
        std::lock_guard<std::mutex> lock(Renderer().metalLayerMutex);
        Renderer().metalDrawables.emplace(drawable,
            MetalDrawableEntry {texture, retainedLayer, w, h, pixelFormat, id, false});
    }
#if HM_CA_HAS_HILOG
    if (id <= 16) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMetalLayer",
            "CAMetalLayer nextDrawable id=%{public}llu layer=%{public}p size=%{public}ux%{public}u fmt=%{public}llu",
            (unsigned long long)id, self, w, h, (unsigned long long)pixelFormat);
    }
#endif
    return Autorelease(drawable);
}

void EnsureMetalLayerBridge()
{
    if (Renderer().metalLayerBridgeReady) return;
    if (!Renderer().runtimeReady) return;
    void *nsobject = GetClass("NSObject");
    if (!nsobject) return;
    void *drawableCls = GetClass("HarmoniosMetalDrawable");
    if (!drawableCls) {
        drawableCls = Renderer().runtime.objc_allocateClassPair(nsobject, "HarmoniosMetalDrawable", 0);
        if (!drawableCls) return;
        const MethodSpec drawableMethods[] = {
            {"texture", reinterpret_cast<void *>(&DrawableTexture), "@16@0:8"},
            {"layer", reinterpret_cast<void *>(&DrawableLayer), "@16@0:8"},
            {"drawableID", reinterpret_cast<void *>(&DrawableID), "Q16@0:8"},
            {"presentedTime", reinterpret_cast<void *>(&DrawablePresentedTime), "d16@0:8"},
            {"addPresentedHandler:", reinterpret_cast<void *>(&DrawableAddPresentedHandler), "v24@0:8@?16"},
            {"present", reinterpret_cast<void *>(&DrawablePresent), "v16@0:8"},
            {"presentAtTime:", reinterpret_cast<void *>(&DrawablePresentAtTime), "v24@0:8d16"},
            {"presentAfterMinimumDuration:", reinterpret_cast<void *>(&DrawablePresentAfterMinDuration), "v24@0:8d16"},
            {"flutterPrepareForPresent:", reinterpret_cast<void *>(&DrawableFlutterPrepareForPresent), "v24@0:8@16"},
            {"associatedSkiaSurface", reinterpret_cast<void *>(&DrawableAssociatedSkiaSurface), "@16@0:8"},
            {"setAssociatedSkiaSurface:", reinterpret_cast<void *>(&DrawableSetAssociatedSkiaSurface), "v24@0:8@16"},
            {"drawableTexture", reinterpret_cast<void *>(&DrawableTexture), "@16@0:8"},
            {"textureSize", reinterpret_cast<void *>(&DrawableTextureSize), "{CGSize=dd}16@0:8"},
            {"surface", reinterpret_cast<void *>(&DrawableSurface), "^v16@0:8"},
            {"isWaitingForCommandBufferCompletion", reinterpret_cast<void *>(&DrawableIsWaitingForCompletion), "B16@0:8"},
            {"setIsWaitingForCommandBufferCompletion:", reinterpret_cast<void *>(&DrawableSetIsWaitingForCompletion), "v20@0:8B16"},
            {"setPresentedTime:", reinterpret_cast<void *>(&DrawableSetPresentedTime), "v24@0:8d16"},
            {"dispose", reinterpret_cast<void *>(&DrawableDispose), "v16@0:8"},
            {"dealloc", reinterpret_cast<void *>(&DrawableDealloc), "v16@0:8"},
        };
        if (!AddMethods(drawableCls, drawableMethods, std::size(drawableMethods))) return;
        AddProtocol(drawableCls, "CAMetalDrawable");
        AddProtocol(drawableCls, "MTLDrawable");
        Renderer().runtime.objc_registerClassPair(drawableCls);
    }
    Renderer().metalDrawableClass = drawableCls;

    if (Renderer().runtime.method_setImplementation) {
        void *sel = Selector("nextDrawable");
        for (const char *layerClassName : {"CAMetalLayer", "FlutterMetalLayer", "CMPMetalLayer"}) {
            void *metalLayerCls = GetClass(layerClassName);
            if (!metalLayerCls) continue;
            void *method = Renderer().runtime.class_getInstanceMethod(metalLayerCls, sel);
            const char *types = method ? Renderer().runtime.method_getTypeEncoding(method) : "@16@0:8";
            if (!Renderer().runtime.class_addMethod(metalLayerCls, sel,
                    reinterpret_cast<void *>(&HookMetalLayerNextDrawable), types ? types : "@16@0:8") && method) {
                Renderer().runtime.method_setImplementation(method,
                    reinterpret_cast<void *>(&HookMetalLayerNextDrawable));
            }
#if HM_CA_HAS_HILOG
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMetalLayer",
                "Installed %{public}s nextDrawable bridge (cls=%{public}p drawableCls=%{public}p)",
                layerClassName, metalLayerCls, drawableCls);
#endif
        }
    }
    Renderer().metalLayerBridgeReady = true;
}

extern "C" bool hm_ca_renderer_flush_metal_layers()
{
    if (!Renderer().runtimeReady || !Renderer().facadesReady) return false;
    DrainReadyCommandBuffers();
    std::vector<PendingMetalLayerFrame> frames;
    {
        std::lock_guard<std::mutex> lock(Renderer().metalLayerMutex);
        if (Renderer().pendingMetalFrames.empty()) return false;
        frames.reserve(Renderer().pendingMetalFrames.size());
        for (auto &kv : Renderer().pendingMetalFrames) {
            frames.push_back(std::move(kv.second));
        }
        Renderer().pendingMetalFrames.clear();
    }
    if (frames.empty()) return false;
    if (!EnsureScene1EntryPoints()) {
        for (auto &f : frames) {
            if (f.layer) CallVoid(f.layer, "release");
        }
        return false;
    }
    if (!Renderer().cfDataCreate && Renderer().runtime.dlsym) {
        void *const rtlDDefault = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
        Renderer().cfDataCreate = CodePointer<void *(*)(void *, const uint8_t *, int64_t)>(
            reinterpret_cast<uint64_t>(Renderer().runtime.dlsym(rtlDDefault, "CFDataCreate")));
        Renderer().cgDataProviderCreateWithCFData = CodePointer<void *(*)(void *)>(
            reinterpret_cast<uint64_t>(Renderer().runtime.dlsym(rtlDDefault, "CGDataProviderCreateWithCFData")));
        Renderer().cfRelease = CodePointer<void (*)(void *)>(
            reinterpret_cast<uint64_t>(Renderer().runtime.dlsym(rtlDDefault, "CFRelease")));
    }
    if (!Renderer().cfDataCreate || !Renderer().cgDataProviderCreateWithCFData || !Renderer().cfRelease) {
        for (auto &f : frames) {
            if (f.layer) CallVoid(f.layer, "release");
        }
        return false;
    }
    void *txCls = GetClass("CATransaction");
    if (txCls) {
        CallVoid(txCls, "begin");
        SetBool(txCls, "setDisableActions:", true);
    }
    bool updated = false;
    void *colorSpace = Renderer().entries.colorSpaceCreateDeviceRGB();
    for (auto &f : frames) {
        if (f.layer && f.width && f.height && !f.pixels.empty() && colorSpace) {
            const size_t rowBytes = static_cast<size_t>(f.width) * 4;
            if (f.pixels.size() >= rowBytes * f.height && f.height > 1) {
                // Vulkan NDC (+Y down) renders Metal (+Y up) framebuffers vertically
                // inverted relative to top-left CGImage row order; flip rows before
                // handing the image to CALayer.contents.
                std::vector<uint8_t> rowBuf(rowBytes);
                for (uint32_t y = 0; y < f.height / 2; ++y) {
                    uint8_t *top = f.pixels.data() + static_cast<size_t>(y) * rowBytes;
                    uint8_t *bot = f.pixels.data() + static_cast<size_t>(f.height - 1 - y) * rowBytes;
                    std::memcpy(rowBuf.data(), top, rowBytes);
                    std::memcpy(top, bot, rowBytes);
                    std::memcpy(bot, rowBuf.data(), rowBytes);
                }
            }
            void *cfData = Renderer().cfDataCreate(nullptr, f.pixels.data(),
                static_cast<int64_t>(f.pixels.size()));
            void *provider = cfData ? Renderer().cgDataProviderCreateWithCFData(cfData) : nullptr;
            // BGRA8 premultiplied little-endian = kCGBitmapByteOrder32Little (0x2000) | kCGImageAlphaPremultipliedFirst (2)
            void *image = provider ? Renderer().entries.imageCreate(
                f.width, f.height, 8, 32, static_cast<size_t>(f.width) * 4,
                colorSpace, 0x2002u, provider, nullptr, false, 0) : nullptr;
            if (image) {
                CallVoidObjects(f.layer, "setContents:", image);
                Renderer().entries.imageRelease(image);
                updated = true;
            }
            if (provider) Renderer().entries.dataProviderRelease(provider);
            if (cfData) Renderer().cfRelease(cfData);
        }
        if (f.layer) CallVoid(f.layer, "release");
    }
    if (colorSpace) Renderer().entries.colorSpaceRelease(colorSpace);
    if (txCls) {
        CallVoid(txCls, "commit");
    }
    return updated;
}

extern "C" void hm_ca_renderer_cleanup_session()
{
    auto &r = Renderer();
    if (r.layerTarget.pendingFence) {
        hm_metal_objc_command_buffer_release(r.layerTarget.pendingFence);
        r.layerTarget.pendingFence = 0;
    }
    uint64_t directQueue = 0;
    {
        std::lock_guard<std::mutex> lock(r.metalLayerMutex);
        directQueue = r.metalDirectQueue;
        r.metalDirectQueue = 0;
        r.lastOverlayReadbackNs = 0;
        r.metalDrawables.clear();
        r.pendingMetalFrames.clear();
        r.metalTexturePools.clear();
    }
    if (directQueue) hm_metal_objc_queue_release(directQueue);
    if (r.fallbackRenderPipeline) {
        hm_metal_objc_pipeline_release(r.fallbackRenderPipeline);
        r.fallbackRenderPipeline = 0;
    }
    std::unordered_map<void *, HandleEntry> staleHandles;
    {
        std::lock_guard<std::mutex> lock(r.handleMutex);
        staleHandles.swap(r.handles);
        g_handleCacheGen.fetch_add(1, std::memory_order_release);
    }
    // Release child Metal/Vulkan handles before releasing MTLDevice handles.
    for (const auto &kv : staleHandles) {
        const auto &entry = kv.second;
        if (entry.snapshotTarget) hm_metal_objc_texture_release(entry.snapshotTarget);
        if (entry.kind != FacadeKind::Device) ReleaseRustHandle(entry.kind, entry.handle);
    }
    for (const auto &kv : staleHandles) {
        const auto &entry = kv.second;
        if (entry.kind == FacadeKind::Device) ReleaseRustHandle(entry.kind, entry.handle);
    }
    r.roundedTrackFrames.clear();
    r.registeredDevice = nullptr;
    r.defaultDevice = nullptr;
    r.runtimeReady = false;
    r.facadesReady = false;
    r.entriesReady = false;
    r.metalLayerBridgeReady = false;
}



bool EnsureEntryPoints()
{
    auto &ready = Renderer().entriesReady;
    if (ready) return true;
    if (!EnsureRuntime()) return false;
    // Darwin RTLD_DEFAULT is (void *)-2, distinct from Harmony's host value.
    void *const rtlDDefault = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
    auto resolve = [&](const char *name) -> uint64_t {
        return reinterpret_cast<uint64_t>(Renderer().runtime.dlsym(rtlDDefault, name));
    };
    struct Required { const char *name; uint64_t address; };
    Required required[] = {
        {"MTLCopyAllDevices", 0}, {"MTLAddDevice", 0}, {"MTLCreateSystemDefaultDevice", 0},
        {"CGColorCreateGenericRGB", 0}, {"CGColorRelease", 0}, {"CACurrentMediaTime", 0},
        {"kCARendererMetalCommandQueue", 0},
    };
    std::vector<std::string> missing;
    for (auto &entry : required) {
        entry.address = resolve(entry.name);
        if (!entry.address) missing.emplace_back(entry.name);
    }
    if (!missing.empty()) {
        std::ostringstream error;
        error << "guest framework symbols unavailable:";
        for (const auto &name : missing) error << ' ' << name;
        Renderer().runtimeError = error.str();
        return false;
    }
    Renderer().entries.copyAllDevices = CodePointer<void *(*)()>(required[0].address);
    Renderer().entries.addDevice = CodePointer<void (*)(void *)>(required[1].address);
    Renderer().entries.createDefaultDevice = CodePointer<void *(*)()>(required[2].address);
    Renderer().entries.createColor = CodePointer<void *(*)(double, double, double, double)>(required[3].address);
    Renderer().entries.releaseColor = CodePointer<void (*)(void *)>(required[4].address);
    Renderer().entries.currentMediaTime = CodePointer<double (*)()>(required[5].address);
    Renderer().entries.rendererQueueKey = *reinterpret_cast<void **>(required[6].address);
    if (!Renderer().entries.rendererQueueKey) {
        Renderer().runtimeError = "kCARendererMetalCommandQueue contains a null NSString";
        return false;
    }
    ready = true;
    return true;
}

bool EnsureScene3EntryPoints()
{
    auto &ready = Renderer().scene3Ready;
    if (ready) return true;
    void *const rtlDDefault = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
    auto resolve = [&](const char *name) -> uint64_t {
        return reinterpret_cast<uint64_t>(Renderer().runtime.dlsym(rtlDDefault, name));
    };
    struct Required { const char *name; uint64_t address; };
    Required required[] = {
        {"CFRelease", 0}, {"CTFontGetGlyphsForCharacters", 0},
        {"CGFontCreateWithDataProvider", 0}, {"CTFontCreateWithGraphicsFont", 0},
        {"kCTFontAttributeName", 0}, {"kCTForegroundColorAttributeName", 0},
        {"CGBitmapContextCreate", 0}, {"CGContextSetFillColorWithColor", 0},
        {"CGContextFillRect", 0}, {"CGContextSetTextDrawingMode", 0},
        {"CGContextSetShouldAntialias", 0}, {"CGContextSetTextPosition", 0},
        {"CTLineCreateWithAttributedString", 0}, {"CTLineDraw", 0},
        {"CGBitmapContextCreateImage", 0}, {"CGContextSetShouldSmoothFonts", 0},
    };
    std::vector<std::string> missing;
    for (auto &entry : required) {
        entry.address = resolve(entry.name);
        if (!entry.address) missing.emplace_back(entry.name);
    }
    if (!missing.empty()) {
        std::ostringstream error;
        error << "scene-3 CoreText bitmap symbols unavailable:";
        for (const auto &name : missing) error << ' ' << name;
        Renderer().runtimeError = error.str();
        return false;
    }
    Renderer().entries.ctFontAttributeName = *reinterpret_cast<void **>(required[4].address);
    Renderer().entries.ctForegroundColorAttributeName = *reinterpret_cast<void **>(required[5].address);
    if (!Renderer().entries.ctFontAttributeName || !Renderer().entries.ctForegroundColorAttributeName) {
        Renderer().runtimeError = "CoreText font/foreground attribute names contain a null CFString";
        return false;
    }
    Renderer().entries.releaseCF = CodePointer<void (*)(void *)>(required[0].address);
    Renderer().entries.getGlyphsForCharacters = CodePointer<bool (*)(void *, const uint16_t *, uint16_t *, int64_t)>(required[1].address);
    Renderer().entries.createGraphicsFontWithDataProvider = CodePointer<void *(*)(void *)>(required[2].address);
    Renderer().entries.createFontWithGraphicsFont = CodePointer<void *(*)(void *, double, const void *, void *)>(required[3].address);
    Renderer().entries.createBitmapContext = CodePointer<void *(*)(void *, size_t, size_t, size_t, size_t, void *, uint32_t)>(required[6].address);
    Renderer().entries.contextSetFillColor = CodePointer<void (*)(void *, void *)>(required[7].address);
    Renderer().entries.contextFillRect = CodePointer<void (*)(void *, CGRect)>(required[8].address);
    Renderer().entries.contextSetTextDrawingMode = CodePointer<void (*)(void *, int32_t)>(required[9].address);
    Renderer().entries.contextSetShouldAntialias = CodePointer<void (*)(void *, bool)>(required[10].address);
    Renderer().entries.contextSetTextPosition = CodePointer<void (*)(void *, double, double)>(required[11].address);
    Renderer().entries.createLineWithAttributedString = CodePointer<void *(*)(void *)>(required[12].address);
    Renderer().entries.lineDraw = CodePointer<void (*)(void *, void *)>(required[13].address);
    Renderer().entries.bitmapContextCreateImage = CodePointer<void *(*)(void *)>(required[14].address);
    Renderer().entries.contextSetShouldSmoothFonts = CodePointer<void (*)(void *, bool)>(required[15].address);
    ready = true;
    return true;
}

bool EnsureScene1EntryPoints()
{
    auto &ready = Renderer().scene1Ready;
    if (ready) return true;
    void *const rtlDDefault = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
    auto resolve = [&](const char *name) -> uint64_t {
        return reinterpret_cast<uint64_t>(Renderer().runtime.dlsym(rtlDDefault, name));
    };
    struct Required { const char *name; uint64_t address; };
    Required required[] = {
        {"CGDataProviderCreateWithData", 0}, {"CGDataProviderRelease", 0},
        {"CGColorSpaceCreateDeviceRGB", 0}, {"CGColorSpaceRelease", 0},
        {"CGImageCreate", 0}, {"CGImageRelease", 0}, {"kCAFilterNearest", 0},
    };
    std::vector<std::string> missing;
    for (auto &entry : required) {
        entry.address = resolve(entry.name);
        if (!entry.address) missing.emplace_back(entry.name);
    }
    if (!missing.empty()) {
        std::ostringstream error;
        error << "scene-1 CoreGraphics symbols unavailable:";
        for (const auto &name : missing) error << ' ' << name;
        Renderer().runtimeError = error.str();
        return false;
    }
    Renderer().entries.dataProviderCreateWithData = CodePointer<void *(*)(void *, const void *, size_t, void *)>(required[0].address);
    Renderer().entries.dataProviderRelease = CodePointer<void (*)(void *)>(required[1].address);
    Renderer().entries.colorSpaceCreateDeviceRGB = CodePointer<void *(*)()>(required[2].address);
    Renderer().entries.colorSpaceRelease = CodePointer<void (*)(void *)>(required[3].address);
    Renderer().entries.imageCreate = CodePointer<void *(*)(size_t, size_t, size_t, size_t, size_t,
        void *, uint32_t, void *, const double *, bool, int)>(required[4].address);
    Renderer().entries.imageRelease = CodePointer<void (*)(void *)>(required[5].address);
    Renderer().entries.nearestFilter = *reinterpret_cast<void **>(required[6].address);
    if (!Renderer().entries.nearestFilter) {
        Renderer().runtimeError = "kCAFilterNearest contains a null NSString";
        return false;
    }
    ready = true;
    return true;
}



extern "C" bool hm_metal_objc_device_dual_source_blend(uint64_t device);

bool RegisterDefaultDevice(std::string &error)
{
    if (Renderer().defaultDevice && Kind(Renderer().defaultDevice) == FacadeKind::Device) return true;
    uint64_t handle = hm_metal_objc_device_create();
    hm::probe::SyncCurrentGuestX18();
    if (!handle) {
        error = "Metal device creation: " + BridgeError();
        return false;
    }
    Renderer().defaultDevice = MakeFacade(FacadeKind::Device, handle);
    if (!Renderer().defaultDevice) {
        error = "could not allocate the Harmonios MTLDevice facade";
        return false;
    }
    Renderer().registeredDevice = Renderer().defaultDevice; // Keep the direct device alive for this offscreen probe.
    Renderer().devicesBeforeRegistration = 0;
    hm_harmony_surface_set_shared_device(handle, 0);
    hm::probe::SyncCurrentGuestX18();
    Log("INFO", std::string("Vulkan enabled dualSrcBlend=") +
        (hm_metal_objc_device_dual_source_blend(handle) ? "1" : "0"));
    hm::probe::SyncCurrentGuestX18();
    return true;
}

struct ObjectCleanup {
    std::vector<void *> objects;
    ~ObjectCleanup()
    {
        // Keep this one-shot offscreen fixture alive. Private Metal base
        // destructors expect implementation state owned by real Apple devices;
        // releasing the facade would mask the renderer's actual failure stage.
    }
    void own(void *object) { if (object) objects.push_back(object); }
};

void *MakeScene0(std::string &error)
{
    void *layerClass = GetClass("CALayer");
    if (!layerClass) {
        error = "CALayer class unavailable";
        return nullptr;
    }
    void *root = CallObject(layerClass, "layer");
    if (!root) {
        error = "[CALayer layer] returned nil for root";
        return nullptr;
    }
    root = CallObject(root, "retain");
    if (!SetRect(root, "setBounds:", {{0, 0}, {kWidth, kHeight}}) ||
        !SetPoint(root, "setPosition:", {kWidth / 2.0, kHeight / 2.0}) ||
        !SetBool(root, "setGeometryFlipped:", false)) {
        error = "could not set root CALayer geometry";
        CallVoid(root, "release");
        return nullptr;
    }
    void *background = Renderer().entries.createColor(0.1, 0.1, 0.2, 1.0);
    if (!background || !CallVoidObjects(root, "setBackgroundColor:", background)) {
        if (background) Renderer().entries.releaseColor(background);
        error = "could not set root backgroundColor";
        CallVoid(root, "release");
        return nullptr;
    }
    Renderer().entries.releaseColor(background);
    const double colors[3][4] = {{1, 0, 0, 1}, {0, 1, 0, 0.5}, {0, 0, 1, 1}};
    for (int i = 0; i < 3; ++i) {
        void *layer = CallObject(layerClass, "layer");
        if (!layer) {
            error = "[CALayer layer] returned nil for sublayer";
            CallVoid(root, "release");
            return nullptr;
        }
        CGRect frame {{20.0 + i * 50.0, 20.0 + i * 40.0}, {120, 120}};
        void *color = Renderer().entries.createColor(colors[i][0], colors[i][1], colors[i][2], colors[i][3]);
        const bool valid = color && SetRect(layer, "setFrame:", frame) &&
            CallVoidObjects(layer, "setBackgroundColor:", color) &&
            CallVoidObjects(root, "addSublayer:", layer);
        if (color) Renderer().entries.releaseColor(color);
        if (!valid) {
            error = "could not construct a scene-0 sublayer";
            CallVoid(root, "release");
            return nullptr;
        }
    }
    return root;
}

void *MakeScene1(std::string &error)
{
    if (!EnsureScene1EntryPoints()) {
        error = Renderer().runtimeError;
        return nullptr;
    }
    void *layerClass = GetClass("CALayer");
    void *root = layerClass ? CallObject(layerClass, "layer") : nullptr;
    if (!root) {
        error = "could not create scene-1 root CALayer";
        return nullptr;
    }
    root = CallObject(root, "retain");
    void *background = Renderer().entries.createColor(0.1, 0.1, 0.2, 1.0);
    if (!background || !SetRect(root, "setBounds:", {{0, 0}, {kWidth, kHeight}}) ||
        !SetPoint(root, "setPosition:", {kWidth / 2.0, kHeight / 2.0}) ||
        !SetBool(root, "setGeometryFlipped:", false) ||
        !CallVoidObjects(root, "setBackgroundColor:", background)) {
        if (background) Renderer().entries.releaseColor(background);
        CallVoid(root, "release");
        error = "could not configure scene-1 root";
        return nullptr;
    }
    Renderer().entries.releaseColor(background);

    void *container = CallObject(layerClass, "layer");
    if (!container || !SetRect(container, "setFrame:", {{48, 48}, {96, 96}}) ||
        !SetBool(container, "setMasksToBounds:", true) ||
        !CallVoidObjects(root, "addSublayer:", container)) {
        CallVoid(root, "release");
        error = "could not configure scene-1 clipping container";
        return nullptr;
    }

    // RGBA bytes in row-major CGImage order. Static storage outlives the
    // provider and image; CoreAnimation only receives these original texels.
    static const uint8_t rgba[4 * 4 * 4] = {
        0,0,0,255, 0,0,0,255, 0,0,0,255, 0,0,0,255,
        0,0,0,255, 255,0,0,255, 0,255,0,255, 0,0,0,255,
        0,0,0,255, 0,0,255,255, 255,255,0,255, 0,0,0,255,
        0,0,0,255, 0,0,0,255, 0,0,0,255, 0,0,0,255,
    };
    void *provider = Renderer().entries.dataProviderCreateWithData(nullptr, rgba, sizeof(rgba), nullptr);
    void *colorSpace = Renderer().entries.colorSpaceCreateDeviceRGB();
    constexpr uint32_t kImageAlphaNoneSkipLast = 5;
    constexpr uint32_t kBitmapByteOrder32Big = 4u << 12;
    void *image = provider && colorSpace ? Renderer().entries.imageCreate(4, 4, 8, 32, 16,
        colorSpace, kImageAlphaNoneSkipLast | kBitmapByteOrder32Big,
        provider, nullptr, false, 0) : nullptr;
    if (provider) Renderer().entries.dataProviderRelease(provider);
    if (colorSpace) Renderer().entries.colorSpaceRelease(colorSpace);
    if (!image) {
        CallVoid(root, "release");
        error = "CGImageCreate failed for the real 4x4 opaque pixels";
        return nullptr;
    }

    void *imageLayer = CallObject(layerClass, "layer");
    const bool valid = imageLayer &&
        SetRect(imageLayer, "setFrame:", {{-16, -16}, {128, 128}}) &&
        CallVoidObjects(imageLayer, "setContents:", image) &&
        SetRect(imageLayer, "setContentsRect:", {{0.25, 0.25}, {0.5, 0.5}}) &&
        CallVoidObjects(imageLayer, "setMinificationFilter:", Renderer().entries.nearestFilter) &&
        CallVoidObjects(imageLayer, "setMagnificationFilter:", Renderer().entries.nearestFilter) &&
        CallVoidObjects(container, "addSublayer:", imageLayer);
    Renderer().entries.imageRelease(image);
    if (!valid) {
        CallVoid(root, "release");
        error = "could not configure scene-1 CGImage layer";
        return nullptr;
    }
    return root;
}

void *CreateScene3Font(std::string &error)
{
#if defined(__APPLE__)
    const char path[] = "harmonios/src/main/resources/rawfile/target/bundle/Fonts/PingFangSC.ttf";
#else
    const char path[] = "/data/storage/el2/base/haps/harmonios/files/apps/SwiftUIHelloWorld.app/Fonts/PingFangSC.ttf";
#endif
    // Static storage keeps the provider's exact bundled TTF bytes alive. No
    // CTFontManager registration, system lookup or fallback font is involved.
    static const std::vector<uint8_t> bytes = ReadFileBytes(path);
    if (bytes.size() < 1024) {
        error = std::string("could not read the bundled PingFangSC.ttf font bytes: ") + path;
        return nullptr;
    }
    void *provider = Renderer().entries.dataProviderCreateWithData(
        nullptr, bytes.data(), bytes.size(), nullptr);
    void *graphicsFont = provider ? Renderer().entries.createGraphicsFontWithDataProvider(provider) : nullptr;
    void *font = graphicsFont ? Renderer().entries.createFontWithGraphicsFont(
        graphicsFont, 32.0, nullptr, nullptr) : nullptr;
    if (graphicsFont) Renderer().entries.releaseCF(graphicsFont);
    if (provider) Renderer().entries.dataProviderRelease(provider);
    if (!font) error = "CGFont/CTFont creation failed for the bundled PingFangSC.ttf bytes";
    return font;
}

void *MakeScene3(std::string &error)
{
    if (!EnsureScene3EntryPoints() || !EnsureScene1EntryPoints()) {
        error = Renderer().runtimeError;
        return nullptr;
    }
    void *layerClass = GetClass("CALayer");
    void *stringClass = GetClass("NSString");
    void *root = layerClass ? CallObject(layerClass, "layer") : nullptr;
    if (!root || !stringClass) {
        error = "scene-3 requires real CALayer and NSString classes";
        return nullptr;
    }
    root = CallObject(root, "retain");
    void *background = Renderer().entries.createColor(0.1, 0.1, 0.2, 1.0);
    if (!background || !SetRect(root, "setBounds:", {{0, 0}, {kWidth, kHeight}}) ||
        !SetPoint(root, "setPosition:", {kWidth / 2.0, kHeight / 2.0}) ||
        !SetBool(root, "setGeometryFlipped:", false) ||
        !CallVoidObjects(root, "setBackgroundColor:", background)) {
        if (background) Renderer().entries.releaseColor(background);
        CallVoid(root, "release");
        error = "could not configure scene-3 root";
        return nullptr;
    }

    // CoreText consumes the exact bundled TTF through CGDataProvider/CGFont.
    // It needs no font-service registration and no name-based fallback.
    void *font = CreateScene3Font(error);
    if (!font) {
        Renderer().entries.releaseColor(background);
        CallVoid(root, "release");
        return nullptr;
    }
    const uint16_t characters[2] = {0x9e3f, 0x8499};
    uint16_t glyphs[2] = {0, 0};
    const bool mapped = Renderer().entries.getGlyphsForCharacters(font, characters, glyphs, 2);
    Log("INFO", "scene-3 CoreText bundled glyphs mapped=" + std::to_string(mapped) +
        " hong=" + std::to_string(glyphs[0]) + " meng=" + std::to_string(glyphs[1]));
    if (!mapped || glyphs[0] != 28878 || glyphs[1] != 22312) {
        Renderer().entries.releaseCF(font);
        Renderer().entries.releaseColor(background);
        CallVoid(root, "release");
        error = "bundled PingFang SC did not map 鸿蒙 to the required real glyphs";
        return nullptr;
    }

    void *string = CallObjects(stringClass, "stringWithUTF8String:", const_cast<char *>(u8"鸿蒙"));
    void *white = Renderer().entries.createColor(1, 1, 1, 1);
    void *attributeValues[2] = {font, white};
    void *attributeKeys[2] = {
        Renderer().entries.ctFontAttributeName, Renderer().entries.ctForegroundColorAttributeName,
    };
    void *attributes = string && white ? CallObjects(GetClass("NSDictionary"),
        "dictionaryWithObjects:forKeys:count:", attributeValues, attributeKeys,
        reinterpret_cast<void *>(2)) : nullptr;
    void *attributedClass = GetClass("NSAttributedString");
    void *attributed = attributes && attributedClass ? CallObjects(CallObject(attributedClass, "alloc"),
        "initWithString:attributes:", string, attributes) : nullptr;
    void *line = attributed ? Renderer().entries.createLineWithAttributedString(attributed) : nullptr;
    if (attributed) CallVoid(attributed, "release");

    // This is a real opaque BGRA CGBitmapContext whose storage is owned by
    // CoreGraphics. Only guest Apple frameworks shape and rasterize the text.
    void *colorSpace = Renderer().entries.colorSpaceCreateDeviceRGB();
    constexpr uint32_t kBGRA8Bitmap = 1 | (2u << 12); // premultipliedFirst | 32Little
    void *context = colorSpace ? Renderer().entries.createBitmapContext(
        nullptr, 224, 64, 8, 224 * 4, colorSpace, kBGRA8Bitmap) : nullptr;
    void *image = nullptr;
    void *imageLayer = nullptr;
    bool valid = line && context;
    if (valid) {
        Renderer().entries.contextSetFillColor(context, background); // the exact root CGColor
        Renderer().entries.contextFillRect(context, {{0, 0}, {224, 64}});
        Renderer().entries.contextSetFillColor(context, white);
        Renderer().entries.contextSetTextDrawingMode(context, 0); // kCGTextFill
        Renderer().entries.contextSetShouldAntialias(context, true);
        Renderer().entries.contextSetShouldSmoothFonts(context, false);
        Renderer().entries.contextSetTextPosition(context, 0, 16);
        Renderer().entries.lineDraw(line, context);
        image = Renderer().entries.bitmapContextCreateImage(context);
        imageLayer = CallObject(layerClass, "layer");
        // Match the native CARenderer CGImage row orientation, as in scene 1.
        CATransform3D flip {{1, 0, 0, 0, 0, -1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1}};
        valid = image && imageLayer &&
            SetRect(imageLayer, "setFrame:", {{16, 16}, {224, 64}}) &&
            SetDouble(imageLayer, "setContentsScale:", 1.0) &&
            SetLayerTransform(imageLayer, flip) &&
            CallVoidObjects(imageLayer, "setContents:", image) &&
            CallVoidObjects(root, "addSublayer:", imageLayer);
    }
    Log("INFO", "scene-3 guest CoreText bitmap line=" + std::to_string(line != nullptr) +
        " context=" + std::to_string(context != nullptr) +
        " image=" + std::to_string(image != nullptr));
    if (image) Renderer().entries.imageRelease(image);
    if (context) Renderer().entries.releaseCF(context);
    if (line) Renderer().entries.releaseCF(line);
    if (colorSpace) Renderer().entries.colorSpaceRelease(colorSpace);
    if (white) Renderer().entries.releaseColor(white);
    Renderer().entries.releaseCF(font);
    Renderer().entries.releaseColor(background);
    if (!valid) {
        CallVoid(root, "release");
        error = "could not create the guest CoreText bitmap and real CALayer contents image";
        return nullptr;
    }
    return root;
}

void *MakeScene2(std::string &error)
{
    void *gradientClass = GetClass("CAGradientLayer");
    void *gradient = gradientClass ? CallObject(gradientClass, "layer") : nullptr;
    if (!gradient) {
        error = "could not create the real scene-2 CAGradientLayer";
        return nullptr;
    }
    gradient = CallObject(gradient, "retain");
    void *red = Renderer().entries.createColor(1, 0, 0, 1);
    void *blue = Renderer().entries.createColor(0, 0, 1, 1);
    void *colorValues[2] = {red, blue};
    void *colors = red && blue ? CallObjects(GetClass("NSArray"),
        "arrayWithObjects:count:", colorValues, reinterpret_cast<void *>(2)) : nullptr;
    const bool valid = colors &&
        SetRect(gradient, "setBounds:", {{0, 0}, {kWidth, kHeight}}) &&
        SetPoint(gradient, "setPosition:", {kWidth / 2.0, kHeight / 2.0}) &&
        CallVoidObjects(gradient, "setColors:", colors) &&
        SetPoint(gradient, "setStartPoint:", {0, 0.5}) &&
        SetPoint(gradient, "setEndPoint:", {1, 0.5});
    // Do not set `type`: the scene exercises CAGradientLayer's default axial mode.
    if (red) Renderer().entries.releaseColor(red);
    if (blue) Renderer().entries.releaseColor(blue);
    if (!valid) {
        CallVoid(gradient, "release");
        error = "could not configure scene-2 colors, geometry, startPoint or endPoint";
        return nullptr;
    }
    return gradient;
}

// Lossless validation data from the native Apple CARenderer/Metal scene above,
// captured on the same Mac before any bridge tolerance was considered. Apple's
// gradient dither repeats every 32 rows. The first row stores literal BGR bytes;
// each later row stores signed [-2,+2] BGR deltas in three bits per channel.
// Alpha is opaque throughout. This data is only an expectation for readback:
// no reference byte is ever uploaded or used to construct the rendered scene.
const std::array<uint8_t, 9696> &Scene2ReferenceBytes()
{
    static const auto decoded = [] {
        static const char encoded[] =
            "ASb+Aib9Ayb9BCb8BCf7Bib6Byb4CCb4CSb2CSb1Cib1DCfzDSfzDSbyDybwECbwECfvEiftESjtFCfsFCfrFSbqFyjpFyfoGCfnGiflGiflGyjkHCjjHSji"
            "HijiHyjgISffIijeIyjdJCjcJCjcJijbJyfZKCjZKSjXKSjWKijWLCnULSnTLSjTLyjRMCjQMCnPMijOMSnONCjNNCnMNSjKNynJNyjIOCjIOinGOinGOynE"
            "PCnDPCrCPinCPynBQSm/QSm/Qym+Qym9RCq8Riq7Rim5SCm5SSm4SSq3Sim3TCq0TSq0TSqzTymyUCqxUCqwUiquUSuvUyqtVCqtVSqrVyuqVyqpWCqpWiqn"
            "WiumWyulXCukXCujXiujXyuhYSugYSufYiufYyueZCudZiucZiuaZyuaaCuYaSuXaiuXbCyVbCyVbSuUbyuScCuScCyRciuPcS2PcyuOdCyNdSuMdyyLdyuK"
            "dyyJeSyHeiyHeyyGfCyFfC2EfiyEfy2CgCyBgSyAgix/gyx+hC1+hi19hix7hy17iCx5iS14iix4jC52jC51jS11jyxzjy1yjy1xkS1wkS5wky1vlC1ulS1s"
            "li5sly1qly1qmS5omi5omy5mnC5lnC9lni5kny5joC5hoS5hoi5goy5fpC9epi5dpi5bpy5bqC5aqS5ZqS5ZrC9WrC9WrC5Vry5Try5Try9SsS5QsTBRsy9P"
            "sy9PtS5NtjBMty5Lty9LuS9Jui9Iuy9HvC9GvDBFvi9FvzBDwC9CwTBBwjBAwy9AxDA/xTA+xi88xzA8yC86yTA5yS85yzE3zDE2zDA2zy80zzAzzzAz0TAx"
            "0TEx0zAw0zEv1TAu1jEt1zAs1zAr2TEp2jEp2zEo3DEn3DIm3jEm3zEk4DEj4TEi4jEh4zEg5DIg5TEf5jEd5zEd6DEb6TEa6TEa6zIY7DIX7DEX7jEV7zEU"
            "7zIT8TIS8TMS8zIR8zIQ9TEO9jMN9jEM9zIM+TIK+jIK+zII+zII/DMH/jMG/jMF0aJFkSIpUyRp2iRtipZoU6ZQkyIxiiRJkyJJk7JJUzZp0SJJmZJBkiQl"
            "SyRJ2iRJSpZsCqRs0yJRiiRFkrRIm6JJUraJkCRJ0SRBkSIpUqRomiRpihZpEpZs06IxkaQlkrJIWjIpUzaJkSRpkZRFkSIpUyJp2yRJSqZIE6RMkiItkiQp"
            "k6RMk6RJU6ZpkKREkiRFkiQFSiRF2iRpQpRMCiZt0yQtkqQp0qJom6QpUiZpiKRI0iJFkSIJUyRpmiRNQZZoEyZt06ItkTQl07JMUyRJk6ZpkKRompJF0iIp"
            "UyRl4iRtSpZsEiZtkyJNkiQpkqJIm6RJS6ZpkKRIkaJFkhQlSyRJ2iJtipRsS6Zw0yItiiIlkzJNk7JJirZliCJJyqRJkqRIirRMkaZtUhRlkiZxiqItkTRJ"
            "lKJtkqRJUbRI0hIpkiJJUyZFiaZMiaZtURRJkiRtiqJN0bREk7JxWiRJkTZt2SQpyTRJm6RIybZMUJRpURRJWSZtkiIukTZFUzJtUiQpkjRp0hRJiaRNkiQp"
            "ijRNiaRpUiRFUqRsiqIt0aRIVCJxk6ZJiSRp0RQlkjRJk5QkiSZJkZRpEaRIUSZtk6RN0SRFkyJtWxYpiSZtkSQpyiRJkpQoijRNUaRtSSRpWjZxizQukbZE"
            "lDBxUyRFiiRJkhRJkqQpkxRFiTZNkZRtUpRoUiaNk6RN0bRIkyJtm6QliSRJkRQpiiRJk5REiqRMkaRtURRpkiZxi6QtkTRFlLBxUiRFiTZJkiIp0TRpirJI"
            "UrQokjZJiiZtU7ZIiqINkSZlUxJNkjJumqRMkZRJ2SRJiiRJUqYokjRJSaRMUqREyjItkaRkUyRtUqJJmiRtkKZJ0bZokqRImbRMmiRJiSZNWqZEkqItmRZl"
            "UiJNUrJJmqRskaRJ0SZJiiJJkrQokzRFSrZMUrRIirINmZZEU5RMizRqmiRNkBZF0jRpyqRIkaYomiRlSbRMEiZFkyQtmRRFmpJsU6RJmiRNiCRJ0aRoiqRI"
            "mrRIkjRJSbZsGjRJi7QNUSZFk6JMS7Rp2iRNkSZF2SRJyqJokbYomiRpSqZwEjZlk7QtkaREk5JMkyJKmhRNkBRJ0TRpiqRIkqQokjRJiSRtUiZJiiIJUSRF"
            "kyJxUrJp0iRJSaRJ2RJFkqIoSzZJ0rRNipREkzYtkqIxiiZJVKJpk6JJUiRJ2RRFmZJEkyQpSigpyrRNSpRIi6RM0qJRwSRJW6Rtm5IpkqZt2SRJ2ZJEm5Qo"
            "kjZN0SRNiZREk6ZI0aIxiSZJW6JpUyIpUyRt2SRFkRJJmhIpi7ZJyrRNiqREk7YskbIxyiZJUyRtlJQlkqRp2RRFmqJIkxQJiqYp0iJJSqQoSyZN0qQtyaRJ"
            "myKJlJQlUiZt0aRE0ZJIk5QIU7ZJyjJNgaREUzZN0rQtiTZJmyJtUxRFi6Rt2aRE2RJJkxIpSrhJ0rJtSqRISzZNkqItyjQpkyJpm5QlSiRpmZREmZJEk5Qk"
            "SyYp0jJNiqRIiyZN0qItiTQpnKJtk6JFirZpkSRF0pRlkrJEkjRJ0TRtipZImrQwkyQukSJpUiAtkrRtUqRIioJpmhRFSzQhiSRJkTRNSpZIkrRMy6RN0SJl"
            "UiJRmrRNkiZpkZRJ0iZlkrQk0bRMmSRtihhJmqRMkyQumCJlUiBNUjRJkqRokpJpkhRFkjIl0TJJ0jRNSqZImrQsizQu0SJpUiIxk7RJkiRpSQRlkyRlkjQh"
            "iSRJmiRtSqYokjZN1KYtkaJpkpJMk6RJkiZpSRJJ0xRlkrQkkTRJkjRNSphImjRNkzYukSJlUqBQUzRJkiRpURRl2xRFkzJFiTRJ2iRtUpZMWrZMkyYu0SJp"
            "UqIsk6RJkiRpSQRpkhRlkqRAiiRJkTRNkpZIkrRQ06QpkSJFUiBRkrRJiTZlSZJJkqJpkiQpUqQo0aRNSSZFUzRNSqItUiRpkyItkqRpmbZI0hRpUqJpiyYp"
            "SqYokaRJSSRJUiRpiiJNkSRpkzRNkpJJmTZt2hZpkSRpkiQpkbRIkBRJiSZFWqZIiqAtUSZFkjJNkqJFmaZImhZpiaRtkhQpkiQp0aRJSTRFUrRISqAtkiRJ"
            "UyQtk5RlkSZJkpZkUiRtkxQlSaYomZRJSTRJUiZpkyItUaRJkiJNk5RFkaZMkaZoiiRtkhQpUrRIkSRNSTZlWjRJSrItUTZFkzJRk6RlkSZNmpZkkpRN0xRJ"
            "UqYo2aJNUSZpUjZpUqItkiRJkyItk5RFkaZIkZZoUiJpkxRFSqQokaJNUSRJkyRtiiIpUSRJkzJRk6RlkTZJkiRlkSJFkSRJkjZJ2jZpiphIU7ZMk6IxSyRJ"
            "UyJJ0yJJUqRskZRJmSJFSiYpiiZJmiZpipZISqRo0iJRiiRJWjRtmyJJkqaMkCRNmTRFkSQp0TZpmqZoihhJUqZokqIxkqRFUjJpkyIpkqaMkRRpkSRJUSQp"
            "0jRJ2yZpiqZIU7RIkrItkyRJUiRN0yRJkqSMkRRJmTRJkSQpiiZFo6RkiqZISqZo2yQtkqRJmiJtkyRJkqaMiCRJkSRJUaQokjZJm6RoiqhoU7Rsk7QtUiRF"
            "kjJtkyRJkqaMURRpmSQlkhRJijZJoyRpkqZsErZom6ItkyRJkiRN0yRJkqRsUBRJkSJFkZRIiiZJmrRokqZoS6Zs0yItSiRJmzJtkyJJkjZpSaJJ0qQl0bRE"
            "SrYo2iRNSpZEk7YsiyQxijRpTCJNUqRJkrJIkpJFmqIlkrRESrYo0hRNSZRIi7RMyzIxyTJFUyRNWqQp0jRtkaRJ0qRF0qRIibZM2hJtSRZFkrZIyqIx0aRF"
            "UyJNGiQlkjRpkhJF0qQpkaREijQp0iJNSqZEk7QsijIR0iRJSyRNU6Yl0iJpkhRFkqRJ0qQkijYp2hJpCaRIijZJ0zQx0aJFkxRNWpYl0iRtiSJF0qQl0qQk"
            "ijZJ0iJNSaZEkzRNy7QNiTRFlCJNEiZF0iRpkhRl0qQl0qREirYo2hJtEqZIUjZNkzQtyjRJi6RMWpQlyiJpkRRJkqQl0qRESrYo0iJNUZRIizRNyyQtiTJF"
            "VCJRUqRFyjRJiqJFkaRFyqJIUrRIkrZti6ZoW6ZMk6ItSSRJkqBJkrRNUyRNkhRFUSRFiiRJEqQokqRJSqRoU6Rsy7ItiaRImrJpmqRNkiZtmiRFkTZl0qRI"
            "UbRIkiRpiiZJWpZo0qItkSRFkrJpmjRJUyRtmhRliSZJkiJJUrJIkqRJS7ZIW6RMkrItkaRIUqJJk6ZJkyRNkhZFUjRp0qQoUaQkkqRpSqRIEiZp0yQtkSRJ"
            "mqJpmqRJUiZNkaREkiRJ0qQoUrRIkjRtgqZoGyZt07IpUbREkjBpkjRJkyRNkpZkkqRF0hJJUrREkqRtS6ZsEiZtk6IpkbRIkiJJmqRJkyRNkZREUSRFypRI"
            "UqQokrRtiqRoU6Zs0yIpSSQpmrBtkrRJiqZJUiRF2aJJSiQliyZNkTRNiSRNkqYok6IxkjRJnCIp0yJJmqRo0ZRJmRJJSyYliiZNkSRJiaRMkqZEijJRyjRJ"
            "WyRJ2yJJmSSJ2JZJ2SRlUiQlyqZsWSRJgSZNkaZEkqItkiQpWyJJkiIpmqSI0ZRp0SRJUiQlyiRNkiRJgbRMUqYoirIt0iQpWyQt0yRJmiSJ0BZFmSRpkiYl"
            "yiZNmiRpQbRMUaZEkyQtkiQpm5RI0xQpmSaJ0BRJ2SRJUqQkkiRtUiRNgDZtUrZIi7QtkjQpnKJMkyRFmiRp0RZp2RRJkyRFiiZNmSRtSaRwUaZEk7RNkjQp"
            "k6Qo2yIlkiRp0BZJ2SRJUhRFiyZNkTRNiSRtkqZIkyItkjIpnCJN0yJFkTRlkZRJkqRF0bRIk7RIkqZtkhRFS7ZQyyItijRpSyRNk6JNkqRIkhRJUiQliqYk"
            "kqRIkqZNUpRISrRsyzItybRkUiRNm6JNkiZNmSRJkiZF0qQokrRompZpiRZJSqZMy6It0TZlUiRNWyBNkqZMmhRpiqQpkaQokjRJk6ZJiqRECrRMyzIN0qRI"
            "SiZNk6JJkiRJkRRFUyRJ0qYkkiRJm5RpSqRICjZt1CQt0SRFkiRNm5JJiqZMkaRIiiQp0iQokrRoUqRtiZZoCzZNzLItkTZFkyRRUyJJiiZNmZRkkpQl0qRI"
            "kqRImqRtUpRoCjZt1DIt0rRIiqRMm5JJiqRIkZRISiRF0qZEk6RIkqRtkhRJS7ZwyyItkTRFUzRRk6JJiiZJkiJJ0bRFkSJJSrRIkrRJSqZIk7Ysi7ItkiJJ"
            "kyJJk6RtWqRkmhJJmSJFUiRJSqZIkbJJSqZIk7RIi7It0pJEmjRpmhRJmiaJohJJ0TRFkhRJkrRMmSJJiaZIUrZIi7IpkRRFmjJJmiJJmqRkmhJpkaRJURJJ"
            "irRIkrJJSrZIU7Yoi7IJ0pJIUiRJk6RJkiRlmpREkjRJkhQpSqZImiJJSiZIUzZJkzQpkhJFmiJpmxRJkpZomZJI0jRJkpQoUrRIkjJNSaZoW0Yti7QJkSRF"
            "mzJNkyRJkhZpmpRk0qQlkhJJSrZImqJNUiZsU7ZIk7QpkqJIkiJJm5RJkhRlmZJIkTRFkpRISqRIkjJJSqZok7ZMi6QpkiIlm7JtkyRJkiZlWhJJybJJiSRF"
            "ijRJmqRtiZRIk7ZMk6IRkqRtWyQpkyJqkTRJ0YRJkaJJiqRFSiYpkiRNSZRMiqRIk6At0iRpWiRJmqJpkTZt0JRNybRpkiRJiTRJmRRtiJZIkqZIkqAt2qZJ"
            "WqRIWqBJkjZp0ZRJybJNkaRFirRJkqRNiaRIkjZIkqAN2iRNW6YokyJqkTRp0IZJkrJtkiRFiSQpmiRpSZRMiqZIk6It2qRJmpRIm5JFkTZtyBRNyrJNkiRJ"
            "ijRJkiRtgJZokrZMk6INkjZJm6RIU6Jl0qZtkRZJ0aJJkhJFijZJmqRtSZRsUrZom6It0jRNkqQomxJGkSRpkBRNibJJkhRFiiQpkiRtiZRMi6ZMk5INkjRJ"
            "myRNk6Jl0bZpiZRJ0iJFiaJIW6ZI0iROkiZpU6RoiyIxUiJFSqJJkqRNUqZokqRFkhJFSqQoUqZIkaRNkZRMS6RoizJRkSJFUrJtWpRNUiZtmSRJ0aREkqQo"
            "WrZImZRtkRZJUqRok7ItWaRFSrJNUqQpUqZokiRFiRRJUaIoWiRJ0iRKkiZJU6RoizItmhJFSiJNk5ZJkiZpkSRFkiRJkqQoUiZFmqRpSaRMSiZplDQtmZJF"
            "kiJtW5YpUhZtkSRJ0qREkiQoWjRJkqJNiSZpUzRpjDItWSQlijJNU6ZJihZpUiZFkhQliqJIUiZJ2iJukqZsEiaJlDItkiIliiJNmxYqShZpUSRJkiJFiiRI"
            "U6RIkqJNkSRtSyRpiyItUSIlkrJtU6RJiiZpUqRFkiJJ0rIkkjYp2SZpUZZoU6ZMkqJRiiZpUyJNkrRpmqJIipJpkiJJ0zQliiYpmSZFURZoSqZs0qJRiiRl"
            "WzRxWiRJmqRskSRpkjRJ2qQk0jZNmaZkUZhoUqZs0qJNkSZFWjJNUTJJkqRskiJpiSRJ2iIF0rYp2iZFUSZoUqZMkqItkiZJUyRRkqRJkqJoiRRlkjRp0qQE"
            "iqYpoiRlSRZISiht06RNiqRFmiRtUiRJkqRMiSRpiiRJ0qQEkjYpmqRoSZhoUjZtk6QtSTZFmzJRUiRJ0qRMUSRpkiRJ06IkkjYp4SRpURZsEihtmqRNijRJ"
            "k6RMkqRJkqJMSRRpkiRJ0qQgiiYpmSRpUZZoS6Zs0qJNijRFmzJxUiRl0jRJSqJpkaRFiqRISjRJ0aRJkhZFkkYpiiQNyjRFUyJJk6JJkjRtkRRJmRRFSiZJ"
            "SjQp0CRJkhZJirZIyjQtyiRFUyJJm6JJkjaNmRZN0SRlkqZIkbRI0BRJkhZFUbYkkqQN0SZFUiJJk7IpkzSNkRRNkSRJiiQpijJJ0aRJkiZFUsYoijQN0iRF"
            "UyJJlKJJ0qSNkRZJkiRpiiYpiTQl2RRJSqZISjhF0yQNyiRFkxJJlKJJkiaNkCRN0SRJiqYokjRJkSRNihZlUkYpijQNiTZFkyJNlKJJ06ZtkRZJkRRJiyRJ"
            "STRF2aRJUpZISkhFkjQtyjRFkyJJm6JJkiRtkJZMkSRJipZESjQp0SJJkhRJijZJyiQJyjRFk6JNk6JFyrZpUSRJ0TJFijJFUzQt0bZtiqZoUiZNSqJNirJI"
            "U6JJkiROUaRs0QJlmSJFSzRFSyYJ0bZNiZZMUiRNiqJNirJEW7RpmqRJSSSNkRRl0TRFkiQlkrQskaZtiRZNWSZJiiJOkTRFWrRJUqQpSqRskhJl0SRJUiIl"
            "kzQt0rZNiqZIUqZMSqIt0qJIUyRNkyZKiSRtkQRhmjRJkyQliiQp2qZpSaZMEiZpk6RNkiJFmyRpkqQpSSRtiRJl0iRJkqQkkzQtkrRNgaZoGjZNiyQukbRE"
            "myJNUqRJiiRtkRRh2SRFiyJFUjYp2qRtiqZsEiZtU6RNkrJIkyRJmiQqSRRtkQRlkTJFiiRFSyQN0rRNiaZsUiZNiqRJkrIkW7JtkqRJiSRpiZJlkqRJ0aIo"
            "miRN2SZpSiZlkrYs2qQNijRJU6RJkrJNmiRpmpRJkpQpkiQlkSYpkSZJSRRpkrRI0qQtybRIW7RNmqJNkSZpmqRJ0SZJ2SQp2TRNmJZkSRZpkbZI2qQtkTZF"
            "WqRJUrItkhRpWqRJiZYpmSIpmiRJ0SZFSiRlkrYo0rQN0jQpU6ZNk6RNkhRpWpRFkiZJ0iQlkSRJmSZlCaRIkbZI2yYtkTQpmqRJUqRNkRZpUaRJ0iRJkaQI"
            "mjRJkaZoSSZpUsZI07YNiUYlWyRNUrRJ0pZpWiZJkpQp0hIpkSZJmSRpEiRpUrZI2qQtisQoUiRNmqRJkhRpWRRJkiRJ0pQkkiQpmSRpSSRpkrZI2iQNiTQp"
            "W7RNUrJJ0aZlUqRJkSJlirRIUjZJ0qRNihZlU7Ysk6ItijJJU6BJUiJKmrRkkRJJmRJFirZESShJ0aRNSpRoS7RMy7ItyrJIU7JNWqAp2baImSRN2CRlkrQo"
            "UTZJkZRpihZpUqZIk6Ip0TRFUiBNUqApmraImRJJkBRJkrQoUjZJ0qRJSqZEU7YskrIp0rJIUyJNUyIq2rSEkRRJmSRlyqYkSSZF2qRpSqRISiZJ0yQpyjJJ"
            "kiJtU5IpmbaIUCJJ0SRFiiQoUjZJkiRNSaZkEzYtk7QpiURFkyBNU6Ip2qZoWRRJmRRFyqRISTZJ2qJtUpZoEjZJk6QpyrIokyJNmyIqkqRkUBRNkSJliqRE"
            "SiZJ0qJNkhRpSzZN0yQpijIpU7BtUqIl0bZkUSJJ0qRFkqRIUyYp0TRNSRZJU7ZIkxQxkiZJiyRJkyRpUyJN0gRFmqQlkiZFSiYp0TRNSRZNUqRoyiRRyiRJ"
            "kzRpmyRJkhRx2RRJ0iZFmiRJkiZJmaRMSRZJUqZkkqQt0SZFUjRJm7JIUxRt2hRp0aRFkiRJkqQp0jRNSSZJUrRIiiQt0iZJSyRNlCRJk5Jt0gRFkiRF0iYl"
            "SqYl2SRNSSZNSiZlkyZN0iQpkiRpmyRFUxRx0RRJ0iRFkqQoUiZJkbRQQSZJUjRpk6YtkTYlkzJNk6Rkk5Rt2hZl0qQl0yRFUiYl2SRtSRZNErZokyRN0qQo"
            "iyRJmyRFkxJNkQRp0iRFkpZESyYp0TRNSRZNS6Zo0xQtkiQpk7RtkyRliqRNkhRF0RRpibIoUzRJ2TZpUiZlUiZNkpItUjRpUyJJirRJUrZIkpJFmRRJirQk"
            "UiRJkSZJUqZoUiZtiqItkbJoUzRNkqRJkjZpkZRJ0aZoirIokjRpmaZoUihlUShpkhIuUSRpUiRNijQpUjZpkpJl0RZNiSIpkzJJ0jZFUjZlUiZNiqAtkiRp"
            "U6RMi7ZJkiZpkRRFmiRtiqQkUiRJmSRlCqZoUShpkpItUSJpUqRMk6RJUiZpiRRJ0ZRMiqIoUzRpkbRoSihlUjZNkiIqUTRpU6JMizRJkiZpkhRl2RRNiqJI"
            "UiRJ2SRpUqZoUShtkqIpUrJIU6RMk6RJUiRJkRRJkRRpiqREUyRJkTRpUiZpkiZtkpIpUTJJUzJNi7RJkjZFipJF0SJliqRESzQt0TZpSiRJkyZJWrRRiiRt"
            "i7JJk6JNkrRImRJJmRJFSyZFSjQpkSRJSZQoiqRokrJRypRokrRJWhJNkrRsmSRJ2SRlkqRIkjRNmSRpiRYpkqZkmrJNkRRJUjJJWiAtk6RMmhRpkRRJkiRF"
            "irIp0iRFSiQpUqRIUrIt0hRNSjRJk5JN0qRImRRJmiRpk6ZESrQpmiRlSaQoSiZlmzRNkhRJkiJJWxIpkqRMkaRI0SRpkqRIUjJNkqRISSRJUjRpm7QtkSRJ"
            "kzJJUyJJ0yRNmZRomRRFixRlSjQp2iRpUqRMUiZpW7RN0qRMijRJm5IpkqRImZRIkSJli5ZESzQtkSRpUSRJiyZpmyRNkiRJk7JNUyJJ0jRJWSJJ0qJF0qIk"
            "UjYt2qRtkiRNkrZsiyItiiJFkyRpWzJqUbRk0hJJkpJFkyQlUSYt0pRJkpRMkqZsiyJNiiJFmyRtW6JJkTZp2RQt0iRF26IkmbYs2pRpkhZNkaZoi6ItkiRB"
            "U6RoWrJJkjRp2hJJipRF2iIlkjYt05RJkqQskrZsiiAtkiJFU6RsUyRqkSRl0RRJk6RF0yQlkSYp25JpiqQsUShtiyJNkqIlm5RsW6JJkSZp0RIp0iRF06Ik"
            "mjYt0xJtiSZNUjZti7ItUjQlk6JsU7JlkiRp2RRJkpRF0yJFUSYp25JtkqRQUjiNiyJNkjIlk6RsmyJGkSRlkRRNkqRF05QkUiYt26JtkiRNkiZtiyIpkjIl"
            "myRtW7JlkTZlkZIp2SRJkTJJUqRI0rRJkZZIS6ZMkqQRkiRpU6BJk6JNkiRJ0hJF2ZRIUjQlSqYk0SRJUZRMS6RIyqIx0qRoW6JNm6ItiiZt2RRF2aZokiQp"
            "kTRIkSRJiJZIUqZIkqIRmSZlU6BJUqItiyRJmhRF2SZNUSIpkqRI0qRJSaZIS6ZIkqIR2qRoU6JNk6QtiqRJkRRF2qRokiQliaQk2iRpSSRMSiZJ0yQR2hRJ"
            "m6JJk5QtiiZNkSRF2aRIUqQokrRIkjRNiKZoUzZJk6QNmaZEkyBNU6Iti6ZNmhRF2RRJkiJJkqYk2qJtUSZMSqZok6Qt2qRIkyJJk5ItiiRJkRRF2aRIUqRE"
            "SqQo0jJJkaRMS6ZI0qQNkiRJm6BNk6JJirZJkqJFkqQliqIokqZImrRJkZZsiyZNkiItiqRpUzJJkrRJWTRJ2hJJkiQhiqQokqZIkbRJkZRsiiRpyjJNyiJp"
            "UjRtWrRJWSZpmZRI0jQh0qQo0aZIWSRJiJZskiZpkiItkaRlUjJJUrQpWiZpmpJoiqQlkqIo0iRJkrRJiaZsSyRNkjAtyhRpUjRNk7RJUSRpmZRIkjRF0qQo"
            "kiZFmrRJSaRMSiZp0zJNiZJJkiRpU6RJUSZpkZJI0iQlkpQokiRJUjRNiKZsUzRtkzItiSRFkzJNUrRJUiZpmpRokqQly5IokiZJmrRNkaZsSiZpkzJJiiRJ"
            "UrRMkqRFUSRpmZRIkiQlipQokqZImrJJkZRsiyZt0iIpiSJJUzJtUrRFkbZFkhJJ0SRlkTIpkiZJmSRtipRIk7YomqQtkiZFUyJNk6JtWiRpkYRpkSJlkjQl"
            "SShJkRRJipRIkjRIkqQtkqREWiRNmqJNmiaNmJZJ0SRl0jQpkTZNmRRpipZIkiZEmiQumiZBWiJNUiJNUiRtWZRpySRpkTIpkaZJkhRJiqRIkzQokqQt2qZE"
            "UyRRk6RJkqRpUYZlkiRp0jQliShJmhRpiiQoirZIm6QtkiRFmiJNk5RJUiZtUJRJ0iRpkjQpkjZJkiRNiqZIk7RIkyQukjZFmyJRUyRpkqRtWZZp0RRJ0iIp"
            "kShJmhRtkqRMUrZIm6QtkrZEUiJNm6JJkhRpUARpkSRlkiQliiZJmSJNiqRIk7ZIkpQpkjRFW6JRk6JpkqZpUZRJkaJJijQlUrRI2rZNShZJS7ZIk5QxSTJJ"
            "TBJJk6JJkqRk0ZIpmaJJSyQhUrZEkqZJShZJSrZo0iRNiTJJVCRpmxJJ0iaJmCQt0SRJkyQlkbZomiZJSRZJUrZkkqQtkTRJUyJJkyIlkqSImSJJkaRNUiQl"
            "krRE06RJSiZJSrZIkqQtiSJJTBRJk5RFyiSFkBQpkSJNkyQhibZEm6RJCaZISjZp0yRNiSJJkxJpmxQliiZpkCQp0SJNU6QkkrRomyRNSSZpU0ZJk6QtSTRJ"
            "lCJJkxRFyiZpmSRJkZIpkyRFUbZE2qRtUhZtSjZpm6RNibJIi5RI25RFyiRlkBQtkSJJkyRBSrRImrRNSRZJS7Zo0xQtSTJJlCJtkyRFyjZlkaIpkhRliaJI"
            "k6RIkjRtipRokrZMk6ItkjZpU6JJkjJNWyRpkiRFmhRFiiRFkqYokTJJihRoiqZIkrJNyiRJWrJNmiJJmyZtkSRF2RZlkqQokqRIkSJpiZZokqZIkqItkSZF"
            "WrJJmjIpWyZpkiRlkRZpkSIpkiRJkjJJiiRIUrZMkrIt0iZJU6RNkyRJmyRpkSRFmiZpkqQkkiYpmjJpSiRISihJkyQt0iRJmiJNmyRJWxZtiSRFkhZliqQo"
            "kiRJkrJsiaRoUjZNk7ItkTZFmzJNkyRJm5ZpUqRkmhRFyqJIkiYpmjJtkiRsUjhpU6It0jRJkiJNm6RJUxRpUaREkhRliqREk6QokjJtiqRoiqZMk6ItkjRJ"
            "m7JNkjRJk6ZpSiRF0jRFirIsirYskaRNkiZpW7ZMiyIyiaRkSzIpkyJNWqJIkYRFmiRFSyQpirYokaQpUpZIU6RIy7AtyaRkUzRNmxJNmiRtmZZJ0bZkkqQM"
            "kbZMkRRJkhZJWqZIiyAukaRkEjJJUqJIU6RomRZp0SRJkiINijQpkqRJUqZIW7RMizAO0aRECzQtkyRJkiJpkQZFkjRpk6QIijYpmqRJUqZIEiZJzKIt0RRF"
            "UiJNmxJJkqRskRZJ0qRIiqQMkkRNkiRNSiZpGzRNizIukaREUzJNU6JIkyRpkRZl2iRFiyIpijYpmqJNUqZsGrZokzIu0aRESjQtmxJJkiJpkQZJ0iRFi6Qo"
            "irQskqJNUiZpU6ZMy6ItkaREUzJNkyJJkjRpkZRFkRJJkjJFkiRJ0iZpiiRJkiZNS6QtkiRpU5JpkrJJkqZompJFkRJJS7RBUiZJ0iZpipRIiqZsi7RNkSRp"
            "U6JtkqJJkSZtmaRJ0JRokzQlkbRo0pZoiRRJUZZIk6QtmSRlUqJpUjJJkqZomqJFkBRJkrIlkiRJ0yZpiiRJUqZMS7Qt0iRJU5JtkqRJyiZpWRRFkSRpkzQh"
            "kiZF0xRpSaRISiZpkzYpkSRJUpJpkqRJiaZsUSRJ0ZJIkjQlkjRp06RogSRpUiZNS7QpkSRFU6JtUiRFyiZpWiRFkRJJk7JFkiZJ0iSJSqRMUiZpU7QpkqRI"
            "U5JtkqRFiqRoWRRJkRJJkyRBkiRJ0iRpiiRJiiZtiyQpkSJJU6JtkrRFySZpUqJF2iRGibIoUqQs2bRJUpZoUrZMiqIRkjRJU6RNkrRNUrRk2RIp2qJFSqQE"
            "SqYsmTQpUpZoUrZoyrIxiTJJW7RNkrItkjaJ2RIp2rRBkqQIkbRMmCRJUoZoWrhoyiIykTRFWiRNUrItU6RomhJJ2qRFkaIIkiQt2bRJUpZIUrZIirIN0jRJ"
            "UyRRk7RNkiRlmRQl2rRlkqQEiSQpmSRJEpZIUjhp06QtkTIpmyRNk6QtkiZpkSIp2qRFkiQIkjRNmTRNSpZoGsZMizIOkUQlmyJRU7RJkyZpmRRF2qRFkqIo"
            "UqYombJNUpZsErhokqItkkQpUyRNk6QpkiRlmZIo2qRFkqQkSqQsmTJJUpZoUrZsyqINkTIpW7RRk7RJijZlkRIl";
        static_assert(sizeof(encoded) - 1 == 12928, "scene-2 reference encoding length");
        constexpr char alphabet[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        std::array<uint8_t, 9696> output {};
        size_t written = 0;
        for (size_t at = 0; at < sizeof(encoded) - 1; at += 4) {
            uint32_t group = 0;
            for (size_t digit = 0; digit < 4; ++digit) {
                const char *found = std::strchr(alphabet, encoded[at + digit]);
                if (!found) std::abort();
                group = (group << 6) | static_cast<uint32_t>(found - alphabet);
            }
            output[written++] = static_cast<uint8_t>(group >> 16);
            output[written++] = static_cast<uint8_t>(group >> 8);
            output[written++] = static_cast<uint8_t>(group);
        }
        if (written != output.size()) std::abort();
        return output;
    }();
    return decoded;
}

std::array<uint8_t, 4> Scene2ExpectedPixel(uint64_t x, uint64_t y)
{
    const auto &reference = Scene2ReferenceBytes();
    const uint64_t row = y & 31;
    std::array<uint8_t, 4> expected {
        reference[x * 3], reference[x * 3 + 1], reference[x * 3 + 2], 255
    };
    if (!row) return expected;
    for (size_t channel = 0; channel < 3; ++channel) {
        const size_t bit = (((static_cast<size_t>(row) - 1) * kWidth + x) * 3 + channel) * 3;
        unsigned delta = 0;
        for (size_t bitInDelta = 0; bitInDelta < 3; ++bitInDelta) {
            const size_t sourceBit = bit + bitInDelta;
            delta |= ((reference[768 + sourceBit / 8] >> (sourceBit % 8)) & 1) << bitInDelta;
        }
        expected[channel] = static_cast<uint8_t>(static_cast<int>(expected[channel]) +
            static_cast<int>(delta) - 2);
    }
    return expected;
}

// Lossless native CoreText-bitmap CARenderer readback, stored as 122 runs
// differing from the exact root/bitmap backdrop. Each run is y, x, length
// followed by literal BGR triplets; alpha is opaque everywhere. These bytes
// are expectations only and are never uploaded or used to construct a scene.
const std::vector<uint8_t> &Scene3ReferencePixels()
{
    static const std::vector<uint8_t> decoded = [] {
        static const char encoded[] =
            "JSQDo5OTj3x7TC0sJTkDxLq64t3dqZqaJUQDqZqa0cnIsqSkJhIDcVhYinZ1SisqJiMERCQj8O3t////qZqaJjkD3NbW////vLCw"
            "JkQDy8LB////1tDPJxEGYEZF8vDw////9PLyr6GhTjAvJyMEcVhY////////bFJSJzIcsaSj39ra39ra39ra39ra39ra39ra+fj4"
            "////9PLy39ra39ra39ra39ra39ra39ra39ra39ra9vX1////+Pf339ra39ra39ra39ra39ra39rasaSjKBEHYUZGvbGx/Pz8////"
            "////5uLiZkxMKCAMd2Bgno6Nno6N1c7O////+Pf3no6Nno6Nno6Nno6Nno6NSisqKDIcyL6+////////////////////////////"
            "////////////////////////////////////////////////////////////////////////////yL6+KRMZWj49wbe2////////"
            "1M3NdV5ddV5ddV5ddV5ddV5ddV5ddV5dZUtKsKOi////////////////////////////////////////UjQzKTIchXFwoZGQoZGQ"
            "oZGQoZGQoZGQoZGQ7erq////3dfXoZGQoZGQoZGQoZGQoZGQoZGQoZGQoZGQ5ODg////6ufnoZGQoZGQoZGQoZGQoZGQoZGQhXFw"
            "KhUXl4WFz8fHdF1c////////////////////////////xbu7sKOi////+/r64tzc4tzc4tzc4tzc4tzc6OTk////////UjQzKjkD"
            "3NbW////vLCwKkQDy8LB////1tDPKxcPbFNT////////////////////////////xbu7sKOi////4t3dRSYlmYeHbFJSKygEa1JR"
            "////////UjQzKzMaVzo5k4CAk4CAk4CAk4CAk4CAtqqpvrOzr6Ghk4CAk4CAk4CAk4CAk4CAk4CAk4CAk4CAsqWlvrOztaink4CA"
            "k4CAk4CAk4CAk4CAaVBPLBcQRSYlTjAvTjAvp5eX////8u/vTjAvTjAvSywssKOi////4t3drJ6e////+vn5fWdmLCgEblZV////"
            "////TzEwLDMaclpZ////////////////////////////////////////////////////////////////////////////////////"
            "////////////no6NLRIDrZ+fsaSjaU9OLRoDoZGR////8e/vLSAMsKOi////4t3dSiwr0cnI////9fT0XkNCdF1c////////Rycm"
            "LTMaclpZ////////39ra2dLS2dLS2dLS2dLS2dLS2dLS2dLS2dLS2dLS2dLS2dLS2dLS2dLS2dLS2dLS2dLS2dLS2dLS2dLS/v39"
            "////no6NLhEGemNi////////////0srKXkJBLhoDoZGR////8e/vLiADsKOi////4t3dLiQHTC0s5+Pi////vrOzgGtq////+/r6"
            "LjMWclpZ////////Y0lIRCUkWz8+Wz8+Wz8+Wz8+Wz8+Wz8+Wz8+Wz8+Wz8+Wz8+Wz8+Wz8+Wz8+Wz8+Wz8+Wz8+SywsLkoD9/b1"
            "////no6NLxEHWz8/saSj+Pf3////////+Pb2k4CALxoDoZGR////8e/vLyADsKOi////4t3dLyUGdl9esaSjSSopkn9/////6eXl"
            "LzMWclpZ////////Y0lITzEw////////////////////////////////////////////////////////////////h3JyL0oD9/b1"
            "////no6NMBMFUjU0s6am////////wbe2MBoDoZGR////8e/vMCADsKOi////4t3dMCQHiXV0pZaVcFhXSisqtKen////z8fHMDMW"
            "ZkxLzcTEzcTEWz8+TzEw////////////////////////////////////////////////////////////////h3JyMEoDlIKBmIaG"
            "bFNTMRUDhG9u6eXlVTg3MRoDoZGR////8e/vMSADsKOi////4t3dMSQHblZV/////////fz8////////nIuLMTcSRSYlbFJSbFJS"
            "bFJSbFJSbFJSbFJSbFJSbFJSbFJSbFJSbFJSbFJSbFJSbFJSbFJSbFJSUjQzMhYBSCkoMhoDoZGR////8e/vMiADsKOi////4t3d"
            "MiQHRCUk3NbV/v7+////////vbKySisqMjMbuq6uzsXFzsXFzsXFzsXFzsXFzsXFzsXFzsXFzsXFzsXFzsXFzsXFzsXFzsXFzsXF"
            "zsXFzsXFzsXFzsXFzsXFzsXFzsXFzsXFzsXFzsXFXUFAMxoDoZGR////8e/vMyADsKOi////4t3dMyYDTS4ta1JRUjU0MzMb5eHh"
            "////////////////////////////////////////////////////////////////////////////////////////////////////"
            "ZkxMNBoDoZGR////8e/vNCANsKOi////////////////////////////////////////////sqWlNDMbm4uKqZuaqZuaqZuaqZua"
            "qZuaqZuaqZuaqpybzcTE/Pz8////////+/r6tainqZua2dLS////+/r6qpybqZuaqZuaqZuasaSjqZuaqZuaVjk5NRYCloSEcVhY"
            "NRoDoZGR////8e/vNSANsKOi////////////////////////////////////////////rJ6eNTgJRCUkcFhXrJ6d5+Pi////////"
            "////////v7S0NUMEdV5d////////a1JRNUkDblZV7+zsmYeHNhUETzEw+Pf3////loSDNhoDoZGR////8e/vNh4PRCUkdl9ecVhY"
            "g25tg25tg25tg25tg25tg25tg25tg25tg25t4t3d////ppeWNjMPZUtKgm1tm4uKtKenzMPD8O3t////////////+vn5wLa1xr28"
            "////////nIuLNkMERCQj5+Pi////t6qqNkgFhXBv+vn5////+Pf3aVBPNxUEk4GA////////bFJSNxoHoZGR////9fPzoZGR6eXl"
            "////VTg3NyoD4tzc////oJCPNzMQm4uK////////////////////////1s/OkH18VDc2h3Jy2dLS/////////v7+bFNTN0QIno2N"
            "/////fz8r6Kh/v7+////4NvbY0hHOBUM39nZ////6ufnRCQjUDIxvrOz/////////////////v39UjU0OCoD8/Hx////loSEODMY"
            "RiYl3NbW+vn51c7OrJ6dgm1tWDw7VTk4opKS7uvr////////8u/v9/b1////2tTURCQjVTg39fPz////////////t6urSiwrORQZ"
            "bVRT////////39nZyL+/+/v7////////////////3tjYpZaVloSDloSDloSDloSDloSDloSDloSDloSDj3x7SCko////////hG9u"
            "OTQQUDIxRygnRCQjWz8+fGVlvbGx+/v7////////8e/vnIuLTS4tsKOi////////cFhXOUUEkX5+////////tainOhQZuKys////"
            "////9fPz/////////v7+y8PCfmhn5ODg////////////////////////////////////////8e/vWT08////////clpZOjISUjU0"
            "mYeHuKys2NHR9/b1////////////////8O3tm4qJTC0sWz8/wLW0////////////r6GhOkUFRCQj1MzM////+/v7fWZmOxMIYEZF"
            "+/v7////vrOznYyM8O7uqZqaXUFAOx0Qv7S01s/O1s/O1s/O1s/O1s/O1s/O1s/O1s/O1s/O1s/Oy8LBa1JR////////YEVEOzIS"
            "RSYl2dLS/////////////v393tjYs6amiHNzSywsWz8+q52c+vn5////////////////0crJO0YFYEZF9fT0////+/r6eGFgPBMG"
            "zcTE////+Pb2WDw7SiwrSCkoPCkEgm1t/////fz8SCkoPDMFZEpJy8PCoZGRd19fTS8uPDkLRycmgWtry8PC/v39////////29XV"
            "gm1txby7////5eHhPEcGblVU9fT0/////Pz8p5iYSisqPRIEgWtr////////oZGQPSkDpZaV////5N/fPTUKRCUkaE5NmIaGyL+/"
            "9fT0////////////0crJeGFgPUEDxbu7////4NvbPUgGb1dW9vX1////////5ODgdFxbPhEFSyws6ubm////6eXlSisqPiQCRygn"
            "UDIxPikDzsbG////w7m5PjEMTzEwr6KhycDA4t3d+/r6/////////////////v7+x729blVUPkED7uvr////yL+/PkkGa1JR5N/f"
            "////////////i3d2PxEEo5OT////////g25tPyQIRSYl7uvr39ravLCwrqCg/Pz8////kn9/PzISsqSk////////////9/b1z8fH"
            "pJWUemNiUDIxTjAvcFhXXkNCTS4tTS8ul4WF////////rqCgP0oFSisqqZqa/fz8zsbGSCkoQBEDVjk5x7290srKQCUHsqWl////"
            "////////////2dLSSisqQDIFSSopsqSkk4GAaU9ORiYlQDsJSisq9/b1/////////v7+////////9/b1XkJBQEwCaU9OTS4tQRMB"
            "TzEwQSUGYkdGrZ+fxby7vrOzjnt6UTMyQTwHwbe2////////////////39raaVBPQjwGTC0sX0RDbFNTd19fZ01MRCQj";
        static_assert(sizeof(encoded) - 1 == 4792, "scene-3 CoreText reference encoding length");
        constexpr char alphabet[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        std::vector<uint8_t> bytes;
        bytes.reserve(3594);
        for (size_t at = 0; at < sizeof(encoded) - 1; at += 4) {
            uint32_t group = 0;
            for (size_t digit = 0; digit < 4; ++digit) {
                const char *found = std::strchr(alphabet, encoded[at + digit]);
                if (!found) std::abort();
                group = (group << 6) | static_cast<uint32_t>(found - alphabet);
            }
            bytes.push_back(static_cast<uint8_t>(group >> 16));
            bytes.push_back(static_cast<uint8_t>(group >> 8));
            bytes.push_back(static_cast<uint8_t>(group));
        }
        if (bytes.size() != 3594) std::abort();
        std::vector<uint8_t> frame(static_cast<size_t>(kWidth * kHeight * 4), 255);
        for (uint64_t y = 0; y < kHeight; ++y) {
            for (uint64_t x = 0; x < kWidth; ++x) {
                const bool bitmap = x >= 16 && x < 240 && y >= 16 && y < 80;
                const size_t at = static_cast<size_t>((y * kWidth + x) * 4);
                frame[at] = bitmap ? 67 : 66;
                frame[at + 1] = 35;
                frame[at + 2] = 34;
            }
        }
        size_t at = 0;
        size_t runCount = 0;
        while (at < bytes.size()) {
            if (at + 3 > bytes.size()) std::abort();
            const uint64_t y = bytes[at], x = bytes[at + 1], count = bytes[at + 2];
            at += 3;
            if (x + count > kWidth || y >= kHeight || at + count * 3 > bytes.size()) std::abort();
            for (uint64_t column = 0; column < count; ++column) {
                const size_t output = static_cast<size_t>((y * kWidth + x + column) * 4);
                frame[output] = bytes[at++];
                frame[output + 1] = bytes[at++];
                frame[output + 2] = bytes[at++];
            }
            ++runCount;
        }
        if (runCount != 122) std::abort();
        return frame;
    }();
    return decoded;
}

std::string JsonEscape(const std::string &text)
{
    std::ostringstream out;
    for (unsigned char c : text) {
        switch (c) {
        case '"': out << "\\\""; break;
        case '\\': out << "\\\\"; break;
        case '\n': out << "\\n"; break;
        case '\r': out << "\\r"; break;
        case '\t': out << "\\t"; break;
        default:
            if (c < 0x20) {
                char escaped[7];
                std::snprintf(escaped, sizeof(escaped), "\\u%04x", c);
                out << escaped;
            } else {
                out << static_cast<char>(c);
            }
        }
    }
    return out.str();
}

struct ProbeReport {
    bool success = false;
    int scene = 0;
    std::string stage = "start";
    std::string error;
    std::string device;
    uint64_t devicesBefore = 0;
    uint64_t nonZeroPixels = 0;
    uint64_t nonZeroBytes = 0;
    uint64_t pixelMismatchCount = 0;
    uint64_t readbackFnv1a64 = 0;
    uint64_t commandBufferStatus = 0;
    bool rendererCreated = false;
    bool frameEnded = false;
    std::vector<uint8_t> pixels;
};

int Fail(ProbeReport &report, std::string stage, std::string error)
{
    report.success = false;
    report.stage = std::move(stage);
    report.error = std::move(error);
    Log("ERROR", report.stage + ": " + report.error);
    return 1;
}

int RunProbe(ProbeReport &report, int scene)
{
    report.scene = scene;
    if (!EnsureFacades() || !EnsureEntryPoints())
        return Fail(report, "runtime", Renderer().runtimeError.empty() ? "guest Objective-C runtime unavailable" : Renderer().runtimeError);
    report.stage = "device-registration";
    Log("INFO", "stage: device-registration");
    std::string error;
    if (!RegisterDefaultDevice(error)) return Fail(report, report.stage, error);
    report.devicesBefore = Renderer().devicesBeforeRegistration;
    char deviceName[512] {};
    if (hm_metal_objc_device_name(Handle(Renderer().defaultDevice), deviceName, sizeof(deviceName)) == 0)
        report.device = deviceName;

    ObjectCleanup cleanup;
    Log("INFO", "stage: layer-tree");
    void *root = scene == 3 ? MakeScene3(error) : scene == 2 ? MakeScene2(error) :
        scene == 1 ? MakeScene1(error) : MakeScene0(error);
    if (!root) return Fail(report, "layer-tree", error);
    cleanup.own(root);

    report.stage = "texture-descriptor";
    Log("INFO", "stage: texture-descriptor");
    void *descriptorClass = GetClass("MTLTextureDescriptor");
    void *implementation = descriptorClass ?
        Lookup(descriptorClass, "texture2DDescriptorWithPixelFormat:width:height:mipmapped:") : nullptr;
    if (!implementation) return Fail(report, report.stage, "MTLTextureDescriptor factory unavailable");
    using Texture2D = void *(*)(void *, void *, uint64_t, uint64_t, uint64_t, bool);
    void *descriptor = reinterpret_cast<Texture2D>(implementation)(descriptorClass,
        Selector("texture2DDescriptorWithPixelFormat:width:height:mipmapped:"),
        kBGRA8Unorm, kWidth, kHeight, false);
    if (!descriptor || !SetUint(descriptor, "setUsage:", kTextureUsageShaderRead | kTextureUsageRenderTarget))
        return Fail(report, report.stage, "could not configure the BGRA8 render-target descriptor");

    report.stage = "metal-texture";
    Log("INFO", "stage: metal-texture");
    uint64_t textureHandle = hm_metal_objc_device_new_bgra8_texture(Handle(Renderer().defaultDevice),
        kWidth, kHeight, kTextureUsageShaderRead | kTextureUsageRenderTarget);
    void *texture = textureHandle ? MakeFacade(FacadeKind::Texture, textureHandle, descriptor) : nullptr;
    if (!texture) {
        error = t_facadeError.empty() ? "newTextureWithDescriptor returned nil" : t_facadeError;
        return Fail(report, report.stage, error);
    }
    cleanup.own(texture);
    report.stage = "command-queue";
    Log("INFO", "stage: command-queue");
    void *queue = CallObject(Renderer().defaultDevice, "newCommandQueue");
    if (!queue) {
        error = t_facadeError.empty() ? "newCommandQueue returned nil" : t_facadeError;
        return Fail(report, report.stage, error);
    }
    cleanup.own(queue);
    void *options = CallObjects(GetClass("NSDictionary"), "dictionaryWithObject:forKey:",
        queue, Renderer().entries.rendererQueueKey);
    if (!options) return Fail(report, "renderer-options", "NSDictionary renderer options creation failed");

    report.stage = "renderer";
    Log("INFO", "stage: renderer");
    std::ostringstream rendererDebug;
    rendererDebug << std::hex << reinterpret_cast<uint64_t>(Lookup(GetClass("CARenderer"), "rendererWithMTLTexture:options:"))
                  << " optionsCount=" << CallUint(options, "count")
                  << " queueKey=" << reinterpret_cast<const char *>(CallObject(Renderer().entries.rendererQueueKey, "UTF8String"));
    Log("INFO", rendererDebug.str());
    void *renderer = CallObjects(GetClass("CARenderer"), "rendererWithMTLTexture:options:", texture, options);
    if (!renderer) return Fail(report, report.stage, "CARenderer refused the real facade texture");
    report.rendererCreated = true;
    renderer = CallObject(renderer, "retain");
    cleanup.own(renderer);
    void *localContext = CallObject(GetClass("CAContext"), "localContext");
    if (localContext) CallVoidObjects(renderer, "setContext:", localContext);
    if (!CallVoidObjects(renderer, "setLayer:", root) ||
        !SetRect(renderer, "setBounds:", {{0, 0}, {kWidth, kHeight}}))
        return Fail(report, report.stage, "could not attach the scene to CARenderer");

    report.stage = "transaction-flush";
    Log("INFO", "stage: transaction-flush");
    if (!CallVoid(GetClass("CATransaction"), "flush"))
        return Fail(report, report.stage, "+[CATransaction flush] unavailable");
    report.stage = "begin-frame";
    Log("INFO", "stage: begin-frame");
    void *begin = Lookup(renderer, "beginFrameAtTime:timeStamp:");
    if (!begin) return Fail(report, report.stage, "CARenderer beginFrameAtTime unavailable");
    using BeginFrame = void (*)(void *, void *, double, void *);
    reinterpret_cast<BeginFrame>(begin)(renderer, Selector("beginFrameAtTime:timeStamp:"),
        Renderer().entries.currentMediaTime(), nullptr);
    const CGRect bounds = CallRect(renderer, "bounds");
    Log("INFO", "stage: render-frame");
    if (!SetRect(renderer, "addUpdateRect:", bounds) || !CallVoid(renderer, "render") ||
        !CallVoid(renderer, "endFrame"))
        return Fail(report, "render-frame", "CARenderer frame sequence failed");
    report.frameEnded = true;

    report.stage = "queue-fence";
    Log("INFO", "stage: queue-fence");
    void *fence = CallObject(queue, "commandBuffer");
    if (!fence) return Fail(report, report.stage, "queue commandBuffer returned nil");
    fence = CallObject(fence, "retain");
    cleanup.own(fence);
    if (!CallVoid(fence, "commit") || !CallVoid(fence, "waitUntilCompleted"))
        return Fail(report, report.stage, "queue fence commit/wait failed");
    report.commandBufferStatus = CallUint(fence, "status");
    if (report.commandBufferStatus != kCompleted) {
        char detail[1024] {};
        hm_metal_objc_command_buffer_error(Handle(fence), detail, sizeof(detail));
        return Fail(report, report.stage, *detail ? detail : "queue fence did not complete successfully");
    }
    // Match the reference: CoreAnimation can enqueue its own buffer behind the
    // client's fence. No pixel data is generated during this delay.
    usleep(200000);

    report.stage = "readback";
    Log("INFO", "stage: readback");
    report.pixels.assign(static_cast<size_t>(kWidth * kHeight * 4), 0);
    MTLRegion region {{0, 0, 0}, {kWidth, kHeight, 1}};
    t_facadeError.clear();
    void *getBytes = Lookup(texture, "getBytes:bytesPerRow:fromRegion:mipmapLevel:");
    if (!getBytes) return Fail(report, report.stage, "texture getBytes unavailable");
    using GetBytes = void (*)(void *, void *, void *, uint64_t, MTLRegion, uint64_t);
    reinterpret_cast<GetBytes>(getBytes)(texture, Selector("getBytes:bytesPerRow:fromRegion:mipmapLevel:"),
        report.pixels.data(), kWidth * 4, region, 0);
    if (!t_facadeError.empty()) return Fail(report, report.stage, t_facadeError);
    if (const char *dump = std::getenv("HM_CA_PROBE_DUMP_PATH")) {
        std::ofstream file(dump, std::ios::binary);
        file.write(reinterpret_cast<const char *>(report.pixels.data()), report.pixels.size());
    }
    report.readbackFnv1a64 = 0xcbf29ce484222325ULL;
    for (size_t i = 0; i < report.pixels.size(); ++i) {
        report.readbackFnv1a64 = (report.readbackFnv1a64 ^ report.pixels[i]) * 0x100000001b3ULL;
        if (report.pixels[i]) ++report.nonZeroBytes;
        if ((i % 4) == 3 && (report.pixels[i - 3] || report.pixels[i - 2] ||
                report.pixels[i - 1] || report.pixels[i]))
            ++report.nonZeroPixels;
    }
    if (!report.nonZeroPixels) return Fail(report, report.stage, "CARenderer readback contains no nonzero pixels");
    if (scene == 3) {
        // Exact Apple output is accepted directly. The documented backend
        // profile must still match every texel of its own full reference table.
        if (report.readbackFnv1a64 == kScene3BackendReferenceFnv1a64) {
            const auto &expected = Scene3ReferencePixels();
            for (uint64_t y = 0; y < kHeight; ++y) {
            for (uint64_t x = 0; x < kWidth; ++x) {
                const size_t at = static_cast<size_t>((y * kWidth + x) * 4);
                if (std::equal(expected.begin() + at, expected.begin() + at + 4,
                        report.pixels.begin() + at)) continue;
                ++report.pixelMismatchCount;
                if (report.pixelMismatchCount <= 12) {
                    std::ostringstream detail;
                    detail << "scene-3 CoreText pixel (" << x << ',' << y << ") got BGRA("
                           << unsigned(report.pixels[at]) << ',' << unsigned(report.pixels[at + 1])
                           << ',' << unsigned(report.pixels[at + 2]) << ','
                           << unsigned(report.pixels[at + 3]) << ") expected BGRA("
                           << unsigned(expected[at]) << ',' << unsigned(expected[at + 1]) << ','
                           << unsigned(expected[at + 2]) << ',' << unsigned(expected[at + 3]) << ')';
                    Log("ERROR", detail.str());
                }
            }
        }
        if (report.pixelMismatchCount) {
            return Fail(report, report.stage, "scene-3 CoreText full-frame strict mismatch count=" +
                std::to_string(report.pixelMismatchCount) + " of 65536 pixels");
        }
        }
        if (report.readbackFnv1a64 != kScene3AppleReferenceFnv1a64 &&
            report.readbackFnv1a64 != kScene3BackendReferenceFnv1a64) {
            return Fail(report, report.stage, "scene-3 FNV does not match the Apple reference or documented backend profile");
        }
        if (report.nonZeroPixels != kWidth * kHeight || report.nonZeroBytes != 262144) {
            return Fail(report, report.stage, "scene-3 pixel coverage differs from the CoreText reference");
        }
    } else if (scene == 2) {
        // Lossless native Apple reference, including the stable 32-row dither.
        // Every channel of every one of the 65,536 pixels must match exactly.
        for (uint64_t y = 0; y < kHeight; ++y) {
            for (uint64_t x = 0; x < kWidth; ++x) {
                const auto expected = Scene2ExpectedPixel(x, y);
                const size_t at = static_cast<size_t>((y * kWidth + x) * 4);
                if (std::equal(expected.begin(), expected.end(), report.pixels.begin() + at)) continue;
                ++report.pixelMismatchCount;
                if (report.pixelMismatchCount <= 12) {
                    std::ostringstream detail;
                    detail << "scene-2 pixel (" << x << ',' << y << ") got BGRA("
                           << unsigned(report.pixels[at]) << ',' << unsigned(report.pixels[at + 1])
                           << ',' << unsigned(report.pixels[at + 2]) << ','
                           << unsigned(report.pixels[at + 3]) << ") expected BGRA("
                           << unsigned(expected[0]) << ',' << unsigned(expected[1]) << ','
                           << unsigned(expected[2]) << ',' << unsigned(expected[3]) << ')';
                    Log("ERROR", detail.str());
                }
            }
        }
        if (report.pixelMismatchCount) {
            return Fail(report, report.stage, "scene-2 full-frame strict mismatch count=" +
                std::to_string(report.pixelMismatchCount) + " of 65536 pixels");
        }
        if (report.readbackFnv1a64 != kScene2ReferenceFnv1a64 ||
            report.nonZeroPixels != kWidth * kHeight || report.nonZeroBytes != 262008) {
            return Fail(report, report.stage, "scene-2 FNV or pixel coverage differs from the Apple reference");
        }
    } else if (scene == 1) {
        // Exact native Apple reference. No Maleoon or other device tolerance is
        // predeclared: any new difference must first be explained full-frame.
        for (uint64_t y = 0; y < kHeight; ++y) {
            for (uint64_t x = 0; x < kWidth; ++x) {
                std::array<uint8_t, 4> expected {66, 35, 34, 255};
                const bool inside = x >= 48 && x < 144 && y >= 48 && y < 144;
                if (inside) {
                    const bool right = x >= 96, bottom = y >= 96;
                    if (!right && !bottom) expected = {255, 0, 0, 255};      // blue
                    if (right && !bottom) expected = {0, 255, 255, 255};    // yellow
                    if (!right && bottom) expected = {0, 0, 255, 255};      // red
                    if (right && bottom) expected = {0, 255, 0, 255};       // green
                }
                const size_t at = static_cast<size_t>((y * kWidth + x) * 4);
                if (std::equal(expected.begin(), expected.end(), report.pixels.begin() + at)) continue;
                ++report.pixelMismatchCount;
                if (report.pixelMismatchCount <= 12) {
                    std::ostringstream detail;
                    detail << "scene-1 pixel (" << x << ',' << y << ") got BGRA("
                           << unsigned(report.pixels[at]) << ',' << unsigned(report.pixels[at + 1])
                           << ',' << unsigned(report.pixels[at + 2]) << ','
                           << unsigned(report.pixels[at + 3]) << ") expected BGRA("
                           << unsigned(expected[0]) << ',' << unsigned(expected[1]) << ','
                           << unsigned(expected[2]) << ',' << unsigned(expected[3]) << ')';
                    Log("ERROR", detail.str());
                }
            }
        }
        if (report.pixelMismatchCount) {
            return Fail(report, report.stage, "scene-1 full-frame strict mismatch count=" +
                std::to_string(report.pixelMismatchCount) + " of 65536 pixels");
        }
        if (report.readbackFnv1a64 != kScene1ReferenceFnv1a64 ||
            report.nonZeroPixels != kWidth * kHeight || report.nonZeroBytes != 246016) {
            return Fail(report, report.stage, "scene-1 FNV or pixel coverage differs from the Apple reference");
        }
    } else {
        const bool maleoonRounding = report.device == "Maleoon 920C" &&
            report.readbackFnv1a64 == kScene0MaleoonRoundingFnv1a64;
        if (report.readbackFnv1a64 != kScene0ReferenceFnv1a64 && !maleoonRounding) {
            std::ostringstream mismatch;
            mismatch << std::hex << "scene-0 reference mismatch: expected FNV-1a "
                     << kScene0ReferenceFnv1a64 << ", got " << report.readbackFnv1a64;
            return Fail(report, report.stage, mismatch.str());
        }
        if (report.nonZeroPixels != kWidth * kHeight || report.nonZeroBytes != 248544) {
            return Fail(report, report.stage, "scene-0 pixel coverage differs from the Apple reference");
        }
    }
    {
        std::lock_guard<std::mutex> lock(Renderer().selectorMutex);
        if (!Renderer().seenSelectors.empty()) {
            std::ostringstream unsupported;
            unsupported << "scene-" << scene << " used " << Renderer().seenSelectors.size()
                        << " unimplemented Metal selectors";
            if (!Renderer().unimplementedSelectors.empty()) unsupported << ": " << Renderer().unimplementedSelectors.front();
            return Fail(report, report.stage, unsupported.str());
        }
    }
    if (!t_facadeError.empty()) return Fail(report, report.stage, t_facadeError);
    report.success = true;
    report.stage = "complete";
    report.error.clear();
    return 0;
}

std::string ReportJson(const ProbeReport &report)
{
    std::ostringstream json;
    json << "{\"success\":" << (report.success ? "true" : "false")
         << ",\"scene\":" << report.scene << ",\"stage\":\"" << JsonEscape(report.stage) << "\"";
    if (!report.error.empty()) json << ",\"error\":\"" << JsonEscape(report.error) << "\"";
    json << ",\"device\":\"" << JsonEscape(report.device) << "\""
         << ",\"devicesBeforeRegistration\":" << report.devicesBefore
         << ",\"rendererCreated\":" << (report.rendererCreated ? "true" : "false")
         << ",\"frameEnded\":" << (report.frameEnded ? "true" : "false")
         << ",\"commandBufferStatus\":" << report.commandBufferStatus
         << ",\"width\":" << kWidth << ",\"height\":" << kHeight
         << ",\"nonZeroPixels\":" << report.nonZeroPixels
         << ",\"nonZeroBytes\":" << report.nonZeroBytes
         << ",\"pixelMismatchCount\":" << report.pixelMismatchCount;
    if (!report.pixels.empty()) {
        std::ostringstream readbackHash;
        readbackHash << std::hex << report.readbackFnv1a64;
        std::ostringstream referenceHash;
        referenceHash << std::hex << (report.scene == 3 ? kScene3AppleReferenceFnv1a64 :
            report.scene == 2 ? kScene2ReferenceFnv1a64 :
            report.scene == 1 ? kScene1ReferenceFnv1a64 : kScene0ReferenceFnv1a64);
        json << ",\"readbackFnv1a64\":\"" << readbackHash.str()
             << "\",\"referenceFnv1a64\":\"" << referenceHash.str() << "\"";
        if (report.scene == 3 && report.readbackFnv1a64 == kScene3BackendReferenceFnv1a64) {
            json << ",\"backendReferenceFnv1a64\":\"f30c0f733e400003\""
                 << ",\"roundingProfile\":\"coretext-native-arithmetic\""
                 << ",\"nativeDifferencePixels\":633";
        }
        if (report.scene == 0 && report.device == "Maleoon 920C" &&
            report.readbackFnv1a64 == kScene0MaleoonRoundingFnv1a64) {
            json << ",\"roundingProfile\":\"maleoon-920c-red-channel-minus-one\"";
        }
        struct Sample { const char *name; size_t x, y; };
        const Sample scene0Samples[] = {
            {"root", 8, 8}, {"red", 30, 30}, {"greenOverRed", 80, 70},
            {"greenOverRoot", 150, 70}, {"blue", 130, 110}, {"rootAfterLayers", 240, 240},
        };
        const Sample scene1Samples[] = {
            {"root", 8, 8}, {"clipOutside", 47, 47}, {"blue", 48, 48},
            {"yellow", 96, 48}, {"red", 48, 96}, {"green", 96, 96},
            {"rootAfterContents", 144, 144},
        };
        const Sample scene2Samples[] = {
            {"left", 0, 0}, {"quarter", 64, 64}, {"centerLeft", 127, 128},
            {"centerRight", 128, 128}, {"right", 255, 255},
            {"topCenter", 128, 0}, {"bottomCenter", 128, 255},
        };
        const Sample scene3Samples[] = {
            {"root", 8, 8}, {"textLayerBackground", 16, 16}, {"hongInk", 18, 44},
            {"mengInk", 62, 43}, {"hongAntialias", 24, 52},
            {"mengAntialias", 64, 52}, {"afterText", 80, 64},
        };
        const Sample *samples = report.scene == 3 ? scene3Samples :
            report.scene == 2 ? scene2Samples : report.scene == 1 ? scene1Samples : scene0Samples;
        const size_t sampleCount = report.scene == 3 ? std::size(scene3Samples) :
            report.scene == 2 ? std::size(scene2Samples) :
            report.scene == 1 ? std::size(scene1Samples) : std::size(scene0Samples);
        json << ",\"pixelFormat\":\"BGRA8Unorm\",\"samples\":{";
        for (size_t i = 0; i < sampleCount; ++i) {
            const auto &sample = samples[i];
            const size_t offset = (sample.y * kWidth + sample.x) * 4;
            const uint8_t b = report.pixels[offset], g = report.pixels[offset + 1];
            const uint8_t r = report.pixels[offset + 2], a = report.pixels[offset + 3];
            char rgba[16];
            std::snprintf(rgba, sizeof(rgba), "#%02x%02x%02x%02x", r, g, b, a);
            if (i) json << ',';
            json << '\"' << sample.name << "\":{\"x\":" << sample.x << ",\"y\":" << sample.y
                 << ",\"bgra\":[" << unsigned(b) << ',' << unsigned(g) << ',' << unsigned(r) << ',' << unsigned(a)
                 << "],\"rgba\":\"" << rgba << "\"}";
        }
        json << '}';
    }
    {
        std::lock_guard<std::mutex> lock(Renderer().selectorMutex);
        json << ",\"unimplementedSelectorCount\":" << Renderer().seenSelectors.size()
             << ",\"unimplementedSelectors\":[";
        for (size_t i = 0; i < Renderer().unimplementedSelectors.size(); ++i) {
            if (i) json << ',';
            json << '\"' << JsonEscape(Renderer().unimplementedSelectors[i]) << '\"';
        }
        json << ']';
    }
    json << '}';
    return json.str();
}

int WriteResult(char *json, size_t len, const ProbeReport &report)
{
    if (!json || len < 2) return 1;
    std::string text = ReportJson(report);
    int result = report.success ? 0 : 1;
    if (text.size() >= len) {
        text = "{\"success\":false,\"stage\":\"output\",\"error\":\"JSON output buffer too small\"}";
        result = 1;
    }
    const size_t count = std::min(text.size(), len - 1);
    std::memcpy(json, text.data(), count);
    json[count] = 0;
    return result;
}

} // namespace

// Dirty-region render support: the caller may supply physical-pixel
// rects so CARenderer only re-renders those areas (addUpdateRect) and
// the readback only fetches those areas — the rest of the output buffer
// keeps the previous frame's bytes. NULL/zero count = full frame.
struct LayerRenderRegion { uint32_t x, y, w, h; };
static thread_local const LayerRenderRegion *t_layerRegions = nullptr;
static thread_local uint32_t t_layerRegionCount = 0;
// Deferred readback hands the presenter an owned backend texture handle.
// The worker never invokes guest Objective-C or releases a guest facade.
static thread_local void **t_deferredTextureOut = nullptr;
// The command buffer that carries the copy of the rendered frame. The
// presenter worker waits for it before it reads the pixels back.
static thread_local void **t_deferredCopyBuffer = nullptr;
// Direct GPU-to-host-buffer readback: when nonzero, CARenderer encodes a
// copy_from_texture_to_buffer into this pooled Shared/DefaultCache buffer right
// after endFrame on target.queue (zero Texture snapshot, zero second getBytes
// queue submission, zero CPU wait on the guest main thread).
static thread_local uint64_t t_deferredReadbackBuffer = 0;
static thread_local uint32_t t_deferredReadbackStride = 0;
using VkSwapchainPresentFn = bool (*)(uint64_t device, uint64_t queue,
    uint64_t texture, uint32_t width, uint32_t height);
static thread_local VkSwapchainPresentFn t_swapchainPresentFn = nullptr;

// Dedicated async Vulkan swapchain present worker: allows the guest main
// thread to render frame N+1 into the alternate ping-pong render target while
// the worker runs wait_until_scheduled + vkAcquireNextImageKHR + blit + present
// for frame N off the main thread.
struct AsyncVkPresenter {
    struct Job {
        VkSwapchainPresentFn fn = nullptr;
        uint64_t device = 0, queue = 0, texture = 0;
        uint32_t width = 0, height = 0, slot = 0;
    };
    std::mutex mu;
    std::condition_variable cvJob;
    std::condition_variable cvSlot;
    std::deque<Job> queue;
    bool slotBusy[2] = {false, false};
    bool started = false;
    bool lastOk = true;

    void ensureStartedLocked() {
        if (started) return;
        started = true;
        pthread_t th {};
        if (pthread_create(&th, nullptr, [](void *raw) -> void * {
                auto *self = static_cast<AsyncVkPresenter *>(raw);
                if (void *qLib = dlopen("libqos.so", RTLD_NOW | RTLD_LOCAL)) {
                    using SetQosFn = int (*)(int);
                    if (auto fn = reinterpret_cast<SetQosFn>(dlsym(qLib, "OH_QoS_SetThreadQoS"))) {
                        fn(5); // QOS_USER_INTERACTIVE
                    }
                }
                for (;;) {
                    Job job {};
                    {
                        std::unique_lock<std::mutex> lock(self->mu);
                        self->cvJob.wait(lock, [&] { return !self->queue.empty(); });
                        job = self->queue.front();
                        self->queue.pop_front();
                    }
                    const bool ok = job.fn(job.device, job.queue, job.texture, job.width, job.height);
                    {
                        std::lock_guard<std::mutex> lock(self->mu);
                        self->lastOk = ok;
                        self->slotBusy[job.slot & 1u] = false;
                    }
                    self->cvSlot.notify_all();
                }
                return nullptr;
            }, this) == 0) {
            pthread_detach(th);
        }
    }

    void waitSlot(uint32_t slot) {
        std::unique_lock<std::mutex> lock(mu);
        cvSlot.wait(lock, [&] { return !slotBusy[slot & 1u]; });
    }

    void drainAll() {
        std::unique_lock<std::mutex> lock(mu);
        cvSlot.wait(lock, [&] { return !slotBusy[0] && !slotBusy[1] && queue.empty(); });
    }

    bool submit(uint32_t slot, VkSwapchainPresentFn fn, uint64_t dev, uint64_t q,
        uint64_t tex, uint32_t w, uint32_t h) {
        std::lock_guard<std::mutex> lock(mu);
        ensureStartedLocked();
        slotBusy[slot & 1u] = true;
        queue.push_back({fn, dev, q, tex, w, h, slot & 1u});
        cvJob.notify_one();
        return lastOk;
    }
};
static AsyncVkPresenter g_asyncVkPresenter;

// The deferred present hands the rendered frame to the presenter worker
// without a GPU round trip on the guest main thread. The frame of the
// previous tick is copied at the start of the next one, after the fence of
// that frame completed, so the guest main thread never blocks on the GPU in
// the middle of a frame. Every frame used to wait for the fence here, which
// cost 6-15ms of the guest main thread and held the frame rate at about 30
// frames per second.
//
// The file switches the mode off for a comparison run; the mode is on by
// default.
static bool AsyncGpuPresentEnabled()
{
    static const bool enabled = [] {
        FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-async-gpu", "r");
        if (!file) return true;
        int value = 1;
        const bool parsed = std::fscanf(file, "%d", &value) == 1;
        std::fclose(file);
        return parsed ? value != 0 : true;
    }();
    return enabled;
}

extern "C" int hm_ca_renderer_render_layer(void *rootLayer, void *sceneContext, uint32_t width, uint32_t height,
    double logicalWidth, double logicalHeight, uint8_t *output, size_t outputSize, char *error, size_t errorSize)
{
    auto fail = [&](const std::string &message) {
        if (error && errorSize) {
            const size_t count = std::min(message.size(), errorSize - 1);
            std::memcpy(error, message.data(), count);
            error[count] = 0;
        }
        Log("ERROR", "real layer render: " + message);
        return 1;
    };
    const auto renderEntry = std::chrono::steady_clock::now();
    if (!rootLayer || !output || !width || !height || !std::isfinite(logicalWidth) ||
            !std::isfinite(logicalHeight) || logicalWidth <= 0 || logicalHeight <= 0 ||
            !std::isfinite(width / logicalWidth) || !std::isfinite(height / logicalHeight) ||
            outputSize < static_cast<size_t>(width) * height * 4)
        return fail("invalid layer render arguments");
    const uint32_t targetWidth = width;
    const uint32_t targetHeight = height;
    std::string setupError;
    if (!EnsureEntryPoints() || !EnsureFacades() || !RegisterDefaultDevice(setupError))
        return fail(setupError.empty() ? "could not initialize the real CARenderer facade" : setupError);
    (void)hm_ca_renderer_flush_metal_layers();
    auto &target = Renderer().layerTarget;
    if (target.poisoned.load(std::memory_order_acquire))
        return fail("layer target is poisoned by an earlier incomplete render");
    bool expected = false;
    if (!target.busy.compare_exchange_strong(expected, true, std::memory_order_acq_rel))
        return fail("layer target is already rendering");
    struct RenderGuard {
        LayerRenderTarget &target;
        ~RenderGuard() { target.busy.store(false, std::memory_order_release); }
    } renderGuard {target};
    // A guest signal may longjmp out of this function. Do not repeatedly
    // allocate replacement targets after an interrupted initialization/frame.
    target.poisoned.store(true, std::memory_order_release);
    struct AutoreleasePool {
        void *object;
        ~AutoreleasePool() { if (object) CallVoid(object, "drain"); }
    } pool {CallObject(CallObject(GetClass("NSAutoreleasePool"), "alloc"), "init")};
    if (!pool.object) return fail("could not create the layer autorelease pool");
    if (!target.queue) {
        if (void *qLib = dlopen("libqos.so", RTLD_NOW | RTLD_LOCAL)) {
            using SetQosFn = int (*)(int);
            if (auto setQos = reinterpret_cast<SetQosFn>(dlsym(qLib, "OH_QoS_SetThreadQoS"))) {
                setQos(5); // QOS_USER_INTERACTIVE before creating MTLCommandQueue worker
            }
        }
        target.queue = CallObject(Renderer().defaultDevice, "newCommandQueue");
        if (!target.queue || Kind(target.queue) != FacadeKind::Queue)
            return fail("could not create the real command queue");
    }
    bool targetNeedsFullFrame = target.frames.load(std::memory_order_relaxed) == 0;
    if (!target.texture || target.width != width || target.height != height) {
        targetNeedsFullFrame = true;
        void *descriptor = CallObjects(GetClass("MTLTextureDescriptor"),
            "texture2DDescriptorWithPixelFormat:width:height:mipmapped:",
            reinterpret_cast<void *>(kBGRA8Unorm), reinterpret_cast<void *>(targetWidth),
            reinterpret_cast<void *>(targetHeight), nullptr);
        if (!descriptor || !SetUint(descriptor, "setUsage:", 5))
            return fail("could not create the layer target texture descriptor");
        const uint64_t handle = hm_metal_objc_device_new_bgra8_texture(Handle(Renderer().defaultDevice),
            targetWidth, targetHeight, 5);
        void *texture = handle ? MakeFacade(FacadeKind::Texture, handle, descriptor) : nullptr;
        if (!texture || Kind(texture) != FacadeKind::Texture)
            return fail("could not create the real layer target texture");
        {
            std::lock_guard<std::mutex> lock(Renderer().handleMutex);
            Renderer().handles.at(texture).geometry = {
                width / logicalWidth, height / logicalHeight, width, height};
        }
        if (target.renderer && !CallVoidObjects(target.renderer, "setDestination:", texture)) {
            CallVoid(texture, "release");
            return fail("could not resize the CARenderer destination");
        }
        void *previous = target.texture;
        target.texture = texture;
        target.width = width; target.height = height;
        target.textureCreates.fetch_add(1, std::memory_order_relaxed);
        if (previous) CallVoid(previous, "release");
    }
    {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        Renderer().handles.at(target.texture).geometry = {
            width / logicalWidth, height / logicalHeight, width, height};
    }
    if (!target.renderer) {
        targetNeedsFullFrame = true;
        void *options = CallObjects(GetClass("NSDictionary"),
            "dictionaryWithObject:forKey:", target.queue, Renderer().entries.rendererQueueKey);
        void *created = options ? CallObjects(GetClass("CARenderer"),
            "rendererWithMTLTexture:options:", target.texture, options) : nullptr;
        if (!created) return fail("could not create CARenderer for the real layer");
        target.renderer = CallObject(created, "retain");
        if (!target.renderer) return fail("could not retain CARenderer");
        target.rendererCreates.fetch_add(1, std::memory_order_relaxed);
        Log("INFO", "real layer reusable renderer created");
    }
    void *renderer = target.renderer;
    void *context = sceneContext;
    if (!context && !target.context) context = CallObject(rootLayer, "context");
    if (!context && !target.context) context = CallObject(rootLayer, "_context");
    if (!context && !target.context) context = CallObject(GetClass("CAContext"), "localContext");
    const bool contextChanged = context && context != target.context;
    // Preserve the working one-shot setup order. A context change must bind
    // the model root afterwards, even when the root object's address is equal.
    if (contextChanged) {
        targetNeedsFullFrame = true;
        if (!CallVoidObjects(renderer, "setContext:", context))
            return fail("could not select the real layer context");
        target.context = context;
    }
    if (target.root != rootLayer || contextChanged) {
        targetNeedsFullFrame = true;
        if (!CallVoidObjects(renderer, "setLayer:", rootLayer))
            return fail("could not attach the real root layer to CARenderer");
        target.root = rootLayer; // CARenderer's strong layer property owns it.
    }
    if (target.logicalWidth != logicalWidth || target.logicalHeight != logicalHeight) {
        targetNeedsFullFrame = true;
        if (!SetRect(renderer, "setBounds:", {{0, 0}, {logicalWidth, logicalHeight}}))
            return fail("could not set the renderer bounds");
        target.logicalWidth = logicalWidth; target.logicalHeight = logicalHeight;
    }
    // The deferred present hands the frame to the presenter worker, which
    // reads the pixels back on its own thread. The image of the previous
    // frame is copied here, at the start of this frame, because the GPU had
    // the whole guest tick to finish it. The copy is only allowed after the
    // fence of that frame completed: a texture that is still the target of
    // an open render pass cannot be copied.
    uint64_t copyBuffer = 0;
    double copyWaitMs = 0, copyMs = 0;
    bool copyPhaseRan = false;
    if (t_deferredReadbackBuffer && target.pendingFence) {
        const uint64_t pending = target.pendingFence;
        target.pendingFence = 0;
        target.fencesReleased.fetch_add(1, std::memory_order_relaxed);
        {
            GraphicsWaitScope wait;
            (void)hm_metal_objc_command_buffer_wait(pending, 60000);
        }
        hm_metal_objc_command_buffer_release(pending);
        (void)DrainReadyCommandBuffers();
    }
    if (t_deferredTextureOut && AsyncGpuPresentEnabled() && target.pendingFence) {
        copyPhaseRan = true;
        const uint64_t pending = target.pendingFence;
        target.pendingFence = 0;
        target.fencesReleased.fetch_add(1, std::memory_order_relaxed);
        const auto copyWaitStart = std::chrono::steady_clock::now();
        {
            // No Apple calls while the guest gate is released for the GPU wait.
            GraphicsWaitScope wait;
            if (hm_metal_objc_command_buffer_wait(pending, 60000) != 0 ||
                hm_metal_objc_command_buffer_status(pending) != kCompleted)
                return fail("layer fence wait failed: " + BridgeError());
        }
        hm_metal_objc_command_buffer_release(pending);
        if (!DrainReadyCommandBuffers())
            return fail("could not deliver completed command-buffer notifications");
        const auto copyWaitDone = std::chrono::steady_clock::now();
        copyBuffer = hm_metal_objc_queue_command_buffer(Handle(target.queue));
        if (!copyBuffer) return fail("could not create the layer copy buffer");
        const uint64_t kept = hm_metal_objc_texture_copy_on_command_buffer(
            Handle(target.texture), copyBuffer);
        if (!kept || hm_metal_objc_command_buffer_commit(copyBuffer) != 0) {
            if (kept) hm_metal_objc_texture_release(kept);
            hm_metal_objc_command_buffer_release(copyBuffer);
            return fail("could not copy the layer texture for the presenter: " + BridgeError());
        }
        *t_deferredTextureOut = reinterpret_cast<void *>(static_cast<uintptr_t>(kept));
        if (t_deferredCopyBuffer) {
            *t_deferredCopyBuffer = reinterpret_cast<void *>(static_cast<uintptr_t>(copyBuffer));
        }
        copyWaitMs = std::chrono::duration<double, std::milli>(copyWaitDone - copyWaitStart).count();
        copyMs = std::chrono::duration<double, std::milli>(
            std::chrono::steady_clock::now() - copyWaitDone).count();
    }
    const auto setupDone = std::chrono::steady_clock::now();
    void *begin = Lookup(renderer, "beginFrameAtTime:timeStamp:");
    if (!begin) return fail("CARenderer beginFrameAtTime is unavailable");
    using BeginFrame = void (*)(void *, void *, double, void *);
    const double frameTime = Renderer().entries.currentMediaTime();
#ifdef HM_CA_PENDING_BITMAP_PROBE
    // Diagnostic for the audited 24A437 QuartzCore build only.
    // Skip the redundant full-tree walk when displayTree already checked the
    // layer tree this frame and found zero presentationModifiers.
    const bool skipModifierWalk = Renderer().walkCheckedPresentationModifiers &&
        !Renderer().hasPresentationModifiers;
    const auto ref = StripCode(reinterpret_cast<uintptr_t>(Renderer().entries.currentMediaTime));
    const auto at = [&](uintptr_t vm) { return ref + (vm - 0x1843fcde0ULL); };
    uint32_t markCall = 0, publishLoad = 0;
    if (!skipModifierWalk) {
        std::memcpy(&markCall, reinterpret_cast<const void *>(at(0x1844c8e64)), 4);
        std::memcpy(&publishLoad, reinterpret_cast<const void *>(at(0x18451d9f8)), 4);
    }
    if (!skipModifierWalk && markCall == 0x94f1c9e3 && publishLoad == 0xf9400d08) {
        const auto bitmap = CodePointer<const uint32_t *(*)(void *)>(at(0x18813b5f0));
        std::set<void *> groups;
        unsigned visited = 0;
        const auto visit = [&](auto &self, void *layer, unsigned depth) -> void {
            if (!layer || depth > 24 || ++visited > 512) return;
            auto *modifiers = CallObject(layer, "presentationModifiers");
            for (uint64_t i = 0, n = std::min<uint64_t>(CallUint(modifiers, "count"), 64); i < n; ++i) {
                auto *modifier = CallObjects(modifiers, "objectAtIndex:", reinterpret_cast<void *>(i));
                if (auto *group = CallObject(modifier, "group")) groups.insert(group);
            }
            auto *children = CallObject(layer, "sublayers");
            for (uint64_t i = 0, n = CallUint(children, "count"); i < n && visited <= 512; ++i)
                self(self, CallObjects(children, "objectAtIndex:", reinterpret_cast<void *>(i)), depth + 1);
        };
        visit(visit, rootLayer, 0);
        // A pending group that is no longer dirty still has to advance its
        // animation to the current media time; publishing only dirty groups
        // left the thumb at the previous state's position on some taps.
        // Default on: 17/20 correct thumb positions versus 0/10 when only
        // dirty groups publish. Set 0 in this file to restore the old mode.
        static const bool publishAll = [] {
            FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-publish-all", "r");
            if (!file) return true;
            int value = 1; const bool parsed = std::fscanf(file, "%d", &value) == 1;
            std::fclose(file); return parsed ? value == 1 : true;
        }();
        unsigned published = 0;
        for (auto *group : groups) {
            const auto count = CallUint(group, "count");
            if (!count || count > 256) continue;
            const auto *words = bitmap(group);
            if (!words) continue;
            bool dirty = false;
            for (uint64_t i = 0; i < count; i += 32) {
                const auto bits = std::min<uint64_t>(count - i, 32);
                dirty |= (words[i / 32] & ((uint64_t{1} << bits) - 1)) != 0;
            }
            if (!dirty && !publishAll) continue;
            const auto flush = reinterpret_cast<void (*)(void *, void *, double)>(Lookup(group, "flushWithTargetTime:"));
            if (flush) {
                flush(group, Selector("flushWithTargetTime:"), frameTime);
                ++published;
            }
        }
#if defined(HM_CA_HAS_HILOG)
        {
            static std::atomic<unsigned> lines {0};
            if (lines.fetch_add(1, std::memory_order_relaxed) < 60)
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPublish",
                    "frame=%{public}llu groups=%{public}zu published=%{public}u time=%{public}.4f",
                    (unsigned long long)target.frames.load(), groups.size(), published, frameTime);
        }
#endif
        if (!groups.empty()) Log("INFO", "CA bitmap audit frame=" + std::to_string(target.frames.load()) +
            " groups=" + std::to_string(groups.size()) + " published=" + std::to_string(published));
    }
#endif
    if (target.frames.load(std::memory_order_relaxed) < 16)
        Log("INFO", "reusable layer frame mediaTime=" + std::to_string(frameTime));
    reinterpret_cast<BeginFrame>(begin)(renderer, Selector("beginFrameAtTime:timeStamp:"), frameTime, nullptr);
    const auto beginFrameDone = std::chrono::steady_clock::now();
    const auto carenderStart = std::chrono::steady_clock::now();
    {
        const auto curFrames = target.frames.load(std::memory_order_relaxed);
        g_profileFrameActive.store(curFrames < 12 || (curFrames & 0xF) == 2, std::memory_order_relaxed);
    }
#if HM_CA_HAS_HILOG
    hm::graphics::RenderPerformancePhase performance("carender");
#endif
    const double pxScale = std::isfinite(width / logicalWidth) && logicalWidth > 0 ? width / logicalWidth : 1.0;
    if (t_layerRegions && t_layerRegionCount && !targetNeedsFullFrame) {
        bool rectsSet = true;
        for (uint32_t i = 0; i < t_layerRegionCount && rectsSet; ++i) {
            const auto &r = t_layerRegions[i];
            const CGRect logical {
                {r.x / pxScale, r.y / pxScale},
                {r.w / pxScale, r.h / pxScale}};
            rectsSet = SetRect(renderer, "addUpdateRect:", logical);
        }
        if (!rectsSet || !CallVoid(renderer, "render") || !CallVoid(renderer, "endFrame"))
            return fail("CARenderer frame sequence failed");
    } else if (!SetRect(renderer, "addUpdateRect:", {{0, 0}, {logicalWidth, logicalHeight}}) ||
        !CallVoid(renderer, "render") || !CallVoid(renderer, "endFrame")) {
        return fail("CARenderer frame sequence failed");
    }
    const auto carenderDone = std::chrono::steady_clock::now();
#if HM_CA_HAS_HILOG
    performance.finish();
#endif
    uint64_t fence = 0;
    struct FenceRelease {
        uint64_t *handle;
        LayerRenderTarget &target;
        ~FenceRelease() {
            if (!handle || !*handle) return;
            hm_metal_objc_command_buffer_release(*handle);
            *handle = 0;
            target.fencesReleased.fetch_add(1, std::memory_order_relaxed);
        }
    } fenceRelease {&fence, target};
    const auto fenceStart = std::chrono::steady_clock::now();
    const bool swapchainDirect = t_swapchainPresentFn != nullptr;
    const bool directBufferDeferred = !swapchainDirect && t_deferredReadbackBuffer != 0 && t_deferredCopyBuffer != nullptr;
    const bool asyncDeferred = !swapchainDirect && !directBufferDeferred && t_deferredTextureOut && AsyncGpuPresentEnabled();
    if (swapchainDirect) {
        const auto presentStart = std::chrono::steady_clock::now();
        bool presented = false;
        {
            GraphicsWaitScope wait;
            presented = t_swapchainPresentFn(Handle(Renderer().defaultDevice),
                Handle(target.queue), Handle(target.texture), targetWidth, targetHeight);
        }
        copyMs = std::chrono::duration<double, std::milli>(
            std::chrono::steady_clock::now() - presentStart).count();
        if (!presented) {
            // Swapchain present can fail transiently during orientation/surface
            // resize (VK_ERROR_OUT_OF_DATE_KHR); the CARenderer target itself is
            // still healthy, so do not permanently poison subsequent frames.
            target.poisoned.store(false, std::memory_order_release);
            return fail("vulkan swapchain present failed");
        }
    } else if (directBufferDeferred) {
        const auto blitStart = std::chrono::steady_clock::now();
        const uint64_t copyCmd = hm_metal_objc_queue_command_buffer(Handle(target.queue));
        if (!copyCmd) return fail("could not create the direct readback command buffer");
        const uint64_t imageBytes = static_cast<uint64_t>(t_deferredReadbackStride) * targetHeight;
        if (hm_metal_objc_texture_copy_to_buffer_on_command_buffer(
                Handle(target.texture), t_deferredReadbackBuffer, copyCmd,
                t_deferredReadbackStride, imageBytes) != 0 ||
            hm_metal_objc_command_buffer_commit(copyCmd) != 0) {
            hm_metal_objc_command_buffer_release(copyCmd);
            return fail("could not encode direct texture-to-buffer readback: " + BridgeError());
        }
        *t_deferredCopyBuffer = reinterpret_cast<void *>(static_cast<uintptr_t>(copyCmd));
        copyMs = std::chrono::duration<double, std::milli>(
            std::chrono::steady_clock::now() - blitStart).count();
    } else if (asyncDeferred) {
        // The frame is rendered, its fence is committed and the next frame
        // waits for it and copies the finished image. The guest main thread
        // does not block on the GPU in the middle of a frame.
        fence = hm_metal_objc_queue_command_buffer(Handle(target.queue));
        if (!fence) return fail("could not create the layer completion fence");
        target.fencesCreated.fetch_add(1, std::memory_order_relaxed);
        if (hm_metal_objc_command_buffer_commit(fence) != 0)
            return fail("layer fence commit failed: " + BridgeError());
        if (!copyPhaseRan) {
            // The first frame has no predecessor to copy, so it waits for
            // the GPU and hands the image over with a snapshot.
            {
                GraphicsWaitScope wait;
                if (hm_metal_objc_command_buffer_wait(fence, 60000) != 0 ||
                    hm_metal_objc_command_buffer_status(fence) != kCompleted)
                    return fail("layer fence wait failed: " + BridgeError());
            }
            if (!DrainReadyCommandBuffers())
                return fail("could not deliver completed command-buffer notifications");
            const uint64_t kept = hm_metal_objc_texture_snapshot(Handle(target.texture));
            if (!kept) return fail("could not retain the deferred texture: " + BridgeError());
            *t_deferredTextureOut = reinterpret_cast<void *>(static_cast<uintptr_t>(kept));
        }
        target.pendingFence = fence;
        fence = 0; // the next frame owns the fence now
    } else {
        fence = hm_metal_objc_queue_command_buffer(Handle(target.queue));
        if (!fence) return fail("could not create the layer completion fence");
        target.fencesCreated.fetch_add(1, std::memory_order_relaxed);
        // No Apple calls while the guest gate is released for the GPU wait.
        GraphicsWaitScope wait;
        if (hm_metal_objc_command_buffer_commit(fence) != 0 ||
            hm_metal_objc_command_buffer_wait(fence, 60000) != 0 ||
            hm_metal_objc_command_buffer_status(fence) != kCompleted)
            return fail("layer fence commit/wait failed: " + BridgeError());
    }
    MTLRegion region {{0, 0, 0}, {targetWidth, targetHeight, 1}};
    const auto drainStart = std::chrono::steady_clock::now();
    if (!DrainReadyCommandBuffers()) return fail("could not deliver completed command-buffer notifications");
    const auto drainDone = std::chrono::steady_clock::now();
    void *getBytes = (swapchainDirect || directBufferDeferred) ? nullptr : Lookup(target.texture, "getBytes:bytesPerRow:fromRegion:mipmapLevel:");
    if (!swapchainDirect && !directBufferDeferred && !getBytes) return fail("layer texture readback is unavailable");
    t_facadeError.clear();
    using GetBytes = void (*)(void *, void *, void *, uint64_t, MTLRegion, uint64_t);
    const auto fenceDone = std::chrono::steady_clock::now();
    // Readback stays ONE whole-frame call even when the update rects were
    // restricted: getBytes is dominated by fixed per-call cost (staging
    // buffer, copy submit, fence wait, map), not by bytes. Measured on the
    // counter fixture (11%-area dirty rect):
    //   full frame, 1 call     : 23.5ms
    //   region, narrow pitch   : 78.1ms
    //   region, full-width band: 55.3ms
    // Per-region reads are therefore a net loss; the win from dirty rects
    // is on the CARenderer side (carender 365ms -> 69.5ms, draws 6 -> 2).
    if (swapchainDirect || directBufferDeferred) {
        // Direct GPU->swapchain present or GPU->SharedBuffer blit already ran above.
    } else if (t_deferredTextureOut && !asyncDeferred) {
        const uint64_t kept = hm_metal_objc_texture_snapshot(Handle(target.texture));
        if (!kept) return fail("could not retain the deferred texture: " + BridgeError());
        *t_deferredTextureOut = reinterpret_cast<void *>(static_cast<uintptr_t>(kept));
    } else if (!t_deferredTextureOut) {
        reinterpret_cast<GetBytes>(getBytes)(target.texture, Selector("getBytes:bytesPerRow:fromRegion:mipmapLevel:"),
            output, static_cast<uint64_t>(targetWidth) * 4, region, 0);
    }
    const auto readbackDone = std::chrono::steady_clock::now();
    {
#if HM_CA_HAS_HILOG
        using Ms = std::chrono::duration<double, std::milli>;
        const auto frames = target.frames.load(std::memory_order_relaxed);
        static unsigned renderStageLogs = 0;
    if (HM_CA_HAS_HILOG && (renderStageLogs < 12 || (frames & 0xF) == 2)) {
            ++renderStageLogs;
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock", "render stages frame=%{public}llu setup=%{public}.1fms beginFrame=%{public}.1fms carender=%{public}.1fms fence=%{public}.1fms drain=%{public}.1fms getBytes=%{public}.1fms copyWait=%{public}.1fms copy=%{public}.1fms %{public}s",
                (unsigned long long)frames, Ms(setupDone - renderEntry).count(),
                Ms(beginFrameDone - setupDone).count(),
                Ms(carenderDone - carenderStart).count(),
                Ms(fenceDone - fenceStart).count(),
                Ms(drainDone - drainStart).count(), Ms(readbackDone - fenceDone).count(),
                copyWaitMs, copyMs,
                (g_facadeProfile.sample() + " " + BridgePhaseSample()).c_str());
        }
#else
        const auto frames = target.frames.load(std::memory_order_relaxed);
        const auto stageValues = std::tie(renderEntry, setupDone, beginFrameDone, carenderStart,
            carenderDone, fenceStart, drainStart, drainDone, fenceDone, readbackDone);
        (void)stageValues;
        (void)frames;
#endif
    }
    if (!t_facadeError.empty()) return fail(t_facadeError);
    if (target.frames.load(std::memory_order_relaxed) < 16) {
        std::vector<void *> textures;
        {
            std::lock_guard<std::mutex> lock(Renderer().handleMutex);
            for (const auto &item : Renderer().handles)
                if (item.second.kind == FacadeKind::Texture) textures.push_back(item.first);
        }
        // Root still owns the guest execution gate. No Apple method is called
        // while holding the facade-map mutex or during a GPU wait.
        std::sort(textures.begin(), textures.end(), std::less<void *>{});
        for (size_t i = 0; i < std::min<size_t>(textures.size(), 4); ++i) {
            void *texture = textures[i];
            std::ostringstream audit;
            audit << "live texture audit frame=" << target.frames.load() << " object=" << texture
                  << " width=" << TextureWidth(texture, nullptr) << " height=" << TextureHeight(texture, nullptr)
                  << " retainCount=" << CallUint(texture, "retainCount") << " live=" << textures.size();
            Log("INFO", audit.str());
        }
    }
    const auto completedFrame = target.frames.fetch_add(1, std::memory_order_relaxed) + 1;
#if HM_CA_HAS_HILOG
    if ((completedFrame & 31) == 1) {
        uint64_t c[12] {};
        if (hm_metal_objc_device_image_counts(Handle(Renderer().defaultDevice), c, 12)) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosGpuAudit",
                "frame=%{public}llu imagesMade=%{public}llu imagesDestroyed=%{public}llu imageDropped=%{public}llu textureDropped=%{public}llu recycled=%{public}llu parked=%{public}llu evicted=%{public}llu memAllocated=%{public}llu memFreed=%{public}llu kept=%{public}llu pooled=%{public}llu placeholder=%{public}llu",
                (unsigned long long)completedFrame, (unsigned long long)c[0], (unsigned long long)c[1],
                (unsigned long long)c[2], (unsigned long long)c[3], (unsigned long long)c[4],
                (unsigned long long)c[5], (unsigned long long)c[6], (unsigned long long)c[7],
                (unsigned long long)c[8], (unsigned long long)c[9], (unsigned long long)c[10],
                (unsigned long long)c[11]);
            if (completedFrame == 129) {
                char sites[4096] {};
                if (hm_metal_objc_device_image_sites(Handle(Renderer().defaultDevice), sites, sizeof(sites)))
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosGpuAudit", "sites %{public}s", sites);
            }
        }
    }
#else
    (void)completedFrame;
#endif
    target.poisoned.store(false, std::memory_order_release);
    if (error && errorSize) error[0] = 0;
    return 0;
}

/// Renders the layer tree (optionally restricted to physical-pixel dirty
/// regions when `regionCount > 0`) and presents target.texture directly to a
/// Vulkan swapchain via `presentFn` (zero CPU readback, zero memcpy).
extern "C" int hm_ca_renderer_render_layer_to_swapchain_regions(void *rootLayer, void *sceneContext,
    uint32_t width, uint32_t height, double logicalWidth, double logicalHeight,
    VkSwapchainPresentFn presentFn, uint32_t regionCount, const uint32_t *regions,
    char *error, size_t errorSize)
{
    if (!presentFn) return 1;
    uint8_t dummy = 0;
    t_swapchainPresentFn = presentFn;
    t_layerRegions = reinterpret_cast<const LayerRenderRegion *>(regions);
    t_layerRegionCount = regions ? regionCount : 0;
    const int result = hm_ca_renderer_render_layer(rootLayer, sceneContext, width, height,
        logicalWidth, logicalHeight, &dummy, static_cast<size_t>(width) * height * 4, error, errorSize);
    t_layerRegions = nullptr;
    t_layerRegionCount = 0;
    t_swapchainPresentFn = nullptr;
    return result;
}

extern "C" int hm_ca_renderer_render_layer_to_swapchain(void *rootLayer, void *sceneContext,
    uint32_t width, uint32_t height, double logicalWidth, double logicalHeight,
    VkSwapchainPresentFn presentFn, char *error, size_t errorSize)
{
    return hm_ca_renderer_render_layer_to_swapchain_regions(rootLayer, sceneContext, width, height,
        logicalWidth, logicalHeight, presentFn, 0, nullptr, error, errorSize);
}

/// Presents the already-rendered target.texture (e.g. from initial frame 0)
/// directly to a Vulkan swapchain without CPU RequestBuffer touching the window.
extern "C" bool hm_ca_renderer_present_current_target_to_swapchain(
    uint32_t width, uint32_t height, VkSwapchainPresentFn presentFn)
{
    if (!presentFn || !Renderer().defaultDevice) return false;
    auto &target = hm::probe::CurrentSession().renderer->layerTarget;
    if (!target.queue || !target.texture || target.width != width || target.height != height) {
        return false;
    }
    GraphicsWaitScope wait;
    return presentFn(Handle(Renderer().defaultDevice), Handle(target.queue),
        Handle(target.texture), width, height);
}

/// Allocates a host-visible, CPU-cached Shared MTLBuffer on the renderer's
/// default device for direct GPU-to-CPU frame readback. Returns 0 on failure.
extern "C" uint64_t hm_ca_renderer_create_readback_buffer(size_t byteSize)
{
    if (!byteSize) return 0;
    std::string setupError;
    if (!EnsureEntryPoints() || !EnsureFacades() || !RegisterDefaultDevice(setupError))
        return 0;
    // options = 0 => StorageMode::Shared | CpuCacheMode::DefaultCache (HOST_CACHED).
    return hm_metal_objc_device_new_buffer(Handle(Renderer().defaultDevice), nullptr, byteSize, 0);
}

/// Renders the layer tree and encodes a direct copy_from_texture_to_buffer into
/// `dstBuffer` (stride `dstStride`) on `target.queue` immediately after endFrame.
/// Returns the committed copy command buffer via `*outCopyBuffer`.
extern "C" int hm_ca_renderer_render_layer_to_buffer(void *rootLayer, void *sceneContext,
    uint32_t width, uint32_t height, double logicalWidth, double logicalHeight,
    uint64_t dstBuffer, uint32_t dstStride, char *error, size_t errorSize, void **outCopyBuffer)
{
    if (!dstBuffer || !dstStride || !outCopyBuffer) return 1;
    *outCopyBuffer = nullptr;
    uint8_t dummy = 0;
    t_deferredReadbackBuffer = dstBuffer;
    t_deferredReadbackStride = dstStride;
    t_deferredCopyBuffer = outCopyBuffer;
    const int result = hm_ca_renderer_render_layer(rootLayer, sceneContext, width, height,
        logicalWidth, logicalHeight, &dummy, static_cast<size_t>(width) * height * 4, error, errorSize);
    t_deferredReadbackBuffer = 0;
    t_deferredReadbackStride = 0;
    t_deferredCopyBuffer = nullptr;
    if (result != 0 && *outCopyBuffer) {
        hm_metal_objc_command_buffer_release(reinterpret_cast<uint64_t>(*outCopyBuffer));
        *outCopyBuffer = nullptr;
    }
    return result;
}

/// Render the layer tree and return an owned backend texture handle instead
/// of copying pixels out. Read it back and release it through the functions
/// below. The opaque value is not a guest Objective-C object.
extern "C" int hm_ca_renderer_render_layer_deferred(void *rootLayer, void *sceneContext,
    uint32_t width, uint32_t height, double logicalWidth, double logicalHeight,
    char *error, size_t errorSize, void **outTexture, void **outCopyBuffer)
{
    if (!outTexture) return 1;
    *outTexture = nullptr;
    if (outCopyBuffer) *outCopyBuffer = nullptr;
    uint8_t dummy = 0;
    t_deferredTextureOut = outTexture;
    t_deferredCopyBuffer = outCopyBuffer;
    const int result = hm_ca_renderer_render_layer(rootLayer, sceneContext, width, height,
        logicalWidth, logicalHeight, &dummy, static_cast<size_t>(width) * height * 4, error, errorSize);
    t_deferredTextureOut = nullptr;
    t_deferredCopyBuffer = nullptr;
    if (result != 0 && *outTexture) {
        hm_metal_objc_texture_release(static_cast<uint64_t>(reinterpret_cast<uintptr_t>(*outTexture)));
        *outTexture = nullptr;
    }
    return result;
}

/// Releases a retain taken by hm_ca_renderer_render_layer_deferred.
extern "C" void hm_ca_renderer_release_texture(void *texture)
{
    if (texture) hm_metal_objc_texture_release(static_cast<uint64_t>(reinterpret_cast<uintptr_t>(texture)));
}

/// Copies a texture produced by hm_ca_renderer_render_layer_deferred into
/// BGRA rows. Runs on any thread using only the host backend handle.
extern "C" int hm_ca_renderer_readback_texture_strided(void *texture, uint8_t *output,
    size_t outputSize, uint32_t width, uint32_t height, uint32_t rowStride)
{
    // An aligned row stride keeps the backend's per-row copy on whole words.
    if (!texture || !output || !width || !height || rowStride < width * 4) return 1;
    if (outputSize < static_cast<size_t>(rowStride) * (height - 1) + static_cast<size_t>(width) * 4)
        return 1;
    const HmMetalRegion region {0, 0, 0, width, height, 1};
    return hm_metal_objc_texture_get_bytes(
        static_cast<uint64_t>(reinterpret_cast<uintptr_t>(texture)), output, outputSize,
        rowStride, 0, &region, 0, 0);
}

extern "C" int hm_ca_renderer_readback_texture(void *texture, uint8_t *output,
    size_t outputSize, uint32_t width, uint32_t height)
{
    if (!texture || !output || !width || !height ||
            outputSize < static_cast<size_t>(width) * height * 4) return 1;
    const HmMetalRegion region {0, 0, 0, width, height, 1};
    return hm_metal_objc_texture_get_bytes(
        static_cast<uint64_t>(reinterpret_cast<uintptr_t>(texture)), output, outputSize,
        static_cast<uint64_t>(width) * 4, 0, &region, 0, 0);
}

extern "C" int hm_ca_renderer_render_layer_region(void *rootLayer, void *sceneContext, uint32_t width, uint32_t height,
    double logicalWidth, double logicalHeight, uint8_t *output, size_t outputSize, char *error, size_t errorSize,
    uint32_t regionCount, const uint32_t *regions)
{
    t_layerRegions = reinterpret_cast<const LayerRenderRegion *>(regions);
    t_layerRegionCount = regions ? regionCount : 0;
    const int result = hm_ca_renderer_render_layer(rootLayer, sceneContext, width, height,
        logicalWidth, logicalHeight, output, outputSize, error, errorSize);
    t_layerRegions = nullptr;
    t_layerRegionCount = 0;
    return result;
}

static int RunProbeEntry(char *json, size_t len, int scene)
{
    if (!json || len < 2) return 1;
    ProbeReport report;
    try {
        RunProbe(report, scene);
    } catch (const std::exception &exception) {
        Fail(report, "host-exception", exception.what());
    } catch (...) {
        const std::type_info *type = abi::__cxa_current_exception_type();
        Fail(report, "host-exception", type ? type->name() : "unknown C++ exception");
    }
    return WriteResult(json, len, report);
}

extern "C" int hm_ca_renderer_probe(char *json, size_t len)
{
    return RunProbeEntry(json, len, 0);
}

extern "C" int hm_ca_renderer_probe_scene1(char *json, size_t len)
{
    return RunProbeEntry(json, len, 1);
}

extern "C" int hm_ca_renderer_probe_scene2(char *json, size_t len)
{
    return RunProbeEntry(json, len, 2);
}

extern "C" int hm_ca_renderer_probe_scene3(char *json, size_t len)
{
    return RunProbeEntry(json, len, 3);
}

extern "C" bool hm_ca_renderer_supports_native_liquid_glass()
{
    static std::atomic<int> cached {-1};
    const int v = cached.load(std::memory_order_acquire);
    if (v >= 0) return v != 0;
    uint64_t devHandle = 0;
    {
        std::lock_guard<std::mutex> lock(Renderer().handleMutex);
        if (Renderer().defaultDevice) {
            if (auto it = Renderer().handles.find(Renderer().defaultDevice); it != Renderer().handles.end()) {
                devHandle = it->second.handle;
            }
        }
    }
    if (!devHandle) return false;
    const bool supported = hm_metal_objc_device_supports_framebuffer_fetch(devHandle);
    cached.store(supported ? 1 : 0, std::memory_order_release);
#if HM_CA_HAS_HILOG
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCARenderer",
        "Native Apple Liquid Glass (FramebufferFetch) supported=%{public}d", int(supported));
#endif
    return supported;
}

extern "C" bool hm_ca_renderer_register_default_metal_device()
{
    std::string setupError;
    if (!EnsureEntryPoints() || !EnsureFacades() || !RegisterDefaultDevice(setupError)) {
        if (!setupError.empty()) {
            Log("WARN", "register_default_metal_device: " + setupError);
        }
        return false;
    }
    if (Renderer().defaultDevice && Renderer().entries.addDevice && !Renderer().defaultDeviceAdded) {
        Renderer().defaultDeviceAdded = true;
        hm::probe::SyncCurrentGuestX18();
        if (Renderer().entries.copyAllDevices) {
            // Ensure Metal.framework initializes its internal `_deviceArray`
            // before MTLAddDevice() (avoids `_deviceArray != NULL` assert).
            void *existing = Renderer().entries.copyAllDevices();
            (void)existing;
            hm::probe::SyncCurrentGuestX18();
        }
        Renderer().entries.addDevice(Renderer().defaultDevice);
        hm::probe::SyncCurrentGuestX18();
        Log("INFO", "Registered Harmonios Vulkan MTLDevice via MTLAddDevice");
    }
    return Renderer().defaultDevice != nullptr;
}

#if defined(HM_CA_APPLE_SPECIALIZATION_PROBE)
extern "C" int hm_metal_objc_probe_blit_128(uint64_t, uint8_t *);
extern "C" int hm_metal_objc_probe_bind_target_copy(uint64_t, uint64_t);
extern "C" int hm_ca_probe_bind_target_copy(void *encoder, void *texture)
{
    if (Kind(encoder) != FacadeKind::RenderEncoder || Kind(texture) != FacadeKind::Texture) return 1;
    int result = hm_metal_objc_probe_bind_target_copy(Handle(encoder), Handle(texture));
    if (result) Log("ERROR", "probe target copy: " + BridgeError());
    return result;
}
extern "C" int hm_ca_probe_blit_128(void *texture, uint8_t *output)
{
    if (Kind(texture) != FacadeKind::Texture) return 1;
    const int result = hm_metal_objc_probe_blit_128(Handle(texture), output);
    if (result) Log("ERROR", "probe blit: " + BridgeError());
    return result;
}

// Host diagnostic only: compare a function provider without changing the GPU
// backend. No provider hook or raw-function importer enters Harmony builds.
extern "C" void hm_ca_probe_set_function_provider(void *(*provider)(void *))
{
    g_probeFunctionProvider = provider;
}

extern "C" void *hm_ca_probe_import_function(const uint8_t *bytes, size_t length, const char *name)
{
    const uint64_t functionHandle = hm_metal_objc_probe_function_with_air(
        Handle(Renderer().defaultDevice), bytes, length);
    if (!functionHandle) {
        Log("ERROR", std::string("probe AIR function ") + name + ": " + BridgeError());
        return nullptr;
    }
    return MakeFacade(FacadeKind::Function, functionHandle);
}
#endif

extern "C" uint8_t hm_ca_glass_alloc_or_update(uint8_t existingId, const HmGlassDescriptor *desc)
{
    if (!desc) return 0;
    std::lock_guard<std::mutex> glock(gGlassMutex);
    uint8_t id = existingId;
    bool changed = false;
    if (id == 0 || id > 254) {
        id = gGlassNextId++;
        if (gGlassNextId == 0 || gGlassNextId > 254) gGlassNextId = 1;
        changed = true;
    } else {
        const auto &prev = gGlassTable[id];
        auto diff = [](float a, float b, float eps) { return std::fabs(a - b) > eps; };
        changed = prev.kind != desc->kind || prev.dark_mode != desc->dark_mode ||
                  prev.flags != desc->flags ||
                  diff(prev.x, desc->x, 0.5f) || diff(prev.y, desc->y, 0.5f) ||
                  diff(prev.width, desc->width, 0.5f) || diff(prev.height, desc->height, 0.5f) ||
                  diff(prev.corner_radius, desc->corner_radius, 0.5f) ||
                  diff(prev.tint_r, desc->tint_r, 0.004f) || diff(prev.tint_g, desc->tint_g, 0.004f) ||
                  diff(prev.tint_b, desc->tint_b, 0.004f) || diff(prev.tint_a, desc->tint_a, 0.004f);
    }
    gGlassTable[id] = *desc;
    gGlassAnyRegistered.store(true, std::memory_order_relaxed);
    if (changed) gGlassDirtyThisWalk.store(true, std::memory_order_relaxed);
    return id;
}

extern "C" bool hm_ca_glass_has_any(void)
{
    return gGlassAnyRegistered.load(std::memory_order_relaxed);
}

extern "C" void hm_ca_glass_set_occluder_top_y(float topY)
{
    gGlassOccluderTopY.store(topY, std::memory_order_relaxed);
}

extern "C" bool hm_ca_glass_take_dirty()
{
    return gGlassDirtyThisWalk.exchange(false, std::memory_order_relaxed);
}

extern "C" void hm_ca_glass_get_target_size(uint32_t *outW, uint32_t *outH)
{
    if (outW) *outW = gGlassTargetWidth.load(std::memory_order_relaxed);
    if (outH) *outH = gGlassTargetHeight.load(std::memory_order_relaxed);
}
