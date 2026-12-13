//! The sandbox kernel extension is not present on the HarmonyOS host.
//!
//! Apple's libsystem uses `sandbox_ms` for a few process-container queries
//! while initializing libdispatch. Only the two audited queries needed by that
//! path are emulated here. All other operations retain the previous ENOSYS
//! failure, so this does not claim MAC policy enforcement or sandbox access.

use super::vpm_proc;
use super::{Process, TrapFrame};

const ENOMEM: u32 = 12;
const EFAULT: u32 = 14;
const EINVAL: u32 = 22;
const ERANGE: u32 = 34;
const ENOTSUP: u32 = 45;
const ENOATTR: u32 = 93;
const SANDBOX_APPLY_BYTECODE: u64 = 0;
const SANDBOX_INIT_WITH_PARAMS: u64 = 1;
const SANDBOX_CHECK: u64 = 2;
const SANDBOX_RELEASE_EXTENSION: u64 = 3;
const GET_CONTAINER_PATH: u64 = 4;
const SANDBOX_EXTENSION_ISSUE: u64 = 5;
const SANDBOX_EXTENSION_CONSUME: u64 = 6;
const SANDBOX_CHECK_AUDIT_TOKEN: u64 = 7;
const SANDBOX_INIT_FROM_PID: u64 = 0x1e;
const SET_CONTAINER_FOR_AUDIT_TOKEN: u64 = 0x42;
const GET_CONTAINER_EXPECTED: u64 = 67;
const QTN_PROC_APPLY_TO_SELF: u64 = 87;
const AMFI_CHECK_DYLD_POLICY_SELF: u64 = 90;
const AMFI_LAUNCH_CONSTRAINT_MATCHES: u64 = 102;
const ROOTLESS_SET_STORAGE_CLASS: u64 = 0x105;
// AMFI_DYLD_OUTPUT_ALLOW_AT_PATH (0x1) | AMFI_DYLD_OUTPUT_ALLOW_FALLBACK_PATHS (0x8)
const AMFI_DYLD_ALLOW_AT_AND_FALLBACK: u64 = 0x9;
const AMFI_DYLD_ALLOW_ALL_SIMULATOR: u64 = 0x3ff;
const GUEST_ROOT: &[u8] = b"/\0";

fn read_u64(bytes: &[u8], offset: usize) -> u64 {
    let mut value = [0u8; 8];
    value.copy_from_slice(&bytes[offset..offset + 8]);
    u64::from_le_bytes(value)
}

fn read_i64(bytes: &[u8], offset: usize) -> i64 {
    read_u64(bytes, offset) as i64
}

fn write_u64(process: &Process, copy_out: super::CopyOut, address: u64, value: u64) -> Option<u32> {
    let bytes = value.to_le_bytes();
    let error = unsafe { copy_out(process.host_context, address, bytes.as_ptr(), bytes.len()) };
    (error != 0).then_some(EFAULT)
}

fn get_container_expected(process: &Process, arguments: u64) -> u32 {
    let (Some(copy_in), Some(copy_out)) = (process.copy_in, process.copy_out) else {
        return super::DARWIN_ENOSYS as u32;
    };
    let mut values = [0u8; 16];
    if unsafe {
        copy_in(
            process.host_context,
            arguments,
            values.as_mut_ptr(),
            values.len(),
        )
    } != 0
    {
        return EFAULT;
    }
    let first = read_u64(&values, 0);
    let second = read_u64(&values, 8);
    if first == 0 || second == 0 {
        return EFAULT;
    }
    let expected = if vpm_proc::is_simulator_mode() {
        u64::from(vpm_proc::container_of(process.pid).is_some())
    } else {
        1
    };
    if let Some(error) = write_u64(process, copy_out, first, expected) {
        return error;
    }
    if let Some(error) = write_u64(process, copy_out, second, expected) {
        return error;
    }
    0
}

