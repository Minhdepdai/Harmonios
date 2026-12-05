//! Darwin `sysctl` (202) and `sysctlbyname` (274) implementation.
use super::{Process, TrapFrame};

// Private sysctls use kernel-assigned OIDs. This namespace owns its number;
// callers discover it through NAME2OID rather than relying on an Apple number.
const CTL_SYSCTL: u32 = 0;
const CTL_SYSCTL_NAME2OID: u32 = 3;
const CTL_KERN: u32 = 1;
const CTL_HW: u32 = 6;

const KERN_OSTYPE: u32 = 1;
const KERN_OSRELEASE: u32 = 2;
const KERN_MAXPROC: u32 = 6;
const KERN_MAXFILES: u32 = 7;
const KERN_ARGMAX: u32 = 8;
const KERN_MAXFILESPERPROC: u32 = 29;
const KERN_MAXPROCPERUID: u32 = 30;
const KERN_OSVERSION: u32 = 65;

const HW_MACHINE: u32 = 1;
const HW_MODEL: u32 = 2;
const HW_NCPU: u32 = 3;
const HW_BYTEORDER: u32 = 4;
const HW_PHYSMEM: u32 = 5;
const HW_USERMEM: u32 = 6;
const HW_PAGESIZE: u32 = 7;
const HW_MACHINE_ARCH: u32 = 12;
const HW_CACHELINE: u32 = 16;
const HW_L1ICACHESIZE: u32 = 17;
const HW_L1DCACHESIZE: u32 = 18;
const HW_L2CACHESIZE: u32 = 20;
const HW_TB_FREQ: u32 = 23;
const HW_MEMSIZE: u32 = 24;
const HW_AVAILCPU: u32 = 25;
const HW_TARGET: u32 = 26;
const HW_PRODUCT: u32 = 27;

// Private synthetic MIBs returned by NAME2OID for named queries without a fixed
// two-integer standard XNU MIB.
const PRIV_DOMAIN: u32 = 0x484d_0001;
const BOOTARGS: [u8; 8] = [1, 0, 0, 0, 1, 0, 77, 72];
const PRIV_OSPRODUCTVERSION: [u32; 2] = [PRIV_DOMAIN, 1];
const PRIV_SECURE_KERNEL: [u32; 2] = [PRIV_DOMAIN, 2];
const PRIV_CPUTYPE: [u32; 2] = [PRIV_DOMAIN, 3];
const PRIV_CPUSUBTYPE: [u32; 2] = [PRIV_DOMAIN, 4];
const PRIV_OPT_ONE: [u32; 2] = [PRIV_DOMAIN, 5];
const PRIV_OPT_ZERO: [u32; 2] = [PRIV_DOMAIN, 6];
const PRIV_NPERFLEVELS: [u32; 2] = [PRIV_DOMAIN, 7];

const GUEST_PAGE_SIZE: i32 = 16384; // iOS ARM64 16 KiB software page size
const GUEST_MEMSIZE: u64 = 6 * 1024 * 1024 * 1024; // 6 GiB
const GUEST_PHYSMEM32: u32 = 0x8000_0000; // 2 GiB (standard 32-bit XNU cap)
const GUEST_TBFREQ: u64 = 24_000_000; // 24 MHz Apple ARM64 timebase

fn host_ncpu() -> i32 {
    std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 32) as i32)
        .unwrap_or(8)
}

fn emit(process: &Process, frame: &TrapFrame, data: &[u8]) -> Option<u32> {
    let read = process.copy_in?;
    let write = process.copy_out?;
    let mut capacity = [0u8; 8];
    if frame.arguments[3] != 0
        && unsafe {
            read(
                process.host_context,
                frame.arguments[3],
                capacity.as_mut_ptr(),
                8,
            )
        } != 0
    {
        return Some(14);
    }
    let capacity = u64::from_le_bytes(capacity).min(usize::MAX as u64) as usize;
    let copied = if frame.arguments[2] == 0 {
        data.len()
    } else {
        capacity.min(data.len())
    };
    if frame.arguments[2] != 0
        && copied != 0
        && unsafe {
            write(
                process.host_context,
                frame.arguments[2],
                data.as_ptr(),
                copied,
            )
        } != 0
    {
        return Some(14);
    }
    if frame.arguments[3] != 0 {
        let length = (copied as u64).to_le_bytes();
        if unsafe { write(process.host_context, frame.arguments[3], length.as_ptr(), 8) } != 0 {
            return Some(14);
        }
    }
    Some(if frame.arguments[2] != 0 && capacity < data.len() {
        12
    } else {
        0
    })
}

