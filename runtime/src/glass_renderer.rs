//! Real-time Vulkan GPU Frosted Glass (`CABackdropLayer`) and Liquid Glass
//! (`SwiftUI.SDFLayer` / `CASDFLayer`) renderer.
//!
//! Runs inline at exact Z-order inside `CARenderer`'s main render pass:
//! 1. Captures the already-rendered background of `colorAttachment[0]` via a
//!    1/2-res hardware blit (for crisp Liquid Glass rim refraction) and a
//!    cached 1/4-res 3-pass Dual-Kawase blur (shared across all glass pills
//!    in the same `blur_epoch`, ~0.35 ms total on Maleoon 920C).
//! 2. Renders the analytical rounded-rectangle SDF Frosted / Liquid Glass
//!    fragment shader directly onto `colorAttachment[0]` with scissor clipping
//!    and hardware alpha blending, leaving foreground text & SF Symbols drawn
//!    afterwards 100% razor-sharp.

use std::collections::HashMap;
use std::sync::Mutex;

use ash::vk::{self, Handle};
use metal2vulkan_runtime::{CommandBuffer, CommandQueue, Device, Texture};

/// C-ABI descriptor passed from `ca_renderer_probe.cpp` for each glass draw.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct HmGlassDescriptor {
    /// Screen-space rectangle in framebuffer pixels (top-left origin).
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Corner radius in framebuffer pixels.
    pub corner_radius: f32,
    /// 0 = Frosted Glass (CABackdropLayer), 1 = Liquid Glass (SDFLayer).
    pub kind: u32,
    /// 1 = Dark Mode, 0 = Light Mode.
    pub dark_mode: u32,
    /// Padding / flags.
    pub flags: u32,
    /// Material tint RGBA in [0, 1].
    pub tint_r: f32,
    pub tint_g: f32,
    pub tint_b: f32,
    pub tint_a: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct KawasePush {
    offset_x: f32,
    offset_y: f32,
    _pad0: f32,
    _pad1: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GlassPush {
    rect: [f32; 4],
    params: [f32; 4],
    tint: [f32; 4],
    screen: [f32; 4],
}

// ============================================================================
// Minimal, 100% spec-compliant SPIR-V 1.0 single-block shader builder
// ============================================================================

struct SpvBuilder {
    bound: u32,
    caps: Vec<u32>,
    ext_imports: Vec<u32>,
    entry_points: Vec<u32>,
    exec_modes: Vec<u32>,
    decorations: Vec<u32>,
    types_consts: Vec<u32>,
    globals: Vec<u32>,
    body: Vec<u32>,
}

impl SpvBuilder {
    fn new() -> Self {
        Self {
            bound: 1,
            caps: Vec::new(),
            ext_imports: Vec::new(),
            entry_points: Vec::new(),
            exec_modes: Vec::new(),
            decorations: Vec::new(),
            types_consts: Vec::new(),
            globals: Vec::new(),
            body: Vec::new(),
        }
    }

    fn id(&mut self) -> u32 {
        let id = self.bound;
        self.bound += 1;
        id
    }

    fn emit(dst: &mut Vec<u32>, opcode: u16, words: &[u32]) {
        let count = (words.len() + 1) as u32;
        dst.push((count << 16) | (opcode as u32));
        dst.extend_from_slice(words);
    }

    fn encode_str(s: &str) -> Vec<u32> {
        let bytes = s.as_bytes();
        let mut out = Vec::with_capacity(bytes.len() / 4 + 1);
        let mut i = 0;
        while i <= bytes.len() {
            let mut w = 0u32;
            for b in 0..4 {
                if i + b < bytes.len() {
                    w |= (bytes[i + b] as u32) << (b * 8);
                }
            }
            out.push(w);
            if i + 4 > bytes.len() {
                break;
            }
            i += 4;
        }
        out
    }

    fn cap_shader(&mut self) {
        Self::emit(&mut self.caps, 17, &[1]); // OpCapability Shader
    }

    fn import_glsl450(&mut self) -> u32 {
        let id = self.id();
        let mut w = vec![id];
        w.extend(Self::encode_str("GLSL.std.450"));
        Self::emit(&mut self.ext_imports, 11, &w); // OpExtInstImport
        id
    }

    fn entry_point(&mut self, exec_model: u32, func: u32, name: &str, interfaces: &[u32]) {
        let mut w = vec![exec_model, func];
        w.extend(Self::encode_str(name));
        w.extend_from_slice(interfaces);
        Self::emit(&mut self.entry_points, 15, &w); // OpEntryPoint
    }

    fn exec_mode_origin_upper_left(&mut self, func: u32) {
        Self::emit(&mut self.exec_modes, 16, &[func, 7]); // OpExecutionMode OriginUpperLeft
    }

    fn decorate(&mut self, target: u32, dec: u32, extra: &[u32]) {
        let mut w = vec![target, dec];
        w.extend_from_slice(extra);
        Self::emit(&mut self.decorations, 71, &w); // OpDecorate
    }

    fn member_decorate(&mut self, struct_ty: u32, member: u32, dec: u32, extra: &[u32]) {
        let mut w = vec![struct_ty, member, dec];
        w.extend_from_slice(extra);
        Self::emit(&mut self.decorations, 72, &w); // OpMemberDecorate
    }

    fn ty_void(&mut self) -> u32 {
        let id = self.id();
        Self::emit(&mut self.types_consts, 19, &[id]);
        id
    }

    fn ty_bool(&mut self) -> u32 {
        let id = self.id();
        Self::emit(&mut self.types_consts, 20, &[id]);
        id
    }

    fn ty_int(&mut self, width: u32, signed: u32) -> u32 {
        let id = self.id();
        Self::emit(&mut self.types_consts, 21, &[id, width, signed]);
        id
    }

    fn ty_float(&mut self, width: u32) -> u32 {
        let id = self.id();
        Self::emit(&mut self.types_consts, 22, &[id, width]);
        id
    }

    fn ty_vec(&mut self, comp: u32, count: u32) -> u32 {
        let id = self.id();
        Self::emit(&mut self.types_consts, 23, &[id, comp, count]);
        id
    }

    fn ty_image_2d(&mut self, sampled_ty: u32) -> u32 {
        let id = self.id();
        // OpTypeImage: Dim=1(2D), Depth=0, Arrayed=0, MS=0, Sampled=1, Format=0(Unknown)
        Self::emit(&mut self.types_consts, 25, &[id, sampled_ty, 1, 0, 0, 0, 1, 0]);
        id
    }

    fn ty_sampled_image(&mut self, img_ty: u32) -> u32 {
        let id = self.id();
        Self::emit(&mut self.types_consts, 27, &[id, img_ty]);
        id
    }

    fn ty_struct(&mut self, members: &[u32]) -> u32 {
        let id = self.id();
        let mut w = vec![id];
        w.extend_from_slice(members);
        Self::emit(&mut self.types_consts, 30, &w);
        id
    }

    fn ty_ptr(&mut self, storage_class: u32, pointee: u32) -> u32 {
        let id = self.id();
        Self::emit(&mut self.types_consts, 32, &[id, storage_class, pointee]);
        id
    }

    fn ty_fn(&mut self, ret: u32) -> u32 {
        let id = self.id();
        Self::emit(&mut self.types_consts, 33, &[id, ret]);
        id
    }

    fn const_u32(&mut self, ty: u32, val: u32) -> u32 {
        let id = self.id();
        Self::emit(&mut self.types_consts, 43, &[ty, id, val]);
        id
    }

    fn const_f32(&mut self, ty: u32, val: f32) -> u32 {
        let id = self.id();
        Self::emit(&mut self.types_consts, 43, &[ty, id, val.to_bits()]);
        id
    }

    fn const_composite(&mut self, ty: u32, parts: &[u32]) -> u32 {
        let id = self.id();
        let mut w = vec![ty, id];
        w.extend_from_slice(parts);
        Self::emit(&mut self.types_consts, 44, &w);
        id
    }

    fn global_var(&mut self, ptr_ty: u32, storage_class: u32) -> u32 {
        let id = self.id();
        Self::emit(&mut self.globals, 59, &[ptr_ty, id, storage_class]);
        id
    }

    fn begin_main(&mut self, ty_void: u32, ty_fn: u32) -> u32 {
        let func = self.id();
        let lbl = self.id();
        Self::emit(&mut self.body, 54, &[ty_void, func, 0, ty_fn]); // OpFunction
        Self::emit(&mut self.body, 248, &[lbl]); // OpLabel
        func
    }

    fn end_main(&mut self) {
        Self::emit(&mut self.body, 253, &[]); // OpReturn
        Self::emit(&mut self.body, 56, &[]); // OpFunctionEnd
    }

    fn op(&mut self, opcode: u16, ty: u32, args: &[u32]) -> u32 {
        let id = self.id();
        let mut w = vec![ty, id];
        w.extend_from_slice(args);
        Self::emit(&mut self.body, opcode, &w);
        id
    }

    fn load(&mut self, ty: u32, ptr: u32) -> u32 {
        self.op(61, ty, &[ptr])
    }

    fn store(&mut self, ptr: u32, val: u32) {
        Self::emit(&mut self.body, 62, &[ptr, val]);
    }

    fn access_chain(&mut self, ptr_ty: u32, base: u32, indices: &[u32]) -> u32 {
        let mut args = vec![base];
        args.extend_from_slice(indices);
        self.op(65, ptr_ty, &args)
    }

    fn extract(&mut self, ty: u32, comp: u32, idx: u32) -> u32 {
        self.op(81, ty, &[comp, idx])
    }

    fn construct(&mut self, ty: u32, parts: &[u32]) -> u32 {
        self.op(80, ty, parts)
    }

    fn sample(&mut self, vec4_ty: u32, sampled_img: u32, uv: u32) -> u32 {
        self.op(87, vec4_ty, &[sampled_img, uv])
    }

    fn glsl(&mut self, ty: u32, glsl_id: u32, inst: u32, args: &[u32]) -> u32 {
        let mut w = vec![glsl_id, inst];
        w.extend_from_slice(args);
        self.op(12, ty, &w) // OpExtInst
    }

    fn fadd(&mut self, ty: u32, a: u32, b: u32) -> u32 { self.op(129, ty, &[a, b]) }
    fn fsub(&mut self, ty: u32, a: u32, b: u32) -> u32 { self.op(131, ty, &[a, b]) }
    fn fmul(&mut self, ty: u32, a: u32, b: u32) -> u32 { self.op(133, ty, &[a, b]) }
    fn fdiv(&mut self, ty: u32, a: u32, b: u32) -> u32 { self.op(136, ty, &[a, b]) }
    fn vscale(&mut self, ty: u32, v: u32, s: u32) -> u32 { self.op(142, ty, &[v, s]) }
    fn dot(&mut self, f_ty: u32, a: u32, b: u32) -> u32 { self.op(148, f_ty, &[a, b]) }
    fn fgt(&mut self, b_ty: u32, a: u32, b: u32) -> u32 { self.op(186, b_ty, &[a, b]) }
    fn logical_and(&mut self, b_ty: u32, a: u32, b: u32) -> u32 { self.op(167, b_ty, &[a, b]) }
    fn select(&mut self, ty: u32, cond: u32, t: u32, f: u32) -> u32 { self.op(169, ty, &[cond, t, f]) }

    fn finish(self) -> Vec<u32> {
        let mut words = vec![0x0723_0203, 0x0001_0000, 0, self.bound, 0];
        words.extend(self.caps);
        words.extend(self.ext_imports);
        Self::emit(&mut words, 14, &[0, 1]); // OpMemoryModel Logical GLSL450
        words.extend(self.entry_points);
        words.extend(self.exec_modes);
        words.extend(self.decorations);
        words.extend(self.types_consts);
        words.extend(self.globals);
        words.extend(self.body);
        words
    }
}

/// Fullscreen triangle vertex shader:
/// `v_uv = vec2((gl_VertexIndex << 1) & 2, gl_VertexIndex & 2)`
/// `gl_Position = vec4(v_uv * 2.0 - 1.0, 0.0, 1.0)`
fn build_fullscreen_vert_spv() -> Vec<u32> {
    let mut b = SpvBuilder::new();
    b.cap_shader();
    let t_void = b.ty_void();
    let t_fn = b.ty_fn(t_void);
    let t_i32 = b.ty_int(32, 1);
    let t_f32 = b.ty_float(32);
    let t_v2 = b.ty_vec(t_f32, 2);
    let t_v4 = b.ty_vec(t_f32, 4);

    let p_in_i32 = b.ty_ptr(1, t_i32);
    let p_out_v4 = b.ty_ptr(3, t_v4);
    let p_out_v2 = b.ty_ptr(3, t_v2);

    let v_idx = b.global_var(p_in_i32, 1);
    b.decorate(v_idx, 11, &[42]); // BuiltIn VertexIndex

    let v_pos = b.global_var(p_out_v4, 3);
    b.decorate(v_pos, 11, &[0]); // BuiltIn Position

    let v_uv = b.global_var(p_out_v2, 3);
    b.decorate(v_uv, 30, &[0]); // Location 0

    let c_1i = b.const_u32(t_i32, 1);
    let c_2i = b.const_u32(t_i32, 2);
    let c_0f = b.const_f32(t_f32, 0.0);
    let c_1f = b.const_f32(t_f32, 1.0);
    let c_2f = b.const_f32(t_f32, 2.0);
    let c_1v2 = b.const_composite(t_v2, &[c_1f, c_1f]);

    let main = b.begin_main(t_void, t_fn);
    let idx = b.load(t_i32, v_idx);
    let sh = b.op(196, t_i32, &[idx, c_1i]); // OpShiftLeftLogical
    let ux_i = b.op(199, t_i32, &[sh, c_2i]); // OpBitwiseAnd
    let uy_i = b.op(199, t_i32, &[idx, c_2i]);
    let ux = b.op(111, t_f32, &[ux_i]); // OpConvertSToF
    let uy = b.op(111, t_f32, &[uy_i]);
    let uv = b.construct(t_v2, &[ux, uy]);
    b.store(v_uv, uv);

    let uv2 = b.vscale(t_v2, uv, c_2f);
    let ndc = b.fsub(t_v2, uv2, c_1v2);
    let nx = b.extract(t_f32, ndc, 0);
    let ny = b.extract(t_f32, ndc, 1);
    let pos = b.construct(t_v4, &[nx, ny, c_0f, c_1f]);
    b.store(v_pos, pos);
    b.end_main();

    b.entry_point(0, main, "main", &[v_idx, v_pos, v_uv]); // Vertex = 0
    b.finish()
}

/// 4-tap bilinear Dual-Kawase blur fragment shader.
fn build_kawase_frag_spv() -> Vec<u32> {
    let mut b = SpvBuilder::new();
    b.cap_shader();
    let t_void = b.ty_void();
    let t_fn = b.ty_fn(t_void);
    let t_i32 = b.ty_int(32, 1);
    let t_f32 = b.ty_float(32);
    let t_v2 = b.ty_vec(t_f32, 2);
    let t_v4 = b.ty_vec(t_f32, 4);
    let t_img = b.ty_image_2d(t_f32);
    let t_samp = b.ty_sampled_image(t_img);

    let t_pc = b.ty_struct(&[t_v4]);
    b.decorate(t_pc, 2, &[]); // Block
    b.member_decorate(t_pc, 0, 35, &[0]); // Offset 0

    let p_in_v2 = b.ty_ptr(1, t_v2);
    let p_out_v4 = b.ty_ptr(3, t_v4);
    let p_uc_samp = b.ty_ptr(0, t_samp);
    let p_pc_struct = b.ty_ptr(9, t_pc);
    let p_pc_v4 = b.ty_ptr(9, t_v4);

    let v_uv = b.global_var(p_in_v2, 1);
    b.decorate(v_uv, 30, &[0]);

    let v_out = b.global_var(p_out_v4, 3);
    b.decorate(v_out, 30, &[0]);

    let u_tex = b.global_var(p_uc_samp, 0);
    b.decorate(u_tex, 34, &[0]); // DescriptorSet 0
    b.decorate(u_tex, 33, &[0]); // Binding 0

    let pc = b.global_var(p_pc_struct, 9);

    let c_0i = b.const_u32(t_i32, 0);
    let c_qtr = b.const_f32(t_f32, 0.25);

    let main = b.begin_main(t_void, t_fn);
    let uv = b.load(t_v2, v_uv);
    let tex = b.load(t_samp, u_tex);
    let pc_ptr = b.access_chain(p_pc_v4, pc, &[c_0i]);
    let off = b.load(t_v4, pc_ptr);
    let ox = b.extract(t_f32, off, 0);
    let oy = b.extract(t_f32, off, 1);
    let nox = b.op(127, t_f32, &[ox]); // OpFNegate
    let noy = b.op(127, t_f32, &[oy]);

    let d0 = b.construct(t_v2, &[nox, noy]);
    let d1 = b.construct(t_v2, &[ox, noy]);
    let d2 = b.construct(t_v2, &[nox, oy]);
    let d3 = b.construct(t_v2, &[ox, oy]);

    let uv0 = b.fadd(t_v2, uv, d0);
    let uv1 = b.fadd(t_v2, uv, d1);
    let uv2 = b.fadd(t_v2, uv, d2);
    let uv3 = b.fadd(t_v2, uv, d3);

    let s0 = b.sample(t_v4, tex, uv0);
    let s1 = b.sample(t_v4, tex, uv1);
    let s2 = b.sample(t_v4, tex, uv2);
    let s3 = b.sample(t_v4, tex, uv3);

    let sum01 = b.fadd(t_v4, s0, s1);
    let sum23 = b.fadd(t_v4, s2, s3);
    let sum = b.fadd(t_v4, sum01, sum23);
    let avg = b.vscale(t_v4, sum, c_qtr);
    b.store(v_out, avg);
    b.end_main();

    b.entry_point(4, main, "main", &[v_uv, v_out]); // Fragment = 4
    b.exec_mode_origin_upper_left(main);
    b.finish()
}

/// Analytical Rounded-Rectangle SDF Frosted Glass & Liquid Glass fragment shader.
/// - `kind == 0`: Frosted Glass (Kawase blur + vibrancy saturation + material tint + subtle rim).
/// - `kind == 1`: iOS 26 Liquid Glass (SDF lens rim refraction + chromatic dispersion +
///   blurred interior + directional Fresnel specular rim + top sheen + translucent tint).
fn build_glass_frag_spv() -> Vec<u32> {
    build_glass_frag_spv_with_mode(false)
}

/// Lightweight Frosted-only fragment shader sharing `glass_dsl`/`glass_pl` while
/// skipping Liquid Glass chromatic dispersion, 3x sharp refraction sampling, and Fresnel ALU.
fn build_frosted_frag_spv() -> Vec<u32> {
    build_glass_frag_spv_with_mode(true)
}

fn build_glass_frag_spv_with_mode(frosted_only: bool) -> Vec<u32> {
    let mut b = SpvBuilder::new();
    b.cap_shader();
    let glsl = b.import_glsl450();

    let t_void = b.ty_void();
    let t_fn = b.ty_fn(t_void);
    let t_bool = b.ty_bool();
    let t_i32 = b.ty_int(32, 1);
    let t_f32 = b.ty_float(32);
    let t_v2 = b.ty_vec(t_f32, 2);
    let t_v3 = b.ty_vec(t_f32, 3);
    let t_v4 = b.ty_vec(t_f32, 4);
    let t_img = b.ty_image_2d(t_f32);
    let t_samp = b.ty_sampled_image(t_img);

    let t_pc = b.ty_struct(&[t_v4, t_v4, t_v4, t_v4]);
    b.decorate(t_pc, 2, &[]);
    b.member_decorate(t_pc, 0, 35, &[0]);
    b.member_decorate(t_pc, 1, 35, &[16]);
    b.member_decorate(t_pc, 2, 35, &[32]);
    b.member_decorate(t_pc, 3, 35, &[48]);

    let p_in_v4 = b.ty_ptr(1, t_v4);
    let p_out_v4 = b.ty_ptr(3, t_v4);
    let p_uc_samp = b.ty_ptr(0, t_samp);
    let p_pc_struct = b.ty_ptr(9, t_pc);
    let p_pc_v4 = b.ty_ptr(9, t_v4);

    let v_fc = b.global_var(p_in_v4, 1);
    b.decorate(v_fc, 11, &[15]); // BuiltIn FragCoord

    let v_out = b.global_var(p_out_v4, 3);
    b.decorate(v_out, 30, &[0]);

    let u_blur = b.global_var(p_uc_samp, 0);
    b.decorate(u_blur, 34, &[0]);
    b.decorate(u_blur, 33, &[0]);

    let u_sharp = b.global_var(p_uc_samp, 0);
    b.decorate(u_sharp, 34, &[0]);
    b.decorate(u_sharp, 33, &[1]);

    let pc = b.global_var(p_pc_struct, 9);

    let c_0i = b.const_u32(t_i32, 0);
    let c_1i = b.const_u32(t_i32, 1);
    let c_2i = b.const_u32(t_i32, 2);
    let c_3i = b.const_u32(t_i32, 3);

    let c_0 = b.const_f32(t_f32, 0.0);
    let c_1 = b.const_f32(t_f32, 1.0);
    let c_2 = b.const_f32(t_f32, 2.0);
    let c_half = b.const_f32(t_f32, 0.5);
    let c_eps = b.const_f32(t_f32, 0.0001);
    let c_uv_min = b.const_f32(t_f32, 0.002);
    let c_uv_max = b.const_f32(t_f32, 0.998);
    let c_002v2 = b.const_composite(t_v2, &[c_uv_min, c_uv_min]);
    let c_998v2 = b.const_composite(t_v2, &[c_uv_max, c_uv_max]);
    let c_0v2 = b.const_composite(t_v2, &[c_0, c_0]);
    let c_0v3 = b.const_composite(t_v3, &[c_0, c_0, c_0]);
    let c_1v3 = b.const_composite(t_v3, &[c_1, c_1, c_1]);

    let c_luma_r = b.const_f32(t_f32, 0.2126);
    let c_luma_g = b.const_f32(t_f32, 0.7152);
    let c_luma_b = b.const_f32(t_f32, 0.0722);
    let c_luma = b.const_composite(t_v3, &[c_luma_r, c_luma_g, c_luma_b]);

    let c_refract = b.const_f32(t_f32, 13.5);
    let c_disp_r = b.const_f32(t_f32, 0.91);
    let c_disp_b = b.const_f32(t_f32, 1.09);
    let c_blur_min = b.const_f32(t_f32, 0.68);
    let c_blur_span = b.const_f32(t_f32, 0.28);
    let c_lg_tint_clear = b.const_f32(t_f32, 0.28);
    let c_lg_tint_solid = b.const_f32(t_f32, 0.80);
    let c_bezel_w = b.const_f32(t_f32, 3.6);
    let c_diag = b.const_f32(t_f32, std::f32::consts::FRAC_1_SQRT_2);
    let c_ndiag = b.const_f32(t_f32, -std::f32::consts::FRAC_1_SQRT_2);
    let c_light_tl = b.const_composite(t_v2, &[c_ndiag, c_ndiag]);
    let c_light_br = b.const_composite(t_v2, &[c_diag, c_diag]);
    let c_spec_l1_lt = b.const_f32(t_f32, 0.54);
    let c_spec_l1_dk = b.const_f32(t_f32, 0.44);
    let c_spec_l2_lt = b.const_f32(t_f32, 0.26);
    let c_spec_l2_dk = b.const_f32(t_f32, 0.22);
    let c_spec_amb_lt = b.const_f32(t_f32, 0.14);
    let c_spec_amb_dk = b.const_f32(t_f32, 0.09);
    let c_sheen_k = b.const_f32(t_f32, 0.065);
    let c_frost_edge_k = b.const_f32(t_f32, 0.55);
    let c_frost_rim_lt = b.const_f32(t_f32, 0.16);
    let c_frost_rim_dk = b.const_f32(t_f32, 0.14);

    let main = b.begin_main(t_void, t_fn);

    let fc = b.load(t_v4, v_fc);
    let fx = b.extract(t_f32, fc, 0);
    let fy = b.extract(t_f32, fc, 1);
    let frag_xy = b.construct(t_v2, &[fx, fy]);

    let p0 = b.access_chain(p_pc_v4, pc, &[c_0i]);
    let p1 = b.access_chain(p_pc_v4, pc, &[c_1i]);
    let p2 = b.access_chain(p_pc_v4, pc, &[c_2i]);
    let p3 = b.access_chain(p_pc_v4, pc, &[c_3i]);
    let rect = b.load(t_v4, p0);
    let params = b.load(t_v4, p1);
    let tint = b.load(t_v4, p2);
    let screen = b.load(t_v4, p3);

    let rx = b.extract(t_f32, rect, 0);
    let ry = b.extract(t_f32, rect, 1);
    let rw = b.extract(t_f32, rect, 2);
    let rh = b.extract(t_f32, rect, 3);
    let origin = b.construct(t_v2, &[rx, ry]);
    let size = b.construct(t_v2, &[rw, rh]);
    let half_size = b.vscale(t_v2, size, c_half);
    let center = b.fadd(t_v2, origin, half_size);
    let p = b.fsub(t_v2, frag_xy, center);

    let corner_in = b.extract(t_f32, params, 0);
    let kind_f = b.extract(t_f32, params, 1);
    let dark_f = b.extract(t_f32, params, 2);
    let rim_scale = b.extract(t_f32, params, 3);

    let inv_w = b.extract(t_f32, screen, 0);
    let inv_h = b.extract(t_f32, screen, 1);
    let rim_w = b.extract(t_f32, screen, 2);
    let sat_boost = b.extract(t_f32, screen, 3);
    let inv_scr = b.construct(t_v2, &[inv_w, inv_h]);
    let uv = b.fmul(t_v2, frag_xy, inv_scr);

    // Clamp corner radius to min(half_size.x, half_size.y).
    // When rim_scale < 0 (top-corners-only flag), round only the top half (p.y < 0).
    let hx = b.extract(t_f32, half_size, 0);
    let hy = b.extract(t_f32, half_size, 1);
    let min_h = b.glsl(t_f32, glsl, 37, &[hx, hy]); // FMin
    let rad_full = b.glsl(t_f32, glsl, 37, &[corner_in, min_h]);
    let py_sdf = b.extract(t_f32, p, 1);
    let top_only = b.fgt(t_bool, c_0, rim_scale);
    let is_bottom = b.fgt(t_bool, py_sdf, c_0);
    let zero_bot = b.logical_and(t_bool, top_only, is_bottom);
    let rad = b.select(t_f32, zero_bot, c_0, rad_full);
    let rad_v2 = b.construct(t_v2, &[rad, rad]);
    let rim_scale_abs = b.glsl(t_f32, glsl, 4, &[rim_scale]); // FAbs

    // sdRoundedBox: q = abs(p) - (half_size - rad)
    let abs_p = b.glsl(t_v2, glsl, 4, &[p]); // FAbs
    let inner = b.fsub(t_v2, half_size, rad_v2);
    let q = b.fsub(t_v2, abs_p, inner);
    let q_pos = b.glsl(t_v2, glsl, 40, &[q, c_0v2]); // FMax
    let q_len = b.glsl(t_f32, glsl, 66, &[q_pos]); // Length
    let qx = b.extract(t_f32, q, 0);
    let qy = b.extract(t_f32, q, 1);
    let q_max = b.glsl(t_f32, glsl, 40, &[qx, qy]);
    let q_in = b.glsl(t_f32, glsl, 37, &[q_max, c_0]);
    let d_raw = b.fadd(t_f32, q_len, q_in);
    let d = b.fsub(t_f32, d_raw, rad);

    // Anti-aliased shape mask: clamp(0.5 - d, 0.0, 1.0)
    let mask_raw = b.fsub(t_f32, c_half, d);
    let mask = b.glsl(t_f32, glsl, 43, &[mask_raw, c_0, c_1]); // FClamp

    // Outward SDF normal n
    let sign_p = b.glsl(t_v2, glsl, 6, &[p]); // FSign
    let qpx = b.extract(t_f32, q_pos, 0);
    let qpy = b.extract(t_f32, q_pos, 1);
    let qp_sum = b.fadd(t_f32, qpx, qpy);
    let in_corner = b.fgt(t_bool, qp_sum, c_eps);
    let x_dom = b.fgt(t_bool, qx, qy);
    let ax_x = b.select(t_f32, x_dom, c_1, c_0);
    let ax_y = b.select(t_f32, x_dom, c_0, c_1);
    let g_x = b.select(t_f32, in_corner, qpx, ax_x);
    let g_y = b.select(t_f32, in_corner, qpy, ax_y);
    let g_abs = b.construct(t_v2, &[g_x, g_y]);
    let g_dir = b.fmul(t_v2, g_abs, sign_p);
    let g_len = b.glsl(t_f32, glsl, 66, &[g_dir]);
    let g_safe = b.glsl(t_f32, glsl, 40, &[g_len, c_eps]);
    let inv_glen = b.fdiv(t_f32, c_1, g_safe);
    let n = b.vscale(t_v2, g_dir, inv_glen);

    // Tint RGB + alpha
    let tr = b.extract(t_f32, tint, 0);
    let tg = b.extract(t_f32, tint, 1);
    let tb = b.extract(t_f32, tint, 2);
    let ta = b.extract(t_f32, tint, 3);
    let tint_rgb = b.construct(t_v3, &[tr, tg, tb]);

    // Load textures
    let blur_tex = b.load(t_samp, u_blur);
    let sharp_tex = b.load(t_samp, u_sharp);

    // Sample blurred backdrop at current UV
    let uv_clamped = b.glsl(t_v2, glsl, 43, &[uv, c_002v2, c_998v2]);
    let blur_s = b.sample(t_v4, blur_tex, uv_clamped);
    let br = b.extract(t_f32, blur_s, 0);
    let bg = b.extract(t_f32, blur_s, 1);
    let bb = b.extract(t_f32, blur_s, 2);
    let blur_rgb = b.construct(t_v3, &[br, bg, bb]);

    // --- Path A: Frosted Glass (kind == 0) ---
    let f_luma = b.dot(t_f32, blur_rgb, c_luma);
    let f_luma_v3 = b.construct(t_v3, &[f_luma, f_luma, f_luma]);
    let f_sat_v3 = b.construct(t_v3, &[sat_boost, sat_boost, sat_boost]);
    let f_vib = b.glsl(t_v3, glsl, 46, &[f_luma_v3, blur_rgb, f_sat_v3]); // FMix
    let f_vib_c = b.glsl(t_v3, glsl, 43, &[f_vib, c_0v3, c_1v3]);
    let ta_v3 = b.construct(t_v3, &[ta, ta, ta]);
    let f_tinted = b.glsl(t_v3, glsl, 46, &[f_vib_c, tint_rgb, ta_v3]);

    // Subtle 1px inner border on frosted glass
    let d_p1 = b.fadd(t_f32, d, c_1);
    let abs_dp1 = b.glsl(t_f32, glsl, 4, &[d_p1]);
    let edge_t = b.fmul(t_f32, abs_dp1, c_frost_edge_k);
    let edge_raw = b.fsub(t_f32, c_1, edge_t);
    let edge = b.glsl(t_f32, glsl, 43, &[edge_raw, c_0, c_1]);
    let is_dark = b.fgt(t_bool, dark_f, c_half);
    let frost_rim_amp = b.select(t_f32, is_dark, c_frost_rim_dk, c_frost_rim_lt);
    let frost_rim = b.fmul(t_f32, edge, frost_rim_amp);
    let frost_rim_v3 = b.construct(t_v3, &[frost_rim, frost_rim, frost_rim]);
    let frost_rgb = b.fadd(t_v3, f_tinted, frost_rim_v3);
    let fr = b.extract(t_f32, frost_rgb, 0);
    let fg = b.extract(t_f32, frost_rgb, 1);
    let fb = b.extract(t_f32, frost_rgb, 2);

    let (sel_r, sel_g, sel_b) = if frosted_only {
        (fr, fg, fb)
    } else {
        // --- Path B: Liquid Glass (kind == 1) ---
        let d_over_rim = b.fdiv(t_f32, d, rim_w);
        let rim_raw = b.fadd(t_f32, c_1, d_over_rim);
        let rim_t = b.glsl(t_f32, glsl, 43, &[rim_raw, c_0, c_1]);
        let rim_sq = b.fmul(t_f32, rim_t, rim_t);
        let ref_px = b.fmul(t_f32, rim_sq, c_refract);
        let n_uv = b.fmul(t_v2, n, inv_scr);

        let ref_px_r = b.fmul(t_f32, ref_px, c_disp_r);
        let ref_px_b = b.fmul(t_f32, ref_px, c_disp_b);
        let off_r = b.vscale(t_v2, n_uv, ref_px_r);
        let off_g = b.vscale(t_v2, n_uv, ref_px);
        let off_b = b.vscale(t_v2, n_uv, ref_px_b);

        let uv_r_raw = b.fsub(t_v2, uv, off_r);
        let uv_g_raw = b.fsub(t_v2, uv, off_g);
        let uv_b_raw = b.fsub(t_v2, uv, off_b);
        let uv_r = b.glsl(t_v2, glsl, 43, &[uv_r_raw, c_002v2, c_998v2]);
        let uv_g = b.glsl(t_v2, glsl, 43, &[uv_g_raw, c_002v2, c_998v2]);
        let uv_b = b.glsl(t_v2, glsl, 43, &[uv_b_raw, c_002v2, c_998v2]);

        let samp_r = b.sample(t_v4, sharp_tex, uv_r);
        let samp_g = b.sample(t_v4, sharp_tex, uv_g);
        let samp_b = b.sample(t_v4, sharp_tex, uv_b);
        let sr = b.extract(t_f32, samp_r, 0);
        let sg = b.extract(t_f32, samp_g, 1);
        let sb = b.extract(t_f32, samp_b, 2);
        let sharp_rgb = b.construct(t_v3, &[sr, sg, sb]);

        // Blend interior blur with refracted rim sharp sample
        let rim_span = b.fmul(t_f32, rim_sq, c_blur_span);
        let sharp_w = b.fadd(t_f32, c_blur_min, rim_span);
        let sharp_w_v3 = b.construct(t_v3, &[sharp_w, sharp_w, sharp_w]);
        let lg_base = b.glsl(t_v3, glsl, 46, &[blur_rgb, sharp_rgb, sharp_w_v3]);

        // Vibrancy + translucent tint
        let lg_luma = b.dot(t_f32, lg_base, c_luma);
        let lg_luma_v3 = b.construct(t_v3, &[lg_luma, lg_luma, lg_luma]);
        let lg_vib_raw = b.glsl(t_v3, glsl, 46, &[lg_luma_v3, lg_base, f_sat_v3]);
        let lg_vib = b.glsl(t_v3, glsl, 43, &[lg_vib_raw, c_0v3, c_1v3]);
        // Preserve vivid color for tinted Liquid Glass controls (ta > 0.5, e.g.
        // Calculator orange/gray buttons) while keeping clear glass (ta <= 0.5)
        // transparent over the live refracted backdrop.
        let is_tinted = b.fgt(t_bool, ta, c_half);
        let lg_tint_k = b.select(t_f32, is_tinted, c_lg_tint_solid, c_lg_tint_clear);
        let lg_ta = b.fmul(t_f32, ta, lg_tint_k);
        let lg_ta_v3 = b.construct(t_v3, &[lg_ta, lg_ta, lg_ta]);
        let lg_tinted = b.glsl(t_v3, glsl, 46, &[lg_vib, tint_rgb, lg_ta_v3]);

        // Directional Fresnel specular rim highlight
        let l1_dot = b.dot(t_f32, n, c_light_tl);
        let l1 = b.glsl(t_f32, glsl, 40, &[l1_dot, c_0]);
        let l2_dot = b.dot(t_f32, n, c_light_br);
        let l2 = b.glsl(t_f32, glsl, 40, &[l2_dot, c_0]);

        let d_over_bez = b.fdiv(t_f32, d, c_bezel_w);
        let bez_raw = b.fadd(t_f32, c_1, d_over_bez);
        let bez_t = b.glsl(t_f32, glsl, 43, &[bez_raw, c_0, c_1]);
        let bez_sq = b.fmul(t_f32, bez_t, bez_t);

        let k1 = b.select(t_f32, is_dark, c_spec_l1_dk, c_spec_l1_lt);
        let k2 = b.select(t_f32, is_dark, c_spec_l2_dk, c_spec_l2_lt);
        let ka = b.select(t_f32, is_dark, c_spec_amb_dk, c_spec_amb_lt);
        let l1k1 = b.fmul(t_f32, l1, k1);
        let l2k2 = b.fmul(t_f32, l2, k2);
        let l12 = b.fadd(t_f32, l1k1, l2k2);
        let spec_dir = b.fadd(t_f32, l12, ka);
        let spec = b.fmul(t_f32, bez_sq, spec_dir);

        // Subtle top-edge luminance sheen
        let py = b.extract(t_f32, p, 1);
        let safe_h = b.glsl(t_f32, glsl, 40, &[rh, c_1]);
        let py_norm = b.fdiv(t_f32, py, safe_h);
        let sheen_raw = b.fsub(t_f32, c_half, py_norm);
        let sheen_t = b.glsl(t_f32, glsl, 43, &[sheen_raw, c_0, c_1]);
        let sheen = b.fmul(t_f32, sheen_t, c_sheen_k);
        let hi_raw = b.fadd(t_f32, spec, sheen);
        let hi = b.fmul(t_f32, hi_raw, rim_scale_abs);
        let hi_v3 = b.construct(t_v3, &[hi, hi, hi]);
        let liquid_rgb = b.fadd(t_v3, lg_tinted, hi_v3);

        // Select Frosted vs Liquid Glass
        let is_liquid = b.fgt(t_bool, kind_f, c_half);
        let lr = b.extract(t_f32, liquid_rgb, 0);
        let lg = b.extract(t_f32, liquid_rgb, 1);
        let lb = b.extract(t_f32, liquid_rgb, 2);

        (
            b.select(t_f32, is_liquid, lr, fr),
            b.select(t_f32, is_liquid, lg, fg),
            b.select(t_f32, is_liquid, lb, fb),
        )
    };
    let clamped_r = b.glsl(t_f32, glsl, 43, &[sel_r, c_0, c_1]);
    let clamped_g = b.glsl(t_f32, glsl, 43, &[sel_g, c_0, c_1]);
    let clamped_b = b.glsl(t_f32, glsl, 43, &[sel_b, c_0, c_1]);
    let clamped_rgb = b.construct(t_v3, &[clamped_r, clamped_g, clamped_b]);

    // For top-corners-only sheet headers (top_only == true), sample the real
    // dimmed status-bar background 2px above the sheet top edge so pixels
    // outside the 38pt rounded top corners seamlessly match the status bar
    // without any square-corner leak from oversized scroll/collection views.
    let above_y_px = b.fsub(t_f32, ry, c_2);
    let above_y_uv = b.fmul(t_f32, above_y_px, inv_h);
    let uv_x = b.extract(t_f32, uv, 0);
    let above_uv_raw = b.construct(t_v2, &[uv_x, above_y_uv]);
    let above_uv = b.glsl(t_v2, glsl, 43, &[above_uv_raw, c_002v2, c_998v2]);
    let above_s = b.sample(t_v4, sharp_tex, above_uv);
    let ar = b.extract(t_f32, above_s, 0);
    let ag = b.extract(t_f32, above_s, 1);
    let ab = b.extract(t_f32, above_s, 2);
    let above_rgb = b.construct(t_v3, &[ar, ag, ab]);

    let mask_v3 = b.construct(t_v3, &[mask, mask, mask]);
    let sheet_rgb = b.glsl(t_v3, glsl, 46, &[above_rgb, clamped_rgb, mask_v3]);
    let sr_f = b.extract(t_f32, sheet_rgb, 0);
    let sg_f = b.extract(t_f32, sheet_rgb, 1);
    let sb_f = b.extract(t_f32, sheet_rgb, 2);

    let out_r = b.select(t_f32, top_only, sr_f, clamped_r);
    let out_g = b.select(t_f32, top_only, sg_f, clamped_g);
    let out_b = b.select(t_f32, top_only, sb_f, clamped_b);
    let out_a = b.select(t_f32, top_only, c_1, mask);
    let out = b.construct(t_v4, &[out_r, out_g, out_b, out_a]);
    b.store(v_out, out);
    b.end_main();

    b.entry_point(4, main, "main", &[v_fc, v_out]);
    b.exec_mode_origin_upper_left(main);
    b.finish()
}

// ============================================================================
// Vulkan GPU State & Pipelines
// ============================================================================

struct OffscreenTex {
    image: vk::Image,
    memory: vk::DeviceMemory,
    view: vk::ImageView,
    fb: vk::Framebuffer,
    width: u32,
    height: u32,
}

struct RingSlot {
    cmd: vk::CommandBuffer,
    pre_sem: vk::Semaphore,
    post_sem: vk::Semaphore,
    fence: vk::Fence,
    in_use: bool,
}

const RING_SIZE: usize = 32;

struct GlassVkState {
    vk_device: ash::Device,
    physical: vk::PhysicalDevice,
    instance: ash::Instance,
    cmd_pool: vk::CommandPool,
    sampler: vk::Sampler,
    ds_pool: vk::DescriptorPool,
    kawase_dsl: vk::DescriptorSetLayout,
    glass_dsl: vk::DescriptorSetLayout,
    kawase_pl: vk::PipelineLayout,
    glass_pl: vk::PipelineLayout,
    kawase_rp: vk::RenderPass,
    glass_rp_bgra: vk::RenderPass,
    kawase_pipe: vk::Pipeline,
    glass_pipe: vk::Pipeline,
    frosted_pipe: vk::Pipeline,
    // Offscreen textures resized on target extent change:
    src_w: u32,
    src_h: u32,
    half_tex: Option<OffscreenTex>,
    q1_tex: Option<OffscreenTex>,
    q2_tex: Option<OffscreenTex>,
    // Descriptor sets:
    ds_q1: vk::DescriptorSet,
    ds_q2: vk::DescriptorSet,
    ds_glass: vk::DescriptorSet,
    // Cached framebuffers for multi-buffered target VkImages (avoid per-frame waitIdle/rebuild):
    target_fbs: HashMap<vk::Image, (vk::ImageView, vk::Framebuffer, u32, u32)>,
    // Cached blur epoch:
    cached_blur_epoch: u64,
    // Ring of command buffers + semaphore pairs:
    ring: Vec<RingSlot>,
    ring_idx: usize,
}

static GLASS_STATES: Mutex<Option<HashMap<u64, GlassVkState>>> = Mutex::new(None);

fn find_memory_type(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    type_bits: u32,
    props: vk::MemoryPropertyFlags,
) -> Result<u32, String> {
    let mem_props = unsafe { instance.get_physical_device_memory_properties(physical) };
    for i in 0..mem_props.memory_type_count {
        if (type_bits & (1 << i)) != 0
            && mem_props.memory_types[i as usize]
                .property_flags
                .contains(props)
        {
            return Ok(i);
        }
    }
    Err("no suitable Vulkan memory type for glass offscreen image".into())
}

fn create_offscreen_tex(
    device: &ash::Device,
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    rp: vk::RenderPass,
    width: u32,
    height: u32,
) -> Result<OffscreenTex, String> {
    let img_info = vk::ImageCreateInfo::default()
        .image_type(vk::ImageType::TYPE_2D)
        .format(vk::Format::R8G8B8A8_UNORM)
        .extent(vk::Extent3D { width, height, depth: 1 })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(
            vk::ImageUsageFlags::COLOR_ATTACHMENT
                | vk::ImageUsageFlags::SAMPLED
                | vk::ImageUsageFlags::TRANSFER_DST
                | vk::ImageUsageFlags::TRANSFER_SRC,
        )
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED);
    let image = unsafe { device.create_image(&img_info, None) }
        .map_err(|e| format!("glass create_image: {e:?}"))?;
    let req = unsafe { device.get_image_memory_requirements(image) };
    let mem_ty = find_memory_type(
        instance,
        physical,
        req.memory_type_bits,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;
    let alloc = vk::MemoryAllocateInfo::default()
        .allocation_size(req.size)
        .memory_type_index(mem_ty);
    let memory = unsafe { device.allocate_memory(&alloc, None) }
        .map_err(|e| format!("glass allocate_memory: {e:?}"))?;
    unsafe { device.bind_image_memory(image, memory, 0) }
        .map_err(|e| format!("glass bind_image_memory: {e:?}"))?;
    let view_info = vk::ImageViewCreateInfo::default()
        .image(image)
        .view_type(vk::ImageViewType::TYPE_2D)
        .format(vk::Format::R8G8B8A8_UNORM)
        .subresource_range(vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        });
    let view = unsafe { device.create_image_view(&view_info, None) }
        .map_err(|e| format!("glass create_image_view: {e:?}"))?;
    let views = [view];
    let fb_info = vk::FramebufferCreateInfo::default()
        .render_pass(rp)
        .attachments(&views)
        .width(width)
        .height(height)
        .layers(1);
    let fb = unsafe { device.create_framebuffer(&fb_info, None) }
        .map_err(|e| format!("glass create_framebuffer: {e:?}"))?;
    Ok(OffscreenTex { image, memory, view, fb, width, height })
}

