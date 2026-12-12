//! Darwin proc_info(2) queries that can be answered by the compatibility
//! process model. XNU returns fixed ABI structures; unsupported flavors remain
//! explicit errors instead of returning partial success.
use super::abi::{SANDBOX_GID, SANDBOX_UID};
use super::{Process, TrapFrame};

const PROC_INFO_CALL_LISTPIDS: u64 = 1;
const PROC_INFO_CALL_PIDINFO: u64 = 2;
const PROC_INFO_CALL_SETCONTROL: u64 = 5;
const PROC_SELFSET_PCONTROL: u64 = 1;
const PROC_SELFSET_THREADNAME: u64 = 2;
const PROC_SELFSET_VMRSRCOWNER: u64 = 3;
const PROC_SELFSET_DELAYIDLESLEEP: u64 = 4;
const PROC_PIDPATHINFO_LEGACY: u64 = 2;
const PROC_PIDTBSDINFO: u64 = 3;
const PROC_PIDTASKINFO: u64 = 4;
const PROC_PIDPATHINFO: u64 = 11;
const PROC_PIDT_SHORTBSDINFO: u64 = 13;
const PROC_PIDUNIQIDENTIFIERINFO: u64 = 17;
const PROC_PIDT_BSDINFOWITHUNIQID: u64 = 18;
const PROC_PIDPLATFORMINFO: u64 = 30;
const PROC_PIDPATHINFO_MAXSIZE: usize = 4096;
const MAXPATHLEN: usize = 1024;
const PROC_PIDTBSDINFO_SIZE: usize = 136;
const PROC_PIDT_SHORTBSDINFO_SIZE: usize = 64;
const PROC_PIDTASKINFO_SIZE: usize = 96;
const PROC_PIDUNIQIDENTIFIERINFO_SIZE: usize = 56;
const PROC_PIDT_BSDINFOWITHUNIQID_SIZE: usize = 192;
const PLATFORM_IOS: u32 = 2;
const ESRCH: u32 = 3;
const ENOMEM: u32 = 12;
const EFAULT: u32 = 14;
const EINVAL: u32 = 22;

fn unique_identity(pid: u32, generation: u32) -> u64 {
    (u64::from(pid) << 32) | u64::from(generation)
}

fn exe_basename(process: &Process) -> &[u8] {
    if process.executable.is_null() || process.executable_len == 0 {
        return b"guest";
    }
    let full = unsafe {
        std::slice::from_raw_parts(process.executable.cast::<u8>(), process.executable_len)
    };
    let trimmed = full.split(|&b| b == 0).next().unwrap_or(full);
    match trimmed.iter().rposition(|&b| b == b'/') {
        Some(pos) if pos + 1 < trimmed.len() => &trimmed[pos + 1..],
        _ => trimmed,
    }
}

