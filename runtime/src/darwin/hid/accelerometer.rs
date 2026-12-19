//! Apple vendor accelerometer sensor (`0xFF00 / 0x03`).
//!
//! Converts host accelerometer reaction-force readings (`+g` up) into Apple HID
//! gravity-aligned fixed-point 16.16 samples (`-g` down).

use super::{to_q16_16, HidEventHeader, HidMotionElement, HidMotionEventData, HidUsage};

/// Primary usage pair for the AOP accelerometer service.
pub const USAGE: HidUsage = HidUsage::new(0xFF00, 0x03);
/// `kIOHIDEventTypeAccelerometer`
pub const EVENT_TYPE: u32 = 13;

/// Build a 68-byte accelerometer `HidMotionElement` from host acceleration in `g`.
#[inline]
pub fn build_element(
    timestamp: u64,
    sender: u64,
    seq: u32,
    ax_g: f64,
    ay_g: f64,
    az_g: f64,
) -> HidMotionElement {
    HidMotionElement {
        h: HidEventHeader::new(timestamp, sender, 1),
        e: HidMotionEventData {
            size: std::mem::size_of::<HidMotionEventData>() as u32,
            event_type: EVENT_TYPE,
            options: 0,
            depth: 0,
            reserved: [0; 3],
            // HarmonyOS accelerometer reports reaction force (+g up); Apple HID uses -g down.
            x: to_q16_16(-ax_g),
            y: to_q16_16(-ay_g),
            z: to_q16_16(-az_g),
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
    fn encodes_inverted_gravity_q16_16() {
        let el = build_element(123, 7, 42, 0.0, 1.0, -0.5);
        assert_eq!(el.as_wire_bytes().len(), 68);
        let ev_type = el.e.event_type;
        let x = el.e.x;
        let y = el.e.y;
        let z = el.e.z;
        let seq = el.e.sequence;
        assert_eq!(ev_type, EVENT_TYPE);
        assert_eq!(x, 0);
        assert_eq!(y, -65536);
        assert_eq!(z, 32768);
        assert_eq!(seq, 42);
    }
}
