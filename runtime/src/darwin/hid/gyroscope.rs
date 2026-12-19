//! Apple vendor gyroscope sensor (`0xFF00 / 0x09`).
//!
//! Converts host angular-velocity readings (`rad/s`) into Apple HID degrees/second
//! fixed-point 16.16 samples.

use super::{to_q16_16, HidEventHeader, HidMotionElement, HidMotionEventData, HidUsage};

/// Primary usage pair for the AOP gyroscope service.
pub const USAGE: HidUsage = HidUsage::new(0xFF00, 0x09);
/// `kIOHIDEventTypeGyro`
pub const EVENT_TYPE: u32 = 20;

/// Build a 68-byte gyroscope `HidMotionElement` from host angular velocity in `rad/s`.
#[inline]
pub fn build_element(
    timestamp: u64,
    sender: u64,
    seq: u32,
    gx_rad: f64,
    gy_rad: f64,
    gz_rad: f64,
) -> HidMotionElement {
    let rad_to_deg = 180.0 / std::f64::consts::PI;
    HidMotionElement {
        h: HidEventHeader::new(timestamp, sender, 1),
        e: HidMotionEventData {
            size: std::mem::size_of::<HidMotionEventData>() as u32,
            event_type: EVENT_TYPE,
            options: 0,
            depth: 0,
            reserved: [0; 3],
            // Apple HID gyro uses degrees/sec; HarmonyOS gyroscope reports rad/s.
            x: to_q16_16(gx_rad * rad_to_deg),
            y: to_q16_16(gy_rad * rad_to_deg),
            z: to_q16_16(gz_rad * rad_to_deg),
            motion_type: 0,
            motion_subtype: 0,
            sequence: seq,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::darwin::hid::HidWirePacket;

    #[test]
    fn converts_radians_per_second_to_degrees_q16_16() {
        let el = build_element(10, 9, 3, std::f64::consts::PI, 0.0, 0.0);
        assert_eq!(el.as_wire_bytes().len(), 68);
        let ev_type = el.e.event_type;
        let x = el.e.x;
        let y = el.e.y;
        assert_eq!(ev_type, EVENT_TYPE);
        assert!((x - 180 * 65536).abs() <= 1);
        assert_eq!(y, 0);
    }
}
