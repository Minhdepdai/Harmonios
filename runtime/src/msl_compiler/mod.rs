//! Runtime Metal Shading Language (MSL) → LLVM AIR v2 Bitcode compiler.
//!
//! Compiles MSL source strings passed to `MTLDevice.newLibraryWithSource:options:error:`
//! into valid LLVM AIR v2 bitcode that `metal2vulkan::library::Library::from_air`
//! translates directly to SPIR-V 1.5 and Vulkan pipelines.

pub mod air_writer;
pub mod ast;
pub mod codegen;
pub mod lexer;
pub mod parser;

/// Compile Metal Shading Language (MSL) source code into LLVM AIR v2 bitcode bytes.
pub fn compile_msl_to_air(source: &str) -> Result<Vec<u8>, String> {
    let tokens = lexer::tokenize(source)?;
    let tu = parser::parse(&tokens)?;
    codegen::generate_air(&tu)
}

#[cfg(all(test, feature = "metal-renderer"))]
mod tests {
    use super::*;

    #[test]
    fn compiles_skia_style_vertex_and_textured_fragment_msl_to_valid_air() {
        let msl = r#"
#include <metal_stdlib>
#include <simd/simd.h>
using namespace metal;

struct Inputs {
    float2 inPosition [[attribute(0)]];
    half4 inColor [[attribute(1)]];
    float2 inTexCoord [[attribute(2)]];
};

struct Outputs {
    float4 sk_Position [[position]];
    half4 vcolor_Stage0 [[user(locn0)]];
    float2 vtex_Stage0 [[user(locn1)]];
};

struct Uniforms {
    float4 sk_RTAdjust;
    float3x3 uMatrix;
};

vertex Outputs vertexMain(Inputs _in [[stage_in]], constant Uniforms& _uniforms [[buffer(0)]]) {
    Outputs _out;
    float3 pos = _uniforms.uMatrix * float3(_in.inPosition, 1.0);
    _out.sk_Position = float4(pos.xy * _uniforms.sk_RTAdjust.xz + pos.zz * _uniforms.sk_RTAdjust.yw, 0.0, pos.z);
    _out.vcolor_Stage0 = _in.inColor;
    _out.vtex_Stage0 = _in.inTexCoord;
    return _out;
}

struct FragmentOutputs {
    half4 sk_FragColor [[color(0)]];
};

fragment FragmentOutputs fragmentMain(
    Outputs _in [[stage_in]],
    texture2d<half, access::sample> _tex [[texture(0)]],
    sampler _smp [[sampler(0)]]
) {
    FragmentOutputs _out;
    half4 texel = _tex.sample(_smp, _in.vtex_Stage0);
    half4 color = texel * _in.vcolor_Stage0;
    if (color.a <= 0.0h) {
        discard_fragment();
    }
    _out.sk_FragColor = clamp(color, 0.0h, 1.0h);
    return _out;
}
"#;
        let air = compile_msl_to_air(msl).expect("MSL compile must succeed");
        let lib = metal2vulkan::library::Library::from_air(&air)
            .expect("metal2vulkan must accept compiled AIR v2");
        let names: Vec<&str> = lib.functions().map(|f| f.name).collect();
        assert_eq!(names, vec!["vertexMain", "fragmentMain"]);

        // Full AIR -> SPIR-V 1.5 render pipeline compilation via metal2vulkan!
        let mut dev_desc =
            metal2vulkan::device::DeviceDescription::new(metal2vulkan::vk::ApiVersion::V1_2);
        dev_desc.limits.max_color_attachments = 8;
        dev_desc.limits.max_fragment_output_attachments = 8;
        dev_desc.limits.max_vertex_input_attributes = 16;
        dev_desc.limits.max_vertex_input_bindings = 16;
        dev_desc.limits.max_vertex_input_attribute_offset = 2048;
        dev_desc.limits.max_vertex_input_binding_stride = 2048;
        dev_desc.limits.max_vertex_output_components = 64;
        dev_desc.limits.max_fragment_input_components = 64;
        dev_desc.limits.max_bound_descriptor_sets = 4;
        dev_desc.limits.max_per_stage_descriptor_uniform_buffers = 16;
        dev_desc.limits.max_per_stage_descriptor_storage_buffers = 16;
        dev_desc.limits.max_per_stage_descriptor_sampled_images = 16;
        dev_desc.limits.max_per_stage_descriptor_samplers = 16;
        dev_desc.limits.max_descriptor_set_uniform_buffers = 32;
        dev_desc.limits.max_descriptor_set_storage_buffers = 32;
        dev_desc.limits.max_descriptor_set_sampled_images = 32;
        dev_desc.limits.max_descriptor_set_samplers = 32;
        dev_desc.limits.max_per_stage_resources = 64;
        dev_desc.limits.max_uniform_buffer_range = 65536;
        dev_desc.limits.max_storage_buffer_range = 1 << 27;
        dev_desc.limits.max_push_constants_size = 128;
        for fmt in [
            metal2vulkan::vk::Format::B8G8R8A8_UNORM,
            metal2vulkan::vk::Format::R8G8B8A8_UNORM,
            metal2vulkan::vk::Format::R32G32_SFLOAT,
            metal2vulkan::vk::Format::R16G16B16A16_SFLOAT,
        ] {
            let mut props = metal2vulkan::device::FormatProperties::default();
            props.optimal_tiling = metal2vulkan::vk::FormatFeatureFlags2::COLOR_ATTACHMENT
                | metal2vulkan::vk::FormatFeatureFlags2::COLOR_ATTACHMENT_BLEND
                | metal2vulkan::vk::FormatFeatureFlags2::SAMPLED_IMAGE
                | metal2vulkan::vk::FormatFeatureFlags2::SAMPLED_IMAGE_FILTER_LINEAR;
            props.buffer = metal2vulkan::vk::FormatFeatureFlags2::VERTEX_BUFFER;
            dev_desc.formats.formats.insert(fmt, props);
        }
        dev_desc.limits.max_push_constants_size = 128;
        dev_desc.features.insert(metal2vulkan::device::VkFeature::BufferDeviceAddress);
        dev_desc.features.insert(metal2vulkan::device::VkFeature::ShaderInt64);
        dev_desc.features.insert(metal2vulkan::device::VkFeature::RuntimeDescriptorArray);
        dev_desc.features.insert(metal2vulkan::device::VkFeature::ShaderSampledImageArrayDynamicIndexing);
        dev_desc.features.insert(metal2vulkan::device::VkFeature::ShaderSampledImageArrayNonUniformIndexing);
        dev_desc.features.insert(metal2vulkan::device::VkFeature::DescriptorBindingPartiallyBound);
        let device = metal2vulkan::device::Device::from_queries(dev_desc)
            .expect("baseline metal2vulkan device");
        let vfn = lib.function("vertexMain").expect("vertexMain");
        let ffn = lib.function("fragmentMain").expect("fragmentMain");
        let mut desc = metal2vulkan::pipeline::RenderPipelineDescriptor::new(
            metal2vulkan::pipeline::StageSource::Function(
                metal2vulkan::pipeline::FunctionDescriptor::new(vfn),
            ),
        );
        desc.fragment = Some(metal2vulkan::pipeline::StageSource::Function(
            metal2vulkan::pipeline::FunctionDescriptor::new(ffn),
        ));
        desc.color_attachments[0] = Some(metal2vulkan::pipeline::ColorAttachmentDescriptor::new(
            metal2vulkan::metal::PixelFormat::BGRA8Unorm,
        ));
        let mut vdesc = metal2vulkan::pipeline::VertexDescriptor::new();
        vdesc.layouts.insert(
            0,
            metal2vulkan::pipeline::VertexBufferLayoutDescriptor::new(Some(24)),
        );
        vdesc.attributes.insert(
            0,
            metal2vulkan::pipeline::VertexAttributeDescriptor::new(
                metal2vulkan::metal::VertexFormat::Float2,
                0,
                0,
            ),
        );
        vdesc.attributes.insert(
            1,
            metal2vulkan::pipeline::VertexAttributeDescriptor::new(
                metal2vulkan::metal::VertexFormat::Half4,
                8,
                0,
            ),
        );
        vdesc.attributes.insert(
            2,
            metal2vulkan::pipeline::VertexAttributeDescriptor::new(
                metal2vulkan::metal::VertexFormat::Float2,
                16,
                0,
            ),
        );
        desc.vertex_descriptor = Some(vdesc);
        let pipeline = device
            .compile_render_pipeline(&desc, &metal2vulkan::Budget::standard())
            .expect("metal2vulkan must compile Skia-style MSL vertex+fragment all the way to SPIR-V 1.5");
        assert_eq!(pipeline.stages.len(), 2);
        assert!(pipeline.stages[0].spirv.len() > 20);
        assert!(pipeline.stages[1].spirv.len() > 20);
        assert_eq!(pipeline.stages[0].spirv[0], 0x0723_0203); // SPIR-V magic
        assert_eq!(pipeline.stages[1].spirv[0], 0x0723_0203); // SPIR-V magic
    }

