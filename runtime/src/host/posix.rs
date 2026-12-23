//! Reusable POSIX host callbacks for `harmonios_runtime::darwin::Process`.
//!
//! Desktop backends and any future Rust-side HarmonyOS host can install these
//! callbacks directly instead of re-implementing file I/O, stat translation,
//! VM mapping, clocks, and errno mapping per host.

use crate::darwin::{
    hm_process_set_clock, hm_process_set_directory_reader, hm_process_set_file_io,
    hm_process_set_file_mutation, hm_process_set_file_readlink, hm_process_set_file_stat,
    hm_process_set_file_truncate, hm_process_set_files, hm_process_set_map_file,
    hm_process_set_vm_deallocate, hm_process_set_vm_map, hm_process_set_vm_reallocate, Process,
};
use crate::host::{darwin_errno, darwin_error, fill_darwin_stat, host_protection};
use std::ffi::c_void;
use std::fs::OpenOptions;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

/// Install the standard POSIX host callbacks (clock, files, file I/O,
/// mutations, readlink, truncate, directory reading, lstat/fstat, anonymous
/// `vm_map` / `vm_reallocate` / `vm_deallocate`, and `map_file`).
///
/// # Safety
/// `process` must be a valid live pointer from `hm_process_create`.
pub unsafe fn install_posix_callbacks(process: *mut Process) {
    unsafe {
        hm_process_set_clock(process, Some(clock));
        hm_process_set_files(process, Some(open), Some(close), Some(duplicate));
        hm_process_set_file_io(process, Some(read), Some(seek));
        hm_process_set_file_mutation(process, Some(write), Some(mutate), Some(sync));
        hm_process_set_file_readlink(process, Some(readlink));
        hm_process_set_file_truncate(process, Some(truncate));
        hm_process_set_directory_reader(process, Some(read_directory));
        hm_process_set_file_stat(process, Some(stat));
        hm_process_set_vm_map(process, Some(vm_map));
        hm_process_set_map_file(process, Some(map_file));
        hm_process_set_vm_reallocate(process, Some(vm_reallocate));
        hm_process_set_vm_deallocate(process, Some(vm_deallocate));
    }
}

/// Fill `target` with cryptographically secure random bytes.
///
/// # Safety
/// `target` must be valid for writes of `size` bytes.
pub unsafe fn fill_entropy(target: *mut u8, size: usize) -> u32 {
    if size == 0 {
        return 0;
    }
    #[cfg(target_vendor = "apple")]
    {
        unsafe { libc::arc4random_buf(target as *mut c_void, size) };
        0
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        let mut written = 0usize;
        while written < size {
            let result =
                unsafe { libc::getrandom(target.add(written) as *mut c_void, size - written, 0) };
            if result < 0 {
                let err = std::io::Error::last_os_error();
                if err.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                return darwin_error(&err);
            }
            written += result as usize;
        }
        0
    }
}

pub unsafe extern "C" fn clock(_context: *const c_void, kind: u32, out: *mut u64) -> u32 {
    if out.is_null() {
        return 14;
    }
    let id = if kind == 2 {
        libc::CLOCK_REALTIME
    } else {
        libc::CLOCK_MONOTONIC
    };
    let mut value: libc::timespec = unsafe { std::mem::zeroed() };
    if unsafe { libc::clock_gettime(id, &mut value) } != 0 {
        return 5;
    }
    unsafe { out.write(value.tv_sec as u64 * 1_000_000_000 + value.tv_nsec as u64) };
    0
}