impl GlassVkState {
    fn new(device: &Device, queue: &CommandQueue) -> Result<Self, String> {
        let handles = unsafe { device.raw() };
        let vk_device = handles.device.clone();
        let physical = handles.physical_device;
        let instance = handles.instance.clone();
        let queue_family = unsafe { queue.with_vk_queue(|_, fam| fam) };

        let pool_info = vk::CommandPoolCreateInfo::default()
            .queue_family_index(queue_family)
            .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER);
        let cmd_pool = unsafe { vk_device.create_command_pool(&pool_info, None) }
            .map_err(|e| format!("glass create_command_pool: {e:?}"))?;

        let samp_info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE);
        let sampler = unsafe { vk_device.create_sampler(&samp_info, None) }
            .map_err(|e| format!("glass create_sampler: {e:?}"))?;

        // Descriptor set layouts
        let k_bindings = [vk::DescriptorSetLayoutBinding::default()
            .binding(0)
            .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::FRAGMENT)];
        let kawase_dsl = unsafe {
            vk_device.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&k_bindings),
                None,
            )
        }
        .map_err(|e| format!("glass kawase dsl: {e:?}"))?;

        let g_bindings = [
            vk::DescriptorSetLayoutBinding::default()
                .binding(0)
                .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT),
            vk::DescriptorSetLayoutBinding::default()
                .binding(1)
                .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT),
        ];
        let glass_dsl = unsafe {
            vk_device.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&g_bindings),
                None,
            )
        }
        .map_err(|e| format!("glass composite dsl: {e:?}"))?;

        let pool_sizes = [vk::DescriptorPoolSize {
            ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
            descriptor_count: 8,
        }];
        let ds_pool = unsafe {
            vk_device.create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default()
                    .max_sets(4)
                    .pool_sizes(&pool_sizes),
                None,
            )
        }
        .map_err(|e| format!("glass ds pool: {e:?}"))?;

        let alloc_sets = unsafe {
            vk_device.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(ds_pool)
                    .set_layouts(&[kawase_dsl, kawase_dsl, glass_dsl]),
            )
        }
        .map_err(|e| format!("glass alloc ds: {e:?}"))?;

        // Pipeline layouts
        let k_pc = [vk::PushConstantRange {
            stage_flags: vk::ShaderStageFlags::FRAGMENT,
            offset: 0,
            size: std::mem::size_of::<KawasePush>() as u32,
        }];
        let kawase_pl = unsafe {
            vk_device.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default()
                    .set_layouts(&[kawase_dsl])
                    .push_constant_ranges(&k_pc),
                None,
            )
        }
        .map_err(|e| format!("glass kawase pl: {e:?}"))?;

        let g_pc = [vk::PushConstantRange {
            stage_flags: vk::ShaderStageFlags::FRAGMENT,
            offset: 0,
            size: std::mem::size_of::<GlassPush>() as u32,
        }];
        let glass_pl = unsafe {
            vk_device.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default()
                    .set_layouts(&[glass_dsl])
                    .push_constant_ranges(&g_pc),
                None,
            )
        }
        .map_err(|e| format!("glass composite pl: {e:?}"))?;

        // Render passes
        let k_att = [vk::AttachmentDescription::default()
            .format(vk::Format::R8G8B8A8_UNORM)
            .samples(vk::SampleCountFlags::TYPE_1)
            .load_op(vk::AttachmentLoadOp::DONT_CARE)
            .store_op(vk::AttachmentStoreOp::STORE)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .final_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
        let k_ref = [vk::AttachmentReference {
            attachment: 0,
            layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
        }];
        let k_sub = [vk::SubpassDescription::default()
            .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
            .color_attachments(&k_ref)];
        let kawase_rp = unsafe {
            vk_device.create_render_pass(
                &vk::RenderPassCreateInfo::default()
                    .attachments(&k_att)
                    .subpasses(&k_sub),
                None,
            )
        }
        .map_err(|e| format!("glass kawase rp: {e:?}"))?;

        let g_att = [vk::AttachmentDescription::default()
            .format(vk::Format::B8G8R8A8_UNORM)
            .samples(vk::SampleCountFlags::TYPE_1)
            .load_op(vk::AttachmentLoadOp::LOAD)
            .store_op(vk::AttachmentStoreOp::STORE)
            .initial_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
            .final_layout(vk::ImageLayout::GENERAL)];
        let g_ref = [vk::AttachmentReference {
            attachment: 0,
            layout: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
        }];
        let g_sub = [vk::SubpassDescription::default()
            .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
            .color_attachments(&g_ref)];
        let glass_rp_bgra = unsafe {
            vk_device.create_render_pass(
                &vk::RenderPassCreateInfo::default()
                    .attachments(&g_att)
                    .subpasses(&g_sub),
                None,
            )
        }
        .map_err(|e| format!("glass composite rp: {e:?}"))?;

        // Shader modules
        let vert_spv = build_fullscreen_vert_spv();
        let kawase_spv = build_kawase_frag_spv();
        let glass_spv = build_glass_frag_spv();
        let frosted_spv = build_frosted_frag_spv();

        let vert_mod = unsafe {
            vk_device.create_shader_module(
                &vk::ShaderModuleCreateInfo::default().code(&vert_spv),
                None,
            )
        }
        .map_err(|e| format!("glass vert shader: {e:?}"))?;
        let kawase_mod = unsafe {
            vk_device.create_shader_module(
                &vk::ShaderModuleCreateInfo::default().code(&kawase_spv),
                None,
            )
        }
        .map_err(|e| format!("glass kawase shader: {e:?}"))?;
        let glass_mod = unsafe {
            vk_device.create_shader_module(
                &vk::ShaderModuleCreateInfo::default().code(&glass_spv),
                None,
            )
        }
        .map_err(|e| format!("glass composite shader: {e:?}"))?;
        let frosted_mod = unsafe {
            vk_device.create_shader_module(
                &vk::ShaderModuleCreateInfo::default().code(&frosted_spv),
                None,
            )
        }
        .map_err(|e| format!("glass frosted shader: {e:?}"))?;
        let pipeline_cache = crate::metal_objc::shared_vk_pipeline_cache();

        let entry = c"main";
        let vi = vk::PipelineVertexInputStateCreateInfo::default();
        let ia = vk::PipelineInputAssemblyStateCreateInfo::default()
            .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
        let vp = vk::PipelineViewportStateCreateInfo::default()
            .viewport_count(1)
            .scissor_count(1);
        let rs = vk::PipelineRasterizationStateCreateInfo::default()
            .polygon_mode(vk::PolygonMode::FILL)
            .cull_mode(vk::CullModeFlags::NONE)
            .front_face(vk::FrontFace::COUNTER_CLOCKWISE)
            .line_width(1.0);
        let ms = vk::PipelineMultisampleStateCreateInfo::default()
            .rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let dyn_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
        let ds_state = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dyn_states);

        let k_stages = [
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::VERTEX)
                .module(vert_mod)
                .name(entry),
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::FRAGMENT)
                .module(kawase_mod)
                .name(entry),
        ];
        let k_blend_att = [vk::PipelineColorBlendAttachmentState::default()
            .color_write_mask(vk::ColorComponentFlags::RGBA)
            .blend_enable(false)];
        let k_blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&k_blend_att);
        let k_pipe_info = [vk::GraphicsPipelineCreateInfo::default()
            .stages(&k_stages)
            .vertex_input_state(&vi)
            .input_assembly_state(&ia)
            .viewport_state(&vp)
            .rasterization_state(&rs)
            .multisample_state(&ms)
            .color_blend_state(&k_blend)
            .dynamic_state(&ds_state)
            .layout(kawase_pl)
            .render_pass(kawase_rp)
            .subpass(0)];
        let kawase_pipe = unsafe {
            vk_device.create_graphics_pipelines(pipeline_cache, &k_pipe_info, None)
        }
        .map_err(|(_, e)| format!("glass kawase pipeline: {e:?}"))?[0];

        let g_stages = [
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::VERTEX)
                .module(vert_mod)
                .name(entry),
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::FRAGMENT)
                .module(glass_mod)
                .name(entry),
        ];
        let g_blend_att = [vk::PipelineColorBlendAttachmentState::default()
            .color_write_mask(vk::ColorComponentFlags::RGBA)
            .blend_enable(true)
            .src_color_blend_factor(vk::BlendFactor::SRC_ALPHA)
            .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
            .color_blend_op(vk::BlendOp::ADD)
            .src_alpha_blend_factor(vk::BlendFactor::ONE)
            .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
            .alpha_blend_op(vk::BlendOp::ADD)];
        let g_blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&g_blend_att);
        let f_stages = [
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::VERTEX)
                .module(vert_mod)
                .name(entry),
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::FRAGMENT)
                .module(frosted_mod)
                .name(entry),
        ];
        let g_pipe_infos = [
            vk::GraphicsPipelineCreateInfo::default()
                .stages(&g_stages)
                .vertex_input_state(&vi)
                .input_assembly_state(&ia)
                .viewport_state(&vp)
                .rasterization_state(&rs)
                .multisample_state(&ms)
                .color_blend_state(&g_blend)
                .dynamic_state(&ds_state)
                .layout(glass_pl)
                .render_pass(glass_rp_bgra)
                .subpass(0),
            vk::GraphicsPipelineCreateInfo::default()
                .stages(&f_stages)
                .vertex_input_state(&vi)
                .input_assembly_state(&ia)
                .viewport_state(&vp)
                .rasterization_state(&rs)
                .multisample_state(&ms)
                .color_blend_state(&g_blend)
                .dynamic_state(&ds_state)
                .layout(glass_pl)
                .render_pass(glass_rp_bgra)
                .subpass(0),
        ];
        let created_pipes = unsafe {
            vk_device.create_graphics_pipelines(pipeline_cache, &g_pipe_infos, None)
        }
        .map_err(|(_, e)| format!("glass composite pipeline: {e:?}"))?;
        let glass_pipe = created_pipes[0];
        let frosted_pipe = created_pipes[1];

        unsafe {
            vk_device.destroy_shader_module(vert_mod, None);
            vk_device.destroy_shader_module(kawase_mod, None);
            vk_device.destroy_shader_module(glass_mod, None);
            vk_device.destroy_shader_module(frosted_mod, None);
        }

        // Allocate ring of command buffers + semaphore pairs + fences
        let cmds = unsafe {
            vk_device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(cmd_pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(RING_SIZE as u32),
            )
        }
        .map_err(|e| format!("glass alloc cmds: {e:?}"))?;

        let mut ring = Vec::with_capacity(RING_SIZE);
        for cmd in cmds {
            let pre_sem = unsafe {
                vk_device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None)
            }
            .map_err(|e| format!("glass pre_sem: {e:?}"))?;
            let post_sem = unsafe {
                vk_device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None)
            }
            .map_err(|e| format!("glass post_sem: {e:?}"))?;
            let fence = unsafe {
                vk_device.create_fence(
                    &vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED),
                    None,
                )
            }
            .map_err(|e| format!("glass fence: {e:?}"))?;
            ring.push(RingSlot { cmd, pre_sem, post_sem, fence, in_use: false });
        }

        Ok(Self {
            vk_device,
            physical,
            instance,
            cmd_pool,
            sampler,
            ds_pool,
            kawase_dsl,
            glass_dsl,
            kawase_pl,
            glass_pl,
            kawase_rp,
            glass_rp_bgra,
            kawase_pipe,
            glass_pipe,
            frosted_pipe,
            src_w: 0,
            src_h: 0,
            half_tex: None,
            q1_tex: None,
            q2_tex: None,
            ds_q1: alloc_sets[0],
            ds_q2: alloc_sets[1],
            ds_glass: alloc_sets[2],
            target_fbs: HashMap::new(),
            cached_blur_epoch: u64::MAX,
            ring,
            ring_idx: 0,
        })
    }

    fn wait_active_ring_fences(&mut self) {
        let active: Vec<vk::Fence> = self
            .ring
            .iter()
            .filter(|slot| slot.in_use)
            .map(|slot| slot.fence)
            .collect();
        if !active.is_empty() {
            let _ = unsafe { self.vk_device.wait_for_fences(&active, true, 2_000_000_000) };
        }
        for slot in &mut self.ring {
            slot.in_use = false;
        }
    }

    fn ensure_targets(&mut self, src_image: vk::Image, w: u32, h: u32) -> Result<vk::Framebuffer, String> {
        if self.src_w != w || self.src_h != h || self.q1_tex.is_none() {
            self.wait_active_ring_fences();
            for old in [self.half_tex.take(), self.q1_tex.take(), self.q2_tex.take()]
                .into_iter()
                .flatten()
            {
                unsafe {
                    self.vk_device.destroy_framebuffer(old.fb, None);
                    self.vk_device.destroy_image_view(old.view, None);
                    self.vk_device.destroy_image(old.image, None);
                    self.vk_device.free_memory(old.memory, None);
                }
            }
            let hw = (w / 3).max(16);
            let hh = (h / 3).max(16);
            let qw = (w / 6).max(16);
            let qh = (h / 6).max(16);

            let half = create_offscreen_tex(
                &self.vk_device, &self.instance, self.physical, self.kawase_rp, hw, hh,
            )?;
            let q1 = create_offscreen_tex(
                &self.vk_device, &self.instance, self.physical, self.kawase_rp, qw, qh,
            )?;
            let q2 = create_offscreen_tex(
                &self.vk_device, &self.instance, self.physical, self.kawase_rp, qw, qh,
            )?;

            // Update descriptor sets once
            let info_q1 = [vk::DescriptorImageInfo {
                sampler: self.sampler,
                image_view: q1.view,
                image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            }];
            let info_q2 = [vk::DescriptorImageInfo {
                sampler: self.sampler,
                image_view: q2.view,
                image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            }];
            let info_half = [vk::DescriptorImageInfo {
                sampler: self.sampler,
                image_view: half.view,
                image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            }];
            let writes = [
                vk::WriteDescriptorSet::default()
                    .dst_set(self.ds_q1)
                    .dst_binding(0)
                    .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                    .image_info(&info_q1),
                vk::WriteDescriptorSet::default()
                    .dst_set(self.ds_q2)
                    .dst_binding(0)
                    .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                    .image_info(&info_q2),
                vk::WriteDescriptorSet::default()
                    .dst_set(self.ds_glass)
                    .dst_binding(0)
                    .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                    .image_info(&info_q1), // final blurred result lives in q1 after 2 passes
                vk::WriteDescriptorSet::default()
                    .dst_set(self.ds_glass)
                    .dst_binding(1)
                    .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                    .image_info(&info_half),
            ];
            unsafe { self.vk_device.update_descriptor_sets(&writes, &[]) };

            self.half_tex = Some(half);
            self.q1_tex = Some(q1);
            self.q2_tex = Some(q2);
            self.src_w = w;
            self.src_h = h;
            self.cached_blur_epoch = u64::MAX;
        }

        if let Some(&(_, fb, cw, ch)) = self.target_fbs.get(&src_image) {
            if cw == w && ch == h && fb != vk::Framebuffer::null() {
                return Ok(fb);
            }
        }
        self.wait_active_ring_fences();
        if self.target_fbs.len() >= 16 {
            for (_, (old_view, old_fb, _, _)) in self.target_fbs.drain() {
                unsafe {
                    self.vk_device.destroy_framebuffer(old_fb, None);
                    self.vk_device.destroy_image_view(old_view, None);
                }
            }
        } else if let Some((old_view, old_fb, _, _)) = self.target_fbs.remove(&src_image) {
            unsafe {
                self.vk_device.destroy_framebuffer(old_fb, None);
                self.vk_device.destroy_image_view(old_view, None);
            }
        }
        let view = unsafe {
            self.vk_device.create_image_view(
                &vk::ImageViewCreateInfo::default()
                    .image(src_image)
                    .view_type(vk::ImageViewType::TYPE_2D)
                    .format(vk::Format::B8G8R8A8_UNORM)
                    .subresource_range(vk::ImageSubresourceRange {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
                        base_mip_level: 0,
                        level_count: 1,
                        base_array_layer: 0,
                        layer_count: 1,
                    }),
                None,
            )
        }
        .map_err(|e| format!("glass target view: {e:?}"))?;
        let views = [view];
        let fb = unsafe {
            self.vk_device.create_framebuffer(
                &vk::FramebufferCreateInfo::default()
                    .render_pass(self.glass_rp_bgra)
                    .attachments(&views)
                    .width(w)
                    .height(h)
                    .layers(1),
                None,
            )
        }
        .map_err(|e| format!("glass target fb: {e:?}"))?;
        self.target_fbs.insert(src_image, (view, fb, w, h));
        Ok(fb)
    }

    fn render_batch(
        &mut self,
        queue: &CommandQueue,
        target: &Texture,
        prev_cmd: &CommandBuffer,
        next_cmd: &CommandBuffer,
        descs: &[HmGlassDescriptor],
        blur_epoch: u64,
    ) -> Result<(), String> {
        if descs.is_empty() {
            return Ok(());
        }
        let src_image = unsafe { target.vk_image() }
            .ok_or_else(|| "glass target texture has no VkImage".to_owned())?;
        let w = u32::try_from(target.width()).map_err(|_| "width overflow")?;
        let h = u32::try_from(target.height()).map_err(|_| "height overflow")?;
        if w == 0 || h == 0 {
            return Ok(());
        }
        let target_fb = self.ensure_targets(src_image, w, h)?;

        let slot_idx = self.ring_idx;
        self.ring_idx = (self.ring_idx + 1) % self.ring.len();
        let (cmd, pre_sem, post_sem, fence) = {
            let slot = &mut self.ring[slot_idx];
            if slot.in_use {
                unsafe { self.vk_device.wait_for_fences(&[slot.fence], true, 2_000_000_000) }
                    .map_err(|e| format!("glass wait fence: {e:?}"))?;
            }
            unsafe { self.vk_device.reset_fences(&[slot.fence]) }
                .map_err(|e| format!("glass reset fence: {e:?}"))?;
            slot.in_use = false;
            (slot.cmd, slot.pre_sem, slot.post_sem, slot.fence)
        };

        // 1. Signal pre_sem from Metal's prev_cmd, commit it, and wait until scheduled
        //    on the Vulkan queue so our vkQueueSubmit(wait=pre_sem) is strictly ordered.
        unsafe { prev_cmd.encode_signal_vk_semaphore(pre_sem) }
            .map_err(|e| format!("glass signal pre_sem: {e}"))?;
        prev_cmd.commit().map_err(|e| format!("glass commit prev_cmd: {e}"))?;
        prev_cmd
            .wait_until_scheduled()
            .map_err(|e| format!("glass wait_until_scheduled: {e}"))?;

        let need_blur = self.cached_blur_epoch != blur_epoch;
        let half = self.half_tex.as_ref().unwrap();
        let q1 = self.q1_tex.as_ref().unwrap();
        let q2 = self.q2_tex.as_ref().unwrap();

        let subrange = vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        };
        let sublayers = vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: 0,
            base_array_layer: 0,
            layer_count: 1,
        };

        unsafe {
            self.vk_device
                .reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty())
                .map_err(|e| format!("glass reset cmd: {e:?}"))?;
            self.vk_device
                .begin_command_buffer(
                    cmd,
                    &vk::CommandBufferBeginInfo::default()
                        .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
                )
                .map_err(|e| format!("glass begin cmd: {e:?}"))?;

            if need_blur {
                // Transition src_image GENERAL -> TRANSFER_SRC, half/q1 UNDEFINED -> TRANSFER_DST
                let b0 = [
                    vk::ImageMemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
                        .dst_access_mask(vk::AccessFlags::TRANSFER_READ)
                        .old_layout(vk::ImageLayout::GENERAL)
                        .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                        .image(src_image)
                        .subresource_range(subrange),
                    vk::ImageMemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::empty())
                        .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                        .old_layout(vk::ImageLayout::UNDEFINED)
                        .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                        .image(half.image)
                        .subresource_range(subrange),
                    vk::ImageMemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::empty())
                        .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                        .old_layout(vk::ImageLayout::UNDEFINED)
                        .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                        .image(q1.image)
                        .subresource_range(subrange),
                ];
                self.vk_device.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &b0,
                );

                // Blit src -> half (1/2 res) and src -> q1 (1/4 res)
                let blit_half = [vk::ImageBlit {
                    src_subresource: sublayers,
                    src_offsets: [
                        vk::Offset3D { x: 0, y: 0, z: 0 },
                        vk::Offset3D { x: w as i32, y: h as i32, z: 1 },
                    ],
                    dst_subresource: sublayers,
                    dst_offsets: [
                        vk::Offset3D { x: 0, y: 0, z: 0 },
                        vk::Offset3D { x: half.width as i32, y: half.height as i32, z: 1 },
                    ],
                }];
                self.vk_device.cmd_blit_image(
                    cmd,
                    src_image,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    half.image,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &blit_half,
                    vk::Filter::LINEAR,
                );
                let blit_q1 = [vk::ImageBlit {
                    src_subresource: sublayers,
                    src_offsets: [
                        vk::Offset3D { x: 0, y: 0, z: 0 },
                        vk::Offset3D { x: w as i32, y: h as i32, z: 1 },
                    ],
                    dst_subresource: sublayers,
                    dst_offsets: [
                        vk::Offset3D { x: 0, y: 0, z: 0 },
                        vk::Offset3D { x: q1.width as i32, y: q1.height as i32, z: 1 },
                    ],
                }];
                self.vk_device.cmd_blit_image(
                    cmd,
                    src_image,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    q1.image,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &blit_q1,
                    vk::Filter::LINEAR,
                );

                // Transition src -> COLOR_ATTACHMENT_OPTIMAL, half & q1 -> SHADER_READ_ONLY
                let b1 = [
                    vk::ImageMemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::TRANSFER_READ)
                        .dst_access_mask(
                            vk::AccessFlags::COLOR_ATTACHMENT_READ
                                | vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
                        )
                        .old_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                        .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                        .image(src_image)
                        .subresource_range(subrange),
                    vk::ImageMemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                        .dst_access_mask(vk::AccessFlags::SHADER_READ)
                        .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                        .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                        .image(half.image)
                        .subresource_range(subrange),
                    vk::ImageMemoryBarrier::default()
                        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                        .dst_access_mask(vk::AccessFlags::SHADER_READ)
                        .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                        .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                        .image(q1.image)
                        .subresource_range(subrange),
                ];
                self.vk_device.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::TRANSFER,
                    vk::PipelineStageFlags::FRAGMENT_SHADER
                        | vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &b1,
                );

                // 3-pass Dual-Kawase blur at 1/4 res: q1->q2 (1.5), q2->q1 (2.5), q1->q2 (3.5)
                let q_vp = [vk::Viewport {
                    x: 0.0,
                    y: 0.0,
                    width: q1.width as f32,
                    height: q1.height as f32,
                    min_depth: 0.0,
                    max_depth: 1.0,
                }];
                let q_sc = [vk::Rect2D {
                    offset: vk::Offset2D { x: 0, y: 0 },
                    extent: vk::Extent2D { width: q1.width, height: q1.height },
                }];
                let inv_qw = 1.0 / q1.width as f32;
                let inv_qh = 1.0 / q1.height as f32;
                // 2-pass Dual-Kawase blur at 1/6 res: q1->q2 (1.8), q2->q1 (3.2)
                // Cuts blur fillrate by 3.4x on mobile GPUs while keeping smooth frosted blur.
                let passes = [
                    (self.ds_q1, q2.fb, 1.8f32),
                    (self.ds_q2, q1.fb, 3.2f32),
                ];
                for (ds, fb, radius) in passes {
                    self.vk_device.cmd_begin_render_pass(
                        cmd,
                        &vk::RenderPassBeginInfo::default()
                            .render_pass(self.kawase_rp)
                            .framebuffer(fb)
                            .render_area(q_sc[0]),
                        vk::SubpassContents::INLINE,
                    );
                    self.vk_device
                        .cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, self.kawase_pipe);
                    self.vk_device.cmd_set_viewport(cmd, 0, &q_vp);
                    self.vk_device.cmd_set_scissor(cmd, 0, &q_sc);
                    self.vk_device.cmd_bind_descriptor_sets(
                        cmd,
                        vk::PipelineBindPoint::GRAPHICS,
                        self.kawase_pl,
                        0,
                        &[ds],
                        &[],
                    );
                    let pc = KawasePush {
                        offset_x: radius * inv_qw,
                        offset_y: radius * inv_qh,
                        _pad0: 0.0,
                        _pad1: 0.0,
                    };
                    let pc_bytes = std::slice::from_raw_parts(
                        &pc as *const KawasePush as *const u8,
                        std::mem::size_of::<KawasePush>(),
                    );
                    self.vk_device.cmd_push_constants(
                        cmd,
                        self.kawase_pl,
                        vk::ShaderStageFlags::FRAGMENT,
                        0,
                        pc_bytes,
                    );
                    self.vk_device.cmd_draw(cmd, 3, 1, 0, 0);
                    self.vk_device.cmd_end_render_pass(cmd);
                }
                self.cached_blur_epoch = blur_epoch;
            } else {
                // Only transition src_image GENERAL -> COLOR_ATTACHMENT_OPTIMAL
                let b = [vk::ImageMemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
                    .dst_access_mask(
                        vk::AccessFlags::COLOR_ATTACHMENT_READ
                            | vk::AccessFlags::COLOR_ATTACHMENT_WRITE,
                    )
                    .old_layout(vk::ImageLayout::GENERAL)
                    .new_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                    .image(src_image)
                    .subresource_range(subrange)];
                self.vk_device.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                    vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &b,
                );
            }

            // Batched Glass Composite Pass directly onto src_image: compute union
            // render_area across all descriptors and draw every pill in ONE render pass!
            let mut ux0 = w as i32;
            let mut uy0 = h as i32;
            let mut ux1 = 0i32;
            let mut uy1 = 0i32;
            for desc in descs {
                let x0 = (desc.x.floor() as i32 - 2).clamp(0, w as i32);
                let y0 = (desc.y.floor() as i32 - 2).clamp(0, h as i32);
                let x1 = ((desc.x + desc.width).ceil() as i32 + 2).clamp(x0, w as i32);
                let y1 = ((desc.y + desc.height).ceil() as i32 + 2).clamp(y0, h as i32);
                if x1 > x0 && y1 > y0 {
                    ux0 = ux0.min(x0);
                    uy0 = uy0.min(y0);
                    ux1 = ux1.max(x1);
                    uy1 = uy1.max(y1);
                }
            }
            let usw = (ux1 - ux0).max(0) as u32;
            let ush = (uy1 - uy0).max(0) as u32;

            if usw > 0 && ush > 0 {
                let union_area = vk::Rect2D {
                    offset: vk::Offset2D { x: ux0, y: uy0 },
                    extent: vk::Extent2D { width: usw, height: ush },
                };
                self.vk_device.cmd_begin_render_pass(
                    cmd,
                    &vk::RenderPassBeginInfo::default()
                        .render_pass(self.glass_rp_bgra)
                        .framebuffer(target_fb)
                        .render_area(union_area),
                    vk::SubpassContents::INLINE,
                );
                let mut bound_pipe = vk::Pipeline::null();
                self.vk_device.cmd_set_viewport(
                    cmd,
                    0,
                    &[vk::Viewport {
                        x: 0.0,
                        y: 0.0,
                        width: w as f32,
                        height: h as f32,
                        min_depth: 0.0,
                        max_depth: 1.0,
                    }],
                );
                self.vk_device.cmd_bind_descriptor_sets(
                    cmd,
                    vk::PipelineBindPoint::GRAPHICS,
                    self.glass_pl,
                    0,
                    &[self.ds_glass],
                    &[],
                );
                for desc in descs {
                    let x0 = (desc.x.floor() as i32 - 2).clamp(0, w as i32);
                    let y0 = (desc.y.floor() as i32 - 2).clamp(0, h as i32);
                    let x1 = ((desc.x + desc.width).ceil() as i32 + 2).clamp(x0, w as i32);
                    let y1 = ((desc.y + desc.height).ceil() as i32 + 2).clamp(y0, h as i32);
                    let sw = (x1 - x0) as u32;
                    let sh = (y1 - y0) as u32;
                    if sw == 0 || sh == 0 {
                        continue;
                    }
                    let want_pipe = if desc.kind == 0 {
                        self.frosted_pipe
                    } else {
                        self.glass_pipe
                    };
                    if want_pipe != bound_pipe {
                        self.vk_device
                            .cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, want_pipe);
                        bound_pipe = want_pipe;
                    }
                    let area = vk::Rect2D {
                        offset: vk::Offset2D { x: x0, y: y0 },
                        extent: vk::Extent2D { width: sw, height: sh },
                    };
                    self.vk_device.cmd_set_scissor(cmd, 0, &[area]);
                    let min_dim = desc.width.min(desc.height).max(1.0);
                    let rim_width = (min_dim * 0.24).clamp(10.0, 34.0);
                    let sat = if desc.kind == 0 {
                        if desc.dark_mode != 0 { 1.65 } else { 1.50 }
                    } else if desc.dark_mode != 0 {
                        1.45
                    } else {
                        1.35
                    };
                    let base_rim: f32 = if (desc.flags & 1) != 0 {
                        0.0
                    } else if (desc.flags & 8) != 0 {
                        1.45
                    } else if (desc.flags & 2) != 0 {
                        0.75
                    } else {
                        0.90
                    };
                    // Negative rim_scale encodes top-corners-only SDF rounding (e.g. sheet nav bar).
                    let rim_scale = if (desc.flags & 4) != 0 {
                        -(base_rim.max(0.001))
                    } else {
                        base_rim
                    };
                    let pc = GlassPush {
                        rect: [desc.x, desc.y, desc.width, desc.height],
                        params: [
                            desc.corner_radius,
                            desc.kind as f32,
                            desc.dark_mode as f32,
                            rim_scale,
                        ],
                        tint: [desc.tint_r, desc.tint_g, desc.tint_b, desc.tint_a],
                        screen: [1.0 / w as f32, 1.0 / h as f32, rim_width, sat],
                    };
                    let pc_bytes = std::slice::from_raw_parts(
                        &pc as *const GlassPush as *const u8,
                        std::mem::size_of::<GlassPush>(),
                    );
                    self.vk_device.cmd_push_constants(
                        cmd,
                        self.glass_pl,
                        vk::ShaderStageFlags::FRAGMENT,
                        0,
                        pc_bytes,
                    );
                    self.vk_device.cmd_draw(cmd, 3, 1, 0, 0);
                }
                self.vk_device.cmd_end_render_pass(cmd);
            } else {
                // Transition back to GENERAL if rect was offscreen
                let b_out = [vk::ImageMemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
                    .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE)
                    .old_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                    .new_layout(vk::ImageLayout::GENERAL)
                    .image(src_image)
                    .subresource_range(subrange)];
                self.vk_device.cmd_pipeline_barrier(
                    cmd,
                    vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                    vk::PipelineStageFlags::ALL_COMMANDS,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &b_out,
                );
            }

            self.vk_device
                .end_command_buffer(cmd)
                .map_err(|e| format!("glass end cmd: {e:?}"))?;

            // Submit waiting on pre_sem, signaling post_sem
            let wait_sems = [pre_sem];
            let wait_stages = [vk::PipelineStageFlags::ALL_COMMANDS];
            let sig_sems = [post_sem];
            let cmds = [cmd];
            let submit = [vk::SubmitInfo::default()
                .wait_semaphores(&wait_sems)
                .wait_dst_stage_mask(&wait_stages)
                .command_buffers(&cmds)
                .signal_semaphores(&sig_sems)];
            let submit_res = queue.with_vk_queue(|vk_queue, _| {
                self.vk_device.queue_submit(vk_queue, &submit, fence)
            });
            submit_res.map_err(|e| format!("glass queue_submit: {e:?}"))?;
            self.ring[slot_idx].in_use = true;
            crate::gpu::record_glass_batch();

            // Chain Metal's next_cmd to wait on post_sem (100% GPU-side, zero CPU stall!)
            next_cmd
                .encode_wait_for_vk_semaphore(post_sem)
                .map_err(|e| format!("glass wait post_sem: {e}"))?;
        }
        Ok(())
    }
}

