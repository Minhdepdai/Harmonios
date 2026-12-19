//! Device orientation HID sensor (`0x20 / 0x8A`).
//!
//! Encodes `UIDeviceOrientation` updates (1 portrait .. 6 face down) as either a
//! 64-byte [`HidOrientationElement`] or the paired 132-byte [`HidOrientationHostPacket`]
//! carrying the vendor child timestamp expected by `backboardd`.

use super::{HidEventHeader, HidUsage, HidWirePacket};

/// Primary usage pair for the AOP device-orientation service.
pub const USAGE: HidUsage = HidUsage::new(0x20, 0x8A);
/// `kIOHIDEventTypeOrientation`
pub const EVENT_TYPE_ORIENTATION: u32 = 10;
/// `kIOHIDEventTypeVendorDefined`
pub const EVENT_TYPE_VENDOR_DEFINED: u32 = 1;

/// 36-byte orientation event payload.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HidOrientationEventData {
    pub size: u32,
    pub event_type: u32,
    pub options: u32,
    pub depth: u8,
    pub reserved: [u8; 3],
    pub usage: u32,
    pub unused: [u32; 3],
    pub orientation_type: u32,
}

/// 64-byte single orientation queue element.
#[repr(C, packed)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HidOrientationElement {
    pub h: HidEventHeader,
    pub e: HidOrientationEventData,
}

/// 132-byte host orientation packet with vendor-defined child event.
#[repr(C, packed)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HidOrientationHostPacket {
    pub h: HidEventHeader,
    pub e: HidOrientationEventData,
    pub child_h: HidEventHeader,
    pub size: u32,
    pub event_type: u32,
    pub options: u32,
    pub depth: u8,
    pub reserved: [u8; 3],
    pub usage_page: u16,
    pub usage: u16,
    pub version: u32,
    pub length: u32,
    pub time: u64,
}

const _: [(); 36] = [(); std::mem::size_of::<HidOrientationEventData>()];
const _: [(); 64] = [(); std::mem::size_of::<HidOrientationElement>()];
const _: [(); 128] = [(); std::mem::size_of::<HidOrientationHostPacket>()];

unsafe impl HidWirePacket for HidOrientationElement {}
unsafe impl HidWirePacket for HidOrientationHostPacket {}

/// Build a 64-byte single [`HidOrientationElement`].
#[inline]
pub fn build_element(timestamp: u64, sender: u64, orientation: u32) -> HidOrientationElement {
    let orient = orientation.clamp(1, 6);
    HidOrientationElement {
        h: HidEventHeader::new(timestamp, sender, 1),
        e: HidOrientationEventData {
            size: std::mem::size_of::<HidOrientationEventData>() as u32,
            event_type: EVENT_TYPE_ORIENTATION,
            options: 0,
            depth: 0,
            reserved: [0; 3],
            usage: 100 + orient,
            unused: [0; 3],
            orientation_type: 1,
        },
    }
}

/// Build the 132-byte [`HidOrientationHostPacket`] expected by `backboardd`'s orientation queue.
#[inline]
pub fn build_host_packet(
    timestamp: u64,
    sender: u64,
    orientation: u32,
) -> HidOrientationHostPacket {
    let orient = orientation.clamp(1, 6);
    let hdr = HidEventHeader::new(timestamp, sender, 2);
    let child_h = HidEventHeader::new(timestamp, sender, 1);
    HidOrientationHostPacket {
        h: hdr,
        e: HidOrientationEventData {
            size: std::mem::size_of::<HidOrientationEventData>() as u32,
            event_type: EVENT_TYPE_ORIENTATION,
            options: 0,
            depth: 0,
            reserved: [0; 3],
            usage: 100 + orient,
            unused: [0; 3],
            orientation_type: 1,
        },
        child_h,
        size: (std::mem::size_of::<HidOrientationHostPacket>()
            - std::mem::size_of::<HidOrientationElement>()
            - std::mem::size_of::<HidEventHeader>()) as u32,
        event_type: EVENT_TYPE_VENDOR_DEFINED,
        options: 0,
        depth: 1,
        reserved: [0; 3],
        usage_page: 0xFF15,
        usage: 2,
        version: 0,
        length: std::mem::size_of::<u64>() as u32,
        time: timestamp,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_orientation_and_preserves_wire_sizes() {
        let el = build_element(1, 2, 99);
        assert_eq!(el.as_wire_bytes().len(), 64);
        let el_usage = el.e.usage;
        assert_eq!(el_usage, 106);

        let pkt = build_host_packet(55, 7, 3);
        assert_eq!(pkt.as_wire_bytes().len(), 128);
        let usage = pkt.e.usage;
        let count = pkt.h.event_count;
        let child_count = pkt.child_h.event_count;
        assert_eq!(usage, 103);
        assert_eq!(count, 2);
        assert_eq!(child_count, 1);
    }
}
