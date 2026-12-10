//! Strongly-typed MIG subsystem IDs, routine IDs, flavors, and Mach IPC constants.

/// MIG subsystem base IDs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum MigSubsystemId {
    Host = 200,
    Clock = 1000,
    IOKit = 2800,
    MachPort = 3200,
    Task = 3400,
    ThreadAct = 3600,
    MachVm = 4800,
}

impl MigSubsystemId {
    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `thread_act.defs` MIG routine IDs (subsystem 3600).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum ThreadActRoutine {
    Terminate = 3600,
    GetState = 3603,
    Suspend = 3605,
    Resume = 3606,
    Info = 3612,
    Policy = 3616,
    PolicySet = 3617,
    PolicyGet = 3618,
}

impl ThreadActRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            3600 => Self::Terminate,
            3603 => Self::GetState,
            3605 => Self::Suspend,
            3606 => Self::Resume,
            3612 => Self::Info,
            3616 => Self::Policy,
            3617 => Self::PolicySet,
            3618 => Self::PolicyGet,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `thread_info` flavors (`mach/thread_info.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum ThreadInfoFlavor {
    Basic = 3,
}

impl ThreadInfoFlavor {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            3 => Self::Basic,
            _ => return None,
        })
    }
}

/// Mach scheduling policies (`mach/policy.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum SchedulingPolicy {
    Timeshare = 1,
}

impl SchedulingPolicy {
    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// Mach thread run states (`mach/thread_info.h`, `TH_STATE_*`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum ThreadRunState {
    Running = 1,
}

impl ThreadRunState {
    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `mach_host.defs` / `host_priv.defs` MIG routine IDs (subsystem 200 / 400).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum HostRoutine {
    Info = 200,
    GetIoMain = 205,
    GetClockService = 206,
    CreateMachVoucher = 217,
    GetSpecialPort = 412,
}

impl HostRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            200 => Self::Info,
            205 => Self::GetIoMain,
            206 => Self::GetClockService,
            217 => Self::CreateMachVoucher,
            412 => Self::GetSpecialPort,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `host_info` flavors (`mach/host_info.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum HostInfoFlavor {
    Basic = 1,
    Sched = 3,
    Priority = 5,
    CanHasDebugger = 11,
    PreferredUserArch = 12,
}

impl HostInfoFlavor {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            1 => Self::Basic,
            3 => Self::Sched,
            5 => Self::Priority,
            11 => Self::CanHasDebugger,
            12 => Self::PreferredUserArch,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `clock.defs` MIG routine IDs (subsystem 1000).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum ClockRoutine {
    GetTime = 1000,
}

impl ClockRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            1000 => Self::GetTime,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `device.defs` / IOKit MIG routine IDs (subsystem 2800).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum IOKitRoutine {
    RegistryEntryFromPath = 2809,
    RegistryEntryGetName = 2810,
    ServerVersion = 2877,
    ServiceGetMatchingServiceBin = 2880,
    RegistryEntryGetPropertyBinBuf = 2889,
}

impl IOKitRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            2809 => Self::RegistryEntryFromPath,
            2810 => Self::RegistryEntryGetName,
            2877 => Self::ServerVersion,
            2880 => Self::ServiceGetMatchingServiceBin,
            2889 => Self::RegistryEntryGetPropertyBinBuf,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// IOKit return codes (`IOKit/IOReturn.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum IOReturn {
    NotFound = 0xe000_02f0,
}

impl IOReturn {
    pub const fn code(self) -> u32 {
        self as u32
    }
}

/// `mach_port.defs` MIG routine IDs (subsystem 3200).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum MachPortRoutine {
    Type = 3201,
    AllocateName = 3205,
    Allocate = 3206,
    SetMscount = 3214,
    ExtractRight = 3215,
    SetAttributes = 3218,
    GetContext = 3228,
    SetContext = 3229,
    Construct = 3231,
    Destruct = 3232,
}

impl MachPortRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            3201 => Self::Type,
            3205 => Self::AllocateName,
            3206 => Self::Allocate,
            3214 => Self::SetMscount,
            3215 => Self::ExtractRight,
            3218 => Self::SetAttributes,
            3228 => Self::GetContext,
            3229 => Self::SetContext,
            3231 => Self::Construct,
            3232 => Self::Destruct,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `mach_port_set_attributes` flavors (`mach/port.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum MachPortFlavor {
    Limits = 1,
}

impl MachPortFlavor {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            1 => Self::Limits,
            _ => return None,
        })
    }
}

/// `task.defs` and `task_restartable.defs` MIG routine IDs (subsystems 3400 / 8000).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum TaskRoutine {
    Threads = 3402,
    Info = 3405,
    GetSpecialPort = 3409,
    SetSpecialPort = 3410,
    ThreadCreate = 3411,
    ThreadCreateRunning = 3412,
    SemaphoreCreate = 3418,
    SemaphoreDestroy = 3419,
    CreateIdentityToken = 3457,
    IdentityTokenGetTaskPort = 3458,
    RestartableRangesRegister = 8000,
    RestartableRangesSynchronize = 8001,
}

impl TaskRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            3402 => Self::Threads,
            3405 => Self::Info,
            3409 => Self::GetSpecialPort,
            3410 => Self::SetSpecialPort,
            3411 => Self::ThreadCreate,
            3412 => Self::ThreadCreateRunning,
            3418 => Self::SemaphoreCreate,
            3419 => Self::SemaphoreDestroy,
            3457 => Self::CreateIdentityToken,
            3458 => Self::IdentityTokenGetTaskPort,
            8000 => Self::RestartableRangesRegister,
            8001 => Self::RestartableRangesSynchronize,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `task_identity_token_get_task_port` flavors (`mach/task.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum TaskFlavor {
    Control = 0,
}

impl TaskFlavor {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            0 => Self::Control,
            _ => return None,
        })
    }
}

/// `task_info` flavors (`mach/task_info.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum TaskInfoFlavor {
    TaskBasic64 = 5,
    AuditToken = 15,
    MachTaskBasic = 20,
    TaskVmInfo = 22,
}