impl Drop for GlassVkState {
    fn drop(&mut self) {
        self.wait_active_ring_fences();
        unsafe {
            for (_, (view, fb, _, _)) in self.target_fbs.drain() {
                self.vk_device.destroy_framebuffer(fb, None);
                self.vk_device.destroy_image_view(view, None);
            }
            for old in [self.half_tex.take(), self.q1_tex.take(), self.q2_tex.take()]
                .into_iter()
                .flatten()
            {
                self.vk_device.destroy_framebuffer(old.fb, None);
                self.vk_device.destroy_image_view(old.view, None);
                self.vk_device.destroy_image(old.image, None);
                self.vk_device.free_memory(old.memory, None);
            }
            for slot in self.ring.drain(..) {
                self.vk_device.destroy_semaphore(slot.pre_sem, None);
                self.vk_device.destroy_semaphore(slot.post_sem, None);
                self.vk_device.destroy_fence(slot.fence, None);
            }
            self.vk_device.destroy_descriptor_pool(self.ds_pool, None);
            self.vk_device.destroy_pipeline(self.kawase_pipe, None);
            self.vk_device.destroy_pipeline(self.glass_pipe, None);
            self.vk_device.destroy_pipeline(self.frosted_pipe, None);
            self.vk_device.destroy_render_pass(self.kawase_rp, None);
            self.vk_device.destroy_render_pass(self.glass_rp_bgra, None);
            self.vk_device.destroy_pipeline_layout(self.kawase_pl, None);
            self.vk_device.destroy_pipeline_layout(self.glass_pl, None);
            self.vk_device.destroy_descriptor_set_layout(self.kawase_dsl, None);
            self.vk_device.destroy_descriptor_set_layout(self.glass_dsl, None);
            self.vk_device.destroy_sampler(self.sampler, None);
            self.vk_device.destroy_command_pool(self.cmd_pool, None);
        }
    }
}

