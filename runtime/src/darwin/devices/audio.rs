//! Virtual `IOAudioEngine` output/input state, volume, permissions, and PCM callbacks.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

/// `kIOReturnNotPermitted`
pub const K_IO_RETURN_NOT_PERMITTED: i32 = -536_870_174; // 0xe000_02e2

pub type AudioOutputControlCallback =
    extern "C" fn(start: bool, sample_rate: u32, channels: u32) -> i32;
pub type AudioOutputWriteCallback =
    extern "C" fn(pcm_ptr: *const u8, len_bytes: usize, sample_rate: u32, channels: u32) -> i32;
pub type AudioInputControlCallback =
    extern "C" fn(start: bool, sample_rate: u32, channels: u32) -> i32;
pub type AudioInputReadCallback = extern "C" fn(out_ptr: *mut u8, cap_bytes: usize) -> i32;

static AUDIO_OUTPUT_VOLUME_BITS: AtomicU32 = AtomicU32::new(0x3f00_0000); // 0.5f32
static AUDIO_OUTPUT_VOLUME_SEQ: AtomicU64 = AtomicU64::new(0);
static AUDIO_OUTPUT_RUNNING: AtomicBool = AtomicBool::new(false);
static AUDIO_INPUT_RUNNING: AtomicBool = AtomicBool::new(false);
static AUDIO_SAMPLE_RATE: AtomicU32 = AtomicU32::new(48_000);
static AUDIO_OUTPUT_CHANNELS: AtomicU32 = AtomicU32::new(2);
static AUDIO_INPUT_CHANNELS: AtomicU32 = AtomicU32::new(1);
static MIC_PERMISSION_GRANTED: AtomicBool = AtomicBool::new(true);

static AUDIO_OUT_CTRL_CALLBACK: AtomicUsize = AtomicUsize::new(0);
static AUDIO_OUT_WRITE_CALLBACK: AtomicUsize = AtomicUsize::new(0);
static AUDIO_IN_CTRL_CALLBACK: AtomicUsize = AtomicUsize::new(0);
static AUDIO_IN_READ_CALLBACK: AtomicUsize = AtomicUsize::new(0);

#[inline]
fn valid_rate(sample_rate: u32, fallback: u32) -> u32 {
    if (8_000..=192_000).contains(&sample_rate) {
        sample_rate
    } else {
        fallback
    }
}

pub fn set_callbacks(
    out_ctrl: Option<AudioOutputControlCallback>,
    out_write: Option<AudioOutputWriteCallback>,
    in_ctrl: Option<AudioInputControlCallback>,
    in_read: Option<AudioInputReadCallback>,
) {
    AUDIO_OUT_CTRL_CALLBACK.store(out_ctrl.map(|f| f as usize).unwrap_or(0), Ordering::Release);
    AUDIO_OUT_WRITE_CALLBACK.store(out_write.map(|f| f as usize).unwrap_or(0), Ordering::Release);
    AUDIO_IN_CTRL_CALLBACK.store(in_ctrl.map(|f| f as usize).unwrap_or(0), Ordering::Release);
    AUDIO_IN_READ_CALLBACK.store(in_read.map(|f| f as usize).unwrap_or(0), Ordering::Release);
}

#[inline]
pub fn set_mic_permission(granted: bool) {
    MIC_PERMISSION_GRANTED.store(granted, Ordering::Release);
}

#[inline]
pub fn is_mic_permission_granted() -> bool {
    MIC_PERMISSION_GRANTED.load(Ordering::Acquire)
}

pub fn set_volume(volume: f32) {
    let clamped = if volume.is_finite() {
        volume.clamp(0.0, 1.0)
    } else {
        0.5
    };
    AUDIO_OUTPUT_VOLUME_BITS.store(clamped.to_bits(), Ordering::Release);
    AUDIO_OUTPUT_VOLUME_SEQ.fetch_add(1, Ordering::AcqRel);
}

#[inline]
pub fn volume_seq() -> u64 {
    AUDIO_OUTPUT_VOLUME_SEQ.load(Ordering::Acquire)
}

