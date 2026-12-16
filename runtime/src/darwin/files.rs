//! BSD file metadata calls resolve through the same guest-owned descriptor
//! table as open/close. Paths are composed from registered virtual paths and
//! the native layer confines their canonical targets to the extracted sysroot.
use super::vpm_proc;
use super::{Process, TrapFrame};
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};

const STAT64_SIZE: usize = 144;
const MAX_PATH: usize = 1024;
const AT_FDCWD: i32 = -2;
const EFAULT: u32 = 14;
const EINVAL: u32 = 22;
const ENOENT: u32 = 2;
const EBADF: u32 = 9;
const ENAMETOOLONG: u32 = 63;

pub(super) fn read_path(
    process: &Process,
    address: u64,
    path: &mut [u8; MAX_PATH],
) -> Result<usize, u32> {
    if address == 0 {
        return Err(EFAULT);
    }
    let len = Process::copy_in_cstr(process, address, path)?;
    if len == 0 {
        Err(ENOENT)
    } else {
        Ok(len)
    }
}

pub(super) fn rooted_relative_path(
    process: &Process,
    descriptor: u32,
    path: &[u8],
) -> Result<([u8; MAX_PATH], usize), u32> {
    let mut parent = [0u8; MAX_PATH];
    let parent_size = process.files.path(descriptor, &mut parent).ok_or(EBADF)?;
    let mut slash = parent_size - 1;
    if slash == 0 || parent[slash - 1] != b'/' {
        parent[slash] = b'/';
        slash += 1;
    }
    let size = slash
        .checked_add(path.len())
        .filter(|size| *size < MAX_PATH)
        .ok_or(ENAMETOOLONG)?;
    parent[slash..size].copy_from_slice(path);
    Ok((parent, size))
}

pub(super) fn fstatat_path(
    process: &Process,
    descriptor: i32,
    path: &[u8],
) -> Result<([u8; MAX_PATH], usize), u32> {
    if path.first() == Some(&b'/') {
        if path.len() >= MAX_PATH {
            return Err(ENAMETOOLONG);
        }
        let mut rooted = [0u8; MAX_PATH];
        rooted[..path.len()].copy_from_slice(path);
        return Ok((rooted, path.len()));
    }
    if descriptor == AT_FDCWD {
        if super::vpm_proc::is_simulator_mode() {
            let cwd = super::vpm_proc::cwd_of(process.pid);
            let base = cwd.trim_end_matches('/');
            let size = base
                .len()
                .checked_add(1 + path.len())
                .filter(|size| *size < MAX_PATH)
                .ok_or(ENAMETOOLONG)?;
            let mut rooted = [0u8; MAX_PATH];
            rooted[..base.len()].copy_from_slice(base.as_bytes());
            rooted[base.len()] = b'/';
            rooted[base.len() + 1..size].copy_from_slice(path);
            return Ok((rooted, size));
        }
        let size = path
            .len()
            .checked_add(1)
            .filter(|size| *size < MAX_PATH)
            .ok_or(ENAMETOOLONG)?;
        let mut rooted = [0u8; MAX_PATH];
        rooted[0] = b'/';
        rooted[1..size].copy_from_slice(path);
        return Ok((rooted, size));
    }
    if descriptor < 0 {
        return Err(EBADF);
    }
    rooted_relative_path(process, descriptor as u32, path)
}

pub(super) fn stat(process: &Process, frame: &TrapFrame, number: i32) -> Option<u32> {
    let callback = process.file_stat?;
    let copy_out = process.copy_out?;
    let (parent, path, flags, output) = match number {
        // Confined native lookup rejects symlinks; in full simulator mode,
        // lstat* variants pass flags=1 (AT_SYMLINK_NOFOLLOW) to the chroot VFS.
        188 | 190 | 279 | 280 | 338 | 340 | 341 | 342 => {
            let mut path = [0u8; MAX_PATH];
            let mut size = match read_path(process, frame.arguments[0], &mut path) {
                Ok(size) => size,
                Err(error) => return Some(error),
            };
            if super::vpm_proc::is_simulator_mode() && path[0] != b'/' {
                match fstatat_path(process, AT_FDCWD, &path[..size]) {
                    Ok((resolved, rsize)) => {
                        path = resolved;
                        size = rsize;
                    }
                    Err(error) => return Some(error),
                }
            }
            let stat_flags = if super::vpm_proc::is_simulator_mode()
                && matches!(number, 190 | 280 | 340 | 342)
            {
                1
            } else {
                0
            };
            (-1, Some((path, size)), stat_flags, frame.arguments[1])
        }
        189 | 281 | 339 | 343 => {
            let guest = match u32::try_from(frame.arguments[0]) {
                Ok(guest) => guest,
                Err(_) => return Some(EBADF),
            };
            let parent = match process.files.host(guest) {
                Some(parent) => parent,
                None => return Some(EBADF),
            };
            (parent, None, 0, frame.arguments[1])
        }
        469 | 470 => {
            let flags = frame.arguments[3];
            // The data backend already opens every path component with
            // O_NOFOLLOW. Both Darwin no-follow variants are satisfied for
            // the regular files and directories exposed by that mount.
            let sim_mode = super::vpm_proc::is_simulator_mode();
            let supported = if process.file_mutate.is_some() || sim_mode {
                0x820
            } else {
                0
            };
            if flags & !supported != 0 {
                return Some(EINVAL);
            }
            let mut path = [0u8; MAX_PATH];
            let size = match read_path(process, frame.arguments[1], &mut path) {
                Ok(size) => size,
                Err(error) => return Some(error),
            };
            let stat_flags = if sim_mode && (flags & 0x820) != 0 { 1 } else { 0 };
            match fstatat_path(process, frame.arguments[0] as i32, &path[..size]) {
                Ok((path, size)) => (-1, Some((path, size)), stat_flags, frame.arguments[2]),
                Err(error) => return Some(error),
            }
        }
        _ => return None,
    };
    let mut bytes = [0u8; STAT64_SIZE];
    if let Some((ref p, size)) = path {
        if super::pty::stat_tty_path(process, &p[..size], &mut bytes) {
            let error =
                unsafe { copy_out(process.host_context, output, bytes.as_ptr(), bytes.len()) };
            return Some(if error == 0 { 0 } else { EFAULT });
        }
    } else if matches!(number, 189 | 281 | 339 | 343) {
        if let Ok(guest) = u32::try_from(frame.arguments[0]) {
            if super::pty::stat_tty_fd(process, guest, &mut bytes) {
                let error =
                    unsafe { copy_out(process.host_context, output, bytes.as_ptr(), bytes.len()) };
                return Some(if error == 0 { 0 } else { EFAULT });
            }
        }
    }
    let (path_pointer, path_length) = path
        .as_ref()
        .map_or((std::ptr::null(), 0), |(path, size)| (path.as_ptr(), *size));
    let error = unsafe {
        callback(
            process.host_context,
            parent,
            path_pointer,
            path_length,
            flags,
            bytes.as_mut_ptr(),
            bytes.len(),
        )
    };
    if error != 0 {
        return Some(error);
    }
    if vpm_proc::is_simulator_mode() {
        let mut fd_path_buf = [0u8; MAX_PATH];
        let guest_path_slice: Option<&[u8]> = if let Some((ref p, size)) = path {
            Some(&p[..size])
        } else if matches!(number, 189 | 281 | 339 | 343) {
            u32::try_from(frame.arguments[0])
                .ok()
                .and_then(|g| process.files.path(g, &mut fd_path_buf))
                .map(|n| &fd_path_buf[..n.saturating_sub(1)])
        } else {
            None
        };
        if let Some(gp) = guest_path_slice {
            let gp_str = String::from_utf8_lossy(gp);
            let mnt = vpm_proc::mount_for_guest_path(&gp_str);
            bytes[0..4].copy_from_slice(&(mnt.fsid as u32).to_le_bytes());
            let trimmed = gp_str.trim_end_matches('/');
            let is_vol_root = trimmed.is_empty() || trimmed == mnt.on || trimmed == "/var";
            if is_vol_root {
                bytes[8..16].copy_from_slice(&2u64.to_le_bytes());
            }
        }
    }
    let error = unsafe { copy_out(process.host_context, output, bytes.as_ptr(), bytes.len()) };
    if error != 0 {
        return Some(EFAULT);
    }
    if matches!(number, 279 | 280 | 281 | 341 | 342 | 343) && frame.arguments[3] != 0 {
        // Extended stat variants take (..., void *xsecurity, size_t *xsecurity_size).
        // Report 0 bytes of ACL/security metadata so copyfile() proceeds cleanly.
        let zero = 0u64.to_le_bytes();
        let sec_err =
            unsafe { copy_out(process.host_context, frame.arguments[3], zero.as_ptr(), zero.len()) };
        if sec_err != 0 {
            return Some(EFAULT);
        }
    }
    Some(0)
}

fn check_path_access(
    process: &Process,
    path: &[u8],
    path_len: usize,
    mode: u64,
    access_stat_flags: u32,
) -> Option<u32> {
    let callback = process.file_stat?;
    if super::pty::is_ptmx_path(&path[..path_len])
        || super::pty::is_slave_tty_path(&path[..path_len])
    {
        return Some(0);
    }
    let mut metadata = [0u8; STAT64_SIZE];
    let error = unsafe {
        callback(
            process.host_context,
            -1,
            path.as_ptr(),
            path_len,
            access_stat_flags,
            metadata.as_mut_ptr(),
            metadata.len(),
        )
    };
    if error != 0 {
        return Some(error);
    }
    if mode & 2 != 0 {
        let Some(mutate) = process.file_mutate else {
            return Some(13);
        };
        let error = unsafe {
            mutate(
                process.host_context,
                33,
                path.as_ptr(),
                path_len,
                std::ptr::null(),
                0,
                0,
            )
        };
        if error != 0 {
            return Some(error);
        }
    }
    let permissions = u16::from_le_bytes(metadata[4..6].try_into().unwrap());
    if mode & 1 != 0 && permissions & 0o111 == 0 {
        return Some(13);
    }
    Some(0)
}

pub(super) fn access(process: &Process, frame: &TrapFrame, number: i32) -> Option<u32> {
    let _ = process.file_stat?;
    let (address, mode) = match number {
        33 => (frame.arguments[0], frame.arguments[1]),
        466 => {
            // Darwin AT_EACCESS | AT_SYMLINK_NOFOLLOW. The confined mount
            // already checks host effective credentials and rejects symlinks.
            if frame.arguments[3] & !0x30 != 0 {
                return Some(EINVAL);
            }
            (frame.arguments[1], frame.arguments[2])
        }
        _ => return None,
    };
    if mode & !7 != 0 {
        return Some(EINVAL);
    }
    let mut path = [0u8; MAX_PATH];
    let size = match read_path(process, address, &mut path) {
        Ok(size) => size,
        Err(error) => return Some(error),
    };
    let (path, size) = if number == 466 {
        match fstatat_path(process, frame.arguments[0] as i32, &path[..size]) {
            Ok(resolved) => resolved,
            Err(error) => return Some(error),
        }
    } else {
        (path, size)
    };
    let access_stat_flags = if number == 466
        && super::vpm_proc::is_simulator_mode()
        && (frame.arguments[3] & 0x20) != 0
    {
        1
    } else {
        0
    };
    check_path_access(process, &path, size, mode, access_stat_flags)
}

pub(super) fn access_extended(process: &Process, frame: &TrapFrame) -> Option<u32> {
    let copy_in = process.copy_in?;
    let _ = process.file_stat?;
    let entries_ptr = frame.arguments[0];
    let size = usize::try_from(frame.arguments[1]).ok()?;
    let results_ptr = frame.arguments[2];
    if entries_ptr == 0 || !(16..=64 * 1024).contains(&size) {
        return Some(EINVAL);
    }
    let mut buf = vec![0u8; size];
    let copy_err = unsafe { copy_in(process.host_context, entries_ptr, buf.as_mut_ptr(), size) };
    if copy_err != 0 {
        return Some(EFAULT);
    }
    let first = u32::from_le_bytes(buf[0..4].try_into().ok()?) as usize;
    if first < 16 || !first.is_multiple_of(16) || first > size {
        return Some(EINVAL);
    }
    let count = first / 16;
    let mut results = vec![0u8; count * 4];
    let mut last_off: Option<usize> = None;
    let mut path_buf = [0u8; MAX_PATH];

    for i in 0..count {
        let base = i * 16;
        let off = u32::from_le_bytes(buf[base..base + 4].try_into().ok()?) as usize;
        let flags = i32::from_le_bytes(buf[base + 4..base + 8].try_into().ok()?);
        if off != 0 {
            last_off = Some(off);
        }
        let err = match last_off {
            Some(str_off) if str_off >= first && str_off < buf.len() => {
                let tail = &buf[str_off..];
                if let Some(nul) = tail.iter().position(|&b| b == 0) {
                    if nul == 0 {
                        ENOENT
                    } else if nul >= MAX_PATH {
                        ENAMETOOLONG
                    } else {
                        path_buf[..nul].copy_from_slice(&tail[..nul]);
                        path_buf[nul] = 0;
                        let mut mode = 0u64;
                        if (flags & ((1 << 9) | 4)) != 0 {
                            mode |= 4;
                        }
                        if (flags & ((1 << 11) | 1)) != 0 {
                            mode |= 1;
                        }
                        if (flags & ((0x1ff400 | 2) & !(1 << 11))) != 0 {
                            mode |= 2;
                        }
                        check_path_access(process, &path_buf, nul, mode, 0).unwrap_or(EINVAL)
                    }
                } else {
                    EINVAL
                }
            }
            _ => EINVAL,
        };
        results[i * 4..i * 4 + 4].copy_from_slice(&(err as i32).to_le_bytes());
    }

    if results_ptr != 0 {
        let copy_out = process.copy_out?;
        let out_err = unsafe {
            copy_out(
                process.host_context,
                results_ptr,
                results.as_ptr(),
                results.len(),
            )
        };
        if out_err != 0 {
            return Some(EFAULT);
        }
    }
    Some(0)
}

const MAX_INODE_CACHE_ENTRIES: usize = 4096;

#[derive(Default)]
struct InodePathCache {
    entries: HashMap<(i32, u64), String>,
    order: VecDeque<(i32, u64)>,
}

fn inode_path_cache() -> &'static Mutex<InodePathCache> {
    static CACHE: OnceLock<Mutex<InodePathCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(InodePathCache::default()))
}

