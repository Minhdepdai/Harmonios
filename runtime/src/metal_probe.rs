//! Offscreen Metal-to-Vulkan feasibility probe using the upstream owned fixture.
//! No guest framework or application pixels are synthesized: the only output is
//! the command buffer's real readback and a per-texel comparison.

use metal2vulkan::metal::{PixelFormat, PrimitiveType, TextureUsage};
use metal2vulkan::pipeline::{ColorAttachmentDescriptor, RenderPipelineDescriptor, StageSource};
use metal2vulkan_runtime::{
    BlitOption, ClearColor, CommandBufferStatus, Device, DeviceOptions, LoadAction, Origin,
    PipelineOptions, RenderPassDescriptor, ResourceOptions, Size, StoreAction, TextureDescriptor,
};
use serde::Serialize;
use std::error::Error;
use std::os::raw::c_char;
use std::path::PathBuf;
use std::time::Duration;

const SIDE: u64 = 8;
const DRAWN: [f32; 4] = [1.0, 0.2, 0.0, 1.0];
const DRAWN_TEXEL: [u8; 4] = [255, 51, 0, 255];
const CLEARED_TEXEL: [u8; 4] = [0, 0, 255, 255];
const FIXTURE_AIR: &[u8] = include_bytes!("../assets/runtime_examples.air");
const PROBE_MSL_SOURCE: &str = r#"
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

#[derive(Serialize)]
struct ProbeReport {
    device: String,
    width: u64,
    height: u64,
    correct: bool,
    non_zero_pixels: usize,
    readback_fnv1a64: String,
    msl_correct: bool,
    msl_readback_fnv1a64: String,
    msl_error: Option<String>,
}