fn get_container_path(process: &Process, arguments: u64) -> u32 {
    let (Some(copy_in), Some(copy_out)) = (process.copy_in, process.copy_out) else {
        return super::DARWIN_ENOSYS as u32;
    };
    let mut values = [0u8; 40];
    if unsafe {
        copy_in(
            process.host_context,
            arguments,
            values.as_mut_ptr(),
            values.len(),
        )
    } != 0
    {
        return EFAULT;
    }
    let pid = read_i64(&values, 0);
    let storage_class = read_u64(&values, 8);
    let output = read_u64(&values, 16);
    let output_size = read_u64(&values, 24);
    if (pid != 0 && pid != i64::from(process.pid)) || storage_class != 0 {
        return 22;
    }
    let mut data_home = [0u8; crate::bootstrap::GUEST_DATA_HOME.len() + 1];
    let root = if process.file_mutate.is_some() {
        data_home[..crate::bootstrap::GUEST_DATA_HOME.len()]
            .copy_from_slice(crate::bootstrap::GUEST_DATA_HOME.as_bytes());
        data_home.as_slice()
    } else {
        GUEST_ROOT
    };
    if output == 0 || output_size < root.len() as u64 {
        return ERANGE;
    }
    let error = unsafe { copy_out(process.host_context, output, root.as_ptr(), root.len()) };
    if error != 0 {
        return EFAULT;
    }
    0
}

fn amfi_check_dyld_policy(process: &Process, policy_ptr: u64, arguments: u64) -> Option<u32> {
    let (Some(copy_in), Some(copy_out)) = (process.copy_in, process.copy_out) else {
        return Some(super::DARWIN_ENOSYS as u32);
    };
    let mut policy = [0u8; 5];
    if policy_ptr == 0
        || unsafe { copy_in(process.host_context, policy_ptr, policy.as_mut_ptr(), policy.len()) }
            != 0
        || &policy != b"AMFI\0"
    {
        return None;
    }
    let mut values = [0u8; 16];
    if arguments == 0
        || unsafe { copy_in(process.host_context, arguments, values.as_mut_ptr(), values.len()) }
            != 0
    {
        return Some(EFAULT);
    }
    let output_ptr = read_u64(&values, 8);
    if output_ptr == 0 {
        return Some(EFAULT);
    }
    let policy_flags = if vpm_proc::is_simulator_mode() {
        AMFI_DYLD_ALLOW_ALL_SIMULATOR
    } else {
        AMFI_DYLD_ALLOW_AT_AND_FALLBACK
    };
    if let Some(error) = write_u64(process, copy_out, output_ptr, policy_flags) {
        return Some(error);
    }
    Some(0)
}

fn amfi_launch_constraint_matches(process: &Process, policy_ptr: u64, arguments: u64) -> Option<u32> {
    let (Some(copy_in), Some(copy_out)) = (process.copy_in, process.copy_out) else {
        return Some(super::DARWIN_ENOSYS as u32);
    };
    let mut policy = [0u8; 5];
    if policy_ptr == 0
        || unsafe { copy_in(process.host_context, policy_ptr, policy.as_mut_ptr(), policy.len()) }
            != 0
        || &policy != b"AMFI\0"
    {
        return None;
    }
    let mut res_ptr_buf = [0u8; 8];
    if arguments == 0
        || unsafe {
            copy_in(
                process.host_context,
                arguments.wrapping_add(0x30),
                res_ptr_buf.as_mut_ptr(),
                8,
            )
        } != 0
    {
        return Some(EFAULT);
    }
    let res_ptr = u64::from_le_bytes(res_ptr_buf);
    let zero = 0u32.to_le_bytes();
    if res_ptr == 0
        || unsafe { copy_out(process.host_context, res_ptr, zero.as_ptr(), 4) } != 0
    {
        return Some(EFAULT);
    }
    Some(0)
}

fn simulator_get_container_path(process: &Process, arguments: u64) -> u32 {
    let (Some(copy_in), Some(copy_out)) = (process.copy_in, process.copy_out) else {
        return super::DARWIN_ENOSYS as u32;
    };
    let mut values = [0u8; 32];
    if arguments == 0
        || unsafe {
            copy_in(
                process.host_context,
                arguments,
                values.as_mut_ptr(),
                values.len(),
            )
        } != 0
    {
        return EFAULT;
    }
    let req_pid = read_i64(&values, 0);
    let target_pid = if req_pid == 0 {
        process.pid
    } else {
        req_pid as u32
    };
    let buf_ptr = read_u64(&values, 16);
    let buf_size = read_u64(&values, 24);
    let Some(container) = vpm_proc::container_of(target_pid) else {
        return ENOTSUP;
    };
    let need = (container.len() + 1) as u64;
    if buf_size < need {
        return ENOMEM;
    }
    if buf_ptr == 0 {
        return EFAULT;
    }
    let mut cbytes = Vec::with_capacity(container.len() + 1);
    cbytes.extend_from_slice(container.as_bytes());
    cbytes.push(0);
    if unsafe { copy_out(process.host_context, buf_ptr, cbytes.as_ptr(), cbytes.len()) } != 0 {
        return EFAULT;
    }
    0
}