pub(crate) fn record_inode_path(fsid: i32, ino: u64, guest_path: &str) {
    if !guest_path.starts_with('/') || ino <= 2 {
        return;
    }
    let trimmed = if guest_path.len() > 1 {
        guest_path.trim_end_matches('/')
    } else {
        guest_path
    };
    if trimmed.is_empty() || trimmed.len() >= MAX_PATH {
        return;
    }
    let Ok(mut cache) = inode_path_cache().lock() else {
        return;
    };
    let key = (fsid, ino);
    if let Some(existing) = cache.entries.get_mut(&key) {
        if existing != trimmed {
            *existing = trimmed.to_string();
        }
        return;
    }
    if cache.entries.len() >= MAX_INODE_CACHE_ENTRIES {
        while let Some(evict_key) = cache.order.pop_front() {
            if cache.entries.remove(&evict_key).is_some() {
                break;
            }
        }
    }
    cache.entries.insert(key, trimmed.to_string());
    cache.order.push_back(key);
}

pub(crate) fn lookup_inode_path(fsid: i32, ino: u64) -> Option<String> {
    if ino == 2 {
        if let Some(m) = vpm_proc::IOS_MOUNTS.iter().find(|m| m.fsid == fsid) {
            return Some(m.on.to_string());
        }
    }
    inode_path_cache()
        .lock()
        .ok()
        .and_then(|cache| cache.entries.get(&(fsid, ino)).cloned())
}

fn resolve_parent_inode(process: &Process, fsid: i32, trimmed: &[u8]) -> u64 {
    let parent = match trimmed.iter().rposition(|&b| b == b'/') {
        Some(0) => b"/" as &[u8],
        Some(pos) => &trimmed[..pos],
        None => return 2,
    };
    if parent == b"/"
        || parent == b"/private/var"
        || parent == b"/var"
        || parent == b"/private/preboot"
        || parent == b"/System/Cryptexes/OS"
    {
        return 2;
    }
    let Some(stat) = process.file_stat else {
        return 2;
    };
    let mut parent_meta = [0u8; STAT64_SIZE];
    let err = unsafe {
        stat(
            process.host_context,
            -1,
            parent.as_ptr(),
            parent.len(),
            0,
            parent_meta.as_mut_ptr(),
            parent_meta.len(),
        )
    };
    if err == 0 {
        let p_ino = u64::from_le_bytes(parent_meta[8..16].try_into().unwrap());
        if p_ino > 2 {
            if let Ok(parent_str) = std::str::from_utf8(parent) {
                record_inode_path(fsid, p_ino, parent_str);
            }
        }
        if p_ino != 0 {
            return p_ino;
        }
    }
    2
}

type BulkDirMap = HashMap<(u32, i32), VecDeque<Vec<u8>>>;

fn bulk_dir_cache() -> &'static Mutex<BulkDirMap> {
    static CACHE: OnceLock<Mutex<BulkDirMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn on_close_host_fd(pid: u32, host_fd: i32) {
    if let Ok(mut map) = bulk_dir_cache().lock() {
        map.remove(&(pid, host_fd));
    }
}

pub(super) fn cleanup_process(pid: u32) {
    if let Ok(mut map) = bulk_dir_cache().lock() {
        map.retain(|&(p, _), _| p != pid);
    }
}

