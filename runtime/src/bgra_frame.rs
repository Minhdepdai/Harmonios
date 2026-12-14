//! CPU frame operations shared by snapshot and native-window presentation.

use std::{ptr, slice};

const MAX_DIMENSION: u32 = 8192;

fn checked_row_bytes(width: u32, height: u32) -> Option<usize> {
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        return None;
    }
    Some(width as usize * 4)
}

fn frame_extent(row_bytes: usize, stride: usize, height: usize, size: usize) -> Option<usize> {
    if stride < row_bytes {
        return None;
    }
    // The final row need not include its padding.
    let required = stride.checked_mul(height - 1)?.checked_add(row_bytes)?;
    (required <= size.min(isize::MAX as usize)).then_some(required)
}

/// Copy BGRA pixels between buffers with independent row strides.
///
/// # Safety
/// Non-null pointers must refer to separate buffers valid for the declared
/// sizes. Source pixel bytes must be initialized. Destination padding can be
/// uninitialized and is untouched.
#[no_mangle]
pub unsafe extern "C" fn hm_copy_bgra_frame(
    destination: *mut u8,
    destination_size: usize,
    destination_stride: u32,
    source: *const u8,
    source_size: usize,
    width: u32,
    height: u32,
    source_stride: u32,
) -> bool {
    if destination.is_null() || source.is_null() {
        return false;
    }
    let Some(row_bytes) = checked_row_bytes(width, height) else {
        return false;
    };
    let height = height as usize;
    let source_stride = source_stride as usize;
    let destination_stride = destination_stride as usize;
    let Some(source_extent) = frame_extent(row_bytes, source_stride, height, source_size) else {
        return false;
    };
    if frame_extent(row_bytes, destination_stride, height, destination_size).is_none() {
        return false;
    }
    if source_stride == row_bytes && destination_stride == row_bytes {
        unsafe { ptr::copy_nonoverlapping(source, destination, source_extent) };
    } else {
        for row in 0..height {
            unsafe {
                ptr::copy_nonoverlapping(
                    source.add(row * source_stride),
                    destination.add(row * destination_stride),
                    row_bytes,
                );
            }
        }
    }
    true
}

fn convert_snapshot(pixels: &mut [u8], row_bytes: usize, height: usize, stride: usize) {
    let (top, rest) = pixels.split_at_mut((height / 2) * stride);
    let middle_extent = if height.is_multiple_of(2) {
        0
    } else {
        stride.min(rest.len())
    };
    let (middle, bottom) = rest.split_at_mut(middle_extent);
    for (top_row, bottom_row) in top.chunks_mut(stride).zip(bottom.chunks_mut(stride).rev()) {
        let (top_pixels, _) = top_row[..row_bytes].as_chunks_mut::<4>();
        let (bottom_pixels, _) = bottom_row[..row_bytes].as_chunks_mut::<4>();
        for (top, bottom) in top_pixels.iter_mut().zip(bottom_pixels) {
            let [tr, tg, tb, ta] = *top;
            let [br, bg, bb, ba] = *bottom;
            *top = [bb, bg, br, ba];
            *bottom = [tb, tg, tr, ta];
        }
    }
    if !middle.is_empty() {
        let (middle_pixels, _) = middle[..row_bytes].as_chunks_mut::<4>();
        for pixel in middle_pixels {
            pixel.swap(0, 2);
        }
    }
}

/// Convert a bottom-up RGBA snapshot to top-left BGRA in place.
///
/// # Safety
/// Non-null `pixels` must refer to `size` initialized bytes, exclusively
/// accessible for this call.
#[no_mangle]
pub unsafe extern "C" fn hm_rgba_to_bgra_bottom_up(
    pixels: *mut u8,
    size: usize,
    width: u32,
    height: u32,
    stride: u32,
) -> bool {
    if pixels.is_null() {
        return false;
    }
    let Some(row_bytes) = checked_row_bytes(width, height) else {
        return false;
    };
    let height = height as usize;
    let stride = stride as usize;
    let Some(extent) = frame_extent(row_bytes, stride, height, size) else {
        return false;
    };
    let pixels = unsafe { slice::from_raw_parts_mut(pixels, extent) };
    convert_snapshot(pixels, row_bytes, height, stride);
    true
}

/// Compute point-to-pixel scale for a Quartz snapshot.
///
/// # Safety
/// Non-null scale outputs must be aligned and writable for one `f64` each.
#[no_mangle]
pub unsafe extern "C" fn hm_snapshot_scale(
    surface_width: u32,
    surface_height: u32,
    window_width: f64,
    window_height: f64,
    scale_x: *mut f64,
    scale_y: *mut f64,
) -> bool {
    if scale_x.is_null() || scale_y.is_null() {
        return false;
    }
    let positive = |value: f64| value.is_finite() && value > 0.0;
    if !positive(window_width) || !positive(window_height) {
        return false;
    }
    let x = f64::from(surface_width) / window_width;
    let y = f64::from(surface_height) / window_height;
    if !positive(x) || !positive(y) {
        return false;
    }
    unsafe {
        scale_x.write(x);
        scale_y.write(y);
    }
    true
}
