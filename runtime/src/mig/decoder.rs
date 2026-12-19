use super::ids::MachMsgDescriptorType;
use super::message::MachMessage;

/// Mach message port right dispositions (`mach/message.h`, `MACH_MSG_TYPE_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum PortDisposition {
    MoveReceive = 16,
    MoveSend = 17,
    MoveSendOnce = 18,
    CopySend = 19,
    MakeSend = 20,
    MakeSendOnce = 21,
    CopyReceive = 22,
    DisposeReceive = 24,
    DisposeSend = 25,
    DisposeSendOnce = 26,
}

impl PortDisposition {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            16 => Self::MoveReceive,
            17 => Self::MoveSend,
            18 => Self::MoveSendOnce,
            19 => Self::CopySend,
            20 => Self::MakeSend,
            21 => Self::MakeSendOnce,
            22 => Self::CopyReceive,
            24 => Self::DisposeReceive,
            25 => Self::DisposeSend,
            26 => Self::DisposeSendOnce,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }

    pub const fn descriptor_word(self) -> u32 {
        (self as u32) << 16
    }

    pub const fn is_send_right(self) -> bool {
        matches!(self, Self::MoveSend | Self::CopySend | Self::MakeSend)
    }
}

impl TryFrom<u32> for PortDisposition {
    type Error = ();

    fn try_from(raw: u32) -> Result<Self, Self::Error> {
        Self::from_raw(raw).ok_or(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortDescriptor {
    pub name: u32,
    pub disposition: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OolDescriptor {
    pub address: u64,
    pub size: u32,
    pub deallocate: bool,
    pub copy: u32,
    pub volatile: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OolPortsDescriptor {
    pub address: u64,
    pub count: u32,
    pub deallocate: bool,
    pub copy: u32,
    pub disposition: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuardedPortDescriptor {
    pub context: u64,
    pub name: u32,
    pub flags: u16,
    pub disposition: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MachDescriptor {
    Port(PortDescriptor),
    Ool(OolDescriptor),
    OolPorts(OolPortsDescriptor),
    GuardedPort(GuardedPortDescriptor),
}

impl MachDescriptor {
    pub const fn lp64_size(&self) -> usize {
        match self {
            Self::Port(_) => 12,
            Self::Ool(_) | Self::OolPorts(_) | Self::GuardedPort(_) => 16,
        }
    }
}

pub struct MigDecoder;

impl MigDecoder {
    /// Parse a 12-byte LP64 `mach_msg_port_descriptor_t` at `offset`.
    pub fn parse_port_descriptor(msg: &MachMessage<'_>, offset: usize) -> Option<PortDescriptor> {
        let name = msg.word(offset)?;
        let descriptor_type_and_disp = msg.word(offset + 8)?;
        let desc_type = descriptor_type_and_disp >> 24;
        let disposition = (descriptor_type_and_disp >> 16) & 0xff;
        if MachMsgDescriptorType::from_raw(desc_type) != Some(MachMsgDescriptorType::Port) {
            return None;
        }
        Some(PortDescriptor { name, disposition })
    }

    /// Parse a 16-byte LP64 `mach_msg_ool_descriptor_t` (normal or volatile) at `offset`.
    ///
    /// Layout (`mach/message.h`, LP64):
    /// - `+0..+8`: `address: u64`
    /// - `+8`: `deallocate: u8`
    /// - `+9`: `copy: u8`
    /// - `+10`: `pad1: u8`
    /// - `+11`: `type: u8` (`MACH_MSG_OOL_DESCRIPTOR = 1` or `MACH_MSG_OOL_VOLATILE_DESCRIPTOR = 3`)
    /// - `+12..+16`: `size: u32`
    pub fn parse_ool_descriptor(msg: &MachMessage<'_>, offset: usize) -> Option<OolDescriptor> {
        let address = msg.quad(offset)?;
        let meta = msg.word(offset + 8)?;
        let size = msg.word(offset + 12)?;
        let desc_type = MachMsgDescriptorType::from_raw(meta >> 24)?;
        let volatile = match desc_type {
            MachMsgDescriptorType::Ool => false,
            MachMsgDescriptorType::OolVolatile => true,
            _ => return None,
        };
        Some(OolDescriptor {
            address,
            size,
            deallocate: (meta & 0xff) != 0,
            copy: (meta >> 8) & 0xff,
            volatile,
        })
    }

    /// Parse a 16-byte LP64 `mach_msg_ool_ports_descriptor_t` at `offset`.
    pub fn parse_ool_ports_descriptor(
        msg: &MachMessage<'_>,
        offset: usize,
    ) -> Option<OolPortsDescriptor> {
        let address = msg.quad(offset)?;
        let meta = msg.word(offset + 8)?;
        let count = msg.word(offset + 12)?;
        if MachMsgDescriptorType::from_raw(meta >> 24) != Some(MachMsgDescriptorType::OolPorts) {
            return None;
        }
        Some(OolPortsDescriptor {
            address,
            count,
            deallocate: (meta & 0xff) != 0,
            copy: (meta >> 8) & 0xff,
            disposition: (meta >> 16) & 0xff,
        })
    }

    /// Parse a 16-byte LP64 `mach_msg_guarded_port_descriptor_t` at `offset`.
    pub fn parse_guarded_port_descriptor(
        msg: &MachMessage<'_>,
        offset: usize,
    ) -> Option<GuardedPortDescriptor> {
        let context = msg.quad(offset)?;
        let meta = msg.word(offset + 8)?;
        let name = msg.word(offset + 12)?;
        if MachMsgDescriptorType::from_raw(meta >> 24) != Some(MachMsgDescriptorType::GuardedPort) {
            return None;
        }
        Some(GuardedPortDescriptor {
            context,
            name,
            flags: (meta & 0xffff) as u16,
            disposition: (meta >> 16) & 0xff,
        })
    }

    /// Parse any LP64 Mach descriptor at `offset`, returning the descriptor and next byte offset.
    pub fn parse_descriptor(
        msg: &MachMessage<'_>,
        offset: usize,
    ) -> Option<(MachDescriptor, usize)> {
        let meta = msg.word(offset + 8)?;
        match MachMsgDescriptorType::from_raw(meta >> 24)? {
            MachMsgDescriptorType::Port => {
                let d = Self::parse_port_descriptor(msg, offset)?;
                Some((MachDescriptor::Port(d), offset + 12))
            }
            MachMsgDescriptorType::Ool | MachMsgDescriptorType::OolVolatile => {
                let d = Self::parse_ool_descriptor(msg, offset)?;
                Some((MachDescriptor::Ool(d), offset + 16))
            }
            MachMsgDescriptorType::OolPorts => {
                let d = Self::parse_ool_ports_descriptor(msg, offset)?;
                Some((MachDescriptor::OolPorts(d), offset + 16))
            }
            MachMsgDescriptorType::GuardedPort => {
                let d = Self::parse_guarded_port_descriptor(msg, offset)?;
                Some((MachDescriptor::GuardedPort(d), offset + 16))
            }
        }
    }

    /// Compute the byte offset immediately following all complex descriptors in `msg`.
    /// Returns `24` for simple messages.
    pub fn body_end_offset(msg: &MachMessage<'_>) -> Option<usize> {
        if !msg.is_complex() {
            return Some(24);
        }
        let count = msg.word(24)? as usize;
        if count > 64 {
            return None;
        }
        let mut cursor = 28usize;
        for _ in 0..count {
            let (_, next) = Self::parse_descriptor(msg, cursor)?;
            cursor = next;
        }
        (cursor <= msg.size).then_some(cursor)
    }
}