fn render_probe() -> Result<ProbeReport, Box<dyn Error>> {
    let mut options = DeviceOptions::default();
    if PathBuf::from("/system/lib64/libvulkan.so").exists() {
        options.loader = Some(PathBuf::from("/system/lib64/libvulkan.so"));
    }
    let device = Device::system_default_with(&options)?;
    let name = device.name();
    let library = metal2vulkan::library::Library::from_air(FIXTURE_AIR)?;
    let library = device.new_library_with_compile_library(library);
    let vertex = library.new_function_with_name("colored_vertex")?;
    let fragment = library.new_function_with_name("colored_fragment")?;

    let mut descriptor =
        RenderPipelineDescriptor::new(StageSource::Function(vertex.function_descriptor()));
    descriptor.fragment = Some(StageSource::Function(fragment.function_descriptor()));
    descriptor.color_attachments[0] = Some(ColorAttachmentDescriptor::new(PixelFormat::RGBA8Unorm));
    let state = device.new_render_pipeline_state(&descriptor, &PipelineOptions::default())?;

    let mut texture = TextureDescriptor::texture_2d(PixelFormat::RGBA8Unorm, SIDE, SIDE, false);
    texture.usage = TextureUsage::RENDER_TARGET;
    texture.resource_options = ResourceOptions::private();
    let target = device.new_texture(&texture)?;

    let positions: [[f32; 2]; 6] = [
        [-1.0, 1.0],
        [0.0, 1.0],
        [-1.0, 0.0],
        [0.0, 1.0],
        [0.0, 0.0],
        [-1.0, 0.0],
    ];
    let positions: Vec<u8> = positions
        .iter()
        .flatten()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let colors: Vec<u8> = (0..6)
        .flat_map(|_| DRAWN)
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let positions = device.new_buffer_with_bytes(&positions, ResourceOptions::shared())?;
    let colors = device.new_buffer_with_bytes(&colors, ResourceOptions::shared())?;

    let mut pass = RenderPassDescriptor::new();
    let color = &mut pass.color_attachments[0];
    color.texture = Some(target.clone());
    color.load_action = LoadAction::Clear;
    color.store_action = StoreAction::Store;
    color.clear_color = ClearColor::new(0.0, 0.0, 1.0, 1.0);

    let row = SIDE * 4;
    let readback = device.new_buffer(row * SIDE, ResourceOptions::shared())?;
    let queue = device.new_command_queue()?;
    let command_buffer = queue.command_buffer()?;
    let mut encoder = command_buffer.render_command_encoder(&pass)?;
    encoder.set_render_pipeline_state(&state)?;
    encoder.set_vertex_buffer(Some(&positions), 0, 0)?;
    encoder.set_vertex_buffer(Some(&colors), 0, 1)?;
    encoder.draw_primitives(PrimitiveType::Triangle, 0, 6, 1, 0)?;
    encoder.end_encoding()?;
    let mut blit = command_buffer.blit_command_encoder()?;
    blit.copy_from_texture_to_buffer(
        &target,
        0,
        0,
        Origin::new(0, 0, 0),
        Size::new(SIDE, SIDE, 1),
        &readback,
        0,
        row,
        row * SIDE,
        BlitOption::None,
    )?;
    blit.end_encoding()?;
    command_buffer.commit()?;
    command_buffer
        .wait_until_completed_for(Duration::from_secs(60))
        .map_err(|_| "command buffer did not complete within 60 seconds")?;
    if command_buffer.status() != CommandBufferStatus::Completed {
        return Err(format!(
            "command buffer ended {:?}: {:?}",
            command_buffer.status(),
            command_buffer.error()
        )
        .into());
    }

    let contents = readback
        .contents()
        .ok_or("readback buffer has no contents")?;
    // SAFETY: the completed command buffer no longer writes the shared buffer,
    // and contents covers exactly buffer.length() readable bytes.
    let texels =
        unsafe { std::slice::from_raw_parts(contents.as_ptr(), readback.length() as usize) };
    let mut correct = true;
    let mut non_zero_pixels = 0;
    let mut hash = 0xcbf29ce484222325u64;
    for (index, texel) in texels.as_chunks::<4>().0.iter().enumerate() {
        let x = index % SIDE as usize;
        let y = index / SIDE as usize;
        let expected = if x < SIDE as usize / 2 && y < SIDE as usize / 2 {
            DRAWN_TEXEL
        } else {
            CLEARED_TEXEL
        };
        correct &= *texel == expected;
        if texel.iter().any(|byte| *byte != 0) {
            non_zero_pixels += 1;
        }
        for byte in texel {
            hash = (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
        }
    }
    // Also verify the runtime MSL -> AIR v2 -> SPIR-V 1.5 compiler end-to-end on the real GPU.
    let (msl_correct, msl_readback_fnv1a64, msl_error) = match (|| -> Result<(bool, String), Box<dyn Error>> {
        let msl_air = crate::msl_compiler::compile_msl_to_air(PROBE_MSL_SOURCE)?;
        let msl_lib = metal2vulkan::library::Library::from_air(&msl_air)?;
        let msl_lib = device.new_library_with_compile_library(msl_lib);
        let msl_v = msl_lib.new_function_with_name("colored_vertex")?;
        let msl_f = msl_lib.new_function_with_name("colored_fragment")?;
        let mut msl_desc =
            RenderPipelineDescriptor::new(StageSource::Function(msl_v.function_descriptor()));
        msl_desc.fragment = Some(StageSource::Function(msl_f.function_descriptor()));
        msl_desc.color_attachments[0] =
            Some(ColorAttachmentDescriptor::new(PixelFormat::RGBA8Unorm));
        let msl_state = device.new_render_pipeline_state(&msl_desc, &PipelineOptions::default())?;

        let msl_target = device.new_texture(&texture)?;
        let mut msl_pass = RenderPassDescriptor::new();
        let msl_color = &mut msl_pass.color_attachments[0];
        msl_color.texture = Some(msl_target.clone());
        msl_color.load_action = LoadAction::Clear;
        msl_color.store_action = StoreAction::Store;
        msl_color.clear_color = ClearColor::new(0.0, 0.0, 1.0, 1.0);

        let msl_readback = device.new_buffer(row * SIDE, ResourceOptions::shared())?;
        let msl_cb = queue.command_buffer()?;
        let mut msl_enc = msl_cb.render_command_encoder(&msl_pass)?;
        msl_enc.set_render_pipeline_state(&msl_state)?;
        msl_enc.set_vertex_buffer(Some(&positions), 0, 0)?;
        msl_enc.set_vertex_buffer(Some(&colors), 0, 1)?;
        msl_enc.draw_primitives(PrimitiveType::Triangle, 0, 6, 1, 0)?;
        msl_enc.end_encoding()?;
        let mut msl_blit = msl_cb.blit_command_encoder()?;
        msl_blit.copy_from_texture_to_buffer(
            &msl_target,
            0,
            0,
            Origin::new(0, 0, 0),
            Size::new(SIDE, SIDE, 1),
            &msl_readback,
            0,
            row,
            row * SIDE,
            BlitOption::None,
        )?;
        msl_blit.end_encoding()?;
        msl_cb.commit()?;
        msl_cb
            .wait_until_completed_for(Duration::from_secs(60))
            .map_err(|_| "MSL probe command buffer timed out")?;
        if msl_cb.status() != CommandBufferStatus::Completed {
            return Err(format!("MSL probe ended {:?}: {:?}", msl_cb.status(), msl_cb.error()).into());
        }
        let msl_contents = msl_readback
            .contents()
            .ok_or("MSL readback buffer has no contents")?;
        let msl_texels = unsafe {
            std::slice::from_raw_parts(msl_contents.as_ptr(), msl_readback.length() as usize)
        };
        let mut ok = true;
        let mut msl_hash = 0xcbf29ce484222325u64;
        for (index, texel) in msl_texels.as_chunks::<4>().0.iter().enumerate() {
            let x = index % SIDE as usize;
            let y = index / SIDE as usize;
            let expected = if x < SIDE as usize / 2 && y < SIDE as usize / 2 {
                DRAWN_TEXEL
            } else {
                CLEARED_TEXEL
            };
            ok &= *texel == expected;
            for byte in texel {
                msl_hash = (msl_hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
            }
        }
        Ok((ok, format!("{msl_hash:016x}")))
    })() {
        Ok((ok, h)) => (ok, h, None),
        Err(e) => (false, String::new(), Some(e.to_string())),
    };

    Ok(ProbeReport {
        device: name.to_string(),
        width: SIDE,
        height: SIDE,
        correct,
        non_zero_pixels,
        readback_fnv1a64: format!("{hash:016x}"),
        msl_correct,
        msl_readback_fnv1a64,
        msl_error,
    })
}

/// Run the offscreen probe and write a bounded JSON result into `output`.
/// Returns 0 when every texel matched and 1 otherwise.
///
/// # Safety
/// `output` must point to `output_len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn hm_metal_probe_render_json(output: *mut c_char, output_len: usize) -> i32 {
    if output.is_null() || output_len < 2 {
        return 1;
    }
    let res = render_probe();
    let ok = res.as_ref().is_ok_and(|report| report.correct);
    let json = match res {
        Ok(report) => serde_json::to_string(&report),
        Err(error) => serde_json::to_string(&serde_json::json!({"error": error.to_string()})),
    };
    let Ok(json) = json else { return 1 };
    let bytes = json.as_bytes();
    let count = bytes.len().min(output_len - 1);
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), output.cast::<u8>(), count);
    *output.add(count) = 0;
    if ok {
        0
    } else {
        1
    }
}
