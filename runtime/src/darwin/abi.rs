//! Strongly-typed Darwin ARM64 syscall, Mach trap, error, and sub-operation enums.
//!
//! All enums carry an explicit primitive `#[repr(...)]` matching the XNU ABI so
//! decoding and dispatching compile to direct integer switches with zero runtime
//! overhead while preventing accidental cross-domain confusion (for example,
//! returning a BSD `Errno` where a Mach `KernReturn` is required).

/// ARM64 NZCV carry flag bit used by Darwin BSD syscalls to signal an errno result.
pub(crate) const CARRY: u64 = 1 << 29;

/// HarmonyOS application sandbox identity reported to Darwin guests.
pub(crate) const SANDBOX_UID: u64 = 2000;
pub(crate) const SANDBOX_GID: u64 = 20;

/// Darwin `AT_FDCWD` sentinel passed to `*at` syscalls.
pub(crate) const AT_FDCWD: i32 = -2;

/// Standard POSIX file descriptors and the first guest-allocated descriptor.
pub(crate) const STDOUT_FD: u32 = 1;
pub(crate) const STDERR_FD: u32 = 2;
pub(crate) const FIRST_REGULAR_FD: u64 = 3;

/// Maximum signal number accepted by `__pthread_kill` (Darwin `NSIG = 32`).
pub(crate) const MAX_SIGNAL_NUMBER: u64 = 32;

/// Darwin ARM64 16 KiB VM page mask and read/write protection mask.
pub(crate) const ARM64_PAGE_MASK: u64 = 0x3fff;
pub(crate) const VM_PROT_READ_WRITE: u32 = 3;

/// `mach_port_construct` option flags (`mach/port.h`).
pub(crate) const MPO_CONTEXT_AS_GUARD: u32 = 0x01;
pub(crate) const MPO_QLIMIT: u32 = 0x02;
pub(crate) const MPO_INSERT_SEND_RIGHT: u32 = 0x10;
pub(crate) const MPO_STRICT: u32 = 0x20;
#[allow(dead_code)]
pub(crate) const MPO_SERVICE_PORT: u32 = 0x0400;
#[allow(dead_code)]
pub(crate) const MPO_CONNECTION_PORT: u32 = 0x0800;
pub(crate) const MPO_REPLY_PORT: u32 = 0x1000;
pub(crate) const MPO_PORT_TYPE_MASK: u32 = 0x1c00;
#[allow(dead_code)]
pub(crate) const MPO_OPTIONS_MASK: u32 = 0x23ff;

/// `bsdthread_register` feature bitmasks returned to `libpthread` / `libdispatch`.
pub(crate) const PTHREAD_FEATURE_BASE: u64 = 0x4000_001e;
pub(crate) const PTHREAD_FEATURE_WORKLOOP: u64 = 0x80;

/// `bsdthread_register` validation bounds (`libpthread/kern/kern_internal.h`).
pub(crate) const MIN_PTHREAD_SIZE: u64 = 8;
pub(crate) const MAX_PTHREAD_SIZE: u64 = 32768;
pub(crate) const MIN_PTHREAD_REG_LEN: u64 = 36;
pub(crate) const MAX_PTHREAD_REG_LEN: u64 = 4096;
pub(crate) const PTHREAD_REG_COPYIN_SIZE: usize = 60;

/// `BSDTHREAD_CTL_QOS_MAX_PARALLELISM` validation constants.
pub(crate) const QOS_MAX_PARALLELISM_FLAGS_MASK: u64 = 0x3;
pub(crate) const QOS_PARALLELISM_REALTIME: u64 = 0x2;
pub(crate) const QOS_CLASS_MAX: u32 = 7;

/// `fcntl` file flag and record-lock constants (`sys/fcntl.h`).
pub(crate) const O_RDWR: u64 = 0x2;
pub(crate) const O_NONBLOCK: u64 = 0x4;
pub(crate) const PROTECTION_CLASS_D: u64 = 4;
pub(crate) const F_UNLCK: i16 = 2;
#[allow(dead_code)]
pub(crate) const FLOCK_L_TYPE_OFFSET: u64 = 20;

/// `work_interval_ctl` creation flags.
pub(crate) const WORK_INTERVAL_FLAG_JOINABLE: u32 = 0x1;

/// `host_create_mach_voucher_trap` recipe size upper bound (`MACH_VOUCHER_ATTR_MAX_RAW_RECIPE_ARRAY_SIZE`).
pub(crate) const MAX_VOUCHER_RECIPE_SIZE: i32 = 5120;

/// Darwin `struct statfs64` layout constants reported for the local APFS root.
pub(crate) const STATFS64_SIZE: usize = 2168;
#[allow(dead_code)]
pub(crate) const APFS_FS_TYPE: u32 = 0x19;
#[allow(dead_code)]
pub(crate) const MNT_LOCAL: u32 = 0x0000_1000;

/// Per-process fixed Mach identity port names (index in high bits, generation 3).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub(crate) enum IdentityPort {
    Task = 0x103,
    Thread = 0x203,
    Host = 0x303,
}

impl IdentityPort {
    pub(crate) const fn from_raw(raw: u32) -> Option<Self> {
        match raw {
            0x103 => Some(Self::Task),
            0x203 => Some(Self::Thread),
            0x303 => Some(Self::Host),
            _ => None,
        }
    }

    pub(crate) const fn raw(self) -> u32 {
        self as u32
    }

    pub(crate) const fn as_u64(self) -> u64 {
        self as u32 as u64
    }
}

impl TryFrom<u32> for IdentityPort {
    type Error = ();

    fn try_from(raw: u32) -> Result<Self, Self::Error> {
        Self::from_raw(raw).ok_or(())
    }
}

/// Host clock selector passed to the native `Clock` callback.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub(crate) enum ClockKind {
    Monotonic = 0,
    Continuous = 1,
    #[allow(dead_code)]
    Realtime = 2,
}

impl ClockKind {
    pub(crate) const fn raw(self) -> u32 {
        self as u32
    }
}

/// Mach port right selector (`mach/port.h`, `MACH_PORT_RIGHT_*`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub(crate) enum MachPortRight {
    Send = 0,
    Receive = 1,
    #[allow(dead_code)]
    SendOnce = 2,
    PortSet = 3,
    #[allow(dead_code)]
    DeadName = 4,
    #[allow(dead_code)]
    LabelH = 5,
}

impl MachPortRight {
    pub(crate) const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            0 => Self::Send,
            1 => Self::Receive,
            2 => Self::SendOnce,
            3 => Self::PortSet,
            4 => Self::DeadName,
            5 => Self::LabelH,
            _ => return None,
        })
    }

    pub(crate) const fn raw(self) -> u64 {
        self as u32 as u64
    }

    #[cfg(test)]
    pub(crate) const fn as_u32(self) -> u32 {
        self as u32
    }
}

/// Mach notification message IDs (`mach/notify.h`, `MACH_NOTIFY_*`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub(crate) enum MachNotifyId {
    PortDeleted = 65,
    /// `MACH_NOTIFY_SEND_POSSIBLE` (formerly `MACH_NOTIFY_MSG_ACCEPTED`).
    MsgAccepted = 66,
    PortDestroyed = 69,
    NoSenders = 70,
    SendOnce = 71,
    DeadName = 72,
}

impl MachNotifyId {
    pub(crate) const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            65 => Self::PortDeleted,
            66 => Self::MsgAccepted,
            69 => Self::PortDestroyed,
            70 => Self::NoSenders,
            71 => Self::SendOnce,
            72 => Self::DeadName,
            _ => return None,
        })
    }
}

/// Mach semaphore synchronization policies (`mach/sync_policy.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub(crate) enum SyncPolicy {
    Fifo = 0,
    #[allow(dead_code)]
    FixedPriority = 1,
    /// `SYNC_POLICY_REVERSED` / `SYNC_POLICY_LIFO`.
    Lifo = 2,
}

impl SyncPolicy {
    pub(crate) const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            0 => Self::Fifo,
            1 => Self::FixedPriority,
            2 => Self::Lifo,
            _ => return None,
        })
    }
}

/// Darwin BSD error numbers (`sys/errno.h`, complete `1..=ELAST (107)`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(dead_code)]
#[repr(u32)]
pub(crate) enum Errno {
    Eperm = 1,
    Enoent = 2,
    Esrch = 3,
    Eintr = 4,
    Eio = 5,
    Enxio = 6,
    E2big = 7,
    Enoexec = 8,
    Ebadf = 9,
    Echild = 10,
    Edeadlk = 11,
    Enomem = 12,
    Eacces = 13,
    Efault = 14,
    Enotblk = 15,
    Ebusy = 16,
    Eexist = 17,
    Exdev = 18,
    Enodev = 19,
    Enotdir = 20,
    Eisdir = 21,
    Einval = 22,
    Enfile = 23,
    Emfile = 24,
    Enotty = 25,
    Etxtbsy = 26,
    Efbig = 27,
    Enospc = 28,
    Espipe = 29,
    Erofs = 30,
    Emlink = 31,
    Epipe = 32,
    Edom = 33,
    Erange = 34,
    Eagain = 35,
    Einprogress = 36,
    Ealready = 37,
    Enotsock = 38,
    Edestaddrreq = 39,
    Emsgsize = 40,
    Eprototype = 41,
    Enoprotoopt = 42,
    Eprotonosupport = 43,
    Esocktnosupport = 44,
    Enotsup = 45,
    Epfnosupport = 46,
    Eafnosupport = 47,
    Eaddrinuse = 48,
    Eaddrnotavail = 49,
    Enetdown = 50,
    Enetunreach = 51,
    Enetreset = 52,
    Econnaborted = 53,
    Econnreset = 54,
    Enobufs = 55,
    Eisconn = 56,
    Enotconn = 57,
    Eshutdown = 58,
    Etoomanyrefs = 59,
    Etimedout = 60,
    Econnrefused = 61,
    Eloop = 62,
    Enametoolong = 63,
    Ehostdown = 64,
    Ehostunreach = 65,
    Enotempty = 66,
    Eproclim = 67,
    Eusers = 68,
    Edquot = 69,
    Estale = 70,
    Eremote = 71,
    Ebadrpc = 72,
    Erpcmismatch = 73,
    Eprogunavail = 74,
    Eprogmismatch = 75,
    Eprocunavail = 76,
    Enolck = 77,
    Enosys = 78,
    Eftype = 79,
    Eauth = 80,
    Eneedauth = 81,
    Epwroff = 82,
    Edeverr = 83,
    Eoverflow = 84,
    Ebadexec = 85,
    Ebadarch = 86,
    Eshlibvers = 87,
    Ebadmacho = 88,
    Ecanceled = 89,
    Eidrm = 90,
    Enomsg = 91,
    Eilseq = 92,
    Enoattr = 93,
    Ebadmsg = 94,
    Emultihop = 95,
    Enodata = 96,
    Enolink = 97,
    Enosr = 98,
    Enostr = 99,
    Eproto = 100,
    Etime = 101,
    Eopnotsupp = 102,
    Enopolicy = 103,
    Enotrecoverable = 104,
    Eownerdead = 105,
    Eqfull = 106,
    Enotcapable = 107,
}