/// Pack a single XNU `getattrlist` / `getattrlistbulk` record for `guest_path` + `metadata`
/// into `out`, returning the unpadded byte length (with `out[..4]` set to `used as u32`).
/// Returns `Err(errno)` if unsupported attributes are requested without `ATTR_CMN_RETURNED_ATTRS`
/// or if `out` is too small.
fn pack_attrlist_record(
    process: &Process,
    guest_path: &[u8],
    metadata: &[u8; STAT64_SIZE],
    list: &[u8; 24],
    flags: u64,
    is_bulk: bool,
    out: &mut [u8],
) -> Result<usize, u32> {
    if u16::from_le_bytes(list[..2].try_into().unwrap()) != 5 {
        return Err(EINVAL);
    }
    let sim = vpm_proc::is_simulator_mode() || is_bulk;
    let in_data_home = [
        crate::bootstrap::GUEST_DATA_HOME.as_bytes(),
        b"/var/mobile",
        b"/private/var/mobile",
        b"/var/jb",
        b"/private/var/jb",
    ]
    .iter()
    .any(|prefix| {
        guest_path
            .strip_prefix(*prefix)
            .is_some_and(|relative| relative.is_empty() || relative[0] == b'/')
    });

    const RETURNED_ATTRS: u32 = 0x8000_0000;
    const NAME: u32 = 0x0000_0001;
    const DEVID: u32 = 0x0000_0002;
    const FSID: u32 = 0x0000_0004;
    const OBJECT_TYPE: u32 = 0x0000_0008;
    const OBJTAG: u32 = 0x0000_0010;
    const OBJID: u32 = 0x0000_0020;
    const OBJPERMANENTID: u32 = 0x0000_0040;
    const PAROBJID: u32 = 0x0000_0080;
    const SCRIPT: u32 = 0x0000_0100;
    const CRTIME: u32 = 0x0000_0200;
    const MODTIME: u32 = 0x0000_0400;
    const CHGTIME: u32 = 0x0000_0800;
    const ACCTIME: u32 = 0x0000_1000;
    const BKUPTIME: u32 = 0x0000_2000;
    const FNDRINFO: u32 = 0x0000_4000;
    const OWNER: u32 = 0x0000_8000;
    const GROUP: u32 = 0x0001_0000;
    const ACCESS_MASK: u32 = 0x0002_0000;
    const FILE_FLAGS: u32 = 0x0004_0000;
    const GEN_COUNT: u32 = 0x0008_0000;
    const DOCUMENT_ID: u32 = 0x0010_0000;
    const USERACCESS: u32 = 0x0020_0000;
    const EXTENDED_SECURITY: u32 = 0x0040_0000;
    const UUID: u32 = 0x0080_0000;
    const GRPUUID: u32 = 0x0100_0000;
    const FILE_ID: u32 = 0x0200_0000;
    const PARENT_ID: u32 = 0x0400_0000;
    const FULL_PATH: u32 = 0x0800_0000;
    const ADDEDTIME: u32 = 0x1000_0000;
    const CMN_ERROR: u32 = 0x2000_0000;
    const DATA_PROTECT_FLAGS: u32 = 0x4000_0000;

    const DIR_LINKCOUNT: u32 = 0x0000_0001;
    const DIR_ENTRYCOUNT: u32 = 0x0000_0002;
    const DIR_MOUNTSTATUS: u32 = 0x0000_0004;
    const DIR_ALLOCSIZE: u32 = 0x0000_0008;
    const DIR_IOBLOCKSIZE: u32 = 0x0000_0010;
    const DIR_DATALENGTH: u32 = 0x0000_0020;

    const LINK_COUNT: u32 = 0x0000_0001;
    const FILE_TOTALSIZE: u32 = 0x0000_0002;
    const FILE_ALLOCSIZE: u32 = 0x0000_0004;
    const FILE_IOBLOCKSIZE: u32 = 0x0000_0008;
    const FILE_CLUMPSIZE: u32 = 0x0000_0010;
    const FILE_DEVTYPE: u32 = 0x0000_0020;
    const FILE_FORKCOUNT: u32 = 0x0000_0040;
    const FILE_FORKLIST: u32 = 0x0000_0080;
    const FILE_DATALENGTH: u32 = 0x0000_0200;
    const FILE_DATAALLOCSIZE: u32 = 0x0000_0400;
    const FILE_RSRCLENGTH: u32 = 0x0000_1000;
    const FILE_RSRCALLOCSIZE: u32 = 0x0000_2000;

    const LEGACY_CMN: u32 = RETURNED_ATTRS
        | NAME
        | FSID
        | OBJECT_TYPE
        | CRTIME
        | MODTIME
        | CHGTIME
        | ACCTIME
        | OWNER
        | GROUP
        | ACCESS_MASK
        | FILE_FLAGS
        | FILE_ID
        | FULL_PATH
        | ADDEDTIME
        | DATA_PROTECT_FLAGS;
    const SIM_CMN: u32 = 0xffff_ffff;
    const LEGACY_FILES: u32 =
        LINK_COUNT | FILE_TOTALSIZE | FILE_ALLOCSIZE | FILE_DATALENGTH | FILE_DATAALLOCSIZE;
    const SIM_FILES: u32 = LINK_COUNT
        | FILE_TOTALSIZE
        | FILE_ALLOCSIZE
        | FILE_IOBLOCKSIZE
        | FILE_CLUMPSIZE
        | FILE_DEVTYPE
        | FILE_FORKCOUNT
        | FILE_FORKLIST
        | FILE_DATALENGTH
        | FILE_DATAALLOCSIZE
        | FILE_RSRCLENGTH
        | FILE_RSRCALLOCSIZE;
    const SIM_DIR: u32 = DIR_LINKCOUNT
        | DIR_ENTRYCOUNT
        | DIR_MOUNTSTATUS
        | DIR_ALLOCSIZE
        | DIR_IOBLOCKSIZE
        | DIR_DATALENGTH;
    const VOL_SUPPORTED: u32 = 0x8000_0000 // ATTR_VOL_INFO
        | 0x4000_0000 // ATTR_VOL_ATTRIBUTES
        | 0x2000_0000 // ATTR_VOL_RESERVED_SIZE
        | 0x1000_0000 // ATTR_VOL_QUOTA_SIZE
        | 0x0080_0000 // ATTR_VOL_SPACEUSED
        | 0x0040_0000 // ATTR_VOL_OWNER
        | 0x0020_0000 // ATTR_VOL_FSSUBTYPE
        | 0x0010_0000 // ATTR_VOL_FSTYPENAME
        | 0x0008_0000 // ATTR_VOL_MOUNTEXTFLAGS
        | 0x0004_0000 // ATTR_VOL_UUID
        | 0x0002_0000 // ATTR_VOL_CAPABILITIES
        | 0x0001_0000 // ATTR_VOL_ENCODINGSUSED
        | 0x0000_8000 // ATTR_VOL_MOUNTEDDEVICE
        | 0x0000_4000 // ATTR_VOL_MOUNTFLAGS
        | 0x0000_2000 // ATTR_VOL_NAME
        | 0x0000_1000 // ATTR_VOL_MOUNTPOINT
        | 0x0000_0fff; // FSTYPE..MAXOBJCOUNT

    let requested = u32::from_le_bytes(list[4..8].try_into().unwrap());
    let vol_req = u32::from_le_bytes(list[8..12].try_into().unwrap());
    let dir_req = u32::from_le_bytes(list[12..16].try_into().unwrap());
    let files = u32::from_le_bytes(list[16..20].try_into().unwrap());
    let fork_req = u32::from_le_bytes(list[20..24].try_into().unwrap());

    let mode = u16::from_le_bytes(metadata[4..6].try_into().unwrap()) as u32;
    let file_type: u32 = match mode & 0o170000 {
        0o100000 => 1, // VREG
        0o040000 => 2, // VDIR
        0o060000 => 3, // VBLK
        0o020000 => 4, // VCHR
        0o120000 => 5, // VLNK
        0o140000 => 6, // VSOCK
        0o010000 => 7, // VFIFO
        _ => 0,
    };

    let cmn_mask = if sim { SIM_CMN } else { LEGACY_CMN };
    let file_mask = if sim { SIM_FILES } else { LEGACY_FILES };
    let dir_mask = if sim { SIM_DIR } else { DIR_LINKCOUNT };

    let mut returned = requested & cmn_mask;
    if is_bulk {
        returned |= RETURNED_ATTRS;
    }
    let returned_vol = if sim {
        vol_req & VOL_SUPPORTED & !0x8000_0000
    } else {
        0
    };
    let returned_dir = if file_type == 2 {
        dir_req & dir_mask
    } else {
        0
    };
    let returned_files = if file_type == 2 { 0 } else { files & file_mask };

    let foundation_path_query = flags == 0x2001
        && requested == (FULL_PATH | ACCESS_MASK | OBJECT_TYPE)
        && files == LINK_COUNT;
    let cfurl_resource_query = (flags & !0x827 == 0)
        && vol_req == 0
        && (returned & RETURNED_ATTRS != 0);

    if !sim
        && (((flags & !0x827 != 0) && !foundation_path_query && !cfurl_resource_query)
            || (vol_req != 0)
            || (returned & RETURNED_ATTRS == 0
                && (requested != returned
                    || files != returned_files
                    || dir_req != returned_dir
                    || fork_req != 0)))
    {
        return Err(45);
    }

    let path_str = String::from_utf8_lossy(guest_path);
    let mnt = vpm_proc::mount_for_guest_path(&path_str);
    let is_data_vol = path_str == "/private/var"
        || path_str.starts_with("/private/var/")
        || path_str == "/var"
        || path_str.starts_with("/var/");

    let mut used = 4usize;
    let has_returned = returned & RETURNED_ATTRS != 0;
    // XNU attr_pack_common: ATTR_CMN_ERROR comes right after attribute_set_t, out of bit
    // order, and is omitted when ATTR_CMN_RETURNED_ATTRS is requested without
    // FSOPT_PACK_INVAL_ATTRS (0x8) and there is no per-entry error.
    let error_packed = (returned & CMN_ERROR != 0) && (!has_returned || (flags & 0x8 != 0));
    let reported_cmn = if error_packed {
        returned
    } else {
        returned & !CMN_ERROR
    };

    let mut ref_fixups: [(usize, &[u8]); 8] = [(0, b""); 8];
    let mut ref_count = 0usize;
    let put_u32 = |buf: &mut [u8], off: &mut usize, val: u32| -> Result<(), u32> {
        if *off + 4 > buf.len() {
            return Err(34);
        }
        buf[*off..*off + 4].copy_from_slice(&val.to_le_bytes());
        *off += 4;
        Ok(())
    };
    let put_u64 = |buf: &mut [u8], off: &mut usize, val: u64| -> Result<(), u32> {
        if *off + 8 > buf.len() {
            return Err(34);
        }
        buf[*off..*off + 8].copy_from_slice(&val.to_le_bytes());
        *off += 8;
        Ok(())
    };
    let put_bytes = |buf: &mut [u8], off: &mut usize, src: &[u8]| -> Result<(), u32> {
        if *off + src.len() > buf.len() {
            return Err(34);
        }
        buf[*off..*off + src.len()].copy_from_slice(src);
        *off += src.len();
        Ok(())
    };

    if has_returned {
        put_u32(out, &mut used, reported_cmn)?;
        put_u32(out, &mut used, returned_vol)?;
        put_u32(out, &mut used, returned_dir)?;
        put_u32(out, &mut used, returned_files)?;
        put_u32(out, &mut used, 0)?;
    }
    if error_packed {
        put_u32(out, &mut used, 0)?;
    }

    let trimmed = match guest_path.iter().rposition(|&b| b != b'/') {
        Some(last) => &guest_path[..=last],
        None => b"/",
    };
    let leaf = match trimmed.iter().rposition(|&b| b == b'/') {
        Some(slash) if slash + 1 < trimmed.len() => &trimmed[slash + 1..],
        _ => trimmed,
    };

    let name_ref_off = if returned & NAME != 0 {
        let pos = used;
        put_u64(out, &mut used, 0)?;
        Some(pos)
    } else {
        None
    };
    if returned & DEVID != 0 {
        if sim {
            put_u32(out, &mut used, mnt.fsid as u32)?;
        } else {
            put_bytes(out, &mut used, &metadata[0..4])?;
        }
    }
    if returned & FSID != 0 {
        if sim {
            put_u32(out, &mut used, mnt.fsid as u32)?;
            put_u32(out, &mut used, 26)?; // VT_APFS
        } else {
            put_bytes(out, &mut used, &metadata[0..4])?;
            put_u32(out, &mut used, 0)?;
        }
    }
    if returned & OBJECT_TYPE != 0 {
        put_u32(out, &mut used, file_type)?;
    }
    if returned & OBJTAG != 0 {
        put_u32(out, &mut used, 29)?; // VT_APFS
    }
    let is_vol_root = trimmed == mnt.on.as_bytes() || trimmed == b"/var";
    let ino = if sim && is_vol_root {
        2u64
    } else {
        u64::from_le_bytes(metadata[8..16].try_into().unwrap())
    };
    if !is_vol_root && ino > 2 && trimmed.starts_with(b"/") {
        if let Ok(path_s) = std::str::from_utf8(trimmed) {
            record_inode_path(mnt.fsid, ino, path_s);
        }
    }
    let parent_ino: u64 = if is_vol_root {
        1
    } else if (returned & (PAROBJID | PARENT_ID)) != 0 {
        resolve_parent_inode(process, mnt.fsid, trimmed)
    } else {
        2
    };
    if returned & OBJID != 0 {
        put_u64(out, &mut used, ino)?;
    }
    if returned & OBJPERMANENTID != 0 {
        put_u64(out, &mut used, ino)?;
    }
    if returned & PAROBJID != 0 {
        put_u64(out, &mut used, parent_ino)?;
    }
    if returned & SCRIPT != 0 {
        put_u32(out, &mut used, 0)?;
    }
    if returned & CRTIME != 0 {
        put_bytes(out, &mut used, &metadata[80..96])?;
    }
    if returned & MODTIME != 0 {
        put_bytes(out, &mut used, &metadata[48..64])?;
    }
    if returned & CHGTIME != 0 {
        put_bytes(out, &mut used, &metadata[64..80])?;
    }
    if returned & ACCTIME != 0 {
        put_bytes(out, &mut used, &metadata[32..48])?;
    }
    if returned & BKUPTIME != 0 {
        put_bytes(out, &mut used, &[0u8; 16])?;
    }
    if returned & FNDRINFO != 0 {
        put_bytes(out, &mut used, &[0u8; 32])?;
    }
    let owner = if sim {
        u32::from_le_bytes(metadata[16..20].try_into().unwrap())
    } else if in_data_home {
        2000
    } else {
        0
    };
    let group = if sim {
        u32::from_le_bytes(metadata[20..24].try_into().unwrap())
    } else {
        owner
    };
    if returned & OWNER != 0 {
        put_u32(out, &mut used, owner)?;
    }
    if returned & GROUP != 0 {
        put_u32(out, &mut used, group)?;
    }
    if returned & ACCESS_MASK != 0 {
        let mask = if sim { mode & 0o177777 } else { mode & 0o7777 };
        put_u32(out, &mut used, mask)?;
    }
    if returned & FILE_FLAGS != 0 {
        put_u32(out, &mut used, 0)?;
    }
    if returned & GEN_COUNT != 0 {
        put_u32(out, &mut used, 0)?;
    }
    if returned & DOCUMENT_ID != 0 {
        put_u32(out, &mut used, 0)?;
    }
    if returned & USERACCESS != 0 {
        put_u32(out, &mut used, 7)?; // R|W|X
    }
    if returned & EXTENDED_SECURITY != 0 {
        put_u64(out, &mut used, 0)?; // empty attrreference_t
    }
    if returned & UUID != 0 {
        put_bytes(out, &mut used, &[0u8; 16])?;
    }
    if returned & GRPUUID != 0 {
        put_bytes(out, &mut used, &[0u8; 16])?;
    }
    if returned & FILE_ID != 0 {
        put_u64(out, &mut used, ino)?;
    }
    if returned & PARENT_ID != 0 {
        put_u64(out, &mut used, parent_ino)?;
    }
    let fullpath_ref_off = if returned & FULL_PATH != 0 {
        let pos = used;
        put_u64(out, &mut used, 0)?;
        Some(pos)
    } else {
        None
    };
    if returned & ADDEDTIME != 0 {
        put_bytes(out, &mut used, &metadata[64..80])?;
    }
    if returned & DATA_PROTECT_FLAGS != 0 {
        put_u32(out, &mut used, 4)?; // PROTECTION_CLASS_D
    }

    // Volume attributes in exact XNU vfs_attrlist.c fixed-field order.
    if returned_vol != 0 {
        const ROOT_UUID: [u8; 16] = [
            0x2e, 0x2a, 0xb4, 0x7b, 0x9c, 0x29, 0x3d, 0x5b,
            0x9f, 0x11, 0x2f, 0x6e, 0x6c, 0x2c, 0x1a, 0x27,
        ];
        const DATA_UUID: [u8; 16] = [
            0x2e, 0x2a, 0xb4, 0x7b, 0x9c, 0x29, 0x3d, 0x5b,
            0x9f, 0x11, 0x2f, 0x6e, 0x6c, 0x2c, 0x1a, 0x28,
        ];
        let mountpoint: &[u8] = mnt.on.as_bytes();
        let vol_name: &[u8] = if is_data_vol { b"Data" } else { b"System" };
        let mount_dev: &[u8] = mnt.from.as_bytes();
        let fstype_name: &[u8] = mnt.fstype.as_bytes();
        const VOL_ORDER: [u32; 27] = [
            0, 1, 2, 3, 4, 23, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 28, 29, 30,
            20, 22, 21,
        ];
        for bit in VOL_ORDER {
            if returned_vol & (1u32 << bit) == 0 {
                continue;
            }
            match bit {
                0 => put_u32(out, &mut used, 26)?,
                1 => put_u32(out, &mut used, 0x4244)?,
                2 => put_u64(out, &mut used, 128u64 << 30)?,
                3 => put_u64(out, &mut used, 64u64 << 30)?,
                4 => put_u64(out, &mut used, 64u64 << 30)?,
                23 => put_u64(out, &mut used, 64u64 << 30)?,
                5 => put_u64(out, &mut used, 4096)?,
                6 => put_u64(out, &mut used, 4096)?,
                7 => put_u32(out, &mut used, 1 << 20)?,
                8 => put_u32(out, &mut used, 65536)?,
                9 => put_u32(out, &mut used, 49152)?,
                10 => put_u32(out, &mut used, 16384)?,
                11 => put_u32(out, &mut used, u32::MAX / 2)?,
                12 => {
                    ref_fixups[ref_count] = (used, mountpoint);
                    ref_count += 1;
                    put_u64(out, &mut used, 0)?;
                }
                13 => {
                    ref_fixups[ref_count] = (used, vol_name);
                    ref_count += 1;
                    put_u64(out, &mut used, 0)?;
                }
                14 => put_u32(out, &mut used, mnt.flags)?,
                15 => {
                    ref_fixups[ref_count] = (used, mount_dev);
                    ref_count += 1;
                    put_u64(out, &mut used, 0)?;
                }
                16 => put_u64(out, &mut used, 0)?,
                17 => {
                    // Full iOS APFS capabilities (matching XNU): persistent IDs,
                    // symlinks, hard links, case-sensitive/preserving, fast statfs, 2TB,
                    // hidden files, decmpfs, 64-bit IDs, plus extended attrs & attrlist.
                    let fmt_caps: u32 = 0x0000_0001
                        | 0x0000_0002
                        | 0x0000_0004
                        | 0x0000_0040
                        | 0x0000_0080
                        | 0x0000_0100
                        | 0x0000_0200
                        | 0x0000_0400
                        | 0x0000_0800
                        | 0x0000_2000
                        | 0x0001_0000
                        | 0x0002_0000
                        | if !is_data_vol && mnt.on == "/" {
                            0x0200_0000 // VOL_CAP_FMT_SEALED
                        } else {
                            0
                        };
                    let int_caps: u32 = 0x0000_0002
                        | 0x0000_0008
                        | 0x0000_0040
                        | 0x0000_0080
                        | 0x0000_0100
                        | 0x0000_0200
                        | 0x0000_0400
                        | 0x0000_0800
                        | 0x0000_4000
                        | 0x0001_0000
                        | 0x0004_0000
                        | 0x0008_0000;
                    put_u32(out, &mut used, fmt_caps)?;
                    put_u32(out, &mut used, int_caps)?;
                    put_u32(out, &mut used, 0)?;
                    put_u32(out, &mut used, 0)?;
                    put_u32(out, &mut used, 0xffff_ffff)?;
                    put_u32(out, &mut used, 0xffff_ffff)?;
                    put_u32(out, &mut used, 0)?;
                    put_u32(out, &mut used, 0)?;
                }
                18 => {
                    let uuid = if is_data_vol { &DATA_UUID } else { &ROOT_UUID };
                    put_bytes(out, &mut used, uuid)?;
                }
                19 => put_u32(out, &mut used, 0)?,
                28 => put_u64(out, &mut used, 0)?,
                29 => put_u64(out, &mut used, 0)?,
                30 => {
                    for _ in 0..2 {
                        put_u32(out, &mut used, cmn_mask)?;
                        put_u32(out, &mut used, VOL_SUPPORTED)?;
                        put_u32(out, &mut used, dir_mask)?;
                        put_u32(out, &mut used, file_mask)?;
                        put_u32(out, &mut used, 0)?;
                    }
                }
                20 => {
                    ref_fixups[ref_count] = (used, fstype_name);
                    ref_count += 1;
                    put_u64(out, &mut used, 0)?;
                }
                22 => put_u32(out, &mut used, 0)?,
                21 => put_u32(out, &mut used, 0)?,
                _ => {}
            }
        }
    }

    // Directory attributes.
    if returned_dir != 0 {
        let links = (u16::from_le_bytes(metadata[6..8].try_into().unwrap()) as u32).max(2);
        if returned_dir & DIR_LINKCOUNT != 0 {
            put_u32(out, &mut used, links)?;
        }
        if returned_dir & DIR_ENTRYCOUNT != 0 {
            let mut entry_count = links.saturating_sub(2);
            if let (Some(open_cb), Some(read_dir_cb), Some(close_cb)) =
                (process.open, process.read_directory, process.close)
            {
                let mut host_dir = -1i32;
                let oerr = unsafe {
                    open_cb(
                        process.host_context,
                        -1,
                        guest_path.as_ptr(),
                        guest_path.len(),
                        0x0010_0000, // O_RDONLY | O_DIRECTORY (Darwin)
                        0,
                        &mut host_dir,
                    )
                };
                if oerr == 0 && host_dir >= 0 {
                    let mut total = 0u32;
                    let mut dir_buf = [0u8; 4096];
                    loop {
                        let mut nbytes = 0usize;
                        let mut pos = 0i64;
                        let rerr = unsafe {
                            read_dir_cb(
                                process.host_context,
                                host_dir,
                                dir_buf.as_mut_ptr(),
                                dir_buf.len(),
                                &mut nbytes,
                                &mut pos,
                            )
                        };
                        if rerr != 0 || nbytes == 0 {
                            break;
                        }
                        let mut at = 0usize;
                        while at + 21 <= nbytes {
                            let reclen =
                                u16::from_le_bytes([dir_buf[at + 16], dir_buf[at + 17]]) as usize;
                            let namlen =
                                u16::from_le_bytes([dir_buf[at + 18], dir_buf[at + 19]]) as usize;
                            if reclen < 21 || at + reclen > nbytes {
                                break;
                            }
                            if at + 21 + namlen <= nbytes {
                                let name = &dir_buf[at + 21..at + 21 + namlen];
                                if !name.is_empty() && name != b"." && name != b".." {
                                    total = total.saturating_add(1);
                                }
                            }
                            at += reclen;
                        }
                    }
                    unsafe {
                        close_cb(process.host_context, host_dir);
                    }
                    entry_count = total;
                }
            }
            put_u32(out, &mut used, entry_count)?;
        }
        if returned_dir & DIR_MOUNTSTATUS != 0 {
            put_u32(out, &mut used, u32::from(is_vol_root))?;
        }
        if returned_dir & DIR_ALLOCSIZE != 0 {
            put_u64(out, &mut used, 4096)?;
        }
        if returned_dir & DIR_IOBLOCKSIZE != 0 {
            put_u32(out, &mut used, 4096)?;
        }
        if returned_dir & DIR_DATALENGTH != 0 {
            put_u64(out, &mut used, 4096)?;
        }
    }

    // File attributes.
    if returned_files != 0 {
        let links = u16::from_le_bytes(metadata[6..8].try_into().unwrap()) as u32;
        let file_size = u64::from_le_bytes(metadata[96..104].try_into().unwrap());
        let alloc_size =
            u64::from_le_bytes(metadata[104..112].try_into().unwrap()).saturating_mul(512);
        if returned_files & LINK_COUNT != 0 {
            put_u32(out, &mut used, links)?;
        }
        if returned_files & FILE_TOTALSIZE != 0 {
            put_u64(out, &mut used, file_size)?;
        }
        if returned_files & FILE_ALLOCSIZE != 0 {
            put_u64(out, &mut used, alloc_size)?;
        }
        if returned_files & FILE_IOBLOCKSIZE != 0 {
            put_u32(out, &mut used, 4096)?;
        }
        if returned_files & FILE_CLUMPSIZE != 0 {
            put_u32(out, &mut used, 4096)?;
        }
        if returned_files & FILE_DEVTYPE != 0 {
            put_u32(out, &mut used, 0)?;
        }
        if returned_files & FILE_FORKCOUNT != 0 {
            put_u32(out, &mut used, 0)?;
        }
        if returned_files & FILE_FORKLIST != 0 {
            put_u32(out, &mut used, 0)?;
        }
        if returned_files & FILE_DATALENGTH != 0 {
            put_u64(out, &mut used, file_size)?;
        }
        if returned_files & FILE_DATAALLOCSIZE != 0 {
            put_u64(out, &mut used, alloc_size)?;
        }
        if returned_files & FILE_RSRCLENGTH != 0 {
            put_u64(out, &mut used, 0)?;
        }
        if returned_files & FILE_RSRCALLOCSIZE != 0 {
            put_u64(out, &mut used, 0)?;
        }
    }

    // Variable-length strings placed AFTER all fixed fields (4-byte aligned).
    if let Some(ref_off) = name_ref_off {
        let padded = (leaf.len() + 4) & !3;
        if used + padded > out.len() {
            return Err(34);
        }
        out[ref_off..ref_off + 4].copy_from_slice(&((used - ref_off) as u32).to_le_bytes());
        out[ref_off + 4..ref_off + 8].copy_from_slice(&((leaf.len() + 1) as u32).to_le_bytes());
        out[used..used + leaf.len()].copy_from_slice(leaf);
        out[used + leaf.len()..used + padded].fill(0);
        used += padded;
    }
    if let Some(ref_off) = fullpath_ref_off {
        let padded = (guest_path.len() + 4) & !3;
        if used + padded > out.len() {
            return Err(34);
        }
        out[ref_off..ref_off + 4].copy_from_slice(&((used - ref_off) as u32).to_le_bytes());
        out[ref_off + 4..ref_off + 8]
            .copy_from_slice(&((guest_path.len() + 1) as u32).to_le_bytes());
        out[used..used + guest_path.len()].copy_from_slice(guest_path);
        out[used + guest_path.len()..used + padded].fill(0);
        used += padded;
    }
    for &(ref_off, bytes) in &ref_fixups[..ref_count] {
        let with_nul = bytes.len() + 1;
        let padded = (with_nul + 3) & !3;
        if used + padded > out.len() {
            return Err(34);
        }
        let data_off = (used - ref_off) as i32;
        let data_len = with_nul as u32;
        out[ref_off..ref_off + 4].copy_from_slice(&data_off.to_le_bytes());
        out[ref_off + 4..ref_off + 8].copy_from_slice(&data_len.to_le_bytes());
        out[used..used + bytes.len()].copy_from_slice(bytes);
        out[used + bytes.len()..used + padded].fill(0);
        used += padded;
    }

    let _ = process;
    out[..4].copy_from_slice(&(used as u32).to_le_bytes());
    Ok(used)
}

