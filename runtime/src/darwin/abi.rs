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
pub(crate) const MPO_SERVICE_PORT: u32 = 0x0400;
pub(crate) const MPO_CONNECTION_PORT: u32 = 0x0800;
pub(crate) const MPO_REPLY_PORT: u32 = 0x1000;
pub(crate) const MPO_PORT_TYPE_MASK: u32 = 0x1c00;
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
pub(crate) const FLOCK_L_TYPE_OFFSET: u64 = 20;

/// `work_interval_ctl` creation flags.
pub(crate) const WORK_INTERVAL_FLAG_JOINABLE: u32 = 0x1;

/// `host_create_mach_voucher_trap` recipe size upper bound (`MACH_VOUCHER_ATTR_MAX_RAW_RECIPE_ARRAY_SIZE`).
pub(crate) const MAX_VOUCHER_RECIPE_SIZE: i32 = 5120;

/// Darwin `struct statfs64` layout constants reported for the local APFS root.
pub(crate) const STATFS64_SIZE: usize = 2168;
pub(crate) const APFS_FS_TYPE: u32 = 0x19;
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
    pub(crate) const fn raw(self) -> u32 {
        self as u32
    }

    pub(crate) const fn as_u64(self) -> u64 {
        self as u32 as u64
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
}

impl MachPortRight {
    pub(crate) const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            0 => Self::Send,
            1 => Self::Receive,
            2 => Self::SendOnce,
            3 => Self::PortSet,
            4 => Self::DeadName,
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
    Lifo = 2,
}

impl SyncPolicy {
    pub(crate) const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            0 => Self::Fifo,
            2 => Self::Lifo,
            _ => return None,
        })
    }
}

/// Darwin BSD error numbers (`sys/errno.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub(crate) enum Errno {
    Eperm = 1,
    Enoent = 2,
    Esrch = 3,
    #[allow(dead_code)]
    Eintr = 4,
    Eio = 5,
    Enxio = 6,
    Ebadf = 9,
    Echild = 10,
    Enomem = 12,
    #[allow(dead_code)]
    Eacces = 13,
    Efault = 14,
    Eexist = 17,
    Einval = 22,
    Emfile = 24,
    Enotty = 25,
    #[allow(dead_code)]
    Enospc = 28,
    #[allow(dead_code)]
    Espipe = 29,
    Erange = 34,
    Eagain = 35,
    #[allow(dead_code)]
    Einprogress = 36,
    #[allow(dead_code)]
    Ealready = 37,
    #[allow(dead_code)]
    Enotsock = 38,
    #[allow(dead_code)]
    Edestaddrreq = 39,
    #[allow(dead_code)]
    Emsgsize = 40,
    #[allow(dead_code)]
    Eprototype = 41,
    #[allow(dead_code)]
    Enoprotoopt = 42,
    #[allow(dead_code)]
    Eprotonosupport = 43,
    Enotsup = 45,
    #[allow(dead_code)]
    Eafnosupport = 47,
    #[allow(dead_code)]
    Eaddrinuse = 48,
    #[allow(dead_code)]
    Eaddrnotavail = 49,
    #[allow(dead_code)]
    Enetdown = 50,
    #[allow(dead_code)]
    Enetunreach = 51,
    #[allow(dead_code)]
    Econnaborted = 53,
    #[allow(dead_code)]
    Econnreset = 54,
    #[allow(dead_code)]
    Enobufs = 55,
    #[allow(dead_code)]
    Eisconn = 56,
    #[allow(dead_code)]
    Enotconn = 57,
    #[allow(dead_code)]
    Etimedout = 60,
    #[allow(dead_code)]
    Econnrefused = 61,
    Enametoolong = 63,
    Enosys = 78,
    Enoattr = 93,
}

impl Errno {
    pub(crate) const fn code(self) -> u32 {
        self as u32
    }

    pub(crate) const fn as_u64(self) -> u64 {
        self as u32 as u64
    }
}

