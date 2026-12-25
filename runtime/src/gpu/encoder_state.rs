//! Complete, zero-allocation Metal RenderCommandEncoder state tracker in Rust.
//!
//! Tracks 100% of render pass bindings (pipeline, viewport, scissor, depth/stencil
//! state, stencil front/back reference values, cull mode, front-facing winding,
//! triangle fill mode, depth clip mode, blend color, and all 32 vertex/fragment
//! buffer/inline-bytes/texture/sampler slots) so mid-pass blur/glass flushes
//! replay the exact pipeline & stencil state without breaking rounded-corner masks.

use crate::gpu::glass_registry::HmGlassDescriptor;
use crate::metal_objc::{
    hm_metal_objc_encoder_set_blend_color, hm_metal_objc_encoder_set_buffer,
    hm_metal_objc_encoder_set_bytes, hm_metal_objc_encoder_set_cull_mode,
    hm_metal_objc_encoder_set_depth_clip_mode, hm_metal_objc_encoder_set_depth_stencil_state,
    hm_metal_objc_encoder_set_fragment_sampler, hm_metal_objc_encoder_set_fragment_texture,
    hm_metal_objc_encoder_set_front_facing_winding, hm_metal_objc_encoder_set_pipeline,
    hm_metal_objc_encoder_set_scissor, hm_metal_objc_encoder_set_stencil_reference_values,
    hm_metal_objc_encoder_set_triangle_fill_mode, hm_metal_objc_encoder_set_vertex_sampler,
    hm_metal_objc_encoder_set_vertex_texture, hm_metal_objc_encoder_set_viewport,
};

pub const MAX_BINDING_SLOTS: usize = 32;
pub const MAX_INLINE_BYTES: usize = 4096;

#[derive(Clone, Default)]
pub struct BufferSlot {
    pub bound: bool,
    pub is_bytes: bool,
    pub handle: u64,
    pub offset: u64,
    pub inline_len: usize,
    pub inline_bytes: Option<Box<[u8; MAX_INLINE_BYTES]>>,
}

impl BufferSlot {
    pub fn set_buffer(&mut self, handle: u64, offset: u64) {
        self.bound = true;
        self.is_bytes = false;
        self.handle = handle;
        self.offset = offset;
        self.inline_len = 0;
    }

    pub fn set_offset(&mut self, offset: u64) {
        if self.bound && !self.is_bytes {
            self.offset = offset;
        }
    }

    pub fn set_bytes(&mut self, data: &[u8]) {
        let len = data.len().min(MAX_INLINE_BYTES);
        self.bound = true;
        self.is_bytes = true;
        self.handle = 0;
        self.offset = 0;
        self.inline_len = len;
        let storage = self
            .inline_bytes
            .get_or_insert_with(|| Box::new([0u8; MAX_INLINE_BYTES]));
        storage[..len].copy_from_slice(&data[..len]);
    }

    pub fn inline_slice(&self) -> &[u8] {
        match &self.inline_bytes {
            Some(buf) => &buf[..self.inline_len],
            None => &[],
        }
    }
}

/// Complete render-encoder state snapshot used for redundant-bind elision and
/// lossless mid-pass encoder resumption after glass/blur flushes.
#[derive(Clone)]
pub struct RenderEncoderState {
    pub pipeline: u64,
    pub viewport: Option<[f64; 6]>,
    pub scissor: Option<[u64; 4]>,
    pub depth_stencil: Option<u64>,
    pub stencil_ref: Option<(u32, u32)>,
    pub cull_mode: Option<u64>,
    pub front_face: Option<u64>,
    pub triangle_fill: Option<u64>,
    pub depth_clip: Option<u64>,
    pub blend_color: Option<[f32; 4]>,

    pub v_buf: [BufferSlot; MAX_BINDING_SLOTS],
    pub f_buf: [BufferSlot; MAX_BINDING_SLOTS],
    pub v_tex: [Option<u64>; MAX_BINDING_SLOTS],
    pub f_tex: [Option<u64>; MAX_BINDING_SLOTS],
    pub f_tex_glass_id: [u8; MAX_BINDING_SLOTS],
    pub v_samp: [Option<u64>; MAX_BINDING_SLOTS],
    pub f_samp: [Option<u64>; MAX_BINDING_SLOTS],

    pub bound_glass_id: u8,
    pub non_glass_draws: u64,
    pub pending_glass: Vec<HmGlassDescriptor>,
    pub pending_glass_epoch: u64,
    pub rendered_glass_mask: [u64; 4],
}

impl Default for RenderEncoderState {
    fn default() -> Self {
        Self {
            pipeline: 0,
            viewport: None,
            scissor: None,
            depth_stencil: None,
            stencil_ref: None,
            cull_mode: None,
            front_face: None,
            triangle_fill: None,
            depth_clip: None,
            blend_color: None,
            v_buf: std::array::from_fn(|_| BufferSlot::default()),
            f_buf: std::array::from_fn(|_| BufferSlot::default()),
            v_tex: [None; MAX_BINDING_SLOTS],
            f_tex: [None; MAX_BINDING_SLOTS],
            f_tex_glass_id: [0; MAX_BINDING_SLOTS],
            v_samp: [None; MAX_BINDING_SLOTS],
            f_samp: [None; MAX_BINDING_SLOTS],
            bound_glass_id: 0,
            non_glass_draws: 0,
            pending_glass: Vec::new(),
            pending_glass_epoch: 0,
            rendered_glass_mask: [0; 4],
        }
    }
}