impl Errno {
    #[allow(dead_code)]
    pub(crate) const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            1 => Self::Eperm,
            2 => Self::Enoent,
            3 => Self::Esrch,
            4 => Self::Eintr,
            5 => Self::Eio,
            6 => Self::Enxio,
            7 => Self::E2big,
            8 => Self::Enoexec,
            9 => Self::Ebadf,
            10 => Self::Echild,
            11 => Self::Edeadlk,
            12 => Self::Enomem,
            13 => Self::Eacces,
            14 => Self::Efault,
            15 => Self::Enotblk,
            16 => Self::Ebusy,
            17 => Self::Eexist,
            18 => Self::Exdev,
            19 => Self::Enodev,
            20 => Self::Enotdir,
            21 => Self::Eisdir,
            22 => Self::Einval,
            23 => Self::Enfile,
            24 => Self::Emfile,
            25 => Self::Enotty,
            26 => Self::Etxtbsy,
            27 => Self::Efbig,
            28 => Self::Enospc,
            29 => Self::Espipe,
            30 => Self::Erofs,
            31 => Self::Emlink,
            32 => Self::Epipe,
            33 => Self::Edom,
            34 => Self::Erange,
            35 => Self::Eagain,
            36 => Self::Einprogress,
            37 => Self::Ealready,
            38 => Self::Enotsock,
            39 => Self::Edestaddrreq,
            40 => Self::Emsgsize,
            41 => Self::Eprototype,
            42 => Self::Enoprotoopt,
            43 => Self::Eprotonosupport,
            44 => Self::Esocktnosupport,
            45 => Self::Enotsup,
            46 => Self::Epfnosupport,
            47 => Self::Eafnosupport,
            48 => Self::Eaddrinuse,
            49 => Self::Eaddrnotavail,
            50 => Self::Enetdown,
            51 => Self::Enetunreach,
            52 => Self::Enetreset,
            53 => Self::Econnaborted,
            54 => Self::Econnreset,
            55 => Self::Enobufs,
            56 => Self::Eisconn,
            57 => Self::Enotconn,
            58 => Self::Eshutdown,
            59 => Self::Etoomanyrefs,
            60 => Self::Etimedout,
            61 => Self::Econnrefused,
            62 => Self::Eloop,
            63 => Self::Enametoolong,
            64 => Self::Ehostdown,
            65 => Self::Ehostunreach,
            66 => Self::Enotempty,
            67 => Self::Eproclim,
            68 => Self::Eusers,
            69 => Self::Edquot,
            70 => Self::Estale,
            71 => Self::Eremote,
            72 => Self::Ebadrpc,
            73 => Self::Erpcmismatch,
            74 => Self::Eprogunavail,
            75 => Self::Eprogmismatch,
            76 => Self::Eprocunavail,
            77 => Self::Enolck,
            78 => Self::Enosys,
            79 => Self::Eftype,
            80 => Self::Eauth,
            81 => Self::Eneedauth,
            82 => Self::Epwroff,
            83 => Self::Edeverr,
            84 => Self::Eoverflow,
            85 => Self::Ebadexec,
            86 => Self::Ebadarch,
            87 => Self::Eshlibvers,
            88 => Self::Ebadmacho,
            89 => Self::Ecanceled,
            90 => Self::Eidrm,
            91 => Self::Enomsg,
            92 => Self::Eilseq,
            93 => Self::Enoattr,
            94 => Self::Ebadmsg,
            95 => Self::Emultihop,
            96 => Self::Enodata,
            97 => Self::Enolink,
            98 => Self::Enosr,
            99 => Self::Enostr,
            100 => Self::Eproto,
            101 => Self::Etime,
            102 => Self::Eopnotsupp,
            103 => Self::Enopolicy,
            104 => Self::Enotrecoverable,
            105 => Self::Eownerdead,
            106 => Self::Eqfull,
            107 => Self::Enotcapable,
            _ => return None,
        })
    }

    pub(crate) const fn code(self) -> u32 {
        self as u32
    }

    pub(crate) const fn as_u64(self) -> u64 {
        self as u32 as u64
    }
}

/// Mach kernel return codes (`mach/kern_return.h`, complete `0..=57` + `0x100`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(dead_code)]
#[repr(u32)]
pub(crate) enum KernReturn {
    Success = 0,
    InvalidAddress = 1,
    ProtectionFailure = 2,
    NoSpace = 3,
    InvalidArgument = 4,
    Failure = 5,
    ResourceShortage = 6,
    NotReceiver = 7,
    NoAccess = 8,
    MemoryFailure = 9,
    MemoryError = 10,
    AlreadyInSet = 11,
    NotInSet = 12,
    NameExists = 13,
    Aborted = 14,
    InvalidName = 15,
    InvalidTask = 16,
    InvalidRight = 17,
    InvalidValue = 18,
    UrefsOverflow = 19,
    InvalidCapability = 20,
    RightExists = 21,
    InvalidHost = 22,
    MemoryPresent = 23,
    MemoryDataMoved = 24,
    MemoryRestartCopy = 25,
    InvalidProcessorSet = 26,
    PolicyLimit = 27,
    InvalidPolicy = 28,
    InvalidObject = 29,
    AlreadyWaiting = 30,
    DefaultSet = 31,
    ExceptionProtected = 32,
    InvalidLedger = 33,
    InvalidMemoryControl = 34,
    InvalidSecurity = 35,
    NotDepressed = 36,
    Terminated = 37,
    LockSetDestroyed = 38,
    LockUnstable = 39,
    LockOwned = 40,
    LockOwnedSelf = 41,
    SemaphoreDestroyed = 42,
    RpcServerTerminated = 43,
    RpcTerminateOrphan = 44,
    RpcContinueOrphan = 45,
    NotSupported = 46,
    NodeDown = 47,
    NotWaiting = 48,
    OperationTimedOut = 49,
    CodesignError = 50,
    PolicyStatic = 51,
    InsufficientBufferSize = 52,
    Denied = 53,
    MissingKc = 54,
    InvalidKc = 55,
    NotFound = 56,
    InvalidGuardObjectSlot = 57,
    ReturnMax = 0x100,
}

impl KernReturn {
    pub(crate) const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            0 => Self::Success,
            1 => Self::InvalidAddress,
            2 => Self::ProtectionFailure,
            3 => Self::NoSpace,
            4 => Self::InvalidArgument,
            5 => Self::Failure,
            6 => Self::ResourceShortage,
            7 => Self::NotReceiver,
            8 => Self::NoAccess,
            9 => Self::MemoryFailure,
            10 => Self::MemoryError,
            11 => Self::AlreadyInSet,
            12 => Self::NotInSet,
            13 => Self::NameExists,
            14 => Self::Aborted,
            15 => Self::InvalidName,
            16 => Self::InvalidTask,
            17 => Self::InvalidRight,
            18 => Self::InvalidValue,
            19 => Self::UrefsOverflow,
            20 => Self::InvalidCapability,
            21 => Self::RightExists,
            22 => Self::InvalidHost,
            23 => Self::MemoryPresent,
            24 => Self::MemoryDataMoved,
            25 => Self::MemoryRestartCopy,
            26 => Self::InvalidProcessorSet,
            27 => Self::PolicyLimit,
            28 => Self::InvalidPolicy,
            29 => Self::InvalidObject,
            30 => Self::AlreadyWaiting,
            31 => Self::DefaultSet,
            32 => Self::ExceptionProtected,
            33 => Self::InvalidLedger,
            34 => Self::InvalidMemoryControl,
            35 => Self::InvalidSecurity,
            36 => Self::NotDepressed,
            37 => Self::Terminated,
            38 => Self::LockSetDestroyed,
            39 => Self::LockUnstable,
            40 => Self::LockOwned,
            41 => Self::LockOwnedSelf,
            42 => Self::SemaphoreDestroyed,
            43 => Self::RpcServerTerminated,
            44 => Self::RpcTerminateOrphan,
            45 => Self::RpcContinueOrphan,
            46 => Self::NotSupported,
            47 => Self::NodeDown,
            48 => Self::NotWaiting,
            49 => Self::OperationTimedOut,
            50 => Self::CodesignError,
            51 => Self::PolicyStatic,
            52 => Self::InsufficientBufferSize,
            53 => Self::Denied,
            54 => Self::MissingKc,
            55 => Self::InvalidKc,
            56 => Self::NotFound,
            57 => Self::InvalidGuardObjectSlot,
            0x100 => Self::ReturnMax,
            _ => return None,
        })
    }

    pub(crate) const fn code(self) -> u32 {
        self as u32
    }

    pub(crate) const fn as_u64(self) -> u64 {
        self as u32 as u64
    }
}

/// MIG protocol error codes (`mach/mig_errors.h`, complete `-300..=-309`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(dead_code)]
#[repr(i32)]
pub(crate) enum MigReturn {
    TypeError = -300,
    ReplyMismatch = -301,
    RemoteError = -302,
    BadId = -303,
    BadArguments = -304,
    NoReply = -305,
    Exception = -306,
    ArrayTooLarge = -307,
    ServerDied = -308,
    TrailerError = -309,
}

impl MigReturn {
    #[allow(dead_code)]
    pub(crate) const fn from_raw(raw: i32) -> Option<Self> {
        Some(match raw {
            -300 => Self::TypeError,
            -301 => Self::ReplyMismatch,
            -302 => Self::RemoteError,
            -303 => Self::BadId,
            -304 => Self::BadArguments,
            -305 => Self::NoReply,
            -306 => Self::Exception,
            -307 => Self::ArrayTooLarge,
            -308 => Self::ServerDied,
            -309 => Self::TrailerError,
            _ => return None,
        })
    }

    pub(crate) const fn code(self) -> u32 {
        self as i32 as u32
    }

    pub(crate) const fn as_i32(self) -> i32 {
        self as i32
    }
}

