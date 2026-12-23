//! Scroll wheel / Apple Watch Digital Crown HID events (`kIOHIDEventTypeScroll = 6`).

use super::{HidEventHeader, HidWirePacket};

/// `kIOHIDEventTypeScroll`
pub const EVENT_TYPE_SCROLL: u32 = 6;

/// 28-byte `IOHIDScrollEventData` payload (three 16.16 signed fixed-point axes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HidScrollEventData {
    pub size: u32,
    pub event_type: u32,
    pub options: u32,
    pub depth: u8,
    pub reserved: [u8; 3],
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

/// 56-byte scroll / Digital Crown queue element.
#[repr(C, packed)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HidScrollElement {
    pub h: HidEventHeader,
    pub e: HidScrollEventData,
}

const _: [(); 28] = [(); std::mem::size_of::<HidScrollEventData>()];
const _: [(); 56] = [(); std::mem::size_of::<HidScrollElement>()];

unsafe impl HidWirePacket for HidScrollElement {}

/// Build a 56-byte [`HidScrollElement`] with `dx`/`dy` encoded in 16.16 fixed-point.
#[inline]
pub fn build_element(timestamp: u64, sender: u64, dx: f32, dy: f32) -> HidScrollElement {
    let fx = (dx.clamp(-32767.0, 32767.0) * 65536.0).round() as i32;
    let fy = (dy.clamp(-32767.0, 32767.0) * 65536.0).round() as i32;
    HidScrollElement {
        h: HidEventHeader::new(timestamp, sender, 1),
        e: HidScrollEventData {
            size: std::mem::size_of::<HidScrollEventData>() as u32,
            event_type: EVENT_TYPE_SCROLL,
            options: 0,
            depth: 0,
            reserved: [0; 3],
            x: fx,
            y: fy,
            z: 0,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_scroll_event_layout() {
        let el = build_element(99, 7, 1.5, -2.25);
        assert_eq!(el.as_wire_bytes().len(), 56);
        let event_type = el.e.event_type;
        let x = el.e.x;
        let y = el.e.y;
        assert_eq!(event_type, EVENT_TYPE_SCROLL);
        assert_eq!(x, (1.5 * 65536.0) as i32);
        assert_eq!(y, (-2.25 * 65536.0) as i32);
    }
}