/// Mach kernel return codes (`mach/kern_return.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub(crate) enum KernReturn {
    Success = 0,
    InvalidAddress = 1,
    ProtectionFailure = 2,
    NoSpace = 3,
    InvalidArgument = 4,
    Failure = 5,
    ResourceShortage = 6,
    MemoryError = 10,
    AlreadyInSet = 11,
    NotInSet = 12,
    Aborted = 14,
    InvalidName = 15,
    InvalidRight = 17,
    InvalidValue = 18,
    UrefsOverflow = 19,
    InvalidCapability = 20,
    Terminated = 37,
    NotSupported = 46,
    OperationTimedOut = 49,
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
            10 => Self::MemoryError,
            11 => Self::AlreadyInSet,
            12 => Self::NotInSet,
            14 => Self::Aborted,
            15 => Self::InvalidName,
            17 => Self::InvalidRight,
            18 => Self::InvalidValue,
            19 => Self::UrefsOverflow,
            20 => Self::InvalidCapability,
            37 => Self::Terminated,
            46 => Self::NotSupported,
            49 => Self::OperationTimedOut,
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

/// MIG protocol error codes (`mach/mig_errors.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(i32)]
pub(crate) enum MigReturn {
    BadId = -303,
    BadArguments = -304,
}

impl MigReturn {
    pub(crate) const fn code(self) -> u32 {
        self as i32 as u32
    }

    pub(crate) const fn as_i32(self) -> i32 {
        self as i32
    }
}

/// Mach IPC message return codes (`mach/message.h`, `MACH_SEND_*` / `MACH_RCV_*`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub(crate) enum MachMsgReturn {
    Success = 0,
    SendInvalidData = 0x1000_0002,
    SendInvalidDest = 0x1000_0003,
    SendTimedOut = 0x1000_0004,
    SendMsgTooSmall = 0x1000_0010,
    RcvInvalidName = 0x1000_4002,
    RcvTimedOut = 0x1000_4003,
    RcvTooLarge = 0x1000_4004,
    RcvInvalidData = 0x1000_4008,
}

impl MachMsgReturn {
    pub(crate) const fn code(self) -> u32 {
        self as u32
    }
}

/// Darwin `fcntl(2)` command selectors (`sys/fcntl.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u64)]
pub(crate) enum FcntlCommand {
    DupFd = 0,
    GetFd = 1,
    SetFd = 2,
    GetFl = 3,
    SetFl = 4,
    GetLk = 7,
    SetLk = 8,
    SetLkW = 9,
    SetLkWTimeout = 10,
    Preallocate = 42,
    RdAdvise = 44,
    RdAhead = 45,
    NoCache = 48,
    Log2Phys = 49,
    GetPath = 50,
    FullFsync = 51,
    GetProtectionClass = 63,
    SetProtectionClass = 64,
    DupFdCloexec = 67,
    BarrierFsync = 85,
    OfdSetLk = 90,
    OfdSetLkW = 91,
    OfdGetLk = 92,
    OfdSetLkWTimeout = 93,
    SetConfined = 95,
    AddFileSigsReturn = 97,
    CheckLv = 98,
    NoCacheExt = 112,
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
            7 => Self::GetLk,
            8 => Self::SetLk,
            9 => Self::SetLkW,
            10 => Self::SetLkWTimeout,
            42 => Self::Preallocate,
            44 => Self::RdAdvise,
            45 => Self::RdAhead,
            48 => Self::NoCache,
            49 => Self::Log2Phys,
            50 => Self::GetPath,
            51 => Self::FullFsync,
            63 => Self::GetProtectionClass,
            64 => Self::SetProtectionClass,
            67 => Self::DupFdCloexec,
            85 => Self::BarrierFsync,
            90 => Self::OfdSetLk,
            91 => Self::OfdSetLkW,
            92 => Self::OfdGetLk,
            93 => Self::OfdSetLkWTimeout,
            95 => Self::SetConfined,
            97 => Self::AddFileSigsReturn,
            98 => Self::CheckLv,
            112 => Self::NoCacheExt,
            116 => Self::RdAdviseV,
            _ => return None,
        })
    }

    pub(crate) const fn raw(self) -> u64 {
        self as u64
    }
}

/// `__work_interval_ctl` operation selectors (`sys/work_interval.h`).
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
            _ => return None,
        })
    }
}

/// `workq_kernreturn` operation selectors (`pthread/workqueue_syscalls.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u64)]
pub(crate) enum WorkqOp {
    ThreadReturn = 0x4,
    QueueReqThreads = 0x20,
    QueueReqThreads2 = 0x30,
    ThreadKeventReturn = 0x40,
    ThreadWorkloopReturn = 0x100,
    SetupDispatch = 0x400,
}

impl WorkqOp {
    pub(crate) const fn from_raw(raw: u64) -> Option<Self> {
        Some(match raw {
            0x4 => Self::ThreadReturn,
            0x20 => Self::QueueReqThreads,
            0x30 => Self::QueueReqThreads2,
            0x40 => Self::ThreadKeventReturn,
            0x100 => Self::ThreadWorkloopReturn,
            0x400 => Self::SetupDispatch,
            _ => return None,
        })
    }
}