#[inline]
pub fn volume() -> f32 {
    let v = f32::from_bits(AUDIO_OUTPUT_VOLUME_BITS.load(Ordering::Acquire));
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

#[inline]
pub fn sample_rate() -> u32 {
    AUDIO_SAMPLE_RATE.load(Ordering::Acquire)
}

#[inline]
pub fn output_running() -> bool {
    AUDIO_OUTPUT_RUNNING.load(Ordering::Acquire)
}

#[inline]
pub fn input_running() -> bool {
    AUDIO_INPUT_RUNNING.load(Ordering::Acquire)
}

#[inline]
pub fn output_channels() -> u32 {
    AUDIO_OUTPUT_CHANNELS.load(Ordering::Acquire)
}

#[inline]
pub fn input_channels() -> u32 {
    AUDIO_INPUT_CHANNELS.load(Ordering::Acquire)
}

pub fn output_control(start: bool, sample_rate: u32, channels: u32) -> i32 {
    let rate = valid_rate(sample_rate, 48_000);
    let ch = channels.clamp(1, 2);
    AUDIO_SAMPLE_RATE.store(rate, Ordering::Release);
    AUDIO_OUTPUT_CHANNELS.store(ch, Ordering::Release);
    AUDIO_OUTPUT_RUNNING.store(start, Ordering::Release);
    let raw_cb = AUDIO_OUT_CTRL_CALLBACK.load(Ordering::Acquire);
    if raw_cb != 0 {
        let cb: AudioOutputControlCallback = unsafe { std::mem::transmute(raw_cb) };
        cb(start, rate, ch)
    } else {
        0
    }
}

pub fn output_write(pcm: &[u8], sample_rate: u32, channels: u32) -> i32 {
    if pcm.is_empty() {
        return 0;
    }
    let rate = valid_rate(sample_rate, AUDIO_SAMPLE_RATE.load(Ordering::Acquire));
    let ch = if (1..=2).contains(&channels) {
        channels
    } else {
        AUDIO_OUTPUT_CHANNELS.load(Ordering::Acquire)
    };
    let raw_cb = AUDIO_OUT_WRITE_CALLBACK.load(Ordering::Acquire);
    if raw_cb != 0 {
        let cb: AudioOutputWriteCallback = unsafe { std::mem::transmute(raw_cb) };
        cb(pcm.as_ptr(), pcm.len(), rate, ch)
    } else {
        pcm.len().min(i32::MAX as usize) as i32
    }
}

pub fn input_control(start: bool, sample_rate: u32, channels: u32) -> i32 {
    if start && !is_mic_permission_granted() {
        AUDIO_INPUT_RUNNING.store(false, Ordering::Release);
        return K_IO_RETURN_NOT_PERMITTED;
    }
    let rate = valid_rate(sample_rate, 48_000);
    let ch = channels.clamp(1, 2);
    AUDIO_SAMPLE_RATE.store(rate, Ordering::Release);
    AUDIO_INPUT_CHANNELS.store(ch, Ordering::Release);
    AUDIO_INPUT_RUNNING.store(start, Ordering::Release);
    let raw_cb = AUDIO_IN_CTRL_CALLBACK.load(Ordering::Acquire);
    if raw_cb != 0 {
        let cb: AudioInputControlCallback = unsafe { std::mem::transmute(raw_cb) };
        cb(start, rate, ch)
    } else {
        0
    }
}

pub fn input_read(out: &mut [u8]) -> i32 {
    if !is_mic_permission_granted() {
        return K_IO_RETURN_NOT_PERMITTED;
    }
    if out.is_empty() {
        return 0;
    }
    let raw_cb = AUDIO_IN_READ_CALLBACK.load(Ordering::Acquire);
    if raw_cb != 0 {
        let cb: AudioInputReadCallback = unsafe { std::mem::transmute(raw_cb) };
        cb(out.as_mut_ptr(), out.len())
    } else {
        out.fill(0);
        0
    }
}
