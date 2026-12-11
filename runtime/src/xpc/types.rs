//! XPC wire protocol constants and value representations.
//!
//! Wire type IDs (`0x1000`..`0x1a000`) follow Apple's `libxpc` binary serializer
//! format (`XPC_MAGIC = "CPX@"`, `XPC_VERSION = 5`).

pub const XPC_MAGIC: u32 = 0x4058_5043; // "CPX@" in little-endian
pub const XPC_VERSION: u32 = 5;

pub const XPC_TYPE_NULL: u32 = 0x1000;
pub const XPC_TYPE_BOOL: u32 = 0x2000;
pub const XPC_TYPE_INT64: u32 = 0x3000;
pub const XPC_TYPE_UINT64: u32 = 0x4000;
pub const XPC_TYPE_DOUBLE: u32 = 0x5000;
pub const XPC_TYPE_POINTER: u32 = 0x6000;
pub const XPC_TYPE_DATE: u32 = 0x7000;
pub const XPC_TYPE_DATA: u32 = 0x8000;
pub const XPC_TYPE_STRING: u32 = 0x9000;
pub const XPC_TYPE_UUID: u32 = 0xa000;
pub const XPC_TYPE_FD: u32 = 0xb000;
pub const XPC_TYPE_SHMEM: u32 = 0xc000;
pub const XPC_TYPE_MACH_SEND: u32 = 0xd000;
pub const XPC_TYPE_ARRAY: u32 = 0xe000;
pub const XPC_TYPE_DICTIONARY: u32 = 0xf000;
pub const XPC_TYPE_ERROR: u32 = 0x10000;
pub const XPC_TYPE_CONNECTION: u32 = 0x11000;
pub const XPC_TYPE_ENDPOINT: u32 = 0x12000;
pub const XPC_TYPE_SERIALIZER: u32 = 0x13000;
pub const XPC_TYPE_PIPE: u32 = 0x14000;
pub const XPC_TYPE_MACH_RECV: u32 = 0x15000;
pub const XPC_TYPE_BUNDLE: u32 = 0x16000;
pub const XPC_TYPE_SERVICE: u32 = 0x17000;
pub const XPC_TYPE_SERVICE_INSTANCE: u32 = 0x18000;
pub const XPC_TYPE_ACTIVITY: u32 = 0x19000;
pub const XPC_TYPE_FILE_TRANSFER: u32 = 0x1a000;

/// Strongly-typed XPC wire object tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum XpcType {
    Null = XPC_TYPE_NULL,
    Bool = XPC_TYPE_BOOL,
    Int64 = XPC_TYPE_INT64,
    Uint64 = XPC_TYPE_UINT64,
    Double = XPC_TYPE_DOUBLE,
    Pointer = XPC_TYPE_POINTER,
    Date = XPC_TYPE_DATE,
    Data = XPC_TYPE_DATA,
    String = XPC_TYPE_STRING,
    Uuid = XPC_TYPE_UUID,
    Fd = XPC_TYPE_FD,
    Shmem = XPC_TYPE_SHMEM,
    MachSend = XPC_TYPE_MACH_SEND,
    Array = XPC_TYPE_ARRAY,
    Dictionary = XPC_TYPE_DICTIONARY,
    Error = XPC_TYPE_ERROR,
    Connection = XPC_TYPE_CONNECTION,
    Endpoint = XPC_TYPE_ENDPOINT,
    Serializer = XPC_TYPE_SERIALIZER,
    Pipe = XPC_TYPE_PIPE,
    MachRecv = XPC_TYPE_MACH_RECV,
    Bundle = XPC_TYPE_BUNDLE,
    Service = XPC_TYPE_SERVICE,
    ServiceInstance = XPC_TYPE_SERVICE_INSTANCE,
    Activity = XPC_TYPE_ACTIVITY,
    FileTransfer = XPC_TYPE_FILE_TRANSFER,
}

impl XpcType {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            XPC_TYPE_NULL => Self::Null,
            XPC_TYPE_BOOL => Self::Bool,
            XPC_TYPE_INT64 => Self::Int64,
            XPC_TYPE_UINT64 => Self::Uint64,
            XPC_TYPE_DOUBLE => Self::Double,
            XPC_TYPE_POINTER => Self::Pointer,
            XPC_TYPE_DATE => Self::Date,
            XPC_TYPE_DATA => Self::Data,
            XPC_TYPE_STRING => Self::String,
            XPC_TYPE_UUID => Self::Uuid,
            XPC_TYPE_FD => Self::Fd,
            XPC_TYPE_SHMEM => Self::Shmem,
            XPC_TYPE_MACH_SEND => Self::MachSend,
            XPC_TYPE_ARRAY => Self::Array,
            XPC_TYPE_DICTIONARY => Self::Dictionary,
            XPC_TYPE_ERROR => Self::Error,
            XPC_TYPE_CONNECTION => Self::Connection,
            XPC_TYPE_ENDPOINT => Self::Endpoint,
            XPC_TYPE_SERIALIZER => Self::Serializer,
            XPC_TYPE_PIPE => Self::Pipe,
            XPC_TYPE_MACH_RECV => Self::MachRecv,
            XPC_TYPE_BUNDLE => Self::Bundle,
            XPC_TYPE_SERVICE => Self::Service,
            XPC_TYPE_SERVICE_INSTANCE => Self::ServiceInstance,
            XPC_TYPE_ACTIVITY => Self::Activity,
            XPC_TYPE_FILE_TRANSFER => Self::FileTransfer,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Value<'a> {
    pub kind: u32,
    pub body: &'a [u8],
    pub count: u32,
}

impl Value<'_> {
    pub const fn xpc_type(&self) -> Option<XpcType> {
        XpcType::from_raw(self.kind)
    }
}