/// Mach IPC message return codes (`mach/message.h`, complete `MACH_SEND_*` / `MACH_RCV_*`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(dead_code)]
#[repr(u32)]
pub(crate) enum MachMsgReturn {
    Success = 0,
    SendInProgress = 0x1000_0001,
    SendInvalidData = 0x1000_0002,
    SendInvalidDest = 0x1000_0003,
    SendTimedOut = 0x1000_0004,
    SendInvalidVoucher = 0x1000_0005,
    SendInterrupted = 0x1000_0007,
    SendMsgTooSmall = 0x1000_0008,
    SendInvalidReply = 0x1000_0009,
    SendInvalidRight = 0x1000_000a,
    SendInvalidNotify = 0x1000_000b,
    SendInvalidMemory = 0x1000_000c,
    SendNoBuffer = 0x1000_000d,
    SendTooLarge = 0x1000_000e,
    SendInvalidType = 0x1000_000f,
    SendInvalidHeader = 0x1000_0010,
    SendInvalidTrailer = 0x1000_0011,
    SendInvalidContext = 0x1000_0012,
    SendInvalidOptions = 0x1000_0013,
    SendInvalidRtOolSize = 0x1000_0015,
    SendNoGrantDest = 0x1000_0016,
    SendMsgFiltered = 0x1000_0017,
    SendAuxTooSmall = 0x1000_0018,
    SendAuxTooLarge = 0x1000_0019,
    RcvInProgress = 0x1000_4001,
    RcvInvalidName = 0x1000_4002,
    RcvTimedOut = 0x1000_4003,
    RcvTooLarge = 0x1000_4004,
    RcvInterrupted = 0x1000_4005,
    RcvPortChanged = 0x1000_4006,
    RcvInvalidNotify = 0x1000_4007,
    RcvInvalidData = 0x1000_4008,
    RcvPortDied = 0x1000_4009,
    RcvInSet = 0x1000_400a,
    RcvHeaderError = 0x1000_400b,
    RcvBodyError = 0x1000_400c,
    RcvInvalidType = 0x1000_400d,
    RcvScatterSmall = 0x1000_400e,
    RcvInvalidTrailer = 0x1000_400f,
    RcvInProgressTimed = 0x1000_4011,
    RcvInvalidReply = 0x1000_4012,
    RcvInvalidArguments = 0x1000_4013,
}

impl MachMsgReturn {
    #[allow(dead_code)]
    pub(crate) const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            0 => Self::Success,
            0x1000_0001 => Self::SendInProgress,
            0x1000_0002 => Self::SendInvalidData,
            0x1000_0003 => Self::SendInvalidDest,
            0x1000_0004 => Self::SendTimedOut,
            0x1000_0005 => Self::SendInvalidVoucher,
            0x1000_0007 => Self::SendInterrupted,
            0x1000_0008 => Self::SendMsgTooSmall,
            0x1000_0009 => Self::SendInvalidReply,
            0x1000_000a => Self::SendInvalidRight,
            0x1000_000b => Self::SendInvalidNotify,
            0x1000_000c => Self::SendInvalidMemory,
            0x1000_000d => Self::SendNoBuffer,
            0x1000_000e => Self::SendTooLarge,
            0x1000_000f => Self::SendInvalidType,
            0x1000_0010 => Self::SendInvalidHeader,
            0x1000_0011 => Self::SendInvalidTrailer,
            0x1000_0012 => Self::SendInvalidContext,
            0x1000_0013 => Self::SendInvalidOptions,
            0x1000_0015 => Self::SendInvalidRtOolSize,
            0x1000_0016 => Self::SendNoGrantDest,
            0x1000_0017 => Self::SendMsgFiltered,
            0x1000_0018 => Self::SendAuxTooSmall,
            0x1000_0019 => Self::SendAuxTooLarge,
            0x1000_4001 => Self::RcvInProgress,
            0x1000_4002 => Self::RcvInvalidName,
            0x1000_4003 => Self::RcvTimedOut,
            0x1000_4004 => Self::RcvTooLarge,
            0x1000_4005 => Self::RcvInterrupted,
            0x1000_4006 => Self::RcvPortChanged,
            0x1000_4007 => Self::RcvInvalidNotify,
            0x1000_4008 => Self::RcvInvalidData,
            0x1000_4009 => Self::RcvPortDied,
            0x1000_400a => Self::RcvInSet,
            0x1000_400b => Self::RcvHeaderError,
            0x1000_400c => Self::RcvBodyError,
            0x1000_400d => Self::RcvInvalidType,
            0x1000_400e => Self::RcvScatterSmall,
            0x1000_400f => Self::RcvInvalidTrailer,
            0x1000_4011 => Self::RcvInProgressTimed,
            0x1000_4012 => Self::RcvInvalidReply,
            0x1000_4013 => Self::RcvInvalidArguments,
            _ => return None,
        })
    }

    pub(crate) const fn code(self) -> u32 {
        self as u32
    }
}

/// Darwin `fcntl(2)` command selectors (`sys/fcntl.h` + XNU `bsd/sys/fcntl_private.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u64)]
pub(crate) enum FcntlCommand {
    DupFd = 0,
    GetFd = 1,
    SetFd = 2,
    GetFl = 3,
    SetFl = 4,
    GetOwn = 5,
    SetOwn = 6,
    GetLk = 7,
    SetLk = 8,
    SetLkW = 9,
    SetLkWTimeout = 10,
    FlushData = 40,
    ChkClean = 41,
    Preallocate = 42,
    SetSize = 43,
    RdAdvise = 44,
    RdAhead = 45,
    NoCache = 48,
    Log2Phys = 49,
    GetPath = 50,
    FullFsync = 51,
    PathPkgCheck = 52,
    FreezeFs = 53,
    ThawFs = 54,
    GlobalNoCache = 55,
    OpenFrom = 56,
    UnlinkFrom = 57,
    CheckOpenEvt = 58,
    AddSigs = 59,
    MarkDependency = 60,
    AddFileSigs = 61,
    NoDirect = 62,
    GetProtectionClass = 63,
    SetProtectionClass = 64,
    Log2PhysExt = 65,
    GetLkPid = 66,
    DupFdCloexec = 67,
    SetStaticContent = 68,
    MoveDataExtents = 69,
    SetBackingStore = 70,
    GetPathMtmInfo = 71,
    GetCodeDir = 72,
    SetNoSigPipe = 73,
    GetNoSigPipe = 74,
    TranscodeKey = 75,
    SingleWriter = 76,
    GetProtectionLevel = 77,
    FindSigs = 78,
    GetDefaultProtLevel = 79,
    MakeCompressed = 80,
    SetGreedyMode = 81,
    SetIoType = 82,
    AddFileSigsForDyldSim = 83,
    Recycle = 84,
    BarrierFsync = 85,
    OfdSetLk = 90,
    OfdSetLkW = 91,
    OfdGetLk = 92,
    OfdSetLkWTimeout = 93,
    OfdGetLkPid = 94,
    SetConfined = 95,
    GetConfined = 96,
    AddFileSigsReturn = 97,
    CheckLv = 98,
    PunchHole = 99,
    TrimActiveFile = 100,
    SpeculativeRead = 101,
    GetPathNoFirmlink = 102,
    AddFileSigsInfo = 103,
    AddFileSuppl = 104,
    GetSigsInfo = 105,
    SetLease = 106,
    GetLease = 107,
    AssertBgAccess = 108,
    ReleaseBgAccess = 109,
    TransferExtents = 110,
    AttributionTag = 111,
    NoCacheExt = 112,
    AddSigsMainBinary = 113,
    DupFdClofork = 115,
    RdAdviseV = 116,
}

impl FcntlCommand {
    pub(crate) const fn from_raw(raw: u64) -> Option<Self> {
        Some(match raw {
            0 => Self::DupFd,
            1 => Self::GetFd,
            2 => Self::SetFd,
            3 => Self::GetFl,
            4 => Self::SetFl,
            5 => Self::GetOwn,
            6 => Self::SetOwn,
            7 => Self::GetLk,
            8 => Self::SetLk,
            9 => Self::SetLkW,
            10 => Self::SetLkWTimeout,
            40 => Self::FlushData,
            41 => Self::ChkClean,
            42 => Self::Preallocate,
            43 => Self::SetSize,
            44 => Self::RdAdvise,
            45 => Self::RdAhead,
            48 => Self::NoCache,
            49 => Self::Log2Phys,
            50 => Self::GetPath,
            51 => Self::FullFsync,
            52 => Self::PathPkgCheck,
            53 => Self::FreezeFs,
            54 => Self::ThawFs,
            55 => Self::GlobalNoCache,
            56 => Self::OpenFrom,
            57 => Self::UnlinkFrom,
            58 => Self::CheckOpenEvt,
            59 => Self::AddSigs,
            60 => Self::MarkDependency,
            61 => Self::AddFileSigs,
            62 => Self::NoDirect,
            63 => Self::GetProtectionClass,
            64 => Self::SetProtectionClass,
            65 => Self::Log2PhysExt,
            66 => Self::GetLkPid,
            67 => Self::DupFdCloexec,
            68 => Self::SetStaticContent,
            69 => Self::MoveDataExtents,
            70 => Self::SetBackingStore,
            71 => Self::GetPathMtmInfo,
            72 => Self::GetCodeDir,
            73 => Self::SetNoSigPipe,
            74 => Self::GetNoSigPipe,
            75 => Self::TranscodeKey,
            76 => Self::SingleWriter,
            77 => Self::GetProtectionLevel,
            78 => Self::FindSigs,
            79 => Self::GetDefaultProtLevel,
            80 => Self::MakeCompressed,
            81 => Self::SetGreedyMode,
            82 => Self::SetIoType,
            83 => Self::AddFileSigsForDyldSim,
            84 => Self::Recycle,
            85 => Self::BarrierFsync,
            90 => Self::OfdSetLk,
            91 => Self::OfdSetLkW,
            92 => Self::OfdGetLk,
            93 => Self::OfdSetLkWTimeout,
            94 => Self::OfdGetLkPid,
            95 => Self::SetConfined,
            96 => Self::GetConfined,
            97 => Self::AddFileSigsReturn,
            98 => Self::CheckLv,
            99 => Self::PunchHole,
            100 => Self::TrimActiveFile,
            101 => Self::SpeculativeRead,
            102 => Self::GetPathNoFirmlink,
            103 => Self::AddFileSigsInfo,
            104 => Self::AddFileSuppl,
            105 => Self::GetSigsInfo,
            106 => Self::SetLease,
            107 => Self::GetLease,
            108 => Self::AssertBgAccess,
            109 => Self::ReleaseBgAccess,
            110 => Self::TransferExtents,
            111 => Self::AttributionTag,
            112 => Self::NoCacheExt,
            113 => Self::AddSigsMainBinary,
            115 => Self::DupFdClofork,
            116 => Self::RdAdviseV,
            _ => return None,
        })
    }

