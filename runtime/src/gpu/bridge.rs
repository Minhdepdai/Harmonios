//! Lock-minimal Rust GPU bridge state:
//! - Authoritative `TextureMeta` (`iosurface_id`, `glass_id`, dimensions) keyed by
//!   Rust `Texture` handle, automatically inherited by `newTextureView*`.
//! - Per-PID O(1) pending command-buffer queue (replaces C++'s O(N) full handle-table scan).
//! - Per-encoder `RenderEncoderState` map keyed by Rust encoder handle for lossless
//!   mid-pass blur/glass flush & rounded-corner stencil state replay.

use crate::gpu::encoder_state::{RenderEncoderState, MAX_BINDING_SLOTS};
use crate::gpu::glass_registry;
use crate::iosurface::hm_iosurface_mark_gpu_written;
use crate::metal_objc::{
    hm_metal_objc_command_buffer_commit, hm_metal_objc_command_buffer_release,
    hm_metal_objc_command_buffer_render_encoder_ex, hm_metal_objc_command_buffer_status,
    hm_metal_objc_encoder_end, hm_metal_objc_glass_render_batch,
    hm_metal_objc_queue_command_buffer, HmMetalRenderPassInfoEx,
};
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock, RwLock};

#[derive(Clone, Copy, Debug, Default)]
pub struct TextureMeta {
    pub iosurface_id: u32,
    pub glass_id: u8,
    pub width: u32,
    pub height: u32,
    pub pixel_format: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct PendingCommandBuffer {
    pub cb_handle: u64,
    pub objc_ptr: usize,
    pub pid: u32,
}

struct ActiveEncoder {
    pid: u32,
    device_handle: u64,
    queue_handle: u64,
    cmd_handle: u64,
    target_texture: u64,
    pass_info: HmMetalRenderPassInfoEx,
    state: RenderEncoderState,
}

struct BridgeState {
    /// CommandBuffer handle -> list of IOSurface IDs written by passes/blits/computes in this CB.
    cb_written_iosurfaces: HashMap<u64, Vec<u32>>,
    /// Per-PID O(1) FIFO queue of committed command buffers awaiting completion callbacks.
    pending_cbs: HashMap<u32, VecDeque<PendingCommandBuffer>>,
    /// Active render encoders tracked for inline blur/glass & state replay (keyed by objc_ptr).
    encoders: HashMap<usize, ActiveEncoder>,
}

impl BridgeState {
    fn new() -> Self {
        Self {
            cb_written_iosurfaces: HashMap::with_capacity(64),
            pending_cbs: HashMap::with_capacity(32),
            encoders: HashMap::with_capacity(16),
        }
    }
}

static STATE: OnceLock<Mutex<BridgeState>> = OnceLock::new();
static TEXTURES: OnceLock<RwLock<HashMap<u64, TextureMeta>>> = OnceLock::new();

fn state() -> &'static Mutex<BridgeState> {
    STATE.get_or_init(|| Mutex::new(BridgeState::new()))
}

fn textures() -> &'static RwLock<HashMap<u64, TextureMeta>> {
    TEXTURES.get_or_init(|| RwLock::new(HashMap::with_capacity(512)))
}

#[inline]
pub(crate) fn lookup_texture_iosurface_id(tex_handle: u64) -> u32 {
    if tex_handle == 0 {
        return 0;
    }
    textures()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(&tex_handle)
        .map(|m| m.iosurface_id)
        .unwrap_or(0)
}

// ============================================================================
// Texture Metadata (Authoritative IOSurface ID & Glass Sentinel ID)
// ============================================================================

#[no_mangle]
pub extern "C" fn hm_gpu_texture_register(
    tex_handle: u64,
    iosurface_id: u32,
    width: u32,
    height: u32,
    pixel_format: u64,
) {
    if tex_handle == 0 {
        return;
    }
    let mut map = textures().write().unwrap_or_else(|e| e.into_inner());
    map.insert(
        tex_handle,
        TextureMeta {
            iosurface_id,
            glass_id: 0,
            width,
            height,
            pixel_format,
        },
    );
}

