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
use std::sync::atomic::{AtomicUsize, Ordering};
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

struct CbState {
    /// CommandBuffer handle -> list of IOSurface IDs written by passes/blits/computes in this CB.
    cb_written_iosurfaces: HashMap<u64, Vec<u32>>,
    /// Per-PID O(1) FIFO queue of committed command buffers awaiting completion callbacks.
    pending_cbs: HashMap<u32, VecDeque<PendingCommandBuffer>>,
}

impl CbState {
    fn new() -> Self {
        Self {
            cb_written_iosurfaces: HashMap::with_capacity(64),
            pending_cbs: HashMap::with_capacity(32),
        }
    }
}

static TEXTURES: OnceLock<RwLock<HashMap<u64, TextureMeta>>> = OnceLock::new();
static CB_STATE: OnceLock<Mutex<CbState>> = OnceLock::new();
static ENCODERS: OnceLock<Mutex<HashMap<usize, ActiveEncoder>>> = OnceLock::new();
static IOSURFACE_TEXTURE_COUNT: AtomicUsize = AtomicUsize::new(0);
static GLASS_TEXTURE_COUNT: AtomicUsize = AtomicUsize::new(0);
static ACTIVE_ENCODER_COUNT: AtomicUsize = AtomicUsize::new(0);

fn textures() -> &'static RwLock<HashMap<u64, TextureMeta>> {
    TEXTURES.get_or_init(|| RwLock::new(HashMap::with_capacity(512)))
}

fn cb_state() -> &'static Mutex<CbState> {
    CB_STATE.get_or_init(|| Mutex::new(CbState::new()))
}

fn encoders() -> &'static Mutex<HashMap<usize, ActiveEncoder>> {
    ENCODERS.get_or_init(|| Mutex::new(HashMap::with_capacity(16)))
}

