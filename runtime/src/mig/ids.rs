//! Strongly-typed MIG subsystem IDs, routine IDs, flavors, and Mach IPC constants.
//!
//! All numeric IDs and flavors are verified directly against Apple's XNU / Xcode SDK
//! `.defs` and generated MIG headers (`mach/*.defs`, `device/device.defs`, `mach/*.h`,
//! `IOKit/IOReturn.h`, `servers/bootstrap.h`).

/// MIG subsystem base IDs across XNU and Darwin user/kernel servers.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum MigSubsystemId {
    Notify = 64,
    AuditTriggers = 123,
    Host = 200,
    HostPriv = 400,
    HostSecurity = 600,
    HostNotifyReply = 950,
    Clock = 1000,
    ClockPriv = 1200,
    Exc = 2401,
    MachExc = 2405,
    IOKit = 2800,
    Processor = 3000,
    MachPort = 3200,
    Task = 3400,
    ThreadAct = 3600,
    VmMap = 3800,
    ProcessorSet = 4000,
    MachVm = 4800,
    MemoryEntry = 4900,
    TelemetryNotification = 5100,
    MachVoucher = 5400,
    MachVoucherAttrControl = 5600,
    MemoryErrorNotification = 5900,
    DoubleAgent = 6300,
    TaskRestartable = 8000,
    TaskAccess = 27000,
    LockSet = 617_000,
    Semaphore = 617_200,
    MachEventlink = 716_200,
    ClockReply = 3_125_107,
}