pub(super) fn getattrlist(process: &Process, frame: &TrapFrame) -> Option<u32> {
    let stat = process.file_stat?;
    let copy_in = process.copy_in?;
    let copy_out = process.copy_out?;
    let [address, attributes, output, capacity, flags, ..] = frame.arguments;
    let mut path = [0; MAX_PATH];
    let size = match read_path(process, address, &mut path) {
        Ok(size) => size,
        Err(error) => return Some(error),
    };
    let mut list = [0u8; 24];
    if unsafe {
        copy_in(
            process.host_context,
            attributes,
            list.as_mut_ptr(),
            list.len(),
        )
    } != 0
    {
        return Some(EFAULT);
    }
    if u16::from_le_bytes(list[..2].try_into().unwrap()) != 5 || capacity < 4 {
        return Some(EINVAL);
    }
    let mut metadata = [0; STAT64_SIZE];
    let getattr_stat_flags = if vpm_proc::is_simulator_mode() && (flags & 1) != 0 {
        1
    } else {
        0
    };
    let error = unsafe {
        stat(
            process.host_context,
            -1,
            path.as_ptr(),
            size,
            getattr_stat_flags,
            metadata.as_mut_ptr(),
            metadata.len(),
        )
    };
    if error != 0 {
        return Some(error);
    }
    let mut bytes = [0u8; MAX_PATH * 2 + 512];
    let used = match pack_attrlist_record(
        process,
        &path[..size],
        &metadata,
        &list,
        flags,
        false,
        &mut bytes,
    ) {
        Ok(n) => n,
        Err(err) => return Some(err),
    };
    if capacity < used as u64 && flags & 4 == 0 {
        return Some(34);
    }
    Some(
        if unsafe {
            copy_out(
                process.host_context,
                output,
                bytes.as_ptr(),
                used.min(capacity as usize),
            )
        } == 0
        {
            0
        } else {
            EFAULT
        },
    )
}

pub(super) fn fgetattrlist(process: &Process, frame: &TrapFrame) -> Option<u32> {
    let stat = process.file_stat?;
    let copy_in = process.copy_in?;
    let copy_out = process.copy_out?;
    let [raw_fd, attributes, output, capacity, flags, ..] = frame.arguments;
    let Ok(guest_fd) = u32::try_from(raw_fd) else {
        return Some(EBADF);
    };
    let Some(host_fd) = process.files.host(guest_fd) else {
        return Some(EBADF);
    };
    let mut list = [0u8; 24];
    if unsafe {
        copy_in(
            process.host_context,
            attributes,
            list.as_mut_ptr(),
            list.len(),
        )
    } != 0
    {
        return Some(EFAULT);
    }
    if u16::from_le_bytes(list[..2].try_into().unwrap()) != 5 || capacity < 4 {
        return Some(EINVAL);
    }
    let mut metadata = [0; STAT64_SIZE];
    let error = unsafe {
        stat(
            process.host_context,
            host_fd,
            std::ptr::null(),
            0,
            0,
            metadata.as_mut_ptr(),
            metadata.len(),
        )
    };
    if error != 0 {
        return Some(error);
    }
    let mut path_buf = [0u8; MAX_PATH];
    let plen = process
        .files
        .path(guest_fd, &mut path_buf)
        .map(|n| n.saturating_sub(1))
        .unwrap_or(0);
    let guest_path = if plen > 0 {
        &path_buf[..plen]
    } else {
        b"/" as &[u8]
    };
    let mut bytes = [0u8; MAX_PATH * 2 + 512];
    let used = match pack_attrlist_record(
        process,
        guest_path,
        &metadata,
        &list,
        flags,
        false,
        &mut bytes,
    ) {
        Ok(n) => n,
        Err(err) => return Some(err),
    };
    if capacity < used as u64 && flags & 4 == 0 {
        return Some(34);
    }
    Some(
        if unsafe {
            copy_out(
                process.host_context,
                output,
                bytes.as_ptr(),
                used.min(capacity as usize),
            )
        } == 0
        {
            0
        } else {
            EFAULT
        },
    )
}

pub(super) fn getattrlistat(process: &Process, frame: &TrapFrame) -> Option<u32> {
    let stat = process.file_stat?;
    let copy_in = process.copy_in?;
    let copy_out = process.copy_out?;
    let [dirfd, address, attributes, output, capacity, flags, ..] = frame.arguments;
    let mut raw_path = [0u8; MAX_PATH];
    let raw_len = match read_path(process, address, &mut raw_path) {
        Ok(n) => n,
        Err(error) => return Some(error),
    };
    let (path, size) = match fstatat_path(process, dirfd as i32, &raw_path[..raw_len]) {
        Ok(res) => res,
        Err(error) => return Some(error),
    };
    let mut list = [0u8; 24];
    if unsafe {
        copy_in(
            process.host_context,
            attributes,
            list.as_mut_ptr(),
            list.len(),
        )
    } != 0
    {
        return Some(EFAULT);
    }
    if u16::from_le_bytes(list[..2].try_into().unwrap()) != 5 || capacity < 4 {
        return Some(EINVAL);
    }
    let mut metadata = [0; STAT64_SIZE];
    let stat_flags = if (flags & 1) != 0 { 1 } else { 0 };
    let error = unsafe {
        stat(
            process.host_context,
            -1,
            path.as_ptr(),
            size,
            stat_flags,
            metadata.as_mut_ptr(),
            metadata.len(),
        )
    };
    if error != 0 {
        return Some(error);
    }
    let mut bytes = [0u8; MAX_PATH * 2 + 512];
    let used = match pack_attrlist_record(
        process,
        &path[..size],
        &metadata,
        &list,
        flags,
        false,
        &mut bytes,
    ) {
        Ok(n) => n,
        Err(err) => return Some(err),
    };
    if capacity < used as u64 && flags & 4 == 0 {
        return Some(34);
    }
    Some(
        if unsafe {
            copy_out(
                process.host_context,
                output,
                bytes.as_ptr(),
                used.min(capacity as usize),
            )
        } == 0
        {
            0
        } else {
            EFAULT
        },
    )
}

pub(super) fn getattrlistbulk(process: &Process, frame: &TrapFrame) -> Option<Result<u64, u32>> {
    let read_dir = process.read_directory?;
    let stat = process.file_stat?;
    let copy_in = process.copy_in?;
    let copy_out = process.copy_out?;
    let [raw_fd, attributes, output, capacity, flags, ..] = frame.arguments;
    let Ok(guest_fd) = u32::try_from(raw_fd) else {
        return Some(Err(EBADF));
    };
    let Some(host_fd) = process.files.host(guest_fd) else {
        return Some(Err(EBADF));
    };
    if (flags & 0x40) != 0 {
        // FSOPT_LIST_SNAPSHOT: volumes have no APFS snapshots.
        return Some(Ok(0));
    }
    let mut list = [0u8; 24];
    if unsafe {
        copy_in(
            process.host_context,
            attributes,
            list.as_mut_ptr(),
            list.len(),
        )
    } != 0
    {
        return Some(Err(EFAULT));
    }
    if u16::from_le_bytes(list[..2].try_into().unwrap()) != 5 || capacity < 4 {
        return Some(Err(EINVAL));
    }
    let mut dir_buf = [0u8; MAX_PATH];
    let dlen = process
        .files
        .path(guest_fd, &mut dir_buf)
        .map(|n| n.saturating_sub(1))
        .unwrap_or(0);
    let mut dir_guest = if dlen > 0 { &dir_buf[..dlen] } else { b"/" };
    while dir_guest.len() > 1 && dir_guest.ends_with(b"/") {
        dir_guest = &dir_guest[..dir_guest.len() - 1];
    }
    let is_mp = dir_guest
        .windows(b"MercuryPoster".len())
        .any(|w| w == b"MercuryPoster");

    let mut pending = bulk_dir_cache()
        .lock()
        .ok()
        .and_then(|mut map| map.remove(&(process.pid, host_fd)))
        .unwrap_or_default();

    let cap = capacity.min(1024 * 1024) as usize;
    let mut out_used = 0usize;
    let mut count = 0u64;
    let mut rec_buf = vec![0u8; MAX_PATH * 2 + 512];
    let mut raw_dir = vec![0u8; 4096];
    let rec_flags = 1u64 | (flags & 0x8); // FSOPT_NOFOLLOW | FSOPT_PACK_INVAL_ATTRS

    loop {
        if pending.is_empty() {
            let mut nbytes = 0usize;
            let mut position = 0i64;
            let err = unsafe {
                read_dir(
                    process.host_context,
                    host_fd,
                    raw_dir.as_mut_ptr(),
                    raw_dir.len(),
                    &mut nbytes,
                    &mut position,
                )
            };
            if err != 0 {
                if count > 0 {
                    break;
                }
                return Some(Err(err));
            }
            if nbytes == 0 {
                break;
            }
            let mut at = 0usize;
            while at + 21 <= nbytes {
                let reclen = u16::from_le_bytes([raw_dir[at + 16], raw_dir[at + 17]]) as usize;
                let namlen = u16::from_le_bytes([raw_dir[at + 18], raw_dir[at + 19]]) as usize;
                if reclen < 21 || at + reclen > nbytes {
                    break;
                }
                if at + 21 + namlen <= nbytes {
                    let name = &raw_dir[at + 21..at + 21 + namlen];
                    if name != b"." && name != b".." && !name.is_empty() {
                        pending.push_back(name.to_vec());
                    }
                }
                at += reclen;
            }
            if pending.is_empty() {
                continue;
            }
        }

        let Some(name) = pending.pop_front() else {
            break;
        };
        let mut child_path = Vec::with_capacity(dir_guest.len() + 1 + name.len());
        if dir_guest != b"/" {
            child_path.extend_from_slice(dir_guest);
        }
        child_path.push(b'/');
        child_path.extend_from_slice(&name);
        if child_path.len() >= MAX_PATH {
            continue;
        }
        let mut metadata = [0u8; STAT64_SIZE];
        let st_err = unsafe {
            stat(
                process.host_context,
                -1,
                child_path.as_ptr(),
                child_path.len(),
                1, // AT_SYMLINK_NOFOLLOW
                metadata.as_mut_ptr(),
                metadata.len(),
            )
        };
        if st_err != 0 {
            continue; // entry disappeared or unreadable
        }
        let Ok(len) = pack_attrlist_record(
            process,
            &child_path,
            &metadata,
            &list,
            rec_flags,
            true,
            &mut rec_buf,
        ) else {
            continue;
        };
        let adv = (len + 7) & !7;
        if adv > rec_buf.len() {
            continue;
        }
        if out_used + adv > cap {
            pending.push_front(name);
            if count == 0 {
                if let Ok(mut map) = bulk_dir_cache().lock() {
                    map.insert((process.pid, host_fd), pending);
                }
                return Some(Err(34)); // ERANGE
            }
            break;
        }
        rec_buf[len..adv].fill(0);
        rec_buf[..4].copy_from_slice(&(adv as u32).to_le_bytes());
        if unsafe {
            copy_out(
                process.host_context,
                output + out_used as u64,
                rec_buf.as_ptr(),
                adv,
            )
        } != 0
        {
            pending.push_front(name);
            if let Ok(mut map) = bulk_dir_cache().lock() {
                map.insert((process.pid, host_fd), pending);
            }
            return Some(Err(EFAULT));
        }
        out_used += adv;
        count += 1;
    }

    if !pending.is_empty() {
        if let Ok(mut map) = bulk_dir_cache().lock() {
            map.insert((process.pid, host_fd), pending);
        }
    }
    if is_mp {
        let req_cmn = u32::from_le_bytes(list[4..8].try_into().unwrap());
        let req_vol = u32::from_le_bytes(list[8..12].try_into().unwrap());
        let req_dir = u32::from_le_bytes(list[12..16].try_into().unwrap());
        let req_file = u32::from_le_bytes(list[16..20].try_into().unwrap());
        super::xpc::console_line(
            process,
            format_args!(
                "SimMPBulk: dir={} flags=0x{:x} req=({:x},{:x},{:x},{:x}) count={} used={}/{}",
                String::from_utf8_lossy(dir_guest),
                flags,
                req_cmn,
                req_vol,
                req_dir,
                req_file,
                count,
                out_used,
                cap
            ),
        );
    }
    Some(Ok(count))
}