    pub(crate) const fn raw(self) -> u64 {
        self as u64
    }
}

/// `__work_interval_ctl` operation selectors (`bsd/sys/work_interval.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u64)]
pub(crate) enum WorkIntervalOp {
    Create = 1,
    Destroy = 2,
    Notify = 3,
    Create2 = 4,
    Join = 5,
    GetFlags = 6,
    InstanceCreate = 7,
    InstanceUpdate = 8,
    GetFlagsFromPort = 9,
    SetName = 10,
    SetWorkloadId = 11,
}

impl WorkIntervalOp {
    pub(crate) const fn from_raw(raw: u64) -> Option<Self> {
        Some(match raw {
            1 => Self::Create,
            2 => Self::Destroy,
            3 => Self::Notify,
            4 => Self::Create2,
            5 => Self::Join,
            6 => Self::GetFlags,
            7 => Self::InstanceCreate,
            8 => Self::InstanceUpdate,
            9 => Self::GetFlagsFromPort,
            10 => Self::SetName,
            11 => Self::SetWorkloadId,
            _ => return None,
        })
    }
}

/// `workq_kernreturn` operation selectors (`bsd/pthread/workqueue_syscalls.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u64)]
pub(crate) enum WorkqOp {
    ThreadReturn = 0x4,
    QueueNewSpiSupp = 0x10,
    QueueReqThreads = 0x20,
    QueueReqThreads2 = 0x30,
    ThreadKeventReturn = 0x40,
    SetEventManagerPriority = 0x80,
    ThreadWorkloopReturn = 0x100,
    ShouldNarrow = 0x200,
    SetupDispatch = 0x400,
}

impl WorkqOp {
    pub(crate) const fn from_raw(raw: u64) -> Option<Self> {
        Some(match raw {
            0x4 => Self::ThreadReturn,
            0x10 => Self::QueueNewSpiSupp,
            0x20 => Self::QueueReqThreads,
            0x30 => Self::QueueReqThreads2,
            0x40 => Self::ThreadKeventReturn,
            0x80 => Self::SetEventManagerPriority,
            0x100 => Self::ThreadWorkloopReturn,
            0x200 => Self::ShouldNarrow,
            0x400 => Self::SetupDispatch,
            _ => return None,
        })
    }
}

/// `__bsdthread_ctl` command selectors (`bsd/pthread/bsdthread_private.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u64)]
pub(crate) enum BsdthreadCtlOp {
    SetQos = 0x10,
    GetQos = 0x20,
    QosOverrideStart = 0x40,
    QosOverrideEnd = 0x80,
    SetSelf = 0x100,
    QosOverrideReset = 0x200,
    QosOverrideDispatch = 0x400,
    QosDispatchAsynchronousOverrideAdd = 0x401,
    QosDispatchAsynchronousOverrideReset = 0x402,
    QosMaxParallelism = 0x800,
    WorkqAllowKill = 0x1000,
    DispatchApplyAttr = 0x2000,
    WorkqAllowSigmask = 0x4000,
}

impl BsdthreadCtlOp {
    pub(crate) const fn from_raw(raw: u64) -> Option<Self> {
        Some(match raw {
            0x10 => Self::SetQos,
            0x20 => Self::GetQos,
            0x40 => Self::QosOverrideStart,
            0x80 => Self::QosOverrideEnd,
            0x100 => Self::SetSelf,
            0x200 => Self::QosOverrideReset,
            0x400 => Self::QosOverrideDispatch,
            0x401 => Self::QosDispatchAsynchronousOverrideAdd,
            0x402 => Self::QosDispatchAsynchronousOverrideReset,
            0x800 => Self::QosMaxParallelism,
            0x1000 => Self::WorkqAllowKill,
            0x2000 => Self::DispatchApplyAttr,
            0x4000 => Self::WorkqAllowSigmask,
            _ => return None,
        })
    }
}

/// ARM64 machine-dependent fast-trap selectors (`x3` when `w16 == i32::MIN`,
/// `osfmk/arm64/machine_routines.c::platform_syscall`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u64)]
pub(crate) enum Arm64MachineOp {
    /// Legacy I-Cache flush (removed no-op in XNU ARM64).
    IcacheFlush = 0,
    /// Legacy D-Cache flush (removed no-op in XNU ARM64).
    DcacheFlush = 1,
    ThreadFastSetCthreadSelf = 2,
    ThreadFastGetCthreadSelf = 3,
}

impl Arm64MachineOp {
    pub(crate) const fn from_raw(raw: u64) -> Option<Self> {
        Some(match raw {
            0 => Self::IcacheFlush,
            1 => Self::DcacheFlush,
            2 => Self::ThreadFastSetCthreadSelf,
            3 => Self::ThreadFastGetCthreadSelf,
            _ => return None,
        })
    }
}

/// Unified Darwin ARM64 trap / syscall table (`w16` register).
///
/// Positive values follow XNU `bsd/kern/syscalls.master`, negative values follow
/// XNU `osfmk/kern/syscall_sw.c`, and `i32::MIN` (`0x8000_0000`) is the ARM64
/// machine-dependent fast trap.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(clippy::enum_variant_names)]
#[repr(i32)]
pub(crate) enum Syscall {
    // ARM64 machine-dependent fast trap.
    Arm64MachineTrap = i32::MIN,

    // Mach traps (negative).
    IokitUserClientTrap = -100,
    DebugControlPortForPid = -96,
    MkTimerArmLeeway = -95,
    MkTimerCancel = -94,
    MkTimerArm = -93,
    MkTimerDestroy = -92,
    MkTimerCreate = -91,
    MachWaitUntil = -90,
    MachTimebaseInfo = -89,
    ExclavesCtl = -88,
    MachPortRequestNotification = -77,
    MachPortType = -76,
    MachVoucherExtractAttrRecipe = -72,
    HostCreateMachVoucher = -70,
    MachVmReclaimUpdateKernelAccounting = -63,
    ClockSleep = -62,
    ThreadSwitch = -61,
    Swtch = -60,
    SwtchPri = -59,
    PfzExit = -58,
    MacxBackingStoreRecovery = -53,
    MacxBackingStoreSuspend = -52,
    MacxTriggers = -51,
    ThreadGetSpecialReplyPort = -50,
    MacxSwapoff = -49,
    MacxSwapon = -48,
    MachMsg2 = -47,
    PidForTask = -46,
    TaskForPid = -45,
    TaskNameForPid = -44,
    MachGenerateActivityId = -43,
    MachPortUnguard = -42,
    MachPortGuard = -41,
    MachPortGetAttributes = -40,
    SemaphoreTimedwaitSignal = -39,
    SemaphoreTimedwait = -38,
    SemaphoreWaitSignal = -37,
    SemaphoreWait = -36,
    SemaphoreSignalThread = -35,
    SemaphoreSignalAll = -34,
    SemaphoreSignal = -33,
    MachMsgOverwrite = -32,
    MachMsg = -31,
    HostSelf = -29,
    TaskSelf = -28,
    ThreadSelf = -27,
    MachReplyPort = -26,
    MachPortDestruct = -25,
    MachPortConstruct = -24,
    MachPortExtractMember = -23,
    MachPortInsertMember = -22,
    MachPortInsertRight = -21,
    MachPortMoveMember = -20,
    MachPortModRefs = -19,
    MachPortDeallocate = -18,
    MachPortAllocate = -16,
    MachVmMap = -15,
    MachVmProtect = -14,
    TaskDyldProcessInfoNotifyGet = -13,
    MachVmDeallocate = -12,
    MachVmPurgableControl = -11,
    MachVmAllocate = -10,
    MachContinuousTime = -4,
    MachAbsoluteTime = -3,

