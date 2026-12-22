//! Thread-safe QuartzCore `CAContext` hosted surface registry.
//!
//! Stores the latest BGRA8 premultiplied pixel buffer published by each virtual
//! process so host `CALayerHost` instances can snapshot newer generations.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CaHostedSurfaceHeader {
    pub context_id: u32,
    pub owner_logical_pid: u32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub generation: u64,
    pub pixel_len: usize,
}

#[derive(Clone, Debug, Default)]
struct SurfaceEntry {
    context_id: u32,
    owner_logical_pid: u32,
    width: u32,
    height: u32,
    scale: f64,
    generation: u64,
    bgra_pixels: Vec<u8>,
}

fn global_registry() -> &'static Mutex<HashMap<u32, SurfaceEntry>> {
    static REGISTRY: OnceLock<Mutex<HashMap<u32, SurfaceEntry>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn publish_inner(
    map: &mut HashMap<u32, SurfaceEntry>,
    context_id: u32,
    owner_logical_pid: u32,
    width: u32,
    height: u32,
    scale: f64,
    pixels: &[u8],
) {
    if context_id == 0 || width == 0 || height == 0 {
        return;
    }
    let Some(expected) = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
    else {
        return;
    };
    if pixels.len() < expected {
        return;
    }
    let entry = map.entry(context_id).or_default();
    entry.context_id = context_id;
    entry.owner_logical_pid = owner_logical_pid;
    entry.width = width;
    entry.height = height;
    entry.scale = if scale > 0.0 { scale } else { 1.0 };
    entry.bgra_pixels.resize(expected, 0);
    entry.bgra_pixels.copy_from_slice(&pixels[..expected]);
    entry.generation = entry.generation.wrapping_add(1);
}

fn snapshot_inner(
    map: &HashMap<u32, SurfaceEntry>,
    context_id: u32,
    known_generation: u64,
) -> Option<(CaHostedSurfaceHeader, &[u8])> {
    if context_id == 0 {
        return None;
    }
    let entry = map.get(&context_id)?;
    if entry.generation == 0 {
        return None;
    }
    if known_generation != 0 && entry.generation == known_generation {
        return None;
    }
    let header = CaHostedSurfaceHeader {
        context_id: entry.context_id,
        owner_logical_pid: entry.owner_logical_pid,
        width: entry.width,
        height: entry.height,
        scale: entry.scale,
        generation: entry.generation,
        pixel_len: entry.bgra_pixels.len(),
    };
    Some((header, &entry.bgra_pixels))
}

fn remove_owner_inner(map: &mut HashMap<u32, SurfaceEntry>, owner_logical_pid: u32) {
    if owner_logical_pid == 0 {
        return;
    }
    map.retain(|_, entry| entry.owner_logical_pid != owner_logical_pid);
}

pub type BufferAllocFn = unsafe extern "C" fn(ctx: *mut c_void, len: usize) -> *mut u8;

/// # Safety
/// `bgra_pixels` must be readable for `byte_size` bytes when non-null.
#[no_mangle]
pub unsafe extern "C" fn hm_rust_ca_context_publish(
    context_id: u32,
    owner_logical_pid: u32,
    width: u32,
    height: u32,
    scale: f64,
    bgra_pixels: *const u8,
    byte_size: usize,
) {
    if context_id == 0 || width == 0 || height == 0 || bgra_pixels.is_null() {
        return;
    }
    let pixels = std::slice::from_raw_parts(bgra_pixels, byte_size);
    let mut guard = global_registry()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    publish_inner(
        &mut guard,
        context_id,
        owner_logical_pid,
        width,
        height,
        scale,
        pixels,
    );
}

/// # Safety
/// `out_header` must be writable when non-null. If `alloc_fn` is non-null, it
/// must return a writable buffer of at least `len` bytes (or null to skip copy).
#[no_mangle]
pub unsafe extern "C" fn hm_rust_ca_context_snapshot(
    context_id: u32,
    known_generation: u64,
    out_header: *mut CaHostedSurfaceHeader,
    alloc_fn: Option<BufferAllocFn>,
    alloc_ctx: *mut c_void,
) -> bool {
    if context_id == 0 || out_header.is_null() {
        return false;
    }
    let guard = global_registry()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let Some((header, pixels)) = snapshot_inner(&guard, context_id, known_generation) else {
        return false;
    };
    *out_header = header;
    if let Some(alloc) = alloc_fn {
        let dst = alloc(alloc_ctx, pixels.len());
        if !dst.is_null() && !pixels.is_empty() {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), dst, pixels.len());
        }
    }
    true
}

#[no_mangle]
pub extern "C" fn hm_rust_ca_context_exists(context_id: u32) -> bool {
    if context_id == 0 {
        return false;
    }
    let guard = global_registry()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    guard.contains_key(&context_id)
}

#[no_mangle]
pub extern "C" fn hm_rust_ca_context_remove_owner(owner_logical_pid: u32) {
    if owner_logical_pid == 0 {
        return;
    }
    let mut guard = global_registry()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    remove_owner_inner(&mut guard, owner_logical_pid);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publish_snapshot_and_remove_owner() {
        let mut map = HashMap::new();
        let frame1 = [1u8, 2, 3, 255, 4, 5, 6, 255];
        publish_inner(&mut map, 10, 42, 2, 1, 0.0, &frame1);

        let (hdr, px) = snapshot_inner(&map, 10, 0).expect("first snapshot");
        assert_eq!(hdr.context_id, 10);
        assert_eq!(hdr.owner_logical_pid, 42);
        assert_eq!(hdr.scale, 1.0);
        assert_eq!(hdr.generation, 1);
        assert_eq!(px, &frame1);

        assert!(snapshot_inner(&map, 10, 1).is_none());

        publish_inner(&mut map, 10, 42, 2, 1, 3.0, &frame1);
        let (hdr2, _) = snapshot_inner(&map, 10, 1).expect("second snapshot");
        assert_eq!(hdr2.generation, 2);
        assert_eq!(hdr2.scale, 3.0);

        remove_owner_inner(&mut map, 99);
        assert!(map.contains_key(&10));
        remove_owner_inner(&mut map, 42);
        assert!(!map.contains_key(&10));
    }

    #[test]
    fn rejects_short_or_overflowing_frame() {
        let mut map = HashMap::new();
        publish_inner(&mut map, 1, 1, 2, 2, 1.0, &[0u8; 8]);
        assert!(!map.contains_key(&1));
        publish_inner(&mut map, 1, 1, u32::MAX, 2, 1.0, &[0u8; 16]);
        assert!(!map.contains_key(&1));
    }
}