pub(super) fn directory(process: &Process, frame: &TrapFrame) -> Option<Result<u64, u32>> {
    let callback = process.read_directory?;
    let copy_out = process.copy_out?;
    let guest = match u32::try_from(frame.arguments[0]) {
        Ok(guest) => guest,
        Err(_) => return Some(Err(EBADF)),
    };
    let Some(host) = process.files.host(guest) else {
        return Some(Err(EBADF));
    };
    let capacity = frame.arguments[2];
    if capacity > i64::MAX as u64 {
        return Some(Err(EINVAL));
    }
    if frame.arguments[1] == 0
        || frame.arguments[3] == 0
        || frame.arguments[1].checked_add(capacity).is_none()
    {
        return Some(Err(EFAULT));
    }
    let extended = capacity >= 1024; // XNU dirent_private.h
    let usable = capacity.saturating_sub(if extended { 4 } else { 0 });
    // The native trap router may run on a small platform-owned signal stack.
    // The directory backend also needs scratch space; do not nest two 4 KiB
    // stack buffers under the Rust IPC/dispatch frames.
    let mut bytes = vec![0u8; 4096];
    let size = usable.min(bytes.len() as u64) as usize;
    let mut count = 0usize;
    let mut position = 0i64;
    let error = unsafe {
        callback(
            process.host_context,
            host,
            bytes.as_mut_ptr(),
            size,
            &mut count,
            &mut position,
        )
    };
    if error != 0 {
        return Some(Err(error));
    }
    if count > size {
        return Some(Err(5));
    }
    // Inject synthetic mount-point directory entries in standalone per-app mode
    // so file managers browsing `/` or `/var` can navigate into `/var` and `/var/mobile`.
    // In full simulator mode, `ios-root/` already contains real `/var` and `/private/var/mobile`.
    let mut vpath_buf = [0u8; 1024];
    if !super::vpm_proc::is_simulator_mode() {
        if let Some(vlen) = process.files.path(guest, &mut vpath_buf) {
            let mut vpath = &vpath_buf[..vlen];
            while vpath.last() == Some(&0) {
                vpath = &vpath[..vpath.len() - 1];
            }
            while vpath.len() > 1 && vpath.ends_with(b"/") {
                vpath = &vpath[..vpath.len() - 1];
            }
            let synthetic: Option<(&[u8], u64)> = match vpath {
                b"/" | b"/." => Some((b"var", 0x7661_7200)),
                b"/var" | b"/private/var" => Some((b"mobile", 0x6d6f_6200)),
                _ => None,
            };
            if let Some((name, ino)) = synthetic {
                let mut present = false;
                let mut at = 0usize;
                while at + 21 <= count {
                    let reclen = u16::from_le_bytes([bytes[at + 16], bytes[at + 17]]) as usize;
                    let namlen = u16::from_le_bytes([bytes[at + 18], bytes[at + 19]]) as usize;
                    if reclen < 21 || at + reclen > count {
                        break;
                    }
                    if at + 21 + namlen <= count && &bytes[at + 21..at + 21 + namlen] == name {
                        present = true;
                        break;
                    }
                    at += reclen;
                }
                let rec_len = (25 + name.len() + 7) & !7;
                if !present
                    && count + rec_len <= size
                    && process.files.mark_synthetic_dir_emitted(guest)
                {
                    let entry = &mut bytes[count..count + rec_len];
                    entry.fill(0);
                    entry[0..8].copy_from_slice(&ino.to_le_bytes());
                    entry[8..16].copy_from_slice(&0x7fff_fff0i64.to_le_bytes());
                    entry[16..18].copy_from_slice(&(rec_len as u16).to_le_bytes());
                    entry[18..20].copy_from_slice(&(name.len() as u16).to_le_bytes());
                    entry[20] = 4; // DT_DIR
                    entry[21..21 + name.len()].copy_from_slice(name);
                    count += rec_len;
                }
            }
        }
    }
    if count != 0
        && unsafe {
            copy_out(
                process.host_context,
                frame.arguments[1],
                bytes.as_ptr(),
                count,
            )
        } != 0
    {
        return Some(Err(EFAULT));
    }
    if unsafe {
        copy_out(
            process.host_context,
            frame.arguments[3],
            position.to_le_bytes().as_ptr(),
            8,
        )
    } != 0
    {
        return Some(Err(EFAULT));
    }
    if extended {
        let flags = u32::from(count == 0).to_le_bytes();
        if unsafe {
            copy_out(
                process.host_context,
                frame.arguments[1] + capacity - 4,
                flags.as_ptr(),
                4,
            )
        } != 0
        {
            return Some(Err(EFAULT));
        }
    }
    if let Some(vlen) = process.files.path(guest, &mut vpath_buf) {
        let vp = &vpath_buf[..vlen.saturating_sub(1)];
        if vp.windows(b"MercuryPoster".len()).any(|w| w == b"MercuryPoster") {
            super::xpc::console_line(
                process,
                format_args!(
                    "SimMPDir: dir={} count={} cap={}",
                    String::from_utf8_lossy(vp),
                    count,
                    capacity
                ),
            );
        }
    }
    Some(Ok(count as u64))
}

/// Extended attribute syscalls (`getxattr`/`fgetxattr`/`setxattr`/`fsetxattr`/
/// `removexattr`/`fremovexattr`).
/// `op`: 0=get, 1=fget, 2=set, 3=fset, 4=remove, 5=fremove.
pub(super) fn xattr(process: &Process, frame: &TrapFrame, op: u32) -> Option<Result<u64, u32>> {
    let callback = process.xattr?;
    let copy_in = process.copy_in?;
    let copy_out = process.copy_out?;
    let is_fd = (op & 1) != 0;
    let is_remove = op >= 4;

    let mut resolved_path = [0u8; MAX_PATH];
    let mut path_len = 0usize;
    let mut host_fd = -1i32;

    if is_fd {
        let Ok(guest_fd) = u32::try_from(frame.arguments[0]) else {
            return Some(Err(EBADF));
        };
        let Some(hfd) = process.files.host(guest_fd) else {
            return Some(Err(EBADF));
        };
        host_fd = hfd;
    } else {
        let mut raw_path = [0u8; MAX_PATH];
        let raw_len = match read_path(process, frame.arguments[0], &mut raw_path) {
            Ok(n) => n,
            Err(e) => return Some(Err(e)),
        };
        let (path, size) = match fstatat_path(process, -2, &raw_path[..raw_len]) {
            Ok(res) => res,
            Err(e) => return Some(Err(e)),
        };
        resolved_path[..size].copy_from_slice(&path[..size]);
        path_len = size;
    }

    let mut name_buf = [0u8; MAX_PATH];
    let name_len = match read_path(process, frame.arguments[1], &mut name_buf) {
        Ok(n) if n > 0 && n <= 240 => n,
        Ok(_) => return Some(Err(EINVAL)),
        Err(e) => return Some(Err(e)),
    };

    let options = if is_remove {
        frame.arguments[2] as u32
    } else {
        frame.arguments[5] as u32
    };

    let path_ptr = if is_fd {
        std::ptr::null()
    } else {
        resolved_path.as_ptr()
    };

    if is_remove {
        let mut out_size = 0usize;
        let err = unsafe {
            callback(
                process.host_context,
                op,
                host_fd,
                path_ptr,
                path_len,
                name_buf.as_ptr(),
                name_len,
                std::ptr::null_mut(),
                0,
                options,
                &mut out_size,
            )
        };
        return Some(if err == 0 { Ok(0) } else { Err(err) });
    }

    let value_ptr = frame.arguments[2];
    let value_size = frame.arguments[3];
    if value_size > 65536 {
        return Some(Err(EINVAL));
    }
    let val_len = value_size as usize;

    if op == 0 || op == 1 {
        // getxattr / fgetxattr
        let mut buf = if value_ptr != 0 && val_len > 0 {
            vec![0u8; val_len]
        } else {
            Vec::new()
        };
        let mut out_size = 0usize;
        let err = unsafe {
            callback(
                process.host_context,
                op,
                host_fd,
                path_ptr,
                path_len,
                name_buf.as_ptr(),
                name_len,
                if buf.is_empty() {
                    std::ptr::null_mut()
                } else {
                    buf.as_mut_ptr()
                },
                buf.len(),
                options,
                &mut out_size,
            )
        };
        if err != 0 {
            return Some(Err(err));
        }
        if !buf.is_empty() && out_size > 0 {
            let to_copy = out_size.min(buf.len());
            if unsafe { copy_out(process.host_context, value_ptr, buf.as_ptr(), to_copy) } != 0 {
                return Some(Err(EFAULT));
            }
        }
        return Some(Ok(out_size as u64));
    }

    // setxattr / fsetxattr
    let mut buf = if val_len > 0 {
        if value_ptr == 0 {
            return Some(Err(EFAULT));
        }
        let mut v = vec![0u8; val_len];
        if unsafe { copy_in(process.host_context, value_ptr, v.as_mut_ptr(), val_len) } != 0 {
            return Some(Err(EFAULT));
        }
        v
    } else {
        Vec::new()
    };
    let mut out_size = 0usize;
    let err = unsafe {
        callback(
            process.host_context,
            op,
            host_fd,
            path_ptr,
            path_len,
            name_buf.as_ptr(),
            name_len,
            if buf.is_empty() {
                std::ptr::null_mut()
            } else {
                buf.as_mut_ptr()
            },
            buf.len(),
            options,
            &mut out_size,
        )
    };
    Some(if err == 0 { Ok(0) } else { Err(err) })
}

// Partial reads are legal BSD results. Bound trap-stack use without allocating
// or touching host descriptor numbers supplied directly by a guest.
pub(super) fn read(process: &Process, frame: &TrapFrame) -> Option<Result<u64, u32>> {
    let callback = process.file_read?;
    let copy_out = process.copy_out?;
    let guest = match u32::try_from(frame.arguments[0]) {
        Ok(guest) => guest,
        Err(_) => return Some(Err(EBADF)),
    };
    let Some(host) = process.files.host(guest) else {
        return Some(Err(EBADF));
    };
    let length = frame.arguments[2];
    if length > i64::MAX as u64 {
        return Some(Err(EINVAL));
    }
    if length != 0 && frame.arguments[1] == 0 {
        return Some(Err(EFAULT));
    }
    let offset = if matches!(frame.number as i32, 153 | 414) {
        if frame.arguments[3] > i64::MAX as u64 {
            return Some(Err(EINVAL));
        }
        frame.arguments[3] as i64
    } else {
        -1
    };
    // A large asset catalog would otherwise need one host round trip per
    // 4 KiB window: the UIKit back-button glyph is drawn from a 3.3 MiB
    // Assets.car and the SF Symbols catalog is 108 MiB, so the window turned
    // one glyph lookup into thousands of traps. When the host can write into
    // guest memory directly the read lands in the guest buffer with no
    // window and no second copy.
    if let Some(read_into) = process.file_read_into {
        let size = length.min(1u64 << 30) as usize;
        let mut count = 0usize;
        let error = unsafe {
            read_into(
                process.host_context,
                host,
                frame.arguments[1],
                size,
                offset,
                &mut count,
            )
        };
        if error != 0 {
            if error != EFAULT {
                return Some(Err(error));
            }
            // The guest buffer is not writable as one block. Fall back to
            // the bounded copy so the read still serves the leading bytes.
        } else {
            if count > size {
                return Some(Err(5));
            }
            return Some(Ok(count as u64));
        }
    }
    let mut bytes = [0u8; 4096];
    let size = length.min(bytes.len() as u64) as usize;
    let mut count = 0usize;
    let error = unsafe {
        callback(
            process.host_context,
            host,
            bytes.as_mut_ptr(),
            size,
            offset,
            &mut count,
        )
    };
    if error != 0 {
        return Some(Err(error));
    }
    if count > size {
        return Some(Err(5));
    }
    if count != 0
        && unsafe {
            copy_out(
                process.host_context,
                frame.arguments[1],
                bytes.as_ptr(),
                count,
            )
        } != 0
    {
        return Some(Err(EFAULT));
    }
    Some(Ok(count as u64))
}

pub(super) fn write(
    process: &Process,
    frame: &TrapFrame,
    positioned: bool,
) -> Option<Result<u64, u32>> {
    let callback = process.file_write?;
    let copy_in = process.copy_in?;
    Some((|| {
        let guest = u32::try_from(frame.arguments[0]).map_err(|_| EBADF)?;
        let file = process
            .files
            .lease(guest, process.host_context, process.close)
            .ok_or(EBADF)?;
        if file.kind() != crate::vfs::DescriptorKind::File {
            return Err(EBADF);
        }
        let length = i64::try_from(frame.arguments[2]).map_err(|_| EINVAL)?;
        let offset = if positioned {
            i64::try_from(frame.arguments[3]).map_err(|_| EINVAL)?
        } else {
            -1
        };
        if length < 0 {
            return Err(EINVAL);
        }
        let total = length as usize;
        if total == 0 {
            let empty = [0u8; 0];
            let mut count = 0usize;
            let error = unsafe {
                callback(
                    process.host_context,
                    file.host(),
                    empty.as_ptr(),
                    0,
                    offset,
                    &mut count,
                )
            };
            if error != 0 {
                return Err(error);
            }
            return Ok(0);
        }
        let chunk_cap = total.min(16384);
        let mut bytes = vec![0u8; chunk_cap];
        let mut total_written = 0usize;
        while total_written < total {
            let chunk_len = (total - total_written).min(chunk_cap);
            let src_addr = frame.arguments[1]
                .checked_add(total_written as u64)
                .ok_or(EFAULT)?;
            if unsafe {
                copy_in(
                    process.host_context,
                    src_addr,
                    bytes.as_mut_ptr(),
                    chunk_len,
                )
            } != 0
            {
                return if total_written > 0 {
                    Ok(total_written as u64)
                } else {
                    Err(EFAULT)
                };
            }
            let chunk_offset = if positioned {
                offset
                    .checked_add(total_written as i64)
                    .ok_or(EINVAL)?
            } else {
                -1
            };
            let mut count = 0usize;
            let error = unsafe {
                callback(
                    process.host_context,
                    file.host(),
                    bytes.as_ptr(),
                    chunk_len,
                    chunk_offset,
                    &mut count,
                )
            };
            if error != 0 {
                return if total_written > 0 {
                    Ok(total_written as u64)
                } else {
                    Err(error)
                };
            }
            if count > chunk_len {
                return Err(5);
            }
            total_written += count;
            if count < chunk_len {
                break;
            }
        }
        Ok(total_written as u64)
    })())
}