fn reject_write(frame: &TrapFrame) -> Option<u32> {
    if frame.arguments[4] != 0 || frame.arguments[5] != 0 {
        return Some(1); // EPERM
    }
    None
}

enum SysctlValue {
    Int(i32),
    Uint32(u32),
    Uint64(u64),
    Bytes(&'static [u8]),
}

fn emit_value(process: &Process, frame: &TrapFrame, value: SysctlValue) -> Option<u32> {
    if let Some(err) = reject_write(frame) {
        return Some(err);
    }
    match value {
        SysctlValue::Int(v) => emit(process, frame, &v.to_le_bytes()),
        SysctlValue::Uint32(v) => emit(process, frame, &v.to_le_bytes()),
        SysctlValue::Uint64(v) => emit(process, frame, &v.to_le_bytes()),
        SysctlValue::Bytes(b) => emit(process, frame, b),
    }
}

fn lookup_mib(mib: [u32; 2]) -> Option<SysctlValue> {
    match mib {
        [CTL_KERN, KERN_OSTYPE] => Some(SysctlValue::Bytes(b"Darwin\0")),
        [CTL_KERN, KERN_OSRELEASE] => Some(SysctlValue::Bytes(b"26.0.0\0")),
        [CTL_KERN, KERN_MAXPROC] => Some(SysctlValue::Int(2048)),
        [CTL_KERN, KERN_MAXFILES] => Some(SysctlValue::Int(10240)),
        [CTL_KERN, KERN_ARGMAX] => Some(SysctlValue::Int(1024 * 1024)),
        [CTL_KERN, KERN_MAXFILESPERPROC] => Some(SysctlValue::Int(10240)),
        [CTL_KERN, KERN_MAXPROCPERUID] => Some(SysctlValue::Int(2048)),
        [CTL_KERN, KERN_OSVERSION] => Some(SysctlValue::Bytes(b"24A335\0")),

        [CTL_HW, HW_MACHINE] | [CTL_HW, HW_PRODUCT] => Some(SysctlValue::Bytes(b"iPhone17,1\0")),
        [CTL_HW, HW_MODEL] | [CTL_HW, HW_TARGET] => Some(SysctlValue::Bytes(b"D93AP\0")),
        [CTL_HW, HW_NCPU] | [CTL_HW, HW_AVAILCPU] => Some(SysctlValue::Int(host_ncpu())),
        [CTL_HW, HW_BYTEORDER] => Some(SysctlValue::Int(1234)),
        [CTL_HW, HW_PHYSMEM] | [CTL_HW, HW_USERMEM] => Some(SysctlValue::Uint32(GUEST_PHYSMEM32)),
        [CTL_HW, HW_PAGESIZE] => Some(SysctlValue::Int(GUEST_PAGE_SIZE)),
        [CTL_HW, HW_MACHINE_ARCH] => Some(SysctlValue::Bytes(b"arm64\0")),
        [CTL_HW, HW_CACHELINE] => Some(SysctlValue::Int(64)),
        [CTL_HW, HW_L1ICACHESIZE] => Some(SysctlValue::Int(131072)),
        [CTL_HW, HW_L1DCACHESIZE] => Some(SysctlValue::Int(65536)),
        [CTL_HW, HW_L2CACHESIZE] => Some(SysctlValue::Int(4 * 1024 * 1024)),
        [CTL_HW, HW_TB_FREQ] => Some(SysctlValue::Uint64(GUEST_TBFREQ)),
        [CTL_HW, HW_MEMSIZE] => Some(SysctlValue::Uint64(GUEST_MEMSIZE)),

        x if x == PRIV_OSPRODUCTVERSION => Some(SysctlValue::Bytes(b"27.0\0")),
        x if x == PRIV_SECURE_KERNEL => Some(SysctlValue::Int(0)),
        x if x == PRIV_CPUTYPE => Some(SysctlValue::Uint32(0x0100_000c)), // CPU_TYPE_ARM64
        x if x == PRIV_CPUSUBTYPE => Some(SysctlValue::Uint32(2)), // CPU_SUBTYPE_ARM64E
        x if x == PRIV_OPT_ONE => Some(SysctlValue::Int(1)),
        x if x == PRIV_OPT_ZERO => Some(SysctlValue::Int(0)),
        x if x == PRIV_NPERFLEVELS => Some(SysctlValue::Int(1)),
        _ => None,
    }
}

enum NameLookup {
    Oid([u32; 2]),
    Bootargs,
    Errno(u32),
}

fn lookup_name(name: &[u8]) -> Option<NameLookup> {
    if name.starts_with(b"security.mac.") {
        return Some(NameLookup::Errno(2)); // ENOENT
    }
    match name {
        b"kern.bootargs" => Some(NameLookup::Bootargs),
        // libmalloc treats a missing VM-user-range policy as an optional feature.
        b"vm.malloc_ranges" => Some(NameLookup::Errno(2)),
        b"kern.ostype" => Some(NameLookup::Oid([CTL_KERN, KERN_OSTYPE])),
        b"kern.osrelease" => Some(NameLookup::Oid([CTL_KERN, KERN_OSRELEASE])),
        b"kern.osversion" => Some(NameLookup::Oid([CTL_KERN, KERN_OSVERSION])),
        b"kern.osproductversion" => Some(NameLookup::Oid(PRIV_OSPRODUCTVERSION)),
        b"kern.maxproc" => Some(NameLookup::Oid([CTL_KERN, KERN_MAXPROC])),
        b"kern.maxfiles" => Some(NameLookup::Oid([CTL_KERN, KERN_MAXFILES])),
        b"kern.argmax" => Some(NameLookup::Oid([CTL_KERN, KERN_ARGMAX])),
        b"kern.maxfilesperproc" => Some(NameLookup::Oid([CTL_KERN, KERN_MAXFILESPERPROC])),
        b"kern.maxprocperuid" => Some(NameLookup::Oid([CTL_KERN, KERN_MAXPROCPERUID])),
        b"kern.secure_kernel" => Some(NameLookup::Oid(PRIV_SECURE_KERNEL)),

        b"hw.machine" => Some(NameLookup::Oid([CTL_HW, HW_MACHINE])),
        b"hw.product" => Some(NameLookup::Oid([CTL_HW, HW_PRODUCT])),
        b"hw.model" => Some(NameLookup::Oid([CTL_HW, HW_MODEL])),
        b"hw.target" => Some(NameLookup::Oid([CTL_HW, HW_TARGET])),
        b"hw.machinearch" => Some(NameLookup::Oid([CTL_HW, HW_MACHINE_ARCH])),
        b"hw.pagesize" | b"hw.pagesize_compat" | b"vm.pagesize" | b"vm.page_size" => {
            Some(NameLookup::Oid([CTL_HW, HW_PAGESIZE]))
        }
        b"hw.memsize" | b"hw.memsize_usable" => Some(NameLookup::Oid([CTL_HW, HW_MEMSIZE])),
        b"hw.physmem" => Some(NameLookup::Oid([CTL_HW, HW_PHYSMEM])),
        b"hw.usermem" => Some(NameLookup::Oid([CTL_HW, HW_USERMEM])),
        b"hw.byteorder" => Some(NameLookup::Oid([CTL_HW, HW_BYTEORDER])),
        b"hw.ncpu"
        | b"hw.activecpu"
        | b"hw.logicalcpu"
        | b"hw.logicalcpu_max"
        | b"hw.physicalcpu"
        | b"hw.physicalcpu_max"
        | b"hw.perflevel0.physicalcpu"
        | b"hw.perflevel0.physicalcpu_max"
        | b"hw.perflevel0.logicalcpu"
        | b"hw.perflevel0.logicalcpu_max" => Some(NameLookup::Oid([CTL_HW, HW_NCPU])),
        b"hw.nperflevels" => Some(NameLookup::Oid(PRIV_NPERFLEVELS)),
        b"hw.cachelinesize" => Some(NameLookup::Oid([CTL_HW, HW_CACHELINE])),
        b"hw.l1icachesize" => Some(NameLookup::Oid([CTL_HW, HW_L1ICACHESIZE])),
        b"hw.l1dcachesize" => Some(NameLookup::Oid([CTL_HW, HW_L1DCACHESIZE])),
        b"hw.l2cachesize" => Some(NameLookup::Oid([CTL_HW, HW_L2CACHESIZE])),
        b"hw.tbfrequency" => Some(NameLookup::Oid([CTL_HW, HW_TB_FREQ])),
        b"hw.cputype" => Some(NameLookup::Oid(PRIV_CPUTYPE)),
        b"hw.cpusubtype" => Some(NameLookup::Oid(PRIV_CPUSUBTYPE)),
        b"hw.optional.arm64"
        | b"hw.optional.floatingpoint"
        | b"hw.optional.neon"
        | b"hw.optional.neon_fp16" => Some(NameLookup::Oid(PRIV_OPT_ONE)),
        _ if name.starts_with(b"hw.optional.") => Some(NameLookup::Oid(PRIV_OPT_ZERO)),
        _ => None,
    }
}

pub(super) fn query(process: &Process, frame: &TrapFrame) -> Option<u32> {
    let read = process.copy_in?;
    if frame.arguments[1] != 2 {
        return None;
    }
    let mut mib_bytes = [0u8; 8];
    if unsafe {
        read(
            process.host_context,
            frame.arguments[0],
            mib_bytes.as_mut_ptr(),
            mib_bytes.len(),
        )
    } != 0
    {
        return Some(14);
    }
    if mib_bytes == BOOTARGS {
        if let Some(err) = reject_write(frame) {
            return Some(err);
        }
        // This userspace guest has no XNU boot loader arguments or overrides.
        return emit(process, frame, b"\0");
    }
    let mib = [
        u32::from_le_bytes(mib_bytes[0..4].try_into().unwrap()),
        u32::from_le_bytes(mib_bytes[4..8].try_into().unwrap()),
    ];
    if let Some(value) = lookup_mib(mib) {
        return emit_value(process, frame, value);
    }
    // CTL_SYSCTL / CTL_SYSCTL_NAME2OID resolves the name in newp to an integer MIB.
    if mib != [CTL_SYSCTL, CTL_SYSCTL_NAME2OID] {
        return None;
    }
    let length = frame.arguments[5];
    if length == 0 || length > 1024 {
        return Some(22);
    }
    let mut name = [0u8; 1024];
    if unsafe {
        read(
            process.host_context,
            frame.arguments[4],
            name.as_mut_ptr(),
            length as usize,
        )
    } != 0
    {
        return Some(14);
    }
    let name = &name[..length as usize];
    let name = name.strip_suffix(&[0]).unwrap_or(name);
    match lookup_name(name)? {
        NameLookup::Bootargs => emit(process, frame, &BOOTARGS),
        NameLookup::Errno(err) => Some(err),
        NameLookup::Oid(oid) => {
            let mut bytes = [0u8; 8];
            bytes[0..4].copy_from_slice(&oid[0].to_le_bytes());
            bytes[4..8].copy_from_slice(&oid[1].to_le_bytes());
            emit(process, frame, &bytes)
        }
    }
}

/// BSD syscall 274: `sys_sysctlbyname(name, namelen, old, oldlenp, new, newlen)`.
pub(super) fn query_by_name(process: &Process, frame: &TrapFrame) -> Option<u32> {
    let read = process.copy_in?;
    let length = frame.arguments[1];
    if length == 0 || length > 1024 {
        return Some(22);
    }
    let mut name = [0u8; 1024];
    if unsafe {
        read(
            process.host_context,
            frame.arguments[0],
            name.as_mut_ptr(),
            length as usize,
        )
    } != 0
    {
        return Some(14);
    }
    let name = &name[..length as usize];
    let name = name.strip_suffix(&[0]).unwrap_or(name);
    match lookup_name(name)? {
        NameLookup::Bootargs => {
            if let Some(err) = reject_write(frame) {
                return Some(err);
            }
            emit(process, frame, b"\0")
        }
        NameLookup::Errno(err) => Some(err),
        NameLookup::Oid(oid) => {
            let value = lookup_mib(oid)?;
            emit_value(process, frame, value)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    unsafe extern "C" fn read(
        context: *const std::ffi::c_void,
        address: u64,
        out: *mut u8,
        size: usize,
    ) -> u32 {
        let memory = &*(context as *const [u8; 2048]);
        let Some(end) = (address as usize).checked_add(size) else {
            return 14;
        };
        let Some(bytes) = memory.get(address as usize..end) else {
            return 14;
        };
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, size);
        0
    }
    unsafe extern "C" fn write(
        context: *const std::ffi::c_void,
        address: u64,
        data: *const u8,
        size: usize,
    ) -> u32 {
        let memory = &mut *(context as *mut [u8; 2048]);
        let Some(end) = (address as usize).checked_add(size) else {
            return 14;
        };
        let Some(bytes) = memory.get_mut(address as usize..end) else {
            return 14;
        };
        std::ptr::copy_nonoverlapping(data, bytes.as_mut_ptr(), size);
        0
    }
    #[test]
    fn bootargs_name_resolution_and_size_queries_use_guest_lengths() {
        let mut memory = [0xaau8; 2048];
        memory[..8].copy_from_slice(&[0, 0, 0, 0, 3, 0, 0, 0]);
        memory[64..78].copy_from_slice(b"kern.bootargs\0");
        memory[520..528].copy_from_slice(&32u64.to_le_bytes());
        let mut process = Process::new(1, 0, 2);
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        process.host_context = (&mut memory as *mut [u8; 2048]).cast();
        let mut frame = TrapFrame {
            number: 202,
            arguments: [0, 2, 512, 520, 64, 14, 0, 0],
            ..Default::default()
        };
        assert_eq!(query(&process, &frame), Some(0));
        assert_eq!(&memory[512..520], &BOOTARGS);
        assert_eq!(u64::from_le_bytes(memory[520..528].try_into().unwrap()), 8);
        memory[..8].copy_from_slice(&BOOTARGS);
        frame.arguments[4] = 0;
        frame.arguments[5] = 0;
        assert_eq!(query(&process, &frame), Some(0));
        assert_eq!(memory[512], 0);
        assert_eq!(u64::from_le_bytes(memory[520..528].try_into().unwrap()), 1);
        frame.arguments[2] = 0;
        assert_eq!(query(&process, &frame), Some(0));
        assert_eq!(u64::from_le_bytes(memory[520..528].try_into().unwrap()), 1);
        frame.arguments[2] = 512;
        memory[520..528].copy_from_slice(&0u64.to_le_bytes());
        assert_eq!(query(&process, &frame), Some(12));
        frame.arguments[4] = 64;
        frame.arguments[5] = 1;
        assert_eq!(query(&process, &frame), Some(1));
    }
    #[test]
    fn absent_mac_namespace_returns_errno_without_inventing_policy_values() {
        let mut memory = [0u8; 2048];
        memory[..8].copy_from_slice(&[0, 0, 0, 0, 3, 0, 0, 0]);
        let name = b"security.mac.lockdown_mode_state";
        memory[64..64 + name.len()].copy_from_slice(name);
        let mut process = Process::new(1, 0, 2);
        process.copy_in = Some(read);
        process.host_context = (&memory as *const [u8; 2048]).cast();
        let mut frame = TrapFrame {
            number: 202,
            arguments: [0, 2, 512, 520, 64, name.len() as u64, 0, 0],
            ..Default::default()
        };
        assert_eq!(query(&process, &frame), Some(2));
        frame.arguments[5] = 1025;
        assert_eq!(query(&process, &frame), Some(22));
        frame.arguments[0] = 2048;
        assert_eq!(query(&process, &frame), Some(14));
        assert_eq!(&memory[512..528], &[0; 16]);
    }

    #[test]
    fn absent_malloc_ranges_use_libmalloc_optional_fallback() {
        let mut memory = [0u8; 2048];
        memory[..8].copy_from_slice(&[0, 0, 0, 0, 3, 0, 0, 0]);
        let name = b"vm.malloc_ranges";
        memory[64..64 + name.len()].copy_from_slice(name);
        let mut process = Process::new(1, 0, 2);
        process.copy_in = Some(read);
        process.host_context = (&memory as *const [u8; 2048]).cast();
        let frame = TrapFrame {
            number: 202,
            arguments: [0, 2, 512, 520, 64, name.len() as u64, 0, 0],
            ..Default::default()
        };
        assert_eq!(query(&process, &frame), Some(2));
    }

    #[test]
    fn hw_pagesize_and_sysctlbyname_report_16k_guest_pages() {
        let mut memory = [0u8; 2048];
        memory[0..4].copy_from_slice(&CTL_HW.to_le_bytes());
        memory[4..8].copy_from_slice(&HW_PAGESIZE.to_le_bytes());
        memory[520..528].copy_from_slice(&4u64.to_le_bytes());
        let mut process = Process::new(1, 0, 2);
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        process.host_context = (&mut memory as *mut [u8; 2048]).cast();
        let frame = TrapFrame {
            number: 202,
            arguments: [0, 2, 512, 520, 0, 0, 0, 0],
            ..Default::default()
        };
        assert_eq!(query(&process, &frame), Some(0));
        assert_eq!(i32::from_le_bytes(memory[512..516].try_into().unwrap()), 16384);
        assert_eq!(u64::from_le_bytes(memory[520..528].try_into().unwrap()), 4);

        let name = b"hw.memsize";
        memory[64..64 + name.len()].copy_from_slice(name);
        memory[520..528].copy_from_slice(&8u64.to_le_bytes());
        let byname = TrapFrame {
            number: 274,
            arguments: [64, name.len() as u64, 512, 520, 0, 0, 0, 0],
            ..Default::default()
        };
        assert_eq!(query_by_name(&process, &byname), Some(0));
        assert_eq!(u64::from_le_bytes(memory[512..520].try_into().unwrap()), GUEST_MEMSIZE);
    }
}