/// `__bsdthread_ctl` command selectors (`pthread/bsdthread_private.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u64)]
pub(crate) enum BsdthreadCtlOp {
    SetQos = 0x10,
    SetSelf = 0x20,
    QosOverrideStart = 0x40,
    QosOverrideEnd = 0x80,
    SetQosDispatchPriorityAndOverrides = 0x100,
    QosOverrideReset = 0x200,
    QosOverrideDispatch = 0x400,
    QosMaxParallelism = 0x800,
    WorkqAllowKill = 0x1000,
}

impl BsdthreadCtlOp {
    pub(crate) const fn from_raw(raw: u64) -> Option<Self> {
        Some(match raw {
            0x10 => Self::SetQos,
            0x20 => Self::SetSelf,
            0x40 => Self::QosOverrideStart,
            0x80 => Self::QosOverrideEnd,
            0x100 => Self::SetQosDispatchPriorityAndOverrides,
            0x200 => Self::QosOverrideReset,
            0x400 => Self::QosOverrideDispatch,
            0x800 => Self::QosMaxParallelism,
            0x1000 => Self::WorkqAllowKill,
            _ => return None,
        })
    }
}

/// ARM64 machine-dependent fast-trap selectors (`x3` when `w16 == i32::MIN`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u64)]
pub(crate) enum Arm64MachineOp {
    ThreadFastSetCthreadSelf = 2,
    ThreadFastGetCthreadSelf = 3,
}