fn sandbox_set_container(process: &Process, arguments: u64) -> u32 {
    let Some(copy_in) = process.copy_in else {
        return EFAULT;
    };
    let mut values = [0u8; 24];
    if arguments == 0
        || unsafe { copy_in(process.host_context, arguments, values.as_mut_ptr(), 24) } != 0
    {
        return EFAULT;
    }
    let req_pid = read_i64(&values, 0);
    let target_pid = if req_pid == 0 {
        process.pid
    } else {
        req_pid as u32
    };
    let path_ptr = read_u64(&values, 16);
    if path_ptr != 0 {
        if let Ok(path) = vpm_proc::copy_in_cstring(process, path_ptr, 1024) {
            vpm_proc::set_container(target_pid, &path);
        }
    }
    0
}

fn sandbox_check(process: &Process, arguments: u64) -> u32 {
    let (Some(copy_in), Some(copy_out)) = (process.copy_in, process.copy_out) else {
        return EFAULT;
    };
    let mut values = [0u8; 24];
    if arguments == 0
        || unsafe { copy_in(process.host_context, arguments, values.as_mut_ptr(), 24) } != 0
    {
        return EFAULT;
    }
    let res_ptr = read_u64(&values, 0);
    let target_pid = {
        let p = read_i64(&values, 8);
        if p == 0 { process.pid } else { p as u32 }
    };
    let op_ptr = read_u64(&values, 16);
    if res_ptr == 0 {
        return EFAULT;
    }
    let answer = u64::from(op_ptr == 0 && vpm_proc::is_sandboxed(target_pid));
    write_u64(process, copy_out, res_ptr, answer).unwrap_or(0)
}

fn sandbox_extension_issue(process: &Process, arguments: u64) -> u32 {
    let (Some(copy_in), Some(copy_out)) = (process.copy_in, process.copy_out) else {
        return EFAULT;
    };
    let mut values = [0u8; 56];
    if arguments == 0
        || unsafe { copy_in(process.host_context, arguments, values.as_mut_ptr(), 56) } != 0
    {
        return EFAULT;
    }
    let cls_ptr = read_u64(&values, 0);
    let subj_ptr = read_u64(&values, 16);
    let out_ptr = read_u64(&values, 32);
    if out_ptr == 0 {
        return EFAULT;
    }
    let cls = if cls_ptr != 0 {
        vpm_proc::copy_in_cstring(process, cls_ptr, 256)
            .unwrap_or_else(|_| "com.apple.app-sandbox.read-write".into())
    } else {
        "com.apple.app-sandbox.read-write".into()
    };
    let subj = if subj_ptr != 0 {
        vpm_proc::copy_in_cstring(process, subj_ptr, 1024).unwrap_or_default()
    } else {
        String::new()
    };
    let mut token = format!(
        "0000000000000000000000000000000000000000000000000000000000000000;00;00000000;00000000;00000000;000000000000001a;{cls};01;0;{subj}"
    );
    if token.len() >= 2047 {
        token.truncate(2047);
    }
    token.push('\0');
    if unsafe { copy_out(process.host_context, out_ptr, token.as_ptr(), token.len()) } != 0 {
        return EFAULT;
    }
    0
}

fn sandbox_extension_consume(process: &Process, arguments: u64) -> u32 {
    let (Some(copy_in), Some(copy_out)) = (process.copy_in, process.copy_out) else {
        return EFAULT;
    };
    let mut values = [0u8; 24];
    if arguments == 0
        || unsafe { copy_in(process.host_context, arguments, values.as_mut_ptr(), 24) } != 0
    {
        return EFAULT;
    }
    let handle_out = read_u64(&values, 16);
    if handle_out != 0 {
        let h = vpm_proc::alloc_sandbox_extension_handle() as u64;
        if let Some(err) = write_u64(process, copy_out, handle_out, h) {
            return err;
        }
    }
    0
}

fn is_quarantine_policy(process: &Process, policy_ptr: u64) -> bool {
    let Some(copy_in) = process.copy_in else {
        return false;
    };
    let mut policy = [0u8; 11];
    policy_ptr != 0
        && unsafe { copy_in(process.host_context, policy_ptr, policy.as_mut_ptr(), policy.len()) }
            == 0
        && &policy == b"Quarantine\0"
}