    #[test]
    fn compiles_loop_swizzle_and_math_builtins() {
        let msl = r#"
#include <metal_stdlib>
using namespace metal;

struct FragIn {
    float4 pos [[position]];
    float2 uv [[user(locn0)]];
};

fragment float4 fragLoop(FragIn _in [[stage_in]]) {
    float2 p = _in.uv;
    float acc = 0.0;
    for (int i = 0; i < 4; ++i) {
        acc += length(p) * 0.25;
        p.xy = p.yx * 0.5;
    }
    float t = smoothstep(0.0, 1.0, acc);
    return float4(mix(float3(0.0), float3(1.0, 0.5, 0.2), t), 1.0);
}
"#;
        let air = compile_msl_to_air(msl).expect("loop MSL compile must succeed");
        let lib = metal2vulkan::library::Library::from_air(&air)
            .expect("metal2vulkan must accept loop AIR v2");
        let names: Vec<&str> = lib.functions().map(|f| f.name).collect();
        assert_eq!(names, vec!["fragLoop"]);
    }

    #[test]
    fn compiles_device_buffer_indexed_vertex_id_probe_to_spirv() {
        let msl = r#"
#include <metal_stdlib>
using namespace metal;

struct VertexOut {
    float4 position [[position]];
    float4 color [[user(locn0)]];
};

vertex VertexOut colored_vertex(
    uint vid [[vertex_id]],
    const device float2* positions [[buffer(0)]],
    const device float4* colors [[buffer(1)]]
) {
    VertexOut out;
    float2 p = positions[vid];
    out.position = float4(p.x, p.y, 0.0, 1.0);
    out.color = colors[vid];
    return out;
}

fragment float4 colored_fragment(VertexOut in [[stage_in]]) {
    return in.color;
}
"#;
        let air = compile_msl_to_air(msl).expect("probe MSL compile must succeed");
        let lib = metal2vulkan::library::Library::from_air(&air)
            .expect("metal2vulkan must accept probe AIR");
        let mut dev_desc =
            metal2vulkan::device::DeviceDescription::new(metal2vulkan::vk::ApiVersion::V1_2);
        dev_desc.limits.max_color_attachments = 8;
        dev_desc.limits.max_fragment_output_attachments = 8;
        dev_desc.limits.max_vertex_output_components = 64;
        dev_desc.limits.max_fragment_input_components = 64;
        dev_desc.limits.max_bound_descriptor_sets = 4;
        dev_desc.limits.max_per_stage_descriptor_uniform_buffers = 16;
        dev_desc.limits.max_per_stage_descriptor_storage_buffers = 16;
        dev_desc.limits.max_descriptor_set_uniform_buffers = 32;
        dev_desc.limits.max_descriptor_set_storage_buffers = 32;
        dev_desc.limits.max_per_stage_resources = 64;
        dev_desc.limits.max_uniform_buffer_range = 65536;
        dev_desc.limits.max_storage_buffer_range = 1 << 27;
        dev_desc.limits.max_push_constants_size = 128;
        let mut props = metal2vulkan::device::FormatProperties::default();
        props.optimal_tiling = metal2vulkan::vk::FormatFeatureFlags2::COLOR_ATTACHMENT
            | metal2vulkan::vk::FormatFeatureFlags2::COLOR_ATTACHMENT_BLEND;
        dev_desc
            .formats
            .formats
            .insert(metal2vulkan::vk::Format::R8G8B8A8_UNORM, props);
        dev_desc.features.insert(metal2vulkan::device::VkFeature::BufferDeviceAddress);
        dev_desc.features.insert(metal2vulkan::device::VkFeature::ShaderInt64);
        dev_desc.features.insert(metal2vulkan::device::VkFeature::RuntimeDescriptorArray);
        dev_desc.features.insert(metal2vulkan::device::VkFeature::ShaderSampledImageArrayDynamicIndexing);
        dev_desc.features.insert(metal2vulkan::device::VkFeature::ShaderSampledImageArrayNonUniformIndexing);
        dev_desc.features.insert(metal2vulkan::device::VkFeature::DescriptorBindingPartiallyBound);
        let device = metal2vulkan::device::Device::from_queries(dev_desc)
            .expect("baseline device");
        let mut desc = metal2vulkan::pipeline::RenderPipelineDescriptor::new(
            metal2vulkan::pipeline::StageSource::Function(
                metal2vulkan::pipeline::FunctionDescriptor::new(
                    lib.function("colored_vertex").unwrap(),
                ),
            ),
        );
        desc.fragment = Some(metal2vulkan::pipeline::StageSource::Function(
            metal2vulkan::pipeline::FunctionDescriptor::new(
                lib.function("colored_fragment").unwrap(),
            ),
        ));
        desc.color_attachments[0] = Some(metal2vulkan::pipeline::ColorAttachmentDescriptor::new(
            metal2vulkan::metal::PixelFormat::RGBA8Unorm,
        ));
        let pipeline = device
            .compile_render_pipeline(&desc, &metal2vulkan::Budget::standard())
            .expect("probe MSL must compile all the way to SPIR-V 1.5");
        assert_eq!(pipeline.stages.len(), 2);
        assert_eq!(pipeline.stages[0].spirv[0], 0x0723_0203);
        assert_eq!(pipeline.stages[1].spirv[0], 0x0723_0203);
    }

