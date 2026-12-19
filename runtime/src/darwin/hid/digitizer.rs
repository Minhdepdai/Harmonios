//! Digitizer / touch-screen HID sensor (`0x0D / 0x04`).

use super::{HidEventHeader, HidUsage, HidWirePacket};

/// Primary usage pair for the touch-screen digitizer service.
pub const USAGE: HidUsage = HidUsage::new(0x0D, 0x04);

/// 160-byte `IOHIDDigitizerEventData` payload.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HidDigitizerEventData {
    pub size: u32,
    pub event_type: u32,
    pub options: u32,
    pub depth: u8,
    pub reserved: [u8; 3],
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub transducer_index: u32,
    pub transducer_type: u32,
    pub identity: u32,
    pub event_mask: u32,
    pub child_event_mask: u32,
    pub button_mask: u32,
    pub tip_pressure: f64,
    pub barrel_pressure: f64,
    pub twist: f64,
    pub orientation_type: u32,
    pub pad: u32,
    pub quality: f64,
    pub density: f64,
    pub irregularity: f64,
    pub major_radius: f64,
    pub minor_radius: f64,
    pub accuracy: f64,
    pub generation: u32,
    pub will_update_mask: u32,
    pub did_update_mask: u32,
    pub pad2: u32,
}

/// 188-byte digitizer queue element.
#[repr(C, packed)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HidDigitizerElement {
    pub h: HidEventHeader,
    pub e: HidDigitizerEventData,
}

const _: [(); 160] = [(); std::mem::size_of::<HidDigitizerEventData>()];
const _: [(); 188] = [(); std::mem::size_of::<HidDigitizerElement>()];

unsafe impl HidWirePacket for HidDigitizerElement {}