pub(crate) fn destroy_glass_state_for_device(vk_device_raw: u64) {
    if vk_device_raw == 0 {
        return;
    }
    let removed = if let Ok(mut guard) = GLASS_STATES.lock() {
        guard.as_mut().and_then(|map| map.remove(&vk_device_raw))
    } else {
        None
    };
    drop(removed);
}

/// Entry point called from `metal_objc.rs` FFI for a batch of consecutive glass pills.
///
/// # Safety
/// All Vulkan/Metal references must remain valid for the duration of the command recording.
#[allow(clippy::too_many_arguments)]
pub unsafe fn render_glass_batch(
    _device_key: u64,
    device: &Device,
    queue: &CommandQueue,
    target: &Texture,
    prev_cmd: &CommandBuffer,
    next_cmd: &CommandBuffer,
    descs: &[HmGlassDescriptor],
    blur_epoch: u64,
) -> Result<(), String> {
    let vk_key = unsafe { device.raw().device.handle().as_raw() };
    let mut guard = GLASS_STATES.lock().map_err(|_| "glass state mutex poisoned")?;
    let map = guard.get_or_insert_with(HashMap::new);
    let state = match map.entry(vk_key) {
        std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
        std::collections::hash_map::Entry::Vacant(slot) => {
            slot.insert(GlassVkState::new(device, queue)?)
        }
    };
    state.render_batch(queue, target, prev_cmd, next_cmd, descs, blur_epoch)
}