fn write_bsdinfo(process: &Process) -> [u8; PROC_PIDTBSDINFO_SIZE] {
    let mut b = [0u8; PROC_PIDTBSDINFO_SIZE];
    let uid = SANDBOX_UID as u32;
    let gid = SANDBOX_GID as u32;
    let header: [u32; 11] = [
        0x10, // P_LP64
        2,    // SRUN
        0,
        process.pid,
        process.parent_pid,
        uid,
        gid,
        uid,
        gid,
        uid,
        gid,
    ];
    for (i, v) in header.iter().enumerate() {
        b[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    let name = exe_basename(process);
    let comm_len = name.len().min(15);
    b[48..48 + comm_len].copy_from_slice(&name[..comm_len]);
    let name_len = name.len().min(31);
    b[64..64 + name_len].copy_from_slice(&name[..name_len]);
    b[100..104].copy_from_slice(&process.pid.to_le_bytes()); // pgid
    b
}

fn write_short_bsdinfo(process: &Process) -> [u8; PROC_PIDT_SHORTBSDINFO_SIZE] {
    let mut b = [0u8; PROC_PIDT_SHORTBSDINFO_SIZE];
    let uid = SANDBOX_UID as u32;
    let gid = SANDBOX_GID as u32;
    let head: [u32; 4] = [process.pid, process.parent_pid, process.pid, 2];
    for (i, v) in head.iter().enumerate() {
        b[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    let name = exe_basename(process);
    let comm_len = name.len().min(15);
    b[16..16 + comm_len].copy_from_slice(&name[..comm_len]);
    let tail: [u32; 7] = [0x10, uid, gid, uid, gid, uid, gid];
    for (i, v) in tail.iter().enumerate() {
        b[32 + i * 4..36 + i * 4].copy_from_slice(&v.to_le_bytes());
    }
    b
}

fn write_struct(process: &Process) -> [u8; PROC_PIDUNIQIDENTIFIERINFO_SIZE] {
    let mut bytes = [0u8; PROC_PIDUNIQIDENTIFIERINFO_SIZE];
    // p_uuid remains zero until the native App header supplies LC_UUID. It is
    // deliberately not replaced with a random or path-derived fake UUID.
    bytes[16..24]
        .copy_from_slice(&unique_identity(process.pid, process.thread_id as u32).to_le_bytes());
    bytes[24..32].copy_from_slice(&unique_identity(process.parent_pid, 1).to_le_bytes());
    bytes[32..36].copy_from_slice(&1u32.to_le_bytes()); // p_idversion
    bytes[36..40].copy_from_slice(&1u32.to_le_bytes()); // p_orig_ppidversion
    bytes
}

pub(super) fn query_extended_id(process: &Process, frame: &TrapFrame) -> Option<(u32, u64)> {
    // proc_info_extended_id(callnum, pid, flavor, flags, ext_id, arg, buffer, buffersize)
    let flags = frame.arguments[3] as u32;
    if (flags & 3) == 3 {
        return Some((EINVAL, 0));
    }
    let mut mapped = *frame;
    mapped.arguments[3] = frame.arguments[5];
    mapped.arguments[4] = frame.arguments[6];
    mapped.arguments[5] = frame.arguments[7];
    query(process, &mapped)
}

pub(super) fn query(process: &Process, frame: &TrapFrame) -> Option<(u32, u64)> {
    let call = frame.arguments[0];
    let pid = frame.arguments[1] as u32;
    let flavor = frame.arguments[2];
    let buffer = frame.arguments[4];
    let size = frame.arguments[5];
    if call == PROC_INFO_CALL_LISTPIDS {
        if buffer == 0 {
            return Some((0, 4));
        }
        if size < 4 {
            return Some((ENOMEM, 0));
        }
        let Some(copy_out) = process.copy_out else {
            return Some((EFAULT, 0));
        };
        let pid_bytes = process.pid.to_le_bytes();
        let error =
            unsafe { copy_out(process.host_context, buffer, pid_bytes.as_ptr(), pid_bytes.len()) };
        return Some(if error == 0 { (0, 4) } else { (EFAULT, 0) });
    }
    if call == PROC_INFO_CALL_SETCONTROL {
        if pid != process.pid && pid != 0 {
            return Some((ESRCH, 0));
        }
        return match flavor {
            PROC_SELFSET_PCONTROL
            | PROC_SELFSET_THREADNAME
            | PROC_SELFSET_VMRSRCOWNER
            | PROC_SELFSET_DELAYIDLESLEEP => Some((0, 0)),
            _ => Some((EINVAL, 0)),
        };
    }
    if call != PROC_INFO_CALL_PIDINFO {
        return Some((EINVAL, 0));
    }
    if pid != process.pid && pid != 0 {
        return Some((ESRCH, 0));
    }
    let Some(copy_out) = process.copy_out else {
        return Some((EFAULT, 0));
    };
    let copy_fixed = |bytes: &[u8]| -> Option<(u32, u64)> {
        if buffer == 0 || size < bytes.len() as u64 {
            return Some((ENOMEM, 0));
        }
        let error = unsafe { copy_out(process.host_context, buffer, bytes.as_ptr(), bytes.len()) };
        Some(if error != 0 {
            (EFAULT, 0)
        } else {
            (0, bytes.len() as u64)
        })
    };
    match flavor {
        PROC_PIDPATHINFO | PROC_PIDPATHINFO_LEGACY => {
            if !(MAXPATHLEN as u64..=PROC_PIDPATHINFO_MAXSIZE as u64).contains(&size) {
                return Some((ENOMEM, 0));
            }
            if buffer == 0 || process.executable.is_null() || process.executable_len >= MAXPATHLEN {
                return Some((ENOMEM, 0));
            }
            let mut path = [0u8; MAXPATHLEN];
            let source = unsafe {
                std::slice::from_raw_parts(process.executable.cast::<u8>(), process.executable_len)
            };
            path[..source.len()].copy_from_slice(source);
            let error = unsafe { copy_out(process.host_context, buffer, path.as_ptr(), path.len()) };
            Some(if error == 0 { (0, 0) } else { (EFAULT, 0) })
        }
        PROC_PIDTBSDINFO => copy_fixed(&write_bsdinfo(process)),
        PROC_PIDT_SHORTBSDINFO => copy_fixed(&write_short_bsdinfo(process)),
        PROC_PIDTASKINFO => {
            let mut b = [0u8; PROC_PIDTASKINFO_SIZE];
            let vsz: u64 = 1u64 << 32;
            let rsz: u64 = 64u64 << 20;
            b[0..8].copy_from_slice(&vsz.to_le_bytes());
            b[8..16].copy_from_slice(&rsz.to_le_bytes());
            copy_fixed(&b)
        }
        PROC_PIDUNIQIDENTIFIERINFO => copy_fixed(&write_struct(process)),
        PROC_PIDT_BSDINFOWITHUNIQID => {
            let mut b = [0u8; PROC_PIDT_BSDINFOWITHUNIQID_SIZE];
            b[0..PROC_PIDTBSDINFO_SIZE].copy_from_slice(&write_bsdinfo(process));
            b[PROC_PIDTBSDINFO_SIZE..].copy_from_slice(&write_struct(process));
            copy_fixed(&b)
        }
        PROC_PIDPLATFORMINFO => copy_fixed(&PLATFORM_IOS.to_le_bytes()),
        _ => Some((EINVAL, 0)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::c_void;

    unsafe extern "C" fn write(
        context: *const c_void,
        address: u64,
        data: *const u8,
        size: usize,
    ) -> u32 {
        if address != 0x100 || size > MAXPATHLEN {
            return EFAULT;
        }
        let bytes = &mut *(context as *mut [u8; MAXPATHLEN]);
        std::ptr::copy_nonoverlapping(data, bytes.as_mut_ptr(), size);
        0
    }

    fn frame(pid: u32, flavor: u64, size: u64) -> TrapFrame {
        TrapFrame {
            number: 336,
            arguments: [
                PROC_INFO_CALL_PIDINFO,
                u64::from(pid),
                flavor,
                0,
                0x100,
                size,
                0,
                0,
            ],
            nzcv: 0xf000_0000,
            ..Default::default()
        }
    }

    #[test]
    fn unique_identifier_flavor_writes_the_exact_darwin_abi() {
        let mut process = Process::new(1234, 5678, 0x99aa_bbcc);
        let mut output = [0u8; MAXPATHLEN];
        process.host_context = output.as_mut_ptr().cast();
        process.copy_out = Some(write);
        let mut frame = frame(1234, PROC_PIDUNIQIDENTIFIERINFO, 56);
        assert_eq!(
            query(&process, &frame),
            Some((0, PROC_PIDUNIQIDENTIFIERINFO_SIZE as u64))
        );
        assert_eq!(&output[..16], &[0; 16]);
        assert_eq!(
            u64::from_le_bytes(output[16..24].try_into().unwrap()),
            unique_identity(1234, 0x99aa_bbcc)
        );
        assert_eq!(
            u64::from_le_bytes(output[24..32].try_into().unwrap()),
            unique_identity(5678, 1)
        );
        assert_eq!(u32::from_le_bytes(output[32..36].try_into().unwrap()), 1);
        assert_eq!(u32::from_le_bytes(output[36..40].try_into().unwrap()), 1);
        assert!(output[40..].iter().all(|byte| *byte == 0));
        frame.arguments[1] = 1235;
        assert_eq!(query(&process, &frame), Some((ESRCH, 0)));
        frame.arguments[1] = 1234;
        frame.arguments[2] = 999;
        assert_eq!(query(&process, &frame), Some((EINVAL, 0)));
        frame.arguments[2] = PROC_PIDPLATFORMINFO;
        frame.arguments[5] = 4;
        assert_eq!(query(&process, &frame), Some((0, 4)));
        assert_eq!(u32::from_le_bytes(output[0..4].try_into().unwrap()), PLATFORM_IOS);
        frame.arguments[2] = PROC_PIDTBSDINFO;
        frame.arguments[5] = PROC_PIDTBSDINFO_SIZE as u64;
        assert_eq!(query(&process, &frame), Some((0, PROC_PIDTBSDINFO_SIZE as u64)));
        assert_eq!(u32::from_le_bytes(output[12..16].try_into().unwrap()), 1234);
        frame.arguments[2] = PROC_PIDUNIQIDENTIFIERINFO;
        frame.arguments[5] = 55;
        assert_eq!(query(&process, &frame), Some((ENOMEM, 0)));
        frame.arguments[5] = 56;
        frame.arguments[4] = 0;
        assert_eq!(query(&process, &frame), Some((ENOMEM, 0)));
        frame.arguments[4] = 0x200;
        assert_eq!(query(&process, &frame), Some((EFAULT, 0)));
        frame.arguments[0] = 7;
        frame.arguments[4] = 0x100;
        assert_eq!(query(&process, &frame), Some((EINVAL, 0)));
    }

    #[test]
    fn process_path_flavor_copies_the_real_app_executable() {
        let path = b"/data/apps/SwiftUIHelloWorld.app/SwiftUIHelloWorld";
        let mut process = Process::new(1234, 1, 2);
        process.executable = path.as_ptr().cast();
        process.executable_len = path.len();
        let mut output = [0xAAu8; MAXPATHLEN];
        process.host_context = output.as_mut_ptr().cast();
        process.copy_out = Some(write);
        let mut frame = frame(1234, PROC_PIDPATHINFO, MAXPATHLEN as u64);
        assert_eq!(query(&process, &frame), Some((0, 0)));
        assert_eq!(&output[..path.len()], path);
        assert_eq!(output[path.len()], 0);
        assert!(output[path.len() + 1..].iter().all(|byte| *byte == 0));
        frame.arguments[5] = (MAXPATHLEN - 1) as u64;
        assert_eq!(query(&process, &frame), Some((ENOMEM, 0)));
        frame.arguments[5] = (PROC_PIDPATHINFO_MAXSIZE + 1) as u64;
        assert_eq!(query(&process, &frame), Some((ENOMEM, 0)));
    }

    #[test]
    fn setcontrol_threadname_succeeds_for_current_process() {
        let process = Process::new(1234, 1, 2);
        let mut f = frame(1234, PROC_SELFSET_THREADNAME, 64);
        f.arguments[0] = PROC_INFO_CALL_SETCONTROL;
        assert_eq!(query(&process, &f), Some((0, 0)));
        f.arguments[1] = 0;
        assert_eq!(query(&process, &f), Some((0, 0)));
        f.arguments[1] = 9999;
        assert_eq!(query(&process, &f), Some((ESRCH, 0)));
        f.arguments[1] = 1234;
        f.arguments[2] = 99;
        assert_eq!(query(&process, &f), Some((EINVAL, 0)));
    }
}