impl TaskInfoFlavor {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            5 => Self::TaskBasic64,
            15 => Self::AuditToken,
            20 => Self::MachTaskBasic,
            22 => Self::TaskVmInfo,
            _ => return None,
        })
    }
}

/// `task_get_special_port` / `task_set_special_port` selectors (`mach/task_special_ports.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum TaskSpecialPort {
    Bootstrap = 4,
    RenderServer = 9,
    DebugControl = 10,
}

impl TaskSpecialPort {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            4 => Self::Bootstrap,
            9 => Self::RenderServer,
            10 => Self::DebugControl,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// Thread state flavors (`mach/arm/thread_status.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum ThreadStateFlavor {
    ArmUnifiedThreadState = 1,
    ArmThreadState64 = 6,
}

impl ThreadStateFlavor {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            1 => Self::ArmUnifiedThreadState,
            6 => Self::ArmThreadState64,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// `mach_vm.defs` MIG routine IDs (subsystem 4800).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum MachVmRoutine {
    ReadOverwrite = 4807,
    Map = 4811,
    Remap = 4813,
    Reallocate = 4829,
}

impl MachVmRoutine {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            4807 => Self::ReadOverwrite,
            4811 => Self::Map,
            4813 => Self::Remap,
            4829 => Self::Reallocate,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// Bootstrap and miscellaneous Mach IPC routine IDs handled directly in `ipc.rs`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum MiscMachRoutine {
    DeferredReclamationBufferInit = 90,
    BootstrapLookUp = 207,
}

impl MiscMachRoutine {
    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// Bootstrap server status codes (`servers/bootstrap.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum BootstrapStatus {
    UnknownService = 1100,
}

impl BootstrapStatus {
    pub const fn code(self) -> u32 {
        self as u32
    }
}

/// Mach message complex descriptor types (`mach/message.h`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum MachMsgDescriptorType {
    Port = 0,
    Ool = 1,
}

impl MachMsgDescriptorType {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            0 => Self::Port,
            1 => Self::Ool,
            _ => return None,
        })
    }

    pub const fn raw(self) -> u32 {
        self as u32
    }

    pub const fn type_word(self) -> u32 {
        (self as u32) << 24
    }
}