    #[test]
    fn compiles_transpose_cross_sign_reflect_and_rint_builtins() {
        let msl = r#"
#include <metal_stdlib>
using namespace metal;

struct Uniforms {
    float4x4 mvp;
    float3 normal;
};

struct VOut {
    float4 pos [[position]];
    float3 dir;
};

vertex VOut vertMain(
    constant Uniforms& u [[buffer(0)]],
    uint vid [[vertex_id]]
) {
    VOut o;
    float4x4 mt = transpose(u.mvp);
    float3 c = cross(u.normal, float3(0.0, 1.0, 0.0));
    float3 r = reflect(c, u.normal);
    float3 s = sign(r);
    o.pos = mt * float4(rint(s.x), s.y, s.z, 1.0);
    o.dir = r;
    return o;
}
"#;
        let air = compile_msl_to_air(msl).expect("MSL builtins compile must succeed");
        let lib = metal2vulkan::library::Library::from_air(&air)
            .expect("metal2vulkan must accept AIR with transpose/cross/sign/reflect/rint");
        assert!(lib.function("vertMain").is_ok());
    }

    #[test]
    fn compiles_texturecube_and_exposes_vertex_attributes_and_buffer_reflection() {
        let msl = r#"
#include <metal_stdlib>
#include <simd/simd.h>
using namespace metal;

struct xlatMtlMain_in {
    float3 a_position [[attribute(0)]];
    float2 a_texcoord0 [[attribute(1)]];
};

struct xlatMtlMain_out {
    float4 gl_Position [[position]];
    float3 v_texcoord0 [[user(locn0)]];
};

struct VUniforms {
    float4x4 u_modelViewProj;
    float4 u_tint;
    float4 u_params[2];
};

vertex xlatMtlMain_out vertCube(
    xlatMtlMain_in in [[stage_in]],
    constant VUniforms& _mtl_u [[buffer(0)]]
) {
    xlatMtlMain_out out;
    out.gl_Position = _mtl_u.u_modelViewProj * float4(in.a_position, 1.0);
    out.v_texcoord0 = float3(in.a_texcoord0, 1.0) + _mtl_u.u_tint.xyz + _mtl_u.u_params[0].xyz;
    return out;
}

struct FragOut {
    float4 bgfx_FragData0 [[color(0)]];
};

fragment FragOut fragCube(
    xlatMtlMain_out in [[stage_in]],
    texturecube<float> s_texCube [[texture(0)]],
    sampler _mtlsmp_s_texCube [[sampler(0)]]
) {
    FragOut out;
    out.bgfx_FragData0 = s_texCube.sample(_mtlsmp_s_texCube, in.v_texcoord0, level(0.0));
    return out;
}
"#;
        let air = compile_msl_to_air(msl).expect("texturecube MSL compile must succeed");
        let lib = metal2vulkan::library::Library::from_air(&air)
            .expect("metal2vulkan must accept texturecube AIR");
        let vfn = lib.function("vertCube").expect("vertCube exists");
        let ffn = lib.function("fragCube").expect("fragCube exists");
        let props = vfn.properties(&metal2vulkan::Budget::standard()).expect("properties");
        let attrs = props.vertex_attributes().expect("vertex attributes present");
        assert_eq!(attrs.len(), 2);
        assert_eq!(attrs[0].attribute_index(), 0);
        assert_eq!(attrs[1].attribute_index(), 1);

        let mut rp = metal2vulkan::pipeline::RenderPipelineDescriptor::new(
            metal2vulkan::pipeline::StageSource::Function(
                metal2vulkan::pipeline::FunctionDescriptor::new(vfn),
            ),
        );
        rp.fragment = Some(metal2vulkan::pipeline::StageSource::Function(
            metal2vulkan::pipeline::FunctionDescriptor::new(ffn),
        ));
        let refl = rp.reflection(&metal2vulkan::Budget::standard()).expect("reflection");
        let vb = refl.vertex_bindings();
        let buf = vb.iter().find(|b| b.buffer().is_some()).expect("uniform buffer binding");
        let bi = buf.buffer().unwrap();
        assert_eq!(bi.buffer_data_size(), 64 + 16 + 32);
        let st = bi.buffer_struct_type().expect("buffer_struct_type present");
        assert_eq!(st.members().len(), 3);
        assert_eq!(st.members()[0].name(), "u_modelViewProj");
        assert_eq!(st.members()[0].offset(), 0);
        assert_eq!(st.members()[1].name(), "u_tint");
        assert_eq!(st.members()[1].offset(), 64);
        assert_eq!(st.members()[2].name(), "u_params");
        assert_eq!(st.members()[2].offset(), 80);
    }

