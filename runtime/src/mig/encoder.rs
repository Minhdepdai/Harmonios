use super::decoder::PortDisposition;
use super::ids::MachMsgDescriptorType;
use super::message::NDR;

pub struct MigEncoder;

impl MigEncoder {
    pub fn write_word(buf: &mut [u8], offset: usize, value: u32) {
        if offset + 4 <= buf.len() {
            buf[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
    }

    pub fn write_quad(buf: &mut [u8], offset: usize, value: u64) {
        if offset + 8 <= buf.len() {
            buf[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        }
    }

    pub fn write_ndr(buf: &mut [u8], offset: usize) {
        if offset + 8 <= buf.len() {
            buf[offset..offset + 8].copy_from_slice(&NDR);
        }
    }

    pub fn write_header(
        buf: &mut [u8],
        bits: u32,
        size: u32,
        remote: u32,
        local: u32,
        voucher: u32,
        id: u32,
    ) {
        Self::write_word(buf, 0, bits);
        Self::write_word(buf, 4, size);
        Self::write_word(buf, 8, remote);
        Self::write_word(buf, 12, local);
        Self::write_word(buf, 16, voucher);
        Self::write_word(buf, 20, id);
    }

    /// Write a 12-byte LP64 `mach_msg_port_descriptor_t` at `offset`.
    pub fn write_port_descriptor(
        buf: &mut [u8],
        offset: usize,
        port: u32,
        disposition: PortDisposition,
    ) {
        Self::write_word(buf, offset, port);
        Self::write_word(buf, offset + 4, 0);
        Self::write_word(
            buf,
            offset + 8,
            MachMsgDescriptorType::Port.type_word() | disposition.descriptor_word(),
        );
    }

    /// Write a 16-byte LP64 `mach_msg_ool_descriptor_t` at `offset`.
    pub fn write_ool_descriptor(
        buf: &mut [u8],
        offset: usize,
        address: u64,
        size: u32,
        deallocate: bool,
        copy: u32,
        volatile: bool,
    ) {
        let desc_type = if volatile {
            MachMsgDescriptorType::OolVolatile
        } else {
            MachMsgDescriptorType::Ool
        };
        let meta = desc_type.type_word() | ((copy & 0xff) << 8) | u32::from(deallocate);
        Self::write_quad(buf, offset, address);
        Self::write_word(buf, offset + 8, meta);
        Self::write_word(buf, offset + 12, size);
    }

    /// Write a 16-byte LP64 `mach_msg_ool_ports_descriptor_t` at `offset`.
    pub fn write_ool_ports_descriptor(
        buf: &mut [u8],
        offset: usize,
        address: u64,
        count: u32,
        deallocate: bool,
        copy: u32,
        disposition: PortDisposition,
    ) {
        let meta = MachMsgDescriptorType::OolPorts.type_word()
            | disposition.descriptor_word()
            | ((copy & 0xff) << 8)
            | u32::from(deallocate);
        Self::write_quad(buf, offset, address);
        Self::write_word(buf, offset + 8, meta);
        Self::write_word(buf, offset + 12, count);
    }

    /// Write a 16-byte LP64 `mach_msg_guarded_port_descriptor_t` at `offset`.
    pub fn write_guarded_port_descriptor(
        buf: &mut [u8],
        offset: usize,
        context: u64,
        port: u32,
        flags: u16,
        disposition: PortDisposition,
    ) {
        let meta = MachMsgDescriptorType::GuardedPort.type_word()
            | disposition.descriptor_word()
            | u32::from(flags);
        Self::write_quad(buf, offset, context);
        Self::write_word(buf, offset + 8, meta);
        Self::write_word(buf, offset + 12, port);
    }
}
