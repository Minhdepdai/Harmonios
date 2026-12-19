//! Fused Apple vendor device-motion sensor (`0xFF0C / 0x05`).
//!
//! Computes gravity-derived attitude quaternions and maintains the latest motion
//! snapshot shared by both `IOSharedDataQueue` events and FastPath readers.

use super::{HidEventHeader, HidUsage, HidWirePacket};
use std::sync::{Mutex, OnceLock};

/// Primary usage pair for the AOP device-motion service.
pub const USAGE: HidUsage = HidUsage::new(0xFF0C, 0x05);
/// `kIOHIDEventTypeVendorDefined`
pub const EVENT_TYPE_VENDOR_DEFINED: u32 = 1;

/// Raw 60-byte fused device-motion payload expected by CoreMotion.
#[repr(C, packed)]
#[derive(Clone, Copy, Debug, Default)]
pub struct DeviceMotionReport {
    pub version: u8,
    pub status_low: u8,
    pub status_high: u8,
    pub reserved: [u8; 9],
    pub attitude: [f32; 4], // quaternion x, y, z, w
    pub rotation_rate: [f32; 3],
    pub user_acceleration: [f32; 3],
    pub trailer: [u8; 8],
}

/// Complete 116-byte queue element wrapping [`DeviceMotionReport`].
#[repr(C, packed)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HidDeviceMotionEvent {
    pub h: HidEventHeader,
    pub size: u32,
    pub event_type: u32,
    pub options: u32,
    pub depth: u8,
    pub reserved: [u8; 3],
    pub usage_page: u16,
    pub usage: u16,
    pub version: u32,
    pub length: u32,
    pub report: DeviceMotionReport,
}

const _: [(); 60] = [(); std::mem::size_of::<DeviceMotionReport>()];
const _: [(); 116] = [(); std::mem::size_of::<HidDeviceMotionEvent>()];

unsafe impl HidWirePacket for HidDeviceMotionEvent {}

/// Raw motion sample `(ax, ay, az, gx, gy, gz, time_ns)`.
pub type MotionSample = (f64, f64, f64, f64, f64, f64, u64);

fn motion_snapshot_lock() -> &'static Mutex<MotionSample> {
    static LOCK: OnceLock<Mutex<MotionSample>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new((0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0)))
}

fn latest_device_motion_lock() -> &'static Mutex<(u64, HidDeviceMotionEvent)> {
    static LOCK: OnceLock<Mutex<(u64, HidDeviceMotionEvent)>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new((0, HidDeviceMotionEvent::default())))
}

/// Store the latest raw motion sample from the host sensor bridge.
pub fn record_sample(sample: MotionSample) {
    if let Ok(mut guard) = motion_snapshot_lock().lock() {
        *guard = sample;
    }
}

/// Read the latest raw motion sample `(ax, ay, az, gx, gy, gz, time_ns)`.
pub fn latest_sample() -> MotionSample {
    motion_snapshot_lock()
        .lock()
        .map(|g| *g)
        .unwrap_or((0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0))
}

/// Store the latest fused [`HidDeviceMotionEvent`] for FastPath consumers.
pub fn record_latest_event(sample_ns: u64, event: HidDeviceMotionEvent) {
    if let Ok(mut guard) = latest_device_motion_lock().lock() {
        *guard = (sample_ns, event);
    }
}

/// Read the latest fused `(sample_ns, event)` for FastPath consumers.
pub fn latest_event() -> (u64, HidDeviceMotionEvent) {
    latest_device_motion_lock()
        .lock()
        .map(|g| *g)
        .unwrap_or((0, HidDeviceMotionEvent::default()))
}

/// Compute a minimal-arc quaternion mapping device-frame gravity vector to `(0, 0, -1)`.
pub fn quat_from_gravity(ax: f64, ay: f64, az: f64) -> [f32; 4] {
    let norm = (ax * ax + ay * ay + az * az).sqrt();
    if norm < 1e-3 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    // Gravity in iOS device coordinates points along (-ax, -ay, -az).
    let gx = -ax / norm;
    let gy = -ay / norm;
    let gz = -az / norm;
    // Rotate world down (0, 0, -1) into device gravity (gx, gy, gz) using half-angle quaternion.
    let dot = -gz; // (0,0,-1) . (gx,gy,gz)
    if dot < -0.9999 {
        return [1.0, 0.0, 0.0, 0.0];
    }
    // cross((0,0,-1), (gx,gy,gz)) = (gy, -gx, 0)
    let qx = gy;
    let qy = -gx;
    let qz = 0.0;
    let qw = 1.0 + dot;
    let qlen = (qx * qx + qy * qy + qz * qz + qw * qw).sqrt();
    if qlen < 1e-6 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    [
        (qx / qlen) as f32,
        (qy / qlen) as f32,
        (qz / qlen) as f32,
        (qw / qlen) as f32,
    ]
}

/// Build a 116-byte fused [`HidDeviceMotionEvent`].
#[inline]
pub fn build_event(
    timestamp: u64,
    sender: u64,
    attitude: [f32; 4],
    gx: f64,
    gy: f64,
    gz: f64,
) -> HidDeviceMotionEvent {
    HidDeviceMotionEvent {
        h: HidEventHeader::new(timestamp, sender, 1).with_options(1),
        size: (std::mem::size_of::<HidDeviceMotionEvent>()
            - std::mem::size_of::<HidEventHeader>()) as u32,
        event_type: EVENT_TYPE_VENDOR_DEFINED,
        options: 1,
        depth: 0,
        reserved: [0; 3],
        usage_page: USAGE.page as u16,
        usage: USAGE.usage as u16,
        version: 0,
        length: std::mem::size_of::<DeviceMotionReport>() as u32,
        report: DeviceMotionReport {
            version: 3,
            status_low: 0,
            status_high: 1, // attitude is known
            reserved: [0; 9],
            attitude,
            rotation_rate: [gx as f32, gy as f32, gz as f32],
            user_acceleration: [0.0, 0.0, 0.0],
            trailer: [0; 8],
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quaternion_is_unit_length_for_gravity_vectors() {
        let q = quat_from_gravity(0.0, 0.0, 1.0);
        let norm2: f32 = q.iter().map(|c| c * c).sum();
        assert!((norm2 - 1.0).abs() < 1e-4);
        assert_eq!(quat_from_gravity(0.0, 0.0, 0.0), [0.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn builds_116_byte_device_motion_event() {
        let q = quat_from_gravity(0.0, -1.0, 0.0);
        let ev = build_event(99, 12, q, 0.1, 0.2, 0.3);
        assert_eq!(ev.as_wire_bytes().len(), 116);
        let usage_page = ev.usage_page;
        let usage = ev.usage;
        let length = ev.length;
        let version = ev.report.version;
        assert_eq!(usage_page, USAGE.page as u16);
        assert_eq!(usage, USAGE.usage as u16);
        assert_eq!(length, 60);
        assert_eq!(version, 3);
    }
}