    #[test]
    fn compiles_comma_for_step_switch_and_texture_queries_gather() {
        let msl = r#"
#include <metal_stdlib>
#include <simd/simd.h>
using namespace metal;

struct FragIn {
    float2 uv [[user(locn0)]];
};
struct FragOut {
    float4 color [[color(0)]];
};

fragment FragOut fragGameface(
    FragIn in [[stage_in]],
    texture2d<float> tex [[texture(0)]],
    sampler smp [[sampler(0)]]
) {
    FragOut out = {};
    uint2 dim = uint2(tex.get_width(), tex.get_height());
    float acc = 0.0;
    float tmp = 0.0;
    for (int i = 0, j = 0; i < 4; acc = tmp, j++, i++) {
        tmp = acc + float(i + j) / float(max(dim.x, 1u));
    }
    float4 g = tex.gather(smp, in.uv, int2(0), component::x);
    float4 res = float4(0.0);
    switch (int(dim.y & 3u)) {
        case 0:
            res = g;
            break;
        case 1:
        case 2:
            res = g * acc;
            break;
        default:
            res = float4(acc);
            break;
    }
    out.color = res;
    return out;
}
"#;
        let air = compile_msl_to_air(msl).expect("comma-for/switch/get_width/gather MSL must compile");
        let lib = metal2vulkan::library::Library::from_air(&air)
            .expect("metal2vulkan must accept AIR with switch/get_width/gather");
        assert!(lib.function("fragGameface").is_ok());
    }