pub(super) fn mutate(process: &Process, frame: &TrapFrame, number: i32) -> Option<u32> {
    let callback = process.file_mutate?;
    let args = frame.arguments;
    let (operation, from_fd, from_address, to, raw_to, argument) = match number {
        9 => (9, AT_FDCWD, args[1], Some((AT_FDCWD, args[0])), false, 0),
        10 | 137 => (
            10,
            AT_FDCWD,
            args[0],
            None,
            false,
            if number == 137 { 0x80 } else { 0 },
        ),
        57 => (57, AT_FDCWD, args[1], Some((AT_FDCWD, args[0])), true, 0),
        128 => (128, AT_FDCWD, args[0], Some((AT_FDCWD, args[1])), false, 0),
        136 => (136, AT_FDCWD, args[0], None, false, args[1] as u32),
        465 => (
            128,
            args[0] as i32,
            args[1],
            Some((args[2] as i32, args[3])),
            false,
            0,
        ),
        471 => (
            9,
            args[2] as i32,
            args[3],
            Some((args[0] as i32, args[1])),
            false,
            args[4] as u32,
        ),
        472 => (10, args[0] as i32, args[1], None, false, args[2] as u32),
        474 => (
            57,
            args[1] as i32,
            args[2],
            Some((AT_FDCWD, args[0])),
            true,
            0,
        ),
        475 => (136, args[0] as i32, args[1], None, false, args[2] as u32),
        488 if (args[4] & !0x1f) == 0 => (
            128,
            args[0] as i32,
            args[1],
            Some((args[2] as i32, args[3])),
            false,
            (args[4] as u32) & 0x7,
        ),
        _ => return None,
    };
    let resolve = |fd, address| {
        let mut path = [0; MAX_PATH];
        let size = read_path(process, address, &mut path)?;
        fstatat_path(process, fd, &path[..size])
    };
    let result = (|| {
        let (from, from_size) = resolve(from_fd, from_address)?;
        let (to_path, to_size) = match to {
            Some((fd, address)) if !raw_to => resolve(fd, address)?,
            Some((_, address)) => {
                let mut path = [0; MAX_PATH];
                let size = read_path(process, address, &mut path)?;
                (path, size)
            }
            None => ([0; MAX_PATH], 0),
        };
        Ok(unsafe {
            callback(
                process.host_context,
                operation,
                from.as_ptr(),
                from_size,
                to_path.as_ptr(),
                to_size,
                argument,
            )
        })
    })();
    Some(result.unwrap_or_else(|error| error))
}

pub(super) fn readlink(process: &Process, frame: &TrapFrame, at: bool) -> Option<Result<u64, u32>> {
    let callback = process.file_readlink?;
    let copy_out = process.copy_out?;
    let args = frame.arguments;
    let (fd, path_addr, buf_addr, buf_size) = if at {
        (args[0] as i32, args[1], args[2], args[3] as usize)
    } else {
        (AT_FDCWD, args[0], args[1], args[2] as usize)
    };
    if buf_size == 0 {
        return Some(Err(EINVAL));
    }
    Some((|| {
        let mut raw = [0u8; MAX_PATH];
        let raw_len = read_path(process, path_addr, &mut raw)?;
        let (resolved, resolved_len) = fstatat_path(process, fd, &raw[..raw_len])?;
        let mut target = [0u8; MAX_PATH];
        let mut count = 0usize;
        let error = unsafe {
            callback(
                process.host_context,
                resolved.as_ptr(),
                resolved_len,
                target.as_mut_ptr(),
                target.len().min(buf_size),
                &mut count,
            )
        };
        if error != 0 {
            return Err(error);
        }
        let n = count.min(buf_size).min(target.len());
        let copy_err = unsafe { copy_out(process.host_context, buf_addr, target.as_ptr(), n) };
        if copy_err != 0 {
            return Err(copy_err);
        }
        Ok(n as u64)
    })())
}

pub(super) fn seek(process: &Process, frame: &TrapFrame) -> Option<Result<u64, u32>> {
    let callback = process.file_seek?;
    let guest = match u32::try_from(frame.arguments[0]) {
        Ok(guest) => guest,
        Err(_) => return Some(Err(EBADF)),
    };
    let Some(host) = process.files.host(guest) else {
        return Some(Err(EBADF));
    };
    on_close_host_fd(process.pid, host);
    if frame.arguments[2] > 2 {
        return Some(Err(EINVAL));
    }
    let mut position = 0i64;
    let error = unsafe {
        callback(
            process.host_context,
            host,
            frame.arguments[1] as i64,
            frame.arguments[2] as u32,
            &mut position,
        )
    };
    if error != 0 {
        return Some(Err(error));
    }
    if position < 0 {
        return Some(Err(EINVAL));
    }
    Some(Ok(position as u64))
}

/// Opens `path` relative to `dir_fd` (or `AT_FDCWD`), registering the resulting
/// host descriptor in `process.files`. Shared by `F_OPENFROM` and `open_extended`.
#[allow(dead_code)]
pub(super) fn open_from_dir(
    process: &Process,
    dir_fd: i32,
    path: &[u8],
    flags: u32,
    mode: u32,
) -> Result<u32, u32> {
    if path.is_empty() {
        return Err(ENOENT);
    }
    let open = process.open.ok_or(78u32)?; // ENOSYS
    let close = process.close.ok_or(78u32)?;
    let parent = if path.first() != Some(&b'/') && dir_fd != AT_FDCWD {
        if dir_fd < 0 {
            return Err(EBADF);
        }
        process.files.host(dir_fd as u32).ok_or(EBADF)?
    } else {
        -1
    };
    let (resolved, size) = fstatat_path(process, dir_fd, path)?;
    let slice = &resolved[..size];
    if super::pty::is_ptmx_path(slice) {
        return super::pty::open_ptmx(process).map_err(|e| e.code());
    }
    if super::pty::is_slave_tty_path(slice) {
        return super::pty::open_slave(process, slice).map_err(|e| e.code());
    }
    let mut host = -1i32;
    let error = unsafe {
        open(
            process.host_context,
            parent,
            resolved.as_ptr(),
            size,
            flags,
            mode,
            &mut host,
        )
    };
    if error != 0 {
        return Err(error);
    }
    if let Some(guest) = process.files.insert_path(host, slice) {
        Ok(guest)
    } else {
        if host >= 0 {
            unsafe {
                close(process.host_context, host);
            }
        }
        Err(if host < 0 { 5 } else { 24 }) // EIO / EMFILE
    }
}

/// Unlinks `path` relative to `dir_fd` (or `AT_FDCWD`). Shared by `F_UNLINKFROM`.
#[allow(dead_code)]
pub(super) fn unlink_from_dir(
    process: &Process,
    dir_fd: i32,
    path: &[u8],
    flags: u32,
) -> Result<(), u32> {
    if path.is_empty() {
        return Err(ENOENT);
    }
    if flags & !0x80 != 0 {
        return Err(EINVAL);
    }
    let mutate = process.file_mutate.ok_or(30u32)?; // EROFS
    let (resolved, size) = fstatat_path(process, dir_fd, path)?;
    let err = unsafe {
        mutate(
            process.host_context,
            10, // unlink/rmdir
            resolved.as_ptr(),
            size,
            std::ptr::null(),
            0,
            flags,
        )
    };
    if err == 0 {
        Ok(())
    } else {
        Err(err)
    }
}

/// Creates a directory relative to `dir_fd` (or `AT_FDCWD`). Shared by `mkdir_extended`.
#[allow(dead_code)]
pub(super) fn mkdir_path(
    process: &Process,
    dir_fd: i32,
    path: &[u8],
    mode: u32,
) -> Result<(), u32> {
    if path.is_empty() {
        return Err(ENOENT);
    }
    let mutate = process.file_mutate.ok_or(30u32)?; // EROFS
    let (resolved, size) = fstatat_path(process, dir_fd, path)?;
    let err = unsafe {
        mutate(
            process.host_context,
            136, // mkdir
            resolved.as_ptr(),
            size,
            std::ptr::null(),
            0,
            mode & 0o7777,
        )
    };
    if err == 0 {
        Ok(())
    } else {
        Err(err)
    }
}

