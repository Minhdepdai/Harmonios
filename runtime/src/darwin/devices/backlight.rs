//! Virtual display backlight brightness state and host callback bridge.

use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

/// Host callback invoked when guest updates display backlight brightness (`0.0..=1.0`).
pub type SetBrightnessCallback = extern "C" fn(brightness: f32);

static DISPLAY_BRIGHTNESS_BITS: AtomicU32 = AtomicU32::new(0x3f00_0000); // 0.5f32
static DISPLAY_BRIGHTNESS_SEQ: AtomicU64 = AtomicU64::new(0);
static BRIGHTNESS_CALLBACK: AtomicUsize = AtomicUsize::new(0);

#[inline]
fn clamp_brightness(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.5
    }
}

pub fn set_callback(cb: Option<SetBrightnessCallback>) {
    BRIGHTNESS_CALLBACK.store(cb.map(|f| f as usize).unwrap_or(0), Ordering::Release);
}

#[inline]
pub fn brightness() -> f32 {
    clamp_brightness(f32::from_bits(DISPLAY_BRIGHTNESS_BITS.load(Ordering::Acquire)))
}

#[inline]
pub fn sequence() -> u64 {
    DISPLAY_BRIGHTNESS_SEQ.load(Ordering::Acquire)
}

/// Update brightness atomically and optionally notify the registered host callback.
/// Returns the clamped brightness value so callers can mirror it into the IOKit registry.
pub fn set_brightness(value: f32, notify_host: bool) -> f32 {
    let clamped = clamp_brightness(value);
    DISPLAY_BRIGHTNESS_BITS.store(clamped.to_bits(), Ordering::Release);
    DISPLAY_BRIGHTNESS_SEQ.fetch_add(1, Ordering::AcqRel);
    if notify_host {
        let raw_cb = BRIGHTNESS_CALLBACK.load(Ordering::Acquire);
        if raw_cb != 0 {
            // SAFETY: slot only stores a valid `SetBrightnessCallback` function pointer or 0.
            let cb: SetBrightnessCallback = unsafe { std::mem::transmute(raw_cb) };
            cb(clamped);
        }
    }
    clamped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_invalid_and_out_of_range_brightness() {
        assert_eq!(clamp_brightness(f32::NAN), 0.5);
        assert_eq!(clamp_brightness(-1.0), 0.0);
        assert_eq!(clamp_brightness(2.5), 1.0);
        assert_eq!(clamp_brightness(0.75), 0.75);
    }
}