    #[test]
    fn lexer_utf8_comments_and_parser_depth_limit() {
        let msl = r#"
#include <metal_stdlib>
using namespace metal;
// 中文注释不会破坏 UTF-8 切片
#define GAIN 2.5
fragment float4 fragUtf8() {
    /* 多行注释 🌟 */
    return float4(GAIN, 1.0, 0.0, 1.0);
}
"#;
        let air = compile_msl_to_air(msl).expect("UTF-8 comments and macros must compile");
        let lib = metal2vulkan::library::Library::from_air(&air)
            .expect("metal2vulkan must load UTF-8/macro shader");
        assert!(lib.function("fragUtf8").is_ok());

        // Deeply nested expressions must fail cleanly instead of overflowing the stack.
        let mut deep = String::from("#include <metal_stdlib>\nusing namespace metal;\nfragment float4 f() { return float4(");
        for _ in 0..160 {
            deep.push('(');
        }
        deep.push_str("1.0");
        for _ in 0..160 {
            deep.push(')');
        }
        deep.push_str("); }");
        let err = compile_msl_to_air(&deep).unwrap_err();
        assert!(err.contains("recursion limit"), "unexpected error: {err}");
    }

    #[test]
    fn f32_to_f16_bits_rounds_nearest_even_correctly() {
        // Exact 1.0 -> 0x3C00
        assert_eq!(codegen::f32_to_f16_bits(1.0), 0x3C00);
        // Tie to even upward: 1.0 + 1.5 * 2^-10 -> rounds to 1.0 + 2 * 2^-10 (0x3C02)
        let odd_tie = f32::from_bits(0x3F80_0000 | (1 << 13) | 0x1000);
        assert_eq!(codegen::f32_to_f16_bits(odd_tie), 0x3C02);
        // Tie to even downward: 1.0 + 0.5 * 2^-10 -> rounds to 1.0 (0x3C00)
        let even_tie = f32::from_bits(0x3F80_0000 | 0x1000);
        assert_eq!(codegen::f32_to_f16_bits(even_tie), 0x3C00);
        // Mantissa carry into exponent: 1.9999999 -> 2.0 (0x4000)
        let carry_exp = f32::from_bits(0x3FFF_FFFF);
        assert_eq!(codegen::f32_to_f16_bits(carry_exp), 0x4000);
        // Max finite f16 overflow via rounding: 65520.0 -> +Inf (0x7C00)
        assert_eq!(codegen::f32_to_f16_bits(65520.0), 0x7C00);
        // Max subnormal rounding to min normal: 0x0400
        let sub_to_norm = f32::from_bits(((127 - 15) << 23) | 0x007F_F000);
        assert_eq!(codegen::f32_to_f16_bits(sub_to_norm), 0x0400);
        // Halfway below smallest subnormal rounds to zero (even), strictly above rounds to 0x0001
        let half_sub = f32::from_bits((127 - 25) << 23);
        assert_eq!(codegen::f32_to_f16_bits(half_sub), 0x0000);
        let above_half_sub = f32::from_bits(((127 - 25) << 23) | 1);
        assert_eq!(codegen::f32_to_f16_bits(above_half_sub), 0x0001);
    }