/// Creates a FIFO or regular file node relative to `dir_fd` (`mkfifo`/`mkfifoat`/`mknod`/`mknodat`).
/// Character/block device creation requires kernel privilege and returns `EPERM`.
#[allow(dead_code)]
pub(super) fn make_special_node(
    process: &Process,
    dir_fd: i32,
    path: &[u8],
    mode: u32,
    _dev: u32,
    fifo_only: bool,
) -> Result<(), u32> {
    if path.is_empty() {
        return Err(ENOENT);
    }
    let (resolved, size) = fstatat_path(process, dir_fd, path)?;
    let ftype = mode & 0o170000;
    if !fifo_only {
        match ftype {
            0 | 0o010000 | 0o100000 => {}          // default / S_IFIFO / S_IFREG
            0o020000 | 0o060000 => return Err(1),  // S_IFCHR / S_IFBLK -> EPERM
            _ => return Err(EINVAL),
        }
    }
    // Check if target already exists when file_stat is available.
    if let Some(stat_cb) = process.file_stat {
        let mut st = [0u8; STAT64_SIZE];
        let st_err = unsafe {
            stat_cb(
                process.host_context,
                -1,
                resolved.as_ptr(),
                size,
                1, // AT_SYMLINK_NOFOLLOW
                st.as_mut_ptr(),
                st.len(),
            )
        };
        if st_err == 0 {
            return Err(17); // EEXIST
        }
    }
    let open = process.open.ok_or(30u32)?; // EROFS
    let close = process.close.ok_or(30u32)?;
    let parent = if path.first() != Some(&b'/') && dir_fd != AT_FDCWD {
        process.files.host(dir_fd as u32).ok_or(EBADF)?
    } else {
        -1
    };
    // Darwin O_RDWR(0x2) | O_CREAT(0x200) | O_EXCL(0x800) = 0xa02
    const DARWIN_O_CREAT_EXCL_RDWR: u32 = 0x0a02;
    let mut host = -1i32;
    let err = unsafe {
        open(
            process.host_context,
            parent,
            resolved.as_ptr(),
            size,
            DARWIN_O_CREAT_EXCL_RDWR,
            mode & 0o7777,
            &mut host,
        )
    };
    if err != 0 {
        return Err(err);
    }
    if host >= 0 {
        unsafe {
            close(process.host_context, host);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[test]
    fn access_checks_the_read_only_mount_and_preserves_lookup_errors() {
        let mut host = host(b"/Bundle.app");
        let process = process(&mut host);
        let mut frame = frame(33, [0x100, 4, 0, 0, 0, 0, 0, 0]);
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 0);
        frame.arguments[1] = 2;
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 13);
        host.error = 2;
        frame.arguments[1] = 0;
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 2);
        let calls = host.calls.load(Ordering::Relaxed);
        frame.arguments[1] = 8;
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 22);
        assert_eq!(host.calls.load(Ordering::Relaxed), calls);
    }

    #[test]
    fn directory_reads_copy_darwin_records_cookies_and_extended_eof() {
        struct Directory {
            bytes: [u8; 8192],
            cookie: i64,
            calls: usize,
            eof: bool,
        }
        unsafe extern "C" fn read(
            context: *const c_void,
            fd: i32,
            output: *mut u8,
            capacity: usize,
            count: *mut usize,
            cookie: *mut i64,
        ) -> u32 {
            assert_eq!(fd, 91);
            assert_eq!(capacity, 4096);
            let state = &mut *(context as *mut Directory);
            state.calls += 1;
            *cookie = 17;
            *count = if state.eof { 0 } else { 32 };
            if !state.eof {
                std::ptr::write_bytes(output, 0, 32);
                let bytes = std::slice::from_raw_parts_mut(output, 32);
                bytes[16..18].copy_from_slice(&32u16.to_le_bytes());
                bytes[18..20].copy_from_slice(&3u16.to_le_bytes());
                bytes[20] = 8;
                bytes[21..24].copy_from_slice(b"one");
            }
            0
        }
        unsafe extern "C" fn put(
            context: *const c_void,
            address: u64,
            data: *const u8,
            size: usize,
        ) -> u32 {
            let state = &mut *(context as *mut Directory);
            if address == 0x4000 && size == 8 {
                std::ptr::copy_nonoverlapping(
                    data,
                    (&mut state.cookie as *mut i64).cast::<u8>(),
                    8,
                );
            } else if address >= 0x1000 && address - 0x1000 + size as u64 <= 8192 {
                std::ptr::copy_nonoverlapping(
                    data,
                    state.bytes.as_mut_ptr().add((address - 0x1000) as usize),
                    size,
                );
            } else {
                return 14;
            }
            0
        }
        let mut state = Directory {
            bytes: [0xff; 8192],
            cookie: -1,
            calls: 0,
            eof: false,
        };
        let mut process = Process::new(1, 0, 2);
        process.host_context = (&mut state as *mut Directory).cast();
        process.read_directory = Some(read);
        process.copy_out = Some(put);
        assert_eq!(process.files.insert(91), Some(3));
        let mut frame = frame(344, [3, 0x1000, 8192, 0x4000, 0, 0, 0, 0]);
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 32);
        assert_eq!(state.cookie, 17);
        assert_eq!(&state.bytes[21..25], b"one\0");
        assert_eq!(&state.bytes[8188..], &[0; 4]);
        assert_eq!(state.bytes[32], 0xff);
        state.eof = true;
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 0);
        assert_eq!(&state.bytes[8188..], &[1, 0, 0, 0]);
        frame.arguments[0] = 91;
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 9);
        frame.arguments[0] = 3;
        frame.arguments[3] = 0;
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 14);
        assert_eq!(state.calls, 2);
    }

    #[test]
    fn nocancel_open_close_and_path_queries_share_descriptor_ownership() {
        unsafe extern "C" fn open(
            context: *const c_void,
            _: i32,
            path: *const u8,
            size: usize,
            _: u32,
            _: u32,
            descriptor: *mut i32,
        ) -> u32 {
            let host = &mut *(context as *mut Host);
            assert_eq!(std::slice::from_raw_parts(path, size), b"/x");
            host.calls.fetch_add(1, Ordering::Relaxed);
            *descriptor = 91;
            0
        }
        unsafe extern "C" fn close(_: *const c_void, descriptor: i32) -> u32 {
            assert_eq!(descriptor, 91);
            0
        }
        unsafe extern "C" fn put(
            context: *const c_void,
            address: u64,
            data: *const u8,
            size: usize,
        ) -> u32 {
            if address != 0x300 || size != 3 {
                return 14;
            }
            let host = &mut *(context as *mut Host);
            std::ptr::copy_nonoverlapping(data, host.output.as_mut_ptr(), size);
            0
        }
        let mut host = Host {
            path_size: 2,
            ..Default::default()
        };
        host.path[..2].copy_from_slice(b"/x");
        let mut process = process(&mut host);
        process.open = Some(open);
        process.close = Some(close);
        process.copy_out = Some(put);
        for number in [5, 398, 463, 464] {
            let arguments = if matches!(number, 463 | 464) {
                [(-2i64) as u64, 0x100, 0, 0, 0, 0, 0, 0]
            } else {
                [0x100, 0, 0, 0, 0, 0, 0, 0]
            };
            let mut frame = TrapFrame {
                number,
                arguments,
                ..Default::default()
            };
            assert!(process.dispatch(&mut frame));
            assert_eq!((frame.number, frame.result[0]), (number, 3));
            for number in [92, 406] {
                let mut frame = TrapFrame {
                    number,
                    arguments: [3, 50, 0x300, 0, 0, 0, 0, 0],
                    ..Default::default()
                };
                assert!(process.dispatch(&mut frame));
                assert_eq!(frame.result[0], 0);
                assert_eq!(&host.output[..3], b"/x\0");
            }
            let mut frame = TrapFrame {
                number: 399,
                arguments: [3, 0, 0, 0, 0, 0, 0, 0],
                ..Default::default()
            };
            assert!(process.dispatch(&mut frame));
            assert_eq!(frame.result[0], 0);
            assert!(process.files.host(3).is_none());
        }
        assert_eq!(host.calls.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn file_io_uses_guest_handles_and_preserves_position_for_pread() {
        struct IoHost {
            output: [u8; 32],
            position: i64,
            calls: usize,
            error: u32,
        }
        unsafe extern "C" fn get(
            context: *const c_void,
            fd: i32,
            output: *mut u8,
            size: usize,
            offset: i64,
            count: *mut usize,
        ) -> u32 {
            assert_eq!(fd, 91);
            let host = &mut *(context as *mut IoHost);
            host.calls += 1;
            if host.error != 0 {
                return host.error;
            }
            let position = if offset == -1 { host.position } else { offset } as usize;
            let data = b"abcdef";
            let size = size.min(data.len().saturating_sub(position));
            if size != 0 {
                std::ptr::copy_nonoverlapping(data.as_ptr().add(position), output, size);
            }
            *count = size;
            if offset == -1 {
                host.position += size as i64;
            }
            0
        }
        unsafe extern "C" fn seek(
            context: *const c_void,
            fd: i32,
            offset: i64,
            whence: u32,
            output: *mut i64,
        ) -> u32 {
            assert_eq!(fd, 91);
            let host = &mut *(context as *mut IoHost);
            host.calls += 1;
            let position = match whence {
                0 => offset,
                1 => host.position + offset,
                2 => 6 + offset,
                _ => return 22,
            };
            if position < 0 {
                return 22;
            }
            host.position = position;
            *output = position;
            0
        }
        unsafe extern "C" fn put(
            context: *const c_void,
            address: u64,
            data: *const u8,
            size: usize,
        ) -> u32 {
            if address != 0x300 || size > 32 {
                return 14;
            }
            let host = &mut *(context as *mut IoHost);
            std::ptr::copy_nonoverlapping(data, host.output.as_mut_ptr(), size);
            0
        }
        let mut host = IoHost {
            output: [0; 32],
            position: 0,
            calls: 0,
            error: 0,
        };
        let mut process = Process::new(1, 0, 2);
        process.host_context = (&mut host as *mut IoHost).cast();
        process.file_read = Some(get);
        process.file_seek = Some(seek);
        process.copy_out = Some(put);
        assert_eq!(process.files.insert(91), Some(3));
        for number in [3, 396] {
            host.position = 0;
            let mut frame = TrapFrame {
                number,
                arguments: [3, 0x300, 3, 0, 0, 0, 0, 0],
                ..Default::default()
            };
            assert!(process.dispatch(&mut frame));
            assert_eq!((frame.result[0], frame.nzcv & super::super::CARRY), (3, 0));
            assert_eq!(&host.output[..3], b"abc");
            assert_eq!(host.position, 3);
        }
        for number in [153, 414] {
            let mut frame = TrapFrame {
                number,
                arguments: [3, 0x300, 2, 1, 0, 0, 0, 0],
                ..Default::default()
            };
            assert!(process.dispatch(&mut frame));
            assert_eq!(frame.result[0], 2);
            assert_eq!(&host.output[..2], b"bc");
            assert_eq!(host.position, 3);
        }
        let mut frame = TrapFrame {
            number: 199,
            arguments: [3, (-1i64) as u64, 2, 0, 0, 0, 0, 0],
            ..Default::default()
        };
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 5);
        let mut frame = TrapFrame {
            number: 3,
            arguments: [3, 0x300, 32, 0, 0, 0, 0, 0],
            ..Default::default()
        };
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 1);
        assert_eq!(host.output[0], b'f');
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 0);
        let calls = host.calls;
        for (number, arguments, error) in [
            (3, [91, 0x300, 1, 0, 0, 0, 0, 0], 9),
            (3, [3, 0, 1, 0, 0, 0, 0, 0], 14),
            (153, [3, 0x300, 1, u64::MAX, 0, 0, 0, 0], 22),
            (199, [3, 0, 3, 0, 0, 0, 0, 0], 22),
        ] {
            let mut frame = TrapFrame {
                number,
                arguments,
                ..Default::default()
            };
            assert!(process.dispatch(&mut frame));
            assert_eq!(frame.result[0], error);
            assert_ne!(frame.nzcv & super::super::CARRY, 0);
        }
        assert_eq!(host.calls, calls);
        host.error = 5;
        let original = host.output;
        let mut frame = TrapFrame {
            number: 3,
            arguments: [3, 0x300, 1, 0, 0, 0, 0, 0],
            ..Default::default()
        };
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 5);
        assert_eq!(host.output, original);
    }

    struct Host {
        path: [u8; 64],
        path_size: usize,
        expected: [u8; 64],
        expected_size: usize,
        output: [u8; STAT64_SIZE],
        parent: AtomicU32,
        flags: AtomicU32,
        calls: AtomicU32,
        error: u32,
    }

    impl Default for Host {
        fn default() -> Self {
            Self {
                path: [0; 64],
                path_size: 0,
                expected: [0; 64],
                expected_size: 0,
                output: [0; STAT64_SIZE],
                parent: AtomicU32::new(0),
                flags: AtomicU32::new(0),
                calls: AtomicU32::new(0),
                error: 0,
            }
        }
    }

    unsafe extern "C" fn read(
        context: *const c_void,
        address: u64,
        out: *mut u8,
        size: usize,
    ) -> u32 {
        let host = &*(context as *const Host);
        let index = address.wrapping_sub(0x100) as usize;
        if size != 1 || index > host.path_size {
            return EFAULT;
        }
        *out = host.path[index];
        0
    }

    unsafe extern "C" fn write(
        context: *const c_void,
        address: u64,
        data: *const u8,
        size: usize,
    ) -> u32 {
        if address != 0x300 || size != STAT64_SIZE {
            return EFAULT;
        }
        let host = &mut *(context as *mut Host);
        std::ptr::copy_nonoverlapping(data, host.output.as_mut_ptr(), size);
        0
    }

    unsafe extern "C" fn get_stat(
        context: *const c_void,
        parent: i32,
        path: *const u8,
        path_size: usize,
        flags: u32,
        output: *mut u8,
        output_size: usize,
    ) -> u32 {
        let host = &mut *(context as *mut Host);
        host.calls.fetch_add(1, Ordering::Relaxed);
        host.parent.store(parent as u32, Ordering::Relaxed);
        host.flags.store(flags, Ordering::Relaxed);
        if host.error != 0 {
            return host.error;
        }
        if output_size != STAT64_SIZE {
            return EFAULT;
        }
        if !path.is_null() {
            let path = std::slice::from_raw_parts(path, path_size);
            assert_eq!(path, &host.expected[..host.expected_size]);
        }
        std::ptr::write_bytes(output, 0x5a, output_size);
        0
    }

    fn process(host: &mut Host) -> Process {
        let mut process = Process::new(1, 0, 2);
        process.host_context = (host as *mut Host).cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        process.file_stat = Some(get_stat);
        process
    }

    fn host(path: &[u8]) -> Host {
        let mut host = Host::default();
        host.path[..path.len()].copy_from_slice(path);
        host.path_size = path.len();
        host.expected[..path.len()].copy_from_slice(path);
        host.expected_size = path.len();
        host
    }

    fn frame(number: i32, arguments: [u64; 8]) -> TrapFrame {
        TrapFrame {
            number: number.into(),
            arguments,
            nzcv: 0xf000_0000,
            ..Default::default()
        }
    }

    #[test]
    fn positioned_file_write_uses_a_guest_owned_file_and_checked_bytes() {
        unsafe extern "C" fn read_test(
            _: *const c_void,
            address: u64,
            bytes: *mut u8,
            size: usize,
        ) -> u32 {
            if address != 0x100 || size > 2 {
                return EFAULT;
            }
            std::ptr::copy_nonoverlapping(b"ok".as_ptr(), bytes, size);
            0
        }
        unsafe extern "C" fn write_test(
            _: *const c_void,
            descriptor: i32,
            bytes: *const u8,
            size: usize,
            offset: i64,
            count: *mut usize,
        ) -> u32 {
            assert_eq!((descriptor, offset), (43, 9));
            assert_eq!(std::slice::from_raw_parts(bytes, size), b"ok");
            *count = size;
            0
        }
        let mut process = Process::new(1, 0, 2);
        process.copy_in = Some(read_test);
        process.file_write = Some(write_test);
        let file = process.files.insert(43).unwrap() as u64;
        let socket = process.files.insert_socket(44).unwrap() as u64;
        for (fd, address, result, failed) in [
            (file, 0x100, 2, false),
            (file, 0x999, EFAULT as u64, true),
            (43, 0x100, EBADF as u64, true),
            (socket, 0x100, EBADF as u64, true),
        ] {
            let mut trap = frame(415, [fd, address, 2, 9, 0, 0, 0, 0]);
            assert!(process.dispatch(&mut trap));
            assert_eq!(trap.result[0], result);
            assert_eq!(trap.nzcv & super::super::CARRY != 0, failed);
        }
    }

    #[test]
    fn data_mount_getattrlist_preserves_missing_files_and_reports_supported_attributes() {
        unsafe extern "C" fn read_attributes(
            context: *const c_void,
            address: u64,
            out: *mut u8,
            size: usize,
        ) -> u32 {
            if !matches!(address, 0x200 | 0x230) || size != 24 {
                return read(context, address, out, size);
            }
            let mut list = [0u8; 24];
            list[0] = 5;
            let request = if address == 0x200 {
                0x8002_0000_u32
            } else {
                0x0802_0008
            };
            list[4..8].copy_from_slice(&request.to_le_bytes());
            if address == 0x230 {
                list[16] = 1;
            }
            std::ptr::copy_nonoverlapping(list.as_ptr(), out, list.len());
            0
        }
        unsafe extern "C" fn save_attributes(
            context: *const c_void,
            address: u64,
            data: *const u8,
            size: usize,
        ) -> u32 {
            if address != 0x300 || size > STAT64_SIZE {
                return EFAULT;
            }
            let host = &mut *(context as *mut Host);
            std::ptr::copy_nonoverlapping(data, host.output.as_mut_ptr(), size);
            0
        }
        unsafe extern "C" fn mutate_test(
            _: *const c_void,
            _: u32,
            _: *const u8,
            _: usize,
            _: *const u8,
            _: usize,
            _: u32,
        ) -> u32 {
            13
        }
        let path = format!("{}/Documents/tasks.json", crate::bootstrap::GUEST_DATA_HOME);
        let mut host = host(path.as_bytes());
        let mut process = process(&mut host);
        process.copy_in = Some(read_attributes);
        process.copy_out = Some(save_attributes);
        process.file_mutate = Some(mutate_test);
        let mut trap = frame(220, [0x100, 0x200, 0x300, 28, 0, 0, 0, 0]);
        host.error = ENOENT;
        assert!(process.dispatch(&mut trap));
        assert_eq!(trap.result[0], ENOENT as u64);
        host.error = 0;
        assert!(process.dispatch(&mut trap));
        assert_eq!(trap.result[0], 0);
        assert_eq!(u32::from_le_bytes(host.output[..4].try_into().unwrap()), 28);
        assert_eq!(
            u32::from_le_bytes(host.output[4..8].try_into().unwrap()),
            0x8002_0000
        );
        assert_eq!(
            u32::from_le_bytes(host.output[24..28].try_into().unwrap()),
            0x5a5a & 0o7777
        );
        let mut full_path = frame(
            220,
            [0x100, 0x230, 0x300, STAT64_SIZE as u64, 0x2001, 0, 0, 0],
        );
        assert!(process.dispatch(&mut full_path));
        assert_eq!(full_path.result[0], 0);
        let offset = u32::from_le_bytes(host.output[12..16].try_into().unwrap()) as usize;
        let length = u32::from_le_bytes(host.output[16..20].try_into().unwrap()) as usize;
        assert_eq!(
            &host.output[12 + offset..12 + offset + length - 1],
            path.as_bytes()
        );
        assert_eq!(host.output[12 + offset + length - 1], 0);
        assert_eq!(
            u32::from_le_bytes(host.output[20..24].try_into().unwrap()),
            0x5a5a
        );
    }

    #[test]
    fn system_path_getattrlist_returns_enotsup_for_realpath_attrs_and_serves_full_path() {
        unsafe extern "C" fn read_attributes(
            context: *const c_void,
            address: u64,
            out: *mut u8,
            size: usize,
        ) -> u32 {
            if !matches!(address, 0x200 | 0x230) || size != 24 {
                return read(context, address, out, size);
            }
            let mut list = [0u8; 24];
            list[0] = 5;
            let request = if address == 0x200 {
                0x0000_002b_u32 // realpath: NAME | DEVID | OBJTYPE | OBJID
            } else {
                0x0800_8008_u32 // OBJTYPE | OWNER | FULL_PATH
            };
            list[4..8].copy_from_slice(&request.to_le_bytes());
            std::ptr::copy_nonoverlapping(list.as_ptr(), out, list.len());
            0
        }
        unsafe extern "C" fn save_attributes(
            context: *const c_void,
            address: u64,
            data: *const u8,
            size: usize,
        ) -> u32 {
            if address != 0x300 || size > STAT64_SIZE {
                return EFAULT;
            }
            let host = &mut *(context as *mut Host);
            std::ptr::copy_nonoverlapping(data, host.output.as_mut_ptr(), size);
            0
        }
        let path = b"/System/Library/Fonts/PingFangUI.ttc";
        let mut host = host(path);
        let mut process = process(&mut host);
        process.copy_in = Some(read_attributes);
        process.copy_out = Some(save_attributes);

        // realpath's getattrlist query must return ENOTSUP (45), not ENOSYS (78),
        // so Darwin realpath falls back to lstat() instead of returning NULL.
        let mut realpath_call = frame(220, [0x100, 0x200, 0x300, STAT64_SIZE as u64, 1, 0, 0, 0]);
        assert!(process.dispatch(&mut realpath_call));
        assert_eq!(realpath_call.result[0], 45);
        assert_ne!(realpath_call.nzcv & super::super::CARRY, 0);

        // Supported attributes on system paths succeed and report root owner (0).
        let mut full_path = frame(220, [0x100, 0x230, 0x300, STAT64_SIZE as u64, 1, 0, 0, 0]);
        assert!(process.dispatch(&mut full_path));
        assert_eq!(full_path.result[0], 0);
        assert_eq!(full_path.nzcv & super::super::CARRY, 0);
        assert_eq!(u32::from_le_bytes(host.output[8..12].try_into().unwrap()), 0);
        let offset = u32::from_le_bytes(host.output[12..16].try_into().unwrap()) as usize;
        let length = u32::from_le_bytes(host.output[16..20].try_into().unwrap()) as usize;
        assert_eq!(&host.output[12 + offset..12 + offset + length - 1], path);
    }

    #[test]
    fn stat64_reads_the_virtual_path_and_copies_darwin_bytes() {
        let mut host = host(b"/usr/lib/dyld");
        let process = process(&mut host);
        let mut frame = frame(338, [0x100, 0x300, 0, 0, 0, 0, 0, 0]);
        assert_eq!(stat(&process, &frame, 338), Some(0));
        assert_eq!(host.calls.load(Ordering::Relaxed), 1);
        assert_eq!(host.parent.load(Ordering::Relaxed), u32::MAX);
        assert_eq!(host.flags.load(Ordering::Relaxed), 0);
        assert!(host.output.iter().all(|byte| *byte == 0x5a));
        frame.number = 340;
        assert!(process.dispatch(&mut frame));
        assert_eq!((frame.result[0], frame.nzcv & super::super::CARRY), (0, 0));
        frame.arguments[1] = 0x301;
        assert_eq!(stat(&process, &frame, 338), Some(EFAULT));
    }

    #[test]
    fn fstatat_combines_only_registered_guest_paths_and_rejects_flags() {
        let mut host = host(b"libSystem.B.dylib");
        let expected = b"/usr/lib/libSystem.B.dylib";
        host.expected[..expected.len()].copy_from_slice(expected);
        host.expected_size = expected.len();
        let process = process(&mut host);
        assert_eq!(process.files.insert_path(33, b"/usr/lib"), Some(3));
        let mut frame = frame(470, [3, 0x100, 0x300, 0, 0, 0, 0, 0]);
        assert_eq!(stat(&process, &frame, 470), Some(0));
        assert_eq!(host.parent.load(Ordering::Relaxed), u32::MAX);
        frame = self::frame(470, [3, 0x100, 0x300, 0x20, 0, 0, 0, 0]);
        assert_eq!(stat(&process, &frame, 470), Some(EINVAL));
        frame = self::frame(470, [9, 0x100, 0x300, 0, 0, 0, 0, 0]);
        assert_eq!(stat(&process, &frame, 470), Some(EBADF));
    }

    #[test]
    fn fstat_uses_the_host_descriptor_and_errors_do_not_touch_guest_output() {
        let mut host = host(b"/unused");
        host.output.fill(0xa5);
        let process = process(&mut host);
        assert_eq!(process.files.insert_path(33, b"/usr/lib/dyld"), Some(3));
        let frame = frame(339, [3, 0x300, 0, 0, 0, 0, 0, 0]);
        assert_eq!(stat(&process, &frame, 339), Some(0));
        assert_eq!(host.parent.load(Ordering::Relaxed), 33);
        assert!(host.output.iter().all(|byte| *byte == 0x5a));
        host.output.fill(0xa5);
        host.error = 13;
        assert_eq!(stat(&process, &frame, 339), Some(13));
        assert!(host.output.iter().all(|byte| *byte == 0xa5));
    }

    #[test]
    fn faccessat_accepts_foundation_flags_and_ignores_fd_for_absolute_paths() {
        let mut host = host(b"/System/Library/Colors.car");
        let process = process(&mut host);
        for fd in [AT_FDCWD as u64, 999] {
            let mut call = frame(466, [fd, 0x100, 0, 0x30, 0, 0, 0, 0]);
            assert!(process.dispatch(&mut call));
            assert_eq!(call.result[0], 0);
            assert_eq!(call.nzcv & super::super::CARRY, 0);
        }
        assert_eq!(host.calls.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn faccessat_resolves_registered_paths_and_preserves_read_only_policy() {
        let mut host = host(b"Colors.car");
        let expected = b"/System/Library/Colors.car";
        host.expected[..expected.len()].copy_from_slice(expected);
        host.expected_size = expected.len();
        let process = process(&mut host);
        assert_eq!(process.files.insert_path(33, b"/System/Library"), Some(3));
        for (mode, error) in [(0, 0), (4, 0), (2, 13)] {
            let mut call = frame(466, [3, 0x100, mode, 0x30, 0, 0, 0, 0]);
            assert!(process.dispatch(&mut call));
            assert_eq!(call.result[0], error);
            assert_eq!(call.nzcv & super::super::CARRY != 0, error != 0);
        }
        assert_eq!(host.calls.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn faccessat_rejects_bad_descriptors_flags_modes_and_guest_pointers() {
        let mut host = host(b"Colors.car");
        let process = process(&mut host);
        for (args, error) in [
            ([99, 0x100, 0, 0, 0, 0, 0, 0], EBADF),
            ([AT_FDCWD as u64, 0x100, 0, 0x40, 0, 0, 0, 0], EINVAL),
            ([AT_FDCWD as u64, 0x100, 8, 0, 0, 0, 0, 0], EINVAL),
            ([AT_FDCWD as u64, 0, 0, 0, 0, 0, 0, 0], EFAULT),
        ] {
            let mut call = frame(466, args);
            assert!(process.dispatch(&mut call));
            assert_eq!(call.result[0], error as u64);
            assert_ne!(call.nzcv & super::super::CARRY, 0);
        }
        assert_eq!(host.calls.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn faccessat_propagates_host_lookup_errors() {
        let mut host = host(b"/missing.car");
        host.error = ENOENT;
        let process = process(&mut host);
        let mut call = frame(466, [AT_FDCWD as u64, 0x100, 0, 0x30, 0, 0, 0, 0]);
        assert!(process.dispatch(&mut call));
        assert_eq!(call.result[0], ENOENT as u64);
        assert_ne!(call.nzcv & super::super::CARRY, 0);
        assert_eq!(host.calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn inode_path_cache_records_looks_up_and_resolves_volume_roots() {
        assert_eq!(lookup_inode_path(0x0100_0001, 2).as_deref(), Some("/"));
        assert_eq!(
            lookup_inode_path(0x0100_0002, 2).as_deref(),
            Some("/private/var")
        );
        record_inode_path(0x0100_0002, 2, "/should/ignore/root/ino");
        assert_eq!(
            lookup_inode_path(0x0100_0002, 2).as_deref(),
            Some("/private/var")
        );
        record_inode_path(0x0100_0002, 987654, "/private/var/mobile/test_item/");
        assert_eq!(
            lookup_inode_path(0x0100_0002, 987654).as_deref(),
            Some("/private/var/mobile/test_item")
        );
    }

    #[test]
    fn getattrlist_packs_real_parent_inode_and_fsgetpath_resolves_cached_paths() {
        unsafe extern "C" fn custom_read(
            context: *const c_void,
            address: u64,
            out: *mut u8,
            size: usize,
        ) -> u32 {
            if address == 0x200 && size == 24 {
                let mut list = [0u8; 24];
                list[0] = 5;
                // RETURNED_ATTRS | PAROBJID | FILE_ID | PARENT_ID
                let cmn: u32 = 0x8000_0000 | 0x0000_0080 | 0x0200_0000 | 0x0400_0000;
                list[4..8].copy_from_slice(&cmn.to_le_bytes());
                std::ptr::copy_nonoverlapping(list.as_ptr(), out, list.len());
                return 0;
            }
            if address == 0x240 && size == 8 {
                let mut fsid = [0u8; 8];
                fsid[..4].copy_from_slice(&0x0100_0002i32.to_le_bytes());
                fsid[4..8].copy_from_slice(&0x1ai32.to_le_bytes());
                std::ptr::copy_nonoverlapping(fsid.as_ptr(), out, fsid.len());
                return 0;
            }
            read(context, address, out, size)
        }
        unsafe extern "C" fn custom_write(
            context: *const c_void,
            address: u64,
            data: *const u8,
            size: usize,
        ) -> u32 {
            if !matches!(address, 0x300 | 0x400) || size > STAT64_SIZE {
                return EFAULT;
            }
            let host = &mut *(context as *mut Host);
            std::ptr::copy_nonoverlapping(data, host.output.as_mut_ptr(), size);
            0
        }
        unsafe extern "C" fn path_aware_stat(
            _context: *const c_void,
            _parent: i32,
            path: *const u8,
            size: usize,
            _flags: u32,
            output: *mut u8,
            output_size: usize,
        ) -> u32 {
            if output_size != STAT64_SIZE {
                return EFAULT;
            }
            let slice = std::slice::from_raw_parts(path, size);
            let ino: u64 = if slice == b"/private/var/mobile/Containers/lsd.plist" {
                551002
            } else if slice == b"/private/var/mobile/Containers" {
                551001
            } else {
                return ENOENT;
            };
            let mut meta = [0u8; STAT64_SIZE];
            meta[4..6].copy_from_slice(&0o100644u16.to_le_bytes());
            meta[8..16].copy_from_slice(&ino.to_le_bytes());
            std::ptr::copy_nonoverlapping(meta.as_ptr(), output, STAT64_SIZE);
            0
        }

        let child = b"/private/var/mobile/Containers/lsd.plist";
        let mut host = host(child);
        let mut process = process(&mut host);
        process.copy_in = Some(custom_read);
        process.copy_out = Some(custom_write);
        process.file_stat = Some(path_aware_stat);

        let mut meta = [0u8; STAT64_SIZE];
        meta[4..6].copy_from_slice(&0o100644u16.to_le_bytes());
        meta[8..16].copy_from_slice(&551002u64.to_le_bytes());
        let mut list = [0u8; 24];
        list[0] = 5;
        let cmn: u32 = 0x8000_0000 | 0x0000_0080 | 0x0200_0000 | 0x0400_0000;
        list[4..8].copy_from_slice(&cmn.to_le_bytes());
        let mut rec_buf = [0u8; 128];
        let used = pack_attrlist_record(&process, child, &meta, &list, 0, true, &mut rec_buf)
            .expect("pack_attrlist_record succeeds");
        // Layout: 4B len + 20B returned set + 8B PAROBJID + 8B FILE_ID + 8B PARENT_ID = 48B
        assert_eq!(used, 48);
        assert_eq!(u32::from_le_bytes(rec_buf[0..4].try_into().unwrap()), 48);
        let parobjid = u64::from_le_bytes(rec_buf[24..32].try_into().unwrap());
        let fileid = u64::from_le_bytes(rec_buf[32..40].try_into().unwrap());
        let parentid = u64::from_le_bytes(rec_buf[40..48].try_into().unwrap());
        assert_eq!(fileid, 551002);
        assert_eq!(parobjid, 551001);
        assert_eq!(parentid, 551001);

        // Volume root child (`/private/var/mobile`) must resolve parent_ino to 2 without statting.
        let mut mobile_meta = [0u8; STAT64_SIZE];
        mobile_meta[4..6].copy_from_slice(&0o040755u16.to_le_bytes());
        mobile_meta[8..16].copy_from_slice(&551000u64.to_le_bytes());
        let mut mobile_buf = [0u8; 128];
        let m_used = pack_attrlist_record(
            &process,
            b"/private/var/mobile",
            &mobile_meta,
            &list,
            0,
            true,
            &mut mobile_buf,
        )
        .expect("volume root child packs parent_ino=2");
        assert_eq!(m_used, 48);
        assert_eq!(u64::from_le_bytes(mobile_buf[24..32].try_into().unwrap()), 2);
        assert_eq!(u64::from_le_bytes(mobile_buf[40..48].try_into().unwrap()), 2);

        // Now fsgetpath(427) should resolve both child and parent inodes without calling resolve_file_id.
        let mut fsget_child = frame(427, [0x400, STAT64_SIZE as u64, 0x240, 551002, 0, 0, 0, 0]);
        assert!(process.dispatch(&mut fsget_child));
        assert_eq!(fsget_child.nzcv & super::super::CARRY, 0);
        let written = fsget_child.result[0] as usize;
        assert_eq!(&host.output[..written - 1], child);
        assert_eq!(host.output[written - 1], 0);

        let mut fsget_parent = frame(427, [0x400, STAT64_SIZE as u64, 0x240, 551001, 0, 0, 0, 0]);
        assert!(process.dispatch(&mut fsget_parent));
        assert_eq!(fsget_parent.nzcv & super::super::CARRY, 0);
        let pwritten = fsget_parent.result[0] as usize;
        assert_eq!(&host.output[..pwritten - 1], b"/private/var/mobile/Containers");
        assert_eq!(host.output[pwritten - 1], 0);
    }
}