    // BSD syscalls (positive, complete iOS 27.0 `sys/syscall.h` 1..=557).
    Exit = 1,
    Fork = 2,
    Read = 3,
    Write = 4,
    Open = 5,
    Close = 6,
    Wait4 = 7,
    Link = 9,
    Unlink = 10,
    Chdir = 12,
    Fchdir = 13,
    Mknod = 14,
    Chmod = 15,
    Chown = 16,
    Getfsstat = 18,
    Getpid = 20,
    Setuid = 23,
    Getuid = 24,
    Geteuid = 25,
    Ptrace = 26,
    Recvmsg = 27,
    Sendmsg = 28,
    Recvfrom = 29,
    Accept = 30,
    Getpeername = 31,
    Getsockname = 32,
    Access = 33,
    Chflags = 34,
    Fchflags = 35,
    Sync = 36,
    Kill = 37,
    CrossarchTrap = 38,
    Getppid = 39,
    Dup = 41,
    Pipe = 42,
    Getegid = 43,
    Sigaction = 46,
    Getgid = 47,
    Sigprocmask = 48,
    Getlogin = 49,
    Setlogin = 50,
    Acct = 51,
    Sigpending = 52,
    Sigaltstack = 53,
    Ioctl = 54,
    Reboot = 55,
    Revoke = 56,
    Symlink = 57,
    Readlink = 58,
    Execve = 59,
    Umask = 60,
    Chroot = 61,
    Msync = 65,
    Vfork = 66,
    OslogCoprocReg = 67,
    OslogCoproc = 68,
    Munmap = 73,
    Mprotect = 74,
    Madvise = 75,
    Mincore = 78,
    Getgroups = 79,
    Setgroups = 80,
    Getpgrp = 81,
    Setpgid = 82,
    Setitimer = 83,
    Swapon = 85,
    Getitimer = 86,
    Getdtablesize = 89,
    Dup2 = 90,
    Fcntl = 92,
    Select = 93,
    Fsync = 95,
    Setpriority = 96,
    Socket = 97,
    Connect = 98,
    Getpriority = 100,
    Bind = 104,
    Setsockopt = 105,
    Listen = 106,
    Sigsuspend = 111,
    Gettimeofday = 116,
    Getrusage = 117,
    Getsockopt = 118,
    Readv = 120,
    Writev = 121,
    Settimeofday = 122,
    Fchown = 123,
    Fchmod = 124,
    Setreuid = 126,
    Setregid = 127,
    Rename = 128,
    Flock = 131,
    Mkfifo = 132,
    Sendto = 133,
    Shutdown = 134,
    Socketpair = 135,
    Mkdir = 136,
    Rmdir = 137,
    Utimes = 138,
    Futimes = 139,
    Adjtime = 140,
    Gethostuuid = 142,
    Setsid = 147,
    Pipe2 = 148,
    Dup3 = 149,
    Getpgid = 151,
    Setprivexec = 152,
    Pread = 153,
    Pwrite = 154,
    Nfssvc = 155,
    Statfs = 157,
    Fstatfs = 158,
    Unmount = 159,
    Getfh = 161,
    Funmount = 164,
    Quotactl = 165,
    Mount = 167,
    Csops = 169,
    CsopsAudittoken = 170,
    Waitid = 173,
    KdebugTypefilter = 177,
    KdebugTraceString = 178,
    KdebugTrace64 = 179,
    KdebugTrace = 180,
    Setgid = 181,
    Setegid = 182,
    Seteuid = 183,
    Sigreturn = 184,
    PanicWithData = 185,
    ThreadSelfcounts = 186,
    Fdatasync = 187,
    Stat = 188,
    Fstat = 189,
    Lstat = 190,
    Pathconf = 191,
    Fpathconf = 192,
    Getrlimit = 194,
    Setrlimit = 195,
    Getdirentries = 196,
    Mmap = 197,
    Lseek = 199,
    Truncate = 200,
    Ftruncate = 201,
    Sysctl = 202,
    Mlock = 203,
    Munlock = 204,
    Undelete = 205,
    Fchflagsat = 214,
    Getumask = 215,
    OpenDprotectedNp = 216,
    FsgetpathExt = 217,
    OpenatDprotectedNp = 218,
    Getattrlist = 220,
    Setattrlist = 221,
    Getdirentriesattr = 222,
    Exchangedata = 223,
    Searchfs = 225,
    Delete = 226,
    Copyfile = 227,
    Fgetattrlist = 228,
    Fsetattrlist = 229,
    Poll = 230,
    Getxattr = 234,
    Fgetxattr = 235,
    Setxattr = 236,
    Fsetxattr = 237,
    Removexattr = 238,
    Fremovexattr = 239,
    Listxattr = 240,
    Flistxattr = 241,
    Fsctl = 242,
    Initgroups = 243,
    PosixSpawn = 244,
    Ffsctl = 245,
    AioReadv = 246,
    AioWritev = 247,
    Fhopen = 248,
    Fsctlat = 249,
    Minherit = 250,
    Semsys = 251,
    Msgsys = 252,
    Shmsys = 253,
    Semctl = 254,
    Semget = 255,
    Semop = 256,
    Msgctl = 258,
    Msgget = 259,
    Msgsnd = 260,
    Msgrcv = 261,
    Shmat = 262,
    Shmctl = 263,
    Shmdt = 264,
    Shmget = 265,
    ShmOpen = 266,
    ShmUnlink = 267,
    SemOpen = 268,
    SemClose = 269,
    SemUnlink = 270,
    SemWait = 271,
    SemTrywait = 272,
    SemPost = 273,
    Sysctlbyname = 274,
    OpenExtended = 277,
    UmaskExtended = 278,
    StatExtended = 279,
    LstatExtended = 280,
    FstatExtended = 281,
    ChmodExtended = 282,
    FchmodExtended = 283,
    AccessExtended = 284,
    Settid = 285,
    Gettid = 286,
    Setsgroups = 287,
    Getsgroups = 288,
    Setwgroups = 289,
    Getwgroups = 290,
    MkfifoExtended = 291,
    MkdirExtended = 292,
    Identitysvc = 293,
    SharedRegionCheckNp = 294,
    VmPressureMonitor = 296,
    PsynchRwLongrdlock = 297,
    PsynchRwYieldwrlock = 298,
    PsynchRwDowngrade = 299,
    PsynchRwUpgrade = 300,
    PsynchMutexwait = 301,
    PsynchMutexdrop = 302,
    PsynchCvbroad = 303,
    PsynchCvsignal = 304,
    PsynchCvwait = 305,
    PsynchRwRdlock = 306,
    PsynchRwWrlock = 307,
    PsynchRwUnlock = 308,
    PsynchRwUnlock2 = 309,
    Getsid = 310,
    SettidWithPid = 311,
    PsynchCvclrprepost = 312,
    AioFsync = 313,
    AioReturn = 314,
    AioSuspend = 315,
    AioCancel = 316,
    AioError = 317,
    AioRead = 318,
    AioWrite = 319,
    LioListio = 320,
    Iopolicysys = 322,
    ProcessPolicy = 323,
    Mlockall = 324,
    Munlockall = 325,
    Issetugid = 327,
    PthreadKill = 328,
    PthreadSigmask = 329,
    Sigwait = 330,
    DisableThreadsignal = 331,
    PthreadMarkcancel = 332,
    PthreadCanceled = 333,
    SemwaitSignal = 334,
    ProcInfo = 336,
    Sendfile = 337,
    Stat64 = 338,
    Fstat64 = 339,
    Lstat64 = 340,
    Stat64Extended = 341,
    Lstat64Extended = 342,
    Fstat64Extended = 343,
    Getdirentries64 = 344,
    Statfs64 = 345,
    Fstatfs64 = 346,
    Getfsstat64 = 347,
    PthreadChdir = 348,
    PthreadFchdir = 349,
    Audit = 350,
    Auditon = 351,
    GuardedFtruncateNp = 352,
    Getauid = 353,
    Setauid = 354,
    GetauditAddr = 357,
    SetauditAddr = 358,
    Auditctl = 359,
    BsdthreadCreate = 360,
    BsdthreadTerminate = 361,
    Kqueue = 362,
    Kevent = 363,
    Lchown = 364,
    BsdthreadRegister = 366,
    WorkqOpen = 367,
    WorkqKernreturn = 368,
    Kevent64 = 369,
    ThreadSelfid = 372,
    Ledger = 373,
    KeventQos = 374,
    KeventId = 375,
    MacExecve = 380,
    MacSyscall = 381,
    MacGetFile = 382,
    MacSetFile = 383,
    MacGetLink = 384,
    MacSetLink = 385,
    MacGetProc = 386,
    MacSetProc = 387,
    MacGetFd = 388,
    MacSetFd = 389,
    MacGetPid = 390,
    Pselect = 394,
    PselectNocancel = 395,
    ReadNocancel = 396,
    WriteNocancel = 397,
    OpenNocancel = 398,
    CloseNocancel = 399,
    Wait4Nocancel = 400,
    RecvmsgNocancel = 401,
    SendmsgNocancel = 402,
    RecvfromNocancel = 403,
    AcceptNocancel = 404,
    MsyncNocancel = 405,
    FcntlNocancel = 406,
    SelectNocancel = 407,
    FsyncNocancel = 408,
    ConnectNocancel = 409,
    SigsuspendNocancel = 410,
    ReadvNocancel = 411,
    WritevNocancel = 412,
    SendtoNocancel = 413,
    PreadNocancel = 414,
    PwriteNocancel = 415,
    WaitidNocancel = 416,
    PollNocancel = 417,
    MsgsndNocancel = 418,
    MsgrcvNocancel = 419,
    SemWaitNocancel = 420,
    AioSuspendNocancel = 421,
    SigwaitNocancel = 422,
    SemwaitSignalNocancel = 423,
    MacMount = 424,
    MacGetMount = 425,
    MacGetfsstat = 426,
    Fsgetpath = 427,
    AuditSessionSelf = 428,
    AuditSessionJoin = 429,
    FileportMakeport = 430,
    FileportMakefd = 431,
    AuditSessionPort = 432,
    PidSuspend = 433,
    PidResume = 434,
    PidHibernate = 435,
    PidShutdownSockets = 436,
    KasInfo = 439,
    MemorystatusControl = 440,
    GuardedOpenNp = 441,
    GuardedCloseNp = 442,
    GuardedKqueueNp = 443,
    ChangeFdguardNp = 444,
    Usrctl = 445,
    ProcRlimitControl = 446,
    Connectx = 447,
    Disconnectx = 448,
    Peeloff = 449,
    SocketDelegate = 450,
    Telemetry = 451,
    ProcUuidPolicy = 452,
    MemorystatusGetLevel = 453,
    SystemOverride = 454,
    VfsPurge = 455,
    SfiCtl = 456,
    SfiPidctl = 457,
    Coalition = 458,
    CoalitionInfo = 459,
    NecpMatchPolicy = 460,
    Getattrlistbulk = 461,
    Clonefileat = 462,
    Openat = 463,
    OpenatNocancel = 464,
    Renameat = 465,
    Faccessat = 466,
    Fchmodat = 467,
    Fchownat = 468,
    Fstatat = 469,
    Fstatat64 = 470,
    Linkat = 471,
    Unlinkat = 472,
    Readlinkat = 473,
    Symlinkat = 474,
    Mkdirat = 475,
    Getattrlistat = 476,
    ProcTraceLog = 477,
    BsdthreadCtl = 478,
    OpenbyidNp = 479,
    RecvmsgX = 480,
    SendmsgX = 481,
    ThreadSelfusage = 482,
    Csrctl = 483,
    GuardedOpenDprotectedNp = 484,
    GuardedWriteNp = 485,
    GuardedPwriteNp = 486,
    GuardedWritevNp = 487,
    RenameatxNp = 488,
    MremapEncrypted = 489,
    NetagentTrigger = 490,
    StackSnapshotWithConfig = 491,
    Microstackshot = 492,
    GrabPgoData = 493,
    Persona = 494,
    MachEventlinkSignal = 496,
    MachEventlinkWaitUntil = 497,
    MachEventlinkSignalWaitUntil = 498,
    WorkIntervalCtl = 499,
    Getentropy = 500,
    NecpOpen = 501,
    NecpClientAction = 502,
    NexusOpen = 503,
    NexusRegister = 504,
    NexusDeregister = 505,
    NexusCreate = 506,
    NexusDestroy = 507,
    NexusGetOpt = 508,
    NexusSetOpt = 509,
    ChannelOpen = 510,
    ChannelGetInfo = 511,
    ChannelSync = 512,
    ChannelGetOpt = 513,
    ChannelSetOpt = 514,
    UlockWait = 515,
    UlockWake = 516,
    Fclonefileat = 517,
    FsSnapshot = 518,
    RegisterUexcHandler = 519,
    TerminateWithPayload = 520,
    AbortWithPayload = 521,
    NecpSessionOpen = 522,
    NecpSessionAction = 523,
    Setattrlistat = 524,
    NetQosGuideline = 525,
    Fmount = 526,
    NtpAdjtime = 527,
    NtpGettime = 528,
    OsFaultWithPayload = 529,
    KqueueWorkloopCtl = 530,
    MachBridgeRemoteTime = 531,
    CoalitionLedger = 532,
    LogData = 533,
    MemorystatusAvailableMemory = 534,
    ObjcBpAssistCfgNp = 535,
    SharedRegionMapAndSlide2Np = 536,
    PivotRoot = 537,
    TaskInspectForPid = 538,
    TaskReadForPid = 539,
    Preadv = 540,
    Pwritev = 541,
    PreadvNocancel = 542,
    PwritevNocancel = 543,
    UlockWait2 = 544,
    ProcInfoExtendedId = 545,
    TrackerAction = 546,
    DebugSyscallReject = 547,
    DebugSyscallRejectConfig = 548,
    Graftdmg = 549,
    MapWithLinkingNp = 550,
    Freadlink = 551,
    RecordSystemEvent = 552,
    Mkfifoat = 553,
    Mknodat = 554,
    Ungraftdmg = 555,
    CoalitionPolicySet = 556,
    CoalitionPolicyGet = 557,
}