/// Lock-free check indicating whether any IOSurface-backed Metal texture is currently registered.
#[inline]
pub fn has_any_iosurface_textures() -> bool {
    IOSURFACE_TEXTURE_COUNT.load(Ordering::Acquire) != 0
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
    let preserved_glass_id = map.get(&tex_handle).map(|m| m.glass_id).unwrap_or(0);
    let prev = map.insert(
        tex_handle,
        TextureMeta {
            iosurface_id,
            glass_id: preserved_glass_id,
            width,
            height,
            pixel_format,
        },
    );
    let was_iosurf = prev.is_some_and(|m| m.iosurface_id != 0);
    let now_iosurf = iosurface_id != 0;
    if !was_iosurf && now_iosurf {
        IOSURFACE_TEXTURE_COUNT.fetch_add(1, Ordering::AcqRel);
    } else if was_iosurf && !now_iosurf {
        IOSURFACE_TEXTURE_COUNT.fetch_sub(1, Ordering::AcqRel);
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_texture_inherit_view(parent_handle: u64, view_handle: u64) {
    if parent_handle == 0 || view_handle == 0 {
        return;
    }
    let mut map = textures().write().unwrap_or_else(|e| e.into_inner());
    if let Some(&meta) = map.get(&parent_handle) {
        let prev = map.insert(view_handle, meta);
        let was_iosurf = prev.is_some_and(|m| m.iosurface_id != 0);
        let now_iosurf = meta.iosurface_id != 0;
        if !was_iosurf && now_iosurf {
            IOSURFACE_TEXTURE_COUNT.fetch_add(1, Ordering::AcqRel);
        } else if was_iosurf && !now_iosurf {
            IOSURFACE_TEXTURE_COUNT.fetch_sub(1, Ordering::AcqRel);
        }
        let was_glass = prev.is_some_and(|m| m.glass_id != 0);
        let now_glass = meta.glass_id != 0;
        if !was_glass && now_glass {
            GLASS_TEXTURE_COUNT.fetch_add(1, Ordering::AcqRel);
        } else if was_glass && !now_glass {
            GLASS_TEXTURE_COUNT.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_texture_set_glass_id(tex_handle: u64, glass_id: u8) {
    if tex_handle == 0 {
        return;
    }
    let mut map = textures().write().unwrap_or_else(|e| e.into_inner());
    let entry = map.entry(tex_handle).or_default();
    let was_glass = entry.glass_id != 0;
    let now_glass = glass_id != 0;
    entry.glass_id = glass_id;
    if !was_glass && now_glass {
        GLASS_TEXTURE_COUNT.fetch_add(1, Ordering::AcqRel);
    } else if was_glass && !now_glass {
        GLASS_TEXTURE_COUNT.fetch_sub(1, Ordering::AcqRel);
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_texture_get_iosurface_id(tex_handle: u64) -> u32 {
    if tex_handle == 0 || IOSURFACE_TEXTURE_COUNT.load(Ordering::Acquire) == 0 {
        return 0;
    }
    textures()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(&tex_handle)
        .map(|m| m.iosurface_id)
        .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn hm_gpu_texture_get_glass_id(tex_handle: u64) -> u8 {
    if tex_handle == 0 || GLASS_TEXTURE_COUNT.load(Ordering::Acquire) == 0 {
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
    let removed = textures()
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&tex_handle);
    if let Some(meta) = removed {
        if meta.iosurface_id != 0 {
            IOSURFACE_TEXTURE_COUNT.fetch_sub(1, Ordering::AcqRel);
        }
        if meta.glass_id != 0 {
            GLASS_TEXTURE_COUNT.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

// ============================================================================
// CommandBuffer Written IOSurface Tracking + O(1) Per-PID Pending CB Queue
// ============================================================================

#[no_mangle]
pub extern "C" fn hm_gpu_cb_note_texture_write(cb_handle: u64, tex_handle: u64) {
    if cb_handle == 0 || tex_handle == 0 || IOSURFACE_TEXTURE_COUNT.load(Ordering::Acquire) == 0 {
        return;
    }
    let sid = textures()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(&tex_handle)
        .map(|m| m.iosurface_id)
        .unwrap_or(0);
    if sid != 0 {
        let mut st = cb_state().lock().unwrap_or_else(|e| e.into_inner());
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
    let sids = cb_state()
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
    let mut st = cb_state().lock().unwrap_or_else(|e| e.into_inner());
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
        let st = cb_state().lock().unwrap_or_else(|e| e.into_inner());
        match st.pending_cbs.get(&pid) {
            Some(q) if !q.is_empty() => q.iter().copied().collect(),
            _ => return 0,
        }
    };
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
        let mut st = cb_state().lock().unwrap_or_else(|e| e.into_inner());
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
    cb_state()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .pending_cbs
        .remove(&pid);
    let mut encs = encoders().lock().unwrap_or_else(|e| e.into_inner());
    let before = encs.len();
    encs.retain(|_, enc| enc.pid != pid);
    let removed = before - encs.len();
    if removed > 0 {
        ACTIVE_ENCODER_COUNT.fetch_sub(removed, Ordering::AcqRel);
    }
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
    if let Some(meta) = textures()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(&target_texture)
        .copied()
    {
        if meta.width >= 300 && meta.height >= 300 {
            glass_registry::set_screen_target_size(meta.width, meta.height);
            glass_registry::next_frame_epoch();
        }
    }
    if !glass_registry::has_any() {
        return;
    }
    let mut encs = encoders().lock().unwrap_or_else(|e| e.into_inner());
    let prev = encs.insert(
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
    if prev.is_none() {
        ACTIVE_ENCODER_COUNT.fetch_add(1, Ordering::AcqRel);
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_encoder_set_pipeline(objc_ptr: usize, pipeline: u64) {
    if ACTIVE_ENCODER_COUNT.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut encs = encoders().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = encs.get_mut(&objc_ptr) {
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
    if ACTIVE_ENCODER_COUNT.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut encs = encoders().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = encs.get_mut(&objc_ptr) {
        enc.state.viewport = Some([ox, oy, w, h, zn, zf]);
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_encoder_set_scissor(objc_ptr: usize, x: u64, y: u64, w: u64, h: u64) {
    if ACTIVE_ENCODER_COUNT.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut encs = encoders().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = encs.get_mut(&objc_ptr) {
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
    if index >= MAX_BINDING_SLOTS || ACTIVE_ENCODER_COUNT.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut encs = encoders().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = encs.get_mut(&objc_ptr) {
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
    if index >= MAX_BINDING_SLOTS || ACTIVE_ENCODER_COUNT.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut encs = encoders().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = encs.get_mut(&objc_ptr) {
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
    if bytes.is_null()
        || index >= MAX_BINDING_SLOTS
        || ACTIVE_ENCODER_COUNT.load(Ordering::Acquire) == 0
    {
        return;
    }
    let slice = unsafe { std::slice::from_raw_parts(bytes, len) };
    let mut encs = encoders().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = encs.get_mut(&objc_ptr) {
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
    if index >= MAX_BINDING_SLOTS || ACTIVE_ENCODER_COUNT.load(Ordering::Acquire) == 0 {
        return;
    }
    let glass_id = if stage != 0 && tex_handle != 0 {
        hm_gpu_texture_get_glass_id(tex_handle)
    } else {
        0
    };
    let mut encs = encoders().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = encs.get_mut(&objc_ptr) {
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
    if index >= MAX_BINDING_SLOTS || ACTIVE_ENCODER_COUNT.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut encs = encoders().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = encs.get_mut(&objc_ptr) {
        if stage == 0 {
            enc.state.v_samp[index] = Some(sampler);
        } else {
            enc.state.f_samp[index] = Some(sampler);
        }
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_encoder_set_depth_stencil(objc_ptr: usize, ds: u64) {
    if ACTIVE_ENCODER_COUNT.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut encs = encoders().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = encs.get_mut(&objc_ptr) {
        enc.state.depth_stencil = Some(ds);
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_encoder_set_stencil_ref(objc_ptr: usize, front: u32, back: u32) {
    if ACTIVE_ENCODER_COUNT.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut encs = encoders().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = encs.get_mut(&objc_ptr) {
        enc.state.stencil_ref = Some((front, back));
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_encoder_set_cull_mode(objc_ptr: usize, mode: u64) {
    if ACTIVE_ENCODER_COUNT.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut encs = encoders().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = encs.get_mut(&objc_ptr) {
        enc.state.cull_mode = Some(mode);
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_encoder_set_front_face(objc_ptr: usize, winding: u64) {
    if ACTIVE_ENCODER_COUNT.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut encs = encoders().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = encs.get_mut(&objc_ptr) {
        enc.state.front_face = Some(winding);
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_encoder_set_triangle_fill(objc_ptr: usize, mode: u64) {
    if ACTIVE_ENCODER_COUNT.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut encs = encoders().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = encs.get_mut(&objc_ptr) {
        enc.state.triangle_fill = Some(mode);
    }
}

#[no_mangle]
pub extern "C" fn hm_gpu_encoder_set_depth_clip(objc_ptr: usize, mode: u64) {
    if ACTIVE_ENCODER_COUNT.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut encs = encoders().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = encs.get_mut(&objc_ptr) {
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
    if ACTIVE_ENCODER_COUNT.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut encs = encoders().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(enc) = encs.get_mut(&objc_ptr) {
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
        let mut encs = encoders().lock().unwrap_or_else(|e| e.into_inner());
        let Some(enc) = encs.get_mut(&objc_ptr) else {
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
        // hm_metal_objc_encoder_end consumes old_enc_handle; do not double-release it.
        let _ = unsafe { hm_metal_objc_encoder_end(old_enc_handle) };
    }
    let new_cmd_h = unsafe { hm_metal_objc_queue_command_buffer(q_h) };
    if new_cmd_h == 0 {
        let _ = unsafe { hm_metal_objc_command_buffer_commit(old_cmd_h) };
        return out;
    }
    let rc = unsafe {
        hm_metal_objc_glass_render_batch(
            dev_h,
            q_h,
            target_tex,
            old_cmd_h,
            new_cmd_h,
            batch.as_ptr(),
            batch.len(),
            blur_epoch,
        )
    };
    static GLASS_FLUSH_LOGS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if GLASS_FLUSH_LOGS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 8 {
        eprintln!(
            "RustGlassBatch: rc={rc} count={} target={target_tex} reopen={reopen_encoder}",
            batch.len()
        );
    }
    unsafe { hm_metal_objc_command_buffer_release(old_cmd_h) };

    let new_enc_h = if reopen_encoder {
        let h = unsafe { hm_metal_objc_command_buffer_render_encoder_ex(new_cmd_h, &pass_info) };
        if h != 0 {
            // Clone encoder state under the lock and DROP the lock before replaying!
            let snapshot = {
                let encs = encoders().lock().unwrap_or_else(|e| e.into_inner());
                encs.get(&objc_ptr).map(|enc| enc.state.clone())
            };
            if let Some(enc_state) = snapshot {
                unsafe { enc_state.replay_onto(h) };
            }
        }
        h
    } else {
        0
    };

    {
        let mut encs = encoders().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(enc) = encs.get_mut(&objc_ptr) {
            enc.cmd_handle = new_cmd_h;
        }
    }
    out.swapped = true;
    out.new_cmd_handle = new_cmd_h;
    out.new_enc_handle = new_enc_h;
    out
}

#[no_mangle]
pub unsafe extern "C" fn hm_gpu_encoder_before_draw(
    objc_ptr: usize,
    old_enc_handle: u64,
) -> HmGpuDrawAction {
    crate::gpu::record_draw();
    if ACTIVE_ENCODER_COUNT.load(Ordering::Acquire) == 0 {
        return HmGpuDrawAction::default();
    }
    let need_flush = {
        let mut encs = encoders().lock().unwrap_or_else(|e| e.into_inner());
        let Some(enc) = encs.get_mut(&objc_ptr) else {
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
    if ACTIVE_ENCODER_COUNT.load(Ordering::Acquire) == 0 {
        return HmGpuDrawAction::default();
    }
    let has_pending = {
        let encs = encoders().lock().unwrap_or_else(|e| e.into_inner());
        encs.get(&objc_ptr)
            .map(|e| !e.state.pending_glass.is_empty())
            .unwrap_or(false)
    };
    let action = if has_pending {
        unsafe { flush_glass_batch_internal(objc_ptr, old_enc_handle, false) }
    } else {
        HmGpuDrawAction::default()
    };
    let removed = encoders()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&objc_ptr);
    if removed.is_some() {
        ACTIVE_ENCODER_COUNT.fetch_sub(1, Ordering::AcqRel);
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