impl MigSubsystemId {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            64 => Self::Notify,
            123 => Self::AuditTriggers,
            200 => Self::Host,
            400 => Self::HostPriv,
            600 => Self::HostSecurity,
            950 => Self::HostNotifyReply,
            1000 => Self::Clock,
            1200 => Self::ClockPriv,
            2401 => Self::Exc,
            2405 => Self::MachExc,
            2800 => Self::IOKit,
            3000 => Self::Processor,
            3200 => Self::MachPort,
            3400 => Self::Task,
            3600 => Self::ThreadAct,
            3800 => Self::VmMap,
            4000 => Self::ProcessorSet,
            4800 => Self::MachVm,
            4900 => Self::MemoryEntry,
            5100 => Self::TelemetryNotification,
            5400 => Self::MachVoucher,
            5600 => Self::MachVoucherAttrControl,
            5900 => Self::MemoryErrorNotification,
            6300 => Self::DoubleAgent,
            8000 => Self::TaskRestartable,
            27000 => Self::TaskAccess,
            617_000 => Self::LockSet,
            617_200 => Self::Semaphore,
            716_200 => Self::MachEventlink,
            3_125_107 => Self::ClockReply,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `notify.defs` MIG routine IDs (subsystem 64).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum NotifyRoutine {
    PortDeleted = 65,
    MsgAccepted = 66,
    PortDestroyed = 69,
    NoSenders = 70,
    SendOnce = 71,
    DeadName = 72,
}

impl NotifyRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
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

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `audit_triggers.defs` MIG routine IDs (subsystem 123).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum AuditTriggersRoutine {
    AuditTriggers = 123,
    AuditAnalytics = 124,
}

impl AuditTriggersRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            123 => Self::AuditTriggers,
            124 => Self::AuditAnalytics,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `thread_act.defs` MIG routine IDs (subsystem 3600).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum ThreadActRoutine {
    Terminate = 3600,
    ActGetState = 3601,
    ActSetState = 3602,
    GetState = 3603,
    SetState = 3604,
    Suspend = 3605,
    Resume = 3606,
    Abort = 3607,
    AbortSafely = 3608,
    DepressAbort = 3609,
    GetSpecialPort = 3610,
    SetSpecialPort = 3611,
    Info = 3612,
    SetExceptionPorts = 3613,
    GetExceptionPorts = 3614,
    SwapExceptionPorts = 3615,
    Policy = 3616,
    PolicySet = 3617,
    PolicyGet = 3618,
    Sample = 3619,
    EtapTraceThread = 3620,
    Assign = 3621,
    AssignDefault = 3622,
    GetAssignment = 3623,
    SetPolicy = 3624,
    GetMachVoucher = 3625,
    SetMachVoucher = 3626,
    SwapMachVoucher = 3627,
    ConvertThreadState = 3628,
    GetExceptionPortsInfo = 3630,
    AdoptExceptionHandler = 3631,
    Suspend2 = 3632,
    Resume2 = 3633,
}

impl ThreadActRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            3600 => Self::Terminate,
            3601 => Self::ActGetState,
            3602 => Self::ActSetState,
            3603 => Self::GetState,
            3604 => Self::SetState,
            3605 => Self::Suspend,
            3606 => Self::Resume,
            3607 => Self::Abort,
            3608 => Self::AbortSafely,
            3609 => Self::DepressAbort,
            3610 => Self::GetSpecialPort,
            3611 => Self::SetSpecialPort,
            3612 => Self::Info,
            3613 => Self::SetExceptionPorts,
            3614 => Self::GetExceptionPorts,
            3615 => Self::SwapExceptionPorts,
            3616 => Self::Policy,
            3617 => Self::PolicySet,
            3618 => Self::PolicyGet,
            3619 => Self::Sample,
            3620 => Self::EtapTraceThread,
            3621 => Self::Assign,
            3622 => Self::AssignDefault,
            3623 => Self::GetAssignment,
            3624 => Self::SetPolicy,
            3625 => Self::GetMachVoucher,
            3626 => Self::SetMachVoucher,
            3627 => Self::SwapMachVoucher,
            3628 => Self::ConvertThreadState,
            3630 => Self::GetExceptionPortsInfo,
            3631 => Self::AdoptExceptionHandler,
            3632 => Self::Suspend2,
            3633 => Self::Resume2,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `thread_info` flavors (`mach/thread_info.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum ThreadInfoFlavor {
    Basic = 3,
    Identifier = 4,
    Extended = 5,
    DebugInfoInternal = 6,
    SchedTimeshare = 10,
    SchedRr = 11,
    SchedFifo = 12,
}

impl ThreadInfoFlavor {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            3 => Self::Basic,
            4 => Self::Identifier,
            5 => Self::Extended,
            6 => Self::DebugInfoInternal,
            10 => Self::SchedTimeshare,
            11 => Self::SchedRr,
            12 => Self::SchedFifo,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `thread_get_special_port` / `thread_set_special_port` selectors (`mach/thread_special_ports.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum ThreadSpecialPort {
    Kernel = 1,
    Inspect = 2,
    Read = 3,
}

impl ThreadSpecialPort {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            1 => Self::Kernel,
            2 => Self::Inspect,
            3 => Self::Read,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// Mach scheduling policies (`mach/policy.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum SchedulingPolicy {
    Null = 0,
    Timeshare = 1,
    Rr = 2,
    Fifo = 4,
}

impl SchedulingPolicy {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            0 => Self::Null,
            1 => Self::Timeshare,
            2 => Self::Rr,
            4 => Self::Fifo,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// Mach thread run states (`mach/thread_info.h`, `TH_STATE_*`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum ThreadRunState {
    Running = 1,
    Stopped = 2,
    Waiting = 3,
    Uninterruptible = 4,
    Halted = 5,
}

impl ThreadRunState {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            1 => Self::Running,
            2 => Self::Stopped,
            3 => Self::Waiting,
            4 => Self::Uninterruptible,
            5 => Self::Halted,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `mach_host.defs` (subsystem 200) and `host_priv.defs` (subsystem 400) MIG routine IDs.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum HostRoutine {
    // mach_host.defs (200..=235)
    Info = 200,
    KernelVersion = 201,
    PageSize = 202,
    MemoryObjectMemoryEntry = 203,
    ProcessorInfo = 204,
    GetIoMain = 205,
    GetClockService = 206,
    KmodGetInfo = 207,
    VirtualPhysicalTableInfo = 209,
    ProcessorSetDefault = 213,
    ProcessorSetCreate = 214,
    MemoryObjectMemoryEntry64 = 215,
    Statistics = 216,
    RequestNotification = 217,
    LockgroupInfo = 218,
    Statistics64 = 219,
    MachZoneInfo = 220,
    CreateMachVoucher = 222,
    RegisterMachVoucherAttrManager = 223,
    RegisterWellKnownMachVoucherAttrManager = 224,
    SetAtmDiagnosticFlag = 225,
    GetAtmDiagnosticFlag = 226,
    MachMemoryInfo = 227,
    SetMultiuserConfigFlags = 228,
    GetMultiuserConfigFlags = 229,
    CheckMultiuserMode = 230,
    MachZoneInfoForZone = 231,
    MachMemoryInfoRedacted = 235,
    // host_priv.defs (400..=425)
    GetBootInfo = 400,
    Reboot = 401,
    PrivStatistics = 402,
    DefaultMemoryManager = 403,
    VmWire = 404,
    ThreadWire = 405,
    VmAllocateCpm = 406,
    Processors = 407,
    GetClockControl = 408,
    KmodCreate = 409,
    KmodDestroy = 410,
    KmodControl = 411,
    GetSpecialPort = 412,
    SetSpecialPort = 413,
    SetExceptionPorts = 414,
    GetExceptionPorts = 415,
    SwapExceptionPorts = 416,
    MachVmWire = 418,
    ProcessorSets = 419,
    ProcessorSetPriv = 420,
    SetUndServer = 423,
    GetUndServer = 424,
    KextRequest = 425,
}

impl HostRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            200 => Self::Info,
            201 => Self::KernelVersion,
            202 => Self::PageSize,
            203 => Self::MemoryObjectMemoryEntry,
            204 => Self::ProcessorInfo,
            205 => Self::GetIoMain,
            206 => Self::GetClockService,
            207 => Self::KmodGetInfo,
            209 => Self::VirtualPhysicalTableInfo,
            213 => Self::ProcessorSetDefault,
            214 => Self::ProcessorSetCreate,
            215 => Self::MemoryObjectMemoryEntry64,
            216 => Self::Statistics,
            217 => Self::RequestNotification,
            218 => Self::LockgroupInfo,
            219 => Self::Statistics64,
            220 => Self::MachZoneInfo,
            222 => Self::CreateMachVoucher,
            223 => Self::RegisterMachVoucherAttrManager,
            224 => Self::RegisterWellKnownMachVoucherAttrManager,
            225 => Self::SetAtmDiagnosticFlag,
            226 => Self::GetAtmDiagnosticFlag,
            227 => Self::MachMemoryInfo,
            228 => Self::SetMultiuserConfigFlags,
            229 => Self::GetMultiuserConfigFlags,
            230 => Self::CheckMultiuserMode,
            231 => Self::MachZoneInfoForZone,
            235 => Self::MachMemoryInfoRedacted,
            400 => Self::GetBootInfo,
            401 => Self::Reboot,
            402 => Self::PrivStatistics,
            403 => Self::DefaultMemoryManager,
            404 => Self::VmWire,
            405 => Self::ThreadWire,
            406 => Self::VmAllocateCpm,
            407 => Self::Processors,
            408 => Self::GetClockControl,
            409 => Self::KmodCreate,
            410 => Self::KmodDestroy,
            411 => Self::KmodControl,
            412 => Self::GetSpecialPort,
            413 => Self::SetSpecialPort,
            414 => Self::SetExceptionPorts,
            415 => Self::GetExceptionPorts,
            416 => Self::SwapExceptionPorts,
            418 => Self::MachVmWire,
            419 => Self::ProcessorSets,
            420 => Self::ProcessorSetPriv,
            423 => Self::SetUndServer,
            424 => Self::GetUndServer,
            425 => Self::KextRequest,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `host_security.defs` MIG routine IDs (subsystem 600).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum HostSecurityRoutine {
    CreateTaskToken = 600,
    SetTaskToken = 601,
}

impl HostSecurityRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            600 => Self::CreateTaskToken,
            601 => Self::SetTaskToken,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `host_notify_reply.defs` MIG routine IDs (subsystem 950).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum HostNotifyReplyRoutine {
    CalendarChanged = 950,
    CalendarSet = 951,
}

impl HostNotifyReplyRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            950 => Self::CalendarChanged,
            951 => Self::CalendarSet,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `host_info` flavors (`mach/host_info.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum HostInfoFlavor {
    Basic = 1,
    Sched = 3,
    ResourceSizes = 4,
    Priority = 5,
    SemaphoreTraps = 7,
    MachMsgTrap = 8,
    VmPurgable = 9,
    DebugInfoInternal = 10,
    CanHasDebugger = 11,
    PreferredUserArch = 12,
}

impl HostInfoFlavor {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            1 => Self::Basic,
            3 => Self::Sched,
            4 => Self::ResourceSizes,
            5 => Self::Priority,
            7 => Self::SemaphoreTraps,
            8 => Self::MachMsgTrap,
            9 => Self::VmPurgable,
            10 => Self::DebugInfoInternal,
            11 => Self::CanHasDebugger,
            12 => Self::PreferredUserArch,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `host_statistics` / `host_statistics64` flavors (`mach/host_info.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum HostStatisticsFlavor {
    Load = 1,
    Vm = 2,
    CpuLoad = 3,
    Vm64 = 4,
    Extmod64 = 5,
    ExpiredTask = 6,
    CpuCounters = 8,
}

impl HostStatisticsFlavor {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            1 => Self::Load,
            2 => Self::Vm,
            3 => Self::CpuLoad,
            4 => Self::Vm64,
            5 => Self::Extmod64,
            6 => Self::ExpiredTask,
            8 => Self::CpuCounters,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `host_get_special_port` / `host_set_special_port` selectors (`mach/host_special_ports.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum HostSpecialPort {
    Security = 0,
    Host = 1,
    Priv = 2,
    IoMain = 3,
    DynamicPager = 8,
    AuditControl = 9,
    UserNotification = 10,
    Automountd = 11,
    Lockd = 12,
    KtraceBackground = 13,
    Seatbelt = 14,
    Kextd = 15,
    Launchctl = 16,
    Unfreed = 17,
    Amfid = 18,
    Gssd = 19,
    Telemetry = 20,
    AtmNotification = 21,
    Coalition = 22,
    Sysdiagnose = 23,
    XpcException = 24,
    Containerd = 25,
    Node = 26,
    ResourceNotify = 27,
    Closured = 28,
    Syspolicyd = 29,
    Filecoordinationd = 30,
    Fairplayd = 31,
    Iocompressionstats = 32,
    MemoryError = 33,
    Managedappdistd = 34,
    Doubleagentd = 35,
    Diskimagesiod = 36,
}

impl HostSpecialPort {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            0 => Self::Security,
            1 => Self::Host,
            2 => Self::Priv,
            3 => Self::IoMain,
            8 => Self::DynamicPager,
            9 => Self::AuditControl,
            10 => Self::UserNotification,
            11 => Self::Automountd,
            12 => Self::Lockd,
            13 => Self::KtraceBackground,
            14 => Self::Seatbelt,
            15 => Self::Kextd,
            16 => Self::Launchctl,
            17 => Self::Unfreed,
            18 => Self::Amfid,
            19 => Self::Gssd,
            20 => Self::Telemetry,
            21 => Self::AtmNotification,
            22 => Self::Coalition,
            23 => Self::Sysdiagnose,
            24 => Self::XpcException,
            25 => Self::Containerd,
            26 => Self::Node,
            27 => Self::ResourceNotify,
            28 => Self::Closured,
            29 => Self::Syspolicyd,
            30 => Self::Filecoordinationd,
            31 => Self::Fairplayd,
            32 => Self::Iocompressionstats,
            33 => Self::MemoryError,
            34 => Self::Managedappdistd,
            35 => Self::Doubleagentd,
            36 => Self::Diskimagesiod,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `clock.defs` (1000), `clock_priv.defs` (1200), and `clock_reply.defs` (3125107) routine IDs.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum ClockRoutine {
    GetTime = 1000,
    GetAttributes = 1001,
    Alarm = 1002,
    SetTime = 1200,
    SetAttributes = 1201,
    AlarmReply = 3_125_107,
}

impl ClockRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            1000 => Self::GetTime,
            1001 => Self::GetAttributes,
            1002 => Self::Alarm,
            1200 => Self::SetTime,
            1201 => Self::SetAttributes,
            3_125_107 => Self::AlarmReply,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// Mach clock identifiers (`mach/clock_types.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum ClockId {
    System = 0,
    Calendar = 1,
}

impl ClockId {
    pub const REALTIME: Self = Self::System;

    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            0 => Self::System,
            1 => Self::Calendar,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `clock_get_attributes` / `clock_set_attributes` flavors (`mach/clock_types.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum ClockAttrFlavor {
    GetTimeRes = 1,
    AlarmCurres = 3,
    AlarmMinres = 4,
    AlarmMaxres = 5,
}

impl ClockAttrFlavor {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            1 => Self::GetTimeRes,
            3 => Self::AlarmCurres,
            4 => Self::AlarmMinres,
            5 => Self::AlarmMaxres,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `exc.defs` (2401..=2403) and `mach_exc.defs` (2405..=2407) MIG routine IDs.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum ExceptionRoutine {
    Raise = 2401,
    RaiseState = 2402,
    RaiseStateIdentity = 2403,
    MachRaise = 2405,
    MachRaiseState = 2406,
    MachRaiseStateIdentity = 2407,
}

impl ExceptionRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            2401 => Self::Raise,
            2402 => Self::RaiseState,
            2403 => Self::RaiseStateIdentity,
            2405 => Self::MachRaise,
            2406 => Self::MachRaiseState,
            2407 => Self::MachRaiseStateIdentity,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `device/device.defs` / IOKit MIG routine IDs (subsystem 2800).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum IOKitRoutine {
    ObjectGetClass = 2800,
    ObjectConformsTo = 2801,
    IteratorNext = 2802,
    IteratorReset = 2803,
    ServiceGetMatchingServices = 2804,
    RegistryEntryGetProperty = 2805,
    RegistryCreateIterator = 2806,
    RegistryIteratorEnterEntry = 2807,
    RegistryIteratorExitEntry = 2808,
    RegistryEntryFromPath = 2809,
    RegistryEntryGetName = 2810,
    RegistryEntryGetProperties = 2811,
    RegistryEntryGetPropertyBytes = 2812,
    RegistryEntryGetChildIterator = 2813,
    RegistryEntryGetParentIterator = 2814,
    ConnectMapSharedMemory = 2815,
    ServiceClose = 2816,
    ConnectGetService = 2817,
    ConnectAddClient = 2820,
    ConnectSetProperties = 2821,
    RegistryEntryGetPath = 2826,
    RegistryGetRootEntry = 2827,
    RegistryEntrySetProperties = 2828,
    RegistryEntryInPlane = 2829,
    ObjectGetRetainCount = 2830,
    ServiceGetBusyState = 2831,
    ServiceWaitQuiet = 2832,
    RegistryEntryCreateIterator = 2833,
    IteratorIsValid = 2834,
    CatalogSendData = 2836,
    CatalogTerminate = 2837,
    CatalogGetData = 2838,
    CatalogGetGenCount = 2839,
    CatalogModuleLoaded = 2840,
    CatalogReset = 2841,
    ServiceRequestProbe = 2842,
    RegistryEntryGetNameInPlane = 2843,
    ServiceMatchPropertyTable = 2844,
    ConnectGetNotificationSemaphore = 2852,
    RegistryEntryGetLocationInPlane = 2854,
    RegistryEntryGetPropertyRecursively = 2855,
    ServiceGetState = 2856,
    ServiceGetMatchingServicesOol = 2857,
    ServiceMatchPropertyTableOol = 2858,
    ObjectGetSuperclass = 2860,
    ObjectGetBundleIdentifier = 2861,
    ServiceOpenExtended = 2862,
    ConnectMapMemoryIntoTask = 2863,
    ConnectUnmapMemoryFromTask = 2864,
    ConnectMethod = 2865,
    ConnectAsyncMethod = 2866,
    ConnectSetNotificationPort = 2867,
    ServiceAddNotification = 2868,
    ServiceAddInterestNotification = 2869,
    ServiceAddNotificationOol = 2870,
    RegistryEntryGetRegistryEntryId = 2871,
    ConnectMethodVarOutput = 2872,
    ServiceGetMatchingService = 2873,
    ServiceGetMatchingServiceOol = 2874,
    ServiceGetAuthorizationId = 2875,
    ServiceSetAuthorizationId = 2876,
    ServerVersion = 2877,
    RegistryEntryGetPropertiesBin = 2878,
    RegistryEntryGetPropertyBin = 2879,
    ServiceGetMatchingServiceBin = 2880,
    ServiceGetMatchingServicesBin = 2881,
    ServiceMatchPropertyTableBin = 2882,
    ServiceAddNotificationBin = 2884,
    RegistryEntryGetPathOol = 2885,
    RegistryEntryFromPathOol = 2886,
    DeviceTreeEntryExistsWithName = 2887,
    RegistryEntryGetPropertiesBinBuf = 2888,
    RegistryEntryGetPropertyBinBuf = 2889,
    ServiceWaitQuietWithOptions = 2890,
    ServiceGetWaitInfo = 2891,
}

impl IOKitRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            2800 => Self::ObjectGetClass,
            2801 => Self::ObjectConformsTo,
            2802 => Self::IteratorNext,
            2803 => Self::IteratorReset,
            2804 => Self::ServiceGetMatchingServices,
            2805 => Self::RegistryEntryGetProperty,
            2806 => Self::RegistryCreateIterator,
            2807 => Self::RegistryIteratorEnterEntry,
            2808 => Self::RegistryIteratorExitEntry,
            2809 => Self::RegistryEntryFromPath,
            2810 => Self::RegistryEntryGetName,
            2811 => Self::RegistryEntryGetProperties,
            2812 => Self::RegistryEntryGetPropertyBytes,
            2813 => Self::RegistryEntryGetChildIterator,
            2814 => Self::RegistryEntryGetParentIterator,
            2815 => Self::ConnectMapSharedMemory,
            2816 => Self::ServiceClose,
            2817 => Self::ConnectGetService,
            2820 => Self::ConnectAddClient,
            2821 => Self::ConnectSetProperties,
            2826 => Self::RegistryEntryGetPath,
            2827 => Self::RegistryGetRootEntry,
            2828 => Self::RegistryEntrySetProperties,
            2829 => Self::RegistryEntryInPlane,
            2830 => Self::ObjectGetRetainCount,
            2831 => Self::ServiceGetBusyState,
            2832 => Self::ServiceWaitQuiet,
            2833 => Self::RegistryEntryCreateIterator,
            2834 => Self::IteratorIsValid,
            2836 => Self::CatalogSendData,
            2837 => Self::CatalogTerminate,
            2838 => Self::CatalogGetData,
            2839 => Self::CatalogGetGenCount,
            2840 => Self::CatalogModuleLoaded,
            2841 => Self::CatalogReset,
            2842 => Self::ServiceRequestProbe,
            2843 => Self::RegistryEntryGetNameInPlane,
            2844 => Self::ServiceMatchPropertyTable,
            2852 => Self::ConnectGetNotificationSemaphore,
            2854 => Self::RegistryEntryGetLocationInPlane,
            2855 => Self::RegistryEntryGetPropertyRecursively,
            2856 => Self::ServiceGetState,
            2857 => Self::ServiceGetMatchingServicesOol,
            2858 => Self::ServiceMatchPropertyTableOol,
            2860 => Self::ObjectGetSuperclass,
            2861 => Self::ObjectGetBundleIdentifier,
            2862 => Self::ServiceOpenExtended,
            2863 => Self::ConnectMapMemoryIntoTask,
            2864 => Self::ConnectUnmapMemoryFromTask,
            2865 => Self::ConnectMethod,
            2866 => Self::ConnectAsyncMethod,
            2867 => Self::ConnectSetNotificationPort,
            2868 => Self::ServiceAddNotification,
            2869 => Self::ServiceAddInterestNotification,
            2870 => Self::ServiceAddNotificationOol,
            2871 => Self::RegistryEntryGetRegistryEntryId,
            2872 => Self::ConnectMethodVarOutput,
            2873 => Self::ServiceGetMatchingService,
            2874 => Self::ServiceGetMatchingServiceOol,
            2875 => Self::ServiceGetAuthorizationId,
            2876 => Self::ServiceSetAuthorizationId,
            2877 => Self::ServerVersion,
            2878 => Self::RegistryEntryGetPropertiesBin,
            2879 => Self::RegistryEntryGetPropertyBin,
            2880 => Self::ServiceGetMatchingServiceBin,
            2881 => Self::ServiceGetMatchingServicesBin,
            2882 => Self::ServiceMatchPropertyTableBin,
            2884 => Self::ServiceAddNotificationBin,
            2885 => Self::RegistryEntryGetPathOol,
            2886 => Self::RegistryEntryFromPathOol,
            2887 => Self::DeviceTreeEntryExistsWithName,
            2888 => Self::RegistryEntryGetPropertiesBinBuf,
            2889 => Self::RegistryEntryGetPropertyBinBuf,
            2890 => Self::ServiceWaitQuietWithOptions,
            2891 => Self::ServiceGetWaitInfo,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// IOKit return codes (`IOKit/IOReturn.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum IOReturn {
    Success = 0x0000_0000,
    Invalid = 0xe000_0001,
    Error = 0xe000_02bc,
    NoMemory = 0xe000_02bd,
    NoResources = 0xe000_02be,
    IpcError = 0xe000_02bf,
    NoDevice = 0xe000_02c0,
    NotPrivileged = 0xe000_02c1,
    BadArgument = 0xe000_02c2,
    LockedRead = 0xe000_02c3,
    LockedWrite = 0xe000_02c4,
    ExclusiveAccess = 0xe000_02c5,
    BadMessageId = 0xe000_02c6,
    Unsupported = 0xe000_02c7,
    VmError = 0xe000_02c8,
    InternalError = 0xe000_02c9,
    IoError = 0xe000_02ca,
    CannotLock = 0xe000_02cc,
    NotOpen = 0xe000_02cd,
    NotReadable = 0xe000_02ce,
    NotWritable = 0xe000_02cf,
    NotAligned = 0xe000_02d0,
    BadMedia = 0xe000_02d1,
    StillOpen = 0xe000_02d2,
    RldError = 0xe000_02d3,
    DmaError = 0xe000_02d4,
    Busy = 0xe000_02d5,
    Timeout = 0xe000_02d6,
    Offline = 0xe000_02d7,
    NotReady = 0xe000_02d8,
    NotAttached = 0xe000_02d9,
    NoChannels = 0xe000_02da,
    NoSpace = 0xe000_02db,
    PortExists = 0xe000_02dd,
    CannotWire = 0xe000_02de,
    NoInterrupt = 0xe000_02df,
    NoFrames = 0xe000_02e0,
    MessageTooLarge = 0xe000_02e1,
    NotPermitted = 0xe000_02e2,
    NoPower = 0xe000_02e3,
    NoMedia = 0xe000_02e4,
    UnformattedMedia = 0xe000_02e5,
    UnsupportedMode = 0xe000_02e6,
    Underrun = 0xe000_02e7,
    Overrun = 0xe000_02e8,
    DeviceError = 0xe000_02e9,
    NoCompletion = 0xe000_02ea,
    Aborted = 0xe000_02eb,
    NoBandwidth = 0xe000_02ec,
    NotResponding = 0xe000_02ed,
    IsoTooOld = 0xe000_02ee,
    IsoTooNew = 0xe000_02ef,
    NotFound = 0xe000_02f0,
}

impl IOReturn {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            0x0000_0000 => Self::Success,
            0xe000_0001 => Self::Invalid,
            0xe000_02bc => Self::Error,
            0xe000_02bd => Self::NoMemory,
            0xe000_02be => Self::NoResources,
            0xe000_02bf => Self::IpcError,
            0xe000_02c0 => Self::NoDevice,
            0xe000_02c1 => Self::NotPrivileged,
            0xe000_02c2 => Self::BadArgument,
            0xe000_02c3 => Self::LockedRead,
            0xe000_02c4 => Self::LockedWrite,
            0xe000_02c5 => Self::ExclusiveAccess,
            0xe000_02c6 => Self::BadMessageId,
            0xe000_02c7 => Self::Unsupported,
            0xe000_02c8 => Self::VmError,
            0xe000_02c9 => Self::InternalError,
            0xe000_02ca => Self::IoError,
            0xe000_02cc => Self::CannotLock,
            0xe000_02cd => Self::NotOpen,
            0xe000_02ce => Self::NotReadable,
            0xe000_02cf => Self::NotWritable,
            0xe000_02d0 => Self::NotAligned,
            0xe000_02d1 => Self::BadMedia,
            0xe000_02d2 => Self::StillOpen,
            0xe000_02d3 => Self::RldError,
            0xe000_02d4 => Self::DmaError,
            0xe000_02d5 => Self::Busy,
            0xe000_02d6 => Self::Timeout,
            0xe000_02d7 => Self::Offline,
            0xe000_02d8 => Self::NotReady,
            0xe000_02d9 => Self::NotAttached,
            0xe000_02da => Self::NoChannels,
            0xe000_02db => Self::NoSpace,
            0xe000_02dd => Self::PortExists,
            0xe000_02de => Self::CannotWire,
            0xe000_02df => Self::NoInterrupt,
            0xe000_02e0 => Self::NoFrames,
            0xe000_02e1 => Self::MessageTooLarge,
            0xe000_02e2 => Self::NotPermitted,
            0xe000_02e3 => Self::NoPower,
            0xe000_02e4 => Self::NoMedia,
            0xe000_02e5 => Self::UnformattedMedia,
            0xe000_02e6 => Self::UnsupportedMode,
            0xe000_02e7 => Self::Underrun,
            0xe000_02e8 => Self::Overrun,
            0xe000_02e9 => Self::DeviceError,
            0xe000_02ea => Self::NoCompletion,
            0xe000_02eb => Self::Aborted,
            0xe000_02ec => Self::NoBandwidth,
            0xe000_02ed => Self::NotResponding,
            0xe000_02ee => Self::IsoTooOld,
            0xe000_02ef => Self::IsoTooNew,
            0xe000_02f0 => Self::NotFound,
            _ => return None,
        })
    }

    pub const fn code(self) -> u32 {
        self as u32
    }
}

/// `processor.defs` MIG routine IDs (subsystem 3000).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum ProcessorRoutine {
    Start = 3000,
    Exit = 3001,
    Info = 3002,
    Control = 3003,
    Assign = 3004,
    GetAssignment = 3005,
}

impl ProcessorRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            3000 => Self::Start,
            3001 => Self::Exit,
            3002 => Self::Info,
            3003 => Self::Control,
            3004 => Self::Assign,
            3005 => Self::GetAssignment,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `mach_port.defs` MIG routine IDs (subsystem 3200).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum MachPortRoutine {
    Names = 3200,
    Type = 3201,
    Rename = 3202,
    AllocateName = 3203,
    Allocate = 3204,
    Destroy = 3205,
    Deallocate = 3206,
    GetRefs = 3207,
    ModRefs = 3208,
    Peek = 3209,
    SetMscount = 3210,
    GetSetStatus = 3211,
    MoveMember = 3212,
    RequestNotification = 3213,
    InsertRight = 3214,
    ExtractRight = 3215,
    SetSeqno = 3216,
    GetAttributes = 3217,
    SetAttributes = 3218,
    AllocateQos = 3219,
    AllocateFull = 3220,
    TaskSetPortSpace = 3221,
    GetSrights = 3222,
    SpaceInfo = 3223,
    DnrequestInfo = 3224,
    KernelObject = 3225,
    InsertMember = 3226,
    ExtractMember = 3227,
    GetContext = 3228,
    SetContext = 3229,
    Kobject = 3230,
    Construct = 3231,
    Destruct = 3232,
    Guard = 3233,
    Unguard = 3234,
    SpaceBasicInfo = 3235,
    SpecialReplyPortResetLink = 3236,
    GuardWithFlags = 3237,
    SwapGuard = 3238,
    KobjectDescription = 3239,
    IsConnectionForService = 3240,
    GetServicePortInfo = 3241,
    AssertAttributes = 3242,
}

impl MachPortRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            3200 => Self::Names,
            3201 => Self::Type,
            3202 => Self::Rename,
            3203 => Self::AllocateName,
            3204 => Self::Allocate,
            3205 => Self::Destroy,
            3206 => Self::Deallocate,
            3207 => Self::GetRefs,
            3208 => Self::ModRefs,
            3209 => Self::Peek,
            3210 => Self::SetMscount,
            3211 => Self::GetSetStatus,
            3212 => Self::MoveMember,
            3213 => Self::RequestNotification,
            3214 => Self::InsertRight,
            3215 => Self::ExtractRight,
            3216 => Self::SetSeqno,
            3217 => Self::GetAttributes,
            3218 => Self::SetAttributes,
            3219 => Self::AllocateQos,
            3220 => Self::AllocateFull,
            3221 => Self::TaskSetPortSpace,
            3222 => Self::GetSrights,
            3223 => Self::SpaceInfo,
            3224 => Self::DnrequestInfo,
            3225 => Self::KernelObject,
            3226 => Self::InsertMember,
            3227 => Self::ExtractMember,
            3228 => Self::GetContext,
            3229 => Self::SetContext,
            3230 => Self::Kobject,
            3231 => Self::Construct,
            3232 => Self::Destruct,
            3233 => Self::Guard,
            3234 => Self::Unguard,
            3235 => Self::SpaceBasicInfo,
            3236 => Self::SpecialReplyPortResetLink,
            3237 => Self::GuardWithFlags,
            3238 => Self::SwapGuard,
            3239 => Self::KobjectDescription,
            3240 => Self::IsConnectionForService,
            3241 => Self::GetServicePortInfo,
            3242 => Self::AssertAttributes,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `mach_port_get_attributes` / `mach_port_set_attributes` flavors (`mach/port.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum MachPortFlavor {
    Limits = 1,
    ReceiveStatus = 2,
    DnrequestsSize = 3,
    Tempowner = 4,
    ImportanceReceiver = 5,
    DenapReceiver = 6,
    InfoExt = 7,
    GuardInfo = 8,
    ServiceThrottled = 9,
}

impl MachPortFlavor {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            1 => Self::Limits,
            2 => Self::ReceiveStatus,
            3 => Self::DnrequestsSize,
            4 => Self::Tempowner,
            5 => Self::ImportanceReceiver,
            6 => Self::DenapReceiver,
            7 => Self::InfoExt,
            8 => Self::GuardInfo,
            9 => Self::ServiceThrottled,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `task.defs` (3400..=3465) and `task_restartable.defs` (8000..=8001) MIG routine IDs.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum TaskRoutine {
    Create = 3400,
    Terminate = 3401,
    Threads = 3402,
    PortsRegister = 3403,
    PortsLookup = 3404,
    Info = 3405,
    SetInfo = 3406,
    Suspend = 3407,
    Resume = 3408,
    GetSpecialPort = 3409,
    SetSpecialPort = 3410,
    ThreadCreate = 3411,
    ThreadCreateRunning = 3412,
    SetExceptionPorts = 3413,
    GetExceptionPorts = 3414,
    SwapExceptionPorts = 3415,
    LockSetCreate = 3416,
    LockSetDestroy = 3417,
    SemaphoreCreate = 3418,
    SemaphoreDestroy = 3419,
    PolicySet = 3420,
    PolicyGet = 3421,
    Sample = 3422,
    Policy = 3423,
    SetEmulation = 3424,
    GetEmulationVector = 3425,
    SetEmulationVector = 3426,
    SetRasPc = 3427,
    ZoneInfo = 3428,
    Assign = 3429,
    AssignDefault = 3430,
    GetAssignment = 3431,
    SetPolicy = 3432,
    GetState = 3433,
    SetState = 3434,
    SetPhysFootprintLimit = 3435,
    Suspend2 = 3436,
    Resume2 = 3437,
    PurgableInfo = 3438,
    GetMachVoucher = 3439,
    SetMachVoucher = 3440,
    SwapMachVoucher = 3441,
    GenerateCorpse = 3442,
    MapCorpseInfo = 3443,
    RegisterDyldImageInfos = 3444,
    UnregisterDyldImageInfos = 3445,
    GetDyldImageInfos = 3446,
    RegisterDyldSharedCacheImageInfo = 3447,
    RegisterDyldSetDyldState = 3448,
    RegisterDyldGetProcessState = 3449,
    MapCorpseInfo64 = 3450,
    Inspect = 3451,
    GetExcGuardBehavior = 3452,
    SetExcGuardBehavior = 3453,
    IsSelf = 3455,
    DyldProcessInfoNotifyRegister = 3456,
    CreateIdentityToken = 3457,
    IdentityTokenGetTaskPort = 3458,
    DyldProcessInfoNotifyDeregister = 3459,
    GetExceptionPortsInfo = 3460,
    TestSyncUpcall = 3461,
    SetCorpseForkingBehavior = 3462,
    TestAsyncUpcallPropagation = 3463,
    MapKcdataObject64 = 3464,
    RegisterHardenedExceptionHandler = 3465,
    RestartableRangesRegister = 8000,
    RestartableRangesSynchronize = 8001,
}

impl TaskRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            3400 => Self::Create,
            3401 => Self::Terminate,
            3402 => Self::Threads,
            3403 => Self::PortsRegister,
            3404 => Self::PortsLookup,
            3405 => Self::Info,
            3406 => Self::SetInfo,
            3407 => Self::Suspend,
            3408 => Self::Resume,
            3409 => Self::GetSpecialPort,
            3410 => Self::SetSpecialPort,
            3411 => Self::ThreadCreate,
            3412 => Self::ThreadCreateRunning,
            3413 => Self::SetExceptionPorts,
            3414 => Self::GetExceptionPorts,
            3415 => Self::SwapExceptionPorts,
            3416 => Self::LockSetCreate,
            3417 => Self::LockSetDestroy,
            3418 => Self::SemaphoreCreate,
            3419 => Self::SemaphoreDestroy,
            3420 => Self::PolicySet,
            3421 => Self::PolicyGet,
            3422 => Self::Sample,
            3423 => Self::Policy,
            3424 => Self::SetEmulation,
            3425 => Self::GetEmulationVector,
            3426 => Self::SetEmulationVector,
            3427 => Self::SetRasPc,
            3428 => Self::ZoneInfo,
            3429 => Self::Assign,
            3430 => Self::AssignDefault,
            3431 => Self::GetAssignment,
            3432 => Self::SetPolicy,
            3433 => Self::GetState,
            3434 => Self::SetState,
            3435 => Self::SetPhysFootprintLimit,
            3436 => Self::Suspend2,
            3437 => Self::Resume2,
            3438 => Self::PurgableInfo,
            3439 => Self::GetMachVoucher,
            3440 => Self::SetMachVoucher,
            3441 => Self::SwapMachVoucher,
            3442 => Self::GenerateCorpse,
            3443 => Self::MapCorpseInfo,
            3444 => Self::RegisterDyldImageInfos,
            3445 => Self::UnregisterDyldImageInfos,
            3446 => Self::GetDyldImageInfos,
            3447 => Self::RegisterDyldSharedCacheImageInfo,
            3448 => Self::RegisterDyldSetDyldState,
            3449 => Self::RegisterDyldGetProcessState,
            3450 => Self::MapCorpseInfo64,
            3451 => Self::Inspect,
            3452 => Self::GetExcGuardBehavior,
            3453 => Self::SetExcGuardBehavior,
            3455 => Self::IsSelf,
            3456 => Self::DyldProcessInfoNotifyRegister,
            3457 => Self::CreateIdentityToken,
            3458 => Self::IdentityTokenGetTaskPort,
            3459 => Self::DyldProcessInfoNotifyDeregister,
            3460 => Self::GetExceptionPortsInfo,
            3461 => Self::TestSyncUpcall,
            3462 => Self::SetCorpseForkingBehavior,
            3463 => Self::TestAsyncUpcallPropagation,
            3464 => Self::MapKcdataObject64,
            3465 => Self::RegisterHardenedExceptionHandler,
            8000 => Self::RestartableRangesRegister,
            8001 => Self::RestartableRangesSynchronize,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `task_identity_token_get_task_port` flavors (`mach/mach_types.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum TaskFlavor {
    Control = 0,
    Read = 1,
    Inspect = 2,
    Name = 3,
}

impl TaskFlavor {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            0 => Self::Control,
            1 => Self::Read,
            2 => Self::Inspect,
            3 => Self::Name,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `task_info` flavors (`mach/task_info.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum TaskInfoFlavor {
    AbsoluteTime = 1,
    Events = 2,
    ThreadTimes = 3,
    TaskBasic32 = 4,
    TaskBasic64 = 5,
    TaskBasic2_32 = 6,
    KernelMemory = 7,
    SchedTimeshare = 10,
    SchedRr = 11,
    SchedFifo = 12,
    SecurityToken = 13,
    Sched = 14,
    AuditToken = 15,
    AffinityTag = 16,
    Dyld = 17,
    TaskBasic64_2 = 18,
    Extmod = 19,
    MachTaskBasic = 20,
    Power = 21,
    TaskVmInfo = 22,
    TaskVmInfoPurgeable = 23,
    TraceMemory = 24,
    WaitState = 25,
    PowerV2 = 26,
    TaskVmInfoPurgeableAccount = 27,
    Flags = 28,
    DebugInfoInternal = 29,
    SecurityConfig = 32,
    IpcSpacePolicy = 33,
    VmSharedCache = 34,
    SharedRegion = 35,
}

impl TaskInfoFlavor {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            1 => Self::AbsoluteTime,
            2 => Self::Events,
            3 => Self::ThreadTimes,
            4 => Self::TaskBasic32,
            5 => Self::TaskBasic64,
            6 => Self::TaskBasic2_32,
            7 => Self::KernelMemory,
            10 => Self::SchedTimeshare,
            11 => Self::SchedRr,
            12 => Self::SchedFifo,
            13 => Self::SecurityToken,
            14 => Self::Sched,
            15 => Self::AuditToken,
            16 => Self::AffinityTag,
            17 => Self::Dyld,
            18 => Self::TaskBasic64_2,
            19 => Self::Extmod,
            20 => Self::MachTaskBasic,
            21 => Self::Power,
            22 => Self::TaskVmInfo,
            23 => Self::TaskVmInfoPurgeable,
            24 => Self::TraceMemory,
            25 => Self::WaitState,
            26 => Self::PowerV2,
            27 => Self::TaskVmInfoPurgeableAccount,
            28 => Self::Flags,
            29 => Self::DebugInfoInternal,
            32 => Self::SecurityConfig,
            33 => Self::IpcSpacePolicy,
            34 => Self::VmSharedCache,
            35 => Self::SharedRegion,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `task_get_special_port` / `task_set_special_port` selectors (`mach/task_special_ports.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum TaskSpecialPort {
    Kernel = 1,
    Host = 2,
    Name = 3,
    Bootstrap = 4,
    Inspect = 5,
    Read = 6,
    /// `TASK_ACCESS_PORT` (9), repurposed as the CoreAnimation render server special port on iOS.
    RenderServer = 9,
    DebugControl = 10,
    ResourceNotify = 11,
}

impl TaskSpecialPort {
    pub const ACCESS: Self = Self::RenderServer;

    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            1 => Self::Kernel,
            2 => Self::Host,
            3 => Self::Name,
            4 => Self::Bootstrap,
            5 => Self::Inspect,
            6 => Self::Read,
            9 => Self::RenderServer,
            10 => Self::DebugControl,
            11 => Self::ResourceNotify,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// Thread state flavors (`mach/arm/thread_status.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum ThreadStateFlavor {
    ArmUnifiedThreadState = 1,
    ArmVfpState = 2,
    ArmExceptionState = 3,
    ArmDebugState = 4,
    ArmThreadState64 = 6,
    ArmExceptionState64 = 7,
    ArmThreadState32 = 9,
    ArmExceptionState64V2 = 10,
    ArmDebugState32 = 14,
    ArmDebugState64 = 15,
    ArmNeonState = 16,
    ArmNeonState64 = 17,
    ArmCpmuState64 = 18,
    ArmPageinState = 27,
    ArmSmeState = 28,
    ArmSveZState1 = 29,
    ArmSveZState2 = 30,
    ArmSvePState = 31,
    ArmSmeZaState1 = 32,
    ArmSmeZaState2 = 33,
    ArmSmeZaState3 = 34,
    ArmSmeZaState4 = 35,
    ArmSmeZaState5 = 36,
    ArmSmeZaState6 = 37,
    ArmSmeZaState7 = 38,
    ArmSmeZaState8 = 39,
    ArmSmeZaState9 = 40,
    ArmSmeZaState10 = 41,
    ArmSmeZaState11 = 42,
    ArmSmeZaState12 = 43,
    ArmSmeZaState13 = 44,
    ArmSmeZaState14 = 45,
    ArmSmeZaState15 = 46,
    ArmSmeZaState16 = 47,
    ArmSme2State = 48,
}

impl ThreadStateFlavor {
    pub const ARM_THREAD_STATE: Self = Self::ArmUnifiedThreadState;

    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            1 => Self::ArmUnifiedThreadState,
            2 => Self::ArmVfpState,
            3 => Self::ArmExceptionState,
            4 => Self::ArmDebugState,
            6 => Self::ArmThreadState64,
            7 => Self::ArmExceptionState64,
            9 => Self::ArmThreadState32,
            10 => Self::ArmExceptionState64V2,
            14 => Self::ArmDebugState32,
            15 => Self::ArmDebugState64,
            16 => Self::ArmNeonState,
            17 => Self::ArmNeonState64,
            18 => Self::ArmCpmuState64,
            27 => Self::ArmPageinState,
            28 => Self::ArmSmeState,
            29 => Self::ArmSveZState1,
            30 => Self::ArmSveZState2,
            31 => Self::ArmSvePState,
            32 => Self::ArmSmeZaState1,
            33 => Self::ArmSmeZaState2,
            34 => Self::ArmSmeZaState3,
            35 => Self::ArmSmeZaState4,
            36 => Self::ArmSmeZaState5,
            37 => Self::ArmSmeZaState6,
            38 => Self::ArmSmeZaState7,
            39 => Self::ArmSmeZaState8,
            40 => Self::ArmSmeZaState9,
            41 => Self::ArmSmeZaState10,
            42 => Self::ArmSmeZaState11,
            43 => Self::ArmSmeZaState12,
            44 => Self::ArmSmeZaState13,
            45 => Self::ArmSmeZaState14,
            46 => Self::ArmSmeZaState15,
            47 => Self::ArmSmeZaState16,
            48 => Self::ArmSme2State,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `vm_map.defs` MIG routine IDs (subsystem 3800).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum VmMapRoutine {
    Region = 3800,
    Allocate = 3801,
    Deallocate = 3802,
    Protect = 3803,
    Inherit = 3804,
    Read = 3805,
    ReadList = 3806,
    Write = 3807,
    Copy = 3808,
    ReadOverwrite = 3809,
    Msync = 3810,
    BehaviorSet = 3811,
    Map = 3812,
    MachineAttribute = 3813,
    Remap = 3814,
    TaskWire = 3815,
    MakeMemoryEntry = 3816,
    PageQuery = 3817,
    MachVmRegionInfo = 3818,
    MappedPagesInfo = 3819,
    RegionRecurse = 3821,
    RegionRecurse64 = 3822,
    MachVmRegionInfo64 = 3823,
    Region64 = 3824,
    MakeMemoryEntry64 = 3825,
    Map64 = 3826,
    PurgableControl = 3830,
    ExecLockdown = 3831,
    RemapNew = 3832,
    Reallocate = 3833,
}

impl VmMapRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            3800 => Self::Region,
            3801 => Self::Allocate,
            3802 => Self::Deallocate,
            3803 => Self::Protect,
            3804 => Self::Inherit,
            3805 => Self::Read,
            3806 => Self::ReadList,
            3807 => Self::Write,
            3808 => Self::Copy,
            3809 => Self::ReadOverwrite,
            3810 => Self::Msync,
            3811 => Self::BehaviorSet,
            3812 => Self::Map,
            3813 => Self::MachineAttribute,
            3814 => Self::Remap,
            3815 => Self::TaskWire,
            3816 => Self::MakeMemoryEntry,
            3817 => Self::PageQuery,
            3818 => Self::MachVmRegionInfo,
            3819 => Self::MappedPagesInfo,
            3821 => Self::RegionRecurse,
            3822 => Self::RegionRecurse64,
            3823 => Self::MachVmRegionInfo64,
            3824 => Self::Region64,
            3825 => Self::MakeMemoryEntry64,
            3826 => Self::Map64,
            3830 => Self::PurgableControl,
            3831 => Self::ExecLockdown,
            3832 => Self::RemapNew,
            3833 => Self::Reallocate,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `processor_set.defs` MIG routine IDs (subsystem 4000).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum ProcessorSetRoutine {
    Statistics = 4000,
    Destroy = 4001,
    MaxPriority = 4002,
    PolicyEnable = 4003,
    PolicyDisable = 4004,
    Tasks = 4005,
    Threads = 4006,
    PolicyControl = 4007,
    StackUsage = 4008,
    Info = 4009,
    TasksWithFlavor = 4010,
}

impl ProcessorSetRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            4000 => Self::Statistics,
            4001 => Self::Destroy,
            4002 => Self::MaxPriority,
            4003 => Self::PolicyEnable,
            4004 => Self::PolicyDisable,
            4005 => Self::Tasks,
            4006 => Self::Threads,
            4007 => Self::PolicyControl,
            4008 => Self::StackUsage,
            4009 => Self::Info,
            4010 => Self::TasksWithFlavor,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `mach_vm.defs` MIG routine IDs (subsystem 4800).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum MachVmRoutine {
    Allocate = 4800,
    Deallocate = 4801,
    Protect = 4802,
    Inherit = 4803,
    Read = 4804,
    ReadList = 4805,
    Write = 4806,
    Copy = 4807,
    ReadOverwrite = 4808,
    Msync = 4809,
    BehaviorSet = 4810,
    Map = 4811,
    MachineAttribute = 4812,
    Remap = 4813,
    PageQuery = 4814,
    RegionRecurse = 4815,
    Region = 4816,
    MakeMemoryEntry = 4817,
    PurgableControl = 4818,
    PageInfo = 4819,
    PageRangeQuery = 4820,
    RemapNew = 4821,
    DeferredReclamationBufferAllocate = 4822,
    DeferredReclamationBufferFlush = 4823,
    RangeCreate = 4825,
    DeferredReclamationBufferResize = 4826,
    UpdatePointersWithRemoteTags = 4827,
    DeferredReclamationBufferQuery = 4828,
    Reallocate = 4829,
}

impl MachVmRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            4800 => Self::Allocate,
            4801 => Self::Deallocate,
            4802 => Self::Protect,
            4803 => Self::Inherit,
            4804 => Self::Read,
            4805 => Self::ReadList,
            4806 => Self::Write,
            4807 => Self::Copy,
            4808 => Self::ReadOverwrite,
            4809 => Self::Msync,
            4810 => Self::BehaviorSet,
            4811 => Self::Map,
            4812 => Self::MachineAttribute,
            4813 => Self::Remap,
            4814 => Self::PageQuery,
            4815 => Self::RegionRecurse,
            4816 => Self::Region,
            4817 => Self::MakeMemoryEntry,
            4818 => Self::PurgableControl,
            4819 => Self::PageInfo,
            4820 => Self::PageRangeQuery,
            4821 => Self::RemapNew,
            4822 => Self::DeferredReclamationBufferAllocate,
            4823 => Self::DeferredReclamationBufferFlush,
            4825 => Self::RangeCreate,
            4826 => Self::DeferredReclamationBufferResize,
            4827 => Self::UpdatePointersWithRemoteTags,
            4828 => Self::DeferredReclamationBufferQuery,
            4829 => Self::Reallocate,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `memory_entry.defs` MIG routine IDs (subsystem 4900).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum MemoryEntryRoutine {
    PurgableControl = 4900,
    AccessTracking = 4901,
    Ownership = 4902,
    GetPageCounts = 4903,
    RegionInfo = 4904,
}

impl MemoryEntryRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            4900 => Self::PurgableControl,
            4901 => Self::AccessTracking,
            4902 => Self::Ownership,
            4903 => Self::GetPageCounts,
            4904 => Self::RegionInfo,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `telemetry_notification.defs` MIG routine IDs (subsystem 5100).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum TelemetryNotificationRoutine {
    TelemetryNotification = 5100,
}

impl TelemetryNotificationRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            5100 => Self::TelemetryNotification,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `mach_voucher.defs` MIG routine IDs (subsystem 5400).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum MachVoucherRoutine {
    ExtractAttrContent = 5400,
    ExtractAttrRecipe = 5401,
    ExtractAllAttrRecipes = 5402,
    AttrCommand = 5403,
    DebugInfo = 5404,
}

impl MachVoucherRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            5400 => Self::ExtractAttrContent,
            5401 => Self::ExtractAttrRecipe,
            5402 => Self::ExtractAllAttrRecipes,
            5403 => Self::AttrCommand,
            5404 => Self::DebugInfo,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `mach_voucher_attr_control.defs` MIG routine IDs (subsystem 5600).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum MachVoucherAttrControlRoutine {
    GetValues = 5600,
    CreateMachVoucher = 5601,
}

impl MachVoucherAttrControlRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            5600 => Self::GetValues,
            5601 => Self::CreateMachVoucher,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `memory_error_notification.defs` MIG routine IDs (subsystem 5900).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum MemoryErrorNotificationRoutine {
    MemoryErrorNotification = 5900,
    MccMemoryErrorNotification = 5901,
    LlcMemoryErrorNotification = 5902,
}

impl MemoryErrorNotificationRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            5900 => Self::MemoryErrorNotification,
            5901 => Self::MccMemoryErrorNotification,
            5902 => Self::LlcMemoryErrorNotification,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `doubleagent_mig.defs` MIG routine IDs (subsystem 6300).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum DoubleAgentRoutine {
    LookupXattr = 6300,
    AllocateXattr = 6301,
    ListXattrs = 6302,
    RemoveXattr = 6303,
}

impl DoubleAgentRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            6300 => Self::LookupXattr,
            6301 => Self::AllocateXattr,
            6302 => Self::ListXattrs,
            6303 => Self::RemoveXattr,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `task_access.defs` MIG routine IDs (subsystem 27000).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum TaskAccessRoutine {
    CheckTaskAccess = 27000,
    FindCodeSignature = 27001,
    CheckTaskAccessWithFlavor = 27002,
}

impl TaskAccessRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            27000 => Self::CheckTaskAccess,
            27001 => Self::FindCodeSignature,
            27002 => Self::CheckTaskAccessWithFlavor,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `mach_eventlink.defs` MIG routine IDs (subsystem 716200).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum MachEventlinkRoutine {
    Create = 716_200,
    Destroy = 716_201,
    Associate = 716_202,
    Disassociate = 716_203,
}

impl MachEventlinkRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            716_200 => Self::Create,
            716_201 => Self::Destroy,
            716_202 => Self::Associate,
            716_203 => Self::Disassociate,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// Bootstrap, XPC pipe, and miscellaneous Mach IPC message IDs.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum MiscMachRoutine {
    DeferredReclamationBufferInit = 90,
    BootstrapLookUp = 207,
    BksDisplayGetMainScreenInfo = 0x005b_9175,
    XpcConnectionRequest = 0x1000_0000,
    XpcPipeReply = 0x2000_0000,
    XpcReply = 0x3000_0000,
    XpcMessage = 0x4000_0000,
    BootstrapRegisterPipe = 0x4000_00cd,
    BootstrapCheckInPipe = 0x4000_00ce,
    BootstrapLookupPipe = 0x4000_00cf,
    DomainLookupPipe = 0x4000_0323,
    DomainLookupEndpointPipe = 0x4000_0324,
    DomainCheckInPipe = 0x4000_0325,
    BootstrapUserSessions = 0x4000_0388,
    XpcPipeW00t = 0x7730_3074,
}

impl MiscMachRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            90 => Self::DeferredReclamationBufferInit,
            207 => Self::BootstrapLookUp,
            0x005b_9175 => Self::BksDisplayGetMainScreenInfo,
            0x1000_0000 => Self::XpcConnectionRequest,
            0x2000_0000 => Self::XpcPipeReply,
            0x3000_0000 => Self::XpcReply,
            0x4000_0000 => Self::XpcMessage,
            0x4000_00cd => Self::BootstrapRegisterPipe,
            0x4000_00ce => Self::BootstrapCheckInPipe,
            0x4000_00cf => Self::BootstrapLookupPipe,
            0x4000_0323 => Self::DomainLookupPipe,
            0x4000_0324 => Self::DomainLookupEndpointPipe,
            0x4000_0325 => Self::DomainCheckInPipe,
            0x4000_0388 => Self::BootstrapUserSessions,
            0x7730_3074 => Self::XpcPipeW00t,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// Bootstrap server status codes (`servers/bootstrap.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum BootstrapStatus {
    Success = 0,
    NotPrivileged = 1100,
    NameInUse = 1101,
    UnknownService = 1102,
    ServiceActive = 1103,
    BadCount = 1104,
    NoMemory = 1105,
    NoChildren = 1106,
}

impl BootstrapStatus {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            0 => Self::Success,
            1100 => Self::NotPrivileged,
            1101 => Self::NameInUse,
            1102 => Self::UnknownService,
            1103 => Self::ServiceActive,
            1104 => Self::BadCount,
            1105 => Self::NoMemory,
            1106 => Self::NoChildren,
            _ => return None,
        })
    }

    pub const fn code(self) -> u32 {
        self as u32
    }
}

/// Mach message complex descriptor types (`mach/message.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[repr(u32)]
pub enum MachMsgDescriptorType {
    Port = 0,
    Ool = 1,
    OolPorts = 2,
    OolVolatile = 3,
    GuardedPort = 4,
}

impl MachMsgDescriptorType {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            0 => Self::Port,
            1 => Self::Ool,
            2 => Self::OolPorts,
            3 => Self::OolVolatile,
            4 => Self::GuardedPort,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }

    pub const fn type_word(self) -> u32 {
        (self as u32) << 24
    }

    /// Size of the descriptor in LP64 user-space (`mach/message.h`).
    pub const fn lp64_size(self) -> usize {
        match self {
            Self::Port => 12,
            Self::Ool | Self::OolPorts | Self::OolVolatile | Self::GuardedPort => 16,
        }
    }
}

/// Resolve any known Mach MIG / XPC message ID to a human-readable Apple routine name.
pub const fn mig_routine_name(id: u32) -> Option<&'static str> {
    if let Some(r) = NotifyRoutine::from_raw(id) {
        return Some(match r {
            NotifyRoutine::PortDeleted => "mach_notify_port_deleted",
            NotifyRoutine::MsgAccepted => "mach_notify_msg_accepted",
            NotifyRoutine::PortDestroyed => "mach_notify_port_destroyed",
            NotifyRoutine::NoSenders => "mach_notify_no_senders",
            NotifyRoutine::SendOnce => "mach_notify_send_once",
            NotifyRoutine::DeadName => "mach_notify_dead_name",
        });
    }
    if let Some(r) = AuditTriggersRoutine::from_raw(id) {
        return Some(match r {
            AuditTriggersRoutine::AuditTriggers => "audit_triggers",
            AuditTriggersRoutine::AuditAnalytics => "audit_analytics",
        });
    }
    if let Some(r) = HostRoutine::from_raw(id) {
        return Some(match r {
            HostRoutine::Info => "host_info",
            HostRoutine::KernelVersion => "host_kernel_version",
            HostRoutine::PageSize => "_host_page_size",
            HostRoutine::MemoryObjectMemoryEntry => "mach_memory_object_memory_entry",
            HostRoutine::ProcessorInfo => "host_processor_info",
            HostRoutine::GetIoMain => "host_get_io_main",
            HostRoutine::GetClockService => "host_get_clock_service",
            HostRoutine::KmodGetInfo => "kmod_get_info",
            HostRoutine::VirtualPhysicalTableInfo => "host_virtual_physical_table_info",
            HostRoutine::ProcessorSetDefault => "processor_set_default",
            HostRoutine::ProcessorSetCreate => "processor_set_create",
            HostRoutine::MemoryObjectMemoryEntry64 => "mach_memory_object_memory_entry_64",
            HostRoutine::Statistics => "host_statistics",
            HostRoutine::RequestNotification => "host_request_notification",
            HostRoutine::LockgroupInfo => "host_lockgroup_info",
            HostRoutine::Statistics64 => "host_statistics64",
            HostRoutine::MachZoneInfo => "mach_zone_info",
            HostRoutine::CreateMachVoucher => "host_create_mach_voucher",
            HostRoutine::RegisterMachVoucherAttrManager => "host_register_mach_voucher_attr_manager",
            HostRoutine::RegisterWellKnownMachVoucherAttrManager => {
                "host_register_well_known_mach_voucher_attr_manager"
            }
            HostRoutine::SetAtmDiagnosticFlag => "host_set_atm_diagnostic_flag",
            HostRoutine::GetAtmDiagnosticFlag => "host_get_atm_diagnostic_flag",
            HostRoutine::MachMemoryInfo => "mach_memory_info",
            HostRoutine::SetMultiuserConfigFlags => "host_set_multiuser_config_flags",
            HostRoutine::GetMultiuserConfigFlags => "host_get_multiuser_config_flags",
            HostRoutine::CheckMultiuserMode => "host_check_multiuser_mode",
            HostRoutine::MachZoneInfoForZone => "mach_zone_info_for_zone",
            HostRoutine::MachMemoryInfoRedacted => "mach_memory_info_redacted",
            HostRoutine::GetBootInfo => "host_get_boot_info",
            HostRoutine::Reboot => "host_reboot",
            HostRoutine::PrivStatistics => "host_priv_statistics",
            HostRoutine::DefaultMemoryManager => "host_default_memory_manager",
            HostRoutine::VmWire => "vm_wire",
            HostRoutine::ThreadWire => "thread_wire",
            HostRoutine::VmAllocateCpm => "vm_allocate_cpm",
            HostRoutine::Processors => "host_processors",
            HostRoutine::GetClockControl => "host_get_clock_control",
            HostRoutine::KmodCreate => "kmod_create",
            HostRoutine::KmodDestroy => "kmod_destroy",
            HostRoutine::KmodControl => "kmod_control",
            HostRoutine::GetSpecialPort => "host_get_special_port",
            HostRoutine::SetSpecialPort => "host_set_special_port",
            HostRoutine::SetExceptionPorts => "host_set_exception_ports",
            HostRoutine::GetExceptionPorts => "host_get_exception_ports",
            HostRoutine::SwapExceptionPorts => "host_swap_exception_ports",
            HostRoutine::MachVmWire => "mach_vm_wire",
            HostRoutine::ProcessorSets => "host_processor_sets",
            HostRoutine::ProcessorSetPriv => "host_processor_set_priv",
            HostRoutine::SetUndServer => "host_set_UNDServer",
            HostRoutine::GetUndServer => "host_get_UNDServer",
            HostRoutine::KextRequest => "kext_request",
        });
    }
    if let Some(r) = ClockRoutine::from_raw(id) {
        return Some(match r {
            ClockRoutine::GetTime => "clock_get_time",
            ClockRoutine::GetAttributes => "clock_get_attributes",
            ClockRoutine::Alarm => "clock_alarm",
            ClockRoutine::SetTime => "clock_set_time",
            ClockRoutine::SetAttributes => "clock_set_attributes",
            ClockRoutine::AlarmReply => "clock_alarm_reply",
        });
    }
    if let Some(r) = ExceptionRoutine::from_raw(id) {
        return Some(match r {
            ExceptionRoutine::Raise => "exception_raise",
            ExceptionRoutine::RaiseState => "exception_raise_state",
            ExceptionRoutine::RaiseStateIdentity => "exception_raise_state_identity",
            ExceptionRoutine::MachRaise => "mach_exception_raise",
            ExceptionRoutine::MachRaiseState => "mach_exception_raise_state",
            ExceptionRoutine::MachRaiseStateIdentity => "mach_exception_raise_state_identity",
        });
    }
    if let Some(r) = IOKitRoutine::from_raw(id) {
        return Some(match r {
            IOKitRoutine::ObjectGetClass => "io_object_get_class",
            IOKitRoutine::ObjectConformsTo => "io_object_conforms_to",
            IOKitRoutine::IteratorNext => "io_iterator_next",
            IOKitRoutine::IteratorReset => "io_iterator_reset",
            IOKitRoutine::ServiceGetMatchingServices => "io_service_get_matching_services",
            IOKitRoutine::RegistryEntryGetProperty => "io_registry_entry_get_property",
            IOKitRoutine::RegistryCreateIterator => "io_registry_create_iterator",
            IOKitRoutine::RegistryIteratorEnterEntry => "io_registry_iterator_enter_entry",
            IOKitRoutine::RegistryIteratorExitEntry => "io_registry_iterator_exit_entry",
            IOKitRoutine::RegistryEntryFromPath => "io_registry_entry_from_path",
            IOKitRoutine::RegistryEntryGetName => "io_registry_entry_get_name",
            IOKitRoutine::RegistryEntryGetProperties => "io_registry_entry_get_properties",
            IOKitRoutine::RegistryEntryGetPropertyBytes => "io_registry_entry_get_property_bytes",
            IOKitRoutine::RegistryEntryGetChildIterator => "io_registry_entry_get_child_iterator",
            IOKitRoutine::RegistryEntryGetParentIterator => "io_registry_entry_get_parent_iterator",
            IOKitRoutine::ConnectMapSharedMemory => "io_connect_map_shared_memory",
            IOKitRoutine::ServiceClose => "io_service_close",
            IOKitRoutine::ConnectGetService => "io_connect_get_service",
            IOKitRoutine::ConnectAddClient => "io_connect_add_client",
            IOKitRoutine::ConnectSetProperties => "io_connect_set_properties",
            IOKitRoutine::RegistryEntryGetPath => "io_registry_entry_get_path",
            IOKitRoutine::RegistryGetRootEntry => "io_registry_get_root_entry",
            IOKitRoutine::RegistryEntrySetProperties => "io_registry_entry_set_properties",
            IOKitRoutine::RegistryEntryInPlane => "io_registry_entry_in_plane",
            IOKitRoutine::ObjectGetRetainCount => "io_object_get_retain_count",
            IOKitRoutine::ServiceGetBusyState => "io_service_get_busy_state",
            IOKitRoutine::ServiceWaitQuiet => "io_service_wait_quiet",
            IOKitRoutine::RegistryEntryCreateIterator => "io_registry_entry_create_iterator",
            IOKitRoutine::IteratorIsValid => "io_iterator_is_valid",
            IOKitRoutine::CatalogSendData => "io_catalog_send_data",
            IOKitRoutine::CatalogTerminate => "io_catalog_terminate",
            IOKitRoutine::CatalogGetData => "io_catalog_get_data",
            IOKitRoutine::CatalogGetGenCount => "io_catalog_get_gen_count",
            IOKitRoutine::CatalogModuleLoaded => "io_catalog_module_loaded",
            IOKitRoutine::CatalogReset => "io_catalog_reset",
            IOKitRoutine::ServiceRequestProbe => "io_service_request_probe",
            IOKitRoutine::RegistryEntryGetNameInPlane => "io_registry_entry_get_name_in_plane",
            IOKitRoutine::ServiceMatchPropertyTable => "io_service_match_property_table",
            IOKitRoutine::ConnectGetNotificationSemaphore => {
                "io_connect_get_notification_semaphore"
            }
            IOKitRoutine::RegistryEntryGetLocationInPlane => {
                "io_registry_entry_get_location_in_plane"
            }
            IOKitRoutine::RegistryEntryGetPropertyRecursively => {
                "io_registry_entry_get_property_recursively"
            }
            IOKitRoutine::ServiceGetState => "io_service_get_state",
            IOKitRoutine::ServiceGetMatchingServicesOol => "io_service_get_matching_services_ool",
            IOKitRoutine::ServiceMatchPropertyTableOol => "io_service_match_property_table_ool",
            IOKitRoutine::ObjectGetSuperclass => "io_object_get_superclass",
            IOKitRoutine::ObjectGetBundleIdentifier => "io_object_get_bundle_identifier",
            IOKitRoutine::ServiceOpenExtended => "io_service_open_extended",
            IOKitRoutine::ConnectMapMemoryIntoTask => "io_connect_map_memory_into_task",
            IOKitRoutine::ConnectUnmapMemoryFromTask => "io_connect_unmap_memory_from_task",
            IOKitRoutine::ConnectMethod => "io_connect_method",
            IOKitRoutine::ConnectAsyncMethod => "io_connect_async_method",
            IOKitRoutine::ConnectSetNotificationPort => "io_connect_set_notification_port",
            IOKitRoutine::ServiceAddNotification => "io_service_add_notification",
            IOKitRoutine::ServiceAddInterestNotification => "io_service_add_interest_notification",
            IOKitRoutine::ServiceAddNotificationOol => "io_service_add_notification_ool",
            IOKitRoutine::RegistryEntryGetRegistryEntryId => {
                "io_registry_entry_get_registry_entry_id"
            }
            IOKitRoutine::ConnectMethodVarOutput => "io_connect_method_var_output",
            IOKitRoutine::ServiceGetMatchingService => "io_service_get_matching_service",
            IOKitRoutine::ServiceGetMatchingServiceOol => "io_service_get_matching_service_ool",
            IOKitRoutine::ServiceGetAuthorizationId => "io_service_get_authorization_id",
            IOKitRoutine::ServiceSetAuthorizationId => "io_service_set_authorization_id",
            IOKitRoutine::ServerVersion => "io_server_version",
            IOKitRoutine::RegistryEntryGetPropertiesBin => "io_registry_entry_get_properties_bin",
            IOKitRoutine::RegistryEntryGetPropertyBin => "io_registry_entry_get_property_bin",
            IOKitRoutine::ServiceGetMatchingServiceBin => "io_service_get_matching_service_bin",
            IOKitRoutine::ServiceGetMatchingServicesBin => "io_service_get_matching_services_bin",
            IOKitRoutine::ServiceMatchPropertyTableBin => "io_service_match_property_table_bin",
            IOKitRoutine::ServiceAddNotificationBin => "io_service_add_notification_bin",
            IOKitRoutine::RegistryEntryGetPathOol => "io_registry_entry_get_path_ool",
            IOKitRoutine::RegistryEntryFromPathOol => "io_registry_entry_from_path_ool",
            IOKitRoutine::DeviceTreeEntryExistsWithName => {
                "io_device_tree_entry_exists_with_name"
            }
            IOKitRoutine::RegistryEntryGetPropertiesBinBuf => {
                "io_registry_entry_get_properties_bin_buf"
            }
            IOKitRoutine::RegistryEntryGetPropertyBinBuf => {
                "io_registry_entry_get_property_bin_buf"
            }
            IOKitRoutine::ServiceWaitQuietWithOptions => "io_service_wait_quiet_with_options",
            IOKitRoutine::ServiceGetWaitInfo => "io_service_get_wait_info",
        });
    }
    if let Some(r) = MachPortRoutine::from_raw(id) {
        return Some(match r {
            MachPortRoutine::Names => "mach_port_names",
            MachPortRoutine::Type => "mach_port_type",
            MachPortRoutine::Rename => "mach_port_rename",
            MachPortRoutine::AllocateName => "mach_port_allocate_name",
            MachPortRoutine::Allocate => "mach_port_allocate",
            MachPortRoutine::Destroy => "mach_port_destroy",
            MachPortRoutine::Deallocate => "mach_port_deallocate",
            MachPortRoutine::GetRefs => "mach_port_get_refs",
            MachPortRoutine::ModRefs => "mach_port_mod_refs",
            MachPortRoutine::Peek => "mach_port_peek",
            MachPortRoutine::SetMscount => "mach_port_set_mscount",
            MachPortRoutine::GetSetStatus => "mach_port_get_set_status",
            MachPortRoutine::MoveMember => "mach_port_move_member",
            MachPortRoutine::RequestNotification => "mach_port_request_notification",
            MachPortRoutine::InsertRight => "mach_port_insert_right",
            MachPortRoutine::ExtractRight => "mach_port_extract_right",
            MachPortRoutine::SetSeqno => "mach_port_set_seqno",
            MachPortRoutine::GetAttributes => "mach_port_get_attributes",
            MachPortRoutine::SetAttributes => "mach_port_set_attributes",
            MachPortRoutine::AllocateQos => "mach_port_allocate_qos",
            MachPortRoutine::AllocateFull => "mach_port_allocate_full",
            MachPortRoutine::TaskSetPortSpace => "task_set_port_space",
            MachPortRoutine::GetSrights => "mach_port_get_srights",
            MachPortRoutine::SpaceInfo => "mach_port_space_info",
            MachPortRoutine::DnrequestInfo => "mach_port_dnrequest_info",
            MachPortRoutine::KernelObject => "mach_port_kernel_object",
            MachPortRoutine::InsertMember => "mach_port_insert_member",
            MachPortRoutine::ExtractMember => "mach_port_extract_member",
            MachPortRoutine::GetContext => "mach_port_get_context",
            MachPortRoutine::SetContext => "mach_port_set_context",
            MachPortRoutine::Kobject => "mach_port_kobject",
            MachPortRoutine::Construct => "mach_port_construct",
            MachPortRoutine::Destruct => "mach_port_destruct",
            MachPortRoutine::Guard => "mach_port_guard",
            MachPortRoutine::Unguard => "mach_port_unguard",
            MachPortRoutine::SpaceBasicInfo => "mach_port_space_basic_info",
            MachPortRoutine::SpecialReplyPortResetLink => "mach_port_special_reply_port_reset_link",
            MachPortRoutine::GuardWithFlags => "mach_port_guard_with_flags",
            MachPortRoutine::SwapGuard => "mach_port_swap_guard",
            MachPortRoutine::KobjectDescription => "mach_port_kobject_description",
            MachPortRoutine::IsConnectionForService => "mach_port_is_connection_for_service",
            MachPortRoutine::GetServicePortInfo => "mach_port_get_service_port_info",
            MachPortRoutine::AssertAttributes => "mach_port_assert_attributes",
        });
    }
    if let Some(r) = TaskRoutine::from_raw(id) {
        return Some(match r {
            TaskRoutine::Create => "task_create",
            TaskRoutine::Terminate => "task_terminate",
            TaskRoutine::Threads => "task_threads",
            TaskRoutine::PortsRegister => "mach_ports_register",
            TaskRoutine::PortsLookup => "mach_ports_lookup",
            TaskRoutine::Info => "task_info",
            TaskRoutine::SetInfo => "task_set_info",
            TaskRoutine::Suspend => "task_suspend",
            TaskRoutine::Resume => "task_resume",
            TaskRoutine::GetSpecialPort => "task_get_special_port",
            TaskRoutine::SetSpecialPort => "task_set_special_port",
            TaskRoutine::ThreadCreate => "thread_create",
            TaskRoutine::ThreadCreateRunning => "thread_create_running",
            TaskRoutine::SetExceptionPorts => "task_set_exception_ports",
            TaskRoutine::GetExceptionPorts => "task_get_exception_ports",
            TaskRoutine::SwapExceptionPorts => "task_swap_exception_ports",
            TaskRoutine::LockSetCreate => "lock_set_create",
            TaskRoutine::LockSetDestroy => "lock_set_destroy",
            TaskRoutine::SemaphoreCreate => "semaphore_create",
            TaskRoutine::SemaphoreDestroy => "semaphore_destroy",
            TaskRoutine::PolicySet => "task_policy_set",
            TaskRoutine::PolicyGet => "task_policy_get",
            TaskRoutine::Sample => "task_sample",
            TaskRoutine::Policy => "task_policy",
            TaskRoutine::SetEmulation => "task_set_emulation",
            TaskRoutine::GetEmulationVector => "task_get_emulation_vector",
            TaskRoutine::SetEmulationVector => "task_set_emulation_vector",
            TaskRoutine::SetRasPc => "task_set_ras_pc",
            TaskRoutine::ZoneInfo => "task_zone_info",
            TaskRoutine::Assign => "task_assign",
            TaskRoutine::AssignDefault => "task_assign_default",
            TaskRoutine::GetAssignment => "task_get_assignment",
            TaskRoutine::SetPolicy => "task_set_policy",
            TaskRoutine::GetState => "task_get_state",
            TaskRoutine::SetState => "task_set_state",
            TaskRoutine::SetPhysFootprintLimit => "task_set_phys_footprint_limit",
            TaskRoutine::Suspend2 => "task_suspend2",
            TaskRoutine::Resume2 => "task_resume2",
            TaskRoutine::PurgableInfo => "task_purgable_info",
            TaskRoutine::GetMachVoucher => "task_get_mach_voucher",
            TaskRoutine::SetMachVoucher => "task_set_mach_voucher",
            TaskRoutine::SwapMachVoucher => "task_swap_mach_voucher",
            TaskRoutine::GenerateCorpse => "task_generate_corpse",
            TaskRoutine::MapCorpseInfo => "task_map_corpse_info",
            TaskRoutine::RegisterDyldImageInfos => "task_register_dyld_image_infos",
            TaskRoutine::UnregisterDyldImageInfos => "task_unregister_dyld_image_infos",
            TaskRoutine::GetDyldImageInfos => "task_get_dyld_image_infos",
            TaskRoutine::RegisterDyldSharedCacheImageInfo => {
                "task_register_dyld_shared_cache_image_info"
            }
            TaskRoutine::RegisterDyldSetDyldState => "task_register_dyld_set_dyld_state",
            TaskRoutine::RegisterDyldGetProcessState => "task_register_dyld_get_process_state",
            TaskRoutine::MapCorpseInfo64 => "task_map_corpse_info_64",
            TaskRoutine::Inspect => "task_inspect",
            TaskRoutine::GetExcGuardBehavior => "task_get_exc_guard_behavior",
            TaskRoutine::SetExcGuardBehavior => "task_set_exc_guard_behavior",
            TaskRoutine::IsSelf => "mach_task_is_self",
            TaskRoutine::DyldProcessInfoNotifyRegister => "task_dyld_process_info_notify_register",
            TaskRoutine::CreateIdentityToken => "task_create_identity_token",
            TaskRoutine::IdentityTokenGetTaskPort => "task_identity_token_get_task_port",
            TaskRoutine::DyldProcessInfoNotifyDeregister => {
                "task_dyld_process_info_notify_deregister"
            }
            TaskRoutine::GetExceptionPortsInfo => "task_get_exception_ports_info",
            TaskRoutine::TestSyncUpcall => "task_test_sync_upcall",
            TaskRoutine::SetCorpseForkingBehavior => "task_set_corpse_forking_behavior",
            TaskRoutine::TestAsyncUpcallPropagation => "task_test_async_upcall_propagation",
            TaskRoutine::MapKcdataObject64 => "task_map_kcdata_object_64",
            TaskRoutine::RegisterHardenedExceptionHandler => {
                "task_register_hardened_exception_handler"
            }
            TaskRoutine::RestartableRangesRegister => "task_restartable_ranges_register",
            TaskRoutine::RestartableRangesSynchronize => "task_restartable_ranges_synchronize",
        });
    }
    if let Some(r) = ThreadActRoutine::from_raw(id) {
        return Some(match r {
            ThreadActRoutine::Terminate => "thread_terminate",
            ThreadActRoutine::ActGetState => "act_get_state",
            ThreadActRoutine::ActSetState => "act_set_state",
            ThreadActRoutine::GetState => "thread_get_state",
            ThreadActRoutine::SetState => "thread_set_state",
            ThreadActRoutine::Suspend => "thread_suspend",
            ThreadActRoutine::Resume => "thread_resume",
            ThreadActRoutine::Abort => "thread_abort",
            ThreadActRoutine::AbortSafely => "thread_abort_safely",
            ThreadActRoutine::DepressAbort => "thread_depress_abort",
            ThreadActRoutine::GetSpecialPort => "thread_get_special_port",
            ThreadActRoutine::SetSpecialPort => "thread_set_special_port",
            ThreadActRoutine::Info => "thread_info",
            ThreadActRoutine::SetExceptionPorts => "thread_set_exception_ports",
            ThreadActRoutine::GetExceptionPorts => "thread_get_exception_ports",
            ThreadActRoutine::SwapExceptionPorts => "thread_swap_exception_ports",
            ThreadActRoutine::Policy => "thread_policy",
            ThreadActRoutine::PolicySet => "thread_policy_set",
            ThreadActRoutine::PolicyGet => "thread_policy_get",
            ThreadActRoutine::Sample => "thread_sample",
            ThreadActRoutine::EtapTraceThread => "etap_trace_thread",
            ThreadActRoutine::Assign => "thread_assign",
            ThreadActRoutine::AssignDefault => "thread_assign_default",
            ThreadActRoutine::GetAssignment => "thread_get_assignment",
            ThreadActRoutine::SetPolicy => "thread_set_policy",
            ThreadActRoutine::GetMachVoucher => "thread_get_mach_voucher",
            ThreadActRoutine::SetMachVoucher => "thread_set_mach_voucher",
            ThreadActRoutine::SwapMachVoucher => "thread_swap_mach_voucher",
            ThreadActRoutine::ConvertThreadState => "thread_convert_thread_state",
            ThreadActRoutine::GetExceptionPortsInfo => "thread_get_exception_ports_info",
            ThreadActRoutine::AdoptExceptionHandler => "thread_adopt_exception_handler",
            ThreadActRoutine::Suspend2 => "thread_suspend2",
            ThreadActRoutine::Resume2 => "thread_resume2",
        });
    }
    if let Some(r) = VmMapRoutine::from_raw(id) {
        return Some(match r {
            VmMapRoutine::Region => "vm_region",
            VmMapRoutine::Allocate => "vm_allocate",
            VmMapRoutine::Deallocate => "vm_deallocate",
            VmMapRoutine::Protect => "vm_protect",
            VmMapRoutine::Inherit => "vm_inherit",
            VmMapRoutine::Read => "vm_read",
            VmMapRoutine::ReadList => "vm_read_list",
            VmMapRoutine::Write => "vm_write",
            VmMapRoutine::Copy => "vm_copy",
            VmMapRoutine::ReadOverwrite => "vm_read_overwrite",
            VmMapRoutine::Msync => "vm_msync",
            VmMapRoutine::BehaviorSet => "vm_behavior_set",
            VmMapRoutine::Map => "vm_map",
            VmMapRoutine::MachineAttribute => "vm_machine_attribute",
            VmMapRoutine::Remap => "vm_remap",
            VmMapRoutine::TaskWire => "task_wire",
            VmMapRoutine::MakeMemoryEntry => "mach_make_memory_entry",
            VmMapRoutine::PageQuery => "vm_map_page_query",
            VmMapRoutine::MachVmRegionInfo => "mach_vm_region_info",
            VmMapRoutine::MappedPagesInfo => "vm_mapped_pages_info",
            VmMapRoutine::RegionRecurse => "vm_region_recurse",
            VmMapRoutine::RegionRecurse64 => "vm_region_recurse_64",
            VmMapRoutine::MachVmRegionInfo64 => "mach_vm_region_info_64",
            VmMapRoutine::Region64 => "vm_region_64",
            VmMapRoutine::MakeMemoryEntry64 => "mach_make_memory_entry_64",
            VmMapRoutine::Map64 => "vm_map_64",
            VmMapRoutine::PurgableControl => "vm_purgable_control",
            VmMapRoutine::ExecLockdown => "vm_map_exec_lockdown",
            VmMapRoutine::RemapNew => "vm_remap_new",
            VmMapRoutine::Reallocate => "vm_reallocate",
        });
    }
    if let Some(r) = MachVmRoutine::from_raw(id) {
        return Some(match r {
            MachVmRoutine::Allocate => "mach_vm_allocate",
            MachVmRoutine::Deallocate => "mach_vm_deallocate",
            MachVmRoutine::Protect => "mach_vm_protect",
            MachVmRoutine::Inherit => "mach_vm_inherit",
            MachVmRoutine::Read => "mach_vm_read",
            MachVmRoutine::ReadList => "mach_vm_read_list",
            MachVmRoutine::Write => "mach_vm_write",
            MachVmRoutine::Copy => "mach_vm_copy",
            MachVmRoutine::ReadOverwrite => "mach_vm_read_overwrite",
            MachVmRoutine::Msync => "mach_vm_msync",
            MachVmRoutine::BehaviorSet => "mach_vm_behavior_set",
            MachVmRoutine::Map => "mach_vm_map",
            MachVmRoutine::MachineAttribute => "mach_vm_machine_attribute",
            MachVmRoutine::Remap => "mach_vm_remap",
            MachVmRoutine::PageQuery => "mach_vm_page_query",
            MachVmRoutine::RegionRecurse => "mach_vm_region_recurse",
            MachVmRoutine::Region => "mach_vm_region",
            MachVmRoutine::MakeMemoryEntry => "mach_make_memory_entry",
            MachVmRoutine::PurgableControl => "mach_vm_purgable_control",
            MachVmRoutine::PageInfo => "mach_vm_page_info",
            MachVmRoutine::PageRangeQuery => "mach_vm_page_range_query",
            MachVmRoutine::RemapNew => "mach_vm_remap_new",
            MachVmRoutine::DeferredReclamationBufferAllocate => {
                "mach_vm_deferred_reclamation_buffer_allocate"
            }
            MachVmRoutine::DeferredReclamationBufferFlush => {
                "mach_vm_deferred_reclamation_buffer_flush"
            }
            MachVmRoutine::RangeCreate => "mach_vm_range_create",
            MachVmRoutine::DeferredReclamationBufferResize => {
                "mach_vm_deferred_reclamation_buffer_resize"
            }
            MachVmRoutine::UpdatePointersWithRemoteTags => {
                "mach_vm_update_pointers_with_remote_tags"
            }
            MachVmRoutine::DeferredReclamationBufferQuery => {
                "mach_vm_deferred_reclamation_buffer_query"
            }
            MachVmRoutine::Reallocate => "mach_vm_reallocate",
        });
    }
    if let Some(r) = MemoryEntryRoutine::from_raw(id) {
        return Some(match r {
            MemoryEntryRoutine::PurgableControl => "mach_memory_entry_purgable_control",
            MemoryEntryRoutine::AccessTracking => "mach_memory_entry_access_tracking",
            MemoryEntryRoutine::Ownership => "mach_memory_entry_ownership",
            MemoryEntryRoutine::GetPageCounts => "mach_memory_entry_get_page_counts",
            MemoryEntryRoutine::RegionInfo => "mach_memory_entry_region_info",
        });
    }
    if let Some(r) = MachVoucherRoutine::from_raw(id) {
        return Some(match r {
            MachVoucherRoutine::ExtractAttrContent => "mach_voucher_extract_attr_content",
            MachVoucherRoutine::ExtractAttrRecipe => "mach_voucher_extract_attr_recipe",
            MachVoucherRoutine::ExtractAllAttrRecipes => "mach_voucher_extract_all_attr_recipes",
            MachVoucherRoutine::AttrCommand => "mach_voucher_attr_command",
            MachVoucherRoutine::DebugInfo => "mach_voucher_debug_info",
        });
    }
    if let Some(r) = MachEventlinkRoutine::from_raw(id) {
        return Some(match r {
            MachEventlinkRoutine::Create => "mach_eventlink_create",
            MachEventlinkRoutine::Destroy => "mach_eventlink_destroy",
            MachEventlinkRoutine::Associate => "mach_eventlink_associate",
            MachEventlinkRoutine::Disassociate => "mach_eventlink_disassociate",
        });
    }
    if let Some(r) = ProcessorRoutine::from_raw(id) {
        return Some(match r {
            ProcessorRoutine::Start => "processor_start",
            ProcessorRoutine::Exit => "processor_exit",
            ProcessorRoutine::Info => "processor_info",
            ProcessorRoutine::Control => "processor_control",
            ProcessorRoutine::Assign => "processor_assign",
            ProcessorRoutine::GetAssignment => "processor_get_assignment",
        });
    }
    if let Some(r) = ProcessorSetRoutine::from_raw(id) {
        return Some(match r {
            ProcessorSetRoutine::Statistics => "processor_set_statistics",
            ProcessorSetRoutine::Destroy => "processor_set_destroy",
            ProcessorSetRoutine::MaxPriority => "processor_set_max_priority",
            ProcessorSetRoutine::PolicyEnable => "processor_set_policy_enable",
            ProcessorSetRoutine::PolicyDisable => "processor_set_policy_disable",
            ProcessorSetRoutine::Tasks => "processor_set_tasks",
            ProcessorSetRoutine::Threads => "processor_set_threads",
            ProcessorSetRoutine::PolicyControl => "processor_set_policy_control",
            ProcessorSetRoutine::StackUsage => "processor_set_stack_usage",
            ProcessorSetRoutine::Info => "processor_set_info",
            ProcessorSetRoutine::TasksWithFlavor => "processor_set_tasks_with_flavor",
        });
    }
    if let Some(r) = MiscMachRoutine::from_raw(id) {
        return Some(match r {
            MiscMachRoutine::DeferredReclamationBufferInit => {
                "mach_vm_deferred_reclamation_buffer_init"
            }
            MiscMachRoutine::BootstrapLookUp => "bootstrap_look_up",
            MiscMachRoutine::BksDisplayGetMainScreenInfo => "BKSDisplayGetMainScreenInfo",
            MiscMachRoutine::XpcConnectionRequest => "xpc_connection_request",
            MiscMachRoutine::XpcPipeReply => "xpc_pipe_reply",
            MiscMachRoutine::XpcReply => "xpc_reply",
            MiscMachRoutine::XpcMessage => "xpc_message",
            MiscMachRoutine::BootstrapRegisterPipe => "bootstrap_register_pipe",
            MiscMachRoutine::BootstrapCheckInPipe => "bootstrap_check_in_pipe",
            MiscMachRoutine::BootstrapLookupPipe => "bootstrap_look_up_pipe",
            MiscMachRoutine::DomainLookupPipe => "launchd_domain_lookup",
            MiscMachRoutine::DomainLookupEndpointPipe => "launchd_domain_lookup_endpoint",
            MiscMachRoutine::DomainCheckInPipe => "launchd_domain_check_in",
            MiscMachRoutine::BootstrapUserSessions => "bootstrap_user_sessions",
            MiscMachRoutine::XpcPipeW00t => "xpc_pipe_w00t",
        });
    }
    None
}