impl Syscall {
    pub(crate) const fn from_raw(raw: i32) -> Option<Self> {
        Some(match raw {
            i32::MIN => Self::Arm64MachineTrap,
            -100 => Self::IokitUserClientTrap,
            -96 => Self::DebugControlPortForPid,
            -95 => Self::MkTimerArmLeeway,
            -94 => Self::MkTimerCancel,
            -93 => Self::MkTimerArm,
            -92 => Self::MkTimerDestroy,
            -91 => Self::MkTimerCreate,
            -90 => Self::MachWaitUntil,
            -89 => Self::MachTimebaseInfo,
            -88 => Self::ExclavesCtl,
            -77 => Self::MachPortRequestNotification,
            -76 => Self::MachPortType,
            -72 => Self::MachVoucherExtractAttrRecipe,
            -70 => Self::HostCreateMachVoucher,
            -63 => Self::MachVmReclaimUpdateKernelAccounting,
            -62 => Self::ClockSleep,
            -61 => Self::ThreadSwitch,
            -60 => Self::Swtch,
            -59 => Self::SwtchPri,
            -58 => Self::PfzExit,
            -54 | -51 => Self::MacxTriggers,
            -53 => Self::MacxBackingStoreRecovery,
            -52 => Self::MacxBackingStoreSuspend,
            -50 => Self::ThreadGetSpecialReplyPort,
            -49 => Self::MacxSwapoff,
            -48 => Self::MacxSwapon,
            -47 => Self::MachMsg2,
            -46 => Self::PidForTask,
            -45 => Self::TaskForPid,
            -44 => Self::TaskNameForPid,
            -43 => Self::MachGenerateActivityId,
            -42 => Self::MachPortUnguard,
            -41 => Self::MachPortGuard,
            -40 => Self::MachPortGetAttributes,
            -39 => Self::SemaphoreTimedwaitSignal,
            -38 => Self::SemaphoreTimedwait,
            -37 => Self::SemaphoreWaitSignal,
            -36 => Self::SemaphoreWait,
            -35 => Self::SemaphoreSignalThread,
            -34 => Self::SemaphoreSignalAll,
            -33 => Self::SemaphoreSignal,
            -32 => Self::MachMsgOverwrite,
            -31 => Self::MachMsg,
            -29 => Self::HostSelf,
            -28 => Self::TaskSelf,
            -27 => Self::ThreadSelf,
            -26 => Self::MachReplyPort,
            -25 => Self::MachPortDestruct,
            -24 => Self::MachPortConstruct,
            -23 => Self::MachPortExtractMember,
            -22 => Self::MachPortInsertMember,
            -21 => Self::MachPortInsertRight,
            -20 => Self::MachPortMoveMember,
            -19 => Self::MachPortModRefs,
            -18 => Self::MachPortDeallocate,
            -16 => Self::MachPortAllocate,
            -15 => Self::MachVmMap,
            -14 => Self::MachVmProtect,
            -13 => Self::TaskDyldProcessInfoNotifyGet,
            -12 => Self::MachVmDeallocate,
            -11 => Self::MachVmPurgableControl,
            -10 => Self::MachVmAllocate,
            -4 => Self::MachContinuousTime,
            -3 => Self::MachAbsoluteTime,
            1 => Self::Exit,
            2 => Self::Fork,
            3 => Self::Read,
            4 => Self::Write,
            5 => Self::Open,
            6 => Self::Close,
            7 => Self::Wait4,
            9 => Self::Link,
            10 => Self::Unlink,
            12 => Self::Chdir,
            13 => Self::Fchdir,
            14 => Self::Mknod,
            15 => Self::Chmod,
            16 => Self::Chown,
            18 => Self::Getfsstat,
            20 => Self::Getpid,
            23 => Self::Setuid,
            24 => Self::Getuid,
            25 => Self::Geteuid,
            26 => Self::Ptrace,
            27 => Self::Recvmsg,
            28 => Self::Sendmsg,
            29 => Self::Recvfrom,
            30 => Self::Accept,
            31 => Self::Getpeername,
            32 => Self::Getsockname,
            33 => Self::Access,
            34 => Self::Chflags,
            35 => Self::Fchflags,
            36 => Self::Sync,
            37 => Self::Kill,
            38 => Self::CrossarchTrap,
            39 => Self::Getppid,
            41 => Self::Dup,
            42 => Self::Pipe,
            43 => Self::Getegid,
            46 => Self::Sigaction,
            47 => Self::Getgid,
            48 => Self::Sigprocmask,
            49 => Self::Getlogin,
            50 => Self::Setlogin,
            51 => Self::Acct,
            52 => Self::Sigpending,
            53 => Self::Sigaltstack,
            54 => Self::Ioctl,
            55 => Self::Reboot,
            56 => Self::Revoke,
            57 => Self::Symlink,
            58 => Self::Readlink,
            59 => Self::Execve,
            60 => Self::Umask,
            61 => Self::Chroot,
            65 => Self::Msync,
            66 => Self::Vfork,
            67 => Self::OslogCoprocReg,
            68 => Self::OslogCoproc,
            73 => Self::Munmap,
            74 => Self::Mprotect,
            75 => Self::Madvise,
            78 => Self::Mincore,
            79 => Self::Getgroups,
            80 => Self::Setgroups,
            81 => Self::Getpgrp,
            82 => Self::Setpgid,
            83 => Self::Setitimer,
            85 => Self::Swapon,
            86 => Self::Getitimer,
            89 => Self::Getdtablesize,
            90 => Self::Dup2,
            92 => Self::Fcntl,
            93 => Self::Select,
            95 => Self::Fsync,
            96 => Self::Setpriority,
            97 => Self::Socket,
            98 => Self::Connect,
            100 => Self::Getpriority,
            104 => Self::Bind,
            105 => Self::Setsockopt,
            106 => Self::Listen,
            111 => Self::Sigsuspend,
            116 => Self::Gettimeofday,
            117 => Self::Getrusage,
            118 => Self::Getsockopt,
            120 => Self::Readv,
            121 => Self::Writev,
            122 => Self::Settimeofday,
            123 => Self::Fchown,
            124 => Self::Fchmod,
            126 => Self::Setreuid,
            127 => Self::Setregid,
            128 => Self::Rename,
            131 => Self::Flock,
            132 => Self::Mkfifo,
            133 => Self::Sendto,
            134 => Self::Shutdown,
            135 => Self::Socketpair,
            136 => Self::Mkdir,
            137 => Self::Rmdir,
            138 => Self::Utimes,
            139 => Self::Futimes,
            140 => Self::Adjtime,
            142 => Self::Gethostuuid,
            147 => Self::Setsid,
            148 => Self::Pipe2,
            149 => Self::Dup3,
            151 => Self::Getpgid,
            152 => Self::Setprivexec,
            153 => Self::Pread,
            154 => Self::Pwrite,
            155 => Self::Nfssvc,
            157 => Self::Statfs,
            158 => Self::Fstatfs,
            159 => Self::Unmount,
            161 => Self::Getfh,
            164 => Self::Funmount,
            165 => Self::Quotactl,
            167 => Self::Mount,
            169 => Self::Csops,
            170 => Self::CsopsAudittoken,
            173 => Self::Waitid,
            177 => Self::KdebugTypefilter,
            178 => Self::KdebugTraceString,
            179 => Self::KdebugTrace64,
            180 => Self::KdebugTrace,
            181 => Self::Setgid,
            182 => Self::Setegid,
            183 => Self::Seteuid,
            184 => Self::Sigreturn,
            185 => Self::PanicWithData,
            186 => Self::ThreadSelfcounts,
            187 => Self::Fdatasync,
            188 => Self::Stat,
            189 => Self::Fstat,
            190 => Self::Lstat,
            191 => Self::Pathconf,
            192 => Self::Fpathconf,
            194 => Self::Getrlimit,
            195 => Self::Setrlimit,
            196 => Self::Getdirentries,
            197 => Self::Mmap,
            199 => Self::Lseek,
            200 => Self::Truncate,
            201 => Self::Ftruncate,
            202 => Self::Sysctl,
            203 => Self::Mlock,
            204 => Self::Munlock,
            205 => Self::Undelete,
            214 => Self::Fchflagsat,
            215 => Self::Getumask,
            216 => Self::OpenDprotectedNp,
            217 => Self::FsgetpathExt,
            218 => Self::OpenatDprotectedNp,
            220 => Self::Getattrlist,
            221 => Self::Setattrlist,
            222 => Self::Getdirentriesattr,
            223 => Self::Exchangedata,
            225 => Self::Searchfs,
            226 => Self::Delete,
            227 => Self::Copyfile,
            228 => Self::Fgetattrlist,
            229 => Self::Fsetattrlist,
            230 => Self::Poll,
            234 => Self::Getxattr,
            235 => Self::Fgetxattr,
            236 => Self::Setxattr,
            237 => Self::Fsetxattr,
            238 => Self::Removexattr,
            239 => Self::Fremovexattr,
            240 => Self::Listxattr,
            241 => Self::Flistxattr,
            242 => Self::Fsctl,
            243 => Self::Initgroups,
            244 => Self::PosixSpawn,
            245 => Self::Ffsctl,
            246 => Self::AioReadv,
            247 => Self::AioWritev,
            248 => Self::Fhopen,
            249 => Self::Fsctlat,
            250 => Self::Minherit,
            251 => Self::Semsys,
            252 => Self::Msgsys,
            253 => Self::Shmsys,
            254 => Self::Semctl,
            255 => Self::Semget,
            256 => Self::Semop,
            258 => Self::Msgctl,
            259 => Self::Msgget,
            260 => Self::Msgsnd,
            261 => Self::Msgrcv,
            262 => Self::Shmat,
            263 => Self::Shmctl,
            264 => Self::Shmdt,
            265 => Self::Shmget,
            266 => Self::ShmOpen,
            267 => Self::ShmUnlink,
            268 => Self::SemOpen,
            269 => Self::SemClose,
            270 => Self::SemUnlink,
            271 => Self::SemWait,
            272 => Self::SemTrywait,
            273 => Self::SemPost,
            274 => Self::Sysctlbyname,
            277 => Self::OpenExtended,
            278 => Self::UmaskExtended,
            279 => Self::StatExtended,
            280 => Self::LstatExtended,
            281 => Self::FstatExtended,
            282 => Self::ChmodExtended,
            283 => Self::FchmodExtended,
            284 => Self::AccessExtended,
            285 => Self::Settid,
            286 => Self::Gettid,
            287 => Self::Setsgroups,
            288 => Self::Getsgroups,
            289 => Self::Setwgroups,
            290 => Self::Getwgroups,
            291 => Self::MkfifoExtended,
            292 => Self::MkdirExtended,
            293 => Self::Identitysvc,
            294 => Self::SharedRegionCheckNp,
            296 => Self::VmPressureMonitor,
            297 => Self::PsynchRwLongrdlock,
            298 => Self::PsynchRwYieldwrlock,
            299 => Self::PsynchRwDowngrade,
            300 => Self::PsynchRwUpgrade,
            301 => Self::PsynchMutexwait,
            302 => Self::PsynchMutexdrop,
            303 => Self::PsynchCvbroad,
            304 => Self::PsynchCvsignal,
            305 => Self::PsynchCvwait,
            306 => Self::PsynchRwRdlock,
            307 => Self::PsynchRwWrlock,
            308 => Self::PsynchRwUnlock,
            309 => Self::PsynchRwUnlock2,
            310 => Self::Getsid,
            311 => Self::SettidWithPid,
            312 => Self::PsynchCvclrprepost,
            313 => Self::AioFsync,
            314 => Self::AioReturn,
            315 => Self::AioSuspend,
            316 => Self::AioCancel,
            317 => Self::AioError,
            318 => Self::AioRead,
            319 => Self::AioWrite,
            320 => Self::LioListio,
            322 => Self::Iopolicysys,
            323 => Self::ProcessPolicy,
            324 => Self::Mlockall,
            325 => Self::Munlockall,
            327 => Self::Issetugid,
            328 => Self::PthreadKill,
            329 => Self::PthreadSigmask,
            330 => Self::Sigwait,
            331 => Self::DisableThreadsignal,
            332 => Self::PthreadMarkcancel,
            333 => Self::PthreadCanceled,
            334 => Self::SemwaitSignal,
            336 => Self::ProcInfo,
            337 => Self::Sendfile,
            338 => Self::Stat64,
            339 => Self::Fstat64,
            340 => Self::Lstat64,
            341 => Self::Stat64Extended,
            342 => Self::Lstat64Extended,
            343 => Self::Fstat64Extended,
            344 => Self::Getdirentries64,
            345 => Self::Statfs64,
            346 => Self::Fstatfs64,
            347 => Self::Getfsstat64,
            348 => Self::PthreadChdir,
            349 => Self::PthreadFchdir,
            350 => Self::Audit,
            351 => Self::Auditon,
            352 => Self::GuardedFtruncateNp,
            353 => Self::Getauid,
            354 => Self::Setauid,
            357 => Self::GetauditAddr,
            358 => Self::SetauditAddr,
            359 => Self::Auditctl,
            360 => Self::BsdthreadCreate,
            361 => Self::BsdthreadTerminate,
            362 => Self::Kqueue,
            363 => Self::Kevent,
            364 => Self::Lchown,
            366 => Self::BsdthreadRegister,
            367 => Self::WorkqOpen,
            368 => Self::WorkqKernreturn,
            369 => Self::Kevent64,
            372 => Self::ThreadSelfid,
            373 => Self::Ledger,
            374 => Self::KeventQos,
            375 => Self::KeventId,
            380 => Self::MacExecve,
            381 => Self::MacSyscall,
            382 => Self::MacGetFile,
            383 => Self::MacSetFile,
            384 => Self::MacGetLink,
            385 => Self::MacSetLink,
            386 => Self::MacGetProc,
            387 => Self::MacSetProc,
            388 => Self::MacGetFd,
            389 => Self::MacSetFd,
            390 => Self::MacGetPid,
            394 => Self::Pselect,
            395 => Self::PselectNocancel,
            396 => Self::ReadNocancel,
            397 => Self::WriteNocancel,
            398 => Self::OpenNocancel,
            399 => Self::CloseNocancel,
            400 => Self::Wait4Nocancel,
            401 => Self::RecvmsgNocancel,
            402 => Self::SendmsgNocancel,
            403 => Self::RecvfromNocancel,
            404 => Self::AcceptNocancel,
            405 => Self::MsyncNocancel,
            406 => Self::FcntlNocancel,
            407 => Self::SelectNocancel,
            408 => Self::FsyncNocancel,
            409 => Self::ConnectNocancel,
            410 => Self::SigsuspendNocancel,
            411 => Self::ReadvNocancel,
            412 => Self::WritevNocancel,
            413 => Self::SendtoNocancel,
            414 => Self::PreadNocancel,
            415 => Self::PwriteNocancel,
            416 => Self::WaitidNocancel,
            417 => Self::PollNocancel,
            418 => Self::MsgsndNocancel,
            419 => Self::MsgrcvNocancel,
            420 => Self::SemWaitNocancel,
            421 => Self::AioSuspendNocancel,
            422 => Self::SigwaitNocancel,
            423 => Self::SemwaitSignalNocancel,
            424 => Self::MacMount,
            425 => Self::MacGetMount,
            426 => Self::MacGetfsstat,
            427 => Self::Fsgetpath,
            428 => Self::AuditSessionSelf,
            429 => Self::AuditSessionJoin,
            430 => Self::FileportMakeport,
            431 => Self::FileportMakefd,
            432 => Self::AuditSessionPort,
            433 => Self::PidSuspend,
            434 => Self::PidResume,
            435 => Self::PidHibernate,
            436 => Self::PidShutdownSockets,
            437..=438 => return None,
            439 => Self::KasInfo,
            440 => Self::MemorystatusControl,
            441 => Self::GuardedOpenNp,
            442 => Self::GuardedCloseNp,
            443 => Self::GuardedKqueueNp,
            444 => Self::ChangeFdguardNp,
            445 => Self::Usrctl,
            446 => Self::ProcRlimitControl,
            447 => Self::Connectx,
            448 => Self::Disconnectx,
            449 => Self::Peeloff,
            450 => Self::SocketDelegate,
            451 => Self::Telemetry,
            452 => Self::ProcUuidPolicy,
            453 => Self::MemorystatusGetLevel,
            454 => Self::SystemOverride,
            455 => Self::VfsPurge,
            456 => Self::SfiCtl,
            457 => Self::SfiPidctl,
            458 => Self::Coalition,
            459 => Self::CoalitionInfo,
            460 => Self::NecpMatchPolicy,
            461 => Self::Getattrlistbulk,
            462 => Self::Clonefileat,
            463 => Self::Openat,
            464 => Self::OpenatNocancel,
            465 => Self::Renameat,
            466 => Self::Faccessat,
            467 => Self::Fchmodat,
            468 => Self::Fchownat,
            469 => Self::Fstatat,
            470 => Self::Fstatat64,
            471 => Self::Linkat,
            472 => Self::Unlinkat,
            473 => Self::Readlinkat,
            474 => Self::Symlinkat,
            475 => Self::Mkdirat,
            476 => Self::Getattrlistat,
            477 => Self::ProcTraceLog,
            478 => Self::BsdthreadCtl,
            479 => Self::OpenbyidNp,
            480 => Self::RecvmsgX,
            481 => Self::SendmsgX,
            482 => Self::ThreadSelfusage,
            483 => Self::Csrctl,
            484 => Self::GuardedOpenDprotectedNp,
            485 => Self::GuardedWriteNp,
            486 => Self::GuardedPwriteNp,
            487 => Self::GuardedWritevNp,
            488 => Self::RenameatxNp,
            489 => Self::MremapEncrypted,
            490 => Self::NetagentTrigger,
            491 => Self::StackSnapshotWithConfig,
            492 => Self::Microstackshot,
            493 => Self::GrabPgoData,
            494 => Self::Persona,
            496 => Self::MachEventlinkSignal,
            497 => Self::MachEventlinkWaitUntil,
            498 => Self::MachEventlinkSignalWaitUntil,
            499 => Self::WorkIntervalCtl,
            500 => Self::Getentropy,
            501 => Self::NecpOpen,
            502 => Self::NecpClientAction,
            503 => Self::NexusOpen,
            504 => Self::NexusRegister,
            505 => Self::NexusDeregister,
            506 => Self::NexusCreate,
            507 => Self::NexusDestroy,
            508 => Self::NexusGetOpt,
            509 => Self::NexusSetOpt,
            510 => Self::ChannelOpen,
            511 => Self::ChannelGetInfo,
            512 => Self::ChannelSync,
            513 => Self::ChannelGetOpt,
            514 => Self::ChannelSetOpt,
            515 => Self::UlockWait,
            516 => Self::UlockWake,
            517 => Self::Fclonefileat,
            518 => Self::FsSnapshot,
            519 => Self::RegisterUexcHandler,
            520 => Self::TerminateWithPayload,
            521 => Self::AbortWithPayload,
            522 => Self::NecpSessionOpen,
            523 => Self::NecpSessionAction,
            524 => Self::Setattrlistat,
            525 => Self::NetQosGuideline,
            526 => Self::Fmount,
            527 => Self::NtpAdjtime,
            528 => Self::NtpGettime,
            529 => Self::OsFaultWithPayload,
            530 => Self::KqueueWorkloopCtl,
            531 => Self::MachBridgeRemoteTime,
            532 => Self::CoalitionLedger,
            533 => Self::LogData,
            534 => Self::MemorystatusAvailableMemory,
            535 => Self::ObjcBpAssistCfgNp,
            536 => Self::SharedRegionMapAndSlide2Np,
            537 => Self::PivotRoot,
            538 => Self::TaskInspectForPid,
            539 => Self::TaskReadForPid,
            540 => Self::Preadv,
            541 => Self::Pwritev,
            542 => Self::PreadvNocancel,
            543 => Self::PwritevNocancel,
            544 => Self::UlockWait2,
            545 => Self::ProcInfoExtendedId,
            546 => Self::TrackerAction,
            547 => Self::DebugSyscallReject,
            548 => Self::DebugSyscallRejectConfig,
            549 => Self::Graftdmg,
            550 => Self::MapWithLinkingNp,
            551 => Self::Freadlink,
            552 => Self::RecordSystemEvent,
            553 => Self::Mkfifoat,
            554 => Self::Mknodat,
            555 => Self::Ungraftdmg,
            556 => Self::CoalitionPolicySet,
            557 => Self::CoalitionPolicyGet,
            _ => return None,
        })
    }