pub unsafe extern "C" fn open(
    _context: *const c_void,
    parent: i32,
    path: *const u8,
    length: usize,
    flags: u32,
    mode: u32,
    descriptor: *mut i32,
) -> u32 {
    if path.is_null() || descriptor.is_null() || length == 0 || length >= 1024 {
        return 22;
    }
    let bytes = unsafe { std::slice::from_raw_parts(path, length) };
    if bytes.contains(&0) {
        return 22;
    }
    let text = String::from_utf8_lossy(bytes).into_owned();
    let mut options = OpenOptions::new();
    match flags & 3 {
        0 => {
            options.read(true);
        }
        1 => {
            options.write(true);
        }
        2 => {
            options.read(true).write(true);
        }
        _ => return 22,
    }
    if flags & 0x0200 != 0 {
        options.create(true);
    }
    if flags & 0x0400 != 0 {
        options.truncate(true);
    }
    if flags & 0x0004 != 0 {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let _ = (parent, mode);
    match options.open(Path::new(&text)) {
        Ok(file) => {
            let fd = file.as_raw_fd();
            std::mem::forget(file);
            unsafe { descriptor.write(fd) };
            0
        }
        Err(error) => darwin_error(&error),
    }
}

pub unsafe extern "C" fn close(_context: *const c_void, descriptor: i32) -> u32 {
    if unsafe { libc::close(descriptor) } == 0 {
        0
    } else {
        darwin_errno()
    }
}

pub unsafe extern "C" fn duplicate(
    _context: *const c_void,
    descriptor: i32,
    output: *mut i32,
) -> u32 {
    if output.is_null() {
        return 22;
    }
    let copy = unsafe { libc::dup(descriptor) };
    if copy < 0 {
        return darwin_errno();
    }
    unsafe { output.write(copy) };
    0
}

pub unsafe extern "C" fn read(
    _context: *const c_void,
    descriptor: i32,
    output: *mut u8,
    size: usize,
    offset: i64,
    count: *mut usize,
) -> u32 {
    if count.is_null() || (output.is_null() && size != 0) {
        return 22;
    }
    let result = unsafe {
        if offset < 0 {
            libc::read(descriptor, output as *mut c_void, size)
        } else {
            libc::pread(descriptor, output as *mut c_void, size, offset)
        }
    };
    if result < 0 {
        return darwin_errno();
    }
    unsafe { count.write(result as usize) };
    0
}

pub unsafe extern "C" fn write(
    _context: *const c_void,
    descriptor: i32,
    input: *const u8,
    size: usize,
    offset: i64,
    count: *mut usize,
) -> u32 {
    if count.is_null() || (input.is_null() && size != 0) {
        return 22;
    }
    let result = unsafe {
        if offset < 0 {
            libc::write(descriptor, input as *const c_void, size)
        } else {
            libc::pwrite(descriptor, input as *const c_void, size, offset)
        }
    };
    if result < 0 {
        return darwin_errno();
    }
    unsafe { count.write(result as usize) };
    0
}

pub unsafe extern "C" fn seek(
    _context: *const c_void,
    descriptor: i32,
    offset: i64,
    whence: u32,
    out: *mut i64,
) -> u32 {
    if out.is_null() {
        return 22;
    }
    let result = unsafe { libc::lseek(descriptor, offset, whence as i32) };
    if result < 0 {
        return darwin_errno();
    }
    unsafe { out.write(result) };
    0
}

pub unsafe extern "C" fn sync(_context: *const c_void, descriptor: i32) -> u32 {
    if unsafe { libc::fsync(descriptor) } == 0 {
        0
    } else {
        darwin_errno()
    }
}

pub unsafe extern "C" fn truncate(
    _context: *const c_void,
    descriptor: i32,
    length: u64,
) -> u32 {
    if unsafe { libc::ftruncate(descriptor, length as libc::off_t) } == 0 {
        0
    } else {
        darwin_errno()
    }
}

pub unsafe extern "C" fn readlink(
    _context: *const c_void,
    path: *const u8,
    length: usize,
    output: *mut u8,
    output_size: usize,
    count: *mut usize,
) -> u32 {
    if path.is_null() || count.is_null() || (output.is_null() && output_size != 0) {
        return 14;
    }
    if length == 0 || length >= 1024 {
        return 22;
    }
    let bytes = unsafe { std::slice::from_raw_parts(path, length) };
    if bytes.contains(&0) {
        return 22;
    }
    let Ok(c_path) = std::ffi::CString::new(bytes) else {
        return 22;
    };
    let result = unsafe { libc::readlink(c_path.as_ptr(), output as *mut libc::c_char, output_size) };
    if result < 0 {
        return darwin_errno();
    }
    unsafe { count.write(result as usize) };
    0
}

#[cfg(target_os = "macos")]
extern "C" {
    fn __getdirentries64(
        fd: libc::c_int,
        buf: *mut libc::c_char,
        nbytes: libc::size_t,
        basep: *mut libc::off_t,
    ) -> libc::ssize_t;
}

pub unsafe extern "C" fn read_directory(
    _context: *const c_void,
    descriptor: i32,
    output: *mut u8,
    size: usize,
    count: *mut usize,
    position: *mut i64,
) -> u32 {
    if count.is_null() || position.is_null() || (output.is_null() && size != 0) {
        return 14;
    }
    if size < 32 {
        return 22;
    }
    let mut info: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(descriptor, &mut info) } != 0 {
        return darwin_errno();
    }
    if (info.st_mode & libc::S_IFMT) != libc::S_IFDIR {
        return 20; // ENOTDIR
    }
    #[cfg(target_os = "macos")]
    {
        let mut base: libc::off_t = 0;
        let result = unsafe {
            __getdirentries64(descriptor, output as *mut libc::c_char, size, &mut base)
        };
        if result < 0 {
            return darwin_errno();
        }
        unsafe {
            count.write(result as usize);
            position.write(base as i64);
        }
        0
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (descriptor, output, size, count, position);
        45 // ENOTSUP
    }
}