#[no_mangle]
pub extern "C" fn hm_gpu_texture_inherit_view(parent_handle: u64, view_handle: u64) {
    if parent_handle == 0 || view_handle == 0 {
        return;
    }
    let mut map = textures().write().unwrap_or_else(|e| e.into_inner());
    if let Some(&meta) = map.get(&parent_handle) {
        map.insert(view_handle, meta);
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_texture_set_glass_id(tex_handle: u64, glass_id: u8) {
    if tex_handle == 0 {
        return;
    }
    let mut map = textures().write().unwrap_or_else(|e| e.into_inner());
    map.entry(tex_handle).or_default().glass_id = glass_id;
}

#[no_mangle]
pub extern "C" fn hm_gpu_texture_get_iosurface_id(tex_handle: u64) -> u32 {
    lookup_texture_iosurface_id(tex_handle)
}

#[no_mangle]
pub extern "C" fn hm_gpu_texture_get_glass_id(tex_handle: u64) -> u8 {
    if tex_handle == 0 {
        return 0;
    }
    textures()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(&tex_handle)
        .map(|m| m.glass_id)
        .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn hm_gpu_texture_unregister(tex_handle: u64) {
    if tex_handle == 0 {
        return;
    }
    textures()
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&tex_handle);
}

// ============================================================================
// CommandBuffer Written IOSurface Tracking + O(1) Per-PID Pending CB Queue
// ============================================================================

#[no_mangle]
pub extern "C" fn hm_gpu_cb_note_texture_write(cb_handle: u64, tex_handle: u64) {
    if cb_handle == 0 || tex_handle == 0 {
        return;
    }
    let sid = lookup_texture_iosurface_id(tex_handle);
    if sid != 0 {
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
        let list = st.cb_written_iosurfaces.entry(cb_handle).or_default();
        if !list.contains(&sid) {
            list.push(sid);
        }
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_cb_flush_iosurface_writes(cb_handle: u64) {
    if cb_handle == 0 {
        return;
    }
    let sids = state()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .cb_written_iosurfaces
        .remove(&cb_handle);
    if let Some(list) = sids {
        for sid in list {
            hm_iosurface_mark_gpu_written(sid);
        }
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_cb_enqueue_pending(pid: u32, cb_handle: u64, objc_ptr: usize) {
    if cb_handle == 0 || objc_ptr == 0 {
        return;
    }
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    st.pending_cbs
        .entry(pid)
        .or_default()
        .push_back(PendingCommandBuffer {
            cb_handle,
            objc_ptr,
            pid,
        });
}

/// Pop up to `max_out` completed command buffers for `pid` in O(k) where k = pending CBs
/// (never scans textures/buffers/pipelines!). Returns number of entries written to `out_objc_ptrs`.
///
/// # Safety
/// `out_objc_ptrs` must point to at least `max_out` writable `usize` slots.
#[no_mangle]
pub unsafe extern "C" fn hm_gpu_cb_drain_completed(
    pid: u32,
    out_objc_ptrs: *mut usize,
    max_out: usize,
) -> usize {
    if out_objc_ptrs.is_null() || max_out == 0 {
        return 0;
    }
    // Snapshot candidates for this PID under the lock, check status outside the lock.
    let candidates: Vec<PendingCommandBuffer> = {
        let st = state().lock().unwrap_or_else(|e| e.into_inner());
        match st.pending_cbs.get(&pid) {
            Some(q) => q.iter().copied().collect(),
            None => return 0,
        }
    };
    if candidates.is_empty() {
        return 0;
    }
    let mut completed = Vec::new();
    for item in candidates {
        let status = unsafe { hm_metal_objc_command_buffer_status(item.cb_handle) };
        if status >= 4 {
            // MTLCommandBufferStatusCompleted (4) or Error (5)
            completed.push(item);
            if completed.len() >= max_out {
                break;
            }
        }
    }
    if completed.is_empty() {
        return 0;
    }
    {
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(q) = st.pending_cbs.get_mut(&pid) {
            q.retain(|e| !completed.iter().any(|c| c.objc_ptr == e.objc_ptr));
        }
    }
    for (i, item) in completed.iter().enumerate() {
        unsafe { *out_objc_ptrs.add(i) = item.objc_ptr };
    }
    completed.len()
}

#[no_mangle]
pub extern "C" fn hm_gpu_pid_cleanup(pid: u32) {
    glass_registry::clear_pid(pid);
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    st.pending_cbs.remove(&pid);
    st.encoders.retain(|_, enc| enc.pid != pid);
}

// ============================================================================
// Render Encoder State Tracking & Lossless Mid-Pass Glass Flush
// ============================================================================

#[no_mangle]
pub unsafe extern "C" fn hm_gpu_encoder_begin(
    objc_ptr: usize,
    pid: u32,
    device_handle: u64,
    queue_handle: u64,
    cmd_handle: u64,
    target_texture: u64,
    pass_info: *const HmMetalRenderPassInfoEx,
) {
    if objc_ptr == 0 || pass_info.is_null() {
        return;
    }
    crate::gpu::record_render_pass();
    if !glass_registry::has_any() {
        return;
    }
    let mut info = unsafe { *pass_info };
    // Reopened continuation passes MUST use MTLLoadActionLoad (1) so prior draws & glass survive.
    for color in &mut info.colors {
        if color.base.texture != 0 {
            color.base.load_action = 1;
        }
    }
    if info.depth.texture != 0 {
        info.depth.load_action = 1;
    }
    if info.stencil.texture != 0 {
        info.stencil.load_action = 1;
    }
    let target_meta = textures()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(&target_texture)
        .copied();
    if let Some(meta) = target_meta {
        if meta.width >= 300 && meta.height >= 300 {
            glass_registry::set_screen_target_size(meta.width, meta.height);
            glass_registry::next_frame_epoch();
        }
    }
    if !glass_registry::has_any() {
        return;
    }
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    st.encoders.insert(
        objc_ptr,
        ActiveEncoder {
            pid,
            device_handle,
            queue_handle,
            cmd_handle,
            target_texture,
            pass_info: info,
            state: RenderEncoderState::default(),
        },
    );
}

#[no_mangle]
pub extern "C" fn hm_gpu_encoder_set_pipeline(objc_ptr: usize, pipeline: u64) {
    if !glass_registry::has_any() {
        return;
    }
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = st.encoders.get_mut(&objc_ptr) {
        enc.state.pipeline = pipeline;
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_encoder_set_viewport(
    objc_ptr: usize,
    ox: f64,
    oy: f64,
    w: f64,
    h: f64,
    zn: f64,
    zf: f64,
) {
    if !glass_registry::has_any() {
        return;
    }
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = st.encoders.get_mut(&objc_ptr) {
        enc.state.viewport = Some([ox, oy, w, h, zn, zf]);
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_encoder_set_scissor(objc_ptr: usize, x: u64, y: u64, w: u64, h: u64) {
    if !glass_registry::has_any() {
        return;
    }
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = st.encoders.get_mut(&objc_ptr) {
        enc.state.scissor = Some([x, y, w, h]);
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_encoder_set_buffer(
    objc_ptr: usize,
    stage: u32,
    index: usize,
    handle: u64,
    offset: u64,
) {
    if index >= MAX_BINDING_SLOTS || !glass_registry::has_any() {
        return;
    }
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = st.encoders.get_mut(&objc_ptr) {
        if stage == 0 {
            enc.state.v_buf[index].set_buffer(handle, offset);
        } else {
            enc.state.f_buf[index].set_buffer(handle, offset);
        }
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_encoder_set_buffer_offset(
    objc_ptr: usize,
    stage: u32,
    index: usize,
    offset: u64,
) {
    if index >= MAX_BINDING_SLOTS || !glass_registry::has_any() {
        return;
    }
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = st.encoders.get_mut(&objc_ptr) {
        if stage == 0 {
            enc.state.v_buf[index].set_offset(offset);
        } else {
            enc.state.f_buf[index].set_offset(offset);
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn hm_gpu_encoder_set_bytes(
    objc_ptr: usize,
    stage: u32,
    index: usize,
    bytes: *const u8,
    len: usize,
) {
    if bytes.is_null() || index >= MAX_BINDING_SLOTS || !glass_registry::has_any() {
        return;
    }
    let slice = unsafe { std::slice::from_raw_parts(bytes, len) };
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = st.encoders.get_mut(&objc_ptr) {
        if stage == 0 {
            enc.state.v_buf[index].set_bytes(slice);
        } else {
            enc.state.f_buf[index].set_bytes(slice);
        }
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_encoder_set_texture(
    objc_ptr: usize,
    stage: u32,
    index: usize,
    tex_handle: u64,
) {
    if index >= MAX_BINDING_SLOTS || !glass_registry::has_any() {
        return;
    }
    let glass_id = if stage != 0 && tex_handle != 0 {
        textures()
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&tex_handle)
            .map(|m| m.glass_id)
            .unwrap_or(0)
    } else {
        0
    };
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = st.encoders.get_mut(&objc_ptr) {
        if stage == 0 {
            enc.state.v_tex[index] = Some(tex_handle);
        } else {
            enc.state.set_fragment_texture(index, tex_handle, glass_id);
        }
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_encoder_set_sampler(
    objc_ptr: usize,
    stage: u32,
    index: usize,
    sampler: u64,
) {
    if index >= MAX_BINDING_SLOTS || !glass_registry::has_any() {
        return;
    }
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = st.encoders.get_mut(&objc_ptr) {
        if stage == 0 {
            enc.state.v_samp[index] = Some(sampler);
        } else {
            enc.state.f_samp[index] = Some(sampler);
        }
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_encoder_set_depth_stencil(objc_ptr: usize, ds: u64) {
    if !glass_registry::has_any() {
        return;
    }
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = st.encoders.get_mut(&objc_ptr) {
        enc.state.depth_stencil = Some(ds);
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_encoder_set_stencil_ref(objc_ptr: usize, front: u32, back: u32) {
    if !glass_registry::has_any() {
        return;
    }
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = st.encoders.get_mut(&objc_ptr) {
        enc.state.stencil_ref = Some((front, back));
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_encoder_set_cull_mode(objc_ptr: usize, mode: u64) {
    if !glass_registry::has_any() {
        return;
    }
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = st.encoders.get_mut(&objc_ptr) {
        enc.state.cull_mode = Some(mode);
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_encoder_set_front_face(objc_ptr: usize, winding: u64) {
    if !glass_registry::has_any() {
        return;
    }
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = st.encoders.get_mut(&objc_ptr) {
        enc.state.front_face = Some(winding);
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_encoder_set_triangle_fill(objc_ptr: usize, mode: u64) {
    if !glass_registry::has_any() {
        return;
    }
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = st.encoders.get_mut(&objc_ptr) {
        enc.state.triangle_fill = Some(mode);
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_encoder_set_depth_clip(objc_ptr: usize, mode: u64) {
    if !glass_registry::has_any() {
        return;
    }
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = st.encoders.get_mut(&objc_ptr) {
        enc.state.depth_clip = Some(mode);
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_encoder_set_blend_color(
    objc_ptr: usize,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
) {
    if !glass_registry::has_any() {
        return;
    }
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = st.encoders.get_mut(&objc_ptr) {
        enc.state.blend_color = Some([r, g, b, a]);
    }
}

/// Result of `hm_gpu_encoder_before_draw` / `hm_gpu_encoder_before_end`:
/// - `swapped == true`: caller MUST replace its command-buffer handle with `new_cmd_handle`
///   and its encoder handle with `new_enc_handle`.
/// - `skip_draw == true`: draw was a glass sentinel (queued for GPU Dual-Kawase blur), skip Metal draw.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HmGpuDrawAction {
    pub skip_draw: bool,
    pub swapped: bool,
    pub new_cmd_handle: u64,
    pub new_enc_handle: u64,
}

unsafe fn flush_glass_batch_internal(
    objc_ptr: usize,
    old_enc_handle: u64,
    reopen_encoder: bool,
) -> HmGpuDrawAction {
    let mut out = HmGpuDrawAction::default();
    let (batch, blur_epoch, dev_h, q_h, old_cmd_h, target_tex, pass_info) = {
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
        let Some(enc) = st.encoders.get_mut(&objc_ptr) else {
            return out;
        };
        if enc.state.pending_glass.is_empty() {
            return out;
        }
        let batch = std::mem::take(&mut enc.state.pending_glass);
        (
            batch,
            enc.state.pending_glass_epoch,
            enc.device_handle,
            enc.queue_handle,
            enc.cmd_handle,
            enc.target_texture,
            enc.pass_info,
        )
    };

    if old_enc_handle != 0 {
        let _ = old_enc_handle;
    }
    // `hm_metal_objc_glass_render_batch` is currently a no-op stub returning 0.
    // Avoid splitting the render encoder, allocating a new command buffer, and
    // replaying all EncoderState on tile-based GPUs (Maleoon 910) for zero effect.
    let _ = (
        batch,
        blur_epoch,
        dev_h,
        q_h,
        old_cmd_h,
        target_tex,
        pass_info,
        reopen_encoder,
    );
    out
}

#[no_mangle]
pub unsafe extern "C" fn hm_gpu_encoder_before_draw(
    objc_ptr: usize,
    old_enc_handle: u64,
) -> HmGpuDrawAction {
    crate::gpu::record_draw();
    if !glass_registry::has_any() {
        return HmGpuDrawAction::default();
    }
    let need_flush = {
        let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
        let Some(enc) = st.encoders.get_mut(&objc_ptr) else {
            return HmGpuDrawAction::default();
        };
        let gid = enc.state.bound_glass_id;
        if gid != 0 {
            let word = (gid >> 6) as usize;
            let bit = 1u64 << (gid & 63);
            if (enc.state.rendered_glass_mask[word] & bit) == 0 {
                enc.state.rendered_glass_mask[word] |= bit;
                if let Some((owner_pid, desc)) = glass_registry::lookup(gid) {
                    let occ_y = glass_registry::occluder_top_y(owner_pid);
                    let occluded =
                        occ_y > 0.0 && (desc.flags & 16) == 0 && (desc.y + 4.0) >= occ_y;
                    if !occluded && desc.width > 1.0 && desc.height > 1.0 {
                        if enc.state.pending_glass.is_empty() {
                            enc.state.pending_glass_epoch = glass_registry::current_frame_epoch();
                        }
                        enc.state.pending_glass.push(desc);
                    }
                }
            }
            return HmGpuDrawAction {
                skip_draw: true,
                ..Default::default()
            };
        }
        enc.state.non_glass_draws += 1;
        !enc.state.pending_glass.is_empty()
    };
    if need_flush {
        unsafe { flush_glass_batch_internal(objc_ptr, old_enc_handle, true) }
    } else {
        HmGpuDrawAction::default()
    }
}

#[no_mangle]
pub unsafe extern "C" fn hm_gpu_encoder_end(
    objc_ptr: usize,
    old_enc_handle: u64,
) -> HmGpuDrawAction {
    if !glass_registry::has_any() {
        return HmGpuDrawAction::default();
    }
    let has_pending = {
        let st = state().lock().unwrap_or_else(|e| e.into_inner());
        st.encoders
            .get(&objc_ptr)
            .map(|e| !e.state.pending_glass.is_empty())
            .unwrap_or(false)
    };
    let action = if has_pending {
        unsafe { flush_glass_batch_internal(objc_ptr, old_enc_handle, false) }
    } else {
        HmGpuDrawAction::default()
    };
    state()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .encoders
        .remove(&objc_ptr);
    action
}

// ============================================================================
// Phase 4: Flat Binary Render Command Stream ABI & Redundant State Filter
// ============================================================================

pub const OP_SET_PIPELINE: u8 = 1;
pub const OP_SET_VBUF: u8 = 2;
pub const OP_SET_VBYTES_INLINE: u8 = 3;
pub const OP_SET_FBUF: u8 = 4;
pub const OP_SET_FBYTES_INLINE: u8 = 5;
pub const OP_SET_FTEX: u8 = 6;
pub const OP_SET_FSAMP: u8 = 7;
pub const OP_SET_VIEWPORT: u8 = 8;
pub const OP_SET_SCISSOR: u8 = 9;
pub const OP_SET_BLEND_COLOR: u8 = 10;
pub const OP_SET_DEPTH_STENCIL: u8 = 11;
pub const OP_DRAW: u8 = 12;
pub const OP_DRAW_INDEXED: u8 = 13;
pub const OP_SET_VBUF_OFFSET: u8 = 14;
pub const OP_SET_FBUF_OFFSET: u8 = 15;
pub const OP_SET_VTEX: u8 = 16;
pub const OP_SET_VSAMP: u8 = 17;
pub const OP_SET_STENCIL_REF: u8 = 18;
pub const OP_SET_CULL_MODE: u8 = 19;
pub const OP_SET_FRONT_FACE: u8 = 20;
pub const OP_SET_TRI_FILL: u8 = 21;
pub const OP_SET_DEPTH_CLIP: u8 = 22;

pub const MAX_TEXTURE_SLOTS: usize = 128;
pub const MAX_SAMPLER_SLOTS: usize = 16;
pub const MAX_INLINE_STREAM_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug)]
pub enum RenderCommand<'a> {
    SetPipeline {
        pipeline: u64,
    },
    SetBuffer {
        fragment: bool,
        index: u32,
        buffer: u64,
        offset: u64,
    },
    SetBufferOffset {
        fragment: bool,
        index: u32,
        offset: u64,
    },
    SetBytes {
        fragment: bool,
        index: u32,
        bytes: &'a [u8],
    },
    SetTexture {
        fragment: bool,
        index: u32,
        texture: u64,
    },
    SetSampler {
        fragment: bool,
        index: u32,
        sampler: u64,
    },
    SetViewport {
        ox: f64,
        oy: f64,
        w: f64,
        h: f64,
        zn: f64,
        zf: f64,
    },
    SetScissor {
        x: u64,
        y: u64,
        w: u64,
        h: u64,
    },
    SetBlendColor {
        r: f32,
        g: f32,
        b: f32,
        a: f32,
    },
    SetDepthStencil {
        depth_stencil: u64,
    },
    SetStencilRef {
        front: u32,
        back: u32,
    },
    SetCullMode {
        mode: u64,
    },
    SetFrontFace {
        winding: u64,
    },
    SetTriangleFill {
        mode: u64,
    },
    SetDepthClip {
        mode: u64,
    },
    Draw {
        prim: u64,
        start: u64,
        count: u64,
        instances: u64,
        base_instance: u64,
    },
    DrawIndexed {
        prim: u64,
        count: u64,
        index_type: u64,
        index_buffer: u64,
        index_buffer_offset: u64,
        instances: u64,
        base_vertex: i64,
        base_instance: u64,
    },
}

#[inline]
fn read_u16_le(bytes: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([bytes[off], bytes[off + 1]])
}

#[inline]
fn read_u32_le(bytes: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
}

#[inline]
fn read_i32_le(bytes: &[u8], off: usize) -> i32 {
    i32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
}

#[inline]
fn read_u64_le(bytes: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        bytes[off],
        bytes[off + 1],
        bytes[off + 2],
        bytes[off + 3],
        bytes[off + 4],
        bytes[off + 5],
        bytes[off + 6],
        bytes[off + 7],
    ])
}

#[inline]
fn read_f32_le(bytes: &[u8], off: usize) -> f32 {
    f32::from_bits(read_u32_le(bytes, off))
}

#[inline]
fn read_f64_le(bytes: &[u8], off: usize) -> f64 {
    f64::from_bits(read_u64_le(bytes, off))
}

/// Zero-copy bounds-checked decoder for 4-byte aligned render command streams.
pub struct RenderStreamIter<'a> {
    data: &'a [u8],
    offset: usize,
    failed: bool,
}

impl<'a> RenderStreamIter<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            offset: 0,
            failed: false,
        }
    }

    #[inline]
    fn require(&self, total_len: usize) -> Result<usize, String> {
        self.offset
            .checked_add(total_len)
            .filter(|&end| end <= self.data.len())
            .ok_or_else(|| {
                format!(
                    "truncated render stream at offset {} (need {}, len {})",
                    self.offset,
                    total_len,
                    self.data.len()
                )
            })
    }
}

impl<'a> Iterator for RenderStreamIter<'a> {
    type Item = Result<RenderCommand<'a>, String>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.failed || self.offset >= self.data.len() {
            return None;
        }
        let off = self.offset;
        if off + 4 > self.data.len() {
            self.failed = true;
            return Some(Err(format!(
                "truncated render command header at offset {} (len {})",
                off,
                self.data.len()
            )));
        }
        let op = self.data[off];
        let arg = self.data[off + 1];
        let aux = read_u16_le(self.data, off + 2);

        let parsed: Result<(RenderCommand<'a>, usize), String> = match op {
            OP_SET_PIPELINE => self.require(12).map(|end| {
                (
                    RenderCommand::SetPipeline {
                        pipeline: read_u64_le(self.data, off + 4),
                    },
                    end,
                )
            }),
            OP_SET_VBUF | OP_SET_FBUF => self.require(20).map(|end| {
                (
                    RenderCommand::SetBuffer {
                        fragment: op == OP_SET_FBUF,
                        index: u32::from(arg),
                        buffer: read_u64_le(self.data, off + 4),
                        offset: read_u64_le(self.data, off + 12),
                    },
                    end,
                )
            }),
            OP_SET_VBUF_OFFSET | OP_SET_FBUF_OFFSET => self.require(12).map(|end| {
                (
                    RenderCommand::SetBufferOffset {
                        fragment: op == OP_SET_FBUF_OFFSET,
                        index: u32::from(arg),
                        offset: read_u64_le(self.data, off + 4),
                    },
                    end,
                )
            }),
            OP_SET_VBYTES_INLINE | OP_SET_FBYTES_INLINE => {
                let raw_len = usize::from(aux);
                if raw_len > MAX_INLINE_STREAM_BYTES {
                    Err(format!("inline bytes len {raw_len} exceeds 4096"))
                } else {
                    let padded = (raw_len + 3) & !3;
                    self.require(4 + padded).map(|end| {
                        (
                            RenderCommand::SetBytes {
                                fragment: op == OP_SET_FBYTES_INLINE,
                                index: u32::from(arg),
                                bytes: &self.data[off + 4..off + 4 + raw_len],
                            },
                            end,
                        )
                    })
                }
            }
            OP_SET_FTEX | OP_SET_VTEX => self.require(12).map(|end| {
                (
                    RenderCommand::SetTexture {
                        fragment: op == OP_SET_FTEX,
                        index: u32::from(arg),
                        texture: read_u64_le(self.data, off + 4),
                    },
                    end,
                )
            }),
            OP_SET_FSAMP | OP_SET_VSAMP => self.require(12).map(|end| {
                (
                    RenderCommand::SetSampler {
                        fragment: op == OP_SET_FSAMP,
                        index: u32::from(arg),
                        sampler: read_u64_le(self.data, off + 4),
                    },
                    end,
                )
            }),
            OP_SET_VIEWPORT => self.require(52).map(|end| {
                (
                    RenderCommand::SetViewport {
                        ox: read_f64_le(self.data, off + 4),
                        oy: read_f64_le(self.data, off + 12),
                        w: read_f64_le(self.data, off + 20),
                        h: read_f64_le(self.data, off + 28),
                        zn: read_f64_le(self.data, off + 36),
                        zf: read_f64_le(self.data, off + 44),
                    },
                    end,
                )
            }),
            OP_SET_SCISSOR => self.require(36).map(|end| {
                (
                    RenderCommand::SetScissor {
                        x: read_u64_le(self.data, off + 4),
                        y: read_u64_le(self.data, off + 12),
                        w: read_u64_le(self.data, off + 20),
                        h: read_u64_le(self.data, off + 28),
                    },
                    end,
                )
            }),
            OP_SET_BLEND_COLOR => self.require(20).map(|end| {
                (
                    RenderCommand::SetBlendColor {
                        r: read_f32_le(self.data, off + 4),
                        g: read_f32_le(self.data, off + 8),
                        b: read_f32_le(self.data, off + 12),
                        a: read_f32_le(self.data, off + 16),
                    },
                    end,
                )
            }),
            OP_SET_DEPTH_STENCIL => self.require(12).map(|end| {
                (
                    RenderCommand::SetDepthStencil {
                        depth_stencil: read_u64_le(self.data, off + 4),
                    },
                    end,
                )
            }),
            OP_SET_STENCIL_REF => self.require(12).map(|end| {
                (
                    RenderCommand::SetStencilRef {
                        front: read_u32_le(self.data, off + 4),
                        back: read_u32_le(self.data, off + 8),
                    },
                    end,
                )
            }),
            OP_SET_CULL_MODE => Ok((
                RenderCommand::SetCullMode {
                    mode: u64::from(arg),
                },
                off + 4,
            )),
            OP_SET_FRONT_FACE => Ok((
                RenderCommand::SetFrontFace {
                    winding: u64::from(arg),
                },
                off + 4,
            )),
            OP_SET_TRI_FILL => Ok((
                RenderCommand::SetTriangleFill {
                    mode: u64::from(arg),
                },
                off + 4,
            )),
            OP_SET_DEPTH_CLIP => Ok((
                RenderCommand::SetDepthClip {
                    mode: u64::from(arg),
                },
                off + 4,
            )),
            OP_DRAW => self.require(20).map(|end| {
                (
                    RenderCommand::Draw {
                        prim: u64::from(arg),
                        start: u64::from(read_u32_le(self.data, off + 4)),
                        count: u64::from(read_u32_le(self.data, off + 8)),
                        instances: u64::from(read_u32_le(self.data, off + 12)),
                        base_instance: u64::from(read_u32_le(self.data, off + 16)),
                    },
                    end,
                )
            }),
            OP_DRAW_INDEXED => self.require(36).map(|end| {
                (
                    RenderCommand::DrawIndexed {
                        prim: u64::from(arg),
                        index_type: u64::from(aux),
                        index_buffer: read_u64_le(self.data, off + 4),
                        index_buffer_offset: read_u64_le(self.data, off + 12),
                        count: u64::from(read_u32_le(self.data, off + 20)),
                        instances: u64::from(read_u32_le(self.data, off + 24)),
                        base_vertex: i64::from(read_i32_le(self.data, off + 28)),
                        base_instance: u64::from(read_u32_le(self.data, off + 32)),
                    },
                    end,
                )
            }),
            _ => Err(format!("unknown render stream opcode {op} at offset {off}")),
        };

        match parsed {
            Ok((cmd, next_off)) => {
                self.offset = next_off;
                Some(Ok(cmd))
            }
            Err(err) => {
                self.failed = true;
                Some(Err(err))
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum FilterBufferKind {
    #[default]
    Unknown,
    Buffer,
    InlineBytes,
    InvalidatedBytes,
}

#[derive(Clone, Debug, Default)]
pub struct FilterBufferSlot {
    kind: FilterBufferKind,
    handle: u64,
    offset: u64,
    bytes: Vec<u8>,
}

impl FilterBufferSlot {
    #[inline]
    fn matches_buffer(&self, handle: u64, offset: u64) -> bool {
        self.kind == FilterBufferKind::Buffer && self.handle == handle && self.offset == offset
    }

    #[inline]
    fn set_buffer(&mut self, handle: u64, offset: u64) {
        self.kind = FilterBufferKind::Buffer;
        self.handle = handle;
        self.offset = offset;
        self.bytes.clear();
    }

    #[inline]
    fn matches_offset(&self, offset: u64) -> bool {
        self.kind == FilterBufferKind::Buffer && self.offset == offset
    }

    #[inline]
    fn set_offset(&mut self, offset: u64) {
        match self.kind {
            FilterBufferKind::Buffer => self.offset = offset,
            FilterBufferKind::InlineBytes => {
                self.kind = FilterBufferKind::InvalidatedBytes;
                self.bytes.clear();
            }
            FilterBufferKind::Unknown | FilterBufferKind::InvalidatedBytes => {}
        }
    }

    #[inline]
    fn matches_bytes(&self, data: &[u8]) -> bool {
        self.kind == FilterBufferKind::InlineBytes && self.bytes.as_slice() == data
    }

    #[inline]
    fn set_bytes(&mut self, data: &[u8]) {
        self.kind = FilterBufferKind::InlineBytes;
        self.handle = 0;
        self.offset = 0;
        self.bytes.clear();
        self.bytes.extend_from_slice(data);
    }

    #[inline]
    fn invalidate(&mut self) {
        self.kind = FilterBufferKind::Unknown;
        self.handle = 0;
        self.offset = 0;
        self.bytes.clear();
    }
}

/// Per-encoder redundant state filter shared across batched stream flushes and
/// fallback legacy FFI calls.
pub struct RenderStateFilter {
    pipeline: Option<u64>,
    viewport: Option<[u64; 6]>,
    scissor: Option<[u64; 4]>,
    depth_stencil: Option<u64>,
    stencil_ref: Option<(u32, u32)>,
    cull_mode: Option<u64>,
    front_face: Option<u64>,
    triangle_fill: Option<u64>,
    depth_clip: Option<u64>,
    blend_color: Option<[u32; 4]>,
    v_buf: [FilterBufferSlot; MAX_BINDING_SLOTS],
    f_buf: [FilterBufferSlot; MAX_BINDING_SLOTS],
    v_tex_set: [u64; 2],
    v_tex: [u64; MAX_TEXTURE_SLOTS],
    f_tex_set: [u64; 2],
    f_tex: [u64; MAX_TEXTURE_SLOTS],
    v_samp: [Option<u64>; MAX_SAMPLER_SLOTS],
    f_samp: [Option<u64>; MAX_SAMPLER_SLOTS],
}

impl Default for RenderStateFilter {
    fn default() -> Self {
        Self {
            pipeline: None,
            viewport: None,
            scissor: None,
            depth_stencil: None,
            stencil_ref: None,
            cull_mode: None,
            front_face: None,
            triangle_fill: None,
            depth_clip: None,
            blend_color: None,
            v_buf: std::array::from_fn(|_| FilterBufferSlot::default()),
            f_buf: std::array::from_fn(|_| FilterBufferSlot::default()),
            v_tex_set: [0; 2],
            v_tex: [0; MAX_TEXTURE_SLOTS],
            f_tex_set: [0; 2],
            f_tex: [0; MAX_TEXTURE_SLOTS],
            v_samp: [None; MAX_SAMPLER_SLOTS],
            f_samp: [None; MAX_SAMPLER_SLOTS],
        }
    }
}

impl RenderStateFilter {
    #[inline]
    pub fn should_set_pipeline(&self, pipeline: u64) -> bool {
        pipeline == 0 || self.pipeline != Some(pipeline)
    }

    #[inline]
    pub fn record_pipeline(&mut self, pipeline: u64) {
        if pipeline != 0 {
            self.pipeline = Some(pipeline);
        }
    }

    #[inline]
    pub fn should_set_viewport(&self, ox: f64, oy: f64, w: f64, h: f64, zn: f64, zf: f64) -> bool {
        let bits = [
            ox.to_bits(),
            oy.to_bits(),
            w.to_bits(),
            h.to_bits(),
            zn.to_bits(),
            zf.to_bits(),
        ];
        self.viewport != Some(bits)
    }

    #[inline]
    pub fn record_viewport(&mut self, ox: f64, oy: f64, w: f64, h: f64, zn: f64, zf: f64) {
        self.viewport = Some([
            ox.to_bits(),
            oy.to_bits(),
            w.to_bits(),
            h.to_bits(),
            zn.to_bits(),
            zf.to_bits(),
        ]);
    }

    #[inline]
    pub fn should_set_scissor(&self, x: u64, y: u64, w: u64, h: u64) -> bool {
        self.scissor != Some([x, y, w, h])
    }

    #[inline]
    pub fn record_scissor(&mut self, x: u64, y: u64, w: u64, h: u64) {
        self.scissor = Some([x, y, w, h]);
    }

    #[inline]
    pub fn should_set_depth_stencil(&self, ds: u64) -> bool {
        self.depth_stencil != Some(ds)
    }

    #[inline]
    pub fn record_depth_stencil(&mut self, ds: u64) {
        self.depth_stencil = Some(ds);
    }

    #[inline]
    pub fn should_set_stencil_ref(&self, front: u32, back: u32) -> bool {
        self.stencil_ref != Some((front, back))
    }

    #[inline]
    pub fn record_stencil_ref(&mut self, front: u32, back: u32) {
        self.stencil_ref = Some((front, back));
    }

    #[inline]
    pub fn should_set_cull_mode(&self, mode: u64) -> bool {
        self.cull_mode != Some(mode)
    }

    #[inline]
    pub fn record_cull_mode(&mut self, mode: u64) {
        self.cull_mode = Some(mode);
    }

    #[inline]
    pub fn should_set_front_face(&self, winding: u64) -> bool {
        self.front_face != Some(winding)
    }

    #[inline]
    pub fn record_front_face(&mut self, winding: u64) {
        self.front_face = Some(winding);
    }

    #[inline]
    pub fn should_set_triangle_fill(&self, mode: u64) -> bool {
        self.triangle_fill != Some(mode)
    }

    #[inline]
    pub fn record_triangle_fill(&mut self, mode: u64) {
        self.triangle_fill = Some(mode);
    }

    #[inline]
    pub fn should_set_depth_clip(&self, mode: u64) -> bool {
        self.depth_clip != Some(mode)
    }

    #[inline]
    pub fn record_depth_clip(&mut self, mode: u64) {
        self.depth_clip = Some(mode);
    }

    #[inline]
    pub fn should_set_blend_color(&self, r: f32, g: f32, b: f32, a: f32) -> bool {
        self.blend_color != Some([r.to_bits(), g.to_bits(), b.to_bits(), a.to_bits()])
    }

    #[inline]
    pub fn record_blend_color(&mut self, r: f32, g: f32, b: f32, a: f32) {
        self.blend_color = Some([r.to_bits(), g.to_bits(), b.to_bits(), a.to_bits()]);
    }

    #[inline]
    pub fn should_set_buffer(&self, fragment: bool, index: usize, buffer: u64, offset: u64) -> bool {
        let slots = if fragment { &self.f_buf } else { &self.v_buf };
        if index >= slots.len() {
            return true;
        }
        !slots[index].matches_buffer(buffer, offset)
    }

    #[inline]
    pub fn record_buffer(&mut self, fragment: bool, index: usize, buffer: u64, offset: u64) {
        let slots = if fragment { &mut self.f_buf } else { &mut self.v_buf };
        if index < slots.len() {
            slots[index].set_buffer(buffer, offset);
        }
    }

    #[inline]
    pub fn should_set_buffer_offset(&self, fragment: bool, index: usize, offset: u64) -> bool {
        let slots = if fragment { &self.f_buf } else { &self.v_buf };
        if index >= slots.len() {
            return true;
        }
        !slots[index].matches_offset(offset)
    }

    #[inline]
    pub fn record_buffer_offset(&mut self, fragment: bool, index: usize, offset: u64) {
        let slots = if fragment { &mut self.f_buf } else { &mut self.v_buf };
        if index < slots.len() {
            slots[index].set_offset(offset);
        }
    }

    #[inline]
    pub fn invalidate_buffer(&mut self, fragment: bool, index: usize) {
        let slots = if fragment { &mut self.f_buf } else { &mut self.v_buf };
        if index < slots.len() {
            slots[index].invalidate();
        }
    }

    #[inline]
    pub fn should_set_bytes(&self, fragment: bool, index: usize, bytes: &[u8]) -> bool {
        let slots = if fragment { &self.f_buf } else { &self.v_buf };
        if index >= slots.len() {
            return true;
        }
        !slots[index].matches_bytes(bytes)
    }

    #[inline]
    pub fn record_bytes(&mut self, fragment: bool, index: usize, bytes: &[u8]) {
        let slots = if fragment { &mut self.f_buf } else { &mut self.v_buf };
        if index < slots.len() {
            slots[index].set_bytes(bytes);
        }
    }

    #[inline]
    pub fn should_set_texture(&self, fragment: bool, index: usize, tex: u64) -> bool {
        if index >= MAX_TEXTURE_SLOTS {
            return true;
        }
        let (set, vals) = if fragment {
            (&self.f_tex_set, &self.f_tex)
        } else {
            (&self.v_tex_set, &self.v_tex)
        };
        let is_set = (set[index >> 6] & (1u64 << (index & 63))) != 0;
        !(is_set && vals[index] == tex)
    }

    #[inline]
    pub fn record_texture(&mut self, fragment: bool, index: usize, tex: u64) {
        if index >= MAX_TEXTURE_SLOTS {
            return;
        }
        let (set, vals) = if fragment {
            (&mut self.f_tex_set, &mut self.f_tex)
        } else {
            (&mut self.v_tex_set, &mut self.v_tex)
        };
        set[index >> 6] |= 1u64 << (index & 63);
        vals[index] = tex;
    }

    #[inline]
    pub fn invalidate_texture(&mut self, fragment: bool, index: usize) {
        if index >= MAX_TEXTURE_SLOTS {
            return;
        }
        let set = if fragment {
            &mut self.f_tex_set
        } else {
            &mut self.v_tex_set
        };
        set[index >> 6] &= !(1u64 << (index & 63));
    }

    #[inline]
    pub fn should_set_sampler(&self, fragment: bool, index: usize, samp: u64) -> bool {
        let slots = if fragment { &self.f_samp } else { &self.v_samp };
        if index >= slots.len() {
            return true;
        }
        slots[index] != Some(samp)
    }

    #[inline]
    pub fn record_sampler(&mut self, fragment: bool, index: usize, samp: u64) {
        let slots = if fragment { &mut self.f_samp } else { &mut self.v_samp };
        if index < slots.len() {
            slots[index] = Some(samp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_hdr(out: &mut Vec<u8>, op: u8, arg: u8, aux: u16) {
        out.push(op);
        out.push(arg);
        out.extend_from_slice(&aux.to_le_bytes());
    }

    #[test]
    fn texture_view_inherits_iosurface_and_glass_id() {
        hm_gpu_texture_register(0xAA01, 42, 1206, 2712, 80);
        hm_gpu_texture_set_glass_id(0xAA01, 7);
        hm_gpu_texture_inherit_view(0xAA01, 0xAA02);
        assert_eq!(hm_gpu_texture_get_iosurface_id(0xAA02), 42);
        assert_eq!(hm_gpu_texture_get_glass_id(0xAA02), 7);
        hm_gpu_texture_unregister(0xAA01);
        hm_gpu_texture_unregister(0xAA02);
    }

    #[test]
    fn render_stream_decodes_all_opcodes_with_4byte_alignment() {
        let mut buf = Vec::new();
        push_hdr(&mut buf, OP_SET_PIPELINE, 0, 0);
        buf.extend_from_slice(&0x1122_3344_5566_7788u64.to_le_bytes());

        push_hdr(&mut buf, OP_SET_VBYTES_INLINE, 2, 5);
        buf.extend_from_slice(&[10, 20, 30, 40, 50, 0, 0, 0]); // 5 bytes padded to 8

        push_hdr(&mut buf, OP_SET_VBUF, 0, 0);
        buf.extend_from_slice(&0xAAu64.to_le_bytes());
        buf.extend_from_slice(&64u64.to_le_bytes());

        push_hdr(&mut buf, OP_SET_VBUF_OFFSET, 0, 0);
        buf.extend_from_slice(&128u64.to_le_bytes());

        push_hdr(&mut buf, OP_SET_FTEX, 3, 0);
        buf.extend_from_slice(&0xBBu64.to_le_bytes());

        push_hdr(&mut buf, OP_SET_VIEWPORT, 0, 0);
        for v in [0.0f64, 0.0, 1206.0, 2712.0, 0.0, 1.0] {
            buf.extend_from_slice(&v.to_bits().to_le_bytes());
        }

        push_hdr(&mut buf, OP_SET_SCISSOR, 0, 0);
        for v in [1u64, 2, 300, 400] {
            buf.extend_from_slice(&v.to_le_bytes());
        }

        push_hdr(&mut buf, OP_SET_CULL_MODE, 2, 0);

        push_hdr(&mut buf, OP_DRAW_INDEXED, 3, 1);
        buf.extend_from_slice(&0xCCu64.to_le_bytes());
        buf.extend_from_slice(&16u64.to_le_bytes());
        buf.extend_from_slice(&36u32.to_le_bytes());
        buf.extend_from_slice(&2u32.to_le_bytes());
        buf.extend_from_slice(&(-4i32).to_le_bytes());
        buf.extend_from_slice(&5u32.to_le_bytes());

        let cmds: Vec<_> = RenderStreamIter::new(&buf)
            .collect::<Result<Vec<_>, _>>()
            .expect("valid stream");
        assert_eq!(cmds.len(), 9);
        assert!(matches!(cmds[0], RenderCommand::SetPipeline { pipeline: 0x1122_3344_5566_7788 }));
        assert!(matches!(
            cmds[1],
            RenderCommand::SetBytes {
                fragment: false,
                index: 2,
                bytes: &[10, 20, 30, 40, 50]
            }
        ));
        assert!(matches!(
            cmds[3],
            RenderCommand::SetBufferOffset {
                fragment: false,
                index: 0,
                offset: 128
            }
        ));
        assert!(matches!(
            cmds[8],
            RenderCommand::DrawIndexed {
                prim: 3,
                count: 36,
                index_type: 1,
                index_buffer: 0xCC,
                index_buffer_offset: 16,
                instances: 2,
                base_vertex: -4,
                base_instance: 5
            }
        ));

        // Truncated command is cleanly rejected.
        let bad = &buf[..buf.len() - 4];
        assert!(RenderStreamIter::new(bad).collect::<Result<Vec<_>, _>>().is_err());
    }

    #[test]
    fn redundant_state_filter_tracks_buffers_offsets_bytes_and_textures() {
        let mut f = RenderStateFilter::default();

        assert!(f.should_set_pipeline(0x100));
        f.record_pipeline(0x100);
        assert!(!f.should_set_pipeline(0x100));
        assert!(f.should_set_pipeline(0x200));

        // Bitwise float filtering distinguishes +0.0 from -0.0.
        assert!(f.should_set_viewport(0.0, 0.0, 100.0, 200.0, 0.0, 1.0));
        f.record_viewport(0.0, 0.0, 100.0, 200.0, 0.0, 1.0);
        assert!(!f.should_set_viewport(0.0, 0.0, 100.0, 200.0, 0.0, 1.0));
        assert!(f.should_set_viewport(-0.0, 0.0, 100.0, 200.0, 0.0, 1.0));

        // Buffer + setVertexBufferOffset + dummy invalidation.
        assert!(f.should_set_buffer(false, 0, 0xBEEF, 0));
        f.record_buffer(false, 0, 0xBEEF, 0);
        assert!(!f.should_set_buffer(false, 0, 0xBEEF, 0));
        assert!(!f.should_set_buffer_offset(false, 0, 0));
        assert!(f.should_set_buffer_offset(false, 0, 64));
        f.record_buffer_offset(false, 0, 64);
        assert!(!f.should_set_buffer(false, 0, 0xBEEF, 64));
        f.invalidate_buffer(false, 0);
        assert!(f.should_set_buffer(false, 0, 0xBEEF, 64));

        // Inline bytes dedup + setVertexBufferOffset invalidation of inline bytes.
        assert!(f.should_set_bytes(false, 1, &[1, 2, 3, 4]));
        f.record_bytes(false, 1, &[1, 2, 3, 4]);
        assert!(!f.should_set_bytes(false, 1, &[1, 2, 3, 4]));
        assert!(f.should_set_buffer_offset(false, 1, 0));
        f.record_buffer_offset(false, 1, 0);
        assert!(f.should_set_bytes(false, 1, &[1, 2, 3, 4]));

        // Texture slot dedup & rebind after switch.
        assert!(f.should_set_texture(true, 40, 0xAAA));
        f.record_texture(true, 40, 0xAAA);
        assert!(!f.should_set_texture(true, 40, 0xAAA));
        assert!(f.should_set_texture(true, 40, 0xBBB));
        f.record_texture(true, 40, 0xBBB);
        assert!(f.should_set_texture(true, 40, 0xAAA));
    }
}