    pub(crate) const fn raw(self) -> i32 {
        self as i32
    }

    /// Collapse `*_nocancel` and `fdatasync` aliases to their canonical syscall.
    ///
    /// Cancellation is handled by the guest pthread wrappers; the nocancel
    /// variants share the same ABI and ownership checks in this kernel.
    pub(crate) const fn normalize(self) -> Self {
        match self {
            Self::WriteNocancel => Self::Write,
            Self::OpenNocancel => Self::Open,
            Self::CloseNocancel => Self::Close,
            Self::Wait4Nocancel => Self::Wait4,
            Self::RecvmsgNocancel => Self::Recvmsg,
            Self::SendmsgNocancel => Self::Sendmsg,
            Self::RecvfromNocancel => Self::Recvfrom,
            Self::AcceptNocancel => Self::Accept,
            Self::FcntlNocancel => Self::Fcntl,
            Self::SelectNocancel => Self::Select,
            Self::Fdatasync | Self::FsyncNocancel => Self::Fsync,
            Self::ConnectNocancel => Self::Connect,
            Self::SendtoNocancel => Self::Sendto,
            Self::ReadvNocancel => Self::Readv,
            Self::WritevNocancel => Self::Writev,
            Self::PwriteNocancel => Self::Pwrite,
            Self::PollNocancel => Self::Poll,
            Self::SemWaitNocancel => Self::SemWait,
            Self::SigwaitNocancel => Self::Sigwait,
            Self::OpenatNocancel => Self::Openat,
            Self::Sigsuspend => Self::SigsuspendNocancel,
            Self::PselectNocancel => Self::Pselect,
            Self::MsyncNocancel => Self::Msync,
            Self::WaitidNocancel => Self::Waitid,
            Self::MsgsndNocancel => Self::Msgsnd,
            Self::MsgrcvNocancel => Self::Msgrcv,
            Self::AioSuspendNocancel => Self::AioSuspend,
            Self::PreadvNocancel => Self::Preadv,
            Self::PwritevNocancel => Self::Pwritev,
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    #[test]
    fn abi_enums_are_zero_overhead_primitive_representations() {
        assert_eq!(size_of::<Syscall>(), size_of::<i32>());
        assert_eq!(size_of::<Errno>(), size_of::<u32>());
        assert_eq!(size_of::<KernReturn>(), size_of::<u32>());
        assert_eq!(size_of::<IdentityPort>(), size_of::<u32>());
        assert_eq!(size_of::<ClockKind>(), size_of::<u32>());
        assert_eq!(size_of::<FcntlCommand>(), size_of::<u64>());
        assert_eq!(size_of::<WorkIntervalOp>(), size_of::<u64>());
        assert_eq!(size_of::<WorkqOp>(), size_of::<u64>());
        assert_eq!(size_of::<BsdthreadCtlOp>(), size_of::<u64>());
        assert_eq!(size_of::<Arm64MachineOp>(), size_of::<u64>());
        assert_eq!(size_of::<MachPortRight>(), size_of::<u32>());
        assert_eq!(size_of::<MachNotifyId>(), size_of::<u32>());
        assert_eq!(size_of::<SyncPolicy>(), size_of::<u32>());
        assert_eq!(size_of::<MigReturn>(), size_of::<i32>());
        assert_eq!(size_of::<MachMsgReturn>(), size_of::<u32>());
    }

    #[test]
    fn syscall_round_trip_and_normalization_match_darwin_abi() {
        let samples = [
            Syscall::Arm64MachineTrap,
            Syscall::MachAbsoluteTime,
            Syscall::MachContinuousTime,
            Syscall::MachVmAllocate,
            Syscall::MachPortConstruct,
            Syscall::TaskSelf,
            Syscall::ThreadSelf,
            Syscall::HostSelf,
            Syscall::MachMsg,
            Syscall::MachMsg2,
            Syscall::HostCreateMachVoucher,
            Syscall::MachTimebaseInfo,
            Syscall::Read,
            Syscall::Write,
            Syscall::Open,
            Syscall::Close,
            Syscall::Fcntl,
            Syscall::Pipe,
            Syscall::WorkIntervalCtl,
            Syscall::Getentropy,
            Syscall::UlockWait2,
        ];
        for syscall in samples {
            assert_eq!(Syscall::from_raw(syscall.raw()), Some(syscall));
        }
        assert_eq!(Syscall::from_raw(0x7fff), None);
        assert_eq!(Syscall::from_raw(-0x7fff), None);

        assert_eq!(Syscall::WriteNocancel.normalize(), Syscall::Write);
        assert_eq!(Syscall::OpenNocancel.normalize(), Syscall::Open);
        assert_eq!(Syscall::CloseNocancel.normalize(), Syscall::Close);
        assert_eq!(Syscall::RecvfromNocancel.normalize(), Syscall::Recvfrom);
        assert_eq!(Syscall::FcntlNocancel.normalize(), Syscall::Fcntl);
        assert_eq!(Syscall::SelectNocancel.normalize(), Syscall::Select);
        assert_eq!(Syscall::Fdatasync.normalize(), Syscall::Fsync);
        assert_eq!(Syscall::FsyncNocancel.normalize(), Syscall::Fsync);
        assert_eq!(Syscall::ConnectNocancel.normalize(), Syscall::Connect);
        assert_eq!(Syscall::SendtoNocancel.normalize(), Syscall::Sendto);
        assert_eq!(Syscall::PwriteNocancel.normalize(), Syscall::Pwrite);
        assert_eq!(Syscall::PollNocancel.normalize(), Syscall::Poll);
        assert_eq!(Syscall::OpenatNocancel.normalize(), Syscall::Openat);
        assert_eq!(Syscall::ReadNocancel.normalize(), Syscall::ReadNocancel);
    }

    #[test]
    fn sub_operation_enums_decode_known_and_reject_unknown_values() {
        assert_eq!(FcntlCommand::from_raw(44), Some(FcntlCommand::RdAdvise));
        assert_eq!(FcntlCommand::from_raw(50), Some(FcntlCommand::GetPath));
        assert_eq!(Syscall::from_raw(284), Some(Syscall::AccessExtended));
        assert_eq!(FcntlCommand::from_raw(95), Some(FcntlCommand::SetConfined));
        assert_eq!(FcntlCommand::from_raw(999), None);

        assert_eq!(WorkIntervalOp::from_raw(4), Some(WorkIntervalOp::Create2));
        assert_eq!(WorkIntervalOp::from_raw(99), None);

        assert_eq!(WorkqOp::from_raw(0x400), Some(WorkqOp::SetupDispatch));
        assert_eq!(WorkqOp::from_raw(0xdead), None);

        assert_eq!(
            BsdthreadCtlOp::from_raw(0x800),
            Some(BsdthreadCtlOp::QosMaxParallelism)
        );
        assert_eq!(BsdthreadCtlOp::from_raw(0), None);

        assert_eq!(
            Arm64MachineOp::from_raw(0),
            Some(Arm64MachineOp::IcacheFlush)
        );
        assert_eq!(
            Arm64MachineOp::from_raw(2),
            Some(Arm64MachineOp::ThreadFastSetCthreadSelf)
        );
        assert_eq!(Arm64MachineOp::from_raw(4), None);

        // Verify newly completed Darwin ABI enums against iOS 27 SDK / XNU values.
        for code in 1..=107u32 {
            assert!(Errno::from_raw(code).is_some(), "missing Errno {code}");
        }
        assert_eq!(Errno::from_raw(0), None);
        assert_eq!(Errno::from_raw(108), None);

        for code in 0..=57u32 {
            assert!(
                KernReturn::from_raw(code).is_some(),
                "missing KernReturn {code}"
            );
        }
        assert_eq!(KernReturn::from_raw(0x100), Some(KernReturn::ReturnMax));

        for code in -309..=-300i32 {
            assert!(
                MigReturn::from_raw(code).is_some(),
                "missing MigReturn {code}"
            );
        }

        assert_eq!(
            MachMsgReturn::from_raw(0x1000_0008),
            Some(MachMsgReturn::SendMsgTooSmall)
        );
        assert_eq!(
            MachMsgReturn::from_raw(0x1000_0010),
            Some(MachMsgReturn::SendInvalidHeader)
        );
        assert_eq!(FcntlCommand::from_raw(106), Some(FcntlCommand::SetLease));
        assert_eq!(
            FcntlCommand::from_raw(115),
            Some(FcntlCommand::DupFdClofork)
        );
        assert_eq!(Syscall::from_raw(487), Some(Syscall::GuardedWritevNp));
        assert_eq!(Syscall::from_raw(540), Some(Syscall::Preadv));
        assert_eq!(Syscall::from_raw(551), Some(Syscall::Freadlink));
        assert_eq!(Syscall::PreadvNocancel.normalize(), Syscall::Preadv);
        assert_eq!(Syscall::PwritevNocancel.normalize(), Syscall::Pwritev);
        assert_eq!(Syscall::PselectNocancel.normalize(), Syscall::Pselect);
        assert_eq!(WorkIntervalOp::from_raw(10), Some(WorkIntervalOp::SetName));
        assert_eq!(
            WorkIntervalOp::from_raw(11),
            Some(WorkIntervalOp::SetWorkloadId)
        );
        assert_eq!(WorkqOp::from_raw(0x10), Some(WorkqOp::QueueNewSpiSupp));
        assert_eq!(WorkqOp::from_raw(0x200), Some(WorkqOp::ShouldNarrow));
        assert_eq!(
            BsdthreadCtlOp::from_raw(0x20),
            Some(BsdthreadCtlOp::GetQos)
        );
        assert_eq!(
            BsdthreadCtlOp::from_raw(0x100),
            Some(BsdthreadCtlOp::SetSelf)
        );
        assert_eq!(
            BsdthreadCtlOp::from_raw(0x4000),
            Some(BsdthreadCtlOp::WorkqAllowSigmask)
        );
    }
}