pub unsafe extern "C" fn mutate(
    _context: *const c_void,
    operation: u32,
    from: *const u8,
    from_size: usize,
    to: *const u8,
    to_size: usize,
    argument: u32,
) -> u32 {
    let path = |pointer: *const u8, size: usize| -> Option<PathBuf> {
        if size == 0 || size >= 1024 || pointer.is_null() {
            return None;
        }
        let bytes = unsafe { std::slice::from_raw_parts(pointer, size) };
        if bytes.contains(&0) {
            return None;
        }
        Some(PathBuf::from(String::from_utf8_lossy(bytes).into_owned()))
    };
    let Some(source) = path(from, from_size) else {
        return 22;
    };
    let _ = argument;
    match operation {
        10 => std::fs::remove_file(&source).map_or_else(|e| darwin_error(&e), |()| 0),
        128 => {
            let Some(destination) = path(to, to_size) else {
                return 22;
            };
            std::fs::rename(&source, &destination).map_or_else(|e| darwin_error(&e), |()| 0)
        }
        136 => std::fs::create_dir(&source).map_or_else(|e| darwin_error(&e), |()| 0),
        _ => 45,
    }
}

pub unsafe extern "C" fn stat(
    _context: *const c_void,
    parent: i32,
    path: *const u8,
    length: usize,
    flags: u32,
    output: *mut u8,
    output_size: usize,
) -> u32 {
    if output.is_null() || output_size < 144 {
        return 14;
    }
    if flags != 0 {
        return 22;
    }
    if length == 0 || path.is_null() {
        if parent < 0 {
            return 9;
        }
        let mut info: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(parent, &mut info) } != 0 {
            return darwin_errno();
        }
        unsafe { fill_darwin_stat(&info, output) };
        return 0;
    }
    if length >= 1024 {
        return 63;
    }
    let bytes = unsafe { std::slice::from_raw_parts(path, length) };
    if bytes.contains(&0) {
        return 22;
    }
    let text = String::from_utf8_lossy(bytes).into_owned();
    let Ok(c_path) = std::ffi::CString::new(text) else {
        return 22;
    };
    let mut info: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::lstat(c_path.as_ptr(), &mut info) } != 0 {
        return darwin_errno();
    }
    unsafe { fill_darwin_stat(&info, output) };
    0
}

pub unsafe extern "C" fn vm_map(
    _context: *const c_void,
    address: *mut u64,
    size: u64,
    mask: u64,
    flags: u32,
    protection: u32,
) -> u32 {
    if address.is_null() || size == 0 {
        return 22;
    }
    let _ = mask;
    let mut options = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS;
    // Darwin vm_flags: VM_FLAGS_FIXED = 0, VM_FLAGS_ANYWHERE = 1.
    // Only apply MAP_FIXED when the caller explicitly requested a fixed address.
    if unsafe { *address } != 0 && (flags & 1) == 0 {
        options |= libc::MAP_FIXED;
    }
    let result = unsafe {
        libc::mmap(
            *address as *mut c_void,
            size as usize,
            host_protection(protection),
            options,
            -1,
            0,
        )
    };
    if result == libc::MAP_FAILED {
        return darwin_errno();
    }
    unsafe { address.write(result as u64) };
    0
}

pub unsafe extern "C" fn map_file(
    _context: *const c_void,
    address: *mut u64,
    size: u64,
    protection: u32,
    flags: u32,
    fd: i32,
    offset: u64,
) -> u32 {
    if address.is_null() || size == 0 || fd < 0 {
        return 22;
    }
    let mut options = if flags & 0x0001 != 0 {
        libc::MAP_SHARED
    } else {
        libc::MAP_PRIVATE
    };
    if unsafe { *address } != 0 && flags & 0x0010 != 0 {
        options |= libc::MAP_FIXED;
    }
    let result = unsafe {
        libc::mmap(
            *address as *mut c_void,
            size as usize,
            host_protection(protection),
            options,
            fd,
            offset as libc::off_t,
        )
    };
    if result == libc::MAP_FAILED {
        return darwin_errno();
    }
    unsafe { address.write(result as u64) };
    0
}

pub unsafe extern "C" fn vm_reallocate(
    _context: *const c_void,
    old_address: u64,
    old_size: u64,
    new_address: *mut u64,
    new_size: u64,
    _mask: u64,
    flags: u32,
    protection: u32,
) -> u32 {
    if new_address.is_null() || new_size == 0 {
        return 22;
    }
    let mut target = unsafe { *new_address };
    let err = unsafe { vm_map(std::ptr::null(), &mut target, new_size, 0, flags, protection) };
    if err != 0 {
        return err;
    }
    let copy_len = old_size.min(new_size) as usize;
    if old_address != 0 && copy_len > 0 {
        unsafe {
            std::ptr::copy_nonoverlapping(old_address as *const u8, target as *mut u8, copy_len);
        }
    }
    if old_address != 0 && old_size > 0 {
        let _ = unsafe { libc::munmap(old_address as *mut c_void, old_size as usize) };
    }
    unsafe { new_address.write(target) };
    0
}

pub unsafe extern "C" fn vm_deallocate(_context: *const c_void, address: u64, size: u64) -> u32 {
    if unsafe { libc::munmap(address as *mut c_void, size as usize) } == 0 {
        0
    } else {
        darwin_errno()
    }
}