impl Arm64MachineOp {
    pub(crate) const fn from_raw(raw: u64) -> Option<Self> {
        Some(match raw {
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

    // BSD syscalls (positive).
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
    Chmod = 15,
    Chown = 16,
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
    Munmap = 73,
    Mprotect = 74,
    Madvise = 75,
    Mincore = 78,
    Getgroups = 79,
    Setgroups = 80,
    Getpgrp = 81,
    Setpgid = 82,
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
    Fchown = 123,
    Fchmod = 124,
    Setreuid = 126,
    Setregid = 127,
    Rename = 128,
    Flock = 131,
    Sendto = 133,
    Shutdown = 134,
    Socketpair = 135,
    Mkdir = 136,
    Rmdir = 137,
    Utimes = 138,
    Futimes = 139,
    Gethostuuid = 142,
    Setsid = 147,
    Getpgid = 151,
    Pread = 153,
    Pwrite = 154,
    Statfs = 157,
    Fstatfs = 158,
    Unmount = 159,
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
    ThreadSelfcounts = 186,
    Fdatasync = 187,
    Stat = 188,
    Fstat = 189,
    Lstat = 190,
    Pathconf = 191,
    Fpathconf = 192,
    Getrlimit = 194,
    Setrlimit = 195,
    Mmap = 197,
    Lseek = 199,
    Truncate = 200,
    Ftruncate = 201,
    Sysctl = 202,
    Mlock = 203,
    Munlock = 204,
    OpenDprotectedNp = 216,
    OpenatDprotectedNp = 218,
    Getattrlist = 220,
    Setattrlist = 221,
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
    Minherit = 250,
    ShmOpen = 266,
    ShmUnlink = 267,
    SemOpen = 268,
    SemClose = 269,
    SemUnlink = 270,
    SemWait = 271,
    SemTrywait = 272,
    SemPost = 273,
    Sysctlbyname = 274,
    StatExtended = 279,
    LstatExtended = 280,
    FstatExtended = 281,
    ChmodExtended = 282,
    FchmodExtended = 283,
    AccessExtended = 284,
    Settid = 285,
    Gettid = 286,
    Identitysvc = 293,
    SharedRegionCheckNp = 294,
    PsynchMutexwait = 301,
    PsynchMutexdrop = 302,
    PsynchCvbroad = 303,
    PsynchCvsignal = 304,
    PsynchCvwait = 305,
    PsynchRwRdlock = 306,
    PsynchRwWrlock = 307,
    PsynchRwUnlock = 308,
    Getsid = 310,
    SettidWithPid = 311,
    PsynchCvclrprepost = 312,
    Iopolicysys = 322,
    ProcessPolicy = 323,
    Issetugid = 327,
    PthreadKill = 328,
    PthreadSigmask = 329,
    Sigwait = 330,
    DisableThreadsignal = 331,
    PthreadCanceled = 333,
    SemwaitSignal = 334,
    ProcInfo = 336,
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
    Auditon = 351,
    GuardedFtruncateNp = 352,
    GetauditAddr = 357,
    SetauditAddr = 358,
    BsdthreadCreate = 360,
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
    MacSyscall = 381,
    ReadNocancel = 396,
    WriteNocancel = 397,
    OpenNocancel = 398,
    CloseNocancel = 399,
    Wait4Nocancel = 400,
    RecvmsgNocancel = 401,
    SendmsgNocancel = 402,
    RecvfromNocancel = 403,
    AcceptNocancel = 404,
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
    PollNocancel = 417,
    SemWaitNocancel = 420,
    SigwaitNocancel = 422,
    SemwaitSignalNocancel = 423,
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
    Telemetry = 451,
    ProcUuidPolicy = 452,
    MemorystatusGetLevel = 453,
    SystemOverride = 454,
    VfsPurge = 455,
    SfiCtl = 456,
    SfiPidctl = 457,
    Coalition = 458,
    CoalitionInfo = 459,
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
    BsdthreadCtl = 478,
    ThreadSelfusage = 482,
    Csrctl = 483,
    GuardedOpenDprotectedNp = 484,
    GuardedWriteNp = 485,
    GuardedPwriteNp = 486,
    RenamexNp = 487,
    RenameatxNp = 488,
    StackSnapshotWithConfig = 491,
    Microstackshot = 492,
    GrabPgoData = 493,
    Persona = 494,
    WorkIntervalCtl = 499,
    Getentropy = 500,
    NecpOpen = 501,
    NecpClientAction = 502,
    UlockWait = 515,
    UlockWake = 516,
    Fclonefileat = 517,
    TerminateWithPayload = 520,
    AbortWithPayload = 521,
    Setattrlistat = 524,
    Fmount = 526,
    OsFaultWithPayload = 529,
    KqueueWorkloopCtl = 530,
    CoalitionLedger = 532,
    LogData = 533,
    MemorystatusAvailableMemory = 534,
    ObjcBpAssistCfgNp = 535,
    TaskInspectForPid = 538,
    TaskReadForPid = 539,
    UlockWait2 = 544,
    ProcInfoExtendedId = 545,
    DebugSyscallReject = 547,
    DebugSyscallRejectConfig = 548,
    MapWithLinkingNp = 550,
    RecordSystemEvent = 552,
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
            15 => Self::Chmod,
            16 => Self::Chown,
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
            73 => Self::Munmap,
            74 => Self::Mprotect,
            75 => Self::Madvise,
            78 => Self::Mincore,
            79 => Self::Getgroups,
            80 => Self::Setgroups,
            81 => Self::Getpgrp,
            82 => Self::Setpgid,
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
            123 => Self::Fchown,
            124 => Self::Fchmod,
            126 => Self::Setreuid,
            127 => Self::Setregid,
            128 => Self::Rename,
            131 => Self::Flock,
            133 => Self::Sendto,
            134 => Self::Shutdown,
            135 => Self::Socketpair,
            136 => Self::Mkdir,
            137 => Self::Rmdir,
            138 => Self::Utimes,
            139 => Self::Futimes,
            142 => Self::Gethostuuid,
            147 => Self::Setsid,
            151 => Self::Getpgid,
            153 => Self::Pread,
            154 => Self::Pwrite,
            157 => Self::Statfs,
            158 => Self::Fstatfs,
            159 => Self::Unmount,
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
            186 => Self::ThreadSelfcounts,
            187 => Self::Fdatasync,
            188 => Self::Stat,
            189 => Self::Fstat,
            190 => Self::Lstat,
            191 => Self::Pathconf,
            192 => Self::Fpathconf,
            194 => Self::Getrlimit,
            195 => Self::Setrlimit,
            197 => Self::Mmap,
            199 => Self::Lseek,
            200 => Self::Truncate,
            201 => Self::Ftruncate,
            202 => Self::Sysctl,
            203 => Self::Mlock,
            204 => Self::Munlock,
            216 => Self::OpenDprotectedNp,
            218 => Self::OpenatDprotectedNp,
            220 => Self::Getattrlist,
            221 => Self::Setattrlist,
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
            250 => Self::Minherit,
            266 => Self::ShmOpen,
            267 => Self::ShmUnlink,
            268 => Self::SemOpen,
            269 => Self::SemClose,
            270 => Self::SemUnlink,
            271 => Self::SemWait,
            272 => Self::SemTrywait,
            273 => Self::SemPost,
            274 => Self::Sysctlbyname,
            279 => Self::StatExtended,
            280 => Self::LstatExtended,
            281 => Self::FstatExtended,
            282 => Self::ChmodExtended,
            283 => Self::FchmodExtended,
            284 => Self::AccessExtended,
            285 => Self::Settid,
            286 => Self::Gettid,
            293 => Self::Identitysvc,
            294 => Self::SharedRegionCheckNp,
            301 => Self::PsynchMutexwait,
            302 => Self::PsynchMutexdrop,
            303 => Self::PsynchCvbroad,
            304 => Self::PsynchCvsignal,
            305 => Self::PsynchCvwait,
            306 => Self::PsynchRwRdlock,
            307 => Self::PsynchRwWrlock,
            308 => Self::PsynchRwUnlock,
            310 => Self::Getsid,
            311 => Self::SettidWithPid,
            312 => Self::PsynchCvclrprepost,
            322 => Self::Iopolicysys,
            323 => Self::ProcessPolicy,
            327 => Self::Issetugid,
            328 => Self::PthreadKill,
            329 => Self::PthreadSigmask,
            330 => Self::Sigwait,
            331 => Self::DisableThreadsignal,
            333 => Self::PthreadCanceled,
            334 => Self::SemwaitSignal,
            336 => Self::ProcInfo,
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
            351 => Self::Auditon,
            352 => Self::GuardedFtruncateNp,
            357 => Self::GetauditAddr,
            358 => Self::SetauditAddr,
            360 => Self::BsdthreadCreate,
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
            381 => Self::MacSyscall,
            396 => Self::ReadNocancel,
            397 => Self::WriteNocancel,
            398 => Self::OpenNocancel,
            399 => Self::CloseNocancel,
            400 => Self::Wait4Nocancel,
            401 => Self::RecvmsgNocancel,
            402 => Self::SendmsgNocancel,
            403 => Self::RecvfromNocancel,
            404 => Self::AcceptNocancel,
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
            417 => Self::PollNocancel,
            420 => Self::SemWaitNocancel,
            422 => Self::SigwaitNocancel,
            423 => Self::SemwaitSignalNocancel,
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
            451 => Self::Telemetry,
            452 => Self::ProcUuidPolicy,
            453 => Self::MemorystatusGetLevel,
            454 => Self::SystemOverride,
            455 => Self::VfsPurge,
            456 => Self::SfiCtl,
            457 => Self::SfiPidctl,
            458 => Self::Coalition,
            459 => Self::CoalitionInfo,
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
            478 => Self::BsdthreadCtl,
            482 => Self::ThreadSelfusage,
            483 => Self::Csrctl,
            484 => Self::GuardedOpenDprotectedNp,
            485 => Self::GuardedWriteNp,
            486 => Self::GuardedPwriteNp,
            487 => Self::RenamexNp,
            488 => Self::RenameatxNp,
            491 => Self::StackSnapshotWithConfig,
            492 => Self::Microstackshot,
            493 => Self::GrabPgoData,
            494 => Self::Persona,
            499 => Self::WorkIntervalCtl,
            500 => Self::Getentropy,
            501 => Self::NecpOpen,
            502 => Self::NecpClientAction,
            515 => Self::UlockWait,
            516 => Self::UlockWake,
            517 => Self::Fclonefileat,
            520 => Self::TerminateWithPayload,
            521 => Self::AbortWithPayload,
            524 => Self::Setattrlistat,
            526 => Self::Fmount,
            529 => Self::OsFaultWithPayload,
            530 => Self::KqueueWorkloopCtl,
            532 => Self::CoalitionLedger,
            533 => Self::LogData,
            534 => Self::MemorystatusAvailableMemory,
            535 => Self::ObjcBpAssistCfgNp,
            538 => Self::TaskInspectForPid,
            539 => Self::TaskReadForPid,
            544 => Self::UlockWait2,
            545 => Self::ProcInfoExtendedId,
            547 => Self::DebugSyscallReject,
            548 => Self::DebugSyscallRejectConfig,
            550 => Self::MapWithLinkingNp,
            552 => Self::RecordSystemEvent,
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
            Arm64MachineOp::from_raw(2),
            Some(Arm64MachineOp::ThreadFastSetCthreadSelf)
        );
        assert_eq!(Arm64MachineOp::from_raw(0), None);
    }
}