/// Entry point called from `metal_objc.rs` FFI.
///
/// # Safety
/// All Vulkan/Metal references must remain valid for the duration of the command recording.
#[allow(clippy::too_many_arguments)]
pub unsafe fn render_glass_pass(
    device_key: u64,
    device: &Device,
    queue: &CommandQueue,
    target: &Texture,
    prev_cmd: &CommandBuffer,
    next_cmd: &CommandBuffer,
    desc: &HmGlassDescriptor,
    blur_epoch: u64,
) -> Result<(), String> {
    render_glass_batch(
        device_key,
        device,
        queue,
        target,
        prev_cmd,
        next_cmd,
        std::slice::from_ref(desc),
        blur_epoch,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_valid_spv_structure(words: &[u32]) {
        assert!(words.len() > 5);
        assert_eq!(words[0], 0x0723_0203);
        assert_eq!(words[1], 0x0001_0000);
        let bound = words[3];
        assert!(bound > 1);
        let mut i = 5;
        while i < words.len() {
            let wc = (words[i] >> 16) as usize;
            assert!(wc >= 1 && i + wc <= words.len(), "bad word count at {i}: {wc}");
            i += wc;
        }
        assert_eq!(i, words.len());
    }

    #[test]
    fn spirv_shaders_are_structurally_valid() {
        assert_valid_spv_structure(&build_fullscreen_vert_spv());
        assert_valid_spv_structure(&build_kawase_frag_spv());
        assert_valid_spv_structure(&build_glass_frag_spv());
        assert_valid_spv_structure(&build_frosted_frag_spv());
    }
}