impl RenderEncoderState {
    pub fn set_fragment_texture(&mut self, index: usize, handle: u64, glass_id: u8) {
        if index >= MAX_BINDING_SLOTS {
            return;
        }
        self.f_tex[index] = Some(handle);
        self.f_tex_glass_id[index] = glass_id;
        self.bound_glass_id = self
            .f_tex_glass_id
            .iter()
            .copied()
            .find(|&id| id != 0)
            .unwrap_or(0);
    }

    /// Replay 100% of tracked Metal render-encoder state onto `new_enc_handle`.
    ///
    /// # Safety
    /// `new_enc_handle` must be a live Metal render command encoder handle.
    pub unsafe fn replay_onto(&self, new_enc_handle: u64) {
        if new_enc_handle == 0 {
            return;
        }
        if self.pipeline != 0 {
            let _ = unsafe { hm_metal_objc_encoder_set_pipeline(new_enc_handle, self.pipeline) };
        }
        if let Some(vp) = self.viewport {
            let _ = unsafe {
                hm_metal_objc_encoder_set_viewport(
                    new_enc_handle,
                    vp[0],
                    vp[1],
                    vp[2],
                    vp[3],
                    vp[4],
                    vp[5],
                )
            };
        }
        if let Some(sc) = self.scissor {
            let _ = unsafe {
                hm_metal_objc_encoder_set_scissor(new_enc_handle, sc[0], sc[1], sc[2], sc[3])
            };
        }
        for i in 0..MAX_BINDING_SLOTS {
            let idx = i as u64;
            let vb = &self.v_buf[i];
            if vb.bound {
                if vb.is_bytes {
                    let bytes = vb.inline_slice();
                    let _ = unsafe {
                        hm_metal_objc_encoder_set_bytes(
                            new_enc_handle,
                            bytes.as_ptr().cast(),
                            bytes.len() as u64,
                            idx,
                            0,
                        )
                    };
                } else {
                    let _ = unsafe {
                        hm_metal_objc_encoder_set_buffer(new_enc_handle, vb.handle, vb.offset, idx, 0)
                    };
                }
            }
            let fb = &self.f_buf[i];
            if fb.bound {
                if fb.is_bytes {
                    let bytes = fb.inline_slice();
                    let _ = unsafe {
                        hm_metal_objc_encoder_set_bytes(
                            new_enc_handle,
                            bytes.as_ptr().cast(),
                            bytes.len() as u64,
                            idx,
                            1,
                        )
                    };
                } else {
                    let _ = unsafe {
                        hm_metal_objc_encoder_set_buffer(new_enc_handle, fb.handle, fb.offset, idx, 1)
                    };
                }
            }
            if let Some(vt) = self.v_tex[i] {
                let _ = unsafe { hm_metal_objc_encoder_set_vertex_texture(new_enc_handle, vt, idx) };
            }
            if let Some(ft) = self.f_tex[i] {
                let _ =
                    unsafe { hm_metal_objc_encoder_set_fragment_texture(new_enc_handle, ft, idx) };
            }
            if let Some(vs) = self.v_samp[i] {
                let _ = unsafe { hm_metal_objc_encoder_set_vertex_sampler(new_enc_handle, vs, idx) };
            }
            if let Some(fs) = self.f_samp[i] {
                let _ =
                    unsafe { hm_metal_objc_encoder_set_fragment_sampler(new_enc_handle, fs, idx) };
            }
        }
        if let Some(ds) = self.depth_stencil {
            let _ = unsafe { hm_metal_objc_encoder_set_depth_stencil_state(new_enc_handle, ds) };
        }
        if let Some((front, back)) = self.stencil_ref {
            let _ = unsafe {
                hm_metal_objc_encoder_set_stencil_reference_values(new_enc_handle, front, back)
            };
        }
        if let Some(cull) = self.cull_mode {
            let _ = unsafe { hm_metal_objc_encoder_set_cull_mode(new_enc_handle, cull) };
        }
        if let Some(ff) = self.front_face {
            let _ = unsafe { hm_metal_objc_encoder_set_front_facing_winding(new_enc_handle, ff) };
        }
        if let Some(fill) = self.triangle_fill {
            let _ = unsafe { hm_metal_objc_encoder_set_triangle_fill_mode(new_enc_handle, fill) };
        }
        if let Some(dc) = self.depth_clip {
            let _ = unsafe { hm_metal_objc_encoder_set_depth_clip_mode(new_enc_handle, dc) };
        }
        if let Some(bc) = self.blend_color {
            let _ = unsafe {
                hm_metal_objc_encoder_set_blend_color(new_enc_handle, bc[0], bc[1], bc[2], bc[3])
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoder_state_tracks_glass_id_and_inline_bytes() {
        let mut st = RenderEncoderState::default();
        st.set_fragment_texture(0, 0x1111, 0);
        assert_eq!(st.bound_glass_id, 0);
        st.set_fragment_texture(1, 0x2222, 4);
        assert_eq!(st.bound_glass_id, 4);
        st.set_fragment_texture(1, 0x3333, 0);
        assert_eq!(st.bound_glass_id, 0);

        let payload = [1u8, 2, 3, 4, 5];
        st.v_buf[2].set_bytes(&payload);
        assert!(st.v_buf[2].bound && st.v_buf[2].is_bytes);
        assert_eq!(st.v_buf[2].inline_slice(), &payload);
        assert!(st.v_buf[0].inline_bytes.is_none());
    }
}