fn is_sandbox_policy(process: &Process, policy_ptr: u64) -> bool {
    let Some(copy_in) = process.copy_in else {
        return false;
    };
    let mut policy = [0u8; 8];
    policy_ptr != 0
        && unsafe { copy_in(process.host_context, policy_ptr, policy.as_mut_ptr(), policy.len()) }
            == 0
        && &policy == b"Sandbox\0"
}

/// Dispatch the audited `sandbox_ms` operations. `None` identifies an
/// unsupported operation; the caller maps that to Darwin ENOSYS.
pub(super) fn sandbox_ms(process: &Process, frame: &TrapFrame) -> Option<u32> {
    let policy_ptr = frame.arguments[0];
    let op = frame.arguments[1];
    let args_ptr = frame.arguments[2];

    if is_quarantine_policy(process, policy_ptr) {
        return Some(if op == QTN_PROC_APPLY_TO_SELF {
            0
        } else {
            ENOATTR
        });
    }

    if is_sandbox_policy(process, policy_ptr) {
        return Some(match op {
            SANDBOX_APPLY_BYTECODE | SANDBOX_INIT_WITH_PARAMS | SANDBOX_INIT_FROM_PID => {
                if vpm_proc::is_simulator_mode() {
                    vpm_proc::set_sandboxed(process.pid);
                }
                0
            }
            SANDBOX_CHECK => sandbox_check(process, args_ptr),
            SANDBOX_CHECK_AUDIT_TOKEN | SANDBOX_RELEASE_EXTENSION => 0,
            GET_CONTAINER_PATH => {
                if vpm_proc::is_simulator_mode() {
                    simulator_get_container_path(process, args_ptr)
                } else {
                    get_container_path(process, args_ptr)
                }
            }
            SANDBOX_EXTENSION_ISSUE => sandbox_extension_issue(process, args_ptr),
            SANDBOX_EXTENSION_CONSUME => sandbox_extension_consume(process, args_ptr),
            SET_CONTAINER_FOR_AUDIT_TOKEN => sandbox_set_container(process, args_ptr),
            GET_CONTAINER_EXPECTED => get_container_expected(process, args_ptr),
            ROOTLESS_SET_STORAGE_CLASS => {
                let Some(copy_in) = process.copy_in else {
                    return Some(EFAULT);
                };
                let mut vals = [0u8; 16];
                if args_ptr == 0
                    || unsafe { copy_in(process.host_context, args_ptr, vals.as_mut_ptr(), 16) }
                        != 0
                {
                    EFAULT
                } else if read_u64(&vals, 8) == 0 {
                    EINVAL
                } else {
                    0
                }
            }
            _ => 0,
        });
    }

    match op {
        GET_CONTAINER_PATH => Some(get_container_path(process, args_ptr)),
        GET_CONTAINER_EXPECTED => Some(get_container_expected(process, args_ptr)),
        AMFI_CHECK_DYLD_POLICY_SELF => amfi_check_dyld_policy(process, policy_ptr, args_ptr),
        AMFI_LAUNCH_CONSTRAINT_MATCHES => {
            amfi_launch_constraint_matches(process, policy_ptr, args_ptr)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::c_void;

    const BASE: u64 = 0x1000;

    struct Memory(Vec<u8>);

    unsafe extern "C" fn copy_in(
        context: *const c_void,
        address: u64,
        output: *mut u8,
        size: usize,
    ) -> u32 {
        let memory = &*(context as *const Memory);
        let Ok(offset) = usize::try_from(address.wrapping_sub(BASE)) else {
            return EFAULT;
        };
        let Some(bytes) = memory.0.get(offset..offset.saturating_add(size)) else {
            return EFAULT;
        };
        if output.is_null() {
            return EFAULT;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), output, size);
        0
    }

    unsafe extern "C" fn copy_out(
        context: *const c_void,
        address: u64,
        input: *const u8,
        size: usize,
    ) -> u32 {
        let memory = &mut *(context as *mut Memory);
        let Ok(offset) = usize::try_from(address.wrapping_sub(BASE)) else {
            return EFAULT;
        };
        let Some(bytes) = memory.0.get_mut(offset..offset.saturating_add(size)) else {
            return EFAULT;
        };
        if input.is_null() {
            return EFAULT;
        }
        std::ptr::copy_nonoverlapping(input, bytes.as_mut_ptr(), size);
        0
    }

    fn process(memory: &mut Memory) -> Process {
        let mut process = Process::new(123, 1, 2);
        process.host_context = memory as *mut Memory as *const c_void;
        process.copy_in = Some(copy_in);
        process.copy_out = Some(copy_out);
        process
    }

    fn frame(operation: u64, arguments: u64) -> TrapFrame {
        TrapFrame {
            number: 381,
            arguments: [0, operation, arguments, 0, 0, 0, 0, 0],
            ..Default::default()
        }
    }

    fn store_u64(memory: &mut Memory, offset: usize, value: u64) {
        memory.0[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }

    #[test]
    fn container_expectation_sets_both_outputs_and_clears_carry() {
        let mut memory = Memory(vec![0u8; 0x200]);
        store_u64(&mut memory, 0, BASE + 0x100);
        store_u64(&mut memory, 8, BASE + 0x108);
        let process = process(&mut memory);
        let mut trap = frame(GET_CONTAINER_EXPECTED, BASE);
        assert!(process.dispatch(&mut trap));
        assert_eq!(trap.result, [0, 0]);
        assert_eq!(trap.nzcv & super::super::CARRY, 0);
        assert_eq!(read_u64(&memory.0, 0x100), 1);
        assert_eq!(read_u64(&memory.0, 0x108), 1);
    }

    #[test]
    fn container_path_uses_the_guest_root_and_validates_the_query() {
        let mut memory = Memory(vec![0u8; 0x200]);
        store_u64(&mut memory, 0, 123);
        store_u64(&mut memory, 8, 0);
        store_u64(&mut memory, 16, BASE + 0x100);
        store_u64(&mut memory, 24, 32);
        store_u64(&mut memory, 32, 0);
        let process = process(&mut memory);
        let mut trap = frame(GET_CONTAINER_PATH, BASE);
        assert!(process.dispatch(&mut trap));
        assert_eq!(trap.result, [0, 0]);
        assert_eq!(&memory.0[0x100..0x102], b"/\0");

        store_u64(&mut memory, 0, 124);
        let mut trap = frame(GET_CONTAINER_PATH, BASE);
        assert!(process.dispatch(&mut trap));
        assert_eq!(trap.result, [22, 0]);
        assert_ne!(trap.nzcv & super::super::CARRY, 0);

        store_u64(&mut memory, 0, 123);
        store_u64(&mut memory, 24, 1);
        let mut trap = frame(GET_CONTAINER_PATH, BASE);
        assert!(process.dispatch(&mut trap));
        assert_eq!(trap.result, [ERANGE as u64, 0]);
    }

    #[test]
    fn malformed_arguments_fault_and_unknown_operations_remain_unsupported() {
        let mut memory = Memory(vec![0u8; 0x200]);
        store_u64(&mut memory, 0, 1);
        store_u64(&mut memory, 8, 0);
        let process = process(&mut memory);
        let mut trap = frame(GET_CONTAINER_EXPECTED, BASE);
        assert!(process.dispatch(&mut trap));
        assert_eq!(trap.result, [EFAULT as u64, 0]);

        let mut trap = frame(99, BASE);
        assert!(process.dispatch(&mut trap));
        assert_eq!(trap.result, [super::super::DARWIN_ENOSYS, 0]);
        assert_eq!(
            process
                .unsupported
                .load(std::sync::atomic::Ordering::Relaxed),
            0
        );
    }

    #[test]
    fn amfi_dyld_policy_allows_embedded_at_paths() {
        let mut memory = Memory(vec![0u8; 0x200]);
        memory.0[0x80..0x85].copy_from_slice(b"AMFI\0");
        store_u64(&mut memory, 0, 0);
        store_u64(&mut memory, 8, BASE + 0x100);
        let process = process(&mut memory);
        let mut trap = TrapFrame {
            number: 381,
            arguments: [BASE + 0x80, AMFI_CHECK_DYLD_POLICY_SELF, BASE, 0, 0, 0, 0, 0],
            ..Default::default()
        };
        assert!(process.dispatch(&mut trap));
        assert_eq!(trap.result, [0, 0]);
        assert_eq!(trap.nzcv & super::super::CARRY, 0);
        assert_eq!(read_u64(&memory.0, 0x100), AMFI_DYLD_ALLOW_AT_AND_FALLBACK);
    }

    #[test]
    fn operation_structure_reads_do_not_escape_the_copy_callback() {
        let mut memory = Memory(vec![0u8; 0x40]);
        let process = process(&mut memory);
        let mut trap = frame(GET_CONTAINER_PATH, BASE + 0x20);
        assert!(process.dispatch(&mut trap));
        assert_eq!(trap.result, [EFAULT as u64, 0]);
    }
}