    #[test]
    fn codegen_short_circuit_unsigned_clamp_ternary_and_single_eval() {
        let msl = r#"
#include <metal_stdlib>
using namespace metal;
struct Box { float4 v; };
fragment float4 fragControlFlow(constant uint *buf [[buffer(0)]]) {
    int i = 0;
    Box boxes[2];
    boxes[0].v = float4(1.0);
    boxes[1].v = float4(2.0);
    float side = boxes[i++].v.x;
    uint c = clamp(buf[0], 0x80000000u, 0xffffffffu);
    bool b = (buf[0] != 0u) && ((i++) > 0);
    float q = (c > 0u) ? (float)(i++) : side;
    return float4(side, (float)i, b ? q : 0.0, 1.0);
}
"#;
        let air = compile_msl_to_air(msl).expect("short-circuit/unsigned clamp/ternary must compile");
        let lib = metal2vulkan::library::Library::from_air(&air)
            .expect("metal2vulkan must load control-flow AIR");
        assert!(lib.function("fragControlFlow").is_ok());
    }

    #[test]
    #[ignore]
    fn sweep_external_msl_corpus() {
        let path = std::env::var("HM_MSL_SWEEP_FILE").expect("set HM_MSL_SWEEP_FILE");
        let data = std::fs::read(&path).expect("read corpus");
        let count = u32::from_le_bytes(data[0..4].try_into().unwrap()) as usize;
        let mut off = 4usize;
        let mut ok_air = 0usize;
        let mut ok_lib = 0usize;
        let mut air_errs: std::collections::BTreeMap<String, (usize, String)> = Default::default();
        let mut lib_errs: std::collections::BTreeMap<String, (usize, String)> = Default::default();
        for i in 0..count {
            let nlen = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize;
            let slen = u32::from_le_bytes(data[off + 4..off + 8].try_into().unwrap()) as usize;
            off += 8;
            let name = String::from_utf8_lossy(&data[off..off + nlen]).to_string();
            off += nlen;
            let src = std::str::from_utf8(&data[off..off + slen]).unwrap();
            off += slen;
            match compile_msl_to_air(src) {
                Ok(air) => {
                    ok_air += 1;
                    match metal2vulkan::library::Library::from_air(&air) {
                        Ok(_) => ok_lib += 1,
                        Err(e) => {
                            let key = e.to_string();
                            let entry = lib_errs.entry(key).or_insert((0, format!("{name}#{i} len={slen}")));
                            entry.0 += 1;
                        }
                    }
                }
                Err(e) => {
                    // Normalize token numbers for grouping
                    let key = if let Some(idx) = e.find(" at tok ") {
                        e[..idx].to_string()
                    } else {
                        e.clone()
                    };
                    let entry = air_errs.entry(key).or_insert((0, format!("{name}#{i} len={slen} ({e})")));
                    entry.0 += 1;
                }
            }
        }
        eprintln!("SWEEP total={count} ok_air={ok_air} ok_lib={ok_lib}");
        eprintln!("--- AIR COMPILE ERRORS ({}) ---", air_errs.len());
        let mut sorted: Vec<_> = air_errs.into_iter().collect();
        sorted.sort_by_key(|a| std::cmp::Reverse(a.1 .0));
        for (k, (c, sample)) in sorted {
            eprintln!("  [{c:4}] {k}  | sample: {sample}");
        }
        eprintln!("--- LIB LOAD ERRORS ({}) ---", lib_errs.len());
        let mut sorted2: Vec<_> = lib_errs.into_iter().collect();
        sorted2.sort_by_key(|a| std::cmp::Reverse(a.1 .0));
        for (k, (c, sample)) in sorted2 {
            eprintln!("  [{c:4}] {k}  | sample: {sample}");
        }
        assert_eq!(ok_lib, count, "some shaders failed");
    }
}
